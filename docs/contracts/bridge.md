# Contract: browser chrome ↔ app ↔ web content

Shared contract, owner: the lead. Changes go through a PR that updates this file and the Rust
types in `crates/model` together.

**Status (2026-12-16): wired in (#7).** `app/` runs the Rust chrome (`crates/chrome`) with
one webview (`crates/webview`) per tab; the Svelte spike from decision 0001 (`browser://`
scheme, `cefQuery` bridge) is gone. Rules below that the code does not meet yet are listed as
follow-ups in #7's PR.

Everything runs in one Rust process (plus CEF's own sub-processes). The chrome (`crates/chrome`),
the app (`app/`) and the webviews (`crates/webview`) talk through **direct Rust calls and
events**: no IPC, no JSON, no JavaScript. Serde stays on the model types only for the session
file.

## Trust

The chrome and the app are privileged; every web page is untrusted. **Web pages never control
the browser.** Therefore:

- **No JavaScript-to-native bridge.** The app registers no V8 extension, no message router
  (`cefQuery`) and no custom scheme handler, and ignores every process message that arrives
  from a renderer process, with two exceptions, both without arguments. Nothing a page runs can
  produce a `Command`, except that a click on its notification shows its own tab. While Vim mode is
  on, the browser also asks the page questions (below).
  The first process message (#89): while protected content is not allowed, renderers wrap
  `requestMediaKeySystemAccess` in main frames, and a page's first request for a
  `com.widevine.*` key system in a script context sends the process message
  `suvo.eme-widevine`. It carries no arguments and the app reads only its name. The app
  accepts it only from the browser's current main frame (never an iframe, never a main frame
  a navigation already replaced) and at most once per page load, and takes the origin from the
  URL CEF reports for that frame. All it can cause is the protected content prompt below.
  The second (#174), `suvo.notification-clicked`: renderers wrap `Notification` in main frames
  (`crates/webview/src/notification_click.rs`) and send it when the user clicked a notification of the
  page and the page did not call `preventDefault()`. A click the page made up (`isTrusted`) does not
  count. The app reads only the name, only from the current main frame, and only for a site that the
  user allowed to show notifications. All it can cause: the command bar and the settings close, and
  the window comes to the front with that page's tab, also from another space, which gets the
  keyboard. If the page just opened a tab for the click, or the user is typing a sign-in, only the
  window comes to the front and the tab and the focus stay (`notification_click` in
  `app/src/tabs.rs`).
- **Vim mode asks the page two things (#135, #136).** Before a key runs a command, the browser asks
  whether a text field has the focus; after `f` or `F` it asks where the links, buttons and fields in
  view are, and once a label is typed, where that one is now. It asks over CEF's in-process DevTools protocol (no port is
  open): `crates/webview/src/ask.js` runs in an isolated world named `suvo`, which the page can
  neither see nor change, and only when the browser asks. The answer is untrusted: only yes or no,
  and at most 1000 places inside the view with "is a link", are read from it, never text. Answers over
  256 KiB are dropped, and a late one is ignored. A page that lies or does
  not answer within 150 ms can only cause one thing: the key counts as typed, or as the command the
  user pressed. A label is an ordinary click on that page at the place it names: a target that is gone,
  covered or something else by then is not clicked, and the click cannot reach the chrome. These two
  answers may take 1 s; after that the labels, or the click, and the letters typed for them are dropped. Text typed on
  after a click that did not come goes to the page until one second passes without a key. Commands come from the user's keys alone, and only from the page with the keyboard
  focus. While the user types, nothing a page does ends insert mode. No DevTools
  domain is enabled, and the observer that receives the answers is removed after the last one.
- **Page data is untrusted text.** URL, title, favicon, status and popup/permission requests
  come only from CEF handler callbacks. The chrome shows them as plain text (never parsed as
  markup or commands), caps title length, and decodes favicons with a size limit: only PNG
  `data:` URLs (the app re-encodes what CEF downloaded), at most 64 KiB and 256 px per edge,
  the dimensions checked before any pixels are allocated. The address shown is always the
  committed URL, never one the page chose. URL user info is never shown: tab labels, letter
  tiles and the placeholder use the parsed host (`https://bank@evil.example/` shows as
  `https://evil.example/`). Every page has its address above it, outside the page, also in full
  screen; it leaves out `https://`, and `http://` on this computer only, and never cuts the end
  of the host. It is the address of what is on screen, for an error page the one
  that failed: a typed address that is still loading, or never commits, is shown there only above a new,
  empty page, and a popup shows `about:blank` until it commits. A tab drops its favicon when its origin changes (a typed navigation
  or a commit), and a favicon download that finishes after the tab moved on to another origin
  is dropped.
- **The chrome sees input first.** Keys go to the chrome before the page. Reserved shortcuts
  (command bar, new/close/reopen/switch tab, bookmark (Ctrl+D), DevTools, compact mode, settings (Ctrl+,), Escape while
  a chrome overlay is open) are handled by the chrome and never forwarded, so a page cannot block or fake them.
  The keys of Vim mode are not reserved: they come after these, only while the mode is on and a page
  has the focus. Ctrl+F, reload (Ctrl+R, F5; with Shift without the cache), zoom (Ctrl with +, - and 0), print (Ctrl+P) and
  Alt+Left/Right are not reserved: a focused page gets them first, so web editors keep their own search. Only if
  the page did not use the key (CEF's `OnKeyEvent`, which script-made events never reach) does the browser
  act, and only while that page still has the keyboard focus. After a crash there is no page to ask, so they act at once.
- **Navigation is limited.** `Navigate` and `NewTab` from the chrome accept only `http:`,
  `https:` and `about:blank`; any other input (including `file:`, `javascript:`, `data:`,
  `chrome:`, `devtools:`, `view-source:`) becomes a search with the chosen engine (`suvo_model::resolve_input`).
  The app cancels any *top-level* navigation to another scheme; subframes may use the schemes
  real pages need (`about:srcdoc`, `blob:`, `data:`, the built-in PDF viewer). DevTools open
  only through `OpenDevTools`, never by navigation; the remote-debugging switches are removed
  from the command line (next rule).
- **The browser decides what code runs.** `app` removes from its own command line, before CEF
  parses it, every switch that loads or installs code or changes where extension code comes
  from (`--load-extension`, `--disable-extensions-except`, `--load-apps`,
  `--load-and-launch-app`, `--install-isolated-web-app-from-file`/`-url`,
  `--apps-gallery-url`/`-update-url`/`-download-url`), and both remote-debugging switches.
  Component extensions other than the PDF viewer stay off (`ApiGlicPrivate` disabled). The
  list lives in `crates/webview/src/runtime.rs` (`apply_switches`). Afterwards the app sets
  `--load-extension` itself, only for folders the user added.
- **The user adds extensions, in Developer mode only (#94, decision 0004).** Only the system's folder
  dialog adds one; the settings show what its manifest lets it read. It loads at the next start, into every
  storage. The manifest is untrusted text. An extension controls neither the chrome nor its settings:
  `chrome.tabs` and `chrome.windows` see none of our tabs. It can change every page its line names, and
  navigate a tab whose page it runs in, by the rules for page navigation: its own `chrome-extension:`
  pages never open in a tab. Chromium cannot be kept from creating a window an extension asks for
  (`windows.create`); it is closed at once, before it loads anything (#93). Its address is dropped: a page
  could cause such a window too, and it would open in a space of the user's, not in the page's. An extension
  that asks to change what Suvo sets for privacy (`privacy`, `proxy`, `contentSettings`) is refused.
  `scripts/check_extensions.py` checks the loading, the windows, the tabs and the shield in the browser.
- **Page-supplied URLs are never searched.** URLs that come from a page (popups, drops,
  context-menu "open link") are used only if they are `http:`, `https:` or `about:blank`;
  anything else is dropped, never sent to the search engine.
- **Stored rows only navigate.** Bookmark and history rows in the command bar open only their
  stored URL, through `resolve_input`. A page title is a plain-text label, never a command. It can put
  its open tab before the search row, if it starts with what the user types, but only when the
  user types: a title that changes later never changes the row that Enter runs.
- **Settings are the chrome's own (#11).** The settings page and the first-run screen are drawn by
  the chrome, never a web page: no URL opens them, and a page can neither read nor change a
  setting. The first-run screen covers the window and takes every key until the user is done. The
  protected content prompt does not show under the settings; its input delay starts again after.
- **Other browsers' files are read only for the user's command (#101, decision 0015).** Nothing but
  `Import` from the settings or the first-run screen reads them, and never passwords or cookies. Their
  databases are copied and only the copy is opened. To list the profiles, Suvo looks for the folders and
  reads the profile names in Chromium's `Local State`. The content is page text, untrusted: only `http(s)`
  URLs up to 8 KiB are kept, titles are cut at 1000 characters, and both show as plain text.
- **Filter lists are downloaded only for the user's command (#82, decision 0003).** Nothing but
  `UpdateFilterLists` from the command bar starts it: no page, no timer, no start-up. The addresses
  are fixed in the app (`app/src/filter_update.rs`); an `!#include` in a list can only name another
  `.txt` file in the same folder. The requests are `https` only, follow no redirect, use no cache
  and neither send nor store cookies. The files are untrusted: at most 20 MB each, 40 MB and 40
  files together, 60 s per file, no new file after 5 minutes, and each must look like a filter
  list. If one fails, the lists in use stay. A second update while one runs is refused.
- **New versions are asked for only while the user wants it (#191).** While `new_versions` is on, the
  app asks one fixed address (`app/src/new_version.rs`) at the start and once a day, an hour after a
  failure; off cancels a running request. The rules for requests are those of the filter lists. The
  answer is untrusted: at most 4 MB, and only version numbers are taken from it; the address of the
  page the notice opens is built in the app. Nothing is downloaded or installed.
- **A second launch hands over only page URLs.** Its arguments are untrusted: the running
  instance keeps only `http:`, `https:` and `about:blank` arguments, opens each as a tab in the
  active space and never applies a switch from it; Chromium never opens its own window for it.
  That launch then ends with success, so the program that opened a link sees no error.
- **Pages cannot open windows.** `window.open` and `target=_blank` are allowed only after a
  user gesture. The popup keeps the CEF browser CEF created for it (so `window.opener` and
  `postMessage` keep working) and is shown as a tab in the opener's space; it never gets a
  native window it can size or place. `window.close()` may close only a tab the page opened.
- **Pages draw and receive input only inside their card.** A page's frame is clipped to its
  content rectangle; the chrome draws over the page (command bar, menus), never the other way
  round. Mouse and wheel events over a chrome overlay never reach the page beneath. Page
  widgets that CEF draws outside the page (`<select>`, date and colour pickers) are drawn by
  the webview, clamped to the card.
- **Focus belongs to the chrome.** Only the chrome gives a webview keyboard focus; a page's
  `focus()` or autofocus never takes focus from an open chrome overlay. Nor does a popup it opens
  take it from the command bar (the new tab gets the focus when the bar closes) or from a tab's
  menu or a space's panel (they close, and no page gets the next keys).
- **Find in page is the chrome's.** The search text goes to CEF's own find, never into a script, and
  the page only sees that it is scrolled: until CEF 160 by one wheel event per search or step (it can
  tell the distance, and a map in the middle of the view may take it). The only answer is two numbers
  (matches, current match). The text belongs to its tab: in memory only, gone with the tab or when
  history or browsing data is cleared. A page that navigates does not take the
  keyboard focus from the find bar. A dialog or sign-in of the tab hides the bar until it is answered;
  if the bar had the focus, keys go to neither, so a password cannot end up in the search text.
- **Fullscreen and locks.** Fullscreen shows a visible notice; Escape always leaves
  fullscreen, whatever has keyboard focus (pointer lock is refused by CEF off-screen rendering
  today, so there is none to release). Keyboard lock never takes effect:
  reserved shortcuts and Escape always reach the chrome first and a page never receives them.
  `navigator.keyboard.lock()` may still resolve, because CEF offers no hook to reject it
  (checked live in #57: with the lock held in fullscreen, Ctrl+L opened the command bar and one
  Escape left fullscreen; the page saw neither key).
- **Prompts are drawn by the chrome, tab-modal and show the origin.** None of them blocks the
  chrome or closing the tab:
  - JS dialogs (`alert`, `confirm`, `prompt`, `beforeunload`): drawn over the tab's own content
    slot only (in split view, its half); other tabs and the chrome stay usable and the page
    beneath gets no pointer input. The sender is shown as its WHATWG origin only,
    `scheme://host[:port]` (punycode host) of the URL CEF reports for the frame, never a path,
    query or user info; opaque origins show only the scheme (`data:`, `file:`, `blob:` without
    an inner origin) or `about:blank` / `about:srcdoc`. `beforeunload` shows the main frame URL
    CEF reports when it asks (the page being left, never the model's `tab.url`, which already
    holds a typed target); another dialog without a frame URL shows "This page". Message and
    prompt default are plain text capped at 1000 characters; the `beforeunload` message is never
    shown ("Leave site?" / "Reload site?" with Stay and Leave). A `beforeunload` raised by a
    cross-origin iframe is shown and counted as the top page's origin, like in Chrome (CEF names
    no frame). A new dialog takes keyboard
    focus only if focus is already in its tab (its page or its previous dialog); otherwise it
    waits until the user activates its tab, clicks it, or focus comes back to its tab's page
    (the command bar closes). Dialogs are counted per tab and the origin of the main frame URL
    CEF reports (not the frame that asks, so other subdomains or ports do not escape): from the
    2nd one the dialog offers to block more; once blocked, until the tab closes (navigation does
    not reset it), that page origin's dialogs in that tab are answered at once: alerts
    dismissed, confirm and prompt cancelled, `beforeunload` leaves. A user navigation (load,
    back, forward, reload) cancels the tab's pending dialog first; `Event::DialogReset` (CEF
    dropped the dialog on navigation or close) hides it unanswered, and closing the tab cancels
    it.
  - Camera and microphone (#150): a page's request shows "Let <origin> use your camera and
    microphone?" (Block / Allow) over the active tab's card, with the page origin from CEF. A request
    from a frame of another origin is refused: the page around it would lend it its name. The prompt
    is not modal and follows the input rules of the protected content prompt below; Escape refuses. It
    waits while its tab is not the active one, and closes with its document. Requests at the same time
    share one prompt; if it then asks for more, its input delay starts again. The answer counts for the
    document, also when the page asks again. With "Remember for this site" it is stored per origin
    and storage (`site_devices`), listed in the settings and removed there, or with that storage's site
    data. Removing it does not stop a page that is using a device.
  - The names of the devices (#173): before a document got a camera or a microphone,
    `enumerateDevices()` gives it one nameless device of each kind. The renderer does this by itself
    (`crates/webview/src/device_names.rs`); it sends the browser process nothing. Where it cannot wrap
    the method (a frame that may not run scripts), it removes it, and if that fails too, it ends itself.
  - While a page uses the camera or the microphone (CEF says so), the chrome shows it with the page's
    origin, for tabs of every space: in the sidebar, or over the page in compact mode. Such a page is
    never discarded.
  - Notifications (#150): "Let <origin> show notifications?" (Block / Allow), for the page's own origin
    only, with the rules of the prompt above. Block and Allow are always remembered, in the same list;
    Escape refuses until the page goes. Chromium keeps its own copy of the answer in the profile:
    `suvo_webview::set_notifications` makes it follow the session, right after each commit of a page and when
    the user removes the site. That also resets Chromium's count of prompts without an answer, which would
    block the site for days without a trace in Suvo. The desktop shows the notifications, with the site's address added by Chromium.
    A page of an allowed site is never discarded. A click reaches the page and shows its tab (above).
    Not for notifications of a service worker: their click only reaches the worker.
  - A window that Chromium opens by itself (its settings, after "Settings" in a notification, or one an
    extension asks for) is closed before it loads anything (`unwanted_window_client` in `page.rs`).
  - Every other permission (location, clipboard read, screen capture, MIDI, …) is refused without a
    prompt.
  - Protected content (#89): a page's Widevine request (see the first process message above) shows "Play
    protected content on <origin>?" (Allow / Not now) over the active tab's card, with the
    page origin from CEF, at most once per page load, never once protected content is allowed,
    and not again for an origin answered "Not now" until the browser restarts. It is not modal.
    Because the page chooses when it appears, its buttons ignore clicks until it has been on
    screen, unmoved, for 750 ms, counted again when the window comes back; Enter and Space
    count only on a button focused after that (Escape answers Not now at once). The page learns
    nothing from the answer: its EME request fails as without a CDM. Allow is stored per
    profile (`protectedContent`) and takes effect at the next start; the command bar turns it
    off again, which removes the CDM at the next start.
  - File choosers: only after a user gesture (one chooser or download per gesture, within 5 s), from
    a tab on screen, one at a time. The app opens the system's file dialog (xdg-desktop-portal),
    never CEF's; its button names the main frame's origin from CEF ("Upload on https://…"; CEF does
    not say which frame asked, so a frame of another site is not named). It offers the types the
    field takes (#145) and always "All files"; the page's words for them are passed on only as plain
    MIME types and extensions, never as text. The page gets only the files the user chose, never
    folders (a notice says so, #176), and cannot open a save dialog (the File System Access pickers
    are off, `docs/privacy.md`). If the page goes away first, the choice goes nowhere.
  - Downloads (#100, decision 0007): one download per user gesture (mouse or key press sent to the
    page, or a user navigation), within 5 s; a second download from the same gesture or any download
    without one is refused in `CanDownload`, and the chrome shows a non-modal notice "Blocked a
    download from <origin>" (main-frame origin from CEF). Files go to the XDG download folder under
    a sanitised name (last path segment, no control, bidi or reserved characters, no leading dots,
    at most 200 bytes) that never overwrites an existing file; data goes to `<name>.part` until
    complete, and the `.part` file is deleted on cancel, failure or quit, and when its tab closes,
    which cancels the download (kept if only the final move fails, so a finished download is never
    lost); execute bits are cleared. The sidebar panel shows file name, origin (of the file URL; the
    page's for opaque URLs), progress and state. Nothing is opened automatically; "Open" exists only
    for finished files whose type does not run code and that have no execute bit, otherwise only
    "Show in folder". The list is kept in memory only.
    A tab a page opened only to download (`target="_blank"`: its page never commits) closes when the
    download starts, if its opener's tab is still there; its page stays alive, unseen, until the
    download ends. If that page does more than that (its opener navigates it and the new page
    commits), or its opener's tab, its space or its storage goes, it is closed and the download
    cancelled. Script its opener put into it runs until then, like in a hidden tab.
  - Sign-ins (HTTP authentication, #142): "Sign in to <origin>" with user name and password, drawn
    like a JS dialog over the tab's own slot, with the same focus rule. The origin is that of the
    refused request's URL from CEF; the server's own text (the realm) is never shown.
    - **Who may ask:** the origin of the page on screen, or of the address the tab's main frame is
      loading. A frame, image or request of any other origin is refused without a prompt (CEF names
      no frame, and its question would look like one of the page). It works after the user signed in
      to that origin in a tab of the same space.
    - **A proxy** that asks is named as such, by host and port, under the same rule.
    - Nothing replaces an open sign-in: until it is answered, the tab's JS dialogs are answered as
      if blocked and another sign-in is refused, so a page cannot swap in a `prompt()` that gets the
      rest of the password. Tab stays inside the dialog, and a page that gets the keyboard focus while
      its tab has a dialog passes it on to that: the page behind a sign-in still runs. Requests
      with the same origin and realm share one prompt. Sign-ins are counted and blocked per tab
      and origin like JS dialogs, but separately from them.
    - **No page gets the rest of a password:** if a sign-in that has the keyboard focus ends without
      the user (its page or opener navigated or closed it, or it crashed), the focus goes to the
      chrome, where Tab does nothing; no page, popup or later prompt takes it until the user clicks,
      presses Escape or uses a shortcut that moves the focus. While it
      has the focus, popups are refused.
    - Cancel shows what the server sent with its 401. A new load of the main frame
      (`Event::SignInReset`), a commit on another origin, a user navigation, closing the tab and
      quitting cancel it; so does a crash of the page. If only the request behind it ended (the page
      aborted it), CEF does not say so: the prompt stays until answered, and the answer goes nowhere.
      A tab with an open sign-in is not discarded.
    - The password field shows dots, also to assistive technology and input methods, and cannot be
      copied. Suvo saves and logs neither user name nor password; Chromium keeps them in memory, per
      storage, until it quits, so spaces with their own logins do not share them. Signing in counts
      as a user gesture, so a download behind it can start.
  - Certificate errors: an interstitial, no silent bypass.
  - A server on this computer that refuses the connection (`localhost`, `*.localhost`, loopback
    addresses): Chromium's error page says so, and the page is loaded again, once, when the server
    is there. Until then Suvo opens a connection to its port every second and closes it without
    sending anything, for a tab in the background too. Not for a page that came from a form, which
    would be sent again: that one keeps Chromium's words.
- **Separate logins (#10).** A space with its own `storage` runs its pages in its own CEF
  request context: cookies, site data, cache and permissions are never shared with another space.
  Popups and links opened in a new tab stay in their opener's space and storage. The profile
  hardening preferences are set and read back in every context before its first page; if one does
  not hold, the pages of that storage do not open (for the shared storage, a notice says why).
  The chrome asks before `MoveTab` into other logins,
  `ClearSiteData`, `ClearBrowsingData` and `DeleteSpace`; pages cannot trigger, cover or answer that question, and it
  takes every key while it is open (Escape still leaves fullscreen).
- **Discarded tabs.** A tab hidden for longer than the threshold (`SUVO_DISCARD_AFTER_SECS`,
  default 600, `0` turns it off; checked on a timer) loses its page: the webview is dropped and
  its browser closed without `beforeunload`, so its renderer memory is released. The model keeps
  the tab unchanged (URL, title, favicon, pinned, space, position) and the chrome dims it. Tabs
  restored from the session start this way: they load only when shown.
  - **Only showing a tab reopens it**, at the last URL its page committed in this run (the
    saved URL for a restored tab), never at a typed target that did not commit; the session saves the same URL. A discarded tab
    has no page, and nothing a page sends names it, so no page can wake it. Showing means a user
    action (activating it by click or keyboard, split view, closing the active tab next to it),
    with one page-caused case: a tab a page opened that closes itself (`window.close()`), if it
    was the active tab, shows its opener again if the opener is in the same space (it reloads if discarded); if the opener
    is gone or in another space, the next tab is shown as after Ctrl+W and reloads if discarded.
  - **A discard loses** what only the page held: back/forward history, scroll position, form
    state (typed text is protected below, changes made with the mouse only, such as checkboxes
    or selects, are not), `about:blank` content its opener wrote, and a live `window.opener`
    relationship (the reloaded page has no opener and cannot close itself).
  - **Never discarded:** visible tabs, fullscreen tabs, tabs with a pending JavaScript dialog or sign-in,
    tabs with a running download, tabs that use the camera or the microphone, tabs of a site that may show
    notifications, tabs that got dropped files,
    tabs whose current document played sound (CEF reports only the start of sound, so this
    holds until the next document), and tabs whose current document the user edited text in:
    printable characters, IME text, Backspace, Delete, cut or paste. CEF cannot tell whether a
    form holds unsubmitted input or a `beforeunload` handler would ask; keys that only move or
    scroll (arrows, Page Up/Down, Space, Enter, Tab) do not count. Sound and typing are reset
    when a new document commits. Pinned tabs are discarded like the others.
- **Images of hidden tabs.** Only the three tabs hidden last, and tabs with a pending JavaScript
  dialog or sign-in, keep the image of their page. The others free it (about 10 MB each in a 1280x800
  window) and stay loaded: shown again, their card is empty until CEF has painted (about 50 ms). It
  stays empty for as long as the page cannot paint: while its script is busy, until a dialog that
  opened after the image was freed is answered, and until a reload if the page crashed.
- **External protocols** (`mailto:`, `magnet:`, …) are never handed to the operating system in
  M1.
- **Context menus (#143)** are drawn by the chrome, never by CEF. A page that handles `contextmenu`
  itself keeps its own menu; script cannot open ours. Page-supplied text is plain text (the selection
  at most 1000 characters, 30 in the menu) and never contains a selection that may not be copied (a
  password). Links and images are offered only if their address follows the page-URL rule; they open in
  a new tab behind the page, like a middle click. Searching for the selection is always a search, also if
  it looks like an address.
  - It opens only for the user's last input to the page (right click, menu key, Shift+F10) and only while
    that page has the keyboard focus: a page that answers after any other click, key, text or wheel in it,
    or after losing the focus, gets no menu.
  - It never opens over a dialog, sign-in or question on screen, nor over the command bar, the settings,
    the menu of a tab, the space panel or the Vim keys, and closes when one of them appears,
    when its page navigates or crashes, or when its tab is no longer shown. The input delay of the protected content prompt starts again when it closes.
    The menu of a tab and the space panel restart it too, and hold the keyboard focus
    themselves. The menu copies the tab's own address, without user info.
  - The page keeps the focus but gets no key or text while the menu is open, nor the click or the wheel
    that closes it. A page only sees keys and buttons come up that it saw go down.
  - Cut, copy, paste and select all act on the frame the menu was opened in, and only while that still has
    the same document: another page never gets the clipboard.
- **Drag and drop.** Data dragged out of a page onto the chrome is untrusted (URLs follow the
  page-URL rule, text is never executed). Chrome-internal data (tab ids) is never dropped into
  a page. Files from another program can be (#144): while they are over a page it learns only their number
  and types, and it gets exactly those files when the user lets go, to read, without a path or lasting
  access. A page that does not handle the drop stays as it is; no tab opens a `file:` URL. The page gets all
  files or none: with a folder, a name that is not valid UTF-8, or a list longer than GPUI reads (4 KiB,
  about 40 files), nothing is dropped and a notice says why. A page that files were dropped on is not
  discarded, whatever it did with them.
- **Spoofing.** Titles, tooltips and status text are stripped of control and bidi characters
  and length-capped; the target of a link is shown inside its own page, without user info; custom cursors are size-limited; hosts are shown in punycode when mixed
  scripts could mislead. A popup shows `about:blank`, which its opener can write, until the
  address it asked for commits. Meanwhile it shows the opener's
  origin (of the frame that opened it) as its address, label and tile, ignoring the title and favicon
  the opener wrote; that title is not kept for later either. An `about:blank` or `about:srcdoc`
  frame counts as the nearest frame around it with a URL of its own; a popup opened by such a
  popup shows the same origin. The command bar lists tabs the same way and shows no URL's user info;
  opened on such a popup it is empty, because Enter on that origin would leave the popup.
- **Service workers.** The shield also checks the requests a service worker makes. They belong to
  no page, so no tab counts them.
- **Blocking off for a site.** The page's address in the tab decides, not the frame that asks: an
  embedded frame of such a site is blocked as before on other pages. A document without
  an address of its own (an empty popup the site wrote into) counts as its opener's. A service worker has no page:
  its own origin counts. `ClearBrowsingData` empties the list, and its question says so.
- **Collapsing blocked elements.** When the shield blocks an image, frame, object, media or
  plugin request, the app runs a script in the frame that holds the element (the parent of a
  blocked `<iframe>`) that hides the elements loading that URL, as uBlock Origin does, and stops
  listening for them after four seconds. After a redirect it is the URL first asked for, which the
  element has, not the blocked one. Like the cosmetic CSS script it runs in the page's main world
  and reports nothing back; the only page-derived data in it is that URL, escaped as a JavaScript
  string literal and kept where the page cannot read it.

## State (model → chrome)

`suvo_model::State` is the single source of truth: `active_space_id`, `compact`, `spaces`,
`shield` (`enabled`, `off_sites`, `blocked_on_active_tab`), `protected_content`, `new_versions` and `security_updates`
(bools, saved only when true), `glass` (bool, default `true`, saved only when false: the desktop
shows faintly through the window ground), `shared_storage`, `onboarding` (the first-run screen is
open; true only for a profile without a readable session), `developer_mode` (bool; off is Everyday mode, which
hides developer-only UI), `vim_mode` (bool) and `search_engine` (`duckDuckGo`, `startpage`, `brave`, `kagi`,
`google`) and `appearance` (`light`, `dark`, `desktop`: the colours of the window, `desktop` follows the
desktop's setting; pages are not told), the last five also omitted at their defaults. `site_devices` holds the remembered answers about
camera, microphone and notifications (each: `storage`, `origin`, `allowed`, `blocked`, and `notifications`,
a bool omitted while not answered; the list is omitted when empty); an entry goes with its storage. `extensions` holds the unpacked
extensions the user added: only each `folder` is saved, the app reads `info` (`name`, `version`, `access`) from
the manifest at every start and sets `loaded`; `extension_removed` is in memory only. Each `Space` has `id`, `name`, `color`
(`#rrggbb`), `icon`, `pinned` and `tabs` (each `Tab`: `id`, `url`, `title`, `favicon`,
`loading`), `active_tab_id`, `split`, `bookmarks` (each: `id`, `url`, `title`; `http(s)` only)
`history` (bool, default `true`; whether the space records history) and `storage` (a UUID: the
space's own logins and site data; `None`: it uses `shared_storage`, which is `None` for the
engine's default storage). `history`, `storage` and `shared_storage` are omitted from
the JSON at their defaults; `bookmarks` are in `bookmarks.json` instead (decision 0006). A value that
cannot be read costs only itself: the rest of the session stays. A storage id that is damaged or used twice is replaced on load. The app owns it; the chrome renders from a read-only
view of it and re-renders after every change. `closed` holds the last 25 tabs the user closed (`http(s)`
only) for `ReopenTab`: in memory only, never in the session file. A tab a page closed, or that closed for
its download, is not kept. `ClearHistory` (any range) and `DeleteSpace` drop the space's entries,
`ClearSiteData` those of every space with the same logins, `ClearBrowsingData` all. Icons are one of `home`, `work`, `code`, `star`,
`heart`, `book`, `music`, `globe`. `split` is `None` or left tab, right tab and a `ratio` in
0.2–0.8. Split view is **visible** only while the space's `active_tab_id` is the split's
left or right tab; activating any other tab shows that tab alone and keeps `split` stored, so
returning to one of its tabs shows the split again. `url` is a serialized WHATWG URL
(`https://example.org/`, punycode host). `favicon` is `None` or a `data:` URL produced by the
app; the chrome never loads remote images and draws a favicon only as an image, never as a
document.

## Commands (chrome → app)

The chrome emits a `suvo_model::Command` as a GPUI event that the app subscribes to; the
app calls `State::apply(command)`. On
`Err(ModelError)` the state is unchanged and the chrome shows the error's `Display` text as a
toast. On `Ok(effect)` the app executes the `Effect` on the webviews and the chrome re-renders.

| Command | Fields | Effect |
|---|---|---|
| `Navigate` | `input` | URL if it parses as one (scheme added if missing), else a search, in the active tab (new tab if none) |
| `NewTab` | `input?` | open a tab in the active space and make it active |
| `ActivateTab` / `CloseTab` | `tab_id` | |
| `ReopenTab` | — | open the active space's last closed tab again at its old place; without one, `NothingToReopen` |
| `MoveTab` | `tab_id`, `to_space_id`, `index`, `pinned` | reorder, pin/unpin, move between spaces; `index` counts within the target list (`pinned` or `tabs`) and is clamped |
| `NewSpace` | `name`, `color` (`#rrggbb`), `icon`, `isolated` | create and activate; `isolated` gives it its own logins, fixed from then on |
| `ActivateSpace` / `DeleteSpace` | `space_id` | deleting the last space is an error; its storage is deleted when no other space uses it |
| `ClearSiteData` | `space_id` | the space (and every space sharing its logins) gets a new, empty storage; the old one is deleted |
| `UpdateSpace` | `space_id`, `name?`, `color?`, `icon?` | |
| `SetCompact` | `compact` | |
| `Split` | `Some(split)` or `None` to leave split view | also changes `ratio` |
| `GoBack` / `GoForward` / `Reload` / `ReloadUncached` | — | on the active tab |
| `Zoom` | `zoom` (`In`, `Out`, `Reset`) | one step on the active tab; Chromium keeps the zoom per site |
| `Print` | — | the active tab, through the system's print dialog; one dialog at a time |
| `OpenDevTools` | — | DevTools for the active tab |
| `SetShield` | `enabled` | for the whole browser |
| `SetSiteShield` | `site`, `enabled` | for the pages of one site (`shield_site`: the host without `www.`, on any port, in every space) and all their frames; the active tab is loaded again if it shows the site and is not loading it yet anyway; other open pages of it follow with their next requests |
| `ToggleBookmark` | — | bookmark or unbookmark the active tab; `http(s)` only, else `NotBookmarkable` |
| `SetHistory` | `enabled` | history on or off for the active space |
| `ClearHistory` | `range` (`lastHour`, `lastDay`, `all`) | for the active space |
| `SetProtectedContent` | `enabled` | Widevine opt-in for the profile; takes effect at the next start |
| `SetVimMode` | `enabled` | Vim mode for the whole browser; takes effect at once |
| `ForgetSiteDevices` | `storage`, `origin` | Removes the remembered answers about camera, microphone and notifications for the site; its open pages have to ask again |
| `SetGlass` | `enabled` | see-through window ground for the whole browser; takes effect at once |
| `SetSecurityUpdates` | `enabled` | opt-in to CRLSet and certificate data from Google (#29); off stops requests at once, on takes effect at the next start |
| `SetNewVersions` | `enabled` | opt-in to asking GitHub for new versions (#191); takes effect at once |
| `SetDeveloperMode` | `enabled` | Developer or Everyday mode |
| `ChooseExtension` | — | the app shows the folder dialog and sends `AddExtension` |
| `AddExtension` | `folder`, `info` | from the app only; loads at the next start; `ExtensionFolder` for a path that is not absolute or has a comma, `ExtensionKnown` for one in the list |
| `RemoveExtension` | `folder` | gone at the next start; the folder stays |
| `SetSearchEngine` | `engine` | where the next search goes |
| `SetAppearance` | `appearance` | light or dark window, or like the desktop; takes effect at once |
| `ClearBrowsingData` | — | every space gets a new, empty storage and the whole history is deleted; tabs and bookmarks stay |
| `FinishOnboarding` | — | the first-run screen closes for good |
| `OpenSettings` | — | the chrome opens its settings page; never reaches the app |
| `UpdateFilterLists` | — | download the shield's filter lists and block with them at once; a toast says how it ended |
| `Import` | `source_id`, `space_id` | copy the bookmarks and history of another browser's profile on this machine into the space (#101) |
| `ContentBounds` | `x`, `y`, `width`, `height` | the pages' area of the content card, below the bar with the address, in logical pixels relative to the window; in split view it holds both halves and the gap |

Find in page is not a `Command`, because it changes no state: the chrome emits `FindAction { tab_id,
kind }` with `Search { text, forward, step }` (`step`: the next or previous match of the same text;
an empty text: end) or
`Close`, and the app calls `Page::find` and `Page::stop_finding`.

The context menu is not a `Command` either: the app opens it with `Chrome::open_page_menu` and the chrome
answers once with `PageMenuReply { tab_id, action }`, without an action if it was closed.

## Effects (app → webviews)

`Load { tab_id, url }` (create the tab's webview if it has none), `Closed { tab_ids }` (destroy
those webviews), `GoBack`, `GoForward`, `Reload`, `ReloadUncached`, `Zoom`, `Print`, `OpenDevTools` (each with `tab_id`),
`ContentBounds`, `SendState` (only re-render), `UpdateFilterLists` (the app owns the lists; no
state changes, and it tells the chrome when they were last updated with `set_filter_lists`), `Import {
source_id, space_id }` (below) and `ClearHistory { space_id, range }` (the app
owns the history store and deletes the matching visits). The app lays nothing out itself: the chrome
draws the webview of each visible tab in its content card (split view: one card per half, sized by
`ratio` with an 8 px gap) and GPUI lays them out, so `ContentBounds` needs no action.

The chrome emits `ListImportSources` when the settings open, and the app answers with
`Chrome::set_import_sources`. Only then, and for the first-run screen, does it look for other browsers.
`Import` names one of those sources. The app reads it on another thread, adds the result with
`State::import_bookmarks` and `History::import`, and reports with `set_import_status`; a second import
while one runs is refused. If the user clears the history meanwhile, the import adds none.

After `MoveTab`, `ClearSiteData`, `ClearBrowsingData` and `DeleteSpace` the app compares the storages before and after:
it closes the pages of tabs that now use another one (visible tabs open again at once, others when
shown) and deletes the storages no space uses any more.

## Events (webview → app)

From CEF callbacks, applied to the tab with `State::tab_mut`: address change (committed URL),
title change, favicon (`FaviconChanged`: the PNG, which the app makes a `data:` URL, and `page_url`, the
main frame's URL read before the icon's download starts), loading start/stop, `Shown` (a load ended: the URL on
screen, for an error page the one that failed; only for the address above the page, never saved), blocked
request count from `shield` (`BlockedCount`: distinct URLs on the current page), popup
requests (`Popup`, with `opener_url`: the URL CEF reports for the opener's frame), links opened in a new tab, fullscreen changes, JS dialogs, `DeviceRequest` (`origin`, `devices`; dropping it refuses), `DevicesInUse` and `DevicesReset` (a new document: open requests and answers are void), `ContextMenu` (what is under the pointer) and `ContextMenuReset` (a new document), `DialogReset` (CEF
dropped the pending dialog), `SignIn` (dropping it cancels) and `SignInReset`, `FileChooser` (`page_url` from CEF, `multiple`; dropping it chooses
nothing), `ProtectedContentRequested` (`page_url` from CEF, `load`: the page
load, unique across webviews), `NotificationClicked` (`page_url` from CEF: a click on a notification of the page, see Trust), `FindResult` (`count`, `active`), `FindReset` (a new document replaced the searched one), `Shortcut`
(find, reload, zoom, print, back or forward: a shortcut the page did not use), `PrintRequested` (`window.print()` or
a frame's, only after the user did something in the tab: a click, a key press or an address opened, one
dialog each, as for a download; also the answer to `Print`. The page's script waits until the app has
Chromium write the PDF, which the app gets as an open file already deleted from the disk, or drops the
request, as for a hidden tab or while another dialog is open), `Crashed` (the renderer died: a toast; the page is never reloaded on its
own) and `Closed`. A page's `window.close()` closes its tab only if a
page opened that tab (popup or link opened in a new tab); otherwise the webview cancels the close. Every event is untrusted data under the Trust
rules. A popup is checked against the page-URL rule and arrives with its own CEF browser; the
app adds it as a tab in the opener's space without going through `NewTab` or `resolve_input`
with `State::open_page_tab`.
