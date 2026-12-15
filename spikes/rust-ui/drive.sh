#!/usr/bin/env bash
# Throwaway spike driver (issue #25): run a toolkit binary on an existing Xvfb display, wait,
# exercise input with xdotool, screenshot, and print the relevant log lines.
# Usage: DISPLAY=:99 drive.sh <binary> <name> [settle_seconds]
set -u
bin=$1; name=$2; settle=${3:-12}
root=$(cd "$(dirname "$0")/../.." && pwd)
log=${LOG_DIR:-/tmp}/spike-$name.log
export LD_LIBRARY_PATH="${CEF_PATH:-$HOME/.cache/cef}/158.0.7/cef_linux_x86_64${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
"$bin" > "$log" 2>&1 &
pid=$!
sleep "$settle"
win=$(xdotool search --pid $pid 2>/dev/null | tail -1)
echo "pid=$pid window=$win"
[ -n "$win" ] && xdotool windowfocus "$win" 2>/dev/null
# idle memory sample before interaction
grep STATS "$log" | tail -1 | sed 's/^/IDLE /'
# click into the page's input (card origin x=230,y=10; input ~ at 25,25 inside the card) and type
xdotool mousemove 300 40 click 1; sleep 0.5
xdotool type --delay 60 "hello cef"; sleep 1
# chrome shortcut, type into the command bar, escape
xdotool key ctrl+l; sleep 0.8
xdotool type --delay 40 "rust lang"; sleep 0.5
mkdir -p "$root/.playwright-cli"
import -display "$DISPLAY" -window root "$root/.playwright-cli/spike-$name.png"
xdotool key Escape; sleep 0.5
# scroll the page
xdotool mousemove 700 500; for i in 1 2 3 4 5; do xdotool click 5; sleep 0.1; done; sleep 2
grep STATS "$log" | tail -3
kill $pid; sleep 2; kill -9 $pid 2>/dev/null
grep -E "CHROME|PAGE (input|keydown key=l|scrollY)|CEF browser|panic|ERROR|error" "$log" | grep -v "rafFps" | sort | uniq -c | sort -rn | head -25
grep "PAGE rafFps" "$log" | tail -3
