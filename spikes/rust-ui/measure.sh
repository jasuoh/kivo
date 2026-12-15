#!/usr/bin/env bash
# Throwaway (issue #25): idle (static page) and animated (test page) STATS for a binary.
# Usage: measure.sh <binary> <name>; prints the last 3 STATS lines of each run.
bin=$1; name=$2; dir=${LOG_DIR:-/tmp}
export LD_LIBRARY_PATH="${CEF_PATH:-$HOME/.cache/cef}/158.0.7/cef_linux_x86_64"
SPIKE_URL=http://127.0.0.1:8765/static.html SECS=20 timeout 20 "$bin" > "$dir/$name-idle.log" 2>&1
echo "idle:"; grep STATS "$dir/$name-idle.log" | tail -3
SPIKE_URL=http://127.0.0.1:8765/ SECS=20 timeout 20 "$bin" > "$dir/$name-anim.log" 2>&1
echo "animated:"; grep STATS "$dir/$name-anim.log" | tail -3
