# 0004 – Extensions: CEF's built-in support now, a patched CEF for password managers next

- **Date:** 2026-12-18
- **Status:** accepted (owner, 2026-12-18, issue #19)
- **Deciders:** Jakob (owner decision on #19: "We need extensions and password managers."); spike and write-up with Claude Code

## Context

Web developers want React/Vue/Redux DevTools and password managers (Bitwarden, 1Password) (#19).
M1 has no extensions (`IDEA.md`, design doc). We render every page off-screen, and CEF always
uses the Alloy runtime style for off-screen browsers (`include/internal/cef_types_runtime.h`).
CEF 158's headers have no `CefExtension` and no `CefRequestContext::LoadExtension`, so there is
no API to install an extension at runtime. Chromium's own `--load-extension=<dir>` switch is
still in `libcef.so`. The spike below tested what that switch does in our webview.

## Spike (2026-12-18, CEF 158.0.7 / Chromium 158.0.8127.108, Linux, Xvfb)

Setup: the `single` webview example (`crates/webview/examples/single.rs`, unchanged; it passes
its command line on to CEF), a fresh profile, and `--load-extension=<unpacked dir>`. Test page
and probe extension: `spikes/extensions/` (`run.sh` repeats the run). Extensions tested:
`spikes/extensions/probe` (ours, MV3), React Developer Tools built from `facebook/react@9b68ed6`
(because the project publishes no release archive), and Bitwarden `dist-chrome-2026.9.3.zip` from the `browser-v2026.9.3` GitHub
release (sha256 `7185bad74d44b1d7e81b3dc9858a206bf9debff272d7e5bfc7f56a4b9d942ca0`). Downloads stayed in `/tmp`; none are committed.

The React check is reproducible without a CDN or the Web Store:
`spikes/extensions/react/build.sh <facebook/react checkout>` builds React
(`yarn build-for-devtools-prod`) and the extension (`yarn build:chrome`). It also bundles
`react/app.js` (`App > Counter`) against that local React build into `testpage/react-app.js`,
which `testpage/react.html` loads. Then:
`run.sh <checkout>/packages/react-devtools-extensions/chrome/build/unpacked react.html`.

To test an extension page as a top-level page, one line of `crates/webview/src/policy.rs`
(`top_level_allowed`) was changed locally. It was reverted and is not committed; the Trust rules
below forbid this:

```diff
-        "http" | "https" => url.host_str().is_some_and(|h| !h.is_empty()),
+        "http" | "https" | "chrome-extension" => url.host_str().is_some_and(|h| !h.is_empty()),
```

| What | Result |
|---|---|
| Load an unpacked MV3 extension with `--load-extension` | works. It is registered in the profile (location 8, command line); its service worker runs |
| Content scripts (isolated world and `"world": "MAIN"`) | work in our off-screen pages. React DevTools' hook is in the page (`renderers=1`) |
| `chrome.storage`, `alarms`, `contextMenus.create`, `action.setBadgeText`, `runtime.sendMessage` | work |
| `chrome.scripting.executeScript` with `sender.tab.id` | works |
| `chrome.tabs.query({})`, `chrome.windows.getAll()` | **0**. Our off-screen browsers are not tabs to Chromium. Only `sender.tab` knows them |
| `chrome.tabs.create` | fails: "No current window" |
| `chrome.action.openPopup()` without a Chrome window | fails: "Could not find an active browser window" |
| **`chrome.windows.create({url})`** | **opens a native Chrome-style browser window with Chrome's own toolbar, address bar and extensions menu, outside our chrome.** `openPopup` then works in it. A Chrome-style window does not get the client that applies our navigation and popup rules or the shield (we did not measure blocking in it) |
| DevTools (F12) with an extension's `devtools_page` | works. Probe panel created; React DevTools adds Components, Profiler and Suspense, and Components shows the tree `App > Counter` |
| Extension pages (`chrome-extension://<id>/popup.html`) in an off-screen browser | render, with working `chrome.*` APIs. For this test we had to relax the top-level scheme rule (the patch above); the Bitwarden popup shows its start screen |
| Bitwarden service worker | starts and writes its storage. At startup it contacted `api.bitwarden.com` (the sandbox proxy blocked it). Log-in and autofill were not tested: no account and no network |
| Requests nobody asked for | one React DevTools run also showed 4 requests to `dl.google.com` and 2 to `edgedl.me.gvt1.com` (blocked by the sandbox proxy). The next run did not repeat them, and a run without extensions did not show them. The proxy log covers the whole session, and other agents ran browsers at the same time, so these requests are **not** attributed to extensions. Attributing them needs a net log per process (#95) |
| Does the shield see extension service-worker requests? | not measured. By code reading, no: the shield hooks only the `CefClient` of our own browsers (`crates/webview/src/page.rs`). Requests from a service worker have no browser and reach only a `CefRequestContextHandler::GetResourceRequestHandler`, which we did not implement then (since 2026-12-23 we do, `crates/webview/src/storage.rs`; extension workers are still not measured) |
| Component extensions in every profile (before and without `--load-extension`) | `pdf` and `glic_extension` (`admccjkmockfdflocgggjfgdacdodkdf`, Chromium's Gemini integration). This finding is separate from extensions; see #95 |

What this means for the two target extensions:

- **React DevTools:** was usable from the command line until #92 (the switch is now
  stripped). Content scripts and DevTools panels are the parts it needs. Its toolbar popup
  (the "this page uses React" icon) has nowhere to appear.
- **Bitwarden:** the vault UI renders and the service worker runs. Bitwarden, like most
  password managers, finds "the current tab" with `tabs.query({active: true})`, and that returns
  nothing for our tabs. So fill-from-popup and the keyboard shortcut cannot work. Inline autofill
  goes from a content script through `sender.tab`, so it may work, but it is not verified. There
  is no toolbar button to open the popup.

## Options

**A. CEF's built-in support, contained.** We keep CEF and use `--load-extension`, but only
for the extensions the browser chooses itself (the user cannot pass the switch). We contain
what escapes our chrome, and we draw an extension's popup as an off-screen extension page in a
GPUI popover. Cost: about 2–4 engineer-weeks for a developer-mode feature (load,
contain, a popup host, an idle-network test with extensions). Limits that stay:

- `tabs` and `windows` see none of our tabs. Extensions that need the active tab are broken:
  most password managers, tab managers, and popup actions on "this tab".
- There is no install from the Chrome Web Store and no updates. Extensions load unpacked from a
  directory, at startup only, and the user has to restart to add or remove one.
- Chromium can remove `--load-extension` (branded Chrome builds disabled it in 2025).

**A+. A patched CEF.** Variant of A: patch CEF so that off-screen browsers register as tabs
of a hidden Chrome browser object. This fixes `tabs`/`windows` for password managers. But a
patched CEF means building Chromium ourselves, with the same build infrastructure as B (below)
and a small patch set to rebase every 4 weeks. No one has measured this; it would be a spike of
its own.

**B. A Chromium fork (approach A in the design doc).** This gives the full extension system:
real tabs for `tabs`/`windows`, the toolbar, popups, install and updates of CRX packages, and
extension policies. Rough cost, from public numbers for Chromium builds and from what
ungoogled-chromium and Brave maintain; nothing here is measured by us:

- Infrastructure: a build machine with 32+ cores and more than 200 GB of SSD per platform, plus
  a build cache. A clean build takes hours, an incremental one minutes. CI for each platform is
  a recurring cost (hundreds to low thousands of euros a month).
- Setup: 1–2 engineer-months to bring up the fork with the ungoogled-chromium patches,
  branding, our hardening as patches and defaults, and packaging.
- The chrome: our GPUI chrome (`crates/chrome`) cannot be reused inside Chromium's windows.
  Either we rewrite it in Chromium Views (C++) or WebUI, about 3–6 engineer-months to match
  today's chrome, or we keep GPUI and embed the content, which is CEF again.
- What carries over from our Rust crates: `model` (Chromium builds Rust in-tree), `shield`
  (Brave ships the same `adblock` crate in its fork), and `hardening` (it becomes patches and
  default prefs).
- Ongoing work: a rebase every 4-week milestone and security releases within days, about
  0.5–1 person full time for good.
- MV2 is gone upstream, so "the real uBlock Origin" means carrying more patches, as Brave does.

**C. No extensions; built-in equivalents for the top needs.** React DevTools can run as the
standalone `react-devtools` app, which talks to the page over a local socket, so it needs no
browser support. A built-in password manager (encrypted store, autofill, import, sync) is a
large, security-critical product of its own. Of all the options, C does the most for privacy
and the least for compatibility: Vue/Redux DevTools and every password manager's own extension
stay out.

## Decision

Owner decision (2026-12-18): we need extensions **and** password managers.

- **Now: A.** We use CEF's built-in support, contained. It starts with DevTools extensions in
  developer mode (#11, #94).
- **Next: an A+ spike (#97).** Password managers are a near-term requirement for everyday users,
  not a developer-mode feature. The spike patches CEF so that our tabs and windows exist for the
  extension system: `chrome.tabs`, `chrome.windows` and `action.openPopup` must work for
  Bitwarden-class extensions. It measures the cost of building CEF ourselves and ends with a
  go/no-go.
- **Fallback: B.** We fork Chromium if A+ proves infeasible or too costly.

Trust rules that must hold before any extension loads. They extend `docs/contracts/bridge.md`;
the lead owns that file.

- **The browser decides which extensions load.** Strip `--load-extension` and
  `--disable-extensions-except` from the command line, as we already do for remote debugging
  (#92). No extension loads in any build we ship until #93 is verified by a test (done, see the
  end); then the app sets the switch itself, for the folders the user added.
- **An extension never gets a window that is not ours.** If CEF allows it, prevent creation;
  otherwise reject the window before it navigates. The CEF 158 headers have no hook that vetoes a
  window an extension creates. `GetDefaultClient` (`cef_browser_process_handler.h`) is called
  for windows created through Chrome UI. Its client must cancel every navigation in
  `OnBeforeBrowse` and close the browser in `OnAfterCreated`. A URL it was asked to open may
  become a tab only through the page-URL rule. This is untested, and the window may still appear
  briefly; #93 verifies it. The spike showed why this matters: `windows.create` opens a Chrome
  window that has neither our navigation client nor the shield.
- **`chrome-extension://` is never a top-level page from the web.** It loads only in browsers
  the chrome itself creates for an extension's popup, its DevTools panel or a tab the chrome
  opens for the extension's own page (owner decision 2026-12-19, #97: Bitwarden's "pop out").
  It never loads from page
  navigation, the address bar, `window.open`, links to web-accessible resources, or a window
  caught by the containment rule. For all other browsers, `top_level_allowed` keeps refusing the
  scheme.
- **Extension pages get no `Command`s and no bridge.** An extension never controls the chrome.
  It reaches web content only through Chromium's extension APIs. Its badge and popup are drawn by
  the chrome as plain data.
- **Extension requests are visible and blocked like page requests.** An extension's requests
  count as caused by the user only after the user installed it. Service-worker requests
  presumably bypass the shield today (see the spike table). Before extensions ship, the shield
  hooks them through a `CefRequestContextHandler`, and the idle network test runs with extensions
  loaded and covers their service-worker requests.

## Consequences

Developers get React/Vue/Redux DevTools in developer mode at a small cost. Everyday users get
password managers only after A+ (#97), or B if A+ fails. Both mean building Chromium ourselves:
build machines, CI, and a patch set to rebase every 4 weeks. Every extension can read and change
every page it has host permissions for. So the browser loads only extensions the user added, and
shows that power when the user adds one. Containing `windows.create` (#93) is required before
any extension loads. We have to watch for Chromium removing `--load-extension`, and test after
every CEF update.

Follow-ups: #92 (strip the extension switches), #93 (contain extension windows), #94 (developer
mode DevTools extensions, blocked by #11, #92, #93), #95 (the `glic_extension` component and the
unexplained Google requests), #97 (A+ spike: patched CEF for tabs, windows and popups, for
password managers).

## A+ spike (#97), 2026-12-19

**Status:** proposed; the owner decides go/no-go. Patch and notes: `spikes/password-manager/`.

### What was done, and what was not

Done on a 4-core, 15 GB RAM, 44 GB free-disk Linux container: read the extension sources of
Chromium 158.0.8127.108 and CEF branch 8127 (the branch of CEF 158), wrote a patch set and
checked that its Chromium part applies to those sources after CEF's own patches
(`patch -p0 --dry-run`).

Not done: building CEF, and so the Bitwarden log-in and autofill test. A CEF build needs a
Chromium checkout from `chromium.googlesource.com` (not reachable from the spike machine) and
120–150 GB of disk (more than the machine had). **The patch is uncompiled and untested.** No
build time below is measured by us.

### Why stock CEF 158 has no path

- `tabs.query` lists only Chrome `Browser` objects (`TabsQueryFunction::BuildTabList` walks
  `GetAllBrowserWindowInterfaces()`); "current window" comes from `WindowControllerList`.
  Off-screen browsers are always Alloy style, so they are in neither. No switch or feature flag
  changes this.
- CEF already has one hook: `ExtensionTabUtil::GetTabById` also finds Alloy browsers
  (`cef/patch/patches/chrome_browser_extensions.patch`, `cef::GetAlloyTabById`). That is why
  `sender.tab` and `scripting.executeScript` work (spike #19) while `tabs.query` returns 0.
- Chrome-style browsers are in `BrowserList`, but they cannot render off-screen, so we cannot
  draw them in our chrome.
- A shim cannot reach an unmodified extension's service worker. Rebuilding Bitwarden with a
  patched `tabs` wrapper would work for Bitwarden only (1Password is closed source).

### The patch set (A+)

The app owns one window; its off-screen browsers are that window's tabs. The app answers
through a new client handler, `CefExtensionTabsHandler` (`GetTabs`, `IsWindowFocused`,
`OnCreateTab`, `OnOpenPopup`), returned by `CefBrowserProcessHandler`.

| Part | Where | Size |
|---|---|---|
| Chromium hooks, all behind `BUILDFLAG(ENABLE_CEF)` and "the app set a handler" | `tabs_api.cc` (`BuildTabList` appends our tabs; `TabsCreateFunction::Run` asks the app), `windows_api.cc` (`WindowsCreateFunction::Run` asks the app and never opens a Chrome window), `extension_action_api.cc` (`ActionOpenPopupFunction::Run` asks the app), two headers | 1 patch file, 5 files, +105 lines. CEF already patches `tabs_api.cc` |
| CEF glue | new `libcef/browser/chrome/extensions/extension_tabs.{h,cc}`: one `WindowController` with a stub `ui::BaseWindow` in `WindowControllerList` (makes `windows.getAll/getCurrent/getLastFocused` and "current window" work), tab and window values, popup URL and `activeTab` grant | ~480 lines, new files only |
| CEF public API | new `include/cef_extension_tabs_handler.h`; 4 methods on `CefBrowserProcessHandler`, `CefBrowserHost` (tab activated, window focus) and `CefRequestContext` (dispatch an extension command such as Bitwarden's `autofill_login`); C API generated by CEF's translator | ~100 lines written, the rest generated |
| Our app | regenerated `cef` crate bindings; the handler in `crates/webview`; the popup as a GPUI popover with an off-screen browser only the chrome creates | not written |

Still open in the patch: `tabs.update({active})`, `tabs.remove`, the `tabs.on*` and
`windows.onFocusChanged` events (sketched in `extension_tabs.cc`), title matching in
`tabs.query`. Keyboard shortcuts stay in our chrome: it reads the extension's `commands` and
calls `OnOpenPopup` or `DispatchExtensionCommand`.

Trust rules of this decision: no Chrome-style window (`windows.create` goes to the app, which
may refuse); `chrome-extension://` only in browsers the chrome creates (the popup, and since the
owner decision of 2026-12-19 a tab for the extension's own page, such as Bitwarden's "pop out":
`tabs.create` only asks the app, the chrome opens the tab in the active space, and the only
`chrome-extension://` URL accepted is one of the calling extension, never another extension's;
any other URL from `tabs.create` must be `http:`, `https:` or `about:blank`, as for
page-supplied URLs in `bridge.md`); no `Command`s for
extensions (the handler gives the app data, not control). The `GetDefaultClient` containment
(#93) stays as a second line for windows created elsewhere.

### Cost

Sourced estimates (CEF's own docs on branch 8127, not measured by us):

- `docs/master_build_quick_start.md`: at least 16 GB RAM (32 GB+ recommended), 150 GB free disk
  for a Debug build (120 GB on one platform), about 4 hours for checkout and build on a 16-thread,
  2.4 GHz machine with SSD and 100 Mbit/s.
- `docs/automated_build_setup.md` (build bots): at least 16 GB RAM and 200 GB disk.
- Incremental build after a change to our files: not in CEF's docs and not measured; expect a
  recompile of the touched files plus the `libcef.so` link.

What we would rebase: our 1 Chromium patch (105 lines, in files CEF already patches) and the
glue against Chromium's extension API changes. CEF itself rebases its 119 patch files (15,514
lines) every milestone, and we start from its branch. For comparison, B rebases all of
Chromium's changes against our fork ourselves.

CI (rough estimate, to check against real prices): one Linux build machine with 32+ threads,
64 GB RAM and 300 GB SSD, kept warm with a build cache; a release build for every CEF update
(about every 4 weeks, plus security updates in between) and per platform. Rough order:
hundreds of euros a month for Linux, Windows and macOS each, about the low end of B's range
because the patch set is tiny and the chrome stays GPUI.

### Recommendation: go A+, with a first build gate

A+ is a small, contained patch on top of CEF (one Chromium patch, new CEF files, one client
handler), keeps our GPUI chrome and Rust crates, and keeps the Trust rules. B costs months
before it is at today's state. The cheaper paths do not exist (stock CEF) or do not scale
(patched Bitwarden).

First real step, on a machine with 32 threads, 64 GB RAM and 300 GB SSD that can reach
`chromium.googlesource.com`: check out CEF branch 8127 with `automate-git.py`, build stock
CEF once (measure clean time), add the patch set, build again (measure incremental time),
then run `spikes/extensions/probe` and Bitwarden `dist-chrome-*.zip` against a Vaultwarden on
127.0.0.1 in the `single` example. Go to the app integration only if `tabs.query({active:
true, currentWindow: true})` returns our tab and Bitwarden fills from its popup. If the
patch grows past a few hundred lines of Chromium changes, re-decide against B.

## Developer mode extensions built (#93, #94), 2026-12-28

Part A is in the browser: the user adds unpacked extensions in Developer mode, and they load at the next
start. Checked first, because everything depends on one switch:

- **The switch stays in Chromium for now.** `--load-extension` was removed only from builds with Google's
  branding (`#if BUILDFLAG(GOOGLE_CHROME_BRANDING)` in `chrome/browser/extensions/extension_service.cc`).
  That code is the same in 158.0.8127.108 and 160.0.8195.19, and the switch is still in `main`
  (2026-12-28). Google
  [announced](https://groups.google.com/a/chromium.org/g/chromium-extensions/c/1-g8EFx2BBY/m/S0ET5wPjCAAJ)
  that other builds keep it.
- **It works with Chromium 160.** Our binary, built for CEF 158, also runs with the `libcef.so` of CEF
  160.1.0 beta (CEF's versioned API; `LD_LIBRARY_PATH`). `scripts/check_extensions.py` passes with both, and
  React, Vue and Redux DevTools, each built from source, show their panels with data.
- **Windows (#93).** `GetDefaultClient` gets every window an extension asks for: `windows.create` of any
  type, `openOptionsPage`, `identity.launchWebAuthFlow`. Each is closed before it loads anything, but it
  is on the screen for 10 to 30 ms. #93 also wanted its address to open as a tab. That was built and taken
  out: the same client gets every window Chromium opens, so a site could use it to open a tab in another
  space, and no DevTools extension needs it. Not contained: dialogs of Chromium's own, which are no browser windows. An
  extension with the `desktopCapture` permission can show the screen picker; one with optional
  permissions can ask for them after a click.
- **Shield.** It blocks an extension's requests, from its service worker (measured; the table above left it
  open) and from its DevTools page and panels, which needed a handler of their own.

If Chromium drops the switch, the check fails after the CEF update and extensions need A+ (#97).
