# Design system: browser chrome

> Ported from the Svelte draft of issue #5 (which started from `ui-ux-pro-max` and was adapted:
> kept its checklist of SVG icons, visible focus, reduced motion and 4.5:1 text contrast;
> replaced palette, type and style). Art direction follows the app-screen rules of
> `taste-skill` (colour on data, not on chrome; flat surfaces; navigation recedes) and the
> motion rules of `emil-design-eng`. The chrome is native Rust on GPUI (decision 0002).
>
> **Every value below is a token in the default theme file
> [`crates/chrome/themes/default.toml`](../../crates/chrome/themes/default.toml).** Components
> read tokens only; no colour or size is written into a component. Page-specific deviations go
> into `design-system/browser/pages/<page>.md`; this file wins otherwise.

## Principles

1. **Daylight and calm.** One light ground in the colour of the active space; nothing else is coloured.
   Light is the default; a dark window is a choice in the settings (below).
2. **The page is the hero.** The web page sits in a floating rounded card; the sidebar is part of
   the ground, not a separate panel. No borders between sidebar and ground.
3. **You always see where you are.** Every page has its address on top, also side by side.
4. **Navigation recedes.** Active tab = a neutral light fill and stronger text, never a coloured pill.
5. **Keyboard-first.** Everything the mouse does has a shortcut or a keyboard path; frequent
   keyboard actions never animate.
6. **Patterns, not brands.** Vertical tabs, spaces, compact mode and a command bar are common
   patterns; we never copy another browser's name, logo, icons or artwork.

## Colour (`[color]`)

| Token | Default | Use |
|---|---|---|
| space colour | from `State` (`#rrggbb`) | ground tint, space icon, focus ring, cursor |
| `base`, `ground_tint` | `#f7f6fa`, 0.25 | ground = `base` mixed with the space colour by `ground_tint` (sRGB mix): window and sidebar |
| `ink` | `#1d1b24` | primary text, active tab title, the host in an address |
| `ink_2` | `#3f3c4a` | tab titles, icons at rest |
| `ink_3` | `#5b5868` | hints, captions, URLs (≥ 4.5:1 on the ground) |
| `fill_hover` | white 42 % | on the ground: hover on rows and icon buttons, pinned tiles at rest |
| `fill_active` | white 82 % | on the ground: active tab row, active space |
| `surface_hover`, `surface_active` | ink 5 %, ink 9 % | the same on `card` and `overlay`: page bar, selected suggestion, buttons; letter tiles everywhere |
| `pinned_active`, `pinned_edge` | white 90 %, violet black 20 % | the active pinned tile: fill and 1 px inner edge |
| `line` | violet black 13 % | the only divider and the card/overlay edge; 1 px |
| `card` | `#fbfafd` | content card: the page bar, and behind the page |
| `overlay` | `#ffffff` | command bar, toast |
| `focus_ink` | 0.45 | space colour mixed with `ink`: focus ring, space icons, cursor, ring of the active half |
| `danger` | `#c8402f` | error toast marker only |
| `shadow` | violet black 16 % | the one shadow level of the card and the command bar |
| `scrim` | ink 35 % | over what a dialog, a question or the Vim keys keep from the pointer |
| `space_palette` | teal `#4f9d8a`, amber `#d0894b`, blue `#5b8def`, rose `#c46b8f`, olive `#8a9a5b`, violet `#9a7fe0`, sky `#5aa9c9`, ochre `#c9a04a` | the "new space" cycle; users may pick any `#rrggbb` |

**Glass** (`State::glass`, on by default; "Turn off window transparency" in the command bar):
the window ground is drawn at `glass_opacity` (0.94), so the desktop shows faintly around the
card and in the sidebar. In the sidebar `ink_2` and `ink_3` become `glass_ink_2` (`#33303d`) and
`glass_ink_3` (`#45424f`): for the built-in palette text keeps 4.5:1 and icons 3:1 even over a
black desktop (tested in `theme.rs`). KDE Plasma
blurs the desktop behind the window (`blur.rs` asks for it, also under XWayland); elsewhere it
shows through sharp, and without a compositor the ground looks solid. The card, the command bar,
dialogs and the compact sidebar overlay stay opaque: pages never let the desktop through.

**Dark** (Settings, Appearance: "Light", "Dark" or "Like the desktop", which also follows a change
while the browser runs): [`dark.toml`](../../crates/chrome/themes/dark.toml) replaces the `[color]`
tokens above and nothing else; sizes, fonts, radii and times stay. The ground is `#131218` with 17 %
of the space colour, `card` (`#24222b`) and `overlay` (`#292731`) are lighter than it, and fills are
white at 7 to 16 %. The same contrast test holds for both files. Pages keep their own colours.

Saturated colour covers under 5 % of the chrome's pixels: the space icon and the focus ring. The
ground is a pale tint.

## Typography (`[font]`)

No bundled or downloaded fonts: `family = ".SystemUIFont"` (the platform UI font).

| Role | Token | Size | Weight |
|---|---|---|---|
| Tab title, rows | `row` | 13 px | 400 (active 500) |
| Space name, captions, toast | `caption` | 12 px | 500 |
| Settings title | `title` | 20 px | 500 |
| Command bar input | `input` | 15 px | 400 |
| Counters, details, letter tiles | `small` | 11 px | 500 |

Sentence case everywhere; no uppercase labels. Titles truncate with an ellipsis, never wrap.
Page-supplied text is plain text: control and bidi characters removed, at most
`title_max_chars` (200) characters.

## Spacing, size and shape (`[size]`, `[radius]`)

- 4 px grid: 2, 4, 6, 8, 12, 16, 24.
- Sidebar `sidebar_width` 240 px, `sidebar_padding` 8 px. Tab rows `row_height` 32 px with
  `row_gap` 2 px, `favicon` 16 px, 8 px between favicon and title. Icon buttons `icon_button`
  28 × 28 px with `icon` 16 px icons.
- Compact mode: the sidebar is hidden; a `compact_edge` (8 px) strip at the window's left edge
  slides it in as an overlay over the card. Split view: two cards with an 8 px gap that shows the
  ground; the active one has a `focus_ring` wide ring in the focus colour. The divider's hit area is
  28 px (`icon_button`), centred on the gap.
- Content card: `card_margin` 8 px from the window edges (0 on the sidebar side, the sidebar
  padding gives the gap), `radius.card` 12 px, 1 px `line` edge, one shadow (0 8 px 24 px `shadow`).
  Below the page bar the card is the slot of the web view, whose bottom corners are round like the
  card's; the bounds of that area are sent as `ContentBounds`.
- Page bar: `page_bar_height` 42 px on top of every page, on `card` with a `line` below: back, forward
  and reload, the address, the bookmark star (web pages only) and blocking with its count
  (`small`, `ink_2`), which a click turns off or on for the site; off everywhere is in the settings. The address is the host (`row`, medium, `ink`) and the path (`ink_3`), without
  `https://`; `http://` stays, except on this computer. Too little room cuts the path first, then
  the start of the host, never its end. A click opens the command bar. In split view both halves have
  one, and a button means the page below it. With another tab in the space, a split view button follows
  the star: it opens the command bar with "Split with " and the other tabs, or ends the split view and
  keeps the page below it. Both tabs of a split view carry the same sign in their rows, and the half
  without the focus has the hover fill. Narrower than `page_bar_narrow` (320 px) the bar leaves out back,
  forward, the star and split view, and below half of that everything but the address, so the address stays readable.
- Radii: `small` 6 (icon buttons, letter tiles), `row` 8 (rows), `card` 12 (cards, pinned
  tiles), `overlay` 12 (command bar, toast).
- Pinned tabs: a `pinned_columns` (4) column grid of `pinned_tile_height` 44 px tiles,
  `pinned_gap` 6 px, a `pinned_icon` (20 px) favicon centred. The tab's title shows as a tooltip
  while the pointer rests on a tile.
- Tooltips: every icon-only button of the window shows its name, and its shortcut in brackets if it has
  one, while the pointer rests on it, except the close button of a tab and the
  colours of a space: `overlay`, 1 px `line`, `caption`, at most as wide as the sidebar, up to 4 lines.
- Command bar: `command_bar_width` 560 px, centred over the card, its top at
  `command_bar_top` (18 %) of the card height, at most `command_bar_rows` (8) suggestions.
  Order: what was typed (after up to 3 open tabs whose title or host starts with it, if it would be a
  search), open tabs, bookmarks, history (at most 3 each of the last two), then
  actions. Tab, bookmark and history rows show their kind in words (`small`, `ink_3`) before
  the URL, next to their icon (arrow, star, clock).
- Space panel (click on the space's name, or right click on it in the switcher): a small panel on `overlay`
  like the menus: the name in a field, then the palette's colours and the icons, one row each of `icon_button`
  choices, the chosen one on `fill_active`. Changes are saved at once. No animation.
- Find bar: at the top right of the tab's slot, 8 px from its edges, 60 % of `command_bar_width`, on
  `overlay` with a `line` edge and `radius.overlay`: the text (`row`), "3 of 12" or "No matches"
  (`small`, `ink_3`) and a close button. No animation.
- Downloads: a button left of the settings, once there are any in this run. It folds the list in the sidebar
  away and back; a new download unfolds it, and one that failed. While folded, a 2 px line under the icon shows how far the
  running ones of known size are. No animation.
- Space switcher: one row below the tabs; spaces that do not fit go to a second line, and the buttons for
  downloads and settings stay at the right end of the last one.
- Vim mode label: "Normal" or "Insert" at the bottom left of the active tab's slot, 8 px from its
  edges, on `overlay` with a `line` edge and `radius.small` (`small`, `ink_2`). It takes no clicks.
  Only while Vim mode is on, also in compact mode. No animation.
- Link target: where the link under the pointer leads, at the same place as the Vim mode label and over it, on
  the same surface, at most half of the slot wide. The address looks like the one in the page bar.
  It takes no clicks, and goes to the bottom right if it would cover the link. No animation.
- Tab rows scroll, and "New tab" stays in view below them. A tab that becomes the active one is scrolled into view.
- Link hints (`f`, `F` in Vim mode): one label at the top left corner of every link, button and field
  in view, on `overlay` with a `line` edge and `radius.small` (`small`, medium, `ink`, capitals; the
  letters already typed in `ink_3`). They stay inside the card and take no clicks. No animation.
- Vim mode keys (`?`): a panel as wide as the command bar, centred over the card on a `scrim`;
  keys in `ink`, what they do in `ink_2`. No animation.
- Context menu of a page: at the pointer, inside the window, at least as wide as the sidebar, on `overlay` with
  a `line` edge, `radius.overlay` and the card's shadow. Entries are `icon_button` high (`row`), without
  icons; a `line` separates link, image, text, navigation and "Inspect element" (Developer mode only).
  Pointer and arrow keys share one `fill_active` highlight. No animation.
- Menu of a tab (row or pinned tile): looks like the context menu of a page, at the pointer, or below the
  tab when opened with the keyboard. Pin or unpin, split view; copy address; move to each other space;
  close.
- Prompt of a page (camera and microphone, notifications, protected content): at the top of the page it belongs to, 16 px from its edge,
  three quarters of `command_bar_width` wide, on `overlay` with a `line` edge, `radius.overlay` and a shadow:
  a question with the origin (`input`, medium, `ink`), one sentence (`row`, `ink_2`), a check box if the
  answer can be remembered, and two buttons, the one that allows on `fill_active`. No animation.
- Camera or microphone in use: at the bottom of the sidebar, above the outdated build notice, under a 1 px
  `line`: a 6 px `danger` dot, "Camera in use" (`caption`, medium, `ink`) and the origin (`small`, `ink_2`),
  one row per tab; a click shows the tab. In compact mode the same rows lie at the bottom right of the
  card on `overlay`. No animation.
- Outdated build notice: at the bottom of the sidebar, above the space switcher, under a 1 px
  `line`: a title (`caption`, medium, `ink`), one sentence (`small`, `ink_2`) and a close button.
  No colour, no animation; dismissed, it stays away until the browser restarts.
- Settings and first-run screen: one column, `command_bar_width` wide, centred while it fits. The
  page lies on `card` in the content card, the first-run screen on the ground over the window. A
  choice is a neutral `fill_active` without an edge, the others have a `line` edge; the switch is in
  the focus colour while on. No animation. "Import bookmarks and history" lists a row for each profile
  found (browser in `row`, `ink`; profile in `caption`, `ink_3`; an Import button), above them the spaces
  as a choice if there are several, below them how the import went (`caption`, `ink_2`). The first-run
  screen shows it only if a profile was found. The settings button is at the right end of the space
  switcher.
- Bookmark indicator: the star in the page bar, outlined when the page is not bookmarked, filled when
  it is (no colour). Ctrl+D or a click toggles it.

## Icons

One set, drawn by us as SVG in `crates/chrome/icons/` and compiled into the binary: 24 × 24
viewBox shown at 16 px, 1.75 stroke, round caps and joins, tinted by the text colour. No emoji,
no icon fonts, no remote images. Without a decoded favicon a tab shows a tile with the first
letter of its host.

## Motion (`[motion]`)

GPUI has no CSS transitions; hover and active fills change instantly. What moves:

- Space switch by pointer: the ground colour cross-fades `space_fade_ms` (200 ms) with
  ease-out (quint). A new switch starts from the colour currently shown, so it is
  interruptible. Ctrl+1..9 switches instantly (keyboard actions never animate).
- Loading: a spinner arc replaces the favicon, one turn per `spinner_ms` (700 ms), linear;
  a quick spinner makes loading feel faster.
- Compact sidebar overlay (pointer only): slides in and out over `sidebar_slide_ms` (180 ms),
  ease-out (quint), and reverses from where it is. It never moves the card.
- Command bar: **no** open or close animation (opened by keyboard many times a day).
- Toast: appears without animation, disappears after `toast_ms` (4 s).
- **Reduced motion:** the app's reduce-motion setting (`App::set_reduce_motion`, demo flag
  `--reduce-motion`) shows every animation in its static state: no cross-fade, a still,
  dimmed spinner arc.
- No bounces and nothing longer than 300 ms. No scale on press: GPUI cannot transform a
  `div`; the active fill is the press feedback.

## Interaction and accessibility

- Visible focus ring on every focusable control (keyboard focus only): a 2 px (`focus_ring`)
  edge in the focus colour (a transparent border that lights up, so nothing shifts).
- Tab moves through all controls (Shift+Tab back); Enter or Space activates; on a tab row
  ↑/↓ move and Delete closes.
- Command bar: ↑/↓ (or Tab) choose a suggestion, Enter runs it, Esc closes; focus returns to
  where it was. Clicking outside closes it. While nothing is typed no row is chosen, so Enter does
  nothing. A chosen row stays chosen when a page changes its title meanwhile.
- Every control has an accessible role and name (GPUI AccessKit: `role`, `aria_label`).
- Find bar (Ctrl+F): typing searches, Enter and Shift+Enter go to the next and previous match, Esc
  closes and gives the focus back to the page. The page gets Ctrl+F first, so it is not reserved.
- Vim mode (off by default, turned on in the command bar): the key table is in
  `docs/superpowers/specs/2026-12-23-vim-mode-design.md`, and `?` shows it. Esc, `?` or a click beside
  the panel closes it. Link hints go away with Esc, scrolling, a click or a new page.
- Context menu (right click, menu key, Shift+F10): ↑/↓ or Tab choose, Enter or Space runs, Esc, scrolling or a
  click outside closes; a shortcut closes it and works.
- Menu of a tab (right click; menu key or Shift+F10 on a focused tab): the same keys. It takes the focus and
  gives it back when it closes.
- Space panel: Tab moves between name, colours and icons, the arrow keys choose, Esc, Enter or a click outside
  closes. An empty name keeps the last one.
- Settings: Tab moves between the choices and stays on the page, the arrow keys choose (each choice
  is saved at once), Space or Enter flips the switch or presses a button, Esc or Ctrl+W closes. On the
  first-run screen Enter starts browsing, except on an Import button.
- Hit areas ≥ 28 px.
- Reserved shortcuts (caught before a page sees them): Ctrl+L (address), Ctrl+T (new tab),
  Ctrl+W (close tab), Ctrl+Shift+T (reopen closed tab), Ctrl+S (compact), Ctrl+D (bookmark), Ctrl+, (settings), Ctrl+1..9 (space), Ctrl+Tab /
  Ctrl+PgDn (next tab),
  Ctrl+Shift+Tab / Ctrl+PgUp (previous tab).

## Anti-patterns

Purple gradients, glassmorphism stacks (glass is one layer: the window ground), neumorphic shadows, coloured active pills, emoji icons,
uppercase section labels, more than one shadow level per surface, downloaded fonts, animations
on keyboard actions, colours or sizes written into components.
