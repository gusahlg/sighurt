#!/usr/bin/env bash
# The window's whole r3 set for LABELS, in one private GPU compositor and one lock hold:
#   tools/heavy tools/headless-sway --renderer gles2 -- engines/sighurt-engine-wpe/tests/private-bus \
#     bench/r3/gui-all.sh OUT REPS "LABELS" [PARTS]
# PARTS (default "latency startup chrome churn"): gui-run.sh's workloads, startup-all.sh,
# bench/render/chrome.sh on LABEL-light (cpu, wgpu, vulkan) and bench/memory/churn.sh.
set -u
out=$(realpath -m "$1") reps=$2 labels=$3 parts=${4:-latency startup chrome churn}
here=$(cd "$(dirname "$0")" && pwd)
bench=$(cd "$here/.." && pwd)
bin=${R3_BIN:-$HOME/sig-out/r3-perf/bin}
wl=${GUI_WORKLOADS:-"fast busy-fast scroll-px type-page type-small css-animation wpe-fast wpe-scroll-px wpe-type-page demo-type-url idle wpe-idle demo-idle tab-churn many-tabs demo-wasm-raf demo-wasm-gradient demo-wasm-flood"}
for part in $parts; do
  echo "### $(date +%T) $part" >&2
  case $part in
    latency) "$here/gui-run.sh" "$out/latency" "$reps" "$labels" "$wl" ;;
    startup) "$here/startup-all.sh" "$out/startup" $((reps * 4)) "$labels" ;;
    chrome)
      builds=""; for l in $labels; do builds+="$l=$bin/$l-light/sig "; done
      CHROME_BUILDS=$builds "$bench/render/chrome.sh" "$bin/base-light/sig" "$out/chrome" "$reps" ;;
    churn) for l in $labels; do "$bench/memory/churn.sh" "$bin/$l-light/sig" "$bench/workloads/wasm/raf_demo.wasm" "$out/churn-$l" 1 20; done ;;
  esac
done
echo "### $(date +%T) done" >&2
