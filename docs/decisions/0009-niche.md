# 0009 – Primary niche: privacy-first browser for web developers, Linux first

- **Date:** 2026-12-19
- **Status:** accepted (owner, 2026-12-19)
- **Deciders:** Jakob (owner decision); analysis with Claude Code and Gemini

## Context

The base works (Chromium via CEF, native Rust UI, verified zero background requests, blocking,
spaces, split view, downloads, history). "Private browser with spaces" alone is not a niche:
Zen, Tarn, Brave and others already claim it ([`docs/market/competitors.md`](../market/competitors.md)).
What none of them combine is real Chromium with the complete Chrome DevTools, a native design-first
UI and no AI, crypto, accounts or telemetry. Arc shuts down on 2026-12-22 and sends its users
to the AI-first Dia, but Arc never ran on Linux, so its users are reachable only with a macOS build.

## Decision

The primary niche is **web developers who care about privacy, on Linux first**. Positioning:
"Real Chromium. Full DevTools. Zero background noise." Former Arc users are a secondary audience
once macOS ships (#18). Everyday features stay simple for normal users; developer features live
in developer mode (#11).

Next three months, in this order of weight: isolated spaces (#10), production guard (#13),
extensions and password managers (#97, #94), a quiet-network proof anyone can run in a minute
(#81), Linux packages (#17). Deliberately not built: AI features of any kind (local included),
an account or cloud sync (config export as files instead), an anti-fingerprinting arms race.

## Consequences

Every feature is judged by "does a web developer who cares about privacy need this?". #16 (local
agent control) no longer fits as written and is rewritten or closed; #20 (landing page) follows
this positioning. Claims we make must be reproducible from the repo (sizes, requests, timings),
and known gaps (no macOS, no extensions, no auto-update) are stated up front. Risk: developers
expect their Chrome extensions and password manager on day one, which depends on #97.
