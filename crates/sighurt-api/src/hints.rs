//! Link hints: the things one can activate that are visible in a view's viewport now, as an
//! engine (or a frontend that shows the page as text) reports them for `page.hint`.
//!
//! The core asks with an [`EngineCommand::Hints`](crate::engine::EngineCommand::Hints) request
//! naming the document; the answer is [`EngineEvent::HintTargets`](crate::events::EngineEvent)
//! with the same request and document, or the frontend's
//! `BrowserEvent::HintTargets` when it answered itself. Each target names the [`NodeId`] the
//! semantic actions take ([`crate::semantic`]), so following one is an ordinary
//! `SemanticAction` on that node of that document: the label never reaches the page, and a
//! label can only act on the node the engine reported for it.
//!
//! Everything here but the rectangles' numbers is page data: an `href` is untrusted and
//! bounded like a snapshot's ([`crate::semantic::MAX_STRING_BYTES`], left out whole when
//! longer, never cut). [`HintTargets::check`] holds the bounds again; the runtime drops an
//! answer that fails it. A picture ([`HintKind::Image`], for `page.hint image`) is its `href`,
//! the address the runtime fetches.
//!
//! Owns: the targets' shape and bounds. Must not own: finding them (engines and
//! `sighurt-semantic`), labels and matching (the core), or drawing (the frontends).

use std::fmt;

use crate::geometry::SurfaceRect;
use crate::semantic::{NodeId, MAX_STRING_BYTES};

/// Most targets one answer carries. A page with more visible is cut at this many, in document
/// order, and the answer says it was [`truncated`](HintTargets::truncated).
pub const MAX_HINT_TARGETS: usize = 500;

/// Most pictures ([`HintKind::Image`]) a finder puts in one answer, after its other targets and
/// in what room they leave. Pictures it leaves out do not make the answer `truncated`, which is
/// about what one can click: an answer with this many pictures may have left some out.
pub const MAX_HINT_PICTURES: usize = 100;

/// What a target is, which decides what following it does and whether `tab`, `copy` and `image`
/// take it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum HintKind {
    /// A link: following it is a click on it; `tab` and `copy` take its `href`.
    Link,
    /// A button (a `<button>`, a submit or reset input, `role=button`, a `<summary>`).
    Button,
    /// A text field or text area: following it focuses it.
    Field,
    /// Anything else one can activate: a checkbox, a radio button, a select, an element with
    /// a click handler role or a tabindex.
    #[default]
    Other,
    /// A picture (`page.hint image` only): a visible `<img>` whose current source is an
    /// absolute `http:`, `https:` or `data:` address. `follow` does not label it.
    Image,
}

/// One thing one can activate.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HintTarget {
    /// The node the semantic actions take, in the answer's document.
    pub node: NodeId,
    /// Where it is. From an engine: logical pixels, surface-local to the view's target (the
    /// page area), the part of the element's first box inside the viewport. From a frontend
    /// that answered itself: that frontend's own units (the terminal's text mode: cells of its
    /// page area, `width` the link's cells on its first line, `height` 1).
    pub rect: SurfaceRect,
    /// What it is.
    pub kind: HintKind,
    /// A link's absolute address, or a picture's ([`HintKind::Image`]: its `http:`, `https:`
    /// or `data:` source); at most [`MAX_STRING_BYTES`].
    pub href: Option<String>,
}

/// An answer: the visible targets, in document order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HintTargets {
    /// The targets; at most [`MAX_HINT_TARGETS`].
    pub targets: Vec<HintTarget>,
    /// Whether there were more than the answer holds (or than the finder's budget reached).
    pub truncated: bool,
}

/// Why an answer is malformed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HintsError {
    /// More than [`MAX_HINT_TARGETS`] targets.
    TooMany(usize),
    /// Two targets name the same node (both pictures, or neither).
    DuplicateNode(NodeId),
    /// An `href` over [`MAX_STRING_BYTES`].
    LongHref(NodeId),
}

impl fmt::Display for HintsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooMany(n) => write!(f, "{n} hint targets (at most {MAX_HINT_TARGETS})"),
            Self::DuplicateNode(id) => write!(f, "node {} is two targets", id.0),
            Self::LongHref(id) => write!(f, "node {}'s address is over its bound", id.0),
        }
    }
}

impl std::error::Error for HintsError {}

impl HintTargets {
    /// Checks the bounds: at most [`MAX_HINT_TARGETS`], one target per node (and kind of target: a picture and another), every `href`
    /// within [`MAX_STRING_BYTES`].
    pub fn check(&self) -> Result<(), HintsError> {
        if self.targets.len() > MAX_HINT_TARGETS {
            return Err(HintsError::TooMany(self.targets.len()));
        }
        let mut seen = std::collections::HashSet::with_capacity(self.targets.len());
        for target in &self.targets {
            // A node may be a picture and something else too: `image` and the other actions
            // take each kind apart.
            if !seen.insert((target.node, target.kind == HintKind::Image)) {
                return Err(HintsError::DuplicateNode(target.node));
            }
            if target
                .href
                .as_ref()
                .is_some_and(|h| h.len() > MAX_STRING_BYTES)
            {
                return Err(HintsError::LongHref(target.node));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(node: u64) -> HintTarget {
        HintTarget {
            node: NodeId(node),
            ..HintTarget::default()
        }
    }

    #[test]
    fn bounds_hold() {
        let ok = HintTargets {
            targets: vec![target(1), target(2)],
            truncated: false,
        };
        assert_eq!(ok.check(), Ok(()));
        let twice = HintTargets {
            targets: vec![target(1), target(1)],
            truncated: false,
        };
        assert_eq!(twice.check(), Err(HintsError::DuplicateNode(NodeId(1))));
        let many = HintTargets {
            targets: (0..=MAX_HINT_TARGETS as u64).map(target).collect(),
            truncated: true,
        };
        assert_eq!(many.check(), Err(HintsError::TooMany(MAX_HINT_TARGETS + 1)));
        let mut long = target(3);
        long.href = Some("x".repeat(MAX_STRING_BYTES + 1));
        let long = HintTargets {
            targets: vec![long],
            truncated: false,
        };
        assert_eq!(long.check(), Err(HintsError::LongHref(NodeId(3))));
    }
}
