# 0004 – Widevine (protected content) as an opt-in through Chromium's component updater

- **Date:** 2026-12-18
- **Status:** proposed (draft from the #89 spike; the legal questions below are the founder's, #21)
- **Deciders:** Jakob (founder); spike and draft by Claude Code

## Context

Netflix, Spotify, Disney+ and most paid video need Encrypted Media Extensions with Google's
Widevine CDM. The browser ships no CDM and passes `--disable-component-update`, so today every
Widevine request fails with `NotSupportedError`. #21 asks for Widevine; #89 is the part that can
be done on Linux now, before the company, licences and release pipeline (#17, #18) exist.

Spike findings (CEF 158.0.7, `cef = "=158.1.1"`, Chromium 158.0.8127.108, Linux x86-64, minimal
distribution in `$CEF_PATH`):

- **The build supports Widevine, through the component updater only.** `libcef.so` contains
  `WidevineCdmComponentInstallerPolicy`, `RegisterWidevineCdmComponent`, the Linux hint file
  (`component_widevine_cdm_hint_file_linux.cc`, `latest-component-updated-widevine-cdm`) and
  "Widevine enabled but no library found". The distribution ships no CDM (no `WidevineCdm/`
  next to `libcef.so`), and CEF's public headers have no Widevine API (removed upstream years
  ago). No switch is needed to enable it (no `enable-widevine-cdm` in this build): it is on as
  soon as the component updater runs.
- **Measured:** without `--disable-component-update`, about one minute after start the updater
  sent one check to `update.googleapis.com` listing 19 components; Google answered with
  Widevine `4.10.3112.0` for `linux64` (app id `oimompecagnajdejgnnjijobebaeigek`) and updates
  for most other components (CRLSet, SSL error assistant, Subresource Filter rules, …), then
  tried the downloads from `edgedl.me.gvt1.com`, `redirector.gvt1.com`, `dl.google.com` and
  `www.google.com`. The agent proxy in our container refused those hosts, so **the CDM was not
  downloaded and playback was not tested.** Details and the host table: `docs/privacy.md`,
  "Protected content".
- The `ComponentUpdatesEnabled` policy pref does the opposite of what we want: it disables
  Widevine ("disabled by client") and leaves the CRLSet and Subresource Filter rules on.
- On Linux Chromium loads the CDM before the renderer sandbox starts (zygote), using the hint
  file the installer writes; a freshly downloaded CDM is used only after a restart (from the
  Chromium source; not verified here because nothing was downloaded).
- Pages give the browser no signal when EME fails for a missing CDM, and CEF has no EME hook
  (its headers mention neither Widevine nor CDMs; the protected-media-identifier permission is
  not requested on Linux, from the Chromium source).

## Decision (proposed)

1. Default unchanged: no CDM, `--disable-component-update`, zero background requests.
2. When a page asks for `com.widevine.*`, the chrome asks "Play protected content on
   <origin>?" (Allow / Not now), at most once per page load, never once allowed. The signal is
   the only renderer-to-browser message the app accepts: a wrapper around
   `Navigator.prototype.requestMediaKeySystemAccess`, installed in each new script context
   before page scripts run, sends one argument-free process message; the browser takes the
   origin from CEF's main frame URL. The page's request runs unchanged and fails as before.
3. Allow stores `protectedContent: true` in the profile's session file; at the next start the
   app leaves out `--disable-component-update`, so Chromium's own updater downloads, verifies
   (CRX3 signature, hash from the update response) and installs the CDM.
4. Turning it off (command bar) restores `--disable-component-update` and deletes
   `WidevineCdm/` before CEF starts, at the next start.

## Consequences

- Users who allow it get Chromium's normal component updates for **every** component, not
  only Widevine: an update check to Google every few hours naming 19 component ids and
  versions, plus downloads from Google's CDN. That also refreshes the CRLSet and PKI metadata,
  which is a security plus, but it is no longer "no request the user did not cause" for those
  users. The prompt says so.
- Two restarts may be needed: one to start the updater after Allow, one to load the CDM it
  downloaded (Linux zygote preload). To verify on a machine with network access.
- The prompt is a page-triggered chrome UI; the Trust rules in `docs/contracts/bridge.md` need
  a line for it (wording in the #89 PR; owner: lead).

## Open questions for the founder (not decided here)

- **Legal, path A (this PR): the user's browser downloads Google's CDM through Google's own
  component updater**, as Chromium, Brave and Vivaldi on Linux do. We never redistribute the
  CDM. Google's terms for the component and for Widevine-licensed playback are Google's; whether
  a browser from a company without a Widevine licence agreement may trigger this download, and
  whether streaming services accept its license requests (VMP), is unclear. Browsers that
  ship Widevine (Chrome, Brave, Vivaldi, Opera) do so, as far as their public statements go,
  under agreements with Google; to be checked by the founder, not by us.
- **Legal, path B: shipping the CDM next to the binary** needs a Widevine distribution licence
  from Google (and on Windows/macOS VMP signing of the browser, which castLabs ECS offers for
  Electron/Chromium builds). Not possible before the company and licence exist (#21).
- Is the full component updater acceptable for opted-in users, or should we build path C?

## Next steps

- Verify on a machine with network access: Allow, restart, wait for the download, restart,
  play a Widevine test stream (e.g. the Shaka Player demo); record the hosts again.
- Path C (smaller footprint): our own one-off Omaha request for only the Widevine app id,
  download, CRX3 verification, unpack and hint file, in Rust, on Allow; no periodic checks for
  other components. Needs CRX3 verification code and a decision on update cadence.
- Path B / Windows and macOS: CEF build with VMP signing or castLabs ECS once #17, #18 and the
  licence exist.
