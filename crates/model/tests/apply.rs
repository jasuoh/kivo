use suvo_model::{
    Command, Effect, HistoryRange, Icon, ModelError, SearchEngine, Split, State, Zoom,
};

fn new_tab(state: &mut State, input: &str) -> String {
    match state
        .apply(Command::NewTab {
            input: Some(input.into()),
        })
        .unwrap()
    {
        Effect::Load { tab_id, .. } => tab_id,
        other => panic!("unexpected effect {other:?}"),
    }
}

fn new_space(state: &mut State, name: &str) -> String {
    state
        .apply(Command::NewSpace {
            name: name.into(),
            color: "#112233".into(),
            icon: Icon::Work,
            isolated: false,
        })
        .unwrap();
    state.active_space_id.clone()
}

fn move_tab(state: &mut State, tab: &str, space: &str, index: usize, pinned: bool) {
    state
        .apply(Command::MoveTab {
            tab_id: tab.into(),
            to_space_id: space.into(),
            index,
            pinned,
        })
        .unwrap();
}

fn space<'a>(state: &'a State, id: &str) -> &'a suvo_model::Space {
    state.spaces.iter().find(|s| s.id == id).unwrap()
}

fn active(state: &State) -> &suvo_model::Space {
    space(state, &state.active_space_id)
}

fn ids(tabs: &[suvo_model::Tab]) -> Vec<&str> {
    tabs.iter().map(|t| t.id.as_str()).collect()
}

fn split(left: &str, right: &str, ratio: f64) -> Command {
    Command::Split {
        split: Some(Split {
            left: left.into(),
            right: right.into(),
            ratio,
        }),
    }
}

#[test]
fn default_state_is_one_empty_personal_space() {
    let state = State::default();
    assert_eq!(state.spaces.len(), 1);
    let s = &state.spaces[0];
    assert_eq!(s.name, "Personal");
    assert_eq!(state.active_space_id, s.id);
    assert!(s.tabs.is_empty() && s.pinned.is_empty());
    assert_eq!(s.active_tab_id, None);
    assert_eq!(s.split, None);
    assert!(!state.compact);
    assert!(state.shield.enabled);
}

#[test]
fn new_tab_without_input_opens_about_blank_and_activates_it() {
    let mut state = State::default();
    let effect = state.apply(Command::NewTab { input: None }).unwrap();
    let s = active(&state);
    assert_eq!(s.tabs.len(), 1);
    let tab = &s.tabs[0];
    assert_eq!(tab.url, "about:blank");
    assert_eq!(s.active_tab_id.as_deref(), Some(tab.id.as_str()));
    assert_eq!(
        effect,
        Effect::Load {
            tab_id: tab.id.clone(),
            url: "about:blank".into()
        }
    );
}

#[test]
fn new_tab_resolves_input_and_appends() {
    let mut state = State::default();
    let a = new_tab(&mut state, "example.org");
    let b = new_tab(&mut state, "javascript:alert(1)");
    let s = active(&state);
    assert_eq!(ids(&s.tabs), [a.as_str(), b.as_str()]);
    assert_eq!(s.tabs[0].url, "https://example.org/");
    assert_eq!(
        s.tabs[1].url,
        SearchEngine::default().search_url("javascript:alert(1)")
    );
    assert!(s.tabs[1].url.starts_with("https://duckduckgo.com/"));
    assert_eq!(s.active_tab_id.as_deref(), Some(b.as_str()));
    assert_ne!(a, b);
}

#[test]
fn navigate_loads_in_the_active_tab() {
    let mut state = State::default();
    let t = new_tab(&mut state, "example.org");
    let effect = state
        .apply(Command::Navigate {
            input: "rust-lang.org".into(),
        })
        .unwrap();
    assert_eq!(
        effect,
        Effect::Load {
            tab_id: t.clone(),
            url: "https://rust-lang.org/".into()
        }
    );
    assert_eq!(active(&state).tabs.len(), 1);
    assert_eq!(active(&state).tabs[0].url, "https://rust-lang.org/");
}

#[test]
fn navigate_without_active_tab_opens_a_new_tab() {
    let mut state = State::default();
    let effect = state
        .apply(Command::Navigate {
            input: "file:///etc/passwd".into(),
        })
        .unwrap();
    let s = active(&state);
    assert_eq!(s.tabs.len(), 1);
    assert_eq!(
        s.tabs[0].url,
        SearchEngine::default().search_url("file:///etc/passwd")
    );
    assert_eq!(
        effect,
        Effect::Load {
            tab_id: s.tabs[0].id.clone(),
            url: s.tabs[0].url.clone()
        }
    );
}

#[test]
fn activate_tab_sets_active_tab() {
    let mut state = State::default();
    let a = new_tab(&mut state, "a.org");
    new_tab(&mut state, "b.org");
    assert_eq!(
        state.apply(Command::ActivateTab { tab_id: a.clone() }),
        Ok(Effect::SendState)
    );
    assert_eq!(active(&state).active_tab_id, Some(a));
}

#[test]
fn activate_tab_in_another_space_activates_that_space() {
    let mut state = State::default();
    let personal = state.active_space_id.clone();
    let a = new_tab(&mut state, "a.org");
    new_space(&mut state, "Work");
    state
        .apply(Command::ActivateTab { tab_id: a.clone() })
        .unwrap();
    assert_eq!(state.active_space_id, personal);
    assert_eq!(active(&state).active_tab_id, Some(a));
}

#[test]
fn unknown_tab_is_an_error() {
    let mut state = State::default();
    let err = Err(ModelError::UnknownTab("nope".into()));
    assert_eq!(
        state.apply(Command::ActivateTab {
            tab_id: "nope".into()
        }),
        err
    );
    assert_eq!(
        state.apply(Command::CloseTab {
            tab_id: "nope".into()
        }),
        err
    );
}

#[test]
fn closing_the_active_tab_activates_the_next_neighbour() {
    let mut state = State::default();
    let a = new_tab(&mut state, "a.org");
    let b = new_tab(&mut state, "b.org");
    let c = new_tab(&mut state, "c.org");
    state
        .apply(Command::ActivateTab { tab_id: b.clone() })
        .unwrap();
    assert_eq!(
        state.apply(Command::CloseTab { tab_id: b.clone() }),
        Ok(Effect::Closed { tab_ids: vec![b] })
    );
    assert_eq!(ids(&active(&state).tabs), [a.as_str(), c.as_str()]);
    assert_eq!(active(&state).active_tab_id, Some(c));
}

#[test]
fn closing_the_last_active_tab_activates_the_previous_one() {
    let mut state = State::default();
    let a = new_tab(&mut state, "a.org");
    let b = new_tab(&mut state, "b.org");
    state.apply(Command::CloseTab { tab_id: b }).unwrap();
    assert_eq!(active(&state).active_tab_id, Some(a.clone()));
    state.apply(Command::CloseTab { tab_id: a }).unwrap();
    assert_eq!(active(&state).active_tab_id, None);
}

#[test]
fn closing_the_last_active_pinned_tab_activates_the_first_tab() {
    let mut state = State::default();
    let sid = state.active_space_id.clone();
    let p = new_tab(&mut state, "p.org");
    let t = new_tab(&mut state, "t.org");
    move_tab(&mut state, &p, &sid, 0, true);
    state
        .apply(Command::ActivateTab { tab_id: p.clone() })
        .unwrap();
    state.apply(Command::CloseTab { tab_id: p }).unwrap();
    assert_eq!(active(&state).active_tab_id, Some(t));
}

#[test]
fn closing_an_inactive_tab_keeps_the_active_one() {
    let mut state = State::default();
    let a = new_tab(&mut state, "a.org");
    let b = new_tab(&mut state, "b.org");
    state.apply(Command::CloseTab { tab_id: a }).unwrap();
    assert_eq!(active(&state).active_tab_id, Some(b));
}

#[test]
fn closing_a_split_tab_clears_split_view() {
    let mut state = State::default();
    let a = new_tab(&mut state, "a.org");
    let b = new_tab(&mut state, "b.org");
    let c = new_tab(&mut state, "c.org");
    state.apply(split(&a, &b, 0.5)).unwrap();
    state.apply(Command::CloseTab { tab_id: c }).unwrap();
    assert!(active(&state).split.is_some());
    state.apply(Command::CloseTab { tab_id: b }).unwrap();
    assert_eq!(active(&state).split, None);
}

#[test]
fn move_tab_reorders_within_tabs() {
    let mut state = State::default();
    let sid = state.active_space_id.clone();
    let a = new_tab(&mut state, "a.org");
    let b = new_tab(&mut state, "b.org");
    let c = new_tab(&mut state, "c.org");
    move_tab(&mut state, &c, &sid, 0, false);
    assert_eq!(
        ids(&active(&state).tabs),
        [c.as_str(), a.as_str(), b.as_str()]
    );
    move_tab(&mut state, &c, &sid, 99, false);
    assert_eq!(
        ids(&active(&state).tabs),
        [a.as_str(), b.as_str(), c.as_str()]
    );
}

#[test]
fn move_tab_pins_and_keeps_pinned_until_unpinned() {
    let mut state = State::default();
    let sid = state.active_space_id.clone();
    let a = new_tab(&mut state, "a.org");
    let b = new_tab(&mut state, "b.org");
    move_tab(&mut state, &a, &sid, 0, true);
    move_tab(&mut state, &b, &sid, 0, true);
    assert_eq!(ids(&active(&state).pinned), [b.as_str(), a.as_str()]);
    assert!(active(&state).tabs.is_empty());
    // Reordering a pinned tab keeps it pinned.
    move_tab(&mut state, &b, &sid, 1, true);
    assert_eq!(ids(&active(&state).pinned), [a.as_str(), b.as_str()]);
    // pinned=false unpins.
    move_tab(&mut state, &a, &sid, 0, false);
    assert_eq!(ids(&active(&state).pinned), [b.as_str()]);
    assert_eq!(ids(&active(&state).tabs), [a.as_str()]);
}

#[test]
fn move_tab_to_another_space() {
    let mut state = State::default();
    let personal = state.active_space_id.clone();
    let a = new_tab(&mut state, "a.org");
    let b = new_tab(&mut state, "b.org");
    state.apply(split(&a, &b, 0.5)).unwrap();
    let work = new_space(&mut state, "Work");
    move_tab(&mut state, &b, &work, 0, false);
    let p = space(&state, &personal);
    assert_eq!(ids(&p.tabs), [a.as_str()]);
    assert_eq!(
        p.active_tab_id,
        Some(a.clone()),
        "source activates the neighbour"
    );
    assert_eq!(
        p.split, None,
        "split is cleared when one of its tabs leaves"
    );
    assert_eq!(ids(&space(&state, &work).tabs), [b.as_str()]);
}

#[test]
fn move_tab_to_unknown_space_is_an_error() {
    let mut state = State::default();
    let a = new_tab(&mut state, "a.org");
    assert_eq!(
        state.apply(Command::MoveTab {
            tab_id: a,
            to_space_id: "nope".into(),
            index: 0,
            pinned: false
        }),
        Err(ModelError::UnknownSpace("nope".into()))
    );
    assert_eq!(active(&state).tabs.len(), 1, "failed move changes nothing");
}

#[test]
fn new_space_is_created_and_activated() {
    let mut state = State::default();
    let id = new_space(&mut state, "Work");
    assert_eq!(state.spaces.len(), 2);
    let s = space(&state, &id);
    assert_eq!(
        (s.name.as_str(), s.color.as_str(), s.icon),
        ("Work", "#112233", Icon::Work)
    );
    assert!(s.tabs.is_empty() && s.active_tab_id.is_none());
}

#[test]
fn invalid_color_is_an_error() {
    let mut state = State::default();
    for color in ["red", "#12345", "#1234567", "#12345g", "112233"] {
        assert_eq!(
            state.apply(Command::NewSpace {
                name: "W".into(),
                color: color.into(),
                icon: Icon::Work,
                isolated: false,
            }),
            Err(ModelError::InvalidColor(color.into()))
        );
    }
    assert_eq!(state.spaces.len(), 1);
}

#[test]
fn activate_space() {
    let mut state = State::default();
    let personal = state.active_space_id.clone();
    new_space(&mut state, "Work");
    assert_eq!(
        state.apply(Command::ActivateSpace {
            space_id: personal.clone()
        }),
        Ok(Effect::SendState)
    );
    assert_eq!(state.active_space_id, personal);
    assert_eq!(
        state.apply(Command::ActivateSpace {
            space_id: "nope".into()
        }),
        Err(ModelError::UnknownSpace("nope".into()))
    );
}

#[test]
fn update_space_changes_only_given_fields() {
    let mut state = State::default();
    let id = state.active_space_id.clone();
    state
        .apply(Command::UpdateSpace {
            space_id: id.clone(),
            name: Some("Home".into()),
            color: None,
            icon: Some(Icon::Heart),
        })
        .unwrap();
    let s = space(&state, &id);
    assert_eq!(
        (s.name.as_str(), s.color.as_str(), s.icon),
        ("Home", "#7c6cf2", Icon::Heart)
    );
    assert_eq!(
        state.apply(Command::UpdateSpace {
            space_id: id,
            name: None,
            color: Some("blue".into()),
            icon: None
        }),
        Err(ModelError::InvalidColor("blue".into()))
    );
}

#[test]
fn deleting_the_last_space_is_an_error() {
    let mut state = State::default();
    let id = state.active_space_id.clone();
    assert_eq!(
        state.apply(Command::DeleteSpace { space_id: id }),
        Err(ModelError::LastSpace)
    );
    assert_eq!(state.spaces.len(), 1);
}

#[test]
fn deleting_the_active_space_closes_its_tabs_and_activates_a_neighbour() {
    let mut state = State::default();
    let personal = state.active_space_id.clone();
    let work = new_space(&mut state, "Work");
    let a = new_tab(&mut state, "a.org");
    let b = new_tab(&mut state, "b.org");
    move_tab(&mut state, &a, &work, 0, true);
    assert_eq!(
        state.apply(Command::DeleteSpace { space_id: work }),
        Ok(Effect::Closed {
            tab_ids: vec![a, b]
        })
    );
    assert_eq!(state.spaces.len(), 1);
    assert_eq!(state.active_space_id, personal);
}

#[test]
fn set_compact_and_shield() {
    let mut state = State::default();
    assert_eq!(
        state.apply(Command::SetCompact { compact: true }),
        Ok(Effect::SendState)
    );
    assert!(state.compact);
    assert_eq!(
        state.apply(Command::SetShield { enabled: false }),
        Ok(Effect::SendState)
    );
    assert!(!state.shield.enabled);
}

#[test]
fn protected_content_is_off_by_default_and_saved_only_when_on() {
    let mut state = State::default();
    assert!(!state.protected_content);
    // Off: the session file (and the contract example) has no such key.
    let off = serde_json::to_value(&state).unwrap();
    assert!(off.get("protectedContent").is_none());
    assert_eq!(
        state.apply(Command::SetProtectedContent { enabled: true }),
        Ok(Effect::SendState)
    );
    assert!(state.protected_content);
    let on = serde_json::to_string(&state).unwrap();
    assert!(
        serde_json::from_str::<State>(&on)
            .unwrap()
            .protected_content
    );
    // A session written before #89 loads with it off.
    assert!(
        !serde_json::from_value::<State>(off)
            .unwrap()
            .protected_content
    );
}

#[test]
fn vim_mode_is_off_by_default_and_saved_only_when_on() {
    let mut state = State::default();
    let off = serde_json::to_value(&state).unwrap();
    assert!(off.get("vimMode").is_none());
    // A session written before the mode existed loads with it off.
    assert!(!serde_json::from_value::<State>(off).unwrap().vim_mode);
    assert_eq!(
        state.apply(Command::SetVimMode { enabled: true }),
        Ok(Effect::SendState)
    );
    let on = serde_json::to_string(&state).unwrap();
    assert!(serde_json::from_str::<State>(&on).unwrap().vim_mode);
}

#[test]
fn glass_is_on_by_default_and_saved_only_when_off() {
    let mut state = State::default();
    assert!(state.glass);
    // On: the session file (and the contract example) has no such key.
    let on = serde_json::to_value(&state).unwrap();
    assert!(on.get("glass").is_none());
    assert_eq!(
        state.apply(Command::SetGlass { enabled: false }),
        Ok(Effect::SendState)
    );
    let off = serde_json::to_string(&state).unwrap();
    assert!(!serde_json::from_str::<State>(&off).unwrap().glass);
    // A session written before the setting existed loads with it on.
    assert!(serde_json::from_value::<State>(on).unwrap().glass);
}

#[test]
fn new_versions_are_asked_for_only_when_the_user_wants_it() {
    let mut state = State::default();
    assert!(!state.new_versions);
    let off = serde_json::to_value(&state).unwrap();
    assert!(off.get("newVersions").is_none());
    let set = |enabled| Command::SetNewVersions { enabled };
    assert_eq!(state.apply(set(true)), Ok(Effect::SendState));
    // Its own switch: security updates (Google) stay as they were.
    assert!(state.new_versions && !state.security_updates);
    let on = serde_json::to_value(&state).unwrap();
    assert!(serde_json::from_value::<State>(on).unwrap().new_versions);
    assert!(!serde_json::from_value::<State>(off).unwrap().new_versions);
    state.apply(set(false)).unwrap();
    assert!(!state.new_versions);
}

#[test]
fn security_updates_are_off_by_default_and_saved_only_when_on() {
    let mut state = State::default();
    assert!(!state.security_updates);
    let off = serde_json::to_value(&state).unwrap();
    assert!(off.get("securityUpdates").is_none());
    assert_eq!(
        state.apply(Command::SetSecurityUpdates { enabled: true }),
        Ok(Effect::SendState)
    );
    assert!(state.security_updates);
    // Its own switch: protected content (DRM) stays as it was.
    assert!(!state.protected_content);
    let on = serde_json::to_string(&state).unwrap();
    let load = |json: &str| serde_json::from_str::<State>(json).unwrap();
    assert!(load(&on).security_updates);
    // A session written before #29 loads with it off.
    assert!(!load(&off.to_string()).security_updates);
    state
        .apply(Command::SetSecurityUpdates { enabled: false })
        .unwrap();
    assert!(!state.security_updates);
}

#[test]
fn split_view_set_change_and_clear() {
    let mut state = State::default();
    let a = new_tab(&mut state, "a.org");
    let b = new_tab(&mut state, "b.org");
    assert_eq!(state.apply(split(&a, &b, 0.5)), Ok(Effect::SendState));
    state.apply(split(&a, &b, 0.95)).unwrap();
    assert_eq!(
        active(&state).split.as_ref().unwrap().ratio,
        0.8,
        "ratio is clamped"
    );
    state.apply(split(&a, &b, 0.0)).unwrap();
    assert_eq!(
        active(&state).split.as_ref().unwrap().ratio,
        0.2,
        "ratio is clamped"
    );
    state.apply(Command::Split { split: None }).unwrap();
    assert_eq!(active(&state).split, None);
}

#[test]
fn invalid_split_is_an_error() {
    let mut state = State::default();
    let a = new_tab(&mut state, "a.org");
    let b = new_tab(&mut state, "b.org");
    assert!(matches!(
        state.apply(split(&a, &a, 0.5)),
        Err(ModelError::InvalidSplit(_))
    ));
    assert!(matches!(
        state.apply(split(&a, &b, f64::NAN)),
        Err(ModelError::InvalidSplit(_))
    ));
    assert_eq!(
        state.apply(split(&a, "nope", 0.5)),
        Err(ModelError::UnknownTab("nope".into()))
    );
    // Tabs must be in the active space.
    new_space(&mut state, "Work");
    let c = new_tab(&mut state, "c.org");
    assert_eq!(
        state.apply(split(&c, &a, 0.5)),
        Err(ModelError::UnknownTab(a))
    );
    assert_eq!(active(&state).split, None);
}

#[test]
fn engine_commands_target_the_active_tab() {
    let mut state = State::default();
    let t = new_tab(&mut state, "a.org");
    let before = state.clone();
    assert_eq!(
        state.apply(Command::GoBack),
        Ok(Effect::GoBack { tab_id: t.clone() })
    );
    assert_eq!(
        state.apply(Command::GoForward),
        Ok(Effect::GoForward { tab_id: t.clone() })
    );
    assert_eq!(
        state.apply(Command::Reload),
        Ok(Effect::Reload { tab_id: t.clone() })
    );
    assert_eq!(
        state.apply(Command::ReloadUncached),
        Ok(Effect::ReloadUncached { tab_id: t.clone() })
    );
    assert_eq!(
        state.apply(Command::Zoom { zoom: Zoom::In }),
        Ok(Effect::Zoom {
            tab_id: t.clone(),
            zoom: Zoom::In
        })
    );
    assert_eq!(
        state.apply(Command::Print),
        Ok(Effect::Print { tab_id: t.clone() })
    );
    assert_eq!(
        state.apply(Command::OpenDevTools),
        Ok(Effect::OpenDevTools { tab_id: t })
    );
    assert_eq!(state, before);
}

#[test]
fn engine_commands_without_active_tab_are_an_error() {
    let mut state = State::default();
    for c in [
        Command::GoBack,
        Command::GoForward,
        Command::Reload,
        Command::ReloadUncached,
        Command::Zoom { zoom: Zoom::Reset },
        Command::Print,
        Command::OpenDevTools,
    ] {
        assert_eq!(state.apply(c), Err(ModelError::NoActiveTab));
    }
}

#[test]
fn content_bounds_are_passed_to_the_app() {
    let mut state = State::default();
    assert_eq!(
        state.apply(Command::ContentBounds {
            x: 1.0,
            y: 2.0,
            width: 3.0,
            height: 4.0
        }),
        Ok(Effect::ContentBounds {
            x: 1.0,
            y: 2.0,
            width: 3.0,
            height: 4.0
        })
    );
}

#[test]
fn errors_have_a_human_readable_message() {
    assert_eq!(
        ModelError::LastSpace.to_string(),
        "The last space cannot be deleted."
    );
    assert!(!ModelError::UnknownTab("t".into()).to_string().is_empty());
}

#[test]
fn tab_mut_finds_tabs_in_any_space_for_engine_updates() {
    let mut state = State::default();
    let a = new_tab(&mut state, "a.org");
    new_space(&mut state, "Work");
    let tab = state.tab_mut(&a).unwrap();
    tab.title = "A".into();
    tab.loading = true;
    assert_eq!(state.spaces[0].tabs[0].title, "A");
    assert!(state.tab_mut("nope").is_none());
}

#[test]
fn closing_the_only_tab_leaves_an_empty_space_without_active_tab() {
    let mut state = State::default();
    let a = new_tab(&mut state, "a.org");
    assert_eq!(
        state.apply(Command::CloseTab { tab_id: a.clone() }),
        Ok(Effect::Closed { tab_ids: vec![a] })
    );
    assert!(active(&state).tabs.is_empty() && active(&state).pinned.is_empty());
    assert_eq!(active(&state).active_tab_id, None);
}

#[test]
fn deleting_a_non_active_space_keeps_the_active_space() {
    let mut state = State::default();
    let personal = state.active_space_id.clone();
    let a = new_tab(&mut state, "a.org");
    let work = new_space(&mut state, "Work");
    let b = new_tab(&mut state, "b.org");
    state
        .apply(Command::ActivateSpace {
            space_id: personal.clone(),
        })
        .unwrap();
    assert_eq!(
        state.apply(Command::DeleteSpace { space_id: work }),
        Ok(Effect::Closed { tab_ids: vec![b] })
    );
    assert_eq!(state.active_space_id, personal);
    assert_eq!(active(&state).active_tab_id, Some(a));
}

#[test]
fn moving_a_pinned_tab_to_another_space() {
    let mut state = State::default();
    let personal = state.active_space_id.clone();
    let a = new_tab(&mut state, "a.org");
    let b = new_tab(&mut state, "b.org");
    move_tab(&mut state, &a, &personal, 0, true);
    let work = new_space(&mut state, "Work");
    move_tab(&mut state, &a, &work, 0, true);
    let p = space(&state, &personal);
    assert!(p.pinned.is_empty());
    assert_eq!(ids(&p.tabs), [b.as_str()]);
    assert_eq!(ids(&space(&state, &work).pinned), [a.as_str()]);
}

#[test]
fn moving_a_tab_into_a_space_without_active_tab_activates_it_there() {
    let mut state = State::default();
    let personal = state.active_space_id.clone();
    let a = new_tab(&mut state, "a.org");
    let work = new_space(&mut state, "Work");
    move_tab(&mut state, &a, &work, 0, false);
    assert_eq!(space(&state, &work).active_tab_id, Some(a.clone()));
    assert_eq!(space(&state, &personal).active_tab_id, None);
    // A space that already has an active tab keeps it.
    let c = new_tab(&mut state, "c.org");
    move_tab(&mut state, &a, &personal, 0, false);
    assert_eq!(space(&state, &personal).active_tab_id, Some(a.clone()));
    move_tab(&mut state, &a, &work, 0, false);
    assert_eq!(space(&state, &work).active_tab_id, Some(c));
}

#[test]
fn content_bounds_must_be_finite_and_non_negative() {
    let mut state = State::default();
    let bounds = |x, y, width, height| Command::ContentBounds {
        x,
        y,
        width,
        height,
    };
    for c in [
        bounds(f64::NAN, 0.0, 1.0, 1.0),
        bounds(0.0, f64::INFINITY, 1.0, 1.0),
        bounds(0.0, 0.0, f64::NEG_INFINITY, 1.0),
        bounds(0.0, 0.0, 1.0, f64::NAN),
        bounds(-1.0, 0.0, 1.0, 1.0),
        bounds(0.0, -0.5, 1.0, 1.0),
        bounds(0.0, 0.0, -1.0, 1.0),
        bounds(0.0, 0.0, 1.0, -1.0),
    ] {
        assert_eq!(state.apply(c), Err(ModelError::InvalidBounds));
    }
    assert!(state.apply(bounds(0.0, 0.0, 0.0, 0.0)).is_ok());
    assert!(!ModelError::InvalidBounds.to_string().is_empty());
}

#[test]
fn a_page_tab_opens_right_after_its_opener_in_the_openers_space() {
    let mut state = State::default();
    let first = new_tab(&mut state, "a.example");
    let opener = new_tab(&mut state, "b.example");
    let last = new_tab(&mut state, "c.example");
    let home = state.active_space_id.clone();
    new_space(&mut state, "Work");

    let id = state
        .open_page_tab(&opener, "https://popup.example/x", true)
        .expect("opened");
    let space = space(&state, &home);
    let ids: Vec<&str> = space.tabs.iter().map(|t| t.id.as_str()).collect();
    assert_eq!(
        ids,
        [first.as_str(), opener.as_str(), id.as_str(), last.as_str()]
    );
    assert_eq!(space.tabs[2].url, "https://popup.example/x");
    assert_eq!(space.active_tab_id.as_deref(), Some(id.as_str()));
    assert_eq!(
        state.active_space_id, home,
        "activating shows the opener's space"
    );
}

#[test]
fn a_background_page_tab_keeps_the_active_tab() {
    let mut state = State::default();
    let opener = new_tab(&mut state, "a.example");
    let id = state
        .open_page_tab(&opener, "https://b.example/", false)
        .unwrap();
    assert_eq!(state.spaces[0].tabs[1].id, id);
    assert_eq!(
        state.spaces[0].active_tab_id.as_deref(),
        Some(opener.as_str())
    );
}

#[test]
fn a_page_tab_from_a_pinned_opener_goes_first_in_the_tab_list() {
    let mut state = State::default();
    let opener = new_tab(&mut state, "a.example");
    let other = new_tab(&mut state, "b.example");
    let home = state.active_space_id.clone();
    move_tab(&mut state, &opener, &home, 0, true);
    let id = state
        .open_page_tab(&opener, "https://c.example/", true)
        .unwrap();
    let ids: Vec<&str> = state.spaces[0].tabs.iter().map(|t| t.id.as_str()).collect();
    assert_eq!(ids, [id.as_str(), other.as_str()]);
}

#[test]
fn page_supplied_urls_are_never_searched_or_stored_unchecked() {
    let mut state = State::default();
    let opener = new_tab(&mut state, "a.example");
    for url in [
        "javascript:alert(1)",
        "file:///etc/passwd",
        "not a url",
        "data:text/html,x",
    ] {
        assert_eq!(state.open_page_tab(&opener, url, true), None, "{url}");
    }
    assert_eq!(
        state.open_page_tab("nope", "https://b.example/", true),
        None
    );
    assert_eq!(state.spaces[0].tabs.len(), 1);
    // Stored serialized: IDN hosts in punycode.
    let id = state
        .open_page_tab(&opener, "https://bücher.example/", true)
        .unwrap();
    let tab = state.tab_mut(&id).unwrap();
    assert_eq!(tab.url, "https://xn--bcher-kva.example/");
}

#[test]
fn loadable_url_serializes_page_addresses() {
    assert_eq!(
        suvo_model::loadable_url("https://Bücher.example/a b"),
        None,
        "whitespace is refused"
    );
    assert_eq!(
        suvo_model::loadable_url("https://Bücher.example/a"),
        Some("https://xn--bcher-kva.example/a".into())
    );
    assert_eq!(
        suvo_model::loadable_url("chrome-error://chromewebdata/"),
        None
    );
}

#[test]
fn navigating_to_another_origin_drops_the_favicon() {
    let mut state = State::default();
    let id = new_tab(&mut state, "https://bank.example/");
    let favicon = |state: &mut State| state.tab_mut(&id).unwrap().favicon.clone();
    state.tab_mut(&id).unwrap().favicon = Some("data:image/png;base64,AQID".into());
    // Same origin: the icon stays until the page brings its own.
    state
        .apply(Command::Navigate {
            input: "https://bank.example/login".into(),
        })
        .unwrap();
    assert!(favicon(&mut state).is_some());
    // Another origin: the bank's icon must not stay next to it, even if the new site's
    // icon never comes or the load ends on an error page.
    state
        .apply(Command::Navigate {
            input: "evil.example".into(),
        })
        .unwrap();
    assert_eq!(favicon(&mut state), None);
}

#[test]
fn toggle_bookmark_adds_then_removes_the_active_tab() {
    let mut state = State::default();
    let tab = new_tab(&mut state, "https://example.org/");
    state.tab_mut(&tab).unwrap().title = "Example".into();
    assert_eq!(
        state.apply(Command::ToggleBookmark).unwrap(),
        Effect::SendState
    );
    let marks = &active(&state).bookmarks;
    assert_eq!(marks.len(), 1);
    assert_eq!(marks[0].url, "https://example.org/");
    assert_eq!(marks[0].title, "Example");
    assert!(state.is_bookmarked(&state.active_space_id, "https://example.org/"));

    state.apply(Command::ToggleBookmark).unwrap();
    assert!(active(&state).bookmarks.is_empty());
    // Pinned tabs stay as they are.
    assert!(active(&state).pinned.is_empty());
}

#[test]
fn bookmarks_belong_to_their_space() {
    let mut state = State::default();
    new_tab(&mut state, "https://example.org/");
    state.apply(Command::ToggleBookmark).unwrap();
    let first = state.active_space_id.clone();
    new_space(&mut state, "Work");
    assert!(active(&state).bookmarks.is_empty());
    assert!(!state.is_bookmarked(&state.active_space_id, "https://example.org/"));
    assert!(state.is_bookmarked(&first, "https://example.org/"));
}

#[test]
fn only_web_pages_can_be_bookmarked() {
    let mut state = State::default();
    assert_eq!(
        state.apply(Command::ToggleBookmark),
        Err(ModelError::NoActiveTab)
    );
    new_tab(&mut state, "about:blank");
    assert_eq!(
        state.apply(Command::ToggleBookmark),
        Err(ModelError::NotBookmarkable)
    );
    assert!(active(&state).bookmarks.is_empty());
}

#[test]
fn history_is_on_by_default_and_switches_per_space() {
    let mut state = State::default();
    assert!(active(&state).history);
    state.apply(Command::SetHistory { enabled: false }).unwrap();
    assert!(!active(&state).history);
    new_space(&mut state, "Work");
    assert!(active(&state).history);
}

#[test]
fn settings_have_private_defaults_and_apply_at_once() {
    let mut state = State::default();
    assert!(!state.developer_mode);
    assert_eq!(state.search_engine, SearchEngine::DuckDuckGo);
    let engine = SearchEngine::Startpage;
    state.apply(Command::SetSearchEngine { engine }).unwrap();
    state
        .apply(Command::SetDeveloperMode { enabled: true })
        .unwrap();
    assert!(state.developer_mode);
    // The next search uses the engine, in a new tab and in the active one.
    let first = new_tab(&mut state, "rust");
    assert_eq!(
        state.tab_mut(&first).unwrap().url,
        "https://www.startpage.com/sp/search?query=rust"
    );
    state
        .apply(Command::Navigate {
            input: "gpui".into(),
        })
        .unwrap();
    assert_eq!(
        state.tab_mut(&first).unwrap().url,
        "https://www.startpage.com/sp/search?query=gpui"
    );
}

#[test]
fn clearing_all_data_gives_every_space_an_empty_storage() {
    let mut state = State::default();
    let work = new_space(&mut state, "Work");
    let index = state.spaces.iter().position(|s| s.id == work).unwrap();
    state.spaces[index].storage = Some("own".into());
    let before = state.storages();
    let tab = new_tab(&mut state, "a.example");
    assert_eq!(
        state.apply(Command::ClearBrowsingData),
        Ok(Effect::SendState)
    );
    assert_eq!(state.storages().len(), 2, "still separate");
    assert!(state.storages().is_disjoint(&before));
    assert!(state.tab_mut(&tab).is_some(), "tabs stay");
}

#[test]
fn updating_the_filter_lists_changes_no_state() {
    let mut state = State::default();
    let before = state.clone();
    assert_eq!(
        state.apply(Command::UpdateFilterLists),
        Ok(Effect::UpdateFilterLists)
    );
    assert_eq!(state, before);
}

fn close(state: &mut State, tab: &str) {
    let tab_id = tab.into();
    state.apply(Command::CloseTab { tab_id }).unwrap();
}

#[test]
fn reopen_brings_back_the_last_closed_tab_at_its_place() {
    let mut state = State::default();
    let a = new_tab(&mut state, "a.org");
    let b = new_tab(&mut state, "b.org");
    let c = new_tab(&mut state, "c.org");
    state.tab_mut(&b).unwrap().title = "B".into();
    close(&mut state, &b);
    let effect = state.apply(Command::ReopenTab).unwrap();
    let s = active(&state);
    let new = &s.tabs[1];
    assert_eq!(ids(&s.tabs), [a.as_str(), new.id.as_str(), c.as_str()]);
    assert_eq!(
        (new.url.as_str(), new.title.as_str()),
        ("https://b.org/", "B")
    );
    assert_ne!(new.id, b);
    assert_eq!(s.active_tab_id.as_ref(), Some(&new.id));
    assert_eq!(
        effect,
        Effect::Load {
            tab_id: new.id.clone(),
            url: "https://b.org/".into()
        }
    );
    // Only once.
    assert_eq!(
        state.apply(Command::ReopenTab),
        Err(ModelError::NothingToReopen)
    );
}

#[test]
fn reopen_restores_a_pinned_tab_and_clamps_the_place() {
    let mut state = State::default();
    let sid = state.active_space_id.clone();
    let p = new_tab(&mut state, "p.org");
    move_tab(&mut state, &p, &sid, 0, true);
    let a = new_tab(&mut state, "a.org");
    let b = new_tab(&mut state, "b.org");
    close(&mut state, &p);
    close(&mut state, &b);
    close(&mut state, &a);
    // The newest first; b was second, the list is shorter or as long now.
    state.apply(Command::ReopenTab).unwrap();
    assert_eq!(active(&state).tabs[0].url, "https://a.org/");
    let a = active(&state).tabs[0].id.clone();
    close(&mut state, &a);
    state.closed.pop();
    state.apply(Command::ReopenTab).unwrap();
    assert_eq!(active(&state).tabs[0].url, "https://b.org/");
    state.apply(Command::ReopenTab).unwrap();
    assert_eq!(active(&state).pinned[0].url, "https://p.org/");
}

#[test]
fn reopen_uses_only_the_active_space() {
    let mut state = State::default();
    let first = state.active_space_id.clone();
    let a = new_tab(&mut state, "a.org");
    close(&mut state, &a);
    new_space(&mut state, "Work");
    assert_eq!(
        state.apply(Command::ReopenTab),
        Err(ModelError::NothingToReopen)
    );
    assert_eq!(
        ModelError::NothingToReopen.to_string(),
        "No closed tab to reopen."
    );
    let space_id = first;
    state.apply(Command::ActivateSpace { space_id }).unwrap();
    assert!(state.apply(Command::ReopenTab).is_ok());
}

#[test]
fn the_list_keeps_25_tabs_and_only_http_urls() {
    let mut state = State::default();
    for i in 0..26 {
        let t = new_tab(&mut state, &format!("https://t{i}.org/"));
        close(&mut state, &t);
    }
    let t = new_tab(&mut state, "about:blank");
    close(&mut state, &t);
    assert_eq!(state.closed.len(), 25);
    assert_eq!(state.closed[0].url, "https://t1.org/");
    assert_eq!(state.closed[24].url, "https://t25.org/");
}

/// A page can open and close tabs: it must not push out what the user closed, and a download's
/// tab must not start the download again.
#[test]
fn a_tab_closed_without_the_user_is_not_kept() {
    let mut state = State::default();
    let a = new_tab(&mut state, "a.org");
    let effect = state.close_tab(&a);
    assert_eq!(effect, Ok(Effect::Closed { tab_ids: vec![a] }));
    assert!(state.closed.is_empty());
}

#[test]
fn clearing_history_or_site_data_or_deleting_the_space_forgets_its_closed_tabs() {
    // One closed tab in each of: a shared space, another shared one, one with its own logins.
    let setup = || {
        let mut state = State::default();
        new_space(&mut state, "Shared");
        let name = "Own".into();
        let (color, icon) = ("#112233".into(), Icon::Work);
        state
            .apply(Command::NewSpace {
                name,
                color,
                icon,
                isolated: true,
            })
            .unwrap();
        let spaces: Vec<String> = state.spaces.iter().map(|s| s.id.clone()).collect();
        for space_id in spaces.iter().rev().cloned() {
            state.apply(Command::ActivateSpace { space_id }).unwrap();
            let t = new_tab(&mut state, "a.org");
            close(&mut state, &t);
        }
        (state, spaces)
    };
    // Each time the first space is the active one.
    let left = |command: &dyn Fn(&[String]) -> Command| {
        let (mut state, spaces) = setup();
        state.apply(command(&spaces)).unwrap();
        spaces
            .iter()
            .map(|id| state.closed.iter().any(|c| c.space_id == *id))
            .collect::<Vec<_>>()
    };
    for range in [
        HistoryRange::LastHour,
        HistoryRange::LastDay,
        HistoryRange::All,
    ] {
        let clear = left(&|_| Command::ClearHistory { range });
        assert_eq!(clear, [false, true, true], "{range:?}");
    }
    let space = |i: usize| move |s: &[String]| s[i].clone();
    let site_data = |i| {
        left(&move |s| Command::ClearSiteData {
            space_id: space(i)(s),
        })
    };
    assert_eq!(site_data(0), [false, false, true], "shared logins");
    assert_eq!(site_data(2), [true, true, false], "its own logins");
    let deleted = left(&|s| Command::DeleteSpace {
        space_id: space(1)(s),
    });
    assert_eq!(deleted, [true, false, true]);
    assert_eq!(left(&|_| Command::ClearBrowsingData), [false; 3]);
}

#[test]
fn blocking_goes_off_for_one_site() {
    let mut state = State::default();
    let open = |state: &mut State, url: &str| {
        let input = Some(url.to_owned());
        state.apply(Command::NewTab { input }).unwrap();
        state.spaces[0].active_tab_id.clone().unwrap()
    };
    let tab = open(&mut state, "https://www.a.example/page");
    let set = |site: &str, enabled| Command::SetSiteShield {
        site: site.into(),
        enabled,
    };
    let reload = Ok(Effect::Reload { tab_id: tab });
    assert_eq!(state.apply(set("a.example", false)), reload);
    assert_eq!(state.apply(set("a.example", false)), reload);
    assert_eq!(state.shield.off_sites, ["a.example"]);
    // Not on screen: nothing to load again.
    assert_eq!(state.apply(set("b.example", false)), Ok(Effect::SendState));
    assert_eq!(state.shield.off_sites, ["a.example", "b.example"]);
    assert_eq!(state.apply(set("a.example", true)), reload);
    assert_eq!(state.shield.off_sites, ["b.example"]);
    state.apply(Command::SetShield { enabled: false }).unwrap();
    assert_eq!(state.apply(set("a.example", false)), Ok(Effect::SendState));
    state.apply(Command::ClearBrowsingData).unwrap();
    assert!(state.shield.off_sites.is_empty());
}

#[test]
fn a_shield_site_is_the_host_without_www() {
    let site = |url: &str| suvo_model::shield_site(url);
    for (url, expected) in [
        ("https://www.a.example/x?y", "a.example"),
        ("http://A.example:8080/", "a.example"),
        ("https://mail.a.example/", "mail.a.example"),
        ("http://127.0.0.1:3000/", "127.0.0.1"),
        ("http://[::1]:3000/", "[::1]"),
    ] {
        assert_eq!(site(url).as_deref(), Some(expected), "{url}");
    }
    for url in ["about:blank", "data:text/html,x", "file:///tmp/x", ""] {
        assert_eq!(site(url), None, "{url}");
    }
}
