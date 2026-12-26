//! Pluggable image decoders. [`ImageDecoder`] is `Send + Sync` because Explorer's thumbnail worker
//! decodes from a thread.

use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, sync_channel};

use reprisefs::icc::Embedded;
use reprisefs::{pictures, pngturn};
use reprisekit::icon::premultiply;
use reprisekit::icontheme::png_file_resampled;
use reprisekit::raster::Canvas;

mod dpi;
pub(crate) mod helper;
pub use dpi::{dpi, with_dpi};
pub use helper::{HelperDecoder, Stop};
pub use reprise_decode_protocol::Format;

/// Has every SVG icon this process loads drawn in a confined reprise-decode of its own; a
/// program calls it once as it starts.
pub fn draw_svg_icons_in_helper() {
    reprisekit::icontheme::set_svg_decoder(reprise_decode_protocol::svgclient::icon_decoder());
}

/// `canvas` is fitted to the caller's `max` (never upscaled), `width` and `height` are the source's
/// own.
pub struct Decoded {
    pub canvas: Canvas,
    pub width: u32,
    pub height: u32,
    /// The color profile `canvas` is in, for a copy to carry: what reprise-decode says of a picture
    /// it did not turn to sRGB. The other formats' is read by [`Decoders::decode_to_save`] alone.
    pub profile: Embedded,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unread {
    /// Its pixels, or the memory its decoder asked for, pass the [`Budget`].
    TooLarge,
    /// Not a picture any decoder reads, or cut short.
    Unreadable,
    /// A picture whose decoder is an optional library that is not installed.
    NoDecoder,
}

pub trait ImageDecoder: Send + Sync {
    /// Cheap sniff, so [`Decoders::decode`] only tries a decoder likely to succeed.
    fn probe(&self, bytes: &[u8]) -> bool;
    fn decode(&self, bytes: &[u8], max: (u32, u32), budget: Budget) -> Result<Decoded, Unread>;
}

pub struct Decoders {
    list: Vec<Box<dyn ImageDecoder>>,
}

/// None when a decoder panics, which the panic hook logs: a damaged file is no more than unreadable.
fn guarded<T>(decode: impl FnOnce() -> T) -> Option<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(decode)).ok()
}

impl Decoders {
    pub fn default_set() -> Decoders {
        let mut d = Decoders { list: Vec::new() };
        d.register(Box::new(ImageCrateDecoder));
        d.register(Box::new(HelperDecoder::installed(Format::Jxl, HELPER_TIME_LIMIT)));
        d.register(Box::new(HelperDecoder::installed(Format::Avif, HELPER_TIME_LIMIT)));
        d
    }

    /// HEIC too, for a program that opens pictures to look at: its decoder is a library that may be
    /// missing ([`Unread::NoDecoder`]).
    pub fn viewer_set() -> Decoders {
        Decoders::viewer_set_until(Arc::new(|| false))
    }

    /// [`Decoders::viewer_set`] that gives a picture up once `stop` is true, but one that this
    /// program decodes itself.
    pub fn viewer_set_until(stop: Stop) -> Decoders {
        let mut d = Decoders::built_in();
        for format in [Format::Jxl, Format::Avif, Format::Heic] {
            let helper = HelperDecoder::installed(format, HELPER_TIME_LIMIT);
            d.register(Box::new(helper.until(stop.clone())));
        }
        d
    }

    /// For a picture an app hands over: its JPEG XL or AVIF decodes only in the thumbnailers' jail
    /// ([`crate::thumbs::picture`]).
    pub fn built_in() -> Decoders {
        let mut d = Decoders { list: Vec::new() };
        d.register(Box::new(ImageCrateDecoder));
        d
    }

    pub fn register(&mut self, d: Box<dyn ImageDecoder>) {
        self.list.push(d);
    }

    /// Whether one of them tries a file that starts with `head` ([`head_of`]).
    pub fn claim(&self, head: &[u8]) -> bool {
        self.list.iter().any(|d| d.probe(head))
    }

    /// [`Unread::TooLarge`] when any decoder that read the header found it past `budget`.
    pub fn decode(&self, bytes: &[u8], max: (u32, u32), budget: Budget) -> Result<Decoded, Unread> {
        let mut why = Unread::Unreadable;
        for d in self.list.iter().filter(|d| d.probe(bytes)) {
            match guarded(|| d.decode(bytes, max, budget)).unwrap_or(Err(Unread::Unreadable)) {
                Ok(p) => return Ok(p),
                Err(Unread::Unreadable) => {}
                Err(e) => why = e,
            }
        }
        Err(why)
    }

    /// Full size with the color profile, for a program that saves the picture again.
    pub fn decode_to_save(&self, bytes: &[u8], budget: Budget) -> Result<Decoded, Unread> {
        let d = self.decode(bytes, (u32::MAX, u32::MAX), budget)?;
        Ok(match ImageCrateDecoder.probe(bytes) {
            true => Decoded { profile: profile(bytes), ..d },
            false => d,
        })
    }

    /// Under [`Budget::THUMBNAIL`].
    pub fn decode_file(&self, path: &Path, max: (u32, u32)) -> Option<Decoded> {
        let budget = Budget::THUMBNAIL;
        let bytes = match reprisefs::ops::read_regular(path, budget.file) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::FileTooLarge => {
                let file = std::io::BufReader::new(std::fs::File::open(path).ok()?);
                return png_fitted(file, max, budget.pixels);
            }
            Err(e) => {
                log::debug!("decode_file {}: {e}", path.display());
                return None;
            }
        };
        self.decode(&bytes, max, budget).ok()
    }
}

/// In bytes of the file and of its decoded pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Budget {
    pub file: u64,
    pub pixels: u64,
}

impl Budget {
    /// Pictures read unasked or for a preview: thumbnails, infotips, the portal's previews.
    pub const THUMBNAIL: Budget = Budget { file: MAX_FILE_BYTES, pixels: MAX_DECODED_BYTES };

    /// [`VIEWER_MAX_BYTES`], or an eighth of the machine's memory when that is less, but never
    /// below [`Budget::THUMBNAIL`].
    pub fn viewer() -> Budget {
        Budget::viewer_for(mem_total())
    }

    /// The decoded picture and its full-size RGBA copy then take under a third of `mem_total`.
    fn viewer_for(mem_total: Option<u64>) -> Budget {
        let pixels = mem_total
            .map_or(VIEWER_MAX_BYTES, |m| (m / 8).clamp(MAX_DECODED_BYTES, VIEWER_MAX_BYTES));
        Budget { file: pixels.max(MAX_FILE_BYTES), pixels }
    }
}

pub use reprisefs::sysinfo::mem_total;

/// The thumbnail worker reads every image in a folder unasked.
pub const MAX_FILE_BYTES: u64 = 64 << 20;

/// A small file can claim a huge image, and `image`'s own 512 MiB cap is a quarter of a 2 GB
/// machine. 96 MiB still takes a 24-megapixel RGBA PNG.
pub const MAX_DECODED_BYTES: u64 = 96 << 20;

/// Bytes of pixels and of file: a 170-megapixel RGB photo.
pub const VIEWER_MAX_BYTES: u64 = 512 << 20;

/// The first bytes of `f`, enough for [`Decoders::claim`] and [`helper_format`]; reads on `f` start
/// at its beginning again.
pub fn head_of(f: &mut std::fs::File) -> std::io::Result<Vec<u8>> {
    use std::io::{Read, Seek};
    let mut head = Vec::new();
    f.by_ref().take(4096).read_to_end(&mut head)?;
    f.rewind()?;
    Ok(head)
}

/// `FileTooLarge` when `f` holds more than `cap`.
pub fn read_capped_from(f: std::fs::File, cap: u64) -> std::io::Result<Vec<u8>> {
    reprisefs::ops::read_opened(&f, cap)
}

/// The `image` crate's formats. A high-dynamic-range picture is clamped to 8 bits, not tone-mapped.
/// An Exif orientation is applied, so the picture and `width`/`height` are upright.
pub struct ImageCrateDecoder;

impl ImageDecoder for ImageCrateDecoder {
    fn probe(&self, bytes: &[u8]) -> bool {
        image::guess_format(bytes).is_ok_and(|f| f.reading_enabled())
    }

    fn decode(&self, bytes: &[u8], max: (u32, u32), budget: Budget) -> Result<Decoded, Unread> {
        use image::ImageDecoder as _;
        use image::metadata::Orientation;
        if let Some(d) = jpeg_fitted(bytes, max, budget) {
            return d;
        }
        if let Some(fitted) = png_fitted(std::io::Cursor::new(bytes), max, budget.pixels) {
            return Ok(fitted);
        }
        let mut decoder = open(bytes, budget.pixels)?;
        let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
        decode_whole(capped(decoder, budget.pixels)?, orientation, max)
    }
}

/// None for a picture that decodes whole.
fn jpeg_fitted(bytes: &[u8], max: (u32, u32), budget: Budget) -> Option<Result<Decoded, Unread>> {
    // Twice the fit, as a box of one pixel beside one of two is uneven.
    let cover = |w, h| {
        let (fw, fh) = reprisekit::raster::fit_size(w, h, max);
        ((fw, fh) != (w, h)).then_some((fw * 2, fh * 2))
    };
    let file = std::io::Cursor::new(bytes);
    let d = pictures::jpeg_reduced(file, cover, budget.pixels, with_buffers(budget.pixels))?;
    Some(d.map(|d| fitted(&d.img, d.full, max)).map_err(|pictures::TooLarge| Unread::TooLarge))
}

/// Read from the header of a picture of [`ImageCrateDecoder`]'s.
pub fn profile(bytes: &[u8]) -> Embedded {
    use image::ImageDecoder as _;
    let bytes = reprisefs::ico::picture(bytes);
    if pngturn::is_png(bytes) {
        return guarded(|| pngturn::profile(bytes)).unwrap_or(Embedded::Unfit);
    }
    let icc = guarded(|| open(bytes, u64::MAX).ok()?.icc_profile().ok().flatten());
    match icc.flatten() {
        None if reprisefs::icc::stated(bytes) => Embedded::Unfit,
        icc => Embedded::of(icc),
    }
}

/// Whether picture `file` states a color profile no copy of it carries, `profile` being what its
/// decoder made of it.
pub fn profile_lost(file: &[u8], profile: &Embedded) -> bool {
    let over = pngturn::Over::of(file);
    *profile == Embedded::Unfit || matches!(over, pngturn::Over::Loses(l) if l.profile)
}

fn decode_whole(
    decoder: impl image::ImageDecoder,
    orientation: image::metadata::Orientation,
    max: (u32, u32),
) -> Result<Decoded, Unread> {
    let mut img = image::DynamicImage::from_decoder(decoder).map_err(|_| Unread::Unreadable)?;
    img.apply_orientation(orientation);
    Ok(fitted(&img, (img.width(), img.height()), max))
}

/// `img`, a picture of `width` x `height` or a smaller copy of it, fitted.
fn fitted(img: &image::DynamicImage, (width, height): (u32, u32), max: (u32, u32)) -> Decoded {
    use image::DynamicImage as D;
    let (fw, fh) = reprisekit::raster::fit_size(width, height, max);
    // The 8-bit layouts resample from the decoded buffer; only the rest pay for a copy.
    let canvas = match img {
        D::ImageRgb8(i) => fit_buffer(i, fw, fh),
        D::ImageRgba8(i) => fit_buffer(i, fw, fh),
        D::ImageLuma8(i) => fit_buffer(i, fw, fh),
        D::ImageLumaA8(i) => fit_buffer(i, fw, fh),
        other => fit_buffer(&other.to_rgba8(), fw, fh),
    };
    Decoded { canvas, width, height, profile: Embedded::None }
}

/// Read row by row into the fit, holding at most `pixels` bytes. None for a picture to decode
/// whole.
pub fn png_fitted(
    mut file: impl std::io::BufRead + std::io::Seek,
    max: (u32, u32),
    pixels: u64,
) -> Option<Decoded> {
    use image::ImageDecoder as _;
    use image::metadata::Orientation::NoTransforms;
    const START: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";
    let mut head = [0; 29];
    file.read_exact(&mut head).ok()?;
    file.rewind().ok()?;
    let (depth, interlace) = (head[24], head[28]);
    // Rows keep the high byte of a 16-bit sample, and the whole decode rounds it.
    if !head.starts_with(START) || depth > 8 || interlace != 0 {
        return None;
    }
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(pixels.min(VIEWER_MAX_BYTES));
    let mut decoder = image::codecs::png::PngDecoder::with_limits(&mut file, limits).ok()?;
    let (width, height) = decoder.dimensions();
    if decoder.total_bytes() > VIEWER_MAX_BYTES
        || decoder.orientation().is_ok_and(|turn| turn != NoTransforms)
    {
        return None;
    }
    drop(decoder);
    file.rewind().ok()?;
    let (fw, fh) = reprisekit::raster::fit_size(width, height, max);
    if (fw, fh) == (width, height) {
        return None;
    }
    let rows = u64::from(height.div_ceil(fh));
    if u64::from(width) * (rows + 1) * 4 + u64::from(fw) * u64::from(fh) * 4 > pixels {
        return None;
    }
    let canvas = png_file_resampled(file, (fw, fh)).ok()?;
    ((canvas.width, canvas.height) == (fw, fh)).then_some(Decoded {
        canvas,
        width,
        height,
        profile: Embedded::None,
    })
}

pub use reprisefs::imagesize::{is_avif, is_heic, is_jxl};

/// Only the formats reprise-decode alone reads.
pub fn helper_format(bytes: &[u8]) -> Option<Format> {
    if is_jxl(bytes) {
        Some(Format::Jxl)
    } else if is_avif(bytes) {
        Some(Format::Avif)
    } else {
        None
    }
}

/// Twice a slow core's time for a lossless JPEG XL at [`MAX_DECODED_BYTES`] (effort 9). A few bytes
/// a layer can keep a decoder composing layers for hours.
pub const HELPER_TIME_LIMIT: std::time::Duration = std::time::Duration::from_secs(60);

/// What [`Decoders::default_set`] reads, lower case.
pub const EXTS: [&str; 21] = [
    "png", "apng", "jpg", "jpeg", "jfif", "gif", "bmp", "webp", "tif", "tiff", "ico", "qoi", "pbm",
    "pgm", "ppm", "pnm", "pam", "hdr", "exr", "jxl", "avif",
];

/// What [`Decoders::viewer_set`] adds.
pub const HEIC_EXTS: [&str; 2] = ["heic", "heif"];

/// Whether the extension is one of [`EXTS`].
pub fn is_image(path: &Path) -> bool {
    ends_in(path, &EXTS)
}

/// Whether [`Decoders::viewer_set`] reads files named as `path` is.
pub fn is_viewable(path: &Path) -> bool {
    is_image(path) || ends_in(path, &HEIC_EXTS)
}

fn ends_in(path: &Path, exts: &[&str]) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| exts.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

/// Composed onto the frames before it.
pub struct Frame {
    pub canvas: Canvas,
    pub delay_ms: u32,
}

/// A shorter delay shows for [`SHORT_DELAY_MS`], as GIFs made for browsers expect.
const MIN_DELAY_MS: u32 = 20;
const SHORT_DELAY_MS: u32 = 100;

/// An animation at full size.
pub struct Animation {
    /// All of them, or the first alone where `ahead` gives the others.
    pub frames: Vec<Frame>,
    /// The frames that follow, over and over. Its decoder waits while nobody takes one, and ends
    /// once this is dropped.
    pub ahead: Option<Receiver<Frame>>,
}

/// Bytes of an animation's frames in memory at once, where that is [`LEAST_FRAMES`] or more.
const ANIMATION_BYTES: u64 = 96 << 20;

/// The one shown, two decoded ahead of it and the one its decoder is on.
const LEAST_FRAMES: u64 = 4;

/// The frames of an animated GIF, PNG or WebP. `None` for a still picture, another format, or
/// frames too large for `budget`'s pixels to hold as many as playing them takes.
pub fn frames(bytes: &[u8], budget: Budget) -> Option<Animation> {
    guarded(|| read_frames(bytes, budget)).flatten()
}

fn read_frames(bytes: &[u8], budget: Budget) -> Option<Animation> {
    let mut frames = Vec::new();
    let mut spent = 0u64;
    for f in composed(bytes, budget.pixels)? {
        let f = f?;
        let size = u64::from(f.canvas.width) * u64::from(f.canvas.height) * 4;
        let held = budget.pixels.min(ANIMATION_BYTES).checked_div(size)?.max(LEAST_FRAMES);
        if frames.len() as u64 == held {
            drop(frames);
            let ahead = play(bytes.into(), budget.pixels, held as usize - 2);
            return Some(Animation { frames: vec![ahead.recv().ok()?], ahead: Some(ahead) });
        }
        spent += size;
        if spent > budget.pixels {
            return None;
        }
        frames.push(f);
    }
    (frames.len() > 1).then_some(Animation { frames, ahead: None })
}

/// Plays a file that is cut short up to there.
fn play(bytes: Arc<[u8]>, pixels: u64, ahead: usize) -> Receiver<Frame> {
    let (tx, rx) = sync_channel(ahead);
    std::thread::spawn(move || {
        while let Some(frames) = composed(&bytes, pixels) {
            for f in frames.map_while(|f| f) {
                if tx.send(f).is_err() {
                    return;
                }
            }
        }
    });
    rx
}

/// Each frame, or `None` where the file breaks off.
fn composed(bytes: &[u8], pixels: u64) -> Option<impl Iterator<Item = Option<Frame>> + '_> {
    use image::AnimationDecoder as _;
    use image::codecs::{gif::GifDecoder, webp::WebPDecoder};
    let cur = std::io::Cursor::new(bytes);
    let frames = match image::guess_format(bytes).ok()? {
        image::ImageFormat::Gif => {
            animation_capped(GifDecoder::new(cur).ok()?, pixels)?.into_frames()
        }
        image::ImageFormat::Png => {
            let d = pngturn::decoder(bytes).ok()?;
            if !d.is_apng().ok()? {
                return None;
            }
            animation_capped(d, pixels)?.apng().ok()?.into_frames()
        }
        image::ImageFormat::WebP => {
            let d = WebPDecoder::new(cur).ok()?;
            if !d.has_animation() {
                return None;
            }
            animation_capped(d, pixels)?.into_frames()
        }
        _ => return None,
    };
    Some(frames.map(|f| {
        let f = f.ok()?;
        let (n, d) = f.delay().numer_denom_ms();
        let ms = n.checked_div(d).unwrap_or(0);
        let buf = f.into_buffer();
        Some(Frame {
            canvas: fit_buffer(&buf, buf.width(), buf.height()),
            delay_ms: if ms < MIN_DELAY_MS { SHORT_DELAY_MS } else { ms },
        })
    }))
}

/// Read from the file's blocks without decoding a frame: true also where [`frames`] gives up on the
/// size.
pub fn animated(bytes: &[u8]) -> bool {
    let frames = match image::guess_format(bytes) {
        Ok(image::ImageFormat::Gif) => gif_frames(bytes),
        Ok(image::ImageFormat::Png) => png_frames(bytes),
        Ok(image::ImageFormat::WebP) => webp_frames(bytes),
        _ => None,
    };
    frames.is_some_and(|n| n > 1)
}

/// The frame count an APNG's `acTL` states, or 1 for a PNG whose first `IDAT` comes first.
fn png_frames(b: &[u8]) -> Option<u32> {
    let mut at = 8;
    loop {
        let head = b.get(at..at + 8)?;
        let len = u32::from_be_bytes(head[..4].try_into().ok()?) as usize;
        match &head[4..] {
            b"acTL" => return Some(u32::from_be_bytes(b.get(at + 8..at + 12)?.try_into().ok()?)),
            b"IDAT" => return Some(1),
            _ => at = at.checked_add(12)?.checked_add(len)?,
        }
    }
}

/// A WebP's `ANMF` chunks, counted up to 2.
fn webp_frames(b: &[u8]) -> Option<u32> {
    let mut at = 12;
    let mut n = 0;
    while n < 2 {
        let Some(head) = b.get(at..at + 8) else {
            break;
        };
        let len = u32::from_le_bytes(head[4..].try_into().ok()?) as usize;
        if &head[..4] == b"ANMF" {
            n += 1;
        }
        at = at.checked_add(8)?.checked_add(len + len % 2)?;
    }
    Some(n)
}

/// A GIF's image descriptors, counted up to 2.
fn gif_frames(b: &[u8]) -> Option<u32> {
    let table = |flags: u8| match flags & 0x80 {
        0 => 0,
        _ => 3 << ((flags & 7) + 1),
    };
    let sub_blocks = |mut at: usize| loop {
        let n = usize::from(*b.get(at)?);
        at += 1 + n;
        if n == 0 {
            return Some(at);
        }
    };
    let mut at = 13 + table(*b.get(10)?);
    let mut n = 0;
    while n < 2 {
        match b.get(at) {
            Some(0x2c) => {
                n += 1;
                if n < 2 {
                    at = sub_blocks(at + 10 + table(*b.get(at + 9)?) + 1)?;
                }
            }
            Some(0x21) => at = sub_blocks(at + 2)?,
            _ => break,
        }
    }
    Some(n)
}

/// `None` when one RGBA canvas passes `pixels` bytes, checked before the frame iterator allocates
/// it; the allocation cap covers the canvas and one frame alive together.
fn animation_capped<D: image::ImageDecoder>(mut d: D, pixels: u64) -> Option<D> {
    let (w, h) = d.dimensions();
    if u64::from(w) * u64::from(h) * 4 > pixels {
        return None;
    }
    let mut limits = image::Limits::no_limits();
    limits.max_alloc = Some(2 * pixels);
    d.set_limits(limits).ok()?;
    Some(d)
}

/// The most bytes a decoder that counts its own buffers beside `pixels` bytes of them may take.
fn with_buffers(pixels: u64) -> u64 {
    pixels.saturating_mul(2).min(VIEWER_MAX_BYTES)
}

fn capped<D: image::ImageDecoder>(decoder: D, pixels: u64) -> Result<D, Unread> {
    match decoder.total_bytes() > pixels {
        true => Err(Unread::TooLarge),
        false => Ok(decoder),
    }
}

/// Reads the header only.
fn open(bytes: &[u8], pixels: u64) -> Result<impl image::ImageDecoder + '_, Unread> {
    let bytes = reprisefs::ico::picture(bytes);
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| Unread::Unreadable)?;
    let mut limits = image::Limits::default();
    // The other decoders count their pixels in it beside their own buffers; a PNG's counts only
    // its chunks, inflated, and a row.
    let most = match reader.format() {
        Some(image::ImageFormat::Png) => pixels.min(VIEWER_MAX_BYTES),
        _ => with_buffers(pixels),
    };
    limits.max_alloc = Some(most);
    reader.limits(limits);
    reader.into_decoder().map_err(|_| Unread::Unreadable)
}

fn fit_buffer<P, C>(img: &image::ImageBuffer<P, C>, w: u32, h: u32) -> Canvas
where
    P: image::Pixel<Subpixel = u8>,
    C: std::ops::Deref<Target = [u8]>,
{
    Canvas::resample_box_from(img.width(), img.height(), w, h, |x, y| {
        let [r, g, b, a] = img.get_pixel(x, y).to_rgba().0;
        premultiply(u32::from_be_bytes([a, r, g, b]))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open_capped(bytes: &[u8], pixels: u64) -> Result<impl image::ImageDecoder + '_, Unread> {
        capped(open(bytes, pixels)?, pixels)
    }

    #[test]
    fn a_picture_past_the_budget_is_read_in_part_when_its_fit_is_smaller() {
        let progressive = include_bytes!("../../reprisefs/src/progressive.jpg");
        let png = encode_png(300, 200, &[7; 300 * 200 * 4]);
        let decode = |file: &[u8], max, pixels| {
            let budget = Budget { file: MAX_FILE_BYTES, pixels };
            let d = ImageCrateDecoder.decode(file, max, budget)?;
            Ok(((d.width, d.height), (d.canvas.width, d.canvas.height)))
        };
        // Whole, the JPEG has 9216 bytes of pixels and as many of coefficients.
        for (name, file, max, pixels, want) in [
            ("a JPEG", &progressive[..], (8, 8), 5000, Ok(((64, 48), (8, 6)))),
            ("its coefficients", progressive, (8, 8), 4500, Err(Unread::TooLarge)),
            ("the JPEG whole", progressive, (64, 64), 9215, Err(Unread::TooLarge)),
            ("a PNG", &png, (96, 96), 31_000, Ok(((300, 200), (96, 64)))),
            ("the PNG's rows", &png, (96, 96), 30_000, Err(Unread::TooLarge)),
        ] {
            assert_eq!(decode(file, max, pixels), want, "{name}");
        }
    }

    #[test]
    fn a_jpeg_cut_short_or_in_cmyk_is_fitted_from_the_whole_decode() {
        let progressive = include_bytes!("../../reprisefs/src/progressive.jpg");
        let cmyk = include_bytes!("../../reprisefs/src/cmyk.jpg");
        for (name, file) in
            [("cut short", &progressive[..progressive.len() * 2 / 3]), ("CMYK", cmyk)]
        {
            let d = ImageCrateDecoder.decode(file, (8, 8), Budget::THUMBNAIL).expect(name);
            assert_eq!((d.canvas.width, d.canvas.height), (8, 6), "{name}");
            let [_, r, _, b] = d.canvas.get(0, 0).to_be_bytes();
            assert!(r > 0xc0 && b < 0x40, "{name}: red on the left, {r} {b}");
        }
    }

    #[test]
    fn a_profile_its_decoder_gives_up_on_is_unfit_and_only_a_save_reads_one() {
        let mut icc: Vec<u8> = (0..70_000).map(|i| (i % 253) as u8).collect();
        icc[..4].copy_from_slice(&70_000u32.to_be_bytes());
        icc[16..20].copy_from_slice(b"RGB ");
        icc[36..40].copy_from_slice(b"acsp");
        fn put(mut enc: impl image::ImageEncoder, side: u32, icc: Option<&Vec<u8>>) {
            if let Some(icc) = icc {
                enc.set_icc_profile(icc.clone()).unwrap();
            }
            let px = vec![9; (side * side * 3) as usize];
            let ty = image::ExtendedColorType::Rgb8;
            enc.write_image(&px, side, side, ty).unwrap();
        }
        let jpeg = |icc| {
            let mut out = Vec::new();
            put(image::codecs::jpeg::JpegEncoder::new(&mut out), 4, icc);
            out
        };
        let tiff = |side, icc| {
            let mut out = std::io::Cursor::new(Vec::new());
            put(image::codecs::tiff::TiffEncoder::new(&mut out), side, icc);
            out.into_inner()
        };
        let whole = jpeg(Some(&icc));
        let part = |n: u8| {
            (whole.windows(13))
                .position(|w| w[..12] == *b"ICC_PROFILE\0" && w[12] == n)
                .expect("two parts")
        };
        let with = |at: usize, byte: u8| {
            let mut b = whole.clone();
            b[at] = byte;
            b
        };
        let kept = Embedded::of(Some(icc.clone()));
        assert!(kept.rgb().is_some());
        for (name, file, want) in [
            ("JPEG", whole.clone(), kept.clone()),
            ("JPEG without one", jpeg(None), Embedded::None),
            ("a missing part", with(part(2), b'x'), Embedded::Unfit),
            ("a repeated part", with(part(2) + 12, 1), Embedded::Unfit),
            ("a part 0", with(part(1) + 12, 0), Embedded::Unfit),
            // The TIFF decoder takes a profile of up to a 32nd of its pixels' bytes.
            ("TIFF", tiff(900, Some(&icc)), kept),
            ("TIFF without one", tiff(4, None), Embedded::None),
            ("larger than its TIFF", tiff(4, Some(&icc)), Embedded::Unfit),
        ] {
            assert_eq!(profile(&file), want, "{name}");
            let d = Decoders::built_in();
            let saved = d.decode_to_save(&file, Budget::THUMBNAIL).unwrap();
            assert_eq!(saved.profile, want, "{name}");
            let seen = d.decode(&file, (96, 96), Budget::THUMBNAIL).unwrap();
            assert_eq!(seen.profile, Embedded::None, "{name}");
        }
    }

    #[test]
    fn open_capped_refuses_a_header_past_the_byte_budget() {
        let rows = (MAX_DECODED_BYTES / 4 / 4096) as u32;
        assert!(open_capped(&png_header(4096, rows), MAX_DECODED_BYTES).is_ok());
        let past = png_header(4096, rows + 1);
        assert!(ImageCrateDecoder.probe(&past));
        assert_eq!(open_capped(&past, MAX_DECODED_BYTES).err(), Some(Unread::TooLarge));
        assert_eq!(
            ImageCrateDecoder.decode(&past, (96, 96), Budget::THUMBNAIL).err(),
            Some(Unread::TooLarge)
        );
        let viewer = Budget { file: MAX_FILE_BYTES, pixels: 2 * MAX_DECODED_BYTES };
        assert!(open_capped(&past, viewer.pixels).is_ok(), "a larger budget opens it");
    }

    #[test]
    fn the_viewer_budget_is_an_eighth_of_memory_within_its_bounds() {
        let gib = 1u64 << 30;
        let pixels = |mem| Budget::viewer_for(mem).pixels;
        assert_eq!(pixels(None), VIEWER_MAX_BYTES);
        assert_eq!(pixels(Some(16 * gib)), VIEWER_MAX_BYTES);
        assert_eq!(pixels(Some(2 * gib)), 256 << 20);
        assert_eq!(pixels(Some(gib / 2)), MAX_DECODED_BYTES);
        assert_eq!(Budget::viewer_for(Some(2 * gib)).file, 256 << 20);
        assert_eq!(Budget::viewer_for(Some(gib / 2)).file, MAX_DECODED_BYTES);
    }

    #[test]
    fn decode_downscales_premultiplied() {
        let bytes = encode_png(2, 1, &[255, 0, 0, 255, 0, 0, 255, 0]);
        let decoded = ImageCrateDecoder.decode(&bytes, (1, 1), Budget::THUMBNAIL).unwrap();
        assert_eq!((decoded.width, decoded.height), (2, 1));
        assert_eq!((decoded.canvas.width, decoded.canvas.height), (1, 1));
        assert_eq!(decoded.canvas.get(0, 0), 0x8080_0000);
    }

    /// A PNG signature, IHDR and an empty IDAT: enough to sniff and to size.
    fn png_header(w: u32, h: u32) -> Vec<u8> {
        png_chunks(w, h, &[])
    }

    fn png_chunks(w: u32, h: u32, chunks: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
        let ihdr = [&w.to_be_bytes()[..], &h.to_be_bytes(), &[8, 6, 0, 0, 0]].concat();
        let all = [&[(b"IHDR", &ihdr[..])], chunks, &[(b"IDAT", &[])]].concat();
        let all = all.iter().flat_map(|(kind, data)| pngturn::chunk(**kind, data).unwrap());
        b"\x89PNG\r\n\x1a\n".iter().copied().chain(all).collect()
    }

    fn encode_png(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut bytes, w, h);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut writer = enc.write_header().unwrap();
            writer.write_image_data(rgba).unwrap();
        }
        bytes
    }

    #[test]
    fn decodes_a_png_through_the_default_set() {
        // 4x2, a half-transparent colour top-left and opaque black
        // elsewhere, so a wrong crop or resample shows up as a mismatch.
        let mut rgba = Vec::new();
        for _ in 0..8 {
            rgba.extend_from_slice(&[0, 0, 0, 255]);
        }
        rgba[0..4].copy_from_slice(&[200, 100, 50, 128]);
        let bytes = encode_png(4, 2, &rgba);

        let decoded = Decoders::default_set().decode(&bytes, (96, 96), Budget::THUMBNAIL).unwrap();

        assert_eq!(decoded.width, 4);
        assert_eq!(decoded.height, 2);
        assert_eq!((decoded.canvas.width, decoded.canvas.height), (4, 2));
        let argb = 0x8000_0000 | (200u32 << 16) | (100 << 8) | 50;
        assert_eq!(decoded.canvas.get(0, 0), premultiply(argb));
    }

    /// The first bytes of an AVIF as libavif and ravif write it.
    const AVIF_HEAD: &[u8] = b"\0\0\0\x1cftypavif\0\0\0\0avifmif1miaf\0\0\x01\x0ameta";

    #[test]
    fn the_set_for_an_apps_picture_decodes_no_jxl_or_avif() {
        let jxl = [0xff, 0x0a, 0, 0];
        for bytes in [&jxl[..], AVIF_HEAD] {
            assert!(Decoders::default_set().list.iter().any(|d| d.probe(bytes)));
            assert!(Decoders::built_in().list.iter().all(|d| !d.probe(bytes)));
        }
    }

    #[test]
    fn jpeg_xl_and_avif_are_the_helpers_formats() {
        assert_eq!(helper_format(AVIF_HEAD), Some(reprise_decode_protocol::Format::Avif));
        assert_eq!(helper_format(&[0xff, 0x0a, 0, 0]), Some(reprise_decode_protocol::Format::Jxl));
        assert_eq!(helper_format(b"\x89PNG\r\n\x1a\n"), None);
    }

    #[test]
    fn every_listed_extension_is_a_format_the_decoder_reads() {
        for e in EXTS {
            if e == "jxl" || e == "avif" {
                continue;
            }
            let f = image::ImageFormat::from_extension(e).unwrap_or_else(|| panic!("{e}"));
            assert!(f.reading_enabled(), "{e}");
        }
        for e in ["jxl", "avif"] {
            assert!(
                image::ImageFormat::from_extension(e).is_none_or(|f| !f.reading_enabled()),
                "reprise-decode reads {e}"
            );
        }
        assert!(is_image(Path::new("/home/u/Pictures/Beach.JPG")));
        assert!(!is_image(Path::new("/home/u/notes.txt")));
    }

    /// Of 2x2 frames, each a colour and its delay in ms.
    fn gif(frames: &[([u8; 4], u32)]) -> Vec<u8> {
        let mut bytes = Vec::new();
        let frames = frames.iter().map(|&(rgba, ms)| {
            let img = image::RgbaImage::from_pixel(2, 2, image::Rgba(rgba));
            image::Frame::from_parts(img, 0, 0, image::Delay::from_numer_denom_ms(ms, 1))
        });
        image::codecs::gif::GifEncoder::new(&mut bytes).encode_frames(frames).unwrap();
        bytes
    }

    #[test]
    fn an_animated_gif_has_its_frames_and_a_still_one_none() {
        let two = gif(&[([255, 0, 0, 255], 250), ([0, 0, 255, 255], 0)]);
        let got = frames(&two, Budget::THUMBNAIL).expect("two frames");
        assert!(got.ahead.is_none());
        let got = got.frames;
        assert_eq!(got.len(), 2);
        assert_eq!((got[0].delay_ms, got[1].delay_ms), (250, 100));
        assert_eq!(got[0].canvas.get(0, 0), 0xFFFF_0000);
        assert_eq!(got[1].canvas.get(1, 1), 0xFF00_00FF);
        let one = gif(&[([0, 255, 0, 255], 100)]);
        assert!(frames(&one, Budget::THUMBNAIL).is_none());
        assert!(frames(&encode_png(1, 1, &[0, 0, 0, 255]), Budget::THUMBNAIL).is_none());
        assert!(animated(&two));
        assert!(animated(&two[..two.len() - 3]), "cut short inside its second frame");
        assert!(!animated(&one));
        assert!(!animated(&encode_png(1, 1, &[0, 0, 0, 255])));
    }

    #[test]
    fn an_animation_past_the_budget_is_decoded_as_it_plays_until_it_is_dropped() {
        let five = gif(&[50, 60, 70, 80, 90].map(|ms| ([ms as u8, 0, 0, 255], ms)));
        let play_with = |frames_held: u64| {
            frames(&five, Budget { file: MAX_FILE_BYTES, pixels: frames_held * 16 })
        };
        let long = play_with(4).expect("it plays");
        let first = long.frames.into_iter();
        let shown: Vec<_> = first.chain(long.ahead.expect("a decoder")).take(7).collect();
        let delays: Vec<_> = shown.iter().map(|f| f.delay_ms).collect();
        assert_eq!(delays, [50, 60, 70, 80, 90, 50, 60]);
        assert!(play_with(5).is_some_and(|a| a.frames.len() == 5 && a.ahead.is_none()));
        assert!(play_with(3).is_none(), "no room for the least it takes");

        let bytes: Arc<[u8]> = five.into();
        let ahead = play(bytes.clone(), 64, 2);
        ahead.recv().unwrap();
        assert!(Arc::strong_count(&bytes) == 2, "its decoder waits for the next one to be taken");
        drop(ahead);
        let asked = std::time::Instant::now();
        while Arc::strong_count(&bytes) > 1 {
            assert!(asked.elapsed().as_secs() < 60, "its decoder goes on");
            std::thread::yield_now();
        }
    }

    /// A few dozen bytes that claim a 65535x65535 canvas (16 GiB of RGBA).
    #[test]
    fn an_animation_with_a_canvas_past_the_budget_has_no_frames() {
        let mut gif = gif(&[([255, 0, 0, 255], 100), ([0, 0, 255, 255], 100)]);
        assert!(frames(&gif, Budget::THUMBNAIL).is_some(), "the 2x2 screen plays");
        gif[6..10].copy_from_slice(&[0xff; 4]);
        assert!(frames(&gif, Budget::THUMBNAIL).is_none());
        let actl = [0, 0, 0, 2, 0, 0, 0, 0];
        let apng = png_chunks(65535, 65535, &[(b"acTL", &actl)]);
        assert!(frames(&apng, Budget::THUMBNAIL).is_none());
        assert!(animated(&gif) && animated(&apng), "both still read as animated");
        let one = png_chunks(1, 1, &[(b"acTL", &[0, 0, 0, 1, 0, 0, 0, 0])]);
        assert!(!animated(&one), "an APNG of one frame");
    }

    #[test]
    fn an_animated_webp_reads_as_animated_and_a_still_one_does_not() {
        let mut still = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(2, 2, image::Rgba([9, 9, 9, 255]))
            .write_to(&mut still, image::ImageFormat::WebP)
            .unwrap();
        let still = still.into_inner();
        assert!(!animated(&still));
        let chunk = |fourcc: &[u8], body: &[u8]| {
            let mut c = fourcc.to_vec();
            c.extend_from_slice(&(body.len() as u32).to_le_bytes());
            c.extend_from_slice(body);
            if body.len() % 2 == 1 {
                c.push(0);
            }
            c
        };
        let body = [
            chunk(b"VP8X", &[0x02, 0, 0, 0, 1, 0, 0, 1, 0, 0]),
            chunk(b"ANIM", &[0; 6]),
            chunk(b"ANMF", &[0; 17]),
            chunk(b"ANMF", &[0; 17]),
        ]
        .concat();
        let mut webp = b"RIFF".to_vec();
        webp.extend_from_slice(&(body.len() as u32 + 4).to_le_bytes());
        webp.extend_from_slice(b"WEBP");
        webp.extend_from_slice(&body);
        assert!(animated(&webp));
    }

    #[test]
    fn decoders_with_nothing_registered_decode_nothing() {
        let empty = Decoders { list: Vec::new() };
        let bytes = encode_png(1, 1, &[0, 0, 0, 255]);
        assert_eq!(
            empty.decode(&bytes, (96, 96), Budget::THUMBNAIL).err(),
            Some(Unread::Unreadable)
        );
    }

    /// HDR, EXR and DDS are on too; `image` has no 8-bit encoder to make them here.
    #[test]
    fn decodes_the_further_formats_through_the_default_set() {
        use image::ImageFormat as F;
        let img = image::RgbaImage::from_fn(4, 2, |x, _| image::Rgba([x as u8 * 60, 0, 0, 255]));
        for format in [F::WebP, F::Tiff, F::Ico, F::Qoi, F::Pnm] {
            let mut bytes = std::io::Cursor::new(Vec::new());
            let encoded = if format == F::Pnm {
                image::DynamicImage::ImageRgba8(img.clone()).to_rgb8().write_to(&mut bytes, format)
            } else {
                img.write_to(&mut bytes, format)
            };
            encoded.unwrap_or_else(|e| panic!("{format:?}: {e}"));
            let decoded = Decoders::default_set()
                .decode(bytes.get_ref(), (96, 96), Budget::THUMBNAIL)
                .unwrap_or_else(|e| panic!("{format:?} did not decode: {e:?}"));
            assert_eq!((decoded.width, decoded.height), (4, 2), "{format:?}");
            assert_eq!(decoded.canvas.get(3, 0), 0xffb4_0000, "{format:?}");
        }
    }

    /// An ICO of one 32-bit entry of `side` holding `png`.
    fn ico(side: u8, png: &[u8]) -> Vec<u8> {
        let head = [0, 0, 1, 0, 1, 0, side, side, 0, 0, 1, 0, 32, 0];
        let len = (png.len() as u32).to_le_bytes();
        [&head[..], &len, &22u32.to_le_bytes(), png].concat()
    }

    /// Names the ICO the test reads in a process of its own, whose peak memory is then the read's.
    const BOMB: &str = "REPRISE_TEST_ICO_BOMB";

    #[test]
    fn an_icon_whose_png_has_a_profile_that_inflates_past_the_budget_stays_small_in_memory() {
        if let Some(path) = std::env::var_os(BOMB) {
            let path = Path::new(&path);
            let seen = Decoders::built_in().decode_file(path, (96, 96)).unwrap();
            assert_eq!((seen.width, seen.canvas.get(0, 0)), (1, 0xff09_0909));
            assert_eq!(profile(&std::fs::read(path).unwrap()), Embedded::Unfit);
            let status = std::fs::read_to_string("/proc/self/status").unwrap();
            let peak = status.lines().find_map(|l| l.strip_prefix("VmHWM:"));
            let peak = peak.unwrap().trim().trim_end_matches(" kB");
            assert!(peak.parse::<u64>().unwrap() < 256 << 10, "{peak} kB");
            return;
        }
        use image::ImageEncoder as _;
        let mut png = Vec::new();
        let mut enc = image::codecs::png::PngEncoder::new(&mut png);
        enc.set_icc_profile(vec![0; 384 << 20]).unwrap();
        enc.write_image(&[9, 9, 9, 255], 1, 1, image::ExtendedColorType::Rgba8).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bomb.ico");
        std::fs::write(&path, ico(1, &png)).unwrap();
        let name = std::thread::current().name().unwrap().to_string();
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &name, "--nocapture"])
            .env(BOMB, &path)
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success() && said.contains("1 passed"), "{said}");
    }

    /// An ICO of a 2x2 32-bit BMP: red, green over blue, white, the blue masked out.
    fn bmp_ico() -> Vec<u8> {
        let mut out = vec![0, 0, 1, 0, 1, 0, 2, 2, 0, 0, 1, 0, 32, 0, 64, 0, 0, 0, 22, 0, 0, 0];
        // Its header states the height of the picture and the mask together.
        for n in [40u32, 2, 4, 1 | 32 << 16, 0, 0, 0, 0, 0, 0] {
            out.extend(n.to_le_bytes());
        }
        out.extend([255, 0, 0, 255, 255, 255, 255, 255]);
        out.extend([0, 0, 255, 255, 0, 255, 0, 255]);
        out.extend([0x80, 0, 0, 0, 0, 0, 0, 0]);
        out
    }

    #[test]
    fn an_icos_bmp_picture_is_read_with_its_mask() {
        let seen = ImageCrateDecoder.decode(&bmp_ico(), (96, 96), Budget::THUMBNAIL).unwrap();
        assert_eq!((seen.width, seen.height), (2, 2));
        let at = |x, y| seen.canvas.get(x, y);
        assert_eq!((at(0, 0), at(1, 0)), (0xffff_0000, 0xff00_ff00));
        assert_eq!((at(0, 1), at(1, 1)), (0, 0xffff_ffff));
    }

    /// Orientation 6: turn 90 degrees clockwise to view.
    #[test]
    fn an_exif_orientation_is_applied() {
        use image::ImageEncoder as _;
        let img = image::RgbImage::from_fn(8, 4, |x, _| {
            image::Rgb(if x < 4 { [255, 0, 0] } else { [0, 0, 255] })
        });
        // A big-endian TIFF header and one IFD entry: Orientation (0x0112), SHORT, 6.
        let exif = [
            b'M', b'M', 0, 42, 0, 0, 0, 8, 0, 1, 0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, 6, 0, 0, 0, 0, 0,
            0,
        ];
        let mut bytes = Vec::new();
        let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 100);
        enc.set_exif_metadata(exif.to_vec()).unwrap();
        enc.write_image(img.as_raw(), 8, 4, image::ExtendedColorType::Rgb8).unwrap();
        let decoded = ImageCrateDecoder.decode(&bytes, (96, 96), Budget::THUMBNAIL).unwrap();
        assert_eq!((decoded.width, decoded.height), (4, 8));
        assert_eq!(
            reprisefs::imagesize::dimensions(&bytes),
            Some((4, 8)),
            "the header read states the size shown"
        );
        assert_eq!((decoded.canvas.width, decoded.canvas.height), (4, 8));
        let [_, r, _, b] = decoded.canvas.get(1, 1).to_be_bytes();
        assert!(r > 200 && b < 60, "top is red: {:08x}", decoded.canvas.get(1, 1));
        let [_, r, _, b] = decoded.canvas.get(1, 6).to_be_bytes();
        assert!(r < 60 && b > 200, "bottom is blue: {:08x}", decoded.canvas.get(1, 6));
    }

    /// Left half flat, right half noise, so a box straddling the edge or a sample off by one shows.
    fn layout_png(
        w: u32,
        h: u32,
        color: png::ColorType,
        depth: png::BitDepth,
        extra: impl FnOnce(&mut png::Encoder<&mut Vec<u8>>),
    ) -> Vec<u8> {
        let bits = depth as usize;
        let samples = color.samples();
        let mut data = Vec::new();
        for y in 0..h {
            let mut row = Vec::new();
            for x in 0..w {
                for c in 0..samples {
                    let v = if x < w / 2 {
                        0x9A + c as u32 * 0x11
                    } else {
                        (x * 31 + y * 17 + c as u32 * 7).wrapping_mul(2_654_435_761) >> 13
                    };
                    row.push(v);
                }
            }
            match bits {
                16 => data.extend(row.iter().flat_map(|&v| ((v * 257) as u16).to_be_bytes())),
                8 => data.extend(row.iter().map(|&v| v as u8)),
                _ => {
                    let mask = (1u32 << bits) - 1;
                    let mut packed = vec![0u8; (row.len() * bits).div_ceil(8)];
                    for (i, v) in row.iter().enumerate() {
                        let at = i * bits;
                        packed[at / 8] |= ((v & mask) as u8) << (8 - bits - at % 8);
                    }
                    data.extend(packed);
                }
            }
        }
        if color == png::ColorType::Indexed {
            for v in data.iter_mut() {
                *v %= 16;
            }
        }
        let mut bytes = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut bytes, w, h);
            enc.set_color(color);
            enc.set_depth(depth);
            extra(&mut enc);
            let mut writer = enc.write_header().unwrap();
            writer.write_image_data(&data).unwrap();
        }
        bytes
    }

    /// The `image` crate's picture decoded whole, then fitted.
    fn whole(bytes: &[u8], max: (u32, u32)) -> Decoded {
        use image::ImageDecoder as _;
        let mut decoder = open_capped(bytes, MAX_DECODED_BYTES).unwrap();
        let orientation = decoder.orientation().unwrap();
        decode_whole(decoder, orientation, max).unwrap()
    }

    #[test]
    fn a_png_larger_than_its_fit_decodes_row_by_row_to_the_whole_decodes_pixels() {
        use png::{BitDepth as D, ColorType as C};
        let palette: Vec<u8> = (0..16u8).flat_map(|i| [i * 16, 255 - i * 9, i * 5]).collect();
        let alphas: Vec<u8> = (0..16u8).map(|i| i * 17).collect();
        let cases = [
            ("rgb", C::Rgb, D::Eight, None, None),
            ("rgba", C::Rgba, D::Eight, None, None),
            ("grey", C::Grayscale, D::Eight, None, None),
            ("grey alpha", C::GrayscaleAlpha, D::Eight, None, None),
            ("grey 4-bit", C::Grayscale, D::Four, None, None),
            (
                "rgb with a transparent colour",
                C::Rgb,
                D::Eight,
                None,
                Some([0, 0x9A, 0, 0xAB, 0, 0xBC].as_slice()),
            ),
            ("palette", C::Indexed, D::Eight, Some(palette.as_slice()), None),
            (
                "palette with alpha",
                C::Indexed,
                D::Eight,
                Some(palette.as_slice()),
                Some(alphas.as_slice()),
            ),
        ];
        for (name, color, depth, plte, trns) in cases {
            for (w, h, max) in [(300, 200, (96, 96)), (37, 251, (16, 16)), (90, 60, (89, 60))] {
                let bytes = layout_png(w, h, color, depth, |enc| {
                    if let Some(p) = plte {
                        enc.set_palette(p.to_vec());
                    }
                    if let Some(t) = trns {
                        enc.set_trns(t.to_vec());
                    }
                });
                let fitted = png_fitted(std::io::Cursor::new(&bytes), max, MAX_DECODED_BYTES)
                    .unwrap_or_else(|| panic!("{name} {w}x{h} decodes row by row"));
                let whole = whole(&bytes, max);
                assert_eq!((fitted.width, fitted.height), (w, h), "{name}: the source's size");
                assert_eq!(
                    (fitted.canvas.width, fitted.canvas.height),
                    (whole.canvas.width, whole.canvas.height),
                    "{name} {w}x{h}: the fit"
                );
                assert!(
                    fitted.canvas.pixels == whole.canvas.pixels,
                    "{name} {w}x{h}: the whole decode's pixels"
                );
                let decoded = ImageCrateDecoder.decode(&bytes, max, Budget::THUMBNAIL).unwrap();
                assert!(
                    decoded.canvas.pixels == whole.canvas.pixels,
                    "{name}: through the decoder"
                );
            }
        }
    }

    #[test]
    fn a_png_that_fits_a_16_bit_one_or_a_turned_one_keeps_the_whole_decode() {
        use png::{BitDepth as D, ColorType as C};
        let small = layout_png(90, 60, C::Rgba, D::Eight, |_| {});
        assert!(png_fitted(std::io::Cursor::new(&small), (96, 96), MAX_DECODED_BYTES).is_none());

        let deep = layout_png(300, 200, C::Rgba, D::Sixteen, |_| {});
        assert!(
            png_fitted(std::io::Cursor::new(&deep), (96, 96), MAX_DECODED_BYTES).is_none(),
            "16 bits a channel"
        );
        let decoded = ImageCrateDecoder.decode(&deep, (96, 96), Budget::THUMBNAIL).unwrap();
        assert!(decoded.canvas.pixels == whole(&deep, (96, 96)).canvas.pixels);
        let rows = reprisekit::icontheme::png_to_canvas_resampled(&deep, 300, |_, _| (96, 64));
        assert!(
            rows.unwrap().pixels != decoded.canvas.pixels,
            "a row decode of 16 bits gives other pixels"
        );

        // Orientation (0x0112) 6: the picture is shown a quarter turn clockwise.
        let exif = [
            b'M', b'M', 0, 42, 0, 0, 0, 8, 0, 1, 0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, 6, 0, 0, 0, 0, 0,
            0,
        ];
        let mut turned = Vec::new();
        {
            let data = vec![0x40u8; 300 * 200 * 4];
            let mut enc = png::Encoder::new(&mut turned, 300, 200);
            enc.set_color(C::Rgba);
            let mut writer = enc.write_header().unwrap();
            writer.write_chunk(png::chunk::ChunkType(*b"eXIf"), &exif).unwrap();
            writer.write_image_data(&data).unwrap();
        }
        let decoded = ImageCrateDecoder.decode(&turned, (96, 96), Budget::THUMBNAIL).unwrap();
        assert_eq!((decoded.width, decoded.height), (200, 300), "upright");
        assert_eq!((decoded.canvas.width, decoded.canvas.height), (64, 96));
        assert!(decoded.canvas.pixels == whole(&turned, (96, 96)).canvas.pixels);
    }
}
