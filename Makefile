# Dev container: build, test and run the browser without root and without installing anything
# on the host. Needs only make and Docker (rootless or via the docker group) or rootless Podman.
# Details and troubleshooting: docs/docker.md.

# Container engine: docker if installed, else podman. Override: `make test ENGINE=podman`.
ENGINE ?= $(shell command -v docker >/dev/null 2>&1 && echo docker || echo podman)
IMAGE ?= browser-dev
# Cargo home, CEF (~1 GB) and the target dir. Point it at a bigger disk if your home quota is
# small: `make test CACHE=/goinfre/$$USER/browser`.
CACHE ?= $(HOME)/.cache/browser-dev
# Extra flags for `$(ENGINE) build` and `$(ENGINE) run` (e.g. a proxy or `--network host`).
BUILD_FLAGS ?=
RUN_FLAGS ?=
# Arguments for browser-app in `run` and `smoke`, e.g. ARGS=https://example.org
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

# A fixed hostname lets Chromium clear its own stale profile lock after a killed run.
CONTAINER = $(ENGINE) run --rm --init $(TTY) $(USER_FLAGS) --hostname browser-dev \
	--security-opt label=disable --shm-size=1g \
	-v "$(CURDIR)":/work -w /work -v "$(CACHE)":/cache \
	-e HOME=/cache/home -e CARGO_HOME=/cache/cargo -e CEF_PATH=/cache/cef \
	-e CARGO_TARGET_DIR=/cache/target \
	$(RUN_FLAGS)

# Headless start under Xvfb: pass if browser-app still runs after SMOKE_SECONDS or exited 0.
SMOKE_SCRIPT = cargo build -p browser-app || exit 1; \
	Xvfb :99 -screen 0 1280x800x24 -nolisten tcp >/tmp/xvfb.log 2>&1 & xvfb=$$!; export DISPLAY=:99; \
	for i in $$(seq 50); do [ -e /tmp/.X11-unix/X99 ] && break; sleep 0.1; done; \
	"$$CARGO_TARGET_DIR/debug/browser-app" --no-sandbox $(ARGS) & app=$$!; \
	for i in $$(seq $(SMOKE_SECONDS)); do kill -0 $$app 2>/dev/null || break; sleep 1; done; \
	mkdir -p .playwright-cli; import -window root .playwright-cli/docker-smoke.png; \
	if kill -0 $$app 2>/dev/null; then echo "smoke: pass (still running after $(SMOKE_SECONDS)s)"; \
	kill $$app; wait $$app; status=0; \
	else wait $$app; status=$$?; echo "smoke: browser-app exited with $$status"; fi; \
	echo "smoke: screenshot in .playwright-cli/docker-smoke.png"; kill $$xvfb; exit $$status

# The host's Xauthority with every entry made valid for any hostname (the container has its own).
RUN_SCRIPT = if [ -f /tmp/host-xauth ]; then \
	xauth -f /tmp/host-xauth nlist | sed 's/^..../ffff/' | xauth -f /tmp/.Xauthority nmerge -; \
	export XAUTHORITY=/tmp/.Xauthority; fi; \
	exec cargo run -p browser-app -- --no-sandbox $(ARGS)

.DEFAULT_GOAL := help
.PHONY: help image prepare test lint fmt build shell run smoke clean

help: ## Show this help
	@grep -E '^[a-z]+:.*## ' $(MAKEFILE_LIST) | awk -F ':.*## ' '{printf "  make %-7s %s\n", $$1, $$2}'
	@echo "  Variables: ENGINE=$(ENGINE) ($(ENGINE_KIND)) CACHE=$(CACHE) IMAGE=$(IMAGE)"

image: ## Build the dev image
	$(ENGINE) build $(BUILD_FLAGS) -t $(IMAGE) .

# Cache dirs are created here, as the host user, so the engine does not create them as root.
prepare:
	@mkdir -p "$(CACHE)/home" "$(CACHE)/cargo" "$(CACHE)/cef" "$(CACHE)/target"
	@$(ENGINE) image inspect $(IMAGE) >/dev/null 2>&1 || $(MAKE) image

test: prepare ## cargo fmt --check, clippy -D warnings and cargo test, in the container
	$(CONTAINER) $(IMAGE) bash -c 'cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace'

lint: prepare ## cargo fmt --check and clippy -D warnings
	$(CONTAINER) $(IMAGE) bash -c 'cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings'

fmt: prepare ## cargo fmt --all
	$(CONTAINER) $(IMAGE) cargo fmt --all

build: prepare ## Release build of browser-app (binary in the cache: target/release)
	$(CONTAINER) $(IMAGE) cargo build --release -p browser-app

shell: prepare ## Interactive shell in the container
	$(CONTAINER) $(IMAGE) bash

run: prepare ## Start browser-app on the host's X11 display (Wayland: XWayland)
	@[ -n "$(DISPLAY)" ] || { echo "DISPLAY is not set: run this from a graphical session" >&2; exit 1; }
	$(CONTAINER) --ipc=host -e DISPLAY="$(DISPLAY)" -v /tmp/.X11-unix:/tmp/.X11-unix:ro \
		$(if $(wildcard $(XAUTH)),-v "$(XAUTH)":/tmp/host-xauth:ro) \
		$(IMAGE) bash -c '$(RUN_SCRIPT)'

smoke: prepare ## Headless start under Xvfb, screenshot to .playwright-cli/docker-smoke.png
	$(CONTAINER) $(IMAGE) bash -c '$(SMOKE_SCRIPT)'

clean: ## Remove the cache directory (CACHE)
	rm -rf "$(CACHE)"
