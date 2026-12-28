# 0015 – Importing from other browsers: SQLite for reading, a copy of the files

- **Date:** 2026-12-28
- **Status:** proposed (issue #101, part of #12)
- **Deciders:** Jakob (written down with Claude Code; the owner confirms in the PR review)

## Context

Chrome, Chromium, Brave and Firefox keep their history, and Firefox its bookmarks too, in SQLite
databases that a running browser locks and writes to. Decision 0006 avoided SQLite for our own
history. Reading these files without it would mean a parser of our own, also for the write-ahead log,
which holds what a running browser wrote last.

## Decision

`crates/import` reads them with `rusqlite` and its bundled SQLite. It copies the database with its
`-wal` and `-journal` files into a private folder of our profile, opens only the copy and deletes it.
Our own storage stays as in 0006.

An import takes the bookmarks as a flat list and the pages shown in the last 90 days. It never removes
anything: visits fill the history up to its limit of 20,000, bookmarks a space up to 10,000.

## Consequences

One more C library in the binary (public domain), built from source with the C compiler that the
build needs anyway. The folders of the bookmarks are lost, because Suvo has none. The file formats
belong to the other browsers and can change: Chrome moved the bookmarks of signed-in users to
`AccountBookmarks` in 2025. If the bookmarks cannot be read, that is reported and the history is imported anyway, and the other
way round.
Edge, Vivaldi and Firefox profiles outside the usual folders are not found.
