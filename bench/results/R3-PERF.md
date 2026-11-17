# The r3 perf lane: a baseline of 1.1.0 and what changed (17 November 2026)

**Machine:** louise-pc: AMD Ryzen 5 5500 (6 cores, 12 threads), 15 GB, RTX 4060 (NVIDIA
595.80), Linux 6.18.35, NixOS. tensor-ash, where the earlier sessions measured, was kept for light
work. **These numbers compare with each other only**, not with BASELINE.md, RENDER.md or the
speed round of 6 and 15 November (an i5-12400F and an RTX 3070).

**Builds:** release, with line tables for the workspace's own crates only and no debug info for
dependencies (`bench/r3/build.sh`; the code is the release profile's). `light`: `frontend-gui,
frontend-tui, engine-demo, engine-wasm, render-wgpu, render-vulkan`. `full`: the default
features (Servo, WPE WebKit 2.52.6, Wasm, both frontends, wgpu) plus `engine-demo` and
`render-vulkan`. Labels: **base** = 1.1.0 (b1da7e3); **m** = base with config-ext merged
(f0df1f8 and 6532d0f, the port lane); **new** = m + the output layer (H-TUI2); **new2** = new +
the tabs, FFmpeg and per-tab fixes; **new3** = new2 + the settle and compose changes; **lto** =
new3's light build with fat LTO and one codegen unit.

**Method:** every comparison ran its builds interleaved in one hold of the machine's heavy lock
(`bench/r3/round2.sh` to `round4.sh`), each run with fresh XDG directories. The machine was
shared with three other lanes, whose work sometimes ran outside the lock: bench/measure's quiet
gate found 10–12 busy cores before 18 of the 54 window baseline runs (`anomalies`), and two
holds' ignored timings of unchanged code differ by up to 60 % (the sixel encode 1 970 µs in one,
1 210 µs in another). Compare within a table, not across them. Raw data:
`/data/sig-builds/test-out/round-1117b/perf/` on tensor-ash (copied from
`~/sig-out/r3-perf/` on louise-pc).

## How each number was taken

| What | Harness | Workload |
|---|---|---|
| Terminal latency, cadence, CPU, wakeups, RSS, startup | `bench/r3/tui-lat.py` via `tui-run.sh` | `sig --tui` on a private pty, a fake terminal that answers the probe at once and reads everything; 160×45 cells of 10×20 px (a 1600×880 page); demo engine; `[tui]` defaults (fps 10, input-fps 30). `drag-iso`: one pointer-drag step on `demo://resize` every 700 ms (25), input → the last byte of the next image; `drag-stream`: a step every 16 ms for 6 s; `key-line`: a letter in the address line every 300 ms; `text-scroll`: Tab / Shift+Tab in text mode; `idle`: 10 s on `demo://pattern`; `anim`: `demo://animation` 6 s; `tmux-*`: inside a private tmux 3.6a (escape-time 0). Startup is exec → the probe's DA1 query (polled every 5 ms) and → the first image's last byte |
| The random-input flood | `bench/r3/tui-flood.py` | `random_input(0x5eed, 1 MiB)` of `tests/tui.rs` (ported), default keys, Wasm and demo engines, 100×30 cells; KiB/s per 64 KiB block and the tab count |
| Window latency, frame rate, CPU, idle, memory | `bench/r3/gui-run.sh` → `bench/measure` (the speed round's scripts) | headless sway 1280×800 gles2, private D-Bus, `[input] keymap = "bindings"`; workloads in `bench/r3/workloads.toml` |
| Window startup | `bench/startup/startup.sh` via `startup-all.sh` | exec → first chrome surface and → the page's first frame |
| Chrome renderers | `bench/render/chrome.sh` | cpu, wgpu, vulkan; idle, tab churn, hover |
| Memory over tab churn | `bench/memory/churn.sh` | 20 cycles, demo and raf-demo |
| Ignored timings | `bench/r3/micro.sh` | encode_cost (real frames 1280×696), output_cost, kitty timing, text-mode layout (20 000 nodes), chrome frame_cost, history (5 000 visits), runtime costs (experience, config, session), Wasm text_costs, GUI snapshot_cost |
| Profiles | `bench/r3/profile-tui.sh`, `profile-gui.sh` | `perf record -F 1999 --call-graph dwarf` |

## Baseline: 1.1.0

### The terminal (base, 5 runs, medians)

| Case | Input → image end p50 / p90 | Image interval p50 | Image transfer p50 | sig CPU | Wakeups/s | RSS |
|---|---|---|---|---|---|---|
| sixel drag-iso (123 KB images) | 6.4 / 6.7 ms | (700 ms, the input) | 3.3 ms | 0.9 % | 1.6 | 41 MiB |
| sixel drag-stream | 23.0 / 38.7 ms | 39.2 ms | 3.3 ms | 14.4 % | 129 | 41 MiB |
| kitty drag-iso (329 KB images) | 23.8 / 25.6 ms | | 16.8 ms | 3.3 % | 1.5 | 42 MiB |
| kitty drag-stream | 44.9 / 67.7 ms | 57.3 ms | 17.2 ms | 36.7 % | 81 | 42 MiB |
| tmux sixel drag-iso | 24.2 / 26.4 ms | | 1.0 ms (tmux's) | | | |
| tmux sixel drag-stream | 20.5 / 36.2 ms | 39.2 ms | 1.0 ms | (tmux 3.0 s CPU / 7 s) | | |
| sixel anim (8 KB images) | | 201 ms (fps 5) | 0.05 ms | 0.7 % | 10 | 41 MiB |
| address-line key → echo | 0.36 ms | | | 0.07 % | 3.3 | 41 MiB |
| text-mode Tab → output | 0.67 ms | | | 0.13 % | 3.5 | 41 MiB |
| idle (sixel or kitty) | | | | 0.00 % | 0.0 | 40–41 MiB |
| startup: exec → probe query | 31 ms | exec → first image 39–44 ms | | | | |
| `sig --dump demo://pattern` | 6.03 s wall (the 6 s `GRACE_THIN` for a page of few words, by design) | | | | | |

perf of the drag-stream cases: `plan_write` + `step` 54 % of sig's CPU (sixel) and 71 % (kitty);
sixel's encoder 25 %; kitty's encoder + zlib 19 %. That was H-TUI2.

### The window (base, 3 runs, medians)

| Workload | Active CPU | Frames/s | Input → frame p50/p95 | Input → pixels p50/p95 | Idle CPU | Idle wakeups/s | Idle RSS / PSS |
|---|---|---|---|---|---|---|---|
| Servo: continuous wheel (`fast`) | 61.7 % | 58.5 | 8.3 / 15.8 ms | | 0.0 % | 1.0 | 246 / 204 MiB |
| Servo: busy script page (`busy-fast`) | 91.2 % | 43.1 | 7.7 / 14.1 ms | | (page) | | 247 / 206 MiB |
| Servo: one notch every 250 ms (`scroll-px`) | 4.9 % | 4.0 | 14.1 / 19.1 ms | 34.3 / 62.7 ms | | | 244 MiB |
| Servo: typing above a long document | 9.7 % | 5.3 | 17.9 / 21.7 ms | 33.6 / 34.0 ms | | | 245 MiB |
| Servo: typing on a small page | 0.9 % | 5.3 | 1.5 / 4.8 ms | 16.8 / 18.5 ms | | | 188 MiB |
| Servo: idle static page | | | | | 0.00 % | 0.3 | 245 / 203 MiB |
| Servo: CSS animation | 14.9 % | 58.4 | | | | | 205 MiB |
| WPE WebKit: continuous wheel | 15.6 % | 59.4 | 6.8 / 15.6 ms | | | | 427 / 274 MiB |
| WPE WebKit: one notch every 250 ms | 5.3 % | 27.4 | 4.4 / 14.8 ms | 16.7 / 33.5 ms | | | 428 MiB |
| WPE WebKit: typing above a long document | 4.7 % | 24.1 | 13.6 / 15.6 ms | 33.4 / 66.5 ms | | | 428 MiB |
| WPE WebKit: idle static page | | | | | 0.00 % | 8.7 | 427 / 274 MiB |
| Demo: typing in the address line | 0.3 % | | | 16.9 / 19.6 ms | | | 43 MiB |
| Demo: idle | | | | | 0.00 % | 0.1 | 43 / 36 MiB |
| Wasm: raf-demo animation | 4.1 % | 59.4 | | | | 475 (animating) | 51 MiB |
| Wasm: gradient-demo (on_frame each frame) | 1.0 % | | | | 0.8 % | 293 | 49 MiB |
| Wasm: the flooding guest | 107 % | 4.0 | | 89.5 / 205 ms (chrome) | | | 411 MiB |
| Servo: tab churn (a tab a 2 s) | 4.4 % | | | | | | 208 → peak 276 MiB |
| Servo: eight tabs, one a second | 2.5 % | | | 34.0 / 54.8 ms | | | 343 MiB |

The input → frame and input → pixels columns are the speed round's measures (the next frame
after an input, and the first screenshot of the region that differs); input → pixels is causal
for typing, not for continuous scrolling.

### Startup of the window (base, 12 runs, medians)

| Case | Exec → first chrome | Exec → page's first frame |
|---|---|---|
| light, `demo://pattern` | 34.8 ms | 36.8 ms |
| light, with a 5 000-visit history | 35.0 ms | 37.0 ms |
| light, restoring 100 demo tabs | 56.5 ms (one hold; 37.3 ms in round 3's) | 59.5 ms |
| full (Servo started at launch), `demo://pattern` | 43.7 ms | 45.0 ms |
| full, a local article in Servo | 70.8 ms | 249.6 ms (round 3: 163.7 ms) |

`sig --version` takes 34 ms of CPU, 85 % of it in the dynamic loader (H-START3).

### The chrome's renderers (base, `chrome.sh`, 3 runs)

| Renderer | Idle CPU | Churn CPU | Hover CPU | RSS | Chrome surface render p50 / p95 | Page surface p50 / p95 | Status p50 / p95 |
|---|---|---|---|---|---|---|---|
| cpu | 0.00 % | 2.0 % | 4.1 % | 42 MiB | 0.163 / 0.207 ms | 2.468 / 3.376 ms | 0.048 / 0.062 ms |
| wgpu | 0.30 % | 1.9 % | 6.1 % | 202 MiB | 0.409 / 1.941 ms | 0.506 / 5.737 ms | 0.309 / 0.369 ms |
| vulkan | 0.20 % | 2.0 % | 5.7 % | 198 MiB | 0.470 / 3.328 ms | 2.419 / 8.177 ms | 0.176 / 1.244 ms |

### Memory over tab churn (base, `churn.sh`)

RSS after cycles 0, 1, 5, 10, 20: 42.4, 71.6, 72.1, 72.8, 72.9 MiB; SHM buffers 4 096 000
bytes after every cycle; glyph cache 181 glyphs. Levels off, as H-MEM1 found.

### Ignored timings (base hold; see the method's note on holds)

| Timing | Result |
|---|---|
| sixel encode, 1280×696 (example.com, gradients, synthetic) | 1 970, 2 228, 2 592 µs (another hold: 1 210, 1 240, 1 350) |
| kitty encode, same frames | 3 989, 5 339, 4 350 µs (another hold: 2 740, 3 650, 2 980) |
| output layer, 300 KB frame, 4 KiB writes (sixel / kitty) | 41–63 ms / 33–44 ms |
| text-mode layout, 20 000 nodes at 80 columns | 7.7–7.9 ms |
| chrome frame_cost, home page 1280×696 | scene 10.4 µs, render 338 µs |
| history: complete "h" over 5 000 visits | 200 µs; write 5 000 visits 8.0–8.5 ms; read and parse 18.1–18.3 ms |
| experience(); Config::parse defaults / a user file | 80 µs; 110 / 148 µs (another hold: 156; 232 / 313) |
| Session::parse of 100 / 1 000 tabs | 618 µs / 9.6 ms; to_text 325 µs / 4.5 ms |
| Wasm: a frame that uses up the paint budget | 17–20 ms |
| GUI snapshot with 50 long tabs | 113–121 µs |

## What changed

| Change | Commit | Before → after (same hold, interleaved) |
|---|---|---|
| The output layer reads each byte of a frame once (H-TUI2) | c5372ca | output_cost 41–63 ms → 47–49 µs; kitty drag-iso input → image end 23.8 → 8.5 ms; kitty drag-stream CPU 36.7 → 15.2 %, p50 45 → 24 ms, 110 → 148 images in 6 s; sixel drag-iso 6.4 → 3.7 ms; sixel drag-stream CPU 14.4 → 7.6 % |
| `tabs().nth` summarises one tab (H-TABS1) | 625b6f7 | the flood: 11.6 → 2.4 s for the megabyte; at 1 000 tabs 32 → 350 KiB/s |
| Per-input work independent of background tabs (H-TABS1) | aed1ca9 | the flood: 2.4 → 2.1 s; at 1 000 tabs 350 → 460–500 KiB/s; `settle_engines` (17 % of the profile) gone |
| The report finds a view's tab by id | 273c764 | a diagnostics report of 1 000 tabs made a million summaries (the flood asks for one every 64 KiB, so its dips at 800–960 tabs are partly the harness's) |
| FFmpeg without libavdevice and libavfilter (H-START3) | 5aa2143 | `sig --version` 46.4 → 23.9 ms; terminal exec → probe 31 → 21 ms, RSS −3.7 MiB; window first frame 36.7 → 31.2 ms (with history), Servo build on demo 44.8 → 40.0 ms |
| The compose table is parsed once per locale | 090709f | a keymap's compose table 1.7 ms → 0.23 µs after the first (`compose_cost`); sig's CPU per new virtual keyboard 1–2 → 0–1 ms (`keymaps.sh`, 20 keyboards, 3 runs, 10 ms resolution). The first keymap still parses it; the profiles' 5–8 % in xkbcommon was mostly the keymap's own compile, which is not cached |

### From 1.1.0 to the lane's last tree (the same harnesses, the holds named)

| What | 1.1.0 | Now | Where |
|---|---|---|---|
| kitty: input → whole image, isolated | 23.8 ms | 8.5 ms | round 2 (base / new), round 5 (final 8.5) |
| kitty: continuous drag, sig CPU / images in 6 s | 36.7 % / 110 | 15.0 % / 148 | round 2, round 5 |
| sixel: input → whole image, isolated | 6.4 ms | 3.7 ms | round 2 |
| sixel: continuous drag, sig CPU | 14.4 % | 7.6–8.6 % | rounds 2 and 5 |
| the terminal's start to its probe query | 31 ms | 21 ms | rounds 2 and 5 |
| the window's first page, demo engine | 36.8 ms (base hold) | 29.7–31.0 ms | baseline, rounds 3–5 |
| `sig --version` | 46.4 ms | 21.7 ms | rounds 3 and 5 |
| random input with 1 000 tabs open | 32 KiB/s | 460–500 KiB/s | rounds 2 and 4 |
| the whole random megabyte | 11.6 s | 2.1 s | rounds 2 and 4 |
| a new keyboard's compose table | 1.7 ms | 0.23 µs (after the first) | round 4 |

Nothing in the window's engine paths changed: Servo's and WPE WebKit's frame rates and latencies
above are 1.1.0's and stay so.

## Checks on the lane's last tree

Round 5 and 6 on louise-pc: `cargo fmt --all --check`; the two clippy lines without Servo of
CLAUDE.md's "Before a commit"; `cargo test` of the browser, runtime and window with the demo, Wasm,
line-chrome and wgpu features (123 tests, none failed in round 6); the workspace line without
Servo, every binary (`--no-fail-fast`): 1 536 passed, 1 failed, the session-ownership test's
race with the pty tests' forks, fixed in the test (28f7622); `apps/sighurt-browser/tests/headless.sh`
257 checks passed, none failed (the renderers scenario included). Round 7, after that fix: the
runtime's lib tests five times in full, 82 passed each time; both `tools/cross-check` lines
(aarch64-apple-darwin, x86_64-pc-windows-msvc) clean. The Servo lines were not run: no Servo or
WPE WebKit code changed.

## Not adopted

- **Capping a write's plan at 64 KiB** (the first form of H-TUI2): bounded the rescan but still
  read each byte up to 16 times at 4 KiB writes; replaced by keeping the plan, never measured
  on its own.
- **Fat LTO with one codegen unit** (H-LTO1; `build.sh lto light-lto`, the light build only):
  a 10.4-minute build on louise-pc (against about 1 minute incremental), binary 113 → 82 MB.
  5 runs interleaved against the same tree's ordinary release build: sixel `drag-stream` CPU
  8.6 → 7.1 % (ranges 8.57–8.71 and 7.00–7.28), kitty `drag-stream` 15.0 → 14.9 % and every
  latency, interval and startup inside the spread; `sig --version` 21.7 → 21.1 ms; the window's
  first page 30.8 → 29.5 ms (10 runs, ranges overlapping); RSS +0.6 MiB. Servo's build was not
  tried (its link under the 9 G cap is the risk). A measured gain of a few per cent on the
  terminal's encode path only: not adopted; the user's "an extra when everything else is done".
- **Another allocator** (H-ALLOC1): jemalloc lowers Servo's scrolling CPU 13 % and the flooding
  guest's memory 57 %, at +16 MiB idle; mimalloc costs 120–370 MiB more. A new dependency:
  proposal only.

## Not measured

Rio, kitty or any real terminal (the fake terminal accepts everything at once; tmux 3.6a, not the
user's 3.8); the user's desktop and a real display; 120 Hz; Servo or WPE pages in the terminal;
real sites; the Vulkan and wgpu renderers' changes (the render lane's); `sig` with CEF, Ladybird
or NetSurf; a session of many Servo tabs; PGO.
