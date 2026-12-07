# Sighurt rewrite: status

The specification is [`sighurt-rewrite-plan.md`](../../sighurt-rewrite-plan.md); section numbers
below refer to it. The pre-rewrite browser is at git tag `gpui-baseline`.

Tick a pass criterion only with evidence, and link or name it: a test, a measurement, a run on
a named machine and compositor. A criterion that turned out not to hold goes in the decisions
log with what was decided instead.

## Where things stand

**Latest release: 1.2.1** (7 December 2026, decision 180): what a hand does on a page works
(WPE WebKit had lost every pointer release: openfront.io's map takes clicks and drags; Servo
types "@" and every other AltGr or Caps Lock character and drags a slider); pages no longer go
dark (Servo's style engine keeps what an animation that fills forwards left; WebKit's tiles are
painted on the CPU on NVIDIA); ChatGPT is set in a sans face (Servo takes fontconfig's stand-in
for a font the system lacks); adopted style sheets are on (archive.org); `f` shows its hints
after a text field was used; a visited page's memory goes back to the system and WebKit's
processes end with `sig`; the terminal's encoders, the chrome's CPU renderer and the session
file are faster. Before it: 1.2.0 (2 December 2026, decision 179), 1.1.0 (17 November 2026,
decision 159), 1.0.0 (6 November 2026, decision 144) and 0.10.0 (31 October 2026, decision
120). The snapshot below predates some
of the decisions that amend it (Servo is 0.7, the modal keymap is now the example
configuration); the decisions log is current.

`sig` (`sighurt-browser`) is the rewrite's browser, on Wayland, with its engines compiled in and
no IPC: Servo 0.5 (the default engine for the web, presenting GL straight into its page
subsurface), WPE WebKit 2.52.6 (for the sites the configuration gives it, presenting its
DMA-BUFs) and the Wasm engine (Oxide's app ABI, drawn on the CPU), plus a demo engine for tests.
The chrome is drawn on the CPU; the core is plain Rust with no I/O. Keymaps and chromes are small
traits (extension-api.md), with the defaults built on them and one proof each: the modal keymap
and the line chrome. The old `sighurt-ipc`, `sig-wasm` and GPUI chrome are gone (at tag `gpui-baseline`).

- **Milestones.** M0, M1, M2, M3 and M5 pass. M4 passes with Stop's one Servo 0.5 limit accepted
  (decision 80). M6 is open (its daily workflows are for the user to name). M7 has its comparison
  (decision 79): the readback criterion holds; memory growth and the remaining regressions await
  decisions, and River and a second compositor family are still to be measured.
- **WPE WebKit** is a default engine of `sig` (decision 78); **the configuration and the extension
  API** are built to the design's 18 steps (decisions 67, 68 and 74–77).
- **CEF, Ladybird and NetSurf** are opt-in engines, in no default feature set (decisions 117–119,
  31 October 2026). CEF is Chromium through CEF 150.0.22. Ladybird is the pinned nixpkgs LibWeb
  with one LibWebView patch. NetSurf 3.11 runs in-process; its crate is GPL-2.0-only, and a
  `sig` built with it is for personal use.
- **Verified last** (the section "Final verification and documentation", at the end of the
  milestones): every end-to-end suite, unit tests and clippy on every feature set, a configuration
  showcase, and a short live run of `sig` with all three engines on River. README, DOCS, SECURITY,
  CONTRIBUTING, ROADMAP, CLAUDE.md and CI describe this state.
- **Then the wave's three reviews were applied** (section "Review fixes", decisions 82–86): links
  move a tab only when the user pressed them, a Wasm app's downloads go through the browser,
  WebKit is opened on first use and its processes end with the last WPE page, retained views are
  bounded by cost, and `shell.nix` pins the Rust toolchain; every suite was run again.

### Paused on 23 October 2026: the terminal in tmux, Servo text, persistent logins

The user's report ("basically all keybindings in the TUI malfunction") was tmux: sig ran inside
tmux 3.7 (extended-keys off, no passthrough), so no kitty graphics, so text mode, and Servo had
no text mode: a blank page where nothing visibly responded. The keys arrived (a byte trace from
the user's pane, and diagnostics showing `e` switching engines). Done and committed on `rewrite`
(`git log a54108a..rewrite`): the github.com WebGL abort in the terminal (552c5be), decisions
108–112 below, the terminal-layer fixes of an Opus review (5a3ffc3), sixel graphics and
text-mode forms (e56c958), Servo's extraction budget (a3959f3).

**Saved, not on `rewrite`:** `wip/2026-10-23-tui-app-fixes` (4549999), Grok's untested app.rs
work, also uncommitted in the working tree: the terminal's half of decision 108 (send
`PageTyping(!text_mode)`), discarding old-layout output on resize, terminal modes off and tty
input flushed before engines shut down at quit, text-mode presents at most 2 a second and none
for engines without semantics, the NO_SEMANTICS message, the demo engine reporting a focused
field. Build, test, review, then commit. Prompts and reports:
`~/.local/share/sighurt-handoff/2026-10-23/`; the site-data design: [site-data.md](site-data.md).

**Next, in order:**
1. Finish the WIP above (tests: `tools/cargo test -p sighurt-tui --features engine-demo`,
   `-p sighurt-browser --no-default-features --features frontend-tui,engine-demo`, clippy).
2. `sig --dump https://chatgpt.com/ --engine servo` sometimes prints its text and then never
   exits (1 of 2 runs; Script and ResourceManager threads running, the main thread sleeping;
   `chatgpt-dump-hang/` in the handoff). Also: when the dump's parent is killed, sig survives
   as an orphan. Find where the dump's shutdown waits.
3. Persistent logins, phase 1 (decision 113): WPE persistent SQLite cookies; vendored
   servo-net with an incremental atomic writer; 0700/0600; EndSession at start. Then GPT-6
   Astra reviews the design (it hit its usage limit today) before phase 2.
4. Measure, then speed up, the terminal's graphics path (prompt F in the handoff: 141 ms for
   one Servo present on the user's machine).
5. A live check in the user's Rio + tmux with a fresh build (sixel, Servo text, keys), then
   copy the build to `target/try/sig`.
6. Docs: CLAUDE.md and README still say sixel is designed, not built; TUI.md §3/§6/§10 on
   Servo semantics and text-mode fields.
7. Astra review of the day's commits.

### Paused on 21 October 2026 (evening): close to 0.8.0

Everything verified is committed on `rewrite` (`git log f096f08..rewrite`): the terminal keys
in Rio and kitty, the GUI's engine button, WPE semantics, text mode in `sig --tui` and
`sig --dump` (38 of the 40 corpus sites read well, `bench/compat/results/2026-10-21-dump-wpe-frames/`),
two rounds of terminal review fixes (GPT-6 Astra), the hardening of `sighurt-semantic`
(decision 98), WPE's video and a11y fixes (decision 103), Servo 0.7 merged (decision 101; Servo
0.7 is built only on louise-pc so far, in `~/repos/sighurt-servo07`), README and CLAUDE.md for the
terminal frontend. `rewrite` passes the non-Servo suites here; with Servo 0.7, louise-pc ran
build, clippy and the engine, runtime and GUI tests (engines.sh 279/0 on the merge's branch).

**Saved, not on `rewrite`:**
- `wip/2026-10-21-servo-review` (627a061, b2771c9): fixes for an Opus review of the Servo 0.7
  merge, by Grok, stopped at wrap-up. **P0: Servo 0.7 made `webcrypto` an opt-in feature, so
  `window.crypto` was missing** — turned on and verified (`crypto.randomUUID()` works; build,
  clippy, engine lib and offscreen tests pass). This likely explains decision 101's
  stackoverflow/amazon "0.7 regressions": reopen that diagnosis with the corpus. Also: GitHub
  body swaps taken as new documents (navigation.rs), held history changes not waking the loop,
  console logging at debug only with rate limits (page data rule), the dialog stylesheet
  trimmed, the inert software adapter retry removed, `bench/compat/run --post-settle`. Not run on
  it: engines.sh, the 40-site corpus, and the IntersectionObserver on/off conclusion (on: 18/18
  runs; off: stopped at 12/18; results committed on the branch).
- `wip/2026-10-21-r1-env-seal-not-adopted` (decision 102) and
  `wip/2026-10-21-pre-move-stash-with-videos` (the stashes, kept as branches).
- Worker prompts and reports: `~/.local/share/sighurt-handoff/2026-10-21/` (outside the repo;
  `/tmp` is wiped on reboot). Worker logs: `~/.local/state/ai-worker/logs/`.

**To 0.8.0, in order:**
1. Finish `wip/2026-10-21-servo-review`: rerun the IntersectionObserver off runs (keep it on
   only without a post-settle repaint loop), engines.sh and the corpus on louise-pc
   (`SIG_REMOTE_DEST=repos/sighurt-servo07 tools/remote …`); merge it into `rewrite`; amend
   decision 101.
2. Text mode in `sig --tui` has the bug `--dump` had (49d73a7): it gives engines an empty page
   area and takes no frames, so pages that draw on animation frames (YouTube's consent dialog)
   or commit only once frames are taken (archive.org) show no text. Give text mode a real page
   area and present the frames without showing them; amend decision 104.
3. Rerun the terminal pty tests with every engine compiled in on louise-pc (they failed only
   on a stale demo library, 6dcd886).
4. Build Servo 0.7 on this desktop (`SIG_WHAT="servo build" tools/cargo build -p sighurt-browser`,
   long), run CLAUDE.md's full pre-commit list, `apps/sighurt-browser/tests/engines.sh`,
   `frontends/sighurt-tui/tests/real-terminals.sh`; copy `target/debug/sig` to `target/try/sig`
   for the user.
5. A final GPT-6 Astra review of the day's work (it hit its usage limit on 21 October).
6. The user's last step: bump `[workspace.package] version` (0.7.0) to 0.8.0, merge `rewrite`
   into `main`, push.
After 0.8.0: Servo semantics (text mode for Servo pages), `--dump` printing `<title>` when a
page has no heading, crate organization steps 2–4 (`docs/crate-organization.md`).

### Paused on 17 October 2026 (evening): where the terminal frontend and compatibility work stand

Committed on `rewrite` today (decisions 88–98): the AGPL relicensing; the split of `sig` into
`sighurt-runtime`, `sighurt-gui` and a thin `main`; the CPU frame and semantic contract in
`sighurt-api`; `sig --tui` in graphics mode (kitty) with Servo, WPE, Wasm and the demo engine;
`[tui]` and the terminal's default keys; `page.switch-engine` and `--engine`; Servo's
off-by-default features in `[engines.servo]`; the site corpus (`bench/compat/`); and
`sighurt-semantic` (extraction script and parser, not yet run in a page).

**Unfinished work** is saved on branch `wip/2026-10-17-shutdown` (one snapshot commit on top of
`rewrite`, not built or tested as a whole; the same changes are still uncommitted in the
working tree). Resume each from there:

1. **Keys in real terminals (highest priority: the user can't use `sig --tui` in Rio).**
   Reproduced in Rio 0.5.28 with the user's config in a private headless sway: pages render, but
   Enter isn't recognized (Rio sends kitty CSI-u, e.g. `\x1b[13u`) and characters typed right
   after `o` reach the keymap before the address line opens (`google.com` became `ogle.com`).
   Partial fix in `frontends/sighurt-tui/src/term/{keys,parser}.rs` and `app.rs`; a real-terminal check
   `frontends/sighurt-tui/tests/real-terminals.sh` (Rio and kitty in headless sway) was being written. Then
   refresh `target/try/sig`, which the user runs.
2. **The terminal review's findings** (GPT-6 Astra, after the keys): restoration can be cut
   short under output backpressure (also seen as a truncated last kitty frame at quit); a resize
   can stall Servo's frames (`frame_requested` stays set); input reading unbounded; the kitty
   encoder allocates before its cap; late capability replies never relayout; mouse releases
   outside the page dropped.
3. **R1** (partial in `crates/sighurt-runtime/src/session.rs`): forget the frontend's target when
   `open_view` fails; and Servo's offscreen context mutates `DRI_PRIME`/`LIBGL_ALWAYS_SOFTWARE`
   after Servo's threads exist (possible UB) — not started.
4. **Text mode**: the renderer `frontends/sighurt-tui/src/textmode/` (partial, untested), WPE semantics
   `engines/sighurt-engine-wpe/src/semantic.rs` (partial), then Servo semantics, the app-loop
   integration and `--dump`; plus decision 98's hardening of `sighurt-semantic`.
5. **The GUI's engine button** (the user's feedback: no button look, no hover/pressed, no sign a
   switch is under way; repeated clicks): partial in sighurt-ui, sighurt-chrome-line,
   frontends/sighurt-gui/src/chrome.rs and sighurt-core.
6. **Investigations without reports yet**: Servo on github.com (a frozen, uninteractive page)
   and chatgpt.com (the login code field can't be focused or typed in) —
   `experiments/servo-input/`; WPE's green video rectangle on github.com, its "Can't connect to
   a11y bus" warning, and "ERROR: invalid option: JSC_SIGNAL_FOR_GC=12" from WebKit's child
   processes (JSC's option parser rejects the variable `sig` sets for WTF, decision 78) —
   `experiments/wpe-issues/` (its generated test videos are not committed).
7. **Servo 0.7** on branch `servo-0.7` (worktree `../sighurt-servo07`, built on louise-pc in
   `~/repos/sighurt-servo07`): passes its library and offscreen tests, clippy and engines.sh (0
   failed). Its corpus run, and the 0.5 corpus reruns with `experimental-features` and with
   `bench/compat/example-servo-compat.toml`, were queued on louise-pc and not finished; any
   partial results are in louise-pc:~/repos/sighurt-rewrite/bench/compat/results/. Adopt 0.7 only
   on those numbers.

Grok Build is no longer used (its balance ran out; the user said so): implementation goes to
Claude Sonnet and Opus subagents, reviews to GPT-6 Astra.

## Milestones (§23)

### M0 — Record the baseline and prove engine coexistence

Results, versions, environment and every decision: [`M0.md`](M0.md). The experiment is
`experiments/m0-coexist`; its evidence is a run on `louise-pc` on 27 September 2026, after
the independent review (`tools/remote tools/cargo run -p m0-coexist`: every check passed in
both initialization orders and both processes exited with 0; clippy `-D warnings` and rustfmt
clean). The inventory is [`compat-inventory.md`](compat-inventory.md).

Build/do:

- [x] Baseline measured: build the old browser (`sig`, `sig-servo`, `sig-wasm`) from a
  `git worktree` of `gpui-baseline`, run it on a named machine, compositor and small fixed
  workload, and record timing and memory. M7 repeats the same workloads, so write them down.
  [`bench/results/BASELINE.md`](../../bench/results/BASELINE.md):
  `gpui-baseline` revision 359cb36 in release mode (built from a `git archive` of the tag,
  not a worktree), on `louise-pc` (RTX 4060, driver 595.80) in headless sway 1.12 (GLES2,
  1280 × 800, scale 1), 16 workloads, 5 measured rounds after a warm-up, 96 runs, none failed,
  no crash; the only anomalies are the 6 `wasm-flood` runs, where the flooded browser did not
  handle ctrl+q within 10 s: startup, CPU, wakeups, PSS, frame rates, read-back and IPC
  bandwidth, input latency, and the build cost (16 min of cargo time). Set:
  `bench/results/louise/baseline/20260927-083430/`. It replaces the first set
  (`20260926-192032`, commit 58397a7), which lost keys to `wtype` (ctrl+q in 7 of 84 runs)
  and counted an unflagged GPU crash (BASELINE.md, "The first set, superseded"; decision 49).
  The workloads M7 repeats are the 16 of `bench/workloads.toml`.
- [ ] Required user-visible behavior of the baseline recorded (what the daily workflows are).
  The behavior is recorded (compat-inventory.md §1–§6); which of it the user's daily workflows
  rely on is for the user to name, and M6's pass criterion needs that list.
- [x] Wayland and driver environment recorded: River 0.4.8 with gharial 0.3.0, NVIDIA RTX 3070
  on the proprietary driver 595.99.02, Mesa 26.2.3, on `sighurt`; and the build machine
  `louise-pc` (M0.md, "Environment"). Dependency versions: M0.md, "Versions" (decisions 3–5).
- [x] Servo and Wasmtime compiled and linked into one executable: `m0-coexist`, which links
  the Wasm engine itself (`sighurt-engine-wasm`, so every native library it brings: FFmpeg,
  rodio/cpal/ALSA, Tokio, reqwest with rustls, OpenSSL through tokio-tungstenite, WebRTC,
  nokhwa/v4l, gilrs/libudev, rfd, image), from the root lockfile with no version change, and
  runs the engine's own runtime (step 3).
- [x] Both engines initialized in that program: JavaScript and Wasm executed, a guest trap,
  several views and stores, clean shutdown (M0.md, "Results", steps 3–11).
- [x] Process-global setup reviewed, each item decided and owned by `sig` (M0.md,
  "Process-global setup"; decision 26):
  - [x] Signal handlers: both orders ran with the other engine's handler on top; guest traps in
    Wasmtime and JavaScript Wasm traps in SpiderMonkey, at the same time on different threads,
    all reached the right runtime (steps 6–7).
  - [x] TLS provider: without one, `ClientConfig::builder()` panics in this graph (step 1);
    `sig` installs aws-lc-rs first, and reqwest follows it (step 2).
  - [x] Panic hook: specified, and the experiment's hook counts style-thread panics and leaves
    Servo working (step 8). A script-thread panic reaches Servo through the hook's
    `log::error!`: the panicking view gets `notify_crashed` and a view on another script
    thread goes on (step 9); that every view on the panicking thread fails is read from
    Servo's source (M0.md, open problem 9; decision 48). It never exits; Servo runs with
    `hard_fail: false`.
  - [x] Logging: the one `log` logger is Servo's `setup_logging()` (the only way script-thread
    panics reach Servo), called by `sig` on a Servo runtime built at startup; without Servo,
    `sig` installs `env_logger`.
  - [x] Profile path: `{data_dir}/sighurt/servo`, locked by the one runtime for its whole
    life; a second `sig` runs Servo without a profile (decided, not built yet). Servo writes
    the profile while dropping (step 11).
  - [x] Environment mutation and every exit path: only surfman mutates the environment
    (`LIBGL_ALWAYS_SOFTWARE`, `DRI_PRIME`; step 4 shows it); none of the old `process::exit`
    and `_exit` paths comes along (M0.md, "Exit paths").
  - [x] OpenSSL, which only the Wasm engine brings in: a guest's `wss://` connection
    initializes it with no `atexit` cleanup and no change to signal dispositions or the
    environment (step 3; M0.md, "OpenSSL").
- [x] Compatibility inventory recorded (compat-inventory.md):
  - [x] Commands: the 17 names in `sighurt_api::commands::Command::NAMES`, with their baseline
    behavior (§2).
  - [x] CLI: `-h`/`--help`, `-V`/`--version`, `--default-config` (printed the built-in
    configuration; not in the new `sig` yet), URLs and paths as arguments (§1).
  - [x] Configuration: `default_engine`, `[engines.<name>]` (`command`, `schemes`,
    `extensions`, `mime`), `[ui]` `home` and `search`, key bindings, `[ui.colors]` (§3–§4). At
    the baseline the bindings live in **`[ui.keys]`**, `[ui.keys.page]` and `[ui.keys.location]`;
    a top-level `[keys]` is rejected there (`gpui-baseline:sighurt-core/src/config.rs`, test
    `typos_are_errors`), although the old CLAUDE.md says `[keys]`. The inventory's decisions
    follow decision 28: key sequences and lenient loading are changes, not kept.
  - [x] SDK: the `"oxide"` import module, the guest exports (`start_app`, `on_frame`,
    `on_timer`, `on_event`), all 211 registered host functions by area, and the example guests
    as the compatibility corpus (§7–§8).

Pass:

- [x] A minimal combined program links and runs correctly: `m0-coexist` on `louise-pc`, both
  orders (M0.md, "Results"). No process boundary is needed for coexistence (decision 26).
- [x] No blanket unsafe workaround was needed to force compatibility: the experiment's only
  `unsafe` reads signal dispositions for the record.

### M1 — Prove mixed rendering in one Wayland window

The experiment is `experiments/m1-mixed`; [`M1.md`](M1.md) has the runs (L1/L2 on River with
the RTX 3070; G1–G3 in headless sway on the same GPU, N1–N3 on `louise-pc`'s RTX 4060, both with
sway's GLES2 renderer; H1/H2/A1/C1/N4 with llvmpipe), the measurements, the exact sequences and
the limitations. Tests: `cargo test -p m1-mixed` (8 unit tests: frame pacing, the refresh
driver, key text, the report and its bounded storage); clippy with `-D warnings` is clean (both
on `louise-pc` after the review fixes). `headless-checks.sh` now checks its own log (17 PASS/FAIL
checks). The independent review's fixes are decision 50; after them R1–R4 (`louise-pc`,
RTX 4060 and llvmpipe, fractional and integer) passed 17 of 17 checks each. Only the N1–N4 and
R1–R7 logs still exist ([`m1-runs/`](m1-runs/)); the L, G, H, A and C logs were on tmpfs and
were lost in a reboot, so their numbers survive only as transcribed in M1.md.

- [x] A real HTML page and an animated/WebGL test present through the GPU path. *L1/L2: GL
  "NVIDIA GeForce RTX 3070/PCIe/SSE2" on River; `animated.html` (CSS animation + WebGL 1) at
  the 120 Hz output's pace, 2 063 frames in 20 s.*
- [x] There is no ordinary page `read_pixels`/CPU image transport path in use. *Every run that
  reached its report: `read_to_image` 0, and with the audit on, 0 `glReadPixels`/`glGetTexImage`
  among WebRender's GL calls.*
- [x] Repeated resize, scale changes, hide/show, and teardown behave correctly. *G1/G2, N1/N2
  (NVIDIA) and H1/H2 (llvmpipe): 100–200 % fractional and integer scales, a 40-size storm, 6
  hide/show cycles; L1: 5 cycles with a frame callback outstanding at each hide; every run that
  closed normally: no protocol error, context destroyed before its surface, exit 0. R1–R4 add an odd-size page
  taken to scale 2 and back and a scale change while hidden; R7 (compositor killed) shows the
  ordered release on the error path. Caveat: a scale change can make Servo lay out one
  intermediate new-size/old-ratio state (M1.md), which M4 has to handle.*
- [x] Keyboard focus routes through the window to page/chrome correctly. *G1, N1, H1: keyboard enter
  only on the root; keys go to the page or the address field by logical focus; clicks, Ctrl+L
  and Escape move it; Servo reports focus and blur. R1–R4 check it by script, including a key
  held across a focus move reaching the page as its own key-up.*
- [x] Page animation does not cause repeated CPU chrome painting. *L1: 2 chrome paints during
  2 063 page frames; G3, N3, A1 and R5a/b: 2 during about 1 000.*
- [x] A static chrome-only experiment sleeps when there is no work. *C1: 0 loop wakeups in 10 s;
  a static Servo page too (L2, H1).*
- [x] Diagnostics identify the actual GL renderer and fallback mode. *GL and EGL strings and the
  presentation path in every log; llvmpipe runs say "SOFTWARE FALLBACK … not the GPU path".*
- [x] The result runs on the actual River/gharial system and GPU driver intended for use. *L1,
  L2: River 0.4.8, gharial 0.3.0, RTX 3070, driver 595.99.02; no screenshot (grim's toplevel
  capture fails on River, see M1.md). The L1/L2 logs were lost (tmpfs); the independent review
  read them before that. Repeating them needs the user's permission for a live run.*

### M2 — Extract the core and neutral contracts

Core half (`sighurt-core`, decisions 27–30 and 41): `update(&mut BrowserState, BrowserEvent) ->
Vec<Effect>` over tabs with stable ids, their views and the §20 view states; navigation
coordination (the shown page stays until its replacement is ready and has committed); history
segments with bounded retained views and records that reload honestly; routing without a
network probe; the 17 commands with the baseline's semantics; key bindings; service,
permission, pop-up and download policy with the baseline's page-data bounds; the session
snapshot; configuration format version 1, whose default file (`config::DEFAULT_CONFIG`) is
`sig --default-config`'s text. Not wired into `sig` yet. Tests: 42 unit tests in
`sighurt-core/src/*` and 41 in `sighurt-core/tests/browser.rs`, which drives the core as `sig`
will, events in and effects out, with a fake engine. The §25 core tests are
`a_closed_tab_ignores_late_events`, `an_engine_switch_keeps_the_tab_and_rejects_the_old_view`,
`same_document_history_is_the_engines_not_url_guesses`,
`back_and_forward_cross_retained_segments`, `an_invalid_reload_keeps_the_configuration_in_use`,
`permissions_belong_to_one_document` and `an_answer_for_a_replaced_document_is_dropped`. Each
guarantee was also broken on purpose (the late-event filter, closing views, the scope of a
runtime failure, per-document permission answers, the forward limit, consumed releases, stale
documents, keeping the page until commit, pop-up activation, pruning on commit, typing mode,
the retained-view bound, a failed reload): each of the 13 breakages failed the test meant for it.
After the review (decision 41), 15 more breakages in a scratch copy each failed the test meant
for it: forgetting superseded requests (`quick_traversals_are_known_when_they_commit`), pruning
on same-document page commits, keeping a cancelled switch view, a stopped record reloading
itself, back not leaving a loading record, a repeat starting a binding, accepting unknown `[ui]`
keys, checking the version late, dropping unknown top-level keys, ignoring each of the history
traversal and page zoom capabilities, one view per page for engines without history,
`OpenFailed(Runtime)` failing only the view, an unchecked session and web pages opening `file:`
URLs.

Open for integration: a page's own cross-document traversal or reload in a segment with later
segments still discards them (decision 41: it needs the engine to say what a commit did, which
waits for the Servo adapter); the Wasm engine's history starts afresh with each document, so
after `page.open` of another app in the same Wasm view, back skips the previous app; a download
that an engine finds while loading a page that never commits can't be asked for, since service
requests act for a committed document.

- [x] Core tests run without a display or either engine: `cargo test -p sighurt-core` with
  `WAYLAND_DISPLAY`, `DISPLAY` and `XDG_RUNTIME_DIR` unset, 83 tests passed (this machine,
  26 September 2026, after the review); the only engine is the tests' fake.
- [x] UI/platform types are absent from the core's dependency graph: `cargo tree -p
  sighurt-core -e normal` lists 43 crates, sighurt-api, serde, toml, url and their parsing
  dependencies (idna, icu_*, winnow, …): nothing of GPUI, Wayland, Servo, Wasmtime or graphics.
- [x] Late events for closed/replaced views are rejected: `a_closed_tab_ignores_late_events`
  and `a_replaced_view_is_forgotten` send every `EngineEvent` variant for a closed and an
  evicted view, and a late `ServiceDone` and `PermissionAnswered`: no effect, tabs unchanged.
  Events from the wrong engine (`a_replaced_view_is_forgotten`), the failure of a superseded
  navigation (`stale_and_superseded_navigations_are_ignored`) and requests of replaced documents
  (`an_answer_for_a_replaced_document_is_dropped`) are dropped too; a superseded traversal the
  engine still commits counts as the traversal it was (`quick_traversals_are_known_when_they_commit`).
- [x] Configuration errors are handled without replacing valid state:
  `an_invalid_reload_keeps_the_configuration_in_use` (the error names the problem, the old
  bindings keep working, a valid reload applies at once); `config::tests::every_problem_is_reported`,
  `config::tests::an_old_file_with_a_version_says_what_moved` (the old `[ui] home`, `search` and
  `[ui.keys]` are errors that say where they went, not silently dropped).

### M3 — Build the actual Wayland host and CPU chrome

- [x] Usable address/command editing.
- [x] Reliable tab selection with dummy views.
- [x] Bounded buffer lifetime.
- [x] No rendering while idle.
- [x] Correct pointer/keyboard coordinates.
- [x] Normal close and compositor disconnect handled deliberately.

Each is ticked on the chrome's and the host's tests below and on `sig` with the demo engine in a
private headless sway ("Integration" at the end of this section); `sig` has run on River since,
without input (M4's L1, and R2 in "Final verification and documentation").
`sig` with its default features (Servo and Wasm) was built and run on this desktop on 2 October
2026 (the end of this section).

Chrome half (`sighurt-ui`, tested without a compositor; the criteria above also need the host and
`sig`). Tests are in `sighurt-ui/src/*` and `sighurt-ui/tests/{interaction,paint}.rs`:

- [x] Address/command line editing by grapheme cluster and Unicode word (å ä ö, combining marks,
  ZWJ emoji, dead keys, AltGr, Ctrl shortcuts on non-Latin layouts), selection, paste without
  line breaks, input-method preedit/commit, horizontal scrolling, and `:command` lines
  (`text_edit::tests`, `swedish_typing_with_dead_keys_and_altgr`,
  `selection_copy_cut_and_paste`, `input_method_preedit_and_commit`,
  `typed_commands_run_after_a_colon`, golden `typing-150`, `preedit-150`, `scrolled-125`). A
  clipboard answer is pasted only for the latest Ctrl+V, once, while the line has kept focus and
  its tab (`a_late_clipboard_answer_is_ignored`); an Alt shortcut the core didn't bind types
  nothing, as in the old bar (`alt_shortcuts_type_nothing`).
- [x] The old URL-bar semantics: focus selects all, Escape discards and returns focus to the
  page, Enter opens and the line keeps showing what was opened until its tab commits, stops
  loading or is switched away from, switching tabs drops typed text, and the committed URL is
  never replaced by what is typed (`escape_discards_and_enter_opens`,
  `an_opened_line_stays_until_its_load_ends`, `the_committed_address_is_not_the_typed_one`,
  `a_new_tab_focuses_its_address_selected`, `clicking_the_address_selects_then_places_the_cursor`).
  Focus moves after commands are the core's, which the chrome follows (`Chrome::set_focus`,
  `focus_follows_the_core`); tab titles are the core's, contained (`state::tests::titles`,
  `page_titles_are_contained`). Decision 40.
- [x] Pointer on tabs and buttons issues the right commands; a press and release on different
  targets, or a release alone, is no click; drags that leave the chrome end cleanly
  (`tabs_select_close_and_open`, `toolbar_buttons`, `dragging_out_of_the_chrome_selects_and_never_sticks`).
- [x] Coordinates: hit targets stay on the drawn controls at 100, 125, 150 and 200 % at odd
  widths (`hit_targets_stay_on_drawn_controls_at_every_scale`: every pixel drawn in a control's
  color hits it, and every pixel that hits it lies within that drawing, give or take the address
  field's border); surface-local positions are converted
  once (`surface_positions_are_converted_once`); the input method's caret rectangle is where the
  caret is painted at all four scales (`the_input_method_caret_is_where_the_caret_is_drawn`).
- [x] No chrome repaint without a visible change: identical snapshots, pointer motion within a
  control and anything the chrome doesn't show damage nothing, and a change damages only its own
  surface (`idle_snapshots_repaint_nothing`, `hover_sets_the_cursor_and_repaints_only_the_chrome`).
  The caret is steady, so the chrome has no timer at all.
- [x] Painting: whole-buffer repaints into `ARGB8888` (premultiplied, little-endian), padded
  strides, refused wrong sizes (`paints_cover_the_whole_buffer`, `padded_strides`,
  `bad_buffers_are_refused`, `paint_cpu::tests::rgba_becomes_argb8888_little_endian`); crisp
  edges at all four scales (`edges_are_crisp_at_every_scale`); eleven golden images in
  `sighurt-ui/tests/golden/`, each looked at; layout and painting at odd sizes
  (`layout::tests::odd_sizes_keep_everything_inside`, `odd_sizes_paint`).
- [x] Accessibility tree as plain data, matching the hit targets
  (`accessibility_matches_the_hit_targets`).
- [x] Shown in a real window on River. *R2 ("Final verification and documentation"): `sig` on River
  0.4.8 with gharial, three runs; the compositor presented the standard chrome's surfaces
  (`wp_presentation` feedback: the toolbar target 7, 6 and 4 frames, the status strip 1, in the
  three runs) at 1542 × 84 and 1542 × 20. No screenshot: nothing captures the user's desktop.*

Measured on this machine (release build, `measure_with_system_fonts`, DejaVu Sans chosen from the
installed fonts): `Fonts::system()` 2.8 ms; the 1920-wide chrome repaints in 0.27 ms at 100 %
(1920×84) and 0.48 ms at 200 % (3840×168) with warm glyph caches, 2–14 ms cold; the home page at
200 % (3840×1952, repainted only when it changes) 23 ms.

Host half (`sighurt-wayland`). Unit tests are in `sighurt-wayland/src/*` (48, no compositor
needed); protocol tests in `sighurt-wayland/tests/headless.rs` (17) run against a private
headless sway 1.12 (pixman renderer) through `sighurt-wayland/tests/headless.sh`, which drives it
with wtype, wlrctl, swaymsg, grim and wl-clipboard, plus a virtual pointer and an input method
written in the test. The protocol tests are `#[ignore]`d, so a plain `cargo test` lists them as
ignored, not passed, and they refuse to start outside the script's compositor. After the review
(decision 44), `headless.sh` passed three runs in a row on this machine (16 tests, then the one
that stops the compositor), and each of the review's three fixes, broken on purpose, failed the
test written for it:

- [x] Bounded buffer lifetime: SHM buffers are free, drawing or submitted, reused only after
  `wl_buffer.release`; at most 3 per size and 2 retiring sizes, beyond which a new size waits
  (`shm::tests::a_delayed_release_never_lends_a_submitted_buffer`,
  `a_resize_storm_stays_bounded`, `without_releases_a_new_size_waits_instead_of_allocating`).
  Against sway, a storm of 30 output modes held at most 2 buffers and 1 retiring generation per
  target (`a_resize_storm_keeps_buffers_bounded`). The bound is a count; there is no separate
  byte limit, so retiring bytes are at most six buffers of recent sizes. A lent buffer belongs to
  its `ShmFrame`, so a painter holds no borrow of the host: the tests' painter reads its lease's
  metrics and the host's diagnostics while it paints every SHM frame.
- [x] No rendering while idle, host side: 0 loop wakeups and 0 permits in 2 s idle
  (`an_idle_window_sleeps`); invalidations coalesce, a frame callback alone never makes a frame,
  a hidden target never presents, and unmapping forgets a callback that may never come
  (`scheduler::tests`).
- [x] Layout transactions (§10): a second placement while a transaction is open gets both new
  frames in the same loop iteration (8.7–15 ms, painting included) and the root commits with
  them, with no target late (`a_second_placement_joins_the_layout_without_waiting_for_the_grace_period`,
  `scheduler::tests::a_new_layout_presents_without_the_callback_of_a_cached_commit`). A page with
  no frame when the 150 ms grace ends is unmapped and the root's background shows; the frame it
  submits later for the same layout maps it at the next flush, with no further frame
  (`a_frame_after_the_grace_period_still_maps_its_page`, asserted on grim screenshots).
- [x] Pointer coordinates: surface-local to the target under the pointer (window y 40 is the
  page's row 0); a drag stays with the target that got the press, in its own coordinates, until
  the release, then leave and enter (`pointer_positions_are_local_to_the_surface_under_the_pointer`,
  `a_drag_from_the_page_into_the_chrome_stays_with_the_page`,
  `input::tests::a_drag_keeps_its_recipient_across_surfaces`,
  `losing_the_pointer_mid_drag_releases_the_buttons`).
- [x] Keyboard: the real Swedish layout through xkbcommon (å ä ö, AltGr+2 is "@" with AltGr
  consumed and never Ctrl+Alt, ¨ then a composes ä, Ctrl+a is a shortcut without text,
  `input::tests`); through sway with wtype: "åäö", `dead_diaeresis` + a, AltGr
  (`swedish_letters_and_a_dead_key_arrive_as_text`, `altgr_is_not_control_and_alt`); repeat from
  `repeat_info` on calloop timers (`a_held_key_repeats_at_the_compositors_rate`,
  `input::tests::repeat_*`). Keys go to the logical focus target the application sets.
- [x] Input methods (text-input-v3) against a real input method: a password field reaches it with
  purpose `password` and the `sensitive_data` and `hidden_text` hints; preedit and commit arrive
  as `TextInputEvent`s; it turns off with the field
  (`the_input_method_sees_passwords_as_passwords_and_its_text_arrives`); the caret is translated
  once into the focused surface (`text_input::tests::the_caret_is_translated_once_into_the_focused_surface`).
  A password field after a text field of the same page is a new session: `enable` again, and the
  input method no longer has the first field's text
  (`a_new_field_on_the_same_target_is_a_new_input_method_session`). Two fields of one target
  that look alike (same purpose and multi-line flag, both with surrounding text) stay one session
  unless `None` comes between them.
- [x] Clipboard both ways (wl-copy, wl-paste) with Swedish UTF-8 text, asynchronous pipes in the
  loop, and a read over its limit refused rather than truncated (`the_clipboard_goes_both_ways`).
- [x] Scale: fractional 150 % and 225 % with `wp_viewporter`, buffers exactly
  `Scale::buffer_size`, a new epoch and new buffers when only the scale changes
  (`resizes_and_scale_changes_reach_the_buffers`, `scale::tests`); screenshots exact to the pixel
  at 100 % (`chrome_and_page_are_placed_exactly`).
- [x] GL lease: an EGL presenter (Mesa, llvmpipe) on a `PresentMode::Gl` lease maps, resizes,
  hides (the root's background shows), shows with a bootstrapped frame, and tears down in the
  documented order with no protocol error
  (`a_gl_presenter_owns_its_leaf_from_first_frame_to_teardown`). The host never commits that
  leaf: in that test run with `WAYLAND_DEBUG=client`, all 4 `attach` and 4 `commit` requests on
  the page surface came from Mesa's EGL surface queue; the host sent it only pending state (frame
  callbacks, viewport, buffer scale, presentation feedback), its two subsurface roles and, after
  the presenter's teardown, `destroy`.
- [x] Close and disconnect, host side: a compositor close request arrives as `CloseRequested`
  and closes nothing; `close_window` while leases live is clean
  (`a_close_request_goes_to_the_browser`); losing the compositor is reported once as
  `ConnectionLost` with the protocol error when there is one, and the loop keeps running
  (`losing_the_compositor_is_reported_once`).
- [x] The M3 criteria at the top: `sig` wires host, chrome and demo engine together (Integration, below).
- [x] Run on River/gharial: `sig` in M4's L1 and in R2 ("Final verification and documentation"):
  the window and its subsurfaces, every protocol of the host's list found, the three engines
  presenting, idle asleep, a clean exit on SIGTERM. Without input, a resize or a scale change
  there, since nothing may type into the user's desktop. Also untested: the integer-scale
  fallback without a viewporter, a second compositor family, cursors (shape protocol and theme)
  by eye, the primary selection. Drag-and-drop is not implemented.

Measured with `sighurt-wayland/examples/host-demo` in headless sway: `wp_presentation` reported
frames on screen 4–15 ms after submission; at 150 % the 1280×800 output gives the chrome a
1280×60 buffer for 853×40 logical pixels, and the page a checkerboard whose 16-logical-pixel
squares are 24 output pixels (grim screenshots, looked at).

Integration (`sig` = `sighurt-browser`, with `sighurt-engine-demo`). `sig` runs the owner loop
of §19 on calloop (`app.rs`): the host's Wayland source, one ping shared by engine wakers and
service threads, the signal pipe and an inotify watch on the configuration; pump deadlines and
the session's save delay are the loop's timeout, not timers. An iteration takes at most 256 host
events a pass (consecutive pointer motion over one target coalesced), hands them to the core,
carries out its effects (`effects.rs`), pumps the runtimes that were called, woke or reached a
deadline, rebuilds the chrome's snapshot only when the core said so, applies a placement only
when it changed or answers a configure, presents what the host has permits for, repeats at most
8 passes, flushes and sleeps. `registry.rs` holds the compiled engines (features `engine-demo`,
`engine-wasm`, `engine-servo`, each runtime started on first use; Servo at launch when enabled,
decision 26); `services.rs` the clipboard through the host, downloads (the baseline's
`download.rs` on threads, no file left behind), `xdg-open` for external URLs, and
`Unsupported` for file pickers and permissions; `persistence.rs` the configuration (checked with
`Colors::set`, hot reload keeping the old one on error) and the session (written atomically on a
thread, 1 s after the last change and at quit); `diagnostics.rs` the §26 counters. `sig --help`,
`--version` (with the Oxide attribution), `--default-config`, `--diagnostics FILE` (JSON at exit
and on SIGUSR1), URLs and paths as arguments.

The demo engine (`sighurt-engine-demo`) implements `EngineRuntime<Target = TargetLease,
FramePermit = FramePermit>` over SHM with the pages of §23: `demo://pattern` (static),
`demo://animation` (paced only by frame callbacks), `demo://slow` (its frame for each new layout
is 400 ms late, past the 150 ms grace), `demo://resize` (checkerboard, one-pixel border and
crosshairs at the pointer, with the page-local and buffer position as status text),
`demo://error` (the navigation fails and the page stays) and `demo://crash` (a click fails the
view; reload recovers it). Every page shows whether it has the keyboard and what was typed into it.

End to end, `sighurt-browser/tests/headless.sh` builds `sig --no-default-features --features
engine-demo` and runs four scenarios in `tools/headless-sway` (pixman, 1280×800), with a
virtual pointer and keyboard that stay plugged in (`examples/virtual-pointer.rs`, `wtype -s`).
Its checks assert on `sig`'s diagnostics JSON (the active tab, which view target is shown and
whose tab it is, what the status strip shows: "notice", "page" or "error", never the text),
on the session file, on `sig`'s log and on screenshot pixels. After the independent review
(decision 47), on this machine on 27 September 2026, all 44 checks passed
(scratchpad run `sigfix/final`), and the screenshots `main/12`, `main/14` and `config/02` were
looked at. After the second pass over that review (decision 56), all 44 passed again on 2 October
2026 (scratchpad runs `app/e2e` and `app/e2e2`; `main/12` and `config/02` looked at):

- Address/command editing: `ctrl-l`, "åäö", Escape, then `ctrl-l`, "demo://slow?åäö" and Enter
  opens it in the third tab (asserted: the tab and its shown view; the session holds
  `demo://slow?%C3%A5%C3%A4%C3%B6`); "hej åäö" typed into the page reaches it (asserted: the
  session's title "Demo: slow frame · hej åäö"). An unbound `alt-9` types nothing into the page
  (`config`). That the line shows "åäö" before Escape is screenshot-only (`06`).
- Tab selection: three demo views, tab 1 shown; `alt-2`, a click on the third tab, `ctrl-tab`
  and `alt-3` each make that tab active with its view the one shown (asserted after each).
- Buffers: during a storm of 20 output sizes, sampled by `sig` after every presentation (where
  buffers are allocated), at most 2 buffers and 1 retiring generation per target (host bound: 3
  of the current size, 2 retiring generations); 1.5 s later at most 2 and 0 retiring.
- Idle: 3 s with the pattern shown: 1 loop wakeup and 1 iteration (both the SIGUSR1 that asked
  for the report; asserted ≤ 1 and ≤ 2), 0 page frames, 0 chrome paints. The animation shown:
  124 page frames in 2 s (the headless output's rate) and 0 chrome paints; hidden behind a
  static tab, 0 frames. Page readbacks come from the engines' own counts (decision 47); the demo
  engine paints into the host's buffers and has no readback path, so for it they are 0 by
  construction, not a measurement of the Servo path.
- Coordinates: at 100 % the pointer at window (300, 300) puts the resize page's crosshairs on
  output pixel (300, 300), and at 150 % layout (400, 300) puts them on output pixel (600, 450)
  (asserted on screenshot pixels, ±1; `12` shows page (400, 216), buffer pixel (600.2, 324.3));
  every mapped buffer is its logical size × 1.5, rounded (853 → 1280). The crosshairs are drawn
  where `Metrics::to_buffer` puts the pointer, the conversion the status text reports (since
  decision 56; before, the page had its own copy of the formula). 125 % and 200 % are
  covered only by the chrome's tests. Resizing to 1000×700 unmaps the slow page for its 400 ms
  (`09`: the root's background) and maps its late frame (`10`), screenshot-only.
- Coalescing: with `sig` stopped (SIGSTOP), 30 pointer moves over the page; after SIGCONT 28
  of them were dropped for a newer one (asserted ≥ 20). Unit tests: same-target runs collapse
  to the latest, a button or key in between keeps its place, other targets and seats are not
  merged (`app::tests`).
- Recoverable errors: `demo://error` keeps the animation shown and the status strip shows the
  error; `demo://crash` fails on a click, stays shown with the error in the strip, and F5
  recovers it (all asserted).
- Notices: a fresh notice of `sig`'s own comes before the page's status text for 5 s: with the
  page's status set by typing, an invalid configuration puts "notice" in the strip, which stays
  while the page sets its status again, and the page's text returns 5 s later (asserted; broken
  on purpose, the two notice checks failed).
- Diagnostics: the renderer line (`renderer engine=demo mode=cpu`) is printed at the engine's
  first frame, and only the first tab's view prints `first-frame` at startup (the two opened in
  the background don't).
- Close: `ctrl-q`, SIGTERM and the compositor's close request (`swaymsg kill`) exit with 0 and save
  the session, which the next start restores; killing the compositor exits with 1, logs "the
  Wayland connection is gone: …", and still saves the session. Shutdown follows §20:
  the session is written, views closed, runtimes shut down, then the chrome's leases, the window
  and the host are released.
- Configuration: a new binding and a tab color apply on save; an unknown key or an unknown color
  name keeps the configuration in use (asserted by the bindings still working).

Unit tests: `tools/cargo test -p sighurt-browser -p sighurt-engine-demo --no-default-features
--features engine-demo` (25: arguments, downloads, a download whose server stalls deleted at quit
(`quitting_deletes_a_download_its_server_keeps_waiting`, which fails with the deletion removed),
atomic session writes, the configuration watch, colors, diagnostics lines, readback and buffer
accounting, motion coalescing, the status strip's order, demo URLs, the demo engine's event
coalescing); the same 22 of `sig` with `engine-demo,engine-wasm` and with its default features.
Checked on 2 October 2026: clippy `-D warnings` on all targets with no engine, `engine-demo`,
`engine-wasm`, `engine-demo,engine-wasm`, the default features (Servo and Wasm), `engine-servo`
alone and all three; `cargo fmt --check`.

Servo and Wasm in `sig` (decision 56), on this desktop (RTX 3070, driver 595.99.02) on 2 October
2026, with the working tree of that moment (the Servo track's changes to `sighurt-engine-servo`
and the api in progress): `tools/cargo build -p sighurt-browser` (its default features), clippy
as above, and `tools/cargo test -p sighurt-browser` (22 passed). In `tools/headless-sway
--renderer gles2` (sway 1.12), `sig` opened a local HTML file and https://example.com/ in Servo
and gradient-demo in the Wasm engine, one tab each, then switched through them with configured
keys: the renderer lines say `engine=servo mode=hardware gl="NVIDIA GeForce RTX 3070/PCIe/SSE2"`
and `engine=wasm mode=cpu`; 76 page frames, every frame line `readback_bytes=0` and
`page_readbacks` 0 (Servo's `read_to_image`; the GL audit was off); `first-frame` only for the
first tab (122 ms); Servo's profile written under the run's `XDG_DATA_HOME`; ctrl-q exits with 0
and the session holds the three tabs (scratchpad run `app/servo2`; an earlier run of commit
3c7f5fd with this pass's changes, `app/servo1`, gave the same). Screenshots of the three tabs
looked at. Not run: the `_exit` after a Servo that could not shut down (no page can crash
Servo's script thread in a normal build; the adapter's `crash.rs` shows the leak itself).

Not done: headless sway's gles2 renderer for the demo engine's suite (`engines.sh` uses it). Open from the
review, each needing another track: the Wasm and Servo crates exporting their capabilities as
the demo engine does (`CAPABILITIES`), so the registry's copies go; the shared third-party
versions (reqwest, rustls, log, libc, dirs, serde_json, tempfile) in the root
`[workspace.dependencies]`; one virtual-pointer helper for the headless scripts instead of three
copies; a host setter for the root's background, so a reloaded `[ui.colors] bg` reaches it.

### M4 — Convert and mount Servo

The adapter is `sighurt-engine-servo` (decisions 51–55 and 57): `ServoRuntime` implements
`EngineRuntime` with the host's `TargetLease` and `FramePermit`, one Servo per process and one
WebView per view, each view on its own `WindowRenderingContext` made from its lease. `sig`'s
registry starts it (decisions 26 and 56). `examples/servo-window.rs` puts Servo views in a window with
`sighurt-wayland` through the owner loop the tests use (`tests/common/mod.rs`, which also does
`sig`'s process setup: the TLS provider, the panic hook, Servo's logger). Evidence, all on
`louise-pc` (RTX 4060, driver 595.80) in headless sway 1.12 with the GLES2 renderer
(`SWAY_UNSUPPORTED_GPU=true`), 27 September 2026:

- **W1**: `tests/window-checks.sh` driving `servo-window`, four runs, 19 of 19 checks passed
  each time: input, text and the clipboard, four scales, tabs, hide/show, history, five window
  sizes and a 40-size storm, idle, CSS animation and WebGL, two views at once,
  https://example.com/. Screenshots looked at (typed text at 100 % and 200 %, the split views,
  the page after the storm, the web page).
- **E1**: `tests/headless.sh`, each test binary its own process: `tests/engine.rs` (navigation,
  history, queued and failed loads, hidden views, closing, the profile lock, shutdown; 2 s),
  `tests/crash.rs` (a real script-thread panic through `ServoTestUtils.panic()`: test builds
  compile Servo with `testbinding`) and `tests/unavailable_context.rs` (no EGL driver). All pass.
- **U1**: `cargo test -p sighurt-engine-servo --lib`, 22 tests: navigation attribution and
  document identity, key, pointer and input-method translation, event coalescing, the profile
  lock, and a lost backend reported to a real Servo the way Servo reports it.
- Clippy with `-D warnings` on all targets and `cargo fmt --check`: clean.

After the independent review's fixes (decision 57), on this desktop (RTX 3070, driver 595.99.02)
in headless sway 1.12 with the GLES2 renderer, 2 October 2026 (louise-pc was building WebKit):

- **E1** again, all three pass. `engine.rs` (20 s) now also runs against a local HTTP server
  (`tests/common::serve`): a navigation asked for 0.5 s after one that got a 204 commits with its
  id 5.0 s after the 204 was asked for, and the 204's is `Cancelled`; a page's own navigation to a
  page that answers after 3 s commits with an id of its own, and the browser's navigation asked
  for 1 s into that wait commits after it, with its id; two backs asked for together commit
  `one.html` and `typed.html` with their own ids, `Traverse`; a back that finds no entry by the
  time Servo gets it is `Cancelled`; the page's own `history.back()` commits with an adapter id,
  `Traverse`; a pop-up's `OpenRequested` carries its opener's document; Stop 1 s into a 3 s
  response doesn't stop it (it commits with its id), and Stop 5.5 s after a 204 gives that one up
  (`Cancelled`). `read_to_image` 0, GL reads 0; `ServoTiming` filled (37 frames, first frame
  14 ms after its navigation).
- **U1**: 27 tests, adding exact traversal attribution, a page's own traversal while the
  browser's is on its way, a forgotten request, the history effects and the coalescing queue
  (`a_flood_of_replacements_stays_small` caught a bug in it before it ran in Servo).
- **W1**: `tests/window-checks.sh`, 21 of 21 checks in the second run (in the first, the idle
  check counted the extra iteration the example now runs after an action, which a `mark` no
  longer gets). Replacing "back and forward commit": the commits
  after back, back, forward are `#two`, `#one`, `#two`, each `Traverse`; a wheel notch reaches
  the page ("scrolled"); after the storm the window's last configure (580×340) is sway's size
  for it (sway again dropped the final `resize set`, M1.md). An action's events now come at
  once (`open=` → `NavigationStarted` within 1 ms; they waited for the next wakeup). WebGL: 691
  frames, paint mean 1.6 ms, swap mean 0.2 ms; two animated views 470 frames each; idle: 1
  wakeup in 6 s; `read_to_image` 0 and GL reads 0 in every run. With
  `RUST_LOG=sighurt_engine_servo::timing=debug` every frame logged its `servo-timing` line.
  Screenshots looked at (after the storm, the split views).
- Clippy `-D warnings` on all targets and `cargo fmt --check`: clean.

At browser level (decision 58), `sig` with its default features (Servo and Wasm) on this desktop
(RTX 3070, driver 595.99.02), 2 October 2026:

- **B1**: `sighurt-browser/tests/engines.sh`, scenario `servo`, in `tools/headless-sway
  --renderer gles2` (sway 1.12). It drives `sig` with configured keys, a virtual pointer and
  `wtype` against a local web server (`tests/serve.py`, pages in `tests/pages/`), and asserts on
  `sig`'s own diagnostics (which tab and view are shown, each tab's loading and history state,
  frame, wakeup and readback counters, Servo's GL reads audited with `SIG_AUDIT_GL=1`), its
  session file (the test pages report what they received through `history.replaceState`, which
  `sig` saves), the server's request log and screenshot pixels. 59 of 59 checks passed in the
  run `final` (scratchpad), with the fixes of decision 58; screenshots looked at (the typed and
  pasted field, the WebGL page, https://example.com/, the page at scale 2, the loading page).
  `sig` is a dev build there: dependencies optimized, the workspace's own crates not.
- **B2**: scenario `cross`, the same tab across the engine boundary (M6's segments, run here
  because the task asked for it): 33 of 33 (M5).
- **L1**: one 18 s run of `sig` on the user's River 0.4.8 (gharial) desktop, a static local page,
  no input and no screenshot, its own configuration and profile: `renderer engine=servo
  mode=hardware gl="NVIDIA GeForce RTX 3070/PCIe/SSE2"`; 2 page frames at 1542×1304, 0 page
  readbacks and 0 GL reads (audited); over 10.3 s of idle, 1 wakeup and 1 iteration (the report
  that asked for the numbers), 0 pumps, 0 frames, 0 chrome paints; SIGTERM, exit 0. The host
  found the viewporter, fractional scale, single-pixel buffer, text input, clipboard and primary
  selection, cursor shape, presentation time and decorations. First frame 131 ms after
  navigating.
- After decision 58's adapter fixes: E1 (all three test binaries, `engine.rs` now also checks
  that Stop stops a document whose image never comes), U1 (28 tests) and W1 (21 of 21) pass;
  clippy `-D warnings` on all targets of the adapter and of `sig` with its default features, and
  `cargo fmt --check`, clean. `sig`'s demo suite (`tests/headless.sh`) still passes 44 of 44.

- [x] Browse a fixed set of pages. *B1:* local pages over HTTP (`input.html`, `history.html`,
  `second.html`, `count.html`, `loading.html`, `slow.html`, `animated.html` with a CSS animation
  and WebGL 1) and https://example.com/ (title "Example Domain" in the session) commit in Servo,
  rendered by "NVIDIA GeForce RTX 3070/PCIe/SSE2" (`mode=hardware`, never a software fallback);
  the WebGL page presents 119 frames in 2 s (the headless output's 60 Hz) with 0 chrome paints; a
  page that was opened in a background tab before the window had its size fills the page area
  when shown (pixel-checked; decision 58). *Adapter:* W1 also loads them on louise-pc's RTX 4060.
- [x] Open, close and switch tabs. *B1:* Ctrl+T opens a tab on the home page, a typed address
  opens in it in Servo; Ctrl+W closes it and its view (3 tabs, 3 views, the session forgets it);
  a click on the tab strip, Ctrl+Tab and Alt+N each show the tab's own view. A page animating in a
  background tab leaves `sig` asleep (1 wakeup in 3 s, the report's own; before decision 58 such
  a tab, opened hidden, woke it 137 times a second), and so does a static page with that tab
  hidden again. *Adapter:* E1 and W1 above.
- [x] Navigate back/forward, including same-document entries. *B1:* `history.html` adds `#one`
  (a fragment) and `#two` (`pushState`) itself, then `second.html`: Alt+Left returns to `#two`
  (another document), again to `#one` (the same document), Alt+Right to `#two` and to
  `second.html`; the tab's history stays one Servo segment of five entries, each saved under its
  own address (Servo 0.5 named the `#one` entry `#two` until decision 58), and the tab can go
  back, not forward. *Adapter:* E1 and W1 above.
- [x] Reload and stop, with one accepted Servo 0.5 limit (decision 80). *B1:* F5 loads
  `count.html` again (the server sees a second request) and adds no entry. Stop (F7) on
  `loading.html`, whose image the server holds for a minute, ends the tab's loading at once (it was
  loading 2 s after the commit); before decision 58 it did nothing, because
  `Window.prototype.stop` doesn't exist in Servo. *E1:* Stop gives up a load Servo dropped after a
  204. *Not met, and accepted (decision 80):* Stop 1 s into a navigation whose response takes 3 s
  doesn't stop it: the page commits when the response comes (seen in B1, where `engines.sh` logs
  it as INFO, pinned in E1; Servo 0.5 has no way to cancel it, decision 57).
- [x] Use the clipboard and text input. *B1:* "åäö" and a dead diaeresis + a, typed with `wtype`
  into a field of the page, reach it ("field åäöä"); Ctrl+A, Ctrl+C put "åäöä" on the Wayland
  clipboard (`wl-paste`), and Ctrl+V pastes `wl-copy`'s "xyz" ("field åäöäxyz"): both through the
  core's service policy and the host's clipboard. A wheel notch reaches the page. Input-method
  composition is unit-tested (U1), not run against an input method.
- [x] Resize across scales. *B1:* at scales 1.25, 1.5, 2 and back to 1 the page reports
  `dpr 1.25 1024x536`, `dpr 1.5 853x429`, `dpr 2 640x296` and `dpr 1 1280x696` (the page area at
  that ratio); the view's buffer is its logical size times the scale (1280×670, 1280×644,
  1280×592, 1280×696) at scale 150, 180, 240 and 120 over 120; and a click at page (100, 100)
  reaches the page at CSS (100, 100) at every scale. *Adapter:* W1 adds window sizes and a storm.
- [x] Close without an adapter-triggered whole-process exit. The crate has no `process::exit`,
  `_exit`, panic hook, logger or TLS provider. E1: `shutdown` closes Servo, the contexts, the EGL
  display and the leases in M1's order and returns, and the profile's lock is held until Servo has
  shut down and then released; W1: every run ends "the compositor reported no error", exit 0.
  After a page crash or a lost backend, when Servo 0.5 can't shut down, `shutdown` still returns,
  leaving Servo running (`ServoDiagnostics::leaked`, decision 54; `crash.rs`). *B1, B2, L1:* `sig`
  quits on Ctrl+Q and SIGTERM with exit 0 and no forced exit, after Servo wrote its profile
  (cookies, HSTS, auth cache: its shutdown ran to the end).

§25's engine test, "page errors, failed navigation, unavailable context, hidden tabs and runtime
failure produce distinct outcomes": a page crash is `ViewFailed` and the view loads again, with
no `ViewClosed` and the other view untouched (`crash.rs`); an address that isn't one is
`NavigationFailed(Load)`, and one that can't be reached commits Servo's error page and fails
nothing (`engine.rs`); no GL context is `ViewFailed` then `ViewClosed`, the runtime goes on
(`unavailable_context.rs`); a hidden view presents nothing (`engine.rs`); a lost backend is one
`RuntimeFailed`, after which every call fails (U1: Servo's constellation can't be killed from
outside, so the loss is reported through `ServoDelegate::notify_error`, as Servo does). No run
read page pixels back: `read_to_image` 0 and, with the GL audit on, 0 GL reads in every run of
W1, E1, B1 (346 Servo frames, every `frame` line `readback_bytes=0`) and L1. An idle static page
left the loop asleep: 1 wakeup (the mark itself) in 6 s (W1), 1 in 3 s (B1), 1 in 10 s (L1).

Measured in B1 (`frame` lines, decision 58): Servo's own paint 2.1 ms on average over 346 frames;
the first frame of each view's context and the first at a new scale are slow, 25–34 ms (5 frames
over 20 ms), and the very first 137 ms (159 ms for the whole `present`), all on the owner
thread, so the chrome waits that long once per view (L1: 83 ms on River).

Open: stopping a navigation that waits for its response (accepted as a Servo 0.5 limit, decision
80); a field identity in
`TextInputState` (decision 44), which Servo can supply; `<select>`, dialogs and HTTP
authentication (decision 16);
Servo 0.5's other limits in decisions 55 and 57 (the old layout for a frame after a resize,
overlapping navigations beyond 5 s); the `gl_handles` safety note in `sighurt-wayland`
(decision 51: one EGL display per connection); the slow first frames above.

### M5 — Mount Wasm while preserving the SDK

Build/do:

- [x] `sighurt-engine-wasm` is a library (decision 22): `WasmRuntime<T: CpuTarget>` implements
  `EngineRuntime`; the `sig-wasm` process (stdin/stdout loop, stdout dup, exiting panic hook,
  `process::exit`) and `sighurt-ipc` are deleted. One Wasmtime engine per runtime, one store
  per document; guest callbacks on bounded worker pools, each guest keeping its own cadence on
  the worker side (decisions 23 and 42).
- [x] Page logic ported from the old `page.rs` into `view.rs`: navigation, reload, stop, the
  view's session history across documents (`push_state`, `Traverse` within a document and to
  earlier and later documents, which load again), the permission prompt, links, hover status
  and cursor, zoom, focus, visibility; page facts become `EngineEvent`s. Keys map from the
  api's `Key`/`KeyCode`, typed text comes from the key event's `text` or an IME commit.
- [x] CPU rasterizer (`raster.rs`, tiny-skia + cosmic-text) paints the display list into a
  lent wl_shm ARGB8888 buffer; the baseline's draw-list bounds are kept (`draw::bound`), and a
  frame's work is bounded (decision 43).
- [x] `screenshots` behind the `screen-capture` feature, off by default: `api_screen_capture`
  reports a failed capture (-3) without prompting.
- [x] `CpuTarget` for `sighurt_wayland`'s SHM `TargetLease` and `FramePermit`, in the engine
  (`sighurt-engine-wasm/src/wayland.rs`): `present` turns the permit into the host's
  `ShmFrame`, paints at the permit's metrics straight into it and submits it; a paint that
  fails abandons the buffer unsubmitted. `WasmRuntime::<TargetLease>::new(config, waker)` is
  what `sig` constructs (decision 45).
- [x] Run on a Wayland host: `sighurt-engine-wasm/examples/wasm-view.rs` opens a
  `sighurt-wayland` window with one SHM target and one Wasm view, forwards metrics and input,
  turns `FrameReady` into invalidations and permits into `present`, and wakes on a calloop
  ping. In `tools/headless-sway` (sway 1.12, pixman) on this machine, 27 September 2026, grim
  screenshots looked at: raf-demo at 100 % (1280×800) animating at the output's 60 Hz (296
  frames in 5 s, the ball moving between shots), paused by Space (`wtype -s 300 -k space`: the
  next two shots identical, "PAUSED", and no more frames submitted), and crisp at 200 %;
  gradient-demo at 200 % on a 2560×1600 output, then rescaled to 150 % while running (right
  layout, no band seams; 3 frames and 11 loop wakeups in 6 s: a static page sleeps);
  hello-sighurt at 150 %, and pointer motion reaching it in surface coordinates (its "position
  (400, 300)" and dot where the pointer was). Every run: no protocol error, 2 buffers, exit 0.
  `wtype` without `-s` loses the first press (the new virtual keyboard's race noted in M3), and
  a `wlrctl` click was lost the same way.
  Automated in `sighurt-engine-wasm/tests/headless.sh` (27 September 2026, pixman, passes):
  `tests/wayland.rs` (`#[ignore]`d outside it) presents on real SHM leases: another target's
  permit is refused unpainted, a frame whose painting fails is not submitted, and afterwards
  each lease submits a frame at its permit's buffer size; then the example runs raf-demo and
  gradient-demo each through a live resize to 1000×700 and a rescale to 125 %, and the script
  checks the counters it prints: exit 0, final buffer 1000×700, bytes matching it, at most
  three buffers (the host's bound), no retiring generation; raf-demo 352 frames in 6 s,
  gradient-demo 4 (it presents only when its layout changes). Screenshots looked at: both
  crisp and laid out at each size.
- [x] The runtime in `sig`'s registry and a run of `sig`: `sig` starts `WasmRuntime<TargetLease>`
  on first use (decision 56), and **B3** below runs it.

**B3**: `sighurt-browser/tests/engines.sh`, scenario `wasm`, `sig` with its default features in
`tools/headless-sway --renderer gles2` (sway 1.12) on this desktop (RTX 3070), 2 October 2026:
29 of 29 checks passed in the run `final` (scratchpad), screenshots looked at. The guests are
the example guests' release builds and four test guests in WAT (`tests/guests/`: an endless
`on_frame`, a host call in an endless loop, a guest busy 40 ms every frame, and the engine
tests' invalid requests), which Wasmtime compiles as it does binaries. **B2**, scenario `cross`,
takes one tab across the engine boundary: 33 of 33 in `final`. A Servo page that adds its own
`#one` and `#two`, then a Wasm app from the web server (`[routing.wasm] origins`) in the same tab,
a segment of its own: back crosses into the Servo segment at `#two`, its view kept (the server
sees no second request), back and forward move within Servo, forward crosses into the kept Wasm
view (no second request); a Servo page opened from the app is a third segment, and back twice
and forward twice cross both boundaries, each segment shown in its own engine's view; at most
three live views (the shown one and two retained). After a restart the tab has the same three
segments as records, shows the third, and back loads the app and then the Servo page at `#two`
again, each in its own engine, every saved entry kept (the entries before `#two` become a record
of their own, decision 29).

Compatibility sample (tests in `sighurt-engine-wasm/tests/`, run on this machine on 26
September 2026 with the example guests built for `wasm32-unknown-unknown`; the SDK and examples
are unchanged). `cargo test` of the crate needs those guests built first
(`tools/cargo build --target wasm32-unknown-unknown --release -p hello-sighurt -p raf-demo -p
gradient-demo -p typography-demo`); CI's test job doesn't build them yet.

| Guest | What it exercises | Evidence |
|---|---|---|
| hello-sighurt | shapes, text, 100 %/200 % scale, page zoom | `runtime::hello_sighurt_draws` (pixel probes); B3: presents in `sig`, the pointer at window (400, 384) shows as "position (400, 300)" with its dot (screenshot) |
| raf-demo | `request_animation_frame` via `on_timer`, `on_frame`, hidden-view policy | `runtime::raf_demo_animates`, `runtime::a_hidden_view_steps_once_a_second`; B3: 121 frames in 2 s, 0 chrome paints |
| gradient-demo | linear gradients, text | `golden::gradient_demo` (probes, golden image); B3: static, `sig` asleep (1 wakeup in 3 s, the report's own); B2: loaded from the web server by `[routing.wasm] origins` |
| typography-demo | `canvas_text_ex` weights/styles/alignment, `measure_text`, 150 % | `golden::typography_demo`, `golden::typography_demo_at_150_percent` |
| timer-demo | `set_interval`, `clear_timer`, hand-drawn buttons on mouse clicks | B3: Start Blink makes the light toggle (pixel-checked every 0.25 s: lit and unlit both seen), the stopwatch reads 2.2 s 2.2 s after Start (screenshot) |
| events-demo | `on_event` for built-in events (touch from the mouse, focus, resize) and `emit_event` | B3: a held button is `touch_start` drawn at the pointer (pixel-checked), released `touch_end`; Emit "ping" counts 1 per click, focus "focused", a resize "1000 x 596" (screenshots) |
| WAT guests | timers, custom and resize events, typing (dead key, Ctrl), Enter, links (hover, click, middle click), `push_state` + `Traverse`, back and forward across documents, permission prompt, KV store shared by two views, workers | `runtime::*`; B3: the looping, busy and invalid-request guests in `sig` |
| audio-player, sse-demo, fullstack-notes, index | not exercised yet | — |

Pass:

- [x] The chosen existing guests run with documented compatibility: the table above. Engine side
  through the real `EngineRuntime` with an in-memory target; in `sig` on the host's SHM targets
  (B3): hello-sighurt, gradient-demo, raf-demo, timer-demo and events-demo each load in the Wasm
  engine (`renderer engine=wasm mode=cpu`), present when their tab is shown and take the input
  above. Not exercised: audio-player, sse-demo, fullstack-notes, index (media and network, whose
  services M6 reattaches).
- [x] Looping guests hit execution limits (decision 42), each stopped in bounded time with the
  owner's longest pump under 50 ms: an endless `on_frame` by fuel
  (`runtime::a_looping_guest_hits_the_fuel_limit_without_blocking_the_owner`, 27 ms); a host
  call per iteration with unlimited fuel by the 200 ms time limit
  (`runtime::a_guest_calling_the_host_in_a_loop_hits_the_time_limit`, 203 ms); a loop around
  `api_fetch`, whose waiting isn't charged to the time limit, by the waiting limit
  (`runtime::a_guest_that_keeps_the_host_waiting_is_stopped`: 300 ms allowed, stopped after
  317 ms); a loop in a module's `start` function by the budget of `start_app`
  (`runtime::a_start_function_has_the_budget_of_start_app`); a flood of 4096 timers spread over
  steps (`runtime::a_flood_of_timers_is_spread_over_steps`); loads, steps and workers of a
  closed, replaced, stopped or terminated document at the next epoch tick
  (`runtime::stopping_or_closing_a_load_stops_its_guest`,
  `runtime::workers_are_bounded_and_terminating_stops_them`,
  `engine::tests::cancelling_stops_a_running_call`); unit tests in `engine::tests`. What no limit
  interrupts: a host call in progress (a synchronous fetch, up to its 30 s timeout; compiling a
  module of up to 50 MB) and a file dialog, which waits for the user. Such a wait no longer
  holds a worker (decision 45): six guests each blocked in a fetch to a server that never
  answers leave a key press reaching another guest in milliseconds
  (`runtime::guests_waiting_on_the_network_do_not_hold_up_the_others`, which timed out with the
  hand-over removed; `pool::tests::a_waiting_job_hands_its_place_to_a_spare`,
  `pool::tests::spares_are_bounded`). Past 16 spares per pool, waits hold their threads again.
  *B3:* in `sig`, a guest looping in `on_frame` and one calling the host in an endless loop are
  each stopped within moments of loading ("on_frame halted: fuel limit exceeded" in the status
  strip, the tab marked failed, and it stays stopped), Alt+1 still switches tabs at once, and no
  engine pump of the whole run held the owner 50 ms (longest 135 µs).
- [x] Invalid drawing/resource requests fail safely:
  `runtime::invalid_drawing_and_resource_requests_fail_safely` (NaN/infinite geometry,
  pointers outside guest memory, a broken image, 240 000 draw commands and 120 000 links in one
  frame: the view lives, the frame is painted in budget),
  `runtime::the_permission_prompt_cannot_be_hidden_or_answered_unseen`,
  `runtime::history_is_bounded`, `runtime::a_page_cannot_show_another_origins_url`,
  `runtime::workers_are_bounded_and_terminating_stops_them`, `raster::tests::a_frame_does_bounded_work`,
  `raster::tests::a_frame_of_text_does_bounded_work`, `draw::tests::bound_*`, and the unit tests
  of the capabilities, navigation, worker, fetch, WebSocket, SSE and RTC modules. Bounded:
  draw commands and their bytes, images (count, 128 MiB of pixels a frame, side), the decode
  cache (64 MiB a frame), text (drawn and measured), font family names, gradient stops, clip
  depth, raster work per frame, console, timers, animation frames, hyperlinks (4 MiB of URLs),
  session storage, a view's whole history (1000 entries, 4 MiB), event listeners and payloads,
  worker threads and their queues (16 MiB each way), `api_fetch` and `api_audio_play_url`
  bodies, streaming fetch, WebSocket and SSE (handles, queued bytes with backpressure, message
  size), RTC (peers, channels, queued messages). Not audited: video (`api_video_load_url` blocks
  for its HTTP timeouts and reads HLS playlists without a size limit) and MIDI message sizes.
  *B3:* the engine tests' invalid-request guest, opened in `sig`, says it lived through them
  (its `push_state` to `#alive` is in the session), its tab shows no error, and its frame shows
  the clear (0, 0, 64) outside every clip and the green fills (0, 128, 0) inside (pixel-checked).
- [x] Stale completions are discarded: `runtime::a_superseded_load_is_discarded`,
  `runtime::a_step_that_finishes_after_navigation_is_discarded`,
  `runtime::nothing_arrives_for_a_closed_view`; what they leave is dropped off the owner thread
  (`view::tests::replaced_loads_and_closed_views_stop_and_are_dropped_elsewhere`,
  `pool::tests::a_dropped_pool_drops_its_jobs_on_its_threads`).
- [x] Guest activity does not starve chrome input. *B3:* eight letters typed one by one into
  the address bar, each timed from just before `wtype` starts to `sig`'s next paint of the
  chrome strip (so `wtype`'s own start is included): over the static gradient-demo median
  11.4 ms, longest 13.4 ms; over a guest busy 40 ms every frame (presenting 20 frames a second)
  11.0 and 13.4 ms; over raf-demo at scale 2 (2560×1600, painted on the owner thread) 16.4 and
  22.3 ms; every key repainted the chrome; no engine pump held the owner 50 ms (longest 135 µs;
  longest `present` 16 ms; longest chrome paint 44 ms, a dev build's first at scale 2). The
  looping guests above leave tab switching working. Engine side:
  with six guests taking 40 ms a frame on the four worker threads, a key reached another guest
  in 2–21 ms and no `pump` took
  more than 24 µs (`runtime::input_reaches_a_guest_while_others_are_busy`); a page that draws
  the same frame every frame wakes the owner 0 times a second
  (`runtime::a_static_page_leaves_the_owner_asleep`); another guest measuring 8 MiB of text a
  frame doesn't slow painting (`runtime::measuring_text_does_not_hold_up_painting`: 1 ms);
  history reports of a guest replacing 3 MiB of history every frame took 2 % of the owner's
  time, 2 ms at most per pump (`runtime::history_is_bounded`); guests blocked on the network
  don't hold up the others (above). Painting (decision 45), measured with
  `golden::presenting_at_laptop_sizes` in a release build on this machine (12 threads, before
  the desktop embargo; the time `present` spends painting into the lent buffer, median and
  slowest of 60 frames at 1280×800 logical pixels):

  | | raf-demo 100 % | raf-demo 200 % (2560×1600) | gradient-demo 100 % | gradient-demo 200 % |
  |---|---|---|---|---|
  | one thread, shaping every frame (before) | 1.4 / 8.1 ms¹ | 3.9 / 18.7 ms¹ | 9.4 / 23 ms¹ | 20.9 / 31.9 ms¹ |
  | one thread, lines cached | 0.98 / 9.3 ms | 2.8 / 4.4 ms | 10.5 / 16.9 ms | 25.3 / 37.5 ms |
  | bands (8 here), lines cached (now) | 0.91 / 6.0 ms | 1.8 / 4.8 ms | 3.9 / 7.9 ms | 8.1 / 16.9 ms |

  ¹ Timed around `present`, so it includes the in-memory test target allocating a buffer.

  The rows above were measured before the review fixes of decision 45 (the budget decided for
  the whole frame, text blended outside the painting lock), which have not been measured under
  the same conditions. After them, the same test (typography-demo added) in a release build on
  this machine at idle priority during the embargo, the user's session competing for the cores,
  gave raf-demo 0.91 / 9.3 ms and 1.7 / 3.5 ms, gradient-demo 9.6 / 22.3 ms and 14.1 / 20.7 ms,
  typography-demo 1.0 / 8.1 ms and 2.3 / 11.7 ms (100 % and 200 %, median / slowest). These
  numbers don't compare with the table, and they don't confirm the band speedup for
  gradient-demo; that needs a run on an idle machine.

  raf-demo, which changes every frame, now costs the owner under 2 ms a frame at 2560×1600.
  gradient-demo is static: it is painted only when its layout changes (a resize or scale
  change), 8 ms at 2560×1600, and at no other time. What is left is memory bandwidth (full-page
  fills and overlapping gradient strips). Still open: the owner waits while the bands paint;
  a present that returns before painting ends needs a `Send` handle to the lent buffer from
  `sighurt-wayland` (decision 45). In the debug example under headless sway, at idle priority
  during the embargo, `present` took 6.6 ms median for raf-demo at 1280×800 (the crate
  unoptimized). Needs measuring in `sig` with the chrome.

### M6 — Complete browser behavior

- [ ] The user can complete the intended daily workflows.
- [ ] Failures identify the responsible view/engine.
- [ ] Every retained feature has a tested implementation or a clearly documented unsupported
  state.

### M7 — Measure, compare, and retire the old display path

The measurement: [`bench/results/IPC-REMOVAL.md`](../../bench/results/IPC-REMOVAL.md) (decision 79).
The baseline binaries (`gpui-baseline`, the September set's) and the rewrite at 3c510fe (default
features, release, Rust 1.98.1) ran interleaved in one session on `louise-pc` (RTX 4060, driver
595.80, headless sway 1.12 from the pinned nixpkgs, GLES2, 1280 × 800) on 2 October 2026: the 16
workloads of `bench/workloads.toml`, one warm-up and 7 measured rounds a build, 256 runs, none
failed, no rewrite run with an anomaly. Sets `bench/results/louise/{baseline,rewrite}/20261002-131052/`;
the predictions, written before the first run, are in `bench/HYPOTHESES.md` (20 of 25 held).
Every change below has p = 0.0006 (exact Mann–Whitney, 7 against 7):

- Animated Servo pages: CPU −74 % (`css-animation` 52.3 → 13.7 % of a core), −76 % (`webgl`),
  −43 % (`canvas`); wakeups 7,728 → 851/s; no chrome repaints (59 → 0 a second). The pipe alone
  (`bench/pipe-cost`, the baseline's frame size and rate) costs 6,500 wakeups/s and 10.6 % of a
  core; the readback with its comparison is the largest share of the rest.
- Idle: 191 → 0.1 wakeups/s, CPU 0.7 → 0 %. Memory: one article 375 → 184 MiB PSS, eight tabs
  after visiting all 978 → 409 MiB, a Wasm guest 242–246 → 78–82 MiB. Launch to page on screen
  0.40 → 0.15 s. Scrolling to a submitted frame 17.4 → 2.2 ms. Chrome input beside a busy guest
  33 → 17 ms; the output flood now loses no chrome input (20 of 20 lost) and quits on ctrl+q.
- Build cost: 13 min 04 s of cargo time for `sig` from an empty target against the baseline's
  16 min 04 s over two workspaces (different compilers: indicative only).
- *A threat to these figures (review, decision 84): the rewrite measured, 3c510fe, had no WPE
  WebKit. The default build after it linked libWPEWebKit and its 72 libraries into every `sig`
  (29.8 MiB PSS, 82 000 relocations at start, measured by the review). Since decision 84 the
  engine opens WebKit only when its first WPE page opens, so a session without WPE pages maps 6
  more libraries than a build without the engine (GLib's) and nothing of WebKit; measured
  against such a build in "Review fixes" (dev builds on this desktop: launch time and the
  article's memory the same within noise, the home page +0.9 MiB).*

- [x] Evidence shows the normal page readback path is eliminated. *Servo's `read_to_image`
  count (`page_readbacks`) 0 in all 64 Servo runs of the session (35,848 frames), where the
  baseline read back 6.8–202 MiB/s; with Servo's GL audit (`SIG_AUDIT_GL=1`,
  `bench/results/louise/rewrite-audit/20261002-131305/`), 0 `glReadPixels`/`glGetTexImage` in 24
  runs of the eight Servo workloads (CSS animation, WebGL, a 2D canvas, scrolling, eight tabs,
  tab churn, a resize storm across four scales). On louise-pc's NVIDIA GLES2 path; not run on
  River or another driver.*
- [ ] No major functional regression in the agreed workflows remains.
- [ ] Lifecycle tests show no unbounded resource growth. *So far: `resize-storm` keeps 15 MiB
  (baseline 111); `tab-churn` keeps 58 MiB after 10 cycles (baseline 13) and, in a 60-cycle
  exploratory run (3 times), about 69 MiB, level after 20 cycles (baseline 22–26 MiB); during two
  minutes of `css-animation` RSS rose about 1.1 MiB a minute (one run; H18 says how to settle it).*
- [ ] Remaining regressions have an explicit decision. *Open, measured and not decided:
  `tab-churn`'s retained memory (H12); Wasm animations double the compositor's CPU, which now
  uploads a whole shared-memory page per frame (H14); Servo animations at 58.2 instead of 59.2
  frames a second (H16); the flood's raster holds the owner thread 63 ms a frame, so chrome
  input waits 53 ms (H15); static guests wake the process about 250 times a second (H13).*

Not done for M7: another compositor family, River.

### WPE — Make WPE WebKit available on both machines

Short-term web compatibility through WPE WebKit, built from source; Servo stays the long-term
engine. How it is built and why, with timings, disk use and the smoke test:
[`WPE.md`](WPE.md). Files: `nix/nixpkgs.nix`, `nix/wpewebkit.nix`, `nix/build-wpewebkit.sh`,
`nix/wpe-smoke.c`, `nix/wpe-smoke.sh`, `shell.nix`. Decisions 59–61. The engine adapter is not
part of this.

- [x] nixpkgs pinned for the repository (§21): `nix/nixpkgs.nix`, revision 4975466 (the
  desktop's system revision), imported by `shell.nix`. *`rustc.drvPath` through the pin is
  `9f6ax144…-rustc-wrapper-1.98.1.drv` on both machines, the same as the desktop's `<nixpkgs>`;
  `nix-instantiate shell.nix` gave `5g4i70pv…-nix-shell.drv` on the desktop before and after the
  change, and the same on louise-pc.*
- [x] WPE WebKit 2.52.6 built from the signed release tarball on louise-pc: WPE Platform API
  (Wayland, DRM, headless) and the libwpe API, bubblewrap sandbox, GStreamer, introspection,
  MiniBrowser; no Qt, no docs. *`tools/heavy nix/build-wpewebkit.sh` on louise-pc, 2 October
  2026: 1 h 22 min, `-j6` under a 13 GiB cap (peak 12.4 GiB); the prefix's 43 store-path
  references are all in its GC-rooted runtime closure (the script's check).*
- [x] The same prefix on the desktop. *`nix/build-wpewebkit.sh --pull louise-pc`: rsync, root,
  check ok; a manifest of the prefix (190 entries: contents, modes, symlinks) hashes the same on
  both machines.*
- [x] `shell.nix` exposes the prefix when it exists (`SIGHURT_WPE_PREFIX`,
  `SIGHURT_WPE_PKG_CONFIG_PATH`, `LD_LIBRARY_PATH`, `GIO_EXTRA_MODULES`,
  `GST_PLUGIN_SYSTEM_PATH_1_0`) and is unchanged when it doesn't. *The shell derivation above;
  with the prefix present, `cargo build -v -p sighurt-wayland -p sighurt-engine-wasm` on the
  desktop reported all 549 units `Fresh`.*
- [x] A program loads pages with it on both machines. *`tools/heavy tools/headless-sway
  --renderer auto -- nix/wpe-smoke.sh`: 22 of 22 checks on the desktop (RTX 3070) and on
  louise-pc (RTX 4060). Headless and on Wayland, pages load and are painted, the compositor shows
  them, WebGL works and GStreamer plays H.264, VP9 and Opus, the web process runs under `bwrap`,
  `https://` works, and `webkit://gpu` reports the NVIDIA GPU through GBM with DMA-BUF frames.*

Open (WPE.md, "Open problems"): the DRM platform, the MiniBrowser, WebDriver and audio are
untested; test helpers still take their tools from `<nixpkgs>`; no machine compiles with Rust
1.95 any more. *Since ("Final verification and documentation"): `sighurt-browser/tests/engines.sh` takes wl-clipboard from the
pin; `sighurt-wayland/tests/headless.sh`, `sighurt-engine-servo/tests/window-checks.sh` and
`experiments/m1-mixed/live-check.sh` still use `<nixpkgs>`.*

### WPE — Prove WPE WebKit as an in-process engine (its M0 and M1)

The WPE equivalent of M0 and M1 (§23, with §9, §10, §18, §19, §27): [`WPE.md`](WPE.md), "WPE
WebKit as an in-process engine: the proof". Experiments: `experiments/wpe-engine` (the prototype
of `sighurt-engine-wpe`: `WpeRuntime` behind `EngineRuntime` on the real host, the `wpe-window`
driver and `window-checks.sh`) and `experiments/wpe-coexist` (Servo, the Wasm engine and WPE in
one process and one window, `coexist-checks.sh`). Run outputs: `experiments/wpe-*/runs/`. Tests:
`cargo test -p wpe-engine` (2 unit tests: the GLib loop's wakes and sleep, the keysym table);
clippy `-D warnings` and rustfmt clean on both crates. Decisions 62–66. **Go** for
`sighurt-engine-wpe`, which superseded the prototype (next section); `experiments/wpe-engine` and
its runs are at commit 3c510fe.

M0's criteria, for WPE:

- [x] WPE WebKit, Servo 0.5 and Wasmtime 36 (with the whole Wasm engine) link into one executable
  and work in one process. *`coexist-checks.sh` on the desktop (headless sway, GLES2): 14 of 14;
  `wpe-coexist` live on River: 12 of 12. JavaScript and Wasm traps in Servo and WebKit pages,
  Wasmtime traps before and after WebKit starts, 2 000 traps each way in both pages while two
  threads trap in Wasmtime, a trapping Wasm guest failing its view only, every engine presenting
  (Servo `read_to_image` 0, WebKit 0 copies), a clean shutdown in 12 ms with exit status 0.*
- [x] Symbol clashes checked, and the one found fixed: the executable exported its static
  HarfBuzz, FreeType, libpng, mozjpeg, SQLite and SpiderMonkey's `getenv`/`abort`, and shared
  libraries bound into them, WebKit's included. *`LD_DEBUG=bindings LD_BIND_NOW=1`: 1 307 exports
  and 1 524 bindings into the executable (220 from `libWPEWebKit-2.0.so.1`) as Cargo links it; 1
  export and 0 bindings with `-Wl,--exclude-libs,ALL` (decision 65). No library mapped twice.*
- [x] Signal and trap handlers reviewed with WebKit in the process, and the clash found fixed:
  JavaScriptCore's handler in the UI process plus Wasmtime's `longjmp` leave every signal blocked,
  and the next Wasmtime trap kills the process with `SIGILL`. *Reproduced
  (`runs/desktop-gles2-jsc-signal-handlers.txt`, a core dump); with JavaScriptCore's polling
  traps and no Wasm fault handler in Sighurt's process (decision 66), the signal mask stays intact
  and the concurrent trap checks pass.*
- [x] A crashed web process is a view failure, not a browser crash. *`SIGKILL` of WebKit's web
  process: `ViewFailed` (reason `CRASHED`) in about 0.2 s, the browser and the other engines go
  on, a reload starts a new web process and shows the page (`window-checks.sh` on both machines;
  `wpe-coexist` on the desktop and River).*
- [x] No blanket unsafe workaround: the fixes are a linker flag and two JavaScriptCore options;
  the experiments' `unsafe` is FFI and reading signal dispositions and masks.

M1's criteria, for WPE (`window-checks.sh`: 41 checks with DMA-BUF, 40 with shared memory, all
passing on the desktop and on louise-pc, in headless sway with GLES2, pixman, and GLES2 with
`--shm`; River runs live, without input or screenshots):

- [x] A real page and an animated/WebGL page present through the GPU path onto the host's page
  subsurface, as WebKit's DMA-BUFs attached as `wl_buffer`s. *0 CPU copies; 4 imports for a whole
  animation; 350 frames in 6 s at 17.1 ms median (60 Hz output) on both machines, 1 200 frames in
  10 s at 8.33 ms median on River at 120 Hz with the RTX 3070.*
- [x] No CPU copy on the normal path, and the fallback diagnosed: shared memory where DMA-BUF is
  unavailable (pixman) or forced, one copy per frame, counted. *`shm-copies`, `shm-bytes` and the
  transport in every report: 347 copies (1.35 GB) in 6 s at 1280 × 760; 1.01 GB/s on River.*
- [x] Frame callbacks and buffer release followed. *Frames paced by the host's callbacks
  (`wpe_view_buffer_rendered` at commit, so WebKit renders at most one frame ahead); releases
  hand buffers back (349 of 350 at the probe); at most 3 SHM buffers per view.*
- [x] Repeated resize, scale changes, hide/show and teardown behave correctly. *Scales 1.5, 2,
  1.25, 1 and a resize: the page sees the right `devicePixelRatio` and size, shows, and clicks land
  at the same CSS position; at most one stale frame per change, one-pixel rounding differences
  shown (WPE.md); hidden views present nothing; shutdown clean.*
- [x] Keyboard focus routes to page and chrome, with keysyms, keycodes and modifiers. *å ä ö and
  a dead-key ä typed, F2 delivered, blur and focus when the chrome takes and returns the keyboard,
  nothing typed into the page meanwhile, clicks and the wheel.*
- [x] Page animation does not cause chrome repaints. *2 chrome paints (first configure and resize)
  during every animation, on all machines and live.*
- [x] An idle page leaves the owner loop asleep. *1 loop wakeup (the probe's own) and 0 GLib
  dispatches in 5 s, every machine and transport, and on River. That counts the owner loop
  only, not WebKit's threads and processes; across `sig`'s whole process tree an idle shown WPE
  page makes 4.7 context switches a second, and a hidden one that animated about 150 (WebKit's
  own; "Review fixes").*
- [x] WebKit's GLib main loop runs inside the owner loop with no busy polling (decision 64).
  *Unit test `sources_wake_the_owner_and_an_idle_context_sleeps`; the idle figures above.*
- [x] Diagnostics identify the transport, the DRM device and the fallback. *`transport`,
  `device` (`/dev/dri/renderD128`), formats (756), copies and bytes in every report.*
- [x] Runs on River with gharial and the RTX 3070. *Three live runs (20, 15 and 9 s): a DMA-BUF
  animation then an idle page, the SHM fallback, and `wpe-coexist` (12 of 12).*

Open (WPE.md, "Limitations and open problems"): `requestAnimationFrame` at 60 Hz on faster
outputs (no `WPEScreen`); input methods, clipboard, popups, new windows, downloads, permissions,
the back-forward list and accessibility are not in the prototype (the engine crate does all but
popups and accessibility); implicit synchronization only; the host's `PresentMode::Gl` name for a
non-GL presenter; one unexplained click offset right after a page loaded; `wpe-coexist` not run
on louise-pc (Servo must be rebuilt there); `ci.yml` and CLAUDE.md's pre-commit commands must
exclude `sighurt-engine-wpe` and `wpe-coexist` (*done*, "Final verification and documentation").

### WPE — The engine crate `sighurt-engine-wpe`

The prototype as a usable engine (plan §14 by analogy, §12, §16, §17, §20, §25): [`WPE.md`](WPE.md),
"`sighurt-engine-wpe`: the engine". `WpeRuntime` implements `EngineRuntime<Target = TargetLease,
FramePermit = FramePermit>` through the WPE Platform API; `sig` wires it in separately (feature
`engine-wpe`). Decisions 69–73. Tests: `cargo test -p sighurt-engine-wpe --lib` (14 unit tests:
navigation rules and history effects, input-method signals on WebKit's own class, keysyms, the
GLib loop, cursors, coalescing, schemes); `tests/headless.sh` runs `tests/engine.rs` in headless
sway; `tests/window-checks.sh` drives `examples/wpe-window`. Clippy `-D warnings` and rustfmt
clean. All runs on this desktop (RTX 3070), headless sway 1.12, 2 October 2026.

- [x] Navigation events with ids: `NavigationStarted` for the browser's, `Committed` with a
  document and a history effect from WebKit's back-forward list by entry identity, `Failed`
  (`Load` or `Cancelled`); title, the hovered link as status text, cursor, `LoadingChanged`.
  *`navigation::tests` (6, including WebKit's dropped pending-request marker); `engine.rs`:
  fragment and `pushState` keep the document with the page's ids, back across and within
  documents, forward by two, beyond the end, reload, two navigations in a row, an unresolvable
  host, a 204, Stop; window-checks: back, back, forward, reload commit as traversals and a
  replace, the status text follows the pointer over a link.*
- [x] `HistoryChanged` from the back-forward list, traversal by any delta. *`engine.rs`: entries
  and current index after each step; beyond the list `Cancelled` without WebKit.*
- [x] Reload, stop, zoom, visibility. *`engine.rs` (reload, Stop, hidden views present nothing and
  present when shown); window-checks (hide/show, tabs, page zoom: the page sees
  `devicePixelRatio` 2 and half its size).*
- [x] Clipboard and permission prompts as `ServiceRequested`, failing closed. *`engine.rs`:
  geolocation refused (the page gets error 1) and granted (error 2: WebKit's own GeoClue provider is
  refused); window-checks: copy reaches the Wayland clipboard through `ClipboardWrite` (`wl-paste`)
  and paste comes from it through `ClipboardRead` (`wl-copy`, "field åäöäyxyz"). Camera and
  microphone are mapped but WebKit asks only when a capture device exists, and none was visible in
  the sandbox.*
- [x] New windows as `OpenRequested(NewView)` after a user's click; downloads as
  `ServiceRequested(Download)`. *`engine.rs`: a click on a `target=_blank` link asks for a tab
  without navigating; an attachment and unshowable content become download requests with URL and
  name, the navigation `Cancelled`; other schemes `OpenRequested(CurrentView)`; `window.close()`
  `CloseRequested`; file pickers as `PickFiles` for a click only.*
- [x] Text input (IME) through `WPEInputMethodContext`. *`ime::tests` (WebKit's signals in order);
  `engine.rs` with a real input method (zwp_input_method_v2 through the host): preedit shown,
  commit typed, surrounding text seen, a password field as a password with `sensitive_data` and
  `hidden_text` and without its text.*
- [x] `ViewFailed` on a web-process crash, with reload; `RuntimeFailed`; shutdown order. *`engine.rs`:
  a terminated web process fails its view only, the other view navigates and presents, a reload
  makes a new document; window-checks: `SIGKILL` of the web process, then the page shown again;
  every run exits with no protocol error. `RuntimeFailed` (a broken compositor connection on the
  presenter's queue) is implemented, not run.*
- [x] JavaScriptCore's two options before WebKit is first used; the GLib watch thread with
  `EngineWaker`. *Unchanged from the proof; `glib_loop::tests`; `wpe-coexist` now links the crate:
  `coexist-checks.sh` 14 of 14 (Servo, Wasm and WebKit traps, crash, exports).*
- [x] DMA-BUF presentation with a diagnosed, counted SHM fallback; diagnostics. *window-checks 60
  of 60 with GLES2 (DMA-BUF: 0 copies, 4 imports for 350 frames), pixman (SHM: 346 copies,
  1.35 GB, logged as the fallback) and GLES2 with `--shm` (343 copies); `renderer()` names
  transport, device and driver. Outputs in `sighurt-engine-wpe/runs/`.*
- [x] Real pages, https, WebGL, video, two views, å/ä/ö, scales 1, 1.5, 2 (and 1.25), idle wakeups,
  zero copies on DMA-BUF. *window-checks: `https://example.com/` loads and is shown, WebGL
  animates (350 frames in 6 s, 17.1 ms median), a VP9 video plays, two views animate side by side,
  `å ä ö` and a dead key typed, the page sees each scale's `devicePixelRatio` and size and clicks
  land at the same CSS position, 1 loop wakeup and 0 GLib dispatches in 5 s idle.*
- [ ] Run on louise-pc and in `sig`. *In `sig`: done, next section. On louise-pc: not yet; its
  benchmark runs held its lock, and its profile's Rust is 1.95 while the workspace needs 1.98 (the
  pinned nixpkgs' 1.98.1 works when put first on `PATH`). Since ("Review fixes"): `shell.nix`
  brings the pin's Rust (decision 86); louise-pc didn't answer over SSH in that pass.*

Open (WPE.md, "Limitations and open problems (the engine)"): `requestAnimationFrame` at 60 Hz;
navigation-id races in the instant between a browser request and WebKit starting it; an empty
paste before the real one; downloads fetched again without WebKit's cookies; `file:` media and
media without an audio server; `<select>`, context menus, dialogs, HTTP authentication,
fullscreen, pointer lock, accessibility; 4.0 loop wakeups per animated frame on DMA-BUF (from 5.8:
decision 73).

### WPE — In `sig`: the default build, per-site routing, links and settings

`sig` compiles WPE WebKit in by default and opens with it what the configuration and the user give
it; Servo stays the default engine for the web ([`WPE.md`](WPE.md), "In `sig`"). Decision 78.
Everything below ran on this desktop (RTX 3070, headless sway 1.12 with GLES2) on 2 October 2026;
scratchpad runs `wpe-int/…`.

- [x] Feature `engine-wpe` in `sig`'s `default = [...]` beside `engine-servo` and `engine-wasm`;
  `[engines] default` stays `servo`, and WPE opens what `[routing.wpe] hosts` gives it and what
  `page.open-in wpe` asks for. The built-in configuration and the README say so. *`engines.sh`
  `wpe`: a page on `localhost`, which `[routing.wpe] hosts = ["localhost"]` claims, opens in
  WebKit; `:page.open-in wpe https://example.com/` too; a page on 127.0.0.1 typed into the same tab
  opens in Servo.*
- [x] A machine without the WPE prefix gets a clear build error. *The engine's build script stops
  with `cargo::error` lines naming `nix/build-wpewebkit.sh`, `--pull louise-pc`, shell.nix and
  `--no-default-features --features engine-servo,engine-wasm`, then why (no
  `SIGHURT_WPE_PKG_CONFIG_PATH`, or pkg-config's answer): both cases built in a scratch target
  directory.*
- [x] `sig` linked with `-Wl,--exclude-libs,ALL` and an RPATH to the prefix (`build.rs`, decision
  65). *`sig` exports 1 symbol (`main`), where the build before exported 1 075; with
  `LD_DEBUG=bindings LD_BIND_NOW=1 sig --version`, no shared library binds into it but libpulse's
  look-up of `main` (837 bindings before, 0 of them from WebKit's library, which wasn't linked);
  `engines.sh` `wpe` checks both.*
- [x] `[engines.wpe] user-agent` and `storage`. *`registry::tests`:
  `the_core_learns_what_each_engine_honors` (WPE honors both, and a file setting both is valid),
  `webkits_configuration_follows_its_settings` (profile `{data_dir}/sighurt/wpe`, none when
  ephemeral; the user agent); `tests/engine.rs`: the configured agent is the header WebKit sends
  and `navigator.userAgent`; `engines.sh` `settings`: with `user-agent` and `storage =
  "ephemeral"`, `page.open-in wpe` of `ua.html` reports the agent both ways, and after quitting
  nothing of WebKit's is in the data or cache directory; `wpe`: WebKit keeps its profile
  (`localStorage`, caches) in the data directory.*
- [x] `NavigationRequested` and `AnswerNavigation` in the WPE adapter, for a link or a GET form the
  user clicked (WebKit's user-gesture flag and navigation type; WebKit's policy decision doesn't
  tell frames apart, WPE.md has the probe). *`tests/engine.rs`
  `the_page_asks_before_it_navigates`: a click on a link asks, for the link's document, and nothing
  is fetched before the answer; allowed, it commits with the page's own id (`Push`); the browser's
  back and reload don't ask; denied, nothing is fetched; a new document refuses what the old one
  held and a late answer does nothing; a GET form asks; a click's script and a POST form go ahead
  without asking; 17 links clicked in 17 frames: frames loading ask nothing, 16 are held and the
  17th goes ahead, then the 16 go ahead when allowed; closing the view refuses what it holds and
  nothing of the view follows `ViewClosed`. `engines.sh` `wpe`: from the WPE page a link to a page
  routing gives Servo opens there and back returns to the kept WPE page, a link on its own host
  stays, a click's script stays in WebKit, and a link in a Servo page to `localhost` opens in
  WebKit; the core answered WebKit within 0.07–0.23 ms (eight answers, four runs).*
- [x] `page.open-in wpe` and the capabilities, exported like Servo's. *`sig`'s registry takes
  `sighurt_engine_wpe::CAPABILITIES`; the runtime reports the same (no "as the registry says"
  warning in any run's log).*
- [x] End to end in `sig`: `engines.sh` scenario `wpe`, 59 checks: what `sig` exports and binds;
  the routing rule and `page.open-in wpe` (https://example.com/); a click at its position, å, ä, ö
  and a dead key, the clipboard both ways; idle after WebKit's scrollbar fades (the owner loop: 1
  wakeup in 3 s, no frame, no paint; the whole process tree only since "Review fixes"); a local WebGL page at the output's 60 Hz with no chrome paint and no CPU copy
  (every WPE frame `readback_bytes=0`, the renderer line `mode=hardware` on DMA-BUF); a download of
  content WebKit can't show into `[downloads] directory`; one tab across Servo, WPE and Wasm back
  and forward with nothing loaded again; links between Servo and WebKit; `SIGKILL` of WebKit's web
  processes, the tab's error, Servo going on and F5 in a new web process; a clean quit and the
  profile. *Runs `wpe-int/e4` and `wpe-int/verify/engines`: 59 of 59 each; screenshots
  `02-typed-and-pasted`, `03-webgl`, `04-example-com`, `06-from-servo-to-wpe`, `07-crashed` and
  `08-reloaded` looked at.*
- [x] Found and fixed: JavaScriptCore took `sig`'s SIGUSR1 (decision 78). *The first `engines.sh`
  run: WTF logged "Overriding existing handler for signal 10", and `sig` stopped at the first
  diagnostics request. With `JSC_SIGNAL_FOR_GC=12` set at the start of `main`, the check "WebKit's
  JavaScriptCore left sig's SIGUSR1 (diagnostics) alone" passes and every diagnostics request is
  answered.*

Tests: `cargo test -p sighurt-api` 32, `-p sighurt-core` 126, `-p sighurt-engine-wpe --lib` 14,
`-p sighurt-browser` 33 with `engine-demo,engine-wasm,keymap-modal`, 32 with `engine-wpe` alone
and 35 with its default features and `keymap-modal`; the WPE compositor test
(`sighurt-engine-wpe/tests/headless.sh`, GLES2) and `window-checks.sh` (GLES2, 60 of 60) after the
change. Clippy `-D warnings` on all targets of api, core and the WPE adapter, of `wpe-coexist`, and
of `sig` with no engine, `engine-demo`, `engine-wpe`, `engine-demo,engine-wasm,keymap-modal,
chrome-line`, `engine-servo,engine-wasm` and its default features with `keymap-modal`; rustfmt;
rustdoc `-D warnings` on the WPE adapter (its broken and private links fixed) and the api. With the
final code, both suites whole: `engines.sh` 217 of 217 (servo 63, wasm 29, cross 33, settings 17,
links 16, wpe 59; run `wpe-int/verify/engines`) and `headless.sh` 74 of 74. Eight guarantees broken
on purpose in place, one at a time under one hold of the machine's lock, each file checked byte for
byte afterwards, each failed the test meant for it (`wpe-int/breaks`): a held navigation used when
dropped, a click's script asked about, a POST form asked about, no limit of 16, a new document
keeping what the old one held, the user agent not applied, and in the registry `ephemeral` keeping
a profile and the user agent not passed on.

Open: the WPE scenario hasn't run on louise-pc or River; JavaScriptCore logs "ERROR: invalid
option: JSC_SIGNAL_FOR_GC=12" once per WebKit process; a script's navigation that a click ran stays
in WebKit and a link clicked in a frame moves the whole tab (WPE.md, "In `sig`"); `[engines.wpe]
javascript` could be honored (WebKit's `enable-javascript` setting) but nothing uses it yet
(extension-api.md §1.10); CLAUDE.md's pre-commit commands and `ci.yml` must exclude
`sighurt-engine-wpe` and `wpe-coexist` (no WPE prefix in CI), and CLAUDE.md's "Anything that builds
Servo" commands now also need the prefix (not this track's files). *Since ("Final verification and documentation"): the CI and
CLAUDE.md items are done; `sig` with WPE WebKit ran on River (R2: a page the routing gave WPE,
DMA-BUF on the RTX 3070, no copy); the `wpe` scenario still hasn't run on louise-pc.*

### Extension API — configuration and the keymap and chrome APIs (steps 1–4)

The design is [`extension-api.md`](extension-api.md); this is its part 3, "A. The APIs, with no
change in behavior", steps 1–4. Decisions 67 and 68. Everything below ran on this desktop
(RTX 3070) on 2 October 2026 with the working tree of that moment.

- [x] Step 1: `sighurt_api::{settings, keymap}`, `input::KeyboardFocus` (replacing the core's and
  the chrome's `Focus`) and `commands::CommandSet`; the `bindings` keymap through them. *`Chord`
  moved unchanged into the api, its seven tests with it; `KeyState` holds a `Box<dyn Keymap>`
  and keeps the taken-press rule for any keymap. `sighurt-api/tests/keymap.rs` implements a
  keymap with a two-key sequence from outside the crate. Core tests with a fake keymap
  (`tests/browser.rs`): `a_taken_press_takes_its_release_whatever_the_keymap_says`,
  `run_then_pass_delivers_to_the_new_focus`, `the_keymap_hears_context_changes`,
  `a_changed_indicator_redraws_the_chrome`. The existing key tests pass after the rename
  (`consumed_presses_consume_their_releases`, `a_held_key_never_turns_into_a_shortcut`,
  `losing_the_keyboard_forgets_held_keys`, `bound_keys_never_reach_the_page_by_halves`,
  `focus_follows_the_core`).*
- [x] Step 2: `[input] keymap`, `[keymap.<name>]`, the build's kinds in `Environment`,
  `Config::parse(.., &Environment)`, notices. *`config::tests`:
  `an_unknown_keymap_is_an_error_that_lists_the_builds`,
  `tables_for_what_the_build_lacks_get_a_notice` (keymaps, chromes, routing, `enabled`; the
  built-in file stays silent), `a_key_table_nobody_reads_gets_a_notice` (both ways),
  `keymap_bindings_points_to_keys`, `a_keymaps_problems_are_prefixed_and_in_the_one_list`,
  `the_selected_keymap_reads_its_own_table`, `dates_are_not_settings`; `tests/browser.rs`:
  `a_reload_that_keeps_the_keymap_configures_it_and_keeps_its_state`,
  `a_switch_replaces_the_keymap_and_a_held_keys_release_is_still_taken`,
  `configuration_notices_are_shown_at_start_and_on_reload`. Changed: every caller of
  `Config::parse`.*
- [x] Step 3: `sighurt_ui::extension`; the `standard` chrome through it; tabs by id; `sig`
  contains the snapshot's strings. *sighurt-ui's `Chrome` is `Model`, returning `ChromeAction`s
  (`UiAction` is gone); `Snapshot::keymap` and `Snapshot::contain` (every field's bound) are new;
  the core has `BrowserEvent::SelectTab` and `CloseTab`. All sighurt-ui tests pass and the eleven
  golden images are unchanged (`git status sighurt-ui/tests/golden` is clean; nothing was
  blessed). Changed: `tabs_select_close_and_open` (`SelectTab(id)`, `CloseTab(id)`). New:
  `sighurt-ui/tests/extension.rs` drives the standard chrome through `Box<dyn Chrome>` only (a
  tab click selects by id, an identical snapshot repaints nothing, a resize repaints every listed
  surface, painting the page through the trait matches golden `home-100` and is byte for byte
  the model's painting) and implements a chrome of its own (input areas, a theme, a text field);
  `state::tests::every_string_of_a_snapshot_is_contained_to_its_bound`; in the core
  `closing_a_tab_by_id_after_the_list_shifted` and `selecting_a_closed_tab_by_id_does_nothing`;
  in `sig` `chrome::tests::the_snapshot_contains_what_pages_say` (a title with U+202E and a
  newline, through a real core).*
- [x] Step 4: `sig` drives `Box<dyn Chrome>` with named surfaces and input areas; `[ui] chrome`;
  the core checks `[ui]`. *`sig`'s `chrome::ChromeTargets` is the bookkeeping, unit-tested
  without a compositor (`names_get_targets_in_the_chromes_order`,
  `a_ninth_name_is_refused_and_reported_once`, `rectangles_are_clipped_to_the_window`,
  `input_rectangles_are_clipped_to_their_surface`,
  `a_name_no_longer_listed_is_hidden_with_its_last_rectangle`); core tests
  `ui_is_checked_against_the_build`, `unknown_color_names_are_errors` (moved from
  `persistence`), `a_reload_that_changes_the_chrome_says_it_applies_at_restart`; changed
  `keys_and_ui_are_the_users_alone` (`[ui] font` valid, `fnt` an error).
  `sighurt-browser/tests/headless.sh`: 45 of 45, the roles still `chrome`, `status`, `page`, and
  the new check "no chrome target held more than 3 buffers" (2 at most over the main
  scenario's storm and scale changes; scratchpad runs `e2e1` and `e2e2`, the second with the
  final code; screenshots `main/06`, `config/02` and `config/03` looked at: the unknown color
  is now the core's error). `engines.sh` with Servo
  and Wasm: 121 of 121 (servo 59, wasm 29, cross 33; run `eng1`, screenshots `servo/04` and
  `servo/06-scale-1.5` looked at).*

Tests: `cargo test -p sighurt-api` 28 + 1, `-p sighurt-core` 45 + 52, `-p sighurt-ui` 28 + 6 + 23
+ 11 (1 ignored) + 1, `-p sighurt-browser` 27 with `engine-demo` and 27 with its default features; clippy
`-D warnings` on all targets of api, core and ui, and of `sig` with no engine, `engine-demo`,
`engine-demo,engine-wasm` and its default features; rustfmt. Fourteen guarantees broken on
purpose in a copy of the file, one at a time, each failed the test meant for it: a passed repeat
of a taken press, a `RunThenPass` press taken, the context never told, a reload always replacing
the keymap, a switch forgetting taken presses, an indicator change not redrawn, tabs by number,
the restart notice, the unused-`[keys]` notice, the missing-keymap notice, an uncontained
snapshot, hidden surfaces left out of the placement, unclipped input areas, a tab click as a
numbered command.

Open: `[ui] font` and `font-size` are checked and reach the chrome in its `Theme`, but the
standard chrome draws with its own font and sizes until step 17, and the default file doesn't
document them yet; `extension-api.md`'s status line and changelog don't record the
implementation; CLAUDE.md's and the README's command lists gain `page.open-in`, `page.send-key`
and `chrome.<action>` with steps 5, 6 and 12, which add them. `sig` with these changes has not
run on River. *Since ("Final verification and documentation"): the font is drawn (step 17) and documented, the command lists
are complete, and `sig` with the `bindings` keymap and the standard chrome ran on River (R2);
`extension-api.md` is still open.*

### Extension API — commands, the modal keymap, side buttons and scrolling (steps 5–7 and 10)

[`extension-api.md`](extension-api.md), part 3, steps 5, 6, 7 and 10, their API, core and `sig`
side; the chrome's half of steps 5 and 10 (the standard chrome's `chrome.toggle-tabs`, removing
its side-button code) is the chrome track's. Decision 74. Everything below ran on this desktop
(RTX 3070) on 2 October 2026, with the working tree of that moment (the chrome and WPE tracks'
work in progress included).

- [x] Step 5: `chrome.<action>`. `Command::Chrome(action)`: kebab-case, 1 to 32 characters, no
  argument. It is checked at load against the selected chrome's actions through `CommandSet`, in
  `[keys]`, `[input.buttons]` and any keymap's table alike; the core returns
  `Effect::ChromeCommand(action)`, and `sig` hands it to the running chrome as
  `ChromeEvent::Command` or shows a notice naming the commands it has (`sig`'s `chrome::command`).
  *api `commands::tests::chrome_commands_are_kebab_case_and_take_no_argument` (an argument, an
  empty action, upper case and `_` refused) and `a_command_set_names_what_its_chrome_lacks`; core
  `config::tests::chrome_commands_are_checked_against_the_selected_chrome` (the three tables in
  one list, and the same commands for a chrome with none) and `chrome_commands_go_to_the_chrome`
  (bound and typed; the keyboard stays where it is); `sig`
  `chrome::tests::a_chrome_gets_its_own_commands_and_a_notice_says_what_it_lacks`; `headless.sh`
  `modal`: `:chrome.nope` puts `sig`'s notice in the status strip (screenshot `modal/04`: "The
  standard chrome has no command chrome.nope; it has chrome.toggle-tabs.").*
- [x] Step 6: `page.send-key <key>`. `Command::PageSendKey(SentKey)`, with the modifiers, the W3C
  key and the evdev code: a named key (`down`, `pageup`, `enter`, `f5`, …, or a W3C key name that
  is also the code of a key that types nothing on common layouts and isn't one of a pair or on the
  keypad) or `space`, with modifiers; characters and `code:` are refused. The core presses and
  releases it in the shown view, back to back, only while the page has the keyboard; run by a key
  press, that press is the page's activation. *api `send_key_presses_named_keys` (codes, the round
  trip through `Display`, space's text, every refusal); core
  `a_sent_key_is_pressed_and_released_in_the_page_back_to_back` (two effects, nothing between),
  `a_sent_key_needs_the_page_to_have_the_keyboard` (the chrome has it; a `sig:` page shows),
  `a_key_sent_by_a_key_press_is_the_users_activation` (as a command a pop-up is blocked; from
  `alt-j` it opens a tab); `engines.sh` `servo`, on a page 20 000 pixels tall: `alt-j`, bound to
  `page.send-key end`, reaches Servo as a keydown with key and code `End` and scrolls the page to
  its bottom (19 304), and `page.send-key home` brings it back to 0.*
- [x] Step 7: `sighurt-keymap-modal` (§2.5), feature `keymap-modal`, `[input] keymap = "modal"`:
  modes, sequences of up to 4 keys, `always`, `pass` modes, a `typing` mode, `{ run, pass = true
  }`, the indicator. It depends on `sighurt-api` only (`toml` is a dev-dependency of its tests).
  *`sighurt-keymap-modal/tests/modal.rs`, 13 tests through `KIND` and `Box<dyn Keymap>` only: the
  design's table is valid (its chrome command checked against the chrome), modes and the indicator
  ("NORMAL g"), sequences, a failed sequence starting afresh, modifier and dead keys inside a
  sequence, unbound keys swallowed or passed, the typing mode, the chrome (only `always`, and only
  its keys that don't type), `RunThenPass`, repeats, `reset` and `context` ending a sequence, a
  reload keeping the mode, and every configuration problem (19, including a prefix in the same
  mode and with `always`, and sequences starting with a typing key where keys pass). `headless.sh`
  `modal`, 13 checks: `g` alone waits and `g t` shows the next tab; in normal mode `z` and `j`
  type nothing, `i` then "hej" reaches the page and Escape leaves insert mode (the session's title
  is exactly "Demo: resize · hej"); `x` closes a tab; `:` opens the command line with the colon in
  it, and `tab.select 1` typed there (with `t` bound in normal mode) runs; ctrl-q in `always`
  quits (screenshots `modal/02`–`04` looked at).*
- [x] Step 10: `[input] scroll-speed` and `[input.buttons]`, core and `sig`. `sig` sends every
  side-button event to the core as `BrowserEvent::Button`, over a view or the chrome; the built-in
  file binds `back` and `forward` to `page.back` and `page.forward`. *core
  `config::tests::input_settings_merge_key_by_key_and_are_checked`,
  `a_bound_buttons_release_stays_taken_after_a_reload_unbinds_it` (and an unbound press and its
  release reach the page), `side_buttons_over_the_chrome_run_their_commands_or_go_nowhere`,
  `scrolling_goes_scroll_speed_times_as_far` (pixels and 120ths, rounding never to 0);
  `the_mouse_back_button_goes_back` passes unchanged; `headless.sh` `modal`: the back button over
  the tab strip goes back and the forward button over the page goes forward (the tab's history
  state in the diagnostics); `engines.sh` `servo`: a wheel notch scrolled a Servo page 15 px, and
  45 px after `[input] scroll-speed = 3` was added to the file while `sig` ran.*

Tests: `cargo test -p sighurt-api` 30 + 1, `-p sighurt-core` 47 + 59, `-p sighurt-keymap-modal`
13, `-p sighurt-browser` 28 with `engine-demo,keymap-modal` and 28 with its default features and
`keymap-modal`. Clippy `-D warnings` on all targets of api, core and the modal keymap, and of
`sig` with no engine, `engine-demo`, `engine-demo,keymap-modal`,
`engine-demo,engine-wasm,keymap-modal` and its default features with `keymap-modal`; rustfmt.
`headless.sh` (built with `engine-demo,keymap-modal`): 58 of 58, three times (scratchpad runs
`e2e1`, `e2e2` with the final code, and `e2e3` with the scripts' fix below). `engines.sh` `servo`,
with Servo built here: 63 of 63, the 59 of before and the 4 above (run `eng2`); its first try ran
another track's demo build of `sig`, which a build had put in `target/debug` between this script's
build and its link, so `engines.sh` and `headless.sh` now build and link their binary under one
hold of the machine's lock. Twenty-five guarantees broken on purpose in a scratch copy of api,
core and the keymap, one at a time, each failed the test meant for it: a sent key reaching the
page while the chrome has the keyboard, a sent key not counting as activation, a taken button's
release decided by the binding of the moment, an unbound button over the chrome reaching the page,
a wheel step rounded to nothing, no scaling, a side button arriving as `Pointer` skipping the
bindings, no `ChromeCommand`, button commands parsed without the chrome's actions, no range check
on `scroll-speed`, a button's default lost when the file has `[input]`, characters, paired keys
and keypad keys accepted as sent keys, upper case in a chrome action, `CommandSet` not checking
the action; and in the keymap: no prefix check, no typing-start check, a failed sequence not
starting afresh, modifiers breaking a sequence, the last key of a sequence repeating its command,
typing keys of `always` applying in the chrome, a mode's bindings applying in the chrome, unbound
typing keys passing in normal mode, no typing mode, and a context change keeping an unfinished
sequence.

Open: CLAUDE.md's command list and the README's command table need `page.send-key <key>` and
`chrome.<action>`, and CLAUDE.md's pre-commit clippy of `sig` and `ci.yml` the `keymap-modal`
feature; `extension-api.md` doesn't record the implementation; the built-in file documents the
standard chrome's command but not yet its `[chrome.standard]` options (steps 15 and 16, the chrome
track's); the standard chrome doesn't show the keymap's indicator (the chrome track's); the modal
keymap's limits of §2.5 stand (no way out of a page's text field but a click, no link hints, no
find, no counts); `sig` with these changes has not run on River. *Since ("Final verification and documentation"): CLAUDE.md,
the README, `ci.yml` and the built-in file are done, and the standard chrome shows the indicator
(decision 75); the modal keymap ran end to end with all three engines (`engines.sh` `showcase`),
not on River.*

### Extension API — the chromes: options, the line chrome, fonts (steps 5, 8, 10 and 15–17)

The chrome's side of [`extension-api.md`](extension-api.md) part 3: step 5's
`chrome.toggle-tabs`, step 8 (`sighurt-chrome-line`, with sighurt-ui's `Canvas` split out of
`paint_cpu`), step 10's removal of the chrome's side-button code, and steps 15–17
(`[chrome.standard]`, `tabs = "left"`, `[ui] font` and `font-size`); and a bug the verification
found: the address line showed percent-encoded addresses as they were. Decision 75. Everything
below ran on this desktop (RTX 3070) on 2 October 2026 with the working tree of that moment, the
keys lane's core and `sig` changes in it. End to end: `sighurt-ui/tests/headless.sh` (new: `sig`
with `engine-demo,chrome-line` in `tools/headless-sway`, pixman, with the binaries copied out of
`target/` right after the build), 35 of 35 checks in the run `chrome-lane/run2` (scratchpad):
`line` 11, `overlay` 12, `left` 8, `font` 4; every screenshot looked at. Again 35 of 35 with the
final code (run `run3`).

- [x] Step 5, the chrome's side: `ChromeEvent::Command(action)`; the standard chrome's
  `commands` is `["toggle-tabs"]`, which hides the tabs or shows them where `tabs` puts them (at
  the top when that is `hidden`). *`sighurt-ui/tests/extension.rs::toggle_tabs_hides_and_shows_them`
  (top, left and hidden, through the trait). End to end (`left`): `ctrl-b` bound to
  `chrome.toggle-tabs` unmaps the `tabs` target and the page grows to 1280 px, and a second press
  maps it again. A first run bound it with the line chrome selected, and the file was refused:
  "the line chrome has no command chrome.toggle-tabs; it has none".*
- [x] Step 8: `sighurt-chrome-line`, `[ui] chrome = "line"`, feature `chrome-line` (two lines in
  `sig`'s manifest, two in its registry). *`cargo tree -p sighurt-chrome-line -e normal`:
  sighurt-api and sighurt-ui only. `tests/line.rs`, 7 tests through `Box<dyn Chrome>`: typing an
  address and Enter; `:tab.next`, the page getting the keyboard before the command; a bad
  command; Escape; a paste (only the latest answer, once, not after Escape; Ctrl+A Ctrl+C copies
  the decoded address); a click placing the caret where it is drawn at 100, 125, 150 and 200 %;
  its surfaces (`line`, and `page` on `sig://home`; `position = "bottom"`; 36 px at 18 px);
  repaints only for what changed; the kind's check. Golden images `line-100`, `typing-150`,
  `error-200` and `home-100` looked at. End to end (`line`): the roles are `line` (1280 × 28) and,
  on `sig://home`, `page`; `ctrl-l` and a typed `demo://resize` open it; a click on the line and
  a typed `demo://animation` open that (120 frames in 2 s, 0 chrome paints); 3 s idle: 0 chrome
  paints, 1 wakeup (the report's).* `Canvas` (with `Pen`) now holds what `CpuPainter` did to a
  buffer, and `Fonts`, `TextStyle` and `ShapedText` are public, for other chromes.
- [x] Step 10, the chrome's side: the standard chrome does nothing with the side buttons.
  *`side_buttons_are_not_the_chromes`; `toolbar_buttons` lost its side-button checks (the keys
  lane's core tests have them).*
- [x] Step 15: `[chrome.standard]` `status = "strip" | "overlay"`, `buttons`, `compact`, `tabs =
  "top" | "hidden"`, checked by the standard kind. *`layout::tests`:
  `each_option_moves_only_its_part`, and `odd_sizes_keep_everything_inside` over every
  combination of the options at 14 and 18 px; `hit_targets_stay_on_drawn_controls_at_every_scale`
  now with six option sets (compact; no buttons with the overlay; left; left and compact at
  18 px; hidden at 18 px) at four scales; `the_status_overlay_lies_over_the_page_and_takes_no_input`
  (listed only with status text, `InputArea::Rects([])`, one rectangle for every hovered link,
  the page unchanged); `the_standard_kind`; golden `compact-100`, `no-buttons-125`, `overlay-150`
  looked at. End to end (`overlay`): no status text, no status target; the pointer on the resize
  page maps the 640 × 20 overlay and the page stays 1280 × 716; under the overlay the page still
  gets the pointer (its crosshair line drawn at x 300, then 500) with 0 placements meanwhile;
  `status = "strip"` saved to the file maps the 1280 × 20 strip and the page shrinks to 696 at
  once, and back.*
- [x] Step 16: `tabs = "left"`: rows in a `tabs` surface of their own below the toolbar, the
  new-tab button the last row, scrolled a whole row at a time (3 a wheel notch; a row per row's
  height of touchpad). *`the_tab_list_scrolls_by_whole_rows` (40 tabs),
  `the_tab_list_scrolls_and_follows_the_active_tab` (only the list repaints; a switch to a tab out
  of view scrolls it into view), `the_tab_list_on_the_left` through the trait; the hit targets
  above; golden `tabs-left-125` looked at. End to end (`left`): a 220 × 736 `tabs` target beside
  the 1060 px page; a click on the third row shows tab 3.*
- [x] Step 17: `[ui] font` and `font-size`. *`heights_follow_the_font_size` (14 px: 40/44/20,
  18 px: 51/57/26, compact and 9 px too), `styles_scale_with_the_font_size`,
  `a_family_that_isnt_installed_falls_back_and_says_so` (by any case; the log's warning),
  `the_font_size_scales_the_standard_chrome` (a reload back to 14 px lays out again), the caret
  test at 14 and 18 px; golden `font-18-100` and `font-18-home-100` looked at. End to end
  (`font`): 18 px gives a 108 px chrome and a 26 px strip, the log says "the font "Nope Sans" is
  not installed; the chrome's text is in DejaVu Sans", and a saved 14 gives 84 and 20 at once.*
- [x] Addresses read decoded where that is safe (`extension::readable_url`), in the address line
  and in the status line's hovered links, in both chromes. *`extension::tests`:
  `addresses_read_decoded`, `what_could_hide_or_fake_the_address_stays_encoded`,
  `the_shown_form_opens_the_same_address` (the url crate parses each shown form back to its
  address); `the_address_line_reads_decoded` (Enter on it opens the decoded form; the page's
  accessible value stays the committed address). End to end (`font`, screenshot):
  `demo://pattern?%C3%A5%C3%A4%C3%B6%E2%80%AE#K%C3%A4llor` reads
  `demo://pattern?åäö%E2%80%AE#Källor`; in the keys lane's suite, `main/11` shows
  `demo://slow?åäö`.*
- [x] The standard chrome shows the keymap's indicator at the address field's right end (the
  keys lane's section left this open). *`an_identical_snapshot_repaints_nothing` changed: an
  indicator repaints the chrome alone; golden `compact-100` shows "NORMAL g"; in `sig` with the
  modal keymap, the keys lane's `modal/02` shows "INSERT".*

Tests: `cargo test -p sighurt-ui` 36 + 10 + 26 + 13 (1 ignored) + 1, `-p sighurt-chrome-line` 7,
`-p sighurt-browser --no-default-features --features engine-demo,chrome-line` 28; clippy `-D
warnings` on all targets of sighurt-ui, sighurt-chrome-line and that `sig`; rustfmt. The eleven
golden images from before re-render byte for byte (blessed into a copy, compared with `cmp`).
The keys lane's `sighurt-browser/tests/headless.sh` (standard chrome, `engine-demo,keymap-modal`):
58 of 58 (run `chrome-lane/sigsuite`; screenshots `main/06` and `main/11` looked at), and its
`modal` and `main` again with the final code, 42 of 42 (run `sigsuite2`, `modal/02` looked at).
Twenty
guarantees broken on purpose, one at a time while holding the machine's lock (so no other build
saw them), each failed the test meant for it: bidi controls or ASCII decoded, the raw address
shown, the overlay taking input or listed without text, repaints for unlisted surfaces,
`toggle-tabs` doing nothing or keeping hidden tabs hidden, the list's scroll repainting the
toolbar, no reveal of the active tab, one row a notch, no font-size scaling, `compact` ignored,
the side buttons back in the chrome, no log for a missing font, the address text half a pixel
off its caret rectangle; and in the line chrome a command before the keyboard moves, a stale
paste, a repaint for every snapshot, a click not placing the caret.

Open: `extension-api.md`'s changelog, CLAUDE.md's crate and module tables (the new crate;
sighurt-ui's `canvas`) and the README's commands are other tracks' files; `default-config.toml`
doesn't document `[chrome.standard]`'s options, `[ui] font` or `font-size` yet; the wheel over
the tab list is unit-tested only (the virtual pointer has no axis); the line chrome and the new
options have not run on River. *Since ("Final verification and documentation"): CLAUDE.md, the README and the built-in file are
done; the line chrome and `tabs = "left"` ran with all three engines (`engines.sh` `showcase`),
not on River.*

### Extension API — zoom, keywords, page.open-in, engine settings, files (steps 9, 11, 12, 14, 18)

[`extension-api.md`](extension-api.md), part 3, steps 9, 11, 12, 14 (Servo's and the Wasm engine's
half; WPE's is the WPE integration's: a line in the registry naming the settings it honors) and 18.
Decision 76. Everything below ran on this desktop (RTX 3070) on 2 October 2026 with the working
tree of that moment (the chrome and WPE lanes' work in progress included). End to end: a new
`settings` scenario in `sighurt-browser/tests/headless.sh` (demo engine, 16 checks) and in
`tests/engines.sh` (Servo and Wasm in headless sway with GLES2, 15 checks), all passing
(scratchpad runs `settings-lane/h1` and `settings-lane/e1`; screenshots `settings/01` of both
looked at).

- [x] Step 9: `zoom`, 0.5 to 3 (the ladder's ends), live. New tabs start at it and `page.zoom-reset` returns to it; open and restored tabs keep their own. *core
  `config::tests::zoom_is_within_the_ladders_ends`;
  `tests/browser.rs::new_tabs_start_at_the_configured_zoom_and_reset_returns_to_it` (the view opens
  at it, `SetZoom(1.25)` on reset, a reload leaves open tabs as they are, restored tabs keep 1.0,
  1.25 and 0.9 where a new one takes the new 2.0); `headless.sh` `settings`: the session's zooms are
  [1.25, 1.25], 1.5 after `:page.zoom-in`, 1.25 after `:page.zoom-reset`, and [1.25, 1.25, 0.9]
  after `zoom = 0.9` was saved while `sig` ran and a tab was opened.*
- [x] Step 11: `[keywords]`. When the first word typed is a keyword, the rest goes where its
  template has `{}`, encoded as a search is; a template without `{}` is used for the keyword
  alone. *router `keywords_come_before_paths_hosts_and_search` (17 cases: queries, a keyword
  alone, a template without `{}` with and without a query, URLs, `sig:`, paths, `~/`, host names,
  `localhost:8000`, upper case, a keyword that isn't the first word); config
  `keywords_are_names_for_web_templates` (every refusal); core `keywords_open_their_templates`
  (from `page.open`, and live after a reload); `engines.sh` `settings`: "t åäö" typed into the
  address bar opens `count.html?q=åäö` in Servo.*
- [x] Step 12: `page.open-in <engine> [address]`, and chosen views (`View::chosen`). The engine's
  name is checked for its form when the command is parsed, the build and `enabled` when it runs,
  with the tab's error as for a typed address; without an address it opens the tab's committed
  address, else the one loading, else the one that failed. *api
  `open_in_names_an_engine_and_may_take_an_address` and the round trip of
  `display_gives_the_canonical_string_back`; core
  `open_in_reopens_the_page_in_the_engine_named_and_back_returns` (a Wasm view for the Servo
  page's address that replaces it once committed, back to the kept Servo view and forward, the
  new view chosen; the page's own navigation leaves it chosen, `page.open` into the same engine
  unchooses it in the same view and `page.open-in` the same engine chooses it again without a new
  view; an address routing gives to Wasm opened in Servo; typed text through the router),
  `open_in_takes_the_address_still_loading`, `open_in_says_why_it_cant` (a `sig:` page, an engine
  not in the build with the page kept, one not enabled, a scheme the engine doesn't open);
  `headless.sh` `settings`: `:page.open-in demo demo://resize`, and `:page.open-in servo
  https://example.com/` in a demo build puts "The servo engine is not part of this build of sig."
  in the status strip with the page kept; `engines.sh` `settings`: `:page.open-in wasm` of an app
  on `http://localhost:<port>`, an origin routing gives to Servo, shows it in the Wasm engine as a
  segment after the Servo page, and back shows the Servo page.* Nothing reads `chosen` until step
  13's hand-off of page navigations.
- [x] Step 14, Servo and Wasm: `[engines.<engine>] user-agent` and `storage`, a vocabulary the core
  checks from one table (`config::ENGINE_SETTINGS`) against what the registry says each engine
  honors (`Environment::engine_settings`: Servo both, Wasm `storage`, the demo engine none).
  *config `engine_settings_are_checked_against_what_each_engine_honors` (values, an unknown key,
  a setting the engine can't honor naming what it honors, a misnamed engine, user agents with a
  line break, a tab, a letter beyond ASCII or DEL, a table for an engine the build lacks checked
  for its form with a notice); changed: `an_old_file_with_a_version_says_what_moved` (the hints
  for `[engines.wasm] command` and `extensions` instead of "[engines]: unknown field `wasm`");
  core `a_reload_that_changes_engine_settings_says_they_apply_at_restart`; `sig`
  `registry::tests`: `the_core_learns_what_each_engine_honors` (and each name is a setting the
  core reads), `servos_configuration_follows_its_settings`,
  `the_wasm_engines_directories_follow_its_storage`,
  `an_ephemeral_engines_directory_lasts_until_the_end_of_shutdown` (mode 700 under
  `$XDG_RUNTIME_DIR`, kept through `shutdown`, gone after `remove_scratch`); Servo
  `runtime::tests::user_agent_is_firefox` (the executable's agent as it is) and
  `tests/engine.rs`, whose Servo is configured with a user agent that a test page's
  `navigator.userAgent` puts in its title (`tests/headless.sh`: the three test binaries pass
  in headless sway with GLES2);
  `engines.sh` `settings`, with `[engines.servo] user-agent = "SighurtTest/1.0 (engines.sh)"`,
  `storage = "ephemeral"` and `[engines.wasm] storage = "ephemeral"`: `ua.html` reports both the
  header the server got and `navigator.userAgent` as that string; a Wasm app's key lands in
  `$XDG_RUNTIME_DIR/sighurt-wasm-*/kv` (mode 700); a user agent changed while `sig` runs gets a
  notice; after ctrl-q there is no Servo profile, no Wasm store or module cache in the run's data
  and cache directories, and the run's directory is gone; `headless.sh` `settings`:
  `[engines.demo] storage` saved while `sig` runs is refused, "[engines.demo] storage: the demo
  engine can't honor it (it honors: none)" in the log and a notice in the strip.*
- [x] Step 18: `[downloads] directory` (absolute or `~/`, live, made by the first download that
  needs it) and `[session] restore` (read at start; writing stops and resumes live). *config
  `the_download_folder_is_absolute_or_in_the_home_directory`,
  `the_session_is_restored_unless_the_file_says_not`; `sig`
  `services::tests::downloads_go_to_the_configured_folder_made_when_first_needed`,
  `a_folder_that_cant_be_made_fails_the_download_and_leaves_nothing`; `headless.sh` `settings`:
  with `restore = false` a `sig` started over a saved session of three tabs shows one tab and no
  view, and a new tab and a quit leave the file byte for byte as it was; `restore = true` saved
  while `sig` runs writes its two tabs at once.* No engine of this build downloads through the
  service yet (WPE's will), so the configured folder is unit-tested, not run end to end.

Tests: `cargo test -p sighurt-api` 31 + 1, `-p sighurt-core` 53 + 65, `-p sighurt-browser` 33 with
`engine-demo,engine-wasm,keymap-modal` and 34 with its default features and `keymap-modal`, `-p
sighurt-engine-servo --lib` 28. Clippy `-D warnings` on all targets of api and core, of `sig` with
no engine, `engine-demo`, `engine-wasm`, `engine-demo,engine-wasm,keymap-modal` and its default
features with `keymap-modal`, and of the Servo adapter; rustfmt on every file changed. With the
final code, both suites whole: `headless.sh` 74 of 74 (main 29, config 9, close 4, disconnect 3,
modal 13, settings 16; run `settings-lane/h2`) and `engines.sh` 140 of 140 (servo 63, wasm 29, cross
33, settings 15; run `settings-lane/e2`). Twenty-nine guarantees broken on purpose, one at a time,
each failed the test meant for it: 22 of the api and core in a scratch copy of the workspace with a
target directory of its own (new tabs, a reset or a restored tab ignoring `zoom`, no range check or
merge of `zoom`, keywords ignored or a template without `{}` taking a query, `localhost` or any
template accepted as a keyword, the core passing no keywords, `page.open-in` ignoring its engine or
the address loading, typing leaving a view chosen, the page's own navigation unchoosing it, engine
settings unchecked against the engine, any user agent, no notice for an engine table the build
lacks, no hint for the old `command`, no restart notice, `~/` not expanded, `[session] restore`
ignored, upper case in `page.open-in`'s engine), and 7 of `sig`'s in place under one hold of the
machine's lock, the files checked byte for byte afterwards (runtimes started without the launch
settings, the scratch directory readable by others or never deleted, an ephemeral Wasm engine
caching modules or keeping its store in the data directory, the download folder not made or
ignored).

Open: CLAUDE.md's command list and the README's command table need `page.open-in <engine> [url]`,
and `extension-api.md` doesn't record the implementation (not this lane's files); a Wasm app's own
downloads (`api_download_data`, `api_download_url`, `api_canvas_print_pdf`) still write to the
desktop's download folder themselves, not through the download service, so `[downloads]
directory` doesn't apply to them (M6 moves them to the service); `chosen` isn't kept by a record,
so a view restored from history is unchosen, and F5 on a failed `page.open-in` tries the address
again with routing; with `storage = "ephemeral"` a Wasm app's store is on disk under
`$XDG_RUNTIME_DIR` while `sig` runs, and stays there if `sig` is killed (a tmpfs, emptied at
logout); WPE's settings (`user-agent`, `storage`) are the WPE integration's; nothing has run on
River. *Since ("Final verification and documentation"): the command lists are done, and WPE's settings are (decision 78).*

### Extension API — host rules, and links that follow the routing (step 13)

[`extension-api.md`](extension-api.md), part 3, step 13: `[routing.<engine>] hosts` and the
hand-off of the navigations a page starts (`NavigationRequested`, `AnswerNavigation`), in
sighurt-api, the core and the Servo adapter, as one change. The WPE adapter's half is the WPE
integration's (below). Decision 77. Everything below ran on this desktop (RTX 3070, headless sway
1.12 with GLES2) on 2 October 2026 with the working tree of that moment; scratchpad runs
`step13/…`.

- [x] Host rules: `[routing.<engine>] hosts`, a host name or IP address, or `*.` and a host name
  (every host under it, at any depth, not the name itself), lower-cased and IDNA-normalized by the
  `url` crate as it normalizes a URL's host; a scheme, port, path, user or a `*` anywhere else is
  a problem, and a pattern belongs to one engine. Rule 6 of the router, after an origin's rule:
  an exact host beats any wildcard, a longer wildcard a shorter one. Merged field by field like
  the other routing fields. *config `host_rules_are_host_names_or_wildcards_of_one_engine`
  (normalized forms, `Bücher.de` as `xn--bcher-kva.de`, `[0:0::1]` as `[::1]`; 13 refused forms;
  `*.Example.com` and `*.example.COM` of two engines are one pattern claimed twice; the merge);
  router `host_rules_send_hosts_to_their_engines_the_most_specific_first` (19 URLs: exact versus
  wildcard versus a longer wildcard, any depth, not the bare domain, ports, IP addresses, IDNA, no
  `file:`, an origin's rule first; an explicit choice wins; a disabled engine is an error);
  `the_documented_examples_are_valid` reads the default file's `[routing.wpe]` example.*
- [x] The contract: `EngineEvent::NavigationRequested { view, document, request, url }` and
  `EngineCommand::AnswerNavigation { request, allow }` (an additive api change; their
  documentation is the contract an engine implements). The demo and Wasm engines never ask: one
  match arm each. `sig` carries the answer like any engine command.
- [x] The core's rule (`state::navigation_requested`): denied for a document its tab doesn't show,
  and for what no page may open (`sig:`, `file:` from a web page, with the notice `OpenRequested`
  gives); allowed for a chosen view; denied and opened in a new view as routing says when routing
  gives the URL to another engine that can open views now (in the build, enabled, working) and
  the user clicked or pressed a key in the page within 5 s, which that uses up; allowed
  otherwise. *`tests/browser.rs`: `a_clicked_link_to_a_host_another_engine_claims_opens_there`
  (4.9 s after a click; the new view replaces the page once it commits; back returns to the kept
  page; the click is used up; Enter in the page counts),
  `what_a_page_does_without_a_click_or_key_stays_in_its_engine` (none, one 5 s old; a link the
  page's own engine opens leaves the click for the next),
  `a_chosen_views_links_stay_in_its_engine_until_an_address_is_typed`,
  `a_link_to_a_host_no_rule_claims_returns_to_the_default_engine`,
  `only_the_page_a_tab_shows_may_navigate` (a replaced document, a page kept in the history; a
  background tab's page may), `links_routing_cant_place_stay_and_what_pages_may_not_open_is_denied`
  (a disabled engine, one the build lacks, `javascript:`, `blob:`, `data:`, a URL over 2 MiB
  stay; `sig:` and `file:` are denied with a notice; none uses the click up). The helper every one
  of these 25 requests goes through asserts exactly one `AnswerNavigation` for it; `every_event`
  gains `NavigationRequested`, so a closed or replaced view's late request gets nothing at all
  (`a_closed_tab_ignores_late_events`, `a_replaced_view_is_forgotten`).*
- [x] Servo's half: every navigation it would load itself is held (`delegate::PageNavigation`,
  which denies when dropped unanswered, where Servo's `NavigationRequest` allows) and reported
  for the current document; at most 16 per view, beyond them, or without a committed document, it
  goes ahead at once. A new document, a crash, closing the view (before its WebView goes) and
  shutdown (with notes not yet taken in) deny what is held. Servo 0.5 carries out the browser's
  reload as the page's navigation to its own address (`Location::reload`, through the
  constellation's `schedule_navigation`); the adapter lets that one go ahead without asking.
  `ServoDiagnostics::asked` counts what is held. *`tests/engine.rs`
  `the_page_asks_before_it_navigates` (the test loop answers itself): a click through the
  adapter's input on a page's link asks, for the link's document, and nothing is fetched before
  the answer; allowed, it commits with the page's own id (`Push`); a reload commits without
  asking; denied, the target is never fetched and the page stays; a new document denies what the
  old one held (`asked` 0) and a late answer does nothing; of 17 frames navigating themselves 16
  are held and the 17th goes ahead (title "landed 1"), then allowing the 16 gives "landed 17";
  closing the view while it holds one: the target is never fetched and nothing follows
  `ViewClosed`. `tests/headless.sh`: the three binaries pass (run `servo-4`).*
- [x] End to end: `engines.sh` `links` (16 checks, run `e1`): in a Servo page on
  `http://127.0.0.1:<port>`, a click on a link to `/guests/gradient-demo.wasm`, on the origin
  `[routing.wasm] origins` names, shows the app in the Wasm engine as a segment after the page
  (diagnostics: tab 1's view on `wasm`), and back shows the Servo page, not loaded again; a click
  on a link to `http://localhost:<port>/guests/hello-sighurt.wasm` with `[routing.wasm] hosts =
  ["localhost"]` opens it in Wasm too; a page that sends itself to that host 0.5 s after it loads
  stays in Servo; after `:page.open-in servo`, a click on a link to that host stays in Servo.
  Servo held each of the five navigations 0.08–0.20 ms before the core's answer
  (`servo-timing navigation-answered`): `sig` hands a pump's events to the core and carries out
  its answer in the same `pump_engines` call.
  Screenshots `links/01`–`03` looked at.*

Tests: `cargo test -p sighurt-api` 31 + 1, `-p sighurt-core` 55 + 71, `-p sighurt-browser` 33
with `engine-demo,engine-wasm,keymap-modal` and 34 with its default features and `keymap-modal`;
the Servo adapter's three compositor tests (run `servo-4`); clippy `-D warnings` on all targets
of api, core, the demo and Wasm engines, the Servo adapter and `sig` with no engine, with
`engine-demo,engine-wasm,keymap-modal` and with its default features and `keymap-modal`;
rustfmt. `headless.sh` 74 of 74 (run `h1`) and
`engines.sh` 156 of 156 (servo 63, wasm 29, cross 33, settings 15, links 16; run `e1`). Sixteen
guarantees of the core broken on purpose in a scratch copy of api and core with a target directory
of its own, one at a time, each failed the test meant for it (`core-breaks2.log`): a hand-off
without a click, a click not used up, a chosen view handed off, any document of the view asking,
no refusal of `sig:` and `file:`, an engine that can't open views taking the link, an answer
given twice, a denial without the new view, a wildcard matching its own domain, an exact host not
beating a wildcard, hosts before origins, `*` anywhere, a host claimed twice, hosts not merged, a
wildcard of an IP address, patterns not normalized. Six of the Servo adapter's, broken in place
under one hold of the machine's lock and each file checked byte for byte afterwards, each failed
`tests/engine.rs` (`servo-breaks.log`): the page navigating without asking, a denied navigation
going ahead, a held navigation allowed when dropped (Servo's own default), a new document keeping
what the old one held, no limit of 16, the browser's reload asking.

Open: **the WPE adapter's half** (the WPE integration's): its `command` needs an
`AnswerNavigation` arm to compile (until it reports any, `EngineCommand::AnswerNavigation { .. }
=> {}`); then, in `decide-policy`, a `NAVIGATION_ACTION` for the main frame that WebKit would load
itself and that the browser didn't start is held (`g_object_ref` on the decision) and reported
for the committed document, answered with `webkit_policy_decision_use` or `_ignore`, ignored when
dropped (a new document, close, shutdown), at most 16 per view. Servo 0.5 doesn't say which frame
a navigation is from, so a click on a link inside a frame that goes elsewhere moves the whole tab
(bounded by the click). A hand-off carries only the URL: a form's POST data and the referrer stay
behind. CLAUDE.md's engine contract (`OpenRequested` paragraph) and the README don't mention the
hand-off, and `extension-api.md` doesn't record the implementation (not this lane's files).
Nothing has run on River. *Since: the WPE adapter's half is done (decision 78); CLAUDE.md and the
README describe the hand-off ("Final verification and documentation").*

### Final verification and documentation

The wave's last pass: everything built and run together, a configuration showcase, a live run on
River, and the documents brought to the actual state. Decisions 80 and 81. Everything ran on this
desktop (RTX 3070, driver 595.99.02) on 2 October 2026, with the working tree after every track of
the wave; scratchpad runs `final/…`. `sig` is a dev build (dependencies optimized, Sighurt's own
crates not), built with its default features (Servo, Wasm, WPE WebKit) and `keymap-modal,
chrome-line`.

- [x] End to end, every suite whole. *`sighurt-browser/tests/headless.sh` (demo engine, pixman): 74
  of 74 (main 29, config 9, close 4, disconnect 3, modal 13, settings 16). `engines.sh` (GLES2): 250
  of 250 (servo 63, wasm 29, cross 33, settings 17, links 16, wpe 59, showcase 33).
  `sighurt-ui/tests/headless.sh`: 35 of 35 (line 11, overlay 12, left 8, font 4).
  `sighurt-wayland/tests/headless.sh`: 17 protocol tests. `sighurt-engine-wasm/tests/headless.sh`:
  the lease test, raf-demo (358 frames) and gradient-demo (4) through a resize and a rescale, 2
  buffers, no retiring generation. `sighurt-engine-servo/tests/headless.sh` (E1): `engine.rs`,
  `crash.rs` and `unavailable_context.rs` pass. `sighurt-engine-wpe/tests/headless.sh` (GLES2):
  passes. `window-checks.sh`: Servo's 21 of 21, WPE's 60 of 60. `wpe-coexist`'s
  `coexist-checks.sh`: 14 of 14. `experiments/m1-mixed/headless-checks.sh`: 15 of 17 (below).*
- [x] Unit tests. *`cargo test --workspace` without Servo, WPE and `sig` (api 31 + 1, core 55 + 71,
  wayland 48 (+ 17 ignored, run above), ui 36 + 10 + 26 + 13 + 1, the line chrome 7, the modal
  keymap 13, demo 3, Wasm 141 + 30 + 5, SDK 16, `fullstack-notes`' server 8): 515 passed, 26
  ignored (the compositor tests above, two measurements and the SDK's doc examples). `-p sighurt-engine-servo
  --lib` 28, `-p sighurt-engine-wpe --lib` 14. `-p sighurt-browser`: 31 with `engine-demo`, 32 with
  `engine-wpe`, 33 with `engine-demo,engine-wasm,keymap-modal,chrome-line`, 35 with its default
  features, 35 with all features.*
- [x] Clippy `-D warnings` on all targets. *The workspace without Servo, `sig` and the experiments
  that link Servo (WPE's adapter included); `sighurt-engine-servo`, `m0-coexist`, `m1-mixed` and
  `wpe-coexist`; `sig` with no feature, with each engine alone, with `engine-servo,engine-wasm`,
  with `engine-demo,engine-wasm,keymap-modal,chrome-line` (CI's set), with
  `engine-servo,engine-wasm,engine-demo,keymap-modal,chrome-line` (`servo.yml`'s), with its default
  features and with all features. The SDK and the example guests build for `wasm32`.*
- [ ] rustfmt. *`cargo fmt --all --check` fails on one file, `experiments/wpe-coexist/src/main.rs`
  (`use sighurt_engine_wpe::…` out of order; the WPE track's file, not changed here); every other
  file is formatted. Since ("Review fixes"): formatted, and `cargo fmt --all --check` passes.*
- [x] A configuration showcase, `engines.sh` `showcase` (33 checks, screenshots
  `showcase/01`–`08` looked at). With `[input] keymap = "modal"`, `[chrome.standard] tabs =
  "left"`, `[ui] font-size = 16`, `[routing.wpe] hosts = ["localhost"]` and a `[keywords]`
  template, and no `[keys]`: the file is valid (no notice); a page on localhost opens in WebKit and
  one on 127.0.0.1 in Servo; the tab list is a 251 × 727 surface beside a 1029 × 727 page under a
  50 px toolbar and above a 23 px strip (16 px: 220, 44 and 20 times 16 / 14); `g t` and `g T`
  switch tabs; a click on WebKit's field puts the keymap in insert mode ("INSERT" in the address
  field) and "åäö" reaches the field, Escape returns to normal mode and a `z` is swallowed; `o` and
  "t åäö" open the keyword's template in Servo; a typed localhost address opens in WPE; `:` with
  "tab.select 2" runs; `b` (`chrome.toggle-tabs`) hides and shows the list, the page taking its
  room. Saved while `sig` runs, a new binding (`n`, `tab.new`) works at once where it did nothing
  before, and a new `tab` color fills the active row (0 pixels of #7c3aed before, 8 478 after); a
  new `[ui] chrome = "line"` gets a notice and the standard chrome stays. Started again with the
  restored tabs: the line chrome alone (1280 × 32 at 16 px), the page 1280 × 768, the mode in the
  line, `g T`, a typed localhost address in WPE and `:tab.select 1` through it.
- [x] **R2**, live on the user's River 0.4.8 (gharial) desktop, RTX 3070: three runs of `sig` of
  about 7 s each, Servo's, WPE's and the Wasm engine's page in the shown tab and the other two in
  background tabs, its own configuration, profile and D-Bus session, no input, no screenshot;
  SIGTERM, exit 0 each. *Renderers: `engine=servo mode=hardware gl="NVIDIA GeForce RTX
  3070/PCIe/SSE2"`, `engine=wpe mode=hardware gl="WebKit, DMA-BUF on /dev/dri/renderD128
  (nvidia)"`, `engine=wasm mode=cpu`. Copies and readbacks: `page_readbacks` 0, `readback_bytes` 0,
  Servo's GL reads 0 (audited), WebKit's copies 0, every frame line `readback_bytes=0` (3, 2 and 1
  frames at 1542 × 1304, scale 1). Idle, 3.3 s after each page settled: 1 wakeup and 1 iteration
  (the report's own), 0 pumps, 0 frames, 0 chrome paints, in all three runs. First frame after
  navigating: Servo 394 ms, WPE 362 ms, Wasm 195 ms. The chrome presented (wp_presentation: 7, 6
  and 4 frames of the toolbar). The host found every protocol of its list (viewporter, fractional
  scale, single-pixel buffer, text input, clipboard, primary selection, cursor shape, presentation
  time, decorations).*
- [x] Documents. *README (what `sig` is, building with and without WPE, the features, the
  configuration reference, routing and links, the command table with `page.open-in`,
  `page.send-key` and `chrome.<action>`, keys and the modal keymap, the chromes, writing a keymap or
  a chrome), DOCS (the in-process Wasm engine, routing for apps, limits), SECURITY (in-process
  engines are no sandbox; what pages get; WebKit's own process sandbox), CONTRIBUTING (checks with
  and without Servo and WPE, the end-to-end scripts, adding an engine), ROADMAP, CLAUDE.md (WPE,
  keymaps and chromes, commands, the hand-off, louise-pc's Rust, the pre-commit commands), the
  built-in file's comments (the modal keymap, the line chrome, file locations), `ci.yml`,
  `servo.yml`, and `release.yml` removed (decision 81). Checked: the README's four configuration
  examples and DOCS's `[routing.wasm]` example, each started in `sig` in headless sway, are valid
  (no notice, no problem in the log); the README's keymap example, built in a crate of its own
  against `sighurt-api`, passes clippy and a test (Ctrl+N runs `tab.next`, a bad command and a
  missing key are its kind's problems); `RUST_LOG=sighurt::wasm::console=debug` shows
  hello-sighurt's console line as DOCS says.*

Found, not fixed (other tracks' files): `experiments/m1-mixed/headless-checks.sh` fails 2 of 17
(scratchpad `final/comp/m1/m1.log`): the key held across the blur goes up as "Unidentified", where
the R1–R4 runs (on louise-pc's own sway, before decision 79 pinned it) saw its own value. Not
investigated: the experiment, M1's frozen proof and not `sig`, translates a release from its own
keysym (`page.rs`). With `[engines.servo] storage = "ephemeral"`, Servo logs "Failed to initialize
ClientStorage engine … unable to open database file" in a temporary directory (`engines.sh`
`settings` and the README's example), so its client storage (IndexedDB and the like) is likely
unavailable in that mode: for the Servo track. Wasm console lines appear twice in the log.

Open: `cargo fmt` on `wpe-coexist`; `sighurt-wayland/tests/headless.sh`,
`sighurt-engine-servo/tests/window-checks.sh` and `experiments/m1-mixed/live-check.sh` still take
wl-clipboard (and lswt, grim) from `<nixpkgs>`; `extension-api.md` still calls itself a proposal
with nothing implemented; `shell.nix`'s header still describes GPUI and `sighurt-ui`'s `sig`, and
NOTICE doesn't mention WPE WebKit; `sighurt-engine-servo/README.md`'s remote build command needs
louise-pc's Rust (CLAUDE.md has the working one); nothing has run on louise-pc this pass; the
River run had no input, resize or scale change. *Since ("Review fixes"): `wpe-coexist` is
formatted, `extension-api.md` records the implementation, `shell.nix`'s header describes it and
it brings the pinned Rust, so the Servo README's remote command works as written.*

### Review fixes: the wave's three reviews applied

The correctness, security and performance reviews of this wave gave 15 findings; each was
checked against the code and the plan before it was acted on, and each fix below has its test or
measurement. Decisions 82–86. Everything ran on this desktop (RTX 3070, headless sway 1.12 from
the pin, GLES2 unless named) on 2 October 2026 with the working tree after the fixes; scratchpad
runs `runs/…`, `cache/…`, `idle/…` and `bench/…`. louise-pc didn't answer over SSH during this
pass, so nothing ran there.

- [x] **rustfmt**: `experiments/wpe-coexist/src/main.rs` formatted. *`cargo fmt --all --check`
  exits 0.*
- [x] **A tab's error on a `sig:` page is shown** (`App::status` hid it unless an engine view
  showed). *`headless.sh` `settings`: `:page.open-in demo` on `sig://home` puts "sig: pages are
  Sighurt's own and open in no engine" in the status strip (diagnostics `status == "error"`;
  screenshot `settings/02-open-in-on-home` looked at); with the old filter put back the check
  fails (`[3, null, true]`).*
- [x] **Routing rules of an engine the build lacks are inert; `[engines] default` must be in the
  build** (decision 82 (3)). *config `an_engine_the_build_lacks_opens_nothing` (the rules are
  checked, conflicts too, and left out; `default = "wpe"` is one problem naming the build's
  engines); `tests/browser.rs` `an_engine_the_build_lacks_takes_neither_typed_addresses_nor_links`
  (a command-line URL, a typed address and a clicked link on a host `[routing.wpe]` claims open
  in Servo with no error; `page.open-in wpe` says the engine isn't in the build).*
- [x] **The toolchain is pinned** (decision 86): `shell.nix` brings the pin's `rustc`, `cargo`,
  `clippy` and `rustfmt` 1.98.1, the desktop's own store paths, and the `PATH` workarounds are
  gone (CLAUDE.md; `bench/rewrite/build.sh` keeps one for revisions whose `shell.nix` predates
  it). *The shell's environment before and after differs only in `PATH`, `nativeBuildInputs`,
  `NIXPKGS_CMAKE_PREFIX_PATH` and what follows from the shell's own store path (`out`, the
  random seed in `NIX_CFLAGS_COMPILE`, the rpath in `NIX_LDFLAGS`); `cargo build -v -p
  sighurt-browser` (default features, Servo) in the new shell: 937 units `Fresh`, only the 9
  Sighurt crates whose sources changed compiled. Not run on louise-pc (unreachable).*
- [x] **extension-api.md describes what was built**: status "implemented", §1.4, §2.2, §2.5 and
  §2.6 brought in line with the code, and a changelog entry for every departure (decisions 67,
  68, 74–77 and 82). M4's stale open item (a way to hand over links, done by step 13) removed.
- [x] **A Wasm guest's downloads go through the browser** (decision 83): `api_download_data`,
  `api_download_url` and `api_canvas_print_pdf` queue `Service::Download` requests (at most 4 or
  64 MiB waiting, none from a worker) that the view hands to the core, which throttles them, and
  `sig` saves them in `[downloads] directory` under a cleaned name. The engine writes no file
  and starts no thread. *`runtime::downloads_are_the_browsers_to_make` (a guest saving to
  `/tmp/…`, `../escape.txt`, a URL ending in `..%2F.zshenv` and a PDF: four requests for the
  document with the names as given, a fifth refused, no file written); `engines.sh` `wasm`: a
  guest saving "hello" as `/tmp/sighurt-e2e-escape.txt` gets `sighurt-e2e-escape.txt` in the
  run's download folder and nothing in `/tmp`. Broken on purpose: no request handed over, no
  queue bound; each failed the test.*
- [x] **The download folder is never the home folder, and names are cleaned** (decision 83):
  `~/Downloads` when the desktop names no folder; `sanitize` drops Unicode format characters
  (bidi, zero-width, tags) and trims dots and whitespace from both ends. *`services::tests::
  names_are_never_dot_files_or_hide_characters` (`.zshenv`, `a/../.profile`, an absolute path,
  `..`, a right-to-left override, zero-width characters, a tag character, `..%2F.zshenv` from a
  URL), `downloads_go_to_the_configured_folder_made_when_first_needed` (not the home folder);
  each broken on purpose failed its test. Not done: activation for page downloads, which would
  refuse a download the user typed the address of (that load has no page activation); each
  download already shows its own status line ("Saved …").*
- [x] **WPE leaves a page that asks to stay** (decision 84). *`tests/engine.rs`: on a page whose
  `beforeunload` asks to stay, after a click in it, the browser's `Navigate` commits; with the
  handler made to fall through to WebKit's default, the test fails at that assertion.*
- [x] **A page can't cancel or replace the user's switch to another engine** (decision 82 (2)).
  *`tests/browser.rs` `a_page_cannot_cancel_or_replace_the_users_switch`: while the user's typed
  address loads in another engine, the old page's `OpenRequested(CurrentView)` (the review's case
  A) and its request for a link the user had clicked (case B, denied) close and open nothing,
  and the user's page is shown when it commits; without the guard the test fails. Left as it
  was: a page's `OpenRequested(CurrentView)` that routing can't place, with no switch pending,
  sets the tab's error, which the status strip shows over the page the tab keeps.*
- [x] **Only the link the user pressed moves the tab** (decision 82 (1)). *`tests/browser.rs`
  `only_the_link_the_user_clicked_leaves_the_engine` (a click on another link or on no link, and
  a key press, let no frame or script take the tab elsewhere); the hand-off tests now click a
  link (`click_link`), and the same address written differently (`HTTPS://X.Apps.Test:443/`)
  hands off. Broken on purpose (no URL match; a key press keeping the link; a fixed link recorded
  at every press): each failed a test. `engines.sh` `links` and `wpe` pass with real clicks over
  real links in Servo and WebKit (the pointer rests 0.3 s before the press, so the status text is
  the link's).*
- [x] **No WebKit web process outlives the last WPE page** (decision 84). *`wpe-window` over
  HTTP: before, a 99 MiB web process stayed 20 s after both views closed (WebKit's process cache;
  setting the cache model on the default context changed nothing, since the cache is sized when
  a context is made); with a context of the views' own and the document-browser model, each web
  process ended within about a second of its view; after a cross-site navigation WebKit also
  kept a 65 MiB prewarmed process, which ends with the context, now made with the first view and
  ended with the last (`cache/nav2`: none left). `engines.sh` `wpe`: after every WPE tab is
  closed, 0 web processes are left; the network process (31 MiB) stays with the runtime.*
- [x] **Retained views by cost** (decision 85): a hidden view of an engine with a process per
  view (`EngineCapabilities::process_per_view`, WPE) counts as both of the tab's retained views.
  *`tests/browser.rs` `a_view_with_a_process_of_its_own_is_kept_alone` (Servo, WPE, Servo: the
  first Servo view becomes a record, back shows WebKit's page at once and back again loads the
  record); broken on purpose, it fails. `engines.sh` `wpe`: in a tab of Servo, Wasm and WPE
  pages, a link from WebKit to a Servo page leaves 2 live views (the WPE page's and the new one),
  back shows the kept WPE page without loading it again. The review's `cross-retain` scenario
  keeps 2 live views instead of 3; by its own figures the view saved is about 28 MiB (453.7 −
  248.2 − 177.1), while the hidden web process (177 MiB) stays for an instant back.*
- [x] **WebKit isn't linked** (decision 84): the engine opens `libWPEWebKit-2.0.so.1` by path
  when its runtime first starts. *`sig` (default features) needs 21 libraries and maps 110 at
  start, where the review counted 185; a build without the engine: 18 and 104. `LD_DEBUG=
  statistics sig --version`: 27 461 relocations and 4.1–4.7 M cycles in the loader, 25 135 and
  3.7–3.8 M without the engine (the review: 81 999 and 15–16 M). `bench/run` on this desktop,
  dev builds of today's `sig` with and without the engine (both with the modal keymap and the line
  chrome), interleaved, 5 rounds after a warm-up, workloads `article`, `home` and `many-tabs`
  (`bench/results/sighurt/*/20261002-190653`): launch to page on screen 0.152 against 0.153 s
  (article) and memory 197 against 198 MiB PSS (article), 408 against 409 (eight tabs), all noise;
  `home` 74.9 against 75.8 MiB (+0.9 MiB, p = 0.008, q = 0.34: GLib's libraries). The review
  measured WebKit's linked libraries at 29.8 MiB PSS of such a session. So M7's figures for
  3c510fe, which had no WPE, stand for today's default build to about a MiB; release builds on
  louise-pc were not re-measured (it didn't answer).*
- [x] **Idle measured across the process tree** (`probe.py switches`). *`engines.sh` `wpe`: an
  idle shown WPE page, 4.7 context switches a second over `sig` and all its descendants (≤ 10
  checked; two runs); a hidden tab that animated, 145.6 and 149.4 a second, 131.2 and 121.8 of
  them one `SkiaGPUWorker` thread of its web process (≤ 300 checked, so a hidden page that
  rendered would fail). The source,
  looked for in `wpe-window`: one thread of the hidden page's web process (there WebKit's
  compositor thread) waking about 120 times a second from `poll` with a timeout, with almost no
  CPU (`perf`: about 13 µs sampled in 3 s); WebKit's own (finishing the adapter's pending frame
  at hide changed nothing), so not fixed. The WPE M1 and "In `sig`" idle claims now say they
  count the owner loop only.*
- [x] **The GLib watch thread** (decision 84): a new set wakes a thread parked on the condition
  variable by the notification alone, and the interrupt is drained only when it fired. *Animated
  WebGL page in `wpe-window`, 3 × 4 s each: the watch thread's reads 235 → 5–37 a second and the
  owner's writes 413 → 292–302 (the interrupt writes gone); context switches unchanged (watch
  thread 197–241 before, 196–236 after): an interrupted `poll` that returns at once doesn't
  block, so the review's premise (extra context switches) didn't hold; the syscalls did.
  `glib_loop::tests` passes.*

Tests: `cargo test --workspace` without Servo, WPE and `sig`: 521 passed, 26 ignored (core 56 +
75, the Wasm runtime 31); `-p sighurt-engine-servo -p sighurt-engine-wpe --lib` 28 + 14; `-p
sighurt-browser` 34 with `engine-demo,engine-wasm,keymap-modal,chrome-line`, 36 with all
features. Clippy `-D warnings` on all targets: the workspace without Servo and WPE; `sig` with
CI's set; `sighurt-engine-servo`, `sighurt-engine-wpe`, `sighurt-browser`, `m0-coexist`,
`m1-mixed` and `wpe-coexist`; `sig` with all features, none, each engine alone, `engine-servo,
engine-wasm` and `servo.yml`'s set. rustfmt. End to end: `sighurt-browser/tests/headless.sh` 75 of 75 (main 29, config 9, close 4,
disconnect 3, modal 13, settings 17; run `runs/headless`); `engines.sh` 255 of 255 (servo 63, wasm
30, cross 33, settings 17, links 16, wpe 63, showcase 33; run `runs/engines-final`, screenshots
`settings/02-open-in-on-home` of the first and `wpe/06-from-servo-to-wpe` looked at); the WPE
adapter's `tests/headless.sh` (GLES2) passes, and its `window-checks.sh` passes all 60 checks with
GLES2, with GLES2 and `--shm`, and with pixman; `wpe-coexist`'s `coexist-checks.sh` 14 of 14 (no
WebKit symbol binds into the executable, every engine presents, the traps). Fourteen guarantees
broken on purpose, one at a time, each failed the test meant for it (`breaks/`): the clicked-link
match, links recorded at key presses, the link of the press replaced by a fixed one, the switch
guard, the retention cost, inert rules, the default-engine check, the status strip's error, the
beforeunload answer, sanitize's trimming and format characters, the home-folder fallback, the
Wasm view handing over downloads and its queue bound; the redundant clearing of the link after a
hand-off was the one that failed nothing, and was removed.


### Terminal frontend (TUI.md, decisions 89–92)

The phases of [TUI.md](TUI.md) §8, each passing only with the evidence named.

- [x] **Phase 0: the risks.** Servo 0.5 renders offscreen with no display server on NVIDIA,
  WPE WebKit renders to shared memory with no compositor, and the terminal I/O prototype passes
  under a pty (TUI.md §9; `experiments/tui-servo`, `wpe-cpu`, `tty-io` and their RESULTS.md).
- [x] **Phase 1: the split.** `sig` is `sighurt-runtime`, `sighurt-gui` and a thin `main` with no
  behaviour change; the runtime owns shutdown (§20, decision 54 behind
  `Frontend::before_forced_exit`), presenting with its diagnostics, and the engine descriptors
  (b04ebf4, 8e8d576; an independent review found the diagnostics, effect order and shutdown
  order unchanged; engines.sh 271/271 on louise-pc, headless.sh 75/75, sighurt-ui's headless.sh
  35/35, clippy clean with no features and with all).
- [x] **Phase 2 (reordered, decision 97): `sig --tui` in graphics mode with Servo, Wasm and the
  demo engine** (07f7e36): `sighurt-browser/tests/tui.rs`'s two end-to-end tests of `sig --tui`
  in a pty (image sized to the page rows, address line, resize, quit and SIGTERM restoring the
  terminal, ≤ fps frames), sighurt-tui's 36 unit and 13 pty tests, and example.com through Servo
  decoded from the kitty stream on the RTX 3070 with no display server.
- [ ] **Phase 3: WPE's CPU presenter** (Servo's is done: 79be7f7), text mode and `--dump`.
  Sixel is done (decision 110: sighurt-browser's tui.rs `sixel_is_sent_when_the_terminal_has_sixel_and_no_kitty_graphics`,
  sixel.rs's unit tests, a private tmux 3.7 server).
- [x] **Phase 4: semantics** in Servo and WPE; text mode and `--dump` with real pages. WPE:
  decision 104's corpus (`bench/compat/results/2026-10-21-dump-wpe-frames`, 38/40 OK). Servo:
  decision 109 (`engines/sighurt-engine-servo/tests/semantic.rs`;
  `bench/compat/results/2026-10-23-dump-servo` and `-budget2000`).
- [ ] **Phase 5:** the Wasm engine in the terminal, mouse, the stdin pager, the documents.

## Decisions log

Newest last. Each entry says what was decided and why.

1. **No IPC: engines are compiled into `sig` and run in its process** (§18's initial decision).
   Cargo features on `sighurt-browser` select them: `engine-servo`, `engine-wasm`,
   `engine-demo`. The `default = [...]` line of `sighurt-browser/Cargo.toml` is the one small
   place that decides which engines a default build compiles and links. *Why:* it removes the
   control-transport machinery and makes native presentation into a host-owned subsurface
   possible; §18 records the cost (shared address space and fate, no sandbox claim).
2. **GPUI is gone. The chrome is drawn on the CPU (cosmic-text + tiny-skia) into Wayland SHM
   subsurfaces, and Sighurt is Wayland-only.** *Why:* §1 and §13: a small chrome needs no GPU
   renderer of its own, and the page no longer passes through a UI toolkit's renderer.
3. **Servo stays pinned at 0.5, with surfman 0.13.** *Why:* its build is cached in `target/`, and
   `servo-paint-api` 0.5.0 already has `WindowRenderingContext::new(DisplayHandle,
   WindowHandle, size)` and `new_with_refresh_driver`, which is the presentation path M1 needs
   (§14: pin one version and code against its sources, not the 0.6 documentation).
4. **One dependency graph.** Without GPUI, Servo 0.5, Wasmtime 36 and the Wayland/text stack
   (wayland-client 0.31 with the `system` backend, wayland-protocols 0.32,
   smithay-client-toolkit 0.20, calloop 0.14, cosmic-text 0.14, tiny-skia 0.11,
   raw-window-handle 0.6) resolve together. surfman and wayland-client 0.31 share wayland-sys
   0.31, so there is one libwayland. Only the Wasm engine's `screenshots` dependency pulls in
   wayland 0.30. The shared versions are pinned in the root `[workspace.dependencies]`. So far
   only Servo and Wasmtime are in `Cargo.lock`; the Wayland and text crates enter it when
   `sighurt-wayland` and `sighurt-ui` first depend on them.
5. **The root `Cargo.lock` was seeded from the Servo engine's lockfile**, and Cargo resolved the
   rest. *Why:* Servo and all of its dependencies keep exactly the versions already compiled
   (checked: every registry entry of the seed, including `mozjs_sys`, `servo` and `surfman`, is
   unchanged). Servo and the Wasm engine resolve together without `links` conflicts; they have
   not been compiled or run together yet (that is M0). The Wasm engine's dependencies were
   re-resolved in the process (for example Wasmtime 36.0.8 became 36.0.16); it has not been
   rebuilt since.
6. **Dependencies are optimized in dev builds** (`[profile.dev.package."*"] opt-level = 3`,
   `debug = false`). *Why:* Servo is unusable unoptimized, linking Servo with debug info is slow,
   and these are the settings the cached Servo artifacts were built with.
7. **`rust-version = "1.95"` and resolver 3.** *Why:* louise-pc, where Servo builds, has Rust
   1.95; resolver 3 makes Cargo choose dependency versions that support it.
8. **The pre-rewrite code is kept at git tag `gpui-baseline`**, not in the tree. The old GPUI
   crates were deleted; `sighurt-engine-servo` became a library in the root workspace.
   `sighurt-ipc` and the `sig-wasm` process stay until the Wasm engine is converted.
9. **Ids are opaque, never reused, and each kind has one process-wide counter.** `ViewId::next()`
   (and the same for every kind in `sighurt_api::ids`) is the only way to make an id, so a
   `NavigationId` an adapter allocates for a navigation its page started itself can never equal
   one the core allocated, and the same holds for `DocumentGeneration` and `RequestId`.
   *Why:* §6 requires that a late event never matches a newer object. The first version had
   shareable `IdSource`s, where uniqueness depended on the executable creating exactly one per
   kind; a second `IdSource::new()` (or a `Default` in a runtime's state) restarted at 1 and
   collided silently. A static counter makes it structural and needs no plumbing.
10. **`sighurt-ui` depends on `sighurt-api` only**, not on `sighurt-wayland` (§5 allows both).
    *Why:* it paints into buffer memory the host lends it, so it needs no Wayland types and its
    layout, editing and painting stay testable without a compositor.
11. **`EngineCommand` has no `Close`**: closing is `EngineRuntime::close_view`, which the §7
    trait already has. **Pages ask to open URLs with `OpenRequested { view, document, url,
    disposition }`**, where the disposition is `CurrentView` or `NewView`. This is the old
    protocol's `FromEngine::Open { url, new_tab }`, which had both: the old core routed
    `new_tab: false` like any load, possibly switching engines, and refused `sig:` targets
    (`gpui-baseline:sighurt-core/src/navigable.rs`). The Wasm engine needs it for guest
    `navigate` calls and link clicks, and Servo for navigations it shouldn't perform itself.
    A new view gets no `window.opener` link, as before; adding one is an API extension for when
    M4 shows it is needed.
12. **Engine contract rules** (`sighurt_api::engine`, "Event delivery"): events reach the owner
    only through `pump`, and the owner pumps every runtime it called in that iteration; events
    for one view keep their order; a pump does a bounded slice of work and keeps only the
    latest replaceable event (title, status, cursor, loading, history, text input, frame ready)
    per view; a view accepts commands as soon as `open_view` returns `Ok`, and `ViewReady`
    means it can present; `ViewFailed` leaves a reloadable view, `ViewFailed` + `ViewClosed` a
    finished one; a commit supersedes earlier pending navigations; `EngineRuntime::shutdown`
    closes everything in order before the host is released. *Why:* §7, §16, §19 and §20
    require these, and every adapter and the app loop must agree on them; Servo 0.5 shuts down
    only in `Drop for ServoInner`, and `WebView::load` returns no navigation id.
13. **An empty metrics rectangle means "no room", not "hidden"**: visibility is only
    `ViewOptions::visible` / `SetVisibility`, and a hidden view keeps the page area's metrics.
    `Metrics::is_hidden` became `is_empty`. *Why:* Servo 0.5's `WindowRenderingContext::new`
    fails for a 0 size, so a background tab with empty metrics couldn't open, and resizing a
    live WebView on every tab switch would reflow its page.
14. **Input carries what engines need without per-adapter tables**: `key` has W3C semantics
    (the press that completes a dead key is `Character("ä")`), `text` never holds control
    characters and is `None` while Control or Logo is held; `KeyCode::w3c_code()` and
    `location()` give the W3C code ("KeyA") once, for key bindings, Servo (`Code`, `Location`)
    and the Wasm engine; pointer motion, buttons and scrolling carry the seat's modifiers;
    `SetFocus(false)` makes the engine release held keys; `TextInputState` has a
    `TextPurpose` and `multiline`, and password fields get the `sensitive_data` and
    `hidden_text` hints. `HistoryChanged` carries Servo's entry list and the current index, and
    `ServiceRequest` the requesting origin as the adapter defines it. *Why:* §12 and §16; the
    old Wasm engine remembered permissions per origin (`app_origin_of`).
15. **Page-data bounds and throttles are kept from the baseline**, now in the core: text cut to
    16 KiB, URLs over 2 MiB dropped, a page-opened tab only within 5 s of user activation in
    that view, page-initiated downloads one a second per tab
    (`gpui-baseline:sighurt-core/src/{page,navigable}.rs`). *Why:* §17 and §26.
16. **Deferred to M4: `<select>` menus, colour pickers, `alert`/`confirm`/`prompt` and HTTP
    authentication.** The API has no requests for them, `native_popups` stays `false`, and until
    then Servo resolves them on drop (a `<select>` keeps its selection, `alert` is acknowledged,
    `confirm` and `prompt` are cancelled, no credentials). The old `sig-servo` didn't handle
    them either. *Why:* M4 says to extend the API only where the second real engine shows a
    missing concept; `ServiceRequested`/`ServiceCancelled` (Servo's `hide_embedder_control`)
    are the intended shape.
17. **CI on this branch never builds Servo in the main job.** `ci.yml` runs the "before a
    commit" commands from CLAUDE.md (everything but `sighurt-engine-servo` and
    `sighurt-browser`'s default features); `servo.yml` runs clippy on `sighurt-engine-servo` in
    the root workspace when the API, the host, Servo's crate or the lockfile change. *Why:*
    §24; the old jobs would have compiled Servo on every push without its build dependencies.

18. **The chrome paints any part of the window it draws, with one painter**: given a target's
    `Metrics`, `CpuPainter` paints whatever the chrome shows in that rectangle. That is the
    top chrome surface (tab strip and toolbar), a separate status strip surface at the bottom
    (`LayoutOptions::status_strip`, on by default as in the old UI; the host needs a second
    chrome subsurface for it, or the executable turns it off), and the page area while the active
    tab shows a `sig:` page or an error, which the chrome draws as the old UI did.
    `Chrome::take_damage` says which of the three changed; the page-sized buffer of an internal
    page is repainted only when it changes. *Why:* §8 allows a status strip "only if the UI
    needs it", and the old UI had one for hovered links and downloads; internal pages have no
    engine to draw them (§16).
19. **The address line is also the command line**: a line starting with `:` runs the command
    after it (`:tab.close 2`), so every command is reachable without a key binding, and
    a bad command is shown in the status strip. The executable hands every command it runs,
    however issued, to `Chrome::command_run`, which applies the old root view's focus rules
    (`location.focus` and `tab.new` focus the line with its text selected; tab switches, opens,
    back, forward and home drop the edit and give the page focus). *Why:* M3 asks for
    address/command editing; the 17 commands have no palette of their own, and the old UI moved
    focus in one place for all commands.
20. **Chrome text rules**: the address editor holds at most 32 KiB (longer addresses, such as
    big `data:` URLs, are cut as other browsers' address bars cut them: shaping megabytes per
    keystroke would stall the chrome and cost hundreds of megabytes); untrusted titles and
    status text lose control and bidi-override characters and are cut before shaping; the
    caret is steady, so the chrome never needs a timer; the chrome's font is the first of
    Inter, Cantarell, Noto Sans, DejaVu Sans, Liberation Sans, Open Sans and FreeSans that is
    installed, with cosmic-text's fallback for the rest (emoji, CJK). Tests and golden images
    use a bundled Cantarell subset (OFL 1.1, `sighurt-ui/tests/fonts/README.md`), so they don't
    depend on the machine's fonts. *Why:* §13's bounded caches and §17's contained page text;
    there is no font setting yet.
21. **`sighurt-ui` reads colors through `Colors::set(name, "#rrggbb[aa]")`**, with the old
    `[ui.colors]` names and defaults (`Colors::NAMES`), and has no TOML dependency: the
    configuration loader validates each entry with it before swapping the configuration in.
    Tabs share the strip equally between 64 and 220 px (the old UI sized them by title between
    140 and 220 and let the rest overflow); tabs that don't fit are reachable by keyboard only.
    Rectangle edges snap to the first pixel whose centre lies inside, so a control covers exactly
    the pixels whose centres hit it. *Why:* one config parser (the core's); an explicit layout
    without text measurement; hit targets that stay on drawn controls at fractional scales.
22. **The Wasm engine is a library, generic over its presentation target.** `sig-wasm` and
    `sighurt-ipc` are deleted. `WasmRuntime<T: CpuTarget>` implements `EngineRuntime` with
    `Target = T` and `FramePermit = T::Permit`; `CpuTarget` (initial metrics, the permit's
    epoch, "lend a buffer, paint, submit") is what the executable implements for
    `sighurt_wayland`'s SHM lease and permit. `present` paints the latest display list into the
    lent buffer, on the owner thread; the display list (`DrawOp`) is private to the engine. The
    executable passes the directories (`WasmConfig::kv_root`, `aot_cache`); the engine no longer
    reads `dirs::` or environment variables itself (`kv::default_root` and `default_aot_cache`
    remain for `sig` to call). *Why:* §7, §15; `sighurt-wayland` has no lease or SHM presenter
    yet, and the trait lets the tests drive the real `EngineRuntime` with an in-memory target.
23. **Wasm guests run on two fixed pools, never on the owner thread.** Loads (fetch, compile,
    `start_app`) on 2 loader threads, steps (`on_event`, `on_timer`, `on_frame`) on
    min(cores − 1, 4) guest threads; each guest has at most one job queued or running, so its
    calls stay in order and busy guests take turns. Results come back over a channel tagged
    with view and navigation or document generation, wake the owner through `EngineWaker`, and
    `pump` applies at most 64 per call. Limits: fuel as before (500M for `start_app`, 50M per
    callback) plus wall-clock limits by epoch interruption (10 s for `start_app`, 1 s per
    callback, 10 ms ticks; the ticker thread sleeps while no guest runs); a step delivers events
    and timers for at most 50 ms or 1000 callbacks and leaves the rest for the next step.
    Blocking host functions (`api_fetch`, `api_load_module`, file dialogs, `api_audio_play_url`)
    are bounded by their own timeouts and renew the guest's time limit when they return, so
    synchronous-fetch guests keep working. A hidden view steps once a second. *Why:* §15, §19,
    §25; a flood of individually bounded callbacks needs a budget of its own.
24. **Wasm navigation semantics follow the api contract**, not the old process: a failed load
    (including a trap in `start_app`) is `NavigationFailed` and the previous document stays (the
    old engine replaced it); a trap in `on_frame` is `ViewFailed` and the view can be reloaded;
    `push_state`, `replace_state` and the guest's own history moves are same-document
    `NavigationCommitted` + `HistoryChanged` with adapter-allocated ids, and are not reported
    while a cross-document load is pending, so they can't supersede it. Guest console lines go
    to `tracing` at debug level (target `sighurt::wasm::console`). *Why:* §16 and the contract
    rules of decision 12.
25. **Wasm services are unchanged for now**: the permission prompt is still drawn by the
    engine over the page (as the task for M5 asked), clipboard access is refused, downloads are
    written by the engine and file pickers are `rfd` dialogs on a worker thread. Moving them to
    `sighurt_api::services` is M6's service bridge. Screen capture is behind the
    `screen-capture` feature, off by default, because `screenshots` opens its own Wayland 0.30
    connection (§17). *Why:* keeps M5 to mounting the engine; each of these is listed as open
    in M5.
26. **Servo and Wasmtime share `sig`'s process, and `sig` owns every process-wide setting**
    (M0). `m0-coexist` ran both engines together in either order with no workaround, so the
    engines stay in-process (decision 1). `sig`'s `main`, before any engine: (1) installs the
    panic hook (default hook; return if `servo::should_panic_hook_suppress_termination()`;
    `log::error!` the panic so Servo can turn a script-thread panic into `notify_crashed`; a
    `StyleThread*` panic is an engine-level diagnostic; never exits); (2) installs rustls's
    aws-lc-rs provider; (3) with Servo compiled in and enabled, builds the Servo runtime at
    startup (with `hard_fail: false`) and calls its `setup_logging()`, the process's only `log`
    logger (without Servo, `env_logger`); a `tracing` subscriber, if any, must not install
    `LogTracer`. The runtime holds the profile lock from before it builds Servo until Servo has
    dropped; a second `sig` runs Servo without a profile. Nothing installs trap-signal handlers
    that don't chain, calls `Engine::unload_process_handlers`, declares a global allocator
    (Servo's jemalloc is it) or changes the environment after threads start. No engine code
    calls `process::exit` or `_exit`; backend loss is `RuntimeFailed`, and since Servo
    initializes once per process, web pages then need a restart of `sig`. *Why:* §14 "Required
    library conversion", §18, §20; evidence and sources in `docs/rewrite/M0.md`.
27. **The core is one function, and everything that changes browser state goes through it.**
    `sighurt_core::update(&mut BrowserState, BrowserEvent) -> Vec<Effect>`; events that need
    the time carry it (`at: Instant`), the core reads no clock. `sig` hands it every event of
    every engine pump (it drops those for views it closed or replaced, from the wrong engine,
    and requests of replaced documents; `FrameReady` is `sig`'s to schedule from), every
    keyboard event (the core matches bindings in the focused part's context and routes the rest
    to the shown view, or to the chrome as `Effect::ChromeInput`) and every pointer event on a
    page target (user activation; the mouse's back and forward buttons stay browser commands).
    The core owns whether the page or the address bar has the keyboard (`Effect::Focus` tells
    the chrome, `BrowserEvent::Focus` tells the core when the chrome moves it; the rules are the
    ones `Chrome::command_run` applies), and after every update reconciles which view is
    visible, focused and at the tab's zoom, and the page's cursor and text field for the host
    (`Effect::PageCursor`, `Effect::PageTextInput`). `Effect::SaveSession` carries no data:
    `sig` saves `BrowserState::session()` when it likes, and at once before `Effect::Quit`.
    *Why:* §6, §12's ownership sequence, §19; one place rejects late events.
28. **Configuration format version 1** (`sighurt-core/src/default-config.toml`): `version = 1`
    is required, so a file in the old format gets a message saying so; `home`, `search`;
    `[engines] default` and `enabled` (names only: engines are compiled in, so no `command`);
    `[routing.<engine>] schemes, extensions, origins`, merged over the defaults field by field,
    each scheme and extension belonging to one engine; key bindings at the top level again
    (`[keys]`, `[keys.page]`, `[keys.location]`; the baseline had `[ui.keys]`); `[ui]` is the
    chrome's, the core checks only the `#rrggbb[aa]` format of `[ui.colors]`, and `sig` checks
    the names with `Colors::set` (decision 21) before it sends `ConfigReloaded(Ok)`. Parsing
    reports every problem, and any problem rejects the file. There is no MIME probe: http(s)
    goes to the default engine unless an engine lists both the URL's origin (`origins`) and its
    extension, which is how a Wasm app now opens from a web server; `file:` URLs still route by
    extension. Keystrokes are `mod-mod-key` (ctrl, alt, shift, super, altgr; `secondary` for
    ctrl as before) with a character (matched as the layout types it; shift belongs to the
    character, except for letters), a key name or W3C key name, or `code:<W3C code>` for a
    physical key. Key sequences ("g g") are rejected with a clear error: replaying the held
    keys needs timers. The binding "mode" is typing: while the address bar or a page's text
    field has focus, a binding that would type a character (no modifier but shift) lets it type.
    *Why:* §12, §16, §21; the old format's process fields mean nothing now.
29. **Cross-engine history** (§16): a tab's history is a list of segments, and an internal
    page is a segment of its own. Inside a segment the engine's `HistoryChanged` is the truth and
    `Traverse` deltas move through it; a segment left by a new navigation keeps a limit, so its
    engine's later entries are no longer reachable forward. A tab keeps at most 2 live views
    besides the shown one (the farthest become records), 50 segments, and 50 entries or 4 MiB of
    URLs per segment. Opening a record reloads its current URL in a new view
    (`TabSummary::reloads` says so until then) and splits its other entries into records around
    it. A new view opens hidden and replaces the shown one once it is `ViewReady` and has
    committed. A commit the page started counts as a new navigation (the api carries no
    traversal flag), so a page's own `history.back()` in a segment followed by others discards
    them; an api flag would fix it if M4 or M5 need it. *Why:* §16, §20, §25.
30. **What pages may ask for** (§17): only the document a tab shows may ask; a retained or
    still-loading view gets `Denied`, a replaced document `Cancelled`. The clipboard, file
    pickers and external URLs need a click or key press in the page within 5 s; reading the
    clipboard, picking files, external URLs and new tabs use it up, so one click opens one tab.
    External URLs only for schemes the browser neither opens nor runs. Downloads once a second
    per tab. Permissions prompt (`Effect::Prompt`); an answer holds for that document only, and
    for its other pending requests of the same permission; a refusal is also remembered by
    origin for the tab. At most 16 pending requests per view; everything else is refused. A page
    may close only a tab a page opened that has shown nothing else. *Why:* §17, decision 15, the
    old core's `take_activation`.
31. **A GL page view is hidden by destroying its `wl_subsurface`, and shown with a new one and a
    frame presented at once** (M1). The host never attaches a null buffer to a GL page surface:
    its buffer state is the driver's (§9). Destroying the role object unmaps the surface at once,
    and `wl_subcompositor.get_subsurface` on the same surface later is allowed, since the surface
    keeps its subsurface role. On show the adapter presents immediately rather than waiting for
    the frame callback that was in flight at the hide, which may never come. *Why:* §9, §10;
    measured in M1.md, "Hide and show".
32. **GL pages present with swap interval 0, paced by the host's frame callbacks** (M1). The
    adapter sets `eglSwapInterval(0)` (surfman has no API for it), so `eglSwapBuffers` never
    blocks on a callback the compositor may withhold from a hidden or invisible surface. Before
    each swap the host requests `wl_surface.frame` on the page surface (the swap's commit carries
    it) and keeps one page frame in flight; Servo's `RefreshDriver` is driven by those callbacks,
    starting a frame at once when none is in flight. *Why:* §10 and §19: no fixed tick, no wait
    forever; M1 measured the page at the output's 120 Hz on River and no idle wakeups.
33. **A GL page is torn down Servo first, then the rendering context, then its EGL display, then
    the Wayland objects** (M1). Dropping Servo releases its clones of the context; the context
    (EGL window surface, `wl_egl_window`, GL context) must then be the last reference, or the
    page surface is leaked rather than destroyed under the driver; `eglTerminate` follows,
    because surfman never terminates a display it didn't open, and a display still initialized
    at exit is terminated by the driver's exit handler (Mesa's `_eglFiniDisplay`), after the
    connection it uses is gone. *Why:* §9, §20; M1.md, "Teardown".
34. **The Wayland host's API is pull-based and takes complete layouts.** The executable asks
    `Host::permits()` each iteration for permits of targets that are shown, invalidated, not
    waiting for a frame callback and (SHM) have a free buffer; a placement lists every live
    target of a window, bottom to top, for the size of the latest `WindowConfigured` (only the
    latest per window stays queued), and a stale or incomplete one is refused whole; the
    iteration ends with `Host::flush`, which commits finished layout transactions. *Why:* one
    path for the chrome, the demo engine and Servo, no callbacks into the application, and no
    half-applied layouts.
35. **Layout transactions use synchronized subsurfaces and a 150 ms grace period**
    (`sighurt_wayland::RESIZE_GRACE`). Targets a placement resizes or maps switch to synchronized
    commits; the root commits once each has submitted a frame for its new epoch, or when the
    grace ends, unmapping those without one until their next frame; then the leaves run
    desynchronized. A GL target gets its (synchronized) role before its first permit, so its first
    swap waits for the root commit. Hiding and showing follow decision 31. *Why:* §10's resize
    sequence and slow-page fallback; M1 measured whole transactions at 1.4–19 ms.
36. **One scale per window**: the root's preferred scale (fractional with a viewporter, else
    the integer one) applies to every target of the window. With a viewporter every surface keeps
    buffer scale 1 and sets its viewport destination to its logical size. *Why:* the chrome and
    the page must never render at different scales.
37. **The host translates keys with xkbcommon itself**, not through smithay-client-toolkit's
    keyboard, which reports no consumed modifiers or AltGr and applies xkb's Control
    transformation (Ctrl+A would type "\x01"). Dead keys and Compose use the locale's compose
    table, or en_US.UTF-8's when the locale has none; a key that breaks a composition is reported
    but types nothing, as xkbcommon recommends; composition steps don't auto-repeat; a compositor
    that repeats keys itself (`wl_keyboard` 10) turns client-side repeat off. smithay-client-toolkit
    is used for the registry, seats, pointer frames, cursors, xdg-shell, the SHM pool and the data
    devices. *Why:* §12 and decision 14.
38. **A frame callback withheld from an invisible window is waited for; one for a target the
    host unmapped never is.** Unmapping forgets the outstanding callback and bootstraps the next
    frame; while the compositor withholds callbacks (another workspace), nothing presents, and
    nothing needs to. *Why:* §10; a timeout would only draw what nobody sees. GL presenters must
    not throttle on their own (decision 32).
39. **SHM buffers: one pool per buffer, ARGB8888 premultiplied little-endian (B, G, R, A bytes),
    at most 3 per size and 2 sizes retiring**; a new size beyond that waits for a release, which
    always comes because every retiring buffer but the newest has been superseded. *Why:* §10;
    a pool per buffer frees each buffer's memory as soon as it is released.
40. **The core alone decides where the keyboard focus goes after a command; the chrome follows,
    and shows the core's tab titles.** `Chrome::command_run` (decision 19) is gone: the
    executable hands each `Effect::Focus` to `Chrome::set_focus` (`Location` → `Focus::Chrome`
    focuses the line with its text selected; `Page` → `Focus::Page` leaves it and drops an edit),
    and forwards the moves the chrome makes itself (`UiAction::Focus`: a click in the line or on a
    page the chrome draws, Escape, a `:command`) as `BrowserEvent::Focus`. `TabSnapshot::title`
    is `TabSummary::title`; the chrome only contains it and names its own pages "Home" and
    "Can't open page". After Enter the line keeps what was typed until the tab commits another
    address, stops loading or is switched away from, rather than showing the core's `requested`
    URL, since a navigation a page starts could put an address it never commits over its own
    content. Clipboard reads carry a `RequestId` the chrome makes (`UiAction::Paste(id)`,
    `Chrome::paste(id, text)`), and only the latest, while the line keeps focus and tab, is
    pasted. An engine page clicked while the line has an edit drops it (the core's
    `Effect::Focus` contract); the old UI kept it. *Why:* §6 and §28's first two questions: one
    owner for each rule, and a late answer can tell which request it belongs to.
41. **Review fixes to the core (amends 28 and 29).** A commit the page started itself discards
    the tab's later segments only if it brings a new document: same-document commits (a
    fragment, `pushState`, `replaceState`, the page's own traversal within the document) never
    do, so `pushState` leaves them reachable. The core remembers its own requests that a newer
    one superseded (the last 8 per view), since an engine carries out every traversal it is
    sent, so their commits count as the traversals or reloads they were. What is left: a page's
    own traversal to another document, or its own reload, discards later segments. The fix is
    for `NavigationCommitted` to say what the commit did to the engine's history (a new entry,
    a replacement, a traversal); it waits for the Servo adapter, since M4 extends the API only
    where the second engine shows a missing concept, and Servo is the first with such page
    commits (the Wasm engine's are all same-document) and needs it for its commit attribution
    too. `Environment::engines` maps each engine to its `EngineCapabilities`: an engine without
    history traversal is never sent `Traverse` and gets a view per page, so back reaches each
    page as a segment; one without page zoom is never sent `SetZoom`, and
    `TabSummary::can_zoom` tells the chrome (the tab keeps its zoom). A switch view whose only
    navigation is cancelled is closed; a tab showing a record whose loading stops (`page.stop`,
    or the engine) says "Loading stopped." until reloaded instead of loading again by itself,
    and back and forward leave such a record. Only a fresh key press starts a binding, so a key
    held before Ctrl went down keeps repeating into the page and its release reaches it.
    `[ui]` holds only `colors`: the old `[ui] home`, `search` and `[ui.keys]` are errors saying
    where they went; the version is checked first, and each top-level part of the file is read
    on its own, so one misspelt key doesn't hide the other parts' problems. A damaged session
    in `Start` is refused with a notice; `OpenFailed` with `EngineError::Runtime` fails the
    whole runtime, like `RuntimeFailed`; a page may ask to open a `file:` URL only from a
    `file:` page. *Why:* the review of the core track against §7, §12, §16, §17, §21 and §25.
42. **Wasm guest limits and scheduling (amends 23).** A call's time limit counts only the time
    the guest runs: host functions that wait say so (`Budget::wait`), for the network and other
    modules against `SandboxPolicy::max_wait` (30 s a call), for the user (file dialogs) not at
    all. The limits are checked by the store's epoch callback on every 10 ms tick, which also
    stops the call as soon as its document is closed, replaced or stopped, or its worker
    terminated (a worker's and a loaded module's budgets are children of their page's). A
    module's `start` function runs with the budget of `start_app`; no guest code runs outside
    a budgeted call. A live guest keeps its own cadence: its step job queues the next step on
    the guest pool (a pool of timed jobs), and the owner hears of a step only when it changed
    something the browser shows (a frame, the history, the prompt, a navigation request, a
    failure). What a closed or replaced document leaves is dropped by a thread of its own, and
    the subsystems' Tokio runtimes don't wait for their tasks when dropped. Worker threads stay
    threads of their own, at most 16 alive per guest and 32 per runtime, terminated ones
    counted until they end. *Why:* the review of the Wasm track: renewing the time limit after
    every blocking call let a guest loop on them forever, start functions and stopped loads
    held loader threads, dropping a document could wait on DNS on the owner thread, and every
    visible guest woke the owner twice a frame; §15, §19, §20 and §26.
43. **What the Wasm engine keeps and paints is bounded as a whole** (amends 22). The rasterizer
    skips ops and glyphs outside the clip, charges text for its shaping (150 pixels of work a
    byte, measured against fills), paints no text over 2048 buffer pixels, gives the overlay (the
    permission prompt) a budget of its own, and does at most 16 pages of work a frame (the
    examples use 1.1–5.7). Images are converted for painting where the list is made, on the
    worker. The prompt answers only once a frame showed all of it. Guest measurement and
    painting use separate font systems, so a guest measuring can't hold up the owner. A view's
    session history spans its documents (back and forward load earlier and later documents
    again, restoring their entries) and holds at most 1000 entries and 4 MiB; `push_state` may
    not show another origin's URL. *Why:* the review of the Wasm track found the prompt could
    be hidden and still answered, a guest's text could stall painting for seconds, history
    copies could take half the owner's time, and back across documents was lost; §15, §16,
    §17 and §25.
44. **Wayland host review fixes (amends 35 and 38).** A target's first frame for a new layout
    epoch is bootstrapped, like the first after mapping: its frame for the previous epoch may sit
    in the compositor's cache of a synchronized subsurface, whose callback comes only after the
    root commit that waits for the new frame, so a second placement during an open transaction
    stalled until the grace period ended. A frame for the current epoch that arrives after the
    grace period maps its target at the next `Host::flush`, in a transaction that commits at
    once, so the slow-resize fallback shows the background only until that frame, as §10 says;
    before, the target stayed unmapped until another frame. Targets joining an open transaction
    don't extend its grace period, so a window resized without pause still commits every 150 ms.
    `ShmFrame` owns its buffer while it is lent, so painting holds no borrow of the host's state.
    text-input-v3 is enabled again when the field changes within one target (another purpose or
    multi-line flag, or its surrounding text is gone), as the protocol requires; two fields that
    look alike need `None` between them until `TextInputState` has a field identity, an api
    change left for M4 (Servo's input-method controls have ids). *Why:* the review of the host
    track against §10 and §12; each of the three behavior fixes, broken on purpose, failed the
    headless test written for it.
45. **The Wasm engine mounts on the Wayland host itself, paints in bands, and never lets a
    waiting guest hold a worker** (amends 22 and 23). `sighurt-engine-wasm` depends on
    `sighurt-wayland` (§5 allows it) and implements `CpuTarget` for `TargetLease`, with
    `FramePermit` as the permit: `present` checks the permit's target, takes the `ShmFrame`,
    paints and submits it, so `sig` uses `WasmRuntime<TargetLease>` with no adapter of its own.
    A frame of over 256 Ki pixels is painted in up to 8 horizontal bands (at most one per core)
    at once, with `std::thread::scope`: the owner paints one band, helper threads the others,
    each straight into its rows of the lent buffer. Which ops fit the budget is decided once for
    the whole frame before the bands start (`raster::select`, a pass over the list that paints
    nothing), so every band paints its part of the same ops whatever the number of bands, and
    the bound stays `MAX_OVERDRAW` pages for the frame
    (`raster::tests::the_budget_picks_the_same_ops_for_any_number_of_bands`). A band whose
    thread can't be started is painted on the owner instead. Text is laid out, and its glyph
    images found, under the painting lock, and blended outside it, so bands blend text at the
    same time. No copy and no `unsafe`; the owner still waits for
    the slowest band, because `ShmFrame` is not `Send` (it holds the permit's `Rc`), so painting
    after `present` returns would need the host to split a `Send` pixel handle from the permit
    (a `sighurt-wayland` change, proposed, not made). Anti-aliased edge pixels may differ by
    rounding between band and whole-frame painting (`raster::tests::bands_paint_what_one_piece_does`).
    Laid-out lines of up to 1 KiB are cached for painting, at most 4096 lines and 64 Ki glyphs
    (80 bytes each, about 5 MiB; `text::tests::laid_out_lines_kept_are_bounded`), an opaque
    `Clear` is a plain fill, and a list that starts with one skips clearing the buffer first.
    Host functions that wait (`Budget::wait`) and a load's fetches run in `pool::blocking`: a
    spare thread takes the waiting job's place in its pool, at most 16 spares per pool, and a
    spare ends when the waiter is back. The compiled-module cache stays at format `v2` (the bump
    for epoch interruption was made with it); an artifact of another `Config` found there is
    refused by Wasmtime and recompiled (`engine::tests::aot_cache_entries_of_another_config_are_recompiled`).
    *Why:* M5's glue; §19 (bounded owner work, no worker starved by blocking calls) and §15;
    measured in the M5 section.
46. **`sig`'s owner loop and effects** (M3). `FrameReady` is scheduled by `sig` (it invalidates
    the view's target; the core never sees it) and a page frame is presented only on a host
    permit, so page animation reaches neither the core nor the chrome. Engine pump deadlines and
    the session's save delay are the loop's wait timeout rather than calloop timers; a runtime
    is pumped when it was called, its waker fired or its deadline passed, and steps 1–6 of §19
    repeat at most 8 times before the loop goes round without sleeping. The status strip shows
    the page's status text first, then the reason a navigation failed, then `sig`'s own latest
    notice (configuration errors, downloads, refused prompts). Permission prompts have no user
    interface yet and are answered "no" with a notice (fail closed). The demo engine is reached
    only through `[routing.demo] schemes = ["demo"]` in the configuration, not by default, and
    an Alt shortcut nobody bound types nothing into it, as in the address line. *Why:* §19's
    iteration, §26's "zero chrome repaints caused solely by page animation" and §17's fail-closed
    rule; measured in the M3 integration run.
47. **`sig` review fixes (amends 46).** (1) The status strip shows a notice of `sig`'s own
    (configuration errors, downloads, refused prompts) before the page's status text for 5 s
    after it appears, then after it; the page's text and the navigation error keep their order.
    A page could otherwise hide the browser's own messages (§17, reproduced in the review); the
    5 s are a one-shot loop deadline, not a timer. (2) Page readbacks are the engines' own
    counts (Servo's `read_to_image`, and its GL reads when auditing), taken after each frame an
    engine submits and at each report: `page_readbacks` counts them and `readback_bytes` counts
    each as a whole buffer of the frame it came with (of the page area, for one found at a
    report), so a readback anywhere in Servo reaches bench/'s readback metric; `sig` itself has
    no readback path. (3) The `renderer` line is printed at an engine's first frame, when Servo
    knows its GL renderer: `mode=hardware|software gl="…"`, or `mode=cpu`. (4) `first-frame`
    measures a navigation started while its view's tab is active, and is dropped when another
    tab becomes active, so background tabs don't report their switch time. (5) `sig` keeps the
    peak SHM buffers per target, retiring generations and total bytes, sampled after every
    presentation; the diagnostics JSON also says which tab is active, whose tab each view is and
    where the status strip's text comes from (never the text). *Why:* the independent review of
    the M3 integration. (1), (4) and (5) are asserted in `sighurt-browser/tests/headless.sh`;
    (2) has a unit test of the accounting and (3) is checked for the demo engine only: both are
    unverified for Servo until `sig` is built with it.
48. **M0 review fixes (amends 26).** (1) A script-thread panic fails **every view with a
    document on that script thread** (same-site pages in one browsing-context group), each with
    its own `notify_crashed`, not only the page that panicked: the constellation fails all
    webviews with a pipeline on the panicking event loop
    (`servo-constellation-0.5.0/constellation.rs:3022–3030`). `m0-coexist` step 9 panics a
    script thread with `ServoTestUtils.panic()` and shows that view crashed and a view on
    another script thread unaffected; that several views on one thread all fail is read from
    the source. (2) "Nothing changes the environment after threads start" is `sig`'s own rule;
    surfman, inside Servo, still sets `LIBGL_ALWAYS_SOFTWARE` and `DRI_PRIME` whenever it
    creates a GL context (M0.md, open problem 2). (3) OpenSSL, which only the Wasm engine's
    WebSocket client brings in (tokio-tungstenite with `native-tls`), needs no setup from `sig`:
    it initializes with `OPENSSL_INIT_NO_ATEXIT` and changes no signal disposition or
    environment variable (step 3, which links and runs the whole Wasm engine). (4) The
    baseline measurement is `bench/results/BASELINE.md`. *Why:* the independent review of M0.
49. **Benchmark harness review fixes; the baseline measured again.** Input comes from one
    virtual pointer and one virtual keyboard for the whole run (`bench/benchlib/seat.py`, with a
    checked-in US keymap), because `wtype` added and removed the seat's only keyboard per call
    and keys were lost. A run records how `sig` ended and scans stderr for crash lines; either is
    an anomaly, which `bench/report` lists and `bench/compare` counts (`--exclude-anomalous`
    leaves those runs out). Chrome-input latency is `input_to_pixels`, from screenshots of the
    chrome, because GPUI logs only the draws of its frame callback, so its chrome
    `input_to_screen` was timing the keyboard's coming and going. Build definitions declare
    where engines run (`engines`), and a comparison across placements leaves out the
    `*_browser`, `*_engines` and `ipc_out_*` metrics, which compare process layouts there.
    Build definitions are no longer in the harness hash; a set resolves its build directory once
    and stops if the binaries change. The rewrite's `sig` is measured through
    `bench/builds/rewrite.toml` (configuration version 1), `bench/rewrite/build.sh` (a `git
    archive` of a revision built on `louise-pc` into a directory never written again) and the
    `sig-diag` diagnostics format (`bench/benchlib/parsers.py`: `SIG_DIAG=1` lines stamped with
    CLOCK_MONOTONIC, and cumulative counters printed on SIGUSR1). Two workloads were added,
    `wasm-flood` and `wasm-workers` (§26's output limits and worker fairness), and
    `bench/build-cost` records build cost. The baseline was measured again with all of it
    (`bench/results/louise/baseline/20260927-083430/`). *Why:* the independent review of the
    benchmark track; a headless-sway probe showed the seat's keyboard capability disappearing
    between `wtype` calls, and screenshots showed every key of the new keyboard handled while
    GPUI logged none of the redraws.
50. **M1 review fixes.** In `experiments/m1-mixed`: (1) `ShmBuffers` refuses a new size, keeping
    the invalidation, while more than one generation's worth of old-size buffers await release
    (§10's bound on retiring generations; the root keeps its old buffer and buffer scale
    meanwhile); (2) the ordered release (Servo, context, `eglTerminate`, then the surfaces) also
    runs from `App`'s `Drop`, so an error or panic doesn't fall back on field-drop order (§20;
    R7); (3) key-ups synthesized on blur carry the key value of their press; (4) the root's
    opaque region follows every resize; (5) the report's storage is bounded (counters, the last
    8 192 durations, the idle window's wakeups); (6) `headless-checks.sh` judges its own log and
    adds an odd-size page at scale 2 and a scale change while hidden; (7) run logs are kept in
    `docs/rewrite/m1-runs/`, because the earlier ones on tmpfs were lost. A scale change's
    intermediate layout (Servo 0.5 sends size and device pixel ratio in two messages) is
    recorded in M1.md for M4 to decide. *Why:* the independent review of M1; everything it
    listed was checked against the code, the plan and Servo 0.5's source and held.
51. **The Servo adapter presents each view on its own GL context and paces it by permits**
    (M4). A view's `WindowRenderingContext` is made from its lease's `gl_handles` once the view
    has room, with swap interval 0 (decision 32); the WebView is made at its first navigation
    (Servo loads a WebView's first URL as it builds it; building one earlier would put
    `about:blank` in its history). `FrameReady` is reported when Servo has a frame, the view needs
    one at a new epoch or after being shown, or Servo's refresh driver waits for a frame; a permit
    means the last swap's callback has come, so `present` starts the waiting frame, spins Servo
    once and paints and swaps at the permit's buffer size (`Unchanged` when nothing is new). A
    hidden view is throttled and gives its EGL window surface back (`take_window`); shown, it
    makes a new one (`set_window`) and presents at the next permit. The EGL display is one per
    `wl_display`, shared by every view and Servo's WebGL thread, so it is terminated once, at
    shutdown, after Servo and every context, while the host still exists, not per lease as
    `TargetLease::gl_handles`'s safety note says; that note assumes one display per lease.
    *Why:* §9, §10, §14, M1's sequences; W1 and E1 in the M4 section.
52. **Servo navigation and document identity** (amends 12's attribution rule for Servo).
    Servo's history report is the truth; each report is a commit of something. It is attributed
    to the latest pending browser request that fits its shape (`Navigate`: a new entry and new
    document; `Reload`: the same entry, new document; `Traverse`: a move by exactly its delta),
    else it gets an adapter id. A new document is known from `LoadStatus::Started` (which the new
    top-level document's script thread sends before it asks to be activated), from the browser's
    `Navigate`/`Reload`, and for traversals from a document key kept per entry; no URL is
    compared. A document shown again gets a new `DocumentGeneration`. A commit that changes
    neither document nor address and wasn't asked for (an iframe's) is `HistoryChanged` only.
    Servo 0.5 drops a `WebView::load` while a load is in flight, so a navigation asked for then
    waits for that load's document (a newer one cancels it). Network errors commit Servo's error
    page (a document); only an address that isn't one fails a navigation. Stop is
    `window.stop()`. Servo 0.5's history projection names non-current entries after a
    `pushState` with the later URL; it is reported as it comes. *Why:* §16, decisions 12 and 41;
    `navigation::tests`, E1.
53. **Servo's requests go through the service API or are refused** (M4). Clipboard reads and
    writes (text), permissions (camera, microphone, geolocation; everything else Servo asks is
    denied) and file pickers are `ServiceRequested`, answered through Servo's request objects;
    at most 16 outstanding per view and only for a committed document, the rest refused on the
    spot. Servo's own clipboard (arboard) is never used. A page's navigation to a scheme Servo
    doesn't load (anything but http, https, data, blob, about, javascript), or to `file:` from a
    non-file page, is denied and handed to the browser as `OpenRequested(CurrentView)`. A new
    browsing context (`window.open`, `target=_blank`) is a hidden WebView on the page's context
    until its first navigation, which becomes `OpenRequested(NewView)` (at most 4 waiting per
    view). `<select>`, colour pickers, simple dialogs, context menus and HTTP authentication stay
    resolved closed (decision 16); Servo 0.5 has no downloads. Console messages are page data
    and are not logged. *Why:* §12, §17; W1's clipboard checks.
54. **Servo failures and shutdown** (amends 26). A page crash is `ViewFailed`; the view's next
    navigation or reload loads in a new WebView on the same context, since Servo 0.5 keeps
    sending the crashed site's documents to the dead script thread ("crash page crashed"). A
    view whose context can't be made is `ViewFailed` then `ViewClosed`. Backend loss is one
    `RuntimeFailed`. After either a page crash or backend loss Servo 0.5 never finishes shutting
    down: `Constellation::run` loops until every pipeline has exited, and the dead thread's
    never do (seen in E1: `Drop for ServoInner` spun for 10 minutes). `shutdown` then leaves
    Servo, its contexts and leases running (`ServoDiagnostics::leaked`); the profile isn't
    written, and the executable should end the process with `_exit` after saving its own state,
    since exit handlers would tear down GL state Servo still uses (the crash test's process
    segfaulted at a normal exit). The profile lock is tried once: another `sig` holding it means
    no profile. *Why:* §14, §20; `crash.rs`, M0 open problem 5.
55. **Accepted Servo 0.5 limits and API needs found by M4.** A scale change may lay out one
    intermediate state (size and device pixel ratio are two messages, M1.md); accepted, the
    settled layout follows. `NavigationCommitted` could say what a commit did to the history
    (Servo's history shape tells it; decision 41) and `TextInputState` could carry a field
    identity (Servo's input-method requests have ids; decision 44); both are API changes to
    types the core and host use, left for those tracks. Servo can't know which links the core
    routes to another engine (a Wasm app on a configured origin), so it loads them itself; that
    needs an API concept. Servo's input-method request comes only when a field is focused, so
    surrounding text goes stale, `delete_surrounding` has no Servo counterpart, and a
    composition cancelled without text leaves its preedit. A page navigation from a document
    still `Started` (no `<body>` yet) is taken for a same-document commit. *Why:* evidence in
    the M4 section; kept small per §23's "extend the API only where the second engine shows a
    missing concept".
56. **`sig` review fixes, second pass (amends 47 and 54).** The review's must-fix and should-fix
    findings had been applied in decision 47; this pass checked each against the code and the
    end-to-end suite and fixed what was left. (1) When an engine's `shutdown` had to leave it
    running (`ServoDiagnostics::leaked`, decision 54), at quit or after `RuntimeFailed`, `sig`
    ends with `_exit` once the session is written and the downloads have ended or been
    deleted, without closing the window or dropping the host: Servo's threads still use GL
    state on that connection, and the compositor cleans up after it. (2) Quitting cancels the
    downloads first (§20: stop creating work), and after the 500 ms grace deletes the file of
    one still waiting on its server, which the cancel flag can't reach in the middle of a read.
    (3) Notices are no longer logged, since they hold origins, URLs and file names (page data);
    configuration errors are logged as warnings where they are found. (4) The diagnostics'
    `view=` is `ViewId::serial()`, a new accessor on the api's ids, not a trimmed `Debug`
    string. (5) The demo engine draws its crosshairs where `Metrics::to_buffer` puts the
    pointer. (6) `servo.yml` also runs clippy on `sig` with its default features, so CI compiles
    the registry's Servo arm. (7) A failing event loop or configuration watch ends `sig` through
    the same ordered shutdown as a quit, rather than by dropping `App` field by field (host
    first). *Why:* the independent review of M3 and the Servo wiring left open in M4; §20, §26
    and CLAUDE.md's rule that diagnostics never log page data.
57. **Servo adapter review fixes (amends 52, 53 and 55; settles the field decision 41 left
    open).** Each finding of the independent M4 review was checked against Servo 0.5's sources.
    (1) **Traversals are attributed exactly.** `go_back`/`go_forward` return a `TraversalId`,
    and the constellation sends a traversal's history change and its
    `notify_traversal_complete` back to back (servo-constellation 0.5: `TraverseHistory` →
    `handle_traverse_history_msg`, then `HistoryTraversalComplete`), so the history change right
    before a traversal's completion is that traversal's. When the completion hasn't arrived with
    the change, the WebView's notes wait, in order, for Servo's next batch. A completion with no
    change before it (Servo found no entry) is `Cancelled`. History shapes now attribute only
    `Navigate` and `Reload`; the page's own `history.back()` gets an id of its own.
    (2) **A load that Servo may have dropped is waited for at most 5 s.** Servo 0.5 drops a
    `WebView::load` while the browsing context has a pending change, and a 204 or 205 response
    aborts a navigation without telling the embedder (`AbortLoadUrl`). Before this fix, every
    later navigation stayed queued until a reload. A view now waits for a top-level load
    (`view::Load`) only `LOAD_WAIT` = 5 s after the load was asked for or after its document
    reported `Started`. The load may be the browser's, or one the page started and was allowed;
    `NavigationRequest` doesn't say whether that one is an iframe's. After the wait, the queued
    navigation is sent at the pump's deadline, and the abandoned browser navigation is reported
    `Cancelled` and forgotten (a late commit of it counts as the page's own). 5 s is long enough
    for a slow server's response to keep its navigation's identity, and short enough to bound
    the wait after a 204 or an iframe's navigation. Left: if a response takes longer than 5 s and
    the browser navigates again, Servo drops the new navigation and the late commit carries its
    id; a navigation asked for within 5 s of an iframe navigating itself waits up to 5 s.
    (3) **Stop** cancels a queued navigation. It gives up a load that has shown no sign of life
    for 5 s, which is the way out of a 204. It stops the document's loading through
    `Window.prototype.stop.call(window)`, which a page can't replace by redefining
    `window.stop`. Servo 0.5 can't cancel a top-level navigation that is waiting for its response:
    no embedder message does it, and `window.stop()` only aborts the document's own fetches
    (servo-script 0.5 `Window::stop_loading`). That navigation still commits, with its id.
    (4) **`NavigationCommitted.history: Option<HistoryEffect>`** (`Push`, `Replace`,
    `Traverse`; an additive api change). Servo fills it from the history's shape. The core uses
    it for commits the page started: a `Push` discards later segments, `Replace` and `Traverse`
    don't. So the page's own back into another document, and its own reload, keep the forward
    segments, and `pushState` now discards them, since it is a new entry. The Wasm and demo
    engines report `None`, which keeps decision 41's rule for them.
    (5) A pop-up's `OpenRequested` carries the document that opened it. Pop-ups are dropped when
    that document is replaced, and none is made before a document commits.
    (6) Events and delegate notes are kept in `delegate::Coalescing`, which costs constant time per
    item and keeps the latest replaceable item in its own place. A pump spins Servo only while
    fewer than 256 events wait.
    (7) **Timing.** `ServoDiagnostics::timing` (`ServoTiming`) holds the last, longest and total
    paint (`WebView::paint`) and swap of submitted frames. It also holds the latest time from a
    `Navigate` to the first frame of its committed document. With
    `RUST_LOG=sighurt_engine_servo::timing=debug`, each is also logged as a
    `servo-timing frame view=N w= h= paint_ms= swap_ms=` or
    `servo-timing first-frame view=N after_navigate_ms=` line.
    (8) **Rejected: `NotReady` after a resize until Servo has a new frame.** `WebView::resize`
    sets Servo's `RepaintReason::Resize`, and every spin then calls `notify_new_frame_ready`
    until a paint clears it (servo-paint 0.5 `Painter::resize_rendering_context`,
    `webviews_needing_repaint`). A frame-ready after the resize therefore says nothing about the
    relayout, and Servo 0.5 has no other signal for it (M1 found the same). The first frame at a
    new size stays WebRender's current scene at that size: the old layout, for a frame or two
    (M1). It is reported `Submitted`, since the buffer is the permit's size. This is accepted, as
    the intermediate state of a scale change is in 55.
    (9) Smaller fixes. The lease is the view's last field, and a second `open_view` for an id
    that is open is refused. `shutdown` drops the leases after `eglTerminate`, as its
    documentation said. A permit for another view is an error, not a debug assertion.
    `servo-window` carries out an action at once rather than at the next wakeup. W1 checks the
    traversal commits in order, a wheel notch, and the window's size after the storm.
    `CAPABILITIES` is exported for the registry.
    Not changed: Servo still loads a page's own navigation to `data:`. An iframe's navigation to
    another scheme still becomes the tab's `OpenRequested(CurrentView)`, because Servo 0.5
    doesn't say which frame asks; the core could require a user activation for page requests to
    other schemes. *Why:* the M4 review; §16, §19, §26 and §28's question 2.
58. **Browser-level verification of `sig` with Servo and Wasm, and the integration fixes it
    found (amends 52, 54 and 57).** `sighurt-browser/tests/engines.sh` runs `sig` with its default
    features in headless sway with the GLES2 renderer (scenarios `servo`, `wasm` and `cross`; B1–B3
    in M4 and M5). Fixed in the Servo adapter, each found by it:
    (1) **Stop is `window.stop()`.** `Window` is a `[Global]` interface, so `stop` is the
    window's own property and `Window.prototype.stop` is undefined in Servo 0.5 (a probe page:
    `typeof Window.prototype.stop` is "undefined", the own property writable and configurable);
    decision 57's `Window.prototype.stop.call(window)` threw, and Stop never stopped a document's
    loading. A page that replaces `window.stop` keeps loading, as it could by starting new
    fetches. E1 now checks it.
    (2) **A hidden view is throttled at each history change.** Servo 0.5 throttles the document a
    WebView shows when asked (`Constellation::set_webview_throttled`), not the WebView: asked when
    a WebView is built, before its browsing context exists, the request is dropped ("Tried to
    SetWebViewThrottled after closure"), and every document a hidden view navigates to starts
    unthrottled. A WebGL page opened in a background tab woke `sig` 137 times a second (822
    wakeups, 0 frames, in 6 s); now 1 in 6 s.
    (3) **A hidden view is resized with the page area** (decision 13 says hidden views keep the
    page area's metrics; the adapter skipped the resize while the view had no EGL window surface).
    A view opened before the window's first configure (the host's 1024×768 default) kept its
    first layout when shown at 1280×696 if its page ran a CSS animation: Servo 0.5 didn't lay it
    out again on the resize that came with the show (a static page did). surfman's resize on
    Wayland without a bound surface only records the size, so the page is laid out at its size
    while hidden, as other browsers do with background tabs; a WebView built after its context
    is resized to the current metrics.
    (4) **History entries keep their own address.** Servo 0.5's history report names an entry made
    by `pushState`/`replaceState` after its neighbour nearer the current one (its projection has
    no address for such entries); the adapter keeps the address each entry had when it was last
    current, reshaped with the list like the document keys
    (`navigation::tests::entries_keep_the_address_they_had_when_current`, which fails without
    it). Before, the session saved `#two` for the `#one` entry, so a restored tab went back to
    the wrong address. Decision 52's "reported as it comes" no longer holds.
    In `sig`: the diagnostics JSON lists each tab's browser state (loading, back and forward, a
    record, an error; never an address or title), `SIG_AUDIT_GL=1` turns on Servo's GL read audit
    and the engine report gives `gl_reads`, a `frame` line's `paint_ms` is the engine's own
    painting (Servo's `WebView::paint`, `ServoTiming`) and `present_ms` the `present` call (the
    Servo track's ask), and the registry takes Servo's exported `CAPABILITIES`. The test helper
    `virtual-pointer` can hold the button (`press`, `release`).
    Not changed, measured and left for decisions: Stop can't stop a navigation waiting for its
    response (M4's criterion stays open); hidden Wasm guests that draw wake `sig` about once a
    second each (decision 23's hidden pace: 4 wakeups in 3 s with four in background tabs), since
    the owner hears of each new frame although a hidden view can't present it; a guest sees a
    button release as a click at the pointer's position when its next step runs, so a release
    followed within one frame by a move counts at the new position (the SDK polls position and
    clicks per frame); the first frame of each Servo context costs 25–167 ms of owner time
    (WebRender's warm-up), during which the chrome waits; the address bar shows a fragment's
    percent-encoding as it is (`#field%20%C3%A5…`). *Why:* M4's and M5's pass criteria at browser
    level (§23), §26's acceptance criteria, and §28's questions 3 (wakeups) and 5 (evidence).
59. **nixpkgs is pinned in `nix/nixpkgs.nix`, at the desktop's revision** (§21).
    `builtins.fetchTarball` of nixpkgs 4975466, named `source` so that it is the store path the
    desktop's flake input already was, with no user configuration or overlays; `shell.nix` and
    `nix/wpewebkit.nix` import it. The desktop's shell derivation stayed the same. louise-pc moved
    from its own 9ae611a (Rust 1.95) to Rust 1.98.1: its Servo is rebuilt once, and no machine
    checks the workspace's `rust-version` (1.95) any more. *Why:* both machines must build the
    same thing, and WPE WebKit's prefix refers to store paths of one revision; the desktop's
    revision kept every other build there untouched (WPE.md, "Pinned nixpkgs").
60. **WPE WebKit 2.52.6 is built from its release tarball into a plain prefix with the same
    path on both machines** (`~/.local/share/sighurt/deps/wpewebkit-2.52.6`), from a
    `nix-shell --pure` on the pinned nixpkgs (clang, Release, `-j6`), and copied with rsync. A
    `runtime` derivation listing every input is the prefix's GC root next to it, and the build
    fails if the prefix names a store path outside that closure. Flags: the WPE Platform API with
    Wayland, DRM and headless, the libwpe API, the bubblewrap sandbox with nixpkgs' WebKitGTK
    sandbox patch, GStreamer, introspection (the GIR files name the prefix's library),
    MiniBrowser; no Qt, no docs. *Why:* nixpkgs has no WPE WebKit; a Nix derivation's output
    can't move between the machines (only root is a trusted user, and changing that is the
    user's call), and building it on each costs the build twice; 2.52.6 is the pinned nixpkgs'
    WebKitGTK, so its inputs and patch apply as they are (WPE.md).
61. **WPE WebKit reaches the shell through variables of its own, never `PKG_CONFIG_PATH`**:
    `SIGHURT_WPE_PREFIX` and `SIGHURT_WPE_PKG_CONFIG_PATH`, with `LD_LIBRARY_PATH`,
    `GIO_EXTRA_MODULES` and `GST_PLUGIN_SYSTEM_PATH_1_0`, and only when the prefix is installed.
    The WPE engine's build script runs pkg-config with `SIGHURT_WPE_PKG_CONFIG_PATH` and declares
    `rerun-if-env-changed` for it. *Why:* ten crates' build scripts (`wayland-sys`,
    `yeslogic-fontconfig-sys`, `x11-dl`, …) declare `PKG_CONFIG_PATH`, so changing it, or the
    shell's `buildInputs`, rebuilds most of Servo on every machine; none declares the new
    variables (the build outputs in `target/`, rustc's env-deps, and a `Fresh` cargo run with the
    prefix present; WPE.md, "Using the prefix").
62. **WPE WebKit is embedded through the WPE Platform API** (WPE.md, "1. The embedding API"):
    Sighurt's own `WPEDisplay` and `WPEView`, GObject subclasses written with glib-rs 0.22, with
    WebKit's stock `WPEToplevel`, one per view. WebKit hands each frame to the view as a DMA-BUF
    or shared-memory `WPEBuffer`; the engine answers with `wpe_view_buffer_rendered` and
    `wpe_view_buffer_released`. The display advertises the compositor's DMA-BUF formats and main
    device and is WebKit's primary display. Not libwpe with WPEBackend-fdo. *Why:* the libwpe API
    is WebKit's legacy API (a build may leave it out since 2.51.4; the MiniBrowser left it in
    2.49.2; new embedding features go to WPEPlatform only); the buffer hand-off maps one to one
    onto the host's permits and `wl_buffer.release`, with no nested compositor and no EGL in
    Sighurt's process; it is the smaller adapter (66 C functions, two subclasses, no
    WPEBackend-fdo). Its API still changes between WebKit releases and is off by default in 2.52
    release builds: Sighurt builds WebKit itself (decision 60) and rechecks the adapter on each
    WebKit update.
63. **WPE views present on native page targets: DMA-BUF without copies, shared memory with one
    counted copy as the fallback** (WPE.md, "4. Presentation"). The presenter joins the host's
    `wl_display` with its own event queue, imports each WebKit buffer once with
    `zwp_linux_buffer_params_v1.create_immed`, and attaches, damages and commits it on the host's
    permit; frame done (`buffer_rendered`) is signalled at commit, so WebKit renders at most one
    frame ahead and the host's frame callbacks pace it. The first view picks the transport:
    DMA-BUF when the compositor has `zwp_linux_dmabuf_v1` version 4 with a main device; otherwise
    WebKit is given no DRM device, renders into shared memory, and the presenter copies each frame
    into at most 3 `wl_shm` buffers per view. A frame one pixel off the host's rounding is shown
    (WebKit floors, the host's viewport scales); a frame of an old size is dropped. Implicit
    synchronization: WebKit waits for its rendering fence before handing a frame over. *Why:*
    §3's target (no page readback, no re-upload) holds on the hardware path; §10's three signals
    stay apart (FrameReady, the host's callback, release); the fallback is visible in diagnostics
    (§26).
64. **WebKit's GLib main context runs from the owner loop through a watch thread and
    `EngineWaker`** (WPE.md, "3."). The runtime acquires the default context and splits GLib's
    iteration across pumps (check and dispatch, then prepare and query; the query's timeout is the
    pump's deadline); a thread `poll`s the queried descriptors, wakes the owner, and waits for the
    next set. Not calloop sources for GLib's descriptors. *Why:* WebKit's descriptors change every
    frame (rendering fences), and epoll registrations of descriptors GLib closes are unsafe where
    `poll` takes them afresh; the runtime needs only the `EngineWaker` every runtime gets
    (`registry.rs`); no busy polling (0 GLib dispatches and 1 loop wakeup in 5 s idle).
65. **`sig`'s executable is linked with `-Wl,--exclude-libs,ALL`**, so the C libraries
    statically linked into it stay private (proposed for `sighurt-browser`'s build script; proven
    in `wpe-coexist/build.rs`). *Why:* as Cargo links it, the executable exports its copies of
    HarfBuzz 11.2.0, FreeType 2.13.2, libpng 1.6.44, SQLite 3.51.1, mozjpeg and SpiderMonkey's
    `getenv`/`setenv`/`abort` (today's `sig`: 1 075 symbols), and shared libraries bind into them
    instead of their own versions: 1 524 bindings in `wpe-coexist`, 220 from WebKit's library and
    445 from libsqlite3's own internal calls (`LD_DEBUG=bindings`). That mixes two versions of a
    library on the same objects, in `sig` today (libass, fontconfig, HarfBuzz) and in WebKit's UI
    process. With the flag: 1 export, 0 bindings, every check passing. Servo using system
    libraries was rejected (HarfBuzz is bundled unconditionally by `servo-fonts`; a Servo
    rebuild; the other libraries would remain), and `RTLD_DEEPBIND` was not needed.
66. **JavaScriptCore in Sighurt's process stays off signals** (amends 26): before WebKit is first
    used, the WPE runtime sets JavaScriptCore's `usePollingTraps = true` and
    `useWasmFaultSignalHandler = false` (`jsc_options_set_boolean`) and fails to start if they
    don't hold. A web process that dies is `ViewFailed`, and a reload starts a new one. *Why:*
    WebKit keeps a JavaScriptCore VM in the UI process (script results are `JSCValue`s); its
    `SIGSEGV`/`SIGBUS` handler blocks every signal while it chains to the next handler, and
    Wasmtime 36 leaves its handler with `longjmp`, which keeps that mask, so the next Wasmtime trap
    is a blocked `SIGILL` that kills the process (reproduced, with a core dump). Options are per
    process: pages keep signal-based traps and fast Wasm memory in the web processes. Crash
    containment comes from WebKit's own process model (WPE.md, "Process model"), not from
    Sighurt.
67. **The configuration stays at version 1 and is checked against the build** (extension-api.md,
    decision 1, as far as its steps 1–4 go; amends 21, 28 and 41). New and optional: `[input]
    keymap` (default `bindings`, applies live), `[keymap.<name>]`, `[ui] chrome` (default
    `standard`, read when `sig` starts; a reload that changes it gets a notice saying so), `[ui]
    font` and `font-size` (checked, handed to the chrome in its theme), and `[chrome.<name>]`.
    `Config::parse(user, &Environment)` checks the whole file in one pass: each keymap's and
    chrome's table with its own check (problems prefixed `[keymap.x]` or `[chrome.x]`, in the one
    list; an unused table is still checked), and the `[ui.colors]` names of the build's chrome
    (`sig` no longer checks them itself). A table for a keymap, chrome or engine (`[routing.x]`,
    an `[engines] enabled` entry) that the build doesn't have is accepted with a notice naming
    what it has, and so is a key table no keymap reads; only the user's file gets notices, and
    the core shows them (`Effect::Notice`) at start and on each valid reload.
    `[keymap.bindings]` is an error pointing to `[keys]`. Implementations get their tables as
    `sighurt_api::settings` values, taken from the parsed TOML directly, since serde turns dates
    into strings; dates are refused. *Why:* the user's request to make more configurable, §21,
    and extension-api.md §1.1 and §1.11: every version 1 file keeps its meaning, and one file
    serves builds with and without an implementation.
68. **The keymap and chrome APIs** (extension-api.md, decision 5; amends 18 and 40). The keymap
    API is `sighurt_api::{settings, keymap}`, `input::KeyboardFocus` (replacing
    `sighurt_core::Focus` and `sighurt_ui::Focus`) and `commands::CommandSet`. The core holds a
    `Box<dyn Keymap>`, `bindings` included, and keeps the rule that a taken press takes its
    release and repeats whatever the keymap says: keymaps decide fresh presses and repeats of
    what they took, and `RunThenPass` routes the press by the focus after the command. The core
    tells the keymap the context when it changes and resets it when the window loses the
    keyboard; a changed indicator redraws the chrome; a reload configures the same keymap
    (keeping its state) or replaces it (taken presses stay taken). The chrome API is
    `sighurt_ui::extension` (`Chrome`, `ChromeEvent`, `ChromeAction`, a `ChromeLayout` of up to
    8 named surfaces with input areas, `ChromeKind`, `Theme`, `contained`); sighurt-ui's chrome
    is `Model` behind the `standard` chrome, and `UiAction` became `ChromeAction`. A tab click
    is `SelectTab(TabId)` or `CloseTab(TabId)`, which the core runs as `tab.select` or
    `tab.close` with the tab's number at that moment; a tab that is gone does nothing. `sig`
    picks the chrome from `[ui] chrome` at startup (`registry::CHROMES`; `KEYMAPS` stays empty
    until a keymap crate exists), drives it through the trait, keeps one SHM target per surface
    name (a listed one at its rectangle clipped to the window, its input area clipped to it; one
    no longer listed hidden at its last rectangle, clipped), contains every snapshot string to
    the bounds of extension-api.md §2.6 (`Snapshot::contain`), gives the host's keyboard focus to
    the chrome's text-field surface or the chrome surface at the page's rectangle, and counts
    paints and peak buffers by surface name. There is no stability promise. Left out until
    something uses them: `Value::as_f64` (nothing reads a float) and `TabSnapshot::engine`
    (neither the standard chrome nor the line chrome shows it); chrome commands
    (`ChromeEvent::Command`, `Command::Chrome`) come with step 5, and `CommandSet` already names
    a chrome's actions in its errors. *Why:* the user's request for "a tiny api that makes it
    possible for other people to program their own implementations"; §4, §8 (input regions),
    §13 and §28's first two questions: the keymap's state is the keymap's, taken presses the
    core's, surfaces the chrome's to lay out and the host's to validate, and a late tab click
    still names its tab.
69. **WPE navigations and history come from WebKit's back-forward list** (`sighurt-engine-wpe`,
    amends 12's attribution rule for WebKit). WebKit's GLib API gives navigations no ids, so the
    browser's latest request WebKit hasn't started takes the next `load-changed` STARTED, or ends
    as a same-document commit on a new list entry or, after the list moved for it, when
    `is-loading` turns false; every other load and the page's own same-document navigations
    (`uri` changing while nothing loads) get the adapter's ids. A commit's `HistoryEffect` comes
    from comparing list snapshots, taken inside WebKit's signals, by entry identity: the same
    current entry is `Replace`, an existing one `Traverse`, a new one after the old current
    `Push`. A request stays pending when WebKit merely drops its marker of a pending request (two
    requests in a row). Failed loads show no WebKit error page. *Why:* §16 ("the engine owns the
    truth of its history"; nothing guessed from URLs); the sequences WebKit 2.52 actually emits,
    recorded in probe runs (WPE.md, "What the engine adds to the prototype");
    `navigation::tests`, `engine.rs`.
70. **WPE's requests go through the service API and fail closed.** Permissions (geolocation,
    camera and microphone, screen capture), file pickers, downloads and the clipboard are
    `ServiceRequested` for the committed document, at most 16 per view; WebKit's request objects
    are refused when dropped (unanswered, or at a new document). WebKit's clipboard keeps no page
    data: a copy is `ClipboardWrite`, a paste that finds nothing asks `ClipboardRead` and, once
    answered, is run again with the text granted for one second (the page sees an empty paste
    first; WebKit's clipboard is synchronous and one per process). A download is WebKit's
    download cancelled before writing and handed to the browser by URL. New windows and other
    schemes are `OpenRequested`; HTTP authentication, context menus and fullscreen are refused;
    WebKit's own GeoClue position provider is refused (no position service exists). *Why:* §12,
    §17 and CLAUDE.md's security rules: the core decides, the executable performs, nothing
    succeeds silently; the evidence is `engine.rs` and window-checks (copy and paste through the
    Wayland clipboard).
71. **WPE input methods go through `WPEInputMethodContext`**, which the Platform API offers:
    WebKit's focus, caret, surrounding text and purpose become `TextInputChanged` (never a
    password's text), the host's updates WebKit's own signals, and key events are never
    filtered. A field is reported once WebKit has given its caret, because wlroots latches a
    text-input session's features at enable: a first report without surrounding text kept the
    text from the input method for the whole field (seen in `engine.rs` before the change). The
    host could re-enable when surrounding text first appears; that is the host's to decide.
    *Why:* §12 ("implement preedit, committed text, surrounding text ... where available");
    `ime::tests`, `engine.rs` with a real input method.
72. **One WPE runtime per process, with a locked profile and an explicit shutdown.** A second
    `WpeRuntime::new` is refused (WebKit's UI-process state and the primary display are global).
    The profile is a persistent `WebKitNetworkSession` in `WpeConfig::profile` under
    `{profile}/lock`, ephemeral when locked by another process or unset. `shutdown` closes the
    views in the proof's order, lets GLib finish, and disconnects the engine's handlers from
    WebKit objects that outlive it (the default context's geolocation manager is finalized at
    process exit, where a glib-rs closure made on another thread aborted the test process).
    `experiments/wpe-engine` is deleted; `wpe-coexist` links the crate. *Why:* §20 (explicit
    ownership, nothing left to `Drop` order); decision 26's profile rule, as for Servo.
73. **WebKit's GLib context takes up to four turns per pump while something is ready at once**
    (amends 64). WebKit often wakes its own context, or leaves a source ready, while it
    dispatches (its run loop's zero-delay work); a turn on the owner costs less than the watch
    thread waking the owner for another loop iteration. `GlibLoop::iterate` checks and
    dispatches again, at most four turns, while `prepare` says a source is ready or a queried
    descriptor is ready at once (a zero-timeout `poll`), then returns `Pending { deadline: None }`
    as before if work remains. *Why:* §19 ("if processing generates immediately runnable work,
    arrange another iteration") at the lowest cost, with the pump still bounded; measured with
    temporary counters on one animated view (DMA-BUF, desktop): loop wakeups per frame 5.1 to
    3.5, the watch thread's wakes 3.25 to 1.6, GLib dispatches (1.65) and pacing (16.7 ms
    median) unchanged; in `window-checks.sh` 5.8 to 4.0 per frame, idle still 1 wakeup in 5 s.
74. **Chrome commands, `page.send-key`, the modal keymap, the mouse's side buttons and scroll
    speed** (extension-api.md, decisions 4, 5 (its proof keymap) and 6, as far as its steps 5, 6,
    7 and 10 go; amends 27 and 28). (1) `chrome.<action>` is `Command::Chrome(action)`, the action
    kebab-case ASCII of 1 to 32 characters with no argument (`CommandError::InvalidChromeAction`
    otherwise). `Command::NAMES` gains only `page.send-key`, since a chrome's actions are its own,
    and `Command::name` is `chrome` for all of them. A configuration's are checked against the
    selected chrome through `CommandSet`; the core hands every one on as `Effect::ChromeCommand`
    without checking it, and `sig` checks it against the chrome it runs, since a command typed
    after `:` is parsed with no chrome to check against. (2) `page.send-key` holds a `SentKey`:
    the modifiers, the W3C key and the evdev code. It names a key as a keystroke of the
    configuration does, but only a named key whose W3C name is also the code of a key that types
    nothing on common layouts and is neither one of a pair nor on the keypad (`down`, `pageup`,
    `enter`, `f5`, `BrowserBack`), or `space`: what a character means depends on the layout. Its
    press types " " for space unless Control or Super is held, and nothing otherwise. The core
    sends the press and the release back to back on the seat whose keyboard it heard last, only
    while the page has the keyboard, and only a key press that runs it is the page's activation.
    (3) The side buttons are `BrowserEvent::Button { view: Option<ViewId> }`, which `sig` sends
    for every Back and Forward event wherever the pointer is; one that comes as
    `BrowserEvent::Pointer` takes the same path, so the old behavior holds by configuration and
    `the_mouse_back_button_goes_back` is unchanged. The core keeps the presses it took per seat
    and takes their releases even after the binding changes; an unbound press over the shown view
    is the page's like any button (activation, the keyboard), anywhere else it goes nowhere. The
    built-in file binds `back` and `forward` to `page.back` and `page.forward`, and sets `[input]
    keymap = "bindings"` and `scroll-speed = 1.0`, so `[input]` and `[input.buttons]` merge key by
    key and `""` unbinds a button. (4) `scroll-speed` multiplies the scrolling the core hands a
    page: pixels as they are, a wheel's 120ths rounded but never to 0; the chrome's own scrolling
    is untouched. (5) The modal keymap follows §2.5, and decides what it left open: `start` is
    required; a mode's name is 1 to 32 lower-case letters, digits and dashes; two bindings that
    apply in one mode (its own and `always`'s) may be neither the same keys nor one the start of
    the other; `always` follows the rule of `pass` modes (no sequence starting with a key that
    types), and while the chrome has the keyboard only its keys that don't type apply, so the
    address line gets every character; any change of context ends an unfinished sequence; a reload
    keeps the mode while the table still has it; text fields switch modes only when `typing` is
    set, and the chrome taking the keyboard in between changes no mode; `{ run, pass = false }` is
    a plain command. *Why:* the user's request for configurable keys and UI through a tiny API;
    §12 (a taken press or button takes its release, whatever the configuration does meanwhile),
    §21 (validated once, applied live), §26 (sequences need no timer, nothing ticks) and §28's
    first question: the mode and the unfinished sequence are the keymap's, taken keys and buttons
    and where the keyboard is the core's, a chrome's actions the chrome's, and which chrome runs
    `sig`'s.
75. **The standard chrome's options and fonts, the line chrome, and addresses shown decoded**
    (extension-api.md steps 5, 8, 10 and 15–17 on the chrome's side; amends 18 and 20). (1)
    `[chrome.standard]` takes `tabs` (`top`, `left`, `hidden`), `status` (`strip`, `overlay`),
    `buttons` and `compact`, all live; `chrome.toggle-tabs` switches between the configured tabs
    and none (none and the top for `hidden`) and stays switched across reloads. (2) Every size is
    today's times `font-size` / 14, rounded half up; compact is a 32 px strip with 28 px tabs and
    a 36 px toolbar with a 28 px address field; the text styles scale the same way, and the
    address field's text sits on whole logical pixels, as its caret rectangle does. Nothing is
    measured for the standard chrome's layout (decision 21 stands); the line chrome measures
    text within its one line. (3) The tab list on the left is 220 px wide, at most half the
    window; it shows whole rows, scrolls a row at a time (3 a wheel notch), ends with the new-tab
    button, and a switch to a tab out of view scrolls it into view. (4) The status overlay is half
    the page wide, at least 200 px and at most the page, as tall as the strip, listed only while
    there is status text, with no input region, and the page keeps its size. (5) Amends 18: the
    painter paints a surface by name (`CpuPainter::paint(model, surface, ..)`), not whatever lies
    in a rectangle, since the overlay lies over the page area, whose buffer would otherwise hold
    the status text and show it stale once the overlay goes. A chrome reports repaints only for
    the surfaces it lists. (6) Amends 20: `[ui] font` names a family, matched without regard to
    case; one that isn't installed leaves the text in the first installed family of decision
    20's list, with a warning in the log, and a new family drops the shaped text. `Canvas` and
    `Pen` (a buffer checked against its metrics, the glyph cache, ARGB8888) are split out of the
    painter, and `Fonts`, `TextStyle` and `ShapedText` are public: with `TextEditor` they are
    the helpers of the chrome API, which `sighurt-chrome-line` uses and nothing of the core, the
    host or an engine. (7) A committed address is shown decoded where that is safe
    (`readable_url`): percent-encoded UTF-8 in the path, query and fragment, but never ASCII
    (`%2F`, `%25` and `%20` stay), whitespace, control, bidi or invisible formatting characters
    (the lists Firefox and Chromium keep encoded) or padlocks, and never the scheme or host
    (`xn--` stays). The shown form, typed back, parses to the same address, upper-case hex
    aside. Both chromes show addresses and hovered links this way; the snapshot keeps the
    committed URL. (8) The side buttons are not the chrome's (decision 74). (9) The standard
    chrome shows the keymap's indicator at the address field's right end. *Why:* the user's
    request ("improve the possibilities to configure things", a tiny API others can implement),
    plan §8 (an overlay's input region covers only what it should receive), §13, §17 (page
    text and addresses shown contained, the address line not spoofable), §26 (no repaint
    without a change, nothing ticks) and §28's first question: what is shown and where is the
    chrome's, which surfaces exist the host's to validate.
76. **Zoom, search keywords, `page.open-in` and chosen views, engine settings, the download folder
    and session restore** (extension-api.md decisions 1, 3 and 6, as far as its steps 9, 11, 12,
    14 and 18 go; amends 28 and 67). (1) `zoom` (0.5 to 3, live) is the zoom of every new tab,
    a page's pop-up tabs included, and what `page.zoom-reset` returns to; open and restored tabs
    keep theirs. (2) `[keywords]` maps names of 1 to 32 lower-case letters, digits and dashes (not
    `localhost`, so never a host or a URL) to http(s) templates. When the first word typed (or
    given to `page.open`) is one, the rest goes where `{}` is, encoded as a search is; a template
    without `{}` is used only for the keyword alone, and "gh servo" is a search (the design left
    it open; this way nothing typed is dropped). Input with `://` or starting with `sig:`, `data:`
    or `about:` is never a keyword use; keywords come before paths and host names. (3)
    `page.open-in <engine> [address]` is `Command::PageOpenIn { engine, address }`; the name's form
    is checked when it is parsed (`CommandError::InvalidEngine`), the build and `enabled` when it
    runs, with the tab's error as for a typed address (a `sig:` page, an engine the build lacks,
    one not enabled, a scheme it doesn't open). Without an address it opens the tab's committed
    address, else the one loading, else the one that failed. It is a navigation of the tab with
    the user's explicit choice (decision 29: a new segment, back returns). (4) A view is chosen
    (`View::chosen`) when the user opened or last navigated it with an explicit engine; a user's
    navigation without one unchooses it, the page's own (`OpenRequested`) leaves it as it is.
    Nothing reads it before step 13; records don't keep it. (5) `[engines.<engine>]` holds a
    neutral vocabulary read from one table in the core (`ENGINE_SETTINGS`: `user-agent`, 1 to 512
    printable ASCII characters, since Servo unwraps its parse as a header; `storage`, `profile` or
    `ephemeral`), checked against what the registry declares each engine honors
    (`Environment::engine_settings`: Servo both, Wasm `storage`, the demo engine none; WPE adds
    its line). Setting what an engine can't honor is an error naming the engine and what it
    honors; a table for an engine the build lacks is checked for its form and gets the notice;
    the old format's `command`, `schemes`, `extensions` and `mime` get the hints of
    extension-api.md §1.11. Every runtime starts with the settings of the configuration `sig`
    started with (`Registry::start_at_launch`), whenever it starts, so a reload that changes them
    gets a notice that they apply at restart. (6) Servo: `user_agent` replaces the adapter's
    Firefox-like string, process-wide (the header and `navigator.userAgent`); `ephemeral` is no
    profile. Wasm: `ephemeral` puts the key-value store in a directory of the runtime's own,
    `$XDG_RUNTIME_DIR/sighurt-wasm-*` (mode 700, made when the runtime starts), and caches no
    compiled modules; `sig` deletes the directory at the end of its shutdown, after the
    downloads' grace, since a guest still finishing its last call when the runtime shut down
    could write there again. No temporary module cache, unlike the design: a compile that outlives
    shutdown would write it again, and it would record which apps ran. (7) `BrowserEvent::
    ConfigReloaded` carries `Result<Box<Config>, ConfigError>`: the configuration grew past
    clippy's bound for an enum variant. (8) `[downloads] directory` is an absolute path or `~/…`,
    expanded by the core with `Environment::home_dir`, read at each download; the download's
    thread makes the folder, and failing to fails the download with its status line and no file.
    (9) `[session] restore = false`: `sig` reads no session at start and writes none, leaving the
    file as it is; turned on while `sig` runs, it saves the tabs after the usual delay. *Why:* the
    user's request ("improve the possibilities to configure things"), plan §16 (an explicit user
    engine choice wins), §17, §20 (shutdown order, what outlives the process), §21 (validated
    once, live where possible, restart for engines) and §28's first question: each setting has one
    owner (`zoom` and keywords the core's, engine settings the engines' made by `sig`, the folder
    and the session file `sig`'s), and what an engine honors is the registry's to say.
77. **Host rules, and links that follow the routing** (extension-api.md decision 2, as far as its
    step 13 goes; amends 28, 53 and 57; settles 55's open item about links). (1)
    `[routing.<engine>] hosts` takes host names and IP addresses, and `*.name` for every host under
    a name but not the name itself, normalized as the `url` crate normalizes a URL's host (so a
    pattern means what the hosts it is matched against mean); a pattern belongs to one engine. The
    router tries them after an origin's rule and before the default engine, the most specific
    first: an exact host, then the longest wildcard. (2) An engine asks before it performs a
    navigation its page started that it would load itself (`EngineEvent::NavigationRequested`,
    with the asking document and a `RequestId`), holds it until `EngineCommand::AnswerNavigation`,
    at most 16 per view (beyond them, it goes ahead without asking), and denies what it still holds
    when the view closes, its document is replaced or gone, or the runtime shuts down; a late
    answer does nothing. (3) The core answers every one at once: denied for a document its tab
    doesn't show and for what no page may open (`sig:`, `file:` from a web page, decision 41's
    rule, checked here too so that a hand-off never opens what a page may not); allowed for a
    chosen view (decision 76); otherwise denied and opened in the tab as routing says only when
    routing gives the URL to another engine that can open views now and the user clicked or
    pressed a key in the page within 5 s, which that uses up (decision 30's activation, shared with
    pop-ups: one click, one tab or one hand-off); allowed in all other cases. Where the design said
    "another enabled engine", the core also requires the engine to be in the build and working:
    a link to a host claimed by an engine this build lacks (one file, several builds) or that
    stopped stays in its engine instead of becoming an error page. A URL longer than 2 MiB, which
    the core keeps nowhere, is allowed in place. (4) Servo: Servo's `NavigationRequest` is held in a
    wrapper that denies it when dropped, since Servo allows one dropped unanswered; nothing
    dropped by mistake goes ahead. Servo 0.5 carries out the browser's own reload as the page's
    navigation to its address (`Location::reload` → `schedule_navigation`), so the request that
    follows the adapter's `reload()` for the current address goes ahead without asking (a reload
    is never handed off). Navigations to other schemes, and to `file:` from web pages, are still
    denied and handed over as `OpenRequested` (decision 53). The time from Servo's request to the
    answer is logged (`servo-timing navigation-answered`): 0.08–0.20 ms in `sig`. (5) Accepted Servo
    0.5 limits, recorded with 55 and 57: a navigation doesn't say which frame it is from, so a
    frame's navigations are asked about too; they stay in Servo unless the user clicked or typed
    in the page within 5 s, so a click on a link inside a frame that goes elsewhere moves the
    whole tab. While a request is held, Servo's constellation drops another navigation of the same
    frame. Only the URL is handed over: a form's POST data and the referrer stay behind. *Why:*
    the user's request (more configurable: which sites open in which engine), plan §16 (routing
    without a probe; an explicit user choice wins; engines own their navigations but not the
    browser's routing), §17 (pages get nothing by themselves: an activation, used up), §28's first
    question (routing policy stays in the core; which schemes an engine loads stays in the engine)
    and second (a late answer names its request and document); extension-api.md §1.4.
78. **WPE WebKit is one of `sig`'s default engines, for the sites the configuration gives it**
    (amends 1, 26 and 65; completes 72 and 77 for WebKit). (1) `sighurt-browser`'s `default`
    features are `engine-servo`, `engine-wasm` and `engine-wpe`; `[engines] default` stays
    `servo`, so WebKit opens only what `[routing.wpe] hosts` claims and what `page.open-in wpe`
    asks for, and links between them follow decision 77. Without the WPE prefix the engine's build
    script stops the build with `cargo::error` lines saying how to install it and how to build
    `sig` without it (`--no-default-features --features engine-servo,engine-wasm`). (2) `sig`'s
    build script links every target with `-Wl,--exclude-libs,ALL` (65, now built: 1 symbol
    exported, no library binding into `sig`) and an RPATH from `DEP_WPEWEBKIT_RPATH`. (3) The
    registry's `wpe` entry honors `user-agent` (every view's `WebKitSettings`) and `storage` (a
    persistent network session in `{data_dir}/sighurt/wpe` under its lock, decision 72, or an
    ephemeral one); its renderer line is `hardware` on DMA-BUF and `fallback` on shared memory,
    whose copies are its page readbacks. (4) Amends 26: `sig` sets `JSC_SIGNAL_FOR_GC=12`
    (SIGUSR2) at the start of `main`, before any thread exists, unless the environment names a
    signal; JavaScriptCore's thread-suspension handler otherwise takes SIGUSR1, `sig`'s
    diagnostics signal, and a SIGUSR1 then suspends the thread that receives it with nobody to
    resume it (found by `engines.sh`: `sig` stopped at its first diagnostics request).
    JavaScriptCore logs that it doesn't know the variable as an option of its own, once per
    process; WTF reads it all the same. `GIO_EXTRA_MODULES` and `GST_PLUGIN_SYSTEM_PATH_1_0` stay
    `shell.nix`'s (`sig` warns when they are missing), as `LD_LIBRARY_PATH` does. (5) The WPE
    adapter asks (`NavigationRequested`) about a link or a GET form the user clicked, by WebKit's
    navigation type and user-gesture flag, not a redirect, and holds WebKit's policy decision in
    a wrapper that ignores it when dropped (WebKit uses a decision dropped unanswered), at most
    16 per view, refused at a new document, a crash, close and shutdown. Everything else goes
    ahead in WebKit without asking: WebKit's policy decision doesn't say which frame navigates,
    and a frame a click handler makes looks like a script's navigation after a click (type
    "other", a gesture; probed), so scripts' navigations stay in WebKit even after a click; a POST
    form stays, since a hand-off carries only the address. A link clicked inside a frame is asked
    about and moves the whole tab when routing gives it elsewhere, as in Servo (77). *Why:* the
    user's request ("add in another engine backend for WPE webkit ... to increase short term
    compatibility, servo is still the long term goal. Make it work"); plan §16 (routing without a
    probe; the engine owns its navigations), §17 (a page moves the tab only with the user's
    click), §18 and §21 (one build with every engine; process-wide setup is the executable's),
    §26 (no copy on the display path; measured in `engines.sh`) and §28's first question (which
    navigations are the user's is the engine's knowledge, routing the core's, the process's
    signals `sig`'s).
79. **M7's comparison is one interleaved session under the pinned compositor, and the
    benchmark builds the rewrite with the pinned Rust** (amends 49). `bench/run` takes several
    builds and runs all their workloads in one random order per round, each run holding the
    heavy-job lock alone (`--lock-runs 1`), so drift falls on every build alike and other agents'
    short jobs fit in between; each build keeps its own set. `tools/headless-sway` and the harness
    take sway, grim and the input tools from `nix/nixpkgs.nix` instead of the machine's
    `<nixpkgs>` (on louise-pc that was a different sway 1.12 build), and every set records the
    compositor's store path and the pin. Every run gets its own `XDG_STATE_HOME`: the rewrite
    saves its tabs there and restores them beside the ones it is asked to open, which in a trial
    made the `home` run measure the previous run's CSS animation; a run that ends with other tabs
    than it opened is an anomaly. `sig`'s `--diagnostics` report at exit is kept in each run
    (`exit.*` metrics). The compared runs carry no `RUST_LOG` (a debug target raises the `log`
    level for all of Servo) and no GL audit (it times every GL call); the set `rewrite-audit` has
    both. A build's parser declares what it can't measure honestly against another build
    (`INCOMPARABLE`: GPUI's key-driven draws, `sig-servo`'s navigation time), and `bench/compare`
    leaves those rows out with the reason. `bench/pipe-cost` measures the baseline's frame
    transport alone. `bench/rewrite/build.sh` puts the pinned nixpkgs' `rustc` and `cargo` first
    on `PATH`: `shell.nix` brings no Rust, and louise-pc's own is 1.95, older than the
    workspace's `rust-version` (1.98), so `tools/heavy cargo build` of the workspace fails there.
    *Why:* the same compositor, driver and toolchain for both builds, measured in the same session
    (the task's fairness requirements), and what the trial runs found; the September baseline
    measured again this way differs from its first set in nothing after the false-discovery
    correction.
80. **Stop can't stop a Servo navigation still waiting for its response: an accepted Servo 0.5
    limit** (settles what decisions 57 and 58 left open; M4's "Reload and stop"). Servo 0.5 has no
    embedder call that cancels a top-level navigation whose response hasn't come (its `WebView`
    has `load`, `reload` and traversals, no stop), and the page's `window.stop()` aborts only the
    current document's own fetches (servo-script 0.5 `Window::stop_loading`). No adapter
    workaround is correct: a load asked for while the navigation is pending is dropped by Servo
    (57 (2)), and going back or reloading after the commit would change history the user didn't
    touch and still fetch the page. So `page.stop` in Servo does what Servo can: it cancels a
    navigation the adapter still queues, gives up a load that has shown no sign of life for 5 s
    (the way out of a 204), and stops the document's loading (58 (1)); a navigation already waiting
    for its response commits when the response comes, with its id. `engines.sh` `servo` logs that
    case as INFO and E1's `engine.rs` pins it, so a Servo that can cancel shows up as a test
    change. WPE WebKit's Stop does cancel such a navigation (`sighurt-engine-wpe/tests/engine.rs`:
    "Stop ends the navigation", `Cancelled`, the document stays), so a site where it matters can
    be given to WPE. Revisit with a Servo version that can cancel a pending navigation. *Why:* §23
    ("a clearly unsupported feature is better than a claimed feature that only works by
    accident") and STATUS's rule that a criterion that doesn't hold is decided in this log.
81. **The documents and CI describe the rewrite now, and the release workflow is gone** (amends
    plan §23 M7's last step, which waits for M7 to update them; the user asked for documentation
    of the actual state this wave). README, DOCS, SECURITY, CONTRIBUTING, ROADMAP and CLAUDE.md
    describe `sig` as it is: in-process engines with no IPC (and so no sandbox claim), WPE WebKit
    beside Servo and Wasm, the configuration, the command table, and how to write a keymap or a
    chrome (the README's keymap example was compiled and tested against `sighurt-api` in a crate
    of its own). CI checks what builds without Servo and WPE WebKit: `ci.yml` leaves out
    `sighurt-engine-wpe` and `wpe-coexist` (the runners have no WPE prefix) and checks `sig` with
    the demo and Wasm engines, the modal keymap and the line chrome; `servo.yml` checks `sig` with
    every feature but `engine-wpe`. `release.yml` is deleted rather than fixed: everything it
    built is gone (`sighurt-ui`'s `sig`, `sig-wasm`), it targeted macOS (Sighurt is Wayland-only),
    its version bump reads the version from `sighurt-ui/Cargo.toml`, which now says
    `version.workspace = true`, and edits per-crate `version` lines that only the SDK still has;
    and a release of today's `sig` needs a packaging decision nobody has made: its default build needs
    the WPE prefix (not on GitHub's runners) and runs only with `shell.nix`'s libraries and an
    RPATH into `~/.local/share/sighurt/deps`. `sighurt-browser/tests/engines.sh` builds `sig` with
    its default features plus `keymap-modal` and `chrome-line`, which only its `showcase` scenario
    selects, and takes wl-clipboard from the nixpkgs pin. *Why:* the user's request ("Continue to
    optimize and test to make sure it is as good as it can be"), §23 (documents and CI that
    describe the actual architecture) and §28's fifth question: a release workflow that can't
    work is a claim without evidence.

82. **A page moves its tab only for the link the user pressed, never over the user's own
    navigation, and an engine the build lacks takes nothing** (the wave's reviews; amends 30, 67,
    76 and 77; extension-api.md's changelog records it). (1) At each press of a pointer button in
    a page the core keeps the page's status text, the hovered link (`View::link`; a key press
    clears it), and decision 77's hand-off happens only when the `NavigationRequested` URL is
    that link (as the `url` crate parses both), within decision 30's 5 s, using the activation
    up. So a frame's or script's navigation right after a click elsewhere, a link opened with the
    keyboard, and a form stay in their engine; a link clicked inside a frame still moves the
    whole tab (77 (5)). The 5 s window is kept rather than the review's 1 s: the URL match closes
    the hole (an ad or sandboxed iframe can send the tab only where the user pressed), and a slow
    press mustn't miss. (2) A switch the user started (a typed address, `page.open-in`, back or
    forward into a record) can't be cancelled or replaced by the page it leaves: while it is
    pending, the page's `OpenRequested(CurrentView)` does nothing and its hand-off is denied with
    nothing opened (`Switch::by_page`). A switch a page started may be replaced by the page or the
    user. (3) The routing rules of an engine the build lacks are checked (form and conflicts) and
    left out of `Config::routes`, so what they claim goes to the default engine, typed, restored
    or clicked alike, and the notice says the rules are unused; this replaces 77's "a link to a
    host claimed by an engine this build lacks stays in its engine". `[engines] default` in the
    user's file must name an engine of the build (a problem that lists them); the built-in
    `servo` isn't checked, so a build without Servo still starts. `page.open-in` such an engine
    still says it isn't in the build. (4) A tab's error is shown in the status strip on a `sig:`
    page too; only a tab with nothing to show draws it in the page area. *Why:* the reviews
    showed a page cancelling the user's switch to another engine's site, or replacing its
    address, any frame's script moving the tab after any click (Servo 0.5 asks about every
    frame), decision 67's "one file serves several builds" broken for routing, and errors on the
    home page invisible; plan §17 (pages get nothing by themselves; trustworthy UI), §16 (the
    user's explicit choice wins). Evidence: "Review fixes".
83. **A Wasm app's downloads are the browser's, and the download folder and names are safe**
    (amends 25 and 76; settles 76's open item and the gpui-baseline bug the security review
    found: a guest's file name went into `Path::join` uncleaned, so a guest could create any new
    file the user could, `~/.config/autostart` included, with no click). `api_download_data`,
    `api_download_url` and `api_canvas_print_pdf` queue `Service::Download` (`Data` or `Url`, the
    guest's name as the suggestion) in the document's `HostState::downloads`, at most 4 or 64 MiB
    waiting and none from a worker (each refusal is -1 to the guest and a console line); the view
    hands them to the core as `ServiceRequested` once the call has returned, with the document's
    generation and the app's origin. The core throttles them per tab (decision 15) and `sig`
    saves them as any download: `[downloads] directory`, a unique name made with `create_new`.
    The engine writes no file and starts no thread; the guest's 0 means the browser has the
    request. `sig`'s download folder is the configured one, else the desktop's, else
    `~/Downloads`, never the home folder; `sanitize` keeps the last path component, drops control
    and Unicode format characters (Cf: bidi controls, zero-width and tag characters) and trims
    dots and whitespace from both ends, as Firefox and Chromium do. Page downloads still need no
    activation: a download the user typed the address of has none, and each download shows its
    own status line. *Why:* SECURITY.md's scope (files written outside the download folder), plan
    §17 (the core decides, the executable performs) and CLAUDE.md's rule to bound what a guest
    can make the host allocate. Evidence: "Review fixes".
84. **WPE WebKit is opened when first used, its web processes end with the last WPE page, and it
    leaves a page that asks to stay** (amends 62, 64, 72 and 78). (1) The crate links nothing of
    WebKit: its build script hands the library's path to the crate, and `WpeRuntime::new` opens
    it (`ffi::load`: `dlopen`, `RTLD_NOW | RTLD_LOCAL`) and finds the 114 functions the adapter
    calls through a table; every `ffi` function keeps its name and signature and panics before
    `load`. A `sig` session that opens no WPE page maps none of WebKit or the 72 libraries only it
    needs (GStreamer, libsoup, ICU, flite, …); the RPATH to the prefix and `DEP_WPEWEBKIT_RPATH`
    are gone (the library finds its dependencies through its own RPATH). This answers the
    review's threat to M7's figures (3c510fe had no WPE); building WebKit without speech
    synthesis was the alternative, and would have removed only flite. (2) The views get a
    `WebKitWebContext` of their own, made with the first view and ended with the last, with the
    document-browser cache model set before it is made: WebKit's default context keeps a closed
    page's web process up to 30 minutes for its site (its process cache, sized when a context is
    made from the model then), and after a cross-site navigation a prewarmed spare that only the
    context's end shuts down. The network process stays with the runtime: it holds the session's
    cookies, an ephemeral session's only copy. (3) WebKit's `script-dialog` for
    `BEFORE_UNLOAD_CONFIRM` is answered "leave", as Servo 0.5's default is: WPE's own answer
    (stay) cancelled the browser's `Navigate`, `Reload` and `Traverse` inside WebKit with no
    event once the user had touched the page, so the navigation stayed pending for ever.
    `alert`, `confirm` and `prompt` keep WPE's default (closed, cancelled). (4) The GLib watch
    thread is woken by the condition variable alone while it is parked there, and drains its
    interrupt only when it fired: two syscalls less per new set; context switches unchanged.
    (5) A hidden WPE page that animated keeps one thread of its web process waking about 120 times
    a second (WebKit's own; measured, not fixed); `engines.sh` bounds the tree in that state.
    *Why:* the reviews' findings; plan §21 ("a linked optional engine need not initialize until
    first use"), §26 (memory and wakeups measured across the tree), §20 (every accepted command
    ends in events: the engine contract) and §28's third question. Evidence: "Review fixes".
85. **A tab keeps hidden views by their cost: one of an engine with a process per view is kept
    alone** (amends 29). `EngineCapabilities::process_per_view` (additive; WPE true, the others
    false) says each view is an OS process of its own. Such a hidden view counts as all of
    `RETAINED_VIEWS` (2), so it is kept only as the tab's one hidden view; beyond the bound the
    farthest segments become records, as before (the nearest page stays instant to go back to,
    the older ones reload). Servo and Wasm tabs are unchanged. Not done: evicting a hidden view
    after some time, which would free the remaining web process too but needs a clock event the
    core doesn't have (it reads no clock). *Why:* plan §27 ("hidden WebViews retain excessive
    memory: add a tested eviction policy; acknowledge reload semantics") and §16 (bounded
    retention, records reload); the review's three-views-for-one-tab case. Evidence: "Review
    fixes".
86. **`shell.nix` brings the pinned Rust** (amends 59 and 79; plan §21: pin the toolchain). The
    pin's `rustc`, `cargo`, `clippy` and `rustfmt` 1.98.1 are the shell's first, so every machine
    builds with the workspace's `rust-version` through `tools/cargo` and `tools/heavy` alone, and
    the `PATH` workarounds of CLAUDE.md's louise-pc command and `bench/rewrite/build.sh` go
    (the latter keeps one for revisions whose `shell.nix` predates this). The pin's toolchain is
    the desktop's own (the same store paths), so Servo's artifacts in `target/` stay fresh: no
    build script tracks what the shell's environment changed. *Why:* plan §21, and decision 79's
    finding that louise-pc's own Rust (1.95) can't build the workspace. Evidence: "Review fixes".
87. **Each tab names the engine its page runs in, and the chromes draw it** (amends 68, which
    left `TabSnapshot::engine` out until a chrome showed it, and 75's options). (1) It is UI
    code: `sig`'s snapshot builder (`chrome::engine`) copies the configured name of the engine
    whose view a tab shows, browser state the core already exposes (`TabSummary::content`,
    `View::engine`), into sighurt-ui's `TabSnapshot::engine`, contained to 100 characters like
    an engine row's name.
    `sig:` pages, blank tabs, records and error pages have none, and `TabSnapshot::engine_label`
    applies that rule again on the chrome's side. No engine crate, nothing of sighurt-api and no
    code of the core changed. (2) The standard chrome draws it in `text_muted` at 12 px (scaled
    with `font-size`), on the title's baseline, inside the tab right before its close button, so
    the tab's and the close button's hit targets stay as they were; the title is cut before it.
    It shows only whole, and only if it fits in half the tab's room for text, less a gap,
    whatever the title, so tabs of one width agree: in narrow tabs a cut "se…" said nothing and
    left a title of "…", and the first version, which let a short title lend the label its room,
    labelled a Servo tab titled "A" beside unlabelled long-titled ones that looked like
    sig://home's (review; `tabs_of_one_width_agree_on_their_labels`). At the address
    field's right end (before the keymap's indicator) it names the active tab's engine if it
    fits in a quarter of the field; the field's text area ends before it, and it hides while
    the line is focused. The line chrome puts it, as small and muted, at the line's end if it
    fits in a quarter of the line. `Fonts::baseline` puts text of two sizes on one baseline,
    whatever the text. (3) `[chrome.standard] engine-label` and `[chrome.line] engine-label`, true
    by default, are checked by each chrome kind and apply live. (4) The accessibility tree
    describes each labelled tab as "Engine: <name>"; the diagnostics JSON gives each tab's
    `engine`. It repaints only when a tab's engine changes, never for a frame. *Why:* the user's
    request ("for this per tab display thing make sure it is part of the UI code and not part of
    the engine code"); plan §17 (snapshot strings contained), §26 (no repaint caused by page
    animation) and §28's first and fourth questions: which engine shows a page is the core's
    state, how it is shown the chrome's, and no renderer detail reaches the core's types.
    Evidence, on this desktop (RTX 3070, headless sway, GLES2) on 2 October 2026: sighurt-ui's
    `engine_labels_stay_on_their_tabs_at_every_scale` (at 100, 125, 150 and 200 %, tabs at the
    top and on the left, compact and at 18 px, every label pixel hits its own tab and no close
    button, the close buttons' pixels hit them, clicks on a label and a close button select and
    close), `the_address_fields_engine_label_never_overlaps_its_text`,
    `the_tree_names_each_tabs_engine`, `the_engine_label_through_the_trait`,
    `a_new_engine_repaints_its_label`, `engine_labels`; six
    new golden images (`engine-tabs-100`, `-200`, `engine-compact-150`, `engine-font-18-100`,
    `engine-left-125`, `engine-narrow-150`) and the line chrome's `the_engine_label` with
    `engine-100` and `engine-typing-150`, every existing golden image unchanged; `sig`'s
    `the_snapshot_contains_what_pages_say`; and engines.sh's new `labels` scenario, 16 of 16
    (Servo, WPE through a `[routing.wpe] hosts` rule and sig://home labelled servo, wpe and
    nothing in the diagnostics and on screen; `engine-label = false` while `sig` runs; the line
    chrome's "wpe" after a restart).
88. **Sighurt is licensed AGPL-3.0-or-later; the guest SDK and the example apps stay
    Apache-2.0.** The user's request ("change the licensing to AGPL instead of the current
    Apache license … still pay respects to Oxide's licensing requirements"); the version (3 or
    later) and the SDK's exception are the user's choices. `LICENSE` is the AGPL's text,
    `LICENSE-APACHE` is Oxide's license notice (the old `LICENSE`, unchanged) followed by the
    Apache License, Version 2.0, and `NOTICE` says what came from Oxide, that Oxide's code stays
    Apache-2.0 from Oxide, and the exceptions: `sighurt-sdk` and `examples/` (`license =
    "Apache-2.0"` in each manifest), so apps built with the SDK may use any license, as with
    upstream `oxide-sdk`; `sighurt-engine-servo` is `AGPL-3.0-or-later AND MPL-2.0`; WPE WebKit's
    libraries keep their own licenses. The workspace's `license` is `AGPL-3.0-or-later`, and
    `sig --version` names the license under the Oxide attribution. *Why it may:* Apache-2.0 code
    may be included in a work under GPLv3 or AGPLv3, which keeps its notices (Apache-2.0 §4);
    MPL-2.0 allows combination with the GPL family (MPL-2.0 §3.3); and every dependency in
    `Cargo.lock` was checked with `cargo metadata` on 17 October 2026: all are under licenses
    compatible with AGPLv3 (aws-lc-sys 0.45 and ring 0.17.14 no longer carry the OpenSSL
    license; mozjpeg's IJG, ffmpeg-next's WTFPL and webpki-roots' CDLA-Permissive-2.0 are
    permissive). The only contributor outside the Sighurt contributors besides Oxide's author
    is one Oxide-era commit, under Oxide's Apache-2.0.
89. **Sighurt gets a terminal frontend; the GUI is one of two frontends** (amends 2: Sighurt was
    Wayland-only; the GUI still is). The user's request: a terminal crate, a GUI crate and a
    shared core connecting both to the engines, in one binary `sig`, with no IPC, all of
    Sighurt's own code in Rust. The design is [TUI.md](TUI.md) (Fable's design, Astra's review,
    and §8's amendments, which win). The crates: `sighurt-core` stays pure; the new
    `sighurt-runtime` (the user's name) takes the engine registry, effects, services,
    persistence and diagnostics out of `sighurt-browser`; `sighurt-gui` is the Wayland owner
    loop; `sighurt-tui` is the terminal; `sig`'s `main` parses arguments and picks a frontend:
    `--dump` prints, `--gui`/`--tui` win, else a TTY on stdout (and `TERM` not `dumb`) opens the
    terminal, else the GUI (the user's choice). *Why:* the user's request; plan §4's layering
    carried to a second frontend (TUI.md §1); decision 27 keeps the core free of I/O.
90. **The terminal shows pages with the existing engines: graphics first, then text from a
    semantic snapshot** (the user's decision; no HTML/CSS engine of Sighurt's own). Graphics go
    through the kitty and sixel protocols from CPU frames of a second, offscreen presenter per
    engine (the plan's zero-readback criterion stays the GUI's; the terminal's bound is TUI.md
    §2 and §8.6). Text comes from an optional `semantic` capability of the engine contract:
    bounded snapshots and actions tied to their `DocumentGeneration` (§3, §8.4–§8.5), produced by
    DOM extraction in Servo and WPE (Servo 0.5's AccessKit tree lacks link URLs, field values
    and actions: §8.3). *Why:* the user's decision; §8's review.
91. **The terminal's defaults: `[tui] mode = "auto"`, a small default terminal key table, and
    `--dump` as text with link footnotes** (the user's answers; the default table amends the
    rule that keys live only in the user's configuration, for the terminal only, since a fresh
    terminal session would otherwise have no way to its command line or to quit).
92. **The terminal frontend parses what the terminal sends with a small parser of its own, and
    the offscreen presenters use the GPU when there is one** (TUI.md §9). Evidence: phase 0 on
    17 October 2026. `vte`, termwiz and crossterm each miss inputs the frontend needs (APC
    replies, kitty's base-layout key and colon fields, reply classification) or own stdin
    against the calloop loop (`experiments/tty-io/RESULTS.md`, 38 tests). Servo's offscreen
    context opens surfman's Mesa surfaceless backend with the hardware adapter (on NVIDIA through
    glvnd, also with `/dev/dri` hidden; llvmpipe only where no GPU driver is present), and WPE's
    terminal presenter is its existing SHM path without a Wayland lease, bounded by acknowledging
    frames at the terminal's rate (`experiments/tui-servo`, `experiments/wpe-cpu`).
93. **The CPU frame and the semantic snapshot are part of sighurt-api** (TUI.md §10; amends 22
    and 45, which kept `CpuTarget` in the Wasm engine). One pixel format, ARGB8888, for every CPU
    target; the semantic snapshot is bounded and checked by `SemanticSnapshot::check` before a
    frontend sees it; semantic actions reach the engine only through the core
    (`BrowserEvent::Semantic`), tied to the snapshot's document, and count as the user's
    activation only when the user's input caused them. *Why:* TUI.md §8.4–§8.5 and plan §28's
    second question (a delayed action identifies its document). Evidence: sighurt-api's
    `semantic` tests (tree shape, bounds, password values) and sighurt-core's
    `a_link_activated_in_text_is_a_click_on_it`, `what_a_frontend_does_on_its_own_is_no_click`
    and `an_action_for_a_replaced_document_or_a_hidden_view_is_dropped`; clippy clean on the
    workspace and, on louise-pc, with Servo and WPE.
94. **Which engine shows a site is the user's choice, made at runtime or in the configuration;
    the browser ships no compatibility list** (the user, 17 October 2026, after chatgpt.com and
    github.com failed in Servo 0.5: "Let the user choose when the browser should use servo and
    when it should use WPE … compatibility lists are not up to the browser but rather things
    that should live in a configuration"). The mechanisms: `[engines] default` and a `--engine
    <name>` argument for the engine `sig` starts with; `[routing.<engine>] hosts` for per-site
    choices; switching a page's engine at once with `page.open-in <engine>` and a new
    `page.switch-engine` (the next web engine), bound like any command and reachable from the
    chromes; Servo's off-by-default web-platform features through `[engines.servo]` settings.
    A measured site corpus (`bench/compat/`) shows what works where and yields an *example*
    configuration in the documentation, never a default. Engines stay compiled in; switching
    opens a view in another in-process runtime (no IPC). Upgrading Servo past 0.5 (0.7.0 was
    released 5 October 2026) is tried in parallel, in a worktree of its own, and adopted only
    on measured results.
95. **`page.switch-engine` reopens the page in the next web engine, and `sig --engine` is the
    engine a run starts with** (decision 94). (1) `page.switch-engine` reopens the page the tab
    shows in the next web engine, wrapping around, in the build's descriptor order, among those
    compiled in and enabled (`[engines] enabled`). It is `page.open-in` of that engine: the same
    history, and the view is chosen the same way, so the page's links stay until an address is
    typed. A web engine opens http(s) pages. That is `Descriptor::web` in sighurt-runtime,
    copied into `Environment::web_engines`; the core does not name engines. Servo and WPE are
    web engines; Wasm and the demo engine are not. A page still loading counts, including one
    whose view is only the tab's pending switch, so the cycle continues from the engine that is
    opening it. Fewer than two enabled web engines, or a page that is not http, https or a file,
    shows a notice and leaves the page. (2) `sig --engine <name>` overrides `[engines] default`
    for the run, including every configuration reload. An engine the build lacks, or one the
    configuration does not enable, is an error at startup that names the engines available.
    `--help` documents it. The core applies the override on top of the file
    (`set_starting_engine`); it is not written into the file. (3) A click on the engine label
    at the address field's right end, or at the end of the line chrome, runs the command. The
    hit is the text that is drawn; hovering it changes nothing else, and no golden image
    changes. (4) The terminal's built-in `[tui.keys]` binds `e` to it. The windowed frontend
    still binds nothing; the default file documents the command with an example binding
    (`ctrl-alt-e`). *Why:* decision 94: which engine shows a site is the user's choice, at
    runtime and in the configuration, and the browser ships no compatibility list. Evidence:
    sighurt-core's `switch_engine_cycles_web_engines_in_descriptor_order`,
    `switch_engine_leaves_the_page_and_says_why`, `switch_engine_matches_page_open_in`,
    `a_typed_address_after_switching_engines_routes_as_after_open_in`,
    `the_starting_engine_overrides_the_default_across_a_reload`,
    `starting_engine_overrides_the_configured_default`,
    `starting_engine_names_the_engines_it_can_be`,
    `a_rejected_starting_engine_fails_the_builtin_fallback_too`,
    `the_terminal_installs_its_default_keys_and_the_window_does_not` and
    `the_built_in_table_is_the_one_documented`; sighurt-api's
    `display_gives_the_canonical_string_back` and `bad_commands_are_errors`; sighurt-runtime's
    `the_core_learns_what_each_engine_honors`; sighurt-ui's
    `a_click_on_the_address_fields_engine_label_switches_engine`; sighurt-chrome-line's
    `a_click_on_the_lines_engine_label_switches_engine`; sighurt-browser's
    `engine_is_the_engine_this_run_starts_with`.
97. **The terminal frontend shipped graphics mode first, with Servo** (the user, 17 October 2026:
    try the TUI as soon as possible, in a kitty-protocol terminal; amends TUI.md §8's phase order,
    which put a demo-engine slice and text mode first). `sig` runs in the terminal when stdout is
    one and `TERM` is set and not `dumb`, and opens the window otherwise; `--tui` and `--gui`
    override, and `--tui` without a terminal or the `frontend-tui` feature is an error (exit 2).
    The terminal writes to its fd from one place per pass, only when the previous bytes have left
    (a write source while bytes wait, no timer), so no escape sequence is ever cut. In the
    terminal, stderr (the engines' logs) goes to `$XDG_STATE_HOME/sighurt/tui.log`. The top line
    shows only the active tab, so there is no tab click yet. The end-to-end tests run the real
    `sig` from `sighurt-browser/tests/tui.rs`. *Why:* the user's request; TUI.md §8.6 and §8.8.
    Evidence: the tests named under phase 2 above.
98. **Page extraction is page behaviour in Servo, and its bounds become real budgets** (TUI.md
    §11; amends 90 and 93's wording, which promised more than a main world can give). An
    independent review (GPT-6 Astra) of `sighurt-semantic` found, to fix: traversal work not
    bounded (depth counts emitted nodes; label, text and option helpers scan without budgets;
    quadratic button folding) → iterative traversal with visited-node, DOM-depth, child and
    scanned-character budgets; a password field whose `type` throws is read as text → fail closed;
    `parse` materializes a `serde_json::Value` before the node limit → bounded visitors; the
    reverse id map grows without bound and falls back to strong references → capped, weak only;
    `Object.prototype` pollution and inherited `toJSON` reach the output → null-prototype records
    and own-property reads; actions on disabled or read-only controls, and `submit` fallback
    bypassing validation → refused. *Why:* plan §17 (page data is untrusted) and TUI.md §8.5.
99. **The crate organization of `docs/crate-organization.md` is adopted** (the user, 21 October
    2026: "Apply any suggested changes mentioned there"; the document was written with GPT-6
    Astra in a separate session). In its order: (1) the crates move into directory groups —
    `crates/` (api, core, runtime), `frontends/` (gui, tui, wayland), `ui/` (sighurt-ui),
    `engines/` (servo, wpe, wasm, demo, semantic), `extensions/` (line chrome, modal keymap),
    `sdk/`, `examples/`, `experiments/` and `apps/` (sig) — keeping every Cargo package name and
    behaviour; (2) the application supplies the engine, chrome and keymap registrations instead
    of lists fixed in sighurt-runtime and sighurt-gui, and engine-specific configuration
    validation and lifecycle move to the adapters (Servo's preference catalog leaves the core);
    (3) an example configuration outside the workspace builds its own browser with the line
    chrome, the modal keymap and a new engine name without editing the Sighurt checkout — the
    acceptance test; (4) the gaps it exposes are fixed. Separate repositories wait until there is
    a concrete benefit (the document's step 5). Amends 1, 68 and 96 where they put lists or
    engine knowledge in shared crates.
100. **Servo 0.7 is to be adopted, after its two regressions are explained** (pending; measured
    21 October 2026 on louise-pc, RTX 4060, the 40-site corpus, Servo only, one repetition each;
    `bench/compat/results/`): Servo 0.5 with defaults 27 OK / 7 partial / 0 blank / 6 timeouts
    (2026-10-17-79be7f7); 0.5 with `experimental-features` 29 / 6 / 0 / 5
    (ac2c9f5-servo-experimental), the same with adopted stylesheets and Web Animations
    (ac2c9f5-servo-compat); Servo 0.7 (branch `servo-0.7`, 22ffede) 37 / 0 / 2 / 1
    (servo07-22ffede): pages that never finished loading in 0.5 load (reddit, past its
    JavaScript challenge; Wikipedia; YouTube), but stackoverflow (Cloudflare's "Just a moment…"
    stays) and Amazon are blank where 0.5 rendered them minutes earlier. 0.7 logs no script
    errors to `sig`'s log, so the error counts and PARTIAL→OK changes don't compare across
    versions; screenshots do. Next: explain the two blanks (user agent? a missing feature in the
    challenge?), then merge `servo-0.7` into `rewrite` (after the work in progress in
    sighurt-engine-servo), re-run every suite and the corpus. *Why:* decision 94's measured
    corpus; Servo's experimental preferences gain 2 sites, 0.7 gains 10.
101. **Servo 0.7 is adopted** (settles 100). The two regressions are Servo 0.7's, not the
    adapter's: stackoverflow.com and amazon.com serve bot challenges (Cloudflare's, AWS WAF's)
    whose scripts 0.5 completes and 0.7 abandons — 0.7 retries the 403 with
    `cf_chl_rc_ni=1`, or posts the challenge's failure report and never `mp_verify`; swapping the
    two versions' user agents changes nothing (branch `servo-0.7`, bbefacc,
    `experiments/servo07-blank/`). 0.7 still renders 37 of 40 sites against 0.5's 27–29, and a
    user can route the two challenge-gated sites to WPE (decision 94). The missing script errors
    are the adapter's: 0.7 reports them through `WebViewDelegate::show_console_message` /
    `ServoDelegate::show_console_message`, which the adapter doesn't implement — the merge
    implements both and logs error-level messages (cut to 2 KiB, page data never beyond that).
    Next in that merge: IntersectionObserver on by default after measuring reddit.com and
    microsoft.com with it on 0.7 (it made them spin in older Servo; github.com loops without it:
    `experiments/servo-input/REPORT.md`), and a user stylesheet that puts `dialog:modal` on top
    (chatgpt.com's login dialog, which Servo doesn't put in the top layer).
102. **No environment writes after threads exist, and surfman's are patched out rather than
    intercepted** (21 October 2026). The terminal review's P1 (surfman's
    `Adapter::set_environment_variables` writes `LIBGL_ALWAYS_SOFTWARE`/`DRI_PRIME` from every
    `create_context_descriptor`, after Servo's threads exist, WebGL included) was first fixed by
    detouring SpiderMonkey's own `setenv` interposer at startup (a hand-written x86-64 patch of
    its prologue, 544 lines). Not adopted: it rewrites another library's code in memory, is
    tied to one architecture and one compiler output, and was an architectural change made
    without a decision (saved in `git stash`, "R1 env seal"). Instead the Servo 0.7 merge
    carries a minimal patched copy of surfman (`[patch.crates-io]`, one change: no
    `set_environment_variables` in `create_context_descriptor`). The same rule keeps `sig`'s
    `JSC_SIGNAL_FOR_GC` set: unsetting it once WebKit has read it would be such a write, at a
    point where WebKit is not known to have read it yet (decision 103).
103. **WebKit's web processes get no GL video sink and no accessibility bus** (21 October
    2026; `experiments/wpe-issues/REPORT.md`). `sig` sets `WEBKIT_GST_DISABLE_GL_SINK=1` and an
    empty `WEBKIT_A11Y_BUS_ADDRESS` at the start of `main` unless the environment sets them:
    the GL sink imported software decoders' YU12 DMA-BUFs and painted H.264 and AV1 green, and
    `sig` provides no AT-SPI bus. Measured in a private headless sway: H.264, VP9 and AV1 show
    their test pattern, and the warning is gone. The web processes still print one
    "invalid option: JSC_SIGNAL_FOR_GC" line each (JavaScriptCore's option parser sees WTF's
    variable); harmless, kept for decision 102's reason.
104. **Text mode belongs to the terminal frontend; the core never knows the page is shown as
    text** (21 October 2026; TUI.md §10, "Text mode and `--dump` as built"). The mode is the
    frontend's choice for the run (`chrome.toggle-mode` over `[tui] mode`); text mode gives
    engines empty metrics, so nothing renders or is read back. Keys still go through the
    keymap first; what it leaves for the page reaches the frontend through
    `Frontend::page_input` before the engine, and the terminal turns it into scrolling,
    focus and activation, sending activations through the core as `BrowserEvent::Semantic`.
    `sig --dump` waits for the load to end and then for a snapshot with 300 ms of quiet
    (amends §8.12's "first snapshot after load end": engine events can reach the frontend
    before the core has handled the load end ahead of them, so the first snapshot may be
    stale). The demo engine has semantics, so text mode is tested without WebKit.
105. **Text mode gives engines a real page area and takes their frames** (22 October 2026;
    TUI.md §10; amends decision 104's "empty metrics"). In text mode the shown view gets the page
    rows' pixel size as graphics mode computes it (1280x800 at scale 1 when the terminal reports
    no pixel size), and the frames its engine offers are presented through a permit at the
    `[tui] fps` pace but never encoded or sent: no kitty output, no copy beyond the target's own
    frame, so switching back to graphics shows the latest one. Hidden views keep
    `SetVisibility(false)`. Reason: pages that draw only on animation frames or commit only once
    frames are taken gave an empty snapshot at "no room". Evidence is the `sig --dump` change that
    did the same (49d73a7, bench/compat/dump corpus on WPE): youtube 3 to 302 words, archive.org
    error to 565 words, 35 OK / 2 thin / 2 empty / 1 error to 38 / 1 / 1 / 0.
106. **Sighurt 0.8.0 is released from `rewrite` before the last verification runs finish** (the
    user, 22 October 2026: "make the new release right now and then let the patches land
    afterwards"). `main` fast-forwards to `rewrite` at the version bump. Verified at release:
    the non-Servo suites, the terminal frontend's unit and pty tests (no Servo), the semantic
    crate and WPE semantic test, the core; Servo 0.7 built here and on louise-pc with build,
    clippy and engine tests. Still running and landing afterwards as patches: the full
    pre-commit list with Servo on this desktop, `real-terminals.sh`, `engines.sh` and the
    40-site corpus with webcrypto on (louise-pc), and the IntersectionObserver record (it
    stays on: microsoft.com presents more frames with it, at the same CPU, while github.com
    freezes without it). `sighurt-sdk` keeps its own version (0.7.0): the guest ABI did not
    change.
107. **Post-release verification of 0.8.0** (22 October 2026; completes 106, amends 101's
    diagnosis). On this desktop at 846b030: CLAUDE.md's whole pre-commit list with Servo 0.7
    and WPE passed (fmt, clippy with and without Servo and with all features, every test
    suite including the terminal pty tests with all engines, 13/13), and
    `real-terminals.sh` passed 7/7 in Rio and 7/7 in kitty. On louise-pc: the pty tests with
    all features 13/13 three times; `engines.sh` 278 PASS / 1 FAIL (WPE's WebGL page got no
    WebGL context title, to investigate); the 40-site corpus (`servo07-78f1359`): Servo 39
    OK / 1 partial (linkedin), WPE 40 OK. Webcrypto fixed stackoverflow and amazon (BLANK
    to OK) and notion (TIMEOUT to OK): decision 101's "bot-challenge regressions of 0.7"
    were the missing `webcrypto` feature, not Servo. IntersectionObserver stays on
    (post-settle measurement in `engines/sighurt-engine-servo/SERVO-0.7.md`).
108. **A frontend can tell the core that typing doesn't reach the page's fields**
    (`BrowserEvent::PageTyping(bool)`; amends 104 by one bit: the core still never learns that the
    page is shown as text). In text mode the view stays focused (105), so a field the page
    focused itself made every character binding of `[tui.keys]` silently type into an invisible
    field. With `PageTyping(false)` the core keeps the engine's text-input state per view but
    neither lets it suppress character bindings nor reports it as `PageTextInput`; the window
    never sends it. Design by the deep-design agent (Fable), option B of four (runtime filtering
    with replay, blurring the engine, a keymap field). Evidence: sighurt-core's
    `a_page_whose_fields_get_no_typing_keeps_its_character_bindings` (21405b8). The terminal's
    sender is in `wip/2026-10-23-tui-app-fixes`.
109. **Servo has semantics: sighurt-semantic's extraction in the main world, with DOM changes
    noticed through frames** (completes 90/98 for Servo; 96e9b0f, a3959f3). Servo 0.7 has no
    script-message channel, so the extraction installs a MutationObserver that only sets a
    dirty flag, and a new frame checks it at most every 250 ms after the last extraction or
    check (a pump deadline, not a timer), or three times the last extraction's time if longer.
    Servo's style and layout queries cost about 0.2 ms a node, so its walk has a 500 ms budget
    (WPE keeps 50 ms; `extract_script(budget_ms)`). Console-message signalling was considered
    (GPT-6 Astra) and not taken: pages that silence `console` would silently stop updates.
    `--dump` follows the routing, so it now uses Servo by default. Evidence: the engine's
    tests/semantic.rs; the dump corpus with Servo, `bench/compat/results/2026-10-23-dump-servo`
    (36 OK / 1 thin / 1 empty / 1 timeout at the 50 ms budget, half WPE's time per site) and
    `-budget2000` (Wikipedia 79 → 2,051 words, github 58 → 906).
110. **The terminal shows sixel where kitty graphics aren't available** (TUI.md §2's design,
    built; e56c958). `auto`: kitty if the graphics query is answered, else sixel if DA1 lists
    4, else text. Full frames, fixed 6×7×6 palette, at most 5 a second; the page rows are
    rewritten where kitty would delete by id. Inside tmux 3.4+ (sixel stored per pane) pages
    are pixels again. The kitty graphics query is not sent under tmux or screen: tmux takes an
    APC string as the pane's title (5a3ffc3).
111. **The terminal's built-in table gains `ctrl-c` = `browser.quit` and `ctrl-o` =
    `location.focus`** (amends 91's table; fab3f2a). Every quit and address binding was a plain
    letter, which doesn't run while a page field has the keyboard, and raw mode makes Ctrl-C an
    ordinary key, so a focused field in graphics mode left no way out.
112. **The terminal restores itself on fatal signals** (5a3ffc3): SIGABRT, SIGBUS, SIGFPE,
    SIGILL and SIGSEGV chain to any earlier handler and restore the terminal only when the
    default action is about to kill the process. Rust's own SIGSEGV/SIGBUS handler (stack
    overflow) comes first, so an ordinary segfault still dies unrestored; aborts (a panic that
    can't unwind, as Servo's WebGL panic did) are restored.
113. **Logins persist; the engines keep their own jars and the browser owns the policy, per
    site** (the user, 23 October 2026: "the active engine fetches requests to store or access
    information and the browser decides … privacy first and totally safe"; design by the
    deep-design agent, [site-data.md](site-data.md); approved by the user: vendor the
    Servo patch, default `keep = "all"`). Root causes: WPE never called
    `webkit_cookie_manager_set_persistent_storage`; Servo 0.7 writes cookies only in its
    shutdown (non-atomic), so aborts, decision 54's `_exit`, SIGHUP, SIGKILL and a second `sig`
    lose a run's cookies, and it keeps session cookies forever; profile files were 0644. Design:
    no browser-owned cookie store (plan §16; no per-cookie hook in either engine); WPE persists
    cookies in SQLite on persistent sessions; servo-net 0.7.0 is vendored with a writer that
    saves persistent cookies, HSTS and auth atomically (0600) every 5 s if changed; 0700/0600
    profile directories; session cookies end with the process; later an engine-neutral
    `site_data` request (List, Forget, ForgetAll, EndSession by registrable domain), `[privacy]`
    (`keep = "all" | "kept"`, `sites`, `third-party-cookies = "block"`) and `site.keep`,
    `site.forget`, `site.forget-all`. No encryption at rest yet (no keyring in the process).
    Pending: implementation (phase 1 first) and a GPT-6 Astra review of the design.
    *Phase 1 is built* (24 October 2026), revised after GPT-6 Astra's review (in site-data.md):
    WPE (ba1d3f9): SQLite cookie storage on persistent sessions, no third-party cookies,
    persistent HTTP credentials off (ITP stays off, WebKit's default here; on, it would override
    the third-party policy); `tests/cookies.sh` shows a persistent cookie surviving a clean
    shutdown and SIGKILL, a session cookie not. Servo (6af3e9d): servo-net 0.7.0 vendored in
    `third_party/servo-net` with one writer thread owning every cookie and HSTS commit (at most
    5 s apart when dirty, and at Exit; temp file 0600, fsync, rename, fsync of the directory;
    failures retry, nothing panics), persistent unexpired cookies only, HTTP auth memory-only,
    no cookie values in logs; the profile lock is leaked with a leaked Servo. Directories 0700,
    session.toml 0600. Not claimed: SameSite and partitioning in Servo 0.7. Phase 2 (the
    site-data API, `[privacy]`, `site.*`) waits on the review's points 8-10.
114. **Every frontend bounds the engines' shutdown at 5 s** (`SHUTDOWN_BOUND` in
    sighurt-runtime's session; a40b407, 7329d67; amends 54). Servo 0.7's `Drop` sleeps until
    every script thread has exited, and a page that keeps one busy (chatgpt.com) never lets it:
    `sig --dump` printed the page and stayed alive for an hour, and quitting the terminal or the
    window would hang the same way. Past the bound, after the session file is written, a thread
    writes one line to stderr and ends the process with decision 54's `_exit`. The terminal is
    restored before the engines shut down (4235bdf) and the window has nothing to restore; with
    Servo's profile writer (113) at most the last few seconds of cookie changes are lost.
    Evidence: 10 chatgpt dumps all ended (3 at the bound), sighurt-runtime's `shutdown_bound`
    tests.
115. **Sighurt 0.9.0** (24 October 2026, the user's go-ahead: release once the running jobs
    land, the pre-commit list passes with Servo and WPE, and a live check in the user's setup
    passes). Since 0.8.0: Servo text mode (109), sixel graphics in the terminal, so pages show
    inside tmux (110), the terminal's key, form, resize, quit and signal fixes (108, 111, 112
    and three reviews), persistent logins in both engines with private profiles (113, phase 1),
    every shutdown bounded (114), `site.forget`'s API and command (113, phase 2 slice 1; Servo
    and WPE answer it in the next slice), and a faster terminal graphics path (BGRA through a
    pack buffer, 3.2 → 1.2 ms a present; a word-wise kitty conversion). Verified on this
    commit's tree: CLAUDE.md's whole pre-commit list on this desktop (its all-features test step passed
    on its own; inside the full run the kernel's OOM killer killed one parallel `ld` in the
    9 GiB scope, so that step runs with fewer jobs now), `real-terminals.sh` 7/7 in Rio and
    7/7 in kitty, and a live check in Rio running the user's tmux configuration: sixel with
    Servo, Servo text mode, `e`, `o` with an address opening chatgpt.com, and `q` quitting in
    1 s with chatgpt.com open. `sighurt-sdk` keeps 0.7.0 (the guest ABI didn't change).
116. **The configuration extension: the keymap reads the browser, runs sequences, and is the
    example configuration by default** (31 October 2026; design in
    `docs/rewrite/config-extension.md`; amends 68, 74 (5), 91, 99's wording and 111; CLAUDE.md's
    "no default bindings" rule is rewritten). (1) `sighurt_api::keymap` gains `Browser` (a
    borrowed, read-only view: the frontend, the key context, the tabs as `TabInfo` and which is
    selected), `Frontend` (moved from the core, which re-exports it) and `KeyAction::RunAll`;
    `Keymap::press` takes the browser. The core builds the view from its own fields for one call
    and runs a `RunAll` whole, in order, in that update. The chrome API is unchanged; the
    indicator is still the one thing a keymap shows, and both chromes show it. (2)
    `sighurt-keymap-modal` is replaced by `sighurt-config-example` (`example`), always compiled in
    and the built-in `[input] keymap`; the `keymap-modal` features are gone. Its bindings are
    Rust (`table.rs`; a `Binding`'s frontend field is named `frontend`): the terminal's 0.9.0
    keys in both frontends (`ctrl-c`, `m` and `ctrl-l` in the terminal only; `ctrl-c` only while
    the page has the keyboard), Escape toggling NORMAL and INSERT (INSERT passes every key but
    Escape to whatever has the keyboard, the address line included, and shows `INSERT MODE`;
    NORMAL shows nothing), `y y` copying the address and `c o` closing the other tabs, both
    computed from the browser view. `[keymap.example]` takes no keys. The built-in file's keymap
    falls back to `bindings` in a build that lacks it (as 82 (3) does for the default engine).
    (3) The built-in `[tui.keys]` table is gone and `[tui] default-keys` does nothing (a notice
    when set); `bindings` binds nothing in either frontend until `[keys]` does, and a user's
    `[tui.keys]` still applies in the terminal over `[keys]`. Version 1 stands. (4)
    `clipboard.copy <text>` is a command (`Effect::ClipboardWrite`, carried out by the runtime
    through the frontend's `Clipboard`; too much text is refused with a notice). (5) The terminal
    has a clipboard: OSC 52 writes, OSC 52 reads one at a time with a 1 s deadline, bracketed
    paste as before; its address line copies, cuts and pastes with Ctrl+C/X/V and selects all
    with Ctrl+A. Page copy and paste in both frontends are the engines' own keys through the
    service path of 68. The diagnostics file gained `keymap_indicator` (the window's; the
    terminal's report leaves it null). *Why:* the user's request (31 October 2026): one
    configuration for both frontends, the terminal's keys in the window, Escape as an
    insert-mode switch shown in the UI, a Rust layer that reads and changes browser state, copy
    and paste; plan §28's first question (what a key does has one owner, in both frontends) and
    §26 (no copies, no ticks: the view is borrowed, the indicator redraws on change). *Evidence:*
    `tools/cargo test -p sighurt-core -p sighurt-runtime -p sighurt-config-example` passes
    (sighurt-core's `a_keymap_reads_the_tabs_it_decides_with`, `run_all_runs_in_order_in_one_update`,
    `clipboard_copy_is_an_effect`; the example's `the_table_is_valid_in_both_frontends`,
    `escape_toggles_insert_and_the_indicator`, `terminal_bindings_exist_only_in_the_terminal`,
    `y_y_copies_the_address`, `c_o_closes_the_others_highest_first`); clippy `-D warnings` on
    sighurt-runtime is clean; `apps/sighurt-browser/tests/headless.sh` (built with
    `engine-demo` alone, the new `example` scenario: `t` gives 2 tabs, Escape then `t` leaves 2
    with the indicator `INSERT MODE`, Escape then `x` gives 1, `q` quits; the screenshot shows
    `INSERT MODE` at the right of the address line) 78 PASS, 0 FAIL, and
    `ui/sighurt-ui/tests/headless.sh` 35 PASS, 0 FAIL. Not yet run: `engines.sh showcase`
    (rewritten for the example; needs Servo, so louise-pc) and the terminal's end-to-end tests
    and real-terminal checks (the terminal clipboard lands separately).
117. **CEF 150.0.22 is an opt-in Chromium engine** (31 October 2026; design and the as-built
    record in `docs/rewrite/CEF.md`). `sighurt-engine-cef` is `AGPL-3.0-or-later` (the CEF and
    Chromium BSD notices are in the crate README) and implements `CefRuntime<T: CpuTarget>`:
    `capi`, `ffi`, `handlers`, `shared`, `nav`, `actions`, `keys`, `runtime`. `libcef.so` is
    `dlopen`ed from the prefix `nix/build-cef.sh` installs at
    `/data/sig-builds/deps/cef-150.0.22` (`SIGHURT_CEF_PREFIX`, `nix/cef.nix`). A missing prefix
    does not stop the build; the runtime then refuses to start. Chromium's renderer, GPU and
    network processes are `sig-cef-helper`. CEF's UI thread runs `multi_threaded_message_loop`;
    callbacks only queue events and wake the owner. Frames are `OnPaint` CPU buffers: dirty
    rectangles into a staging buffer, then into the host's lease only what that lease buffer
    lacks (its damage history, trusted only while 32 probe pixels recorded at its last write are
    still there). Chromium runs with `--ozone-platform=headless` and SwiftShader: it opens no
    display connection, so it can't reach the desktop clipboard, and it runs in the terminal
    with no display at all.
    `semantics` is false, so text mode and `sig --dump` do not use it. `engine-cef` is on
    `sighurt-browser`, `sighurt-runtime`, `sighurt-gui` and `sighurt-tui`, in no default set.
    The descriptor `cef` is a web engine (`page.switch-engine` cycles it) and honors
    `user-agent` and `storage` (profile `{data_dir}/sighurt/cef`, or ephemeral). *Why:* a
    Chromium engine beside Servo and WPE, opt-in because the prefix is 2.8 GB and one page is
    about 1.3 GiB, and because CEF 152 and newer did not start here (exit code 28). *Built:*
    navigation, history by delta, reload, stop, held user-clicked links
    (`NavigationRequested`, at most 16), popups and middle clicks as `OpenRequested`,
    `window.close()` as `CloseRequested`, zoom, resize, hidden views, pointer, wheel, keys,
    focus, cursor, title, status, crashes as `ViewFailed`, downloads and clipboard through the
    services. Refused: JS dialogs, permission prompts, media, file choosers, context menus,
    HTTP authentication and certificate errors, `javascript:` addresses, `<select>` popups,
    drag and drop, find, accessibility, semantics, DMA-BUF frames, site data. *Evidence*
    (CEF.md §8; desktop RTX 3070, headless sway with pixman, 31 October 2026, debug `sig`):
    `cargo test -p sighurt-engine-cef`, 17 unit tests (navigation, keys, queue, staging);
    `engines/sighurt-engine-cef/tests/offscreen.sh` (ARGB pixels, started/committed order, a
    held link, traversal, text-input state, typing, Ctrl+V, an input-method commit, a popup,
    an attachment download, a resize, 0 engine wakes in 3 s, `ViewClosed`, no helper after
    shutdown); `apps/sighurt-browser/tests/cef.sh`, 11 checks (`page.open-in cef
    https://example.com/`, tab label `cef`, typed letters that do not fire a bound plain
    letter, Wayland clipboard, an attachment saved whole, no Chromium process left at exit).
    Runtime start 60–150 ms warm (4.5–8 s cold); 11 processes, 1.28–1.34 GiB resident; idle
    CPU 0.3–0.7% of one core; `sig`'s idle wakes 1–2 in 10 s.
    *Review* (GPT-6 Astra, 31 October 2026; CEF.md §9): 15 findings fixed: reference adoption
    is `unsafe` and only audited interfaces are `Send`/`Sync`; a paste is bound to the document
    and frame that asked and checked again on CEF's UI thread; every clipboard key form is
    intercepted and a cut deletes only after the write is approved; closing during creation no
    longer deadlocks; the event queue has count and byte budgets and page strings are capped
    before allocation; only GET navigations are held (POST forms go ahead whole); a timed-out
    shutdown reports the leak; superseded navigations fail as cancelled; `ViewClosed` is never
    purged; same-document history is tracked while loading; commands before the browser exists
    are queued; large pastes go in chunks; site data kinds are declared with deletion
    `Unsupported`; no URLs or file names in logs. A 24×24 animation copies 2,304 bytes a frame
    instead of 307,200 (`present` 96 → 44 µs, debug build). `offscreen.sh` (POST whole, late
    paste refused, no display), `cef.sh` and `sig --tui --engine cef` with no display pass.
118. **Ladybird is an opt-in engine, on a patched LibWebView** (31 October 2026; the user
    approved the LibWebView patch that day; design in `docs/rewrite/LADYBIRD.md`). The package
    is nixpkgs' Ladybird `0-unstable-2026-09-18` (source rev `b90af890`, nixpkgs pin
    `4975466d`) plus `nix/ladybird/0001-navigation-hold-and-download-view.patch`, applied by
    `nix/ladybird.nix` and nothing else. The patch adds
    `ViewImplementation::on_navigation_start_requested` (a user-activated top-level navigation
    is held until `proceed`; with no hook, behavior is unchanged) and
    `Application::default_path_for_download` (a download names its view). It was built on
    louise-pc with `nix/build-ladybird-patched.sh` (31 minutes, 2972 steps, within 15 GB) and
    copied here without root by `nix/pull-ladybird-patched.sh` into `/data/sig-builds/ladybird`
    (`patched/`). `nix/build-ladybird-shim.sh` builds `libsighurt-ladybird-shim.so` against that
    tree and refuses to run without it. `sighurt-engine-ladybird` (`ffi`, `runtime`, `waiter`)
    `dlopen`s the shim when the first page opens; a missing shim does not stop the build. Each
    frame is one copy of the valid area into the host's CPU target. Ladybird's pages run in its
    own helper processes; the shim reaps those by pidfd and does not install `SIGCHLD`.
    `engine-ladybird` is on browser, runtime, gui and tui, in no default set. The descriptor
    `ladybird` is a web engine and honors `storage` (profile
    `{data_dir}/sighurt/ladybird`). `semantics` is false. *Why:* a LibWeb engine, loaded lazily
    like WPE, with the smallest seam that lets a clicked link follow Sighurt's routing.
    *Evidence* (LADYBIRD.md, "Implementation status"; this desktop, 31 October 2026):
    `nix/build-ladybird-shim.sh` (the shim, the flag guard, `ladybird-root`); `tests/loop_probe.c`
    (title, commit, finish, a frame, the ABI probe, 0 wakeups in 1 s idle);
    `tests/headless.rs` (events in order, frames in the page's colour, fragment versus document
    navigation, history back, a click, resize, hidden, idle of 6 pumps and 2 loop wakes in 6 s,
    close, shutdown, and a non-Ladybird zombie left waitable); `ffi::check_abi`;
    `tools/cargo check -p sighurt-browser --no-default-features --features
    engine-ladybird,engine-demo` and with `frontend-tui`; clippy `-D warnings` on browser,
    runtime, gui and tui with the feature; `tests/services.rs` and `tests/navigation.rs` (a
    click is held, deny drops it, allow commits it, a fragment and the browser's own loads are
    not asked about, at most 16 held, a late answer does nothing); `tests/sig-shot.sh` in a
    private sway (`--engine ladybird`, `[routing.ladybird] hosts`, `page.open-in ladybird`,
    `MODE=typing`, `MODE=links` opening `demo://pattern` in the demo engine);
    `apps/sighurt-browser/tests/tui.rs` `a_ladybird_page_is_an_image_in_the_page_rows`. The
    design's open item is coexistence with Servo, WPE and Wasmtime in one process;
    `apps/sighurt-browser/tests/coexist.sh` is the check written for every engine together.
119. **NetSurf 3.11 is in-process, never a default, and GPL-2.0-only** (31 October 2026; the
    user chose license option 1 in `docs/rewrite/NETSURF.md`). NetSurf's core is GPL-2.0-only
    ("version 2 of the License", no later version). Sighurt is AGPL-3.0-or-later (decision 88).
    Those two cannot both cover one program that is conveyed. The user chose personal use: build
    it and do not distribute a binary that contains both. `engine-netsurf` is in no default
    feature set. The crate `sighurt-engine-netsurf` is `GPL-2.0-only`, and its README says a
    `sig` built with it must not be distributed. The C frontend under `csrc/` and the patches
    under `csrc/patches/` are GPL-2.0-only; NetSurf's libraries (libcss, libdom, libhubbub and
    the rest) are MIT. `build.rs` compiles the core and the frontend and links one static
    archive; it needs `SIGHURT_NETSURF_SRC`, `SIGHURT_NETSURF_PKG_CONFIG_PATH` and the font and
    tool variables from the nix-shell, and stops without them, so CI excludes the crate.
    `NetSurfRuntime` paints whole frames on the CPU into the host's shared-memory target.
    Modules: `ffi`, `input`, `runtime`, `watcher`. The descriptor `netsurf` is a web engine and
    honors `user-agent` only (`profile_dir` is still none). `semantics` is false, so text mode
    and `sig --dump` do not use it; the terminal shows its frames as graphics.
    `history_traversal` is false (the core keeps the history). JavaScript (Duktape) stays off
    unless the build asks. *Evidence* (NETSURF.md, "Status: implemented", steps 1–6, 8, 9 and
    10's wiring; this desktop, 31 October 2026): `experiments/netsurf-smoke/`; `tools/cargo test
    -p sighurt-engine-netsurf` (`tests/lifecycle.rs`, one init per process; `tests/engine.rs`
    for event order, a cancelled navigation, scale 240, resize, an empty rectangle, a hidden
    view, zoom 2, a link click, typing "héllo", copy, paste, End, the wheel, `NavigationRequested`
    denied and allowed, `target=_blank` as `OpenRequested { NewView }`); `src/input.rs` unit
    tests; the descriptor-watcher test; `engines/sighurt-engine-netsurf/tests/headless.sh` in a
    private sway (page render, link clicks both ways, typing with accents, a configured
    plain-letter binding that does not fire while a field is focused, scale 2, an idle chrome
    with no repaints, `sig --tui` in kitty drawing the page as an image). Not done, as that
    status records: a certificate-error policy test, a disk cache, cookie persistence,
    `site_data`, the `dlopen` question, and the quality pass (glyph cache, SVG paths, shaping,
    semantics, find, JavaScript as a feature).
120. **Sighurt 0.10.0** (31 October 2026; the user: release once the work and its verification
    are done, as 0.10.0 rather than 1.0.0, which waits for a later session; the benchmark
    comparison with 0.9.0 lands afterwards as its own commit). Since 0.9.0: the configuration
    extension (116: the example configuration, the same keys in the window and the terminal,
    Escape toggling INSERT MODE, `y y`, `c o`, `clipboard.copy`), copy and paste in the
    terminal (OSC 52) and in both address lines; three opt-in engines, none of them default:
    CEF 150 (117), Ladybird on a patched LibWebView (118) and NetSurf 3.11 (119, GPL-2.0-only,
    never distributed); an independent review of each new engine and of the configuration
    change, with every finding fixed or answered (CEF: 15, Ladybird: 16, NetSurf: 14, the
    configuration and terminal clipboard: 8; among them NetSurf's TLS fail-open through
    `about:query/ssl`, two use-after-frees in its frontend, Chromium's paths to the desktop
    clipboard, Ladybird reaping other engines' children); a Servo WebGL abort on github.com
    (`webglbuffer.rs` asserting on an unbalanced attached counter) tolerated by a vendored
    servo-script patch (`third_party/servo-script`); ephemeral engines no longer leave profile
    directories; and optimizations kept by measurement: Wasm frames damage only what changed
    (sway 22.7 → 11.3 % and sig 64.8 → 18.5 % CPU on raf-demo), CEF copies only a lease buffer's
    missing damage (307,200 → 2,304 bytes a frame for a 24×24 animation), the chrome snapshot
    (2.0 → 0.8 ms with 50 long-URL tabs), hidden chrome surfaces free their buffers (8.1 → 4.5 MB
    after leaving `sig://home`), the first chrome frame waits for a sized configure (6 → 3
    startup paints, 3 → 0 discarded), and the owner frame path reuses its lists. Decision 119's
    "not done" list is shorter since its review round: the certificate-error test exists (a
    self-signed server; the load fails as `NavigationFailed`). *Verified* on this commit's tree
    (desktop RTX 3070 and louise-pc RTX 4060): CLAUDE.md's whole pre-commit list with Servo,
    WPE, every feature and NetSurf's own clippy and tests; `apps/sighurt-browser/tests/headless.sh`
    and `ui/sighurt-ui/tests/headless.sh`; the terminal pty suite 30 times in a row under load;
    `engines.sh` on louise-pc, every scenario passing but WPE's WebGL page, which is flaky as
    in 107 (it passed in the session's first run); `coexist.sh`, every engine in one process (93
    of 95; the two failures were Chromium's on-device model utility outliving `sig`, fixed by
    ac3a037's helper death signal and checked with a 210 s run past Chromium's delay);
    `real-terminals.sh` (kitty 7/7; Rio through wtype is unreliable in a headless compositor —
    it drops Escape and repeated keys — and passed what it can drive); a live check in Rio
    running the user's tmux configuration: sixel with Servo, Escape → INSERT MODE (keys sent
    through tmux), `q` ignored in insert mode, Servo text mode, `e` to WPE, `o` with chatgpt.com,
    `q` quitting with chatgpt.com open, and `y y` reaching tmux's clipboard (Rio's hand-off to
    the Wayland clipboard needs a focused session and was not verifiable headless).
    `sighurt-sdk` keeps 0.7.0 (the guest ABI didn't change). Work: Claude Opus 5.5
    (orchestration, integration, review), Claude Sonnet 5.5 and Grok 4.7 (implementation),
    GPT-6 Astra and Claude Opus 5.5 (reviews), Claude Fable 5.1 (the configuration design).
121. **Sixel frames show in Rio and under tmux 3.8** (3 November 2026, commit 36e043a; the user:
    "sixel graphics doesn't work at all for the TUI mode, no graphics show up, make it work in
    tmux"). Two causes, found by replaying what tmux sends the outer terminal: (1) tmux
    re-encodes every sixel and defines every colour register up to the highest one used, so a
    register the frame never defined comes out as `#n;0;0;0;0`, and Rio 0.5.28 drops an image
    that contains one — this blanked Rio under tmux 3.7c as well, so decision 120's "sixel with
    Servo" live check was wrong: it only read the diagnostics, and its own screenshot
    (`test-out/release/live2/1-sixel.png`) is blank; (2) tmux 3.8 holds a synchronized pane's
    lines until the update ends and then redraws them over an image it wrote through at once,
    erasing it. `sixel.rs` now defines all 252 registers in every frame (about 3 KiB), and
    `app.rs` blanks the page rows in a synchronized update of its own and writes the image after
    it. *Evidence*: `frontends/sighurt-tui` tests (147) and the pty suite (`tests/tui.rs`: no
    sixel inside a synchronized update, the palette present); headless Rio + a private tmux
    (3.7c and 3.8) and foot showing `demo://pattern` and `demo://animation`
    (`/data/sig-builds/test-out/sixel-fix2-*/`), the 0.10.0 release blank beside them
    (`sixel-old-38/`). Not yet verified: Servo frames with the fix (same encoder path), the
    user's GPU Rio, and a possible flash between frames at 5 fps. Work: Claude Opus 5.5
    (diagnosis and fix), Claude Fable 5.1 (orchestration).
122. **A code-reading bug hunt across every layer, with the fixes landed** (3–4 November 2026; the
    user: "go on a massive bug hunt"). Five independent read-only reviews (Claude Opus 5.5) of
    the host and GUI loop, the core, runtime and terminal, the Wasm engine and semantics, and the
    native engine adapters produced 70 findings; every one was read again by the fixing agent
    before a change, and all were real. Commits on config-ext, each with its tests and suites:
    b2feb2f (terminal parser: Alt chords never lock the keyboard; Home/End under tmux),
    b80c88f + 37c22dd (an unusable config.toml at startup stops sig with status 2 instead of
    silently running on built-in defaults with persistent profiles and session saving the user
    had turned off; sessions read leniently and kept aside as session.toml.broken-<time>
    instead of overwritten; MAX_TABS enforced on open; one sig owns session.toml through
    session.lock; at most 8 downloads in flight; download names cut in bytes; the external-link
    denylist gains file-manager and remote-share schemes; a committed navigation supersedes
    the core's older requests; site.forget requests fail with their engine; no PointerRelease to
    a closing view), 6c02b9c (a view the session forgot while its engine still holds the lease
    stays in the placement hidden until the lease drops — before, every placement after a Servo
    RuntimeFailed or during a Servo close was refused as Missing; unmap clears the current frame;
    SHM generations per layout epoch; caret clamp; key repeat stops with its window; the exit
    report sees every view; one session write at quit), 8b84d25 (terminal: clipboard reads
    recover from an unanswered OSC 52, --dump settles after 3 s on a changing page, mouse 1002
    with 16 ms motion pacing, keys typed during the probe kept), 92ab866 (the host's compositor
    suite 16/16 again: the pinned Mesa for EGL, no stray Enter), fe31c9e (Ladybird: held events
    flushed in order and never after ViewClosed, keys released on focus loss, buttons on drags,
    g_active_view gone, no signal handlers from the shim, window.close() handled — a later call
    on such a view aborted sig —, shim ABI 2; CEF: navigation events never dropped from a full
    queue, popups need a gesture, do_close protocol, no shortened history URLs, multi-line
    paste, IME caret scaled; NetSurf: password fields sensitive, URLs never shortened, repaints
    by rectangle, hidden views quiet), 0a51c23 (Wasm, decision 123), 40956ca (Servo: text input
    cleared on a crash, modifiers with clicks, Stop cancels a first navigation, permission
    requests without an origin always asked about — Servo 0.7 cannot name the asking frame —,
    bounded traversal holds; WPE: scheme hand-offs only with a user gesture, present errors
    survive, checked SHM copies, Stop ends stalled requests, clipboard grants revoked per view;
    the engine test scripts set `[input] keymap = "bindings"` for their `[keys]`, which the
    example keymap had been ignoring — cef.sh's failing check since c4211d6 was that, not the
    browser). Engine suites: Servo 3/3, WPE gles2 and pixman, cef.sh 12/12, Ladybird sig-shot
    16/16 and robust, NetSurf 11/11, Wasm headless, headless.sh 78/78, ui headless 35/35, the
    pty suite. engines.sh was 270/280 until f47c573: 6c02b9c's rule that an unmapped target
    waits for a new frame left a static WPE page shown again unmapped (WebKit renders only on
    change and WPE 2.52 cannot be asked for a frame), so the adapter keeps each view's shown
    frame and re-attaches it on the next permit; CEF and Ladybird already repaint on show and
    their suites gained tab-switch checks. engines.sh 280/280. Reports: the session's scratchpad `findings/`.
123. **Wasm guests get one network policy, and the engine's limits are real** (4 November 2026,
    0a51c23; from the Wasm review). Guests from the web reach only public http(s) and ws(s)
    hosts: loopback, private, link-local, CGNAT, multicast and reserved addresses are refused at
    the resolver (so DNS rebinding cannot pass), with at most 5 redirects each checked, an
    `Origin` header, CONNECT/TRACE/TRACK refused and system proxies off for guest traffic; a
    `file:` page or a module served from a non-public address may reach local hosts. Video URLs
    go through the same policy and FFmpeg gets a protocol whitelist (before, `file:`, `pipe:0`
    — sig's stdin — and `concat:` reached it). Every store has a ResourceLimiter (the documented
    256 MiB had covered only modules importing `oxide.memory`), 2 GiB per runtime, module nesting
    2 deep, aborted tasks on handle removal, a 64 MiB per-document budget for buffered network
    bytes, guest ranges checked before host buffers are sized, the draw list bounded while it is
    built, a 500 ms delay before the permission prompt accepts Allow, file dialogs only after a
    click or key within 5 s, key-value quotas (64 MiB per origin, 1 GiB in all). Behaviour
    guests notice: refused URLs return 0/-1; LAN and localhost are unreachable from web guests;
    encrypted HLS no longer opens. Still open: FFmpeg re-resolves names and follows its own
    redirects; ICE/STUN hosts are WebRTC's; in-flight WebSocket messages are not budgeted.
124. **The owner loop does less per frame, measured** (4 November 2026, 928e9ec;
    bench/HYPOTHESES.md H-OWN2–5, H-SNAP2; debug sig, headless sway, perf stat on the owner
    thread, three interleaved runs): the placement is rebuilt only when something feeding it
    changed (about 2,400 builds per 10 s of animation → 0; 50 animated-tab frames −12 %
    instructions); a tab's contained snapshot copy is reused while its strings are byte-equal
    (snapshot 10.4 → 0.36 ms with 50 long-URL tabs; hovering links 10.0 → 4.6 s of owner CPU
    in 10 s, −80 % instructions); views found by a target map (−2 %); the host-event list
    reused. H-OWN5 (cloning each engine command for a rare refusal) is 0.03 % and stays.
125. **The render framework: chromes draw scenes, backends render them** (3–4 November 2026;
    the user: "make a framework to replace the current UI/drawing library … many different kinds
    of backends … mixed without modifying browser code … a substantial wgpu backend as the
    primary one but … also a pure vulkan one and maybe a metal one"). Design
    `docs/rewrite/RENDER.md` (Claude Fable 5.1), critiqued before a line was written by the
    deep-design agent and GPT-6 Astra (§14: wgpu is Vulkan-only, since wgpu's GL path would
    share and terminate Servo's EGL display; `bind` is `unsafe` with the lease's contract and
    the swapchain is configured lazily from the permit; MAILBOX required, never FIFO; outcomes
    `Submitted | Unchanged | Deferred` and errors `Surface | Device` with fallback at backend
    granularity; `auto` selects the CPU backend until measured at worst equal; incremental CPU
    painting cut; one shared glyph-placement function; the `FontSystem` shared by handle), then
    measured by an experiment before lane 2 (§15, `experiments/wgpu-subsurface`: on this NVIDIA
    desktop `queue.present` commits the host's frame request synchronously at 60 permits/s;
    MAILBOX offered; a second present inside an open synchronized transaction stalls 1 s in
    wgpu-core's fixed acquire timeout, hence "one render per permit, retry by invalidation";
    hide keeps the Surface; +117 MB RSS for the device). Built on branch `render` (Claude Opus
    5.5) and merged (aa25a3b, 8f5dc9a): `render/sighurt-render` (scene, pen, text, glyph, shape,
    backend, cpu; `gpu` behind a feature: `prepare`, `Atlas`, the vertex layout, `shaders.wgsl`
    validated by naga in `cargo test`) and `render/sighurt-render-wgpu` (`render-wgpu`, in the
    default set, chosen by `[ui] renderer = "wgpu"`). The chrome API draws with `Pen` into a
    scene (`Chrome::draw`; `ChromeKind::new(Fonts)`; no pixel type in it any more; decision 10
    becomes "sighurt-ui depends on api and render"); the CPU backend reproduces the old pixels
    byte for byte (every golden at 1, 1.25, 1.5 and 2 unchanged) and commits nothing for an
    unchanged scene; the GUI binds native chrome targets when they are made, keeps them across
    hides (`Backend::forget_frame` at the merge), retries a `Deferred` frame 16 ms later, rebinds
    a lost surface once and otherwise replaces the backend with the CPU one for the whole
    window (`SIG_RENDER_FAIL=device|surface`); the Astra review of lane 1's API was applied in
    lane 2 (font-system provenance, bounded glyph admission, shared path rasterization,
    `RenderOutcome`, `BackendStats`, `Pen::clip`). `PresentMode::Gl` is `Native`. *Measured*
    (`bench/results/RENDER.md`, release sig, demo engine, gles2 sway, 3 interleaved runs):
    chrome render median cpu 0.19 ms vs wgpu 0.33 ms; idle 0.00 % vs 0.60 % CPU; RSS 14.6 vs
    143.9 MiB — so `auto` is `cpu` (§14.5) and wgpu is a choice. *Verified*: sighurt-render 29+5
    tests, the wgpu comparison on the GPU (worst pixel difference 4, at corners), headless.sh
    110/110 with its `renderers` scenario (cpu, wgpu, surface rebind, device fallback;
    screenshots within 2 levels of cpu), ui 35/35, the host suite 16/16, the workspace tests
    (1017), the all-features clippy and tests with Servo and WPE, and a default sig with
    Servo's GL page and the chrome on wgpu in one process under the GPU compositor
    (`test-out/coexist-wgpu`: no fallback, clean exit). Deferred by design: images, native
    damage, the Wasm canvas on the scene, Metal. **Lane 3, the pure Vulkan backend**
    (`render/sighurt-render-vulkan` on ash 0.38, merged 0dbb28a): the loader opened at run
    time, VK_KHR_wayland_surface, a device with a graphics queue that presents to the first
    bound surface (integrated first; a CPU device only when named), MAILBOX required, lazy
    swapchains with the driver's actual image count reported (3 on NVIDIA), one frame in flight
    per backend with a render-finished semaphore per image and the fence reset only before a
    submission, zero-timeout acquire → `Deferred`, one recreation after SUBOPTIMAL or
    OUT_OF_DATE then a `Surface` error, atlas updates by staging copies with barriers, the
    shared WGSL compiled to SPIR-V by naga in `build.rs` with a test reading the interface
    back; `render-vulkan` is in no default set and `auto` never picks it. Astra's review of
    the lane fixed seven synchronization and lifetime slips before it landed. Measured beside
    the others (release, same method): render median 0.21 ms, idle 0.70 % CPU, RSS 138.7 MiB,
    so it is a little faster and lighter than wgpu and still not `auto`. Not closed: a retired
    swapchain is destroyed after `vkDeviceWaitIdle`, which does not prove the presentation
    engine is done with it (wgpu-hal has the same gap; `VK_EXT_swapchain_maintenance1` present
    fences would close it). Vulkan validation and wgpu's debug layers are on only with
    `SIG_VULKAN_VALIDATION=1`. headless.sh 140/140 (`renderers`: cpu, wgpu, vulkan, surface
    rebind and device fallback for each GPU backend). Unverified: Mesa's drivers, a real output,
    the ash backend beside Servo (wgpu beside Servo was checked).
126. **Seeded random-input tests for every parser, and what they found** (4 November 2026,
    branch `fuzz-tests`; `tools/fuzz/mod.rs`, a 150-line xorshift64 generator, an iteration
    loop with a seed per case and `SIG_FUZZ_ITERATIONS`, `SIG_FUZZ_SEED` and `SIG_FUZZ_CASE`
    to replay, and a watchdog that ends the test binary when one case takes over its limit; no
    new crate, no nightly, no cargo-fuzz). Targets, each with structured inputs, mutated valid
    inputs and bytes: commands and keystrokes (parse, display, parse again); the configuration
    (the default file's examples, a rich file, random files in the schema's shape, mutations,
    100 000-deep nesting, 50 000 keys); addresses and routing; sessions and
    `session.toml.broken-*`; the state machine driven with random commands, keys and
    reloads; the semantic snapshot parser (100 000 nested arrays, 10 MB strings, floods);
    the terminal parser (chunking changes nothing, buffers within their bounds, the timers
    return it to ground, 1 MB shapes); `contained` and `readable_url`; the address editor;
    the sixel encoder (decoded again, all 252 registers, pixels within the palette's error)
    and kitty's (chunks, zlib, pixels); the grid (its diff replayed on a model terminal);
    text-mode layout; download names; the external-link denylist; the Wasm network policy
    (every spelling of an address). Found and fixed, each with its regression test: a
    keystroke naming "İ" did not round trip (its lower case is two characters); a surrogate
    escape with no partner in the snapshot JSON (a page string cut inside an emoji, which
    `JSON.stringify` writes) refused the whole snapshot, now U+FFFD; `contained` kept U+2028
    and U+2029, which a text shaper breaks a line at; the "(truncated)" note of text mode did
    not wrap; a grid cluster of marks with no base was joined to the cell before it by the
    terminal; an edit in the terminal's line editor that joined the text around the cursor
    into one cluster left the cursor inside it; a long download name cut after a dot or a
    space ended in it; `64:ff9b:1::/48`
    and the IPv4-translated `::ffff:0:a.b.c.d` were public addresses to the Wasm network
    policy. Open, by design: a Prepend character at the end of one drawn string joins the
    next string's first character on the terminal (two cells the grid draws independently);
    Teredo (`2001::/32`) is public to the Wasm policy; a bracketed paste with no end swallows
    the keyboard until its `CSI 201 ~`; below 8 columns text mode can put a list bullet and a
    wide character on one line wider than the page. *Cost*: at the default 2 000 cases a
    target the 38 tests take 7.3 s together in a debug build (the slowest, the address editor and
    the semantic parser, 1.5 s each); `SIG_FUZZ_ITERATIONS=100000` takes 143 s. Verified: the
    workspace tests (1076), the two clippy lines, fmt, the terminal frontend's tests with
    the demo and Wasm engines (198), sighurt-render with all features.
127. **Reliability suites, and what they found** (4 November 2026, branch `reliability`; the
    user asked for more reliability testing). Three suites stay in the tree:
    `apps/sighurt-browser/tests/soak.sh OUT [MINUTES]` (demo and Wasm engines, pixman sway:
    20-tab churn, history, zoom, 16 sizes over scales 1–2, hiding, configuration reloads with
    an invalid file every third cycle, the clipboard both ways; RSS, VmHWM, descriptors,
    threads, targets, views, buffer bytes and the glyph cache sampled at each cycle's end and
    held to bounds; quit within 5 s; the session restored), `faults.sh OUT` (directories,
    session locks, failing writes, broken and huge sessions, invalid configurations, the
    compositor killed, signals, a crashing page, 200 `tab.new` and 1000 resizes) and seven
    terminal tests in `tests/tui.rs` (200 SIGWINCH, a silent or garbage probe answer, 1 MB of
    random input, the terminal closed, `--dump` of the slow page). *Measured* (debug sig, this
    desktop): 19 cycles in 617 s with RSS 96.5–98.0 MiB from cycle 2 on (no climb), 18 fds, 22
    threads, 9 targets and 4.6 MB of buffers at every cycle's end, no placement error; soak
    143/143, faults 93/93. *Fixed*: SIGHUP quits saving the tabs (it killed the window and
    `--dump` unsaved; the terminal keeps its own handler); SIGXFSZ has a no-op handler, so a
    write over `ulimit -f` fails with EFBIG instead of killing sig with a core dump; a SIG_DIAG
    line that can't be written no longer panics (stderr a closed pipe ended sig with 101); a
    session that can't be saved, at startup or on a failed write, is a notice, not only a log
    line (once until a write works; the previous file stays whole); a failed view's status
    text is cleared, so the strip says why it failed. *Open*: the terminal's SIGHUP restores
    the terminal and re-raises without the last session write (at most 1 s of changes lost);
    under `ulimit -f` the SHM buffers (memfd) can't be sized either, so pages don't present.
128. **A second measured optimization pass: the CPU backend and the sixel encoder** (4 November
    2026, branch `opt2`, merged dbcb533; bench/HYPOTHESES.md H-START1, H-CPU1, H-CPU2, H-TUI1,
    H-SHM1, H-MEM1, each written before it was measured; release builds, this desktop, headless
    sway 1280×800, interleaved runs with fresh XDG directories). *Kept*: the CPU backend paints
    straight into the buffers' B, G, R, A byte order instead of swapping red and blue over the
    whole buffer after drawing (H-CPU1: the home page surface 427 → 181 µs a frame in the
    microbenchmark, 1769 → 687 µs at 200 %; in sig, chrome.sh with the cpu renderer, page
    1.78 → 1.18 ms, chrome 0.200 → 0.166 ms, status 0.205 → 0.167 ms), glyphs blended a row
    slice at a time (H-CPU2, beyond the spread only at 200 %: home 695 → 648 µs), and the sixel
    encoder quantizing each run of equal pixels once and visiting each colour only over the
    columns it spans (H-TUI1: example.com 2527 → 1206 µs a frame, byte-identical output; all 252
    registers still defined, decision 121). Every golden image stayed byte-identical. *Not
    supported, reverted*: the font scan on its own thread with the window created first
    (H-START1: exec → first chrome frame 5.00 → 5.10 ms; release startup is about 7 ms in all,
    the font scan 2.3 ms of it — the 35 ms first paint of H-UI2 was a debug-build figure).
    *Rejected*: pre-faulting new SHM buffers with MADV_POPULATE_WRITE (H-SHM1: a page-surface
    show 1.16 → 1.59 ms). *Measured, nothing to fix*: 20 cycles of tab churn with the demo and
    Wasm engines keep RSS within −4.0 … +0.7 MiB from cycle 5, the SHM bytes and the glyph cache
    identical at every cycle's end (H-MEM1, `bench/memory/churn.sh`); the shaped-text, glyph and
    snapshot caches are bounded by construction. New harness pieces: `bench/startup/startup.sh`,
    a hover phase and `CHROME_BUILDS`/`CHROME_RENDERERS` in `bench/render/chrome.sh`, the ignored
    timing tests `frame_cost` (sighurt-ui) and `encode_cost` (sighurt-tui). *Open*: the kitty
    encoder spends 11–12 ms a page frame in zlib level 6 (a faster deflate backend would change
    flate2's features for Servo's graph too); the owner loop was not re-profiled (`perf` is not
    available in the sandbox); a text-mode layout of a 20 000-node snapshot takes 7 ms, once per
    snapshot. The host's `rgba_to_argb8888` lost its last caller and is gone.
129. **Tab commands, the keymap's hovered link, and `location.focus <text>`** (4 November 2026,
    branch `features`, merged c6f8fb4; the user: "add in obvious features that are missing in a
    way that goes with the philosophy and design"; the feature set was chosen by the deep-design
    agent and amended after GPT-6 Astra's review — the design and both reviews are in the
    session's records, the amendments summarized here). `tab.new [url]` opens the address
    through the same path as `page.open`; `tab.duplicate` makes a tab right after the selected
    one at its committed address, zoom and chosen engine; `tab.move left|right|<n>` wraps for
    left and right and clamps `n`; `tab.reopen` reopens the most recently closed tab from a
    bounded list of ten `ClosedTab { url, title, engine, zoom }` records (an address, never the
    history; recorded only by a close that removed a tab, the page's own `window.close()`
    included; `MAX_TABS` checked first). `location.focus <text>` focuses the line with that text
    (`Effect::Focus(Chrome)` then `Effect::LineText`; `ChromeEvent::LineText` in the chrome API;
    the terminal's line does the same), which is how `:` types itself now. The keymap's
    `TabInfo` gains `link` — the hovered link as a document-scoped URL the router would open
    (http, https, file; at most 8 KiB, dropped rather than shortened; cleared at a new document
    and on `ViewFailed`), never the raw status text, so the example keymap's `y f` copies a link
    and nothing reinterprets page text as command syntax — and `fullscreen` (for decision 132).
    The example keymap binds `u` to `tab.reopen`, `/` to `page.find` and `:` to
    `location.focus :`. With the same commit the API for find in page and fullscreen landed with
    honest stubs: every adapter answers `EngineCommand::Find` and `ExitFullscreen` with
    `Unsupported` and reports `find_in_page: false` and `fullscreen: false` until its lane lands
    (decisions 130–132); `page.find [text]` refuses text over 1024 bytes at parse time, and the
    `FindCommand` variants each name their search (and `Search` its document) so a late result
    is recognisably stale. *Verified*: core tests for every command and bound (reopen after 11
    closes, the last-tab guard, `MAX_TABS`, a chosen engine; the link's schemes, size and
    clearing), API parse round trips, chrome and terminal `line_text` tests, the example
    keymap's tests, headless.sh 145/145 (`:tab.new demo://pattern`, `:tab.move left`, `x` then
    `u`, the saved order), ui 35/35, the workspace tests, the Servo, WPE and NetSurf crates
    checked. *Left out, with reasons*: bookmarks (a `[keywords]` entry without `{}` already is
    one, and sig never rewrites the user's file); per-site zoom memory (decision 29);
    `sig://history` and a downloads page (after completion exists).
130. **Find in page** (4–5 November 2026; branch `find` and the engine commits 874dcb0…6fd6335,
    merged 7c4eff9 and 6aadf40; design [features-2026-11-04.md](features-2026-11-04.md), lane B
    with the amendments after Astra's review). `page.find [text]`, `page.find-next`,
    `page.find-previous`, `page.find-stop`. The core keeps one search per view
    (`tabs::Find`), smart case (an upper-case letter makes it case-sensitive), wrap-around
    always, and drops a result whose search or document is not the view's; a new document or
    `ViewFailed` ends the search. Every find command on a view is `Effect::Find`; the runtime
    offers it to the frontend (`Frontend::find`), then to an engine that declares
    `find_in_page`, and otherwise answers `BrowserEvent::FindResult { supported: false }`, so
    there is one result path and "<engine> can't find in page" is said once. The find field
    is the chrome's own editor mode, never a prefix on the address line (an absolute path
    starts with `/`): `page.find` with no argument opens it (`Effect::FindField`,
    `ChromeEvent::FindField`), each edit searches, empty text stops, Enter keeps the search
    and returns to the page (so `n` and `N` continue), Escape stops it. `Snapshot::find`
    carries the contained text and the counts; the standard and line chromes and the
    terminal's bottom line show "3 of 12", "12 matches", "no matches" or "not supported by
    <engine>". In the terminal's text mode sig searches the page's logical text itself, with
    any engine that has page text (Servo included), answers when the first snapshot arrives,
    and ends every search at a mode switch. *Engines*: WPE WebKit through its find controller
    (total only: the GLib layer drops the match index; `search_finish` at each new-document
    commit, since a page restored from the back-forward cache keeps its marks), CEF through
    `cef_browser_host_t::find` (current and total; operations run as UI-thread tasks so a
    result is stamped with the search current when it arrives), Ladybird through LibWebView
    (current and total; shim ABI 3 adds `lb_find_in_page`, `lb_find_next`, `lb_find_previous`,
    `lb_find_stop`), NetSurf through its synchronous search (found only; the frontend wraps,
    which 3.11 does not), the demo engine for the tests; Servo 0.7 has no find API and says
    so. Each `FindCommand` names its search and `Search` its document; WPE and Ladybird stamp
    answers from an in-order queue of unanswered operations, so a late answer is never
    labelled with a newer search. *Residual*: CEF's routing of results from a stopped
    session could not be confirmed without its source; the next result replaces a wrong one.
    *Verified*: core tests (reordered results, navigation during a search, next with no
    search, smart case), goldens for the find field in both chromes with every older golden
    byte-identical, headless.sh 152/152 with its find checks, ui 35/35, the terminal's tests
    (text-mode find, the first-snapshot and mode-switch cases), and a direct test in each
    engine's suite (WPE `finds_in_the_page`, CEF offscreen section 5 and 38 unit tests,
    Ladybird `tests/find.rs`, NetSurf `tests/engine.rs`).
131. **Visited history and inline address completion** (4–5 November 2026; branch `hist`, merged
    4150f99; design [features-2026-11-04.md](features-2026-11-04.md), lane C with the
    amendments after Astra's review). The core emits facts and reads no clock:
    `Effect::Visited { url, title, commit }` for a commit that pushes a new document in the
    view the active tab shows, http or https only, without userinfo, the fragment stripped, at
    most 8 KiB, never from an engine launched with ephemeral storage, never from a restore or
    traversal, and only while `[history] remember` (default true) is on; a title updates only
    the visit of the commit it belongs to (`View::visit`: url and document), so a late title
    cannot bring back a forgotten page. The runtime owns the store (`sighurt-runtime`'s
    `history`: at most 5 000 visits and a byte budget under 4 MiB, least recently visited out
    first, visits older than 90 days dropped at load, a file over 4 MiB refused before parsing
    and kept aside) and the file `history.toml` in the state directory (0600, atomic write and
    fsync, a one-slot mailbox written at most every 30 s and only when changed, once more at
    quit, under the session's lock so a second sig completes from it and never writes it).
    Forgetting is acknowledged: `history.clear` and `site.forget [host]` are
    `Effect::ForgetVisits { request, host }`, the pending save is superseded and the file
    written at once, also with remember off, and the answer (`VisitsForgotten`: done, here
    only because another sig owns the file, or not written) is a notice; `.broken-*` copies
    are not touched. Turning remember off drops the visits in memory; `--dump` has none.
    Completion is a query, never a snapshot field: `ChromeAction::Complete { request, prefix }`
    answered in the same loop pass with `ChromeEvent::Completions` (at most 8, contained), the
    terminal asking the runtime directly; the address line shows the rest of the newest
    matching address in the muted colour after the caret (the prefix rule skips `https://`,
    `http://` and `www.`), Right or Tab at the end takes the exact URL, and the suggestion
    goes when the text changes, the caret leaves the end, anything is selected, a composition
    is under way, the line is a `:` command or the find field, focus leaves or the tab
    changes. *Measured* (this desktop): 5 000 visits are 807 KB, serialized in 12 ms, written
    and synced in 16 ms on the NVMe state directory (79 ms on the HDD), read in 37–47 ms.
    *Verified*: core `tests/history.rs` (every excluded case, reloads and traversals, a title
    after a clear), the runtime's store and writer tests, goldens `completion-150.png` in both
    chromes with every older golden unchanged, the terminal's unit and pty tests against a
    seeded file, headless.sh `history` (the ghost text, Tab pixel-identical to typing the URL,
    `history.clear` emptying the file at once) in 161/161, faults.sh 98/98 with a second
    instance and a read-only state directory, ui 35/35, the workspace tests (1145). *Left
    out*: a `sig://history` page and a list of suggestions (after this has been used).
132. **Fullscreen: the window's, and a page's as a fact the core judges** (4–5 November 2026;
    branches `host` (dde8d60) and `fullscreen` (merged 4af7aab), the engine commits 19e24d0,
    08619eb and 1cdecf8; design [features-2026-11-04.md](features-2026-11-04.md), lane D with
    the amendments after Astra's review; plan §17). The host can ask for and leave fullscreen
    and reports the toplevel's state with every configure, state-only changes included
    (`Host::set_fullscreen`, `WindowConfigured { fullscreen }`). The core
    (`sighurt_core::fullscreen`) keeps three states apart: what the user asked for
    (`browser.fullscreen`, `f11` in the example configuration), what the window is
    (`BrowserEvent::Fullscreen`, the frontend's report of the compositor's answer; two toggles
    before an answer never both ask for the same thing, and the compositor ending fullscreen
    resets the toggle) and the page that holds element fullscreen (a view and its document).
    A page's fullscreen is a fact the engine reports (`EngineEvent::FullscreenChanged`), since
    Servo and CEF only notify: the core accepts it only for the shown view's current document,
    with the window focused and an activation within 5 s that it uses up, says so with a
    notice ("<host> is fullscreen. Escape leaves it.") and puts the window in fullscreen;
    anything else is answered with `ExitFullscreen`. Every way out (`page.exit-fullscreen`,
    another tab, a new document, the view failing or closing, the window losing the keyboard,
    the compositor, the user's toggle, the engine's own `false`) ends it at once and returns
    the window to what the user had chosen, without waiting for the engine. **Escape is the
    one key the core takes itself**: while the shown view holds a page's fullscreen and the
    page has the keyboard, an unmodified Escape press that the keymap passes runs
    `page.exit-fullscreen`, its repeats and release taken with it; a press passed before
    fullscreen began is not taken. No configuration can remove it (the example keymap also
    binds Escape to the command while `TabInfo::fullscreen`). In fullscreen a chrome lists its
    surfaces only while it has the keyboard, a notice shows or it draws the page area itself
    (`Snapshot::fullscreen`; the status carries only a fresh notice then), so the controls
    stay reachable and nothing new is drawn (every golden unchanged). The terminal has no
    window fullscreen (`browser.fullscreen` says so) and shows a page's as the notice alone.
    *Engines*: Servo (`notify_fullscreen_state_changed`, `WebView::exit_fullscreen`; it
    requires transient activation itself and says nothing when a fullscreen document goes, so
    the adapter reports `false` before the new commit, a crash or a close), CEF
    (`on_fullscreen_mode_change`, `exit_fullscreen`), WPE WebKit (`enable-fullscreen` on; the
    adapter sets and clears `WPE_TOPLEVEL_STATE_FULLSCREEN` on its toplevel at WebKit's
    `enter-fullscreen` and `leave-fullscreen`, keeping the other state bits), the demo engine
    for the tests (`demo:fullscreen`, `demo:fullscreen-unasked`); Ladybird, NetSurf and Wasm
    have none and are neither heard nor told. *Known limit*: after a WebKit web process
    crashes while its page is fullscreen that view cannot enter fullscreen again (WebKit's WPE
    `closeFullScreenManager` is not implemented); it fails closed. *Verified*: 22 core tests in
    `tests/fullscreen.rs` (every refusal and every way out, the Escape override with its
    release and repeats, superseded answers), the host suite 20/20, chrome tests for both
    chromes, headless.sh `fullscreen` (26 checks: f11, the line over the page, the notice, a
    click entering and Escape leaving, the unasked page refused, `bindings` with Escape
    unbound, f11 during a page's fullscreen, the compositor ending it), the terminal's test,
    and a direct test in each engine's suite (Servo `the_page_goes_fullscreen`, WPE
    `goes_fullscreen` including a crash while fullscreen, CEF offscreen section 6).
133. **Terminal images: sixel over sixel and never a blank under a picture, every image paced,
    a hidden tab's image held** (5 November 2026, branch `tuifix`; the user: "this
    bug with the TUI version that makes the entire sixel ui flicker black once every half
    second or so", only under tmux, and "the browser has a tendency to crash when I switch
    tabs quickly"). *The flicker*: since decision 121 the terminal wrote spaces over the page
    rows before every sixel, so that tmux drops its copy of the previous image. tmux 3.8
    (image.c, screen-write.c) frees a stored image when any cell is written over it and then
    redraws the whole pane, so the rows were black until the next image had arrived. A sixel
    for the place and layout of the one on the rows is now written over it with nothing in
    between, and not at all when its bytes are the same (`Tui::sixel_placed`: a still page
    writes nothing); only a new layout, or rows that held text, are blanked first. *The
    crash* was the terminal's, not sig's: Rio 0.5.28 aborted twice that morning in
    `VulkanImageTexture::upload_rgba` with `queue_submit(oneshot): ERROR_DEVICE_LOST` (NVIDIA
    Xid 109 in the kernel log for Rio's pid at both times), and sig died with its terminal.
    Rio destroys an image's Vulkan texture as soon as the image is covered or erased, without
    waiting for its frames in flight; what loses it the device is an image erased a moment
    after its upload, which a tab switch did (blank, then the shown tab's frame re-sent at
    once, unpaced, 30 times a second with the key held), with sixel and with kitty. Now every
    image write counts against the frame interval, a frame re-sent for a newly shown tab
    included, and a hidden tab's image is deleted or written over only once the last image
    has been up for its interval and at least 250 ms (`MIN_IMAGE_LIFE`), the shown tab's
    frame going over it in the same write when it has one; so another tab's picture can stay
    under the shown tab's title for up to 250 ms. *Inside tmux* a placed page picture is never blanked while the layout stays (the user,
    after trying a first version that re-sent a quiet page's picture after a blank, 400 ms
    after its last frame: "when anything gets updated it flickers still … make it so that
    it never flickers"; that rewrite showed on their display as a blink after every burst of
    typing, scrolling or reloading, and is gone). Each sixel goes over the one before; a view
    with no frame yet (a navigation that makes a new view, an engine switch, a tab not shown
    before) keeps the old picture until its first frame replaces it, and the rows are blanked
    only when they must say something (an error, a `sig:` page, a new tab's first load). tmux
    keeps every sixel written over another, at most 20 in the server, and replays them,
    oldest first, when it redraws the pane: 19 sixels, about 230 KB, within 300 ms of a
    window switch. That replay is the accepted price, because tmux frees a stored sixel only
    when text is written over it, and that is a visible redraw. A cap on the stack was tried
    and dropped (a blank every few frames blinks, and in Rio spaces over a shown sixel are
    what loses Rio its device: a cap of 8 killed Rio during the plain animation check).
    Proof at the byte level: the pty test `nothing_is_written_on_the_page_rows_under_a_picture`
    (sig's own bytes, with TERM as tmux and as xterm, through typing into the page, reloads,
    the address line, the find field, a tab switch and back, a notice, a navigation) and
    real-terminals.sh `still` (tmux's output to Rio through `sixel-tap.py`: 0 writes on the
    page rows, against 145 for the version with the rewrite). What can still blank is by
    design (a resize, a text/graphics switch, `chrome.refresh`, a page with no picture) or
    Rio's (it sometimes renders a frame of nothing when a sixel replaces a sixel: 2 of 630
    screenshots on its Vulkan renderer with no write from sig or tmux, 0 of 637 on its CPU
    renderer). *Measured* (private headless sway
    1280×800, Rio 0.5.28 on Vulkan on this desktop's NVIDIA GPU, tmux 3.8;
    `frontends/sighurt-tui/tests/real-terminals.sh`, scenarios `rio-tmux-sixel`, `rio-sixel`,
    `rio-kitty`, a tap on tmux's output counting the sixels it sends): flicker under tmux on
    the animation page, flashed screenshots of 200: 23 before, 0 after; a still page: 0
    bytes, 0 sixels, 0 flashes of 100; a tab storm (30 a second for 25 s): Rio died before in all three
    setups, survived after under tmux, alone with sixel and alone with kitty. Three pty tests fail against the code before
    (`sixel_frames_go_over_each_other…`, `a_sixel_frame_that_is_the_picture_on_the_rows_is_not_written`,
    `a_tab_switch_writes_over_the_hidden_tabs_sixel_and_a_storm_of_them_is_paced`). **Known and outside sig**: Rio 0.5.28 under tmux loses its device on tmux
    pane redraws (window switches, a resize) with any sixel shown: it died within 3 to 12
    switches whatever sig had stacked, and with one still sixel written by `cat` and no sig
    running. sig cannot prevent that; it should go to Rio's maintainers. *Workaround, measured*:
    with `[renderer] use-cpu = true` in Rio's `config.toml` (no GPU library mapped in Rio's
    process, where the Vulkan renderer maps 116 segments) Rio survived every run that kills
    its Vulkan renderer (20 window switches with a refresh and two resizes on a still page
    and on the animation, the tab storm, the `cat` control), showed the images correctly and
    was not visibly slower (`RIO_USE_CPU=1` in real-terminals.sh). Also: Rio alone with
    sixel forced shows an empty frame now and then when one sixel replaces another (3 of 200;
    Rio alone picks kitty, which shows none). The measurements lost the GPU device for
    private Rio processes about twenty times, the desktop session unaffected. With this
    change the terminal's report fills `keymap_indicator`, and the terminal tests compare
    diagnostics objects whatever their key order (`servo-script` turns on serde_json's
    `preserve_order` for an all-features build, which had failed three of them).
134. **The example configuration separates the modes cleanly** (5 November 2026, branch `modes`,
    merged 31c61e9; the user: "not being in insert mode makes it so that you can't write any
    text into UI text boxes in the browser. The separation should be clean: in normal mode your
    typing goes only to browser commands and with insert mode your typing goes to the browser
    and all commands (except escape …) stop listening"). NORMAL gives the page no key and no
    text: bound keys run, and every other key, modifier and dead key is taken with its repeats
    and release, a page field focused or not (the `typing` exemption is gone for this keymap).
    So the page stays usable from NORMAL, the arrows, PageUp, PageDown, Home, End, Tab and
    Shift+Tab are bound to `page.send-key` of that key; so are Space, Shift+Space and Enter,
    but only while no page field has the keyboard (`Scope::NoField`: `page.send-key space`
    types a space, and Enter submits a form). INSERT passes every key, the `Always` chords
    included (ctrl-o, ctrl-r, alt-1…9, f11, the terminal's ctrl-c and ctrl-l), and takes only
    an unmodified Escape: back to NORMAL, or `page.exit-fullscreen` first while the page holds
    element fullscreen, keeping the mode. In the address line and the find field both modes
    apply NORMAL's `Always` bindings whose first key types nothing; the mode is about the
    page. Clicks reach the page in both modes and change no mode. *API*:
    `Keymap::page_takes_text() -> bool` (default true, so `bindings` is unchanged), asked by
    the core after every update: while it is false, input-method text and pastes meant for
    the page are dropped, `Effect::PageTextInput` is `None` (the window enables no input
    method for the page, the terminal has no paste target), and the terminal's text mode
    opens no field editor (a notice instead; an option chooser still opens);
    `BrowserState::page_takes_text`; `Frontend::page_input` takes `takes_text`. *Verified*:
    the example crate's tests (NORMAL in a field runs commands and passes nothing, the
    navigation keys with repeats, INSERT passing every former `Always` chord in both
    frontends, Escape during fullscreen, sequences), the core's
    `a_keymap_that_gives_the_page_no_text_gets_it_no_input_method_and_no_text`, the terminal's
    `graphics_mode_gives_a_focused_field_keys_and_pastes_only_in_insert` and the text-mode
    test, headless.sh `example`, the workspace tests; `coexist.sh` and engines.sh `showcase`
    were changed to enter INSERT before typing and are run in the release verification
    (decision 144). *Not stopped*: a middle-click paste of the primary selection is a mouse
    action and still reaches the page in NORMAL.

135. **A third optimization and reliability pass** (5 November 2026, branch `opt3`; the user:
    "Continue optimizing and improving reliability a bit more"). *The terminal's SIGHUP* only
    sets a flag and wakes the loop, which quits as for SIGTERM: the session and the history
    are written and the terminal is restored on the normal path. A hung-up tty fails writes
    with EIO, so nothing waits on it. This closes decision 127's open item; `tui.rs` tests it
    with a SIGHUP and with the pty as sig's controlling terminal closing, and both tests fail
    against the old handler (which restored the terminal in the handler and re-raised). The
    exit status of a closed terminal is 0 or 1 by which sig sees first, the signal or the
    failed read; never a death by signal. *Temporary files*: the history's `.tmp` of a dead
    writer was already removed by the lock's owner; now tested, and faults.sh checks that a
    live owner's temporaries are left alone. *Seeded tests* (decision 126's harness): the core
    driven with engine answers in random orders (a page is fullscreen only in the shown view's
    current document with the window focused; nothing is sent to a view after `CloseView`;
    `ExitFullscreen` only to engines that have fullscreen), the history file and store, the
    new commands, and the example keymap's modes (`-p sighurt-config-example` joins the fuzz
    line). They found one fault: control characters in find text reached the engines, and WPE
    WebKit refuses a NUL, which marked the view as unable to find for its whole life. Control
    characters are now spaces before the text is trimmed. soak.sh covers find, the tab
    commands, fullscreen and history with `remember` flipped: 207/207 in 10 minutes (RSS
    100.9–101.7 MiB from the second cycle, 25 fds, 24 threads); faults.sh 100/100. *Measured*
    (bench/HYPOTHESES.md H-START2; release, startup.sh, 10 interleaved runs, this desktop,
    headless sway): the history file is read on its own thread and handed over a channel, not
    before the first frame. With 5 000 visits, exec to the first chrome surface went from 35.4
    to 20.0 ms and to the page's first frame from 35.8 to 20.9 ms; without a history nothing
    moved. Completion answers nothing until the file is in, then both frontends ask again.
    *Left alone, measured*: completion over 5 000 visits (at most 157 µs a keystroke), the
    owner loop's per-pass work for find, history and fullscreen, ghost-text shaping. *Test
    harness*: `tui.rs`'s `wait` checks its condition once more when time runs out (a paced
    tab-storm test failed one run in three without it), and the session writer's
    failed-write test no longer races a queued save. *Open*: inside nix-shell, exec to `main`
    takes about 15 ms because the loader searches `LD_LIBRARY_PATH` for the Wasm engine's
    FFmpeg and its 105 libraries; loading FFmpeg when a guest first uses media would remove
    most of it.

136. **Internal pages: `sig://help`, the `sig` module, configured commands** (5 November 2026,
    branch `pages0`, merged f0def28; the user: "add in a command called help that opens a new
    tab … with all relevant sig information and help that a new person might need. The page
    should use pure wasm through sig's wasm engine", "adding in new commands in the
    configuration should not mean you hardcode it into the browser", "Add in more different
    sig pages"). The design is [pages-2026-11-05.md](pages-2026-11-05.md): the deep-design
    agent's review, then amendments A1–A10 after an outside review
    ([reviews-pages-astra.md](reviews-pages-astra.md)), which are binding. *Pages*:
    `sig://help` (with `/keys`, `/commands`, `/config`, `/pages`, `/engines`,
    `/terminal-frontend`, `/about`), `sig://config` (137) and `sig://terminal` (138) are Wasm
    guests under `pages/`, built for wasm32 by `crates/sighurt-pages`' build script (a nested
    cargo, or `SIGHURT_PAGES_PREBUILT`) and embedded; `PAGES` is the one table of names,
    titles, modules and grants that the core and the engine both read. `sig://home` stays the
    chrome's. *The core* routes them (`Route::Page`), records each view's page for the view's
    life, refuses every `sig:` address a non-internal page asks for, and routes a restored
    session's addresses again. *The engine* loads an internal document from the embedded
    bytes with origin `sig://<name>`, a deny-all network policy and an import denylist, and
    links the privileged import module `"sig"` only for it: requests (`request`, `poll`,
    `reply`, `cancel`), an ordered input queue with a paste marker (512 records, 256 KiB),
    and terminals by session id. A view's kind is fixed for life; loaded modules and workers
    never get the module. *Services*: `Service::Page(PageRequest)` (`Info`, `ConfigRead`,
    `ConfigCheck`, `ConfigWrite`, `PtyOpen`), granted from the recorded page and its grants
    (help: Info; config: ConfigRead and ConfigWrite; terminal: Pty); `ConfigWrite` and
    `PtyOpen` also need the shown tab with the keyboard and an activation they use up. The
    help page's facts come from the browser (`page_info`: the command table, the keymap's
    `describe`, the build's engines, the configuration in use), so it cannot go stale.
    *Input hold* (A1): after the front tab changes without the user choosing it, keys, text
    and pastes are dropped, with a notice, until a click in the page or a command.
    *Configured commands*: `[commands]` names argument-less aliases of up to 8 built-in
    commands (at most 64, no alias of an alias, no built-in's name), validated at load;
    `Command::Custom` exists only through a `CommandSet` that knows the table, so a bare
    unknown word is still an error, and the chromes and the terminal keep the line open on
    one. `help` is the default alias `tab.new sig://help`: configuration, not a command of
    the core. The example configuration binds `?` and F1 to `help` and `d` to `tab.close`
    (the user: "closes the current tab when I click d"). `Keymap::describe` and
    `TabInfo.internal` are new in the keymap API; `TextInputEvent.paste` marks a paste (the
    terminal's bracketed paste; the window has no distinct paste yet). *Measured*: a
    demo+Wasm debug `sig` grew 2.7 % (the help module is 117 KiB); the nested build takes
    1.3 s clean. *Verified*: `crates/sighurt-core/tests/pages.rs`, the engine's pages and
    view tests, `crates/sighurt-pages/tests/blobs.rs`, headless.sh `pages`, tui.rs
    `sig_pages_need_graphics_and_say_so`; in the terminal the pages need graphics (they are
    drawn and have no text mode).

137. **`sig://config`: the configuration read and edited in the browser** (superseded by
    decision 142 the next day: the editor page is gone; 5 November 2026,
    branch `pagecfg`, merged 0d040bf; the user: "it would genuinely be pretty cool if you
    could go and see and edit your configuration inside of the browser"). A plain text editor
    as a Wasm guest (`pages/sig-page-config`): grapheme-aware caret and selection, undo and
    redo (1 000 steps, 4 MiB), light TOML colouring, a problems panel whose rows jump to
    their line; the text is checked 400 ms after the last change with the core's own
    validation, and saved only by Ctrl+S or the Save button. *The runtime*
    (`sighurt_runtime::page_config`) reads, checks and writes: a write names what it replaces
    (`file <target>` and its contents, or `missing <target>`), takes an advisory lock next to
    the resolved target, reads the file again and refuses a stale write; it writes through a
    dedicated `persistence::replace_config` (an exclusive temporary, the target's mode kept or
    0600 for a new file, fsync, rename, fsync of the directory), follows a symlink without
    replacing it, refuses a read-only file or directory with a message, and caps the file at
    256 KiB. An editor that takes no lock can still race it; documented. A save is taken into
    use at once (`ConfigReloaded`, and the frontends' own reload step, so colours, fonts and
    command names apply for a symlinked file the watch cannot see); the core ignores a reload
    equal to the configuration in use. Restart-only settings are named in the answer.
    *Verified*: 13 runtime tests (eight writers racing: exactly one saves; the lock held;
    symlinks, modes, the cap), 24 guest tests, headless.sh `config-page` (10 checks on a
    symlinked configuration: typing, Ctrl+S, the new tab colour, a new alias run from `:`, an
    invalid save refused, a stale file refused then read again), tui.rs
    `sig_config_is_edited_and_saved_in_the_terminal`.

138. **`sig://terminal`: a terminal whose emulator is sandboxed and whose shell is not**
    (5 November 2026, branch `pageterm`, merged aaadd81; the user: "See if you can add in a
    sig://terminal that is like a super simplified and wasm-sandboxed terminal … launch nvim
    inside of the browser and edit your configuration"). Off by default: `[pages.terminal]
    enabled = false`, and `command` for the program (else `$SHELL`, else `/bin/sh`). **It runs
    a shell with all the user's rights; only the emulator runs in the Wasm sandbox**, and
    README, SECURITY.md, the default configuration and the page's own start screen say so.
    Nothing starts on opening the page: Enter in the shown, focused page starts the program,
    one per document and 8 at once. *The runtime* (`sighurt_runtime::pty`) opens the pty
    (rustix, close-on-exec from creation), spawns with `setsid`, the controlling terminal,
    default signal dispositions and `close_range` over every other descriptor (a kernel that
    cannot seal them fails the launch), a scrubbed environment (`TERM=xterm-256color`), no
    shell between sig and a configured command, and keeps one watcher thread with the
    unreaped child and a pidfd per program. The master goes to the engine once, by session
    id, with no descriptor in any API type. Ending (the document replaced, the tab closed,
    the setting turned off, quit) sends SIGHUP and SIGCONT to the process group, SIGKILL after
    2 s, then reaps; the core holds the allowance until the reap is reported. A job in another
    process group or one that ignores the hangup can outlive it, as in any terminal;
    documented. *The engine* (`sighurt_engine_wasm::pty`) moves bytes on its own thread with
    bounded queues (1 MiB out, 64 KiB in) and never blocks the guest. *The guest*
    (`pages/sig-page-terminal`) is vt100 0.16.2 (MIT, pure Rust; its dependencies were in
    the lock) with xterm key encoding, answers only DA1, DSR and CPR, and filters pastes (no
    ESC or other controls but tab and newline; bracketed when asked). `sig://terminal/config`
    runs `$VISUAL` or `$EDITOR` on the configuration file. *Keys*: on this page the example
    configuration's INSERT gives Escape to the program, and `ctrl-\ ctrl-n` leaves INSERT (so
    `ctrl-\` alone never reaches the program). *Verified*: headless.sh `terminal-page` (24
    checks: a shell, `echo`, `stty size` following a resize, nvim writing a file, `exit` and
    restart, 20 s of `yes` with another tab responsive, every way of ending leaving no
    program and no zombie, descriptors 17 → 17 over 20 cycles, the setting off), faults.sh
    `terminal` (100 open-close cycles with descriptors and threads unchanged; no shell
    outlives sig after quit, SIGKILL, SIGTERM, SIGINT, SIGHUP or the compositor killed),
    tui.rs `sig_terminal_runs_a_shell_in_the_terminal_frontend`, 13 runtime, 11 engine and 31
    guest tests. *Not there*: scrollback, mouse reporting, the title, the clipboard, images;
    REP, DECRQM, XTGETTCAP, OSC 11. A paste and held keys across an involuntary tab change
    are tested in units only.

139. **An outside review of the pages' implementation: five findings, all fixed** (5 November
    2026; [reviews-pages-impl-astra.md](reviews-pages-impl-astra.md); branches `pagefix` and
    `pageterm`). It found no way for a web page or an ordinary guest to reach an internal
    page, the `sig` module or a page service. (1) A held key's repeats lifted the input hold
    and followed a new page: the core now records where each fresh press went
    (`pressed`, by seat and key), drops a repeat whose press went elsewhere, never delivers a
    release to another page, and lets only a fresh press lift the hold. So a key held while
    the keyboard moves to the chrome no longer repeats there. (2) `ConfigWrite` and `PtyOpen`
    were allowed with the window unfocused: both need the focused window now, checked before
    the activation is used up (the terminal frontend, which reports no focus, still
    allows). (3) An internal page's requests and cancellations reached the core only after a
    drawn frame: unreported work is part of the worker's wake condition. (4) A guest trap
    kept a terminal's master until the view closed: a failed step revokes the document's
    requests, terminals and input before `ViewFailed`. (5) The terminal's command line closed
    on a command that does not parse: it stays open with the error, as the chromes' lines do.
    Each has a test that fails without its fix (`crates/sighurt-core/tests/pages.rs`, the
    seeded `fuzz_pages`, the engine's `tests/runtime.rs`, the terminal's unit tests). Also:
    the terminal's home page no longer claims sig's pages are not shown in the terminal, and
    "no such page" in both frontends points at `sig://help`.

140. **Bindings for some addresses; the terminal pages leave INSERT on `ctrl-escape` or `f12`**
    (6 November 2026, branch `keys`, merged 056a4dc; the user: "I am having issues leaving
    insert mode when in the terminal. Maybe making it be ctrl-escape would make more sense
    maybe? Can you also make sure this is not really hard-coded. I want the configuration to
    have control over the bindings, add in a way for the configuration to set url-specific
    bindings so that this binding change can live in the configuration entirely"). This
    amends decision 138's *Keys*. `sighurt_api::keymap::UrlPattern` is the one address rule
    both keymaps use: `scheme://host` and an optional path prefix at a segment boundary,
    scheme and host ASCII case-insensitive, `*.` for the hosts under a domain as `[routing]
    hosts`, printable ASCII, at most 2 KiB, matched against the shown tab's committed address
    (never one loading, never a link). Of several matches the most specific wins: an exact
    host, then a longer wildcard, then the longer path. *The example configuration* gets
    `table::SITES`: a site's table for a mode replaces that mode's general table while the
    page has the keyboard, so a site can take a binding away. `lib.rs` names no page;
    `TabInfo::internal` stays in the API and neither keymap reads it. `sig://terminal` and
    `sig://config` get `INSERT_PROGRAM`: Escape goes to the program, `ctrl-escape` (the user's
    choice) or `f12` returns to NORMAL; `ctrl-\ ctrl-n` is gone (AltGr on Nordic layouts).
    `ctrl-escape` arrives in the window and through the kitty protocol (`CSI 27;5u`); a
    legacy terminal, and tmux by default (the user's setup), send it as a plain ESC byte, so
    there it is Escape and reaches the program, and `f12` (`CSI 24~` everywhere, any layout,
    no AltGr) is the way out. The terminal page's hint points at sig://help/keys instead of
    naming a key. *The `bindings` keymap* reads `[keys.url."<pattern>"]` and
    `[tui.keys.url."<pattern>"]`: with page focus on a matching address the most specific
    table comes before `[keys.page]` and `[keys]` of its layer. At most 64 tables; bad or
    duplicate patterns are load errors; there is no unbinding. Both keymaps' `describe` list
    site bindings "on <pattern>". A page that commits a matching address gets those bindings,
    which grants nothing. *The terminal's parser* now also reads xterm's modified-key form
    (`CSI 27;modifiers;code~`, which tmux sends with `extended-keys always` in its xterm
    format); it dropped every such key before (7d53b5d). *Verified*: sighurt-api's pattern
    tests and `fuzz_url_patterns_parse_and_match`; the example crate's terminal-page and
    committed-address tests and its seeded test with random addresses; five core tests in
    keys.rs and the configuration's seeded test with `keys.url` tables; tui.rs
    `sig_terminal_runs_a_shell_in_the_terminal_frontend` (Escape reaches the shell, kitty
    ctrl-escape and f12 leave INSERT); headless.sh `terminal-page` 27/27; faults.sh
    `terminal` 9/9; the parser's `xterms_modified_key_form_is_the_key_with_its_modifiers`.

141. **`sig://home` is the chrome's own page in both frontends, built from the browser**
    (6 November 2026, branch `home`, merged 45d1e30; the user: "Currently sig://home is
    totally empty on the TUI frontend … make it be displayed properly and also consider
    reworking it a bit to include links to the other pages and other actually useful stuff").
    Home stays engine-less (decision 136): it is instant, and works without the Wasm engine
    and without graphics. `sighurt_runtime::home` builds what it says from the browser
    itself, so it cannot go stale: the version and the configuration file, the internal
    pages this build and configuration open (Help, its Keys and Commands sections,
    Configuration, Terminal, which names its setting while off), the active keymap's keys
    for a fixed list of commands (from `Keymap::describe`, never hardcoded keys), the 8 pages
    visited last (`History::recent`, only while `[history] remember` is on), and the engines.
    `Session::home` builds it once and again only when the configuration is reloaded, the
    visits change or an engine fails (`home_builds`); the window fills `HomeInfo` only while
    the active tab is home. *The window*: the standard chrome's card shows the sections;
    links are hit-tested (underlined under the pointer, the hand cursor, a release on the
    link the press began on runs `page.open` through `ChromeAction::Command`); when the page
    area is short whole sections go, Engines first, then Recently visited, then Keys. The
    line chrome lists the same as plain lines. Four golden images change or are new
    (`home-100`, `font-18-home-100`, `home-tall-100`, the line chrome's `home-100`).
    *The terminal*: home is a synthetic document that text mode's own layout, drawing and
    navigation handle, drawn in the page rows in every mode; a click, or Tab and Enter,
    follows a link. For that, `page.send-key` on a page the chrome draws is now
    `Effect::ChromeInput`, as the keys passed to it already were. Home is drawn only once a
    hidden view's picture may go (decision 133), in the same write as the deletion or the
    blank, and blanking rows now tells the grid, so text written after a blank is not lost.
    *Measured*: an idle home tab builds and paints nothing (headless `home`: builds, paints
    and snapshots unchanged over 2 s; the terminal writes no byte in 0.8 s). *Verified*: the
    runtime's `home` and `history` tests and the session's cache test, the chromes' link,
    section-dropping and containment tests (the seeded one included), the terminal's layout
    tests at 80x22, 40x8 and 20x3, tui.rs (home in kitty, sixel and no-graphics modes; a
    picture tab, a home tab and back in kitty and sixel; a click and Tab then Enter on a
    link), headless.sh `home`. *Not there*: find in page and `--dump` do not cover home.

142. **`sig://config` runs the user's editor; the configuration editor is gone** (6 November
    2026, branch `pageterm`, merged 9d010dd; supersedes 137; the user, after trying
    sig://terminal: "it would make more sense if sig://config was simply running an editor
    like nvim, vim or nano (whatever the default is set as on the computer) on the actual
    configuration through the terminal. It seems like it is a bad idea to reinvent a code
    editor so this solution would be cleaner"). `sig://config` is the terminal page's module
    running `PtyProgram::EditConfig` on the configuration file: one blob, two pages in
    `PAGES`. Each page's grant is its program (`PageGrant::Shell`, `PageGrant::Editor`, which
    replace `Pty`); the core refuses the other page's program before any activation is used.
    `[pages.config] enabled` is **on by default**, so the configuration can be edited before
    it exists (the orchestrator's choice, put to the user: the editor can run shell commands,
    so a program with the user's rights is reachable out of the box, but only by Enter in the
    shown, focused page, which no web page can open); `editor` names the program (words, no
    shell, the file as its own last argument); without it `$VISUAL`, `$EDITOR`, then the
    first of nvim, vim, vi and nano on PATH, resolved before the fork; with none the page
    says so. `[pages.terminal] enabled` still gates only the shell; each setting turned off
    ends its own programs, and the eight at once count both. Everything else of 138 holds for
    the editor. `PageInfo::Editor` (needs `Editor`) gives the start screen the command that
    will run, the file, whether it is new, and the file's problems. A missing directory is
    made 0700; the file is the editor's to make. When an editor ends, the frontends read the
    file again through the watch's own path (`Session::take_config_edited`), a symlinked file
    included; an invalid file keeps the configuration with the notice, and the page lists
    the problems on its end screen. **The editor runs with all the user's rights; only the
    emulator is sandboxed**: README, SECURITY.md, the default configuration and the page say
    so. Removed (4 883 lines against 1 005 added): `pages/sig-page-config`,
    `sighurt_runtime::page_config`, `persistence::replace_config`, `PageRequest::{ConfigRead,
    ConfigCheck, ConfigWrite}`, the kit's config requests, and `sig://terminal/config`; the
    `sig` ABI's request kinds 2–4 are reserved, never to be reused. *Verified*: core tests of
    the split grant, the setting and the shared cap; runtime tests of the editor's
    resolution, the private directory and the editor's end; headless.sh `config-page` (17
    checks: a script as `$VISUAL` on a plain and a symlinked file, the reload, an alias and
    the tab colour, an invalid edit, the setting off, no editor found, a real nvim);
    tui.rs `sig_config_runs_the_editor_in_the_terminal`; faults.sh `terminal` (sig://config
    in the 100 cycles and in the no-program-outlives-sig checks). *Known*: the editor is
    resolved for the start screen and again at Enter, so a PATH changed in between runs
    something else than shown; a GUI editor (`code --wait`) opens outside the page.

143. **An outside review of the day's changes before 1.0.0: seven findings, all fixed**
    (6 November 2026; [reviews-1.0.0-astra.md](reviews-1.0.0-astra.md); branches `fixcore`
    and `fixfront`, merged fd7b369 and 4842971). It found no way for a web page to reach the
    editor or the shell, and confirmed the grant split and the spawn. (1, high) A held key
    could start a program without a fresh press: Enter held across `:wq` restarted the
    editor, and a key bound to `tab.select 2` then `page.send-key enter` started a loaded
    config page from another tab. The core now keeps a separate, stricter *launch
    activation* per view (`View::launch`) beside the general one, which is unchanged: only a
    fresh physical press delivered to, or whose own `page.send-key` goes to, the view and
    document that had the keyboard at the press, or a pointer press in the page, sets it,
    and only while that document runs no program; `PtyOpen` needs it and uses it up; repeats
    never set or renew it. A `page.send-key` run by a repeat reaches the page as a repeat,
    and the terminal page starts only on a press record. (2) The terminal frontend delivered
    input to an internal page it was not drawing (text mode, no graphics), so an editor could
    start and be typed into unseen: `Frontend::page_input` takes `page`, and while the page
    is not drawn the terminal gives it no key, text, paste or pointer event but releases; a
    running program keeps running and gets input again with graphics. (3) Home's keys ignored
    the input hold: while it is on, keys and `page.send-key` for a page the chrome draws are
    dropped like those for a view, the address line still types, and
    `BrowserEvent::ChromePagePress` (a press in home's rows) lifts it. (4) The reload after
    an editor's end could stay pending until unrelated input: both frontends take
    `take_config_edited` in the same work pass as the completion. (5) The editor's search
    skipped relative `PATH` entries silently: it is now the stated rule (the program gets the
    user's rights, and sig's current directory is arbitrary), and a program named without a
    directory in `[pages.config] editor`, `[pages.terminal] command`, `$VISUAL` or `$EDITOR`
    is looked up by sig the same way instead of by the child's `execvp`. (6) Home is redrawn
    once when the history read after startup arrives. (7) A configuration file that cannot be
    read is a problem on the editor page. *Also found by the fix lane*: a program ignoring
    SIGHUP outlived sig when it had been cancelled within the two seconds before quit;
    shutdown now waits for cancelled programs too. Each has a test that fails without its
    fix (`crates/sighurt-core/tests/pages.rs`, the seeded
    `fuzz_a_program_starts_only_after_a_fresh_press_or_a_click_in_its_page`, the guest's
    tests, tui.rs `sig_config_gets_no_input_where_it_is_not_drawn`,
    `an_editors_end_reads_a_linked_configuration_with_no_more_input` and
    `home_lists_the_visits_read_after_it_was_drawn`, headless.sh `config-page`, the
    runtime's pty, page_info and session tests). *Known, left*: repeats still renew the
    general activation, so a page gets a fresh one on every repeat of a key held in it (new
    tabs, the clipboard and file choosers stay one per activation); views the terminal does
    not draw other than sig's own pages (a text-mode view without page text) still get keys.

144. **Sighurt 1.0.0** (6 November 2026; the user on 5 November: "When everything is done and
    tested push a new release", and on 6 November: "the next version should be called 1.0.0
    because these are some really big steps and the browser is feeling more and more
    finished"; decision 120 had left 1.0.0 for a later session). Since 0.10.0: sixel frames
    that show in Rio and under tmux (121), a code-reading bug hunt across every layer (122),
    one network policy for Wasm guests (123), a lighter owner loop (124) and the render
    framework with the CPU, wgpu and Vulkan backends (125);
    seeded random-input tests of every parser, the soak and fault suites, and three measured
    optimization and reliability passes (126–128, 135); the tab commands, the keymap's hovered
    link and `location.focus <text>` (129); find in page in every engine that has it and in
    text mode (130); visited pages and inline completion (131); window and element fullscreen
    (132); terminal images written sixel over sixel and never blanked (133); the example
    configuration's strict modes (134); sig's own pages as Wasm guests with the privileged
    `sig` module, `sig://help`, and configured commands (136); `sig://terminal` (138) and
    `sig://config` running the user's editor (142, which replaced 137's editor page a day
    after it was written); bindings for some addresses in both keymaps, with `ctrl-escape` or
    `f12` leaving INSERT on the terminal pages (140); `sig://home` rebuilt with links in both
    frontends (141); and three outside reviews (the pages' design, their implementation, the
    day's changes) with every finding fixed (139, 143, the amendments of 136). *Verified* on
    commit 6ddfec1, this desktop (RTX 3070; logs in
    `/data/sig-builds/test-out/release-0.11.0/final/`): CLAUDE.md's whole pre-commit list
    with Servo, WPE WebKit, every feature and NetSurf (formatting; the four clippy lines; the
    workspace tests 1 327 passed; the browser, runtime and window tests 118; the terminal's
    218 and, end to end with the pages, 56; the all-features tests 172, linked three at a
    time; the Servo and WPE adapters' 66); the renderers' tests on the GPU; headless.sh 250
    of 250; the chromes' headless.sh 35 of 35; the host's compositor suite; faults.sh 109 of
    109; soak.sh 207 of 207 over 10 minutes (RSS 97.6 to 98.8 MiB across 13 cycles); the
    Wasm, Servo and WPE compositor suites; engines.sh 337 of 337; cef.sh 31 of 31; Ladybird's
    page and find checks 14 of 14; NetSurf's 16 of 16; coexist.sh, every engine in one
    process, 95 of 95; real-terminals.sh 20 of 21. The one failure is Rio 0.5.28's own: in
    `rio-tmux-sixel` 2 of 691 screenshots of a still page showed it blank for a frame while
    tmux's output wrote nothing on the page rows, the artifact of Rio's Vulkan renderer that
    decision 133 records; the same binary run again showed 0 of 649 with Vulkan and 0 of 695
    with Rio's CPU renderer (`RIO_USE_CPU=1`), each run 7 of 7. *Found on the way*: the
    all-features test binaries linked in parallel passed the 9 G cap (now `-j 3`); the
    terminal test harness retried a write to a dead `sig` for ever, which held the machine's
    lock for over two hours once (it now gives up after 30 s with the logs; what killed that
    `sig` was not found, and a megabyte of random keys into the all-engines build, 300
    open-and-close cycles of a help tab, and a terminal closed under a Servo page all came
    out clean). *Known, left*: repeats renew the general activation (143); views the
    terminal does not draw other than sig's own pages still get keys (143); Rio 0.5.28 loses
    its Vulkan device on pane redraws and shows the empty frame above (133; `[renderer]
    use-cpu = true` in Rio's configuration avoids both); `sig://terminal` has no scrollback,
    mouse reporting or clipboard (138); exec to `main` takes about 15 ms in the nix-shell
    (135); the louise-pc benchmark against 0.9.0 is still owed from 0.10.0 (the machine was
    unreachable on 4 to 6 November). `sighurt-sdk` keeps 0.7.0 (the guest ABI's `"oxide"`
    module did not change; the `sig` module is not part of it). Work: Claude Fable 5.1
    (orchestration, integration, the pages' and bindings' decisions), Claude Opus 5.5 (the
    implementation and fix lanes), Claude Sonnet 5.5 (the help page's content), GPT-6 Astra
    (the three reviews), and the deep-design agent (the pages' design review).

145. **The terminal's frames follow input; kitty graphics may go through tmux** (15 November
    2026, lane `tuispeed`; amends 110's "at most 5 a second"; 133 holds unchanged). For a
    second after the user's last key, mouse event or paste, page frames and images come at
    `[tui] input-fps` (30 by default, 1 to 60), sixel and kitty alike; otherwise `[tui] fps`,
    the page's own sixel frames at most 5 a second. A frame still waits until the terminal
    has taken the one before, and nothing ticks. A hidden tab's picture is replaced only
    after 250 ms, now also when its newer frame was presented and not yet written. With
    `[tui] graphics = "kitty"` in a tmux pane whose `allow-passthrough` is `all`, frames go
    into one kitty image through tmux's passthrough, shown by placeholder cells written once
    per layout; `auto` in tmux stays sixel, since tmux hands the pane no replies. Kitty frames
    are compressed at zlib's level 1. Dev builds optimize `sighurt-tui` (the user, 15
    November: its encoders are 8 to 9 times slower unoptimized). *Why*: the user's input
    delay; the cap's one recorded reason, a 93 ms debug encode, is gone (research of 6
    November, `reports/`). *Evidence* (this desktop, Rio 0.5.28 CPU renderer in a private
    sway, 1911×980 page of the demo engine, release builds, a drag step every 16 ms for 6 s,
    input to the whole next image, median / p90): sixel through tmux 99.7 / 179.7 ms to 18.0 /
    31.5 ms; sixel alone 103.5 / 183.5 to 18.4 / 31.8; kitty alone 50.0 / 90.3 to 18.9 / 32.1;
    kitty through tmux 24.0 / 37.6. `real-terminals.sh` on Rio's Vulkan renderer: its four
    scenarios with no failed check. *Not shown*: Rio's Vulkan renderer at 30 frames a second
    for longer than 25 s; real Servo or WebKit pages; text mode's scrolling.
146. **Input renders at once in Servo, a wheel notch scrolls smoothly, WebKit follows the
    display** (15 November 2026, lane `guispeed`). (a) Servo 0.7's script thread handled input
    only in "update the rendering", at most every 20 ms: the vendored servo-script (now the
    third vendored crate, `third_party/servo-script/SIGHURT-PATCH.md`) schedules it 4 ms after
    the last one while a key, wheel or button event waits; mouse moves alone keep 20 ms (with
    them, a pointer over an animated page cost 36 % of a core instead of 30). (b) The Servo
    adapter plays a wheel notch out over 120 ms, one step per presented frame or after 25 ms
    without one, nothing when no scroll is in flight; touchpad deltas pass unchanged. Pages
    see about seven wheel events a notch, as from a touchpad; there is no setting to turn it
    off yet. (c) WPE WebKit gets a `WPEScreen` at the refresh rate of the output the window
    is on, and a sync observer that ticks only while WebKit asks; a page's `screen.width` and
    `height` are now the first view's size and do not follow it. (d) The window flushes after
    submitting and reports each frame's submission-to-display time in diagnostics.
    *Evidence* (this desktop, headless gles2 sway, 1280×800, release, 3 rounds): Servo
    continuous wheel 49.5 to 56.7 frames a second at 60 Hz and 49.3 to 109.8 at 120 Hz; a
    page with a busy script 32.6 to 50.5; single notches 4.0 to 25.3; WebKit at 120 Hz 62.1
    to 117.6; typing unchanged; idle unchanged (no frames, no pumps); `engines.sh` 337 of
    337. *Cost*: about 33 % of a core while scrolling in Servo, against 10. *Not shown*: the
    user's own 120 Hz desktop; real sites (inconclusive).
147. **The groundwork for macOS and Windows** (15 November 2026, lane `port`; the user: make
    Sighurt platform-agnostic; amends 2 and 89, which made Wayland and Linux the only
    platform). `frontend-gui` is a real feature that makes `sighurt-gui` optional (`chrome-
    line` and the renderers imply it): a terminal-only `sig` links no Sighurt Wayland crate.
    The CPU damage report is `sighurt_api::present::damage`, and the CPU engines no longer
    depend on sighurt-wayland. Process signals reach the frontends as
    `sighurt_runtime::signals::Signals`. What only Linux has (the configuration watch, the
    pages' programs, CEF's loader, WPE WebKit, Ladybird, NetSurf, `--exclude-libs`) is behind
    `cfg` and refuses elsewhere with its reason; nothing pretends. `tools/cross-check` checks
    macOS and Windows targets with the pinned rustc (`-Zbuild-std`); `ports.yml` is a CI job
    for both. *Evidence*: the terminal-only `sig` with the demo engine passes `cargo check`
    for aarch64-apple-darwin and x86_64-pc-windows-msvc; on Linux nothing changed (the
    checks of decision 149). *Not shown*: nothing has run on either system; `ports.yml` has
    never run; the Wasm engine's C dependencies, Servo and a window there are not attempted
    (`docs/rewrite/PORTING.md`).
148. **One key engine, and the Experience** (15 November 2026, lane `experience`; the user's
    "fully programmable browser experience"; design `experience-2026-11-15.md`, reviewed by
    GPT-6 Astra, `reviews-experience-astra.md`, 16 findings all taken in; amends 116 and 140,
    keeps 134). `sighurt_core::keys::Engine` runs a `sighurt_api::keymap::Keys` value (modes,
    the line's table, bindings with a `KeySeq`, a `When` and an `Action`) and nothing else:
    the `Keymap` trait, `KeymapKind`, `KeyAction`, `KEYMAPS` and both old matchers are gone,
    and a `[keymap.<name>]` table gets a notice. The default keys are written with the SDK
    `sighurt-config` (`Experience::default()`, `empty()`), using only its public names;
    `sighurt-config-example::configure()` is the configuration compiled into `sig`, and one
    with any problem is not used (the default is, with a notice). `[input] keymap` names a
    starting point (`example`, or `bindings`: no experience), and the `[keys]` tables are bind
    and unbind operations over it: sequences, `false` to unbind, `[keys.mode.<name>]` and
    `[keys.mode.<name>.url."…"]` are new. Binding replaces a binding of the same keys as
    narrow as itself; of those that apply the most specific wins (address, then a stated
    field or frontend, then the later one). New command `input.mode <name>`; it alone never
    lifts the hold on a page whose tab came to the front by itself. *Amends 140*: a site's
    bindings layer over the mode's, a site takes one away with an `Unbound` tombstone, and
    every matching `[keys.url]` table contributes. *Amends 116*: `[tui.keys]` wins over the
    same table of `[keys]`, not over a `[keys.url]` binding for the address shown; `[keys]`
    applies under `example`. *Given up*: a keymap as an arbitrary state machine (counts,
    hint labels); none existed. *Evidence*: the example crate's 21 tests and its fuzz test
    passed unchanged against the engine before the old code was removed; tests for review
    findings 1, 3, 5, 6 and 7 in `crates/sighurt-core/tests`; decision 149's checks.
    *Proposals only*: the interface as components and configurations as Wasm modules
    (the design's Parts 4 and 5). *Open*: `sighurt-config` is Apache-2.0 over the AGPL
    `sighurt-api`, so only a configuration's own source is free of the AGPL.
149. **The four lanes together** (15 November 2026, `config-ext` at b6e87ce, this desktop;
    logs in `/data/sig-builds/test-out/round-1115/`). Passed: formatting; the four clippy
    lines, Servo, WPE WebKit and every feature included; the workspace tests; the browser,
    runtime and window tests with the demo and Wasm engines and with every feature (three
    links at a time); the terminal's end-to-end tests; the Servo and WPE adapters' tests;
    `headless.sh` 250 of 250; the chromes' `headless.sh` 35 of 35; `engines.sh` 337 of 337.
    *Not run on the merged tree*: `real-terminals.sh` (run on the terminal lane's branch),
    soak, faults, cef.sh, Ladybird, NetSurf, coexist. Not a release: the version stays
    1.0.0. Work: Claude Fable 5.2 (the Experience design, orchestration, integration), Claude
    Opus 5.5 (the four lanes' design and code), Claude Sonnet 5.5 (the kitty encoder's tmux
    forms, the WPE screen, the speed report's draft, documentation passes), GPT-6 Astra (the
    design review).
150. **An outside review of the round: six probes of the key engine failed, all fixed** (15
    November 2026; GPT-6 Astra, `reviews-round-2026-11-15-astra.md`; its usage limit cut the
    review off before the other lanes, so that part is owed). Astra wrote 56 tests against
    decision 148's rules; six failed, three defects. (1) An unfinished sequence survived its
    tab being replaced, left and come back to, or reloaded: it was held to the tab's place
    and address. It now belongs to one document of one tab (`TabId`, and the core tells the
    engine when the shown tab, view or document changes), and to the committed address as
    before. (2) A `[commands]` alias of `input.mode` ran again on a held key: repeats now
    look through aliases. (3) An alias or a mouse button naming a mode that does not exist
    passed the load: every `input.mode` the configuration writes is checked. In the
    terminal's kitty-through-tmux (145): leaving and clearing sent `d=A`, which does not
    delete virtual placements and deletes other programs' visible ones; it now deletes
    `sig`'s own image by id. Two `sig`s in one terminal could share an image id (the pid
    modulo 254): each now claims its id with a lock file under the runtime directory, and
    placeholder cells carry 16 bits of id. *Evidence*: the 56 probes are
    `crates/sighurt-core/tests/probes.rs`, all passing unchanged; the CI lines without Servo
    on the fix branch (1 427 and 119 tests); the terminal's tests. *Not shown*: the third
    diacritic of an id above 255 in a real kitty under tmux; another machine's `sig` over ssh
    in the same terminal can still share an id.
151. **The terminal frontend runs on macOS and Windows** (16 November 2026; amends 89 and
    147). On macOS the Unix session runs as it is. On Windows the console is put in VT mode
    (`term/console.rs`), and two threads read and write it and wake the calloop owner loop
    with pings, so the parser, probe, encoders, grid, chrome, text mode and owner loop are
    Unix's; `Output` writes through a `Sink`. Ctrl+C is a key in the terminal; Ctrl+Break
    and closing the console quit through a console control handler, and `Signals` off Unix
    is a queue. A console with no `TERM` counts as a terminal on Windows. Private
    directories get a protected access list (the user and SYSTEM) in place of 0700; external
    addresses on Windows are http, https and mailto only, through `ShellExecuteW`; the
    configuration watch is kqueue on macOS; download names are made safe for NTFS and APFS.
    *Evidence*: Ports run 43848358624 on GitHub's hosted runners (commit cf6cc22):
    macos-latest 879 tests, 0 failed (`tests/tui.rs` 46/46 with the demo engine and again
    with the Wasm engine, `tests/pty.rs` 21/21); windows-latest 723 tests, 0 failed
    (`tests/console.rs` drives the real `sig` in a ConPTY pseudoconsole: a page as text, the
    address line, `q`, the console's modes equal before and after, `--dump`). On Linux the CI
    lines without Servo (1 429 and 121 tests) and both `tools/cross-check` lines. *Open*:
    `a_megabyte_of_garbage_as_the_probes_answer_is_survived` stalled in 3 of 8 macOS runs
    with the Wasm engine and is ignored there (PORTING.md). *Not there*: the window and the
    native engines (Linux's); the programs of `sig://terminal` and `sig://config` off Linux;
    on Windows the Wasm engine and with it sig's own pages, a configuration watch, the
    console restored after a native crash, a diagnostics report. *Not shown*: any real
    terminal emulator on either system, `/usr/bin/open`, `ShellExecuteW`.
152. **The interface is data: a layout tree per frontend** (16 November 2026;
    `interface-2026-11-16.md` and its eleven rulings; stages 0 to 4 of the Experience's Part
    4). `sighurt_api::ui` holds two trees (window and terminal) of compound components, one
    whole-value `check`, and structural operations (`place`, `position`, `remove`,
    `overlay`) applied together by `change` and checked once. The standard chrome is the
    window tree's interpreter: `Layout::from_tree` and one component-to-surface ownership
    map that drives drawing, damage, the text field and hit testing (a pointer event hits
    only what its surface shows). `[chrome.standard]`, then `[ui.layout]`, then
    `[tui.layout]` apply in that fixed order to the experience's interface
    (`Experience::ui`), and an invalid result is a configuration problem. The terminal lays
    out its tree (`chrome::arrange`) and takes a changed tree through the resize path. New
    placements: tabs right or bottom, a full-height sidebar, the toolbar at the bottom. A
    `Fixed` size in a row is capped at half the row. *Evidence*:
    `trees_lay_out_as_the_options_did` (112 320 layouts equal field for field to the old
    options' layout), the 36 goldens unchanged and five new ones, the review's
    counterexample trees as `check` tests, the terminal acceptance tests of the review, the
    CI lines without Servo (1 450 and 119 tests), `ui/sighurt-ui/tests/headless.sh` 35/35,
    `apps/sighurt-browser/tests/headless.sh` all scenarios. *Deferred*: folding the line
    chrome in (`ChromeKind`, `CHROMES` and `[ui] chrome` stay, ruling 4) and `Label`
    (rejected by `check` until an interpreter shows it). *Not shown*: a tree change in a
    real graphics terminal (placement and encoders are tested, no terminal is driven).
153. **Reliability of the round: the tests wait for what they check, and Rio's device loss
    is not the input rate's** (16 November 2026). The one intermittent failure of 149
    (`sig_config_gets_no_input_where_it_is_not_drawn`) was the test's: `sig` writes a frame
    in several syscalls, and the test looked once for text that comes later in the frame.
    The terminal's pty tests now wait for everything they check, and `SIG_TUI_WRAP` (strace
    delaying every write) makes half-frame and load races fail every time (the old test 4 of
    4, the fixed one 0 of 4). `Keys::describe` leaves out a binding for both frontends that
    a frontend's own binding or tombstone hides. Test scripts follow `CARGO_TARGET_DIR`, run
    the `sig` they built, and ask for a report only once `sig` catches SIGUSR1.
    `experiments/wpe-cpu` compiles again (146 changed `Display::new`). Fuzz-lite gained
    `KeySeq` round-trips, `[keys]` tables with sequences and `false`, and the kitty
    placeholder decoder. Rio 0.5.28's Vulkan device loss (`ERROR_DEVICE_LOST`, NVRM Xid 109)
    under tab switches with sixel through tmux does not depend on `[tui] input-fps` (5: 3
    deaths in 973 s; 15: 2 in 490 s; 30: 2 in 820 s; none in 1 800 s of drags without tab
    switches); Rio's CPU renderer (0 in 600 s) and kitty through tmux (0 in 600 s) do not
    lose it. `input-fps` stays 30. *Evidence*: the CI lines (1 459, 121 and 59 tests), the
    Servo lines (`--all-features` 178 tests), soak 207/0, faults 109/0, engines.sh 337/337
    before the smooth-scroll merge and 147/0 of its Servo scenarios after, cef 31/0, NetSurf
    16/0, Ladybird 18/0, both cross-checks. *Open*: coexist.sh 94/1 (Ladybird's first show
    of a view loaded while hidden came later than 1.5 s, 1 run in 9); Rio Vulkan's empty
    frames (133) fail the `still` check now and then at 5 and at 30; the pty test that fails
    on GitHub's ubuntu runner; the macOS stall of 151.
154. **`sig://terminal` and `sig://config`: a history, the mouse, the clipboard and images**
    (16 November 2026; the user asked for a better terminal page and graphics in it; the
    design is the dated addendum to `pages-2026-11-05.md`). A history of up to 10 000 lines
    at 80 columns (about 25 MB of cells; the view stays still on output, typing returns; on
    the alternate screen the wheel sends arrow keys). Mouse reporting (modes 9, 1000, 1002,
    1003; SGR, UTF-8 and the original encoding; Shift with the mouse is the user's).
    Selection, copy and paste go through the browser's clipboard service under its existing
    rules: `sig` request kinds 6 (paste: a `ClipboardRead` that uses up the page's
    activation, asked only on the user's own fresh press) and 7 (primary copy), and
    `PageGrant::Clipboard` for these two pages only. Images: kitty's graphics protocol (RGB,
    RGBA and PNG sent in the escape code, chunked; put, query, delete) and sixel, decoded in
    the guest within bounds (a side 4096 px, an image 24 MiB, all images 64 MiB and 256,
    1 024 placements), PNGs by the host's canvas decoder; images scroll with the text.
    Files, shared memory, compressed data, animation and Unicode placeholders are refused
    with a protocol error. OSC 52 is not honoured, read or write: typing renews the
    activation, so a printed file or a remote host could replace the clipboard. Pointer
    events reach internal pages as `sig` input records 5 to 8; no new host function. While
    a page's input is held (139), a page that runs a program gets no wheel and no motion
    until a click (`BrowserState::runs_program`); the launch activation (143) is unchanged.
    *Evidence*: headless.sh `terminal-page` 33/33 (kitty and sixel pixels, wheel history,
    SGR click reports, selection and paste through wl-copy and wl-paste) and the whole
    suite, faults.sh `terminal` 9/9, core `pages` 33
    (`a_held_terminal_page_gets_no_wheel_or_motion_until_a_click`), the guest's 89 tests
    (`only_the_users_own_presses_ask_the_clipboard`,
    `nothing_starts_on_a_click_or_the_wheel`), `tui.rs` 52/52. *Left out*: pixel sizes in
    the pty's window size, the title, the bell, underline styles and colours.
155. **The terminal's output layer models tmux; a kitty transfer through tmux is one
    passthrough** (16 November 2026; amends 145 and 150; findings 2 to 6 and 11 of the
    outside review of the speed work, `reviews-round-2026-11-15-astra.md`, review B; all six
    were real). `Wire` tracks tmux 3.8's parser (a DCS whose `ESC` is the first of a pair and
    whose `CAN` is content; the `ESC P tmux;` passthrough) and, behind it, the outer
    terminal's parser on the passthrough's content. Every abort (resize, leave, a dropped
    frame, the fatal-signal and suspend restore) goes through `Output::abort` and
    `terminator`: a cut passthrough is ended in place, and what an abort leaves is kept by
    later ones. Each syscall publishes a state whose terminator fits any prefix the kernel
    accepts. A frame's kitty transfer through tmux is one passthrough, split only past
    tmux's 1 MiB input buffer. The 250 ms image hold counts from the image's last byte
    leaving the output (a mitigation, not a guarantee). No unclaimed image id is used:
    claims go in `$XDG_RUNTIME_DIR`, else in a verified private directory in the temporary
    one, and otherwise the page is sixel with a notice. A focus-in through tmux (tmux reports
    one on client attach whatever `focus-events` says) sends the picture again. `input-fps`
    is never below the page's rate, and only input the page gets, or a tab brought to the
    front, raises the frame rate (typing in the address line no longer does). *Evidence*:
    the output layer's unit tests and two fuzz tests against reference tmux, VT500 and
    strict parsers (400 000 cases); three pty tests that fail on e6dd05a and pass now;
    `real-terminals.sh` `rio-tmux-kitty`, every check, on Rio's Vulkan renderer; both
    cross-checks. *Not shown*: two `sig`s in two panes of a real tmux; a real detach and
    attach; transfers over 1 MiB (still interleavable at their splits); a second client
    attaching while another stays attached (no focus change); tmux's 5 s DCS timer. The
    review's remark on the measurements stands: 145 and 146 show the rate caps removed, not
    the time from an input to its visible result.
156. **WebKit's screen observer ticks in the owner's main context; WebKit is told 60 Hz**
    (16 November 2026; amends 146; findings 1 and 7 to 10 of review B, all real). (1)
    WebKit 2.52.6's `WPEScreenSyncObserver` calls callbacks it copied under its lock after
    releasing it, with the monitor's raw `this`, and monitors die with their
    `WebProcessPool` on the main thread whenever its last reference goes; no thread of ours
    can wait that out (`stop()` runs under the monitor's lock and inside sync), so 146's
    ticker thread could call freed objects. The observer now ticks as one-shot GLib
    timeouts in the owner's main context, where monitors are destroyed: a sync and a
    destruction cannot overlap. Ticks wait for the owner loop, to about 1 ms. (7) The
    lease's refresh rate is read at every pump, so an output change needs no frame. WebKit
    is told 60 Hz whatever the output, and the observer ticks at the output's real rate:
    146's 120 Hz result came from a stale rate (the old code 8.6 ms median on a 120 Hz
    output; an honest 120 Hz screen 16.7 ms, since WebKit's near-60 preference, not
    switchable in 2.52.6, halves pages told 120). The cost: WebKit's half-speed throttling
    is half the output's rate, not 30. The orchestrator chose this over honest metadata at
    60 Hz, for the user's wish for speed; it is the user's to reverse. (8, 9) With
    `smooth-scroll` on, each step is bounded by its notch's total, and a wheel event for
    another point waits, at most 500 ms, until Servo has answered the one before (Servo
    merges pending wheel events and keeps the newer point). (10) Native presentation
    latency counts from just before the swap or commit, and an impossible ordering counts
    as invalid (`PresentStats::invalid_latency`), not as zero. *Evidence*:
    `callbacks_run_only_in_the_owners_dispatch` (fails against the thread: 14 ticks while
    the owner slept); `raf.rs`: 8 rounds of last-view close and reopen while animating, and
    the output changed 60, 120, 60 Hz with nothing painting (the observer follows, rAF at
    about 8.3 and 16.7 ms); the smooth-scroll unit tests (125 % failed before); engines.sh
    `wpe servo` 126/0. *Not shown*: a real 120 or 144 Hz monitor; two real scroll
    containers under smooth scroll; that the churn run proves the race gone (the design
    argument and the threading test do that).
157. **Servo's shutdown waits for its TLS prewarm thread** (16 November 2026; amends 54 and
    114; older than this round: 1.0.0 has it). `Servo::new` (0.7, as 0.5) starts
    `Net-TLS-prewarm`, which makes its aws-lc random generator's state from jitter entropy
    (about 20 ms idle, longer under load), and never joins it. A `sig` told to quit in that
    window returned from `main` while the thread ran: aws-lc-sys 0.45's exit destructor
    marked the generator shut down, the thread locked its new state against itself, its read
    lock failed with EDEADLK, and `abort()` became mozalloc_abort's SIGSEGV (status 139).
    Both frontends start Servo at launch (26), so both had it. The adapter notes the threads
    that appear in `/proc/self/task` while Servo is built, and `shutdown` waits after
    Servo's `Drop`, at most 5 s, until none is the prewarm thread or still unnamed; the leak
    path still ends with `_exit`, and no vendored crate changed. *Evidence*: the cores of the
    one failure in the `--all-features` terminal tests and of a loaded-loop hit (1 of 240
    starts under 20 CPU hogs), both with the prewarm thread's stack;
    `tests/quit_at_launch.rs` (fails without the wait, 3 of 3); a race amplified by stopping
    the prewarm thread and lengthening exit: 35 of 100 died before, 0 of 300 after; the
    plain loaded loop after: 0 SIGSEGV in 1 200. *Not shown*: the window frontend run (the
    same `shutdown`); another unjoined thread first touching aws-lc's generator during exit.
    A SIGTERM before `main` installs its handler (the first 0.08 s, to 0.4 s under load) is
    the default action, status 15: the time is the loader's.
158. **The outside review of the portability work, held against the merged tree** (16
    November 2026; review C of `reviews-round-2026-11-15-astra.md`, read on 4a0a8d7, before
    151 to 157). Already answered by 151 and 155: finding 1 (Apple raises again a signal
    that reaches the default action), 2 (mkfifo; every subprocess helper, `--dump`'s too,
    gets a private HOME and the macOS directory mapping), 5 (a console without `TERM` is a
    terminal on Windows), 6 (claims in a private directory of `$TMPDIR`; now tested on
    macOS). Fixed: 3, an existing private directory whose access list is wider gets the
    protected list, read back, and files take it; 4, the editor answer says `programs no`
    where the build starts none, so `sig://config` says that instead of "install an
    editor", and a system with no configuration watch says so in a notice; 7, entering the
    terminal reads termios before it sets `O_NONBLOCK`; 8 (older than the round), quit and
    report requests are a flag each, set with one lock-free store in the handler, the pipe
    only a wake emptied before the flags are taken, so a pipe full of reports no longer
    drops the quit; 9 and 10, PORTING.md keeps checked, links, tested and tried apart by
    feature set, and README and PORTING say that a window build without default features
    must name `frontend-gui`. `sighurt-config`'s licence statements now say what is true: its
    own source is Apache-2.0, a configuration built with it is combined with the AGPL
    `sighurt-api`, and a permissive data crate comes with separately loaded modules
    (nothing relicensed). On GitHub's ubuntu-26.04: the pty test assumed a newline from
    `tty` (uutils prints none), and the pty watcher published a program's exit before
    giving back its place (a real race, fixed). *Evidence*: Ports run 43923681446 (macOS
    927 tests, Windows 757, none failed) and CI run 43923681379, both green; the CI lines
    here; both cross-checks. *Not shown*: a real terminal off Linux; another Windows user
    kept out (the list is read back, nobody logs in); `sig://config`'s refusal on a Mac.
    The review's advice on direction is not acted on here and is the user's to weigh: say
    exactly what "macOS and Windows support" means (no web engine has run on either);
    test a layout change during an input-method composition or an open completion; measure
    input-to-visible latency on real pages before more speed work; for configuration
    modules, a small versioned wire contract, no Cargo run by the browser, and the licence
    settled first.
159. **Sighurt 1.1.0** (17 November 2026; the user on 16 November: "when the new
    configuration model as well as macos + windows support is done and tested this should
    become a new release. Call it 1.1.0", and on 17 November: "I give you permission to
    release. push and fastforward", with the macOS and Windows part worded as a preview).
    Since 1.0.0: the terminal follows input (`input-fps`) and kitty graphics go through tmux
    (145, 155); Servo renders input 4 ms after its last update, optional smooth scrolling,
    WPE WebKit at the output's rate (146, 156); one key engine driven by a `Keys` value, modes
    as data, `input.mode`, sequences, bindings that replace, and the experience written in
    Rust with `sighurt-config` (148, 150); the interface as a layout tree for the window and
    the terminal, `[ui.layout]` and `[tui.layout]`, tabs right or bottom, a sidebar, a bottom
    toolbar (152); `sig://terminal` and `sig://config` with a history, mouse reporting,
    selection and the clipboard, kitty graphics and sixel (154); the reliability pass, the
    lost-quit and the prewarm-thread fixes (153, 157, 158); and, as a preview, the terminal
    frontend on macOS (demo and Wasm engines) and Windows (demo engine): no web engine and
    no window on either (147, 151, 158). Three outside reviews by GPT-6 Astra (the experience
    design, the interface design, the round: `reviews-experience-astra.md`,
    `reviews-interface-astra.md`, `reviews-round-2026-11-15-astra.md`), their defects fixed
    (150, 155 to 158). *Evidence*, on e1214fb, this desktop: the CI lines (1 966 tests), the
    Servo and `--all-features` lines, headless.sh, the chromes' headless.sh and engines.sh
    (945 checks passing, none failing), faults.sh, a 10-minute soak, both cross-checks;
    GitHub's CI and Ports workflows green on the same code (runs 43923681379 and
    43923681446: macOS 927 tests, Windows 757). *Known and open*: a configuration in Rust is
    still compiled into `sig` (separately loaded modules are Part 5, not started; the
    review's three questions come first); the line chrome is not folded into the tree and
    `Label` is not drawn; no real terminal emulator tried on macOS or Windows; no real 120
    or 144 Hz monitor tried; 145 and 146 show the rate caps removed, not the time from an
    input to its visible result; one macOS test ignored (151); Ladybird's first frame late
    once in nine all-engine runs (153); Rio 0.5.28's Vulkan renderer loses its device and
    draws empty frames (Rio's; 133, 153); the Servo workflow fails on GitHub's runner
    building mozangle. Work: Claude Fable 5.2 (design of the experience, orchestration,
    integration, the reviews' triage), Claude Opus 5.5 lanes (implementation), Claude Sonnet
    (delegated modules), GPT-6 Astra (reviews and 56 probe tests).
160. **The chrome's renderers, hardened and measured beside Servo** (17 November 2026, branch
    `r3-render`; RENDER.md §16). GPU icons are rasterized as the CPU backend paints them:
    across the buffer on an axis the path crosses, cut to what is shown
    (`PixelBounds::rasterized_within`, `Coverage::crop`); before, a path crossing a surface
    edge was up to 38 levels off the CPU backend and a far-reaching one asked for a pixmap of
    its own size, an allocation that could abort `sig`. The CPU backend's glyph cache starts
    over at the next frame when full (it stayed full for the session, every new glyph
    rasterized on every repaint). The Vulkan backend retires and destroys swapchains on
    `VK_EXT_swapchain_maintenance1` present fences where the driver has them (NVIDIA 595,
    lavapipe), which closes 125's open gap; its idle wait is then bounded and never
    `vkDeviceWaitIdle`; without the extension it is as before. Seven lifetime and retry
    findings of an outside review of that change fixed (a refused present's fence, leaks that
    keep their device, the acquire semaphore's drain, two out-of-date presents in a row are a
    `Surface` error). The comparison of the CPU backend with wgpu, Vulkan and the reference
    rasterizer covers both chromes, every item kind under five clips, scales 1, 1.25, 1.5
    and 2, and seeded random scenes through one backend instance, with a tolerance per class
    of pixel and its measured reason (`tests/support/compare.rs`); known and ignored:
    self-overlapping hairline strokes, corner radii over 12 px. `SIG_LAVAPIPE=1` adds a pass
    on Mesa's lavapipe (the ICD of the mesa already in `shell.nix`); `SIG_RENDER_FAIL` takes
    a list. `sighurt-render-wgpu` builds with Metal on macOS and DX12 on Windows for its
    tests (never GL; Linux's dependency set unchanged, `Cargo.lock` gained lines only); not
    yet run there. *Evidence*, louise-pc (RTX 4060, NVIDIA 595.80): `render/gpu-tests.sh` on
    NVIDIA and lavapipe with the validation layer, no message; headless.sh `renderers`
    111 of 111, with a fallback taken twice, a surface then a device failure and a storm of
    scales; beside Servo (`bench/render/servo.sh`: an animating page, tab churn, resizes,
    scale 1.5) 12 of 12 runs clean under every renderer and no chrome paint caused by the
    page; the golden images unchanged. *Measured* (bench/results/RENDER.md): the chrome's
    render 0.18 ms on the CPU, 0.27 ms Vulkan, 0.44 ms wgpu; a GPU renderer costs about
    160 MiB of RSS in a `sig` with the demo engine and 67 to 71 MiB beside Servo, nearly all
    of it the Vulkan loader and drivers at `vkCreateInstance` (the backends' own resources
    are about 1.4 MB), and 0.1 to 0.3 % idle CPU in NVIDIA's thread. So neither meets
    §14.5 and `auto` stays `cpu`. *Open*: a real output, Mesa's hardware drivers, eight
    chrome surfaces, the comparison on macOS's and Windows' runners. Work: Claude Opus 5.5
    (lane), Claude Sonnet (the comparison harness), GPT-6 Astra (review of the Vulkan
    lifetime code).
161. **The terminal pages' programs on macOS; the Wasm engine, a configuration watch, a
    report event and crash restoration on Windows** (17 November 2026, branch `r3-port`;
    amends 151; PORTING.md). On macOS the runtime's `pty.rs` is Unix's: a kqueue
    `EVFILT_PROC`/`NOTE_EXIT` watch (with `waitid(WNOWAIT)` for an exit before it) and an
    `EVFILT_USER` event for the session's end replace the pidfd and the pipe, `/dev/ptmx` is
    opened with `O_CLOEXEC`, and the child marks close-on-exec every descriptor below the
    higher of the soft limit and the highest one open before the fork, in place of
    `close_range`. The grants, the launch activation and the `PATH` rule are the core's and
    the same on every system. On Windows the Wasm engine builds without FFmpeg (video
    refuses, `video_none.rs`; `Cargo.lock` unchanged) and with it sig's own pages; the
    configuration is watched (`ReadDirectoryChangesW` on a thread: the stop event first, a
    deadline only the configuration file moves, an overflow read as a change); the event
    `Local\sighurt-report-<pid>` asks for the report, at most once a second, and is given up
    when the name already exists; an unhandled-exception filter puts the console back, its
    leave sequence written by a helper thread waited for 200 ms at most; the address line
    takes drive and share paths. Found on the way: rustix reads a `&mut Vec` as a buffer of
    its length, so the macOS configuration watch had never read its events and kept the
    owner loop awake after the first change in its directory (fixed); the macOS "stall" of
    the garbage test (151's open item) was the test's watchdog, the probe answer's late bytes
    having become hundreds of `sig://help` tabs through the default keys (the test's keys
    now only reach the page, and it runs again). An outside review of the lane's diff found
    six defects (the sweep's limit, the pre-created event, the filter's blocking write, three
    in the Windows watch), all fixed, and no Linux regression. The wgpu renderer's comparison
    with the CPU backend (160) runs on both runners: on Metal ("Apple Paravirtual device")
    within tolerance and blocking; on DX12 over WARP within tolerance in two runs, and in one
    the test process died with an access violation as four tests opened devices at once,
    unexplained, so that step does not block. *Evidence*: Ports run 44071337245 (macOS 969
    tests, Windows 962, none failed) and CI run 44071337156 on 627c3ee; louise-pc's Linux
    lines and both cross-checks. *Not there*: ConPTY for the terminal pages (they refuse on
    Windows; the design is in PORTING.md); video on Windows; any real terminal emulator; any
    web engine or window on either (Servo in the terminal on macOS is written up in
    PORTING.md, untested); the pre-created event, a stalled console and the overflow were
    not provoked on a runner. Work: Claude Opus 5.5 (lane), GPT-6 Astra (review).
162. **The terminal's output is read once, per-input work does not grow with the tabs, and
    `sig` starts without FFmpeg's device and filter libraries** (17 November 2026, branch
    `r3-perf`; `bench/results/R3-PERF.md`, `bench/HYPOTHESES.md` H-TUI2, H-TABS1, H-START3,
    H-ALLOC1, H-LTO1; amends 155). The output layer planned the whole unsent frame again
    before every short write (155's model; a pty takes a few KiB a write), 54 % of `sig`'s
    CPU with sixel and 71 % with kitty: it keeps the plan a short write did not use up, only
    while the rest it was made for is the queue's front, and passes eight bytes at a time over
    bytes that cannot change the parser's state. A kitty image after one input 23.8 → 8.5 ms,
    a kitty drag 36.7 → 15.2 % CPU and 45 → 24 ms at the median; sixel 6.4 → 3.7 ms and
    14.4 → 7.6 %; through tmux and idle unchanged; `sig` now sleeps until the pty has room
    (more wakeups during a kitty frame, less CPU). `BrowserState::tabs().nth` no longer
    summarises every earlier tab, the terminal chrome summarises the active tab only,
    `sync_semantics` and the core's `settle_engines` visit only the views that may be shown
    or focused, and the diagnostics report finds a view's tab by id: a megabyte of random
    input with up to 1 000 `sig://help` tabs 11.6 → 2.1 s (161's finding). ffmpeg-next is
    linked with `codec`, `format` and `software-scaling` only (about 60 shared objects
    fewer, all bound at start; `Cargo.lock` unchanged): `sig --version` 46 → 24 ms, the
    terminal's start 31 → 21 ms, the window's first frame about 5 ms sooner. An outside
    review found the skip, the kept plan's invalidations and the narrowed visits sound, and
    three defects: a plan kept for a rest the queue had replaced (not reachable at the
    browser's 16 MiB cap; fixed), and a compose-table cache by locale that kept an edited
    Compose file's old mappings and a failed parse (taken out: a keymap event is rare and
    1.7 ms). *Evidence*, louise-pc (Ryzen 5 5500, RTX 4060), each comparison inside one hold
    of the lock against 1.1.0: the tables of R3-PERF.md, which is also the baseline of 1.1.0
    there (terminal, window with Servo and WPE WebKit, startup, renderers, encoders); the CI
    lines without Servo, headless.sh 257 of 257, both cross-checks; the output fuzz tests and
    a test holding the skip against stepping byte by byte. *Measured and left for the user*:
    jemalloc preloaded (Servo scrolling 61.7 → 53.7 % CPU, a flooding guest's RSS 431 → 184
    MiB, 16 MiB more idle; a new dependency) and fat LTO of the light build (the sixel path
    17 % cheaper, the rest inside the spread, a ten times longer build). *Not shown*: any
    real terminal or display, the user's Rio and tmux, tmux 3.8, Servo or WPE WebKit pages
    in the terminal. Work: Claude Opus 5.5 (lane), GPT-6 Astra (review), Claude Fable 5.2
    (the review's fixes).
163. **A crash hunt: what a guest, a terminal or a web process can do to `sig` is bounded, and
    the round is verified whole** (17–18 November 2026, branch `r3-reliab` and the fixes after
    it on `config-ext`). Found by fuzzing the core with engines that answer late, stale and for
    the wrong view, the Wasm engine's drawing (any canvas commands painted; damage must repaint
    exactly), hostile guests, races at quit and storms in a pty, and fixed. *Wasm engine*: a
    panic while painting fails the frame, not the browser; a guest's pending events hold at
    most 4 MiB, its event types and STUN lists are bounded, it has at most 16 audio channels
    (a channel with nothing left to play gives its place to a new id), a request body counts
    against the network budget until sent, resolved URLs are remembered only when short,
    ended workers are forgotten once read and their unread messages hold 16 MiB between them;
    no threads proposal (an atomic wait could not be interrupted); damage measures text with
    painting's fonts, a clear against another op and more than 256 rectangles are the whole
    buffer (stale pixels before); each compiled-module cache write has its own temporary
    file. *Terminal*: the grid is at most 2048 by 1024, a cell never ends in what joins the
    next cell's cluster (every later cell was drawn a column off; a lone regional indicator
    is a blank), no field cursor off the grid, reading nothing from a hung-up terminal is its
    end, `--help` and `--version` into a closed pipe end without a panic, and home keeps its
    focused link when it is built again (Tab then Enter did nothing when the visits changed
    between them, 1 run in 20). *Session*: the lock is unlocked when its holders let go, not
    when the last forked child execs (the lock file is close-on-exec: no program `sig` starts
    holds it); a tab without history names segment 0; a terminal program's end is recorded
    before its exit is told (`Ptys::shutdown` could return with one missing, 6 runs in 30).
    *Engines*: WPE WebKit's shutdown ends its web processes (a busy page's outlived `sig` in
    14 of 60 quits) and a close ends one that stopped answering; no commit within a document
    before one committed; Ladybird's waiter stops on a hangup and a view shown again presents
    the frame Ladybird holds. *Tests*: the restore test waits until the pty stays full (the
    kernel drains it behind the writer: 19 failures in 30 on louise-pc), the typing test
    types no lone space, and the soak's and faults' keyboard outlives the run (wtype's sleep
    wrapped at 1 216 s, so a soak lost keys from its 20th minute; never seen at the default 10
    minutes). The wgpu renderer's description names the API in use (it said Vulkan on Metal
    and DX12). *Review*: an independent read found the lock, the caught panic, the damage and
    the terminal changes sound and four defects: channels never freed under the cap, ended
    workers' messages unbounded in bytes, the lone indicator dropped (all fixed), and one
    left: a WPE WebKit tab closed within about 3 s of its page hanging is not yet known to be
    unresponsive, and its web process can outlive `sig` (ending every web process at a tab's
    close would skip the page's unload handlers). *Evidence*, louise-pc on the merged tree
    (160–163): fmt and the clippy lines with and without Servo; the test lines; wgpu and
    Vulkan against the CPU backend; headless.sh 283 of 283, the chrome's 35, engines.sh 337,
    faults.sh 109, Rio and kitty with Servo and WPE WebKit 14 of 14; a 30-minute soak, 573
    checks, none failed; both cross-checks. On the desktop: Rio in tmux with sixel (the
    user's setup), every image check (pattern, idle, still, flicker, a tab storm), and the
    three intermittent tests 20 of 20 each after their fixes. On the final tree (2f63344, the
    desktop, 24 Nov): the all-features clippy and tests (186, none failed), headless.sh 283 of
    283, faults.sh 109 of 109 (/data/sig-builds/test-out/round-1124). *Not there*: Rio 0.5.28 still loses its Vulkan device on tmux's redraws (133, outside `sig`); the
    Rio-in-tmux scenario shows nothing on louise-pc, whose tmux or Rio differs. Work: Claude
    Opus 5.5 (the lane, and the review, GPT-6 Astra being out of usage), Claude Fable 5.2
    (the merge, the review's fixes, the intermittents, the verification).

164. **A paste carries pictures and files into pages** (25 November 2026, branch `paste`;
    Part A of `docs/rewrite/paste-2026-11-25.md`, with the rulings on two reviews at its end).
    The user: "add in the necessary support for this browser so that it can paste pictures and
    files into chatgpt or any other website." Neither Servo 0.7 nor WPE WebKit 2.52.6 can give
    a page a `File` through its own paste (read in the pinned sources), and a script can, so:
    *The service*: `Service::Paste { selection, limit, files }`, answered with
    `ServiceReply::Paste(Pasted::Text | Pasted::Files)`, at most 16 MiB and 16 files, names
    checked by `PastedFile::valid_name`; the engine never sees a path. *Who asks*: the Servo
    and WPE WebKit adapters, when their engine's own paste key arrives as a fresh press with no
    paste in flight (Servo Ctrl+V; WPE Ctrl+V and Shift+Insert, by key value with each
    engine's modifiers). The engine's own read during the paste is held against it; any other
    read stays `ClipboardRead`, and files never answer a read (Servo's `get_text` also serves
    a page's own read, and WPE reads nothing when the page cancels its paste event). *The
    core* names no key: it keeps `files` only for the front tab's view with the keyboard, in a
    focused window, after a key press delivered to that document at most 2 s ago, stores what
    it granted and checks the answer against it. A page's clipboard write keeps only text and
    HTML, so no page in `sig` can plant file names or pictures for a later paste; what other
    programs copy is trusted, as in every browser. *The runtime*: `Clipboard::offered` (the
    window's offer); in a terminal `wl-paste` from `PATH`'s absolute directories under
    `WAYLAND_DISPLAY`. Copied local regular files first (`stat`, a non-blocking open, `fstat`
    showing the same file, the budget held while reading, on a thread), then a picture, then
    text; a list that is not files gives way to the next type, more than 16 files fail with a
    notice, a rich read that fails fails the paste, at most 2 pastes at once, every phase ends
    on cancel, close and shutdown, logs carry kinds and sizes only. *The page* gets the files
    through `sighurt_semantic::paste::script`: it expects the document of the key (its origin,
    or its URL when the origin is opaque) before it touches the bytes, then dispatches a
    `paste` `ClipboardEvent` with a `DataTransfer` of `File`s (a script's event: `isTrusted`
    is false); WPE runs it in the isolated world and no picture type is announced to WebKit.
    *The outcome*: the adapter reports one `EngineEvent::PasteOutcome` (claimed, unclaimed,
    gone, failed after 10 s) and the core words the notice from it, so the user is told what
    happened, not what was attempted. *Reviews*: GPT-6 Astra on the design (16 findings, all
    adopted: the first draft upgraded the engine's read by a "paste chord" the core had seen
    pass, which proved neither delivery nor that the read was the paste); an independent Opus
    read of the code (four defects fixed: a page could plant a URI list, the expected origin
    was taken at the answer, the notice could claim a paste that never happened, `wl-paste`
    was killed before it was reaped). *Known limits*: a frame inside the page that holds the
    focus does not get the event; the page sees the engine's own empty paste first; the paste
    key is matched by key value; in the terminal's text mode a paste is text; CEF, Ladybird,
    NetSurf and the Wasm engine paste text only. *Evidence*: the core's
    `a_paste_carries_files_only_after_a_fresh_key_in_the_page_in_front`,
    `a_pastes_answer_is_checked_against_what_was_granted`,
    `pages_write_only_text_and_html_to_the_clipboard` and
    `a_paste_while_a_file_choice_holds_the_line_carries_no_files`; the runtime's `paste::*`
    and `services::paste_tests::*` (a temporary directory, a FIFO, a fake `wl-paste`);
    `sighurt-semantic`'s `paste::tests`; the adapters' paste-key, `a_read_is_never_a_paste`
    and `a_pastes_files_expect_the_document_of_its_key` tests; `sighurt-wayland`'s
    `the_clipboard_goes_both_ways` with `clipboard_offered`. On louise-pc, the merged tree
    (c03ba53): clippy of the Servo and WPE adapters and of `sig`, their library tests (67 and
    28), `engines.sh paste`, 20 of 20 in Servo and WPE WebKit (a picture, copied files with
    their names, types, sizes and checksums, text, WPE's Shift+Insert, a listener that
    cancels every paste, no paste and no file for a page's own read);
    `real-terminals.sh kitty-paste-wpe kitty-paste-servo`, 8 of 8, through the real
    `wl-paste` (for a text paste kitty must be told to allow clipboard reads, or it asks).
    chatgpt.com itself, not logged in, in the private compositor: in Servo and in WPE WebKit
    the pasted picture appears as an attachment in the message box, and the notice is
    `Pasted image.png (178 bytes) into chatgpt.com`: the page claimed the event. (That run's
    script also typed a command into the message box by mistake and sent it, an anonymous
    message holding the test square.) Work: Claude Fable 5.2 (the design, the rulings),
    Claude Opus 5.5 (the implementation, its fixes, the merge, both code reviews), GPT-6
    Astra (the design review; out of usage for the code review).

165. **A page's file field is answered with the path the user types (`file.choose`)** (25
    November 2026, branch `paste`; Part B of the same document). `Service::PickFiles`, which
    every adapter with a chooser already sent and the runtime answered `Unsupported`, is held
    by the core as the one pending choice: allowed only for the view the front tab shows,
    while the page has the keyboard in a focused window, after the key press or click the
    service policy requires, so a background page, or a timer while the user types in the
    line, cannot take it. Opening it ends the page's element fullscreen, moves the keyboard to
    the chrome and gives the line `:file.choose ` through the effects `location.focus <text>`
    uses: no chrome or frontend changed (checked in the standard, line and terminal chromes).
    `file.choose <path>` (a new command and command area, so `[commands] file` is no longer a
    valid alias) becomes `Effect::ChooseFiles`; the runtime resolves `~`, requires an absolute
    path to an existing regular file (a directory for a folder request), refuses control
    characters and non-UTF-8 paths, and answers through `ServiceDone`. A bad path comes back
    as `BrowserEvent::ChoiceRejected`, which does not use the request up: a notice says why
    and the line opens again with the text. Every chrome's Enter and Escape give the page the
    keyboard first, so the choice is *open* while the line is and *closed* after;
    `file.choose` answers in either, the keyboard returning to the chrome opens it again, and
    in the closed state the next key or click in the page, or any other command, ends it: so
    Escape ends the page's request at the user's next action, not at once. A request the page
    withdraws while the line is open gives `<host> no longer asks for a file` and the keyboard
    back. While a choice is pending the page stays focused in its engine (Servo hides a
    picker, cancelling the request, when its input is blurred); keys still go to the line, and
    a paste then carries no files. WPE WebKit percent-decodes chosen paths, so its adapter
    escapes `%`. The engine opens the path itself: no staging copy. No dialog, portal or
    helper program (the user's desktop has no portal). *Review* (Opus): three defects fixed
    (the keyboard condition, the documents saying Escape cancels, a stale line after a
    withdrawn request); the notice names the page's host, not an asking frame's (Servo 0.7
    keeps the frame's origin private). *Left for later*: completing the path as it is typed,
    several files in one choice, an external chooser program, the page's `accept` filter, the
    `stat` on the owner thread. *Evidence*: the file-chooser tests
    of `crates/sighurt-core/tests/browser.rs` and `tests/fullscreen.rs`, the runtime's
    `choose_path` tests, `a_chosen_paths_percent_signs_are_escaped_for_webkit`; on louise-pc
    on the merged tree, `engines.sh choose`, 15 of 15 in Servo and WPE WebKit (the typed
    path is the file the page gets, a relative path is refused and the line opens again, a
    file named `a%2fb.txt` in WPE, Escape then a key ends the request, Escape then the line
    and `file.choose` still answers). Ladybird and NetSurf, which send `PickFiles` too, were
    not run. Work: Claude Sonnet 5.5 (the implementation, its fixes, the terminal and
    chatgpt.com runs of 164), Claude Opus 5.5 (the review), Claude Fable 5.2 (the design,
    the rulings).

166. **Servo's timer crash: the user's SIGSEGV is a garbage-collection hazard in Servo 0.7,
    fixed in the vendored servo-script** (29 November to 1 December 2026, branch `r4-crash`).
    The user's `sig` had crashed on their machine: `coredumpctl` shows sig 1.0.0 (22 November)
    and 1.1.0 (28 November), both `--gui`, dying with SIGSEGV on a Servo script thread with one
    stack, `JS::GetNonCCWObjectGlobal` from `GlobalScope::from_object` from
    `script_bindings::callback::call_setup` from `OneshotTimers::fire_timer`. *Cause*: Servo 0.7
    includes servo/servo#48315, which stops rooting a stored callback, so one is alive only
    while something traces it. `fire_timer` moves every timer that is due into a local `Vec`
    that nothing traces and runs them one after the other; while the first runs JavaScript, a
    collection frees the functions of the others that only their timer held (an anonymous
    `setTimeout(() => ..., 0)`), and calling the next reads the realm of a freed object. A page
    that schedules timers together and allocates in the first one is enough (upstream issue
    servo/servo#48538, the same stack). *The fix* is the third part of
    `third_party/servo-script/SIGHURT-PATCH.md`: upstream's servo/servo#48548 (commit
    3ae0049380, 3 October 2026, after 0.7's branch) ported as it is. A timer taken out of the
    list is rooted (`OneshotTimer::root`: its function a `RootedCallback`, its arguments a
    `RootedTraceableBox`) for as long as it is out, through its call and an interval's
    rescheduling, and JS timers are split from the others (`OneshotTimerOrJsCallback`,
    `GlobalScope::schedule_js_callback`). The one hunk that did not apply is the collection
    loop, because 0.7 lacks #48558 (which only preallocates that `Vec`); it takes the rooted
    timer the same way. The round's rules forbade any change under `third_party/` except the
    crash lane's, because a change rebuilds Servo for every lane sharing a tree. *The same
    merge* also holds, from commit titles only: the Wayland host no longer panics
    `wayland-client` on a NUL in a field's surrounding text or a clipboard type; a DMA-BUF the
    compositor does not import is refused before `create_immed` (WPE), NULs from WebKit's
    callbacks are handled, and WPE's inbox is dropped outside its borrow; CEF refuses a popup or
    navigation when its handler panics; Ladybird checks the shim's frame; a huge key code
    saturates; and `sites.sh` and `stress.sh` are new scripts. *Evidence*: the regression pages
    are `apps/sighurt-browser/tests/pages/timers-gc.html` (the shape of upstream's crashtest
    `pending-timer-crash.html`, in rounds), `interval-gc.html`, `foreign-callbacks.html`,
    `webgl-buffers.html` and a page with a NUL field, run by `engines.sh OUT crash`, each page
    in its own `sig`. Against the unpatched tree `timers-gc` ends with "Segmentation fault (core
    dumped)" and the scenario fails 7 checks (`crash/runs/unpatched.log` in the round's
    directory); on the merged tree, on louise-pc, 1 December, `engines.sh crash` passes 13 of 13
    (`verify/engines-2-crash.log`), and a probe page ran 480 of 480 timers. The first run on the
    merged tree failed 2 checks, both the test's: a page that only changes its title rewrites no
    session file, which the check waited for, so the timer pages now tell the server when they
    are done (`/done/<page>-ok`, commit 42390f1). *Left for later*: the WebGL buffer guard of
    part one (older than this round) is still a guard and not a fix (the call sequence that
    unbalances the counter has not been found); the sources give no result for the lane's
    `sites.sh` and `stress.sh` runs; a crash nobody has met yet is what 167 is the floor under.
    Work: Claude Opus 5.5 (the crash lane: the diagnosis, the port, the scenario, the
    hardening), Claude Fable 5.2 (the crash evidence, the test fix, the merge).

167. **`sig` restarts itself after a crash** (29 November to 1 December 2026, branch
    `r4-recover`; `docs/rewrite/recover-2026-11-29.md`). Engines run in `sig`'s process, so a
    native crash takes the whole browser down, and the user's had crashed (166). This is the
    floor under the crashes nobody has found: `sig` starts again with its session restored and
    writes down what happened. *The design* (the lead's): on Unix an interactive run forks at
    the start of `main`, before any thread, engine, window or terminal (`supervise::start`,
    `apps/sighurt-browser/src/supervise.rs`). The child goes on as the browser; the parent,
    `sig-supervisor` on Linux, only waits, forwards SIGTERM, SIGINT, SIGHUP, SIGUSR1, SIGUSR2
    and SIGQUIT to the browser, and ends as it ended: with its exit code, or by the signal for
    any signal but a crash. SIGSEGV, SIGABRT, SIGBUS, SIGILL, SIGFPE, SIGTRAP and SIGSYS are
    crashes: the first and second within 60 s are recorded and a new browser is started, the
    third is recorded and the supervisor says it gives up and dies by that signal
    (`supervise::decide`, a pure function). For the terminal frontend the supervisor puts the
    terminal back first (`sighurt_tui::term::leave`, then the saved `termios` and file flags).
    One line goes to `crashes.log` beside `session.toml` (mode 0600, the last 200 records, at
    most 64 KiB): time, version, frontend, signal, pid, run time, restart number, never a URL or
    a title. The new browser gets `Environment::after_crash`: the core restores the session as
    at any start, opens the command line's addresses only when nothing was restored, says in one
    notice what happened, and when the crashed browser lived under 10 s loads no page and shows
    a `sig://home` tab, the restored tabs all there and unloaded. No supervisor for `--dump`,
    `--help`, `--version`, `--default-config` or an argument error, with `--no-restart` or
    `SIG_NO_RESTART`, or on Windows. On Linux the browser asks for SIGTERM when its parent dies
    (`PR_SET_PDEATHSIG`); macOS has no such call, so a browser whose supervisor was SIGKILLed
    goes on unsupervised. **Every test or script that signals or measures the pid it starts sets
    `SIG_NO_RESTART=1` in its launch helper**, or it measures the supervisor (commits b72d34c
    and 2057ee4). The supervisor is not a sandbox. *Found on the first full run of its scenario,
    on 1 December*: a browser started after a crash inherited the name `sig-supervisor`, so
    `pkill -x sig` missed it; every browser now takes back the name `sig` was started with
    (`PR_GET_NAME` before the first fork, commit 8c0e8f3). The scenario's seven failures in
    that run were first misread as a core dump of 17 s. The final verification showed the cause,
    which is the test's: one `kill -SEGV` does not kill a window `sig` (Rust's runtime handles
    SIGSEGV to tell a stack overflow, and for one that `kill` sent its handler only puts the
    default action back), so the scenario's first signal killed nothing and its later ones were
    one browser behind; the 17 s were the time to its next signal, and that `sig`'s dump took
    under a second. What stays true is that the restart follows the core dump: the status of a
    crashed browser arrives when the kernel has written its core, 4.7 to 10.8 s for the
    installed `sig` by the desktop's journal (179), and the dying process holds the session
    lock until then. The scenario now sends the signal twice, and it and the pty tests turn
    core dumps off and bound their waits (178). *Evidence*: the unit tests of `decide` and
    `bound_log`; the core's tests of the notice, the command line after a crash and the guard;
    `tests/tui.rs` `supervised_*` on louise-pc, 6 of 6 after commit 56110af (the first run
    failed 2 of 6; that commit moves the supervisor's termios to rustix, as the terminal
    frontend does, because the C library's round trip changed the pty's speeds, and makes the
    loop test wait for the session's first save). On the tree before the fix `headless.sh`
    passed 420 checks and failed 7, all seven in the supervisor scenario (the verification of 1
    December), and the scenario has been bounded since; its run on the finished tree is part of
    the final verification, not cited here. *Left for later*: Windows has no supervisor, and on
    macOS a browser whose supervisor was SIGKILLed goes on unsupervised. Work: Claude Fable 5.2
    (the design, the name fix, the scenario's bounds, the pty tests' fixes), Claude Opus 5.5
    (the lane that built it).

168. **Customization: questions, not events, and the plumbing** (29 November 2026 to 1 December,
    branch `r4-experience`; `docs/rewrite/customization-2026-11-29.md`, with the lead's rulings
    and the review). The user asked that customization stay Rust compiled into the executable
    and be "better, more philosophically pure and nicer". *The principle*: a function of an
    experience is always the answer to a question the browser asks at a defined point (what does
    this key do, what does this command run, what does this line say, which mode does this
    address start in); it reads a bounded read-only view (`sighurt_api::keymap::Browser`) and
    returns data, and holds nothing of the browser. Event reactions are rejected: a command must
    have the user behind it, and a reaction to a page's event would hand pages the clipboard,
    synthetic keys and the activation rules. After the review the rule is worded as: no function
    of an experience turns a non-user event into commands; every question asked outside a user's
    own key, command or click has a restricted result type (a mode, a text) and the core owns
    the state it needs. Event-driven behaviour is not excluded, event-driven authority is. *Part
    5 of `experience-2026-11-15.md` (configurations as Wasm modules) is withdrawn*: the user
    wants Rust compiled into `sig`; its purity rules stay, justified by the pure core. *The
    plumbing*: `main` is `run(sighurt_config_example::configure())` and `run(experience)` holds
    what `main` held, in the same file (the supervisor was added to `main` at the same time).
    `sighurt-runtime` no longer depends on `sighurt-config-example` and never calls
    `configure()`; `sighurt_runtime::registry::Checked::new(experience)` checks the experience
    once for both frontends (its keys, interface and commands), the frontends' options carry it,
    and an experience with any problem is not used: the default runs, with a notice.
    `SIGHURT_EXPERIENCE=/absolute/file.rs` at build time compiles that file in through
    `sighurt-config-example`'s build script (a `#[path]` stub in `OUT_DIR`; the path escaped as
    a Rust string; a relative or missing path is a build error; `rerun-if-env-changed`).
    `configure()` stays the crate's only required export, so the user's NixOS `postPatch`, which
    replaces the whole `lib.rs`, still works; which file was compiled in is optional metadata.
    `sig --check-config` prints the experience compiled in and every problem of it and of the
    configuration file for each frontend the build has, exits 1 when there is one, and is never
    supervised. Every call of a user's function (a custom action, a mode's fallback, a computed
    command, a label) goes through `sighurt_core::guard(describe, f) -> Result<R, Panicked>`,
    which sets a scoped thread-local marker (`guarded()`) and catches only the invocation: the
    key is taken with no commands, a notice names the function, and the terminal's panic hooks
    and `main`'s hook, which honour the marker, neither restore the terminal nor log the payload
    (it can hold page text). State the function captured is not rolled back, and a destructor
    that panics while unwinding can still abort. The workspace therefore keeps unwinding panics
    in every profile. *Review*: GPT-6 Astra read the study and the rulings
    (`reviews-customization-astra.md`, 14 findings with `file:line` evidence) and all 14 were
    adopted. The ones that changed the build: the terminal's panic hooks restore the terminal
    before unwinding reaches a catcher (the marker); computed commands must be evaluated at
    their position and not expanded with the binding; the parsers need descriptors, not names; a
    mode by address needs an explicit ownership state and a reconcile before the page's text
    input is derived (169); `configure()` stays the only required export; and the
    question-shaped syntax is not itself the security boundary (the wording above). *Left for
    later*: settings from Rust (the lead is to ask the user before it is built), a user crate
    owning `main` out of tree, a pen component in the tree, folding the line chrome in; nothing
    a user wrote changes meaning in 1.2.0. *Evidence*: the acceptance script `accept/run.sh` of
    the lane (two copies of the tree at one commit, each with its own target directory): the
    NixOS `postPatch` applied by hand builds and `--check-config` reports no problem, the same
    user file compiled in through `SIGHURT_EXPERIENCE` gives the same keys
    (`SAME-KEYS-AT-HEAD`), a bad fixture experience reports its one problem and exits 1, and a
    relative or a missing path fails the build with a message; `tests/fixtures/experience.rs`
    compiled in, with the tests that need it in `tests/tui.rs`; the key snapshot
    `sdk/sighurt-config/tests/defaults.keys`, which the ergonomics did not change. On 1 December
    the lead checked the user's own `/etc/nixos/sighurt/experience.rs` against the new tree: it
    compiles and `--check-config` says no problems. It starts from `Experience::default()`, so
    it inherits `ctrl-s`, `f`, `F`, `y l`, `ctrl-c`, `y s`, `p` and `P`; its own `ctrl-v`
    (passthrough) replaces the default's `page.paste`, so `page.paste` has no NORMAL key for
    them. Nothing in `/etc/nixos` was edited. Work: Claude Fable 5.2 (the study, the rulings,
    the check of the user's file), GPT-6 Astra (the review), Claude Opus 5.5 (the lane).

169. **Commands of the experience, a mode by address, and a kinder SDK** (same round and
    branch). *Commands*: `sig.commands.define(name, commands)` names 1 to 8 built-in commands,
    as a `[commands]` alias does, and `define_fn(name, describe, f)` computes them when the
    command is run from its one optional argument (the rest of the line) and the `Browser` view
    (`sighurt_api::commands::{Definition, CustomCommand}`, `Command::Custom(name, argument)`). A
    command of the experience is typed on the `:` line, bound from TOML, bound in the
    experience, listed on the help page. A computed command is evaluated at its execution
    position, seeing the browser as the commands before it left it (`["tab.next", "copy-title"]`
    copies the new tab's title); its whole result (at most 64 built-in commands, no custom
    command inside) is validated before any of it runs, and an invalid one runs nothing and is a
    notice. It never repeats on a held key; a static definition keeps the rule that no mode
    switch may be in it. Parsing takes descriptors (`CommandSet`'s second constructor), and both
    window chromes and the terminal build their parsers from them. Precedence keeps provenance:
    bundled defaults, then the experience, then the user's file; the bundled `help` alias does
    not override an experience's `help`, which the default experience defines (the bundled file
    still does too). The canonical argument has its edges trimmed, its inside kept, no quoting
    and no `;`. *A mode by address*:
    `sig.keys.mode("passthrough").auto_on("https://docs.google.com")` (`Mode::auto_on`, at most
    64 `UrlPattern`s; no TOML). In `settle`, before the page's text input and the indicator are
    derived, `Engine::reconcile` asks which mode the shown tab's committed address starts in.
    The trigger is that address changing (a same-document commit counts; a pending address
    never) or the shown tab changing. An interval is the tab and the winning mode: entering it
    saves the current mode as its baseline and owns the mode; when it ends and is still owned,
    the baseline is restored before the next interval is entered (normal, A, B, unmatched ends
    in normal); `input.mode` from anywhere clears the ownership, so a user who left the mode
    stays where they went and a reload of the same address enters nothing. The switch is the key
    engine's own and never `run_command` (which would dismiss a pending file choice): it drops
    an unfinished sequence, lifts no typing hold, grants no activation and never gives typing
    back to a page whose tab came to the front by itself. Two modes with one pattern are a
    `Keys::check` problem; the most specific pattern wins. *The SDK* (from the user's real file,
    all additive): `IntoAction` for `[&str; N]` and `Vec<&str>`, `From<Command>`,
    `From<Vec<Command>>` and `From<Option<Command>>` for `Outcome` (`None`: taken, nothing
    runs), `custom` taking `Into<Outcome>`, `Browser::active()` (the selected tab) and
    `Browser::mode()`, `Mode::strict(name)`, the table handles' `indicator`, `page_text` and
    `unmatched`, `Experience::check`, and `close_tabs_where`. *Evidence*:
    `fuzz_custom_commands_round_trip_with_their_descriptors` in `sighurt-api`;
    `crates/sighurt-core/tests/browser.rs`, which the lane changed 273 lines for commands and
    modes by address; the key snapshot test `defaults_keys.rs`, the same keys after
    `defaults.rs` was rewritten with the new ergonomics; the fixture experience in
    `tests/tui.rs`; on louise-pc the lane's own `headless.sh` run of `commands`, `config`,
    `example`, `main` and `pages`, no failed check. *Left for later*: TOML does not get
    `auto_on`. Work: Claude Opus 5.5 (the lane), Claude Fable 5.2 (the rulings, the merge),
    GPT-6 Astra (the review of the design).

170. **Labels: text the experience computes, in both frontends** (29 November to 1 December
    2026, branch `r4-labels`, merged on 1 December; "Labels, built" in
    `docs/rewrite/interface-2026-11-16.md`). `Component::Label` (an `id`, text fixed or
    computed) was in the interface tree since the interface round of 16 November and no frontend
    drew it. Now `label(describe, f)` in the prelude, `label(Side, text)`,
    `overlay_label(Anchor, text)` and `terminal.label(Side, text)` put one in either tree. The
    question a label answers is "what does this line say now": its function reads the `Browser`
    view and returns `Vec<Span>`, a `Span` being text and a `Tone` of the theme (`Text`,
    `Muted`, `Dim`, `Error`, `Accent`), never a colour or a font. The core evaluates the running
    frontend's labels after every update, after `settle` (`sighurt_core::labels`), keeps what
    they say and redraws the chrome (`Effect::RedrawChrome`) only when it changed, so page
    animation, which reaches no update, evaluates nothing; there is no timer, and a clock is not
    expressible by design. The text is contained by `sighurt_api::ui::contain_spans` (at most 8
    spans and 256 characters together, control and bidi characters gone), as a page's title is,
    and again by each chrome. A panicking function is caught by `sighurt_core::guard` (168),
    shows nothing, gets one notice, and is not called again while the tree has that label.
    `Node::check`: at most 3 labels per tree with unique ids, a label a strip in a column (never
    in a row) or in the window an overlay layer, one line in the terminal. In the window each
    label is a surface of its own (`label-1` to `label-3`, a fixed pool, dropped before the
    status strip), because with the wgpu and Vulkan backends a surface is a swapchain
    re-rendered whole and a label that shared `chrome` would re-render the tabs and toolbar at
    every change; the terminal draws labels as lines, dropped first when the page would lose its
    last room. The branch's own test hook, the runtime environment variable
    `SIGHURT_TEST_LABELS` (debug builds), contradicted "the runtime never picks an experience",
    so at the merge it was replaced by the fixture experience
    `apps/sighurt-browser/tests/fixtures/experience.rs` compiled in through
    `SIGHURT_EXPERIENCE`: a test experience is compiled in one way. The experience lane's
    `guard` is the one helper; the labels' own was dropped. *Evidence*: on the merged tree on
    the desktop, 805 tests of the light crates passed (golden images for each label placement
    included), `sighurt-tui` 263, and the two fixture tests of `tests/tui.rs` pass with the
    fixture built in; on louise-pc `headless.sh labels` 27 of 27 (the label surfaces mapped
    under `cpu`, `wgpu` and `vulkan`, no chrome paint from page animation, a label change paints
    only label surfaces, and the hint overlay shown with the label lines). *Left for later*: a
    function that panics shows "nothing until `sig` starts again" in the notice, but the label
    is enabled again when the tree changes (a reload with another `[ui.layout]`); the window's
    title as a function; the lane's `tui.rs` test writes a grid dump to a hard-coded machine
    path (harmless elsewhere). Work: Claude Opus 5.5 (the lane and the merge), Claude Fable 5.2
    (ruling F).

171. **The small actions: copy, scroll, hard reload, paste-and-go, Ctrl+wheel zoom, links other
    programs own, titles** (29 November to 1 December 2026, branch `r4-actions`). From the audit
    of what `sig` lacked (`round-1129/audit/basic-actions.md`, a Sonnet read-only audit whose
    rows were leads, not facts). *Commands*: `page.copy` (`EngineCommand::Copy`, capability
    `copy`: Servo's `EditingAction(Copy)`, WPE's `execute_editing_command("Copy")`, CEF's Ctrl+C
    path, the demo; the Wasm, Ladybird and NetSurf engines say they cannot), whose clipboard
    write is a page request like any other: after `page.copy` the core lets that document's next
    non-empty write through once, and a new document drops the grant; `page.scroll
    up|down|left|right [n|half|page]` and `page.scroll top|bottom` (lines, half and page are
    `Effect::Scroll`, offered first to `Frontend::scroll`, which the terminal's text mode
    answers by scrolling its rows, otherwise a wheel event the runtime sizes from the target at
    the pointer's last position or the centre, a line being 40/120 of a notch; top and bottom
    press Home and End); `page.reload hard` (`Reload { bypass_cache }`, capability
    `reload_bypass_cache`: WPE, CEF and the demo; Servo 0.7's reload has no cache mode in the
    pinned sources, so there it is a normal reload and a notice says so); `page.open-clipboard`
    and `tab.open-clipboard` (a text `ClipboardRead`, at most 8 KiB, control characters become
    spaces, each failure a notice). *Mouse*: `[input.buttons] ctrl-wheel-up` and
    `ctrl-wheel-down` default to `page.zoom-in` and `page.zoom-out`, one command per notch
    (fractions and 60 px of touchpad add up), a taken event never forwarded, `""` leaves
    Ctrl+wheel to the page. *Other programs*: a link no engine is routed to whose scheme
    `permissions::is_external` allows (`mailto:`, `tel:`) becomes `Service::OpenExternal` and
    uses up the click, a notice without one; `smb`, `ssh`, other never-external schemes and
    `javascript:` stay refused. *Titles*: the window's follows the shown tab
    (`TabSummary::page_title`, then " — Sighurt", cut at 256 bytes, sent with
    `xdg_toplevel.set_title` only when it changes) and the terminal's is OSC 2, sanitized and
    cut at 128 characters, with the xterm title stack pushed on entry and popped on every
    restore path (not in a tmux pane whose pages are sixel pictures: 179). *Default keys* added: `ctrl-c` (window) and `y s`, `y t`, `h`, `l`, `R`, `s`,
    `D`, `<`, `>`, `g $`, `g h`, `p`, `P`; changed: `ctrl-d` and `ctrl-u` scroll half a page
    (they were page down and up) and `g g` is the top (the single `g` is gone, so `g $` and `g
    h` can exist). The user's own keys in `/etc/nixos/sighurt/experience.rs` replace the
    defaults with the same meaning for `g g`, `g $`, `g h`, `D`, `<`, `>` and `y t`. WPE's
    adapter was fixed on the way (commit b2f92ef): copy acts for the view it was asked of, pixel
    scroll deltas undo WebKit's 2.5 times, and a link for another program goes to the core with
    or without a gesture. *Evidence*: `crates/sighurt-core/tests/actions.rs` (8 tests at the
    lane's end); on the desktop the light crates 625 passed, `sighurt-tui` 222, `tests/tui.rs`
    54, both cross-checks clean; `headless.sh actions` 13 of 13; and on louise-pc on the merged
    tree `engines.sh actions` 39 passed, 0 failed (`verify/engines-1-actions.log`), after the
    first Servo and WPE run of the lane's scenario had failed 4 checks in WPE (copy, the
    half-page scroll at 125 %, the cache test of the reload, a silent script's `mailto:`), which
    the lane fixed. *Left for later*: `y f` in text mode was tested by a unit test of
    `BrowserEvent::LinkFocused` only (the demo's links are not http); the diagnostics carry
    neither status text nor zoom, so `headless.sh actions` reads a test-only `demo-status:` line
    (`SIG_DEMO_STATUS_LOG`). Work: Claude Opus 5.5 (the lane lead: design, API, core, runtime,
    adapters, defaults), Claude Sonnet 5.5 (three subagents: the terminal, the window and demo
    engine, the `engines.sh` scenario).

172. **Link hints** (29 November to 1 December 2026, branch `r4-hints`;
    `docs/rewrite/hints-2026-11-29.md`). `page.hint [follow|tab|copy]`, bound to `f`, `F` and `y
    l` (not Vimium's `y f`, which already copies the link under the pointer), labels what can be
    activated in the visible page with prefix-free labels from `[hints] alphabet` (default
    `asdfghjkl`; 2 to 32 distinct characters), and the user types a label. The core's hint mode
    (`sighurt_core::hints`) starts only for the front tab's committed document while the window
    and the page have the keyboard, and takes keys before the key engine: characters narrow the
    labels, Backspace takes one back, Escape ends it, any other key ends it and is then handled
    as usual; a click, a scroll, a command, the tab or page changing and `PageAreaChanged` end
    it too. The targets (`sighurt_api::hints`: `HintTarget`, `HintTargets`, at most
    `MAX_HINT_TARGETS` = 500 in document order, `truncated` when cut) come from the frontend
    first (`Frontend::hints`: the terminal's text mode labels its own text) and otherwise from
    an engine that declares `hints` (Servo, WPE WebKit and the demo engine) as
    `EngineCommand::Hints` answered by `EngineEvent::HintTargets`, which counts only for the
    current request, view and document and which the runtime drops when `HintTargets::check`
    fails; other engines and `sig://home` answer that they cannot. The finder is
    `sighurt-semantic`'s `hints.js`, in the extraction's world and sharing its node ids. A pick
    acts through the semantic path (`Activate`, or `Focus` for a field: a user activation in the
    page), opens a link in a new tab under the page-navigation rules (`By::Page`, no `sig:`), or
    copies its address; an engine refusing the action reports `EngineEvent::SemanticRefused`.
    The window draws the labels on a host-owned transparent shared-memory overlay above every
    chrome surface and the prompt's surface below it, drawn by `sighurt_ui::hints` with a CPU
    backend of its own whatever the renderer (not a chrome surface, so not counted in the
    interface's cap); the terminal draws them as cells, kitty's picture sent again below the
    cell backgrounds while they show. *The WPE defect the end-to-end test found*: with semantics
    off (the window) nothing held WebKit's named world `sighurt`, so WebKit dropped it after the
    script ran and the action after a label found no node table and was refused as missing;
    `Then::Hints` now registers the message handler in that world first (commit eb4adaa), which
    keeps it alive. *Limits*: a page that scrolls itself after the labels are drawn is not
    noticed; cross-origin frames and closed shadow roots are not hinted; an element is judged
    covered from two points only; in Servo the script runs in the page's main world, which a
    page can observe; sixel draws the labels again after every frame; `hints.js` adds ids to the
    shared reverse map past the extraction's cap and never evicts them, bounded per request but
    growing over repeated `f` on a big page until the document goes. *Evidence*: on louise-pc
    `headless.sh hints main labels` hints 88 of 88, main 29 of 29, labels 27 of 27; `engines.sh
    hints` (local pages: a link, a new tab, a copied address, a field, Escape, a same-origin
    frame, a page its script scrolled, 2 000 links cut at 500 with a notice) Servo 39 of 39 and
    WPE 39 of 39 after the fix (WPE failed 7 checks before it); `tests/tui.rs` text-mode, kitty
    and sixel tests, 3 hint tests; clippy of the Servo and WPE adapters clean. *Left for later*:
    images were not a target kind (174 adds `page.hint image`); the full `engines.sh` and
    `headless.sh` were not run by the lane (the lead's verification covers them); `sync_hints`
    takes the scale from the first chrome lease, right with one window. Work: Claude Opus 5.5
    (the lane, in two sessions), the lead's merge by Claude Fable 5.2.

173. **Downloads run, and saving a page is a download** (1 December 2026, branches
    `r4-downloads` and `r4-dlfix`). The user asked that Ctrl+S save a website's content into a
    file and that `sig` allow downloading files from websites, and to "choose the most
    philosophically pure path". The lead's ruling: one mechanism. `page.save` (no argument,
    `ctrl-s` in NORMAL in both frontends) asks the existing download service for the shown
    document's committed address, as the user's own request: no page throttle, no click needed,
    the same policy, names, folder, cookies, notices and `download.cancel`. An `http` or `https`
    address with a host is `DownloadSource::Url`; a `data:` address is `DownloadSource::Data`,
    decoded by the core; WPE WebKit's own transfers are `DownloadSource::Engine`. Nothing is
    saved for `file:`, `sig:`, `about:`, `blob:`, a page with no document or a failed one
    ("There is nothing to save here"); a failed save is the notice `Couldn't save the page:
    <error>` (the core tracks at most 8 in `Actions::saves`). Names: the server's
    `Content-Disposition` name, then the final address's last path segment, then the host, and
    `.html` added to an HTML response whose name has no extension (a host's `.com` does not
    count: `example.com.html`); this applies to every download. The runtime asks the engine's
    `CookieJar` for each hop of a fetch and never sends a cookie to another host after a
    redirect, at most 8 downloads at once, never overwrites, never a dot file. *The first run on
    the merged tree (1 December, 8d23d8b, louise-pc, the first run of the scenario ever) passed
    23 and failed 13* (`verify/downloads-findings.md`): Servo downloaded nothing and `page.save`
    never reached the server in either engine; WPE left `~` backups and partial files. The
    causes, fixed by the `dlfix` lane (Claude Opus 5.5): the frontends' engine wrappers did not
    forward `cookie_jar` or `cancel_download` (so every fetch had no cookies and
    `download.cancel` never reached a WebKit transfer); WPE had no cookie jar (new
    `engines/sighurt-engine-wpe/src/cookies.rs`, through `webkit_cookie_manager_get_cookies` on
    the owner thread, HttpOnly included, SameSite=Strict filtered); the WPE adapter pre-created
    `<name>.wkdownload`, which WebKit 2.52 opens with `g_file_replace(make_backup=TRUE)`, hence
    the `~` backup and a `.goutputstream-XXXXXX` file a cancel left, so it now only checks that
    the name is free; Servo's unknown-content check tested `location.origin`, which stays the
    address's origin, and now tests `window.origin`; Servo reports no `LoadStatus::Started` for
    an unknown-content document a link opened, so the navigator gave it the previous document's
    generation and the once-per-document guard blocked every later download (the guard now marks
    the DOM document); Servo 0.7 has no `download` property on links (the hook reads the plain
    property); and it runs user scripts only in top-level documents (the hook installs itself
    into each same-origin frame, and the adapter drops a queued address of another origin). *The
    fourth servo-script patch*: Servo 0.7 ignores `Content-Disposition`, and an embedder sees
    requests only (`load_web_resource`), never a response's headers before the commit, so an
    attachment of a type Servo shows (text, CSV, JSON, HTML, an image) was shown. For a
    top-level navigation whose response says `attachment` (the disposition type,
    case-insensitive, read as bytes, `is_attachment`), `ParserContext::process_response` sets
    the content type to `application/octet-stream`, Servo commits its "Unknown content type"
    document and the adapter's existing path downloads that address; frames keep showing theirs.
    `SIGHURT-PATCH.md` says how to drop it when Servo gives embedders downloads or headers. *The
    lead's follow-up*: a header with a byte outside ASCII hid the attachment and its name, so
    `is_attachment` reads bytes and the runtime's `header_text` reads UTF-8 and otherwise
    Latin-1 (commit 45b0e85). *The loopback rule*: `page.save` fetches the committed address
    even on `localhost` or a private network (the user's own request for the page they are
    looking at; redirects stay on http and https); a page's own downloads in Servo are fetched
    only for its own origin or address, the core's throttle (one a second per tab, 8 at once)
    unchanged, and WPE's are WebKit's transfers. *Evidence*: on louise-pc on the merged tree
    (439b748 plus the lane) `engines.sh downloads` passed 62 of 62, Servo and WPE WebKit (run 6
    of the lane, from 12 failures in run 1; that run still held temporary diagnostics, which
    commit 6ab3ae6 removes), including `ctrl-s` of a page behind an HttpOnly cookie, a redirect,
    another site that is sent no cookie, a zip with no name, `<a download>`, a script's blob, a
    text file sent as an attachment, a `data:` page, a picture, a download in a frame, a second
    download while one runs, one that outlives its closed tab, `page.save` while loading, and
    `download.cancel` with three running, nothing left in the folder; core tests in
    `crates/sighurt-core/tests/actions.rs` (5 new, the harness gained a `servo` engine because
    `data:` routes only there) and runtime tests in `services.rs`. WPE's adapter test, which
    still expected `DownloadSource::Url`, now expects `Engine` (commit 83cce03). *Left for
    later*: CEF downloads and a Wasm guest's `download_url` can name any http or https address,
    loopback included, which `sig`'s own fetch gets without cookies and saves to the downloads
    folder (SECURITY.md says so; the candidate fix is a destination rule in the runtime's
    fetch); CEF has no cookie jar, so a login-protected page saved through CEF has no cookies;
    Ladybird and NetSurf hand over buffered bytes as `Data`; in Servo an attachment inside a
    frame is not saved (and, since the review of 1 December, not shown either: 179), an `<a download>` in a frame of another origin is a navigation of
    that frame, and an attachment or unknown content is asked of the server twice (a one-time
    link or a POST's answer cannot be saved that way, and the tab shows Servo's "Unknown content
    type" page for a moment); `page.save` refetches the address and is not a snapshot of the
    page as it is now. The clippy of `cookies.rs` and the Servo runtime, the adapters' library
    tests and `engines.sh links` were queued by the lane and not run by it; the rerun of
    `engines.sh downloads` after the follow-up is part of the final verification. Work: Claude
    Sonnet 5.5 (`page.save`, the merge of `r4-downloads`), Claude Opus 5.5 (`r4-dlfix`), Claude
    Fable 5.2 (the ruling, the follow-up, the merges); the engine transfers, cookies per hop and
    `download.cancel` of the first downloads lane were written before and the sources do not
    record that lane's model.

174. **Copy and paste work with text and pictures: `page.paste`, a page's one picture, and
    `page.hint image`** (1 December 2026, branches `r4-clip` and `r4-image`; README's "Copy and
    paste"). The user asked for copy and paste "to work with text and images". The lead's
    ruling: copy and paste are commands that work in every mode (`page.copy`, 171;
    `page.paste`), and copying a picture is a fetch whose destination is the clipboard.
    *`page.paste`* (`Command::PagePaste`, `EngineCommand::Paste`, capability `paste`; `ctrl-v`
    in NORMAL in the window, the terminal pastes by itself) stands in for the key press decision
    164's paste rule requires and for nothing else: `BrowserState::clock` records the latest
    time any event carried, and `page_paste` stamps the shown view's activation as a key
    delivered to that document would (`View::key_activated`), so the front tab, keyboard,
    focused window, 2 s, one-use and grant checks apply word for word, and with no event time at
    all it fails closed. Each adapter does what its own paste key does (Servo and WPE start
    `Service::Paste { files: true }`; CEF its text paste; the demo reports what it got; Wasm,
    Ladybird and NetSurf say they cannot). *A page's clipboard write* may now carry one
    `image/png` item beside its text and HTML, only when its bytes are a PNG (the signature and
    an IHDR chunk of length 13 with width and height of 1 to 2^31-1, a valid depth and colour
    type), at most `MAX_PASTE` (16 MiB), under the ordinary 5 s write activation rule
    (`permissions::page_write_items`, `is_png`); a second picture, a fake PNG, other image
    types, `text/uri-list` and file lists are dropped, so no page can plant file names. WPE
    passes WebKit's `image/png` item; Servo 0.7 has no `navigator.clipboard.write` (read in the
    pinned sources), so text only. A terminal frontend gives the picture to `wl-copy --type
    image/png` alone when a Wayland session is present (the picture replaces the clipboard: one
    type per run), else keeps the text and says the picture was not copied. *`page.hint image`*
    (`y i`, in `docs/rewrite/hints-2026-11-29.md` section 7): the finder reports
    `HintKind::Image` targets (visible `<img>` of at least 8 by 8 CSS px whose `currentSrc`,
    else `src`, is `http:`, `https:` or `data:`) after the other targets; `follow`, `tab` and
    `copy` never label them. A pick is `Effect::CopyPicture { view, document, url }` and uses no
    activation. The runtime (`Services::copy_picture`, at most 2 at once) fetches as a download
    does but into memory (the engine's cookies, no `Referer`, at most 16 MiB; a `data:` address
    is decoded locally), makes a PNG (a PNG passes through byte for byte; JPEG, GIF's first
    frame and WebP are decoded under `image::Limits` of 16384 pixels a side and 256 MiB and
    encoded again; anything else is "not a picture sig can copy"), writes one `image/png` item
    and says once what happened; if the document is gone, nothing is written. Text mode says it
    shows no pictures. `Cargo.lock` gains the edge from `sighurt-runtime` to `image 0.25.10`. At
    most `MAX_HINT_PICTURES` = 100 pictures are reported per answer, after the other targets;
    the lead changed the lane's first version, in which cutting pictures set `truncated` and
    made `f` say "Hints for the first N things you can click only" with every link labelled: now
    the finder takes the cap from the API, pictures left out do not make an answer `truncated`,
    and `page.hint image` says "Hints for the first N pictures only" when it got that many
    (commit 1c375bb). *Evidence*: the core's `page_paste_*` tests and
    `a_page_writes_one_png_to_the_clipboard_under_the_activation_rule`, the permission tests,
    the runtime's `wl-copy` tests with a fake program; on louise-pc `headless.sh clipboard` 5 of
    5 (a `wl-copy` PNG pasted as `image.png`, 73 bytes; a site's copy-image button puts the PNG
    on the clipboard byte for byte), `engines.sh paste` 35 passed, 0 failed in Servo and WPE
    (the lane's first run failed 2 checks that grepped a renamed log line), and for the picture
    lane `headless.sh hints main` 129 of 129 (`wl-paste --list-types` shows `image/png`, the
    clipboard holds the demo's 82-byte PNG byte for byte) and `engines.sh hints` 93 of 93, where
    in Servo and WPE a cookie-gated PNG arrives byte for byte (157 bytes) and a JPEG becomes a
    valid 48 by 32 PNG. *Left for later*: the picture's copy path is not exercised in the
    terminal's graphics mode end to end (text mode's notice is tested, and the `wl-copy` path
    has unit tests); CEF, Ladybird, NetSurf and Wasm were not run for `page.hint image`; the
    lane's `headless.sh clipboard` and `engines.sh paste` were not rerun after the hints merge
    (the lead's verification covers them); a site that refuses a request with no `Referer` gives
    "HTTP 403" and nothing is copied; the runtime's notices ignore the tab, so a picture's
    notice is global; `a_failing_wl_copy_is_a_line_for_the_status_strip` failed once under load
    and passed three times alone. Work: Claude Sonnet 5.5 (`r4-clip` and `r4-image`, each by
    itself), Claude Fable 5.2 (the rulings, the `1c375bb` fix, the merges).

175. **The prompt: one question the browser puts to the user, owned by the core** (29 November
    to 1 December 2026, branch `r4-ask`; `docs/rewrite/prompt-2026-11-29.md`, section 10 for
    what differs). Before, a page's `alert` was dropped, `confirm` and `prompt` answered cancel,
    `<select>` did not open in the window or in graphics mode, sign-ins were refused and
    permissions were refused with a notice. Now each is a question shown over the page: a page's
    `alert`, `confirm`, `prompt` and `beforeunload`, `<select>`, HTTP authentication and
    permission requests, and the browser's own `tab.pick` (`b`, a list of the tabs). It is
    answered with `prompt.accept`, `prompt.cancel`, `prompt.next` and `prompt.previous` (the
    command area `prompt` is reserved) and the chrome's edits and clicks by prompt id. *Who may
    ask*: only the front tab's document, with the page and the window having the keyboard and
    the tab not held; otherwise the question is answered `Cancelled` with a notice. *Limits*: at
    most 3 questions queued and at most 3 dialogs per 10 s per document (the loop guard). A
    permission starts on Refuse, and a way out remembers nothing. *Ways out*: every command but
    `prompt.*`, `input.mode` and `chrome.*` (a redraw is no way out: `chrome.refresh` is bound
    to Ctrl+L in the terminal's line table), a click in the page, another tab, a new document;
    losing the window's focus keeps the question. *The keyboard's three owners*: the line, the
    prompt and hint mode never have the keys at once. A question opens only while the page has
    the keyboard, which hint mode leaves where it is, so one can arrive during hint mode;
    opening it moves the keyboard to the chrome, which ends hint mode, `page.hint` and
    `tab.pick` end each other first, and nothing opens while the line has the keyboard
    (`crates/sighurt-core/tests/hints.rs`). *Where it is drawn*: in the window on a surface of
    its own, `prompt` (`MAX_SURFACES` 9: 7 chrome surfaces, the page, the prompt), above the
    hint overlay, in the standard and the line chrome; in the terminal over the page's bottom
    rows, drawn after the hint badges, in graphics and text mode, where a click in the page's
    text gives the page the keyboard, which is a way out. A question's starting text is
    selected, as in the window, so typing replaces a `prompt()`'s default. A password is a
    `Secret`, never in a snapshot or a log. Servo and WPE WebKit hold each engine object until
    it is answered once; CEF (which suppresses dialogs and cancels sign-ins), Ladybird and
    NetSurf do not ask through it. *Differences from the design*: the chrome's commands are no
    way out, the hint mode interplay above, text mode's click, the selected starting text, and
    sign-in is asked only for a view with a committed document (both adapters), so the first
    load of a new tab that wants a sign-in is refused; the title names the host the engine
    reports for the challenge, which can differ from the asking page's origin. The lane fixed
    two defects of its own in WPE: a double free on every `<select>`
    (`webkit_option_menu_get_item` returns the menu's own item, which is never freed) and an
    abort at shutdown (the inbox was dropped while borrowed, and a held menu's close signal
    borrows it again; the crash lane made the same fix). *Servo's sign-in* failed end to end in
    the lane's last run: the question opens and takes the password, but the server never saw the
    signed-in page. The lead found the cause: Servo commits a page the user signed in to with
    the credentials in its address, so the test page's `fetch()` of a relative address threw.
    The core now keeps every committed address, and the session's entries, without user name and
    password, one function for both (commit ec4ca0b, with a core test and a check in `engines.sh
    ask`); a user may type them too. *Evidence*: on louise-pc `headless.sh` ask 24 of 24,
    ask-line (the line chrome) 24 of 24, with main 29, hints 88 and labels 27 in the same run,
    192 passed and 0 failed; `ui/sighurt-ui/tests/headless.sh` 35 of 35; `engines.sh ask` 59
    passed and 1 failed, the failure being Servo's sign-in, before the commit above (WPE:
    confirm, prompt, select, the alert loop guard, a background question dismissed, basic
    authentication, beforeunload with Escape staying and Enter leaving, geolocation starting on
    Refuse and a refusal remembered; Servo the same but for sign-in); 8 pty tests in
    `tests/tui.rs` for both terminal modes; on the desktop 1350 tests of the listed crates
    passed and the golden images are unchanged. **The engine run that confirms Servo's sign-in
    after ec4ca0b belongs to the final verification and is not cited here**; until it is cited
    the README's sentence that sign-in in Servo is unproven stands. *Left for later*: Servo 0.7
    never calls `request_unload`, so "leave this page?" is not asked when leaving by the address
    line; the terminal with Servo or WPE was not run end to end; the first address of a new tab
    cannot ask for a sign-in; the WPE adapter's library tests stopped before the prompt part on
    the merged tree because the downloads assertion expected `DownloadSource::Url` (fixed in
    83cce03; their rerun is the verification's). Work: Claude Opus 5.5 (the lane), Claude Fable
    5.2 (the design, `ec4ca0b`, the merge).

176. **`sig --tab [ADDRESS...]` hands addresses to the running `sig`** (1 December 2026, branch
    `r4-tab`). The lead's design: the instance is the state directory, so the running `sig` is
    the one that holds `session.lock`; the flag is explicit and a bare `sig URL` is unchanged
    (it opens its own `sig`, as before). The lock holder binds `sig.sock` beside the lock
    (`Session::new`, a Unix socket, mode 0600, `SO_PEERCRED` checked on Linux, removed in
    `Session::shutdown` before the lock is released), so `--dump`, a second `sig` and Windows
    listen to nothing; a bind failure or a path over 108 bytes is one notice and no listener.
    The runtime owns it (`crates/sighurt-runtime/src/remote.rs`); the accept thread only queues
    and wakes the owner loop. The protocol carries addresses only, never a command: at most 16
    addresses of 8 KiB, an optional activation token, 64 KiB, 2 s per request, 4 connections at
    once, 16 requests pending. The core gets one event, `BrowserEvent::Opened { addresses }`,
    and opens a tab per address as `tab.new <address>` does, shows the first, holds page input
    as for any front-tab change the user did not choose, and says "Opened n address(es) from
    another program." (no address: one new tab, the home page with the address line focused).
    The client runs in `run` right after `parse_args` and before `Checked::new`, the
    supervisor's fork and any thread, within 3 s with a non-blocking connect; any failure, or
    `--engine`, starts a `sig` as without `--tab`; `--tab` with `--dump` or `--check-config` is
    an argument error, and on a system without Unix sockets it says it is not available. The
    client's socket uses neither `SOCK_NONBLOCK` nor `SOCK_CLOEXEC` (macOS has neither). The
    window asks the compositor for attention through `xdg_activation_v1` with the token the
    client brought (`XDG_ACTIVATION_TOKEN`, sent only if valid for the protocol;
    `Frontend::activate`, about 30 lines in `sighurt-wayland`); the terminal ignores it.
    `packaging/sig.desktop` has `Exec=sig --tab %U`; nothing installs it. *Evidence*: the core's
    3 `handed_over_*` tests; 14 tests of `remote.rs` (every bound, garbage, the mode, a stale
    file replaced, a regular file at the path left alone, the path too long, 17 addresses
    refused, a slow client timed out in about 2 s, a fifth connection closed, shutdown removing
    the file) with 3 seeded fuzz tests; 3 pty tests in `tests/tui.rs` (two addresses give two
    tabs and the notice, no address gives one more, a second `sig` does not take the socket, a
    `kill -9` leaves a stale file that the next `--tab` replaces); the whole pty suite 73
    passed; the browser, runtime and gui tests 214 passed; both cross-checks clean; on louise-pc
    `headless.sh tab` 10 of 10 (the first run 9 of 10: the test's tab number ignored the
    restored session's tabs) and `main` 29 of 29. *Left for later*: the compositor's raising of
    the window cannot be seen in a headless sway (the test passes a made-up token and shows only
    that `sig` is unharmed); macOS builds (cross-check) but skips the peer uid check, relies on
    the mode and the directory, and is not tested on a runner (PORTING.md says so); nothing
    installs the `.desktop` file; `--engine` with `--tab` skips the hand-over because only
    addresses cross the socket. The lane's README usage block had never been in step with
    `USAGE`; it now is. Work: Claude Sonnet 5.5 (the lane, by itself), Claude Fable 5.2 (the
    design).

177. **Performance: what was measured and decided** (29 November and 1 December 2026, branch
    `r4-perf`; `bench/results/R4-PERF.md`, "Results and what was decided"). Measured on
    louise-pc in a private gles2 sway on a private D-Bus session, release builds of one tree
    (`bench/r4/build.sh`; builds `base`, `je`, `thin`, each `light` and `full`), with
    `bench/r4/measure1.sh`. The other session's jobs ran on the machine during parts of both
    sets, and the harness flagged 6 of 52 latency runs "machine not quiet", so differences of a
    few per cent are at the edge of what the runs show. *Thin LTO is the release profile*
    (`[profile.release] lto = "thin"`, commit 56e1e7e). `thin-full` against `base-full`, two
    rounds with the builds alternating: 12 real sites, exec to `loaded`, median of 24 visits,
    805 ms to 737 ms on the first visit (thin over base 0.945 and 0.960 in the two rounds) and
    628 ms to 541 ms after a restart (0.972 and 0.926); the first Servo frame of those visits
    240 ms to 232 ms (0.871 and 0.901); CPU of Servo's busiest pages (`busy-fast`, `fast`,
    `css-animation`) 90.6, 65.3 and 14.5 % to 87.5, 63.3 and 14.1 %, 1 to 3 % less in each
    round; peak PSS 0 to 2 % more (4 % on `tab-churn`); input to screen, p50 and p95, no
    consistent difference; `sig`'s text 165.4 MB to 169.0 MB. The same build measured twice
    differed by 0.95 to 1.08 between the rounds, so the page-load gain (about 5 %) is small and
    probably real and the CPU gain consistent. The cost: the full build with thin LTO took 15
    min 7 s of cargo time under `tools/cargo`'s 9 G cap, so it fits the 15 GB machine the user's
    Nix build runs on (it was to be adopted only if it did), and nothing at run time; no run of
    the thin build crashed or hung (26 latency runs, 48 page loads). *jemalloc stays an opt-in
    feature* (`alloc-jemalloc`, commit 41de6cb, off; it turns on `servo-allocator/use-jemalloc`
    and adds tikv-jemallocator 0.6.1 to `Cargo.lock`). One run per workload: startup the same
    (first chrome frame 43.4 and 44.2 ms, first Servo frame 159.5 and 159.6 ms, medians of 4),
    peak PSS 3 to 28 MiB higher on short Servo sessions (idle 185 and 204 MiB, `busy-fast` 204
    and 232), lower only under the Wasm flood (277 and 150 MiB, with higher input latency
    there), CPU within noise; what jemalloc is for, fragmentation over days of use, was not
    measured. *A correction to decision 26*: it says `sig` "declares a global allocator (Servo's
    jemalloc is it)"; in Servo 0.7 `servo-allocator` holds the `#[global_allocator]` wherever it
    is linked and is jemalloc only with its `use-jemalloc` feature (off by default;
    `servo-allocator-0.7.0/lib.rs:10-12`), which `sig` never turned on, so that has been untrue
    since 0.7: the allocator is glibc's malloc. Decision 26's rule, that nothing in `sig`
    declares a second allocator, holds. *Servo's HTTP disk cache stays off*
    (`network_http_disk_cache`): it would save every restart's and cold revisit's fetches, but
    in 0.7 it is new code upstream ships off, a SQLite file without WAL, with `unwrap` on rows
    it reads back and on its temporary directory (`third_party/servo-net/disk_cache.rs`) and
    nothing that `site.forget` or `history.clear` could ask to drop a site's entries; a crash or
    a privacy hole for a few seconds per restart is the wrong trade, and it is a candidate again
    when Servo turns it on by default. *The embedder's hop for every request*
    (`load_web_resource`, one owner-loop turn) was not patched out: an estimate of 1 to 2 % of a
    page load at most, and it needs another change of the vendored servo-net. *Startup needs
    nothing*: the first chrome frame is on screen 31 to 34 ms after exec in the light build and
    43 ms in the full one, the first Servo page frame after 160 ms (medians of 4). *`tab.unload
    [n]`* (commit 1fff507, and a "loaded" line in the diagnostics): with `n` tab `n`, without
    every tab but the shown one; each live view of the tab becomes a record through the core's
    existing `evict`, so the core decides and the engines only close views; the document, its
    script state, form contents, scroll position and a page's own timers and connections are
    lost and the page loads again as it is, while the tab's place, its history entries, title,
    zoom and refused permissions are kept. It never unloads the shown tab, a tab with an engine
    switch in flight, one running a terminal program, one with a service request in flight or
    one holding element fullscreen (one notice names them); media playing in a background tab is
    not known to the core, so `tab.unload` stops it. An automatic `[tabs] unload-after` and a
    memory-pressure policy are proposed in the document and not built. *Not measured*: memory
    with 1, 10 and 50 tabs per engine (`bench/r4/mem-tabs.sh` was written and did not run), so
    what `tab.unload` saves is unknown; `-C target-cpu=x86-64-v3`; PGO; content blocking
    (research only). Work: Claude Opus 5.5 (the perf lane: the harness, the builds, the
    measurements), Claude Fable 5.2 (the decisions, the thin-LTO fit under the 9 G cap, the
    merge).

178. **The test scripts no longer hold the machine** (1 December 2026). Two incidents of that
    day taught it. First, the supervisor scenario of `headless.sh` waited without bound under
    louise-pc's lock: its first `kill -SEGV` killed nothing (Rust's runtime takes the first
    SIGSEGV that `kill` sends and only puts the default action back; the lead first read the
    delay as a core dump of 17 s, which it was not, 167), so the scenario was one browser behind
    its own signals, waited for a supervisor that had no reason to end, and held the machine's
    lock for 90 minutes until the lead ended it by SIGTERM to the test's supervisor. Second, a
    run of `headless.sh` that was cut off left `wtype -s 3600000` behind:
    the compositor was gone, the helper slept on, and it had inherited the lock from
    `tools/heavy`, so every job on louise-pc waited an hour (the ask lane's first run, killed by
    its own timeout; nothing was killed by hand). The rule: whatever a command leaves running
    holds `/tmp/gusahlg-heavy.lock`, and the kernel keeps a crashed process until its dump is
    written. So every scenario of `headless.sh` is ended after 30 minutes (`timeout 1800`,
    commit 8312e5d); the supervisor scenario turns core dumps off (`ulimit -c 0`), kills a
    browser with SIGSEGV sent twice (`segv`), waits 60 s for the next one and ends a supervisor
    that has not ended in 90 s, and the supervised runs of
    `tests/tui.rs` set `RLIMIT_CORE` 0; and each of the 27 `wtype -s` keyboards the scripts keep
    plugged in starts with `setpriv --pdeathsig TERM`, so it dies with its script however that
    ends (commit 8b34fc8; the scripts of `headless.sh`, `ui/sighurt-ui`, `engines.sh`,
    `faults.sh`, `soak.sh`, `stress.sh`, `sites.sh`, `coexist.sh`, `cef.sh` and
    `real-terminals.sh` use it). `tools/heavy`'s header says why, and CLAUDE.md's machine rules
    now hold the rule. Every wait in a test script is bounded. *Left for later*: the sources
    record no timing of the finished scripts' runs; the final verification is the first run of
    the whole set since. Work: Claude Fable 5.2 (the lead: both fixes and the rule).
179. **Sighurt 1.2.0** (2 December 2026; the user on 29 November: "do extensive research and testing
    and bughunting on this browser and make sure basic browser actions are available [...] The
    browser should be super stable and never crash as well, currently it has somtimes crashed under
    some circumstances [...] When everything is done you can commit and push as version 1.2.0"; on 1
    December: Ctrl+S to save a page, downloads, and copy and paste "with text and images"; on 2
    December: "finalize for 1.2.0 When you are done you can release it and push"). Since 1.1.0: the
    chrome's renderers hardened and measured beside Servo (160); the terminal pages' programs on
    macOS and the Wasm engine on Windows (161); the terminal's output read once and a start without
    FFmpeg's device and filter libraries (162); the crash hunt of round 3 (163); a paste that
    carries pictures and files, and a file field answered with `file.choose` (164, 165); the crash
    the user met, fixed in the vendored servo-script (166), and `sig` starting again with its tabs
    after any other (167); the experience in Rust with its questions, commands, a mode by address
    and labels (168 to 170); copy, scroll, a hard reload, paste-and-go and links for other programs
    (171); link hints (172); downloads and `page.save` on Ctrl+S (173); `page.paste` and pictures to
    the clipboard (174); one prompt for a page's dialogs, sign-ins and permissions, and `tab.pick`
    (175); `sig --tab` (176); thin LTO (177); test scripts that cannot hold a machine (178). *The
    outside review* (GPT-6 Astra, read-only, 1 December, two passes;
    `reviews-round-2026-11-29-astra.md` holds both with the rulings). The first pass, 14 findings in
    the supervisor, the servo-script patches, the socket, the picture copy and WPE's cookies: an
    attachment is not shown in a frame either (a page a site serves as an attachment so that it
    never runs there would have run in a frame; 583a3dc); the supervisor judges a quick crash by an
    alarm 10 s after the fork, ends at the third quick crash in a row, and starts no browser after
    `sig` was asked to end (37f6279); the socket's shutdown no longer depends on its path, `ok` is
    answered only once the owner loop took the request, and the client checks each address
    (b78a914); a picture is refused by the size in its header before any decoding, a PNG passes only
    if it decodes, and a decoder's panic is that picture's failure (696c5ea). The second pass, on
    those fixes, 5 findings and 2 suspicions (a055feb): a WebP's inner pictures are held to the
    container's size before anything is decoded (the decoder allocated 400 MiB for an inner header
    of 16383 x 16383 around a canvas of 4 x 4); a request the owner took is `ok` even when its
    connection's deadline passes at that instant; the wish to end is looked for behind the signal
    block the fork is made behind; an alarm that rang unseen no longer makes a browser that then ran
    for minutes count as quick; the wake pipe is close-on-exec from its creation. Not changed: the
    PNG encoder finishes before the 16 MiB bound refuses its output (bounded by the 32 megapixels).
    *Found by the final verification* (1 and 2 December), in the order met. (1) The window scenario
    of the supervisor sent one `kill -SEGV`, which kills no window `sig` (167, 178; it now sends
    two), and the lead had read its failures as a core dump of 17 s; that figure went into 167, 178,
    the recover document and the review's brief before the second run showed it wrong. They are
    corrected, and the alarm stands on the journal's figures instead: the installed `sig`'s cores
    took 4.7 to 10.8 s to write. (2) The WPE adapter's test still expected a download as
    `DownloadSource::Url` and a script's `mailto:` navigation to be dropped in the adapter, where
    since 171 and 173 WebKit transfers its own downloads and every such navigation goes to the core,
    which decides (83cce03, 62445c5). (3) A paste test's fake `wl-paste` failed once with "Text file
    busy" (a script written while another test's thread forks stays open for writing in that child
    until its exec); the helper now runs it once first (6f19a63). The same shape is in other tests'
    fake programs and has not failed there. (4) **The terminal title broke sixel pictures in tmux**,
    the user's own setup. The `OSC 2` that 171 added is the pane's title inside tmux, and tmux 3.8
    answers a changed pane title by sending the pane's stored sixels again, as many as 20: every tab
    switch, reload and navigation sent twenty pictures to the outer terminal, and Rio showed the
    page rows blank for a frame. `real-terminals.sh rio-tmux-sixel` on louise-pc: `still` failed in
    5 of 5 runs (3 to 8 of about 800 screenshots blank, with either of Rio's renderers) and tmux
    sent about 5 300 sixels where the binary kept from 18 November sent 634 and blanked none, same
    machine, same tmux; on the desktop 8 670 against 616, 550 with the title write switched off, and
    kitty graphics through tmux the same with and without it. So in a tmux pane whose pages are
    sixel pictures no title is written (`Tui::titled`, 27c8160; amends 171), and `still` also fails
    when tmux starts more than 6 sixels within 100 ms of its steps: `sig`'s own frames come at most
    30 a second, a replay comes at once (43 within 100 ms in the unfixed build; a first bound, 12
    sixels in all, counted the animation's frames and was wrong, 6b79771). A single blank screenshot
    under Rio's Vulkan renderer remains Rio's own (133): the binary of 18 November showed 1 of 676
    on 2 December, the fixed `sig` 0 of 668 on Rio's CPU renderer. (5) The 30-minute soak failed
    "RSS does not climb steadily" by 12 KiB. Its slope was falling (4.95, 3.40, 1.39 and 0.29 MiB an
    hour over its four quarters), which is a warm-up and not a leak, so the check was left as it is
    and the soak run for 60 minutes: it passes, 97.2 MiB after the third cycle and 97.9 MiB after
    the 79th, the last 14 cycles level. (6) The crash-loop test of `tests/tui.rs` killed its third
    browser the moment it was there, perhaps before the terminal frontend's handler was (the cause
    of (1) again): with every engine compiled in it once lived on. `segv` there sends the signal
    until the process is gone (6b79771). (7) GitHub's Ports workflow on the release commit: Windows
    passed and macOS failed 12 tests, none of which had run there before this round's first push.
    One failure was the product's. The `sig --tab` client set its read timeout before every read,
    and macOS sets nothing on a socket this side has shut for writing and the other has closed
    (EINVAL), so `send` failed after the running `sig` had answered `ok`, and a second `sig` would
    have started: the timeout is now set once while both directions are open, and a refusal before a
    later read is not minded; the path's limit is `sockaddr_un`'s (104 bytes there, not 108). The
    others were the tests': macOS's temporary directory is long enough that `sig.sock`'s path passed
    that limit, and the notice `sig` gives for it at every start hid the notices nine tests wait for
    (their directories are under `/tmp` there now); the check-config test did not link its
    directories as the others do; a session's terminal is revoked there when its leader exits, so
    the supervised tests cannot ask for its settings afterwards; and a listener that refuses may
    close while a test is still writing (5a6d53f). *The crash again*: on 1 December at 07:38 the
    user's installed 1.1.0 died a third time, by SIGSEGV on a Servo script thread at
    `JS::GetNonCCWObjectGlobal+0x3` (the registers in the core's notes; the core is truncated, so
    the callers are not read): the top frame of 166. *Evidence*, on 27c8160, this desktop (RTX 3070,
    Rio 0.5.28, tmux 3.8; louise-pc was off on the day; `verify-4-all.log` and the steps' logs in
    `/data/sig-builds/test-out/round-1129/verify/`), one run of everything, 2 December 06:09 to
    10:07: formatting; the four clippy lines of CLAUDE.md's list, clean; the guests; the workspace's
    tests 1 974 passed; the browser's, runtime's and window's 223; both cross-checks; the Servo and
    WPE adapters' library tests 114; the all-features tests 315 passed and 1 failed, which is (6);
    `headless.sh` 498 of 498; `engines.sh` 656 of 656 (18 scenarios, downloads in both engines,
    Servo's sign-in and the crash pages among them, which is the engine run 173 and 175 left to this
    decision); the WPE adapter's compositor test 1 and Servo's 2; `ui/sighurt-ui/tests/headless.sh`
    35 of 35; `faults.sh` 109 of 109; the Wayland host's suite 21; the Wasm adapter's 1; `soak.sh`
    over 60 minutes 1 175 of 1 175; `real-terminals.sh` 20 of 21, the one being `still` under the
    first bound of (4). After 6b79771, which changes two tests and no code of `sig`
    (`verify-4-after.log`): the four clippy lines clean; the browser's, runtime's and window's tests
    223; the all-features tests 316 of 316; `real-terminals.sh` 20 of 21 with `still` passing (0 of
    696 screenshots blank), the one being `rio-redraw`: Rio died at its fifth pane redraw on its
    Vulkan renderer, as 133 records of Rio 0.5.28; the same scenario on Rio's CPU renderer 7 of 7
    (`still` 0 of 762, the tab storm and 20 pane redraws lived through); and the binary without the
    fix fails the new `still` (11 sixels within 100 ms, 4 screenshots blank). After 5a6d53f
    (`verify-5-after.log`): the four clippy lines clean, the workspace's tests 1 974, the browser's,
    runtime's and window's 223, the all-features tests 316, and `headless.sh`'s `tab` and
    `supervisor` scenarios 23 of 23. GitHub's workflows on 5a6d53f: CI green (run 46865530525) and
    Ports green (46865530504: macOS 1 386 tests, Windows 1 275); the Servo workflow fails there
    building mozangle, as it has since 159. Before 27c8160, on louise-pc (RTX 4060) on 1 December:
    `headless.sh` 491 passed and 7 failed, all (1), and `engines.sh` 656 of 656 on 83cce03; on
    38f2341 the supervisor scenario 13 of 13, six engine scenarios 309 of 309, the all-features
    tests 315, and `real-terminals.sh` 20 of 21, which was (4). *Known and open*: a tab opened in
    the last second before a crash is not restored (the session is saved one second after a change;
    the review's finding 2); Servo saves an attachment by asking the server again, so a POST form's
    answer or a one-use link cannot be saved there; two timer defects of Servo 0.7 itself, neither a
    crash (a timer cancelled by another of the same due batch still runs once; a finished timeout
    keeps a map entry); Servo 0.7 has no find in page, no `navigator.clipboard.write` and no "leave
    this page?" from the address line; a sign-in is asked only in a tab that already shows a page; a
    page's own PNG clipboard write is checked by signature and size only, and a PNG that passes
    through is decoded only as far as its first frame; a Wasm guest's `api_download_url` and CEF's
    downloads make `sig` fetch any http(s) address, loopback included (older than this round); a
    supervisor stopped for ten seconds between two system calls can still take a crash within 70 s
    of the fork for a quick one; picture copy in a terminal's graphics mode and the prompt in a
    terminal with Servo or WPE WebKit were not run end to end; a tmux pane with sixel pictures has
    no title, and whether another tmux version redraws on a title as 3.8 does was not tried; the
    soak's memory still rose 0.7 MiB in its hour before it levelled, and a longer one was not run;
    what `tab.unload` saves was not measured; thin LTO was built on louise-pc under the 9 G cap and
    not yet by the user's Nix build; `packaging/sig.desktop` is installed by nothing; settings
    (colours, fonts, keywords, home) are still the file's and not the Rust experience's; Windows has
    no supervisor; the WebGL buffer guard is a guard, not a fix (166); `real-terminals.sh`'s
    `flicker` step sometimes finds that F2 did not switch the tab (seen with the November binary
    too). Work: Claude Fable 5.2 (the lead: designs and rulings, the crash evidence, integration,
    the supervisor's, the picture copy's and the title's fixes, the verification), Claude Opus 5.5
    (the crash, recover, experience, labels, actions, hints, perf, ask and downloads-fix lanes),
    Claude Sonnet 5.5 (`page.save`, the clip, image, tab and docs lanes, the audit, three parts of
    the actions lane), GPT-6 Astra (the customization review and the round's two review passes),
    Mellum 2.1 (one line in `supervise.rs`).
180. **Sighurt 1.2.1** (7 December 2026; the user on 5 December: "I want you personally to test to
    that the graphics are good and and glitchless and that everything is as performant as is
    possible. [...] in chatgpt there are some options or switches that you switch by dragging
    something by holding down left click and moving the mouse in some direction, this does not work
    currently [...] writing certain special tokens like @ on servo does not work properly
    sometimes", and: "I cannot play games like openfront.io or frontwars.io because I literally
    can't interact with the map by clicking on it"; the day before, to another session: "a newly
    added rendering issue on the GUI frontend that makes much of the website be completely dark
    until interacted with. It is not that way for all websites"). Every cause below was found on the
    real page or on a page built like it, in a private sway on louise-pc (RTX 4060) or, on the last
    day, on the desktop, and each fix was confirmed there, with the unfixed build beside it, before
    it was recorded.
    *What a hand does.* (1) **WPE WebKit lost every release.** The adapter gave WebKit the buttons
    held before a button event; WebKit takes `MouseEvent.buttons` from those bits
    (`WebEventFactoryWPE.cpp`), so every `mouseup` still showed its own button, which
    `PointerCaptureController::pointerEventForMouseEvent` reads as a chorded release: it sent
    `pointermove` in place of `pointerup`, and after a page's first press no `pointerdown` either.
    Mouse events and `click` were right, so menus worked and whatever listens to pointer events did
    not: openfront.io's map (`pointerdown` on an empty element over the canvas, `pointerup` on the
    window) took no click, and no slider that captures the pointer (Radix UI's) moved after the
    first press. The bits are now those held once the event has happened, as WebKit's own Wayland
    seat sends them. On openfront.io itself: with the build of 1 December three clicks on the map of
    a solo game did nothing; with the fix the same clicks chose the spawn and attacked, a drag
    panned and the wheel zoomed. frontwars.io is the same code; its menu was loaded, no game played.
    (2) **Servo typed nothing with AltGr or a lock key.** Servo 0.7 inserts a key's character only
    when the event has no modifier but Shift (`editing_action_from_keyboard_event`); sig reports
    AltGr, Caps Lock and Num Lock, as a page's `getModifierState` wants them, so "@", "{", "[" and
    "\" of a Swedish keyboard, and every letter while Caps Lock was on, were never inserted into a
    field or editable content (the address line and WPE WebKit were unaffected: "sometimes"). The
    vendored servo-script now inserts unless Control, Alt or the logo key is held. (3) **What Servo
    0.7 lacks for drags**: no `MouseEvent.movementX`/`movementY` (`undefined`: a drag that sums them
    moves by NaN), and a range input that is drawn and never moves. A second user script of the
    adapter, `compat.js`, gives pages both. ChatGPT's own draggable controls need an account and
    were not tried; its settings' switches toggle on a click in both engines.
    *The dark page had two causes, one in each engine.* (4) **Servo: stylo 0.22.0 forgot what an
    animation that fills forwards left behind.** It drops every finished animation from an element's
    set when the element is next restyled, so the end values held only until then.
    stardance.hackclub.com removes its loading screen with nothing else (`animation: app-loading-out
    200ms ease 300ms forwards`, `to { opacity: 0; visibility: hidden }`): in Servo the cover was
    gone at 1.2 s and back at 1.5 s, for good. stylo is now the fourth vendored crate
    (`third_party/stylo`), with upstream's own later fix, and the page shows and stays. (5) **WPE
    WebKit: black tiles when the GPU's memory is nearly full.** With a language model holding 7.6 of
    the RTX 4060's 8.2 GB (the user's desktop runs one on its RTX 3070), seven of eight real sites
    came up 94 to 99 % black with WebKit's GPU tiles, parts appearing as the page was scrolled; with
    tiles painted on the CPU none did. That is what the session of 4 December had set for NVIDIA
    cards (`WEBKIT_SKIA_ENABLE_CPU_RENDERING=1`), and it stays; its price was measured: the same
    frames (549 to 553 over 180 wheel notches), 16 ms from a frame's readiness to its presentation
    either way, and 8.8 s against 6.7 s of CPU in the web process (31 % more).
    `WEBKIT_SKIA_ENABLE_CPU_RENDERING=0` keeps GPU tiles.
    *Servo, found on those pages.* (6) **User scripts ran again for every document a page parsed.**
    Servo runs them whenever any `<head>` is put in a tree, in the window of that element's
    document, and a `DOMParser` or `createHTMLDocument` document has the page's window: sig's
    download script wrapped `dispatchEvent`, `HTMLElement.prototype.click` and `URL.createObjectURL`
    once more and added one more observer of the whole document each time, without bound, on every
    site that sanitizes HTML (four runs in openfront.io's first seconds; in 1.2.0 too). servo-script
    now runs them for the window's own document only, and both scripts refuse a second run. (7) **A
    script-made document in a srcdoc frame panicked the page's thread** ("about:srcdoc page should
    always have an about base URL"): an advertisement's frame did it on openfront.io half a minute
    into a game ("Servo crashed!"). Patched in servo-script.
    *Memory.* (8) **A closed view's memory went nowhere.** `sig` grew by about 75 MiB with every
    page visited in one tab (the same page ten times: 544 to 1 518 MiB), though the core keeps three
    views alive at most. Servo's memory report showed what is allocated level (467 and 449 MiB) and
    what glibc's allocator holds of the system growing. `sig` now calls `malloc_trim` a second after
    an engine reports a view closed (`sighurt_runtime::memory`): the same ten visits end at 1 042
    MiB, level from the fourth. `MALLOC_ARENA_MAX=2` did as well (1 069 MiB) at the price of Servo's
    threads sharing two arenas; a Servo session history of 2 documents changed nothing. (9)
    **WebKit's web processes outlived `sig`.** The ones WebKit keeps of pages a view left end "the
    normal way" on WPE (`AuxiliaryProcess::didClose` stops their run loop): one of bbc.com lived 43
    s after `sig` had exited, several more than 45 s with the GPU's memory full, their GPU contexts
    with them. When the last WPE page closes, at shutdown too, the runtime now ends every web
    process below it (`processes.rs`): after eight real sites in WPE WebKit on the release build, no
    process of the run was left 5 s after `sig` had exited, and four WebKit processes at most ran at
    once (`f1-wpe.log`, and again on the last release build, `f2-wpe.log`).
    *The changes of 4 December* (another session's, uncommitted, 38 files; kept as commit 27c9118
    and reviewed by Claude Opus 5.5 file by file against 1.2.0, with differential fuzzing of the two
    hand-written parsers): kept, with four corrections. `download-hook.js` is 1.2.0's again (the
    rewrite read live collections' lengths on every mutation batch, which in Servo walks the whole
    document); the CPU renderer's rounded-rectangle bands are taken only for a rectangle inside the
    surface (partly outside, their pixels differed by up to 62 levels); the session's fast float
    parser declines `1.e5`, `-.5` and `01.5`, which TOML does not allow; the Wasm rasterizer's band
    pool raises a band's panic in the caller again and survives a poisoned lock. Its fix of two
    timer defects of 179's list is confirmed by a page (`timers-cancel.html`). What its rewrites of
    hot paths bought, by the crates' own timing tests against 1.2.0 on the desktop (release, three
    runs each, the two trees alternating, the desktop not quiet; `timing-ab.log`): a 1280 x 696
    frame is encoded for kitty in 2.2 to 2.4 ms against 2.8 to 5.2 and as sixels in 0.81 to 0.86 ms
    against 1.1 to 2.3, the sizes equal (and the sixel bytes: below); the home page's chrome frame
    is rendered on the CPU in 0.27 ms in two runs and 0.39 in the third, against 0.36 in all three;
    a session of 100 tabs is parsed in 66 to 82 µs against 326 to 605 and written in 27 to 29 µs
    against 141 to 285. The benchmark of decision 94 (16 workloads, the release build of 1 December
    against this one, the two interleaved on louise-pc) stopped at run 110 of 160 when the machine
    went into use: with two to three rounds a side none of its 670 comparisons is more than noise.
    Its medians, for what two rounds say: the memory `sig` keeps after ten tabs were opened on an
    article and closed grew by 31 MiB against 51 (the trim of (8)); a Wasm page's present takes 17
    to 49 % less; in the flood workload a key reaches the screen in 0.8 ms against 46 at the median,
    with 424 wakeups a second against 308 at the same CPU (the rasterizer's band threads).
    *The Ports failure on 1.2.0's last commit* (macOS,
    `supervised_sig_guards_against_a_crash_loop_and_gives_up_at_the_third`: "the alternate screen
    was not left"). Two things were mended first and were not the cure: the terminal frontend
    installed its signal handlers after the probe, so a `sig` that crashed while it waited for the
    terminal's answer had none yet (they are installed first now), and the test's helper took a
    terminal that was already gone for a failure of its own. The workflow failed the same way on
    3a909f5, and its log shows the leave sequences of the first two crashes reaching the terminal
    and the third's not. After a crash the supervisor puts the terminal back; after the third it
    ends at once, the last to hold the terminal, and on macOS what a terminal has not yet taken when
    its last holder goes is thrown away. The supervisor now waits, at most half a second, until the
    terminal has taken what it wrote (`TIOCOUTQ`). On 55288a5 the macOS job is green (run
    47793476451, 1 390 tests): one run, of a test that had failed on three of the four commits
    before it. The Windows job of that run failed a time bound of the Wasm engine's tests
    (`a_frame_of_text_does_bounded_work`: 2.26 s where 2 s were allowed; 58 ms on the desktop with
    1.2.0's code and with this tree alike, and within the bound on Windows one commit earlier): the
    bound is 8 s now, and all 4 000 lines would still take minutes. A paste test's fake `wl-paste`
    had the race of 179 (3) in a second helper: three different tests failed that way on 5 December;
    none in 40 runs since.
    *Servo's adopted stylesheets are on.* `dom_adoptedstylesheet_enabled` was left off since Servo
    0.5, where it panicked layout on microsoft.com, and 0.7 was never tried with it. Pages built of
    web components style themselves with it: without it archive.org is blank under its header, and
    github.com's home page script stops at its first line. The 40-site corpus of decision 94 in
    Servo, 6 December: without it 40 OK; with it 39 OK and linkedin "partial" for one logged error
    of a worker (it draws 46 % of its area against 18 %), archive.org drawn (57 % against 9 %), no
    crash and no timeout in either, microsoft.com among them. It is on in the adapter's baseline; a
    preference turns it off. The page that checks it (`adopted.html`) found a defect at once: Servo
    0.7 inserted an adopted sheet before the document's last sheet, so a page's last `<style>` won
    over what the page adopted (`adopted=lost:first:10px/77px`, WebKit `ok`); it is appended now, as
    on upstream's main branch (servo-script), and the page passes in both engines.
    *What the stylo fix cost, and its remedy.* Servo marks every node that has an animation set for
    a restyle whenever the animation timeline advances; with finished animations kept, 400 elements
    an animation had faded in beside one spinner made `sig` use 27.6 to 28.0 % of a core against 8.6
    to 9.0 % with the same elements simply shown. The vendored servo-script now marks a set only
    while one of its animations or transitions is pending or running, and once more in the update in
    which one changes state (its event is still pending when the nodes are marked): 10.2 to 10.7 %,
    the two release builds alternating, three runs each (`m12-anim-ab.log`). Upstream's main branch
    still marks every set. `ends.html` in the `style` scenario holds what the last restyle is for.
    *ChatGPT in a serif face.* (10) **Servo looked a font up by its very name only.** A Linux system
    rarely has Arial or Helvetica; its fontconfig says what stands in for them, and Firefox,
    Chromium and WebKit take that. Servo 0.7 went on to the next family, which is harmless while a
    generic family follows; chatgpt.com's root font list has none (`"system-ui"` and `"sans-serif"`
    are in quotes there, so they are names), and its headings, buttons and input were set in Servo's
    last-resort DejaVu Serif, in 1.2.0 too. servo-fonts is the fifth vendored crate: a `font-family`
    name that is not installed is looked up as the first installed family fontconfig substitutes for
    it ahead of its defaults (Firefox's method; on the user's machines Arial is Liberation Sans,
    Helvetica TeX Gyre Heros, "system-ui" Noto Sans CJK KR, what WebKit shows there); a `local()`
    source stays exact. On chatgpt.com the build without it shows the serif face and the build with
    it the face and layout of WPE WebKit (screenshots of both, louise-pc); `fonts.html` in the
    `style` scenario holds it.
    *A key that did nothing after a field.* (11) **Servo's adapter passed on a text field of the
    page that was left.** The whole verification of 6 December failed three checks of `engines.sh`'s
    `hints` scenario, in Servo only: after a field had been focused by its label and typed into and
    the page opened again from the address line, `f` showed no labels (5 of 13 runs). The keys
    arrived (the compositor's protocol log, the counters); a build with three log lines showed that
    no hint request reached the adapter for the new document. Servo reports a focused field from the
    document's script thread and a commit from the constellation: the old page's field, focused
    again as the address line gave the keyboard back, was reported after the new page's commit,
    Servo never withdraws it, and the core took the new page for one with a field focused, where `f`
    is no command. The adapter now drops a field whose pipeline is that of the document just left,
    for two seconds after the commit (a bound, because the navigator may take a history change for a
    new document while the page stays). The scenario, which now tries the sequence four times in
    each engine, passed eight times of eight (117 checks; two runs on louise-pc, six on the
    desktop), and the adapter's log shows the late report dropped 12 times in those 32 tries. The
    adapter's code is 1.2.0's; whether 1.2.0 showed it as often was not measured (no build of it was
    left).
    *The terminal in Rio.* The same verification failed one check of `real-terminals.sh`
    (`rio-tmux-sixel still`: one screenshot of 791 without the page, as the find field closed and a
    new sixel frame came). Held against 1.2.0 on the desktop on 7 December, a terminal `sig` with
    the demo engine built from each tree, the checks eight times each, the two alternating:
    screenshots without the page in 1 run of 8 with 1.2.0 (4 of them) and in 4 of 8 with this tree
    (2, 4, 8, and 121 in a run in which Rio died); Rio itself died in 1 and in 3 runs
    (`ERROR_DEVICE_LOST` in its Vulkan renderer), and "F2 did not switch to tab 2" (179's) came once
    with each. The kernel logged NVIDIA Xid 13 graphics exceptions (MMU faults) for the test's Rio
    in every one of those runs, with either build, none for the user's own Rio windows and none in
    the week before. The sixel encoder's bytes are 1.2.0's (600 generated frames, 27 MiB of output,
    one hash from both trees; the test was not kept), and the terminal frontend's only other change
    is the order of two calls at its start. So it is Rio 0.5.28's renderer losing its device and
    drawing empty frames under the test's sixel load, as 133 and 153 found it (Xid 109 then), and
    not this release; whether this tree provokes it more often (4 runs of 8 against 1) is not
    settled by sixteen runs.
    *Evidence.* On louise-pc (RTX 4060), 6 December, the tree before (11): clippy of the Servo and
    WPE adapters, of `sig` and the experiments, and of `sig` with every feature; the adapters' 118
    unit tests; 318 tests of `sig`, the runtime and the window with every feature; `headless.sh`,
    498 checks; the WPE and the Servo adapter's compositor tests; `ui-headless`, 35; `faults.sh`,
    109; the Wayland host's 21 tests and the Wasm adapter's; a 31-minute soak, 589 checks;
    `engines.sh`, 734 of 737 (the three of (11)); `real-terminals.sh`, 20 of 21 (above); eight real
    sites in each engine on the release build, all loaded. On the desktop (RTX 3070), 7 December, the tree with (11): `engines.sh`, 761 of 761; the Servo adapter's lints and its 82 unit tests;
    `real-terminals.sh`, 20 of 22 (Rio died in the redraw storm, and F2 did not switch). Without
    Servo, on the desktop, before (11), which touches none of it: fmt, clippy of the workspace and
    of the set, 1 982, 225 and 99 tests, both cross checks; after the supervisor's change, the
    terminal-only `sig`'s 99 tests and `headless.sh`'s `supervisor` scenario, 13 of 13. GitHub's
    workflows on 55288a5: CI green (run 47793476366); Ports as above (macOS 1 390 tests, Windows 1
    279 and the time bound); the Servo workflow fails there building mozangle, as since 159.
    *Known and open.* In Servo 0.7: no CSS masks (icons drawn as solid squares on Wikipedia and
    crates.io); WebGL2 without `texSubImage3D` (openfront.io draws no territories there: play it in
    WPE WebKit, `[routing.wpe] hosts = ["openfront.io", "frontwars.io"]`); openfront.io's SOLO
    dialog does not scroll; ChatGPT's switches show no track; github.com's home page keeps its first
    screen blank; stardance.hackclub.com's bar of hours is laid out wrongly. stardance.hackclub.com
    once did not load in Servo on the release build (no commit in 30 s, nothing logged) and loaded
    in the next pass: not explained. Rio 0.5.28 (above). The benchmark has two to three rounds a
    side where four were meant. louise-pc's owner uses it too: `tools/heavy` now takes Roblox for a
    game there. Work: Claude Fable 5.2 (the lead: every diagnosis and fix but the four below, the
    tests, the graphics and performance runs), Claude Opus 5.5 (the review of the changes of 4
    December), Claude Sonnet 5.5 (its four corrections).
