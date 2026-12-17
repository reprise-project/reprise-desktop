//! What the page column asks the renderer for and keeps: the zoom and its limits, the part of a
//! page drawn for a view, and the cache of drawn pictures, bounded in bytes.
//!
//! A page whose picture at the zoom stays under [`WHOLE`] pixels is drawn whole, so scrolling
//! over it asks nothing more. A larger one is drawn in bands: the part in view and half a view
//! round it, its edges snapped to [`SNAP`] px so a small scroll stays inside the last band. The
//! pages in view share three quarters of the cache, so a band past its share loses its margins.

use reprisekit::controls::imageview;
use reprisekit::raster::Canvas;

use crate::proto::{self, MAX_SIDE};

/// Device px per point at 100% and output scale 1: a point is 1/72 inch, the screen 96 dpi.
pub const POINT: f64 = 96.0 / 72.0;
/// The most pixels a page is drawn whole.
pub const WHOLE: u64 = 16 << 20;
/// What a band's edges snap to, px.
pub const SNAP: u32 = 512;
/// The most bytes of pictures kept.
pub const CACHE_BYTES: usize = 256 << 20;
/// The tallest the column may be at a zoom, device px.
const COLUMN_MAX: f64 = (1u64 << 30) as f64;

/// How the zoom follows the window.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Zoom {
    /// The widest page as wide as the view.
    Width,
    /// The tallest page whole in the view.
    Page,
    /// A ratio to 100%.
    Ratio(f64),
}

/// The largest ratio to 100% at `d` device px per logical px: no page past [`MAX_SIDE`] px a
/// side, the column under a billion px, and the image viewer's top step.
pub fn max_ratio(sizes: &[(f32, f32)], column_h: f64, d: f64) -> f64 {
    let px = POINT * d.max(1.0);
    let side = sizes
        .iter()
        .map(|(w, h)| f64::from(w.max(*h)))
        .fold(1.0, f64::max);
    let top = imageview::ZOOMS[imageview::ZOOMS.len() - 1];
    (f64::from(MAX_SIDE) / (side * px))
        .min(COLUMN_MAX / (column_h.max(1.0) * px))
        .min(top)
}

/// `ratio` held between the image viewer's first step and [`max_ratio`].
pub fn held(ratio: f64, max: f64) -> f64 {
    ratio.clamp(imageview::ZOOMS[0], max.max(imageview::ZOOMS[0]))
}

/// The next zoom step in (`up`) or out from `ratio`, held under `max`.
pub fn step(ratio: f64, up: bool, max: f64) -> f64 {
    held(imageview::step(ratio, up), max)
}

/// The rect of a page `size` points at `scale` device px per point to draw while its part
/// `shown` (x, y, width, height in page px) is in a view `view` px, at most `cap` px in area.
pub fn piece(
    size: (f32, f32),
    scale: f64,
    shown: [u32; 4],
    view: (u32, u32),
    cap: u64,
) -> [u32; 4] {
    let cap = cap.min(proto::MAX_AREA);
    let (pw, ph) = proto::page_px(size, scale as f32);
    if u64::from(pw) * u64::from(ph) <= WHOLE.min(cap) {
        return [0, 0, pw, ph];
    }
    let span = |at: u32, len: u32, room: u32, snap: u32, page: u32| {
        let lo = at.saturating_sub(room / 2) / snap * snap;
        let hi = (at + len + room / 2).div_ceil(snap) * snap;
        let hi = hi.min(page).min(lo + MAX_SIDE);
        (lo.min(page.saturating_sub(1)), hi.max(lo + 1).min(page))
    };
    let band = |room: (u32, u32), snap: u32| {
        let (x0, x1) = span(shown[0], shown[2], room.0, snap, pw);
        let (y0, y1) = span(shown[1], shown[3], room.1, snap, ph);
        [x0, y0, x1 - x0, y1 - y0]
    };
    let fits = |r: &[u32; 4]| u64::from(r[2]) * u64::from(r[3]) <= cap;
    // Past the area cap the margins go first, then the snapping, so the band holds the part
    // shown whenever that alone fits.
    let tries = [
        (view, SNAP),
        ((0, view.1), SNAP),
        ((0, 0), SNAP),
        ((0, 0), 1),
    ];
    if let Some(r) = tries
        .into_iter()
        .map(|(room, snap)| band(room, snap))
        .find(fits)
    {
        return r;
    }
    let r = band((0, 0), 1);
    let rows = (cap / u64::from(r[2])).clamp(1, u64::from(MAX_SIDE)) as u32;
    [r[0], r[1], r[2], r[3].min(rows)]
}

/// Whether `outer` holds all of `inner`.
pub fn holds(outer: [u32; 4], inner: [u32; 4]) -> bool {
    let end = |r: [u32; 4]| {
        (
            u64::from(r[0]) + u64::from(r[2]),
            u64::from(r[1]) + u64::from(r[3]),
        )
    };
    let (oe, ie) = (end(outer), end(inner));
    outer[0] <= inner[0] && outer[1] <= inner[1] && oe.0 >= ie.0 && oe.1 >= ie.1
}

/// A scale-1 canvas of `size` px holding the renderer's `pixels`.
pub fn canvas(size: (u32, u32), pixels: Vec<u32>) -> Canvas {
    let mut c = Canvas::new(0, 0);
    (c.width, c.height, c.pixels) = (size.0, size.1, pixels);
    c
}

/// A drawn picture of part of a page.
pub struct Piece {
    pub page: u32,
    pub scale: f32,
    pub rect: [u32; 4],
    pub canvas: Canvas,
    used: u64,
}

impl Piece {
    pub fn new(page: u32, scale: f32, rect: [u32; 4], pixels: Vec<u32>) -> Piece {
        Piece {
            page,
            scale,
            rect,
            canvas: canvas((rect[2], rect[3]), pixels),
            used: 0,
        }
    }

    fn bytes(&self) -> usize {
        self.canvas.pixels.len() * 4
    }

    /// The piece's left, top, right and bottom edges in page px at `scale`.
    pub fn edges_at(&self, scale: f32) -> [i64; 4] {
        let k = f64::from(scale) / f64::from(self.scale);
        let [x, y, w, h] = self.rect.map(f64::from);
        [x, y, x + w, y + h].map(|v| (v * k).round() as i64)
    }
}

/// Drawn pieces, the least recently used dropped once they pass `cap` bytes.
pub struct Cache {
    pieces: Vec<Piece>,
    bytes: usize,
    cap: usize,
    clock: u64,
}

impl Cache {
    pub fn new(cap: usize) -> Cache {
        Cache {
            pieces: Vec::new(),
            bytes: 0,
            cap,
            clock: 0,
        }
    }

    #[cfg(test)]
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    pub fn clear(&mut self) {
        self.pieces.clear();
        self.bytes = 0;
    }

    /// The piece of `page` at `scale` that holds `need`, marked as used.
    pub fn find(&mut self, page: u32, scale: f32, need: [u32; 4]) -> Option<&Piece> {
        self.clock += 1;
        let clock = self.clock;
        let p = self
            .pieces
            .iter_mut()
            .find(|p| p.page == page && p.scale == scale && holds(p.rect, need))?;
        p.used = clock;
        Some(p)
    }

    /// A piece of `page` at another scale to stretch over `need` (page px at `scale`) while the
    /// page draws at `scale`: the one covering most of `need`, then the one nearest in scale.
    pub fn stand_in(&self, page: u32, scale: f32, need: [u32; 4]) -> Option<&Piece> {
        let covered = |p: &Piece| {
            let [x0, y0, x1, y1] = p.edges_at(scale);
            let (nx1, ny1) = (i64::from(need[0] + need[2]), i64::from(need[1] + need[3]));
            let w = x1.min(nx1) - x0.max(i64::from(need[0]));
            let h = y1.min(ny1) - y0.max(i64::from(need[1]));
            w.max(0) * h.max(0)
        };
        let off = |p: &Piece| (p.scale / scale).ln().abs();
        (self.pieces.iter())
            .filter(|p| p.page == page && p.scale != scale)
            .map(|p| (covered(p), p))
            .filter(|(c, _)| *c > 0)
            .max_by(|(ca, a), (cb, b)| ca.cmp(cb).then(off(b).total_cmp(&off(a))))
            .map(|(_, p)| p)
    }

    /// Keeps `p` as the most recently used, then drops the least recently used past the cap;
    /// `p` itself stays even when it alone passes it.
    pub fn insert(&mut self, mut p: Piece) {
        self.clock += 1;
        p.used = self.clock;
        self.bytes += p.bytes();
        self.pieces.push(p);
        while self.bytes > self.cap && self.pieces.len() > 1 {
            let (i, _) = (self.pieces.iter().enumerate())
                .min_by_key(|(_, p)| p.used)
                .expect("pieces");
            let gone = self.pieces.swap_remove(i);
            self.bytes -= gone.bytes();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LETTER: (f32, f32) = (612.0, 792.0);

    #[test]
    fn the_zoom_stops_where_a_page_would_pass_the_pixmap_limit() {
        assert_eq!(
            max_ratio(&[LETTER], 800.0, 1.0),
            32.0,
            "a letter page reaches the top step"
        );
        let poster = (14_400.0, 14_400.0);
        let max = max_ratio(&[LETTER, poster], 15_000.0, 2.0);
        assert!(14_400.0 * max * POINT * 2.0 <= f64::from(MAX_SIDE));
        assert!(14_400.0 * (max + 0.01) * POINT * 2.0 > f64::from(MAX_SIDE));
        assert_eq!(step(max, true, max), max, "no step past it");
        assert_eq!(held(100.0, max), max);
        assert_eq!(held(0.0, max), imageview::ZOOMS[0]);
        let long = max_ratio(&[LETTER], 792.0 * 100_000.0, 1.0);
        assert!(792.0 * 100_000.0 * long * POINT <= COLUMN_MAX + 1.0);
    }

    #[test]
    fn a_page_under_the_whole_limit_is_drawn_whole() {
        assert_eq!(
            piece(LETTER, 2.0, [0, 100, 800, 600], (800, 600), proto::MAX_AREA),
            [0, 0, 1224, 1584]
        );
    }

    #[test]
    fn a_large_page_is_drawn_in_snapped_bands_round_the_view() {
        // 12240 x 15840 px: past the whole limit.
        let r = piece(
            LETTER,
            20.0,
            [1000, 5000, 800, 600],
            (800, 600),
            proto::MAX_AREA,
        );
        assert_eq!(r, [512, 4608, 2048, 1536]);
        assert!(holds(r, [1000, 5000, 800, 600]));
        let near = piece(
            LETTER,
            20.0,
            [1010, 5010, 800, 600],
            (800, 600),
            proto::MAX_AREA,
        );
        assert_eq!(near, r, "a small scroll asks for the same band");
        let end = piece(
            LETTER,
            20.0,
            [11_440, 15_240, 800, 600],
            (800, 600),
            proto::MAX_AREA,
        );
        assert_eq!(end[0] + end[2], 12_240, "held to the page's right edge");
        assert_eq!(end[1] + end[3], 15_840, "and its bottom");
        let huge = piece(
            LETTER,
            80.0,
            [0, 0, 100_000, 100_000],
            (100_000, 100_000),
            proto::MAX_AREA,
        );
        assert!(huge[2] <= MAX_SIDE && huge[3] <= MAX_SIDE);
        assert!(u64::from(huge[2]) * u64::from(huge[3]) <= proto::MAX_AREA);
    }

    #[test]
    fn a_band_for_a_large_view_still_holds_the_part_shown() {
        let shown = [1000, 5000, 7680, 4320];
        let r = piece(LETTER, 20.0, shown, (7680, 4320), proto::MAX_AREA);
        assert!(holds(r, shown), "{r:?}");
        assert!(u64::from(r[2]) * u64::from(r[3]) <= proto::MAX_AREA);
    }

    #[test]
    fn a_capped_band_holds_the_part_shown_within_its_cap() {
        let shown = [1000, 5000, 7680, 2000];
        let cap = 7680 * 3000;
        let r = piece(LETTER, 20.0, shown, (7680, 4320), cap);
        assert!(holds(r, shown), "{r:?}");
        assert!(u64::from(r[2]) * u64::from(r[3]) <= cap, "{r:?}");
        let whole = piece(LETTER, 2.0, [0, 0, 1224, 100], (1224, 100), 1224 * 400);
        assert_eq!(
            whole,
            [0, 0, 1224, 100],
            "a page past its cap is not drawn whole"
        );
    }

    #[test]
    fn a_stand_in_covers_most_of_the_need_then_is_nearest_in_scale() {
        let mut c = Cache::new(CACHE_BYTES);
        c.insert(Piece::new(0, 0.1, [0, 0, 10, 10], vec![0; 100]));
        c.insert(Piece::new(0, 1.0, [0, 0, 100, 60], vec![0; 6000]));
        c.insert(Piece::new(0, 4.0, [400, 400, 10, 10], vec![0; 100]));
        c.insert(Piece::new(1, 1.5, [0, 0, 150, 150], vec![0; 22_500]));
        let pick = |c: &Cache, need| c.stand_in(0, 1.5, need).map(|p| p.scale);
        assert_eq!(
            pick(&c, [0, 0, 150, 90]),
            Some(1.0),
            "both cover the top: the nearer scale"
        );
        assert_eq!(
            pick(&c, [0, 140, 150, 10]),
            Some(0.1),
            "only the thumbnail reaches the bottom"
        );
        assert_eq!(c.stand_in(0, 1.0, [0, 0, 1, 1]).map(|p| p.scale), Some(0.1));
        assert!(c.stand_in(2, 1.5, [0, 0, 1, 1]).is_none(), "another page");
        let p = c.stand_in(0, 1.5, [0, 0, 150, 90]).unwrap();
        assert_eq!(p.edges_at(1.5), [0, 0, 150, 90]);
    }

    #[test]
    fn the_cache_drops_the_least_recently_used_past_its_cap() {
        let piece = |page: u32| Piece::new(page, 1.0, [0, 0, 10, 10], vec![0; 100]);
        let mut c = Cache::new(1000);
        c.insert(piece(0));
        c.insert(piece(1));
        assert!(c.find(0, 1.0, [0, 0, 10, 10]).is_some());
        c.insert(piece(2));
        assert_eq!(c.bytes(), 800);
        assert!(
            c.find(1, 1.0, [0, 0, 1, 1]).is_none(),
            "page 1 was used least"
        );
        assert!(c.find(0, 1.0, [0, 0, 1, 1]).is_some());
        assert!(c.find(0, 2.0, [0, 0, 1, 1]).is_none(), "another scale");
        assert!(c.find(0, 1.0, [5, 5, 6, 6]).is_none(), "past the piece");
        c.insert(Piece::new(9, 1.0, [0, 0, 100, 100], vec![0; 10_000]));
        assert_eq!(c.bytes(), 40_000, "a piece past the cap alone stays");
        c.clear();
        assert_eq!(c.bytes(), 0);
    }
}
