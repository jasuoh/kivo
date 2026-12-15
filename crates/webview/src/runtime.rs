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
    LogSeverity, Settings, ValueType, WrapApp, WrapBrowserProcessHandler, api_hash, args::Args,
    rc::Rc as _, sys, wrap_app, wrap_browser_process_handler,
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

/// Runs a CEF call that reports failure through a `string_byref` error out-parameter and
/// returns that error. The parameter points at a real, empty `cef_string_t`:
/// `CefString::default()` converts to a null pointer, and CEF's C-to-C++ glue then returns 0
/// without calling the method at all, so every `set_preference` failed with an empty error (#49).
fn call_with_error(call: impl FnOnce(&mut CefString) -> i32) -> Result<(), String> {
    let mut raw = sys::cef_string_t {
        str_: std::ptr::null_mut(),
        length: 0,
        dtor: None,
    };
    let mut error = CefString::from(&mut raw as *mut sys::cef_string_t);
    let ok = call(&mut error);
    let message = error.to_string();
    drop(error);
    // SAFETY: `raw` is a valid `cef_string_t` that nothing else references any more; CEF may
    // have filled it with a string it owns, which this frees through its destructor.
    #[allow(unsafe_code)]
    unsafe {
        sys::cef_string_utf16_clear(&mut raw)
    };
    if ok == 1 { Ok(()) } else { Err(message) }
}

/// A CEF value holding `value`.
fn pref_value(value: PrefValue) -> cef::Value {
    let v = cef::value_create().expect("cef_value_create");
    match value {
        PrefValue::Bool(b) => v.set_bool(b.into()),
        PrefValue::Int(i) => v.set_int(i),
        PrefValue::Str(s) => v.set_string(Some(&CefString::from(s))),
    };
    v
}

/// Whether `value` has the type and value of `expected`.
fn value_matches(value: &cef::Value, expected: PrefValue) -> bool {
    match expected {
        PrefValue::Bool(b) => value.get_type() == ValueType::BOOL && (value.bool() == 1) == b,
        PrefValue::Int(i) => value.get_type() == ValueType::INT && value.int() == i,
        PrefValue::Str(s) => {
            value.get_type() == ValueType::STRING
                && CefString::from(&value.string()).to_string() == s
        }
    }
}

/// Sets the hardening preferences on the global request context (profile prefs) and the global
/// preference manager (local state), then reads each one back. Runs on the CEF UI thread once
/// the context exists, before the first browser is created.
fn apply_prefs(profile: Option<cef::RequestContext>) {
    let global = cef::preference_manager_get_global();
    let profile = profile.as_ref().map(cef::PreferenceManager::from);
    let mut applied = 0;
    for pref in browser_hardening::prefs() {
        let manager = match pref.scope {
            PrefScope::Profile => profile.as_ref(),
            PrefScope::Global => global.as_ref(),
        };
        let Some(manager) = manager else {
            eprintln!(
                "webview: cannot set preference {}: no preference manager",
                pref.name
            );
            continue;
        };
        let name = CefString::from(pref.name);
        let mut value = pref_value(pref.value);
        // A pref a switch already set (command-line pref store) is not user modifiable: setting
        // it fails, yet it holds the value. The read-back decides.
        let set = call_with_error(|error| {
            manager.set_preference(Some(&name), Some(&mut value), Some(error))
        });
        match manager.preference(Some(&name)) {
            Some(read) if value_matches(&read, pref.value) => applied += 1,
            read => eprintln!(
                "webview: preference {} not applied ({}): reads back as type {:?}, not {:?}",
                pref.name,
                set.err().unwrap_or_else(|| "set".into()),
                read.map(|v| v.get_type()),
                pref.value
            ),
        }
    }
    eprintln!(
        "webview: {applied}/{} hardening preferences applied and read back",
        browser_hardening::prefs().len()
    );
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

    #[test]
    fn error_out_parameter_is_never_null_and_is_read_back() {
        // CEF's C glue fails a call whose `string_byref` out-parameter is null without running
        // it; `CefString::default()` converts to exactly that null pointer (#49).
        let _ = api_hash(sys::CEF_API_VERSION_LAST, 0);
        let mut default = CefString::default();
        let null: *mut sys::cef_string_t = (&mut default).into();
        assert!(null.is_null(), "the cause of #49");
        let result = call_with_error(|error| {
            let raw: *mut sys::cef_string_t = error.into();
            assert!(!raw.is_null());
            assert!(error.try_set("not user modifiable"));
            0
        });
        assert_eq!(result, Err("not user modifiable".to_string()));
        assert_eq!(call_with_error(|_| 1), Ok(()));
    }

    #[test]
    fn pref_values_read_back_only_as_the_same_type_and_value() {
        let _ = api_hash(sys::CEF_API_VERSION_LAST, 0);
        for expected in [
            PrefValue::Bool(false),
            PrefValue::Int(2),
            PrefValue::Str("default_public_interface_only"),
        ] {
            assert!(
                value_matches(&pref_value(expected), expected),
                "{expected:?}"
            );
        }
        assert!(!value_matches(
            &pref_value(PrefValue::Bool(true)),
            PrefValue::Bool(false)
        ));
        assert!(!value_matches(
            &pref_value(PrefValue::Int(0)),
            PrefValue::Bool(false)
        ));
        assert!(!value_matches(
            &pref_value(PrefValue::Str("a")),
            PrefValue::Str("b")
        ));
    }
}
