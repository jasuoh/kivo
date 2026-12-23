#!/usr/bin/env bash
# First build gate for H.264 and AAC (decision 0012, #131): builds the CEF revision we ship with codec
# support and with FFmpeg as a separate libffmpeg.so, then checks real decoding with each library.
#
# Usage, on Ubuntu 22.04 or 24.04 x86_64 (WSL 2 works), as a normal user:
#   spikes/cef-codecs/build.sh fetch   # sources and system packages (asks for sudo at the end)
#   spikes/cef-codecs/build.sh build   # hours
#   spikes/cef-codecs/build.sh test    # a minute; needs ffmpeg and xvfb (fetch installs them)
# WORK_DIR (default ~/kivo-cef) holds everything: a new or empty folder, no spaces in its path.
# Every step can be repeated.
# The result is for local tests only. Do not publish it: no codec licence covers it.
set -euo pipefail

# The build behind the `cef` crate version in app/Cargo.toml: 158.0.7+g8900448.
cef_branch=8127
cef_commit=8900448

here=$(cd "$(dirname "$0")" && pwd)
work=${WORK_DIR:-$HOME/kivo-cef}
src=$work/chromium/src
release=$src/out/Release_GN_x64
free=$src/out/ffmpeg_free
result=$work/result
fetched=$work/fetched-$cef_commit
ours=$work/created-by-kivo-build

# HEVC is off: codec support would switch it on, and its patents are licensed separately.
# Test settings: no PGO, ThinLTO or symbols, to save hours and memory. A release build needs them back.
export GN_DEFINES="is_official_build=true use_sysroot=true symbol_level=0 is_cfi=false \
use_thin_lto=false chrome_pgo_phase=0 \
proprietary_codecs=true ffmpeg_branding=Chrome is_component_ffmpeg=true \
enable_hevc_parser_and_hw_decoder=false"
export GN_OUT_CONFIGS=Release_GN_x64

fail() {
  echo "error: $*" >&2
  exit 1
}

automate() {
  python3 "$work/automate-git.py" --download-dir="$work" --depot-tools-dir="$work/depot_tools" \
    --branch="$cef_branch" --checkout="$cef_commit" --no-chromium-history --x64-build \
    --no-debug-build "$@"
}

fetch() {
  [ "$(id -u)" != 0 ] || fail "run as a normal user, not as root"
  case $work in *[[:space:]]*) fail "WORK_DIR must not contain spaces: $work" ;; esac
  local ram_gb disk_gb
  ram_gb=$(awk '/^MemTotal/ {print int($2 / 1000 / 1000)}' /proc/meminfo)
  [ "$ram_gb" -ge 16 ] || fail "$ram_gb GB RAM, CEF asks for at least 16 (WSL: raise memory in .wslconfig)"
  # Only a folder this script started is ever cleaned up, never one with someone's own files.
  if [ ! -f "$ours" ]; then
    mkdir -p "$work"
    [ -z "$(ls -A "$work")" ] || fail "$work has other files in it: set WORK_DIR to a new folder"
    touch "$ours"
  fi
  # Without history automate-git.py takes any existing checkout as complete, even one that broke off
  # half way, so an unfinished one is downloaded again.
  [ -f "$fetched" ] || rm -rf "$work/chromium"
  disk_gb=$(df --output=avail -BG "$work" | tail -1 | tr -dc 0-9)
  # Only until the checkout is complete, which itself uses most of that space.
  [ -f "$fetched" ] || [ "$disk_gb" -ge 200 ] || fail "$disk_gb GB free in $work, CEF asks for 200"

  curl -fsSL -o "$work/automate-git.py" \
    "https://raw.githubusercontent.com/chromiumembedded/cef/$cef_commit/tools/automate/automate-git.py"
  if [ ! -f "$fetched" ]; then
    automate --no-build --no-distrib
    touch "$fetched"
  fi

  # GN only warns about an unknown argument, so a renamed one would show up after hours.
  grep -q is_component_ffmpeg "$src/third_party/ffmpeg/ffmpeg_options.gni" ||
    fail "this Chromium has no is_component_ffmpeg argument"

  sudo "$src/build/install-build-deps.sh" --no-prompt
  sudo apt-get install -y ffmpeg xvfb
}

build() {
  [ -f "$fetched" ] || fail "no complete sources in $work: run '$0 fetch' first"
  automate --no-update --force-build --build-target=cefsimple \
    --client-distrib-only --no-distrib-archive --distrib-subdir=kivo_codecs
  [ -f "$release/libffmpeg.so" ] || fail "FFmpeg was linked into libcef.so, not built as libffmpeg.so"

  # The library a release would ship: same FFmpeg, without the patented decoders.
  export PATH="$work/depot_tools:$PATH" DEPOT_TOOLS_UPDATE=0
  mkdir -p "$free"
  sed -e 's/^proprietary_codecs *=.*/proprietary_codecs=false/' \
    -e 's/^ffmpeg_branding *=.*/ffmpeg_branding="Chromium"/' "$release/args.gn" >"$free/args.gn"
  (cd "$src" && gn gen out/ffmpeg_free && autoninja -C out/ffmpeg_free third_party/ffmpeg)

  rm -rf "$result"
  mkdir -p "$result/with-codecs" "$result/without-codecs"
  cp -R "$src/cef/binary_distrib/kivo_codecs_client/Release" "$result/app"
  cp "$release/libffmpeg.so" "$result/with-codecs/"
  cp "$free/libffmpeg.so" "$result/without-codecs/"
  echo "built: $result"
}

# FFmpeg functions libcef.so needs that the library does not export. Any hit: it cannot be swapped in.
missing_symbols() {
  comm -23 \
    <(nm -D --undefined-only "$1/libcef.so" | awk '{print $NF}' | sed 's/@.*//' | grep -E '^(av|sws|swr)' | sort -u) \
    <(nm -D --defined-only "$2" | awk '{print $NF}' | sed 's/@.*//' | sort -u)
}

# Prints the page's result line for one browser directory.
decode() {
  local profile log
  profile=$(mktemp -d)
  log=$profile/log
  # No sandbox: a test of our own local page. Stops at the result line instead of the time limit.
  (cd "$1" && timeout 40 xvfb-run -a ./cefsimple --no-sandbox --disable-gpu \
    --enable-logging=stderr --user-data-dir="$profile" --url="file://$2") >"$log" 2>&1 &
  local pid=$!
  while kill -0 "$pid" 2>/dev/null && ! grep -q 'CODECS [a-z]' "$log"; do sleep 0.5; done
  pkill -TERM -f -- "--user-data-dir=$profile" || true
  wait "$pid" || true
  grep -oE -m1 'CODECS [a-zA-Z0-9=_/ -]+' "$log" || {
    tail -5 "$log" >&2
    rm -rf "$profile"
    fail "no result from cefsimple in $1"
  }
  rm -rf "$profile"
}

# Writes the test page with its clips inlined, so nothing is fetched.
make_page() {
  local dir=$1 video=(-f lavfi -i testsrc=size=320x240:rate=25:duration=1 -pix_fmt yuv420p)
  local audio=(-f lavfi -i sine=frequency=440:duration=1)
  ffmpeg -v error -y "${video[@]}" -c:v libx264 -movflags +faststart "$dir/h264.mp4"
  ffmpeg -v error -y "${video[@]}" -c:v libvpx-vp9 "$dir/vp9.webm"
  ffmpeg -v error -y "${audio[@]}" -c:a aac "$dir/aac.m4a"
  ffmpeg -v error -y "${audio[@]}" -c:a libopus "$dir/opus.webm"
  {
    echo "<script>const clips = {"
    for clip in h264.mp4 vp9.webm aac.m4a opus.webm; do
      echo "'${clip%.*}': '$(base64 -w0 "$dir/$clip")',"
    done
    echo "};</script>"
    cat "$here/test.html"
  } >"$dir/page.html"
}

run_test() {
  # An argument tests any other CEF directory with a cefsimple in it, such as the official client build.
  local dir missing library line
  dir=$(mktemp -d)
  # shellcheck disable=SC2064 # expand now: dir is local
  trap "rm -rf '$dir'" EXIT
  make_page "$dir"
  if [ $# -gt 0 ]; then
    decode "$1" "$dir/page.html"
    return
  fi
  [ -d "$result/app" ] || fail "no build in $result: run '$0 build' first"
  for library in without-codecs with-codecs; do
    missing=$(missing_symbols "$result/app" "$result/$library/libffmpeg.so")
    [ -z "$missing" ] || fail "$library/libffmpeg.so lacks: $missing"
    cp "$result/$library/libffmpeg.so" "$result/app/"
    line=$(decode "$result/app" "$dir/page.html")
    echo "$library: $line"
  done
}

case ${1:-} in
fetch) fetch ;;
build) build ;;
test) run_test "${@:2}" ;;
*) fail "usage: $0 fetch|build|test" ;;
esac
