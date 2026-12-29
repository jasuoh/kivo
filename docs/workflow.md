# Hackathon workflow

How several people, each with Claude Code (Codex optional), work on one repository at the same
time. Install first: [`setup.md`](setup.md). The short version is section 5 of [`AGENTS.md`](../AGENTS.md); this file has the
commands and the reasons. The game plan (roles, time plan, team rhythm) is in
[`playbook.md`](playbook.md).

## Roles

| Role | Who | Responsibilities |
|---|---|---|
| **Lead** | one person | creates the labels, owns `main`, merges PRs, reassigns stale claims, keeps `IDEA.md` honest |
| **Builder** | everyone (the lead too) | claims issues, works in a worktree, opens PRs with evidence, reviews other people's PRs |
| **Owner** of a shared file | named in `IDEA.md` | the only person who edits it (lockfile, migrations, generated code, API contract) |

Agent roles (`scout`, `reviewer`, `tester`) are responsibilities a session can delegate to,
not processes that run on their own. See [`AGENTS.md`](../AGENTS.md#agent-roles).

## 0. Before the clock starts (lead, ~10 min)

```bash
gh repo create <org>/<hack> --template <owner>/<template> --private --clone
cd <hack>
# labels + squash-only merges: commands in docs/agents/issue-tracker.md#labels
gh repo edit --add-collaborator ...    # or invite in the web UI
```

Everyone (lead too): follow [`setup.md`](setup.md) once (install, log in, clone, accept the
trust and plugin prompts).

## 1. Scope (all, ~30 min)

1. Fill [`IDEA.md`](../IDEA.md) together; superpowers `brainstorming` helps.
2. Run `/project-init` (Claude) or `$project-init` (Codex) once: it reads `IDEA.md` and sets
   stack, commands and CI.
3. Agree on **shared contracts** (API shape, data model, routes) and write them down
   (a type file, an OpenAPI stub, or an ADR in `docs/decisions/`).
4. Name an **owner** for every shared file. Everyone else asks the owner instead of editing.
5. One person builds the **skeleton** (folders, types, empty modules) and merges it first.
   After that, parallel work touches different files.

## 2. Plan → issues

```text
superpowers writing-plans   → plan for the whole demo
to-tickets                  → one GitHub issue per vertical slice, with blocking edges
```

Issues are the only task list. Labels, blocking edges and claim commands:
[`docs/agents/issue-tracker.md`](agents/issue-tracker.md).

## 3. Your loop: claim, own folder, build

### Why agents of different people do not overwrite each other

| Layer | Rule | What it prevents |
|---|---|---|
| Task | Claim the issue before you start; only claimed issues are worked on | two people building the same thing |
| Files | Each issue names its files ("Affected files"); shared files have one owner (`IDEA.md`) | two branches editing the same file |
| Folder | **One worktree per issue, one writing agent per worktree** | two agents writing into the same checkout |
| Branch | One branch per issue; only its owner pushes to it | pushes overwriting someone's commits |
| Runtime | Own `PORT` and test database per worktree | dev servers and tests clashing |
| `main` | Nobody pushes to `main`; the lead merges PRs | half-finished work landing on everyone |

Your main checkout (`../hack`) stays on `main` and clean: use it for planning, issues and
`git pull`, never for writing code. Read-only agents (`scout`, `reviewer`) may run anywhere.
Want a second building agent? Claim a second issue and give it its own worktree.

### Step by step (example: issue 12, you are `alex`)

**1. Check and claim** (all three steps before writing code):

```bash
gh issue view 12 --json assignees --jq '.assignees | length'   # must print 0
gh issue edit 12 --add-assignee @me --add-label claimed
gh issue comment 12 --body "claimed: alex/12-login-form"
```

**2. Own folder and branch from the latest `main`:**

```bash
git fetch origin
git worktree add -b alex/12-login-form ../hack-12 origin/main
cd ../hack-12
```

**3. Own `.env`:** copy it and set `PORT` to the base port plus the issue number
(3000 + 12 = 3012). With a separate backend, do the same for `API_PORT` (8000 + 12 = 8012).
Issue numbers are unique, so ports never collide across the team.
If the app has a database, give the test database the same suffix. Keep `DATA_DIR` as
copied: all worktrees share the downloads of the main checkout (see [Data](#data)).

```bash
cp ../hack/.env .env 2>/dev/null || cp .env.example .env
# edit .env: PORT=3012, API_PORT=8012, TEST_DATABASE_URL=.../app_test_12
```

**4. Install and start:** run the Install command from `AGENTS.md` (each worktree is a fresh
checkout), then start `claude` (or `codex`) **in this folder**. If the project uses external
data and `$DATA_DIR` is still empty, run the Fetch data command once.

**5. Clean up after the merge:**

```bash
cd ../hack && git pull
git worktree remove ../hack-12
git branch -D alex/12-login-form   # -D because the squash merge has a new commit id
```

## 4. Implement

1. `scout` maps the relevant files and conventions (read-only).
2. Implement with superpowers `test-driven-development`: failing test, code, green.
3. `tester` runs the test and lint commands and reports only failures.
4. Commit small, Conventional Commits. Catch up with `main` by merging it, not rebasing:
   `git fetch origin && git merge origin/main`. A pushed branch never needs a force-push, and the
   squash merge keeps `main` linear anyway.

Stuck on a bug → `systematic-debugging`. Big refactor → stop and ask the lead; it probably
touches shared files.

### UI work and the design system

Four skills cover the frontend. Each has its moment; use them in this order so that several
agents produce one look instead of one look per issue.

| When | Skill | Result |
|---|---|---|
| Once, hour 0 (design owner) | `ui-ux-pro-max`: `python3 .agents/skills/ui-ux-pro-max/scripts/search.py "<product> <audience> <mood>" --design-system --persist -p "<Project>" --output-dir .`; optionally `taste-skill` (`draw.mjs`) to pick the art direction | `design-system/<project>/MASTER.md`: palette, fonts, spacing, style, UX rules. A shared file with one owner (`IDEA.md`) |
| Every UI issue | `frontend-design` or `taste-skill` while building | screens that use only the colors, fonts and spacing from `MASTER.md` |
| Polish phase | `taste-skill` look-and-fix loop (`inspect.mjs` screenshots) on the screens the demo shows | fewer "AI-made" tells |
| Review | `web-design-guidelines` + `playwright-cli` | accessibility, focus, mobile width |

Rules:

- `MASTER.md` wins. A skill that suggests other colors or fonts adapts to it; changing the design
  system is a change to a shared file and goes through its owner.
- Page-specific deviations go into `design-system/<project>/pages/<page>.md`
  (`--page <page>` with `ui-ux-pro-max`), not into the component.
- `taste-skill` writes its output to `.taste-skill/` (git-ignored) and its history to
  `~/.taste-skill/`. `taste-skill`'s `assets.mjs` downloads images from public archives
  (Openverse, NASA, Met Museum, Wikimedia): run it only when you want such an image, and keep
  the credits it records.

## 5. Review

| Step | Who | Required |
|---|---|---|
| Intermediate review | superpowers `requesting-code-review` (same model family) | optional |
| **Final review** | a **fresh** reviewer, not the session that wrote the code: the Claude `reviewer` agent in a new session, or `/codex:review` if you have Codex (a different model catches different bugs) | **yes** |
| UI review | web UIs: `web-design-guidelines` + `playwright-cli` browser check (desktop and mobile width); native UIs: screenshots of the running app; screens follow `design-system/<project>/MASTER.md` | for UI changes |
| Human look | another team member skims the PR | recommended |

A review is valid for exactly one head SHA. Write the reviewed SHA into the PR. New commits
→ new final review.

For security-sensitive changes, run the review from a session that cannot write:
Claude Code in plan mode (or `codex -s read-only`).

## 6. Pull request and merge

```bash
git fetch origin && git merge origin/main   # before the final review, not after
git push -u origin alex/12-login-form
gh pr create --title "feat: login form" --body-file pr.md --label needs-review   # pr.md follows .github/pull_request_template.md
```

- CI must be green (or, [when GitHub starts no jobs](#when-github-starts-no-ci-jobs), the same checks run
  locally). Red CI → `gh-fix-ci`. Review comments → `gh-address-comments`.
- The **lead** merges (`main` has no branch protection yet, so nothing enforces this except
  the team):

  ```bash
  gh pr merge 34 --squash --delete-branch --match-head-commit <reviewed-sha>
  ```

  `--match-head-commit` refuses the merge if someone pushed after the review.
- With branch protection (Settings → Branches: required check `ci`, one approval
  that new commits dismiss), auto-merge is allowed, still bound to the reviewed SHA:
  `gh pr merge 34 --auto --squash --delete-branch --match-head-commit <reviewed-sha>`.

## 7. Handoff

Before you stop (end of session, break, switching issue), comment on the issue:

```markdown
**Handoff** – Sat 14:30
- Status: form renders, validation works
- Next step: wire submit to POST /api/login
- Half-finished: error toast (branch has a failing test for it)
- Branch / SHA: `alex/12-login-form` @ `abc1234`
```

Decisions that others must know → `docs/decisions/NNNN-title.md`.
Something went wrong in a way that will bite again → `docs/pitfalls.md`.

## Releasing

Releases are built by CI from a tag and stay drafts until a person publishes them
(decision [0008](decisions/0008-release-pipeline.md)). Only the lead or the owner tags.

1. Tag the merged commit on `main` and push the tag (the tag is the version):
   `git fetch origin && git tag -a v0.1.0 origin/main -m "v0.1.0" && git push origin v0.1.0`.
2. The `release` workflow refuses a tag whose commit is not on `main`. Then it builds the Linux
   package with the current filter lists, writes `SHA256SUMS` and creates a **draft** release named after the tag (a tag with a suffix, like
   `v0.1.0-beta.1`, as a pre-release). Watch it under Actions. If GitHub starts no runs, build the
   same files yourself, see below.
3. Check the draft: download `suvo-linux-x86_64.tar.xz` and `SHA256SUMS`, run
   `sha256sum -c SHA256SUMS`, unpack it and start `suvo/suvo` on a desktop.
   Edit the generated notes.
   Users get their instructions from the `README.md` in the archive ([`install.md`](install.md)).
4. Publish the draft in the GitHub release page. A broken draft is deleted, never published;
   fix the cause and push a new tag (`v0.1.1`), never move a pushed tag.

Without GitHub Actions, step 2 is, on a clean checkout of the tagged commit (not a git worktree:
the container sees only this folder):

```bash
make release      # Ubuntu 24.04 container, like CI: archive and SHA256SUMS in dist/
gh release create v0.1.0 dist/suvo-linux-x86_64.tar.xz dist/SHA256SUMS \
  --draft --verify-tag --title v0.1.0 --generate-notes   # a beta also needs --prerelease
```

The script behind it is `scripts/release.sh`; the workflow runs the same one. The archive needs at
least the glibc of the system it was built on, so do not build a release on a newer distribution
than the image's.

## When GitHub starts no CI jobs

On 2026-12-23 every job failed at once for some hours because of the account's billing
([`pitfalls.md`](pitfalls.md)). If that happens again, look at the job's annotation first: if it names
payments or the spending limit, the red check says nothing about the change. Then run what the
workflows run and put the results into the PR:

| Change | Run |
|---|---|
| Rust code | lint and test commands of `AGENTS.md`, section 2 |
| Anything that can cause a request, a new switch or preference, startup | `cargo build -p suvo`, then `scripts/check_network.py` and `scripts/check_filter_update.py` (how: top of each file) |
| Tabs, downloads, uploads, session, storage, the shield, start-up | `cargo build -p suvo`, then `scripts/check_browser.py --need-portal` (how: top of the file) |
| Extensions, windows Chromium opens by itself | `cargo build -p suvo`, then `scripts/check_extensions.py`, and `scripts/check_network.py --extension scripts/extension` |
| Sign-in prompt (HTTP authentication) | `cargo build -p suvo`, then `scripts/check_sign_in.py` |
| Context menu of a page | `cargo build -p suvo`, then `scripts/check_context_menu.py` |
| Import from other browsers | `cargo build -p suvo`, then `scripts/check_import.py` |
| Camera and microphone, prompts of a page | `cargo build -p suvo`, then `scripts/check_devices.py` |
| Files dropped into a page | `cargo build -p suvo`, then `scripts/check_drop.py` |
| Notifications | `cargo build -p suvo`, then `scripts/check_notifications.py` (its header has the command) |
| `crates/chrome/src/blur.rs` | `xvfb-run -a cargo test --workspace --lib blur -- --ignored` |
| Packaging, dependencies, CEF | `SUVO_VERSION=none make release` in a clean, normal clone (not a worktree); it also checks the size budget |
| Dependencies | `cargo audit` |
| Markdown, YAML | `npx markdownlint-cli2@0.24.0`, `pipx run yamllint==1.38.0 --strict .` |
| `Dockerfile`, `Makefile`, other files | the steps of `docker.yml` and `ci.yml` |

The repository is public and GitHub's standard runners are free for public repositories, so this
should stay an exception.

## Which workflows run when

`ci` and `app` run on every pull request. `package`, `docker` and `audit` run on a pull request only
when it touches their files (`paths` in the workflow), so they cannot be required checks. `package`
also runs on every push to `main`: a package that grew over its budget through code alone shows up
there. A pull request that changes `release.yml` or the scripts it uses runs the release build
without creating a draft; the draft itself is only created for a pushed `v*` tag, so that part runs
for the first time with the first release.

## Updating CEF

At least every 4 weeks, and at once for a serious Chromium security fix (`docs/privacy.md`, "Security
trade-offs"). There is no bot for it yet (#17). If a renamed preference stops working, the pages of that storage
stay closed (#146). The local-state preference is only checked for the shared storage, so also read the line
`N/N hardening preferences applied` in the log.

1. Raise the `cef` version in `crates/webview/Cargo.toml` and let cargo update the lockfile. The build
   downloads the new CEF to `CEF_PATH`.
2. Run the tests. One fails on purpose until `CHROMIUM_RELEASED` in `crates/webview/src/runtime.rs`
   has the release date of the new Chromium.
3. Check that the switches, features and preferences in `docs/privacy.md` still exist in the new
   Chromium, and change the version named there and in `THIRD_PARTY_NOTICES.md`.
4. Run `scripts/check_network.py`, `scripts/check_filter_update.py`, `scripts/check_browser.py`,
   `scripts/check_sign_in.py`, `scripts/check_context_menu.py`, `scripts/check_devices.py`,
   `scripts/check_notifications.py`, `scripts/check_drop.py` and `scripts/check_extensions.py` (Chromium
   could drop the switch extensions depend on, decision 0004), and repeat the measurement in
   `docs/privacy.md`, "Component updates".
5. From CEF 160 on: remove the wheel event in `crates/webview/src/find.rs`; CEF scrolls to a match itself.
6. Open a page with an untrusted certificate: "Turn on enhanced protection" must not show. The check
   `certificate` knows only today's color of that box (`HIDE_ENHANCED` in `crates/webview/src/page.rs`).
7. Build the package, check the size budget and measure again ([`size.md`](size.md)).

## Data

For projects that use external datasets (open data, APIs, map extracts). `/project-init` sets
this up when the team says the project uses external data.

| Rule | Why |
|---|---|
| Raw downloads go to `$DATA_DIR` (default `data/raw/`, git-ignored) and are written only by the fetch script (Fetch data command in `AGENTS.md`) | every worktree and the deploy build get the same files; no large files in the Git history |
| The fetch script skips files that already exist; `--force` downloads again | rerunning it is cheap and safe |
| `data/README.md` lists every dataset: source URL, license and required attribution, date fetched, size | open licenses such as ODbL (OpenStreetMap) and CC BY require visible attribution in the app; judges ask where the data comes from |
| Small samples (under 1 MB each) are committed in `data/sample/`; tests and CI read only those, except the release build | tests never call external services, so CI is fast and does not flake |
| Download everything on day 1; the demo runs from local files | event Wi-Fi and public APIs fail at the worst moment |
| The fetch script and the data schema (field names, units) have one owner, named in `IDEA.md` | a renamed field breaks everyone's code at once |
| API keys for data sources go into `.env`, never into the script | see Safety in `AGENTS.md` |

**Download once, share across worktrees:** in the main checkout, set `DATA_DIR` in `.env` to
the absolute path of its `data/raw/` (for example `DATA_DIR=/home/alex/hack/data/raw`) and run
the Fetch data command there. Worktrees copy that `.env` (step 3), so they read the same files.
Only the data owner changes the script; everyone else asks for new datasets in an issue.

## Deploy

When the demo runs deployed, set it up on day 1, not on the last evening. For a web app with
frontend and backend, `/project-init` creates one `Dockerfile` that builds the frontend and
serves it from the backend: one container, one URL, no CORS (details: "Deploy" in
[`stacks.md`](../.agents/skills/project-init/references/stacks.md#deploy)).

- The lead connects the repository to the platform right after the skeleton is merged and
  turns on automatic deploys from `main`. From then on, every merge is live within minutes.
- CI builds the image on every PR that changes it (job `image`), so a broken deploy shows up before the merge.
- Settings and API keys go into the platform's environment variables, never into the repo.
- Keep the offline fallback: the evening before the pitch, build and run the image on the
  demo laptop (`make image`).

## Conflicts and shared files

- **Lockfile conflict:** take `main`'s lockfile, rerun the install command, commit the result.
  Never merge a lockfile by hand.
- **Migration conflict:** only the migrations owner creates migrations; others request them in
  the issue.
- **Same file, two branches:** the later PR merges `origin/main` and resolves. If it keeps happening, the
  issues were cut wrong; split by file ownership.

## Limits

- At most 3 agents in parallel per person; more burns usage limits without speeding up the team.
- Codex reviews are started by a person, never by a hook or a loop.
- Claude Agent Teams are experimental and expensive; enable them per person only
  (`.claude/settings.local.json`), never in the shared settings.
