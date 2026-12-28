# Pitfalls

Real incidents only, append-only. No speculation, no general advice: if it did not happen
in this repo, it does not go here. Newest entry at the bottom.

Format:

```markdown
## YYYY-MM-DD – short title

- **Symptom:** what we saw (error text, behavior)
- **Cause:** what actually caused it
- **Fix:** what we changed (PR/commit)
- **Prevent:** rule, check or test that stops it from happening again (optional)
```

## 2026-12-15 – Two green PRs broke main together

- **Symptom:** after #38 (Rust chrome) and #42 (WHATWG URLs) were merged one after the other, the
  `rust` job on `main` failed: three `browser-chrome` tests expected `https://example.org`, the
  model now returned `https://example.org/`.
- **Cause:** each PR was green against its own base and they had no textual conflict; #42's CI ran
  before #38 was on `main`. Before merging #42 only `cargo test -p browser-model` was run on the
  combination.
- **Fix:** #46 updated the three assertions.
- **Prevent:** when `main` has moved since a PR's last CI run, merge `origin/main` into the branch
  and run the whole-repository test command (AGENTS.md section 2) before merging, not only the
  PR's own crate.

## 2026-12-15 – Every CEF `set_preference` failed silently

- **Symptom:** `set_preference` returned 0 with an empty error for every hardening preference,
  although `has_preference` and `can_set_preference` returned 1; none of them took effect (#49).
- **Cause:** cef-rs `CefString::default()` converts to a null `cef_string_t*`. Passed as the
  `string_byref` error out-parameter, it makes CEF's C-to-C++ wrapper return 0 without calling
  `SetPreference` at all.
- **Fix:** #52 passes a pointer to a real, empty `cef_string_t` (`call_with_error` in
  `crates/webview/src/runtime.rs`) and reads every preference back after setting it.
- **Prevent:** never pass `CefString::default()` as a CEF out-parameter; the test
  `error_out_parameter_is_never_null_and_is_read_back` guards `call_with_error`.

## 2026-12-23 – The session was never saved while a page kept changing its title

- **Symptom:** with a page open that changes its title all the time, a crash lost all new tabs and
  bookmarks.
- **Cause:** the save waited for a quiet moment, and every change restarted the wait.
- **Fix:** #140 saves a fixed time after the first unsaved change.
- **Prevent:** a delay that a page can restart needs an upper limit.

## 2026-12-23 – Requests of service workers passed the shield

- **Symptom:** a tracker loaded by a site's service worker reached the server, while the same
  request from the page was blocked.
- **Cause:** such requests belong to no browser, so CEF never asks the handlers of the `CefClient`.
- **Fix:** #140 adds a resource request handler to the request context
  (`crates/webview/src/storage.rs`).
- **Prevent:** `scripts/check_filter_update.py` checks a service worker in the shared storage. Spaces
  with their own storage were checked by hand only (#148 adds them).

## 2026-12-23 – A Google API key from the environment reached Chromium

- **Symptom:** `GOOGLE_API_KEY` was in the environment of every child process, although
  `docs/privacy.md` said it is removed.
- **Cause:** the list of variables to remove was used only in a test, never at the start.
- **Fix:** #140 removes them first thing in `main`.
- **Prevent:** check a privacy promise in the running browser (`/proc/<pid>/environ` of the
  child processes, the network log), not only the list behind it. #148 plans a script for that.

## 2026-12-23 – Closing the empty tab of a download cancelled the download

- **Symptom:** a `target="_blank"` download link left an empty tab; closing it ended the download.
- **Cause:** a CEF download ends with the browser that started it.
- **Fix:** #140 closes the tab but keeps its browser until the download is done, and ends it if it
  does anything else.

## 2026-12-23 – Refusing folder dialogs did not stop `showDirectoryPicker`

- **Symptom:** the page's folder picker arrived in CEF's `OnFileDialog` as a plain "open file"
  request, so refusing the folder mode had no effect.
- **Cause:** CEF does not tell the File System Access pickers apart from a file field there.
- **Fix:** #141 switches the pickers off (`--disable-blink-features=FileSystemAccessLocal`); sites
  fall back to the file field.

## 2026-12-23 – The network check failed at random with an unreadable log

- **Symptom:** `scripts/check_network.py` sometimes could not parse Chromium's network log.
- **Cause:** stopping the browser cuts the log off: in the middle of the last event, or in the data
  Chromium writes behind the events.
- **Fix:** the reader accepts a log cut off in either place (#125, #127).

## 2026-12-23 – False conflicts after a stacked PR was squash-merged

- **Symptom:** after the lower PR of a stack was squash-merged, merging `main` into the upper branch
  showed conflicts in lines nobody had changed twice.
- **Cause:** the squash commit has no common history with the commits it was made from.
- **Fix:** we compared the trees; the squash commit's tree was the same as that of the lower branch
  already merged in. Only then `git merge -s ours <that commit on main>`.
- **Prevent:** `-s ours` throws the other side away: never use it without comparing the trees first
  (`git diff <squash commit> <last commit of the lower branch>` must be empty), and never on a newer
  `main`.

## 2026-12-23 – Every CI job red without running

- **Symptom:** all jobs of `ci`, `app` and `docker` failed within seconds, without a log.
- **Cause:** GitHub did not start them. The annotation says "recent account payments have failed or
  your spending limit needs to be increased".
- **Fix:** none in the repository. The checks run locally, see `docs/workflow.md`, "When GitHub starts
  no CI jobs".
- **Prevent:** read the annotation of a red job before looking for a bug.

## 2026-12-23 – A third of the downloads from links in a new tab got lost

- **Symptom:** a link with `target="_blank"` to a file: the download showed as cancelled in about one
  of three cases, sometimes with a complete `.part` file left over. The unit tests and single live
  tries passed; only the endurance test showed it.
- **Cause:** such a tab closes and its page stays hidden until the download ends or the page does
  anything else. Page and download events come through two channels, so the start of loading and the
  empty title of the navigation that became the download could arrive after it and counted as
  "anything else".
- **Fix:** `ends_download_page` ignores both; a new page still ends it when it commits. Not fixed: a
  `.part` file can still stay when a tab closes in the moment its download finishes.
- **Prevent:** never take the order of events from two channels for granted, and try timing-dependent
  behaviour at least 20 times.

## 2026-12-23 – CEF's find neither went to the first match nor scrolled

- **Symptom:** `BrowserHost::find` reported "0 of 3" for a new search, and going on to a match outside
  the view did not scroll there.
- **Cause:** CEF 158 passes its arguments to Chromium's `StartFinding` one place off: `find_next` means
  "go to a match", and "scroll to the match" is always off. Fixed in CEF 160.
- **Fix:** `crates/webview/src/find.rs` always passes `find_next` and scrolls with a wheel event,
  once per search or step: Chromium reports again with the old position when a frame comes or goes. A
  page that handles the wheel itself (a map in the middle of the view) may swallow it.
- **Prevent:** drop the wheel event with the update to CEF 160 (`docs/workflow.md`, "Updating CEF").

## 2026-12-23 – GPUI ignored a file drop after a key press, and took a late one for a new drag

- **Symptom:** files dropped into a page after typing did nothing, without a notice (found in the review
  of #177; the check script had moved the real pointer, which hid it). And when the other program sent its
  list only after the drop, the next click gave the files to the page.
- **Cause:** in GPUI 0.3 `is_hovered` and `on_drop` are false while the last input was the keyboard, and a
  file drag does not change that. On X11 it makes a drag of every list that arrives, also after the drop.
- **Fix:** #177: `crates/webview/src/view.rs` uses `is_hovered_at` and takes the drop itself, and any press or
  move without a button ends such a drag.
- **Prevent:** a script that plays another program must behave like it: `scripts/drag_source.py` holds the
  pointer. Try input features once with the keyboard used right before.

## 2026-12-23 – A copied `CefStringList` is empty

- **Symptom:** the upload dialog offered no file types although CEF passed them.
- **Cause:** in the `cef` crate, `clone()` of a list that CEF owns gives one that reads as empty.
- **Fix:** #179: `std::mem::take` in `on_file_dialog` (`crates/webview/src/page.rs`).
- **Prevent:** check what leaves the browser (here the call on D-Bus), not only the function before it.

## 2026-12-28 – A complete `.part` file stayed after its tab closed

- **Symptom:** the last point of the entry on lost downloads (#157): 6 of 534 small downloads left a
  complete `.part` file when their page closed the moment they started. The list said "Cancelled".
- **Cause:** Chromium gives a download its `.part` name on another thread. If the browser closes just
  before that, Suvo deletes a file that is not there yet, and CEF reports nothing about it any more.
- **Fix:** `delete_late_part` (`crates/webview/src/download.rs`) looks again for three seconds and keeps the
  name taken meanwhile, so it never deletes the file of another download.
- **Prevent:** when CEF stops reporting on something, Chromium may still be working on it.

## 2026-12-28 – Of two downloads in two spaces one got lost

- **Symptom:** with a download running in each of two spaces with their own logins, one vanished from the
  list and its complete file kept the name `.part`. Found by reading, then seen in the running browser.
- **Cause:** CEF counts download ids per storage, so both had the id 1. Suvo kept one entry for each id.
- **Fix:** Suvo gives each download its own id (`new_id` in `crates/webview/src/download.rs`).
- **Prevent:** an id from CEF is only unique within its request context, unless its header says otherwise.
