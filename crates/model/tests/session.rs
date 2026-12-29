use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use suvo_model::{
    Appearance, Command, Icon, SearchEngine, Space, Split, State, Tab, resolve_input,
};

/// A fresh, empty directory under the system temp dir, removed again on drop.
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
    let dir = std::env::temp_dir().join(format!("suvo-model-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&dir).unwrap();
    TempDir(dir)
}

fn sample_state() -> State {
    let mut state = State::default();
    state
        .apply(Command::NewTab {
            input: Some("example.org".into()),
        })
        .unwrap();
    state.apply(Command::SetCompact { compact: true }).unwrap();
    state
}

#[test]
fn save_then_load_round_trips() {
    let dir = temp_dir();
    let path = dir.join("session.json");
    let state = sample_state();
    state.save(&path, None).unwrap();
    assert_eq!(load(&path), state);
}

#[test]
fn save_writes_json_and_leaves_no_temp_file() {
    let dir = temp_dir();
    let path = dir.join("session.json");
    State::default().save(&path, None).unwrap();
    sample_state().save(&path, None).unwrap();
    let json: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(json["compact"], true);
    let names: Vec<_> = fs::read_dir(&dir.0)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names, ["session.json"]);
}

#[cfg(unix)]
#[test]
fn the_session_file_is_private_to_the_user() {
    use std::os::unix::fs::PermissionsExt;
    let dir = temp_dir();
    let path = dir.join("session.json");
    // A leftover temp file from a crash, readable by others, must not pass its mode on.
    fs::write(dir.join("session.json.tmp"), "{}").unwrap();
    fs::set_permissions(
        dir.join("session.json.tmp"),
        fs::Permissions::from_mode(0o644),
    )
    .unwrap();
    sample_state().save(&path, None).unwrap();
    let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
}

#[test]
fn missing_file_loads_the_default_state() {
    let dir = temp_dir();
    let path = dir.join("session.json");
    let state = load(&path);
    assert_eq!(state.spaces.len(), 1);
    assert_eq!(state.spaces[0].name, "Personal");
    assert!(!path.exists());
}

#[test]
fn corrupt_file_loads_default_and_is_kept_as_bak() {
    let dir = temp_dir();
    let path = dir.join("session.json");
    fs::write(&path, "{ not json").unwrap();
    let state = load(&path);
    assert_eq!(state.spaces.len(), 1);
    assert_eq!(state.spaces[0].name, "Personal");
    assert_eq!(
        fs::read_to_string(dir.join("session.json.bak")).unwrap(),
        "{ not json"
    );
    assert!(!path.exists());
}

#[test]
fn a_file_without_spaces_counts_as_corrupt() {
    let dir = temp_dir();
    let path = dir.join("session.json");
    let mut state = sample_state();
    state.spaces.clear();
    fs::write(&path, serde_json::to_string(&state).unwrap()).unwrap();
    assert_eq!(load(&path).spaces.len(), 1);
    assert!(dir.join("session.json.bak").exists());
}

#[test]
fn an_unknown_active_space_becomes_the_first() {
    let mut state = sample_state();
    state.active_space_id = "gone".into();
    let loaded = round_trip(&state);
    assert_eq!(loaded.active_space_id, state.spaces[0].id);
    assert_eq!(loaded.spaces, state.spaces);
}

#[test]
fn non_utf8_file_counts_as_corrupt() {
    let dir = temp_dir();
    let path = dir.join("session.json");
    fs::write(&path, [0xff, 0xfe, 0x00]).unwrap();
    assert_eq!(load(&path).spaces[0].name, "Personal");
    assert_eq!(
        fs::read(dir.join("session.json.bak")).unwrap(),
        [0xff, 0xfe, 0x00]
    );
}

fn tab(id: &str, url: &str) -> Tab {
    Tab {
        id: id.into(),
        url: url.into(),
        title: id.into(),
        favicon: None,
        loading: false,
    }
}

fn space(id: &str, pinned: Vec<Tab>, tabs: Vec<Tab>) -> Space {
    Space {
        id: id.into(),
        name: id.into(),
        color: "#112233".into(),
        icon: Icon::Home,
        pinned,
        tabs,
        active_tab_id: None,
        split: None,
        bookmarks: Default::default(),
        history: true,
        storage: None,
    }
}

/// Writes `state` to a session file without going through `save`, then loads it.
fn round_trip(state: &State) -> State {
    let dir = temp_dir();
    let path = dir.join("session.json");
    fs::write(&path, serde_json::to_string(state).unwrap()).unwrap();
    load(&path)
}

fn state_with(spaces: Vec<Space>) -> State {
    State {
        active_space_id: spaces[0].id.clone(),
        spaces,
        ..State::default()
    }
}

#[test]
fn restored_tab_urls_other_than_http_https_or_about_blank_become_about_blank() {
    let urls = [
        "https://example.org/",
        "http://example.org/a",
        "about:blank",
        "javascript:alert(1)",
        "file:///etc/passwd",
        "data:text/html,x",
        "chrome://settings",
        "devtools://devtools",
        "view-source:https://example.org",
        "about:config",
        "https://",
        "http://x.org/\njavascript:x",
        "https://example.org/\u{202E}gpj.exe",
        "https://:80",
        "https://@",
        " https://example.org",
        "",
        "https://\\",
        "https://[x",
        "https://[::1]junk",
        "https://x.org:99999",
        "https:evil.org",
        "https:/evil.org",
        "http:\\\\evil.org",
        "https:///x",
        "https://\\x.org",
        "HTTP:javascript:alert(1)",
    ];
    let tabs = urls
        .iter()
        .enumerate()
        .map(|(i, url)| tab(&format!("t{i}"), url))
        .collect();
    let loaded = round_trip(&state_with(vec![space(
        "s",
        vec![tab("p", "file:///x")],
        tabs,
    )]));
    let got: Vec<&str> = loaded.spaces[0]
        .tabs
        .iter()
        .map(|t| t.url.as_str())
        .collect();
    let mut want = vec!["about:blank"; urls.len()];
    want[..3].copy_from_slice(&[
        "https://example.org/",
        "http://example.org/a",
        "about:blank",
    ]);
    assert_eq!(got, want);
    assert_eq!(loaded.spaces[0].pinned[0].url, "about:blank");
}

#[test]
fn restored_stale_active_tab_and_split_are_cleared() {
    let mut s = space(
        "s",
        vec![],
        vec![tab("a", "about:blank"), tab("b", "about:blank")],
    );
    s.active_tab_id = Some("gone".into());
    s.split = Some(Split {
        left: "a".into(),
        right: "gone".into(),
        ratio: 0.5,
    });
    let loaded = round_trip(&state_with(vec![s]));
    assert_eq!(
        loaded.spaces[0].active_tab_id.as_deref(),
        Some("a"),
        "falls back to the first tab"
    );
    assert_eq!(loaded.spaces[0].split, None);
}

#[test]
fn restored_valid_active_tab_and_split_stay() {
    let mut s = space(
        "s",
        vec![tab("a", "about:blank")],
        vec![tab("b", "about:blank")],
    );
    s.active_tab_id = Some("a".into());
    s.split = Some(Split {
        left: "a".into(),
        right: "b".into(),
        ratio: 0.3,
    });
    let state = state_with(vec![s]);
    assert_eq!(round_trip(&state), state);
}

#[test]
fn restored_invalid_split_is_cleared_and_ratio_clamped() {
    let mut same = space("s1", vec![], vec![tab("a", "about:blank")]);
    same.split = Some(Split {
        left: "a".into(),
        right: "a".into(),
        ratio: 0.5,
    });
    let mut wide = space(
        "s2",
        vec![],
        vec![tab("b", "about:blank"), tab("c", "about:blank")],
    );
    wide.split = Some(Split {
        left: "b".into(),
        right: "c".into(),
        ratio: 5.0,
    });
    let loaded = round_trip(&state_with(vec![same, wide]));
    assert_eq!(loaded.spaces[0].split, None);
    assert_eq!(loaded.spaces[1].split.as_ref().unwrap().ratio, 0.8);
}

#[test]
fn restored_duplicate_ids_are_dropped_keeping_the_first() {
    let first = space(
        "s",
        vec![tab("a", "https://a.org/")],
        vec![tab("b", "about:blank")],
    );
    let dup_space = space("s", vec![], vec![tab("x", "about:blank")]);
    let other = space(
        "o",
        vec![],
        vec![
            tab("a", "https://dup.org/"),
            tab("c", "about:blank"),
            tab("c", "about:blank"),
        ],
    );
    let loaded = round_trip(&state_with(vec![first, dup_space, other]));
    let ids: Vec<&str> = loaded.spaces.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, ["s", "o"]);
    assert_eq!(loaded.spaces[0].pinned[0].url, "https://a.org/");
    let other_tabs: Vec<&str> = loaded.spaces[1]
        .tabs
        .iter()
        .map(|t| t.id.as_str())
        .collect();
    assert_eq!(other_tabs, ["c"]);
}

#[test]
fn restored_invalid_colour_falls_back_to_the_default() {
    let mut s = space("s", vec![], vec![]);
    s.color = "red".into();
    let loaded = round_trip(&state_with(vec![s]));
    assert_eq!(loaded.spaces[0].color, State::default().spaces[0].color);
}

#[test]
fn restored_upper_case_scheme_survives_serialized() {
    let state = state_with(vec![space("s", vec![], vec![tab("a", "HTTPS://x.org")])]);
    let loaded = round_trip(&state);
    assert_eq!(loaded.spaces[0].tabs[0].url, "https://x.org/");
}

#[test]
fn restored_duplicate_tab_ids_within_one_space_are_dropped() {
    let s = space(
        "s",
        vec![tab("a", "https://pinned.org/")],
        vec![
            tab("a", "https://tab.org/"),
            tab("b", "about:blank"),
            tab("b", "about:blank"),
        ],
    );
    let loaded = round_trip(&state_with(vec![s]));
    let s = &loaded.spaces[0];
    assert_eq!(s.pinned.len(), 1);
    assert_eq!(s.pinned[0].url, "https://pinned.org/");
    let tabs: Vec<&str> = s.tabs.iter().map(|t| t.id.as_str()).collect();
    assert_eq!(tabs, ["b"]);
}

#[test]
fn restored_space_with_tabs_but_no_active_tab_activates_the_first() {
    let pinned_first = space(
        "s1",
        vec![tab("p", "about:blank")],
        vec![tab("t", "about:blank")],
    );
    let tabs_only = space(
        "s2",
        vec![],
        vec![tab("u", "about:blank"), tab("v", "about:blank")],
    );
    let empty = space("s3", vec![], vec![]);
    let loaded = round_trip(&state_with(vec![pinned_first, tabs_only, empty]));
    assert_eq!(loaded.spaces[0].active_tab_id.as_deref(), Some("p"));
    assert_eq!(loaded.spaces[1].active_tab_id.as_deref(), Some("u"));
    assert_eq!(loaded.spaces[2].active_tab_id, None);
}

#[test]
fn restored_favicon_that_is_not_a_data_image_url_is_dropped() {
    let favicons = [
        Some("data:image/png;base64,AAAA"),
        Some("DATA:Image/png;base64,AAAA"),
        Some("https://evil.org/f.ico"),
        Some("data:text/html,<b>x</b>"),
        Some("javascript:alert(1)"),
        None,
    ];
    let tabs = favicons
        .iter()
        .enumerate()
        .map(|(i, f)| Tab {
            favicon: f.map(Into::into),
            ..tab(&format!("t{i}"), "about:blank")
        })
        .collect();
    let loaded = round_trip(&state_with(vec![space("s", vec![], tabs)]));
    let got: Vec<Option<&str>> = loaded.spaces[0]
        .tabs
        .iter()
        .map(|t| t.favicon.as_deref())
        .collect();
    assert_eq!(
        got,
        [
            Some("data:image/png;base64,AAAA"),
            Some("DATA:Image/png;base64,AAAA"),
            None,
            None,
            None,
            None
        ]
    );
}

#[test]
fn restored_url_is_stored_serialized_with_the_host_chromium_loads() {
    let state = state_with(vec![space(
        "s",
        vec![],
        vec![
            tab("a", "https://x.org\\@evil.org"),
            tab("b", "https://münchen.de"),
        ],
    )]);
    let loaded = round_trip(&state);
    let got: Vec<&str> = loaded.spaces[0]
        .tabs
        .iter()
        .map(|t| t.url.as_str())
        .collect();
    assert_eq!(
        got,
        ["https://x.org/@evil.org", "https://xn--mnchen-3ya.de/"]
    );
}

#[test]
fn restored_url_is_loaded_exactly_when_the_same_text_typed_is_loaded() {
    let urls = [
        "https://example.org/",
        "HTTPS://EXAMPLE.org",
        "https://x.org\\@evil.org",
        "https://münchen.de",
        "https://u@x.org:80/",
        "https:evil.org",
        "https:/evil.org",
        "http:\\\\evil.org",
        "https:///x",
        "https://\\x.org",
        "https://",
        "https://:80",
        "https://@",
        "https://x.org:99999",
        "HTTP:javascript:alert(1)",
    ];
    let tabs = urls
        .iter()
        .enumerate()
        .map(|(i, url)| tab(&format!("t{i}"), url))
        .collect();
    let loaded = round_trip(&state_with(vec![space("s", vec![], tabs)]));
    for (url, tab) in urls.iter().zip(&loaded.spaces[0].tabs) {
        let typed = resolve_input(url, SearchEngine::default());
        let want = if typed == SearchEngine::default().search_url(url) {
            "about:blank"
        } else {
            typed.as_str()
        };
        assert_eq!(tab.url, want, "{url:?}");
    }
}

#[test]
fn bookmarks_and_the_history_switch_round_trip_and_are_sanitized() {
    let mut state = State::default();
    state
        .apply(Command::NewTab {
            input: Some("https://example.org/".into()),
        })
        .unwrap();
    state.apply(Command::ToggleBookmark).unwrap();
    state.apply(Command::SetHistory { enabled: false }).unwrap();
    let dir = temp_dir();
    let path = dir.join("session.json");
    state.save(&path, None).unwrap();
    assert_eq!(load(&path), state);

    let mut bad = state.clone();
    let mut mark = bad.spaces[0].bookmarks[0].clone();
    Arc::make_mut(&mut bad.spaces[0].bookmarks).push(mark.clone()); // duplicate id
    mark.id = "other".into();
    mark.url = "javascript:alert(1)".into();
    Arc::make_mut(&mut bad.spaces[0].bookmarks).push(mark.clone());
    mark.id = "blank".into();
    mark.url = "about:blank".into();
    Arc::make_mut(&mut bad.spaces[0].bookmarks).push(mark);
    bad.save(&path, None).unwrap();
    let read = load(&path);
    assert_eq!(read.spaces[0].bookmarks, state.spaces[0].bookmarks);
}

#[test]
fn an_old_session_without_bookmarks_loads_with_history_on() {
    let dir = temp_dir();
    let path = dir.join("session.json");
    fs::write(
        &path,
        r##"{"activeSpaceId":"s1","compact":false,"spaces":[{"id":"s1","name":"P","color":"#112233","icon":"home","pinned":[],"tabs":[],"activeTabId":null,"split":null}],"shield":{"enabled":true,"blockedOnActiveTab":0}}"##,
    )
    .unwrap();
    let state = load(&path);
    assert!(state.spaces[0].bookmarks.is_empty());
    assert!(state.spaces[0].history);
}

#[test]
fn only_a_profile_without_a_session_gets_the_onboarding() {
    let dir = std::env::temp_dir().join(format!("model-onboarding-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("session.json");
    let mut state = load(&path);
    assert!(state.onboarding, "first run");
    // Closed before it was finished: it comes back.
    state.save(&path, None).unwrap();
    assert!(load(&path).onboarding);
    state
        .apply(Command::SetSearchEngine {
            engine: SearchEngine::Kagi,
        })
        .unwrap();
    let appearance = Appearance::Dark;
    state.apply(Command::SetAppearance { appearance }).unwrap();
    state.apply(Command::FinishOnboarding).unwrap();
    state.save(&path, None).unwrap();
    let state = load(&path);
    assert!(!state.onboarding);
    assert_eq!(state.search_engine, SearchEngine::Kagi);
    assert_eq!(state.appearance, Appearance::Dark);
    // A corrupt file loses the choices, so it asks again.
    std::fs::write(&path, "{").unwrap();
    assert!(load(&path).onboarding);
    // A session from before the settings existed: no onboarding, the defaults.
    let old = serde_json::to_string(&State::default()).unwrap();
    assert!(!old.contains("onboarding") && !old.contains("developerMode"));
    assert!(!old.contains("searchEngine") && !old.contains("appearance"));
    std::fs::write(&path, old).unwrap();
    assert!(!load(&path).onboarding);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn closed_tabs_are_not_in_the_session_json() {
    let mut state = State::default();
    let input = Some("https://closed.example/".into());
    state.apply(Command::NewTab { input }).unwrap();
    let tab_id = state.spaces[0].tabs[0].id.clone();
    state.apply(Command::CloseTab { tab_id }).unwrap();
    assert_eq!(state.closed.len(), 1);
    let json = serde_json::to_string(&state).unwrap();
    assert!(!json.contains("closed"), "{json}");
    assert!(
        serde_json::from_str::<State>(&json)
            .unwrap()
            .closed
            .is_empty()
    );
}

/// Reads the state as a start does.
fn load(path: &std::path::Path) -> State {
    let loaded = State::load(path).unwrap();
    loaded.repair.run(&loaded.state, path).unwrap();
    loaded.state
}
