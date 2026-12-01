//! The terminal chrome: the lines of the interface's terminal tree around the page, as
//! [`arrange`] puts them (by default one line above the page and one below it).
//!
//! Owns: the plain data the lines are drawn from, the grapheme editor for the
//! address and the find field, and which rows are left for the page. Must not own: tabs, the
//! committed URL, the keymap, or the terminal. Every page-supplied string is
//! passed through [`crate::sanitize`] before it is drawn, and cut to the row's
//! width.
//!
//! The summary line (the top line by default) is `[2/5] title — address · engine · MODE ·
//! keymap`, with `…` after the title while that tab is loading. The command line (the bottom
//! line by default) is the address
//! editor (prompt `→ `) or the find field (prompt `/`) while one is open,
//! otherwise the notice, otherwise the status. What the search in the page
//! found ("3 of 12") is right-aligned on it while there is one, after the
//! search's text when the field is closed, and in its place the error of a
//! command the address editor holds; a terminal too narrow for both drops it.
//! After the
//! address editor's text, with the cursor at its end, the rest of a visited
//! address it completes to shows in grey ([`ChromeState::address_ghost`]).
//!
//! A label line is a `Label` of the tree: the experience's text, spans in tones, drawn from
//! column 0 and cut to the row's width ([`ChromeState::labels`], by label id). It takes its
//! row after every other line, and only if more than that row is left, so it is the first line
//! dropped before the page loses its last row; a label with no spans is a blank row.
//!
//! The prompt's rows ([`crate::prompt`]) are drawn over the page by the owner loop after this;
//! it uses this module's `editor_line` and `fit_cols`.

use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use sighurt_api::ui::{Component, Kind, Node, Span, Tone};

use crate::grid::{Attrs, Color, Grid};
use crate::sanitize::sanitize;

/// The colour of a completion after the address editor's text: the palette's
/// grey (bright black), which every 256-colour terminal has.
const GHOST: Color = Color::Indexed(8);

/// Shown in [`ChromeState::mode_label`] while the page is graphics.
pub const MODE_GRAPHICS: &str = "GFX";
/// Shown in [`ChromeState::mode_label`] while the page is text.
pub const MODE_TEXT: &str = "TEXT";

/// One tab, as the top line shows it. Strings are page data until [`ChromeState::contain`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabLine {
    /// The page's title.
    pub title: String,
    /// The address.
    pub url: String,
    /// Whether the page is loading. Draws a `…` after the title.
    pub loading: bool,
    /// The engine's name, when the page has one.
    pub engine: Option<String>,
}

/// What the two chrome lines show. Every string is plain data.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChromeState {
    /// The tabs, in order.
    pub tabs: Vec<TabLine>,
    /// Index into [`Self::tabs`] of the selected tab.
    pub active: usize,
    /// The address editor, while the user is editing it.
    pub address_editing: Option<LineEditor>,
    /// The rest of the visited address the editor's text completes to, drawn after it while
    /// the cursor is at its end. Plain ASCII (an address as recorded), still sanitized when
    /// drawn.
    pub address_ghost: Option<String>,
    /// [`Self::address_editing`] is the find field: drawn after a `/`.
    pub finding: bool,
    /// What the search in the page found, while there is one: right-aligned on the bottom line.
    pub find: Option<String>,
    /// Why the command in the address editor doesn't run: right-aligned on the bottom line while
    /// the editor is open, in place of [`Self::find`]. Holds what the user typed.
    pub error: Option<String>,
    /// `GFX` or `TEXT`. Any other short label is drawn as it is.
    pub mode_label: String,
    /// What the keymap says about itself, such as `NORMAL`.
    pub keymap_indicator: Option<String>,
    /// A transient notice. It takes the bottom line over [`Self::status`].
    pub notice: Option<String>,
    /// The status line: a hovered link, or the page's own status.
    pub status: Option<String>,
    /// What each label of the terminal tree says, by label id. Page-independent text of the
    /// configuration, still sanitized by [`Self::contain`].
    pub labels: Vec<(u16, Vec<Span>)>,
}

impl Default for ChromeState {
    fn default() -> Self {
        Self {
            tabs: Vec::new(),
            active: 0,
            address_editing: None,
            address_ghost: None,
            finding: false,
            find: None,
            error: None,
            mode_label: MODE_GRAPHICS.to_string(),
            keymap_indicator: None,
            notice: None,
            status: None,
            labels: Vec::new(),
        }
    }
}

impl ChromeState {
    /// Run every page-supplied string through [`sanitize`].
    pub fn contain(&mut self) {
        for tab in &mut self.tabs {
            tab.title = sanitize(&tab.title);
            tab.url = sanitize(&tab.url);
            if let Some(engine) = &mut tab.engine {
                *engine = sanitize(engine);
            }
        }
        self.mode_label = sanitize(&self.mode_label);
        if let Some(keymap) = &mut self.keymap_indicator {
            *keymap = sanitize(keymap);
        }
        if let Some(notice) = &mut self.notice {
            *notice = sanitize(notice);
        }
        if let Some(status) = &mut self.status {
            *status = sanitize(status);
        }
        if let Some(find) = &mut self.find {
            *find = sanitize(find);
        }
        if let Some(error) = &mut self.error {
            *error = sanitize(error);
        }
        if let Some(editor) = &mut self.address_editing {
            editor.resanitize();
        }
        for (_, spans) in &mut self.labels {
            for span in spans {
                span.text = sanitize(&span.text);
            }
        }
    }

    /// Draw the chrome into `grid` as the standard terminal tree puts it: the summary line at
    /// the top, the command line at the bottom ([`ChromeState::draw_tree`]).
    pub fn draw(&self, grid: &mut Grid) -> PageArea {
        self.draw_tree(grid, &Node::terminal())
    }

    /// Draw the chrome into `grid` as `tree` (the interface's terminal tree) puts it: each line
    /// takes a row where the tree puts it, in tree order while rows remain, and the page gets
    /// the rows between ([`arrange`]).
    pub fn draw_tree(&self, grid: &mut Grid, tree: &Node) -> PageArea {
        let cols = grid.cols();
        let (lines, mut page) = arrange(tree, grid.rows(), cols);
        for (line, row) in lines {
            grid.clear_row(row);
            match line {
                Line::Summary => put_fitted(grid, row, &top_line(self, cols)),
                Line::CommandLine => page.cursor = self.command_line(grid, row, cols),
                Line::Label(id) => {
                    if let Some((_, spans)) = self.labels.iter().find(|(label, _)| *label == id) {
                        put_spans(grid, row, spans, cols);
                    }
                }
            }
        }
        page
    }

    /// The command line on `row`: the address editor or the find field while one is open,
    /// else the notice, else the status, and what the search found. Returns where the cursor
    /// is while the editor is open.
    fn command_line(&self, grid: &mut Grid, row: u16, cols: u16) -> Option<Cursor> {
        let (text, column, left_cols) = bottom_line(self, cols);
        put_fitted(grid, row, &text);
        let at_end = self
            .address_editing
            .as_ref()
            .is_some_and(|editor| editor.at_end() && !editor.selected());
        let ghost = self.address_ghost.as_deref();
        let ghost = ghost.filter(|_| at_end && !self.finding);
        if let (Some(ghost), Some(column)) = (ghost, column) {
            // Within the editor's part of the line, before what the search found.
            let room = left_cols.saturating_sub(column);
            let ghost = fit_cols(&sanitize(ghost), room);
            grid.put_text(column, row, &ghost, GHOST, Color::Default, Attrs::default());
        }
        column.map(|column| Cursor { column, row })
    }
}

/// What a chrome line is, as [`arrange`] names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line {
    /// The summary line.
    Summary,
    /// The command line.
    CommandLine,
    /// A label line, by the label's id.
    Label(u16),
}

/// Where `tree` (a column of lines and the page; anything else is taken as the standard
/// terminal tree) puts its lines in a terminal `rows` high and `cols` wide: each line its row,
/// and the page's rows. Lines take a row each in tree order while rows remain; the page gets
/// the rest, and none at all (at row 0) when there is no row left for it. With the standard
/// tree that is the summary on the first row and the command line on the last, the page
/// between, and in a terminal of one row the summary alone. A label line takes a row after all
/// of those, and only if more than one row is left (the page keeps its last row); otherwise it
/// is dropped.
pub fn arrange(tree: &Node, rows: u16, cols: u16) -> (Vec<(Line, u16)>, PageArea) {
    let standard = Node::terminal();
    let children = match tree {
        Node::Column(children) if children.iter().all(|c| matches!(c, Node::Leaf(_))) => children,
        _ => match &standard {
            Node::Column(children) => children,
            _ => unreachable!("the terminal's tree is a column"),
        },
    };
    let kinds: Vec<(Kind, u16)> = children
        .iter()
        .filter_map(|child| match child {
            Node::Leaf(component) => Some((
                component.kind(),
                match component {
                    Component::Label(label) => label.id,
                    _ => 0,
                },
            )),
            _ => None,
        })
        .collect();
    let mut left = rows;
    let mut gets = vec![0u16; kinds.len()];
    for (i, (kind, _)) in kinds.iter().enumerate() {
        if !matches!(kind, Kind::PageView | Kind::Label) && left > 0 {
            gets[i] = 1;
            left -= 1;
        }
    }
    for (i, (kind, _)) in kinds.iter().enumerate() {
        if *kind == Kind::Label && left > 1 {
            gets[i] = 1;
            left -= 1;
        }
    }
    let mut lines = Vec::new();
    let mut page = PageArea {
        row: 0,
        rows: 0,
        cols,
        cursor: None,
    };
    let mut row = 0;
    for (i, (kind, id)) in kinds.iter().enumerate() {
        if *kind == Kind::PageView {
            page.rows = left;
            page.row = if left > 0 { row } else { 0 };
            row += left;
        } else if gets[i] > 0 {
            let line = match kind {
                Kind::Summary => Line::Summary,
                Kind::CommandLine => Line::CommandLine,
                Kind::Label => Line::Label(*id),
                _ => continue,
            };
            lines.push((line, row));
            row += 1;
        }
    }
    (lines, page)
}

/// The rows left for the page, and the terminal cursor while the address is editing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageArea {
    /// First page row. `0` when [`Self::rows`] is 0.
    pub row: u16,
    /// How many rows the page gets.
    pub rows: u16,
    /// Columns in the page, the terminal's width.
    pub cols: u16,
    /// Where the terminal cursor sits while the address editor is open.
    pub cursor: Option<Cursor>,
}

/// A cursor cell, 0-based.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cursor {
    /// Column.
    pub column: u16,
    /// Row.
    pub row: u16,
}

/// A single-line editor. The cursor is always on a grapheme boundary.
///
/// [`Self::select_all`] marks the whole line. The next insert or delete
/// replaces it; a motion collapses the selection to one end and clears the mark.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineEditor {
    text: String,
    /// Byte index into [`Self::text`].
    cursor: usize,
    /// The whole line is selected.
    selected: bool,
}

impl Default for LineEditor {
    fn default() -> Self {
        Self::new()
    }
}

impl LineEditor {
    /// An empty line, cursor at the start.
    pub fn new() -> Self {
        Self {
            text: String::new(),
            cursor: 0,
            selected: false,
        }
    }

    /// `text` with the cursor at the end. Controls and bidi marks are removed.
    pub fn from_text(text: impl Into<String>) -> Self {
        let text = sanitize(&text.into());
        let cursor = text.len();
        Self {
            text,
            cursor,
            selected: false,
        }
    }

    /// `text` with the cursor at the end, kept as given.
    ///
    /// A field editor uses this so a value the snapshot already checked can be
    /// committed unchanged. [`Self::insert`] still strips controls from what is
    /// typed. The caller sanitizes what it draws.
    pub fn from_raw(text: impl Into<String>) -> Self {
        let text = text.into();
        let cursor = text.len();
        Self {
            text,
            cursor,
            selected: false,
        }
    }

    /// Select the whole line. The cursor sits at the end. An empty line stays unselected.
    pub fn select_all(&mut self) {
        self.selected = !self.text.is_empty();
        self.cursor = self.text.len();
    }

    /// Whether [`Self::select_all`] is in effect.
    pub fn selected(&self) -> bool {
        self.selected
    }

    /// The text. [`Self::from_text`] and [`Self::insert`] strip controls;
    /// [`Self::from_raw`] keeps what it was given.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The text before the cursor.
    pub fn before_cursor(&self) -> &str {
        &self.text[..self.cursor]
    }

    /// Whether the cursor is at the end of the line.
    pub fn at_end(&self) -> bool {
        self.cursor == self.text.len()
    }

    /// Display columns before the cursor.
    pub fn cursor_column(&self) -> usize {
        self.before_cursor().width()
    }

    /// Insert `text` at the cursor. Controls and bidi marks are removed.
    /// A selected line is replaced.
    pub fn insert(&mut self, text: &str) {
        if self.selected {
            self.text.clear();
            self.cursor = 0;
            self.selected = false;
        }
        let text = sanitize(text);
        self.text.insert_str(self.cursor, &text);
        self.cursor += text.len();
        self.settle();
    }

    /// Delete the grapheme before the cursor. A selected line is cleared.
    pub fn backspace(&mut self) {
        if self.take_selection() {
            return;
        }
        let previous = prev_boundary(&self.text, self.cursor);
        self.text.replace_range(previous..self.cursor, "");
        self.cursor = previous;
        self.settle();
    }

    /// Delete the grapheme after the cursor. A selected line is cleared.
    pub fn delete(&mut self) {
        if self.take_selection() {
            return;
        }
        let next = next_boundary(&self.text, self.cursor);
        self.text.replace_range(self.cursor..next, "");
        self.settle();
    }

    /// Move one grapheme left. A selection collapses to the start.
    pub fn left(&mut self) {
        if self.collapse(false) {
            return;
        }
        self.cursor = prev_boundary(&self.text, self.cursor);
    }

    /// Move one grapheme right. A selection collapses to the end.
    pub fn right(&mut self) {
        if self.collapse(true) {
            return;
        }
        self.cursor = next_boundary(&self.text, self.cursor);
    }

    /// Move to the start. A selection collapses there.
    pub fn home(&mut self) {
        if self.collapse(false) {
            return;
        }
        self.cursor = 0;
    }

    /// Move to the end. A selection collapses there.
    pub fn end(&mut self) {
        if self.collapse(true) {
            return;
        }
        self.cursor = self.text.len();
    }

    /// Move to the start of the previous word. A word is a run of non-whitespace graphemes.
    /// A selection collapses to the start.
    pub fn word_left(&mut self) {
        if self.collapse(false) {
            return;
        }
        let marks = boundaries(&self.text);
        let mut index = marks
            .iter()
            .position(|mark| *mark == self.cursor)
            .unwrap_or(0);
        if index == 0 {
            return;
        }
        index -= 1;
        while index > 0 && is_space(&self.text[marks[index]..marks[index + 1]]) {
            index -= 1;
        }
        while index > 0 && !is_space(&self.text[marks[index - 1]..marks[index]]) {
            index -= 1;
        }
        self.cursor = marks[index];
    }

    /// Move to the end of the next word. A selection collapses to the end.
    pub fn word_right(&mut self) {
        if self.collapse(true) {
            return;
        }
        let marks = boundaries(&self.text);
        let mut index = marks
            .iter()
            .position(|mark| *mark == self.cursor)
            .unwrap_or(0);
        let last = marks.len() - 1;
        while index < last && is_space(&self.text[marks[index]..marks[index + 1]]) {
            index += 1;
        }
        while index < last && !is_space(&self.text[marks[index]..marks[index + 1]]) {
            index += 1;
        }
        self.cursor = marks[index];
    }

    /// Delete from the cursor to the end of the next word (`forward`) or the start of the
    /// previous one, as [`Self::word_right`] and [`Self::word_left`] move. A selected line is
    /// cleared.
    pub fn delete_word(&mut self, forward: bool) {
        if self.take_selection() {
            return;
        }
        let from = self.cursor;
        if forward {
            self.word_right();
        } else {
            self.word_left();
        }
        let (start, end) = (from.min(self.cursor), from.max(self.cursor));
        self.text.replace_range(start..end, "");
        self.cursor = start;
        self.settle();
    }

    /// Insert `text` at the cursor, same as [`Self::insert`].
    pub fn paste(&mut self, text: &str) {
        self.insert(text);
    }

    /// Puts the cursor back on a cluster boundary of the whole line: an edit can join the text
    /// on either side of the cursor into one cluster (a mark typed before a letter, a letter
    /// deleted between two joiners). It moves on to the end of that cluster.
    fn settle(&mut self) {
        let end = self.text.len();
        self.cursor = self
            .text
            .grapheme_indices(true)
            .map(|(index, _)| index)
            .chain([end])
            .find(|&mark| mark >= self.cursor)
            .unwrap_or(end);
    }

    fn resanitize(&mut self) {
        let column = self.cursor_column();
        self.text = sanitize(&self.text);
        self.cursor = byte_at_column(&self.text, column);
        if self.text.is_empty() {
            self.selected = false;
        }
    }

    /// Clear a selected line. Returns whether there was a selection.
    fn take_selection(&mut self) -> bool {
        if !self.selected {
            return false;
        }
        self.text.clear();
        self.cursor = 0;
        self.selected = false;
        true
    }

    /// Collapse a selection to the start (`to_end` false) or the end. Returns whether it did.
    fn collapse(&mut self, to_end: bool) -> bool {
        if !self.selected {
            return false;
        }
        self.selected = false;
        self.cursor = if to_end { self.text.len() } else { 0 };
        true
    }
}

fn top_line(state: &ChromeState, cols: u16) -> String {
    let count = state.tabs.len();
    let shown = if count == 0 {
        0
    } else {
        (state.active + 1).min(count)
    };
    let tab = state.tabs.get(state.active);
    let title = tab
        .map(|tab| {
            let title = sanitize(&tab.title);
            if tab.loading {
                format!("{title}…")
            } else {
                title
            }
        })
        .unwrap_or_default();
    let url = tab.map(|tab| sanitize(&tab.url)).unwrap_or_default();
    let mut line = format!("[{shown}/{count}] {title} — {url}");
    if let Some(engine) = tab.and_then(|tab| tab.engine.as_deref()) {
        let engine = sanitize(engine);
        if !engine.is_empty() {
            line.push_str(" · ");
            line.push_str(&engine);
        }
    }
    let mode = sanitize(&state.mode_label);
    if !mode.is_empty() {
        line.push_str(" · ");
        line.push_str(&mode);
    }
    if let Some(keymap) = &state.keymap_indicator {
        let keymap = sanitize(keymap);
        if !keymap.is_empty() {
            line.push_str(" · ");
            line.push_str(&keymap);
        }
    }
    fit_cols(&line, cols)
}

/// The bottom line, with the find indicator right-aligned when it leaves the line at least
/// [`FIND_ROOM`] columns.
/// The bottom line, the cursor's column, and how many columns its left part (the editor, the
/// notice or the status) has.
fn bottom_line(state: &ChromeState, cols: u16) -> (String, Option<u16>, u16) {
    let error = state
        .error
        .as_deref()
        .filter(|_| state.address_editing.is_some());
    let find = error
        .or(state.find.as_deref())
        .map(sanitize)
        .filter(|find| !find.is_empty())
        .map(|find| fit_cols(&find, cols / 2));
    let left_cols = match &find {
        Some(find) => usize::from(cols).saturating_sub(find.width() + 1),
        None => usize::from(cols),
    };
    let (find, left_cols) = match find {
        Some(find) if left_cols >= FIND_ROOM => (Some(find), left_cols),
        _ => (None, usize::from(cols)),
    };
    let left_cols = u16::try_from(left_cols).unwrap_or(u16::MAX);
    let (left, cursor) = left_line(state, left_cols);
    match find {
        Some(find) => {
            let pad = usize::from(left_cols).saturating_sub(left.width());
            (
                format!("{left}{} {find}", " ".repeat(pad)),
                cursor,
                left_cols,
            )
        }
        None => (left, cursor, left_cols),
    }
}

/// The least columns the bottom line keeps for itself beside the find indicator.
const FIND_ROOM: usize = 12;

fn left_line(state: &ChromeState, cols: u16) -> (String, Option<u16>) {
    if let Some(editor) = &state.address_editing {
        let prompt = if state.finding { FIND_PROMPT } else { PROMPT };
        return editor_line(editor, prompt, cols);
    }
    if let Some(notice) = state.notice.as_deref().map(sanitize) {
        if !notice.is_empty() {
            return (fit_cols(&notice, cols), None);
        }
    }
    if let Some(status) = state.status.as_deref().map(sanitize) {
        if !status.is_empty() {
            return (fit_cols(&status, cols), None);
        }
    }
    (String::new(), None)
}

const PROMPT: &str = "→ ";
/// The find field's prompt.
const FIND_PROMPT: &str = "/";

pub(crate) fn editor_line(editor: &LineEditor, prompt: &str, cols: u16) -> (String, Option<u16>) {
    let cols = usize::from(cols);
    let prompt_width = prompt.width();
    if cols == 0 {
        return (String::new(), None);
    }
    if prompt_width >= cols {
        return (
            fit_cols(prompt, u16::try_from(cols).unwrap_or(u16::MAX)),
            Some(0),
        );
    }
    let room = cols - prompt_width;
    let cursor = editor.cursor_column();
    let start = cursor.saturating_add(1).saturating_sub(room).min(cursor);
    let (visible, _) = slice_columns(editor.text(), start, room);
    let cursor_col = prompt_width + cursor - start;
    let cursor_col = u16::try_from(cursor_col.min(cols.saturating_sub(1))).unwrap_or(u16::MAX);
    (format!("{prompt}{visible}"), Some(cursor_col))
}

fn put_fitted(grid: &mut Grid, row: u16, text: &str) {
    grid.put_text(
        0,
        row,
        text,
        Color::Default,
        Color::Default,
        Attrs::default(),
    );
}

/// A label's spans from column 0, each in its tone's foreground, cut at the row's width.
fn put_spans(grid: &mut Grid, row: u16, spans: &[Span], cols: u16) {
    let mut column = 0u16;
    for span in spans {
        let room = cols - column;
        if room == 0 {
            break;
        }
        let whole = span.text.width() <= usize::from(room);
        let text = fit_cols(&span.text, room);
        let fg = match span.tone {
            Tone::Text => Color::Default,
            Tone::Muted => Color::Indexed(7),
            Tone::Dim => GHOST,
            Tone::Accent => Color::Indexed(4),
            Tone::Error => Color::Indexed(1),
        };
        grid.put_text(column, row, &text, fg, Color::Default, Attrs::default());
        if !whole {
            break;
        }
        column += u16::try_from(text.width()).unwrap_or(room).min(room);
    }
}

pub(crate) fn fit_cols(text: &str, cols: u16) -> String {
    let cols = usize::from(cols);
    if text.width() <= cols {
        return text.to_string();
    }
    if cols == 0 {
        return String::new();
    }
    let budget = cols - 1;
    let (body, _) = slice_columns(text, 0, budget);
    format!("{body}…")
}

/// Graphemes whose display columns start at `start` and cover at most `room` columns.
fn slice_columns(text: &str, start: usize, room: usize) -> (String, usize) {
    let mut skipped = 0;
    let mut used = 0;
    let mut out = String::new();
    for cluster in text.graphemes(true) {
        let width = cluster.width();
        if skipped < start {
            skipped += width;
            continue;
        }
        if used + width > room {
            break;
        }
        out.push_str(cluster);
        used += width;
    }
    (out, used)
}

fn boundaries(text: &str) -> Vec<usize> {
    let mut marks: Vec<usize> = text
        .grapheme_indices(true)
        .map(|(index, _)| index)
        .collect();
    marks.push(text.len());
    marks
}

fn prev_boundary(text: &str, cursor: usize) -> usize {
    text[..cursor]
        .grapheme_indices(true)
        .next_back()
        .map(|(index, _)| index)
        .unwrap_or(0)
}

fn next_boundary(text: &str, cursor: usize) -> usize {
    match text[cursor..].graphemes(true).next() {
        Some(cluster) => cursor + cluster.len(),
        None => cursor,
    }
}

fn byte_at_column(text: &str, column: usize) -> usize {
    let mut used = 0;
    for (index, cluster) in text.grapheme_indices(true) {
        if used >= column {
            return index;
        }
        used += cluster.width();
    }
    text.len()
}

fn is_space(cluster: &str) -> bool {
    cluster.chars().all(char::is_whitespace)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hostile() -> ChromeState {
        ChromeState {
            tabs: vec![TabLine {
                title: "\u{1b}[31m\u{202e}漢字😀\u{7}".into(),
                url: "http://a.\u{1b}[0mco".into(),
                loading: true,
                engine: Some("ser\u{202e}vo".into()),
            }],
            active: 0,
            address_editing: None,
            address_ghost: None,
            finding: false,
            find: None,
            error: None,
            mode_label: MODE_GRAPHICS.into(),
            keymap_indicator: Some("NOR\u{1b}[0mMAL".into()),
            notice: None,
            status: Some("ok".into()),
            labels: Vec::new(),
        }
    }

    #[test]
    fn a_completion_shows_in_grey_after_the_editor_at_its_end_only() {
        let mut state = ChromeState {
            address_editing: Some(LineEditor::from_text("exa")),
            address_ghost: Some("mple.com/page".into()),
            ..ChromeState::default()
        };
        let mut grid = Grid::new(40, 5);
        let area = state.draw(&mut grid);
        assert_eq!(row_text(&grid, 4), "→ example.com/page");
        let cursor = area.cursor.expect("the editor's cursor");
        assert_eq!(cursor.column, 5, "the cursor stays after what was typed");
        let typed = grid.cell(4, 4).unwrap();
        let ghost = grid.cell(5, 4).unwrap();
        assert_eq!((typed.grapheme.as_str(), typed.fg), ("a", Color::Default));
        assert_eq!((ghost.grapheme.as_str(), ghost.fg), ("m", GHOST));
        // Cut to the line.
        let mut narrow = Grid::new(12, 5);
        state.draw(&mut narrow);
        assert_eq!(row_text(&narrow, 4), "→ example.c…");
        // Not with the cursor off the end, nothing selected aside, or in the find field.
        let mut editor = LineEditor::from_text("exa");
        editor.left();
        state.address_editing = Some(editor);
        let mut grid = Grid::new(40, 5);
        state.draw(&mut grid);
        assert_eq!(row_text(&grid, 4), "→ exa");
        state.address_editing = Some(LineEditor::from_text("exa"));
        state.finding = true;
        let mut grid = Grid::new(40, 5);
        state.draw(&mut grid);
        assert_eq!(row_text(&grid, 4), "/exa");
    }

    /// `[tui.layout]`: the summary at the bottom (above the command line) or hidden, at 1, 2
    /// and 24 rows; the standard tree as before at each.
    #[test]
    fn the_lines_go_where_the_tree_puts_them() {
        use sighurt_api::ui::Component;
        let leaf = |kind| Node::Leaf(Component::new(kind));
        let bottom = Node::Column(vec![
            leaf(Kind::PageView),
            leaf(Kind::Summary),
            leaf(Kind::CommandLine),
        ]);
        let hidden = Node::Column(vec![leaf(Kind::PageView), leaf(Kind::CommandLine)]);
        let state = ChromeState {
            status: Some("ok".into()),
            ..ChromeState::default()
        };
        let summary = "[0/0]  —";
        for (tree, rows, lines, page) in [
            (
                Node::terminal(),
                24,
                vec![(0, summary), (23, "ok")],
                (1, 22),
            ),
            (Node::terminal(), 2, vec![(0, summary), (1, "ok")], (0, 0)),
            (Node::terminal(), 1, vec![(0, summary)], (0, 0)),
            (bottom.clone(), 24, vec![(22, summary), (23, "ok")], (0, 22)),
            (bottom.clone(), 2, vec![(0, summary), (1, "ok")], (0, 0)),
            (bottom, 1, vec![(0, summary)], (0, 0)),
            (hidden.clone(), 24, vec![(23, "ok")], (0, 23)),
            (hidden.clone(), 2, vec![(1, "ok")], (0, 1)),
            (hidden, 1, vec![(0, "ok")], (0, 0)),
        ] {
            let mut grid = Grid::new(30, rows);
            let area = state.draw_tree(&mut grid, &tree);
            let what = format!("{tree:?} at {rows} rows");
            assert_eq!(
                (area.row, area.rows, area.cols),
                (page.0, page.1, 30),
                "{what}"
            );
            for (row, text) in lines {
                assert!(row_text(&grid, row).starts_with(text), "{what}: row {row}");
            }
            if page.1 > 0 {
                assert_eq!(row_text(&grid, page.0), "", "{what}: the page's first row");
            }
        }
    }

    /// Label lines at 1, 2, 3, 4 and 24 rows: a label takes its row after the other lines and
    /// only while more than that row is left, so the page keeps one.
    #[test]
    fn a_label_line_is_the_first_dropped_before_the_page() {
        use sighurt_api::ui::{Component, Label};
        let leaf = |kind| Node::Leaf(Component::new(kind));
        let label = || Node::Leaf(Component::Label(Label::new(7, "x".into())));
        let top = Node::Column(vec![
            label(),
            leaf(Kind::Summary),
            leaf(Kind::PageView),
            leaf(Kind::CommandLine),
        ]);
        let bottom = Node::Column(vec![
            leaf(Kind::Summary),
            leaf(Kind::PageView),
            label(),
            leaf(Kind::CommandLine),
        ]);
        let bare = Node::Column(vec![leaf(Kind::PageView), label(), leaf(Kind::CommandLine)]);
        let l = Line::Label(7);
        let (s, c) = (Line::Summary, Line::CommandLine);
        for (tree, rows, lines, page) in [
            (&top, 1, vec![(s, 0)], (0, 0)),
            (&top, 2, vec![(s, 0), (c, 1)], (0, 0)),
            (&top, 3, vec![(s, 0), (c, 2)], (1, 1)),
            (&top, 4, vec![(l, 0), (s, 1), (c, 3)], (2, 1)),
            (&top, 24, vec![(l, 0), (s, 1), (c, 23)], (2, 21)),
            (&bottom, 3, vec![(s, 0), (c, 2)], (1, 1)),
            (&bottom, 4, vec![(s, 0), (l, 2), (c, 3)], (1, 1)),
            (&bottom, 24, vec![(s, 0), (l, 22), (c, 23)], (1, 21)),
            (&bare, 1, vec![(c, 0)], (0, 0)),
            (&bare, 2, vec![(c, 1)], (0, 1)),
            (&bare, 3, vec![(l, 1), (c, 2)], (0, 1)),
            (&bare, 24, vec![(l, 22), (c, 23)], (0, 22)),
        ] {
            let (got, area) = arrange(tree, rows, 30);
            let what = format!("{tree:?} at {rows} rows");
            assert_eq!(got, lines, "{what}");
            assert_eq!((area.row, area.rows), page, "{what}");
        }
    }

    fn label_state(spans: Vec<Span>) -> ChromeState {
        ChromeState {
            labels: vec![(7, spans)],
            ..ChromeState::default()
        }
    }

    fn bottom_label() -> Node {
        use sighurt_api::ui::{Component, Label};
        Node::Column(vec![
            Node::Leaf(Component::new(Kind::PageView)),
            Node::Leaf(Component::Label(Label::new(7, "x".into()))),
            Node::Leaf(Component::new(Kind::CommandLine)),
        ])
    }

    /// A label's spans follow each other from column 0 in their tones' colours; with no spans
    /// the row is blank.
    #[test]
    fn a_label_draws_its_spans_in_their_tones() {
        let state = label_state(vec![
            Span::new("[1/1] ", Tone::Dim),
            Span::new("NORMAL", Tone::Accent),
            Span::new(" 100%", Tone::Muted),
            Span::new("!", Tone::Error),
            Span::new("?", Tone::Text),
        ]);
        let mut grid = Grid::new(30, 4);
        state.draw_tree(&mut grid, &bottom_label());
        assert_eq!(row_text(&grid, 2), "[1/1] NORMAL 100%!?");
        let fg = |col| grid.cell(col, 2).unwrap().fg;
        assert_eq!(
            [fg(0), fg(6), fg(12), fg(17), fg(18)],
            [
                Color::Indexed(8),
                Color::Indexed(4),
                Color::Indexed(7),
                Color::Indexed(1),
                Color::Default
            ]
        );
        let mut grid = Grid::new(30, 4);
        label_state(Vec::new()).draw_tree(&mut grid, &bottom_label());
        assert_eq!(row_text(&grid, 2), "");
    }

    /// A label is cut at the row's width by display width, with a `…`, never inside a wide
    /// character, and a later span is not drawn past the cut.
    #[test]
    fn a_label_is_cut_at_the_width() {
        let state = label_state(vec![
            Span::new("ab", Tone::Text),
            Span::new("日本語日本語", Tone::Accent),
            Span::new("zz", Tone::Error),
        ]);
        for (cols, text) in [(5, "ab日…"), (7, "ab日本…"), (30, "ab日本語日本語zz")] {
            let mut grid = Grid::new(cols, 4);
            state.draw_tree(&mut grid, &bottom_label());
            assert_eq!(row_text(&grid, 2), text, "at {cols} columns");
        }
    }

    /// A hostile label draws without escape or bidi characters.
    #[test]
    fn a_hostile_label_is_contained() {
        let mut state = label_state(vec![Span::new("\u{1b}[31mX\u{202e}", Tone::Text)]);
        state.contain();
        let mut grid = Grid::new(30, 4);
        state.draw_tree(&mut grid, &bottom_label());
        assert_safe(&grid);
        assert!(row_text(&grid, 2).contains('X'));
    }

    fn row_text(grid: &Grid, row: u16) -> String {
        let mut text = String::new();
        let mut col = 0;
        while col < grid.cols() {
            let cell = grid.cell(col, row).expect("cell");
            if cell.width == 0 {
                col += 1;
                continue;
            }
            text.push_str(&cell.grapheme);
            col += u16::from(cell.width.max(1));
        }
        text.trim_end().to_string()
    }

    fn assert_safe(grid: &Grid) {
        for row in 0..grid.rows() {
            let mut width = 0usize;
            for col in 0..grid.cols() {
                let cell = grid.cell(col, row).expect("cell");
                assert!(
                    !cell.grapheme.chars().any(|ch| {
                        ch == '\u{1b}' || ch == '\u{202e}' || ch == '\u{7}' || ch.is_control()
                    }),
                    "hostile cell {:?} at {col},{row}",
                    cell.grapheme
                );
                if cell.width > 0 {
                    width += usize::from(cell.width);
                }
            }
            assert!(width <= usize::from(grid.cols()));
        }
    }

    #[test]
    fn layout_at_20_80_and_200_keeps_hostile_text_in_the_cells() {
        let state = hostile();
        for cols in [20u16, 80, 200] {
            let mut grid = Grid::new(cols, 24);
            let page = state.draw(&mut grid);
            assert_eq!(page.row, 1);
            assert_eq!(page.rows, 22);
            assert_eq!(page.cols, cols);
            assert!(page.cursor.is_none());
            assert_safe(&grid);
            let top = row_text(&grid, 0);
            assert!(top.starts_with("[1/1]"), "{top}");
            assert!(top.contains("漢字"), "{cols} {top}");
            assert!(top.contains('😀'), "{cols} {top}");
            assert!(top.contains('…'), "{cols} {top}");
            if cols >= 80 {
                assert!(top.contains("GFX"), "{top}");
                assert!(top.contains("servo"), "{top}");
                assert!(top.contains("NORMAL"), "{top}");
                assert!(top.contains("http://a.co"), "{top}");
            } else {
                assert!(top.ends_with('…'), "{top}");
            }
            assert_eq!(row_text(&grid, 23), "ok");
            assert!(top.width() <= usize::from(cols), "{cols} {top}");
        }
    }

    #[test]
    fn a_long_title_is_cut_and_a_short_terminal_has_no_page() {
        let mut state = hostile();
        state.tabs[0].title = format!("{}{}", state.tabs[0].title, "A".repeat(400));
        state.notice = Some("\u{1b}[2Jnotice".into());
        let mut wide = Grid::new(80, 6);
        state.draw(&mut wide);
        let top = row_text(&wide, 0);
        assert!(top.width() <= 80, "{top}");
        assert!(top.ends_with('…'), "{top}");
        assert_safe(&wide);
        assert_eq!(row_text(&wide, 5), "notice");

        let mut flat = Grid::new(40, 2);
        let page = state.draw(&mut flat);
        assert_eq!(page.rows, 0);
        assert_eq!(page.row, 0);
        let mut one = Grid::new(20, 1);
        let page = state.draw(&mut one);
        assert_eq!(page.rows, 0);
    }

    #[test]
    fn the_editor_is_grapheme_aware_and_places_the_cursor() {
        let mut editor = LineEditor::new();
        editor.insert("ab😀c");
        assert_eq!(editor.text(), "ab😀c");
        editor.left();
        editor.backspace();
        assert_eq!(editor.text(), "abc");
        editor.home();
        editor.delete();
        assert_eq!(editor.text(), "bc");
        editor.insert("one two ");
        editor.word_left();
        editor.insert("X");
        assert_eq!(editor.text(), "one Xtwo bc");
        editor.end();
        editor.word_left();
        editor.word_left();
        assert_eq!(&editor.text()[..editor.cursor_column()], "one ");
        editor.paste("\u{1b}[31m\tZ");
        assert!(!editor.text().contains('\u{1b}'));
        assert!(!editor.text().chars().any(|ch| ch.is_control()));
        assert!(editor.text().contains('Z'));

        editor.home();
        editor.insert("h");
        // "hone Xtwo bc" after the paste landed at the word boundary. The
        // cursor column is what the chrome places, so rebuild a known line.
        let editor = LineEditor::from_text("hi");
        assert_eq!(editor.cursor_column(), 2);
        let mut state = ChromeState {
            address_editing: Some(editor),
            notice: Some("hidden while editing".into()),
            status: Some("also hidden".into()),
            ..ChromeState::default()
        };
        let mut grid = Grid::new(40, 4);
        let page = state.draw(&mut grid);
        let bottom = row_text(&grid, 3);
        assert!(bottom.starts_with("→ hi"), "{bottom}");
        assert_eq!(page.cursor, Some(Cursor { column: 4, row: 3 }));
        state.address_editing.as_mut().unwrap().left();
        let page = state.draw(&mut grid);
        assert_eq!(page.cursor, Some(Cursor { column: 3, row: 3 }));
    }

    #[test]
    fn a_commands_error_sits_at_the_right_of_the_open_editor_only() {
        let mut state = ChromeState {
            address_editing: Some(LineEditor::from_text(":hlep")),
            find: Some("3 of 12".into()),
            error: Some(":hlep: unknown \u{1b}[2Jcommand".into()),
            ..ChromeState::default()
        };
        state.contain();
        let mut grid = Grid::new(60, 4);
        let page = state.draw(&mut grid);
        let bottom = row_text(&grid, 3);
        assert!(bottom.starts_with("→ :hlep "), "{bottom}");
        assert!(bottom.ends_with(" :hlep: unknown command"), "{bottom}");
        assert_eq!(page.cursor, Some(Cursor { column: 7, row: 3 }));
        assert_safe(&grid);
        // Closed: what the search found again.
        state.address_editing = None;
        state.draw(&mut grid);
        assert!(row_text(&grid, 3).ends_with(" 3 of 12"));
    }

    #[test]
    fn the_find_field_has_a_slash_and_the_result_sits_at_the_right() {
        let mut state = ChromeState {
            address_editing: Some(LineEditor::from_text("needle")),
            finding: true,
            find: Some("3 of 12".into()),
            ..ChromeState::default()
        };
        let mut grid = Grid::new(40, 4);
        let page = state.draw(&mut grid);
        let bottom = row_text(&grid, 3);
        assert!(bottom.starts_with("/needle "), "{bottom}");
        assert!(bottom.ends_with(" 3 of 12"), "{bottom}");
        assert_eq!(bottom.width(), 40);
        assert_eq!(page.cursor, Some(Cursor { column: 7, row: 3 }));
        // Closed, beside the status; hostile text stays out.
        state.address_editing = None;
        state.finding = false;
        state.status = Some("https://a.test/".into());
        state.find = Some("/ne\u{1b}[2Jedle 3 of 12".into());
        state.contain();
        state.draw(&mut grid);
        let bottom = row_text(&grid, 3);
        assert!(bottom.starts_with("https://a.test/"), "{bottom}");
        assert!(bottom.ends_with(" /needle 3 of 12"), "{bottom}");
        assert_safe(&grid);
        // Too narrow for both: the line keeps its own text.
        let mut narrow = Grid::new(20, 4);
        state.find = Some("not supported by servo".into());
        state.draw(&mut narrow);
        assert_eq!(row_text(&narrow, 3), "https://a.test/");
        // No search: the line is as it always was.
        state.find = None;
        state.draw(&mut grid);
        assert_eq!(row_text(&grid, 3), "https://a.test/");
    }

    #[test]
    fn select_all_is_replaced_by_the_next_insert_and_collapsed_by_motion() {
        let mut editor = LineEditor::from_text("demo:pattern");
        editor.select_all();
        assert!(editor.selected());
        editor.insert("demo:resize");
        assert_eq!(editor.text(), "demo:resize");
        assert!(!editor.selected());

        editor.select_all();
        editor.backspace();
        assert_eq!(editor.text(), "");
        assert!(!editor.selected());

        editor.insert("ab");
        editor.select_all();
        editor.left();
        assert_eq!(editor.cursor_column(), 0);
        assert!(!editor.selected());
        editor.select_all();
        editor.right();
        assert_eq!(editor.cursor_column(), editor.text().len());
    }

    #[test]
    fn delete_word_removes_what_word_motion_crosses() {
        let mut editor = LineEditor::from_text("open  demo://resize now");
        editor.delete_word(false);
        assert_eq!(editor.text(), "open  demo://resize ");
        editor.home();
        editor.delete_word(true);
        assert_eq!(editor.text(), "  demo://resize ");
        assert_eq!(editor.cursor_column(), 0);
        editor.select_all();
        editor.delete_word(true);
        assert_eq!(editor.text(), "");
    }

    #[test]
    fn from_raw_keeps_what_from_text_strips() {
        let raw = LineEditor::from_raw("  two  spaces\n\t");
        assert_eq!(raw.text(), "  two  spaces\n\t");
        assert_eq!(raw.before_cursor(), raw.text());
        let clean = LineEditor::from_text("  two  spaces\n\t");
        assert_eq!(clean.text(), "  two  spaces");
        assert!(!clean.text().chars().any(|ch| ch.is_control()));
    }
}
