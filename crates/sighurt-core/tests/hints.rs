//! Link hints (`page.hint`, docs/rewrite/hints-2026-11-29.md §1 and §3): the core's hint mode
//! driven as the executable drives it, with a fake engine whose views commit at once. Owns
//! the tests of starting, answering, labelling, typing, acting and every way out of hint mode.
//! Must not own anything about finding targets (engines, frontends) or drawing labels.

use std::collections::{BTreeMap, VecDeque};
use std::time::Instant;

use sighurt_api::commands::HintAction;
use sighurt_api::engine::{EngineCapabilities, EngineCommand, EngineError};
use sighurt_api::events::{EngineEvent, OpenDisposition};
use sighurt_api::geometry::{SurfacePoint, SurfaceRect};
use sighurt_api::hints::{HintKind, HintTarget, HintTargets};
use sighurt_api::ids::{DocumentGeneration, NavigationId, RequestId, SeatId, TabId, ViewId};
use sighurt_api::input::{
    ButtonState, FocusEvent, InputEvent, InputKind, Key, KeyCode, KeyEvent, KeyboardFocus,
    Modifiers, PointerButton, PointerEvent, ScrollDelta,
};
use sighurt_api::keymap::{Action, Binding, Keys, When};
use sighurt_api::semantic::{NodeId, SemanticAction};
use sighurt_core::config::Config;
use sighurt_core::hints::HintSource;
use sighurt_core::tabs::Content;
use sighurt_core::{
    update, BrowserEvent, BrowserState, Effect, Environment, Frontend, OpenRequest,
};

// ── The harness ───────────────────────────────────────────────────────────────────────────

/// Keys as an experience would bind some: `j` and `z` send keys to the page, Ctrl+T and F5
/// open a tab. Every other key passes (`Keys::plain`'s one mode, `default`).
fn keys() -> Keys {
    let mut keys = Keys::plain();
    let bind = |keys: &str, command: &str| Binding {
        keys: keys.parse().unwrap(),
        when: When::default(),
        action: Action::Run(vec![command.parse().unwrap()]),
    };
    keys.modes[0].bindings = vec![
        bind("j", "page.send-key ArrowDown"),
        bind("z", "page.send-key ArrowUp"),
        bind("ctrl-t", "tab.new https://ctrl-t.test/"),
        bind("f5", "tab.new https://f5.test/"),
    ];
    keys
}

fn environment() -> Environment {
    let hinting = EngineCapabilities {
        semantics: true,
        hints: true,
        fullscreen: true,
        history_traversal: true,
        ..EngineCapabilities::default()
    };
    Environment {
        engines: [
            ("servo".into(), hinting),
            ("plain".into(), EngineCapabilities::default()),
        ]
        .into(),
        keys: keys(),
        frontend: Frontend::Gui,
        ..Environment::default()
    }
}

struct Harness {
    state: BrowserState,
    now: Instant,
    /// Each view's engine and current document.
    views: BTreeMap<ViewId, (String, DocumentGeneration)>,
    seat: SeatId,
    /// While set, the fake engine commits no navigation.
    hold: bool,
    /// The request of the latest `Effect::Hints`.
    request: Option<RequestId>,
}

impl Harness {
    fn with_config(config: &str, urls: &[&str]) -> Self {
        let env = environment();
        let text = format!("version = 1\n[input]\nkeymap = \"example\"\n{config}");
        let config = Config::parse(Some(&text), &env).unwrap();
        let mut h = Self {
            state: BrowserState::new(config, env),
            now: Instant::now(),
            views: BTreeMap::new(),
            seat: SeatId::next(),
            hold: false,
            request: None,
        };
        h.apply(BrowserEvent::Start {
            session: None,
            open: urls
                .iter()
                .map(|url| OpenRequest {
                    input: (*url).into(),
                    engine: None,
                })
                .collect(),
        });
        h.apply(BrowserEvent::Command("tab.select 1".parse().unwrap()));
        h
    }

    /// A browser showing a tab for each of `urls`, the first selected, on the servo engine
    /// that has hints.
    fn start(urls: &[&str]) -> Self {
        Self::with_config("", urls)
    }

    /// One tab on the engine that has no hints.
    fn plain(url: &str) -> Self {
        let mut h = Self::start(&[]);
        h.apply(BrowserEvent::Open(OpenRequest {
            input: url.into(),
            engine: Some("plain".into()),
        }));
        h
    }

    fn apply(&mut self, event: BrowserEvent) -> Vec<Effect> {
        let mut all = Vec::new();
        let mut queue = VecDeque::from([event]);
        while let Some(event) = queue.pop_front() {
            let effects = update(&mut self.state, event);
            for effect in &effects {
                if let Effect::Hints { request, .. } = effect {
                    self.request = Some(*request);
                }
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
            } if !self.hold => {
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

    fn tab_count(&self) -> usize {
        self.state.tabs().count()
    }

    fn view_of(&self, index: usize) -> ViewId {
        match self.state.tabs().nth(index).unwrap().content {
            Content::View(view) => view,
            other => panic!("tab {index} shows {other:?}"),
        }
    }

    fn tab_id(&self, index: usize) -> TabId {
        self.state.tabs().nth(index).unwrap().id
    }

    /// The view the active tab shows.
    fn shown(&self) -> ViewId {
        self.view_of(self.state.active())
    }

    fn document(&self, view: ViewId) -> DocumentGeneration {
        self.views[&view].1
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

    fn input(&mut self, kind: InputKind) -> Vec<Effect> {
        let event = InputEvent {
            seat: self.seat,
            kind,
        };
        self.apply(BrowserEvent::Keyboard {
            event,
            at: self.now,
        })
    }

    fn key(&mut self, key: KeyEvent) -> Vec<Effect> {
        self.input(InputKind::Key(key))
    }

    /// Types `text` one character at a time (press and release), returning every effect.
    fn type_str(&mut self, text: &str) -> Vec<Effect> {
        let mut all = Vec::new();
        for c in text.chars() {
            all.extend(self.key(press(c)));
            all.extend(self.key(release(c)));
        }
        all
    }

    /// `page.hint` (or `page.hint tab`, `page.hint copy`), in the shown page. Returns the
    /// effects and, when the core asked, the request.
    fn hint(&mut self, command: &str) -> (Vec<Effect>, Option<RequestId>) {
        let effects = self.command(command);
        let request = effects.iter().find_map(|e| match e {
            Effect::Hints { request, .. } => Some(*request),
            _ => None,
        });
        (effects, request)
    }

    /// Starts hint mode and has the shown page's engine answer with `targets`.
    fn hinting(&mut self, command: &str, targets: Vec<HintTarget>) -> RequestId {
        let (effects, request) = self.hint(command);
        let request = request.unwrap_or_else(|| panic!("no request: {effects:?}"));
        let effects = self.answer_with(request, targets);
        assert!(self.state.hints().is_some(), "{effects:?}");
        request
    }

    fn answer_with(&mut self, request: RequestId, targets: Vec<HintTarget>) -> Vec<Effect> {
        self.engine_answer(
            self.shown(),
            request,
            HintTargets {
                targets,
                truncated: false,
            },
        )
    }

    fn engine_answer(
        &mut self,
        view: ViewId,
        request: RequestId,
        targets: HintTargets,
    ) -> Vec<Effect> {
        let document = self.document(view);
        self.engine(EngineEvent::HintTargets {
            view,
            document,
            request,
            targets,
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

    fn pointer(&mut self, event: PointerEvent) -> Vec<Effect> {
        let view = self.shown();
        let event = InputEvent {
            seat: self.seat,
            kind: InputKind::Pointer(event),
        };
        self.apply(BrowserEvent::Pointer {
            view,
            event,
            at: self.now,
        })
    }

    fn typed(&self) -> String {
        self.state.hints().unwrap().typed().to_owned()
    }

    fn on(&self) -> bool {
        self.state.hints().is_some()
    }
}

// ── Events and effects ────────────────────────────────────────────────────────────────────

fn press(c: char) -> KeyEvent {
    KeyEvent {
        code: KeyCode(30 + c as u32 % 20),
        key: Key::Character(c.to_string()),
        state: ButtonState::Pressed,
        repeat: false,
        modifiers: Modifiers::default(),
        consumed: Modifiers::default(),
        text: Some(c.to_string()),
    }
}

fn release(c: char) -> KeyEvent {
    KeyEvent {
        state: ButtonState::Released,
        text: None,
        ..press(c)
    }
}

fn repeat(c: char) -> KeyEvent {
    KeyEvent {
        repeat: true,
        ..press(c)
    }
}

/// Shift and the character: what a layout gives for an upper-case letter.
fn shifted(c: char) -> KeyEvent {
    let shift = Modifiers {
        shift: true,
        ..Modifiers::default()
    };
    let upper = c.to_ascii_uppercase();
    KeyEvent {
        key: Key::Character(upper.to_string()),
        modifiers: shift,
        consumed: shift,
        text: Some(upper.to_string()),
        ..press(c)
    }
}

fn named(name: &str, code: u32, modifiers: Modifiers) -> KeyEvent {
    KeyEvent {
        code: KeyCode(code),
        key: Key::Named(name.into()),
        state: ButtonState::Pressed,
        repeat: false,
        modifiers,
        consumed: Modifiers::default(),
        text: None,
    }
}

fn plain_named(name: &str, code: u32) -> KeyEvent {
    named(name, code, Modifiers::default())
}

fn ctrl_t() -> KeyEvent {
    let ctrl = Modifiers {
        control: true,
        ..Modifiers::default()
    };
    KeyEvent {
        key: Key::Character("t".into()),
        modifiers: ctrl,
        text: None,
        ..press('t')
    }
}

fn target(node: u64, kind: HintKind, href: Option<&str>) -> HintTarget {
    HintTarget {
        node: NodeId(node),
        rect: SurfaceRect::default(),
        kind,
        href: href.map(str::to_owned),
    }
}

/// `n` links to `https://t.test/<i>`, nodes 1 to `n`.
fn links(n: u64) -> Vec<HintTarget> {
    (1..=n)
        .map(|i| target(i, HintKind::Link, Some(&format!("https://t.test/{i}"))))
        .collect()
}

/// `n` buttons, nodes 1 to `n`.
fn buttons(n: u64) -> Vec<HintTarget> {
    (1..=n).map(|i| target(i, HintKind::Button, None)).collect()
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

fn hint_requests(effects: &[Effect]) -> usize {
    effects
        .iter()
        .filter(|e| matches!(e, Effect::Hints { .. }))
        .count()
}

/// The semantic actions `effects` send to a page.
fn semantics(effects: &[Effect]) -> Vec<SemanticAction> {
    effects
        .iter()
        .filter_map(|e| match e {
            Effect::Engine {
                command: EngineCommand::Semantic { action, .. },
                ..
            } => Some(action.clone()),
            _ => None,
        })
        .collect()
}

/// Anything handed to an engine but a hint's own request: no key, no action.
fn engine_traffic(effects: &[Effect]) -> Vec<&EngineCommand> {
    effects
        .iter()
        .filter_map(|e| match e {
            Effect::Engine { command, .. } => Some(command),
            _ => None,
        })
        .collect()
}

fn inputs(effects: &[Effect]) -> usize {
    engine_traffic(effects)
        .iter()
        .filter(|c| matches!(c, EngineCommand::Input(_)))
        .count()
}

fn notice_with(effects: &[Effect], text: &str) -> bool {
    notices(effects).iter().any(|n| n.contains(text))
}

// ── Starting ──────────────────────────────────────────────────────────────────────────────

#[test]
fn page_hint_asks_for_the_shown_documents_targets() {
    let mut h = Harness::start(&["https://a.test/"]);
    let view = h.shown();
    let document = h.document(view);
    let (effects, request) = h.hint("page.hint");
    assert_eq!(hint_requests(&effects), 1, "{effects:?}");
    assert!(effects.iter().any(|e| matches!(e,
        Effect::Hints { view: v, request: r, document: d }
            if *v == view && Some(*r) == request && *d == document)));
    let hints = h.state.hints().expect("hint mode is on while waiting");
    assert_eq!(hints.view(), view);
    assert_eq!(hints.document(), document);
    assert_eq!(hints.action(), HintAction::Follow);
    assert_eq!(hints.source(), None);
    assert!(hints.labels().is_empty());
}

#[test]
fn the_actions_are_the_commands() {
    let mut h = Harness::start(&["https://a.test/"]);
    for (command, action) in [
        ("page.hint", HintAction::Follow),
        ("page.hint follow", HintAction::Follow),
        ("page.hint tab", HintAction::Tab),
        ("page.hint copy", HintAction::Copy),
    ] {
        let (_, request) = h.hint(command);
        assert!(request.is_some(), "{command}");
        assert_eq!(h.state.hints().unwrap().action(), action, "{command}");
    }
    assert!("page.hint nonsense"
        .parse::<sighurt_api::commands::Command>()
        .is_err());
}

#[test]
fn a_tab_that_shows_no_page_says_so() {
    let mut h = Harness::start(&[]);
    let (effects, request) = h.hint("page.hint");
    assert_eq!(request, None, "{effects:?}");
    assert!(!h.on());
    assert_eq!(notices(&effects).len(), 1, "{effects:?}");
}

#[test]
fn a_page_not_committed_yet_says_so() {
    let mut h = Harness::start(&[]);
    h.hold = true;
    h.apply(BrowserEvent::Open(OpenRequest {
        input: "https://slow.test/".into(),
        engine: None,
    }));
    let (effects, request) = h.hint("page.hint");
    assert_eq!(request, None, "{effects:?}");
    assert!(!h.on());
    assert_eq!(notices(&effects).len(), 1, "{effects:?}");
}

#[test]
fn an_unfocused_window_starts_nothing() {
    let mut h = Harness::start(&["https://a.test/"]);
    h.input(InputKind::Focus(FocusEvent::Deactivated));
    let (effects, request) = h.hint("page.hint");
    assert_eq!(request, None, "{effects:?}");
    assert!(!h.on());
    h.input(InputKind::Focus(FocusEvent::Activated));
    assert!(h.hint("page.hint").1.is_some());
}

#[test]
fn the_chrome_having_the_keyboard_starts_nothing() {
    let mut h = Harness::start(&["https://a.test/"]);
    h.apply(BrowserEvent::Focus(KeyboardFocus::Chrome));
    let (effects, request) = h.hint("page.hint");
    assert_eq!(request, None, "{effects:?}");
    assert!(!h.on());
    assert_eq!(notices(&effects).len(), 1, "{effects:?}");
}

#[test]
fn a_second_page_hint_replaces_the_first() {
    let mut h = Harness::start(&["https://a.test/"]);
    let (_, first) = h.hint("page.hint");
    let (_, second) = h.hint("page.hint tab");
    assert_ne!(first, second);
    assert_eq!(h.state.hints().unwrap().action(), HintAction::Tab);
    // The first request's answer is stale now.
    h.answer_with(first.unwrap(), links(3));
    assert_eq!(h.state.hints().unwrap().source(), None);
    h.answer_with(second.unwrap(), links(3));
    assert_eq!(h.state.hints().unwrap().source(), Some(HintSource::Engine));
    assert_eq!(h.state.hints().unwrap().labels().len(), 3);
}

#[test]
fn a_second_page_hint_after_the_answer_starts_again() {
    let mut h = Harness::start(&["https://a.test/"]);
    h.hinting("page.hint", links(3));
    let (_, second) = h.hint("page.hint");
    assert!(second.is_some());
    assert_eq!(h.state.hints().unwrap().source(), None);
    assert!(h.state.hints().unwrap().labels().is_empty());
}

// ── Answers ───────────────────────────────────────────────────────────────────────────────

#[test]
fn an_engines_answer_gives_labels() {
    let mut h = Harness::start(&["https://a.test/"]);
    h.hinting("page.hint", links(3));
    let hints = h.state.hints().unwrap();
    assert_eq!(hints.source(), Some(HintSource::Engine));
    let labels: Vec<&str> = hints.labels().iter().map(|l| l.text.as_str()).collect();
    assert_eq!(labels, ["a", "s", "d"]);
    let nodes: Vec<u64> = hints.labels().iter().map(|l| l.target.node.0).collect();
    assert_eq!(nodes, [1, 2, 3]);
    assert_eq!(hints.matching().count(), 3);
    assert_eq!(hints.typed(), "");
}

#[test]
fn a_stale_request_is_ignored() {
    let mut h = Harness::start(&["https://a.test/"]);
    let (_, request) = h.hint("page.hint");
    let stale = RequestId::next();
    assert_ne!(Some(stale), request);
    h.answer_with(stale, links(3));
    assert_eq!(h.state.hints().unwrap().source(), None);
    // A request from before hint mode began, too.
    h.answer_with(request.unwrap(), links(3));
    assert!(h.state.hints().unwrap().source().is_some());
}

#[test]
fn an_answer_is_taken_once() {
    let mut h = Harness::start(&["https://a.test/"]);
    let request = h.hinting("page.hint", links(3));
    h.answer_with(request, links(20));
    assert_eq!(h.state.hints().unwrap().labels().len(), 3);
}

#[test]
fn an_answer_for_another_view_is_ignored() {
    let mut h = Harness::start(&["https://a.test/", "https://b.test/"]);
    let (_, request) = h.hint("page.hint");
    let other = h.view_of(1);
    h.engine_answer(
        other,
        request.unwrap(),
        HintTargets {
            targets: links(3),
            truncated: false,
        },
    );
    assert_eq!(h.state.hints().unwrap().source(), None);
}

#[test]
fn an_answer_for_another_document_is_ignored() {
    let mut h = Harness::start(&["https://a.test/"]);
    let (_, request) = h.hint("page.hint");
    let view = h.shown();
    h.engine(EngineEvent::HintTargets {
        view,
        document: DocumentGeneration::next(),
        request: request.unwrap(),
        targets: HintTargets {
            targets: links(3),
            truncated: false,
        },
    });
    assert_eq!(h.state.hints().unwrap().source(), None);
}

#[test]
fn an_answer_nobody_asked_for_starts_nothing() {
    let mut h = Harness::start(&["https://a.test/", "https://b.test/"]);
    for index in [0, 1] {
        let view = h.view_of(index);
        let effects = h.engine_answer(
            view,
            RequestId::next(),
            HintTargets {
                targets: links(3),
                truncated: false,
            },
        );
        assert!(!h.on(), "{effects:?}");
        assert!(engine_traffic(&effects).is_empty());
    }
}

#[test]
fn the_frontends_answer_is_the_frontends() {
    let mut h = Harness::start(&["https://a.test/"]);
    let (_, request) = h.hint("page.hint");
    let view = h.shown();
    h.apply(BrowserEvent::HintTargets {
        view,
        request: request.unwrap(),
        targets: Some(HintTargets {
            targets: links(3),
            truncated: false,
        }),
    });
    let hints = h.state.hints().unwrap();
    assert_eq!(hints.source(), Some(HintSource::Frontend));
    assert_eq!(hints.labels().len(), 3);
}

#[test]
fn a_frontends_answer_for_a_stale_request_or_other_view_is_ignored() {
    let mut h = Harness::start(&["https://a.test/", "https://b.test/"]);
    let (_, request) = h.hint("page.hint");
    let view = h.shown();
    let answer = |view, request, h: &mut Harness| {
        h.apply(BrowserEvent::HintTargets {
            view,
            request,
            targets: Some(HintTargets {
                targets: links(3),
                truncated: false,
            }),
        })
    };
    answer(view, RequestId::next(), &mut h);
    assert_eq!(h.state.hints().unwrap().source(), None);
    let other = h.view_of(1);
    answer(other, request.unwrap(), &mut h);
    assert_eq!(h.state.hints().unwrap().source(), None);
}

#[test]
fn nobody_who_can_answer_is_a_notice() {
    let mut h = Harness::start(&["https://a.test/"]);
    let (_, request) = h.hint("page.hint");
    let view = h.shown();
    let effects = h.apply(BrowserEvent::HintTargets {
        view,
        request: request.unwrap(),
        targets: None,
    });
    assert!(!h.on());
    assert!(
        notice_with(&effects, "can't show link hints."),
        "{effects:?}"
    );
}

#[test]
fn the_notice_names_the_engine() {
    let mut h = Harness::plain("https://p.test/");
    let (effects, request) = h.hint("page.hint");
    // The core asks; it is the runtime that finds nobody able.
    assert!(request.is_some(), "{effects:?}");
    let view = h.shown();
    let effects = h.apply(BrowserEvent::HintTargets {
        view,
        request: request.unwrap(),
        targets: None,
    });
    assert!(
        notice_with(&effects, "plain can't show link hints."),
        "{effects:?}"
    );
    assert!(!h.on());
}

#[test]
fn an_empty_answer_is_a_notice() {
    let mut h = Harness::start(&["https://a.test/"]);
    let (_, request) = h.hint("page.hint");
    let effects = h.answer_with(request.unwrap(), Vec::new());
    assert!(!h.on());
    assert!(notice_with(&effects, "Nothing to click"), "{effects:?}");
}

#[test]
fn tab_and_copy_without_links_are_a_notice() {
    for command in ["page.hint tab", "page.hint copy"] {
        let mut h = Harness::start(&["https://a.test/"]);
        let (_, request) = h.hint(command);
        // Buttons and a link with no address: nothing for them.
        let mut targets = buttons(2);
        targets.push(target(3, HintKind::Link, None));
        let effects = h.answer_with(request.unwrap(), targets);
        assert!(!h.on(), "{command}");
        assert!(notice_with(&effects, "No links"), "{command}: {effects:?}");
    }
}

#[test]
fn a_cut_answer_is_a_notice_and_labels_what_it_has() {
    let mut h = Harness::start(&["https://a.test/"]);
    let (_, request) = h.hint("page.hint");
    let view = h.shown();
    let effects = h.engine_answer(
        view,
        request.unwrap(),
        HintTargets {
            targets: links(12),
            truncated: true,
        },
    );
    assert!(notice_with(&effects, "first 12"), "{effects:?}");
    assert_eq!(h.state.hints().unwrap().labels().len(), 12);
}

#[test]
fn an_engine_that_refuses_the_command_ends_hint_mode_with_a_notice() {
    let mut h = Harness::start(&["https://a.test/"]);
    let (_, request) = h.hint("page.hint");
    let view = h.shown();
    let document = h.document(view);
    let effects = h.apply(BrowserEvent::CommandFailed {
        view,
        command: EngineCommand::Hints {
            request: request.unwrap(),
            document,
        },
        error: EngineError::Unsupported("hints"),
    });
    assert!(!h.on());
    assert!(
        notice_with(&effects, "can't show link hints."),
        "{effects:?}"
    );
}

#[test]
fn a_refusal_of_an_old_request_changes_nothing() {
    let mut h = Harness::start(&["https://a.test/"]);
    let (_, request) = h.hint("page.hint");
    let view = h.shown();
    let document = h.document(view);
    let effects = h.apply(BrowserEvent::CommandFailed {
        view,
        command: EngineCommand::Hints {
            request: RequestId::next(),
            document,
        },
        error: EngineError::Unsupported("hints"),
    });
    assert!(h.on(), "{effects:?}");
    h.answer_with(request.unwrap(), links(3));
    assert!(h.state.hints().unwrap().source().is_some());
}

// ── Labels ────────────────────────────────────────────────────────────────────────────────

fn prefix_free(labels: &[&str]) -> bool {
    labels.iter().enumerate().all(|(i, a)| {
        labels
            .iter()
            .enumerate()
            .all(|(j, b)| i == j || !b.starts_with(a))
    })
}

#[test]
fn labels_for_every_count_are_distinct_prefix_free_and_shortest() {
    for n in [1u64, 2, 3, 9, 10, 17, 18, 80, 81, 82, 500] {
        let mut h = Harness::start(&["https://a.test/"]);
        h.hinting("page.hint", buttons(n));
        let labels: Vec<&str> = h
            .state
            .hints()
            .unwrap()
            .labels()
            .iter()
            .map(|l| l.text.as_str())
            .collect();
        assert_eq!(labels.len() as u64, n, "{n}");
        assert!(prefix_free(&labels), "{n}");
        let mut sorted = labels.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len() as u64, n, "{n}: distinct");
        assert!(
            labels
                .iter()
                .all(|l| l.chars().all(|c| "asdfghjkl".contains(c))),
            "{n}"
        );
        let shortest = labels.iter().map(|l| l.len()).min().unwrap();
        let longest = labels.iter().map(|l| l.len()).max().unwrap();
        assert!(longest - shortest <= 1, "{n}");
        assert!(9u64.pow(longest as u32) >= n, "{n}");
        if longest > 1 {
            assert!(
                9u64.pow(longest as u32 - 1) < n,
                "{n}: not as short as it can be"
            );
        }
        // The shorter ones come first, in document order.
        assert!(
            labels.windows(2).all(|w| w[0].len() <= w[1].len()),
            "{n}: shorter first"
        );
    }
}

#[test]
fn the_counts_that_fill_a_length_use_it() {
    let lens = |n: u64| {
        let mut h = Harness::start(&["https://a.test/"]);
        h.hinting("page.hint", buttons(n));
        let mut lens: Vec<usize> = h
            .state
            .hints()
            .unwrap()
            .labels()
            .iter()
            .map(|l| l.text.len())
            .collect();
        lens.dedup();
        lens
    };
    assert_eq!(lens(3), [1]);
    assert_eq!(lens(9), [1]);
    assert_eq!(lens(10), [1, 2]);
    assert_eq!(lens(81), [2]);
    assert_eq!(lens(82), [2, 3]);
    assert_eq!(lens(500), [2, 3]);
}

#[test]
fn a_custom_alphabet_makes_the_labels() {
    let mut h = Harness::with_config("[hints]\nalphabet = \"ab\"\n", &["https://a.test/"]);
    h.hinting("page.hint", buttons(3));
    let labels: Vec<&str> = h
        .state
        .hints()
        .unwrap()
        .labels()
        .iter()
        .map(|l| l.text.as_str())
        .collect();
    assert_eq!(labels, ["b", "aa", "ab"]);
}

#[test]
fn a_custom_alphabet_is_what_is_typed() {
    let mut h = Harness::with_config("[hints]\nalphabet = \"xy\"\n", &["https://a.test/"]);
    h.hinting("page.hint", buttons(2));
    // 'a' is no label's character here: ignored.
    h.type_str("a");
    assert_eq!(h.typed(), "");
    let effects = h.type_str("y");
    assert_eq!(semantics(&effects), [SemanticAction::Activate(NodeId(2))]);
}

#[test]
fn bad_alphabets_are_configuration_errors() {
    let env = environment();
    let parse = |alphabet: &str| {
        let text = format!("version = 1\n[hints]\nalphabet = {alphabet}\n");
        Config::parse(Some(&text), &env)
    };
    assert!(parse("\"ab\"").is_ok());
    assert!(parse("\"asdfghjkl\"").is_ok());
    assert!(parse("\"a\"").is_err(), "one character");
    assert!(parse("\"\"").is_err(), "none");
    assert!(parse("\"aa\"").is_err(), "twice");
    assert!(parse("\"aB\"").is_err(), "upper case");
    assert!(parse("\"a b\"").is_err(), "a space");
    assert!(parse("\"a\\tb\"").is_err(), "a control character");
    assert!(
        parse("\"abcdefghijklmnopqrstuvwxyz0123456\"").is_err(),
        "33 characters"
    );
    assert!(
        parse("\"abcdefghijklmnopqrstuvwxyz012345\"").is_ok(),
        "32 characters"
    );
    assert!(parse("5").is_err(), "not a string");
    assert!(Config::parse(Some("version = 1\n[hints]\nother = 1\n"), &env).is_err());
}

// ── Typing ────────────────────────────────────────────────────────────────────────────────

#[test]
fn characters_narrow_and_backspace_takes_them_back() {
    let mut h = Harness::start(&["https://a.test/"]);
    h.hinting("page.hint", buttons(20));
    let all = h.state.hints().unwrap().matching().count();
    assert_eq!(all, 20);
    let first = h.state.hints().unwrap().labels()[19].text.clone();
    assert_eq!(first.len(), 2);
    let c = first.chars().next().unwrap();
    h.type_str(&c.to_string());
    assert_eq!(h.typed(), c.to_string());
    let narrowed = h.state.hints().unwrap().matching().count();
    assert!(narrowed < all && narrowed > 0);
    assert!(h
        .state
        .hints()
        .unwrap()
        .matching()
        .all(|l| l.text.starts_with(c)));
    h.key(plain_named("Backspace", 14));
    assert_eq!(h.typed(), "");
    assert_eq!(h.state.hints().unwrap().matching().count(), 20);
    // Backspace with nothing typed is harmless.
    h.key(plain_named("Backspace", 14));
    assert!(h.on());
}

#[test]
fn upper_case_is_lowered() {
    let mut h = Harness::start(&["https://a.test/"]);
    h.hinting("page.hint", buttons(20));
    let c = h.state.hints().unwrap().labels()[19]
        .text
        .chars()
        .next()
        .unwrap();
    h.key(shifted(c));
    assert_eq!(h.typed(), c.to_string());
}

#[test]
fn a_character_no_label_continues_with_is_ignored() {
    let mut h = Harness::start(&["https://a.test/"]);
    h.hinting("page.hint", buttons(20));
    let before = h.state.hints().unwrap().labels().to_vec();
    for c in ['q', 'z', 'Z', '1', ';'] {
        let effects = h.key(press(c));
        assert!(engine_traffic(&effects).is_empty(), "{c}: {effects:?}");
    }
    assert_eq!(h.state.hints().unwrap().labels(), &before[..]);
    assert_eq!(h.typed(), "");
    // After one real character, a second that continues nothing is ignored too.
    let labels = h.state.hints().unwrap().labels().to_vec();
    let first = labels[19].text.chars().next().unwrap();
    h.key(press(first));
    let dead = "asdfghjkl".chars().find(|c| {
        !labels
            .iter()
            .any(|l| l.text.starts_with(&format!("{first}{c}")))
    });
    if let Some(dead) = dead {
        h.key(press(dead));
        assert_eq!(h.typed(), first.to_string());
    }
    assert!(h.on());
}

#[test]
fn the_key_engine_never_sees_hint_keys() {
    let mut h = Harness::start(&["https://a.test/"]);
    h.hinting("page.hint", buttons(81));
    // `j` is a label character the experience binds, `z` one it binds that no label has.
    for c in ['j', 'z'] {
        let effects = h.key(press(c));
        assert!(engine_traffic(&effects).is_empty(), "{c}: {effects:?}");
        assert!(notices(&effects).is_empty(), "{c}: {effects:?}");
    }
    assert!(h.on());
}

#[test]
fn releases_and_repeats_of_hint_keys_go_nowhere() {
    let mut h = Harness::start(&["https://a.test/"]);
    h.hinting("page.hint", buttons(20));
    let c = h.state.hints().unwrap().labels()[19]
        .text
        .chars()
        .next()
        .unwrap();
    h.key(press(c));
    let typed = h.typed();
    let effects = h.key(repeat(c));
    assert!(engine_traffic(&effects).is_empty(), "{effects:?}");
    assert_eq!(h.typed(), typed, "a repeat is not typed again");
    let effects = h.key(release(c));
    assert!(engine_traffic(&effects).is_empty(), "{effects:?}");
    // Escape's release and repeat too.
    h.key(plain_named("Escape", 1));
    assert!(!h.on());
    let mut up = plain_named("Escape", 1);
    up.state = ButtonState::Released;
    let effects = h.key(up);
    assert!(inputs(&effects) == 0, "{effects:?}");
}

#[test]
fn the_release_of_the_key_that_picked_goes_nowhere() {
    let mut h = Harness::start(&["https://a.test/"]);
    h.hinting("page.hint", buttons(3));
    let press_effects = h.key(press('a'));
    assert_eq!(semantics(&press_effects).len(), 1, "{press_effects:?}");
    assert!(!h.on());
    let effects = h.key(release('a'));
    assert_eq!(inputs(&effects), 0, "{effects:?}");
    assert!(engine_traffic(&effects).is_empty(), "{effects:?}");
}

#[test]
fn a_repeat_of_the_key_that_picked_goes_nowhere() {
    let mut h = Harness::start(&["https://a.test/"]);
    h.hinting("page.hint", buttons(3));
    h.key(press('a'));
    let effects = h.key(repeat('a'));
    assert_eq!(inputs(&effects), 0, "{effects:?}");
}

#[test]
fn input_method_text_is_dropped() {
    let mut h = Harness::start(&["https://a.test/"]);
    h.hinting("page.hint", buttons(3));
    let effects = h.input(InputKind::TextInput(sighurt_api::input::TextInputEvent {
        commit: Some("a".into()),
        ..Default::default()
    }));
    assert!(engine_traffic(&effects).is_empty(), "{effects:?}");
    assert!(h.on());
    assert_eq!(h.typed(), "");
}

#[test]
fn what_is_typed_before_the_answer_applies_to_it() {
    let mut h = Harness::start(&["https://a.test/"]);
    let (_, request) = h.hint("page.hint");
    let effects = h.type_str("a");
    assert!(engine_traffic(&effects).is_empty(), "{effects:?}");
    assert_eq!(h.typed(), "a");
    let effects = h.answer_with(request.unwrap(), buttons(20));
    assert!(h.on());
    assert_eq!(h.typed(), "a");
    assert!(semantics(&effects).is_empty());
    assert!(h
        .state
        .hints()
        .unwrap()
        .matching()
        .all(|l| l.text.starts_with('a')));
}

#[test]
fn what_is_typed_before_the_answer_can_complete_a_label() {
    let mut h = Harness::start(&["https://a.test/"]);
    let (_, request) = h.hint("page.hint");
    h.type_str("s");
    let effects = h.answer_with(request.unwrap(), buttons(3));
    assert_eq!(
        semantics(&effects),
        [SemanticAction::Activate(NodeId(2))],
        "{effects:?}"
    );
    assert!(!h.on());
}

#[test]
fn a_character_typed_before_the_answer_that_fits_nothing_is_dropped_by_it() {
    let mut h = Harness::start(&["https://a.test/"]);
    let (_, request) = h.hint("page.hint");
    h.type_str("za");
    h.answer_with(request.unwrap(), buttons(20));
    assert_eq!(h.typed(), "a");
}

#[test]
fn shift_alone_does_not_end_hint_mode() {
    let mut h = Harness::start(&["https://a.test/"]);
    h.hinting("page.hint", buttons(20));
    h.key(named(
        "Shift",
        42,
        Modifiers {
            shift: true,
            ..Modifiers::default()
        },
    ));
    assert!(h.on());
    let mut up = plain_named("Shift", 42);
    up.state = ButtonState::Released;
    h.key(up);
    assert!(h.on());
}

#[test]
fn escape_ends_without_acting() {
    let mut h = Harness::start(&["https://a.test/"]);
    h.hinting("page.hint", buttons(20));
    let effects = h.key(plain_named("Escape", 1));
    assert!(!h.on());
    assert!(engine_traffic(&effects).is_empty(), "{effects:?}");
}

#[test]
fn escape_before_the_answer_ends_it_and_the_answer_is_stale() {
    let mut h = Harness::start(&["https://a.test/"]);
    let (_, request) = h.hint("page.hint");
    h.key(plain_named("Escape", 1));
    assert!(!h.on());
    h.answer_with(request.unwrap(), buttons(3));
    assert!(!h.on());
}

#[test]
fn ctrl_t_ends_hint_mode_and_then_opens_a_tab() {
    let mut h = Harness::start(&["https://a.test/"]);
    h.hinting("page.hint", buttons(20));
    assert_eq!(h.tab_count(), 1);
    h.key(ctrl_t());
    assert!(!h.on());
    assert_eq!(h.tab_count(), 2, "Ctrl+T did what it does");
}

#[test]
fn f5_ends_hint_mode_and_then_does_its_command() {
    let mut h = Harness::start(&["https://a.test/"]);
    h.hinting("page.hint", buttons(20));
    h.key(plain_named("F5", 63));
    assert!(!h.on());
    assert_eq!(h.tab_count(), 2);
}

#[test]
fn an_arrow_ends_hint_mode() {
    let mut h = Harness::start(&["https://a.test/"]);
    h.hinting("page.hint", buttons(20));
    h.key(plain_named("ArrowDown", 108));
    assert!(!h.on());
}

#[test]
fn a_character_with_control_is_not_a_label_character() {
    let mut h = Harness::start(&["https://a.test/"]);
    h.hinting("page.hint", buttons(3));
    let ctrl = Modifiers {
        control: true,
        ..Modifiers::default()
    };
    let mut ctrl_a = press('a');
    ctrl_a.modifiers = ctrl;
    ctrl_a.text = None;
    let effects = h.key(ctrl_a);
    assert!(semantics(&effects).is_empty(), "{effects:?}");
    assert!(!h.on());
}

// ── Acting ────────────────────────────────────────────────────────────────────────────────

#[test]
fn following_activates_links_buttons_and_the_rest() {
    for kind in [HintKind::Link, HintKind::Button, HintKind::Other] {
        let mut h = Harness::start(&["https://a.test/"]);
        let document = h.document(h.shown());
        let view = h.shown();
        h.hinting(
            "page.hint",
            vec![
                target(7, kind, Some("https://t.test/7")),
                target(8, kind, None),
            ],
        );
        let effects = h.type_str("s");
        assert!(
            effects.iter().any(|e| matches!(e, Effect::Engine { view: v,
                command: EngineCommand::Semantic { document: d, action: SemanticAction::Activate(NodeId(8)) } }
                if *v == view && *d == document)),
            "{kind:?}: {effects:?}"
        );
        assert!(!h.on());
    }
}

#[test]
fn following_a_field_focuses_it() {
    let mut h = Harness::start(&["https://a.test/"]);
    h.hinting(
        "page.hint",
        vec![
            target(1, HintKind::Link, Some("https://t.test/1")),
            target(2, HintKind::Field, None),
        ],
    );
    let effects = h.type_str("s");
    assert_eq!(semantics(&effects), [SemanticAction::Focus(NodeId(2))]);
    assert!(!h.on());
    // The page has the keyboard still.
    assert_eq!(h.state.focus(), KeyboardFocus::Page);
}

#[test]
fn following_with_more_than_one_character() {
    let mut h = Harness::start(&["https://a.test/"]);
    h.hinting("page.hint", buttons(20));
    let (label, node) = {
        let l = &h.state.hints().unwrap().labels()[19];
        (l.text.clone(), l.target.node)
    };
    assert_eq!(label.len(), 2);
    let mut all = Vec::new();
    for c in label.chars() {
        assert!(semantics(&all).is_empty(), "nothing before the last one");
        all.extend(h.key(press(c)));
        all.extend(h.key(release(c)));
    }
    assert_eq!(semantics(&all), [SemanticAction::Activate(node)]);
    assert!(!h.on());
}

#[test]
fn a_follow_counts_as_a_click_for_a_popup() {
    let mut h = Harness::start(&["https://a.test/"]);
    let view = h.shown();
    let document = h.document(view);
    h.hinting("page.hint", links(3));
    h.type_str("a");
    let before = h.tab_count();
    h.engine(EngineEvent::OpenRequested {
        view,
        document,
        url: "https://popup.test/".into(),
        disposition: OpenDisposition::NewView,
    });
    assert_eq!(h.tab_count(), before + 1, "the hint was the activation");
}

#[test]
fn without_a_hint_the_same_popup_is_blocked() {
    let mut h = Harness::start(&["https://a.test/"]);
    let view = h.shown();
    let document = h.document(view);
    let before = h.tab_count();
    let effects = h.engine(EngineEvent::OpenRequested {
        view,
        document,
        url: "https://popup.test/".into(),
        disposition: OpenDisposition::NewView,
    });
    assert_eq!(h.tab_count(), before);
    assert!(notice_with(&effects, "Blocked a pop-up"), "{effects:?}");
}

#[test]
fn a_follow_leaves_the_key_mode_and_the_keys_alone() {
    let mut h = Harness::start(&["https://a.test/"]);
    h.hinting("page.hint", links(3));
    h.type_str("a");
    assert!(!h.on());
    // `j` is bound in the one mode: it runs its command again.
    let effects = h.key(press('j'));
    assert_eq!(
        inputs(&effects),
        2,
        "ArrowDown pressed and released: {effects:?}"
    );
    assert_eq!(h.state.focus(), KeyboardFocus::Page);
}

#[test]
fn tab_opens_the_link_in_a_new_selected_tab() {
    let mut h = Harness::start(&["https://a.test/"]);
    h.hinting("page.hint tab", links(3));
    assert_eq!(h.tab_count(), 1);
    let effects = h.type_str("s");
    assert!(semantics(&effects).is_empty(), "{effects:?}");
    assert!(!h.on());
    assert_eq!(h.tab_count(), 2);
    assert_eq!(h.state.active(), 1);
    let tab = h.state.tabs().nth(1).unwrap();
    assert_eq!(tab.url, Some("https://t.test/2"));
    assert_eq!(h.state.focus(), KeyboardFocus::Page);
}

#[test]
fn tab_and_copy_label_only_links_with_an_address() {
    for command in ["page.hint tab", "page.hint copy"] {
        let mut h = Harness::start(&["https://a.test/"]);
        h.hinting(
            command,
            vec![
                target(1, HintKind::Link, Some("https://t.test/1")),
                target(2, HintKind::Link, None),
                target(3, HintKind::Button, Some("https://t.test/3")),
                target(4, HintKind::Field, None),
                target(5, HintKind::Link, Some("https://t.test/5")),
            ],
        );
        let nodes: Vec<u64> = h
            .state
            .hints()
            .unwrap()
            .labels()
            .iter()
            .map(|l| l.target.node.0)
            .collect();
        assert_eq!(nodes, [1, 5], "{command}");
    }
}

#[test]
fn tab_refuses_an_internal_page_address() {
    let mut h = Harness::start(&["https://a.test/"]);
    h.hinting(
        "page.hint tab",
        vec![target(1, HintKind::Link, Some("sig://help"))],
    );
    let effects = h.type_str("a");
    assert_eq!(h.tab_count(), 1, "{effects:?}");
    assert!(!h.on());
    assert!(!notices(&effects).is_empty(), "{effects:?}");
}

#[test]
fn tab_refuses_a_file_address_from_a_web_page() {
    let mut h = Harness::start(&["https://a.test/"]);
    h.hinting(
        "page.hint tab",
        vec![target(1, HintKind::Link, Some("file:///etc/passwd"))],
    );
    let effects = h.type_str("a");
    assert_eq!(h.tab_count(), 1, "{effects:?}");
    assert!(!notices(&effects).is_empty(), "{effects:?}");
}

#[test]
fn copy_writes_the_address_to_the_clipboard() {
    let mut h = Harness::start(&["https://a.test/"]);
    h.hinting("page.hint copy", links(3));
    let effects = h.type_str("d");
    assert!(
        effects
            .iter()
            .any(|e| matches!(e, Effect::ClipboardWrite(url) if url == "https://t.test/3")),
        "{effects:?}"
    );
    assert!(notice_with(&effects, "Copied"), "{effects:?}");
    assert!(semantics(&effects).is_empty());
    assert_eq!(h.tab_count(), 1);
    assert!(!h.on());
}

#[test]
fn a_refusal_of_the_followed_node_is_a_notice() {
    let mut h = Harness::start(&["https://a.test/"]);
    let view = h.shown();
    let document = h.document(view);
    h.hinting("page.hint", buttons(3));
    h.type_str("d");
    let effects = h.engine(EngineEvent::SemanticRefused {
        view,
        document,
        node: NodeId(3),
        why: "missing",
    });
    assert!(notice_with(&effects, "no longer has"), "{effects:?}");
}

#[test]
fn each_refusal_word_has_its_notice() {
    for (why, text) in [
        ("detached", "no longer has"),
        ("disabled", "disabled"),
        ("readonly", "read-only"),
        ("kind", "refused"),
        ("threw", "refused"),
    ] {
        let mut h = Harness::start(&["https://a.test/"]);
        let view = h.shown();
        let document = h.document(view);
        h.hinting("page.hint", buttons(3));
        h.type_str("a");
        let effects = h.engine(EngineEvent::SemanticRefused {
            view,
            document,
            node: NodeId(1),
            why,
        });
        assert!(notice_with(&effects, text), "{why}: {effects:?}");
    }
}

#[test]
fn a_refusal_of_another_node_is_nothing() {
    let mut h = Harness::start(&["https://a.test/"]);
    let view = h.shown();
    let document = h.document(view);
    h.hinting("page.hint", buttons(3));
    h.type_str("d");
    let effects = h.engine(EngineEvent::SemanticRefused {
        view,
        document,
        node: NodeId(1),
        why: "missing",
    });
    assert!(notices(&effects).is_empty(), "{effects:?}");
}

#[test]
fn a_refusal_in_another_document_or_view_is_nothing() {
    let mut h = Harness::start(&["https://a.test/", "https://b.test/"]);
    let view = h.shown();
    let other = h.view_of(1);
    let document = h.document(view);
    h.hinting("page.hint", buttons(3));
    h.type_str("d");
    let effects = h.engine(EngineEvent::SemanticRefused {
        view,
        document: DocumentGeneration::next(),
        node: NodeId(3),
        why: "missing",
    });
    assert!(notices(&effects).is_empty(), "{effects:?}");
    let other_document = h.document(other);
    let effects = h.engine(EngineEvent::SemanticRefused {
        view: other,
        document: other_document,
        node: NodeId(3),
        why: "missing",
    });
    assert!(notices(&effects).is_empty(), "{effects:?}");
    // The right one still speaks, once.
    let effects = h.engine(EngineEvent::SemanticRefused {
        view,
        document,
        node: NodeId(3),
        why: "missing",
    });
    assert_eq!(notices(&effects).len(), 1, "{effects:?}");
    let effects = h.engine(EngineEvent::SemanticRefused {
        view,
        document,
        node: NodeId(3),
        why: "missing",
    });
    assert!(notices(&effects).is_empty(), "{effects:?}");
}

#[test]
fn a_refusal_nobody_followed_is_nothing() {
    let mut h = Harness::start(&["https://a.test/"]);
    let view = h.shown();
    let document = h.document(view);
    let effects = h.engine(EngineEvent::SemanticRefused {
        view,
        document,
        node: NodeId(1),
        why: "missing",
    });
    assert!(notices(&effects).is_empty(), "{effects:?}");
    assert!(!h.on());
}

// ── Every way out ─────────────────────────────────────────────────────────────────────────

/// Starts hint mode with labels showing, and a second tab behind.
fn showing() -> Harness {
    let mut h = Harness::start(&["https://a.test/", "https://b.test/"]);
    h.hinting("page.hint", buttons(20));
    h
}

/// Hint mode is off and nothing was acted on in `effects`.
fn ended(h: &Harness, effects: &[Effect]) {
    assert!(!h.on(), "{effects:?}");
    assert!(semantics(effects).is_empty(), "{effects:?}");
    assert!(
        !effects
            .iter()
            .any(|e| matches!(e, Effect::ClipboardWrite(_))),
        "{effects:?}"
    );
}

#[test]
fn any_other_command_ends_it() {
    for command in [
        "page.zoom-in",
        "tab.next",
        "page.reload",
        "tab.new",
        "input.mode default",
    ] {
        let mut h = showing();
        let effects = h.command(command);
        ended(&h, &effects);
    }
}

#[test]
fn a_pointer_press_in_the_page_ends_it() {
    let mut h = showing();
    let effects = h.click();
    ended(&h, &effects);
}

#[test]
fn a_scroll_ends_it() {
    let mut h = showing();
    let effects = h.pointer(PointerEvent::Scroll {
        delta: ScrollDelta::Pixels { x: 0.0, y: 10.0 },
        position: SurfacePoint { x: 5.0, y: 5.0 },
        modifiers: Modifiers::default(),
    });
    ended(&h, &effects);
}

#[test]
fn a_wheel_notch_ends_it() {
    let mut h = showing();
    let effects = h.pointer(PointerEvent::Scroll {
        delta: ScrollDelta::Wheel { x: 0, y: 120 },
        position: SurfacePoint { x: 5.0, y: 5.0 },
        modifiers: Modifiers::default(),
    });
    ended(&h, &effects);
}

#[test]
fn a_side_button_ends_it() {
    let mut h = showing();
    let view = h.shown();
    let event = InputEvent {
        seat: h.seat,
        kind: InputKind::Pointer(PointerEvent::Button {
            button: PointerButton::Right,
            state: ButtonState::Pressed,
            position: SurfacePoint { x: 5.0, y: 5.0 },
            modifiers: Modifiers::default(),
        }),
    };
    let effects = h.apply(BrowserEvent::Button {
        view: Some(view),
        event,
        at: h.now,
    });
    ended(&h, &effects);
}

#[test]
fn pointer_motion_does_not_end_it() {
    let mut h = showing();
    h.pointer(PointerEvent::Motion {
        position: SurfacePoint { x: 9.0, y: 9.0 },
        modifiers: Modifiers::default(),
    });
    assert!(h.on());
    h.pointer(PointerEvent::Enter {
        position: SurfacePoint { x: 9.0, y: 9.0 },
    });
    h.pointer(PointerEvent::Leave);
    assert!(h.on());
    assert_eq!(h.state.hints().unwrap().labels().len(), 20);
}

#[test]
fn a_button_release_does_not_end_it() {
    let mut h = showing();
    let view = h.shown();
    let event = InputEvent {
        seat: h.seat,
        kind: InputKind::Pointer(PointerEvent::Button {
            button: PointerButton::Left,
            state: ButtonState::Released,
            position: SurfacePoint { x: 5.0, y: 5.0 },
            modifiers: Modifiers::default(),
        }),
    };
    h.apply(BrowserEvent::PointerRelease {
        view,
        event,
        at: h.now,
    });
    assert!(h.on());
}

#[test]
fn selecting_or_closing_a_tab_ends_it() {
    let mut h = showing();
    let other = h.tab_id(1);
    let effects = h.apply(BrowserEvent::SelectTab(other));
    ended(&h, &effects);

    let mut h = showing();
    let other = h.tab_id(1);
    let effects = h.apply(BrowserEvent::CloseTab(other));
    ended(&h, &effects);

    let mut h = showing();
    let this = h.tab_id(0);
    let effects = h.apply(BrowserEvent::CloseTab(this));
    ended(&h, &effects);
}

#[test]
fn the_chrome_taking_the_keyboard_ends_it() {
    let mut h = showing();
    let effects = h.apply(BrowserEvent::Focus(KeyboardFocus::Chrome));
    ended(&h, &effects);
}

#[test]
fn the_page_area_changing_ends_it() {
    let mut h = showing();
    let effects = h.apply(BrowserEvent::PageAreaChanged);
    ended(&h, &effects);
}

#[test]
fn the_page_area_changing_before_the_answer_ends_it() {
    let mut h = Harness::start(&["https://a.test/"]);
    let (_, request) = h.hint("page.hint");
    h.apply(BrowserEvent::PageAreaChanged);
    assert!(!h.on());
    h.answer_with(request.unwrap(), buttons(3));
    assert!(!h.on());
}

#[test]
fn the_windows_fullscreen_changing_ends_it() {
    for on in [true, false] {
        let mut h = showing();
        let effects = h.apply(BrowserEvent::Fullscreen(on));
        ended(&h, &effects);
    }
}

#[test]
fn a_new_document_ends_it() {
    let mut h = showing();
    let view = h.shown();
    let effects = h.engine(EngineEvent::NavigationCommitted {
        view,
        navigation: NavigationId::next(),
        url: "https://a.test/next".into(),
        document: DocumentGeneration::next(),
        history: None,
    });
    ended(&h, &effects);
}

#[test]
fn a_new_document_before_the_answer_makes_the_answer_stale() {
    let mut h = Harness::start(&["https://a.test/"]);
    let (_, request) = h.hint("page.hint");
    let view = h.shown();
    let old = h.document(view);
    h.engine(EngineEvent::NavigationCommitted {
        view,
        navigation: NavigationId::next(),
        url: "https://a.test/next".into(),
        document: DocumentGeneration::next(),
        history: None,
    });
    assert!(!h.on());
    h.engine(EngineEvent::HintTargets {
        view,
        document: old,
        request: request.unwrap(),
        targets: HintTargets {
            targets: buttons(3),
            truncated: false,
        },
    });
    assert!(!h.on());
}

#[test]
fn a_failed_view_ends_it() {
    let mut h = showing();
    let view = h.shown();
    let effects = h.engine(EngineEvent::ViewFailed {
        view,
        message: "crashed".into(),
    });
    ended(&h, &effects);
}

#[test]
fn a_closed_view_ends_it() {
    let mut h = showing();
    let view = h.shown();
    let effects = h.engine(EngineEvent::ViewClosed { view });
    ended(&h, &effects);
}

#[test]
fn losing_the_window_focus_ends_it() {
    let mut h = showing();
    let effects = h.input(InputKind::Focus(FocusEvent::Deactivated));
    ended(&h, &effects);
    // And coming back does not bring it back.
    h.input(InputKind::Focus(FocusEvent::Activated));
    assert!(!h.on());
}

#[test]
fn the_page_closing_its_own_tab_ends_it() {
    let mut h = Harness::start(&["https://a.test/"]);
    let opener = h.shown();
    let opener_document = h.document(opener);
    // A user's click lets the page open a tab, which the user then goes to.
    h.click();
    h.engine(EngineEvent::OpenRequested {
        view: opener,
        document: opener_document,
        url: "https://child.test/".into(),
        disposition: OpenDisposition::NewView,
    });
    assert_eq!(h.tab_count(), 2);
    h.command("tab.select 2");
    let child = h.shown();
    assert_ne!(child, opener);
    h.hinting("page.hint", buttons(20));
    let document = h.document(child);
    let effects = h.engine(EngineEvent::CloseRequested {
        view: child,
        document,
    });
    ended(&h, &effects);
    assert_eq!(h.tab_count(), 1, "the tab closed");
}

#[test]
fn a_page_in_the_background_cannot_take_hint_mode_over() {
    let mut h = showing();
    let request = h.request.unwrap();
    let background = h.view_of(1);
    let before = h.state.hints().unwrap().clone();
    // Its answer, with the right request and its own document.
    h.engine_answer(
        background,
        request,
        HintTargets {
            targets: links(3),
            truncated: false,
        },
    );
    assert_eq!(h.state.hints().unwrap(), &before);
    // Its other reports change nothing either.
    let document = h.document(background);
    for event in [
        EngineEvent::SemanticRefused {
            view: background,
            document,
            node: NodeId(1),
            why: "missing",
        },
        EngineEvent::OpenRequested {
            view: background,
            document,
            url: "https://x.test/".into(),
            disposition: OpenDisposition::CurrentView,
        },
        EngineEvent::TitleChanged {
            view: background,
            title: Some("T".into()),
        },
    ] {
        h.engine(event);
        assert!(h.on());
        assert_eq!(h.state.hints().unwrap().view(), h.shown());
    }
}

#[test]
fn nothing_a_page_reports_starts_hint_mode() {
    let mut h = Harness::start(&["https://a.test/", "https://b.test/"]);
    for index in [0, 1] {
        let view = h.view_of(index);
        let document = h.document(view);
        let request = RequestId::next();
        for event in [
            EngineEvent::HintTargets {
                view,
                document,
                request,
                targets: HintTargets {
                    targets: links(3),
                    truncated: false,
                },
            },
            EngineEvent::SemanticRefused {
                view,
                document,
                node: NodeId(1),
                why: "missing",
            },
            EngineEvent::StatusTextChanged {
                view,
                text: Some("page.hint".into()),
            },
            EngineEvent::TitleChanged {
                view,
                title: Some("page.hint".into()),
            },
            EngineEvent::OpenRequested {
                view,
                document,
                url: "page.hint".into(),
                disposition: OpenDisposition::CurrentView,
            },
        ] {
            let effects = h.engine(event);
            assert!(!h.on(), "{effects:?}");
            assert_eq!(hint_requests(&effects), 0, "{effects:?}");
        }
    }
    // Nor a frontend's answer to nobody's request.
    let view = h.shown();
    h.apply(BrowserEvent::HintTargets {
        view,
        request: RequestId::next(),
        targets: Some(HintTargets {
            targets: links(3),
            truncated: false,
        }),
    });
    assert!(!h.on());
}

#[test]
fn a_page_that_was_in_the_background_when_hint_mode_began_is_not_hinted_when_shown() {
    let mut h = showing();
    let request = h.request.unwrap();
    h.command("tab.select 2");
    assert!(!h.on());
    // The first page's answer arrives late; the second page is shown, and hint mode is off.
    let first = h.view_of(0);
    h.engine_answer(
        first,
        request,
        HintTargets {
            targets: links(3),
            truncated: false,
        },
    );
    assert!(!h.on());
}

/// `n` pictures at `https://p.test/<i>.png`, nodes 1 to `n`.
fn pictures(n: u64) -> Vec<HintTarget> {
    (1..=n)
        .map(|i| target(i, HintKind::Image, Some(&format!("https://p.test/{i}.png"))))
        .collect()
}

fn copied(effects: &[Effect]) -> Vec<(ViewId, String)> {
    effects
        .iter()
        .filter_map(|e| match e {
            Effect::CopyPicture { view, url, .. } => Some((*view, url.clone())),
            _ => None,
        })
        .collect()
}

#[test]
fn image_labels_only_pictures_and_follow_labels_no_picture() {
    let mut mixed = pictures(2);
    mixed.extend([
        target(3, HintKind::Link, Some("https://l.test/")),
        target(4, HintKind::Button, None),
    ]);
    let mut h = Harness::start(&["https://a.test/"]);
    h.hinting("page.hint image", mixed.clone());
    assert_eq!(h.state.hints().unwrap().labels().len(), 2);
    let mut h = Harness::start(&["https://a.test/"]);
    h.hinting("page.hint", mixed.clone());
    assert_eq!(
        h.state.hints().unwrap().labels().len(),
        2,
        "link and button"
    );
    let mut h = Harness::start(&["https://a.test/"]);
    h.hinting("page.hint tab", mixed);
    assert_eq!(h.state.hints().unwrap().labels().len(), 1);
}

#[test]
fn picking_a_picture_asks_for_its_copy_and_ends_hint_mode() {
    let mut h = Harness::start(&["https://a.test/"]);
    let view = h.shown();
    h.hinting("page.hint image", pictures(3));
    let effects = h.type_str("d");
    assert_eq!(
        copied(&effects),
        [(view, "https://p.test/3.png".to_owned())],
        "{effects:?}"
    );
    assert!(semantics(&effects).is_empty());
    assert!(!h.on());
    assert_eq!(h.tab_count(), 1);
}

#[test]
fn a_data_address_is_copied_too() {
    let mut h = Harness::start(&["https://a.test/"]);
    h.hinting(
        "page.hint image",
        vec![target(
            1,
            HintKind::Image,
            Some("data:image/png;base64,AAAA"),
        )],
    );
    let effects = h.type_str("a");
    assert_eq!(copied(&effects).len(), 1, "{effects:?}");
}

#[test]
fn a_picture_at_another_scheme_is_a_notice_and_no_effect() {
    for url in [
        "blob:https://a.test/x",
        "file:///etc/passwd",
        "ftp://a.test/p.png",
    ] {
        let mut h = Harness::start(&["https://a.test/"]);
        h.hinting(
            "page.hint image",
            vec![target(1, HintKind::Image, Some(url))],
        );
        let effects = h.type_str("a");
        assert!(copied(&effects).is_empty(), "{url}: {effects:?}");
        assert!(
            notice_with(&effects, "could not be copied"),
            "{url}: {effects:?}"
        );
    }
}

#[test]
fn without_pictures_it_is_a_notice() {
    let mut h = Harness::start(&["https://a.test/"]);
    let (_, request) = h.hint("page.hint image");
    let effects = h.answer_with(request.unwrap(), links(3));
    assert!(!h.on());
    assert!(notice_with(&effects, "No pictures"), "{effects:?}");
}

/// A finder leaves pictures out without calling its answer truncated: the core says that it
/// labelled the first ones when it got as many as a finder gives, and `follow` on the same
/// page says nothing of a cut.
#[test]
fn as_many_pictures_as_a_finder_gives_are_said_to_be_the_first() {
    use sighurt_api::hints::MAX_HINT_PICTURES;
    let mut many = pictures(MAX_HINT_PICTURES as u64);
    many.push(target(1000, HintKind::Link, Some("https://l.test/")));
    let mut h = Harness::start(&["https://a.test/"]);
    let (_, request) = h.hint("page.hint image");
    let effects = h.answer_with(request.unwrap(), many.clone());
    assert!(
        notice_with(&effects, "first 100 pictures only"),
        "{effects:?}"
    );
    let mut h = Harness::start(&["https://a.test/"]);
    let (_, request) = h.hint("page.hint");
    let effects = h.answer_with(request.unwrap(), many);
    assert!(!notice_with(&effects, "only"), "{effects:?}");
    let mut h = Harness::start(&["https://a.test/"]);
    let (_, request) = h.hint("page.hint image");
    let effects = h.answer_with(request.unwrap(), pictures(3));
    assert!(!notice_with(&effects, "only"), "{effects:?}");
}

#[test]
fn text_mode_says_it_shows_no_pictures() {
    let mut h = Harness::start(&["https://a.test/"]);
    let (_, request) = h.hint("page.hint image");
    let view = h.shown();
    let effects = h.apply(BrowserEvent::HintTargets {
        view,
        request: request.unwrap(),
        targets: Some(HintTargets {
            targets: links(3),
            truncated: false,
        }),
    });
    assert!(!h.on());
    assert!(
        notice_with(&effects, "Text mode shows no pictures"),
        "{effects:?}"
    );
}

// ── Hint mode, the line and the prompt (docs/rewrite/prompt-2026-11-29.md) ─────────────────
//
// Three modal states take the keyboard's keys: the line (the chrome has the keyboard), the
// prompt (the chrome has it, in prompt mode) and hint mode (the page keeps it, and hint mode
// takes its keys). At most one of them is on at a time.

/// The shown page asks a confirm; returns the request.
fn ask_confirm(h: &mut Harness) -> (RequestId, Vec<Effect>) {
    use sighurt_api::prompt::Question;
    use sighurt_api::services::{Service, ServiceRequest};
    let view = h.shown();
    let id = RequestId::next();
    let effects = h.engine(EngineEvent::ServiceRequested(ServiceRequest {
        id,
        view,
        document: h.document(view),
        origin: None,
        service: Service::Ask(Question::Confirm {
            message: "Sure?".into(),
        }),
    }));
    (id, effects)
}

/// The answer `effects` give request `id`, if any.
fn answer_of(effects: &[Effect], id: RequestId) -> Option<&sighurt_api::services::ServiceResult> {
    effects.iter().find_map(|e| match e {
        Effect::Engine {
            command: EngineCommand::ResolveServiceRequest { request, result },
            ..
        } if *request == id => Some(result),
        _ => None,
    })
}

/// At most one of the three has the keyboard's keys.
fn one_modal(h: &Harness) {
    let prompt = h.state.prompt().is_some();
    let hints = h.state.hints().is_some();
    let line = h.state.focus() == KeyboardFocus::Chrome && !prompt;
    assert!(
        [prompt, hints, line].iter().filter(|on| **on).count() <= 1,
        "prompt {prompt}, hints {hints}, line {line}"
    );
}

#[test]
fn a_question_ends_hint_mode_and_takes_the_keyboard() {
    let mut h = Harness::start(&["https://a.test/"]);
    h.hinting("page.hint", links(3));
    let (id, effects) = ask_confirm(&mut h);
    assert!(h.state.prompt().is_some(), "{effects:?}");
    assert!(h.state.hints().is_none(), "the prompt ended hint mode");
    assert_eq!(h.state.focus(), KeyboardFocus::Chrome);
    assert_eq!(
        answer_of(&effects, id),
        None,
        "the question waits for the user"
    );
    one_modal(&h);
    // Hint mode's letters are the prompt's input now, not labels.
    let effects = h.type_str("a");
    assert!(semantics(&effects).is_empty(), "{effects:?}");
    assert!(h.state.prompt().is_some());
    one_modal(&h);
}

#[test]
fn page_hint_while_a_prompt_is_open_ends_the_prompt_first() {
    use sighurt_api::services::ServiceError;
    let mut h = Harness::start(&["https://a.test/"]);
    let (id, _) = ask_confirm(&mut h);
    assert!(h.state.prompt().is_some());
    let effects = h.command("page.hint");
    assert_eq!(
        answer_of(&effects, id),
        Some(&Err(ServiceError::Cancelled)),
        "a command is a way out: {effects:?}"
    );
    assert!(h.state.prompt().is_none());
    one_modal(&h);
}

#[test]
fn tab_pick_ends_hint_mode_and_page_hint_ends_tab_pick() {
    let mut h = Harness::start(&["https://a.test/", "https://b.test/"]);
    h.hinting("page.hint", links(3));
    h.command("tab.pick");
    assert!(h.state.prompt().is_some());
    assert!(h.state.hints().is_none());
    one_modal(&h);
    h.command("page.hint");
    assert!(h.state.prompt().is_none());
    one_modal(&h);
}

#[test]
fn a_question_while_the_line_is_open_is_dismissed() {
    use sighurt_api::services::ServiceError;
    let mut h = Harness::start(&["https://a.test/"]);
    h.command("location.focus");
    h.apply(BrowserEvent::Focus(KeyboardFocus::Chrome));
    assert_eq!(h.state.focus(), KeyboardFocus::Chrome);
    let (id, effects) = ask_confirm(&mut h);
    assert_eq!(answer_of(&effects, id), Some(&Err(ServiceError::Cancelled)));
    assert!(h.state.prompt().is_none());
    one_modal(&h);
    // Nor does hint mode start while the line has the keyboard.
    let (effects, request) = h.hint("page.hint");
    assert_eq!(request, None, "{effects:?}");
    assert!(h.state.hints().is_none());
    one_modal(&h);
}
