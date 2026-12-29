# Data

Raw downloads live in `$DATA_DIR` (default `data/raw/`, git-ignored) and are written only by the
fetch scripts. Tests read only the small samples in `data/sample/`. See
[`docs/workflow.md`](../docs/workflow.md#data).

## Filter lists (`crates/shield`)

Fetch: `python3 scripts/fetch_filters.py` (skips existing files; `--force` downloads again).
Writes to `$DATA_DIR/filters/`. uBlock Origin's lists use `!#include`; the script replaces each
include with the included file from the same directory. `!#if` blocks stay and are evaluated by
`crates/shield` (only `env_chromium` is true).

| File | Source URL | License | Attribution | Fetched | Size |
|---|---|---|---|---|---|
| `easylist.txt` | <https://raw.githubusercontent.com/easylist/easylist/gh-pages/easylist.txt> | GPLv3 or CC BY-SA 3.0, dual ([licence](https://easylist.to/pages/licence.html)) | The EasyList authors, <https://easylist.to/> | 2026-12-14 (version 202612141850) | 2.1 MB |
| `easyprivacy.txt` | <https://raw.githubusercontent.com/easylist/easylist/gh-pages/easyprivacy.txt> | GPLv3 or CC BY-SA 3.0, dual ([licence](https://easylist.to/pages/licence.html)) | The EasyList authors, <https://easylist.to/> | 2026-12-14 (version 202612141850) | 1.5 MB |
| `ubo-filters.txt` | <https://raw.githubusercontent.com/uBlockOrigin/uAssets/master/filters/filters.txt> (+ its `!#include` files) | GPLv3 ([LICENSE](https://github.com/uBlockOrigin/uAssets/blob/master/LICENSE)) | uBlock Origin / uAssets contributors, <https://github.com/uBlockOrigin/uAssets> | 2026-12-14 | 2.5 MB |
| `ubo-privacy.txt` | <https://raw.githubusercontent.com/uBlockOrigin/uAssets/master/filters/privacy.txt> (+ its `!#include` files) | GPLv3 ([LICENSE](https://github.com/uBlockOrigin/uAssets/blob/master/LICENSE)) | uBlock Origin / uAssets contributors, <https://github.com/uBlockOrigin/uAssets> | 2026-12-14 | 0.2 MB |
| `ubo-badware.txt` | <https://raw.githubusercontent.com/uBlockOrigin/uAssets/master/filters/badware.txt> | GPLv3 ([LICENSE](https://github.com/uBlockOrigin/uAssets/blob/master/LICENSE)) | uBlock Origin / uAssets contributors, <https://github.com/uBlockOrigin/uAssets> | 2026-12-14 | 0.3 MB |

Notes:

- EasyList and EasyPrivacy are fetched from the EasyList project's own GitHub Pages branch:
  the same files `easylist.to` serves, which is not reachable from our sandbox network.
- The lists are data loaded at runtime and are never committed. No uBlock Origin source code is
  used; `crates/shield` builds on Brave's `adblock` crate (MPL-2.0).
- The release package ships them (decision [0003](../docs/decisions/0003-ship-filter-lists.md)):
  `scripts/package.sh` copies them to `suvo/filters/` with the GPLv3 text
  (`data/licenses/GPL-3.0.txt`, the FSF text) and a `CREDITS` file. EasyList and EasyPrivacy are
  shipped under their GPLv3 option. A new list needs a credits line in `scripts/package.sh`, or
  packaging fails.
- "Update filter lists" in the browser downloads the same lists into the profile
  (`app/src/filter_update.rs`, #82), with the same licence text and credits. Its sources must match
  `scripts/fetch_filters.py`; a test compares them.
- Release builds are the one place CI downloads: `.github/workflows/release.yml` runs
  `scripts/release.sh`, and with it `scripts/fetch_filters.py`, on a pushed tag, so a release ships fresh lists.
  Pull requests that change the release build try it the same way. Tests and all other checks never
  download; they use `data/sample/filters`.

### Sample

`data/sample/import/` (40 KB) holds small Chromium and Firefox profiles for the import tests (#101).
`scripts/make_import_samples.py` writes them: all people and sites are fictional, no real profile was
used.

`data/sample/filters/sample.txt` (1 KB) is written by this project for the tests, in EasyList
syntax. It contains no rules copied from the lists above, so it carries no third-party license.
All hostnames in it are fictional.
