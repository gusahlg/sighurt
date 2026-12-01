#!/usr/bin/env bash
# Release builds of `sig` for the r4 perf lane (louise-pc, through tools/remote, from the
# repository root of the synced copy). Like bench/r3/build.sh: the release profile, line tables
# for the workspace's own crates only (for perf), dependencies without debug info.
#   bench/r4/build.sh LABEL light|full [VARIANT]
# light: frontend-gui,frontend-tui,engine-demo,engine-wasm,render-wgpu,render-vulkan (no Servo/WPE)
# full:  sig's default features (Servo, WPE WebKit, Wasm, both frontends, wgpu) + engine-demo, render-vulkan
# VARIANT (default none): jemalloc (the feature alloc-jemalloc), thin (lto = "thin"),
#   v3 (-C target-cpu=x86-64-v3), cu1 (codegen-units = 1), thin-cu1, or a variant named by
#   R4_EXTRA_CONFIG (extra --config arguments, space-separated).
# Each variant builds into its own target directory under $R4_TARGETS (default target/r4), which
# R4_CLEAN=1 removes after the binary is copied (louise-pc's disk is small).
# Copies the binaries to ~/sig-out/round-1129/perf/bin/LABEL-{light,full}/ and records the build
# time, peak memory (from /usr/bin/time if present) and sizes in LABEL-KIND.build.txt.
set -euo pipefail
label=${1:?label} kind=${2:?light|full} variant=${3:-none}
cfg=(--config 'profile.release.debug="line-tables-only"' --config 'profile.release.package."*".debug=false')
case $kind in
  light) feats=(--no-default-features --features frontend-gui,frontend-tui,engine-demo,engine-wasm,render-wgpu,render-vulkan) ;;
  full) feats=(--features engine-demo,render-vulkan) ;;
  *) echo "kind: light or full" >&2; exit 2 ;;
esac
rustflags=
case $variant in
  none) ;;
  jemalloc) feats[-1]+=,alloc-jemalloc ;;
  thin) cfg+=(--config 'profile.release.lto="thin"') ;;
  v3) rustflags="-C target-cpu=x86-64-v3" ;;
  cu1) cfg+=(--config 'profile.release.codegen-units=1') ;;
  thin-cu1) cfg+=(--config 'profile.release.lto="thin"' --config 'profile.release.codegen-units=1') ;;
  extra) read -ra extra <<< "${R4_EXTRA_CONFIG:?}"; cfg+=("${extra[@]}") ;;
  *) echo "unknown variant $variant" >&2; exit 2 ;;
esac
# jemalloc builds in the baseline's directory: cargo rebuilds only what the feature changes.
tdir=${R4_TARGETS:-$PWD/target/r4}/${variant/jemalloc/none}
# A Servo build needs room (louise-pc's disk): refuse below 40 GB free.
if [[ $kind == full ]] && (( $(df --output=avail -B1G ~ | tail -1) < 40 )); then
  echo "build.sh: less than 40 GB free; not starting a Servo build" >&2; exit 3
fi
out=~/sig-out/round-1129/perf/bin/$label-$kind
mkdir -p "$out"
start=$(date +%s)
[[ -n $rustflags ]] && export RUSTFLAGS=$rustflags
export CARGO_INCREMENTAL=0
CARGO_TARGET_DIR=$tdir SIG_WHAT="r4-perf $kind $variant release build (servo)" \
  tools/cargo build --release -p sighurt-browser "${feats[@]}" "${cfg[@]}"
secs=$(( $(date +%s) - start ))
cp "$tdir/release/sig" "$out/"
[[ -e $tdir/release/sighurt-tui-worker ]] && cp "$tdir/release/sighurt-tui-worker" "$out/" || true
{
  echo "label=$label kind=$kind variant=$variant secs=$secs"
  echo "sig_bytes=$(stat -c %s "$out/sig")"
  echo "text_bytes=$(size "$out/sig" | awk 'NR==2 {print $1}')"
  echo "target_dir_bytes=$(du -sb "$tdir" | cut -f1)"
  echo "sha256=$(sha256sum "$out/sig" | cut -d' ' -f1)"
} | tee "$out/../$label-$kind.build.txt"
[[ ${R4_CLEAN:-0} == 1 ]] && rm -rf "$tdir"
exit 0
