<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/readme/logo-dark.svg">
  <img src="docs/assets/readme/logo-light.svg" width="260" alt="Kivo">
</picture>

**Real Chromium. Full DevTools. Zero background noise.**

A desktop browser for web developers who care about privacy: the complete Chrome DevTools,
blocking built in and a calm interface written from scratch in Rust. No AI, no crypto, no account,
no telemetry.

[![License: MPL-2.0](https://img.shields.io/badge/license-MPL--2.0-4f9d8a?style=flat-square&labelColor=0e0f11)](LICENSE)
[![CI](https://img.shields.io/github/actions/workflow/status/jasuoh/browser/app.yml?branch=main&style=flat-square&labelColor=0e0f11&label=CI)](https://github.com/jasuoh/browser/actions/workflows/app.yml)
![Platform: Linux](https://img.shields.io/badge/platform-Linux-2b3038?style=flat-square&labelColor=0e0f11)

[Run it](#run-it) · [Quiet by default](#quiet-by-default) · [How it is built](#how-it-is-built) · [Work on it](#work-on-it)

</div>

<p align="center">
  <img src="docs/assets/readme/hero.png" width="100%"
       alt="Kivo in split view: the sidebar with three spaces, an API reference and an order list side by side, and the Chromium DevTools window next to it.">
</p>

> **Status:** early, Linux only. Tabs, spaces, split view, blocking, DevTools, sessions, tab
> discarding, history, bookmarks and downloads work today. Screenshots show the current build with local test pages.

## What you get

<p align="center">
  <img src="docs/assets/readme/demo.gif" width="720"
       alt="Ctrl+L opens the command bar, the Split command puts two tabs side by side, then the sidebar switches between two other spaces.">
</p>

- **One bar for everything.** Ctrl+L opens addresses, search, tabs and commands in one place.
- **Spaces and split view.** Each space keeps its own colour, tabs and, unless you choose otherwise,
  its own logins; two tabs sit side by side.
  Ctrl+S hides the sidebar, it slides back from the left edge.
- **Three choices, no account.** The first start asks for Everyday or Developer mode, the search
  engine (DuckDuckGo unless you pick another) and security updates. Ctrl+, changes them later.
- **The real DevTools.** F12 opens the complete Chromium DevTools: Elements, Network, Performance,
  Memory. A page can never open them itself.
- **Blocking built in.** EasyList, EasyPrivacy and uBlock Origin's lists ship with the browser.
  Blocked requests never leave the machine; the shield counts them per tab.

Streaming with DRM is off until you allow it for a site. Allowing it lets Chromium's component
updater download Widevine and the list of revoked certificates from Google's servers, nothing else.
Fresh certificate data without DRM is its own switch, "security updates", also off by default.

## Quiet by default

<p align="center">
  <img src="docs/assets/readme/idle-check.svg" width="100%"
       alt="The idle check: a fresh profile, typing into a local page, two minutes idle, then the network log names loopback hosts only.">
</p>

A fresh profile, a page with typing and two minutes idle: the browser connects
to local hosts only. No network-time ping, no spellcheck dictionary, no Gemini component, nothing
to a Google host. [`scripts/check_network.py`](scripts/check_network.py) repeats that check
in CI on every pull request, and every switch and preference behind it is listed with its source in [`docs/privacy.md`](docs/privacy.md).

Pages never control the browser. They cannot reach the interface, take its shortcuts, open
windows without a click, start DevTools, download without a click or launch programs, and they close only the tabs
they opened. The full list is the Trust rules in [`docs/contracts/bridge.md`](docs/contracts/bridge.md).

## Light by design

| | Measured | Budget |
|---|---|---|
| Package, `tar.xz` | 113 MB | 120 MB |
| Memory, 20 tabs idle | 874–884 MB | 900 MB |
| First painted page, warm start | 0.40–0.47 s | 1 s |

Tabs hidden for 10 minutes are discarded and reload when you return; with 20 tabs that saved
about 30 % memory in a run without filter lists.
Numbers and method: [`docs/size.md`](docs/size.md).

## Limitations

- No extensions yet; a developer mode comes first ([decision 0004](docs/decisions/0004-extensions.md)).
- Linux only. There is no macOS or Windows build.
- No sync between devices and no auto-update.
- Videos that a site offers only as H.264 or AAC do not play
  ([#131](https://github.com/jasuoh/browser/issues/131)).

Next: a production guard for client work ([#13](https://github.com/jasuoh/browser/issues/13)), a Linux release, import and reader mode
([#17](https://github.com/jasuoh/browser/issues/17), [#101](https://github.com/jasuoh/browser/issues/101),
[#102](https://github.com/jasuoh/browser/issues/102)).

## Run it

A release is one archive for x86-64 Linux: [`docs/install.md`](docs/install.md) says how to check,
install and start it.

From source, on Linux with Rust:

```bash
python3 scripts/fetch_filters.py   # once: the filter lists, into data/raw/
export CEF_PATH=$HOME/.cache/cef   # Chromium (about 1 GB) is downloaded here once
cargo run -p kivo
```

With only `make` and Docker or Podman, no root ([`docs/docker.md`](docs/docker.md)):

```bash
make run    # the browser on your desktop; make test runs all checks
```

On a 42 school machine use `make run-42`: cache and build go to `/goinfre/$USER`. The interface
alone, without Chromium: `cargo run -p kivo-chrome --example demo`.

## How it is built

| Part | What it does |
|---|---|
| [`crates/chrome`](crates/chrome) | The interface, native on [GPUI](https://www.gpui.rs). |
| [`crates/webview`](crates/webview) | Chromium through CEF off-screen rendering, drawn into the interface. |
| [`crates/model`](crates/model) | The single source of truth: commands in, state and effects out. |
| [`crates/shield`](crates/shield) | Network and cosmetic filtering. |
| [`crates/hardening`](crates/hardening) | The switches and preferences that keep Chromium quiet. |
| [`app`](app) | Puts them together in one window and saves the session. |

Decisions live in [`docs/decisions/`](docs/decisions/), the scope in [`IDEA.md`](IDEA.md) and the
design system in [`design-system/browser/MASTER.md`](design-system/browser/MASTER.md).

## Work on it

People and their coding agents work here side by side: one issue, one worktree, one writer, a
fresh reviewer for every pull request, a merge only on green CI. There is no CONTRIBUTING.md:
the rules are in [`AGENTS.md`](AGENTS.md) and the day-to-day flow in [`docs/workflow.md`](docs/workflow.md).
Skills, agent roles and tooling: [`docs/agents/tooling.md`](docs/agents/tooling.md).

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

## License

Our code is under the [Mozilla Public License 2.0](LICENSE). Chromium (through CEF) keeps its
own licenses (`CREDITS.html` in the package), the shipped filter lists are GPLv3
([`data/README.md`](data/README.md)), and vendored skills keep theirs
([`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md)).
