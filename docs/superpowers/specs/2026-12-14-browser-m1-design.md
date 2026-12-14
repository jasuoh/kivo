# Browser M1 — design

Status: approved by the founder in chat on 2026-12-14 ("just build it"); the engine choice
(approach B) and everything marked *our call* were decided by the agent and can be changed.

## Intent

A desktop web browser for people who want Chromium's compatibility and its full DevTools, but
none of the AI, crypto, rewards or telemetry that Brave and Chrome ship, and who do not want
"a Firefox re-skin" (LibreWolf). It must look and feel as good as Arc and Zen: vertical tabs,
spaces, a calm floating content card, a keyboard-first command bar. Everything we write
ourselves is Rust (plus the UI layer of the browser chrome).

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

- Rust stable (1.97 in the dev container), Linux x86-64 first.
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

The Rust crates of B (shield, hardening, model) are engine-independent so they move to A later.

## Architecture

```text
crates/model      tabs, spaces, pins, split view, session (serde JSON)   pure logic
crates/shield     ad/tracker blocking on top of `adblock`                pure logic
crates/hardening  Chromium switches + prefs that enforce "no own requests" pure data
ui/               browser chrome (Svelte + TypeScript + Vite)            runs in a CEF view
app/              the binary: CEF window, content views, wiring          integration
```

- **app** creates one window with two kinds of CEF browser views: the *chrome view* (loads the
  built `ui/` bundle from disk via a custom `browser://` scheme, registered as standard,
  secure and CORS-enabled) and one *content view* per
  visible tab (two in split view). The content view is laid out inside the chrome's content
  card rectangle, which the UI reports over the bridge.
- **Bridge** between `ui/` and `app/`: JSON messages over CEF process messages. The message
  set is a shared contract in [`docs/contracts/bridge.md`](../../contracts/bridge.md); `ui/`
  ships a mock bridge so it can be developed and tested in any browser without CEF.
- **Trust:** only the chrome view may send bridge commands; content views can never load
  `browser://` (see the Trust section of the contract).
- **shield** hooks into CEF's resource request handler (block / allow per request) and injects
  cosmetic CSS on page load. The compiled engine is cached on disk for fast startup.
- **hardening** returns the list of command-line switches and preferences; `app` applies them
  and a test asserts the list contains each required switch.
- **model** is the single source of truth for tabs/spaces; `app` mutates it in response to
  bridge messages and CEF events and pushes the new state to the UI.

## Visual direction (*our call*)

Dark-first, calm, colour comes from the active space. The page sits in a floating rounded card
(8–10 px margin, 10 px radius, soft shadow) on a tinted background; the sidebar is part of
that background, not a separate panel. Compact mode hides the sidebar and gives the card the
full window. Command bar is a centred floating palette. Exact palette, type and spacing come
from `design-system/browser/MASTER.md` (made with `ui-ux-pro-max`), which every UI issue follows.

## Left to the builder

Crate-internal APIs, the CEF layout code, file locations of profile data (default
`$XDG_DATA_HOME/<app>/`), which filter lists ship by default beyond EasyList + EasyPrivacy.
