//! The link hints' labels in the window: [`draw`] paints one small rounded box for each label
//! the core's hint mode shows, at its target's top-left corner, kept inside the page area,
//! with the part the user has typed already dimmed.
//!
//! It takes plain data ([`Label`], [`HintColors`]) so that this crate need not know the core. It
//! draws on a transparent scene ([`Pen::clear_transparent`]): the host puts it on a surface of
//! its own above the page, which only the CPU backend renders, and the chromes' scenes and
//! colors are not involved.
//!
//! Must not own: which labels exist or what typing them does (the core), the surface the scene
//! is drawn on or its placement (the host), or rendering (sighurt-render's backends).

use sighurt_api::geometry::{SurfaceRect, WindowRect};
use sighurt_render::{Pen, Rgba};

use crate::text::{Fonts, TextStyle};

/// The label text's style: a little smaller than the chrome's.
const STYLE: TextStyle = TextStyle::XS;
/// Space between a box's border and its text, to the sides, in logical pixels.
const PADDING: f32 = 3.0;
/// The box's corner radius.
const RADIUS: f32 = 3.0;

/// One label to draw.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Label {
    /// What the user types to choose it.
    pub text: String,
    /// How many bytes of `text` the user has typed already.
    pub typed: usize,
    /// The target's rectangle, in logical pixels from the page area's top-left corner.
    pub rect: SurfaceRect,
}

/// The labels' colors: Vimium's yellow boxes with dark text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HintColors {
    /// The box.
    pub background: Rgba,
    /// The box's one-pixel border.
    pub border: Rgba,
    /// The part still to type.
    pub text: Rgba,
    /// The part already typed.
    pub typed: Rgba,
}

impl Default for HintColors {
    fn default() -> Self {
        Self {
            background: Rgba::rgb(0xffd76e),
            border: Rgba::rgb(0xc7a032),
            text: Rgba::rgb(0x1c1917),
            typed: Rgba::rgb_alpha(0x1c191770),
        }
    }
}

/// Draws `labels` on `pen`, whose rectangle is the page area `page` (window-logical). Each box
/// sits at its label's top-left corner, moved to lie wholly inside `page`. The scene starts
/// transparent; nothing outside the boxes is drawn.
pub fn draw(
    pen: &mut Pen,
    fonts: &mut Fonts,
    colors: &HintColors,
    page: WindowRect,
    labels: &[Label],
) {
    pen.clear_transparent();
    let (left, top) = (page.x as f32, page.y as f32);
    for label in labels {
        let split = if label.text.is_char_boundary(label.typed) {
            label.typed
        } else {
            0
        };
        let (typed, rest) = label.text.split_at(split);
        let typed = (!typed.is_empty()).then(|| fonts.line(typed, STYLE));
        let rest = (!rest.is_empty()).then(|| fonts.line(rest, STYLE.weight(700)));
        let typed_width = typed.as_ref().map_or(0.0, |text| text.width);
        let rest_width = rest.as_ref().map_or(0.0, |text| text.width);
        let width = (typed_width + rest_width + 2.0 * PADDING).ceil();
        let height = f32::from(STYLE.line_height);
        let x = (left + label.rect.x as f32)
            .min(left + page.width as f32 - width)
            .max(left);
        let y = (top + label.rect.y as f32)
            .min(top + page.height as f32 - height)
            .max(top);
        let rect = [x, y, width, height];
        pen.bordered(rect, RADIUS, colors.background, colors.border);
        let text_x = x + PADDING;
        if let Some(text) = typed {
            pen.text(&text, (text_x, y), colors.typed, rect);
        }
        if let Some(text) = rest {
            pen.text(&text, (text_x + typed_width, y), colors.text, rect);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_but_a_transparent_clear_without_labels() {
        let mut pen = Pen::new(WindowRect::default());
        draw(
            &mut pen,
            &mut Fonts::system(),
            &HintColors::default(),
            WindowRect::default(),
            &[],
        );
        let scene = pen.finish();
        assert_eq!(scene.clear.a, 0);
        assert!(scene.items.is_empty());
    }
}
