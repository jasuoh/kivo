#!/usr/bin/env bash
# Release package for Linux x86_64 (#66): the release binary plus only the CEF runtime files it
# loads, with `libcef.so` stripped and only the locales the UI ships (IDEA.md: English), plus the
# shield's filter lists with their licence and credits (docs/decisions/0003-ship-filter-lists.md),
# the install guide (docs/install.md) and the licences.
# Fails when the package is larger than the budget (docs/size.md) or no filter lists are found.
#
# Usage: scripts/package.sh [release-dir] [out-dir]
#   release-dir  `target/release` after `cargo build --release -p suvo`
#                (default: $CARGO_TARGET_DIR/release, else target/release of this repository)
#   out-dir      where `suvo/` and `suvo-linux-x86_64.tar.xz` go
#                (default: $CARGO_TARGET_DIR/package, else target/package of this repository)
# Budgets in MB (MiB), overridable: MAX_UNPACKED_MB, MAX_COMPRESSED_MB. Locales: LOCALES.
# Filter lists: every *.txt in FILTERS_DIR (default: $DATA_DIR/filters, else data/raw/filters,
# written by scripts/fetch_filters.py). Their file times are taken as the day they were fetched
# (CREDITS and DATE): copy them with `cp -p` only. This script downloads nothing.
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)

release=${1:-${CARGO_TARGET_DIR:-$root/target}/release}
out=${2:-${CARGO_TARGET_DIR:-$root/target}/package}
locales=${LOCALES:-en-US}
filters=${FILTERS_DIR:-${DATA_DIR:-$root/data/raw}/filters}
max_unpacked_mb=${MAX_UNPACKED_MB:-360}
max_compressed_mb=${MAX_COMPRESSED_MB:-120}

pkg="$out/suvo"
archive="$out/suvo-linux-x86_64.tar.xz"

[ -x "$release/suvo" ] || {
  echo "no $release/suvo: run cargo build --release -p suvo first" >&2
  exit 1
}

shopt -s nullglob
lists=("$filters"/*.txt)
shopt -u nullglob
[ ${#lists[@]} -gt 0 ] || {
  echo "no filter lists (*.txt) in $filters: run scripts/fetch_filters.py or set FILTERS_DIR" >&2
  exit 1
}

rm -rf "$pkg" "$archive"
mkdir -p "$pkg/locales"

# The shield's lists, next to the binary: used until the user updates the lists, and again when a
# newer package has later ones (app/src/filters.rs, #82). Only *.txt there is loaded, so the
# licence, credits and date must not end in .txt. Sources: data/README.md.
mkdir -p "$pkg/filters"
cp "$root/data/licenses/GPL-3.0.txt" "$pkg/filters/COPYING"
easylist="The EasyList authors, https://easylist.to/ - GPLv3 (GPLv3 option of the GPLv3 / CC BY-SA 3.0 dual licence, https://easylist.to/pages/licence.html); from https://github.com/easylist/easylist"
ubo="uBlock Origin / uAssets contributors, https://github.com/uBlockOrigin/uAssets - GPLv3"
{
  echo "Filter lists in this directory, fetched by scripts/fetch_filters.py. The uBlock Origin lists"
  echo "are modified: their !#include lines are replaced by the included files (GPLv3 section 5a);"
  echo "all other lists are unmodified. GPLv3 text: COPYING."
  echo
  for list in "${lists[@]}"; do
    name=$(basename "$list")
    # The download date; the upstream date too when the header has a real one.
    fetched=$(date -u -r "$list" +%F)
    upstream=$(grep -m1 '^! Last modified: .*[0-9]' "$list" | sed 's/^! Last modified: //; s/\r$//' || true)
    dates="fetched $fetched${upstream:+, upstream last modified $upstream}"
    case $name in
      easylist.txt | easyprivacy.txt) credit=$easylist ;;
      ubo-filters.txt | ubo-privacy.txt | ubo-badware.txt)
        dates="$dates, modified $fetched: !#include lines inlined"
        credit=$ubo
        ;;
      sample.txt)
        dates="test sample"
        credit="written by this project for its tests (data/sample), no third-party licence"
        ;;
      *)
        echo "no licence entry for filter list $name: add it to scripts/package.sh and data/README.md" >&2
        exit 1
        ;;
    esac
    cp "$list" "$pkg/filters/"
    echo "- $name ($dates): $credit"
  done
} >"$pkg/filters/CREDITS"
# The day the lists were downloaded (UTC, the oldest one's): what the app compares with the date of
# the user's last update. File times would not survive unpacking.
for list in "${lists[@]}"; do date -u -r "$list" +%F; done | sort | head -n 1 >"$pkg/filters/DATE"

# How to install and start it, our licence, and those of the Rust crates in the binary.
cp "$root/docs/install.md" "$pkg/README.md"
cp "$root/LICENSE" "$pkg/"
cp "$root/scripts/menu-entry.sh" "$pkg/"
cp "$root/app/suvo.svg" "$pkg/suvo.svg"
python3 "$root/scripts/crate_licenses.py" >"$pkg/THIRD_PARTY_LICENSES.txt"

# What CEF loads at runtime; the headers, CMake files and wrapper sources next to it are build
# input only. CREDITS.html carries Chromium's third-party licenses.
cp "$release/suvo" "$pkg/"
for file in libcef.so libvk_swiftshader.so libvulkan.so.1 vk_swiftshader_icd.json \
  icudtl.dat v8_context_snapshot.bin resources.pak chrome_100_percent.pak \
  chrome_200_percent.pak chrome-sandbox CREDITS.html; do
  cp "$release/$file" "$pkg/"
done
for locale in $locales; do
  cp "$release/locales/$locale.pak" "$pkg/locales/"
  # Its grammatical gender siblings (en-US_FEMININE.pak, ...), if any: a few bytes each.
  find "$release/locales" -name "${locale}_*.pak" -exec cp {} "$pkg/locales/" \;
done

# The CEF build ships libcef.so with debug symbols (about 1.4 GB of 1.7 GB).
strip --strip-unneeded "$pkg/libcef.so" "$pkg/libvk_swiftshader.so" "$pkg/libvulkan.so.1"

# Owned by root, not by the build user: unpacked with sudo, that id could be another user's, and
# the app takes no filter lists from other users (app/src/filters.rs).
tar -C "$out" --owner=0 --group=0 --numeric-owner -cf - suvo | xz -T0 -9 >"$archive"

mib() { echo $(($1 / 1024 / 1024)); }
unpacked=$(du -sb "$pkg" | cut -f1)
compressed=$(stat -c %s "$archive")
echo "package: $pkg $(mib "$unpacked") MB unpacked (budget $max_unpacked_mb MB)"
echo "archive: $archive $(mib "$compressed") MB compressed (budget $max_compressed_mb MB)"

status=0
if [ "$unpacked" -gt $((max_unpacked_mb * 1024 * 1024)) ]; then
  echo "over budget: unpacked package larger than $max_unpacked_mb MB" >&2
  status=1
fi
if [ "$compressed" -gt $((max_compressed_mb * 1024 * 1024)) ]; then
  echo "over budget: compressed archive larger than $max_compressed_mb MB" >&2
  status=1
fi
exit $status
