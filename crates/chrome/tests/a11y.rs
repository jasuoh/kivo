//! What assistive technology sees of the chrome's text fields (GPUI's AccessKit tree).

use gpui::{TestAppContext, VisualTestContext};
use suvo_chrome::{Chrome, DialogKind, DialogRequest, Theme};
use suvo_model::{Command, State};

fn state_with_a_tab() -> State {
    let mut state = State::default();
    state
        .apply(Command::NewTab {
            input: Some("https://a.example/".into()),
        })
        .unwrap();
    state
}

/// The text field holding keyboard focus in the last a11y frame.
fn focused_text_field(cx: &mut VisualTestContext) -> serde_json::Value {
    let json = cx
        .update(|window, _| window.debug_a11y_tree_json())
        .expect("a11y tree built");
    let tree: serde_json::Value = serde_json::from_str(&json).unwrap();
    let focus = tree["gpui_focus"].as_str().expect("a focused node");
    let node = tree["nodes"][focus].clone();
    assert_eq!(node["aria"]["role"], "TextInput", "focus on {node}");
    node
}

#[gpui::test]
fn the_command_bar_field_is_named_with_its_shortcut(cx: &mut TestAppContext) {
    cx.update(suvo_chrome::init);
    let (_chrome, cx) = cx.add_window_view(|window, cx| {
        Chrome::new(state_with_a_tab(), Theme::default(), window, cx)
    });
    cx.simulate_accessibility_activation();
    cx.simulate_keystrokes("ctrl-l");
    cx.run_until_parked();
    let aria = &focused_text_field(cx)["aria"];
    assert_eq!(aria["label"], "Address and search");
    assert_eq!(aria["keyboard_shortcut"], "Ctrl+L");
    assert_eq!(aria["value"], "https://a.example/");
}

#[gpui::test]
fn the_address_is_the_page_shown(cx: &mut TestAppContext) {
    cx.update(suvo_chrome::init);
    let (chrome, cx) = cx.add_window_view(|window, cx| {
        Chrome::new(state_with_a_tab(), Theme::default(), window, cx)
    });
    cx.simulate_accessibility_activation();
    let tab = chrome.read_with(cx, |chrome, _| chrome.state().spaces[0].tabs[0].id.clone());
    let mut shown = |url: &str| {
        chrome.update(cx, |chrome, cx| {
            chrome.set_page_urls([(tab.clone(), url.to_owned())].into(), cx)
        });
        cx.run_until_parked();
        let json = cx
            .update(|window, _| window.debug_a11y_tree_json())
            .unwrap();
        let tree: serde_json::Value = serde_json::from_str(&json).unwrap();
        let labels = tree["nodes"].as_object().unwrap().values();
        labels
            .filter_map(|n| n["aria"]["label"].as_str()?.strip_prefix("Address: "))
            .next()
            .map(str::to_owned)
    };
    // The tab's own URL is what was typed; the page is still another one.
    assert_eq!(
        shown("https://b.example/"),
        Some("https://b.example/".into())
    );
    assert_eq!(
        shown("https://bank.example@b.example/"),
        Some("https://b.example/".into())
    );
    assert_eq!(shown("about:blank"), Some("about:blank".into()));
}

fn prompt(message: &str) -> DialogRequest {
    DialogRequest {
        kind: DialogKind::Prompt,
        url: "https://a.example/".into(),
        page_url: "https://a.example/".into(),
        message: message.into(),
        default_prompt: "Ada".into(),
    }
}

fn show_prompt(cx: &mut TestAppContext, message: &str) -> serde_json::Value {
    cx.update(suvo_chrome::init);
    let (chrome, cx) = cx.add_window_view(|window, cx| {
        Chrome::new(state_with_a_tab(), Theme::default(), window, cx)
    });
    cx.simulate_accessibility_activation();
    let tab = chrome.read_with(cx, |chrome, _| chrome.state().spaces[0].tabs[0].id.clone());
    cx.update(|window, cx| {
        chrome.update(cx, |chrome, cx| {
            chrome.show_dialog(&tab, prompt(message), true, window, cx)
        })
    });
    cx.run_until_parked();
    focused_text_field(cx)
}

#[gpui::test]
fn the_prompt_field_is_named_by_the_page_message(cx: &mut TestAppContext) {
    let aria = &show_prompt(cx, "Your\nname?")["aria"];
    // The plain, capped message the dialog shows.
    assert_eq!(aria["label"], "Your name?");
    assert_eq!(aria["value"], "Ada");
}

#[gpui::test]
fn a_prompt_without_a_message_is_named_by_its_origin(cx: &mut TestAppContext) {
    let aria = &show_prompt(cx, "")["aria"];
    assert_eq!(aria["label"], "https://a.example says");
}

#[gpui::test]
fn the_sign_in_names_its_fields_and_who_asks(cx: &mut TestAppContext) {
    cx.update(suvo_chrome::init);
    let (chrome, cx) = cx.add_window_view(|window, cx| {
        Chrome::new(state_with_a_tab(), Theme::default(), window, cx)
    });
    cx.simulate_accessibility_activation();
    let tab = chrome.read_with(cx, |chrome, _| chrome.state().spaces[0].tabs[0].id.clone());
    for (proxy, url, title) in [
        (false, "https://a.example/x", "Sign in to https://a.example"),
        (
            true,
            "http://proxy.example:3128",
            "Sign in to the proxy proxy.example:3128",
        ),
    ] {
        let request = DialogRequest {
            kind: DialogKind::SignIn { proxy },
            url: url.into(),
            ..prompt("")
        };
        cx.update(|window, cx| {
            chrome.update(cx, |chrome, cx| {
                chrome.close_dialog(&tab, cx);
                chrome.show_dialog(&tab, request, true, window, cx)
            })
        });
        cx.run_until_parked();
        assert_eq!(focused_text_field(cx)["aria"]["label"], "User name");
        let json = cx
            .update(|window, _| window.debug_a11y_tree_json())
            .unwrap();
        let tree: serde_json::Value = serde_json::from_str(&json).unwrap();
        let labels: Vec<_> = tree["nodes"]
            .as_object()
            .unwrap()
            .values()
            .filter_map(|n| n["aria"]["label"].as_str())
            .collect();
        for label in [title, "Password", "Sign in", "Cancel"] {
            assert!(labels.contains(&label), "{label} in {labels:?}");
        }
    }
}
