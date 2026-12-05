//! Kitty graphics protocol encoder.
//!
//! Owns: the escape sequences that show one CPU frame in a rectangle of cells,
//! the bytes that delete that image, and, for tmux, the passthrough wrapping and
//! the Unicode placeholder cells. Must not own: the terminal, the grid, or when a
//! frame is allowed. The caller writes the bytes through the terminal's bounded
//! output.
//!
//! The frame is [`sighurt_api::present::Frame`]: premultiplied B, G, R, A, top
//! row first. The encoder un-premultiplies into straight RGBA (`f=32`),
//! zlib-compresses it at the fastest level (`o=z`) and splits the base64 into chunks of
//! [`CHUNK_BYTES`]. The first chunk places the image (`a=T`) so it scales to
//! the cell rectangle (`c`, `r`); later chunks finish the transmit (`m=1` then
//! `m=0`). `q=2` asks the terminal not to reply. The cursor is saved, moved to
//! the cell origin, and restored; `C=1` keeps the placement from moving it.
//! Transmitting again with the same image id replaces the pixels. Hide the
//! image with [`delete`] (`a=d,d=I`).
//!
//! Inside tmux, [`encode_tmux`] sends the same chunks as a virtual placement
//! (`U=1`, no cursor movement), all of them in one tmux DCS passthrough
//! (`ESC P tmux ;`, every ESC doubled, `ESC \`; [`wrap_tmux`] for one sequence). tmux
//! hands a passthrough to the outer terminal in one piece when it reads its end, so a
//! transfer in one passthrough reaches the terminal whole, never interleaved with another
//! pane's (the kitty protocol needs one upload finished before the next command). tmux
//! drops a passthrough longer than its input buffer (`input-buffer-size`, at least 1 MiB):
//! a transfer longer than [`TMUX_PASSTHROUGH_MAX`] goes in as few as fit, and only between
//! those can another pane's graphics come in. The
//! image is then shown by cells that hold U+10EEEE, a row and a column
//! diacritic, and the image id's low byte as a 256-colour foreground and its
//! high byte as a third diacritic ([`placeholders`]); tmux redraws those cells
//! like text, so the image follows the pane. In that mode an id is what
//! [`tmux_image_id`] gives: 65 535 of them. Such an image is deleted by its id
//! alone ([`delete`] in [`wrap_tmux`]): `d=A` never deletes a virtual
//! placement, and would delete the ordinary placements other programs in the
//! outer terminal show.

use std::cell::RefCell;
use std::fmt;
use std::io::{self, Write};

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use flate2::write::ZlibEncoder;
use flate2::Compression;
use sighurt_api::present::Frame;

/// Base64 payload bytes in one APC chunk.
pub const CHUNK_BYTES: usize = 4096;

/// The most pixels one encode will accept. The terminal graphics bound.
pub const MAX_PIXELS: u64 = 8_000_000;

/// Where the image sits, in 0-based cells. The image scales to `columns` by `rows`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellRect {
    /// Left column.
    pub column: u16,
    /// Top row.
    pub row: u16,
    /// Width in cells.
    pub columns: u16,
    /// Height in cells.
    pub rows: u16,
}

/// Why a frame was not encoded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The image id was 0, which kitty treats as "no id", or, for tmux, not one placeholder
    /// cells can name ([`tmux_image_id`]).
    ImageId,
    /// The frame or the cell rectangle has a zero side.
    Empty,
    /// More than [`MAX_PIXELS`].
    TooManyPixels {
        /// Pixels in the frame.
        pixels: u64,
    },
    /// `stride` or `pixels` does not cover the frame.
    BadFrame(&'static str),
    /// A placeholder rectangle is wider or taller than [`MAX_PLACEHOLDER_CELLS`].
    TooManyCells {
        /// Columns asked for.
        columns: u16,
        /// Rows asked for.
        rows: u16,
    },
    /// The escape sequences would exceed the caller's cap.
    TooLarge {
        /// Bytes the encode would have produced.
        bytes: usize,
        /// The cap the caller passed.
        max: usize,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ImageId => write!(f, "kitty image id is 0, or not one tmux's cells can name"),
            Self::Empty => write!(f, "kitty frame or cell rectangle is empty"),
            Self::TooManyPixels { pixels } => {
                write!(f, "kitty frame has {pixels} pixels, above {MAX_PIXELS}")
            }
            Self::BadFrame(reason) => write!(f, "kitty frame is incomplete: {reason}"),
            Self::TooManyCells { columns, rows } => write!(
                f,
                "kitty placeholders are {columns} by {rows} cells, above {MAX_PLACEHOLDER_CELLS}"
            ),
            Self::TooLarge { bytes, max } => {
                write!(f, "kitty encode is {bytes} bytes, above the cap of {max}")
            }
        }
    }
}

impl std::error::Error for Error {}

/// Encode `frame` as the escape sequences that show it at `place` under `image_id`.
///
/// `max_bytes` bounds the returned vec. A frame that does not fit is refused
/// whole, so the writer never sends a partial image. Scratch buffers live in a
/// thread-local [`Encoder`] and are reused across frames. The encode stops as
/// soon as the output would pass `max_bytes`.
pub fn encode(
    frame: &Frame<'_>,
    image_id: u32,
    place: CellRect,
    max_bytes: usize,
) -> Result<Vec<u8>, Error> {
    LOCAL.with(|encoder| {
        encoder
            .borrow_mut()
            .encode(frame, image_id, place, max_bytes)
    })
}

/// [`encode`] for use inside tmux: a virtual placement (`U=1`) with no cursor movement, its
/// chunks in one tmux DCS passthrough (more only past [`TMUX_PASSTHROUGH_MAX`]). The image is
/// shown by [`placeholders`].
///
/// Same validation, chunking and streaming as [`encode`], through the same thread-local encoder.
/// `max_bytes` bounds the wrapped output. `image_id` must be one [`tmux_image_id`] gives,
/// because the placeholder cells carry it (a 256-colour foreground and a third diacritic);
/// anything else is [`Error::ImageId`].
pub fn encode_tmux(
    frame: &Frame<'_>,
    image_id: u32,
    place: CellRect,
    max_bytes: usize,
) -> Result<Vec<u8>, Error> {
    LOCAL.with(|encoder| {
        encoder
            .borrow_mut()
            .encode_tmux(frame, image_id, place, max_bytes)
    })
}

/// The z-index that puts an image below the cells that have a background colour, and so below
/// the text: the first value under `i32::MIN / 2` (kitty's graphics protocol, "z-index").
/// Cells with the default background show the image through them.
const BELOW_BACKGROUNDS: &str = "z=-1073741825,";

/// [`encode`]'s bytes with the image placed below the cells that have a background, instead
/// of over every cell (z-index 0, kitty's default, which hides text written on it). Hint
/// labels are cells with a yellow background, so the page picture shows through the rest of
/// the page rows and the labels show over it. The z-index is a key of the first chunk's
/// control data (`a=T,...`); the bytes are returned as they were if it is not found. Not for
/// [`encode_tmux`]: its image is shown by text cells already.
pub fn below_backgrounds(mut bytes: Vec<u8>) -> Vec<u8> {
    const HEAD: &[u8] = b"a=T,";
    if let Some(at) = bytes.windows(HEAD.len()).position(|w| w == HEAD) {
        let at = at + HEAD.len();
        bytes.splice(at..at, BELOW_BACKGROUNDS.bytes());
    }
    bytes
}

thread_local! {
    static LOCAL: RefCell<Encoder> = RefCell::new(Encoder::new());
}

/// RGBA rows converted per write into the compressor. Kept across frames.
const ROW_CHUNK: usize = 32 * 1024;
/// zlib's level: the fastest. A 1920×1040 page took 3.0 ms to compress at level 1 and 15.9 ms
/// at the default level 6 (miniz_oxide, release, this desktop, 15 November 2026), for 1.85
/// times the bytes (222 KB of base64 against 120 KB), which a terminal on the same machine
/// parses in a fraction of a millisecond; the encode runs on the owner thread, where it held
/// back input.
const LEVEL: Compression = Compression::fast();
/// `ZlibEncoder`'s own buffer. Counted in [`Encoder::scratch_bytes`].
const ZLIB_SCRATCH: usize = 32 * 1024;

/// Reused buffers for [`encode`]. One encoder per thread is enough: `encode`
/// keeps its own and calls this.
pub struct Encoder {
    zlib: ZlibEncoder<Sink>,
    row: Vec<u8>,
    /// Set after a frame leaves the compressor ready for the next one.
    clean: bool,
}

impl Encoder {
    /// An encoder with empty scratch buffers.
    pub fn new() -> Self {
        Self {
            zlib: ZlibEncoder::new(Sink::new(), LEVEL),
            row: Vec::with_capacity(ROW_CHUNK),
            clean: true,
        }
    }

    /// Bytes retained for the next frame, not counting a returned image.
    ///
    /// Includes the compressor's fixed buffer. It does not include the
    /// caller's pixels.
    pub fn scratch_bytes(&self) -> usize {
        self.row.capacity() + self.zlib.get_ref().scratch() + ZLIB_SCRATCH
    }

    /// [`encode`] on this encoder's buffers.
    pub fn encode(
        &mut self,
        frame: &Frame<'_>,
        image_id: u32,
        place: CellRect,
        max_bytes: usize,
    ) -> Result<Vec<u8>, Error> {
        self.run(false, frame, image_id, place, max_bytes)
    }

    /// [`encode_tmux`] on this encoder's buffers.
    pub fn encode_tmux(
        &mut self,
        frame: &Frame<'_>,
        image_id: u32,
        place: CellRect,
        max_bytes: usize,
    ) -> Result<Vec<u8>, Error> {
        if !names_tmux_image(image_id) {
            return Err(Error::ImageId);
        }
        self.run(true, frame, image_id, place, max_bytes)
    }

    fn run(
        &mut self,
        tmux: bool,
        frame: &Frame<'_>,
        image_id: u32,
        place: CellRect,
        max_bytes: usize,
    ) -> Result<Vec<u8>, Error> {
        validate(frame, image_id, place)?;
        if !self.clean {
            self.recreate();
        }
        self.clean = false;
        let width = frame.size.width;
        let height = frame.size.height;
        self.zlib
            .get_mut()
            .begin_mode(tmux, width, height, image_id, place, max_bytes);
        if self.zlib.get_mut().over {
            let produced = self.zlib.get_mut().produced;
            self.recreate();
            return Err(Error::TooLarge {
                bytes: produced.max(max_bytes.saturating_add(1)),
                max: max_bytes,
            });
        }
        if self.write_pixels(frame).is_err() {
            let over = self.zlib.get_mut().over;
            let produced = self.zlib.get_mut().produced;
            self.recreate();
            if over {
                return Err(Error::TooLarge {
                    bytes: produced.max(max_bytes.saturating_add(1)),
                    max: max_bytes,
                });
            }
            return Err(Error::BadFrame("zlib"));
        }
        if self.zlib.try_finish().is_err() {
            let over = self.zlib.get_mut().over;
            let produced = self.zlib.get_mut().produced;
            self.recreate();
            if over {
                return Err(Error::TooLarge {
                    bytes: produced.max(max_bytes.saturating_add(1)),
                    max: max_bytes,
                });
            }
            return Err(Error::BadFrame("zlib"));
        }
        self.zlib.get_mut().finish_apc();
        if self.zlib.get_mut().over {
            let produced = self.zlib.get_mut().produced;
            self.recreate();
            return Err(Error::TooLarge {
                bytes: produced.max(max_bytes.saturating_add(1)),
                max: max_bytes,
            });
        }
        let out = std::mem::take(&mut self.zlib.get_mut().out);
        self.recycle();
        Ok(out)
    }

    fn write_pixels(&mut self, frame: &Frame<'_>) -> io::Result<()> {
        let row_bytes = usize::try_from(frame.size.width).unwrap_or(0) * 4;
        let height = usize::try_from(frame.size.height).unwrap_or(0);
        if self.row.len() != ROW_CHUNK {
            self.row.resize(ROW_CHUNK, 0);
        }
        if frame.stride == row_bytes {
            let total = row_bytes * height;
            let pixels = &frame.pixels[..total];
            let mut offset = 0;
            while offset < total {
                let n = (total - offset).min(ROW_CHUNK);
                convert(&pixels[offset..offset + n], &mut self.row[..n]);
                self.zlib.write_all(&self.row[..n])?;
                offset += n;
            }
            return Ok(());
        }
        for row in 0..height {
            let start = row * frame.stride;
            let pixels = &frame.pixels[start..start + row_bytes];
            let mut offset = 0;
            while offset < pixels.len() {
                let mut n = (pixels.len() - offset).min(self.row.len());
                n -= n % 4;
                convert(&pixels[offset..offset + n], &mut self.row[..n]);
                self.zlib.write_all(&self.row[..n])?;
                offset += n;
            }
        }
        Ok(())
    }

    /// Keep the base64 scratch and reset the compressor for the next frame.
    fn recycle(&mut self) {
        let sink = self.zlib.get_mut();
        let mut b64 = std::mem::take(&mut sink.b64);
        let mut held = std::mem::take(&mut sink.held);
        b64.clear();
        held.clear();
        if self
            .zlib
            .reset(Sink::with_scratch(b64, held, false))
            .is_err()
        {
            self.recreate();
            return;
        }
        self.clean = true;
    }

    fn recreate(&mut self) {
        let (b64, held) = {
            let sink = self.zlib.get_mut();
            let mut b64 = std::mem::take(&mut sink.b64);
            let mut held = std::mem::take(&mut sink.held);
            b64.clear();
            held.clear();
            (b64, held)
        };
        self.zlib = ZlibEncoder::new(Sink::with_scratch(b64, held, false), LEVEL);
        self.clean = true;
    }
}

impl Default for Encoder {
    fn default() -> Self {
        Self::new()
    }
}

fn validate(frame: &Frame<'_>, image_id: u32, place: CellRect) -> Result<(), Error> {
    if image_id == 0 {
        return Err(Error::ImageId);
    }
    let width = frame.size.width;
    let height = frame.size.height;
    if width == 0 || height == 0 || place.columns == 0 || place.rows == 0 {
        return Err(Error::Empty);
    }
    let pixels = u64::from(width) * u64::from(height);
    if pixels > MAX_PIXELS {
        return Err(Error::TooManyPixels { pixels });
    }
    let row_bytes = usize::try_from(width)
        .ok()
        .and_then(|width| width.checked_mul(4))
        .ok_or(Error::BadFrame("width overflows"))?;
    if frame.stride < row_bytes {
        return Err(Error::BadFrame("stride shorter than the row"));
    }
    let need = frame
        .stride
        .checked_mul(usize::try_from(height).unwrap_or(usize::MAX))
        .ok_or(Error::BadFrame("frame overflows"))?;
    if frame.pixels.len() < need {
        return Err(Error::BadFrame("pixels shorter than stride times height"));
    }
    Ok(())
}

/// Compressed bytes in, capped APC bytes out. The compressor writes here.
struct Sink {
    out: Vec<u8>,
    max: usize,
    produced: usize,
    over: bool,
    b64: Vec<u8>,
    held: Vec<u8>,
    has_held: bool,
    group: [u8; 3],
    group_len: usize,
    first: bool,
    width: u32,
    height: u32,
    image_id: u32,
    columns: u16,
    rows: u16,
    /// Virtual placement, the chunks in tmux's passthrough, no cursor movement.
    tmux: bool,
    /// The bytes tmux keeps of the open passthrough (`tmux;` and the content, ESCs single),
    /// or `None` when none is open.
    tmux_open: Option<usize>,
}

impl Sink {
    fn new() -> Self {
        Self::with_scratch(Vec::new(), Vec::new(), false)
    }

    fn with_scratch(b64: Vec<u8>, held: Vec<u8>, has_held: bool) -> Self {
        Self {
            out: Vec::new(),
            max: 0,
            produced: 0,
            over: false,
            b64,
            held,
            has_held,
            group: [0; 3],
            group_len: 0,
            first: true,
            width: 0,
            height: 0,
            image_id: 0,
            columns: 0,
            rows: 0,
            tmux: false,
            tmux_open: None,
        }
    }

    fn scratch(&self) -> usize {
        self.out.capacity() + self.b64.capacity() + self.held.capacity()
    }

    #[cfg(test)]
    fn begin(&mut self, width: u32, height: u32, image_id: u32, place: CellRect, max: usize) {
        self.begin_mode(false, width, height, image_id, place, max);
    }

    fn begin_mode(
        &mut self,
        tmux: bool,
        width: u32,
        height: u32,
        image_id: u32,
        place: CellRect,
        max: usize,
    ) {
        self.tmux = tmux;
        self.tmux_open = None;
        self.out.clear();
        self.max = max;
        self.produced = 0;
        self.over = false;
        self.b64.clear();
        self.held.clear();
        self.has_held = false;
        self.group_len = 0;
        self.first = true;
        self.width = width;
        self.height = height;
        self.image_id = image_id;
        self.columns = place.columns;
        self.rows = place.rows;
        let hint = (usize::try_from(width)
            .unwrap_or(0)
            .saturating_mul(usize::try_from(height).unwrap_or(0))
            / 8)
        .clamp(1024, 262_144)
        .min(max);
        if self.out.capacity() < hint {
            self.out.reserve(hint - self.out.len());
        }
        if tmux {
            return;
        }
        let cursor = cursor_to(place.column, place.row);
        if cursor.len() > max {
            self.produced = cursor.len();
            self.over = true;
            return;
        }
        self.out.extend_from_slice(&cursor);
        self.produced = self.out.len();
    }

    fn absorb(&mut self, mut data: &[u8]) {
        if self.group_len > 0 {
            let need = 3 - self.group_len;
            let take = need.min(data.len());
            self.group[self.group_len..self.group_len + take].copy_from_slice(&data[..take]);
            self.group_len += take;
            data = &data[take..];
            if self.group_len < 3 {
                return;
            }
            let group = self.group;
            self.group_len = 0;
            self.encode_group(&group);
            if self.over {
                return;
            }
        }
        while data.len() >= 3 && !self.over {
            let room_chars = CHUNK_BYTES.saturating_sub(self.b64.len());
            let room_bytes = (room_chars / 4) * 3;
            if room_bytes == 0 {
                self.seal_chunk();
                continue;
            }
            let n = if data.len() >= room_bytes {
                room_bytes
            } else {
                data.len() - data.len() % 3
            };
            if n == 0 {
                self.seal_chunk();
                continue;
            }
            let start = self.b64.len();
            self.b64.resize(start + n / 3 * 4, 0);
            let written = STANDARD
                .encode_slice(&data[..n], &mut self.b64[start..])
                .expect("base64 of a multiple of 3 bytes fits");
            self.b64.truncate(start + written);
            data = &data[n..];
            if self.b64.len() >= CHUNK_BYTES {
                self.seal_chunk();
            }
        }
        if !data.is_empty() && !self.over {
            self.group[..data.len()].copy_from_slice(data);
            self.group_len = data.len();
        }
    }

    fn encode_group(&mut self, group: &[u8; 3]) {
        if self.b64.len() + 4 > CHUNK_BYTES {
            self.seal_chunk();
            if self.over {
                return;
            }
        }
        let start = self.b64.len();
        self.b64.resize(start + 4, 0);
        let written = STANDARD
            .encode_slice(group, &mut self.b64[start..])
            .expect("one base64 group is 4 bytes");
        debug_assert_eq!(written, 4);
        if self.b64.len() >= CHUNK_BYTES {
            self.seal_chunk();
        }
    }

    fn seal_chunk(&mut self) {
        if self.b64.len() < CHUNK_BYTES || self.over {
            return;
        }
        if self.has_held {
            let chunk = std::mem::take(&mut self.held);
            self.emit(&chunk, true);
            self.held = std::mem::take(&mut self.b64);
            self.b64 = chunk;
            self.b64.clear();
            self.has_held = true;
            return;
        }
        self.held = std::mem::take(&mut self.b64);
        self.has_held = true;
    }

    fn finish_apc(&mut self) {
        if self.over {
            return;
        }
        if self.group_len > 0 {
            // Padding is 4 characters. A chunk that is already full has to be
            // sealed first: appending here used to emit 4100 payload bytes
            // when a 3072-byte group landed on the 4096 boundary and one
            // input byte was still waiting.
            if self.b64.len() + 4 > CHUNK_BYTES {
                self.seal_chunk();
            }
            if self.over {
                return;
            }
            let mut tmp = [0u8; 4];
            let written = STANDARD
                .encode_slice(&self.group[..self.group_len], &mut tmp)
                .expect("base64 tail fits in 4 bytes");
            self.b64.extend_from_slice(&tmp[..written]);
            self.group_len = 0;
        }
        let held = std::mem::take(&mut self.held);
        let tail = std::mem::take(&mut self.b64);
        let has_held = self.has_held;
        self.has_held = false;
        if has_held && tail.is_empty() {
            self.emit(&held, false);
        } else if has_held {
            self.emit(&held, true);
            if !self.over {
                self.emit(&tail, false);
            }
        } else {
            self.emit(&tail, false);
        }
        self.held = held;
        self.b64 = tail;
        self.held.clear();
        self.b64.clear();
    }

    fn emit(&mut self, b64: &[u8], more: bool) {
        if self.over {
            return;
        }
        let more_flag = if more { '1' } else { '0' };
        let mut header_buf = [0u8; 128];
        let control: &[u8] = if self.first {
            self.first = false;
            let mut cursor = io::Cursor::new(&mut header_buf[..]);
            if self.tmux {
                write!(
                    cursor,
                    "a=T,U=1,f=32,o=z,t=d,s={},v={},i={},c={},r={},q=2,m={more_flag}",
                    self.width, self.height, self.image_id, self.columns, self.rows
                )
                .expect("kitty header fits in 128 bytes");
            } else {
                write!(
                    cursor,
                    "a=T,f=32,o=z,t=d,s={},v={},i={},c={},r={},C=1,q=2,m={more_flag}",
                    self.width, self.height, self.image_id, self.columns, self.rows
                )
                .expect("kitty header fits in 128 bytes");
            }
            let len = cursor.position() as usize;
            &header_buf[..len]
        } else if more {
            b"q=2,m=1"
        } else {
            b"q=2,m=0"
        };
        // `ESC _ G` + control + `;` + payload + `ESC \`, and `ESC [ u` on the last chunk. In
        // tmux the two ESC bytes are doubled, the first chunk opens the passthrough
        // (`ESC P tmux ;`) and the last closes it (`ESC \`); a chunk that would take the
        // passthrough past what tmux keeps closes it and opens another first.
        let add = 3 + control.len() + 1 + b64.len() + 2;
        let (mut wrap, tail) = if self.tmux {
            (2, if more { 0 } else { TMUX_CLOSE.len() })
        } else {
            (0, if more { 0 } else { 3 })
        };
        let reopen = self
            .tmux_open
            .is_some_and(|kept| kept + add > TMUX_PASSTHROUGH_MAX);
        if self.tmux && (self.tmux_open.is_none() || reopen) {
            wrap += TMUX_OPEN.len() + if reopen { TMUX_CLOSE.len() } else { 0 };
        }
        if self.out.len() + add + wrap + tail > self.max {
            self.produced = self.out.len() + add + wrap + tail;
            self.over = true;
            return;
        }
        if self.tmux {
            if reopen {
                self.out.extend_from_slice(TMUX_CLOSE);
                self.tmux_open = None;
            }
            if self.tmux_open.is_none() {
                self.out.extend_from_slice(TMUX_OPEN);
                self.tmux_open = Some(b"tmux;".len());
            }
            self.tmux_open = self.tmux_open.map(|kept| kept + add);
            self.out.extend_from_slice(b"\x1b\x1b_G");
        } else {
            self.out.extend_from_slice(b"\x1b_G");
        }
        self.out.extend_from_slice(control);
        self.out.push(b';');
        self.out.extend_from_slice(b64);
        if self.tmux {
            self.out.extend_from_slice(b"\x1b\x1b\\");
            if !more {
                self.out.extend_from_slice(TMUX_CLOSE);
                self.tmux_open = None;
            }
        } else {
            self.out.extend_from_slice(b"\x1b\\");
        }
        if !more && !self.tmux {
            self.out.extend_from_slice(b"\x1b[u");
        }
        self.produced = self.out.len();
    }
}

impl Write for Sink {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if self.over {
            return Err(io::Error::new(
                io::ErrorKind::QuotaExceeded,
                "kitty encode is over the cap",
            ));
        }
        self.absorb(data);
        if self.over {
            return Err(io::Error::new(
                io::ErrorKind::QuotaExceeded,
                "kitty encode is over the cap",
            ));
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Delete the image `image_id` and its placements (`a=d,d=I`). `q=2` suppresses the reply.
pub fn delete(image_id: u32) -> Vec<u8> {
    format!("\x1b_Ga=d,d=I,i={image_id},q=2\x1b\\").into_bytes()
}

/// What opens tmux's passthrough: `ESC P tmux ;`.
const TMUX_OPEN: &[u8] = b"\x1bPtmux;";
/// What closes it: the string terminator `ESC \`.
const TMUX_CLOSE: &[u8] = b"\x1b\\";
/// The most bytes one passthrough of [`encode_tmux`] gives tmux to keep (`tmux;` and the
/// content with its ESCs single). tmux 3.8 keeps at most `input-buffer-size` (1 MiB, which is
/// also the least it can be set to) less one byte of a sequence and drops a longer one whole;
/// a page less is room to spare.
pub const TMUX_PASSTHROUGH_MAX: usize = 1024 * 1024 - 4096;

/// The image id placeholder cells name with the number `number` (1 to 65 535): its low byte
/// is the cells' 256-colour foreground, its high byte their third diacritic, which kitty reads
/// as the id's most significant byte. Under 256 the id is the number, and the cells carry no
/// third diacritic. A truecolour foreground would carry 24 bits, but tmux turns it into one of
/// 256 colours when it does not know the outer terminal has truecolour.
pub fn tmux_image_id(number: u16) -> Option<u32> {
    let [high, low] = number.to_be_bytes();
    (number != 0).then_some(u32::from(low) | u32::from(high) << 24)
}

/// Whether placeholder cells can name `image_id`: one [`tmux_image_id`] gives.
fn names_tmux_image(image_id: u32) -> bool {
    image_id != 0 && image_id & 0x00ff_ff00 == 0
}

/// Wrap one escape sequence in tmux's DCS passthrough: `ESC P tmux ;`, the sequence with every
/// ESC doubled, then `ESC \`.
pub fn wrap_tmux(sequence: &[u8]) -> Vec<u8> {
    let escapes = sequence.iter().filter(|byte| **byte == 0x1b).count();
    let mut out = Vec::with_capacity(TMUX_OPEN.len() + sequence.len() + escapes + TMUX_CLOSE.len());
    out.extend_from_slice(TMUX_OPEN);
    for &byte in sequence {
        if byte == 0x1b {
            out.push(0x1b);
        }
        out.push(byte);
    }
    out.extend_from_slice(TMUX_CLOSE);
    out
}

/// How many rows or columns the placeholder diacritics can number.
pub const MAX_PLACEHOLDER_CELLS: u16 = 297;

/// Kitty's `rowcolumn-diacritics.txt`: the n-th entry stands for row or column n.
const DIACRITICS: [char; 297] = [
    '\u{0305}',
    '\u{030D}',
    '\u{030E}',
    '\u{0310}',
    '\u{0312}',
    '\u{033D}',
    '\u{033E}',
    '\u{033F}',
    '\u{0346}',
    '\u{034A}',
    '\u{034B}',
    '\u{034C}',
    '\u{0350}',
    '\u{0351}',
    '\u{0352}',
    '\u{0357}',
    '\u{035B}',
    '\u{0363}',
    '\u{0364}',
    '\u{0365}',
    '\u{0366}',
    '\u{0367}',
    '\u{0368}',
    '\u{0369}',
    '\u{036A}',
    '\u{036B}',
    '\u{036C}',
    '\u{036D}',
    '\u{036E}',
    '\u{036F}',
    '\u{0483}',
    '\u{0484}',
    '\u{0485}',
    '\u{0486}',
    '\u{0487}',
    '\u{0592}',
    '\u{0593}',
    '\u{0594}',
    '\u{0595}',
    '\u{0597}',
    '\u{0598}',
    '\u{0599}',
    '\u{059C}',
    '\u{059D}',
    '\u{059E}',
    '\u{059F}',
    '\u{05A0}',
    '\u{05A1}',
    '\u{05A8}',
    '\u{05A9}',
    '\u{05AB}',
    '\u{05AC}',
    '\u{05AF}',
    '\u{05C4}',
    '\u{0610}',
    '\u{0611}',
    '\u{0612}',
    '\u{0613}',
    '\u{0614}',
    '\u{0615}',
    '\u{0616}',
    '\u{0617}',
    '\u{0657}',
    '\u{0658}',
    '\u{0659}',
    '\u{065A}',
    '\u{065B}',
    '\u{065D}',
    '\u{065E}',
    '\u{06D6}',
    '\u{06D7}',
    '\u{06D8}',
    '\u{06D9}',
    '\u{06DA}',
    '\u{06DB}',
    '\u{06DC}',
    '\u{06DF}',
    '\u{06E0}',
    '\u{06E1}',
    '\u{06E2}',
    '\u{06E4}',
    '\u{06E7}',
    '\u{06E8}',
    '\u{06EB}',
    '\u{06EC}',
    '\u{0730}',
    '\u{0732}',
    '\u{0733}',
    '\u{0735}',
    '\u{0736}',
    '\u{073A}',
    '\u{073D}',
    '\u{073F}',
    '\u{0740}',
    '\u{0741}',
    '\u{0743}',
    '\u{0745}',
    '\u{0747}',
    '\u{0749}',
    '\u{074A}',
    '\u{07EB}',
    '\u{07EC}',
    '\u{07ED}',
    '\u{07EE}',
    '\u{07EF}',
    '\u{07F0}',
    '\u{07F1}',
    '\u{07F3}',
    '\u{0816}',
    '\u{0817}',
    '\u{0818}',
    '\u{0819}',
    '\u{081B}',
    '\u{081C}',
    '\u{081D}',
    '\u{081E}',
    '\u{081F}',
    '\u{0820}',
    '\u{0821}',
    '\u{0822}',
    '\u{0823}',
    '\u{0825}',
    '\u{0826}',
    '\u{0827}',
    '\u{0829}',
    '\u{082A}',
    '\u{082B}',
    '\u{082C}',
    '\u{082D}',
    '\u{0951}',
    '\u{0953}',
    '\u{0954}',
    '\u{0F82}',
    '\u{0F83}',
    '\u{0F86}',
    '\u{0F87}',
    '\u{135D}',
    '\u{135E}',
    '\u{135F}',
    '\u{17DD}',
    '\u{193A}',
    '\u{1A17}',
    '\u{1A75}',
    '\u{1A76}',
    '\u{1A77}',
    '\u{1A78}',
    '\u{1A79}',
    '\u{1A7A}',
    '\u{1A7B}',
    '\u{1A7C}',
    '\u{1B6B}',
    '\u{1B6D}',
    '\u{1B6E}',
    '\u{1B6F}',
    '\u{1B70}',
    '\u{1B71}',
    '\u{1B72}',
    '\u{1B73}',
    '\u{1CD0}',
    '\u{1CD1}',
    '\u{1CD2}',
    '\u{1CDA}',
    '\u{1CDB}',
    '\u{1CE0}',
    '\u{1DC0}',
    '\u{1DC1}',
    '\u{1DC3}',
    '\u{1DC4}',
    '\u{1DC5}',
    '\u{1DC6}',
    '\u{1DC7}',
    '\u{1DC8}',
    '\u{1DC9}',
    '\u{1DCB}',
    '\u{1DCC}',
    '\u{1DD1}',
    '\u{1DD2}',
    '\u{1DD3}',
    '\u{1DD4}',
    '\u{1DD5}',
    '\u{1DD6}',
    '\u{1DD7}',
    '\u{1DD8}',
    '\u{1DD9}',
    '\u{1DDA}',
    '\u{1DDB}',
    '\u{1DDC}',
    '\u{1DDD}',
    '\u{1DDE}',
    '\u{1DDF}',
    '\u{1DE0}',
    '\u{1DE1}',
    '\u{1DE2}',
    '\u{1DE3}',
    '\u{1DE4}',
    '\u{1DE5}',
    '\u{1DE6}',
    '\u{1DFE}',
    '\u{20D0}',
    '\u{20D1}',
    '\u{20D4}',
    '\u{20D5}',
    '\u{20D6}',
    '\u{20D7}',
    '\u{20DB}',
    '\u{20DC}',
    '\u{20E1}',
    '\u{20E7}',
    '\u{20E9}',
    '\u{20F0}',
    '\u{2CEF}',
    '\u{2CF0}',
    '\u{2CF1}',
    '\u{2DE0}',
    '\u{2DE1}',
    '\u{2DE2}',
    '\u{2DE3}',
    '\u{2DE4}',
    '\u{2DE5}',
    '\u{2DE6}',
    '\u{2DE7}',
    '\u{2DE8}',
    '\u{2DE9}',
    '\u{2DEA}',
    '\u{2DEB}',
    '\u{2DEC}',
    '\u{2DED}',
    '\u{2DEE}',
    '\u{2DEF}',
    '\u{2DF0}',
    '\u{2DF1}',
    '\u{2DF2}',
    '\u{2DF3}',
    '\u{2DF4}',
    '\u{2DF5}',
    '\u{2DF6}',
    '\u{2DF7}',
    '\u{2DF8}',
    '\u{2DF9}',
    '\u{2DFA}',
    '\u{2DFB}',
    '\u{2DFC}',
    '\u{2DFD}',
    '\u{2DFE}',
    '\u{2DFF}',
    '\u{A66F}',
    '\u{A67C}',
    '\u{A67D}',
    '\u{A6F0}',
    '\u{A6F1}',
    '\u{A8E0}',
    '\u{A8E1}',
    '\u{A8E2}',
    '\u{A8E3}',
    '\u{A8E4}',
    '\u{A8E5}',
    '\u{A8E6}',
    '\u{A8E7}',
    '\u{A8E8}',
    '\u{A8E9}',
    '\u{A8EA}',
    '\u{A8EB}',
    '\u{A8EC}',
    '\u{A8ED}',
    '\u{A8EE}',
    '\u{A8EF}',
    '\u{A8F0}',
    '\u{A8F1}',
    '\u{AAB0}',
    '\u{AAB2}',
    '\u{AAB3}',
    '\u{AAB7}',
    '\u{AAB8}',
    '\u{AABE}',
    '\u{AABF}',
    '\u{AAC1}',
    '\u{FE20}',
    '\u{FE21}',
    '\u{FE22}',
    '\u{FE23}',
    '\u{FE24}',
    '\u{FE25}',
    '\u{FE26}',
    '\u{10A0F}',
    '\u{10A38}',
    '\u{1D185}',
    '\u{1D186}',
    '\u{1D187}',
    '\u{1D188}',
    '\u{1D189}',
    '\u{1D1AA}',
    '\u{1D1AB}',
    '\u{1D1AC}',
    '\u{1D1AD}',
    '\u{1D242}',
    '\u{1D243}',
    '\u{1D244}',
];

/// The cells that show image `image_id` over `place`, for an image sent by [`encode_tmux`].
///
/// Each row is a cursor move to its first cell and `place.columns` cells of U+10EEEE with a row
/// and a column diacritic, drawn in the foreground colour of `image_id`'s low byte, with a third
/// diacritic for its high byte when that is not 0. Every diacritic is written on every cell, so
/// a cell tmux redraws alone still names its place and its image. `image_id` is one
/// [`tmux_image_id`] gives.
pub fn placeholders(image_id: u32, place: CellRect) -> Result<Vec<u8>, Error> {
    if !names_tmux_image(image_id) {
        return Err(Error::ImageId);
    }
    if place.columns == 0 || place.rows == 0 {
        return Err(Error::Empty);
    }
    if place.columns > MAX_PLACEHOLDER_CELLS || place.rows > MAX_PLACEHOLDER_CELLS {
        return Err(Error::TooManyCells {
            columns: place.columns,
            rows: place.rows,
        });
    }
    use std::fmt::Write as _;
    let high = (image_id >> 24 != 0).then(|| DIACRITICS[(image_id >> 24) as usize]);
    let per_cell = 4 + 3 + 3 + if high.is_some() { 3 } else { 0 };
    let mut text = String::with_capacity(
        32 + usize::from(place.rows) * (12 + usize::from(place.columns) * per_cell),
    );
    text.push_str("\x1b[0m");
    let _ = write!(text, "\x1b[38;5;{}m", image_id & 0xff);
    for row in 0..place.rows {
        let line = u32::from(place.row) + u32::from(row) + 1;
        let column = u32::from(place.column) + 1;
        let _ = write!(text, "\x1b[{line};{column}H");
        let row_diacritic = DIACRITICS[usize::from(row)];
        for cell in 0..place.columns {
            text.push('\u{10EEEE}');
            text.push(row_diacritic);
            text.push(DIACRITICS[usize::from(cell)]);
            text.extend(high);
        }
    }
    text.push_str("\x1b[0m");
    Ok(text.into_bytes())
}

/// Delete every placement visible on the screen and the images only they used (`a=d,d=A`), as
/// a full redraw does before it sends what is shown again, outside tmux, where the screen is
/// `sig`'s alone. Never through tmux: it deletes no virtual placement (`U=1`), and deletes
/// other programs' placements in the outer terminal.
pub const DELETE_ALL: &[u8] = b"\x1b_Ga=d,d=A,q=2\x1b\\";

/// Premultiplied BGRA in `src` becomes straight RGBA in `dst`. Lengths match
/// and are a multiple of 4. Opaque or fully transparent runs swap R/B in
/// 4-pixel blocks so LLVM vectorizes them; translucent pixels fall through to
/// [`straight`]. Same bytes as the old per-byte loop.
fn convert(src: &[u8], dst: &mut [u8]) {
    debug_assert_eq!(src.len(), dst.len());
    debug_assert_eq!(src.len() % 4, 0);
    let src_px = src.as_chunks::<4>().0;
    let dst_px = dst.as_chunks_mut::<4>().0;
    let (src4, src_rem) = src_px.as_chunks::<4>();
    let (dst4, dst_rem) = dst_px.as_chunks_mut::<4>();
    for (s, d) in src4.iter().zip(dst4.iter_mut()) {
        if (s[0][3] & s[1][3] & s[2][3] & s[3][3]) == 255
            || (s[0][3] | s[1][3] | s[2][3] | s[3][3]) == 0
        {
            d[0] = [s[0][2], s[0][1], s[0][0], s[0][3]];
            d[1] = [s[1][2], s[1][1], s[1][0], s[1][3]];
            d[2] = [s[2][2], s[2][1], s[2][0], s[2][3]];
            d[3] = [s[3][2], s[3][1], s[3][0], s[3][3]];
        } else {
            for (sp, dp) in s.iter().zip(d.iter_mut()) {
                let alpha = sp[3];
                if alpha == 0 || alpha == 255 {
                    *dp = [sp[2], sp[1], sp[0], alpha];
                } else {
                    *dp = [
                        straight(sp[2], alpha),
                        straight(sp[1], alpha),
                        straight(sp[0], alpha),
                        alpha,
                    ];
                }
            }
        }
    }
    for (sp, dp) in src_rem.iter().zip(dst_rem.iter_mut()) {
        let alpha = sp[3];
        if alpha == 0 || alpha == 255 {
            *dp = [sp[2], sp[1], sp[0], alpha];
        } else {
            *dp = [
                straight(sp[2], alpha),
                straight(sp[1], alpha),
                straight(sp[0], alpha),
                alpha,
            ];
        }
    }
}

#[cfg(test)]
fn to_rgba(frame: &Frame<'_>, row_bytes: usize) -> Vec<u8> {
    let height = usize::try_from(frame.size.height).unwrap_or(0);
    let mut rgba = Vec::with_capacity(row_bytes * height);
    for row in 0..height {
        let start = row * frame.stride;
        let row_pixels = &frame.pixels[start..start + row_bytes];
        let mut offset = 0;
        while offset < row_pixels.len() {
            let blue = row_pixels[offset];
            let green = row_pixels[offset + 1];
            let red = row_pixels[offset + 2];
            let alpha = row_pixels[offset + 3];
            rgba.push(straight(red, alpha));
            rgba.push(straight(green, alpha));
            rgba.push(straight(blue, alpha));
            rgba.push(alpha);
            offset += 4;
        }
    }
    rgba
}

fn straight(channel: u8, alpha: u8) -> u8 {
    if alpha == 0 || alpha == 255 {
        return channel;
    }
    let value = (u32::from(channel) * 255 + u32::from(alpha) / 2) / u32::from(alpha);
    u8::try_from(value.min(255)).unwrap_or(255)
}

#[cfg(test)]
fn zlib(bytes: &[u8]) -> Vec<u8> {
    let mut encoder = ZlibEncoder::new(Vec::new(), LEVEL);
    encoder
        .write_all(bytes)
        .expect("zlib encode into a vec does not fail");
    encoder
        .finish()
        .expect("zlib finish into a vec does not fail")
}

#[cfg(test)]
fn chunks_of(b64: &str) -> Vec<&str> {
    if b64.is_empty() {
        return vec![""];
    }
    let mut chunks = Vec::new();
    let mut start = 0;
    while start < b64.len() {
        let end = (start + CHUNK_BYTES).min(b64.len());
        chunks.push(&b64[start..end]);
        start = end;
    }
    chunks
}

fn cursor_to(column: u16, row: u16) -> Vec<u8> {
    let col = u32::from(column) + 1;
    let line = u32::from(row) + 1;
    if line == 1 && col == 1 {
        b"\x1b[s\x1b[H".to_vec()
    } else {
        format!("\x1b[s\x1b[{line};{col}H").into_bytes()
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    #[cfg(not(debug_assertions))]
    use std::time::{Duration, Instant};

    use flate2::read::ZlibDecoder;
    use sighurt_api::geometry::BufferSize;

    use super::*;

    fn noise(index: u32) -> u8 {
        let mut x = index.wrapping_mul(0x9E37_79B1);
        x ^= x >> 16;
        u8::try_from(x & 0xff).unwrap_or(0)
    }

    fn encode_of(width: u32, height: u32, mut pixels: Vec<u8>, stride: usize) -> Vec<u8> {
        let frame = Frame {
            pixels: &mut pixels,
            size: BufferSize { width, height },
            stride,
        };
        encode(
            &frame,
            7,
            CellRect {
                column: 2,
                row: 3,
                columns: 4,
                rows: 5,
            },
            8 * 1024 * 1024,
        )
        .expect("encode")
    }

    fn payloads(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
        let mut out = Vec::new();
        let mut rest = bytes;
        while let Some(start) = rest.windows(3).position(|window| window == b"\x1b_G") {
            rest = &rest[start + 3..];
            let end = rest
                .windows(2)
                .position(|window| window == b"\x1b\\")
                .expect("APC closed");
            let message = &rest[..end];
            rest = &rest[end + 2..];
            let split = message
                .iter()
                .position(|byte| *byte == b';')
                .expect("payload");
            let control = String::from_utf8(message[..split].to_vec()).unwrap();
            let payload = STANDARD.decode(&message[split + 1..]).expect("base64");
            out.push((control, payload));
        }
        out
    }

    fn rgba_of(bytes: &[u8]) -> Vec<u8> {
        let parts = payloads(bytes);
        let mut compressed = Vec::new();
        for (_, payload) in &parts {
            compressed.extend_from_slice(payload);
        }
        let mut decoder = ZlibDecoder::new(compressed.as_slice());
        let mut rgba = Vec::new();
        decoder.read_to_end(&mut rgba).expect("zlib");
        rgba
    }

    #[test]
    fn hint_labels_place_the_image_below_cell_backgrounds() {
        let plain = encode_of(2, 1, vec![0, 0, 128, 128, 0, 255, 0, 255, 0, 0], 10);
        let under = below_backgrounds(plain.clone());
        let parts = payloads(&under);
        assert_eq!(parts.len(), 1);
        assert!(
            parts[0].0.starts_with("a=T,z=-1073741825,f=32"),
            "{}",
            parts[0].0
        );
        // Only the control data changed: the pixels are the same.
        assert_eq!(rgba_of(&under), rgba_of(&plain));
        assert_eq!(under.len(), plain.len() + BELOW_BACKGROUNDS.len());
        // Bytes with no placing command are returned as they were.
        assert_eq!(below_backgrounds(b"abc".to_vec()), b"abc");
    }

    #[test]
    fn round_trip_unpremultiplies_and_places() {
        // Half-covered red, then opaque green, with two padding bytes on the row.
        let pixels = vec![0, 0, 128, 128, 0, 255, 0, 255, 0, 0];
        let bytes = encode_of(2, 1, pixels, 10);
        assert!(bytes.starts_with(b"\x1b[s\x1b[4;3H"), "{bytes:?}");
        assert!(bytes.ends_with(b"\x1b[u"));
        let parts = payloads(&bytes);
        assert_eq!(parts.len(), 1, "a tiny frame is one chunk");
        let control = &parts[0].0;
        assert!(control.contains("a=T"), "{control}");
        assert!(control.contains("f=32"), "{control}");
        assert!(control.contains("o=z"), "{control}");
        assert!(control.contains("s=2"), "{control}");
        assert!(control.contains("v=1"), "{control}");
        assert!(control.contains("i=7"), "{control}");
        assert!(control.contains("c=4"), "{control}");
        assert!(control.contains("r=5"), "{control}");
        assert!(control.contains("C=1"), "{control}");
        assert!(control.contains("q=2"), "{control}");
        assert!(control.contains("m=0"), "{control}");
        assert!(
            !bytes.windows(4).any(|window| window == b"a=d,"),
            "{bytes:?}"
        );
        assert_eq!(rgba_of(&bytes), vec![255, 0, 0, 128, 0, 255, 0, 255]);
    }

    #[test]
    fn a_large_frame_is_chunked_and_reuses_the_id() {
        let width = 64u32;
        let height = 64u32;
        let mut pixels = Vec::new();
        for index in 0..(width * height) {
            let byte = noise(index);
            pixels.extend_from_slice(&[byte, byte.wrapping_add(3), byte.wrapping_add(7), 255]);
        }
        let bytes = encode_of(
            width,
            height,
            pixels.clone(),
            usize::try_from(width).unwrap() * 4,
        );
        let parts = payloads(&bytes);
        assert!(
            parts.len() > 1,
            "expected several chunks, got {}",
            parts.len()
        );
        assert!(parts[0].0.contains("m=1"), "{}", parts[0].0);
        assert!(
            parts.last().unwrap().0.contains("m=0"),
            "{}",
            parts.last().unwrap().0
        );
        for (index, (control, payload)) in parts.iter().enumerate() {
            assert!(control.contains("q=2"), "{control}");
            if index == 0 {
                assert!(control.contains("i=7"), "{control}");
            }
            assert!(payload.len() <= CHUNK_BYTES);
        }
        let rgba = rgba_of(&bytes);
        assert_eq!(rgba.len(), pixels.len());
        let mut expected = Vec::with_capacity(pixels.len());
        for index in 0..width * height {
            let byte = noise(index);
            expected.extend_from_slice(&[byte.wrapping_add(7), byte.wrapping_add(3), byte, 255]);
        }
        assert_eq!(rgba, expected);
        let again = encode_of(width, height, pixels, usize::try_from(width).unwrap() * 4);
        assert!(payloads(&again)[0].0.contains("i=7"));
        assert!(!again.windows(4).any(|window| window == b"a=d,"));
    }

    #[test]
    fn delete_names_the_image_and_oversize_is_refused() {
        assert_eq!(delete(7), b"\x1b_Ga=d,d=I,i=7,q=2\x1b\\");
        let mut pixels = vec![0, 0, 255, 255];
        let frame = Frame {
            pixels: &mut pixels,
            size: BufferSize {
                width: 1,
                height: 1,
            },
            stride: 4,
        };
        let err = encode(
            &frame,
            7,
            CellRect {
                column: 0,
                row: 0,
                columns: 1,
                rows: 1,
            },
            8,
        )
        .expect_err("cap");
        assert!(matches!(err, Error::TooLarge { .. }), "{err}");
        assert!(matches!(
            encode(
                &frame,
                0,
                CellRect {
                    column: 0,
                    row: 0,
                    columns: 1,
                    rows: 1
                },
                1000
            ),
            Err(Error::ImageId)
        ));
    }

    /// The encoder this file used to run: whole RGBA, whole zlib, then base64.
    fn eager_encode(frame: &Frame<'_>, image_id: u32, place: CellRect) -> Vec<u8> {
        let width = frame.size.width;
        let height = frame.size.height;
        let row_bytes = usize::try_from(width).unwrap() * 4;
        let rgba = to_rgba(frame, row_bytes);
        let compressed = zlib(&rgba);
        let b64 = STANDARD.encode(compressed);
        let chunks = chunks_of(&b64);
        let mut out = cursor_to(place.column, place.row);
        for (index, chunk) in chunks.iter().enumerate() {
            let last = index + 1 == chunks.len();
            let more = if last { "0" } else { "1" };
            let control = if index == 0 {
                format!(
                    "a=T,f=32,o=z,t=d,s={width},v={height},i={image_id},c={},r={},C=1,q=2,m={more}",
                    place.columns, place.rows
                )
            } else {
                format!("q=2,m={more}")
            };
            out.extend_from_slice(b"\x1b_G");
            out.extend_from_slice(control.as_bytes());
            out.push(b';');
            out.extend_from_slice(chunk.as_bytes());
            out.extend_from_slice(b"\x1b\\");
        }
        out.extend_from_slice(b"\x1b[u");
        out
    }

    fn frame_of(pixels: &mut [u8], width: u32, height: u32) -> Frame<'_> {
        let stride = usize::try_from(width).unwrap() * 4;
        Frame {
            pixels,
            size: BufferSize { width, height },
            stride,
        }
    }

    #[test]
    fn streaming_matches_the_eager_encoder() {
        let place = CellRect {
            column: 2,
            row: 3,
            columns: 4,
            rows: 5,
        };
        let mut tiny = vec![0, 0, 128, 128, 0, 255, 0, 255, 9, 9];
        let tiny_frame = Frame {
            pixels: &mut tiny,
            size: BufferSize {
                width: 2,
                height: 1,
            },
            stride: 10,
        };
        let streamed = encode(&tiny_frame, 7, place, 8 * 1024 * 1024).expect("tiny");
        assert_eq!(streamed, eager_encode(&tiny_frame, 7, place));

        let mut wide = Vec::new();
        for index in 0..180u32 {
            let byte = noise(index);
            wide.extend_from_slice(&[byte, byte.wrapping_add(1), byte.wrapping_add(2), 200]);
        }
        let wide_frame = frame_of(&mut wide, 180, 1);
        let once = encode(&wide_frame, 3, place, 8 * 1024 * 1024).expect("wide");
        assert_eq!(once, eager_encode(&wide_frame, 3, place));
        let twice = encode(&wide_frame, 3, place, 8 * 1024 * 1024).expect("reused");
        assert_eq!(twice, once);

        let mut pixels = Vec::new();
        for index in 0..(64 * 64) {
            let byte = noise(index);
            pixels.extend_from_slice(&[byte, byte.wrapping_add(3), byte.wrapping_add(7), 255]);
        }
        let big = frame_of(&mut pixels, 64, 64);
        let streamed = encode(&big, 7, place, 8 * 1024 * 1024).expect("big");
        assert_eq!(streamed, eager_encode(&big, 7, place));
    }

    #[test]
    fn an_over_cap_frame_stops_before_the_image_is_built() {
        const WIDTH: u32 = 2000;
        const HEIGHT: u32 = 4000;
        let mut pixels = Vec::with_capacity(8_000_000 * 4);
        let mut state = 0x1234_5678u32;
        for _ in 0..8_000_000u32 {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            let byte = u8::try_from(state >> 24).unwrap_or(0);
            pixels.extend_from_slice(&[byte, byte.wrapping_add(1), byte.wrapping_add(2), 255]);
        }
        let frame = frame_of(&mut pixels, WIDTH, HEIGHT);
        let place = CellRect {
            column: 0,
            row: 0,
            columns: 1,
            rows: 1,
        };

        let eager_start = std::time::Instant::now();
        let rgba = to_rgba(&frame, usize::try_from(WIDTH).unwrap() * 4);
        let compressed = zlib(&rgba);
        let b64 = STANDARD.encode(&compressed);
        let eager_elapsed = eager_start.elapsed();
        let transient = rgba.capacity() + compressed.capacity() + b64.capacity();
        assert!(
            transient > 32 * 1024 * 1024,
            "eager transient {transient} in {eager_elapsed:?}"
        );

        let mut encoder = Encoder::new();
        let streamed_start = std::time::Instant::now();
        let err = encoder
            .encode(&frame, 7, place, 64 * 1024)
            .expect_err("cap");
        let streamed_elapsed = streamed_start.elapsed();
        let scratch = encoder.scratch_bytes();
        assert!(matches!(err, Error::TooLarge { .. }), "{err}");
        assert!(
            scratch < 512 * 1024,
            "scratch {scratch} after {streamed_elapsed:?}; eager kept {transient} for {eager_elapsed:?}"
        );
        assert!(
            streamed_elapsed < std::time::Duration::from_millis(500),
            "streamed {streamed_elapsed:?}, scratch {scratch}, eager {transient} in {eager_elapsed:?}"
        );
        eprintln!(
            "kitty over-cap 8MP: eager transient {transient} bytes in {eager_elapsed:?}; streamed scratch {scratch} bytes in {streamed_elapsed:?}"
        );

        let mut one = vec![0, 0, 255, 255];
        let again = encoder
            .encode(&frame_of(&mut one, 1, 1), 7, place, 1024 * 1024)
            .expect("encoder recovers");
        assert!(again.ends_with(b"\x1b[u"));
    }

    /// Whole-buffer base64, cut every [`CHUNK_BYTES`], framed like [`Sink::emit`].
    fn eager_compressed(data: &[u8]) -> Vec<u8> {
        let b64 = STANDARD.encode(data);
        let chunks = chunks_of(&b64);
        let mut out = cursor_to(0, 0);
        for (index, chunk) in chunks.iter().enumerate() {
            let last = index + 1 == chunks.len();
            let more = if last { "0" } else { "1" };
            let control = if index == 0 {
                format!("a=T,f=32,o=z,t=d,s=1,v=1,i=1,c=1,r=1,C=1,q=2,m={more}")
            } else {
                format!("q=2,m={more}")
            };
            out.extend_from_slice(b"\x1b_G");
            out.extend_from_slice(control.as_bytes());
            out.push(b';');
            out.extend_from_slice(chunk.as_bytes());
            out.extend_from_slice(b"\x1b\\");
        }
        out.extend_from_slice(b"\x1b[u");
        out
    }

    fn sink_encode(data: &[u8], splits: &[usize]) -> Vec<u8> {
        let mut sink = Sink::new();
        sink.begin(
            1,
            1,
            1,
            CellRect {
                column: 0,
                row: 0,
                columns: 1,
                rows: 1,
            },
            usize::MAX,
        );
        let mut at = 0;
        for &split in splits {
            let end = split.min(data.len());
            if end > at {
                sink.write_all(&data[at..end]).expect("fragment");
                at = end;
            }
        }
        if at < data.len() {
            sink.write_all(&data[at..]).expect("tail");
        }
        sink.finish_apc();
        assert!(!sink.over);
        sink.out
    }

    fn assert_payloads_fit(bytes: &[u8]) {
        let mut rest = bytes;
        while let Some(start) = rest.windows(3).position(|window| window == b"\x1b_G") {
            rest = &rest[start + 3..];
            let end = rest
                .windows(2)
                .position(|window| window == b"\x1b\\")
                .expect("APC closed");
            let message = &rest[..end];
            rest = &rest[end + 2..];
            let split = message
                .iter()
                .position(|byte| *byte == b';')
                .expect("payload");
            assert!(
                message.len() - split - 1 <= CHUNK_BYTES,
                "payload {} exceeds {CHUNK_BYTES}",
                message.len() - split - 1
            );
        }
    }

    #[test]
    fn fragmented_writes_match_eager_chunking() {
        let mut data = Vec::with_capacity(8192);
        for index in 0..8192u32 {
            data.push(noise(index));
        }
        let sizes = [
            0, 1, 2, 3, 4, 32, 48, 3068, 3070, 3071, 3072, 3073, 3074, 4095, 6144, 8192,
        ];
        for &size in &sizes {
            let bytes = &data[..size];
            let eager = eager_compressed(bytes);
            let mut splits: Vec<Vec<usize>> = vec![Vec::new(), vec![1], vec![2]];
            if size > 3071 {
                splits.push(vec![3071]);
                splits.push(vec![3071, 3073.min(size)]);
            }
            if size <= 48 {
                for split in 1..size {
                    splits.push(vec![split]);
                }
            } else {
                let mut split = 1;
                while split < size {
                    splits.push(vec![split]);
                    let near = split.saturating_add(3071).min(size.saturating_sub(1));
                    if near > 0 && near < size {
                        splits.push(vec![split, near]);
                    }
                    split += 64;
                }
                for edge in 3068..3076 {
                    if edge < size {
                        splits.push(vec![edge]);
                    }
                }
            }
            for split in &splits {
                let got = sink_encode(bytes, split);
                assert_payloads_fit(&got);
                assert_eq!(got, eager, "size {size} splits {split:?}");
            }
        }
    }

    /// Straight alpha, written out here so a change to [`straight`] fails the compare.
    fn expect_straight(channel: u8, alpha: u8) -> u8 {
        if alpha == 0 || alpha == 255 {
            return channel;
        }
        let value = (u32::from(channel) * 255 + u32::from(alpha) / 2) / u32::from(alpha);
        u8::try_from(value.min(255)).unwrap_or(255)
    }

    #[test]
    fn decoded_rgba_matches_opaque_and_translucent() {
        // Wider than one compressor chunk, so the row loop and the tail both run.
        const WIDTH: u32 = 3100;
        const HEIGHT: u32 = 2;
        let alphas = [0u8, 1, 64, 128, 200, 254, 255];
        let mut pixels = Vec::with_capacity((WIDTH * HEIGHT) as usize * 4);
        let mut expected = Vec::with_capacity(pixels.capacity());
        for index in 0..WIDTH * HEIGHT {
            let alpha = alphas[(index as usize) % alphas.len()];
            let red = noise(index).wrapping_add(3);
            let green = noise(index.wrapping_add(9));
            let blue = noise(index.wrapping_add(17));
            // Premultiplied B, G, R, A. Alpha 0 keeps the channels, as `straight` does.
            let pre = |channel: u8| {
                if alpha == 0 || alpha == 255 {
                    channel
                } else {
                    u8::try_from((u32::from(channel) * u32::from(alpha)) / 255).unwrap_or(0)
                }
            };
            pixels.extend_from_slice(&[pre(blue), pre(green), pre(red), alpha]);
            expected.extend_from_slice(&[
                expect_straight(pre(red), alpha),
                expect_straight(pre(green), alpha),
                expect_straight(pre(blue), alpha),
                alpha,
            ]);
        }
        let bytes = encode_of(WIDTH, HEIGHT, pixels, usize::try_from(WIDTH).unwrap() * 4);
        assert_eq!(rgba_of(&bytes), expected);
        let parts = payloads(&bytes);
        assert!(parts.len() > 1, "the frame spans more than one chunk");
        assert!(parts[0].0.contains("f=32"), "{}", parts[0].0);
        assert!(
            parts.iter().all(|(control, _)| control.contains("q=2")),
            "{parts:?}"
        );
        assert!(parts.last().unwrap().0.contains("m=0"));
    }

    fn unwrap_tmux(bytes: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut rest = bytes;
        while !rest.is_empty() {
            rest = rest.strip_prefix(b"\x1bPtmux;").expect("passthrough opens");
            let mut at = 0;
            loop {
                match rest[at] {
                    0x1b if rest[at + 1] == 0x1b => {
                        out.push(0x1b);
                        at += 2;
                    }
                    0x1b => break,
                    byte => {
                        out.push(byte);
                        at += 1;
                    }
                }
            }
            assert_eq!(&rest[at..at + 2], b"\x1b\\", "passthrough closes");
            rest = &rest[at + 2..];
        }
        out
    }

    fn tmux_place() -> CellRect {
        CellRect {
            column: 2,
            row: 3,
            columns: 4,
            rows: 5,
        }
    }

    #[test]
    fn tmux_round_trip_matches_the_plain_chunks() {
        let mut pixels = Vec::new();
        for index in 0..(64 * 64) {
            let byte = noise(index);
            pixels.extend_from_slice(&[byte, byte.wrapping_add(3), byte.wrapping_add(7), 255]);
        }
        let frame = frame_of(&mut pixels, 64, 64);
        let plain = encode(&frame, 7, tmux_place(), 8 * 1024 * 1024).expect("plain");
        let wrapped = encode_tmux(&frame, 7, tmux_place(), 8 * 1024 * 1024).expect("tmux");
        assert!(wrapped.starts_with(b"\x1bPtmux;\x1b\x1b_G"));
        assert!(wrapped.ends_with(b"\x1b\x1b\\\x1b\\"));
        let inner = unwrap_tmux(&wrapped);
        assert!(
            !inner.windows(2).any(|w| w == b"\x1b["),
            "no cursor sequences"
        );
        assert_payloads_fit(&inner);
        let parts = payloads(&inner);
        assert!(parts.len() > 1);
        let first = &parts[0].0;
        assert!(first.starts_with("a=T,U=1,f=32,o=z,t=d,"), "{first}");
        assert!(!first.contains("C=1"), "{first}");
        for needle in ["s=64", "v=64", "i=7", "c=4", "r=5", "q=2", "m=1"] {
            assert!(first.contains(needle), "{first}");
        }
        for (control, _) in &parts[1..parts.len() - 1] {
            assert_eq!(control, "q=2,m=1");
        }
        assert_eq!(parts.last().unwrap().0, "q=2,m=0");
        assert_eq!(rgba_of(&inner), rgba_of(&plain));
        let joined = |bytes: &[u8]| {
            let mut all = Vec::new();
            for (_, payload) in payloads(bytes) {
                all.extend_from_slice(&payload);
            }
            all
        };
        assert_eq!(joined(&inner), joined(&plain));
        assert_eq!(parts.len(), payloads(&plain).len(), "same chunk boundaries");
    }

    /// Finding 2 of review B: a passthrough per chunk let another pane's upload come in
    /// between two chunks of this one. One transfer is one passthrough now, and one too long
    /// for tmux to keep is as few as it keeps, each of them whole chunks.
    #[test]
    fn a_tmux_transfer_is_one_passthrough_unless_tmux_would_drop_it() {
        let passthroughs = |bytes: &[u8]| {
            bytes
                .windows(TMUX_OPEN.len())
                .filter(|w| *w == TMUX_OPEN)
                .count()
        };
        let mut pixels = Vec::new();
        for index in 0..(64 * 64) {
            let byte = noise(index);
            pixels.extend_from_slice(&[byte, byte.wrapping_add(3), byte.wrapping_add(7), 255]);
        }
        let frame = frame_of(&mut pixels, 64, 64);
        let wrapped = encode_tmux(&frame, 7, tmux_place(), 8 * 1024 * 1024).expect("tmux");
        assert!(payloads(&unwrap_tmux(&wrapped)).len() > 1, "several chunks");
        assert_eq!(passthroughs(&wrapped), 1);

        // Noise of 640 by 480 is more than tmux keeps of one sequence.
        let (width, height) = (640u32, 480u32);
        let mut pixels = Vec::new();
        for index in 0..width * height {
            let a = noise(index);
            let b = noise(index.wrapping_mul(7).wrapping_add(1));
            pixels.extend_from_slice(&[a, b, a ^ b, 255]);
        }
        let frame = frame_of(&mut pixels, width, height);
        let wrapped = encode_tmux(&frame, 7, tmux_place(), 16 * 1024 * 1024).expect("tmux");
        assert!(wrapped.len() > TMUX_PASSTHROUGH_MAX, "{}", wrapped.len());
        let count = passthroughs(&wrapped);
        assert!(count >= 2, "{count}");
        let mut rest = &wrapped[..];
        for _ in 0..count {
            let one = unwrap_tmux_one(rest);
            // What tmux keeps: `tmux;` and the content with its ESCs single.
            assert!(b"tmux;".len() + one.0.len() <= TMUX_PASSTHROUGH_MAX);
            assert!(one.0.ends_with(b"\x1b\\"), "whole chunks only");
            rest = &rest[one.1..];
        }
        assert!(rest.is_empty());
        let fewest = (wrapped.len() / TMUX_PASSTHROUGH_MAX) + 1;
        assert!(count <= fewest + 1, "{count} for {}", wrapped.len());
        let plain = encode(&frame, 7, tmux_place(), 16 << 20).expect("plain");
        assert_eq!(rgba_of(&unwrap_tmux(&wrapped)), rgba_of(&plain));
    }

    /// The content of the first passthrough in `bytes`, its ESCs single, and its length.
    fn unwrap_tmux_one(bytes: &[u8]) -> (Vec<u8>, usize) {
        let rest = bytes.strip_prefix(TMUX_OPEN).expect("passthrough opens");
        let mut out = Vec::new();
        let mut at = 0;
        loop {
            match rest[at] {
                0x1b if rest[at + 1] == 0x1b => {
                    out.push(0x1b);
                    at += 2;
                }
                0x1b => break,
                byte => {
                    out.push(byte);
                    at += 1;
                }
            }
        }
        assert_eq!(&rest[at..at + 2], TMUX_CLOSE);
        (out, TMUX_OPEN.len() + at + 2)
    }

    #[test]
    fn tmux_cap_counts_the_wrapper() {
        let mut pixels = vec![0, 0, 128, 128, 0, 255, 0, 255];
        let frame = frame_of(&mut pixels, 2, 1);
        let produced = encode_tmux(&frame, 7, tmux_place(), 1 << 20).expect("tmux");
        assert!(encode_tmux(&frame, 7, tmux_place(), produced.len()).is_ok());
        let err = encode_tmux(&frame, 7, tmux_place(), produced.len() - 1).expect_err("cap");
        assert!(matches!(err, Error::TooLarge { .. }), "{err}");
        assert_eq!(
            encode_tmux(&frame, 7, tmux_place(), produced.len()).expect("again"),
            produced
        );
    }

    #[test]
    fn tmux_image_ids_are_those_cells_can_name() {
        assert_eq!(tmux_image_id(0), None);
        assert_eq!(tmux_image_id(7), Some(7));
        assert_eq!(tmux_image_id(255), Some(255));
        assert_eq!(tmux_image_id(256), Some(1 << 24));
        assert_eq!(tmux_image_id(0x0207), Some(2 << 24 | 7));
        assert_eq!(tmux_image_id(u16::MAX), Some(0xff00_00ff));
        let mut pixels = vec![0, 0, 255, 255];
        let frame = frame_of(&mut pixels, 1, 1);
        for id in [0, 256, 1 << 8 | 1, 1 << 16] {
            assert_eq!(
                encode_tmux(&frame, id, tmux_place(), 1 << 20),
                Err(Error::ImageId)
            );
            assert_eq!(placeholders(id, tmux_place()), Err(Error::ImageId));
        }
        for number in [1, 255, 256, u16::MAX] {
            let id = tmux_image_id(number).unwrap();
            assert!(encode_tmux(&frame, id, tmux_place(), 1 << 20).is_ok());
            assert!(placeholders(id, tmux_place()).is_ok());
        }
    }

    #[test]
    fn a_high_image_id_is_a_third_diacritic_on_every_cell() {
        let place = CellRect {
            column: 0,
            row: 0,
            columns: 2,
            rows: 1,
        };
        let cell = |c: usize| {
            format!(
                "\u{10EEEE}{}{}{}",
                DIACRITICS[0], DIACRITICS[c], DIACRITICS[2]
            )
        };
        let expected = format!("\x1b[0m\x1b[38;5;7m\x1b[1;1H{}{}\x1b[0m", cell(0), cell(1));
        assert_eq!(
            placeholders(2 << 24 | 7, place).unwrap(),
            expected.into_bytes()
        );
    }

    #[test]
    fn the_image_through_tmux_is_deleted_by_its_id_alone() {
        let id = tmux_image_id(0x0207).unwrap();
        assert_eq!(
            wrap_tmux(&delete(id)),
            b"\x1bPtmux;\x1b\x1b_Ga=d,d=I,i=33554439,q=2\x1b\x1b\\\x1b\\"
        );
    }

    #[test]
    fn wrap_tmux_doubles_every_escape() {
        assert_eq!(
            wrap_tmux(b"\x1b_Ga=d,d=A,q=2\x1b\\"),
            b"\x1bPtmux;\x1b\x1b_Ga=d,d=A,q=2\x1b\x1b\\\x1b\\"
        );
    }

    #[test]
    fn placeholders_name_every_cell() {
        let place = CellRect {
            column: 0,
            row: 1,
            columns: 2,
            rows: 2,
        };
        let cell = |r: usize, c: usize| format!("\u{10EEEE}{}{}", DIACRITICS[r], DIACRITICS[c]);
        let expected = format!(
            "\x1b[0m\x1b[38;5;7m\x1b[2;1H{}{}\x1b[3;1H{}{}\x1b[0m",
            cell(0, 0),
            cell(0, 1),
            cell(1, 0),
            cell(1, 1)
        );
        assert_eq!(placeholders(7, place).unwrap(), expected.into_bytes());
    }

    #[test]
    fn placeholders_refuse_empty_and_too_many_cells() {
        let place = |columns, rows| CellRect {
            column: 0,
            row: 0,
            columns,
            rows,
        };
        assert_eq!(placeholders(1, place(0, 1)), Err(Error::Empty));
        assert_eq!(
            placeholders(1, place(298, 1)),
            Err(Error::TooManyCells {
                columns: 298,
                rows: 1
            })
        );
        assert!(matches!(
            placeholders(1, place(1, 298)),
            Err(Error::TooManyCells { .. })
        ));
        assert!(placeholders(1, place(297, 1)).is_ok());
    }

    #[test]
    fn diacritics_match_kittys_table() {
        let path =
            "/nix/store/vijk67v4x4jjwa93v148jacvbfilncf5-source/gen/rowcolumn-diacritics.txt";
        assert_eq!(DIACRITICS.len(), usize::from(MAX_PLACEHOLDER_CELLS));
        assert_eq!(DIACRITICS[0], '\u{305}');
        assert_eq!(DIACRITICS[296], '\u{1D244}');
        let mut sorted = DIACRITICS.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), DIACRITICS.len(), "all distinct");
        // The authoritative file, where this machine has it.
        if let Ok(text) = std::fs::read_to_string(path) {
            let listed: Vec<char> = text
                .lines()
                .filter(|line| !line.starts_with('#') && !line.trim().is_empty())
                .map(|line| {
                    let hex = line.split(';').next().unwrap().trim();
                    char::from_u32(u32::from_str_radix(hex, 16).unwrap()).unwrap()
                })
                .collect();
            assert_eq!(listed, DIACRITICS);
        }
    }

    /// Release timing of [`encode`] at the terminal's page size. Not part of the default
    /// suite: `tools/cargo test --release -p sighurt-tui --lib graphics_path_timing -- --ignored`.
    #[test]
    #[ignore = "release timing of kitty encode; run with --release --ignored"]
    fn graphics_path_timing() {
        graphics_path_timing_release();
    }

    #[cfg(debug_assertions)]
    fn graphics_path_timing_release() {
        panic!("time a release build: tools/cargo test --release ...");
    }

    #[cfg(not(debug_assertions))]
    fn graphics_path_timing_release() {
        const WIDTH: u32 = 1876;
        const HEIGHT: u32 = 1316;
        const N: usize = 20;
        let stride = usize::try_from(WIDTH).unwrap() * 4;
        let pixels_len = stride * usize::try_from(HEIGHT).unwrap();
        let cpu = std::fs::read_to_string("/proc/cpuinfo")
            .ok()
            .and_then(|text| {
                text.lines()
                    .find_map(|line| line.strip_prefix("model name\t: "))
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| "unknown".into());
        let mut report = format!(
            "kitty encode timing\n\
             machine: {cpu}\n\
             build: release (debug_assertions off)\n\
             frame: {WIDTH}x{HEIGHT} tight stride, {pixels_len} bytes, premultiplied BGRA\n\
             method: {N} calls after 1 warmup; median is samples[n/2], p90 is nearest-rank; \
             stages are timed apart from encode() on the same pixels (convert, then zlib, then base64)\n"
        );
        let _ = std::fs::remove_file("/tmp/sighurt-gfx-kitty.txt");
        for kind in ["flat", "document", "noise", "mixed"] {
            let pixels = frame_kind(kind, WIDTH, HEIGHT);
            let mut warmup = pixels.clone();
            let _ = std::hint::black_box(encode_timed(&mut warmup, WIDTH, HEIGHT, stride));
            let mut totals = Vec::with_capacity(N);
            let mut wires = Vec::with_capacity(N);
            for _ in 0..N {
                let mut buf = pixels.clone();
                let start = Instant::now();
                let bytes = encode_timed(&mut buf, WIDTH, HEIGHT, stride);
                totals.push(start.elapsed());
                wires.push(bytes.len());
            }
            let (convert, zlib6, bytes6, zlib1, bytes1, b64_6) =
                stage_times(&pixels, WIDTH, HEIGHT, stride);
            let (words_ms, words) = time_convert(&pixels, WIDTH, HEIGHT, stride, true);
            let (byte_ms, bytes) = time_convert(&pixels, WIDTH, HEIGHT, stride, false);
            assert_eq!(words, bytes, "{kind}: word convert matches byte convert");
            let (tmin, tmed, tp90, tmax) = duration_stats(&totals);
            wires.sort_unstable();
            report.push_str(&format!(
                "{kind}: encode n={N} min={tmin:.2} med={tmed:.2} p90={tp90:.2} max={tmax:.2} ms; \
                 wire med={} bytes\n\
                 {kind}: convert {convert:.2} ms; zlib-6 {zlib6:.2} ms ({bytes6} bytes); \
                 zlib-1 {zlib1:.2} ms ({bytes1} bytes); base64-of-zlib6 {b64_6:.2} ms\n\
                 {kind}: convert-byte med {byte_ms:.2} ms; convert-word med {words_ms:.2} ms\n",
                wires[wires.len() / 2]
            ));
            if kind == "flat" || kind == "document" {
                let rgba = &bytes;
                let (z2, b2) = zlib_at(rgba, Compression::new(2));
                let (z3, b3) = zlib_at(rgba, Compression::new(3));
                report.push_str(&format!(
                    "{kind}: zlib-2 {z2:.2} ms ({} bytes); zlib-3 {z3:.2} ms ({} bytes)\n",
                    b2.len(),
                    b3.len()
                ));
            }
            print!("{report}");
            let _ = std::io::stdout().flush();
            let _ = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open("/tmp/sighurt-gfx-kitty.txt")
                .and_then(|mut file| std::io::Write::write_all(&mut file, report.as_bytes()));
            report.clear();
        }
    }

    #[cfg(not(debug_assertions))]
    fn encode_timed(pixels: &mut [u8], width: u32, height: u32, stride: usize) -> Vec<u8> {
        let frame = Frame {
            pixels,
            size: BufferSize { width, height },
            stride,
        };
        encode(
            &frame,
            7,
            CellRect {
                column: 0,
                row: 1,
                columns: 80,
                rows: 40,
            },
            64 * 1024 * 1024,
        )
        .expect("encode under the timing cap")
    }

    #[cfg(not(debug_assertions))]
    fn stage_times(
        pixels: &[u8],
        width: u32,
        height: u32,
        stride: usize,
    ) -> (f64, f64, usize, f64, usize, f64) {
        let row_bytes = usize::try_from(width).unwrap() * 4;
        let height = usize::try_from(height).unwrap();
        let mut rgba = vec![0u8; row_bytes * height];
        let start = Instant::now();
        for row in 0..height {
            let from = row * stride;
            let to = row * row_bytes;
            convert(
                &pixels[from..from + row_bytes],
                &mut rgba[to..to + row_bytes],
            );
        }
        let convert_ms = duration_ms(start.elapsed());
        std::hint::black_box(&rgba);
        let (zlib6_ms, compressed6) = zlib_at(&rgba, Compression::default());
        let (zlib1_ms, compressed1) = zlib_at(&rgba, Compression::fast());
        let start = Instant::now();
        let encoded = STANDARD.encode(std::hint::black_box(&compressed6));
        let b64_ms = duration_ms(start.elapsed());
        std::hint::black_box(&encoded);
        (
            convert_ms,
            zlib6_ms,
            compressed6.len(),
            zlib1_ms,
            compressed1.len(),
            b64_ms,
        )
    }

    #[cfg(not(debug_assertions))]
    fn zlib_at(rgba: &[u8], level: Compression) -> (f64, Vec<u8>) {
        let start = Instant::now();
        let bytes = zlib_bytes(rgba, level);
        (duration_ms(start.elapsed()), bytes)
    }

    #[cfg(not(debug_assertions))]
    fn zlib_bytes(rgba: &[u8], level: Compression) -> Vec<u8> {
        let mut encoder = ZlibEncoder::new(Vec::new(), level);
        encoder.write_all(rgba).expect("zlib");
        let bytes = encoder.finish().expect("zlib finish");
        std::hint::black_box(bytes)
    }

    #[cfg(not(debug_assertions))]
    fn frame_kind(kind: &str, width: u32, height: u32) -> Vec<u8> {
        let mut pixels =
            vec![0u8; usize::try_from(width).unwrap() * usize::try_from(height).unwrap() * 4];
        let mut state = 0x1234_5678u32;
        let mut next = || {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            u8::try_from(state >> 24).unwrap_or(0)
        };
        for y in 0..height {
            for x in 0..width {
                let i = (usize::try_from(y).unwrap() * usize::try_from(width).unwrap()
                    + usize::try_from(x).unwrap())
                    * 4;
                let (b, g, r, a) = match kind {
                    "flat" if y < 48 => (0x22, 0x7e, 0xe6, 255),
                    "flat" => (0x72, 0x4f, 0x1b, 255),
                    "document" if y < 40 => (0x22, 0x7e, 0xe6, 255),
                    "document" if (x + y * 3) % 17 < 2 => (0x20, 0x20, 0x20, 255),
                    "document" if x < 80 && y % 80 < 40 => (0xf0, 0xe6, 0xd2, 255),
                    "document" => (255, 255, 255, 255),
                    "mixed" if (x + y) % 5 == 0 => {
                        let red = next();
                        let green = next();
                        let blue = next();
                        (blue / 2, green / 2, red / 2, 128)
                    }
                    _ => (next(), next(), next(), 255),
                };
                pixels[i] = b;
                pixels[i + 1] = g;
                pixels[i + 2] = r;
                pixels[i + 3] = a;
            }
        }
        pixels
    }

    /// The pre-word byte loop, kept so the timing test can check the word swap.
    #[cfg(not(debug_assertions))]
    fn convert_bytes(src: &[u8], dst: &mut [u8]) {
        let mut offset = 0;
        while offset < src.len() {
            let blue = src[offset];
            let green = src[offset + 1];
            let red = src[offset + 2];
            let alpha = src[offset + 3];
            dst[offset] = straight(red, alpha);
            dst[offset + 1] = straight(green, alpha);
            dst[offset + 2] = straight(blue, alpha);
            dst[offset + 3] = alpha;
            offset += 4;
        }
    }

    #[cfg(not(debug_assertions))]
    fn time_convert(
        pixels: &[u8],
        width: u32,
        height: u32,
        stride: usize,
        words: bool,
    ) -> (f64, Vec<u8>) {
        let row_bytes = usize::try_from(width).unwrap() * 4;
        let height = usize::try_from(height).unwrap();
        let mut rgba = vec![0u8; row_bytes * height];
        let mut samples = Vec::with_capacity(20);
        for _ in 0..20 {
            let start = Instant::now();
            for row in 0..height {
                let from = row * stride;
                let to = row * row_bytes;
                if words {
                    convert(
                        &pixels[from..from + row_bytes],
                        &mut rgba[to..to + row_bytes],
                    );
                } else {
                    convert_bytes(
                        &pixels[from..from + row_bytes],
                        &mut rgba[to..to + row_bytes],
                    );
                }
            }
            std::hint::black_box(rgba.as_ptr());
            samples.push(start.elapsed());
        }
        samples.sort_unstable();
        (duration_ms(samples[samples.len() / 2]), rgba)
    }

    #[cfg(not(debug_assertions))]
    fn duration_ms(duration: Duration) -> f64 {
        duration.as_secs_f64() * 1e3
    }

    #[cfg(not(debug_assertions))]
    fn duration_stats(samples: &[Duration]) -> (f64, f64, f64, f64) {
        let mut us: Vec<u128> = samples.iter().map(|sample| sample.as_micros()).collect();
        us.sort_unstable();
        let n = us.len();
        let ms = |value: u128| value as f64 / 1000.0;
        let rank = |p: f64| {
            let index = ((n as f64) * p).ceil() as usize;
            us[index.saturating_sub(1).min(n - 1)]
        };
        (ms(us[0]), ms(us[n / 2]), ms(rank(0.90)), ms(us[n - 1]))
    }
}
