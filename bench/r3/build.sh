#!/usr/bin/env bash
# Release builds of `sig` for the r3 perf lane (run on louise-pc through tools/remote, from the
# repository root of the synced copy). Release profile with line tables for the workspace's own
# crates only (for perf), dependencies without debug info, as an ordinary release otherwise.
#   bench/r3/build.sh LABEL light|full
# light: frontend-gui,frontend-tui,engine-demo,engine-wasm,render-wgpu,render-vulkan (no Servo/WPE)
# full:  sig's default features (Servo, WPE WebKit, Wasm, both frontends, wgpu) + engine-demo, render-vulkan
# light-lto: light with fat LTO and one codegen unit (an experiment, not the release profile)
# Copies the binaries to ~/sig-out/r3-perf/bin/LABEL-{light,full}/.
set -euo pipefail
# The tree's own experience: a SIGHURT_EXPERIENCE from the caller would build another sig
# under the same name in the shared target (docs/rewrite/customization-2026-11-29.md, B).
unset SIGHURT_EXPERIENCE
label=${1:?label} kind=${2:?light|full}
cfg=(--config 'profile.release.debug="line-tables-only"' --config 'profile.release.package."*".debug=false')
case $kind in
  light) feats=(--no-default-features --features frontend-gui,frontend-tui,engine-demo,engine-wasm,render-wgpu,render-vulkan) ;;
  full) feats=(--features engine-demo,render-vulkan) ;;
  light-lto) feats=(--no-default-features --features frontend-gui,frontend-tui,engine-demo,engine-wasm,render-wgpu,render-vulkan)
    cfg+=(--config 'profile.release.lto="fat"' --config 'profile.release.codegen-units=1') ;;
esac
start=$(date +%s)
SIG_WHAT="r3-perf $kind release build" tools/cargo build --release -p sighurt-browser "${feats[@]}" "${cfg[@]}"
dest=~/sig-out/r3-perf/bin/$label-${kind%-lto}
mkdir -p "$dest"
cp target/release/sig "$dest/"
[[ -e target/release/sighurt-tui-worker ]] && cp target/release/sighurt-tui-worker "$dest/" || true
echo "built $label-$kind in $(( $(date +%s) - start )) s: $(sha256sum "$dest/sig")"
