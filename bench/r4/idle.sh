#!/usr/bin/env bash
# The idle acceptance criteria (no permanent repaint timer; no chrome repaint caused by page
# animation), checked with SIG_DIAG=1 for one build, in a private compositor on a private bus:
#
#   tools/heavy tools/headless-sway --renderer gles2 -- engines/sighurt-engine-wpe/tests/private-bus \
#     bench/r4/idle.sh OUT LABEL [REPS]
#
# Pages (bench/workloads/r4): static, a blinking caret in a focused field, a CSS animation; each
# in Servo (.html) and WebKit (.htm); and the home page (no engine). After 8 s to settle, a
# window of WINDOW seconds (default 20) with no input: page frame lines, chrome lines (by
# surface), sig's CPU time and voluntary context switches over all its threads (wakeups).
set -u
out=$(realpath -m "$1") label=$2 reps=${3:-3}
here=$(cd "$(dirname "$0")" && pwd)
bench=$(cd "$here/.." && pwd)
bin=${R4_BIN:-$HOME/sig-out/round-1129/perf/bin}
win=${WINDOW:-20}
mkdir -p "$out"
setpriv --pdeathsig TERM wtype -s 4200000 ' ' &
keyboard=$!
trap 'kill $keyboard 2>/dev/null' EXIT
sleep 0.5
stats() { # PID → "cpu_ticks ctxsw"
  local ticks=0 cs=0 t
  read -r _ _ _ _ _ _ _ _ _ _ _ _ _ u s _ < <(sed 's/^.*) //;s/^/x x /' "/proc/$1/stat")
  ticks=$(( u + s ))
  for t in /proc/$1/task/*/status; do
    cs=$(( cs + $(awk '/^voluntary_ctxt_switches/ {print $2}' "$t" 2>/dev/null || echo 0) ))
  done
  echo "$ticks $cs"
}
for rep in $(seq "$reps"); do
  for page in home static.html caret.html anim.html static.htm caret.htm anim.htm; do
    run=$out/$label-${page/./-}-$rep
    rm -rf "$run" && mkdir -p "$run/config/sighurt" "$run/state" "$run/cache" "$run/data"
    printf 'version = 1\n[input]\nkeymap = "bindings"\n[keys]\n"ctrl-q" = "browser.quit"\n[routing.wpe]\nextensions = ["htm"]\n' > "$run/config/sighurt/config.toml"
    url=sig://home; [[ $page != home ]] && url=file://$bench/workloads/r4/$page
    XDG_CONFIG_HOME=$run/config XDG_STATE_HOME=$run/state XDG_CACHE_HOME=$run/cache XDG_DATA_HOME=$run/data \
      HOME=$run SIG_DIAG=1 RUST_LOG=error "$bin/$label-full/sig" --gui "$url" > "$run/sig.log" 2>&1 &
    pid=$!
    sleep 8
    t0=$(date +%s.%N); read -r c0 s0 < <(stats $pid); l0=$(wc -l < "$run/sig.log")
    sleep "$win"
    t1=$(date +%s.%N); read -r c1 s1 < <(stats $pid); l1=$(wc -l < "$run/sig.log")
    window=$(sed -n "$((l0 + 1)),${l1}p" "$run/sig.log")
    frames=$(grep -c ' frame ' <<< "$window")
    chrome=$(grep ' chrome ' <<< "$window" | grep -o 'surface=[a-z]*' | sort | uniq -c | tr -s ' ' | tr '\n' ',')
    echo "label=$label page=$page rep=$rep secs=$(echo "$t1 - $t0" | bc) page_frames=$frames chrome_lines=$(grep -c ' chrome ' <<< "$window") chrome_by_surface=${chrome:-none} cpu_pct=$(echo "scale=3; ($c1 - $c0) * 100 / $(getconf CLK_TCK) / ($t1 - $t0)" | bc) wakeups_per_s=$(echo "scale=1; ($s1 - $s0) / ($t1 - $t0)" | bc)" | tee -a "$out/runs.txt"
    wtype -M ctrl q -m ctrl
    for _ in $(seq 200); do kill -0 $pid 2>/dev/null || break; sleep 0.05; done
    kill -9 $pid 2>/dev/null; wait $pid 2>/dev/null
  done
done
