# Isolated Spaces Implementation Plan

**Goal:** each space can have its own cookies, storage and logins.
**Architecture:** the model names a storage per space; the webview keeps one CEF request context
per storage; the app reopens pages whose storage changed; the chrome asks before commands that
reload or delete.
**Spec:** `docs/superpowers/specs/2026-12-22-isolated-spaces-design.md`. Executed in one session, test-first.

## Review focus

- A session file with a path or a duplicate as storage id: new id, never shared, never a path.
- Deleting the last shared space, then making a shared one: it must not use the deleted storage.
- A second launch while the browser runs must not delete folders under it.
- Hardening preferences fail in a new context: no page opens.
- A hidden or discarded tab reopens in its own space's storage.

## Tasks

- [x] **Model** (`types.rs`, `apply.rs`, `session.rs`): `Space.storage`, `State.shared_storage`,
  `State::storage_of_space(&Space) -> Option<&str>`, `State::storage_of_tab(&str)`,
  `State::storages() -> HashSet<Option<String>>`, `NewSpace { isolated }`,
  `ClearSiteData { space_id }`; repair on load.
- [x] **Webview** (`storage.rs`, `runtime.rs`, `page.rs`, `view.rs`): `WebView::new(url, storage, …)`,
  `delete_storage(Option<&str>)`, removal of marked folders at start and quit.
- [x] **App** (`tabs.rs`, `browser.rs`): reopen tabs whose storage changed, delete storages no
  space uses any more.
- [x] **Chrome** (`confirm.rs`, `chrome.rs`, `palette.rs`): the question and the new actions.
- [x] **Docs and live check:** `bridge.md`, `privacy.md`; two spaces on one local login page,
  restart, clear, move, delete; network check with a separate space.
