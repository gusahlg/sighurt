//! The link hints' labels, drawn by `sighurt_ui::hints::draw` and rendered by the CPU backend as
//! the host's overlay is: golden images at 100 % and 200 % (a few labels, a typed prefix, labels
//! near the page's edges that are moved inside it) and the transparency of what is not drawn.
//!
//! Golden images are in tests/golden/ (`hints-*.png`). Regenerate them with
//! `SIGHURT_BLESS=1 cargo test -p sighurt-ui --test hints` and look at every changed image.

mod common;

use common::*;
use sighurt_api::geometry::{SurfaceRect, WindowRect};
use sighurt_ui::hints::{draw, HintColors, Label};
use sighurt_ui::Pen;

const PAGE: WindowRect = WindowRect {
    x: 0,
    y: 84,
    width: 360,
    height: 200,
};

fn label(text: &str, typed: usize, x: i32, y: i32) -> Label {
    Label {
        text: text.into(),
        typed,
        rect: SurfaceRect {
            x,
            y,
            width: 60,
            height: 20,
        },
    }
}

fn labels() -> Vec<Label> {
    vec![
        label("a", 0, 10, 10),
        label("sd", 0, 120, 10),
        label("sf", 1, 120, 60),
        label("jk", 2, 30, 100),
        // Past the right and bottom edges, and above and left of the page: moved inside.
        label("ll", 0, 350, 195),
        label("dd", 0, -20, -8),
    ]
}

fn painted(labels: &[Label], scale: u32) -> Image {
    let metrics = metrics(PAGE, scale);
    let mut pen = Pen::new(metrics.rect());
    draw(&mut pen, &mut fonts(), &HintColors::default(), PAGE, labels);
    render(&pen.finish(), &metrics)
}

#[test]
fn golden_labels() {
    golden("hints-100", &painted(&labels(), 120));
    golden("hints-200", &painted(&labels(), 240));
}

#[test]
fn nothing_outside_the_boxes_is_drawn_and_the_boxes_stay_inside() {
    let image = painted(&labels(), 120);
    let (w, h) = (image.width, image.height);
    assert_eq!((w, h), (PAGE.width, PAGE.height));
    // The page's own corners are covered by boxes only where a label was moved there.
    assert_eq!(
        image.pixel(w / 2, h - 1)[3],
        0,
        "transparent where nothing is"
    );
    assert_eq!(image.pixel(w - 1, 0)[3], 0);
    // The label asked for past the bottom right corner is inside it.
    assert_ne!(image.pixel(w - 4, h - 4)[3], 0);
    // The one asked for above and left of the page is in the corner.
    assert_ne!(image.pixel(3, 3)[3], 0);
}

#[test]
fn no_labels_draw_nothing() {
    let image = painted(&[], 120);
    assert!(image.rgba.iter().all(|&byte| byte == 0));
}
