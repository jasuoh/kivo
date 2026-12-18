# 0003 – Packages ship the filter lists; updates only on request

- **Date:** 2026-12-18
- **Status:** accepted (owner, 2026-12-18, issue #79)
- **Deciders:** Jakob (owner decision on #79; written down with Claude Code)

## Context

The shield blocks only what its filter lists name, and `scripts/package.sh` shipped none, so an
unpacked package blocked nothing. Fetching lists at first start or in the background would break
the privacy promise that the browser sends no request the user did not cause (`IDEA.md`,
`docs/privacy.md`). The five lists (`data/README.md`) are about 6.6 MB unpacked and about 1 MB
in the `tar.xz`; the package budget is 360 MB unpacked / 120 MB compressed (`docs/size.md`).
uBlock Origin's lists are GPLv3, EasyList and EasyPrivacy are GPLv3 or CC BY-SA 3.0 (dual).

## Decision

The release package ships the filter lists in `browser/filters/`, with the GPLv3 text and a
CREDITS file naming each list's source and authors (EasyList and EasyPrivacy are distributed
under their GPLv3 option). Lists change only when the user asks for an update; the browser never
downloads them on its own.

## Consequences

Blocking works offline from the first start and the package stays within budget. The shipped
lists age with the package: until the user updates them, blocking is only as fresh as the release
(tracked in the follow-up issue "shield: update filter lists on request": a button/command, no
background fetch). Release builds need the lists at package time (`FILTERS_DIR`), and the first
start compiles them into the profile's `shield.dat`, which costs startup time once (`docs/size.md`).
