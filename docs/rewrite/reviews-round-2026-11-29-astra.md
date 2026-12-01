# Outside review of the round of 29 November 2026 (GPT-6 Astra)

Astra read, on 1 December 2026 and without running anything (a read-only sandbox), the code of
the round that a mistake would cost most: the crash supervisor, the two new parts of the vendored
servo-script (the timer rooting and the attachment download), `sig --tab`'s socket, the picture
copy and WPE WebKit's cookie reading, on `config-ext` at 83cce03. Its findings are below as it
wrote them, with file links turned into paths; the lead's rulings follow. Decision 179 in
`STATUS.md` cites this file.

## Findings

Ranked by severity. “Certain” means established from the code; these are not runtime reproductions. Existing Servo defects that survive the port are identified explicitly.

1. **Certain — security: iframe navigation bypasses attachment protection.**  
   `third_party/servo-script/dom/servoparser/mod.rs:1372`, Part B. A server serves attacker-uploaded HTML with `Content-Disposition: attachment`, relying on it not executing. An attacker embeds that URL in an iframe: `parent_info` is present, the override is skipped, and the HTML executes with the serving site’s origin. This is an existing vulnerability left open by the patch.  
   **Smallest fix:** suppress rendering of attachments in every navigation, including frames. Frames can display an inert failure until iframe downloads are supported.

2. **Certain — data loss: restarting cannot recover session changes still awaiting persistence.**  
   `apps/sighurt-browser/src/supervise.rs:161`, recovery design, and `crates/sighurt-runtime/src/session.rs:1242`. Session changes wait one second before being handed to an asynchronous writer. Open a tab, then crash an engine before that write completes: the supervisor restores the previous snapshot, losing the new tab. Closing or navigating tabs has the equivalent problem.  
   **Smallest fix:** durably journal session mutations before exposing them to engine work. Removing the debounce alone still leaves the asynchronous-write race; there is no supervisor-only fix.

3. **Certain — data loss/wrong behaviour: `--tab` can report success for tabs discarded during normal shutdown.**  
   `crates/sighurt-runtime/src/remote.rs:308`, `serve`, and `crates/sighurt-runtime/src/session.rs:1412`. A connection queues a request and receives `ok`; meanwhile the owner has entered shutdown and saved its final session. Shutdown never drains the remote queue, so the client exits successfully and its addresses disappear.  
   **Smallest fix:** stop admission and drain accepted requests before the final session save. For crash durability too, acknowledge only after the request is durably recorded.

4. **Certain — crash: the 256 MiB image allocation ceiling is not enforced.**  
   `crates/sighurt-runtime/src/picture.rs:58`. `image` 0.25.10 bounds the decoded output, but JPEG/WebP scratch allocations escape `max_alloc`. For example, a highly compressed 16384×16384 progressive grayscale JPEG passes the 256 MiB output check, then its decoder allocates roughly another 512 MiB of coefficient storage. PNG encoding also grows an unrestricted `Vec` before checking `MAX_PASTE`. Allocation failure can abort or OOM-kill the entire browser.  
   **Smallest fix:** enforce codec-specific scratch budgets and use a writer that rejects PNG output as soon as it exceeds `MAX_PASTE`. A hard overall ceiling requires bounded decoder implementations or a separately memory-limited decoding process.

5. **Certain — repeated crashes: core-dump time defeats the quick-crash guard.**  
   `apps/sighurt-browser/src/supervise.rs:143`. `ran` is measured after `wait` returns, including core dumping and delays while the supervisor is stopped. A page crashes immediately, its core takes 17 seconds to finish, and `quick` becomes false. Recovery reloads the same crashing page instead of showing the unloaded-tab guard.  
   **Smallest fix:** conservatively leave restored pages unloaded after every crash. Preserving the ten-second distinction requires a separate trustworthy indication of when the crash occurred.

6. **Certain — wrong behaviour/deadlock: socket shutdown can prevent browser exit indefinitely.**  
   `crates/sighurt-runtime/src/remote.rs:256`, `Listener::shutdown`. Remove or rename `sig.sock` while `accept` is blocked. The wake-up connection fails, its error is ignored, and `join` waits forever. A same-user process can also replace the pathname with its own full-backlog socket, blocking the wake-up connection itself. This runs before the session shutdown watchdog is armed.  
   **Smallest fix:** give the accept loop a dedicated wake descriptor and poll it alongside the listener; shutdown must not depend on resolving the socket pathname.

7. **Certain — wrong behaviour: termination requests can disappear during recovery.**  
   `apps/sighurt-browser/src/supervise.rs:286`, `forward`. Stop the supervisor, let the browser crash and become a zombie, then send the supervisor SIGTERM and SIGCONT. The handler forwards SIGTERM to the dead child and forgets it; the supervisor subsequently observes the crash and starts another browser. Separately, `PENDING.store` overwrites different signals received between browsers.  
   **Smallest fix:** record termination intent independently of forwarding and consult it before restarting. Represent other pending signals as a set rather than one last-signal slot.

8. **Certain — wrong behaviour: malformed animated WebP can permanently consume picture-job slots.**  
   `crates/sighurt-runtime/src/picture.rs:64`, through locked dependency `image-webp` 0.2.4, `WebPDecoder::read_frame`’s `ALPH` branch. That branch allocates from ANMF dimensions but fails to compare them with the enclosed VP8 dimensions before conversion. An ANMF/canvas of 1×1 containing ALPH plus a valid 2×2 VP8 frame reaches an out-of-bounds slice and panics. The picture thread then sends no completion; two such requests exhaust `MAX_PICTURES` until restart.  
   **Smallest fix:** add the missing VP8-versus-ANMF dimension check, as the neighbouring VP8 branch already does. Also convert decoder panics into failed job completions so slots are released.

9. **Certain — wrong behaviour: attachment downloads discard the original response and repeat it as GET.**  
   `third_party/servo-script/dom/servoparser/mod.rs:1374`, Part B, through `Scripted::Unknown` and runtime `fetch`. A form POST returns an HTML/CSV attachment; the patch discards its response body and the embedder fetches the URL again using GET. The saved file can be a different document or an error. One-use GET download URLs likewise fail on the second request.  
   **Smallest fix:** hand the original response stream and headers to the download service. Retrying the URL cannot reliably implement attachment handling.

10. **Certain — wrong behaviour: a cancelled timer already in the due batch still runs.**  
    `third_party/servo-script/event_loop/timers.rs:954`, `invoke_js_timer`, Part A; existing defect retained by the port. Timers A and B become due together. A calls `clearTimeout(B)` or `clearInterval(B)`. Cancellation removes B from `active_timers`, but B is already outside `self.timers`; invocation never checks its active entry and executes B anyway.  
    **Smallest fix:** check that the timer’s active entry still matches the scheduled instance immediately before invoking it.

11. **Certain — wrong behaviour: PNG passthrough accepts invalid files and bypasses dimension limits.**  
    `crates/sighurt-runtime/src/picture.rs:50`. `is_png` checks only a short header, byte count and basic fields. A 33-byte header with no image data, invalid CRC or enormous dimensions can be returned as a successful `Picture`. No `MAX_SIDE` or decoded allocation check runs. This does not itself decompress inside Sighurt, but delivers invalid images or decompression bombs to clipboard consumers.  
    **Smallest fix:** remove the unchecked passthrough and validate PNG through the bounded decoder before accepting it.

12. **Certain — resource leak: completed one-shot timers retain active-map entries.**  
    `third_party/servo-script/event_loop/timers.rs:1017`, Part A; existing defect retained by the port. Every `setTimeout` inserts an entry, but successful one-shot completion never removes it. Repeated timeouts grow `active_timers` throughout the global’s lifetime, potentially exhausting memory in a long-lived page.  
    **Smallest fix:** remove the matching active entry after a non-repeating callback completes.

13. **Certain — minor wrong behaviour: request encoding permits line injection.**  
    `crates/sighurt-runtime/src/remote.rs:107`, `encode`. One address containing `"https://a/\nopen https://b/"` is serialized into two valid address commands. Parsing the finished message therefore does not validate the original argument’s prohibition on control characters.  
    **Smallest fix:** validate each address and token individually before serialization.

14. **Suspicion to check — minor resource retention: cookie timeouts do not retire outstanding callback allocations.**  
    `engines/sighurt-engine-wpe/src/cookies.rs:92`, `ask`. The five-second timeout drops only the receiver; the raw `Box` is reclaimed exclusively by `answered`. A stalled operation or a callback left undispatched when GLib pumping stops retains that allocation and its sender. The retention is certain if the callback never runs; sustained accumulation in the deployed WebKit needs checking.  
    **Smallest fix:** track outstanding requests with lifetime-safe identifiers so timeout/shutdown can retire request state without leaving a dangling pointer for a late callback.

**Part A’s GC rooting itself appears sound:** due JS functions and arguments acquire independent roots before callbacks run; cancellation, newly scheduled timers, nested dispatch and worker globals do not remove those roots.

**The remaining cookie FFI path is sound:** borrowed strings are copied before cookies/list nodes are freed, late callbacks own their reply state, and WebKit’s GTask retains the callback source. The list/item freeing matches [WebKit’s ownership contract](https://raw.githubusercontent.com/WebKit/WebKit/main/Source/WebKit/UIProcess/API/glib/WebKitCookieManager.cpp); I found no cookie logging or cross-host forwarding in the inspected fetch path.

## Rulings (the lead, 1 December 2026)

| Finding | Ruling |
|---|---|
| 1, an attachment renders in a frame | Fixed (583a3dc): the patch applies to every navigation; a frame shows Servo's "Unknown content type" page and nothing is saved from a frame. |
| 2, session changes of the last second are lost in a crash | Open. The session is saved one second after a change by a writer thread; a tab opened in that second is not restored. A journal written before engine work is a design of its own. |
| 3, `--tab` answers `ok` for tabs dropped at shutdown | Fixed (54ae90e, merge b78a914): `ok` only once the owner loop has taken the request, `no` after 2 s or at shutdown, and the client then starts its own `sig`. Not acknowledged only after a durable record: see 2. |
| 4, the picture's allocation ceiling is not enforced | Fixed as far as this crate can (696c5ea): a picture is refused by the size in its header (16 384 a side, 32 megapixels) before any decoding, the decoders run with `image`'s limits, and the PNG writer stops at `MAX_PASTE`. A decoder's scratch memory beyond `image`'s accounting stays the decoder's. |
| 5, core-dump time defeats the quick-crash guard | Fixed (37f6279): quick is judged by an alarm 10 s after the fork, and the third quick crash in a row ends the supervisor. The 17 s in the finding came from the lead's brief and was a misreading (STATUS 167); the installed `sig`'s dumps take 4.7 to 10.8 s by the desktop's journal, which is enough for the finding. |
| 6, socket shutdown can block the exit | Fixed (54ae90e): the accept thread polls a pipe of its own beside the listener. |
| 7, a wish to end is lost during recovery | Fixed (37f6279): SIGTERM, SIGINT, SIGHUP and SIGQUIT are remembered; a crash after one starts no browser (`restart=asked-to-end`). A signal that arrives while no browser runs is still kept in one slot (the last one wins). |
| 8, a malformed animated WebP panics and holds a picture slot | Fixed on our side (696c5ea): a decoder's panic is caught (`sighurt_core::guard`) and is that picture's failure; the slot is released. `image-webp` is not patched. |
| 9, an attachment is fetched a second time as GET | Open, documented (`third_party/servo-script/SIGHURT-PATCH.md`, README): the answer of a POST form or a one-use link cannot be saved in Servo; WPE WebKit transfers its own response. |
| 10, a cancelled timer of the same due batch still runs | Open: Servo 0.7's own defect, not a crash; recorded under "Known and not fixed here" in `SIGHURT-PATCH.md`. |
| 11, PNG passthrough accepts invalid files | Fixed (696c5ea): a PNG passes through unchanged only if it decodes under the same limits. A page's own clipboard write of a PNG (`permissions::page_write_items`) is still checked by signature and size only. |
| 12, finished timeouts keep their `active_timers` entry | Open: Servo 0.7's own, as 10. |
| 13, line injection in the client's encoding | Fixed (54ae90e): each address and the token are checked before they are written. |
| 14, the cookie callback's allocation when WebKit never answers | Open: a `Box` per unanswered request, none seen unanswered. |

The review found the timer rooting itself sound (the fix of the user's crash, decision 166).

## Second pass: the fixes (1 December 2026)

Astra then read the fixes themselves (`git diff 83cce03 583a3dc` of the supervisor, the picture
copy, the socket and the attachment patch), again without running anything. As it wrote it:

Certain findings, ranked by severity:

1. **P2 — A WebP can bypass the new pixel precheck.** `crates/sighurt-runtime/src/picture.rs:83`, decoding at line 88.

   An extended WebP can declare a small `VP8X` canvas while its embedded `VP8` header declares 16383×16383 pixels. `into_dimensions()` returns the canvas dimensions, so the precheck passes. In the locked `image-webp` 0.2.4, `read_image()` decodes VP8 before comparing dimensions (`image-webp-0.2.4/src/decoder.rs:699`). The VP8 header reader (`image-webp-0.2.4/src/vp8.rs:1200`) first allocates approximately **384 MiB** of pixel planes, even if subsequent compressed data is invalid.

   This is a certain bypass of the pixel-based protection, not an unlimited allocation. Allocation failure can still abort the browser; `guard` cannot catch allocator aborts.

   **Smallest fix:** validate the embedded VP8 dimensions against the canvas and limits before invoking its decoder, including VP8 inside animation frames, or patch the dependency to perform that comparison before allocation.

2. **P2 — The acknowledgement timeout can report failure for an already-claimed request.** `crates/sighurt-runtime/src/remote.rs:307`, `crates/sighurt-runtime/src/remote.rs:481`.

   Concrete interleaving: near the two-second deadline, `take()` changes state from `0` to `1`, then the owner thread is descheduled before `ack.send()`. The connection times out, sees state `1`, and waits another two seconds. The built-in client reaches its three-second deadline and starts another browser. If the owner remains paused, the server also eventually answers `no shutting down`, despite having committed to taking the request. When the owner resumes, it returns and opens that request too.

   **Smallest fix:** make the successful state transition the acknowledgement: when the timeout CAS observes state `1`, answer `ok` immediately. Eliminate the second timed acknowledgement wait. This removes this avoidable duplication race, though transport failure after acceptance remains inherently ambiguous.

3. **P2 — An alarm delivered before entering `waitid` can be ignored for the entire run.** `apps/sighurt-browser/src/supervise.rs:459`, flag consumption at line 473.

   The flag is examined only after `waitid` returns `EINTR`. Suppose the supervisor is descheduled or stopped after arming the timer but before entering `waitid`. At ten seconds, SIGALRM becomes pending; upon resumption its handler sets `ALARM`, then the supervisor enters `waitid`. The browser is still alive and subsequently runs for minutes. When it eventually crashes, `waitid` succeeds, bypassing the flag check, and `outlived` remains false.

   That long run is classified as quick. Repeating this across three runs separated by more than sixty seconds incorrectly triggers the consecutive-quick give-up rule.

   **Smallest correct fix:** make checking notifications and sleeping atomic—for example, blocked SIGALRM/SIGCHLD with synchronous signal waiting and nonblocking child-status checks. Merely adding a flag check immediately before blocking leaves another check-to-sleep race.

4. **P2 — `Capped` does not stop PNG encoding or its output allocation at 16 MiB.** `crates/sighurt-runtime/src/picture.rs:97`.

   `image::PngEncoder` calls `png::Writer::write_image_data()`. In the locked png 0.18.1, that method compresses the entire image into an internal `Vec` (`png-0.18.1/src/encoder.rs:821`) before writing IDAT to `Capped`.

   A permitted JPEG whose resulting PNG exceeds 16 MiB therefore incurs the complete encoding work and oversized compressed allocation before rejection. The returned buffer is capped correctly; the allocation is still bounded indirectly by image dimensions, but the intended early abandonment is absent.

   **Smallest fix:** use the PNG crate’s streaming writer with bounded chunks over `Capped`, preserving the necessary colour-depth and byte-order handling.

5. **P3 — The between-crashes shutdown check races the next fork.** `apps/sighurt-browser/src/supervise.rs:162`, `apps/sighurt-browser/src/supervise.rs:278`.

   After a crash, the loop reads `ASKED_TO_END == false`. SIGTERM then runs before `fork_browser` blocks forwarded signals, setting both `ASKED_TO_END` and `PENDING`. `fork_browser` does not recheck the flag and creates another browser anyway. The child can execute before the parent forwards the pending signal. Usually that signal promptly ends it, but the promised suppression of the new child has already failed.

   **Smallest fix:** move the restart authorization check into the blocked-signal region immediately before the fork, accounting for already-pending ending signals as well.

No certain defect found in fix 4’s attachment change.

Suspicions worth a targeted test:

- **SUSPICION — Pipe descriptor inheritance:** `crates/sighurt-runtime/src/remote.rs:364` creates descriptors before setting `FD_CLOEXEC`. A concurrent fork/exec could inherit them. I have not established an actual competing spawn during listener initialization. Check that startup ordering; Linux `pipe2(O_CLOEXEC | O_NONBLOCK)` removes the gap.
- **SUSPICION — PNG pass-through validates less than the whole file:** `crates/sighurt-runtime/src/picture.rs:90` returns the original bytes after `image` decodes one PNG frame. Test a valid first APNG frame followed by malformed later frames or trailing chunks against actual clipboard consumers. The single-frame decode does not establish whole-file validity; downstream impact remains unproven.

**Fix 1(a): partially achieves its purpose.** With timely alarm handling, it avoids counting core-dump writing time as browser runtime. The lost-notification race above remains, and a stopped supervisor cannot retrospectively establish the child’s state at the ten-second boundary; its documented conservative fallback can classify a later crash as quick. A stopped child itself counts as alive, appropriately. `running(pid)` executes before reaping, so PID reuse is not a problem. `waitpid` retries EINTR. An alarm arriving after reaping only sets a flag subsequently cleared; it does not inspect a reused PID. Forked children inherit neither the alarm timer nor pending signals, and restore the original SIGALRM disposition.

**Fix 1(b): achieves the normal crash-after-shutdown-request case, with the restart-boundary race above.** The flag persists across crashes and correctly prevents restarting after a received ending signal. A browser that handles that signal by exiting normally still propagates its exit code: `Ended::Exited` wins before the flag is considered. No erroneous restart follows that normal exit. The added handler operations are signal-safe on the stated platforms. The child-name restoration also looks correct.

**Fix 2: substantially improves validation, but incompletely bounds the work.** Unsupported guessed formats are rejected; ordinary decoder unwinds are caught; PNG pass-through requires successful decoding; and the final PNG buffer is capped. The dimension multiplication is safe in `u64`, and `Capped`’s addition cannot overflow from valid slices under these Linux bounds. The WebP inner-dimension bypass and encoder’s internal buffering prevent the stronger resource guarantees.

**Fix 3: fixes path-dependent shutdown and client-side protocol injection, but the acknowledgement deadline remains flawed.** The wake pipe survives socket-path removal or replacement; poll retries EINTR and treats wake-pipe HUP as termination. Silent clients have bounded reads, connection concurrency is capped, and clearing queued requests disconnects their acknowledgements promptly. Clients that never read do not block the accept thread or shutdown join. Address/token validation prevents embedded protocol lines. The claimed two-second acknowledgement bound and reliable failure-versus-acceptance distinction fail in finding 2.

**Fix 4: achieves its stated navigation scope.** The attachment override now applies independently of `parent_info`, before both document creation and the saved content-type read. The current Servo MIME classifier preserves explicit `application/octet-stream` in browsing context, so HTML attachment bodies are not sniffed back into executable HTML in frames.

### Rulings on the second pass (the lead, 1 December 2026)

| Finding | Ruling |
|---|---|
| 1, a WebP's inner picture bypasses the pixel check | Fixed: every `VP8 ` and `VP8L` picture inside the container, in animation frames too, must state a size within the container's before anything is decoded (`picture::webp_frames_within`, with a test of the review's case: a canvas of 4 × 4 around a header of 16383 × 16383). |
| 2, the acknowledgement's deadline can say `no` for a request already taken | Fixed: the owner's taking a request (its state going from 0 to 1) is the answer; a connection that times out and finds it taken answers `ok` at once. |
| 3, an alarm delivered before `waitid` is entered is not looked at | Narrowed, not closed. A supervisor stopped for ten seconds between two adjacent system calls is what it takes. When the alarm rang without interrupting the wait, the browser now counts as having outlived the 10 s only if it is reaped more than 70 s after its fork (10 s and an allowance of 60 s for a core dump; the longest seen took 11 s), so a browser that then ran for minutes is no longer quick; one that ended sooner still is, which errs towards loading no page. Blocking the signals and waiting for them synchronously, the review's fix, needs `sigtimedwait`, which macOS lacks. |
| 4, the PNG's bound does not stop the encoder early | Not changed. The encoder compresses the picture in memory before it writes, so the bound is on what is kept; the work and that memory are bounded by the 32 megapixels. The module's documentation now says so. |
| 5, a wish to end can slip in between the check and the next fork | Fixed: the check is made behind the signal block that the fork is made behind, and counts a signal waiting there (`asked_to_end`, `sigpending`). |
| Suspicion: the wake pipe's descriptors could be inherited | Fixed on Linux: `pipe2` with `O_CLOEXEC` and `O_NONBLOCK`. Elsewhere the two calls stay. |
| Suspicion: a PNG that passes through is decoded only as far as its first frame | Open: an animated PNG's later frames are not read; what a clipboard's reader makes of them is its own. |
