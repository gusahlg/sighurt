//! Random-input tests of what a guest's drawing reaches on the owner thread: canvas commands
//! with any numbers (NaN, infinities, huge, negative, subnormal), any text and images, turned
//! into a display list, painted into buffers of any small size at any scale, whole and by the
//! damage between two frames. Nothing may panic, and a repaint of the damaged rectangles over
//! the first frame must leave the buffer as painting the second frame whole does. Seeded; see
//! `tools/fuzz/mod.rs`.

#[path = "../../../tools/fuzz/mod.rs"]
mod fuzz;

use std::sync::Arc;
use std::time::Duration;

use fuzz::{iterations, run, Rng};
use sighurt_api::geometry::BufferSize;
use sighurt_api::present::Frame;

use super::{display_list, DisplayList};
use crate::capabilities::{CanvasState, DecodedImage, DrawCommand, GradientStop, Rgba};
use crate::damage::{self, Region, Snap};
use crate::raster::{self, Scene};

const LIMIT: Duration = Duration::from_secs(20);

fn number(rng: &mut Rng) -> f32 {
    match rng.below(12) {
        0 => f32::NAN,
        1 => f32::INFINITY,
        2 => f32::NEG_INFINITY,
        3 => f32::MAX * if rng.one_in(2) { 1.0 } else { -1.0 },
        4 => f32::MIN_POSITIVE / 4.0,
        5 => -0.0,
        6 => (rng.next_u64() as i32) as f32,
        7 => rng.range(0, 1 << 20) as f32 - 4096.0,
        _ => rng.range(0, 4000) as f32 / 10.0 - 50.0,
    }
}

fn color(rng: &mut Rng) -> Rgba {
    let c = rng.next_u64().to_le_bytes();
    [c[0], c[1], c[2], *rng.pick(&[0, 1, 128, 255, c[3]])]
}

fn text(rng: &mut Rng) -> String {
    match rng.below(4) {
        0 => String::new(),
        1 => "x".repeat(rng.range(1, 20_000)),
        2 => rng.string_from(
            &[
                "a", " ", "\n", "é", "\u{301}", "🦀", "ﷺ", "\u{200b}", "\t", "W",
            ],
            200,
        ),
        _ => rng.string(64),
    }
}

fn command(rng: &mut Rng, images: usize) -> DrawCommand {
    let n = |rng: &mut Rng| number(rng);
    match rng.below(17) {
        0 => DrawCommand::Clear { color: color(rng) },
        1 => DrawCommand::Rect {
            x: n(rng),
            y: n(rng),
            w: n(rng),
            h: n(rng),
            color: color(rng),
        },
        2 => DrawCommand::Circle {
            cx: n(rng),
            cy: n(rng),
            radius: n(rng),
            color: color(rng),
        },
        3 => DrawCommand::Text {
            x: n(rng),
            y: n(rng),
            size: n(rng),
            color: color(rng),
            text: text(rng),
        },
        4 => DrawCommand::Line {
            x1: n(rng),
            y1: n(rng),
            x2: n(rng),
            y2: n(rng),
            color: color(rng),
            thickness: n(rng),
        },
        5 => DrawCommand::Image {
            x: n(rng),
            y: n(rng),
            w: n(rng),
            h: n(rng),
            image_id: rng.below(images + 2),
        },
        6 => DrawCommand::RoundedRect {
            x: n(rng),
            y: n(rng),
            w: n(rng),
            h: n(rng),
            radius: n(rng),
            color: color(rng),
        },
        7 => DrawCommand::Arc {
            cx: n(rng),
            cy: n(rng),
            radius: n(rng),
            start_angle: n(rng),
            end_angle: n(rng),
            color: color(rng),
            thickness: n(rng),
        },
        8 => DrawCommand::Bezier {
            x1: n(rng),
            y1: n(rng),
            cp1x: n(rng),
            cp1y: n(rng),
            cp2x: n(rng),
            cp2y: n(rng),
            x2: n(rng),
            y2: n(rng),
            color: color(rng),
            thickness: n(rng),
        },
        9 => DrawCommand::Gradient {
            x: n(rng),
            y: n(rng),
            w: n(rng),
            h: n(rng),
            kind: rng.byte() % 4,
            ax: n(rng),
            ay: n(rng),
            bx: n(rng),
            by: n(rng),
            stops: (0..rng.below(6))
                .map(|_| GradientStop {
                    offset: n(rng),
                    color: color(rng),
                })
                .collect(),
        },
        10 => DrawCommand::Save,
        11 => DrawCommand::Restore,
        12 => DrawCommand::Transform {
            a: n(rng),
            b: n(rng),
            c: n(rng),
            d: n(rng),
            tx: n(rng),
            ty: n(rng),
        },
        13 => DrawCommand::Clip {
            x: n(rng),
            y: n(rng),
            w: n(rng),
            h: n(rng),
        },
        14 => DrawCommand::Opacity { alpha: n(rng) },
        _ => DrawCommand::TextEx {
            x: n(rng),
            y: n(rng),
            size: n(rng),
            color: color(rng),
            family: rng
                .pick(&["", "monospace", "serif", "No Such Font", "DejaVu Sans"])
                .to_string(),
            weight: rng.next_u64() as u16,
            style: rng.byte(),
            align: rng.byte() % 4,
            text: text(rng),
        },
    }
}

fn canvas(rng: &mut Rng, width: u32, height: u32) -> CanvasState {
    let mut canvas = CanvasState::default();
    (canvas.width, canvas.height) = (width, height);
    for _ in 0..rng.range(0, 3) {
        let (w, h) = (rng.range(1, 40) as u32, rng.range(1, 40) as u32);
        let image = DecodedImage {
            width: w,
            height: h,
            pixels: rng.bytes((w * h * 4) as usize),
        };
        canvas.push_image(
            Arc::new(image),
            number(rng),
            number(rng),
            number(rng),
            number(rng),
        );
    }
    let images = canvas.images.len();
    for _ in 0..rng.range(0, 60) {
        canvas.push(command(rng, images));
    }
    canvas
}

fn paint(
    list: &DisplayList,
    scale: (f32, f32),
    (width, height): (u32, u32),
    pixels: &mut [u8],
    rects: Option<&[sighurt_api::present::damage::DamageRect]>,
) {
    let frame = Frame {
        pixels,
        size: BufferSize { width, height },
        stride: 4 * width as usize,
    };
    let scene = Scene {
        list: Some(list),
        list_scale: scale,
        overlay: &[],
        overlay_scale: (1.0, 1.0),
    };
    let painted = match rects {
        Some(rects) => raster::paint_regions(frame, &scene, rects),
        None => raster::paint(frame, &scene),
    };
    painted.expect("a buffer of the right size paints");
}

fn snap(list: &DisplayList, scale: (f32, f32), buffer: (u32, u32), canvas: (u32, u32)) -> Snap<'_> {
    Snap {
        ops: &list.ops,
        images: &list.images,
        scale,
        overlay: &[],
        overlay_scale: (1.0, 1.0),
        buffer,
        canvas,
    }
}

#[test]
fn fuzz_guest_drawing_paints_without_panicking_and_damage_is_exact() {
    run("wasm guest drawing", iterations(10), LIMIT, |case| {
        let rng = &mut case.rng;
        let canvas_size = (rng.range(1, 400) as u32, rng.range(1, 400) as u32);
        let buffer = (rng.range(1, 160) as u32, rng.range(1, 160) as u32);
        let s = *rng.pick(&[1.0, 0.5, 1.25, 2.0, 0.01, 3.7]);
        let scale = (s, s);
        let first = canvas(rng, canvas_size.0, canvas_size.1);
        let second = canvas(rng, canvas_size.0, canvas_size.1);
        let note = format!(
            "{canvas_size:?} {buffer:?} {s} {:?} then {:?}",
            first.commands, second.commands
        );
        case.note(|| note);
        let a = display_list(&first, None).expect("a first list");
        let b = display_list(&second, Some(&a))
            .unwrap_or_else(|| display_list(&second, None).expect("a list"));
        let bytes = (buffer.0 * buffer.1 * 4) as usize;
        let mut whole = vec![0; bytes];
        paint(&b, scale, buffer, &mut whole, None);
        let mut partial = vec![0; bytes];
        paint(&a, scale, buffer, &mut partial, None);
        let region = damage::diff(
            Some(&snap(&a, scale, buffer, canvas_size)),
            &snap(&b, scale, buffer, canvas_size),
        );
        match &region {
            Region::Full => paint(&b, scale, buffer, &mut partial, None),
            Region::Rects(rects) => paint(&b, scale, buffer, &mut partial, Some(rects)),
        }
        if let Some(i) = (0..whole.len()).find(|&i| whole[i] != partial[i]) {
            let pixel = i / 4;
            let at = (pixel as u32 % buffer.0, pixel as u32 / buffer.0);
            panic!(
                "a repaint of the damage differs from the whole frame at {at:?}\n\
                 damage {region:?}\nbefore {:?}\nafter {:?}",
                a.ops, b.ops
            );
        }
    });
}
