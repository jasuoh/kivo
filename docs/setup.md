# Setup (every person, once, about 15 minutes)

Do this **before** the event. At the end, `claude` runs in the team repo and sees the agents
and plugins. Codex is optional.

**Windows:** use [WSL 2](https://learn.microsoft.com/windows/wsl/install) (Ubuntu) and clone
the repo inside the Linux file system (`~/…`, not `/mnt/c/…`). The repo uses symlinks
(`.claude/skills/`), which a plain Windows checkout breaks.

## 1. Install

| Tool | Needed | macOS (Homebrew) | Linux / WSL |
|---|---|---|---|
| git | yes | `brew install git` | `sudo apt install git` |
| GitHub CLI `gh` ≥ 2.94 | yes | `brew install gh` | [cli.github.com](https://github.com/cli/cli/blob/trunk/docs/install_linux.md) |
| Node ≥ 18.18 | yes | `brew install node` | [nodejs.org](https://nodejs.org/en/download) or `nvm install --lts` |
| Python ≥ 3.11 | yes (scripts of the `gh-*` skills) | `brew install python` | `sudo apt install python3` |
| Claude Code | yes | `curl -fsSL https://claude.ai/install.sh \| bash` | same |
| Codex CLI | optional | `npm install -g @openai/codex` | same |
| uv | for Python projects | `brew install uv` | `curl -LsSf https://astral.sh/uv/install.sh \| sh` |
| pnpm ≥ 10 | for pnpm projects | `brew install pnpm` | `npm install -g pnpm@10` (newer Node versions no longer ship Corepack) |
| Docker | optional (build the deploy image locally) | [Docker Desktop](https://docs.docker.com/desktop/) | [Docker Engine](https://docs.docker.com/engine/install/) |

Plus whatever the project stack needs (it is in `AGENTS.md` section 2 after `/project-init`).

## 2. Log in

```bash
git config --global user.name  "Your Name"
git config --global user.email "you@example.com"
gh auth login          # GitHub.com, HTTPS, log in with a browser
claude                 # first start asks you to log in; then /exit
codex login            # optional
```

## 3. Check

```bash
git --version && gh auth status && node -v && python3 --version && claude --version
```

Every command must succeed. `codex --version` only if you use Codex.

## 4. Join the team repo

The lead invites you to the repository first.

```bash
gh repo clone <org>/<hack>
cd <hack>
claude
```

In Claude Code:

1. Accept the **trust** dialog and the **plugin** prompt (superpowers, frontend-design, mattpocock-skills).
   If you missed it: `/plugin install superpowers@claude-plugins-official`,
   `/plugin install frontend-design@claude-plugins-official` and
   `/plugin install mattpocock-skills@claude-plugins-official`.
2. `/agents` lists `scout`, `reviewer` and `tester`. If not, you are not in the repo folder.

Codex users additionally:

- Run `codex` once in the repo and accept the trust prompt (loads `.codex/`).
- For `/codex:review` inside Claude Code:
  `/plugin marketplace add openai/codex-plugin-cc`, then `/plugin install codex@openai-codex`.

Done. How to work from here: [`workflow.md`](workflow.md), section "Your loop".
