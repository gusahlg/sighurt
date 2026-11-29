#!/usr/bin/env bash
# r4 perf: one measurement set of LABELS on louise-pc (through tools/remote from the repository
# root). PARTS from: trace (bench/r4/startup-trace.sh), pageload (bench/r4/pageload.sh, LOAD_VARIANTS), idle (bench/r4/idle.sh), gui (bench/r3/gui-all.sh: latency, startup, churn), tui (bench/r3/tui-run.sh),
# mem (bench/r4/mem-tabs.sh), version (sig --version 30 times). Output under
# ~/sig-out/round-1129/perf/NAME/.
#   bench/r4/measure1.sh NAME REPS "LABELS" "PARTS"
set -u
name=$1 reps=$2 labels=$3 parts=${4:-gui tui mem version}
export R3_BIN=$HOME/sig-out/round-1129/perf/bin R4_BIN=$HOME/sig-out/round-1129/perf/bin
export R3_HISTORY=$HOME/sig-out/r3-perf/history-5000.toml R4_REAL=$PWD/bench/r4/real-pages.txt
o=$HOME/sig-out/round-1129/perf/$name; mkdir -p "$o"
gpu() { tools/headless-sway --renderer gles2 -- engines/sighurt-engine-wpe/tests/private-bus "$@"; }
for r in $(seq "$reps"); do # one rep per lock hold: other lanes share the lock
for part in $parts; do
  echo "### $(date +%T) $part"
  case $part in
    gui) SIG_WHAT="r4-perf gui $name" tools/heavy bash -c "$(declare -f gpu); gpu bench/r3/gui-all.sh $o/gui-r$r 1 '$labels' '${GUI_PARTS:-latency startup churn}'" >> "$o/gui.log" 2>&1 ;;
    tui) SIG_WHAT="r4-perf tui $name" tools/heavy bench/r3/tui-run.sh "$o/tui-r$r" 1 "$labels" >> "$o/tui.log" 2>&1 ;;
    mem) SIG_WHAT="r4-perf mem $name" tools/heavy bash -c "$(declare -f gpu); gpu bench/r4/mem-tabs.sh $o/mem-r$r 1 '$labels' '${MEM_CASES:-servo:1 servo:10 servo:50 wpe:1 wpe:10 wpe:50}'" >> "$o/mem.log" 2>&1 ;;
    version) SIG_WHAT="r4-perf version $name" tools/heavy bash -c 'for l in '"$labels"'; do for k in light full; do
        for i in $(seq 30); do t=$(date +%s%N); "$R3_BIN/$l-$k/sig" --version > /dev/null; echo $(( ($(date +%s%N) - t) / 1000 )); done >> "'"$o"'/version-$l-$k.txt"
      done; done' ;;
    idle) for l in $labels; do SIG_WHAT="r4-perf idle $name" tools/heavy bash -c "$(declare -f gpu); gpu bench/r4/idle.sh $o/idle-r$r $l 1" >> "$o/idle.log" 2>&1; done ;;
    pageload) for l in $labels; do SIG_WHAT="r4-perf pageload $name" tools/heavy bash -c "$(declare -f gpu); gpu bench/r4/pageload.sh $o/pageload-$l-r$r 1 $l '${LOAD_VARIANTS:-plain disk}' bench/r4/heavy-pages.txt" >> "$o/pageload.log" 2>&1; done ;;
    trace) SIG_WHAT="r4-perf startup trace $name" tools/heavy bash -c "$(declare -f gpu); gpu bench/r4/startup-trace.sh $o/trace-r$r 3 $(for l in $labels; do printf '%s ' "$R3_BIN/$l-light/sig" "$R3_BIN/$l-full/sig"; done)" >> "$o/trace.log" 2>&1 ;;
  esac
done
done
echo "### $(date +%T) done"
