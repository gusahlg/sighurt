#!/usr/bin/env bash
# The r3 perf lane's final checks (CLAUDE.md "Before a commit", the lines without Servo, and
# apps/sighurt-browser/tests/headless.sh), in the synced copy under tools/heavy. Each step's
# output in ~/sig-out/r3-perf/final/<step>.log and a PASS or FAIL line per step.
set -u
# The tree's own experience: a SIGHURT_EXPERIENCE from the caller would build another sig
# under the same name in the shared target (docs/rewrite/customization-2026-11-29.md, B).
unset SIGHURT_EXPERIENCE
o=$HOME/sig-out/r3-perf/final
mkdir -p "$o"
step() { local name=$1; shift; if "$@" > "$o/$name.log" 2>&1; then echo "PASS $name"; else echo "FAIL $name ($?)"; fi; }
here=$(cd "$(dirname "$0")" && pwd)
r=$HOME/sig-out/r3-perf
# The LTO experiment first (round 4 could not start it): fat LTO and one codegen unit, against
# final (this tree, the ordinary release profile), interleaved.
"$here/build.sh" final light > "$r/build-final.log" 2>&1 || echo "final build failed"
s=$(date +%s); "$here/build.sh" lto light-lto > "$r/build-lto.log" 2>&1 || echo "lto build failed"
echo "lto build $(( $(date +%s) - s )) s"; ls -la "$r/bin/lto-light/sig" "$r/bin/final-light/sig" 2>&1
TUI_CASES="sixel:drag-stream kitty:drag-stream kitty:drag-iso sixel:idle" "$here/tui-run.sh" "$r/tui-lto" 5 "final lto"
tools/headless-sway -- "$here/../startup/startup.sh" "$r/startup-lto" 10 "$r/bin/final-light/sig" "$r/bin/lto-light/sig"
for label in final lto; do
  for i in $(seq 30); do t=$(date +%s%N); "$r/bin/$label-light/sig" --version > /dev/null; echo $(( ($(date +%s%N) - t) / 1000 )); done > "$r/version-$label.txt"
done
step fmt cargo fmt --all -- --check
step clippy-workspace cargo clippy --workspace --exclude sighurt-engine-servo --exclude sighurt-engine-wpe --exclude sighurt-engine-netsurf --exclude sighurt-browser --exclude m0-coexist --exclude m1-mixed --exclude wpe-coexist --exclude tui-servo --exclude wpe-cpu --exclude wgpu-subsurface --all-targets -- -D warnings
step clippy-browser cargo clippy -p sighurt-browser -p sighurt-runtime -p sighurt-gui --no-default-features --features engine-demo,engine-wasm,chrome-line,render-wgpu --all-targets -- -D warnings
step test-workspace cargo test --workspace --exclude sighurt-engine-servo --exclude sighurt-engine-wpe --exclude sighurt-engine-netsurf --exclude sighurt-browser --exclude m0-coexist --exclude m1-mixed --exclude wpe-coexist --exclude tui-servo --exclude wpe-cpu --exclude wgpu-subsurface
step test-browser cargo test -p sighurt-browser -p sighurt-runtime -p sighurt-gui --no-default-features --features engine-demo,engine-wasm,chrome-line,render-wgpu
step headless apps/sighurt-browser/tests/headless.sh "$o/headless"
grep -c '^PASS' "$o/headless.log" | sed 's/^/headless PASS lines: /'
grep '^FAIL' "$o/headless.log" | head -20
echo "round5 done"
