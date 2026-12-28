# 0014 – Name: Suvo

- **Date:** 2026-12-28
- **Status:** accepted (owner, 2026-12-28); supersedes [0010](0010-name.md)
- **Deciders:** Jakob; candidates and collision checks with Claude Code

## Context

The owner wanted a different name than Kivo, short, with open vowels and a Nordic sound. Nothing has
been released yet, so a rename costs users nothing. Rejected after checks: Loma (sounds like Proton's
Lumo), Senza (Synamedia's developer platform with a cloud browser), Sotto and Fermata (existing
ad blocker, secret manager and DevTools extension), Holm (Holm Security), Vilo (Wi-Fi product, close
to the browsers Veilo and Lilo). Runners-up: Suvi, Havu, Ravno.

## Decision

The product is called **Suvo**, said "SOO-vo": Finnish *suvi* (summer) blended with Kivo. Everything
is renamed at once: user interface, binary, crates (`suvo-*`), `SUVO_*` environment variables
(without a fallback), profile folder, release archive, scripts and docs.

## Consequences

An existing profile named `kivo`, or the older `browser-dev`, is moved to `suvo` once, at the first
start. Unchanged: the container's `browser-dev` cache names (0010), and the work folder of
`spikes/cef-codecs` (`~/kivo-cef`), where a new name would orphan a very large build. Links keep
`jasuoh/kivo` until the owner renames the repository; GitHub redirects them afterwards. The logo is
a placeholder (the existing window mark and a new wordmark) until the owner picks one.
On 2026-12-28 a web search found no product called Suvo, and the name was free on crates.io and npm.
Trademark and domain checks are the owner's before a public release.
