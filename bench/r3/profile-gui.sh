#!/usr/bin/env bash
# perf profiles of the window's owner thread and everything else in `sig`, in a private GPU
# compositor, and their flat reports (self time by thread and symbol):
#   tools/heavy tools/headless-sway --renderer gles2 -- engines/sighurt-engine-wpe/tests/private-bus \
#     nix-shell -p perf --run "bench/r3/profile-gui.sh OUT LABEL"
# Cases: hover (LABEL-light, pointer motion every 10 ms over demo://resize: status line and page
# repaint), churn (LABEL-light, tab switches every 125 ms between a demo page and sig://home),
# servo-scroll (LABEL-full, a wheel notch every 1/60 s over a long page), servo-type (LABEL-full,
# a letter every 100 ms into a textarea above a long document), wpe-scroll (LABEL-full),
# startup and startup-session (LABEL-light from its exec, 3 s, with no session or with
# bench/r3/session-100.toml restored).
set -u
# sig's crash supervisor off: this script samples and signals the pid it starts (docs/rewrite/recover-2026-11-29.md)
export SIG_NO_RESTART=1
out=$(realpath -m "$1") label=$2
here=$(cd "$(dirname "$0")" && pwd)
bench=$(cd "$here/.." && pwd)
bin=${R3_BIN:-$HOME/sig-out/r3-perf/bin}
mkdir -p "$out"
for case in ${PROFILE_CASES:-hover churn servo-scroll servo-type wpe-scroll startup startup-session}; do
  run=$out/run-$case
  rm -rf "$run" && mkdir -p "$run/config/sighurt" "$run/state" "$run/data" "$run/cache"
  case $case in
    hover|churn) sig=$bin/$label-light/sig; urls="demo://pattern sig://home demo://resize" ;;
    servo-scroll) sig=$bin/$label-full/sig; urls="file://$bench/workloads/research/long.html" ;;
    servo-type) sig=$bin/$label-full/sig; urls="file://$bench/workloads/research/type.html" ;;
    wpe-scroll) sig=$bin/$label-full/sig; urls="file://$bench/workloads/research/long.htm" ;;
    startup*) sig=$bin/$label-light/sig; urls="demo://pattern" ;;
  esac
  cat > "$run/config/sighurt/config.toml" <<CONF
version = 1
[input]
keymap = "bindings"
[keys]
"alt-1" = "tab.select 1"
"alt-2" = "tab.select 2"
"alt-3" = "tab.select 3"
"ctrl-q" = "browser.quit"
[routing.demo]
schemes = ["demo"]
[routing.wpe]
extensions = ["htm"]
[session]
restore = $([[ $case == startup-session ]] && echo true || echo false)
CONF
  if [[ $case == startup* ]]; then
    [[ $case == startup-session ]] && { mkdir -p -m 700 "$run/state/sighurt"; install -m 600 "$here/session-100.toml" "$run/state/sighurt/session.toml"; }
    XDG_CONFIG_HOME=$run/config XDG_STATE_HOME=$run/state XDG_CACHE_HOME=$run/cache XDG_DATA_HOME=$run/data \
      HOME=$run SIG_DIAG=1 perf record -q -F 20000 --call-graph dwarf,8192 -o "$out/$label-$case.data" -- "$sig" $urls > "$run/sig.log" 2>&1 &
    pid=$!
    sleep 3
    pkill -INT -f "^$sig $urls" ; wait $pid
    perf report -i "$out/$label-$case.data" --comm sig --no-children -g none --sort dso,symbol --percent-limit 0.5 --stdio 2>&1 | grep -v '^#' | grep -v '^$' | head -60 > "$out/$label-$case.owner.txt"
    perf report -i "$out/$label-$case.data" --no-children -g none --sort comm,dso --stdio 2>&1 | grep -v '^#' | grep -v '^$' | head -25 > "$out/$label-$case.threads.txt"
    continue
  fi
  XDG_CONFIG_HOME=$run/config XDG_STATE_HOME=$run/state XDG_CACHE_HOME=$run/cache XDG_DATA_HOME=$run/data \
    HOME=$run "$sig" $urls > "$run/sig.log" 2>&1 &
  pid=$!
  sleep 5
  [[ $case == hover ]] && { python3 - "$bench" <<'PY'
import sys
sys.path.insert(0, sys.argv[1])
from benchlib.seat import Seat
s = Seat(); s.press("alt+3"); s.close()
PY
  sleep 1; }
  perf record -q -F 1999 --call-graph dwarf,8192 -p $pid -o "$out/$label-$case.data" 2> "$run/perf.err" &
  perf=$!
  sleep 0.5
  python3 - "$bench" "$case" <<'PY'
import sys, time
sys.path.insert(0, sys.argv[1])
from benchlib.seat import Seat
case = sys.argv[2]
seat = Seat()
start = time.monotonic()
i = 0
if case == "servo-type":
    seat.move_to(300, 84 + 120, 1280, 800); seat.click(); time.sleep(0.5)
while time.monotonic() < start + 8:
    i += 1
    if case == "hover":
        seat.move_to(200 + (i * 7) % 800, 300 + (i * 3) % 300, 1280, 800); dt = 0.01
    elif case == "churn":
        seat.press("alt+2" if i % 2 else "alt+1"); dt = 0.125
    elif case in ("servo-scroll", "wpe-scroll"):
        seat.scroll(1 if (i // 120) % 2 == 0 else -1); dt = 1 / 60
    else:
        seat.press("abcdefghijklmnopqrstuvwxyz"[i % 26]); dt = 0.1
    time.sleep(max(0.0, start + i * dt - time.monotonic()))
seat.close()
PY
  kill -INT $perf; wait $perf
  kill $pid; wait $pid 2>/dev/null
  perf report -i "$out/$label-$case.data" --no-children -g none --sort comm,dso --stdio 2>&1 | grep -v '^#' | grep -v '^$' | head -25 > "$out/$label-$case.threads.txt"
  perf report -i "$out/$label-$case.data" --comm sig --no-children -g none --sort symbol --percent-limit 0.4 --stdio 2>&1 | grep -v '^#' | grep -v '^$' | head -50 > "$out/$label-$case.owner.txt"
done
