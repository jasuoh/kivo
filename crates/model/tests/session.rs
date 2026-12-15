use std::fs;
use std::path::PathBuf;

use browser_model::{Command, State};

/// A fresh, empty directory under the system temp dir.
fn temp_dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("browser-model-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&dir).unwrap();
    dir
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
    let path = temp_dir().join("session.json");
    let state = sample_state();
    state.save(&path).unwrap();
    assert_eq!(State::load(&path).unwrap(), state);
}

#[test]
fn save_writes_json_and_leaves_no_temp_file() {
    let dir = temp_dir();
    let path = dir.join("session.json");
    State::default().save(&path).unwrap();
    sample_state().save(&path).unwrap();
    let json: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(json["compact"], true);
    let names: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names, ["session.json"]);
}

#[test]
fn missing_file_loads_the_default_state() {
    let path = temp_dir().join("session.json");
    let state = State::load(&path).unwrap();
    assert_eq!(state.spaces.len(), 1);
    assert_eq!(state.spaces[0].name, "Personal");
    assert!(!path.exists());
}

#[test]
fn corrupt_file_loads_default_and_is_kept_as_bak() {
    let dir = temp_dir();
    let path = dir.join("session.json");
    fs::write(&path, "{ not json").unwrap();
    let state = State::load(&path).unwrap();
    assert_eq!(state.spaces.len(), 1);
    assert_eq!(state.spaces[0].name, "Personal");
    assert_eq!(
        fs::read_to_string(dir.join("session.json.bak")).unwrap(),
        "{ not json"
    );
    assert!(!path.exists());
}

#[test]
fn file_without_spaces_or_with_unknown_active_space_counts_as_corrupt() {
    let dir = temp_dir();
    let path = dir.join("session.json");
    let mut state = sample_state();
    state.spaces.clear();
    fs::write(&path, serde_json::to_string(&state).unwrap()).unwrap();
    assert_eq!(State::load(&path).unwrap().spaces.len(), 1);
    assert!(dir.join("session.json.bak").exists());

    let mut state = sample_state();
    state.active_space_id = "gone".into();
    fs::write(&path, serde_json::to_string(&state).unwrap()).unwrap();
    let loaded = State::load(&path).unwrap();
    assert_eq!(loaded.spaces[0].name, "Personal");
    assert!(loaded.spaces[0].tabs.is_empty());
}

#[test]
fn non_utf8_file_counts_as_corrupt() {
    let dir = temp_dir();
    let path = dir.join("session.json");
    fs::write(&path, [0xff, 0xfe, 0x00]).unwrap();
    assert_eq!(State::load(&path).unwrap().spaces[0].name, "Personal");
    assert_eq!(
        fs::read(dir.join("session.json.bak")).unwrap(),
        [0xff, 0xfe, 0x00]
    );
}
