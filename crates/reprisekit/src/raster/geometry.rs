#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Rect { x, y, width, height }
    }
    /// Saturates, so a client's rect near `i32::MAX` clips to nothing.
    pub fn right(&self) -> i32 {
        self.x.saturating_add(self.width)
    }
    pub fn bottom(&self) -> i32 {
        self.y.saturating_add(self.height)
    }
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && y >= self.y && x < self.right() && y < self.bottom()
    }
    pub fn inset(&self, n: i32) -> Rect {
        Rect::new(self.x + n, self.y + n, (self.width - 2 * n).max(0), (self.height - 2 * n).max(0))
    }
    /// Grown by `m` on each side.
    pub fn outset(&self, m: Insets) -> Rect {
        let (w, h) = (self.width + m.left + m.right, self.height + m.top + m.bottom);
        Rect::new(self.x - m.left, self.y - m.top, w, h)
    }
    pub fn intersects(self, o: Rect) -> bool {
        self.x < o.right() && o.x < self.right() && self.y < o.bottom() && o.y < self.bottom()
    }
    pub fn intersect(&self, o: &Rect) -> Rect {
        let x0 = self.x.max(o.x);
        let y0 = self.y.max(o.y);
        let x1 = self.right().min(o.right());
        let y1 = self.bottom().min(o.bottom());
        Rect::new(x0, y0, x1.saturating_sub(x0).max(0), y1.saturating_sub(y0).max(0))
    }
    pub fn union(&self, o: &Rect) -> Rect {
        let x = self.x.min(o.x);
        let y = self.y.min(o.y);
        Rect::new(
            x,
            y,
            self.right().max(o.right()).saturating_sub(x),
            self.bottom().max(o.bottom()).saturating_sub(y),
        )
    }

    /// [`Rect::union`] where either may be empty.
    pub fn join(&self, o: &Rect) -> Rect {
        match (self.is_empty(), o.is_empty()) {
            (true, _) => *o,
            (_, true) => *self,
            _ => self.union(o),
        }
    }

    /// The parts outside `hole`, not overlapping: above and below it at full width, then left and
    /// right.
    pub fn around(&self, hole: &Rect) -> [Rect; 4] {
        let h = self.intersect(hole);
        if h.is_empty() {
            return [*self, Rect::default(), Rect::default(), Rect::default()];
        }
        [
            Rect::new(self.x, self.y, self.width, h.y - self.y),
            Rect::new(self.x, h.bottom(), self.width, self.bottom() - h.bottom()),
            Rect::new(self.x, h.y, h.x - self.x, h.height),
            Rect::new(h.right(), h.y, self.right() - h.right(), h.height),
        ]
    }

    /// Moved by the least that puts it inside `area`; longer than `area`, it starts at `area`'s
    /// left or top.
    pub fn kept_in(&self, area: Rect) -> Rect {
        let (x, y) = keep_inside((self.x, self.y), (self.width, self.height), area);
        Rect::new(x, y, self.width, self.height)
    }

    pub fn is_empty(&self) -> bool {
        self.width <= 0 || self.height <= 0
    }
    /// `n <= 0` counts as 1.
    pub fn scaled(&self, n: i32) -> Rect {
        Rect::new(self.x * n, self.y * n, self.width * n, self.height * n)
    }

    /// Origin and size each rounded, as the compositor places a subsurface at a fractional scale.
    pub fn scaled_by(&self, f: f64) -> Rect {
        let at = |v: i32| (v as f64 * f).round() as i32;
        Rect::new(at(self.x), at(self.y), at(self.width), at(self.height))
    }

    /// The least logical rect that holds all of `self`, device px at `d` a logical px.
    pub fn logical_at(&self, d: f64) -> Rect {
        let from = |v: i32| (f64::from(v) / d).floor() as i32;
        let to = |v: i32| (f64::from(v) / d).ceil() as i32;
        let (x, y) = (from(self.x), from(self.y));
        Rect::new(x, y, to(self.right()) - x, to(self.bottom()) - y)
    }
}

/// A picture whose `area` shows moved by (`dx`, `dy`), logical px. The px that came from outside
/// `area` are to be drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scrolled {
    pub area: Rect,
    pub dx: i32,
    pub dy: i32,
}

impl Scrolled {
    /// Where the px of `r` went; empty when none stayed in `area`.
    pub fn carry(&self, r: Rect) -> Rect {
        let r = r.intersect(&self.area);
        let to = Rect::new(r.x + self.dx, r.y + self.dy, r.width, r.height);
        to.intersect(&self.area)
    }

    /// What to draw after a move along one axis: the px that came in, and the `cells` that are or
    /// were cut, with ink up to `slack` px past them. `None` when less than a third stays.
    pub fn renewed(&self, cells: impl Iterator<Item = Rect>, slack: i32) -> Option<[Rect; 2]> {
        let (area, across) = (self.area, self.dx != 0);
        let along = |r: Rect| match across {
            true => (r.x, r.right()),
            false => (r.y, r.bottom()),
        };
        let part = |from: i32, to: i32| match across {
            true => Rect::new(from, area.y, to - from, area.height),
            false => Rect::new(area.x, from, area.width, to - from),
        };
        let (start, end) = along(area);
        let by = self.dx + self.dy;
        let (first, last) = (start + by.max(0), end + by.min(0));
        let (mut low, mut high) = (first, last);
        for (from, to) in cells.map(along) {
            if from < first {
                low = low.max(to + slack);
            }
            if to > last {
                high = high.min(from - slack);
            }
        }
        ((high - low) * 3 >= end - start).then(|| [part(start, low), part(high, end)])
    }

    /// This move with `next` after it; `None` when that one moves another area.
    pub fn then(&self, next: Scrolled) -> Option<Scrolled> {
        (self.area == next.area).then_some(Scrolled {
            dx: self.dx + next.dx,
            dy: self.dy + next.dy,
            ..next
        })
    }
}

/// A nine-grid's fixed border: corners keep their size, edges stretch along one axis, the centre
/// along both.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Insets {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Insets {
    pub const ZERO: Insets = Insets::new(0, 0, 0, 0);

    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Insets {
        Insets { left, top, right, bottom }
    }

    pub fn scaled(&self, n: i32) -> Insets {
        Insets::new(self.left * n, self.top * n, self.right * n, self.bottom * n)
    }
}

/// The top-left of a `size` box at `origin` moved as [`Rect::kept_in`] moves a rect.
pub fn keep_inside(origin: (i32, i32), size: (i32, i32), area: Rect) -> (i32, i32) {
    let x = origin.0.min(area.right() - size.0).max(area.x);
    let y = origin.1.min(area.bottom() - size.1).max(area.y);
    (x, y)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Fill {
    #[default]
    Stretch,
    Tile,
    /// Stretched, each target px taking the source px under its centre, so a sharp edge lands where
    /// it scales to.
    StretchCentred,
}

/// One axis's margins, shrunk in proportion when `len` is too short for both.
fn fit_margins(a: i32, b: i32, len: i32) -> (i32, i32) {
    if a + b <= len || a + b == 0 {
        return (a, b);
    }
    let a2 = a * len / (a + b);
    (a2, len - a2)
}

/// The source coordinate for target offset `d` on one axis. `src0`, `src_len`, `a`, `b` and the
/// result are in an atlas magnified `k` times; for a `len` that is a multiple of `k` this is the
/// scale-1 grid with every px repeated.
#[allow(clippy::too_many_arguments)]
pub(super) fn nine_axis(
    d: i32,
    len: i32,
    src0: i32,
    src_len: i32,
    a: i32,
    b: i32,
    fill: Fill,
    k: i32,
) -> (i32, bool) {
    let a = a.clamp(0, src_len);
    let b = b.clamp(0, src_len - a);
    if k > 1 && a + b > len {
        let l1 = (len + k - 1) / k;
        let (s, mid) =
            nine_axis((d / k).min(l1 - 1), l1, src0 / k, src_len / k, a / k, b / k, fill, 1);
        return (s * k, mid);
    }
    let (ta, tb) = fit_margins(a, b, len);
    if d < ta {
        (src0 + d * a / ta.max(1), false)
    } else if d >= len - tb {
        let off = d - (len - tb);
        (src0 + src_len - b + off * b / tb.max(1), false)
    } else {
        let (mid_src, mid_len) = (src_len - a - b, len - ta - tb);
        if mid_src <= 0 {
            return (src0 + a.min(src_len - 1), true);
        }
        let off = d - ta;
        let s = if mid_src == mid_len {
            off
        } else {
            let (q, ml) = (off / k, ((mid_len + k - 1) / k).max(1));
            match fill {
                Fill::Stretch => k * (q * mid_src / (k * ml)),
                Fill::Tile => off % mid_src,
                Fill::StretchCentred => k * ((2 * q + 1) * mid_src / (2 * k * ml)),
            }
        };
        (src0 + a + s, true)
    }
}

/// The atlas px that a nine-grid of `from` drawn into `to` shows at (`x`, `y`), None outside `to`
/// or in a skipped centre. `from` and `m` are in the atlas magnified `k` times, the result in its
/// own px.
#[allow(clippy::too_many_arguments)]
pub fn nine_source(
    from: Rect,
    to: Rect,
    m: Insets,
    fill: Fill,
    border_only: bool,
    k: i32,
    x: i32,
    y: i32,
) -> Option<(i32, i32)> {
    if !to.contains(x, y) {
        return None;
    }
    let (sx, mid_x) = nine_axis(x - to.x, to.width, from.x, from.width, m.left, m.right, fill, k);
    let (sy, mid_y) = nine_axis(y - to.y, to.height, from.y, from.height, m.top, m.bottom, fill, k);
    if border_only && mid_x && mid_y {
        return None;
    }
    Some((sx.div_euclid(k), sy.div_euclid(k)))
}

/// Fitted inside `max` keeping the aspect; one that fits stays as it is.
pub fn fit_size(w: u32, h: u32, max: (u32, u32)) -> (u32, u32) {
    if w == 0 || h == 0 || (w <= max.0 && h <= max.1) {
        return (w, h);
    }
    grown_size(w, h, max)
}

/// [`fit_size`] that also grows a smaller one.
pub fn grown_size(w: u32, h: u32, (mw, mh): (u32, u32)) -> (u32, u32) {
    let scale = (mw as f64 / w as f64).min(mh as f64 / h as f64);
    (((w as f64 * scale).round() as u32).max(1), ((h as f64 * scale).round() as u32).max(1))
}

/// By its edges, in fractional px.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RectF {
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
}

impl From<Rect> for RectF {
    fn from(r: Rect) -> RectF {
        RectF {
            left: r.x.into(),
            top: r.y.into(),
            right: r.right().into(),
            bottom: r.bottom().into(),
        }
    }
}
