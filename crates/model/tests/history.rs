use std::fs;
use std::path::PathBuf;

use kivo_model::{
    Command, Effect, History, HistoryRange, MAX_HISTORY_AGE_SECS, MAX_HISTORY_VISITS, State,
};

struct TempDir(PathBuf);

impl TempDir {
    fn join(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn temp_dir() -> TempDir {
    let dir = std::env::temp_dir().join(format!("browser-history-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&dir).unwrap();
    TempDir(dir)
}

const NOW: u64 = 1_800_000_000;
const DAY: u64 = 86_400;

/// A state with one tab in the active space; returns it and the tab id.
fn state_with(url: &str) -> (State, String) {
    let mut state = State::default();
    let tab_id = match state
        .apply(Command::NewTab {
            input: Some(url.into()),
        })
        .unwrap()
    {
        Effect::Load { tab_id, .. } => tab_id,
        other => panic!("{other:?}"),
    };
    (state, tab_id)
}

fn visit(history: &mut History, state: &mut State, tab_id: &str, url: &str, title: &str, at: u64) {
    let tab = state.tab_mut(tab_id).unwrap();
    tab.url = url.into();
    history.record(state, tab_id, at).unwrap();
    state.tab_mut(tab_id).unwrap().title = title.into();
    history.retitle(state, tab_id).unwrap();
}

fn urls(history: &History, state: &State, needle: &str) -> Vec<String> {
    history
        .search(&state.active_space_id, needle, NOW, 10)
        .into_iter()
        .map(|m| m.url)
        .collect()
}

#[test]
fn records_committed_http_pages_with_their_title() {
    let (mut state, tab) = state_with("https://example.org/");
    let mut history = History::default();
    visit(
        &mut history,
        &mut state,
        &tab,
        "https://example.org/",
        "Example",
        NOW,
    );
    let found = history.search(&state.active_space_id, "exam", NOW, 10);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].url, "https://example.org/");
    assert_eq!(found[0].title, "Example");
    assert_eq!(history.len(), 1);
}

#[test]
fn records_nothing_but_http_and_https() {
    let (mut state, tab) = state_with("https://example.org/");
    let mut history = History::default();
    for url in [
        "about:blank",
        "data:text/html,hi",
        "chrome-error://chromewebdata/",
        "file:///etc/passwd",
        "javascript:alert(1)",
    ] {
        state.tab_mut(&tab).unwrap().url = url.into();
        history.record(&state, &tab, NOW).unwrap();
    }
    assert_eq!(history.len(), 0);
    state.tab_mut(&tab).unwrap().url = "http://example.net/".into();
    history.record(&state, &tab, NOW).unwrap();
    assert_eq!(history.len(), 1);
}

#[test]
fn the_off_switch_stops_recording_for_that_space_only() {
    let (mut state, tab) = state_with("https://example.org/");
    let mut history = History::default();
    state.apply(Command::SetHistory { enabled: false }).unwrap();
    assert!(!state.spaces[0].history);
    history.record(&state, &tab, NOW).unwrap();
    assert_eq!(history.len(), 0);
    state.apply(Command::SetHistory { enabled: true }).unwrap();
    history.record(&state, &tab, NOW).unwrap();
    assert_eq!(history.len(), 1);
}

#[test]
fn search_is_per_space() {
    let (mut state, tab) = state_with("https://example.org/");
    let mut history = History::default();
    visit(
        &mut history,
        &mut state,
        &tab,
        "https://example.org/",
        "Example",
        NOW,
    );
    state
        .apply(Command::NewSpace {
            name: "Work".into(),
            color: "#112233".into(),
            icon: kivo_model::Icon::Work,
            isolated: false,
        })
        .unwrap();
    assert!(urls(&history, &state, "example").is_empty());
}

#[test]
fn ranks_by_frecency_and_matches_url_or_title() {
    let (mut state, tab) = state_with("https://example.org/");
    let mut history = History::default();
    // Old but often visited, recent once, very old once.
    for i in 0..5 {
        visit(
            &mut history,
            &mut state,
            &tab,
            "https://often.example/",
            "Docs",
            NOW - 20 * DAY + i,
        );
    }
    visit(
        &mut history,
        &mut state,
        &tab,
        "https://recent.example/",
        "Docs",
        NOW - 60,
    );
    visit(
        &mut history,
        &mut state,
        &tab,
        "https://old.example/",
        "Docs",
        NOW - 80 * DAY,
    );
    assert_eq!(
        urls(&history, &state, "docs"),
        [
            "https://often.example/",
            "https://recent.example/",
            "https://old.example/"
        ]
    );
    assert_eq!(
        urls(&history, &state, "RECENT"),
        ["https://recent.example/"]
    );
    assert!(
        urls(&history, &state, "").is_empty(),
        "empty query lists nothing"
    );
    assert_eq!(
        history.search(&state.active_space_id, "docs", NOW, 2).len(),
        2
    );
}

#[test]
fn clearing_removes_the_range_of_the_space() {
    let (mut state, tab) = state_with("https://example.org/");
    let mut history = History::default();
    visit(
        &mut history,
        &mut state,
        &tab,
        "https://week.example/",
        "",
        NOW - 7 * DAY,
    );
    visit(
        &mut history,
        &mut state,
        &tab,
        "https://day.example/",
        "",
        NOW - 2 * 3600,
    );
    visit(
        &mut history,
        &mut state,
        &tab,
        "https://hour.example/",
        "",
        NOW - 60,
    );
    let space = state.active_space_id.clone();

    history
        .clear(&space, HistoryRange::LastHour.since(NOW))
        .unwrap();
    assert_eq!(
        urls(&history, &state, "example"),
        ["https://day.example/", "https://week.example/"]
    );
    history
        .clear(&space, HistoryRange::LastDay.since(NOW))
        .unwrap();
    assert_eq!(urls(&history, &state, "example"), ["https://week.example/"]);
    history.clear(&space, HistoryRange::All.since(NOW)).unwrap();
    assert_eq!(history.len(), 0);
}

#[test]
fn clear_history_command_names_the_active_space() {
    let (mut state, _) = state_with("https://example.org/");
    let effect = state
        .apply(Command::ClearHistory {
            range: HistoryRange::LastDay,
        })
        .unwrap();
    assert_eq!(
        effect,
        Effect::ClearHistory {
            space_id: state.active_space_id.clone(),
            range: HistoryRange::LastDay
        }
    );
    assert_eq!(HistoryRange::LastHour.since(NOW), Some(NOW - 3600));
    assert_eq!(HistoryRange::LastDay.since(NOW), Some(NOW - DAY));
    assert_eq!(HistoryRange::All.since(NOW), None);
}

#[test]
fn storage_round_trips_and_clearing_is_written() {
    let dir = temp_dir();
    let path = dir.join("history.jsonl");
    let (mut state, tab) = state_with("https://example.org/");
    let mut history = History::open(&path, NOW).unwrap();
    visit(
        &mut history,
        &mut state,
        &tab,
        "https://a.example/",
        "A",
        NOW - 10,
    );
    visit(
        &mut history,
        &mut state,
        &tab,
        "https://b.example/",
        "B",
        NOW - 5,
    );

    let read = History::open(&path, NOW).unwrap();
    assert_eq!(read.len(), 2);
    let found = read.search(&state.active_space_id, "a.example", NOW, 10);
    assert_eq!(found[0].title, "A", "the title update is stored");

    let mut read = read;
    read.clear(&state.active_space_id, None).unwrap();
    assert_eq!(History::open(&path, NOW).unwrap().len(), 0);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }
}

#[test]
fn a_missing_file_is_an_empty_history() {
    let dir = temp_dir();
    let history = History::open(&dir.join("nope.jsonl"), NOW).unwrap();
    assert_eq!(history.len(), 0);
}

#[test]
fn corrupt_lines_are_skipped_and_the_file_is_repaired() {
    let dir = temp_dir();
    let path = dir.join("history.jsonl");
    let good = r#"{"space":"s1","url":"https://a.example/","title":"A","at":1799999990}"#;
    let bad_url = r#"{"space":"s1","url":"javascript:alert(1)","title":"x","at":1799999990}"#;
    // A torn last line (crash during an append) without a newline.
    fs::write(
        &path,
        format!("{good}\nnot json\n{bad_url}\n{{\"space\":\"s1\",\"ur"),
    )
    .unwrap();
    let mut history = History::open(&path, NOW).unwrap();
    assert_eq!(history.len(), 1);
    // The repaired file ends with a newline, so the next append starts a fresh line.
    let mut state = State::default();
    state.spaces[0].id = "s1".into();
    state.active_space_id = "s1".into();
    let tab = match state
        .apply(Command::NewTab {
            input: Some("https://b.example/".into()),
        })
        .unwrap()
    {
        Effect::Load { tab_id, .. } => tab_id,
        other => panic!("{other:?}"),
    };
    history.record(&state, &tab, NOW).unwrap();
    assert_eq!(History::open(&path, NOW).unwrap().len(), 2);
}

#[test]
fn old_visits_and_visits_over_the_cap_are_dropped() {
    let dir = temp_dir();
    let path = dir.join("history.jsonl");
    let mut text = String::new();
    text.push_str(&format!(
        "{{\"space\":\"s1\",\"url\":\"https://expired.example/\",\"title\":\"\",\"at\":{}}}\n",
        NOW - MAX_HISTORY_AGE_SECS - 1
    ));
    for i in 0..(MAX_HISTORY_VISITS + 5) as u64 {
        text.push_str(&format!(
            "{{\"space\":\"s1\",\"url\":\"https://e.example/{i}\",\"title\":\"\",\"at\":{}}}\n",
            NOW - 1000 + i / 100
        ));
    }
    fs::write(&path, text).unwrap();
    let history = History::open(&path, NOW).unwrap();
    assert_eq!(history.len(), MAX_HISTORY_VISITS);
    // The oldest go first, and the file is rewritten bounded.
    let again = History::open(&path, NOW).unwrap();
    assert_eq!(again.len(), MAX_HISTORY_VISITS);
    let lines = fs::read_to_string(&path).unwrap().lines().count();
    assert_eq!(lines, MAX_HISTORY_VISITS);
    let mut state = State::default();
    state.spaces[0].id = "s1".into();
    state.active_space_id = "s1".into();
    assert!(urls(&again, &state, "expired").is_empty());
    assert!(urls(&again, &state, "e.example/0").is_empty());
}

#[test]
fn forgetting_a_space_removes_its_visits() {
    let (mut state, tab) = state_with("https://example.org/");
    let mut history = History::default();
    visit(
        &mut history,
        &mut state,
        &tab,
        "https://a.example/",
        "A",
        NOW,
    );
    let space = state.active_space_id.clone();
    history.clear(&space, None).unwrap();
    assert_eq!(history.len(), 0);
}

#[test]
fn a_title_during_a_pending_navigation_never_lands_on_the_target() {
    let (mut state, tab) = state_with("https://example.org/");
    let mut history = History::default();
    visit(
        &mut history,
        &mut state,
        &tab,
        "https://b.example/",
        "B",
        NOW - 100,
    );
    visit(
        &mut history,
        &mut state,
        &tab,
        "https://a.example/",
        "A",
        NOW - 10,
    );
    // The user types the address of B; the tab shows it before the page commits.
    state
        .apply(Command::Navigate {
            input: "https://b.example/".into(),
        })
        .unwrap();
    // The old page (A) still changes its title.
    state.tab_mut(&tab).unwrap().title = "A, still loading".into();
    history.retitle(&state, &tab).unwrap();
    let b = history.search(&state.active_space_id, "b.example", NOW, 5);
    assert_eq!(b[0].title, "B");
    let a = history.search(&state.active_space_id, "a.example", NOW, 5);
    assert_eq!(a[0].title, "A");
}

#[test]
fn a_title_only_names_the_visit_its_tab_recorded() {
    let (mut state, tab) = state_with("https://example.org/");
    let mut history = History::default();
    visit(
        &mut history,
        &mut state,
        &tab,
        "https://a.example/",
        "A",
        NOW - 10,
    );
    // Another tab on the same URL that never recorded a visit (history was off then).
    let (_, other) = {
        let effect = state
            .apply(Command::NewTab {
                input: Some("https://a.example/".into()),
            })
            .unwrap();
        match effect {
            Effect::Load { tab_id, .. } => ((), tab_id),
            e => panic!("{e:?}"),
        }
    };
    state.tab_mut(&other).unwrap().title = "Other".into();
    history.retitle(&state, &other).unwrap();
    assert_eq!(
        history.search(&state.active_space_id, "a.example", NOW, 5)[0].title,
        "A"
    );
}

#[test]
fn a_page_that_keeps_changing_its_title_does_not_grow_the_file() {
    let dir = temp_dir();
    let path = dir.join("history.jsonl");
    let mut history = History::open(&path, NOW).unwrap();
    let (mut state, tab) = state_with("https://ticker.example/");
    history.record(&state, &tab, NOW).unwrap();
    for i in 0..2_500 {
        state.tab_mut(&tab).unwrap().title = format!("ticker {i}");
        history.retitle(&state, &tab).unwrap();
    }
    let lines = fs::read_to_string(&path).unwrap().lines().count();
    assert!(lines <= 1_001, "{lines} lines for one visit");
    let read = History::open(&path, NOW).unwrap();
    let found = read.search(&state.active_space_id, "ticker", NOW, 5);
    assert_eq!(found[0].title, "ticker 2499");
}
