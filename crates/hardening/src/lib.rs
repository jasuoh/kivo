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

/// The switch that keeps the component updater off; dropped when protected content is allowed.
const COMPONENT_UPDATE_SWITCH: &str = "disable-component-update";

/// [`switches`] for a profile where the user allowed protected content (Widevine, #89): the
/// component updater runs so it can download the Widevine CDM. It then updates every other
/// component too (docs/privacy.md, "Protected content"): the ComponentUpdatesEnabled policy pref
/// would stop Widevine but not the CRLSet or the Subresource Filter rules (measured, #89).
/// Off: exactly [`switches`].
pub fn switches_for(protected_content: bool) -> Vec<Switch> {
    let mut list = switches();
    if protected_content {
        list.retain(|s| s.name != COMPONENT_UPDATE_SWITCH);
    }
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
        Switch {
            name: "webrtc-ip-handling-policy",
            value: Some("default_public_interface_only".into()),
            reason: "WebRTC uses only the default route's public interface: local IP addresses \
                     stay hidden and calls keep working. Stricter `disable_non_proxied_udp` \
                     breaks calls without a proxy.",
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
