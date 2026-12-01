//! The basic page actions (`sighurt_core::actions`): `page.copy`, `page.scroll`, `page.reload
//! hard`, Ctrl and the wheel, `page.open-clipboard`, links for other programs and the link a
//! text view focused. The core driven as the executable drives it, with a fake engine whose
//! views commit at once.

use std::collections::{BTreeMap, VecDeque};
use std::time::Instant;

use sighurt_api::commands::{Command, ScrollAmount, ScrollDirection};
use sighurt_api::engine::{EngineCapabilities, EngineCommand};
use sighurt_api::events::{EngineEvent, OpenDisposition};
use sighurt_api::geometry::SurfacePoint;
use sighurt_api::ids::{DocumentGeneration, RequestId, SeatId, ViewId};
use sighurt_api::input::{
    ButtonState, InputEvent, InputKind, Key, KeyEvent, Modifiers, PointerButton, PointerEvent,
    ScrollDelta,
};
use sighurt_api::keymap::{Action, Binding, Browser, Custom, Keys, Outcome};
use sighurt_api::services::{
    ClipboardData, DownloadSource, Selection, Service, ServiceError, ServiceReply, ServiceRequest,
    ServiceResult,
};
use sighurt_core::config::Config;
use sighurt_core::tabs::Content;
use sighurt_core::{update, BrowserEvent, BrowserState, Effect, Environment, OpenRequest};

struct Harness {
    state: BrowserState,
    now: Instant,
    views: BTreeMap<ViewId, (String, DocumentGeneration)>,
    seat: SeatId,
}

/// `y` copies the link of the tab shown, as the experience's `y f` does.
fn copy_link_keys() -> Keys {
    let copy = |browser: &dyn Browser| {
        let link = browser.tab(browser.active_tab()).and_then(|tab| tab.link);
        Outcome::run(
            link.map(|l| Command::ClipboardCopy(l.into()))
                .into_iter()
                .collect(),
        )
    };
    let mut keys = Keys::plain();
    keys.modes[0].bindings = vec![Binding {
        keys: "y".parse().unwrap(),
        when: Default::default(),
        action: Action::Custom(Custom::new("copy the link", copy)),
    }];
    keys
}

impl Harness {
    /// A browser showing `url` in the engine `engine` routes it to: `web` (copies, reloads past
    /// its cache) for http(s), or `plain` (neither) when `[engines] default` names it; with
    /// `extra` added to the configuration.
    fn start(default: &str, url: &str, extra: &str) -> Self {
        let web = EngineCapabilities {
            history_traversal: true,
            copy: true,
            reload_bypass_cache: true,
            ..EngineCapabilities::default()
        };
        let plain = EngineCapabilities {
            history_traversal: true,
            ..EngineCapabilities::default()
        };
        let env = Environment {
            engines: [
                ("web".into(), web.clone()),
                ("servo".into(), web),
                ("plain".into(), plain),
            ]
            .into(),
            keys: copy_link_keys(),
            ..Environment::default()
        };
        let text = format!(
            "version = 1\n[engines]\ndefault = \"{default}\"\n[input]\nkeymap = \"example\"\n{extra}"
        );
        let config = Config::parse(Some(&text), &env).unwrap();
        let mut h = Self {
            state: BrowserState::new(config, env),
            now: Instant::now(),
            views: BTreeMap::new(),
            seat: SeatId::next(),
        };
        h.apply(BrowserEvent::Start {
            session: None,
            open: vec![OpenRequest {
                input: url.into(),
                engine: None,
            }],
        });
        h
    }

    fn apply(&mut self, event: BrowserEvent) -> Vec<Effect> {
        let mut all = Vec::new();
        let mut queue = VecDeque::from([event]);
        while let Some(event) = queue.pop_front() {
            let effects = update(&mut self.state, event);
            for effect in &effects {
                queue.extend(self.answer(effect));
            }
            all.extend(effects);
            assert!(all.len() < 10_000, "the core and the engine never settle");
        }
        all
    }

    fn answer(&mut self, effect: &Effect) -> Vec<BrowserEvent> {
        let (view, events) = match effect {
            Effect::OpenView { view, engine, .. } => {
                let document = DocumentGeneration::next();
                self.views.insert(*view, (engine.clone(), document));
                (*view, vec![EngineEvent::ViewReady { view: *view }])
            }
            Effect::CloseView { view } => (*view, vec![EngineEvent::ViewClosed { view: *view }]),
            Effect::Engine {
                view,
                command: EngineCommand::Navigate { navigation, url },
            } => {
                let document = DocumentGeneration::next();
                self.views.get_mut(view).unwrap().1 = document;
                let commit = EngineEvent::NavigationCommitted {
                    view: *view,
                    navigation: *navigation,
                    url: url.clone(),
                    document,
                    history: None,
                };
                (*view, vec![commit])
            }
            _ => return Vec::new(),
        };
        let engine = self.views[&view].0.clone();
        events
            .into_iter()
            .map(|event| BrowserEvent::Engine {
                engine: engine.clone(),
                event,
                at: self.now,
            })
            .collect()
    }

    fn shown(&self) -> ViewId {
        let tab = self.state.tabs().nth(self.state.active()).unwrap();
        match tab.content {
            Content::View(view) => view,
            other => panic!("the active tab shows {other:?}"),
        }
    }

    fn engine(&mut self, event: EngineEvent) -> Vec<Effect> {
        let engine = self.views[&event.view().unwrap()].0.clone();
        self.apply(BrowserEvent::Engine {
            engine,
            event,
            at: self.now,
        })
    }

    fn command(&mut self, text: &str) -> Vec<Effect> {
        self.apply(BrowserEvent::Command(text.parse().unwrap()))
    }

    fn pointer(&mut self, kind: PointerEvent) -> Vec<Effect> {
        let view = self.shown();
        let event = InputEvent {
            seat: self.seat,
            kind: InputKind::Pointer(kind),
        };
        self.apply(BrowserEvent::Pointer {
            view,
            event,
            at: self.now,
        })
    }

    fn click(&mut self) -> Vec<Effect> {
        self.pointer(PointerEvent::Button {
            button: PointerButton::Left,
            state: ButtonState::Pressed,
            position: SurfacePoint { x: 5.0, y: 5.0 },
            modifiers: Modifiers::default(),
        })
    }

    fn wheel(&mut self, delta: ScrollDelta, control: bool) -> Vec<Effect> {
        self.pointer(PointerEvent::Scroll {
            delta,
            position: SurfacePoint { x: 10.0, y: 10.0 },
            modifiers: Modifiers {
                control,
                ..Modifiers::default()
            },
        })
    }

    /// The shown page asks for `service`.
    fn asks(&mut self, service: Service) -> (RequestId, Vec<Effect>) {
        let view = self.shown();
        let id = RequestId::next();
        let request = ServiceRequest {
            id,
            view,
            document: self.views[&view].1,
            origin: Some("https://a.test".into()),
            service,
        };
        (id, self.engine(EngineEvent::ServiceRequested(request)))
    }

    fn zoom(&self) -> f64 {
        self.state.tabs().nth(self.state.active()).unwrap().zoom
    }
}

fn write() -> Service {
    Service::ClipboardWrite {
        selection: Selection::Clipboard,
        items: vec![ClipboardData {
            mime_type: "text/plain".into(),
            data: b"selected".to_vec(),
        }],
    }
}

/// Whether `effects` perform request `id`.
fn performed(effects: &[Effect], id: RequestId) -> bool {
    effects
        .iter()
        .any(|e| matches!(e, Effect::Service { request, .. } if *request == id))
}

/// Whether `effects` refuse request `id` to its page.
fn refused(effects: &[Effect], id: RequestId) -> bool {
    effects.iter().any(|e| {
        matches!(e, Effect::Engine {
            command: EngineCommand::ResolveServiceRequest { request, result: Err(_) },
            ..
        } if *request == id)
    })
}

fn notices(effects: &[Effect]) -> Vec<&str> {
    effects
        .iter()
        .filter_map(|e| match e {
            Effect::Notice { message, .. } => Some(message.as_str()),
            _ => None,
        })
        .collect()
}

fn engine_commands(effects: &[Effect]) -> Vec<&EngineCommand> {
    effects
        .iter()
        .filter_map(|e| match e {
            Effect::Engine { command, .. } => Some(command),
            _ => None,
        })
        .collect()
}

#[test]
fn page_copy_asks_the_engine_and_lets_its_document_write_once() {
    let mut h = Harness::start("web", "https://a.test/", "");
    // No activation: a page's own write is refused.
    let (early, effects) = h.asks(write());
    assert!(refused(&effects, early), "{effects:?}");

    let effects = h.command("page.copy");
    assert!(
        engine_commands(&effects).contains(&&EngineCommand::Copy),
        "{effects:?}"
    );
    let (id, effects) = h.asks(write());
    assert!(performed(&effects, id), "{effects:?}");
    // Once.
    let (again, effects) = h.asks(write());
    assert!(refused(&effects, again), "{effects:?}");

    // A new document drops what page.copy allowed.
    h.command("page.copy");
    h.command("page.open https://b.test/");
    let (late, effects) = h.asks(write());
    assert!(refused(&effects, late), "{effects:?}");
}

#[test]
fn page_copy_in_an_engine_that_cant_is_a_notice() {
    let mut h = Harness::start("plain", "https://a.test/", "");
    let effects = h.command("page.copy");
    assert!(!engine_commands(&effects).contains(&&EngineCommand::Copy));
    assert_eq!(
        notices(&effects),
        ["plain can't copy the page's selection."]
    );
}

#[test]
fn hard_reload_bypasses_the_cache_where_the_engine_can() {
    let mut h = Harness::start("web", "https://a.test/", "");
    let effects = h.command("page.reload hard");
    let reloads: Vec<bool> = engine_commands(&effects)
        .into_iter()
        .filter_map(|c| match c {
            EngineCommand::Reload { bypass_cache, .. } => Some(*bypass_cache),
            _ => None,
        })
        .collect();
    assert_eq!(reloads, [true]);
    assert!(notices(&effects).is_empty());
    let effects = h.command("page.reload");
    assert!(engine_commands(&effects).iter().any(|c| matches!(
        c,
        EngineCommand::Reload {
            bypass_cache: false,
            ..
        }
    )));

    let mut h = Harness::start("plain", "https://a.test/", "");
    let effects = h.command("page.reload hard");
    assert!(engine_commands(&effects).iter().any(|c| matches!(
        c,
        EngineCommand::Reload {
            bypass_cache: false,
            ..
        }
    )));
    assert_eq!(
        notices(&effects),
        ["plain can't reload past its cache: this was a normal reload."]
    );
}

#[test]
fn page_scroll_scrolls_at_the_pointer_or_presses_home_and_end() {
    let mut h = Harness::start("web", "https://a.test/", "");
    let view = h.shown();
    let scrolls =
        |effects: &[Effect]| -> Vec<(ViewId, ScrollDirection, ScrollAmount, Option<SurfacePoint>)> {
            effects
                .iter()
                .filter_map(|e| match e {
                    Effect::Scroll {
                        view,
                        direction,
                        amount,
                        at,
                        ..
                    } => Some((*view, *direction, *amount, *at)),
                    _ => None,
                })
                .collect()
        };
    let effects = h.command("page.scroll down half");
    assert_eq!(
        scrolls(&effects),
        [(view, ScrollDirection::Down, ScrollAmount::Half, None)]
    );
    let at = SurfacePoint { x: 30.0, y: 40.0 };
    h.pointer(PointerEvent::Motion {
        position: at,
        modifiers: Modifiers::default(),
    });
    let effects = h.command("page.scroll left 3");
    assert_eq!(scrolls(&effects).len(), 1);
    assert_eq!(scrolls(&effects)[0].3, Some(at));
    h.pointer(PointerEvent::Leave);
    assert_eq!(scrolls(&h.command("page.scroll up page"))[0].3, None);

    // Top and bottom are Home and End, pressed and released.
    let effects = h.command("page.scroll top");
    let keys: Vec<(String, ButtonState)> = engine_commands(&effects)
        .into_iter()
        .filter_map(|c| match c {
            EngineCommand::Input(InputEvent {
                kind:
                    InputKind::Key(KeyEvent {
                        key: Key::Named(name),
                        state,
                        ..
                    }),
                ..
            }) => Some((name.clone(), *state)),
            _ => None,
        })
        .collect();
    assert_eq!(
        keys,
        [
            ("Home".to_owned(), ButtonState::Pressed),
            ("Home".to_owned(), ButtonState::Released)
        ]
    );

    // With the address line focused, the page has no keyboard: nothing scrolls.
    h.command("location.focus");
    assert!(scrolls(&h.command("page.scroll down")).is_empty());
}

#[test]
fn ctrl_and_the_wheel_zoom_and_never_reach_the_page() {
    let mut h = Harness::start("web", "https://a.test/", "");
    assert_eq!(h.zoom(), 1.0);
    let effects = h.wheel(ScrollDelta::Wheel { x: 0, y: -120 }, true);
    assert_eq!(h.zoom(), 1.1);
    let sent = engine_commands(&effects)
        .into_iter()
        .any(|c| matches!(c, EngineCommand::Input(_)));
    assert!(!sent, "{effects:?}");
    // A high-resolution wheel adds up to a notch.
    h.wheel(ScrollDelta::Wheel { x: 0, y: 60 }, true);
    assert_eq!(h.zoom(), 1.1);
    h.wheel(ScrollDelta::Wheel { x: 0, y: 60 }, true);
    assert_eq!(h.zoom(), 1.0);
    // A touchpad: 60 pixels a step.
    h.wheel(ScrollDelta::Pixels { x: 0.0, y: 130.0 }, true);
    assert_eq!(h.zoom(), 0.8);
    // Without Ctrl it is the page's scrolling.
    let effects = h.wheel(ScrollDelta::Wheel { x: 0, y: 120 }, false);
    assert!(engine_commands(&effects)
        .iter()
        .any(|c| matches!(c, EngineCommand::Input(_))));
    assert_eq!(h.zoom(), 0.8);

    // "" leaves Ctrl and the wheel to the page.
    let mut h = Harness::start(
        "web",
        "https://a.test/",
        "[input.buttons]\nctrl-wheel-up = \"\"\n",
    );
    let effects = h.wheel(ScrollDelta::Wheel { x: 0, y: -120 }, true);
    assert_eq!(h.zoom(), 1.0);
    assert!(engine_commands(&effects)
        .iter()
        .any(|c| matches!(c, EngineCommand::Input(_))));
    // The other direction keeps its default.
    h.wheel(ScrollDelta::Wheel { x: 0, y: 120 }, true);
    assert_eq!(h.zoom(), 0.9);
}

/// The clipboard read `effects` ask for.
fn read(effects: &[Effect]) -> RequestId {
    let reads: Vec<RequestId> = effects
        .iter()
        .filter_map(|e| match e {
            Effect::ReadClipboard { request, limit } => {
                assert_eq!(*limit, sighurt_core::actions::MAX_OPEN_TEXT + 1);
                Some(*request)
            }
            _ => None,
        })
        .collect();
    assert_eq!(reads.len(), 1, "{effects:?}");
    reads[0]
}

fn clipboard(text: &[u8]) -> ServiceResult {
    Ok(ServiceReply::Clipboard(ClipboardData {
        mime_type: "text/plain".into(),
        data: text.to_vec(),
    }))
}

fn navigations(effects: &[Effect]) -> Vec<&str> {
    engine_commands(effects)
        .into_iter()
        .filter_map(|c| match c {
            EngineCommand::Navigate { url, .. } => Some(url.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn the_clipboards_text_opens_here_or_in_a_new_tab() {
    let mut h = Harness::start("web", "https://a.test/", "");
    let request = read(&h.command("page.open-clipboard"));
    let effects = h.apply(BrowserEvent::ServiceDone {
        request,
        result: clipboard(b"  https://b.test/x\n"),
    });
    assert_eq!(navigations(&effects), ["https://b.test/x"]);
    assert_eq!(h.state.tabs().count(), 1);

    let request = read(&h.command("tab.open-clipboard"));
    let effects = h.apply(BrowserEvent::ServiceDone {
        request,
        result: clipboard(b"\thttps://c.test/\r\n"),
    });
    assert_eq!(h.state.tabs().count(), 2);
    assert_eq!(navigations(&effects), ["https://c.test/"]);

    // An answer to a read that is not the one waiting does nothing.
    let stale = read(&h.command("page.open-clipboard"));
    let mut request = read(&h.command("page.open-clipboard"));
    let effects = h.apply(BrowserEvent::ServiceDone {
        request: stale,
        result: clipboard(b"https://d.test/"),
    });
    assert!(navigations(&effects).is_empty());

    for (result, notice) in [
        (
            Err(ServiceError::Failed("no text".into())),
            "The clipboard has no text to open.",
        ),
        (clipboard(b" \n\t "), "The clipboard has no text to open."),
        (clipboard(b"\xff\xfe"), "The clipboard has no text to open."),
        (
            clipboard(&[b'a'; 8 * 1024 + 1]),
            "The clipboard's text is over 8192 bytes: too long to open as an address.",
        ),
    ] {
        let effects = h.apply(BrowserEvent::ServiceDone { request, result });
        assert_eq!(notices(&effects), [notice]);
        assert!(navigations(&effects).is_empty());
        request = read(&h.command("page.open-clipboard"));
    }
}

/// The page shown hands over `url`, as Servo and WPE WebKit do with a link to a scheme they
/// don't load.
fn hands_over(h: &mut Harness, url: &str) -> Vec<Effect> {
    let view = h.shown();
    let document = h.views[&view].1;
    h.engine(EngineEvent::OpenRequested {
        view,
        document,
        url: url.into(),
        disposition: OpenDisposition::CurrentView,
    })
}

fn external(effects: &[Effect]) -> Vec<&str> {
    effects
        .iter()
        .filter_map(|e| match e {
            Effect::Service {
                service: Service::OpenExternal { url },
                ..
            } => Some(url.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn links_for_other_programs_go_to_the_desktop_after_a_click() {
    let mut h = Harness::start("web", "https://a.test/", "");
    // Without a click: a notice, and nothing opens.
    let effects = hands_over(&mut h, "mailto:someone@example.com");
    assert!(external(&effects).is_empty());
    assert_eq!(notices(&effects).len(), 1, "{effects:?}");
    assert!(notices(&effects)[0].contains("in another program"));

    h.click();
    let effects = hands_over(&mut h, "mailto:someone@example.com");
    assert_eq!(external(&effects), ["mailto:someone@example.com"]);
    // The click is used up.
    assert!(external(&hands_over(&mut h, "tel:+461234")).is_empty());
    h.click();
    assert_eq!(
        external(&hands_over(&mut h, "tel:+461234")),
        ["tel:+461234"]
    );

    // What the desktop must never get stays the error it was, click or not.
    for url in ["smb://server/share", "ssh://host", "javascript:alert(1)"] {
        h.click();
        assert!(external(&hands_over(&mut h, url)).is_empty(), "{url}");
    }
    // A failed hand-over says so; a good one says nothing.
    h.click();
    let effects = hands_over(&mut h, "mailto:x@example.com");
    let request = effects
        .iter()
        .find_map(|e| match e {
            Effect::Service { request, .. } => Some(*request),
            _ => None,
        })
        .unwrap();
    let effects = h.apply(BrowserEvent::ServiceDone {
        request,
        result: Err(ServiceError::Failed("no handler".into())),
    });
    assert_eq!(
        notices(&effects),
        ["Couldn't open mailto:x@example.com in another program: no handler"]
    );

    // A scheme an engine is routed to opens there, as before.
    let mut h = Harness::start(
        "web",
        "https://a.test/",
        "[routing.web]\nschemes = [\"gopher\"]\n",
    );
    h.click();
    let effects = hands_over(&mut h, "gopher://a.test/");
    assert!(external(&effects).is_empty());
    assert_eq!(navigations(&effects), ["gopher://a.test/"]);
}

#[test]
fn the_link_a_text_view_focuses_is_the_one_a_keymap_reads() {
    let mut h = Harness::start("web", "https://a.test/", "");
    let view = h.shown();
    let document = h.views[&view].1;
    let copies = |effects: &[Effect]| -> Vec<String> {
        effects
            .iter()
            .filter_map(|e| match e {
                Effect::ClipboardWrite(text) => Some(text.clone()),
                _ => None,
            })
            .collect()
    };
    let y = KeyEvent {
        code: sighurt_api::input::KeyCode(21),
        key: Key::Character("y".into()),
        state: ButtonState::Pressed,
        repeat: false,
        modifiers: Modifiers::default(),
        consumed: Modifiers::default(),
        text: Some("y".into()),
    };
    let press = |h: &mut Harness| {
        let event = InputEvent {
            seat: h.seat,
            kind: InputKind::Key(y.clone()),
        };
        h.apply(BrowserEvent::Keyboard { event, at: h.now })
    };
    assert!(copies(&press(&mut h)).is_empty());
    h.apply(BrowserEvent::LinkFocused {
        view,
        document,
        link: Some("https://a.test/next".into()),
    });
    assert_eq!(copies(&press(&mut h)), ["https://a.test/next"]);
    // Another document's link, and what is no link, are not taken.
    h.apply(BrowserEvent::LinkFocused {
        view,
        document: DocumentGeneration::next(),
        link: Some("https://evil.test/".into()),
    });
    assert_eq!(copies(&press(&mut h)), ["https://a.test/next"]);
    h.apply(BrowserEvent::LinkFocused {
        view,
        document,
        link: Some("javascript:alert(1)".into()),
    });
    assert!(copies(&press(&mut h)).is_empty());
}

fn downloads(effects: &[Effect]) -> Vec<(RequestId, &DownloadSource, Option<&str>)> {
    effects
        .iter()
        .filter_map(|e| match e {
            Effect::Service {
                request,
                service:
                    Service::Download {
                        source,
                        suggested_name,
                    },
                ..
            } => Some((*request, source, suggested_name.as_deref())),
            _ => None,
        })
        .collect()
}

#[test]
fn page_save_downloads_the_committed_address_as_the_users_own_request() {
    let mut h = Harness::start("web", "https://a.test/docs/intro?x=1#top", "");
    // No click in the page, and the page throttle is not its: two in a row both go ahead.
    for _ in 0..2 {
        let effects = h.command("page.save");
        let saves = downloads(&effects);
        assert_eq!(saves.len(), 1, "{effects:?}");
        assert_eq!(
            saves[0].1,
            &DownloadSource::Url("https://a.test/docs/intro?x=1#top".into())
        );
        assert_eq!(saves[0].2, None);
        assert!(notices(&effects).is_empty());
    }
    // The page moved on: its new address, not the first.
    h.command("page.open https://b.test/");
    let effects = h.command("page.save");
    assert_eq!(
        downloads(&effects)[0].1,
        &DownloadSource::Url("https://b.test/".into())
    );
}

#[test]
fn page_save_in_the_middle_of_a_load_saves_the_committed_document() {
    let mut h = Harness::start("web", "https://a.test/", "");
    let view = h.shown();
    h.engine(EngineEvent::LoadingChanged {
        view,
        loading: true,
    });
    let effects = h.command("page.save");
    assert_eq!(
        downloads(&effects)[0].1,
        &DownloadSource::Url("https://a.test/".into())
    );
}

#[test]
fn page_save_of_a_data_page_is_its_bytes() {
    let mut h = Harness::start("web", "data:text/html;base64,PHA+aGk8L3A+", "");
    let effects = h.command("page.save");
    let saves = downloads(&effects);
    assert_eq!(saves.len(), 1, "{effects:?} {:?}", notices(&effects));
    assert_eq!(saves[0].1, &DownloadSource::Data(b"<p>hi</p>".to_vec()));
    assert_eq!(saves[0].2, Some("page.html"));

    let mut h = Harness::start("web", "data:text/plain;charset=utf-8,a%20b%0Ac#frag", "");
    let effects = h.command("page.save");
    let saves = downloads(&effects);
    assert_eq!(saves[0].1, &DownloadSource::Data(b"a b\nc".to_vec()));
    assert_eq!(saves[0].2, Some("page.txt"));

    // Bad base64 is nothing to save, not a half file.
    let mut h = Harness::start("web", "data:text/html;base64,@@@", "");
    let effects = h.command("page.save");
    assert!(downloads(&effects).is_empty());
    assert_eq!(notices(&effects), ["There is nothing to save here."]);
}

#[test]
fn page_save_has_nothing_to_save_on_other_pages() {
    for address in [
        "file:///tmp/x.html",
        "about:blank",
        "blob:https://a.test/1234",
        "sig://help",
        "sig://home",
    ] {
        let mut h = Harness::start("web", address, "");
        let effects = h.command("page.save");
        assert!(downloads(&effects).is_empty(), "{address}: {effects:?}");
        assert_eq!(
            notices(&effects),
            ["There is nothing to save here."],
            "{address}"
        );
    }
}

#[test]
fn a_page_save_that_fails_says_so_and_a_good_one_says_nothing() {
    let mut h = Harness::start("web", "https://a.test/", "");
    let effects = h.command("page.save");
    let (request, ..) = downloads(&effects)[0];
    let effects = h.apply(BrowserEvent::ServiceDone {
        request,
        result: Ok(ServiceReply::Done),
    });
    assert!(notices(&effects).is_empty());

    let effects = h.command("page.save");
    let (request, ..) = downloads(&effects)[0];
    let effects = h.apply(BrowserEvent::ServiceDone {
        request,
        result: Err(ServiceError::Failed("no folder".into())),
    });
    assert_eq!(notices(&effects), ["Couldn't save the page: no folder"]);
    // The answer is the core's own: it goes to no page.
    assert!(!effects.iter().any(|e| matches!(
        e,
        Effect::Engine {
            command: EngineCommand::ResolveServiceRequest { .. },
            ..
        }
    )));
}
