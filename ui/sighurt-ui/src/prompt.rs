//! The window chromes' half of the prompt (docs/rewrite/prompt-2026-11-29.md, sections 2 and 7):
//! the panel both the standard chrome and the line chrome show while the snapshot holds a
//! question ([`Snapshot::prompt`](crate::Snapshot::prompt)), so there is one implementation.
//!
//! [`PromptPanel`] is the state a chrome keeps: a copy of the [`PromptView`] it was last given,
//! the editor of the prompt's input, the window of choices shown (up to [`MAX_ROWS`] at once,
//! around the selected one), the choice under the pointer and the one a press went down on. A
//! chrome calls [`PromptPanel::sync`] after every snapshot, resize and configuration change, lists
//! the surface [`PROMPT`] last (above every other surface) at [`PromptPanel::rect`] while that is
//! not empty, repaints it when [`PromptPanel::take_dirty`] says so, and draws it with
//! [`PromptPanel::draw`]. A new prompt id resets the editor to the input's starting text,
//! selected.
//!
//! While the chrome has the keyboard and a prompt is open, keys go to [`PromptPanel::key`]
//! (Enter `prompt.accept`, Escape `prompt.cancel`, Down and Tab `prompt.next`, Up and Shift+Tab
//! `prompt.previous`; repeats of Enter and Escape do nothing; every other key edits the input
//! like the address line's editor), input-method text to [`PromptPanel::text_input`], and a
//! paste answer to [`PromptPanel::paste`]. Each edit that changes the text reports
//! [`ChromeAction::PromptText`] with the prompt's id; a release on the choice a press went down
//! on reports [`ChromeAction::PromptPick`] ([`PromptPanel::pointer`]). A secret input is drawn
//! as one `•` per character, never copied or cut to the clipboard, given to the input method
//! with [`TextPurpose::Password`] and no surrounding text, and its text appears in no
//! [`ChromeAction`] but `PromptText` and in no `Debug` output.
//!
//! The panel is on a surface of its own at the top of the page area, centred, at most 560
//! logical pixels wide and never wider than the page. From the top: who asks, in the chrome's own
//! text colour (a page's host, or "sig"), the title, the message (page text: only here, one row
//! for each line, cut with an ellipsis), the input, the choices and a muted hint. When the page
//! area has no room for the panel its rectangle is empty and nothing is listed.
//!
//! Must not own: the prompt's meaning (the core's: what a choice does, when a prompt ends),
//! which surface has the keyboard, targets or placement (the host's), or pixels (it draws scenes
//! with a [`Pen`]).

use std::fmt;

use sighurt_api::commands::Command;
use sighurt_api::geometry::{SurfaceRect, WindowPoint, WindowRect};
use sighurt_api::ids::{PromptId, RequestId};
use sighurt_api::input::{
    ButtonState, Key, KeyEvent, PointerButton, PointerEvent, ScrollDelta, TextInputEvent,
    TextInputState, TextPurpose,
};
use sighurt_api::prompt::{Asker, ChoiceView, PromptView, Secret, MAX_INPUT, MAX_MESSAGE_LINES};
use sighurt_render::{Fonts, Pen, Rgba, TextStyle};

use crate::chrome::{shortcut_letter, Colors, CARET_WIDTH};
use crate::extension::{ChromeAction, SurfaceName, TextField};
use crate::layout::Sizing;
use crate::text_edit::TextEditor;

/// The prompt's surface: listed last, so above the chrome's others.
pub const PROMPT: SurfaceName = "prompt";

/// The most choices the panel shows at once; more scroll.
pub const MAX_ROWS: usize = 8;

/// Rows of choices a wheel notch scrolls.
const ROWS_PER_NOTCH: f64 = 3.0;
/// The widest the panel is, in logical pixels at the default font size.
const MAX_WIDTH: f32 = 560.0;
/// Room kept at the page area's sides, and the panel's least width, at the default font size.
const SIDE: f32 = 32.0;
const MIN_WIDTH: f32 = 120.0;
/// Space between the page area's top and the panel.
const MARGIN: f32 = 8.0;
/// Space inside the panel's edge.
const PAD: f32 = 12.0;
/// The mask drawn for each character of a secret input.
const MASK: char = '\u{2022}';

/// What the panel shows of a prompt, and the state of its input and choices.
pub struct PromptPanel {
    /// The prompt as the chrome was last told, if one is open.
    view: Option<PromptView>,
    /// The page area it lies over, and the font size, as last given.
    page: WindowRect,
    font_size: u16,
    /// The input's text. For a secret input this is the password.
    editor: TextEditor,
    /// The first choice shown.
    first: usize,
    /// The choice that was selected when the window was last moved to show it.
    revealed: Option<usize>,
    hover: Option<usize>,
    pressed: Option<usize>,
    /// Wheel movement not yet a whole row.
    scrolled: f64,
    /// The clipboard read waited for.
    paste: Option<RequestId>,
    /// Something drawn changed since [`PromptPanel::take_dirty`].
    dirty: bool,
}

impl Default for PromptPanel {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for PromptPanel {
    /// Never the input's text, which may be a password: only its length.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PromptPanel")
            .field("prompt", &self.view.as_ref().map(|view| view.id))
            .field("input_bytes", &self.editor.text().len())
            .field("first", &self.first)
            .field("hover", &self.hover)
            .field("pressed", &self.pressed)
            .finish_non_exhaustive()
    }
}

impl PromptPanel {
    /// A panel with no prompt open.
    pub fn new() -> Self {
        Self {
            view: None,
            page: WindowRect::default(),
            font_size: crate::text::DEFAULT_FONT_SIZE,
            editor: TextEditor::default(),
            first: 0,
            revealed: None,
            hover: None,
            pressed: None,
            scrolled: 0.0,
            paste: None,
            dirty: false,
        }
    }

    /// Whether a prompt is open.
    pub fn is_open(&self) -> bool {
        self.view.is_some()
    }

    /// The open prompt's id.
    pub fn id(&self) -> Option<PromptId> {
        self.view.as_ref().map(|view| view.id)
    }

    /// Whether the open prompt has an input.
    pub fn has_input(&self) -> bool {
        self.view.as_ref().is_some_and(|view| view.input.is_some())
    }

    /// Whether the pointer is over a choice that can be picked.
    pub fn hovering(&self) -> bool {
        self.hover.is_some()
    }

    /// Whether `request` is the clipboard read the panel waits for.
    pub fn expects(&self, request: RequestId) -> bool {
        self.paste == Some(request)
    }

    /// Takes the browser's prompt: `view` is the snapshot's, `page` the page area it lies over
    /// (the whole window in fullscreen) and `font_size` the chrome's. A new id resets the input to
    /// its starting text, selected, and the choices to show the selected one; the same id keeps
    /// what was typed. No prompt resets the panel.
    pub fn sync(&mut self, view: Option<&PromptView>, page: WindowRect, font_size: u16) {
        let Some(view) = view else {
            if self.view.take().is_some() {
                self.editor.set_text("");
                self.first = 0;
                self.revealed = None;
                self.hover = None;
                self.pressed = None;
                self.scrolled = 0.0;
                self.paste = None;
                self.dirty = true;
            }
            self.page = page;
            self.font_size = font_size;
            return;
        };
        let new = self.id() != Some(view.id);
        if new {
            let initial = view
                .input
                .as_ref()
                .map_or("", |input| input.initial.as_str());
            self.editor.set_text(initial);
            self.editor.select_all();
            self.first = 0;
            self.revealed = None;
            self.hover = None;
            self.pressed = None;
            self.scrolled = 0.0;
            self.paste = None;
        }
        let changed = new
            || self.view.as_ref() != Some(view)
            || self.page != page
            || self.font_size != font_size;
        if changed {
            self.view = Some(view.clone());
            self.page = page;
            self.font_size = font_size;
            self.reveal();
            // The pointer's choice may be another one now.
            self.hover = self.hover.filter(|&at| at < view.choices.len());
            self.dirty = true;
        }
    }

    /// Whether something drawn changed since the last call, which clears it.
    pub fn take_dirty(&mut self) -> bool {
        std::mem::take(&mut self.dirty)
    }

    /// Asks for a repaint, as after a change of colours or of the window's focus.
    pub fn invalidate(&mut self) {
        self.dirty |= self.view.is_some();
    }

    /// Where the panel's surface is in the window: empty without a prompt, and when the page
    /// area has no room for it.
    pub fn rect(&self) -> WindowRect {
        self.geometry().map_or(WindowRect::default(), |g| g.rect)
    }

    fn geometry(&self) -> Option<Geometry> {
        let view = self.view.as_ref()?;
        Geometry::new(view, self.page, self.font_size)
    }

    /// Moves the window of choices so the selected one is shown, when the selection changed.
    fn reveal(&mut self) {
        let (Some(view), Some(g)) = (&self.view, self.geometry()) else {
            return;
        };
        let len = view.choices.len();
        let shown = g.shown.max(1);
        if view.selected != self.revealed {
            self.revealed = view.selected;
            if let Some(at) = view.selected {
                if at < self.first {
                    self.first = at;
                } else if at >= self.first + shown {
                    self.first = at + 1 - shown;
                }
            }
        }
        self.first = self.first.min(len.saturating_sub(g.shown));
    }

    // Input.

    /// A key press while the chrome has the keyboard and the prompt is open.
    pub fn key(&mut self, event: &KeyEvent) -> Vec<ChromeAction> {
        let mut actions = Vec::new();
        if self.view.is_none() || event.state != ButtonState::Pressed {
            return actions;
        }
        if let Key::Named(name) = &event.key {
            let command = match name.as_str() {
                "Enter" | "Escape" if event.repeat => return actions,
                "Enter" => Some(Command::PromptAccept),
                "Escape" => Some(Command::PromptCancel),
                "ArrowDown" => Some(Command::PromptNext),
                "ArrowUp" => Some(Command::PromptPrevious),
                "Tab" if event.modifiers.shift => Some(Command::PromptPrevious),
                "Tab" => Some(Command::PromptNext),
                "ISO_Left_Tab" => Some(Command::PromptPrevious),
                _ => None,
            };
            if let Some(command) = command {
                actions.push(ChromeAction::Command(command));
                return actions;
            }
        }
        self.edit(event, &mut actions);
        actions
    }

    fn edit(&mut self, event: &KeyEvent, actions: &mut Vec<ChromeAction>) {
        let Some((id, secret)) = self.input_id() else {
            return;
        };
        let before = self.editor.clone();
        let select = event.modifiers.shift;
        let word = event.modifiers.control && !event.consumed.control;
        let alt = event.modifiers.alt && !event.consumed.alt;
        let editor = &mut self.editor;
        match &event.key {
            Key::Named(name) => match name.as_str() {
                "ArrowLeft" | "ArrowRight" if word => {
                    editor.move_word(name == "ArrowRight", select)
                }
                "ArrowLeft" | "ArrowRight" => editor.move_grapheme(name == "ArrowRight", select),
                "Home" => editor.move_to(0, select),
                "End" => editor.move_to(editor.text().len(), select),
                "Backspace" | "Delete" if word => editor.delete_word(name == "Delete"),
                "Backspace" | "Delete" => editor.delete_grapheme(name == "Delete"),
                _ => {}
            },
            _ if word => match shortcut_letter(event) {
                Some('a') => editor.select_all(),
                // A password never goes to the clipboard, nor is cut out of the field by a key
                // that would put it there.
                Some(letter @ ('c' | 'x')) if !secret => {
                    if let Some(text) = editor.selected_text() {
                        actions.push(ChromeAction::Copy(text.to_owned()));
                        if letter == 'x' {
                            editor.insert("");
                        }
                    }
                }
                Some('v') => {
                    let request = RequestId::next();
                    self.paste = Some(request);
                    actions.push(ChromeAction::Paste(request));
                }
                _ => {}
            },
            _ => {
                if let Some(text) = event.text.as_deref().filter(|_| !alt) {
                    editor.insert(text);
                }
            }
        }
        self.edited(before, id, actions);
    }

    /// An update from the input method while the prompt is open.
    pub fn text_input(&mut self, event: &TextInputEvent) -> Vec<ChromeAction> {
        let mut actions = Vec::new();
        if let Some((id, _)) = self.input_id() {
            let before = self.editor.clone();
            self.editor.input_method(event);
            self.edited(before, id, &mut actions);
        }
        actions
    }

    /// The clipboard's text for the [`ChromeAction::Paste`] with `request`: answered once, and
    /// only the latest request.
    pub fn paste(&mut self, request: RequestId, text: &str) -> Vec<ChromeAction> {
        let mut actions = Vec::new();
        if self.paste == Some(request) {
            self.paste = None;
            if let Some((id, _)) = self.input_id() {
                let before = self.editor.clone();
                self.editor.paste(text);
                self.edited(before, id, &mut actions);
            }
        }
        actions
    }

    /// The open prompt's id and whether its input is secret, if it has an input.
    fn input_id(&self) -> Option<(PromptId, bool)> {
        let view = self.view.as_ref()?;
        Some((view.id, view.input.as_ref()?.secret))
    }

    /// Notes an edit: a repaint, and the text for the core if it changed. An edit that would
    /// make the text longer than [`MAX_INPUT`] is undone.
    fn edited(&mut self, before: TextEditor, id: PromptId, actions: &mut Vec<ChromeAction>) {
        if self.editor.text().len() > MAX_INPUT {
            self.editor = before;
            return;
        }
        if self.editor != before {
            self.dirty = true;
            if self.editor.text() != before.text() {
                let text = Secret::new(self.editor.text().to_owned());
                actions.push(ChromeAction::PromptText { prompt: id, text });
            }
        }
    }

    /// Pointer input on the panel's surface, placed at `surface`, with positions local to it.
    pub fn pointer(&mut self, surface: WindowRect, event: &PointerEvent) -> Vec<ChromeAction> {
        let mut actions = Vec::new();
        let Some(id) = self.id() else {
            return actions;
        };
        match *event {
            PointerEvent::Enter { position } | PointerEvent::Motion { position, .. } => {
                let at = self.choice_at(surface.to_window(position));
                self.set_hover(at);
            }
            PointerEvent::Leave => {
                self.set_hover(None);
                self.pressed = None;
            }
            PointerEvent::Button {
                button: PointerButton::Left,
                state,
                position,
                ..
            } => {
                let at = self.choice_at(surface.to_window(position));
                match state {
                    ButtonState::Pressed => self.pressed = at,
                    ButtonState::Released => {
                        let pressed = self.pressed.take();
                        if let Some(choice) = pressed.filter(|&p| Some(p) == at) {
                            actions.push(ChromeAction::PromptPick { prompt: id, choice });
                        }
                    }
                }
            }
            PointerEvent::Scroll { delta, .. } => self.scroll(delta),
            PointerEvent::Button { .. } => {}
        }
        actions
    }

    fn set_hover(&mut self, at: Option<usize>) {
        if at != self.hover {
            self.hover = at;
            self.dirty = true;
        }
    }

    /// Scrolls the window of choices: a wheel notch is [`ROWS_PER_NOTCH`] rows, smooth
    /// scrolling a row for each row's height.
    fn scroll(&mut self, delta: ScrollDelta) {
        let (Some(view), Some(g)) = (&self.view, self.geometry()) else {
            return;
        };
        let pitch = f64::from(g.row_h);
        self.scrolled += match delta {
            ScrollDelta::Wheel { y, .. } => f64::from(y) / 120.0 * ROWS_PER_NOTCH,
            ScrollDelta::Pixels { y, .. } => y / pitch,
        };
        let rows = self.scrolled.trunc();
        self.scrolled -= rows;
        let last = view.choices.len().saturating_sub(g.shown);
        let first = (self.first as f64 + rows).clamp(0.0, last as f64) as usize;
        if first != self.first {
            self.first = first;
            self.hover = None;
            self.dirty = true;
        }
    }

    /// The choice at `point` (window coordinates) that a click picks, if one is there.
    fn choice_at(&self, point: WindowPoint) -> Option<usize> {
        let view = self.view.as_ref()?;
        let g = self.geometry()?;
        let (x, y) = (point.x as f32, point.y as f32);
        let [left, _, width, _] = g.inner();
        if x < left || x >= left + width || y < g.rows_y {
            return None;
        }
        let row = ((y - g.rows_y) / g.row_h) as usize;
        let at = self.first.min(view.choices.len().saturating_sub(g.shown)) + row;
        let enabled = view.choices.get(at).is_some_and(|choice| !choice.disabled);
        (row < g.shown && enabled).then_some(at)
    }

    // The input method.

    /// The prompt's input as the input method sees it, on the prompt's surface, if the prompt
    /// has an input. A secret input has [`TextPurpose::Password`] and no surrounding text.
    pub fn text_field(&mut self, fonts: &mut Fonts) -> Option<TextField> {
        let (_, secret) = self.input_id()?;
        let g = self.geometry()?;
        let field = self.input_layout(&g, fonts, secret)?;
        let x = field.caret.unwrap_or(field.x) - g.rect.x as f32;
        let state = TextInputState {
            caret: SurfaceRect {
                x: x.round() as i32,
                y: (field.y as i32) - g.rect.y,
                width: CARET_WIDTH as u32,
                height: field.line.into(),
            },
            surrounding: (!secret).then(|| self.editor.surrounding()),
            purpose: if secret {
                TextPurpose::Password
            } else {
                TextPurpose::Normal
            },
            multiline: false,
        };
        Some(TextField::new(PROMPT, state))
    }

    /// The input's text shaped as it is drawn, where it goes, and scrolled to the caret.
    fn input_layout(
        &mut self,
        g: &Geometry,
        fonts: &mut Fonts,
        secret: bool,
    ) -> Option<InputLayout> {
        let area = g.input?;
        let sizing = g.sizing;
        let style = sizing.text(TextStyle::SM);
        let line = style.line_height;
        let left = area[0] + sizing.scaled(8.0);
        let width = (area[2] - sizing.scaled(16.0)).max(0.0);
        let display = self.editor.display();
        let shown = match secret {
            true => MASK.to_string().repeat(display.text.chars().count()),
            false => display.text.to_string(),
        };
        // Offsets into the real text, as offsets into what is drawn.
        let at = |offset: usize| match secret {
            true => display.text[..offset].chars().count() * MASK.len_utf8(),
            false => offset,
        };
        let shaped = fonts.line(&shown, style);
        let caret_in = display.caret.map(|offset| shaped.x_at(at(offset)));
        let selection = display.selection.clone();
        let preedit = display.preedit.clone();
        let spans = |range: std::ops::Range<usize>| {
            let (a, b) = (shaped.x_at(at(range.start)), shaped.x_at(at(range.end)));
            (a.min(b), a.max(b))
        };
        let selection = (!selection.is_empty()).then(|| spans(selection));
        let preedit = preedit.map(spans);
        let caret_x = caret_in.unwrap_or(0.0);
        self.editor
            .scroll_to_caret(caret_x, CARET_WIDTH, shaped.width, width);
        let x = left - self.editor.scroll();
        let y = area[1] + ((area[3] - f32::from(line)) / 2.0).floor();
        Some(InputLayout {
            shaped,
            x,
            y,
            line,
            clip: [left, area[1], width, area[3]],
            caret: caret_in.map(|c| x + c),
            selection: selection.map(|(a, b)| (x + a, x + b)),
            preedit: preedit.map(|(a, b)| (x + a, x + b)),
        })
    }

    // Drawing.

    /// Draws the whole surface with `pen`, whose rectangle is [`PromptPanel::rect`]. The caret
    /// and the selection show while `window_active`.
    pub fn draw(&mut self, pen: &mut Pen, fonts: &mut Fonts, colors: &Colors, window_active: bool) {
        let opaque = |color: Rgba| Rgba { a: 255, ..color };
        pen.clear(opaque(colors.surface));
        let (Some(view), Some(g)) = (self.view.clone(), self.geometry()) else {
            return;
        };
        let sizing = g.sizing;
        let rect = g.rect_f();
        // A frame in the focus color, so the panel stands out from the page under it.
        let [x, y, w, h] = rect;
        for edge in [
            [x, y, w, 1.0],
            [x, y + h - 1.0, w, 1.0],
            [x, y, 1.0, h],
            [x + w - 1.0, y, 1.0, h],
        ] {
            pen.fill(edge, colors.focus);
        }
        let [left, _, inner, _] = g.inner();
        let clip = [left, y, inner, h];

        // Who asks first, in the chrome's own colour: nothing the page says gets here.
        let asker = match &view.asker {
            Asker::Page(host) => format!("{host} asks"),
            Asker::Browser => "sig asks".to_owned(),
        };
        let small = sizing.text(TextStyle::XS);
        let text = fonts.fitted(&asker, small, inner);
        pen.text(&text, (left, g.asker_y), colors.text, clip);

        let title = fonts.fitted(&view.title, sizing.text(TextStyle::SM.weight(700)), inner);
        pen.text(&title, (left, g.title_y), colors.text, clip);

        // The message, page text: here only, a row to each line.
        let normal = sizing.text(TextStyle::SM);
        let line = f32::from(normal.line_height);
        for (row, text) in message_lines(&view.message).enumerate() {
            let shaped = fonts.fitted(text, normal, inner);
            pen.text(
                &shaped,
                (left, g.message_y + row as f32 * line),
                colors.text,
                clip,
            );
        }

        if g.input.is_some() {
            self.draw_input(pen, fonts, colors, &g, &view, window_active);
        }
        self.draw_choices(pen, fonts, colors, &g, &view);

        if let Some(top) = g.hint_y {
            let hint = match view.filters {
                true => format!("type to filter, {} of {}", view.choices.len(), view.total),
                false => "Enter accept \u{b7} Esc dismiss \u{b7} \u{2191}\u{2193} choose".into(),
            };
            let shaped = fonts.fitted(&hint, small, inner);
            pen.text(&shaped, (left, top), colors.text_muted, clip);
        }
    }

    fn draw_input(
        &mut self,
        pen: &mut Pen,
        fonts: &mut Fonts,
        colors: &Colors,
        g: &Geometry,
        view: &PromptView,
        window_active: bool,
    ) {
        let secret = view.input.as_ref().is_some_and(|input| input.secret);
        let Some(area) = g.input else { return };
        let Some(input) = self.input_layout(g, fonts, secret) else {
            return;
        };
        pen.bordered(area, g.sizing.scaled(6.0), colors.bg, colors.border);
        let line = f32::from(input.line);
        let clipped = |(a, b): (f32, f32)| {
            let (a, b) = (a.max(input.clip[0]), b.min(input.clip[0] + input.clip[2]));
            (a < b).then_some([a, input.y, b - a, line])
        };
        if let Some(selection) = input.selection.filter(|_| window_active).and_then(clipped) {
            pen.fill(selection, colors.selection);
        }
        pen.text(&input.shaped, (input.x, input.y), colors.text, input.clip);
        if let Some(preedit) = input.preedit.and_then(clipped) {
            let underline = input.y + line - g.sizing.scaled(2.0);
            pen.fill([preedit[0], underline, preedit[2], 1.0], colors.text);
        }
        let caret = input
            .caret
            .filter(|_| window_active && input.selection.is_none());
        let (from, to) = (input.clip[0], input.clip[0] + input.clip[2]);
        if let Some(caret) = caret.filter(|&c| c >= from - 1.0 && c <= to + 1.0) {
            pen.fill([caret, input.y, CARET_WIDTH, line], colors.text);
        }
    }

    fn draw_choices(
        &self,
        pen: &mut Pen,
        fonts: &mut Fonts,
        colors: &Colors,
        g: &Geometry,
        view: &PromptView,
    ) {
        let sizing = g.sizing;
        let k = |px| sizing.scaled(px);
        let style = sizing.text(TextStyle::SM);
        let first = self.first.min(view.choices.len().saturating_sub(g.shown));
        let [left, _, inner, _] = g.inner();
        for (row, choice) in view.choices.iter().enumerate().skip(first).take(g.shown) {
            let top = g.rows_y + (row - first) as f32 * g.row_h;
            let band = [left, top, inner, g.row_h];
            if view.selected == Some(row) {
                pen.fill_rounded(band, k(4.0), colors.selection);
            } else if self.hover == Some(row) && !choice.disabled {
                pen.fill_rounded(band, k(4.0), colors.hover);
            }
            self.draw_choice(pen, fonts, colors, choice, band, style);
        }
        // A bar at the right edge says there are more choices than rows.
        let len = view.choices.len();
        if len > g.shown {
            let track = g.shown as f32 * g.row_h;
            let bar = (track * g.shown as f32 / len as f32).max(k(8.0));
            let at = track - bar;
            let top = g.rows_y + at * first as f32 / (len - g.shown) as f32;
            let width = k(3.0);
            pen.fill_rounded(
                [left + inner - width, top, width, bar],
                width / 2.0,
                colors.text_dim,
            );
        }
    }

    fn draw_choice(
        &self,
        pen: &mut Pen,
        fonts: &mut Fonts,
        colors: &Colors,
        choice: &ChoiceView,
        band: [f32; 4],
        style: TextStyle,
    ) {
        let [x, y, w, h] = band;
        let pad = (h - f32::from(style.line_height)) / 2.0;
        let (inside, top) = (w - 2.0 * pad, y + pad.floor());
        let color = if choice.disabled {
            colors.text_dim
        } else {
            colors.text
        };
        let room = match choice.detail {
            Some(_) => inside * 0.6,
            None => inside,
        };
        let label = fonts.fitted(&choice.label, style, room);
        let clip = [x + pad, y, inside, h];
        pen.text(&label, (x + pad, top), color, clip);
        if let Some(detail) = &choice.detail {
            let gap = pad * 2.0;
            let left = x + pad + label.width + gap;
            let space = x + pad + inside - left;
            if space > gap {
                let shaped = fonts.fitted(detail, style, space);
                pen.text(&shaped, (left, top), colors.text_muted, clip);
            }
        }
    }
}

/// The message's rows: its lines, at most [`MAX_MESSAGE_LINES`].
fn message_lines(message: &str) -> impl Iterator<Item = &str> {
    let lines = (!message.is_empty()).then(|| message.split('\n'));
    lines.into_iter().flatten().take(MAX_MESSAGE_LINES)
}

/// The input as drawn, in window coordinates.
struct InputLayout {
    shaped: std::rc::Rc<sighurt_render::ShapedText>,
    x: f32,
    y: f32,
    line: u16,
    /// The room for text: left, top, width, height.
    clip: [f32; 4],
    caret: Option<f32>,
    selection: Option<(f32, f32)>,
    preedit: Option<(f32, f32)>,
}

/// Where everything of the panel goes, in window coordinates.
struct Geometry {
    sizing: Sizing,
    rect: WindowRect,
    asker_y: f32,
    title_y: f32,
    message_y: f32,
    /// The input's field: left, top, width, height.
    input: Option<[f32; 4]>,
    rows_y: f32,
    row_h: f32,
    /// How many choices are shown at once.
    shown: usize,
    hint_y: Option<f32>,
}

impl Geometry {
    /// The panel for `view` over `page`, if the page area has room for it.
    fn new(view: &PromptView, page: WindowRect, font_size: u16) -> Option<Self> {
        let sizing = Sizing {
            font_size,
            ..Sizing::default()
        };
        let k = |px| sizing.scaled(px);
        let lh = |style| f32::from(sizing.text(style).line_height);
        let (small, normal) = (lh(TextStyle::XS), lh(TextStyle::SM));
        let width = (page.width as f32 - k(SIDE)).min(k(MAX_WIDTH)).floor();
        if width < k(MIN_WIDTH) {
            return None;
        }
        let lines = message_lines(&view.message).count();
        let field = normal + k(10.0);
        let row_h = normal + k(8.0);
        let height = |rows: usize, hint: bool| {
            let mut h = 2.0 * k(PAD) + small + k(2.0) + normal;
            if lines > 0 {
                h += k(4.0) + lines as f32 * normal;
            }
            if view.input.is_some() {
                h += k(8.0) + field;
            }
            if rows > 0 {
                h += k(8.0) + rows as f32 * row_h;
            }
            if hint {
                h += k(6.0) + small;
            }
            h
        };
        let room = page.height as f32 - 2.0 * k(MARGIN);
        let most = view.choices.len().min(MAX_ROWS);
        let least = most.min(1);
        let (shown, hint) = [true, false].into_iter().find_map(|hint| {
            (least..=most)
                .rev()
                .find(|&rows| height(rows, hint) <= room)
                .map(|rows| (rows, hint))
        })?;
        let (width, height) = (width as u32, height(shown, hint).ceil() as u32);
        let rect = WindowRect {
            x: page.x + ((page.width - width) / 2) as i32,
            y: page.y + k(MARGIN).round() as i32,
            width,
            height,
        };
        let mut y = rect.y as f32 + k(PAD);
        let asker_y = y;
        y += small + k(2.0);
        let title_y = y;
        y += normal;
        let message_y = y + k(4.0);
        if lines > 0 {
            y = message_y + lines as f32 * normal;
        }
        let left = rect.x as f32 + k(PAD);
        let inner = width as f32 - 2.0 * k(PAD);
        let input = view.input.is_some().then(|| {
            y += k(8.0);
            let area = [left, y, inner, field];
            y += field;
            area
        });
        let rows_y = y + k(8.0);
        if shown > 0 {
            y = rows_y + shown as f32 * row_h;
        }
        let hint_y = hint.then_some(y + k(6.0));
        Some(Self {
            sizing,
            rect,
            asker_y,
            title_y,
            message_y,
            input,
            rows_y,
            row_h,
            shown,
            hint_y,
        })
    }

    /// The panel's rectangle.
    fn rect_f(&self) -> [f32; 4] {
        let r = self.rect;
        [r.x as f32, r.y as f32, r.width as f32, r.height as f32]
    }

    /// The room inside the panel's padding: left, top, width, height.
    fn inner(&self) -> [f32; 4] {
        let pad = self.sizing.scaled(PAD);
        let [x, y, w, h] = self.rect_f();
        [x + pad, y + pad, w - 2.0 * pad, h - 2.0 * pad]
    }
}

#[cfg(test)]
mod tests {
    use sighurt_api::input::{KeyCode, Modifiers};
    use sighurt_api::prompt::InputView as PromptInput;

    use super::*;

    const FONT: &[u8] =
        include_bytes!("../../../render/sighurt-render/tests/fonts/Cantarell-Regular.ttf");

    fn page(width: u32, height: u32) -> WindowRect {
        WindowRect {
            x: 0,
            y: 40,
            width,
            height,
        }
    }

    fn choice(label: &str) -> ChoiceView {
        ChoiceView {
            label: label.into(),
            detail: None,
            disabled: false,
        }
    }

    fn view(input: Option<PromptInput>, choices: Vec<ChoiceView>) -> PromptView {
        PromptView {
            id: PromptId::next(),
            asker: Asker::Page("example.com".into()),
            title: "Confirm".into(),
            message: "Delete it?\nThis cannot be undone.".into(),
            input,
            selected: (!choices.is_empty()).then_some(0),
            total: choices.len(),
            choices,
            filters: false,
        }
    }

    fn panel(view: &PromptView, width: u32, height: u32) -> PromptPanel {
        let mut panel = PromptPanel::new();
        panel.sync(Some(view), page(width, height), 14);
        panel
    }

    fn key(key: Key, text: Option<&str>, modifiers: Modifiers) -> KeyEvent {
        KeyEvent {
            code: KeyCode(30),
            key,
            state: ButtonState::Pressed,
            repeat: false,
            modifiers,
            consumed: Modifiers::default(),
            text: text.map(Into::into),
        }
    }

    fn named(name: &str) -> KeyEvent {
        key(Key::Named(name.into()), None, Modifiers::default())
    }

    fn typed(text: &str) -> KeyEvent {
        key(
            Key::Character(text.into()),
            Some(text),
            Modifiers::default(),
        )
    }

    fn commands(actions: &[ChromeAction]) -> Vec<Command> {
        actions
            .iter()
            .filter_map(|action| match action {
                ChromeAction::Command(command) => Some(command.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn keys_become_prompt_commands() {
        let view = view(None, vec![choice("OK"), choice("Cancel")]);
        let mut panel = panel(&view, 800, 600);
        let shift = Modifiers {
            shift: true,
            ..Modifiers::default()
        };
        let cases = [
            (named("Enter"), Command::PromptAccept),
            (named("Escape"), Command::PromptCancel),
            (named("ArrowDown"), Command::PromptNext),
            (named("Tab"), Command::PromptNext),
            (named("ArrowUp"), Command::PromptPrevious),
            (
                key(Key::Named("Tab".into()), None, shift),
                Command::PromptPrevious,
            ),
        ];
        for (event, command) in cases {
            assert_eq!(commands(&panel.key(&event)), [command]);
        }
        // Repeats of Enter and Escape do nothing; the arrows repeat.
        for name in ["Enter", "Escape"] {
            let mut event = named(name);
            event.repeat = true;
            assert!(panel.key(&event).is_empty(), "{name}");
        }
        let mut down = named("ArrowDown");
        down.repeat = true;
        assert_eq!(commands(&panel.key(&down)), [Command::PromptNext]);
        // With no input, typing does nothing.
        assert!(panel.key(&typed("a")).is_empty());
        // Releases do nothing.
        let mut release = named("Enter");
        release.state = ButtonState::Released;
        assert!(panel.key(&release).is_empty());
    }

    #[test]
    fn typing_reports_the_text_with_the_prompt_id() {
        let input = PromptInput {
            initial: "ab".into(),
            secret: false,
        };
        let view = view(Some(input), vec![choice("OK")]);
        let mut panel = panel(&view, 800, 600);
        // The starting text is selected: typing replaces it.
        let actions = panel.key(&typed("x"));
        let [ChromeAction::PromptText { prompt, text }] = actions.as_slice() else {
            panic!("{actions:?}");
        };
        assert_eq!((*prompt, text.expose()), (view.id, "x"));
        let actions = panel.key(&named("Backspace"));
        assert!(matches!(
            actions.as_slice(),
            [ChromeAction::PromptText { text, .. }] if text.expose().is_empty()
        ));
        // A key that changes nothing reports nothing.
        assert!(panel.key(&named("ArrowLeft")).is_empty());
        assert!(panel.take_dirty());
    }

    #[test]
    fn a_new_prompt_resets_the_editor() {
        let input = |initial: &str| PromptInput {
            initial: initial.into(),
            secret: false,
        };
        let first = view(Some(input("one")), vec![choice("OK")]);
        let mut panel = panel(&first, 800, 600);
        panel.key(&typed("z"));
        // The same prompt again keeps what was typed.
        panel.sync(Some(&first), page(800, 600), 14);
        assert_eq!(panel.editor.text(), "z");
        let second = view(Some(input("two")), vec![choice("OK")]);
        panel.sync(Some(&second), page(800, 600), 14);
        assert_eq!(panel.editor.text(), "two");
        assert_eq!(panel.editor.selection(), 0..3);
        panel.sync(None, page(800, 600), 14);
        assert!(!panel.is_open());
        assert_eq!(panel.editor.text(), "");
        assert_eq!(panel.rect(), WindowRect::default());
    }

    #[test]
    fn a_password_never_leaves_but_as_prompt_text() {
        let input = PromptInput {
            initial: String::new(),
            secret: true,
        };
        let view = view(Some(input), vec![choice("Sign in"), choice("Cancel")]);
        let mut panel = panel(&view, 800, 600);
        let mut all = Vec::new();
        for c in "hunter2".chars() {
            all.extend(panel.key(&typed(&c.to_string())));
        }
        let control = Modifiers {
            control: true,
            ..Modifiers::default()
        };
        let letter = |c: &str| key(Key::Character(c.into()), None, control);
        all.extend(panel.key(&letter("a")));
        all.extend(panel.key(&letter("c")));
        all.extend(panel.key(&letter("x")));
        assert_eq!(panel.editor.text(), "hunter2");
        assert!(!all.iter().any(|a| matches!(a, ChromeAction::Copy(_))));
        for action in &all {
            match action {
                ChromeAction::PromptText { .. } => {}
                other => assert!(!format!("{other:?}").contains("hunter"), "{other:?}"),
            }
        }
        let debug = format!("{panel:?} {all:?}");
        assert!(!debug.contains("hunter"), "{debug}");
        let mut fonts = Fonts::from_data([FONT.to_vec()]);
        let field = panel.text_field(&mut fonts).expect("an input");
        assert_eq!(field.surface, PROMPT);
        assert_eq!(field.state.purpose, TextPurpose::Password);
        assert!(field.state.surrounding.is_none());
        assert!(!format!("{field:?}").contains("hunter"));
    }

    #[test]
    fn a_plain_input_is_a_normal_field() {
        let input = PromptInput {
            initial: "abc".into(),
            secret: false,
        };
        let view = view(Some(input), vec![choice("OK")]);
        let mut panel = panel(&view, 800, 600);
        let mut fonts = Fonts::from_data([FONT.to_vec()]);
        let field = panel.text_field(&mut fonts).expect("an input");
        assert_eq!(field.state.purpose, TextPurpose::Normal);
        assert!(field.state.surrounding.is_some());
        let none = self::view(None, vec![choice("OK")]);
        let mut panel = self::panel(&none, 800, 600);
        assert!(panel.text_field(&mut fonts).is_none());
    }

    #[test]
    fn the_panel_fits_the_page_area_at_every_size() {
        let many: Vec<_> = (0..30).map(|i| choice(&format!("Option {i}"))).collect();
        let input = PromptInput {
            initial: String::new(),
            secret: false,
        };
        for font_size in [10, 14, 18, 24] {
            for width in [0, 40, 100, 200, 400, 700, 1200] {
                for height in [0, 30, 100, 160, 240, 400, 900] {
                    for choices in [Vec::new(), many.clone()] {
                        for input in [None, Some(input.clone())] {
                            let view = view(input, choices.clone());
                            let area = page(width, height);
                            let mut panel = PromptPanel::new();
                            panel.sync(Some(&view), area, font_size);
                            let r = panel.rect();
                            if r.width == 0 || r.height == 0 {
                                continue;
                            }
                            let what = format!("{font_size} {width}x{height} {r:?}");
                            assert!(r.x >= area.x && r.y >= area.y, "{what}");
                            assert!(r.x as u32 + r.width <= area.x as u32 + area.width, "{what}");
                            assert!(
                                r.y as u32 + r.height <= area.y as u32 + area.height,
                                "{what}"
                            );
                            assert!(
                                r.width as f32 <= 560.0 * f32::from(font_size) / 14.0,
                                "{what}"
                            );
                        }
                    }
                }
            }
        }
        // And at a usual size it is there, at the top and centred.
        let view = view(None, vec![choice("OK")]);
        let panel = panel(&view, 800, 600);
        let r = panel.rect();
        assert_eq!((r.width, r.x), (560, 120));
        assert!(r.y > 40);
    }

    #[test]
    fn hostile_text_keeps_the_panel_its_size() {
        let hostile = "W".repeat(5000) + "\u{202e}evil\u{200b}";
        let mut view = view(None, vec![choice(&hostile), choice("b")]);
        view.message = format!("{hostile}\n{hostile}");
        view.title = hostile.clone();
        view.choices[1].detail = Some(hostile.clone());
        view.asker = Asker::Page(hostile);
        let mut panel = panel(&view, 800, 600);
        let mut fonts = Fonts::from_data([FONT.to_vec()]);
        let rect = panel.rect();
        assert!(rect.width <= 560 && rect.height <= 600);
        let mut pen = Pen::new(rect);
        panel.draw(&mut pen, &mut fonts, &Colors::default(), true);
        assert_eq!(panel.rect(), rect);
    }

    #[test]
    fn a_long_list_scrolls_around_the_selection() {
        let choices: Vec<_> = (0..40).map(|i| choice(&format!("Option {i}"))).collect();
        let mut view = view(None, choices);
        view.selected = Some(25);
        let mut panel = panel(&view, 800, 600);
        let shown = panel.geometry().unwrap().shown;
        assert_eq!(shown, MAX_ROWS);
        assert!(panel.first <= 25 && 25 < panel.first + shown);
        // Moving the selection up past the window moves the window.
        view.selected = Some(2);
        panel.sync(Some(&view), page(800, 600), 14);
        assert_eq!(panel.first, 2);
        // The wheel scrolls it, and never past the ends.
        let rect = panel.rect();
        let wheel = |y| PointerEvent::Scroll {
            delta: ScrollDelta::Wheel { x: 0, y },
            position: sighurt_api::geometry::SurfacePoint { x: 10.0, y: 10.0 },
            modifiers: Modifiers::default(),
        };
        panel.pointer(rect, &wheel(120));
        assert_eq!(panel.first, 5);
        panel.pointer(rect, &wheel(-120 * 100));
        assert_eq!(panel.first, 0);
        panel.pointer(rect, &wheel(120 * 100));
        assert_eq!(panel.first, 40 - shown);
    }

    #[test]
    fn a_click_picks_the_row_the_press_went_down_on() {
        let mut choices = vec![choice("A"), choice("B"), choice("C")];
        choices[2].disabled = true;
        let view = view(None, choices);
        let mut panel = panel(&view, 800, 600);
        let rect = panel.rect();
        let g = panel.geometry().unwrap();
        let at = |row: usize| sighurt_api::geometry::SurfacePoint {
            x: 40.0,
            y: f64::from(g.rows_y + (row as f32 + 0.5) * g.row_h) - f64::from(rect.y),
        };
        let button = |state, row| PointerEvent::Button {
            button: PointerButton::Left,
            state,
            position: at(row),
            modifiers: Modifiers::default(),
        };
        panel.pointer(rect, &button(ButtonState::Pressed, 1));
        let up = panel.pointer(rect, &button(ButtonState::Released, 1));
        assert!(matches!(
            up.as_slice(),
            [ChromeAction::PromptPick { prompt, choice: 1 }] if *prompt == view.id
        ));
        // Down on one, up on another: nothing. A disabled row cannot be picked.
        panel.pointer(rect, &button(ButtonState::Pressed, 0));
        assert!(panel
            .pointer(rect, &button(ButtonState::Released, 1))
            .is_empty());
        panel.pointer(rect, &button(ButtonState::Pressed, 2));
        assert!(panel
            .pointer(rect, &button(ButtonState::Released, 2))
            .is_empty());
        // Hover marks the panel changed, once.
        panel.take_dirty();
        panel.pointer(
            rect,
            &PointerEvent::Motion {
                position: at(0),
                modifiers: Modifiers::default(),
            },
        );
        assert!(panel.take_dirty() && panel.hovering());
        panel.pointer(
            rect,
            &PointerEvent::Motion {
                position: at(0),
                modifiers: Modifiers::default(),
            },
        );
        assert!(!panel.take_dirty());
    }

    #[test]
    fn an_unchanged_view_is_not_damage() {
        let view = view(None, vec![choice("OK")]);
        let mut panel = panel(&view, 800, 600);
        assert!(panel.take_dirty());
        panel.sync(Some(&view), page(800, 600), 14);
        assert!(!panel.take_dirty());
        panel.sync(Some(&view), page(800, 500), 14);
        assert!(panel.take_dirty());
    }
}
