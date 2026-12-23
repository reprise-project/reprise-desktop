//! Crop frame: the part of a picture a crop keeps, as a dashed line with eight handles while the
//! rest of the picture dims. The frame starts on the whole picture. A drag on a handle or an edge
//! moves the sides it is on, a drag inside a smaller frame moves it, and any other drag on the
//! picture draws a new one. The arrows move the frame [`KEY_STEP`] screen px a press, with Shift
//! they move its right and bottom edges, and with Ctrl either goes one picture px. The frame is in
//! picture px as the picture faces on screen; the layout is in device px.
//!
//! A frame of a fixed [`Aspect`] keeps it through all of these, to the nearest picture px. It lies
//! or stands as it is drawn: a new frame and a corner's drag turn to the side the pointer went
//! farther, an edge and the keys leave it, and a picked shape takes the way of the frame there.

use crate::access::{self, Tree, accesskit};
use crate::pointer::Shape;
use crate::raster::{Canvas, Rect};
use crate::textedit::keysym;
use crate::theme::Color;
use accesskit::{NodeId, Role};

/// A handle's side, logical px.
pub const HANDLE: i32 = 7;
/// How far from an edge a press still takes it, logical px.
const SLOP: i32 = 4;
/// How far the pointer goes before a press on the picture draws a new frame, logical px.
const DRAG: i32 = 4;
/// Screen px an arrow key moves the frame or its edges by.
pub const KEY_STEP: i32 = 10;
/// The dashed line's dashes, logical px.
const DASH: i32 = 4;

/// Over what the crop leaves out, premultiplied ARGB.
const DIM: u32 = 0x8000_0000;
const BLACK: Color = Color::rgb(0, 0, 0);
const WHITE: Color = Color::rgb(0xFF, 0xFF, 0xFF);

/// What a press takes hold of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// The sides a handle or edge moves: -1 the left or top one, 1 the right or bottom one, 0
    /// neither.
    Side(i8, i8),
    Inside,
    /// The picture outside the frame, or anywhere on it while the frame holds all of it.
    Picture,
}

/// The handles, corners first: where two overlap on a small frame the first takes the press.
const HANDLES: [(i8, i8); 8] = [
    (1, 1),
    (-1, -1),
    (1, -1),
    (-1, 1),
    (1, 0),
    (0, 1),
    (-1, 0),
    (0, -1),
];

impl Part {
    /// The pointer over the part and through its drag.
    pub fn shape(self) -> Shape {
        match self {
            Part::Side(0, _) => Shape::NsResize,
            Part::Side(_, 0) => Shape::EwResize,
            Part::Side(x, y) if x == y => Shape::NwseResize,
            Part::Side(..) => Shape::NeswResize,
            Part::Inside => Shape::Move,
            Part::Picture => Shape::Crosshair,
        }
    }
}

/// The shapes a frame can keep.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Aspect {
    #[default]
    Free,
    Square,
    ThreeTwo,
    FourThree,
    FourFive,
    SixteenNine,
}

impl Aspect {
    /// A frame's width over its height, lying or `upright`; None for one of any shape.
    fn ratio(self, upright: bool) -> Option<f64> {
        let lying = match self {
            Aspect::Free => return None,
            Aspect::Square => 1.0,
            Aspect::ThreeTwo => 3.0 / 2.0,
            Aspect::FourThree => 4.0 / 3.0,
            Aspect::FourFive => 5.0 / 4.0,
            Aspect::SixteenNine => 16.0 / 9.0,
        };
        Some(if upright { 1.0 / lying } else { lying })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Drag {
    part: Part,
    /// The pointer at the press, picture px.
    start: (f64, f64),
    from: Rect,
    /// The pointer went past [`DRAG`], so a [`Part::Picture`] press draws.
    drawing: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CropFrame {
    size: (i32, i32),
    rect: Rect,
    aspect: Aspect,
    /// The frame as last drawn, which each shape picked is fitted into, so going through them does
    /// not shrink it.
    drawn: Rect,
    drag: Option<Drag>,
}

/// Where the frame shows, device px of the host's box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    /// The part of the box the picture shows in.
    pub view: Rect,
    /// The whole picture.
    pub picture: Rect,
    pub frame: Rect,
    /// Device px per picture px.
    scale: f64,
    /// Device px per logical px.
    d: f64,
}

impl CropFrame {
    /// The whole of a `size` picture.
    pub fn new((w, h): (u32, u32)) -> CropFrame {
        let size = (w.max(1) as i32, h.max(1) as i32);
        let whole = Rect::new(0, 0, size.0, size.1);
        CropFrame {
            size,
            rect: whole,
            aspect: Aspect::Free,
            drawn: whole,
            drag: None,
        }
    }

    /// Keeps the frame in `aspect` from here on; the frame there takes it around its middle, and
    /// stays for [`Aspect::Free`]. True when the frame changed.
    pub fn keep(&mut self, aspect: Aspect) -> bool {
        self.aspect = aspect;
        let r = self.drawn;
        let Some(k) = aspect.ratio(r.height > r.width) else {
            return false;
        };
        let (w, h) = sized(f64::from(r.width), k, (r.width, r.height));
        let to = Rect::new(r.x + (r.width - w) / 2, r.y + (r.height - h) / 2, w, h);
        std::mem::replace(&mut self.rect, to) != to
    }

    /// The width over the height this frame keeps, if any, lying or standing as it does now.
    fn ratio(&self) -> Option<f64> {
        (self.aspect).ratio(self.rect.height > self.rect.width)
    }

    /// Takes the frame to `to`; true when that changed it.
    fn set(&mut self, to: Rect) -> bool {
        let changed = std::mem::replace(&mut self.rect, to) != to;
        if changed {
            self.drawn = to;
        }
        changed
    }

    /// The frame in picture px, never empty.
    pub fn rect(&self) -> Rect {
        self.rect
    }

    /// The frame holds the whole picture, so a crop would leave nothing out.
    pub fn whole(&self) -> bool {
        (self.rect.width, self.rect.height) == self.size
    }

    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// The part under device px `at`; None off the picture.
    pub fn hit(&self, lay: &Layout, at: (i32, i32)) -> Option<Part> {
        if !lay.view.contains(at.0, at.1) {
            return None;
        }
        let slop = lay.px(SLOP);
        let f = lay.frame;
        let near = |v: i32, edge: i32| (v - edge).abs() <= slop;
        let side = |v: i32, lo: i32, hi: i32, s: i8| match s {
            0 => (lo - slop..=hi + slop).contains(&v),
            1 => near(v, hi),
            _ => near(v, lo),
        };
        let held = HANDLES
            .into_iter()
            .find(|&(x, y)| side(at.0, f.x, f.right(), x) && side(at.1, f.y, f.bottom(), y));
        if let Some((x, y)) = held {
            return Some(Part::Side(x, y));
        }
        if f.contains(at.0, at.1) && !self.whole() {
            return Some(Part::Inside);
        }
        (lay.picture.contains(at.0, at.1)).then_some(Part::Picture)
    }

    /// The pointer's shape over device px `at`, or through a drag.
    pub fn shape(&self, lay: &Layout, at: (i32, i32)) -> Shape {
        let part = self.drag.map(|d| d.part).or_else(|| self.hit(lay, at));
        part.map_or(Shape::Default, Part::shape)
    }

    /// A left press at device px `at`; true when it took hold of something.
    pub fn press(&mut self, lay: &Layout, at: (i32, i32)) -> bool {
        self.drag = self.hit(lay, at).map(|part| Drag {
            part,
            start: lay.picture_of(at),
            from: self.rect,
            drawing: false,
        });
        self.drag.is_some()
    }

    /// The pointer at device px `at` during a drag; true when the frame changed.
    pub fn motion(&mut self, lay: &Layout, at: (i32, i32)) -> bool {
        let Some(d) = &mut self.drag else {
            return false;
        };
        let now = lay.picture_of(at);
        let (dx, dy) = (now.0 - d.start.0, now.1 - d.start.1);
        let far = f64::from(DRAG) * lay.d / lay.scale;
        d.drawing |= dx.abs() >= far || dy.abs() >= far;
        let (w, h) = self.size;
        let (d, f) = (*d, d.from);
        let to = match d.part {
            Part::Side(x, y) if self.aspect != Aspect::Free => self.reshaped(f, (x, y), (dx, dy)),
            Part::Side(x, y) => {
                let (left, right) = moved((f.x, f.right()), x, dx, w);
                let (top, bottom) = moved((f.y, f.bottom()), y, dy, h);
                Rect::new(left, top, right - left, bottom - top)
            }
            Part::Inside => Rect::new(
                (f.x + dx.round() as i32).clamp(0, w - f.width),
                (f.y + dy.round() as i32).clamp(0, h - f.height),
                f.width,
                f.height,
            ),
            Part::Picture if d.drawing => {
                let (left, right) = span(d.start.0, now.0, w);
                let (top, bottom) = span(d.start.1, now.1, h);
                let to = Rect::new(left, top, right - left, bottom - top);
                match self.aspect.ratio(to.height > to.width) {
                    Some(k) => {
                        let side = |back: bool| if back { -1 } else { 1 };
                        let way = (side(now.0 < d.start.0), side(now.1 < d.start.1));
                        let w = f64::from(to.width).max(f64::from(to.height) * k);
                        self.anchored(to, way, w, k)
                    }
                    None => to,
                }
            }
            Part::Picture => f,
        };
        self.set(to)
    }

    /// `f` in its shape with its sides `(x, y)` ([`Part::Side`]) moved by `(dx, dy)`. A corner
    /// halves what one way asks more than the other; an edge takes the sides across along.
    fn reshaped(&self, f: Rect, (x, y): (i8, i8), (dx, dy): (f64, f64)) -> Rect {
        let w = f64::from(f.width) + f64::from(x) * dx;
        let h = f64::from(f.height) + f64::from(y) * dy;
        let upright = match (x, y) {
            (0, _) | (_, 0) => f.height > f.width,
            _ => h > w,
        };
        let k = self.aspect.ratio(upright).unwrap_or(1.0);
        let w = match (x, y) {
            (_, 0) => w,
            (0, _) => h * k,
            _ => (w + h * k) / 2.0,
        };
        self.anchored(f, (x, y), w, k)
    }

    /// A frame about `w` wide and `k` times as wide as high, growing from `f` toward `(x, y)` with
    /// the sides opposite held; 0 grows both ways from the middle, as far as the picture goes.
    fn anchored(&self, f: Rect, (x, y): (i8, i8), w: f64, k: f64) -> Rect {
        let room = |side: i8, lo: i32, hi: i32, len: i32| match side {
            0 => len,
            1 => len - lo,
            _ => hi,
        };
        let (pw, ph) = self.size;
        let max = (room(x, f.x, f.right(), pw), room(y, f.y, f.bottom(), ph));
        let (w, h) = sized(w, k, max);
        let at = |side: i8, lo: i32, hi: i32, n: i32, len: i32| match side {
            0 => ((lo + hi - n) / 2).clamp(0, len - n),
            1 => lo,
            _ => hi - n,
        };
        Rect::new(
            at(x, f.x, f.right(), w, pw),
            at(y, f.y, f.bottom(), h, ph),
            w,
            h,
        )
    }

    /// The left button's release; true when a drag ended.
    pub fn release(&mut self) -> bool {
        self.drag.take().is_some()
    }

    /// An arrow key with `shift` and `ctrl` held; None for a key the frame does not take.
    pub fn key(&mut self, sym: u32, (shift, ctrl): (bool, bool), lay: &Layout) -> Option<bool> {
        let (dx, dy) = match sym {
            keysym::LEFT | keysym::KP_LEFT => (-1, 0),
            keysym::RIGHT | keysym::KP_RIGHT => (1, 0),
            keysym::UP | keysym::KP_UP => (0, -1),
            keysym::DOWN | keysym::KP_DOWN => (0, 1),
            _ => return None,
        };
        if self.drag.is_some() {
            return Some(false);
        }
        let step = match ctrl {
            true => 1,
            false => ((f64::from(KEY_STEP) * lay.d / lay.scale).round() as i32).max(1),
        };
        let (dx, dy) = (dx * step, dy * step);
        let ((w, h), f) = (self.size, self.rect);
        let to = match (shift, self.ratio()) {
            (true, Some(k)) => {
                let to = match dx {
                    0 => f64::from(f.height + dy) * k,
                    dx => f64::from(f.width + dx),
                };
                self.anchored(f, (1, 1), to, k)
            }
            (true, None) => Rect::new(
                f.x,
                f.y,
                (f.width + dx).clamp(1, w - f.x),
                (f.height + dy).clamp(1, h - f.y),
            ),
            (false, _) => Rect::new(
                (f.x + dx).clamp(0, w - f.width),
                (f.y + dy).clamp(0, h - f.height),
                f.width,
                f.height,
            ),
        };
        Some(self.set(to))
    }
}

/// The frame about `w` wide and `k` times as wide as high that `max` holds, never empty.
fn sized(w: f64, k: f64, max: (i32, i32)) -> (i32, i32) {
    let (mw, mh) = (f64::from(max.0), f64::from(max.1));
    let w = w.max(k).max(1.0).min(mw).min(mh * k);
    let px = |v: f64, max: i32| (v.round() as i32).clamp(1, max);
    (px(w, max.0), px(w / k, max.1))
}

/// The edges `(lo, hi)` with the one `side` names moved `by`, inside `0..=len` and 1 px apart.
fn moved((lo, hi): (i32, i32), side: i8, by: f64, len: i32) -> (i32, i32) {
    let by = by.round() as i32;
    match side {
        0 => (lo, hi),
        1 => (lo, (hi + by).clamp(lo + 1, len)),
        _ => ((lo + by).clamp(0, hi - 1), hi),
    }
}

/// The picture px between `a` and `b`, those under both included, inside `0..len`.
fn span(a: f64, b: f64, len: i32) -> (i32, i32) {
    let px = |v: f64| (v.floor() as i32).clamp(0, len - 1);
    (px(a.min(b)), px(a.max(b)) + 1)
}

impl Layout {
    /// A logical length in device px, at least 1.
    fn px(&self, n: i32) -> i32 {
        ((f64::from(n) * self.d).round() as i32).max(1)
    }

    /// Device px `at` in picture px.
    fn picture_of(&self, at: (i32, i32)) -> (f64, f64) {
        (
            f64::from(at.0 - self.picture.x) / self.scale,
            f64::from(at.1 - self.picture.y) / self.scale,
        )
    }

    /// The handles, each centred on its corner or its edge's middle and held inside the view while
    /// that point shows.
    fn handles(&self) -> impl Iterator<Item = Rect> + use<> {
        let side = self.px(HANDLE);
        let (f, v) = (self.frame, self.view);
        let at = |s: i8, lo: i32, hi: i32| match s {
            0 => (lo + hi) / 2,
            1 => hi,
            _ => lo,
        };
        let held = move |mid: i32, lo: i32, hi: i32| {
            let start = mid - side / 2;
            match (lo..=hi).contains(&mid) {
                true => start.min(hi - side).max(lo),
                false => start,
            }
        };
        HANDLES.into_iter().map(move |(x, y)| {
            let (mx, my) = (at(x, f.x, f.right()), at(y, f.y, f.bottom()));
            Rect::new(
                held(mx, v.x, v.right()),
                held(my, v.y, v.bottom()),
                side,
                side,
            )
        })
    }
}

/// Lays `m` out over a picture shown at device px `origin`, `scale` device px a picture px, in
/// the device box `view` of `d` device px a logical px.
pub fn layout(m: &CropFrame, view: Rect, origin: (i32, i32), scale: f64, d: f64) -> Layout {
    let at = |r: Rect| {
        let px = |v: i32, o: i32| o + (f64::from(v) * scale).round() as i32;
        let (x, y) = (px(r.x, origin.0), px(r.y, origin.1));
        let (right, bottom) = (px(r.right(), origin.0), px(r.bottom(), origin.1));
        Rect::new(x, y, (right - x).max(1), (bottom - y).max(1))
    };
    Layout {
        view,
        picture: at(Rect::new(0, 0, m.size.0, m.size.1)),
        frame: at(m.rect),
        scale,
        d,
    }
}

/// The dimmed rest of the picture, the frame and its handles over the picture drawn on `c`, whose
/// (0, 0) is device px `origin` of the layout and which counts in device px.
pub fn draw(c: &mut Canvas, lay: &Layout, origin: (i32, i32)) {
    let at = |r: Rect| Rect::new(r.x - origin.0, r.y - origin.1, r.width, r.height);
    c.with_clip(at(lay.view), |c| {
        let (pic, f) = (at(lay.picture).intersect(&at(lay.view)), at(lay.frame));
        c.compose_device(pic, |x, y| if f.contains(x, y) { 0 } else { DIM });
        let k = lay.px(1);
        dashed(c, f, k, lay.px(DASH));
        for h in lay.handles() {
            c.fill_rect(at(h), BLACK);
            c.fill_rect(at(h).inset(k), WHITE);
        }
    });
}

/// A line `k` px wide just inside `r`, black and white by turns every `dash` px.
fn dashed(c: &mut Canvas, r: Rect, k: i32, dash: i32) {
    let shows = c.bounds();
    let mut line = |along: std::ops::Range<i32>, rect: &dyn Fn(i32, i32) -> Rect| {
        for (i, from) in along.clone().step_by(dash as usize).enumerate() {
            let q = rect(from, dash.min(along.end - from));
            if q.intersects(shows) {
                c.fill_rect(q, [BLACK, WHITE][i % 2]);
            }
        }
    };
    line(r.x..r.right(), &|x, w| Rect::new(x, r.y, w, k));
    line(r.x..r.right(), &|x, w| Rect::new(x, r.bottom() - k, w, k));
    line(r.y..r.bottom(), &|y, h| Rect::new(r.x, y, k, h));
    line(r.y..r.bottom(), &|y, h| Rect::new(r.right() - k, y, k, h));
}

/// The frame as a node named for its size and place, on `rect` of the window.
pub fn access(m: &CropFrame, rect: Rect, tree: &mut Tree, parent: NodeId) -> NodeId {
    let r = m.rect;
    let name = tr!(
        "crop-frame",
        width = r.width.to_string(),
        height = r.height.to_string(),
        x = r.x.to_string(),
        y = r.y.to_string()
    );
    tree.push(parent, "crop", access::titled(Role::Group, rect, &name))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 200 x 100 picture at half size in a 120 x 70 box.
    fn laid(m: &CropFrame) -> Layout {
        layout(m, Rect::new(0, 0, 120, 70), (10, 10), 0.5, 1.0)
    }

    fn drag(m: &mut CropFrame, from: (i32, i32), to: (i32, i32)) {
        let lay = laid(m);
        assert!(m.press(&lay, from), "{from:?} takes the press");
        m.motion(&lay, to);
        assert!(m.release());
    }

    #[test]
    fn a_drag_on_the_whole_picture_draws_a_frame_and_a_click_leaves_it() {
        let mut m = CropFrame::new((200, 100));
        assert!(m.whole());
        drag(&mut m, (60, 35), (62, 36));
        assert!(m.whole(), "a click with a shake draws nothing");
        drag(&mut m, (30, 20), (60, 40));
        assert_eq!(m.rect(), Rect::new(40, 20, 61, 41));
        drag(&mut m, (100, 50), (-50, 500));
        assert_eq!(
            m.rect(),
            Rect::new(0, 80, 181, 20),
            "drawn from outside the frame, held to the picture"
        );
    }

    #[test]
    fn handles_and_edges_move_their_sides_and_inside_moves_the_frame() {
        let start = Rect::new(40, 20, 80, 40);
        let framed = |from, to| {
            let mut m = CropFrame::new((200, 100));
            m.rect = start;
            drag(&mut m, from, to);
            m.rect()
        };
        assert_eq!(framed((30, 20), (35, 25)), Rect::new(50, 30, 70, 30));
        assert_eq!(framed((70, 40), (75, 45)), Rect::new(40, 20, 90, 50));
        assert_eq!(framed((70, 20), (75, 25)), Rect::new(40, 30, 90, 30));
        assert_eq!(framed((30, 40), (35, 45)), Rect::new(50, 20, 70, 50));
        assert_eq!(
            framed((30, 27), (200, 60)),
            Rect::new(119, 20, 1, 40),
            "the left edge away from its handle stops a pixel from the right one"
        );
        assert_eq!(framed((40, 40), (45, 90)), Rect::new(40, 20, 80, 80));
        assert_eq!(framed((50, 30), (55, 32)), Rect::new(50, 24, 80, 40));
        assert_eq!(
            framed((50, 30), (500, -500)),
            Rect::new(120, 0, 80, 40),
            "held inside the picture whole"
        );
    }

    #[test]
    fn the_arrows_move_the_frame_and_shift_moves_its_right_and_bottom_edges() {
        let mut m = CropFrame::new((200, 100));
        let lay = laid(&m);
        let (none, shift, ctrl) = ((false, false), (true, false), (false, true));
        assert_eq!(m.key(keysym::RIGHT, none, &lay), Some(false));
        m.key(keysym::LEFT, shift, &lay);
        m.key(keysym::UP, (true, true), &lay);
        assert_eq!(m.rect(), Rect::new(0, 0, 180, 99), "10 screen px, or 1 px");
        m.key(keysym::RIGHT, ctrl, &lay);
        m.key(keysym::DOWN, none, &lay);
        assert_eq!(m.rect(), Rect::new(1, 1, 180, 99), "held to the picture");
        assert_eq!(m.key(keysym::RETURN, none, &lay), None);
    }

    #[test]
    fn a_picked_shape_is_fitted_into_the_frame_drawn_lying_or_standing_as_that_is() {
        let mut m = CropFrame::new((200, 100));
        assert!(m.keep(Aspect::Square));
        assert_eq!(m.rect(), Rect::new(50, 0, 100, 100));
        assert!(m.keep(Aspect::ThreeTwo));
        assert_eq!(m.rect(), Rect::new(25, 0, 150, 100), "the largest again");
        assert!(!m.keep(Aspect::Free));
        assert_eq!(m.rect(), Rect::new(25, 0, 150, 100), "free leaves it");
        drag(&mut m, (12, 12), (48, 58));
        let (w, h) = (m.rect().width, m.rect().height);
        assert!(h > w, "drawn from outside the frame");
        m.keep(Aspect::FourFive);
        let r = m.rect();
        assert_eq!(
            (r.width, r.height),
            (w, (f64::from(w) * 1.25).round() as i32)
        );
    }

    #[test]
    fn a_new_frame_and_a_corner_keep_the_shape_and_turn_the_way_they_are_drawn() {
        let mut m = CropFrame::new((200, 100));
        m.keep(Aspect::ThreeTwo);
        m.rect = Rect::new(0, 0, 200, 100);
        drag(&mut m, (30, 20), (60, 30));
        assert_eq!(m.rect(), Rect::new(40, 20, 61, 41), "as wide as drawn");
        drag(&mut m, (90, 50), (80, 20));
        assert_eq!(m.rect(), Rect::new(120, 20, 41, 61), "upwards, standing");
        drag(&mut m, (100, 50), (60, 10));
        assert_eq!(m.rect().y, 0, "to the picture's edge");
        m.rect = Rect::new(40, 20, 60, 40);
        drag(&mut m, (60, 40), (75, 50));
        assert_eq!(m.rect(), Rect::new(40, 20, 90, 60), "a corner");
        drag(&mut m, (75, 50), (45, 50));
        assert_eq!(m.rect(), Rect::new(40, 20, 35, 53), "narrower than high");
    }

    #[test]
    fn an_edge_and_the_keys_keep_the_shape_and_the_way_the_frame_lies() {
        let start = Rect::new(40, 20, 60, 40);
        let kept = |from, to| {
            let mut m = CropFrame::new((200, 100));
            m.keep(Aspect::ThreeTwo);
            m.rect = start;
            drag(&mut m, from, to);
            m.rect()
        };
        assert_eq!(kept((60, 27), (69, 60)), Rect::new(40, 14, 78, 52));
        assert_eq!(kept((60, 27), (500, 27)), Rect::new(40, 0, 150, 100));
        assert_eq!(kept((40, 40), (40, 43)), Rect::new(35, 20, 69, 46));
        assert_eq!(
            kept((60, 27), (0, 27)),
            Rect::new(40, 39, 2, 1),
            "never empty"
        );
        let mut m = CropFrame::new((200, 100));
        m.keep(Aspect::ThreeTwo);
        m.rect = start;
        let lay = laid(&m);
        m.key(keysym::RIGHT, (true, false), &lay);
        assert_eq!(m.rect(), Rect::new(40, 20, 80, 53));
        m.key(keysym::DOWN, (true, true), &lay);
        assert_eq!(m.rect(), Rect::new(40, 20, 81, 54), "one px higher");
        m.key(keysym::DOWN, (false, false), &lay);
        assert_eq!(m.rect(), Rect::new(40, 40, 81, 54), "moved whole");
        for _ in 0..9 {
            m.key(keysym::DOWN, (true, false), &lay);
        }
        assert_eq!(m.rect(), Rect::new(40, 40, 90, 60), "held to the picture");
    }

    #[test]
    fn a_picture_of_one_px_takes_every_shape() {
        let mut m = CropFrame::new((1, 1));
        for a in [
            Aspect::Square,
            Aspect::ThreeTwo,
            Aspect::FourThree,
            Aspect::FourFive,
            Aspect::SixteenNine,
        ] {
            m.keep(a);
            assert_eq!(m.rect(), Rect::new(0, 0, 1, 1));
        }
    }

    #[test]
    fn the_pointer_shows_what_a_press_would_take() {
        let mut m = CropFrame::new((200, 100));
        let whole = laid(&m);
        assert_eq!(m.shape(&whole, (60, 35)), Shape::Crosshair);
        assert_eq!(m.shape(&whole, (2, 2)), Shape::Default, "off the picture");
        m.rect = Rect::new(40, 20, 80, 40);
        let lay = laid(&m);
        for (at, shape) in [
            ((30, 20), Shape::NwseResize),
            ((70, 20), Shape::NeswResize),
            ((50, 20), Shape::NsResize),
            ((70, 28), Shape::EwResize),
            ((50, 30), Shape::Move),
            ((100, 50), Shape::Crosshair),
        ] {
            assert_eq!(m.shape(&lay, at), shape, "{at:?}");
        }
    }

    #[test]
    fn the_frame_is_pinned_whole_smaller_and_panned_at_scale_1_and_2() {
        let mut got = Vec::new();
        let small = Rect::new(40, 20, 80, 40);
        for s in [1, 2] {
            for (name, rect, pan) in [
                ("whole", Rect::new(0, 0, 200, 100), 0),
                ("smaller", small, 0),
                ("panned", small, 40),
            ] {
                let mut m = CropFrame::new((200, 100));
                m.rect = rect;
                let view = Rect::new(0, 0, 120 * s, 70 * s);
                let origin = ((10 - pan) * s, 10 * s);
                let lay = layout(&m, view, origin, 0.5 * f64::from(s), f64::from(s));
                let mut c = Canvas::new(view.width as u32, view.height as u32);
                c.fill_rect(c.bounds(), Color::rgb(0x80, 0xA0, 0xC0));
                draw(&mut c, &lay, (0, 0));
                got.push((format!("{s} {name}"), crate::pins::fnv(&c)));
                if name == "smaller" {
                    let at = |x: i32, y: i32| c.get(x * s, y * s);
                    assert_eq!(at(40, 25), 0xFF80_A0C0, "inside keeps its colour");
                    assert_eq!(at(100, 50), 0xFF3F_4F5F, "outside dims by half");
                    assert_eq!(at(2, 2), 0xFF80_A0C0, "off the picture stays");
                }
            }
        }
        crate::pins::check("controls/crop_frame", &got);
    }

    #[test]
    fn access_names_the_frame_by_its_size_and_place() {
        let mut m = CropFrame::new((200, 100));
        m.rect = Rect::new(40, 20, 80, 40);
        let mut tree = Tree::new(access::node(Role::Window, Rect::new(0, 0, 60, 40)));
        access(&m, Rect::new(1, 2, 3, 4), &mut tree, access::ROOT);
        assert!(
            tree.find(Role::Group, "Crop frame, 80 x 40 at 40, 20")
                .is_some()
        );
    }
}
