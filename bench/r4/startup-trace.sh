#!/usr/bin/env bash
# Where the window's startup goes: `sig demo://pattern` under strace (timestamps of exec, the
# dynamic loader's last library, the configuration read, fontconfig, Servo's first thread, the
# Wayland connection, the first chrome frame), REPS runs per build, in a private compositor:
#
#   tools/heavy tools/headless-sway --renderer gles2 -- bench/r4/startup-trace.sh OUT REPS SIG...
#
# strace slows system calls, so the phases are read as shares of each traced run, and the
# untraced totals come from bench/startup/startup.sh. One summary line per run in OUT/runs.txt.
set -u
out=$(realpath -m "$1") reps=$2; shift 2
mkdir -p "$out"
setpriv --pdeathsig TERM wtype -s 4200000 ' ' &
keyboard=$!
trap 'kill $keyboard 2>/dev/null' EXIT
sleep 0.5
for rep in $(seq "$reps"); do
  for sig in "$@"; do
    name=$(basename "$(dirname "$sig")")
    run=$out/$name-$rep
    rm -rf "$run" && mkdir -p "$run/config/sighurt" "$run/state" "$run/cache" "$run/data"
    printf 'version = 1\n[engines]\ndefault = "demo"\n[routing.demo]\nschemes = ["demo"]\n[session]\nrestore = false\n[keys]\n"ctrl-q" = "browser.quit"\n' > "$run/config/sighurt/config.toml"
    XDG_CONFIG_HOME=$run/config XDG_STATE_HOME=$run/state XDG_CACHE_HOME=$run/cache XDG_DATA_HOME=$run/data \
      HOME=$run SIG_DIAG=1 RUST_LOG=error strace -f -ttt -s 120 -o "$run/trace" \
      -e trace=execve,openat,connect,clone,clone3,sendmsg,write "$sig" --gui demo://pattern > "$run/sig.log" 2>&1 &
    pid=$!
    for _ in $(seq 300); do grep -q ' frame engine=demo' "$run/sig.log" && break; sleep 0.05; done
    sleep 0.5
    wtype -M ctrl q -m ctrl
    for _ in $(seq 200); do kill -0 $pid 2>/dev/null || break; sleep 0.05; done
    kill -9 $pid 2>/dev/null; wait $pid 2>/dev/null
    python3 -I - "$run/trace" "$run/sig.log" "$name" "$rep" >> "$out/runs.txt" <<'PY'
import re, sys
trace, log, name, rep = sys.argv[1:]
lines = [l.split(None, 2) for l in open(trace, errors='replace')]
lines = [(int(p), float(t), rest) for p, t, rest in lines if p.isdigit()]
t0 = next(t for p, t, r in lines if r.startswith('execve('))
main = lines[0][0]
def first(pred):
    for p, t, r in lines:
        if pred(p, r):
            return (t - t0) * 1e3
    return float('nan')
def last(pred):
    v = float('nan')
    for p, t, r in lines:
        if pred(p, r):
            v = (t - t0) * 1e3
    return v
ev = {}
# The loader opens libraries before the program's first own open of anything else.
so_end = first(lambda p, r: p == main and r.startswith('openat(') and '.so' not in r and '/etc/ld.so' not in r and '/proc/' not in r and 'glibc-hwcaps' not in r)
ev['loader_done'] = so_end
ev['config_read'] = first(lambda p, r: r.startswith('openat(') and 'config.toml' in r)
ev['first_thread'] = first(lambda p, r: p == main and r.startswith(('clone(', 'clone3(')))
ev['fontconfig_first'] = first(lambda p, r: r.startswith('openat(') and 'fontconfig' in r)
ev['fontconfig_last'] = last(lambda p, r: r.startswith('openat(') and ('fontconfig' in r or '.ttf' in r or '.otf' in r))
ev['wayland_connect'] = first(lambda p, r: r.startswith('connect(') and 'wayland' in r)
ev['first_sendmsg'] = first(lambda p, r: p == main and r.startswith('sendmsg('))
threads = len({p for p, t, r in lines})
ev['first_chrome'] = first(lambda p, r: r.startswith('write(2,') and ' chrome surface=' in r)
ev['first_page_frame'] = first(lambda p, r: r.startswith('write(2,') and ' frame engine=demo' in r)
print(f"build={name} rep={rep} " + ' '.join(f"{k}={v:.1f}" for k, v in ev.items()) + f" processes_threads={threads}")
PY
  done
done
cat "$out/runs.txt"
