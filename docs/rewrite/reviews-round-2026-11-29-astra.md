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
