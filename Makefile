# Dev container: build, test and run the browser without root and without installing anything
# on the host. Needs only make and Docker (rootless or via the docker group) or rootless Podman.
# Details and troubleshooting: docs/docker.md.

# Container engine: docker if installed, else podman. Override: `make test ENGINE=podman`.
ENGINE ?= $(shell command -v docker >/dev/null 2>&1 && echo docker || echo podman)
# The tag is a hash of the Dockerfile and the toolchain pin: a change to either builds a new image.
IMAGE_NAME ?= browser-dev
IMAGE ?= $(IMAGE_NAME):$(shell cat Dockerfile rust-toolchain.toml | sha256sum | cut -c1-12)
# Cargo home, CEF (~1 GB) and the target dir. Point it at a bigger disk if your home quota is
# small: `make test BROWSER_CACHE=/goinfre/$$USER/browser`.
BROWSER_CACHE ?= $(HOME)/.cache/browser-dev
# 42 school machines: `make <target>-42` keeps the cache (and rootless Podman's images) on the
# big local disk /goinfre/$USER instead of the small home quota. See docs/docker.md.
GOINFRE ?= /goinfre/$(shell id -un)
GOINFRE_DIR = $(patsubst %/,%,$(GOINFRE))
# Podman's run state for the goinfre storage, apart from the default storage's. Without
# XDG_RUNTIME_DIR it falls back to a per-UID directory like Podman's own; the -42 targets create
# it private (mode 700) and refuse it unless it and its parent are yours, no symlinks and not
# writable by others.
PODMAN_RUNROOT ?= $(or $(XDG_RUNTIME_DIR),/tmp/podman-run-$(shell id -u))/browser-dev-containers
# Global engine flags, e.g. `--root DIR` for Podman's image storage (set by the -42 targets).
# They expand unquoted, so no path in them may contain a space (the -42 targets check theirs).
ENGINE_FLAGS ?=
# `make clean` only deletes a cache that carries this marker (written by `prepare`).
CACHE_MARKER = $(BROWSER_CACHE)/.browser-dev-cache
CACHE_DIRS = home smoke-home cargo cef target
# Extra flags for `$(ENGINE) build` and `$(ENGINE) run` (e.g. a proxy or `--network host`).
BUILD_FLAGS ?=
RUN_FLAGS ?=
# Arguments for suvo in `run` and `smoke`, e.g. ARGS=https://example.org
ARGS ?=
SMOKE_SECONDS ?= 20

HOST_UID ?= $(shell id -u)
HOST_GID ?= $(shell id -g)

# Files written to the bind-mounted checkout must belong to the host user:
# podman (also behind a docker shim): keep the user namespace mapping;
# rootless docker: container root already is the host user;
# rootful docker (docker group): run as the host UID:GID.
ENGINE_KIND := $(shell if $(ENGINE) --version 2>/dev/null | grep -qi podman; then echo podman; \
	elif $(ENGINE) info --format '{{.SecurityOptions}}' 2>/dev/null | grep -q rootless; then echo docker-rootless; \
	else echo docker; fi)
ifeq ($(ENGINE_KIND),podman)
USER_FLAGS ?= --userns=keep-id
else ifeq ($(ENGINE_KIND),docker-rootless)
USER_FLAGS ?=
else
USER_FLAGS ?= --user $(HOST_UID):$(HOST_GID)
endif

TTY := $(shell [ -t 0 ] && echo -it)
XAUTH ?= $(or $(XAUTHORITY),$(HOME)/.Xauthority)

# A fixed hostname lets Chromium clear its own stale profile lock after a killed run. It also
# means Chromium cannot tell two containers apart: one `make run` per cache at a time.
CONTAINER = $(ENGINE) $(ENGINE_FLAGS) run --rm --init $(TTY) $(USER_FLAGS) --hostname browser-dev \
	--security-opt label=disable --shm-size=1g \
	-v "$(CURDIR)":/work -w /work -v "$(BROWSER_CACHE)":/cache \
	-e HOME=/cache/home -e CARGO_HOME=/cache/cargo -e CEF_PATH=/cache/cef \
	-e CARGO_TARGET_DIR=/cache/target \
	$(RUN_FLAGS)

# The scripts below contain no single quotes: they run as bash -c '...' bash $(ARGS), so ARGS
# reach suvo as "$$@" with the host shell's quoting.
# Headless start under Xvfb: pass if suvo still runs after SMOKE_SECONDS or exited 0.
SMOKE_SCRIPT = cargo build -p suvo || exit 1; \
	Xvfb :99 -screen 0 1280x800x24 -nolisten tcp >/tmp/xvfb.log 2>&1 & xvfb=$$!; export DISPLAY=:99; \
	for i in $$(seq 50); do [ -e /tmp/.X11-unix/X99 ] && break; sleep 0.1; done; \
	"$$CARGO_TARGET_DIR/debug/suvo" --no-sandbox "$$@" & app=$$!; \
	for i in $$(seq $(SMOKE_SECONDS)); do kill -0 $$app 2>/dev/null || break; sleep 1; done; \
	mkdir -p .playwright-cli; import -window root .playwright-cli/docker-smoke.png; \
	if kill -0 $$app 2>/dev/null; then echo "smoke: pass (still running after $(SMOKE_SECONDS)s)"; \
	kill $$app; wait $$app; status=0; \
	else wait $$app; status=$$?; echo "smoke: suvo exited with $$status"; fi; \
	echo "smoke: screenshot in .playwright-cli/docker-smoke.png"; kill $$xvfb; exit $$status

# The host's Xauthority with every entry made valid for any hostname (the container has its own).
RUN_SCRIPT = if [ -f /tmp/host-xauth ]; then \
	xauth -f /tmp/host-xauth nlist | sed "s/^..../ffff/" | xauth -f /tmp/.Xauthority nmerge -; \
	export XAUTHORITY=/tmp/.Xauthority; fi; \
	exec cargo run -p suvo -- --no-sandbox "$$@"

.DEFAULT_GOAL := help
.PHONY: help image prepare test lint fmt build release shell run smoke clean
TARGETS_42 = image test lint fmt build release shell run smoke clean
.PHONY: $(addsuffix -42,$(TARGETS_42))

help: ## Show this help
	@grep -E '^[a-z]+:.*## ' $(MAKEFILE_LIST) | awk -F ':.*## ' '{printf "  make %-7s %s\n", $$1, $$2}'
	@echo "  make <target>-42  the same with the cache in $(GOINFRE_DIR)/browser-dev (42 machines), e.g. make run-42"
	@echo "  Variables: ENGINE=$(ENGINE) ($(ENGINE_KIND)) BROWSER_CACHE=$(BROWSER_CACHE) IMAGE=$(IMAGE)"

image: ## Build the dev image
	$(ENGINE) $(ENGINE_FLAGS) build $(BUILD_FLAGS) -t $(IMAGE) -t $(IMAGE_NAME):latest .

# Cache dirs are created here, as the host user, so the engine does not create them as root.
# The marker is written only into a new or empty directory, so `clean` can never delete another
# project's folders that happen to share a name with ours. A relative path would make the engine
# create a named volume instead of a bind mount.
prepare:
	@case "$(BROWSER_CACHE)" in /*) ;; *) \
		echo "refusing to use '$(BROWSER_CACHE)': BROWSER_CACHE must be an absolute path" >&2; exit 1;; esac
	@if [ ! -f "$(CACHE_MARKER)" ]; then \
		if [ -d "$(BROWSER_CACHE)" ]; then \
			entries=$$(ls -A "$(BROWSER_CACHE)") || { echo "refusing to use '$(BROWSER_CACHE)': cannot read it" >&2; exit 1; }; \
			if [ -n "$$entries" ]; then \
				echo "refusing to use '$(BROWSER_CACHE)': not empty and not a browser-dev cache; pick a new or empty directory" >&2; exit 1; \
			fi; \
		fi; \
		mkdir -p "$(BROWSER_CACHE)" && touch "$(CACHE_MARKER)" || exit 1; \
	fi
	@for d in $(CACHE_DIRS); do mkdir -p "$(BROWSER_CACHE)/$$d" || exit 1; done
	@$(ENGINE) $(ENGINE_FLAGS) image inspect $(IMAGE) >/dev/null 2>&1 || $(MAKE) image

test: prepare ## cargo fmt --check, clippy -D warnings and cargo test, in the container
	$(CONTAINER) $(IMAGE) bash -c 'cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace'

lint: prepare ## cargo fmt --check and clippy -D warnings
	$(CONTAINER) $(IMAGE) bash -c 'cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings'

fmt: prepare ## cargo fmt --all
	$(CONTAINER) $(IMAGE) cargo fmt --all

build: prepare ## Release build of suvo (binary in the cache: target/release)
	$(CONTAINER) $(IMAGE) cargo build --release -p suvo

release: prepare ## Release archive with SHA256SUMS in dist/ (current commit; downloads the filter lists)
	$(CONTAINER) -e SUVO_VERSION $(IMAGE) scripts/release.sh dist

shell: prepare ## Interactive shell in the container
	$(CONTAINER) $(IMAGE) bash

run: prepare ## Start suvo on the host's X11 display (Wayland: XWayland)
	@[ -n "$(DISPLAY)" ] || { echo "DISPLAY is not set: run this from a graphical session" >&2; exit 1; }
	xauth="$(XAUTH)"; if [ -f "$$xauth" ]; then set -- -v "$$xauth:/tmp/host-xauth:ro"; else set --; fi; \
	$(CONTAINER) --ipc=host -e DISPLAY="$(DISPLAY)" -v /tmp/.X11-unix:/tmp/.X11-unix:ro "$$@" \
		$(IMAGE) bash -c '$(RUN_SCRIPT)' bash $(ARGS)

smoke: prepare ## Headless start under Xvfb, screenshot to .playwright-cli/docker-smoke.png
	$(CONTAINER) -e HOME=/cache/smoke-home $(IMAGE) bash -c '$(SMOKE_SCRIPT)' bash $(ARGS)

clean: ## Remove what prepare made in BROWSER_CACHE (needs its marker file)
	@[ -f "$(CACHE_MARKER)" ] || { echo "refusing to clean '$(BROWSER_CACHE)': no .browser-dev-cache marker" >&2; exit 1; }
	cd "$(BROWSER_CACHE)" && rm -rf $(CACHE_DIRS) .browser-dev-cache
	@rmdir "$(BROWSER_CACHE)" 2>/dev/null || echo "kept $(BROWSER_CACHE): it holds other files"

# `make run-42` = `make run` with BROWSER_CACHE in /goinfre/$USER/browser-dev and, for Podman,
# the image storage in /goinfre/$USER/containers (rootful or rootless Docker keeps its own storage).
$(addsuffix -42,$(TARGETS_42)):
	@case "$(GOINFRE_DIR)" in *" "*) echo "GOINFRE must not contain spaces: '$(GOINFRE)'" >&2; exit 1;; /*) ;; *) \
		echo "GOINFRE must be an absolute path: '$(GOINFRE)'" >&2; exit 1;; esac
	@[ -d "$(dir $(GOINFRE_DIR))" ] || { echo "$(dir $(GOINFRE_DIR)) not found: the -42 targets are for 42 machines; use make $(@:-42=)" >&2; exit 1; }
ifeq ($(ENGINE_KIND),podman)
	@[ "$@" = clean-42 ] || { d="$(patsubst %/,%,$(PODMAN_RUNROOT))"; \
	case "$$d" in *" "*) echo "PODMAN_RUNROOT must not contain spaces: '$$d'" >&2; exit 1;; /?*/?*) ;; *) \
		echo "PODMAN_RUNROOT must be an absolute path below a parent directory: '$$d'" >&2; exit 1;; esac; \
	for x in "$${d%/*}" "$$d"; do \
		[ -L "$$x" ] || [ -d "$$x" ] || mkdir -p -m 700 "$$x" || exit 1; \
		if [ -L "$$x" ] || [ ! -O "$$x" ] || [ -n "$$(find "$$x" -maxdepth 0 -perm /022)" ]; then \
			echo "refusing to use PODMAN_RUNROOT '$$d': $$x must be your own directory, not a symlink and not writable by others" >&2; exit 1; fi; \
	done; }
endif
	@$(if $(filter clean-42,$@),:,mkdir -p "$(GOINFRE_DIR)")
	$(MAKE) $(@:-42=) BROWSER_CACHE="$(GOINFRE_DIR)/browser-dev" \
		$(if $(filter podman,$(ENGINE_KIND)),ENGINE_FLAGS="--root $(GOINFRE_DIR)/containers --runroot $(PODMAN_RUNROOT)")
