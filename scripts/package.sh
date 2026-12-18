#!/usr/bin/env bash
# Release package for Linux x86_64 (#66): the release binary plus only the CEF runtime files it
# loads, with `libcef.so` stripped and only the locales the UI ships (IDEA.md: English).
# Fails when the package is larger than the budget (docs/size.md).
#
# Usage: scripts/package.sh [release-dir] [out-dir]
#   release-dir  `target/release` after `cargo build --release -p browser-app`
#                (default: $CARGO_TARGET_DIR/release, else target/release)
#   out-dir      where `browser/` and `browser-linux-x86_64.tar.xz` go
#                (default: $CARGO_TARGET_DIR/package, else target/package)
# Budgets in MB (MiB), overridable: MAX_UNPACKED_MB, MAX_COMPRESSED_MB. Locales: LOCALES.
set -euo pipefail

release=${1:-${CARGO_TARGET_DIR:-target}/release}
out=${2:-${CARGO_TARGET_DIR:-target}/package}
locales=${LOCALES:-en-US}
max_unpacked_mb=${MAX_UNPACKED_MB:-360}
max_compressed_mb=${MAX_COMPRESSED_MB:-120}

pkg="$out/browser"
archive="$out/browser-linux-x86_64.tar.xz"

[ -x "$release/browser-app" ] || {
  echo "no $release/browser-app: run cargo build --release -p browser-app first" >&2
  exit 1
}

rm -rf "$pkg" "$archive"
mkdir -p "$pkg/locales"

# What CEF loads at runtime; the headers, CMake files and wrapper sources next to it are build
# input only. CREDITS.html carries Chromium's third-party licenses.
cp "$release/browser-app" "$pkg/"
for file in libcef.so libvk_swiftshader.so libvulkan.so.1 vk_swiftshader_icd.json \
  icudtl.dat v8_context_snapshot.bin resources.pak chrome_100_percent.pak \
  chrome_200_percent.pak chrome-sandbox CREDITS.html; do
  cp "$release/$file" "$pkg/"
done
for locale in $locales; do
  cp "$release/locales/$locale.pak" "$pkg/locales/"
done

# The CEF build ships libcef.so with debug symbols (about 1.4 GB of 1.7 GB).
strip --strip-unneeded "$pkg/libcef.so" "$pkg/libvk_swiftshader.so" "$pkg/libvulkan.so.1"

tar -C "$out" -cf - browser | xz -T0 -9 >"$archive"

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
