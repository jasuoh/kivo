use std::collections::HashSet;

use suvo_hardening::{
    ComponentOptIns, GOOGLE_API_KEY_ENV_VARS, Pref, PrefScope, PrefValue, disabled_features, prefs,
    switches, switches_for,
};

const PRIVACY_DOC: &str = include_str!("../../../docs/privacy.md");

fn switch_value(name: &str) -> Option<String> {
    switches()
        .into_iter()
        .find(|s| s.name == name)
        .unwrap_or_else(|| panic!("switch --{name} missing"))
        .value
}

fn pref(name: &str) -> Pref {
    prefs()
        .into_iter()
        .find(|p| p.name == name)
        .unwrap_or_else(|| panic!("pref {name} missing"))
}

#[test]
fn required_switches_are_present() {
    for name in [
        "disable-background-networking",
        "disable-component-update",
        "disable-breakpad",
        "disable-domain-reliability",
        "disable-sync",
        "no-default-browser-check",
        "no-first-run",
        "no-pings",
        "disable-features",
        "disable-chrome-login-prompt",
    ] {
        switch_value(name);
    }
}

#[test]
fn pages_get_no_lasting_access_to_files() {
    let off = switch_value("disable-blink-features").unwrap();
    assert!(off.split(',').any(|f| f == "FileSystemAccessLocal"));
}

#[test]
fn pages_cannot_subscribe_to_push_messages() {
    // They come through Google's servers (FCM), which Chromium registers with first.
    let off = switch_value("disable-blink-features").unwrap();
    assert!(off.split(',').any(|f| f == "PushMessaging"));
}

#[test]
fn webrtc_hides_local_ip_addresses() {
    assert_eq!(
        switch_value("webrtc-ip-handling-policy").as_deref(),
        Some("default_public_interface_only")
    );
    assert_eq!(
        pref("webrtc.ip_handling_policy").value,
        PrefValue::Str("default_public_interface_only")
    );
}

#[test]
fn metrics_are_not_recorded_locally() {
    assert!(
        switches()
            .iter()
            .all(|s| s.name != "metrics-recording-only"),
        "--metrics-recording-only forces local UMA recording"
    );
}

#[test]
fn security_trade_offs_are_named_in_reasons() {
    let component_update = switches()
        .into_iter()
        .find(|s| s.name == "disable-component-update")
        .unwrap();
    assert!(component_update.reason.contains("#17"));
    assert!(pref("safebrowsing.enabled").reason.contains("#29"));
}

const NOTHING: ComponentOptIns = ComponentOptIns {
    protected_content: false,
    security_updates: false,
};
const PROTECTED: ComponentOptIns = ComponentOptIns {
    protected_content: true,
    ..NOTHING
};
const SECURITY: ComponentOptIns = ComponentOptIns {
    security_updates: true,
    ..NOTHING
};

fn component_ids(opt_ins: ComponentOptIns) -> Vec<&'static str> {
    opt_ins.components().iter().map(|c| c.id).collect()
}

#[test]
fn without_an_opt_in_the_component_updater_stays_off() {
    assert_eq!(ComponentOptIns::default(), NOTHING);
    assert_eq!(switches_for(NOTHING), switches());
    assert!(component_ids(NOTHING).is_empty());
}

#[test]
fn an_opt_in_turns_on_the_component_updater_without_its_automatic_checks() {
    for opt_ins in [PROTECTED, SECURITY] {
        let list = switches_for(opt_ins);
        assert!(list.iter().all(|s| s.name != "disable-component-update"));
        // The rest of the hardening is unchanged.
        for switch in switches() {
            assert!(switch.name == "disable-component-update" || list.contains(&switch));
        }
        let value = |name: &str| {
            let switch = list.iter().find(|s| s.name == name);
            switch
                .unwrap_or_else(|| panic!("--{name} missing"))
                .value
                .clone()
        };
        // Chromium's own check names every component (#103): it must never come due.
        let updater = value("component-updater").unwrap();
        let delay = updater
            .split(',')
            .find_map(|v| v.strip_prefix("initial-delay="))
            .unwrap();
        assert!(delay.parse::<u64>().unwrap() >= 365 * 86_400, "{delay}");
        assert!(updater.split(',').any(|v| v == "disable-pings"));
        // Otherwise the on-device AI manifest is requested at every start.
        value("optimization-guide-manifest-override");
    }
}

#[test]
fn each_opt_in_names_only_its_own_components() {
    const WIDEVINE: &str = "oimompecagnajdejgnnjijobebaeigek";
    const CRLSET: &str = "hfnkpimlhhgieaddgfemjhofmfblmnib";
    const PKI_METADATA: &str = "efniojlnjndmcbiieegkicadnoecjjef";
    assert_eq!(component_ids(PROTECTED), [WIDEVINE, CRLSET]);
    assert_eq!(component_ids(SECURITY), [CRLSET, PKI_METADATA]);
    let both = ComponentOptIns {
        protected_content: true,
        security_updates: true,
    };
    // The CRLSet once, not twice.
    assert_eq!(component_ids(both), [WIDEVINE, CRLSET, PKI_METADATA]);
}

#[test]
fn privacy_doc_names_every_component_and_opt_in_switch() {
    let both = ComponentOptIns {
        protected_content: true,
        security_updates: true,
    };
    for component in both.components() {
        assert!(PRIVACY_DOC.contains(component.id), "{}", component.name);
    }
    for switch in switches_for(both) {
        assert!(
            PRIVACY_DOC.contains(&format!("`--{}", switch.name)),
            "{}",
            switch.name
        );
    }
}

#[test]
fn required_features_are_disabled() {
    let names: Vec<_> = disabled_features().iter().map(|f| f.name).collect();
    for name in [
        "AutofillServerCommunication",
        "MediaRouter",
        "PreconnectToSearch",
        "Prewarm",
        "OptimizationHints",
        "NetworkTimeServiceQuerying",
        "AimServerRequestOnStartupEnabled",
        "ApiGlicPrivate",
        "EnableOopPrintDrivers",
        "TranslateRankerEnforcement",
        "TranslateRankerQuery",
    ] {
        assert!(names.contains(&name), "feature {name} not disabled");
    }
}

#[test]
fn disable_features_switch_lists_every_disabled_feature() {
    let expected: Vec<_> = disabled_features().iter().map(|f| f.name).collect();
    assert_eq!(
        switch_value("disable-features").as_deref(),
        Some(expected.join(",").as_str())
    );
}

#[test]
fn required_prefs_have_private_values() {
    use PrefValue::{Bool, Int};
    // 2 = NetworkPredictionOptions::kDisabled (chrome/browser/preloading/preloading_prefs.h).
    assert_eq!(pref("net.network_prediction_options").value, Int(2));
    assert_eq!(pref("safebrowsing.enabled").value, Bool(false));
    assert_eq!(
        pref("safebrowsing.scout_reporting_enabled").value,
        Bool(false)
    );
    assert_eq!(pref("search.suggest_enabled").value, Bool(false));
    // 1 = CookieControlsMode::kBlockThirdParty (content_settings/core/browser/cookie_settings.h).
    assert_eq!(pref("profile.cookie_controls_mode").value, Int(1));
    assert_eq!(pref("translate.enabled").value, Bool(false));
    assert_eq!(pref("browser.enable_spellchecking").value, Bool(false));
    assert_eq!(pref("spellcheck.use_spelling_service").value, Bool(false));
    assert_eq!(pref("alternate_error_pages.enabled").value, Bool(false));
    assert_eq!(pref("credentials_enable_service").value, Bool(false));
    assert_eq!(
        pref("profile.password_manager_leak_detection").value,
        Bool(false)
    );
    let metrics = pref("user_experience_metrics.reporting_enabled");
    assert_eq!(metrics.value, Bool(false));
    assert_eq!(metrics.scope, PrefScope::Global);
    assert_eq!(pref("search.suggest_enabled").scope, PrefScope::Profile);
}

#[test]
fn no_spellcheck_dictionary_is_ever_downloaded() {
    use PrefValue::{Str, StrList};
    // The spellcheck service loads (and downloads from redirector.gvt1.com) every dictionary in
    // `spellcheck.dictionaries` whether or not spellchecking is enabled, and fills that list from
    // the legacy `spellcheck.dictionary` (default "en-US") on first use (#76).
    assert_eq!(pref("spellcheck.dictionaries").value, StrList(&[]));
    assert_eq!(pref("spellcheck.dictionary").value, Str(""));
}

#[test]
fn google_api_key_env_vars_are_listed() {
    for name in [
        "GOOGLE_API_KEY",
        "GOOGLE_DEFAULT_CLIENT_ID",
        "GOOGLE_DEFAULT_CLIENT_SECRET",
    ] {
        assert!(GOOGLE_API_KEY_ENV_VARS.contains(&name), "{name} missing");
    }
}

#[test]
fn no_duplicates() {
    let mut seen = HashSet::new();
    let names = switches()
        .into_iter()
        .map(|s| s.name)
        .chain(prefs().into_iter().map(|p| p.name))
        .chain(disabled_features().into_iter().map(|f| f.name))
        .chain(GOOGLE_API_KEY_ENV_VARS.iter().copied());
    for name in names {
        assert!(seen.insert(name), "{name} listed twice");
    }
}

#[test]
fn every_entry_has_a_reason() {
    let reasons = switches()
        .into_iter()
        .map(|s| (s.name, s.reason))
        .chain(prefs().into_iter().map(|p| (p.name, p.reason)))
        .chain(disabled_features().into_iter().map(|f| (f.name, f.reason)));
    for (name, reason) in reasons {
        assert!(!reason.trim().is_empty(), "{name} has no reason");
    }
}

#[test]
fn switch_names_have_no_leading_dashes() {
    for s in switches() {
        assert!(!s.name.starts_with('-'), "{} starts with a dash", s.name);
    }
}

#[test]
fn privacy_doc_mentions_every_entry() {
    let names = switches()
        .into_iter()
        .map(|s| s.name)
        .chain(prefs().into_iter().map(|p| p.name))
        .chain(disabled_features().into_iter().map(|f| f.name))
        .chain(GOOGLE_API_KEY_ENV_VARS.iter().copied());
    for name in names {
        assert!(
            PRIVACY_DOC.contains(&format!("`{name}`"))
                || PRIVACY_DOC.contains(&format!("`--{name}")),
            "docs/privacy.md does not mention `{name}`"
        );
    }
}

#[test]
fn privacy_doc_shows_every_pref_value() {
    for p in prefs() {
        let row = PRIVACY_DOC
            .lines()
            .find(|l| l.starts_with(&format!("| `{}` |", p.name)))
            .unwrap_or_else(|| panic!("docs/privacy.md has no row for `{}`", p.name));
        let value = match p.value {
            PrefValue::Bool(b) => format!("`{b}`"),
            PrefValue::Int(i) => format!("`{i}`"),
            PrefValue::Str(s) => format!("`\"{s}\"`"),
            PrefValue::StrList(list) => format!("`{list:?}`"),
        };
        assert!(
            row.contains(&value),
            "row of `{}` does not show {value}",
            p.name
        );
    }
}
