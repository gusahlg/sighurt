#!/usr/bin/env bash
# perf profiles of `sig --tui` (LABEL-light) during tui-lat.py scenarios, and their flat
# reports (self time by symbol, and by shared object):
#   tools/heavy nix-shell -p perf --run "bench/r3/profile-tui.sh OUT LABEL"
set -u
out=$(realpath -m "$1") label=$2
here=$(cd "$(dirname "$0")" && pwd)
bin=${R3_BIN:-$HOME/sig-out/r3-perf/bin}
mkdir -p "$out"
for c in ${PROFILE_CASES:-sixel:drag-stream kitty:drag-stream tmux-sixel:drag-stream text:text-scroll sixel:idle}; do
  proto=${c%%:*} scen=${c#*:} wrap=
  [[ $proto == tmux-* ]] && { wrap=tmux; proto=${proto#tmux-}; }
  name=$label-${c/:/-}
  WRAP=$wrap PERF_OUT=$out/$name.data timeout 300 python3 "$here/tui-lat.py" "$bin/$label-light/sig" "$out/run-$name" "$proto" "$scen" > "$out/$name.json"
  perf report -i "$out/$name.data" --no-children -g none --sort symbol --percent-limit 0.3 --stdio 2>&1 | grep -v '^#' | grep -v '^$' | head -60 > "$out/$name.symbols.txt"
  perf report -i "$out/$name.data" --no-children -g none --sort dso --stdio 2>&1 | grep -v '^#' | grep -v '^$' | head -30 > "$out/$name.dso.txt"
done
# Startup: sig under perf from its exec, the idle scenario (the profile's first second is the
# start), reported for sig's own command.
name=$label-startup
PERF_EXEC=$out/$name.data timeout 300 python3 "$here/tui-lat.py" "$bin/$label-light/sig" "$out/run-$name" sixel idle > "$out/$name.json"
perf report -i "$out/$name.data" --comm sig --no-children -g none --sort symbol --percent-limit 0.3 --stdio 2>&1 | grep -v '^#' | grep -v '^$' | head -60 > "$out/$name.symbols.txt"
perf report -i "$out/$name.data" --comm sig --no-children -g none --sort dso --stdio 2>&1 | grep -v '^#' | grep -v '^$' | head -30 > "$out/$name.dso.txt"
