//! The prompt in the terminal: the one question the core holds open
//! (`docs/rewrite/prompt-2026-11-29.md` §7), drawn as rows over the bottom of the page rows,
//! just above the command line, and answered with the keys and the mouse.
//!
//! Owns: the rows' layout and drawing from a [`PromptView`], the input's editor (reset whenever
//! the prompt's id changes), the mapping of keys onto the `prompt.*` commands and of edits onto
//! [`BrowserEvent::PromptText`], a paste into the input, and the choice rows a click lands on
//! ([`BrowserEvent::PromptPick`]). Must not own: whether a prompt is open or what an answer
//! does (the core's), the page image (the owner loop crops it to the rows above
//! [`Drawn::rows`]; nothing here resizes a view), or how the keys got here (the key engine's
//! line table runs first; what no binding takes arrives as the chrome's input).
//!
//! Rows, top to bottom: the asker on a row of its own in the chrome's words (`host asks`,
//! `sig asks`; page text never goes in it), the title, the message (page text: each line
//! sanitized and wrapped to the width, at most [`MESSAGE_ROWS`] rows, the last ending in `…`
//! when there was more), the input (`> `; a secret input shows one `•` a character and never
//! its text), a window of up to [`CHOICE_ROWS`] choices around the selected one (the selected
//! in reverse video, a disabled one and a choice's detail dimmed), and a hint. A terminal with
//! too few rows drops rows in this order of importance: the asker, the input, the selected
//! choice, the title, the message, the other choices, the hint. Every string passes
//! [`sanitize`] and is cut to the width in cells, so nothing a page says leaves its cell.
//! A page area with no rows has no room for a prompt.

use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use sighurt_api::commands::Command;
use sighurt_api::input::{ButtonState, Key, KeyEvent};
use sighurt_api::prompt::{Asker, PromptView, Secret};
use sighurt_core::BrowserEvent;

use crate::chrome::{editor_line, fit_cols, LineEditor, PageArea};
use crate::grid::{Attrs, Color, Grid};
use crate::sanitize::sanitize;

/// The most rows of message shown.
pub const MESSAGE_ROWS: usize = 4;
/// The most choices shown at once.
pub const CHOICE_ROWS: usize = 8;
/// What dimmed text is drawn in: the palette's grey.
const DIM: Color = Color::Indexed(8);
/// The input's prompt.
const INPUT_PROMPT: &str = "> ";
/// One secret character.
const BULLET: &str = "•";

/// What drawing the prompt left: how many rows it covers at the bottom of the page area, and
/// where the terminal cursor goes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Drawn {
    /// Rows covered, counted up from the page area's last row. The page image is cut above
    /// them.
    pub rows: u16,
    /// The input's cursor: `(column, row)`.
    pub cursor: Option<(u16, u16)>,
}

/// What a mouse event over the prompt's rows came to.
#[derive(Clone, Debug, PartialEq)]
pub enum Click {
    /// Not on the prompt: it goes where it would have gone.
    Outside,
    /// On the prompt, which takes it (and the page does not see it); maybe a pick.
    Inside(Option<BrowserEvent>),
}

/// The open prompt as this frontend holds it. Its `Debug` leaves out what is typed, which may be
/// a password.
pub struct Open {
    view: PromptView,
    editor: LineEditor,
    /// The first row covered, the rows covered, and the choice shown on each row, as last drawn.
    top: u16,
    rows: u16,
    hits: Vec<(u16, usize)>,
}

impl std::fmt::Debug for Open {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Open")
            .field("id", &self.view.id)
            .field("typed", &self.editor.text().len())
            .field("top", &self.top)
            .field("rows", &self.rows)
            .finish_non_exhaustive()
    }
}

impl Open {
    /// Starts on `view`, with the input at its starting text.
    pub fn new(view: PromptView) -> Self {
        let editor = start_editor(&view);
        Self {
            view,
            editor,
            top: 0,
            rows: 0,
            hits: Vec::new(),
        }
    }

    /// The prompt's identity.
    pub fn id(&self) -> sighurt_api::ids::PromptId {
        self.view.id
    }

    /// The view the core last gave.
    pub fn view(&self) -> &PromptView {
        &self.view
    }

    /// The text the input holds.
    pub fn text(&self) -> &str {
        self.editor.text()
    }

    /// Takes the core's newer view. A new id (a prompt's next step, another prompt) resets the
    /// input to its starting text; the same id keeps what was typed.
    pub fn update(&mut self, view: PromptView) {
        if view.id != self.view.id {
            self.editor = start_editor(&view);
            self.rows = 0;
            self.hits.clear();
        }
        self.view = view;
    }

    /// What a key press does: Enter, Escape, the arrows and Tab are the `prompt.*` commands (a
    /// repeat of Enter or Escape does nothing); any other key edits the input and reports it.
    pub fn key(&mut self, event: &KeyEvent) -> Vec<BrowserEvent> {
        if event.state == ButtonState::Released {
            return Vec::new();
        }
        let command = |command| vec![BrowserEvent::Command(command)];
        if let Key::Named(name) = &event.key {
            let shift = event.modifiers.shift;
            match name.as_str() {
                "Enter" => {
                    return match event.repeat {
                        true => Vec::new(),
                        false => command(Command::PromptAccept),
                    }
                }
                "Escape" => {
                    return match event.repeat {
                        true => Vec::new(),
                        false => command(Command::PromptCancel),
                    }
                }
                "ArrowDown" => return command(Command::PromptNext),
                "ArrowUp" => return command(Command::PromptPrevious),
                "Tab" if shift => return command(Command::PromptPrevious),
                "Tab" => return command(Command::PromptNext),
                _ => {}
            }
        }
        if self.view.input.is_none() {
            return Vec::new();
        }
        let before = self.editor.text().to_owned();
        edit(&mut self.editor, event);
        self.changed(&before)
    }

    /// A paste goes into the input, if there is one (a password too).
    pub fn paste(&mut self, text: &str) -> Vec<BrowserEvent> {
        if self.view.input.is_none() {
            return Vec::new();
        }
        let before = self.editor.text().to_owned();
        self.editor.paste(text);
        self.changed(&before)
    }

    /// Input-method text for the input.
    pub fn insert(&mut self, text: &str) -> Vec<BrowserEvent> {
        if self.view.input.is_none() {
            return Vec::new();
        }
        let before = self.editor.text().to_owned();
        self.editor.insert(text);
        self.changed(&before)
    }

    fn changed(&self, before: &str) -> Vec<BrowserEvent> {
        if self.editor.text() == before {
            return Vec::new();
        }
        vec![BrowserEvent::PromptText {
            prompt: self.view.id,
            text: Secret::new(self.editor.text().to_owned()),
        }]
    }

    /// Whether a mouse event at the 0-based `column`, `row` is on the prompt's rows, and the
    /// pick a left press on a choice makes.
    pub fn click(&self, column: u16, row: u16, press: bool) -> Click {
        if self.rows == 0 || row < self.top || row >= self.top + self.rows {
            return Click::Outside;
        }
        let pick = self
            .hits
            .iter()
            .find(|(at, _)| *at == row && press)
            .map(|&(_, choice)| BrowserEvent::PromptPick {
                prompt: self.view.id,
                choice,
            });
        let _ = column;
        Click::Inside(pick)
    }

    /// Draws the prompt over the last rows of `area`, and remembers where its rows are.
    pub fn draw(&mut self, grid: &mut Grid, area: PageArea) -> Drawn {
        let cols = area.cols.min(grid.cols());
        let avail = area.rows.min(grid.rows().saturating_sub(area.row));
        self.hits.clear();
        let mut layout = Layout::new(&self.view, cols, avail);
        let rows = u16::try_from(layout.len()).unwrap_or(0);
        if rows == 0 || cols == 0 {
            self.rows = 0;
            return Drawn::default();
        }
        let top = area.row + avail - rows;
        self.top = top;
        self.rows = rows;
        let mut cursor = None;
        for (line, row) in layout.drain().into_iter().zip(top..) {
            for col in 0..cols {
                grid.put_cluster(col, row, " ", Color::Default, Color::Default, line.base());
            }
            match line {
                Line::Asker(text) => {
                    grid.put_text(0, row, &text, Color::Default, Color::Default, bold());
                }
                Line::Text(text) => {
                    grid.put_text(
                        0,
                        row,
                        &text,
                        Color::Default,
                        Color::Default,
                        Attrs::default(),
                    );
                }
                Line::Dim(text) => {
                    grid.put_text(0, row, &text, DIM, Color::Default, Attrs::default());
                }
                Line::Input => {
                    let (text, column) = self.input_line(cols);
                    grid.put_text(
                        0,
                        row,
                        &text,
                        Color::Default,
                        Color::Default,
                        Attrs::default(),
                    );
                    cursor = column.map(|column| (column, row));
                }
                Line::Choice {
                    index,
                    label,
                    detail,
                    selected,
                    disabled,
                } => {
                    let attrs = Attrs {
                        reverse: selected,
                        ..Attrs::default()
                    };
                    let fg = if disabled { DIM } else { Color::Default };
                    let end = grid.put_text(0, row, &label, fg, Color::Default, attrs);
                    if let Some(detail) = detail {
                        grid.put_text(end, row, &detail, DIM, Color::Default, attrs);
                    }
                    if !disabled {
                        self.hits.push((row, index));
                    }
                }
            }
        }
        Drawn { rows, cursor }
    }

    /// The input's row text and the cursor's column on it.
    fn input_line(&self, cols: u16) -> (String, Option<u16>) {
        if !self.view.input.as_ref().is_some_and(|input| input.secret) {
            let (text, column) = editor_line(&self.editor, INPUT_PROMPT, cols);
            return (text, column);
        }
        // One bullet for each grapheme: the text never reaches the screen.
        let room = usize::from(cols).saturating_sub(INPUT_PROMPT.width());
        let count = self.editor.text().graphemes(true).count();
        let cursor = self.editor.before_cursor().graphemes(true).count();
        let start = cursor.saturating_add(1).saturating_sub(room).min(cursor);
        let shown = count.saturating_sub(start).min(room);
        let text = format!("{INPUT_PROMPT}{}", BULLET.repeat(shown));
        let column = (INPUT_PROMPT.width() + cursor - start).min(usize::from(cols.max(1)) - 1);
        (text, u16::try_from(column).ok())
    }
}

fn bold() -> Attrs {
    Attrs {
        bold: true,
        ..Attrs::default()
    }
}

fn start_editor(view: &PromptView) -> LineEditor {
    match &view.input {
        // The starting text is selected, as in the window: typing replaces it.
        Some(input) if !input.secret => {
            let mut editor = LineEditor::from_text(input.initial.as_str());
            editor.select_all();
            editor
        }
        _ => LineEditor::new(),
    }
}

/// The input's editing keys, a subset of the address line's: motion, deletion, Ctrl+A, typing.
fn edit(editor: &mut LineEditor, event: &KeyEvent) {
    let word = event.modifiers.control && !event.consumed.control;
    let alt = event.modifiers.alt && !event.consumed.alt;
    match &event.key {
        Key::Named(name) => match name.as_str() {
            "ArrowLeft" if word => editor.word_left(),
            "ArrowRight" if word => editor.word_right(),
            "ArrowLeft" => editor.left(),
            "ArrowRight" => editor.right(),
            "Home" => editor.home(),
            "End" => editor.end(),
            "Backspace" | "Delete" if word => editor.delete_word(name == "Delete"),
            "Backspace" => editor.backspace(),
            "Delete" => editor.delete(),
            _ => {}
        },
        Key::Character(letter) if word => {
            if matches!(letter.as_str(), "a" | "A") {
                editor.select_all();
            }
        }
        _ => {
            if let Some(text) = event.text.as_deref().filter(|_| !alt && !word) {
                editor.insert(text);
            }
        }
    }
}

/// One row of the prompt, with its text already contained and cut.
enum Line {
    Asker(String),
    Text(String),
    Dim(String),
    Input,
    Choice {
        index: usize,
        label: String,
        detail: Option<String>,
        selected: bool,
        disabled: bool,
    },
}

impl Line {
    /// The attributes a row's blank background has (a selected choice's bar is reverse).
    fn base(&self) -> Attrs {
        match self {
            Line::Choice { selected: true, .. } => Attrs {
                reverse: true,
                ..Attrs::default()
            },
            _ => Attrs::default(),
        }
    }
}

/// The rows of a prompt that fit in `avail` rows of `cols` columns.
struct Layout(Vec<Line>);

impl Layout {
    fn new(view: &PromptView, cols: u16, avail: u16) -> Self {
        let width = usize::from(cols);
        let mut budget = usize::from(avail);
        let mut take = |wanted: usize| {
            let got = wanted.min(budget);
            budget -= got;
            got
        };
        let message = wrap(&view.message, width, MESSAGE_ROWS);
        let window = view.choices.len().min(CHOICE_ROWS);
        // In the order they matter.
        let asker = take(1);
        let input = take(usize::from(view.input.is_some()));
        let selected = take(usize::from(window > 0));
        let title = take(1);
        let message_rows = take(message.len());
        let more_choices = take(window.saturating_sub(selected));
        let hint = take(1);

        let mut lines = Vec::new();
        if asker > 0 {
            let who = match &view.asker {
                Asker::Page(host) => format!("{} asks", sanitize(host)),
                Asker::Browser => "sig asks".to_owned(),
            };
            lines.push(Line::Asker(fit_cols(&who, cols)));
        }
        if title > 0 {
            lines.push(Line::Text(fit_cols(&sanitize(&view.title), cols)));
        }
        let mut message = message;
        if message_rows < message.len() {
            message.truncate(message_rows);
        }
        lines.extend(message.into_iter().map(Line::Text));
        if input > 0 {
            lines.push(Line::Input);
        }
        let shown = selected + more_choices;
        if shown > 0 {
            let at = view.selected.unwrap_or(0).min(view.choices.len() - 1);
            let first = at
                .saturating_sub(shown / 2)
                .min(view.choices.len().saturating_sub(shown));
            for (index, choice) in view.choices.iter().enumerate().skip(first).take(shown) {
                let current = view.selected == Some(index);
                let marker = if current { "> " } else { "  " };
                let label = fit_cols(&format!("{marker}{}", sanitize(&choice.label)), cols);
                let used = label.width();
                let detail = choice
                    .detail
                    .as_deref()
                    .map(sanitize)
                    .filter(|detail| !detail.is_empty() && used + 3 < width)
                    .map(|detail| {
                        fit_cols(
                            &format!("  {detail}"),
                            cols - u16::try_from(used).unwrap_or(0),
                        )
                    });
                lines.push(Line::Choice {
                    index,
                    label,
                    detail,
                    selected: current,
                    disabled: choice.disabled,
                });
            }
        }
        if hint > 0 {
            let hint_text = if view.choices.is_empty() {
                "Enter: accept  Esc: cancel".to_owned()
            } else {
                let place = view.selected.map_or(0, |at| at + 1);
                let count = if view.total > view.choices.len() {
                    format!("{place}/{} of {}", view.choices.len(), view.total)
                } else {
                    format!("{place}/{}", view.choices.len())
                };
                format!("Enter: accept  Esc: cancel  Up/Down: choose  {count}")
            };
            lines.push(Line::Dim(fit_cols(&hint_text, cols)));
        }
        Self(lines)
    }

    fn len(&self) -> usize {
        self.0.len()
    }

    fn drain(&mut self) -> Vec<Line> {
        std::mem::take(&mut self.0)
    }
}

/// `text`'s lines wrapped to `width` columns, at most `rows` of them, the last ending in `…`
/// when there was more. Each line is sanitized first (a newline is a line break, nothing else
/// is a control).
fn wrap(text: &str, width: usize, rows: usize) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    if width == 0 || rows == 0 {
        return all;
    }
    'lines: for line in text.split('\n') {
        let line = sanitize(line);
        let mut current = String::new();
        let mut used = 0;
        for cluster in line.graphemes(true) {
            let cells = cluster.width();
            if used + cells > width && used > 0 {
                all.push(std::mem::take(&mut current));
                used = 0;
                if all.len() > rows {
                    break 'lines;
                }
            }
            current.push_str(cluster);
            used += cells;
        }
        all.push(current);
        if all.len() > rows {
            break;
        }
    }
    while all.last().is_some_and(String::is_empty) {
        all.pop();
    }
    let cut = all.len() > rows;
    all.truncate(rows);
    if cut {
        if let Some(last) = all.last_mut() {
            let cols = u16::try_from(width).unwrap_or(u16::MAX);
            *last = fit_cols(&format!("{last}…"), cols);
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use sighurt_api::ids::PromptId;
    use sighurt_api::input::{KeyCode, Modifiers};
    use sighurt_api::prompt::{ChoiceView, InputView};

    fn choice(label: &str) -> ChoiceView {
        ChoiceView {
            label: label.into(),
            detail: None,
            disabled: false,
        }
    }

    fn view(id: PromptId) -> PromptView {
        PromptView {
            id,
            asker: Asker::Page("example.com".into()),
            title: "Confirm".into(),
            message: "Delete it?".into(),
            input: None,
            choices: vec![choice("OK"), choice("Cancel")],
            selected: Some(0),
            total: 2,
            filters: false,
        }
    }

    fn with_input(id: PromptId, secret: bool, initial: &str) -> PromptView {
        PromptView {
            input: Some(InputView {
                initial: initial.into(),
                secret,
            }),
            choices: vec![choice("Sign in"), choice("Cancel")],
            ..view(id)
        }
    }

    fn key(name: &str) -> KeyEvent {
        KeyEvent {
            code: KeyCode(0),
            key: Key::Named(name.into()),
            state: ButtonState::Pressed,
            repeat: false,
            modifiers: Modifiers::default(),
            consumed: Modifiers::default(),
            text: None,
        }
    }

    fn typed(text: &str) -> KeyEvent {
        KeyEvent {
            key: Key::Character(text.into()),
            text: Some(text.into()),
            ..key("")
        }
    }

    fn area(rows: u16, cols: u16) -> PageArea {
        PageArea {
            row: 1,
            rows,
            cols,
            cursor: None,
        }
    }

    fn row_text(grid: &Grid, row: u16) -> String {
        (0..grid.cols())
            .filter_map(|col| grid.cell(col, row))
            .map(|cell| cell.grapheme.as_str())
            .collect::<String>()
            .trim_end()
            .to_owned()
    }

    fn text_of(grid: &Grid) -> Vec<String> {
        (0..grid.rows()).map(|row| row_text(grid, row)).collect()
    }

    #[test]
    fn rows_run_asker_title_message_choices_hint_above_the_command_line() {
        let mut open = Open::new(view(PromptId::next()));
        let mut grid = Grid::new(40, 12);
        let drawn = open.draw(&mut grid, area(10, 40));
        assert_eq!(drawn.rows, 6);
        let rows = text_of(&grid);
        // The page area is rows 1..11; the prompt takes its bottom six.
        assert_eq!(rows[5], "example.com asks");
        assert_eq!(rows[6], "Confirm");
        assert_eq!(rows[7], "Delete it?");
        assert_eq!(rows[8], "> OK");
        assert_eq!(rows[9], "  Cancel");
        assert!(rows[10].starts_with("Enter: accept"), "{}", rows[10]);
        assert_eq!(rows[11], "", "the command line's row is untouched");
        assert!(grid.cell(0, 8).is_some_and(|cell| cell.attrs.reverse));
        assert!(grid.cell(0, 9).is_some_and(|cell| !cell.attrs.reverse));
    }

    #[test]
    fn the_browsers_own_question_says_sig_asks() {
        let mut view = view(PromptId::next());
        view.asker = Asker::Browser;
        let mut grid = Grid::new(30, 10);
        Open::new(view).draw(&mut grid, area(8, 30));
        assert!(text_of(&grid).iter().any(|row| row == "sig asks"));
    }

    #[test]
    fn a_secret_input_shows_bullets_and_never_its_text() {
        let mut open = Open::new(with_input(PromptId::next(), true, ""));
        for letter in ["h", "u", "n", "t", "e", "r", "2"] {
            open.key(&typed(letter));
        }
        let mut grid = Grid::new(40, 14);
        let drawn = open.draw(&mut grid, area(12, 40));
        let rows = text_of(&grid);
        let input = rows.iter().find(|row| row.starts_with("> ")).unwrap();
        assert_eq!(input, "> •••••••");
        assert!(rows.iter().all(|row| !row.contains("hunter2")));
        let (column, row) = drawn.cursor.expect("cursor");
        assert_eq!((column, row), (9, 9));
    }

    #[test]
    fn an_input_shows_its_text_and_the_cursor_follows() {
        let mut open = Open::new(with_input(PromptId::next(), false, "ab"));
        let mut grid = Grid::new(40, 14);
        let drawn = open.draw(&mut grid, area(12, 40));
        assert!(text_of(&grid).iter().any(|row| row == "> ab"));
        assert_eq!(drawn.cursor.map(|(column, _)| column), Some(4));
    }

    #[test]
    fn hostile_strings_stay_in_their_cells() {
        let mut view = view(PromptId::next());
        view.asker = Asker::Page("evil\u{1b}[2Jhost".into());
        view.title = "T\u{1b}]52;c;AAAA\u{7}itle".into();
        view.message = "line\u{1b}[31m one\n\u{202e}two\u{9b}1m\nthree".into();
        view.choices = vec![ChoiceView {
            label: "a\u{1b}[H wide 日本語日本語日本語日本語日本語日本語".into(),
            detail: Some("\u{1b}[2Kdetail".into()),
            disabled: false,
        }];
        let mut grid = Grid::new(20, 12);
        Open::new(view).draw(&mut grid, area(10, 20));
        for row in text_of(&grid) {
            assert!(
                !row.chars().any(|ch| ch.is_control() || ch == '\u{202e}'),
                "{row:?}"
            );
            assert!(row.width() <= 20, "{row:?}");
        }
    }

    #[test]
    fn a_long_message_wraps_and_is_cut_at_four_rows() {
        let mut view = view(PromptId::next());
        view.message = "word ".repeat(100);
        let mut grid = Grid::new(20, 20);
        let drawn = open_draw(view, &mut grid, 18, 20);
        // asker, title, 4 message rows, 2 choices, hint.
        assert_eq!(drawn.rows, 9);
        let rows = text_of(&grid);
        let ellipsis = rows
            .iter()
            .filter(|row| row.starts_with("word") && row.ends_with('…'))
            .count();
        assert_eq!(ellipsis, 1, "{rows:?}");
    }

    fn open_draw(view: PromptView, grid: &mut Grid, rows: u16, cols: u16) -> Drawn {
        Open::new(view).draw(grid, area(rows, cols))
    }

    #[test]
    fn eight_choices_around_the_selected_one() {
        let mut view = view(PromptId::next());
        view.choices = (0..30).map(|n| choice(&format!("opt{n}"))).collect();
        view.selected = Some(20);
        view.total = 30;
        let mut grid = Grid::new(30, 30);
        open_draw(view, &mut grid, 28, 30);
        let rows = text_of(&grid);
        let shown: Vec<_> = rows.iter().filter(|r| r.contains("opt")).collect();
        assert_eq!(shown.len(), 8);
        assert!(shown.iter().any(|r| r.as_str() == "> opt20"));
        assert!(shown.iter().any(|r| r.as_str() == "  opt23"));
        assert!(shown.iter().any(|r| r.as_str() == "  opt16"));
        assert!(!shown.iter().any(|r| r.as_str() == "  opt24"));
    }

    #[test]
    fn a_disabled_choice_is_dim_and_never_a_click() {
        let mut view = view(PromptId::next());
        view.choices = vec![
            choice("one"),
            ChoiceView {
                disabled: true,
                ..choice("two")
            },
        ];
        view.message.clear();
        let mut grid = Grid::new(30, 12);
        let mut open = Open::new(view);
        let drawn = open.draw(&mut grid, area(10, 30));
        assert_eq!(drawn.rows, 5, "asker, title, two choices, hint");
        let two = text_of(&grid)
            .iter()
            .position(|r| r.contains("two"))
            .unwrap() as u16;
        assert_eq!(grid.cell(2, two).unwrap().fg, DIM);
        assert_eq!(open.click(3, two, true), Click::Inside(None));
    }

    #[test]
    fn a_small_terminal_keeps_the_asker_the_input_and_the_selected_choice() {
        for rows in [3u16, 4, 5] {
            let mut view = with_input(PromptId::next(), false, "x");
            view.selected = Some(1);
            let mut grid = Grid::new(30, rows + 2);
            let drawn = open_draw(view, &mut grid, rows, 30);
            assert_eq!(drawn.rows, rows.min(drawn.rows));
            let text = text_of(&grid).join("\n");
            assert!(text.contains("example.com asks"), "{rows}: {text}");
            assert!(text.contains("> x"), "{rows}: {text}");
            assert!(text.contains("> Cancel"), "{rows}: {text}");
        }
        // Nothing fits in no rows.
        let mut grid = Grid::new(30, 5);
        let drawn = open_draw(view(PromptId::next()), &mut grid, 0, 30);
        assert_eq!(drawn.rows, 0);
    }

    #[test]
    fn keys_are_the_prompt_commands() {
        let mut open = Open::new(view(PromptId::next()));
        let command = |events: Vec<BrowserEvent>| match events.as_slice() {
            [BrowserEvent::Command(command)] => command.to_string(),
            other => format!("{other:?}"),
        };
        assert_eq!(command(open.key(&key("Enter"))), "prompt.accept");
        assert_eq!(command(open.key(&key("Escape"))), "prompt.cancel");
        assert_eq!(command(open.key(&key("ArrowDown"))), "prompt.next");
        assert_eq!(command(open.key(&key("Tab"))), "prompt.next");
        assert_eq!(command(open.key(&key("ArrowUp"))), "prompt.previous");
        let mut back = key("Tab");
        back.modifiers.shift = true;
        assert_eq!(command(open.key(&back)), "prompt.previous");
        // Repeats of Enter and Escape, and releases, do nothing.
        for name in ["Enter", "Escape"] {
            let mut held = key(name);
            held.repeat = true;
            assert!(open.key(&held).is_empty());
        }
        let mut release = key("Enter");
        release.state = ButtonState::Released;
        assert!(open.key(&release).is_empty());
        // No input: typing does nothing.
        assert!(open.key(&typed("a")).is_empty());
    }

    #[test]
    fn an_edit_is_reported_with_the_prompts_id_and_a_new_id_resets_the_editor() {
        let id = PromptId::next();
        let mut open = Open::new(with_input(id, false, "ab"));
        // The starting text is selected: End keeps it and moves to its end.
        assert!(open.key(&key("End")).is_empty());
        let events = open.key(&typed("c"));
        match events.as_slice() {
            [BrowserEvent::PromptText { prompt, text }] => {
                assert_eq!(*prompt, id);
                assert_eq!(text.expose(), "abc");
            }
            other => panic!("{other:?}"),
        }
        // A motion changes no text: nothing is reported.
        assert!(open.key(&key("ArrowLeft")).is_empty());
        // The same id keeps the text, a newer view of it too.
        open.update(with_input(id, false, "ab"));
        assert_eq!(open.text(), "abc");
        // A paste goes in.
        let events = open.paste("Z");
        assert!(matches!(
            events.as_slice(),
            [BrowserEvent::PromptText { .. }]
        ));
        assert_eq!(open.text(), "abZc");
        // Another id starts again from its own starting text.
        let next = PromptId::next();
        open.update(with_input(next, true, ""));
        assert_eq!(open.text(), "");
        assert_eq!(open.id(), next);
    }

    #[test]
    fn a_click_on_a_choice_row_picks_it_and_the_prompt_takes_every_click_on_its_rows() {
        let id = PromptId::next();
        let mut open = Open::new(view(id));
        let mut grid = Grid::new(30, 12);
        open.draw(&mut grid, area(10, 30));
        let rows = text_of(&grid);
        let cancel = rows.iter().position(|row| row.contains("Cancel")).unwrap() as u16;
        match open.click(2, cancel, true) {
            Click::Inside(Some(BrowserEvent::PromptPick { prompt, choice })) => {
                assert_eq!((prompt, choice), (id, 1));
            }
            other => panic!("{other:?}"),
        }
        // A release or a click on the title picks nothing but is not the page's.
        assert_eq!(open.click(2, cancel, false), Click::Inside(None));
        assert_eq!(open.click(2, cancel - 3, true), Click::Inside(None));
        // The page above the prompt is the page's.
        assert_eq!(open.click(2, 2, true), Click::Outside);
        assert_eq!(open.click(2, 11, true), Click::Outside);
    }
}
