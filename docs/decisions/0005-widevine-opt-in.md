# 0005 – Widevine (protected content) as an opt-in through Chromium's component updater

- **Date:** 2026-12-18
- **Status:** accepted (owner, 2026-12-18, #89 / PR #98): path A now, path B in parallel. Decision
  0011 narrows the component updater to Widevine and the CRLSet (#103); where this record says that
  every component updates, 0011 replaces it.
- **Deciders:** Jakob (founder, owner decision); spike and write-up by Claude Code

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

## Decision

**Owner decision (2026-12-18): path A now.** The CDM comes through Google's component updater,
only after the user's explicit opt-in, clearly labelled and switchable off; acceptable for a
Linux beta. **Path B** (shipping the CDM under our own Widevine licence) is prepared in parallel
by the founder (company, Widevine licence application, castLabs account) and is required before
Windows and macOS builds and before HD playback. While protected content is allowed, updates of
the other components are accepted for now; narrowing them to Widevine and the CRLSet is #103.

How path A works (#89):

1. Default unchanged: no CDM, `--disable-component-update`, zero background requests.
2. When a page asks for `com.widevine.*`, the chrome asks "Play protected content on
   <origin>?" (Allow / Not now): at most once per page load, never once allowed, never again
   for an origin answered "Not now" until the browser restarts. The prompt is not modal; its
   buttons ignore clicks until it has been on screen, unmoved, for 750 ms, counted again
   whenever the window comes back (a page chooses when it appears and could time it under the
   user's click). Enter and Space count only on a button that took focus after those 750 ms,
   since a click the delay ignored still focuses the button it hit.
3. The signal is the only renderer-to-browser message the app accepts (rules in
   `docs/contracts/bridge.md`, Trust): while protected content is not allowed, renderers replace
   `Navigator.prototype.requestMediaKeySystemAccess` in main frames, before page scripts run,
   by a `Proxy` of itself; the first Widevine request per context sends one argument-free
   process message. The browser reads only the message name, only from the browser's current
   main frame, once per page load, and takes the origin from CEF's frame URL. The page's request
   runs unchanged and fails as before. From the next start after Allow, child processes get a
   switch and renderers install nothing; renderers already running keep the wrapper until then.
4. Allow stores `protectedContent: true` in the profile's session file; at the next start the
   app leaves out `--disable-component-update`, so Chromium's own updater downloads, verifies
   (CRX3 signature, hash from the update response) and installs the CDM.
5. Turning it off (command bar) restores `--disable-component-update` and deletes
   `WidevineCdm/` before CEF starts, at the next start.

## Consequences

- Users who allow it get Chromium's normal component updates for **every** component, not
  only Widevine: an update check to Google every few hours naming 19 component ids and
  versions, plus downloads from Google's CDN. That also refreshes the CRLSet and PKI metadata,
  which is a security plus, but it is no longer "no request the user did not cause" for those
  users. The prompt says so.
- Two restarts may be needed: one to start the updater after Allow, one to load the CDM it
  downloaded (Linux zygote preload). Confirmed on 2026-12-23: `com.widevine.alpha` works after the
  second restart, for VP9 only (this CEF build has no H.264 and no AAC).
- Fingerprinting: while protected content is off, every site can tell that
  `requestMediaKeySystemAccess` is wrapped (a proxy's `toString()` names no function, a
  reference saved before is not `===` to it): one more bit that sets our users apart from stock
  Chromium. From the next start after Allow nothing is wrapped (until then running renderers
  keep the wrapper). Accepted for the beta; a
  Chromium-side hook (path B build or a CEF patch) would remove it.
- Playback quality: Netflix on Linux is limited to 720p even with a licence (owner's note), so
  path A on Linux is never an HD path; HD needs path B on Windows/macOS.
- The prompt and the renderer message are in the Trust rules of `docs/contracts/bridge.md`.
- Known limit: CEF does not order the renderer's process message against `on_load_start` of the
  next document. A request right at the start of a new document can count under the previous
  page load (so it may not prompt, or a fast same-frame navigation may prompt once more), and
  the main frame's URL read on arrival can still be the previous page's for a moment, so the
  prompt could name the previous origin. Allow is not per origin and the prompt closes when the
  tab's address changes, so the effect is a wrong label or a missed prompt, never content
  allowed for a page the user did not see. Deriving the load from the frame and its URL would
  remove it; not done for the beta.

## Legal background (for the founder; path A accepted for the Linux beta)

- **Path A: the user's browser downloads Google's CDM through Google's own component
  updater.** We never redistribute the CDM. Google's terms for the component and for
  Widevine-licensed playback are Google's; whether streaming services accept license requests
  from a browser without its own Widevine agreement (VMP) is open. Browsers that ship Widevine
  (Chrome, Brave, Vivaldi, Opera) do so, as far as their public statements go, under agreements
  with Google.
- **Path B: shipping the CDM next to the binary** needs a Widevine distribution licence from
  Google (and on Windows/macOS VMP signing of the browser, which castLabs ECS offers for
  Chromium builds). Being prepared by the founder (#21).

## Next steps

- Verify on a machine with network access: Allow, restart, wait for the download, restart,
  play a Widevine test stream (e.g. the Shaka Player demo); record the hosts again.
- #103: limit the component updater to Widevine and the CRLSet. Path C is one way: our own
  one-off Omaha request for only the Widevine app id,
  download, CRX3 verification, unpack and hint file, in Rust, on Allow; no periodic checks for
  other components. Needs CRX3 verification code and a decision on update cadence.
- Path B / Windows and macOS: CEF build with VMP signing or castLabs ECS once #17, #18 and the
  licence exist.
