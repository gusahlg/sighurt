//! Link hints in the terminal (`page.hint`, docs/rewrite/hints-2026-11-29.md §4): what text mode
//! reports as hint targets, and the label badges drawn over the page rows.
//!
//! Owns: listing the links and controls a laid-out text page shows now as `HintTarget`s
//! ([`text_targets`]), the mapping from an engine's logical-pixel rectangle to the cell under its
//! top-left corner ([`cell_of`]), the badges (a label's text at a cell, its typed part marked)
//! and painting them into the [`Grid`] ([`draw`]). Must not own: which labels exist or which
//! match what is typed (the core: this only draws `Hints::matching`), when hint mode begins or
//! ends, the encoders, or the terminal.
//!
//! The units of a target's rectangle depend on who answered (`HintSource`). Text mode answers
//! itself, in cells of the page area: `x` the column, `y` the row from the page area's first
//! row, `width` the link's cells on that line, `height` 1. An engine answers in logical pixels
//! of the page target, which the terminal maps to cells through the page target's size and the
//! page area's cell count: cell = pixel * cells / pixels, cut to the area.
//!
//! A badge is the label's own text (as typed: lower case) written over the cells at the
//! target's top-left cell, black on yellow, the typed prefix dimmed. In text mode it covers the
//! first cells of the link itself, so the layout never moves; in graphics mode it covers the
//! cells of the picture there. A badge that would pass the right edge is moved left to fit.
//! Badges are written into the cell grid like any text, so the grid's diff writes only what
//! changed and, when hint mode ends, writes spaces over them.

use sighurt_api::geometry::SurfaceRect;
use sighurt_api::hints::{HintKind, HintTarget, HintTargets, MAX_HINT_TARGETS};
use sighurt_api::semantic::MAX_STRING_BYTES;
use unicode_width::UnicodeWidthStr;

use crate::grid::{Attrs, Color, Grid};
use crate::textmode::{ItemKind, TextDocument};

/// The label's cells: black on yellow.
const FG: Color = Color::Indexed(16);
/// The typed part of a label: a brown that still reads on the yellow, so it looks used up.
const FG_TYPED: Color = Color::Indexed(94);
const BG: Color = Color::Indexed(226);

/// One label to draw: its text at a cell of the page area.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Badge {
    /// Column from the page area's left edge.
    pub col: u16,
    /// Row from the page area's first row.
    pub row: u16,
    /// The label.
    pub text: String,
    /// How many of its leading characters the user typed already.
    pub typed: usize,
}

/// The cell of a page area of `cells` (columns, rows) under the point (`x`, `y`) of a page
/// target of `pixels` (width, height), logical pixels. A point outside is cut to the nearest
/// cell. An area or target with no size has only cell (0, 0).
pub fn cell_of(x: i32, y: i32, pixels: (u32, u32), cells: (u16, u16)) -> (u16, u16) {
    let axis = |at: i32, pixels: u32, cells: u16| -> u16 {
        if pixels == 0 || cells == 0 {
            return 0;
        }
        let at = i64::from(at).clamp(0, i64::from(pixels) - 1);
        let cell = at * i64::from(cells) / i64::from(pixels);
        u16::try_from(cell).unwrap_or(cells - 1).min(cells - 1)
    };
    (axis(x, pixels.0, cells.0), axis(y, pixels.1, cells.1))
}

/// The badges for `labels` (each its text and rectangle) with `typed` characters typed, for an
/// area of `cells`. `pixels` is `Some` for an engine's rectangles (logical pixels of a page
/// target of that size) and `None` for rectangles already in cells (text mode's). Targets with
/// no room (a row past the area) are left out.
pub fn badges<'a>(
    labels: impl Iterator<Item = (&'a str, SurfaceRect)>,
    typed: usize,
    pixels: Option<(u32, u32)>,
    cells: (u16, u16),
) -> Vec<Badge> {
    let (cols, rows) = cells;
    let mut out = Vec::new();
    for (text, rect) in labels {
        let (col, row) = match pixels {
            Some(pixels) => cell_of(rect.x, rect.y, pixels, cells),
            None => (
                u16::try_from(rect.x.max(0)).unwrap_or(u16::MAX),
                u16::try_from(rect.y.max(0)).unwrap_or(u16::MAX),
            ),
        };
        let width = u16::try_from(text.width()).unwrap_or(u16::MAX);
        if row >= rows || width == 0 || width > cols {
            continue;
        }
        out.push(Badge {
            col: col.min(cols - width),
            row,
            text: text.to_owned(),
            typed,
        });
    }
    out
}

/// Writes `badges` into `grid`, the page area's first cell at (`col`, `row`).
pub fn draw(grid: &mut Grid, badges: &[Badge], col: u16, row: u16) {
    for badge in badges {
        let mut at = col.saturating_add(badge.col);
        let row = row.saturating_add(badge.row);
        for (index, ch) in badge.text.chars().enumerate() {
            let typed = index < badge.typed;
            let attrs = Attrs {
                bold: !typed,
                ..Attrs::default()
            };
            let fg = if typed { FG_TYPED } else { FG };
            let mut buf = [0u8; 4];
            at += grid.put_cluster(at, row, ch.encode_utf8(&mut buf), fg, BG, attrs);
        }
    }
}

/// The links and controls the text page shows now, in document order, for a page area of `rows`
/// rows with its first line `scroll`: each at its first visible cell. At most
/// [`MAX_HINT_TARGETS`]; the rest only set `truncated`. Disabled controls are left out; an
/// address over its bound is left out whole, the target stays.
pub fn text_targets(doc: &TextDocument, scroll: usize, cols: u16, rows: u16) -> HintTargets {
    let mut out = HintTargets::default();
    for item in &doc.items {
        if item.disabled {
            continue;
        }
        let visible = item.ranges.iter().find(|range| {
            range.line >= scroll
                && range.line - scroll < usize::from(rows)
                && range.start < cols
                && range.end > range.start
        });
        let Some(range) = visible else {
            continue;
        };
        if out.targets.len() == MAX_HINT_TARGETS {
            out.truncated = true;
            break;
        }
        let kind = match item.kind {
            ItemKind::Link => HintKind::Link,
            ItemKind::Button => HintKind::Button,
            ItemKind::TextField | ItemKind::TextArea => HintKind::Field,
            ItemKind::Checkbox | ItemKind::Radio | ItemKind::Select => HintKind::Other,
        };
        let href = match kind {
            HintKind::Link => item
                .href
                .clone()
                .filter(|href| href.len() <= MAX_STRING_BYTES),
            _ => None,
        };
        out.targets.push(HintTarget {
            node: item.node,
            rect: SurfaceRect {
                x: i32::from(range.start),
                y: i32::try_from(range.line - scroll).unwrap_or(0),
                width: u32::from(range.end.min(cols) - range.start),
                height: 1,
            },
            kind,
            href,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use sighurt_api::semantic::NodeId;

    use super::*;
    use crate::textmode::{CellRange, Item, Joined, Span, Style, TextLine};

    fn item(node: u64, kind: ItemKind, ranges: Vec<CellRange>, href: Option<&str>) -> Item {
        Item {
            node: NodeId(node),
            kind,
            ranges,
            href: href.map(str::to_owned),
            value: String::new(),
            options: Vec::new(),
            selected: None,
            disabled: false,
            password: false,
            number: None,
        }
    }

    fn range(line: usize, start: u16, end: u16) -> CellRange {
        CellRange { line, start, end }
    }

    fn doc(lines: usize, items: Vec<Item>) -> TextDocument {
        TextDocument {
            document: sighurt_api::ids::DocumentGeneration::next(),
            width: 40,
            lines: (0..lines)
                .map(|_| TextLine {
                    spans: vec![Span {
                        text: String::new(),
                        style: Style::default(),
                        item: None,
                    }],
                    node: None,
                    joined: Joined::No,
                    prefixed: false,
                })
                .collect(),
            items,
            truncated: false,
        }
    }

    #[test]
    fn text_targets_are_the_visible_items_in_order_with_their_cells() {
        let mut disabled = item(5, ItemKind::Button, vec![range(1, 0, 4)], None);
        disabled.disabled = true;
        let doc = doc(
            20,
            vec![
                item(1, ItemKind::Link, vec![range(0, 2, 8)], Some("https://a/")),
                item(
                    2,
                    ItemKind::Link,
                    vec![range(1, 30, 40), range(2, 4, 9)],
                    None,
                ),
                disabled,
                item(3, ItemKind::TextField, vec![range(3, 0, 12)], None),
                item(4, ItemKind::Select, vec![range(4, 1, 5)], None),
                item(6, ItemKind::Checkbox, vec![range(9, 0, 3)], None),
                item(7, ItemKind::Button, vec![range(12, 0, 3)], None),
            ],
        );
        // Rows 1 to 8 of the document are shown: item 1 (line 0) is above, items 6 and 7 below.
        let found = text_targets(&doc, 1, 20, 8);
        let nodes: Vec<u64> = found.targets.iter().map(|t| t.node.0).collect();
        assert_eq!(nodes, vec![2, 3, 4]);
        assert!(!found.truncated);
        let [link, field, other] = &found.targets[..] else {
            panic!("three targets");
        };
        // Item 2's first range starts at column 30, past a 20-column area: its second shows.
        assert_eq!(
            (link.rect.x, link.rect.y, link.rect.width, link.rect.height),
            (4, 1, 5, 1)
        );
        assert_eq!(link.kind, HintKind::Link);
        assert_eq!(link.href, None);
        assert_eq!((field.rect.x, field.rect.y, field.rect.width), (0, 2, 12));
        assert_eq!(field.kind, HintKind::Field);
        assert_eq!((other.kind, other.rect.y), (HintKind::Other, 3));
        // From the top, item 1 carries its address.
        let top = text_targets(&doc, 0, 40, 8);
        assert_eq!(top.targets[0].href.as_deref(), Some("https://a/"));
        assert_eq!(top.targets[0].kind, HintKind::Link);
        // A range cut by the area's width is cut in the target.
        let narrow = text_targets(&doc, 0, 6, 8);
        assert_eq!(narrow.targets[0].rect.width, 6 - 2);
    }

    #[test]
    fn text_targets_stop_at_the_cap() {
        let items = (0..MAX_HINT_TARGETS as u64 + 5)
            .map(|n| item(n, ItemKind::Link, vec![range(0, 0, 1)], None))
            .collect();
        let found = text_targets(&doc(1, items), 0, 10, 5);
        assert_eq!(found.targets.len(), MAX_HINT_TARGETS);
        assert!(found.truncated);
        assert_eq!(found.check(), Ok(()));
    }

    #[test]
    fn pixels_map_to_the_cell_under_them() {
        // An 800 by 480 page target over 80 by 24 cells: 10 by 20 pixels a cell.
        assert_eq!(cell_of(0, 0, (800, 480), (80, 24)), (0, 0));
        assert_eq!(cell_of(9, 19, (800, 480), (80, 24)), (0, 0));
        assert_eq!(cell_of(10, 20, (800, 480), (80, 24)), (1, 1));
        assert_eq!(cell_of(799, 479, (800, 480), (80, 24)), (79, 23));
        // Outside the target, and a target with no size, are cut.
        assert_eq!(cell_of(-5, 900, (800, 480), (80, 24)), (0, 23));
        assert_eq!(cell_of(4000, 0, (800, 480), (80, 24)), (79, 0));
        assert_eq!(cell_of(3, 3, (0, 0), (80, 24)), (0, 0));
        assert_eq!(cell_of(3, 3, (800, 480), (0, 0)), (0, 0));
    }

    #[test]
    fn badges_sit_at_the_top_left_cell_and_stay_in_the_area() {
        let rect = |x, y| SurfaceRect {
            x,
            y,
            width: 50,
            height: 10,
        };
        let labels = [
            ("a", rect(100, 40)),
            ("sd", rect(795, 0)),
            ("f", rect(0, 5000)),
        ];
        let found = badges(
            labels.iter().map(|(t, r)| (*t, *r)),
            1,
            Some((800, 480)),
            (80, 24),
        );
        // The third label's cut row is the last row, still inside.
        assert_eq!(found.len(), 3);
        assert_eq!((found[0].col, found[0].row, found[0].typed), (10, 2, 1));
        // "sd" would pass the right edge: moved left to fit.
        assert_eq!((found[1].col, found[1].row), (78, 0));
        assert_eq!(found[2].row, 23);
        // Cell units are taken as they are; a row past the area is dropped.
        let cells = [("a", rect(3, 2)), ("s", rect(3, 30))];
        let found = badges(cells.iter().map(|(t, r)| (*t, *r)), 0, None, (80, 24));
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].col, found[0].row), (3, 2));
    }

    #[test]
    fn badges_are_drawn_black_on_yellow_with_the_typed_part_dimmed() {
        let mut grid = Grid::new(10, 4);
        let badge = Badge {
            col: 2,
            row: 1,
            text: "as".into(),
            typed: 1,
        };
        draw(&mut grid, &[badge], 1, 1);
        let diff = String::from_utf8(grid.diff()).expect("utf8");
        // Written at column 4 (1 + 2), row 3 (1 + 1), 1-based.
        assert!(diff.contains("\x1b[3;4H"), "{diff:?}");
        assert!(diff.contains("48;5;226"), "{diff:?}");
        assert!(diff.contains("38;5;94"), "{diff:?}");
        assert!(diff.contains("38;5;16"), "{diff:?}");
        assert!(diff.contains('a') && diff.contains('s'), "{diff:?}");
    }
}
