//! The browser binary. Every Chromium process (browser, renderer, GPU, utility) runs this
//! executable; `run_subprocess` returns early for the sub-processes.
//!
//! Start-up: CEF with the `crates/hardening` switches and preferences (`browser_webview`), the
//! shield's filter lists, the session and history from the profile, then one GPUI window with
//! the chrome. Arguments that are not switches open as new tabs (typed input).

mod browser;
mod filters;
mod history;
mod session;
mod tabs;

use std::ffi::OsString;
use std::process::ExitCode;

use browser_chrome::Assets;
use browser_model::Command;
use gpui::{App, AppContext as _, Bounds, WindowBounds, WindowOptions, px, size};
use gpui_platform::application;

use crate::browser::Browser;
use crate::session::Session;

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
    let exe = std::env::current_exe().ok();
    browser_webview::set_shield(filters::load(
        &filters::lists_dirs(exe.as_deref(), std::env::var_os("DATA_DIR"), &root),
        &root.join("shield.dat"),
    ));

    let (session, mut state) = Session::open(root.join("session.json"));
    let history = history::open(&root.join("history.jsonl"));
    for input in typed_args(std::env::args_os().skip(1)) {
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
            cx.new(|cx| Browser::new(state, session, history, window, cx))
        })
        .detach();
        cx.activate(true);
    });
    browser_webview::shutdown();
    ExitCode::SUCCESS
}

/// Arguments that open as tabs: not switches (`--...`) and valid UTF-8. Anything else is
/// skipped, never a panic (`std::env::args` panics on a non-UTF-8 argument).
fn typed_args(args: impl IntoIterator<Item = OsString>) -> Vec<String> {
    args.into_iter()
        .filter_map(|a| a.into_string().ok())
        .filter(|a| !a.starts_with("--"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_args_skip_switches_and_non_utf8() {
        #[cfg(unix)]
        let bad = {
            use std::os::unix::ffi::OsStringExt as _;
            OsString::from_vec(vec![0x66, 0x6f, 0x80])
        };
        #[cfg(windows)]
        let bad = {
            use std::os::windows::ffi::OsStringExt as _;
            OsString::from_wide(&[0x66, 0xD800])
        };
        let args = [
            OsString::from("example.com"),
            OsString::from("--no-sandbox"),
            bad,
            OsString::from("rust lang"),
        ];
        assert_eq!(typed_args(args), ["example.com", "rust lang"]);
    }
}
