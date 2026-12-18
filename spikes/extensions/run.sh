#!/usr/bin/env bash
# Throwaway spike driver (issue #19, decision 0004): serves testpage/ on 127.0.0.1:$PORT, runs
# the `single` webview example with an unpacked extension on an existing Xvfb display, prints the
# page titles (the probe extension and the test page report their findings there) and saves a
# screenshot. Never use a real profile: the profile lives in a fresh temporary directory.
# Build first: cargo build -p browser-webview --example single
# Usage: DISPLAY=:19 PORT=3019 [NO_SANDBOX=1] run.sh <unpacked-extension-dir> [page] [seconds]
set -u
ext=$(cd "$1" && pwd); page=${2:-index.html}; secs=${3:-15}; port=${PORT:-3019}
root=$(cd "$(dirname "$0")/../.." && pwd)
out=$(mktemp -d)
python3 -I -m http.server "$port" --bind 127.0.0.1 --directory "$root/spikes/extensions/testpage" \
  > "$out/http.log" 2>&1 &
http=$!
sleep 1
XDG_DATA_HOME="$out/data" "$root/target/debug/examples/single" "http://127.0.0.1:$port/$page" \
  --load-extension="$ext" ${NO_SANDBOX:+--no-sandbox} > "$out/browser.log" 2>&1 &
pid=$!
sleep "$secs"
import -window root "$out/screen.png"
kill "$pid"; sleep 3; kill -9 "$pid" 2>/dev/null
kill "$http"
grep 'event: TitleChanged' "$out/browser.log" | tail -3
echo "log, screenshot and profile: $out"
