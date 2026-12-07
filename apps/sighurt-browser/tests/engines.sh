#!/usr/bin/env bash
# End-to-end tests of `sig` with its default engines, Servo, Wasm and WPE WebKit, in a private
# headless sway with the GLES2 renderer (the GPU), on a D-Bus session of their own
# (engines/sighurt-engine-wpe/tests/private-bus): never on the desktop, since they type and click. Builds
# `sig` (default features, with the line chrome compiled in too, which only `showcase`
# selects; the example configuration is the keymap of `showcase`, the others select `bindings`), the virtual-pointer helper and the example guests with tools/cargo,
# then runs the scenarios below inside `tools/headless-sway --renderer gles2`, printing PASS or
# FAIL for each check. A local web server (`serve.py`) serves `tests/pages` and the guests;
# the test guests in `tests/guests` are WAT, which Wasmtime compiles as it does binaries. Only
# https://example.com/ needs the network. Servo builds here only when the desktop is free
# (`tools/heavy` refuses it otherwise); then run it on louise-pc through tools/remote. WPE
# WebKit must be installed (docs/rewrite/WPE.md).
#
# The checks read what `sig` itself says: its diagnostics (which tab and view are shown, each
# tab's loading and history state, frame and readback counters, with Servo's GL reads audited:
# SIG_AUDIT_GL=1), its session file (the address and history segments of each tab, where the
# test pages report what they received through their address), its log, the server's log, and
# screenshot pixels. Screenshots, logs and diagnostics go to OUT; look at the screenshots too.
#
#   apps/sighurt-browser/tests/engines.sh OUT                  build, then run every scenario
#   apps/sighurt-browser/tests/engines.sh --no-build OUT       run with what is in target/
#   apps/sighurt-browser/tests/engines.sh OUT servo cross      only these scenarios
#
# Scenarios, each with a fresh configuration, session and profile:
#   servo   M4 at browser level: local pages, https://example.com/ and a WebGL page; open, close
#           and switch tabs; text input (å, ä, ö, a dead key) and the clipboard both ways;
#           pointer positions and page size at scales 1, 1.25, 1.5 and 2; a wheel notch; back
#           and forward through same-document entries; reload; stop; keys sent with
#           page.send-key; [input] scroll-speed applied live; idle and animation without chrome
#           repaints; zero readbacks; a clean quit with Servo shut down
#   wasm    M5 at browser level: hello-sighurt, gradient-demo, raf-demo, timer-demo and
#           events-demo run and take input; a guest looping in on_frame and one calling the host
#           in a loop are stopped while the chrome keeps working; invalid drawing fails safely;
#           a guest's download goes into the download folder whatever its name says; busy
#           guests don't hold up typing in the address bar
#   cross   one tab across the engine boundary: a Servo page, a Wasm app, back and forward
#           through both engines' entries, a third segment, and the segments restored after a
#           restart
#   settings  [engines.servo] and [engines.wpe] user-agent (the header the engine sends and
#           navigator.userAgent) and storage = "ephemeral" for Servo, WPE and Wasm (no profile,
#           no store or cache left after quitting); a [keywords] template; page.open-in wasm for
#           an app routing sends to Servo, and back to the Servo page; a changed engine setting's
#           restart notice
#   links   links in a Servo page follow the routing: a click on a link to an app on a Wasm
#           origin, or on a host [routing.wasm] hosts claims, opens it in the Wasm engine; a page
#           that sends itself there without a click, and the links of a view page.open-in chose,
#           stay in Servo
#   wpe     WPE WebKit in sig: what the executable exports and what binds to it; a page on a
#           host [routing.wpe] hosts claims, and https://example.com/ with page.open-in wpe;
#           text input (å, ä, ö, a dead key) and the clipboard both ways; idle, and a WebGL page
#           animating without chrome repaints and with no CPU copy (DMA-BUF), and idle across
#           the whole process tree (WebKit's processes too) with it shown or hidden; one tab
#           across Servo, WPE and Wasm, back and forward; links between Servo and WPE following
#           the routing, and a script's navigation staying in WPE; WebKit's web processes killed
#           and a reload; closing every WPE tab ends WebKit's web processes; the profile WebKit
#           keeps
#   showcase  a configuration that changes much: the example keymap (J and K, Escape and the
#           INSERT MODE indicator, typing in a page field in INSERT mode, a command line), the standard chrome's tab list
#           on the left and chrome.toggle-tabs, [ui] font-size, a [routing.wpe] hosts rule, a
#           [keywords] template; a color added while sig runs applies at once and the keymap goes on working, and a
#           new [ui] chrome gets a notice; started again, the line chrome with the same keymap, showing INSERT MODE
#   labels  the engine labels: a Servo page, a page [routing.wpe] hosts gives WPE and sig://home
#           are labelled servo, wpe and nothing, in their tabs and the address bar; engine-label =
#           false turns them off while sig runs; the line chrome names the page's engine too
#   switch  page.switch-engine moves https://example.com/ from Servo to WPE and back, checked
#           from the diagnostics and the session's history segments
#   find    find in page through the engines: in WPE, :page.find counts the matches (WebKit
#           says no current one), smart case, page.find-next, no match and page.find-stop; in
#           Servo, which can't find in page, the tab's search says so and a notice shows
#   paste   pasting files into a page, in Servo and in WPE: a picture on the clipboard
#           (wl-copy -t image/png) and copied files (text/uri-list) reach the page's paste
#           listener as files, with their names, types, sizes and contents; text still pastes as
#           text; WPE's Shift+Insert pastes too, and a page whose listener cancels every paste at
#           once still gets the files; a page's own clipboard read (readText after a key) gets
#           no file; the same in NORMAL (ctrl-v and :page.paste paste text and a picture), a
#           page's copy-image button puts a PNG on the clipboard in WPE WebKit and none in
#           Servo (0.7 has no clipboard.write), and a write with no click puts nothing
#   downloads  downloads in Servo and in WPE, from a page that set an HttpOnly cookie
#           (serve.py's /dl/): an attachment the server gives only with that cookie, a redirect
#           to it (a second file beside the first), a redirect to another site (which gets no
#           cookie), a zip with no name, a text file a `download` link names, a file the page's
#           script makes (a detached link to a blob, revoked at once), the tab keeping its page;
#           page.save (ctrl-s) of an HTML page behind the cookie and of a data: page, and a
#           notice with no file for sig://help; then download.cancel on a slow download, which leaves no file behind
#   choose  choosing files for a page's file field, in Servo and in WPE: a click on the field
#           opens the address line holding :file.choose, the path typed there (a name with a
#           space and a percent sign; in WPE one named a%2fb.txt next to a/b.txt, which WebKit
#           would decode to) reaches the page's change listener as that file with its size; a
#           relative path is refused and the line opens again holding it; Escape then a key in the
#           page cancels (the page hears it); Escape then the line again (ctrl-l) and file.choose
#           still picks the file
#   crash   pages that killed sig through Servo stay harmless: timers due together whose
#           callbacks a GC collected while the first ran (servo/servo#48538, the user's SIGSEGV in
#           JS::GetNonCCWObjectGlobal), intervals under collections, a timer cleared by one due
#           with it (it ran once in Servo 0.7), a document parsed by a script in a srcdoc
#           frame (it panicked the page's thread: openfront.io's advertisements), callbacks
#           from other realms
#           whose frames are removed or navigated (timers, animation frames, microtasks,
#           promises, observers, listeners) and WebGL buffer churn: each page in its own sig,
#           which must report the page's result in its title and still be running
#   fullscreen  a page's element fullscreen in Servo and in WPE: a click on the page's button
#           makes the page and the window fullscreen (the page fills the output, the chrome
#           hides); Escape (unbound: the core's own) leaves both and the page sees it; a click
#           enters again; tab.next leaves; f11 during it leaves both; a page asking at load is
#           refused; in WPE, the window losing the keyboard (another workspace) leaves it
#   hints   link hints in Servo and in WPE (f, F and y l bound in [keys]): f shows the hint
#           overlay with labels over the page (pixels), a follows the first link; F and s open
#           the second in a new tab; y l and d copy the third's address and follow nothing; f
#           and the field's label focus the field, and typing reaches it; Escape ends hint mode;
#           the link in a same-origin frame is labelled and followed in the frame; three more
#           times the field is focused and typed into and the page opened again from the
#           address line, and f still starts hint mode (Servo may report the old page's field
#           after the new page's commit, in about two tries of five; then f was no command); on a page
#           its script scrolled, the first label is the visible link's; 2 000 links are labelled
#           with a notice that the answer was cut; y i (page.hint image) on /pic/start.html: a PNG
#           the server gives only with the page's cookie lands on the clipboard byte for byte, and
#           a JPEG lands as a valid PNG of its pixel size (wl-paste), each with a notice
#   actions  the browser actions, in Servo and in WPE: :page.copy puts the page's selection on the
#           clipboard (read back with wl-paste) while a page's own writeText from a timer does
#           not; :page.scroll down half, down 3, right, bottom and top move the page by the
#           amounts the page reports; :page.reload revalidates and :page.reload hard doesn't
#           in WPE (the server logs conditional requests), in Servo it shows the notice that it
#           can't and reloads; a click on a mailto: link hands the address to xdg-open (a fake
#           one first on sig's PATH) and a script's navigation to mailto: doesn't
#   ask     the prompt (docs/rewrite/prompt-2026-11-29.md) in Servo and in WPE, from
#           pages/ask.html, whose answers the server logs: confirm (Enter yes, Down Enter no), prompt
#           (typed over the default; Escape is null), a <select> (Down, Enter), six alerts in a row
#           (three answered, the rest dismissed by the loop guard, no prompt left), a confirm asked
#           while its tab is in the background (dismissed), HTTP basic authentication (user name,
#           then password; the password in no log), beforeunload (Escape stays, Enter leaves), and
#           in WPE geolocation (Enter refuses, Up Enter allows, a refusal remembered)
#   input   what a hand does that the other scenarios' still pointer and plain keys do not, in
#           Servo and in WPE. pages/pointer.html: a drag (press, ten moves, release) moves a
#           slider that captures the pointer (Radix UI's, as on chatgpt.com), one of mouse events
#           on the document, one of pointer events on the window and the engine's own range
#           input; a move with the button down says buttons 1; a click on a canvas counts the
#           way openfront.io counts it (pointerdown on the canvas, pointerup on the window, less
#           than 10 px between them by event.x and event.y), also when the pointer moves 3 px
#           between press and release. pages/overlay.html: an empty, transparent element laid
#           over a canvas that takes no pointer events (how openfront.io takes its map's input)
#           gets the click, the drag and the wheel, and a button above it its own click.
#           pages/typing.html: a character typed with AltGr held
#           ("@" on a Swedish keyboard) and one typed with Caps Lock held go into an <input>, a
#           <textarea> and editable content whose caret the page placed (as ChatGPT's box does)
#   style   what the vendored style engine must keep, in Servo, and in WPE for comparison.
#           pages/fill.html: a cover faded out and a text faded in by animations that fill
#           forwards (how stardance.hackclub.com removes its loading screen) keep their end
#           state when the page adds a stylesheet and when a class of theirs changes; stylo
#           0.22.0 lost both, and the page stayed covered
#           pages/ends.html: what an element shows once its animation or transition is over
#           while another animation goes on (Servo styles it one last time at the tick in
#           which it ends, and not at every tick after it)
#           pages/adopted.html: constructed style sheets that a document and a shadow tree
#           adopt (Servo's preference for them is on in sig's baseline)
#           pages/fonts.html: a font the page names that the system has only a stand-in for
#           (Arial, for which fontconfig gives Liberation Sans) is set in the stand-in, and
#           a local() source in Servo is not; skipped where fontconfig has no stand-in
#
# Exits with the number of failed checks.
set -u
# The tree's own experience: a SIGHURT_EXPERIENCE from the caller would build another sig
# under the same name in the shared target (docs/rewrite/customization-2026-11-29.md, B).
unset SIGHURT_EXPERIENCE
repo=$(cd "$(dirname "$0")/../../.." && pwd)
cd "$repo"
tdir=$(realpath -m "${CARGO_TARGET_DIR:-target}")
guests=(hello-sighurt gradient-demo raf-demo timer-demo events-demo)

if [[ ${1:-} != --inside ]]; then
  build=1
  [[ ${1:-} == --no-build ]] && { build=0; shift; }
  out=$(realpath -m "${1:?usage: engines.sh [--no-build] OUT [SCENARIO ...]}")
  shift
  scenarios=("$@")
  [[ ${#scenarios[@]} == 0 ]] && scenarios=(servo crash wasm cross settings links wpe showcase labels switch find fullscreen paste choose actions downloads hints ask input style)
  mkdir -p "$out"
  # Other builds replace target/debug/sig (the demo engine's tests build it with other
  # features); this link keeps the binary these runs use. It is made under the same hold of the
  # machine's lock as the build, so no other build can come between them.
  link="ln -f $(printf '%q' "$tdir/debug/sig") $(printf '%q' "$tdir/debug/sig-engines-e2e")"
  if [[ $build == 1 ]]; then
    SIG_WHAT="servo build: sig (default features) for engines.sh" tools/heavy bash -c \
      "cargo build -p sighurt-browser --features chrome-line --bins \
       --example virtual-pointer && $link" || exit 1
    SIG_WHAT="build the example guests for engines.sh" tools/cargo build \
      --target wasm32-unknown-unknown --release "${guests[@]/#/-p}" || exit 1
  else
    $link || exit 1
  fi
  failed=0
  for scenario in "${scenarios[@]}"; do
    tools/heavy tools/headless-sway --renderer gles2 -- engines/sighurt-engine-wpe/tests/private-bus \
      "$0" --inside "$out/$scenario" "$scenario"
    failed=$((failed + $?))
  done
  echo "engines.sh: $failed failed check(s); screenshots and logs in $out"
  exit $failed
fi

# ── Inside the private compositor ─────────────────────────────────────────────────────────
out=$2 scenario=$3
[[ -n ${WAYLAND_DISPLAY:-} && $XDG_RUNTIME_DIR == /tmp/sighl.* ]] || {
  echo "engines.sh: run me through tools/headless-sway" >&2
  exit 2
}
rm -rf "$out"
mkdir -p "$out/config/sighurt" "$out/state" "$out/data" "$out/cache" "$out/downloads" "$out/guests"
export XDG_CONFIG_HOME=$out/config XDG_STATE_HOME=$out/state XDG_DATA_HOME=$out/data
export XDG_CACHE_HOME=$out/cache XDG_DOWNLOAD_DIR=$out/downloads
export SIG_DIAG=1 SIG_AUDIT_GL=1 RUST_LOG=${RUST_LOG:-warn}
# sig's crash supervisor off: these tests signal and measure the pid they start (docs/rewrite/recover-2026-11-29.md)
export SIG_NO_RESTART=1
export PATH="$(nix-build nix/nixpkgs.nix -A wl-clipboard --no-out-link 2>/dev/null)/bin:$PATH"
sig=$tdir/debug/sig-engines-e2e
probe=apps/sighurt-browser/tests/probe.py
session=$out/state/sighurt/session.toml
# The web server, which also serves the guests (/guests/NAME).
python3 apps/sighurt-browser/tests/serve.py apps/sighurt-browser/tests/pages "$out/guests" "$out/port" \
  "$out/server.log" &
server_pid=$!
for _ in $(seq 50); do [[ -s $out/port ]] && break; sleep 0.1; done
base=http://127.0.0.1:$(cat "$out/port")
served() { grep -c " GET $1\$" "$out/server.log"; }
# Downloads go to the run's folder: the desktop's comes from user-dirs.dirs, not the environment.
cat > "$out/config/sighurt/config.toml" <<CONF
version = 1
[downloads]
directory = "$out/downloads"
[routing.wasm]
origins = ["$base"]
[input]
keymap = "bindings"
[keys]
"ctrl-t" = "tab.new"
"ctrl-w" = "tab.close"
"ctrl-tab" = "tab.next"
"alt-1" = "tab.select 1"
"alt-2" = "tab.select 2"
"alt-3" = "tab.select 3"
"alt-4" = "tab.select 4"
"alt-5" = "tab.select 5"
"alt-6" = "tab.select 6"
"alt-7" = "tab.select 7"
"alt-8" = "tab.select 8"
"alt-9" = "tab.select 9"
"ctrl-l" = "location.focus"
"f5" = "page.reload"
"f7" = "page.stop"
"alt-left" = "page.back"
"alt-right" = "page.forward"
"alt-j" = "page.send-key end"
"alt-k" = "page.send-key home"
"ctrl-q" = "browser.quit"
CONF
# The example guests, and the test guests in WAT, which Wasmtime compiles as it does binaries.
for name in "${guests[@]}"; do
  cp "$tdir/wasm32-unknown-unknown/release/${name//-/_}.wasm" "$out/guests/$name.wasm"
done
for wat in apps/sighurt-browser/tests/guests/*.wat; do
  cp "$wat" "$out/guests/$(basename "$wat" .wat).wasm"
done

failures=0
# check NAME ANSWER: ANSWER is "0 detail" (pass) or "1 detail" (fail), as probe.py prints.
check() {
  if [[ $2 == 0* ]]; then echo "PASS $scenario: $1 (${2:2})"; else
    echo "FAIL $scenario: $1 (${2:2})"; failures=$((failures + 1)); fi
}
# answer STATUS DETAIL: an answer from a shell test's exit status.
answer() { if [[ $1 == 0 ]]; then echo "0 $2"; else echo "1 $2"; fi; }
info() { echo "INFO $scenario: $*"; }
step() { echo "[$(date +%T.%3N)] $*" >> "$out/steps.log"; }
shot() { sleep "${2:-0.5}"; grim "$out/$1.png"; step "screenshot $1"; }
now() { python3 -c 'import time; print(f"{time.monotonic():.6f}")'; }

# Input devices that stay plugged in (wtype and wlrctl plug in a new device per command, so
# sig could miss events sent before it has bound the new wl_keyboard or wl_pointer).
setpriv --pdeathsig TERM wtype -s 3600000 ' ' &
keyboard=$!
mkfifo "$XDG_RUNTIME_DIR/pointer"
"$tdir/debug/examples/virtual-pointer" < "$XDG_RUNTIME_DIR/pointer" &
pointer_pid=$!
exec 3> "$XDG_RUNTIME_DIR/pointer"
# The helpers hold tools/heavy's lock with this script: they end with it, however it ends.
trap 'kill "$keyboard" "$pointer_pid" "$server_pid" ${sig_pid:-} 2>/dev/null' EXIT
layout_w=1280 layout_h=800
# The chrome above the page is 84 logical pixels tall at every scale.
chrome_h=84
point() { echo "move $1 $2 $layout_w $layout_h" >&3; }
# The pointer rests a moment before the click, so a link under it is the page's status text
# when the button goes down: a link the routing gives another engine follows it only then.
click() { point "$1" "$2"; sleep 0.3; echo click >&3; sleep 0.2; }
key() { wtype "$@"; sleep 0.25; }
# wait_sig: waits for sig to exit, at most 15 s (its shutdown is bounded at 5 s); a sig still
# running then is killed and the exit code is 124, so a quit that never arrives fails its check
# instead of hanging the whole run.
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
# open URL: types URL into the address bar of the active tab and opens it.
open() { key -M ctrl l -m ctrl; key "$1"; key -k Return; }
scale() {
  swaymsg -q output HEADLESS-1 scale "$1"
  layout_w=$(python3 -c "print(round(1280 / $1))") layout_h=$(python3 -c "print(round(800 / $1))")
}

sig_pid=
start_sig() {
  "$sig" --diagnostics "$out/diag.json" "$@" >> "$out/sig.log" 2>&1 &
  sig_pid=$!
  sleep 2
}
# until_ok SECONDS PROBE-ARGS...: asks probe.py every 0.25 s until its verdict holds, for at
# most SECONDS; prints its last answer.
until_ok() {
  local end=$((SECONDS + $1)) reply
  shift
  while :; do
    reply=$(python3 "$probe" "$@" 2>&1)
    [[ $reply == 0* || $SECONDS -ge $end ]] && break
    sleep 0.25
  done
  echo "$reply"
}
sess() { until_ok "$1" session "$session" "$2"; }
dg() { until_ok "$1" diag "$sig_pid" "$out/diag.json" "$2"; }
# value EXPR: a diagnostics value now.
value() { local r; r=$(python3 "$probe" diag "$sig_pid" "$out/diag.json" "True, $1"); echo "${r:2}"; }
# shows_tab N [ENGINE]: tab N is active and its view, of ENGINE if given, the one shown.
shows_tab() {
  dg 5 "d['active_tab']==$1 and shown is not None and shown['tab']==$1 and ('${2:-}' in ('', shown['engine'])), (d['active_tab'], shown and (shown['tab'], shown['engine']))"
}
# counted SECONDS: the counters' growth over SECONDS, as "frames chrome_paints wakeups".
counted() {
  local before after
  before=$(value "(c['page_frames_presented'], c['chrome_paints'], c['wakeups'])")
  sleep "$1"
  after=$(value "(c['page_frames_presented'], c['chrome_paints'], c['wakeups'])")
  python3 -c "a=$before; b=$after; print(*(y - x for x, y in zip(a, b)))"
}
# typing: types eight letters into the address bar one by one, each timed from just before wtype
# starts until sig's next paint of the chrome strip (so wtype's own start is included), then
# Escape; prints "median max lost" in milliseconds.
typing() {
  local times=() t0 ch
  key -M ctrl l -m ctrl
  sleep 0.3
  for ch in a b c d e f g h; do
    t0=$(now)
    wtype "$ch"
    sleep 0.3
    times+=("$(python3 "$probe" after "$out/sig.log" "$t0" 'chrome surface=chrome')")
  done
  key -k Escape
  python3 -c 'import statistics, sys
v = [float(x) for x in sys.argv[1:] if x != "none"]
print(f"{statistics.median(v) if v else 0:.1f} {max(v, default=0):.1f} {len(sys.argv) - 1 - len(v)}")' "${times[@]}"
}
# colour NAME X Y: takes screenshot NAME and prints its pixel at output (X, Y), as "r g b".
colour() {
  grim -t ppm "$out/$1.ppm"
  python3 "$probe" png "$out/$1.ppm" "$out/$1.png"
  python3 "$probe" pixel "$out/$1.ppm" "$2" "$3"
}
finish() {
  exec 3>&-
  kill "$keyboard" "$pointer_pid" "$server_pid" 2>/dev/null
  wait "$keyboard" "$pointer_pid" "$server_pid" 2>/dev/null
  grep -q 'panicked' "$out/sig.log" && check "no panic" "1 see sig.log"
  cp "${SIG_SWAY_LOG:-/dev/null}" "$out/sway.log" 2>/dev/null
  exit $failures
}
check "the compositor renders with the GPU" "$(answer "$([[ $SIG_SWAY_RENDERER == gles2 ]]; echo $?)" "sway's renderer: $SIG_SWAY_RENDERER")"

case $scenario in
crash)
  # page:title the page reaches when its work is done
  for item in timers-gc:"timers-gc ok" interval-gc:"interval-gc ok" timers-cancel:"timers-cancel ok" \
    srcdoc-parser:"srcdoc-parser ok" \
    foreign-callbacks:"foreign-callbacks ok" webgl-buffers:"webgl-buffers done"; do
    page=${item%%:*} want=${item#*:}
    step "$page in Servo"
    # A fresh session: a sig that crashed left its tabs to restore.
    rm -f "$session"
    start_sig "$base/$page.html"
    case $page in
    timers-gc | interval-gc | timers-cancel | srcdoc-parser)
      # A title alone rewrites no session file, so these tell the server when they are done.
      for _ in $(seq 360); do [[ $(served "/done/$page-ok") -ge 1 ]] && break; sleep 0.25; done
      check "$page: the page finishes in Servo" \
        "$(answer "$([[ $(served "/done/$page-ok") -ge 1 ]]; echo $?)" "$(grep -o ' GET /done/[a-z-]*' "$out/server.log" | tail -1)")"
      ;;
    *)
      check "$page: the page finishes in Servo" \
        "$(sess 90 "url(1)=='$base/$page.html' and seg(1)['engine']=='servo' and (seg(1).get('title') or '').startswith('$want'), (url(1), seg(1).get('title'))")"
      ;;
    esac
    check "$page: sig is still running" "$(answer "$(kill -0 "$sig_pid" 2>/dev/null; echo $?)" "pid $sig_pid")"
    key -M ctrl q -m ctrl
    wait_sig
    check "$page: sig quits cleanly afterwards" "$(answer $? "exit status")"
  done
  ;;
servo)
  step "two tabs: a local page, and a WebGL page in the background"
  start_sig "$base/input.html" "$base/animated.html"
  check "both pages commit in Servo" "$(sess 30 "url(1).startswith('$base/input.html#') and url(2)=='$base/animated.html', [url(i) for i in (1, 2)]")"
  check "two Servo views, the first shown" "$(dg 10 "len(views)==2 and all(v['engine']=='servo' for v in views) and shown and shown['tab']==1, [(v['tab'], v['engine'], v['shown']) for v in views]")"
  shot 01-input-page 1
  check "Servo renders on the GPU, not a software fallback" \
    "$(answer "$(grep -q 'renderer engine=servo mode=hardware gl=' "$out/sig.log"; echo $?)" "$(grep -o 'renderer engine=servo.*' "$out/sig.log")")"
  check "only the first tab reports a navigation time" \
    "$(answer "$([[ $(grep -c ' first-frame engine=servo' "$out/sig.log") == 1 ]]; echo $?)" "$(grep -o 'first-frame .*' "$out/sig.log" | tr '\n' ';')")"
  step "idle, with the WebGL page animating in a background tab it never showed in"
  point 1200 790
  sleep 1.5
  read -r frames paints wakeups <<< "$(counted 3)"
  check "a page animating in a background tab leaves sig asleep" "$(answer "$([[ $wakeups -le 1 && $frames == 0 && $paints == 0 ]]; echo $?)" \
    "$wakeups wakeups (the report's own included), $frames page frames, $paints chrome paints in 3 s")"

  step "alt-2: the WebGL page animates with no chrome repaint"
  key -M alt 2 -m alt
  check "alt-2 shows the second tab" "$(shows_tab 2 servo)"
  sleep 1
  read -r frames paints _ <<< "$(counted 2)"
  check "the WebGL page animates at the compositor's pace" "$(answer "$([[ $frames -ge 60 ]]; echo $?)" "$frames page frames in 2 s")"
  check "page animation repaints no chrome" "$(answer "$([[ $paints == 0 ]]; echo $?)" "$paints chrome paints in 2 s")"
  # Opened hidden before the window had its size, the page must still be laid out at the page
  # area's: its background (#f4f6fb) reaches the right and bottom of the page area.
  corner=$(colour 02-webgl 1250 760)
  check "the page opened in the background fills the page area" "$(answer "$([[ $corner == '244 246 251' ]]; echo $?)" "pixel at window (1250, 760): $corner")"
  key -M alt 1 -m alt
  check "alt-1 shows the first tab" "$(shows_tab 1 servo)"
  step "idle on the static page, the WebGL page hidden again"
  point 1200 790
  sleep 1.5
  read -r frames paints wakeups <<< "$(counted 3)"
  check "a static page leaves sig asleep" "$(answer "$([[ $wakeups -le 1 && $frames == 0 && $paints == 0 ]]; echo $?)" \
    "$wakeups wakeups (the report's own included), $frames page frames, $paints chrome paints in 3 s")"

  step "ctrl-t, https://example.com/, Enter"
  key -M ctrl t -m ctrl
  check "ctrl-t opens a third tab" "$(dg 5 "len(tabs)==3 and d['active_tab']==3, (len(tabs), d['active_tab'])")"
  key https://example.com/
  key -k Return
  check "a web page typed into the new tab opens in Servo" "$(sess 20 "url(3)=='https://example.com/', url(3)")"
  check "the new tab shows its Servo view" "$(shows_tab 3 servo)"
  shot 03-example-com 2
  step "ctrl-t, second.html, Enter; then ctrl-w"
  key -M ctrl t -m ctrl
  key "$base/second.html"
  key -k Return
  check "a fourth tab opens second.html" "$(sess 15 "url(4)=='$base/second.html', url(4)")"
  check "the fourth tab shows its Servo view" "$(shows_tab 4 servo)"
  shot 04-new-tab
  key -M ctrl w -m ctrl
  check "ctrl-w closes it and its view" "$(dg 5 "len(tabs)==3 and len(views)==3 and d['active_tab']==3, (len(tabs), len(views), d['active_tab'])")"
  check "and the session forgets it" "$(sess 5 "len(s['tabs'])==3, [url(i) for i in range(1, len(s['tabs']) + 1)]")"

  step "the tab strip: a click on the second tab, ctrl-tab to the third, alt-1 to the first"
  click 330 20
  check "a click shows the second tab" "$(shows_tab 2 servo)"
  key -M ctrl -k Tab -m ctrl
  check "ctrl-tab shows the third tab" "$(shows_tab 3 servo)"
  key -M alt 1 -m alt
  check "alt-1 shows the first tab" "$(shows_tab 1 servo)"

  step "text and the clipboard in the first tab's field"
  key -M alt 1 -m alt
  click 100 $((chrome_h + 100))
  check "a click at page (100, 100) reaches the page there" "$(sess 8 "'mousedown 100,100' in url(1), url(1).split('#')[1]")"
  click 100 $((chrome_h + 215))
  key 'åäö' -k dead_diaeresis -k a
  check "åäö and a dead key typed into a field" "$(sess 8 "url(1).endswith('#field åäöä'), url(1).split('#')[1]")"
  rm -f "$out/copied.txt"
  key -M ctrl a -m ctrl
  key -M ctrl c -m ctrl
  sleep 0.5
  wl-paste -n > "$out/copied.txt" 2>&1
  check "ctrl-c in the page puts its selection on the Wayland clipboard" \
    "$(answer "$([[ $(cat "$out/copied.txt") == åäöä ]]; echo $?)" "wl-paste: $(cat "$out/copied.txt")")"
  wl-copy -n -o 'xyz'
  sleep 0.3
  click 300 $((chrome_h + 215))
  key -k End
  key -M ctrl v -m ctrl
  check "ctrl-v pastes the Wayland clipboard into the page" "$(sess 8 "url(1).endswith('#field åäöäxyz'), url(1).split('#')[1]")"
  shot 05-typed-and-pasted

  step "a wheel notch over the page"
  point 640 500
  sleep 0.2
  wlrctl pointer scroll 15 0
  check "a wheel notch reaches the page" "$(sess 8 "url(1).endswith('#scrolled'), url(1).split('#')[1]")"

  for s in 1.25 1.5 2 1; do
    step "scale $s"
    scale "$s"
    sleep 1.5
    check "at scale $s the page has the page area's size at that ratio" \
      "$(sess 8 "url(1).split('#')[1].startswith('resize dpr $s '), url(1).split('#')[1]")"
    check "at scale $s the view's buffer is its size times the scale" \
      "$(dg 5 "shown['scale']==round($s*120) and shown['buffer_width']==round(shown['width']*$s) and shown['buffer_height']==round(shown['height']*$s), (shown['width'], shown['height'], shown['buffer_width'], shown['buffer_height'], shown['scale'])")"
    click 100 $((chrome_h + 100))
    check "at scale $s a click at page (100, 100) reaches the page there" "$(sess 8 "url(1).endswith('#mousedown 100,100'), url(1).split('#')[1]")"
    shot "06-scale-$s" 0.3
  done

  step "history: history.html (adds #one and #two itself), then second.html; back, back, forward, forward"
  open "$base/history.html"
  check "the page's own entries: a fragment and pushState" \
    "$(sess 10 "entries(1)[1:]==['$base/history.html', '$base/history.html#one', '$base/history.html#two'] and url(1)=='$base/history.html#two', entries(1)[1:]")"
  open "$base/second.html"
  check "a cross-document navigation adds an entry" "$(sess 10 "url(1)=='$base/second.html' and len(entries(1))==5, (len(entries(1)), url(1))")"
  key -M alt -k Left -m alt
  check "back returns to history.html#two" "$(sess 8 "url(1)=='$base/history.html#two' and seg(1)['current']==3, (seg(1)['current'], url(1))")"
  key -M alt -k Left -m alt
  check "back again stays in the document: #one" "$(sess 8 "url(1)=='$base/history.html#one' and seg(1)['current']==2, (seg(1)['current'], url(1))")"
  key -M alt -k Right -m alt
  check "forward: #two" "$(sess 8 "url(1)=='$base/history.html#two' and seg(1)['current']==3, (seg(1)['current'], url(1))")"
  key -M alt -k Right -m alt
  check "forward: second.html" "$(sess 8 "url(1)=='$base/second.html' and seg(1)['current']==4, (seg(1)['current'], url(1))")"
  check "it all stays one Servo segment of five entries" "$(sess 3 "segs(1)==[('servo', 5, 4)], segs(1)")"
  check "and the tab can go back, not forward" "$(dg 3 "tabs[0]['can_go_back'] and not tabs[0]['can_go_forward'], tabs[0]")"

  step "reload"
  open "$base/count.html"
  check "count.html loads once" "$(sess 10 "url(1)=='$base/count.html', url(1)")"
  key -k F5
  sleep 2
  check "F5 loads it again" "$(answer "$([[ $(served /count.html) == 2 ]]; echo $?)" "$(served /count.html) requests")"
  check "a reload adds no entry" "$(sess 5 "url(1)=='$base/count.html' and len(entries(1))==6, (len(entries(1)), url(1))")"

  step "stop: a document whose image never comes"
  open "$base/loading.html"
  check "loading.html commits and keeps loading" "$(sess 10 "url(1)=='$base/loading.html', url(1)")"
  sleep 2
  check "the tab is still loading 2 s later" "$(dg 2 "tabs[0]['loading'], tabs[0]")"
  shot 07-loading
  key -k F7
  check "F7 stops the document's loading" "$(dg 3 "not tabs[0]['loading'], tabs[0]")"
  step "stop: a navigation still waiting for its response (Servo 0.5 can't cancel it, decision 57)"
  open "$base/slow.html?s=3"
  sleep 1
  key -k F7
  sleep 4
  info "a stopped navigation still waiting for its response: $(python3 "$probe" session "$session" "True, url(1)")"

  step "keys.html: page.send-key end and home (alt-j, alt-k), then a wheel notch at scroll-speed 1 and 3"
  open "$base/keys.html"
  check "keys.html commits" "$(sess 10 "url(1).startswith('$base/keys.html#'), url(1)")"
  # The page's address says "#<key>/<code> <scrollY>".
  key -M alt j -m alt
  check "page.send-key end reaches Servo as End, with its code" \
    "$(sess 8 "url(1).split('#')[1].startswith('End/End '), url(1).split('#')[1]")"
  info "after End the page is at: $(python3 "$probe" session "$session" "True, url(1).split('#')[1]")"
  key -M alt k -m alt
  check "page.send-key home reaches Servo as Home" \
    "$(sess 8 "url(1).split('#')[1].startswith('Home/Home '), url(1).split('#')[1]")"
  scrolled() { python3 "$probe" session "$session" "True, int(url(1).split(' ')[-1])" | cut -d' ' -f2; }
  point 640 500
  sleep 0.5
  top=$(scrolled)
  wlrctl pointer scroll 15 0
  sleep 1.5
  one=$(( $(scrolled) - top ))
  key -M alt k -m alt
  sleep 1
  # The base configuration already has an [input] table (keymap = "bindings"); a second one
  # would make the file invalid, so the setting goes into it.
  sed -i 's/^\[input\]$/[input]\nscroll-speed = 3/' "$out/config/sighurt/config.toml"
  sleep 0.5
  top=$(scrolled)
  wlrctl pointer scroll 15 0
  sleep 1.5
  three=$(( $(scrolled) - top ))
  check "scroll-speed 3, loaded live, scrolls a notch three times as far" \
    "$(answer "$([[ $one -gt 0 ]] && python3 -c "import sys; sys.exit(abs($three - 3 * $one) > 0.1 * 3 * $one + 2)"; echo $?)" "a notch scrolled $one px at 1, $three px at 3")"

  step "ctrl-q"
  key -M ctrl q -m ctrl
  wait_sig; code=$?
  check "ctrl-q exits cleanly" "$(answer "$code" "exit code $code")"
  check "Servo shut down itself: no forced exit" \
    "$(answer "$(! grep -q 'could not shut down' "$out/sig.log"; echo $?)" "no 'could not shut down' in sig.log")"
  check "zero page readbacks, GL reads audited" \
    "$(python3 -c "import json; d=json.load(open('$out/diag.json')); c=d['counters']; s=[e for e in d['engines'] if e['name']=='servo'][0]; ok=c['page_readbacks']==0 and c['readback_bytes']==0 and s['readbacks']==0 and s['gl_reads']==0; print(0 if ok else 1, 'page_readbacks', c['page_readbacks'], 'readback_bytes', c['readback_bytes'], 'servo read_to_image+GL', s['readbacks'], 'GL reads', s['gl_reads'], 'of', c['page_frames_presented'], 'frames')")"
  frames=$(grep -c 'sig-diag .* frame engine=servo' "$out/sig.log")
  clean=$(grep -c 'sig-diag .* frame engine=servo .*readback_bytes=0 ' "$out/sig.log")
  check "every Servo frame line says readback_bytes=0" "$(answer "$([[ $frames -gt 0 && $frames == "$clean" ]]; echo $?)" "$clean of $frames")"
  check "Servo wrote its profile at shutdown" "$(answer "$([[ -d $out/data/sighurt/servo ]] && ls "$out/data/sighurt/servo" | grep -qv '^lock$'; echo $?)" "$(ls "$out/data/sighurt/servo" 2>&1 | tr '\n' ' ')")"
  check "the session holds the three tabs and their titles" \
    "$(python3 "$probe" session "$session" "len(s['tabs'])==3 and seg(3).get('title')=='Example Domain', [(url(i), seg(i).get('title')) for i in (1, 2, 3)]")"
  ;;
wasm)
  g=$out/guests
  step "gradient-demo alone: a static guest leaves sig asleep"
  start_sig "$g/gradient-demo.wasm"
  check "gradient-demo loads in the Wasm engine" "$(sess 30 "seg(1)['engine']=='wasm' and url(1)=='file://$g/gradient-demo.wasm', (seg(1)['engine'], url(1))")"
  check "the Wasm engine paints on the CPU" \
    "$(answer "$(grep -q 'renderer engine=wasm mode=cpu$' "$out/sig.log"; echo $?)" "$(grep -o 'renderer engine=wasm.*' "$out/sig.log")")"
  point 1200 790
  sleep 1.5
  read -r frames paints wakeups <<< "$(counted 3)"
  check "a static guest leaves sig asleep" "$(answer "$([[ $wakeups -le 1 && $frames == 0 && $paints == 0 ]]; echo $?)" \
    "$wakeups wakeups (the report's own included), $frames page frames, $paints chrome paints in 3 s")"
  step "the other four example guests, each typed into a new tab"
  for name in hello-sighurt raf-demo timer-demo events-demo; do
    key -M ctrl t -m ctrl
    key "file://$g/$name.wasm"
    key -k Return
  done
  names="['gradient-demo', 'hello-sighurt', 'raf-demo', 'timer-demo', 'events-demo']"
  check "the five guests load in the Wasm engine" "$(sess 30 "len(s['tabs'])==5 and all(seg(i)['engine']=='wasm' and url(i).endswith('/' + n + '.wasm') for i, n in enumerate($names, 1)), [(seg(i)['engine'], url(i).rsplit('/', 1)[-1]) for i in range(1, len(s['tabs']) + 1)]")"
  check "five Wasm views, the last shown" "$(dg 10 "len(views)==5 and all(v['engine']=='wasm' for v in views) and shown and shown['tab']==5, [(v['tab'], v['engine'], v['shown']) for v in views]")"
  for i in 1 2 3 4 5; do
    key -M alt "$i" -m alt
    check "alt-$i shows guest $i and it presents" "$(dg 5 "shown is not None and shown['tab']==$i and shown['engine']=='wasm' and shown['submissions']>0 and d['status']!='error', (d['active_tab'], shown and shown['submissions'], d['status'])")"
    shot "0$i-guest" 0.5
  done
  key -M alt 1 -m alt
  point 1200 790
  sleep 1.5
  read -r frames paints wakeups <<< "$(counted 3)"
  info "gradient-demo shown, four guests in background tabs (one step a second each, decision 23): $wakeups wakeups, $frames page frames, $paints chrome paints in 3 s"

  step "hello-sighurt: the pointer reaches it"
  key -M alt 2 -m alt
  point 400 $((chrome_h + 300))
  shot 06-hello-pointer-400-300
  step "raf-demo animates with no chrome repaint"
  key -M alt 3 -m alt
  sleep 1
  read -r frames paints _ <<< "$(counted 2)"
  check "raf-demo animates" "$(answer "$([[ $frames -ge 60 ]]; echo $?)" "$frames page frames in 2 s")"
  check "its animation repaints no chrome" "$(answer "$([[ $paints == 0 ]]; echo $?)" "$paints chrome paints in 2 s")"

  step "timer-demo: Start Blink (set_interval of 500 ms), then the stopwatch"
  key -M alt 4 -m alt
  click 80 $((chrome_h + 283))
  sleep 0.3
  seen=""
  for n in 1 2 3 4 5 6 7 8; do
    read -r r gr b <<< "$(colour "07-blink-$n" 200 $((chrome_h + 283)))"
    if [[ $r -lt 120 && $gr -gt 160 && $b -gt 160 ]]; then seen+=c; else seen+=.; fi
    sleep 0.15
  done
  check "its interval timer blinks the light" "$(answer "$([[ $seen == *c* && $seen == *.* ]]; echo $?)" "lit (c) or not (.) every ~0.25 s: $seen")"
  click 60 $((chrome_h + 368))
  sleep 2.2
  shot 08-stopwatch-about-2s 0
  click 1000 $((chrome_h + 600))

  step "events-demo: a held button is a touch at the pointer; Emit ping; a resize"
  key -M alt 5 -m alt
  point 600 $((chrome_h + 500))
  sleep 0.2
  echo press >&3
  sleep 0.4
  read -r r gr b <<< "$(colour 09-touch-600-500 600 $((chrome_h + 500)))"
  echo release >&3
  shot 09-released
  check "a held button reaches it as a touch, drawn at the pointer" \
    "$(answer "$([[ $r -gt 150 && $gr -lt 150 && $b -gt 120 ]]; echo $?)" "pixel at the pointer: $r $gr $b (pink is about 193 115 164)")"
  click 90 $((chrome_h + 325))
  shot 10-ping-count-1
  swaymsg -q output HEADLESS-1 resolution 1000x700
  layout_w=1000 layout_h=700
  shot 11-events-resized 1
  swaymsg -q output HEADLESS-1 resolution 1280x800
  layout_w=1280 layout_h=800
  sleep 1

  step "a guest looping in on_frame, then one calling the host in a loop"
  for guest in loop calls; do
    key -M ctrl t -m ctrl
    key "file://$g/$guest.wasm"
    key -k Return
    tab=$(value "len(tabs)")
    check "$guest: the guest is stopped and the tab says so" "$(dg 10 "tabs[$tab - 1]['error'] and d['status']=='error', (tabs[$tab - 1], d['status'])")"
    shot "12-$guest-stopped"
    key -M alt 1 -m alt
    check "$guest: the chrome still takes keys" "$(shows_tab 1 wasm)"
    key -M alt "$tab" -m alt
    check "$guest: and the stopped guest stays stopped" "$(dg 3 "tabs[$tab - 1]['error'] and shown and shown['tab']==$tab, tabs[$tab - 1]")"
  done

  step "invalid drawing and resource requests"
  key -M ctrl t -m ctrl
  key "file://$g/bad.wasm"
  key -k Return
  tab=$(value "len(tabs)")
  check "the guest lives through them and says so" "$(sess 20 "url($tab).endswith('/bad.wasm#alive'), url($tab).rsplit('/', 1)[-1]")"
  check "and the tab shows no error" "$(dg 3 "not tabs[$tab - 1]['error'] and shown and shown['tab']==$tab, (tabs[$tab - 1], d['status'])")"
  outside=$(colour 13-bad-requests 0 $((chrome_h + 0)))
  inside=$(python3 "$probe" pixel "$out/13-bad-requests.ppm" 400 $((chrome_h + 300)))
  check "its frame: the clear outside every clip, green fills inside" \
    "$(answer "$([[ $outside == '0 0 64' && $inside == '0 128 0' ]]; echo $?)" "page (0, 0): $outside, page (400, 300): $inside")"

  step "download.wasm saves data under an absolute path: sig saves it in the download folder"
  rm -f /tmp/sighurt-e2e-escape.txt
  key -M ctrl t -m ctrl
  key "file://$g/download.wasm"
  key -k Return
  for _ in $(seq 40); do [[ -s $out/downloads/sighurt-e2e-escape.txt ]] && break; sleep 0.25; done
  check "a guest's download lands in the download folder, never where its name points" \
    "$(answer "$([[ $(cat "$out/downloads/sighurt-e2e-escape.txt" 2>/dev/null) == hello && ! -e /tmp/sighurt-e2e-escape.txt ]]; echo $?)" \
      "in the folder: $(ls "$out/downloads" | tr '\n' ' ')/tmp/sighurt-e2e-escape.txt $([[ -e /tmp/sighurt-e2e-escape.txt ]] && echo exists || echo absent)")"

  step "typing into the address bar while guests work"
  key -M alt 1 -m alt
  read -r median max lost <<< "$(typing)"
  info "typing over static gradient-demo: median $median ms, max $max ms, $lost keys without a repaint"
  idle_median=$median
  key -M ctrl t -m ctrl
  key "file://$g/busy.wasm"
  key -k Return
  sleep 2
  busy_tab=$(value "len(tabs)")
  read -r frames _ _ <<< "$(counted 1)"
  info "busy.wasm (40 ms of work a frame) presents $frames frames a second"
  read -r median max lost <<< "$(typing)"
  check "typing over a busy guest: every key repaints the chrome, none waits long" \
    "$(answer "$([[ $lost == 0 ]] && python3 -c "import sys; sys.exit(not ($max < 250))"; echo $?)" "median $median ms, max $max ms (static guest: median $idle_median ms), $lost keys without a repaint")"
  step "raf-demo at scale 2 (painted on the owner thread)"
  key -M alt 3 -m alt
  scale 2
  sleep 1.5
  read -r median max lost <<< "$(typing)"
  check "typing over raf-demo at scale 2: every key repaints the chrome, none waits long" \
    "$(answer "$([[ $lost == 0 ]] && python3 -c "import sys; sys.exit(not ($max < 250))"; echo $?)" "median $median ms, max $max ms (static guest at scale 1: median $idle_median ms), $lost keys without a repaint")"
  scale 1
  sleep 1
  check "no engine pump held the owner for 50 ms" "$(dg 3 "p['max_pump_us'] < 50000, (p['max_pump_us'], p['max_present_us'], p['max_chrome_paint_us'])")"

  step "ctrl-q"
  key -M ctrl q -m ctrl
  wait_sig; code=$?
  check "ctrl-q exits cleanly" "$(answer "$code" "exit code $code")"
  check "the session holds every tab" "$(python3 "$probe" session "$session" "len(s['tabs'])==$busy_tab, [url(i).rsplit('/', 1)[-1] for i in range(1, len(s['tabs']) + 1)]")"
  ;;

cross)
  app=$base/guests/gradient-demo.wasm
  step "a Servo page that adds two entries itself"
  start_sig "$base/history.html"
  check "the Servo page and its own entries" "$(sess 20 "segs(1)==[('servo', 3, 2)] and url(1)=='$base/history.html#two', (segs(1), url(1))")"
  step "a Wasm app from the server, in the same tab"
  open "$app"
  check "the app opens in the Wasm engine, a segment of its own" "$(sess 15 "segs(1)==[('servo', 3, 2), ('wasm', 1, 0)] and tab(1)['current']==1, (segs(1), tab(1)['current'])")"
  check "the tab shows the Wasm view" "$(shows_tab 1 wasm)"
  shot 01-wasm-app 1
  step "back, back, forward, forward"
  key -M alt -k Left -m alt
  check "back crosses into the Servo segment at its entry" "$(sess 10 "tab(1)['current']==0 and url(1)=='$base/history.html#two', (tab(1)['current'], url(1))")"
  check "the tab shows the Servo view" "$(shows_tab 1 servo)"
  check "the Servo page was kept, not loaded again" "$(answer "$([[ $(served /history.html) == 1 ]]; echo $?)" "$(served /history.html) request(s) for history.html")"
  shot 02-back-to-servo
  key -M alt -k Left -m alt
  check "back within Servo: #one" "$(sess 10 "tab(1)['current']==0 and url(1)=='$base/history.html#one', (tab(1)['current'], url(1))")"
  key -M alt -k Right -m alt
  check "forward within Servo: #two" "$(sess 10 "tab(1)['current']==0 and url(1)=='$base/history.html#two', (tab(1)['current'], url(1))")"
  key -M alt -k Right -m alt
  check "forward crosses into the Wasm segment" "$(sess 10 "tab(1)['current']==1 and url(1)=='$app', (tab(1)['current'], url(1))")"
  check "the tab shows the Wasm view again" "$(shows_tab 1 wasm)"
  check "the app was kept, not loaded again" "$(answer "$([[ $(served /guests/gradient-demo.wasm) == 1 ]]; echo $?)" "$(served /guests/gradient-demo.wasm) request(s) for the app")"
  step "a third segment: second.html from the app"
  open "$base/second.html"
  check "a Servo page after the app is a third segment" "$(sess 15 "segs(1)==[('servo', 3, 2), ('wasm', 1, 0), ('servo', 1, 0)] and tab(1)['current']==2, (segs(1), tab(1)['current'])")"
  check "the tab shows a Servo view" "$(shows_tab 1 servo)"
  key -M alt -k Left -m alt
  check "back: the app" "$(sess 10 "tab(1)['current']==1 and url(1)=='$app', (tab(1)['current'], url(1))")"
  check "shown in its Wasm view" "$(shows_tab 1 wasm)"
  key -M alt -k Left -m alt
  check "back: the first Servo segment at #two" "$(sess 10 "tab(1)['current']==0 and url(1)=='$base/history.html#two', (tab(1)['current'], url(1))")"
  check "shown in its Servo view" "$(shows_tab 1 servo)"
  check "no segment was loaded again" "$(answer "$([[ $(served /history.html) == 1 && $(served /guests/gradient-demo.wasm) == 1 && $(served /second.html) == 1 ]]; echo $?)" \
    "requests: history.html $(served /history.html), the app $(served /guests/gradient-demo.wasm), second.html $(served /second.html)")"
  check "three live views at most: the shown one and two retained" "$(dg 3 "len(views)==3 and sorted(v['engine'] for v in views)==['servo', 'servo', 'wasm'], [(v['engine'], v['shown']) for v in views]")"
  key -M alt -k Right -m alt
  key -M alt -k Right -m alt
  check "forward twice: second.html" "$(sess 10 "tab(1)['current']==2 and url(1)=='$base/second.html', (tab(1)['current'], url(1))")"
  check "the tab can go back, not forward" "$(dg 3 "tabs[0]['can_go_back'] and not tabs[0]['can_go_forward'], tabs[0]")"

  step "restart: the segments are restored as records, which load again when shown"
  key -M ctrl q -m ctrl
  wait_sig; code=$?
  check "ctrl-q exits cleanly" "$(answer "$code" "exit code $code")"
  cp "$session" "$out/session-before-restart.toml"
  all_entries="[e for k in range(len(tab(1)['segments'])) for e in entries(1, k)]"
  saved=$(python3 "$probe" session "$session" "True, $all_entries")
  saved=${saved:2}
  # Servo 0.5's history report names an entry before a pushState after the new one; the adapter
  # keeps each entry's own address (decision 58).
  check "the session saved every entry by its own address" \
    "$(answer "$([[ $saved == "['$base/history.html', '$base/history.html#one', '$base/history.html#two', '$app', '$base/second.html']" ]]; echo $?)" "$saved")"
  start_sig
  check "the restored tab has the three segments and shows the third" \
    "$(sess 15 "segs(1)==[('servo', 3, 2), ('wasm', 1, 0), ('servo', 1, 0)] and tab(1)['current']==2 and url(1)=='$base/second.html', (segs(1), tab(1)['current'], url(1))")"
  check "it loads second.html again" "$(answer "$(for _ in $(seq 40); do [[ $(served /second.html) == 2 ]] && break; sleep 0.25; done; [[ $(served /second.html) == 2 ]]; echo $?)" "$(served /second.html) request(s)")"
  check "in a Servo view" "$(shows_tab 1 servo)"
  key -M alt -k Left -m alt
  check "back: the app, loaded again" "$(sess 10 "tab(1)['current']==1 and url(1)=='$app', (tab(1)['current'], url(1))")"
  check "in a Wasm view" "$(shows_tab 1 wasm)"
  key -M alt -k Left -m alt
  # Its entries before #two become a record of their own (decision 29): the new view can't
  # have them in its history.
  check "back: the Servo page at #two, loaded again, every saved entry still there" \
    "$(sess 15 "url(1)=='$base/history.html#two' and seg(1)['engine']=='servo' and $all_entries==$saved, (segs(1), tab(1)['current'], url(1))")"
  check "in a Servo view" "$(shows_tab 1 servo)"
  check "each segment loaded once more, its own engine's" "$(answer "$([[ $(served /history.html) == 2 && $(served /guests/gradient-demo.wasm) == 2 ]]; echo $?)" \
    "requests: history.html $(served /history.html), the app $(served /guests/gradient-demo.wasm)")"
  shot 03-restored-servo-segment
  kill -TERM "$sig_pid"
  wait_sig; code=$?
  check "SIGTERM exits cleanly" "$(answer "$code" "exit code $code")"
  ;;
settings)
  agent="SighurtTest/1.0 (engines.sh)"
  cat >> "$out/config/sighurt/config.toml" <<CONF
[keywords]
t = "$base/count.html?q={}"
[engines.servo]
user-agent = "$agent"
storage = "ephemeral"
[engines.wasm]
storage = "ephemeral"
[engines.wpe]
user-agent = "$agent"
storage = "ephemeral"
CONF
  step "user-agent and storage for Servo, WPE and Wasm; ua.html reports the header and navigator.userAgent"
  start_sig "$base/ua.html"
  check "Servo sends the configured user agent, and its pages see it" \
    "$(sess 20 "url(1).split('#', 1)[-1]=='[\"$agent\",\"$agent\"]', url(1).split('#', 1)[-1]")"
  check "and the configuration was valid: no notice" "$(dg 3 "d['status'] is None, d['status']")"

  step "a keyword: t åäö"
  open "t åäö"
  check "a keyword opens its template with the rest as the query" \
    "$(sess 15 "url(1)=='$base/count.html?q=åäö', url(1)")"

  step "page.open-in wasm: an app on localhost, an origin routing sends to Servo; then back"
  app=http://localhost:$(cat "$out/port")/guests/gradient-demo.wasm
  open ":page.open-in wasm $app"
  check "page.open-in opens it in the engine named" "$(shows_tab 1 wasm)"
  check "as a segment of its own after the Servo page" \
    "$(sess 15 "[e for e, _, _ in segs(1)]==['servo', 'wasm'] and url(1)=='$app', (segs(1), url(1))")"
  shot 01-open-in-wasm 1
  key -M alt -k Left -m alt
  check "back returns to the page in Servo" "$(shows_tab 1 servo)"

  step "a Wasm app that keeps a key, in a new tab"
  key -M ctrl t -m ctrl
  key "$base/guests/kv.wasm"
  key -k Return
  check "the app kept its key" "$(sess 20 "url(2).endswith('/kv.wasm#stored'), url(2)")"
  scratch=$(ls -d "$XDG_RUNTIME_DIR"/sighurt-wasm-* 2>/dev/null | head -1)
  check "with storage = ephemeral the store is in a directory of this run's" \
    "$(answer "$([[ -n $scratch && -n $(ls -A "$scratch/kv" 2>/dev/null) ]]; echo $?)" "${scratch:-none}: $(ls -A "$scratch/kv" 2>&1 | head -3 | tr '\n' ' ')")"
  check "only the user may read it" \
    "$(answer "$([[ $(stat -c %a "$scratch" 2>/dev/null) == 700 ]]; echo $?)" "mode $(stat -c %a "$scratch" 2>&1)")"

  step "page.open-in wpe ua.html, in a third tab"
  key -M ctrl t -m ctrl
  open ":page.open-in wpe $base/ua.html"
  check "WebKit sends the configured user agent, and its pages see it" \
    "$(sess 20 "seg(3)['engine']=='wpe' and url(3).split('#', 1)[-1]=='[\"$agent\",\"$agent\"]', (seg(3)['engine'], url(3).split('#', 1)[-1])")"

  step "user-agent changed while sig runs: it applies at the next start, and a notice says so"
  sed -i 's|^user-agent = .*|user-agent = "Other/2.0"|' "$out/config/sighurt/config.toml"
  check "a changed engine setting gets a notice" "$(dg 5 "d['status']=='notice', d['status']")"

  step "ctrl-q"
  key -M ctrl q -m ctrl
  wait_sig; code=$?
  check "ctrl-q exits cleanly" "$(answer "$code" "exit code $code")"
  check "Servo kept no profile" "$(answer "$([[ ! -e $out/data/sighurt/servo ]]; echo $?)" "$(ls -A "$out/data/sighurt" 2>&1 | tr '\n' ' ')")"
  webkit=$(find "$out/data" "$out/cache" \( -iname '*wpe*' -o -iname '*webkit*' \) 2>/dev/null | tr '\n' ' ')
  check "WebKit kept nothing: no profile, no data or cache of its own" "$(answer "$([[ -z $webkit ]]; echo $?)" "${webkit:-none}")"
  check "the Wasm engine kept no store and no compiled modules" \
    "$(answer "$([[ ! -e $out/data/sighurt/wasm && ! -e $out/cache/sighurt/wasm-aot ]]; echo $?)" "$(ls -A "$out/data/sighurt" "$out/cache/sighurt" 2>&1 | tr '\n' ' ')")"
  check "and its directory for this run is gone" \
    "$(answer "$([[ -n $scratch && ! -e $scratch ]] && ! ls -d "$XDG_RUNTIME_DIR"/sighurt-wasm-* >/dev/null 2>&1; echo $?)" "${scratch:-none}")"
  ;;
links)
  # Besides the origin every scenario's [routing.wasm] has, the host localhost, which links.html
  # (on 127.0.0.1) links to. Its links are bands 150 page pixels tall.
  sed -i 's|^origins = .*|&\nhosts = ["localhost"]|' "$out/config/sighurt/config.toml"
  wasm_host=http://localhost:$(cat "$out/port")
  band() { echo $((chrome_h + 150 * $1 - 75)); }
  step "links.html in Servo, then a click on its link to an app on the Wasm origin"
  RUST_LOG=warn,sighurt_engine_servo::timing=debug start_sig "$base/links.html"
  check "links.html opens in Servo" "$(sess 20 "url(1)=='$base/links.html' and seg(1)['engine']=='servo', (segs(1), url(1))")"
  shot 01-links 1
  click 200 "$(band 1)"
  check "a click on a link to an app on the Wasm origin opens it in the Wasm engine" "$(shows_tab 1 wasm)"
  check "as a segment after the Servo page" \
    "$(sess 15 "segs(1)==[('servo', 1, 0), ('wasm', 1, 0)] and url(1)=='$base/guests/gradient-demo.wasm', (segs(1), url(1))")"
  shot 02-app-from-a-link 1
  key -M alt -k Left -m alt
  check "back returns to the Servo page" "$(shows_tab 1 servo)"
  check "which was kept, not loaded again" "$(answer "$([[ $(served /links.html) == 1 ]]; echo $?)" "$(served /links.html) request(s)")"

  step "a click on its link to an app on the host [routing.wasm] hosts claims"
  click 200 "$(band 2)"
  check "a click on a link to a host the routing gives Wasm opens it there" "$(shows_tab 1 wasm)"
  check "the app on that host" "$(sess 15 "url(1)=='$wasm_host/guests/hello-sighurt.wasm' and seg(1)['engine']=='wasm', (segs(1), url(1))")"
  key -M alt -k Left -m alt
  check "back returns to the Servo page" "$(shows_tab 1 servo)"

  step "a click on its link to itself, which then sends itself to that host without a click"
  click 200 "$(band 3)"
  check "what a page does without a click stays in Servo" \
    "$(sess 15 "url(1)=='$wasm_host/second.html?redirected' and seg(1)['engine']=='servo', (segs(1), url(1))")"
  check "the tab shows its Servo view" "$(shows_tab 1 servo)"

  step "page.open-in servo links.html, then a click on its link to a page on that host"
  open ":page.open-in servo $base/links.html"
  check "page.open-in servo opens links.html" "$(sess 15 "url(1)=='$base/links.html', url(1)")"
  sleep 0.5
  click 200 "$(band 4)"
  check "the links of a view page.open-in chose stay in its engine" \
    "$(sess 15 "url(1)=='$wasm_host/second.html?chosen' and seg(1)['engine']=='servo', (segs(1), url(1))")"
  check "the tab shows its Servo view" "$(shows_tab 1 servo)"
  shot 03-chosen-stays

  held=$(grep -o 'navigation-answered view=[0-9]* held_ms=[0-9.]*' "$out/sig.log" | grep -o '[0-9.]*$' | tr '\n' ' ')
  info "how long Servo held each navigation for the core's answer, in ms: $held"
  check "Servo asked about each of the five navigations" "$(answer "$([[ $(wc -w <<< "$held") == 5 ]]; echo $?)" "$(wc -w <<< "$held") answered")"
  step "ctrl-q"
  key -M ctrl q -m ctrl
  wait_sig; code=$?
  check "ctrl-q exits cleanly" "$(answer "$code" "exit code $code")"
  ;;
wpe)
  lh=http://localhost:$(cat "$out/port")
  cat >> "$out/config/sighurt/config.toml" <<CONF
[routing.wpe]
hosts = ["localhost"]
CONF
  step "what sig exports, and which of its symbols the shared libraries bind to (decision 65)"
  exports=$(readelf --dyn-syms -W "$sig" | awk '$7 != "UND" && NR > 3 && $8 != "" {print $8}' | sort -u | tr '\n' ' ')
  check "sig exports none of the C libraries linked into it" \
    "$(answer "$([[ $(wc -w <<< "$exports") -le 1 ]]; echo $?)" "$(wc -w <<< "$exports") exported: $exports")"
  LD_DEBUG=bindings LD_BIND_NOW=1 LD_DEBUG_OUTPUT="$out/bindings" "$sig" --version > /dev/null 2>&1
  exe=$(basename "$sig")
  into=$(grep -h "binding file [^ ]* \[0\] to [^ ]*/$exe \[0\]" "$out"/bindings.* | grep -v "binding file [^ ]*/$exe \[0\]")
  rm -f "$out"/bindings.*
  webkit=$(grep -c libWPEWebKit <<< "$into")
  others=$(grep -v "symbol \`main'" <<< "$into" | grep -c .)
  check "no shared library, WebKit's included, binds to sig's copies of its libraries" \
    "$(answer "$([[ $webkit == 0 && $others == 0 ]]; echo $?)" "from WebKit's library $webkit, in all $others besides libpulse's look-up of main")"

  step "input.html on localhost, a host [routing.wpe] hosts claims"
  RUST_LOG=warn,sighurt_engine_wpe::timing=debug start_sig "$lh/input.html"
  check "a page on a host the routing gives WPE opens in WebKit" \
    "$(sess 30 "url(1).startswith('$lh/input.html#') and seg(1)['engine']=='wpe', (seg(1)['engine'], url(1))")"
  check "its WPE view is shown" "$(shows_tab 1 wpe)"
  shot 01-input 1
  check "WebKit's JavaScriptCore left sig's SIGUSR1 (diagnostics) alone" \
    "$(answer "$(! grep -q 'Overriding existing handler for signal' "$out/sig.log"; echo $?)" "$(grep -o 'Overriding existing handler for signal [0-9]*' "$out/sig.log" || echo 'no handler replaced')")"
  check "WebKit renders on the GPU and its frames come as DMA-BUFs" \
    "$(answer "$(grep -q 'renderer engine=wpe mode=hardware gl="WebKit, DMA-BUF on ' "$out/sig.log"; echo $?)" "$(grep -o 'renderer engine=wpe.*' "$out/sig.log")")"
  step "idle on the static page, once WebKit's overlay scrollbar (the page is 3000 px tall) has faded"
  point 1200 790
  for waited in $(seq 10); do read -r frames _ _ <<< "$(counted 1)"; [[ $frames == 0 ]] && break; done
  info "WebKit's scrollbar animated until about $waited s after the pointer left the page"
  read -r frames paints wakeups <<< "$(counted 3)"
  check "a static WPE page leaves sig's owner loop asleep" "$(answer "$([[ $wakeups -le 1 && $frames == 0 && $paints == 0 ]]; echo $?)" \
    "$wakeups wakeups (the report's own included), $frames page frames, $paints chrome paints in 3 s")"
  # The owner's counter misses WebKit's threads and processes: count every thread of the tree.
  tree=$(python3 "$probe" switches "$sig_pid" 3)
  check "and the whole process tree, WebKit's processes included, nearly so" \
    "$(answer "$(python3 -c "print(0 if ${tree%% *} <= 10 else 1)")" "${tree%% *} context switches a second; busiest: ${tree#* }")"

  step "text and the clipboard in the page's field"
  click 100 $((chrome_h + 100))
  check "a click at page (100, 100) reaches the page there" "$(sess 8 "'mousedown 100,100' in url(1), url(1).split('#')[1]")"
  click 100 $((chrome_h + 215))
  key 'åäö' -k dead_diaeresis -k a
  check "åäö and a dead key typed into a field" "$(sess 8 "url(1).endswith('#field åäöä'), url(1).split('#')[1]")"
  rm -f "$out/copied.txt"
  key -M ctrl a -m ctrl
  key -M ctrl c -m ctrl
  sleep 0.5
  wl-paste -n > "$out/copied.txt" 2>&1
  check "ctrl-c in the page puts its selection on the Wayland clipboard" \
    "$(answer "$([[ $(cat "$out/copied.txt") == åäöä ]]; echo $?)" "wl-paste: $(cat "$out/copied.txt")")"
  wl-copy -n -o 'xyz'
  sleep 0.3
  click 300 $((chrome_h + 215))
  key -k End
  key -M ctrl v -m ctrl
  check "ctrl-v pastes the Wayland clipboard into the page" "$(sess 8 "url(1).endswith('#field åäöäxyz'), url(1).split('#')[1]")"
  shot 02-typed-and-pasted

  step "ctrl-t, animated.html on localhost: a WebGL page"
  key -M ctrl t -m ctrl
  key "$lh/animated.html"
  key -k Return
  check "the WebGL page opens in WPE and has a WebGL context" \
    "$(sess 20 "url(2)=='$lh/animated.html' and seg(2)['engine']=='wpe' and seg(2).get('title')=='webgl', (seg(2)['engine'], url(2), seg(2).get('title'))")"
  check "the second tab shows its WPE view" "$(shows_tab 2 wpe)"
  sleep 1
  read -r frames paints _ <<< "$(counted 2)"
  check "the WebGL page animates at the compositor's pace" "$(answer "$([[ $frames -ge 60 ]]; echo $?)" "$frames page frames in 2 s")"
  check "page animation repaints no chrome" "$(answer "$([[ $paints == 0 ]]; echo $?)" "$paints chrome paints in 2 s")"
  shot 03-webgl 0
  check "no CPU copy of a WPE frame so far" \
    "$(dg 3 "engines['wpe']['readbacks']==0 and c['page_readbacks']==0, ('wpe copies', engines['wpe']['readbacks'], 'page readbacks', c['page_readbacks'], 'of', c['page_frames_presented'], 'frames')")"

  step "ctrl-t, page.open-in wpe https://example.com/"
  key -M ctrl t -m ctrl
  open ":page.open-in wpe https://example.com/"
  check "page.open-in wpe opens example.com in WebKit" \
    "$(sess 25 "url(3)=='https://example.com/' and seg(3)['engine']=='wpe' and seg(3).get('title')=='Example Domain', (seg(3)['engine'], url(3), seg(3).get('title'))")"
  check "the third tab shows its WPE view" "$(shows_tab 3 wpe)"
  shot 04-example-com 1
  step "an app on localhost typed into that tab: content WebKit can't show, so sig downloads it"
  open "$lh/guests/hello-sighurt.wasm"
  check "it lands in the download folder, whole" \
    "$(answer "$(for _ in $(seq 40); do cmp -s "$out/downloads/hello-sighurt.wasm" "$out/guests/hello-sighurt.wasm" && break; sleep 0.25; done; cmp -s "$out/downloads/hello-sighurt.wasm" "$out/guests/hello-sighurt.wasm"; echo $?)" "$(ls "$out/downloads" | tr '\n' ' ')")"
  check "and the tab keeps its page" "$(sess 5 "url(3)=='https://example.com/' and seg(3)['engine']=='wpe', (seg(3)['engine'], url(3))")"
  step "idle, with the WebGL page that animated hidden in the second tab"
  sleep 2
  tree=$(python3 "$probe" switches "$sig_pid" 5)
  info "a hidden WPE tab that animated: one thread of its web process wakes about 120 times a second (WebKit's own, almost no CPU)"
  check "a hidden WPE tab that animated renders nothing: the tree stays under 300 context switches a second" \
    "$(answer "$(python3 -c "print(0 if ${tree%% *} <= 300 else 1)")" "${tree%% *} a second; busiest: ${tree#* }")"

  step "one tab across the engines: history.html in Servo, an app in Wasm, wpe.html in WPE"
  # The new tab's first segment is its home page, sig://home: (None, 1, 0).
  key -M ctrl t -m ctrl
  key "$base/history.html"
  key -k Return
  check "a page on 127.0.0.1 opens in Servo, the default engine" "$(sess 20 "segs(4)[1:]==[('servo', 3, 2)], segs(4)")"
  open "$base/guests/gradient-demo.wasm"
  check "an app opens in the Wasm engine, a segment of its own" \
    "$(sess 15 "segs(4)[1:]==[('servo', 3, 2), ('wasm', 1, 0)], segs(4)")"
  check "the tab shows the Wasm view" "$(shows_tab 4 wasm)"
  open "$lh/wpe.html"
  check "a page on localhost opens in WPE, a third segment" \
    "$(sess 15 "segs(4)[1:]==[('servo', 3, 2), ('wasm', 1, 0), ('wpe', 1, 0)] and url(4)=='$lh/wpe.html', (segs(4), url(4))")"
  check "the tab shows the WPE view" "$(shows_tab 4 wpe)"
  shot 05-three-engines 1
  step "back three times, forward three times"
  key -M alt -k Left -m alt
  check "back: the app" "$(sess 10 "tab(4)['current']==2 and url(4)=='$base/guests/gradient-demo.wasm', (tab(4)['current'], url(4))")"
  check "shown in its Wasm view" "$(shows_tab 4 wasm)"
  key -M alt -k Left -m alt
  check "back: the Servo page at #two" "$(sess 10 "tab(4)['current']==1 and url(4)=='$base/history.html#two', (tab(4)['current'], url(4))")"
  check "shown in its Servo view" "$(shows_tab 4 servo)"
  key -M alt -k Left -m alt
  check "back within Servo: #one" "$(sess 10 "tab(4)['current']==1 and url(4)=='$base/history.html#one', (tab(4)['current'], url(4))")"
  key -M alt -k Right -m alt
  check "forward within Servo: #two" "$(sess 10 "tab(4)['current']==1 and url(4)=='$base/history.html#two', (tab(4)['current'], url(4))")"
  key -M alt -k Right -m alt
  check "forward: the app" "$(sess 10 "tab(4)['current']==2 and url(4)=='$base/guests/gradient-demo.wasm', (tab(4)['current'], url(4))")"
  check "shown in its Wasm view" "$(shows_tab 4 wasm)"
  key -M alt -k Right -m alt
  check "forward: the WPE page" "$(sess 10 "tab(4)['current']==3 and url(4)=='$lh/wpe.html', (tab(4)['current'], url(4))")"
  check "shown in its WPE view" "$(shows_tab 4 wpe)"
  check "no segment was loaded again" "$(answer "$([[ $(served /history.html) == 1 && $(served /wpe.html) == 1 && $(served /guests/gradient-demo.wasm) == 1 ]]; echo $?)" \
    "requests: history.html $(served /history.html), wpe.html $(served /wpe.html), the app $(served /guests/gradient-demo.wasm)")"

  step "the WPE page's links: to a page the routing gives Servo, to one on its own host, and a script's"
  sleep 0.5
  click 300 $((chrome_h + 75))
  check "a click on a link to a page the routing gives Servo opens it in Servo" "$(shows_tab 4 servo)"
  check "as a segment after the WPE page" \
    "$(sess 15 "segs(4)[1:]==[('servo', 3, 2), ('wasm', 1, 0), ('wpe', 1, 0), ('servo', 1, 0)] and url(4)=='$base/second.html?from-wpe', (segs(4), url(4))")"
  check "a hidden WPE view is kept alone: the Servo page and the app before it became records" \
    "$(dg 5 "sorted(v['engine'] for v in views if v['tab']==4)==['servo', 'wpe'], [(v['engine'], v['shown']) for v in views if v['tab']==4]")"
  key -M alt -k Left -m alt
  check "back returns to the WPE page" "$(shows_tab 4 wpe)"
  check "which was kept, not loaded again" "$(answer "$([[ $(served /wpe.html) == 1 ]]; echo $?)" "$(served /wpe.html) request(s)")"
  sleep 0.5
  click 300 $((chrome_h + 225))
  check "a link to a page on its own host stays in WPE" \
    "$(sess 15 "url(4)=='$lh/second.html?in-wpe' and seg(4)['engine']=='wpe' and len(entries(4))==2, (segs(4), url(4))")"
  key -M alt -k Left -m alt
  check "back within WPE: the WPE page" "$(sess 10 "url(4)=='$lh/wpe.html', url(4)")"
  sleep 0.5
  click 300 $((chrome_h + 375))
  check "a script's navigation stays in WPE, even after a click" \
    "$(sess 15 "url(4)=='$base/second.html?from-wpe-script' and seg(4)['engine']=='wpe', (segs(4), url(4))")"
  step "links.html in Servo: a click on its link to a page on localhost"
  open "$base/links.html"
  check "links.html opens in Servo" "$(sess 15 "url(4)=='$base/links.html' and seg(4)['engine']=='servo', (segs(4), url(4))")"
  sleep 0.5
  click 200 $((chrome_h + 525))
  check "a click in Servo on a link to a host the routing gives WPE opens it in WebKit" \
    "$(sess 15 "url(4)=='$lh/second.html?chosen' and seg(4)['engine']=='wpe', (segs(4), url(4))")"
  check "the tab shows its WPE view" "$(shows_tab 4 wpe)"
  shot 06-from-servo-to-wpe 0.5
  held=$(grep -o 'wpe-timing navigation-answered view=[0-9]* held_ms=[0-9.]*' "$out/sig.log" | grep -o '[0-9.]*$' | tr '\n' ' ')
  info "how long WebKit held each navigation for the core's answer, in ms: $held"
  check "WebKit asked about the two links clicked in it, not the script's navigation" \
    "$(answer "$([[ $(wc -w <<< "$held") == 2 ]]; echo $?)" "$(wc -w <<< "$held") answered")"

  step "WebKit's web processes killed, then F5 in the first tab"
  key -M alt 1 -m alt
  check "alt-1 shows the first tab" "$(shows_tab 1 wpe)"
  descendants() { local child; for child in $(pgrep -P "$1"); do echo "$child"; descendants "$child"; done; }
  web=$(for p in $(descendants "$sig_pid"); do [[ $(cat "/proc/$p/comm" 2>/dev/null) == WPEWebProcess ]] && echo "$p"; done)
  info "WebKit's web processes: $(wc -w <<< "$web")"
  # SIGKILL: JavaScriptCore's handler in the web process returns from a SIGSEGV sent by kill(2).
  kill -KILL $web
  check "the tab says its page failed" "$(dg 5 "tabs[0]['error'] and d['status']=='error', (tabs[0], d['status'])")"
  check "sig lives on" "$(answer "$(kill -0 "$sig_pid"; echo $?)" "pid $sig_pid")"
  shot 07-crashed 0.3
  before=$(value "shown['submissions']")
  key -k F5
  check "F5 starts a new web process and loads the page again" \
    "$(dg 15 "not tabs[0]['error'] and shown and shown['tab']==1 and shown['engine']=='wpe' and shown['submissions'] > $before, (tabs[0], shown and shown['submissions'], $before)")"
  again=$(for p in $(descendants "$sig_pid"); do [[ $(cat "/proc/$p/comm" 2>/dev/null) == WPEWebProcess ]] && echo "$p"; done)
  check "in a web process of its own" "$(answer "$([[ -n $again ]] && ! grep -qxF -f <(tr ' ' '\n' <<< "$web") <<< "$again"; echo $?)" "killed: $(echo $web), now: $(echo $again)")"
  shot 08-reloaded 0.5
  key -M ctrl t -m ctrl
  key "$base/second.html"
  key -k Return
  check "Servo goes on: a new tab opens a page in it" "$(shows_tab 5 servo)"

  step "every tab with a WPE page closed: WebKit's web processes end with them"
  for _ in 1 2 3 4; do key -M alt 1 -m alt; key -M ctrl w -m ctrl; done
  check "only the Servo tab is left" "$(dg 5 "len(tabs)==1 and shown and shown['engine']=='servo', (len(tabs), shown and shown['engine'])")"
  web_left() { for p in $(descendants "$sig_pid"); do [[ $(cat "/proc/$p/comm" 2>/dev/null) == WPEWebProcess ]] && echo "$p"; done; }
  for waited in $(seq 0 10); do [[ -z $(web_left) ]] && break; sleep 0.5; done
  check "no WebKit web process outlives the last WPE tab by more than 5 s" \
    "$(answer "$([[ -z $(web_left) ]]; echo $?)" "$(wc -w <<< "$(web_left)") left after $((waited / 2)).$((waited % 2 * 5)) s")"
  info "WebKit's network process stays while the runtime does: $(for p in $(descendants "$sig_pid"); do cat "/proc/$p/comm" 2>/dev/null; done | grep -c WPENetwork)"

  step "ctrl-q"
  key -M ctrl q -m ctrl
  wait_sig; code=$?
  check "ctrl-q exits cleanly" "$(answer "$code" "exit code $code")"
  check "zero CPU copies of WPE frames, all DMA-BUF" \
    "$(python3 -c "import json; d=json.load(open('$out/diag.json')); w=[e for e in d['engines'] if e['name']=='wpe'][0]; print(0 if w['readbacks']==0 else 1, 'wpe copies', w['readbacks'], 'gl', w['gl'])")"
  frames=$(grep -c 'sig-diag .* frame engine=wpe' "$out/sig.log")
  clean=$(grep -c 'sig-diag .* frame engine=wpe .*readback_bytes=0 ' "$out/sig.log")
  check "every WPE frame line says readback_bytes=0" "$(answer "$([[ $frames -gt 0 && $frames == "$clean" ]]; echo $?)" "$clean of $frames")"
  kept=$(find "$out/data/sighurt/wpe" -type f ! -name lock 2>/dev/null | sed "s|$out/data/sighurt/wpe/||" | tr '\n' ' ')
  check "WebKit kept its profile in the data directory" "$(answer "$([[ -n $kept ]]; echo $?)" "${kept:-nothing}")"
  ;;
showcase)
  lh=http://localhost:$(cat "$out/port")
  config=$out/config/sighurt/config.toml
  # The example keymap (the default: no [keys], no [input]), the standard chrome with its tabs on
  # the left at 16 px, a site for WPE and a search keyword.
  cat > "$config" <<CONF
version = 1
[downloads]
directory = "$out/downloads"
[routing.wpe]
hosts = ["localhost"]
[keywords]
t = "$base/count.html?q={}"
[ui]
chrome = "standard"
font-size = 16
[chrome.standard]
tabs = "left"
CONF
  # At 16 px every height of the standard chrome is its 14 px height times 16 / 14, rounded:
  # the toolbar 44 → 50, the status strip 20 → 23, and the tab list's width 220 → 251.
  toolbar=50 strip=23 list=251
  surfaces="[(x['role'], x['mapped'], x['width'], x['height']) for x in t if x['role'] not in ('view', 'retiring')]"
  step "input.html on localhost and second.html on 127.0.0.1"
  start_sig "$lh/input.html" "$base/second.html"
  check "the configuration is valid: no notice" "$(dg 3 "d['status'] is None, d['status']")"
  check "a page on localhost, which [routing.wpe] hosts claims, opens in WebKit" \
    "$(sess 30 "seg(1)['engine']=='wpe' and url(1).startswith('$lh/input.html#'), (segs(1), url(1))")"
  check "a page on 127.0.0.1 opens in Servo" "$(sess 20 "seg(2)['engine']=='servo' and url(2)=='$base/second.html', (segs(2), url(2))")"
  check "the tab list is on the left, and font-size 16 sizes the chrome" \
    "$(dg 5 "surface('tabs')['mapped'] and (surface('tabs')['width'], surface('tabs')['height'])==($list, 800 - $toolbar - $strip) and surface('chrome')['height']==$toolbar and surface('status')['height']==$strip, $surfaces")"
  check "the page beside it" "$(dg 5 "shown and (shown['width'], shown['height'])==(1280 - $list, 800 - $toolbar - $strip), shown and (shown['width'], shown['height'])")"
  point 1000 700
  shot 01-left-tabs-16px-normal 1

  # run_command COMMAND: ":COMMAND" typed into the address line, as the example binds ":" to open it.
  run_command() { key :; key "$1"; key -k Return; }
  step "the example keymap: J, then K"
  key -M shift j -m shift
  check "J shows the next tab" "$(shows_tab 2 servo)"
  key -M shift k -m shift
  check "K shows the one before" "$(shows_tab 1 wpe)"
  step "a click on the WPE page's field; Escape is insert mode, where åäö is typed there; Escape again normal mode"
  click $((list + 100)) $((toolbar + 215))
  key -k Escape
  check "Escape: the keymap's indicator reads INSERT MODE" "$(dg 3 "d['keymap_indicator']=='INSERT MODE', d['keymap_indicator']")"
  key 'åäö'
  check "what is typed in insert mode reaches WebKit's field" "$(sess 8 "url(1).endswith('#field åäö'), url(1).split('#')[1]")"
  shot 02-insert-mode 0.3
  key -k Escape
  check "Escape again: normal mode shows no indicator" "$(dg 3 "d['keymap_indicator'] is None, d['keymap_indicator']")"
  key z
  sleep 0.5
  check "in normal mode an unbound letter does not reach the field" "$(sess 3 "url(1).endswith('#field åäö'), url(1).split('#')[1]")"
  shot 03-normal-mode 0.3

  # The page's field still has the keyboard, but normal mode gives the page no key: ctrl-o (o
  # would do too) is a binding of the example configuration, and works from a field.
  step "ctrl-o (location.focus, from the page's field), a keyword search: t åäö"
  key -M ctrl o -m ctrl
  key 't åäö'
  key -k Return
  check "a [keywords] template opens with the rest as its query, in Servo" \
    "$(sess 15 "url(1)=='$base/count.html?q=åäö' and seg(1)['engine']=='servo', (segs(1), url(1))")"
  check "the tab shows its Servo view" "$(shows_tab 1 servo)"
  step "o, an address on localhost typed: WPE again"
  key o
  key "$lh/second.html"
  key -k Return
  check "a typed address on a host the routing gives WPE opens there" \
    "$(sess 15 "url(1)=='$lh/second.html' and seg(1)['engine']=='wpe', (segs(1), url(1))")"
  check "the tab shows its WPE view" "$(shows_tab 1 wpe)"
  step ": then tab.select 2, typed after the colon the key put there"
  key :
  key 'tab.select 2'
  key -k Return
  check "a command line opened with :" "$(shows_tab 2 servo)"

  step ":chrome.toggle-tabs, twice"
  run_command chrome.toggle-tabs
  check "chrome.toggle-tabs hides the tab list, and the page takes its room" \
    "$(dg 5 "not surface('tabs')['mapped'] and shown and shown['width']==1280, ($surfaces, shown and shown['width'])")"
  run_command chrome.toggle-tabs
  check "and shows it again" "$(dg 5 "surface('tabs')['mapped'] and shown and shown['width']==1280 - $list, ($surfaces, shown and shown['width'])")"

  step "a color added while sig runs"
  point 1000 700
  purple() {
    grim -t ppm "$out/$1.ppm"
    python3 "$probe" png "$out/$1.ppm" "$out/$1.png"
    python3 "$probe" count "$out/$1.ppm" 0 "$toolbar" "$list" $((800 - strip)) 124 58 237
  }
  before=$(purple 04-before-reload)
  sed -i 's|^\[ui\]$|[ui.colors]\ntab = "#7c3aed"\n&|' "$config"
  sleep 0.7
  check "the new file is valid: no notice" "$(dg 3 "d['status'] is None, d['status']")"
  after=$(purple 05-after-reload)
  check "the new tab color applies at once: the active row of the list" \
    "$(answer "$([[ $before == 0 && $after -gt 2000 ]]; echo $?)" "pixels of #7c3aed in the tab list: $before before, $after after")"
  key t
  check "the keymap goes on working after the reload: t opens a tab" "$(dg 5 "len(tabs)==3 and d['active_tab']==3, (len(tabs), d['active_tab'])")"
  shot 06-new-tab-after-reload

  step "[ui] chrome = \"line\" while sig runs: a notice, since a chrome changes at the next start"
  sed -i 's|^chrome = "standard"$|chrome = "line"|' "$config"
  check "a new chrome gets a notice that it applies at restart" "$(dg 5 "d['status']=='notice', d['status']")"
  check "the standard chrome stays meanwhile" "$(dg 3 "surface('tabs')['mapped'] and surface('line') is None, $surfaces")"
  run_command browser.quit
  wait_sig; code=$?
  check ":browser.quit exits cleanly" "$(answer "$code" "exit code $code")"
  check "the session holds the three tabs" \
    "$(python3 "$probe" session "$session" "len(s['tabs'])==3 and [seg(i).get('engine') for i in (1, 2)]==['wpe', 'servo'], [(seg(i).get('engine'), url(i)) for i in range(1, len(s['tabs']) + 1)]")"

  step "started again: the line chrome, the same keymap; the three tabs restored"
  # The line is 28 px at 14 px, so 32 at 16.
  line=32
  start_sig
  check "the configuration is valid: no notice" "$(dg 3 "d['status'] is None, d['status']")"
  check "the line chrome: one line at the top, 32 px at font-size 16" \
    "$(dg 5 "[x['role'] for x in t if x['role'] not in ('view', 'retiring', 'page')]==['line'] and (surface('line')['width'], surface('line')['height'])==(1280, $line), $surfaces")"
  step "K: from the home page in the third tab to the second"
  key -M shift k -m shift
  check "the example keymap drives it: K" "$(shows_tab 2 servo)"
  check "and the page has the window but the line" "$(dg 5 "(shown['width'], shown['height'])==(1280, 800 - $line), (shown['width'], shown['height'])")"
  point 1000 700
  shot 07-line-chrome 1
  step "Escape: the line chrome shows INSERT MODE"
  key -k Escape
  check "the line chrome's keymap indicator reads INSERT MODE" "$(dg 3 "d['keymap_indicator']=='INSERT MODE', d['keymap_indicator']")"
  shot 07b-line-chrome-insert-mode 0.3
  key -k Escape
  step "o, an address on localhost typed into the line"
  key o
  key "$lh/input.html"
  key -k Return
  check "the line opens a typed address on localhost in WPE" \
    "$(sess 15 "url(2).startswith('$lh/input.html') and seg(2)['engine']=='wpe', (segs(2), url(2))")"
  check "the tab shows its WPE view" "$(shows_tab 2 wpe)"
  shot 08-line-chrome-wpe 1
  step ": then tab.select 1"
  key :
  key 'tab.select 1'
  key -k Return
  check "a command line in the line chrome" "$(shows_tab 1 wpe)"
  run_command browser.quit
  wait_sig; code=$?
  check ":browser.quit exits cleanly" "$(answer "$code" "exit code $code")"
  ;;

labels)
  lh=http://localhost:$(cat "$out/port")
  config=$out/config/sighurt/config.toml
  cat >> "$config" <<CONF
[routing.wpe]
hosts = ["localhost"]
CONF
  # At scale 1 in the 1280 × 800 window: three tabs of 220 px from x = 4, 4 px apart, in the
  # 40 px strip; the address field from x = 104 to 1272, y = 46 to 78, its right end the label's.
  tab_x=(4 228 452)
  shot_ppm() { grim -t ppm "$out/$1.ppm"; python3 "$probe" png "$out/$1.ppm" "$out/$1.png"; step "screenshot $1"; }
  # changed A B X0 Y0 X1 Y1: the pixels of the rectangle that differ between screenshots A and B.
  changed() { python3 "$probe" differ "$out/$1.ppm" "$out/$2.ppm" "$3" "$4" "$5" "$6"; }
  in_tab() { changed "$1" "$2" "${tab_x[$3]}" 4 $((tab_x[$3] + 220)) 36; }
  step "a Servo page, a page on localhost, which [routing.wpe] hosts gives WPE, and sig://home"
  start_sig "$base/second.html" "$lh/second.html" sig://home
  check "the first page opens in Servo, the second in WPE" \
    "$(sess 30 "seg(1)['engine']=='servo' and url(1)=='$base/second.html' and seg(2)['engine']=='wpe' and url(2)=='$lh/second.html', (segs(1), segs(2))")"
  check "sig tells the chrome servo, wpe and no engine for sig://home" \
    "$(dg 10 "[x['engine'] for x in tabs]==['servo', 'wpe', None], [x['engine'] for x in tabs]")"
  check "the Servo page is shown" "$(shows_tab 1 servo)"
  point 1000 700
  sleep 1
  shot_ppm 01-servo-labels
  key -M alt 2 -m alt
  check "alt-2 shows the WPE page" "$(shows_tab 2 wpe)"
  sleep 1
  shot_ppm 02-wpe-labels
  key -M alt 3 -m alt
  check "alt-3 shows sig://home" "$(dg 5 "d['active_tab']==3 and shown is None, (d['active_tab'], shown)")"
  sleep 1
  shot_ppm 03-home-labels

  step "[chrome.standard] engine-label = false while sig runs"
  printf '[chrome.standard]\nengine-label = false\n' >> "$config"
  sleep 0.7
  check "the new file is valid: no notice" "$(dg 3 "d['status'] is None, d['status']")"
  sleep 0.5
  shot_ppm 04-home-no-labels
  servo=$(in_tab 03-home-labels 04-home-no-labels 0) wpe=$(in_tab 03-home-labels 04-home-no-labels 1)
  home=$(in_tab 03-home-labels 04-home-no-labels 2)
  check "the Servo and WPE tabs had labels, which go at once; the home tab had none" \
    "$(answer "$([[ $servo -gt 20 && $wpe -gt 20 && $home == 0 ]]; echo $?)" "pixels changed: $servo in the Servo tab, $wpe in the WPE tab, $home in the home tab")"
  address=$(changed 03-home-labels 04-home-no-labels 104 46 1272 78)
  check "sig://home has no label in the address field" "$(answer "$([[ $address == 0 ]]; echo $?)" "$address pixels changed")"
  key -M alt 1 -m alt
  check "alt-1 shows the Servo page again" "$(shows_tab 1 servo)"
  sleep 1
  shot_ppm 05-servo-no-labels
  key -M alt 2 -m alt
  check "alt-2 shows the WPE page again" "$(shows_tab 2 wpe)"
  sleep 1
  shot_ppm 06-wpe-no-labels
  servo=$(changed 01-servo-labels 05-servo-no-labels 1100 46 1272 78)
  wpe=$(changed 02-wpe-labels 06-wpe-no-labels 1100 46 1272 78)
  text=$(changed 01-servo-labels 05-servo-no-labels 104 46 1100 78)
  check "the address field's right end named the shown page's engine, and its text stayed" \
    "$(answer "$([[ $servo -gt 20 && $wpe -gt 20 && $text == 0 ]]; echo $?)" "pixels changed at its right end: $servo with Servo, $wpe with WPE; $text in the rest")"
  key -M ctrl q -m ctrl
  wait_sig; code=$?
  check "ctrl-q exits cleanly" "$(answer "$code" "exit code $code")"

  step "started again with the line chrome and engine-label on: the WPE tab restored"
  sed -i '/^\[chrome.standard\]$/,$d' "$config"
  printf '[ui]\nchrome = "line"\n' >> "$config"
  start_sig
  check "the configuration is valid: no notice" "$(dg 3 "d['status'] is None, d['status']")"
  check "the WPE page is shown, and labelled wpe" \
    "$(dg 30 "shown is not None and shown['engine']=='wpe' and tabs[d['active_tab'] - 1]['engine']=='wpe', (shown and shown['engine'], [x['engine'] for x in tabs])")"
  point 1000 700
  sleep 1
  shot_ppm 07-line-wpe
  key -M ctrl q -m ctrl
  wait_sig; code=$?
  check "ctrl-q exits cleanly" "$(answer "$code" "exit code $code")"
  ;;

find)
  lh=http://localhost:$(cat "$out/port")
  cat >> "$out/config/sighurt/config.toml" <<CONF
[routing.wpe]
hosts = ["localhost"]
CONF
  # The diagnostics give each tab's search: found, current, total and supported, never its text.
  find="tabs[d['active_tab'] - 1]['find']"
  step "find.html on localhost, which the routing gives WPE"
  start_sig "$lh/find.html"
  check "the page opens in WebKit" "$(sess 30 "url(1)=='$lh/find.html' and seg(1)['engine']=='wpe', (seg(1)['engine'], url(1))")"
  check "its WPE view is shown" "$(shows_tab 1 wpe)"
  step ":page.find apple"
  open ":page.find apple"
  check "WebKit counts the four matches, and says no current one" \
    "$(dg 10 "($find or {}).get('total')==4 and $find['found'] and $find['current'] is None and $find['supported'], $find")"
  shot 01-wpe-find
  open ":page.find-next"
  sleep 0.5
  check "page.find-next keeps the total" \
    "$(dg 10 "($find or {}).get('total')==4 and $find['found'] and $find['current'] is None, $find")"
  open ":page.find Apple"
  check "upper case makes the search case-sensitive: one match" "$(dg 10 "($find or {}).get('total')==1 and $find['found'], $find")"
  open ":page.find pear"
  check "no match is said" "$(dg 10 "$find is not None and $find['found'] is False and $find['total'] is None, $find")"
  shot 02-wpe-no-match
  open ":page.find-stop"
  check "page.find-stop ends the search" "$(dg 10 "$find is None, $find")"
  step "a tab of Servo's: it can't find in page"
  key -M ctrl t -m ctrl
  open "$base/find.html"
  check "the page opens in Servo" "$(sess 30 "url(2)=='$base/find.html' and seg(2)['engine']=='servo', (seg(2)['engine'], url(2))")"
  open ":page.find apple"
  check "the tab's search says Servo can't find in page" \
    "$(dg 10 "$find is not None and $find['supported'] is False, $find")"
  check "and a notice shows (\"servo can't find in page\": see 03-servo-notice.png)" "$(dg 5 "d['status']=='notice', d['status']")"
  shot 03-servo-notice
  key -M ctrl q -m ctrl
  wait_sig; code=$?
  check "ctrl-q exits cleanly" "$(answer "$code" "exit code $code")"
  ;;

fullscreen)
  lh=http://localhost:$(cat "$out/port")
  # The bindings keymap leaves Escape unbound, so the core's own Escape leaves a page's
  # fullscreen; f11 is the window's toggle.
  sed -i 's/^"ctrl-q" = "browser.quit"$/&\n"f11" = "browser.fullscreen"/' "$out/config/sighurt/config.toml"
  cat >> "$out/config/sighurt/config.toml" <<CONF
[routing.wpe]
hosts = ["localhost"]
CONF
  fs="d['fullscreen']['wanted'], d['fullscreen']['window'], d['fullscreen']['page']"
  page_size="[(x['width'], x['height']) for x in views if x['shown']]"
  chrome_up="sorted(x['role'] for x in t if x['role'] in ('chrome', 'status', 'page') and x['mapped'])"
  title1="seg(1).get('title')"
  # page_says STATE: the page's latest report of its fullscreen state (its request to /fs/STATE)
  # is STATE, within 10 s; an answer for check. Titles are not saved at once, requests are logged.
  page_says() {
    local said
    for _ in $(seq 40); do
      said=$(grep -o ' GET /fs/[a-z]*' "$out/server.log" | tail -1 | sed 's| GET /fs/||')
      [[ $said == "$1" ]] && break
      sleep 0.25
    done
    answer "$([[ $said == "$1" ]]; echo $?)" "the page said: ${said:-nothing}"
  }
  # page_fullscreen ENGINE URL: the checks, in a sig with URL in tab 1 and another page in tab 2.
  page_fullscreen() {
    local engine=$1 url=$2
    step "$engine: $url, a page whose button asks for fullscreen"
    start_sig "$url" "$base/find.html"
    check "$engine: the page opens in its engine" "$(sess 30 "url(1)=='$url' and seg(1)['engine']=='$engine' and $title1=='normal', (seg(1)['engine'], url(1), $title1)")"
    check "$engine: its view is shown" "$(shows_tab 1 "$engine")"
    check "$engine: windowed at the start" "$(dg 5 "($fs)==(False, False, False), ($fs)")"
    windowed=$(value "$page_size")
    sleep 1
    click 640 400
    check "$engine: a click makes the page and the window fullscreen" "$(dg 10 "($fs)==(False, True, True), ($fs)")"
    check "$engine: the page fills the output" "$(dg 5 "$page_size==[(1280, 800)], $page_size")"
    check "$engine: the page's element is fullscreen" "$(page_says full)"
    shot "$engine-01-page-fullscreen" 0.5
    check "$engine: the chrome hides once the notice has gone" "$(dg 10 "$chrome_up==[], (d['status'], $chrome_up)")"
    step "$engine: Escape"
    key -k Escape
    check "$engine: Escape leaves the page's and the window's fullscreen" "$(dg 10 "($fs)==(False, False, False), ($fs)")"
    check "$engine: the chrome is back" "$(dg 10 "'chrome' in $chrome_up, $chrome_up")"
    check "$engine: the page is where it was" "$(dg 10 "$page_size==$windowed, ($page_size, '$windowed')")"
    check "$engine: the page's element left it (no fullscreen element)" "$(page_says normal)"
    info "$engine: after Escape the status strip shows $(value "d['status']") (see $engine-02-left.png)"
    shot "$engine-02-left" 0.5
    step "$engine: a click enters again; tab.next leaves"
    click 640 400
    check "$engine: a second click enters again" "$(dg 10 "($fs)==(False, True, True), ($fs)")"
    key -M ctrl -k Tab -m ctrl
    check "$engine: tab.next leaves it" "$(dg 10 "($fs)==(False, False, False) and d['active_tab']==2, (($fs), d['active_tab'])")"
    key -M alt 1 -m alt
    check "$engine: back on the first tab, the page's element is not fullscreen" "$(page_says normal)"
    step "$engine: f11 during the page's fullscreen"
    sleep 0.5
    click 640 400
    check "$engine: a click enters again" "$(dg 10 "($fs)==(False, True, True), ($fs)")"
    key -k F11
    check "$engine: f11 leaves the page's and the window's fullscreen" "$(dg 10 "($fs)==(False, False, False), ($fs)")"
    check "$engine: and the page's element left it" "$(page_says normal)"
    if [[ $engine == wpe ]]; then
      step "wpe: the window loses the keyboard (another workspace) during the page's fullscreen"
      sleep 0.5
      click 640 400
      check "wpe: a click enters again" "$(dg 10 "($fs)==(False, True, True), ($fs)")"
      swaymsg -q workspace 2
      check "wpe: losing the focus leaves the page's fullscreen" "$(dg 10 "($fs)==(False, False, False), ($fs)")"
      swaymsg -q workspace 1
      check "wpe: and the page's element left it" "$(page_says normal)"
    fi
    step "$engine: a page asking at load"
    open "$url?auto"
    check "$engine: a page asking at load is refused" "$(page_says refused)"
    check "$engine: and nothing is fullscreen" "$(dg 3 "($fs)==(False, False, False), ($fs)")"
    shot "$engine-03-refused" 0.3
    key -M ctrl q -m ctrl
    wait_sig; code=$?
    check "$engine: ctrl-q exits cleanly" "$(answer "$code" "exit code $code")"
    rm -f "$session"
  }
  page_fullscreen servo "$base/fullscreen.html"
  page_fullscreen wpe "$lh/fullscreen.html"
  ;;

paste)
  lh=http://localhost:$(cat "$out/port")
  cat >> "$out/config/sighurt/config.toml" <<CONF
[routing.wpe]
hosts = ["localhost"]
CONF
  # A picture, and files to copy: their names have a space and a percent sign.
  mkdir -p "$out/files"
  python3 - "$out/files" <<'PY'
import struct, sys, zlib
def chunk(kind, data):
    return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
w, h = 40, 30
rows = b"".join(b"\0" + b"".join(bytes((x * 6, y * 8, 128)) for x in range(w)) for y in range(h))
png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0))
png += chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b"")
open(f"{sys.argv[1]}/shot.png", "wb").write(png)
open(f"{sys.argv[1]}/notes 100%.txt", "wb").write("räksmörgås\n".encode())
PY
  # said NAME TYPE FILE: what the page says of a file: name|type|size|checksum.
  said() {
    python3 -c 'import sys; d = open(sys.argv[3], "rb").read(); s = 0
for b in d: s = (s * 31 + b) & 0xffffffff
print(f"{sys.argv[1]}|{sys.argv[2]}|{len(d)}|{s}")' "$1" "$2" "$3"
  }
  picture=$(said image.png image/png "$out/files/shot.png")
  notes=$(said "notes 100%.txt" text/plain "$out/files/notes 100%.txt")
  shot_file=$(said shot.png image/png "$out/files/shot.png")
  uris="file://$out/files/shot.png"$'\r\n'"file://$out/files/notes%20100%25.txt"$'\r\n'
  # paste_checks ENGINE URL: the checks in one engine's page.
  paste_checks() {
    local engine=$1 url=$2
    step "$engine: paste.html"
    # The adapters and the runtime say, by kind only, what a paste asked and was handed.
    RUST_LOG=warn,sighurt_engine_servo=debug,sighurt_engine_wpe=debug,sighurt_runtime=debug \
      start_sig "$url"
    check "$engine: paste.html opens in $engine" "$(sess 30 "url(1).startswith('$url#') and seg(1)['engine']=='$engine', (seg(1)['engine'], url(1))")"
    sleep 1
    step "$engine: a picture on the clipboard, ctrl-v in the page's field"
    wl-copy -t image/png < "$out/files/shot.png"
    sleep 0.3
    click 100 $((chrome_h + 215))
    key -M ctrl v -m ctrl
    check "$engine: ctrl-v gives the page the clipboard's picture as a file" \
      "$(sess 10 "url(1).endswith('#files 1 $picture'), url(1).split('#')[1]")"
    shot "$engine-01-picture"
    step "$engine: copied files (text/uri-list), ctrl-v"
    printf '%s' "$uris" | wl-copy -t text/uri-list
    sleep 0.3
    key -M ctrl v -m ctrl
    check "$engine: ctrl-v gives the page the copied files, named, typed and whole" \
      "$(sess 10 "url(1).endswith('#files 2 $shot_file $notes'), url(1).split('#')[1]")"
    step "$engine: text on the clipboard still pastes as text"
    wl-copy -n 'xyz'
    sleep 0.3
    click 100 $((chrome_h + 215))
    key -M ctrl v -m ctrl
    check "$engine: ctrl-v with text pastes the text into the field" \
      "$(sess 10 "url(1).endswith('#field xyz'), url(1).split('#')[1]")"
    if [[ $engine == wpe ]]; then
      step "wpe: shift-insert with a picture"
      wl-copy -t image/png < "$out/files/shot.png"
      sleep 0.3
      key -M shift -k Insert -m shift
      check "wpe: shift-insert pastes the picture as a file too" \
        "$(sess 10 "url(1).endswith('#files 3 $picture'), url(1).split('#')[1]")"
      step "wpe: a page whose listener cancels every paste at once"
      open "$url?cancel"
      check "wpe: paste.html?cancel opens" "$(sess 15 "url(1).startswith('$url?cancel#'), url(1)")"
      sleep 1
      click 100 $((chrome_h + 215))
      key -M ctrl v -m ctrl
      check "wpe: a listener that cancels at once still gets the file" \
        "$(sess 10 "url(1).endswith('#files 1 $picture'), url(1).split('#')[1]")"
    fi
    step "$engine: a page's own read after a key, with a picture on the clipboard"
    open "$url"
    check "$engine: paste.html opens again" "$(sess 15 "url(1)=='$url#load', url(1)")"
    sleep 1
    wl-copy -t image/png < "$out/files/shot.png"
    sleep 0.3
    click 600 $((chrome_h + 400))
    asked=$(grep -c "$engine: a paste starts" "$out/sig.log")
    handed=$(grep -c "$engine: paste .*: [0-9]* files" "$out/sig.log")
    key r
    sleep 2
    asked_now=$(grep -c "$engine: a paste starts" "$out/sig.log")
    handed_now=$(grep -c "$engine: paste .*: [0-9]* files" "$out/sig.log")
    check "$engine: the read after a key asked for no paste and was handed no file" \
      "$(answer "$([[ $asked -gt 0 && $asked_now == "$asked" && $handed_now == "$handed" ]]; echo $?)" \
        "pastes asked $asked then $asked_now, files handed $handed then $handed_now")"
    check "$engine: a page's readText after a key gets no file" \
      "$(sess 5 "'#read' in url(1) and '#files' not in url(1), url(1).split('#')[1]")"
    key -M ctrl q -m ctrl
    wait_sig; code=$?
    check "$engine: ctrl-q exits cleanly" "$(answer "$code" "exit code $code")"
    rm -f "$session"
  }
  paste_checks servo "$base/paste.html"
  paste_checks wpe "$lh/paste.html"
  # The same in NORMAL, where the page gets no key: Ctrl+V and :page.paste are the command, and a
  # site's copy-image button writes a PNG (WPE WebKit; Servo 0.7 has no clipboard.write).
  sed -i 's/^keymap = "bindings"/keymap = "example"/' "$out/config/sighurt/config.toml"
  normal_checks() {
    local engine=$1 url=$2
    step "$engine: NORMAL, paste.html"
    start_sig "$url"
    check "$engine: paste.html opens in $engine (example keymap)" "$(sess 30 "url(1).startswith('$url#') and seg(1)['engine']=='$engine', (seg(1)['engine'], url(1))")"
    sleep 1
    step "$engine: NORMAL, a picture, ctrl-v"
    wl-copy -t image/png < "$out/files/shot.png"
    sleep 0.3
    click 100 $((chrome_h + 215))
    key -M ctrl v -m ctrl
    check "$engine: ctrl-v in NORMAL (page.paste) gives the page the picture as a file" \
      "$(sess 10 "url(1).endswith('#files 1 $picture'), url(1).split('#')[1]")"
    step "$engine: NORMAL, text, ctrl-v"
    wl-copy -n 'xyz'
    sleep 0.3
    click 100 $((chrome_h + 215))
    key -M ctrl v -m ctrl
    check "$engine: ctrl-v in NORMAL pastes the text into the field" \
      "$(sess 10 "url(1).endswith('#field xyz'), url(1).split('#')[1]")"
    step "$engine: NORMAL, :page.paste with text"
    wl-copy -n 'abc'
    sleep 0.3
    key :
    key 'page.paste'
    key -k Return
    check "$engine: :page.paste pastes the text into the field as well" \
      "$(sess 10 "url(1).endswith('#field xyzabc'), url(1).split('#')[1]")"
    step "$engine: NORMAL, the copy-image button"
    wl-copy cleared
    sleep 0.3
    click 100 $((chrome_h + 335))
    sleep 1.5
    if [[ $engine == wpe ]]; then
      check "$engine: the button's PNG is on the clipboard" \
        "$(answer "$(timeout 3 wl-paste -t image/png 2>/dev/null | python3 -c 'import sys; d=sys.stdin.buffer.read(); sys.exit(0 if d[:8]==b"\x89PNG\r\n\x1a\n" and len(d)>33 else 1)'; echo $?)" "wl-paste -t image/png")"
      check "$engine: the page was told it worked" "$(sess 5 "url(1).endswith('#copy done'), url(1).split('#')[1]")"
    else
      check "$engine: Servo 0.7 has no navigator.clipboard.write (text only)" \
        "$(sess 5 "url(1).endswith('#copy none'), url(1).split('#')[1]")"
    fi
    step "$engine: NORMAL, a write without a click"
    wl-copy cleared
    open "$url?auto"
    sleep 3
    check "$engine: a copy-image write with no click puts nothing on the clipboard" \
      "$(answer "$(timeout 3 wl-paste --list-types 2>/dev/null | grep -q image/png; [[ $? != 0 ]]; echo $?)" "clipboard types: $(timeout 3 wl-paste --list-types 2>&1 | tr '\n' ' ')")"
    key -M ctrl q -m ctrl
    wait_sig; code=$?
    check "$engine: ctrl-q exits cleanly (NORMAL)" "$(answer "$code" "exit code $code")"
    rm -f "$session"
  }
  normal_checks servo "$base/paste.html"
  normal_checks wpe "$lh/paste.html"
  ;;

choose)
  lh=http://localhost:$(cat "$out/port")
  cat >> "$out/config/sighurt/config.toml" <<CONF
[routing.wpe]
hosts = ["localhost"]
CONF
  # Files to choose: a name with a space and a percent sign; one named like a percent-encoded
  # path, with the file the decoded name would be beside it.
  mkdir -p "$out/files/a"
  printf 'räksmörgås\n' > "$out/files/chosen 100%.txt"
  printf 'literal' > "$out/files/a%2fb.txt"
  printf 'decoded, and longer' > "$out/files/a/b.txt"
  printf 'second' > "$out/files/second.txt"
  chosen_size=$(stat -c %s "$out/files/chosen 100%.txt")
  # choose_checks ENGINE URL: the checks in one engine's page.
  choose_checks() {
    local engine=$1 url=$2
    step "$engine: choose.html"
    start_sig "$url"
    check "$engine: choose.html opens in $engine" "$(sess 30 "url(1).startswith('$url#') and seg(1)['engine']=='$engine', (seg(1)['engine'], url(1))")"
    sleep 1
    step "$engine: a click on the file field, the path typed in the line"
    click 60 $((chrome_h + 220))
    sleep 0.7
    shot "$engine-01-line-open"
    key "$out/files/chosen 100%.txt"
    key -k Return
    check "$engine: the typed path is the file the page gets, with its size" \
      "$(sess 10 "url(1).endswith('#file chosen 100%.txt $chosen_size'), url(1).split('#')[1]")"
    step "$engine: a relative path is refused and the line opens again holding it"
    click 60 $((chrome_h + 220))
    sleep 0.7
    key "second.txt"
    key -k Return
    sleep 1
    check "$engine: a relative path gives the page nothing" \
      "$(sess 3 "url(1).endswith('#file chosen 100%.txt $chosen_size'), url(1).split('#')[1]")"
    # Only an open line takes this: select all and type over what it holds.
    key -M ctrl a -m ctrl
    name="a%2fb.txt" size=7
    key ":file.choose $out/files/$name"
    key -k Return
    check "$engine: the choice was still pending: the corrected path is chosen ($name)" \
      "$(sess 10 "url(1).endswith('#file $name $size'), url(1).split('#')[1]")"
    step "$engine: Escape, then a key in the page: the request is cancelled"
    click 60 $((chrome_h + 220))
    sleep 0.7
    key -k Escape
    sleep 0.7
    key x
    if [[ $engine == wpe ]]; then
      check "wpe: the page hears the cancel" "$(sess 10 "url(1).endswith('#file cancelled'), url(1).split('#')[1]")"
    else
      # Servo fires no cancel event: what shows the request ended is that file.choose finds
      # nothing to answer now.
      open ":file.choose $out/files/second.txt"
      sleep 1.5
      check "servo: after Escape and a key in the page, file.choose answers nothing" \
        "$(sess 3 "url(1).endswith('#file a%2fb.txt 7'), url(1).split('#')[1]")"
    fi
    step "$engine: Escape, then : and file.choose: the same request is still answered"
    click 60 $((chrome_h + 220))
    sleep 0.7
    key -k Escape
    sleep 0.7
    open ":file.choose $out/files/second.txt"
    check "$engine: after Escape, ctrl-l and file.choose pick the file" \
      "$(sess 10 "url(1).endswith('#file second.txt 6'), url(1).split('#')[1]")"
    key -M ctrl q -m ctrl
    wait_sig; code=$?
    check "$engine: ctrl-q exits cleanly" "$(answer "$code" "exit code $code")"
    rm -f "$session"
  }
  choose_checks servo "$base/choose.html"
  choose_checks wpe "$lh/choose.html"
  ;;

actions)
  lh=http://localhost:$(cat "$out/port")
  cat >> "$out/config/sighurt/config.toml" <<CONF
[routing.wpe]
hosts = ["localhost"]
CONF
  # A fake xdg-open first on sig's PATH: it appends its argument to a file.
  mkdir -p "$out/bin"
  printf '#!/bin/sh\nprintf "%%s\\n" "$1" >> "%s/xdg-open.log"\n' "$out" > "$out/bin/xdg-open"
  chmod +x "$out/bin/xdg-open"
  export PATH="$out/bin:$PATH"
  # clip_is WANT SECONDS: the clipboard's text becomes WANT within SECONDS (or it is its last).
  clip_is() {
    local end=$((SECONDS + $2)) got
    while :; do
      got=$(timeout 3 wl-paste --no-newline 2>/dev/null)
      [[ $got == "$1" || $SECONDS -ge $end ]] && break
      sleep 0.3
    done
    answer "$([[ $got == "$1" ]]; echo $?)" "clipboard: '$got'"
  }
  # pos: "x y innerHeight maxY" as scroll.html says them.
  pos() { python3 "$probe" session "$session" "True, ' '.join(url(1).split('#')[1].split(','))" | cut -c3-; }
  # moved EXPR: waits for EXPR over p (the page's four numbers).
  moved() { sess 10 "(lambda p: ($1, p))(list(map(int, url(1).split('#')[1].split(','))))"; }
  actions_checks() {
    local engine=$1 b=$2 want='The quick brown fox jumps over the lazy dog 42' x y ih maxy y0
    rm -f "$session" "$out/xdg-open.log"
    step "$engine: actions.html?sneak, with another text on the clipboard"
    wl-copy -n 'seed text'
    sleep 0.3
    start_sig "$b/actions.html?sneak"
    check "$engine: actions.html opens in $engine" "$(sess 30 "url(1).startswith('$b/actions.html?sneak#') and seg(1)['engine']=='$engine', (seg(1)['engine'], url(1))")"
    check "$engine: the page selected its paragraph" "$(sess 10 "'selected The quick brown fox' in url(1), url(1)")"
    check "$engine: the page's writeText from a timer ended (refused, absent or done)" \
      "$(sess 10 "'#sneak' in url(1), url(1)")"
    sleep 1
    check "$engine: that writeText without a click left the clipboard alone" "$(clip_is 'seed text' 1)"
    open ":page.copy"
    check "$engine: :page.copy puts exactly the selection on the clipboard" "$(clip_is "$want" 6)"
    shot "$engine-01-copy"

    step "$engine: scroll.html"
    open "$b/scroll.html"
    check "$engine: scroll.html opens" "$(sess 15 "url(1).startswith('$b/scroll.html#'), url(1)")"
    sleep 1
    click 600 $((chrome_h + 400))
    read -r x y ih maxy <<< "$(pos)"
    info "$engine: at rest: x=$x y=$y innerHeight=$ih maxY=$maxy"
    open ":page.scroll down half"
    sleep 1
    read -r x y ih maxy <<< "$(pos)"
    check "$engine: scroll down half moves between 30 % and 70 % of the viewport ($ih)" \
      "$(answer "$([[ $y -ge $((ih * 30 / 100)) && $y -le $((ih * 70 / 100)) ]]; echo $?)" "scrollY=$y of innerHeight=$ih")"
    y0=$y
    open ":page.scroll down 3"
    check "$engine: scroll down 3 moves further down" "$(moved "p[1] > $y0")"
    open ":page.scroll right"
    check "$engine: scroll right moves scrollX > 0" "$(moved "p[0] > 0")"
    open ":page.scroll bottom"
    check "$engine: scroll bottom reaches the bottom" "$(moved "p[3] > 0 and p[1] >= p[3] - 2")"
    open ":page.scroll top"
    check "$engine: scroll top returns to 0" "$(moved "p[1] == 0")"
    shot "$engine-02-scrolled"

    step "$engine: cached.html reloads"
    # Counted on the page's script, /cached.js: on any reload WebKit fetches the main document
    # without its cache (FrameLoader::defaultRequestCachingPolicy: ReloadIgnoringCacheData for
    # a main resource), so only a subresource tells a reload that revalidates from one past the
    # cache.
    open "$b/cached.html"
    sleep 1.5
    local u c u2 c2
    u=$(served /cached.js); c=$(grep -c ' GET /cached.js conditional$' "$out/server.log")
    info "$engine: after the load: $u unconditional, $c conditional requests (all engines so far)"
    open ":page.reload"
    sleep 1.5
    u2=$(served /cached.js); c2=$(grep -c ' GET /cached.js conditional$' "$out/server.log")
    info "$engine: after :page.reload: $((u2 - u)) unconditional, $((c2 - c)) conditional"
    if [[ $engine == wpe ]]; then
      check "wpe: :page.reload revalidates the page's script (a conditional request)" "$(answer "$([[ $((c2 - c)) == 1 && $u2 == "$u" ]]; echo $?)" "unconditional +$((u2 - u)), conditional +$((c2 - c))")"
    fi
    u=$u2 c=$c2
    open ":page.reload hard"
    if [[ $engine == servo ]]; then
      check "servo: :page.reload hard shows a notice (it can't reload past its cache)" "$(dg 5 "d['status']=='notice', d['status']")"
    fi
    sleep 1.5
    u2=$(served /cached.js); c2=$(grep -c ' GET /cached.js conditional$' "$out/server.log")
    info "$engine: after :page.reload hard: $((u2 - u)) unconditional, $((c2 - c)) conditional"
    if [[ $engine == wpe ]]; then
      check "wpe: :page.reload hard fetches the script past the cache (unconditional)" "$(answer "$([[ $((u2 - u)) == 1 && $c2 == "$c" ]]; echo $?)" "unconditional +$((u2 - u)), conditional +$((c2 - c))")"
    else
      check "servo: :page.reload hard reloads (a request reaches the server)" "$(answer "$([[ $((u2 - u + c2 - c)) -ge 1 ]]; echo $?)" "unconditional +$((u2 - u)), conditional +$((c2 - c))")"
    fi

    step "$engine: mailto.html?auto, no click"
    open "$b/mailto.html?auto"
    check "$engine: mailto.html?auto opens" "$(sess 15 "url(1).startswith('$b/mailto.html?auto'), url(1)")"
    check "$engine: a notice shows when the page navigates to mailto: itself" "$(dg 8 "d['status']=='notice', d['status']")"
    sleep 2
    check "$engine: that navigation did not reach xdg-open" \
      "$(answer "$([[ ! -s $out/xdg-open.log ]]; echo $?)" "xdg-open.log: $(cat "$out/xdg-open.log" 2>/dev/null)")"
    step "$engine: a click on the mailto: link"
    open "$b/mailto.html"
    check "$engine: mailto.html opens" "$(sess 15 "url(1)=='$b/mailto.html#load', url(1)")"
    sleep 1
    click 100 $((chrome_h + 130))
    for _ in $(seq 20); do [[ -s $out/xdg-open.log ]] && break; sleep 0.25; done
    check "$engine: the click hands mailto:someone@example.com to xdg-open" \
      "$(answer "$([[ $(cat "$out/xdg-open.log" 2>/dev/null) == 'mailto:someone@example.com' ]]; echo $?)" "xdg-open.log: $(cat "$out/xdg-open.log" 2>/dev/null)")"
    shot "$engine-03-mailto"
    key -M ctrl q -m ctrl
    wait_sig; code=$?
    check "$engine: ctrl-q exits cleanly" "$(answer "$code" "exit code $code")"
  }
  actions_checks servo "$base"
  actions_checks wpe "$lh"
  ;;

downloads)
  lh=http://localhost:$(cat "$out/port")
  cat >> "$out/config/sighurt/config.toml" <<CONF
[routing.wpe]
hosts = ["localhost"]
# The default experience's NORMAL binds ctrl-s; this suite's bindings keymap does not.
[keys.page]
"ctrl-s" = "page.save"
CONF
  # The other site of /dl/away: the same server on 127.0.0.2, the same port.
  SERVE_BIND=127.0.0.2 SERVE_PORT=$(cat "$out/port") python3 apps/sighurt-browser/tests/serve.py \
    apps/sighurt-browser/tests/pages "$out/guests" "$out/port2" "$out/server2.log" &
  away_pid=$!
  # row N: the middle of the page's row N (pages/downloads.html).
  row() { click 400 $((chrome_h + 35 + 60 * $1)); sleep 1.3; }
  # has NAME CONTENT: whether the download folder holds NAME with exactly CONTENT, within 10 s.
  has() {
    local i
    for ((i = 0; i < 40; i++)); do
      [[ -f "$dir/$1" && $(cat "$dir/$1") == "$2" ]] && break
      sleep 0.25
    done
    answer "$([[ -f "$dir/$1" && $(cat "$dir/$1") == "$2" ]]; echo $?)" "$(ls -A "$dir" | tr '\n' '|')"
  }
  # same NAME FILE: whether the download folder holds NAME with exactly FILE's bytes, within 10 s.
  same() {
    local i
    for ((i = 0; i < 40; i++)); do cmp -s "$dir/$1" "$2" && break; sleep 0.25; done
    answer "$(cmp -s "$dir/$1" "$2"; echo $?)" "$(ls -A "$dir" | tr '\n' '|')"
  }
  # grows NAME: whether what a download of NAME has written (WebKit writes NAME.wkdownload until
  # the end) grows over two seconds.
  grows() {
    local a b
    a=$(cat "$dir/$1" "$dir/$1.wkdownload" 2>/dev/null | wc -c)
    sleep 2
    b=$(cat "$dir/$1" "$dir/$1.wkdownload" 2>/dev/null | wc -c)
    answer "$([[ $b -gt $a ]]; echo $?)" "$a then $b bytes"
  }
  # What the folder holds at the end, sorted as ls sorts it.
  finished=$(printf '%s\n' archive.zip echo.txt framed.txt made.txt named.txt notes.txt page.html pic.png \
    private.html "private (1).html" secret.bin "secret (1).bin" "secret (2).bin" | LC_ALL=C sort | tr '\n' '|')
  # back_on_page ENGINE URL: the tab shows the page of links again (Servo goes back to it).
  back_on_page() { sess 10 "url(1)=='$2' and seg(1)['engine']=='$1', (seg(1)['engine'], url(1))"; }
  downloads_checks() {
    local engine=$1 url=$2/dl/start.html
    dir=$out/downloads/$engine
    mkdir -p "$dir"
    sed -i "s|^directory = .*|directory = \"$dir\"|" "$out/config/sighurt/config.toml"
    step "$engine: the page of links, which sets the cookie"
    start_sig "$url"
    check "$engine: the page opens in $engine" "$(back_on_page "$engine" "$url")"
    sleep 1
    step "$engine: an attachment the server gives only with the page's cookie"
    row 0
    check "$engine: the attachment arrives with the cookie, whole" "$(has secret.bin "secret bytes for a logged-in user")"
    check "$engine: and the tab keeps its page" "$(back_on_page "$engine" "$url")"
    step "$engine: a redirect to it: a second file beside the first"
    row 1
    check "$engine: through a redirect too, under a new name" "$(has "secret (1).bin" "secret bytes for a logged-in user")"
    back_on_page "$engine" "$url" > /dev/null
    step "$engine: a redirect to another site"
    row 2
    check "$engine: the other site gets no cookie" "$(has echo.txt none)"
    back_on_page "$engine" "$url" > /dev/null
    step "$engine: a zip with no name"
    row 3
    check "$engine: a zip named after its address" "$(answer "$(for _ in $(seq 40); do cmp -s "$dir/archive.zip" <(printf 'PK\x05\x06'; head -c 18 /dev/zero) && break; sleep 0.25; done; cmp -s "$dir/archive.zip" <(printf 'PK\x05\x06'; head -c 18 /dev/zero); echo $?)" "$(ls -A "$dir" | tr '\n' '|')")"
    back_on_page "$engine" "$url" > /dev/null
    step "$engine: a text file a download link names"
    row 4
    check "$engine: the download link's name and the file's text" "$(has named.txt "plain text the page names")"
    check "$engine: the page was not left for the text" "$(back_on_page "$engine" "$url")"
    step "$engine: a file the page's script makes"
    row 5
    check "$engine: the script's blob, under the name it gave" "$(has made.txt "made by the page")"
    step "$engine: a text file sent as an attachment"
    row 8
    check "$engine: an attachment of a type the engine shows is saved, not shown" "$(has notes.txt "notes sent as an attachment")"
    check "$engine: and the tab keeps its page with it" "$(back_on_page "$engine" "$url")"
    step "$engine: page.save of a page behind the cookie (ctrl-s)"
    open ":page.open $2/dl/private.html"
    check "$engine: the private page opens" "$(back_on_page "$engine" "$2/dl/private.html")"
    sleep 1
    key -M ctrl s -m ctrl
    check "$engine: ctrl-s saves the document the server gives with the cookie, as private.html" "$(has private.html "<p>private page for a logged-in user</p>")"
    step "$engine: page.save of a data: page"
    open ":page.open data:text/html,%3Cp%3Efrom%20data%3C/p%3E"
    sleep 2
    open ":page.save"
    check "$engine: the data page's bytes, as page.html" "$(has page.html "<p>from data</p>")"
    step "$engine: page.save of an internal page is a notice and no file"
    local before
    before=$(ls -A "$dir" | wc -l)
    open ":page.open sig://help"
    sleep 2
    open ":page.save"
    check "$engine: sig://help has nothing to save: a notice" "$(dg 5 "d['status']=='notice', d['status']")"
    check "$engine: and no file was made" "$(answer "$([[ $(ls -A "$dir" | wc -l) == "$before" ]]; echo $?)" "$(ls -A "$dir" | tr '\n' '|')")"
    open ":page.open $2/dl/start.html"
    back_on_page "$engine" "$url" > /dev/null
    step "$engine: page.save of a picture"
    open ":page.open $2/dl/pic.png"
    check "$engine: the picture opens" "$(back_on_page "$engine" "$2/dl/pic.png")"
    sleep 1
    open ":page.save"
    check "$engine: page.save of a picture saves its bytes, as pic.png" "$(same pic.png "$out/pic.png")"
    step "$engine: page.save of a page reached through a redirect"
    open ":page.open $2/dl/to-private"
    check "$engine: the redirect commits the private page" "$(back_on_page "$engine" "$2/dl/private.html")"
    sleep 1
    open ":page.save"
    check "$engine: page.save fetches the committed address, beside the first save" "$(has "private (1).html" "<p>private page for a logged-in user</p>")"
    open ":page.open $2/dl/start.html"
    back_on_page "$engine" "$url" > /dev/null
    sleep 1
    step "$engine: a download link in a frame of the page's origin"
    row 7
    check "$engine: the frame's download, under the link's name" "$(has framed.txt "plain text the page names")"
    check "$engine: and the page was not left" "$(back_on_page "$engine" "$url")"
    step "$engine: a slow download, then another download while it runs"
    row 6
    for _ in $(seq 40); do [[ -e "$dir/slow.bin" ]] && break; sleep 0.25; done
    back_on_page "$engine" "$url" > /dev/null
    sleep 1
    row 0
    check "$engine: a second download while one runs" "$(has "secret (2).bin" "secret bytes for a logged-in user")"
    check "$engine: and the first still runs" "$(grows slow.bin)"
    step "$engine: a slow download whose tab is closed"
    open ":tab.new $2/dl/start.html"
    back_on_page "$engine" "$url" > /dev/null
    sleep 1
    row 6
    for _ in $(seq 40); do [[ -e "$dir/slow (1).bin" ]] && break; sleep 0.25; done
    back_on_page "$engine" "$url" > /dev/null
    open ":tab.close"
    check "$engine: the download outlives its tab" "$(grows "slow (1).bin")"
    step "$engine: page.save of a page still loading"
    open ":page.open $2/dl/slow.html"
    check "$engine: the slow page commits while it loads" "$(sess 10 "url(1)=='$2/dl/slow.html', url(1)")"
    sleep 1
    open ":page.save"
    for _ in $(seq 40); do [[ -e "$dir/slow.html" ]] && break; sleep 0.25; done
    check "$engine: page.save of it is under way" "$(grows slow.html)"
    info "$engine: while slow.bin, slow (1).bin and slow.html download: $(ls -A "$dir" | tr '\n' '|')"
    step "$engine: download.cancel"
    open ":download.cancel"
    for _ in $(seq 40); do ls -A "$dir" | grep -q '^slow' || break; sleep 0.25; done
    check "$engine: download.cancel stops every one and leaves nothing of them" \
      "$(answer "$(ls -A "$dir" | grep -q '^slow'; [[ $? == 1 ]]; echo $?)" "$(ls -A "$dir" | tr '\n' '|')")"
    sleep 1
    check "$engine: the folder holds the finished files and nothing else" \
      "$(answer "$([[ "$(ls -A "$dir" | LC_ALL=C sort | tr '\n' '|')" == "$finished" ]]; echo $?)" "$(ls -A "$dir" | tr '\n' '|')")"
    shot "$engine-downloads" 0
    key -M ctrl q -m ctrl
    wait_sig; code=$?
    check "$engine: ctrl-q exits cleanly" "$(answer "$code" "exit code $code")"
    rm -f "$session"
  }
  downloads_checks servo "$base"
  downloads_checks wpe "$lh"
  check "the other site was asked twice" "$(answer "$([[ $(grep -c ' GET /dl/echo$' "$out/server2.log") -ge 2 ]]; echo $?)" "$(grep -c ' GET /dl/echo$' "$out/server2.log") request(s)")"
  kill "$away_pid" 2>/dev/null
  ;;

switch)
  step "https://example.com/ opens in Servo, the default engine"
  start_sig "https://example.com/"
  check "example.com opens in Servo" \
    "$(sess 30 "url(1)=='https://example.com/' and seg(1)['engine']=='servo' and seg(1).get('title')=='Example Domain', (seg(1)['engine'], url(1), seg(1).get('title'))")"
  check "the tab shows its Servo view" "$(shows_tab 1 servo)"
  step "page.switch-engine reopens it in the next web engine, WPE"
  open ":page.switch-engine"
  check "page.switch-engine opens example.com in WPE" \
    "$(sess 30 "url(1)=='https://example.com/' and seg(1)['engine']=='wpe' and segs(1)==[('servo', 1, 0), ('wpe', 1, 0)], (segs(1), url(1))")"
  check "the tab shows its WPE view" "$(shows_tab 1 wpe)"
  step "page.switch-engine again returns it to Servo"
  open ":page.switch-engine"
  check "page.switch-engine opens example.com in Servo again" \
    "$(sess 30 "url(1)=='https://example.com/' and seg(1)['engine']=='servo' and segs(1)==[('servo', 1, 0), ('wpe', 1, 0), ('servo', 1, 0)], (segs(1), url(1))")"
  check "the tab shows its Servo view again" "$(shows_tab 1 servo)"
  key -M ctrl q -m ctrl
  wait_sig; code=$?
  check "ctrl-q exits cleanly" "$(answer "$code" "exit code $code")"
  ;;

hints)
  lh=http://localhost:$(cat "$out/port")
  sed -i 's/^"ctrl-q" = "browser.quit"$/&\n"f" = "page.hint"\n"F" = "page.hint tab"\n"y l" = "page.hint copy"\n"y i" = "page.hint image"/' \
    "$out/config/sighurt/config.toml"
  cat >> "$out/config/sighurt/config.toml" <<CONF
[routing.wpe]
hosts = ["localhost"]
CONF
  hints_up="any(x['role']=='hints' for x in t)"
  # got PATH: the page's target received PATH (the server logged GET PATH) within 10 s.
  got() {
    local i
    for ((i = 0; i < 40; i++)); do
      grep -q " GET $1\$" "$out/server.log" && break
      sleep 0.25
    done
    answer "$(grep -q " GET $1\$" "$out/server.log"; echo $?)" "GET $1: $(served "$1") request(s)"
  }
  # labels NAME: the label colour's pixels in the page area of a screenshot NAME.
  labels() {
    grim -t ppm "$out/$1.ppm"
    python3 "$probe" png "$out/$1.ppm" "$out/$1.png"
    python3 "$probe" count "$out/$1.ppm" 0 "$chrome_h" 1280 800 255 215 110
  }
  # hints_in ENGINE URL-BASE: the checks in a sig whose tab 1 opens URL-BASE/hints.html in ENGINE.
  hints_in() {
    local engine=$1 b=$2 n round
    step "$engine: hints.html"
    start_sig "$b/hints.html"
    check "$engine: the page opens in its engine" "$(sess 30 "url(1)=='$b/hints.html' and seg(1)['engine']=='$engine', (seg(1)['engine'], url(1))")"
    check "$engine: its view is shown" "$(shows_tab 1 "$engine")"
    check "$engine: the frame has loaded" "$(got /hints-frame.html)"
    n=$(labels "$engine-01-plain")
    check "$engine: no label colour before hint mode" "$(answer "$([[ $n == 0 ]]; echo $?)" "$n pixels")"

    step "$engine: f, a: the first link is followed"
    key f
    check "$engine: f shows the hint overlay" "$(dg 10 "$hints_up, [x['role'] for x in t]")"
    sleep 0.5
    n=$(labels "$engine-02-labels")
    check "$engine: labels are drawn over the page (see $engine-02-labels.png)" "$(answer "$([[ $n -ge 200 ]]; echo $?)" "$n label pixels")"
    key a
    check "$engine: a follows the first link" "$(got /hinted/followed)"
    check "$engine: and hint mode ends" "$(dg 5 "not ($hints_up), [x['role'] for x in t]")"
    check "$engine: in the same tab" "$(sess 10 "url(1)=='$b/hinted/followed' and len(s['tabs'])==1, (url(1), len(s['tabs']))")"

    step "$engine: F, s: the second link in a new tab"
    open "$b/hints.html"
    check "$engine: hints.html again" "$(sess 30 "url(1)=='$b/hints.html', url(1)")"
    sleep 1
    key -M shift f -m shift
    check "$engine: F shows the hint overlay" "$(dg 10 "$hints_up, [x['role'] for x in t]")"
    key s
    check "$engine: s opens the second link in a new tab, selected" \
      "$(sess 30 "len(s['tabs'])==2 and url(2)=='$b/hinted/tab', (len(s['tabs']), url(2) if len(s['tabs']) > 1 else None)")"
    check "$engine: the new tab is shown" "$(shows_tab 2)"
    check "$engine: the first tab still shows hints.html" "$(sess 5 "url(1)=='$b/hints.html', url(1)")"
    key -M ctrl w -m ctrl
    check "$engine: back on the first tab" "$(shows_tab 1 "$engine")"

    step "$engine: y l, d: the third link's address is copied"
    wl-copy sentinel
    sleep 0.3
    key y
    key l
    check "$engine: y l shows the hint overlay" "$(dg 10 "$hints_up, [x['role'] for x in t]")"
    key d
    sleep 0.7
    clip=$(timeout 3 wl-paste --no-newline 2>&1)
    check "$engine: the clipboard holds the third link's address" "$(answer "$([[ $clip == "$b/hinted/copied" ]]; echo $?)" "clipboard: $clip")"
    check "$engine: nothing was followed" "$(answer "$([[ $(served /hinted/copied) == 0 ]]; echo $?)" "$(served /hinted/copied) request(s)")"
    check "$engine: a notice says so and hint mode ends" "$(dg 5 "d['status']=='notice' and not ($hints_up), (d['status'], $hints_up)")"

    step "$engine: f, f: the field is focused, and typing reaches it"
    key f
    check "$engine: f shows the hint overlay" "$(dg 10 "$hints_up, [x['role'] for x in t]")"
    key f
    check "$engine: the field's label focuses it" "$(got /hinted/focused)"
    check "$engine: hint mode ends" "$(dg 5 "not ($hints_up), [x['role'] for x in t]")"
    key abc
    check "$engine: what is typed next goes into the field" "$(got /hinted/typed/abc)"

    step "$engine: f, Escape; f, g: the link in the same-origin frame"
    open "$b/hints.html"
    check "$engine: hints.html again" "$(sess 30 "url(1)=='$b/hints.html', url(1)")"
    sleep 1
    key f
    check "$engine: f shows the hint overlay" "$(dg 10 "$hints_up, [x['role'] for x in t]")"
    key -k Escape
    check "$engine: Escape ends hint mode" "$(dg 5 "not ($hints_up), [x['role'] for x in t]")"
    key f
    check "$engine: f again" "$(dg 10 "$hints_up, [x['role'] for x in t]")"
    key g
    check "$engine: g follows the link inside the frame" "$(got /hinted/framed)"
    check "$engine: which navigates the frame, not the tab" "$(sess 5 "url(1)=='$b/hints.html', url(1)")"
    check "$engine: Escape followed nothing" "$(answer "$([[ $(served /hinted/followed) == 1 ]]; echo $?)" "$(served /hinted/followed) request(s) of the first link")"

    step "$engine: a field focused in the page that is left, three more times"
    for round in 1 2 3; do
      open "$b/hints.html"
      check "$engine: round $round: hints.html" "$(sess 30 "url(1)=='$b/hints.html', url(1)")"
      sleep 1
      key f
      check "$engine: round $round: f shows the hint overlay" "$(dg 10 "$hints_up, [x['role'] for x in t]")"
      key f
      check "$engine: round $round: the field's label ends hint mode" "$(dg 5 "not ($hints_up), [x['role'] for x in t]")"
      key abc
      sleep 0.3
    done
    open "$b/hints.html"
    check "$engine: hints.html after the last field" "$(sess 30 "url(1)=='$b/hints.html', url(1)")"
    sleep 1
    key f
    check "$engine: f shows the hint overlay after the last field" "$(dg 10 "$hints_up, [x['role'] for x in t]")"
    key -k Escape
    check "$engine: Escape ends it" "$(dg 5 "not ($hints_up), [x['role'] for x in t]")"

    step "$engine: a page scrolled by its script"
    open "$b/hints-scrolled.html"
    check "$engine: hints-scrolled.html" "$(sess 30 "url(1)=='$b/hints-scrolled.html', url(1)")"
    sleep 1.5
    key f
    check "$engine: f shows the hint overlay" "$(dg 10 "$hints_up, [x['role'] for x in t]")"
    key a
    check "$engine: the first label is the visible link's, far down" "$(got /hinted/bottom)"
    check "$engine: the link above the viewport got no label" "$(answer "$([[ $(served /hinted/top) == 0 ]]; echo $?)" "$(served /hinted/top) request(s)")"

    step "$engine: 2 000 links"
    open "$b/hints-many.html"
    check "$engine: hints-many.html" "$(sess 30 "url(1)=='$b/hints-many.html', url(1)")"
    sleep 2
    key f
    check "$engine: f labels them and a notice says the answer was cut" \
      "$(dg 15 "$hints_up and d['status']=='notice', (d['status'], $hints_up)")"
    shot "$engine-03-many" 0.5
    key -k Escape
    check "$engine: Escape ends it" "$(dg 5 "not ($hints_up), [x['role'] for x in t]")"
    check "$engine: nothing was followed" "$(answer "$([[ $(grep -c ' GET /hinted/many/' "$out/server.log") == 0 ]]; echo $?)" "requests of the links")"

    step "$engine: y i: a picture goes to the clipboard as a PNG"
    open "$b/pic/start.html"
    check "$engine: the pictures page, which sets the cookie" "$(sess 30 "url(1)=='$b/pic/start.html', url(1)")"
    sleep 2
    wl-copy sentinel
    sleep 0.3
    key y
    key i
    check "$engine: y i shows the hint overlay" "$(dg 10 "$hints_up, [x['role'] for x in t]")"
    key a
    check "$engine: the pick ends hint mode with a notice" "$(dg 15 "d['status']=='notice' and not ($hints_up), (d['status'], $hints_up)")"
    sleep 0.5
    types=$(timeout 3 wl-paste --list-types 2>&1)
    check "$engine: the clipboard offers image/png" "$(answer "$([[ $types == *image/png* ]]; echo $?)" "types: $types")"
    timeout 3 wl-paste --type image/png > "$out/$engine-secret.png" 2>/dev/null
    check "$engine: the cookie-gated PNG is the server's PNG, byte for byte" \
      "$(answer "$(python3 - "$out/$engine-secret.png" "$b/pic/secret.png" "$out/$engine-expected.png" <<'PY'
import sys
# The expected bytes: the server's PIC, fetched with the cookie the page was given.
import urllib.request
req = urllib.request.Request(sys.argv[2], headers={"Cookie": "sid=s3cret"})
want = urllib.request.urlopen(req).read()
open(sys.argv[3], "wb").write(want)
print(0 if open(sys.argv[1], "rb").read() == want else 1)
PY
)" "$(wc -c < "$out/$engine-secret.png") bytes")"
    key y
    key i
    check "$engine: y i again" "$(dg 10 "$hints_up, [x['role'] for x in t]")"
    key s
    sleep 1.5
    timeout 3 wl-paste --type image/png > "$out/$engine-photo.png" 2>/dev/null
    check "$engine: the JPEG became a valid PNG of 48 x 32" \
      "$(answer "$(python3 - "$out/$engine-photo.png" <<'PY'
import struct, sys, zlib
d = open(sys.argv[1], "rb").read()
ok = d[:8] == b"\x89PNG\r\n\x1a\n" and d[12:16] == b"IHDR" and struct.unpack(">II", d[16:24]) == (48, 32)
print(0 if ok else 1)
PY
)" "$(wc -c < "$out/$engine-photo.png") bytes")"

    key -M ctrl q -m ctrl
    wait_sig; code=$?
    check "$engine: ctrl-q exits cleanly" "$(answer "$code" "exit code $code")"
    rm -f "$session"
    : > "$out/server.log"
  }
  hints_in servo "$base"
  hints_in wpe "$lh"
  ;;
ask)
  lh=http://localhost:$(cat "$out/port")
  cat >> "$out/config/sighurt/config.toml" <<CONF
[routing.wpe]
hosts = ["localhost"]
CONF
  prompt_up="bool([x for x in t if x['role']=='prompt' and x['mapped']])"
  # said TAG WHAT VALUE: the page reported VALUE (GET /said/TAG/WHAT/VALUE) within 10 s.
  said() {
    local path="/said/$1/$2/$3"
    for _ in $(seq 40); do
      grep -q " GET $path\$" "$out/server.log" && break
      sleep 0.25
    done
    answer "$(grep -q " GET $path\$" "$out/server.log"; echo $?)" \
      "said: $(grep -o " GET /said/$1/$2/.*" "$out/server.log" | tail -3 | tr '\n' ' ')"
  }
  # page ENGINE URL: opens URL in the shown tab and waits for it in ENGINE.
  page() {
    open "$2"
    check "$1: $2 opens in $1" "$(sess 30 "url(1)=='$2' and seg(1)['engine']=='$1', (seg(1)['engine'], url(1))")"
    sleep 1
  }
  ask_in() {
    local engine=$1 site=$2
    step "$engine: confirm"
    start_sig "$site/ask.html?confirm&$engine" "$site/count.html"
    check "$engine: ask.html opens in $engine" "$(sess 30 "seg(1)['engine']=='$engine', seg(1)['engine']")"
    sleep 1
    click 640 400
    check "$engine: a confirm maps the prompt's surface" "$(dg 10 "$prompt_up, d['status']")"
    shot "$engine-01-confirm"
    key -k Return
    check "$engine: Enter answers OK" "$(said "$engine" confirm yes)"
    check "$engine: and the prompt is gone" "$(dg 5 "not $prompt_up, 'mapped'")"
    click 640 400
    sleep 0.7
    key -k Down
    key -k Return
    check "$engine: Down, Enter answers Cancel" "$(said "$engine" confirm no)"

    step "$engine: prompt"
    page "$engine" "$site/ask.html?prompt&$engine"
    click 640 400
    sleep 0.7
    shot "$engine-02-prompt"
    key "Bo"
    key -k Return
    check "$engine: what is typed replaces the default" "$(said "$engine" prompt Bo)"
    click 640 400
    sleep 0.7
    key -k Escape
    check "$engine: Escape answers null" "$(said "$engine" prompt null)"

    step "$engine: select"
    page "$engine" "$site/ask.html?select&$engine"
    click 640 400
    check "$engine: a <select> maps the prompt's surface" "$(dg 10 "$prompt_up, 'not mapped'")"
    shot "$engine-03-select"
    key -k Down
    key -k Return
    check "$engine: Down, Enter chooses B" "$(said "$engine" select b)"

    step "$engine: six alerts in a row"
    page "$engine" "$site/ask.html?loop&$engine"
    click 640 400
    for _ in 1 2 3; do
      sleep 0.8
      key -k Return
    done
    check "$engine: the loop guard dismisses the rest: the page went on to its sixth" "$(said "$engine" loop 5)"
    check "$engine: no prompt is left" "$(dg 5 "not $prompt_up, 'mapped'")"
    shot "$engine-04-loop"

    step "$engine: a question asked while its tab is in the background"
    page "$engine" "$site/ask.html?later&$engine"
    click 640 400
    key -M ctrl -k Tab -m ctrl
    sleep 3
    check "$engine: no prompt over the other tab" "$(dg 3 "not $prompt_up and d['active_tab']==2, (d['active_tab'], 'prompt')")"
    key -M alt 1 -m alt
    check "$engine: the background question was dismissed" "$(said "$engine" later no)"
    check "$engine: and nothing is open on return" "$(dg 3 "not $prompt_up, 'mapped'")"

    step "$engine: HTTP authentication"
    open "$site/auth/$engine"
    if [[ $(dg 10 "$prompt_up, 'no prompt'") == 0* ]]; then
      shot "$engine-05-auth-user"
      key "user"
      key -k Return
      sleep 0.5
      key "secret"
      shot "$engine-06-auth-password" 0.3
      key -k Return
      check "$engine: the credentials reach the server" "$(said "$engine" auth ok)"
      check "$engine: the address kept holds no password" "$(sess 5 "'secret' not in url(1) and '/auth/' in url(1), url(1)")"
    else
      check "$engine: HTTP authentication asks" "1 no prompt for $site/auth/$engine"
    fi
    check "$engine: the password is in no log" "$(answer "$(grep -q secret "$out/sig.log" "$out/diag.json"; echo $((1 - $?)))" "grep secret")"

    step "$engine: beforeunload"
    page "$engine" "$site/ask.html?leave&$engine"
    click 640 400
    check "$engine: the page arms beforeunload" "$(said "$engine" leave armed)"
    open "$site/count.html"
    if [[ $(dg 10 "$prompt_up, 'no prompt'") == 0* ]]; then
      shot "$engine-07-leave"
      key -k Escape
      sleep 1
      check "$engine: Escape stays on the page" "$(sess 5 "url(1)=='$site/ask.html?leave&$engine', url(1)")"
      open "$site/count.html"
      check "$engine: asked again" "$(dg 10 "$prompt_up, 'no prompt'")"
      key -k Return
      check "$engine: Enter leaves" "$(sess 10 "url(1).startswith('$site/count.html'), url(1)")"
    else
      info "$engine: no leave question (the engine did not ask): $(value "d['status']")"
      check "$engine: the page is left" "$(sess 10 "url(1).startswith('$site/count.html'), url(1)")"
    fi

    if [[ $engine == wpe ]]; then
      step "wpe: geolocation"
      page wpe "$site/ask.html?geo&wpe"
      click 640 400
      check "wpe: a permission maps the prompt's surface" "$(dg 10 "$prompt_up, 'not mapped'")"
      shot "wpe-08-permission"
      key -k Up
      key -k Return
      check "wpe: Up, Enter allows (no position here: error 2, or granted)" \
        "$(answer "$(grep -qE " GET /said/wpe/geo/(granted|error2)\$" <(sleep 3; cat "$out/server.log"); echo $?)" "$(grep -o ' GET /said/wpe/geo/.*' "$out/server.log" | tr '\n' ' ')")"
      page wpe "$site/ask.html?geo&wpe"
      click 640 400
      check "wpe: a new document asks again" "$(dg 10 "$prompt_up, 'not mapped'")"
      key -k Return
      check "wpe: Enter refuses" "$(said wpe geo error1)"
      : > "$out/server.log"
      page wpe "$site/ask.html?geo&wpe"
      click 640 400
      check "wpe: the refusal is remembered for the site in the tab: no prompt" "$(dg 3 "not $prompt_up, 'mapped'")"
      check "wpe: and the page is refused" "$(said wpe geo error1)"
    fi

    key -M ctrl q -m ctrl
    wait_sig; code=$?
    check "$engine: ctrl-q exits cleanly" "$(answer "$code" "exit code $code")"
    rm -f "$session"
  }
  ask_in servo "$base"
  ask_in wpe "$lh"
  ;;

input)
  lh=http://localhost:$(cat "$out/port")
  cat >> "$out/config/sighurt/config.toml" <<CONF
[routing.wpe]
hosts = ["localhost"]
CONF
  # drag X0 Y0 X1 Y1: presses at the first point (of the page), moves there in ten steps and
  # releases at the last.
  drag() {
    local x0=$1 y0=$((chrome_h + $2)) x1=$3 y1=$((chrome_h + $4)) i
    point "$x0" "$y0"; sleep 0.3
    echo press >&3; sleep 0.15
    for i in 1 2 3 4 5 6 7 8 9 10; do
      point $((x0 + (x1 - x0) * i / 10)) $((y0 + (y1 - y0) * i / 10)); sleep 0.05
    done
    sleep 0.15; echo release >&3; sleep 0.4
  }
  # says TEXT: the page's address holds TEXT within 5 s.
  says() { sess 5 "'$1' in url(1), url(1)"; }
  input_checks() {
    local engine=$1 b=$2
    rm -f "$session"
    step "$engine: pointer.html"
    start_sig "$b/pointer.html"
    check "$engine: pointer.html opens in $engine" "$(sess 30 "url(1).startswith('$b/pointer.html#') and seg(1)['engine']=='$engine', (seg(1)['engine'], url(1))")"
    sleep 1
    drag 70 40 270 40
    check "$engine: a slider that captures the pointer follows a drag" "$(says 'A=250;')"
    drag 70 100 270 100
    check "$engine: a slider of mouse events on the document follows a drag" "$(says 'B=250;')"
    drag 70 160 270 160
    check "$engine: a slider of pointer events on the window follows a drag" "$(says 'C=250;')"
    check "$engine: a move with the button down says so (buttons 1, a mouse, movementX a number)" "$(says 'move=1,mouse,number')"
    check "$engine: a page that parses documents runs sig's page scripts once" "$(says 'scripts=once')"
    drag 70 220 270 220
    check "$engine: the engine's own range input follows a drag" \
      "$(sess 5 "(lambda d: 200 <= d <= 300)(int(url(1).split('D=')[1].split(';')[0])), url(1)")"
    shot "$engine-01-sliders"
    click 120 $((chrome_h + 360))
    check "$engine: a click on the canvas is a pointerdown, a pointerup and a click" "$(says 'E=1/1/1/0/1;')"
    point 200 $((chrome_h + 400)); sleep 0.3
    echo press >&3; sleep 0.1
    point 202 $((chrome_h + 401)); sleep 0.1
    echo release >&3; sleep 0.4
    check "$engine: and so is one whose pointer moved 3 px between press and release" "$(says 'E=2/2/2/0/2;')"
    shot "$engine-02-canvas"

    step "$engine: overlay.html"
    open "$b/overlay.html"
    check "$engine: overlay.html opens" "$(sess 15 "url(1).startswith('$b/overlay.html#'), url(1)")"
    sleep 0.5
    click 600 $((chrome_h + 300))
    check "$engine: a click on an empty element laid over the page goes to that element" "$(says 'on=game-input-overlay')"
    check "$engine: and is a tap there (pointerdown on it, pointerup on the window)" "$(says 'taps=1;downs=1;')"
    drag 500 400 700 400
    check "$engine: a drag on it is told as moves of 200 px in all" \
      "$(sess 5 "(lambda d: 190 <= d <= 210)(int(url(1).split('drag=')[1].split(';')[0])), url(1)")"
    point 600 $((chrome_h + 300)); sleep 0.3
    echo "scroll 1" >&3; sleep 0.5
    check "$engine: the wheel over it is its wheel event" \
      "$(sess 5 "int(url(1).split('wheel=')[1].split(';')[0]) >= 1, url(1)")"
    click 80 $((chrome_h + 40))
    check "$engine: a button above it still takes its click" "$(says 'hud=1;')"
    check "$engine: and none of it took the window's focus away" "$(says ';blur=0;')"
    shot "$engine-02-overlay"

    step "$engine: typing.html"
    open "$b/typing.html"
    check "$engine: typing.html opens" "$(sess 15 "url(1).startswith('$b/typing.html#'), url(1)")"
    sleep 0.5
    click 100 $((chrome_h + 35))
    key a
    key -M altgr -k at -m altgr
    key b
    check "$engine: a character typed with AltGr held goes into an <input>" "$(says 'i=a@b;')"
    key -M altgr -k at -m altgr
    check "$engine: and the page saw AltGraph on it" "$(says 'key=@/')"
    info "$engine: the last keydown: $(python3 "$probe" session "$session" "True, url(1).split('key=')[-1]" | cut -c3-)"
    key -M capslock -k x -m capslock
    check "$engine: a letter typed with Caps Lock held goes in too" \
      "$(sess 5 "'i=a@b@x;' in url(1) or 'i=a@b@X;' in url(1), url(1)")"
    click 100 $((chrome_h + 100))
    key c
    key -M altgr -k at -m altgr
    check "$engine: AltGr's character goes into a <textarea>" "$(says ';t=c@;')"
    click 100 $((chrome_h + 180))
    key d
    key -M altgr -k at -m altgr
    check "$engine: AltGr's character goes into editable content at its caret" "$(says ';c=-d@;')"
    shot "$engine-03-typing"

    key -M ctrl q -m ctrl
    wait_sig; code=$?
    check "$engine: ctrl-q exits cleanly" "$(answer "$code" "exit code $code")"
    rm -f "$session"
  }
  input_checks servo "$base"
  input_checks wpe "$lh"
  ;;
style)
  lh=http://localhost:$(cat "$out/port")
  cat >> "$out/config/sighurt/config.toml" <<CONF
[routing.wpe]
hosts = ["localhost"]
CONF
  for pair in "servo $base" "wpe $lh"; do
    read -r engine b <<< "$pair"
    rm -f "$session"
    step "$engine: fill.html"
    start_sig "$b/fill.html"
    check "$engine: fill.html opens in $engine" "$(sess 30 "url(1).startswith('$b/fill.html#') and seg(1)['engine']=='$engine', (seg(1)['engine'], url(1))")"
    check "$engine: what an animation that fills forwards left stays through a new stylesheet and a changed class" \
      "$(sess 15 "url(1).endswith('#fill=ok') or 'fill=lost' in url(1), url(1)" | sed 's/^0 \(.*fill=lost.*\)/1 \1/')"
    shot "$engine-01-fill"
    check "$engine: the page shows its text and not its cover" \
      "$(grim -t ppm "$out/fill.ppm"; python3 "$probe" pixel "$out/fill.ppm" 640 $((chrome_h + 300)) | awk '{ if ($1 > 200 && $2 > 200 && $3 > 200) print "0 white " $0; else print "1 not white " $0 }')"
    key -M ctrl q -m ctrl
    wait_sig; code=$?
    check "$engine: ctrl-q exits cleanly" "$(answer "$code" "exit code $code")"
    for page in ends adopted; do
      case $page in
        ends) what="an ended animation or transition shows its end while another animation goes on" ;;
        adopted) what="a document and a shadow tree are styled by the sheets they adopt" ;;
      esac
      rm -f "$session"
      step "$engine: $page.html"
      start_sig "$b/$page.html"
      check "$engine: $page.html opens in $engine" "$(sess 30 "url(1).startswith('$b/$page.html#') and seg(1)['engine']=='$engine', (seg(1)['engine'], url(1))")"
      check "$engine: $what" \
        "$(sess 15 "url(1).endswith('#$page=ok') or '$page=lost' in url(1), url(1)" | sed "s/^0 \(.*$page=lost.*\)/1 \1/")"
      key -M ctrl q -m ctrl
      wait_sig; code=$?
      check "$engine: $page.html: ctrl-q exits cleanly" "$(answer "$code" "exit code $code")"
    done
    # A stand-in for Arial: fontconfig answers Arial with another family than it answers a
    # name it has never heard of.
    arial=$(fc-match Arial family 2>/dev/null) nothing=$(fc-match sighurt-no-such-family family 2>/dev/null)
    if [[ -z $arial || $arial == "$nothing" ]]; then
      info "$engine: fonts.html skipped: fontconfig has no stand-in for Arial here (Arial: ${arial:-no answer})"
    else
      rm -f "$session"
      step "$engine: fonts.html"
      start_sig "$b/fonts.html"
      check "$engine: fonts.html opens in $engine" "$(sess 30 "url(1).startswith('$b/fonts.html#') and seg(1)['engine']=='$engine', (seg(1)['engine'], url(1))")"
      check "$engine: a font the system has a stand-in for ($arial for Arial) is set in it" \
        "$(sess 15 "url(1).endswith('fonts=ok') or 'fonts=lost' in url(1), url(1)" | sed 's/^0 \(.*fonts=lost.*\)/1 \1/')"
      [[ $engine == servo ]] && check "$engine: local(\"Arial\") is that very font or nothing" \
        "$(sess 5 "'local=exact' in url(1), url(1)")"
      key -M ctrl q -m ctrl
      wait_sig; code=$?
      check "$engine: fonts.html: ctrl-q exits cleanly" "$(answer "$code" "exit code $code")"
    fi
    rm -f "$session"
  done
  ;;
esac
finish
