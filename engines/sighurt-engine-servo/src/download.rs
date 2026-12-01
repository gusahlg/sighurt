//! Downloads from Servo 0.7, which has none of its own: how the adapter notices a page's
//! download and hands it to the browser (`Service::Download`).
//!
//! Owns: the cookie jar the browser's fetch asks ([`ServoCookieJar`] and its request queue),
//! the check for a document Servo could not show, the user script that sees `a[download]` and
//! script-made saves ([`hook_script`], `download-hook.js`), and the parsing and bounds of what
//! those scripts return. Must not own: calling Servo (the runtime does), what a download is
//! named or where it goes (the browser), or whether it is allowed (the core).
//!
//! Three cases, each ending in a `Service::Download`:
//!
//! - **Unknown content.** A navigation to something Servo can't show (a zip, a PDF) commits a
//!   synthesized document whose body is `Unknown content type (<mime>).`, with an opaque
//!   origin, at the navigated URL. [`UNKNOWN_CHECK`] recognises it and answers its address; the
//!   browser fetches that address itself (a second request, with Servo's cookies) and names the
//!   file from `Content-Disposition` or the URL. Once the browser accepts, the tab goes back to
//!   the page the user was on. A top-level attachment of a type Servo shows becomes this case
//!   through the vendored servo-script (`third_party/servo-script/SIGHURT-PATCH.md`).
//! - **`a[download]`.** The user script takes a click on an `<a>`/`<area>` with `download`
//!   whose address is a blob, a data URL or of the document's origin, and queues the address
//!   (http, https) or the bytes (blob, data; base64, at most 64 MiB). It then emits
//!   `console.debug` with [`MARKER`]; the delegate turns that into a note, and the runtime
//!   takes the queue ([`TAKE`]) from the document and drops an address of another origin
//!   ([`same_origin`]). Servo 0.7 runs user scripts in top-level documents only: the script
//!   installs itself in each frame of the top's origin as it loads, into the top's queue.
//! - **Script-made saves** (`a.click()` on a detached anchor with a blob URL, FileSaver.js's
//!   `dispatchEvent`): the same script wraps those calls.
//!
//! The channel is the page's own: a page can call `console.debug(MARKER)` or fill nothing, which
//! only makes the adapter take an empty queue, and a page that wants a download of bytes it
//! holds can ask for one anyway through an `a[download]` click. So the channel gives a page no
//! power it lacks; the core still decides each request (activation, throttling). Items a page
//! forges are bounded here ([`MAX_ITEMS`], [`MAX_ITEM`], [`MAX_TOTAL`]).
//!
//! Not covered: an attachment or unknown content in a frame (it stays in the frame), and
//! `a[download]` in a frame of another origin.

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Mutex;
use std::time::Duration;

use cookie::{Cookie, SameSite};
use servo::JSValue;
use sighurt_api::engine::EngineWaker;
use sighurt_api::services::CookieJar;
use url::Url;

/// What the user script prints to `console.debug` when it has queued an item.
pub(crate) const MARKER: &str = "\u{1}sighurt-download";

/// Evaluates to the queued items (an array of plain objects) and clears the queue.
pub(crate) const TAKE: &str =
    "typeof window.__sighurtDownloads === 'function' ? window.__sighurtDownloads() : []";

/// Evaluates to the document's address when it is the synthesized "unknown content" document
/// (opaque origin, an http or https address, and exactly Servo's message in the body), the
/// first time it is asked in that document; else null. The origin is the document's
/// (`window.origin`): `location.origin` is its URL's, which stays the server's when Servo makes
/// the document opaque (`Document::mark_as_internal`). The mark is on the document itself:
/// Servo reports no `Started` for such a document a link opened, so the adapter's navigator
/// can't tell it from the page before it (the same `DocumentGeneration`), and the checks of
/// its head, its end and its commit all run.
pub(crate) const UNKNOWN_CHECK: &str = r#"(function () {
  try {
    if (window.origin !== 'null' || !/^https?:$/.test(location.protocol)) return null;
    if (document.__sighurtUnknown) return null;
    var body = document.body;
    if (!body || body.children.length !== 1) return null;
    var text = body.textContent;
    if (!/^Unknown content type \((.+)\)\.$/.test(text) &&
        !/^Unable to load font with content type \((.+)\)\.$/.test(text)) return null;
    Object.defineProperty(document, '__sighurtUnknown', { value: true });
    return location.href;
  } catch (e) { return null; }
})()"#;

/// The user script, installed at document start.
pub(crate) fn hook_script() -> &'static str {
    include_str!("download-hook.js")
}

/// Items handled from one take.
pub(crate) const MAX_ITEMS: usize = 8;
/// The longest base64 text of one page-made download: 64 MiB of bytes, plus padding.
pub(crate) const MAX_ITEM: usize = 64 * 1024 * 1024 / 3 * 4 + 4;
/// The most base64 text one take may carry in all.
pub(crate) const MAX_TOTAL: usize = MAX_ITEM;
/// The longest address or name taken from the page.
const MAX_URL: usize = 64 * 1024;
const MAX_NAME: usize = 1024;

/// How long the browser's fetch waits for the owner thread to answer for the cookies.
pub(crate) const COOKIE_WAIT: Duration = Duration::from_secs(5);

/// One download item a page queued, validated.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Item {
    /// An http or https address of the document's origin.
    Url { url: String, name: Option<String> },
    /// The bytes the page made.
    Data {
        bytes: Vec<u8>,
        name: Option<String>,
    },
    /// The page's script could not read the bytes, or they were too many.
    Failed,
}

/// Per-view state of the download checks.
#[derive(Debug, Default)]
pub(crate) struct ViewDownloads {
    /// A take is running in the document.
    pub taking: bool,
    /// A hint came while it ran.
    pub again: bool,
}

/// The `{url, name}`, `{name, data}` or `{name, error}` objects of one take, as items. Anything
/// else is dropped; at most [`MAX_ITEMS`] are looked at and at most [`MAX_TOTAL`] bytes of
/// base64 are decoded.
pub(crate) fn parse_items(value: JSValue) -> Vec<Item> {
    let JSValue::Array(values) = value else {
        return Vec::new();
    };
    let mut total = 0usize;
    let mut items = Vec::new();
    for value in values.into_iter().take(MAX_ITEMS) {
        let JSValue::Object(mut fields) = value else {
            continue;
        };
        let name = match fields.remove("name") {
            Some(JSValue::String(name)) if !name.is_empty() => {
                Some(name.chars().take(MAX_NAME).collect())
            }
            _ => None,
        };
        if let Some(JSValue::String(url)) = fields.remove("url") {
            if let Some(url) = web_url(&url) {
                items.push(Item::Url { url, name });
            }
        } else if let Some(JSValue::String(data)) = fields.remove("data") {
            total = total.saturating_add(data.len());
            if data.len() > MAX_ITEM || total > MAX_TOTAL {
                items.push(Item::Failed);
                continue;
            }
            match base64_decode(&data) {
                Some(bytes) => items.push(Item::Data { bytes, name }),
                None => items.push(Item::Failed),
            }
        } else if fields.contains_key("error") {
            items.push(Item::Failed);
        }
    }
    items
}

/// `text` when it is an http or https address within bounds, without a fragment-free copy: the
/// browser parses it again.
pub(crate) fn web_url(text: &str) -> Option<String> {
    if text.len() > MAX_URL {
        return None;
    }
    let url = Url::parse(text).ok()?;
    matches!(url.scheme(), "http" | "https").then(|| url.into())
}

/// Whether `url` has the origin of `document`'s address (a tuple origin: an opaque one is
/// nobody's).
pub(crate) fn same_origin(url: &str, document: Option<&str>) -> bool {
    let origin = |text: &str| Url::parse(text).ok().map(|u| u.origin());
    match (origin(url), document.and_then(origin)) {
        (Some(a), Some(b)) => a.is_tuple() && a == b,
        _ => false,
    }
}

/// The address the unknown-content check answered, if it answered one.
pub(crate) fn unknown_address(value: &JSValue) -> Option<String> {
    match value {
        JSValue::String(href) => web_url(href),
        _ => None,
    }
}

/// Decodes standard base64 with padding; `None` for anything else (no whitespace allowed).
pub(crate) fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let bytes = text.as_bytes();
    if !bytes.len().is_multiple_of(4) {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    let last = bytes.len() / 4;
    for (index, chunk) in bytes.chunks(4).enumerate() {
        let mut value = 0u32;
        let mut padding = 0;
        for &byte in chunk {
            let digit = match byte {
                b'A'..=b'Z' => byte - b'A',
                b'a'..=b'z' => byte - b'a' + 26,
                b'0'..=b'9' => byte - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                b'=' if index + 1 == last => {
                    padding += 1;
                    0
                }
                _ => return None,
            };
            if padding > 0 && byte != b'=' {
                return None;
            }
            value = value << 6 | u32::from(digit);
        }
        if padding > 2 {
            return None;
        }
        let triple = value.to_be_bytes();
        out.extend_from_slice(&triple[1..4 - padding]);
    }
    Some(out)
}

/// The `Cookie` header's value for `cookies`: `name=value` joined with `"; "`, the
/// `SameSite=Strict` ones left out unless `strict`. `None` for no cookie.
pub(crate) fn cookie_header(cookies: &[Cookie<'static>], strict: bool) -> Option<String> {
    let header = cookies
        .iter()
        .filter(|cookie| strict || cookie.same_site() != Some(SameSite::Strict))
        .map(|cookie| format!("{}={}", cookie.name(), cookie.value()))
        .collect::<Vec<_>>()
        .join("; ");
    (!header.is_empty()).then_some(header)
}

/// A request for the cookies of `url`, from the browser's download thread to the owner thread.
pub(crate) struct CookieRequest {
    pub url: Url,
    pub strict: bool,
    pub reply: Sender<Option<String>>,
}

/// Servo's cookies for the browser's own fetch of a download. Asks the owner thread through a
/// queue the runtime drains in `pump`; never logs a cookie.
pub(crate) struct ServoCookieJar {
    requests: Mutex<Sender<CookieRequest>>,
    waker: EngineWaker,
}

impl ServoCookieJar {
    /// The jar and the queue its requests arrive on. Dropping the queue's receiver (at shutdown)
    /// makes every later request answer `None` at once.
    pub fn new(waker: EngineWaker) -> (Self, Receiver<CookieRequest>) {
        let (sender, receiver) = mpsc::channel();
        (
            Self {
                requests: Mutex::new(sender),
                waker,
            },
            receiver,
        )
    }
}

impl CookieJar for ServoCookieJar {
    fn cookie_header(&self, url: &str, strict: bool) -> Option<String> {
        let url = Url::parse(url)
            .ok()
            .filter(|url| matches!(url.scheme(), "http" | "https"))?;
        let (reply, answer) = mpsc::channel();
        let sent = self
            .requests
            .lock()
            .ok()?
            .send(CookieRequest { url, strict, reply });
        sent.ok()?;
        self.waker.wake();
        // A timeout or a closed runtime: no cookie.
        answer.recv_timeout(COOKIE_WAIT).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn object(fields: &[(&str, JSValue)]) -> JSValue {
        JSValue::Object(
            fields
                .iter()
                .map(|(k, v)| ((*k).to_string(), v.clone()))
                .collect::<HashMap<_, _>>(),
        )
    }

    fn text(s: &str) -> JSValue {
        JSValue::String(s.into())
    }

    #[test]
    fn only_the_documents_origin_is_fetched() {
        let page = Some("http://127.0.0.1:8000/dl/start.html");
        assert!(same_origin("http://127.0.0.1:8000/dl/plain.txt", page));
        assert!(!same_origin("http://127.0.0.1:8001/dl/plain.txt", page));
        assert!(!same_origin("https://127.0.0.1:8000/dl/plain.txt", page));
        assert!(!same_origin("http://localhost:8000/dl/plain.txt", page));
        assert!(!same_origin("http://127.0.0.1:8000/", None));
        assert!(!same_origin("data:text/plain,x", Some("data:text/plain,x")));
    }

    #[test]
    fn base64_round_trips_and_rejects() {
        assert_eq!(base64_decode(""), Some(vec![]));
        assert_eq!(base64_decode("TWFu"), Some(b"Man".to_vec()));
        assert_eq!(base64_decode("TWE="), Some(b"Ma".to_vec()));
        assert_eq!(base64_decode("TQ=="), Some(b"M".to_vec()));
        assert_eq!(base64_decode("TWF"), None);
        assert_eq!(base64_decode("TW=u"), None);
        assert_eq!(base64_decode("T==="), None);
        assert_eq!(base64_decode("TQ==TWFu"), None);
        assert_eq!(base64_decode("TW Fu"), None);
        assert_eq!(base64_decode("TWF-"), None);
    }

    #[test]
    fn items_of_each_shape() {
        let value = JSValue::Array(vec![
            object(&[
                ("url", text("https://a.example/f.zip")),
                ("name", text("f.zip")),
            ]),
            object(&[("data", text("TWFu")), ("name", JSValue::Null)]),
            object(&[("error", text("too large")), ("name", text("x"))]),
            object(&[("url", text("javascript:alert(1)"))]),
            object(&[("data", text("not base64!"))]),
            text("junk"),
        ]);
        assert_eq!(
            parse_items(value),
            vec![
                Item::Url {
                    url: "https://a.example/f.zip".into(),
                    name: Some("f.zip".into())
                },
                Item::Data {
                    bytes: b"Man".to_vec(),
                    name: None
                },
                Item::Failed,
                Item::Failed,
            ]
        );
        assert!(parse_items(JSValue::Null).is_empty());
    }

    #[test]
    fn items_are_bounded() {
        let many = JSValue::Array(
            (0..20)
                .map(|_| object(&[("url", text("http://a.example/"))]))
                .collect(),
        );
        assert_eq!(parse_items(many).len(), MAX_ITEMS);
        let big = "A".repeat(MAX_ITEM + 4);
        let value = JSValue::Array(vec![object(&[("data", JSValue::String(big))])]);
        assert_eq!(parse_items(value), vec![Item::Failed]);
        let long = format!("https://a.example/{}", "a".repeat(MAX_URL));
        assert!(web_url(&long).is_none());
    }

    #[test]
    fn unknown_answer() {
        assert_eq!(
            unknown_address(&text("https://a.example/x.zip")),
            Some("https://a.example/x.zip".into())
        );
        assert_eq!(unknown_address(&JSValue::Null), None);
        assert_eq!(unknown_address(&text("file:///etc/passwd")), None);
        assert_eq!(unknown_address(&JSValue::Boolean(true)), None);
    }

    #[test]
    fn cookie_header_filters_strict() {
        let cookies = vec![
            Cookie::new("a", "1"),
            Cookie::build(("b", "2"))
                .same_site(SameSite::Strict)
                .build(),
            Cookie::build(("c", "3")).same_site(SameSite::Lax).build(),
        ];
        assert_eq!(
            cookie_header(&cookies, true).as_deref(),
            Some("a=1; b=2; c=3")
        );
        assert_eq!(cookie_header(&cookies, false).as_deref(), Some("a=1; c=3"));
        assert_eq!(cookie_header(&[], true), None);
        assert_eq!(cookie_header(&cookies[1..2], false), None);
    }

    #[test]
    fn jar_answers_none_when_closed_and_through_the_queue() {
        let waker = EngineWaker::new(|| {});
        let (jar, queue) = ServoCookieJar::new(waker);
        assert_eq!(jar.cookie_header("ftp://a/", true), None);
        let answer = std::thread::scope(|scope| {
            let handle = scope.spawn(|| jar.cookie_header("https://a.example/", false));
            let request = queue.recv().unwrap();
            assert!(!request.strict);
            request.reply.send(Some("k=v".into())).unwrap();
            handle.join().unwrap()
        });
        assert_eq!(answer.as_deref(), Some("k=v"));
        drop(queue);
        assert_eq!(jar.cookie_header("https://a.example/", true), None);
    }
}
