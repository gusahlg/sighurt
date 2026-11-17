#!/usr/bin/env bash
# The workspace test line again, with the example guests the Wasm engine's golden tests load
# built first (round 5's fresh copy had none), every test binary run (--no-fail-fast), and fmt.
set -u
o=$HOME/sig-out/r3-perf/final
mkdir -p "$o"
step() { local name=$1; shift; if "$@" > "$o/$name.log" 2>&1; then echo "PASS $name"; else echo "FAIL $name ($?)"; fi; }
step fmt2 cargo fmt --all -- --check
step guests cargo build --target wasm32-unknown-unknown --release -p hello-sighurt -p raf-demo -p gradient-demo -p typography-demo
step test-workspace2 cargo test --no-fail-fast --workspace --exclude sighurt-engine-servo --exclude sighurt-engine-wpe --exclude sighurt-engine-netsurf --exclude sighurt-browser --exclude m0-coexist --exclude m1-mixed --exclude wpe-coexist --exclude tui-servo --exclude wpe-cpu --exclude wgpu-subsurface
grep -h '^test result' "$o/test-workspace2.log" | awk '{p+=$4; f+=$6} END {print "tests passed", p, "failed", f}'
echo "round6 done"
