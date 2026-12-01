#!/usr/bin/env bash
# End-to-end tests of `sig` with the demo engine, in a private headless sway: never on the
# desktop, since they type and click. Builds `sig` (--no-default-features --features
# engine-demo) and the virtual-pointer helper with tools/cargo, then runs the checks
# below inside
# tools/headless-sway, and prints PASS or FAIL for each. The checks read `sig`'s diagnostics
# (which tab and view are shown, what the status strip shows, counters and peaks), its session
# file and log, and screenshot pixels (the resize page's crosshairs). Screenshots, `sig`'s log,
# its diagnostics and sway's log go to OUT; look at the screenshots too.
#
#   apps/sighurt-browser/tests/headless.sh OUT                  build, then run every scenario
#   apps/sighurt-browser/tests/headless.sh --no-build OUT       run with the binaries in target/
#   apps/sighurt-browser/tests/headless.sh OUT config close     only these scenarios
#
# Scenarios, each with a fresh configuration and session directory:
#   main        demo pages; switching tabs by click and by configured keys; typing into the
#               address bar and a page (å, ä, ö); pointer coordinates and motion coalescing;
#               resize, scale; the recoverable errors; animation without chrome repaints; idle
#               without wakeups; a clean quit
#   config      hot reload: a new binding and color apply at once; an invalid file or an unknown
#               color keeps the configuration in use and says why, before the page's status
#   close       the compositor's close request (swaymsg kill) quits and saves the session
#   disconnect  the compositor going away: sig saves the session and exits with 1
#   example     the default keymap, the example configuration: t opens a tab, Escape switches
#               to insert mode (the indicator reads INSERT MODE, keys pass to the page), Escape
#               again and x closes a tab, and normal mode gives the page no key (z, Backspace); a command line opened with ":" (where letters type),
#               a chrome command the chrome lacks, the mouse's side buttons over the chrome
#               and the page; :tab.new with an address, :tab.move left, u (tab.reopen) after
#               x; find in page (:page.find, n, N, the find field opened with /, Enter and
#               Escape); q quits, and the session has the moved tab first
#   commands    the experience's own command (the default experience's help) from the command
#               line, a [keys] binding and a mouse button ([input.buttons]): each opens a tab
#   actions     the default keys' page actions against the demo engine: the window's title
#               (`<page title> — Sighurt`, changing with the tab); :page.scroll down half
#               and h reach the page as a wheel event of the right size; y s puts the engine's
#               selection on the clipboard (wl-paste); R reloads past the cache; p opens the
#               clipboard's address in the tab and P in a new one (wl-copy); Ctrl+wheel zooms
#               and the page gets no scroll. What the page received is read from the demo
#               engine's own `demo-status:` lines in sig's log (SIG_DEMO_STATUS_LOG), since the
#               diagnostics never carry page text
#   clipboard   copy and paste are commands: in NORMAL ctrl-v (page.paste) pastes the
#               clipboard's text into the demo page, and a PNG put there with wl-copy is
#               pasted as one file (image.png, its type and size, from the demo engine's
#               `demo-status:` lines); the demo page demo://copy-image writes a PNG on a click,
#               which wl-paste reads back byte for byte, and writes nothing without one
#   settings    `zoom` for new tabs and page.zoom-reset, kept by open tabs across a reload;
#               page.open-in, and its errors (an engine the build lacks, a sig: page, the
#               latter in the status strip over the home page); an engine setting
#               the demo engine can't honor refused; [session] restore off (the saved tabs are
#               not restored and the file is left as it is) and on again while sig runs
#   history     completing addresses from a seeded history file (the demo engine's pages are
#               not http(s), so they are never recorded): typing a prefix shows the rest of a
#               visited address (screenshots compared), Tab makes the line that exact address
#               (pixel for pixel what typing it whole gives), Enter opens it; history.clear
#               takes the completion away at once and empties the file
#   fullscreen  f11 makes the window fullscreen: the page fills the output and the chrome hides;
#               ":" shows the line over the page, and a notice the status, until it gives way;
#               f11 again; demo://fullscreen: a click puts its element in fullscreen, with a
#               notice, and Escape (the example's) leaves it and the chrome returns;
#               demo://fullscreen-unasked is refused; with `bindings` and Escape unbound, the
#               core's own Escape leaves it, and so does another tab; f11 during a page's
#               fullscreen leaves both; after each way out its notice is gone; the
#               compositor ending fullscreen (swaymsg) resets the toggle
#   pages       sig://help, a Wasm guest built into sig: the example configuration's :help opens
#               it in a new tab, which draws (its pixels checked); a click on Keys in its sidebar
#               switches section (push_state: the session holds sig://help/keys); ? opens it again
#               and d closes that tab; demo://open-sig asks to open sig://help in its view and in a
#               new tab when clicked, and gets neither
#   terminal-page  sig://terminal with [pages.terminal] on, /bin/sh as the shell and a
#               private home: nothing starts on opening it or on a click, a shell on Enter in
#               INSERT; typed text reaches the shell (a file it writes) and `echo hi` shows hi
#               (the pixels of the first rows); a program's images (a kitty RGB image in
#               chunks and a sixel) are drawn at the cursor (their pixels counted); the wheel
#               looks back through the history (the page's tag says so) and typing returns;
#               a program that asks for the mouse gets a click as SGR reports; a drag selects
#               text into the primary selection, Ctrl+Shift+C copies it to the clipboard,
#               Ctrl+Shift+V and a middle click paste (wl-copy and wl-paste in the private
#               compositor); stty size is the grid that fits the page, and
#               follows a resize of the output; exit ends it, Enter starts it again; 20 s of
#               `yes` keep sig's memory bounded, another tab responsive and the view alive, and
#               Ctrl+C gets the shell back; Escape in INSERT goes to the program, and the
#               example configuration's ctrl-escape and f12 for this page leave INSERT; nvim (if on PATH) follows a resize (its &columns and
#               &lines) and writes a file with i, Escape and :wq; closing the tab, navigating
#               away, reloading, quitting and SIGTERM each leave no program and no zombie, and
#               20 open-and-close cycles no descriptor in sig; with the setting off, Enter starts
#               nothing and the page says how to turn it on
#   home        sig://home, which the chrome draws: idle it builds nothing again and paints
#               nothing; the pointer over the Help link underlines it (the link cursor goes with
#               that state; the compositor's cursor itself isn't observable here), and a click on
#               it opens sig://help in that tab (the Wasm engine's view shows, the session holds
#               the address)
#   config-page sig://config runs the editor on the configuration ($VISUAL a script that appends
#               a line): nothing starts on opening it or on a click; Enter runs it, the file
#               changes, the editor is reaped and the file read again (a new alias works); a
#               linked file is written where the link leads and read again (the new tab colour);
#               an invalid edit keeps the configuration, with the notice and the problem on the
#               page; an editor that ends with nothing else due (its tab closed from another)
#               has the linked file read again with no input; with [pages.config] enabled = false or no editor found, the page says so
#               and nothing starts; nvim, if on PATH, writes the file with o, Escape and :wq
#   ask, ask-line  the prompt (docs/rewrite/prompt-2026-11-29.md) in the standard and the line
#               chrome, with demo:ask-* pages whose answer is their title (read from the session
#               file): confirm (Enter, Down Enter, Escape), prompt (typed text over the default),
#               alert, select (filter, Down, Enter; a click in the page cancels), credentials (user
#               and password, the password's length only), permission (starts on Refuse), the loop
#               guard (the fourth alert is dismissed, with a notice), a question asked while the
#               tab is away (dismissed), and tab.pick (b, type, Enter); screenshots of an open
#               confirm and select
#   hints       link hints (docs/rewrite/hints-2026-11-29.md) on demo://hints, with the standard
#               chrome and again with [ui] chrome = "line": f shows a `hints` target (the host's
#               overlay) and the label colour at each of the eight targets' top-left corners
#               (screenshot pixels, the page's origin found from its red link); a label (f, the
#               button) presses it and ends hint mode; Escape ends it and presses nothing; a
#               letter no label has is ignored; F and a open demo:pattern in a new tab; F and d
#               (sig://help) is refused with a notice and no tab; y l and a put the address in
#               the clipboard (wl-paste); f and the field's label (h) leaves the mode NORMAL; a
#               click, the wheel, alt-2 (which still selects the tab) and a resize each end it;
#               a page with nothing to click, and demo://hints-many
#               (cut at 500), each give a notice; y i and a on demo://picture put its picture on
#               the clipboard as image/png, byte for byte (wl-paste), with a notice; with hints off no `hints` target exists and an
#               animating page repaints no chrome
#   tab         `sig --tab demo://animation` run from the script, as a desktop entry would (with a
#               made-up XDG_ACTIVATION_TOKEN, which the compositor ignores) while the window sig
#               runs: it exits 0, the window sig has two tabs, the new one shown, and the
#               status strip says so (a notice); `sig --tab` with no sig listening starts one
#               (a stale sig.sock replaced); after a quit sig.sock is gone
#   supervisor  sig with its crash supervisor (SIG_NO_RESTART unset, core dumps off): two
#               processes, named sig-supervisor and as sig was started; SIGUSR1 to the
#               supervisor reaches the browser; the browser killed by SIGSEGV after 10 s comes
#               back with its tabs, its own name, the notice in the status strip and one record
#               in crashes.log (mode 0600); killed again within 10
#               s, the next shows a home tab and loads none; a third crash within the minute
#               ends the supervisor by SIGSEGV; then SIGTERM to a new supervisor saves and both
#               exit 0, SIGKILL to one makes its browser quit by itself, and a normal quit's
#               exit code passes through
#   labels      the labels of tests/fixtures/experience.rs (a sig built with it
#               as SIGHURT_EXPERIENCE, in a target directory of its own) in a GPU compositor with "cpu",
#               "wgpu" and "vulkan": the two label lines are surfaces of their own, a page
#               animating under them paints no chrome, a zoom repaints only label surfaces, the
#               insert mode's corner layer comes and goes with the mode; f on demo://hints shows
#               the hint overlay with the label lines kept, and Escape takes it away
#   renderers   the chrome's renderers in a GPU compositor (--renderer gles2): the same steps
#               (tab churn that hides the page surface right after a frame, a resize storm, a
#               zero-height window and back, scale 1.5, a storm of scales (1.25, 2, 1.75, 1.33)
#               with tab switches, idle, quit) with [ui] renderer = "cpu",
#               "wgpu", "wgpu" with SIG_RENDER_FAIL=surface (bound again, stays on wgpu) and
#               SIG_RENDER_FAIL=device (ends on cpu), and =surface,surface (lost again after it
#               was bound again: ends on cpu), then "vulkan" the same three ways and with
#               =surface,device (bound again, then ends on cpu); every
#               screenshot compared with cpu's. With SIG_LAVAPIPE=1, also "wgpu" and "vulkan"
#               on Mesa's software driver alone (the Vulkan loader pointed at
#               $SIGHURT_LAVAPIPE_ICD, from shell.nix): Mesa's Wayland WSI
#
# Exits with the number of failed checks.
set -u
# The tree's own experience: a SIGHURT_EXPERIENCE from the caller would build another sig
# under the same name in the shared target (docs/rewrite/customization-2026-11-29.md, B).
unset SIGHURT_EXPERIENCE
repo=$(cd "$(dirname "$0")/../../.." && pwd)
cd "$repo"

if [[ ${1:-} != --inside ]]; then
  build=1
  [[ ${1:-} == --no-build ]] && { build=0; shift; }
  out=$(realpath -m "${1:?usage: headless.sh [--no-build] OUT [SCENARIO ...]}")
  shift
  scenarios=("$@")
  [[ ${#scenarios[@]} == 0 ]] && scenarios=(main config close disconnect example commands actions settings history fullscreen pages home config-page terminal-page supervisor hints ask ask-line renderers labels tab)
  mkdir -p "$out"
  # Other builds replace target/debug/sig (with other features); this link keeps the binary these
  # runs use. It is made under the same hold of the machine's lock as the build, so no other
  # build can come between them.
  tdir=${CARGO_TARGET_DIR:-target}
  link="ln -f $tdir/debug/sig $tdir/debug/sig-headless-e2e"
  if [[ $build == 1 ]]; then
    SIG_WHAT="build sig (demo engine) for headless tests" tools/heavy bash -c \
      "cargo build -p sighurt-browser --no-default-features --features engine-demo,engine-wasm,chrome-line,render-wgpu,render-vulkan \
       --bins --example virtual-pointer && $link" || exit 1
  else
    $link || exit 1
  fi
  # `labels` runs a sig with tests/fixtures/experience.rs compiled in: built with
  # SIGHURT_EXPERIENCE in a target directory of its own, so the shared one keeps the tree's.
  if [[ " ${scenarios[*]} " == *" labels "* ]]; then
    fixture=$repo/apps/sighurt-browser/tests/fixtures/experience.rs
    ftdir=$tdir/experience-fixture
    flink="ln -f $ftdir/debug/sig $tdir/debug/sig-headless-labels"
    if [[ $build == 1 ]]; then
      SIG_WHAT="build sig (demo engine, the fixture experience) for headless tests" tools/heavy bash -c \
        "SIGHURT_EXPERIENCE=$fixture CARGO_TARGET_DIR=$ftdir cargo build -p sighurt-browser --no-default-features \
         --features engine-demo,engine-wasm,render-wgpu,render-vulkan --bins && $flink" || exit 1
    else
      $flink || exit 1
    fi
  fi
  failed=0
  for scenario in "${scenarios[@]}"; do
    # wgpu presents through Vulkan swapchains, which only a GPU compositor composites.
    sway=()
    [[ $scenario == renderers || $scenario == labels ]] && sway=(--renderer gles2)
    # A scenario still running after 30 minutes is stuck (the keyboard it types with lasts an
    # hour): it is ended, so that it does not hold the machine's lock.
    tools/heavy tools/headless-sway "${sway[@]}" -- timeout -k 10 1800 "$0" --inside "$out/$scenario" "$scenario"
    code=$?
    [[ $code == 124 || $code == 137 ]] && echo "FAIL $scenario: still running after 30 minutes, ended"
    failed=$((failed + code))
  done
  echo "headless.sh: $failed failed check(s); screenshots and logs in $out"
  exit $failed
fi

# ── Inside the private compositor ─────────────────────────────────────────────────────────
out=$2 scenario=$3
[[ -n ${WAYLAND_DISPLAY:-} && $XDG_RUNTIME_DIR == /tmp/sighl.* ]] || {
  echo "headless.sh: run me through tools/headless-sway" >&2
  exit 2
}
tdir=${CARGO_TARGET_DIR:-target}
rm -rf "$out"
mkdir -p "$out/config/sighurt" "$out/state" "$out/downloads"
export XDG_CONFIG_HOME=$out/config XDG_STATE_HOME=$out/state XDG_DOWNLOAD_DIR=$out/downloads
export SIG_DIAG=1 RUST_LOG=${RUST_LOG:-info}
# sig's crash supervisor off: these tests signal and measure the pid they start (docs/rewrite/recover-2026-11-29.md)
export SIG_NO_RESTART=1
cat > "$out/config/sighurt/config.toml" <<'CONF'
version = 1
[engines]
default = "demo"
[routing.demo]
schemes = ["demo"]
[input]
keymap = "bindings"
[keys]
"ctrl-t" = "tab.new"
"ctrl-w" = "tab.close"
"ctrl-tab" = "tab.next"
"alt-1" = "tab.select 1"
"alt-2" = "tab.select 2"
"alt-3" = "tab.select 3"
"ctrl-l" = "location.focus"
"f5" = "page.reload"
"ctrl-q" = "browser.quit"
CONF

failures=0
check() { # check NAME CONDITION-EXIT-STATUS DETAIL
  if [[ $2 == 0 ]]; then echo "PASS $scenario: $1 ($3)"; else echo "FAIL $scenario: $1 ($3)"; failures=$((failures + 1)); fi
}
step() { echo "[$(date +%T.%3N)] $*" >> "$out/steps.log"; }
shot() { sleep "${2:-0.5}"; grim "$out/$1.png"; step "screenshot $1"; }

# Input devices that stay plugged in (wtype and wlrctl plug in a new device per command, so
# sig could miss events sent before it has bound the new wl_keyboard or wl_pointer).
setpriv --pdeathsig TERM wtype -s 3600000 ' ' &
keyboard=$!
mkfifo "$XDG_RUNTIME_DIR/pointer"
"$tdir/debug/examples/virtual-pointer" < "$XDG_RUNTIME_DIR/pointer" &
pointer_pid=$!
exec 3> "$XDG_RUNTIME_DIR/pointer"
layout_w=1280 layout_h=800
point() { echo "move $1 $2 $layout_w $layout_h" >&3; }
click() { point "$1" "$2"; sleep 0.1; echo click >&3; sleep 0.2; }
key() { wtype "$@"; sleep 0.25; }

sig_pid=
start_sig() {
  "${sig_bin:-$tdir/debug/sig-headless-e2e}" --diagnostics "$out/diag.json" "$@" > "$out/sig.log" 2>&1 &
  sig_pid=$!
  sleep 2
}
# diag PYTHON-EXPRESSION: asks sig for its diagnostics (SIGUSR1) and evaluates the expression
# with `d` the JSON, `c` its counters and `t` its targets.
diag() {
  local before
  before=$(stat -c %Y.%y "$out/diag.json" 2>/dev/null)
  kill -USR1 "$sig_pid"
  for _ in $(seq 50); do
    [[ $(stat -c %Y.%y "$out/diag.json" 2>/dev/null) != "$before" ]] && break
    sleep 0.02
  done
  sleep 0.05
  python3 -c "import json; d=json.load(open('$out/diag.json')); c=d['counters']; t=d['targets']; v=($1); print(json.dumps(v) if isinstance(v, tuple) else v)"
}
# shows_tab N: 0 if tab N is active and its view the one shown.
shows_tab() {
  diag "0 if d['active_tab']==$1 and [x['tab'] for x in t if x['role']=='view' and x['shown']]==[$1] else 1"
}
tabs_now() { diag "d['active_tab'], [(x['tab'], x['shown']) for x in t if x['role']=='view']"; }
# crosshair NAME X Y: takes screenshot NAME.ppm and prints 0 if the resize page's crosshairs
# cross at output pixel (X, Y), give or take a pixel (its vertical line 40 pixels below, its
# horizontal line 40 pixels to the left), then what it found. A line counts where blue
# dominates: at fractional scales the compositor's filtering blends a one-pixel line a little.
crosshair() {
  grim -t ppm "$out/$1.ppm"
  python3 - "$out/$1.ppm" "$2" "$3" <<'PY'
import re, sys
data = open(sys.argv[1], 'rb').read()
m = re.match(rb'P6\s+(\d+)\s+(\d+)\s+\d+\s', data)
w, pixels = int(m[1]), data[m.end():]
at = lambda x, y: pixels[3 * (y * w + x):3 * (y * w + x) + 3]
blue = lambda p: p[2] - p[0] > 128  # the crosshairs are #2563eb, the checkerboard grey
x, y = int(sys.argv[2]), int(sys.argv[3])
columns = [c for c in range(x - 1, x + 2) if blue(at(c, y + 40))]
rows = [r for r in range(y - 1, y + 2) if blue(at(x - 40, r))]
print(0 if columns and rows else 1, f"crosshair columns {columns}, rows {rows}")
PY
}
finish() {
  exec 3>&-
  kill "$keyboard" "$pointer_pid" 2>/dev/null
  wait "$keyboard" "$pointer_pid" 2>/dev/null
  grep -q 'panicked' "$out/sig.log" && check "no panic" 1 "see sig.log"
  cp "${SIG_SWAY_LOG:-/dev/null}" "$out/sway.log" 2>/dev/null
  exit $failures
}

case $scenario in
main)
  start_sig demo://pattern demo://animation demo://resize
  shot 01-pattern-tab-1
  check "three tabs, the first shown" "$(( $(diag "0 if sum(1 for x in t if x['role']=='view')==3 else 1") + $(shows_tab 1) ))" \
    "$(tabs_now) (active tab, [(view's tab, shown)])"
  check "renderer line: the demo engine paints on the CPU" \
    "$(grep -q 'renderer engine=demo mode=cpu$' "$out/sig.log"; echo $?)" "$(grep -o 'renderer engine=.*' "$out/sig.log")"

  step "alt-2: the animation tab by a configured key"
  key -M alt 2 -m alt
  sleep 1
  check "alt-2 shows the second tab" "$(shows_tab 2)" "$(tabs_now)"
  check "background tabs report no navigation time" \
    "$([[ $(grep -c ' first-frame ' "$out/sig.log") == 1 ]]; echo $?)" \
    "$(grep -o 'first-frame .*' "$out/sig.log" | tr '\n' ';') (only the first tab's)"
  before=$(diag "c['page_frames_presented'], c['chrome_paints']")
  sleep 2
  after=$(diag "c['page_frames_presented'], c['chrome_paints']")
  shot 02-animation-tab-2 0
  frames=$(python3 -c "a=$before; b=$after; print(b[0]-a[0])")
  paints=$(python3 -c "a=$before; b=$after; print(b[1]-a[1])")
  check "the animation runs at the compositor's pace" "$([[ $frames -ge 60 ]]; echo $?)" "$frames page frames in 2 s"
  check "page animation repaints no chrome" "$([[ $paints == 0 ]]; echo $?)" "$paints chrome paints in 2 s"

  step "click the third tab"
  click 560 20
  shot 03-resize-tab-3-by-click
  check "a click shows the third tab" "$(shows_tab 3)" "$(tabs_now)"
  step "pointer over the page at window (300, 300): page-local (300, 216)"
  point 300 300
  shot 04-resize-pointer-300-216
  found=$(crosshair 04-resize-pointer-300-216 300 300)
  check "the pointer is where the page draws it at 100 %" "${found%% *}" "window (300, 300): ${found#* }"
  before=$(diag "c['page_frames_presented']")
  sleep 1
  after=$(diag "c['page_frames_presented']")
  check "a hidden animation presents nothing" "$([[ $before == "$after" ]]; echo $?)" \
    "$((after - before)) page frames in 1 s on a static page with the animation in the background"

  step "sig stopped while the pointer moves 30 times over the page: the motion is coalesced"
  before=$(diag "c['motions_coalesced']")
  kill -STOP "$sig_pid"
  for i in $(seq 30); do point $((300 + i * 5)) 300; done
  kill -CONT "$sig_pid"
  sleep 0.5
  after=$(diag "c['motions_coalesced']")
  check "queued pointer motion is coalesced" "$([[ $((after - before)) -ge 20 ]]; echo $?)" \
    "$((after - before)) of 30 motion events dropped for a newer one"

  step "ctrl-tab: to the first tab"
  key -M ctrl -k Tab -m ctrl
  shot 05-pattern-by-ctrl-tab
  check "ctrl-tab shows the first tab" "$(shows_tab 1)" "$(tabs_now)"
  step "alt-3, then ctrl-l and type åäö into the address bar"
  key -M alt 3 -m alt
  check "alt-3 shows the third tab" "$(shows_tab 3)" "$(tabs_now)"
  key -M ctrl l -m ctrl
  key 'åäö'
  shot 06-address-typed-aao
  step "Escape discards; ctrl-l, demo://slow?åäö, Enter"
  key -k Escape
  key -M ctrl l -m ctrl
  key 'demo://slow?åäö'
  key -k Return
  shot 07-slow-opened 1
  check "the typed address opens in the third tab" "$(shows_tab 3)" "$(tabs_now)"
  step "click the page, type hej åäö into it"
  click 640 400
  key 'hej åäö'
  shot 08-page-typed-into

  step "resize the output to 1000x700: the slow page's frame is late"
  swaymsg -q output HEADLESS-1 resolution 1000x700
  layout_w=1000 layout_h=700
  shot 09-resized-slow-fallback 0.15
  shot 10-resized-slow-frame 1
  step "resize storm: 20 sizes"
  for i in $(seq 20); do
    swaymsg -q output HEADLESS-1 resolution $((800 + i * 20))x$((600 + i * 10)); sleep 0.05
  done
  swaymsg -q output HEADLESS-1 resolution 1280x800
  layout_w=1280 layout_h=800
  sleep 1.5
  # The host's bound: 3 buffers of the current size and at most 2 retiring generations.
  check "buffers stay bounded through the storm (peaks)" \
    "$(diag "0 if d['peaks']['max_target_buffers']<=9 and d['peaks']['max_retiring_generations']<=2 else 1")" \
    "$(diag "d['peaks']['max_target_buffers'], d['peaks']['max_retiring_generations'], d['peaks']['max_buffer_bytes']") (most buffers of one target, retiring generations, bytes of all, at any time)"
  check "and the old ones are released after it" \
    "$(diag "0 if all(x['buffers']<=3 and x['retiring_generations']==0 for x in t) else 1")" \
    "$(diag "max(x['buffers'] for x in t), max(x['retiring_generations'] for x in t)") (most buffers, retiring generations now)"

  step "scale 1.5"
  swaymsg -q output HEADLESS-1 scale 1.5
  layout_w=853 layout_h=533
  sleep 1
  key -M alt 3 -m alt
  shot 11-scale-150-slow 1
  check "buffers follow the scale" \
    "$(diag "0 if all(x['buffer_width']==int(x['width']*1.5+0.5) and x['scale']==180 for x in t if x['mapped']) else 1")" \
    "$(diag "[(x['role'], x['width'], x['buffer_width']) for x in t if x['mapped']]")"
  step "back to the resize page, pointer at layout (400, 300): page-local (400, 216), buffer (600, 324)"
  key -M alt 1 -m alt
  key -M ctrl l -m ctrl
  key 'demo://resize'
  key -k Return
  sleep 0.5
  point 400 300
  shot 12-scale-150-resize-pointer
  found=$(crosshair 12-scale-150-resize-pointer 600 450)
  check "the pointer is where the page draws it at 150 %" "${found%% *}" "layout (400, 300) = output (600, 450): ${found#* }"
  swaymsg -q output HEADLESS-1 scale 1
  layout_w=1280 layout_h=800
  sleep 0.5

  step "demo://error in the second tab: the navigation fails and the animation stays"
  key -M alt 2 -m alt
  key -M ctrl l -m ctrl
  key 'demo://error'
  key -k Return
  shot 13-error-page-stays
  check "a failed navigation keeps the page and says why" \
    "$(( $(diag "0 if d['status']=='error' else 1") + $(shows_tab 2) ))" "$(diag "d['status']") in the status strip; $(tabs_now)"
  key -M alt 1 -m alt
  step "demo://crash, click it: the view fails; F5 reloads it"
  key -M ctrl l -m ctrl
  key 'demo://crash'
  key -k Return
  sleep 0.5
  click 640 400
  shot 14-crashed
  check "a crashed view stays and the status strip says why" \
    "$(( $(diag "0 if d['status']=='error' else 1") + $(shows_tab 1) ))" "$(diag "d['status']"); $(tabs_now)"
  key -k F5
  shot 15-reloaded
  check "F5 recovers it" "$(( $(diag "0 if d['status']!='error' else 1") + $(shows_tab 1) ))" \
    "$(diag "d['status']"); $(tabs_now)"

  step "idle: the pattern tab, nothing happening"
  key -M alt 2 -m alt
  key -M alt 1 -m alt
  key -M ctrl l -m ctrl
  key 'demo://pattern'
  key -k Return
  point 640 790
  sleep 1.5
  before=$(diag "c['wakeups'], c['page_frames_presented'], c['chrome_paints'], c['iterations']")
  sleep 3
  after=$(diag "c['wakeups'], c['page_frames_presented'], c['chrome_paints'], c['iterations']")
  wakeups=$(python3 -c "a=$before; b=$after; print(b[0]-a[0])")
  iterations=$(python3 -c "a=$before; b=$after; print(b[3]-a[3])")
  work=$(python3 -c "a=$before; b=$after; print(b[1]-a[1], b[2]-a[2])")
  # The one wakeup is the signal that asked for the second report.
  check "idle: no wakeups in 3 s" "$([[ $wakeups -le 1 ]]; echo $?)" "$wakeups wakeup(s), the report's own included"
  check "idle: no loop iterations in 3 s" "$([[ $iterations -le 2 ]]; echo $?)" "$iterations iteration(s), the report's own included"
  check "idle: nothing painted" "$([[ $work == '0 0' ]]; echo $?)" "page frames, chrome paints: $work"
  shot 16-idle-pattern 0
  # The chrome's surfaces are targets by name (the chrome API); through the storm and the scale
  # changes above, none held more than the host's 3 buffers.
  check "no chrome target held more than 3 buffers" \
    "$(diag "0 if d['peaks']['max_chrome_buffers']<=3 else 1")" \
    "$(diag "d['peaks']['max_chrome_buffers']") at most, in one of the chrome's targets"

  step "ctrl-q quits"
  key -M ctrl q -m ctrl
  wait "$sig_pid"; code=$?
  check "ctrl-q exits cleanly" "$code" "exit code $code"
  session=$out/state/sighurt/session.toml
  check "the session lists the tabs" \
    "$(grep -c 'demo://' "$session" | awk '{print ($1 >= 2) ? 0 : 1}')" \
    "$(grep -o 'demo://[a-z]*' "$session" | tr '\n' ' ')"
  check "the address typed with å, ä, ö was opened" \
    "$(grep -Eq '"demo://slow\?(åäö|%C3%A5%C3%A4%C3%B6)"' "$session"; echo $?)" "$(grep -o 'demo://slow[^"]*' "$session")"
  check "hej åäö typed into the page reached it" "$(grep -q 'title = ".* · hej åäö"' "$session"; echo $?)" \
    "$(grep -o 'title = ".*hej.*"' "$session")"
  check "diagnostics written at exit" \
    "$(python3 -c "import json; d=json.load(open('$out/diag.json')); print(0 if d['exit'] else 1)")" "exit=true"
  ;;

close)
  start_sig demo://animation
  step "swaymsg kill: the compositor asks the window to close"
  swaymsg -q '[app_id=sighurt] kill'
  wait "$sig_pid"; code=$?
  check "a close request quits cleanly" "$code" "exit code $code"
  check "the session was saved" "$(grep -q 'demo://animation' "$out/state/sighurt/session.toml"; echo $?)" "session.toml"
  step "restart: the saved tab comes back"
  start_sig
  shot 01-restored
  check "the saved tab is restored" "$(diag "0 if sum(1 for x in t if x['role']=='view')==1 else 1")" "one demo view"
  kill -TERM "$sig_pid"
  wait "$sig_pid"; code=$?
  check "SIGTERM quits cleanly" "$code" "exit code $code"
  ;;

config)
  start_sig demo://pattern
  shown_page="0 if any(x['role']=='page' and x['shown'] for x in t) else 1"
  step "alt-9 is bound to nothing yet"
  key -M alt 9 -m alt
  shot 00-unbound-alt-9-types-nothing
  check "an unbound key does nothing" "$(diag "1 - ($shown_page)")" "the pattern page stays"
  step "bind alt-9 to tab.new: the file is read again"
  cp "$out/config/sighurt/config.toml" "$out/valid.toml"
  printf '"alt-9" = "tab.new"\n' >> "$out/valid.toml"
  sed -i 's/^version = 1$/version = 1\n[ui.colors]\ntab = "#7c3aed"/' "$out/valid.toml"
  cp "$out/valid.toml" "$out/config/sighurt/config.toml"
  sleep 0.5
  key -M alt 9 -m alt
  check "a new binding applies at once" "$(diag "$shown_page")" "alt-9 opened a new tab on the home page"
  shot 01-reloaded-with-new-binding-and-tab-color
  step "the first tab, x typed into its page: the page's status text shows"
  key -M alt 1 -m alt
  key x
  check "the page's status text shows" "$(diag "0 if d['status']=='page' else 1")" "$(diag "d['status']")"
  step "an invalid file: an unknown key"
  printf 'version = 1\nbogus = 1\n' > "$out/config/sighurt/config.toml"
  sleep 0.5
  shot 02-invalid-configuration-notice
  check "the notice comes before the page's status text" "$(diag "0 if d['status']=='notice' else 1")" "$(diag "d['status']")"
  key x
  check "and stays there while the page sets its status again" "$(diag "0 if d['status']=='notice' else 1")" "$(diag "d['status']")"
  key -M alt 2 -m alt
  key -M alt 1 -m alt
  check "an invalid file keeps the configuration in use" "$(diag "1 - ($shown_page)")" "alt-2, alt-1 still switch tabs"
  sleep 5
  check "5 s later the page's status text shows again" "$(diag "0 if d['status']=='page' else 1")" "$(diag "d['status']")"
  step "an unknown color name: the core checks the names the chrome has"
  sed 's/^tab = /tabz = /' "$out/valid.toml" > "$out/config/sighurt/config.toml"
  sleep 0.5
  shot 03-unknown-color-notice
  key -M alt 9 -m alt
  check "an unknown color keeps the configuration in use" "$(diag "$shown_page")" "alt-9 still opens a tab"
  check "every reload was read" "$(diag "0 if c['config_reloads']>=3 else 1")" "$(diag "c['config_reloads']") reloads"
  kill -TERM "$sig_pid"
  wait "$sig_pid"
  ;;

example)
  # The default keymap, the example configuration (sighurt-config-example): no [keys], no [input].
  cat > "$out/config/sighurt/config.toml" <<'CONF'
version = 1
[engines]
default = "demo"
[routing.demo]
schemes = ["demo"]
CONF
  start_sig demo://resize
  tab_count="len(d['tabs'])"
  indicator="d['keymap_indicator']"
  check "the configuration is valid: no notice" "$(diag "0 if d['status']!='notice' else 1")" "$(diag "d['status']")"
  step "t opens a tab"
  key t
  check "t is tab.new" "$(diag "0 if $tab_count==2 and d['active_tab']==2 else 1")" "$(diag "$tab_count, d['active_tab']") (views, active tab)"
  step "alt-1: the first tab (Always bindings work in the address line the new tab has); Escape, then t: insert mode passes t to the page"
  key -M alt 1 -m alt
  check "alt-1 shows the first tab" "$(shows_tab 1)" "$(tabs_now)"
  key -k Escape
  key t
  check "after Escape, t opens no tab" "$(diag "0 if $tab_count==2 else 1")" "$(diag "$tab_count") views"
  check "the indicator reads INSERT MODE" "$(diag "0 if $indicator=='INSERT MODE' else 1")" "$(diag "$indicator")"
  shot 01-insert-mode-indicator
  step "hej in insert mode reaches the page; Escape returns to normal mode"
  key hej
  key -k Escape
  check "the indicator is gone in normal mode" "$(diag "0 if $indicator is None else 1")" "$(diag "$indicator")"
  step "z and Backspace in normal mode: taken, and the page gets neither (the title check at the end)"
  key z
  key -k BackSpace
  step "alt-2: the second tab; : opens the command line with a colon in it; t, bound in normal mode, types there"
  key -M alt 2 -m alt
  check "alt-2 shows the second tab" "$(diag "0 if d['active_tab']==2 else 1")" "$(tabs_now)"
  key :
  key 'page.open demo://pattern'
  shot 02-command-line-typed
  key -k Return
  check "t typed into the line opened no tab" "$(diag "0 if $tab_count==2 else 1")" "$(diag "$tab_count") views"
  step ":chrome.nope: the chrome has no such command"
  key :
  key 'chrome.nope'
  key -k Return
  shot 03-chrome-lacks-the-command
  check "a chrome command the chrome lacks gets a notice" "$(diag "0 if d['status']=='notice' else 1")" "$(diag "d['status']")"
  step "the side buttons: back over the tab strip, forward over the page ([input.buttons]' defaults)"
  key :
  key 'page.open demo://resize'
  key -k Return
  sleep 0.5
  history="d['tabs'][1]['can_go_back'], d['tabs'][1]['can_go_forward']"
  check "a second page in the second tab" "$(diag "0 if ($history)==(True, False) else 1")" "$(diag "$history") (back, forward)"
  point 1000 20
  echo click side >&3
  sleep 0.5
  check "the back button over the chrome goes back" "$(diag "0 if ($history)==(True, True) else 1")" \
    "$(diag "$history") (back, forward)"
  point 640 400
  echo click extra >&3
  sleep 0.5
  check "the forward button over the page goes forward" "$(diag "0 if ($history)==(True, False) else 1")" \
    "$(diag "$history") (back, forward)"
  step "Escape, then x: insert mode passes x on; Escape again, then x closes the tab"
  key -k Escape
  key x
  check "in insert mode x closes nothing" "$(diag "0 if $tab_count==2 else 1")" "$(diag "$tab_count") views"
  key -k Escape
  key x
  check "x closes the second tab" "$(diag "0 if $tab_count==1 and d['active_tab']==1 else 1")" "$(diag "$tab_count, d['active_tab']") (views, active tab)"
  step ":tab.new demo://pattern opens a tab on that page; :tab.move left puts it first"
  key :
  key 'tab.new demo://pattern'
  key -k Return
  sleep 0.5
  check ":tab.new with an address opens it in a new tab" \
    "$(diag "0 if $tab_count==2 and d['active_tab']==2 and d['tabs'][1]['engine']=='demo' else 1")" \
    "$(diag "$tab_count, d['active_tab'], d['tabs'][1]['engine']") (tabs, active tab, its engine)"
  key :
  key 'tab.move left'
  key -k Return
  check ":tab.move left moves the selected tab, which stays selected" \
    "$(diag "0 if $tab_count==2 and d['active_tab']==1 else 1")" "$(diag "$tab_count, d['active_tab']") (tabs, active tab)"
  step "x closes the pattern tab, u reopens it at the end, :tab.move left puts it first again"
  key x
  check "x closes the pattern tab" "$(diag "0 if $tab_count==1 else 1")" "$(diag "$tab_count") tabs"
  key u
  sleep 0.5
  check "u (tab.reopen) brings it back, selected, at the end" \
    "$(diag "0 if $tab_count==2 and d['active_tab']==2 and d['tabs'][1]['engine']=='demo' else 1")" \
    "$(diag "$tab_count, d['active_tab'], d['tabs'][1]['engine']") (tabs, active tab, its engine)"
  key :
  key 'tab.move left'
  key -k Return
  step "find in page on demo://pattern: :page.find page, n and N; / opens the find field, Enter keeps the search, Escape ends it"
  find="d['tabs'][d['active_tab']-1]['find']"
  key :
  key 'page.find page'
  key -k Return
  sleep 0.3
  check ":page.find finds the page's three matches, the first selected" \
    "$(diag "0 if ($find or {}).get('total')==3 and $find['current']==1 else 1")" "$(diag "$find")"
  key n
  check "n (page.find-next) selects the second" "$(diag "0 if ($find or {}).get('current')==2 else 1")" "$(diag "$find")"
  # Shift+N, as a keyboard sends it: wtype types "N" as a key of its own, without Shift.
  key -M shift n -m shift
  check "N (page.find-previous) selects the first again" "$(diag "0 if ($find or {}).get('current')==1 else 1")" "$(diag "$find")"
  key -M shift n -m shift
  check "N again wraps around to the third" "$(diag "0 if ($find or {}).get('current')==3 else 1")" "$(diag "$find")"
  key /
  key Press
  shot 04-find-field
  check "/ opens the find field, which searches as it is typed (smart case: one match)" \
    "$(diag "0 if ($find or {}).get('total')==1 else 1")" "$(diag "$find")"
  key -k Return
  key n
  check "Enter keeps the search and gives the page the keyboard: n moves in it, wrapping" \
    "$(diag "0 if ($find or {}).get('total')==1 and $find['current']==1 else 1")" "$(diag "$find")"
  shot 05-find-kept
  key /
  key -k Escape
  check "Escape in the find field ends the search" "$(diag "0 if $find is None else 1")" "$(diag "$find")"
  step "q quits"
  key q
  wait "$sig_pid"; code=$?
  check "q exits cleanly" "$code" "exit code $code"
  session=$out/state/sighurt/session.toml
  check "only what insert mode passed (t, hej) reached the page; normal mode's z and Backspace did not" \
    "$(grep -q 'title = "Demo: resize · thej"$' "$session"; echo $?)" "$(grep -o 'title = .*' "$session" | tr '\n' ' ')"
  entries=$(grep -o 'entries = .*' "$session" | tr '\n' ' ')
  check "the session saves the reopened, moved tab first" \
    "$([[ $entries == 'entries = ["demo://pattern"] entries = ["demo://resize"] ' ]]; echo $?)" "$entries"
  ;;

settings)
  session=$out/state/sighurt/session.toml
  config=$out/config/sighurt/config.toml
  # until_session SECONDS EXPR: asks probe.py about the session file every 0.25 s until its
  # verdict holds, for at most SECONDS; prints its last answer, "0 detail" or "1 detail".
  until_session() {
    local end=$((SECONDS + $1)) reply
    while :; do
      reply=$(python3 apps/sighurt-browser/tests/probe.py session "$session" "$2" 2>&1)
      [[ $reply == 0* || $SECONDS -ge $end ]] && break
      sleep 0.25
    done
    echo "$reply"
  }
  # sess NAME SECONDS EXPR: a check on the session file.
  sess() { local r; r=$(until_session "$2" "$3"); check "$1" "${r%% *}" "${r#* }"; }
  # run COMMAND: types ":COMMAND" into the address line and runs it.
  run() { key -M ctrl l -m ctrl; key ":$1"; key -k Return; }
  zooms="[t['zoom'] for t in s['tabs']]"
  sed -i 's/^version = 1$/version = 1\nzoom = 1.25/' "$config"
  start_sig demo://pattern
  step "zoom = 1.25: the first tab and a new one start at it; zoom in, then reset"
  key -M ctrl t -m ctrl
  sess "new tabs start at the configured zoom" 5 "$zooms==[1.25, 1.25], $zooms"
  run page.zoom-in
  sess "page.zoom-in takes the next step" 5 "$zooms==[1.25, 1.5], $zooms"
  run page.zoom-reset
  sess "page.zoom-reset returns to the configured zoom" 5 "$zooms==[1.25, 1.25], $zooms"
  step "zoom = 0.9, loaded while sig runs: open tabs keep theirs, a new tab starts at it"
  sed -i 's/^zoom = 1.25$/zoom = 0.9/' "$config"
  sleep 0.5
  key -M ctrl t -m ctrl
  sess "a reload leaves open tabs' zoom; new tabs take the new one" 5 "$zooms==[1.25, 1.25, 0.9], $zooms"

  step ":page.open-in demo demo://resize in the first tab; then servo, not in this build"
  key -M alt 1 -m alt
  run 'page.open-in demo demo://resize'
  sess "page.open-in opens the address in the engine named" 5 "url(1)=='demo://resize', url(1)"
  check "and the tab shows it" "$(shows_tab 1)" "$(tabs_now)"
  run 'page.open-in servo https://example.com/'
  shot 01-open-in-servo-not-in-this-build
  check "page.open-in an engine the build lacks says why, in the tab" \
    "$(( $(diag "0 if d['status']=='error' else 1") + $(shows_tab 1) ))" "$(diag "d['status']"); $(tabs_now)"
  step ":page.open-in demo on the third tab's sig://home: sig: pages open in no engine"
  key -M alt 3 -m alt
  run 'page.open-in demo'
  shot 02-open-in-on-home
  check "a tab's error on its sig: page is in the status strip" \
    "$(diag "0 if d['active_tab']==3 and d['status']=='error' and d['tabs'][2]['error'] else 1")" \
    "$(diag "(d['active_tab'], d['status'], d['tabs'][2]['error'])")"

  step "[engines.demo] storage: the demo engine can't honor it, so the file is refused"
  cp "$config" "$out/valid.toml"
  printf '[engines.demo]\nstorage = "ephemeral"\n' >> "$config"
  sleep 0.5
  check "an engine setting the engine can't honor is a problem, and says so" \
    "$(grep -q "\[engines.demo\] storage: the demo engine can't honor it" "$out/sig.log"; echo $?)" \
    "$(grep -o '\[engines.demo\] storage: .*' "$out/sig.log" | head -1)"
  check "and the configuration in use stays: a notice" "$(diag "0 if d['status']=='notice' else 1")" "$(diag "d['status']")"
  cp "$out/valid.toml" "$config"
  sleep 0.5

  step "ctrl-q: the session holds the three tabs"
  key -M ctrl q -m ctrl
  wait "$sig_pid"; code=$?
  check "ctrl-q exits cleanly" "$code" "exit code $code"
  sess "the session holds the three tabs" 1 "len(s['tabs'])==3, $zooms"
  cp "$session" "$out/session-saved.toml"

  step "[session] restore = false: the home page, and the file left as it is"
  printf '[session]\nrestore = false\n' >> "$config"
  start_sig
  check "the saved tabs are not restored: one tab, the home page" \
    "$(diag "0 if len(d['tabs'])==1 and not [x for x in t if x['role']=='view'] else 1")" \
    "$(diag "len(d['tabs'])") tab(s), $(diag "len([x for x in t if x['role']=='view'])") view(s)"
  key -M ctrl t -m ctrl
  sleep 1.5
  check "a change to the tabs writes nothing" "$(cmp -s "$session" "$out/session-saved.toml"; echo $?)" "cmp with the saved session"
  kill -TERM "$sig_pid"
  wait "$sig_pid"; code=$?
  check "SIGTERM exits cleanly" "$code" "exit code $code"
  check "and quitting writes nothing" "$(cmp -s "$session" "$out/session-saved.toml"; echo $?)" "cmp with the saved session"

  step "restore = true again, while sig runs: the tabs as they are now are saved"
  start_sig
  key -M ctrl t -m ctrl
  sed -i 's/^restore = false$/restore = true/' "$config"
  sess "turning restore on saves the tabs at once" 5 "len(s['tabs'])==2, len(s['tabs'])"
  kill -TERM "$sig_pid"
  wait "$sig_pid"
  ;;

history)
  url=https://www.example.com/page
  history=$out/state/sighurt/history.toml
  mkdir -p "$out/state/sighurt"
  now=$(date +%s)
  printf 'version = 1\n[[visits]]\nurl = "%s"\ntitle = "Example"\nlast = %s\ncount = 3\n[[visits]]\nurl = "https://example.org/older"\ntitle = "Older"\nlast = %s\ncount = 1\n' \
    "$url" "$now" "$((now - 60))" > "$history"
  printf '"ctrl-h" = "history.clear"\n' >> "$out/config/sighurt/config.toml"
  # band NAME: a screenshot of the toolbar's band (rows 36 to 90, where the address line is).
  band() { sleep 0.4; grim -t ppm "$out/$1.ppm"; step "screenshot $1"; }
  # same A B: 0 if the address band of screenshots A and B is the same, then how many differ.
  same() {
    python3 - "$out/$1.ppm" "$out/$2.ppm" <<'PY'
import re, sys
def load(path):
    data = open(path, 'rb').read()
    m = re.match(rb'P6\s+(\d+)\s+(\d+)\s+\d+\s', data)
    return int(m[1]), data[m.end():]
(w, a), (_, b) = load(sys.argv[1]), load(sys.argv[2])
rows = range(36, 90)
differing = sum(1 for y in rows for x in range(w) if a[3 * (y * w + x):3 * (y * w + x) + 3] != b[3 * (y * w + x):3 * (y * w + x) + 3])
print(0 if differing == 0 else 1, f'{differing} pixels differ in the address band')
PY
  }
  start_sig demo://pattern
  step "type exa: the rest of $url shows after the caret"
  key -M ctrl l -m ctrl
  key exa
  band 01-completion
  key -k Escape
  key -M ctrl l -m ctrl
  key exa
  key -k Left
  key -k Right
  band 02-completion-again
  r=$(same 01-completion 02-completion-again); check "the completion comes back with the caret at the end" "${r%% *}" "${r#* }"
  step "Tab: the line is $url, as typing it whole shows it"
  key -k Tab
  band 03-taken
  key -k Escape
  key -M ctrl l -m ctrl
  key "$url"
  band 04-typed
  r=$(same 03-taken 04-typed); check "Tab makes the line the exact address" "${r%% *}" "${r#* }"
  step "Enter on the taken address opens it (the demo engine can't, so the tab says so)"
  key -k Escape
  key -M ctrl l -m ctrl
  key exa
  key -k Tab
  key -k Return
  sleep 0.5
  check "Enter opens the address taken: the tab's error is the demo engine's" \
    "$(diag "0 if d['status']=='error' else 1")" "$(diag "d['status']")"
  check "nothing was recorded (only http and https pages are)" "$(diag "0 if c['visits_recorded']==0 else 1")" \
    "visits_recorded $(diag "c['visits_recorded']")"
  step "ctrl-h (history.clear) while a completion shows: it goes at once, and so does the file's"
  key -M ctrl l -m ctrl
  key exa
  band 06-before-clear
  key -M ctrl h -m ctrl
  band 07-cleared
  r=$(same 06-before-clear 07-cleared); check "history.clear takes the completion away" "$([[ ${r%% *} == 1 ]]; echo $?)" "${r#* }"
  key -k Escape
  # "At once" is without the 30 s save delay: the writer's fsync can take a while on a busy disk.
  for _ in $(seq 50); do grep -q 'example' "$history" || break; sleep 0.1; done
  check "and empties the file at once" "$(grep -q 'example' "$history"; [[ $? == 1 ]]; echo $?)" "$(wc -c < "$history") bytes"
  check "which stays private" "$([[ $(stat -c %a "$history") == 600 ]]; echo $?)" "mode $(stat -c %a "$history")"
  key -M ctrl q -m ctrl
  wait "$sig_pid"; code=$?
  check "ctrl-q exits cleanly" "$code" "exit code $code"
  check "a history save was counted" "$(python3 -c "import json; print(0 if json.load(open('$out/diag.json'))['counters']['history_saves']>=1 else 1)")" "history_saves"
  ;;

fullscreen)
  # The example configuration (f11, ":", Escape), then `bindings` with Escape unbound.
  cat > "$out/config/sighurt/config.toml" <<'CONF'
version = 1
[engines]
default = "demo"
[routing.demo]
schemes = ["demo"]
CONF
  fs="d['fullscreen']['wanted'], d['fullscreen']['window'], d['fullscreen']['page']"
  page_size="[(x['width'], x['height']) for x in t if x['role']=='view' and x['shown']]"
  chrome_up="sorted(x['role'] for x in t if x['role'] in ('chrome', 'status', 'page') and x['mapped'])"
  # until_diag SECONDS EXPR: asks for the diagnostics every 0.2 s until EXPR holds, for at
  # most SECONDS; prints 0 or 1.
  until_diag() {
    local end=$((SECONDS + $1))
    while :; do
      [[ $(diag "1 if ($2) else 0") == 1 ]] && { echo 0; return; }
      [[ $SECONDS -ge $end ]] && { echo 1; return; }
      sleep 0.2
    done
  }
  start_sig demo://pattern
  check "windowed at the start" "$(diag "0 if ($fs)==(False, False, False) else 1")" "$(diag "$fs") (wanted, window, page)"
  windowed=$(diag "$page_size")
  step "f11: the window's fullscreen"
  key -k F11
  check "f11 makes the window fullscreen" "$(until_diag 5 "($fs)==(True, True, False)")" "$(diag "$fs")"
  sleep 0.5
  shot 01-f11-fullscreen
  check "the page fills the output" "$(diag "0 if $page_size==[(1280, 800)] else 1")" "$(diag "$page_size") (windowed: $windowed)"
  check "the chrome hides" "$(diag "0 if $chrome_up==[] else 1")" "$(diag "$chrome_up")"
  step ": opens the command line, shown over the page"
  key :
  sleep 0.5
  shot 02-command-line-over-the-page
  check ": shows the chrome" "$(diag "0 if 'chrome' in $chrome_up else 1")" "$(diag "$chrome_up")"
  check "the page keeps the whole output" "$(diag "0 if $page_size==[(1280, 800)] else 1")" "$(diag "$page_size")"
  step "a command that answers with a notice: the status shows, then hides"
  key 'page.exit-fullscreen'
  key -k Return
  sleep 0.5
  shot 03-notice-in-fullscreen
  check "a notice shows the status surface" \
    "$(diag "0 if d['status']=='notice' and 'status' in $chrome_up else 1")" "$(diag "d['status'], $chrome_up")"
  check "the notice gives way and the chrome hides again" "$(until_diag 8 "$chrome_up==[]")" "$(diag "d['status'], $chrome_up")"
  step "f11 again: windowed"
  key -k F11
  check "f11 leaves fullscreen" "$(until_diag 5 "($fs)==(False, False, False)")" "$(diag "$fs")"
  check "the page is where it was" "$(diag "0 if $page_size==$windowed else 1")" "$(diag "$page_size") (before: $windowed)"

  step "demo://fullscreen: a click puts its element in fullscreen"
  key :
  key 'page.open demo://fullscreen'
  key -k Return
  sleep 1
  click 640 400
  check "the click's fullscreen is accepted" "$(until_diag 5 "($fs)==(False, True, True)")" "$(diag "$fs")"
  sleep 0.3
  shot 04-page-fullscreen-notice
  check "the page fills the output" "$(diag "0 if $page_size==[(1280, 800)] else 1")" "$(diag "$page_size")"
  check "the notice says so, over the page" \
    "$(diag "0 if d['status']=='notice' and 'status' in $chrome_up else 1")" "$(diag "d['status'], $chrome_up")"
  step "Escape (the example's page.exit-fullscreen) leaves it, and the mode stays"
  key -k Escape
  check "Escape leaves the page's fullscreen" "$(until_diag 5 "($fs)==(False, False, False)")" "$(diag "$fs")"
  sleep 1
  check "the fullscreen notice is gone after Escape" "$(diag "0 if d['status']!='notice' else 1")" "$(diag "d['status']")"
  check "the chrome is back" "$(until_diag 5 "'chrome' in $chrome_up")" "$(diag "$chrome_up")"
  check "the keymap stays in normal mode" "$(diag "0 if d['keymap_indicator'] is None else 1")" "$(diag "d['keymap_indicator']")"
  check "the page is where it was" "$(diag "0 if $page_size==$windowed else 1")" "$(diag "$page_size")"
  shot 05-left-page-fullscreen

  step "demo://fullscreen-unasked: fullscreen without a click is refused"
  key :
  key 'page.open demo://fullscreen-unasked'
  key -k Return
  sleep 1.5
  check "a page's fullscreen without the user is refused" "$(diag "0 if ($fs)==(False, False, False) else 1")" "$(diag "$fs")"
  shot 06-unasked-refused
  key q
  wait "$sig_pid"; code=$?
  check "q exits cleanly" "$code" "exit code $code"

  step "bindings with no Escape: the core's own Escape leaves a page's fullscreen"
  cat > "$out/config/sighurt/config.toml" <<'CONF'
version = 1
[engines]
default = "demo"
[routing.demo]
schemes = ["demo"]
[session]
restore = false
[input]
keymap = "bindings"
[keys]
"f11" = "browser.fullscreen"
"ctrl-q" = "browser.quit"
"alt-1" = "tab.select 1"
"alt-2" = "tab.select 2"
CONF
  start_sig demo://fullscreen demo://pattern
  key -M alt 1 -m alt
  click 640 400
  check "the click's fullscreen is accepted" "$(until_diag 5 "($fs)==(False, True, True)")" "$(diag "$fs")"
  key -k Escape
  check "an unbound Escape leaves it" "$(until_diag 5 "($fs)==(False, False, False)")" "$(diag "$fs")"
  sleep 1
  check "the fullscreen notice is gone after an unbound Escape" "$(diag "0 if d['status']!='notice' else 1")" "$(diag "d['status']")"
  step "another tab ends a page's fullscreen"
  click 640 400
  check "fullscreen on a new click" "$(until_diag 5 "($fs)==(False, True, True)")" "$(diag "$fs")"
  key -M alt 2 -m alt
  check "another tab leaves it" "$(until_diag 5 "($fs)==(False, False, False)")" "$(diag "$fs")"
  sleep 1
  check "the fullscreen notice is gone after another tab" "$(diag "0 if d['status']!='notice' else 1")" "$(diag "d['status']")"
  key -M alt 1 -m alt
  step "f11 while a page is fullscreen leaves both"
  click 640 400
  check "fullscreen again on a new click" "$(until_diag 5 "($fs)==(False, True, True)")" "$(diag "$fs")"
  key -k F11
  check "f11 leaves the page's and the window's fullscreen" "$(until_diag 5 "($fs)==(False, False, False)")" "$(diag "$fs")"
  sleep 1
  check "the fullscreen notice is gone after f11" "$(diag "0 if d['status']!='notice' else 1")" "$(diag "d['status']")"
  step "the compositor ending the window's fullscreen"
  key -k F11
  check "f11 makes the window fullscreen" "$(until_diag 5 "($fs)==(True, True, False)")" "$(diag "$fs")"
  swaymsg -q fullscreen disable
  check "the compositor's exit resets the toggle" "$(until_diag 5 "($fs)==(False, False, False)")" "$(diag "$fs")"
  key -M ctrl q -m ctrl
  wait "$sig_pid"; code=$?
  check "ctrl-q exits cleanly" "$code" "exit code $code"
  ;;

ask|ask-line)
  chrome=standard
  [[ $scenario == ask-line ]] && chrome=line
  cat > "$out/config/sighurt/config.toml" <<CONF
version = 1
[engines]
default = "demo"
[routing.demo]
schemes = ["demo"]
[ui]
chrome = "$chrome"
CONF
  session=$out/state/sighurt/session.toml
  # title_is TITLE: whether the shown tab's current page has that title in the session file
  # (older pages of the tab have theirs too), waiting up to 6 s.
  title_is() {
    local want=${1//\'/\\\'} reply
    for _ in $(seq 60); do
      reply=$(python3 apps/sighurt-browser/tests/probe.py session "$session" \
        "seg(s['active'] + 1).get('title') == '$want'" 2>/dev/null)
      [[ $reply == 0* ]] && { echo 0; return; }
      sleep 0.1
    done
    echo 1
  }
  shown_titles() { grep -o 'title = ".*"' "$session" 2>/dev/null | tr '\n' ' '; }
  prompt_open() { diag "0 if [x for x in t if x['role']=='prompt' and x['mapped']] else 1"; }
  # open_page URL: the command line, into the shown tab: a new document with its own title.
  open_page() {
    key :
    key "page.open $1"
    key -k Return
    sleep 0.7
  }
  # ask URL: opens the page and clicks it, which makes it ask.
  ask() {
    open_page "$1"
    click 640 400
    sleep 0.6
  }
  # A title change alone does not save the session: selecting the one tab does, so the file
  # holds the page's title before it is read.
  answer() {
    key :
    key "tab.select 1"
    key -k Return
    check "$1" "$(title_is "$2")" "$2; titles: $(shown_titles)"
  }

  start_sig demo://pattern
  step "confirm: Enter"
  ask demo://ask-confirm
  check "a prompt surface is mapped for the confirm" "$(prompt_open)" "$(diag "[(x['role'], x['mapped'], x['width'], x['height']) for x in t if x['role'] not in ('view', 'retiring')]")"
  shot 01-confirm-open
  key -k Return
  answer "confirm: Enter answers yes" "answer: yes"
  check "the prompt is gone" "$([[ $(prompt_open) == 1 ]]; echo $?)" "no prompt surface mapped"
  step "confirm: Down, Enter"
  ask demo://ask-confirm
  key -k Down
  key -k Return
  answer "confirm: Down then Enter answers no" "answer: no"
  step "confirm: Escape (after a yes the title must change: reopen)"
  ask demo://ask-confirm
  key -k Return
  answer "confirm precondition: yes" "answer: yes"
  ask demo://ask-confirm
  key -k Escape
  answer "confirm: Escape answers no" "answer: no"

  step "prompt: type Bo over Ann"
  ask demo://ask-prompt
  shot 02-prompt-open
  key 'Bo'
  key -k Return
  answer "prompt: typing replaces the selected default" "answer: text Bo"

  step "alert: Enter"
  ask demo://ask-alert
  key -k Return
  answer "alert: Enter answers yes" "answer: yes"

  step "select: filter, Down, Enter"
  ask demo://ask-select
  shot 03-select-open
  key 'Option 1'
  shot 04-select-filtered
  key -k Down
  key -k Return
  answer "select: filtered to Option 1/10/11/12, Down, Enter picks index 9" "answer: choice 9"
  step "select: a click in the page cancels"
  ask demo://ask-select
  click 40 120
  answer "select: a click in the page cancels it" "answer: cancelled"
  check "and no prompt is left" "$([[ $(prompt_open) == 1 ]]; echo $?)" "no prompt surface"

  step "credentials: ann, Enter, secret, Enter"
  ask demo://ask-credentials
  shot 05-credentials-user
  key 'ann'
  key -k Return
  key 'secret'
  shot 06-credentials-password
  key -k Return
  answer "credentials: user ann, a six-byte password" "answer: credentials ann 6"
  check "the page's title never holds the password" "$(grep -q secret "$session"; echo $((1 - $?)))" "session file has no 'secret'"

  step "permission: Enter refuses, Up Enter allows"
  ask demo://ask-permission
  shot 07-permission-open
  key -k Return
  answer "permission: Enter on the first (Refuse) answers denied" "answer: denied"
  ask demo://ask-permission
  key -k Up
  key -k Return
  answer "permission: Up, Enter answers granted" "answer: granted"

  step "loop: three alerts answered, the fourth dismissed"
  open_page demo://ask-loop
  click 640 400
  sleep 0.6
  key -k Return
  sleep 0.4
  key -k Return
  sleep 0.4
  key -k Return
  answer "loop: the third answer is the last: the next alert is dismissed" "answer: cancelled"
  sleep 0.5
  check "the loop's notice is shown" "$(diag "0 if d['status']=='notice' else 1")" "$(diag "d['status']")"
  check "no prompt is left and the keyboard is back: a command line opens" \
    "$(prompt_open >/dev/null; [[ $(prompt_open) == 1 ]]; echo $?)" "no prompt surface"
  open_page demo://pattern
  check "the keyboard is the user's again: page.open works" "$(title_is 'Demo: pattern')" "$(shown_titles)"
  shot 08-after-loop

  step "later: asks after 2 s; the tab is switched away"
  open_page demo://ask-later
  click 640 400
  # Another tab in front while the page waits to ask; then it is closed and the page is back.
  key t
  key -k Escape
  sleep 3
  key x
  sleep 0.5
  check "the later question did not open a prompt" "$([[ $(prompt_open) == 1 ]]; echo $?)" "no prompt surface"
  answer "later: dismissed, the page's title says cancelled" "answer: cancelled"

  step "tab.pick: three tabs, b, a part of the third's address, Enter"
  open_page demo://pattern
  key :
  key 'tab.new demo://animation'
  key -k Return
  key :
  key 'tab.new demo://resize'
  key -k Return
  sleep 0.5
  key -M alt 1 -m alt
  sleep 0.3
  check "three tabs, the first shown" "$(diag "0 if d['active_tab']==1 and len(d['tabs'])>=3 else 1")" "$(tabs_now)"
  key b
  sleep 0.4
  shot 09-tab-pick
  check "b opens the tab picker" "$(prompt_open)" "prompt surface mapped"
  key 'resize'
  key -k Return
  sleep 0.6
  check "the picked (resize) tab is shown" "$(diag "0 if d['active_tab']==len(d['tabs']) else 1")" "$(tabs_now)"
  ;;
hints)
  # Link hints (docs/rewrite/hints-2026-11-29.md) in the window, with the standard chrome and the
  # line chrome: the demo engine's demo://hints page has eight targets at fixed places, so the
  # labels (the home row's alphabet asdfghjkl in document order: a is the first link, s the second,
  # d the link to sig://help, f the button, g the checkbox, h the field) and their pixels (a #ffd76e box at each target's top-left) can be checked.
  session=$out/state/sighurt/session.toml
  config=$out/config/sighurt/config.toml
  probe=$out/hintprobe.py
  cat > "$probe" <<'PY'
import re, sys
# hintprobe.py origin PPM: where the page's top-left is in the screenshot, from the red
#   link's (#ef4444, 40,40 in the page) first pixel: "X Y", or "none".
# hintprobe.py labels PPM X Y all|none|some X,Y ...: the label colour (#ffd76e) pixels in the
#   12x12 pixels at each page position's top-left; verdict, then the counts.
data = open(sys.argv[2], 'rb').read()
m = re.match(rb'P6\s+(\d+)\s+(\d+)\s+\d+\s', data)
w, h, px = int(m[1]), int(m[2]), data[m.end():]
if sys.argv[1] == 'origin':
    red = b'\xef\x44\x44'
    for y in range(h):
        row = px[3 * y * w:3 * (y + 1) * w]
        i = row.find(red)
        while i >= 0 and i % 3:
            i = row.find(red, i + 1)
        if i >= 0:
            print(i // 3 - 40, y - 40)
            sys.exit()
    print('none')
else:
    ox, oy, mode = int(sys.argv[3]), int(sys.argv[4]), sys.argv[5]
    yellow = b'\xff\xd7\x6e'
    counts = []
    for spec in sys.argv[6:]:
        tx, ty = map(int, spec.split(','))
        n = 0
        for y in range(oy + ty, oy + ty + 12):
            for x in range(ox + tx, ox + tx + 12):
                if 0 <= x < w and 0 <= y < h and px[3 * (y * w + x):3 * (y * w + x) + 3] == yellow:
                    n += 1
        counts.append(n)
    ok = {'all': all(n >= 20 for n in counts), 'none': not any(counts), 'some': any(n >= 20 for n in counts)}[mode]
    print(0 if ok else 1, counts)
PY
  # The targets' top-left corners in the page, nodes 101 to 108.
  corners=(40,40 40,90 40,140 240,40 240,90 240,140 260,180 40,420)
  until_diag() {
    local end=$((SECONDS + $1))
    while :; do
      [[ $(diag "1 if ($2) else 0") == 1 ]] && { echo 0; return; }
      [[ $SECONDS -ge $end ]] && { echo 1; return; }
      sleep 0.2
    done
  }
  hints_up="any(x['role']=='hints' for x in t)"
  # title_is TEXT: 0 once the saved session holds a title that starts with TEXT (5 s at most).
  title_is() {
    local end=$((SECONDS + 5))
    while :; do
      grep -q "title = \"$1" "$session" 2>/dev/null && { echo 0; return; }
      [[ $SECONDS -ge $end ]] && { echo 1; return; }
      sleep 0.25
    done
  }
  # labels_look MODE NAME: a screenshot's verdict on the label colour at the eight corners.
  labels_look() {
    grim -t ppm "$out/$2.ppm"
    python3 "$probe" labels "$out/$2.ppm" "$ox" "$oy" "$1" "${corners[@]}"
  }
  quiet() { until_diag 15 "d['status']!='notice'"; }
  tab_count="len(d['tabs'])"
  hints_round() {
    local chrome=$1 p=$1-
    rm -f "$session"
    {
      printf 'version = 1\n[engines]\ndefault = "demo"\n[routing.demo]\nschemes = ["demo"]\n'
      [[ $chrome == line ]] && printf '[ui]\nchrome = "line"\n'
    } > "$config"
    step "$chrome chrome: sig on demo://hints"
    start_sig demo://hints
    shot ${p}01-plain 0.5
    grim -t ppm "$out/${p}01-plain.ppm"
    read -r ox oy < <(python3 "$probe" origin "$out/${p}01-plain.ppm")
    check "[$chrome] the page's origin is found from its red link" "$([[ ${ox:-none} != none && -n ${oy:-} ]]; echo $?)" "page at ($ox, $oy)"
    check "[$chrome] hint mode off: no hints target, and no label colour in the page" \
      "$(( $(diag "0 if not ($hints_up) else 1") + $(labels_look none ${p}01-plain | cut -c1) ))" "$(diag "[x['role'] for x in t]")"
    check "[$chrome] the title counts no press yet" "$(title_is 'Hints: pressed 0, unchecked')" "$(grep -o 'title = .*' "$session" | tr '\n' ' ')"

    step "f: the labels appear"
    key f
    check "[$chrome] f makes a hints target" "$(until_diag 5 "$hints_up")" "$(diag "[(x['role'], x['width'], x['height']) for x in t]")"
    shot ${p}02-labels 0.5
    r=$(labels_look all ${p}02-labels)
    check "[$chrome] a label box sits at each of the eight targets' top-left corners" "${r%% *}" "label pixels at the corners: ${r#* }"
    check "[$chrome] hint mode leaves the key mode alone (no indicator)" "$(diag "0 if d['keymap_indicator'] is None else 1")" "$(diag "d['keymap_indicator']")"

    step "f, the button's label: the page counts one press and the labels go"
    key f
    check "[$chrome] the hints target is gone after a pick" "$(until_diag 5 "not ($hints_up)")" "$(diag "[x['role'] for x in t]")"
    shot ${p}03-after-pick 0.3
    check "[$chrome] no label colour is left on the page" "$(labels_look none ${p}03-after-pick | cut -c1)" "page after the pick"

    step "f, Escape: nothing is pressed"
    key f
    check "[$chrome] f again shows the labels" "$(until_diag 5 "$hints_up")" "hints target"
    key -k Escape
    check "[$chrome] Escape removes the hints target" "$(until_diag 5 "not ($hints_up)")" "$(diag "[x['role'] for x in t]")"
    sleep 0.5
    check "[$chrome] Escape gave no INSERT MODE (hint mode took it)" "$(diag "0 if d['keymap_indicator'] is None else 1")" "$(diag "d['keymap_indicator']")"

    step "f, z (no label has it), then f: the typo is ignored and the label still works"
    key f
    check "[$chrome] f shows the labels" "$(until_diag 5 "$hints_up")" "hints target"
    key z
    sleep 0.3
    check "[$chrome] a letter no label has keeps the labels" "$(diag "0 if $hints_up else 1")" "$(diag "[x['role'] for x in t]")"
    shot ${p}04-after-typo 0.2
    key f
    check "[$chrome] and ends hint mode" "$(until_diag 5 "not ($hints_up)")" "$(diag "[x['role'] for x in t]")"

    step "F and a: demo:pattern opens in a new tab"
    key -M shift f -m shift
    check "[$chrome] F makes a hints target" "$(until_diag 5 "$hints_up")" "hints target"
    shot ${p}05-labels-tab 0.3
    key a
    check "[$chrome] F then the first link's label opens a second tab, selected, on the demo engine" \
      "$(until_diag 5 "$tab_count==2 and d['active_tab']==2 and d['tabs'][1]['engine']=='demo'")" "$(diag "$tab_count, d['active_tab'], d['tabs'][1]['engine']") (tabs, active tab, its engine)"
    check "[$chrome] and no hints target is left" "$(diag "0 if not ($hints_up) else 1")" "$(diag "[x['role'] for x in t]")"
    sleep 0.5
    check "[$chrome] the new tab holds demo:pattern (session)" "$(grep -qE 'demo:(//)?pattern"' "$session"; echo $?)" "$(grep -o 'entries = .*' "$session" | tr '\n' ' ')"
    # The session is written when the tab opens: its title is the page's then. Only the two label picks
    # (the first, and the one after the typo) pressed the button, so exactly two presses: not
    # Escape, not the typo, not the field's pick.
    check "[$chrome] the button was pressed exactly twice: by the pick, and by the pick after a typo" \
      "$(title_is 'Hints: pressed 2, unchecked')" "$(grep -o 'title = .*' "$session" | tr '\n' ' ')"
    key -M alt 1 -m alt
    check "[$chrome] alt-1 returns to the hints page" "$(shows_tab 1)" "$(tabs_now)"

    step "F and d, the link to sig://help: refused, no tab"
    quiet >/dev/null
    key -M shift f -m shift
    check "[$chrome] F shows labels again" "$(until_diag 5 "$hints_up")" "hints target"
    key d
    check "[$chrome] a page's link to sig://help is refused with a notice" \
      "$(until_diag 5 "d['status']=='notice' and $tab_count==2 and not ($hints_up)")" "$(diag "d['status'], $tab_count, $hints_up") (status, tabs, hints up)"
    shot ${p}06-refused 0.3

    step "y, l and a: the first link's address goes to the clipboard"
    quiet >/dev/null
    wl-copy sentinel
    sleep 0.3
    key y
    key l
    check "[$chrome] y l shows the labels of the links (copy)" "$(until_diag 5 "$hints_up")" "hints target"
    key a
    sleep 0.7
    clip=$(timeout 3 wl-paste --no-newline 2>&1)
    check "[$chrome] the clipboard holds the link's address" "$([[ $clip == demo:pattern ]]; echo $?)" "clipboard: $clip"
    check "[$chrome] and it said so in a notice, and ended hint mode" "$(until_diag 5 "d['status']=='notice' and not ($hints_up)")" "$(diag "d['status'], $hints_up")"

    step "f, h: the field's label focuses the text field; the mode stays NORMAL"
    quiet >/dev/null
    key f
    check "[$chrome] f shows the labels" "$(until_diag 5 "$hints_up")" "hints target"
    key h
    check "[$chrome] the field's label ends hint mode" "$(until_diag 5 "not ($hints_up)")" "$(diag "[x['role'] for x in t]")"
    sleep 0.4
    check "[$chrome] the key mode is still NORMAL and no tab opened" "$(diag "0 if d['keymap_indicator'] is None and $tab_count==2 and d['active_tab']==1 else 1")" "$(diag "d['keymap_indicator'], $tab_count, d['active_tab']")"

    step "f, then a click in the page: hint mode ends"
    key f
    check "[$chrome] f shows the labels" "$(until_diag 5 "$hints_up")" "hints target"
    click $((ox + 700)) $((oy + 500))
    check "[$chrome] a click ends hint mode" "$(until_diag 5 "not ($hints_up)")" "$(diag "[x['role'] for x in t]")"
    shot ${p}07-after-click 0.3
    check "[$chrome] no label colour is left after the click" "$(labels_look none ${p}07-after-click | cut -c1)" "page after the click"

    step "f, then the wheel over the page: hint mode ends"
    key f
    check "[$chrome] f shows the labels" "$(until_diag 5 "$hints_up")" "hints target"
    point $((ox + 700)) $((oy + 500))
    echo "scroll 2" >&3
    check "[$chrome] a scroll ends hint mode" "$(until_diag 5 "not ($hints_up)")" "$(diag "[x['role'] for x in t]")"

    step "f, then alt-2: the tab change ends hint mode and the key still selects the tab"
    key f
    check "[$chrome] f shows the labels" "$(until_diag 5 "$hints_up")" "hints target"
    key -M alt 2 -m alt
    check "[$chrome] alt-2 ends hint mode" "$(until_diag 5 "not ($hints_up)")" "$(diag "[x['role'] for x in t]")"
    check "[$chrome] and selects the second tab" "$(shows_tab 2)" "$(tabs_now)"
    key -M alt 1 -m alt
    check "[$chrome] alt-1 returns to the hints page" "$(shows_tab 1)" "$(tabs_now)"

    step "f, then a resize: hint mode ends"
    key f
    check "[$chrome] f shows the labels" "$(until_diag 5 "$hints_up")" "hints target"
    swaymsg -q output HEADLESS-1 resolution 1000x700
    layout_w=1000 layout_h=700
    check "[$chrome] a resize ends hint mode" "$(until_diag 5 "not ($hints_up)")" "$(diag "[x['role'] for x in t]")"
    swaymsg -q output HEADLESS-1 resolution 1280x800
    layout_w=1280 layout_h=800
    sleep 1

    step "a page without targets: a notice, no labels"
    key ':'
    key 'page.open demo://pattern'
    key -k Return
    sleep 1
    quiet >/dev/null
    key f
    check "[$chrome] f on a page with nothing to click says so and shows nothing" \
      "$(until_diag 5 "d['status']=='notice' and not ($hints_up)")" "$(diag "d['status'], $hints_up")"

    step "demo://hints-many: 2000 links, the answer is cut at 500"
    quiet >/dev/null
    key ':'
    key 'page.open demo://hints-many'
    key -k Return
    sleep 1.5
    quiet >/dev/null
    key f
    check "[$chrome] f on 2000 links shows labels and a notice for the cut answer" \
      "$(until_diag 8 "$hints_up and d['status']=='notice'")" "$(diag "d['status'], $hints_up")"
    shot ${p}08-many 0.5
    key -k Escape
    check "[$chrome] Escape ends it" "$(until_diag 5 "not ($hints_up)")" "$(diag "[x['role'] for x in t]")"

    step "demo://picture: y, i and a put the picture on the clipboard as a PNG"
    key ':'
    key 'page.open demo://picture'
    key -k Return
    sleep 1.5
    quiet >/dev/null
    python3 - "$out/$chrome-picture.png" <<'PY'
import base64, sys
url = "iVBORw0KGgoAAAANSUhEUgAAAAgAAAAGCAIAAABxZ0isAAAAGUlEQVR42mO4o6GhEXAHk2TAKgokGeigAwCVlTwBTYDvkQAAAABJRU5ErkJggg=="
open(sys.argv[1], "wb").write(base64.b64decode(url))
PY
    wl-copy sentinel
    sleep 0.3
    key y
    key i
    check "[$chrome] y i shows the labels of the pictures" "$(until_diag 5 "$hints_up")" "hints target"
    key a
    check "[$chrome] the pick ended hint mode and said what became of the copy" \
      "$(until_diag 8 "d['status']=='notice' and not ($hints_up)")" "$(diag "d['status'], $hints_up")"
    sleep 0.5
    types=$(timeout 3 wl-paste --list-types 2>&1)
    check "[$chrome] the clipboard offers image/png" "$([[ $types == *image/png* ]]; echo $?)" "types: $types"
    timeout 3 wl-paste --type image/png > "$out/$chrome-clip.png" 2>/dev/null
    check "[$chrome] and it is the page's PNG, byte for byte" "$(cmp -s "$out/$chrome-picture.png" "$out/$chrome-clip.png"; echo $?)" "$(wc -c < "$out/$chrome-clip.png") bytes"
    step "demo://picture: f labels its link (the picture is not clickable), Escape ends it"
    quiet >/dev/null
    key f
    check "[$chrome] f on the picture page shows labels" "$(until_diag 5 "$hints_up")" "hints target"
    key -k Escape
    check "[$chrome] Escape ends it" "$(until_diag 5 "not ($hints_up)")" "$(diag "[x['role'] for x in t]")"

    step "idle: with hints off nothing repaints under an animating page"
    key ':'
    key 'page.open demo://animation'
    key -k Return
    sleep 1.5
    before=$(diag "c['page_frames_presented'], c['chrome_paints']")
    sleep 2
    after=$(diag "c['page_frames_presented'], c['chrome_paints']")
    paints=$(python3 -c "a=$before; b=$after; print(b[1]-a[1])")
    frames=$(python3 -c "a=$before; b=$after; print(b[0]-a[0])")
    check "[$chrome] an animating page repaints no chrome and no hints target exists" \
      "$(( $([[ $paints == 0 && $frames -ge 30 ]]; echo $?) + $(diag "0 if not ($hints_up) else 1") ))" "$paints chrome paints, $frames page frames in 2 s"
    key q
    wait "$sig_pid"
    check "[$chrome] q exits cleanly" "$?" "exit"
  }
  hints_round standard
  hints_round line
  ;;

labels)
  # The experience's labels (tests/fixtures/experience.rs, compiled into sig-headless-labels), with each
  # renderer: a fixed line at the top, the tab's place, the mode and the zoom at the bottom, and
  # the insert mode over the page's top-right corner while it is on.
  if [[ ${SIG_SWAY_RENDERER:-} != gles2 ]]; then
    check "a GPU compositor for wgpu" 1 "sway runs ${SIG_SWAY_RENDERER:-?}; this scenario needs gles2"
    finish
  fi
  sed -i 's/^keymap = "bindings"/keymap = "example"/' "$out/config/sighurt/config.toml"
  cp "$out/config/sighurt/config.toml" "$out/base.toml"
  sig_bin=$tdir/debug/sig-headless-labels
  point 640 400
  roles="sorted(x['role'] for x in t if x['role'].startswith('label') and x['mapped'])"
  paints="c['chrome_paints'], c['paints_chrome'], c['paints_status'], c['paints_page']"
  for renderer in cpu wgpu vulkan; do
    step "── $renderer"
    { cat "$out/base.toml"; printf '[ui]\nrenderer = "%s"\n' "$renderer"; } > "$out/config/sighurt/config.toml"
    rm -rf "$out/state" && mkdir -p "$out/state"
    start_sig demo://animation demo://pattern demo://hints
    key -M alt 1 -m alt
    shot "$renderer-01-lines" 1
    check "$renderer: the two label lines are surfaces" \
      "$([[ $(diag "$roles") == "['label-1', 'label-3']" ]]; echo $?)" "$(diag "$roles")"
    before=$(diag "$paints")
    sleep 3
    after=$(diag "$paints")
    check "$renderer: the page animating under the labels paints no chrome" \
      "$([[ $before == "$after" ]]; echo $?)" "$before → $after (all, chrome, status, page)"
    key +
    sleep 0.5
    zoomed=$(diag "$paints")
    check "$renderer: a changed label paints only label surfaces" \
      "$(python3 -c "a=$after; b=$zoomed; print(0 if b[0]>a[0] and b[1:]==a[1:] else 1)")" \
      "$after → $zoomed (all, chrome, status, page)"
    shot "$renderer-02-zoomed"
    key -k Escape
    shot "$renderer-03-insert"
    check "$renderer: the insert layer shows in insert" \
      "$([[ $(diag "$roles") == "['label-1', 'label-2', 'label-3']" ]]; echo $?)" "$(diag "$roles")"
    key -k Escape
    sleep 0.5
    check "$renderer: and goes with it" \
      "$([[ $(diag "$roles") == "['label-1', 'label-3']" ]]; echo $?)" "$(diag "$roles")"
    # Link hints with the label lines: the host's overlay over the page, the lines kept.
    key -M alt 3 -m alt
    sleep 0.5
    key f
    sleep 0.5
    check "$renderer: hint labels show with the label lines" \
      "$(diag "0 if any(x['role']=='hints' for x in t) and $roles==['label-1', 'label-3'] else 1")" \
      "$(diag "[x['role'] for x in t if x['mapped']]")"
    shot "$renderer-04-hints"
    key -k Escape
    sleep 0.5
    check "$renderer: Escape takes the hint labels away and leaves the lines" \
      "$(diag "0 if not any(x['role']=='hints' for x in t) and $roles==['label-1', 'label-3'] else 1")" \
      "$(diag "[x['role'] for x in t if x['mapped']]")"
    echo "$renderer: $(diag "d['renderer']['name'], d['renderer']['fallbacks']")" >> "$out/renderers.txt"
    check "$renderer: drawn by $renderer, no fallback" \
      "$(diag "0 if d['renderer']['name']=='$renderer' and d['renderer']['fallbacks']==0 else 1")" \
      "$(diag "d['renderer']['name'], d['renderer']['fallbacks']")"
    key -M ctrl q -m ctrl
    wait "$sig_pid"; code=$?
    check "$renderer: quits cleanly" "$code" "exit code $code"
    grep -q panicked "$out/sig.log" && check "$renderer: no panic" 1 "see $renderer.log"
    mv "$out/sig.log" "$out/$renderer.log"
  done
  : > "$out/sig.log"
  ;;

renderers)
  if [[ ${SIG_SWAY_RENDERER:-} != gles2 ]]; then
    check "a GPU compositor for wgpu" 1 "sway runs ${SIG_SWAY_RENDERER:-?}; this scenario needs gles2"
    finish
  fi
  cp "$out/config/sighurt/config.toml" "$out/base.toml"
  point 640 400
  # run_renderer NAME RENDERER [SIG_RENDER_FAIL]: the steps, screenshots NAME-*.png, log
  # NAME.log, diagnostics NAME.json; checks what every renderer must do, and sets `report` to
  # the renderer's (name, frames, deferred, fallbacks, chrome_deferred, max_render_us, describe).
  run_renderer() {
    local name=$1 renderer=$2 fail=${3:-}
    step "── $name: [ui] renderer = \"$renderer\"${fail:+, SIG_RENDER_FAIL=$fail}"
    { cat "$out/base.toml"; printf '[ui]\nrenderer = "%s"\n' "$renderer"; } > "$out/config/sighurt/config.toml"
    rm -rf "$out/state" && mkdir -p "$out/state"
    swaymsg -q output HEADLESS-1 resolution 1280x800 scale 1
    if [[ -n $fail ]]; then export SIG_RENDER_FAIL=$fail; else unset SIG_RENDER_FAIL; fi
    start_sig demo://pattern sig://home
    unset SIG_RENDER_FAIL
    shot "$name-01-start" 1
    key -M alt 2 -m alt
    shot "$name-02-home"
    step "tab churn: the page surface hidden right after its frames, 10 times"
    for _ in $(seq 10); do
      wtype -M alt 1 -m alt; sleep 0.03
      wtype -M alt 2 -m alt; sleep 0.03
    done
    key -M alt 1 -m alt
    shot "$name-03-after-churn" 1
    # Shown again at the same size: a native surface kept its last frame across the hide.
    key -M alt 2 -m alt
    shot "$name-03b-home-again" 1
    key -M alt 1 -m alt
    step "resize storm, then a window with no room for the page, then back"
    for i in $(seq 10); do
      swaymsg -q output HEADLESS-1 resolution $((900 + i * 30))x$((600 + i * 15)); sleep 0.05
    done
    swaymsg -q output HEADLESS-1 resolution 1280x80
    sleep 0.5
    swaymsg -q output HEADLESS-1 resolution 1280x800
    shot "$name-04-restored" 1.5
    key -M alt 2 -m alt
    swaymsg -q output HEADLESS-1 scale 1.5
    shot "$name-05-home-150" 1.5
    step "scale storm: 1.25, 2, 1.75, 1.33 and 1 with the tab switched between them"
    for s in 1.25 2 1.75 1.33 1; do
      swaymsg -q output HEADLESS-1 scale $s; sleep 0.1
      wtype -M alt 1 -m alt; sleep 0.05
      wtype -M alt 2 -m alt; sleep 0.05
    done
    key -M alt 1 -m alt
    shot "$name-06-after-scales" 1
    sleep 1
    before=$(diag "c['wakeups'], c['chrome_paints']")
    sleep 3
    after=$(diag "c['wakeups'], c['chrome_paints']")
    check "$name: idle, no wakeups or chrome paints in 3 s" \
      "$(python3 -c "a=$before; b=$after; print(0 if b[0]-a[0]<=1 and b[1]==a[1] else 1)")" "$before → $after (wakeups, chrome paints)"
    report=$(diag "d['renderer']['name'], d['renderer']['frames'], d['renderer']['deferred'], d['renderer']['fallbacks'], c['chrome_deferred'], d['renderer']['max_render_us'], d['renderer']['describe']")
    echo "$name: $report" >> "$out/renderers.txt"
    key -M ctrl q -m ctrl
    wait "$sig_pid"; code=$?
    check "$name: quits cleanly" "$code" "exit code $code"
    grep -q panicked "$out/sig.log" && check "$name: no panic" 1 "see $name.log"
    mv "$out/sig.log" "$out/$name.log"
    mv "$out/diag.json" "$out/$name.json"
  }
  run_renderer cpu cpu
  check "cpu: the CPU renderer draws" "$(python3 -c "r=$report; print(0 if r[0]=='cpu' and r[1]>0 else 1)")" "$report"
  run_renderer wgpu wgpu
  check "wgpu: wgpu draws, no fallback" "$(python3 -c "r=$report; print(0 if r[0]=='wgpu' and r[1]>0 and r[3]==0 else 1)")" "$report"
  check "wgpu: the adapter is named after the first bind" \
    "$(grep -q 'chrome-renderer renderer=wgpu describe="wgpu 30 on Vulkan: [^t]' "$out/wgpu.log"; echo $?)" \
    "$(grep -o 'chrome-renderer renderer=wgpu describe=[^ ]* [^ ]* [^ ]* [^ ]* [^ ]*' "$out/wgpu.log" | tail -1)"
  check "wgpu: no chrome render failed" "$(grep -q "rendering the chrome's" "$out/wgpu.log"; [[ $? == 1 ]]; echo $?)" \
    "$(grep -c "rendering the chrome's" "$out/wgpu.log") failures in wgpu.log"
  run_renderer surface wgpu surface
  check "surface: a lost surface is bound again and wgpu stays" \
    "$(python3 -c "r=$report; print(0 if r[0]=='wgpu' and r[3]==0 else 1)")" "$report; $(grep -o "lost its surface.*" "$out/surface.log" | head -1)"
  run_renderer fallback wgpu device
  check "fallback: a failed device ends on the CPU renderer" \
    "$(python3 -c "r=$report; print(0 if r[0]=='cpu' and r[3]==1 else 1)")" "$report; $(grep -o 'chrome-renderer-fallback.*' "$out/fallback.log" | head -1)"
  run_renderer surface-twice wgpu surface,surface
  check "surface-twice: a surface lost again after it was bound again ends on the CPU renderer" \
    "$(python3 -c "r=$report; print(0 if r[0]=='cpu' and r[3]==1 else 1)")" "$report; $(grep -o 'chrome-renderer-fallback.*' "$out/surface-twice.log" | head -1)"
  # The Khronos validation layer on for the Vulkan runs (it logs to sig's output).
  export SIG_VULKAN_VALIDATION=1
  run_renderer vulkan vulkan
  check "vulkan: the validation layer is on and reports nothing" \
    "$(grep -q 'describe="Vulkan.*validation layer on' "$out/vulkan.log" && ! grep -qi 'validation error' "$out/vulkan.log"; echo $?)" \
    "$(grep -ci 'validation error' "$out/vulkan.log") validation errors in vulkan.log"
  check "vulkan: Vulkan draws, no fallback" "$(python3 -c "r=$report; print(0 if r[0]=='vulkan' and r[1]>0 and r[3]==0 else 1)")" "$report"
  check "vulkan: the device is named after the first bind" \
    "$(grep -q 'chrome-renderer renderer=vulkan describe="Vulkan [0-9]' "$out/vulkan.log"; echo $?)" \
    "$(grep -o 'chrome-renderer renderer=vulkan describe="[^"]*"' "$out/vulkan.log" | tail -1)"
  check "vulkan: no chrome render failed" "$(grep -q "rendering the chrome's" "$out/vulkan.log"; [[ $? == 1 ]]; echo $?)" \
    "$(grep -c "rendering the chrome's" "$out/vulkan.log") failures in vulkan.log"
  run_renderer vulkan-surface vulkan surface
  check "vulkan-surface: a lost surface is bound again and vulkan stays" \
    "$(python3 -c "r=$report; print(0 if r[0]=='vulkan' and r[3]==0 else 1)")" "$report; $(grep -o "lost its surface.*" "$out/vulkan-surface.log" | head -1)"
  run_renderer vulkan-fallback vulkan device
  check "vulkan-fallback: a failed device ends on the CPU renderer" \
    "$(python3 -c "r=$report; print(0 if r[0]=='cpu' and r[3]==1 else 1)")" "$report; $(grep -o 'chrome-renderer-fallback.*' "$out/vulkan-fallback.log" | head -1)"
  run_renderer vulkan-surface-device vulkan surface,device
  check "vulkan-surface-device: bound again, then a failed device ends on the CPU renderer" \
    "$(python3 -c "r=$report; print(0 if r[0]=='cpu' and r[3]==1 else 1)")" "$report; $(grep -c 'binding it again' "$out/vulkan-surface-device.log") rebinds"
  runs=(wgpu surface fallback surface-twice vulkan vulkan-surface vulkan-fallback vulkan-surface-device)
  # Mesa's Vulkan (lavapipe, its software driver) instead of the machine's: the loader sees
  # only that driver, which presents through Mesa's Wayland WSI (wl_shm for a CPU device).
  if [[ ${SIG_LAVAPIPE:-} == 1 ]]; then
    if [[ -f ${SIGHURT_LAVAPIPE_ICD:-} ]]; then
      export VK_DRIVER_FILES=$SIGHURT_LAVAPIPE_ICD VK_ICD_FILENAMES=$SIGHURT_LAVAPIPE_ICD
      run_renderer lvp-wgpu wgpu
      check "lvp-wgpu: wgpu draws on lavapipe, no fallback" \
        "$(python3 -c "r=$report; print(0 if r[0]=='wgpu' and r[1]>0 and r[3]==0 and 'llvmpipe' in r[6] else 1)")" "$report"
      check "lvp-wgpu: no chrome render failed" "$(grep -q "rendering the chrome's" "$out/lvp-wgpu.log"; [[ $? == 1 ]]; echo $?)" \
        "$(grep -c "rendering the chrome's" "$out/lvp-wgpu.log") failures in lvp-wgpu.log"
      run_renderer lvp-vulkan vulkan
      check "lvp-vulkan: Vulkan draws on lavapipe, no fallback" \
        "$(python3 -c "r=$report; print(0 if r[0]=='vulkan' and r[1]>0 and r[3]==0 and 'llvmpipe' in r[6] else 1)")" "$report"
      check "lvp-vulkan: the validation layer reports nothing" \
        "$(grep -q 'validation layer on' "$out/lvp-vulkan.log" && ! grep -qi 'validation error' "$out/lvp-vulkan.log"; echo $?)" \
        "$(grep -ci 'validation error' "$out/lvp-vulkan.log") validation errors in lvp-vulkan.log"
      check "lvp-vulkan: no chrome render failed" "$(grep -q "rendering the chrome's" "$out/lvp-vulkan.log"; [[ $? == 1 ]]; echo $?)" \
        "$(grep -c "rendering the chrome's" "$out/lvp-vulkan.log") failures in lvp-vulkan.log"
      unset VK_DRIVER_FILES VK_ICD_FILENAMES
      runs+=(lvp-wgpu lvp-vulkan)
    else
      check "SIG_LAVAPIPE=1: lavapipe's driver manifest" 1 "SIGHURT_LAVAPIPE_ICD is '${SIGHURT_LAVAPIPE_ICD:-}' (shell.nix sets it)"
    fi
  fi
  # Every screenshot of every run against cpu's: the same pixels but near rounded corners. On
  # lavapipe the status line says the chrome is drawn on a CPU device (the notice an explicit
  # software renderer gets): its bottom 32 rows are left out.
  for run in "${runs[@]}"; do
    skip=0
    [[ $run == lvp-* ]] && skip=32
    for shot in 01-start 02-home 03-after-churn 03b-home-again 04-restored 05-home-150 06-after-scales; do
      found=$(python3 - "$out/cpu-$shot.png" "$out/$run-$shot.png" "$skip" <<'PY'
import struct, sys, zlib
def png(path):
    data = open(path, 'rb').read()
    w, h = struct.unpack('>II', data[16:24])
    chunks, i = b'', 8
    while i < len(data):
        n, kind = struct.unpack('>I4s', data[i:i + 8])
        if kind == b'IDAT':
            chunks += data[i + 8:i + 8 + n]
        i += 12 + n
    raw, bpp = zlib.decompress(chunks), data[25] == 6 and 4 or 3
    rows, prev, stride = [], bytearray(w * bpp), w * bpp
    for y in range(h):
        f, line = raw[y * (stride + 1)], bytearray(raw[y * (stride + 1) + 1:(y + 1) * (stride + 1)])
        for x in range(stride):
            a = line[x - bpp] if x >= bpp else 0
            b, c = prev[x], prev[x - bpp] if x >= bpp else 0
            p = a + b - c
            pr = a if abs(p - a) <= abs(p - b) and abs(p - a) <= abs(p - c) else (b if abs(p - b) <= abs(p - c) else c)
            line[x] = (line[x] + [0, a, b, (a + b) // 2, pr][f]) & 255
        rows.append(line)
        prev = line
    return w, h, bpp, rows
w1, h1, b1, a = png(sys.argv[1])
w2, h2, b2, b = png(sys.argv[2])
if (w1, h1) != (w2, h2):
    print(1, f'size {w1}x{h1} vs {w2}x{h2}'); sys.exit()
differing = worst = 0
h1 -= int(sys.argv[3]) if len(sys.argv) > 3 else 0
for y in range(h1):
    for x in range(w1):
        d = max(abs(a[y][x * b1 + k] - b[y][x * b2 + k]) for k in range(3))
        worst = max(worst, d)
        differing += d > 2
allowed = w1 * h1 // 1000
print(0 if differing <= allowed and worst <= 32 else 1, f'{differing} pixels differ by more than 2 (at most {allowed}), worst {worst}')
PY
)
      check "$run-$shot looks like cpu-$shot" "${found%% *}" "${found#* }"
    done
  done
  : > "$out/sig.log"  # each run's log is NAME.log; finish looks here
  ;;

pages)
  # The example configuration, the default: its keys open help (`?`, `:help`) and close tabs (`d`).
  cat > "$out/config/sighurt/config.toml" <<'CONF'
version = 1
[engines]
default = "demo"
[routing.demo]
schemes = ["demo"]
CONF
  tabs_count() { diag "len(d['tabs'])"; }
  shown_engine() { diag "[x['engine'] for x in t if x['role']=='view' and x['shown']]"; }
  start_sig demo://pattern
  key ':'
  wtype help
  key -k Return
  sleep 3
  check ":help opens sig://help in a new tab" \
    "$(diag "0 if d['active_tab']==2 and [x['engine'] for x in t if x['role']=='view' and x['shown']]==['wasm'] else 1")" \
    "$(tabs_now) $(shown_engine)"
  shot 01-help 1
  page_h=$(diag "[x['height'] for x in t if x['role']=='view' and x['shown']][0]")
  # The page ends where the status strip, 20 pixels high, begins.
  top=$((layout_h - 20 - page_h))
  # The page draws: text in many colours over its background, not one flat colour.
  drawn=$(python3 - "$out/01-help.png" "$top" <<'PY'
import struct, sys, zlib
raw = open(sys.argv[1], 'rb').read()
pos, chunks = 8, []
while pos < len(raw):
    n, kind = struct.unpack('>I4s', raw[pos:pos + 8])
    chunks.append((kind, raw[pos + 8:pos + 8 + n])); pos += 12 + n
w, h, depth, ctype = struct.unpack('>IIBB', [c for k, c in chunks if k == b'IHDR'][0][:10])
bpp = {2: 3, 6: 4}[ctype]
data = zlib.decompress(b''.join(c for k, c in chunks if k == b'IDAT'))
stride, rows, prev = w * bpp, [], bytearray(w * bpp)
for y in range(h):
    f, line = data[y * (stride + 1)], bytearray(data[y * (stride + 1) + 1:(y + 1) * (stride + 1)])
    for i in range(stride):
        a = line[i - bpp] if i >= bpp else 0
        b, c = prev[i], prev[i - bpp] if i >= bpp else 0
        p = a + b - c
        pred = [0, a, b, (a + b) // 2, a if abs(p - a) <= abs(p - b) and abs(p - a) <= abs(p - c) else (b if abs(p - b) <= abs(p - c) else c)][f]
        line[i] = (line[i] + pred) & 0xff
    rows.append(line); prev = line
top = int(sys.argv[2])
colours, counts = set(), {}
for y in range(top + 10, h - 10, 3):
    for x in range(0, w, 3):
        px = bytes(rows[y][x * bpp:x * bpp + 3]); colours.add(px); counts[px] = counts.get(px, 0) + 1
common = max(counts.values()) / sum(counts.values())
print(0 if len(colours) > 20 and common < 0.97 else 1, f'{len(colours)} colours, the commonest {common:.0%} of the page')
PY
)
  check "sig://help draws" "${drawn%% *}" "${drawn#* }"
  # The sidebar's second entry, Keys, 72 + 34 pixels into the page and 34 high: the page
  # changes section by itself (push_state).
  click 100 $((top + 123))
  sleep 2.5
  shot 02-keys 0.5
  check "a link to another section works" \
    "$(grep -q 'sig://help/keys' "$out/state/sighurt/session.toml"; echo $?)" \
    "$(grep -o 'sig://help[^"]*' "$out/state/sighurt/session.toml" | tr '\n' ' ')"
  check "and the page shows it" "$(cmp -s "$out/01-help.png" "$out/02-keys.png"; [[ $? == 1 ]]; echo $?)" "01-help.png vs 02-keys.png"
  key '?'
  sleep 2.5
  check "? opens help again" "$([[ $(tabs_count) == 3 ]]; echo $?)" "$(tabs_now)"
  key d
  sleep 1
  check "d closes the tab" "$([[ $(tabs_count) == 2 ]]; echo $?)" "$(tabs_now)"
  key ':'
  wtype "tab.new demo://open-sig"
  key -k Return
  sleep 1.5
  click 640 $((top + 200))
  sleep 0.5
  check "a demo page can't open sig://help, and is told so" \
    "$([[ $(tabs_count) == 3 && $(shown_engine) == "['demo']" && $(diag "d['status']") == notice ]]; echo $?)" \
    "$(tabs_now) $(shown_engine), status $(diag "d['status']")"
  shot 03-refused 0.5
  key q
  wait "$sig_pid"
  ;;

home)
  cat > "$out/config/sighurt/config.toml" <<'CONF'
version = 1
[engines]
default = "demo"
[routing.demo]
schemes = ["demo"]
CONF
  start_sig
  shot 01-home 1
  check "home is drawn by the chrome, no engine view" \
    "$(diag "0 if [x for x in t if x['role']=='page' and x['shown']] and not [x for x in t if x['role']=='view'] else 1")" \
    "$(diag "[(x['role'], x['shown']) for x in t]")"
  before=$(diag "c['home_builds'], c['chrome_paints'], c['snapshots']")
  sleep 2
  after=$(diag "c['home_builds'], c['chrome_paints'], c['snapshots']")
  check "an idle home tab builds and paints nothing again" "$([[ $before == "$after" ]]; echo $?)" \
    "(home builds, chrome paints, snapshots) $before, then $after"
  # links SHOT: the first link's text (the accent, #60a5fa, in the card's left half), and how
  # long the longest run of link-coloured pixels on one row is (an underline is one).
  links() {
    grim -t ppm "$out/$1.ppm"
    python3 - "$out/$1.ppm" <<'PY'
import re, sys
data = open(sys.argv[1], 'rb').read()
m = re.match(rb'P6\s+(\d+)\s+(\d+)\s+\d+\s', data)
w, h, px = int(m[1]), int(m[2]), data[m.end():]
link = lambda x, y: abs(px[3*(y*w+x)] - 0x60) < 40 and abs(px[3*(y*w+x)+1] - 0xa5) < 40 and px[3*(y*w+x)+2] > 0xc0
found = [(x, y) for y in range(h) for x in range(0, w // 2) if link(x, y)]
if not found:
    print("0 0 0"); sys.exit()
top = min(y for _, y in found)
left = min(x for x, y in found if y < top + 12)
run = best = 0
for y in range(h):
    run = 0
    for x in range(w // 2):
        run = run + 1 if link(x, y) else 0
        best = max(best, run)
print(left, top, best)
PY
  }
  read -r x y run < <(links 02-links)
  check "the home page shows links in the accent colour" "$([[ $x -gt 0 ]]; echo $?)" "first link at $x,$y"
  point $((x + 8)) $((y + 6))
  sleep 0.5
  read -r _ _ hovered < <(links 03-hover)
  check "the pointer over a link underlines it" "$([[ $hovered -gt $((run + 10)) ]]; echo $?)" \
    "longest link-coloured run $run, then $hovered"
  click $((x + 8)) $((y + 6))
  sleep 3
  check "a click on Help opens sig://help in that tab" \
    "$(diag "0 if len(d['tabs'])==1 and [x['engine'] for x in t if x['role']=='view' and x['shown']]==['wasm'] else 1")" \
    "$(tabs_now) $(diag "[x['engine'] for x in t if x['role']=='view']")"
  shot 04-help 0.5
  check "the session holds its address" \
    "$(grep -q '"sig://help"' "$out/state/sighurt/session.toml"; echo $?)" \
    "$(grep -o 'sig://[^"]*' "$out/state/sighurt/session.toml" | tr '\n' ' ')"
  key q
  wait "$sig_pid"
  ;;

config-page)
  # sig://config runs the user's editor on the configuration. $VISUAL is a script that appends
  # what ~/append holds to the file it is given, so no real editor is needed; nvim, if there is
  # one, runs once at the end. The programs carry a marker in their environment.
  home=$out/home
  mkdir -p "$home" "$out/dotfiles" "$out/emptybin"
  printf '#!/bin/sh\ncat "$HOME/append" >> "$1"\n' > "$home/editor"
  chmod +x "$home/editor"
  base='version = 1
[engines]
default = "demo"
[routing.demo]
schemes = ["demo"]'
  start_editor() { # start_editor [ENV=VALUE ...] URL: sig with the editor's environment
    env HOME="$home" VISUAL="$home/editor" PAGETERM_MARK="$out" "$@" &
    sig_pid=$!
    sleep 2
  }
  sig_args=("$tdir/debug/sig-headless-e2e" --diagnostics "$out/diag.json")
  programs() {
    python3 - "$out" "$sig_pid" <<'PY'
import os, sys
mark, sig = ('PAGETERM_MARK=' + sys.argv[1]).encode(), sys.argv[2]
live = zombies = 0
for p in filter(str.isdigit, os.listdir('/proc')):
    try:
        state, ppid = open(f'/proc/{p}/stat').read().rsplit(')', 1)[1].split()[:2]
        env = open(f'/proc/{p}/environ', 'rb').read().split(b'\0') if state != 'Z' else []
    except OSError:
        continue
    zombies += state == 'Z' and ppid == sig
    live += p != sig and mark in env
print(live, zombies)
PY
  }
  # reloaded BEFORE: 0 once the frontend read the configuration more often than BEFORE.
  reloaded() {
    for _ in $(seq 50); do
      [[ $(diag "c['config_reloads']") -gt $1 ]] && return 0
      sleep 0.1
    done
    return 1
  }
  # colour SHOT RRGGBB [MIN]: 0 if the page area has at least MIN (200) pixels of that colour.
  colour() {
    grim -t ppm "$out/$1.ppm"
    python3 - "$out/$1.ppm" "$2" "${3:-200}" <<'PY'
import re, sys
data = open(sys.argv[1], 'rb').read()
m = re.match(rb'P6\s+(\d+)\s+(\d+)\s+\d+\s', data)
w, px = int(m[1]), data[m.end():]
want = bytes.fromhex(sys.argv[2])
n = sum(1 for i in range(0, len(px) - 2, 3) if all(abs(px[i + k] - want[k]) < 30 for k in range(3)))
print(0 if n > int(sys.argv[3]) else 1, f'{n} pixels of #{sys.argv[2]}')
PY
  }
  # edit_in_page: Escape (INSERT), Enter (the editor runs, here at once), ctrl-escape (leaves
  # INSERT on this page, where Escape is the editor's).
  edit_in_page() { key -k Escape; key -k Return; sleep 2; key -M ctrl -k Escape -m ctrl; }

  # A plain file.
  printf '%s\n' "$base" > "$out/config/sighurt/config.toml"
  printf '[commands]\ncfgtest = "tab.new demo://pattern"\n' > "$home/append"
  start_editor "${sig_args[@]}" sig://config >> "$out/sig.log" 2>&1
  click 640 400
  shot 01-start 0.5
  check "sig://config opens in the Wasm engine and starts nothing, nor on a click" \
    "$([[ $(diag "[x['engine'] for x in t if x['role']=='view' and x['shown']]") == "['wasm']" && $(programs) == '0 0' ]]; echo $?)" \
    "programs $(programs)"
  reloads=$(diag "c['config_reloads']")
  edit_in_page
  check "Enter runs the editor on the file, which changed" \
    "$(grep -q '^cfgtest = "tab.new demo://pattern"$' "$out/config/sighurt/config.toml"; echo $?)" \
    "$(tail -2 "$out/config/sighurt/config.toml" | tr '\n' '|')"
  check "the editor ended and was reaped" "$([[ $(programs) == '0 0' ]]; echo $?)" "programs $(programs)"
  check "the configuration was read again" "$(reloaded "$reloads"; echo $?)" \
    "$(diag "c['config_reloads']") reloads, $reloads before"
  shot 02-ended 0.5
  key ':'; wtype cfgtest; key -k Return
  sleep 1
  check "the new alias works: :cfgtest opens a tab" "$([[ $(diag "len(d['tabs'])") == 2 ]]; echo $?)" "$(tabs_now)"
  key q
  wait "$sig_pid"

  # A file linked from elsewhere, which the watch can't see: the editor's end reads it again.
  printf '%s\n' "$base" > "$out/dotfiles/sig.toml"
  ln -sf ../../dotfiles/sig.toml "$out/config/sighurt/config.toml"
  printf '[ui.colors]\ntab = "#7c3aed"\n' > "$home/append"
  start_editor "${sig_args[@]}" sig://config >> "$out/sig.log" 2>&1
  reloads=$(diag "c['config_reloads']")
  edit_in_page
  check "a linked file: the editor writes where the link leads, and it stays a link" \
    "$(grep -q '^tab = "#7c3aed"$' "$out/dotfiles/sig.toml" && [[ -L $out/config/sighurt/config.toml ]]; echo $?)" \
    "$(tail -1 "$out/dotfiles/sig.toml")"
  check "and it is read again when the editor ends" "$(reloaded "$reloads"; echo $?)" \
    "$(diag "c['config_reloads']") reloads, $reloads before"
  found=$(colour 03-linked 7c3aed 100)
  check "the chrome takes the new tab colour" "${found%% *}" "${found#* }"

  # An invalid edit keeps the configuration, with the notice and the problems on the page.
  printf 'zoom = 99\n' > "$home/append"
  edit_in_page
  sleep 0.5
  check "an invalid edit keeps the configuration in use and says why" \
    "$(diag "0 if d['status']=='notice' else 1")" "status $(diag "d['status']")"
  found=$(colour 04-invalid ffb060)
  check "and the page lists the problem" "${found%% *}" "${found#* }"
  found=$(colour 04-invalid 7c3aed 100)
  check "the tab colour stays" "${found%% *}" "${found#* }"
  key q
  wait "$sig_pid"

  # An editor that ends when nothing else is due still has the linked file read again, with no
  # input: it writes the file when its tab, closed from another (home), hangs it up, ignores the
  # hang-up and is killed 2 s later. One report after that: asking for one wakes sig, which
  # would read the file then. No restored tabs: tab 1 is the page's.
  printf '%s\n[session]\nrestore = false\n' "$base" > "$out/dotfiles/sig.toml"
  printf '#!/bin/sh\ntrap '"'"'printf "[commands]\\nhupped = \\"tab.new\\"\\n" >> "$1"'"'"' HUP\nwhile :; do sleep 0.2; done\n' > "$home/hup-editor"
  chmod +x "$home/hup-editor"
  start_editor VISUAL="$home/hup-editor" "${sig_args[@]}" sig://config >> "$out/sig.log" 2>&1
  reloads=$(diag "c['config_reloads']")
  edit_in_page
  running=$(programs)
  key t; key -k Escape
  key ':'; wtype 'tab.close 1'; key -k Return
  sleep 5
  check "an editor ended with nothing else due: the linked file is read again with no input" \
    "$([[ ${running%% *} -ge 1 && $(programs) == '0 0' ]] && grep -q '^hupped = "tab.new"$' "$out/dotfiles/sig.toml" && [[ $(diag "c['config_reloads']") -gt $reloads ]]; echo $?)" \
    "programs $running then $(programs), $reloads reloads before; $(tail -1 "$out/dotfiles/sig.toml")"
  key q
  wait "$sig_pid"

  # Off: nothing starts, and the page says so.
  printf '%s\n[pages.config]\nenabled = false\n' "$base" > "$out/dotfiles/sig.toml"
  start_editor "${sig_args[@]}" sig://config >> "$out/sig.log" 2>&1
  edit_in_page
  check "with [pages.config] enabled = false nothing starts" \
    "$([[ $(programs) == '0 0' && $(tail -1 "$out/dotfiles/sig.toml") == 'enabled = false' ]]; echo $?)" "programs $(programs)"
  found=$(colour 05-off ffb060)
  check "and the page says how to turn it on" "${found%% *}" "${found#* }"
  key q
  wait "$sig_pid"

  # No editor: neither $VISUAL nor $EDITOR, and none of nvim, vim, vi and nano on PATH.
  printf '%s\n' "$base" > "$out/dotfiles/sig.toml"
  env -u VISUAL -u EDITOR HOME="$home" PATH="$out/emptybin" PAGETERM_MARK="$out" \
    "${sig_args[@]}" sig://config >> "$out/sig.log" 2>&1 &
  sig_pid=$!
  sleep 2
  found=$(colour 06-no-editor ffb060)
  check "with no editor the page says so" "${found%% *}" "${found#* }"
  edit_in_page
  check "and nothing starts" "$([[ $(programs) == '0 0' ]]; echo $?)" "programs $(programs)"
  key q
  wait "$sig_pid"

  # A real editor: insert, Escape (the editor's on this page) and :wq.
  if command -v nvim >/dev/null; then
    env -u VISUAL HOME="$home" EDITOR="nvim -u NONE -i NONE" PAGETERM_MARK="$out" \
      "${sig_args[@]}" sig://config >> "$out/sig.log" 2>&1 &
    sig_pid=$!
    sleep 2
    reloads=$(diag "c['config_reloads']")
    key -k Escape; key -k Return
    sleep 2.5
    shot 07-nvim 0.5
    key G; key o; wtype '# written by nvim'; sleep 0.3
    key -k Escape
    wtype ':wq'; key -k Return
    sleep 2
    check "nvim: o, Escape and :wq write the file" \
      "$(grep -q '^# written by nvim$' "$out/dotfiles/sig.toml"; echo $?)" "$(tail -1 "$out/dotfiles/sig.toml")"
    check "and it is read again when nvim ends" "$(reloaded "$reloads"; echo $?)" \
      "$(diag "c['config_reloads']") reloads, $reloads before"
    key -M ctrl -k Escape -m ctrl
    key q
    wait "$sig_pid"
  else
    echo "SKIP $scenario: nvim is not on PATH"
  fi
  ;;

terminal-page)
  # sig://terminal with [pages.terminal] on and /bin/sh as the shell, in a private home. The
  # page's programs carry a marker in their environment (sig passes its environment on), so the
  # checks count them, and sig's zombies, from /proc.
  home=$out/home
  mkdir -p "$home"
  terminal_config() { # terminal_config true|false
    cat > "$out/config/sighurt/config.toml" <<CONF
version = 1
[engines]
default = "demo"
[routing.demo]
schemes = ["demo"]
[pages.terminal]
enabled = $1
command = "/bin/sh"
CONF
  }
  terminal_config true
  start_term() {
    HOME=$home PAGETERM_MARK=$out ENV=/dev/null PS1='$ ' \
      "$tdir/debug/sig-headless-e2e" --diagnostics "$out/diag.json" "$@" >> "$out/sig.log" 2>&1 &
    sig_pid=$!
    sleep 2
  }
  # programs: "LIVE ZOMBIES": the marked processes alive, and sig's children that are zombies.
  programs() {
    python3 - "$out" "$sig_pid" <<'PY'
import os, sys
mark, sig = ('PAGETERM_MARK=' + sys.argv[1]).encode(), sys.argv[2]
live = zombies = 0
for p in filter(str.isdigit, os.listdir('/proc')):
    try:
        state, ppid = open(f'/proc/{p}/stat').read().rsplit(')', 1)[1].split()[:2]
        env = open(f'/proc/{p}/environ', 'rb').read().split(b'\0') if state != 'Z' else []
    except OSError:
        continue
    zombies += state == 'Z' and ppid == sig
    live += p != sig and mark in env
print(live, zombies)
PY
  }
  # until_programs "LIVE ZOMBIES" [SECONDS]: 0 once programs says so, else 1.
  until_programs() {
    for _ in $(seq $((${2:-5} * 10))); do
      [[ $(programs) == "$1" ]] && return 0
      sleep 0.1
    done
    return 1
  }
  enter() { key -k Return; }
  type_line() { wtype "$1"; sleep 0.2; enter; }
  normal() { wtype -M ctrl -k Escape -m ctrl; sleep 0.3; } # ctrl-escape: INSERT to NORMAL on this page
  command_line() { key ':'; wtype "$1"; sleep 0.2; enter; sleep 1.5; }
  view() { diag "[(x['width'], x['height']) for x in t if x['role']=='view' and x['shown']][0]"; }
  rss() { awk '/VmRSS/ {print $2}' "/proc/$sig_pid/status"; }

  start_term sig://terminal
  click 640 400
  shot 01-start 1
  check "sig://terminal opens and starts nothing by itself, nor on a click" \
    "$([[ $(diag "[x['engine'] for x in t if x['role']=='view' and x['shown']]") == "['wasm']" && $(programs) == "0 0" ]]; echo $?)" \
    "programs $(programs)"
  key -k Escape
  enter
  check "Enter in INSERT starts the shell" "$(until_programs '1 0'; echo $?)" "programs $(programs)"
  type_line 'echo hi > ~/hi.txt; stty size > ~/size1.txt'
  sleep 1
  check "typed text reaches the shell" "$([[ $(cat "$home/hi.txt" 2>/dev/null) == hi ]]; echo $?)" \
    "hi.txt: $(cat "$home/hi.txt" 2>/dev/null)"
  type_line 'clear; echo hi'
  shot 02-echo-hi 1
  # The page's first row reads "hi" and nothing else, the second the prompt: light pixels
  # where those characters are, none further right.
  page_h=$(diag "[x['height'] for x in t if x['role']=='view' and x['shown']][0]")
  top=$((layout_h - 20 - page_h))
  grim -t ppm "$out/02-echo-hi.ppm"
  seen=$(python3 - "$out/02-echo-hi.ppm" "$top" <<'PY'
import re, sys
data = open(sys.argv[1], 'rb').read()
m = re.match(rb'P6\s+(\d+)\s+(\d+)\s+\d+\s', data)
w, px, top = int(m[1]), data[m.end():], int(sys.argv[2])
def light(x0, x1, row):
    n = 0
    for y in range(top + 18 * row, top + 18 * row + 18):
        for x in range(x0, x1):
            r, g, b = px[3 * (y * w + x):3 * (y * w + x) + 3]
            n += min(r, g, b) > 140
    return n
hi, rest, prompt = light(0, 19, 0), light(24, 600, 0), light(0, 10, 1)
print(0 if hi > 15 and rest == 0 and prompt > 5 else 1, f'light pixels: "hi" {hi}, rest of the row {rest}, prompt {prompt}')
PY
)
  check "echo hi shows hi" "${seen%% *}" "${seen#* }"

  # count_px NAME X0 Y0 X1 Y1 R G B: a screenshot NAME.ppm, then how many pixels of the box are
  # within 40 of the colour, and the box they are in.
  count_px() {
    grim -t ppm "$out/$1.ppm"
    python3 - "$out/$1.ppm" "${@:2}" <<'PY'
import re, sys
data = open(sys.argv[1], 'rb').read()
m = re.match(rb'P6\s+(\d+)\s+(\d+)\s+\d+\s', data)
w, px = int(m[1]), data[m.end():]
x0, y0, x1, y1, r, g, b = map(int, sys.argv[2:])
n, xs, ys = 0, [], []
for y in range(y0, y1):
    for x in range(x0, x1):
        p = px[3 * (y * w + x):3 * (y * w + x) + 3]
        if abs(p[0] - r) < 40 and abs(p[1] - g) < 40 and abs(p[2] - b) < 40:
            n += 1
            xs.append(x)
            ys.append(y)
print(n, (min(xs), min(ys), max(xs), max(ys)) if n else None)
PY
  }
  # A program's images: a 40x40 RGB image sent in kitty's chunks, then a 30x12 sixel below it.
  cat > "$home/img.py" <<'PY'
import base64, sys
w = h = 40
data = base64.b64encode(bytes([230, 20, 20]) * (w * h)).decode()
chunks = [data[i:i + 4096] for i in range(0, len(data), 4096)]
for i, chunk in enumerate(chunks):
    keys = f"a=T,f=24,s={w},v={h},i=7,q=2," if i == 0 else ""
    sys.stdout.write(f"\033_G{keys}m={int(i < len(chunks) - 1)};{chunk}\033\\")
sys.stdout.write("\r\n\033Pq#1;2;10;90;10#1!30~-!30~\033\\")
sys.stdout.flush()
PY
  type_line 'clear; python3 ~/img.py'
  sleep 1
  red=$(count_px 02b-images 0 "$top" 400 $((top + 200)) 230 20 20)
  green=$(count_px 02b-images 0 "$top" 400 $((top + 200)) 25 230 25)
  check "a kitty image is drawn at the cursor, its pixels as sent" \
    "$(python3 -c "n, box = '''$red'''.split(' ', 1); box = eval(box); print(0 if int(n) >= 1500 and box[0] < 3 and box[1] < $top + 3 else 1)")" "red: $red"
  check "a sixel image is drawn on the line below it" \
    "$(python3 -c "n, box = '''$green'''.split(' ', 1); box = eval(box); print(0 if int(n) >= 330 and box[0] < 3 and $top + 54 <= box[1] <= $top + 56 else 1)")" "green: $green"
  shot 02b-images 0.2

  # The history: the wheel looks back (the page's tag, in its accent colour #7ab8ff, says how
  # far), typing returns to the live screen.
  type_line 'clear; seq 1 300'
  sleep 1
  page_w=$(diag "[x['width'] for x in t if x['role']=='view' and x['shown']][0]")
  tag_box=(0 "$top" "$page_w" $((top + 18)) 122 184 255)
  live=$(count_px 02c-live "${tag_box[@]}")
  point 400 $((top + 200))
  echo "scroll -5" >&3
  sleep 0.5
  back=$(count_px 02c-back "${tag_box[@]}")
  shot 02c-back 0.2
  wtype 'x'
  sleep 0.5
  again=$(count_px 02c-again "${tag_box[@]}")
  check "the wheel looks back through the history, typing returns" \
    "$([[ ${live%% *} == 0 && ${back%% *} -gt 30 && ${again%% *} == 0 ]]; echo $?)" \
    "tag pixels: live ${live%% *}, scrolled back ${back%% *}, after typing ${again%% *}"
  key -k BackSpace

  # The mouse for a program that asks: a click is two SGR reports.
  cat > "$home/mouse.py" <<'PY'
import os, select, sys, termios, tty
fd = sys.stdin.fileno()
old = termios.tcgetattr(fd)
tty.setraw(fd)
os.write(1, b"\033[?1000h\033[?1006h")
got = b""
try:
    while not got.endswith(b"m") and len(got) < 64:
        if not select.select([fd], [], [], 8)[0]:
            break
        got += os.read(fd, 64)
finally:
    os.write(1, b"\033[?1000l\033[?1006l")
    termios.tcsetattr(fd, termios.TCSADRAIN, old)
open(os.path.expanduser("~/mouse.txt"), "wb").write(got)
PY
  type_line 'clear; python3 ~/mouse.py'
  sleep 1
  click 95 $((top + 40))
  sleep 1
  reports=$(python3 -c "print(repr(open('$home/mouse.txt', 'rb').read()))" 2>/dev/null)
  check "a program that asks for the mouse gets a click as SGR reports" \
    "$(python3 -c "import re; print(0 if re.fullmatch(rb'\x1b\[<0;11;3M\x1b\[<0;11;3m', $reports) else 1)" 2>/dev/null || echo 1)" \
    "reports $reports"

  # Selection and the clipboards.
  type_line 'clear; echo selectme'
  sleep 0.5
  point 2 $((top + 9))
  echo press >&3
  sleep 0.2
  point 70 $((top + 9))
  sleep 0.2
  echo release >&3
  sleep 0.5
  primary=$(timeout 2 wl-paste --primary --no-newline 2>&1)
  check "a drag selects text into the primary selection" "$([[ $primary == selectme ]]; echo $?)" "primary: $primary"
  wtype -M ctrl -M shift c -m shift -m ctrl
  sleep 0.5
  clipboard=$(timeout 2 wl-paste --no-newline 2>&1)
  check "Ctrl+Shift+C copies the selection to the clipboard" "$([[ $clipboard == selectme ]]; echo $?)" "clipboard: $clipboard"
  wl-copy 'echo pasted > ~/pasted.txt'
  sleep 0.3
  wtype -M ctrl -M shift v -m shift -m ctrl
  sleep 0.5
  enter
  sleep 0.5
  wl-copy --primary 'echo middle > ~/middle.txt'
  sleep 0.3
  point 400 $((top + 200))
  echo "click middle" >&3
  sleep 0.5
  enter
  sleep 0.5
  check "Ctrl+Shift+V pastes the clipboard, a middle click the primary selection" \
    "$([[ $(cat "$home/pasted.txt" 2>/dev/null) == pasted && $(cat "$home/middle.txt" 2>/dev/null) == middle ]]; echo $?)" \
    "pasted.txt: $(cat "$home/pasted.txt" 2>/dev/null), middle.txt: $(cat "$home/middle.txt" 2>/dev/null)"
  type_line 'clear'
  read -r rows cols < "$home/size1.txt" || rows=0 cols=0
  size=$(view 2>/dev/null || echo '[0, 0]')
  # A cell is 18 pixels high (15 pixels times 1.2, the canvas's line box) and about 9 wide.
  fits=$(python3 -c "w, h = $size; print(0 if $rows == h // 18 and 7 * $cols <= w <= 11 * ($cols + 1) else 1)" 2>/dev/null || echo 1)
  check "stty size is the grid that fits the page" "$fits" "stty $rows $cols, page $size"
  step "resize the output to 1000x700"
  swaymsg -q output HEADLESS-1 resolution 1000x700
  sleep 1.5
  type_line 'stty size > ~/size2.txt'
  sleep 1
  read -r rows2 cols2 < "$home/size2.txt" || rows2=0 cols2=0
  size2=$(view 2>/dev/null || echo '[0, 0]')
  fits=$(python3 -c "(w, h), (w0, h0) = $size2, $size; print(0 if $rows2 == h // 18 and 0 < $cols2 < $cols and abs($cols2 / $cols - w / w0) < 0.03 else 1)" 2>/dev/null || echo 1)
  check "a resize of the window is followed" "$fits" "stty $rows2 $cols2, page $size2 (was $rows $cols, $size)"
  swaymsg -q output HEADLESS-1 resolution ${layout_w}x${layout_h}
  sleep 1
  type_line 'exit'
  check "exit ends the shell, reaped" "$(until_programs '0 0'; echo $?)" "programs $(programs)"
  shot 03-exited 1

  enter
  check "Enter starts it again" "$(until_programs '1 0'; echo $?)" "programs $(programs)"
  before=$(rss)
  type_line 'yes'
  sleep 5
  normal
  check "ctrl-escape leaves INSERT" "$(diag "0 if d['keymap_indicator'] is None else 1")" "$(diag "d['keymap_indicator']")"
  command_line 'tab.new demo://pattern'
  check "another tab is responsive during an output flood" "$(shows_tab 2)" "$(tabs_now)"
  # K (tab.previous), with the Shift a keyboard sends: wtype's own `K` has none.
  key -M shift k -m shift
  sleep 0.5
  key -k Escape
  sleep 15
  peak=$(rss)
  wtype -M ctrl c -m ctrl
  sleep 1
  type_line 'echo ok > ~/ok.txt'
  sleep 1.5
  check "after 20 s of yes and Ctrl+C the shell answers" \
    "$([[ $(cat "$home/ok.txt" 2>/dev/null) == ok ]]; echo $?)" "ok.txt: $(cat "$home/ok.txt" 2>/dev/null)"
  check "the flood kept sig's memory bounded (under 64 MB more)" \
    "$([[ $((peak - before)) -lt 65536 ]]; echo $?)" "VmRSS $before kB, then $peak kB"
  check "and the view alive" \
    "$([[ $(diag "[x['engine'] for x in t if x['role']=='view' and x['shown']]") == "['wasm']" ]]; echo $?)" "$(tabs_now)"
  shot 04-after-flood 1

  if command -v nvim >/dev/null; then
    type_line 'nvim -u NONE -i NONE ~/n.txt'
    sleep 2.5
    shot 05-nvim 0.5
    key i
    wtype 'written in sig'
    sleep 0.3
    key -k Escape
    step "resize the output to 1000x700 under nvim"
    swaymsg -q output HEADLESS-1 resolution 1000x700
    sleep 1.5
    shot 05-nvim-resized 0.5
    wtype ":call writefile([&columns . ' ' . &lines], expand('~/nvsize.txt'))"
    enter
    sleep 0.5
    check "nvim follows the resize" "$([[ $(cat "$home/nvsize.txt" 2>/dev/null) == "$cols2 $rows2" ]]; echo $?)" \
      "nvim $(cat "$home/nvsize.txt" 2>/dev/null), stty at that size $cols2 $rows2"
    swaymsg -q output HEADLESS-1 resolution ${layout_w}x${layout_h}
    sleep 1
    wtype ':wq'
    enter
    sleep 1.5
    check "nvim: insert, Escape and :wq write the file" \
      "$([[ $(cat "$home/n.txt" 2>/dev/null) == 'written in sig' ]]; echo $?)" "n.txt: $(cat "$home/n.txt" 2>/dev/null)"
  else
    echo "SKIP $scenario: nvim is not on PATH"
  fi

  # Escape in INSERT is the program's on this page, and f12 leaves INSERT too.
  key -k Escape
  check "Escape in INSERT goes to the program: the mode stays" \
    "$(diag "0 if d['keymap_indicator']=='INSERT MODE' else 1")" "$(diag "d['keymap_indicator']")"
  key -k F12
  check "f12 leaves INSERT" "$(diag "0 if d['keymap_indicator'] is None else 1")" "$(diag "d['keymap_indicator']")"
  key x
  check "closing the tab ends the shell, reaped" "$(until_programs '0 0'; echo $?)" "programs $(programs)"
  # 20 cycles of opening the page, starting the shell and closing the tab: sig's descriptors
  # after them are what they were after the first.
  missed=0
  for i in $(seq 20); do
    command_line 'tab.new sig://terminal'
    key -k Escape
    enter
    until_programs '1 0' || missed=$((missed + 1))
    normal
    key x
    until_programs '0 0' || missed=$((missed + 1))
    [[ $i == 1 ]] && fds1=$(ls "/proc/$sig_pid/fd" | wc -l)
  done
  fds20=$(ls "/proc/$sig_pid/fd" | wc -l)
  check "20 open-and-close cycles: every shell started and reaped, no descriptor left in sig" \
    "$([[ $missed == 0 && $fds20 -le $fds1 ]]; echo $?)" "$missed missed; descriptors $fds1 after one, $fds20 after twenty"
  command_line 'tab.new sig://terminal'
  key -k Escape
  enter
  until_programs '1 0'
  normal
  command_line 'page.open demo://pattern'
  check "navigating away ends the shell, reaped" "$(until_programs '0 0'; echo $?)" "programs $(programs)"
  key x
  command_line 'tab.new sig://terminal'
  key -k Escape
  enter
  until_programs '1 0'
  normal
  key r
  check "reloading ends the shell, reaped" "$(until_programs '0 0'; echo $?)" "programs $(programs)"
  key -k Escape
  enter
  check "and Enter after the reload starts one" "$(until_programs '1 0'; echo $?)" "programs $(programs)"
  normal
  key q
  wait "$sig_pid"
  check "quitting ends the shell" "$(until_programs '0 0'; echo $?)" "programs $(programs)"

  start_term sig://terminal
  key -k Escape
  enter
  until_programs '1 0'
  kill -TERM "$sig_pid"
  wait "$sig_pid"
  check "SIGTERM to sig ends the shell" "$(until_programs '0 0'; echo $?)" "programs $(programs)"

  terminal_config false
  start_term sig://terminal
  key -k Escape
  enter
  sleep 1.5
  check "with [pages.terminal] off nothing starts" "$([[ $(programs) == '0 0' ]]; echo $?)" "programs $(programs)"
  shot 06-off 0.5
  # The instructions are in the page's warning colour, #ffb060, which the start page doesn't use.
  grim -t ppm "$out/06-off.ppm"
  warned=$(python3 - "$out/06-off.ppm" "$out/02-echo-hi.ppm" <<'PY'
import re, sys
def orange(path):
    data = open(path, 'rb').read()
    m = re.match(rb'P6\s+\d+\s+\d+\s+\d+\s', data)
    px = data[m.end():]
    return sum(1 for i in range(0, len(px) - 2, 3)
               if abs(px[i] - 255) < 30 and abs(px[i + 1] - 176) < 30 and abs(px[i + 2] - 96) < 30)
n = orange(sys.argv[1])
print(0 if n > 200 else 1, f'{n} pixels of the warning colour')
PY
)
  check "and the page says how to turn it on" "${warned%% *}" "${warned#* }"
  normal
  key q
  wait "$sig_pid"
  ;;

supervisor)
  unset SIG_NO_RESTART
  # No core dumps here: the kernel keeps a crashed browser until its dump is written, and the
  # supervisor starts the next one only then; these crashes are not worth a stored core either.
  ulimit -c 0
  # segv PID: kills a browser by SIGSEGV. One signal is not enough for a window sig: Rust's
  # runtime handles SIGSEGV to tell a stack overflow, and for one that kill(2) sent (no fault
  # repeats it) its handler only puts the default action back and returns. The next one kills.
  # (The terminal frontend's own handler dies at the first; tests/tui.rs sends one.)
  segv() {
    for _ in 1 2 3 4 5; do
      kill -SEGV "$1" 2>/dev/null || return 0
      sleep 0.3
    done
  }
  # browser [OLD]: the supervisor's one child other than OLD, waited for up to 60 s.
  browser() {
    local pid
    for _ in $(seq 600); do
      pid=$(pgrep -P "$sig_pid" | grep -vx "${1:-none}" | head -1)
      [[ -n $pid ]] && { echo "$pid"; return; }
      sleep 0.1
    done
  }
  # ended: waits for the supervisor and sets `code`. One that has not ended in 90 s is killed
  # with its browser, so a failure here never holds the machine's lock.
  ended() {
    ( sleep 90; pkill -KILL -P "$sig_pid"; kill -KILL "$sig_pid" ) 2>/dev/null &
    local watchdog=$!
    wait "$sig_pid"; code=$?
    kill "$watchdog" 2>/dev/null
  }
  crashes() { wc -l < "$out/state/sighurt/crashes.log" 2>/dev/null || echo 0; }
  # The kernel's name of a process is its file's, cut to 15 bytes.
  name=$(basename "${sig_bin:-$tdir/debug/sig-headless-e2e}" | cut -c1-15)
  start_sig demo://pattern demo://animation
  b1=$(browser)
  check "two processes: sig-supervisor and its browser, named as sig was started" \
    "$([[ $(cat /proc/$sig_pid/comm) == sig-supervisor && $(cat /proc/$b1/comm 2>/dev/null) == "$name" ]]; echo $?)" \
    "supervisor $sig_pid $(cat /proc/$sig_pid/comm), browser $b1 $(cat /proc/$b1/comm 2>/dev/null)"
  check "SIGUSR1 to the supervisor is the browser's report" "$(diag "0 if len(d['tabs'])==2 else 1")" "$(tabs_now)"
  sleep 10
  step "SIGSEGV to the browser after 10 s"
  segv "$b1"
  b2=$(browser "$b1")
  sleep 2
  shot 01-after-crash 0
  check "a new browser, the same two tabs, the first shown" \
    "$(( $([[ -n $b2 ]]; echo $?) + $(diag "0 if len(d['tabs'])==2 and d['active_tab']==1 else 1") ))" "browser $b2; $(tabs_now)"
  check "the notice in the status strip" "$(diag "0 if d['status']=='notice' else 1")" "$(diag "d['status']")"
  check "the new browser has the browser's name, not the supervisor's" \
    "$([[ $(cat /proc/$b2/comm 2>/dev/null) == "$name" ]]; echo $?)" "browser $b2 $(cat /proc/$b2/comm 2>/dev/null)"
  check "one record in crashes.log, mode 0600, nothing of a page" \
    "$([[ $(crashes) == 1 && $(stat -c %a "$out/state/sighurt/crashes.log") == 600 ]] && ! grep -q demo "$out/state/sighurt/crashes.log"; echo $?)" \
    "$(cat "$out/state/sighurt/crashes.log" 2>/dev/null)"
  step "SIGSEGV again within 10 s of the restart"
  segv "$b2"
  b3=$(browser "$b2")
  sleep 2
  shot 02-quick-crash 0
  check "the guard: a home tab after the two restored, shown, and no page view" \
    "$(diag "0 if len(d['tabs'])==3 and d['active_tab']==3 and not any(x['role']=='view' for x in t) else 1")" "$(tabs_now)"
  step "the third crash within a minute"
  segv "$b3"
  ended
  check "the supervisor gives up and dies by SIGSEGV" "$([[ $code == $((128 + 11)) && $(crashes) == 3 ]]; echo $?)" \
    "exit $code; $(tail -1 "$out/state/sighurt/crashes.log")"
  check "and says so on stderr" "$(grep -q 'not started again' "$out/sig.log"; echo $?)" "$(grep 'not started again' "$out/sig.log")"
  check "no browser left" "$([[ -z $(pgrep -P "$sig_pid") ]] && ! kill -0 "$b3" 2>/dev/null; echo $?)" "browser $b3"

  start_sig demo://pattern
  b=$(browser)
  kill -TERM "$sig_pid"
  ended
  check "SIGTERM to the supervisor: the browser saves, both exit 0" \
    "$([[ $code == 0 ]] && ! kill -0 "$b" 2>/dev/null && grep -q 'demo://pattern' "$out/state/sighurt/session.toml"; echo $?)" "exit $code"

  start_sig demo://pattern
  b=$(browser)
  kill -KILL "$sig_pid"
  wait "$sig_pid" 2>/dev/null
  for _ in $(seq 100); do kill -0 "$b" 2>/dev/null || break; sleep 0.1; done
  check "SIGKILL to the supervisor: its browser quits by itself" "$(! kill -0 "$b" 2>/dev/null; echo $?)" \
    "browser $b $(cat /proc/$b/status 2>/dev/null | grep State)"

  start_sig demo://pattern
  key -M ctrl q -m ctrl
  ended
  check "a normal quit: the exit code passes through" "$([[ $code == 0 ]]; echo $?)" "exit $code"
  ;;

commands)
  # The experience's commands, reached three ways: the default experience defines help.
  cat > "$out/config/sighurt/config.toml" <<'CONF'
version = 1
[engines]
default = "demo"
[routing.demo]
schemes = ["demo"]
[keys]
"ctrl-g" = "help"
[input.buttons]
forward = "help"
CONF
  start_sig demo://pattern
  tab_count="len(d['tabs'])"
  check "the configuration is valid: no notice" "$(diag "0 if d['status']!='notice' else 1")" "$(diag "d['status']")"
  step ":help from the command line"
  key ':'
  wtype help
  key -k Return
  sleep 1
  check ":help opens a tab" "$(diag "0 if $tab_count==2 else 1")" "$(diag "$tab_count") tabs"
  step "ctrl-g, bound to help in [keys]"
  key -M alt 1 -m alt
  key -M ctrl g -m ctrl
  sleep 1
  check "ctrl-g opens a tab" "$(diag "0 if $tab_count==3 else 1")" "$(diag "$tab_count") tabs"
  step "the forward button over the page, help in [input.buttons]"
  key -M alt 1 -m alt
  point 640 400
  echo click extra >&3
  sleep 1
  check "the forward button opens a tab" "$(diag "0 if $tab_count==4 else 1")" "$(diag "$tab_count") tabs"
  key -M alt 1 -m alt
  key q
  wait "$sig_pid"
  ;;

actions)
  # The default keymap, as `example`. The demo engine prints what it received (scroll, copy,
  # reload) as `demo-status:` lines on stderr, which is sig.log.
  cat > "$out/config/sighurt/config.toml" <<'CONF'
version = 1
[engines]
default = "demo"
[routing.demo]
schemes = ["demo"]
CONF
  export SIG_DEMO_STATUS_LOG=1
  session=$out/state/sighurt/session.toml
  # win_title: the sig window's title as the compositor has it.
  win_title() {
    swaymsg -t get_tree | python3 -c '
import json, sys
def walk(n):
    yield n
    for c in n.get("nodes", []) + n.get("floating_nodes", []):
        yield from walk(c)
for n in walk(json.load(sys.stdin)):
    if n.get("app_id") == "sighurt":
        print(n.get("name")); break'
  }
  received() { grep -c "^demo-status: $1" "$out/sig.log"; }
  run() { key :; key "$1"; key -k Return; }
  start_sig demo://resize demo://pattern
  dash=$'—'
  title=$(win_title)
  check "the window's title is the shown page's and Sighurt" "$([[ $title == "Demo: resize $dash Sighurt" ]]; echo $?)" "title '$title'"
  step "tab 2 by :tab.select 2"
  run 'tab.select 2'
  sleep 0.3
  title=$(win_title)
  check "another tab changes the title" "$([[ $title == "Demo: pattern $dash Sighurt" ]]; echo $?)" "title '$title'"
  run 'tab.select 1'
  sleep 0.3

  step ":page.scroll down half over demo://resize (pointer over the page)"
  point 640 400
  sleep 0.3
  half=$(diag "[round(x['height']/2) for x in t if x['role']=='view' and x['shown']][0]")
  before=$(received "scroll pixels")
  run 'page.scroll down half'
  sleep 0.4
  line=$(grep "^demo-status: scroll pixels" "$out/sig.log" | tail -1)
  check "page.scroll down half sends a pixel wheel of half the page's height" \
    "$([[ $(received 'scroll pixels') == $((before + 1)) && $line == "demo-status: scroll pixels 0,$half at "* ]]; echo $?)" "'$line' (half height $half)"
  shot 01-scroll-down-half
  key h
  line=$(grep "^demo-status: scroll wheel" "$out/sig.log" | tail -1)
  check "h scrolls left by a line (a wheel of -40,0)" "$([[ $line == "demo-status: scroll wheel -40,0 at "* ]]; echo $?)" "'$line'"

  step "y s: the page's selection reaches the clipboard"
  key y
  key s
  sleep 0.5
  clip=$(timeout 2 wl-paste --no-newline 2>&1)
  check "y s asks the engine to copy and the clipboard holds its selection" \
    "$([[ $clip == 'demo selection' && $(received 'copy requested') == 1 ]]; echo $?)" "clipboard '$clip', $(received 'copy requested') copy request(s)"
  wl-copy cleared
  key -M ctrl c -m ctrl
  sleep 0.5
  clip=$(timeout 2 wl-paste --no-newline 2>&1)
  check "ctrl-c does the same" "$([[ $clip == 'demo selection' ]]; echo $?)" "clipboard '$clip'"

  step "R: reload past the cache"
  key -M shift r -m shift
  sleep 0.4
  check "R reloads past the cache" "$([[ $(received 'reloaded past the cache') == 1 ]]; echo $?)" \
    "$(received 'reloaded past the cache') time(s)"
  key -k F5
  check "a plain reload does not" "$([[ $(received 'reloaded past the cache') == 1 ]]; echo $?)" \
    "$(received 'reloaded past the cache') time(s) in all"

  step "wl-copy demo://pattern; p opens it here, P in a new tab"
  wl-copy demo://pattern
  key p
  sleep 0.7
  check "p opens the clipboard's address in the tab" \
    "$(diag "0 if d['active_tab']==1 and len(d['tabs'])==2 else 1")" "$(tabs_now)"
  title=$(win_title)
  check "and the tab shows it" "$([[ $title == "Demo: pattern $dash Sighurt" ]]; echo $?)" "title '$title'"
  shot 02-pattern-by-p
  key -M shift p -m shift
  sleep 0.7
  check "P opens it in a new tab" "$(diag "0 if len(d['tabs'])==3 and d['active_tab']==3 else 1")" "$(diag "len(d['tabs']), d['active_tab']") (tabs, active)"

  step "ctrl+wheel over the page: zoom, and no scroll"
  run 'tab.select 1'
  run 'page.open demo://resize'
  sleep 0.5
  point 640 400
  sleep 0.2
  scrolls=$(received 'scroll')
  wtype -M ctrl -s 1500 -m ctrl &
  held=$!
  sleep 0.5
  echo "scroll -1" >&3
  sleep 0.5
  wait "$held"
  for _ in $(seq 20); do
    z=$(grep -m1 '^zoom = ' "$session" 2>/dev/null)
    [[ -n $z && $z != 'zoom = 1.0' ]] && break
    sleep 0.25
  done
  step "session first tab: $z"
  check "ctrl+wheel up zooms in" "$([[ -n $z && $z != 'zoom = 1.0' ]]; echo $?)" "session first tab: ${z:-no zoom line}"
  check "and the page gets no scroll" "$([[ $(received 'scroll') == "$scrolls" ]]; echo $?)" "$(received 'scroll') scroll lines (before: $scrolls)"
  shot 03-ctrl-wheel-zoom
  key q
  wait "$sig_pid"
  key q
  wait "$sig_pid"
  ;;

clipboard)
  cat > "$out/config/sighurt/config.toml" <<'CONF'
version = 1
[engines]
default = "demo"
[routing.demo]
schemes = ["demo"]
CONF
  export SIG_DEMO_STATUS_LOG=1
  received() { grep -c "^demo-status: $1" "$out/sig.log"; }
  # The demo engine's picture (engines/sighurt-engine-demo's DEMO_PNG), as hex.
  demo_png=89504e470d0a1a0a0000000d49484452000000020000000208060000007\
2b60d2400000010494441547\
89c63f8cfc0f01f0a21140045cc07f966cbff39000000004945\
4e44ae426082
  start_sig demo://pattern demo://copy-image
  step "a text on the clipboard, ctrl-v in NORMAL"
  wl-copy 'pasted text'
  key -M ctrl v -m ctrl
  sleep 0.6
  check "ctrl-v in NORMAL asks the engine to paste and the page gets the text" \
    "$([[ $(received 'paste requested') == 1 && $(received 'pasted text pasted text') == 1 ]]; echo $?)" \
    "$(received 'paste requested') request(s), $(grep '^demo-status: pasted' "$out/sig.log" | tr '\n' ';')"
  step "a picture on the clipboard, ctrl-v in NORMAL"
  python3 - "$demo_png" > "$out/clip.png" <<'PY'
import sys
sys.stdout.buffer.write(bytes.fromhex(sys.argv[1]))
PY
  wl-copy --type image/png < "$out/clip.png"
  key -M ctrl v -m ctrl
  sleep 0.8
  size=$(stat -c %s "$out/clip.png")
  check "a PNG on the clipboard is pasted as one file" \
    "$([[ $(received "pasted file image.png image/png $size bytes") == 1 ]]; echo $?)" \
    "$(grep '^demo-status: pasted file' "$out/sig.log" | tr '\n' ';')"
  step "the command line's :page.paste does the same"
  key :
  wtype 'page.paste'
  key -k Return
  sleep 0.8
  check ":page.paste pastes too" "$([[ $(received 'paste requested') == 3 ]]; echo $?)" \
    "$(received 'paste requested') request(s)"

  step "a site's copy-image button: a click writes a PNG"
  key -M alt 2 -m alt
  sleep 0.5
  wl-copy cleared
  sleep 0.3
  types=$(timeout 2 wl-paste --list-types 2>&1)
  check "nothing is on the clipboard as a picture before the click" \
    "$([[ $types != *image/png* ]]; echo $?)" "types '$types'"
  click 640 400
  sleep 0.8
  got=$(timeout 2 wl-paste --type image/png 2>/dev/null | python3 -c 'import sys,binascii; print(binascii.hexlify(sys.stdin.buffer.read()).decode())')
  check "the click puts the page's PNG on the clipboard, byte for byte" \
    "$([[ $got == "$demo_png" ]]; echo $?)" "read back ${#got} hex digits (expected ${#demo_png})"
  key q
  wait "$sig_pid"
  ;;

disconnect)
  start_sig demo://animation demo://pattern
  step "kill the compositor"
  kill -TERM "$SIG_SWAY_PID"
  wait "$sig_pid"; code=$?
  check "losing the compositor exits with 1" "$([[ $code == 1 ]]; echo $?)" "exit code $code"
  check "and says why" "$(grep -q 'Wayland connection is gone' "$out/sig.log"; echo $?)" \
    "$(grep -o 'the Wayland connection is gone.*' "$out/sig.log" | head -1)"
  check "the session was saved" "$(grep -c 'demo://' "$out/state/sighurt/session.toml" | awk '{print ($1 >= 2) ? 0 : 1}')" "session.toml"
  ;;

tab)
  start_sig demo://pattern
  sock=$out/state/sighurt/sig.sock
  check "the window sig listens on sig.sock (mode 0600)" \
    "$([[ -S $sock && $(stat -c %a "$sock") == 600 ]]; echo $?)" "$(stat -c '%F %a' "$sock" 2>&1)"
  step "sig --tab demo://animation, with a token"
  XDG_ACTIVATION_TOKEN=made-up-token timeout 10 "${sig_bin:-$tdir/debug/sig-headless-e2e}" --tab demo://animation \
    > "$out/client.log" 2>&1
  code=$?
  check "the client exits 0 at once" "$code" "exit code $code"
  sleep 1
  shot 01-after-tab
  check "two tabs, the new one shown" "$(shows_tab 2)" "$(tabs_now)"
  check "the status strip says so" "$(diag "0 if d['status']=='notice' else 1")" "$(diag "d['status']")"
  check "the compositor's activation did not end sig" "$(kill -0 "$sig_pid" 2>/dev/null; echo $?)" "pid $sig_pid"
  kill -TERM "$sig_pid"
  wait "$sig_pid"; code=$?
  check "SIGTERM quits cleanly" "$code" "exit code $code"
  check "sig.sock is gone after the quit" "$([[ ! -e $sock ]]; echo $?)" "$(ls "$out/state/sighurt" | tr '\n' ' ')"
  step "a stale socket: sig --tab starts a sig of its own and replaces it"
  python3 -c "import socket,sys; s=socket.socket(socket.AF_UNIX); s.bind(sys.argv[1])" "$sock"
  check "a dead sig left its socket file" "$([[ -S $sock ]]; echo $?)" "$(stat -c '%F' "$sock" 2>&1)"
  start_sig --tab demo://pattern
  check "the new sig shows its page" "$(diag "0 if sum(1 for x in t if x['role']=='view')==1 else 1")" "$(tabs_now)"
  timeout 10 "${sig_bin:-$tdir/debug/sig-headless-e2e}" --tab demo://animation > "$out/client2.log" 2>&1
  code=$?
  sleep 0.5
  # The session the first run saved (two tabs) is restored beside the address: the new tab is the fourth.
  check "and now listens: the next --tab is handed over" "$(( code + $(shows_tab 4) ))" "exit code $code; $(tabs_now)"
  kill -TERM "$sig_pid"
  wait "$sig_pid"
  ;;
esac
finish
