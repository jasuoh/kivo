# Privacy hardening

Goal: the browser sends no request the user did not cause. `crates/hardening` is the source of
truth; `app` applies it. A test (`crates/hardening/tests/hardening.rs`) fails when an entry is
missing from this page.

Every switch, feature and pref below was checked against the Chromium source at tag
`158.0.8127.108` (the Chromium of CEF 158.0.7), commit `5ff9b21a37fbc784561076fb23670ae4694bb605`.
Rows that say otherwise were checked elsewhere.
Column "Defined in" names the file. Nothing here is unverified, but see "Limits" below:
a name existing in the source does not prove the request is gone; the idle network-log test does.

## Why: what an unhardened CEF 158 contacts at startup

The CEF spike (#6) saw these hosts at startup. Likely causes, from the Chromium source and
the URLs compiled into `libcef.so`:

| Host | Cause | Turned off by |
|---|---|---|
| `dl.google.com` | component updater CRX payload downloads (update check: `update.googleapis.com/service/update2/json`) | `--disable-component-update` |
| `redirector.gvt1.com` | component updater downloads, and Hunspell dictionaries (`redirector.gvt1.com/edgedl/chrome/dict/en-us-10-2.bdic`, seen in `suvo` as soon as a page's text field gets input; #76) | `--disable-component-update`, `spellcheck.dictionaries`, `spellcheck.dictionary` |
| `edgedl.me.gvt1.com` | target of the `redirector.gvt1.com` redirects (components, dictionaries, optimization guide models) | as above, plus `OptimizationTargetPrediction` |
| `www.google.com` | preconnect to and warm-up page of the default search engine at startup (`search_engine_preconnector.cc`, `preloading_features.cc`) | `PreconnectToSearch`, `Prewarm`, `net.network_prediction_options`, `search.suggest_enabled` |
| `www.google.com` | AI Mode eligibility request `/async/folae` at startup (`components/omnibox/browser/aim_eligibility_service.cc`, likely: the path is compiled into `libcef.so`, the source file was not checked; #49) | `AimServerRequestOnStartupEnabled` |
| `clients2.google.com` | network time query `/time/1/current` at startup (`network_time_tracker.cc`; #49) | `NetworkTimeServiceQuerying` |

## Switches

Passed to CEF's command line, without the leading `--`.

| Switch | Value | Reason | Defined in |
|---|---|---|---|
| `--disable-background-networking` | | Stops background subsystems: variations seed fetch, translate service, Safe Browsing list updates, intranet redirect detector, upgrade detector. | `chrome/common/chrome_switches.h` |
| `--disable-component-update` | | No component updater: no update checks and no CRX downloads. Trade-off: security data freezes at build time, CEF must be updated at least every 4 weeks (#17), see "Security trade-offs". | `chrome/common/chrome_switches.h` |
| `--disable-breakpad` | | No crash reporter: crash dumps are never uploaded. | `base/base_switches.h` |
| `--disable-domain-reliability` | | No Domain Reliability uploads of network errors to Google. | `chrome/common/chrome_switches.h` |
| `--disable-sync` | | No syncing of browser data to a Google Account. | `components/sync/base/command_line_switches.h` |
| `--no-default-browser-check` | | No default-browser check or infobar at startup. | `chrome/common/chrome_switches.h` |
| `--no-first-run` | | Skips first-run tasks (welcome page, search engine choice, imports). | `chrome/common/chrome_switches.h` |
| `--no-pings` | | No hyperlink auditing (`<a ping>`) requests. | `chrome/common/chrome_switches.h` |
| `--disable-chrome-login-prompt` | | HTTP sign-ins (Basic, Digest) go to our own prompt, never to Chromium's, which also offers saved passwords (#142). | CEF: `libcef/common/cef_switches.cc`, used in `libcef/browser/chrome/chrome_content_browser_client_cef.cc` (read on CEF's `master`) |
| `--webrtc-ip-handling-policy` | `default_public_interface_only` | WebRTC uses only the default route's public interface: local IP addresses stay hidden, calls keep working. Chrome maps it to the pref of the same name (`chrome_command_line_pref_store.cc`). | `chrome/common/chrome_switches.h`, values in `third_party/blink/common/peerconnection/webrtc_ip_handling_policy.cc` |
| `--disable-blink-features` | `FileSystemAccessLocal,PushMessaging` | No `showOpenFilePicker`, `showSaveFilePicker` or `showDirectoryPicker`: they hand a page lasting access to files and folders, also to write. Sites use the plain file field instead. No `PushManager`: push messages come through Google's servers. | `content/public/common/content_switches.h`, feature in `third_party/blink/renderer/platform/runtime_enabled_features.json5` |
| `--disable-features` | the features below, comma-separated | Turns off the features below. | `base/base_switches.h` |

`--force-webrtc-ip-handling-policy` (content) is not used: only content_shell and headless read it.

`--metrics-recording-only` is not used: it makes Chromium record UMA locally. Metrics stay off
through the consent pref `user_experience_metrics.reporting_enabled`.

**`--disable-features` must be merged.** Chromium's `CommandLine` keeps one value per switch:
appending `--disable-features` again replaces the earlier list. `app` therefore merges our
features with any value already present (from argv or CEF) into one comma-separated value.

**WebRTC trade-off.** `default_public_interface_only` hides local (LAN) IP addresses and keeps
WebRTC calls working without a proxy, in line with "full compatibility". The public IP is
visible to the peer, as with any connection. The stricter `disable_non_proxied_udp` also hides
the public IP, but breaks calls unless a proxy that supports UDP is configured.

**Switches `app` removes from its own command line** (`crates/webview/src/runtime.rs`,
`apply_switches`), so the browser, not whoever starts it, decides what runs (#92, decision 0004):
`--remote-debugging-port` and `--remote-debugging-pipe` (another process could drive the
browser), and every switch in Chromium 158's `libcef.so` that loads or installs code or changes
where extension code comes from: `--load-extension`, `--disable-extensions-except`,
`--load-apps`, `--load-and-launch-app`, `--install-isolated-web-app-from-file`,
`--install-isolated-web-app-from-url`, `--apps-gallery-url`, `--apps-gallery-update-url`,
`--apps-gallery-download-url`. Each removal logs a `webview: ignoring --<switch>` line.

**Switches for extensions (#94).** Only when the user added extensions and is in Developer mode, `app`
then sets `--load-extension` itself, with their folders, and `--noerrdialogs`: without it Chromium
reports an extension it refuses in its own window and does not start until that is closed. An
extension's requests are its own: the shield checks them like a page's, also those of its service
worker and its DevTools panels. One that asks for `privacy`, `proxy` or `contentSettings` is refused, because
Chromium puts an extension's preferences above ours. With React, Vue and Redux DevTools (built from source, 2026-12-28) seven idle minutes named only
loopback hosts (`scripts/check_network.py --idle 420 --extension …`).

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
| `NetworkTimeServiceQuerying` | Queries Google's time service (`clients2.google.com/time/1/current`) at startup; seen in a fresh-profile network log (#49). | `components/network_time/network_time_tracker.cc` |
| `AimServerRequestOnStartupEnabled` | Asks `www.google.com/async/folae` at startup whether the profile may use AI Mode in the omnibox; seen in a fresh-profile network log (#49). No AI, ever. | `components/omnibox/browser/aim_eligibility_service_features.cc` (likely: the name was read from `libcef.so`, the source file was not checked) |
| `ApiGlicPrivate` | Loads the `glic_extension` component extension (Gemini in Chrome, `admccjkmockfdflocgggjfgdacdodkdf`) into every profile; without the feature the component loader does not add it (#95). No AI, ever. | `extensions/common/extension_features.cc` (enabled by default), used by `ComponentLoader::AddGlicExtension` in `chrome/browser/extensions/component_loader.cc` via `chrome/browser/extensions/glic_util.cc` (checked on Chromium `main` of 2026-12-18, not at the 158 tag) |
| `EnableOopPrintDrivers` | Printing through a service process of its own, which runs without a sandbox, fails without a system printer and never calls our print handler (#189). Without it Chromium writes the PDF itself. | `chrome/browser/printing/print_backend_service_manager.cc`; tried on CEF 158.0.7 |
| `TranslateRankerEnforcement` | Downloads the translate ranker model from `www.gstatic.com` in a space's own request context, although `translate.enabled` is off; seen in a network log (#10). | the name was read from `libcef.so` and checked with a network log; the source file was not checked |
| `TranslateRankerQuery` | As `TranslateRankerEnforcement`: either of the two downloads the model (#10). | as above |

**Component extensions (#95).** A fresh CEF 158 profile lists two component extensions
(location 5) in `Default/Preferences` → `extensions.settings`, also without `--load-extension`:
`pdf` (`mhjfbmdgcfjbbpaeojofohoefgiehjai`, the PDF viewer, kept) and `glic_extension`
(`admccjkmockfdflocgggjfgdacdodkdf`, Gemini in Chrome). The glic extension is **loaded**, not
only registered: its manifest ships inside `resources.pak` and `ComponentLoader` adds it at
profile start whenever `ApiGlicPrivate` is enabled, which it is by default. With
`--disable-features=ApiGlicPrivate` a fresh profile lists only `pdf` (checked 2026-12-18 under
Xvfb). A profile created before this change may keep a stale `extensions.settings` entry; the
component loader no longer adds the extension, so nothing loads it.

## Preferences

"Profile" prefs go to the request context, "Global" prefs to local state
(CEF's global preference manager).

| Pref | Value | Scope | Reason | Defined in |
|---|---|---|---|---|
| `net.network_prediction_options` | `2` (never) | Profile | No DNS prefetch, preconnect or preloading of pages the user did not open. | `chrome/common/pref_names.h`, enum in `chrome/browser/preloading/preloading_prefs.h` |
| `safebrowsing.enabled` | `false` | Profile | No Safe Browsing list downloads or URL lookups to Google. Trade-off: no phishing or malware protection; an opt-in is planned (#151), see "Security trade-offs". | `components/safe_browsing/core/common/safe_browsing_prefs.h` |
| `safebrowsing.scout_reporting_enabled` | `false` | Profile | No Safe Browsing extended reporting uploads. | `components/safe_browsing/core/common/safe_browsing_prefs.h` |
| `search.suggest_enabled` | `false` | Profile | Typed text is not sent to the search engine before Enter; also gates the search engine preconnect. | `chrome/common/pref_names.h` |
| `webrtc.ip_handling_policy` | `"default_public_interface_only"` | Profile | Same as the switch, which sets it through the command-line pref store: not user modifiable, so `SetPreference` fails and the read-back confirms the value. | `chrome/common/pref_names.h` |
| `profile.cookie_controls_mode` | `1` (block third-party) | Profile | Third-party cookies blocked by default. | `components/content_settings/core/common/pref_names.h`, enum in `components/content_settings/core/browser/cookie_settings.h` |
| `translate.enabled` | `false` | Profile | No translate offers, no translate script or language model downloads. | `components/translate/core/browser/translate_pref_names.h` |
| `browser.enable_spellchecking` | `false` | Profile | Spellchecking off. Does not stop dictionary downloads on its own (#76): see the next two rows. | `components/spellcheck/browser/pref_names.h` |
| `spellcheck.dictionaries` | `[]` | Profile | No Hunspell dictionary downloads (`redirector.gvt1.com/edgedl/chrome/dict/`). The spellcheck service is created when a renderer first asks for a dictionary (on demand, e.g. typing in a text field) and then loads every dictionary in this list, downloading the missing ones, whether spellchecking is on or off (`SpellcheckService::LoadDictionaries`, #76). | `components/spellcheck/browser/pref_names.h`, `chrome/browser/spellchecker/spellcheck_service.cc` |
| `spellcheck.dictionary` | `""` | Profile | Legacy single dictionary, default `"en-US"` (`IDS_SPELLCHECK_DICTIONARY`): the spellcheck service copies it into `spellcheck.dictionaries` when that list is empty, then downloads it (#76). | `components/spellcheck/browser/pref_names.h`, `chrome/browser/spellchecker/spellcheck_factory.cc` |
| `spellcheck.use_spelling_service` | `false` | Profile | Typed text is never sent to Google's spelling service. | `components/spellcheck/browser/pref_names.h` |
| `alternate_error_pages.enabled` | `false` | Profile | Error pages do not ask Google for suggestions. | `components/embedder_support/pref_names.h` |
| `credentials_enable_service` | `false` | Profile | No password manager in M1: no saving, no leak checks or other password requests. | `components/password_manager/core/common/password_manager_pref_names.h` |
| `profile.password_manager_leak_detection` | `false` | Profile | Submitted credentials are never checked against Google's leak database. | `components/password_manager/core/common/password_manager_pref_names.h` |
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

## Security trade-offs

Zero background requests costs security updates that Chromium normally fetches itself.

- **`--disable-component-update` freezes security data at build time:** the CRLSet (revoked
  certificates), the PKI metadata component (Certificate Transparency log list, key pins) and
  Chrome Root Store updates. Chromium treats built-in CT and pinning data as timely for 70 days
  after the build (`net/http/transport_security_state.cc` `IsBuildTimely`,
  `components/certificate_transparency/chrome_ct_policy_enforcer.cc` `IsLogDataTimely`); after
  that it stops enforcing CT and static pins. A revoked certificate or a distrusted CA keeps
  being accepted until the next CEF update.
  **Mitigation (decided):** ship new CEF releases at least every 4 weeks through the release
  pipeline (#17), so the built-in data is never close to the 70-day limit. When the
  Chromium in a build is more than 60 days old, the sidebar shows a notice to update; it compares
  Chromium's release date (`CHROMIUM_RELEASED` in `crates/webview/src/runtime.rs`, changed with
  every CEF update), not the date Suvo was built, with the clock and sends nothing. Who wants fresher data can turn on security updates, see
  "Component updates".
- **`safebrowsing.enabled = false` removes phishing and malware protection.** The shield
  (ad and tracker blocking) is not a replacement. Off is the default. The owner decided (#29)
  to offer a privacy-preserving mode as an opt-in after the beta; #151 compares the ways.

## Filter list updates, on request

The browser never downloads filter lists on its own: not at the first start, not on a timer, not
after an update (decision [0003](decisions/0003-ship-filter-lists.md)). Only "Update filter lists"
in the command bar does (#82). It then asks one host, `raw.githubusercontent.com` (GitHub), for the
five lists of [`data/README.md`](../data/README.md) and the files they include, 16 requests in
December 2026.

- **What GitHub sees:** the IP address, the time, the browser's user agent and which lists are
  asked for. No cookies are sent or stored, no referrer, nothing about pages, spaces or history.
- **How:** `https` only, redirects are not followed, nothing is cached (`crates/webview/src/fetch.rs`).
  The limits are in [`contracts/bridge.md`](contracts/bridge.md) (Trust).
- **Which lists count:** the updated ones, in the profile's `updated-filters/`, until a package
  ships lists with a later download date. The date is recorded in a `DATE` file next to the lists;
  file times are not used. Deleting `updated-filters/` goes back to the shipped lists.
- **Check:** `scripts/check_filter_update.py` runs a debug build against a server on 127.0.0.1
  (only debug builds accept one, through `SUVO_FILTERS_URL`): no list request before the command,
  after it or after a restart, only loopback hosts in the network log, and no cookies.

## New versions, opt-in

Off by default, no request. While "New versions" is on (first-run screen and settings page, #191),
Suvo asks one host, `api.github.com` (GitHub), for its 30 newest releases: when you turn it on, at the start and once a
day, an hour after a failure. If one is newer, the sidebar says so with a link to its page; nothing
is downloaded or installed.

- **What GitHub sees:** the IP address, the time, the browser's user agent and the language `en-US`, the same for
  everyone. Not which version of
  Suvo asks: the comparison happens on the user's computer. No cookies are sent or stored, no
  referrer. The link opens `github.com` in a normal tab, only on a click.
- **How:** as for the filter lists, through `crates/webview/src/fetch.rs`; one fixed address
  (`app/src/new_version.rs`).
- **Check:** `version` in `scripts/check_browser.py`.

## Protected content (Widevine), opt-in

Off by default: no CDM, no component updater, no request (`scripts/check_network.py` passes
with a fresh profile). A page that asks for the Widevine key system (EME
`requestMediaKeySystemAccess("com.widevine.…")`) fails with `NotSupportedError`, as before, and
the chrome asks "Play protected content on <origin>?" (Allow / Not now), at most once per page
load and not again for an origin answered "Not now" until the browser restarts. The page
learns nothing from the answer. Allow sets `protectedContent` in the session file; the command
bar has "Turn off protected content (DRM)" and "Allow protected content (DRM)". Both take
effect at the next start (CEF reads its switches once). Decision (accepted, path A for the
Linux beta): `docs/decisions/0005-widevine-opt-in.md`.

**Fingerprinting trade-off while protected content is off.** To notice the request, renderers
replace `Navigator.prototype.requestMediaKeySystemAccess` in every main frame by a `Proxy` of
itself (`crates/webview/src/eme.rs`). A site can detect that: `toString()` of a proxy reads
`function () { [native code] }` without the method's name, and a reference taken before is not
`===` to it. That is one more bit that tells our users apart from stock Chromium. It makes no
request and sends the site nothing. From the next start after Allow, child processes get
`--suvo-protected-content-allowed` and renderers install nothing; renderers already running
keep the wrapper until then.

With protected content on, the browser fetches the Widevine CDM and the CRLSet, nothing else: see
"Component updates".

Switching it off: Widevine is not asked for any more, at once. At the next start `app` deletes
`WidevineCdm/` in the profile root (where the component updater installs the CDM and its Linux hint
file) before CEF starts.

## Component updates, opt-in

Off by default: `--disable-component-update`, no request. Two settings, "Allow protected content"
in the command bar and "Security updates" on the first-run screen and the settings page,
let Chromium's component updater fetch exactly these components (decision
`docs/decisions/0011-component-updates.md`):

| Component | Id | Protected content (DRM) | Security updates |
|---|---|---|---|
| Widevine CDM | `oimompecagnajdejgnnjijobebaeigek` | yes | |
| CRLSet (revoked certificates) | `hfnkpimlhhgieaddgfemjhofmfblmnib` | yes | yes |
| PKI metadata (Certificate Transparency log list, key pins, Chrome Root Store) | `efniojlnjndmcbiieegkicadnoecjjef` | | yes |

The first opt-in takes effect at the next start. Taking one back stops its requests at once. With
both off, the next start uses the data built into the browser again: Chromium registers no
components then (`chrome/browser/chrome_browser_main.cc`), so it does not load downloaded ones.

`--disable-component-update` is then replaced by two switches (`suvo_hardening::switches_for`):

| Switch | Value | Reason | Defined in |
|---|---|---|---|
| `--component-updater` | `initial-delay=315360000,disable-pings` | The updater's own check names every registered component; it first runs after ten years, so never. No install reports to Google. | `components/component_updater/component_updater_command_line_config_policy.cc` |
| `--optimization-guide-manifest-override` | | Without it Chromium requests the list of its on-device AI models at every start, although `OptimizationGuideModelExecution` is off. No value: no file to read, no model. | `chrome/browser/optimization_guide/model_execution/optimization_guide_global_state.cc` |

`crates/webview/src/components.rs` then asks for each wanted component by its id. All requests,
measured with `--log-net-log` and `--net-log-capture-mode=Everything` on 2026-12-23, CEF 158.0.7,
Linux x86-64:

| When | Request | Host |
|---|---|---|
| 1 min after the start, then every 5 hours | one update check per wanted component (POST, signed JSON), no cookies; the content is listed below | `update.googleapis.com` |
| after a check that offers an update | the download of this component; each URL is tried in turn over HTTP and HTTPS, and Chromium checks the file's signature | `edgedl.me.gvt1.com`, `dl.google.com`, `www.google.com`; `redirector.gvt1.com` was seen in #89 |

Google sees the IP address and what each check contains (read from the recorded requests; no switch
we know removes any of it):

- **Component:** its id, the installed version, the language (`en-US` in the measurement) and, once
  downloaded, the SHA-256 of the cached file.
- **Browser and computer:** the Chromium version, "Linux", the kernel version, the CPU architecture,
  which SSE and AVX instructions the CPU has, the RAM in whole GB, "desktop".
- **History, from the second check on:** the day of the first check (`installdate`), the day of the
  last one (`rd`), the release group Google assigned (`cohort`), and a random id
  (`ping_freshness`). Chromium keeps these per component in `Local State` in the profile root and
  replaced the random id after each answered check. `disable-pings` does not stop them.
- **Request:** a random id for the request and one for the updater session.

Together the computer data and dates can help to recognise the same computer again. No request named
any other component.

Checked with the real downloads (2026-12-23): all three components install into the profile root
(`WidevineCdm/`, `CertificateRevocation/`, `PKIMetadata/`); after a restart the next checks offer no
new download, and `com.widevine.alpha` creates its media keys for VP9. With both settings off
again, the next start removes `WidevineCdm/` and sends no request. Not checked: that a certificate
on the downloaded CRLSet is refused, and playback on a real streaming service. This CEF build has
no H.264 and no AAC, so services that offer only those do not play, with or without Widevine.

Without any page open, a started download does not finish: Chromium holds its background tasks
back until the first page has painted. It finished with a tab open.

**Measure again after every CEF update:** both switches are debugging aids of Chromium. Turn both
settings on, run `suvo --log-net-log=<file> --net-log-capture-mode=Everything` for two minutes with a
fresh profile, and look for any other id in the update checks and URLs.

Not used: the `component_updates.component_updates_enabled` policy pref (ComponentUpdatesEnabled).
Tried in #89: it stopped Widevine (`"noupdate","info":"disabled by client"`) while the CRLSet
and the Subresource Filter rules were still offered and downloaded, the opposite of what is
needed.

## Limits

- Profile prefs set through CEF after the profile is created can lose a race against startup
  work (spellcheck dictionaries, search preconnect). The features and switches above cover
  the startup cases; `app` must still set prefs before the first browser view is created.
- Network time tracker: `NetworkTimeServiceQuerying` turns off its startup query to Google's
  time service (`components/network_time/network_time_tracker.cc`, #49). Not checked: whether the
  on-demand query after a certificate date error is gated by the same feature.
- New tab page: `chrome://newtab` loads Google content. `app` must never load it; new tabs open
  `about:blank` or our own page. A second launch on the same profile would make Chromium open
  its own window on it; `on_already_running_app_relaunch` handles that instead (#107).
- Password leak check: covered by `credentials_enable_service` and
  `profile.password_manager_leak_detection`; the password manager is out of scope for M1.
- `--oauth2-client-id` / `--oauth2-client-secret` (`google_apis/gaia/gaia_switches.cc`) set
  OAuth credentials from the command line, bypassing the environment-variable cleanup. `app`
  removes them in `apply_switches` (`OAUTH_SWITCHES`, #105); names checked against CEF 158 `libcef.so`.
- Whether CEF 158 is really silent is checked by `scripts/check_network.py` (#76), not here.
  Run it under `xvfb-run`: it starts `suvo` with a fresh profile and a local page, types into a text
  field, idles (120 s by default) and fails on any connection to a non-local host in the
  network log. This crate only proves that each entry is present and documented.
- Requests of service workers have no page, so the shield checks them through the storage they
  belong to (`crates/webview/src/storage.rs`) and does not count them on any tab.
- The #49 measurement (25 s, no typing) missed the dictionary download: it only starts once a
  page asks for spellchecking. Idle alone is not enough; the check script types.

## Camera, microphone, location and notifications

A page gets the camera or the microphone only after you allow it, for that visit or, if you tick it, for
the site (#150). The settings list the remembered sites; clearing a space's site data removes its own.

Location is refused for every site. On Linux Chromium has no source of its own for it: it sends the
networks around you to Google's location service (checked live in #150 with permission granted: the page
gets "Failed to query location from network service", because Suvo has no Google API key).

A site shows notifications only after you allow it; the settings list these sites too (#150). Your desktop
shows them, and may keep them in its own history. Push messages, which arrive without an open tab, come
through Google's servers, so pages do not have them. A click on a notification shows the tab of the page
that made it (#174). CEF does not report that click, so Suvo wraps `Notification` in main frames
(`crates/webview/src/notification_click.rs`), and a page can tell, as with protected content (above).

A page does not learn which cameras, microphones and speakers you have before it may use them (#173):
`enumerateDevices()` answers with one of each kind, without a name or an id, whether you have one or
not. In a frame that may not run scripts the method is missing. Once the page got a camera or a
microphone, it sees the names of that kind, until it is reloaded or left; the microphone opens the
speakers too. A remembered site also sees them only after it asked for the device, which then needs
no prompt.

Chromium has this built in, but CEF tells it that every page may see the names and has no setting for
that, so Suvo wraps `enumerateDevices` and `getUserMedia` in every frame
(`crates/webview/src/device_names.rs`). What that costs:

- A page can tell that the methods are wrapped, as with protected content (above).
- On a computer without a camera, a page may offer video and get an error when it asks for the camera.
- A page that fills its stack to keep the wrapper out of a new frame is ended, like after a crash.
- Without a prompt, a page can still ask for a camera with impossible properties and learn from the
  error that none fits. That is Chromium's own behaviour; it gives no names.
- A page you gave only the microphone can still read the names of the cameras, and the other way
  round, if it is built to get around the wrapper.
- A page that uses the old `navigator.getUserMedia` gets picture and sound, but no names.

## Local data: what is stored where

Everything below stays on the machine, in the profile directory (`$XDG_DATA_HOME/suvo`,
else `~/.local/share/suvo`, mode 0700). Nothing is synced or uploaded.
A profile from before the name Suvo (`kivo`, or the older `browser-dev`, next to it) is moved there once, at the first start.

| File | What | Written | Limits |
|---|---|---|---|
| `session.json` (0600) | spaces, open and pinned tabs (URL, title, favicon as a `data:` URL), split view, compact mode, shield switch and the **sites** you turned it off for (host; "Clear data" removes them), the settings (mode, search engine, security updates, new versions), the folders of the extensions you added, the **sites** you had Suvo remember an answer for about camera, microphone and notifications (origin, per site data folder), each space's history switch and the random id of its site data folder (#10) | atomically (temp file, rename), 0.5 s after a change and on quit | — |
| `bookmarks.json` (0600) | **bookmarks** (URL, title, per space) | with the session, when they changed | — |
| `bookmarks.json.copy`, `.copy.2`, `.copy.3` (0600) | earlier versions of the bookmarks, for a damaged file | at a start that finds the bookmarks changed | 3 copies; when a space is deleted, those go that name a space Suvo no longer has or cannot be read |
| `session.json.bak`, `bookmarks.json.bak` (and `.bak.2`, `.bak.3`; 0600) | a file that could not be read, or of which something was left out, as it was | at the start that finds it | 3 of each; when a space is deleted, those go that hold bookmarks of it or cannot be read |
| `history.jsonl` (0600) | **history**: one line per visit with space id, URL (`http(s)` only), page title and visit time; no favicons | appended per visit; clearing and pruning rewrite it atomically | 20,000 visits, 90 days (decision 0006) |
| `crash-note.txt` (0600) | after a crash of the browser itself: when, the version, the signal or the line of our source code, and places in program files (`libcef.so+0x…`); no page addresses, nothing typed, no error text, no folder names. Nothing sends it; "Open crash note" in the command bar shows it | at the start after a crash | the last one, until you delete it |
| `crash-record` (0600) | empty while Suvo runs (or the source line of an error in a background task that Suvo survived); a crash writes the above into it, with the paths of all loaded files, for the next start to make the note from | by the crashing process (`crates/webview/src/crash.rs`) | deleted when Suvo quits, else at the next start |
| `import-copy/` (0700) | copies of the history database of the browser you import from (for Firefox with its bookmarks) | while an import runs, then deleted, also when Suvo quits meanwhile; after a crash at the next start | 2 GB per file |
| `updated-filters/` (0700) | the filter lists of the last "Update filter lists", their licence, credits and download date (#82) | by that command only, as a whole (new folder, renames) | 40 MB downloaded |
| `shield.dat` | the compiled filter lists | at first start or after a list update | — |
| CEF's own files (`Default/`; `space-<id>/` for a space with its own logins, #10) | cookies, cache, local storage, permissions, the zoom of sites you zoomed (by host name) and other site data of Chromium | by CEF | — |
| (memory only) | **downloads list** of this run: file name, origin, path, progress (#100); the files themselves go to the XDG download folder (`~/Downloads`), with the user's umask and never executable | never written to disk; gone at quit | 50 entries |
| (outside the profile) `.org.chromium.Chromium.…` in the folder for temporary files (0600) | what you print (#189) | by Chromium; deleted before the print dialog opens | a crash or quitting in between can leave it |
| `chrome_debug.log` | Chromium's own warnings and errors of this run, for bug reports | by CEF, started anew at each start | — |

Suvo also prints warnings to its terminal. Started from a desktop menu, the system may keep that
output in its own log (the systemd journal), where neither "Clear history" nor "Clear data"
reaches it. So Suvo's warnings about pages (a blocked popup, a certificate error, a refused
download) say "(address hidden)" instead of the address (#147). Only when Suvo is started with
`SUVO_LOG_ADDRESSES=1`, for a bug report, do they contain it.
Chromium's own warnings and errors reach the terminal as well as `chrome_debug.log`, and that
setting does not change them: they can still name a server a page contacted (for example a WebRTC
server whose name does not resolve).

History is recorded per space for committed main-frame `http(s)` navigations only (never
`about:`, `data:`, error pages or other schemes). A space's history can be turned off in the
command bar ("Turn history off for this space"): nothing more is recorded for it. "Clear
history of the last hour", "… of the last day" and "Clear all history of this space" delete
those visits from memory and the file. "Clear data" in the settings deletes the history of all
spaces and the site data of all spaces (below); open tabs stay, reload, and are recorded again. Deleting a space deletes its history.

"Import bookmarks and history" in the settings (#101) reads another browser's files on this machine:
the bookmarks and the history of the last 90 days from Chrome, Chromium, Brave or Firefox. It opens no
passwords and no cookies, changes nothing there and sends nothing. When the settings or the first-run
screen open, Suvo looks in the usual folders for such profiles and reads their names, no more. What was
imported is stored like your own bookmarks and history, and cleared like them: imported visits keep
their own time, so "Clear history of the last day" deletes only those of the last day.

"Clear cookies and site data of this space" and "Delete this space" delete the space's Chromium
folder. Chromium has it open while the browser runs, so its cookies are deleted at once, the
rest (local storage, cache) when the browser quits, or at the next start after a crash. Until then
the folder stays on disk, unused, with a `.delete` file next to it; if the space had no page open
since the start, its cookies stay in it until then too. This is ordinary deletion, not
a secure erase. Spaces with shared logins share one folder: it is cleared for all of them.
Spaces keep logins apart; they do not hide you from sites, which can still recognise the
same browser and IP address.

What clearing site data does not cover:

- **Chromium's list of folders.** `Local State` in the profile keeps an entry for every folder it
  ever opened, also for deleted ones: the folder's random id and default profile settings, no site
  names, cookies or logins.
- **Folders the session no longer names.** A `session.json` that cannot be read at all is reset to the
  default state (the old file is kept as `session.json.bak`); the `space-<id>/` folders it named then stay, with
  their logins, so that a session restored from the backup finds them again. The same holds for a
  space created in a run whose session could not be saved. Suvo never deletes them on its own.

What clearing history does not cover:

- **Only our history file.** "Clear history" deletes visits from `history.jsonl`; it does not
  touch Chromium's back/forward lists of open tabs, its cache, cookies or other site data.
- **Copies of the files.** An address in `session.json.bak` or a removed bookmark in
  `bookmarks.json.copy` stays until newer copies replace it or you delete the file. There are no
  copies of a session that could be read, so closed tabs are not kept. A crash while a file is written can
  leave its unfinished `.tmp` file until the next write; one right after a space was deleted can leave its
  bookmarks in the copies until they are replaced.
- **The site data of a space whose folder id could not be read.** The space gets a new, empty folder; the
  old `space-<id>/` stays.
- **Visits of a space that no longer exists stay until the 90-day prune.** This happens when a
  corrupt `session.json` is reset to the default state (the old file is kept as
  `session.json.bak`, so its space ids may come back), or when writing the file failed while a
  space was deleted. They are not shown (search is per space) and are not dropped at startup,
  so a session restored from the backup finds its history again.
- **Memory-only mode.** If `history.jsonl` cannot be read at startup (permissions, I/O), the
  file is left unchanged and that run records in memory only: clearing then deletes the visits
  from memory, not from the file.

## Requests attributed in #95

The sandbox's agent proxy logs refused connections for the whole session, and other agents
ran browsers at the same time. Requests are attributed to our browser only through its own
per-process network log (`--log-net-log`), never through the proxy log alone.

| Seen in the proxy log | Our browser's own network log (fresh profile, current `main`, 2026-12-18) | Verdict |
|---|---|---|
| `dl.google.com` (4) and `edgedl.me.gvt1.com` (2), once in the #19 spike with React DevTools loaded | three runs of the `single` example with React DevTools (`--load-extension`, `react.html`), 90 s each: only loopback hosts | not ours: the same hosts showed up in the proxy log of this session while none of our browsers was running. With #92 `--load-extension` is stripped anyway; component downloads stay off through `--disable-component-update` |
| `clients2.google.com` and `addons.mozilla.org` during the #88 measurement (`scripts/measure.py`, 20 tabs) | `scripts/measure.py --tabs 20 --settle 60` (cold and warm start) with a network log per start: only loopback hosts | not ours (`addons.mozilla.org` is nothing Chromium contacts) |
| | `scripts/check_network.py --idle 150` (typing, then idle): `OK: only loopback hosts in the network log` | |

The measurements used a debug build. The release build uses the same CEF and the same
`apply_switches`; it was not measured separately.

## Sources

Chromium (BSD-3-Clause) and ungoogled-chromium (BSD-3-Clause; its `docs/flags.md`,
`patches/extra/inox-patchset/0006-modify-default-prefs.patch` and
`patches/extra/ungoogled-chromium/default-webrtc-ip-handling-policy.patch`) were read as
reference. No code was copied; see `THIRD_PARTY_NOTICES.md`.
