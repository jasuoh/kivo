//! The browser binary. Every Chromium process (browser, renderer, GPU, utility) runs this
//! executable; `run_subprocess` returns early for the sub-processes.
//!
//! Start-up: CEF with the `crates/hardening` switches and preferences (`browser_webview`), the
//! shield's filter lists, the session from the profile, then one GPUI window with the chrome.
//! Arguments that are not switches open as new tabs (typed input).

mod browser;
mod filters;
mod tabs;

use std::process::ExitCode;

use browser_chrome::Assets;
use browser_model::{Command, State};
use gpui::{App, AppContext as _, Bounds, WindowBounds, WindowOptions, px, size};
use gpui_platform::application;

use crate::browser::Browser;

fn main() -> ExitCode {
    if let Some(code) = browser_webview::run_subprocess() {
        return ExitCode::from(code.clamp(0, 255) as u8);
    }
    let Some(root) = browser_webview::root_cache_path(
        std::env::var_os("XDG_DATA_HOME"),
        std::env::var_os("HOME"),
    ) else {
        eprintln!("no profile directory: set XDG_DATA_HOME or HOME");
        return ExitCode::FAILURE;
    };
    if let Err(error) = browser_webview::initialize_with_profile(&root) {
        eprintln!("{error}");
        return ExitCode::FAILURE;
    }
    browser_webview::set_shield(filters::load(
        &filters::lists_dir(std::env::var_os("DATA_DIR")),
        &root.join("shield.dat"),
    ));

    let session = root.join("session.json");
    let mut state = match State::load(&session) {
        Ok(state) => tabs::restored(state),
        Err(error) => {
            eprintln!("cannot read the session {}: {error}", session.display());
            State::default()
        }
    };
    for input in std::env::args().skip(1).filter(|a| !a.starts_with("--")) {
        if let Err(error) = state.apply(Command::NewTab { input: Some(input) }) {
            eprintln!("{error}");
        }
    }

    application().with_assets(Assets).run(move |cx: &mut App| {
        browser_chrome::init(cx);
        let bounds = Bounds::centered(None, size(px(1280.), px(800.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            ..Default::default()
        };
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        cx.open_window(options, move |window, cx| {
            window.set_window_title("Browser");
            cx.new(|cx| Browser::new(state, session, window, cx))
        })
        .detach();
        cx.activate(true);
    });
    browser_webview::shutdown();
    ExitCode::SUCCESS
}
