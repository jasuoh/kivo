# Size, memory and startup

The browser must stay lightweight (#66). This page lists the budgets, how to check them and the
numbers they come from.

## Budgets

All numbers are for the package as shipped, with the five filter lists of `data/README.md`
(decision [0003](decisions/0003-ship-filter-lists.md)).

| What | Budget | Measured (2026-12-23, c000000, with lists) | Checked by |
|---|---|---|---|
| Package, unpacked | 360 MB | 352 MB | CI job `package` (`scripts/package.sh`), with the sample list |
| Package, compressed (`tar.xz`) | 120 MB | 113 MB | CI job `package`, with the sample list |
| Memory, 1 tab, idle (PSS sum) | 500 MB | 484–496 MB | `scripts/measure.py`, by hand |
| Memory, 20 tabs, idle (PSS sum) | 900 MB | 889–900 MB | `scripts/measure.py`, by hand |
| Start to first painted page, warm (`shield.dat` cached) | 1 s | 0.65–0.88 s | `scripts/measure.py`, by hand |
| Start to first painted page, cold (fresh profile, lists compiled) | 1 s | 0.84–1.21 s | `scripts/measure.py`, by hand |

The cold start is the very first start of a profile only; every later start is warm. It
often misses the 1 s budget; the budget is not raised. The start rows are for 1 tab; with 20 tabs a
warm start took 0.66–0.96 s and a cold one 0.99–1.11 s. Memory with 20 tabs reaches its budget, so
there is no room left.

On 2026-12-18, on another machine (Xeon 2.1 GHz), an earlier build gave 470–480 MB (1 tab) and
874–884 MB (20 tabs), 0.40–0.47 s warm and 0.48–0.58 s cold with outliers of 1.12–1.25 s. No build
was measured on both machines, so the difference in start times has no known cause. The package
of that day without lists: 454–455 MB (1 tab) and 851–856 MB (20 tabs) idle, so the compiled lists
cost about 15–30 MB PSS; without lists it was 342 MB / 111 MB.

Memory and startup run under Xvfb with local pages only and are not checked in CI yet. Tabs hidden
for longer than `SUVO_DISCARD_AFTER_SECS` (default 600 s) are discarded (#88): their renderer process exits until the tab is shown again (see
"Discarded tabs" below).

## The package

`scripts/package.sh` turns a release build into `target/package/suvo/` and
`target/package/suvo-linux-x86_64.tar.xz`, and fails when either is over its budget
(`MAX_UNPACKED_MB`, `MAX_COMPRESSED_MB`) or when it finds no filter lists:

```bash
export CEF_PATH=$HOME/.cache/cef
python3 scripts/fetch_filters.py   # once: the lists, into $DATA_DIR/filters
cargo build --release -p suvo
scripts/package.sh
```

The filter lists come from `FILTERS_DIR` (default `$DATA_DIR/filters`, else `data/raw/filters`);
the script itself downloads nothing. It takes their file times as the day they were fetched, so
copy them with `cp -p` only. They go to `suvo/filters/` with the GPLv3 text
(`COPYING`) and a `CREDITS` file naming each list's source, licence and dates (fetched, upstream,
and the modification of the uBlock Origin lists), and a `DATE` file with the day they were
downloaded. A list without a credits entry in the script
fails the package. The app uses only one directory (`app/src/filters.rs`): the user's updated lists
in the profile's `updated-filters/`, unless `suvo/filters/` has a later `DATE`, then
`suvo/filters/`; a package ignores `$DATA_DIR/filters` and the profile's `filters/`. The lists add
6.4 MB unpacked and 1.6 MB compressed. They are updated only when the user asks (#82), never
in the background.

The package is not an installer. Its `chrome-sandbox` is not setuid, so where unprivileged user
namespaces are blocked (Ubuntu 24.04, AppArmor) the user sets it up once: [`install.md`](install.md).
It also carries that guide, our licence and `THIRD_PARTY_LICENSES.txt`, the licences of the Rust
crates in the binary (`scripts/crate_licenses.py`, 0.9 MB unpacked). Only en-US ships, so `navigator.language` and
`Accept-Language` are en-US for everyone, which also gives sites less to fingerprint.

CI never calls external services, so the CI job `package` packages the committed sample list
(`FILTERS_DIR=data/sample/filters`, 1 KB): it checks the copy and credits step, and its sizes
(343 MB / 111 MB, whole MB) are about 6 MB unpacked and 2 MB compressed below a real package. Keep that
headroom in mind when the CI numbers approach the budget.

What makes it small:

- `libcef.so` stripped: the CEF build ships it with debug symbols, 1.4 GB; stripped 272 MB.
- Only the locales the UI ships (`IDEA.md`: English), `LOCALES=en-US`: 0.6 MB instead of 51 MB.
- Only what CEF loads at runtime; its headers, CMake files and wrapper sources stay out.
  `CREDITS.html` (Chromium's third-party licenses) stays in.
- Our binary from the release profile in `Cargo.toml` (LTO, one codegen unit, stripped): 24 MB.

What is left, unpacked: `libcef.so` 272 MB, `resources.pak` 26 MB, our binary 24 MB,
`icudtl.dat` 11 MB, filter lists 6 MB, `CREDITS.html` 5 MB, everything else 6 MB. Chromium itself is about 90 % of
the package; the only way to go much smaller is a smaller engine build.

## Memory and startup

```bash
xvfb-run -a -s "-screen 0 1280x800x24 -noreset" \
  python3 scripts/measure.py target/package/suvo/suvo -- --no-sandbox
```

(`--no-sandbox` only when running as root in a container. Without `-noreset` Xvfb resets when the
last window closes, and the next start can fail with "Missing X server or $DISPLAY".) The script drops `DATA_DIR`, so the
browser uses only the lists next to the binary, and its table says whether lists were loaded
("none (blocks nothing)" means the numbers are not for the shipped browser). For 1 and 20 tabs
it starts the browser twice: cold, with a fresh profile that first compiles the lists into
`shield.dat`, and warm, with a fresh profile that only gets that `shield.dat`. Each start opens
local pages, each tab its own site on `127.0.0.N`, shows every tab once
(tabs from the command line load only when shown), lets it idle for 10 s and sums memory over all
browser processes. PSS splits shared pages between processes and is the number to compare; RSS
counts them once per process (1 tab: about 1 GB, 20 tabs: about 3.3 GB). First paint is the time
until the page's colour shows on the X screen. Needs Pillow >= 12.1 and `xdotool`.

### Discarded tabs

`--discard-after N` adds a third, warm start per tab count with the discard threshold at N
seconds and reads the memory once every hidden tab is discarded. Run on 2026-12-18 before the
lists shipped (#87): release build, no filter lists, a Xeon 2.1 GHz with 4 cores, three
runs; "loaded" and "discarded" come from the same runs:

| Tabs | Hidden tabs | Processes | PSS sum |
|---|---|---|---|
| 1 | loaded | 9 | 486–488 MB |
| 1 | discarded after 5 s | 9 | 486 MB |
| 20 | loaded | 28 | 883–885 MB |
| 20 | discarded after 5 s | 8 | 617–628 MB |

With 20 tabs, discarding the 19 hidden ones ends their renderer processes and saves about
260 MB PSS (30 %); what is left is the browser, GPU and utility processes and the one visible
tab. These runs were on a busier machine than the budget rows of that day (first paint 0.45–1.23 s).

The budget table: Linux x86_64, 4 cores (Xeon 2.8 GHz), 16 GB, Xvfb (software rendering), three
runs. With 20 tabs there are 27 processes: one renderer per site plus browser,
GPU, zygotes and utilities.
