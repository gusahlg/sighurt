//! The prompt: one question the browser puts to the user, as data.
//!
//! A page asks with [`Service::Ask`](crate::services::Service::Ask) holding a [`Question`] (a
//! JavaScript dialog, a `<select>`'s options, HTTP authentication), and is answered with
//! [`ServiceReply::Answer`](crate::services::ServiceReply::Answer) holding an [`Answer`], or
//! with [`ServiceError::Cancelled`](crate::services::ServiceError::Cancelled) when the question
//! ended without the user's answer ([`Question`] says what that means for each kind). The
//! browser asks its own questions too (`tab.pick`). The core holds at most one open prompt and
//! says what frontends draw of it as a [`PromptView`]; the user answers with the `prompt.*`
//! commands and, for the input, the chrome's own editor (docs/rewrite/prompt-2026-11-29.md).
//!
//! Must not own: when a prompt opens or ends (the core's), how it is drawn (the frontends'), or
//! an engine's dialog objects (the adapters').

use std::fmt;

use crate::ids::PromptId;

/// The most options of a `<select>` the core keeps; an adapter sends no more.
pub const MAX_CHOICES: usize = 1024;

/// The most lines of a message a frontend shows; the rest is cut with an ellipsis.
pub const MAX_MESSAGE_LINES: usize = 8;

/// The most bytes of text a prompt's input holds, typed or as its default, and of a user name
/// or a password.
pub const MAX_INPUT: usize = 4096;

/// What a page asks the user.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Question {
    /// `alert(message)`: answered `Yes`. Cancelled: dismissed, the same to the page.
    Alert {
        /// Page text.
        message: String,
    },
    /// `confirm(message)`: `Yes` (OK) or `No` (Cancel). Cancelled: `No`.
    Confirm {
        /// Page text.
        message: String,
    },
    /// `prompt(message, default)`: `Text` (OK, with what was typed) or `No` (Cancel, `null`).
    /// Cancelled: `No`.
    Text {
        /// Page text.
        message: String,
        /// What the input starts with. Page text.
        default: String,
    },
    /// `beforeunload`: the page asks to stay when it is left. `Yes` leaves, `No` stays.
    /// Cancelled **leaves**: the navigation that asked was the user's.
    Leave {
        /// Page text, if the engine gives any (modern engines show none of the page's).
        message: String,
    },
    /// A `<select>` the user opened: `Choice` (an index into `options`) or `No` (unchanged).
    /// Cancelled: unchanged.
    Select {
        /// Its options in order, the options of a group after the group's label. At most
        /// [`MAX_CHOICES`].
        options: Vec<SelectOption>,
        /// The option selected now, if any.
        selected: Option<usize>,
    },
    /// HTTP authentication: `Credentials` or `No`. Cancelled: refused.
    Credentials {
        /// The host that asks, from the request's URL (not page text).
        host: String,
        /// The realm the server names. Server text.
        realm: Option<String>,
        /// Whether a proxy asks rather than the site.
        proxy: bool,
    },
}

impl Question {
    /// Whether it is a dialog the loop guard counts: a page can open these by itself.
    pub fn is_dialog(&self) -> bool {
        matches!(
            self,
            Self::Alert { .. }
                | Self::Confirm { .. }
                | Self::Text { .. }
                | Self::Credentials { .. }
        )
    }
}

/// One option of a `<select>`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SelectOption {
    /// Page text.
    pub label: String,
    /// The label of its `<optgroup>`, if it is in one. Page text.
    pub group: Option<String>,
    /// A disabled option cannot be chosen.
    pub disabled: bool,
}

/// The user's answer to a [`Question`].
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Answer {
    /// OK, leave.
    Yes,
    /// Cancel, stay, unchanged, refused.
    No,
    /// A `Text` question's input, at most [`MAX_INPUT`] bytes.
    Text(String),
    /// The index of the option chosen in a `Select` question's `options`.
    Choice(usize),
    /// A user name and a password for `Credentials`.
    Credentials {
        /// The user name.
        user: String,
        /// The password.
        password: Secret,
    },
}

/// Text the user typed into a prompt, which may be a password: its `Debug` prints only its
/// length, it has no `Display`, and its bytes are overwritten when it is dropped. Read it with
/// [`Secret::expose`] only where it is handed on.
#[derive(Clone, Default, PartialEq, Eq, Hash)]
pub struct Secret(String);

impl Secret {
    /// Wraps `text`.
    pub fn new(text: String) -> Self {
        Self(text)
    }

    /// The text, for the engine that takes it.
    pub fn expose(&self) -> &str {
        &self.0
    }

    /// Its length in bytes.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether it is empty.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Secret({} bytes)", self.0.len())
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        // Safe Rust cannot reach the `String`'s bytes mutably except through replacement: write
        // zeros over them in place, then let them go.
        let len = self.0.len();
        self.0.clear();
        self.0.extend(std::iter::repeat_n('\0', len));
        self.0.clear();
    }
}

/// Who asks.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Asker {
    /// A page: its host (the asking frame's origin when the engine gave one, else the page's),
    /// as the core knows it, never as the page claims.
    Page(String),
    /// `sig` itself.
    Browser,
}

/// What a frontend draws of the open prompt. Strings that are page text are cut by the core to
/// 16 KiB; the frontend contains them before showing them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PromptView {
    /// Identifies this prompt (and step) until it ends: an edit or a click for another id does
    /// nothing.
    pub id: PromptId,
    /// Who asks, drawn by the frontend on a line of its own.
    pub asker: Asker,
    /// What kind of question, in `sig`'s own words ("Confirm", "Choose an option").
    pub title: String,
    /// What the asker says. Page text when a page asks; may hold newlines.
    pub message: String,
    /// The one-line input, if the question has one.
    pub input: Option<InputView>,
    /// The choices shown: every choice, or those the input's text matches when `filters`.
    pub choices: Vec<ChoiceView>,
    /// Which of `choices` Enter accepts, if any.
    pub selected: Option<usize>,
    /// How many choices there are before filtering.
    pub total: usize,
    /// Whether typing in the input filters the choices.
    pub filters: bool,
}

/// A prompt's input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputView {
    /// What it starts with; always empty when `secret`.
    pub initial: String,
    /// A password: never shown, never echoed, given to the input method with the password
    /// hints.
    pub secret: bool,
}

/// One choice of a prompt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChoiceView {
    /// What it says. Page text for a `<select>`'s options.
    pub label: String,
    /// More about it, drawn muted after the label (a tab's address, an option's group).
    pub detail: Option<String>,
    /// A disabled choice is drawn but never selected.
    pub disabled: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_never_prints_its_text() {
        let secret = Secret::new("hunter2".into());
        assert_eq!(format!("{secret:?}"), "Secret(7 bytes)");
        let answer = Answer::Credentials {
            user: "me".into(),
            password: secret.clone(),
        };
        assert!(!format!("{answer:?}").contains("hunter2"));
        assert_eq!(secret.expose(), "hunter2");
    }
}
