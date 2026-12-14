---
name: project-init
description: Initialize a new project created from this hackathon template - ask for the idea, project type and stack, then fill AGENTS.md (overview + commands), IDEA.md, .gitignore, .editorconfig, .env.example and an app CI workflow. Use only when the user explicitly runs /project-init or $project-init right after "Use this template".
disable-model-invocation: true
---

# Project init

Turns the generic template into this team's project. Run it once, on a branch, right after
the repository was created from the template. Work through the steps in order and show the
user every change before you commit.

## 0. Preconditions

- `git status` is clean and you are on a new branch `<name>/0-project-init` (create it from
  `origin/main` if needed). Never commit to `main`.
- `AGENTS.md` still contains `Not initialized yet` between the `project-init:overview`
  markers. If not, the project is already initialized: stop and ask what should change.

## 1. Ask (one message, short answers are fine)

Read `IDEA.md` first; the team usually fills it before running this skill. Ask only what it
does not already answer:

1. Project name and the problem in one sentence.
2. Project type: web app (frontend + backend), web app (one part), API/backend, CLI, mobile,
   data/ML, other.
3. Stack: language, framework, package manager, test runner, database (if any). For frontend +
   backend: the stack of each part (default: Vite + React frontend, FastAPI backend).
4. Ports the dev server uses (default per stack, see the reference).
5. Does the project use external datasets (open data, APIs, map extracts)? If yes: which ones,
   and who owns the fetch script.
6. Where does the demo run: deployed (which platform) or only on a laptop? Default for a web
   app: one Docker image, deployed from `main` (see "Deploy" in the reference).

If the team has no idea yet, offer superpowers `brainstorming` first and come back.
Do not guess a stack the user did not confirm.

## 2. IDEA.md

Keep what the team already wrote. Add only what the user answered in step 1 (usually the
problem and the shared contracts). Leave unanswered questions in place; do not invent answers.

## 3. AGENTS.md

Replace only the content **between** the markers, keep the markers:

- `<!-- project-init:overview -->`: 2–3 sentences: what the project is, stack, where the code
  lives (e.g. `src/`, `app/`).
- `<!-- project-init:commands -->`: the table with exactly one command per purpose (install,
  dev server, test, lint, format, build). Use the commands from
  [references/stacks.md](references/stacks.md) for the chosen stack, adjusted to the user's
  answers. A purpose the stack does not have gets `n/a`. For frontend + backend use the
  table with the extra "One part only" column from the reference; the first column stays one
  command per purpose (`make …`). Add a **Deploy** row when the demo is deployed.

Do not change any other section of `AGENTS.md`.

## 4. Repository files

- `.gitignore`: append the stack block from the reference below the line
  `# --- project-init: stack-specific entries below ---`. Never remove existing entries
  (they protect secrets and browser state).
- `.editorconfig`: adjust indentation if the stack's convention differs (e.g. Python 4 spaces,
  Go tabs).
- `.env.example`: add the variables the app needs, with placeholder values only. Keep `PORT`.
- `.github/workflows/app.yml`: create it from the reference template for the stack. Job name
  `app` (frontend + backend: jobs `backend`, `frontend` and `image`). Keep actions pinned to
  full commit SHAs and `permissions: contents: read`.
- Frontend + backend: `Makefile`, `Dockerfile`, `.dockerignore` and `API_PORT` in
  `.env.example` from the reference. Add the owners of both lockfiles, the API contract and the
  deployment to `IDEA.md`.
- External data (only if the answer to question 5 is yes), following
  [`docs/workflow.md`](../../../docs/workflow.md#data):
  - `data/README.md` with one row per dataset (columns: dataset, source URL, license and
    attribution, fetched, size, file). Leave cells the user did not answer empty.
  - A fetch script in the backend's language (Python: `scripts/fetch_data.py`, standard library
    only) that downloads each dataset into `$DATA_DIR` (default `data/raw/`), skips existing
    files and accepts `--force`. Add a **Fetch data** row to the commands table in `AGENTS.md`.
  - `data/sample/` with a small sample per dataset for tests (under 1 MB each).
  - `DATA_DIR=data/raw` in `.env.example` (uncomment the line) and the data owner in `IDEA.md`.

## 5. Scaffold (only if the user wants it now)

Offer to scaffold the app with the stack's official generator. Pin the generator version
(no `@latest`), run it in the repo root (or the agreed subfolder), and keep the generated
`.gitignore` entries by merging them into ours. Ask before installing anything globally.
For frontend + backend, follow the scaffold steps in the reference.

## 6. Verify and hand over

1. Run the install, lint and test commands you wrote into `AGENTS.md`; fix what is broken
   (an empty test suite that passes is fine). Frontend + backend: also `make build`, and
   `make image` if Docker is installed.
   Then run the steps of the template's own `ci` workflow (JSON, TOML, YAML, Markdown) on the
   new files. When a generated file breaks one of them (lockfiles, JSON with comments), exclude
   it in the lint config or in `ci.yml`; never edit generated files by hand.
2. Commit (`chore: initialize project`), push, open a PR with the template, and tell the
   user the next steps: lead creates the labels from `docs/agents/issue-tracker.md` (if not
   done) and, if the demo is deployed, connects the repository to the platform; then
   `writing-plans` → `to-tickets`.
