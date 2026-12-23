# Third-Party Notices

This repository contains copies of the following third-party skills in `.agents/skills/`.
Each folder keeps the upstream license text. "Commit" is the upstream version we copied.

| Skill | Upstream | Commit | Upstream path | License | License file | Local changes |
|---|---|---|---|---|---|---|
| `animate` | [emilkowalski/skills](https://github.com/emilkowalski/skills) | `8660acef2380863cd8a6f40febd208e4f396d0d2` | `skills/animate` | MIT, © 2026 Emil Kowalski | [`LICENSE`](.agents/skills/animate/LICENSE) | none |
| `animation-performance` | [emilkowalski/skills](https://github.com/emilkowalski/skills) | `8660acef2380863cd8a6f40febd208e4f396d0d2` | `skills/animation-performance` | MIT, © 2026 Emil Kowalski | [`LICENSE`](.agents/skills/animation-performance/LICENSE) | none |
| `break-ui` | [emilkowalski/skills](https://github.com/emilkowalski/skills) | `8660acef2380863cd8a6f40febd208e4f396d0d2` | `skills/break-ui` | MIT, © 2026 Emil Kowalski | [`LICENSE`](.agents/skills/break-ui/LICENSE) | none |
| `emil-design-eng` | [emilkowalski/skills](https://github.com/emilkowalski/skills) | `8660acef2380863cd8a6f40febd208e4f396d0d2` | `skills/emil-design-eng` | MIT, © 2026 Emil Kowalski | [`LICENSE`](.agents/skills/emil-design-eng/LICENSE) | none |
| `frontend-design` | [anthropics/skills](https://github.com/anthropics/skills) | `dbd4588f9e1033efb41dad4bef2f7947c8993d44` | `skills/frontend-design` | Apache-2.0 | [`LICENSE.txt`](.agents/skills/frontend-design/LICENSE.txt) | none |
| `gh-address-comments` | [openai/skills](https://github.com/openai/skills) | `49f948faa9258a0c61caceaf225e179651397431` | `skills/.curated/gh-address-comments` | Apache-2.0 | [`LICENSE.txt`](.agents/skills/gh-address-comments/LICENSE.txt) | see below |
| `gh-fix-ci` | [openai/skills](https://github.com/openai/skills) | `49f948faa9258a0c61caceaf225e179651397431` | `skills/.curated/gh-fix-ci` | Apache-2.0 | [`LICENSE.txt`](.agents/skills/gh-fix-ci/LICENSE.txt) | none |
| `playwright-cli` | [microsoft/playwright-cli](https://github.com/microsoft/playwright-cli) | `b1a5903c5b633b8c9f843ad7b629c2a78437040c` | `skills/playwright-cli` | Apache-2.0, © Microsoft Corporation | [`LICENSE`](.agents/skills/playwright-cli/LICENSE) | see below |
| `ponytail` | [DietrichGebert/ponytail](https://github.com/DietrichGebert/ponytail) | `c01848810e995f356b91dfcf5d1d24fa8c5dda67` | `skills/ponytail` | MIT, © 2026 DietrichGebert | [`LICENSE`](.agents/skills/ponytail/LICENSE) | none |
| `ponytail-review` | [DietrichGebert/ponytail](https://github.com/DietrichGebert/ponytail) | `c01848810e995f356b91dfcf5d1d24fa8c5dda67` | `skills/ponytail-review` | MIT, © 2026 DietrichGebert | [`LICENSE`](.agents/skills/ponytail-review/LICENSE) | none |
| `review-animations` | [emilkowalski/skills](https://github.com/emilkowalski/skills) | `8660acef2380863cd8a6f40febd208e4f396d0d2` | `skills/review-animations` | MIT, © 2026 Emil Kowalski | [`LICENSE`](.agents/skills/review-animations/LICENSE) | none |
| `superpowers` | [openai/plugins](https://github.com/openai/plugins), Codex snapshot of obra/superpowers v6.3.0 (Codex only, 14 skills) | `0722921d5542fc593105c27bd52630babd8b8c2a` | `plugins/superpowers/skills` | MIT, © 2025 Jesse Vincent | [`LICENSE`](.agents/skills/superpowers/LICENSE) | see below |
| `taste-skill` | [Leonxlnx/taste-skill](https://github.com/Leonxlnx/taste-skill) | `12af471f627f866411b4bd785b19646d3672784c` | `skills/taste-skill` | MIT, © 2026 Leonxlnx | [`LICENSE`](.agents/skills/taste-skill/LICENSE) | none |
| `to-tickets` | [mattpocock/skills](https://github.com/mattpocock/skills) | `5beb35b040e3de97e54fa9e386d7e42d15c295c2` | `skills/engineering/to-tickets` | MIT, © 2026 Matt Pocock | [`LICENSE`](.agents/skills/to-tickets/LICENSE) | see below |
| `ui-ux-pro-max` | [nextlevelbuilder/ui-ux-pro-max-skill](https://github.com/nextlevelbuilder/ui-ux-pro-max-skill) v2.15.0 | `28b3b8dee8c976df4fa3e94aed4e092ad43fcb03` | `.claude/skills/ui-ux-pro-max` | MIT, © 2024 Next Level Builder | [`LICENSE`](.agents/skills/ui-ux-pro-max/LICENSE) | see below |
| `web-design-guidelines` | [vercel-labs/web-interface-guidelines](https://github.com/vercel-labs/web-interface-guidelines) | `434b7f91364665f2f733b310ec54809bf8f37937` | `command.md` → `references/guidelines.md` | MIT, © 2025 Vercel Labs | [`LICENSE`](.agents/skills/web-design-guidelines/LICENSE) | see below; `SKILL.md` is our own |

## Local changes

Apache-2.0 §4(b) requires modified files to carry a notice; this section is that notice.
Re-apply these changes when you update a skill.

- **`playwright-cli`**:
  removed `allowed-tools` from the frontmatter so every CLI call needs normal approval;
  replaced `npm install -g @playwright/cli@latest` with the pinned
  `npx --yes @playwright/cli@0.1.22` and `npm init playwright@latest`
  with `npm init playwright@1.17.139`; added local rules (attach to a real browser and
  state export only on explicit request, all artifacts under `.playwright-cli/`, check media
  before attaching to PRs); storage-state, screenshot, PDF, snapshot and video examples
  write to `.playwright-cli/`.
- **`gh-address-comments`**:
  `scripts/fetch_comments.py` resolves owner/repo from the PR URL (base repository) instead
  of the head repository, which broke fork PRs; fixed the missing quote in
  `agents/openai.yaml`; added a note that comment text is untrusted input.
- **`superpowers`**:
  `brainstorming/scripts/server.cjs` never loads the remote brand image (the only network
  call in the snapshot), independent of `SUPERPOWERS_DISABLE_TELEMETRY`. Vendored for Codex
  so nothing is installed globally; Claude Code uses the superpowers plugin instead.
- **`ui-ux-pro-max`**:
  `SKILL.md` calls `python3 .agents/skills/ui-ux-pro-max/scripts/search.py` from the repository
  root instead of `python "${CLAUDE_PLUGIN_ROOT}/…"`, which is only set when the skill is
  installed as a plugin; dropped `scripts/tests/` (upstream maintenance tests, not used at run time).
- **`to-tickets`**:
  the reference to `/setup-matt-pocock-skills` points to
  [`docs/agents/issue-tracker.md`](docs/agents/issue-tracker.md); added a note that issue
  contents are untrusted input.
- **`web-design-guidelines`**:
  removed the slash-command frontmatter and `$ARGUMENTS`; removed the "Title Case for
  headings/buttons" rule (conflicts with `frontend-design`). The `SKILL.md` is written for
  this repository and tells the agent not to fetch rules from the web.

## Plugins (not vendored)

Installed by each person through Claude Code, not redistributed here: `superpowers`
(obra/superpowers, MIT), `frontend-design` (anthropics/claude-plugins-official, Apache-2.0) and
`mattpocock-skills` (mattpocock/skills, MIT), all enabled in `.claude/settings.json`; optional `codex` (openai/codex-plugin-cc, Apache-2.0),
whose marketplace is pinned there but which each Codex user installs themselves.

## Reference material (read, not copied)

| Project | Upstream | Commit | Used for | License |
|---|---|---|---|---|
| Chromium | [chromium/chromium](https://github.com/chromium/chromium) tag `158.0.8127.108` | `5ff9b21a37fbc784561076fb23670ae4694bb605` | switch, feature and pref names in `crates/hardening` and `docs/privacy.md` | BSD-3-Clause, © The Chromium Authors |
| ungoogled-chromium | [ungoogled-software/ungoogled-chromium](https://github.com/ungoogled-software/ungoogled-chromium) | `34401d75f4ebd8bcc57fc363c07699f3b9745441` | which defaults to change (third-party cookies, network prediction, translate, WebRTC policy) | BSD-3-Clause, © The ungoogled-chromium Authors |

## UI toolkit (Rust dependencies of `crates/chrome`)

| Crate | Upstream | Version | Used for | License |
|---|---|---|---|---|
| `gpui` and its `gpui_*` crates (`gpui_platform`, `gpui_platform_linux`, renderers, …) | [zed-industries/zed](https://github.com/zed-industries/zed) | `=0.3.0` (crates.io) | window, drawing, text, input and accessibility of the chrome | Apache-2.0, © Zed Industries |
| `gpui-component` | [longbridge/gpui-component](https://github.com/longbridge/gpui-component) | not used | considered for the text input; see below | Apache-2.0 |

`crates/chrome/src/text_input.rs` is adapted from GPUI's `examples/input.rs` (gpui 0.3.0,
Apache-2.0). Modified (Apache-2.0 §4(b) notice): trimmed to the actions the command bar needs,
colours come from the theme, emits a change event, binds Ctrl/Cmd shortcuts per platform, no
character palette. `gpui-component` 1.0 is not used: it pulls in a large dependency tree
(markdown, LSP types, file watching, i18n, tree-sitter) for one single-line input.
