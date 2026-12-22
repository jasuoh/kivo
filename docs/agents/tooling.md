# Agent tooling

What the repository gives humans and coding agents, moved here from the README. The rules
themselves are in [`AGENTS.md`](../../AGENTS.md); the workflow in [`docs/workflow.md`](../workflow.md).

## What is in the repository for agents

| Piece | Where | What it gives you |
|---|---|---|
| Shared rules | [`AGENTS.md`](../../AGENTS.md) (`CLAUDE.md` imports it) | working style, Git rules, multi-agent workflow, safety rules; one source for both tools |
| Scope | [`IDEA.md`](../../IDEA.md) | problem, first user journey, deliberately later, assumptions, shared contracts |
| Project skills | [`.agents/skills/`](../../.agents/skills/) (Claude: symlinks in `.claude/skills/`) | `project-init`, `ui-ux-pro-max` (design system), `taste-skill` (art direction, visual polish), `web-design-guidelines`, `playwright-cli`, `gh-fix-ci`, `gh-address-comments`, `to-tickets`, `ponytail` (smallest change), `ponytail-review` (code review), `emil-design-eng` (UI polish), `animate`, `review-animations`, `animation-performance`, `break-ui` (worst-case data); Codex only (Claude uses the plugins): `frontend-design`, `superpowers/` |
| Agent roles | `.claude/agents/`, `.codex/agents/` | `scout` (find code), `reviewer` (find defects), `tester` (run checks, report failures) |
| Claude plugins | `.claude/settings.json` | superpowers (TDD, planning, review, debugging), frontend-design, mattpocock-skills (`/mattpocock-skills:<name>`: `grill-with-docs`, `triage`, `wayfinder`, `improve-codebase-architecture`, …; where it overlaps with superpowers or `to-tickets`, the workflow in `AGENTS.md` decides); optional: Codex plugin for Claude (`/codex:review`) |
| GitHub | `.github/` | CI (`app`, `ci`, `docker`), PR template with evidence, task/bug issue forms |

Third-party skills are committed as plain copies; sources and licenses are in
[`THIRD_PARTY_NOTICES.md`](../../THIRD_PARTY_NOTICES.md).

## Adding or updating skills

- **Own skill:** create `.agents/skills/<name>/SKILL.md` (frontmatter `name` = folder name,
  `description` ≤ 1024 characters), then link it for Claude:
  `ln -s ../../.agents/skills/<name> .claude/skills/<name>`.
- **Third-party skill:** copy the upstream folder (with its license) into
  `.agents/skills/<name>/`, read every file before committing, add a symlink and a row to
  `THIRD_PARTY_NOTICES.md`.
- **Update:** copy the new upstream version over the old one, re-apply the local changes
  listed in `THIRD_PARTY_NOTICES.md`, and review the diff in its own PR.

## Options

| Option | How | Cost / privacy |
|---|---|---|
| Codex stop-time review gate | `/codex:setup --enable-review-gate` (per person) | every last Claude answer plus repo context goes to OpenAI; can block stopping for up to 15 min. Off by default |
| Figma | Claude: `/plugin install figma@claude-plugins-official`; Codex per session: `codex -c 'mcp_servers.figma.url="https://mcp.figma.com/mcp"'` | design data flows through Figma's MCP server; needs a Figma login |
| Claude Agent Teams | `CLAUDE_CODE_EXPERIMENTAL_AGENT_TEAMS=1` in your `.claude/settings.local.json` | experimental, several times the tokens; one machine only |

## Privacy of the tooling

- `/codex:review` and `/codex:adversarial-review` send the diff **and untracked, non-ignored
  files** to OpenAI. Keep secrets in ignored files (`.env`, `*.pem`, `*.key` are ignored).
- `/codex:transfer` sends the whole Claude session transcript to OpenAI; `/codex:rescue`
  lets Codex write files. Use both deliberately.
- Claude's `Read` deny rules for `.env`/keys are not a sandbox: shell commands can still read
  them. Only put throwaway dev credentials in `.env`.
- superpowers telemetry is disabled (`SUPERPOWERS_DISABLE_TELEMETRY=1`) in both tools.

## Troubleshooting

| Symptom | Fix |
|---|---|
| `Plugin "…" is enabled in project settings but isn't installed here` | install it via `/plugin` (see [`docs/setup.md`](../../docs/setup.md)) |
| Codex ignores `.codex/agents` or `.codex/config.toml` | the project is not trusted: run `codex` in the repo once and accept |
| Claude does not see a project skill | `ls -l .claude/skills/` — the symlink is missing; create it (see "Adding or updating skills") |
| Two people work on the same issue | the earlier `claimed:` comment wins; see [`docs/agents/issue-tracker.md`](../../docs/agents/issue-tracker.md) |

Known limits:

- Codex agent roles are read-only **by instruction only**; for a security-sensitive review
  start Codex with `codex -s read-only`.
- Codex reads `.codex/` only after each person trusted the project; `AGENTS.md` and
  `.agents/skills/` work without trust.
- Claude Code on the web and Codex Cloud do not load the repo plugins; rules and skills still work.
