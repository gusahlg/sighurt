#!/usr/bin/env bash
# Loads real public sites in `sig`, once with Servo and once with WPE WebKit, in the window
# frontend in a private headless sway with the GLES2 renderer (the GPU), on a D-Bus session of
# their own (engines/sighurt-engine-wpe/tests/private-bus): never on the desktop, since it types
# and clicks. It looks for what a real page does to sig that the local test pages don't: a crash,
# a hang, a failed view, memory, descriptors, threads or WebKit processes that only grow. It needs
# the network, and a loaded page is not asserted on beyond "it committed"; a site that doesn't
# load (no network, a block, a timeout) is INFO, never FAIL. Builds `sig` (default features) and
# the virtual-pointer helper with tools/cargo (Servo builds here only when the desktop is free:
# `tools/heavy` refuses it otherwise; then run it on louise-pc through tools/remote), then runs
# one pass per engine inside `tools/headless-sway --renderer gles2`.
#
# Rules the run keeps: it never logs in, never types into a page, never submits a form and never
# posts anything. The only input a page gets is the keys that scroll (page.send-key pagedown, end
# and home, through bound keys), clicks at three fixed points of the page area, to follow a link,
# and back. Enter goes to the address line only. Cookies and storage are ephemeral, and visits
# are not remembered.
#
# Per engine (GUI pass), ONE sig process serves the whole list, started on its home page; Servo
# gets each address typed into the tab, WPE through `:page.open-in wpe ADDRESS` (the same
# mechanism engines.sh's `wpe` scenario uses; no routing is configured). For each site:
#   1. the address is opened in the one tab; the load is the time until the session file shows
#      the tab committed on an http(s) address in that engine (at most 30 s);
#   2. scroll: three page downs, End, Home;
#   3. link: clicks at three fixed points, each followed by 3 s; if the tab's address changed it
#      is "link followed", and page.back (alt-left) must return to the first address within 15 s;
#   4. health: sig alive, VmRSS, open descriptors, threads, WebKit's processes among sig's
#      descendants, and what the diagnostics say of the tab and the engines (view_state);
#   5. hang detection: sig://home must commit within 15 s, or the site is a HANG: sig is killed
#      and started again;
#   6. a sig that died is a CRASH (the last 50 lines of its log are kept and printed) and is
#      started again. Extra tabs a page opened are closed.
# At the end the tab is closed with ctrl-q, sig must exit within 15 s, and 5 s later no process
# of the run may be left (WPEWebProcess, WPENetworkProcess, or anything that inherited the run's
# marker variable SIG_E2E_MARK).
#
# Then, with no window involved, the terminal frontend's `sig --dump ADDRESS --engine ENGINE
# --timeout 50` for every site, under `timeout -k 5 60`: exit 0 is OK, 124 or 137 (killed) a HANG,
# a death by signal (128+n) a CRASH, 2 (its own timeout) and 1 (the page failed) INFO.
#
# Files, in OUT/<engine>/: results.tsv (site engine load_ms_or_timeout committed_url link back_ok
# alive rss_kb fds threads wpe_processes view_state verdict: OK, SLOW (committed after 15 s or
# more), CRASH, HANG, FAIL (no commit, a failed tab or a failed engine)), dump.tsv (site engine
# exit bytes seconds verdict), summary.txt, sig.log, crash-N.log, dump-N.err of failed dumps and
# screenshots of the first sites. PASS or FAIL per check: FAIL for any CRASH or HANG, a failed
# engine runtime, a sig that does not quit or leaves processes behind; everything else is INFO.
#
#   apps/sighurt-browser/tests/sites.sh OUT                    build, then both engines
#   apps/sighurt-browser/tests/sites.sh --no-build OUT         with what is in target/
#   apps/sighurt-browser/tests/sites.sh OUT wpe                only WPE WebKit
#
# With SITES=FILE the sites are FILE's lines (an address a line, without https://), with
# SITES_SIG=/path/to/sig and --no-build that sig runs (a release build, say), and with
# SITES_SHOTS=1 every site is looked at three times before the scroll step: untouched 4 s after
# it committed (gfx-N-SITE-1still.png), after the pointer crossed the page (-2moved.png) and
# after a page down and back to the top (-3scrolled.png). gfx.tsv has, for each, the part of the
# page area that is nearly black, and how much of it differs between the untouched picture and
# each of the others: a page that paints only once it is touched shows as a dark first picture
# and a large difference. The pictures are for eyes; nothing of them is a check.
# SITES_NO_DUMP=1 leaves the --dump pass out.
# SITES_CONFIG=FILE adds FILE's tables to the run's configuration.
#
# Exits with the number of failed checks.
set -u
repo=$(cd "$(dirname "$0")/../../.." && pwd)
cd "$repo"
tdir=$(realpath -m "${CARGO_TARGET_DIR:-target}")

# The sites, an address a line (https:// is put in front).
[[ -n ${SITES:-} ]] && mapfile -t sites < <(grep -v '^ *#' "$SITES" | grep .)
[[ -n ${SITES:-} ]] || mapfile -t sites <<'SITES'
bbc.com
theguardian.com
nytimes.com
reuters.com
cnn.com
duckduckgo.com
google.com
bing.com
en.wikipedia.org/wiki/Web_browser
developer.mozilla.org
docs.rs
doc.rust-lang.org/book/
wiki.archlinux.org
stackoverflow.com
youtube.com
vimeo.com
twitch.tv
openstreetmap.org
google.com/maps
amazon.com
ebay.com
ikea.com
etsy.com
reddit.com
x.com
mastodon.social
linkedin.com
facebook.com
instagram.com
github.com
gitlab.com
codeberg.org
sourcehut.org
figma.com
discord.com
spotify.com
notion.so
trello.com
excalidraw.com
apple.com
microsoft.com
cloudflare.com
nasa.gov
weather.com
imdb.com
booking.com
airbnb.com
medium.com
news.ycombinator.com
lobste.rs
craigslist.org
archive.org
SITES

if [[ ${1:-} != --inside ]]; then
  build=1
  [[ ${1:-} == --no-build ]] && { build=0; shift; }
  out=$(realpath -m "${1:?usage: sites.sh [--no-build] OUT [servo|wpe ...]}")
  shift
  engines=("$@")
  [[ ${#engines[@]} == 0 ]] && engines=(servo wpe)
  for e in "${engines[@]}"; do
    [[ $e == servo || $e == wpe ]] || { echo "sites.sh: engine $e: servo or wpe" >&2; exit 2; }
  done
  mkdir -p "$out"
  # Other builds replace target/debug/sig; this link keeps the binary these runs use. It is made
  # under the same hold of the machine's lock as the build.
  link="ln -f $(printf '%q' "${SITES_SIG:-$tdir/debug/sig}") $(printf '%q' "$tdir/debug/sig-sites-e2e")"
  if [[ $build == 1 ]]; then
    SIG_WHAT="servo build: sig (default features) for sites.sh" tools/heavy bash -c \
      "cargo build -p sighurt-browser --bins --example virtual-pointer && $link" || exit 1
  else
    $link || exit 1
  fi
  failed=0
  for engine in "${engines[@]}"; do
    tools/heavy tools/headless-sway --renderer gles2 -- engines/sighurt-engine-wpe/tests/private-bus \
      "$0" --inside "$out/$engine" "$engine"
    failed=$((failed + $?))
  done
  echo "sites.sh: $failed failed check(s); results, logs and screenshots in $out"
  exit $failed
fi

# ── Inside the private compositor ─────────────────────────────────────────────────────────
out=$2 scenario=$3 engine=$3
[[ -n ${WAYLAND_DISPLAY:-} && $XDG_RUNTIME_DIR == /tmp/sighl.* ]] || {
  echo "sites.sh: run me through tools/headless-sway" >&2
  exit 2
}
rm -rf "$out"
mkdir -p "$out/config/sighurt" "$out/state" "$out/data" "$out/cache" "$out/downloads"
export XDG_CONFIG_HOME=$out/config XDG_STATE_HOME=$out/state XDG_DATA_HOME=$out/data
export XDG_CACHE_HOME=$out/cache XDG_DOWNLOAD_DIR=$out/downloads
export SIG_DIAG=1 RUST_LOG=${RUST_LOG:-warn}
sig=$tdir/debug/sig-sites-e2e
probe=apps/sighurt-browser/tests/probe.py
session=$out/state/sighurt/session.toml
mark=$out
# Scrolling keys are bound to alt chords (page.send-key goes to the page; bindings mode passes
# every other key to the page too, but this script types nothing into pages).
cat > "$out/config/sighurt/config.toml" <<CONF
version = 1
[downloads]
directory = "$out/downloads"
[history]
remember = false
[engines.servo]
storage = "ephemeral"
[engines.wpe]
storage = "ephemeral"
[input]
keymap = "bindings"
[keys]
"ctrl-t" = "tab.new"
"ctrl-w" = "tab.close"
"ctrl-l" = "location.focus"
"alt-1" = "tab.select 1"
"alt-left" = "page.back"
"alt-right" = "page.forward"
"alt-d" = "page.send-key pagedown"
"alt-j" = "page.send-key end"
"alt-k" = "page.send-key home"
"ctrl-q" = "browser.quit"
CONF
# SITES_CONFIG=FILE: more configuration, after the tables above (an engine's preferences, say).
[[ -n ${SITES_CONFIG:-} ]] && cat "$SITES_CONFIG" >> "$out/config/sighurt/config.toml"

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

# Input devices that stay plugged in (wtype and wlrctl plug in a new device per command, so sig
# could miss events sent before it has bound the new wl_keyboard or wl_pointer).
setpriv --pdeathsig TERM wtype -s 3600000 ' ' &
keyboard=$!
mkfifo "$XDG_RUNTIME_DIR/pointer"
"$tdir/debug/examples/virtual-pointer" < "$XDG_RUNTIME_DIR/pointer" &
pointer_pid=$!
exec 3> "$XDG_RUNTIME_DIR/pointer"
trap 'kill "$keyboard" "$pointer_pid" ${sig_pid:-} 2>/dev/null' EXIT
layout_w=1280 layout_h=800
# The chrome above the page is 84 logical pixels tall at every scale.
chrome_h=84
point() { echo "move $1 $2 $layout_w $layout_h" >&3; }
click() { point "$1" "$2"; sleep 0.3; echo click >&3; sleep 0.2; }
key() { wtype "$@"; sleep 0.25; }
# wait_sig: waits for sig to exit, at most 15 s; a sig still running then is killed and the exit
# code is 124.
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

sig_pid=
start_sig() {
  SIG_NO_RESTART=1 SIG_E2E_MARK=$mark "$sig" --diagnostics "$out/diag.json" "$@" >> "$out/sig.log" 2>&1 &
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
# pyq STRING: STRING as a Python string literal.
pyq() { python3 -c 'import sys; print(repr(sys.argv[1]))' "$1"; }
# cur_url: the address of the one tab, from the session file ("" if it can't be read).
cur_url() {
  local r
  r=$(python3 "$probe" session "$session" "True, url(1)" 2>&1 | head -1)
  [[ $r == 0* ]] && echo "${r:2}" | tr -d '\t\n'
}
# proc PID: "rss_kib fds threads".
proc() {
  local status=/proc/$1/status
  [[ -r $status ]] || { echo "0 0 0"; return; }
  echo "$(awk '/^VmRSS/{r=$2} END{print r+0}' "$status") $(ls "/proc/$1/fd" 2>/dev/null | wc -l) $(awk '/^Threads/{print $2}' "$status")"
}
descendants() { local child; for child in $(pgrep -P "$1"); do echo "$child"; descendants "$child"; done; }
# wpe_procs: how many of sig's descendants are WebKit's processes (WPEWebProcess,
# WPENetworkProcess; a comm is cut to 15 characters).
wpe_procs() {
  local p n=0
  for p in $(descendants "$sig_pid"); do
    [[ $(cat "/proc/$p/comm" 2>/dev/null) == WPE* ]] && n=$((n + 1))
  done
  echo "$n"
}
# leaked: "PID:comm" of every process left of this run: WebKit's by name, and any that
# inherited the run's marker (sig's own children; WebKit's sandbox may clear the environment).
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

finish() {
  exec 3>&-
  kill "$keyboard" "$pointer_pid" 2>/dev/null
  wait "$keyboard" "$pointer_pid" 2>/dev/null
  grep -q 'panicked' "$out/sig.log" && check "no panic" "1 see sig.log"
  cp "${SIG_SWAY_LOG:-/dev/null}" "$out/sway.log" 2>/dev/null
  exit $failures
}
check "the compositor renders with the GPU" "$(answer "$([[ $SIG_SWAY_RENDERER == gles2 ]]; echo $?)" "sway's renderer: $SIG_SWAY_RENDERER")"

# How the engine opens an address in the one tab.
open_site() {
  if [[ $engine == wpe ]]; then open ":page.open-in wpe $1"; else open "$1"; fi
}

results=$out/results.tsv
printf 'site\tengine\tload_ms_or_timeout\tcommitted_url\tlink\tback_ok\talive\trss_kb\tfds\tthreads\twpe_processes\tview_state\tverdict\n' > "$results"
[[ ${SITES_SHOTS:-0} == 1 ]] && printf 'site\tengine\tdark_still\tdark_moved\tdark_scrolled\tdiffer_moved\tdiffer_scrolled\n' > "$out/gfx.tsv"
crashes=0 hangs=0 engine_failed=0 nth=0

# restart: a fresh sig on its home page (after a crash or a hang); the old session is dropped so
# the tab count starts at one.
restart() {
  kill_leaked
  rm -f "$session"
  start_sig
}
# gfx_shots NAME: three pictures of the page (untouched, after the pointer crossed it, after a
# page down and back to the top) and their row in gfx.tsv (see SITES_SHOTS above).
gfx_shots() {
  local base=$out/gfx-$nth-$1
  sleep 1
  grim -t ppm "$base-1still.ppm"
  point 200 $((chrome_h + 200)); sleep 0.2
  point 640 $((chrome_h + 360)); sleep 0.2
  point 900 $((chrome_h + 500)); sleep 1
  grim -t ppm "$base-2moved.ppm"
  key -M alt d -m alt; sleep 0.8
  key -M alt k -m alt; sleep 1.2
  grim -t ppm "$base-3scrolled.ppm"
  python3 -I - "$1" "$engine" "$chrome_h" "$base" >> "$out/gfx.tsv" <<'PY'
import sys
site, engine, top, base = sys.argv[1], sys.argv[2], int(sys.argv[3]), sys.argv[4]
def read(path):
    data = open(path, "rb").read()
    fields, at = [], 0
    while len(fields) < 4:
        while data[at:at + 1].isspace(): at += 1
        start = at
        while not data[at:at + 1].isspace(): at += 1
        fields.append(data[start:at])
    w, h = int(fields[1]), int(fields[2])
    return w, h, data[at + 1:]
shots = [read(f"{base}-{n}.ppm") for n in ("1still", "2moved", "3scrolled")]
w, h, _ = shots[0]
scale = h / 800
y0 = int(top * scale)
def dark(px):
    n = total = 0
    for y in range(y0, h, 4):
        row = px[y * w * 3:(y + 1) * w * 3]
        for x in range(0, w * 3, 12):
            total += 1
            n += max(row[x:x + 3]) < 24
    return n / total
def differs(a, b):
    n = total = 0
    for y in range(y0, h, 4):
        ra, rb = a[y * w * 3:(y + 1) * w * 3], b[y * w * 3:(y + 1) * w * 3]
        for x in range(0, w * 3, 12):
            total += 1
            n += any(abs(ra[x + i] - rb[x + i]) > 40 for i in range(3))
    return n / total
d = [dark(px) for _, _, px in shots]
print(site, engine, *(f"{v:.3f}" for v in d),
      f"{differs(shots[0][2], shots[1][2]):.3f}", f"{differs(shots[0][2], shots[2][2]):.3f}", sep="\t")
PY
  for n in 1still 2moved 3scrolled; do
    python3 "$probe" png "$base-$n.ppm" "$base-$n.png" && rm -f "$base-$n.ppm"
  done
}
# gui_site SITE: the steps above for one site; appends its row to results.tsv.
gui_site() {
  local site=$1 url=https://$1 t0 load="timeout" committed="" link=none back_ok=- up=1
  local rss=0 fds=0 threads=0 wpe=0 view_state="" verdict=OK reply px py pt n tries now_url
  nth=$((nth + 1))
  step "site $nth: $url"
  t0=$(ms)
  open_site "$url"
  reply=$(sess 30 "url(1).startswith('http') and seg(1).get('engine')=='$engine', url(1)")
  if [[ $reply == 0* ]]; then
    load=$(($(ms) - t0))
    sleep 3
    if alive; then
      [[ ${SITES_SHOTS:-0} == 1 ]] && gfx_shots "${site//[^A-Za-z0-9.-]/_}"
      # 2. scroll
      for _ in 1 2 3; do key -M alt d -m alt; sleep 0.5; done
      key -M alt j -m alt; sleep 0.7
      key -M alt k -m alt; sleep 0.7
      committed=$(cur_url)
      [[ $nth -le 3 ]] && shot "site-$nth-${site//\//_}" 0.2
      # 3. follow a link
      for pt in "400 300" "640 400" "300 500"; do
        alive || break
        read -r px py <<< "$pt"
        click "$px" $((chrome_h + py))
        sleep 3
        now_url=$(cur_url)
        if [[ -n $now_url && -n $committed && $now_url != "$committed" ]]; then
          link=$now_url
          key -M alt -k Left -m alt
          if [[ $(sess 15 "url(1)==$(pyq "$committed"), url(1)") == 0* ]]; then back_ok=yes; else back_ok=no; fi
          break
        fi
      done
    fi
  fi
  # Tabs a page opened itself are closed (at most six keys).
  if alive; then
    n=$(value "len(tabs)") tries=0
    while [[ $n =~ ^[0-9]+$ && $n -gt 1 && $tries -lt 6 ]]; do
      key -M ctrl w -m ctrl; sleep 0.5
      n=$(value "len(tabs)") tries=$((tries + 1))
    done
  fi
  # 4. health
  alive || up=0
  if [[ $up == 1 ]]; then
    read -r rss fds threads <<< "$(proc "$sig_pid")"
    wpe=$(wpe_procs)
    reply=$(python3 "$probe" diag "$sig_pid" "$out/diag.json" "True, 'err=%d;loading=%d;%s' % (int(tabs[0]['error']), int(tabs[0]['loading']), ';'.join('%s=%s' % (k, v['state'].replace(' ', '_')) for k, v in sorted(engines.items()) if v['state'] != 'not started'))" 2>&1 | head -1)
    if [[ $reply == 0* ]]; then view_state=${reply:2}; else view_state="diag-failed"; fi
    # 5. hang detection
    open "sig://home"
    if [[ $(sess 15 "url(1)=='sig://home', url(1)") != 0* ]]; then
      if alive; then verdict=HANG; else verdict=CRASH; up=0; fi
    fi
  else
    verdict=CRASH
  fi
  if [[ $verdict == OK ]]; then
    if [[ $view_state == *failed* ]]; then verdict=FAIL; engine_failed=$((engine_failed + 1))
    elif [[ $load == timeout || $view_state == err=1* ]]; then verdict=FAIL
    elif [[ $load -ge 15000 ]]; then verdict=SLOW; fi
  fi
  printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' \
    "$site" "$engine" "$load" "$committed" "$link" "$back_ok" "$up" "$rss" "$fds" "$threads" \
    "$wpe" "$view_state" "$verdict" >> "$results"
  info "$site: $verdict, load $load ms, link $link, rss $rss kB, $fds fds, $threads threads, $wpe WebKit processes, $view_state"
  # 6. crash and hang: record, start again
  case $verdict in
  CRASH)
    crashes=$((crashes + 1))
    wait "$sig_pid" 2>/dev/null; reply=$?
    tail -50 "$out/sig.log" > "$out/crash-$crashes.log"
    check "$site: sig survives it" "1 died (status $reply); last lines in crash-$crashes.log"
    tail -50 "$out/sig.log"
    restart
    ;;
  HANG)
    hangs=$((hangs + 1))
    kill -9 "$sig_pid" 2>/dev/null
    wait "$sig_pid" 2>/dev/null
    tail -50 "$out/sig.log" > "$out/hang-$hangs.log"
    check "$site: sig answers afterwards" "1 sig://home did not commit within 15 s; killed; last lines in hang-$hangs.log"
    restart
    ;;
  esac
  [[ $verdict == FAIL && $view_state == *failed* ]] && check "$site: the engine did not fail" "1 $view_state"
}

step "sig on its home page, $engine"
start_sig
check "sig starts" "$(answer "$(alive; echo $?)" "pid $sig_pid")"
dg 10 "len(tabs)==1, len(tabs)" > /dev/null
for site in "${sites[@]}"; do
  gui_site "$site"
done

step "close the tab, ctrl-q"
code=none
if alive; then
  key -M ctrl q -m ctrl
  wait_sig; code=$?
fi
check "ctrl-q exits cleanly" "$(answer "$([[ $code == 0 ]]; echo $?)" "exit code $code")"
sleep 5
left=$(leaked | tr '\n' ' ')
check "no process of the run is left 5 s after sig exits (GUI pass)" "$(answer "$([[ -z $left ]]; echo $?)" "left: ${left:-none}")"
# What they are and how long they stay, for the record: looked at every second, at most 40 s
# more.
if [[ -n $left ]]; then
  info "left: $(for x in $left; do ps -o pid=,ppid=,etimes=,stat=,pcpu=,cputime=,comm= -p "${x%%:*}" 2>/dev/null | tr -s ' ' | tr '\n' ';'; done)"
  gone=
  for i in $(seq 40); do
    sleep 1
    [[ -z $(leaked) ]] && { gone=$((5 + i)); break; }
  done
  if [[ -n $gone ]]; then info "the processes left were gone $gone s after sig"
  else info "the processes left were still there 45 s after sig"; fi
fi
kill_leaked

# ── --dump, no window involved ────────────────────────────────────────────────────────────
dump=$out/dump.tsv
printf 'site\tengine\texit\tbytes\tseconds\tverdict\n' > "$dump"
dump_crashes=0 dump_hangs=0 dn=0
# SITES_NO_DUMP=1: the window pass only.
[[ ${SITES_NO_DUMP:-0} == 1 ]] && dump_sites=() || dump_sites=("${sites[@]}")
for site in ${dump_sites[@]+"${dump_sites[@]}"}; do
  dn=$((dn + 1))
  t0=$(ms)
  SIG_E2E_MARK=$mark env -u SIG_DIAG timeout -k 5 60 "$sig" --dump "https://$site" --engine "$engine" --timeout 50 \
    > "$out/dump-out.txt" 2> "$out/dump-err.txt" < /dev/null
  code=$?
  secs=$(python3 -c "print(f'{($(ms) - $t0) / 1000:.1f}')")
  bytes=$(stat -c %s "$out/dump-out.txt")
  case $code in
  0) v=OK ;;
  124 | 137) v=HANG; dump_hangs=$((dump_hangs + 1)) ;;
  2) v=TIMEOUT ;;
  1) v=FAILED ;;
  *) if [[ $code -gt 128 ]]; then v=CRASH; dump_crashes=$((dump_crashes + 1)); else v=FAILED; fi ;;
  esac
  printf '%s\t%s\t%s\t%s\t%s\t%s\n' "$site" "$engine" "$code" "$bytes" "$secs" "$v" >> "$dump"
  if [[ $v != OK ]]; then
    info "dump $site: $v (exit $code, $bytes bytes, $secs s)"
    cp "$out/dump-err.txt" "$out/dump-$dn.err"
  fi
  case $v in
  CRASH) check "dump $site: sig --dump survives" "1 exit $code; stderr in dump-$dn.err" ;;
  HANG) check "dump $site: sig --dump finishes" "1 exit $code after $secs s; stderr in dump-$dn.err" ;;
  esac
  kill_leaked
done
check "no --dump crashed or hung" "$(answer "$([[ $dump_crashes == 0 && $dump_hangs == 0 ]]; echo $?)" "$dump_crashes crashes, $dump_hangs hangs of ${#sites[@]} dumps")"
left=$(leaked | tr '\n' ' ')
check "no process of the run is left after the dumps" "$(answer "$([[ -z $left ]]; echo $?)" "left: ${left:-none}")"
kill_leaked

# ── Summary ───────────────────────────────────────────────────────────────────────────────
{
  python3 - "$results" "$dump" <<'PY'
import collections, csv, sys
rows = list(csv.DictReader(open(sys.argv[1]), delimiter="\t"))
print(f"GUI pass: {len(rows)} sites")
for v, n in sorted(collections.Counter(r["verdict"] for r in rows).items()):
    print(f"  {v}: {n}")
live = [r for r in rows if r["alive"] == "1" and int(r["rss_kb"]) > 0]
if live:
    rss = [int(r["rss_kb"]) for r in live]
    print(f"VmRSS kB: first {rss[0]}, max {max(rss)}, last {rss[-1]}")
    print(f"fds: first {live[0]['fds']}, last {live[-1]['fds']}; threads: first {live[0]['threads']}, last {live[-1]['threads']}")
    print(f"WebKit processes: max {max(int(r['wpe_processes']) for r in live)}")
loads = sorted(int(r["load_ms_or_timeout"]) for r in rows if r["load_ms_or_timeout"].isdigit())
if loads:
    print(f"load ms: median {loads[len(loads) // 2]}, max {loads[-1]}; no commit in 30 s: {len(rows) - len(loads)}")
print(f"links followed: {sum(r['link'] != 'none' for r in rows)}, back failed: {sum(r['back_ok'] == 'no' for r in rows)}")
dumps = list(csv.DictReader(open(sys.argv[2]), delimiter="\t"))
print(f"--dump: {len(dumps)} sites")
for v, n in sorted(collections.Counter(r["verdict"] for r in dumps).items()):
    print(f"  {v}: {n}")
PY
  echo "exit of sig at the end: $code; leaked processes after the dump pass: ${left:-none}"
} > "$out/summary.txt"
cat "$out/summary.txt"
finish
