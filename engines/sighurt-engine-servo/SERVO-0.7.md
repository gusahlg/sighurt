# Servo 0.7 notes

This branch ports `sighurt-engine-servo` from Servo 0.5.0 / surfman 0.13.0 to Servo 0.7.0 /
surfman 0.14.0. The adapter's contract with `sighurt-api` is unchanged. STATUS decision 3
(pin Servo at 0.5) is superseded on this branch only; `docs/rewrite/STATUS.md` is not edited
here.

Sources checked: the published crates (servo 0.7.0, servo-paint-api, servo-config,
servo-constellation-traits, servo-embedder-traits, surfman 0.14.0) and Servo commit
`aac43a3f31a259f04a574f5ec4e959c943ad7cc7` for constellation and paint files that the crate
does not ship. Claims below that name a function were read there. Behaviour that only a run
can show is marked as not measured.

## What improved

- **Hidden is a WebView flag.** `WebView::hide` / `show` send `SetWebViewHidden`. The
  constellation stores it and throttles every pipeline of that WebView.
  `Pipeline::spawn` and history activation pass the flag on, so a new document inherits it.
  Servo 0.5's `set_throttled` applied only to the current document, which is why
  `View::keep_throttled` re-sent it on every history change.
- **System focus is per WebView.** `WebView::set_focused(bool)` sends
  `SetWebViewHasSystemFocus(id, focused)` and does not clear other WebViews. That matches
  the core, which already sends `SetFocus(false)` on the old view before `SetFocus(true)`
  on the new one. `WebView::focus` / `blur` and `notify_focus_changed` are gone.
- **AccessKit actions.** `Servo::forward_accessibility_action(ActionRequest)` exists. The
  adapter does not call it. The terminal frontend's accessibility work can, without an
  `sighurt-api` change, once a caller exists.
- **New preferences** the adapter does not set: `network_http_disk_cache`,
  `network_http_disk_cache_size`, `js_mem_gc_malloc_threshold_base_mb`,
  `js_mem_gc_urgent_threshold_mb`, `layout_flexbox_balance`, `perf_thread_boost_enabled`,
  `thread_pool_canvas_workers` (name from the 0.7 pref list; confirm before using), and
  `dom_webgpu_*`. `thread_pool_canvas_workers` is a `u64` (default 3 in the 0.7 pref
  list). Disk cache and the GC thresholds are the ones most likely to matter.
- **WebGL, WebCrypto and brotli compression streams are features.** 0.5 always compiled
  them. 0.7's default features are `bundled`, `clipboard`, `js_jit`, `multiprocess`. This
  workspace enables `webgl`, `webcrypto` and `brotli-compression-stream`. Without
  `webcrypto`, `Crypto.webidl` is skipped and `window.crypto` is missing. WebGPU stays off.
  `rsa` 0.10.0-rc.18 does not compile against the lock's `pkcs1` 0.8.0-rc.5 (`RsaPrivateKey`
  gained a lifetime in rc.4 and lost it in rc.5). The lock now pins `pkcs1` 0.8.0-rc.4, the
  version and checksum in Servo 0.7's published `Cargo.lock`. Nothing else changed version.
  That pin depends on the already-locked `spki` 0.8.1 (`^0.8.0-rc.4` accepts it). A second
  `spki` 0.8.0 does not resolve next to `ecdsa`'s locked 0.8.1.
- **Multiprocess compiles and stays off.** The feature is in Servo's defaults.
  `Opts.multiprocess` still defaults to `false`, and the adapter still passes
  `Opts { hard_fail: false, config_dir, ..default }`. Pages stay in this process.
- **Shutdown in `Drop` is the same shape.** `ServoInner::drop` sends `Exit`, sets
  `ShuttingDown`, and spins until the event loop stops. The profile is still written on
  that path.

## What got easier

- A hidden view can be hidden once the WebView exists. `NewWebView` and `SetWebViewHidden`
  share the constellation channel, so `hide` immediately after `WebViewBuilder::build`
  is processed after the WebView is created. Later documents inherit the flag, so
  `keep_throttled` no longer has to re-throttle each new document. It still calls `hide`
  because `hide` is a no-op when paint already recorded hidden, and because a hide sent
  before the constellation has the WebView is dropped (`set_webview_hidden` returns
  without recording it, while paint has already stored the flag and will not send again).
- Showing recreates the EGL window surface, resizes, then calls `WebView::show`. Hiding
  calls `WebView::hide` and then releases the EGL surface. Both are still required:
  `hide` does not free the Wayland window surface.
- Focus tracking matches the browser. The adapter records which view it focused and calls
  `set_focused(false)` on any WebView that should not have focus, including one just
  built: constellation `ConstellationWebView::new` sets `has_system_focus: true`, and the
  embedder `WebView` starts `focused: true`. `set_focused` sends nothing when the flag is
  already right. Pop-ups are hidden and unfocused after they are built.

## What broke, or stayed missing

- **No downloads.** Unknown content commits a synthesized document (`Unknown content type
  (<mime>).`, opaque origin: `window.origin` is `"null"`, but `location.origin` is still the
  URL's) and tells the embedder nothing, and reports no `LoadStatus::Started` for it when a link
  opened it; `Content-Disposition: attachment` is ignored; `<a download>` just follows the link.
  User scripts run in top-level documents only, not in frames. The adapter works around the
  first and the last with scripts (`src/download.rs`, `src/download-hook.js`); the second with a
  patch of the vendored servo-script that makes a top-level attachment unknown content
  (`third_party/servo-script/SIGHURT-PATCH.md`).
- `WebView::set_throttled`, `focus` and `blur` are gone. Call sites are `hide` / `show` and
  `set_focused`. `MouseButton::Left` / `Middle` / `Right` are `Primary` / `Auxiliary` /
  `Secondary` (`None` is a hidden extra variant). `keyboard-types` is still 0.8.
- **No navigation id.** `notify_history_changed` is still `(WebView, Vec<Url>, usize)`.
  `WebView::load` still returns nothing. The task's example of "which navigation committed"
  is not in the published embedder API. Attribution stays in `navigation.rs`.
- **`Started` is dropped while the WebView is already `Started`.** `WebView::set_load_status`
  returns without notifying when the status is unchanged. A new WebView starts `Started`, and
  a document navigated to before the previous one has reported `HeadParsed` or `Complete` is
  still `Started`, so the new document's `LoadStatus::Started` never reaches the embedder.
  Its `<body>` still reports `HeadParsed` (`HTMLBodyElement::bind_to_tree`). Servo sends
  that report on every top-level body bind, including a Turbo Drive body swap, so a second
  head alone is not a new document. A head is evidence of the new document only when a
  browser `Navigate` or `Reload` was issued after the last head or `Complete`; `Complete`
  clears `saw_head`. A head beside the history change while a browser `Navigate` is waiting
  with no `Started` is still that document. Holding the history change for one extra
  spin was not enough: that batch also queues a title or a frame, so the runtime spins again
  immediately, before the script has sent the head, and the commit was already reported. The
  history change is held for up to 100 ms for `Started` or `HeadParsed`, and `pump` returns
  `Pending` with that instant so the hold is not stuck until unrelated Servo activity. A head
  followed by another history change is left for that change. Holds for closed WebViews are
  dropped. Measured on louise after that hold
  (`sighurt-engine-servo/tests/headless.sh`, 2026-10-17): `after-204.html` committed as
  `NavigationId(13)` / `DocumentGeneration(8)`, `self.html` as `NavigationId(14)` /
  `DocumentGeneration(9)`, and `slow/own.html` as `NavigationId(16)` /
  `DocumentGeneration(10)`. `engine.rs`, `crash.rs` and `unavailable_context.rs` passed.
- **A load in flight is still dropped.** `Constellation::load_url` returns `None` with no
  embedder message when that browsing context is already in `pending_changes`. The queued
  navigation in `View::queued` stays. `AbortLoadUrl` still exists for 204/205.
- **No stop API.** `Stop` is still `window.stop()`, plus giving up on a load that has been
  quiet for `LOAD_WAIT`. Decision 80 stays unless a run shows otherwise.
- **Crash still leaks, and that is re-measured.** The same-process script thread is still
  the 0.5 design while `Opts.multiprocess` is false. `shutdown` still leaks Servo after a
  page crash rather than hang (decision 54). `tests/crash.rs` passed on louise
  (2026-10-17): `crash.html` committed as `NavigationId(3)` on `DocumentGeneration(3)`,
  the script panic became `ViewFailed`, and the reload committed as `NavigationId(4)`.
  The log says `Servo can't shut down after a crash; leaving it running`, and the
  constellation still logs `Did not successfully request EventLoop exit: Disconnected`.
  The test expects the leak. A green run is not a clean shutdown.
- **Workarounds kept without re-reading the 0.7 script or layout code:** history names for
  `pushState` / `replaceState` (the projection workaround in `navigation.rs`), reload
  reported as the page's own navigation, resize-while-hidden so a CSS animation does not
  keep the old layout, `layout_threads = 2` and `dom_sharedworker_enabled = false`.
  `adoptedStyleSheets`, left off the same way until 1.2.1, was tried on 6 December 2026: no
  panic in the 40-site corpus and ten more sites, archive.org rendered where it was blank,
  and it is on (decision 180). IntersectionObserver's blank-page bug was fixed
  upstream in servo/servo#47693 after 0.5. It stays on (decision 106): github.com
  freezes without it, and the one site that does more with it on, microsoft.com,
  presents more frames at the same CPU. A user's file can set
  `dom_intersection_observer_enabled = false` in `[engines.servo.preferences]`.

  Medians of 3 reps on louise-pc, 2026-10-22, `bench/compat` (`--post-settle 30`,
  Servo only). Results: `bench/compat/results/servo07-io-off-78f1359` and
  `servo07-io-on-78f1359`. All 18 runs in each set classified OK. Frames are `frame`
  lines in the 30 s after load plus the 3 s settle (the harness `post_frames` field
  is 0 on every run: its second diagnostics read returns the snapshot from the start
  of the window). CPU is the harness `post_cpu_s`.

  | Site | Off frames | Off CPU s | On frames | On CPU s |
  |---|---:|---:|---:|---:|
  | github-servo | 0 | 0.01 | 0 | 0.01 |
  | youtube | 0 | 0.34 | 0 | 0.34 |
  | reddit-rust | 3 | 0.38 | 0 | 0.35 |
  | bbc | 0 | 0.02 | 0 | 0.02 |
  | nytimes | 11 | 0.49 | 0 | 0.03 |
  | microsoft | 33 | 29.99 | 124 | 30.13 |

  With the observer on, microsoft.com presented for the whole window (124 frames,
  every rep, about 4 per second). With it off, the same page presented a short burst
  (33 frames, done within about 10 s) and then no further frames. CPU stayed one full
  core in both cases, so the loop shows up in frames. reddit-rust off rep 3 was an
  outlier (1678 frames, 22.67 s CPU); the median is the other shape.
- **Default user agent** is Firefox 153 and still contains `Servo/<version>`.
  `firefox_user_agent` still rewrites that token to `Gecko/20100101`.
- **Removed preferences** that 0.7 no longer has, because the features are always on:
  `dom_abort_controller_enabled`, `dom_clipboardevent_enabled`,
  `dom_mutation_observer_enabled`, `dom_uievent_which_enabled`,
  `layout_css_alpha_color_function_enabled`, `layout_css_attr_enabled`. The adapter did
  not set them.
- New `WebViewDelegate` methods have defaults, so the adapter compiles without them:
  `notify_input_event_handled`, `notify_media_session_event`,
  `notify_fullscreen_state_changed`, `request_unload`, `request_protocol_handler`,
  `notify_accessibility_tree_update`. The accessibility-tree callback is the other half of
  the AccessKit opportunity above. `notify_input_event_handled` could replace some of the
  adapter's own key-release bookkeeping later; it is not wired.
  `notify_fullscreen_state_changed` is wired (element fullscreen, `fullscreen: true`): it
  queues a note that becomes `FullscreenChanged` for the view's document, once per entry
  (Servo says `true` again when the page asks again), and `EngineCommand::ExitFullscreen` is
  `WebView::exit_fullscreen` (Servo's page leaves and says `false`). Servo refuses
  `requestFullscreen` without transient user activation itself (`dom/fullscreen/lib.rs`;
  `dom_fullscreen_test` only changes a log line) and says nothing when a fullscreen document
  goes, so the adapter reports `false` itself before a new document's commit, before a
  crash's `ViewFailed` and before `ViewClosed`. Servo only notifies: the page's element fills
  the view it has, and making the window fullscreen is the browser's. `tests/engine.rs`
  (`the_page_goes_fullscreen`) covers it.
- `EmbedderControl`, `PermissionFeature` and `ServoError` variants match 0.5, so the
  delegate's matches stay exhaustive. `RenderingContext` lost `native_context` (it had a
  default). The methods this adapter and the experiments implement are unchanged.
  surfman 0.14 still has `Connection::Alternate` and the context/surface calls
  `offscreen.rs` uses. `create_context_descriptor` no longer calls
  `set_environment_variables` (`third_party/surfman`, `SIGHURT-PATCH.md`); the offscreen
  path does not set `LIBGL_ALWAYS_SOFTWARE` or `DRI_PRIME`.
  `SoftwareRenderingContext::new(PhysicalSize)` still builds a software adapter through
  `Connection::new`. The offscreen path does not retry that adapter: it would use the same
  initialised EGL display. A hardware-context failure is returned as an error.
  A `UserContentManager` installs a user stylesheet so `dialog:modal` gets
  `z-index: 2147483647 !important`. `position: fixed` is left to the UA rule (repeating it
  loses to an author `position`). Servo does not generate a `::backdrop` box, so there is no
  backdrop rule and no box-shadow dim (unchecked against clicks). The manager is dropped
  before Servo in `shutdown`, because it holds a Servo clone.
- `Servo::new` starts `Net-TLS-prewarm` (`net::connector::prewarm_tls`, in 0.5 too), which
  seeds aws-lc's random generator for itself, and never joins it. A process that exits while
  it still runs (about 20 ms after the build idle, much longer on a loaded machine) is
  aborted: aws-lc-sys 0.45's exit destructor marks the generator shut down, the thread
  write-locks its new state against itself, `pthread_rwlock_rdlock` fails with `EDEADLK`
  and aws-lc calls `abort()`, which mozjs turns into `mozalloc_abort`'s SIGSEGV. `shutdown`
  waits (at most 5 s) until the threads that appeared during the build hold no prewarm thread
  and none not yet named (`src/prewarm.rs`); `tests/quit_at_launch.rs` shuts down at once.
- **What real pages showed on 5 December 2026** (round 5; louise-pc, a private sway,
  screenshots in `/data/sig-builds/test-out/round-1205/`), none of it the adapter's to mend:
  - CSS masks (`mask-image`) are not supported, so an icon drawn as a masked background is a
    solid square: Wikipedia's menu and section marks, crates.io's icons.
  - WebGL2 is partial: `texSubImage3D`, `copyTexSubImage3D` and the compressed 3D calls are
    commented out of 0.7's interface. openfront.io draws its terrain and never its territories
    (and reports `texSubImage3D is not a function`); the game takes its clicks all the same. It
    plays in WPE WebKit: `[routing.wpe] hosts = ["openfront.io", "frontwars.io"]`.
  - openfront.io's SOLO dialog, a tall dialog with a footer, does not scroll (wheel or keys):
    its start button is out of reach in a window less than about 1700 px tall.
  - ChatGPT's switches (checkboxes drawn by the page) show their knob and no track; a click
    still toggles them.
  - `sig`'s resident memory grew by about 80 MiB with every page visited in one tab (the same
    page ten times: 544 to 1 518 MiB), though the core keeps three views alive at most. Not a
    leak of Servo's: its memory report shows what is allocated level (467 and 449 MiB) while
    what glibc's allocator holds of the system grows. A session history of 2 documents
    (`session_history_max_length`, 20 by default) changes nothing; `sig` now asks glibc for
    its free pages back when a view has closed (`sighurt_runtime::memory`), and the same ten
    visits end at 1 042 MiB, level from the fourth.
  - Three defects found the same day are patched in vendored crates: user scripts ran again
    for every document a page parsed, and a document parsed by a script in a srcdoc frame
    panicked the page's thread (`third_party/servo-script/SIGHURT-PATCH.md`); and the style
    engine forgot the end state of an animation that fills forwards at the element's next
    restyle, so stardance.hackclub.com's loading screen, faded out that way, came back and
    stayed (`third_party/stylo/SIGHURT-PATCH.md`).
  - Two more on 6 December, both in servo-script's notes: every element that has an animation
    set was styled again at every animation tick, which with finished animations kept cost a
    fifth of a core for 400 such elements beside one spinner; and an adopted style sheet was
    inserted before the document's last sheet where it belongs after all of them (found by
    the page that checks the preference now on, `tests/pages/adopted.html`).
  - chatgpt.com was partly set in a serif face: Servo 0.7 looks a font up by its very name,
    a Linux system has stand-ins for Arial and Helvetica and not the fonts, and the page's
    font list ends in no generic family. Sighurt's servo-fonts asks fontconfig for the
    stand-in, as other browsers do (`third_party/servo-fonts/SIGHURT-PATCH.md`).
  - A text field of the page that was left could follow into the next. Servo reports a
    focused field as an input-method control from the document's script thread and a new
    document's commit from the constellation, and the two are not ordered: the field of the
    old page, focused again as the address line gives the keyboard back, was at times
    reported after the new page had committed, and Servo never withdraws it. The browser
    then took the new page for one with a field focused, and a key bound outside fields
    (`f` for the link hints) did nothing there: 5 of 13 runs of the `hints` scenario. The
    adapter drops a control whose pipeline is that of the document just left, for two
    seconds after the commit (`View::ime_left`, `LEFT_FIELD`).
  - github.com's home page keeps its first screen blank with adopted style sheets too (its
    script error is gone; fills that are `var()` in its SVG fall back to black). A
    repository's page renders well.

## What the page is helped with

Two gaps of Servo 0.7 are made up for in the page itself, by a user script (`src/compat.js`,
installed at document start beside the download hook; top-level documents only, which is where
Servo 0.7 runs user scripts):

- `MouseEvent.movementX` and `movementY` do not exist in 0.7. A drag that sums them moves by
  `NaN`, and openfront.io tells a hover only `if (event.movementX || event.movementY)`. The
  script defines them: the distance on the screen from the pointer's last move, 0 for an event
  that is no move.
- `<input type=range>` is drawn and never moves (0.7's `range_input_type.rs` handles no pointer
  event). The script sets it to where a press of the main button is, moves it with the drag
  (`input` events) and ends with a `change` event; a page that cancels the `mousedown` keeps
  the slider to itself.

Both go when a Servo that has them is adopted: `engines.sh OUT input` ("a move with the button
down says so", "the engine's own range input follows a drag") fails without them and tells.

Typing with AltGr or a lock key is a patch of the vendored servo-script, not a script: see
`third_party/servo-script/SIGHURT-PATCH.md`.

## Lockfile

`Cargo.lock` is seeded from Servo 0.7.0's published `Cargo.lock` (the file inside the
crates.io crate) merged with Sighurt's previous lock. Registry packages in Servo's lock
are taken from it, checksums included. Where both locks have the same crate at
semver-compatible versions, only Servo's version stays (accesskit 0.24.1 became 0.24.0).
Semver-incompatible copies both stay, so Sighurt's Wayland stack is not forced onto
Servo's older one: calloop 0.13 and 0.14, smithay-client-toolkit 0.19 and 0.20,
wayland-client 0.30 and 0.31, several nix releases, toml 0.8, 0.9 and 1, and
`servo_arc` 0.4.3 beside Servo's 0.5.0. Packages Servo does not use stay at Sighurt's
previous versions (wasmtime 36.0.16 among them). The published lock's root `servo`
package has no crates.io source, so it is omitted; cargo adds `servo` 0.7.0.

Bare dependency names that the merge made ambiguous were rewritten to `name version`
using the single version from the lock that package block was copied from. Thirteen
edges still named a version the merge had dropped, and their crate requirements accept
the version that remains, so they were retargeted: nine crates (`bytecheck_derive`,
`pest_generator`, `ptr_meta_derive`, `rkyv_derive`, `serde_repr`, `synstructure` 0.14,
`zbus_macros`, `zvariant_derive`, `zvariant_utils`; each `syn = "3"` or `"3.0"`) from
syn 3.0.6 to 3.0.4; `dtls`, `tungstenite` and `webrtc-srtp` (`sha1 = "0.10"`) from
sha1 0.10.7 to 0.10.6; `quinn-proto`'s wasm-only `getrandom = "0.4"` from 0.4.3 to
0.4.1. After that the lock parses with no ambiguous line and no dependency on a
missing package except the workspace's `servo` dependency, which cargo fills in.

`cargo fetch` on louise (Rust 1.98.1, via `tools/cargo`) reconciled the seed.
It added `servo` 0.7.0 and pruned 302 package versions the workspace does not
reach: WebGPU, WebXR, Bluetooth, GStreamer, winit, and crates only those
features used (including calloop 0.13 and smithay-client-toolkit 0.19).
Sighurt's own copies stay: calloop 0.14.4, smithay-client-toolkit 0.20.0,
wayland-client 0.30.2 beside 0.31.15, wasmtime 36.0.16. No package was
resolved to a version present in neither Servo's published lock nor
Sighurt's previous lock. Direct dependencies of `servo` 0.7.0 that this
feature set keeps (`webgl` plus Servo's defaults, multiprocess compiled
and off) match the published lock's versions. Two Windows-only edges
moved, which this Linux build does not compile: `arboard` 3.6.1's
`windows-sys` from 0.52.0 to 0.60.2, and `rustix` 0.38.44's `windows-sys`
from 0.52.0 to 0.59.0. Cargo also dropped version suffixes on dependency
lines that the prune left unambiguous, and dropped optional-feature edges
this resolve does not enable. Nothing was pinned back with `--precise`.

Coupled crates that were already at Servo's numbers and did not move: euclid 0.22,
dpi 0.1, gleam 0.15, glow 0.17, keyboard-types 0.8. surfman moved from 0.13.0 to 0.14.0.
stylo moved (0.20 to 0.22) as a Servo dependency, not a direct one.

## Experiments

`m0-coexist`, `m1-mixed`, `wpe-coexist` and `tui-servo` stay in the workspace.
`m1-mixed` and `tui-servo` got the same focus, hide and mouse-button renames.
`m0-coexist` uses `SoftwareRenderingContext` and needed no API edit.
`wpe-coexist` only links this crate. None were excluded.
