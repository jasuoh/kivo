//! Extensions in Developer mode (#94).

use suvo_model::{Command, Effect, ExtensionInfo, ModelError, State};

fn add(state: &mut State, folder: &str) -> Result<Effect, ModelError> {
    state.apply(Command::AddExtension {
        folder: folder.into(),
        info: ExtensionInfo {
            name: "React Developer Tools".into(),
            ..ExtensionInfo::default()
        },
    })
}

fn developer() -> State {
    State {
        developer_mode: true,
        ..State::default()
    }
}

#[test]
fn an_added_extension_waits_for_the_next_start() {
    let mut state = developer();
    assert!(!state.extensions_need_restart());
    assert_eq!(add(&mut state, "/ext/react"), Ok(Effect::SendState));
    assert!(!state.extensions[0].loaded);
    assert!(state.extensions_need_restart());

    assert_eq!(state.start_extensions(), ["/ext/react"]);
    assert!(state.extensions[0].loaded);
    assert!(!state.extensions_need_restart());
}

#[test]
fn nothing_loads_in_everyday_mode() {
    let mut state = developer();
    add(&mut state, "/ext/react").unwrap();
    state.developer_mode = false;
    assert!(state.start_extensions().is_empty());
    assert!(!state.extensions_need_restart());
    // Leaving Developer mode ends a running extension at the next start only.
    state.developer_mode = true;
    state.start_extensions();
    state
        .apply(Command::SetDeveloperMode { enabled: false })
        .unwrap();
    assert!(state.extensions_need_restart());
}

#[test]
fn a_removed_extension_runs_until_the_next_start() {
    let mut state = developer();
    add(&mut state, "/ext/react").unwrap();
    let remove = Command::RemoveExtension {
        folder: "/ext/react".into(),
    };
    // Never loaded: nothing to restart for.
    state.apply(remove.clone()).unwrap();
    assert!(state.extensions.is_empty() && !state.extensions_need_restart());

    add(&mut state, "/ext/react").unwrap();
    state.start_extensions();
    state.apply(remove).unwrap();
    assert!(state.extensions.is_empty() && state.extensions_need_restart());
}

#[test]
fn an_extension_whose_manifest_is_gone_does_not_load() {
    let mut state = developer();
    add(&mut state, "/ext/react").unwrap();
    state.extensions[0].info = None;
    assert!(state.start_extensions().is_empty());
    assert!(!state.extensions_need_restart());
}

#[test]
fn folders_chromium_cannot_load_are_refused() {
    let mut state = developer();
    // Its list of folders is split at commas: this would load `/evil` too.
    for folder in ["/ext/a,/evil", "ext/react", ""] {
        assert_eq!(add(&mut state, folder), Err(ModelError::ExtensionFolder));
    }
    add(&mut state, "/ext/react").unwrap();
    assert_eq!(
        add(&mut state, "/ext/react"),
        Err(ModelError::ExtensionKnown)
    );
    assert_eq!(state.extensions.len(), 1);
}

#[test]
fn the_session_keeps_only_valid_folders() {
    let dir = std::env::temp_dir().join(format!("suvo-extensions-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("session.json");
    let mut state = developer();
    let none = serde_json::to_string(&state).unwrap();
    assert!(!none.contains("extension"), "nothing new for everyone else");
    add(&mut state, "/ext/react").unwrap();
    state.start_extensions();
    let mut saved = serde_json::to_value(&state).unwrap();
    let list = saved["extensions"].as_array_mut().unwrap();
    assert_eq!(list[0], serde_json::json!({"folder": "/ext/react"}));
    for folder in ["/ext/react", "/a,/b", "relative"] {
        list.push(serde_json::json!({"folder": folder}));
    }
    std::fs::write(&path, saved.to_string()).unwrap();
    let restored = State::load(&path).unwrap().state;
    assert_eq!(restored.extensions.len(), 1);
    assert_eq!(restored.extensions[0].folder, "/ext/react");
    assert!(!restored.extensions[0].loaded && restored.extensions[0].info.is_none());
    std::fs::remove_dir_all(&dir).unwrap();
}
