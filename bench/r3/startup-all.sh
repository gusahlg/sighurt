#!/usr/bin/env bash
# Startup of the window for several builds, interleaved, in one private compositor:
#   tools/heavy tools/headless-sway --renderer gles2 -- bench/r3/startup-all.sh OUT REPS "LABELS"
# Cases (bench/startup/startup.sh each): the demo engine (LABEL-light), with a 5 000-visit
# history, with a 100-tab session; the default build (LABEL-full) on demo://pattern (Servo and
# WPE compiled in, Servo started at launch) and on a local article in Servo.
set -u
out=$(realpath -m "$1") reps=$2 labels=$3
here=$(cd "$(dirname "$0")" && pwd)
bench=$(cd "$here/.." && pwd)
bin=${R3_BIN:-$HOME/sig-out/r3-perf/bin}
hist=${R3_HISTORY:-$HOME/sig-out/r3-perf/history-5000.toml}
light=() full=()
for l in $labels; do light+=("$bin/$l-light/sig"); full+=("$bin/$l-full/sig"); done
"$bench/startup/startup.sh" "$out/demo" "$reps" "${light[@]}"
HISTORY_FILE=$hist "$bench/startup/startup.sh" "$out/demo-hist" "$reps" "${light[@]}"
SESSION_FILE=$here/session-100.toml "$bench/startup/startup.sh" "$out/demo-session100" "$reps" "${light[@]}"
"$bench/startup/startup.sh" "$out/full-demo" "$reps" "${full[@]}"
START_ENGINE=servo START_URL=file://$bench/workloads/article.html START_WAIT=' frame engine=servo' \
  "$bench/startup/startup.sh" "$out/full-servo" "$reps" "${full[@]}"
