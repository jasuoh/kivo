<div align="center">

<img src="docs/assets/readme/logo.svg" width="260" alt="Suvo">

**Real Chromium. Full DevTools. Zero background noise.**

A desktop browser for web developers who care about privacy: the complete Chrome DevTools,
blocking built in and a calm interface written from scratch in Rust. No AI, no crypto, no account,
no telemetry.

[![License: MPL-2.0](https://img.shields.io/badge/license-MPL--2.0-4f9d8a?style=flat-square&labelColor=0e0f11)](LICENSE)
![Platform: Linux x86-64](https://img.shields.io/badge/platform-Linux%20x86--64-2b3038?style=flat-square&labelColor=0e0f11)
![Status: beta](https://img.shields.io/badge/status-beta-2b3038?style=flat-square&labelColor=0e0f11)

[What you get](#what-you-get) · [Quiet by default](#quiet-by-default) · [Install](#install) · [What is missing](#what-is-missing-in-the-beta) · [Build from source](#build-from-source)

</div>

<p align="center">
  <img src="docs/assets/readme/hero.png" width="100%"
       alt="Suvo in split view: a sidebar with pinned tabs and three spaces, a shop page and its API reference side by side.">
</p>

## What you get

- **The real DevTools.** F12 opens the complete Chromium DevTools: Elements, Network, Performance,
  Memory. A page can never open them itself.
- **Blocking built in.** EasyList, EasyPrivacy and uBlock Origin's lists ship with the browser.
  Blocked requests never leave your computer, and the shield counts them per tab.
- **Spaces that keep logins apart.** Each space has its own colour, tabs, bookmarks and history. A new
  space also gets its own cookies and logins, unless you choose to share them.
- **One bar for everything.** Ctrl+L opens addresses, search, tabs, bookmarks, history and commands.
- **Split view and pinned tabs.** Two tabs sit side by side; the ones you always need stay on top.
- **No setup marathon.** The first start asks four things: Everyday or Developer mode, the search
  engine (DuckDuckGo unless you pick another), security updates and news of new versions. Ctrl+, changes them later.
- **Bring your bookmarks and history.** Suvo copies them from Chrome, Chromium, Brave or Firefox on the
  same computer, into the space you choose.

<p align="center">
  <img src="docs/assets/readme/demo.gif" width="720"
       alt="A click on the split view button asks for the other tab and puts it next to the first, then Suvo switches to two other spaces and back.">
</p>

<p align="center">
  <img src="docs/assets/readme/devtools.png" width="100%"
       alt="The Chromium DevTools in their own window over a page in Suvo, with the Elements and Styles panels open.">
</p>

<details>
<summary><b>Keyboard shortcuts</b></summary>

| Keys | Action |
|---|---|
| Ctrl+L | Open the command bar |
| Ctrl+T, Ctrl+W | New tab, close tab |
| Ctrl+Shift+T | Reopen the last closed tab |
| Ctrl+Tab, Ctrl+Shift+Tab | Next tab, previous tab |
| Ctrl+1 to Ctrl+9 | Switch space |
| Ctrl+S | Hide or show the sidebar; hidden, it slides in from the left edge |
| Ctrl+D | Bookmark the page |
| Ctrl+R or F5 | Reload; with Shift, without the cache |
| Alt+Left, Alt+Right | Back, forward |
| Ctrl++, Ctrl+-, Ctrl+0 | Zoom in, out and back to 100 % |
| Ctrl+P | Print, or save as PDF |
| Ctrl+F | Find in page; Enter and Shift+Enter go to the next and previous match |
| Ctrl+, | Settings |
| F12 or Ctrl+Shift+I | DevTools |

Vim keys are there too, off by default: run "Turn on Vim mode" in the command bar and press `?` on a
page for the list. `f` puts a label on every link; type it to click.

</details>

## Quiet by default

<p align="center">
  <img src="docs/assets/readme/idle-check.svg" width="100%"
       alt="The idle check: a fresh profile, typing into a local page, two minutes idle, then the network log names loopback hosts only.">
</p>

Suvo does not contact anyone on its own. [`scripts/check_network.py`](scripts/check_network.py) tests
that: it starts a fresh profile, types into a local page, waits two minutes and fails if Chromium's
network log names any outside host. You can run it against your own build.

Four things can go online besides the pages you open, and only after you ask for them:

| What | When | Who is contacted |
|---|---|---|
| Newer filter lists | Each time you run "Update filter lists" in the command bar | GitHub |
| Security updates: revoked and trusted certificates | While the switch in the settings is on | Google |
| Whether there is a new version of Suvo | While the switch in the settings is on | GitHub |
| Widevine, for streaming with DRM, and revoked certificates | After you allow protected content | Google |

[`docs/privacy.md`](docs/privacy.md) lists what each of them sends and every Chromium switch behind
the silence. Pages cannot control the browser either: the rules are under "Trust" in
[`docs/contracts/bridge.md`](docs/contracts/bridge.md).

## Install

Suvo is one archive for x86-64 Linux; betas appear under
[Releases](https://github.com/jasuoh/kivo/releases). **[`docs/install.md`](docs/install.md)** shows
how to check, install, update and remove it. Do not skip the step for Chromium's sandbox: Suvo does
not start on current Ubuntu without it.

## What is missing in the beta

- **Some videos.** Sites that offer only H.264 or AAC do not play
  ([#131](https://github.com/jasuoh/kivo/issues/131)).
- **Location and screen sharing.** They are refused for every site. Camera, microphone and notifications
  work: Suvo asks you first. Notifications come only from sites open in a tab.
- **Phishing warnings.** Google Safe Browsing is off, because it contacts Google. The filter lists do not
  replace it.
- **Extensions and a password manager.** React, Vue and Redux DevTools work in Developer mode
  ([how to add them](docs/install.md#react-vue-and-redux-devtools)); other extensions, password managers
  above all, do not ([decision 0004](docs/decisions/0004-extensions.md)).
- **Automatic updates.** Suvo tells you when its Chromium is more than 60 days old; you install the
  new version yourself.
- **Sync, macOS and Windows.**

The plan for the beta and what follows is in [#120](https://github.com/jasuoh/kivo/issues/120).

## Light by design

| | Measured (28 December 2026) | Budget |
|---|---|---|
| Package, `tar.xz` | 114 MB | 120 MB |
| Memory, 20 tabs idle | 722–739 MB | 900 MB |
| First painted page | 0.36–0.43 s | 1 s |
| First painted page, very first start of a profile | 0.42–0.50 s | 1 s |

Measured on a virtual machine without a graphics card. When Chromium is not in the disk cache yet, as
after switching the computer on, a start took 0.76–0.89 s.
Tabs hidden for 10 minutes are discarded and reload when you return; with 20 tabs that saved
another 200 MB.
Numbers and method: [`docs/size.md`](docs/size.md).

## Build from source

On Linux with Rust and the packages listed in the [`Dockerfile`](Dockerfile):

```bash
python3 scripts/fetch_filters.py   # once: the filter lists, into data/raw/
export CEF_PATH=$HOME/.cache/cef   # Chromium (about 1 GB) is downloaded here once
cargo run -p suvo
```

With only `make` and Docker or Podman, no root: `make run` opens the browser and `make test` runs
formatting, lint and tests. [`docs/docker.md`](docs/docker.md) has the details, also for 42 school machines.

## How it is built

| Part | What it does |
|---|---|
| [`crates/chrome`](crates/chrome) | The interface, native on [GPUI](https://www.gpui.rs). |
| [`crates/webview`](crates/webview) | Chromium through CEF off-screen rendering, drawn into the interface. |
| [`crates/model`](crates/model) | The single source of truth: commands in, state and effects out. |
| [`crates/shield`](crates/shield) | Network and cosmetic filtering. |
| [`crates/import`](crates/import) | Bookmarks and history from Chrome, Chromium, Brave and Firefox. |
| [`crates/hardening`](crates/hardening) | The switches and preferences that keep Chromium quiet. |
| [`app`](app) | Puts them together in one window and saves the session. |

Decisions live in [`docs/decisions/`](docs/decisions/), the scope in [`IDEA.md`](IDEA.md) and the
design system in [`design-system/browser/MASTER.md`](design-system/browser/MASTER.md).

## Contribute

Report bugs and ideas as [issues](https://github.com/jasuoh/kivo/issues). Before you change code, read
[`AGENTS.md`](AGENTS.md), the rules for people and coding agents alike, and
[`docs/workflow.md`](docs/workflow.md), the way from an issue to a merged pull request.

## License

Our code is under the [Mozilla Public License 2.0](LICENSE). Chromium (through CEF) keeps its
own licenses (`CREDITS.html` in the package), the shipped filter lists are GPLv3
([`data/README.md`](data/README.md)), and vendored skills keep theirs
([`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md)).
