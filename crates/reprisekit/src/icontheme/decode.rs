use crate::icon::premultiply;
use crate::raster::Canvas;
use std::borrow::Cow;
use std::path::Path;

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

/// Stack, in bytes, of the thread an SVG is built and drawn on. usvg and resvg recurse per level
/// of nesting and link, and [`reprisesvg::draw`] keeps an accepted SVG within a 512 KiB stack;
/// this leaves a wide margin should its bound miss a path, on any caller thread. The kernel
/// commits only the pages touched.
const SVG_STACK: usize = 64 << 20;

/// Name of the thread [`run_on_svg_thread`] starts.
const SVG_THREAD: &str = "reprisekit-svg";

/// True on the thread an SVG icon is built and drawn on. A panic there refuses the icon, so a
/// panic hook that ends the process lets it pass.
pub fn on_svg_thread() -> bool {
    std::thread::current().name() == Some(SVG_THREAD)
}

/// [`draw_svg`] on a thread of its own with [`SVG_STACK`], so the caller's stack size does not
/// matter. A failed spawn or a panic refuses the SVG.
fn decode_svg(path: &Path, bytes: &[u8], px: u32, images: bool) -> Option<Canvas> {
    run_on_svg_thread(path, || draw_svg(path, bytes, px, images)).flatten()
}

/// `f` on the SVG thread, `None` when the thread does not start or `f` panics.
pub(super) fn run_on_svg_thread<T: Send>(path: &Path, f: impl FnOnce() -> T + Send) -> Option<T> {
    std::thread::scope(|s| {
        let drawn = std::thread::Builder::new()
            .name(SVG_THREAD.into())
            .stack_size(SVG_STACK)
            .spawn_scoped(s, f);
        match drawn.map(|t| t.join()) {
            Ok(Ok(value)) => Some(value),
            Ok(Err(_)) => {
                log::warn!("icon {}: svg drawing panicked", path.display());
                None
            }
            Err(e) => {
                log::warn!("icon {}: no thread to draw the svg on: {e}", path.display());
                None
            }
        }
    })
}

/// An SVG icon built and drawn at `px` on the calling thread.
fn draw_svg(path: &Path, bytes: &[u8], px: u32, images: bool) -> Option<Canvas> {
    let image = reprisesvg::draw(bytes, px, images)
        .inspect_err(|why| log::warn!("icon {}: {why}", path.display()))
        .ok()?;
    if image.drawn_side < px {
        let side = image.drawn_side;
        log::debug!("icon {}: drawn at {side} px for {px}", path.display());
    }
    let mut c = Canvas::new(image.side, image.side);
    c.pixels = image.pixels;
    Some(c)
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
        decode_svg(path, bytes, px, images)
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
