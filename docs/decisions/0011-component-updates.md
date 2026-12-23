# 0011 – Component updates only for what the user opted in to, and a build-age notice

- **Date:** 2026-12-23
- **Status:** proposed (issues #29 and #103; the owner confirms in the PR review)
- **Deciders:** Jakob (scope: #29, 2026-12-19, and #103, 2026-12-18); spike and write-up by Claude Code

## Context

With the component updater off, the CRLSet, the Certificate Transparency log list, key pins and
the root store are as old as the build. With it on (protected content, decision 0005) Chromium
updated all 20 components it registers, not only the one the user asked for. Decision 0005
missed that CEF has an API for this: `CefComponentUpdater::Update(component_id)`
(`cef_component_updater.h`, since CEF 146).

Spike (CEF 158.0.7, Linux x86-64, `--log-net-log` with `Everything`, 2026-12-23):

- `Update(id)` sends one update check that names this id only
  (`CrxUpdateService::OnDemandUpdateInternal`), then downloads this component only.
- Chromium's own check names every component. `--component-updater=initial-delay=<seconds>` sets
  when it first runs; with ten years it never does. Control run with 12 s: the check came at 12 s
  and named all 20.
- One component still asked by itself at every start: the manifest of Google's on-device AI models
  (`ceofaddefefcbblgcgnibnonglccbfja`). No feature turns it off, not even
  `OptimizationGuideModelExecution`, which we disable: `ManifestMonitor` registers it in its
  constructor and requests it at once. `--optimization-guide-manifest-override` replaces that code
  by one that reads a local file; without a value there is no file, no request and no model.
- With both switches and no `Update` call the network log stays empty for 85 s.

## Decision

1. **Two opt-ins, both off by default:** protected content fetches Widevine and the CRLSet;
   security updates fetch the CRLSet and PKI metadata (CT log list, key pins, Chrome Root Store:
   one component). Without either, `--disable-component-update` stays, as before.
2. **We ask, Chromium installs.** With an opt-in the updater runs with the two switches above and
   `disable-pings` (no install reports to Google). `crates/webview/src/components.rs` calls
   `Update` for each wanted id one minute after the start and every five hours, Chromium's own
   rhythm. Checking signatures and installing stays Chromium's job.
3. **Build-age notice:** when the Chromium in the build is more than 60 days old, the sidebar says
   so until the user dismisses it, once per run. It compares Chromium's release date with the
   clock, at the start and once a day, never over the network. Not the date Kivo was built: the
   70-day limit counts from Chromium's build, and a rebuild with the same CEF is no fresher. A test
   fails after a CEF update until the date is changed too.
4. **The security switch lives in the command bar** until the onboarding and settings page (#11)
   exist.

## Consequences

- The update check names only what the user allowed; the other 18 or so components stay as built.
- Each check also tells Google about the computer (kernel, CPU, RAM) and when it first and last
  asked. `docs/privacy.md`, "Component updates" has the full list.
- Turning an opt-in off stops its requests at once. Turning the first one on needs a restart: the
  switches are read once. With security updates off again, the built-in (older) data is used:
  Chromium does not register components then, so it does not load the downloaded ones.
- Both switches are debugging aids in Chromium's source and can change with any CEF update. **Every
  CEF update must repeat the measurement in `docs/privacy.md`, "Component updates".** The network
  check in CI covers the default (no opt-in) only.
- Tested with the real downloads: the three components install, and Widevine loads after a restart
  (VP9). This CEF build has no H.264 and no AAC, which most streaming services need; that is a
  separate question about the CEF build.
- Not chosen: our own update request and CRX3 verification in Rust (path C in decision 0005), more
  security-critical code for the same result; a CEF patch, a Chromium build of our own for one list.
