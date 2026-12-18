# 0004 – Extensions: CEF's built-in support, contained, before a Chromium fork

- **Date:** 2026-12-18
- **Status:** proposed (the owner decides on #19)
- **Deciders:** Jakob (owner); spike and write-up with Claude Code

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
(`yarn build-for-devtools-prod`, `yarn build:chrome`, because the project publishes no
release archive), and Bitwarden `dist-chrome-2026.9.3.zip` from the `browser-v2026.9.3` GitHub
release (sha256 `7185bad74d44b1d7e81b3dc9858a206bf9debff272d7e5bfc7f56a4b9d942ca0`). Downloads stayed in `/tmp`; none are committed.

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
| Extension pages (`chrome-extension://<id>/popup.html`) in an off-screen browser | render, with working `chrome.*` APIs. We had to relax the top-level scheme rule for this test (local only, reverted); the Bitwarden popup shows its start screen |
| Bitwarden service worker | starts and writes its storage. At startup it contacted `api.bitwarden.com` (the sandbox proxy blocked it). Log-in and autofill were not tested: no account and no network |
| Requests nobody asked for | one React DevTools run also showed 4 requests to `dl.google.com` and 2 to `edgedl.me.gvt1.com` (blocked by the sandbox proxy). The next run did not repeat them, and a run without extensions did not show them. Cause unknown |
| Component extensions in every profile (before and without `--load-extension`) | `pdf` and `glic_extension` (`admccjkmockfdflocgggjfgdacdodkdf`, Chromium's Gemini integration). This finding is separate from extensions; see #95 |

What this means for the two target extensions:

- **React DevTools:** usable today from the command line. Content scripts and DevTools panels
  are the parts it needs. Its toolbar popup (the "this page uses React" icon) has nowhere to appear.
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

Recommendation (proposed, the owner decides): **A, behind developer mode (#11).** It is cheap,
it is verified for the developer use case that comes first (DevTools extensions), and it keeps
B open. Users choose the extensions; the browser contains them. Password managers are not solved
by A: do not promise them. Decide between A+ and B for them when there are users and build
servers, as the design doc already plans for B.

Trust rules that must hold before any extension loads (they extend `docs/contracts/bridge.md`;
the lead owns that file):
- The browser decides which extensions load. Strip `--load-extension` and
  `--disable-extensions-except` from the command line, as we already do for remote debugging.
- An extension never opens a window or a UI that is not ours. Chrome-style windows an extension
  creates are closed and become tabs under the page-URL rule (`GetDefaultClient` in
  `cef_browser_process_handler.h` is the hook; not tested).
- An extension never controls the chrome. It reaches web content only through Chromium's
  extension APIs, never through our `Command`s. Its badge and popup are drawn by the chrome as
  plain data.
- Extension requests count as requests the user caused only after the user installed the
  extension. The idle network test must also run with extensions loaded.

## Consequences

Developers get React/Vue/Redux DevTools in developer mode at a small cost. Everyday users see no
change. Every extension can read and change every page it has host permissions for, so the
browser keeps extensions off by default and shows that power when the user adds one. Containing
`windows.create` is required: without it, any extension can open an unhardened Chrome window.
We have to watch for Chromium removing `--load-extension`, and test after every CEF update. If
password managers become the top request, we need A+ or B, and both mean building Chromium
ourselves.

Follow-ups: #92 (strip the extension switches), #93 (contain extension windows), #94 (developer
mode DevTools extensions, blocked by #11, #92, #93), #95 (the `glic_extension` component and the
unexplained Google requests).
