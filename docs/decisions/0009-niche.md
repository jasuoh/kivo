# 0009 – Primary niche: privacy-first browser for web developers, Linux first

- **Date:** 2026-12-19
- **Status:** accepted (owner, 2026-12-19)
- **Deciders:** Jakob (owner decision); analysis with Claude Code and Gemini

## Context

"Private browser with spaces" alone is not a niche: Zen, Tarn, Brave and others claim it
([`docs/market/competitors.md`](../market/competitors.md)). None combines real Chromium, the complete
Chrome DevTools, a calm native UI and no AI, crypto, account or telemetry. Arc shuts down on
2026-12-22; it never ran on Linux, so its users need our macOS (or a Windows) build first.

## Decision

Primary niche: **web developers who care about privacy, Linux first**, positioned as "Real Chromium.
Full DevTools. Zero background noise." Former Arc users follow once macOS ships (#18). Focus:
issues #10, #13, #97/#94, #81, #17 (release pipeline). Not built: AI of any kind, accounts or sync, an
anti-fingerprinting arms race.

## Consequences

Every feature is judged by "does a web developer who cares about privacy need this?". #16 (local
agent control) no longer fits as written and is rewritten or closed; #20 (landing page) follows
this positioning. Claims we make must be reproducible from the repo (sizes, requests, timings),
and known gaps (no macOS, no extensions, no auto-update) are stated up front. Risk: developers
expect their Chrome extensions and password manager on day one, which depends on #97.
