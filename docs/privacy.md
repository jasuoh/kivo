# Privacy hardening

Goal: the browser sends no request the user did not cause. `crates/hardening` is the source of
truth; `app` applies it. A test (`crates/hardening/tests/hardening.rs`) fails when an entry is
missing from this page.

Every switch, feature and pref below was checked against the Chromium source at tag
`158.0.8127.108` (the Chromium of CEF 158.0.7), commit `5ff9b21a37fbc784561076fb23670ae4694bb605`.
Column "Defined in" names the file. Nothing here is unverified, but see "Limits" below:
a name existing in the source does not prove the request is gone; the idle network-log test does.

## Why: what an unhardened CEF 158 contacts at startup

The CEF spike (#6) saw these hosts at startup. Likely causes, from the Chromium source and
the URLs compiled into `libcef.so`:

| Host | Cause | Turned off by |
|---|---|---|
| `dl.google.com` | component updater CRX payload downloads (update check: `update.googleapis.com/service/update2/json`) | `--disable-component-update` |
| `redirector.gvt1.com` | component updater downloads, and Hunspell dictionaries (`redirector.gvt1.com/edgedl/chrome/dict/`) | `--disable-component-update`, `browser.enable_spellchecking` |
| `edgedl.me.gvt1.com` | target of the `redirector.gvt1.com` redirects (components, dictionaries, optimization guide models) | as above, plus `OptimizationTargetPrediction` |
| `www.google.com` | preconnect to and warm-up page of the default search engine at startup (`search_engine_preconnector.cc`, `preloading_features.cc`) | `PreconnectToSearch`, `Prewarm`, `net.network_prediction_options`, `search.suggest_enabled` |

## Switches

Passed to CEF's command line, without the leading `--`.

| Switch | Value | Reason | Defined in |
|---|---|---|---|
| `--disable-background-networking` | | Stops background subsystems: variations seed fetch, translate service, Safe Browsing list updates, intranet redirect detector, upgrade detector. | `chrome/common/chrome_switches.h` |
| `--disable-component-update` | | No component updater: no update checks and no CRX downloads. | `chrome/common/chrome_switches.h` |
| `--metrics-recording-only` | | UMA reports are recorded but dropped instead of uploaded. | `components/metrics/metrics_switches.h` |
| `--disable-breakpad` | | No crash reporter: crash dumps are never uploaded. | `base/base_switches.h` |
| `--disable-domain-reliability` | | No Domain Reliability uploads of network errors to Google. | `chrome/common/chrome_switches.h` |
| `--disable-sync` | | No syncing of browser data to a Google Account. | `components/sync/base/command_line_switches.h` |
| `--no-default-browser-check` | | No default-browser check or infobar at startup. | `chrome/common/chrome_switches.h` |
| `--no-first-run` | | Skips first-run tasks (welcome page, search engine choice, imports). | `chrome/common/chrome_switches.h` |
| `--no-pings` | | No hyperlink auditing (`<a ping>`) requests. | `chrome/common/chrome_switches.h` |
| `--webrtc-ip-handling-policy` | `disable_non_proxied_udp` | WebRTC never exposes local or public IP addresses over non-proxied UDP. Chrome maps it to the pref of the same name (`chrome_command_line_pref_store.cc`). | `chrome/common/chrome_switches.h` |
| `--disable-features` | the features below, comma-separated | Turns off the features below. | `base/base_switches.h` |

`--force-webrtc-ip-handling-policy` (content) is not used: only content_shell and headless read it.

## Disabled features

| Feature | Reason | Defined in |
|---|---|---|
| `PreconnectToSearch` | Preconnects to the default search engine (`www.google.com`) at startup and when idle. | `chrome/browser/navigation_predictor/search_engine_preconnector.cc` |
| `Prewarm` | Loads the default search engine's warm-up page (`www.google.com/search/warmup.html`) in the background. | `chrome/browser/preloading/preloading_features.cc` |
| `MediaRouter` | Cast / DIAL device discovery on the local network and Cast cloud services. | `chrome/browser/media/router/media_router_feature.cc` |
| `AutofillServerCommunication` | Uploads form signatures to and queries field types from the Autofill server. | `components/autofill/core/common/autofill_debug_features.cc` |
| `OptimizationHints` | Fetches page-load optimization hints from Google's optimization guide service. | `components/optimization_guide/core/optimization_guide_features.cc` |
| `OptimizationTargetPrediction` | Downloads optimization guide prediction models from Google. | `components/optimization_guide/core/optimization_guide_features.cc` |
| `OptimizationGuideModelExecution` | Server- and on-device AI model execution (no AI, ever). | `components/optimization_guide/core/optimization_guide_features.cc` |

## Preferences

"Profile" prefs go to the request context, "Global" prefs to local state
(CEF's global preference manager).

| Pref | Value | Scope | Reason | Defined in |
|---|---|---|---|---|
| `net.network_prediction_options` | `2` (never) | Profile | No DNS prefetch, preconnect or preloading of pages the user did not open. | `chrome/common/pref_names.h`, enum in `chrome/browser/preloading/preloading_prefs.h` |
| `safebrowsing.enabled` | `false` | Profile | No Safe Browsing list downloads or URL lookups to Google. | `components/safe_browsing/core/common/safe_browsing_prefs.h` |
| `safebrowsing.scout_reporting_enabled` | `false` | Profile | No Safe Browsing extended reporting uploads. | `components/safe_browsing/core/common/safe_browsing_prefs.h` |
| `search.suggest_enabled` | `false` | Profile | Typed text is not sent to the search engine before Enter; also gates the search engine preconnect. | `chrome/common/pref_names.h` |
| `webrtc.ip_handling_policy` | `"disable_non_proxied_udp"` | Profile | Same as the switch, persisted in the profile. | `chrome/common/pref_names.h` |
| `profile.cookie_controls_mode` | `1` (block third-party) | Profile | Third-party cookies blocked by default. | `components/content_settings/core/common/pref_names.h`, enum in `components/content_settings/core/browser/cookie_settings.h` |
| `translate.enabled` | `false` | Profile | No translate offers, no translate script or language model downloads. | `components/translate/core/browser/translate_pref_names.h` |
| `browser.enable_spellchecking` | `false` | Profile | No Hunspell dictionary downloads. | `components/spellcheck/browser/pref_names.h` |
| `spellcheck.use_spelling_service` | `false` | Profile | Typed text is never sent to Google's spelling service. | `components/spellcheck/browser/pref_names.h` |
| `alternate_error_pages.enabled` | `false` | Profile | Error pages do not ask Google for suggestions. | `components/embedder_support/pref_names.h` |
| `user_experience_metrics.reporting_enabled` | `false` | Global | Metrics and crash reporting consent off. | `components/metrics/metrics_pref_names.h` |

`profile.block_third_party_cookies` (named in issue #4) no longer exists in Chromium 158;
`profile.cookie_controls_mode` replaced it.

## Google API keys

Chromium 158 has no switch that turns Google API keys off. The CEF 158.0.7 Linux build ships
none: `libcef.so` contains no `AIza…` key and contains the unset marker `dummytoken`, so
key-gated Google services stay off. The only other way keys reach Chromium is the environment
(`google_apis/api_key_cache.cc`), so `app` removes these variables before CEF starts:

`GOOGLE_API_KEY`, `GOOGLE_API_KEY_ANDROID_NON_STABLE`, `GOOGLE_API_KEY_REMOTING`,
`GOOGLE_API_KEY_SODA`, `GOOGLE_API_KEY_PARTIAL_TRANSLATE`, `GOOGLE_API_KEY_HATS`,
`GOOGLE_API_KEY_SHARING`, `GOOGLE_API_KEY_READ_ALOUD`, `GOOGLE_API_KEY_FRESNEL`,
`GOOGLE_API_KEY_BOCA`, `GOOGLE_API_KEY_CROS_SYSTEM_GEO`, `GOOGLE_API_KEY_CROS_CHROME_GEO`,
`GOOGLE_METRICS_SIGNING_KEY`, `GOOGLE_CDM_SERVER_CERTIFICATE`, `GOOGLE_DEFAULT_CLIENT_ID`,
`GOOGLE_DEFAULT_CLIENT_SECRET`, `GOOGLE_CLIENT_ID_MAIN`, `GOOGLE_CLIENT_SECRET_MAIN`,
`GOOGLE_CLIENT_ID_REMOTING`, `GOOGLE_CLIENT_SECRET_REMOTING`, `GOOGLE_CLIENT_ID_REMOTING_HOST`,
`GOOGLE_CLIENT_SECRET_REMOTING_HOST`.

## Limits

- Profile prefs set through CEF after the profile is created can lose a race against startup
  work (spellcheck dictionaries, search preconnect). The features and switches above cover
  the startup cases; `app` must still set prefs before the first browser view is created.
- Whether CEF 158 is really silent at idle is checked by the network-log test in `app`, not
  here. This crate only proves that each entry is present and documented.

## Sources

Chromium (BSD-3-Clause) and ungoogled-chromium (BSD-3-Clause; its `docs/flags.md`,
`patches/extra/inox-patchset/0006-modify-default-prefs.patch` and
`patches/extra/ungoogled-chromium/default-webrtc-ip-handling-policy.patch`) were read as
reference. No code was copied; see `THIRD_PARTY_NOTICES.md`.
