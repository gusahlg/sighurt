//! Link hints (`page.hint [follow|tab|copy|image]`, docs/rewrite/hints-2026-11-29.md): hint mode's
//! state, its labels and the one implementation of matching what is typed against them.
//!
//! `page.hint` asks whoever can say what one can activate in the page shown
//! ([`Effect::Hints`](crate::Effect::Hints): the frontend first, which the terminal's text mode
//! answers from its own text, then an engine with `EngineCapabilities::hints`), with a request
//! and the document. While the answer is awaited and while labels show, hint mode has the
//! keyboard: [`crate::state`] hands it every key press before the key engine sees one. Labels
//! come from `[hints] alphabet` ([`labels`]): as short as the count allows and prefix-free, so
//! a label is complete the moment it is typed. Typing narrows the labels shown; Backspace
//! takes the last character back; a character no label continues with is ignored; when one
//! label is complete its target is acted on and hint mode ends. It ends without acting on
//! Escape, any other key that types no character, any command, a click or a scroll, the page
//! area changing, a new document, the tab leaving the front, the view failing or closing, and
//! the window losing the keyboard. The keyboard never moves: it is where it was throughout.
//!
//! `image` labels pictures only ([`HintKind::Image`]) and a pick is
//! [`Effect::CopyPicture`] (the runtime fetches, converts and writes the clipboard); `follow`,
//! `tab` and `copy` never label a picture, and text mode, which shows none, gets a notice.
//!
//! Owns: hint mode's state, the labels and matching. Must not own: finding targets (engines
//! and frontends), drawing labels (frontends), or what acting does (the core's semantic action
//! and tab paths, in [`crate::state`]) or fetching a picture (the runtime).

use std::time::Instant;

use sighurt_api::commands::HintAction;
use sighurt_api::hints::{HintKind, HintTarget, HintTargets, MAX_HINT_PICTURES};
use sighurt_api::ids::{DocumentGeneration, RequestId, TabId, ViewId};
use sighurt_api::input::{
    ButtonState, FocusEvent, InputEvent, InputKind, Key, KeyEvent, KeyboardFocus,
};
use sighurt_api::semantic::{NodeId, SemanticAction};

use crate::state::{BrowserState, Effect, Fx};
use crate::tabs::bounded;

/// Whether `url` is an address a picture copy fetches: `http:`, `https:` or `data:`, in any case.
fn picture_address(url: &str) -> bool {
    let starts = |prefix: &str| {
        url.get(..prefix.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
    };
    starts("http://") || starts("https://") || starts("data:")
}

/// The alphabet labels are made of when `[hints] alphabet` is not set: the home row.
pub const DEFAULT_ALPHABET: &str = "asdfghjkl";
/// The fewest characters an alphabet has.
pub const MIN_ALPHABET: usize = 2;
/// The most characters an alphabet has.
pub const MAX_ALPHABET: usize = 32;

/// Who answered a hint request, which says what the targets' rectangles are in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HintSource {
    /// The view's engine: logical pixels of the view's target.
    Engine,
    /// The frontend, from what it shows (the terminal's text mode: cells of its page area).
    Frontend,
}

/// A target with its label.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Label {
    /// What the user types to pick it: characters of the alphabet.
    pub text: String,
    /// The target.
    pub target: HintTarget,
}

/// Hint mode, while it is on: the request, then the labels shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hints {
    pub(crate) view: ViewId,
    pub(crate) tab: TabId,
    pub(crate) document: DocumentGeneration,
    pub(crate) request: RequestId,
    pub(crate) action: HintAction,
    /// `None` until the answer came.
    pub(crate) source: Option<HintSource>,
    pub(crate) labels: Vec<Label>,
    /// What the user typed of a label so far, in the alphabet's characters.
    pub(crate) typed: String,
    /// When the user last typed a character: the activation a pick made before the answer
    /// came claims.
    pub(crate) typed_at: Option<Instant>,
}

/// What a typed character did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// No label continues with it: nothing changed.
    Ignored,
    /// Fewer labels match now, more than one or one not complete yet.
    Narrowed,
    /// This label is complete.
    Picked(Label),
}

impl Hints {
    pub(crate) fn new(
        view: ViewId,
        tab: TabId,
        document: DocumentGeneration,
        action: HintAction,
    ) -> Self {
        Self {
            view,
            tab,
            document,
            request: RequestId::next(),
            action,
            source: None,
            labels: Vec::new(),
            typed: String::new(),
            typed_at: None,
        }
    }

    /// The answer came: label the targets the action takes (every target to follow, links
    /// with an address to open or copy), in the order given, then apply what was typed while
    /// waiting, as typed. Returns how many there are, and a target already complete.
    pub(crate) fn answered(
        &mut self,
        source: HintSource,
        targets: HintTargets,
        alphabet: &[char],
    ) -> (usize, Option<Label>) {
        let takes = |target: &HintTarget| match self.action {
            HintAction::Follow => target.kind != HintKind::Image,
            HintAction::Tab | HintAction::Copy => {
                target.kind == HintKind::Link && target.href.is_some()
            }
            HintAction::Image => target.kind == HintKind::Image && target.href.is_some(),
        };
        let targets: Vec<HintTarget> = targets.targets.into_iter().filter(takes).collect();
        let texts = labels(alphabet, targets.len());
        self.labels = texts
            .into_iter()
            .zip(targets)
            .map(|(text, target)| Label { text, target })
            .collect();
        self.source = Some(source);
        let early = std::mem::take(&mut self.typed);
        let mut picked = None;
        for c in early.chars() {
            if let Step::Picked(label) = self.push(c) {
                picked = Some(label);
                break;
            }
        }
        (self.labels.len(), picked)
    }

    /// The user typed `c` (already lower-case). Before the answer it is kept to apply then.
    pub(crate) fn push(&mut self, c: char) -> Step {
        if self.source.is_none() {
            self.typed.push(c);
            return Step::Narrowed;
        }
        let mut typed = self.typed.clone();
        typed.push(c);
        let mut matching = self.labels.iter().filter(|l| l.text.starts_with(&typed));
        let Some(first) = matching.next() else {
            return Step::Ignored;
        };
        // Labels are prefix-free: a label equal to what is typed is the only one that matches.
        if first.text == typed {
            return Step::Picked(first.clone());
        }
        self.typed = typed;
        Step::Narrowed
    }

    /// [`Hints::push`], typed at `at`.
    pub(crate) fn push_at(&mut self, c: char, at: Instant) -> Step {
        let step = self.push(c);
        if step != Step::Ignored {
            self.typed_at = Some(at);
        }
        step
    }

    /// Backspace: takes the last character typed back. Whether anything changed.
    pub(crate) fn pop(&mut self) -> bool {
        self.typed.pop().is_some()
    }

    /// The view whose page is hinted.
    pub fn view(&self) -> ViewId {
        self.view
    }

    /// The document whose targets are labelled.
    pub fn document(&self) -> DocumentGeneration {
        self.document
    }

    /// What picking a label does.
    pub fn action(&self) -> HintAction {
        self.action
    }

    /// Who answered, which says what the rectangles are in; `None` while waiting.
    pub fn source(&self) -> Option<HintSource> {
        self.source
    }

    /// What has been typed of a label.
    pub fn typed(&self) -> &str {
        &self.typed
    }

    /// Every label, matching what is typed or not.
    pub fn labels(&self) -> &[Label] {
        &self.labels
    }

    /// The labels that start with what is typed: the ones to draw.
    pub fn matching(&self) -> impl Iterator<Item = &Label> {
        self.labels
            .iter()
            .filter(|label| label.text.starts_with(&self.typed))
    }
}

/// `n` labels over `alphabet`, as short as they can be and prefix-free: no label starts
/// another. Every label is `L` or `L + 1` characters long for the smallest `L` that leaves
/// room; the shorter ones come first. One target gets a one-character label.
pub fn labels(alphabet: &[char], n: usize) -> Vec<String> {
    let k = alphabet.len();
    if n == 0 || k < MIN_ALPHABET {
        return Vec::new();
    }
    // A complete tree of labels: replacing a leaf by its k children adds k - 1 leaves. Expand
    // leaves in order, shortest first, until there are enough.
    let mut leaves: std::collections::VecDeque<String> = std::collections::VecDeque::new();
    leaves.push_back(String::new());
    let mut count = 1usize;
    while count < n || leaves.front().is_some_and(String::is_empty) {
        let prefix = leaves.pop_front().expect("never empty");
        for &c in alphabet {
            let mut label = prefix.clone();
            label.push(c);
            leaves.push_back(label);
        }
        count += k - 1;
    }
    leaves.into_iter().take(n).collect()
}

/// Checks a `[hints] alphabet`: [`MIN_ALPHABET`] to [`MAX_ALPHABET`] characters, each a
/// printable, non-whitespace character that is its own lower case, none twice. Returns the
/// characters.
pub fn alphabet(text: &str) -> Result<Vec<char>, String> {
    let chars: Vec<char> = text.chars().collect();
    if !(MIN_ALPHABET..=MAX_ALPHABET).contains(&chars.len()) {
        return Err(format!(
            "[hints] alphabet has {} characters: it takes {MIN_ALPHABET} to {MAX_ALPHABET}",
            chars.len()
        ));
    }
    for (i, &c) in chars.iter().enumerate() {
        if c.is_control() || c.is_whitespace() {
            return Err(format!(
                "[hints] alphabet holds {c:?}: only printable characters, no spaces"
            ));
        }
        if c.to_lowercase().ne(std::iter::once(c)) {
            return Err(format!(
                "[hints] alphabet holds {c:?}: write it in lower case (labels are typed either way)"
            ));
        }
        if chars[..i].contains(&c) {
            return Err(format!("[hints] alphabet holds {c:?} twice"));
        }
    }
    Ok(chars)
}

/// A key a hint mode keeps to itself (Escape, Backspace, a character), or one that ends it and
/// then is handled as if hints had never been on.
enum KeyUse {
    Escape,
    Backspace,
    Char(char),
    /// A modifier on its own, or a release: nothing for hint mode.
    Pass,
    /// Anything else: hint mode ends, and the key does what it does.
    End,
}

fn key_use(key: &KeyEvent) -> KeyUse {
    if key.state != ButtonState::Pressed {
        return KeyUse::Pass;
    }
    let m = key.modifiers;
    let plain = !(m.control || m.alt || m.logo);
    match &key.key {
        Key::Named(name)
            if matches!(
                name.as_str(),
                "Shift"
                    | "Control"
                    | "Alt"
                    | "AltGraph"
                    | "Meta"
                    | "Super"
                    | "Hyper"
                    | "CapsLock"
                    | "NumLock"
            ) =>
        {
            KeyUse::Pass
        }
        Key::Named(name) if name == "Escape" && plain && !m.shift => KeyUse::Escape,
        Key::Named(name) if name == "Backspace" && plain => KeyUse::Backspace,
        Key::Dead(_) => KeyUse::Pass,
        _ => match key.text.as_deref().filter(|_| plain).map(str::chars) {
            Some(mut chars) => match (chars.next(), chars.next()) {
                (Some(c), None) => KeyUse::Char(c.to_lowercase().next().unwrap_or(c)),
                _ => KeyUse::End,
            },
            None => KeyUse::End,
        },
    }
}

impl BrowserState {
    /// Hint mode, while it is on: what frontends draw (its labels once
    /// [`Hints::source`] says who answered).
    pub fn hints(&self) -> Option<&Hints> {
        self.hints.as_ref()
    }

    /// `page.hint <action>`: asks for the targets of the page shown, replacing hint mode if it
    /// was on. Only for the front tab's page, with the page and the window having the keyboard.
    pub(crate) fn start_hints(&mut self, action: HintAction, fx: &mut Fx) {
        self.end_hints(fx);
        let tab = self.active;
        let shown = self.shown_view();
        let why = match shown.map(|view| (view, self.views[&view].document)) {
            None => "This tab shows no page to hint in.",
            Some((_, None)) => "The page has not loaded yet: there is nothing to hint.",
            Some(_) if !self.window_focused() => return,
            Some(_) if self.focus() != KeyboardFocus::Page => {
                "page.hint works while the page has the keyboard."
            }
            Some((view, Some(document))) => {
                let hints = Hints::new(view, self.tabs[tab].id, document, action);
                fx.push(Effect::Hints {
                    view,
                    request: hints.request,
                    document,
                });
                self.hints = Some(hints);
                fx.chrome = true;
                return;
            }
        };
        fx.push(Effect::Notice {
            tab: Some(self.tabs[tab].id),
            message: why.to_owned(),
        });
    }

    /// Ends hint mode without acting, if it is on.
    pub(crate) fn end_hints(&mut self, fx: &mut Fx) {
        if self.hints.take().is_some() {
            fx.chrome = true;
        }
    }

    /// Ends hint mode when what it labels is no longer what the user sees: another view or
    /// document shown, the view closing, the window or the page losing the keyboard.
    pub(crate) fn check_hints(&mut self, fx: &mut Fx) {
        let Some(hints) = &self.hints else {
            return;
        };
        let current = self.shown_view() == Some(hints.view)
            && self.views.get(&hints.view).is_some_and(|v| {
                !v.closing && v.document == Some(hints.document) && v.tab == hints.tab
            })
            && self.window_focused()
            && self.focus() == KeyboardFocus::Page;
        if !current {
            self.end_hints(fx);
        }
    }

    /// The targets for hint `request` of `view`, from `source`: `None` when nobody could
    /// answer. Dropped unless it is the request of hint mode now (and, from an engine, for its
    /// document).
    pub(crate) fn hint_targets(
        &mut self,
        view: ViewId,
        document: Option<DocumentGeneration>,
        request: RequestId,
        source: HintSource,
        targets: Option<HintTargets>,
        fx: &mut Fx,
    ) {
        let Some(hints) = self.hints.as_mut().filter(|h| {
            h.view == view
                && h.request == request
                && h.source.is_none()
                && document.is_none_or(|d| d == h.document)
        }) else {
            return;
        };
        let tab = Some(hints.tab);
        let Some(targets) = targets else {
            let engine = self
                .views
                .get(&view)
                .map_or("This engine", |v| v.engine.as_str());
            let message = format!("{engine} can't show link hints.");
            self.end_hints(fx);
            return fx.push(Effect::Notice { tab, message });
        };
        let truncated = targets.truncated;
        let alphabet = self.config.hint_alphabet().to_vec();
        let (count, picked) = hints.answered(source, targets, &alphabet);
        fx.chrome = true;
        if count == 0 {
            let message = match hints.action {
                HintAction::Follow => "Nothing to click in the visible page.",
                HintAction::Tab | HintAction::Copy => "No links in the visible page.",
                // Text mode shows no pictures: say that, not that the page has none.
                HintAction::Image if source == HintSource::Frontend => {
                    "Text mode shows no pictures: use graphics mode to copy one."
                }
                HintAction::Image => "No pictures in the visible page.",
            };
            self.end_hints(fx);
            return fx.push(Effect::Notice {
                tab,
                message: message.to_owned(),
            });
        }
        let cut = match hints.action {
            // A finder leaves pictures out without saying so, past the most it reports.
            HintAction::Image => (truncated || count >= MAX_HINT_PICTURES)
                .then(|| format!("Hints for the first {count} pictures only.")),
            _ => {
                truncated.then(|| format!("Hints for the first {count} things you can click only."))
            }
        };
        if let Some(message) = cut {
            fx.push(Effect::Notice { tab, message });
        }
        if let (Some(label), Some(at)) = (picked, hints.typed_at) {
            self.hint_picked(label, at, fx);
        }
    }

    /// A key while hint mode is on. Returns whether hint mode took it; if not, the key goes on
    /// as if hint mode had never been on (hint mode may have ended for it).
    pub(crate) fn hint_key(&mut self, event: &InputEvent, at: Instant, fx: &mut Fx) -> bool {
        if self.hints.is_none() {
            return false;
        }
        let key = match &event.kind {
            InputKind::Key(key) => key,
            // An input method's text or a paste is not a label.
            InputKind::TextInput(_) => return true,
            InputKind::Focus(FocusEvent::Deactivated) => {
                self.end_hints(fx);
                return false;
            }
            _ => return false,
        };
        let usage = key_use(key);
        if matches!(usage, KeyUse::Pass) {
            return false;
        }
        if matches!(usage, KeyUse::End) {
            self.end_hints(fx);
            return false;
        }
        // Taken: its repeats change nothing, and its release goes nowhere.
        self.keys.take(event.seat, key.code);
        if key.repeat {
            return true;
        }
        let hints = self.hints.as_mut().expect("checked above");
        match usage {
            KeyUse::Escape => self.end_hints(fx),
            KeyUse::Backspace => fx.chrome |= hints.pop(),
            KeyUse::Char(c) => match hints.push_at(c, at) {
                Step::Ignored => {}
                Step::Narrowed => fx.chrome = true,
                Step::Picked(label) => self.hint_picked(label, at, fx),
            },
            KeyUse::Pass | KeyUse::End => unreachable!("handled above"),
        }
        true
    }

    /// The user typed `label` whole at `at`: act on its target, and end hint mode.
    fn hint_picked(&mut self, label: Label, at: Instant, fx: &mut Fx) {
        let Some(hints) = self.hints.take() else {
            return;
        };
        fx.chrome = true;
        let (view, document) = (hints.view, hints.document);
        let target = label.target;
        match hints.action {
            HintAction::Follow => {
                let action = match target.kind {
                    HintKind::Field => SemanticAction::Focus(target.node),
                    _ => SemanticAction::Activate(target.node),
                };
                self.hint_pick = Some((view, document, target.node));
                self.semantic(view, document, action, target.href, at, fx);
            }
            HintAction::Tab => {
                let Some(url) = target.href.and_then(bounded) else {
                    return;
                };
                if self.refused(view, &url, fx) {
                    return;
                }
                let by = self.by_page(view);
                if let Some(tab) = self.new_tab(false, fx) {
                    self.active = tab;
                    self.navigate(tab, url, by, fx);
                    self.move_focus(KeyboardFocus::Page, fx);
                }
            }
            HintAction::Image => {
                let tab = Some(hints.tab);
                match target
                    .href
                    .and_then(bounded)
                    .filter(|url| picture_address(url))
                {
                    Some(url) => fx.push(Effect::CopyPicture {
                        view,
                        document,
                        url,
                    }),
                    None => fx.push(Effect::Notice {
                        tab,
                        message: "The picture could not be copied: its address is not one sig \
                                  fetches."
                            .to_owned(),
                    }),
                }
            }
            HintAction::Copy => {
                if let Some(url) = target.href.and_then(bounded) {
                    fx.push(Effect::ClipboardWrite(url));
                    fx.push(Effect::Notice {
                        tab: Some(hints.tab),
                        message: "Copied the link's address.".to_owned(),
                    });
                }
            }
        }
    }

    /// The engine refused an action on `node` of `document`: if it was the target a hint just
    /// followed, the user hears why.
    pub(crate) fn semantic_refused(
        &mut self,
        view: ViewId,
        document: DocumentGeneration,
        node: NodeId,
        why: &str,
        fx: &mut Fx,
    ) {
        if self.hint_pick != Some((view, document, node)) {
            return;
        }
        self.hint_pick = None;
        let tab = self.views.get(&view).map(|v| v.tab);
        let message = match why {
            "missing" | "detached" => "The page no longer has what that hint labelled.".to_owned(),
            "disabled" => "What that hint labelled is disabled.".to_owned(),
            "readonly" => "What that hint labelled is read-only.".to_owned(),
            _ => "The page refused what that hint labelled.".to_owned(),
        };
        fx.push(Effect::Notice { tab, message });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sighurt_api::geometry::SurfaceRect;
    use sighurt_api::semantic::NodeId;

    fn abc() -> Vec<char> {
        "abc".chars().collect()
    }

    fn prefix_free(labels: &[String]) -> bool {
        labels.iter().enumerate().all(|(i, a)| {
            labels
                .iter()
                .enumerate()
                .all(|(j, b)| i == j || !b.starts_with(a.as_str()))
        })
    }

    #[test]
    fn labels_are_short_distinct_and_prefix_free() {
        assert!(labels(&abc(), 0).is_empty());
        assert_eq!(labels(&abc(), 1), ["a"]);
        assert_eq!(labels(&abc(), 3), ["a", "b", "c"]);
        // Four: one leaf becomes three, so b, c and aa, ab.
        assert_eq!(labels(&abc(), 4), ["b", "c", "aa", "ab"]);
        assert_eq!(labels(&abc(), 9).len(), 9);
        assert!(labels(&abc(), 9).iter().all(|l| l.len() == 2));
        let home: Vec<char> = DEFAULT_ALPHABET.chars().collect();
        for n in [1, 2, 8, 9, 10, 80, 81, 82, 500, 729, 730] {
            let made = labels(&home, n);
            assert_eq!(made.len(), n, "{n}");
            assert!(prefix_free(&made), "{n}");
            let mut sorted = made.clone();
            sorted.sort();
            sorted.dedup();
            assert_eq!(sorted.len(), n, "{n}: distinct");
            let shortest = made.iter().map(String::len).min().unwrap();
            let longest = made.iter().map(String::len).max().unwrap();
            assert!(longest - shortest <= 1, "{n}");
            // As short as the count allows: 9^L >= n for the longest L, not for L - 1.
            assert!(9usize.pow(longest as u32) >= n);
            if longest > 1 {
                assert!(9usize.pow(longest as u32 - 1) < n, "{n}");
            }
        }
    }

    #[test]
    fn alphabets_are_checked() {
        assert_eq!(alphabet("asdf"), Ok(vec!['a', 's', 'd', 'f']));
        assert!(alphabet("a").is_err());
        assert!(alphabet("aa").is_err());
        assert!(alphabet("aB").is_err());
        assert!(alphabet("a b").is_err());
        assert!(alphabet("a\u{7}").is_err());
        assert!(alphabet("abcdefghijklmnopqrstuvwxyz0123456").is_err());
        assert!(alphabet("äö;").is_ok());
    }

    fn target(node: u64, kind: HintKind, href: Option<&str>) -> HintTarget {
        HintTarget {
            node: NodeId(node),
            rect: SurfaceRect::default(),
            kind,
            href: href.map(str::to_owned),
        }
    }

    fn hints(action: HintAction) -> Hints {
        Hints::new(
            ViewId::next(),
            TabId::next(),
            DocumentGeneration::next(),
            action,
        )
    }

    #[test]
    fn typing_narrows_ignores_and_picks() {
        let mut h = hints(HintAction::Follow);
        let targets = HintTargets {
            targets: (1..=4).map(|n| target(n, HintKind::Button, None)).collect(),
            truncated: false,
        };
        assert_eq!(h.answered(HintSource::Engine, targets, &abc()), (4, None));
        assert_eq!(h.matching().count(), 4);
        assert_eq!(h.push('z'), Step::Ignored);
        assert_eq!(h.push('a'), Step::Narrowed);
        assert_eq!(h.typed(), "a");
        assert_eq!(
            h.matching().map(|l| l.text.as_str()).collect::<Vec<_>>(),
            ["aa", "ab"]
        );
        // "ac" is no label.
        assert_eq!(h.push('c'), Step::Ignored);
        assert!(h.pop());
        assert!(!h.pop());
        assert_eq!(h.matching().count(), 4);
        match h.push('b') {
            Step::Picked(label) => assert_eq!(label.target.node, NodeId(1)),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn what_is_typed_while_waiting_applies_to_the_answer() {
        let mut h = hints(HintAction::Follow);
        assert_eq!(h.push('a'), Step::Narrowed);
        assert_eq!(h.push('b'), Step::Narrowed);
        let targets = HintTargets {
            targets: (1..=4).map(|n| target(n, HintKind::Link, None)).collect(),
            truncated: false,
        };
        let (count, picked) = h.answered(HintSource::Frontend, targets, &abc());
        assert_eq!(count, 4);
        assert_eq!(picked.map(|l| l.target.node), Some(NodeId(4)));
    }

    #[test]
    fn tab_and_copy_label_only_links_with_an_address() {
        for action in [HintAction::Tab, HintAction::Copy] {
            let mut h = hints(action);
            let targets = HintTargets {
                targets: vec![
                    target(1, HintKind::Link, Some("https://a.example/")),
                    target(2, HintKind::Link, None),
                    target(3, HintKind::Button, Some("https://b.example/")),
                    target(4, HintKind::Link, Some("https://c.example/")),
                ],
                truncated: false,
            };
            assert_eq!(h.answered(HintSource::Engine, targets, &abc()), (2, None));
            let nodes: Vec<u64> = h.labels().iter().map(|l| l.target.node.0).collect();
            assert_eq!(nodes, [1, 4]);
        }
    }
}
