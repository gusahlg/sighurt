#!/usr/bin/env bash
# The r3 perf lane's third hold (in the synced copy, under tools/heavy with perf on PATH): new2 =
# this tree. Builds new2, then: the random-input flood with a profile at 600 tabs; startup of
# the terminal (tui-lat) and of `sig --version` for new and new2; then, in one private GPU
# compositor, the window's startup for new and new2, perf profiles of the window, and the
# allocators in the window; then the allocators in the terminal.
set -u
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
o=$HOME/sig-out/r3-perf
"$here/build.sh" new2 light || exit 1
"$here/build.sh" new2 full || exit 1
PERF_AT=600 PERF_OUT=$o/flood-new2.perf LIMIT=300 python3 "$here/tui-flood.py" "$o/bin/new2-light/sig" "$o/flood-new2" > "$o/flood-new2.json"
perf report -i "$o/flood-new2.perf" --no-children -g none --sort symbol --percent-limit 0.4 --stdio 2>&1 | grep -v '^#' | grep -v '^$' | head -60 > "$o/flood-new2.symbols.txt"
TUI_CASES="sixel:idle kitty:drag-iso text:text-scroll" "$here/tui-run.sh" "$o/tui-r3" 5 "new new2"
for label in new new2; do
  for i in $(seq 30); do s=$(date +%s%N); "$o/bin/$label-light/sig" --version > /dev/null; echo $(( ($(date +%s%N) - s) / 1000 )); done > "$o/version-$label.txt"
  LD_DEBUG=statistics "$o/bin/$label-light/sig" --version 2>&1 >/dev/null | grep -E 'total startup|number of relocations:' > "$o/ld-$label.txt"
done
tools/headless-sway --renderer gles2 -- engines/sighurt-engine-wpe/tests/private-bus bash -c "
  '$here/startup-all.sh' '$o/startup-r3' 10 'new new2'
  '$here/profile-gui.sh' '$o/prof-gui-new2' new2
  GUI_WORKLOADS='fast type-page wpe-fast tab-churn many-tabs demo-wasm-flood demo-wasm-raf idle' '$here/gui-all.sh' '$o/alloc-gui' 3 'new2 new2@mimalloc new2@jemalloc' latency
"
"$here/alloc.sh" "$o/alloc-tui" 3 new2
echo "round3 done"
