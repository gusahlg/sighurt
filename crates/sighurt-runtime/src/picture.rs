//! What `page.hint image` makes of the bytes it fetched: a PNG for the clipboard.
//!
//! [`to_png`] takes the body of a picture's address (an HTTP response or a decoded `data:`
//! address) and its content type, if it had one, and gives a [`Picture`]. Every picture is
//! decoded with the `image` crate, under limits: its header must state at most [`MAX_SIDE`]
//! pixels a side and [`MAX_PIXELS`] in all before anything is decoded, and the decoded picture
//! may take [`MAX_ALLOC`]. A WebP is a container: each picture inside it states a size of its
//! own, which its decoder allocates for before it compares it with the container's, so each
//! must be within the container's ([`webp_frames_within`]). A PNG that decodes passes through
//! unchanged, byte for byte; JPEG, GIF (its first frame) and WebP are encoded as a PNG, which is
//! refused when it would pass [`MAX_PASTE`](sighurt_api::services::MAX_PASTE) bytes, the bound
//! of every clipboard picture (the encoder compresses in memory before it writes, so that
//! bounds what is kept, not the work, which the pixel bound does). Anything else (SVG, AVIF, an
//! HTML error page) fails with a reason that names its content type. The kind of picture is
//! read from its bytes, never from what the server said it was.
//!
//! The decoders are third-party code fed a page's bytes. A panic of theirs is caught
//! ([`sighurt_core::guard`]) and is a failure of that picture. Their own working memory is not
//! under [`MAX_ALLOC`] (a progressive JPEG's coefficients are about as much again), which is
//! why the pixel bound is what it is: about half a gigabyte for a moment, at worst, for each
//! of the two pictures that may be converted at once.
//!
//! Owns: the conversion and its limits. Must not own: fetching (the services' threads), the
//! clipboard, or telling the user (the session). Blocking and CPU-heavy: it runs on a service
//! thread, never on the owner loop.

use std::io::{self, Cursor, Write};

use image::codecs::png::PngEncoder;
use image::{ImageFormat, ImageReader, Limits};
use sighurt_api::services::MAX_PASTE;
use sighurt_core::guard::guard;
use sighurt_core::permissions::is_png;

/// The most pixels along either side of a picture that is decoded.
pub const MAX_SIDE: u32 = 16384;
/// The most pixels of a picture that is decoded (a photograph of 32 megapixels).
pub const MAX_PIXELS: u64 = 32 << 20;
/// The most memory the decoded picture may take (16 bits a channel at [`MAX_PIXELS`]).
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

/// A PNG of `body`, a picture the server (or a `data:` address) gave as `content_type`.
pub fn to_png(body: Vec<u8>, content_type: Option<&str>) -> Result<Picture, String> {
    let format = match image::guess_format(&body) {
        Ok(f @ (ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::Gif | ImageFormat::WebP)) => f,
        _ => return Err(not_a_picture(content_type)),
    };
    match guard("reading a picture", || convert(&body, format)) {
        Ok(Ok((Some(png), width, height))) => Ok(Picture { png, width, height }),
        Ok(Ok((None, width, height))) => Ok(Picture {
            png: body,
            width,
            height,
        }),
        Ok(Err(reason)) => Err(reason),
        Err(_) => Err("the picture could not be read (its decoder failed)".into()),
    }
}

/// Decodes `body` under the limits and gives the PNG made of it and its size; `None` for a PNG
/// that decodes and is within [`MAX_PASTE`], which is its own PNG.
fn convert(body: &[u8], format: ImageFormat) -> Result<(Option<Vec<u8>>, u32, u32), String> {
    let reader = || {
        let mut limits = Limits::default();
        limits.max_image_width = Some(MAX_SIDE);
        limits.max_image_height = Some(MAX_SIDE);
        limits.max_alloc = Some(MAX_ALLOC);
        let mut reader = ImageReader::with_format(Cursor::new(body), format);
        reader.limits(limits);
        reader
    };
    let unread = |e| format!("the picture could not be read ({e})");
    // The header alone, read without the limits so that the reason can say the size.
    let header = ImageReader::with_format(Cursor::new(body), format);
    let (width, height) = header.into_dimensions().map_err(unread)?;
    let pixels = u64::from(width) * u64::from(height);
    if width > MAX_SIDE || height > MAX_SIDE || pixels > MAX_PIXELS {
        return Err(format!("too large: {width}×{height} pixels"));
    }
    if format == ImageFormat::WebP && !webp_frames_within(body, width, height) {
        return Err("the picture could not be read (a frame larger than the picture)".into());
    }
    let decoded = reader().decode().map_err(unread)?;
    let (width, height) = (decoded.width(), decoded.height());
    if format == ImageFormat::Png && is_png(body) && body.len() <= MAX_PASTE {
        return Ok((None, width, height));
    }
    let mut png = Capped {
        bytes: Vec::new(),
        over: false,
    };
    let written = decoded.write_with_encoder(PngEncoder::new(&mut png));
    if png.over {
        return Err("too large: its PNG is over 16 MiB".into());
    }
    written.map_err(|e| format!("the picture could not be made a PNG ({e})"))?;
    Ok((Some(png.bytes), width, height))
}

/// Whether every picture inside the WebP `body` states a size within `width` by `height`, the
/// container's own, which is already within the limits. The container is RIFF: chunks of a
/// four-letter name, a length and that many bytes, padded to an even length; `VP8 ` and `VP8L`
/// chunks are the pictures (lossy and lossless), and an animation's `ANMF` chunks hold chunks
/// of their own after 16 bytes. The lossy decoder allocates for the size in its own header
/// before that is compared with the container's, so a container of 1 × 1 around a header of
/// 16383 × 16383 would cost 400 MiB. A chunk too short to state a size is left to the decoder,
/// which fails on it.
fn webp_frames_within(body: &[u8], width: u32, height: u32) -> bool {
    fn chunks(mut data: &[u8], width: u32, height: u32) -> bool {
        while data.len() >= 8 {
            let length = u32::from_le_bytes([data[4], data[5], data[6], data[7]]) as usize;
            let payload = &data[8..data.len().min(8usize.saturating_add(length))];
            let within = match &data[..4] {
                // A key frame: 3 bytes of tag, the start code 9D 01 2A, then 14 bits each.
                b"VP8 " if payload.len() >= 10 => {
                    let w = u16::from_le_bytes([payload[6], payload[7]]) & 0x3fff;
                    let h = u16::from_le_bytes([payload[8], payload[9]]) & 0x3fff;
                    u32::from(w) <= width && u32::from(h) <= height
                }
                // The signature 2F, then the width and the height less one, 14 bits each.
                b"VP8L" if payload.len() >= 5 => {
                    let bits = u32::from_le_bytes([payload[1], payload[2], payload[3], payload[4]]);
                    (bits & 0x3fff) < width && ((bits >> 14) & 0x3fff) < height
                }
                b"ANMF" if payload.len() > 16 => chunks(&payload[16..], width, height),
                _ => true,
            };
            if !within {
                return false;
            }
            let next = 8usize.saturating_add(length).saturating_add(length & 1);
            data = &data[data.len().min(next)..];
        }
        true
    }
    // "RIFF", the file's length, "WEBP", then the chunks.
    body.len() < 12 || chunks(&body[12..], width, height)
}

/// A PNG being written, refused as soon as it would pass [`MAX_PASTE`].
struct Capped {
    bytes: Vec<u8>,
    over: bool,
}

impl Write for Capped {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.bytes.len() + buf.len() > MAX_PASTE {
            self.over = true;
            return Err(io::Error::other("over the clipboard's bound"));
        }
        self.bytes.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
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
        assert_eq!(error, "too large: 20000×20000 pixels");
        // Within the side limit, over the pixels: refused before anything is decoded.
        let mut wide = jpeg;
        wide[sof + 5..sof + 7].copy_from_slice(&8000u16.to_be_bytes());
        wide[sof + 7..sof + 9].copy_from_slice(&8000u16.to_be_bytes());
        let error = to_png(wide, Some("image/jpeg")).unwrap_err();
        assert_eq!(error, "too large: 8000×8000 pixels");
    }

    /// A chunk: its name, its length, its bytes, padded to an even length.
    fn chunk(name: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut bytes = name.to_vec();
        bytes.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        bytes.extend_from_slice(payload);
        if payload.len() % 2 == 1 {
            bytes.push(0);
        }
        bytes
    }

    /// A WebP container of `chunks`.
    fn webp(chunks: &[Vec<u8>]) -> Vec<u8> {
        let body: Vec<u8> = chunks.concat();
        let mut bytes = b"RIFF".to_vec();
        bytes.extend_from_slice(&(body.len() as u32 + 4).to_le_bytes());
        bytes.extend_from_slice(b"WEBP");
        bytes.extend_from_slice(&body);
        bytes
    }

    /// The header of a lossy picture of `width` by `height`: a key frame's tag, the start code
    /// and the size.
    fn lossy(width: u16, height: u16) -> Vec<u8> {
        let mut bytes = vec![0x10, 0x02, 0x00, 0x9d, 0x01, 0x2a];
        bytes.extend_from_slice(&width.to_le_bytes());
        bytes.extend_from_slice(&height.to_le_bytes());
        bytes
    }

    /// The header of a lossless picture of `width` by `height`.
    fn lossless(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = vec![0x2f];
        bytes.extend_from_slice(&((width - 1) | (height - 1) << 14).to_le_bytes());
        bytes
    }

    /// The extended container's first chunk: a canvas of `width` by `height`.
    fn canvas(width: u32, height: u32) -> Vec<u8> {
        let mut payload = vec![0, 0, 0, 0];
        payload.extend_from_slice(&(width - 1).to_le_bytes()[..3]);
        payload.extend_from_slice(&(height - 1).to_le_bytes()[..3]);
        chunk(b"VP8X", &payload)
    }

    #[test]
    fn a_webp_whose_inner_picture_is_larger_than_it_says_is_refused() {
        // A canvas of 4 × 4 around a lossy picture that says 16383 × 16383: its decoder would
        // allocate for the latter before comparing them.
        let huge = webp(&[canvas(4, 4), chunk(b"VP8 ", &lossy(16383, 16383))]);
        assert!(!webp_frames_within(&huge, 4, 4));
        assert_eq!(
            to_png(huge, Some("image/webp")),
            Err("the picture could not be read (a frame larger than the picture)".into())
        );
        // In an animation's frame too, lossy or lossless, and after a chunk of odd length.
        let mut frame = vec![0; 16];
        frame.extend_from_slice(&chunk(b"ALPH", &[0; 3]));
        frame.extend_from_slice(&chunk(b"VP8 ", &lossy(5, 4)));
        assert!(!webp_frames_within(
            &webp(&[canvas(4, 4), chunk(b"ANMF", &frame)]),
            4,
            4
        ));
        let odd = chunk(b"ICCP", &[0; 7]);
        assert!(!webp_frames_within(
            &webp(&[canvas(4, 4), odd, chunk(b"VP8L", &lossless(4, 5))]),
            4,
            4
        ));
        // What fits passes, and so does what is too short to say (the decoder's to fail on).
        let mut frame = vec![0; 16];
        frame.extend_from_slice(&chunk(b"VP8 ", &lossy(4, 4)));
        assert!(webp_frames_within(
            &webp(&[
                canvas(4, 4),
                chunk(b"ANMF", &frame),
                chunk(b"VP8L", &lossless(4, 4))
            ]),
            4,
            4
        ));
        assert!(webp_frames_within(
            &webp(&[canvas(4, 4), chunk(b"VP8 ", &[0; 4])]),
            4,
            4
        ));
        // A length that runs past the end, or would overflow, ends the walk.
        let mut cut = webp(&[canvas(4, 4)]);
        cut.extend_from_slice(b"VP8 \xff\xff\xff\xff");
        assert!(webp_frames_within(&cut, 4, 4));
        // The encoder's own WebP (lossless) is within its size.
        let real = encoded(ImageFormat::WebP, 17, 9);
        assert!(webp_frames_within(&real, 17, 9));
        assert!(!webp_frames_within(&real, 16, 9));
    }

    #[test]
    fn a_png_that_does_not_decode_does_not_pass_through() {
        let png = encoded(ImageFormat::Png, 40, 40);
        assert!(is_png(&png));
        // Its header alone, and the whole of it with its picture data damaged.
        let header = png[..33].to_vec();
        assert!(to_png(header, Some("image/png")).is_err());
        let mut damaged = png.clone();
        let middle = damaged.len() / 2;
        for byte in &mut damaged[middle..middle + 8] {
            *byte ^= 0xff;
        }
        assert!(to_png(damaged, Some("image/png")).is_err());
        assert!(to_png(png, Some("image/png")).is_ok());
    }

    #[test]
    fn a_png_made_is_abandoned_past_the_clipboards_bound() {
        let mut png = Capped {
            bytes: Vec::new(),
            over: false,
        };
        assert!(png.write_all(&vec![0; MAX_PASTE]).is_ok());
        assert!(png.write_all(&[0]).is_err());
        assert!(png.over && png.bytes.len() == MAX_PASTE);
    }
}
