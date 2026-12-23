//! The chrome against an in-memory `State`, no CEF: `cargo run -p kivo-chrome --example demo`.
//!
//! `--reduce-motion` turns off animations; `--empty` starts without tabs; `--compact` starts in
//! compact mode; `--split` starts with the active tab split with the next one.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{App, AppContext as _, Bounds, WindowBounds, WindowOptions, px, size};
use gpui_platform::application;
use kivo_chrome::{Assets, Chrome, Theme, in_memory};
use kivo_model::{Command, State};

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
            icon: kivo_model::Icon::Work,
            isolated: false,
        })
        .unwrap();
    state
        .apply(Command::NewSpace {
            name: "Reading".into(),
            color: "#c46b8f".into(),
            icon: kivo_model::Icon::Book,
            isolated: false,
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
    let mut initial = if args.iter().any(|a| a == "--empty") {
        State::default()
    } else {
        demo_state()
    };
    initial.compact = args.iter().any(|a| a == "--compact");
    if args.iter().any(|a| a == "--split") {
        let space = &initial.spaces[0];
        if let (Some(left), Some(right)) = (space.tabs.first(), space.tabs.get(1)) {
            let split = kivo_model::Split {
                left: left.id.clone(),
                right: right.id.clone(),
                ratio: 0.5,
            };
            initial
                .apply(Command::Split { split: Some(split) })
                .expect("demo tabs exist");
        }
    }

    application().with_assets(Assets).run(move |cx: &mut App| {
        kivo_chrome::init(cx);
        cx.set_reduce_motion(reduce_motion);
        let state = Rc::new(RefCell::new(initial.clone()));
        let bounds = Bounds::centered(None, size(px(1440.), px(900.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            ..Default::default()
        };
        cx.open_window(options, move |window, cx| {
            let chrome = cx.new(|cx| Chrome::new(initial, Theme::default(), window, cx));
            in_memory::connect(&chrome, state, cx).detach();
            chrome
        })
        .detach();
        cx.activate(true);
    });
}
