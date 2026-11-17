#!/usr/bin/env bash
# The terminal frontend's matrix for several builds, interleaved: tui-lat.py's scenarios with
# sixel, kitty and text, direct and in a private tmux, at sig's default [tui] settings, and
# `sig --dump`'s wall time. Run under tools/heavy (it holds the lock for the whole matrix):
#
#   tools/heavy bench/r3/tui-run.sh OUT REPS "LABELS"
#
# A LABEL is a build under $R3_BIN (default ~/sig-out/r3-perf/bin): LABEL-light/sig (the
# demo engine). One JSON per run in OUT/<label>/<case>-<rep>/result.json; summarise with
# bench/r3/tui-summary.py OUT.
set -u
out=$(realpath -m "$1") reps=$2 labels=$3
here=$(cd "$(dirname "$0")" && pwd)
bin=${R3_BIN:-$HOME/sig-out/r3-perf/bin}
cases=${TUI_CASES:-"sixel:drag-iso sixel:drag-stream kitty:drag-iso kitty:drag-stream text:text-scroll sixel:key-line sixel:idle kitty:idle sixel:anim tmux-sixel:drag-iso tmux-sixel:drag-stream"}
mkdir -p "$out"
for r in $(seq 1 "$reps"); do
  for c in $cases; do
    for label in $labels; do
      proto=${c%%:*} scen=${c#*:} wrap=
      [[ $proto == tmux-* ]] && { wrap=tmux; proto=${proto#tmux-}; }
      run=$out/$label/${c/:/-}-$r
      echo "== $(date +%T) $label $c $r" >&2
      WRAP=$wrap timeout 60 python3 "$here/tui-lat.py" "$bin/$label-light/sig" "$run" "$proto" "$scen" \
        > /dev/null 2> "$out/$label-${c/:/-}-$r.err" || echo "   FAILED $label $c $r" >&2
    done
  done
  for label in $labels; do # --dump: wall time of the whole process, 10 runs
    d=$out/$label/dump-$r; mkdir -p "$d/config/sighurt"
    printf 'version = 1\n[engines]\ndefault = "demo"\n[routing.demo]\nschemes = ["demo"]\n' > "$d/config/sighurt/config.toml"
    for i in $(seq 10); do
      s=$(date +%s%N)
      XDG_CONFIG_HOME=$d/config XDG_STATE_HOME=$d/state XDG_CACHE_HOME=$d/cache XDG_DATA_HOME=$d/data \
        "$bin/$label-light/sig" --dump demo://pattern > "$d/out.txt" 2> "$d/err.txt"
      echo $(( ($(date +%s%N) - s) / 1000 )) >> "$d/wall_us.txt"
    done
  done
done
