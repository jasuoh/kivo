# 0007 – Downloads: one per user gesture, no prompt, a notice when blocked

- **Date:** 2026-12-19
- **Status:** proposed (issue #100, part of #12)
- **Deciders:** Jakob, the lead (written down with Claude Code; the owner confirms in the PR review)

## Context

Until #100 every download was refused (`NoDownloads`). The issue asked whether the chrome should
ask before the first download from an origin. A prompt on every first download trains people to
click "Allow"; the real risk is a page that starts downloads on its own or in a loop.

## Decision

- No prompt for a download that follows a user gesture. A gesture is a mouse button press or key
  press sent to the page, or a navigation the user started (address bar). One gesture allows
  one download, within 5 s (Chromium's transient activation lifespan); the download uses it up.
  A popup that the gesture opened shares it, so a download link with `target="_blank"` works; it is
  still one download for the two pages.
- A second download from the same gesture, or any download without a gesture, is refused in
  `CefDownloadHandler::CanDownload`. The chrome shows a non-modal notice (the toast)
  "Blocked a download from <origin>", with the page's main-frame origin from CEF.
- No per-origin permission store in this change; if a site legitimately needs several files
  per click, a per-origin "allow multiple downloads" choice is a later issue.
- Files go to the XDG download folder (`XDG_DOWNLOAD_DIR` in `user-dirs.dirs`, else
  `~/Downloads`) under a sanitised, unique name; nothing is ever opened automatically.
  "Open" exists only for finished files whose type does not run code and whose execute bit is
  clear; everything else gets "Show in folder" only.
- The download list lives in memory for the current run only.
- A download belongs to its tab: closing the tab (or deleting its space) cancels it, and the list
  says so. A hidden tab with a running download is not discarded. A link that opens a new tab only
  to download (`target="_blank"`) leaves no empty tab: it closes at once and its page stays alive,
  unseen, until the download ends, its opener loads another page in it, the tab that opened it is
  closed or its space or site data is deleted.
- A running download is written to `<name>.part` next to its final name and moved there (exclusive
  create, then rename; never over an existing file) only when complete. Cancel, failure and quit
  delete the `.part` file; if the move fails the `.part` file is kept and the download shows as
  failed. A crash or kill leaves the `.part` file behind: there is no cleanup at the next start.

## Consequences

Click-to-download works without friction; drive-by and looping downloads are stopped and
visible. A site that offers several files behind one button gets only the first. "Save link as"
does not exist yet (the page context menu is off); when it comes it counts as a gesture.
