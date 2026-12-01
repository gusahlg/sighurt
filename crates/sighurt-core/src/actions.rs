//! The basic page actions that are not navigation: copying the page's selection, scrolling it
//! by command, a hard reload, zooming with Ctrl and the wheel, opening the clipboard's text,
//! handing links to other programs, and the link a frontend's text view has focused.
//!
//! - `page.copy` asks the engine of the page shown to copy its selection
//!   ([`EngineCommand::Copy`]), whatever the mode: it is the user's own copy, so the clipboard
//!   write the page's document asks for next is allowed once ([`View::copy`]), as a key press in
//!   the page would allow it; a new document drops that. An engine without
//!   [`EngineCapabilities::copy`](sighurt_api::engine::EngineCapabilities::copy) is a notice, and so is a page the chrome draws.
//! - `page.paste` asks the engine of the page shown to paste the clipboard where the page's focus
//!   is ([`EngineCommand::Paste`]), whatever the mode (the mode's `page_text` keeps typed text
//!   from the page, not the user's own paste), and moves no focus and changes no mode. The command
//!   stands in for the key press the paste rule requires and for nothing else: it stamps the
//!   page's activation with the latest time an event carried ([`BrowserState::clock`]) as a key
//!   delivered to that document would, so the paste carries files only when the page in the
//!   front tab has the keyboard, the window has it and the request comes within
//!   [`permissions::PASTE_KEYS`], and the activation is used up by it as a key's is. A page the
//!   chrome draws, a view without a committed document, a failed one, an internal page (which
//!   takes its pastes another way) and an engine without
//!   [`EngineCapabilities::paste`](sighurt_api::engine::EngineCapabilities::paste) are a notice
//!   and nothing else.
//! - `page.scroll` scrolls the page shown while the page has the keyboard, as `page.send-key`
//!   does. `top` and `bottom` press Home and End, which every engine and the terminal's text
//!   view take as "to the start" and "to the end" of what scrolls. The rest is
//!   [`Effect::Scroll`]: the frontend scrolls a page it shows as text itself, and otherwise the
//!   runtime sizes a wheel event from the page area and sends it at the pointer's last position
//!   in the page, or its centre (the core keeps no surface metrics). On a page the chrome draws
//!   (`sig://home`) it is the arrow and page keys.
//! - `page.save` is a download of the shown document's committed address, the user's own: an
//!   http or https address is [`DownloadSource::Url`] (the browser fetches it with the engine's
//!   cookies), a `data:` address [`DownloadSource::Data`], its bytes decoded here. It needs no
//!   click in the page and is not the page throttle's, so it takes the executable's own limits
//!   (downloads at once, names, the folder). A `file:`, `sig:`, `about:` or `blob:` page, a
//!   page that has not committed or has failed, and a page the chrome draws are a notice that
//!   there is nothing to save.
//! - `page.reload hard` reloads past the cache in an engine that declares
//!   `reload_bypass_cache`; any other reloads normally and the user is told.
//! - Ctrl and the wheel over the page run `[input.buttons] ctrl-wheel-up` and
//!   `ctrl-wheel-down` (by default the zoom commands), one per notch (high-resolution wheels and
//!   touchpads add up to one), and the page gets none of it; `""` leaves them to the page.
//! - `page.open-clipboard` and `tab.open-clipboard` read the clipboard's text
//!   ([`Effect::ReadClipboard`]: the user's own read, not a page's), then open it as
//!   `page.open` and `tab.new <text>` would: control characters become spaces, it is trimmed,
//!   and over [`MAX_OPEN_TEXT`] bytes, empty, or no text at all is a notice. One read at a time;
//!   a later command replaces it. The tab it was for, closed in between, makes it a new tab.
//! - A link a page in Servo or WPE WebKit (or any engine) hands over (`OpenRequested`) whose
//!   address no engine opens and whose scheme is another program's (`mailto:`, `tel:`, ...; the
//!   same rule as `Service::OpenExternal`, [`permissions::is_external`]) goes to the desktop
//!   ([`Service::OpenExternal`]), with the click's activation, which it uses up; without one it
//!   is a notice, and a scheme that is never handed over is the error it always was.
//! - A frontend that shows the page as text says which link has its focus
//!   ([`BrowserEvent::LinkFocused`]): the link a keymap reads (`TabInfo::link`), as the pointer's
//!   would be.
//!
//! Must not own: surface metrics, the clipboard, the scrolling itself (the engines and the
//! frontends), or any key.

use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU16;
use std::time::Instant;

use sighurt_api::commands::{Command, Scroll, ScrollAmount, ScrollDirection, SentKey};
use sighurt_api::engine::EngineCommand;
use sighurt_api::ids::{DocumentGeneration, RequestId, TabId, ViewId};
use sighurt_api::input::{InputEvent, InputKind, PointerEvent, ScrollDelta};
use sighurt_api::services::{DownloadSource, Service, ServiceReply, ServiceResult};
use url::Url;

use crate::permissions;
use crate::router::{self, Route};
use crate::state::{BrowserState, Effect, Fx};
use crate::tabs::{clamp, link, View, MAX_URL};

/// The most bytes of clipboard text `page.open-clipboard` opens.
pub const MAX_OPEN_TEXT: usize = 8 * 1024;

/// The most links handed to the desktop whose outcome is still to come.
const MAX_EXTERNAL: usize = 16;

/// The most `page.save` requests whose answer is still to come.
const MAX_SAVES: usize = 8;

/// What the actions keep between events.
#[derive(Debug, Default)]
pub(crate) struct Actions {
    /// The clipboard read `page.open-clipboard` (`Some(tab)`) or `tab.open-clipboard` (`None`)
    /// is waiting for.
    clipboard: Option<(RequestId, Option<TabId>)>,
    /// Ctrl and the wheel, in notches, not yet a zoom step: positive down, negative up.
    wheel: f64,
    /// Links handed to the desktop, until it says how that went.
    external: BTreeMap<RequestId, String>,
    /// Pages handed to the download path by `page.save`, until the executable has taken them.
    saves: BTreeSet<RequestId>,
}

impl BrowserState {
    /// `page.copy`: the engine of the page shown copies its selection.
    pub(crate) fn page_copy(&mut self, fx: &mut Fx) {
        let Some(id) = self.shown_view() else {
            return self.action_notice("This page has nothing to copy.", fx);
        };
        let engine = self.views[&id].engine.clone();
        if !self.capabilities(&engine).copy {
            return self.action_notice(&format!("{engine} can't copy the page's selection."), fx);
        }
        let v = self.views.get_mut(&id).expect("shown");
        v.copy = v.document.is_some();
        fx.push(Effect::Engine {
            view: id,
            command: EngineCommand::Copy,
        });
    }

    /// `page.paste`: the engine of the page shown pastes, with the command as the key press. See
    /// the module documentation.
    pub(crate) fn page_paste(&mut self, fx: &mut Fx) {
        let nothing = "This page has nothing to paste into.";
        let Some(id) = self.shown_view() else {
            return self.action_notice(nothing, fx);
        };
        let v = &self.views[&id];
        if v.document.is_none() || v.failure.is_some() {
            return self.action_notice(nothing, fx);
        }
        if v.page.is_some() {
            return self.action_notice("This page takes its pastes another way.", fx);
        }
        let engine = v.engine.clone();
        if !self.capabilities(&engine).paste {
            return self.action_notice(&format!("{engine} can't paste into the page."), fx);
        }
        let clock = self.clock;
        let v = self.views.get_mut(&id).expect("shown");
        if let Some(at) = clock {
            v.key_activated(at);
        }
        fx.push(Effect::Engine {
            view: id,
            command: EngineCommand::Paste,
        });
    }

    /// `page.save`: the shown document's committed address, downloaded as the user's own
    /// request. See the module documentation.
    pub(crate) fn page_save(&mut self, fx: &mut Fx) {
        let nothing = "There is nothing to save here.";
        let Some(id) = self.shown_view() else {
            return self.action_notice(nothing, fx);
        };
        let v = &self.views[&id];
        let url = v
            .url
            .as_deref()
            .filter(|_| v.document.is_some() && v.failure.is_none() && v.page.is_none());
        let Some((source, suggested_name)) = url.and_then(save_source) else {
            return self.action_notice(nothing, fx);
        };
        if self.actions.saves.len() >= MAX_SAVES {
            return self.action_notice("Too many saves are starting; try again.", fx);
        }
        let request = RequestId::next();
        self.actions.saves.insert(request);
        fx.push(Effect::Service {
            request,
            view: id,
            service: Service::Download {
                source,
                suggested_name,
            },
        });
    }

    /// `page.scroll`: the page with the keyboard scrolls, as the module documentation says.
    pub(crate) fn page_scroll(&mut self, scroll: Scroll, fx: &mut Fx) {
        let key = |name: &str| name.parse::<SentKey>().expect("a named key");
        let (direction, amount) = match scroll {
            Scroll::Top => return self.send_key(&key("home"), false, fx),
            Scroll::Bottom => return self.send_key(&key("end"), false, fx),
            Scroll::By { direction, amount } => (direction, amount),
        };
        let view = self.focused_view().filter(|_| !self.input_held());
        let Some(view) = view else {
            // A page the chrome draws scrolls by its keys; `send_key` checks that it has them.
            let name = match (direction, amount) {
                (ScrollDirection::Up, ScrollAmount::Lines(_)) => "up",
                (ScrollDirection::Down, ScrollAmount::Lines(_)) => "down",
                (ScrollDirection::Up, _) => "pageup",
                (ScrollDirection::Down, _) => "pagedown",
                (ScrollDirection::Left, _) => "left",
                (ScrollDirection::Right, _) => "right",
            };
            let times = match amount {
                ScrollAmount::Lines(n) => n.get().min(20),
                _ => 1,
            };
            for _ in 0..times {
                self.send_key(&key(name), false, fx);
            }
            return;
        };
        let at = self.views[&view].pointer;
        fx.push(Effect::Scroll {
            view,
            seat: self.seat,
            direction,
            amount,
            at,
        });
    }

    /// `page.reload hard` for the page tab `tab` shows: past the cache where its engine can,
    /// otherwise a normal reload and a notice.
    pub(crate) fn reload_hard(&mut self, tab: usize, fx: &mut Fx) {
        let engine = self.tabs[tab]
            .current_view()
            .and_then(|id| self.views.get(&id))
            .map(|v| v.engine.clone());
        let bypass = engine
            .as_deref()
            .is_some_and(|engine| self.capabilities(engine).reload_bypass_cache);
        if let (Some(engine), false) = (engine, bypass) {
            let message =
                format!("{engine} can't reload past its cache: this was a normal reload.");
            self.action_notice(&message, fx);
        }
        self.reload_with(tab, bypass, fx);
    }

    /// Ctrl and the wheel over the page: `[input.buttons] ctrl-wheel-up` or `-down` for each
    /// notch they add up to. Returns whether they took the event, which the page then never
    /// gets.
    pub(crate) fn ctrl_wheel(&mut self, event: &InputEvent, fx: &mut Fx) -> bool {
        let InputKind::Pointer(PointerEvent::Scroll {
            delta, modifiers, ..
        }) = &event.kind
        else {
            return false;
        };
        let m = modifiers;
        if !m.control || m.alt || m.shift || m.logo || m.alt_graph {
            return false;
        }
        let notches = match *delta {
            ScrollDelta::Wheel { y, .. } => f64::from(y) / 120.0,
            // A touchpad: what Servo scrolls for one notch, 60 logical pixels.
            ScrollDelta::Pixels { y, .. } => y / 60.0,
        };
        if notches == 0.0 {
            return false;
        }
        let up = notches < 0.0;
        let Some(command) = self.config.ctrl_wheel(up).cloned() else {
            return false;
        };
        let wheel = &mut self.actions.wheel;
        if (*wheel < 0.0) != up {
            *wheel = 0.0;
        }
        *wheel += notches;
        while self.actions.wheel.abs() >= 1.0 {
            self.actions.wheel -= self.actions.wheel.signum();
            self.run_command(command.clone(), fx);
        }
        true
    }

    /// `page.open-clipboard` (in tab `tab`) or `tab.open-clipboard` (`None`): read the
    /// clipboard's text, to open it when it comes.
    pub(crate) fn open_clipboard(&mut self, tab: Option<usize>, fx: &mut Fx) {
        let request = RequestId::next();
        self.actions.clipboard = Some((request, tab.map(|tab| self.tabs[tab].id)));
        fx.push(Effect::ReadClipboard {
            request,
            limit: MAX_OPEN_TEXT + 1,
        });
    }

    /// The answer to a request of the core's own, if `request` is one: the clipboard read or a
    /// link handed to the desktop. Returns whether it was.
    pub(crate) fn action_answered(
        &mut self,
        request: RequestId,
        result: &ServiceResult,
        fx: &mut Fx,
    ) -> bool {
        if self.actions.saves.remove(&request) {
            if let Err(error) = result {
                self.action_notice(&clamp(format!("Couldn't save the page: {error}")), fx);
            }
            return true;
        }
        if let Some(url) = self.actions.external.remove(&request) {
            if let Err(error) = result {
                let message = clamp(format!("Couldn't open {url} in another program: {error}"));
                self.action_notice(&message, fx);
            }
            return true;
        }
        let Some((_, tab)) = self.actions.clipboard.take_if(|(r, _)| *r == request) else {
            return false;
        };
        let text = match result {
            Ok(ServiceReply::Clipboard(data)) => String::from_utf8(data.data.clone()).ok(),
            _ => None,
        };
        let Some(text) = text else {
            self.action_notice("The clipboard has no text to open.", fx);
            return true;
        };
        if text.len() > MAX_OPEN_TEXT {
            let message = format!(
                "The clipboard's text is over {MAX_OPEN_TEXT} bytes: too long to open as an \
                 address."
            );
            self.action_notice(&message, fx);
            return true;
        }
        let text: String = text
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        let text = text.trim();
        if text.is_empty() {
            self.action_notice("The clipboard has no text to open.", fx);
            return true;
        }
        let index = tab.and_then(|tab| self.tab_index(tab));
        let command = match index {
            Some(index) => {
                self.active = index;
                Command::PageOpen(text.to_owned())
            }
            None => Command::TabNew(Some(text.to_owned())),
        };
        self.run_command(command, fx);
        true
    }

    /// A page in `view` hands over `url`, which it won't open itself: if no engine opens it and
    /// its scheme is another program's, the desktop gets it, with the click's activation,
    /// which it uses up. Returns whether it was such a link (handed over or refused).
    pub(crate) fn open_elsewhere(
        &mut self,
        view: ViewId,
        url: &str,
        at: Instant,
        fx: &mut Fx,
    ) -> bool {
        if !permissions::is_external(url) {
            return false;
        }
        let Ok(parsed) = Url::parse(url) else {
            return false;
        };
        if !matches!(router::route(&parsed, &self.config, None), Route::Error(_)) {
            return false;
        }
        let v = self.views.get_mut(&view).expect("checked by the caller");
        let tab = Some(v.tab);
        if !permissions::take_activation(&mut v.activation, at) {
            fx.push(Effect::Notice {
                tab,
                message: clamp(format!(
                    "A page tried to open {url} in another program. Pages do that only when you \
                     click or type in them."
                )),
            });
            return true;
        }
        if self.actions.external.len() >= MAX_EXTERNAL {
            return true;
        }
        let request = RequestId::next();
        self.actions.external.insert(request, url.to_owned());
        fx.push(Effect::Service {
            request,
            view,
            service: Service::OpenExternal {
                url: url.to_owned(),
            },
        });
        true
    }

    /// A frontend that shows `view`'s page as text moved its focus to `link`, or off links.
    pub(crate) fn link_focused(
        &mut self,
        view: ViewId,
        document: DocumentGeneration,
        link_url: Option<String>,
        fx: &mut Fx,
    ) {
        let Some(v) = self.views.get_mut(&view).filter(|v| !v.closing) else {
            return;
        };
        if v.document != Some(document) {
            return;
        }
        let hovered = link_url
            .filter(|l| l.len() <= MAX_URL)
            .and_then(|l| link(&l));
        if v.hovered != hovered {
            v.hovered = hovered;
            fx.chrome = true;
        }
    }

    fn action_notice(&mut self, message: &str, fx: &mut Fx) {
        let tab = self.tabs.get(self.active).map(|tab| tab.id);
        fx.push(Effect::Notice {
            tab,
            message: message.to_owned(),
        });
    }
}

impl View {
    /// The pointer went somewhere over the view's target: what `page.scroll` scrolls at.
    pub(crate) fn pointer_moved(&mut self, event: &InputEvent) {
        if let InputKind::Pointer(pointer) = &event.kind {
            self.pointer = match pointer {
                PointerEvent::Enter { position }
                | PointerEvent::Motion { position, .. }
                | PointerEvent::Button { position, .. }
                | PointerEvent::Scroll { position, .. } => Some(*position),
                PointerEvent::Leave => None,
            };
        }
    }
}

/// One line of `page.scroll` in a page shown as pixels: a third of a wheel notch.
pub const LINE: i32 = 40;

/// The wheel event `page.scroll` sends a page whose area is `width` by `height` logical pixels.
pub fn scroll_delta(
    direction: ScrollDirection,
    amount: ScrollAmount,
    (width, height): (u32, u32),
) -> ScrollDelta {
    let sideways = matches!(direction, ScrollDirection::Left | ScrollDirection::Right);
    let sign = match direction {
        ScrollDirection::Up | ScrollDirection::Left => -1.0,
        ScrollDirection::Down | ScrollDirection::Right => 1.0,
    };
    let span = f64::from(if sideways { width } else { height });
    let pixels = match amount {
        ScrollAmount::Lines(n) => {
            let units = sign as i32 * LINE * i32::from(NonZeroU16::get(n));
            return match sideways {
                true => ScrollDelta::Wheel { x: units, y: 0 },
                false => ScrollDelta::Wheel { x: 0, y: units },
            };
        }
        ScrollAmount::Half => (span / 2.0).round(),
        ScrollAmount::Page => span,
    };
    match sideways {
        true => ScrollDelta::Pixels {
            x: sign * pixels,
            y: 0.0,
        },
        false => ScrollDelta::Pixels {
            x: 0.0,
            y: sign * pixels,
        },
    }
}

/// What `page.save` downloads for a committed address, and the name it proposes (`None`: the
/// response names it): an http or https address with a host is fetched, a `data:` address is its
/// decoded bytes; any other (`file:`, `sig:`, `about:`, `blob:`, ...) is not saved.
fn save_source(address: &str) -> Option<(DownloadSource, Option<String>)> {
    let url = Url::parse(address).ok()?;
    match url.scheme() {
        "http" | "https" if url.host_str().is_some() => {
            Some((DownloadSource::Url(url.to_string()), None))
        }
        "data" => {
            let (mime, bytes) = decode_data(url.as_str())?;
            let name = match mime.as_str() {
                "text/html" | "application/xhtml+xml" => "page.html",
                "text/plain" => "page.txt",
                "image/png" => "image.png",
                "image/jpeg" => "image.jpg",
                "image/gif" => "image.gif",
                "image/webp" => "image.webp",
                "image/svg+xml" => "image.svg",
                "application/pdf" => "document.pdf",
                _ => "download",
            };
            Some((DownloadSource::Data(bytes), Some(name.to_owned())))
        }
        _ => None,
    }
}

/// The media type (lower case; `text/plain` when none is given) and bytes of a `data:` URL
/// (RFC 2397): base64 with the `;base64` flag, percent-escapes otherwise. `None` for bad base64.
pub fn decode_data(url: &str) -> Option<(String, Vec<u8>)> {
    let rest = url.strip_prefix("data:")?;
    let rest = rest.split('#').next().unwrap_or(rest);
    let (meta, data) = rest.split_once(',')?;
    let base64 = meta
        .rsplit_once(';')
        .is_some_and(|(_, flag)| flag.trim().eq_ignore_ascii_case("base64"));
    let mime = meta
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let mime = if mime.is_empty() {
        "text/plain".into()
    } else {
        mime
    };
    let bytes = if base64 {
        let unescaped = percent_decode(data);
        base64_decode(&unescaped)?
    } else {
        percent_decode(data)
    };
    Some((mime, bytes))
}

/// `%XX` escapes decoded; anything else is kept as it is.
fn percent_decode(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let hex = |b: u8| char::from(b).to_digit(16).map(|d| d as u8);
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let escaped = (bytes[i] == b'%')
            .then(|| Some(hex(*bytes.get(i + 1)?)? << 4 | hex(*bytes.get(i + 2)?)?))
            .flatten();
        match escaped {
            Some(byte) => {
                out.push(byte);
                i += 3;
            }
            None => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    out
}

/// Standard base64, whitespace ignored, padding optional; `None` for anything else.
fn base64_decode(text: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut acc, mut bits, mut padding) = (0u32, 0u32, 0usize);
    for &c in text.iter().filter(|c| !c.is_ascii_whitespace()) {
        let value = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => {
                padding += 1;
                continue;
            }
            _ => return None,
        };
        if padding > 0 {
            return None;
        }
        acc = acc << 6 | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    // A lone leftover sextet is no byte; padding may only complete a group.
    (bits < 6 && padding <= 2).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scroll_deltas() {
        let lines = |n| ScrollAmount::Lines(NonZeroU16::new(n).unwrap());
        let area = (800, 600);
        assert_eq!(
            scroll_delta(ScrollDirection::Down, lines(3), area),
            ScrollDelta::Wheel { x: 0, y: 120 }
        );
        assert_eq!(
            scroll_delta(ScrollDirection::Left, lines(1), area),
            ScrollDelta::Wheel { x: -40, y: 0 }
        );
        assert_eq!(
            scroll_delta(ScrollDirection::Up, ScrollAmount::Half, area),
            ScrollDelta::Pixels { x: 0.0, y: -300.0 }
        );
        assert_eq!(
            scroll_delta(ScrollDirection::Right, ScrollAmount::Page, area),
            ScrollDelta::Pixels { x: 800.0, y: 0.0 }
        );
    }
}
