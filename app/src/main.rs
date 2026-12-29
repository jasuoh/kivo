//! The browser binary. Every Chromium process (browser, renderer, GPU, utility) runs this
//! executable; `run_subprocess` returns early for the sub-processes.
//!
//! Start-up: CEF with the `crates/hardening` switches and preferences (`suvo_webview`), the
//! shield's filter lists, the session and history from the profile, then one GPUI window with
//! the chrome. Arguments that are not switches open as new tabs (typed input). A second launch
//! on the same profile exits; the running instance opens its page URLs as tabs and comes
//! forward (#107).

mod browser;
mod crash_note;
mod downloads;
mod extensions;
mod filter_update;
mod filters;
mod history;
mod import;
mod menu;
mod new_version;
mod print;
mod session;
mod tabs;
mod upload;

use std::ffi::OsString;
use std::process::ExitCode;

use gpui::{App, AppContext as _, Bounds, WindowBounds, WindowOptions, px, size};
use gpui_platform::application;
use suvo_chrome::Assets;
use suvo_model::{Command, State};
use suvo_webview::{ComponentOptIns, InitError};

use crate::browser::Browser;
use crate::filters::FilterLists;
use crate::import::Importer;
use crate::session::Session;

fn main() -> ExitCode {
    if let Some(code) = suvo_webview::run_subprocess() {
        return ExitCode::from(code.clamp(0, 255) as u8);
    }
    let root = match suvo_webview::profile_root() {
        Ok(root) => root,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    };
    // Read before CEF starts: protected content (#89), security updates (#29) and extensions (#94)
    // change CEF's switches.
    let (mut session, mut state) = Session::open(root.join("session.json"));
    suvo_webview::set_protected_content(state.protected_content);
    suvo_webview::set_component_opt_ins(component_opt_ins(&state));
    suvo_webview::set_extensions(extensions::start(&mut state));
    if !state.protected_content {
        remove_widevine_cdm(&root);
    }
    match suvo_webview::initialize_with_profile(&root) {
        Ok(()) => {}
        // Not a failure: a program that opened a link here would report one, or try another browser.
        Err(InitError::AlreadyRunning) => return ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    }
    // Only now is it sure that no other instance has the profile.
    session.repair();
    let (crash, crash_watch) = suvo_webview::watch_crashes(&root);
    let crash_watch = crash_watch
        .inspect_err(|error| eprintln!("app: a crash will leave no note: {error}"))
        .ok();
    if let Some(crash) = crash {
        match crash_note::write(&root, &crash) {
            Ok(()) => session.add_notice(crash_note::NOTICE.into()),
            Err(error) => eprintln!("app: cannot write the crash note: {error}"),
        }
    }
    let filter_lists = FilterLists::new(
        std::env::current_exe().ok(),
        std::env::var_os("DATA_DIR"),
        root.clone(),
    );
    // While the window opens: the first start compiles the lists. Only after CEF started, because
    // a second launch on the same profile ends there and must not touch the cache.
    let loading = filter_lists.load_in_background(suvo_webview::set_shield);

    let importer = Importer::new(
        std::env::var_os("HOME"),
        std::env::var_os("XDG_CONFIG_HOME"),
        &root,
    );
    let copies = importer.clone();
    let history = history::open(&root.join("history.jsonl"));
    for input in typed_args(std::env::args_os().skip(1)) {
        if let Err(error) = state.apply(Command::NewTab { input: Some(input) }) {
            eprintln!("{error}");
        }
    }

    application().with_assets(Assets).run(move |cx: &mut App| {
        suvo_chrome::init(cx);
        let bounds = Bounds::centered(None, size(px(1280.), px(800.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            // The name of the app menu entry (`scripts/menu-entry.sh`): the desktop finds its icon.
            app_id: Some("suvo".into()),
            ..Default::default()
        };
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        cx.open_window(options, move |window, cx| {
            window.set_window_title("Suvo");
            // No page may open before the shield is in place.
            let filters_date = loading.join().expect("loading the filter lists panicked");
            cx.new(|cx| {
                Browser::new(
                    state,
                    session,
                    history,
                    (filter_lists, filters_date),
                    importer,
                    window,
                    cx,
                )
            })
        })
        .detach();
        cx.activate(true);
    });
    suvo_webview::shutdown();
    copies.delete_copies();
    if let Some(watch) = crash_watch {
        watch.quit();
    }
    ExitCode::SUCCESS
}

/// What the user allows the component updater to fetch.
pub(crate) fn component_opt_ins(state: &State) -> ComponentOptIns {
    ComponentOptIns {
        protected_content: state.protected_content,
        security_updates: state.security_updates,
    }
}

/// Where Chromium's component updater installs the Widevine CDM (and its Linux hint file
/// `latest-component-updated-widevine-cdm`): the CEF root cache path, Chromium's user data dir.
const WIDEVINE_CDM_DIR: &str = "WidevineCdm";

/// With protected content off, a CDM downloaded while it was on is deleted before CEF starts
/// (#89): Chromium loads a hinted CDM at startup on Linux, whatever the switches say.
fn remove_widevine_cdm(root: &std::path::Path) {
    let dir = root.join(WIDEVINE_CDM_DIR);
    match std::fs::remove_dir_all(&dir) {
        Ok(()) => eprintln!("app: protected content is off: removed {}", dir.display()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => eprintln!("app: cannot remove {}: {e}", dir.display()),
    }
}

/// Arguments that open as tabs: not switches (`--...`), not local files and valid UTF-8. The
/// desktop hands files to its default browser, and as typed input their path would go to the
/// search engine. Anything else is skipped, never a panic (`std::env::args` panics on a non-UTF-8 argument).
fn typed_args(args: impl IntoIterator<Item = OsString>) -> Vec<String> {
    args.into_iter()
        .filter_map(|a| a.into_string().ok())
        .filter(|a| !a.starts_with("--"))
        .filter(|a| !is_local_file(a))
        .collect()
}

/// An absolute path or a `file:` address.
fn is_local_file(arg: &str) -> bool {
    let scheme = arg.trim_start().get(..5);
    arg.trim_start().starts_with('/') || scheme.is_some_and(|s| s.eq_ignore_ascii_case("file:"))
}

/// The pages a later launch on the same profile hands to the running instance (#107): its
/// arguments are untrusted, so only `http(s)` URLs and `about:blank` are kept (never a search,
/// never another scheme, never a switch).
pub(crate) fn relaunch_urls(args: impl IntoIterator<Item = String>) -> Vec<String> {
    args.into_iter()
        .filter_map(|a| suvo_model::loadable_url(&a))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_setting_opts_in_to_its_own_components() {
        let mut state = State::default();
        assert_eq!(component_opt_ins(&state), ComponentOptIns::default());
        state.security_updates = true;
        assert!(component_opt_ins(&state).security_updates);
        assert!(!component_opt_ins(&state).protected_content);
        state.protected_content = true;
        assert!(component_opt_ins(&state).protected_content);
    }

    #[test]
    fn the_widevine_cdm_is_removed_only_from_its_directory() {
        let root = std::env::temp_dir().join(format!("app-widevine-{}", std::process::id()));
        let cdm = root.join(WIDEVINE_CDM_DIR).join("4.10.2830.0");
        std::fs::create_dir_all(&cdm).unwrap();
        std::fs::write(cdm.join("libwidevinecdm.so"), b"").unwrap();
        std::fs::write(root.join("session.json"), b"{}").unwrap();
        remove_widevine_cdm(&root);
        assert!(!root.join(WIDEVINE_CDM_DIR).exists());
        assert!(root.join("session.json").exists());
        // Nothing to remove: no error, nothing else touched.
        remove_widevine_cdm(&root);
        assert!(root.join("session.json").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_local_file_is_never_searched_for() {
        let args = [
            "/home/a/private.html",
            "file:///home/a/private.html",
            "FILE:/home/a/private.html",
            " /home/a/private.html",
            "https://example.org/a",
            "rust lang",
        ];
        assert_eq!(
            typed_args(args.map(OsString::from)),
            ["https://example.org/a", "rust lang"]
        );
    }

    #[test]
    fn relaunch_urls_keep_only_loadable_page_urls() {
        let args = [
            "https://example.org/",
            "about:blank",
            "example.com",
            "rust lang",
            "--remote-debugging-port=9222",
            "javascript:alert(1)",
            "file:///etc/passwd",
            "chrome://settings",
            "HTTP://Example.COM/a",
        ]
        .map(String::from);
        assert_eq!(
            relaunch_urls(args),
            [
                "https://example.org/",
                "about:blank",
                "http://example.com/a"
            ]
        );
    }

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
