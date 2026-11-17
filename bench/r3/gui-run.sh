#!/usr/bin/env bash
# The window's input latency and frame rate for several builds of `sig`, interleaved
# (the method of the speed round of 6 and 15 November 2026: research_notes "window frontend and
# engines latency", decision 146), with bench/measure's research scripts (scroll-fast,
# scroll-px, type-page, type-url-px). Run inside one private GPU compositor on a private bus:
#
#   tools/heavy tools/headless-sway --renderer gles2 -- \
#     engines/sighurt-engine-wpe/tests/private-bus bench/r3/gui-run.sh OUT REPS "LABELS" "WORKLOADS"
#
# A LABEL names builds under $R3_BIN (default ~/sig-out/r3-perf/bin): LABEL-full/sig (Servo,
# WPE WebKit; workloads without a prefix run in Servo, `wpe-*` in WebKit, whose `.htm` files
# r-wpe.config.toml routes to it) and LABEL-light/sig (`demo-*` workloads: the demo engine).
# Workloads are bench/r3/workloads.toml. Each run is one bench/measure JSON in OUT; analyse
# with bench/r3/gui-analyze.py OUT. A LABEL of the form NAME@mimalloc or NAME@jemalloc runs NAME's
# builds with that allocator LD_PRELOADed (from the repository's pinned nixpkgs).
set -u
out=$(realpath -m "$1") reps=$2 labels=$3 workloads=$4
here=$(cd "$(dirname "$0")" && pwd)
bench=$(cd "$here/.." && pwd)
bin=${R3_BIN:-$HOME/sig-out/r3-perf/bin}
mkdir -p "$out/builds" "$out/home"
cp "$here"/builds/*.config.toml "$out/builds/"
repo=$(cd "$bench/.." && pwd)
for label in $labels; do
  name=${label%@*} preload=
  if [[ $label == *@* ]]; then
    alloc=${label#*@}
    preload=$(nix-build --no-out-link -E "(import $repo/nix/nixpkgs.nix {}).$alloc")/lib/lib$alloc.so
  fi
  preload_line=${preload:+"LD_PRELOAD = \"$preload\""}
  for kind in servo wpe demo; do
    case $kind in
      servo) dir=$bin/$name-full config=r.config.toml ;;
      wpe) dir=$bin/$name-full config=r-wpe.config.toml ;;
      demo) dir=$bin/$name-light config=r-demo.config.toml ;;
    esac
    cat > "$out/builds/$label-$kind.toml" <<EOF
description = "$label-$kind"
dir = "$dir"
config = "$config"
parsers = ["sig-diag"]
counters_signal = "SIGUSR1"
diagnostics_file = true
chrome_top = 84
chrome_bottom = 20
binaries = ["sig"]
engines = "in-process"
sig = "sig"
[env]
SIG_DIAG = "1"
HOME = "$out/home"
$preload_line
EOF
  done
done
swaymsg -t get_outputs > "$out/outputs.json" 2>&1
for r in $(seq 1 "$reps"); do
  for w in $workloads; do
    for label in $labels; do
      case $w in wpe-*) kind=wpe ;; demo-*) kind=demo ;; *) kind=servo ;; esac
      name="$r-$w-$label"
      echo "== $(date +%T) $name" >&2
      timeout 120 python3 "$bench/measure" --build "$out/builds/$label-$kind.toml" --workload "$w" \
        --workloads "$here/workloads.toml" --out "$out/$name.json" --raw "$out/raw/$name" \
        --state "$out/state" --max-gpu 40 --max-busy-cores 2 --max-wait 15 \
        > "$out/raw-$name.log" 2>&1 || echo "   FAILED $name ($?)" >&2
    done
  done
done
