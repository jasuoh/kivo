#!/usr/bin/env bash
# Throwaway spike driver (issue #19, decision 0004): serves testpage/ on 127.0.0.1:$PORT, runs
# the `single` webview example with an unpacked extension on an existing Xvfb display, prints the
# page titles (the probe extension and the test page report their findings there) and saves a
# screenshot. Never use a real profile: the profile lives in a fresh temporary directory.
# Build first: cargo build -p browser-webview --example single
# React page: react/build.sh builds testpage/react-app.js and React DevTools; then pass page
# react.html and the extension directory build.sh prints.
# Usage: DISPLAY=:19 PORT=3019 [NO_SANDBOX=1] run.sh <unpacked-extension-dir> [page] [seconds]
set -eu
ext=$(cd "$1" && pwd); page=${2:-index.html}; secs=${3:-15}; port=${PORT:-3019}
root=$(cd "$(dirname "$0")/../.." && pwd)
bin="$root/target/debug/examples/single"
[ -x "$bin" ] || { echo "missing $bin: cargo build -p browser-webview --example single" >&2; exit 1; }
command -v import > /dev/null || { echo "missing import (ImageMagick)" >&2; exit 1; }
[ -n "${DISPLAY:-}" ] || { echo "set DISPLAY to an Xvfb display" >&2; exit 1; }
out=$(mktemp -d)
http=; pid=
cleanup() {
  set +e
  if [ -n "$pid" ]; then kill "$pid" 2> /dev/null; sleep 3; kill -9 "$pid" 2> /dev/null; fi
  if [ -n "$http" ]; then kill "$http" 2> /dev/null; fi
  return 0
}
trap cleanup EXIT
python3 -I -m http.server "$port" --bind 127.0.0.1 --directory "$root/spikes/extensions/testpage" \
  > "$out/http.log" 2>&1 &
http=$!
sleep 1
XDG_DATA_HOME="$out/data" "$bin" "http://127.0.0.1:$port/$page" \
  --load-extension="$ext" ${NO_SANDBOX:+--no-sandbox} > "$out/browser.log" 2>&1 &
pid=$!
sleep "$secs"
import -window root "$out/screen.png"
grep 'event: TitleChanged' "$out/browser.log" | tail -3 || true
echo "log, screenshot and profile: $out"
