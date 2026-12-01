//! Labels: the core evaluates the frontend's tree's labels after every update, bounds and
//! contains what they say, redraws the chrome only when that changed, and survives a label
//! function that panics.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Instant;

use sighurt_api::commands::Command;
use sighurt_api::engine::{EngineCapabilities, EngineCommand};
use sighurt_api::events::EngineEvent;
use sighurt_api::ids::{DocumentGeneration, ViewId};
use sighurt_api::keymap::{Browser, Keys, Mode};
use sighurt_api::ui::{
    Component, Interface, Label, LabelFn, LabelText, Side, Span, Tone, MAX_LABEL_CHARS,
};
use sighurt_core::config::Config;
use sighurt_core::{
    update, BrowserEvent, BrowserState, Effect, Environment, Frontend, OpenRequest,
};

fn environment(frontend: Frontend, labels: Vec<Label>) -> Environment {
    let mut keys = Keys::plain();
    keys.modes.push(Mode::new("insert").indicator("INSERT"));
    let mut interface = Interface::standard();
    for label in labels {
        interface
            .tree_mut(frontend)
            .place(Component::Label(label), Side::Bottom);
    }
    assert_eq!(interface.check(), Vec::<String>::new());
    let caps = EngineCapabilities {
        page_zoom: true,
        ..EngineCapabilities::default()
    };
    Environment {
        engines: [("servo".into(), caps)].into(),
        keys,
        interface,
        frontend,
        ..Environment::default()
    }
}

fn custom(
    id: u16,
    describe: &str,
    f: impl Fn(&dyn Browser) -> Vec<Span> + Send + Sync + 'static,
) -> Label {
    Label::new(id, LabelText::Custom(LabelFn::new(describe, f)))
}

/// Place, mode and zoom, as the README's example.
fn place_mode_zoom(browser: &dyn Browser) -> Vec<Span> {
    let zoom = browser
        .tab(browser.active_tab())
        .map_or(1.0, |tab| tab.zoom);
    vec![
        Span::new(
            format!("[{}/{}] ", browser.active_tab() + 1, browser.tab_count()),
            Tone::Dim,
        ),
        Span::new(browser.mode().to_uppercase(), Tone::Accent),
        Span::new(format!(" {:.0}%", zoom * 100.0), Tone::Muted),
    ]
}

fn start(frontend: Frontend, labels: Vec<Label>) -> BrowserState {
    start_view(frontend, labels).0
}

/// [`start`], and the view its tab opened.
fn start_view(frontend: Frontend, labels: Vec<Label>) -> (BrowserState, ViewId) {
    let env = environment(frontend, labels);
    let config = Config::parse(Some("version = 1\n"), &env).unwrap();
    let mut state = BrowserState::new(config, env);
    let effects = run(
        &mut state,
        BrowserEvent::Start {
            session: None,
            open: vec![OpenRequest {
                input: "https://example.com/".into(),
                engine: None,
            }],
        },
    );
    let view = effects
        .iter()
        .find_map(|e| match e {
            Effect::OpenView { view, .. } => Some(*view),
            _ => None,
        })
        .expect("a view");
    (state, view)
}

/// Runs `event` and what the fake engine answers, and returns every effect.
fn run(state: &mut BrowserState, event: BrowserEvent) -> Vec<Effect> {
    let mut all = Vec::new();
    let mut queue = VecDeque::from([event]);
    while let Some(event) = queue.pop_front() {
        let effects = update(state, event);
        for effect in &effects {
            let event = match effect {
                Effect::OpenView { view, .. } => EngineEvent::ViewReady { view: *view },
                Effect::Engine {
                    view,
                    command:
                        EngineCommand::Navigate {
                            navigation, url, ..
                        },
                } => EngineEvent::NavigationCommitted {
                    view: *view,
                    navigation: *navigation,
                    url: url.clone(),
                    document: DocumentGeneration::next(),
                    history: None,
                },
                _ => continue,
            };
            queue.push_back(BrowserEvent::Engine {
                engine: "servo".into(),
                event,
                at: Instant::now(),
            });
        }
        all.extend(effects);
        assert!(all.len() < 10_000);
    }
    all
}

fn text(spans: &[Span]) -> String {
    spans.iter().map(|span| span.text.as_str()).collect()
}

fn redraws(effects: &[Effect]) -> bool {
    effects.iter().any(|e| matches!(e, Effect::RedrawChrome))
}

#[test]
fn a_label_follows_the_mode_the_tabs_and_the_zoom() {
    for frontend in [Frontend::Terminal, Frontend::Gui] {
        let mut state = start(frontend, vec![custom(1, "place", place_mode_zoom)]);
        assert_eq!(text(state.label(1)), "[1/1] DEFAULT 100%");
        assert_eq!(state.labels().len(), 1);
        let effects = run(
            &mut state,
            BrowserEvent::Command(Command::InputMode("insert".into())),
        );
        assert!(redraws(&effects));
        assert_eq!(text(state.label(1)), "[1/1] INSERT 100%");
        run(&mut state, BrowserEvent::Command(Command::TabNew(None)));
        assert_eq!(text(state.label(1)), "[2/2] INSERT 100%");
        run(&mut state, BrowserEvent::Command(Command::TabPrevious));
        assert_eq!(text(state.label(1)), "[1/2] INSERT 100%");
        run(&mut state, BrowserEvent::Command(Command::PageZoomIn));
        assert_eq!(text(state.label(1)), "[1/2] INSERT 110%");
        assert_eq!(state.label(1)[1].tone, Tone::Accent);
        // A label the tree doesn't have says nothing.
        assert!(state.label(2).is_empty());
    }
}

/// The labels of the other frontend's tree are not evaluated.
#[test]
fn only_the_frontends_tree_is_evaluated() {
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = calls.clone();
    let label = custom(1, "counted", move |_| {
        counted.fetch_add(1, Ordering::Relaxed);
        vec![Span::new("x", Tone::Text)]
    });
    let mut env = environment(Frontend::Gui, vec![label]);
    env.frontend = Frontend::Terminal;
    let config = Config::parse(Some("version = 1\n"), &env).unwrap();
    let mut state = BrowserState::new(config, env);
    run(&mut state, BrowserEvent::Command(Command::TabNew(None)));
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    assert!(state.labels().is_empty());
}

/// An update that changes nothing a label reads leaves its spans as they were and doesn't redraw
/// the chrome for it, so a frontend can skip it.
#[test]
fn no_change_is_identical_output() {
    let mut state = start(Frontend::Gui, vec![custom(1, "place", place_mode_zoom)]);
    let before = state.labels().to_vec();
    // The same mode again: nothing the chrome shows changes.
    let effects = run(
        &mut state,
        BrowserEvent::Command(Command::InputMode("default".into())),
    );
    assert_eq!(state.labels(), before.as_slice());
    assert!(!redraws(&effects), "{effects:?}");
    // A fixed label says its text, once.
    let mut state = start(
        Frontend::Terminal,
        vec![Label::new(4, LabelText::Fixed("hello".into()))],
    );
    assert_eq!(state.label(4), [Span::new("hello", Tone::Text)]);
    let effects = run(
        &mut state,
        BrowserEvent::Command(Command::InputMode("default".into())),
    );
    assert!(!redraws(&effects));
}

/// A label that echoes the page's title shows it contained: no control or bidi characters, at
/// most 256 characters, however long the title.
#[test]
fn a_hostile_title_stays_contained() {
    let title = |browser: &dyn Browser| {
        let tab = browser.tab(browser.active_tab());
        vec![Span::new(
            tab.and_then(|tab| tab.title).unwrap_or("").to_owned(),
            Tone::Text,
        )]
    };
    let (mut state, view) = start_view(Frontend::Terminal, vec![custom(1, "title", title)]);
    for hostile in [
        "\u{1b}]52;c;cGFzdGU=\u{7}\u{202e}gnp.exe\u{2066}\n\r\t".to_owned(),
        format!("{}\u{202e}", "ä".repeat(1 << 20)),
    ] {
        run(
            &mut state,
            BrowserEvent::Engine {
                engine: "servo".into(),
                event: EngineEvent::TitleChanged {
                    view,
                    title: Some(hostile),
                },
                at: Instant::now(),
            },
        );
        let shown = text(state.label(1));
        assert!(!shown.is_empty());
        assert!(shown.chars().count() <= MAX_LABEL_CHARS, "{}", shown.len());
        assert!(
            shown.chars().all(|c| !c.is_control()
                && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')),
            "{shown:?}"
        );
    }
}

/// A label whose function panics shows nothing, says so once, and is not called again; the
/// browser goes on, and the other labels with it.
#[test]
fn a_panicking_label_is_disabled_with_one_notice() {
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = calls.clone();
    let boom = custom(1, "the broken one", move |browser| {
        counted.fetch_add(1, Ordering::Relaxed);
        if browser.tab_count() > 1 {
            panic!("a label's panic, caught");
        }
        vec![Span::new("fine", Tone::Text)]
    });
    let mut state = start(
        Frontend::Gui,
        vec![boom, custom(2, "place", place_mode_zoom)],
    );
    assert_eq!(text(state.label(1)), "fine");
    let effects = run(&mut state, BrowserEvent::Command(Command::TabNew(None)));
    let notices: Vec<&String> = effects
        .iter()
        .filter_map(|e| match e {
            Effect::Notice { message, .. } => Some(message),
            _ => None,
        })
        .collect();
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(notices[0].contains("\"the broken one\""), "{notices:?}");
    assert!(state.label(1).is_empty());
    assert_eq!(text(state.label(2)), "[2/2] DEFAULT 100%");
    let after = calls.load(Ordering::Relaxed);
    let effects = run(&mut state, BrowserEvent::Command(Command::TabPrevious));
    assert_eq!(calls.load(Ordering::Relaxed), after, "called again");
    assert!(!effects.iter().any(|e| matches!(e, Effect::Notice { .. })));
    assert_eq!(text(state.label(2)), "[1/2] DEFAULT 100%");
}
