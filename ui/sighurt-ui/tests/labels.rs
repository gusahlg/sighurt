//! Labels in the standard chrome: their surfaces and layout (the drop order in a short window,
//! stacking layers), what is listed, what a snapshot damages, and that a click on a label does
//! nothing.

mod common;

use common::*;
use sighurt_api::geometry::{LogicalSize, SurfacePoint};
use sighurt_api::input::{ButtonState, Modifiers, PointerButton, PointerEvent};
use sighurt_api::keymap::Frontend;
use sighurt_api::ui::{Anchor, Component, Density, Kind, Label, Node, Show, Side, Span, Tone};
use sighurt_ui::extension::{Chrome, ChromeAction, ChromeEvent};
use sighurt_ui::layout::{Layout, Sizing, LABEL_SURFACES};
use sighurt_ui::standard::Standard;
use sighurt_ui::{Arrangement, Colors, Snapshot};

fn label(id: u16) -> Component {
    Component::Label(Label::new(id, "".into()))
}

fn arrangement(change: impl FnOnce(&mut Node)) -> Arrangement {
    let mut tree = Node::standard();
    change(&mut tree);
    assert_eq!(tree.check(Frontend::Gui), Vec::<String>::new());
    Arrangement {
        tree,
        density: Density::Normal,
        font_size: 14,
    }
}

fn laid_out(arrangement: &Arrangement, width: u32, height: u32) -> Layout {
    Layout::from_tree(
        LogicalSize { width, height },
        &[],
        &arrangement.tree,
        Sizing::default(),
        0,
    )
}

fn names(layout: &Layout) -> Vec<&'static str> {
    layout.surfaces.iter().map(|s| s.name).collect()
}

fn says(id: u16, text: &str) -> (u16, Vec<Span>) {
    (id, vec![Span::new(text, Tone::Text)])
}

/// Three labels (a top line, a bottom line and a layer) get `label-1` to `label-3` in tree
/// order, and the tree's surface count is what the layout makes.
#[test]
fn surfaces_are_named_in_tree_order() {
    let arranged = arrangement(|t| {
        t.place(label(1), Side::Top);
        t.place(label(2), Side::Bottom);
        t.overlay(label(3), Anchor::TopRight, Show::WhenNeeded);
    });
    let layout = laid_out(&arranged, 800, 600);
    let found: Vec<_> = layout
        .surfaces
        .iter()
        .filter_map(|s| s.label.map(|id| (id, s.name)))
        .collect();
    assert_eq!(found.len(), 3, "{:?}", names(&layout));
    // Tree order is the tree's own: a layer follows the node it lies over, so the bottom line
    // (after that node) comes after the top-right layer.
    let order: Vec<u16> = arranged
        .tree
        .components()
        .iter()
        .filter_map(|(component, _)| match component {
            Component::Label(label) => Some(label.id),
            _ => None,
        })
        .collect();
    for (id, name) in order.iter().zip(LABEL_SURFACES) {
        assert_eq!(layout.label_surface(*id), Some(name), "{order:?}");
        assert!(found.contains(&(*id, name)), "{found:?}");
    }
    assert_eq!(layout.labels.len(), 3);
    assert_eq!(arranged.tree.chrome_surfaces(), layout.surfaces.len());
    for name in names(&layout) {
        assert!(["chrome", "tabs", "status", "label-1", "label-2", "label-3"].contains(&name));
    }
    assert_eq!(LABEL_SURFACES, ["label-1", "label-2", "label-3"]);

    // Sides, tabs on the left, and labels together keep the count too.
    for tabs in [Side::Top, Side::Left, Side::Right, Side::Bottom] {
        let arranged = arrangement(|t| {
            t.position(Kind::TabBar, tabs);
            t.place(label(1), Side::Top);
            t.place(label(2), Side::Bottom);
        });
        let layout = laid_out(&arranged, 800, 600);
        assert_eq!(
            arranged.tree.chrome_surfaces(),
            layout.surfaces.len(),
            "{tabs:?}"
        );
    }
}

/// A label line is 20 px, above the tabs when Top and above the status strip when Bottom, and
/// the page loses exactly its heights.
#[test]
fn lines_take_their_height() {
    let arranged = arrangement(|t| {
        t.place(label(1), Side::Top);
        t.place(label(2), Side::Bottom);
    });
    let layout = laid_out(&arranged, 800, 600);
    let [top, bottom] = [layout.labels[0], layout.labels[1]];
    assert_eq!((top.id, top.rect.y, top.rect.height), (1, 0, 20));
    assert_eq!((bottom.id, bottom.rect.height), (2, 20));
    assert_eq!(bottom.rect.y, 600 - 20 - 20, "above the status strip");
    assert_eq!(layout.status.y, 600 - 20);
    assert_eq!(layout.page.y, 20 + 40 + 44);
    assert_eq!(layout.page.height, 600 - 20 - 20 - 20 - 84);
    assert_eq!(layout.tab_strip.y, 20, "the tabs are below the top label");
}

/// The order of sacrifice: the label goes before the status strip, which goes before the page's
/// last pixel.
#[test]
fn a_label_is_dropped_first() {
    let arranged = arrangement(|t| t.place(label(1), Side::Bottom));
    let chrome = 40 + 44;
    // Room for the label's and the strip's 20 px and one pixel of page: both stay.
    let full = laid_out(&arranged, 800, chrome + 41);
    assert_eq!(
        (
            full.status.height,
            full.labels[0].rect.height,
            full.page.height
        ),
        (20, 20, 1)
    );
    // One pixel less and the label (last in order) goes; the strip stays.
    let one = laid_out(&arranged, 800, chrome + 40);
    assert_eq!((one.labels[0].rect.height, one.status.height), (0, 20));
    assert_eq!(one.page.height, 20);
    // Exactly the strip's height and the page's last pixel: the strip needs more than its own.
    let two = laid_out(&arranged, 800, chrome + 20);
    assert_eq!((two.labels[0].rect.height, two.status.height), (0, 0));
    assert_eq!(two.page.height, 20);
    // The label never takes the page's last room, whatever the height.
    for height in 0..200 {
        let layout = laid_out(&arranged, 800, height);
        let label = layout.labels[0].rect;
        if label.height > 0 {
            assert!(layout.page.height > 0, "{height}");
        }
        assert!(label.y as u32 + label.height <= height, "{height}");
    }
}

/// A fixed size is used; layers at one anchor stack inward and are as wide as the status
/// overlay.
#[test]
fn fixed_lines_and_stacked_layers() {
    let arranged = arrangement(|t| {
        let mut fixed = Label::new(1, "".into());
        fixed.size = sighurt_api::ui::Size::Fixed(30);
        t.place(Component::Label(fixed), Side::Bottom);
    });
    let layout = laid_out(&arranged, 800, 600);
    assert_eq!(layout.labels[0].rect.height, 30);

    let arranged = arrangement(|t| {
        t.overlay(
            Component::new(Kind::StatusBar),
            Anchor::BottomLeft,
            Show::WhenNeeded,
        );
        t.overlay(label(1), Anchor::BottomLeft, Show::WhenNeeded);
    });
    let layout = laid_out(&arranged, 800, 600);
    let (status, stacked) = (layout.status, layout.labels[0].rect);
    assert_eq!(
        stacked.y + stacked.height as i32,
        status.y,
        "above the status"
    );
    assert_eq!((stacked.x, stacked.width), (status.x, status.width));
    assert_eq!(
        layout.labels[0].layer,
        Some((Anchor::BottomLeft, Show::WhenNeeded))
    );

    let arranged = arrangement(|t| {
        t.overlay(label(1), Anchor::TopRight, Show::Always);
        t.overlay(label(2), Anchor::TopRight, Show::Always);
    });
    let layout = laid_out(&arranged, 800, 600);
    let (first, second) = (layout.labels[0].rect, layout.labels[1].rect);
    assert_eq!(
        (first.y, first.x + first.width as i32),
        (layout.page.y, 800)
    );
    assert_eq!(second.y, first.y + 20, "the second sits a strip further in");
}

fn standard(arranged: Arrangement, snapshot: Snapshot) -> Standard {
    let mut chrome = Standard::new(fonts());
    let mut theme = sighurt_ui::extension::Theme::default();
    theme.interface.window = arranged.tree;
    theme.colors = Colors::default();
    chrome.handle(ChromeEvent::Configure {
        theme,
        settings: sighurt_api::settings::Table::new(),
    });
    chrome.handle(ChromeEvent::Resize(LogicalSize {
        width: 800,
        height: 600,
    }));
    chrome.handle(ChromeEvent::Snapshot(snapshot));
    chrome
}

fn repaints(actions: &[ChromeAction]) -> Vec<&'static str> {
    actions
        .iter()
        .filter_map(|a| match a {
            ChromeAction::Repaint(name) => Some(*name),
            _ => None,
        })
        .collect()
}

/// A snapshot that changes only a label's spans repaints only its surface; an identical one
/// repaints nothing; a changed status changes no label surface.
#[test]
fn only_the_changed_label_repaints() {
    let arranged = arrangement(|t| {
        t.place(label(1), Side::Bottom);
        t.place(label(2), Side::Top);
    });
    let base = Snapshot {
        labels: vec![says(1, "one"), says(2, "two")],
        ..three_tabs()
    };
    let mut chrome = standard(arranged, base.clone());

    let same = chrome.handle(ChromeEvent::Snapshot(base.clone()));
    assert_eq!(repaints(&same), Vec::<&str>::new());

    let mut changed = base.clone();
    changed.labels[0] = says(1, "uno");
    let actions = chrome.handle(ChromeEvent::Snapshot(changed.clone()));
    let layout = chrome.layout();
    assert!(layout.surfaces.iter().any(|s| s.name == "label-1"));
    let first = repaints(&actions);
    // Label 2 is first in tree order, so label 1 (the bottom line) is "label-2".
    assert_eq!(first, vec!["label-2"]);

    let mut status = changed.clone();
    status.status = Some("https://elsewhere.test/".into());
    let actions = chrome.handle(ChromeEvent::Snapshot(status.clone()));
    assert_eq!(repaints(&actions), vec!["status"]);

    // A label that becomes empty or disappears repaints its surface.
    let mut gone = status;
    gone.labels.remove(1);
    let actions = chrome.handle(ChromeEvent::Snapshot(gone));
    assert_eq!(repaints(&actions), vec!["label-1"]);
}

/// A layer shown when needed is listed only while its label says something, without pointer
/// input; a line is always listed.
#[test]
fn listing() {
    let arranged = arrangement(|t| {
        t.place(label(1), Side::Bottom);
        t.overlay(label(2), Anchor::TopRight, Show::WhenNeeded);
    });
    let silent = Snapshot {
        labels: vec![(1, Vec::new()), (2, Vec::new())],
        ..three_tabs()
    };
    let chrome_tree = arranged.tree.clone();
    let mut chrome = standard(arranged, silent.clone());
    let listed = |chrome: &Standard| -> Vec<&'static str> {
        chrome.layout().surfaces.iter().map(|s| s.name).collect()
    };
    let name_of = |id: u16| {
        let tree = &chrome_tree;
        Layout::from_tree(
            LogicalSize {
                width: 800,
                height: 600,
            },
            &[],
            tree,
            Sizing::default(),
            0,
        )
        .label_surface(id)
        .unwrap()
    };
    let (line, layer) = (name_of(1), name_of(2));
    assert!(listed(&chrome).contains(&line), "the line");
    assert!(!listed(&chrome).contains(&layer), "the silent layer");

    let loud = Snapshot {
        labels: vec![(1, Vec::new()), says(2, "typing goes to the page")],
        ..three_tabs()
    };
    let actions = chrome.handle(ChromeEvent::Snapshot(loud));
    assert!(listed(&chrome).contains(&layer));
    assert!(repaints(&actions).contains(&layer), "{actions:?}");
    let layer = chrome
        .layout()
        .surfaces
        .iter()
        .find(|s| s.name == layer)
        .unwrap();
    assert_eq!(
        layer.input,
        sighurt_ui::extension::InputArea::Rects(Vec::new())
    );
}

/// A click on a label line does nothing, and hovering it nothing either.
#[test]
fn a_click_on_a_label_does_nothing() {
    let arranged = arrangement(|t| t.place(label(1), Side::Bottom));
    let snapshot = Snapshot {
        labels: vec![says(1, "hello")],
        ..three_tabs()
    };
    let mut chrome = standard(arranged, snapshot);
    let place = chrome
        .layout()
        .surfaces
        .iter()
        .find(|s| s.name == "label-1")
        .unwrap()
        .rect;
    let at = SurfacePoint { x: 10.0, y: 10.0 };
    let _ = place;
    for event in [
        PointerEvent::Motion {
            position: at,
            modifiers: Modifiers::default(),
        },
        PointerEvent::Button {
            position: at,
            button: PointerButton::Left,
            state: ButtonState::Pressed,
            modifiers: Modifiers::default(),
        },
        PointerEvent::Button {
            position: at,
            button: PointerButton::Left,
            state: ButtonState::Released,
            modifiers: Modifiers::default(),
        },
    ] {
        let actions = chrome.handle(ChromeEvent::Pointer {
            surface: "label-1",
            event,
        });
        assert!(
            actions
                .iter()
                .all(|a| matches!(a, ChromeAction::Repaint(_) | ChromeAction::Cursor(_))),
            "{actions:?}"
        );
    }
}
