//! What `page.hint image` makes of the bytes it fetched: a PNG for the clipboard.
//!
//! [`to_png`] takes the body of a picture's address (an HTTP response or a decoded `data:`
//! address) and its content type, if it had one, and gives a [`Picture`]: bytes that already are
//! a PNG ([`sighurt_core::permissions::is_png`]) pass through unchanged; JPEG, GIF (its first
//! frame) and WebP are decoded and encoded as a PNG with the `image` crate, under limits (at
//! most 16384 pixels a side, a 256 MiB allocation); the PNG made is at most
//! [`MAX_PASTE`](sighurt_api::services::MAX_PASTE) bytes, like every clipboard picture. Anything
//! else (SVG, AVIF, an HTML error page) fails with a reason that names its content type. The
//! kind of picture is read from its bytes, never from what the server said it was.
//!
//! Owns: the conversion and its limits. Must not own: fetching (the services' threads), the
//! clipboard, or telling the user (the session). Blocking and CPU-heavy: it runs on a service
//! thread, never on the owner loop.

use std::io::Cursor;

use image::{ImageFormat, ImageReader, Limits};
use sighurt_api::services::MAX_PASTE;
use sighurt_core::permissions::is_png;

/// The most pixels along either side of a picture that is decoded.
pub const MAX_SIDE: u32 = 16384;
/// The most memory decoding may allocate.
pub const MAX_ALLOC: u64 = 256 << 20;

/// A picture ready for the clipboard.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    /// A valid PNG of at most [`MAX_PASTE`] bytes.
    pub png: Vec<u8>,
    /// Its width in pixels.
    pub width: u32,
    /// Its height in pixels.
    pub height: u32,
}

/// The width and height an `IHDR` states, for bytes [`is_png`] accepted.
fn png_size(png: &[u8]) -> (u32, u32) {
    let at = |from: usize| u32::from_be_bytes(png[from..from + 4].try_into().expect("4 bytes"));
    (at(16), at(20))
}

/// A PNG of `body`, a picture the server (or a `data:` address) gave as `content_type`.
pub fn to_png(body: Vec<u8>, content_type: Option<&str>) -> Result<Picture, String> {
    let format = match image::guess_format(&body) {
        Ok(f @ (ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::Gif | ImageFormat::WebP)) => f,
        _ => return Err(not_a_picture(content_type)),
    };
    if format == ImageFormat::Png && is_png(&body) {
        let (width, height) = png_size(&body);
        return Ok(Picture {
            png: body,
            width,
            height,
        });
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_ALLOC);
    let mut reader = ImageReader::with_format(Cursor::new(&body), format);
    reader.limits(limits);
    let decoded = reader
        .decode()
        .map_err(|e| format!("the picture could not be read ({e})"))?;
    let mut png = Vec::new();
    decoded
        .write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
        .map_err(|e| format!("the picture could not be made a PNG ({e})"))?;
    if png.len() > MAX_PASTE {
        return Err("too large: its PNG is over 16 MiB".into());
    }
    Ok(Picture {
        png,
        width: decoded.width(),
        height: decoded.height(),
    })
}

/// The reason for something that is no picture sig can copy.
fn not_a_picture(content_type: Option<&str>) -> String {
    let kind = content_type
        .and_then(|t| t.split(';').next())
        .map(|t| t.trim().to_ascii_lowercase())
        .filter(|t| !t.is_empty() && t.len() <= 100 && t.chars().all(|c| c.is_ascii_graphic()));
    match kind {
        Some(kind) => format!("not a picture sig can copy ({kind})"),
        None => "not a picture sig can copy".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{DynamicImage, RgbImage};

    fn encoded(format: ImageFormat, width: u32, height: u32) -> Vec<u8> {
        let image = DynamicImage::ImageRgb8(RgbImage::from_fn(width, height, |x, y| {
            image::Rgb([(x * 7) as u8, (y * 9) as u8, 120])
        }));
        let mut bytes = Vec::new();
        image
            .write_to(&mut Cursor::new(&mut bytes), format)
            .expect("encodes");
        bytes
    }

    #[test]
    fn a_png_passes_through_byte_for_byte() {
        let png = encoded(ImageFormat::Png, 5, 3);
        let picture = to_png(png.clone(), Some("image/png")).unwrap();
        assert_eq!(picture.png, png);
        assert_eq!((picture.width, picture.height), (5, 3));
    }

    #[test]
    fn jpeg_gif_and_webp_become_a_png_of_their_size() {
        for (format, name) in [
            (ImageFormat::Jpeg, "image/jpeg"),
            (ImageFormat::Gif, "image/gif"),
            (ImageFormat::WebP, "image/webp"),
        ] {
            let bytes = encoded(format, 17, 9);
            let picture = to_png(bytes, Some(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!(is_png(&picture.png), "{name} is a PNG");
            assert_eq!((picture.width, picture.height), (17, 9), "{name}");
            let again = image::load_from_memory_with_format(&picture.png, ImageFormat::Png)
                .expect("decodes");
            assert_eq!((again.width(), again.height()), (17, 9), "{name}");
        }
    }

    #[test]
    fn the_kind_is_read_from_the_bytes_not_the_header() {
        let jpeg = encoded(ImageFormat::Jpeg, 4, 4);
        assert!(to_png(jpeg, Some("text/plain")).is_ok());
    }

    #[test]
    fn what_is_no_picture_fails_naming_its_type() {
        let svg = b"<svg xmlns='http://www.w3.org/2000/svg'/>".to_vec();
        assert_eq!(
            to_png(svg, Some("image/svg+xml; charset=utf-8")),
            Err("not a picture sig can copy (image/svg+xml)".into())
        );
        let page = b"<!doctype html><title>403</title>".to_vec();
        assert_eq!(
            to_png(page, Some("text/html")),
            Err("not a picture sig can copy (text/html)".into())
        );
        assert_eq!(
            to_png(Vec::new(), None),
            Err("not a picture sig can copy".into())
        );
    }

    #[test]
    fn a_picture_over_the_side_limit_is_refused() {
        let jpeg = encoded(ImageFormat::Jpeg, 8, 8);
        let mut tall = jpeg.clone();
        // SOF0 marker: FF C0, length, precision, height, width.
        let sof = tall
            .windows(2)
            .position(|w| w == [0xff, 0xc0])
            .expect("a baseline JPEG");
        tall[sof + 5..sof + 7].copy_from_slice(&20000u16.to_be_bytes());
        tall[sof + 7..sof + 9].copy_from_slice(&20000u16.to_be_bytes());
        let error = to_png(tall, Some("image/jpeg")).unwrap_err();
        assert!(error.contains("could not be read"), "{error}");
    }
}
