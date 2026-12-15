# Browser M1 — design

Status: approved by the founder in chat on 2026-12-14 ("just build it"); the engine choice
(approach B) and everything marked *our call* were decided by the agent and can be changed.
Revised 2026-12-15: the browser chrome is native Rust (GPUI), not a Svelte page
(founder decision; toolkit spike in `docs/decisions/0002-rust-ui-toolkit.md`). Until #7
lands, `app/` still runs the Svelte spike of decision 0001.

## Intent

A desktop web browser for people who want Chromium's compatibility and its full DevTools, but
none of the AI, crypto, rewards or telemetry that Brave and Chrome ship, and who do not want
"a Firefox re-skin" (LibreWolf). It must look and feel as good as Arc and Zen: vertical tabs,
spaces, a calm floating content card, a keyboard-first command bar. Everything we write
ourselves is Rust, the browser chrome included.

## Goals (M1: a runnable Linux build)

1. Open any website with full Chromium compatibility and open Chromium DevTools for it (F12,
   Ctrl+Shift+I).
2. Block ads and trackers by default with uBlock-Origin-grade filter lists (EasyList,
   EasyPrivacy, uBO filters) — network blocking and cosmetic filtering.
3. Make no network request the user did not cause: no telemetry, no crash upload, no Google
   services, no background component updates, no safe-browsing pings, no DNS prefetch, no
   search suggestions. Filter lists are bundled with the build; M1 has no runtime list updates.
4. Browser chrome in the Arc/Zen style: vertical tab sidebar, spaces (each with its own colour),
   pinned tabs, a compact mode (sidebar hides, appears on hover), a command bar (Ctrl+L/Ctrl+T)
   for URLs, search and commands, and split view (two tabs side by side).
5. Tabs, spaces and pins survive a restart (session file on disk).

## Non-goals (M1)

- Extensions (and therefore the real uBlock Origin extension), sync, accounts, password manager,
  auto-update, Windows/macOS builds, own rendering engine.

## Anti-goals (failure even if it works)

- Any AI feature, crypto wallet, rewards, sponsored tiles or default telemetry.
- An outbound request at startup or idle that the user did not trigger.
- Copying another browser's name, logo, icons or artwork. We borrow interaction *patterns*
  (vertical tabs, spaces, compact mode), not their identity.

## Constraints

- Rust stable, pinned in `rust-toolchain.toml` (GPUI follows the latest stable, so the pin moves
  to 1.100 with the first GPUI code), Linux x86-64 first, macOS next.
- Chromium comes from CEF (Chromium Embedded Framework) binaries, via the `cef` crate
  (tauri-apps/cef-rs, Apache-2.0/MIT), downloaded from `cef-builds.spotifycdn.com`.
- Ad blocking uses Brave's `adblock` crate (MPL-2.0). We do **not** copy uBlock Origin code
  (GPL-3.0); we use the same public filter lists, whose licenses are recorded in
  `data/README.md`.
- Reverse engineering of closed-source browsers is out: we study open-source code only
  (Chromium, ungoogled-chromium, Brave, Zen, Servo) and record what we borrowed in
  `THIRD_PARTY_NOTICES.md`.
- Tests never call the network; filter-list tests use committed samples in `data/sample/`.

## Approaches considered

| | Approach | Trade-off | Decision |
|---|---|---|---|
| A | Fork Chromium (Brave model) with ungoogled-chromium patches and Rust components | full control, real uBO (MV2); ~100 GB builds, rebase every 4 weeks, mostly C++ | later, once there are users and build servers |
| **B** | **Own Rust browser, Chromium embedded via CEF** | **fast builds, our code is Rust, full DevTools; limited extension support, less control inside Chromium** | **chosen for M1** |
| C | Own engine (Servo) | pure Rust; poor site compatibility, rudimentary DevTools | rejected for now |

The Rust crates of B (shield, hardening, model, chrome) are engine-independent so they move to A
later.

### Browser chrome UI

| | Approach | Trade-off | Decision |
|---|---|---|---|
| 1 | Web UI (Svelte) in a second CEF view | fast to style; a second language, a JSON bridge a page could target, overlays cannot cover the native content view | dropped 2026-12-15 |
| **2** | **Native Rust UI on GPUI, web content drawn into it via CEF off-screen rendering** | **one language, overlays and blur over web content, lowest CPU in the spike; GPUI is pre-1.0 and follows latest stable Rust** | **chosen** |
| 3 | Slint / Iced / Freya | measured in the spike (decision 0002); Slint is the runner-up (UI in its own DSL, licence terms) | runner-up / rejected |
| 4 | Own toolkit from winit + wgpu + parley + taffy + AccessKit | full control; many months before a usable browser | later, only if GPUI stops fitting |

GPUI only provides window, drawing, text and input. Every component the user sees (sidebar,
tab rows, command bar, cards, menus, animations) and the theme system are ours, in
`crates/chrome`. GPUI is Apache-2.0, so we can vendor or fork it if upstream churn costs more
than following it.

## Architecture

```text
crates/model      tabs, spaces, pins, split view, session (serde JSON)     pure logic
crates/shield     ad/tracker blocking on top of `adblock`                  pure logic
crates/hardening  Chromium switches + prefs that enforce "no own requests" pure data
crates/chrome     browser chrome UI on GPUI: components, theme files       UI
crates/webview    CEF off-screen browsers as a GPUI element                UI ↔ engine
app/              the binary: GPUI app + CEF startup, wiring               integration
```

- **app** starts CEF (with the `hardening` switches) and one GPUI window. The window is drawn
  by `crates/chrome`; each visible tab (two in split view) is a `crates/webview` element inside
  the content card. CEF renders the page off-screen (`OnPaint`, later `OnAcceleratedPaint`
  zero-copy), the element draws the frame and forwards mouse, wheel, keyboard and IME to CEF.
  This is what lets the chrome draw rounded cards, shadows, blur and the command bar *over*
  web content.
- **Contract** between chrome, app and web content: direct Rust calls, no IPC and no JSON.
  The chrome turns user actions into `browser_model::Command`s; the app applies them with
  `State::apply` and executes the returned `Effect`s on the webviews; webview events (title,
  URL, favicon, loading, popups) flow back into the model. Defined in
  [`docs/contracts/bridge.md`](../../contracts/bridge.md).
- **Trust:** web pages never control the browser. There is no JavaScript-to-native bridge at
  all, page data is shown as plain text, reserved shortcuts reach the chrome first, and content
  views only navigate to `http:`, `https:` and `about:blank` (see the Trust section of the
  contract).
- **shield** hooks into CEF's resource request handler (block / allow per request) and injects
  cosmetic CSS on page load. The compiled engine is cached on disk for fast startup.
- **hardening** returns the list of command-line switches and preferences; `app` applies them
  and a test asserts the list contains each required switch.
- **model** is the single source of truth for tabs/spaces; `app` mutates it in response to
  chrome commands and webview events, and the chrome re-renders from it.

## Visual direction (*our call*)

Dark-first, calm, colour comes from the active space. The page sits in a floating rounded card
(8–10 px margin, 10 px radius, soft shadow) on a tinted background; the sidebar is part of
that background, not a separate panel. Compact mode hides the sidebar and gives the card the
full window. Command bar is a centred floating palette. Motion is short and interruptible
(spring or ease-out, 150–250 ms). Exact palette, type and spacing come from
`design-system/browser/MASTER.md` (created in #5), which every UI issue follows; its tokens become the default
theme file. Themes are data files (colours, radii, spacing, fonts, blur), not code and not CSS,
so users can change the look without being able to run anything.

## Left to the builder

Crate-internal APIs, the GPUI component structure, the CEF frame and input code, file
locations of profile data (default `$XDG_DATA_HOME/<app>/`), which filter lists ship by default beyond EasyList + EasyPrivacy.
