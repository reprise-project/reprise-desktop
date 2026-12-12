use crate::icon::premultiply;
use crate::raster::Canvas;
use resvg::tiny_skia::{Rect, Transform};
use resvg::usvg::{self, Group, ImageKind, Node, Paint, Size, roxmltree};
use std::borrow::Cow;
use std::path::Path;
use std::sync::{Mutex, OnceLock, PoisonError};

/// Largest icon side accepted from a file or peer; bounds decode buffers at 4 MiB.
pub const MAX_ICON_DIMENSION: u32 = 1024;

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

/// Cost limits for an SVG icon: usvg and resvg have none, and a file a sandboxed app ships can
/// ask for seconds of work in a few hundred bytes.
pub(super) const SVG_MAX_BYTES: usize = 1 << 20;
/// Work usvg may do to build an SVG's tree and resvg to draw it at its output size, together, in
/// about nanoseconds of one core's CPU time; the draw gets what the build left. The weights
/// below are resvg 0.51's and filtra 0.1's.
pub(super) const SVG_MAX_WORK: f64 = 78e6;
/// Work to parse and convert one element, each `<use>` copy and each reference converted again
/// counted once more, and one path vertex.
const WORK_ELEMENT: f64 = 4_000.0;
const WORK_VERTEX: f64 = 300.0;
/// Work to draw one node, besides the pixels it covers.
const WORK_NODE: f64 = 6_000.0;
/// Work per pixel: a solid fill, a gradient fill plus each of its stops, and a pattern or
/// picture drawn bicubic.
const WORK_FILL: f64 = 3.0;
const WORK_GRADIENT: f64 = 18.0;
const WORK_STOP: f64 = 1.0;
const WORK_BICUBIC: f64 = 90.0;
/// Work per offscreen pixmap, besides its pixels: an isolated group's layer, and the pixmaps a
/// clip path and a mask over it each allocate and fill.
const WORK_LAYER_PASS: f64 = 2_000.0;
const WORK_CLIP_PASS: f64 = 8_000.0;
const WORK_MASK_PASS: f64 = 16_000.0;
/// Work per pixel of a layer (allocated, cleared, drawn back), and of a clip path or mask over
/// it (two pixmaps or more allocated, filled and applied).
const WORK_LAYER: f64 = 18.0;
const WORK_CLIP: f64 = 21.0;
const WORK_MASK: f64 = 34.0;
/// Work per pixel of a filter's region: the filter's own (the part outside its region cleared,
/// its result copied back), each image converted to or from linearRGB once, and the source's
/// alpha read once. Each filter weight is at least three times the CPU time in ns that
/// `svg_price_timings` in tests.rs reports for it. filtra works through a row 8 pixels at a
/// time, so a filter pixel is one of a row rounded up to 8, and each primitive costs per row
/// besides.
const WORK_FILTER: f64 = 8.0;
const WORK_CONVERT: f64 = 5.0;
const WORK_ALPHA: f64 = 2.0;
const FILTER_CHUNK: f64 = 8.0;
const WORK_PRIMITIVE_ROW: f64 = 100.0;
/// A Gaussian blur, per pass, then per row a pass reads or writes and per 8 pixels of that row:
/// halving or doubling, and the Gaussian itself.
const WORK_BLUR_PASS: f64 = 2_000.0;
const WORK_RESAMPLE_ROW: f64 = 80.0;
const WORK_RESAMPLE_CHUNK: f64 = 16.0;
const WORK_GAUSS_ROW: f64 = 200.0;
const WORK_GAUSS_CHUNK: f64 = 40.0;
/// Work per pixel of each other primitive, by kind.
const WORK_OFFSET: f64 = 1.5;
/// A flood, and a picture's pixmap, besides what the picture draws.
const WORK_FILL_REGION: f64 = 1.0;
/// Composite and blend: two inputs into one. A displacement map reads its source at random,
/// past the caches over a large region.
const WORK_TWO_INPUTS: f64 = 12.0;
const WORK_DISPLACEMENT: f64 = 19.0;
/// Merge, per input: per pixel, and per segment of a row between two inputs' edges.
const WORK_MERGE_INPUT: f64 = 1.5;
const WORK_MERGE_SEGMENT: f64 = 7.0;
const WORK_COLOR_MATRIX: f64 = 5.0;
const WORK_COMPONENT_TRANSFER: f64 = 26.0;
const WORK_TILE: f64 = 1.0;
/// Morphology takes a sliding minimum or maximum, whatever its radius.
const WORK_MORPHOLOGY: f64 = 12.0;
/// Convolution, besides each pixel it reads per pixel.
const WORK_CONVOLVE: f64 = 12.0;
const WORK_CONVOLVE_TAP: f64 = 0.9;
/// Turbulence's lattice set up once, then work per pixel and per octave, of which it draws 24
/// at most.
const WORK_TURBULENCE_INIT: f64 = 50_000.0;
const WORK_TURBULENCE: f64 = 5.0;
const WORK_OCTAVE: f64 = 25.0;
const MAX_OCTAVES: u32 = 24;
/// Lighting from a distant light, and from a point or spot one.
const WORK_DISTANT_LIGHT: f64 = 10.0;
const WORK_NEAR_LIGHT: f64 = 26.0;
/// A luminance mask in linearRGB, converted pixel by pixel.
const WORK_MASK_LINEAR_RGB: f64 = 27.0;
/// Stops resvg adds between two stops of a linearRGB gradient, at most, and its work per pair of
/// stops to add them, on every draw of a path the gradient paints.
const LINEAR_RGB_STOPS: usize = 255;
const WORK_LINEAR_RGB_PAIR: f64 = 12_000.0;
/// Work per pixel row a path edge spans, and per pair of edges the rasterizer sorts.
const WORK_EDGE_ROW: f64 = 50.0;
const WORK_EDGE_PAIR: f64 = 0.35;
/// Bytes of every pixmap resvg allocates to draw an SVG, summed: a filter keeps each
/// primitive's result alive, and the work budget alone allows about 150 MiB of cheap ones.
const SVG_MAX_PIXMAP_BYTES: f64 = 64.0 * 1024.0 * 1024.0;
/// Bytes per pixel: a pixmap, a clip path's (and its alpha mask), a mask's (and two alpha masks),
/// and a morphology's two passes. A convolution keeps a float per channel of each kernel row.
const BYTES_PIXMAP: f64 = 4.0;
const BYTES_CLIP: f64 = 5.0;
const BYTES_MASK: f64 = 6.0;
const BYTES_MORPHOLOGY: f64 = 8.0;
const BYTES_CONVOLVE_ROW: f64 = 16.0;
/// A blur's pass keeps 13 rows of 16-bit results, a row of output and a row of input per 8
/// pixels of a row; a halved image is padded by 32 pixels each side of a row.
const BYTES_BLUR_CHUNK: f64 = 13.0 * 64.0 + 32.0 + 32.0;
const BLUR_PAD: f64 = 64.0;
/// Element nesting usvg builds, `<use>` copies included, past which it refuses an SVG: it looks
/// each element's inherited style up through its ancestors, so a deep tree costs past what
/// its elements are priced at. Stock themes nest 11 deep at most.
const SVG_MAX_DEPTH: u32 = 64;
/// Recursion usvg and resvg go through, in element levels, past which an SVG is refused: one per
/// level of nesting and `LINK_LEVELS` per `url(#id)` or `href` link, inside a target included,
/// bounded as `built_elements` says. Stock themes come to 18 levels at most.
const SVG_MAX_LEVELS: u32 = 96;
/// Stack one link takes, in levels of element nesting.
const LINK_LEVELS: u32 = 4;
/// Nesting and links the pricing walk follows before it refuses an SVG, a few times what an
/// accepted one takes.
const WALK_MAX_DEPTH: usize = 4 * SVG_MAX_LEVELS as usize;
/// Embedded PNG, JPEG and SVG pictures drawn, each use of one counted again.
pub(super) const SVG_MAX_IMAGES: usize = 4;
/// Pixels of every embedded PNG and JPEG drawn, summed; each is decoded again per use.
pub(super) const SVG_MAX_PICTURE_PIXELS: usize = 256 * 256;
/// Pictures usvg may ask for while parsing, each decoded once, before the rest draw blank; it
/// asks for some it then drops.
const SVG_MAX_PICTURE_USES: usize = 2 * SVG_MAX_IMAGES;

/// Width and height of an embedded PNG or JPEG as the decoder resvg draws it with reads its
/// header; `None` when that fails or for another kind.
fn raster_size(kind: &ImageKind) -> Option<(u32, u32)> {
    match kind {
        ImageKind::PNG(data) => {
            let reader = png::Decoder::new(std::io::Cursor::new(data.as_slice()))
                .read_info()
                .ok()?;
            Some((reader.info().width, reader.info().height))
        }
        ImageKind::JPEG(data) => {
            let mut decoder = zune_jpeg::JpegDecoder::new(std::io::Cursor::new(data.as_slice()));
            decoder.decode_headers().ok()?;
            let (w, h) = decoder.dimensions()?;
            Some((u32::try_from(w).ok()?, u32::try_from(h).ok()?))
        }
        _ => None,
    }
}

/// Why `tree` is refused at `px` square within `budget` work, or `None` within the limits; the
/// walk stops once over. An embedded image is refused unless `images`.
pub(super) fn svg_over_budget(
    tree: &usvg::Tree,
    images: bool,
    px: u32,
    budget: f64,
) -> Option<&'static str> {
    let side = px as f32;
    let size = tree.size();
    let ts = Transform::from_scale(side / size.width(), side / size.height());
    let mut cost = Cost {
        no_images: !images,
        budget,
        ..Cost::default()
    };
    let canvas = (side, side);
    cost.pixmap(canvas, BYTES_PIXMAP);
    cost.children(tree.root(), ts, canvas, layer_bound(canvas));
    cost.over
}

/// Why [`svg_over_budget`] refuses `tree` when its work, or its pixmaps' bytes, do not shrink
/// with the canvas.
const PAST_BUDGET: &str = "past the render budget";
const PAST_PIXMAPS: &str = "pixmaps past the size limit";

/// The side `tree` is drawn at for `px` within `budget` work: `px`, or for one past it at `px`
/// the largest within it down to a quarter of `px`, scaled up after.
pub(super) fn svg_side(
    tree: &usvg::Tree,
    images: bool,
    px: u32,
    budget: f64,
) -> Result<u32, &'static str> {
    let floor = (px / 4).max(1);
    let mut side = px;
    loop {
        match svg_over_budget(tree, images, side, budget) {
            None => return Ok(side),
            Some(PAST_BUDGET | PAST_PIXMAPS) if side > floor => side = (side * 3 / 4).max(floor),
            Some(why) => return Err(why),
        }
    }
}

/// What drawing a tree asks of resvg, mirroring its walk: each node with the device transform it
/// is drawn with, the size of the pixmap it is drawn into and the bound resvg puts on a layer
/// under it.
#[derive(Default)]
struct Cost {
    no_images: bool,
    budget: f64,
    work: f64,
    /// Bytes of the pixmaps allocated so far.
    bytes: f64,
    images: usize,
    pixels: usize,
    over: Option<&'static str>,
}

/// A device-space rect's pixels within a `target`-sized pixmap.
fn area(r: Option<Rect>, target: (f32, f32)) -> f64 {
    r.map_or(0.0, |r| {
        r.width().min(target.0) as f64 * r.height().min(target.1) as f64
    })
}

/// resvg's bound on a filtered layer drawn into a `target`-sized pixmap: five times it each way.
fn layer_bound(target: (f32, f32)) -> (f32, f32) {
    (5.0 * target.0, 5.0 * target.1)
}

/// The inverse of `ts`'s rotation and skew, as resvg takes them off a filtered group's layer;
/// None when resvg skips the group.
fn unrotation(ts: Transform) -> Option<Transform> {
    let sx = ts.sx.hypot(ts.ky);
    let sy = ts.kx.hypot(ts.sy);
    Transform::from_row(ts.sx / sx, ts.ky / sx, ts.kx / sy, ts.sy / sy, 0.0, 0.0).invert()
}

/// The size of a `bound`-sized rect's box transformed by `t`, rounded out as resvg does, plus a
/// margin for f32 error. Only `t`'s magnitudes count, so it grows steadily with a skew.
fn stretched(bound: (f32, f32), t: Transform) -> (f32, f32) {
    if !t.has_skew() {
        return bound;
    }
    let (w, h) = (f64::from(bound.0), f64::from(bound.1));
    let side = |a: f32, b: f32| {
        let v = f64::from(a.abs()) * w + f64::from(b.abs()) * h;
        let v = (v * (1.0 + 1e-6)).ceil() + 2.0;
        if v.is_finite() { v as f32 } else { f32::MAX }
    };
    (side(t.sx, t.kx), side(t.ky, t.sy))
}

impl Cost {
    fn add(&mut self, work: f64) {
        self.work += work;
        if self.work > self.budget && self.over.is_none() {
            self.over = Some(PAST_BUDGET);
        }
    }

    /// Counts a `size` pixmap of `bytes` per pixel and answers its pixels.
    fn pixmap(&mut self, size: (f32, f32), bytes: f64) -> f64 {
        let pixels = size.0 as f64 * size.1 as f64;
        self.alloc(pixels * bytes);
        pixels
    }

    fn alloc(&mut self, bytes: f64) {
        self.bytes += bytes;
        if self.bytes > SVG_MAX_PIXMAP_BYTES && self.over.is_none() {
            self.over = Some(PAST_PIXMAPS);
        }
    }

    fn children(&mut self, g: &Group, ts: Transform, target: (f32, f32), bound: (f32, f32)) {
        for n in g.children() {
            if self.over.is_some() {
                return;
            }
            self.add(WORK_NODE);
            match n {
                Node::Group(g) => self.group(g, ts, target, bound),
                Node::Path(p) => self.path(p, ts, target, bound),
                Node::Image(i) => self.image(i, ts, target),
                Node::Text(t) => self.group(t.flattened(), ts, target, bound),
            }
        }
    }

    fn group(&mut self, g: &Group, ts: Transform, target: (f32, f32), bound: (f32, f32)) {
        let ts = ts.pre_concat(g.transform());
        if !g.should_isolate() {
            return self.children(g, ts, target, bound);
        }
        // resvg draws a filtered group's layer without its rotation and skew, and stretches the
        // bound by their inverse: a steep skew asks for a far larger layer than the canvas.
        let (ts, bound) = match g.filters() {
            [] => (ts, bound),
            _ => {
                let Some(unrotate) = unrotation(ts) else {
                    return;
                };
                (unrotate.pre_concat(ts), stretched(bound, unrotate))
            }
        };
        let Some(bbox) = g.layer_bounding_box().and_then(|b| b.transform(ts)) else {
            return;
        };
        // A filter region is not padded for anti-aliasing: it clips.
        let (w, h) = match g.filters() {
            [] => (bbox.width().ceil() + 4.0, bbox.height().ceil() + 4.0),
            _ => (bbox.width().ceil().max(1.0), bbox.height().ceil().max(1.0)),
        };
        // resvg clips a layer without a filter to the pixmap it is drawn into.
        let layer = match g.filters() {
            [] => (w.min(target.0), h.min(target.1)),
            _ => (w.min(bound.0), h.min(bound.1)),
        };
        let pixels = self.pixmap(layer, BYTES_PIXMAP);
        self.add(WORK_LAYER_PASS + pixels * WORK_LAYER);
        for f in g.filters() {
            self.filter(f, ts, layer);
        }
        self.children(g, ts, layer, bound);
        if let Some(c) = g.clip_path() {
            self.clip(c, ts, layer);
        }
        let mut mask = g.mask();
        while let Some(m) = mask {
            self.pixmap(layer, BYTES_MASK);
            let linear = m.kind() == usvg::MaskType::Luminance
                && m.color_interpolation() == usvg::ColorInterpolation::LinearRGB;
            let convert = if linear { WORK_MASK_LINEAR_RGB } else { 0.0 };
            self.add(WORK_MASK_PASS + pixels * (WORK_MASK + convert));
            self.children(m.root(), ts, layer, bound);
            mask = m.mask();
        }
    }

    /// A filter over a `layer`-sized region, as filtra plans it: each primitive writes an image of
    /// the region, and a result read in the other colour space is converted once. Every image is
    /// counted, though filtra reuses the buffer of one no longer read.
    fn filter(&mut self, f: &usvg::filter::Filter, ts: Transform, layer: (f32, f32)) {
        use resvg::usvg::filtra_types::{ColorInterpolation, Input, LightSource, Primitive};
        let nodes = f.nodes();
        let region = (f64::from(layer.0), f64::from(layer.1));
        let pixels = chunked(region.0) * region.1;
        let (sx, sy) = ts.get_scale();
        self.add(pixels * WORK_FILTER);
        // Per result, then SourceGraphic and SourceAlpha: in linearRGB, and converted.
        let mut linear = vec![false; nodes.len() + 2];
        let mut converted = vec![false; nodes.len() + 2];
        let mut alpha = false;
        let light = |l: &LightSource| match l {
            LightSource::Distant(_) => WORK_DISTANT_LIGHT,
            _ => WORK_NEAR_LIGHT,
        };
        for (i, node) in nodes.iter().enumerate() {
            if self.over.is_some() {
                return;
            }
            let slot = |input: &Input| match *input {
                Input::Result(r) if r < i => r,
                Input::SourceAlpha => nodes.len() + 1,
                _ => nodes.len(),
            };
            alpha |= node.inputs.contains(&Input::SourceAlpha);
            let interpolation = node.color_interpolation == ColorInterpolation::LinearRgb;
            let first = node.inputs.first().map(|input| linear[slot(input)]);
            linear[i] = match (&node.primitive, first) {
                (Primitive::Image(_) | Primitive::Flood(_), _) => false,
                (
                    Primitive::Offset(_) | Primitive::Tile(_) | Primitive::DisplacementMap(_),
                    Some(first),
                ) => first,
                _ => interpolation,
            };
            // Lighting reads its input's alpha, and a displacement map its map in the node's
            // interpolation.
            let lighting = matches!(
                node.primitive,
                Primitive::DiffuseLighting(_) | Primitive::SpecularLighting(_)
            );
            let map = matches!(node.primitive, Primitive::DisplacementMap(_));
            for (k, input) in node.inputs.iter().enumerate() {
                let wanted = if map && k == 1 {
                    interpolation
                } else {
                    linear[i]
                };
                if !lighting && linear[slot(input)] != wanted {
                    converted[slot(input)] = true;
                }
            }
            let mut bytes = BYTES_PIXMAP;
            let work = match &node.primitive {
                Primitive::GaussianBlur(b) => {
                    self.blur((b.std_dev_x * sx, b.std_dev_y * sy), region);
                    0.0
                }
                // A blur, a colour matrix, an offset and a merge, each into an image of its own.
                Primitive::DropShadow(d) => {
                    bytes += 3.0 * BYTES_PIXMAP;
                    self.blur((d.std_dev_x * sx, d.std_dev_y * sy), region);
                    WORK_COLOR_MATRIX + WORK_OFFSET + 2.0 * WORK_MERGE_INPUT
                }
                Primitive::Offset(_) => WORK_OFFSET,
                Primitive::Flood(_) => WORK_FILL_REGION,
                Primitive::Composite(_) | Primitive::Blend(_) => WORK_TWO_INPUTS,
                Primitive::DisplacementMap(_) => WORK_DISPLACEMENT,
                // Each row splits at every input's edges, and each piece reads every input.
                Primitive::Merge(_) => {
                    let n = node.inputs.len() as f64;
                    let segments = (2.0 * n + 1.0).min(region.0);
                    self.add(region.1 * n * segments * WORK_MERGE_SEGMENT);
                    n * WORK_MERGE_INPUT
                }
                Primitive::ColorMatrix(_) => WORK_COLOR_MATRIX,
                Primitive::ComponentTransfer(_) => WORK_COMPONENT_TRANSFER,
                Primitive::Tile(_) => WORK_TILE,
                Primitive::Morphology(m) if m.radius_x > 0.0 && m.radius_y > 0.0 => {
                    bytes += BYTES_MORPHOLOGY;
                    WORK_MORPHOLOGY
                }
                Primitive::Morphology(_) => WORK_OFFSET,
                Primitive::ConvolveMatrix(c) => {
                    let (x, y) = match (c.order_x, c.order_y) {
                        (0, _) | (_, 0) => (3, 3),
                        order => order,
                    };
                    if u64::from(x) * u64::from(y) == c.kernel.len() as u64 {
                        self.pixmap((layer.0 + x as f32, y as f32), BYTES_CONVOLVE_ROW);
                        WORK_CONVOLVE + c.kernel.len() as f64 * WORK_CONVOLVE_TAP
                    } else {
                        WORK_OFFSET
                    }
                }
                Primitive::Turbulence(t) => {
                    self.add(WORK_TURBULENCE_INIT);
                    let octaves = u32::try_from(t.num_octaves).unwrap_or(1).min(MAX_OCTAVES);
                    WORK_TURBULENCE + f64::from(octaves) * WORK_OCTAVE
                }
                Primitive::DiffuseLighting(l) => light(&l.light_source),
                Primitive::SpecularLighting(l) => light(&l.light_source),
                // Drawn into a pixmap of the region, at the device scale, which bounds its layers.
                Primitive::Image(root) => {
                    self.add(WORK_LAYER_PASS);
                    self.children(root, Transform::from_scale(sx, sy), layer, layer);
                    WORK_FILL_REGION
                }
            };
            self.pixmap(layer, bytes);
            self.add(pixels * work + region.1 * WORK_PRIMITIVE_ROW);
        }
        if let Some(last) = nodes.len().checked_sub(1)
            && linear[last]
        {
            converted[last] = true;
        }
        let conversions = converted.iter().filter(|c| **c).count() as f64;
        let alpha = f64::from(u8::from(alpha));
        self.pixmap(layer, (conversions + alpha) * BYTES_PIXMAP);
        self.add(pixels * (conversions * WORK_CONVERT + alpha * WORK_ALPHA));
    }

    /// filtra's Gaussian blur of device standard deviations `d` over a `region`: a pass per level
    /// down, one at the coarsest and one per level back up, each over every row it reads and
    /// writes. An axis halved fewer times than the other keeps its length on the levels past.
    /// Two halved images are alive at once, each row padded.
    fn blur(&mut self, d: (f32, f32), region: (f64, f64)) {
        let (hx, hy) = match (halvings(d.0), halvings(d.1)) {
            (None, None) => return self.add(chunked(region.0) * region.1 * WORK_OFFSET),
            (x, y) => (x.unwrap_or(0), y.unwrap_or(0)),
        };
        let levels = hx.max(hy);
        let level = |l: u32| (halved(region.0, l.min(hx)), halved(region.1, l.min(hy)));
        let pass = |(w, h): (f64, f64), rows_read: f64, (row, chunk): (f64, f64)| {
            WORK_BLUR_PASS + (h + rows_read) * (row + chunks(w) * chunk)
        };
        let gauss = (WORK_GAUSS_ROW, WORK_GAUSS_CHUNK);
        let resample = (WORK_RESAMPLE_ROW, WORK_RESAMPLE_CHUNK);
        let mut work = pass(level(levels), level(levels).1, gauss);
        for l in 1..=levels {
            work += pass(level(l), level(l - 1).1, resample);
            work += pass(level(l - 1), level(l).1, resample);
        }
        self.add(work);
        let mut bytes = chunks(region.0) * BYTES_BLUR_CHUNK;
        if levels > 0 {
            let (w, h) = level(1);
            bytes += 2.0 * (w + BLUR_PAD) * h * BYTES_PIXMAP;
        }
        self.alloc(bytes);
    }

    /// A clip path over a `layer`-sized pixmap: resvg fills its paths into a pixmap of the same
    /// size, and a child group with a clip path of its own into one more.
    fn clip(&mut self, c: &usvg::ClipPath, ts: Transform, layer: (f32, f32)) {
        let pixels = self.pixmap(layer, BYTES_CLIP);
        self.add(WORK_CLIP_PASS + pixels * WORK_CLIP);
        self.clip_children(c.root(), ts.pre_concat(c.transform()), layer);
        if let Some(c) = c.clip_path() {
            self.clip(c, ts, layer);
        }
    }

    fn clip_children(&mut self, g: &Group, ts: Transform, layer: (f32, f32)) {
        for n in g.children() {
            if self.over.is_some() {
                return;
            }
            self.add(WORK_NODE);
            match n {
                Node::Path(p) if p.is_visible() && p.fill().is_some() => {
                    let bbox = p.bounding_box().and_then(|b| b.transform(ts));
                    self.add(area(bbox, layer) * WORK_FILL);
                    self.edges(p, ts, layer);
                }
                Node::Text(t) => self.clip_children(t.flattened(), ts, layer),
                Node::Group(g) => {
                    let ts = ts.pre_concat(g.transform());
                    if let Some(c) = g.clip_path() {
                        let pixels = self.pixmap(layer, BYTES_PIXMAP);
                        self.add(WORK_LAYER_PASS + pixels * WORK_LAYER);
                        self.clip_children(g, ts, layer);
                        self.clip(c, ts, layer);
                    } else {
                        self.clip_children(g, ts, layer);
                    }
                }
                _ => {}
            }
        }
    }

    fn path(&mut self, p: &usvg::Path, ts: Transform, target: (f32, f32), bound: (f32, f32)) {
        if !p.is_visible() {
            return;
        }
        if let Some(fill) = p.fill() {
            let filled = p.bounding_box().and_then(|b| b.transform(ts));
            let covered = area(filled, target);
            self.paint(fill.paint(), ts, covered, bound);
            self.edges(p, ts, target);
        }
        if let Some(stroke) = p.stroke() {
            let rows = rows(p, ts, target.1);
            let stroked = p.stroke_bounding_box().and_then(|b| b.transform(ts));
            let covered = area(stroked, target);
            self.paint(stroke.paint(), ts, covered, bound);
            // The stroker outlines each side of every segment, a dash a closed outline of its own.
            let n = segments(p);
            let (sx, sy) = ts.get_scale();
            let width = (stroke.width().get() * sx.max(sy)).min(target.1) as f64;
            let rows = 2.0 * rows + n * 2.0 * (width + 1.0);
            self.add(rows * WORK_EDGE_ROW + 4.0 * n * n * WORK_EDGE_PAIR);
        }
    }

    /// The rasterizer's work on `p`'s fill outline.
    fn edges(&mut self, p: &usvg::Path, ts: Transform, target: (f32, f32)) {
        let n = p.data().verbs().len() as f64;
        self.add(rows(p, ts, target.1) * WORK_EDGE_ROW + n * n * WORK_EDGE_PAIR);
    }

    fn paint(&mut self, paint: &Paint, ts: Transform, covered: f64, bound: (f32, f32)) {
        let gradient = |g: &usvg::BaseGradient| {
            let mut stops = g.stops().len();
            let mut expand = 0.0;
            if g.color_interpolation() == usvg::ColorInterpolation::LinearRGB {
                let pairs = stops.saturating_sub(1);
                stops += pairs * LINEAR_RGB_STOPS;
                expand = pairs as f64 * WORK_LINEAR_RGB_PAIR;
            }
            WORK_NODE + expand + covered * (WORK_GRADIENT + stops as f64 * WORK_STOP)
        };
        match paint {
            Paint::Color(_) => self.add(covered * WORK_FILL),
            Paint::LinearGradient(g) => self.add(gradient(g)),
            Paint::RadialGradient(g) => self.add(gradient(g)),
            Paint::Pattern(pattern) => {
                // resvg draws the tile at the device scale, whatever its size, rounded to whole
                // pixels, and its content at the scale that fills the rounded tile.
                let (sx, sy) = ts.pre_concat(pattern.transform()).get_scale();
                let rect = pattern.rect();
                let tile = ((rect.width() * sx).round(), (rect.height() * sy).round());
                let pixels = self.pixmap(tile, BYTES_PIXMAP);
                self.add(WORK_LAYER_PASS + pixels * WORK_LAYER + covered * WORK_BICUBIC);
                let fill = Transform::from_scale(tile.0 / rect.width(), tile.1 / rect.height());
                self.children(pattern.root(), fill, tile, bound);
            }
        }
    }

    fn image(&mut self, image: &usvg::Image, ts: Transform, target: (f32, f32)) {
        if !image.is_visible() {
            return;
        }
        if self.no_images {
            self.over = Some("an embedded image");
            return;
        }
        let kind = image.kind();
        if let ImageKind::SVG(tree) = kind {
            // resvg draws it through a layer the size of the pixmap, bounding the picture's own
            // filtered layers by five times that; a [`blank`] draws nothing more.
            self.images += usize::from(tree.root().has_children());
            let pixels = self.pixmap(target, BYTES_PIXMAP);
            self.add(WORK_LAYER_PASS + pixels * WORK_LAYER);
            self.children(tree.root(), ts, target, layer_bound(target));
        } else {
            self.images += 1;
            let refused = match raster_size(kind) {
                None => Some("an unreadable embedded image"),
                Some((w, h)) if w > MAX_ICON_DIMENSION || h > MAX_ICON_DIMENSION => {
                    Some("an embedded image past the size limit")
                }
                Some((w, h)) => {
                    self.pixels += w as usize * h as usize;
                    (self.pixels > SVG_MAX_PICTURE_PIXELS)
                        .then_some("embedded pictures past the pixel budget")
                }
            };
            if refused.is_some() {
                self.over = refused;
            }
            let drawn = area(image.bounding_box().transform(ts), target);
            self.add(drawn * WORK_BICUBIC);
        }
        if self.images > SVG_MAX_IMAGES {
            self.over = Some("too many embedded images");
        }
    }
}

/// Halvings filtra's blur takes along an axis of device standard deviation `d` (capped at 1e11),
/// while its variance passes 4; `None` leaves the axis unblurred.
fn halvings(d: f32) -> Option<u32> {
    if d.is_nan() || d <= 0.0 {
        return None;
    }
    let mut variance = f64::from(d.min(1e11)).powi(2);
    let mut n = 0;
    while variance > 4.0 {
        variance = (variance - 1.5) / 4.0;
        n += 1;
    }
    Some(n)
}

/// Pixels a row (or column) of `len` pixels keeps after `n` halvings, at most.
fn halved(len: f64, n: u32) -> f64 {
    (0..n).fold(len, |len, _| (len / 2.0).floor() + 2.0)
}

/// filtra's 8-pixel chunks in a row of `w` pixels.
fn chunks(w: f64) -> f64 {
    (w / FILTER_CHUNK).ceil()
}

/// A row of `w` pixels rounded up to whole chunks.
fn chunked(w: f64) -> f64 {
    chunks(w) * FILTER_CHUNK
}

/// The segments `p` draws, plus dashes counted along the control polygon (never shorter than
/// the curve).
fn segments(p: &usvg::Path) -> f64 {
    let data = p.data();
    let mut n = data.verbs().len() as f64;
    if let Some(dash) = p.stroke().and_then(|s| s.dasharray()) {
        let period: f32 = dash.iter().sum();
        let length: f32 = data.points().windows(2).map(|w| w[0].distance(w[1])).sum();
        n += (length / period.max(f32::MIN_POSITIVE)) as f64 * dash.len() as f64;
    }
    n
}

/// Device pixel rows `p`'s edges span, each at most `height`, along its control polygon.
fn rows(p: &usvg::Path, ts: Transform, height: f32) -> f64 {
    let dy = |[a, b]: &[resvg::tiny_skia::Point; 2]| {
        let dy = ts.ky * (b.x - a.x) + ts.sy * (b.y - a.y);
        dy.abs().min(height) as f64 + 1.0
    };
    p.data().points().array_windows().map(dy).sum()
}

#[cfg(test)]
thread_local! {
    /// Pictures decoded, and bytes usvg handed the picture resolver, on this thread.
    pub(super) static SPENT: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
}

/// [`SPENT`] on this thread, carried over to the thread an SVG is drawn on and back.
#[cfg(test)]
fn spent() -> (usize, usize) {
    SPENT.with(|s| s.get())
}
#[cfg(test)]
fn set_spent(spent: (usize, usize)) {
    SPENT.with(|s| s.set(spent));
}
#[cfg(not(test))]
fn spent() -> (usize, usize) {
    (0, 0)
}
#[cfg(not(test))]
fn set_spent(_: (usize, usize)) {}

/// Mime of the stand-in `data:` href [`hoist_pictures`] writes, its data the picture's index.
const PICTURE_MIME: &str = "image/x-reprise-picture";

/// An embedded picture's `data:` href, decoded the first time usvg asks for it, and its
/// [`blank`] once one stands in for it.
struct Picture {
    href: String,
    decoded: OnceLock<Decoded>,
    blank: OnceLock<Option<ImageKind>>,
}

/// A picture's size when known, what usvg draws with its PNG or JPEG pixels (None when left
/// out), and the work building it took when it is an SVG.
#[derive(Default)]
struct Decoded {
    size: Option<Size>,
    drawn: Option<(ImageKind, usize)>,
    work: f64,
}

/// An SVG's text with each `data:` href replaced by a stand-in, and the pictures they held.
struct Hoisted {
    text: String,
    pictures: Vec<Picture>,
}

/// Parses `text` as usvg does once its entities pass [`entities_over_budget`] (roxmltree
/// expands every reference again, with no limit), with the work usvg will do to build it,
/// refusing a document that work would take past `budget`.
pub(super) fn parse_xml(
    text: &str,
    budget: f64,
) -> Result<(roxmltree::Document<'_>, f64), &'static str> {
    if let Some(why) = entities_over_budget(text) {
        return Err(why);
    }
    let options = roxmltree::ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    };
    let doc = roxmltree::Document::parse_with_options(text, options).map_err(|_| "bad xml")?;
    // usvg copies a `<tref>`'s target text once per `<tref>`, and draws no text.
    if doc.descendants().any(|n| n.has_tag_name("tref")) {
        return Err("a text reference");
    }
    // A reference too deep to price counts as infinite, and NaN once multiplied by no vertices.
    let (built, levels) = built_elements(&doc);
    let work = built * WORK_ELEMENT;
    if work.is_nan() || work > budget {
        return Err("too many elements once uses and references expand");
    }
    if levels > SVG_MAX_LEVELS {
        return Err("elements or references nested too deep");
    }
    Ok((doc, work))
}

/// Elements usvg builds from `doc`, over-estimated, and a bound on the levels usvg and resvg
/// recurse through. A `<use>` copies its target, a clip path, mask or filter is converted for
/// each element naming it, and another `url(#id)` or `href` converts its target again for each
/// element under the one naming it (each vertex, for a marker). A `<style>` reference counts
/// against every element, and a path vertex as the part of an element its work is. usvg also
/// searches each element an `<feImage>` names for reference loops, once, whether its filter is
/// used or not. An id held by more than one element counts each of them.
///
/// Levels: usvg cuts every reference loop, so a chain passes each definition once. Without
/// resolving references, the bound adds the nesting outside the definitions, a link plus the
/// nesting of each definition whose contents or ancestors may name a reference, the same for as
/// many others as a style sheet can add references to, and the deepest of the rest for the
/// chain's end. A marker's context paint can draw a pattern again, so an SVG holding markers,
/// patterns and a `context-` paint is refused.
fn built_elements(doc: &roxmltree::Document) -> (f64, u32) {
    use std::collections::HashMap;
    type Node<'a, 'i> = roxmltree::Node<'a, 'i>;
    /// Elements under a node, what usvg builds from them, the vertices a marker can be drawn
    /// at, and, `<use>` copies included, the node's levels of nesting (`main` skipping the
    /// definitions), whether an element under it may name a reference (`names`) or a clip path
    /// (`clips`), and whether one is an `<feImage>`.
    #[derive(Clone, Copy, Default)]
    struct Built {
        elements: f64,
        built: f64,
        vertices: f64,
        levels: u32,
        main: u32,
        names: bool,
        clips: bool,
        pictures: bool,
    }
    struct Walk<'a, 'i> {
        ids: HashMap<&'a str, Vec<Node<'a, 'i>>>,
        /// None while a walk of the node is under way.
        seen: HashMap<roxmltree::NodeId, Option<Built>>,
        /// The node whose walk is innermost.
        current: Option<roxmltree::NodeId>,
        /// Elements an `<feImage>` names.
        pictured: std::collections::HashSet<roxmltree::NodeId>,
        /// Attributes that may name a target the document holds, and a clip path.
        kinds: Vec<&'static str>,
        clip_kinds: Vec<&'static str>,
    }
    const DEFINITIONS: [&str; 9] = [
        "defs",
        "clipPath",
        "filter",
        "linearGradient",
        "marker",
        "mask",
        "pattern",
        "radialGradient",
        "symbol",
    ];
    /// Which references a style sheet can add to a target that carries none: any (`Styled`), only
    /// a clip path (`Clip`), or none, so the target can only end a chain (`Ends`).
    #[derive(Clone, Copy, PartialEq)]
    enum Pool {
        Styled,
        Clip,
        Ends,
    }
    /// Definitions whose contents usvg converts where a reference names them.
    const TARGETS: [&str; 5] = ["clipPath", "filter", "marker", "mask", "pattern"];
    /// svgtypes' white space.
    fn space(c: char) -> bool {
        matches!(c, ' ' | '\t' | '\n' | '\r')
    }
    /// Whether attribute `name` set to `value` may name a target through one of `kinds`, itself
    /// or a declaration of a `style`: usvg reads a reference only from a `url(`, or from an
    /// ancestor's value through `inherit`.
    fn may_name(name: &str, value: &str, kinds: &[&str]) -> bool {
        let named = match name {
            "style" => {
                let value = value.to_ascii_lowercase();
                kinds.iter().any(|k| value.contains(k))
            }
            _ => kinds.contains(&name),
        };
        named && (value.contains('(') || value.contains("inherit"))
    }
    /// The id an `href` names, as svgtypes reads an IRI.
    fn iri(value: &str) -> Option<&str> {
        let rest = value.trim_start_matches(space).strip_prefix('#')?;
        let (id, tail) = rest.split_once(' ').unwrap_or((rest, ""));
        (!id.is_empty() && tail.trim_start_matches(space).is_empty()).then_some(id)
    }
    /// The ids `value` may name through `url(#id)`, as svgtypes reads a paint, a FuncIRI or a
    /// filter list.
    fn urls(value: &str) -> impl Iterator<Item = &str> {
        value.split("url").skip(1).filter_map(|r| {
            let r = r.trim_start_matches(space).strip_prefix('(')?;
            let r = r.trim_start_matches(space);
            let id = match r.chars().next() {
                Some(q @ ('"' | '\'')) => {
                    let r = r[1..].trim_start_matches(space).strip_prefix('#')?;
                    r.split(q).next()?.trim_end()
                }
                _ => r.strip_prefix('#')?.split([' ', ')']).next()?,
            };
            (!id.is_empty()).then_some(id)
        })
    }
    fn numbers(v: &str) -> f64 {
        let tokens = v.split(|c: char| !(c.is_ascii_digit() || c == '.'));
        tokens.filter(|t| !t.is_empty()).count() as f64
    }
    impl<'a, 'i> Walk<'a, 'i> {
        fn targets(&self, id: &str) -> Vec<Node<'a, 'i>> {
            self.ids.get(id).cloned().unwrap_or_default()
        }
        fn walk(&mut self, n: Node<'a, 'i>, depth: usize) -> Built {
            match self.seen.get(&n.id()) {
                Some(Some(known)) => return *known,
                // An element naming itself costs nothing more. A link back into an enclosing node
                // still being walked would price that node too low, and the walk follows links
                // usvg ignores, so usvg need not cut such a loop: it is refused.
                Some(None) if self.current == Some(n.id()) => return Built::default(),
                Some(None) => {
                    return Built {
                        built: f64::INFINITY,
                        ..Built::default()
                    };
                }
                None if depth > WALK_MAX_DEPTH => {
                    return Built {
                        built: f64::INFINITY,
                        ..Built::default()
                    };
                }
                None => {}
            }
            self.seen.insert(n.id(), None);
            let outer = self.current.replace(n.id());
            let mut b = Built {
                elements: 1.0,
                built: 1.0,
                vertices: 0.0,
                levels: 1,
                main: 1,
                names: (n.attributes()).any(|a| may_name(a.name(), a.value(), &self.kinds)),
                clips: (n.attributes()).any(|a| may_name(a.name(), a.value(), &self.clip_kinds)),
                pictures: n.has_tag_name("feImage"),
            };
            for c in n.children().filter(|c| c.is_element()) {
                let built = self.walk(c, depth + 1);
                b.elements += built.elements;
                b.vertices += built.vertices;
                b.levels = b.levels.max(built.levels.saturating_add(1));
                b.names |= built.names;
                b.clips |= built.clips;
                b.pictures |= built.pictures;
                if !TARGETS.contains(&c.tag_name().name()) {
                    b.main = b.main.max(built.main.saturating_add(1));
                }
                // A definition is converted where it is named, not where it stands.
                b.built += if DEFINITIONS.contains(&c.tag_name().name()) {
                    built.elements
                } else {
                    built.built
                };
            }
            let (mut once, mut refs, mut marked) = (0.0, 0.0, 0.0);
            for a in n.attributes() {
                if matches!(a.name(), "d" | "points") {
                    let vertices = numbers(a.value()) / 2.0 + 1.0;
                    b.vertices += vertices;
                    b.built += vertices * WORK_VERTEX / WORK_ELEMENT;
                }
                let copy = a.name() == "href" && n.has_tag_name("use");
                // Each declaration of a `style` on its own, as usvg reads them, so `marker:none`
                // names no marker.
                let declarations: Vec<(&str, &str)> = match a.name() {
                    "style" => simplecss::DeclarationTokenizer::from(a.value())
                        .map(|d| (d.name, d.value))
                        .collect(),
                    name => vec![(name, a.value())],
                };
                for (name, value) in declarations {
                    let ids: Vec<&str> = if name == "href" {
                        iri(value).into_iter().collect()
                    } else {
                        urls(value).collect()
                    };
                    let targets: Vec<Node> =
                        ids.into_iter().flat_map(|id| self.targets(id)).collect();
                    for t in targets {
                        if name == "href" && n.has_tag_name("feImage") {
                            self.pictured.insert(t.id());
                        }
                        let t = self.walk(t, depth + 1);
                        if copy {
                            b.elements += t.elements;
                            b.built += t.built;
                            b.vertices += t.vertices;
                            let levels = t.levels.saturating_add(LINK_LEVELS);
                            b.levels = b.levels.max(levels);
                            b.main = b.main.max(levels);
                            b.names |= t.names;
                            b.clips |= t.clips;
                            b.pictures |= t.pictures;
                        } else if name.starts_with("marker") {
                            marked += t.built;
                        } else if matches!(name, "clip-path" | "mask" | "filter") {
                            once += t.built;
                        } else {
                            refs += t.built;
                        }
                    }
                }
            }
            b.built += once + refs * b.elements + marked * b.vertices;
            self.current = outer;
            self.seen.insert(n.id(), Some(b));
            b
        }
    }
    // Under every `id` in any namespace: `attribute("id")` returns only the first, which need
    // not be the plain one usvg reads.
    let mut ids: HashMap<&str, Vec<Node>> = HashMap::new();
    for n in doc.descendants() {
        for a in n.attributes().filter(|a| a.name() == "id") {
            let held = ids.entry(a.value()).or_default();
            if held.last() != Some(&n) {
                held.push(n);
            }
        }
    }
    // usvg joins every text child, so a comment does not end the sheet.
    let sheets: Vec<String> = (doc.descendants())
        .filter(|n| n.has_tag_name("style"))
        .map(|n| {
            let texts = n.children().filter(|c| c.is_text());
            texts.filter_map(|c| c.text()).collect()
        })
        .collect();
    let lower: Vec<String> = sheets.iter().map(|s| s.to_ascii_lowercase()).collect();
    // A kind of target no attribute or style sheet may name is never reached, and an attribute
    // continues a chain only through a kind the document holds, a filter through an `<feImage>`.
    let tags: std::collections::HashSet<&str> =
        doc.descendants().map(|n| n.tag_name().name()).collect();
    let (mut reached, mut kinds) = (Vec::new(), Vec::new());
    for (tag, names) in [
        ("clipPath", &["clip-path"][..]),
        ("filter", &["filter"]),
        (
            "marker",
            &["marker", "marker-end", "marker-mid", "marker-start"],
        ),
        ("mask", &["mask"]),
        ("pattern", &["fill", "stroke"]),
    ] {
        let named = (doc.descendants())
            .any(|n| (n.attributes()).any(|a| may_name(a.name(), a.value(), names)))
            || (lower.iter()).any(|s| names.iter().any(|k| s.contains(k)));
        if !named {
            continue;
        }
        reached.push(tag);
        if tags.contains(if tag == "filter" { "feImage" } else { tag }) {
            kinds.extend(names);
        }
    }
    let clip_kinds = kinds
        .iter()
        .copied()
        .filter(|&k| k == "clip-path")
        .collect();
    let mut w = Walk {
        ids,
        seen: HashMap::new(),
        current: None,
        pictured: Default::default(),
        kinds,
        clip_kinds,
    };
    let root = w.walk(doc.root_element(), 0);
    // After the walk, so each element a picture names is priced in full.
    let searched: f64 = (w.pictured.iter())
        .filter_map(|id| w.seen.get(id).copied().flatten())
        .map(|b| b.elements)
        .sum();
    let mut built = root.built + searched;
    for sheet in &sheets {
        let targets: Vec<Node> = urls(sheet).flat_map(|id| w.targets(id)).collect();
        for t in targets {
            built += w.walk(t, 0).built * (root.elements + root.vertices);
        }
    }
    if !built.is_finite() {
        return (built, 0);
    }
    // Whether an ancestor of each element may name a reference, or a clip path.
    let mut above: HashMap<roxmltree::NodeId, (bool, bool)> = HashMap::new();
    let mut contexts = false;
    let (mut chained, mut rest) = (0u32, Vec::new());
    for n in doc.descendants().filter(|n| n.is_element()) {
        let parent = n.parent_element().filter(|p| p.is_element());
        let (up_names, up_clips) = parent.map_or((false, false), |p| {
            let (names, clips) = above.get(&p.id()).copied().unwrap_or_default();
            let own =
                |kinds: &[&str]| (p.attributes()).any(|a| may_name(a.name(), a.value(), kinds));
            (names || own(&w.kinds), clips || own(&w.clip_kinds))
        });
        above.insert(n.id(), (up_names, up_clips));
        contexts |= n.attributes().any(|a| a.value().contains("context-"));
        let tag = n.tag_name().name();
        let gradient = matches!(tag, "linearGradient" | "radialGradient");
        if !gradient && !reached.contains(&tag) {
            continue;
        }
        let b = w.walk(n, 0);
        let mut link = b.levels.saturating_add(LINK_LEVELS);
        // Whether the target's contents or ancestors carry a reference further, and else which
        // ones a style sheet can add: inside a clip path only a `clip-path` counts, and a
        // gradient's stops and a filter's primitives carry none.
        let (continues, pool) = match tag {
            "clipPath" => (b.clips || up_clips, Pool::Clip),
            // An `<feImage>` converts the element it names, nested no deeper than the document.
            "filter" if b.pictures => {
                link = link.saturating_add(LINK_LEVELS + root.levels);
                (true, Pool::Ends)
            }
            "filter" => (false, Pool::Ends),
            _ if gradient => (false, Pool::Ends),
            _ => (b.names || up_names, Pool::Styled),
        };
        if continues {
            chained = chained.saturating_add(link);
        } else {
            rest.push((link, pool));
        }
    }
    contexts |= sheets.iter().any(|s| s.contains("context-"));
    if contexts && reached.contains(&"marker") && reached.contains(&"pattern") {
        return (built, u32::MAX);
    }
    // A style sheet adds a reference with each `url(`, a clip path's with each `clip-path`.
    let urls: usize = sheets.iter().map(|s| s.matches('(').count()).sum();
    let clips: usize = lower.iter().map(|s| s.matches("clip-path").count()).sum();
    rest.sort_unstable_by_key(|&(link, _)| std::cmp::Reverse(link));
    let deepest = |pool: Pool, n: usize| {
        (rest.iter())
            .filter(|&&(_, p)| p == pool)
            .take(n)
            .fold(0u32, |sum, &(link, _)| sum.saturating_add(link))
    };
    let styled = deepest(Pool::Styled, urls).saturating_add(deepest(Pool::Clip, clips.min(urls)));
    let last = rest.iter().map(|&(link, _)| link).max().unwrap_or(0);
    let levels = (root.main)
        .saturating_add(chained)
        .saturating_add(styled)
        .saturating_add(last);
    (built, levels)
}

/// Why the entities `text` declares are refused: a value holding markup or a reference, or more
/// than `SVG_MAX_BYTES` once every reference expands to the longest value.
fn entities_over_budget(text: &str) -> Option<&'static str> {
    let space = |c: char| c.is_ascii_whitespace();
    let mut longest = 0;
    for decl in text.split("<!ENTITY").skip(1) {
        let decl = decl.trim_start_matches(space);
        let decl = decl
            .strip_prefix('%')
            .unwrap_or(decl)
            .trim_start_matches(space);
        let decl = decl
            .trim_start_matches(|c| !space(c))
            .trim_start_matches(space);
        // An external entity is never loaded.
        let Some(quote) = decl.chars().next().filter(|&c| c == '"' || c == '\'') else {
            continue;
        };
        let Some((value, _)) = decl[1..].split_once(quote) else {
            return Some("bad xml");
        };
        if value.contains(['<', '&']) {
            return Some("an entity holding markup");
        }
        longest = longest.max(value.len());
    }
    const BUILT_IN: [&str; 6] = ["#", "lt;", "gt;", "amp;", "apos;", "quot;"];
    let references = (text.split('&').skip(1))
        .filter(|r| !BUILT_IN.iter().any(|b| r.starts_with(b)))
        .count();
    (references.saturating_mul(longest) > SVG_MAX_BYTES).then_some("entities past the size limit")
}

/// Every `href` attribute holding a `data:` URL, with its value's range in the text.
fn data_hrefs<'a>(
    doc: &'a roxmltree::Document,
) -> impl Iterator<Item = (std::ops::Range<usize>, &'a str)> {
    doc.descendants()
        .flat_map(|n| n.attributes())
        .filter(|a| a.name() == "href" && data_url::DataUrl::process(a.value()).is_ok())
        .map(|a| (a.range_value(), a.value()))
}

/// Replaces each `data:` href of `doc` with a stand-in naming its picture: usvg decodes an href
/// again for every `<use>` copy of it, so a small file could ask for gigabytes.
fn hoist_pictures(doc: &roxmltree::Document) -> Result<Hoisted, &'static str> {
    let text = doc.input_text();
    let mut hrefs: Vec<_> = data_hrefs(doc).collect();
    hrefs.sort_by_key(|(r, _)| (r.start, r.end));
    let mut out = String::with_capacity(text.len());
    let (mut at, mut pictures) = (0, Vec::<Picture>::new());
    let mut index = std::collections::HashMap::new();
    for (range, value) in hrefs {
        let (Some(before), Some(_)) = (text.get(at..range.start), text.get(range.clone())) else {
            return Err("an embedded image out of place");
        };
        let i = *index.entry(value).or_insert_with(|| {
            pictures.push(Picture {
                href: value.to_owned(),
                decoded: OnceLock::new(),
                blank: OnceLock::new(),
            });
            pictures.len() - 1
        });
        out += before;
        out += &format!("data:{PICTURE_MIME},{i}");
        at = range.end;
    }
    out += &text[at..];
    Ok(Hoisted {
        text: out,
        pictures,
    })
}

/// The picture `href` holds, an SVG one built and drawn within `budget` work.
fn decode_picture(href: &str, budget: f64) -> Decoded {
    let mut d = Decoded::default();
    d.drawn = drawn_picture(href, budget, &mut d);
    d
}

/// The picture a `data:` href holds, as usvg reads it, and its PNG or JPEG pixels, setting `d`'s
/// size and work once known; None for GIF, WebP, a side past 1024, or an SVG embedding pictures
/// or over `budget`.
fn drawn_picture(href: &str, budget: f64, d: &mut Decoded) -> Option<(ImageKind, usize)> {
    #[cfg(test)]
    SPENT.with(|s| s.set((s.get().0 + 1, s.get().1)));
    let url = data_url::DataUrl::process(href).ok()?;
    let (data, _) = url.decode_to_vec().ok()?;
    let options = usvg::Options {
        max_depth: SVG_MAX_DEPTH,
        ..Default::default()
    };
    let no_pictures = usvg::Resolvers {
        image_href: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _, _| None),
            resolve_string: Box::new(|_, _, _| None),
        },
    };
    let mime = format!("{}/{}", url.mime_type().type_, url.mime_type().subtype);
    // usvg reads a UTF-8 payload of these types as an SVG, with its own parser.
    if matches!(mime.as_str(), "image/svg+xml" | "text/plain")
        && let Ok(text) = std::str::from_utf8(&data)
    {
        let (doc, work) = parse_xml(text, budget).ok()?;
        if data_hrefs(&doc).next().is_some() {
            return None;
        }
        let tree = usvg::Tree::from_xmltree(&doc, &options, &no_pictures).ok()?;
        d.work = work;
        d.size = Some(tree.size());
        // At 1 px only its nodes count: the icon's own walk prices its pixels where it is drawn.
        return svg_over_budget(&tree, true, 1, budget - work)
            .is_none()
            .then_some((ImageKind::SVG(tree), 0));
    }
    let read = usvg::ImageHrefResolver::default_data_resolver();
    let kind = read(&mime, data.into(), &options, &no_pictures)?;
    let (w, h) = raster_size(&kind)?;
    d.size = Size::from_wh(w as f32, h as f32);
    (w <= MAX_ICON_DIMENSION && h <= MAX_ICON_DIMENSION).then_some((kind, w as usize * h as usize))
}

/// An SVG of `size` (1x1 when unknown) that draws nothing. It stands in for a picture left out:
/// usvg would drop the element, leaving a filter or mask over it no box and logging a warning.
fn blank(size: Option<Size>) -> Option<ImageKind> {
    let (w, h) = size.map_or((1.0, 1.0), |s| (s.width(), s.height()));
    let text = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}"/>"#);
    let tree = usvg::Tree::from_str(
        &text,
        &usvg::Options::default(),
        &usvg::Resolvers::default(),
    )
    .ok()?;
    Some(ImageKind::SVG(tree))
}

/// usvg's tree of the SVG `text` and the work building it took. Its embedded pictures are
/// decoded when usvg first asks for one, and one past the picture budgets draws [`blank`];
/// unless `images`, any refuses the SVG.
fn svg_tree(text: &str, images: bool) -> Result<(resvg::usvg::Tree, f64), String> {
    let (doc, work) = parse_xml(text, SVG_MAX_WORK)?;
    if data_hrefs(&doc).next().is_none() {
        return tree_with(&doc, work, &[]);
    }
    if !images {
        return Err("an embedded image".into());
    }
    let hoisted = hoist_pictures(&doc)?;
    drop(doc);
    let (doc, work) = parse_xml(&hoisted.text, SVG_MAX_WORK)?;
    let stand_in = format!("data:{PICTURE_MIME},");
    if data_hrefs(&doc).any(|(_, v)| !v.starts_with(&stand_in)) {
        return Err("an embedded image out of place".into());
    }
    tree_with(&doc, work, &hoisted.pictures)
}

/// usvg's tree of `doc`, whose stand-in hrefs index `pictures`, and `work` plus the work
/// building its SVG pictures took; each picture gets what the budget has left.
fn tree_with(
    doc: &roxmltree::Document,
    work: f64,
    pictures: &[Picture],
) -> Result<(resvg::usvg::Tree, f64), String> {
    #[derive(Default)]
    struct Spent {
        calls: usize,
        drawn: usize,
        pixels: usize,
        work: f64,
    }
    let spent = Mutex::new(Spent {
        work,
        ..Spent::default()
    });
    let options = usvg::Options {
        max_depth: SVG_MAX_DEPTH,
        ..Default::default()
    };
    // No file references: the name comes from a peer, and usvg's default resolver would read
    // any `<image href>` path.
    let resolvers = usvg::Resolvers {
        image_href: usvg::ImageHrefResolver {
            resolve_data: Box::new(|mime, data, _, _| {
                #[cfg(test)]
                SPENT.with(|s| s.set((s.get().0, s.get().1 + data.len())));
                let mut spent = spent.lock().unwrap_or_else(PoisonError::into_inner);
                spent.calls += 1;
                if mime != PICTURE_MIME {
                    return None;
                }
                let index: usize = std::str::from_utf8(&data).ok()?.parse().ok()?;
                let p = pictures.get(index)?;
                let open = spent.calls <= SVG_MAX_PICTURE_USES && spent.drawn < SVG_MAX_IMAGES;
                let decoded = match p.decoded.get() {
                    None if open => {
                        let d = decode_picture(&p.href, SVG_MAX_WORK - spent.work);
                        spent.work += d.work;
                        Some(p.decoded.get_or_init(|| d))
                    }
                    decoded => decoded,
                };
                if let Some((kind, pixels)) = decoded.and_then(|d| d.drawn.as_ref())
                    && open
                    && spent.pixels + pixels <= SVG_MAX_PICTURE_PIXELS
                {
                    spent.drawn += 1;
                    spent.pixels += pixels;
                    return Some(kind.clone());
                }
                let size = decoded.and_then(|d| d.size);
                p.blank.get_or_init(|| blank(size)).clone()
            }),
            resolve_string: Box::new(|_, _, _| None),
        },
    };
    let tree = usvg::Tree::from_xmltree(doc, &options, &resolvers).map_err(|e| e.to_string())?;
    drop(resolvers);
    let work = spent
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner)
        .work;
    Ok((tree, work))
}

/// Stack, in bytes, of the thread an SVG is built and drawn on. usvg and resvg recurse per level
/// of nesting and link, and `parse_xml` keeps an accepted SVG within a 512 KiB stack; this
/// leaves a wide margin should its bound miss a path, on any caller thread. The kernel commits
/// only the pages touched.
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
    let before = spent();
    let (canvas, after) = run_on_svg_thread(path, || {
        set_spent(before);
        let canvas = draw_svg(path, bytes, px, images);
        (canvas, spent())
    })?;
    set_spent(after);
    canvas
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
pub(super) fn draw_svg(path: &Path, bytes: &[u8], px: u32, images: bool) -> Option<Canvas> {
    use resvg::tiny_skia;
    if bytes.len() > SVG_MAX_BYTES {
        log::warn!("icon {}: svg larger than an icon", path.display());
        return None;
    }
    let tree = std::str::from_utf8(bytes)
        .map_err(|_| "not utf-8".to_string())
        .and_then(|text| svg_tree(text, images));
    let (tree, built) = match tree {
        Ok(t) => t,
        Err(why) => {
            log::warn!("icon {}: svg refused: {why}", path.display());
            return None;
        }
    };
    let size = tree.size();
    let bound = MAX_ICON_DIMENSION as f32;
    if size.width() <= 0.0 || size.height() <= 0.0 || size.width() > bound || size.height() > bound
    {
        log::warn!(
            "icon {}: refusing a {}x{} svg",
            path.display(),
            size.width(),
            size.height()
        );
        return None;
    }
    let side = match svg_side(&tree, images, px, SVG_MAX_WORK - built) {
        Ok(side) => side,
        Err(why) => {
            log::warn!("icon {}: svg refused at {px} px: {why}", path.display());
            return None;
        }
    };
    if side < px {
        log::debug!("icon {}: drawn at {side} px for {px}", path.display());
    }
    let mut pixmap = tiny_skia::Pixmap::new(side, side)?;
    let sx = side as f32 / size.width();
    let sy = side as f32 / size.height();
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(sx, sy),
        &mut pixmap.as_mut(),
    );
    if side < px {
        let mut full = tiny_skia::Pixmap::new(px, px)?;
        let paint = tiny_skia::PixmapPaint {
            quality: tiny_skia::FilterQuality::Bilinear,
            ..Default::default()
        };
        let grow = px as f32 / side as f32;
        let grow = tiny_skia::Transform::from_scale(grow, grow);
        full.draw_pixmap(0, 0, pixmap.as_ref(), &paint, grow, None);
        pixmap = full;
    }
    let mut c = Canvas::new(px, px);
    for (i, p) in pixmap.pixels().iter().enumerate() {
        c.pixels[i] = (p.alpha() as u32) << 24
            | (p.red() as u32) << 16
            | (p.green() as u32) << 8
            | p.blue() as u32;
    }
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
