//! Which storage (cookies, site data) each space uses (#10).

use suvo_model::{Command, Icon, State};

fn new_space(state: &mut State, isolated: bool) -> String {
    state
        .apply(Command::NewSpace {
            name: "New".into(),
            color: "#123456".into(),
            icon: Icon::Work,
            isolated,
        })
        .unwrap();
    state.active_space_id.clone()
}

fn storage(state: &State, id: &str) -> Option<String> {
    let space = state.spaces.iter().find(|s| s.id == id).unwrap();
    state.storage_of_space(space).map(str::to_owned)
}

fn clear(state: &mut State, id: &str) {
    let space_id = id.to_owned();
    state.apply(Command::ClearSiteData { space_id }).unwrap();
}

#[test]
fn an_isolated_space_has_its_own_storage_and_a_shared_one_does_not() {
    let mut state = State::default();
    let first = state.active_space_id.clone();
    let shared = new_space(&mut state, false);
    let (a, b) = (new_space(&mut state, true), new_space(&mut state, true));
    assert_eq!(storage(&state, &first), None);
    assert_eq!(storage(&state, &shared), None);
    assert!(storage(&state, &a).is_some());
    assert_ne!(storage(&state, &a), storage(&state, &b));
    assert_eq!(state.storages().len(), 3);

    state.apply(Command::NewTab { input: None }).unwrap();
    let tab = state.spaces[3].tabs[0].id.clone();
    assert_eq!(
        state.storage_of_tab(&tab).map(str::to_owned),
        storage(&state, &b)
    );
}

#[test]
fn clearing_replaces_the_storage_of_the_spaces_that_use_it_only() {
    let mut state = State::default();
    let first = state.active_space_id.clone();
    let shared = new_space(&mut state, false);
    let isolated = new_space(&mut state, true);
    let before = storage(&state, &isolated);

    clear(&mut state, &isolated);
    let after = storage(&state, &isolated);
    assert!(after.is_some() && after != before);
    assert_eq!(storage(&state, &first), None);

    clear(&mut state, &first);
    assert!(storage(&state, &first).is_some());
    assert_eq!(storage(&state, &first), storage(&state, &shared));
    assert_eq!(storage(&state, &isolated), after);

    let space_id = "gone".to_owned();
    assert!(state.apply(Command::ClearSiteData { space_id }).is_err());
}

#[test]
fn a_shared_space_made_after_the_last_one_was_deleted_starts_empty() {
    let mut state = State::default();
    let first = state.active_space_id.clone();
    new_space(&mut state, true);
    state
        .apply(Command::DeleteSpace { space_id: first })
        .unwrap();
    // The deleted space's storage (`None`) goes with it, so nothing may use it again.
    assert!(!state.storages().contains(&None));
    let shared = new_space(&mut state, false);
    assert!(storage(&state, &shared).is_some());
}

#[test]
fn a_damaged_storage_id_is_replaced_and_never_becomes_shared() {
    let mut state = State::default();
    for _ in 0..3 {
        new_space(&mut state, true);
    }
    state.spaces[1].storage = Some("../../.ssh".into());
    state.spaces[3].storage = state.spaces[2].storage.clone();
    state.shared_storage = Some(String::new());
    let kept = state.spaces[2].storage.clone();
    let path = std::env::temp_dir().join(format!("suvo-storage-{}.json", std::process::id()));
    state.save(&path, None).unwrap();
    let loaded = load(&path);
    std::fs::remove_file(&path).unwrap();

    assert_eq!(loaded.spaces[2].storage, kept);
    let ids: Vec<&str> = loaded.spaces[1..]
        .iter()
        .map(|s| s.storage.as_deref().expect("still isolated"))
        .chain(loaded.shared_storage.as_deref())
        .collect();
    assert_eq!(ids.len(), 4);
    assert!(ids.iter().all(|id| uuid::Uuid::parse_str(id).is_ok()));
    assert_eq!(loaded.storages().len(), 4, "all different: {ids:?}");
    // A saved, valid state comes back unchanged.
    loaded.save(&path, None).unwrap();
    assert_eq!(load(&path), loaded);
    std::fs::remove_file(&path).unwrap();
}

/// Reads the state as a start does.
fn load(path: &std::path::Path) -> State {
    let loaded = State::load(path).unwrap();
    loaded.repair.run(&loaded.state, path).unwrap();
    loaded.state
}
