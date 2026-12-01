//! WebKit's cookies for the browser's own fetch of a download (`DownloadSource::Url`, which
//! `page.save` uses): [`WpeCookieJar`] sends each request to the owner thread, where the runtime
//! asks WebKit's cookie manager (`webkit_cookie_manager_get_cookies`, `HttpOnly` cookies
//! included: the request is the browser's) and answers from the callback.
//!
//! Owns: the jar, its request queue, and the `Cookie` header made of WebKit's answer. Must not
//! own: when a cookie is sent (the browser's fetch asks per request), or any logging of a cookie.

use std::ffi::{c_char, c_int, CStr, CString};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Mutex;
use std::time::Duration;

use sighurt_api::engine::EngineWaker;
use sighurt_api::services::CookieJar;
use url::Url;

use crate::ffi;

/// How long the browser's fetch waits for the owner thread to answer for the cookies.
pub const COOKIE_WAIT: Duration = Duration::from_secs(5);

/// `SOUP_SAME_SITE_POLICY_STRICT` (libsoup 3).
const SAME_SITE_STRICT: c_int = 2;

/// A request for the cookies of `url`, from the browser's download thread to the owner thread.
pub struct CookieRequest {
    pub url: Url,
    pub strict: bool,
    pub reply: Sender<Option<String>>,
}

/// WebKit's cookies for the browser's own fetch. Never logs a cookie.
pub struct WpeCookieJar {
    requests: Mutex<Sender<CookieRequest>>,
    waker: EngineWaker,
}

impl WpeCookieJar {
    /// The jar and the queue its requests arrive on. Dropping the receiver (at shutdown) makes
    /// every later request answer `None` at once.
    pub fn new(waker: EngineWaker) -> (Self, Receiver<CookieRequest>) {
        let (sender, receiver) = mpsc::channel();
        let jar = Self {
            requests: Mutex::new(sender),
            waker,
        };
        (jar, receiver)
    }
}

impl CookieJar for WpeCookieJar {
    fn cookie_header(&self, url: &str, strict: bool) -> Option<String> {
        let url = Url::parse(url)
            .ok()
            .filter(|url| matches!(url.scheme(), "http" | "https"))?;
        let (reply, answer) = mpsc::channel();
        let request = CookieRequest { url, strict, reply };
        self.requests.lock().ok()?.send(request).ok()?;
        self.waker.wake();
        // A timeout or a closed runtime: no cookie.
        answer.recv_timeout(COOKIE_WAIT).unwrap_or_default()
    }
}

/// The `Cookie` header's value of `cookies` (name, value, whether `SameSite=Strict`): the
/// strict ones left out unless `strict`; `None` for no cookie.
pub fn header<'a>(
    cookies: impl IntoIterator<Item = (&'a str, &'a str, bool)>,
    strict: bool,
) -> Option<String> {
    let header = cookies
        .into_iter()
        .filter(|&(_, _, only_strict)| strict || !only_strict)
        .map(|(name, value, _)| format!("{name}={value}"))
        .collect::<Vec<_>>()
        .join("; ");
    (!header.is_empty()).then_some(header)
}

/// Asks `manager` (the network session's cookie manager) for `request`'s cookies; the answer
/// goes back from the callback, in a later iteration of GLib's context.
///
/// # Safety
///
/// `manager` is a live `WebKitCookieManager`, on the owner thread.
pub unsafe fn ask(manager: *mut glib::gobject_ffi::GObject, request: CookieRequest) {
    let Ok(uri) = CString::new(request.url.as_str()) else {
        let _ = request.reply.send(None);
        return;
    };
    let data = Box::into_raw(Box::new((request.strict, request.reply)));
    unsafe {
        ffi::webkit_cookie_manager_get_cookies(
            manager,
            uri.as_ptr(),
            std::ptr::null_mut(),
            Some(answered),
            data.cast(),
        );
    }
}

unsafe extern "C" fn answered(
    source: *mut glib::gobject_ffi::GObject,
    result: *mut ffi::GAsyncResult,
    data: glib::ffi::gpointer,
) {
    let data = unsafe { Box::from_raw(data.cast::<(bool, Sender<Option<String>>)>()) };
    let (strict, reply) = *data;
    let mut error = std::ptr::null_mut();
    let list = unsafe { ffi::webkit_cookie_manager_get_cookies_finish(source, result, &mut error) };
    if !error.is_null() {
        unsafe { glib::ffi::g_error_free(error) };
    }
    let text = |p: *const c_char| match p.is_null() {
        true => "",
        false => unsafe { CStr::from_ptr(p) }.to_str().unwrap_or(""),
    };
    let mut cookies = Vec::new();
    let mut item = list;
    while !item.is_null() {
        let cookie = unsafe { (*item).data };
        let (name, value, same_site) = unsafe {
            (
                text(ffi::soup_cookie_get_name(cookie)),
                text(ffi::soup_cookie_get_value(cookie)),
                ffi::soup_cookie_get_same_site_policy(cookie),
            )
        };
        cookies.push((name, value, same_site == SAME_SITE_STRICT));
        item = unsafe { (*item).next };
    }
    let answer = header(cookies, strict);
    let mut item = list;
    while !item.is_null() {
        unsafe { ffi::soup_cookie_free((*item).data) };
        item = unsafe { (*item).next };
    }
    if !list.is_null() {
        unsafe { glib::ffi::g_list_free(list) };
    }
    let _ = reply.send(answer);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_header_leaves_strict_cookies_out_unless_asked() {
        let cookies = [("a", "1", false), ("b", "2", true)];
        assert_eq!(header(cookies, true).as_deref(), Some("a=1; b=2"));
        assert_eq!(header(cookies, false).as_deref(), Some("a=1"));
        assert_eq!(header([("b", "2", true)], false), None);
        assert_eq!(header([], true), None);
    }
}
