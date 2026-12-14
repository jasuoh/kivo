# Stack reference for project-init

Defaults for the most common hackathon stacks. Adjust to what the user actually chose; for
other stacks, follow the same shape (one command per purpose, pinned CI actions).

Action pins (full SHAs, checked 2026-10-22). When you bump one, bump the comment too.

| Action | Version | SHA |
|---|---|---|
| `actions/checkout` | v7.0.1 | `3d3c42e5aac5ba805825da76410c181273ba90b1` |
| `actions/setup-node` | v7.1.0 | `949feb2413d6458794dcd2491c4babbbce0c15c1` |
| `pnpm/action-setup` | v6.1.0 | `ea17c68df8912ef543352723c149a84f56e3d413` |
| `actions/setup-python` | v7.1.0 | `6d4fd22b20465ccc0f7354476588e8df7c9ca0e0` |
| `astral-sh/setup-uv` | v10.3.2 | `07a047e608db84b3d8c06cd9a7c7dcc9c355c18e` |
| `actions/setup-go` | v7.0.0 | `b7ad1dad31e06c5925ef5d2fc7ad053ef454303e` |

## Node / TypeScript (pnpm)

| Purpose | Command |
|---|---|
| Install | `pnpm install --frozen-lockfile` (locally: `pnpm install`) |
| Dev server | `pnpm dev` (default `PORT=3000`) |
| Test | `pnpm test` |
| Lint | `pnpm lint` |
| Format | `pnpm format` |
| Build | `pnpm build` |

Add the scripts to `package.json` if the generator did not. Set `"packageManager"` in
`package.json` so `pnpm/action-setup` picks the right version.

`.gitignore`:

```gitignore
node_modules/
dist/
build/
.next/
.turbo/
coverage/
*.tsbuildinfo
```

`.github/workflows/app.yml`:

```yaml
name: app
on:
  push:
    branches: [main]
  pull_request:
permissions:
  contents: read
jobs:
  app:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7.0.1
        with:
          persist-credentials: false
      - uses: pnpm/action-setup@ea17c68df8912ef543352723c149a84f56e3d413 # v6.1.0
      - uses: actions/setup-node@949feb2413d6458794dcd2491c4babbbce0c15c1 # v7.1.0
        with:
          node-version: 22
          cache: pnpm
      - run: pnpm install --frozen-lockfile
      - run: pnpm lint
      - run: pnpm test
      - run: pnpm build
```

With npm instead of pnpm: drop `pnpm/action-setup`, use `cache: npm`, `npm ci`, `npm run <script>`.

## Python (uv)

| Purpose | Command |
|---|---|
| Install | `uv sync` |
| Dev server | `uv run <entrypoint>` (e.g. `uv run fastapi dev`, default `PORT=8000`) |
| Test | `uv run pytest` |
| Lint | `uv run ruff check .` |
| Format | `uv run ruff format .` |
| Build | `uv build` (libraries) or `n/a` |

`.editorconfig`: add `[*.py]` with `indent_size = 4`.

`.gitignore`:

```gitignore
__pycache__/
*.py[cod]
.venv/
.pytest_cache/
.ruff_cache/
.mypy_cache/
dist/
*.egg-info/
```

`.github/workflows/app.yml`:

```yaml
name: app
on:
  push:
    branches: [main]
  pull_request:
permissions:
  contents: read
jobs:
  app:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7.0.1
        with:
          persist-credentials: false
      - uses: astral-sh/setup-uv@07a047e608db84b3d8c06cd9a7c7dcc9c355c18e # v10.3.2
      - run: uv sync --locked
      - run: uv run ruff check .
      - run: uv run ruff format --check .
      - run: uv run pytest
```

## Frontend + backend (Vite + FastAPI)

For a web app with a separate frontend and backend. Tested end to end (install, lint, test,
dev server with proxy, Docker image) on 2026-10-26 with create-vite 9.3.1 (`react-ts`),
pnpm 10.34.9, uv 0.11.32 and Python 3.13. Every developer needs uv and pnpm 10 or newer
(pnpm switches itself to the version pinned in `frontend/package.json`). Other pairs (e.g. Vite + Express) follow the same
shape: two folders, a root `Makefile`, one Docker image.

Layout:

```text
backend/        FastAPI app (uv): pyproject.toml, uv.lock, app/main.py, tests/
frontend/       Vite app (pnpm): package.json, pnpm-lock.yaml, vite.config.ts, src/
Makefile        one command per purpose for the whole repository
Dockerfile      one image: builds the frontend, the backend serves it
.dockerignore
```

Rules that keep the two parts out of each other's way:

- Every backend route starts with `/api`. In dev, Vite proxies `/api` to the backend; in
  production, the backend serves the built frontend. Same origin everywhere, so no CORS setup.
  Client-side routes (`/route`, `/quests/42`) get `index.html` in production too, so a reload
  or a shared link works on the deployed demo.
- Do not `include` `.env` in the `Makefile`: Make would keep quotes and cut values at `#`.
  The backend reads `.env` through `uv run --env-file`.
- Two lockfiles (`backend/uv.lock`, `frontend/pnpm-lock.yaml`), one owner each in `IDEA.md`.
- The API contract (routes, request and response shapes) is agreed before the split and
  written down in `docs/decisions/`. FastAPI publishes it at `/api/docs` once implemented.
- Each worktree gets two ports: `PORT` = 3000 + issue number (frontend) and
  `API_PORT` = 8000 + issue number (backend).

Commands table for `AGENTS.md` (replaces the default table between the markers):

| Purpose | Whole repository | One part only |
|---|---|---|
| Install | `make install` | `cd backend && uv sync` · `cd frontend && pnpm install` |
| Dev server | `make dev` (frontend on `PORT`, backend on `API_PORT`) | `make dev-backend` · `make dev-frontend` |
| Test | `make test` | `cd backend && uv run pytest` · `cd frontend && pnpm test` |
| Lint | `make lint` | `cd backend && uv run ruff check .` · `cd frontend && pnpm lint` |
| Format | `make format` | `cd backend && uv run ruff format .` · `cd frontend && pnpm format` |
| Build | `make build` (frontend bundle) | `cd frontend && pnpm build` |
| Deploy | push to `main` (the platform builds the `Dockerfile`); check locally with `make image` | n/a |

Scaffold (step 5):

```bash
uv init --app --no-workspace --name backend backend
(cd backend && rm -f main.py README.md .python-version \
  && uv add "fastapi[standard]" && uv add --dev pytest ruff)
pnpm create vite@9.3.1 frontend --template react-ts --no-interactive
(cd frontend && pnpm add -D vitest prettier)
```

Then write the files below, remove the `readme` line from `backend/pyproject.toml`, run
`make install` and `make format` once (the generator's files are not Prettier-formatted),
and check that `make lint`, `make test` and `make build` pass.

`frontend/package.json`: pin pnpm and add the missing scripts. Keep pnpm at 10: the
Corepack bundled with Node 22 cannot start pnpm 12.

```json
{
  "packageManager": "pnpm@10.34.9",
  "scripts": {
    "test": "vitest run --passWithNoTests",
    "format": "prettier --write .",
    "format:check": "prettier --check ."
  }
}
```

`frontend/vite.config.ts`:

```ts
import react from '@vitejs/plugin-react'
import { defineConfig } from 'vite'

export default defineConfig({
  plugins: [react()],
  server: {
    // Same origin in dev and production: the backend serves /api/*, so no CORS setup.
    proxy: {
      '/api': `http://localhost:${process.env.API_PORT ?? 8000}`,
    },
  },
})
```

`backend/app/main.py` (plus an empty `backend/app/__init__.py`):

```python
import os
from pathlib import Path

from fastapi import FastAPI
from fastapi.staticfiles import StaticFiles
from starlette.exceptions import HTTPException

app = FastAPI(docs_url="/api/docs", openapi_url="/api/openapi.json")


@app.get("/api/health")
def health() -> dict[str, str]:
    return {"status": "ok"}


class FrontendFiles(StaticFiles):
    """Serve index.html for client-side routes (e.g. /route), as Vite does in dev.

    Missing files (a name with an extension) and unknown /api paths stay 404.
    """

    async def get_response(self, path: str, scope):
        try:
            return await super().get_response(path, scope)
        except HTTPException as exc:
            client_route = not path.startswith("api") and "." not in Path(path).name
            if exc.status_code != 404 or not client_route:
                raise
            return await super().get_response("index.html", scope)


# Production: serve the built frontend from the same origin. Mounted last so /api/* wins.
default_static_dir = Path(__file__).resolve().parents[2] / "frontend" / "dist"
static_dir = Path(os.environ.get("STATIC_DIR", default_static_dir))
if static_dir.is_dir():
    app.mount("/", FrontendFiles(directory=static_dir, html=True), name="frontend")
```

`backend/tests/test_health.py`, and in `backend/pyproject.toml` the section
`[tool.pytest.ini_options]` with `pythonpath = ["."]`:

```python
from fastapi.testclient import TestClient

from app.main import app


def test_health() -> None:
    response = TestClient(app).get("/api/health")
    assert response.status_code == 200
    assert response.json() == {"status": "ok"}
```

`Makefile` (recipe lines are indented with a tab):

<!-- markdownlint-disable MD010 -->
```make
# One command per purpose for the whole repository (AGENTS.md section 2).
# Make reads only the ports from .env (PORT for the frontend, API_PORT for the backend). The
# backend gets the whole .env through uv's dotenv parser, which keeps quotes and # intact.
env_value = $(shell sed -n 's/^$(1)=//p' .env 2>/dev/null | tail -n 1)
PORT ?= $(or $(call env_value,PORT),3000)
API_PORT ?= $(or $(call env_value,API_PORT),8000)
export PORT API_PORT
UV_ENV := $(if $(wildcard .env),--env-file $(CURDIR)/.env)

.PHONY: install dev dev-backend dev-frontend test lint format build image

install:
	cd backend && uv sync
	cd frontend && pnpm install

dev:
	$(MAKE) -j2 dev-backend dev-frontend

dev-backend:
	cd backend && uv run $(UV_ENV) fastapi dev app/main.py --port $(API_PORT)

dev-frontend:
	cd frontend && pnpm dev --port $(PORT) --strictPort

test:
	cd backend && uv run pytest
	cd frontend && pnpm test

lint:
	cd backend && uv run ruff check . && uv run ruff format --check .
	cd frontend && pnpm lint && pnpm format:check

format:
	cd backend && uv run ruff format .
	cd frontend && pnpm format

build:
	cd frontend && pnpm build

image:
	docker build -t app .
```
<!-- markdownlint-enable MD010 -->

With external data, add a `data` target that runs the fetch script
(`uv run --project backend $(UV_ENV) python scripts/fetch_data.py`) and use `make data` as the
Fetch data command.

`Dockerfile`:

```dockerfile
# One image for the whole app: build the frontend, then serve it from the backend.

FROM node:22-slim AS frontend
WORKDIR /app/frontend
RUN corepack enable
COPY frontend/package.json frontend/pnpm-lock.yaml ./
RUN pnpm install --frozen-lockfile
COPY frontend/ ./
RUN pnpm build

FROM python:3.13-slim
RUN pip install --no-cache-dir uv==0.11.32
WORKDIR /app/backend
COPY backend/pyproject.toml backend/uv.lock ./
RUN uv sync --locked --no-dev --no-install-project
COPY backend/ ./
RUN uv sync --locked --no-dev
COPY --from=frontend /app/frontend/dist /app/frontend/dist

# External data (docs/workflow.md#data): bake a snapshot into the image.
# COPY scripts/ /app/scripts/
# ENV DATA_DIR=/app/data/raw
# RUN uv run --no-sync python /app/scripts/fetch_data.py

# Hosting platforms set PORT; 8000 is the local default.
ENV PORT=8000
EXPOSE 8000
CMD ["sh", "-c", "exec uv run --no-sync fastapi run app/main.py --host 0.0.0.0 --port \"$PORT\""]
```

`.dockerignore`:

```text
.git
.env
.env.*
**/node_modules
**/.venv
**/__pycache__
frontend/dist
data/raw
.playwright-cli
```

`.gitignore`: append the Python block and the Node block from above.
`.editorconfig`: add `[*.py]` with `indent_size = 4`.
`.env.example`: add `API_PORT=8000` below `PORT`.

`.github/workflows/app.yml` (three jobs; `image` proves the deploy build still works):

```yaml
name: app
on:
  push:
    branches: [main]
  pull_request:
permissions:
  contents: read
jobs:
  backend:
    runs-on: ubuntu-latest
    defaults:
      run:
        working-directory: backend
    steps:
      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7.0.1
        with:
          persist-credentials: false
      - uses: astral-sh/setup-uv@07a047e608db84b3d8c06cd9a7c7dcc9c355c18e # v10.3.2
      - run: uv sync --locked
      - run: uv run ruff check .
      - run: uv run ruff format --check .
      - run: uv run pytest
  frontend:
    runs-on: ubuntu-latest
    defaults:
      run:
        working-directory: frontend
    steps:
      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7.0.1
        with:
          persist-credentials: false
      - uses: pnpm/action-setup@ea17c68df8912ef543352723c149a84f56e3d413 # v6.1.0
        with:
          package_json_file: frontend/package.json
      - uses: actions/setup-node@949feb2413d6458794dcd2491c4babbbce0c15c1 # v7.1.0
        with:
          node-version: 22
          cache: pnpm
          cache-dependency-path: frontend/pnpm-lock.yaml
      - run: pnpm install --frozen-lockfile
      - run: pnpm lint
      - run: pnpm format:check
      - run: pnpm test
      - run: pnpm build
  image:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7.0.1
        with:
          persist-credentials: false
      - run: docker build -t app .
```

### Deploy

One container serves the API and the frontend under one URL. Any platform that builds a
`Dockerfile` from the GitHub repository works (for example Render, Fly.io, Railway or Google
Cloud Run); the team picks one in `IDEA.md`.

1. The lead connects the repository to the platform on day 1, right after the skeleton is
   merged, and turns on automatic deploys from `main`.
2. Health check path: `/api/health`. The container listens on `$PORT`.
3. Environment variables (API keys, settings) go into the platform's settings, never into the
   repository or the image.
4. Before relying on the platform, check it locally:
   `make image && docker run --rm -p 8000:8000 app`, then open <http://localhost:8000>.
5. Offline fallback for the demo: build the image on the demo laptop the evening before and
   run it there.

## Go

| Purpose | Command |
|---|---|
| Install | `go mod download` |
| Dev server | `go run ./cmd/<app>` (default `PORT=8080`) |
| Test | `go test ./...` |
| Lint | `go vet ./...` |
| Format | `gofmt -w .` |
| Build | `go build ./...` |

`.editorconfig`: add `[*.go]` with `indent_style = tab`.

`.gitignore`:

```gitignore
/bin/
*.test
*.out
```

`.github/workflows/app.yml`:

```yaml
name: app
on:
  push:
    branches: [main]
  pull_request:
permissions:
  contents: read
jobs:
  app:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7.0.1
        with:
          persist-credentials: false
      - uses: actions/setup-go@b7ad1dad31e06c5925ef5d2fc7ad053ef454303e # v7.0.0
        with:
          go-version-file: go.mod
      - run: go vet ./...
      - run: test -z "$(gofmt -l .)"
      - run: go test ./...
      - run: go build ./...
```
