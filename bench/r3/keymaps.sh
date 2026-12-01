#!/usr/bin/env bash
# What new keyboards cost the window: `sig` (LABEL-light, demo://pattern) in a private
# compositor while `wtype` types one letter 20 times, each call a new virtual keyboard and so a
# new wl_keyboard.keymap; sig's CPU time over those 20 calls, per label, REPS runs interleaved:
#   tools/heavy tools/headless-sway -- bench/r3/keymaps.sh OUT REPS "LABELS"
set -u
# sig's crash supervisor off: this script samples and signals the pid it starts (docs/rewrite/recover-2026-11-29.md)
export SIG_NO_RESTART=1
out=$(realpath -m "$1") reps=$2 labels=$3
bin=${R3_BIN:-$HOME/sig-out/r3-perf/bin}
mkdir -p "$out"
hz=$(getconf CLK_TCK)
for r in $(seq "$reps"); do
  for label in $labels; do
    run=$out/$label-$r
    rm -rf "$run" && mkdir -p "$run/config/sighurt"
    printf 'version = 1\n[input]\nkeymap = "bindings"\n[keys]\n"ctrl-q" = "browser.quit"\n[routing.demo]\nschemes = ["demo"]\n[session]\nrestore = false\n' > "$run/config/sighurt/config.toml"
    XDG_CONFIG_HOME=$run/config XDG_STATE_HOME=$run/state XDG_CACHE_HOME=$run/cache XDG_DATA_HOME=$run/data \
      "$bin/$label-light/sig" demo://pattern > "$run/sig.log" 2>&1 &
    pid=$!
    sleep 2
    t0=$(awk '{print $14 + $15}' "/proc/$pid/stat")
    for i in $(seq 20); do wtype x; sleep 0.1; done
    sleep 0.5
    t1=$(awk '{print $14 + $15}' "/proc/$pid/stat")
    echo "$label $r cpu_ms_per_keyboard=$(( (t1 - t0) * 1000 / hz / 20 ))" | tee -a "$out/runs.txt"
    kill $pid; wait $pid 2>/dev/null
  done
done
