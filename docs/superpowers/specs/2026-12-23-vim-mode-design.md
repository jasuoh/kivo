# Vim mode, first version: browser keys only

- **Date:** 2026-12-23
- **Status:** draft, waiting for the owner's approval
- **When:** after the Linux beta (#120); it is not on the beta's Must list

## Why

Kivo is for web developers (decision 0009), and many of them use Vim keys. Extensions do not load
yet (decision 0004), so Vimium cannot fill the gap. The mode is a reason to try Kivo for this group
and must cost everyone else nothing.

## Goals

- Someone who knows Vimium can scroll, search, switch tabs and open pages without a new key map.
- Off by default. One action in the command bar turns it on or off; the choice survives a restart.
- It is always visible which mode is active.

**Not in this version:** link hints (`f`), visual mode, marks, macros, custom key maps, per-site
exceptions, Vim editing inside text fields.

**Must not happen:** a page triggers a browser action or learns that the mode is on through an API of
ours; a reserved shortcut stops working; text typed into a form runs commands.

## Approaches

| | Approach | Trade-off | Decision |
|---|---|---|---|
| **1** | **Browser keys only** | **small, no script in pages; no `f`, which Vimium users will miss** | **chosen by the owner, 2026-12-23** |
| 2 | Built in with link hints | complete feel; needs a safe way to ask a page where its links are | possible next step, after a spike |
| 3 | Wait for extensions and load Vimium | little code of ours; depends on the patched CEF (#97) | rejected |

## Keys (Vimium's defaults)

| Keys | Action |
|---|---|
| `j` `k` `h` `l` | scroll down, up, left, right |
| `d` `u` | half a page down, up |
| `gg` `G` | top, bottom of the page |
| `/`, then `n` `N` | find in page, next, previous match |
| `J` `K` | previous, next tab |
| `H` `L` | back, forward |
| `r` `x` `t` | reload, close tab, new tab |
| `o` or `:` | open the command bar |
| `i` | insert mode: every key goes to the page |
| `Esc` | insert mode back to normal mode |
| `?` | show this list |

Keys match the typed character, not the key position, so `/`, `:` and `?` work on a German layout.

## Behaviour

- **Normal mode** applies only while a page has keyboard focus. The command bar, dialogs and the
  sidebar keep their own keys. Keys with Ctrl, Alt or Command, and keys not in the table, go on as
  they do today.
- **Insert mode** starts with `i`, or by itself when a text field in the page gets focus. It ends
  with `Esc`, or by itself when the field loses focus. That `Esc` is not sent to the page; in normal
  mode `Esc` is, so sites can still close their own dialogs.
- After `Esc` the field may keep its caret (removing it would need a script); keys still go to the
  browser until `i` or a click into a field.
- Escape leaves fullscreen first, as today, whatever the mode.
- Sites with their own single-key shortcuts (GitHub, Gmail) need `i` first.
- **Indicator:** a small "Normal" or "Insert" label in the bottom left corner of the page card, also
  in compact mode. Only while the mode is on. No animation.
- **Find in page** does not exist in Kivo yet, so this work adds it: a small bar with the match
  count, Enter and Shift+Enter for the next and previous match, Esc to close. Ctrl+F opens the same
  bar for everyone, with Vim mode off too.

## How it fits the code

- `crates/model`: a `vim_mode` flag saved like `protected_content` (omitted when false) and a
  `SetVimMode` command.
- `crates/chrome`: the existing keystroke interceptor (`Chrome::on_reserved_key`) handles normal
  mode after the reserved shortcuts. The key map is a pure function (mode, pending `g`, typed
  character → action), tested without a window. The command bar gets the on/off action.
- `crates/webview`: scrolling sends wheel events to the middle of the page, `gg` and `G` send Home
  and End; find uses CEF's own find. No script runs in the page. Key-up events of keys the
  browser used are dropped too.
- `docs/contracts/bridge.md`: a page's only influence is whether a text field has focus, which can
  only hand keys *to the page*. The new event, command, state field and Ctrl+F are added there.

## Check first

CEF has a callback for "a text field got or lost focus" (`OnVirtualKeyboardRequested`), and the
Rust bindings expose it. Whether it fires reliably for our off-screen pages on Linux is
**untested**. The first task is to check it with a plain input, a textarea, a rich-text editor, an
iframe and autofocus. If it does not work, stop and return to the owner: typing into a form
must never run commands.

## Done when

- Model, key map and interceptor tests cover every row of the table, both modes, and the rule that
  reserved shortcuts still win.
- In the running app: read, search and switch tabs without the mouse; fill in a login form
  without triggering a command; restart and find the mode still on.
- With the mode off, no key behaves differently, except the new Ctrl+F.

## Left to the builder

Scroll distances, the exact look of label and find bar (tokens from
`design-system/browser/MASTER.md`), names inside the crates.
