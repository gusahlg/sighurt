//! The questions Servo asks the user (`docs/rewrite/prompt-2026-11-29.md`, section 8) as
//! `Service::Ask`, and the answers carried back to the object Servo handed over.
//!
//! Servo 0.7 asks five ways: a [`SimpleDialog`] (`alert`, `confirm`, `prompt`), a
//! [`SelectElement`], `request_authentication` ([`AuthenticationRequest`]) and `request_unload`
//! ([`AllowOrDenyRequest`], asked only when a `beforeunload` handler cancelled or set a return
//! value). The runtime holds the object against a `RequestId` ([`crate::view::Pending::Ask`])
//! and gives it to [`Held::resolve`] once, with the browser's answer; dropping it unanswered
//! (a withdrawn question, a replaced document, a closed view, shutdown) is Servo's own default,
//! which is what the question's "cancelled" means: an alert is acknowledged, a confirm and a
//! prompt are cancelled, a select submits unchanged, authentication is refused and an unload is
//! **allowed** (the page is left).
//!
//! The decisions are pure functions of the answer, so they are tested without Servo.
//!
//! Must not own: when a question is asked or ended (the core's and the runtime's), or how it is
//! shown. A password is never logged or put in a debug line.

use servo::SelectElementOptionOrOptgroup;
use servo::{
    AllowOrDenyRequest, AuthenticationRequest, EmbedderControlId, SelectElement, SimpleDialog,
};
use sighurt_api::prompt::{Answer, Question, SelectOption, MAX_CHOICES, MAX_INPUT};
use sighurt_api::services::{ServiceReply, ServiceResult};

/// What Servo is waiting on for a question.
pub(crate) enum Held {
    Dialog(EmbedderControlId, SimpleDialog),
    /// A `<select>` and, for each flattened option, Servo's id for it.
    Select(EmbedderControlId, SelectElement, Vec<usize>),
    Unload(AllowOrDenyRequest),
    Authentication(AuthenticationRequest),
}

impl Held {
    /// The control a withdrawal (`hide_embedder_control`) names, for dialogs and selects.
    pub fn control(&self) -> Option<EmbedderControlId> {
        match self {
            Self::Dialog(id, _) | Self::Select(id, ..) => Some(*id),
            Self::Unload(_) | Self::Authentication(_) => None,
        }
    }

    /// Carries out the browser's answer on Servo's object, which it consumes.
    pub fn resolve(self, result: ServiceResult) {
        match self {
            Self::Dialog(_, SimpleDialog::Alert(dialog)) => dialog.confirm(),
            Self::Dialog(_, SimpleDialog::Confirm(dialog)) => match confirmed(&result) {
                true => dialog.confirm(),
                false => dialog.dismiss(),
            },
            Self::Dialog(_, SimpleDialog::Prompt(mut dialog)) => match typed(&result) {
                Some(text) => {
                    dialog.set_current_value(&text);
                    dialog.confirm();
                }
                None => dialog.dismiss(),
            },
            Self::Select(_, mut select, ids) => {
                if let Some(id) = chosen(&result, &ids) {
                    select.select(vec![id]);
                }
                select.submit();
            }
            Self::Unload(request) => match stays(&result) {
                true => request.deny(),
                false => request.allow(),
            },
            Self::Authentication(request) => {
                // Anything but credentials drops it, which refuses (Servo answers `None`).
                if let Some((user, password)) = credentials(&result) {
                    request.authenticate(user, password);
                }
            }
        }
    }
}

/// `confirm()`: OK only for `Yes`.
fn confirmed(result: &ServiceResult) -> bool {
    matches!(result, Ok(ServiceReply::Answer(Answer::Yes)))
}

/// `prompt()`: the typed text for OK, cut to [`MAX_INPUT`] bytes; `None` is Cancel.
fn typed(result: &ServiceResult) -> Option<String> {
    match result {
        Ok(ServiceReply::Answer(Answer::Text(text))) => Some(cut(text, MAX_INPUT).to_owned()),
        _ => None,
    }
}

/// `beforeunload`: the user asked to stay. Every other outcome leaves, as Servo always did.
fn stays(result: &ServiceResult) -> bool {
    matches!(result, Ok(ServiceReply::Answer(Answer::No)))
}

/// A `<select>`: Servo's id of the option chosen, if the answer names one of `ids`.
fn chosen(result: &ServiceResult, ids: &[usize]) -> Option<usize> {
    match result {
        Ok(ServiceReply::Answer(Answer::Choice(index))) => ids.get(*index).copied(),
        _ => None,
    }
}

/// HTTP authentication: the user name and the password, for `Credentials` only.
fn credentials(result: &ServiceResult) -> Option<(String, String)> {
    match result {
        Ok(ServiceReply::Answer(Answer::Credentials { user, password })) => Some((
            cut(user, MAX_INPUT).to_owned(),
            cut(password.expose(), MAX_INPUT).to_owned(),
        )),
        _ => None,
    }
}

/// `text` cut to at most `max` bytes on a char boundary.
fn cut(text: &str, max: usize) -> &str {
    let mut end = text.len().min(max);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// A `<select>`'s options and optgroups flattened in order (an option of a group carries the
/// group's label), at most [`MAX_CHOICES`], with Servo's id of each flattened option.
pub(crate) fn flatten(
    options: &[SelectElementOptionOrOptgroup],
) -> (Vec<SelectOption>, Vec<usize>) {
    let mut flat = Vec::new();
    let mut ids = Vec::new();
    let mut add = |option: &servo::SelectElementOption, group: Option<&str>| {
        if flat.len() < MAX_CHOICES {
            flat.push(SelectOption {
                label: option.label.clone(),
                group: group.map(str::to_owned),
                disabled: option.is_disabled,
            });
            ids.push(option.id);
        }
    };
    for entry in options {
        match entry {
            SelectElementOptionOrOptgroup::Option(option) => add(option, None),
            SelectElementOptionOrOptgroup::Optgroup { label, options } => {
                for option in options {
                    add(option, Some(label));
                }
            }
        }
    }
    (flat, ids)
}

/// The flattened index of the first of `selected` (Servo's ids) that is among `ids`.
pub(crate) fn selected_index(selected: &[usize], ids: &[usize]) -> Option<usize> {
    selected
        .iter()
        .find_map(|id| ids.iter().position(|candidate| candidate == id))
}

/// The question for a dialog, from its kind and what it says.
pub(crate) fn dialog_question(dialog: &SimpleDialog) -> Question {
    match dialog {
        SimpleDialog::Alert(d) => Question::Alert {
            message: d.message().to_owned(),
        },
        SimpleDialog::Confirm(d) => Question::Confirm {
            message: d.message().to_owned(),
        },
        SimpleDialog::Prompt(d) => Question::Text {
            message: d.message().to_owned(),
            default: cut(d.current_value(), MAX_INPUT).to_owned(),
        },
    }
}

#[cfg(test)]
mod tests {
    use servo::SelectElementOption;
    use sighurt_api::prompt::Secret;
    use sighurt_api::services::ServiceError;

    use super::*;

    fn option(id: usize, label: &str, disabled: bool) -> SelectElementOption {
        SelectElementOption {
            id,
            label: label.into(),
            is_disabled: disabled,
        }
    }

    fn answer(answer: Answer) -> ServiceResult {
        Ok(ServiceReply::Answer(answer))
    }

    #[test]
    fn options_and_groups_flatten_in_order_with_their_ids() {
        let options = vec![
            SelectElementOptionOrOptgroup::Option(option(0, "none", false)),
            SelectElementOptionOrOptgroup::Optgroup {
                label: "Fruit".into(),
                options: vec![option(1, "apple", false), option(2, "pear", true)],
            },
            SelectElementOptionOrOptgroup::Option(option(3, "other", false)),
        ];
        let (flat, ids) = flatten(&options);
        assert_eq!(ids, [0, 1, 2, 3]);
        let shown: Vec<_> = flat
            .iter()
            .map(|o| (o.label.as_str(), o.group.as_deref(), o.disabled))
            .collect();
        assert_eq!(
            shown,
            [
                ("none", None, false),
                ("apple", Some("Fruit"), false),
                ("pear", Some("Fruit"), true),
                ("other", None, false),
            ]
        );
    }

    #[test]
    fn a_flattened_select_has_at_most_max_choices() {
        let many = (0..MAX_CHOICES + 10)
            .map(|i| SelectElementOptionOrOptgroup::Option(option(i, "x", false)))
            .collect::<Vec<_>>();
        let (flat, ids) = flatten(&many);
        assert_eq!((flat.len(), ids.len()), (MAX_CHOICES, MAX_CHOICES));
    }

    #[test]
    fn the_selected_option_is_the_first_known_one() {
        let ids = [5, 6, 9];
        assert_eq!(selected_index(&[9, 5], &ids), Some(2));
        assert_eq!(selected_index(&[7, 6], &ids), Some(1));
        assert_eq!(selected_index(&[7], &ids), None);
        assert_eq!(selected_index(&[], &ids), None);
    }

    #[test]
    fn a_choice_maps_back_to_servos_id() {
        let ids = [5, 6, 9];
        assert_eq!(chosen(&answer(Answer::Choice(2)), &ids), Some(9));
        assert_eq!(chosen(&answer(Answer::Choice(3)), &ids), None);
        assert_eq!(chosen(&answer(Answer::No), &ids), None);
        assert_eq!(chosen(&Err(ServiceError::Cancelled), &ids), None);
    }

    #[test]
    fn only_yes_confirms() {
        assert!(confirmed(&answer(Answer::Yes)));
        assert!(!confirmed(&answer(Answer::No)));
        assert!(!confirmed(&answer(Answer::Text("yes".into()))));
        assert!(!confirmed(&Err(ServiceError::Cancelled)));
    }

    #[test]
    fn a_prompt_takes_text_cut_on_a_char_boundary() {
        assert_eq!(typed(&answer(Answer::Text("hi".into()))), Some("hi".into()));
        assert_eq!(typed(&answer(Answer::No)), None);
        assert_eq!(typed(&answer(Answer::Yes)), None);
        assert_eq!(typed(&Err(ServiceError::Cancelled)), None);
        // 2-byte chars: an odd limit would cut one in half.
        let long = "é".repeat(MAX_INPUT);
        let cutoff = typed(&answer(Answer::Text(long))).unwrap();
        assert_eq!(cutoff.len(), MAX_INPUT);
        assert!(cutoff.chars().all(|c| c == 'é'));
    }

    #[test]
    fn only_an_explicit_no_stays_on_the_page() {
        assert!(stays(&answer(Answer::No)));
        assert!(!stays(&answer(Answer::Yes)));
        assert!(!stays(&Err(ServiceError::Cancelled)));
        assert!(!stays(&answer(Answer::Choice(0))));
    }

    #[test]
    fn only_credentials_authenticate() {
        let ok = answer(Answer::Credentials {
            user: "me".into(),
            password: Secret::new("pw".into()),
        });
        assert_eq!(credentials(&ok), Some(("me".into(), "pw".into())));
        assert_eq!(credentials(&answer(Answer::No)), None);
        assert_eq!(credentials(&Err(ServiceError::Cancelled)), None);
    }
}
