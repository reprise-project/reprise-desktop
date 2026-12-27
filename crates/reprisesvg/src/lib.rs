//! SVG icons through resvg, within a work estimate and size limits. Reads no files and draws no
//! text; embedded pictures come only from `data:` URLs, each decoded once.

use resvg::tiny_skia::{self, Rect, Transform};
use resvg::usvg::tiny_skia_path::PathVerb;
use resvg::usvg::{self, Group, ImageKind, Node, Paint, Size, roxmltree};
use std::sync::{Mutex, OnceLock, PoisonError};

#[cfg(test)]
mod tests;

/// Side of the largest drawing, and of an embedded PNG or JPEG.
pub const MAX_SIDE: u32 = 1024;

/// An SVG within the limits that do not depend on the size it is drawn at.
pub struct Svg {
    tree: usvg::Tree,
    /// Of [`SVG_MAX_WORK`], what building `tree` took.
    built: f64,
    /// Whether an embedded picture past the limits draws [`blank`].
    left_out: bool,
}

impl Svg {
    /// usvg and resvg recurse per level of nesting and link; an accepted SVG draws within a
    /// 512 KiB stack.
    pub fn parse(bytes: &[u8]) -> Result<Svg, String> {
        if bytes.len() > SVG_MAX_BYTES {
            return Err("svg larger than an icon".into());
        }
        std::str::from_utf8(bytes)
            .map_err(|_| "not utf-8".to_string())
            .and_then(svg_tree)
            .map_err(|why| format!("svg refused: {why}"))
    }

    /// `px` square, row-major premultiplied ARGB, clear beside an SVG that is not square. A costly
    /// one is drawn smaller and scaled up, a small one with a large picture is averaged down.
    pub fn draw(&self, px: u32) -> Result<Vec<u32>, String> {
        if px == 0 || px > MAX_SIDE {
            return Err(format!("refusing to draw an svg at {px} px"));
        }
        let budget = SVG_MAX_WORK - self.built;
        let side = svg_side(&self.tree, px, budget)
            .map_err(|why| format!("svg refused at {px} px: {why}"))?;
        if px <= SMOOTH_MAX_SIDE && !self.left_out {
            let large = px * SMOOTH;
            let cost = price(&self.tree, large, budget);
            if cost.over.is_none() && cost.pixels > (px * px) as usize {
                return Ok(averaged(&self.drawn(large, large)?, large as usize));
            }
        }
        self.drawn(px, side)
    }

    /// Drawn `side` square and scaled up to `px`.
    fn drawn(&self, px: u32, side: u32) -> Result<Vec<u32>, String> {
        let no_pixmap = || format!("no {px} px pixmap");
        let ((w, h), ts) = fitted(self.tree.size(), side);
        let mut pixmap = tiny_skia::Pixmap::new(w, h).ok_or_else(no_pixmap)?;
        resvg::render(&self.tree, ts, &mut pixmap.as_mut());
        if self.left_out && pixmap.pixels().iter().all(|p| p.alpha() == 0) {
            return Err(
                "svg refused: it only holds a picture too large or of a kind not read".into()
            );
        }
        if w < px || h < px {
            let mut full = tiny_skia::Pixmap::new(px, px).ok_or_else(no_pixmap)?;
            let paint = tiny_skia::PixmapPaint {
                quality: tiny_skia::FilterQuality::Bilinear,
                ..Default::default()
            };
            let grow = px as f32 / side as f32;
            let grow = tiny_skia::Transform::from_scale(grow, grow);
            let (x, y) = ((side - w) / 2, (side - h) / 2);
            full.draw_pixmap(x as i32, y as i32, pixmap.as_ref(), &paint, grow, None);
            pixmap = full;
        }
        let pixels = pixmap.pixels().iter().map(|p| {
            (p.alpha() as u32) << 24
                | (p.red() as u32) << 16
                | (p.green() as u32) << 8
                | p.blue() as u32
        });
        Ok(pixels.collect())
    }
}

/// resvg takes single pixels of a picture that it shrinks, so thin lines vanish. Up to this side
/// an SVG that holds one is drawn [`SMOOTH`] times larger, where the budget allows it.
const SMOOTH_MAX_SIDE: u32 = 48;
const SMOOTH: u32 = 4;

/// The mean of each [`SMOOTH`] x [`SMOOTH`] block of `pixels`, a picture `side` square.
fn averaged(pixels: &[u32], side: usize) -> Vec<u32> {
    let (n, blocks) = (SMOOTH as usize, side / SMOOTH as usize);
    let mut sums = vec![[0; 4]; blocks * blocks];
    for (i, px) in pixels.iter().enumerate() {
        let sum = &mut sums[i / side / n * blocks + i % side / n];
        for (s, channel) in sum.iter_mut().zip(px.to_be_bytes()) {
            *s += u32::from(channel);
        }
    }
    let mean = |s: u32| ((s + SMOOTH * SMOOTH / 2) / (SMOOTH * SMOOTH)) as u8;
    sums.into_iter().map(|s| u32::from_be_bytes(s.map(mean))).collect()
}

/// usvg and resvg have no cost limits: a few hundred bytes can ask for seconds of work.
pub const SVG_MAX_BYTES: usize = 1 << 20;
/// Work to build an SVG's tree and draw it, in about nanoseconds of one core; the draw gets what
/// the build left. The weights below are resvg 0.51's and filtra 0.1's.
pub(crate) const SVG_MAX_WORK: f64 = 78e6;
/// One element parsed and converted (each `<use>` copy and each reference counted again), and one
/// path vertex.
const WORK_ELEMENT: f64 = 4_000.0;
const WORK_VERTEX: f64 = 300.0;
/// Per attribute, and per byte of a path or link and of any other value, which an element reads
/// again from each ancestor it may inherit it from: a dash list costs the most.
const WORK_ATTRIBUTE: f64 = 30.0;
const WORK_PLAIN_TEXT: f64 = 1.0;
const WORK_TEXT: f64 = 15.0;
/// Per comment or text in an element, which usvg looks through for each copy, and per byte of a
/// `<text>` for each text in it: usvg copies them and can look through all of them for each.
const WORK_PART: f64 = 100.0;
const WORK_PART_TEXT: f64 = 2.0;
/// Per byte of a style sheet or `style` and each [`stumbles`] in it.
const WORK_STUMBLE: f64 = 0.7;
/// Per declaration of a sheet and each selector, all of one rule in the worst case: simplecss
/// copies a rule's declarations for each of its selectors, 40 bytes each.
const WORK_RULE_COPY: f64 = 80.0;
/// Per element: a part of a selector tried on it, a byte or node that part looks through, and a
/// declaration set on it.
const WORK_SELECTOR: f64 = 15.0;
const WORK_SELECTOR_SCAN: f64 = 3.0;
const WORK_DECLARATION: f64 = 100.0;
/// Per pair of attributes in one tag, and per byte of the file and namespace declared in it.
const WORK_ATTRIBUTE_PAIR: f64 = 2.0;
const WORK_NAMESPACE: f64 = 0.3;
/// One node drawn, besides its pixels.
const WORK_NODE: f64 = 6_000.0;
/// Per pixel: a solid fill, a gradient plus each stop, and a pattern or picture drawn bicubic.
const WORK_FILL: f64 = 3.0;
const WORK_GRADIENT: f64 = 18.0;
const WORK_STOP: f64 = 1.0;
const WORK_BICUBIC: f64 = 90.0;
/// Per pixel of an embedded picture, decoded on each draw. A progressive JPEG costs the most, in
/// memory too: it is held whole before it becomes pixels.
const WORK_PNG: f64 = 16.0;
const WORK_JPEG: f64 = 50.0;
const BYTES_PICTURE: f64 = 12.0;
/// Per offscreen pixmap, besides its pixels: a group's layer, and the pixmaps of a clip path and
/// mask over it.
const WORK_LAYER_PASS: f64 = 2_000.0;
const WORK_CLIP_PASS: f64 = 8_000.0;
const WORK_MASK_PASS: f64 = 16_000.0;
/// Per pixel of a layer (cleared, drawn back), and of a clip path or mask over it (two pixmaps or
/// more).
const WORK_LAYER: f64 = 18.0;
const WORK_CLIP: f64 = 21.0;
const WORK_MASK: f64 = 34.0;
/// Per pixel of a filter's region: its own, an image converted to or from linearRGB, and the
/// source's alpha read. Each filter weight is at least three times what `svg_price_timings` in
/// tests.rs reports. filtra works through a row 8 pixels at a time, so a filter pixel is one of a
/// row rounded up to 8, and each primitive costs per row besides.
const WORK_FILTER: f64 = 8.0;
const WORK_CONVERT: f64 = 5.0;
const WORK_ALPHA: f64 = 2.0;
const FILTER_CHUNK: f64 = 8.0;
const WORK_PRIMITIVE_ROW: f64 = 100.0;
/// A Gaussian blur: per pass, per row it reads or writes, and per 8 pixels of a row halved or
/// doubled, and blurred.
const WORK_BLUR_PASS: f64 = 2_000.0;
const WORK_RESAMPLE_ROW: f64 = 80.0;
const WORK_RESAMPLE_CHUNK: f64 = 16.0;
const WORK_GAUSS_ROW: f64 = 200.0;
const WORK_GAUSS_CHUNK: f64 = 40.0;
/// Per pixel of each other primitive.
const WORK_OFFSET: f64 = 1.5;
/// A flood, and a picture's pixmap, besides what the picture draws.
const WORK_FILL_REGION: f64 = 1.0;
/// Composite and blend read two inputs. A displacement map reads its source at random, past the
/// caches over a large region.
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
/// Convolution, and each pixel it reads per pixel.
const WORK_CONVOLVE: f64 = 12.0;
const WORK_CONVOLVE_TAP: f64 = 0.9;
/// Turbulence's lattice set up once, then per pixel and octave, of which it draws 24 at most.
const WORK_TURBULENCE_INIT: f64 = 50_000.0;
const WORK_TURBULENCE: f64 = 5.0;
const WORK_OCTAVE: f64 = 25.0;
const MAX_OCTAVES: u32 = 24;
/// Lighting from a distant light, and from a point or spot one.
const WORK_DISTANT_LIGHT: f64 = 10.0;
const WORK_NEAR_LIGHT: f64 = 26.0;
/// A luminance mask in linearRGB, converted pixel by pixel.
const WORK_MASK_LINEAR_RGB: f64 = 27.0;
/// The most stops resvg adds between two of a linearRGB gradient, and the work per pair to add
/// them, on every draw of a path it paints.
const LINEAR_RGB_STOPS: usize = 255;
const WORK_LINEAR_RGB_PAIR: f64 = 12_000.0;
/// Per curve the stroker outlines, and as many times more as it reaches past [`STROKE_NEAR`].
const WORK_STROKED_CURVE: f64 = 6_000.0;
const STROKE_NEAR: f32 = 1e4;
/// The stroker halves a curve until it fits within a quarter pixel: past this an f32 cannot tell.
const STROKE_FAR: f32 = 1e6;
/// Per pixel row a path edge spans, and per pair of edges the rasterizer sorts.
const WORK_EDGE_ROW: f64 = 50.0;
const WORK_EDGE_PAIR: f64 = 0.35;
/// Summed over the pixmaps of one drawing: a filter keeps each primitive's result alive, and the
/// work budget alone allows about 150 MiB of cheap ones.
pub const SVG_MAX_PIXMAP_BYTES: u64 = 64 << 20;
/// Per pixel: a pixmap, a clip path's (with its alpha mask), a mask's (with two) and a morphology's
/// two passes. A convolution keeps a float per channel of each kernel row.
const BYTES_PIXMAP: f64 = 4.0;
const BYTES_CLIP: f64 = 5.0;
const BYTES_MASK: f64 = 6.0;
const BYTES_MORPHOLOGY: f64 = 8.0;
const BYTES_CONVOLVE_ROW: f64 = 16.0;
/// A blur's pass keeps 13 rows of 16-bit results, a row of output and a row of input per 8
/// pixels of a row; a halved image is padded by 32 pixels each side of a row.
const BYTES_BLUR_CHUNK: f64 = 13.0 * 64.0 + 32.0 + 32.0;
const BLUR_PAD: f64 = 64.0;
/// Element nesting, `<use>` copies included: usvg looks an inherited style up through every
/// ancestor, so a deep tree costs past its elements' price. Stock themes nest 11 deep at most.
const SVG_MAX_DEPTH: u32 = 64;
/// Recursion usvg and resvg go through, in element levels: one per level of nesting and
/// `LINK_LEVELS` per link, bounded as `built_elements` says. Stock themes come to 18 at most.
const SVG_MAX_LEVELS: u32 = 96;
/// Stack one link takes, in levels of element nesting.
const LINK_LEVELS: u32 = 4;
/// Nesting and links the pricing walk follows, a few times what an accepted SVG takes.
const WALK_MAX_DEPTH: usize = 4 * SVG_MAX_LEVELS as usize;
/// Elements holding one id that is referred to: each reference is priced for all of them.
const SVG_MAX_SAME_ID: usize = 16;
/// Each use of a picture counts.
pub(crate) const SVG_MAX_IMAGES: usize = 4;
/// Summed over the embedded PNGs and JPEGs; each is decoded again per use.
pub(crate) const SVG_MAX_PICTURE_PIXELS: usize = (MAX_SIDE * MAX_SIDE) as usize;
/// Pictures usvg may ask for while parsing before the rest draw blank; it asks for some it then
/// drops.
const SVG_MAX_PICTURE_USES: usize = 2 * SVG_MAX_IMAGES;

/// From the header, as the decoder resvg draws it with reads it; `None` when that fails or for
/// another kind.
fn raster_size(kind: &ImageKind) -> Option<(u32, u32)> {
    match kind {
        ImageKind::PNG(data) => {
            let reader =
                png::Decoder::new(std::io::Cursor::new(data.as_slice())).read_info().ok()?;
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

/// The pixels of an SVG of `size` in a `side` square, its shape kept, and the scale to them.
fn fitted(size: Size, side: u32) -> ((u32, u32), Transform) {
    let scale = side as f32 / size.width().max(size.height());
    let pixels = |len: f32| ((len * scale).round() as u32).clamp(1, side);
    let (w, h) = (pixels(size.width()), pixels(size.height()));
    ((w, h), Transform::from_scale(w as f32 / size.width(), h as f32 / size.height()))
}

/// Why `tree` is refused at `px` square, or `None` within the limits.
pub(crate) fn svg_over_budget(tree: &usvg::Tree, px: u32, budget: f64) -> Option<&'static str> {
    price(tree, px, budget).over
}

/// What drawing `tree` at `px` square takes; the walk stops once over.
fn price(tree: &usvg::Tree, px: u32, budget: f64) -> Cost {
    let ((w, h), ts) = fitted(tree.size(), px);
    let mut cost = Cost { budget, ..Cost::default() };
    let canvas = (w as f32, h as f32);
    cost.pixmap(canvas, BYTES_PIXMAP);
    cost.children(tree.root(), ts, canvas, layer_bound(canvas));
    cost
}

/// Refused before usvg builds it.
const PAST_BUILD: &str = "past the build budget once uses and references expand";
/// The refusals for what does not shrink with the canvas.
const PAST_BUDGET: &str = "past the render budget";
const PAST_PIXMAPS: &str = "pixmaps past the size limit";

/// `px`, or for a `tree` past `budget` there the largest side within it, down to a quarter of `px`.
pub(crate) fn svg_side(tree: &usvg::Tree, px: u32, budget: f64) -> Result<u32, &'static str> {
    let floor = (px / 4).max(1);
    let mut side = px;
    loop {
        match svg_over_budget(tree, side, budget) {
            None => return Ok(side),
            Some(PAST_BUDGET | PAST_PIXMAPS) if side > floor => side = (side * 3 / 4).max(floor),
            Some(why) => return Err(why),
        }
    }
}

/// The work to outline `p`'s stroke at `scale`, infinite where it may never end.
fn stroker(p: &usvg::Path, scale: f32) -> f64 {
    let Some(stroke) = p.stroke() else {
        return 0.0;
    };
    let b = p.data().bounds();
    let reach = [b.left(), b.top(), b.right(), b.bottom(), stroke.width().get()]
        .map(|v| v.abs() * scale)
        .into_iter()
        .fold(0.0, f32::max);
    if reach > STROKE_FAR {
        return f64::INFINITY;
    }
    let verbs = p.data().verbs();
    let curved = |v: &&PathVerb| matches!(v, PathVerb::Quad | PathVerb::Cubic);
    let curves = verbs.iter().filter(curved).count() as f64 / verbs.len() as f64 * segments(p);
    curves * WORK_STROKED_CURVE * f64::from((reach / STROKE_NEAR).max(1.0))
}

/// The work of the strokes usvg outlines once each, unscaled, to know a layer's bounds.
fn stroke_bounds(g: &Group) -> f64 {
    let mut work = 0.0;
    for n in g.children() {
        match n {
            Node::Path(p) => work += stroker(p, 1.0),
            Node::Group(g) => {
                work += stroke_bounds(g);
                // `subroots` gives a mask and the mask on it, and no further one.
                let masks = std::iter::successors(g.mask(), |m| m.mask()).skip(2);
                work += masks.map(|m| stroke_bounds(m.root())).sum::<f64>();
            }
            _ => {}
        }
        n.subroots(|root| work += stroke_bounds(root));
    }
    work
}

/// What drawing a tree asks of resvg, mirroring its walk: each node with its device transform, its
/// pixmap's size and resvg's bound on a layer under it.
#[derive(Default)]
struct Cost {
    budget: f64,
    work: f64,
    bytes: f64,
    images: usize,
    pixels: usize,
    over: Option<&'static str>,
}

/// Pixels of a device-space rect within the pixmap.
fn area(r: Option<Rect>, target: (f32, f32)) -> f64 {
    r.map_or(0.0, |r| r.width().min(target.0) as f64 * r.height().min(target.1) as f64)
}

/// resvg's bound on a filtered layer: five times the pixmap each way.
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

/// The box of a `bound`-sized rect transformed by `t`, rounded out as resvg does, plus a margin for
/// f32 error. Only `t`'s magnitudes count, so it grows steadily with a skew.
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

/// False for a NaN too, which infinity times nothing makes of an endless tile without a height.
fn within(spent: f64, budget: f64) -> bool {
    spent <= budget
}

impl Cost {
    fn add(&mut self, work: f64) {
        self.work += work;
        if !within(self.work, self.budget) && self.over.is_none() {
            self.over = Some(PAST_BUDGET);
        }
    }

    /// Returns the pixels.
    fn pixmap(&mut self, size: (f32, f32), bytes: f64) -> f64 {
        let pixels = size.0 as f64 * size.1 as f64;
        self.alloc(pixels * bytes);
        pixels
    }

    fn alloc(&mut self, bytes: f64) {
        self.bytes += bytes;
        if !within(self.bytes, SVG_MAX_PIXMAP_BYTES as f64) && self.over.is_none() {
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

    /// As filtra plans it: each primitive writes an image of the region, and a result read in the
    /// other colour space is converted once. Images are all counted, though filtra reuses buffers
    /// no longer read.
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
                let wanted = if map && k == 1 { interpolation } else { linear[i] };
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

    /// filtra's Gaussian blur: a pass per level down, one at the coarsest and one per level back
    /// up, each over every row. An axis halved fewer times keeps its length on the levels past. Two
    /// halved images are alive at once, each row padded.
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

    /// resvg fills the paths into a pixmap of the layer's size, and a child group with a clip path
    /// of its own into one more.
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
            let (sx, sy) = ts.get_scale();
            self.add(stroker(p, sx.max(sy)));
            let rows = rows(p, ts, target.1);
            let stroked = p.stroke_bounding_box().and_then(|b| b.transform(ts));
            let covered = area(stroked, target);
            self.paint(stroke.paint(), ts, covered, bound);
            // The stroker outlines each side of every segment, a dash a closed outline of its own.
            let n = segments(p);
            let width = (stroke.width().get() * sx.max(sy)).min(target.1) as f64;
            let rows = 2.0 * rows + n * 2.0 * (width + 1.0);
            self.add(rows * WORK_EDGE_ROW + 4.0 * n * n * WORK_EDGE_PAIR);
        }
    }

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
                Some((w, h)) if w > MAX_SIDE || h > MAX_SIDE => {
                    Some("an embedded image past the size limit")
                }
                Some((w, h)) => {
                    let pixels = w as usize * h as usize;
                    let jpeg = matches!(kind, ImageKind::JPEG(_));
                    self.add(pixels as f64 * if jpeg { WORK_JPEG } else { WORK_PNG });
                    self.alloc(pixels as f64 * BYTES_PICTURE);
                    self.pixels += pixels;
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

/// Halvings filtra's blur takes along an axis of standard deviation `d` (capped at 1e11) while its
/// variance passes 4; `None` leaves the axis unblurred.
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

/// Pixels left of a row after `n` halvings, at most.
fn halved(len: f64, n: u32) -> f64 {
    (0..n).fold(len, |len, _| (len / 2.0).floor() + 2.0)
}

fn chunks(w: f64) -> f64 {
    (w / FILTER_CHUNK).ceil()
}

fn chunked(w: f64) -> f64 {
    chunks(w) * FILTER_CHUNK
}

/// Dashes are counted along the control polygon, never shorter than the curve.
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

/// Device pixel rows the edges span, each at most `height`, along the control polygon.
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
    pub(crate) static SPENT: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
}

/// Of the stand-in `data:` href [`hoist_pictures`] writes, its data the picture's index.
const PICTURE_MIME: &str = "image/x-reprise-picture";

/// Decoded the first time usvg asks for it.
struct Picture {
    href: String,
    decoded: OnceLock<Decoded>,
    blank: OnceLock<Option<ImageKind>>,
}

/// `size` when known, what usvg draws (`None` when left out) with its PNG or JPEG pixels, and the
/// work of building an SVG one.
#[derive(Default)]
struct Decoded {
    size: Option<Size>,
    drawn: Option<(ImageKind, usize)>,
    work: f64,
}

/// An SVG's text with a stand-in for each `data:` href, and the pictures they held.
struct Hoisted {
    text: String,
    pictures: Vec<Picture>,
}

/// Parses `text` as usvg does, with the work usvg will do to build it. [`entities_over_budget`] and
/// [`xml_work`] go first: roxmltree itself has no limits.
pub(crate) fn parse_xml(
    text: &str,
    budget: f64,
) -> Result<(roxmltree::Document<'_>, f64), &'static str> {
    if let Some(why) = entities_over_budget(text) {
        return Err(why);
    }
    let read = xml_work(text);
    if !within(read, budget) {
        return Err("too many attributes or namespaces");
    }
    let options = roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() };
    let doc = roxmltree::Document::parse_with_options(text, options).map_err(|_| "bad xml")?;
    // usvg copies a `<tref>`'s target text once per `<tref>`, and draws no text.
    if doc.descendants().any(|n| n.has_tag_name("tref")) {
        return Err("a text reference");
    }
    let (built, levels) = built_elements(&doc);
    let work = read + built * WORK_ELEMENT;
    if !within(work, budget) {
        return Err(PAST_BUILD);
    }
    if levels > SVG_MAX_LEVELS {
        return Err("elements or references nested too deep");
    }
    Ok((doc, work))
}

/// roxmltree compares each attribute with the ones before it in its tag, and searches and copies
/// the namespaces in scope. A tag holds no `<`, so it lies between two.
fn xml_work(text: &str) -> f64 {
    let attributes = |tag: &str| tag.matches('=').count() as f64;
    let pairs: f64 = text.split('<').map(|tag| attributes(tag).powi(2)).sum();
    let namespaces = text.matches("xmlns").count() as f64;
    pairs * WORK_ATTRIBUTE_PAIR + namespaces * text.len() as f64 * WORK_NAMESPACE
}

/// Places in CSS where simplecss may fail to read a name, at most: it then counts the lines and
/// columns from the start.
fn stumbles(css: &str) -> f64 {
    let mut before = b' ';
    let places = css.bytes().filter(|&b| {
        let last = std::mem::replace(&mut before, b);
        match b {
            b'#' | b'.' | b'+' | b':' | b'{' => true,
            b'-' => !last.is_ascii_alphabetic(),
            _ => b.is_ascii_digit() && !last.is_ascii_digit(),
        }
    });
    places.count() as f64
}

/// Filter functions in a value: usvg makes each a filter of its own.
fn functions(value: &str) -> f64 {
    value.matches('(').count().saturating_sub(value.matches("url(").count()) as f64
}

/// The work to parse the style sheets, here and in usvg; infinite past [`SVG_MAX_WORK`].
fn sheet_parse_work(sheets: &[String]) -> f64 {
    let work = |sheet: &String| {
        let count = |c: &[char]| sheet.matches(c).count() as f64;
        stumbles(sheet) * sheet.len() as f64 * WORK_STUMBLE
            + count(&[',', '{']) * count(&[':']) * WORK_RULE_COPY
    };
    let work = 2.0 * sheets.iter().map(work).sum::<f64>();
    if work > SVG_MAX_WORK { f64::INFINITY } else { work }
}

/// What parsed style sheets add to each element usvg builds, as if every rule matched it.
#[derive(Default)]
struct Styled {
    /// Parts of the selectors without a combinator: tried on the element alone.
    parts: f64,
    /// The work of the other selectors, and of the declarations.
    work: f64,
    /// Bytes of value the declarations leave the element with.
    values: usize,
    /// Whether a selector may look through any attribute, not only `class`.
    brackets: bool,
}

/// `depth` and `scan` are the document's nesting and the most [`scanned`] of one of its elements.
fn styled(sheets: &[String], depth: u32, scan: f64) -> Styled {
    let mut styled = Styled::default();
    let mut values = std::collections::HashMap::<&str, usize>::new();
    for rule in sheets.iter().flat_map(|s| simplecss::StyleSheet::parse(s).rules) {
        let selector = rule.selector.to_string();
        let words: Vec<&str> = selector.split(' ').collect();
        let parts = (words.len() + selector.matches(['[', ':']).count()) as f64;
        let joins = |word: &str| matches!(word, ">" | "+");
        // A space in an attribute's value counts as one more.
        let descendants = words.array_windows().filter(|[a, b]| !joins(a) && !joins(b)).count();
        if words.len() == 1 {
            styled.parts += parts;
        } else {
            // simplecss tries every choice of ancestors.
            let tries = f64::from(depth).powi(descendants as i32);
            styled.work += tries * parts * (WORK_SELECTOR + scan * WORK_SELECTOR_SCAN);
        }
        for d in rule.declarations {
            // `font` sets a dozen attributes.
            let sets = if d.name == "font" { 4.0 } else { 1.0 };
            styled.work += sets * WORK_DECLARATION;
            let longest = values.entry(d.name).or_default();
            *longest = d.value.len().max(*longest);
        }
    }
    styled.values = values.values().sum();
    styled
}

/// Bytes and nodes one part of a selector looks through on `n`: its attributes, its classes or with
/// `brackets` any value, and what stands before it up to an element.
fn scanned(n: roxmltree::Node, brackets: bool) -> f64 {
    let values = n.attributes().filter(|a| brackets || a.name() == "class");
    let text: usize = values.map(|a| a.value().len()).sum();
    let gap = n.prev_siblings().skip(1).take_while(|s| !s.is_element()).count();
    (n.attributes().len() + text + gap) as f64
}

/// Elements usvg builds from `doc`, over-estimated, and a bound on the levels usvg and resvg
/// recurse through. A `<use>` copies its target; a clip path, mask or filter is converted for each
/// element naming it, and any other link for each element under that one (each vertex, for a
/// marker). A `<style>` reference counts against every element. usvg also searches each element an
/// `<feImage>` names for loops once, its filter used or not. Every element holding an id counts.
///
/// Levels: usvg cuts reference loops, so a chain passes each definition once. The bound adds the
/// nesting outside the definitions, a link plus the nesting of each definition that may name a
/// reference, the same for as many others as a style sheet can add references to, and the deepest
/// of the rest. A marker's context paint can draw a pattern again, so an SVG with markers, patterns
/// and a `context-` paint is refused.
fn built_elements(doc: &roxmltree::Document) -> (f64, u32) {
    use std::collections::HashMap;
    type Node<'a, 'i> = roxmltree::Node<'a, 'i>;
    /// A node with what is under it; `read` and `built` are work, counted in elements.
    #[derive(Clone, Copy, Default)]
    struct Built {
        elements: f64,
        /// Styles split and sheets matched, which a reference does not repeat.
        read: f64,
        built: f64,
        /// Points where a marker can be drawn.
        vertices: f64,
        levels: u32,
        /// `levels` without the definitions.
        main: u32,
        /// Whether one may name a reference, may name a clip path, or is an `<feImage>`.
        names: bool,
        clips: bool,
        pictures: bool,
    }
    struct Walk<'a, 'i> {
        ids: HashMap<&'a str, Vec<Node<'a, 'i>>>,
        /// None while a walk of the node is under way.
        seen: HashMap<roxmltree::NodeId, Option<Built>>,
        current: Option<roxmltree::NodeId>,
        /// The work of the elements walked so far, each once.
        walked: f64,
        styled: Styled,
        /// Bytes of value an element may inherit, its own included.
        inherited: HashMap<roxmltree::NodeId, usize>,
        /// Whether a child may take its parent's clip path, mask or filter by `inherit`.
        inherits: bool,
        /// Digits of the sides a radius in `%` can be a share of, summed: each can be a share too.
        view: f64,
        /// Elements an `<feImage>` names.
        pictured: std::collections::HashSet<roxmltree::NodeId>,
        /// Attributes that may name a target the document holds.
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
    /// What a style sheet can add to a target that carries no reference: any, only a clip path, or
    /// none, so that it can only end a chain.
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
    /// Whether the attribute, or a declaration of a `style`, may name a target through one of
    /// `kinds`: usvg reads a reference only from a `url(`, or from an ancestor's value through
    /// `inherit`.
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
    /// The ids in `url(#id)`, as svgtypes reads a paint, a FuncIRI or a filter list.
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
    /// `.1.1` holds two.
    fn numbers(v: &str) -> f64 {
        let tokens = v.split(|c: char| !(c.is_ascii_digit() || c == '.')).filter(|t| !t.is_empty());
        tokens.map(|t| t.matches('.').count().max(1)).sum::<usize>() as f64
    }
    /// The digits before the point of the largest number in `v`, or a few more.
    fn digits(v: &str) -> f64 {
        let run = |s: &str| s.bytes().take_while(u8::is_ascii_digit).count();
        let whole = v.split(|c: char| !(c.is_ascii_digit() || c == '.')).map(run).max();
        let exponents = v.split(['e', 'E']).skip(1).map(|e| {
            let e = e.trim_start_matches('+');
            e[..run(e)].parse().unwrap_or(0.0)
        });
        whole.unwrap_or(0) as f64 + exponents.fold(0.0, f64::max)
    }
    /// Infinite in `em`: each font's size can be a multiple of the one outside.
    fn length(v: &str) -> f64 {
        if v.contains("em") || v.contains("ex") { f64::INFINITY } else { digits(v) }
    }
    /// The curves usvg makes of an ellipse, its radius of so many digits: the sixth root of 11
    /// radii.
    fn curves(digits: f64) -> f64 {
        10f64.powf((digits + 1.05) / 6.0).max(4.0)
    }
    impl<'a, 'i> Walk<'a, 'i> {
        fn targets(&mut self, id: &str) -> Vec<Node<'a, 'i>> {
            let held = self.ids.get(id).cloned().unwrap_or_default();
            if held.len() > SVG_MAX_SAME_ID {
                self.walked = f64::INFINITY;
                return Vec::new();
            }
            held
        }
        /// Whether the elements walked alone pass the budget: no value is read after that.
        fn spent(&self) -> bool {
            !within(self.walked * WORK_ELEMENT, SVG_MAX_WORK)
        }
        /// Points of the path usvg makes of `n`.
        fn vertices(&self, n: Node) -> f64 {
            let shape = matches!(n.tag_name().name(), "line" | "rect" | "circle" | "ellipse");
            let points = |a: roxmltree::Attribute| match (a.name(), a.value()) {
                ("d", v) if v.contains(['a', 'A']) => numbers(v) / 8.0 * curves(digits(v)) + 1.0,
                ("d" | "points", v) => numbers(v) / 2.0 + 1.0,
                ("r" | "rx" | "ry", v) if shape => {
                    curves(length(v) + if v.contains('%') { self.view } else { 0.0 })
                }
                _ => 0.0,
            };
            n.attributes().map(points).sum::<f64>() + if shape { 6.0 } else { 0.0 }
        }
        /// The `read` and `built` work of `n` alone, which has so many vertices.
        fn own(&self, n: Node, vertices: f64) -> (f64, f64) {
            let part = WORK_SELECTOR + scanned(n, self.styled.brackets) * WORK_SELECTOR_SCAN;
            let mut read = self.styled.parts * part + self.styled.work;
            read += n.children().filter(|c| !c.is_element()).count() as f64 * WORK_PART;
            if n.has_tag_name("text") {
                let texts = n.descendants().filter(|c| c.is_text()).filter_map(|c| c.text());
                let (parts, bytes) = texts.fold((0, 0), |(n, len), t| (n + 1, len + t.len()));
                read += parts as f64 * bytes as f64 * WORK_PART_TEXT;
            }
            let mut built = WORK_ELEMENT + vertices * WORK_VERTEX;
            for a in n.attributes() {
                let len = a.value().len() as f64;
                read += WORK_ATTRIBUTE;
                match a.name() {
                    "d" | "points" | "href" => built += len * WORK_PLAIN_TEXT,
                    "style" => read += stumbles(a.value()) * len * WORK_STUMBLE,
                    _ => {}
                }
            }
            (read / WORK_ELEMENT, built / WORK_ELEMENT)
        }
        fn walk(&mut self, n: Node<'a, 'i>, depth: usize) -> Built {
            match self.seen.get(&n.id()) {
                Some(Some(known)) => return *known,
                // An element naming itself costs nothing more. A link back into an enclosing node
                // still being walked would price that node too low, and the walk follows links
                // usvg ignores, so usvg need not cut such a loop: it is refused.
                Some(None) if self.current == Some(n.id()) => return Built::default(),
                Some(None) => {
                    return Built { built: f64::INFINITY, ..Built::default() };
                }
                None if depth > WALK_MAX_DEPTH || self.spent() => {
                    return Built { built: f64::INFINITY, ..Built::default() };
                }
                None => {}
            }
            let vertices = self.vertices(n);
            let (read, built) = self.own(n, vertices);
            self.walked += read + built;
            if self.spent() {
                return Built { built: f64::INFINITY, ..Built::default() };
            }
            let inherited = self.inherited.get(&n.id()).map_or(0, |i| i + self.styled.values);
            let inherited = inherited as f64 * WORK_TEXT / WORK_ELEMENT;
            self.seen.insert(n.id(), None);
            let outer = self.current.replace(n.id());
            let mut b = Built {
                elements: 1.0,
                read,
                built: built + inherited,
                vertices,
                levels: 1,
                main: 1,
                names: (n.attributes()).any(|a| may_name(a.name(), a.value(), &self.kinds)),
                clips: (n.attributes()).any(|a| may_name(a.name(), a.value(), &self.clip_kinds)),
                pictures: n.has_tag_name("feImage"),
            };
            for c in n.children().filter(|c| c.is_element()) {
                let built = self.walk(c, depth + 1);
                b.elements += built.elements;
                b.read += built.read;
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
                    if name == "filter" {
                        once += functions(value);
                    }
                    let targets: Vec<Node> =
                        ids.into_iter().flat_map(|id| self.targets(id)).collect();
                    for t in targets {
                        if name == "href" && n.has_tag_name("feImage") {
                            self.pictured.insert(t.id());
                        }
                        let t = self.walk(t, depth + 1);
                        if copy {
                            b.elements += t.elements;
                            b.read += t.read;
                            b.built += t.built + t.elements * inherited;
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
            let takers = if self.inherits { b.elements } else { 1.0 };
            b.built += once * takers + refs * b.elements + marked * b.vertices;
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
    let parsed = sheet_parse_work(&sheets) / WORK_ELEMENT;
    if parsed.is_infinite() {
        return (parsed, 0);
    }
    let brackets = sheets.iter().any(|s| s.contains('['));
    let mut inherited: HashMap<roxmltree::NodeId, usize> = HashMap::new();
    let (mut depth, mut scan, mut inherits, mut view) = (1, 0.0, false, 0.0);
    for n in doc.descendants().filter(|n| n.is_element()) {
        let above = n.parent_element().and_then(|p| inherited.get(&p.id())).copied();
        let values = n.attributes().filter(|a| !matches!(a.name(), "d" | "points" | "href"));
        let own: usize = values.map(|a| a.value().len()).sum();
        inherited.insert(n.id(), above.unwrap_or_default() + own);
        inherits |= n.attributes().any(|a| a.value().contains("inherit"));
        if matches!(n.tag_name().name(), "svg" | "symbol" | "use") {
            let side =
                |a: &roxmltree::Attribute| matches!(a.name(), "width" | "height" | "viewBox");
            view += n.attributes().filter(side).map(|a| length(a.value())).sum::<f64>();
        }
        if !sheets.is_empty() {
            let levels = n.ancestors().take(SVG_MAX_DEPTH as usize + 1).count();
            depth = depth.max(levels as u32);
            scan = scanned(n, brackets).max(scan);
        }
    }
    inherits |= sheets.iter().any(|s| s.contains("inherit"));
    let lower: Vec<String> = sheets.iter().map(|s| s.to_ascii_lowercase()).collect();
    // A kind of target no attribute or style sheet may name is never reached, and an attribute
    // continues a chain only through a kind the document holds, a filter through an `<feImage>`.
    let tags: std::collections::HashSet<&str> =
        doc.descendants().map(|n| n.tag_name().name()).collect();
    let (mut reached, mut kinds) = (Vec::new(), Vec::new());
    for (tag, names) in [
        ("clipPath", &["clip-path"][..]),
        ("filter", &["filter"]),
        ("marker", &["marker", "marker-end", "marker-mid", "marker-start"]),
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
    let clip_kinds = kinds.iter().copied().filter(|&k| k == "clip-path").collect();
    let mut w = Walk {
        ids,
        seen: HashMap::new(),
        current: None,
        walked: 0.0,
        styled: Styled { brackets, ..styled(&sheets, depth, scan) },
        inherited,
        inherits,
        view,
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
    let mut built = parsed + root.read + root.built + searched;
    let vertices = if w.kinds.contains(&"marker") { root.vertices } else { 0.0 };
    for sheet in &sheets {
        let targets: Vec<Node> = urls(sheet).flat_map(|id| w.targets(id)).collect();
        for t in targets {
            built += w.walk(t, 0).built * (root.elements + vertices);
        }
        if sheet.contains("filter") {
            built += functions(sheet) * root.elements;
        }
    }
    // Unused definitions count by their elements alone, so a walk cut short in one shows only here.
    if !within(built * WORK_ELEMENT, SVG_MAX_WORK) || w.spent() {
        return (f64::INFINITY, 0);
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
        // Whether the target carries a reference further, and else which ones a style sheet can
        // add: inside a clip path only a `clip-path` counts; a gradient's stops and a filter's
        // primitives carry none.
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
    let levels = (root.main).saturating_add(chained).saturating_add(styled).saturating_add(last);
    (built, levels)
}

/// Refuses an entity holding markup or a reference, and more than `SVG_MAX_BYTES` once every
/// reference expands to the longest value.
fn entities_over_budget(text: &str) -> Option<&'static str> {
    let space = |c: char| c.is_ascii_whitespace();
    let mut longest = 0;
    for decl in text.split("<!ENTITY").skip(1) {
        let decl = decl.trim_start_matches(space);
        let decl = decl.strip_prefix('%').unwrap_or(decl).trim_start_matches(space);
        let decl = decl.trim_start_matches(|c| !space(c)).trim_start_matches(space);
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
    let references =
        (text.split('&').skip(1)).filter(|r| !BUILT_IN.iter().any(|b| r.starts_with(b))).count();
    (references.saturating_mul(longest) > SVG_MAX_BYTES).then_some("entities past the size limit")
}

/// Each with its value's range in the text.
fn data_hrefs<'a>(
    doc: &'a roxmltree::Document,
) -> impl Iterator<Item = (std::ops::Range<usize>, &'a str)> {
    doc.descendants()
        .flat_map(|n| n.attributes())
        .filter(|a| a.name() == "href" && data_url::DataUrl::process(a.value()).is_ok())
        .map(|a| (a.range_value(), a.value()))
}

/// usvg decodes an href again for every `<use>` copy of it, so a small file could ask for
/// gigabytes: a stand-in names each picture.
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
    Ok(Hoisted { text: out, pictures })
}

fn decode_picture(href: &str, budget: f64) -> Decoded {
    let mut d = Decoded::default();
    d.drawn = drawn_picture(href, budget, &mut d);
    d
}

/// The picture as usvg reads it with its PNG or JPEG pixels, setting `d`'s size and work once
/// known. `None` for GIF, WebP, a side past 1024, or an SVG embedding pictures or over `budget`.
fn drawn_picture(href: &str, budget: f64, d: &mut Decoded) -> Option<(ImageKind, usize)> {
    #[cfg(test)]
    SPENT.with(|s| s.set((s.get().0 + 1, s.get().1)));
    let url = data_url::DataUrl::process(href).ok()?;
    let (data, _) = url.decode_to_vec().ok()?;
    let options = usvg::Options { max_depth: SVG_MAX_DEPTH, ..Default::default() };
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
        let work = work + stroke_bounds(tree.root());
        if !within(work, budget) {
            return None;
        }
        d.work = work;
        // At 1 px only its nodes count: the icon's own walk prices its pixels where it is drawn.
        return svg_over_budget(&tree, 1, budget - work)
            .is_none()
            .then_some((ImageKind::SVG(tree), 0));
    }
    let read = usvg::ImageHrefResolver::default_data_resolver();
    let kind = read(&mime, data.into(), &options, &no_pictures)?;
    let (w, h) = raster_size(&kind)?;
    d.size = Size::from_wh(w as f32, h as f32);
    (w <= MAX_SIDE && h <= MAX_SIDE).then_some((kind, w as usize * h as usize))
}

/// An SVG that draws nothing, for a picture left out: usvg would drop the element, leaving a filter
/// or mask over it no box and logging a warning.
fn blank(size: Option<Size>) -> Option<ImageKind> {
    let (w, h) = size.map_or((1.0, 1.0), |s| (s.width(), s.height()));
    let text = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}"/>"#);
    let tree =
        usvg::Tree::from_str(&text, &usvg::Options::default(), &usvg::Resolvers::default()).ok()?;
    Some(ImageKind::SVG(tree))
}

/// A picture past the budgets draws [`blank`].
fn svg_tree(text: &str) -> Result<Svg, String> {
    let (doc, work) = parse_xml(text, SVG_MAX_WORK)?;
    if data_hrefs(&doc).next().is_none() {
        return tree_with(&doc, work, &[]);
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

/// `doc`'s stand-in hrefs index `pictures`. `work` counts on with each SVG picture built, which
/// gets what the budget has left.
fn tree_with(doc: &roxmltree::Document, work: f64, pictures: &[Picture]) -> Result<Svg, String> {
    #[derive(Default)]
    struct Spent {
        calls: usize,
        drawn: usize,
        pixels: usize,
        work: f64,
        left_out: bool,
    }
    let spent = Mutex::new(Spent { work, ..Spent::default() });
    let options = usvg::Options { max_depth: SVG_MAX_DEPTH, ..Default::default() };
    // No file references: the icon comes from a peer, and usvg's default resolver reads any path.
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
                spent.left_out = true;
                let size = decoded.and_then(|d| d.size);
                p.blank.get_or_init(|| blank(size)).clone()
            }),
            resolve_string: Box::new(|_, _, _| None),
        },
    };
    let tree = usvg::Tree::from_xmltree(doc, &options, &resolvers).map_err(|e| e.to_string())?;
    drop(resolvers);
    let Spent { work, left_out, .. } = spent.into_inner().unwrap_or_else(PoisonError::into_inner);
    // Before anything asks the tree for a layer's bounds.
    let built = work + stroke_bounds(tree.root());
    if !within(built, SVG_MAX_WORK) {
        return Err(PAST_BUILD.into());
    }
    Ok(Svg { tree, built, left_out })
}
