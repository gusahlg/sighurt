#!/usr/bin/env bash
# The workspace test line again, with the example guests the Wasm engine's golden tests load
# built first (round 5's fresh copy had none), every test binary run (--no-fail-fast), and fmt.
set -u
# The tree's own experience: a SIGHURT_EXPERIENCE from the caller would build another sig
# under the same name in the shared target (docs/rewrite/customization-2026-11-29.md, B).
unset SIGHURT_EXPERIENCE
o=$HOME/sig-out/r3-perf/final
mkdir -p "$o"
step() { local name=$1; shift; if "$@" > "$o/$name.log" 2>&1; then echo "PASS $name"; else echo "FAIL $name ($?)"; fi; }
step fmt2 cargo fmt --all -- --check
step guests cargo build --target wasm32-unknown-unknown --release -p hello-sighurt -p raf-demo -p gradient-demo -p typography-demo
step test-workspace2 cargo test --no-fail-fast --workspace --exclude sighurt-engine-servo --exclude sighurt-engine-wpe --exclude sighurt-engine-netsurf --exclude sighurt-browser --exclude m0-coexist --exclude m1-mixed --exclude wpe-coexist --exclude tui-servo --exclude wpe-cpu --exclude wgpu-subsurface
step test-browser2 cargo test --no-fail-fast -p sighurt-browser -p sighurt-runtime -p sighurt-gui --no-default-features --features engine-demo,engine-wasm,chrome-line,render-wgpu
for i in 1 2 3 4 5 6 7 8 9 10; do cargo test -p sighurt-runtime --lib one_sig_owns 2>&1 | grep -c ' FAILED$'; done | sort | uniq -c | sed 's/^/one_sig_owns failures per run (count, failed): /'
grep -h '^test result' "$o/test-browser2.log" | awk '{p+=$4; f+=$6} END {print "browser tests passed", p, "failed", f}'
grep -h '^test result' "$o/test-workspace2.log" | awk '{p+=$4; f+=$6} END {print "tests passed", p, "failed", f}'
echo "round6 done"
