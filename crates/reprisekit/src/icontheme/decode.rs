use crate::icon::premultiply;
use crate::raster::Canvas;
use std::borrow::Cow;
use std::path::Path;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// Largest icon side accepted from a file or peer; bounds decode buffers at 4 MiB.
pub const MAX_ICON_DIMENSION: u32 = 1024;
const _: () = assert!(MAX_ICON_DIMENSION <= reprisesvg::MAX_SIDE);

/// RGBA8 straight-alpha to a premultiplied canvas; None if `rgba` is shorter than `w * h` pixels.
pub fn canvas_from_rgba(w: u32, h: u32, rgba: &[u8]) -> Option<Canvas> {
    if rgba.len() < w as usize * h as usize * 4 {
        return None;
    }
    let mut c = Canvas::new(w, h);
    for (i, px) in rgba
        .as_chunks::<4>()
        .0
        .iter()
        .take((w * h) as usize)
        .enumerate()
    {
        c.pixels[i] = premultiplied(px);
    }
    Some(c)
}

fn premultiplied(px: &[u8; 4]) -> u32 {
    premultiply((px[3] as u32) << 24 | (px[0] as u32) << 16 | (px[1] as u32) << 8 | px[2] as u32)
}

/// A PNG decoded straight into the `w` x `h` that `size(width, height)` picks (never larger than
/// the PNG), the same box average as [`Canvas::resample_box`]. It holds only the source rows of
/// one output row. An interlaced PNG up to [`MAX_ICON_DIMENSION`] a side is decoded whole; a
/// larger one reads only the Adam7 passes whose picture is at least `w` x `h`, refused when that
/// picture passes [`MAX_ICON_DIMENSION`] a side.
pub fn png_to_canvas_resampled(
    bytes: &[u8],
    max_side: u32,
    size: impl FnOnce(u32, u32) -> (u32, u32),
) -> Result<Canvas, String> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder
        .read_info()
        .map_err(|e| format!("bad png header: {e}"))?;
    let (sw, sh) = (reader.info().width, reader.info().height);
    if sw == 0 || sh == 0 || sw > max_side || sh > max_side {
        return Err(format!("refusing a {sw}x{sh} png"));
    }
    let (w, h) = size(sw, sh);
    let (w, h) = (w.clamp(1, sw), h.clamp(1, sh));
    if reader.info().interlaced {
        if sw.max(sh) > MAX_ICON_DIMENSION {
            return adam7_resampled(&mut reader, (sw, sh), (w, h));
        }
        drop(reader);
        return Ok(png_to_canvas(bytes, max_side)?.resample_box(w, h));
    }
    let (color, _) = reader.output_color_type();
    let mut out = Canvas::new(w, h);
    // Output row `y` averages source rows `y * sh / h` up to `(y + 1) * sh / h`, as
    // `resample_box` splits them; `h <= sh` keeps each band at least one row tall.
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

/// Adam7's passes in order: column step and offset, row step and offset.
const ADAM7: [(u32, u32, u32, u32); 7] = [
    (8, 0, 8, 0),
    (8, 4, 8, 0),
    (4, 0, 8, 4),
    (4, 2, 4, 0),
    (2, 0, 4, 2),
    (2, 1, 2, 0),
    (1, 0, 2, 1),
];

/// The column and row steps of the grid that Adam7's passes up to each one fill together.
const ADAM7_GRID: [(u32, u32); 7] = [(8, 8), (4, 8), (4, 4), (2, 4), (2, 2), (1, 2), (1, 1)];

/// An interlaced `sw` x `sh` PNG resampled to `w` x `h` from the grid of its first passes that
/// is at least `w` x `h`; the rest of the data is never read.
fn adam7_resampled<R: std::io::BufRead + std::io::Seek>(
    reader: &mut png::Reader<R>,
    (sw, sh): (u32, u32),
    (w, h): (u32, u32),
) -> Result<Canvas, String> {
    let last = (ADAM7_GRID.iter())
        .position(|&(gx, gy)| sw.div_ceil(gx) >= w && sh.div_ceil(gy) >= h)
        .unwrap_or(ADAM7_GRID.len() - 1);
    let (gx, gy) = ADAM7_GRID[last];
    let (gw, gh) = (sw.div_ceil(gx), sh.div_ceil(gy));
    if gw.max(gh) > MAX_ICON_DIMENSION {
        return Err(format!("refusing {gw}x{gh} of an interlaced png"));
    }
    let (color, _) = reader.output_color_type();
    let mut grid = Canvas::new(gw, gh);
    for (pass, &(xs, xo, ys, yo)) in ADAM7[..=last].iter().enumerate() {
        let samples = sw.saturating_sub(xo).div_ceil(xs);
        if samples == 0 {
            continue;
        }
        for line in 0..sh.saturating_sub(yo).div_ceil(ys) {
            let row = reader
                .next_interlaced_row()
                .map_err(|e| format!("png data: {e}"))?
                .ok_or("png data shorter than its header")?;
            let expected = png::Adam7Info::new(pass as u8 + 1, line, sw);
            if !matches!(row.interlace(), png::InterlaceInfo::Adam7(i) if *i == expected) {
                return Err("png rows out of Adam7 order".into());
            }
            let rgba = png_rgba(row.data(), color).ok_or("unsupported png color type")?;
            let row = rgba.as_chunks::<4>().0;
            if row.len() < samples as usize {
                return Err("png row shorter than its header".into());
            }
            let at = ((yo + line * ys) / gy * gw) as usize;
            for (i, px) in row[..samples as usize].iter().enumerate() {
                let x = xo + i as u32 * xs;
                grid.pixels[at + (x / gx) as usize] = premultiplied(px);
            }
        }
    }
    Ok(grid.resample_box(w, h))
}

/// Decode a PNG of any colour type into a premultiplied canvas, refusing a side past `max_side`
/// before sizing the buffer.
pub fn png_to_canvas(bytes: &[u8], max_side: u32) -> Result<Canvas, String> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder
        .read_info()
        .map_err(|e| format!("bad png header: {e}"))?;
    // Checked before the buffer is sized, so a lying header costs nothing.
    let (hw, hh) = (reader.info().width, reader.info().height);
    if hw == 0 || hh == 0 || hw > max_side || hh > max_side {
        return Err(format!("refusing a {hw}x{hh} png"));
    }
    let size = reader
        .output_buffer_size()
        .ok_or("png output buffer overflows")?;
    let mut buf = vec![0u8; size];
    let info = reader
        .next_frame(&mut buf)
        .map_err(|e| format!("png data: {e}"))?;
    let (w, h) = (info.width, info.height);
    let rgba = png_rgba(&buf[..info.buffer_size()], info.color_type)
        .ok_or("unsupported png color type")?;
    canvas_from_rgba(w, h, &rgba).ok_or_else(|| "png data shorter than its header".into())
}

/// 8-bit PNG pixels of `color_type`, after `EXPAND`, as RGBA: RGBA passes through, other layouts
/// are widened into a copy. None for indexed, which `EXPAND` has already widened.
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
        C::Grayscale => buf
            .iter()
            .flat_map(|&g| [g, g, g, 255])
            .collect::<Vec<u8>>()
            .into(),
        C::Indexed => return None,
    })
}

fn decode_png(path: &Path, bytes: &[u8], px: u32) -> Option<Canvas> {
    match png_to_canvas(bytes, MAX_ICON_DIMENSION) {
        Ok(c) => Some(fit_raster(c, px)),
        Err(e) => {
            log::warn!("icon {}: {e}", path.display());
            None
        }
    }
}

fn decode_jpeg(path: &Path, bytes: &[u8], px: u32) -> Option<Canvas> {
    match jpeg_to_canvas(bytes, MAX_ICON_DIMENSION) {
        Ok(c) => Some(fit_raster(c, px)),
        Err(e) => {
            log::warn!("icon {}: {e}", path.display());
            None
        }
    }
}

/// Decode a JPEG into an opaque canvas, refusing a side past `max_side` before sizing the buffer.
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

/// A decoded raster icon at `px` square: as is at that size, cropped to its ink when bigger,
/// stretched when smaller.
fn fit_raster(c: Canvas, px: u32) -> Canvas {
    let (w, h) = (c.width, c.height);
    if (w, h) == (px, px) {
        c
    } else if w > px || h > px {
        shrink_to_ink(&c, px)
    } else {
        c.resample_box(px, px)
    }
}

/// Alpha below which a pixel is not ink: a faint halo must not defeat the crop.
const INK_ALPHA: u32 = 16;

/// Scale a bigger bitmap to `px` square around its ink bounding box (aspect kept, centred), so
/// a padded 128 px icon is not smaller than its neighbours.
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
    // Longer side to `px`, the other in proportion (at least 1).
    let (tw, th) = if bw >= bh {
        (px, ((bh * px + bw / 2) / bw).max(1))
    } else {
        (((bw * px + bh / 2) / bh).max(1), px)
    };
    let scaled = ink.resample_box(tw, th);
    let mut out = Canvas::new(px, px);
    out.blit_over(((px - tw) / 2) as i32, ((px - th) / 2) as i32, &scaled);
    out
}

/// An SVG icon drawn at each size asked: per size, `px` x `px` premultiplied ARGB words, rows
/// top to bottom, or why there are none. `Err` when the decoder drew nothing through no fault of
/// the icon: `Some` how long until it draws again, `None` when it never will.
pub type SvgDrawn = Result<Vec<Result<Vec<u32>, String>>, Option<Duration>>;

/// Draws an SVG icon file's bytes at each size asked, its embedded pictures drawn when the flag
/// is set.
pub type SvgDecoder = dyn Fn(&[u8], &[u32], bool) -> SvgDrawn + Send + Sync;

static SVG_DECODER: OnceLock<Box<SvgDecoder>> = OnceLock::new();

/// Has `decoder` draw every SVG icon this process decodes from then on; a later call is ignored.
/// A process without one draws them itself, as tests and the gallery do.
pub fn set_svg_decoder(decoder: impl Fn(&[u8], &[u32], bool) -> SvgDrawn + Send + Sync + 'static) {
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
    // The end goes in before the count, so a reader that sees the count sees the end too.
    HELD_UNTIL_MS.fetch_max(ms_from_start(wait), Ordering::SeqCst);
    HELD.fetch_add(1, Ordering::SeqCst);
}

/// The count of icons the SVG decoder could not draw yet: one that changed over a decode says
/// the decode may have been one of them.
pub(super) fn held_count() -> u64 {
    HELD.load(Ordering::SeqCst)
}

/// The count of icons the SVG decoder could not draw yet, when it is no longer `seen` and the
/// decoder draws again: a cache forgets the misses it took since it last saw the count.
pub(super) fn held_misses_over(seen: u64) -> Option<u64> {
    let held = HELD.load(Ordering::SeqCst);
    let over = ms_from_start(Duration::ZERO) >= HELD_UNTIL_MS.load(Ordering::SeqCst);
    (held != seen && over).then_some(held)
}

/// The SVG `bytes` drawn at each of `sizes`, each within 1..=[`MAX_ICON_DIMENSION`].
fn decode_svg(path: &Path, bytes: &[u8], sizes: &[u32], images: bool) -> Vec<Option<Canvas>> {
    let drawn = match SVG_DECODER.get() {
        Some(decoder) => decoder(bytes, sizes, images),
        None => Ok((sizes.iter())
            .map(|&px| reprisesvg::draw(bytes, px, images).map(|image| image.pixels))
            .collect()),
    };
    let drawn = match drawn {
        Ok(drawn) => drawn,
        Err(wait) => {
            log::debug!(
                "icon {}: not drawn, the svg decoder is down",
                path.display()
            );
            if let Some(wait) = wait {
                held(wait);
            }
            return vec![None; sizes.len()];
        }
    };
    let mut drawn = drawn.into_iter();
    let mut canvas = |px: u32| {
        let pixels = drawn
            .next()
            .unwrap_or_else(|| Err("no picture drawn".into()));
        match pixels {
            // The decoder draws no text, so an icon drawn only in text comes out blank: it
            // counts as no icon, and the next name or the program glyph stands in.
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
                log::warn!("icon {}: {why}", path.display());
                None
            }
        }
    };
    sizes.iter().map(|&px| canvas(px)).collect()
}

/// Decode a PNG, JPEG or SVG and resample to `px` square. XPM is not decoded. Sizes past
/// `MAX_ICON_DIMENSION` are refused.
pub fn decode(path: &Path, px: u32) -> Option<Canvas> {
    if px == 0 || px > MAX_ICON_DIMENSION {
        return None;
    }
    // Gate on the extension before opening: a client-supplied path like `/dev/zero` must not
    // be read.
    if !is_icon_file(path) {
        log::debug!("icon {}: unsupported file type", path.display());
        return None;
    }
    let bytes = match read_icon_file(path) {
        Ok(b) => b,
        Err(e) => {
            log::warn!("icon {}: {e}", path.display());
            return None;
        }
    };
    decode_read(path, &bytes, px, true)
}

/// Whether `path` names a file [`decode`] reads: a `.png`, `.svg`, `.jpg` or `.jpeg`.
pub fn is_icon_file(path: &Path) -> bool {
    let ext = path.extension().and_then(|e| e.to_str());
    ext.is_some_and(|e| {
        ["png", "svg", "jpg", "jpeg"]
            .iter()
            .any(|x| e.eq_ignore_ascii_case(x))
    })
}

/// [`decode`] for the bytes of an icon file a peer named, read elsewhere within
/// [`MAX_ICON_BYTES`]. An SVG embedding a raster image is refused unless `images`.
pub fn decode_bytes(path: &Path, bytes: &[u8], px: u32, images: bool) -> Option<Canvas> {
    decode_read(path, bytes, px, images)
}

/// [`decode_bytes`] at each of `sizes`, an SVG drawn at all of them in one go.
pub fn decode_bytes_at(
    path: &Path,
    bytes: &[u8],
    sizes: &[u32],
    images: bool,
) -> Vec<Option<Canvas>> {
    let fits = |px: &u32| (1..=MAX_ICON_DIMENSION).contains(px);
    if bytes.starts_with(PNG_SIGNATURE) || bytes.starts_with(JPEG_SIGNATURE) {
        return (sizes.iter())
            .map(|&px| decode_read(path, bytes, px, images))
            .collect();
    }
    let fitting: Vec<u32> = sizes.iter().copied().filter(fits).collect();
    let mut drawn = decode_svg(path, bytes, &fitting, images).into_iter();
    (sizes.iter())
        .map(|px| {
            if fits(px) {
                drawn.next().flatten()
            } else {
                None
            }
        })
        .collect()
}

fn decode_read(path: &Path, bytes: &[u8], px: u32, images: bool) -> Option<Canvas> {
    if px == 0 || px > MAX_ICON_DIMENSION {
        return None;
    }
    // The content picks the decoder: themes ship PNGs named `.svg`.
    if bytes.starts_with(PNG_SIGNATURE) {
        decode_png(path, bytes, px)
    } else if bytes.starts_with(JPEG_SIGNATURE) {
        decode_jpeg(path, bytes, px)
    } else {
        decode_svg(path, bytes, &[px], images).pop().flatten()
    }
}

/// Icon file `path`'s image as [`IconCache::get`](super::IconCache::get) loads it for `px` at
/// `scale`, for a host that reads user files off its event loop and hands the result to
/// [`IconCache::put_file`](super::IconCache::put_file).
pub fn decode_file(path: &Path, px: i32, scale: i32) -> Option<Canvas> {
    let dpx = u32::try_from(px.checked_mul(scale.max(1))?).ok()?;
    decode(path, dpx).map(|c| c.at_scale(scale))
}

const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
const JPEG_SIGNATURE: &[u8] = b"\xff\xd8\xff";

/// The most of an icon file read.
pub const MAX_ICON_BYTES: u64 = 8 << 20;

/// `path` opened for reading without stalling on a peer-chosen path: held `O_PATH` until it is
/// known to be a regular file (a FIFO or device is never opened), then opened non-blocking.
pub(super) fn open_icon_file(path: &Path) -> std::io::Result<std::fs::File> {
    use std::io::{Error, ErrorKind};
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    let held = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH)
        .open(path)?;
    if !held.metadata()?.file_type().is_file() {
        return Err(Error::new(ErrorKind::InvalidInput, "not a regular file"));
    }
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(format!("/proc/self/fd/{}", held.as_raw_fd()))
}

/// Read an icon file through [`open_icon_file`], capped at `MAX_ICON_BYTES`.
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
