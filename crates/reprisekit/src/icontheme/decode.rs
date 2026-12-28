use crate::icon::{centred, premultiply};
use crate::raster::{Canvas, grown_size};
use std::borrow::Cow;
use std::collections::BTreeSet;
use std::io::{BufRead, Seek};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// From a file or peer; bounds decode buffers at 4 MiB.
pub const MAX_ICON_DIMENSION: u32 = 1024;
const _: () = assert!(MAX_ICON_DIMENSION <= reprisesvg::MAX_SIDE);

/// `rgba` is straight-alpha; None if it is shorter than `w * h` pixels.
pub fn canvas_from_rgba(w: u32, h: u32, rgba: &[u8]) -> Option<Canvas> {
    if rgba.len() < w as usize * h as usize * 4 {
        return None;
    }
    let mut c = Canvas::new(w, h);
    for (i, px) in rgba.as_chunks::<4>().0.iter().take((w * h) as usize).enumerate() {
        c.pixels[i] = premultiplied(px);
    }
    Some(c)
}

fn premultiplied(px: &[u8; 4]) -> u32 {
    premultiply((px[3] as u32) << 24 | (px[0] as u32) << 16 | (px[1] as u32) << 8 | px[2] as u32)
}

/// [`Canvas::resample_box`] of a PNG at `size(width, height)`, never larger, holding one output
/// row's source rows. An interlaced one decodes whole, up to [`MAX_ICON_DIMENSION`] a side.
pub fn png_to_canvas_resampled(
    bytes: &[u8],
    max_side: u32,
    size: impl FnOnce(u32, u32) -> (u32, u32),
) -> Result<Canvas, String> {
    let reader = png_reader(std::io::Cursor::new(bytes))?;
    let (sw, sh) = (reader.info().width, reader.info().height);
    if sw == 0 || sh == 0 || sw > max_side || sh > max_side {
        return Err(format!("refusing a {sw}x{sh} png"));
    }
    let (w, h) = size(sw, sh);
    let (w, h) = (w.clamp(1, sw), h.clamp(1, sh));
    if reader.info().interlaced {
        drop(reader);
        return Ok(png_to_canvas(bytes, max_side.min(MAX_ICON_DIMENSION))?.resample_box(w, h));
    }
    shrunk(reader, (w, h))
}

/// The same of a file read as it decodes, for one that is not interlaced; `size` is within its own.
pub fn png_file_resampled(file: impl BufRead + Seek, size: (u32, u32)) -> Result<Canvas, String> {
    shrunk(png_reader(file)?, size)
}

fn png_reader<R: BufRead + Seek>(file: R) -> Result<png::Reader<R>, String> {
    let mut decoder = png::Decoder::new(file);
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    decoder.read_info().map_err(|e| format!("bad png header: {e}"))
}

fn shrunk(
    mut reader: png::Reader<impl BufRead + Seek>,
    (w, h): (u32, u32),
) -> Result<Canvas, String> {
    let (sw, sh) = (reader.info().width, reader.info().height);
    let (color, _) = reader.output_color_type();
    let mut out = Canvas::new(w, h);
    // Row `y` averages source rows as `resample_box` splits them; `h <= sh` keeps each band at
    // least one row tall.
    let mut band: Vec<u32> = Vec::new();
    let (mut y, mut sy) = (0u32, 0u64);
    while y < h {
        let row = reader
            .next_row()
            .map_err(|e| format!("png data: {e}"))?
            .ok_or("png data shorter than its header")?;
        let rgba = png_rgba(row.data(), color).ok_or("unsupported png color type")?;
        let row = rgba.as_chunks::<4>().0;
        if row.len() < sw as usize {
            return Err("png row shorter than its header".into());
        }
        band.extend(row[..sw as usize].iter().map(premultiplied));
        sy += 1;
        if sy == (y as u64 + 1) * sh as u64 / h as u64 {
            let rows = (band.len() / sw as usize) as u32;
            let line = Canvas::resample_box_from(sw, rows, w, 1, |x, by| {
                band[by as usize * sw as usize + x as usize]
            });
            let at = y as usize * w as usize;
            out.pixels[at..at + w as usize].copy_from_slice(&line.pixels);
            band.clear();
            y += 1;
        }
    }
    Ok(out)
}

/// Refuses a side past `max_side`.
pub fn png_to_canvas(bytes: &[u8], max_side: u32) -> Result<Canvas, String> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(|e| format!("bad png header: {e}"))?;
    // Checked before the buffer is sized, so a lying header costs nothing.
    let (hw, hh) = (reader.info().width, reader.info().height);
    if hw == 0 || hh == 0 || hw > max_side || hh > max_side {
        return Err(format!("refusing a {hw}x{hh} png"));
    }
    let size = reader.output_buffer_size().ok_or("png output buffer overflows")?;
    let mut buf = vec![0u8; size];
    let info = reader.next_frame(&mut buf).map_err(|e| format!("png data: {e}"))?;
    let (w, h) = (info.width, info.height);
    let rgba = png_rgba(&buf[..info.buffer_size()], info.color_type)
        .ok_or("unsupported png color type")?;
    canvas_from_rgba(w, h, &rgba).ok_or_else(|| "png data shorter than its header".into())
}

/// 8-bit pixels as RGBA. None for indexed, which `EXPAND` has already widened.
pub(crate) fn png_rgba(buf: &[u8], color_type: png::ColorType) -> Option<Cow<'_, [u8]>> {
    use png::ColorType as C;
    Some(match color_type {
        C::Rgba => Cow::Borrowed(buf),
        C::Rgb => buf
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect::<Vec<u8>>()
            .into(),
        C::GrayscaleAlpha => buf
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[0], p[0], p[1]])
            .collect::<Vec<u8>>()
            .into(),
        C::Grayscale => buf.iter().flat_map(|&g| [g, g, g, 255]).collect::<Vec<u8>>().into(),
        C::Indexed => return None,
    })
}

/// Refuses a side past `max_side` before sizing the buffer.
fn jpeg_to_canvas(bytes: &[u8], max_side: u32) -> Result<Canvas, String> {
    use zune_jpeg::zune_core::{colorspace::ColorSpace, options::DecoderOptions};
    let options = DecoderOptions::default()
        .set_max_width(max_side as usize)
        .set_max_height(max_side as usize)
        .jpeg_set_out_colorspace(ColorSpace::RGBA);
    let mut decoder =
        zune_jpeg::JpegDecoder::new_with_options(std::io::Cursor::new(bytes), options);
    let rgba = decoder.decode().map_err(|e| format!("jpeg: {e:?}"))?;
    let (w, h) = decoder.dimensions().ok_or("jpeg without a size")?;
    let (w, h) = (
        u32::try_from(w).map_err(|e| e.to_string())?,
        u32::try_from(h).map_err(|e| e.to_string())?,
    );
    canvas_from_rgba(w, h, &rgba).ok_or_else(|| "jpeg data shorter than its header".into())
}

/// `c` at `px` square, shape kept: cropped to its ink when bigger, grown when smaller.
fn fit_raster(c: &Canvas, px: u32) -> Canvas {
    let (w, h) = (c.width, c.height);
    if (w, h) == (px, px) {
        c.clone()
    } else if w > px || h > px {
        shrink_to_ink(c, px)
    } else {
        let (tw, th) = grown_size(w, h, (px, px));
        centred(c.resample_box(tw, th), px)
    }
}

/// Below it a pixel is not ink: a faint halo must not defeat the crop.
const INK_ALPHA: u32 = 16;

/// Fits the ink to `px` square, aspect kept, so a padded 128 px icon is not smaller than its
/// neighbours.
fn shrink_to_ink(c: &Canvas, px: u32) -> Canvas {
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
    for y in 0..c.height {
        for x in 0..c.width {
            if c.get(x as i32, y as i32) >> 24 >= INK_ALPHA {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x + 1);
                y1 = y1.max(y + 1);
            }
        }
    }
    if x0 >= x1 || y0 >= y1 {
        return c.resample_box(px, px);
    }
    let (bw, bh) = (x1 - x0, y1 - y0);
    let mut ink = Canvas::new(bw, bh);
    for y in 0..bh {
        for x in 0..bw {
            ink.pixels[(y * bw + x) as usize] = c.get((x0 + x) as i32, (y0 + y) as i32);
        }
    }
    let (tw, th) = grown_size(bw, bh, (px, px));
    centred(ink.resample_box(tw, th), px)
}

/// Per size asked, premultiplied ARGB words, or why there are none. `Err` when the decoder drew
/// nothing through no fault of the icon: how long until it draws again, `None` for never.
pub type SvgDrawn = Result<Vec<Result<Vec<u32>, String>>, Option<Duration>>;

/// Takes an SVG file's bytes and the sizes.
pub type SvgDecoder = dyn Fn(&[u8], &[u32]) -> SvgDrawn + Send + Sync;

static SVG_DECODER: OnceLock<Box<SvgDecoder>> = OnceLock::new();

/// `decoder` draws every SVG icon of this process from then on; a later call is ignored. Without
/// one the process draws them itself, as tests and the gallery do.
pub fn set_svg_decoder(decoder: impl Fn(&[u8], &[u32]) -> SvgDrawn + Send + Sync + 'static) {
    if SVG_DECODER.set(Box::new(decoder)).is_err() {
        log::debug!("an svg decoder is already set");
    }
}

/// Icons the decoder answered `Err(Some(_))` for.
static HELD: AtomicU64 = AtomicU64::new(0);
/// When the latest of those waits ends, in ms from [`start`].
static HELD_UNTIL_MS: AtomicU64 = AtomicU64::new(0);

fn start() -> Instant {
    static START: OnceLock<Instant> = OnceLock::new();
    *START.get_or_init(Instant::now)
}

fn ms_from_start(wait: Duration) -> u64 {
    let ms = start().elapsed().saturating_add(wait).as_millis();
    u64::try_from(ms).unwrap_or(u64::MAX)
}

fn held(wait: Duration) {
    // The end goes in first, so a reader that sees the count sees the end too.
    HELD_UNTIL_MS.fetch_max(ms_from_start(wait), Ordering::SeqCst);
    HELD.fetch_add(1, Ordering::SeqCst);
}

/// Icons the SVG decoder could not draw yet; a count that changed over a decode may include it.
pub(super) fn held_count() -> u64 {
    HELD.load(Ordering::SeqCst)
}

/// The count, when it is no longer `seen` and the decoder draws again: a cache then forgets its
/// misses.
pub(super) fn held_misses_over(seen: u64) -> Option<u64> {
    let held = HELD.load(Ordering::SeqCst);
    let over = ms_from_start(Duration::ZERO) >= HELD_UNTIL_MS.load(Ordering::SeqCst);
    (held != seen && over).then_some(held)
}

/// Refused files kept at most: a peer can name any number.
pub(super) const REFUSED_MAX: usize = 64;

/// False for a file refused before, whose reason is in the log: each of its sizes is asked for on
/// its own.
pub(super) fn first_refused(path: &Path) -> bool {
    static REFUSED: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());
    let mut refused = reprisexdg::mutex::lock(&REFUSED);
    if refused.len() == REFUSED_MAX && !refused.contains(path) {
        refused.clear();
    }
    refused.insert(path.to_owned())
}

/// Drawn at each of `sizes`, each within 1..=[`MAX_ICON_DIMENSION`].
fn decode_svg(path: &Path, bytes: &[u8], sizes: &[u32]) -> Vec<Option<Canvas>> {
    let drawn = match SVG_DECODER.get() {
        Some(decoder) => decoder(bytes, sizes),
        None => Ok(match reprisesvg::Svg::parse(bytes) {
            Ok(svg) => sizes.iter().map(|&px| svg.draw(px)).collect(),
            Err(why) => vec![Err(why); sizes.len()],
        }),
    };
    let drawn = match drawn {
        Ok(drawn) => drawn,
        Err(wait) => {
            log::debug!("icon {}: not drawn, the svg decoder is down", path.display());
            if let Some(wait) = wait {
                held(wait);
            }
            return vec![None; sizes.len()];
        }
    };
    let mut drawn = drawn.into_iter();
    let mut canvas = |px: u32| {
        let pixels = drawn.next().unwrap_or_else(|| Err("no picture drawn".into()));
        match pixels {
            // The decoder draws no text, so an icon drawn only in text comes out blank: it counts
            // as no icon.
            Ok(pixels) if pixels.iter().all(|p| p >> 24 == 0) => {
                log::debug!("icon {}: nothing drawn at {px} px", path.display());
                None
            }
            Ok(pixels) if pixels.len() == px as usize * px as usize => {
                let mut c = Canvas::new(px, px);
                c.pixels = pixels;
                Some(c)
            }
            Ok(pixels) => {
                let n = pixels.len();
                log::warn!("icon {}: {n} pixels drawn for {px} px", path.display());
                None
            }
            Err(why) => {
                if first_refused(path) {
                    log::warn!("icon {}: {why}", path.display());
                }
                None
            }
        }
    };
    sizes.iter().map(|&px| canvas(px)).collect()
}

/// A PNG, JPEG or SVG at `px` square; XPM is not decoded. Sizes past [`MAX_ICON_DIMENSION`] are
/// refused.
pub fn decode(path: &Path, px: u32) -> Option<Canvas> {
    decode_at(path, &[px], read_icon).pop().flatten()
}

fn fits(px: &u32) -> bool {
    (1..=MAX_ICON_DIMENSION).contains(px)
}

/// [`decode`] at each of `sizes`, with the file read and decoded once.
fn decode_at(
    path: &Path,
    sizes: &[u32],
    read: impl FnOnce(&Path) -> Option<Vec<u8>>,
) -> Vec<Option<Canvas>> {
    match sizes.iter().any(fits).then(|| read(path)).flatten() {
        Some(bytes) => decode_bytes_at(path, &bytes, sizes),
        None => vec![None; sizes.len()],
    }
}

/// [`decode`], with whether the file holds text, which the drawing lacks.
pub(super) fn decode_lettered(path: &Path, px: u32) -> Option<(Canvas, bool)> {
    let bytes = fits(&px).then(|| read_icon(path)).flatten()?;
    decode_bytes(path, &bytes, px).map(|c| (c, holds_text(&bytes)))
}

/// Of an SVG's `<text>`, blank ones aside. It looks for the tags, as only the SVG decoder parses a
/// file that a peer may have chosen.
fn holds_text(bytes: &[u8]) -> bool {
    std::str::from_utf8(bytes).is_ok_and(|svg| {
        svg.split("<text").skip(1).any(|rest| {
            let text = rest.split_once("</text>").map_or(rest, |(text, _)| text);
            let mut tags = text.split('<').filter_map(|tag| tag.split_once('>'));
            tags.any(|(_, words)| !words.trim().is_empty())
        })
    })
}

/// None also when the file is not to be read as an icon.
pub fn read_icon(path: &Path) -> Option<Vec<u8>> {
    // Before opening: a client-supplied path like `/dev/zero` must not be read.
    if !is_icon_file(path) {
        log::debug!("icon {}: unsupported file type", path.display());
        return None;
    }
    read_icon_file(path).inspect_err(|e| log::warn!("icon {}: {e}", path.display())).ok()
}

pub fn is_icon_file(path: &Path) -> bool {
    let ext = path.extension().and_then(|e| e.to_str());
    ext.is_some_and(|e| ["png", "svg", "jpg", "jpeg"].iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// For an icon file a peer named, read elsewhere within [`MAX_ICON_BYTES`].
pub fn decode_bytes(path: &Path, bytes: &[u8], px: u32) -> Option<Canvas> {
    decode_bytes_at(path, bytes, &[px]).pop().flatten()
}

/// Decoded once for all of `sizes`.
pub fn decode_bytes_at(path: &Path, bytes: &[u8], sizes: &[u32]) -> Vec<Option<Canvas>> {
    let fitting: Vec<u32> = sizes.iter().copied().filter(fits).collect();
    // Not the extension: themes ship PNGs named `.svg`.
    let raster = if bytes.starts_with(PNG_SIGNATURE) {
        Some(png_to_canvas(bytes, MAX_ICON_DIMENSION))
    } else if bytes.starts_with(JPEG_SIGNATURE) {
        Some(jpeg_to_canvas(bytes, MAX_ICON_DIMENSION))
    } else {
        None
    };
    let drawn = match raster {
        Some(Ok(c)) => fitting.iter().map(|&px| Some(fit_raster(&c, px))).collect(),
        Some(Err(e)) => {
            if first_refused(path) {
                log::warn!("icon {}: {e}", path.display());
            }
            Vec::new()
        }
        None => decode_svg(path, bytes, &fitting),
    };
    let mut drawn = drawn.into_iter();
    (sizes.iter()).map(|px| if fits(px) { drawn.next().flatten() } else { None }).collect()
}

/// As [`IconCache::get`](super::IconCache::get) loads it, for a host that reads files off its loop
/// and hands them to [`IconCache::put_file`](super::IconCache::put_file).
pub fn decode_file(path: &Path, px: i32, scale: i32) -> Option<Canvas> {
    decode_file_at(path, &[px], scale).pop().flatten()
}

/// [`decode_file`] at each of `sizes`, with the file read and decoded once.
pub fn decode_file_at(path: &Path, sizes: &[i32], scale: i32) -> Vec<Option<Canvas>> {
    decode_file_with(path, sizes, scale, read_icon)
}

/// [`decode_file_at`] for a host whose `read` limits how long [`read_icon`] may take.
pub fn decode_file_with(
    path: &Path,
    sizes: &[i32],
    scale: i32,
    read: impl FnOnce(&Path) -> Option<Vec<u8>>,
) -> Vec<Option<Canvas>> {
    // 0 is a size that decodes to nothing.
    let device = |px: &i32| px.checked_mul(scale).and_then(|px| px.try_into().ok()).unwrap_or(0);
    let sizes: Vec<u32> = sizes.iter().map(device).collect();
    (decode_at(path, &sizes, read).into_iter()).map(|c| c.map(|c| c.at_scale(scale))).collect()
}

const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
const JPEG_SIGNATURE: &[u8] = b"\xff\xd8\xff";

pub const MAX_ICON_BYTES: u64 = 8 << 20;

/// Held `O_PATH` until it is known to be a regular file (a peer-chosen FIFO or device is never
/// opened), then opened non-blocking.
pub(super) fn open_icon_file(path: &Path) -> std::io::Result<std::fs::File> {
    use std::io::{Error, ErrorKind};
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    let held = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_PATH).open(path)?;
    if !held.metadata()?.file_type().is_file() {
        return Err(Error::new(ErrorKind::InvalidInput, "not a regular file"));
    }
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(format!("/proc/self/fd/{}", held.as_raw_fd()))
}

/// Capped at [`MAX_ICON_BYTES`].
pub(super) fn read_icon_file(path: &Path) -> std::io::Result<Vec<u8>> {
    use std::io::{Error, ErrorKind, Read};
    let f = open_icon_file(path)?;
    let meta = f.metadata()?;
    if meta.len() > MAX_ICON_BYTES {
        return Err(Error::new(ErrorKind::InvalidData, "larger than an icon"));
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    f.take(MAX_ICON_BYTES).read_to_end(&mut bytes)?;
    Ok(bytes)
}
