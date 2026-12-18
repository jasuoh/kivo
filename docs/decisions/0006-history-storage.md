# 0006 – History is stored as JSON lines; bookmarks live in the session

- **Date:** 2026-12-18
- **Status:** proposed (issue #99, part of #12)
- **Deciders:** Jakob (written down with Claude Code; the owner confirms in the PR review)

## Context

Local history (#99) needs a file in the profile that survives crashes, stays bounded and is
searched from the command bar on every keystroke. The two options were JSON lines with
`serde_json` (already a dependency) or SQLite through a new dependency (`rusqlite` with a bundled
SQLite: a C build and about 1 MB more binary). The history is small by design: at most 20,000
visits and 90 days, a few MB, which fits in memory and is searched there in well under a frame.

## Decision

History is a JSON-lines file, `history.jsonl` in the profile (0600): one visit per line,
appended with one write per visit; clearing and pruning rewrite it atomically (temp file,
fsync, rename). On load, lines that do not parse (a torn last line after a crash) are skipped
and the file is rewritten clean. Limits: 20,000 visits and 90 days (`MAX_HISTORY_VISITS`,
`MAX_HISTORY_AGE_SECS` in `crates/model/src/history.rs`). Bookmarks are few and part of the
browser state, so they live in each space of `session.json`, written like the rest of the
session.

## Consequences

No new dependency and no C build. Every search walks all visits in memory: fine at 20,000, to be
revisited if import from other browsers (#12) needs far bigger histories (then SQLite with FTS
is the next step). A title that arrives after a visit is appended as a second line for the same
visit (merged on load), so the file grows a little faster than the visit count until the next
rewrite. Only spaces with history on are recorded; deleting a space deletes its history.
