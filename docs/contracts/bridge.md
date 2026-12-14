# Bridge contract: browser chrome (`ui/`) ↔ app (`app/`)

Shared contract, owner: the lead. Changes go through a PR that updates this file, the Rust
types in `crates/model` and the TypeScript types in `ui/src/lib/bridge.ts` together.

Transport: JSON text messages. In the real app they travel as CEF process messages; in
development `ui/` uses a mock bridge (`ui/src/lib/mock-bridge.ts`) that implements the same
messages in memory. Every message is an object with a `type` field. IDs are opaque strings
created by the app (UUID v4 in the app; the examples below shorten them).

## Trust

The chrome view is privileged; content views run untrusted web pages. Therefore:

- The app handles bridge messages **only** from the chrome view's browser id, main frame, with
  origin `browser://chrome`. Messages from any other browser or frame are dropped and logged.
- `navigate` and `newTab` accept only `http:`, `https:` and `about:blank`; any other input
  (including `file:`, `javascript:`, `data:`, `chrome:`, `devtools:`, `browser:`) becomes a search.
- `browser://` is never loadable in a content view; the app cancels such navigations.
- `browser://` is registered as a standard, secure, CORS-enabled scheme (the built bundle loads
  module scripts, which need CORS).

## State (app → ui)

The app is the single source of truth. After every change it sends the full state:

```json
{
  "type": "state",
  "state": {
    "activeSpaceId": "s1",
    "compact": false,
    "spaces": [
      {
        "id": "s1",
        "name": "Personal",
        "color": "#7c6cf2",
        "icon": "home",
        "pinned": [ { "id": "t1", "url": "https://example.org/", "title": "Example", "favicon": null, "loading": false } ],
        "tabs": [ { "id": "t2", "url": "https://rust-lang.org/", "title": "Rust", "favicon": null, "loading": true } ],
        "activeTabId": "t2",
        "split": null
      }
    ],
    "shield": { "enabled": true, "blockedOnActiveTab": 12 }
  }
}
```

- `split` is `null` or `{ "left": "<tabId>", "right": "<tabId>", "ratio": 0.5 }`.
- `favicon` is `null` or a `data:` URL (the UI never loads remote images itself).

## Commands (ui → app)

| `type` | Fields | Effect |
|---|---|---|
| `ready` | — | UI loaded; app answers with `state` |
| `navigate` | `input` (string) | URL if it parses as one (scheme added if missing), else search with the default search engine, in the active tab (new tab if none) |
| `newTab` | `input` (string, optional) | open a tab in the active space, make it active |
| `activateTab` | `tabId` | |
| `closeTab` | `tabId` | |
| `moveTab` | `tabId`, `toSpaceId`, `index`, `pinned` (bool) | reorder, pin/unpin, move between spaces; `index` counts within the target list (`pinned` or `tabs`) |
| `newSpace` | `name`, `color` (`#rrggbb`), `icon` | create and activate; `icon` is one of `home`, `work`, `code`, `star`, `heart`, `book`, `music`, `globe` |
| `activateSpace` | `spaceId` | |
| `updateSpace` | `spaceId`, `name?`, `color?`, `icon?` | |
| `deleteSpace` | `spaceId` | not allowed for the last space |
| `setCompact` | `compact` (bool) | |
| `split` | `split`: `{ "left": "<tabId>", "right": "<tabId>", "ratio": 0.5 }` or `null` to leave split view | also used to change `ratio` (0.2–0.8) |
| `goBack` / `goForward` / `reload` | — | on the active tab |
| `openDevTools` | — | DevTools for the active tab |
| `setShield` | `enabled` (bool) | for the whole browser |
| `contentBounds` | `x`, `y`, `width`, `height` (CSS px, relative to the window) | where the content card is; in split view the app divides it by `ratio` (with the UI's 8 px gap) |

## Errors (app → ui)

`{ "type": "error", "message": "<human-readable>" }` — the UI shows it as a toast.
