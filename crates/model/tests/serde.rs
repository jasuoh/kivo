use kivo_model::{AppMessage, Command, Icon, ShieldState, Space, Split, State, Tab};
use serde_json::{Value, json};

fn tab(id: &str, url: &str, title: &str, loading: bool) -> Tab {
    Tab {
        id: id.into(),
        url: url.into(),
        title: title.into(),
        favicon: None,
        loading,
    }
}

fn contract_example() -> State {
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
            bookmarks: Vec::new(),
            history: true,
            storage: None,
        }],
        shield: ShieldState {
            enabled: true,
            blocked_on_active_tab: 12,
        },
        protected_content: false,
        glass: true,
        security_updates: false,
        shared_storage: None,
        ..State::default()
    }
}

/// Copied verbatim from the `state` example in docs/contracts/bridge.md.
const CONTRACT_STATE_JSON: &str = r##"{
  "type": "state",
  "state": {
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
  }
}"##;

#[test]
fn state_message_matches_contract_example() {
    let msg = AppMessage::State {
        state: contract_example(),
    };
    let expected: Value = serde_json::from_str(CONTRACT_STATE_JSON).unwrap();
    assert_eq!(serde_json::to_value(&msg).unwrap(), expected);
}

#[test]
fn state_round_trips() {
    let state = contract_example();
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
fn error_message_matches_contract() {
    let msg = AppMessage::Error {
        message: "boom".into(),
    };
    assert_eq!(
        serde_json::to_value(msg).unwrap(),
        json!({ "type": "error", "message": "boom" })
    );
}

fn cmd(v: Value) -> Command {
    serde_json::from_value(v).unwrap()
}

#[test]
fn ready() {
    assert_eq!(cmd(json!({ "type": "ready" })), Command::Ready);
}

#[test]
fn navigate() {
    assert_eq!(
        cmd(json!({ "type": "navigate", "input": "rust" })),
        Command::Navigate {
            input: "rust".into()
        }
    );
}

#[test]
fn new_tab_with_and_without_input() {
    assert_eq!(
        cmd(json!({ "type": "newTab", "input": "example.org" })),
        Command::NewTab {
            input: Some("example.org".into())
        }
    );
    assert_eq!(
        cmd(json!({ "type": "newTab" })),
        Command::NewTab { input: None }
    );
}

#[test]
fn activate_tab() {
    assert_eq!(
        cmd(json!({ "type": "activateTab", "tabId": "t1" })),
        Command::ActivateTab {
            tab_id: "t1".into()
        }
    );
}

#[test]
fn close_tab() {
    assert_eq!(
        cmd(json!({ "type": "closeTab", "tabId": "t1" })),
        Command::CloseTab {
            tab_id: "t1".into()
        }
    );
}

#[test]
fn move_tab() {
    assert_eq!(
        cmd(
            json!({ "type": "moveTab", "tabId": "t1", "toSpaceId": "s2", "index": 3, "pinned": true })
        ),
        Command::MoveTab {
            tab_id: "t1".into(),
            to_space_id: "s2".into(),
            index: 3,
            pinned: true
        }
    );
}

#[test]
fn new_space() {
    assert_eq!(
        cmd(json!({ "type": "newSpace", "name": "Work", "color": "#112233", "icon": "work" })),
        Command::NewSpace {
            name: "Work".into(),
            color: "#112233".into(),
            icon: Icon::Work,
            isolated: true,
        }
    );
}

#[test]
fn new_space_rejects_unknown_icon() {
    let r = serde_json::from_value::<Command>(
        json!({ "type": "newSpace", "name": "W", "color": "#112233", "icon": "rocket" }),
    );
    assert!(r.is_err());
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

#[test]
fn activate_space() {
    assert_eq!(
        cmd(json!({ "type": "activateSpace", "spaceId": "s1" })),
        Command::ActivateSpace {
            space_id: "s1".into()
        }
    );
}

#[test]
fn update_space_with_all_or_no_optional_fields() {
    assert_eq!(
        cmd(
            json!({ "type": "updateSpace", "spaceId": "s1", "name": "N", "color": "#000000", "icon": "star" })
        ),
        Command::UpdateSpace {
            space_id: "s1".into(),
            name: Some("N".into()),
            color: Some("#000000".into()),
            icon: Some(Icon::Star)
        }
    );
    assert_eq!(
        cmd(json!({ "type": "updateSpace", "spaceId": "s1" })),
        Command::UpdateSpace {
            space_id: "s1".into(),
            name: None,
            color: None,
            icon: None
        }
    );
}

#[test]
fn delete_space() {
    assert_eq!(
        cmd(json!({ "type": "deleteSpace", "spaceId": "s1" })),
        Command::DeleteSpace {
            space_id: "s1".into()
        }
    );
}

#[test]
fn set_compact() {
    assert_eq!(
        cmd(json!({ "type": "setCompact", "compact": true })),
        Command::SetCompact { compact: true }
    );
}

#[test]
fn split_set_and_clear() {
    assert_eq!(
        cmd(json!({ "type": "split", "split": { "left": "t1", "right": "t2", "ratio": 0.4 } })),
        Command::Split {
            split: Some(Split {
                left: "t1".into(),
                right: "t2".into(),
                ratio: 0.4
            })
        }
    );
    assert_eq!(
        cmd(json!({ "type": "split", "split": null })),
        Command::Split { split: None }
    );
}

#[test]
fn go_back() {
    assert_eq!(cmd(json!({ "type": "goBack" })), Command::GoBack);
}

#[test]
fn go_forward() {
    assert_eq!(cmd(json!({ "type": "goForward" })), Command::GoForward);
}

#[test]
fn reload() {
    assert_eq!(cmd(json!({ "type": "reload" })), Command::Reload);
}

#[test]
fn open_dev_tools() {
    assert_eq!(
        cmd(json!({ "type": "openDevTools" })),
        Command::OpenDevTools
    );
}

#[test]
fn set_shield() {
    assert_eq!(
        cmd(json!({ "type": "setShield", "enabled": false })),
        Command::SetShield { enabled: false }
    );
}

#[test]
fn content_bounds() {
    assert_eq!(
        cmd(json!({ "type": "contentBounds", "x": 8, "y": 8.5, "width": 1000, "height": 700 })),
        Command::ContentBounds {
            x: 8.0,
            y: 8.5,
            width: 1000.0,
            height: 700.0
        }
    );
}

#[test]
fn unknown_command_is_rejected() {
    assert!(serde_json::from_value::<Command>(json!({ "type": "launchMissiles" })).is_err());
}
