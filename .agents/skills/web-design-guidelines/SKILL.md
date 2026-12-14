---
name: web-design-guidelines
description: Review UI code (HTML, CSS, JSX/TSX, Vue, Svelte) against a checklist for accessibility, focus states, forms, animation, typography, performance, navigation, dark mode and i18n. Use when asked to review or audit a UI, check accessibility or UX quality, or before opening a PR that changes user-facing UI. Not for choosing an aesthetic direction (that is frontend-design).
---

# Web Design Guidelines (review checklist)

A review skill: it finds problems in existing UI code. It does not design or restyle anything.

1. Decide the scope: the files the user named, otherwise the UI files changed on the current branch (`git diff --name-only origin/main...HEAD`).
2. Read the rules in [references/guidelines.md](references/guidelines.md). Do **not** fetch rules from the web; the local copy is pinned and reviewed.
3. Read each file in scope and check it against the rules that apply to it.
4. Report in the output format from the guidelines: grouped by file, `file:line - finding`, terse. Skip rules that do not apply to the stack (for example React-only rules in plain HTML).
5. Do not change files unless the user asks for fixes. When fixing, keep the existing visual direction.

For a check in a real browser (keyboard navigation, focus, mobile viewport), use the `playwright-cli` skill.

Source: Vercel Web Interface Guidelines (MIT), local changes are listed in `THIRD_PARTY_NOTICES.md`.
