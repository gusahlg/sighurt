# Sighurt's patch of servo-script 0.7.0

This directory is the crates.io source of servo-script 0.7.0 (the version in `Cargo.lock`),
with its MPL-2.0 notices. The workspace uses it through `[patch.crates-io]`.

The patch has four parts.

## WebGL buffer bookkeeping (`dom/webgl/webglbuffer.rs`)

Loading github.com in Servo panicked the
script thread there (`assertion failed: self.is_deleted()`, then `refcount underflowed`, then
a panic across the mozjs FFI boundary, which aborts the process). The buffer's attached
counter (VAO attribute and element-array references) can get out of balance on some WebGL
call sequences, and the code asserted instead of tolerating it.

- `DroppableWebGLBuffer::delete` returns when the buffer is not deleted instead of asserting.
- `increment_attached_counter` and `decrement_attached_counter` saturate instead of panicking.

This is a guard, not a fix of the imbalance. What it was shown to do: the assertions and the
panic no longer happen on github.com, so the script thread survives. What was not shown: that
the buffer's ownership is right afterwards, or that what goes wrong is bounded (a buffer leaked
or deleted early, or something else). The call sequence that unbalances the counter has not been
found or reproduced in isolation.

## Input-driven rendering updates (`event_loop/script_thread.rs`)

The script thread processes pending input events (wheel, keys, pointer) only inside "update the
rendering", and `maybe_schedule_rendering_opportunity_after_ipc_message` schedules that at most
every 20 ms (upstream's comment asks whether the delay should be reduced). Every input-driven
frame (scrolling, typing) was capped at 50 frames/s whatever the display's rate: continuous
wheel scrolling ran at 49.6 frames/s with a 20.1 ms median frame interval in a 60 Hz headless
sway (research note `window_frontend_and_engines_latency.md`, 6 Nov 2026).

- While a fully active document has a pending input event other than a mouse move (a key, a
  wheel, a button; `DocumentEventHandler::has_pending_input_besides_mouse_moves`, added in
  `dom/document/document_event_handler.rs`), the update is scheduled `INPUT_RENDERING_DELAY`
  (4 ms) after the last one, or at once if that has passed, and a timer already scheduled later
  (the 20 ms one) is cancelled first.
- Otherwise, mouse moves alone included, the 20 ms and 30 ms delays are upstream's. With mouse
  moves too, a pointer moving over an animated page cost 35 % of a core instead of 29 % at the
  same 56 frames/s (the `css-animation` workload, 3 rounds): updates every 4 ms that no display
  shows.

Servo coalesces pending wheel events, so a wheel flood makes at most one update per 4 ms. The
host paces painting by frame callbacks, so faster updates show up only as far as the display
allows.

## Timer callbacks kept reachable while timers fire (`event_loop/timers.rs`, `dom/globalscope/globalscope.rs`)

sig died with SIGSEGV on a Servo script thread in `JS::GetNonCCWObjectGlobal`, called from
`GlobalScope::from_object` in `script_bindings::callback::call_setup` for a timer's function
(`OneshotTimers::fire_timer`): twice on the user's machine (22 Nov 2026 with sig 1.0.0, 28 Nov
with 1.1.0, systemd-coredump stack traces in the round's crash directory). Upstream issue
servo/servo#48538, the same stack. Servo 0.7 includes servo/servo#48315 ("Stop rooting
TracedCallback"): a stored callback is kept alive only by being traced. `fire_timer` moves every
timer that is due into a local `Vec`, which nothing traces, and runs them one after the other.
While the first runs JavaScript, a garbage collection frees the functions of the others that
nothing but their timer held (an anonymous `setTimeout(() => …, 0)`); calling the next one
then reads the realm of a freed object. A page that schedules timers together and allocates in
the first one is enough.

The fix is upstream's servo/servo#48548 (commit 3ae0049380, "script: Ensure pending timer
callbacks are always reachable from GC roots", 3 Oct 2026, after 0.7's branch), ported as it
is: a timer taken out of the list is rooted (`OneshotTimer::root`: its function a
`RootedCallback`, its arguments a `RootedTraceableBox`) for as long as it is out, through its
call and an interval's rescheduling, and the JS timers are split from the others
(`OneshotTimerOrJsCallback`, `GlobalScope::schedule_js_callback`). The one hunk that did not
apply is the collection loop, because 0.7 lacks the earlier #48558 (which only preallocates
that `Vec`); it takes the rooted timer the same way. The regression pages are
`apps/sighurt-browser/tests/pages/timers-gc.html` (the shape of upstream's crashtest
`pending-timer-crash.html`, in rounds), `interval-gc.html` and `foreign-callbacks.html`, run by
`apps/sighurt-browser/tests/engines.sh OUT crash`.

## Attachments are not shown (`dom/servoparser/mod.rs`)

Servo 0.7 has no download API and ignores `Content-Disposition`: a top-level response sent as
an attachment of a type Servo shows (text, CSV, JSON, HTML, an image) was shown instead of
saved. The embedder has no way to see a response's headers before Servo commits it
(`WebViewDelegate::load_web_resource` sees requests only), so Sighurt's adapter
(`engines/sighurt-engine-servo/src/download.rs`) could save only what Servo can't show, which
Servo commits as its synthesized "Unknown content type" document.

- `ParserContext::process_response`: for a navigation whose response has
  `Content-Disposition: attachment` (the disposition type, case-insensitive, read as bytes so
  that a file name outside ASCII does not hide it: `is_attachment`), the response's content type
  is set to `application/octet-stream` before anything reads it. Servo then commits its
  "Unknown content type (application/octet-stream)." document. At the top level the adapter
  already turns that into a download of the address. In a frame nothing is saved (Servo 0.7
  runs the adapter's script in top-level documents only), and nothing is shown either: a site
  that serves what its users upload as attachments relies on that content not running in its
  origin, and a frame pointed at it would have run it (a review's finding, 1 December 2026).

This is the specification's "handle as a download" for an attachment (HTML's "navigate", the
response's `Content-Disposition`), expressed through the one path the adapter already has. It
can be dropped when a Servo version gives the embedder downloads (or the response's headers
before the commit): remove the hunk and `is_attachment` from `dom/servoparser/mod.rs`, and the
adapter's check keeps working for unknown content. The regression check is
`apps/sighurt-browser/tests/engines.sh OUT downloads` ("a text file sent as an attachment").

## Timer cancellation and `active_timers` cleanup (`event_loop/timers.rs`)

`invoke_js_timer` previously relied on proactive cancellation before timers were popped from
the due heap, so a timer cancelled via `clearTimeout` / `clearInterval` by an earlier callback
in the same due batch still fired once, and finished one-shot `setTimeout` entries remained in
`active_timers` for the lifetime of the global. `invoke_js_timer` now checks `active_timers`
before running the callback (removing `IsInterval::NonInterval` entries immediately and
skipping any timer no longer present).

Changing this crate rebuilds servo-script and everything above it.
