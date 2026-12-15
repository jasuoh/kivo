//! The chrome against an in-memory `State`, no CEF: `cargo run -p browser-chrome --example demo`.
//!
//! `--reduce-motion` turns off animations; `--empty` starts without tabs.

use std::cell::RefCell;
use std::rc::Rc;

use browser_chrome::{Assets, Chrome, Theme, in_memory};
use browser_model::{Command, State};
use gpui::{App, AppContext as _, Bounds, WindowBounds, WindowOptions, px, size};
use gpui_platform::application;

fn demo_state() -> State {
    let mut state = State::default();
    let tabs = [
        "https://www.rust-lang.org/",
        "https://en.wikipedia.org/wiki/Web_browser",
        "https://docs.rs/gpui",
        "https://github.com/zed-industries/zed",
        "https://example.com/",
    ];
    for url in tabs {
        state
            .apply(Command::NewTab {
                input: Some(url.into()),
            })
            .unwrap();
    }
    let titles = [
        "Rust Programming Language",
        "Web browser - Wikipedia",
        "gpui - Rust",
        "zed-industries/zed: Code at the speed of thought",
        "Example Domain",
    ];
    let space = &mut state.spaces[0];
    for (tab, title) in space.tabs.iter_mut().zip(titles) {
        tab.title = title.into();
    }
    space.tabs[2].loading = true;
    for _ in 0..2 {
        let tab = space.tabs.remove(0);
        space.pinned.push(tab);
    }
    space.active_tab_id = Some(space.tabs[0].id.clone());
    state.shield.blocked_on_active_tab = 12;
    state
        .apply(Command::NewSpace {
            name: "Work".into(),
            color: "#5b8def".into(),
            icon: browser_model::Icon::Work,
        })
        .unwrap();
    state
        .apply(Command::NewSpace {
            name: "Reading".into(),
            color: "#c46b8f".into(),
            icon: browser_model::Icon::Book,
        })
        .unwrap();
    let first = state.spaces[0].id.clone();
    state
        .apply(Command::ActivateSpace { space_id: first })
        .unwrap();
    state
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let reduce_motion = args.iter().any(|a| a == "--reduce-motion");
    let initial = if args.iter().any(|a| a == "--empty") {
        State::default()
    } else {
        demo_state()
    };
    let open_bar = args.iter().any(|a| a == "--command-bar");

    application().with_assets(Assets).run(move |cx: &mut App| {
        browser_chrome::init(cx);
        cx.set_reduce_motion(reduce_motion);
        let state = Rc::new(RefCell::new(initial.clone()));
        let bounds = Bounds::centered(None, size(px(1440.), px(900.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            ..Default::default()
        };
        cx.open_window(options, move |window, cx| {
            let chrome = cx.new(|cx| {
                let mut chrome = Chrome::new(initial, Theme::default(), window, cx);
                if open_bar {
                    chrome.open_command_bar(browser_chrome::BarMode::NewTab, window, cx);
                }
                chrome
            });
            in_memory::connect(&chrome, state, cx).detach();
            chrome
        })
        .detach();
        cx.activate(true);
    });
}
