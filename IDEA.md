# IDEA

The product scope on one page. Fill it in together at the start, before `/project-init`
(superpowers `brainstorming` helps); update it when the scope changes. Keep answers short.

## Product

- **Pitch in one sentence:** A browser that is secure and private by default — Chromium compatibility and full DevTools, ad blocking built in, no AI, no crypto, no telemetry — and as beautiful as Arc and Zen.
- **First milestone and date:** M1, a runnable Linux build (see `docs/superpowers/specs/2026-12-14-browser-m1-design.md`): in `main`. Next is the first public Linux beta; its scope and release steps are in issue #120.
- **Who decides scope?** Jakob (founder).
- **Language of the user interface:** English for M1; German later (open).

## Problem

- **Who has the problem?** Web developers and privacy-minded power users on desktop first; everyday users who want a calm, beautiful browser without ads, AI or tracking right after them.
- **What is the problem, in one sentence?** Every Chromium browser that respects privacy either bundles AI and crypto (Brave) or looks and feels dated; the beautiful ones (Arc, Zen) are not Chromium with full DevTools and strong defaults.
- **How do they deal with it today?** Brave with features switched off, ungoogled-chromium with uBlock Origin, or Zen/LibreWolf and accept Firefox DevTools.

## First user journey

What can a user do with the first release? Write it as 3–6 steps someone can watch.

1. Start the browser: no network request happens until they type something.
2. Press Ctrl+T, type a site or a search, land on it with ads and trackers blocked (counter in the sidebar).
3. Open DevTools with F12 and inspect the page with the full Chromium DevTools.
4. Create a second space with its own colour, drag a tab there, pin it.
5. Put two tabs side by side in split view; toggle compact mode.
6. Restart: spaces, pins and tabs are back.

## Success

- **What must work in the first release?** The six steps of the user journey on Linux.
- **How do we know it worked?** Zero outbound requests at idle (logged); ads blocked on a test page that shows them in stock Chromium; DevTools open.

## Deliberately later

Things we will not build for the first milestone, even if they are tempting.

- Extensions other than for DevTools (#97), password managers (#97), auto-update (#17). Sync and accounts: not planned (decision 0009).
- macOS (#18) and Windows (#152) builds.
- Own Chromium fork (approach A) or own engine.
- Any AI or crypto feature — ever.

## Assumptions to check

Untested beliefs the first milestone depends on. Check the riskiest first.

| Assumption | How we check it | Status |
|---|---|---|
| CEF windowed + several browser views per window can host a sidebar UI and content side by side on Linux | app spike (#6, decision 0001) | confirmed; superseded by the native Rust chrome |
| A native Rust UI can draw web content from CEF off-screen rendering at 60 fps with overlays on top | toolkit spike (#25, decision 0002) | confirmed on Linux with GPUI, Slint, Freya and Iced (software rendering); macOS and the GPU zero-copy path open |
| GPUI stays usable for a browser chrome despite being pre-1.0 | first chrome issue (#5) | confirmed on Linux: the whole chrome is built on it; frame rate on real hardware not measured |
| `adblock` crate can check every request fast enough in CEF's IO thread | `cargo test --release -p suvo-shield -- --ignored --nocapture` with the full lists | confirmed: about 7 µs per check with the five lists (2026-12-23) |
| CEF with our switches makes no request at idle | `scripts/check_network.py` | confirmed; checked with CEF 158.0.7, repeat after every CEF update |
| CEF exposes full Chromium DevTools (ShowDevTools) | F12 in the app | confirmed |

## Shared contracts and owners

Agree on these before splitting work. One owner per shared file.

| Contract / shared file | Owner | Where it is defined |
|---|---|---|
| Chrome ↔ app ↔ web content contract and Trust rules | lead (Jakob) | `docs/contracts/bridge.md` |
| Tab/space data model | lead (Jakob) | `crates/model` + `docs/contracts/bridge.md` |
| `Cargo.lock`, `Cargo.toml` (workspace) | lead (Jakob) | repo root |
| Filter-list fetch script and samples | shield lane | `data/README.md` |
| Release packaging | lead (Jakob) | `scripts/release.sh`, `scripts/package.sh`, decision 0008 |
| Design system and default theme | chrome lane | `design-system/browser/MASTER.md`, `crates/chrome` |
