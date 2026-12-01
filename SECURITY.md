# Security Policy

## Supported Versions

| Version | Supported          |
|---------|--------------------|
| latest  | :white_check_mark: |

## Reporting a Vulnerability

If you find a security vulnerability in Sighurt, please report it privately. Use GitHub's private vulnerability reporting on this repository: open the **Security** tab and choose **Report a vulnerability**. Do not open a public issue.

Please include:

- A description of the vulnerability and its potential impact
- Steps to reproduce the issue
- Any relevant logs, screenshots, or proof-of-concept code
- The version or commit hash you tested against

We will acknowledge the report and keep you informed while we investigate.

## Scope

These areas are in scope:

**Browser (`sighurt-core`, `sighurt-ui`, `sighurt-wayland`, `sighurt-browser`)**

- What pages send (titles, status text, addresses, requests) crashing `sig`, exhausting its memory or getting around the bounds below
- A page that writes the address line, makes its title look like the address, opens `sig:` pages or runs a browser command
- A page opening tabs without a click or key press of the user's, or moving its tab to another engine without the user's click on that link, or while the user's own address loads; downloads that get around the throttle; files written outside the download folder, or named to hide what they are
- Privileged services (clipboard, downloads, file pickers, external URLs, permissions) granted to the wrong document or without the user
- Routing that sends content to an engine or a scheme it should not reach

**WASM engine (`sighurt-engine-wasm`)**

- **Sandbox escapes**: guest modules reaching anything beyond the registered host functions
- **Host API abuse**: exploiting a host function beyond its intended scope, including guest pointers and lengths that read or write outside guest memory
- **Resource exhaustion**: making the host allocate without bound (draw lists, images, text, timers, workers, network buffers), or a guest that keeps the browser from responding despite the fuel, time and memory limits
- **Permission bypasses**: using the camera, microphone, geolocation or screen capture without a grant, or getting around a manifest's declarations
- **Cross-origin data leaks**: one app reading another origin's session or persistent storage, or inheriting its grants
- **File-picker misuse**: an app reaching files the user did not pick

**Servo and WPE WebKit engines (`sighurt-engine-servo`, `sighurt-engine-wpe`)**

- Bugs in how Sighurt embeds them: requests that bypass the browser's policy, navigations the browser was not asked about, page data in the logs. Report vulnerabilities in Servo itself to the [Servo project](https://github.com/servo/servo) and in WebKit to [WebKit](https://webkit.org/security-policy/).

## Out of Scope

- Denial of service through excessive fuel use in the WASM engine (mitigated by design)
- Bugs in upstream dependencies, including Servo, WebKit and Wasmtime (report those to the respective projects)
- That a compromised Servo or WebKit can take over `sig`: the engines run in its process, as described below
- Keymaps and chromes compiled into `sig`: like the engines, they are trusted code
- Issues requiring physical access to the user's machine

## Disclosure Policy

- We follow **coordinated disclosure**. Please don't disclose a vulnerability publicly until a fix is released or 90 days have passed since acknowledgment, whichever comes first.
- Reporters are credited in the release notes unless they ask to stay anonymous.

## Security Design

### The engines run in `sig`'s process

Servo, WPE WebKit's UI-process half and the Wasm engine are libraries compiled into `sig`, and there is no IPC between them and the browser. The contracts between the browser and its engines keep correct code correct; they are not a sandbox. Code execution in an engine is code execution in `sig`, with the user's privileges, and a native crash in an engine ends the whole browser. Isolating an engine would take a restricted worker process, which Sighurt doesn't have. On Linux and macOS the process the user starts is a crash supervisor that starts the browser again after a crash, with the session restored (`docs/rewrite/recover-2026-11-29.md`): it is the same program forked before anything starts, holding the same privileges, and it contains nothing. A page that crashes the browser crashes it again after a restart; the supervisor only keeps the cost down (no page is loaded after a crash within 10 seconds of a start, and the third crash within a minute ends it). Its `crashes.log` holds no address or page data.

What each engine adds of its own:

- **Servo** runs its script, layout and network threads in `sig`'s process.
- **WPE WebKit** runs pages in its own web processes, each in a bubblewrap sandbox (its own network, PID and UTS namespaces, a seccomp filter, read-only binds), and networking in a network process that WebKit doesn't sandbox. A crashed web process fails its tab, which a reload brings back. WebKit's UI-process code runs in `sig`.
- **The WASM engine** runs apps under Wasmtime, which isolates their memory, with the limits below.

### What pages get

Engines report what pages do as events, and the browser core decides. Everything a page says is untrusted:

- Titles and status text are cut to 16 KiB and shown on one line with control and bidi characters removed; URLs over 2 MiB are dropped, never shortened. Addresses are shown decoded only where that can't hide or fake part of them.
- A page can't write the address line, run a browser command through a URL, open `sig:` pages, or open `file:` URLs unless it is a `file:` page itself.
- A page opens a new tab only within 5 seconds of a click or key press in it, one tab per click or key press. It moves its tab to another engine (a link the routing gives another engine) only within 5 seconds of the user's click on that very link (the link the page's status text named at the press), using up the same click, and never while the tab loads an address the user asked for.
- Page-initiated downloads, a Wasm app's included, are limited to one a second per tab, and at most 8 run at once in all; more are refused with a notice. A Servo page can have `sig` itself fetch only addresses of its own: a download link of its own origin (the adapter drops any other) and its own address when Servo can't show it or it is an attachment, with Servo's cookies for each request; WPE WebKit's downloads are WebKit's own transfers. CEF's downloads and a Wasm app's `download_url` name any http or https address, which `sig` fetches without cookies, loopback and private addresses included. `page.save` is the user's: it fetches the shown tab's committed http or https address, whatever host it names (`localhost` and private networks included, as the user could open them), and a redirect is followed only to http and https. Every request of a fetch asks the engine's cookies for its own address, so a cookie never follows a redirect to another site. Files go into the download folder (never the home folder itself), named after the last part of the suggested name without dots or whitespace at its ends and without control or invisible formatting characters, cut to 200 bytes.
- The clipboard, file pickers and handing a URL to the desktop need a click or key press in the page. Only URLs `sig` doesn't open itself go to the desktop (`mailto:`, an app's own scheme; a link to one that a page hands over, as Servo and WPE WebKit do, is such a request and uses up the click), and never one that makes the desktop mount a share or connect to another machine, perhaps with credentials it keeps (`smb:`, `nfs:`, `sftp:`, `ftp:`, `dav:`, `ssh:`, `telnet:`, `vnc:`, `rdp:`, GVfs's `admin:` and the like). Camera, microphone, location and screen capture need the user's answer to a question (below), which starts on Refuse. A request acts for one document and is dropped when that document goes. Anything `sig` doesn't know is refused. It has no file dialog either: a page's file chooser is answered by the user typing a path (below).
- Password fields go to the input method marked sensitive and hidden, without their text.
- A page's question (`alert`, `confirm`, `prompt`, "leave this page?", a `<select>`, HTTP
  authentication, a permission) is one prompt the core holds: only for the page the front tab
  shows, while the page has the keyboard in a window that has it, and not right after its tab came
  to the front by itself; otherwise it is dismissed at once with a notice, so a page in the
  background never takes the keyboard. The first line of a question names who asks in `sig`'s own
  words, from the host the core knows (never the page's text); the page's message is contained and
  shown only below it, and page text never reaches the address line or a command. A question's
  answer is data for the page: no answer runs a command the page chose. A page that asks three
  dialogs within ten seconds gets no more until it loads another page, and at most three
  questions wait behind the open one. Every question is answered exactly once, also when its tab
  closes or its page goes. A password typed for HTTP authentication is shown as dots, is in no
  snapshot, log or diagnostic, is overwritten in memory when dropped, and lives only until it is
  handed to the engine (which keeps it for nothing: no persistence is asked).
- A file chooser (`<input type=file>`) is held by the core, not performed: only for the page the
  front tab shows, while the page has the keyboard in a window that has it, after a key press or a
  click in it within 5 seconds (a page in a background tab, in an unfocused window, or firing
  while the user types in the line is cancelled and cannot take the address line; the chooser
  ends the page's element fullscreen), and the user types the
  path (`file.choose <path>`, `~` or absolute) in the line, so the page chooses nothing and never
  sees the path, only what its engine makes of the file. `sig` checks that the path names an
  existing regular file (a folder for a folder request) with a `stat` that opens nothing, then
  gives the engine the path, which opens the file itself: there is no staging copy, so a local
  process that can swap files under the user's directories between the check and the open is
  outside what `sig` defends against. Paths with control characters or that are not UTF-8 are
  refused, since engines read paths as text. The `stat` runs on the owner thread, so a path on a
  mount that does not answer blocks `sig` meanwhile. Escape leaves the line, and the request ends
  with the next key or click delivered to the page or the next command that is not
  `file.choose` (until then `file.choose` still answers it); a click in the page, a replaced
  document, a closed view or a tab leaving the front cancels it at once; a refused path leaves it
  pending. The notice names the page's host: Servo does not tell which frame's field asked.
- A paste may hand a page files (a picture on the clipboard, or copied files, which `sig` reads
  itself): only when the engine's own paste key was pressed in the page in front, or the user's
  own `page.paste` command was run for it (the command counts as that key press and as nothing
  else), with the keyboard, in a focused window, at most 2 seconds before, and the user is told what became of
  the files in which site (pasted, not claimed, not pasted, or maybe not arrived). A page's own
  clipboard read gets text only. Copied files are read as regular files only (a FIFO, a device or
  a directory fails the paste and is never opened), at most 16 files and 16 MiB, and the page
  sees each file's base name, never its path. In the terminal `sig` runs `wl-paste` (and, for a
  picture a page copies, `wl-copy`) from `PATH`'s absolute directories, with no argument from a
  page.
- `sig` trusts what other programs put on the clipboard, as every browser does: copied files
  (`text/uri-list`) and pictures are the user's copy. A page in `sig` cannot put file names
  there: a page's clipboard write keeps only text and HTML and at most one `image/png` (a site's
  "copy image": checked to be a PNG, at most 16 MiB, under the click-or-key rule of any write),
  so no page can plant the name of a local file for a later paste to read.
- The user's own picture copy (`page.hint image`) fetches the address the page names for the picture
  (`http:`, `https:` or `data:`; redirects by hand, to the web only), with that engine's cookies for
  each hop, no `Referer`, at most 16 MiB, and puts only a PNG that `sig` checked or made itself (a
  decoded JPEG, GIF or WebP, under size limits) on the clipboard. The page chooses the address, so
  the user's pick can make `sig` request a host the page names, loopback and private addresses
  included, as a download of a link does; nothing but the PNG is kept.
- The diagnostics and the logs hold no clipboard contents, credentials or page data.

### `sig://terminal` and `sig://config` run programs with your full rights

`sig://terminal` runs your shell, and `sig://config` runs your editor on `sig`'s configuration file. Each program runs as you, with your full rights, as in any terminal: your files, your credentials, your agent sockets, your shell's startup files; an editor can run shell commands too. Sighurt's Wasm sandbox contains the pages' terminal emulator, the code that reads what the program prints; it does not contain the program. `sig://terminal` is off unless the configuration turns it on (`[pages.terminal] enabled = true`). **`sig://config` is on by default**, so that the configuration can be edited from the browser before it is ever written; `[pages.config] enabled = false` turns it off.

- **What runs is the browser's choice, and each page has one program.** `sig://terminal` may start only the shell and `sig://config` only the editor; the core checks it from its own record of the page. `sig` builds the command (`[pages.terminal] command`, else `$SHELL`, else `/bin/sh`; `[pages.config] editor`, else `$VISUAL`, else `$EDITOR`, else the first of `nvim`, `vim`, `vi` and `nano` in an absolute directory of `PATH`, with the configuration file as an argument of its own; never through a shell; a program named without a directory is looked up by `sig` in the absolute directories of `PATH`, never in a relative or empty entry), its environment and its directory. A program starts only after a fresh Enter press or a click in the page itself while its tab is shown and the window has the keyboard: a held key's repeats, a key pressed in another tab whose commands switch to this one, and keys and clicks while a program runs (they are its own) start nothing. Web pages and Wasm apps can't open these pages or reach a terminal.
- **The program gets the terminal and nothing else of `sig`'s**: the terminal on descriptors 0 to 2 (every other descriptor of `sig`'s is close-on-exec), default signal handling, an empty signal mask and a session of its own. Its environment drops `sig`'s own variables and those describing the terminal `sig` runs in; that is hygiene, not isolation.
- **The emulator reflects nothing.** It answers only queries with fixed answers or answers made of its own state (device attributes, status, cursor position, its size in cells and pixels, the graphics protocol's OK or error for a numbered command) and never sends back what the program sent (no title report, no colour report, no terminfo or setting echo). A paste has ESC and the other control characters removed (tabs and line breaks stay), so it can't type keys or end a bracketed paste early.
- **The program can't reach a clipboard.** OSC 52 (a program writing or reading the clipboard through the terminal) is not honoured: what a program prints can come from a file, a download or another machine, and the browser's only rule for a page writing the clipboard is a click or key press in the page in the last 5 seconds, which typing renews all the time. The user's own copies and pastes (a selection, Ctrl+Shift+C, Ctrl+Shift+V, Shift+Insert, the middle button) go through the browser's clipboard service with the rule every page has: a click or key press in the page in the last 5 seconds, which a read uses up. Only these two pages have that grant; a paste is filtered as above.
- **Images are decoded with bounds.** Images a program sends (kitty's graphics protocol, sixel) are read inside the sandbox: sixel and raw pixels are decoded there, a PNG's size is read from its header and the PNG decoded by the host's image decoder, the one every Wasm app's images go through (at most 4096 by 4096 pixels). Each image is at most 24 MB, all together 64 MB and 256 images, placements 1024; the page reads no file, temporary file or shared memory a program names. Mouse reports to the program are fixed in form (button and cell) and come only from the pointer over the page; while the page's input is held after it came to the front by itself, it gets no wheel or motion until a click in it, and the terminal frontend gives it no pointer event while it is not drawing it.
- **Ending it.** Closing the tab, navigating away, reloading, turning the page's setting off and quitting send SIGHUP to the program's process group and SIGKILL after 2 seconds, and `sig` reaps the program: no child of `sig` is left. Jobs the shell put in process groups of their own, programs that ignore SIGHUP after `disown`, and detached sessions get the terminal's hang-up and may survive it, as in any terminal. At most eight programs run at once, shells and editors together.
- **A flood waits.** The program's output is held in a queue of 1 MiB; a program that writes faster than the page reads waits in its `write`.

### `sig --tab` and `sig.sock`

The `sig` that owns the session (holds `session.lock`) listens on a Unix socket, `sig.sock`, in the state directory (mode 0600, in a directory of mode 0700; each peer's user id is checked with `SO_PEERCRED` on Linux). It takes **addresses only**: at most 16 of at most 8 KiB each and an activation token, in a request of at most 64 KiB read within 2 seconds, from at most 4 connections at a time. It is not a command channel: no command, key or setting crosses it, and an address is handled as `tab.new <address>` handles it (the core's own rules; the new tab's page input is held until you take it). A program of the same user could already start `sig` with any address, so it gains nothing it did not have. `sig://terminal` opened this way still needs your own key press or click to start its shell. A stale socket file left by a crash is replaced by the next owner, and a `sig` that cannot bind it says so; `sig --tab` then starts another `sig`. There is no socket on Windows.

### WASM engine

1. **No WASI**: guests run in Wasmtime with no filesystem, environment or socket access.
2. **Capability-based APIs**: guests can only call host functions registered in the linker, and every guest pointer and length is checked.
3. **Permission prompts**: camera, microphone, geolocation and screen capture each need an explicit Allow per origin, which the engine's own prompt asks for and remembers per `(origin, capability)` for the life of the tab's view. A page can't hide the prompt and still have it answered.
4. **Manifest declarations**: an app that ships a manifest must declare the sensitive capabilities it may request. Undeclared ones are denied without a prompt.
5. **Origin-scoped storage**: session and persistent storage are per origin. Session storage is cleared on cross-origin navigation.
6. **Limits**: fuel (500M instructions to start, 50M per callback), wall-clock time (10 s to start, 1 s per callback, so a guest that keeps calling the host is stopped too), 256 MB of guest memory, and bounds on everything a guest can make the host allocate.
7. **No clipboard**: clipboard access is always refused to apps. (`sig://terminal` and `sig://config`, built into `sig`, copy and paste through the browser's clipboard service under its rules; see above.)

### Sighurt's own pages

`sig://help`, `sig://config` and `sig://terminal` are Wasm guests built into `sig` from source in
this repository and run by the WASM engine. They are where the browser gives a page more than any
web page gets, so what they get is held at several layers:

- **Only the user opens them.** The core refuses a `sig:` address to every page that is not one
  of these, by any route (a link, a page's own navigation, a new tab, a navigation request, a
  history entry, a session file); only the address line, commands and session restore, and the
  pages themselves, open them. A restored page loads again and starts nothing.
- **Identity is the browser's, not the page's.** The core records which page a view is when it
  opens it, from its own routing, and keeps that for the view's life; a page's view loads only
  that page, and a view of anything else never loads a page. Privileges come from that record and
  from the module embedded in `sig`, never from an address the engine reports, an origin a request
  claims, or a downloaded copy of the same guest.
- **The privileged import module `sig`** is linked only into an internal page's document, never a
  worker's or a module it loads, and every function checks that page's grants again. The core
  then decides each request from its own record: help may ask for facts about the build and the
  configuration (never the configuration's text); config may start the editor and ask which it
  is; terminal may start the shell. Starting a program also needs the page in front, with the
  keyboard, in a window that has it, and a click or key press in it.
- **No network, no code loading.** An internal page has a deny-all network policy, and fails to
  load if it imports the network, workers, module loading, files or devices.
- **Typing goes where you meant it.** After a tab comes to the front without your command (a page
  that closed its tab), its page gets no keys, text or paste until you click it or run a command.

`sig://terminal` is off unless `[pages.terminal] enabled = true`; `sig://config` is on unless
`[pages.config] enabled = false`. They run your shell and your editor with all your rights: the
Wasm sandbox contains the terminal emulator that draws them, not the programs or what you run in
them, and the programs' environment is hygiene, not isolation.
