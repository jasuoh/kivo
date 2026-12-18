<div align="center">

<img src="docs/assets/readme/spaces.svg" width="100%" alt="">

# Browser

**Chromium underneath. Nothing phoning home.**

A desktop browser with the full Chromium DevTools, ad and tracker blocking built in,
and a calm interface written from scratch in Rust. No AI, no crypto, no telemetry.

[Run it](#run-it) · [Why another browser](#why-another-browser) · [How it is built](#how-it-is-built) · [Work on it](#work-on-it)

</div>

<p align="center">
  <img src="docs/assets/readme/split-view.png" width="100%"
       alt="The browser in split view: the sidebar with the Personal space and two tabs on the left, two web pages side by side.">
</p>

> **Status:** milestone M1, a runnable Linux build, is being finished: tabs, spaces, split view,
> blocking, DevTools, a session that survives restarts and tab discarding work today. The screenshots
> are the current build running local test pages under Xvfb. Working title; the name comes later.

## A fresh start, no Google host

We start the browser with a fresh profile, open a local page and the DevTools, and log every
connection for 25 seconds. The log holds only local hosts (the page and the DevTools' local target
discovery): no network-time ping, no AI Mode
eligibility probe, nothing to a Google host. Before [#49](https://github.com/jasuoh/browser/issues/49), CEF still made
both of those requests within the first 150 ms. Every switch and preference that turns
them off is listed with its source in [`docs/privacy.md`](docs/privacy.md), and the browser reads each
preference back at startup and logs how many held (`15/15 hardening preferences applied and read back`).

That 25-second test missed one request: as soon as a page's text field got input, Chromium's
spellcheck service downloaded an English dictionary from `redirector.gvt1.com`, even with
spellchecking off ([#76](https://github.com/jasuoh/browser/issues/76)). The browser now keeps the
dictionary list empty. [`scripts/check_network.py`](scripts/check_network.py) repeats the check
with typing and 120 seconds of idle time and fails on any non-local host; it does not run in CI yet.

## Light by design

The browser has budgets and checks them ([`docs/size.md`](docs/size.md), measured 2026-12-18):

| What | Measured | Budget |
|---|---|---|
| Package, unpacked / `tar.xz` | 349 MB / 113 MB | 360 MB / 120 MB |
| Memory, 1 tab idle | 470–480 MB | 500 MB |
| Memory, 20 tabs idle | 874–884 MB | 900 MB |
| Start to first painted page | 0.40–0.47 s warm | 1 s |

A tab hidden for 10 minutes is discarded: its renderer process exits and the tab reloads its
last committed address when you show it again ([#88](https://github.com/jasuoh/browser/issues/88)).
In a run without filter lists, 20 tabs dropped from 883–885 MB to 617–628 MB once the 19 hidden
ones were discarded.
Chromium itself is about 90 % of the package; everything we wrote is a 24 MB binary.

## Why another browser

The privacy-minded Chromium browsers ship AI assistants and crypto wallets, or they look and feel
dated. The beautiful ones are built on Firefox and give up the Chromium DevTools. This one keeps
Chromium for compatibility and DevTools, and replaces everything around the page with our own code.

<table>
<tr>
<td width="50%"><img src="docs/assets/readme/shield.png" alt="A page with three blocked ad images; the shield in the sidebar shows 3."></td>
<td width="50%"><img src="docs/assets/readme/devtools.png" alt="The full Chromium DevTools open on the same page."></td>
</tr>
<tr>
<td><b>Blocking built in.</b> Requests on the filter lists never leave the machine and sponsored boxes are
hidden. The shield counts what it stopped on the current tab.</td>
<td><b>The real DevTools.</b> F12 or Ctrl+Shift+I opens the complete Chromium DevTools: Elements,
Network, Performance, Memory. Pages can never trigger it themselves.</td>
</tr>
<tr>
<td><img src="docs/assets/readme/command-bar.png" alt="The command bar open with no tab open, suggesting the typed address."></td>
<td><img src="docs/assets/readme/compact.png" alt="Compact mode: the sidebar hidden, two pages side by side across the whole window."></td>
</tr>
<tr>
<td><b>One bar for everything.</b> Ctrl+L or Ctrl+T opens the command bar: addresses, search, tabs and
commands. An address a page hands you is never turned into a search.</td>
<td><b>Spaces, split view, compact.</b> Each space has its own colour and tabs. Put two tabs side by side,
then hide the sidebar with Ctrl+S; it slides back in from the left edge.</td>
</tr>
</table>

### Web pages never control the browser

The interface is not a web page. Pages cannot reach it, cannot steal its shortcuts, cannot open
windows without a click, cannot ask for the camera or location (denied in M1), cannot download (no downloads in M1)
or launch other programs, and can close only the tabs they opened themselves. The full list
is the Trust rules in [`docs/contracts/bridge.md`](docs/contracts/bridge.md).

### Decided, and next

- **Filter lists ship in the package** ([decision 0003](docs/decisions/0003-ship-filter-lists.md)):
  blocking works offline from the first start, and lists are updated only when you ask
  ([#82](https://github.com/jasuoh/browser/issues/82)), never in the background.
- **Extensions** ([decision 0004](docs/decisions/0004-extensions.md)): Chromium's own extension
  support, contained in our window; DevTools extensions such as React DevTools in a developer mode
  first. Password managers need a patched CEF; that spike is
  [#97](https://github.com/jasuoh/browser/issues/97).
- **Streaming with DRM** ([#21](https://github.com/jasuoh/browser/issues/21)): Widevine only after
  you allow it per site; until then no component download at all. In review.
- **History and bookmarks** per space, stored only on your machine and clearable
  ([#99](https://github.com/jasuoh/browser/issues/99)). In review.
- **No AI:** Chromium's Gemini integration (`glic`), which it loads into every profile, is
  switched off ([#95](https://github.com/jasuoh/browser/issues/95)), and switches that load
  extensions or apps from the command line are stripped ([#92](https://github.com/jasuoh/browser/issues/92)).

## Run it

A release package brings its filter lists. Built from source, blocking needs the lists, downloaded
once into `data/raw/` with `python3` on your machine, also for the `make` path (see
[`data/README.md`](data/README.md)); without them the browser runs but blocks nothing:

```bash
python3 scripts/fetch_filters.py
```

On Linux with Rust installed:

```bash
export CEF_PATH=$HOME/.cache/cef   # Chromium (CEF, about 1 GB) is downloaded here once
cargo run -p browser-app
```

No root and nothing to install, only `make` and Docker or Podman ([`docs/docker.md`](docs/docker.md)):

```bash
make run         # the browser window on your desktop
make test        # format check, clippy and all tests
```

On a 42 school machine, keep the checkout in your home directory and add `-42`: the cache, Chromium
and the build land in `/goinfre/$USER` instead of your quota.

```bash
make run-42
```

Try only the interface, without Chromium: `cargo run -p browser-chrome --example demo`.

## How it is built

| Part | What it does |
|---|---|
| [`crates/chrome`](crates/chrome) | The interface, native on [GPUI](https://www.gpui.rs): sidebar, spaces, tabs, command bar, split view, compact mode. Colours and sizes come from a theme file. |
| [`crates/webview`](crates/webview) | Chromium through CEF off-screen rendering, drawn into the interface. Every CEF handler is set explicitly. |
| [`crates/model`](crates/model) | The single source of truth: commands in, state and effects out. URLs are parsed the WHATWG way, like Chromium. |
| [`crates/shield`](crates/shield) | Network and cosmetic filtering. |
| [`crates/hardening`](crates/hardening) | The switches and preferences that keep Chromium quiet. |
| [`app`](app) | Puts them together in one window and saves the session. |

Decisions are in [`docs/decisions/`](docs/decisions/) (why CEF, why GPUI), the M1 design in
[`docs/superpowers/specs/`](docs/superpowers/specs/2026-12-14-browser-m1-design.md), the scope in
[`IDEA.md`](IDEA.md) and the design system in [`design-system/browser/MASTER.md`](design-system/browser/MASTER.md).

## Work on it

Several people and their coding agents work on this repository at the same time: one issue, one
worktree, one writer, a fresh reviewer for every pull request and a merge only on green CI. The rules
for humans and agents are in [`AGENTS.md`](AGENTS.md); the day-to-day version in
[`docs/workflow.md`](docs/workflow.md) and [`docs/playbook.md`](docs/playbook.md).

<details>
<summary><b>The workflow in brief</b></summary>

**Start here:** [`docs/playbook.md`](docs/playbook.md) — roles, team rhythm and rules of thumb.

1. Scope in `IDEA.md`, shared contracts and owners of shared files first.
2. superpowers `writing-plans` → `to-tickets` → GitHub issues with blockers.
3. Claim an issue (assignee + `claimed` label + comment), work in **your own worktree** with
   its own `PORT` if it runs a server: one issue, one folder, one writing agent.
4. Implement with TDD; `scout` and `tester` help.
5. Final review by a fresh reviewer (Claude `reviewer` agent in a new session, or `/codex:review`
   if you have Codex); UI changes also get a screenshot of the running app in the PR.
6. PR with evidence → CI green → the lead merges with `--match-head-commit <reviewed-sha>`.
7. Handoff comment on the issue before you stop.

Details and commands: [`docs/workflow.md`](docs/workflow.md).

</details>

<details>
<summary><b>What is in the repository for agents</b></summary>

| Piece | Where | What it gives you |
|---|---|---|
| Shared rules | [`AGENTS.md`](AGENTS.md) (`CLAUDE.md` imports it) | working style, Git rules, multi-agent workflow, safety rules; one source for both tools |
| Scope | [`IDEA.md`](IDEA.md) | problem, first user journey, deliberately later, assumptions, shared contracts |
| Project skills | [`.agents/skills/`](.agents/skills/) (Claude: symlinks in `.claude/skills/`) | `project-init`, `ui-ux-pro-max` (design system), `taste-skill` (art direction, visual polish), `web-design-guidelines`, `playwright-cli`, `gh-fix-ci`, `gh-address-comments`, `to-tickets`, `ponytail` (smallest change), `ponytail-review` (code review), `emil-design-eng` (UI polish), `animate`, `review-animations`, `animation-performance`, `break-ui` (worst-case data); Codex only (Claude uses the plugins): `frontend-design`, `superpowers/` |
| Agent roles | `.claude/agents/`, `.codex/agents/` | `scout` (find code), `reviewer` (find defects), `tester` (run checks, report failures) |
| Claude plugins | `.claude/settings.json` | superpowers (TDD, planning, review, debugging), frontend-design; optional: Codex plugin for Claude (`/codex:review`) |
| GitHub | `.github/` | CI (`app`, `ci`, `docker`), PR template with evidence, task/bug issue forms |

Third-party skills are committed as plain copies; sources and licenses are in
[`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md).

</details>

<details>
<summary><b>Adding or updating skills</b></summary>

- **Own skill:** create `.agents/skills/<name>/SKILL.md` (frontmatter `name` = folder name,
  `description` ≤ 1024 characters), then link it for Claude:
  `ln -s ../../.agents/skills/<name> .claude/skills/<name>`.
- **Third-party skill:** copy the upstream folder (with its license) into
  `.agents/skills/<name>/`, read every file before committing, add a symlink and a row to
  `THIRD_PARTY_NOTICES.md`.
- **Update:** copy the new upstream version over the old one, re-apply the local changes
  listed in `THIRD_PARTY_NOTICES.md`, and review the diff in its own PR.

</details>

<details>
<summary><b>Options</b></summary>

| Option | How | Cost / privacy |
|---|---|---|
| Codex stop-time review gate | `/codex:setup --enable-review-gate` (per person) | every last Claude answer plus repo context goes to OpenAI; can block stopping for up to 15 min. Off by default |
| Figma | Claude: `/plugin install figma@claude-plugins-official`; Codex per session: `codex -c 'mcp_servers.figma.url="https://mcp.figma.com/mcp"'` | design data flows through Figma's MCP server; needs a Figma login |
| Claude Agent Teams | `CLAUDE_CODE_EXPERIMENTAL_AGENT_TEAMS=1` in your `.claude/settings.local.json` | experimental, several times the tokens; one machine only |

</details>

<details>
<summary><b>Privacy of the tooling</b></summary>

- `/codex:review` and `/codex:adversarial-review` send the diff **and untracked, non-ignored
  files** to OpenAI. Keep secrets in ignored files (`.env`, `*.pem`, `*.key` are ignored).
- `/codex:transfer` sends the whole Claude session transcript to OpenAI; `/codex:rescue`
  lets Codex write files. Use both deliberately.
- Claude's `Read` deny rules for `.env`/keys are not a sandbox: shell commands can still read
  them. Only put throwaway dev credentials in `.env`.
- superpowers telemetry is disabled (`SUPERPOWERS_DISABLE_TELEMETRY=1`) in both tools.

</details>

<details>
<summary><b>Troubleshooting</b></summary>

| Symptom | Fix |
|---|---|
| `Plugin "…" is enabled in project settings but isn't installed here` | install it via `/plugin` (see [`docs/setup.md`](docs/setup.md)) |
| Codex ignores `.codex/agents` or `.codex/config.toml` | the project is not trusted: run `codex` in the repo once and accept |
| Claude does not see a project skill | `ls -l .claude/skills/` — the symlink is missing; create it (see "Adding or updating skills") |
| Two people work on the same issue | the earlier `claimed:` comment wins; see [`docs/agents/issue-tracker.md`](docs/agents/issue-tracker.md) |

Known limits:

- Codex agent roles are read-only **by instruction only**; for a security-sensitive review
  start Codex with `codex -s read-only`.
- Codex reads `.codex/` only after each person trusted the project; `AGENTS.md` and
  `.agents/skills/` work without trust.
- Claude Code on the web and Codex Cloud do not load the repo plugins; rules and skills still work.

</details>

## License

Not chosen yet; until a `LICENSE` file is added, all rights are reserved. Vendored skills keep their own licenses
([`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md)).
