# Size, memory and startup

The browser must stay lightweight (#66). This page lists the budgets, how to check them and the
numbers they come from.

## Budgets

| What | Budget | Measured (2026-12-17) | Checked by |
|---|---|---|---|
| Package, unpacked | 360 MB | 342 MB | CI job `package` (`scripts/package.sh`) |
| Package, compressed (`tar.xz`) | 120 MB | 111 MB | CI job `package` |
| Memory, 1 tab, idle (PSS sum) | 500 MB | 422–457 MB | `scripts/measure.py`, by hand |
| Memory, 20 tabs, idle (PSS sum) | 900 MB | 820–852 MB | `scripts/measure.py`, by hand |
| Memory, 20 tabs, hidden tabs discarded (PSS sum) | — | 617–628 MB (2026-12-18) | `scripts/measure.py --discard-after 5`, by hand |
| Start to first painted page | 1 s | 0.40–0.47 s | `scripts/measure.py`, by hand |

Memory and startup run under Xvfb with local pages only and are not checked in CI yet. The memory
budgets hold today's numbers. Tabs hidden for longer than `BROWSER_DISCARD_AFTER_SECS` (default
600 s) are discarded (#88): their renderer process exits until the tab is shown again.

## The package

`scripts/package.sh` turns a release build into `target/package/browser/` and
`target/package/browser-linux-x86_64.tar.xz`, and fails when either is over its budget
(`MAX_UNPACKED_MB`, `MAX_COMPRESSED_MB`):

```bash
export CEF_PATH=$HOME/.cache/cef
cargo build --release -p browser-app
scripts/package.sh
```

What makes it small:

- `libcef.so` stripped: the CEF build ships it with debug symbols, 1.4 GB; stripped 272 MB.
- Only the locales the UI ships (`IDEA.md`: English), `LOCALES=en-US`: 0.6 MB instead of 51 MB.
- Only what CEF loads at runtime; its headers, CMake files and wrapper sources stay out.
  `CREDITS.html` (Chromium's third-party licenses) stays in.
- Our binary from the release profile in `Cargo.toml` (LTO, one codegen unit, stripped): 24 MB.

What is left, unpacked: `libcef.so` 272 MB, `resources.pak` 26 MB, our binary 24 MB,
`icudtl.dat` 11 MB, `CREDITS.html` 5 MB, everything else 6 MB. Chromium itself is about 90 % of
the package; the only way to go much smaller is a smaller engine build.

## Memory and startup

```bash
xvfb-run -a -s "-screen 0 1280x800x24" \
  python3 scripts/measure.py target/package/browser/browser-app -- --no-sandbox
```

(`--no-sandbox` only when running as root in a container.) For 1 and 20 tabs it starts the browser
with a fresh profile and local pages, each tab its own site on `127.0.0.N`, shows every tab once
(tabs from the command line load only when shown), lets it idle for 10 s and sums memory over all
browser processes. PSS splits shared pages between processes and is the number to compare; RSS
counts them once per process (1 tab: about 1 GB, 20 tabs: about 3.3 GB). First paint is the time
until the page's colour shows on the X screen. Needs Pillow and `xdotool`.

`--discard-after N` measures every tab count a second time with the discard threshold at N
seconds and waits until every hidden tab is discarded. Run on 2026-12-18 (release build, no
filter lists in the profile, the same kind of machine as below, three runs):

| Tabs | Hidden tabs | Processes | PSS sum |
|---|---|---|---|
| 1 | loaded | 9 | 486–488 MB |
| 1 | discarded after 5 s | 9 | 486 MB |
| 20 | loaded | 28 | 883–885 MB |
| 20 | discarded after 5 s | 8 | 617–628 MB |

With 20 tabs, discarding the 19 hidden ones ends their renderer processes and saves about
260 MB PSS (30 %); what is left is the browser, GPU and utility processes and the one visible
tab. First paint was 0.45–1.23 s in these runs: the machine was busier than on 2026-12-17.

Numbers above: Linux x86_64, 4 cores (Xeon 2.1 GHz), 16 GB, Xvfb (software rendering), warm
disk cache, three runs. With 20 tabs there are 28 processes: one renderer per site plus browser,
GPU, zygotes and utilities.
