use serde_json::{Value, json};
use suvo_model::{Icon, ShieldState, Space, Split, State, Tab};

fn tab(id: &str, url: &str, title: &str, loading: bool) -> Tab {
    Tab {
        id: id.into(),
        url: url.into(),
        title: title.into(),
        favicon: None,
        loading,
    }
}

fn example() -> State {
    State {
        active_space_id: "s1".into(),
        compact: false,
        spaces: vec![Space {
            id: "s1".into(),
            name: "Personal".into(),
            color: "#7c6cf2".into(),
            icon: Icon::Home,
            pinned: vec![tab("t1", "https://example.org/", "Example", false)],
            tabs: vec![tab("t2", "https://rust-lang.org/", "Rust", true)],
            active_tab_id: Some("t2".into()),
            split: None,
            bookmarks: Default::default(),
            history: true,
            storage: None,
        }],
        shield: ShieldState {
            enabled: true,
            off_sites: Vec::new(),
            blocked_on_active_tab: 12,
        },
        protected_content: false,
        glass: true,
        security_updates: false,
        new_versions: false,
        shared_storage: None,
        ..State::default()
    }
}

/// The session file's format: a change here breaks the profiles users have.
const SESSION_JSON: &str = r##"{
  "activeSpaceId": "s1",
  "compact": false,
  "spaces": [
    {
      "id": "s1",
      "name": "Personal",
      "color": "#7c6cf2",
      "icon": "home",
      "pinned": [ { "id": "t1", "url": "https://example.org/", "title": "Example", "favicon": null, "loading": false } ],
      "tabs": [ { "id": "t2", "url": "https://rust-lang.org/", "title": "Rust", "favicon": null, "loading": true } ],
      "activeTabId": "t2",
      "split": null
    }
  ],
  "shield": { "enabled": true, "blockedOnActiveTab": 12 }
}"##;

#[test]
fn the_session_format_is_stable() {
    let expected: Value = serde_json::from_str(SESSION_JSON).unwrap();
    assert_eq!(serde_json::to_value(example()).unwrap(), expected);
}

#[test]
fn state_round_trips() {
    let state = example();
    let json = serde_json::to_string(&state).unwrap();
    assert_eq!(serde_json::from_str::<State>(&json).unwrap(), state);
}

#[test]
fn split_serializes_as_object() {
    let split = Split {
        left: "t1".into(),
        right: "t2".into(),
        ratio: 0.5,
    };
    assert_eq!(
        serde_json::to_value(split).unwrap(),
        json!({ "left": "t1", "right": "t2", "ratio": 0.5 })
    );
}

#[test]
fn all_icons_deserialize() {
    for name in [
        "home", "work", "code", "star", "heart", "book", "music", "globe",
    ] {
        let icon: Icon = serde_json::from_value(json!(name)).unwrap();
        assert_eq!(serde_json::to_value(icon).unwrap(), json!(name));
    }
}
