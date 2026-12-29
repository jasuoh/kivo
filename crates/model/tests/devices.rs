//! Remembered answers about camera, microphone and notifications (#150): per site and storage.

use suvo_model::{Command, Devices, Icon, State};

const SITE: &str = "https://meet.example";
const CAMERA: Devices = Devices {
    camera: true,
    microphone: false,
};
const BOTH: Devices = Devices {
    camera: true,
    microphone: true,
};

/// A tab in a new space.
fn tab(state: &mut State, isolated: bool) -> String {
    state
        .apply(Command::NewSpace {
            name: "New".into(),
            color: "#123456".into(),
            icon: Icon::Work,
            isolated,
        })
        .unwrap();
    state.apply(Command::NewTab { input: None }).unwrap();
    state.spaces.last().unwrap().tabs[0].id.clone()
}

fn allowed(state: &State, tab: &str) -> Option<Devices> {
    state.site_devices(tab, SITE).map(|s| s.allowed)
}

#[test]
fn an_answer_is_remembered_for_the_site_in_that_storage_only() {
    let mut state = State::default();
    let (shared, other) = (tab(&mut state, false), tab(&mut state, false));
    let isolated = tab(&mut state, true);
    state.remember_devices(&shared, SITE, BOTH, true);
    assert_eq!(allowed(&state, &shared), Some(BOTH));
    assert_eq!(allowed(&state, &other), Some(BOTH), "the same storage");
    assert_eq!(allowed(&state, &isolated), None);
    assert!(state.site_devices(&shared, "https://a.example").is_none());

    // A later answer replaces the one about the same device.
    state.remember_devices(&shared, SITE, CAMERA, false);
    let site = state.site_devices(&shared, SITE).unwrap();
    assert!(site.blocked == CAMERA && !site.allowed.camera && site.allowed.microphone);
    assert_eq!(state.site_devices.len(), 1);
}

#[test]
fn removing_a_site_removes_it_from_its_storage_only() {
    let mut state = State::default();
    let (shared, isolated) = (tab(&mut state, false), tab(&mut state, true));
    for id in [&shared, &isolated] {
        state.remember_devices(id, SITE, BOTH, true);
    }
    let storage = state.storage_of_tab(&isolated).map(str::to_owned);
    let origin = SITE.to_owned();
    state
        .apply(Command::ForgetSiteDevices { storage, origin })
        .unwrap();
    assert_eq!(allowed(&state, &isolated), None);
    assert_eq!(allowed(&state, &shared), Some(BOTH));
}

#[test]
fn answers_go_with_the_site_data() {
    let with_answers = || {
        let mut state = State::default();
        let (shared, isolated) = (tab(&mut state, false), tab(&mut state, true));
        for id in [&shared, &isolated] {
            state.remember_devices(id, SITE, BOTH, true);
        }
        (state, shared, isolated)
    };
    let (mut state, shared, isolated) = with_answers();
    let space_id = state.space_of(&isolated).unwrap().id.clone();
    state.apply(Command::ClearSiteData { space_id }).unwrap();
    assert_eq!(allowed(&state, &isolated), None);
    assert_eq!(allowed(&state, &shared), Some(BOTH));
    let space_id = state.space_of(&shared).unwrap().id.clone();
    state.apply(Command::ClearSiteData { space_id }).unwrap();
    assert_eq!(state.site_devices, []);

    let (mut state, _, isolated) = with_answers();
    let space_id = state.space_of(&isolated).unwrap().id.clone();
    state.apply(Command::DeleteSpace { space_id }).unwrap();
    assert_eq!(state.site_devices.len(), 1);
    state.apply(Command::ClearBrowsingData).unwrap();
    assert_eq!(state.site_devices, []);
}

#[test]
fn answers_survive_a_restart_and_a_damaged_file_adds_none() {
    let mut state = State::default();
    let id = tab(&mut state, false);
    state.remember_devices(&id, SITE, CAMERA, true);
    let kept = state.site_devices.clone();
    let mut bad = kept[0].clone();
    bad.storage = Some("gone".into());
    state.site_devices.push(bad.clone());
    for origin in ["https://meet.example/path", "file:///", "*", SITE] {
        bad.storage = None;
        bad.origin = origin.into();
        state.site_devices.push(bad.clone());
    }
    let path = std::env::temp_dir().join(format!("suvo-devices-{}.json", std::process::id()));
    state.save(&path, None).unwrap();
    let loaded = load(&path);
    std::fs::remove_file(&path).unwrap();
    assert_eq!(loaded.site_devices, kept);
}

#[test]
fn notifications_are_answered_per_site_and_storage() {
    let mut state = State::default();
    let (shared, isolated) = (tab(&mut state, false), tab(&mut state, true));
    assert_eq!(state.site_notifications(&shared, SITE), None);
    state.remember_notifications(&shared, SITE, true);
    assert_eq!(state.site_notifications(&shared, SITE), Some(true));
    assert_eq!(state.site_notifications(&isolated, SITE), None);
    assert_eq!(state.site_notifications(&shared, "https://a.example"), None);
    // One entry per site, and one answer does not touch the others.
    state.remember_devices(&shared, SITE, CAMERA, true);
    state.remember_notifications(&shared, SITE, false);
    assert_eq!(state.site_devices.len(), 1);
    assert_eq!(allowed(&state, &shared), Some(CAMERA));

    let path = std::env::temp_dir().join(format!("suvo-notify-{}.json", std::process::id()));
    state.save(&path, None).unwrap();
    let mut loaded = load(&path);
    std::fs::remove_file(&path).unwrap();
    assert_eq!(loaded.site_devices, state.site_devices);

    let (storage, origin) = (None, SITE.to_owned());
    loaded
        .apply(Command::ForgetSiteDevices { storage, origin })
        .unwrap();
    assert_eq!(loaded.site_notifications(&shared, SITE), None);
}

/// Reads the state as a start does.
fn load(path: &std::path::Path) -> State {
    let loaded = State::load(path).unwrap();
    loaded.repair.run(&loaded.state, path).unwrap();
    loaded.state
}
