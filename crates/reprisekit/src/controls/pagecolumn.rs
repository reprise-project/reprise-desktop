//! Page column: a document's pages one under another or two to a row, or a column of page
//! thumbnails with their numbers. Everything is device px in the column's own space, top-left
//! at 0; the host scrolls it and adds its view's origin before drawing. Page sizes come in
//! points.

use std::ops::Range;

use crate::access::{self, Tree, accesskit};
use crate::look::Paint;
use crate::look::widgets::draw_focus_ring;
use crate::look::widgets::item::{self, Mark};
use crate::raster::{Canvas, Insets, Rect};
use crate::shape;
use crate::text::{Align, TextRenderer};
use crate::theme::Color;
use accesskit::{NodeId, Role};

const PAPER: Color = Color::rgb(0xFF, 0xFF, 0xFF);
/// A message's ink on the paper when the scheme's window text is too light to read there.
const PAPER_INK: Color = Color::rgb(0, 0, 0);
/// How far Classic's hard shadow falls right and down past the frame, logical px.
const CLASSIC_SHADOW: i32 = 3;
/// The highlight frame round a selected thumbnail's picture in Classic, logical px.
pub const SELECTION_PAD: i32 = 3;
/// Logical px from a thumbnail's picture to its label, clear of the frame, shadow and highlight.
const LABEL_TOP: i32 = 5;
/// Logical px a label's highlight reaches past its text on each side.
const LABEL_SIDE: i32 = 2;
/// Logical px a label's line holds over its font size.
const LABEL_LEADING: i32 = 3;
/// The alpha of the highlight tint over a Find hit that is not the current one.
const HIT_ALPHA: u8 = 0x60;

/// A soft-edged look's page edge: a translucent black frame, and a black shadow `drop` px down
/// whose alpha falls from `edge` at the frame to nothing `reach` px out, as the square of the
/// distance left. Px are logical.
#[derive(Clone, Copy)]
struct SoftEdge {
    frame: u8,
    edge: f64,
    reach: i32,
    drop: i32,
}

const BLUE_EDGE: SoftEdge = SoftEdge {
    frame: 0x70,
    edge: 0.30,
    reach: 3,
    drop: 1,
};

const GLASS_EDGE: SoftEdge = SoftEdge {
    frame: 0x48,
    edge: 0.24,
    reach: 6,
    drop: 2,
};

/// Each page's place in a column, device px, and the column's size. The rects run in rows of
/// `across` pages (0 counts as 1), left to right and top to bottom.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Column {
    pub rects: Vec<Rect>,
    pub size: (i32, i32),
    pub across: usize,
}

impl Column {
    fn row_count(&self) -> usize {
        self.rects.len().div_ceil(self.across.max(1))
    }

    /// Row `r`'s top and bottom.
    fn row_span(&self, r: usize) -> (i32, i32) {
        let row = self.row(r);
        let bottom = row.iter().map(Rect::bottom).max().unwrap_or(i32::MIN);
        (row.first().map_or(i32::MIN, |p| p.y), bottom)
    }

    fn row(&self, r: usize) -> &[Rect] {
        let a = self.across.max(1);
        &self.rects[(r * a).min(self.rects.len())..((r + 1) * a).min(self.rects.len())]
    }

    /// The first row for which `before` is false; `before` holds for every row ahead of it.
    fn first_row(&self, before: impl Fn((i32, i32)) -> bool) -> usize {
        let (mut lo, mut hi) = (0, self.row_count());
        while lo < hi {
            let mid = (lo + hi) / 2;
            match before(self.row_span(mid)) {
                true => lo = mid + 1,
                false => hi = mid,
            }
        }
        lo
    }
}

/// How the pages sit in a [`pages`] column: one to a row, or in rows of two that meet at a
/// spine down the column's middle, the first page on the left.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Spread {
    #[default]
    One,
    Two,
}

impl Spread {
    pub fn across(self) -> usize {
        match self {
            Spread::One => 1,
            Spread::Two => 2,
        }
    }
}

fn round(v: f64) -> i32 {
    v.round() as i32
}

/// Pages at `scale` device px per point, `gap` points apart with `margin` points round the
/// column. A page's rect is its corners rounded (y0 = round(top_pt * scale), y1 =
/// round(bottom_pt * scale)), so the column's height is round(total_pt * scale) and abutting
/// pages never overlap.
///
/// [`Spread::One`] centres each page across the widest: the height in points is margin*2 +
/// sum(h) + gap*(n-1), the width margin*2 + max(w). [`Spread::Two`] puts each pair's left page
/// against the spine and its right page `gap` past it, both at the row's top, each row as tall
/// as its taller page: the width is margin*2 + max(w)*2 + gap.
pub fn pages(sizes: &[(f32, f32)], spread: Spread, scale: f64, gap: f32, margin: f32) -> Column {
    let (gap, margin) = (f64::from(gap), f64::from(margin));
    let widest = sizes.iter().map(|s| f64::from(s.0)).fold(0.0, f64::max);
    let mut top = margin;
    let mut rects = Vec::with_capacity(sizes.len());
    for row in sizes.chunks(spread.across()) {
        let mut tallest = 0.0;
        for (k, &(w, h)) in row.iter().enumerate() {
            let (w, h) = (f64::from(w), f64::from(h));
            let left = match (spread, k) {
                (Spread::One, _) => margin + (widest - w) / 2.0,
                (Spread::Two, 0) => margin + widest - w,
                (Spread::Two, _) => margin + widest + gap,
            };
            let (x0, x1) = (round(left * scale), round((left + w) * scale));
            let (y0, y1) = (round(top * scale), round((top + h) * scale));
            rects.push(Rect::new(x0, y0, x1 - x0, y1 - y0));
            tallest = f64::max(tallest, h);
        }
        top += tallest + gap;
    }
    let bottom = if sizes.is_empty() { margin } else { top - gap };
    let wide = match spread {
        Spread::One => widest,
        Spread::Two => widest * 2.0 + gap,
    };
    Column {
        rects,
        size: (
            round((margin * 2.0 + wide) * scale),
            round((bottom + margin) * scale),
        ),
        across: spread.across(),
    }
}

/// `(w, h)` points fitted into a `side` px square, aspect kept, at least 1x1.
fn fitted((w, h): (f32, f32), side: i32) -> (i32, i32) {
    let side = side.max(1);
    if w <= 0.0 || h <= 0.0 {
        return (side, side);
    }
    let short = |a: f32, b: f32| round(f64::from(side) * f64::from(a) / f64::from(b)).max(1);
    if w >= h {
        (side, short(h, w))
    } else {
        (short(w, h), side)
    }
}

/// Thumbnails: each page fitted into a `side` x `side` device-px box (aspect kept, at least
/// 1x1), centred in a column `width` px wide, with a label row `label_h` px under each box and
/// `gap` px between entries and above the first and under the last. A picture sits on its box's
/// foot, so its label row ([`label_height`]) is right under it. `rects` are the fitted pictures.
pub fn thumbs(sizes: &[(f32, f32)], width: i32, side: i32, label_h: i32, gap: i32) -> Column {
    let pitch = side + label_h + gap;
    let rects = sizes
        .iter()
        .enumerate()
        .map(|(i, &size)| {
            let (w, h) = fitted(size, side);
            let foot = gap + i as i32 * pitch + side;
            Rect::new((width - w) / 2, foot - h, w, h)
        })
        .collect();
    Column {
        rects,
        size: (width, gap + sizes.len() as i32 * pitch),
        across: 1,
    }
}

/// The pages of the page rows any part of which lies in rows `top..top + height`; empty when
/// none does.
pub fn visible(col: &Column, top: i32, height: i32) -> Range<usize> {
    let (a, n) = (col.across.max(1), col.rects.len());
    let from = (col.first_row(|(_, bottom)| bottom <= top) * a).min(n);
    if height <= 0 {
        return from..from;
    }
    let to = (col.first_row(|(y, _)| y < top + height) * a).min(n);
    from..to.max(from)
}

/// The page whose rect, grown by `slop` px, holds (`x`, `y`); thumbnails pass their label and
/// selection pad as slop. Where two grown rects overlap, the upper page wins.
pub fn at(col: &Column, x: i32, y: i32, slop: i32) -> Option<usize> {
    let slop = slop.max(0);
    visible(col, y - slop, 2 * slop + 1).find(|&i| col.rects[i].inset(-slop).contains(x, y))
}

/// The page nearest (`x`, `y`): in the first row reaching below `y` (the last row past the
/// column's end), the rightmost page whose left edge `x` reaches, else the row's first.
pub fn near(col: &Column, x: i32, y: i32) -> Option<usize> {
    let last = col.row_count().checked_sub(1)?;
    let r = col.first_row(|(_, bottom)| bottom <= y).min(last);
    let k = col.row(r).iter().rposition(|p| p.x <= x).unwrap_or(0);
    Some(r * col.across.max(1) + k)
}

/// The scale that fits the widest row's width, margins included as in [`pages`] and in
/// [`Spread::Two`] the spine's `gap`, into `width` device px; 1 for no room or no pages.
pub fn fit_width(sizes: &[(f32, f32)], spread: Spread, width: i32, gap: f32, margin: f32) -> f64 {
    let widest = sizes.iter().map(|s| f64::from(s.0)).fold(0.0, f64::max);
    if widest <= 0.0 {
        return 1.0;
    }
    ratio(
        width,
        row_width(widest, spread, gap) + 2.0 * f64::from(margin),
    )
    .unwrap_or(1.0)
}

/// The scale at which any row fits whole into `room` device px, margins included on every side
/// and in [`Spread::Two`] the spine's `gap`; 1 for no room or no pages.
pub fn fit_page(
    sizes: &[(f32, f32)],
    spread: Spread,
    room: (i32, i32),
    gap: f32,
    margin: f32,
) -> f64 {
    let m = 2.0 * f64::from(margin);
    let widest = sizes.iter().map(|s| f64::from(s.0)).fold(0.0, f64::max);
    let tallest = sizes.iter().map(|s| f64::from(s.1)).fold(0.0, f64::max);
    let wide = row_width(widest, spread, gap);
    match (ratio(room.0, wide + m), ratio(room.1, tallest + m)) {
        (Some(a), Some(b)) if widest > 0.0 && tallest > 0.0 => a.min(b),
        _ => 1.0,
    }
}

/// Points across a row of pages no wider than `widest`.
fn row_width(widest: f64, spread: Spread, gap: f32) -> f64 {
    match spread {
        Spread::One => widest,
        Spread::Two => widest * 2.0 + f64::from(gap),
    }
}

fn ratio(px: i32, pt: f64) -> Option<f64> {
    (px > 0 && pt > 0.0 && pt.is_finite()).then(|| f64::from(px) / pt)
}

/// The colour the host fills round the pages: the look's work area colour, else the scheme's
/// button shadow.
pub fn ground(p: &Paint) -> Color {
    match p.look.style().and_then(|st| st.workspace) {
        Some([top, foot]) => top.toward(foot, 0x80),
        None => p.cs.button_shadow,
    }
}

fn soft_edge(p: &Paint) -> Option<SoftEdge> {
    let st = p.look.style()?;
    Some(if st.glass.is_some() {
        GLASS_EDGE
    } else {
        BLUE_EDGE
    })
}

/// Device px the frame and shadow [`draw_page`] draws reach past a page's rect on each side.
pub fn reach(p: &Paint) -> Insets {
    let s = p.s.max(1);
    match soft_edge(p) {
        Some(e) => Insets::new(
            1 + e.reach,
            1 + e.reach - e.drop,
            1 + e.reach,
            1 + e.reach + e.drop,
        )
        .scaled(s),
        None => Insets::new(1, 1, 1 + CLASSIC_SHADOW, 1 + CLASSIC_SHADOW).scaled(s),
    }
}

/// Classic's page edge round `r`: a 1 px window-frame line, and a hard shadow down and right.
fn classic_edge(c: &mut Canvas, p: &Paint, r: Rect) {
    let s = p.s.max(1);
    let (shadow, frame) = (p.cs.button_dk_shadow, p.cs.window_frame);
    let sh = CLASSIC_SHADOW * s;
    c.fill_rect(Rect::new(r.right() + s, r.y + sh, sh, r.height + s), shadow);
    c.fill_rect(Rect::new(r.x + sh, r.bottom() + s, r.width + s, sh), shadow);
    let f = r.inset(-s);
    for edge in [
        Rect::new(f.x, f.y, f.width, s),
        Rect::new(f.x, f.bottom() - s, f.width, s),
        Rect::new(f.x, r.y, s, r.height),
        Rect::new(r.right(), r.y, s, r.height),
    ] {
        c.fill_rect(edge, frame);
    }
}

/// A soft-edged look's page edge round `r`: the shadow (outside the frame only, so the
/// translucent frame never doubles it), then the frame.
fn soft_page_edge(c: &mut Canvas, p: &Paint, r: Rect, e: SoftEdge) {
    let s = p.s.max(1);
    let f = r.inset(-s);
    let k = f64::from(s);
    let (fx, fy) = (f64::from(f.x), f64::from(f.y + e.drop * s));
    let (fw, fh) = (f64::from(f.width) / k, f64::from(f.height) / k);
    let reach = f64::from(e.reach);
    let shade = |x: i32, y: i32| {
        let dx = (f64::from(x) + 0.5 - fx) / k;
        let dy = (f64::from(y) + 0.5 - fy) / k;
        let out = shape::rounded_distance(dx, dy, fw, fh, 0.0).max(0.0);
        let left = (1.0 - out / reach).max(0.0);
        let a = (e.edge * left * left * 255.0).round() as u8;
        shape::pack(shape::premul(Color::rgb(0, 0, 0), a))
    };
    let g = reach_box(f, e, s);
    for band in [
        Rect::new(g.x, g.y, g.width, f.y - g.y),
        Rect::new(g.x, f.bottom(), g.width, g.bottom() - f.bottom()),
        Rect::new(g.x, f.y, f.x - g.x, f.height),
        Rect::new(f.right(), f.y, g.right() - f.right(), f.height),
    ] {
        c.compose_device(band, shade);
    }
    let ink = shape::pack(shape::premul(Color::rgb(0, 0, 0), e.frame));
    for edge in [
        Rect::new(f.x, f.y, f.width, s),
        Rect::new(f.x, f.bottom() - s, f.width, s),
        Rect::new(f.x, r.y, s, r.height),
        Rect::new(r.right(), r.y, s, r.height),
    ] {
        c.compose_device(edge, |_, _| ink);
    }
}

/// The frame `f` grown by the shadow's reach, shifted down by its drop.
fn reach_box(f: Rect, e: SoftEdge, s: i32) -> Rect {
    let n = e.reach * s;
    Rect::new(
        f.x - n,
        f.y - n + e.drop * s,
        f.width + 2 * n,
        f.height + 2 * n,
    )
    .union(&f)
}

/// One page at `r` (device px on `c`, which may be at scale 1 or 2): a 1 px frame and a shadow
/// in the look's colours outside `r` ([`reach`]), white inside, then `picture` (premultiplied
/// device px on a scale-1 canvas) composed over its rect `at` (device px on `c`), cut to `r`. A
/// picture of another size than `at` is stretched over it, nearest pixel: a picture drawn at
/// another zoom stands in until one at this zoom arrives. `message` (font size in device px)
/// draws centred in the page in the window text colour (black when that is too light for the
/// paper) in place of the picture, for a page that cannot be shown.
pub fn draw_page(
    c: &mut Canvas,
    p: &Paint,
    r: Rect,
    picture: Option<(&Canvas, Rect)>,
    message: Option<(&TextRenderer, &str, u32)>,
) {
    c.in_device_px(|c| match soft_edge(p) {
        Some(e) => soft_page_edge(c, p, r, e),
        None => classic_edge(c, p, r),
    });
    draw_sheet(c, p, r, picture, message);
}

/// [`draw_page`] without the edge.
pub fn draw_sheet(
    c: &mut Canvas,
    p: &Paint,
    r: Rect,
    picture: Option<(&Canvas, Rect)>,
    message: Option<(&TextRenderer, &str, u32)>,
) {
    c.in_device_px(|c| {
        c.fill_rect(r, PAPER);
        if let Some((text, message, px)) = message {
            let lead = LABEL_LEADING * p.s.max(1);
            let line = Rect::new(
                r.x,
                r.y + (r.height - px as i32) / 2,
                r.width,
                px as i32 + lead,
            );
            let shown = text.ellipsize(message, r.width, false, px);
            let ink = match p.cs.window_text.contrast(PAPER) >= 3.0 {
                true => p.cs.window_text,
                false => PAPER_INK,
            };
            c.with_clip(r, |c| {
                text.pinned(shown.lang)
                    .draw(c, line, &shown.text, false, ink, Align::Center, px)
            });
            return;
        }
        let Some((pic, at)) = picture else {
            return;
        };
        let (w, h) = (pic.width as usize, pic.height as usize);
        if w == 0 || h == 0 || at.is_empty() {
            return;
        }
        let (ax, ay) = (at.x, at.y);
        if (at.width as usize, at.height as usize) == (w, h) {
            c.compose_device(at.intersect(&r), |x, y| {
                pic.pixels[(y - ay) as usize * w + (x - ax) as usize]
            });
            return;
        }
        let along = |v: i32, len: i32, n: usize| (v as usize * n / len as usize).min(n - 1);
        c.compose_device(at.intersect(&r), |x, y| {
            pic.pixels[along(y - ay, at.height, h) * w + along(x - ax, at.width, w)]
        });
    });
}

/// Text picked on a page at `r` (device px on `c`, which may be at scale 1 or 2): `boxes`
/// (device px) inverted inside `r`, a pixel under two boxes turned once.
pub fn draw_highlight(c: &mut Canvas, r: Rect, boxes: &[Rect]) {
    c.in_device_px(|c| {
        let area = r.intersect(&c.bounds());
        covered(area, boxes, |run| c.invert_rect(run));
    });
}

/// Find's other hits on a page at `r` (device px on `c`, which may be at scale 1 or 2):
/// `boxes` (device px) tinted with the look's highlight at [`HIT_ALPHA`] inside `r`, a pixel
/// under two boxes tinted once. The current hit is picked text ([`draw_highlight`]).
pub fn draw_hits(c: &mut Canvas, p: &Paint, r: Rect, boxes: &[Rect]) {
    let ink = shape::pack(shape::premul(p.cs.hilight, HIT_ALPHA));
    c.in_device_px(|c| {
        let area = r.intersect(&c.bounds());
        covered(area, boxes, |run| c.compose_device(run, |_, _| ink));
    });
}

/// The union of `boxes` inside `area` as rects that do not overlap, handed to `f`. The rows
/// between two box edges cover the same spans, so each such band is swept once.
fn covered(area: Rect, boxes: &[Rect], mut f: impl FnMut(Rect)) {
    let mut boxes: Vec<Rect> = (boxes.iter())
        .map(|b| b.intersect(&area))
        .filter(|b| !b.is_empty())
        .collect();
    boxes.sort_unstable_by_key(|b| b.y);
    let mut edges: Vec<i32> = boxes.iter().flat_map(|b| [b.y, b.bottom()]).collect();
    edges.sort_unstable();
    edges.dedup();
    let (mut next, mut live) = (0, Vec::new());
    let mut spans: Vec<(i32, i32)> = Vec::new();
    for band in edges.windows(2) {
        let (y, h) = (band[0], band[1] - band[0]);
        live.retain(|b: &Rect| b.bottom() > y);
        while let Some(b) = boxes.get(next).filter(|b| b.y <= y) {
            live.push(*b);
            next += 1;
        }
        spans.clear();
        spans.extend(live.iter().map(|b| (b.x, b.right())));
        spans.sort_unstable();
        let mut run: Option<(i32, i32)> = None;
        for &(a, b) in &spans {
            match &mut run {
                Some((_, end)) if a <= *end => *end = (*end).max(b),
                _ => {
                    if let Some((x0, x1)) = run.replace((a, b)) {
                        f(Rect::new(x0, y, x1 - x0, h));
                    }
                }
            }
        }
        if let Some((x0, x1)) = run {
            f(Rect::new(x0, y, x1 - x0, h));
        }
    }
}

/// The rows a thumbnail's label takes under its picture at font size `px` (device px) and `s`
/// device px per logical px: the `label_h` [`thumbs`] takes.
pub fn label_height(px: u32, s: i32) -> i32 {
    let s = s.max(1);
    LABEL_TOP * s + px as i32 + LABEL_LEADING * s + s
}

/// A thumbnail: [`draw_page`] at `r`, then `label` centred in the label row under it at font
/// size `px` (device px). `selected` marks it with the look's selection: the item box round both
/// under a look that boxes its items, else a highlight frame round the picture and the label on
/// the highlight. `focused` adds the look's focus ring.
#[expect(clippy::too_many_arguments)]
pub fn draw_thumb(
    c: &mut Canvas,
    p: &Paint,
    text: &TextRenderer,
    px: u32,
    r: Rect,
    label: &str,
    selected: bool,
    focused: bool,
    picture: Option<(&Canvas, Rect)>,
) {
    let s = p.s.max(1);
    let cs = p.cs;
    c.in_device_px(|c| {
        let tw = text.measure(label, false, px);
        let lw = tw + 2 * LABEL_SIDE * s;
        let line = Rect::new(
            r.x + (r.width - lw) / 2,
            r.bottom() + LABEL_TOP * s,
            lw,
            px as i32 + LABEL_LEADING * s,
        );
        let pad = SELECTION_PAD * s;
        let around = r.inset(-pad).union(&line.inset(-s));
        let mark = Mark {
            selected,
            lead: focused,
            ring: focused,
            ..Mark::default()
        };
        let boxed = item::draw_item(c, p, around, mark);
        draw_page(c, p, r, picture, None);
        let lit = selected && !boxed;
        if lit {
            let ring = r.inset(-pad);
            for band in [
                Rect::new(ring.x, ring.y, ring.width, pad),
                Rect::new(ring.x, r.bottom(), ring.width, pad),
                Rect::new(ring.x, r.y, pad, r.height),
                Rect::new(r.right(), r.y, pad, r.height),
            ] {
                c.fill_rect(band, cs.hilight);
            }
            c.fill_rect(line, cs.hilight);
        }
        let ink = if lit { cs.hilight_text } else { cs.window_text };
        text.draw(c, line, label, false, ink, Align::Center, px);
        if focused && !boxed {
            draw_focus_ring(c, p, line.inset(-s), ink);
        }
    });
}

/// A document node named `name` under `parent` holding an image node per page in `shown`, each
/// with its logical rect and named by `page_name`. Returns the document node.
pub fn access(
    tree: &mut Tree,
    parent: NodeId,
    bounds: Rect,
    name: &str,
    shown: &[(usize, Rect)],
    page_name: impl Fn(usize) -> String,
) -> NodeId {
    let doc = tree.push(
        parent,
        "pages",
        access::titled(Role::Document, bounds, name),
    );
    for &(i, r) in shown {
        tree.push(doc, i, access::titled(Role::Image, r, &page_name(i)));
    }
    doc
}

#[cfg(test)]
#[path = "pagecolumn_tests.rs"]
mod tests;
