#!/usr/bin/env bash
# Page loads of real sites in Servo, a first visit and a restart, for configuration variants of one
# build, interleaved, in a private compositor on a private D-Bus session:
#
#   tools/heavy tools/headless-sway --renderer gles2 -- engines/sighurt-engine-wpe/tests/private-bus \
#     bench/r4/pageload.sh OUT REPS LABEL "VARIANTS" URLFILE
#
# VARIANTS from: plain (the defaults), disk (Servo's HTTP disk cache on, in the run's profile:
# `network_http_disk_cache`), precache (`gfx_precache_shaders`), noboost (`perf_thread_boost_enabled`
# false). For each URL: fresh XDG directories, `sig URL` until its `loaded` line (or 40 s), quit;
# then `sig URL` again on the same directories (the restart). Records exec → the page's first frame
# and → `loaded` (SIG_DIAG lines) for both runs, and the bytes in the profile afterwards.
set -u
out=$(realpath -m "$1") reps=$2 label=$3 variants=$4 urls=$(realpath "$5")
bin=${R4_BIN:-$HOME/sig-out/round-1129/perf/bin}
mkdir -p "$out"
setpriv --pdeathsig TERM wtype -s 4200000 ' ' &
keyboard=$!
trap 'kill $keyboard 2>/dev/null' EXIT
sleep 0.5
once() { # once RUN URL PASS VARIANT
  local run=$1 url=$2 pass=$3 variant=$4 log=$1/sig-$3.log
  XDG_CONFIG_HOME=$run/config XDG_STATE_HOME=$run/state XDG_CACHE_HOME=$run/cache XDG_DATA_HOME=$run/data \
    HOME=$run SIG_DIAG=1 RUST_LOG=error python3 -I -c 'import os, sys, time
sys.stderr.write("sig-diag t=%.6f exec\n" % time.monotonic()); sys.stderr.flush()
os.execv(sys.argv[1], sys.argv[1:])' "$bin/$label-full/sig" --gui "$url" > "$log" 2>&1 &
  local pid=$!
  for _ in $(seq 400); do grep -q ' loaded engine=servo' "$log" && break; kill -0 $pid 2>/dev/null || break; sleep 0.1; done
  sleep 1
  wtype -M ctrl q -m ctrl
  for _ in $(seq 200); do kill -0 $pid 2>/dev/null || break; sleep 0.05; done
  kill -9 $pid 2>/dev/null; wait $pid 2>/dev/null
  python3 -I - "$log" <<'PY'
import re, sys
t = {}
for line in open(sys.argv[1], errors='replace'):
    m = re.match(r'sig-diag t=([\d.]+) (\S+)(.*)', line)
    if m:
        kind = m[2]
        if kind == 'frame' and 'engine=servo' in m[3]:
            kind = 'servo_frame'
        t.setdefault(kind, float(m[1]))
ms = lambda k: f"{(t[k] - t['exec']) * 1e3:.0f}" if k in t and 'exec' in t else 'nan'
print(f"first_frame_ms={ms('servo_frame')} loaded_ms={ms('loaded')}", end='')
PY
}
for rep in $(seq "$reps"); do
  n=0
  while read -r url <&3; do
    n=$((n + 1))
    for variant in $variants; do
      run=$out/$variant-$n-$rep
      rm -rf "$run" && mkdir -p "$run/config/sighurt" "$run/state" "$run/cache" "$run/data"
      { printf 'version = 1\n[input]\nkeymap = "bindings"\n[keys]\n"ctrl-q" = "browser.quit"\n[session]\nrestore = false\n'
        case $variant in
          disk) printf '[engines.servo.preferences]\nnetwork_http_disk_cache = "%s/http-cache.sqlite3"\n' "$run" ;;
          precache) printf '[engines.servo.preferences]\ngfx_precache_shaders = true\n' ;;
          noboost) printf '[engines.servo.preferences]\nperf_thread_boost_enabled = false\n' ;;
        esac; } > "$run/config/sighurt/config.toml"
      a=$(once "$run" "$url" first "$variant"); b=$(once "$run" "$url" restart "$variant")
      echo "variant=$variant page=$n rep=$rep $(sed 's/\([a-z_]*=\)/first_\1/g' <<< "$a") $(sed 's/\([a-z_]*=\)/restart_\1/g' <<< "$b") cache_bytes=$(du -sb "$run/http-cache.sqlite3" 2>/dev/null | cut -f1)" | tee -a "$out/runs.txt"
    done
  done 3< "$urls"
done
