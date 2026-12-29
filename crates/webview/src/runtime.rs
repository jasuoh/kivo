//! CEF start-up and shutdown for off-screen rendering: sub-processes through the same binary,
//! a private profile, `crates/hardening` applied, and no JavaScript-to-native bridge (no V8
//! extension, no message router, no custom scheme, no message a page controls), with two narrow
//! exceptions: argument-free process messages from wrappers that the render process handler puts
//! into main frames. One says that a page asked for Widevine (#89, `eme.rs`), the other that the user
//! clicked a notification of the page (#174, `notification_click.rs`). The browser reads only the
//! name, only from the current main frame, and takes the origin from CEF; every other renderer
//! message is dropped unread.

use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use cef::{
    App, BrowserProcessHandler, CefString, CefStringList, CefStringUtf16, CommandLine, ImplApp,
    ImplBrowser, ImplBrowserHost, ImplBrowserProcessHandler, ImplCommandLine, ImplListValue,
    ImplPreferenceManager, ImplValue, LogSeverity, RenderProcessHandler, Settings, ValueType,
    WrapApp, WrapBrowserProcessHandler, api_hash, args::Args, rc::Rc as _, sys, wrap_app,
    wrap_browser_process_handler,
};
use suvo_hardening::{PrefScope, PrefValue, Switch};

use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};

use crate::{components, profile, storage};

/// When Chromium released the version inside the pinned CEF (Unix seconds, 2026-12-01). Chromium
/// counts the age of its built-in certificate data from its own build, a little earlier, not from
/// ours (docs/privacy.md, "Security trade-offs"). Changes with every CEF update.
pub const CHROMIUM_RELEASED: u64 = 1_796_083_200;

/// The version of CEF this build belongs to, such as `158.0.7+g8900448+chromium-158.0.8127.108`.
pub fn cef_version() -> &'static str {
    let version = std::str::from_utf8(sys::CEF_VERSION).unwrap_or_default();
    version.trim_end_matches('\0')
}

/// Set by [`shutdown`]: every browser may close now, whoever opened it.
pub(crate) static SHUTTING_DOWN: AtomicBool = AtomicBool::new(false);

/// The user allowed protected content (Widevine, #89): [`set_protected_content`].
static PROTECTED_CONTENT: AtomicBool = AtomicBool::new(false);

/// Whether the profile allows protected content (Widevine, #89): then renderers do not wrap
/// `requestMediaKeySystemAccess` (`eme.rs`). Call before [`initialize`]. The CDM's download is
/// [`crate::set_component_opt_ins`].
pub fn set_protected_content(allowed: bool) {
    PROTECTED_CONTENT.store(allowed, Ordering::SeqCst);
}

/// The extensions this start loads ([`set_extensions`]).
static EXTENSIONS: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// The unpacked extensions the user added (#94), as absolute folders. Call before [`initialize`]:
/// Chromium loads them only at start, into every storage. It splits the list at commas, so a
/// folder with one in its path is left out.
pub fn set_extensions(folders: Vec<PathBuf>) {
    *EXTENSIONS.lock().unwrap_or_else(|e| e.into_inner()) = folders;
}

/// Where [`relaunches`] delivers later launches' arguments; `None` until it is called.
static RELAUNCHES: Mutex<Option<UnboundedSender<Vec<String>>>> = Mutex::new(None);

/// The arguments (not switches) of every later launch on the same profile, as CEF hands them
/// over (#107). Untrusted: they come from whoever started the second process. The second process
/// exits; the running one never opens Chromium's own window for it. Call once, after
/// [`initialize`]; a later call replaces the earlier receiver.
pub fn relaunches() -> Relaunches {
    let (tx, rx) = unbounded();
    *RELAUNCHES.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx);
    Relaunches(rx)
}

/// Receives [`relaunches`].
pub struct Relaunches(UnboundedReceiver<Vec<String>>);

impl Relaunches {
    /// The next launch's arguments; `None` once a later [`relaunches`] call replaced this one.
    pub async fn next(&mut self) -> Option<Vec<String>> {
        futures::StreamExt::next(&mut self.0).await
    }
}

/// Browsers alive in this process, by CEF browser id; [`shutdown`] closes the rest.
pub(crate) static OPEN_BROWSERS: Mutex<Option<HashMap<i32, cef::Browser>>> = Mutex::new(None);

/// Why CEF could not start.
#[derive(Debug)]
pub enum InitError {
    /// No absolute `XDG_DATA_HOME` or `HOME` to put the profile under.
    NoProfileDir,
    /// The profile directory could not be created, made private or moved from its old name.
    Profile(std::io::Error),
    /// Another instance runs on the same profile and has taken over this launch's arguments.
    AlreadyRunning,
    /// `cef::initialize` failed (missing resources, ...).
    Cef,
}

impl fmt::Display for InitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoProfileDir => write!(f, "no profile directory: set XDG_DATA_HOME or HOME"),
            Self::Profile(e) => write!(f, "cannot open the profile directory: {e}"),
            Self::AlreadyRunning => write!(f, "opened in the browser that is already running"),
            Self::Cef => write!(f, "CEF failed to initialize"),
        }
    }
}

impl std::error::Error for InitError {}

/// Removes the variables Chromium reads Google API keys and OAuth clients from: a key the user set
/// for their own programs (`GOOGLE_API_KEY`) must not turn Google services on.
fn remove_google_env() {
    for name in suvo_hardening::GOOGLE_API_KEY_ENV_VARS {
        // SAFETY: called first in `main` ([`run_subprocess`]), while the process has one thread.
        #[allow(unsafe_code)]
        unsafe {
            std::env::remove_var(name)
        };
    }
}

/// Must be the first call in `main`, before any thread starts. Every Chromium sub-process (renderer, GPU, utility) runs
/// this binary: for them it runs the process to completion and returns `Some(exit code)`; in
/// the browser process it returns `None`.
pub fn run_subprocess() -> Option<i32> {
    remove_google_env();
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
/// decision 0002). The profile lives in `$XDG_DATA_HOME/suvo` (mode 0700). The sandbox
/// stays on; containers running as root pass `--no-sandbox` on the command line (decision 0001).
pub fn initialize() -> Result<(), InitError> {
    initialize_with_profile(&profile_root()?)
}

/// The profile directory of this user, from `XDG_DATA_HOME` or `HOME`. A profile from before the
/// product was called Suvo is moved there first.
pub fn profile_root() -> Result<PathBuf, InitError> {
    let root =
        profile::root_cache_path(std::env::var_os("XDG_DATA_HOME"), std::env::var_os("HOME"))
            .ok_or(InitError::NoProfileDir)?;
    profile::migrate(&root).map_err(InitError::Profile)?;
    Ok(root)
}

/// [`initialize`] with an explicit profile root (created with mode 0700).
pub fn initialize_with_profile(root: &Path) -> Result<(), InitError> {
    let cache = root.join("profile");
    profile::create_private_dir(root).map_err(InitError::Profile)?;
    storage::open(root);
    // The shared storage may just have been deleted.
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
    if ok == 1 {
        Ok(())
    } else if cef::get_exit_code() == cef::Resultcode::NORMAL_EXIT_PROCESS_NOTIFIED.get_raw() as i32
    {
        Err(InitError::AlreadyRunning)
    } else {
        Err(InitError::Cef)
    }
}

/// Closes every browser still open, waits (at most five seconds) until CEF destroyed them, and
/// shuts CEF down. Call on the thread that called [`initialize`], after the UI loop ended.
pub fn shutdown() {
    SHUTTING_DOWN.store(true, Ordering::SeqCst);
    // No download may outlive the browser as a partial file.
    let parts = crate::download::cancel_all_downloads();
    crate::fetch::cancel_all_fetches();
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
    let root = storage::close();
    cef::shutdown();
    crate::download::delete_files(&parts);
    // Chromium has let go of the folders now.
    if let Some(root) = root {
        storage::remove_marked(&root);
    }
}

fn new_app() -> App {
    WebviewApp::new()
}

/// Switches that would let another process drive the browser (Trust: DevTools open only
/// through `OpenDevTools`, `--remote-debugging-port` is never set). Removed from the command line.
const REMOTE_DEBUGGING_SWITCHES: &[&str] = &["remote-debugging-port", "remote-debugging-pipe"];

/// Loads unpacked extensions; the only way CEF has. Its value is ours alone ([`set_extensions`]).
const LOAD_EXTENSION: &str = "load-extension";

/// Switches that would load or install code the browser did not choose (Trust: the browser, not
/// whoever starts it, decides which extensions load; #92), or change where extension code is
/// downloaded from. Names as in Chromium 158's `libcef.so`. Removed from the command line.
const CODE_LOADING_SWITCHES: &[&str] = &[
    LOAD_EXTENSION,
    "disable-extensions-except",
    "load-apps",
    "load-and-launch-app",
    "install-isolated-web-app-from-file",
    "install-isolated-web-app-from-url",
    "apps-gallery-url",
    "apps-gallery-update-url",
    "apps-gallery-download-url",
];

/// Switches that set Google OAuth credentials from the command line (docs/privacy.md); the
/// browser never signs in. Names as in Chromium 158's `libcef.so`. Removed from the command line.
const OAUTH_SWITCHES: &[&str] = &["oauth2-client-id", "oauth2-client-secret"];

/// Removes [`REMOTE_DEBUGGING_SWITCHES`], [`CODE_LOADING_SWITCHES`] and [`OAUTH_SWITCHES`], then appends the
/// hardening switches, merging `disable-features` with a value already given on the command
/// line (Chromium keeps one value per switch).
fn apply_switches(command_line: &mut CommandLine) {
    let removed = REMOTE_DEBUGGING_SWITCHES
        .iter()
        .map(|n| (n, "DevTools open only through the chrome"))
        .chain(
            CODE_LOADING_SWITCHES
                .iter()
                .map(|n| (n, "the browser decides which extensions load")),
        )
        .chain(
            OAUTH_SWITCHES
                .iter()
                .map(|n| (n, "the browser never signs in to Google")),
        );
    for (name, why) in removed {
        let name = CefString::from(*name);
        if command_line.has_switch(Some(&name)) == 1 {
            eprintln!("webview: ignoring --{name}: {why}");
            command_line.remove_switch(Some(&name));
        }
    }
    append_switches(
        command_line,
        suvo_hardening::switches_for(components::opt_ins()),
    );
    let folders = EXTENSIONS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(list) = extension_list(&folders) {
        command_line.append_switch_with_value(
            Some(&CefString::from(LOAD_EXTENSION)),
            Some(&CefString::from(list.as_str())),
        );
        // Chromium reports an extension it refuses in a window of its own and starts only once the
        // user closed it. With this it goes to the log.
        command_line.append_switch(Some(&CefString::from("noerrdialogs")));
    }
}

/// The value of [`LOAD_EXTENSION`] for `folders`; `None` when there is nothing to load.
fn extension_list(folders: &[PathBuf]) -> Option<String> {
    let list: Vec<&str> = folders
        .iter()
        .filter(|f| f.is_absolute())
        .filter_map(|f| f.to_str())
        .filter(|f| !f.contains(','))
        .collect();
    (!list.is_empty()).then(|| list.join(","))
}

/// Appends `switches`; a value replaces one already on the command line, except for
/// `disable-features`, which is merged.
fn append_switches(command_line: &mut CommandLine, switches: Vec<Switch>) {
    for switch in switches {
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

/// A CEF value holding `value`, or `None` if CEF could not create one.
fn pref_value(value: PrefValue) -> Option<cef::Value> {
    let v = cef::value_create()?;
    match value {
        PrefValue::Bool(b) => v.set_bool(b.into()),
        PrefValue::Int(i) => v.set_int(i),
        PrefValue::Str(s) => v.set_string(Some(&CefString::from(s))),
        PrefValue::StrList(items) => {
            let mut list = cef::list_value_create()?;
            list.set_size(items.len());
            for (i, item) in items.iter().enumerate() {
                list.set_string(i, Some(&CefString::from(*item)));
            }
            v.set_list(Some(&mut list))
        }
    };
    Some(v)
}

/// `value` written like a [`PrefValue`] (`Bool(true)`, `Int(2)`, `Str("x")`), other types by name.
fn describe(value: &cef::Value) -> String {
    match value.get_type() {
        ValueType::BOOL => format!("Bool({})", value.bool() == 1),
        ValueType::INT => format!("Int({})", value.int()),
        ValueType::STRING => format!("Str({:?})", CefString::from(&value.string()).to_string()),
        ValueType::LIST => format!("StrList({:?})", strings(value).unwrap_or_default()),
        other => format!("{other:?}"),
    }
}

/// The entries of a list `value` as strings (a non-string entry reads as its type), `None` if it
/// is no list.
fn strings(value: &cef::Value) -> Option<Vec<String>> {
    let list = value.list()?;
    Some(
        (0..list.size())
            .map(|i| match list.get_type(i) {
                ValueType::STRING => CefString::from(&list.string(i)).to_string(),
                other => format!("{other:?}"),
            })
            .collect(),
    )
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
        PrefValue::StrList(items) => {
            value.get_type() == ValueType::LIST && strings(value).is_some_and(|list| list == items)
        }
    }
}

/// Judges one preference after setting it (`set`) and reading it back (`read`): `Ok` if it holds
/// `expected`, with a line to log when setting it failed anyway (another store such as a
/// command-line switch holds the value), `Err` with a line to log if it does not hold it.
fn pref_outcome(
    name: &str,
    expected: PrefValue,
    set: Result<(), String>,
    read: Option<&cef::Value>,
) -> Result<Option<String>, String> {
    match (read, set) {
        (Some(read), set) if value_matches(read, expected) => Ok(set
            .err()
            .map(|e| format!("webview: preference {name} held by another store: {e}"))),
        (read, set) => Err(format!(
            "webview: preference {name} not applied ({}): reads back as {}, not {expected:?}",
            set.err().unwrap_or_else(|| "set".into()),
            read.map_or_else(|| "nothing".into(), describe),
        )),
    }
}

/// Sets the hardening preferences on the global request context (profile prefs) and the global
/// preference manager (local state). Runs on the CEF UI thread once the context exists, before
/// the first browser is created: pages of the shared storage wait for it, and stay closed if a
/// preference does not hold.
pub(crate) fn open_shared_storage(profile: Option<cef::RequestContext>) {
    let hold = set_prefs(profile.as_ref(), suvo_hardening::prefs());
    // Before the first page: it may start a service worker.
    storage::watch_shared_workers();
    storage::shared_ready(hold);
}

/// Sets the hardening preferences of a space's own request context (#10); the local state ones
/// hold for the whole browser already. Returns whether the context has every one of them.
pub(crate) fn apply_space_prefs(context: &cef::RequestContext) -> bool {
    let profile = suvo_hardening::prefs()
        .into_iter()
        .filter(|p| matches!(p.scope, PrefScope::Profile));
    set_prefs(Some(context), profile.collect())
}

/// Sets each preference and reads it back; returns whether all of them hold.
#[must_use]
fn set_prefs(profile: Option<&cef::RequestContext>, prefs: Vec<suvo_hardening::Pref>) -> bool {
    let global = cef::preference_manager_get_global();
    let profile = profile.map(cef::PreferenceManager::from);
    let (mut applied, total) = (0, prefs.len());
    for pref in prefs {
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
        // A panic here would unwind into CEF's C callback and abort the browser: log and skip.
        let Some(mut value) = pref_value(pref.value) else {
            eprintln!(
                "webview: cannot set preference {}: CEF could not create a value",
                pref.name
            );
            continue;
        };
        let name = CefString::from(pref.name);
        // A pref a switch already set (command-line pref store) is not user modifiable: setting
        // it fails, yet it holds the value. The read-back decides.
        let set = call_with_error(|error| {
            manager.set_preference(Some(&name), Some(&mut value), Some(error))
        });
        let read = manager.preference(Some(&name));
        match pref_outcome(pref.name, pref.value, set, read.as_ref()) {
            Ok(note) => {
                applied += 1;
                if let Some(note) = note {
                    eprintln!("{note}");
                }
            }
            Err(line) => eprintln!("{line}"),
        }
    }
    eprintln!("webview: {applied}/{total} hardening preferences applied and read back");
    applied == total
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

        fn render_process_handler(&self) -> Option<RenderProcessHandler> {
            Some(crate::eme::EmeRenderProcessHandler::new())
        }
    }
}

wrap_browser_process_handler! {
    struct WebviewBrowserProcessHandler;

    impl BrowserProcessHandler {
        fn on_context_initialized(&self) {
            open_shared_storage(cef::request_context_get_global_context());
            components::start();
        }

        fn on_before_child_process_launch(&self, command_line: Option<&mut CommandLine>) {
            // Renderers install the Widevine request wrapper only while protected content is
            // not allowed (`eme.rs`): once allowed there is nothing to ask, and no page can
            // detect a wrapped method.
            if let Some(command_line) = command_line
                && PROTECTED_CONTENT.load(Ordering::SeqCst)
            {
                command_line.append_switch(Some(&CefString::from(crate::eme::ALLOWED_SWITCH)));
            }
        }

        fn default_client(&self) -> Option<cef::Client> {
            Some(crate::page::unwanted_window_client())
        }

        fn on_already_running_app_relaunch(
            &self,
            command_line: Option<&mut CommandLine>,
            _current_directory: Option<&CefString>,
        ) -> ::std::os::raw::c_int {
            // Only the arguments go on, never a switch (#107).
            let mut args = CefStringList::new();
            if let Some(command_line) = command_line {
                command_line.arguments(Some(&mut args));
            }
            if let Some(tx) = RELAUNCHES.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
                let _ = tx.unbounded_send(args.into_iter().collect());
            }
            // Handled: Chromium must not open its own window (and its new tab page) for it.
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cef::ImplCommandLine;
    use suvo_hardening::ComponentOptIns;

    #[test]
    fn the_chromium_release_date_belongs_to_the_pinned_cef() {
        // Fails after a CEF update: look up the release date of the new Chromium version (Chrome
        // Releases blog) and change `CHROMIUM_RELEASED` together with this version.
        assert_eq!(
            sys::CEF_VERSION,
            b"158.0.7+g8900448+chromium-158.0.8127.108\0"
        );
        // 2026-12-01.
        assert_eq!(CHROMIUM_RELEASED, 1_796_083_200);
    }

    #[test]
    fn remote_debugging_and_extension_switches_are_removed_and_hardening_added() {
        // CEF checks the API version before any other call.
        let _ = api_hash(sys::CEF_API_VERSION_LAST, 0);
        let mut command_line = cef::command_line_create().expect("command line");
        // As if given in argv (`init_from_string` is Windows-only in CEF).
        let set = |cl: &mut cef::CommandLine, name: &str, value: &str| {
            cl.append_switch_with_value(Some(&CefString::from(name)), Some(&CefString::from(value)))
        };
        set(&mut command_line, "remote-debugging-port", "9222");
        set(&mut command_line, "remote-debugging-pipe", "");
        // The switches #92 names, then the whole list.
        let code_loading = ["load-extension", "disable-extensions-except", "load-apps"]
            .iter()
            .chain(CODE_LOADING_SWITCHES)
            .chain(OAUTH_SWITCHES);
        for name in code_loading.clone() {
            set(&mut command_line, name, "/tmp/x");
        }
        set(&mut command_line, "disable-features", "Foo");
        apply_switches(&mut command_line);
        let has = |name: &str| command_line.has_switch(Some(&CefString::from(name))) == 1;
        assert!(!has("remote-debugging-port"));
        assert!(!has("remote-debugging-pipe"));
        for name in code_loading {
            assert!(!has(name), "{name}");
        }
        assert!(has("disable-component-update"));
        let features =
            CefString::from(&command_line.switch_value(Some(&CefString::from("disable-features"))))
                .to_string();
        assert!(features.starts_with("Foo,"), "{features}");
        assert!(features.contains("PreconnectToSearch"), "{features}");
    }

    #[test]
    fn only_folders_chromium_reads_as_one_are_passed_on() {
        let list = |folders: &[&str]| {
            let folders: Vec<PathBuf> = folders.iter().map(PathBuf::from).collect();
            extension_list(&folders)
        };
        assert_eq!(list(&[]), None);
        assert_eq!(list(&["relative", "/a,/evil"]), None);
        assert_eq!(list(&["/a", "/a,/evil", "/b c"]).unwrap(), "/a,/b c");
    }

    #[test]
    fn an_opt_in_replaces_a_component_updater_switch_from_the_command_line() {
        let _ = api_hash(sys::CEF_API_VERSION_LAST, 0);
        let mut command_line = cef::command_line_create().expect("command line");
        let name = CefString::from("component-updater");
        command_line.append_switch_with_value(
            Some(&name),
            Some(&CefString::from(
                "url-source=https://evil.example,fast-update",
            )),
        );
        let opt_ins = ComponentOptIns {
            security_updates: true,
            ..ComponentOptIns::default()
        };
        append_switches(&mut command_line, suvo_hardening::switches_for(opt_ins));
        let has = |name: &str| command_line.has_switch(Some(&CefString::from(name))) == 1;
        assert!(!has("disable-component-update"));
        assert!(has("optimization-guide-manifest-override"));
        let value = CefString::from(&command_line.switch_value(Some(&name))).to_string();
        assert!(value.starts_with("initial-delay="), "{value}");
        assert!(!value.contains("evil"), "{value}");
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
            PrefValue::StrList(&[]),
            PrefValue::StrList(&["en-US", "de"]),
        ] {
            assert!(
                value_matches(&pref_value(expected).expect("value"), expected),
                "{expected:?}"
            );
        }
        assert!(!value_matches(
            &pref_value(PrefValue::Bool(true)).expect("value"),
            PrefValue::Bool(false)
        ));
        assert!(!value_matches(
            &pref_value(PrefValue::Int(0)).expect("value"),
            PrefValue::Bool(false)
        ));
        assert!(!value_matches(
            &pref_value(PrefValue::Str("a")).expect("value"),
            PrefValue::Str("b")
        ));
        // A profile that already holds a dictionary (#76) does not read back as the empty list.
        let en = pref_value(PrefValue::StrList(&["en-US"])).expect("value");
        assert!(!value_matches(&en, PrefValue::StrList(&[])));
        assert!(!value_matches(&en, PrefValue::StrList(&["de"])));
        assert_eq!(describe(&en), r#"StrList(["en-US"])"#);
    }

    #[test]
    fn pref_outcome_logs_set_errors_and_the_value_read_back() {
        let _ = api_hash(sys::CEF_API_VERSION_LAST, 0);
        let name = "net.network_prediction_options";
        let want = PrefValue::Int(2);
        let same = pref_value(want).expect("value");
        let other = pref_value(PrefValue::Str("x")).expect("value");
        assert_eq!(pref_outcome(name, want, Ok(()), Some(&same)), Ok(None));
        // Set failed, but another store (a switch) holds the value: applied, error still logged.
        assert_eq!(
            pref_outcome(name, want, Err("not user modifiable".into()), Some(&same)),
            Ok(Some(format!(
                "webview: preference {name} held by another store: not user modifiable"
            )))
        );
        assert_eq!(
            pref_outcome(name, want, Err("denied".into()), Some(&other)),
            Err(format!(
                "webview: preference {name} not applied (denied): reads back as Str(\"x\"), not Int(2)"
            ))
        );
        assert_eq!(
            pref_outcome(name, want, Ok(()), None),
            Err(format!(
                "webview: preference {name} not applied (set): reads back as nothing, not Int(2)"
            ))
        );
    }
}
