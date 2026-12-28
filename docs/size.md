# Size, memory and startup

The browser must stay lightweight (#66). This page lists the budgets, how to check them and the
numbers they come from.

## Budgets

All numbers are for the package as shipped, with the five filter lists of `data/README.md`
(decision [0003](decisions/0003-ship-filter-lists.md)).

| What | Budget | Measured (2026-12-28, with #156, with lists) | Checked by |
|---|---|---|---|
| Package, unpacked | 360 MB | 353 MB | CI job `package` (`scripts/package.sh`), with the sample list |
| Package, compressed (`tar.xz`) | 120 MB | 114 MB | CI job `package`, with the sample list |
| Memory, 1 tab, idle (PSS sum) | 500 MB | 465–478 MB | `scripts/measure.py`, by hand |
| Memory, 20 tabs, idle (PSS sum) | 900 MB | 722–739 MB | `scripts/measure.py`, by hand |
| Start to first painted page, warm (`shield.dat` cached) | 1 s | 0.36–0.43 s | `scripts/measure.py`, by hand |
| Start to first painted page, cold (fresh profile, lists compiled) | 1 s | 0.42–0.50 s | `scripts/measure.py`, by hand |

The cold start is the very first start of a profile only; every later start is warm. The start rows
are for 1 tab, with Chromium's files in the disk cache. With an emptied disk cache
(`/proc/sys/vm/drop_caches`), as after switching the computer on, both starts took 0.76–0.89 s.

These runs took the measuring functions of `scripts/measure.py` in a loop, on a virtual machine: Xeon
2.1 GHz, 4 cores, 16 GB, no graphics card. A real desktop with a graphics card has not been measured.

### What #156 changed

Before and after in turns on that machine, with the same Chromium files (medians; 10 runs each,
6 with the emptied cache, 3 with 20 tabs). "Before" is `7850492`:

| | Before | After |
|---|---|---|
| Memory, 20 tabs, cold / warm start | 884 / 876 MB | 738 / 725 MB |
| Cold start, disk cache warm / emptied | 0.54 / 0.94 s | 0.44 / 0.80 s |
| Warm start, disk cache warm / emptied | 0.39 / 0.82 s | 0.39 / 0.80 s |

- Hidden tabs free the image of their page, except the three hidden last. A page kept it three times:
  CEF's frame, GPUI's image and the texture, 3.2 MB each in a 1280x800 window. With a graphics card
  the texture may lie in its memory, which PSS does not count.
- The filter lists load while the window opens, not before. Compiling them takes about 0.18 s.

### Older figures

On 2026-12-23 `c000000` gave 484–496 MB (1 tab), 889–900 MB (20 tabs), 0.65–0.88 s warm and
0.84–1.21 s cold on another machine (Xeon 2.8 GHz); on 2026-12-18 an earlier build gave 0.40–0.47 s
and 0.48–0.58 s, with cold outliers of 1.12–1.25 s. Whether the disk cache was warm was not recorded
for either. `8adf289` and `7850492` measured in turns on one machine were nearly the same: 0.53 and 0.54 s cold, 0.36 and 0.40 s warm,
874 and 879 MB (20 tabs, cold start). So the browser probably did not cause the slower starts of
2026-12-23 (`c000000` itself was not measured again); an empty disk cache costs about as much, but that
is not proven to be the cause.

Without lists, the package of 2026-12-18 used 15–30 MB less PSS and was 342 MB / 111 MB.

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
are about 6 MB unpacked and 2 MB compressed below a real package. Keep that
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

Since #156 most hidden tabs have no image left to free: on 2026-12-28, with lists, 20 tabs used 725 MB
loaded and 526 MB discarded (one run, 27 and 8 processes).

In the runs of 2026-12-18, discarding the 19 hidden ones ended their renderer processes and saved about
260 MB PSS (30 %); what is left is the browser, GPU and utility processes and the one visible
tab. These runs were on a busier machine than the other runs of that day (first paint 0.45–1.23 s).

With 20 tabs there are 27 processes: one renderer per site plus browser,
GPU, zygotes and utilities.
