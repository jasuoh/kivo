# 0008 – Releases are tag-built drafts with checksums; signing comes later

- **Date:** 2026-12-19
- **Status:** accepted (issue #17, first slice; #115 and #138). The draft step has not run on GitHub yet
- **Deciders:** Jakob (written down with Claude Code)

## Context

A security-first browser has to ship Chromium fixes within days, so building a release must be
one command, not a manual afternoon. The product name, the signing key and the update channel
are not decided yet, and a published release cannot be taken back once people downloaded it.

## Decision

Pushing a tag `v*` builds the Linux package in CI (`.github/workflows/release.yml`, the same
release build and `scripts/package.sh` as the `package` check) and creates a **draft** GitHub
release with `kivo-linux-x86_64.tar.xz` and `SHA256SUMS`. A person checks and publishes the
draft. Only the job that creates the draft gets `contents: write`; the build job stays read-only.

Addition 2026-12-23: the build is one script, `scripts/release.sh`, so a release does not depend on
GitHub Actions. `make release` runs it in the pinned Ubuntu 24.04 image and a person creates the
draft from the result ([`workflow.md`](../workflow.md#releasing)).

Addition 2026-12-23: the workflow refuses a tag whose commit is not on `main`, so nobody
releases unmerged work by mistake. It does not stop someone with write access on purpose: a tag runs
the workflow file of its own commit. Pull requests that change the release build run the build job, never
the draft job.

## Consequences

Releasing is tag, wait, check, publish. Checksums catch broken downloads but do not prove who
built the file: signed artifacts and a signed update manifest (minisign; the key is an owner
secret outside the repository) follow in later slices of #17, together with AppImage/Flatpak,
the CEF update bot and auto-update.
