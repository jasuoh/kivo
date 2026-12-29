//! Tabs and bookmarks survive files of another version and damaged ones.

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{Value, json};
use suvo_model::{Bookmark, Command, Icon, Loaded, State};

struct Start {
    state: State,
    damaged: bool,
}

/// A profile folder of its own, removed again on drop.
struct Profile(PathBuf);

impl Drop for Profile {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Profile {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("suvo-recovery-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    /// Reads the state as a start does; returns also whether something was damaged.
    fn load(&self) -> Start {
        let path = self.path("session.json");
        let Loaded {
            state,
            damaged,
            repair,
        } = State::load(&path).unwrap();
        repair.run(&state, &path).unwrap();
        Start { state, damaged }
    }

    fn save(&self, state: &State, written: Option<&State>) {
        state.save(&self.path("session.json"), written).unwrap();
    }

    fn json(&self, name: &str) -> Value {
        serde_json::from_slice(&fs::read(self.path(name)).unwrap()).unwrap()
    }

    fn edit(&self, name: &str, edit: impl FnOnce(&mut Value)) {
        let mut json = self.json(name);
        edit(&mut json);
        fs::write(self.path(name), json.to_string()).unwrap();
    }

    fn names(&self) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(&self.0)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }
}

fn mark(id: &str) -> Bookmark {
    Bookmark {
        id: id.into(),
        url: format!("https://{id}.example/"),
        title: id.into(),
    }
}

/// Two spaces with a tab and a bookmark each, the second with its own logins.
fn two_spaces() -> State {
    let mut state = State::default();
    let tab = |url: &str| Command::NewTab {
        input: Some(url.into()),
    };
    state.apply(tab("https://one.example/")).unwrap();
    state.spaces[0].bookmarks = vec![mark("a")].into();
    let space = Command::NewSpace {
        name: "Work".into(),
        color: "#112233".into(),
        icon: Icon::Work,
        isolated: true,
    };
    state.apply(space).unwrap();
    state.apply(tab("https://two.example/")).unwrap();
    state.spaces[1].bookmarks = vec![mark("b")].into();
    state
}

#[test]
fn values_of_a_newer_version_cost_only_themselves() {
    let profile = Profile::new();
    let mut state = two_spaces();
    state.protected_content = true;
    profile.save(&state, None);
    profile.edit("session.json", |json| {
        json["spaces"][0]["icon"] = "rocket".into();
        json["spaces"][1]["tabs"][0]["favicon"] = json!({ "png": "x" });
        json["searchEngine"] = "ecosia".into();
        json["shield"] = "strict".into();
        json["somethingNew"] = json!([1, 2]);
    });
    let old = fs::read(profile.path("session.json")).unwrap();

    let loaded = profile.load();
    assert!(loaded.damaged);
    let mut want = state;
    want.spaces[0].icon = Icon::Home;
    assert_eq!(loaded.state, want);
    assert_eq!(fs::read(profile.path("session.json.bak")).unwrap(), old);

    let again = profile.load();
    assert!(!again.damaged, "said once");
    assert_eq!(again.state, want);
}

#[test]
fn unreadable_settings_fall_back_to_the_private_choice() {
    let profile = Profile::new();
    let mut state = two_spaces();
    state.shared_storage = Some(uuid::Uuid::new_v4().to_string());
    profile.save(&state, None);
    profile.edit("session.json", |json| {
        json["spaces"][1]["storage"] = 7.into();
        json["spaces"][1]["history"] = "sometimes".into();
        json["sharedStorage"] = 7.into();
        json["protectedContent"] = "yes".into();
        json["securityUpdates"] = 1.into();
        json["newVersions"] = "yes".into();
    });
    let read = profile.load().state;
    let own = read.spaces[1].storage.as_ref();
    assert!(own.is_some(), "never the logins of the other spaces");
    assert_ne!(own, state.spaces[1].storage.as_ref());
    assert!(!read.spaces[1].history && read.spaces[0].history);
    assert!(read.shared_storage.is_some() && read.shared_storage != state.shared_storage);
    assert!(!read.protected_content && !read.security_updates && !read.new_versions);
}

#[test]
fn damaged_tabs_and_spaces_are_left_out_alone() {
    let profile = Profile::new();
    let state = two_spaces();
    profile.save(&state, None);
    profile.edit("session.json", |json| {
        let spaces = json["spaces"].as_array_mut().unwrap();
        spaces.push(json!("junk"));
        let tabs = spaces[0]["tabs"].as_array_mut().unwrap();
        tabs.push(json!({ "id": "x", "title": "no address" }));
        tabs.push(Value::Null);
    });
    assert_eq!(profile.load().state, state);
}

#[test]
fn bookmarks_have_their_own_file_and_are_written_only_when_they_change() {
    let profile = Profile::new();
    let mut state = two_spaces();
    profile.save(&state, None);
    assert_eq!(profile.names(), ["bookmarks.json", "session.json"]);
    assert!(
        !profile
            .json("session.json")
            .to_string()
            .contains("a.example")
    );
    assert_eq!(profile.load().state, state);

    let written = state.clone();
    fs::write(profile.path("bookmarks.json"), "untouched").unwrap();
    state.compact = true;
    profile.save(&state, Some(&written));
    let bytes = fs::read(profile.path("bookmarks.json")).unwrap();
    assert_eq!(bytes, b"untouched");

    let written = state.clone();
    Arc::make_mut(&mut state.spaces[0].bookmarks).push(mark("c"));
    profile.save(&state, Some(&written));
    assert_eq!(profile.load().state, state);
}

#[test]
fn bookmarks_of_an_older_session_move_to_the_new_file() {
    let profile = Profile::new();
    let mut state = two_spaces();
    profile.save(&state, None);
    // The user went back to the older version: it wrote its own bookmark into the session.
    profile.edit("session.json", |json| {
        json["spaces"][0]["bookmarks"] = json!([mark("a"), mark("new")]);
    });
    let loaded = profile.load();
    assert!(!loaded.damaged);
    Arc::make_mut(&mut state.spaces[0].bookmarks).push(mark("new"));
    assert_eq!(loaded.state, state);
    // Safe on the disk before the browser goes on.
    assert!(
        !profile
            .json("session.json")
            .to_string()
            .contains("bookmarks")
    );
    assert_eq!(profile.load().state, state);
}

#[test]
fn a_lost_session_does_not_take_the_bookmarks_with_it() {
    for damage in [Some("{ not json"), None] {
        let profile = Profile::new();
        profile.save(&two_spaces(), None);
        match damage {
            Some(text) => fs::write(profile.path("session.json"), text).unwrap(),
            None => fs::remove_file(profile.path("session.json")).unwrap(),
        }
        // Also when the browser quits without a change.
        for _ in 0..2 {
            let state = profile.load().state;
            assert!(state.onboarding);
            let mut urls: Vec<_> = state.spaces[0].bookmarks.iter().map(|b| &b.url).collect();
            urls.sort();
            assert_eq!(urls, ["https://a.example/", "https://b.example/"]);
        }
    }
}

#[test]
fn damaged_bookmarks_come_back_from_the_newest_copy() {
    let profile = Profile::new();
    let mut state = two_spaces();
    // Five starts, each with one more bookmark.
    for n in 0..5 {
        let written = state.clone();
        Arc::make_mut(&mut state.spaces[0].bookmarks).push(mark(&format!("n{n}")));
        profile.save(&state, (n > 0).then_some(&written));
        profile.load();
        profile.load();
    }
    let copies = profile
        .names()
        .iter()
        .filter(|n| n.contains(".copy"))
        .count();
    assert_eq!(copies, 3, "{:?}", profile.names());

    fs::write(profile.path("bookmarks.json"), "").unwrap();
    let loaded = profile.load();
    assert!(loaded.damaged);
    assert_eq!(loaded.state, state);
    assert!(!profile.load().damaged);

    // One bad entry: the good ones are newer than any copy.
    let id = state.spaces[0].id.clone();
    profile.edit("bookmarks.json", |json| {
        json[&id] = json!([mark("latest"), { "url": 5 }]);
    });
    let loaded = profile.load();
    assert!(loaded.damaged);
    assert_eq!(loaded.state.spaces[0].bookmarks[..], [mark("latest")]);
    assert_eq!(loaded.state.spaces[1].bookmarks[..], [mark("b")]);
}

#[test]
fn a_deleted_space_leaves_no_bookmarks_behind() {
    let profile = Profile::new();
    let mut state = two_spaces();
    profile.save(&state, None);
    profile.load();
    assert!(profile.names().iter().any(|n| n.contains(".copy")));
    let written = state.clone();
    let space_id = state.spaces[1].id.clone();
    state.apply(Command::DeleteSpace { space_id }).unwrap();
    profile.save(&state, Some(&written));
    let path = profile.path("session.json");
    state.forget_deleted_spaces(&path, &written).unwrap();
    for name in profile.names() {
        let text = fs::read_to_string(profile.path(&name)).unwrap();
        assert!(!text.contains("b.example"), "{name}: {text}");
    }
}

#[test]
fn bookmarks_of_a_space_the_session_lacks_go_to_no_other_space_but_to_the_backup() {
    // Also when the space that is left has no bookmarks.
    for first in [vec![mark("a")], vec![]] {
        let profile = Profile::new();
        let mut state = two_spaces();
        state.spaces[0].bookmarks = first.into();
        profile.save(&state, None);
        profile.load();
        profile.edit("session.json", |json| {
            json["spaces"].as_array_mut().unwrap().pop();
            json["activeSpaceId"] = json["spaces"][0]["id"].clone();
        });
        let read = profile.load();
        assert_eq!(read.state.spaces, state.spaces[..1]);
        assert!(read.damaged);
        let backup = profile.json("bookmarks.json.bak").to_string();
        assert!(backup.contains("b.example"));
        assert!(!profile.load().damaged, "said once");

        // Another space goes: the backup is all that is left of this one.
        let mut state = read.state;
        let space = Command::NewSpace {
            name: "Other".into(),
            color: "#112233".into(),
            icon: Icon::Work,
            isolated: false,
        };
        state.apply(space).unwrap();
        let written = state.clone();
        let space_id = state.active_space_id.clone();
        state.apply(Command::DeleteSpace { space_id }).unwrap();
        let path = profile.path("session.json");
        state.forget_deleted_spaces(&path, &written).unwrap();
        assert!(profile.path("bookmarks.json.bak").exists());
    }
}

#[test]
fn a_crash_between_the_two_writes_costs_only_the_last_change() {
    let profile = Profile::new();
    let mut state = two_spaces();
    profile.save(&state, None);
    let old = fs::read(profile.path("session.json")).unwrap();
    let written = state.clone();
    Arc::make_mut(&mut state.spaces[0].bookmarks).push(mark("c"));
    state.compact = true;
    profile.save(&state, Some(&written));
    fs::write(profile.path("session.json"), old).unwrap();
    state.compact = false;
    assert_eq!(profile.load().state, state);
}

#[test]
fn lost_bookmarks_come_back_from_a_copy() {
    let profile = Profile::new();
    let state = two_spaces();
    profile.save(&state, None);
    profile.load();
    fs::remove_file(profile.path("bookmarks.json")).unwrap();
    let read = profile.load();
    assert!(read.damaged);
    assert_eq!(read.state, state);

    // Not even a copy: said once, too.
    fs::remove_file(profile.path("bookmarks.json")).unwrap();
    fs::write(profile.path("bookmarks.json.copy"), "damaged").unwrap();
    assert!(profile.load().damaged);
    assert!(!profile.load().damaged);
}

#[test]
fn a_copy_that_cannot_be_written_costs_no_older_one() {
    let profile = Profile::new();
    let mut state = two_spaces();
    profile.save(&state, None);
    profile.load();
    let copy = fs::read(profile.path("bookmarks.json.copy")).unwrap();
    let written = state.clone();
    Arc::make_mut(&mut state.spaces[0].bookmarks).push(mark("c"));
    profile.save(&state, Some(&written));
    fs::create_dir(profile.path("bookmarks.json.copy.tmp")).unwrap();
    for _ in 0..3 {
        assert_eq!(profile.load().state, state);
    }
    assert_eq!(fs::read(profile.path("bookmarks.json.copy")).unwrap(), copy);
}

#[test]
fn bookmarks_that_cannot_be_read_stop_the_run_from_saving() {
    let profile = Profile::new();
    profile.save(&State::default(), None);
    // Reading a directory is neither "missing" nor "damaged".
    fs::create_dir(profile.path("bookmarks.json")).unwrap();
    assert!(State::load(&profile.path("session.json")).is_err());
}

#[cfg(unix)]
#[test]
fn every_file_is_private_to_the_user() {
    use std::os::unix::fs::PermissionsExt;
    let profile = Profile::new();
    profile.save(&two_spaces(), None);
    profile.load();
    fs::write(profile.path("session.json"), "{").unwrap();
    profile.load();
    assert!(profile.names().len() >= 3);
    for name in profile.names() {
        let mode = fs::metadata(profile.path(&name)).unwrap().permissions();
        assert_eq!(mode.mode() & 0o777, 0o600, "{name}");
    }
}

#[test]
fn one_unreadable_extension_costs_no_other() {
    let profile = Profile::new();
    profile.save(&two_spaces(), None);
    profile.edit("session.json", |json| {
        json["extensions"] = serde_json::json!([{ "folder": "/ext/react" }, { "folder": 7 }]);
    });
    let read = profile.load().state;
    let folders: Vec<_> = read.extensions.iter().map(|e| &e.folder[..]).collect();
    assert_eq!(folders, ["/ext/react"]);
    assert!(!read.developer_mode, "it does not load on its own");
}

#[test]
fn sites_without_blocking_survive_a_restart_and_a_damaged_file() {
    let profile = Profile::new();
    let mut state = two_spaces();
    state.shield.enabled = false;
    state.shield.off_sites = vec!["a.example".into(), "[::1]".into()];
    profile.save(&state, None);
    assert_eq!(profile.load().state.shield, state.shield);
    profile.edit("session.json", |json| {
        json["shield"]["offSites"] = serde_json::json!([
            "a.example",
            7,
            "https://b.example/x",
            "a.example",
            "",
            "[::1]"
        ]);
    });
    assert_eq!(profile.load().state.shield, state.shield);
}
