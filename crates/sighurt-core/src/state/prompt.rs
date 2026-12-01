//! The prompt: the one question the browser puts to the user (docs/rewrite/prompt-2026-11-29.md).
//!
//! A page's [`Service::Ask`] or [`Service::Permission`] request, or the browser's own question
//! (`tab.pick`), becomes the one open prompt, or queues behind the open one when the same
//! document asks again. While it is open the chrome has the keyboard and is in prompt mode: it
//! reports edits of the input ([`BrowserEvent::PromptText`](super::BrowserEvent::PromptText)) and
//! clicks on choices ([`BrowserEvent::PromptPick`](super::BrowserEvent::PromptPick)), and its
//! Enter, Escape and arrows run `prompt.accept`, `prompt.cancel`, `prompt.next` and
//! `prompt.previous`. A page's prompt references its pending request, so every way out of it
//! answers that request once, and a request that ended elsewhere (a replaced document, a closed
//! view, the engine's withdrawal) closes it.
//!
//! Must not own: drawing or editing the input (the frontends'), the engines' dialog objects (the
//! adapters'), or the permission machine's memory (`state`'s `permission_answered`).

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use sighurt_api::ids::{DocumentGeneration, PromptId, RequestId, TabId, ViewId};
use sighurt_api::input::KeyboardFocus;
use sighurt_api::prompt::{
    Answer, Asker, ChoiceView, InputView, PromptView, Question, Secret, SelectOption, MAX_CHOICES,
    MAX_INPUT,
};
use sighurt_api::services::{Permission, ServiceError, ServiceReply, ServiceResult};
use url::Url;

use super::{answer, notice, BrowserState, Effect, Fx};
use crate::permissions::Pending;
use crate::tabs::clamp;

/// The most questions of the open prompt's document that wait behind it.
pub const MAX_QUEUED: usize = 3;

/// The most dialogs one document opens within [`DIALOG_WINDOW`] before the rest are dismissed.
pub const MAX_DIALOGS: usize = 3;

/// The time [`MAX_DIALOGS`] counts over.
pub const DIALOG_WINDOW: Duration = Duration::from_secs(10);

/// A select with more options than this filters them by typing.
const FILTER_FROM: usize = 10;

/// The longest label or detail of a choice the core keeps, in bytes.
const MAX_LABEL: usize = 1024;

/// What a page asks, as the core keeps it.
#[derive(Clone, Debug)]
pub(crate) enum Asked {
    /// `Service::Ask`.
    Question(Question),
    /// `Service::Permission`.
    Permission(Permission),
}

/// A page's question waiting behind the open prompt.
#[derive(Clone, Debug)]
pub(crate) struct Queued {
    request: RequestId,
    view: ViewId,
    host: String,
    asked: Asked,
}

/// What a dialog's document has asked: the loop guard.
#[derive(Clone, Debug, Default)]
pub(crate) struct Dialogs {
    document: Option<DocumentGeneration>,
    times: VecDeque<Instant>,
    /// Its further dialogs are dismissed.
    silenced: bool,
    /// It was told that a question it asked from the background was dismissed.
    told: bool,
}

impl Dialogs {
    /// The record for `document`, a new one if it is another document's.
    fn of(&mut self, document: DocumentGeneration) -> &mut Self {
        if self.document != Some(document) {
            *self = Self {
                document: Some(document),
                ..Self::default()
            };
        }
        self
    }
}

/// What accepting a choice means.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Value {
    Accept,
    Refuse,
    Option(usize),
    Tab(TabId),
}

#[derive(Clone, Debug)]
struct Choice {
    label: String,
    detail: Option<String>,
    disabled: bool,
    value: Value,
}

/// Whose prompt it is.
#[derive(Clone, Debug)]
enum Owner {
    Page {
        request: RequestId,
        view: ViewId,
        asked: Asked,
        /// The user name typed in the first step of `Credentials`.
        user: Option<String>,
    },
    /// `tab.pick`.
    TabPick,
}

/// The open prompt.
#[derive(Clone, Debug)]
pub(crate) struct Open {
    id: PromptId,
    owner: Owner,
    asker: Asker,
    title: String,
    message: String,
    input: Option<InputView>,
    /// What the chrome says is typed in the input.
    typed: Secret,
    choices: Vec<Choice>,
    /// The choices shown, as indexes into `choices`.
    shown: Vec<usize>,
    /// Which of `shown` is selected.
    selected: Option<usize>,
    filters: bool,
    /// The front tab when it opened.
    tab: Option<TabId>,
}

impl Open {
    fn view(&self) -> Option<ViewId> {
        match self.owner {
            Owner::Page { view, .. } => Some(view),
            Owner::TabPick => None,
        }
    }

    fn request(&self) -> Option<RequestId> {
        match self.owner {
            Owner::Page { request, .. } => Some(request),
            Owner::TabPick => None,
        }
    }

    fn host(&self) -> &str {
        match &self.asker {
            Asker::Page(host) => host,
            Asker::Browser => "sig",
        }
    }

    /// Filters the choices by what is typed, keeping the selected one if it is still shown.
    fn refilter(&mut self) {
        let was = self.selected.map(|at| self.shown[at]);
        let needle = self.typed.expose().to_lowercase();
        let needle = needle.trim();
        self.shown = (0..self.choices.len())
            .filter(|&i| {
                let choice = &self.choices[i];
                !self.filters
                    || needle.is_empty()
                    || choice.label.to_lowercase().contains(needle)
                    || choice
                        .detail
                        .as_ref()
                        .is_some_and(|d| d.to_lowercase().contains(needle))
            })
            .collect();
        let kept = was.and_then(|was| self.shown.iter().position(|&i| i == was));
        self.selected = kept.or_else(|| self.first_enabled(0, 1));
    }

    /// The first enabled shown choice from `from`, stepping by `step` (1 or -1), wrapping.
    fn first_enabled(&self, from: usize, step: isize) -> Option<usize> {
        let n = self.shown.len();
        (0..n)
            .map(|k| (from as isize + step * k as isize).rem_euclid(n as isize) as usize)
            .find(|&at| !self.choices[self.shown[at]].disabled)
    }

    fn step(&mut self, step: isize) {
        let n = self.shown.len() as isize;
        if n == 0 {
            return;
        }
        let from = match self.selected {
            Some(at) => (at as isize + step).rem_euclid(n) as usize,
            None => 0,
        };
        self.selected = self.first_enabled(from, step).or(self.selected);
    }

    fn selected_value(&self) -> Option<Value> {
        let choice = &self.choices[self.shown[self.selected?]];
        (!choice.disabled).then_some(choice.value)
    }
}

fn choice(label: &str, value: Value) -> Choice {
    Choice {
        label: label.into(),
        detail: None,
        disabled: false,
        value,
    }
}

/// `text` cut to `max` bytes at a character boundary.
fn cut(mut text: String, max: usize) -> String {
    if text.len() > max {
        let mut end = max;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
    text
}

fn permission_words(permission: Permission) -> &'static str {
    match permission {
        Permission::Camera => "wants to use your camera",
        Permission::Microphone => "wants to use your microphone",
        Permission::Geolocation => "wants to know your location",
        Permission::ScreenCapture => "wants to capture your screen",
    }
}

impl BrowserState {
    /// The open prompt, as frontends draw it.
    pub fn prompt(&self) -> Option<PromptView> {
        let open = self.prompt.as_ref()?;
        let choices = open
            .shown
            .iter()
            .map(|&i| {
                let c = &open.choices[i];
                ChoiceView {
                    label: c.label.clone(),
                    detail: c.detail.clone(),
                    disabled: c.disabled,
                }
            })
            .collect();
        Some(PromptView {
            id: open.id,
            asker: open.asker.clone(),
            title: open.title.clone(),
            message: open.message.clone(),
            input: open.input.clone(),
            choices,
            selected: open.selected,
            total: open.choices.len(),
            filters: open.filters,
        })
    }

    /// The view whose page has a prompt open: it keeps its focus in its engine while the chrome
    /// has the keyboard, as a page with a file chooser does (Servo closes a `<select>`'s popup
    /// when its page is blurred).
    pub(crate) fn prompt_view(&self) -> Option<ViewId> {
        self.prompt.as_ref().and_then(Open::view)
    }

    /// The host a page's request asks as: the asking frame's origin when the engine gave one,
    /// else the page's host.
    fn asking_host(&self, view: ViewId, origin: Option<&str>) -> String {
        let host_of = |address: &str| {
            Url::parse(address)
                .ok()
                .and_then(|url| url.host_str().map(str::to_owned))
        };
        origin
            .map(|origin| host_of(origin).unwrap_or_else(|| origin.to_owned()))
            .or_else(|| self.views[&view].url.as_deref().and_then(host_of))
            .unwrap_or_else(|| "A page".into())
    }

    /// A page asks `asked` with `request`, already in [`BrowserState::requests`] (its document
    /// checked, the one its tab shows). It opens a prompt, queues behind the open one, or is
    /// answered at once (docs/rewrite/prompt-2026-11-29.md, §3).
    pub(crate) fn ask(
        &mut self,
        (request, view, document): (RequestId, ViewId, DocumentGeneration),
        origin: Option<&str>,
        asked: Asked,
        at: Instant,
        fx: &mut Fx,
    ) {
        let host = self.asking_host(view, origin);
        let refuse = |state: &mut Self, error: ServiceError, fx: &mut Fx| {
            state.requests.remove(request);
            fx.push(answer(view, request, Err(error)));
        };
        let tab = self.views[&view].tab;
        let front = self.tabs.get(self.active).map(|t| t.id) == Some(tab)
            && self.shown_view() == Some(view)
            && self.window_focused()
            && !self.input_held();
        let same = self
            .prompt
            .as_ref()
            .and_then(Open::view)
            .is_some_and(|open| open == view);
        let keyboard = self.focused_view() == Some(view) || same;
        if !front || !keyboard {
            let dialogs = self
                .views
                .get_mut(&view)
                .expect("asking")
                .dialogs
                .of(document);
            if !dialogs.told {
                dialogs.told = true;
                fx.push(Effect::Notice {
                    tab: Some(tab),
                    message: clamp(format!(
                        "{host} asked a question while it was not in front; it was dismissed"
                    )),
                });
            }
            return refuse(self, ServiceError::Cancelled, fx);
        }
        // The loop guard.
        if matches!(&asked, Asked::Question(q) if q.is_dialog()) {
            let dialogs = self
                .views
                .get_mut(&view)
                .expect("asking")
                .dialogs
                .of(document);
            if dialogs.silenced {
                return refuse(self, ServiceError::Cancelled, fx);
            }
            while dialogs
                .times
                .front()
                .is_some_and(|&t| at.saturating_duration_since(t) >= DIALOG_WINDOW)
            {
                dialogs.times.pop_front();
            }
            if dialogs.times.len() >= MAX_DIALOGS {
                dialogs.silenced = true;
                fx.push(Effect::Notice {
                    tab: Some(tab),
                    message: clamp(format!(
                        "{host} keeps asking: its dialogs are dismissed until it loads another page"
                    )),
                });
                return refuse(self, ServiceError::Cancelled, fx);
            }
            dialogs.times.push_back(at);
        }
        let queued = Queued {
            request,
            view,
            host,
            asked,
        };
        if same {
            if self.asking.len() >= MAX_QUEUED {
                return refuse(self, ServiceError::Cancelled, fx);
            }
            self.asking.push_back(queued);
            return;
        }
        // A browser prompt (`tab.pick`) is open only while the chrome has the keyboard, and then
        // the page has not: the question was dismissed above.
        self.end_page_fullscreen(fx);
        self.open_page(queued, fx);
    }

    /// Opens `queued` as the prompt, taking the keyboard.
    fn open_page(&mut self, queued: Queued, fx: &mut Fx) {
        let Queued {
            request,
            view,
            host,
            asked,
        } = queued;
        let mut input = None;
        let mut message = String::new();
        let mut filters = false;
        let mut selected = 0;
        let accept = |l: &str| choice(l, Value::Accept);
        let refuse = |l: &str| choice(l, Value::Refuse);
        let (title, choices) = match &asked {
            Asked::Question(Question::Alert { message: m }) => {
                message = clamp(m.clone());
                ("Message".to_owned(), vec![accept("OK")])
            }
            Asked::Question(Question::Confirm { message: m }) => {
                message = clamp(m.clone());
                ("Confirm".into(), vec![accept("OK"), refuse("Cancel")])
            }
            Asked::Question(Question::Text {
                message: m,
                default,
            }) => {
                message = clamp(m.clone());
                input = Some(InputView {
                    initial: cut(default.clone(), MAX_INPUT),
                    secret: false,
                });
                ("Question".into(), vec![accept("OK"), refuse("Cancel")])
            }
            Asked::Question(Question::Leave { message: m }) => {
                message = clamp(m.clone());
                (
                    "Leave this page?".into(),
                    vec![accept("Leave"), refuse("Stay")],
                )
            }
            Asked::Question(Question::Select {
                options,
                selected: now,
            }) => {
                let choices: Vec<_> = options
                    .iter()
                    .take(MAX_CHOICES)
                    .enumerate()
                    .map(
                        |(
                            i,
                            SelectOption {
                                label,
                                group,
                                disabled,
                            },
                        )| Choice {
                            label: cut(label.clone(), MAX_LABEL),
                            detail: group.clone().map(|g| cut(g, MAX_LABEL)),
                            disabled: *disabled,
                            value: Value::Option(i),
                        },
                    )
                    .collect();
                filters = choices.len() > FILTER_FROM;
                if filters {
                    input = Some(InputView {
                        initial: String::new(),
                        secret: false,
                    });
                }
                selected = now.filter(|&i| i < choices.len()).unwrap_or(0);
                ("Choose an option".into(), choices)
            }
            Asked::Question(Question::Credentials { host, realm, proxy }) => {
                if let Some(realm) = realm {
                    message = clamp(format!("The server says: {realm}"));
                }
                input = Some(InputView {
                    initial: String::new(),
                    secret: false,
                });
                let who = if *proxy { "the proxy" } else { "" };
                let title = match who {
                    "" => format!("Sign in to {host}: user name"),
                    who => format!("Sign in to {who} {host}: user name"),
                };
                (title, vec![accept("Next"), refuse("Cancel")])
            }
            Asked::Permission(permission) => {
                message = permission_words(*permission).into();
                // Refuse first: an Enter typed for the page as the prompt appears refuses.
                selected = 1;
                ("Permission".into(), vec![accept("Allow"), refuse("Refuse")])
            }
        };
        let tab = self.tabs.get(self.active).map(|t| t.id);
        let mut open = Open {
            id: PromptId::next(),
            owner: Owner::Page {
                request,
                view,
                asked,
                user: None,
            },
            asker: Asker::Page(host),
            title,
            message,
            typed: Secret::new(
                input
                    .as_ref()
                    .map(|i| i.initial.clone())
                    .unwrap_or_default(),
            ),
            input,
            choices,
            shown: Vec::new(),
            selected: None,
            filters,
            tab,
        };
        open.refilter();
        if open
            .shown
            .get(selected)
            .is_some_and(|&i| !open.choices[i].disabled)
        {
            open.selected = Some(selected);
        }
        self.show_prompt(open, fx);
    }

    fn show_prompt(&mut self, open: Open, fx: &mut Fx) {
        self.prompt = Some(open);
        fx.chrome = true;
        if self.focus != KeyboardFocus::Chrome {
            self.move_focus(KeyboardFocus::Chrome, fx);
        }
    }

    /// `tab.pick`: the tabs as choices; typing filters them by title or address.
    pub(crate) fn tab_pick(&mut self, fx: &mut Fx) {
        let mut choices = Vec::with_capacity(self.tabs.len());
        for (index, tab) in self.tabs().enumerate() {
            let url = tab.url.unwrap_or_default();
            choices.push(Choice {
                label: cut(format!("{}  {}", index + 1, tab.title), MAX_LABEL),
                detail: (!url.is_empty()).then(|| cut(url.to_owned(), MAX_LABEL)),
                disabled: false,
                value: Value::Tab(tab.id),
            });
        }
        let mut open = Open {
            id: PromptId::next(),
            owner: Owner::TabPick,
            asker: Asker::Browser,
            title: "Go to tab".into(),
            message: String::new(),
            input: Some(InputView {
                initial: String::new(),
                secret: false,
            }),
            typed: Secret::default(),
            choices,
            shown: Vec::new(),
            selected: None,
            filters: true,
            tab: self.tabs.get(self.active).map(|t| t.id),
        };
        open.refilter();
        open.selected = Some(self.active).filter(|&a| a < open.shown.len());
        self.show_prompt(open, fx);
    }

    /// `prompt.next` and `prompt.previous`.
    pub(crate) fn prompt_step(&mut self, step: isize, fx: &mut Fx) {
        match &mut self.prompt {
            Some(open) => {
                open.step(step);
                fx.chrome = true;
            }
            None => no_prompt(fx),
        }
    }

    /// The chrome's input of prompt `id` now holds `text`.
    pub(crate) fn prompt_text(&mut self, id: PromptId, text: Secret, fx: &mut Fx) {
        let Some(open) = self.prompt.as_mut().filter(|open| open.id == id) else {
            return;
        };
        if open.input.is_none() {
            return;
        }
        open.typed = Secret::new(cut(text.expose().to_owned(), MAX_INPUT));
        if open.filters {
            open.refilter();
            fx.chrome = true;
        }
    }

    /// A click on the choice shown at `index` of prompt `id`: select it and accept it.
    pub(crate) fn prompt_pick(&mut self, id: PromptId, index: usize, fx: &mut Fx) {
        let Some(open) = self.prompt.as_mut().filter(|open| open.id == id) else {
            return;
        };
        let enabled = open
            .shown
            .get(index)
            .is_some_and(|&i| !open.choices[i].disabled);
        if enabled {
            open.selected = Some(index);
            self.prompt_accept(fx);
        }
    }

    /// `prompt.accept`: the selected choice, with the input's text.
    pub(crate) fn prompt_accept(&mut self, fx: &mut Fx) {
        let Some(open) = &mut self.prompt else {
            return no_prompt(fx);
        };
        let Some(value) = open.selected_value() else {
            return;
        };
        let typed = open.typed.clone();
        match &mut open.owner {
            Owner::TabPick => {
                let Value::Tab(tab) = value else { return };
                self.close_prompt(fx);
                match self.tab_position(tab) {
                    Some(at) => self.run_command(
                        sighurt_api::commands::Command::TabSelect(
                            std::num::NonZeroUsize::new(at + 1).expect("from 1"),
                        ),
                        fx,
                    ),
                    None => notice("That tab is closed.".into(), fx),
                }
            }
            Owner::Page { asked, user, .. } => {
                let reply = match (&*asked, value) {
                    (Asked::Permission(_), value) => {
                        return self.answer_permission(value == Value::Accept, fx)
                    }
                    (Asked::Question(Question::Credentials { .. }), Value::Accept)
                        if user.is_none() =>
                    {
                        // The second step: the password, in a prompt of its own.
                        let name = typed.expose().to_owned();
                        *user = Some(name.clone());
                        open.id = PromptId::next();
                        open.title = format!("Password for {}", cut(name, 256));
                        open.input = Some(InputView {
                            initial: String::new(),
                            secret: true,
                        });
                        open.typed = Secret::default();
                        open.choices = vec![
                            choice("Sign in", Value::Accept),
                            choice("Cancel", Value::Refuse),
                        ];
                        open.refilter();
                        fx.chrome = true;
                        return;
                    }
                    (Asked::Question(Question::Credentials { .. }), Value::Accept) => {
                        Answer::Credentials {
                            user: user.clone().unwrap_or_default(),
                            password: typed,
                        }
                    }
                    (Asked::Question(Question::Text { .. }), Value::Accept) => {
                        Answer::Text(typed.expose().to_owned())
                    }
                    (_, Value::Accept) => Answer::Yes,
                    (_, Value::Option(i)) => Answer::Choice(i),
                    (_, Value::Refuse | Value::Tab(_)) => Answer::No,
                };
                self.answer_prompt(Ok(ServiceReply::Answer(reply)), fx);
            }
        }
    }

    /// `prompt.cancel`: the question's Escape answer.
    pub(crate) fn prompt_cancel(&mut self, fx: &mut Fx) {
        let Some(open) = &self.prompt else {
            return no_prompt(fx);
        };
        match &open.owner {
            Owner::TabPick => self.close_prompt(fx),
            Owner::Page {
                asked: Asked::Permission(_),
                ..
            } => self.answer_permission(false, fx),
            Owner::Page {
                asked: Asked::Question(Question::Alert { .. }),
                ..
            } => self.answer_prompt(Ok(ServiceReply::Answer(Answer::Yes)), fx),
            Owner::Page { .. } => self.answer_prompt(Ok(ServiceReply::Answer(Answer::No)), fx),
        }
    }

    /// The user's answer to a permission prompt: the machine remembers it.
    fn answer_permission(&mut self, allow: bool, fx: &mut Fx) {
        let Some(request) = self.prompt.as_ref().and_then(Open::request) else {
            return;
        };
        self.close_prompt(fx);
        self.permission_answered(request, allow, fx);
        self.next_prompt(fx);
    }

    /// Answers the open page prompt's request with `result`, then opens the next question.
    fn answer_prompt(&mut self, result: ServiceResult, fx: &mut Fx) {
        let Some(open) = self.prompt.as_ref() else {
            return;
        };
        let (request, view) = (open.request(), open.view());
        self.close_prompt(fx);
        if let (Some(request), Some(view)) = (request, view) {
            if self.requests.remove(request).is_some() {
                fx.push(answer(view, request, result));
            }
        }
        self.next_prompt(fx);
    }

    /// Forgets the open prompt, giving the page the keyboard back if it still is the chrome's.
    fn close_prompt(&mut self, fx: &mut Fx) {
        if self.prompt.take().is_some() {
            fx.chrome = true;
            if self.focus == KeyboardFocus::Chrome {
                self.move_focus(KeyboardFocus::Page, fx);
            }
        }
    }

    /// Opens the first queued question still waiting, if its view is still the one shown.
    fn next_prompt(&mut self, fx: &mut Fx) {
        while let Some(queued) = self.asking.pop_front() {
            let Some(pending) = self.requests.get(queued.request).cloned() else {
                continue;
            };
            let shown = self.shown_view() == Some(queued.view)
                && self.is_document(queued.view, pending.document);
            if !shown || self.prompt.is_some() {
                self.cancel_queued(queued, fx);
                continue;
            }
            self.open_page(queued, fx);
            return;
        }
    }

    fn cancel_queued(&mut self, queued: Queued, fx: &mut Fx) {
        if let Some(pending) = self.requests.remove(queued.request) {
            fx.push(answer(
                pending.view,
                queued.request,
                Err(way_out(&queued.asked)),
            ));
        }
    }

    /// A way out: the prompt ends with its cancelling answer, and so does every question queued
    /// behind it.
    pub(crate) fn end_prompt(&mut self, fx: &mut Fx) {
        if let Some(open) = self.prompt.take() {
            fx.chrome = true;
            if let Owner::Page {
                request,
                view,
                asked,
                ..
            } = &open.owner
            {
                if self.requests.remove(*request).is_some() {
                    fx.push(answer(*view, *request, Err(way_out(asked))));
                }
            }
            if self.focus == KeyboardFocus::Chrome {
                self.move_focus(KeyboardFocus::Page, fx);
            }
        }
        for queued in std::mem::take(&mut self.asking) {
            self.cancel_queued(queued, fx);
        }
    }

    /// After every update: a page's prompt whose request ended elsewhere is forgotten (with a
    /// notice), and one whose view or tab is no longer the one shown ends.
    pub(crate) fn settle_prompt(&mut self, fx: &mut Fx) {
        let asking = std::mem::take(&mut self.asking);
        self.asking = asking
            .into_iter()
            .filter(|q| self.requests.get(q.request).is_some())
            .collect();
        let Some(open) = &self.prompt else {
            if !self.asking.is_empty() {
                self.next_prompt(fx);
            }
            return;
        };
        let front = self.tabs.get(self.active).map(|t| t.id);
        let moved = front != open.tab;
        match (open.request(), open.view()) {
            (Some(request), Some(view)) => {
                if self.requests.get(request).is_none() {
                    let host = open.host().to_owned();
                    self.close_prompt(fx);
                    notice(format!("{host} no longer asks"), fx);
                    self.next_prompt(fx);
                } else if moved || self.shown_view() != Some(view) {
                    self.end_prompt(fx);
                }
            }
            _ if moved => self.end_prompt(fx),
            _ => {}
        }
    }
}

/// The answer a way out gives `asked`: `Cancelled` for a question, `Denied` (not remembered)
/// for a permission.
fn way_out(asked: &Asked) -> ServiceError {
    match asked {
        Asked::Question(_) => ServiceError::Cancelled,
        Asked::Permission(_) => ServiceError::Denied,
    }
}

fn no_prompt(fx: &mut Fx) {
    notice("No question is open.".into(), fx);
}

/// What a page's [`Pending`] request is when it asks `asked`.
pub(crate) fn pending(
    (view, document): (ViewId, DocumentGeneration),
    origin: Option<String>,
    asked: &Asked,
) -> Pending {
    Pending {
        view,
        document,
        origin,
        prompt: match asked {
            Asked::Permission(p) => Some(*p),
            Asked::Question(_) => None,
        },
        paste: None,
    }
}
