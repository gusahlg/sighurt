# Sighurt

Sighurt (`sig`) is a small, configurable browser for Linux. It is one binary with two frontends:
a window on Wayland, and the terminal it is started in, where it shows pages as kitty graphics or
as reflowed text. Its content engines are compiled into `sig` and run in its process (there is
no IPC); the browser chrome around them is drawn separately, on the CPU. Three engines come with
a default build:

- **Servo** renders the web: HTML, CSS and JavaScript with [Servo](https://servo.org) 0.7. It is
  the default engine, and the long-term one.
- **WPE WebKit** ([wpewebkit.org](https://wpewebkit.org)) is there for compatibility in the short
  term: it opens only the sites your configuration gives it and the pages you open in it yourself.
- **The Wasm engine** runs `.wasm` apps (Rust compiled to `wasm32-unknown-unknown`) under
  Wasmtime, with no WASI. It speaks Oxide's app ABI, so Oxide apps run unchanged.

The demo engine exists to test the host and the chrome without a real engine. Three more are
compiled in only when you ask ([below](#choosing-what-is-compiled-in)): **CEF** (Chromium, through
the Chromium Embedded Framework 150.0.22), **Ladybird** (LibWeb) and **NetSurf** 3.11. NetSurf's
crate is GPL-2.0-only, so a `sig` you build with it is for your own use and must not be
distributed.

```text
 sig (sighurt-browser): arguments, process-wide setup, the choice of frontend
  ├── sighurt-gui       the Wayland frontend: the event loop, the chrome's surfaces
  │    ├── sighurt-ui        the chrome: tabs, address and command line, drawn as scenes
  │    ├── sighurt-render    scenes, text, and the renderers that draw them: the CPU's,
  │    │                     wgpu's on Vulkan (sighurt-render-wgpu), and ash's
  │    │                     (sighurt-render-vulkan, opt-in)
  │    └── sighurt-wayland   the window and its surfaces, input, scaling, frame scheduling
  ├── sighurt-tui       the terminal frontend: terminal I/O, the chrome as text, pages as
  │                     kitty graphics or reflowed text, `sig --dump`
  ├── sighurt-runtime   configuration and session files, the engine registry, effects, services
  ├── sighurt-core      tabs, commands, the key engine, routing, history across engines, permissions
  └── engines           servo · wpe · wasm · demo, and cef · ladybird · netsurf when enabled

 In the GUI, one Wayland window: the chrome's surfaces and one page surface per engine view, which the
 desktop compositor puts together. Servo presents with OpenGL straight into its page surface,
 WPE WebKit attaches its DMA-BUFs to it, the Wasm engine paints into shared memory. Servo, WPE
 and Wasm show a page without a routine CPU readback (WPE copies once a frame only where the
 compositor has no DMA-BUF support, and says so). CEF paints Chromium's windowless OnPaint frames
 on the CPU, with headless ozone and SwiftShader, so it opens no display connection. Ladybird copies one frame into shared
 memory. NetSurf paints on the CPU into the same shared memory. In the terminal the engines paint
 into CPU frames, which the frontend encodes as kitty graphics, or it shows the page's text.
 Text mode and `sig --dump` need an engine that gives the page's text; CEF, Ladybird and NetSurf
 do not.
```

The core is ordinary Rust (`update(state, event) -> effects`) with no I/O; engines report facts as
events and never change browser state. Keys, the chrome, the engines' routing and settings are
all configuration. The keys, modes and actions are a configuration in Rust that you can edit, and
the chrome is a small trait you can implement yourself
([below](#writing-your-own-experience-or-chrome)).

This is the `rewrite` branch. The design is
[`sighurt-rewrite-plan.md`](./sighurt-rewrite-plan.md); what has been built, tested and decided
is in [`docs/rewrite/STATUS.md`](./docs/rewrite/STATUS.md). The browser before the rewrite (GPUI
chrome, engines as separate processes) is at the git tag `gpui-baseline`.

## Build and run

You need Linux, Rust 1.98 or newer, and the
native libraries Servo, WPE WebKit and the Wasm engine link. On NixOS, `nix-shell` (see
[`shell.nix`](./shell.nix)) provides the libraries, from the nixpkgs revision pinned in
[`nix/nixpkgs.nix`](./nix/nixpkgs.nix); it brings no Rust. The first build compiles Servo, which
takes a long time and a lot of memory. The window needs a Wayland compositor (there is no X11
support); the terminal frontend needs none ([below](#in-the-terminal)).

```bash
nix-shell                                        # NixOS
cargo build -p sighurt-browser                   # sig with Servo, WPE WebKit, the Wasm engine, both frontends
target/debug/sig https://example.com/            # in a terminal: in it; otherwise: a window
target/debug/sig --help
```

```text
Usage: sig [OPTIONS] [URL|PATH ...]

Opens each URL or file in its own tab, or the home page when none is given. In a terminal
(stdout is one and TERM isn't dumb) sig runs in it, showing pages as kitty graphics; otherwise
it opens a Wayland window.

Options:
      --check-config       Print the experience compiled into sig (the file SIGHURT_EXPERIENCE
                           named when sig was built) and every problem of it and of the
                           configuration file, and exit: 1 when there is one
      --default-config     Print the built-in configuration and exit
      --dump URL           Print URL's page as reflowed text with numbered links on stdout and
                           exit, with no terminal or window (needs an engine that gives page
                           text: Servo, WPE WebKit or the demo engine); exit code 2 on a timeout
      --width N            With --dump, wrap to N columns (default 80)
      --timeout SECS       With --dump, give up after SECS seconds (default 30)
      --diagnostics FILE   Write the diagnostics to FILE as JSON at exit and on SIGUSR1
      --engine ENGINE      The engine this run starts with, overriding [engines] default
      --tab                Hand the addresses to the sig that is already running, which opens
                           them as tabs (no address: one new tab), and exit; when none is
                           running, or --engine is given, start a sig as without --tab. For
                           desktop entries: Exec=sig --tab %U. Not with --dump or --check-config
      --gui                Open a Wayland window, even from a terminal
      --tui                Run in the terminal on stdout. Its log, and anything else written
                           to stderr, goes to $XDG_STATE_HOME/sighurt/tui.log
                           (~/.local/state/sighurt/tui.log); the directory is created
      --no-restart         Don't start sig again after a crash (no supervisor process)
  -h, --help               Print this help and exit
  -V, --version            Print the version and exit

Environment:
  SIG_DIAG=1      Print a diagnostics line for every page frame and chrome paint on stderr
  SIG_AUDIT_GL=1  Count Servo's GL reads of page pixels too (times every GL call; for tests)
  RUST_LOG        Log filter, such as RUST_LOG=debug
  SIG_NO_RESTART  Set (to anything): as --no-restart

Signals: SIGUSR1 prints the diagnostics on stderr; SIGTERM, SIGINT and SIGHUP quit, saving the
tabs.

After a crash (SIGSEGV, SIGABRT, ...) sig starts again with its tabs restored and records the
crash in $XDG_STATE_HOME/sighurt/crashes.log; the third crash within a minute ends it. The process
the shell started supervises the browser and passes signals on to it (not on Windows).
```

An argument that names an existing file becomes a `file:` URL; anything else is read as the
address line reads it: `example.com` opens `https://example.com/`, and text that isn't an address
is a search. `sig` restores the tabs it had when it last quit, beside the ones you give it.

### Choosing what is compiled in

Cargo features of `sighurt-browser` decide which engines and chromes `sig` has; the
configuration decides which of them are used. The keys are not a feature: they are the
configuration in Rust that `sig` is built with ([below](#writing-your-own-experience-or-chrome)).

| Feature | Default | What it adds |
|---|---|---|
| `frontend-gui` | yes | the Wayland window (`--gui`), and with it sighurt-wayland, sighurt-ui and the renderers; the chrome and renderer features turn it on |
| `frontend-tui` | yes | the terminal frontend (`--tui`, `--dump`) |
| `engine-servo` | yes | Servo, the engine `servo` |
| `engine-wasm` | yes | the Wasm engine, `wasm` |
| `engine-wpe` | yes | WPE WebKit, `wpe` (needs the WPE prefix below) |
| `engine-demo` | no | the demo engine, `demo` |
| `engine-cef` | no | Chromium through CEF 150.0.22, the engine `cef` (needs the CEF prefix below to run) |
| `engine-ladybird` | no | Ladybird (LibWeb), the engine `ladybird` (needs the shim below) |
| `engine-netsurf` | no | NetSurf 3.11, the engine `netsurf` (GPL-2.0-only; your own use; never a default) |
| `chrome-line` | no | the line chrome, `[ui] chrome = "line"` |
| `render-wgpu` | yes | the chrome drawn on the GPU by wgpu (Vulkan), `[ui] renderer = "wgpu"` |
| `render-vulkan` | no | the chrome drawn on the GPU by Vulkan directly (ash), `[ui] renderer = "vulkan"` |

```bash
cargo build -p sighurt-browser --features chrome-line                     # the default engines, plus the line chrome
cargo build -p sighurt-browser --no-default-features --features frontend-gui,frontend-tui,engine-servo,engine-wasm   # no WPE
cargo build -p sighurt-browser --no-default-features --features frontend-gui,engine-demo                # no Servo
cargo build -p sighurt-browser --no-default-features --features frontend-gui,engine-cef,engine-demo
cargo build -p sighurt-browser --no-default-features --features frontend-gui,engine-ladybird,engine-demo
cargo build -p sighurt-browser --no-default-features --features frontend-gui,engine-netsurf,engine-demo,frontend-tui
cargo build -p sighurt-browser --no-default-features --features frontend-tui,engine-wasm,engine-demo   # the terminal only: no Sighurt Wayland crate
```

Since 1.1.0 the window is a feature of its own, `frontend-gui`, and a build with
`--no-default-features` names it, as the lines above do. The 1.0 recipe for a window with the
demo engine, `--no-default-features --features engine-demo`, now builds a `sig` with no
frontend, which says so and exits: add `frontend-gui` (or `frontend-tui`). `chrome-line`,
`render-wgpu` and `render-vulkan` turn `frontend-gui` on. The default build is unchanged. A
terminal-only `sig` links none of Sighurt's Wayland crates (sighurt-wayland, sighurt-gui,
sighurt-ui, the renderers) with the demo engine; the Wasm engine's file picker still links
`wayland-client` on Linux, and Servo's adapter depends on sighurt-wayland, so a terminal-only
`sig` with `engine-servo` links it.

The terminal-only `sig` runs on macOS and on Windows too, tested on GitHub's runners, with the
demo and Wasm engines: on macOS with FFmpeg 7 from Homebrew, and with the programs of
`sig://terminal` and `sig://config`; on Windows in the console in VT mode (Windows 10 1809 or
later, or Windows Terminal), without video in the Wasm engine and without the terminal pages'
programs. Build it there with `cargo build -p sighurt-browser --no-default-features --features
frontend-tui,engine-demo,engine-wasm` (sig's own pages are built for the
`wasm32-unknown-unknown` target, which rustup adds). Neither has the window, Servo, WPE WebKit, CEF, Ladybird
or NetSurf. What runs where, what was tested and what a port still needs is in
[docs/rewrite/PORTING.md](docs/rewrite/PORTING.md).

`engine-cef`, `engine-ladybird` and `engine-netsurf` are in no default feature set. A table for
one of them in a build that lacks it is a notice, and `sig` goes on. None of the three has the
`semantics` capability, so text mode and `sig --dump` do not use them.

The `standard` chrome is in every build. A build without
`frontend-tui` has no terminal frontend: `--tui` and `--dump` are errors there.

### In the terminal

`sig` runs in the terminal it is started in when stdout is a terminal and `TERM` isn't `dumb`,
and opens a window otherwise; `--gui` and `--tui` override that, and `--tui` without a terminal
is an error. With no `WAYLAND_DISPLAY` and no terminal, `sig` suggests `--tui`. The terminal
shows the browser's chrome as two lines of text (the tab's place, address, engine and mode on
top; status and notices below) and the page between them in one of two modes:

- **Graphics**: the page's pixels as kitty graphics, up to `[tui] fps` frames a second (10 by
  default), in a terminal that speaks the kitty graphics protocol (kitty, Rio, ghostty,
  WezTerm), or as sixel, the page's own frames at most 5 a second, where the terminal has
  sixel but not kitty graphics: inside tmux 3.4 or later, foot, xterm with sixel. For a second
  after each key, mouse event or paste the page gets (not typing in the address line), and
  after a tab switch, frames come at `[tui] input-fps` (30 by default, never slower than
  `fps`) with either protocol, so typing and scrolling are not held to the page's pace.
  Inside tmux, with `[tui] graphics = "kitty"` and `set -g allow-passthrough all` in
  tmux.conf, a terminal with kitty graphics and Unicode placeholders (kitty, Rio, ghostty)
  gets kitty images through tmux's passthrough instead of sixel, which tmux does not decode
  and encode again. Each frame is one passthrough, so `sig`s in several panes don't mix their
  uploads, except for a frame over about 1 MiB (tmux's `input-buffer-size`), which is split.
  A terminal that attaches to the session gets the picture again when tmux reports the focus
  change; one that attaches while another stays attached waits for the page to draw again or
  `chrome.refresh`. A page a
  tab switch shows counts against that rate too, so holding the tab-switch key never floods
  the terminal with images.
  Each frame goes over the one before, and a new page's first frame over the old page, so the
  page is not blanked while you type, scroll, reload or follow a link.
- **Text**: the page's content reflowed into terminal lines, with links and controls you can
  move to and activate. It works in any terminal, and is the mode `auto` picks where the
  terminal can't show images. It needs an engine with the `semantics` capability: Servo, WPE
  WebKit and the demo engine have it. The Wasm engine, CEF, Ladybird and NetSurf show a message
  saying they have no page text. CEF's graphics in the terminal need no display. `m` switches
  mode.

`[tui] mode = "auto"` (the default), `"text"` or `"graphics"` chooses the start; the `[tui]`
table of the [built-in configuration](crates/sighurt-core/src/default-config.toml) also has
`graphics` (`auto`, `kitty`, `sixel`, `none`), `fps`, `input-fps`, `mouse` and `default-keys` (which does
nothing since 0.10: the terminal's default keys are the example configuration's). The mouse
clicks and scrolls the page (in text mode the wheel scrolls three lines and a click activates
the link or control under it). Logs, and anything else written to stderr, go to
`$XDG_STATE_HOME/sighurt/tui.log` (`~/.local/state/sighurt/tui.log`). The terminal is restored
on every way out.

**Rio 0.5.28 and images.** Rio's Vulkan renderer can lose its GPU device, and Rio then exits
(taking what runs in it along), when an image it shows is erased or redrawn: inside tmux that
happens when tmux redraws the pane (switching windows, a resize), with any program's sixel, not
only `sig`'s. `sig` spaces its images out and keeps each up for a quarter of a second so that
its own tab switches don't cause it, but it cannot stop tmux's redraws. Until Rio fixes it,
Rio's CPU renderer avoids the crash (measured, decision 133) — in `~/.config/rio/config.toml`:

```toml
[renderer]
use-cpu = true
```

The terminal's keys are the [default keys](#keys), the same as the window's, with three more of
its own: `ctrl-c` quits (only while the page has the keyboard in NORMAL; in the address line it
copies, in INSERT it goes to the page),
`m` switches between text and graphics, and `ctrl-l` draws the page again.

In text mode `Tab` and `Shift-Tab` move between links and controls and `Enter` activates one
(a text field opens a one-line editor, in INSERT mode only, since NORMAL types nothing into the
page; a list a chooser, in both; `Escape` cancels). `Enter` in the
editor sets the field, and submits its form where a browser would (a form with a button, or
with that one field); otherwise activate the form's button. The terminal's other
chrome commands are `chrome.text-mode` and `chrome.graphics-mode`. Terminals that speak the kitty
keyboard protocol send every key faithfully; in others, `code:` (physical key) bindings never
match.

`sig --dump URL` prints a page as text and exits, with no terminal or window: the reflowed
page, then its links numbered. `--width N` wraps at N columns, `--timeout SECS` gives up (exit
code 2); a page that fails to load exits 1. The engine is `--engine`, else the one the routing
names (Servo by default), as in the terminal. CEF, Ladybird and NetSurf have no page text, so
`--dump` does not use them.

```bash
target/debug/sig --dump --width 100 https://example.com/ | less
```

### WPE WebKit

WPE WebKit 2.52 is built from source into a prefix of its own, which `shell.nix` finds when it
exists ([`docs/rewrite/WPE.md`](./docs/rewrite/WPE.md) has the details). Without it, building
`sig` with its default features stops with a message that says what to do:

```bash
nix/build-wpewebkit.sh                  # build it (about 1.5 hours), or
nix/build-wpewebkit.sh --pull HOST      # copy it from a machine that has it
```

Run `sig` inside `nix-shell`: it sets the library path and WebKit's `GIO_EXTRA_MODULES` (TLS for
`https:`) and `GST_PLUGIN_SYSTEM_PATH_1_0` (media); `sig` warns when the last two are missing.

On a machine with an NVIDIA card `sig` has WebKit paint its tiles on the CPU
(`WEBKIT_SKIA_ENABLE_CPU_RENDERING=1`): painted on the GPU they come out black when the card's
memory is nearly full (a language model beside the browser is enough), and stay black until
the page is scrolled. It costs about a third more CPU in WebKit's process while a page scrolls,
at the same frame rate. `WEBKIT_SKIA_ENABLE_CPU_RENDERING=0` in `sig`'s environment keeps GPU
tiles.

### CEF (Chromium)

CEF 150.0.22 is Chromium, opt-in, the engine name `cef`. `libcef.so` is opened with `dlopen`
from the prefix [`nix/build-cef.sh`](nix/build-cef.sh) installs at
`/data/sig-builds/deps/cef-150.0.22` (`SIGHURT_CEF_PREFIX`, [`nix/cef.nix`](nix/cef.nix)).
Chromium's renderer, GPU and network processes are the helper `sig-cef-helper`. CEF's own UI
thread runs the browser-process loop (`multi_threaded_message_loop`); frames are Chromium's
windowless OnPaint buffers, copied on the CPU. Chromium runs with headless ozone and
SwiftShader: it opens no display connection, in the window or the terminal, and renders nothing
on the GPU. It has no page text, so text mode and `sig --dump` do not use
it. It also has no find-in-page, accessibility tree or site-data controls, and the build has no
proprietary codecs.

```bash
nix/build-cef.sh
cargo build -p sighurt-browser --no-default-features --features frontend-gui,engine-cef,engine-demo
```

The crate is `AGPL-3.0-or-later`. CEF and Chromium are BSD; the notices are in
[`engines/sighurt-engine-cef/README.md`](engines/sighurt-engine-cef/README.md). Details:
[`docs/rewrite/CEF.md`](docs/rewrite/CEF.md).

### Ladybird

Ladybird is the pinned nixpkgs LibWeb, with one patch to LibWebView, opt-in, the engine name
`ladybird`. A C++ shim ([`nix/build-ladybird-shim.sh`](nix/build-ladybird-shim.sh)) is opened
with `dlopen` when the first Ladybird page opens. The patched package
([`nix/ladybird.nix`](nix/ladybird.nix), [`nix/ladybird/`](nix/ladybird/)) is built on louise-pc
and copied here; the shim is built against that copy and refuses to build without it. Ladybird's
pages run in its own helper processes, and each frame is copied once into the host's buffer. It
has no page text, so text mode and `sig --dump` do not use it.

```bash
# once: the patched Ladybird on louise-pc, then on this machine the copy and the shim
tools/remote tools/heavy nix/build-ladybird-patched.sh
nix/pull-ladybird-patched.sh
nix/build-ladybird-shim.sh
cargo build -p sighurt-browser --no-default-features --features frontend-gui,engine-ladybird,engine-demo
```

The crate and the shim are `AGPL-3.0-or-later`. Ladybird itself is BSD-2-Clause and is loaded at
run time. Details: [`docs/rewrite/LADYBIRD.md`](docs/rewrite/LADYBIRD.md).

### NetSurf

NetSurf 3.11 is a small in-process engine, the name `netsurf`, for pages that fit its CSS 2.1
and for text. `engine-netsurf` is never a default feature. The crate is **GPL-2.0-only**.
Sighurt is AGPL-3.0-or-later, and those two licenses cannot both cover one program that you give
to someone else. **A `sig` built with `engine-netsurf` is for your own use and must not be
distributed.** Building it yourself and running it is the choice recorded for this engine
([`docs/rewrite/NETSURF.md`](docs/rewrite/NETSURF.md)). The crate's
[README](engines/sighurt-engine-netsurf/README.md) says the same.

It paints whole frames on the CPU. It has no page text, so text mode and `sig --dump` do not use
it. JavaScript (Duktape) is off by default, and it has no flexbox, grid or gradients. It honors
`[engines.netsurf] user-agent` and keeps no profile directory yet.

```bash
cargo build -p sighurt-browser --no-default-features --features frontend-gui,engine-netsurf,engine-demo,frontend-tui
```

On NixOS that build belongs inside `nix-shell` (or `tools/cargo`): the crate's build script
compiles NetSurf's core from the sources the shell provides.

### Wasm apps

```bash
cargo build --target wasm32-unknown-unknown --release -p hello-sighurt
target/debug/sig target/wasm32-unknown-unknown/release/hello_sighurt.wasm
```

Every crate in [`examples/`](./examples/) except `fullstack-notes/backend` is a Wasm app;
[`index`](./examples/index/) links to the others. A `.wasm` file opens in the Wasm engine, and so
does a `.wasm` URL on a web server you name in `[routing.wasm] origins`. [DOCS.md](./DOCS.md) is
the guide to writing them.

## Configuration

Everything is configured in one TOML file, `~/.config/sighurt/config.toml` (`$XDG_CONFIG_HOME`),
which you edit in any editor, or from the browser at `sig://config`, which runs your editor on
it ([below](#editing-it-in-the-browser)).
The built-in configuration,
[`crates/sighurt-core/src/default-config.toml`](crates/sighurt-core/src/default-config.toml), documents every
setting; `sig --default-config` prints it. Your file starts with `version = 1`, and every other
key is optional.

- Your file goes over the built-in one: `[routing.*]` tables merge field by field, `[engines]`,
  `[input]`, `[input.buttons]`, `[downloads]`, `[session]` and `[history]` key by key, and `[keywords]`,
  `[engines.*]`, `[keys]` (with its sub-tables), `[ui]` and `[chrome.*]` are yours alone.
- The whole file is checked at once and every problem is reported together. A file with a
  problem is not used. At startup `sig` doesn't start: it prints the file and the problems and
  exits, since the built-in configuration in its place would drop what the file sets (an
  engine's ephemeral storage, `[session] restore = false`). A file saved while `sig` runs
  leaves the configuration in use as it was, and the status line says so. Without a file `sig`
  starts with the built-in configuration; a file deleted or moved away while it runs leaves the
  configuration in use as it is until the file is back.
- A table for an engine or chrome that this build doesn't have is not a problem: `sig`
  says so and goes on, so one file serves several builds. The routing rules of an engine the
  build lacks are left out, so what they claim opens in the default engine. `[engines] default`
  must name an engine the build has.
- `sig` reads the file again whenever it is saved. The keys and their bindings, the mouse's
  buttons, scrolling, colors, fonts and the chrome's options, the home page, search, keywords,
  zoom, routing and the download folder apply at once; pages already open stay in their engine.
  The layout tables move the window's surfaces and the terminal's lines at once. `[ui] chrome`,
  `[ui] renderer` and the engines' own settings apply when `sig` starts again.

```toml
version = 1
search = "https://duckduckgo.com/html/?q={}"
zoom = 1.25

[keywords]
w = "https://en.wikipedia.org/w/index.php?search={}"   # "w rust" searches Wikipedia

[routing.wpe]
hosts = ["*.example.com", "example.com"]               # these sites open in WPE WebKit

[routing.cef]
hosts = ["app.example.com"]                            # these sites open in Chromium (engine-cef)

[engines.servo]
storage = "ephemeral"                                  # keep no cookies or site data
smooth-scroll = true                                   # Servo: play a wheel notch out smoothly (off by default)

[keys]
"ctrl-t" = "tab.new"
"ctrl-w" = "tab.close"
"ctrl-l" = "location.focus"
"alt-left" = "page.back"
"ctrl-alt-w" = "page.open-in wpe"                      # this page, again in WPE WebKit
"ctrl-alt-l" = "page.open-in ladybird"                 # this page, again in Ladybird

[ui]
font-size = 16

[ui.colors]
tab = "#7c3aed"

[ui.layout]
tabs = "left"
```

### Editing it in the browser

`sig://config` runs your editor on the file, in a terminal on the page: `[pages.config] editor`
if you set it, else `$VISUAL`, else `$EDITOR`, else the first of `nvim`, `vim`, `vi` and `nano`
found in an absolute directory of `PATH`. An editor or shell named without a directory is found
the same way: a relative or empty `PATH` entry (the current directory) is never searched. The
page says which editor and which file before anything starts, and Enter
starts it; keys reach it in the INSERT mode (`sig://help/keys` lists the keys that enter
and leave it there). When the editor ends, `sig` reads the file again, a file linked from
elsewhere (a dotfiles repository) included: what changed applies at once where the setting
allows it, and a file with a problem keeps the configuration in use, with a notice and the
problems on the page. Without a file the editor starts on the path, and the directory is made
(mode 0700); the editor creates the file when you save. A file the editor can't write (a link
into a read-only store) is the editor's to report.

**`sig://config` is on by default, and the editor runs with your full rights**, as in any
terminal: an editor can run shell commands. Only the terminal emulator on the page runs in the
Wasm sandbox ([SECURITY.md](./SECURITY.md)). To turn it off:

```toml
[pages.config]
enabled = false
```

In the terminal frontend the page needs graphics, like every `sig://` page.

### Reference

| Setting | Meaning | Default |
|---|---|---|
| `home` | the page of new tabs and of the start | `"sig://home"` |
| `search` | what the address line does with text that isn't an address; `{}` is the query | DuckDuckGo |
| `zoom` | the zoom of new tabs and of `page.zoom-reset`, 0.5 to 3 | `1.0` |
| `[keywords]` | `name = "template"`: the first word typed, if it is a name, picks the template; the rest goes where its `{}` is | none |
| `[engines] default` | the engine of the web, and of everything no rule below claims | `"servo"` |
| `[engines] enabled` | the engines that may open new pages | all in the build |
| `[engines.<engine>] user-agent` | the user agent the engine sends and its pages see (Servo, WPE, CEF, NetSurf) | the engine's own |
| `[engines.<engine>] storage` | `"profile"` keeps logins (persistent cookies), site data and caches across runs, in private (0700) directories; `"ephemeral"` keeps nothing (Servo, WPE, Wasm, Ladybird, CEF) | `"profile"` |
| `[routing.<engine>] schemes` | URL schemes the engine opens (not http, https, file or sig) | Servo: `data`, `about` |
| `[routing.<engine>] extensions` | file extensions it opens from `file:` URLs, and from `origins` | Wasm: `wasm` |
| `[routing.<engine>] origins` | web servers (`scheme://host[:port]`) whose files with those extensions it opens | none |
| `[routing.<engine>] hosts` | hosts it opens: `"docs.example.com"`, an IP address, or `"*.example.com"` (hosts under it, not itself) | none |
| `[input] keymap` | where the keys start: `example` (the experience compiled into `sig`, in both frontends) or `bindings` (no experience: one mode, `default`, that passes every key and gives the page text); `[keys]` applies to both | `"example"` |
| `[input] scroll-speed` | how far a wheel notch or a swipe scrolls a page, 0.1 to 10 | `1.0` |
| `[input.buttons]` | `back`, `forward`: the mouse's side buttons; `ctrl-wheel-up`, `ctrl-wheel-down`: a notch of the wheel with Ctrl held over the page, which then gets none of it; a command or `""` (the page's) | `page.back`, `page.forward`, `page.zoom-in`, `page.zoom-out` |
| `[keys]`, `[keys.page]`, `[keys.location]`, `[keys.mode.<name>]`, `[keys.url."<address>"]`, `[keys.mode.<name>.url."<address>"]`, and `[tui.keys]` with the same tables | bind and unbind keys over the experience: in every mode and the address line, in every mode, in the address line, in one mode, on those addresses, in one mode on those addresses; the `[tui.keys]` ones in the terminal only | none |
| `[ui] chrome` | the chrome that draws the window (at the next start) | `"standard"` |
| `[ui] renderer` | what renders the chrome (at the next start): `"auto"`, `"cpu"`, `"wgpu"` (the GPU through Vulkan; a surface it can't present on, or a GPU that fails, gives the chrome back to the CPU) or `"vulkan"` (Vulkan directly, in a `sig` built with `render-vulkan`); one this build lacks gives a notice and `"auto"` is used, which is the CPU until wgpu is measured at least as good | `"auto"` |
| `[ui] font`, `font-size` | the chrome's font family, and its size in logical pixels (9 to 32) | an installed sans-serif, 14 |
| `[ui.colors]` | `bg`, `surface`, `hover`, `tab`, `border`, `focus`, `text`, `text_muted`, `text_dim`, `selection`, `error`: `"#rrggbb"` or `"#rrggbbaa"` | a dark theme |
| `[chrome.standard]` | `tabs` (`"top"`, `"left"`, `"hidden"`), `status` (`"strip"`, `"overlay"`), `buttons`, `compact`, `engine-label` (the engine a page runs in, in its tab and the address bar) | top, strip, true, false, true |
| `[chrome.line]` | `position` (`"top"`, `"bottom"`), `engine-label` (the page's engine at the line's end) | top, true |
| `[ui.layout]` | the standard chrome's interface, after `[chrome.standard]`: `address` (`"top"`, `"bottom"`: the toolbar), `tabs` (`"top"`, `"bottom"`, `"left"`, `"right"`, `"hidden"`), `status` (`"strip"`, `"overlay"`), `buttons` (true, false, or a list of `"back"`, `"forward"`, `"reload"`), `compact`, `engine-label`; a layout the tree can't take is an error | top, top, strip, true, false, true |
| `[tui.layout]` | the terminal's lines: `summary` (`"top"`, `"bottom"`, `"hidden"`), `line` (`"top"`, `"bottom"`); the command line stays outermost | top, bottom |
| `[downloads] directory` | where downloads go: an absolute path or `~/…` | the desktop's download folder, else `~/Downloads` |
| `[session] restore` | open the tabs of the last run, and save them as they change | `true` |
| `[history] remember` | record the pages you visit, to complete what you type in the address line, and save them; `false` records nothing, drops what was read, and leaves the file as it is | `true` |
| `[commands]` | `name = "command"` or a list of up to 8: [your own commands](#your-own-commands), at most 64 | `help = "tab.new sig://help"` |
| `[pages.terminal] enabled` | whether `sig://terminal` may run programs (a shell with all your rights) | `false` |
| `[pages.terminal] command` | the program it runs, with its arguments, without a shell between | `$SHELL`, else `/bin/sh` |
| `[pages.config] enabled` | whether `sig://config` may run your editor on this file (with all your rights) | `true` |
| `[pages.config] editor` | the editor, with its arguments, without a shell between; the file is added | `$VISUAL`, `$EDITOR`, else `nvim`, `vim`, `vi` or `nano` |

The session is `~/.local/state/sighurt/session.toml`. One `sig` at a time saves it (it holds
`session.lock` beside it); another started meanwhile restores the same tabs but doesn't save its
own, and says so. A session file that can't be read is kept as `session.toml.broken-<seconds>`
instead of being written over, and a damaged tab in it is left out with a notice. `sig` holds
at most 1000 tabs. Profiles, each private (0700), are
`~/.local/share/sighurt/servo`, `wpe`, `cef`, `ladybird` and `wasm`. NetSurf keeps no profile
directory yet.

The visited pages are `~/.local/state/sighurt/history.toml` (0600), beside the session and
saved by the same `sig`: each address (without its `#fragment`) with its title, when you last
visited it and how often. Only http and https pages you open in the tab shown are recorded: not
`sig:`, `file:`, `data:` or `blob:` pages, not addresses with a user name or password in them, not
reloads, back and forward or a page changing its own address (`pushState`), not pages in a
background tab or in an engine with `storage = "ephemeral"`, and nothing `sig --dump` shows. It
keeps the 5000 visited last and forgets visits older than 90 days when it starts; it writes the
file at most every 30 seconds, only when something changed, and at quit. A file over 4 MiB, or
one it can't read, is kept as `history.toml.broken-<seconds>`. Another `sig` started meanwhile
completes from the file but doesn't save its own visits, and says so.

**To keep nothing:** `storage = "ephemeral"` in `[engines.<engine>]` for each engine (cookies,
site data and caches), `[session] restore = false` (the tabs) and `[history] remember = false`
(the visited pages). They are separate: each covers its own file. `history.clear` empties the
history file at once, with `remember` on or off; `site.forget <host>` takes that site's pages out
of it too. Neither touches a `*.broken-<seconds>` copy. The list of closed tabs `tab.reopen`
restores is in memory only.

### Which engine opens a page

In this order:

1. `sig:` URLs are Sighurt's own pages (`sig://home`). Pages can't open them.
2. An engine that lists the URL's scheme in `schemes`.
3. A `file:` URL whose extension an engine lists in `extensions`.
4. An http(s) URL on one of an engine's `origins`, whose extension it lists.
5. An http(s) URL whose host an engine lists in `hosts`; the most specific pattern wins.
6. The default engine.

`page.open-in <engine>` overrides all of it for one page. There is no network probe: an engine
that gets content it can't show downloads it, in the engines that can ("Downloads and saving
pages"), or says so.

Servo is young. A page that needs what it lacks is better given to WPE WebKit, for good:
openfront.io and frontwars.io draw their maps with a part of WebGL2 that Servo 0.7 has not, so
their territories never show there.

```toml
[routing.wpe]
hosts = ["openfront.io", "frontwars.io"]
```

`sig --engine <name>` is the engine this run starts with, overriding `[engines] default`: the
engine that opens http(s) and file URLs no routing rule claims. An engine the build lacks, or
one the configuration does not enable, is an error at startup that names the engines available.
The choice stays for the whole run, including when the configuration is read again. It is also
the engine `--dump` uses (without it, the one the routing names).

`page.switch-engine` reopens the page shown in the next web engine among those compiled in and
enabled, in the build's order, wrapping around. That order is `servo`, `wpe`, then `ladybird`,
`cef` and `netsurf` when those features are on and `[engines] enabled` allows them. The Wasm
engine and the demo engine are not in the cycle. It chooses the engine the way `page.open-in`
does. With fewer than two such engines, or a page that isn't http, https or a file, it shows a
notice and the page stays. Clicking the engine's name at the right end of the address field, or
at the end of the line chrome, runs it. The default keys bind it to `e` in both
frontends; with `keymap = "bindings"` nothing is bound until you bind it.

Links follow the routing too. When you click a link to an address the routing gives another
engine, the tab opens it there and back returns to the page. Everything else a page does (a
script's redirect, a frame loading, a link opened with the keyboard, a form) stays in its engine,
even right after your click, and so do the links of a page you opened with `page.open-in`, until
you type an address. Only the address goes along. Servo 0.7 and WebKit do not say which frame a
link is in, so a click on a link inside a frame that goes elsewhere moves the whole tab.

### Commands

Everything the browser does is a named command. Buttons, keys and the command line (`:` and a
command, typed into the address line) all run them.

| Command | What it does |
|---|---|
| `tab.new [address]` | a new tab on the home page, with the address line ready; or on the address, as `page.open` opens it |
| `tab.duplicate` | the page shown again, in a new tab right after it (without its history) |
| `tab.move left`, `tab.move right`, `tab.move <n>` | move the active tab one place (wrapping around), or to position `n` |
| `tab.reopen` | open the address of the tab closed last again, in the engine you chose for it and at its zoom, without its history (the last 10 closed since `sig` started) |
| `tab.close [n]` | close the active tab, or tab `n` (tabs count from 1) |
| `tab.unload [n]` | close the pages of tab `n`, or of every tab but the active one, to free their memory; each tab keeps its history, title and zoom and loads its address again when shown (a tab with a switch in flight, a running terminal program or a request waiting is skipped, with a notice) |
| `tab.next`, `tab.previous`, `tab.last`, `tab.select <n>` | switch tabs |
| `page.open <url>` | open an address or a search in the active tab |
| `page.open-in <engine> [url]` | open the address, or the page shown, in the engine named, whatever the routing says |
| `page.switch-engine` | reopen the page shown in the next enabled web engine (`servo`, `wpe`, `ladybird`, `cef`, `netsurf`, among those this build has) |
| `page.reload`, `page.stop`, `page.back`, `page.forward` | the page's own |
| `page.reload hard` | reload the page and what it loads past the engine's cache (WPE WebKit, CEF and the demo engine; Servo 0.7 has no way to, so it reloads normally and says so) |
| `page.copy` | copy what is selected in the page shown, as the engine's own copy (and the page's `copy` event) does, in any mode; an engine that can't (Wasm, Ladybird, NetSurf) says so |
| `page.paste` | paste the clipboard (text, a picture or copied files) where the page's focus is, as the engine's own paste key does, in any mode; an engine that can't (Wasm, Ladybird, NetSurf) says so ("Copy and paste") |
| `page.scroll up\|down\|left\|right [n\|half\|page]`, `page.scroll top\|bottom` | scroll the page shown by `n` lines (1 if none; a line is a third of a wheel notch, a row in the terminal's text mode), half a page or a page, at the pointer if it is over the page and else at its centre, or to its top or bottom (Home and End) |
| `page.open-clipboard`, `tab.open-clipboard` | open the clipboard's text (at most 8 KiB, control characters as spaces, trimmed) as `page.open` and `tab.new <text>` would: an address, or a search; no text is a notice |
| `page.zoom-in`, `page.zoom-out`, `page.zoom-reset` | page zoom |
| `page.send-key <key>` | press and release a named key in the page, as if typed: `down`, `pageup`, `end`, `space`, `enter`, `f5`, `shift-space`, … |
| `page.find [text]`, `page.find-next`, `page.find-previous`, `page.find-stop` | find text (at most 1024 bytes) in the page shown, wrapping around (case-sensitive only when the text has a capital letter), or with no text open the chrome's [find field](#find-in-page); move between the matches; end the search. A page nothing can search says so |
| `page.exit-fullscreen` | leave the [fullscreen](#fullscreen) a page put one of its elements in (a video, a game) |
| `page.hint [follow\|tab\|copy\|image]` | label what you can click in the visible page; typing a label follows it (`follow`, the default), opens its link in a new tab (`tab`), copies its address (`copy`) or, labelling the pictures only, copies the picture (`image`): [link hints](#link-hints) |
| `location.focus [text]` | focus the address line with its text selected; with text, the line holds that text instead (`location.focus :` opens the command line) |
| `history.clear` | forget the pages you visited: the history file is emptied at once (in a `sig` that doesn't own it, only its own memory, and it says so) |
| `download.cancel` | stop every download in progress; what they wrote is removed (a notice says how many) |
| `page.save` | save the page shown into the download folder: a download of the document's address (see "Downloads and saving pages"); a `file:`, `sig:` or `about:` page says there is nothing to save |
| `browser.fullscreen` | put the window in [fullscreen](#fullscreen), or take it out (and a page's with it); not in the terminal |
| `input.mode <name>` | switch the key [mode](#keys) at once (`normal`, `insert`, or a mode of your own); it moves no focus |
| `clipboard.copy <text>` | put the text on the clipboard |
| `file.choose <path>` | answer the file chooser a page opened with the file (or folder) at `path`; `~` is your home directory; see [Choosing files](#choosing-files). With no chooser open it is a notice |
| `tab.pick` | choose a tab from a list of the tabs (title and address); typing filters it, Enter shows the tab; see [Questions](#questions-a-page-asks) |
| `prompt.accept`, `prompt.cancel`, `prompt.next`, `prompt.previous` | answer the open question: its selected answer (with what was typed), its dismissing answer, or select the next or previous answer; Enter, Escape and the arrows do these while a question is open |
| `browser.home` | open the home page in the active tab |
| `browser.quit` | quit, saving the tabs |
| `site.forget [host]` | forget that site's cookies and stored data in every engine that keeps them, and its visited pages (no argument: the page shown); no wildcards |
| `chrome.<action>` | one of the chrome's own commands, no argument: the standard chrome's is `chrome.toggle-tabs`; the terminal's are `chrome.toggle-mode`, `chrome.text-mode`, `chrome.graphics-mode` and `chrome.refresh` |
| `help`, and any other word `[commands]` defines | your own commands (below); `help` opens `sig://help` in a new tab |

#### Your own commands

`[commands]` in the configuration defines commands of your own: a bare word (lower-case letters,
digits and dashes, no dot) that runs one built-in command, or a list of up to 8 in order. Keys,
the mouse's buttons and the command line run them like built-in ones (`:help`). They take no
argument, run only built-in commands (never another of these), and there are at most 64. A word
the table doesn't define is an unknown command, in the file as on the command line. The built-in
configuration defines one; yours merge with it by name:

```toml
[commands]
help = "tab.new sig://help"          # built in
wiki = "tab.new https://en.wikipedia.org/"
reading = ["page.zoom-reset", "page.zoom-in", "page.zoom-in"]
```

### Sighurt's own pages

`sig://help` is what a new user needs: the modes and the keys to know, then sections on the
keys (the bindings in effect, as the key engine lists them), the commands (built-in and yours), the
configuration (its path, the main tables, what is in effect), these pages, this build's engines,
the terminal frontend, and the version, license and credits. `sig://help/keys`,
`sig://help/commands`, `sig://help/config`, `sig://help/pages`, `sig://help/engines`,
`sig://help/terminal-frontend` and `sig://help/about` open a section. `?` and `F1` open it (the
`help` command). `sig://config` runs your editor on the configuration file, and
`sig://terminal` is a terminal, off unless `[pages.terminal] enabled = true`: they run your
editor and your shell with all your rights.

`sig://home`, the page of new tabs, is the chrome's own, in the window and in the terminal: no
engine draws it, so it works without the wasm engine and in a terminal without graphics. It says
what this build is (its version, the configuration file), links to the pages above that this
build and configuration open (`sig://terminal` says when it is off and which setting turns it
on), the keys for the common commands (taken from the bindings in effect, so they are always
yours), the pages you visited last (while `[history] remember` is on) and the engines. A click
on a link opens it in that tab; in the terminal Tab and Shift+Tab move between the links and
Enter follows one, as in text mode, and the arrows scroll. When there is not room for all of it,
the engines go first, then the recent pages, then the keys.

These pages are Wasm programs built into `sig` and run by the wasm engine, so a build or a
configuration without that engine doesn't open them, and in the terminal they need graphics (they
have no text mode, and `sig --dump` can't show them): while the terminal can't draw one (text mode,
a terminal without graphics) it gets no keys, pastes or clicks, so nothing starts or is typed into
a program you can't see, and the page rows name the key that shows graphics. Only you open them (from the address line,
a command, or the saved session); a web page can't, by any route. Each is a view of its own, has
no network, and may ask the browser only for what that page needs (help: facts about the build
and configuration; config: the configuration file; terminal: a terminal), which the browser
checks itself.

### Keys

The default keys are the experience compiled into `sig` (`extensions/sighurt-config-example`, which
returns the default experience of `sdk/sighurt-config`; the default `[input] keymap = "example"`),
the same in the window and the terminal. One key engine in the core runs them. They are two modes,
and the separation is clean:

- **NORMAL** (the mode it starts in) never types into a page. While the page has the keyboard
  every key is a command: the keys in the table below run theirs, and every other key does
  nothing, even while a text field of the page is focused. No paste and no input method text
  reaches the page either. The arrows, `PageUp`, `PageDown`, `Home`, `End`, `Space` and
  `shift-space` scroll, and `Tab`, `shift-tab` and `Enter` move between links and follow the
  focused one (`Space` and `Enter` do nothing while a text field is focused).
- **INSERT** (`Escape`, which shows `INSERT MODE`) is where the page gets the keyboard: every key,
  paste and input method text goes to the page, and no binding listens, `ctrl-o`, `alt-1`… and
  `f11` included. Only `Escape` is the browser's: it returns to NORMAL.
- **On the pages that run a program in a terminal**, `sig://terminal` (and `sig://terminal/…`)
  and `sig://config`, INSERT gives `Escape` to the program too, and `ctrl-escape` or `f12`
  returns to NORMAL. In a terminal with legacy keys, tmux among them by default, `ctrl-escape`
  arrives as a plain `Escape` and goes to the program: use `f12` there. These are bindings of the
  experience for those addresses (it unbinds `Escape` in INSERT there and binds `ctrl-escape` and
  `f12` to `input.mode normal`), not of the browser.

The mouse is not typing: clicks reach the page in both modes and leave the mode as it is. While
the address line or the find field has the keyboard, typing goes there in either mode, and only
the keys marked "from the address line too" run their commands.

| Key | Command |
|---|---|
| `q` | `browser.quit` |
| `o`, `ctrl-o` | `location.focus` (the address line; `ctrl-o` from the address line too) |
| `:` | `location.focus :`: the command line, where a command typed after `:` runs (`:tab.move left`, `:tab.duplicate`, `:tab.new <address>`) |
| `/` | `page.find`: the [find field](#find-in-page) |
| `n`, `N` | `page.find-next`, `page.find-previous`: the next and previous match of the search |
| `f`, `F`, `y l`, `y i` | `page.hint`, `page.hint tab`, `page.hint copy`, `page.hint image`: [link hints](#link-hints) |
| `t`, `x` or `d`, `u` | `tab.new`, `tab.close`, `tab.reopen` |
| `?`, `f1` | `help`: `sig://help` in a new tab (`f1` from the address line too) |
| `J`, `K` | `tab.next`, `tab.previous` |
| `b` | `tab.pick`: choose a tab from a list of them; typing filters it ([Questions](#questions-a-page-asks)) |
| `alt-1` to `alt-9` | `tab.select 1` to `9` (from the address line too) |
| `H`, `L` | `page.back`, `page.forward` |
| `r`, `ctrl-r` | `page.reload` (`ctrl-r` from the address line too) |
| `R` | `page.reload hard`: past the engine's cache (Servo can't: it reloads normally and says so) |
| `s` | `page.stop` |
| `f11` | `browser.fullscreen` (from the address line too) |
| `e` | `page.switch-engine` |
| `j`, `k` | scroll down, up (`page.send-key down`, `up`) |
| `h`, `l` | scroll left, right (`page.scroll left`, `right`) |
| `ctrl-d`, `ctrl-u` | half a page down, up (`page.scroll down half`, `up half`; before 1.2 a whole page) |
| `g g`, `G` | top, bottom of the page (`page.scroll top`, `bottom`; before 1.2 `g` alone was the top) |
| `D` | `tab.duplicate` |
| `<`, `>` | `tab.move left`, `tab.move right` |
| `g $` | `tab.last` |
| `g h` | `browser.home` |
| `p`, `P` | `page.open-clipboard`, `tab.open-clipboard`: open the clipboard's text (an address, or a search) here, or in a new tab |
| arrows, `PageUp`, `PageDown`, `Home`, `End` | that key, sent to the page (`page.send-key down`, …): scrolling |
| `Space`, `shift-space` | `page.send-key space`, `shift-space`: a page down, up (not while a text field is focused) |
| `Tab`, `shift-tab` | `page.send-key tab`, `shift-tab`: the next, previous link or control |
| `Enter` | `page.send-key enter`: follow the focused link (not while a text field is focused) |
| `+`, `-`, `=` | `page.zoom-in`, `page.zoom-out`, `page.zoom-reset` |
| `Escape` | `page.exit-fullscreen` while the page shown has an element in fullscreen (the mode stays); otherwise INSERT mode: every key but `Escape`, and pastes and input method text, go to the page, and the chrome shows `INSERT MODE`; `Escape` again returns to NORMAL |
| on `sig://terminal` and `sig://config`, in INSERT: `ctrl-escape`, `f12` | NORMAL mode (`Escape` goes to the program there) |
| `y y` | copy the address of the tab shown (`clipboard.copy`) |
| `y t` | copy its title |
| `y f` | copy the link the pointer is over (in the terminal's text mode, the link the focus is on) |
| `y s`, and in the window `ctrl-c` | `page.copy`: copy what is selected in the page |
| in the window `ctrl-v` | `page.paste`: paste the clipboard into the page (text, a picture or copied files) |
| `ctrl-s` | `page.save`: save the page shown into the download folder (NORMAL only: in INSERT a web application's own Ctrl+S gets the key) |
| `c o` | close every tab but the one shown |
| terminal only: `ctrl-c` | `browser.quit` (only while the page has the keyboard) |
| terminal only: `m` | `chrome.toggle-mode` (text or graphics) |
| terminal only: `ctrl-l` | `chrome.refresh` (draw the page again; from the address line too) |

`y y`, `y t`, `y f` and `c o` are sequences, and what they run is computed in Rust from the key engine's read-only view of the
tabs. Your `[keys]` tables change the keys above without a rebuild: each binding replaces only the
key it names, and every other key stays. With `[input] keymap = "bindings"` the experience is not
used: nothing is bound until you bind it in `[keys]` (and `[tui.keys]`, over it, in the terminal).
The tab strip, the toolbar and the address line work without any keys. For example:

```toml
[keys]                        # everywhere
"ctrl-t" = "tab.new"
"ctrl-tab" = "tab.next"
"ctrl-code:KeyQ" = "browser.quit"   # the key where Q is on a US keyboard

[keys.page]                   # while the page has the keyboard
"f5" = "page.reload"
"alt-j" = "page.send-key down"

[keys.location]               # while the address line has it
"alt-enter" = "page.open https://example.com"

[keys.mode.normal]            # in one mode
"g g" = "page.send-key home"  # a sequence of up to 4 keystrokes
"x" = false                   # false unbinds: x does nothing here

[keys.url."https://*.example.com"]  # in every mode, on these addresses
"ctrl-r" = "page.reload"

[keys.mode.insert.url."sig://terminal"]  # in one mode, on these addresses
"escape" = "input.mode normal"
```

The tables apply in this order, each over the last and over the experience: `[keys]` (every mode
and the address line), `[keys.page]` (every mode), `[keys.location]` (the address line),
`[keys.mode.<name>]`, `[keys.url."<address>"]`, `[keys.mode.<name>.url."<address>"]`, then `[tui.keys]`
and the same tables under it, for the terminal only. A value is a command in quotes, or `false`.
A binding replaces: it removes the bindings of its table for the same address whose keys are the
same, a start of the new keys or started by them (so binding `g` drops `g g`), and whose field and
frontend conditions are the new one's or narrower. In one table a key that is the start of
another is an error. A binding for an address does not touch one without an address, and the
reverse.

`[keys.url."<address>"]` binds keys for some addresses, in every mode. The address is `scheme://host` and an optional path: it matches the
tab's address (the one it shows, not one loading) when the scheme and the host are the same, case
aside, and the path starts with the given one at a `/`, so `"sig://terminal"` is also
`sig://terminal/config` and never `sig://terminal-x`. `*.example.com` is the hosts under
example.com, not example.com itself. Every table that matches contributes. When a key is pressed the
most specific binding wins: the more specific address (an exact host before a `*.`, a longer `*.`
before a shorter one, then the longer path; any address before none), then one that states a
field condition before one that doesn't, then one that states the frontend, then the one defined
later. A `false` masks only the less specific bindings of exactly its keys. At most 64 address
tables. A `[tui.keys]` binding wins over the same table of `[keys]`, but a `[keys.url]` binding for
the address shown wins over a `[tui.keys]` binding with no address.

A keystroke is modifiers (`ctrl`, `alt`, `shift`, `super`, `altgr`) and a key, joined by `-`. The
key is a character as your layout types it (`"ctrl-+"`, `"ctrl-å"`), a key name (`enter`,
`escape`, `tab`, `space`, `left`, `pageup`, `f1` to `f24`, or a W3C name such as `BrowserBack`),
or `code:` and a W3C key code for a physical key. AltGr is never Ctrl+Alt. While you type into the
address line or a page's text field, a keystroke that types a character types it instead of
running its command. A key the browser takes never reaches the page, release included.

A `[keymap.<name>]` table gets a notice and changes nothing: there are no keymaps to choose among.
To change more than bindings can say (a mode of your own, an action computed from the tabs), edit the
experience in Rust, as [below](#writing-your-own-experience-or-chrome).

### Find in page

`/` (or `page.find` with no text) opens the find field in the address line's place, with a `/`
before it. It searches as you type, and beside it the chrome says what it found: `3 of 12`,
`12 matches` where the engine doesn't say which is selected, `no matches`, or `not supported by
servo`. Upper case anywhere in the text makes the search case-sensitive. `Enter` closes the field
and gives the page the keyboard, keeping the search, so `n` and `N` move between its matches;
`Escape` closes it and ends the search. Selecting another tab, or clicking the page, closes the
field and keeps the search; a new page in the tab ends it. `:page.find <text>` searches without
the field. While a search is under way, the standard chrome shows what it found before the
engine button, and the line chrome before the status.

The page's engine searches, where it can: Servo and the Wasm engine can't. In the terminal's text
mode `sig` searches the page's text itself, with any engine that has page text: the find field
is the bottom line, and the match found is highlighted and scrolled into view. Switching between
text and graphics ends the search.

### Link hints

`f` (`page.hint`) puts a short label on everything you can click in the visible part of the page:
links, buttons, text fields, checkboxes, selects, and elements a page made clickable. Type a label
and it is clicked, as the mouse would (a text field is focused instead); `F` (`page.hint tab`)
labels the links only and opens the one you type in a new tab; `y l` (`page.hint copy`) copies its
address; `y i` (`page.hint image`) labels the pictures only and copies the one you type to the
clipboard as a PNG (see "Copy and paste"). Labels are made of the home row (`[hints] alphabet`), as short as the number of things
allows, and none starts another, so a label is done the moment it is typed. Typing narrows the
labels shown, `Backspace` takes a letter back, a letter no label continues with is ignored, and
`Escape` ends it. So does any other key (which then does what it does), a click, scrolling, the
page changing or the tab leaving the front. The keyboard stays where it was, and following a field
leaves the key mode as it was: switch to INSERT (`Escape` by default) to type into it.

The page's engine finds the targets where it can: Servo, WPE WebKit and the demo engine; the other
engines say they can't. Same-origin frames are included, cross-origin frames are not. In the
terminal's text mode `sig` labels the links and controls of its own text. The labels are the
browser's: they are drawn over the page, not put into it, and a page can't see or move them.

### Completing addresses

Typing an address in the address line completes it from the pages you visited: the rest of
the address shows after the cursor, dimmed, and `Right` or `Tab` takes it, the exact address
you visited (`Enter` alone opens what you typed). What you type matches the start of an address,
with or without its `https://` or `http://` and its `www.`, in any case: `exa` completes to
`https://www.example.com/`, `https://www.e` too, but `http://www.e` doesn't. The most recently
visited address wins. Only typed text completes, with the cursor at its end and nothing
selected: not the address the line was focused with, not a `:command` and not the find field.
The standard chrome, the line chrome and the terminal's address line all do this. Nothing is
completed with `[history] remember = false`.

### Fullscreen

`f11` (`browser.fullscreen`) asks for the window's fullscreen, or leaves it; the compositor
decides, and ending it from the compositor counts as leaving. In fullscreen the page fills the
window and the chrome hides. It comes back over the page, which keeps its size, while it has the
keyboard (`:`, `o`, `/`), for the few seconds a notice of `sig`'s shows, and whenever it draws
the page itself (`sig://home`, an error).

A page may put one of its elements in fullscreen (a video's button, a game) only right after you
clicked or typed in it, once per click, while its tab is shown and the window has the keyboard;
otherwise it is told no. The window goes fullscreen with it, and a notice says so: `example.com
is fullscreen. Escape leaves it.` `Escape` (`page.exit-fullscreen`) leaves it, and so does
selecting another tab, a new page, the window losing the keyboard, or `f11`, which leaves the
window's fullscreen too; the window returns to what you had chosen at once, whatever the page does,
and the notice goes (a newer one stays).
An unmodified `Escape` that the key engine lets through always leaves a page's fullscreen: no
configuration removes that. Servo, WPE WebKit, CEF and the demo engine (`demo:fullscreen`) have
element fullscreen; Ladybird, NetSurf and Wasm apps don't. In the terminal there is no window
fullscreen (`browser.fullscreen` says so), and a page's fullscreen is the notice alone: the page
keeps its rows.

### Copy and paste

Copying and pasting are commands, so they work in every mode:

| What | NORMAL | INSERT | Notes |
|---|---|---|---|
| Copy what is selected in the page (text and HTML) | `page.copy`: `y s`, and in the window `ctrl-c` | the page's own Ctrl+C | the engine's own copy, so the page's `copy` event runs; Wasm, Ladybird and NetSurf pages can't |
| Paste text, a picture or copied files into the page's focus | `page.paste`: in the window `ctrl-v` (or `:page.paste`) | the page's own paste key (Ctrl+V; also Shift+Insert in WPE WebKit) | the engine's own paste, the same pipeline as its key: Servo, WPE WebKit and CEF (CEF pastes text only); the terminal delivers its own pastes (bracketed paste) |
| A site's "copy image" button (`navigator.clipboard.write` of an `image/png`) | the click works as in any mode | same | WPE WebKit only: one PNG, kept only if the bytes are a PNG, at most 16 MiB, and only after a click or key press in the page; Servo 0.7 has no `navigator.clipboard.write` at all, so there it is text only (`writeText`) |
| The address line | Ctrl+A, Ctrl+C, Ctrl+X, Ctrl+V | | while the line has the keyboard |
| Open the clipboard's text as an address or a search | `p` (`page.open-clipboard`), `P` (`tab.open-clipboard`) | | not a paste into the page |
| Copy a picture on the page | `y i` (`page.hint image`): type the label of the picture | | fetches the picture's address as a download would (the engine's cookies, no `Referer`, at most 16 MiB; `blob:` pictures, CSS backgrounds, canvases and inline SVG are not labelled), and puts it on the clipboard as a PNG (a JPEG, GIF or WebP is converted; SVG is refused); Servo, WPE WebKit and the demo engine; in the terminal in graphics mode, through `wl-copy` (text mode shows no pictures) |
| Copy text from a binding or the command line | `clipboard.copy <text>` | | `y y`, `y t`, `y f` are bindings of it |
| The terminal | `page.paste` is not bound (the terminal pastes by itself) | | copies go through OSC 52; a copied picture goes through `wl-copy` when a Wayland session is present, else the text is kept and a notice says the picture was not copied; in text mode the page gets no key, so a paste is text |

`page.paste` asks the engine of the page shown to do what its own paste key does, wherever the
page's focus is; it moves no focus and changes no mode, though in NORMAL the page gets no key and
no text. The command stands in for the key press the paste rule below requires, and for nothing
else. An engine that can't paste (Wasm, Ladybird, NetSurf), a page the chrome draws, an internal
page and a failed page get a notice and nothing more.

In the terminal, copies go through OSC 52 to the terminal's clipboard, and pastes
arrive through the terminal's own paste key (bracketed paste) or, where the terminal answers
OSC 52 reads, from its clipboard.
kitty asks before it answers such a read (its `clipboard_control` default is `read-clipboard-ask`), so
in kitty a text paste shows kitty's own prompt until you allow it or set `read-clipboard`; pictures
and files, which `sig` reads with `wl-paste`, do not ask.

The paste (the engine's own paste key, or `page.paste`) puts pictures and files into Servo and
WPE WebKit pages: with a picture on the clipboard (a screenshot tool's
`image/png`, or JPEG, WebP or GIF) or copied files (a file manager's `text/uri-list`), the page
gets a `paste` event whose `clipboardData.files` holds them, as chat sites and editors that take
pasted images expect. One paste carries files or text, never both: copied files first, then a
picture, then text. It needs the page in front with the keyboard, in a focused window, and the
paste key pressed in it (or `page.paste` run) within the last 2 seconds; a page's own clipboard
read never gets a file, and `sig` says when files were pasted (`Pasted image.png (212 KiB) into chatgpt.com`).
Known limits:

- The event is a script's (`isTrusted` is false), dispatched at the focused element (through
  open shadow roots) after the engine's own empty paste; a frame inside the page that holds the
  focus does not get it.
- At most 16 MiB and 16 files per paste; copied files must be regular local files (`file:` URIs
  of this machine).
- In the terminal, pictures and files need `wl-paste` (wl-clipboard) on `PATH` and a Wayland
  session (`WAYLAND_DISPLAY`); elsewhere (macOS, Windows, X11) a paste is text. In text mode the
  page gets no key, so a paste there is text.
- CEF, Ladybird, NetSurf and Wasm pages paste text only.
- The paste key is recognised by the key it types: on a layout where the key in V's place types
  another letter, Ctrl with it pastes text only (as the engine's own paste may).
- The notice says what was seen: `(the page did not claim the paste)` when the page did not
  cancel the paste event (it may still have used the files), `was not pasted` when the page had
  changed, `may not have reached` when it did not answer within 10 seconds.
- Pages write only text and HTML to the clipboard, and at most one `image/png` picture (see the
  table): a page's copy of anything else, a second picture, bytes that are not a PNG, or file
  names (`text/uri-list`) is dropped, so no page can plant what a later paste would read as
  your own copy.

### Opening links from other programs

`sig --tab ADDRESS...` hands its addresses to the `sig` that is already running, which opens each
as a tab at the end, shows the first of them and says so in the status strip; `sig --tab` alone
opens one new tab. The running `sig` is the one that owns the session (the one that holds
`session.lock` in `~/.local/state/sighurt/`), whichever frontend it is: a `sig --tui` in a
terminal is the running `sig` too, and a second `sig` started without `--tab` is not (it saves
nothing and listens to nothing). With no `sig` running (nobody listens on `sig.sock` beside the
lock, or `--engine` is given, which cannot cross) `sig --tab URL` starts a `sig` like `sig URL`.
Where the desktop gives the program an activation token (`XDG_ACTIVATION_TOKEN`) and the
compositor has `xdg_activation_v1`, the window asks to be brought to the front with it.
Unix only (tested on Linux); Windows has no `--tab`.

[`packaging/sig.desktop`](./packaging/sig.desktop) is a desktop entry for it, with `Exec=sig --tab
%U` (`sig` must be on the desktop's `PATH`):

```sh
install -Dm644 packaging/sig.desktop ~/.local/share/applications/sig.desktop
xdg-settings set default-web-browser sig.desktop
```

A link clicked in another program then lands in the `sig` you have open. The page input of the
tab that opens is held until you click it or run a command, as for any tab that comes to the front
by itself.

### Downloads and saving pages

Everything that saves a file goes through one path: the core allows it, the executable writes
it into `[downloads] directory` (the desktop's download folder, else `~/Downloads`, made when
first needed). A file is `name`, then `name (1)`, `name (2)`, ... and never overwrites one; a
name never leaves the folder, is never a dot file and fits the file system. Progress is status
text, and a notice says `Saved <path>`; at most 8 downloads run at once.

- **Clicking a download.** WPE WebKit downloads what WebKit decides to download (an attachment, a
  type it can't show, `<a download>`, in the page or any of its frames): WebKit's network
  process writes the file itself, with its own cookies and login. Servo has no downloads of its
  own, so `sig` notices them and fetches them itself with Servo's cookies: content Servo can't
  show (a zip, a PDF) and anything sent as an attachment (a CSV export, a text file; a small
  patch of Servo's, `third_party/servo-script/SIGHURT-PATCH.md`), `<a download>` links of the
  page's own site and files a script makes (a blob, FileSaver.js), in the page and in its frames
  of the same site. For the first two the tab shows Servo's "Unknown content type" page for a
  moment and goes back to the page you were on, and the address is asked for twice (once by
  Servo, once by `sig`), so a link that works only once, or the answer to a form sent with
  POST, is not saved that way. An attachment or unknown content in a frame is not saved, and not shown either (the frame says "Unknown content type").
  CEF, Ladybird and NetSurf hand over what they would download; the Wasm engine's apps save
  what they ask for. A page may ask for a download only after a click or key press in it, and at
  most one a second per tab; the addresses it can have `sig` fetch are its own (its own site for
  a link, its own address for content Servo can't show).
- **`page.save`** (`ctrl-s` in NORMAL mode, in both frontends) saves the page shown: a download
  of the address it committed (after any redirect), as the user's own request (no click in the
  page is needed). For an http or https page `sig` fetches that address with the engine's
  cookies (Servo's or WebKit's, so a page behind a login saves what the address gives you), any
  address you could open, `localhost` and your own network's included; for a `data:` page it
  writes the bytes in the address. A page still loading is fetched again from its start. It is the document as the server gives it for that address now: one file, the HTML,
  or the image or PDF when the tab shows one. It is not a snapshot of the page as it is now
  (what scripts changed, what you typed), and not the page's pictures and styles. The name is
  the server's `Content-Disposition` name, else the address's last path segment, else the host
  (`example.com`), and `.html` is added to an HTML page's name that has no extension. A `file:`
  page, `sig:` pages, `about:` and `blob:` pages, and a tab with no document say there is
  nothing to save. CEF fetches without cookies, as it has no jar of its own to ask.
- **`download.cancel`** stops every download in progress, `sig`'s fetches and the engines' own
  transfers, and removes the files they were writing. A download goes on when its tab is closed.
  The folder holds finished files only: nothing is left of a failed or cancelled one.
- Not there: a list of downloads, resuming one that stopped, a place to choose the folder per
  download.

### Choosing files

A page's file field (an upload form, a chat's "+") works in Servo and WPE WebKit pages, in the
window and in the terminal. Click the field: `sig` opens the address line holding
`:file.choose ` and says `chatgpt.com asks for a file: type its path, Enter`. Type the path
(`~` is your home directory, as in `~/Pictures/shot.png`; anything else must be absolute) and
press Enter: the page gets that file, or, if it asked for a folder, that folder. A path that
does not exist, is a folder where a file is wanted (or the other way round), is a pipe or device,
or is relative, has control characters or is not valid UTF-8 is refused with a notice, and the
line opens again holding what you typed.

Escape leaves the line, but the page's request ends only with the next thing you do in the page
(a key or a click delivered to it) or the next command that is not `file.choose`; until then
`:file.choose <path>` still answers it, and pressing `:` or Ctrl+L (or clicking the address bar)
opens the line for it again. A click in the page cancels it at once, and so do switching tabs,
the page navigating and closing it. A page that withdraws its request while you type the path
is told with a notice and the line closes. Only the page in front, with the keyboard, in a
window with the keyboard, can open the line, and only after a key press or a click in it
(within 5 seconds; a keyboard user opens a file button with Enter), so a page's timer can't take
the line from you. A page in element fullscreen leaves it when its chooser opens.

`file.choose <path>` is an ordinary command, so a key or an alias can run it (`:file.choose` with
the path is what the line does). With no chooser open it is a notice. Known limits:

- One file (or folder) per choice, even where the page accepts several.
- No completion of the path as you type (the line completes addresses only), no list of files.
- No file dialog, portal or external chooser program (`[files] picker` is not there yet), so it
  works the same on every desktop and in the terminal.
- The page's accepted types (`accept=`) are not checked by `sig`; the engine is given the path
  as typed and opens it itself.
- A path is the line's text trimmed, so a name that begins or ends with a space can't be chosen.
- Ladybird and NetSurf pages ask the same way. CEF cancels its own dialogs and Wasm pages have
  their own picker: neither sends a file chooser.
- The notice names the page's host, or the asking frame's origin where the engine gives one
  (WPE WebKit and Servo do not for a chooser), so a file field in a frame of another site is
  named as the page's site.
- `sig` checks the path with a `stat` on its main thread: a path on a mount that does not
  answer blocks `sig` while it is checked, as it would a shell.

### Questions a page asks

When a page asks you something (`alert`, `confirm`, `prompt`, "leave this page?", the options of
a `<select>` you opened, a sign-in the site asks for, or the camera, the microphone, your location
or your screen), `sig` shows it as one question over the page: in the window on a panel at the
top of the page, in the terminal on rows above the command line. The first line names who asks,
in `sig`'s own words (`example.com asks`); the page's own text is shown only below it. The
question has the keyboard: Enter takes the selected answer (with what you typed, if it has a
line), Escape dismisses it, Up and Down (or Tab and Shift+Tab) move between the answers, and a
click on an answer takes it. A long list (a `<select>` with more than ten options, `tab.pick`)
filters as you type. These keys run `prompt.accept`, `prompt.cancel`, `prompt.previous` and
`prompt.next`, which you can bind in `[keys.location]` (it applies while a question has the
keyboard).

- Only the page in front, with the keyboard, in a window that has it, can ask. A page in another
  tab, or one asking while you type in the address line, is answered "cancel" at once and a
  notice says so.
- Anything else you do ends the question with its cancelling answer: another command or key
  binding (but `input.mode` and the chrome's own, such as `ctrl-l` redrawing the terminal), a
  click in the page, another tab, the page navigating. A question ends [link hint](#link-hints)
  mode, and `f` while a question is open types `f` into it. The window losing the keyboard
  does not: the question waits for you.
- A page that asks three times within ten seconds (an `alert` loop) gets no more questions until
  it loads another page, with a notice.
- A permission question starts on Refuse, so an Enter you meant for the page refuses. Allow and
  Refuse are remembered as before: a refusal for the site in that tab, a grant for that page.
- A sign-in asks the user name, then the password, which is never shown (one `•` per character),
  never logged and kept only until it is handed to the engine.
- `tab.pick` (`b` in the default keys) asks which tab to show the same way.
- Dismissing "leave this page?" by any way but Escape leaves the page, as before.
- Known limits: a sign-in is asked only in a tab that already shows a page (Servo and WPE WebKit
  ask for a page's document): the first address of a new tab that wants one fails as refused, and
  loads after a page in that tab is shown. The address `sig` keeps for a page you signed in to
  (the address line, the session) holds no user name or password, whatever the engine reports. Servo 0.7 does not ask "leave this page?" when you leave by the address line
  (the page is left). CEF, Ladybird and NetSurf do not ask through it yet:
  what they do with a page's dialogs and sign-ins is unchanged (CEF suppresses dialogs and
  cancels sign-ins).

### The terminal page

`sig://terminal` is a small terminal in a tab: your shell (`[pages.terminal] command` if set,
else `$SHELL`, else `/bin/sh`, in your home directory). `sig://config` is the same terminal
running your editor on `sig`'s configuration file ([above](#editing-it-in-the-browser)). The
program runs with your full rights, as in any terminal; only the terminal emulator, which reads
what the program prints, runs in the Wasm sandbox ([SECURITY.md](./SECURITY.md)). The terminal
is off until you turn it on in `config.toml`:

```toml
[pages.terminal]
enabled = true
```

The page starts nothing by itself: it says what will run, and Enter starts it, pressed afresh in
that page (a held Enter repeating, or a key pressed in another tab, starts nothing). With the default
keys, keys reach the program in INSERT mode, which Escape enters; on these pages Escape then goes
to the program (nvim needs it), and `ctrl-escape` or `f12` leaves INSERT ([Keys](#keys): `f12`
where the terminal sends `ctrl-escape` as `Escape`). Pastes reach the program with
control characters removed, bracketed when the program asks. When the program ends, the page says
how, and Enter starts it again. Closing the tab, navigating away, reloading or quitting ends the
program (SIGHUP, then SIGKILL after 2 seconds); jobs your shell put in the background in groups
of their own may survive, as in any terminal.

It is an xterm-like terminal (`TERM=xterm-256color`, 256 colours and true colour, the cursor
shapes a program asks for) with:

- **History**: lines that scroll off the top are kept (about 25 MB of them: 10 000 lines at 80
  columns, 4 000 at 200). The wheel and Shift+Page Up / Shift+Page Down look back through
  them, a tag in the top right corner says how far; output keeps the view where it is, typing
  returns to the live screen. The alternate screen (nvim, less) has none: there the wheel sends
  the arrow keys, so `less` and `man` scroll.
- **The mouse**: a program that asks for it (nvim's `mouse`, htop, tmux) gets clicks, drags and
  the wheel (xterm's modes 9, 1000, 1002 and 1003; SGR, UTF-8 and the original encoding). Shift
  with the mouse is always yours.
- **Selection and the clipboards**: a drag selects text (a double click a word, a triple click a
  line), which becomes the primary selection; Ctrl+Shift+C copies it to the clipboard,
  Ctrl+Shift+V pastes the clipboard, Shift+Insert and the middle button the primary selection.
  These go through the browser's clipboard, with its rule for any page: a click or key press in
  the page in the last 5 seconds. A program cannot read or write a clipboard: OSC 52 is not
  honoured (text a program prints, from a file or another machine, would otherwise replace your
  clipboard while you type).
- **Images**: kitty's graphics protocol (RGB, RGBA or PNG data sent in the escape code, in
  chunks; placing, cropping, scaling to cells, z-index, deleting; the query programs detect it
  with) and sixel, so `chafa`, `timg`, `kitten icat`, `img2sixel` and the like show pictures.
  Images scroll with the text. Not supported: files, temporary files and shared memory (`t=f`,
  `t=t`, `t=s`: the page reads no file), compressed data (`o=z`), animation and Unicode
  placeholders; a program is told so and falls back where it can. Images are bounded: 4096
  pixels a side, 24 MB each and 64 MB together, the least recently used going first.

A program in a background tab has its output read once a second, so a busy one waits until you
look. At most eight programs run at once, shells and editors together.

### Chromes

The `standard` chrome lays out the interface's window tree (`sighurt_api::ui`): by default a tab
strip, a toolbar with back, forward, reload and the address line, the page and a status strip.
`[ui.layout]` (or the experience: `sig.ui.tabs.position(Side::Left)`) puts the tabs in a strip at
the bottom or a list on either side or hides them, puts the toolbar below the page, shows the
status over the page only while there is something to say, chooses the buttons or makes it
compact; `[chrome.standard]` says the earlier subset of that in its own words. The address line is also the command line (`:`) and the find field (`/`). The line chrome (feature `chrome-line`, `[ui] chrome = "line"`) is one line at the top or
the bottom of the window: the tab's place (`[2/5]`), the key mode, the address and the status;
tabs are reached by keys and commands. Both name the engine a page runs in (`servo`, `wpe`,
`wasm`, `cef`, `ladybird`, `netsurf`), small and muted: the standard chrome in each tab and at the address bar's right end, the
line chrome at the line's end; `sig:` pages have none, and `engine-label = false` turns it off.
Every chrome shows what pages say (titles, status text, addresses) contained to one line, and
`sig`'s own notices whenever there are any. The standard chrome and the terminal also show the
experience's labels ([below](#writing-your-own-experience-or-chrome)); the line chrome does not.

## Writing your own experience or chrome

Sighurt is a library and one value. `sig`'s `main` is one line, `run(configure())`, and the
experience is yours: an ordinary Rust value, compiled into your `sig`, that holds the keys and
modes, the commands and the interface. It is data and pure functions. A function of an experience
is always the answer to a question the browser asks (what does this key do, what does this command
run); it reads a read-only view and returns commands, and holds nothing of the browser, so
everything the browser does is still a named command, however it was reached. The default
experience is written with the same public API as yours; nothing in it is privileged. The
configuration file is not a second system: it holds the plain settings and applies the same
operations to the same value's data, live, for what you want to change without a rebuild. What the
value cannot say, a chrome can: the drawing API the standard chrome is itself written against.
There is no plugin loading. The API has no stability promise yet;
[`docs/rewrite/extension-api.md`](./docs/rewrite/extension-api.md) is its design, with a changelog
of breaking changes, [`docs/rewrite/experience-2026-11-15.md`](./docs/rewrite/experience-2026-11-15.md)
is the design of the experience and
[`docs/rewrite/customization-2026-11-29.md`](./docs/rewrite/customization-2026-11-29.md) what 1.2.0
added to it.

**Your experience in Rust.** Write a file with `pub fn experience() -> Experience` that changes
`Experience::default()`, the default experience of [`sighurt-config`](sdk/sighurt-config/)
(depending on `sighurt-api` alone; its licence is [below](#credits-and-license)), and build `sig`
with the file's absolute path in `SIGHURT_EXPERIENCE`:

```sh
SIGHURT_EXPERIENCE=$HOME/.config/sighurt/experience.rs cargo build -p sighurt-browser --release
sig --check-config      # which experience is compiled in, and every problem of it and of config.toml
```

Changing the file rebuilds only the configuration crate and `sig` itself. Without the variable,
`sig` runs `extensions/sighurt-config-example/src/experience.rs`, which changes nothing and shows
each kind of change in comments. A binding replaces only what it binds, so changing one key keeps
the rest:

```rust
use sighurt_config::prelude::*;

pub fn experience() -> Experience {
    let mut sig = Experience::default();

    // Bind a key and unbind another; every other key stays.
    sig.keys.normal().bind("e", "page.switch-engine").unbind("x");

    // A mode of your own, entered with a key and left with Escape. `strict` gives the page no
    // text and takes every key the mode doesn't bind, as normal does.
    sig.keys.add_mode(Mode::strict("zoom").indicator("ZOOM"));
    sig.keys.normal().bind("z", "input.mode zoom");
    sig.keys.mode("zoom")
        .bind("i", "page.zoom-in")
        .bind("o", "page.zoom-out")
        .bind("escape", "input.mode normal");

    // Several commands, written as the configuration file writes them.
    sig.keys.normal().bind("D", ["tab.duplicate", "tab.move left"]);

    // An action computed from what the browser shows. `None` takes the key and runs nothing.
    fn copy_title(browser: &dyn Browser) -> Option<Command> {
        Some(Command::ClipboardCopy(browser.active()?.title?.to_owned()))
    }
    sig.keys.normal().bind("y t", custom("copy the page's title", copy_title));

    sig
}
```

**Commands of your own.** An experience defines commands as `[commands]` does, in Rust: typed on
the `:` line, bound from `[keys]` in `config.toml` or to a mouse button, and listed on the help
page. `define` names a list of built-in commands; `define_fn` computes them when the command runs,
from its argument (the rest of the line) and what the browser shows then. The default experience
defines `help` this way.

```rust
sig.commands.define("work", ["tab.new https://example.org", "tab.new https://example.net"]);
// Typed as `:gh gusahlg/sighurt`; bound below to open the project's own page.
sig.commands.define_fn("gh", "a GitHub repository", |repository, _browser| {
    vec![Command::PageOpen(format!("https://github.com/{repository}"))]
});
sig.keys.normal().bind("alt-g", "gh gusahlg/sighurt");   // and in config.toml: "alt-w" = "work"
```

A computed command returns built-in commands only, at most 64; anything else runs nothing and is a
notice. It runs where it stands among a key's commands, seeing what the commands before it did, and
a held key never repeats it. `[commands]` in `config.toml` overrides a command of the experience of
the same name.

**A mode by address.** `sig.keys.mode("passthrough").auto_on("https://docs.google.com")` starts
that mode when the shown tab's address comes to match, and goes back to the mode it left when the
address stops matching, unless you left the mode yourself meanwhile. It is the same switch as
`input.mode`: it lifts no hold and grants a page nothing. The most specific pattern wins; two modes
with the same pattern are a problem of the experience. The help page lists the patterns with the
mode.

**Labels: text of your own.** A label is a line (or, in the window, a corner over the page) whose
text a function of yours computes from the same read-only view of the browser a custom action
gets. Here the tab's place, the key mode and the zoom on a line at the bottom of both frontends:

```rust
let place = label("place, mode and zoom", |b| {
    let zoom = b.active().map_or(1.0, |tab| tab.zoom);
    vec![Span::new(format!("[{}/{}] ", b.active_tab() + 1, b.tab_count()), Tone::Dim),
         Span::new(b.mode().to_uppercase(), Tone::Accent),
         Span::new(format!(" {:.0}%", zoom * 100.0), Tone::Muted)]
});
sig.ui.label(Side::Bottom, place.clone());          // the window: above the status strip
sig.ui.terminal.label(Side::Bottom, place);         // the terminal: above the command line
sig.ui.overlay_label(Anchor::TopRight, "hello");    // the window: over the page, while it says something
```

A span is text and a tone of the theme (`Text`, `Muted`, `Dim`, `Accent`, `Error`), never a colour.
The core asks the function again after every change of the browser's state and a frontend draws
the line again only when its answer changed; nothing asks it on a timer, so a label can't be a
clock. What it shows is contained like a page's title (at most 8 spans and 256 characters, no
control or bidi characters), a label line is the first line dropped when the page would lose its
last room, and a function that panics shows nothing, with one notice naming it. At most three
labels in each frontend; the configuration file can't write one.

`sig` checks the experience once when it starts, for both frontends: its keys go to the core and
its interface to the chromes. An experience with any problem (a bad key or command, a mode that
doesn't exist, a key that starts another) is not used: `sig` says what is wrong and runs the
default experience, and `sig --check-config` lists the problems and exits with 1, so a build can
fail on them. A function of the experience that panics is caught: its key is taken, nothing runs,
and a notice names the function. The configuration file's `[keys]` tables then apply over the
keys. `Experience::empty()` starts from nothing, as `[input] keymap = "bindings"` does. The tests
of `sighurt-config`, `sighurt-config-example` and `sighurt-core` use the API from outside.

**A chrome** implements `sighurt_ui::extension::Chrome`: it handles events (its configuration, the
window's size, a snapshot of the browser's state whenever something it could show changes, focus,
pointer input on its surfaces, keys the key engine passed, pasted text, its own commands), returns
actions (run a command, select or close a tab by its id, move the keyboard, copy, paste, repaint a
surface), lays out up to 8 named surfaces with their input areas and the page's rectangle, and
draws a surface as a scene with a `Pen` (rectangles, rounded and bordered ones, paths, shaped text,
in window coordinates), which the renderer `[ui] renderer` chose renders. Its kind checks
`[chrome.<name>]`, names its `chrome.<action>` commands and makes the chrome with the fonts `sig`
shares with its renderer. sighurt-ui's text, editing and drawing helpers (`Fonts`, `TextEditor`,
`Pen`) are there to use.

To add a chrome to `sig`: a feature in `apps/sighurt-browser/Cargo.toml` and the kind in the list in
`frontends/sighurt-gui/src/chrome.rs` (`CHROMES`):

```toml
[features]
chrome-one = ["dep:sighurt-chrome-one"]

[dependencies]
sighurt-chrome-one = { path = "../sighurt-chrome-one", optional = true }
```

```rust
pub const CHROMES: &[ChromeKind] = &[
    sighurt_ui::standard::KIND,
    #[cfg(feature = "chrome-one")]
    sighurt_chrome_one::KIND,
];
```

Then `[ui] chrome = "one"`. The worked examples are
[`sighurt-config-example`](extensions/sighurt-config-example/) (the experience) and
[`sighurt-chrome-line`](extensions/sighurt-chrome-line/) (a chrome); `crates/sighurt-api/tests/keymap.rs`
and `ui/sighurt-ui/tests/extension.rs` use the key engine's data and the chrome trait from outside their crates.

## Crates

| Crate | What it is |
|---|---|
| [`sighurt-browser`](apps/sighurt-browser/) | `sig`: arguments, process-wide setup, the choice of frontend |
| [`sighurt-runtime`](crates/sighurt-runtime/) | what every frontend shares: configuration and session files, the history of visited pages, the engine registry, carrying out the core's effects, downloads, diagnostics, shutdown |
| [`sighurt-gui`](frontends/sighurt-gui/) | the Wayland frontend: the event loop, the chrome's surfaces, engines bound to Wayland targets, the clipboard |
| [`sighurt-tui`](frontends/sighurt-tui/) | the terminal frontend: terminal I/O, the cell grid, the chrome as text, pages as kitty graphics or reflowed text, `sig --dump` |
| [`sighurt-semantic`](engines/sighurt-semantic/) | the DOM extraction script and bounded parser that give text mode a page's content (used by the Servo and WPE adapters) |
| [`sighurt-core`](crates/sighurt-core/) | browser state and policy: tabs, commands, the key engine, routing, history across engines, permissions, configuration; no I/O |
| [`sighurt-api`](crates/sighurt-api/) | the contract between them: ids, geometry, input, the engine trait and its events, services, commands, the data of the key engine |
| [`sighurt-wayland`](frontends/sighurt-wayland/) | the Wayland host: window, surfaces, targets, scaling, input, clipboard, shared-memory buffers, frame scheduling |
| [`sighurt-ui`](ui/sighurt-ui/) | the standard chrome, the chrome API and its helpers |
| [`sighurt-chrome-line`](extensions/sighurt-chrome-line/) | the line chrome |
| [`sighurt-config`](sdk/sighurt-config/) | the SDK for the experience: `Experience`, `KeysBuilder`, table handles and the default experience (its source Apache-2.0; it re-exports the AGPL `sighurt-api`) |
| [`sighurt-config-example`](extensions/sighurt-config-example/) | the configuration compiled into `sig`: the default experience, which you edit |
| [`sighurt-engine-servo`](engines/sighurt-engine-servo/) | the Servo engine |
| [`sighurt-engine-wpe`](engines/sighurt-engine-wpe/) | the WPE WebKit engine |
| [`sighurt-engine-wasm`](engines/sighurt-engine-wasm/) | the Wasm engine |
| [`sighurt-engine-demo`](engines/sighurt-engine-demo/) | the demo engine |
| [`sighurt-sdk`](sdk/sighurt-sdk/) | the guest SDK for Wasm apps |
| [`examples/`](./examples/) | Wasm apps, and the native backend of `fullstack-notes` |
| [`experiments/`](./experiments/) | the proofs the rewrite was built on (Servo and Wasmtime in one process, mixed rendering, WPE beside both) |

## Writing Wasm apps

A Wasm app is a Rust `cdylib` for `wasm32-unknown-unknown` that depends on
[`sighurt-sdk`](sdk/sighurt-sdk/) by path (it is not on crates.io). It draws its whole UI on a
canvas and polls input; there are no widgets.

```rust
use sighurt_sdk::*;

#[no_mangle]
pub extern "C" fn start_app() {
    log("Hello from Sighurt!");
}

#[no_mangle]
pub extern "C" fn on_frame(_dt_ms: u32) {
    canvas_clear(30, 30, 46, 255);
    canvas_text(20.0, 30.0, 24.0, 255, 255, 255, 255, "My app");
}
```

Host functions live in the Wasm import module `"oxide"`, Oxide's app ABI, so apps built for Oxide
(including with the [`oxide-sdk`](https://crates.io/crates/oxide-sdk) crate) run unchanged unless
they use Oxide's widget kit. The guide and the API overview are in [DOCS.md](./DOCS.md).

## Security

The engines run in `sig`'s process. That is a design for correct code, not a sandbox: an engine
that is exploited, or crashes, takes the browser with it ([SECURITY.md](./SECURITY.md) says what
holds and what doesn't). What pages say (titles, status text, addresses) is bounded and shown
contained; pages can't open `sig:` pages (Sighurt's own, such as `sig://help`, are Wasm
programs with no network that only you open, each granted only what it needs), can't write the
address line, and open a tab or move
the tab to another engine only right after a click or key press of yours. Wasm apps get no WASI
and only the host functions Sighurt registers, with camera, microphone, location and screen
capture behind a prompt. Servo and WebKit pages get their engines' web security; WebKit's pages
run in its own sandboxed web processes. `sig://terminal`, off by default, is a shell with your
full rights, and `sig://config`, on by default, runs your editor with them: the sandbox holds
their terminal emulator, not the programs. To report a vulnerability,
see [SECURITY.md](./SECURITY.md).

Logins stay across runs: each engine keeps its own cookies in its profile, which only you can
read (0700 directories, 0600 files). Only persistent cookies are kept; session cookies end with
`sig`, and HTTP passwords are never written. Servo saves its cookies within 5 s of a change, so
a crash loses at most that; WebKit saves them as they change and refuses third-party cookies.
Servo 0.7 doesn't enforce SameSite yet. Per-site controls (`site.forget` and a strict mode that
keeps only the sites you name) are planned ([site-data.md](./docs/rewrite/site-data.md)).

## When sig crashes

The engines run in `sig`'s process, so a crash in one ends the browser. On Linux and macOS the
`sig` you started is a small supervisor (`sig-supervisor` in the process list), and the browser
is its child: when the browser is killed by SIGSEGV, SIGABRT, SIGBUS, SIGILL, SIGFPE, SIGTRAP or
SIGSYS, the supervisor puts the terminal back (for `sig --tui`), records the crash, and starts
the browser again with your tabs restored and a notice saying so. If it crashed within 10
seconds of starting, the next one loads no page: your tabs are there and a home tab is shown,
so a page that crashes `sig` as it loads can't do it again at once. The third crash within a
minute ends the supervisor by the same signal, with a line on stderr.

Each crash is one line in `crashes.log` beside the session (`~/.local/state/sighurt/crashes.log`,
mode 0600, the last 200): the time, the version, the frontend, the signal, the browser's pid,
how long it ran and which restart it was; never an address or anything of a page. Signals sent
to the `sig` you started (SIGTERM, SIGINT, SIGHUP, SIGUSR1, SIGUSR2, SIGQUIT) are passed on to
the browser, and `sig` exits as the browser did; killing the supervisor with SIGKILL makes the
browser quit by itself on Linux. `pkill -x sig` reaches the browser only. `--no-restart` or
`SIG_NO_RESTART=1` runs without the supervisor (under a debugger, say). For a backtrace of a
crash, `coredumpctl list sig` then `coredumpctl debug <pid>` (the browser's pid is in
`crashes.log`). The supervisor is not a sandbox: it contains nothing, it only starts the browser
again. Windows has none ([PORTING.md](./docs/rewrite/PORTING.md)).

## Development

[CONTRIBUTING.md](./CONTRIBUTING.md) covers the checks, the end-to-end tests and how to add an
engine, a command or a host function. [ROADMAP.md](./ROADMAP.md) lists what is next.

## Credits and license

Sighurt started as a fork of [Oxide](https://github.com/niklabh/oxide) by Nikhil Ranjan.

Licensed under the GNU Affero General Public License, version 3 or later (`AGPL-3.0-or-later`);
see [LICENSE](./LICENSE) and [NOTICE](./NOTICE). Oxide is Apache-2.0: its license notice and the
Apache License are in [LICENSE-APACHE](./LICENSE-APACHE), and the code that came from it remains
available under Apache-2.0 from Oxide. The guest SDK (`sighurt-sdk`) and the example apps stay
Apache-2.0, so Wasm apps built with them may use any license. The configuration SDK
(`sighurt-config`) is Apache-2.0 too, but it depends on and re-exports `sighurt-api`, which is
AGPL-3.0-or-later: a configuration built with it today is combined with AGPL code and compiled
into `sig`, so it is not freely licensable the way a Wasm app is. An experience is compiled into
`sig`; loading one as a separate module is not planned. `sighurt-engine-servo` is
`AGPL-3.0-or-later AND MPL-2.0`; `sig` built with Servo links Servo, which is MPL-2.0, and `sig`
built with WPE WebKit loads WPE WebKit's libraries (LGPL and BSD licenses) dynamically.
`sighurt-engine-cef` is `AGPL-3.0-or-later`; the CEF and Chromium BSD notices are in
[that crate's README](engines/sighurt-engine-cef/README.md). Ladybird is BSD-2-Clause and is
loaded at run time; the shim and `sighurt-engine-ladybird` are `AGPL-3.0-or-later`.
`sighurt-engine-netsurf` is **GPL-2.0-only**. Do not distribute a `sig` binary built with
`engine-netsurf`; building and running it yourself is personal use.
