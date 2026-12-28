# Vim mode, first version: navigation keys, link hints and find

- **Date:** 2026-12-23
- **Status:** approved by the owner, 2026-12-23; the gap check below was added after that and is reviewed in the PR
- **Plan:** [`2026-12-23-vim-mode.md`](../plans/2026-12-23-vim-mode.md)
- **When:** after the Linux beta (#120); it is not on the beta's Must list

## Why

Kivo is for web developers (decision 0009), and many of them use Vim keys. Extensions do not load
yet (decision 0004), so Vimium cannot fill the gap. The mode is a reason to try Kivo for this group
and must cost everyone else nothing.

## Goals

- Someone who knows Vimium can scroll, search, follow links, switch tabs and open pages without a new key map.
- Off by default. One action in the command bar turns it on or off; the choice survives a restart.
- It is always visible which mode is active.

**Not in this version:** visual mode, marks, macros, custom key maps, per-site
exceptions, Vim editing inside text fields, hints inside frames from another site.

**Must not happen:** a page triggers a browser action, or changes what our link and focus checks report by
overriding JavaScript functions; a reserved shortcut stops working; text typed into a form runs commands.

## Approaches

| | Approach | Trade-off | Decision |
|---|---|---|---|
| 1 | Browser keys only | small, no script in pages; no `f`, which Vimium users would miss | first choice, then extended by the owner |
| **2** | **Built in with link hints** | **complete feel; Kivo has to ask the page where its links are** | **chosen by the owner, 2026-12-23** |
| 3 | Wait for extensions and load Vimium | little code of ours; depends on the patched CEF (#97) | rejected |

## Keys (Vimium's defaults)

| Keys | Action |
|---|---|
| `j` `k` `h` `l` | scroll down, up, left, right |
| `d` `u` | half a page down, up |
| `gg` `G` | top, bottom of the page |
| `f` | show a label on every visible link, button and field; typing the label clicks it |
| `F` | the same, but a link opens in a new tab |
| `/`, then `n` `N` | find in page, next, previous match |
| `J` `K` | previous, next tab |
| `H` `L` | back, forward |
| `r` `x` `t` | reload, close tab, new tab |
| `X` | reopen the last closed tab |
| `yy` | copy the page's address |
| `o` or `:` | open the command bar |
| `i` | insert mode: every key goes to the page |
| `Esc` | insert mode back to normal mode |
| `?` | show this list |

Keys match the typed character, not the key position, so `/`, `:` and `?` work on a German layout.

## Link hints

`f` draws one or two letters (three from 157 targets on) next to everything clickable on screen:

```text
  [A] Docs   [S] Pricing   [D] Sign in
  Read the [J] changelog or open an [K] issue.
```

- Typing narrows the labels down; a complete label clicks. Esc, scrolling, a click or a page change
  removes the labels.
- Kivo draws the labels over the page. The page is not changed.
- Before the click Kivo asks again where that same element is. If it is gone or now holds
  something else, nothing is clicked.
- The click is an ordinary mouse click at that spot, so all existing rules for clicks (popups,
  downloads, new tabs) apply unchanged.

## Behaviour

- **Normal mode** applies only while a page has keyboard focus. The command bar, dialogs and the
  sidebar keep their own keys. Keys with Ctrl, Alt or Command, and keys not in the table, go on as
  they do today.
- **Insert mode** starts with `i`, or by itself when a text field in the page has focus, or when text
  was typed after a label whose click did not come. It ends with `Esc`, with a click elsewhere, or on
  a new page once no key was typed for a second (after a click that did not come: once no key was typed
  for a second). A page that moves focus away cannot end it, or the rest of the typed text would run as
  commands. That `Esc` is not sent to the page; in normal mode `Esc` is, so sites can still close their
  own dialogs.
- **When in doubt, the key goes to the page:** if the page does not answer in time, or focus is in
  a frame from another site, Kivo treats it as typing. The built-in PDF viewer is such a frame.
- That `Esc` also takes the focus out of the field, as in Vimium, so the next key is not seen as
  typing. This uses the same isolated script (not part of the throwaway test).
- Escape leaves fullscreen first, as today, whatever the mode.
- **Known limit:** something that only looks like a text field but takes no focus is not one for Kivo.
  The label then says "Normal", and `i` switches by hand.
- Sites with their own single-key shortcuts (GitHub, Gmail) need `i` first.
- **Indicator:** a small "Normal" or "Insert" label in the bottom left corner of the page card, also
  in compact mode. Only while the mode is on. No animation.
- **Find in page** does not exist in Kivo yet, so this work adds it: a small bar with the match
  count, Enter and Shift+Enter for the next and previous match, Esc to close. Ctrl+F opens the same
  bar for everyone, with Vim mode off too. The page gets Ctrl+F first, as in every browser, so web
  editors keep their own search; `/` always opens ours.

## How it fits the code

- `crates/model`: a `vim_mode` flag saved like `protected_content` (omitted when false) and a
  `SetVimMode` command.
- `crates/webview`: the webview handles the keys, because it only gets them while the page has
  focus, after the reserved shortcuts and before the page. Modes, key map and waiting keys are a
  state machine without window or CEF, tested on its own.
- `crates/chrome`: draws the label, the hints, the help and the find bar; the command bar gets the
  on/off action.
- `crates/webview`: scrolling sends wheel events to the middle of the page, `gg` and `G` send Home
  and End; find uses CEF's own find. Key-up events of keys the browser used are dropped too.
- Links and focus: `crates/webview` asks over CEF's in-process DevTools protocol
  (`Page.createIsolatedWorld`, then `Runtime.evaluate`). No port is opened. The script runs in an
  isolated world the page cannot see or change, and only when Kivo asks. Kivo asks for the focus
  before it acts on a key in normal mode, and keeps later keys in order until the answer is there.
- `docs/contracts/bridge.md`: add this as a named exception to "no JavaScript-to-native bridge".
  Answers are untrusted data: only positions, "is it a link" and "is a text field focused", with a cap on their
  number and size, never a command or text to show. The new command, state field and Ctrl+F are
  added there too.

## What the throwaway test showed (2026-12-23)

CEF 158 on Linux, off-screen page, debug build, local test page with 5,000 links; the page
overrode `querySelectorAll`, `getBoundingClientRect`, `elementFromPoint` and `activeElement` to lie.

| Question | Result |
|---|---|
| Find visible links | yes: 294 elements in about 16 ms. Hidden and covered links left out, shadow DOM and same-origin frame included, the page's lies had no effect |
| Click at a found position | a button got a trusted click, a link navigated |
| Links in a frame from another site | not found; needs separate work, not in this version |
| Is a text field focused? Asked in the isolated world | right in every case: input, textarea, rich text, same-origin frame, checkbox, button, autofocus; 1 to 6 ms |
| Is a text field focused? CEF's `OnVirtualKeyboardRequested` | **not usable**: silent when a script or autofocus focuses the field |
| Scroll with wheel events, Home and End | works, smooth |

Not tested: real websites, a busy page, `F` and find in page. The test code was not kept.

## Gap check (after approval)

| Gap | Answer |
|---|---|
| `x` closes a tab with one key and Kivo cannot bring it back | reopen closed tab, `X` and Ctrl+Shift+T for everyone; the list lives in memory only and is emptied with the space's history |
| Reserving Ctrl+F would break search in web editors | the page gets it first (above) |
| Waiting for the page's answer on every key would slow down typing | in insert mode keys go straight to the page, without asking |
| A page stopped in the debugger never answers | after a short wait the key goes to the page; the browser never hangs |
| The search text could follow the user into another space | it belongs to the tab, is never saved and goes away with the tab |
| After closing the command bar the page must have focus again, or the keys do nothing | part of the live check; #78 covers the known case |

Left out on purpose: `gs` (view source; Kivo allows no `view-source:`), `yf`, `gf`, marks, tab
numbers. They can follow when someone asks.

## Done when

- Model, key map and state machine tests cover every row of the table, both modes, and the rule that
  reserved shortcuts still win.
- In the running app: read, search, follow links and switch tabs without the mouse on five
  real sites; fill in a login form
  without triggering a command; restart and find the mode still on.
- With the mode off, no key behaves differently, except the new Ctrl+F and Ctrl+Shift+T.

## Left to the builder

Scroll distances, how long to wait for a page's answer, the hint letters, the exact look of the
labels and the find bar (tokens from
`design-system/browser/MASTER.md`), names inside the crates.
