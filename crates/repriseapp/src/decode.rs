//! Pluggable image decoders: turn file bytes into a [`Canvas`] fitted to a caller-supplied maximum size, plus the source's own dimensions. [`ImageDecoder`] is `Send + Sync` because Explorer's thumbnail worker decodes from a thread.
//!
//! [`Decoders::default_set`] registers [`ImageCrateDecoder`] (the `image`
//! crate's formats, listed on it), [`HelperDecoder::jxl`] and [`HelperDecoder::avif`]; a caller
//! with a format none covers can [`Decoders::register`] another before or after them.

use std::path::Path;

use reprisefs::icc::Embedded;
use reprisefs::pngturn;
use reprisekit::icon::premultiply;
use reprisekit::icontheme::png_to_canvas_resampled;
use reprisekit::raster::Canvas;

mod dpi;
pub(crate) mod helper;
pub use dpi::dpi;
pub use helper::HelperDecoder;
pub use reprise_decode_protocol::Format;

/// Has every SVG icon this process loads drawn in a confined reprise-decode of its own; a
/// program calls it once as it starts.
pub fn draw_svg_icons_in_helper() {
    reprisekit::icontheme::set_svg_decoder(reprise_decode_protocol::svgclient::icon_decoder());
}

/// A decoded image: `canvas` already fitted to the caller's `max` (never
/// upscaled, box-filtered down), `width`/`height` the source's own
/// dimensions for an infotip or the Tiles view.
pub struct Decoded {
    pub canvas: Canvas,
    pub width: u32,
    pub height: u32,
    /// The color profile `canvas` is in, for a copy to carry: what reprise-decode says of a picture
    /// it did not turn to sRGB. The other formats' is read by [`Decoders::decode_to_save`] alone.
    pub profile: Embedded,
}

/// Why a picture gave nothing.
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
    /// Cheap sniff of `bytes`, so [`Decoders::decode`] only spends real
    /// work on a decoder likely to succeed.
    fn probe(&self, bytes: &[u8]) -> bool;
    fn decode(&self, bytes: &[u8], max: (u32, u32), budget: Budget) -> Result<Decoded, Unread>;
}

pub struct Decoders {
    list: Vec<Box<dyn ImageDecoder>>,
}

impl Decoders {
    pub fn default_set() -> Decoders {
        let mut d = Decoders { list: Vec::new() };
        d.register(Box::new(ImageCrateDecoder));
        d.register(Box::new(HelperDecoder::jxl()));
        d.register(Box::new(HelperDecoder::avif()));
        d
    }

    /// [`Decoders::default_set`] and HEIC, for a program that opens pictures to look at and the
    /// Photos saver's preview: its decoder is a library that may be missing, and says so
    /// ([`Unread::NoDecoder`]).
    pub fn viewer_set() -> Decoders {
        let mut d = Decoders::default_set();
        d.register(Box::new(HelperDecoder::heic()));
        d
    }

    /// [`Decoders::default_set`] without the formats reprise-decode reads, for a picture an app
    /// hands over: a JPEG XL or AVIF from one decodes only in the thumbnailers' jail
    /// ([`crate::thumbs::picture`]).
    pub fn built_in() -> Decoders {
        let mut d = Decoders { list: Vec::new() };
        d.register(Box::new(ImageCrateDecoder));
        d
    }

    pub fn register(&mut self, d: Box<dyn ImageDecoder>) {
        self.list.push(d);
    }

    /// The first decoder's picture; [`Unread::TooLarge`] when any decoder that read the header
    /// found it past `budget`.
    pub fn decode(&self, bytes: &[u8], max: (u32, u32), budget: Budget) -> Result<Decoded, Unread> {
        let mut why = Unread::Unreadable;
        for d in self.list.iter().filter(|d| d.probe(bytes)) {
            match d.decode(bytes, max, budget) {
                Ok(p) => return Ok(p),
                Err(Unread::Unreadable) => {}
                Err(e) => why = e,
            }
        }
        Err(why)
    }

    /// [`Decoders::decode`] at full size with the color profile the pixels are in, for a program
    /// that saves the picture again.
    pub fn decode_to_save(&self, bytes: &[u8], budget: Budget) -> Result<Decoded, Unread> {
        let d = self.decode(bytes, (u32::MAX, u32::MAX), budget)?;
        Ok(match ImageCrateDecoder.probe(bytes) {
            true => Decoded {
                profile: profile(bytes),
                ..d
            },
            false => d,
        })
    }

    /// The picture in `path` under [`Budget::THUMBNAIL`].
    pub fn decode_file(&self, path: &Path, max: (u32, u32)) -> Option<Decoded> {
        let budget = Budget::THUMBNAIL;
        let bytes = match read_capped(path, budget.file) {
            Ok(b) => b,
            Err(e) => {
                log::debug!("decode_file {}: {e}", path.display());
                return None;
            }
        };
        self.decode(&bytes, max, budget).ok()
    }
}

/// What one decode may cost: the bytes of the file and of its decoded pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Budget {
    pub file: u64,
    pub pixels: u64,
}

impl Budget {
    /// Pictures read unasked or for a preview: thumbnails, infotips, the portal's previews.
    pub const THUMBNAIL: Budget = Budget {
        file: MAX_FILE_BYTES,
        pixels: MAX_DECODED_BYTES,
    };

    /// A picture opened to be looked at or edited: [`VIEWER_MAX_BYTES`], or an eighth of the
    /// machine's memory when that is less, but never below [`Budget::THUMBNAIL`].
    pub fn viewer() -> Budget {
        Budget::viewer_for(mem_total())
    }

    /// The decoded picture and its full-size RGBA copy then take under a third of `mem_total`.
    fn viewer_for(mem_total: Option<u64>) -> Budget {
        let pixels = mem_total.map_or(VIEWER_MAX_BYTES, |m| {
            (m / 8).clamp(MAX_DECODED_BYTES, VIEWER_MAX_BYTES)
        });
        Budget {
            file: pixels.max(MAX_FILE_BYTES),
            pixels,
        }
    }
}

pub use reprisefs::sysinfo::mem_total;

/// Bytes a file may hold before it is skipped rather than decoded; the
/// thumbnail worker reads every image in a folder unasked.
pub const MAX_FILE_BYTES: u64 = 64 << 20;

/// Largest decoded buffer, in bytes, a thumbnail may cost. A small file can
/// claim a huge image, and `image`'s own 512 MiB cap is a quarter of the
/// 2 GB machines this runs on. 96 MiB still takes a 24-megapixel RGB photo
/// (72 MiB) or a 24-megapixel RGBA PNG.
pub const MAX_DECODED_BYTES: u64 = 96 << 20;

/// Largest picture a viewer decodes, in bytes of pixels and of file: a 170-megapixel RGB photo.
pub const VIEWER_MAX_BYTES: u64 = 512 << 20;

fn read_capped(path: &Path, cap: u64) -> std::io::Result<Vec<u8>> {
    read_capped_from(std::fs::File::open(path)?, cap)
}

/// The bytes of open file `f`, or `FileTooLarge` when it holds more than `cap`.
pub fn read_capped_from(f: std::fs::File, cap: u64) -> std::io::Result<Vec<u8>> {
    use std::io::{Error, ErrorKind, Read};
    let len = f.metadata()?.len();
    if len > cap {
        return Err(Error::new(ErrorKind::FileTooLarge, "larger than an image"));
    }
    let mut bytes = Vec::with_capacity(len as usize);
    f.take(cap).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// The `image` crate's decoders: PNG, JPEG, GIF, BMP, WebP, TIFF, ICO,
/// QOI, PNM (PBM, PGM, PPM, PAM), Radiance HDR, OpenEXR and DDS. A
/// high-dynamic-range picture is clamped to 8 bits, not tone-mapped:
/// enough for a thumbnail. An Exif orientation (a phone photo taken on
/// its side) is applied, so the thumbnail and `width`/`height` are the
/// picture upright.
pub struct ImageCrateDecoder;

impl ImageDecoder for ImageCrateDecoder {
    fn probe(&self, bytes: &[u8]) -> bool {
        image::guess_format(bytes).is_ok_and(|f| f.reading_enabled())
    }

    fn decode(&self, bytes: &[u8], max: (u32, u32), budget: Budget) -> Result<Decoded, Unread> {
        use image::ImageDecoder as _;
        use image::metadata::Orientation;
        let mut decoder = open_capped(bytes, budget.pixels)?;
        let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
        if orientation == Orientation::NoTransforms
            && let Some(fitted) = png_fitted(bytes, decoder.dimensions(), max)
        {
            return Ok(fitted);
        }
        decode_whole(decoder, orientation, max)
    }
}

/// The color profile a picture of [`ImageCrateDecoder`]'s states, read from its header.
pub fn profile(bytes: &[u8]) -> Embedded {
    use image::ImageDecoder as _;
    let bytes = reprisefs::ico::picture(bytes);
    if pngturn::is_png(bytes) {
        return pngturn::profile(bytes);
    }
    let icc = open_capped(bytes, u64::MAX).map(|mut d| d.icc_profile().ok().flatten());
    match icc.ok().flatten() {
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

/// `decoder`'s whole picture, turned upright by `orientation`, then fitted to `max`.
fn decode_whole(
    decoder: impl image::ImageDecoder,
    orientation: image::metadata::Orientation,
    max: (u32, u32),
) -> Result<Decoded, Unread> {
    use image::DynamicImage as D;
    let mut img = D::from_decoder(decoder).map_err(|_| Unread::Unreadable)?;
    img.apply_orientation(orientation);
    let (width, height) = (img.width(), img.height());
    let (fw, fh) = reprisekit::raster::fit_size(width, height, max);
    // The 8-bit layouts resample from the decoded buffer as it is; only
    // the rest pay for an RGBA8 copy.
    let canvas = match &img {
        D::ImageRgb8(i) => fit_buffer(i, fw, fh),
        D::ImageRgba8(i) => fit_buffer(i, fw, fh),
        D::ImageLuma8(i) => fit_buffer(i, fw, fh),
        D::ImageLumaA8(i) => fit_buffer(i, fw, fh),
        other => fit_buffer(&other.to_rgba8(), fw, fh),
    };
    Ok(Decoded {
        canvas,
        width,
        height,
        profile: Embedded::None,
    })
}

/// A `width` x `height` PNG larger than its fit to `max`, decoded row by row straight into the
/// fit. None for a picture that decodes whole: one that fits as it is, an interlaced one, or one
/// of 16 bits a channel (the row decoder keeps a sample's high byte, the whole decode rounds).
fn png_fitted(bytes: &[u8], (width, height): (u32, u32), max: (u32, u32)) -> Option<Decoded> {
    const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
    let ihdr = bytes.strip_prefix(SIGNATURE)?.get(4..21)?;
    let (depth, interlace) = (ihdr[12], ihdr[16]);
    if !ihdr.starts_with(b"IHDR") || depth > 8 || interlace != 0 {
        return None;
    }
    let (fw, fh) = reprisekit::raster::fit_size(width, height, max);
    if (fw, fh) == (width, height) {
        return None;
    }
    let canvas = png_to_canvas_resampled(bytes, u32::MAX, |_, _| (fw, fh)).ok()?;
    ((canvas.width, canvas.height) == (fw, fh)).then_some(Decoded {
        canvas,
        width,
        height,
        profile: Embedded::None,
    })
}

pub use reprisefs::imagesize::{is_avif, is_heic, is_jxl};

/// The format of `bytes` that only reprise-decode reads, if any.
pub fn helper_format(bytes: &[u8]) -> Option<Format> {
    if is_jxl(bytes) {
        Some(Format::Jxl)
    } else if is_avif(bytes) {
        Some(Format::Avif)
    } else {
        None
    }
}

/// How long one picture may decode in reprise-decode: twice a slow core's time for a lossless
/// JPEG XL at [`MAX_DECODED_BYTES`] (effort 9), where a few bytes a layer can keep a decoder
/// composing layers for hours.
pub const HELPER_TIME_LIMIT: std::time::Duration = std::time::Duration::from_secs(60);

/// The file extensions [`Decoders::default_set`] reads, lower case.
pub const EXTS: [&str; 21] = [
    "png", "apng", "jpg", "jpeg", "jfif", "gif", "bmp", "webp", "tif", "tiff", "ico", "qoi", "pbm",
    "pgm", "ppm", "pnm", "pam", "hdr", "exr", "jxl", "avif",
];

/// The file extensions [`Decoders::viewer_set`] adds.
pub const HEIC_EXTS: [&str; 2] = ["heic", "heif"];

/// Whether `path`'s extension is one of [`EXTS`], in any case.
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

/// One frame of a moving picture, composed onto the ones before it, and how long it shows.
pub struct Frame {
    pub canvas: Canvas,
    pub delay_ms: u32,
}

/// A frame delay of less than this many ms shows for [`SHORT_DELAY_MS`], as GIFs made for
/// browsers expect.
const MIN_DELAY_MS: u32 = 20;
const SHORT_DELAY_MS: u32 = 100;

/// The frames of an animated GIF, PNG or WebP at full size. `None` for a still picture, another
/// format, a canvas past `budget`'s pixels or frames that together pass them: the caller shows
/// the first frame alone from [`Decoders::decode`].
pub fn frames(bytes: &[u8], budget: Budget) -> Option<Vec<Frame>> {
    use image::AnimationDecoder as _;
    use image::codecs::{gif::GifDecoder, webp::WebPDecoder};
    let cur = std::io::Cursor::new(bytes);
    let frames = match image::guess_format(bytes).ok()? {
        image::ImageFormat::Gif => {
            animation_capped(GifDecoder::new(cur).ok()?, budget.pixels)?.into_frames()
        }
        image::ImageFormat::Png => {
            let d = pngturn::decoder(bytes).ok()?;
            if !d.is_apng().ok()? {
                return None;
            }
            animation_capped(d, budget.pixels)?
                .apng()
                .ok()?
                .into_frames()
        }
        image::ImageFormat::WebP => {
            let d = WebPDecoder::new(cur).ok()?;
            if !d.has_animation() {
                return None;
            }
            animation_capped(d, budget.pixels)?.into_frames()
        }
        _ => return None,
    };
    let mut out = Vec::new();
    let mut spent = 0u64;
    for f in frames {
        let f = f.ok()?;
        let (n, d) = f.delay().numer_denom_ms();
        let ms = n.checked_div(d).unwrap_or(0);
        let buf = f.into_buffer();
        spent += u64::from(buf.width()) * u64::from(buf.height()) * 4;
        if spent > budget.pixels {
            return None;
        }
        out.push(Frame {
            canvas: fit_buffer(&buf, buf.width(), buf.height()),
            delay_ms: if ms < MIN_DELAY_MS {
                SHORT_DELAY_MS
            } else {
                ms
            },
        });
    }
    (out.len() > 1).then_some(out)
}

/// Whether `bytes` is a GIF, PNG or WebP of more than one frame, read from its blocks without
/// decoding a frame: true also where [`frames`] gives up on its size.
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

/// `d`, or `None` when one RGBA canvas of its size passes `pixels` bytes. The size is checked
/// before the frame iterator allocates its canvas; the allocation cap covers the canvas and one
/// frame alive together.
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

/// An `image` decoder for `bytes` that has read the header, refused when the
/// format is unknown or the decoded pixels would pass `pixels` bytes.
fn open_capped(bytes: &[u8], pixels: u64) -> Result<impl image::ImageDecoder + '_, Unread> {
    use image::ImageDecoder as _;
    let bytes = reprisefs::ico::picture(bytes);
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| Unread::Unreadable)?;
    let mut limits = image::Limits::default();
    // The other decoders count their pixels in it beside their own buffers; a PNG's counts only
    // its chunks, inflated, and a row.
    let most = match reader.format() {
        Some(image::ImageFormat::Png) => pixels,
        _ => pixels.saturating_mul(2),
    };
    limits.max_alloc = limits.max_alloc.map(|m| m.min(most));
    reader.limits(limits);
    let decoder = reader.into_decoder().map_err(|_| Unread::Unreadable)?;
    if decoder.total_bytes() > pixels {
        return Err(Unread::TooLarge);
    }
    Ok(decoder)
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

    /// An RGBA header one row past MAX_DECODED_BYTES is refused after the
    /// header is read, before any pixel is allocated; one at the limit opens.
    #[test]
    fn open_capped_refuses_a_header_past_the_byte_budget() {
        let rows = (MAX_DECODED_BYTES / 4 / 4096) as u32;
        assert!(open_capped(&png_header(4096, rows), MAX_DECODED_BYTES).is_ok());
        let past = png_header(4096, rows + 1);
        assert!(ImageCrateDecoder.probe(&past));
        assert_eq!(
            open_capped(&past, MAX_DECODED_BYTES).err(),
            Some(Unread::TooLarge)
        );
        assert_eq!(
            ImageCrateDecoder
                .decode(&past, (96, 96), Budget::THUMBNAIL)
                .err(),
            Some(Unread::TooLarge)
        );
        let viewer = Budget {
            file: MAX_FILE_BYTES,
            pixels: 2 * MAX_DECODED_BYTES,
        };
        assert!(
            open_capped(&past, viewer.pixels).is_ok(),
            "a larger budget opens it"
        );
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

    /// Downscaling averages premultiplied pixels: opaque red beside a fully
    /// transparent blue is half-alpha red, with no blue bleeding in.
    #[test]
    fn decode_downscales_premultiplied() {
        let bytes = encode_png(2, 1, &[255, 0, 0, 255, 0, 0, 255, 0]);
        let decoded = ImageCrateDecoder
            .decode(&bytes, (1, 1), Budget::THUMBNAIL)
            .unwrap();
        assert_eq!((decoded.width, decoded.height), (2, 1));
        assert_eq!((decoded.canvas.width, decoded.canvas.height), (1, 1));
        assert_eq!(decoded.canvas.get(0, 0), 0x8080_0000);
    }

    /// A PNG signature, IHDR and an empty IDAT: enough to sniff and to size.
    fn png_header(w: u32, h: u32) -> Vec<u8> {
        png_chunks(w, h, &[])
    }

    /// [`png_header`] with `chunks` (type and data) between the IHDR and the IDAT.
    fn png_chunks(w: u32, h: u32, chunks: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
        let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(&w.to_be_bytes());
        ihdr.extend_from_slice(&h.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        let mut chunk = |kind: &[u8; 4], data: &[u8]| {
            png.extend_from_slice(&(data.len() as u32).to_be_bytes());
            let start = png.len();
            png.extend_from_slice(kind);
            png.extend_from_slice(data);
            let crc = crc32(&png[start..]);
            png.extend_from_slice(&crc.to_be_bytes());
        };
        chunk(b"IHDR", &ihdr);
        for (kind, data) in chunks {
            chunk(kind, data);
        }
        chunk(b"IDAT", &[]);
        png
    }

    fn crc32(data: &[u8]) -> u32 {
        let mut c = 0xFFFF_FFFFu32;
        for &b in data {
            c ^= b as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 {
                    0xEDB8_8320 ^ (c >> 1)
                } else {
                    c >> 1
                };
            }
        }
        !c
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

        let decoded = Decoders::default_set()
            .decode(&bytes, (96, 96), Budget::THUMBNAIL)
            .unwrap();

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
        assert_eq!(
            helper_format(AVIF_HEAD),
            Some(reprise_decode_protocol::Format::Avif)
        );
        assert_eq!(
            helper_format(&[0xff, 0x0a, 0, 0]),
            Some(reprise_decode_protocol::Format::Jxl)
        );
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

    /// A two-frame GIF plays as two frames with their delays; a 0 ms delay shows for 100 ms. A
    /// still GIF and a PNG have no frames.
    #[test]
    fn an_animated_gif_has_its_frames_and_a_still_one_none() {
        use image::codecs::gif::{GifEncoder, Repeat};
        let frame = |rgba: [u8; 4], ms: u32| {
            image::Frame::from_parts(
                image::RgbaImage::from_pixel(2, 2, image::Rgba(rgba)),
                0,
                0,
                image::Delay::from_numer_denom_ms(ms, 1),
            )
        };
        let gif = |frames: Vec<image::Frame>| {
            let mut bytes = Vec::new();
            {
                let mut enc = GifEncoder::new(&mut bytes);
                enc.set_repeat(Repeat::Infinite).unwrap();
                enc.encode_frames(frames).unwrap();
            }
            bytes
        };
        let two = gif(vec![
            frame([255, 0, 0, 255], 250),
            frame([0, 0, 255, 255], 0),
        ]);
        let got = frames(&two, Budget::THUMBNAIL).expect("two frames");
        assert_eq!(got.len(), 2);
        assert_eq!((got[0].delay_ms, got[1].delay_ms), (250, 100));
        assert_eq!(got[0].canvas.get(0, 0), 0xFFFF_0000);
        assert_eq!(got[1].canvas.get(1, 1), 0xFF00_00FF);
        assert!(frames(&gif(vec![frame([0, 255, 0, 255], 100)]), Budget::THUMBNAIL).is_none());
        assert!(frames(&encode_png(1, 1, &[0, 0, 0, 255]), Budget::THUMBNAIL).is_none());
        assert!(animated(&two));
        assert!(
            animated(&two[..two.len() - 3]),
            "cut short inside its second frame"
        );
        assert!(!animated(&gif(vec![frame([0, 255, 0, 255], 100)])));
        assert!(!animated(&encode_png(1, 1, &[0, 0, 0, 255])));
    }

    /// A GIF of a few dozen bytes whose logical screen is 65535x65535 (16 GiB of RGBA) and an
    /// APNG whose IHDR claims as much are refused before their canvas is allocated.
    #[test]
    fn an_animation_with_a_canvas_past_the_budget_has_no_frames() {
        use image::codecs::gif::GifEncoder;
        let dot = |rgba: [u8; 4]| {
            image::Frame::from_parts(
                image::RgbaImage::from_pixel(1, 1, image::Rgba(rgba)),
                0,
                0,
                image::Delay::from_numer_denom_ms(100, 1),
            )
        };
        let mut gif = Vec::new();
        GifEncoder::new(&mut gif)
            .encode_frames(vec![dot([255, 0, 0, 255]), dot([0, 0, 255, 255])])
            .unwrap();
        assert!(
            frames(&gif, Budget::THUMBNAIL).is_some(),
            "the 1x1 screen plays"
        );
        gif[6..10].copy_from_slice(&[0xff; 4]);
        assert!(frames(&gif, Budget::THUMBNAIL).is_none());
        let actl = [0, 0, 0, 2, 0, 0, 0, 0];
        let apng = png_chunks(65535, 65535, &[(b"acTL", &actl)]);
        assert!(frames(&apng, Budget::THUMBNAIL).is_none());
        assert!(
            animated(&gif) && animated(&apng),
            "both still read as animated"
        );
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

    /// The formats turned on beyond PNG, JPEG, BMP and GIF each decode
    /// through the default set from their bytes alone. (HDR, EXR and
    /// DDS are on too; `image` has no 8-bit encoder to make them here.)
    #[test]
    fn decodes_the_further_formats_through_the_default_set() {
        use image::ImageFormat as F;
        let img = image::RgbaImage::from_fn(4, 2, |x, _| image::Rgba([x as u8 * 60, 0, 0, 255]));
        for format in [F::WebP, F::Tiff, F::Ico, F::Qoi, F::Pnm] {
            let mut bytes = std::io::Cursor::new(Vec::new());
            let encoded = if format == F::Pnm {
                image::DynamicImage::ImageRgba8(img.clone())
                    .to_rgb8()
                    .write_to(&mut bytes, format)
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
        enc.write_image(&[9, 9, 9, 255], 1, 1, image::ExtendedColorType::Rgba8)
            .unwrap();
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
        let mut out = vec![
            0, 0, 1, 0, 1, 0, 2, 2, 0, 0, 1, 0, 32, 0, 64, 0, 0, 0, 22, 0, 0, 0,
        ];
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
        let seen = ImageCrateDecoder
            .decode(&bmp_ico(), (96, 96), Budget::THUMBNAIL)
            .unwrap();
        assert_eq!((seen.width, seen.height), (2, 2));
        let at = |x, y| seen.canvas.get(x, y);
        assert_eq!((at(0, 0), at(1, 0)), (0xffff_0000, 0xff00_ff00));
        assert_eq!((at(0, 1), at(1, 1)), (0, 0xffff_ffff));
    }

    /// A JPEG tagged Exif orientation 6 (turn 90 degrees clockwise to
    /// view) decodes upright: 8x4 stored, 4x8 shown, the stored left
    /// (red) half on top and the right (blue) half below.
    #[test]
    fn an_exif_orientation_is_applied() {
        use image::ImageEncoder as _;
        let img = image::RgbImage::from_fn(8, 4, |x, _| {
            image::Rgb(if x < 4 { [255, 0, 0] } else { [0, 0, 255] })
        });
        // A big-endian TIFF header and one IFD entry: Orientation (0x0112),
        // SHORT, count 1, value 6.
        let exif = [
            b'M', b'M', 0, 42, 0, 0, 0, 8, 0, 1, 0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, 6, 0, 0, 0, 0, 0,
            0,
        ];
        let mut bytes = Vec::new();
        let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 100);
        enc.set_exif_metadata(exif.to_vec()).unwrap();
        enc.write_image(img.as_raw(), 8, 4, image::ExtendedColorType::Rgb8)
            .unwrap();
        let decoded = ImageCrateDecoder
            .decode(&bytes, (96, 96), Budget::THUMBNAIL)
            .unwrap();
        assert_eq!((decoded.width, decoded.height), (4, 8));
        assert_eq!(
            reprisefs::imagesize::dimensions(&bytes),
            Some((4, 8)),
            "the header read states the size shown"
        );
        assert_eq!((decoded.canvas.width, decoded.canvas.height), (4, 8));
        let [_, r, _, b] = decoded.canvas.get(1, 1).to_be_bytes();
        assert!(
            r > 200 && b < 60,
            "top is red: {:08x}",
            decoded.canvas.get(1, 1)
        );
        let [_, r, _, b] = decoded.canvas.get(1, 6).to_be_bytes();
        assert!(
            r < 60 && b > 200,
            "bottom is blue: {:08x}",
            decoded.canvas.get(1, 6)
        );
    }

    /// A `w` x `h` PNG of `color` and `depth`: its left half flat, its right half noise, so a
    /// box straddling the edge or a sample off by one shows.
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

    /// The decode today's whole path gives: the `image` crate's picture, then fitted.
    fn whole(bytes: &[u8], max: (u32, u32)) -> Decoded {
        use image::ImageDecoder as _;
        let mut decoder = open_capped(bytes, MAX_DECODED_BYTES).unwrap();
        let orientation = decoder.orientation().unwrap();
        decode_whole(decoder, orientation, max).unwrap()
    }

    #[test]
    fn a_png_larger_than_its_fit_decodes_row_by_row_to_the_whole_decodes_pixels() {
        use png::{BitDepth as D, ColorType as C};
        let palette: Vec<u8> = (0..16u8)
            .flat_map(|i| [i * 16, 255 - i * 9, i * 5])
            .collect();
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
            (
                "palette",
                C::Indexed,
                D::Eight,
                Some(palette.as_slice()),
                None,
            ),
            (
                "palette with alpha",
                C::Indexed,
                D::Eight,
                Some(palette.as_slice()),
                Some(alphas.as_slice()),
            ),
        ];
        for (name, color, depth, plte, trns) in cases {
            for (w, h, max) in [
                (300, 200, (96, 96)),
                (37, 251, (16, 16)),
                (90, 60, (89, 60)),
            ] {
                let bytes = layout_png(w, h, color, depth, |enc| {
                    if let Some(p) = plte {
                        enc.set_palette(p.to_vec());
                    }
                    if let Some(t) = trns {
                        enc.set_trns(t.to_vec());
                    }
                });
                let fitted = png_fitted(&bytes, (w, h), max)
                    .unwrap_or_else(|| panic!("{name} {w}x{h} decodes row by row"));
                let whole = whole(&bytes, max);
                assert_eq!(
                    (fitted.width, fitted.height),
                    (w, h),
                    "{name}: the source's size"
                );
                assert_eq!(
                    (fitted.canvas.width, fitted.canvas.height),
                    (whole.canvas.width, whole.canvas.height),
                    "{name} {w}x{h}: the fit"
                );
                assert!(
                    fitted.canvas.pixels == whole.canvas.pixels,
                    "{name} {w}x{h}: the whole decode's pixels"
                );
                let decoded = ImageCrateDecoder
                    .decode(&bytes, max, Budget::THUMBNAIL)
                    .unwrap();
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
        assert!(
            png_fitted(&small, (90, 60), (96, 96)).is_none(),
            "it fits as it is"
        );

        let deep = layout_png(300, 200, C::Rgba, D::Sixteen, |_| {});
        assert!(
            png_fitted(&deep, (300, 200), (96, 96)).is_none(),
            "16 bits a channel"
        );
        let decoded = ImageCrateDecoder
            .decode(&deep, (96, 96), Budget::THUMBNAIL)
            .unwrap();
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
            writer
                .write_chunk(png::chunk::ChunkType(*b"eXIf"), &exif)
                .unwrap();
            writer.write_image_data(&data).unwrap();
        }
        let decoded = ImageCrateDecoder
            .decode(&turned, (96, 96), Budget::THUMBNAIL)
            .unwrap();
        assert_eq!((decoded.width, decoded.height), (200, 300), "upright");
        assert_eq!((decoded.canvas.width, decoded.canvas.height), (64, 96));
        assert!(decoded.canvas.pixels == whole(&turned, (96, 96)).canvas.pixels);
    }
}
