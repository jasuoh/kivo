# Dev container (no root needed)

Build, test and run the browser on a shared Linux machine (for example a school workstation)
without root and without installing anything on the host. The `Makefile` wraps a dev image
(`Dockerfile`) with the pinned Rust toolchain, the CEF build tools and runtime libraries, and
Xvfb for headless runs.

## Requirements

- `make`
- One container engine, any of:
  - Docker, rootless or rootful through the `docker` group;
  - Podman, rootless.
- An x86-64 machine: the image installs the x86-64 build of rustup (its sha256 is pinned in the
  `Dockerfile`).
- About 6 GB of free disk for the cache (CEF, cargo registry, target dir) plus about 2 GB for the image.

`ENGINE` defaults to `docker` if it is installed, else `podman`; set `ENGINE=podman` to choose.

## First run

```bash
make            # list the targets
make image      # build the dev image (a few minutes; other targets build it when missing)
make test       # cargo fmt --check, clippy -D warnings, cargo test
make smoke      # headless start under Xvfb, screenshot in .playwright-cli/docker-smoke.png
make run        # the browser window on your desktop
```

The first `make test` downloads CEF (about 340 MB, 1 GB unpacked) into the cache; later runs reuse
it. Other targets: `make lint`, `make fmt`, `make build` (release build of `browser-app`),
`make shell` (a shell in the container) and `make clean` (delete the cache, see below).
Pass arguments to the browser with `ARGS`, e.g. `make run ARGS=https://example.org`.

## The cache and small home quotas

Everything big lives in `BROWSER_CACHE` (default `~/.cache/browser-dev`), bind-mounted into the container:
`cargo/` (cargo home), `cef/` (`CEF_PATH`), `target/` (separate from a host `target/`) and
`home/` (`HOME` in the container, holds the browser profile; `make smoke` uses its own
`smoke-home/`). The image itself contains only the toolchain and system packages. Its tag is a hash
of `Dockerfile` and `rust-toolchain.toml`, so a toolchain bump builds a new image on the next
`make` run; remove old ones with `docker image prune` (or `podman image prune`).

### 42 machines: `make <target>-42`

At 42 the home directory has a small quota and `/goinfre/$USER` is the big local disk. Keep the
checkout in your home directory and add `-42` to any container target:

```bash
make run-42      # also: make test-42, make smoke-42, make build-42, make shell-42, make clean-42
```

The `-42` targets run the plain target with `BROWSER_CACHE=/goinfre/$USER/browser-dev`, so cargo,
CEF, the target dir and the browser profile all land in goinfre. With rootless Podman the image
storage goes there too (`podman --root /goinfre/$USER/containers`, with its own `--runroot` in
`$XDG_RUNTIME_DIR/browser-dev-containers`, else `/tmp/podman-run-$(id -u)/browser-dev-containers`;
the `-42` targets create it with mode 700 and refuse it if it or its parent is a symlink, not yours or
writable by others). With
`--root` Podman ignores the `storage-opt` settings in `storage.conf`; on an old setup that needs
`mount_program = fuse-overlayfs` it may fall back to the slow `vfs` driver. `make clean-42` keeps that
image storage; free it with `podman --root /goinfre/$USER/containers image prune -a` (a plain `rm -rf`
fails, the files belong to subordinate UIDs). Docker keeps images in its own
storage: rootful Docker in `/var/lib/docker` (not your quota), rootless Docker in
`~/.local/share/docker`; move that with `data-root` in `~/.config/docker/daemon.json` if your quota
is too small for the image (about 2 GB). goinfre can be wiped between sessions; then the next run
downloads CEF and builds again. On a machine without `/goinfre` the `-42` targets stop with a
message; use the plain targets. `GOINFRE=/other/disk/$USER` points them elsewhere (an absolute path without spaces).

### Other machines

If your home directory has a small quota, put the cache on a bigger disk and pass it every time
(`BROWSER_CACHE` must be an absolute path: with a relative one the engine would create a named
volume instead of mounting the directory, so `make` refuses it):

```bash
make test BROWSER_CACHE=/goinfre/$USER/browser
```

or export it once per shell: `export BROWSER_CACHE=/goinfre/$USER/browser`. Docker and Podman keep
images in their own storage; for rootless Podman that is `~/.local/share/containers`, which you can
move with `graphroot` in `~/.config/containers/storage.conf`.

`make clean` deletes only what the Makefile created in `BROWSER_CACHE` (`home/`, `smoke-home/`,
`cargo/`, `cef/`, `target/`) and the marker file `.browser-dev-cache`, then the directory itself if it
is empty. Without the marker it refuses, and the Makefile writes the marker only into a new or
empty directory (a non-empty or unreadable one without it is refused), so a mistyped `BROWSER_CACHE`
cannot delete other files. CI checks these rules with `ENGINE=true`, which needs no image:
`make prepare ENGINE=true BROWSER_CACHE=/tmp/x` and `make clean ENGINE=true BROWSER_CACHE=/tmp/x`.

## Who owns the files

Files the container writes into the checkout and the cache belong to you on the host:

| Engine | How |
|---|---|
| Rootless Docker | container root is mapped to your user |
| Rootful Docker (`docker` group) | the container runs as `--user $(id -u):$(id -g)` |
| Rootless Podman | `--userns=keep-id` |

The Makefile detects which one you have (`make` prints it). To force a mapping, set
`USER_FLAGS`, e.g. `make test USER_FLAGS='--user 1000:1000'`.

## `make run` on X11 and Wayland

`make run` mounts `/tmp/.X11-unix` and your Xauthority file (`$XAUTHORITY`, else `~/.Xauthority`)
into the container, passes `DISPLAY` and shares the host IPC namespace so Chromium can use shared
memory with the X server. Run one `make run` per cache at a time: all containers use the hostname
`browser-dev`, so Chromium cannot detect a second instance on the same profile (the fixed hostname is
what lets it clear a stale lock after a killed run). On a Wayland desktop the window opens through XWayland, which GNOME and
KDE start on their own.

The browser runs with `--no-sandbox`: Chromium's sandbox needs user namespaces or a setuid helper,
which an unprivileged container does not get. It also shares the host IPC namespace (`--ipc=host`)
and mounts your checkout read-write, so a compromised renderer could reach both. Use the container
for development only and do not browse untrusted sites with `make run`.

## Troubleshooting

| Symptom | Fix |
|---|---|
| `permission denied while trying to connect to the Docker daemon socket` | you are not in the `docker` group: ask an admin, or use rootless Podman (`ENGINE=podman`) |
| `make run`: `Authorization required` or `cannot open display` | check `echo $DISPLAY $XAUTHORITY` in the same shell; on Wayland check that XWayland runs (`ls /tmp/.X11-unix`) |
| `No space left on device` | move the cache (`BROWSER_CACHE=...`), run `make clean`, prune old images (`docker image prune`) |
| Files in the checkout owned by another user | an engine was not detected correctly: set `USER_FLAGS` (see above) and report it |
| Behind a proxy | pass it through, e.g. `BUILD_FLAGS='--build-arg HTTPS_PROXY=...'` and `RUN_FLAGS='-e HTTPS_PROXY=...'` |
