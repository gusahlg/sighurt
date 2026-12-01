#!/usr/bin/env bash
# Stress tests of `sig` with its default engines (Servo, WPE WebKit, Wasm), in a private headless
# sway with the GLES2 renderer (the GPU), on a D-Bus session of their own
# (engines/sighurt-engine-wpe/tests/private-bus): never on the desktop, since they type and click.
# Local pages only (a web server, `serve.py`, serves `tests/pages`; Servo's pages are on
# 127.0.0.1, WPE WebKit's on localhost, which `[routing.wpe] hosts` gives it). Each scenario does
# many of one thing quickly, to find what a few of them don't: a crash, a hang, a panic, and
# descriptors, threads, memory or WebKit processes that only grow. Builds `sig` (default
# features) with tools/cargo (Servo builds here only when the desktop is free: `tools/heavy`
# refuses it otherwise; then run it on louise-pc through tools/remote), then runs each scenario in
# its own compositor, sig, configuration, session and profile.
#
# Every scenario (except `quit`, which starts sig 20 times) ends with the same checks: sig is
# still running (else FAIL, with the tail of its log); ctrl-q makes it exit within 15 s with no
# crash signal; the descriptors and threads at the end, compared with the sample taken after the
# warm-up, grew by no more than 50 and 30 (both numbers printed); the log holds no "panicked".
# The resident set (first, max, last) is INFO. The samples are in OUT/<scenario>/samples.tsv
# (label iter seconds rss_kib hwm_kib fds threads tabs wpe_processes).
#
#   apps/sighurt-browser/tests/stress.sh OUT                  build, then every scenario
#   apps/sighurt-browser/tests/stress.sh --no-build OUT       with what is in target/
#   apps/sighurt-browser/tests/stress.sh OUT tabs resize      only these scenarios
#
# Scenarios:
#   tabs      300 times: ctrl-t and a local page, Servo's and WPE's alternately; every 10th time
#             three tabs are closed with ctrl-w and two brought back with tab.reopen; never more
#             than 12 tabs (the oldest are closed past that); sampled every 50
#   navigate  200 navigations in one tab among a Servo page, a second Servo page and a WPE page,
#             only some waiting for the load; every 20th, 10 times back and 10 times forward; at
#             the end a typed page must commit within 15 s
#   switch    page.switch-engine 100 times, 0.5 s apart, on a local page (it goes between Servo
#             and WPE each time); at the end the tab must be quiet and a typed page must commit
#             within 15 s
#   resize    200 changes of the output's size and scale in quick succession (swaymsg output
#             HEADLESS-1 resolution WxH scale S) with a WebGL page in Servo and one in WPE in two
#             tabs, switching tabs every third time; afterwards at scale 1 the shown view's buffer
#             is its size
#   reload    100 rewrites of config.toml 0.1 s apart (the tab colour and [input] scroll-speed
#             alternate) while pages load, reloading with F5 every 10th; afterwards a typed page
#             must commit within 15 s
#   quit      20 times: sig with three tabs loading (a Servo page whose image never comes, the same
#             page in WPE, and a slow one), ctrl-q 0.2 to 2 s after its window appears; each must
#             exit within 15 s without a crash signal and leave no WebKit process behind
#
# Exits with the number of failed checks.
set -u
repo=$(cd "$(dirname "$0")/../../.." && pwd)
cd "$repo"
tdir=$(realpath -m "${CARGO_TARGET_DIR:-target}")

if [[ ${1:-} != --inside ]]; then
  build=1
  [[ ${1:-} == --no-build ]] && { build=0; shift; }
  out=$(realpath -m "${1:?usage: stress.sh [--no-build] OUT [SCENARIO ...]}")
  shift
  scenarios=("$@")
  [[ ${#scenarios[@]} == 0 ]] && scenarios=(tabs navigate switch resize reload quit)
  mkdir -p "$out"
  link="ln -f $(printf '%q' "$tdir/debug/sig") $(printf '%q' "$tdir/debug/sig-stress-e2e")"
  if [[ $build == 1 ]]; then
    SIG_WHAT="servo build: sig (default features) for stress.sh" tools/heavy bash -c \
      "cargo build -p sighurt-browser --bins && $link" || exit 1
  else
    $link || exit 1
  fi
  failed=0
  for scenario in "${scenarios[@]}"; do
    tools/heavy tools/headless-sway --renderer gles2 -- engines/sighurt-engine-wpe/tests/private-bus \
      "$0" --inside "$out/$scenario" "$scenario"
    failed=$((failed + $?))
  done
  echo "stress.sh: $failed failed check(s); samples and logs in $out"
  exit $failed
fi

# ── Inside the private compositor ─────────────────────────────────────────────────────────
out=$2 scenario=$3
[[ -n ${WAYLAND_DISPLAY:-} && $XDG_RUNTIME_DIR == /tmp/sighl.* ]] || {
  echo "stress.sh: run me through tools/headless-sway" >&2
  exit 2
}
rm -rf "$out"
mkdir -p "$out/config/sighurt" "$out/state" "$out/data" "$out/cache" "$out/downloads" "$out/guests"
export XDG_CONFIG_HOME=$out/config XDG_STATE_HOME=$out/state XDG_DATA_HOME=$out/data
export XDG_CACHE_HOME=$out/cache XDG_DOWNLOAD_DIR=$out/downloads
export SIG_DIAG=1 RUST_LOG=${RUST_LOG:-warn}
sig=$tdir/debug/sig-stress-e2e
probe=apps/sighurt-browser/tests/probe.py
session=$out/state/sighurt/session.toml
mark=$out
python3 apps/sighurt-browser/tests/serve.py apps/sighurt-browser/tests/pages "$out/guests" "$out/port" \
  "$out/server.log" &
server_pid=$!
for _ in $(seq 50); do [[ -s $out/port ]] && break; sleep 0.1; done
base=http://127.0.0.1:$(cat "$out/port")
lh=http://localhost:$(cat "$out/port")
# The configuration: keys for what the scenarios do; @SPEED@ and @COLORS@ are filled in by
# `make_config` (the `reload` scenario rewrites them).
template=$out/config.template
cat > "$template" <<CONF
version = 1
[downloads]
directory = "$out/downloads"
[routing.wpe]
hosts = ["localhost"]
[input]
@SPEED@
keymap = "bindings"
[keys]
"ctrl-t" = "tab.new"
"ctrl-w" = "tab.close"
"ctrl-l" = "location.focus"
"alt-u" = "tab.reopen"
"alt-s" = "page.switch-engine"
"alt-1" = "tab.select 1"
"alt-2" = "tab.select 2"
"f5" = "page.reload"
"alt-left" = "page.back"
"alt-right" = "page.forward"
"ctrl-q" = "browser.quit"
@COLORS@
CONF
# make_config N: the template with settings that depend on N, written to config.toml at once (a
# rename, so sig never reads half a file).
make_config() {
  local speed=1 color='#7c3aed'
  [[ $(($1 % 2)) == 0 ]] && { speed=2; color='#059669'; }
  sed -e "s/^@SPEED@\$/scroll-speed = $speed/" \
    -e "s/^@COLORS@\$/[ui.colors]\ntab = \"$color\"/" "$template" > "$out/config/sighurt/config.toml.new"
  mv "$out/config/sighurt/config.toml.new" "$out/config/sighurt/config.toml"
}
make_config 1

failures=0
check() {
  if [[ $2 == 0* ]]; then echo "PASS $scenario: $1 (${2:2})"; else
    echo "FAIL $scenario: $1 (${2:2})"; failures=$((failures + 1)); fi
}
answer() { if [[ $1 == 0 ]]; then echo "0 $2"; else echo "1 $2"; fi; }
info() { echo "INFO $scenario: $*"; }
step() { echo "[$(date +%T.%3N)] $*" >> "$out/steps.log"; }
shot() { sleep "${2:-0.5}"; grim "$out/$1.png"; step "screenshot $1"; }
ms() { date +%s%3N; }

# An input device that stays plugged in (each wtype command plugs in its own).
setpriv --pdeathsig TERM wtype -s 3600000 ' ' &
keyboard=$!
trap 'kill "$keyboard" "$server_pid" ${sig_pid:-} 2>/dev/null' EXIT
key() { wtype "$@"; sleep 0.25; }
# quick KEY...: a key press without the pause.
quick() { wtype "$@"; sleep 0.05; }
wait_sig() {
  local i
  for ((i = 0; i < 150; i++)); do
    kill -0 "$sig_pid" 2>/dev/null || break
    sleep 0.1
  done
  if kill -0 "$sig_pid" 2>/dev/null; then
    kill -9 "$sig_pid" 2>/dev/null
    wait "$sig_pid" 2>/dev/null
    return 124
  fi
  wait "$sig_pid"
}
open() { key -M ctrl l -m ctrl; key "$1"; key -k Return; }
# fast_open ADDRESS: the address line and the address with short pauses.
fast_open() { wtype -M ctrl l -m ctrl; sleep 0.1; wtype "$1" -k Return; sleep 0.1; }

sig_pid=
start_sig() {
  SIG_E2E_MARK=$mark "$sig" --diagnostics "$out/diag.json" "$@" >> "$out/sig.log" 2>&1 &
  sig_pid=$!
  sleep 2
}
alive() { kill -0 "$sig_pid" 2>/dev/null; }
until_ok() {
  local end=$((SECONDS + $1)) reply
  shift
  while :; do
    reply=$(python3 "$probe" "$@" 2>&1 | head -1)
    [[ $reply == 0* || $SECONDS -ge $end ]] && break
    sleep 0.25
  done
  echo "$reply"
}
sess() { until_ok "$1" session "$session" "$2"; }
dg() { until_ok "$1" diag "$sig_pid" "$out/diag.json" "$2"; }
value() { local r; r=$(python3 "$probe" diag "$sig_pid" "$out/diag.json" "True, $1" 2>&1 | head -1); echo "${r:2}"; }
descendants() { local child; for child in $(pgrep -P "$1"); do echo "$child"; descendants "$child"; done; }
wpe_procs() {
  local p n=0
  for p in $(descendants "$sig_pid"); do
    [[ $(cat "/proc/$p/comm" 2>/dev/null) == WPE* ]] && n=$((n + 1))
  done
  echo "$n"
}
leaked() {
  local p pid comm
  for p in /proc/[0-9]*; do
    pid=${p#/proc/}
    [[ $pid == $$ || $pid == "$BASHPID" ]] && continue
    comm=$(cat "$p/comm" 2>/dev/null) || continue
    if [[ $comm == WPE* ]] || grep -qaF "SIG_E2E_MARK=$mark" "$p/environ" 2>/dev/null; then
      echo "$pid:$comm"
    fi
  done
}
kill_leaked() { local x; for x in $(leaked); do kill -9 "${x%%:*}" 2>/dev/null; done; }

# The samples: one line each in samples.tsv.
samples=$out/samples.tsv
printf 'label\titer\tseconds\trss_kib\thwm_kib\tfds\tthreads\ttabs\twpe_processes\n' > "$samples"
started=$SECONDS
# sample LABEL ITER: sig's resident set, peak, descriptors, threads, tabs and WebKit processes.
sample() {
  local status=/proc/$sig_pid/status rss=0 hwm=0 fds=0 threads=0 tabs
  if [[ -r $status ]]; then
    read -r rss hwm <<< "$(awk '/^VmRSS/{r=$2} /^VmHWM/{h=$2} END{print r+0, h+0}' "$status")"
    fds=$(ls "/proc/$sig_pid/fd" 2>/dev/null | wc -l)
    threads=$(awk '/^Threads/{print $2}' "$status")
  fi
  tabs=$(value "len(tabs)")
  [[ $tabs =~ ^[0-9]+$ ]] || tabs=-1
  printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$1" "$2" "$((SECONDS - started))" "$rss" "$hwm" \
    "$fds" "$threads" "$tabs" "$(wpe_procs)" >> "$samples"
  step "sample $1 $2: rss $rss kB, $fds fds, $threads threads, $tabs tabs"
}

finish() {
  kill "$keyboard" "$server_pid" 2>/dev/null
  wait "$keyboard" "$server_pid" 2>/dev/null
  grep -q 'panicked' "$out/sig.log" && check "no panic" "1 see sig.log"
  cp "${SIG_SWAY_LOG:-/dev/null}" "$out/sway.log" 2>/dev/null
  exit $failures
}
# column LABEL FIELD: that field of the row of samples.tsv with that label (the last such row).
column() { awk -F'\t' -v l="$1" -v f="$2" '$1 == l {v = $f} END {print v}' "$samples"; }

# end_checks: the checks every scenario but `quit` ends with. The scenario has taken the `warm`
# sample (after its warm-up) and keeps sig running; this takes the `end` sample and quits sig.
end_checks() {
  local code warm_fds end_fds warm_th end_th
  if ! alive; then
    check "sig is still running at the end" "1 gone; last lines of its log: $(tail -50 "$out/sig.log" | tr '\n' '|')"
    tail -50 "$out/sig.log"
    return
  fi
  check "sig is still running at the end" "0 pid $sig_pid"
  sample end -
  key -M ctrl q -m ctrl
  wait_sig; code=$?
  check "ctrl-q exits within 15 s without a crash signal" "$(answer "$([[ $code == 0 ]]; echo $?)" "exit code $code")"
  warm_fds=$(column warm 6) end_fds=$(column end 6) warm_th=$(column warm 7) end_th=$(column end 7)
  if [[ -z $warm_fds ]]; then
    check "descriptors and threads after the warm-up" "1 no warm sample"
  else
    check "descriptors grew by at most 50 since the warm-up" \
      "$(answer "$([[ $((end_fds - warm_fds)) -le 50 ]]; echo $?)" "warm-up $warm_fds, end $end_fds, growth $((end_fds - warm_fds))")"
    check "threads grew by at most 30 since the warm-up" \
      "$(answer "$([[ $((end_th - warm_th)) -le 30 ]]; echo $?)" "warm-up $warm_th, end $end_th, growth $((end_th - warm_th))")"
  fi
  awk -F'\t' -v s="$scenario" 'NR > 1 && $4 > 0 {if (!f) f = $4; if ($4 > m) m = $4; l = $4}
    END {print "INFO " s ": VmRSS kB: first " f ", max " m ", last " l}' "$samples"
  sleep 2
  local left
  left=$(leaked | tr '\n' ' ')
  check "no process of the run is left after sig exits" "$(answer "$([[ -z $left ]]; echo $?)" "left: ${left:-none}")"
  kill_leaked
}
check "the compositor renders with the GPU" "$(answer "$([[ $SIG_SWAY_RENDERER == gles2 ]]; echo $?)" "sway's renderer: $SIG_SWAY_RENDERER")"

# commits PAGE: a typed page commits within 15 s.
commits() {
  open "$1"
  check "a typed page still commits (${1#*//})" "$(sess 15 "url(1).split('#')[0]=='$1', url(1)")"
}

case $scenario in
tabs)
  step "300 new tabs, Servo and WPE pages alternately"
  start_sig "$base/second.html"
  dg 10 "len(tabs)==1, len(tabs)" > /dev/null
  sample start 0
  tabs_n=1
  for i in $(seq 300); do
    alive || break
    key -M ctrl t -m ctrl
    if [[ $((i % 2)) == 1 ]]; then key "$base/second.html?i=$i"; else key "$lh/second.html?i=$i"; fi
    key -k Return
    tabs_n=$((tabs_n + 1))
    if [[ $tabs_n -ge 12 ]]; then
      # The oldest tabs go: tab 1 is selected and closed, each time the next one is first.
      for _ in 1 2 3 4; do key -M alt 1 -m alt; key -M ctrl w -m ctrl; tabs_n=$((tabs_n - 1)); done
    fi
    if [[ $((i % 10)) == 0 ]]; then
      for _ in 1 2 3; do key -M ctrl w -m ctrl; tabs_n=$((tabs_n - 1)); done
      for _ in 1 2; do key -M alt u -m alt; tabs_n=$((tabs_n + 1)); done
    fi
    if [[ $((i % 50)) == 0 ]]; then
      sleep 1
      n=$(value "len(tabs)")
      [[ $n =~ ^[0-9]+$ ]] && tabs_n=$n
      [[ $i == 50 ]] && sample warm "$i" || sample "i$i" "$i"
      [[ $tabs_n -gt 13 ]] && check "at most about 12 tabs are open" "1 $tabs_n tabs"
    fi
  done
  check "all 300 rounds ran" "$(answer "$(alive; echo $?)" "sig $(alive && echo running || echo gone)")"
  end_checks
  ;;
navigate)
  step "200 navigations in one tab"
  start_sig "$base/second.html"
  sess 20 "url(1)=='$base/second.html', url(1)" > /dev/null
  sample start 0
  for i in $(seq 200); do
    alive || break
    case $((i % 3)) in
    0) fast_open "$base/second.html?n=$i" ;;
    1) fast_open "$base/history.html?n=$i" ;;
    2) fast_open "$lh/second.html?n=$i" ;;
    esac
    # Some navigations are given the time to load, most are not.
    [[ $((i % 4)) == 0 ]] && sleep 1
    if [[ $((i % 20)) == 0 ]]; then
      for _ in $(seq 10); do quick -M alt -k Left -m alt; sleep 0.1; done
      for _ in $(seq 10); do quick -M alt -k Right -m alt; sleep 0.1; done
    fi
    if [[ $((i % 50)) == 0 ]]; then
      sleep 1
      [[ $i == 50 ]] && sample warm "$i" || sample "i$i" "$i"
    fi
  done
  alive && commits "$base/second.html"
  end_checks
  ;;
switch)
  step "page.switch-engine 100 times"
  start_sig "$base/second.html"
  sess 20 "url(1)=='$base/second.html', url(1)" > /dev/null
  sample start 0
  for i in $(seq 100); do
    alive || break
    key -M alt s -m alt
    sleep 0.25
    [[ $i == 20 ]] && sample warm "$i"
  done
  sleep 2
  alive && check "after 100 switches the tab has its page and no error" \
    "$(dg 15 "not tabs[0]['loading'] and not tabs[0]['error'], tabs[0]")"
  alive && commits "$base/history.html"
  end_checks
  ;;
resize)
  step "200 changes of the output's size and scale, two tabs"
  start_sig "$base/animated.html" "$lh/wpe.html"
  sess 30 "len(s['tabs'])==2, len(s['tabs'])" > /dev/null
  sample start 0
  sizes=(1280x800 1000x700 1400x900 900x600 1280x720 1100x800)
  scales=(1 1.25 1.5 2 1 1.5)
  for i in $(seq 200); do
    alive || break
    j=$((i % 6))
    swaymsg -q output HEADLESS-1 resolution "${sizes[$j]}" scale "${scales[$(((i / 6 + j) % 6))]}"
    sleep 0.15
    [[ $((i % 3)) == 0 ]] && { quick -M alt "$((1 + (i / 3) % 2))" -m alt; sleep 0.1; }
    if [[ $((i % 50)) == 0 ]]; then
      [[ $i == 50 ]] && sample warm "$i" || sample "i$i" "$i"
    fi
  done
  swaymsg -q output HEADLESS-1 resolution 1280x800 scale 1
  sleep 2
  alive && check "afterwards at scale 1 the shown view's buffer is its size" \
    "$(dg 10 "shown is not None and shown['scale']==120 and shown['buffer_width']==shown['width'] and shown['buffer_height']==shown['height'], shown and (shown['width'], shown['height'], shown['buffer_width'], shown['buffer_height'], shown['scale'])")"
  alive && check "and neither tab has an error" "$(dg 5 "not any(x['error'] for x in tabs), tabs")"
  end_checks
  ;;
reload)
  step "100 rewrites of the configuration while pages load"
  start_sig "$base/loading.html" "$lh/loading.html" "$base/slow.html?s=3"
  sess 30 "len(s['tabs'])==3, len(s['tabs'])" > /dev/null
  sample start 0
  for i in $(seq 100); do
    alive || break
    make_config "$i"
    sleep 0.1
    # A reload keeps the pages loading; sig takes F5 only while its window has the keyboard.
    [[ $((i % 10)) == 0 ]] && quick -k F5
    [[ $i == 20 ]] && sample warm "$i"
  done
  sleep 1
  alive && check "the last configuration was valid: no error in the status line" \
    "$(dg 10 "d['status']!='error', d['status']")"
  alive && commits "$base/second.html"
  end_checks
  ;;
quit)
  step "20 starts, ctrl-q soon after the window appears"
  delays=(0.2 0.5 1 2 0.3 0.8 1.5 0.2 0.6 1.2 2 0.4 0.9 0.2 1.8 0.3 0.7 1.1 0.5 1.6)
  printf 'iter\tdelay_s\texit_code\tquit_ms\twebkit_left\n' > "$out/quit.tsv"
  for i in $(seq 20); do
    delay=${delays[$((i - 1))]}
    rm -f "$session"
    SIG_E2E_MARK=$mark "$sig" --diagnostics "$out/diag.json" "$base/loading.html" "$lh/loading.html" \
      "$base/slow.html?s=3" >> "$out/sig.log" 2>&1 &
    sig_pid=$!
    # The window first: a key sent before sig has a window to give it the keyboard is lost.
    for _ in $(seq 100); do
      swaymsg -t get_tree 2>/dev/null | grep -q '"app_id": "sighurt"' && break
      kill -0 "$sig_pid" 2>/dev/null || break
      sleep 0.1
    done
    sleep "$delay"
    t0=$(ms)
    key -M ctrl q -m ctrl
    wait_sig; code=$?
    quit_ms=$(($(ms) - t0))
    left=""
    for _ in $(seq 50); do
      left=$(leaked | tr '\n' ' ')
      [[ -z $left ]] && break
      sleep 0.1
    done
    printf '%s\t%s\t%s\t%s\t%s\n' "$i" "$delay" "$code" "$quit_ms" "$(wc -w <<< "$left")" >> "$out/quit.tsv"
    info "start $i, ctrl-q after $delay s: exit $code in $quit_ms ms, left: ${left:-none}"
    check "start $i: ctrl-q after $delay s exits within 15 s with no crash signal" "$(answer "$([[ $code == 0 ]]; echo $?)" "exit code $code")"
    check "start $i: no process is left behind" "$(answer "$([[ -z $left ]]; echo $?)" "left: ${left:-none}")"
    kill_leaked
  done
  cp "$out/quit.tsv" "$samples"
  ;;
*)
  echo "stress.sh: no scenario $scenario" >&2
  exit 2
  ;;
esac
finish
