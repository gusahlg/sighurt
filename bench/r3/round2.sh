#!/usr/bin/env bash
# The r3 perf lane's second hold (run in the synced copy under tools/heavy with perf on PATH):
# m = this tree without the output-layer change (PATCH), new = this tree. Builds m-light,
# new-light and new-full, then the ignored timings on new, the terminal matrix of base, m and
# new interleaved, profiles of new, and the random-input flood on m and new.
#   tools/heavy nix-shell -p perf --run "bench/r3/round2.sh PATCH"
set -u
patch=$1
here=$(cd "$(dirname "$0")" && pwd)
o=$HOME/sig-out/r3-perf
patch -R -p1 --forward < "$patch" || exit 1
"$here/build.sh" m light || exit 1
patch -p1 --forward < "$patch" || exit 1
"$here/build.sh" new light || exit 1
"$here/build.sh" new full || exit 1
"$here/micro.sh" "$o/micro-new" 3
"$here/tui-run.sh" "$o/tui-r2" "${REPS:-5}" "base m new"
"$here/profile-tui.sh" "$o/prof-new" new
for label in m new; do
  PERF_AT=200 PERF_OUT=$o/flood-$label.perf LIMIT=300 python3 "$here/tui-flood.py" "$o/bin/$label-light/sig" "$o/flood-$label" > "$o/flood-$label.json"
  perf report -i "$o/flood-$label.perf" --no-children -g none --sort symbol --percent-limit 0.4 --stdio 2>&1 | grep -v '^#' | grep -v '^$' | head -60 > "$o/flood-$label.symbols.txt"
done
echo "round2 done"
