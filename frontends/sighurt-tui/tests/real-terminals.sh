#!/usr/bin/env bash
# `sig --tui` in real terminal emulators, Rio and kitty, each in a private headless sway: never on
# the desktop, since it types (wtype) and takes screenshots (grim). The fake terminal of
# sighurt-browser/tests/tui.rs can't tell what a terminal really sends; this can. Each terminal
# gets throwaway XDG directories (its own configuration, sig's configuration, session and log), so
# the user's are never read or written. sig opens https://example.com/ (the network is needed).
#
# Checks, per terminal, PASS or FAIL each:
#   render    example.com is a graphics image: the page rows of a screenshot are mostly not the
#             terminal's background, Servo presented frames, and the diagnostics name a graphics
#             protocol (kitty or sixel) with encoded bytes > 0
#   engine    `e` switches that page to WPE and back to Servo (diagnostics, page focus)
#   navigate  `o`, an address and Enter, typed in one burst, open it: the session file names it
#   newtab    `t` opens a second tab (diagnostics) whose page rows have readable text
#   switch    Escape, then `J` and `K` switch to tab 1 and back to tab 2 (diagnostics)
#   error     an address that can't load shows readable text in the page rows (screenshot)
#   quit      `q` quits with status 0, the terminal's settings are what they were (stty -g before
#             and after, in the same terminal) and the shell's text is back (alternate screen left)
#
# And a paste scenario per engine (kitty-paste-wpe, kitty-paste-servo; only when named, they are in
# no default set; they need sig's default features and wl-clipboard, which the script adds from the
# pinned nixpkgs): sig --tui in kitty, graphics mode, on tests/pages/paste.html served by
# apps/sighurt-browser/tests/serve.py, keymap "bindings" (every key reaches the page). In a
# terminal sig cannot see the clipboard's types, so the runtime runs the real wl-paste
# (--list-types, --type) against the private compositor's clipboard. The page says what it got in
# its address, which sig saves in its session (as engines.sh's paste scenario reads it):
#   paste-picture  wl-copy -t image/png, Ctrl+V: the page gets image.png, image/png, its size
#   paste-files    a text/uri-list of two files, Ctrl+V: the page gets both, named, typed, whole
#   (kitty's own prompt for OSC 52 reads, which a text paste makes, is turned off with
#   clipboard_control: left on, it covers the window and takes the keys.)
#   paste-text     text on the clipboard, Tab to the page's field, Ctrl+V: the field holds the text
#
# And three scenarios of demo pages, which need only a sig with the demo engine (engine-demo) and
# bind F2 to tab.next (keymap bindings), with four tabs (pattern, animation, resize, pattern):
#   rio-tmux-sixel  Rio runs a private tmux server (a copy of ~/.config/tmux/tmux.conf, else a
#                   minimal one) whose one pane runs sig (regression test of 36e043a: sixel under
#                   tmux had shown nothing for weeks while the diagnostics said all was well)
#   rio-sixel       Rio alone, [tui] graphics = "sixel"
#   rio-kitty       Rio alone, graphics as sig chooses (kitty)
#   rio-tmux-kitty  as rio-tmux-sixel, with [tui] graphics = "kitty" and tmux's
#                   allow-passthrough all: kitty images through tmux's passthrough, shown by
#                   Unicode placeholder cells
# Their checks:
#   kitty     (rio-tmux-kitty) the same for graphics=kitty-tmux
#   sixel     (rio-tmux-sixel) PASS only if the diagnostics say graphics=sixel with encoded bytes
#             > 0 AND the page rows of a screenshot hold a substantial number of coloured pixels
#             (the pattern's; a blank page has none). The count is printed.
#   flicker   on the animation tab, $FLICKER_SHOTS screenshots (200) as fast as grim takes them:
#             PASS if none shows the page rows half or more the terminal's background (a black
#             flash: tmux redrawing the pane after a blank, before the next image, decision 133). The
#             count, the time taken and the shots are in OUT/<scenario>/flicker.
#   idle      on the pattern (a still page), 3 s: sig encodes nothing, tmux (rio-tmux-sixel) sends
#             no sixel, and 100 screenshots show no flash.
#   redraw    (rio-tmux-sixel, last) on tab 1, a still page: a second tmux
#             window, then $REDRAWS (20; 0 leaves it out) times away and back, a refresh-client
#             every fifth time, and two client resizes (the output's size). tmux sends the pane's
#             stored sixels again, oldest first, on each redraw. PASS if no redraw sends more
#             than $REDRAW_MAX (21: tmux holds at most 20, and a frame may come) sixels in its first 300 ms; the
#             counts are printed and in OUT/<scenario>/redraws.txt (from tap.log). The redraws
#             stop at Rio's death, which is its own check, rio-redraw: Rio 0.5.28 dies on these
#             redraws with any sixel in the pane, one that `cat` wrote included. REDRAW_TAB=2
#             runs it on the animation instead.
#   still     on the pattern, what a user does to a page (typing, three reloads, the address
#             line and the find field opened, typed in and closed, tab switches and back, a
#             notice, a navigation in the tab), with screenshots taken all the while: PASS if
#             none shows the page rows as the terminal's background and (rio-tmux-sixel) tmux
#             writes no cell and no erase on the page rows meanwhile and starts at most 6 sixels
#             within any 100 ms (tap.log). sig's own frames come at most 30 a second (4 within
#             100 ms, when the steps leave the animation shown); tmux drawing the pane's stored
#             sixels again sends them all at once, 43 within 100 ms when a pane title was
#             written at every tab switch (decision 179). One blank screenshot with nothing
#             else wrong is Rio's Vulkan renderer (decision 133; the binary of 18 November
#             shows it too): run the scenario again with RIO_USE_CPU=1.
#   tabstorm  F2 $STORM_RATE times a second (30) for $STORM_SECONDS (25; 0 leaves the check
#             out): PASS if Rio is still running, sig took the keys (input events), answers a
#             diagnostics report and the page shows again afterwards (Rio lost its Vulkan device
#             while tabs were switched at key repeat, decision 133).
#
#   sighurt-tui/tests/real-terminals.sh OUT               build sig (default features and the demo
#                                                         engine), then run all three scenarios
#   sighurt-tui/tests/real-terminals.sh --no-build OUT    run target/debug/sig as it is
#   SIG=/path/to/sig sighurt-tui/tests/real-terminals.sh --no-build OUT   run that sig instead
#   sighurt-tui/tests/real-terminals.sh OUT rio           only these scenarios (rio, kitty,
#                                                         rio-tmux-sixel, rio-tmux-kitty,
#                                                         rio-sixel, rio-kitty)
#
# RIO_USE_CPU=1 gives Rio `[renderer] use-cpu = true` (its CPU renderer instead of Vulkan, the
# workaround for Rio 0.5.28 losing its Vulkan device, decision 133).
#
# Screenshots (*.png), sig's diagnostics and log, and the session files go to OUT/<scenario>; look
# at the screenshots too. Rio is the user's (`rio` on PATH) or the pinned nixpkgs' one; kitty is
# the pinned nixpkgs' one; tmux is the one on PATH (the nix-shell's). Exits with the number of
# failed checks.
set -u
# The tree's own experience: a SIGHURT_EXPERIENCE from the caller would build another sig
# under the same name in the shared target (docs/rewrite/customization-2026-11-29.md, B).
unset SIGHURT_EXPERIENCE
repo=$(cd "$(dirname "$0")/../../.." && pwd)
cd "$repo"
tdir=$(realpath -m "${CARGO_TARGET_DIR:-target}")

if [[ ${1:-} != --inside ]]; then
  build=1
  [[ ${1:-} == --no-build ]] && { build=0; shift; }
  out=$(realpath -m "${1:?usage: real-terminals.sh [--no-build] OUT [rio|kitty|rio-tmux-sixel|rio-tmux-kitty|rio-sixel|rio-kitty ...]}")
  shift
  terminals=("$@")
  [[ ${#terminals[@]} == 0 ]] && terminals=(rio kitty rio-tmux-sixel)
  mkdir -p "$out/bin"
  # Other builds replace target/debug/sig. A copy named sig is what these runs exec, so its
  # process name is sig. Made under the same hold of the machine's lock as the build.
  if [[ $build == 1 ]]; then
    SIG_WHAT="servo build: sig for real-terminal tests" tools/heavy bash -c \
      "cargo build -p sighurt-browser --features engine-demo && cp -f $(printf '%q' "$tdir/debug/sig") $(printf '%q' "$out/bin/sig")" || exit 1
  else
    cp -f "${SIG:-$tdir/debug/sig}" "$out/bin/sig" || exit 1
  fi
  pkgs=$repo/nix/nixpkgs.nix
  failed=0
  for terminal in "${terminals[@]}"; do
    case $terminal in
      rio | rio-tmux-sixel | rio-tmux-kitty | rio-sixel | rio-kitty) exe=$(command -v rio || echo "$(nix-build "$pkgs" -A rio --no-out-link)/bin/rio") ;;
      kitty | kitty-paste-wpe | kitty-paste-servo) exe="$(nix-build "$pkgs" -A kitty --no-out-link)/bin/kitty" ;;
      *) echo "real-terminals.sh: no terminal $terminal (rio, kitty, rio-tmux-sixel, rio-tmux-kitty, rio-sixel, rio-kitty, kitty-paste-wpe, kitty-paste-servo)" >&2; exit 2 ;;
    esac
    [[ -x $exe ]] || { echo "real-terminals.sh: $terminal not found" >&2; failed=$((failed + 1)); continue; }
    tools/heavy tools/headless-sway --renderer gles2 -- "$0" --inside "$out/$terminal" "$terminal" "$exe"
    failed=$((failed + $?))
  done
  echo "real-terminals.sh: $failed failed check(s); screenshots and logs in $out"
  exit $failed
fi

# ── Inside the private compositor ─────────────────────────────────────────────────────────
out=$2 terminal=$3 exe=$4
[[ -n ${WAYLAND_DISPLAY:-} && $XDG_RUNTIME_DIR == /tmp/sighl.* ]] || {
  echo "real-terminals.sh: run me through tools/headless-sway" >&2
  exit 2
}
rm -rf "$out"
home=$out/home
mkdir -p "$home/config/sighurt" "$home/config/rio" "$home/state" "$home/data" "$home/cache"
export XDG_CONFIG_HOME=$home/config XDG_STATE_HOME=$home/state XDG_DATA_HOME=$home/data
export XDG_CACHE_HOME=$home/cache
# sig's crash supervisor off: these tests signal and measure the pid they start (docs/rewrite/recover-2026-11-29.md)
# (the terminal, and tmux's server, inherit it from here)
export SIG_NO_RESTART=1
# Rio shows a welcome screen instead of the command when it has no configuration.
if [[ -f $HOME/.config/rio/config.toml ]]; then
  cp "$HOME/.config/rio/config.toml" "$home/config/rio/"
else
  echo 'confirm-before-quit = false' > "$home/config/rio/config.toml"
fi
# RIO_USE_CPU=1: Rio draws with its CPU renderer (`[renderer] use-cpu = true`), not Vulkan.
if [[ ${RIO_USE_CPU:-0} == 1 ]]; then
  chmod u+w "$home/config/rio/config.toml"
  if grep -q '^\[renderer\]' "$home/config/rio/config.toml"; then
    sed -i 's/^\[renderer\]$/[renderer]\nuse-cpu = true/' "$home/config/rio/config.toml"
  else
    printf '\n[renderer]\nuse-cpu = true\n' >> "$home/config/rio/config.toml"
  fi
fi
demo=0 tmuxed=0 paste=0
[[ $terminal == kitty-paste-wpe || $terminal == kitty-paste-servo ]] && paste=1
[[ $terminal == rio-tmux-sixel || $terminal == rio-tmux-kitty || $terminal == rio-sixel || $terminal == rio-kitty ]] && demo=1
[[ $terminal == rio-tmux-sixel || $terminal == rio-tmux-kitty ]] && tmuxed=1
if [[ $paste == 1 ]]; then
  # wl-paste (wl-clipboard) for the runtime, found in PATH's absolute directories; the terminal
  # and sig inherit WAYLAND_DISPLAY, the private compositor's, from this script.
  export PATH="$(nix-build "$repo/nix/nixpkgs.nix" -A wl-clipboard --no-out-link 2>/dev/null)/bin:$PATH"
  export RUST_LOG=${RUST_LOG:-sighurt_runtime=debug,sighurt_engine_wpe=debug,warn}
  mkdir -p "$out/files" "$out/guests"
  python3 -I "$repo/apps/sighurt-browser/tests/serve.py" "$repo/apps/sighurt-browser/tests/pages" \
    "$out/guests" "$out/port" "$out/server.log" &
  server_pid=$!
  for _ in $(seq 50); do [[ -s $out/port ]] && break; sleep 0.1; done
  port=$(cat "$out/port")
  # An input device that stays plugged in: wtype makes a new virtual keyboard per command, and
  # a terminal can lose the first key sent through one it has not bound yet.
  setpriv --pdeathsig TERM wtype -s 3600000 ' ' &
  keyboard=$!
  printf 'version = 1\n[routing.wpe]\nhosts = ["localhost"]\n[input]\nkeymap = "bindings"\n' \
    > "$home/config/sighurt/config.toml"
  if [[ $terminal == kitty-paste-wpe ]]; then url=http://localhost:$port/paste.html; else url=http://127.0.0.1:$port/paste.html; fi
elif [[ $demo == 1 ]]; then
  # The demo engine opens demo:// pages; example.com needs the network and Servo, this needs
  # neither. F2 is tab.next whatever the example keymap's keys are.
  graphics=
  [[ $terminal == rio-sixel ]] && graphics='[tui]\ngraphics = "sixel"\n'
  [[ $terminal == rio-tmux-kitty ]] && graphics='[tui]\ngraphics = "kitty"\n'
  printf 'version = 1\n[engines]\ndefault = "demo"\n[routing.demo]\nschemes = ["demo"]\n[input]\nkeymap = "bindings"\n[keys]\n"f2" = "tab.next"\n"f4" = "location.focus"\n"f5" = "page.reload"\n"f8" = "page.find"\n"q" = "browser.quit"\n'"$graphics" \
    > "$home/config/sighurt/config.toml"
  url="demo://pattern demo://animation demo://resize demo://pattern"
else
  printf 'version = 1\n' > "$home/config/sighurt/config.toml"
  url=https://example.com/
fi
sig=$(dirname "$out")/bin/sig
diag=$out/diag.json session=$home/state/sighurt/session.toml
pidfile=$out/sig.pid
failed=0
pass() { echo "PASS $terminal $1"; }
fail() { echo "FAIL $terminal $1: $2"; failed=$((failed + 1)); }

# The terminal runs this: the termios before and after sig, sig's status, then a line to see.
cat > "$out/run.sh" <<RUN
#!/usr/bin/env bash
stty -g > '$out/stty-before'
'$sig' --tui --diagnostics '$diag' $url &
echo \$! > '$pidfile'
wait \$!
echo \$? > '$out/status'
stty -g > '$out/stty-after'
echo SIG-EXITED-CLEANLY
sleep 60
RUN
chmod +x "$out/run.sh"
case $terminal in
  rio | rio-sixel | rio-kitty) "$exe" -e "$out/run.sh" > "$out/terminal.log" 2>&1 & ;;
  kitty) "$exe" --config NONE "$out/run.sh" > "$out/terminal.log" 2>&1 & ;;
  # kitty asks its user before it answers an OSC 52 read (read-clipboard-ask, its default),
  # which sig makes for the text of a paste (and WPE WebKit's own read): the prompt covers the
  # window and takes the keys. The paste checks answer it by allowing reads, as a user who
  # has set clipboard_control would.
  kitty-paste-wpe | kitty-paste-servo)
    "$exe" --config NONE -o 'clipboard_control=write-clipboard write-primary read-clipboard read-primary' \
      "$out/run.sh" > "$out/terminal.log" 2>&1 & ;;
  rio-tmux-sixel | rio-tmux-kitty)
    # A private tmux server: its own socket directory and name, never the user's server (TMUX
    # is unset, or tmux would nest in the one this script was started from). The user's
    # configuration is what they live with (mouse, status bar); the pane runs the script as
    # tmux's argv, not through the user's default shell (fish).
    unset TMUX
    export TMUX_TMPDIR=$out/tmux
    mkdir -p "$TMUX_TMPDIR"
    tmux_name=sigrt$$
    if [[ -f $HOME/.config/tmux/tmux.conf ]]; then
      cp "$HOME/.config/tmux/tmux.conf" "$out/tmux.conf"
    else
      printf 'set -g default-terminal tmux-256color\nset -g mouse on\n' > "$out/tmux.conf"
    fi
    chmod u+w "$out/tmux.conf"
    [[ $terminal == rio-tmux-kitty ]] && printf '\nset -g allow-passthrough all\n' >> "$out/tmux.conf"
    tmux_args=(-L "$tmux_name" -f "$out/tmux.conf")
    tmux() { command tmux "${tmux_args[@]}" "$@"; }
    # The tmux client runs on sixel-tap.py's pty: tap.log says what tmux sends Rio, read by read.
    "$exe" -e python3 -I "$repo/frontends/sighurt-tui/tests/sixel-tap.py" "$out/tap.log" \
      tmux "${tmux_args[@]}" new-session -s t -- bash "$out/run.sh" > "$out/terminal.log" 2>&1 &
    ;;
esac
term_pid=$!

# Whether process $1 catches SIGUSR1 (bit 9 of SigCgt in /proc/PID/status).
caught_usr1() {
  local mask
  mask=$(awk '/^SigCgt:/ {print $2}' "/proc/$1/status" 2>/dev/null) || return 1
  [[ -n $mask ]] && (( (16#$mask >> 9) & 1 ))
}
# Signals this run's sig, by the pid the shell recorded, for a fresh diagnostics report.
report() {
  local pid
  pid=$(cat "$pidfile" 2>/dev/null) || return 1
  # SIGUSR1's default action ends a process: until sig's main has installed its handler (the
  # bit for signal 10 in SigCgt), a report request would kill it.
  caught_usr1 "$pid" || return 1
  rm -f "$diag"
  kill -USR1 "$pid" 2>/dev/null || return 1
  for _ in $(seq 40); do
    [[ -s $diag ]] && python3 -I -c 'import json,sys; json.load(open(sys.argv[1]))' "$diag" \
      2>/dev/null && return 0
    sleep 0.05
  done
  return 1
}
# A field of the last report: a Python expression over `d`.
field() { python3 -I -c 'import json,sys; d=json.load(open(sys.argv[1])); print(eval(sys.argv[2]))' "$diag" "$1" 2>/dev/null; }
# Polls `cond` (a shell command) every half second for up to $1 seconds.
until_true() {
  local seconds=$1; shift
  for _ in $(seq $((seconds * 2))); do
    "$@" && return 0
    sleep 0.5
  done
  return 1
}
# Screenshot NAME (png, and ppm for the pixel check).
shot() { grim "$out/$1.png"; grim -t ppm "$out/$1.ppm"; }
# The share of the page rows (between 10 % and 90 % of the height) that isn't the terminal's
# background (the bottom-left corner's color), in percent.
covered() {
  python3 -I - "$out/$1.ppm" <<'PY'
import sys
data = open(sys.argv[1], 'rb').read()
fields, at = [], 0
while len(fields) < 4:
    while data[at:at+1].isspace(): at += 1
    if data[at:at+1] == b'#':
        while data[at:at+1] != b'\n': at += 1
        continue
    start = at
    while not data[at:at+1].isspace(): at += 1
    fields.append(data[start:at])
at += 1
w, h = int(fields[1]), int(fields[2])
px = data[at:]
def pixel(x, y):
    i = (y * w + x) * 3
    return px[i:i+3]
bg = pixel(2, h - 2)
total = other = 0
for y in range(h // 10, h * 9 // 10, 4):
    for x in range(0, w, 4):
        total += 1
        other += pixel(x, y) != bg
print(other * 100 // max(total, 1))
PY
}
loaded() { report && [[ $(field 'd["tabs"][d["active_tab"]-1]["loading"]') == False ]]; }
# The active tab's engine, once it is not loading and its view has put a frame on screen.
engine_is() {
  report && [[ $(field 'd["tabs"][d["active_tab"]-1]["loading"]') == False ]] &&
    [[ $(field 'd["tabs"][d["active_tab"]-1]["engine"]') == "$1" ]] &&
    [[ $(field "any(t['engine']=='$1' and t['shown'] and t['presented']>=1 for t in d['targets'])") == True ]]
}
# Non-background pixels in the middle band, where a centered line of text is drawn.
center_ink() {
  python3 -I - "$out/$1.ppm" <<'PY'
import sys
data = open(sys.argv[1], "rb").read()
fields, at = [], 0
while len(fields) < 4:
    while data[at:at+1].isspace(): at += 1
    if data[at:at+1] == b"#":
        while data[at:at+1] != b"\n": at += 1
        continue
    start = at
    while not data[at:at+1].isspace(): at += 1
    fields.append(data[start:at])
at += 1
w, h = int(fields[1]), int(fields[2])
px = data[at:]
def pixel(x, y):
    i = (y * w + x) * 3
    return px[i:i+3]
bg = pixel(2, h - 2)
other = 0
for y in range(h * 4 // 10, h * 6 // 10, 2):
    for x in range(0, w, 2):
        other += pixel(x, y) != bg
print(other)
PY
}
# Coloured pixels (the channels differ by more than 60: not the terminal's grays) in the page rows,
# then the sampled pixels there, as "COLOURED TOTAL". A blank page has none.
colourful() {
  python3 -I - "$out/$1.ppm" <<'PY'
import sys
data = open(sys.argv[1], "rb").read()
fields, at = [], 0
while len(fields) < 4:
    while data[at:at+1].isspace(): at += 1
    if data[at:at+1] == b"#":
        while data[at:at+1] != b"\n": at += 1
        continue
    start = at
    while not data[at:at+1].isspace(): at += 1
    fields.append(data[start:at])
at += 1
w, h = int(fields[1]), int(fields[2])
px = data[at:]
coloured = total = 0
for y in range(h // 10, h * 9 // 10):
    for x in range(w):
        i = (y * w + x) * 3
        total += 1
        coloured += max(px[i:i+3]) - min(px[i:i+3]) > 60
print(coloured, total)
PY
}
# Whether the last report says the terminal got images: the capabilities name the protocol ($1:
# a pattern for graphics=...) and sig encoded bytes of them.
graphics_encoded() {
  [[ $(field 'd["capabilities"]') =~ graphics=($1) ]] && [[ $(field 'd["counters"]["encoded_bytes"]') -gt 0 ]]
}
type_keys() { wtype -s 80 "$@"; }

# FLICKER_SHOTS screenshots of the page as fast as grim takes them, into $out/flicker. Prints
# "FLASHES SHOTS SECONDS": the shots whose page rows are at least half the terminal's own
# background (the top-left pixel, Rio's title bar), as blank rows are.
# With FLICKER_WHILE=PID it takes them while that process runs (at most 1500). Only the flashed
# shots are kept.
flicker() {
  local dir=$out/${flicker_dir:-flicker} start end i=0
  mkdir -p "$dir"
  start=$(date +%s.%N)
  while :; do
    i=$((i + 1))
    grim -t ppm "$dir/$(printf %04d $i).ppm"
    if [[ -n ${FLICKER_WHILE:-} ]]; then
      kill -0 "$FLICKER_WHILE" 2>/dev/null && (( i < 1500 )) || break
    else
      (( i < ${FLICKER_SHOTS:-200} )) || break
    fi
  done
  end=$(date +%s.%N)
  python3 -I - "$dir" "$start" "$end" <<'PY'
import os, sys
d, start, end = sys.argv[1], float(sys.argv[2]), float(sys.argv[3])
def share(path):
    data = open(path, 'rb').read()
    fields, at = [], 0
    while len(fields) < 4:
        while data[at:at+1].isspace(): at += 1
        if data[at:at+1] == b'#':
            while data[at:at+1] != b'\n': at += 1
            continue
        s = at
        while not data[at:at+1].isspace(): at += 1
        fields.append(data[s:at])
    at += 1
    w, h = int(fields[1]), int(fields[2])
    px = data[at:]
    bg = px[(2 * w + 2) * 3:(2 * w + 2) * 3 + 3]
    samples = [px[(y * w + x) * 3:(y * w + x) * 3 + 3]
               for y in range(h // 10, h * 9 // 10, 6) for x in range(0, w, 6)]
    return sum(p == bg for p in samples) * 100 // max(len(samples), 1)
flashes = []
names = sorted(n for n in os.listdir(d) if n.endswith('.ppm'))
for name in names:
    blank = share(os.path.join(d, name))
    if blank >= 50:
        flashes.append(f'{name}: {blank}% background')
    else:
        os.remove(os.path.join(d, name))
open(os.path.join(d, 'flashes.txt'), 'w').write('\n'.join(flashes) + '\n')
print(len(flashes), len(names), f'{end - start:.1f}')
PY
}
# F2 (tab.next) until the active tab is $1 (a new virtual keyboard can lose its first key).
goto_tab() {
  for _ in $(seq 20); do
    report && [[ $(field 'd["active_tab"]') == "$1" ]] && return 0
    wtype -k F2
    sleep 1
  done
  return 1
}
# F2 (tab.next) $STORM_RATE times a second for $STORM_SECONDS seconds, in one wtype.
storm() {
  local rate=${STORM_RATE:-30} seconds=${STORM_SECONDS:-25} args=()
  for _ in $(seq $((rate * seconds))); do args+=(-k F2 -s $((1000 / rate))); done
  wtype "${args[@]}"
}

# Sixels tmux sent (tap.log) from time $1 to $2: "SIXELS BYTES".
tapped() {
  awk -v from="$1" -v to="$2" '$1 >= from && $1 < to { n += $2; b += $3 } END { print n + 0, b + 0 }' "$out/tap.log"
}
# The most sixels tmux started within any 100 ms from time $1 to $2 (tap.log).
burst() {
  awk -v from="$1" -v to="$2" '
    $1 >= from && $1 < to && $2 > 0 { for (k = 0; k < $2; k++) t[n++] = $1 }
    END { for (i = 0; i < n; i++) { while (t[i] - t[j] > 0.1) j++; if (i - j + 1 > best) best = i - j + 1 }
          print best + 0 }' "$out/tap.log"
}
# Rio, or its log, says it died (a panicking Rio is a process while its core is dumped).
rio_gone() { ! kill -0 "$term_pid" 2>/dev/null || grep -q panicked "$out/terminal.log"; }

# ── paste ── (kitty-paste-wpe, kitty-paste-servo)
if [[ $paste == 1 ]]; then
  engine=${terminal#kitty-paste-}
  probe=$repo/apps/sighurt-browser/tests/probe.py
  sess() { # SECONDS EXPR: probe.py's verdict on the session file, until it holds
    local end=$((SECONDS + $1)) reply
    while :; do
      reply=$(python3 -I "$probe" session "$session" "$2" 2>&1)
      [[ $reply == 0* || $SECONDS -ge $end ]] && break
      sleep 0.25
    done
    echo "$reply"
  }
  verdict() { # NAME ANSWER
    if [[ $2 == 0* ]]; then pass "$1 (${2:2})"; else fail "$1" "${2:2}"; fi
  }
  said() { # NAME TYPE FILE: name|type|size|checksum, as the page computes it
    python3 -I -c 'import sys; d = open(sys.argv[3], "rb").read(); s = 0
for b in d: s = (s * 31 + b) & 0xffffffff
print(f"{sys.argv[1]}|{sys.argv[2]}|{len(d)}|{s}")' "$1" "$2" "$3"
  }
  python3 -I - "$out/files" <<'PY'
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
  picture=$(said image.png image/png "$out/files/shot.png")
  notes=$(said "notes 100%.txt" text/plain "$out/files/notes 100%.txt")
  shot_file=$(said shot.png image/png "$out/files/shot.png")
  uris="file://$out/files/shot.png"$'\r\n'"file://$out/files/notes%20100%25.txt"$'\r\n'
  sleep 3
  r=$(sess 60 "url(1).startswith('$url#') and seg(1)['engine']=='$engine', (seg(1)['engine'], url(1))")
  verdict "paste-open: paste.html opens in $engine in the terminal" "$r"
  report; echo "INFO $terminal capabilities '$(field 'd["capabilities"]')'"
  sleep 2
  shot 1-loaded
  wl-copy -t image/png < "$out/files/shot.png"
  sleep 0.5
  echo "INFO $terminal wl-paste types: $(wl-paste --list-types | tr '\n' ' ')"
  wtype -M ctrl v -m ctrl
  r=$(sess 15 "url(1).endswith('#files 1 $picture'), url(1).split('#')[1]")
  verdict "paste-picture: Ctrl+V gives the page the clipboard's picture as image.png" "$r"
  shot 2-picture
  printf '%s' "$uris" | wl-copy -t text/uri-list
  sleep 0.5
  echo "INFO $terminal wl-paste types: $(wl-paste --list-types | tr '\n' ' ')"
  sleep "${PASTE_GAP:-0}"
  wtype -M ctrl v -m ctrl
  r=$(sess 15 "url(1).endswith('#files 2 $shot_file $notes'), url(1).split('#')[1]")
  verdict "paste-files: Ctrl+V gives the page two copied files, named, typed and whole" "$r"
  wl-copy -n 'xyz'
  sleep 0.5
  wtype -k Tab
  sleep 0.5
  wtype -M ctrl v -m ctrl
  r=$(sess 15 "url(1).endswith('#field xyz'), url(1).split('#')[1]")
  verdict "paste-text: Ctrl+V with text pastes the text into the page's field" "$r"
  shot 3-text
  cp "$home/state/sighurt/tui.log" "$out/tui.log" 2>/dev/null
  [[ -s $pidfile ]] && kill "$(cat "$pidfile")" 2>/dev/null
  kill "$term_pid" "$server_pid" "$keyboard" 2>/dev/null
  wait 2>/dev/null
  exit $failed
fi

# ── demo pages ── (rio-tmux-sixel, rio-tmux-kitty, rio-sixel, rio-kitty)
if [[ $demo == 1 ]]; then
  sleep 3
  if until_true 40 loaded && sleep 3 && shot 1-pattern; then
    report
    # Which renderer Rio drew with: Vulkan maps the GPU driver's libraries, the CPU one none.
    gpu_libs=$(grep -cE 'libvulkan|libnvidia|libGLX|libEGL' "/proc/$term_pid/maps" 2>/dev/null)
    echo "INFO $terminal Rio maps ${gpu_libs:-?} GPU library segments (RIO_USE_CPU=${RIO_USE_CPU:-0})"
    read -r coloured total < <(colourful 1-pattern)
    caps=$(field 'd["capabilities"]') encoded=$(field 'd["counters"]["encoded_bytes"]')
    # The pattern fills the page area; half of the sampled rows' pixels is far under what it
    # paints and far over the rest (grays and the status line).
    if [[ $terminal == rio-tmux-kitty ]]; then
      if graphics_encoded kitty-tmux && [[ ${coloured:-0} -ge $((${total:-1} / 4)) ]]; then
        pass "kitty (graphics=kitty-tmux, $encoded bytes encoded, $coloured of $total page-row pixels coloured)"
      else
        fail kitty "capabilities '$caps', $encoded bytes encoded, $coloured of $total page-row pixels coloured (screenshot $out/1-pattern.png)"
      fi
    elif [[ $terminal != rio-tmux-sixel ]]; then
      echo "INFO $terminal capabilities '$caps', $encoded bytes encoded, $coloured of $total page-row pixels coloured"
    elif graphics_encoded sixel && [[ ${coloured:-0} -ge $((${total:-1} / 4)) ]]; then
      pass "sixel (graphics=sixel, $encoded bytes encoded, $coloured of $total page-row pixels coloured)"
    else
      fail sixel "capabilities '$caps', $encoded bytes encoded, $coloured of $total page-row pixels coloured (screenshot $out/1-pattern.png)"
    fi
    # ── idle ── the pattern, still.
    sleep 2
    report
    encoded_before=$(field 'd["counters"]["encoded_bytes"]')
    idle_from=$(date +%s.%N)
    read -r flashes shots seconds < <(FLICKER_SHOTS=100 flicker_dir=idle flicker)
    sleep $(python3 -I -c "import time,sys; print(max(0, 3 - (time.time() - float(sys.argv[1]))))" "$idle_from")
    idle_to=$(date +%s.%N)
    report
    encoded=$(( $(field 'd["counters"]["encoded_bytes"]') - ${encoded_before:-0} ))
    sent=n/a
    [[ $tmuxed == 1 ]] && read -r sent _ < <(tapped "$idle_from" "$idle_to")
    if [[ $encoded == 0 && ${flashes:-1} == 0 && $sent =~ ^(0|n/a)$ ]]; then
      pass "idle (0 bytes encoded, $sent sixels from tmux, 0 of $shots screenshots flashed)"
    else
      fail idle "$encoded bytes encoded, $sent sixels from tmux, $flashes of $shots screenshots flashed"
    fi
    # ── still ── on the pattern (tab 1): what a user does to a page, and nothing may blank it.
    # tmux's output (tap.log) may not write a cell on the page rows meanwhile; the screenshots
    # taken the while may not show the page rows as the terminal's background.
    activities() {
      sleep 0.5
      wtype -s 60 j j j k k k a b c; sleep 0.7
      for _ in 1 2 3; do wtype -k F5; sleep 0.8; done
      wtype -k F4; sleep 0.5; wtype -s 60 d e m o; sleep 0.5; wtype -k Escape; sleep 0.7
      wtype -k F8; sleep 0.5; wtype -s 60 a n i; sleep 0.5; wtype -k Escape; sleep 0.7
      for _ in 1 2 3 4; do wtype -k F2; sleep 0.6; done
      wtype -k F4; sleep 0.4; wtype ':chrome.nothing' -k Return; sleep 1
      wtype -k F4; sleep 0.4; wtype 'demo://resize' -k Return; sleep 1.5
    }
    goto_tab 1 > /dev/null
    sleep 1
    still_from=$(date +%s.%N)
    activities &
    acting=$!
    read -r flashes shots seconds < <(FLICKER_WHILE=$acting flicker_dir=still flicker)
    wait "$acting"
    still_to=$(date +%s.%N)
    written=n/a
    if [[ $tmuxed == 1 ]]; then
      pane_rows=$(tmux display -p -t t '#{pane_height}')
      # The page rows are the pane's rows 2 to height - 1; the pane is at the top of the window.
      written=$(awk -v from="$still_from" -v to="$still_to" -v last="$((pane_rows - 1))" '
        $1 >= from && $1 < to && $4 != "-" {
          n = split($4, rows, ",")
          for (i = 1; i <= n; i++) if (rows[i] == "*" || (rows[i] >= 2 && rows[i] <= last)) hit++
        } END { print hit + 0 }' "$out/tap.log")
    fi
    report
    # The sixels tmux sent meanwhile come one by one (sig's own frames), unless it drew the
    # pane's stored ones again: then all at once.
    resent=n/a few=1
    if [[ $terminal == rio-tmux-sixel ]]; then
      resent=$(burst "$still_from" "$still_to")
      [[ ${resent:-99} -le 6 ]] || few=0
    fi
    # Through tmux, kitty's picture is placeholder cells: tmux writing them again is not a
    # blank (counted, not failed); only the screenshots decide.
    if [[ ${flashes:-1} == 0 && $few == 1 && ( $written =~ ^(0|n/a)$ || $terminal == rio-tmux-kitty ) ]]; then
      pass "still (typing, reloads, the address line, find, tab switches, a notice, a navigation: 0 of $shots screenshots in ${seconds}s flashed, page-row writes from tmux: $written, sixels from tmux within 100 ms: $resent)"
    else
      fail still "$flashes of $shots screenshots in ${seconds}s flashed ($out/still), page-row writes from tmux: $written, sixels from tmux within 100 ms: $resent, at most 6 ($out/tap.log)"
    fi
    # ── flicker ── tab 2, the animation.
    goto_tab 2 || fail flicker "F2 did not switch to tab 2"
    sleep 3
    shot 2-animation
    flicker_max=${FLICKER_MAX:-0}
    read -r flashes shots seconds < <(flicker)
    if [[ ${shots:-0} -ge 60 && ${flashes:-1} -le $flicker_max ]]; then
      pass "flicker ($flashes of $shots screenshots in ${seconds}s without the page, at most $flicker_max)"
    else
      fail flicker "$flashes of $shots screenshots in ${seconds}s without the page ($out/flicker/flashes.txt)"
    fi
    # ── tabstorm ── (STORM_SECONDS=0 leaves it out)
    if [[ ${STORM_SECONDS:-25} == 0 ]]; then
      echo "SKIP $terminal tabstorm (STORM_SECONDS=0)"
    else
    report
    keys_before=$(field 'd["counters"]["input_events"]')
    storm_started=$(date +%s)
    storm
    sleep 3
    shot 3-after-storm
    shown=$(python3 -I - "$out/3-after-storm.ppm" <<'PY'
import sys
data = open(sys.argv[1], 'rb').read()
fields, at = [], 0
while len(fields) < 4:
    while data[at:at+1].isspace(): at += 1
    if data[at:at+1] == b'#':
        while data[at:at+1] != b'\n': at += 1
        continue
    s = at
    while not data[at:at+1].isspace(): at += 1
    fields.append(data[s:at])
at += 1
w, h = int(fields[1]), int(fields[2])
px = data[at:]
bg = px[(2 * w + 2) * 3:(2 * w + 2) * 3 + 3]
samples = [px[(y * w + x) * 3:(y * w + x) * 3 + 3] for y in range(h // 10, h * 9 // 10, 6) for x in range(0, w, 6)]
print(100 - sum(p == bg for p in samples) * 100 // len(samples))
PY
)
    # A panicking Rio is still a process while its core is dumped: its log says.
    if rio_gone; then
      fail tabstorm "Rio is gone after $(( $(date +%s) - storm_started ))s of tab switches ($out/terminal.log)"
    elif ! report; then
      fail tabstorm "sig does not answer after the tab switches"
    else
      frames=$(field 'd["counters"]["page_frames_presented"]') encoded=$(field 'd["counters"]["encoded_bytes"]')
      keys=$(( $(field 'd["counters"]["input_events"]') - ${keys_before:-0} ))
      if [[ $keys -lt $(( ${STORM_RATE:-30} * ${STORM_SECONDS:-25} / 2 )) ]]; then
        fail tabstorm "sig took only $keys input events of $(( ${STORM_RATE:-30} * ${STORM_SECONDS:-25} )) F2 presses"
      elif [[ ${shown:-0} -ge 50 ]]; then
        pass "tabstorm (Rio and sig alive after ${STORM_RATE:-30}/s for ${STORM_SECONDS:-25}s; $keys input events, $frames frames presented, $encoded bytes encoded, $shown % of the page rows drawn)"
      else
        fail tabstorm "the page did not show again (${shown:-0} % of the page rows drawn, $out/3-after-storm.png)"
      fi
    fi
    fi
    # ── redraw ── (rio-tmux-sixel) tmux sends its stored sixels again on each pane redraw.
    # Last: Rio 0.5.28 does not live through it.
    if [[ $tmuxed == 1 && ${REDRAWS:-20} != 0 ]] && ! rio_gone; then
      goto_tab "${REDRAW_TAB:-1}" > /dev/null
      sleep 3
      extra=$(tmux new-window -d -t t -P -F '#{window_id}')
      : > "$out/redraws.txt"
      worst=0 died=
      for i in $(seq "${REDRAWS:-20}"); do
        tmux next-window -t t
        sleep 0.4
        mark=$(date +%s.%N)
        how=window
        if (( i % 5 == 0 )); then
          how=refresh
          tmux refresh-client -t "$(tmux list-clients -F '#{client_name}' | head -1)"
        fi
        tmux next-window -t t
        sleep 1.5
        # The redraw's burst: what tmux sent in the first 300 ms.
        read -r n bytes < <(tapped "$mark" "$(python3 -I -c "import sys; print(f'{float(sys.argv[1]) + 0.3:.3f}')" "$mark")")
        read -r all _ < <(tapped "$mark" "$(date +%s.%N)")
        echo "$i $how: $n sixels ($bytes bytes) in the first 0.3 s, $all in 1.5 s" >> "$out/redraws.txt"
        (( n > worst )) && worst=$n
        rio_gone && { died="after redraw $i"; break; }
      done
      if [[ -z $died ]]; then
        for size in 1200x760 1280x800; do
          mark=$(date +%s.%N)
          swaymsg output HEADLESS-1 resolution "$size" > /dev/null
          sleep 2
          read -r n bytes < <(tapped "$mark" "$(date +%s.%N)")
          echo "resize $size: $n sixels, $bytes bytes" >> "$out/redraws.txt"
          rio_gone && { died="after the resize to $size"; break; }
        done
      fi
      shot 2b-after-redraws
      # sig's part: what tmux holds for it. Rio 0.5.28 also dies on these redraws with one
      # still sixel that `cat` wrote, without sig (decision 133): that is its own line.
      if (( worst > ${REDRAW_MAX:-21} )); then
        fail redraw "a redraw sent $worst sixels in its first 300 ms, more than ${REDRAW_MAX:-21} ($out/redraws.txt)"
      else
        pass "redraw (at most $worst sixels in a redraw's first 300 ms; $out/redraws.txt)"
      fi
      if [[ -n $died ]]; then
        fail rio-redraw "Rio died $died ($out/redraws.txt, $out/terminal.log)"
      else
        pass "rio-redraw (Rio alive after ${REDRAWS:-20} redraws and 2 resizes)"
      fi
      sed 's/^/  /' "$out/redraws.txt"
      tmux kill-window -t "$extra" 2>/dev/null
    fi
  else
    shot 1-pattern
    fail sixel "demo://pattern did not finish loading (or sig is not running; does sig have engine-demo?)"
  fi
  [[ $tmuxed == 1 ]] && tmux capture-pane -p -t t > "$out/capture.txt" 2>&1
  [[ $tmuxed == 1 ]] && tmux kill-server 2>/dev/null
  cp "$home/state/sighurt/tui.log" "$out/tui.log" 2>/dev/null
  [[ -s $pidfile ]] && kill "$(cat "$pidfile")" 2>/dev/null
  kill "$term_pid" 2>/dev/null
  wait 2>/dev/null
  exit $failed
fi

# ── render ──
sleep 2
if until_true 40 loaded && sleep 2 && shot 1-example; then
  frames=$(field 'd["counters"]["page_frames_presented"]')
  share=$(covered 1-example)
  if [[ ${frames:-0} -ge 1 && ${share:-0} -ge 50 ]] && graphics_encoded 'kitty|sixel'; then
    pass "render ($frames frames, $share % of the page rows drawn, $(field 'd["capabilities"]' | grep -o 'graphics=[a-z]*'), $(field 'd["counters"]["encoded_bytes"]') bytes encoded)"
  else
    fail render "$frames frames, $share % of the page rows drawn, capabilities '$(field 'd["capabilities"]')', $(field 'd["counters"]["encoded_bytes"]') bytes encoded"
  fi
else
  fail render "example.com did not finish loading (or sig is not running)"
  shot 1-example
fi

# ── engine ── page focus, before the address line is opened.
wtype -s 40 -k e
if until_true 45 engine_is wpe; then
  sleep 1
  shot 1b-wpe
  wtype -s 40 -k e
  if until_true 45 engine_is servo; then
    sleep 1
    shot 1c-servo
    pass "engine (wpe, then servo)"
  else
    shot 1c-servo
    fail engine "did not return to servo (engine $(field 'd["tabs"][d["active_tab"]-1]["engine"]'))"
  fi
else
  shot 1b-wpe
  fail engine "did not switch to wpe (engine $(field 'd["tabs"][d["active_tab"]-1]["engine"]'))"
fi

# ── navigate ── `o` and the rest in one burst, as fast as a paste of keys.
# wtype rejects -s 0. 20 ms is still one burst, and slow enough that press and release both arrive.
wtype -s 20 o 'https://example.org/' -k Return
if until_true 30 grep -q 'https://example.org/' "$session" && until_true 20 loaded; then
  sleep 1
  shot 2-navigated
  pass "navigate (the session names https://example.org/)"
else
  shot 2-navigated
  fail navigate "the session file never named https://example.org/"
fi

# ── newtab ──
type_keys t
sleep 1
shot 3-newtab
ink=$(center_ink 3-newtab)
if report && [[ $(field 'len(d["tabs"])') == 2 && $(field 'd["active_tab"]') == 2 && ${ink:-0} -ge 30 ]]; then
  pass "newtab (2 tabs, the second active, $ink center pixels drawn)"
else
  fail newtab "tabs $(field 'len(d["tabs"])'), active $(field 'd["active_tab"]'), $ink center pixels"
fi

# ── switch ── `t` left the address line open: Escape gives the keyboard back to the tabs.
type_keys -k Escape
# The physical chord, as Rio and kitty send Shift+J: codepoint j, the shift bit, text "j".
wtype -s 40 -M shift -p j -s 40 -P j -m shift
sleep 1
report && first=$(field 'd["active_tab"]')
shot 4-next
wtype -s 40 -M shift -p k -s 40 -P k -m shift
sleep 1
report && second=$(field 'd["active_tab"]')
if [[ ${first:-} == 1 && ${second:-} == 2 ]]; then
  pass "switch (J: tab $first, K: tab $second)"
else
  fail switch "J: tab ${first:-?}, K: tab ${second:-?}"
fi

# ── error ──
type_keys o https://nonexistent.invalid/ -k Return
if until_true 30 grep -q 'nonexistent.invalid' "$session" && until_true 20 loaded; then
  sleep 1
  shot 5-error
  ink=$(center_ink 5-error)
  title=$(grep -A3 'nonexistent.invalid' "$session" | grep -o 'title = .*' | head -1)
  if [[ ${ink:-0} -ge 30 ]]; then
    pass "error (${title:-no title}, $ink center pixels drawn)"
  else
    fail error "${title:-no title}, only $ink center pixels drawn"
  fi
else
  shot 5-error
  fail error "the session file never named https://nonexistent.invalid/"
fi

# ── quit ──
type_keys q
if until_true 20 test -s "$out/status"; then
  sleep 1
  shot 6-quit
  status=$(cat "$out/status")
  if [[ $status == 0 ]] && cmp -s "$out/stty-before" "$out/stty-after" &&
    [[ $(covered 6-quit) -lt 10 ]]; then
    pass "quit (status 0, termios restored, the shell's screen is back)"
  else
    fail quit "status $status, stty $(cmp -s "$out/stty-before" "$out/stty-after" && echo same || echo differs), $(covered 6-quit) % of the page rows drawn"
  fi
else
  shot 6-quit
  fail quit "sig did not exit"
fi

cp "$home/state/sighurt/tui.log" "$out/tui.log" 2>/dev/null
cp "$session" "$out/session.toml" 2>/dev/null
if [[ -s $pidfile ]]; then
  kill "$(cat "$pidfile")" 2>/dev/null || true
fi
kill "$term_pid" 2>/dev/null
wait 2>/dev/null
exit $failed
