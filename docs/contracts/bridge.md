# Contract: browser chrome ↔ app ↔ web content

Shared contract, owner: the lead. Changes go through a PR that updates this file and the Rust
types in `crates/model` together.

Everything runs in one Rust process (plus CEF's own sub-processes). The chrome (`crates/chrome`),
the app (`app/`) and the webviews (`crates/webview`) talk through **direct Rust calls and
events**: no IPC, no JSON, no JavaScript. Serde stays on the model types only for the session
file.

## Trust

The chrome and the app are privileged; every web page is untrusted. **Web pages never control
the browser.** Therefore:

- **No JavaScript-to-native bridge.** The app registers no V8 extension, no message router
  (`cefQuery`) and no custom scheme handler, and ignores every process message that arrives
  from a renderer process. Nothing a page runs can produce a `Command`.
- **Page data is untrusted text.** URL, title, favicon, status and popup/permission requests
  come only from CEF handler callbacks. The chrome shows them as plain text (never parsed as
  markup or commands), caps title length, and decodes favicons with a size limit. The address
  shown is always the committed URL, never one the page chose.
- **The chrome sees input first.** Keys go to the chrome before the page. Reserved shortcuts
  (command bar, new/close/switch tab, DevTools, compact mode, Escape while a chrome overlay is
  open) are handled by the chrome and never forwarded, so a page cannot block or fake them.
- **Navigation is limited.** `Navigate` and `NewTab` accept only `http:`, `https:` and
  `about:blank`; any other input (including `file:`, `javascript:`, `data:`, `chrome:`,
  `devtools:`, `view-source:`) becomes a search (`browser_model::resolve_input`). The app
  cancels any content navigation to another scheme. DevTools open only through
  `OpenDevTools`, never by navigation.
- **Pages cannot open windows.** `window.open` and `target=_blank` become a `NewTab` in the
  model, and only after a user gesture; the page never gets a native window it can size or
  place. Fullscreen requests show a visible notice in the chrome.
- **Pages draw only inside their card.** A page's frame is clipped to its content rectangle;
  the chrome draws over the page (command bar, menus), never the other way round.

## State (model → chrome)

`browser_model::State` is the single source of truth: active space, compact mode, spaces (id,
name, `#rrggbb` colour, icon), pinned and normal tabs (id, URL, title, favicon, loading),
active tab, split view and shield state. The app owns it; the chrome renders from a read-only
view of it and re-renders after every change. Icons are one of `home`, `work`, `code`, `star`,
`heart`, `book`, `music`, `globe`. `split` is `None` or left tab, right tab and a `ratio` in
0.2–0.8. `favicon` is `None` or a `data:` URL produced by the app; the chrome never loads
remote images.

## Commands (chrome → app)

The chrome sends a `browser_model::Command`; the app calls `State::apply(command)`. On
`Err(ModelError)` the state is unchanged and the chrome shows the error's `Display` text as a
toast. On `Ok(effect)` the app executes the `Effect` on the webviews and the chrome re-renders.

| Command | Fields | Effect |
|---|---|---|
| `Ready` | — | chrome is up; app renders the restored session (may be removed, see #24) |
| `Navigate` | `input` | URL if it parses as one (scheme added if missing), else a search, in the active tab (new tab if none) |
| `NewTab` | `input?` | open a tab in the active space and make it active |
| `ActivateTab` / `CloseTab` | `tab_id` | |
| `MoveTab` | `tab_id`, `to_space_id`, `index`, `pinned` | reorder, pin/unpin, move between spaces; `index` counts within the target list (`pinned` or `tabs`) and is clamped |
| `NewSpace` | `name`, `color` (`#rrggbb`), `icon` | create and activate |
| `ActivateSpace` / `DeleteSpace` | `space_id` | deleting the last space is an error |
| `UpdateSpace` | `space_id`, `name?`, `color?`, `icon?` | |
| `SetCompact` | `compact` | |
| `Split` | `Some(split)` or `None` to leave split view | also changes `ratio` |
| `GoBack` / `GoForward` / `Reload` | — | on the active tab |
| `OpenDevTools` | — | DevTools for the active tab |
| `SetShield` | `enabled` | for the whole browser |
| `ContentBounds` | `x`, `y`, `width`, `height` | the content card in logical pixels relative to the window; in split view the app divides it by `ratio` with an 8 px gap |

## Effects (app → webviews)

`Load { tab_id, url }` (create the tab's webview if it has none), `Closed { tab_ids }` (destroy
those webviews), `GoBack`, `GoForward`, `Reload`, `OpenDevTools` (each with `tab_id`),
`ContentBounds` (resize the visible webviews) and `SendState` (only re-render).

## Events (webview → app)

From CEF callbacks, applied to the tab with `State::tab_mut`: address change (committed URL),
title change, favicon (converted to a `data:` URL by the app), loading start/stop, blocked
request count from `shield`, and popup requests (turned into `NewTab` as above). Every event
is untrusted data under the Trust rules.
