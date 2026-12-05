//! The CPU backend: renders a [`Scene`] into pixel memory the host lends, with tiny-skia for
//! shapes and the shared glyph rasterizer ([`crate::glyph`]) for text. Always built; `[ui]
//! renderer = "cpu"`.
//!
//! Every frame paints the whole buffer, which may hold an older frame. A render whose scene and
//! metrics are those of the surface's last frame paints nothing and says
//! [`RenderOutcome::Unchanged`]: the surface still shows that frame, so the frontend commits
//! nothing. [`Backend::unbind`] forgets the last frame, for a surface the host hid (its buffer
//! is detached then) or retired. Glyph images are cached across frames and surfaces up to a
//! budget, and the cache starts over when the scale changes or a frame starts with it full.
//!
//! # Pixel format
//!
//! The buffer is Wayland's `WL_SHM_FORMAT_ARGB8888`: 32-bit pixels `0xAARRGGBB`, stored
//! little-endian, so the bytes of each pixel are B, G, R, A, with premultiplied alpha. tiny-skia
//! paints premultiplied R, G, B, A bytes, so the backend hands it, and its own text blending,
//! every color with red and blue exchanged ([`bgra`]): source-over treats the color channels
//! alike, so what is painted is already B, G, R, A, and no pass over the buffer swaps them. It
//! paints in place when rows are packed and through a reused scratch pixmap, copied row by row,
//! when the stride has padding.
//!
//! Must not own: buffers or their lifetime (the host's SHM presenter), what is drawn (the
//! chrome), page pixels, or a native surface (it binds none).

use std::collections::BTreeMap;
use std::time::Instant;

use sighurt_api::geometry::{Metrics, Scale};
use tiny_skia::{FillRule, Mask, Paint, PathBuilder, Pixmap, PixmapMut, Rect, Transform};

use crate::backend::{
    Backend, BackendStats, NativeWindow, Output, PixelBuffer, Presents, RenderError, RenderOutcome,
    SurfaceKey,
};
use crate::color::Rgba;
use crate::glyph::{GlyphCache, SwashContent};
use crate::scene::{glyph_physical, Kind, Mapping, PixelRect, Scene};
use crate::shape;
use crate::text::FontSystemHandle;

/// The CPU backend. One serves every surface of a window.
pub struct CpuBackend {
    fonts: FontSystemHandle,
    glyphs: GlyphCache,
    /// The scale the cached glyphs were rasterized at.
    scale: Option<Scale>,
    /// Where to draw when the target's rows aren't packed.
    scratch: Option<Pixmap>,
    /// Each surface's last frame: its metrics and scene.
    last: BTreeMap<SurfaceKey, (Metrics, Scene)>,
    stats: BackendStats,
}

impl CpuBackend {
    /// A backend rasterizing glyphs from `fonts`, the font system the chrome shapes with.
    pub fn new(fonts: FontSystemHandle) -> Self {
        Self {
            fonts,
            glyphs: GlyphCache::new(),
            scale: None,
            scratch: None,
            last: BTreeMap::new(),
            stats: BackendStats::default(),
        }
    }

    /// The glyph cache for a frame at `scale`: kept from earlier frames at the same scale, and
    /// bounded by its own admission rule ([`GlyphCache`]). A cache that filled starts over, so
    /// the glyphs of later text (other pages' titles, say) are cached too instead of being
    /// rasterized on every frame for the rest of the session.
    fn glyph_cache(&mut self, scale: Scale) -> &mut GlyphCache {
        if self.scale != Some(scale) || self.glyphs.full() {
            self.scale = Some(scale);
            self.glyphs.clear();
        }
        &mut self.glyphs
    }
}

impl Backend for CpuBackend {
    fn name(&self) -> &'static str {
        "cpu"
    }

    fn presents(&self) -> Presents {
        Presents::Pixels
    }

    fn describe(&self) -> String {
        "tiny-skia 0.11 and swash, into ARGB8888 shared memory".into()
    }

    #[allow(unsafe_code)]
    unsafe fn bind(&mut self, _: SurfaceKey, _: &dyn NativeWindow) -> Result<(), RenderError> {
        Err(RenderError::Output(
            "the CPU backend renders into pixel memory and binds no window".into(),
        ))
    }

    fn unbind(&mut self, surface: SurfaceKey) {
        self.last.remove(&surface);
    }

    fn forget_frame(&mut self, surface: SurfaceKey) {
        self.last.remove(&surface);
    }

    fn render(
        &mut self,
        surface: SurfaceKey,
        metrics: &Metrics,
        scene: &Scene,
        output: Output<'_>,
    ) -> Result<RenderOutcome, RenderError> {
        let Output::Pixels(buffer) = output else {
            return Err(RenderError::Output(
                "the CPU backend renders into pixel memory".into(),
            ));
        };
        let started = Instant::now();
        let PixelBuffer {
            data,
            width,
            height,
            stride,
        } = buffer;
        let expected = metrics.buffer();
        if (width, height) != (expected.width, expected.height) {
            return Err(RenderError::Output(format!(
                "buffer is {width}×{height}, the metrics ask for {}×{}",
                expected.width, expected.height
            )));
        }
        if metrics.is_empty() || width == 0 || height == 0 {
            return Ok(RenderOutcome::Submitted);
        }
        let row = width as usize * 4;
        let needed = stride
            .checked_mul(height as usize - 1)
            .and_then(|rows| rows.checked_add(row));
        if stride < row || needed.is_none_or(|needed| data.len() < needed) {
            return Err(RenderError::Output(
                "buffer stride or length too small for its size".into(),
            ));
        }
        if !scene.shaped_with(self.fonts.id()) {
            return Err(RenderError::Output(
                "the scene's text was shaped with another font system".into(),
            ));
        }
        let unchanged = self.last.get(&surface);
        if unchanged.is_some_and(|(last, drawn)| last == metrics && drawn == scene) {
            self.stats.unchanged += 1;
            return Ok(RenderOutcome::Unchanged);
        }

        let mapping = Mapping::new(metrics);
        let fonts = self.fonts.clone();
        let mut scratch = self.scratch.take();
        let glyphs = self.glyph_cache(metrics.scale());
        if stride == row {
            let bytes = &mut data[..row * height as usize];
            let pixmap = PixmapMut::from_bytes(bytes, width, height).expect("size checked");
            draw(pixmap, &mapping, scene, &fonts, glyphs);
        } else {
            let pixmap = match scratch.take() {
                Some(pixmap) if (pixmap.width(), pixmap.height()) == (width, height) => pixmap,
                _ => Pixmap::new(width, height).expect("non-empty size"),
            };
            let pixmap = scratch.insert(pixmap);
            draw(pixmap.as_mut(), &mapping, scene, &fonts, glyphs);
            for (source, target) in pixmap.data().chunks_exact(row).zip(data.chunks_mut(stride)) {
                target[..row].copy_from_slice(source);
            }
        }
        self.scratch = scratch;
        match self.last.entry(surface) {
            std::collections::btree_map::Entry::Occupied(mut entry) => {
                let (stored_metrics, stored_scene) = entry.get_mut();
                *stored_metrics = *metrics;
                stored_scene.copy_from(scene);
            }
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert((*metrics, scene.clone()));
            }
        }
        let took = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
        self.stats.frames += 1;
        self.stats.max_render_us = self.stats.max_render_us.max(took);
        self.stats.last_render_us = took;
        Ok(RenderOutcome::Submitted)
    }

    fn stats(&self) -> BackendStats {
        BackendStats {
            glyphs: self.glyphs.len() as u64,
            glyph_bytes: self.glyphs.bytes() as u64,
            glyph_resets: self.glyphs.resets(),
            ..self.stats
        }
    }
}

/// Paints all of `scene` on `pixmap`.
fn draw(
    mut pixmap: PixmapMut<'_>,
    mapping: &Mapping,
    scene: &Scene,
    fonts: &FontSystemHandle,
    glyphs: &mut GlyphCache,
) {
    let clear = bgra(scene.clear);
    if clear.a == 255 {
        pixmap
            .data_mut()
            .as_chunks_mut::<4>()
            .0
            .fill([clear.r, clear.g, clear.b, 255]);
    } else if clear.a == 0 {
        pixmap.data_mut().fill(0);
    } else {
        pixmap.fill(tiny_skia::Color::from_rgba8(
            clear.r, clear.g, clear.b, clear.a,
        ));
    }
    let opaque_target = clear.a == 255;
    let transform = shape::transform(mapping);
    for item in &scene.items {
        if let Kind::Text { run, color } = item.kind {
            if color.a == 0 {
                continue;
            }
            let clip = match item.clip {
                Some(clip) => mapping.snap(clip),
                None => {
                    PixelRect::from_ltrb(0.0, 0.0, pixmap.width() as f32, pixmap.height() as f32)
                }
            };
            if let Some(clip) = clip {
                text(
                    &mut pixmap,
                    mapping,
                    scene,
                    run,
                    bgra(color),
                    clip,
                    opaque_target,
                    fonts,
                    glyphs,
                );
            }
            continue;
        }
        // Shapes are cut to their clip with a mask; the chromes' shapes have none.
        let mask = match item.clip {
            Some(clip) => match mapping.snap(clip).and_then(|clip| clip_mask(&pixmap, clip)) {
                Some(mask) => Some(mask),
                None => continue,
            },
            None => None,
        };
        let mask = mask.as_ref();
        match item.kind {
            Kind::Rect { rect, color } => {
                if color.a == 0 {
                    continue;
                }
                if let Some(rect) = mapping.snap(rect).and_then(skia_rect) {
                    fill_rect(&mut pixmap, rect, bgra(color), mask);
                }
            }
            Kind::RoundedRect {
                rect,
                radius,
                color,
            } => {
                if color.a == 0 {
                    continue;
                }
                if let Some(rect) = mapping.snap(rect).and_then(skia_rect) {
                    let radius = radius * mapping.scale();
                    fill_rounded(&mut pixmap, rect, radius, bgra(color), mask);
                }
            }
            Kind::Bordered {
                rect,
                radius,
                fill,
                border,
            } => {
                let Some(bordered) = mapping.bordered(rect, radius) else {
                    continue;
                };
                if mask.is_none() && border.a == 255 && fill.a == 255 {
                    if let (Some(outer), Some((inner, inner_radius))) = (
                        skia_rect(bordered.outer),
                        bordered
                            .inner
                            .and_then(|(inner, r)| Some((skia_rect(inner)?, r))),
                    ) {
                        fill_bordered_opaque(
                            &mut pixmap,
                            outer,
                            bordered.outer_radius,
                            inner,
                            inner_radius,
                            bgra(border),
                            bgra(fill),
                        );
                        continue;
                    }
                }
                if border.a != 0 {
                    if let Some(outer) = skia_rect(bordered.outer) {
                        let radius = bordered.outer_radius;
                        fill_rounded(&mut pixmap, outer, radius, bgra(border), mask);
                    }
                }
                if fill.a != 0 {
                    if let Some((inner, radius)) = bordered.inner {
                        if let Some(inner) = skia_rect(inner) {
                            fill_rounded(&mut pixmap, inner, radius, bgra(fill), mask);
                        }
                    }
                }
            }
            Kind::Path {
                path,
                color,
                stroke,
            } => {
                if color.a == 0 {
                    continue;
                }
                if let Some(path) = shape::skia_path(scene.path(path)) {
                    let color = bgra(color);
                    shape::paint_path(&mut pixmap, &path, color, stroke, transform, mask);
                }
            }
            Kind::Text { .. } => {}
        }
    }
}

/// Draws glyph run `run` of `scene` in `color` (red and blue exchanged, as the buffer holds
/// them), cut to `clip` and the buffer.
#[allow(clippy::too_many_arguments)]
fn text(
    pixmap: &mut PixmapMut<'_>,
    mapping: &Mapping,
    scene: &Scene,
    run: crate::scene::RunId,
    color: Rgba,
    clip: PixelRect,
    opaque_target: bool,
    fonts: &FontSystemHandle,
    glyphs: &mut GlyphCache,
) {
    let (width, height) = (pixmap.width() as i32, pixmap.height() as i32);
    let clip = (
        (clip.left as i32).max(0),
        (clip.top as i32).max(0),
        (clip.right as i32).min(width),
        (clip.bottom as i32).min(height),
    );
    if clip.0 >= clip.2 || clip.1 >= clip.3 {
        return;
    }
    let run = scene.run(run);
    let data = pixmap.data_mut();
    let opaque = [color.r, color.g, color.b, 255];
    for glyph in &run.glyphs {
        let (x, y, key) = glyph_physical(mapping, run, glyph);
        glyphs.with_image(fonts, key, |image| {
            let (w, h) = (image.placement.width as i32, image.placement.height as i32);
            let x0 = x + image.placement.left;
            let y0 = y - image.placement.top;
            let (left, right) = (x0.max(clip.0), (x0 + w).min(clip.2));
            if left >= right {
                return;
            }
            let columns = (right - left) as usize;
            for row in (y0.max(clip.1))..((y0 + h).min(clip.3)) {
                let source = ((row - y0) * w + (left - x0)) as usize;
                let target = ((row * width + left) * 4) as usize;
                let pixels = data[target..target + columns * 4].as_chunks_mut::<4>().0;
                match image.content {
                    SwashContent::Mask if color.a == 255 && opaque_target => {
                        let coverage = &image.data[source..source + columns];
                        for (pixel, &cov) in pixels.iter_mut().zip(coverage) {
                            if cov == 0 {
                                continue;
                            }
                            if cov == 255 {
                                *pixel = opaque;
                                continue;
                            }
                            let keep = 255 - cov;
                            pixel[0] = mul(color.r, cov) + mul(pixel[0], keep);
                            pixel[1] = mul(color.g, cov) + mul(pixel[1], keep);
                            pixel[2] = mul(color.b, cov) + mul(pixel[2], keep);
                        }
                    }
                    SwashContent::Mask if color.a == 255 => {
                        let coverage = &image.data[source..source + columns];
                        for (pixel, &cov) in pixels.iter_mut().zip(coverage) {
                            if cov == 0 {
                                continue;
                            }
                            if cov == 255 {
                                *pixel = opaque;
                                continue;
                            }
                            let keep = 255 - cov;
                            pixel[0] = mul(color.r, cov).saturating_add(mul(pixel[0], keep));
                            pixel[1] = mul(color.g, cov).saturating_add(mul(pixel[1], keep));
                            pixel[2] = mul(color.b, cov).saturating_add(mul(pixel[2], keep));
                            pixel[3] = cov.saturating_add(mul(pixel[3], keep));
                        }
                    }
                    SwashContent::Mask => {
                        let coverage = &image.data[source..source + columns];
                        for (pixel, &cov) in pixels.iter_mut().zip(coverage) {
                            if cov != 0 {
                                blend(pixel, color, cov);
                            }
                        }
                    }
                    SwashContent::Color => {
                        let colors = &image.data[source * 4..(source + columns) * 4];
                        for (pixel, &[r, g, b, a]) in pixels.iter_mut().zip(colors.as_chunks().0) {
                            if a == 0 {
                                continue;
                            }
                            if a == 255 {
                                *pixel = [b, g, r, 255];
                            } else {
                                blend(pixel, bgra(Rgba { r, g, b, a }), 255);
                            }
                        }
                    }
                    SwashContent::SubpixelMask => {}
                }
            }
        });
    }
}

/// A mask of `pixmap`'s size that lets through `clip`. `None` if it has no pixels.
fn clip_mask(pixmap: &PixmapMut<'_>, clip: PixelRect) -> Option<Mask> {
    let mut mask = Mask::new(pixmap.width(), pixmap.height())?;
    let path = PathBuilder::from_rect(skia_rect(clip)?);
    mask.fill_path(&path, FillRule::Winding, false, Transform::identity());
    Some(mask)
}

fn skia_rect(rect: PixelRect) -> Option<Rect> {
    Rect::from_ltrb(rect.left, rect.top, rect.right, rect.bottom)
}

/// `color` with red and blue exchanged: painted in R, G, B, A order, it gives the B, G, R, A
/// bytes of ARGB8888 little-endian.
fn bgra(color: Rgba) -> Rgba {
    Rgba {
        r: color.b,
        b: color.r,
        ..color
    }
}

/// Direct row fill for an integer-snapped, opaque, unclipped rectangle.
fn fill_rect_opaque(
    pixmap: &mut PixmapMut<'_>,
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    color: Rgba,
) {
    let (w, h) = (pixmap.width() as i32, pixmap.height() as i32);
    let x0 = left.max(0);
    let y0 = top.max(0);
    let x1 = right.min(w);
    let y1 = bottom.min(h);
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let px = [color.r, color.g, color.b, 255];
    let stride = pixmap.width() as usize;
    let pixels = pixmap.data_mut().as_chunks_mut::<4>().0;
    let (x0, x1) = (x0 as usize, x1 as usize);
    for y in y0 as usize..y1 as usize {
        let row = y * stride;
        pixels[row + x0..row + x1].fill(px);
    }
}

fn fill_rect(pixmap: &mut PixmapMut<'_>, rect: Rect, color: Rgba, mask: Option<&Mask>) {
    if mask.is_none()
        && color.a == 255
        && rect.left().fract() == 0.0
        && rect.top().fract() == 0.0
        && rect.right().fract() == 0.0
        && rect.bottom().fract() == 0.0
    {
        fill_rect_opaque(
            pixmap,
            rect.left() as i32,
            rect.top() as i32,
            rect.right() as i32,
            rect.bottom() as i32,
            color,
        );
        return;
    }
    pixmap.fill_rect(rect, &paint(color), Transform::identity(), mask);
}

/// Whether `rect` lies fully inside `pixmap`. The band fast paths rasterize the corner arcs into
/// a row sub-pixmap, which chops them at the band's edges: only for a rectangle inside the
/// surface is that the same as rasterizing the whole path.
fn inside(pixmap: &PixmapMut<'_>, rect: Rect) -> bool {
    rect.left() >= 0.0
        && rect.top() >= 0.0
        && rect.right() <= pixmap.width() as f32
        && rect.bottom() <= pixmap.height() as f32
}

/// Fills a rounded rectangle path restricted to the horizontal row band `band_top..band_bottom`
/// of `pixmap` without allocating, by constructing a sub-`PixmapMut` over those rows.
fn fill_rounded_band(
    pixmap: &mut PixmapMut<'_>,
    path: &tiny_skia::Path,
    color: Rgba,
    band_top: i32,
    band_bottom: i32,
) {
    let width = pixmap.width();
    let height = pixmap.height() as i32;
    let y0 = band_top.max(0);
    let y1 = band_bottom.min(height);
    if y0 >= y1 {
        return;
    }
    let row_bytes = width as usize * 4;
    let slice = &mut pixmap.data_mut()[y0 as usize * row_bytes..y1 as usize * row_bytes];
    if let Some(mut sub) = PixmapMut::from_bytes(slice, width, (y1 - y0) as u32) {
        sub.fill_path(
            path,
            &paint(color),
            FillRule::Winding,
            Transform::from_translate(0.0, -(y0 as f32)),
            None,
        );
    }
}

/// Paints an opaque unclipped bordered rounded rectangle without double-filling the interior
/// rows between the top and bottom corner bands.
fn fill_bordered_opaque(
    pixmap: &mut PixmapMut<'_>,
    outer: Rect,
    outer_radius: f32,
    inner: Rect,
    inner_radius: f32,
    border: Rgba,
    fill: Rgba,
) {
    let clamped_outer_r = outer_radius
        .min(outer.width() / 2.0)
        .min(outer.height() / 2.0)
        .max(0.0);
    let clamped_inner_r = inner_radius
        .min(inner.width() / 2.0)
        .min(inner.height() / 2.0)
        .max(0.0);
    if clamped_outer_r == 0.0 && clamped_inner_r == 0.0 {
        let (ol, ot, or, ob) = (
            outer.left() as i32,
            outer.top() as i32,
            outer.right() as i32,
            outer.bottom() as i32,
        );
        let (il, it, ir, ib) = (
            inner.left() as i32,
            inner.top() as i32,
            inner.right() as i32,
            inner.bottom() as i32,
        );
        fill_rect_opaque(pixmap, ol, ot, or, it, border);
        fill_rect_opaque(pixmap, ol, ib, or, ob, border);
        fill_rect_opaque(pixmap, ol, it, il, ib, border);
        fill_rect_opaque(pixmap, ir, it, or, ib, border);
        fill_rect_opaque(pixmap, il, it, ir, ib, fill);
        return;
    }
    let top_cut = (outer.top() + clamped_outer_r)
        .max(inner.top() + clamped_inner_r)
        .ceil() as i32;
    let bot_cut = (outer.bottom() - clamped_outer_r)
        .min(inner.bottom() - clamped_inner_r)
        .floor() as i32;
    if top_cut >= bot_cut || !inside(pixmap, outer) {
        fill_rounded(pixmap, outer, outer_radius, border, None);
        fill_rounded(pixmap, inner, inner_radius, fill, None);
        return;
    }
    let Some(outer_path) = rounded_rect(outer, outer_radius) else {
        return;
    };
    let Some(inner_path) = rounded_rect(inner, inner_radius) else {
        fill_rounded(pixmap, outer, outer_radius, border, None);
        return;
    };
    let ot = outer.top().floor() as i32;
    let ob = outer.bottom().ceil() as i32;
    // Top corner band.
    fill_rounded_band(pixmap, &outer_path, border, ot, top_cut);
    fill_rounded_band(pixmap, &inner_path, fill, ot, top_cut);
    // Middle flat band: single write per pixel (left border, interior fill, right border).
    let (ol, or) = (outer.left() as i32, outer.right() as i32);
    let (il, ir) = (inner.left() as i32, inner.right() as i32);
    fill_rect_opaque(pixmap, ol, top_cut, il, bot_cut, border);
    fill_rect_opaque(pixmap, il, top_cut, ir, bot_cut, fill);
    fill_rect_opaque(pixmap, ir, top_cut, or, bot_cut, border);
    // Bottom corner band.
    fill_rounded_band(pixmap, &outer_path, border, bot_cut, ob);
    fill_rounded_band(pixmap, &inner_path, fill, bot_cut, ob);
}

fn fill_rounded(
    pixmap: &mut PixmapMut<'_>,
    rect: Rect,
    radius: f32,
    color: Rgba,
    mask: Option<&Mask>,
) {
    let clamped = radius
        .min(rect.width() / 2.0)
        .min(rect.height() / 2.0)
        .max(0.0);
    if clamped == 0.0 {
        fill_rect(pixmap, rect, color, mask);
        return;
    }
    if mask.is_none() && color.a == 255 {
        let top_cut = (rect.top() + clamped).ceil() as i32;
        let bot_cut = (rect.bottom() - clamped).floor() as i32;
        if top_cut < bot_cut
            && rect.left().fract() == 0.0
            && rect.right().fract() == 0.0
            && inside(pixmap, rect)
        {
            if let Some(path) = rounded_rect(rect, clamped) {
                let ot = rect.top().floor() as i32;
                let ob = rect.bottom().ceil() as i32;
                fill_rounded_band(pixmap, &path, color, ot, top_cut);
                fill_rect_opaque(
                    pixmap,
                    rect.left() as i32,
                    top_cut,
                    rect.right() as i32,
                    bot_cut,
                    color,
                );
                fill_rounded_band(pixmap, &path, color, bot_cut, ob);
            }
            return;
        }
    }
    if let Some(path) = rounded_rect(rect, clamped) {
        let transform = Transform::identity();
        pixmap.fill_path(&path, &paint(color), FillRule::Winding, transform, mask);
    }
}

fn paint(color: Rgba) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color_rgba8(color.r, color.g, color.b, color.a);
    paint.anti_alias = true;
    paint
}

/// A rounded rectangle path, with cubic corners.
fn rounded_rect(rect: Rect, radius: f32) -> Option<tiny_skia::Path> {
    let radius = radius
        .min(rect.width() / 2.0)
        .min(rect.height() / 2.0)
        .max(0.0);
    // How far a corner's control points sit from the corner, for a circular arc.
    let k = radius * (1.0 - 0.552_284_8);
    let (l, t, r, b) = (rect.left(), rect.top(), rect.right(), rect.bottom());
    let mut path = PathBuilder::new();
    path.move_to(l + radius, t);
    path.line_to(r - radius, t);
    path.cubic_to(r - k, t, r, t + k, r, t + radius);
    path.line_to(r, b - radius);
    path.cubic_to(r, b - k, r - k, b, r - radius, b);
    path.line_to(l + radius, b);
    path.cubic_to(l + k, b, l, b - k, l, b - radius);
    path.line_to(l, t + radius);
    path.cubic_to(l, t + k, l + k, t, l + radius, t);
    path.close();
    path.finish()
}

/// Blends `color` at `coverage` over a premultiplied RGBA pixel.
fn blend(pixel: &mut [u8; 4], color: Rgba, coverage: u8) {
    let alpha = mul(color.a, coverage);
    if alpha == 0 {
        return;
    }
    let keep = 255 - alpha;
    let source = [
        mul(color.r, alpha),
        mul(color.g, alpha),
        mul(color.b, alpha),
        alpha,
    ];
    for (target, source) in pixel.iter_mut().zip(source) {
        *target = source.saturating_add(mul(*target, keep));
    }
}

/// `a × b / 255`, rounded (bit-identical to `((a * b + 127) / 255) as u8` for all 65,536 pairs).
#[inline(always)]
fn mul(a: u8, b: u8) -> u8 {
    let t = u32::from(a) * u32::from(b) + 128;
    ((t + (t >> 8)) >> 8) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fast_mul_matches_exact_division_for_all_pairs() {
        for a in 0u8..=255 {
            for b in 0u8..=255 {
                let exact = ((u16::from(a) * u16::from(b) + 127) / 255) as u8;
                assert_eq!(mul(a, b), exact, "mismatch for ({a}, {b})");
            }
        }
    }

    /// The general path: the whole rounded path in one fill.
    fn general_fill(pixmap: &mut PixmapMut<'_>, rect: Rect, radius: f32, color: Rgba) {
        let path = rounded_rect(rect, radius).unwrap();
        pixmap.fill_path(
            &path,
            &paint(color),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }

    /// A rounded rectangle that is partly outside the surface paints what the general path
    /// paints; the band fast paths are for rectangles inside.
    #[test]
    fn rounded_fast_path_matches_general_path_at_the_surface_edge() {
        let color = bgra(Rgba::rgb(0x3060c0));
        let border = bgra(Rgba::rgb(0xc03030));
        for (x, y, w, h) in [
            (10.0, 64.0, 40.0, 38.0),
            (-6.0, 20.0, 40.0, 38.0),
            (130.0, 20.0, 40.0, 38.0),
            (10.0, -9.0, 40.0, 38.0),
            (10.0, 20.0, 40.0, 38.0),
        ] {
            let rect = Rect::from_xywh(x, y, w, h).unwrap();
            let mut fast = Pixmap::new(160, 100).unwrap();
            let mut slow = Pixmap::new(160, 100).unwrap();
            fill_rounded(&mut fast.as_mut(), rect, 9.375, color, None);
            general_fill(&mut slow.as_mut(), rect, 9.375, color);
            assert_eq!(fast.data(), slow.data(), "fill at {x},{y}");

            let inner = Rect::from_xywh(x + 2.0, y + 2.0, w - 4.0, h - 4.0).unwrap();
            let mut fast = Pixmap::new(160, 100).unwrap();
            let mut slow = Pixmap::new(160, 100).unwrap();
            fill_bordered_opaque(&mut fast.as_mut(), rect, 9.375, inner, 7.375, border, color);
            general_fill(&mut slow.as_mut(), rect, 9.375, border);
            general_fill(&mut slow.as_mut(), inner, 7.375, color);
            assert_eq!(fast.data(), slow.data(), "bordered at {x},{y}");
        }
    }

    #[test]
    fn blending_is_premultiplied_source_over() {
        // Opaque over anything replaces it.
        let mut pixel = [10, 20, 30, 255];
        blend(&mut pixel, Rgba::rgb(0xff8000), 255);
        assert_eq!(pixel, [255, 128, 0, 255]);
        // Half coverage of white over opaque black is mid grey, still opaque.
        let mut pixel = [0, 0, 0, 255];
        blend(&mut pixel, Rgba::rgb(0xffffff), 128);
        assert_eq!(pixel, [128, 128, 128, 255]);
        // A translucent color over transparent stays premultiplied.
        let mut pixel = [0, 0, 0, 0];
        blend(&mut pixel, Rgba::rgb_alpha(0xff000080), 255);
        assert_eq!(pixel, [128, 0, 0, 128]);
        // No coverage changes nothing.
        let mut pixel = [1, 2, 3, 4];
        blend(&mut pixel, Rgba::rgb(0xffffff), 0);
        assert_eq!(pixel, [1, 2, 3, 4]);
    }

    #[test]
    fn colors_are_painted_as_argb8888_little_endian() {
        // A color exchanged, painted in R, G, B, A order...
        let mut pixmap = Pixmap::new(2, 1).unwrap();
        let Rgba { r, g, b, a } = bgra(Rgba::rgb(0x112233));
        pixmap.fill(tiny_skia::Color::from_rgba8(r, g, b, a));
        let mut pixel = [0, 0, 0, 0];
        blend(&mut pixel, bgra(Rgba::rgb_alpha(0xff000080)), 255);
        pixmap.data_mut()[4..].copy_from_slice(&pixel);
        // ...reads back as the 32-bit ARGB values wl_shm expects.
        let first = u32::from_le_bytes(pixmap.data()[..4].try_into().unwrap());
        let second = u32::from_le_bytes(pixmap.data()[4..].try_into().unwrap());
        assert_eq!(first, 0xff11_2233);
        assert_eq!(second, 0x8080_0000, "half-transparent red, premultiplied");
    }

    /// A glyph cache that filled starts over at the next frame, so later text is cached too;
    /// what is painted doesn't change.
    #[test]
    fn a_full_glyph_cache_starts_over_at_the_next_frame() {
        use sighurt_api::geometry::WindowRect;
        use sighurt_api::ids::LayoutEpoch;

        let mut fonts = crate::text::tests::fonts();
        let rect = WindowRect {
            x: 0,
            y: 0,
            width: 64,
            height: 24,
        };
        let metrics = Metrics::new(
            LayoutEpoch::next(),
            rect,
            Scale::from_fractional(120).unwrap(),
        );
        let mut backend = CpuBackend::new(fonts.handle());
        let render = |scene: &Scene, backend: &mut CpuBackend| {
            let mut data = vec![0u8; 64 * 24 * 4];
            let buffer = PixelBuffer {
                data: &mut data,
                width: 64,
                height: 24,
                stride: 64 * 4,
            };
            let outcome = backend.render(SurfaceKey(7), &metrics, scene, Output::Pixels(buffer));
            assert_eq!(outcome, Ok(RenderOutcome::Submitted));
            data
        };
        let mut small = crate::Pen::new(rect);
        let line = fonts.line("Grüße", crate::TextStyle::SM);
        small.text(
            &line,
            (2.0, 2.0),
            Rgba::rgb(0xffffff),
            [0.0, 0.0, 64.0, 24.0],
        );
        let small = small.finish();
        let first = render(&small, &mut backend);
        // One frame of many glyphs: far more than the cache admits.
        let mut many = crate::Pen::new(rect);
        for size in 6..200 {
            let line = fonts.line(
                "abcdefghijklmnopqrstuvwxyz0123456789",
                crate::TextStyle::SM.at(size),
            );
            many.text(
                &line,
                (0.0, 0.0),
                Rgba::rgb(0xffffff),
                [0.0, 0.0, 64.0, 24.0],
            );
        }
        render(&many.finish(), &mut backend);
        assert!(backend.glyphs.full(), "{}", backend.glyphs.len());
        let resets = backend.stats().glyph_resets;
        // The next frame starts it over, and paints what the first did.
        backend.forget_frame(SurfaceKey(7));
        assert_eq!(render(&small, &mut backend), first);
        assert_eq!(backend.stats().glyph_resets, resets + 1);
        assert!(!backend.glyphs.full() && !backend.glyphs.is_empty());
    }
}
