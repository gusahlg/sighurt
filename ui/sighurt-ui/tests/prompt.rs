//! The prompt in the standard chrome: golden images of its panel (a confirm, a text prompt, a
//! long filtered select, a password and `tab.pick`) at 100 to 200 %, and the chrome API's side of
//! it: the surface listed last, the input's text field, keys and clicks as actions, damage.
//!
//! Golden images are in tests/golden/ (prompt-*.png), rendered by the CPU backend with the bundled
//! test font. After an intended change of the look, regenerate them with
//! `SIGHURT_BLESS=1 cargo test -p sighurt-ui --test prompt` and look at every changed image.

mod common;

use common::*;
use sighurt_api::commands::Command;
use sighurt_api::geometry::{LogicalSize, SurfacePoint};
use sighurt_api::ids::PromptId;
use sighurt_api::input::{
    ButtonState, FocusEvent, Key, KeyCode, KeyEvent, KeyboardFocus, Modifiers, PointerButton,
    PointerEvent, TextPurpose,
};
use sighurt_api::prompt::{Asker, ChoiceView, InputView, PromptView};
use sighurt_api::settings::Table;
use sighurt_ui::chrome::PROMPT;
use sighurt_ui::extension::{Chrome, ChromeAction, ChromeEvent, SurfaceName, Theme};
use sighurt_ui::standard::Standard;
use sighurt_ui::{Model, Snapshot};

fn choice(label: &str, detail: Option<&str>) -> ChoiceView {
    ChoiceView {
        label: label.into(),
        detail: detail.map(Into::into),
        disabled: false,
    }
}

fn view(asker: Asker, title: &str, message: &str, choices: Vec<ChoiceView>) -> PromptView {
    PromptView {
        id: PromptId::next(),
        asker,
        title: title.into(),
        message: message.into(),
        input: None,
        selected: (!choices.is_empty()).then_some(0),
        total: choices.len(),
        choices,
        filters: false,
    }
}

fn confirm() -> PromptView {
    let message = "Delete the 14 selected messages?\nThis cannot be undone.";
    let choices = vec![choice("OK", None), choice("Cancel", None)];
    view(
        Asker::Page("mail.example.com".into()),
        "Confirm",
        message,
        choices,
    )
}

fn text_prompt() -> PromptView {
    let choices = vec![choice("OK", None), choice("Cancel", None)];
    let mut prompt = view(
        Asker::Page("notes.example.org".into()),
        "Answer the page",
        "What should the note be called?",
        choices,
    );
    prompt.input = Some(InputView {
        initial: "Untitled".into(),
        secret: false,
    });
    prompt
}

fn select() -> PromptView {
    let choices: Vec<_> = (1..=42)
        .map(|i| choice(&format!("Option number {i}"), None))
        .collect();
    let mut prompt = view(
        Asker::Page("shop.example.com".into()),
        "Choose an option",
        "",
        choices,
    );
    prompt.input = Some(InputView {
        initial: String::new(),
        secret: false,
    });
    prompt.filters = true;
    prompt.total = 120;
    prompt.selected = Some(30);
    prompt
}

fn password() -> PromptView {
    let choices = vec![choice("Sign in", None), choice("Cancel", None)];
    let mut prompt = view(
        Asker::Page("intranet.example.com".into()),
        "Sign in: password",
        "The site says: \"Staff area\"",
        choices,
    );
    prompt.input = Some(InputView {
        initial: String::new(),
        secret: true,
    });
    prompt
}

fn pick() -> PromptView {
    let tab = |title: &str, url: &str| choice(title, Some(url));
    let mut choices = vec![
        tab("Sighurt — a small browser", "https://sighurt.example/"),
        tab("Blåbärssylt och kanelbullar", "https://recept.example/sylt"),
        tab("sig://home", "sig://home"),
    ];
    choices[2].disabled = true;
    let mut prompt = view(Asker::Browser, "Pick a tab", "", choices);
    prompt.input = Some(InputView {
        initial: String::new(),
        secret: false,
    });
    prompt.filters = true;
    prompt.selected = Some(1);
    prompt
}

fn key(key: Key, text: Option<&str>) -> KeyEvent {
    KeyEvent {
        code: KeyCode(30),
        key,
        state: ButtonState::Pressed,
        repeat: false,
        modifiers: Modifiers::default(),
        consumed: Modifiers::default(),
        text: text.map(Into::into),
    }
}

fn type_text(chrome: &mut Model, text: &str) {
    for c in text.chars() {
        let c = c.to_string();
        chrome.key(&key(Key::Character(c.clone()), Some(&c)));
    }
}

/// The standard chrome with `prompt` open, the window active and the keyboard in the chrome.
fn asking(prompt: PromptView) -> Model {
    let snapshot = Snapshot {
        prompt: Some(prompt),
        ..three_tabs()
    };
    let mut chrome = chrome(800, 600, snapshot);
    chrome.window_focus(FocusEvent::Activated);
    chrome.set_focus(KeyboardFocus::Chrome);
    chrome
}

/// A confirm from a page: who asks, a two-line message, OK selected.
#[test]
fn golden_confirm() {
    let mut chrome = asking(confirm());
    golden("prompt-confirm-100", &paint(&mut chrome, PROMPT, 120));
}

/// A text prompt with its starting text replaced by typing.
#[test]
fn golden_text() {
    let mut chrome = asking(text_prompt());
    type_text(&mut chrome, "Räksmörgås");
    golden("prompt-text-125", &paint(&mut chrome, PROMPT, 150));
}

/// A long filtered select, scrolled to its selected choice, with a typed filter.
#[test]
fn golden_filtered_select() {
    let mut chrome = asking(select());
    type_text(&mut chrome, "numb");
    golden("prompt-select-100", &paint(&mut chrome, PROMPT, 120));
}

/// A password: one bullet for each character typed, never the text.
#[test]
fn golden_password() {
    let mut chrome = asking(password());
    type_text(&mut chrome, "hunter2!");
    golden("prompt-password-150", &paint(&mut chrome, PROMPT, 180));
}

/// `tab.pick`: the browser asks, choices with their addresses muted, one disabled.
#[test]
fn golden_pick() {
    let mut chrome = asking(pick());
    golden("prompt-pick-200", &paint(&mut chrome, PROMPT, 240));
}

// The chrome API.

fn standard(snapshot: Snapshot) -> Box<dyn Chrome> {
    let mut chrome: Box<dyn Chrome> = Box::new(Standard::new(fonts()));
    chrome.handle(ChromeEvent::Configure {
        theme: Theme::default(),
        settings: Table::new(),
    });
    chrome.handle(ChromeEvent::Resize(LogicalSize {
        width: 900,
        height: 600,
    }));
    chrome.handle(ChromeEvent::WindowFocus(FocusEvent::Activated));
    chrome.handle(ChromeEvent::Snapshot(snapshot));
    chrome
}

fn repaints(actions: &[ChromeAction]) -> Vec<SurfaceName> {
    let repaint = |action: &ChromeAction| match action {
        ChromeAction::Repaint(surface) => Some(*surface),
        _ => None,
    };
    actions.iter().filter_map(repaint).collect()
}

fn names(chrome: &dyn Chrome) -> Vec<SurfaceName> {
    chrome.layout().surfaces.iter().map(|s| s.name).collect()
}

fn text_field(actions: &[ChromeAction]) -> Option<Option<(SurfaceName, TextPurpose)>> {
    actions.iter().find_map(|action| match action {
        ChromeAction::TextInput(field) => {
            Some(field.as_ref().map(|f| (f.surface, f.state.purpose)))
        }
        _ => None,
    })
}

#[test]
fn the_prompt_is_the_topmost_surface_and_takes_the_keyboard() {
    let mut chrome = standard(three_tabs());
    chrome.handle(ChromeEvent::Focus(KeyboardFocus::Chrome));
    assert!(!names(&*chrome).contains(&PROMPT));

    let mut prompt = text_prompt();
    prompt.input.as_mut().unwrap().secret = true;
    prompt.input.as_mut().unwrap().initial = String::new();
    let snapshot = Snapshot {
        prompt: Some(prompt),
        ..three_tabs()
    };
    let actions = chrome.handle(ChromeEvent::Snapshot(snapshot.clone()));
    let listed = names(&*chrome);
    assert_eq!(listed.last(), Some(&PROMPT), "{listed:?}");
    assert!(repaints(&actions).contains(&PROMPT));
    // The input method goes to the prompt's surface, with the password hints.
    assert_eq!(
        text_field(&actions),
        Some(Some((PROMPT, TextPurpose::Password)))
    );

    // The same snapshot again: nothing to repaint, nothing new to report.
    let again = chrome.handle(ChromeEvent::Snapshot(snapshot.clone()));
    assert!(repaints(&again).is_empty() && text_field(&again).is_none());

    // The prompt's rectangle is inside the page area, at its top.
    let page = chrome.layout().page;
    let rect = chrome.layout().surfaces.last().unwrap().rect;
    assert!(rect.y >= page.y && rect.y + rect.height as i32 <= page.y + page.height as i32);
    assert!(rect.x >= page.x && rect.width <= page.width);

    // Typing edits the prompt's input, not the address line, and repaints the panel only.
    let typed = chrome.handle(ChromeEvent::Key(key(Key::Character("a".into()), Some("a"))));
    assert_eq!(repaints(&typed), [PROMPT]);
    assert!(typed.iter().any(|action| matches!(
        action,
        ChromeAction::PromptText { text, .. } if text.expose() == "a"
    )));
    assert!(!format!("{typed:?}").contains("\"a\""), "{typed:?}");

    // Enter and Escape are the prompt's commands.
    let enter = chrome.handle(ChromeEvent::Key(key(Key::Named("Enter".into()), None)));
    assert!(enter.contains(&ChromeAction::Command(Command::PromptAccept)));
    let escape = chrome.handle(ChromeEvent::Key(key(Key::Named("Escape".into()), None)));
    assert!(escape.contains(&ChromeAction::Command(Command::PromptCancel)));

    // Closed: the surface goes, and the address line has the field again.
    let closed = chrome.handle(ChromeEvent::Snapshot(three_tabs()));
    assert!(!names(&*chrome).contains(&PROMPT));
    assert!(matches!(text_field(&closed), Some(Some((surface, _))) if surface != PROMPT));
}

#[test]
fn a_click_on_a_choice_is_a_pick_by_index() {
    let prompt = confirm();
    let id = prompt.id;
    let snapshot = Snapshot {
        prompt: Some(prompt),
        ..three_tabs()
    };
    let mut chrome = standard(snapshot);
    chrome.handle(ChromeEvent::Focus(KeyboardFocus::Chrome));
    let surface = chrome.layout().surfaces.last().unwrap().rect;
    let button = |state, position| ChromeEvent::Pointer {
        surface: PROMPT,
        event: PointerEvent::Button {
            button: PointerButton::Left,
            state,
            position,
            modifiers: Modifiers::default(),
        },
    };
    // Clicking down the panel picks each choice, once, by its index in the prompt's choices.
    let mut picks = Vec::new();
    for y in 0..surface.height {
        let at = SurfacePoint {
            x: 60.0,
            y: f64::from(y),
        };
        chrome.handle(button(ButtonState::Pressed, at));
        for action in chrome.handle(button(ButtonState::Released, at)) {
            if let ChromeAction::PromptPick { prompt, choice } = action {
                assert_eq!(prompt, id);
                if !picks.contains(&choice) {
                    picks.push(choice);
                }
            }
        }
    }
    assert_eq!(picks, [0, 1]);
}

#[test]
fn fullscreen_still_lists_the_prompt() {
    let snapshot = Snapshot {
        prompt: Some(confirm()),
        fullscreen: true,
        status: None,
        ..three_tabs()
    };
    let mut chrome = standard(snapshot);
    assert_eq!(names(&*chrome), [PROMPT]);
    let window = chrome.layout().page;
    assert_eq!((window.x, window.y), (0, 0));
    chrome.handle(ChromeEvent::Focus(KeyboardFocus::Chrome));
    assert_eq!(names(&*chrome).last(), Some(&PROMPT));
}

/// What a page says stays in the message area: the panel is drawn the same size whatever it
/// says, and its frame is intact.
#[test]
fn hostile_text_leaves_the_frame_alone() {
    let hostile = "W".repeat(3000);
    let mut prompt = confirm();
    prompt.message = format!("{hostile}\n{hostile}");
    prompt.title = hostile.clone();
    prompt.asker = Asker::Page(hostile.clone());
    prompt.choices[0].label = hostile.clone();
    prompt.choices[1].detail = Some(hostile);
    let mut chrome = asking(prompt);
    let rect = chrome.prompt_rect();
    assert!(rect.width <= 560);
    let image = paint(&mut chrome, PROMPT, 120);
    let focus = chrome.colors().focus;
    let frame = [focus.r, focus.g, focus.b];
    for x in 0..image.width {
        for y in [0, image.height - 1] {
            assert_eq!(image.pixel(x, y)[..3], frame, "{x},{y}");
        }
    }
    for y in 0..image.height {
        for x in [0, image.width - 1] {
            assert_eq!(image.pixel(x, y)[..3], frame, "{x},{y}");
        }
    }
}

#[test]
fn a_password_is_not_in_the_model_s_debug_output() {
    let mut chrome = asking(password());
    type_text(&mut chrome, "correct-horse");
    let state = format!("{:?} {:?}", chrome.state(), chrome.snapshot());
    assert!(!state.contains("correct"), "{state}");
}
