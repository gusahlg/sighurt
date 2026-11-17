#!/usr/bin/env bash
# One lock hold for a change: build LABEL-light from this tree, run the ignored timings on it,
# then the terminal matrix of BASE and LABEL interleaved, and profiles of LABEL:
#   tools/heavy nix-shell -p perf --run "bench/r3/after.sh LABEL BASE REPS"
set -u
label=$1 base=$2 reps=${3:-5}
here=$(cd "$(dirname "$0")" && pwd)
o=$HOME/sig-out/r3-perf
"$here/build.sh" "$label" light || exit 1
"$here/micro.sh" "$o/micro-$label" 3
"$here/tui-run.sh" "$o/tui-$base-$label" "$reps" "$base $label"
"$here/profile-tui.sh" "$o/prof-$label" "$label"
echo "after.sh $label done"
