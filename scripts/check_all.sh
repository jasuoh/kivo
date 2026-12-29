#!/usr/bin/env bash
# Runs every check in the real browser, all but one side by side, as many at a time as there are cores:
# each has its own screen, session bus, profile and local servers. Takes about four minutes on four.
#
#     scripts/check_all.sh target/debug/suvo [-- --no-sandbox]
#
# Needs xvfb and what the scripts name at their top. A check that fails, or hangs for ten minutes,
# prints its whole output (another limit: CHECK_TIMEOUT=20m).
set -uo pipefail
cd "$(dirname "$0")/.."
logs=$(mktemp -d)
declare -A pids
# Also stops what still runs, on Ctrl+C for example; `timeout` passes the signal on to its whole group.
trap 'kill $(jobs -p) 2>/dev/null; wait; rm -rf "$logs"' EXIT
trap 'exit 130' INT TERM

start() {
  local name=$1 script=$1 options=()
  shift
  case $name in
    browser) options=(--need-portal) ;;
    network_extension) script=network options=(--idle 60 --extension scripts/extension) ;;
  esac
  timeout -k 10 "${CHECK_TIMEOUT:-10m}" xvfb-run -a -s "-screen 0 1280x800x24 -noreset" \
    dbus-run-session -- python3 -u "scripts/check_$script.py" "${options[@]}" "$@" >"$logs/$name" 2>&1 &
  pids[$name]=$!
}

finish() {
  if wait "${pids[$1]}"; then
    echo "ok    $1"
  else
    echo "FAIL  $1"
    failed+=("$1")
  fi
}

failed=()
# The longest first. The checks press keys and wait a moment: more at a time, and some come too late.
together=(browser network_extension sign_in notifications network context_menu devices filter_update
  extensions import)
for name in "${together[@]}"; do
  while [ "$(jobs -rp | wc -l)" -ge "$(nproc)" ]; do sleep 1; done
  start "$name" "$@"
done
for name in "${together[@]}"; do finish "$name"; done
# Alone: on a busy computer a very quick drop can get lost (#178).
start drop "$@"
finish drop

for name in "${failed[@]}"; do
  echo "== FAILED: $name"
  cat "$logs/$name"
done
[ ${#failed[@]} -eq 0 ]
