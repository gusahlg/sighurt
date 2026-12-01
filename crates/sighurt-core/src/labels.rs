//! What the labels of the running frontend's tree say ([`Labels`]): evaluated after every
//! update of the core with its read-only view of the browser, bounded and contained
//! (`sighurt_api::ui::contain_spans`), and kept, so a frontend reads them where it builds what
//! its chrome shows and draws a label again only when it changed. Nothing else evaluates them:
//! no timer.
//!
//! A label's function that panics is caught ([`crate::guard`]), shows nothing and is not
//! called again while the tree has that same function; one notice names it.
//!
//! Must not own: where a label is or how it is drawn (the frontends'), or what a tree may be
//! (`sighurt_api::ui`'s check).

use sighurt_api::keymap::Browser;
use sighurt_api::ui::{contain_spans, Component, LabelText, Node, Span, Tone};

/// The labels of one tree, as they were last evaluated.
#[derive(Debug, Default)]
pub(crate) struct Labels {
    /// Each label's id and what it says, contained, in tree order.
    shown: Vec<(u16, Vec<Span>)>,
    /// The labels whose function panicked, by id, while the tree is [`Labels::tree`].
    disabled: Vec<u16>,
    /// The tree the labels were evaluated for.
    tree: Option<Node>,
}

impl Labels {
    /// Evaluates `tree`'s labels with `browser`. Returns whether what they say changed, and a
    /// notice for each function that panicked now.
    pub(crate) fn update(&mut self, tree: &Node, browser: &dyn Browser) -> (bool, Vec<String>) {
        if self.tree.as_ref() != Some(tree) {
            self.tree = Some(tree.clone());
            self.disabled.clear();
        }
        let mut notices = Vec::new();
        let mut shown = Vec::new();
        for (component, _) in tree.components() {
            let Component::Label(label) = component else {
                continue;
            };
            let spans = match &label.text {
                LabelText::Fixed(text) => vec![Span::new(text.as_str(), Tone::Text)],
                LabelText::Custom(_) if self.disabled.contains(&label.id) => Vec::new(),
                LabelText::Custom(text) => {
                    match crate::guard::guard(&text.describe, || (text.run)(browser)) {
                        Ok(spans) => spans,
                        Err(_) => {
                            self.disabled.push(label.id);
                            notices.push(format!(
                                "The label {:?} failed (its function panicked); it shows \
                                 nothing until the interface changes or sig starts again.",
                                text.describe
                            ));
                            Vec::new()
                        }
                    }
                }
            };
            shown.push((label.id, contain_spans(spans)));
        }
        let changed = shown != self.shown;
        if changed {
            self.shown = shown;
        }
        (changed, notices)
    }

    /// Each label's id and what it says, in tree order.
    pub(crate) fn shown(&self) -> &[(u16, Vec<Span>)] {
        &self.shown
    }
}
