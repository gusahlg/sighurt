# The r4 perf lane: research, a baseline of the round's tree, and what was measured (29 November and 1 December 2026)

## Results and what was decided (measured 29 November and 1 December 2026, louise-pc)

Machine: louise-pc (12 threads, 15 GB, RTX 4060), a private gles2 sway on a private D-Bus
session, release builds of one tree (`bench/r4/build.sh`: the release profile, line tables for
the workspace's crates). Builds: `base` (the profile as it was), `je` (`alloc-jemalloc`),
`thin` (`lto = "thin"`), each `light` (demo and Wasm engines) and `full` (Servo, WPE WebKit,
Wasm). Harness: `bench/r4/measure1.sh` (the r3 latency workloads, startup, page loads of
`bench/r4/heavy-pages.txt`). Raw output: `/data/sig-builds/test-out/round-1129/perf/m1` and
`m2` on the desktop (`m1/latency-table.txt`, `m2/summary.txt`), `~/sig-out/round-1129/perf`
on louise-pc. The other session's jobs ran on the machine during parts of both sets (the
harness flagged 6 of 52 latency runs "machine not quiet"), so differences of a few per cent
are at the edge of what these runs show.

**Thin LTO is the release profile now** (`[profile.release] lto = "thin"` in the workspace).
`thin-full` against `base-full`, two rounds, the builds alternating:

| | base | thin | |
|---|---|---|---|
| 12 real sites, first visit: exec to `loaded`, median of 24 | 805 ms | 737 ms | per page, thin/base: 0.945 and 0.960 in the two rounds |
| the same after a restart | 628 ms | 541 ms | 0.972 and 0.926 |
| first Servo frame of those visits, median | 240 ms | 232 ms | 0.871 and 0.901 |
| CPU of Servo's busy pages (`busy-fast`, `fast`, `css-animation`) | 90.6 %, 65.3 %, 14.5 % | 87.5 %, 63.3 %, 14.1 % | 1 to 3 % less in each round |
| peak PSS over the workloads | | | 0 to 2 % more (4 % on `tab-churn`) |
| input to screen, p50 and p95 | | | no consistent difference |
| `sig`'s text | 165.4 MB | 169.0 MB | +2 % |

The same build measured twice differed by 0.95 to 1.08 between the rounds, so the page-load
gain (about 5 %) is small and probably real, the CPU gain (1 to 3 %) consistent. Its cost: the
full build with thin LTO took 15 min 7 s of cargo time under `tools/cargo`'s 9 G cap (so it fits
a 15 GB machine); nothing at run time. No run of the thin build crashed or hung (26 latency
runs, 48 page loads). Servo's own production profile uses LTO.

**jemalloc stays an opt-in feature** (`alloc-jemalloc`, off). `je` against `base`, one run per
workload: startup the same (first chrome frame 43.4 and 44.2 ms, first Servo frame 159.5 and
159.6 ms, medians of 4), peak PSS 3 to 28 MiB higher on short Servo sessions (idle 185 and 204
MiB, `busy-fast` 204 and 232), lower only under the Wasm flood (277 and 150 MiB, with higher
input latency there), CPU within noise. What jemalloc is for, fragmentation over days of use,
was not measured.

**Servo's HTTP disk cache stays off.** `network_http_disk_cache` would save every restart's
and cold revisit's fetches, but in 0.7 it is new code that upstream ships off: a SQLite file
without WAL, `unwrap` on rows it reads back and on its temporary directory
(`third_party/servo-net/disk_cache.rs`), and nothing that `site.forget` or `history.clear`
could ask to drop a site's entries. A crash or a privacy hole for some seconds per restart is
the wrong trade; it is a candidate again when Servo turns it on by default.

**The embedder hop of every request** (`load_web_resource`, below) was not patched out: one
owner-loop turn per request is tens to hundreds of microseconds on an idle loop, an estimate of
1 to 2 % of a page load at most, and it needs another change of the vendored servo-net.

**Startup needs nothing**: the first chrome frame is on screen 31 to 34 ms after exec in the
light build and 43 ms in the full one, the first Servo page frame after 160 ms (medians of 4).

Not measured, though planned: memory with 1, 10 and 50 tabs per engine (`bench/r4/mem-tabs.sh`)
and with it `tab.unload`'s saving; `-C target-cpu=x86-64-v3`; PGO.

## Research: every candidate, with expected gain, risk and how it was (or would be) measured

Sources: the pinned Servo 0.7 sources (`~/.cargo/registry/src/*/servo-*-0.7.0`, the vendored
crates in `third_party/`), the WPE WebKit 2.52.6 headers of the prefix
(`~/.local/share/sighurt/deps/wpewebkit-2.52.6/include`), the adapters, and the web (dated
below). "Estimate" marks what nobody measured.

### The allocator

- **What `sig` uses today: the C library's malloc, everywhere.** Servo 0.7's `servo-allocator`
  holds the process's `#[global_allocator]` wherever it is linked
  (`servo-allocator-0.7.0/lib.rs:10-12`), and in 0.7 it is jemalloc only with its
  `use-jemalloc` feature (off by default; later upstream versions turned it around, with a
  `use-system-allocator` feature). `sig` never turned it on, so decision 26's "declares a global
  allocator (Servo's jemalloc is it)" has been untrue since 0.7: the allocator is glibc's.
- **The candidate: `alloc-jemalloc`** (this lane, commit 41de6cb, off by default): a feature on
  `sighurt-browser` that turns on `servo-allocator/use-jemalloc` and links servo-allocator in
  builds without Servo too, so one crate declares the allocator whatever is compiled in
  (nothing in `sig` declares a second one; decision 26's rule holds). tikv-jemalloc-sys builds
  jemalloc 5.3.0 with prefixed symbols (`_rjem_malloc`), so only Rust's heap moves: SpiderMonkey
  (mozjs calls the C library's malloc), WebKit's `dlopen`ed library, FFmpeg, fontconfig,
  Mesa and the NVIDIA driver keep glibc's malloc, and nothing frees through the other
  allocator (FreeType's allocations, which Servo routes through
  `servo_allocator::libc_compat`, go to jemalloc for both allocation and free). Prefixed
  symbols are also why `-Wl,--exclude-libs,ALL` changes nothing: jemalloc exports no `malloc`
  for WebKit to bind to. Cost: `Cargo.lock` gains tikv-jemallocator 0.6.1 and tikv-jemalloc-sys
  (lines only; Servo's own dependency versions unchanged); a C build of jemalloc (about 30 s).
  Upstream jemalloc was archived on 2 June 2025 and un-archived by Meta in March 2026
  (engineering.fb.com, 2 March 2026); servoshell has shipped `use-jemalloc` on Linux for years,
  so this is the trodden path for Servo. Round 3 measured jemalloc only by `LD_PRELOAD` (which
  also moves every C library, a different thing): −13 % CPU scrolling in Servo, +16 MiB idle.
- **mimalloc v3**: round 3 measured mimalloc (by preload) at 120–370 MiB more; not pursued.
- **glibc tunables** (`MALLOC_ARENA_MAX=2`, `glibc.malloc.trim_threshold`): no code; not
  measured here (estimate: lower RSS after tab churn, more lock contention in Servo's threads).

### The build profile

- The workspace has no `[profile.release]`: opt-level 3, thin-local LTO, 16 codegen units,
  unwinding. `panic = "abort"` is out (Servo catches page panics, decision 26).
- **Thin LTO** (`lto = "thin"`): cross-crate inlining over the whole graph, Servo's crates
  included (Cargo has no per-package LTO, so "LTO for the workspace's own crates only" does not
  exist; `-C linker-plugin-lto` is for mixing C++ bitcode and is no help). Published: the Rust
  Performance Book's "10–20 % or more" is for typical programs; rustc itself saw little.
  Measured here (above): it builds under the 9 G cap, and what it gains.
- **Fat LTO / codegen-units = 1**: round 3 measured fat LTO and one codegen unit on the light
  build only: a 10.4-minute build, 113 → 82 MB, a few per cent on the terminal's encoders and
  nothing else beyond noise. A fat-LTO link of Servo does not fit 9 G (round 3's estimate).
- **`-C target-cpu=x86-64-v3`** (AVX2, BMI2, FMA): both machines have it (Zen 3, Alder Lake);
  a binary built so dies with SIGILL on older CPUs, so it can only be a user's own choice.
  SpiderMonkey, WebKit and FFmpeg are built by their own build systems and ignore it.
- **PGO and BOLT**: published gains for large programs are 5–20 % (Android's rustc build: PGO
  +19.8 %, BOLT a further 6 %, December 2023; Firefox ships clang LTO + PGO). Needs an
  `llvm-profdata` matching rustc's LLVM, an instrumented build (a second Servo build), a
  training run of real pages and a third build; the profile goes stale with every change.
  Not measured in this round (cost: three Servo builds of about 15 minutes each and a training
  harness); a recipe for users is not worth it until a measured gain exists.
- **Linkers** (mold, lld): build time only, not run time. Not measured.

### Servo 0.7's preferences the adapter leaves at their defaults

The adapter (`engines/sighurt-engine-servo/src/runtime.rs:381-396`, `preferences()` at
2298-2345) sets `Opts { hard_fail: false, config_dir }` and, besides features, only
`dom_sharedworker_enabled = false` and `layout_threads = 2`. Defaults are
`servo-config-0.7.0/prefs.rs` (P).

| Preference | Default | Candidate | Expected gain (estimate) | Risk |
|---|---|---|---|---|
| `network_http_disk_cache` (P:577, `third_party/servo-net/disk_cache.rs:83-120`) | empty: **no HTTP disk cache at all** | a directory in the profile | every restart and cold revisit refetches everything today; a disk cache saves the bytes and most of the wait | page data persisted (privacy, as WebKit already does in `{profile}/cache`); new code path; refused with `temporary_storage` |
| `gfx_precache_shaders` (P:250) | false | true | no first-use shader-compile hitch | startup cost; Servo is started at launch |
| `thread_pool_webrender_workers_max` (P:596) | 4 | keep | | |
| `thread_pool_async_runtime_workers_max` (P:592) | 6 | 2–4 | threads, not speed | |
| `js_mem_gc_high_frequency_heap_growth_max` / `_high_limit_mb` (P:274-278) | 300 / 500 | lower | smaller JS heaps with many tabs | more GC CPU |
| `js_mem_gc_compacting_enabled`, `_per_zone_enabled` | false | | less fragmentation | untested in Servo; like incremental GC, treat as unsafe |
| `perf_thread_boost_enabled` (P:378) | true | an A/B only | | |
| `session_history_max_length` (P:587) | 20 | 5–10 | memory per tab with deep history | far back navigations reload |

Background tabs are already throttled: `SetVisibility(false)` calls `WebView::hide()`
(`view.rs:330, 410, 444`), which throttles the pipeline (timers to `js_timers_minimum_duration`,
1 s; no rAF, no animation; `servo-constellation-0.7.0/constellation.rs:5333-5346`,
`pipeline.rs:236`). Servo 0.7 has no memory-pressure API, no on-demand GC and no way to discard
a document while keeping the `WebView`: dropping the view is the only way to free a tab.

**A cost found on the way: every request Servo fetches waits for `sig`'s owner thread.**
`main_fetch` (`third_party/servo-net/fetch/methods.rs:541-546`) offers every request to the
embedder's `load_web_resource` by a message to the owner thread and awaits the answer
(`request_interceptor.rs:44-89`), whether or not the embedder intercepts anything: the adapter
implements no `load_web_resource`, so the default responder answers `DoNotIntercept` when the
owner loop next spins Servo. Each request of a page (the document and every subresource) so
costs one owner-loop turn before it reaches the network. Not measured; a vendored-servo-net
change (skip the hop when the embedder intercepts nothing, or check a host set there) is the
crash lane's directory this round. It is also exactly the hook content blocking would use.

### WPE WebKit 2.52's settings

The adapter sets `enable-media-stream`, `enable-fullscreen`, `user-agent`, the cache model
`DOCUMENT_BROWSER` (decision 84: WebKit's default `WEB_BROWSER` kept a closed page's web process
for up to 30 minutes), a persistent network session with its disk cache in `{profile}/cache`,
and unmaps a hidden tab's view (`runtime.rs:2244-2252`), which stops its painting and rAF.
`hardware-acceleration-policy` and the process-model API are gone in 2.52. Candidates:
`webkit_network_session_set_memory_pressure_settings` (robustness, not speed),
`WEBKIT_SKIA_{CPU,GPU}_PAINTING_THREADS` (environment, unmeasured), DNS prefetch from the
address line's completion (privacy cost). None is a clear speed lever; none was measured.

## Background tabs: unloading (design note, and `tab.unload`)

**What there was.** Restored tabs are records until first shown (`settle_engines`), and a tab
keeps at most `RETAINED_VIEWS` = 2 live views of its own history (`BrowserState::evict` turns the
farthest into a record). Nothing ever unloaded a whole background tab: a page opened once and
left in the background kept its engine view (Servo's pipeline and its script thread's heap, or a
WebKit web process) until the tab closed, under any memory pressure. Hidden views are only
throttled (Servo: `WebView::hide`, timers at 1 s, no rAF; WebKit: the view unmapped).

**The smallest honest version, implemented (this lane):** a command `tab.unload [n]`. With `n`,
tab `n`; without, every tab but the shown one. Each `Segment::View` of the tab becomes a
`Segment::Record` through the existing `evict`, so it is the core's policy and the engines only
close views; what a record is, how it is shown (`TabSummary::reloads`, which the chromes already
mark), saved (the session) and loaded again when shown (`activate`) is all existing, tested code.
*Lost*: the document, its script state, form contents, scroll position, a page's own timers and
connections; the page loads again as it is now. *Kept*: the tab's id and place, its history
entries (as URLs), title, zoom, refused permissions. *Never unloaded* (one notice names them):
the shown tab; a tab with an engine switch in flight; a tab whose page runs a terminal program
(`sig://terminal`, `sig://config`: it would end the user's shell or editor); a tab with a
service request in flight (a download, a paste, a file choice: closing the view cancels it); a
page holding element fullscreen. Media playing in a background tab is not known to the core,
so `tab.unload` stops it (the user asked for it by name).

**An automatic policy (proposed, not built).** `[tabs] unload-after = "30m"` (off by default):
the core keeps each tab's last-shown `Instant` (it has time already: `Instant` in permissions
and fullscreen) and, at each update, unloads background tabs older than the setting under the
same rules, plus a tab that plays media if the engine ever reports it. Waking up for it needs a
deadline from the core to the owner loop (`PumpStatus`-like: the earliest unload instant), so
nothing ticks; that new `Effect` is the only new mechanism. Under memory pressure (PSI
`/proc/pressure/memory` or cgroup `memory.events`, read by the runtime, which reports a
`BrowserEvent::MemoryPressure`), unload least-recently-shown first, one per event, as Firefox
does. Both are a decision: what is lost is the user's state, silently.

What `tab.unload` saves was not measured: `bench/r4/mem-tabs.sh` (1, 10 and 50 tabs per engine,
before and after) is written and did not run in this round.

## Content blocking as a performance feature (research only; no code)

**Evidence.** HTTP Archive's Web Almanac 2025 (third parties chapter): 90–92 % of pages use a
third party; the median page makes 83 third-party requests on desktop (129 on the top 1 000
sites), a quarter of them scripts. The 2019 chapter put third parties at about half of all
requests and 28 % of bytes. Ghostery's "Tracker Tax" (2018, the top 500 US sites, vendor data):
average load about 20 s, about 9 s with every tracker blocked. A host list blocks less than a
full EasyList engine (no path rules, no cosmetic filtering, no CNAME uncloaking), so expect the
lower half of those savings: on an ad-heavy news page, estimate 30–60 % fewer requests and
markedly less script CPU; on Wikipedia, docs.rs or GitHub, about nothing.

**A minimal engine-neutral design.**
- One host set, from a file the user names (`[content] block-hosts = "~/.config/sighurt/hosts"`,
  hosts-file or one-host-per-line syntax), off by default, read by the runtime at start and on
  reload (bounded: entries, bytes), parsed and validated in the core (lowercase ASCII/punycode,
  no IP literals unless listed as such, trailing dot stripped). No list is fetched by `sig`: who
  controls an auto-updated list controls which sites work (supply chain).
- Matching: the request URL's host or any parent domain is in the set (`ads.example.com` by
  `example.com`, never `notexample.com`); http and https only; never the top-level document of
  a tab (a typed address, a followed link: blocking those silently would be a browser that
  refuses to go where it is told), never `sig:`, `file:`, `data:`, `blob:`.
- Servo: `WebViewDelegate::load_web_resource` (`servo-0.7.0/webview_delegate.rs:1067`), on the
  owner thread; `load.intercept(response).cancel()` fails the request with `LoadCancelled`.
  `WebResourceRequest` has `destination` and `is_for_main_frame` but no top-level URL (iframes
  are documents too), so the adapter tracks its views' committed URLs. Better: since every
  request already makes this owner-thread round trip (above), a check of the host set inside
  the vendored servo-net, before the hop, would make blocked requests free and unblocked ones
  no slower than today.
- WPE WebKit: compile the same set to content-blocker JSON (`trigger.url-filter` per host or
  grouped, `load-type: ["third-party"]`, `resource-type` everything but `document`) with
  `WebKitUserContentFilterStore` (`webkit_user_content_filter_store_save`, async, compiled once
  into a directory in the profile, `_load` on later starts) and add it to every view's
  `WebKitUserContentManager` (`webkit_user_content_manager_add_filter`). Rule-count limits and
  compile cost of 100k rules are not documented for 2.52 and must be measured.
- Reporting: each engine reports a count per view (an `EngineEvent`, replaceable per view);
  the chrome may show it; diagnostics log counts, never URLs (CLAUDE.md).

**Traps.** Breakage (a CDN, login or payment host on a list; a per-site exception is then
needed, which is a second table); CNAME cloaking is invisible to host lists; a page sees a
network error and some handle it badly; anti-adblock walls; the list file is user data that
decides what loads, so it is configuration (validated, bounded, reported when invalid), not a
download; logging blocked URLs is browsing history. The CEF, Ladybird and NetSurf engines would
need their own hooks (CEF: `CefResourceRequestHandler`, a natural fit; the other two: none
known), so "engine-neutral" means the policy and the list, not one hook.
