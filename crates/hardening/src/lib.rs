//! Chromium command-line switches and preferences that make CEF send no request the user did not
//! cause. Pure data: `app` applies it. Every entry carries the reason it exists;
//! `docs/privacy.md` lists them all, with the security trade-offs and limits.
//!
//! `app` must merge the `disable-features` value with any value already on the command line:
//! Chromium's `CommandLine` keeps one value per switch, so appending it a second time replaces
//! the first list instead of extending it.

/// A command-line switch, `name` without the leading `--`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Switch {
    pub name: &'static str,
    pub value: Option<String>,
    pub reason: &'static str,
}

/// A Chromium feature to pass in `--disable-features`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Feature {
    pub name: &'static str,
    pub reason: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrefValue {
    Bool(bool),
    Int(i32),
    Str(&'static str),
    StrList(&'static [&'static str]),
}

/// Where a preference lives: the profile's prefs or the browser-wide local state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrefScope {
    Profile,
    Global,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pref {
    pub name: &'static str,
    pub value: PrefValue,
    pub scope: PrefScope,
    pub reason: &'static str,
}

/// Environment variables Chromium reads Google API keys and OAuth client ids from
/// (`google_apis/api_key_cache.cc`). The CEF build ships none (its keys are `dummytoken`), so
/// these are the only way keys could reach it: `app` removes them before CEF starts.
/// Chromium 158 has no switch that turns API keys off.
pub const GOOGLE_API_KEY_ENV_VARS: &[&str] = &[
    "GOOGLE_API_KEY",
    "GOOGLE_API_KEY_ANDROID_NON_STABLE",
    "GOOGLE_API_KEY_REMOTING",
    "GOOGLE_API_KEY_SODA",
    "GOOGLE_API_KEY_PARTIAL_TRANSLATE",
    "GOOGLE_API_KEY_HATS",
    "GOOGLE_API_KEY_SHARING",
    "GOOGLE_API_KEY_READ_ALOUD",
    "GOOGLE_API_KEY_FRESNEL",
    "GOOGLE_API_KEY_BOCA",
    "GOOGLE_API_KEY_CROS_SYSTEM_GEO",
    "GOOGLE_API_KEY_CROS_CHROME_GEO",
    "GOOGLE_METRICS_SIGNING_KEY",
    "GOOGLE_CDM_SERVER_CERTIFICATE",
    "GOOGLE_DEFAULT_CLIENT_ID",
    "GOOGLE_DEFAULT_CLIENT_SECRET",
    "GOOGLE_CLIENT_ID_MAIN",
    "GOOGLE_CLIENT_SECRET_MAIN",
    "GOOGLE_CLIENT_ID_REMOTING",
    "GOOGLE_CLIENT_SECRET_REMOTING",
    "GOOGLE_CLIENT_ID_REMOTING_HOST",
    "GOOGLE_CLIENT_SECRET_REMOTING_HOST",
];

/// Features turned off with `--disable-features`. All are enabled by default in Chromium 158.
pub fn disabled_features() -> Vec<Feature> {
    let f = |name, reason| Feature { name, reason };
    vec![
        f(
            "PreconnectToSearch",
            "Preconnects to the default search engine (www.google.com) at startup and when idle.",
        ),
        f(
            "Prewarm",
            "Loads the default search engine's warm-up page (www.google.com/search/warmup.html) \
             in the background.",
        ),
        f(
            "MediaRouter",
            "Cast / DIAL device discovery on the local network and Cast cloud services.",
        ),
        f(
            "AutofillServerCommunication",
            "Uploads form signatures to and queries field types from the Autofill server.",
        ),
        f(
            "OptimizationHints",
            "Fetches page-load optimization hints from Google's optimization guide service.",
        ),
        f(
            "OptimizationTargetPrediction",
            "Downloads optimization guide prediction models from Google.",
        ),
        f(
            "OptimizationGuideModelExecution",
            "Server- and on-device AI model execution (no AI, ever).",
        ),
        f(
            "NetworkTimeServiceQuerying",
            "Queries Google's time service (clients2.google.com/time/1/current) at startup; \
             seen in a fresh-profile network log (#49).",
        ),
        f(
            "AimServerRequestOnStartupEnabled",
            "Asks www.google.com/async/folae at startup whether the profile may use AI Mode in \
             the omnibox; seen in a fresh-profile network log (#49). No AI, ever.",
        ),
        f(
            "EnableOopPrintDrivers",
            "Printing through a service of its own, which fails without a system printer and never \
             calls our print handler (#189).",
        ),
        f(
            "ApiGlicPrivate",
            "Loads the `glic_extension` component extension (Gemini in Chrome, \
             admccjkmockfdflocgggjfgdacdodkdf) into every profile; without the feature the \
             component loader does not add it (#95). No AI, ever.",
        ),
        f(
            "TranslateRankerEnforcement",
            "Downloads the translate ranker model from www.gstatic.com in a space's own request \
             context, although `translate.enabled` is off; seen in a network log (#10).",
        ),
        f(
            "TranslateRankerQuery",
            "As `TranslateRankerEnforcement`: either of the two downloads the model (#10).",
        ),
    ]
}

/// The switch that keeps the component updater off; dropped when the user opted in to one of
/// its components.
const COMPONENT_UPDATE_SWITCH: &str = "disable-component-update";

/// A component of Chromium's component updater, by its id in the update check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Component {
    pub id: &'static str,
    pub name: &'static str,
}

const WIDEVINE: Component = Component {
    id: "oimompecagnajdejgnnjijobebaeigek",
    name: "Widevine CDM",
};
/// Revoked certificates.
const CRLSET: Component = Component {
    id: "hfnkpimlhhgieaddgfemjhofmfblmnib",
    name: "CRLSet",
};
/// The Certificate Transparency log list, key pins and the Chrome Root Store.
const PKI_METADATA: Component = Component {
    id: "efniojlnjndmcbiieegkicadnoecjjef",
    name: "PKI metadata",
};

/// What the user allowed Chromium's component updater to fetch; nothing by default.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ComponentOptIns {
    /// Protected content (Widevine DRM, #89).
    pub protected_content: bool,
    /// Security updates (#29).
    pub security_updates: bool,
}

impl ComponentOptIns {
    /// The only components `webview` asks the updater for (#103).
    pub fn components(self) -> Vec<Component> {
        let mut list = Vec::new();
        if self.protected_content {
            list.push(WIDEVINE);
        }
        if self.protected_content || self.security_updates {
            list.push(CRLSET);
        }
        if self.security_updates {
            list.push(PKI_METADATA);
        }
        list
    }
}

/// [`switches`] for a profile with these opt-ins. None: exactly [`switches`]. Otherwise the
/// component updater runs, but asks for nothing by itself: `webview` requests each of
/// [`ComponentOptIns::components`] by id (decision 0011).
pub fn switches_for(opt_ins: ComponentOptIns) -> Vec<Switch> {
    let mut list = switches();
    if opt_ins.components().is_empty() {
        return list;
    }
    list.retain(|s| s.name != COMPONENT_UPDATE_SWITCH);
    list.push(Switch {
        name: "component-updater",
        // Ten years, in seconds.
        value: Some("initial-delay=315360000,disable-pings".into()),
        reason: "The updater's own check, which names every registered component, never comes \
                 due; no install reports to Google (#103).",
    });
    list.push(Switch {
        name: "optimization-guide-manifest-override",
        value: None,
        reason: "Chromium requests its on-device AI model list at every start, whatever the \
                 features say, unless a local file replaces it; without a value there is no \
                 file and no model (#103). No AI, ever.",
    });
    list
}

/// Command-line switches for CEF (`CefCommandLine::AppendSwitch[WithValue]`), names without `--`.
pub fn switches() -> Vec<Switch> {
    let s = |name, reason| Switch {
        name,
        value: None,
        reason,
    };
    let disabled: Vec<_> = disabled_features().iter().map(|f| f.name).collect();
    vec![
        s(
            "disable-background-networking",
            "Stops background subsystems: variations seed fetch, translate service, Safe \
             Browsing list updates, intranet redirect detector, upgrade detector.",
        ),
        s(
            COMPONENT_UPDATE_SWITCH,
            "No component updater: no update checks (update.googleapis.com) and no CRX downloads \
             (dl.google.com, redirector.gvt1.com, edgedl.me.gvt1.com). Trade-off: CRLSet, CT log \
             list, pins and root store freeze at build time, so CEF must be updated at least \
             every 4 weeks (#17); see docs/privacy.md.",
        ),
        s(
            "disable-breakpad",
            "No crash reporter: crash dumps are never uploaded.",
        ),
        s(
            "disable-domain-reliability",
            "No Domain Reliability uploads of network errors to Google.",
        ),
        s(
            "disable-sync",
            "No syncing of browser data to a Google Account.",
        ),
        s(
            "no-default-browser-check",
            "No default-browser check or infobar at startup.",
        ),
        s(
            "no-first-run",
            "Skips first-run tasks (welcome page, search engine choice, imports).",
        ),
        s("no-pings", "No hyperlink auditing (`<a ping>`) requests."),
        s(
            "disable-chrome-login-prompt",
            "CEF's switch: HTTP sign-ins go to our own prompt, never to Chromium's, which also \
             offers saved passwords (#142).",
        ),
        Switch {
            name: "webrtc-ip-handling-policy",
            value: Some("default_public_interface_only".into()),
            reason: "WebRTC uses only the default route's public interface: local IP addresses \
                     stay hidden and calls keep working. Stricter `disable_non_proxied_udp` \
                     breaks calls without a proxy.",
        },
        Switch {
            name: "disable-blink-features",
            value: Some("FileSystemAccessLocal,PushMessaging".into()),
            reason: "No `showOpenFilePicker`, `showSaveFilePicker` or `showDirectoryPicker`: they \
                     hand a page lasting access to files and folders, also to write. Sites use \
                     the plain file field instead, which gives them a copy of the chosen files. \
                     No `PushManager`: push messages come through Google's servers.",
        },
        Switch {
            name: "disable-features",
            value: Some(disabled.join(",")),
            reason: "Turns off the features listed by `disabled_features()`. `app` merges this \
                     with any existing value.",
        },
    ]
}

/// Preferences to set before the first page loads (CEF `SetPreference`). `webview` reads each
/// one back after setting it; a pref counts as applied only when the read-back value matches.
pub fn prefs() -> Vec<Pref> {
    use PrefScope::{Global, Profile};
    use PrefValue::{Bool, Int, Str, StrList};
    let p = |name, value, scope, reason| Pref {
        name,
        value,
        scope,
        reason,
    };
    vec![
        p(
            "net.network_prediction_options",
            Int(2),
            Profile,
            "2 = never: no DNS prefetch, preconnect or preloading of pages the user did not open.",
        ),
        p(
            "safebrowsing.enabled",
            Bool(false),
            Profile,
            "No Safe Browsing list downloads or URL lookups to Google. Trade-off: no phishing or \
             malware protection, shield is no replacement; M1 default, open founder decision \
             in #29.",
        ),
        p(
            "safebrowsing.scout_reporting_enabled",
            Bool(false),
            Profile,
            "No Safe Browsing extended reporting uploads.",
        ),
        p(
            "search.suggest_enabled",
            Bool(false),
            Profile,
            "No search suggestions: typed text is not sent to the search engine before Enter; \
             also gates the search engine preconnect.",
        ),
        p(
            "webrtc.ip_handling_policy",
            Str("default_public_interface_only"),
            Profile,
            "Same as the switch. The switch sets it through the command-line pref store, which \
             makes it not user modifiable: `SetPreference` fails, the read-back confirms it.",
        ),
        p(
            "profile.cookie_controls_mode",
            Int(1),
            Profile,
            "1 = block third-party cookies.",
        ),
        p(
            "translate.enabled",
            Bool(false),
            Profile,
            "No translate offers, no translate script or language model downloads.",
        ),
        p(
            "browser.enable_spellchecking",
            Bool(false),
            Profile,
            "Spellchecking off. Does not stop dictionary downloads on its own: see \
             spellcheck.dictionaries.",
        ),
        p(
            "spellcheck.dictionaries",
            StrList(&[]),
            Profile,
            "No Hunspell dictionary downloads (redirector.gvt1.com/edgedl/chrome/dict/): the \
             spellcheck service, created when a page first asks for a dictionary (typing in a \
             text field), downloads every dictionary in this list that is missing, even with \
             spellchecking off (#76).",
        ),
        p(
            "spellcheck.dictionary",
            Str(""),
            Profile,
            "Legacy single dictionary (default \"en-US\"): the spellcheck service copies it \
             into spellcheck.dictionaries when that list is empty, then downloads it (#76).",
        ),
        p(
            "spellcheck.use_spelling_service",
            Bool(false),
            Profile,
            "Typed text is never sent to Google's spelling service.",
        ),
        p(
            "alternate_error_pages.enabled",
            Bool(false),
            Profile,
            "Error pages do not ask Google for suggestions.",
        ),
        p(
            "credentials_enable_service",
            Bool(false),
            Profile,
            "No password manager in M1: no saving, no leak checks or other password requests.",
        ),
        p(
            "profile.password_manager_leak_detection",
            Bool(false),
            Profile,
            "Submitted credentials are never checked against Google's leak database.",
        ),
        p(
            "user_experience_metrics.reporting_enabled",
            Bool(false),
            Global,
            "Metrics and crash reporting consent off.",
        ),
    ]
}
