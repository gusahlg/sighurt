#!/usr/bin/env bash
# Memory with N tabs open (the r4 perf lane), for several builds interleaved, in one private
# compositor on a private D-Bus session:
#
#   tools/heavy tools/headless-sway --renderer gles2 -- engines/sighurt-engine-wpe/tests/private-bus \
#     bench/r4/mem-tabs.sh OUT REPS "LABELS" "CASES"
#
# A LABEL is a build under $R4_BIN (default ~/sig-out/round-1129/perf/bin): LABEL-full/sig.
# A CASE is ENGINE:N[:MODE]: ENGINE servo (bench/workloads/research/long.html) or wpe
# (long.htm, routed to WebKit), or real (the URLs of $R4_REAL, one per line, routed to Servo),
# N tabs, each its own URL (a query string per tab) given on sig's command line, so every tab
# loads. MODE (default keep): keep (measured once all loaded), unload (then `tab.unload`, bound
# to F9: every tab but the first unloaded, measured again), close (then ctrl+w N-1 times from
# the last tab: one left, measured again), restore (a saved session of the N tabs: only the
# first loads; measured once).
# Measured after SETTLE seconds (default 12 + N/2): PSS and RSS of sig and of every process
# under it (WebKit's), sig's threads, by /proc. One line per measurement in OUT/runs.txt.
set -u
out=$(realpath -m "$1") reps=$2 labels=$3 cases=$4
here=$(cd "$(dirname "$0")" && pwd)
bench=$(cd "$here/.." && pwd)
bin=${R4_BIN:-$HOME/sig-out/round-1129/perf/bin}
mkdir -p "$out"
setpriv --pdeathsig TERM wtype -s 4200000 ' ' &
keyboard=$!
trap 'kill $keyboard 2>/dev/null' EXIT
sleep 0.5

measure() { # measure PID → "pss_kib=… rss_kib=… sig_pss_kib=… procs=… threads=…"
  python3 -I - "$1" <<'PY'
import os, sys
root = int(sys.argv[1])
children = {}
for p in os.listdir('/proc'):
    if p.isdigit():
        try:
            ppid = int(open(f'/proc/{p}/stat').read().rsplit(')', 1)[1].split()[1])
        except OSError:
            continue
        children.setdefault(ppid, []).append(int(p))
todo, seen = [root], []
while todo:
    p = todo.pop(); seen.append(p); todo += children.get(p, [])
def rollup(p):
    d = {}
    try:
        for line in open(f'/proc/{p}/smaps_rollup'):
            f = line.split()
            if len(f) >= 2 and f[0].endswith(':') and f[1].isdigit():
                d[f[0][:-1]] = int(f[1])
    except OSError:
        pass
    return d
r = {p: rollup(p) for p in seen}
threads = len(os.listdir(f'/proc/{root}/task'))
print(f"pss_kib={sum(x.get('Pss', 0) for x in r.values())} rss_kib={sum(x.get('Rss', 0) for x in r.values())} "
      f"sig_pss_kib={r[root].get('Pss', 0)} sig_rss_kib={r[root].get('Rss', 0)} procs={len(seen)} threads={threads}")
PY
}

for rep in $(seq "$reps"); do
  for c in $cases; do
    IFS=: read -r engine n mode <<< "$c"; mode=${mode:-keep}
    for label in $labels; do
      run=$out/$label-$engine-$n-$mode-$rep
      rm -rf "$run" && mkdir -p "$run/config/sighurt" "$run/state" "$run/cache" "$run/data"
      urls=()
      for i in $(seq "$n"); do
        case $engine in
          servo) urls+=("file://$bench/workloads/research/long.html?tab=$i") ;;
          wpe) urls+=("file://$bench/workloads/research/long.htm?tab=$i") ;;
          real) urls+=("$(sed -n "$(( (i - 1) % $(grep -c . "$R4_REAL") + 1 ))p" "$R4_REAL")") ;;
        esac
      done
      restore=false
      if [[ $mode == restore ]]; then
        restore=true
        mkdir -p -m 700 "$run/state/sighurt"
        { echo "version = 1"; echo "active = 0"
          for u in "${urls[@]}"; do
            e=servo; [[ $engine == wpe ]] && e=wpe
            printf '\n[[tabs]]\nzoom = 1.0\ncurrent = 0\n[[tabs.segments]]\nengine = "%s"\ncurrent = 0\nentries = ["%s"]\n' "$e" "$u"
          done; } > "$run/state/sighurt/session.toml"
        chmod 600 "$run/state/sighurt/session.toml"
        args=()
      else
        args=("${urls[@]}")
      fi
      cat > "$run/config/sighurt/config.toml" <<CONF
version = 1
[input]
keymap = "bindings"
[keys]
"ctrl-q" = "browser.quit"
"ctrl-w" = "tab.close"
"ctrl-9" = "tab.last"
"f9" = "tab.unload"
[session]
restore = $restore
[routing.wpe]
extensions = ["htm"]
CONF
      [[ $mode == unload ]] || sed -i '/"f9"/d' "$run/config/sighurt/config.toml"
      XDG_CONFIG_HOME=$run/config XDG_STATE_HOME=$run/state XDG_CACHE_HOME=$run/cache \
        XDG_DATA_HOME=$run/data HOME=$run RUST_LOG=error ${R4_ENV:-} "$bin/$label-full/sig" --gui "${args[@]}" \
        > "$run/sig.log" 2>&1 &
      pid=$!
      settle=${SETTLE:-$(( 12 + n / 2 ))}
      sleep "$settle"
      if ! kill -0 $pid 2>/dev/null; then echo "label=$label case=$c rep=$rep DIED" | tee -a "$out/runs.txt"; continue; fi
      echo "label=$label case=$c rep=$rep phase=loaded $(measure $pid)" | tee -a "$out/runs.txt"
      case $mode in
        unload) wtype -k F9; sleep 8; echo "label=$label case=$c rep=$rep phase=unloaded $(measure $pid)" | tee -a "$out/runs.txt" ;;
        close)
          wtype -M ctrl 9 -m ctrl; sleep 0.5
          for _ in $(seq $(( n - 1 ))); do wtype -M ctrl w -m ctrl; sleep 0.3; done
          sleep 8; echo "label=$label case=$c rep=$rep phase=closed $(measure $pid)" | tee -a "$out/runs.txt" ;;
      esac
      wtype -M ctrl q -m ctrl
      for _ in $(seq 200); do kill -0 $pid 2>/dev/null || break; sleep 0.05; done
      kill -9 $pid 2>/dev/null; wait $pid 2>/dev/null
      pkill -9 -f "$run" 2>/dev/null
    done
  done
done
