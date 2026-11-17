#!/usr/bin/env bash
# The ignored timing tests of the crates that do the per-frame and per-start work, in the same
# release profile as bench/r3/build.sh, under one heavy-lock hold:
#   tools/heavy bench/r3/micro.sh OUT [REPS]
# Each test runs REPS times (default 3); every run's output goes to OUT/<name>.txt.
# SIG_TUI_FRAMES (default ~/sig-out/r3-perf/frames) holds the real page frames for encode_cost.
set -u
out=$(realpath -m "$1") reps=${2:-3}
mkdir -p "$out"
cfg=(--config 'profile.release.debug="line-tables-only"' --config 'profile.release.package."*".debug=false')
export SIG_TUI_FRAMES=${SIG_TUI_FRAMES:-$HOME/sig-out/r3-perf/frames}
t() { # t NAME CARGO-ARGS... -- TEST-ARGS...
  local name=$1; shift
  for r in $(seq "$reps"); do
    echo "== $name $r" >> "$out/$name.txt"
    cargo test --release "${cfg[@]}" "$@" --nocapture --test-threads 1 >> "$out/$name.txt" 2>&1 \
      || echo "FAILED $name $r" | tee -a "$out/$name.txt"
  done
}
t encode_cost -p sighurt-tui --test encode_cost -- encode_cost --ignored
t output_cost -p sighurt-tui --lib -- output_cost --ignored
t kitty_timing -p sighurt-tui --lib -- graphics_path_timing --ignored
t textmode_layout -p sighurt-tui --lib -- a_truncated_document_says_so_and_a_big_one_is_fast
t chrome_frame_cost -p sighurt-ui --test paint -- frame_cost --ignored
t history -p sighurt-runtime --lib -- measure_ --ignored
t runtime_costs -p sighurt-runtime --test costs -- --ignored
t wasm_text_costs -p sighurt-engine-wasm --lib -- text_costs --ignored
t gui_snapshot_cost -p sighurt-gui --lib -- snapshot_cost --ignored
