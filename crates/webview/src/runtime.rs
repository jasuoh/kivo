//! CEF start-up and shutdown for off-screen rendering: sub-processes through the same binary,
//! a private profile, `crates/hardening` applied, and no JavaScript-to-native bridge (no render
//! process handler, no V8 extension, no message router, no custom scheme).

use std::collections::HashMap;
use std::fmt;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use browser_hardening::{PrefScope, PrefValue};
use cef::{
    App, BrowserProcessHandler, CefString, CefStringUtf16, CommandLine, ImplApp, ImplBrowser,
    ImplBrowserHost, ImplBrowserProcessHandler, ImplCommandLine, ImplPreferenceManager, ImplValue,
    LogSeverity, Settings, WrapApp, WrapBrowserProcessHandler, api_hash, args::Args, rc::Rc as _,
    sys, wrap_app, wrap_browser_process_handler,
};

use crate::profile;

/// Browsers alive in this process, by CEF browser id; [`shutdown`] closes the rest.
pub(crate) static OPEN_BROWSERS: Mutex<Option<HashMap<i32, cef::Browser>>> = Mutex::new(None);

/// Why CEF could not start.
#[derive(Debug)]
pub enum InitError {
    /// No absolute `XDG_DATA_HOME` or `HOME` to put the profile under.
    NoProfileDir,
    /// The profile directory could not be created or made private.
    Profile(std::io::Error),
    /// `cef::initialize` failed (another instance on the same profile, missing resources, ...).
    Cef,
}

impl fmt::Display for InitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoProfileDir => write!(f, "no profile directory: set XDG_DATA_HOME or HOME"),
            Self::Profile(e) => write!(f, "cannot create the profile directory: {e}"),
            Self::Cef => write!(f, "CEF failed to initialize"),
        }
    }
}

impl std::error::Error for InitError {}

/// Must be the first call in `main`. Every Chromium sub-process (renderer, GPU, utility) runs
/// this binary: for them it runs the process to completion and returns `Some(exit code)`; in
/// the browser process it returns `None`.
pub fn run_subprocess() -> Option<i32> {
    let _ = api_hash(sys::CEF_API_VERSION_LAST, 0);
    let args = Args::new();
    let is_browser = args
        .as_cmd_line()
        .is_some_and(|cmd| cmd.has_switch(Some(&CefString::from("type"))) != 1);
    let mut app = new_app();
    let code = cef::execute_process(
        Some(args.as_main_args()),
        Some(&mut app),
        std::ptr::null_mut(),
    );
    (!is_browser).then_some(code)
}

/// Starts CEF in the browser process with off-screen rendering and its own UI thread
/// (`multi_threaded_message_loop`, Linux and Windows; macOS needs an external message pump,
/// decision 0002). The profile lives in `$XDG_DATA_HOME/browser-dev` (mode 0700). The sandbox
/// stays on; containers running as root pass `--no-sandbox` on the command line (decision 0001).
pub fn initialize() -> Result<(), InitError> {
    let root =
        profile::root_cache_path(std::env::var_os("XDG_DATA_HOME"), std::env::var_os("HOME"))
            .ok_or(InitError::NoProfileDir)?;
    initialize_with_profile(&root)
}

/// [`initialize`] with an explicit profile root (created with mode 0700).
pub fn initialize_with_profile(root: &Path) -> Result<(), InitError> {
    let cache = root.join("profile");
    profile::create_private_dir(root).map_err(InitError::Profile)?;
    profile::create_private_dir(&cache).map_err(InitError::Profile)?;
    *OPEN_BROWSERS.lock().unwrap_or_else(|e| e.into_inner()) = Some(HashMap::new());
    let settings = Settings {
        windowless_rendering_enabled: 1,
        multi_threaded_message_loop: 1,
        root_cache_path: CefString::from(root.to_string_lossy().as_ref()),
        cache_path: CefString::from(cache.to_string_lossy().as_ref()),
        log_severity: LogSeverity::WARNING,
        ..Default::default()
    };
    let args = Args::new();
    let mut app = new_app();
    let ok = cef::initialize(
        Some(args.as_main_args()),
        Some(&settings),
        Some(&mut app),
        std::ptr::null_mut(),
    );
    if ok == 1 { Ok(()) } else { Err(InitError::Cef) }
}

/// Closes every browser still open, waits (at most five seconds) until CEF destroyed them, and
/// shuts CEF down. Call on the thread that called [`initialize`], after the UI loop ended.
pub fn shutdown() {
    let open: Vec<cef::Browser> = OPEN_BROWSERS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .map(|m| m.values().cloned().collect())
        .unwrap_or_default();
    for browser in open {
        if let Some(host) = browser.host() {
            host.close_browser(1);
        }
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline
        && OPEN_BROWSERS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .is_some_and(|m| !m.is_empty())
    {
        std::thread::sleep(Duration::from_millis(20));
    }
    cef::shutdown();
}

fn new_app() -> App {
    WebviewApp::new()
}

/// Switches that would let another process drive the browser (Trust: DevTools open only
/// through `OpenDevTools`, `--remote-debugging-port` is never set). Removed from the command line.
const REMOTE_DEBUGGING_SWITCHES: &[&str] = &["remote-debugging-port", "remote-debugging-pipe"];

/// Removes [`REMOTE_DEBUGGING_SWITCHES`], then appends the hardening switches, merging `disable-features` with a value already given on
/// the command line (Chromium keeps one value per switch).
fn apply_switches(command_line: &mut CommandLine) {
    for name in REMOTE_DEBUGGING_SWITCHES {
        let name = CefString::from(*name);
        if command_line.has_switch(Some(&name)) == 1 {
            eprintln!("webview: ignoring --{name}: DevTools open only through the chrome");
            command_line.remove_switch(Some(&name));
        }
    }
    for switch in browser_hardening::switches() {
        let name = CefString::from(switch.name);
        match switch.value {
            Some(value) => {
                let existing = CefString::from(&command_line.switch_value(Some(&name))).to_string();
                let value = if switch.name == "disable-features" && !existing.is_empty() {
                    format!("{existing},{value}")
                } else {
                    value
                };
                command_line
                    .append_switch_with_value(Some(&name), Some(&CefString::from(value.as_str())));
            }
            None => command_line.append_switch(Some(&name)),
        }
    }
}

/// Sets the hardening preferences on the global request context (profile prefs) and the global
/// preference manager (local state). Runs on the CEF UI thread once the context exists.
fn apply_prefs(profile: Option<cef::RequestContext>) {
    let global = cef::preference_manager_get_global();
    for pref in browser_hardening::prefs() {
        let Some(mut value) = cef::value_create() else {
            continue;
        };
        match pref.value {
            PrefValue::Bool(b) => value.set_bool(b.into()),
            PrefValue::Int(i) => value.set_int(i),
            PrefValue::Str(s) => value.set_string(Some(&CefString::from(s))),
        };
        let name = CefString::from(pref.name);
        let mut error = CefString::default();
        let ok = match pref.scope {
            PrefScope::Profile => profile
                .as_ref()
                .map(|c| c.set_preference(Some(&name), Some(&mut value), Some(&mut error))),
            PrefScope::Global => global
                .as_ref()
                .map(|m| m.set_preference(Some(&name), Some(&mut value), Some(&mut error))),
        };
        if ok != Some(1) {
            eprintln!("webview: cannot set preference {}: {error}", pref.name);
        }
    }
}

wrap_app! {
    struct WebviewApp;

    impl App {
        fn on_before_command_line_processing(
            &self,
            process_type: Option<&CefStringUtf16>,
            command_line: Option<&mut CommandLine>,
        ) {
            // Only the browser process (empty type) reads these; sub-processes inherit them.
            let is_browser = process_type.is_none_or(|t| t.to_string().is_empty());
            if let (true, Some(command_line)) = (is_browser, command_line) {
                apply_switches(command_line);
            }
        }

        fn browser_process_handler(&self) -> Option<BrowserProcessHandler> {
            Some(WebviewBrowserProcessHandler::new())
        }
    }
}

wrap_browser_process_handler! {
    struct WebviewBrowserProcessHandler;

    impl BrowserProcessHandler {
        fn on_context_initialized(&self) {
            apply_prefs(cef::request_context_get_global_context());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cef::ImplCommandLine;

    #[test]
    fn remote_debugging_switches_are_removed_and_hardening_added() {
        // CEF checks the API version before any other call.
        let _ = api_hash(sys::CEF_API_VERSION_LAST, 0);
        let mut command_line = cef::command_line_create().expect("command line");
        // As if given in argv (`init_from_string` is Windows-only in CEF).
        let set = |cl: &mut cef::CommandLine, name: &str, value: &str| {
            cl.append_switch_with_value(Some(&CefString::from(name)), Some(&CefString::from(value)))
        };
        set(&mut command_line, "remote-debugging-port", "9222");
        set(&mut command_line, "remote-debugging-pipe", "");
        set(&mut command_line, "disable-features", "Foo");
        apply_switches(&mut command_line);
        let has = |name: &str| command_line.has_switch(Some(&CefString::from(name))) == 1;
        assert!(!has("remote-debugging-port"));
        assert!(!has("remote-debugging-pipe"));
        assert!(has("disable-component-update"));
        let features =
            CefString::from(&command_line.switch_value(Some(&CefString::from("disable-features"))))
                .to_string();
        assert!(features.starts_with("Foo,"), "{features}");
        assert!(features.contains("PreconnectToSearch"), "{features}");
    }
}
