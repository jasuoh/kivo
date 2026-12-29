//! Merging what was read from another browser (#101) into a space.

use suvo_model::{
    Added, Command, Effect, History, ImportedBookmark, ImportedVisit, MAX_BOOKMARKS,
    MAX_HISTORY_AGE_SECS, MAX_HISTORY_VISITS, ModelError, State,
};

const NOW: u64 = 1_800_000_000;

fn mark(url: &str, title: &str) -> ImportedBookmark {
    ImportedBookmark {
        url: url.into(),
        title: title.into(),
    }
}

fn visit(url: &str, title: &str, at: u64) -> ImportedVisit {
    ImportedVisit {
        url: url.into(),
        title: title.into(),
        at,
    }
}

fn added(added: usize, known: usize, over_limit: usize) -> Added {
    Added {
        added,
        known,
        over_limit,
    }
}

fn temp(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("suvo-import-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("history.jsonl")
}

#[test]
fn the_import_command_names_an_existing_space() {
    let mut state = State::default();
    let space_id = state.active_space_id.clone();
    let command = |space_id: &str| Command::Import {
        source_id: "source".into(),
        space_id: space_id.into(),
    };
    assert_eq!(
        state.apply(command(&space_id)),
        Ok(Effect::Import {
            source_id: "source".into(),
            space_id
        })
    );
    assert_eq!(
        state.apply(command("gone")),
        Err(ModelError::UnknownSpace("gone".into()))
    );
}

#[test]
fn bookmarks_are_added_once_and_only_web_pages() {
    let mut state = State::default();
    let space = state.active_space_id.clone();
    let marks = || {
        vec![
            mark("https://a.example", "A"),
            mark("javascript:alert(1)", "Bookmarklet"),
            mark("file:///etc/passwd", "File"),
            mark("https://b.example/", "B"),
            mark("https://a.example/", "A in another folder"),
        ]
    };
    assert_eq!(
        state.import_bookmarks(&space, marks()),
        Ok(added(2, 0, 0)),
        "the serialized URL decides what is the same; twice in the source counts once"
    );
    let found: Vec<_> = state.spaces[0]
        .bookmarks
        .iter()
        .map(|b| (b.url.as_str(), b.title.as_str()))
        .collect();
    assert_eq!(
        found,
        [("https://a.example/", "A"), ("https://b.example/", "B")]
    );
    assert_ne!(
        state.spaces[0].bookmarks[0].id,
        state.spaces[0].bookmarks[1].id
    );
    assert_eq!(state.import_bookmarks(&space, marks()), Ok(added(0, 2, 0)));
    assert_eq!(
        state.import_bookmarks("gone", marks()),
        Err(ModelError::UnknownSpace("gone".into()))
    );
}

#[test]
fn bookmarks_beyond_the_limit_are_counted() {
    let mut state = State::default();
    let space = state.active_space_id.clone();
    let marks = (0..MAX_BOOKMARKS + 2)
        .map(|i| mark(&format!("https://a.example/{i}"), ""))
        .collect();
    assert_eq!(
        state.import_bookmarks(&space, marks),
        Ok(added(MAX_BOOKMARKS, 0, 2))
    );
}

#[test]
fn endless_urls_and_titles_are_not_taken_over() {
    let mut state = State::default();
    let space = state.active_space_id.clone();
    let long = "x".repeat(10_000);
    let marks = vec![
        mark(&format!("https://a.example/{long}"), "A"),
        mark("https://b.example/", &long),
    ];
    assert_eq!(state.import_bookmarks(&space, marks), Ok(added(1, 0, 0)));
    assert_eq!(
        state.spaces[0].bookmarks[0].title.chars().count(),
        1000,
        "a title is cut"
    );
}

#[test]
fn visits_are_added_once_and_survive_a_restart() {
    let path = temp("once");
    let mut history = History::open(&path, NOW).unwrap();
    let visits = || {
        vec![
            visit("https://a.example/", "Page A", NOW - 10),
            visit("https://a.example/", "Page A", NOW - 500),
            visit("chrome://settings/", "Settings", NOW - 20),
            visit(
                "https://old.example/",
                "Old",
                NOW - MAX_HISTORY_AGE_SECS - 1,
            ),
            visit("https://future.example/", "Clock was wrong", NOW + 86_400),
        ]
    };
    assert_eq!(history.import("s", visits(), NOW).unwrap(), added(2, 0, 0));
    assert_eq!(history.import("s", visits(), NOW).unwrap(), added(0, 2, 0));
    // Another space has its own history.
    assert_eq!(history.import("t", visits(), NOW).unwrap(), added(2, 0, 0));
    let history = History::open(&path, NOW).unwrap();
    assert_eq!(history.len(), 4);
    let found = history.search("s", "page a", NOW, 5);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].url, "https://a.example/");
}

#[test]
fn the_users_own_visits_are_never_pushed_out() {
    let mut state = State::default();
    let space = state.active_space_id.clone();
    state
        .apply(Command::NewTab {
            input: Some("https://mine.example/".into()),
        })
        .unwrap();
    let tab = state.spaces[0].tabs[0].id.clone();
    let mut history = History::default();
    // Older than every imported one.
    history.record(&state, &tab, NOW - 80 * 86_400).unwrap();
    let visits = (0..MAX_HISTORY_VISITS as u64 + 4)
        .map(|i| visit(&format!("https://a.example/{i}/"), "", NOW - i))
        .collect();
    assert_eq!(
        history.import(&space, visits, NOW).unwrap(),
        added(MAX_HISTORY_VISITS - 1, 0, 5)
    );
    assert_eq!(history.len(), MAX_HISTORY_VISITS);
    assert_eq!(history.search(&space, "mine", NOW, 5).len(), 1);
    // The oldest ones stay out.
    assert_eq!(history.search(&space, "a.example/0/", NOW, 5).len(), 1);
    let last = format!("a.example/{}/", MAX_HISTORY_VISITS);
    assert!(history.search(&space, &last, NOW, 5).is_empty());
}

#[test]
fn a_failed_write_adds_nothing() {
    let path = temp("failed");
    let mut history = History::open(&path, NOW).unwrap();
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    let visits = vec![visit("https://a.example/", "", NOW)];
    assert!(history.import("s", visits.clone(), NOW).is_err());
    assert!(history.is_empty());
    // A history that could not be read is not replaced.
    let mut history = History::unreadable();
    assert!(history.import("s", visits, NOW).is_err());
    assert!(history.is_empty());
}

#[test]
fn copies_of_the_state_share_the_bookmarks() {
    let mut state = State::default();
    let space = state.active_space_id.clone();
    let marks = vec![mark("https://a.example/", "A")];
    state.import_bookmarks(&space, marks).unwrap();
    let copy = state.clone();
    assert!(std::sync::Arc::ptr_eq(
        &copy.spaces[0].bookmarks,
        &state.spaces[0].bookmarks
    ));
    // Changing one leaves the other as it is.
    let marks = vec![mark("https://b.example/", "B")];
    state.import_bookmarks(&space, marks).unwrap();
    assert_eq!(copy.spaces[0].bookmarks.len(), 1);
}
