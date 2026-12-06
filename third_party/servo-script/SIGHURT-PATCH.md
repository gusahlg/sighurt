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

## Characters typed with AltGr or a lock key (`dom/document/editing.rs`)

`editing_action_from_keyboard_event` inserted a key's character only when the event had no
modifier at all but Shift. Sighurt reports AltGr, Caps Lock and Num Lock to Servo, as a page's
`getModifierState` wants them, so nothing was typed into a text field or an editable element
with AltGr held ("@", "{", "[", "\\" and "$" on a Swedish keyboard) or while Caps Lock or Num
Lock was on (the user's report, 5 December 2026; servoshell never meets it, because winit tells
it neither AltGr nor the locks). The character is now inserted unless Control, Alt or the logo
key is held. The regression check is `apps/sighurt-browser/tests/engines.sh OUT input` ("a
character typed with AltGr held goes into an <input>").

## User scripts run once, in the window's own document (`dom/userscripts.rs`)

Servo 0.7 runs the embedder's user scripts whenever any `<head>` element is put in a tree, in
the window of that element's document. A document a page makes with `DOMParser` or
`document.implementation.createHTMLDocument` belongs to the page's window, so each such call
(an HTML sanitizer's on every message, a router's on every navigation) ran sig's user scripts
again in the page itself. On openfront.io they ran four times in the first seconds. The
download script (`sighurt-engine-servo`'s `download-hook.js`) wrapped
`URL.createObjectURL`, `HTMLElement.prototype.click` and `EventTarget.prototype.dispatchEvent`
again each time and added another observer of the whole document, without bound, and then
failed on its last line. The patch runs them only for a `<head>` of the window's own document;
the scripts themselves also refuse a second run in one window (a page can still put a second
`<head>` in its own document).

Regression check: `apps/sighurt-browser/tests/engines.sh OUT input` ("a page that parses
documents runs sig's page scripts once").

## A script-made document in a srcdoc frame (`dom/document/document.rs`)

`Document::fallback_base_url` took every document whose URL is `about:srcdoc` for an iframe
srcdoc document and expected its about base URL. A document that a script in such a frame
makes with `DOMParser` has that URL and no about base URL, so the first attribute its parser
resolved panicked the script thread ("about:srcdoc page should always have an about base URL"),
which is the thread of the page the frame is in when they share an origin: "Servo crashed!".
An advertisement's frame did it on openfront.io half a minute into a game. The patch returns
the about base URL when there is one and otherwise the document's URL, the specification's
last step.

Regression check: `apps/sighurt-browser/tests/engines.sh OUT crash` (`srcdoc-parser.html`).

## Only animations that still move are styled again at a tick (`dom/document/animation_manager.rs`)

`mark_animating_nodes_as_dirty` marked every node that has an animation set whenever the
animation timeline advanced. Upstream stylo 0.22.0 dropped a finished animation at the node's
next restyle, so such a set was soon gone; Sighurt's stylo keeps a finished animation that
fills forwards (`third_party/stylo/SIGHURT-PATCH.md`), and then every element an animation
had left in its end state was styled again at every frame of any other animation on the page.
A set is now marked only while one of its animations or transitions is pending or running,
and once more in the update in which one of them changes state (its start, iteration or end
event is pending), which is when the end values are applied and an animation that does not
fill is taken away. `Document::update_animations_and_send_events` marks the nodes after it has
updated the sets and before it sends the events, so the events of that update are still
pending then.

Measured on louise-pc (6 December 2026, release builds, a private sway, three runs each,
the two builds alternating): 400 elements an animation had faded in beside one spinner, `sig`
used 27.6 to 28.0 % of a core over ten seconds before and 10.2 to 10.7 % after; the same
elements simply shown, 8.6 to 9.0 % before and 8.6 to 8.8 % after (11.7 % once).

Regression checks: `apps/sighurt-browser/tests/engines.sh OUT style` (`pages/fill.html`: the
end values are applied and kept; `pages/ends.html`: with another animation going on, an
animation that fills, one that does not, a delayed one, one of two rounds and a transition
all show their end, and their end events arrive).

## Adopted style sheets come after the document's own (`dom/document/document.rs`, `dom/shadowroot.rs`)

`append_constructed_stylesheet` named the last sheet of the document (or of the shadow tree)
as the insertion point of an adopted sheet, and a sheet is inserted *before* its insertion
point: what a page adopted came before the page's last `<style>` or `<link>` and lost to it
wherever both had a rule, where the standard puts adopted sheets after all of the document's
own. With one `<style>` saying `#doc { width: 10px }` and an adopted sheet saying `123px`, the
element was 10 px wide. The sheet is appended now, as on upstream's main branch (the sheets of
elements are already inserted before the constructed ones). It matters since Sighurt 1.2.1,
whose baseline turns `dom_adoptedstylesheet_enabled` on.

Regression check: `apps/sighurt-browser/tests/engines.sh OUT style` (`pages/adopted.html`).

Changing this crate rebuilds servo-script and everything above it.
