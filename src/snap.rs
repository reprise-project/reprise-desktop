use crate::window::{SizeLimits, WindowId};
use reprisekit::classic::frame::Edges;
use reprisekit::raster::Rect;
pub use reprisekit::snaplayouts::ZoneLayout;
use std::collections::VecDeque;

const SIDES: [Edges; 4] = [Edges::LEFT, Edges::RIGHT, Edges::TOP, Edges::BOTTOM];

pub fn sides(edges: Edges) -> impl Iterator<Item = Edges> {
    SIDES.into_iter().filter(move |&s| edges.contains(s))
}

/// A terminal or editor sizes itself in whole cells, so it may stop a
/// little short of its zone and still share the side.
pub const SNUG: i32 = 32;
/// The narrowest a zone with no window shown in it gets when a neighbour's side is sized into it.
pub const OPEN_ZONE_MIN: i32 = 160;

/// The side of `b` that follows side `side` of `a` when a drag moves it:
/// `b`'s facing side when the two stand within [`SNUG`] of each other
/// along `side` and overlap across it; None otherwise.
pub fn follower(a: Rect, side: Edges, b: Rect) -> Option<Edges> {
    let across_x = a.x < b.right() && b.x < a.right();
    let across_y = a.y < b.bottom() && b.y < a.bottom();
    let near = |p: i32, q: i32| (p - q).abs() <= SNUG;
    match side {
        Edges::RIGHT if near(b.x, a.right()) && across_y => Some(Edges::LEFT),
        Edges::LEFT if near(b.right(), a.x) && across_y => Some(Edges::RIGHT),
        Edges::BOTTOM if near(b.y, a.bottom()) && across_x => Some(Edges::TOP),
        Edges::TOP if near(b.bottom(), a.y) && across_x => Some(Edges::BOTTOM),
        _ => None,
    }
}

pub fn side_at(r: Rect, side: Edges) -> i32 {
    match side {
        Edges::LEFT => r.x,
        Edges::RIGHT => r.right(),
        Edges::TOP => r.y,
        Edges::BOTTOM => r.bottom(),
        _ => 0,
    }
}

fn with_side(r: Rect, side: Edges, v: i32) -> Rect {
    match side {
        Edges::LEFT => Rect::new(v, r.y, r.right() - v, r.height),
        Edges::RIGHT => Rect::new(r.x, r.y, v - r.x, r.height),
        Edges::TOP => Rect::new(r.x, v, r.width, r.bottom() - v),
        Edges::BOTTOM => Rect::new(r.x, r.y, r.width, v - r.y),
        _ => r,
    }
}

/// The windows a drag of side `side` of `start` (the dragged window's
/// frame at the drag's start) sizes along with it, from `others`' frames,
/// as (index into `others`, its side that follows).
pub fn line_followers(start: Rect, side: Edges, others: &[Rect]) -> Vec<(usize, Edges)> {
    if !others.iter().any(|&b| follower(start, side, b).is_some()) {
        return Vec::new();
    }
    let line = side_at(start, side);
    let facing = match side {
        Edges::LEFT => Edges::RIGHT,
        Edges::RIGHT => Edges::LEFT,
        Edges::TOP => Edges::BOTTOM,
        Edges::BOTTOM => Edges::TOP,
        _ => return Vec::new(),
    };
    let on = |b: Rect, s: Edges| (side_at(b, s) - line).abs() <= SNUG;
    (others.iter().enumerate())
        .filter_map(|(i, &b)| {
            if on(b, facing) {
                Some((i, facing))
            } else if on(b, side) {
                Some((i, side))
            } else {
                None
            }
        })
        .collect()
}

pub fn follow(b: Rect, edge: Edges, line: i32) -> Rect {
    with_side(b, edge, line)
}

pub fn hold_for(a: Rect, side: Edges, b: Rect, edge: Edges, min: (i32, i32)) -> Rect {
    let v = side_at(a, side);
    let v = match edge {
        Edges::LEFT => v.min(b.right() - min.0),
        Edges::RIGHT => v.max(b.x + min.0),
        Edges::TOP => v.min(b.bottom() - min.1),
        Edges::BOTTOM => v.max(b.y + min.1),
        _ => v,
    };
    with_side(a, side, v)
}

/// `a` with its `side` held on the near side of line `wall`.
pub fn hold_at(a: Rect, side: Edges, wall: i32) -> Rect {
    let v = side_at(a, side);
    let v = match side {
        Edges::RIGHT | Edges::BOTTOM => v.min(wall),
        _ => v.max(wall),
    };
    with_side(a, side, v)
}

pub fn lone_side(start: Rect, end: Rect, edges: Edges, followed: &[Edges]) -> bool {
    sides(edges).any(|s| !followed.contains(&s) && side_at(start, s) != side_at(end, s))
}

/// The sides of zone `r` that are tiled: on `work`'s edge, or facing one of `neighbours`.
pub fn tiled_sides(r: Rect, work: Rect, neighbours: &[Rect]) -> Edges {
    let mut on = Edges::NONE;
    for side in SIDES {
        let edge = side_at(r, side) == side_at(work, side);
        if edge || neighbours.iter().any(|&n| follower(r, side, n).is_some()) {
            on |= side;
        }
    }
    on
}

#[derive(Clone, Copy, Debug, Default)]
pub struct SnapTraits {
    pub mapped: bool,
    pub fullscreen: bool,
    pub tab_hidden: bool,
    /// The title bar offers Minimize (`Window::can_minimize`).
    pub minimizable: bool,
    /// The title bar offers Maximize (`Window::can_maximize`): resizable and no dialog.
    pub maximizable: bool,
}

pub fn snappable(t: SnapTraits) -> bool {
    t.mapped && !t.fullscreen && t.maximizable && !t.tab_hidden
}

/// Whether Super+Down minimizes the window when it is neither maximized nor snapped.
pub fn down_minimizes(t: SnapTraits) -> bool {
    t.mapped && !t.fullscreen && t.minimizable && !t.tab_hidden
}

pub fn commit_size(client: (i32, i32), limits: SizeLimits) -> (i32, i32) {
    let fit = |v: i32, min: i32, max: Option<i32>| {
        let v = v.max(min);
        max.map_or(v, |m| v.min(m))
    };
    (
        fit(client.0, limits.min.0, limits.max.0),
        fit(client.1, limits.min.1, limits.max.1),
    )
}

pub fn drag_out_grab(cur: Rect, restored: Rect, press: (f64, f64)) -> (f64, f64) {
    let share =
        |p: f64, start: i32, len: i32| ((p - start as f64) / len.max(1) as f64).clamp(0.0, 1.0);
    let x = share(press.0, cur.x, cur.width) * restored.width as f64;
    let depth = press.1 - cur.y as f64;
    let y = if depth < restored.height as f64 {
        depth
    } else {
        share(press.1, cur.y, cur.height) * restored.height as f64
    };
    (x, y)
}

pub fn picker_layouts(work: Rect) -> Vec<ZoneLayout> {
    layouts_of(work, &reprisekit::snaplayouts::PICKER_SPECS)
}

pub fn bar_layouts(work: Rect) -> Vec<ZoneLayout> {
    layouts_of(work, &["1|1", "2|1", "1|1:2", "1:2|1:2", "1|1|1", "1|2|1"])
}

fn layouts_of(work: Rect, specs: &[&str]) -> Vec<ZoneLayout> {
    let portrait = work.width < work.height;
    (specs.iter())
        .map(|s| {
            if portrait {
                s.replace('|', "-")
            } else {
                s.to_string()
            }
        })
        .filter_map(|s| ZoneLayout::parse(&s).ok())
        .collect()
}

/// Zone order: top-left, bottom-left, top-right, bottom-right.
pub fn quarters() -> ZoneLayout {
    static QUARTERS: std::sync::LazyLock<ZoneLayout> = std::sync::LazyLock::new(|| {
        ZoneLayout::parse("1:2|1:2").expect("the quarters' spec parses")
    });
    QUARTERS.clone()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Zone { zone: usize },
    Corner { quarter: usize },
    Maximize,
}

pub fn edge_zone(work: Rect, zones: &[Rect], left: bool, y: i32) -> Option<usize> {
    if work.width <= 0 || work.height <= 0 {
        return None;
    }
    let y = y.clamp(work.y, work.bottom() - 1);
    zones.iter().position(|z| {
        let on_edge = if left {
            z.x == work.x
        } else {
            z.right() == work.right()
        };
        on_edge && z.y <= y && y < z.bottom()
    })
}

/// Which of `boxes` lies past `out`'s right side (`right`) or left side for a window spanning
/// `span`: one touching that side and sharing a row with the span, nearest row `y` first.
pub fn beside(out: Rect, boxes: &[Rect], right: bool, span: Rect, y: i32) -> Option<usize> {
    let off = |b: &Rect| (b.y - y).max(y - (b.bottom() - 1)).max(0);
    (boxes.iter().enumerate())
        .filter(|(_, b)| {
            if right {
                b.x == out.right()
            } else {
                b.right() == out.x
            }
        })
        .filter(|(_, b)| b.y < span.bottom() && span.y < b.bottom())
        .min_by_key(|(_, b)| off(b))
        .map(|(i, _)| i)
}

/// `r` carried from work area `from` into `to`: each edge's offset scaled by the areas' ratio on
/// its axis, so rects that shared an edge still do, then cut to `to` and moved inside it.
pub fn carried(r: Rect, from: Rect, to: Rect) -> Rect {
    let x = to.x + along(r.x - from.x, from.width, to.width);
    let y = to.y + along(r.y - from.y, from.height, to.height);
    let right = to.x + along(r.right() - from.x, from.width, to.width);
    let bottom = to.y + along(r.bottom() - from.y, from.height, to.height);
    let w = (right - x).clamp(1, to.width.max(1));
    let h = (bottom - y).clamp(1, to.height.max(1));
    Rect::new(
        x.min(to.right() - w).max(to.x),
        y.min(to.bottom() - h).max(to.y),
        w,
        h,
    )
}

/// A window frame `r` carried from work area `from` into `to`, each axis on its own: at its own
/// length where that fits in `to`, its origin's offset scaled as [`carried`] scales it and held
/// inside `to`; else as [`carried`] carries it.
pub fn carried_frame(r: Rect, from: Rect, to: Rect) -> Rect {
    let scaled = carried(r, from, to);
    let axis = |at: i32, len: i32, from: (i32, i32), to: (i32, i32), scaled: (i32, i32)| {
        if len > to.1 {
            return scaled;
        }
        let at = to.0 + along(at - from.0, from.1, to.1);
        (at.clamp(to.0, to.0 + to.1 - len), len)
    };
    let (x, w) = axis(
        r.x,
        r.width,
        (from.x, from.width),
        (to.x, to.width),
        (scaled.x, scaled.width),
    );
    let (y, h) = axis(
        r.y,
        r.height,
        (from.y, from.height),
        (to.y, to.height),
        (scaled.y, scaled.height),
    );
    Rect::new(x, y, w, h)
}

/// Offset `v` along an axis `a` long, scaled to one `b` long, rounded to nearest.
fn along(v: i32, a: i32, b: i32) -> i32 {
    let a = i64::from(a.max(1));
    (i64::from(v) * i64::from(b) + a / 2).div_euclid(a) as i32
}

/// `r` let go in work area `to` from another output: each side longer than `to`'s cut to it, the
/// other kept, then moved inside `to`.
pub fn dropped(r: Rect, to: Rect) -> Rect {
    carried(r, to, to)
}

/// The output box on side `dir` of box `from` of `boxes`: of those wholly past that side, one
/// sharing rows (or columns) with `from` first, then the nearest. With none, the farthest one
/// wholly past the other side that shares rows (or columns), wrapping round; else None.
pub fn output_toward(boxes: &[Rect], from: usize, dir: Dir) -> Option<usize> {
    let f = *boxes.get(from)?;
    // How far `b` lies past `f`'s side `d` (negative when not wholly past) and how much of
    // `f`'s span across that side it shares.
    let past = |b: &Rect, d: Dir| match d {
        Dir::Left => f.x - b.right(),
        Dir::Right => b.x - f.right(),
        Dir::Up => f.y - b.bottom(),
        Dir::Down => b.y - f.bottom(),
    };
    let shared = |b: &Rect| match dir {
        Dir::Left | Dir::Right => b.bottom().min(f.bottom()) - b.y.max(f.y),
        Dir::Up | Dir::Down => b.right().min(f.right()) - b.x.max(f.x),
    };
    let others = || (boxes.iter().enumerate()).filter(move |&(i, _)| i != from);
    let ahead = others()
        .filter(|(_, b)| past(b, dir) >= 0)
        .min_by_key(|(_, b)| (shared(b) <= 0, past(b, dir), -shared(b)));
    let back = match dir {
        Dir::Left => Dir::Right,
        Dir::Right => Dir::Left,
        Dir::Up => Dir::Down,
        Dir::Down => Dir::Up,
    };
    let wrapped = || {
        others()
            .filter(|(_, b)| past(b, back) >= 0 && shared(b) > 0)
            .max_by_key(|(_, b)| (past(b, back), shared(b)))
    };
    ahead.or_else(wrapped).map(|(i, _)| i)
}

/// Every side of an output, for a lone output.
#[cfg(test)]
pub const EVERY_SIDE: Edges = Edges(15);

/// The sides of output `out` that a drag at (`x`, `y`) snaps against: those with no output of
/// `others` past them at that row or column. A side two outputs share never snaps, so a window
/// carried across it lands where it is let go.
pub fn outer_sides(out: Rect, others: &[Rect], x: i32, y: i32) -> Edges {
    let beyond = |px: i32, py: i32| others.iter().any(|o| *o != out && o.contains(px, py));
    let past = [
        (Edges::LEFT, (out.x - 1, y)),
        (Edges::RIGHT, (out.right(), y)),
        (Edges::TOP, (x, out.y - 1)),
        (Edges::BOTTOM, (x, out.bottom())),
    ];
    (past.into_iter())
        .filter(|&(_, (px, py))| !beyond(px, py))
        .fold(Edges::NONE, |a, (side, _)| a | side)
}

/// The drop at (`x`, `y`) in `work`'s edge bands, `band` px deep; only the `outer` sides snap.
pub fn edge_target(
    work: Rect,
    zones: &[Rect],
    band: i32,
    outer: Edges,
    x: i32,
    y: i32,
) -> Option<Target> {
    corner_reach(work, zones, band, 2 * band, outer, x, y)
}

/// [`edge_target`] with a band's corners reaching `reach` px along it from the edge it meets.
fn corner_reach(
    work: Rect,
    zones: &[Rect],
    band: i32,
    reach: i32,
    outer: Edges,
    x: i32,
    y: i32,
) -> Option<Target> {
    let open = |side: Edges| outer.contains(side);
    let left = open(Edges::LEFT) && x < work.x + band;
    let right = open(Edges::RIGHT) && x >= work.right() - band;
    let top = open(Edges::TOP) && y < work.y + band;
    let bottom = open(Edges::BOTTOM) && y >= work.bottom() - band;
    let near_side = (open(Edges::LEFT) && x < work.x + reach)
        || (open(Edges::RIGHT) && x >= work.right() - reach);
    let near_end = (open(Edges::TOP) && y < work.y + reach)
        || (open(Edges::BOTTOM) && y >= work.bottom() - reach);
    if ((left || right) && near_end) || ((top || bottom) && near_side) {
        let col = usize::from(x >= work.x + work.width / 2);
        let row = usize::from(y >= work.y + work.height / 2);
        return Some(Target::Corner {
            quarter: col * 2 + row,
        });
    }
    if top {
        return Some(Target::Maximize);
    }
    if left || right {
        let zone = edge_zone(work, zones, left, y)?;
        return Some(Target::Zone { zone });
    }
    None
}

#[allow(clippy::too_many_arguments)]
pub fn target_at(
    work: Rect,
    zones: &[Rect],
    band: i32,
    explicit: bool,
    shift: bool,
    bar: Option<Rect>,
    outer: Edges,
    x: i32,
    y: i32,
) -> Option<Target> {
    if bar.is_some_and(|b| b.contains(x, y)) {
        return None;
    }
    edge_target(work, zones, band, outer, x, y).or_else(|| {
        if !explicit || !shift {
            return None;
        }
        let zone = zones.iter().position(|z| z.contains(x, y))?;
        Some(Target::Zone { zone })
    })
}

/// The drop at (`x`, `y`), or nothing until the drag is `armed`. A window grabbed inside an edge
/// band (a maximized or snapped one by its caption) would otherwise drop back where it was
/// `grabbed`. The drag arms once the pointer:
/// - leaves every edge band;
/// - is well inside another drop than `grabbed` ([`well_inside`]), so a slide along the top
///   reaches a corner;
/// - reaches the top edge's outer row in a `free` move: of a window neither maximized nor
///   fullscreen (snapped or not), pressed below that row, whose title bar may start in the band.
///   A maximized window, or one pressed on the row, slid along the top does not arm there.
#[allow(clippy::too_many_arguments)]
pub fn armed_target(
    (armed, free): (&mut bool, bool),
    grabbed: Option<Target>,
    work: Rect,
    zones: &[Rect],
    band: i32,
    explicit: bool,
    shift: bool,
    bar: Option<Rect>,
    outer: Edges,
    x: i32,
    y: i32,
) -> Option<Target> {
    let top_row = free && outer.contains(Edges::TOP) && y <= work.y;
    let at = edge_target(work, zones, band, outer, x, y);
    let moved = at != grabbed && at.is_some_and(|t| well_inside(t, work, zones, band, outer, x, y));
    *armed |= top_row || at.is_none() || moved;
    if !*armed {
        return None;
    }
    target_at(work, zones, band, explicit, shift, bar, outer, x, y)
}

/// Whether (`x`, `y`) lies a band clear of the line `t` shares with a neighbouring drop: in a
/// corner, within `band` of both its edges; in a side's drop, at least `3 * band` along it from
/// either end, or at its middle when the side is shorter than `6 * band`. A small move across the
/// line arms neither way.
fn well_inside(
    t: Target,
    work: Rect,
    zones: &[Rect],
    band: i32,
    outer: Edges,
    x: i32,
    y: i32,
) -> bool {
    let reach = match t {
        Target::Corner { .. } => band,
        Target::Maximize => (3 * band).min(work.width / 2 - 1),
        Target::Zone { .. } => (3 * band).min(work.height / 2 - 1),
    };
    corner_reach(work, zones, band, reach, outer, x, y) == Some(t)
}

/// `x` moved so a frame `width` wide lies inside `work` across on each `open` side, with the
/// pointer at `px` still over it.
pub fn drawn_out_x(x: i32, width: i32, work: Rect, open: Edges, px: i32) -> i32 {
    let mut x = x;
    if open.contains(Edges::RIGHT) {
        x = x.min(work.right() - width);
    }
    if open.contains(Edges::LEFT) {
        x = x.max(work.x);
    }
    x.max(px - width + 1).min(px)
}

#[derive(Clone, Debug, PartialEq)]
pub struct ActiveLayout {
    pub layout: ZoneLayout,
    pub explicit: bool,
    pub splits: Splits,
    /// A corner drop set it, not the layout picker.
    pub by_corner: bool,
}

impl ActiveLayout {
    pub fn new(layout: ZoneLayout, explicit: bool, work: Rect) -> ActiveLayout {
        let splits = Splits::new(&layout, work);
        ActiveLayout {
            layout,
            explicit,
            splits,
            by_corner: false,
        }
    }

    pub fn default_for(work: Rect) -> ActiveLayout {
        let halves = ZoneLayout {
            columns: true,
            bands: vec![(1.0, 1), (1.0, 1)],
        };
        ActiveLayout::new(halves, false, work)
    }

    pub fn zones(&mut self, work: Rect) -> &[Rect] {
        self.splits.zones(work)
    }

    pub fn move_split(&mut self, vertical: bool, from: i32, to: i32) {
        self.splits.move_split(vertical, from, to);
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Splits {
    work: Rect,
    zones: Vec<Rect>,
    /// The area and zones the last cut or split move left; every other area
    /// scales from these, so going back to it restores them.
    base: (Rect, Vec<Rect>),
}

impl Splits {
    pub fn new(layout: &ZoneLayout, work: Rect) -> Splits {
        let zones = layout.zones(work);
        Splits {
            work,
            base: (work, zones.clone()),
            zones,
        }
    }

    pub fn work(&self) -> Rect {
        self.work
    }

    /// The zones over [`Splits::work`].
    pub fn current(&self) -> &[Rect] {
        &self.zones
    }

    pub fn zones(&mut self, work: Rect) -> &[Rect] {
        if work != self.work {
            let (o, n) = (self.base.0, work);
            let scale = |v: i32, o0: i32, olen: i32, n0: i32, nlen: i32| {
                let olen = i64::from(olen.max(1));
                n0 + ((i64::from(v - o0) * i64::from(nlen) + olen / 2) / olen) as i32
            };
            let sx = |v| scale(v, o.x, o.width, n.x, n.width);
            let sy = |v| scale(v, o.y, o.height, n.y, n.height);
            self.zones = (self.base.1.iter())
                .map(|z| {
                    let (x0, x1, y0, y1) = (sx(z.x), sx(z.right()), sy(z.y), sy(z.bottom()));
                    Rect::new(x0, y0, x1 - x0, y1 - y0)
                })
                .collect();
            self.work = work;
        }
        &self.zones
    }

    /// Move every inner cut within [`SNUG`] of `from` to `to`, held so each zone it bounds
    /// keeps at least a pixel.
    pub fn move_split(&mut self, vertical: bool, from: i32, to: i32) {
        let w = self.work;
        let near = |v: i32| (v - from).abs() <= SNUG;
        let (mut lo, mut hi) = (i32::MIN, i32::MAX);
        for z in &self.zones {
            let (a, b, start, end) = if vertical {
                (z.x, z.right(), w.x, w.right())
            } else {
                (z.y, z.bottom(), w.y, w.bottom())
            };
            if a != start && near(a) {
                hi = hi.min(b - 1);
            }
            if b != end && near(b) {
                lo = lo.max(a + 1);
            }
        }
        let to = if lo <= hi { to.clamp(lo, hi) } else { to };
        for z in &mut self.zones {
            if vertical {
                let (mut a, mut b) = (z.x, z.right());
                if a != w.x && near(a) {
                    a = to;
                }
                if b != w.right() && near(b) {
                    b = to;
                }
                *z = Rect::new(a, z.y, b - a, z.height);
            } else {
                let (mut a, mut b) = (z.y, z.bottom());
                if a != w.y && near(a) {
                    a = to;
                }
                if b != w.bottom() && near(b) {
                    b = to;
                }
                *z = Rect::new(z.x, a, z.width, b - a);
            }
        }
        self.base = (self.work, self.zones.clone());
    }
}

pub fn neighbour(zones: &[Rect], i: usize, dir: Dir) -> Option<usize> {
    let z = *zones.get(i)?;
    let (mx, my) = (z.x + z.width / 2, z.y + z.height / 2);
    let across_y = |o: &Rect| o.y < z.bottom() && z.y < o.bottom();
    let across_x = |o: &Rect| o.x < z.right() && z.x < o.right();
    let touching = |o: &Rect| match dir {
        Dir::Left => o.right() == z.x && across_y(o),
        Dir::Right => o.x == z.right() && across_y(o),
        Dir::Up => o.bottom() == z.y && across_x(o),
        Dir::Down => o.y == z.bottom() && across_x(o),
    };
    let middle = |o: &Rect| match dir {
        Dir::Left | Dir::Right => o.y <= my && my < o.bottom(),
        Dir::Up | Dir::Down => o.x <= mx && mx < o.right(),
    };
    let found: Vec<usize> = (0..zones.len())
        .filter(|&k| k != i && touching(&zones[k]))
        .collect();
    found
        .iter()
        .copied()
        .find(|&k| middle(&zones[k]))
        .or(found.first().copied())
}

pub fn zone_of(zones: &[Rect], frame: Rect) -> Option<usize> {
    let area = |r: Rect| i64::from(r.width) * i64::from(r.height);
    let (best, overlap) = zones
        .iter()
        .enumerate()
        .map(|(i, z)| (i, area(z.intersect(&frame))))
        .max_by_key(|&(i, a)| (a, std::cmp::Reverse(i)))?;
    (overlap > 0 && overlap * 2 >= area(frame)).then_some(best)
}

/// Whether one of the snapped windows' `frames` lies on a quarter or more of `zone`: snap
/// assist offers only a zone none does, so a frame a few px past its own zone takes no other.
pub fn zone_taken(zone: Rect, frames: &[Rect]) -> bool {
    let area = |r: Rect| i64::from(r.width) * i64::from(r.height);
    (frames.iter()).any(|f| area(zone) > 0 && area(zone.intersect(f)) * 4 >= area(zone))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyStep {
    Zone(usize),
    NextOutput,
    Maximize,
    Unmaximize,
    Unsnap,
    Minimize,
    Nothing,
}

pub fn key_step(
    work: Rect,
    zones: &[Rect],
    at: Option<usize>,
    maximized: bool,
    snapped: bool,
    y: i32,
    dir: Dir,
) -> KeyStep {
    let zone = |z: Option<usize>| z.map_or(KeyStep::Nothing, KeyStep::Zone);
    match (dir, at) {
        (Dir::Left | Dir::Right, Some(i)) if !maximized => {
            neighbour(zones, i, dir).map_or(KeyStep::NextOutput, KeyStep::Zone)
        }
        (Dir::Left | Dir::Right, _) => zone(edge_zone(work, zones, dir == Dir::Left, y)),
        // Maximize again: a maximized window not filling its screen is fitted to it.
        (Dir::Up, _) if maximized => KeyStep::Maximize,
        (Dir::Up, Some(i)) => neighbour(zones, i, Dir::Up).map_or(KeyStep::Maximize, KeyStep::Zone),
        (Dir::Up, None) => KeyStep::Maximize,
        (Dir::Down, _) if maximized => KeyStep::Unmaximize,
        (Dir::Down, Some(i)) => {
            neighbour(zones, i, Dir::Down).map_or(KeyStep::Unsnap, KeyStep::Zone)
        }
        (Dir::Down, None) if snapped => KeyStep::Unsnap,
        (Dir::Down, None) => KeyStep::Minimize,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    Left,
    Right,
    Up,
    Down,
}

pub const RECENTS_MAX: usize = 8;
pub const SUGGESTIONS_MAX: usize = 3;

#[derive(Clone, Debug, PartialEq)]
pub struct Arrangement {
    pub group: u64,
    pub output: String,
    pub layout: ZoneLayout,
    /// (zone, window).
    pub members: Vec<(usize, WindowId)>,
}

impl Arrangement {
    fn same(&self, o: &Arrangement) -> bool {
        self.output == o.output
            && self.layout == o.layout
            && self.members.len() == o.members.len()
            && self.members.iter().all(|m| o.members.contains(m))
    }
}

#[derive(Clone, Debug, Default)]
pub struct Recents {
    list: VecDeque<Arrangement>,
}

impl Recents {
    pub fn record(&mut self, a: Arrangement) {
        self.list.retain(|o| o.group != a.group && !o.same(&a));
        if a.members.is_empty() {
            return;
        }
        self.list.push_front(a);
        self.list.truncate(RECENTS_MAX);
    }

    pub fn forget_window(&mut self, w: WindowId) {
        let mut kept: VecDeque<Arrangement> = VecDeque::new();
        for mut a in self.list.drain(..) {
            a.members.retain(|&(_, m)| m != w);
            if !a.members.is_empty() && !kept.iter().any(|k| k.same(&a)) {
                kept.push_back(a);
            }
        }
        self.list = kept;
    }

    #[cfg(test)]
    pub fn iter(&self) -> impl Iterator<Item = &Arrangement> {
        self.list.iter()
    }

    pub fn suggestions(
        &self,
        output: &str,
        w: WindowId,
        open: impl Fn(WindowId) -> bool,
    ) -> Vec<Suggestion> {
        let mut out: Vec<Suggestion> = Vec::new();
        for a in self.list.iter().filter(|a| a.output == output) {
            let filled: Vec<(usize, WindowId)> = (a.members.iter().copied())
                .filter(|&(_, m)| m != w && open(m))
                .collect();
            if filled.is_empty() || filled.len() >= a.layout.zone_count() {
                continue;
            }
            let s = Suggestion {
                layout: a.layout.clone(),
                filled,
            };
            if !out.contains(&s) {
                out.push(s);
            }
            if out.len() == SUGGESTIONS_MAX {
                break;
            }
        }
        out
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Suggestion {
    pub layout: ZoneLayout,
    /// (zone, window).
    pub filled: Vec<(usize, WindowId)>,
}

#[cfg(test)]
impl Suggestion {
    pub fn free(&self) -> Vec<usize> {
        (0..self.layout.zone_count())
            .filter(|z| !self.filled.iter().any(|f| f.0 == *z))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use repriseconf::config::SNAP_DISTANCE_DEFAULT as BAND;

    #[test]
    fn a_dropped_rect_keeps_each_side_that_fits_and_cuts_one_that_does_not() {
        let big = Rect::new(720, 0, 1600, 1160);
        assert_eq!(
            dropped(Rect::new(1000, -10, 400, 300), big),
            Rect::new(1000, 0, 400, 300),
            "a fitting size stays, moved inside"
        );
        let taskbar = Rect::new(1920, 0, 1024, 738);
        assert_eq!(
            dropped(Rect::new(1900, 20, 1024, 768), taskbar),
            Rect::new(1920, 0, 1024, 738),
            "30 px too tall: only the height is cut"
        );
        let small = Rect::new(0, 0, 720, 410);
        assert_eq!(
            dropped(Rect::new(-78, 88, 1298, 1036), small),
            small,
            "too big both ways: the whole area"
        );
    }

    #[test]
    fn a_carried_rect_keeps_its_place_and_size_in_proportion_and_stays_inside() {
        let from = Rect::new(0, 0, 1000, 800);
        let to = Rect::new(1000, 0, 2000, 1000);
        assert_eq!(
            carried(Rect::new(100, 200, 400, 300), from, to),
            Rect::new(1200, 250, 800, 375)
        );
        assert_eq!(
            carried(Rect::new(-50, 700, 400, 300), from, to),
            Rect::new(1000, 625, 800, 375),
            "a rect hanging off an edge lands inside"
        );
        assert_eq!(
            carried(Rect::new(1000, 0, 1000, 800), to, from),
            Rect::new(0, 0, 500, 640),
            "and back to the smaller one"
        );
        assert_eq!(
            carried(Rect::new(100, 100, 3000, 300), from, to),
            Rect::new(1000, 125, 2000, 375),
            "a size past the target's is cut to it"
        );
    }

    #[test]
    fn a_carried_frame_keeps_each_length_that_fits_and_carries_one_too_large_in_proportion() {
        let from = Rect::new(0, 0, 1920, 1050);
        let to = Rect::new(1920, 0, 960, 572);
        assert_eq!(
            carried_frame(Rect::new(214, 163, 592, 278), from, to),
            Rect::new(1920 + 107, 89, 592, 278),
            "its size kept, its place in proportion"
        );
        assert_eq!(
            carried_frame(Rect::new(1700, 900, 592, 278), from, to),
            Rect::new(1920 + 960 - 592, 572 - 278, 592, 278),
            "held inside the smaller area"
        );
        let large = Rect::new(100, 100, 1000, 600);
        assert_eq!(
            carried_frame(large, from, to),
            carried(large, from, to),
            "too large: in proportion"
        );
        let tall = Rect::new(469, 196, 952, 850);
        let (from, to) = (Rect::new(0, 0, 1440, 860), Rect::new(0, 0, 1536, 824));
        let r = carried_frame(tall, from, to);
        assert_eq!((r.x, r.width), (500, 952), "the width fits: kept");
        assert_eq!(
            (r.y, r.height),
            (carried(tall, from, to).y, carried(tall, from, to).height),
            "too tall: the height in proportion"
        );
    }

    #[test]
    fn carried_thirds_keep_their_shared_edges_there_and_back() {
        let (wide, narrow) = (Rect::new(0, 0, 1920, 1032), Rect::new(0, 0, 1280, 688));
        let thirds = [0, 640, 1280].map(|x| Rect::new(x, 0, 640, 1032));
        for (from, to) in [(wide, narrow), (narrow, wide)] {
            let start = thirds.map(|r| carried(r, wide, from));
            let r = start.map(|r| carried(r, from, to));
            assert_eq!((r[0].x, r[2].right()), (to.x, to.right()));
            assert_eq!(r[0].right(), r[1].x, "{r:?}");
            assert_eq!(r[1].right(), r[2].x, "{r:?}");
        }
    }

    #[test]
    fn the_outputs_step_by_direction_and_wrap_within_a_row() {
        let row = [
            Rect::new(1920, 0, 1280, 1024),
            Rect::new(0, 0, 1920, 1080),
            Rect::new(3200, 0, 1024, 768),
        ];
        assert_eq!(output_toward(&row, 1, Dir::Right), Some(0));
        assert_eq!(output_toward(&row, 0, Dir::Right), Some(2));
        assert_eq!(
            output_toward(&row, 2, Dir::Right),
            Some(1),
            "past the last, the first"
        );
        assert_eq!(
            output_toward(&row, 1, Dir::Left),
            Some(2),
            "before the first, the last"
        );
        assert_eq!(output_toward(&row, 0, Dir::Up), None, "nothing above");
        assert_eq!(
            output_toward(&row[..1], 0, Dir::Right),
            None,
            "a lone output"
        );
        let stacked = [Rect::new(0, 0, 1280, 720), Rect::new(71, 720, 1440, 900)];
        assert_eq!(output_toward(&stacked, 1, Dir::Up), Some(0));
        assert_eq!(output_toward(&stacked, 0, Dir::Down), Some(1));
        assert_eq!(output_toward(&stacked, 0, Dir::Up), Some(1), "wraps round");
        assert_eq!(
            output_toward(&stacked, 1, Dir::Left),
            None,
            "nothing beside a stacked screen"
        );
    }

    #[test]
    fn a_drag_of_a_side_no_member_follows_takes_the_window_off_its_zone() {
        let left = Rect::new(0, 0, 960, 1032);
        let wider = Rect::new(0, 0, 1000, 1032);
        let shorter = Rect::new(0, 0, 1000, 900);
        let right = [Edges::RIGHT];
        assert!(
            !lone_side(left, wider, Edges::RIGHT, &right),
            "the shared side moved with its neighbour"
        );
        assert!(
            lone_side(left, wider, Edges::RIGHT, &[]),
            "no member beside it"
        );
        assert!(
            lone_side(left, shorter, Edges::RIGHT | Edges::BOTTOM, &right),
            "the outer bottom side moved too"
        );
        assert!(
            !lone_side(left, left, Edges::LEFT, &[]),
            "a press on the edge that moved nothing"
        );
    }

    #[test]
    fn only_a_mapped_window_the_title_bar_could_maximize_that_is_no_hidden_tab_snaps() {
        let ok = SnapTraits {
            mapped: true,
            maximizable: true,
            ..SnapTraits::default()
        };
        assert!(snappable(ok));
        assert!(
            !snappable(SnapTraits {
                mapped: false,
                ..ok
            }),
            "unmapped"
        );
        assert!(
            !snappable(SnapTraits {
                fullscreen: true,
                ..ok
            }),
            "fullscreen"
        );
        assert!(
            !snappable(SnapTraits {
                maximizable: false,
                ..ok
            }),
            "a fixed-size window or a dialog"
        );
        assert!(
            !snappable(SnapTraits {
                tab_hidden: true,
                ..ok
            }),
            "a hidden tab: snap assist offers its group's shown tab only"
        );
    }

    #[test]
    fn super_down_minimizes_a_restored_window_the_title_bar_could_minimize() {
        let ok = SnapTraits {
            mapped: true,
            minimizable: true,
            ..SnapTraits::default()
        };
        assert!(down_minimizes(ok), "a fixed-size window");
        assert!(down_minimizes(SnapTraits {
            maximizable: true,
            ..ok
        }));
        assert!(
            !down_minimizes(SnapTraits {
                minimizable: false,
                ..ok
            }),
            "a dialog"
        );
        assert!(
            !down_minimizes(SnapTraits {
                fullscreen: true,
                ..ok
            }),
            "fullscreen"
        );
        assert!(
            !down_minimizes(SnapTraits {
                mapped: false,
                ..ok
            }),
            "unmapped"
        );
        assert!(
            !down_minimizes(SnapTraits {
                tab_hidden: true,
                ..ok
            }),
            "a hidden tab"
        );
    }

    #[test]
    fn a_neighbour_follows_the_edge_it_shares() {
        let left = Rect::new(0, 0, 960, 1050);
        let top_right = Rect::new(960, 0, 960, 525);
        let bottom_right = Rect::new(960, 525, 960, 525);
        assert_eq!(follower(left, Edges::RIGHT, top_right), Some(Edges::LEFT));
        assert_eq!(
            follower(left, Edges::RIGHT, bottom_right),
            Some(Edges::LEFT)
        );
        assert_eq!(follower(top_right, Edges::LEFT, left), Some(Edges::RIGHT));
        assert_eq!(
            follower(top_right, Edges::BOTTOM, bottom_right),
            Some(Edges::TOP)
        );
        assert_eq!(follower(left, Edges::LEFT, top_right), None, "far side");
        let short = Rect::new(0, 0, 951, 1043);
        assert_eq!(follower(short, Edges::RIGHT, top_right), Some(Edges::LEFT));
        assert_eq!(
            follower(Rect::new(0, 0, 927, 1050), Edges::RIGHT, top_right),
            None,
            "33 px apart"
        );
        assert_eq!(
            follower(top_right, Edges::LEFT, Rect::new(0, 525, 960, 525)),
            None,
            "touching only at a corner"
        );
        assert_eq!(sides(Edges::RIGHT | Edges::BOTTOM).count(), 2);
    }

    #[test]
    fn the_follower_takes_the_new_edge_and_holds_the_drag_at_its_minimum() {
        let left = Rect::new(0, 0, 1000, 1050);
        let right = Rect::new(960, 0, 960, 1050);
        assert_eq!(
            follow(right, Edges::LEFT, left.right()),
            Rect::new(1000, 0, 920, 1050)
        );
        assert_eq!(
            follow(Rect::new(0, 0, 960, 1050), Edges::RIGHT, 900),
            Rect::new(0, 0, 900, 1050)
        );
        let far = Rect::new(0, 0, 1800, 1050);
        assert_eq!(
            hold_for(far, Edges::RIGHT, right, Edges::LEFT, (300, 100)),
            Rect::new(0, 0, 1620, 1050)
        );
        assert_eq!(
            hold_for(left, Edges::RIGHT, right, Edges::LEFT, (300, 100)),
            left
        );
        let wide = Rect::new(100, 0, 1820, 1050);
        let half = Rect::new(0, 0, 960, 1050);
        assert_eq!(
            hold_for(wide, Edges::LEFT, half, Edges::RIGHT, (300, 100)),
            Rect::new(300, 0, 1620, 1050)
        );
        let tall = Rect::new(960, 0, 960, 1000);
        let below = Rect::new(960, 525, 960, 525);
        assert_eq!(
            hold_for(tall, Edges::BOTTOM, below, Edges::TOP, (300, 100)),
            Rect::new(960, 0, 960, 950)
        );
        let narrow = Rect::new(0, 0, 100, 516);
        assert_eq!(
            hold_for(narrow, Edges::RIGHT, half, Edges::RIGHT, (300, 100)),
            Rect::new(0, 0, 300, 516)
        );
    }

    #[test]
    fn a_shared_border_drag_takes_every_window_on_its_line() {
        let q = zl("1:2|1:2").zones(WORK);
        let others = [q[1], q[2], q[3]];
        assert_eq!(
            line_followers(q[0], Edges::RIGHT, &others),
            vec![(0, Edges::RIGHT), (1, Edges::LEFT), (2, Edges::LEFT)],
            "both rows follow the split between the columns"
        );
        assert_eq!(
            line_followers(q[0], Edges::BOTTOM, &others),
            vec![(0, Edges::TOP), (1, Edges::BOTTOM), (2, Edges::TOP)],
            "both columns follow the split between the rows"
        );
        assert!(
            line_followers(q[0], Edges::LEFT, &others).is_empty(),
            "the work area's edge"
        );
        assert!(
            line_followers(q[0], Edges::RIGHT, &[q[1]]).is_empty(),
            "nothing across the line to share it"
        );
        let short = Rect::new(0, 516, 951, 510);
        assert_eq!(
            line_followers(q[0], Edges::RIGHT, &[short, q[2]]),
            vec![(0, Edges::RIGHT), (1, Edges::LEFT)]
        );
        let halves = zl("1|1:2").zones(WORK);
        assert_eq!(
            line_followers(halves[1], Edges::BOTTOM, &[halves[0], halves[2]]),
            vec![(1, Edges::TOP)],
            "the left half has no side on the row split"
        );
    }

    #[test]
    fn zones_tile_the_work_area_band_by_band() {
        let work = Rect::new(0, 30, 1920, 1050);
        let z = ZoneLayout::parse("1|1:2").unwrap().zones(work);
        assert_eq!(
            z,
            vec![
                Rect::new(0, 30, 960, 1050),
                Rect::new(960, 30, 960, 525),
                Rect::new(960, 555, 960, 525),
            ]
        );
        let z = ZoneLayout::parse("2-1:2").unwrap().zones(work);
        assert_eq!(
            z,
            vec![
                Rect::new(0, 30, 1920, 700),
                Rect::new(0, 730, 960, 350),
                Rect::new(960, 730, 960, 350),
            ]
        );
        let thirds = ZoneLayout::parse("1|1|1").unwrap();
        let area: i32 = (thirds.zones(Rect::new(0, 0, 1000, 10)).iter())
            .map(|r| r.width * r.height)
            .sum();
        assert_eq!(area, 10_000);
    }

    #[test]
    fn the_built_in_layouts_are_six_and_stack_on_a_portrait_screen() {
        let specs = |v: Vec<ZoneLayout>| {
            v.iter()
                .map(|l| (l.columns, l.bands.clone()))
                .collect::<Vec<_>>()
        };
        let wide = Rect::new(0, 0, 1920, 1032);
        let want = ["1|1", "2|1", "1|1|1", "1|1:2", "1:2|1:2", "1|2|1"];
        assert_eq!(
            specs(picker_layouts(wide)),
            specs(want.iter().map(|s| zl(s)).collect())
        );
        let bar = ["1|1", "2|1", "1|1:2", "1:2|1:2", "1|1|1", "1|2|1"];
        assert_eq!(
            specs(bar_layouts(wide)),
            specs(bar.iter().map(|s| zl(s)).collect())
        );
        let tall = picker_layouts(Rect::new(0, 0, 1080, 1890));
        assert_eq!(tall.len(), 6, "the wide middle on any screen");
        assert!(tall.iter().all(|l| !l.columns), "rows on a portrait screen");
        assert_eq!(tall[3], zl("1-1:2"));
    }

    #[test]
    fn the_committed_size_respects_the_limits() {
        let limits = |min, max| SizeLimits { min, max };
        let open = (None, None);
        assert_eq!(commit_size((500, 400), limits((1, 1), open)), (500, 400));
        assert_eq!(commit_size((500, 400), limits((600, 1), open)), (600, 400));
        let w300 = limits((1, 1), (Some(300), None));
        assert_eq!(commit_size((500, 400), w300), (300, 400));
        let h100 = limits((1, 1), (None, Some(100)));
        assert_eq!(commit_size((500, 400), h100), (500, 100));
    }

    #[test]
    fn a_window_dragged_out_of_its_fit_keeps_the_grab_on_the_frame() {
        let max = Rect::new(0, 0, 1920, 1050);
        let restored = Rect::new(300, 200, 800, 600);
        assert_eq!(drag_out_grab(max, restored, (480.0, 10.0)), (200.0, 10.0));
        assert_eq!(drag_out_grab(max, restored, (960.0, 840.0)), (400.0, 480.0));
    }

    const WORK: Rect = Rect::new(0, 0, 1920, 1032);

    fn zl(s: &str) -> ZoneLayout {
        ZoneLayout::parse(s).unwrap()
    }

    #[test]
    fn the_output_beside_is_found_by_the_window_span_not_its_centre() {
        let out = Rect::new(0, 0, 1920, 1080);
        // Lower by 600 px: the window's centre row (400) is above it.
        let low = Rect::new(1920, 600, 1920, 1080);
        let left = Rect::new(-1280, 0, 1280, 1024);
        let boxes = [out, low, left];
        let window = Rect::new(900, 100, 1000, 700);
        assert_eq!(beside(out, &boxes, true, window, 450), Some(1));
        assert_eq!(beside(out, &boxes, false, window, 450), Some(2));
        let high = Rect::new(900, 0, 1000, 500);
        assert_eq!(beside(out, &boxes, true, high, 250), None, "no shared row");
        let upper = Rect::new(1920, -1080, 1920, 1080);
        let both = [out, low, upper];
        let tall = Rect::new(900, -50, 1000, 1100);
        assert_eq!(
            beside(out, &both, true, tall, 500),
            Some(1),
            "nearest the row"
        );
        assert_eq!(
            beside(out, &both, true, tall, -10),
            Some(2),
            "holding the row"
        );
    }

    #[test]
    fn only_the_outer_edges_of_the_output_layout_snap() {
        let a = Rect::new(0, 0, 1920, 1080);
        let b = Rect::new(1920, 0, 1920, 1440);
        let outputs = [a, b];
        let (work_a, work_b) = (Rect::new(0, 0, 1920, 1032), Rect::new(1920, 0, 1920, 1392));
        let (halves_a, halves_b) = (zl("1|1").zones(work_a), zl("1|1").zones(work_b));
        let on_a = |x, y| {
            edge_target(
                work_a,
                &halves_a,
                BAND,
                outer_sides(a, &outputs, x, y),
                x,
                y,
            )
        };
        let on_b = |x, y| {
            edge_target(
                work_b,
                &halves_b,
                BAND,
                outer_sides(b, &outputs, x, y),
                x,
                y,
            )
        };
        assert_eq!(on_a(1919, 500), None, "the right side of a is shared");
        assert_eq!(on_b(1920, 500), None, "the left side of b is shared");
        assert_eq!(on_a(0, 500), Some(Target::Zone { zone: 0 }));
        assert_eq!(on_b(3839, 500), Some(Target::Zone { zone: 1 }));
        assert_eq!(
            on_b(1920, 1200),
            Some(Target::Zone { zone: 0 }),
            "b's left side below a's bottom is outer"
        );
        assert_eq!(
            on_a(1919, 5),
            Some(Target::Maximize),
            "the top by a shared side maximizes, no quarter"
        );
        assert_eq!(on_b(1925, 5), Some(Target::Maximize));
        assert_eq!(on_a(5, 5), Some(Target::Corner { quarter: 0 }));
        assert_eq!(on_b(3835, 1385), Some(Target::Corner { quarter: 3 }));
        assert_eq!(outer_sides(a, &[a], 5, 5), EVERY_SIDE, "a lone output");
    }

    #[test]
    fn an_empty_work_area_snaps_no_side_edge() {
        let work = Rect::new(0, 100, 1920, 0);
        let halves = [Rect::new(0, 100, 960, 0), Rect::new(960, 100, 960, 0)];
        let outer = Edges::LEFT | Edges::TOP;
        assert_eq!(edge_target(work, &halves, BAND, outer, 0, 500), None);
        assert_eq!(edge_zone(work, &halves, true, 500), None);
    }

    #[test]
    fn the_edges_snap_to_the_outer_zones_and_the_top_maximizes() {
        let halves = zl("1|1").zones(WORK);
        assert_eq!(
            edge_target(WORK, &halves, BAND, EVERY_SIDE, 0, 500),
            Some(Target::Zone { zone: 0 })
        );
        assert_eq!(
            edge_target(WORK, &halves, BAND, EVERY_SIDE, 29, 500),
            Some(Target::Zone { zone: 0 }),
            "the band is 30 px"
        );
        assert_eq!(edge_target(WORK, &halves, BAND, EVERY_SIDE, 30, 500), None);
        assert_eq!(
            edge_target(WORK, &halves, BAND, EVERY_SIDE, 1919, 500),
            Some(Target::Zone { zone: 1 })
        );
        assert_eq!(
            edge_target(WORK, &halves, BAND, EVERY_SIDE, 900, 0),
            Some(Target::Maximize)
        );
        assert_eq!(
            edge_target(WORK, &halves, BAND, EVERY_SIDE, 900, 1031),
            None,
            "the bottom edge snaps nothing"
        );
        let stack = zl("1|1:2").zones(WORK);
        assert_eq!(
            edge_target(WORK, &stack, BAND, EVERY_SIDE, 1919, 700),
            Some(Target::Zone { zone: 2 })
        );
    }

    #[test]
    fn the_corners_give_quarters_and_reach_thirty_px_along_each_edge() {
        let halves = zl("1|1").zones(WORK);
        let q = |quarter| Some(Target::Corner { quarter });
        assert_eq!(edge_target(WORK, &halves, BAND, EVERY_SIDE, 0, 0), q(0));
        assert_eq!(
            edge_target(WORK, &halves, BAND, EVERY_SIDE, 5, 59),
            q(0),
            "30 px down the side"
        );
        assert_eq!(
            edge_target(WORK, &halves, BAND, EVERY_SIDE, 59, 5),
            q(0),
            "30 px along the top"
        );
        assert_eq!(
            edge_target(WORK, &halves, BAND, EVERY_SIDE, 5, 60),
            Some(Target::Zone { zone: 0 })
        );
        assert_eq!(edge_target(WORK, &halves, BAND, EVERY_SIDE, 0, 1031), q(1));
        assert_eq!(edge_target(WORK, &halves, BAND, EVERY_SIDE, 1919, 0), q(2));
        assert_eq!(
            edge_target(WORK, &halves, BAND, EVERY_SIDE, 1919, 1031),
            q(3)
        );
    }

    #[test]
    fn a_shallower_band_snaps_closer_to_the_edges_and_corners() {
        let halves = zl("1|1").zones(WORK);
        let at = |x, y| edge_target(WORK, &halves, 15, EVERY_SIDE, x, y);
        assert_eq!(at(14, 500), Some(Target::Zone { zone: 0 }));
        assert_eq!(at(15, 500), None);
        assert_eq!(at(900, 14), Some(Target::Maximize));
        assert_eq!(at(900, 15), None);
        assert_eq!(at(5, 29), Some(Target::Corner { quarter: 0 }));
        assert_eq!(at(5, 30), Some(Target::Zone { zone: 0 }));
    }

    #[test]
    fn an_edge_snap_follows_a_moved_split() {
        let mut a = ActiveLayout::new(zl("1|1"), false, WORK);
        a.move_split(true, 960, 1100);
        let zones = a.zones(WORK).to_vec();
        assert_eq!(
            zones,
            vec![Rect::new(0, 0, 1100, 1032), Rect::new(1100, 0, 820, 1032)]
        );
        assert_eq!(
            edge_target(WORK, &zones, BAND, EVERY_SIDE, 0, 400),
            Some(Target::Zone { zone: 0 })
        );
        // A split within SNUG of the dragged edge moves too; the outer edges never do.
        let mut q = ActiveLayout::new(zl("1:2|1:2"), true, WORK);
        q.move_split(true, 950, 800);
        assert_eq!(q.zones(WORK)[2], Rect::new(800, 0, 1120, 516));
        q.move_split(true, 0, 300);
        assert_eq!(q.zones(WORK)[0].x, 0, "the work area's edge stays");
        let mut q = ActiveLayout::new(zl("1:2|1:2"), true, WORK);
        q.move_split(false, 516, 400);
        let z = q.zones(WORK).to_vec();
        assert_eq!((z[0].bottom(), z[1].y), (400, 400));
        assert_eq!((z[2].bottom(), z[3].y), (400, 400));
        q.move_split(false, 1032, 900);
        assert_eq!(
            q.zones(WORK)[1].bottom(),
            1032,
            "the work area's foot stays"
        );
    }

    #[test]
    fn a_split_moved_past_a_zone_stops_a_pixel_short() {
        let mut a = ActiveLayout::new(zl("1|1"), false, WORK);
        a.move_split(true, 960, 2500);
        assert_eq!(a.zones(WORK)[1], Rect::new(1919, 0, 1, 1032));
        a.move_split(true, 1919, -40);
        assert_eq!(a.zones(WORK)[0], Rect::new(0, 0, 1, 1032));
        let mut r = ActiveLayout::new(zl("1-1-1"), false, WORK);
        r.move_split(false, 344, 900);
        let z = r.zones(WORK).to_vec();
        assert_eq!((z[0].height, z[1].height), (687, 1), "held at the next cut");
    }

    #[test]
    fn a_new_usable_area_scales_the_zones() {
        let mut a = ActiveLayout::new(zl("1|1"), false, WORK);
        a.move_split(true, 960, 1100);
        assert_eq!(a.splits.work(), WORK);
        // 1100 of 1920 is 1066 of 1860 (1066.125 rounded), from x 60.
        let moved = Rect::new(60, 0, 1860, 1080);
        assert_eq!(
            a.zones(moved).to_vec(),
            vec![Rect::new(60, 0, 1066, 1080), Rect::new(1126, 0, 794, 1080)],
            "the moved split keeps its share"
        );
        assert_eq!(a.splits.work(), moved);
        let mut q = ActiveLayout::new(zl("1:2|1:2"), true, WORK);
        let z = q.zones(Rect::new(0, 30, 1920, 1050)).to_vec();
        assert_eq!(z[0], Rect::new(0, 30, 960, 525), "rows scale too");
        assert_eq!(z[3].bottom(), 1080, "the far edges land on the area's");
    }

    #[test]
    fn zone_targets_need_an_explicit_layout_and_shift_and_the_edges_win() {
        let thirds = zl("1|1|1").zones(WORK);
        assert_eq!(
            target_at(WORK, &thirds, BAND, false, true, None, EVERY_SIDE, 960, 500),
            None
        );
        assert_eq!(
            target_at(WORK, &thirds, BAND, true, false, None, EVERY_SIDE, 960, 500),
            None,
            "a plain drag drops freely over the middle"
        );
        assert_eq!(
            target_at(WORK, &thirds, BAND, true, true, None, EVERY_SIDE, 960, 500),
            Some(Target::Zone { zone: 1 })
        );
        assert_eq!(
            target_at(WORK, &thirds, BAND, true, true, None, EVERY_SIDE, 10, 500),
            Some(Target::Zone { zone: 0 }),
            "the band, not the zone under it"
        );
        assert_eq!(
            target_at(WORK, &thirds, BAND, true, false, None, EVERY_SIDE, 10, 500),
            Some(Target::Zone { zone: 0 }),
            "edge snaps need no Shift"
        );
    }

    /// [`armed_target`] in the halves for a drag grabbed on `grabbed`, of a `free` window or a
    /// maximized one.
    fn halves_armed(
        (armed, free): (&mut bool, bool),
        grabbed: Option<Target>,
        x: i32,
        y: i32,
    ) -> Option<Target> {
        let halves = zl("1|1").zones(WORK);
        let arming = (armed, free);
        armed_target(
            arming, grabbed, WORK, &halves, BAND, false, false, None, EVERY_SIDE, x, y,
        )
    }

    #[test]
    fn a_drag_drops_only_after_the_pointer_leaves_every_band() {
        let mut armed = false;
        let top = Some(Target::Maximize);
        assert_eq!(
            halves_armed((&mut armed, false), top, 900, 5),
            None,
            "grabbed in the top band"
        );
        assert_eq!(
            halves_armed((&mut armed, false), top, 300, 5),
            None,
            "slid along the top band"
        );
        assert!(!armed, "not armed inside a band");
        assert_eq!(halves_armed((&mut armed, false), top, 900, 500), None);
        assert!(armed, "armed outside the bands");
        assert_eq!(
            halves_armed((&mut armed, false), top, 900, 5),
            Some(Target::Maximize),
            "back in the top band"
        );
    }

    #[test]
    fn a_drag_grabbed_in_the_top_band_slides_along_it_into_a_corner() {
        let mut armed = false;
        let top = Some(Target::Maximize);
        assert_eq!(
            halves_armed((&mut armed, true), top, 200, 8),
            None,
            "the top band's drop"
        );
        assert_eq!(
            halves_armed((&mut armed, true), top, 0, 0),
            Some(Target::Corner { quarter: 0 })
        );
        assert_eq!(
            halves_armed((&mut armed, true), top, 200, 8),
            Some(Target::Maximize),
            "armed from then on"
        );
    }

    #[test]
    fn a_small_move_across_a_corners_edge_in_the_top_band_does_not_arm() {
        let corner = Some(Target::Corner { quarter: 0 });
        let mut armed = false;
        let top = Some(Target::Maximize);
        assert_eq!(
            halves_armed((&mut armed, true), top, 2 * BAND - 4, 10),
            None,
            "into the corner"
        );
        assert!(!armed, "pressed just past the corner's reach");
        assert_eq!(
            halves_armed((&mut armed, true), corner, 2 * BAND + 4, 10),
            None,
            "out of it"
        );
        assert!(!armed, "pressed just inside the corner's reach");
        assert_eq!(
            halves_armed((&mut armed, true), corner, 3 * BAND, 10),
            Some(Target::Maximize),
            "a band clear of the corner"
        );
    }

    #[test]
    fn a_slide_along_a_side_shorter_than_six_bands_arms_at_its_middle() {
        let band = 100;
        let work = Rect::new(0, 0, 600, 600);
        let halves = zl("1|1").zones(work);
        let top_left = Some(Target::Corner { quarter: 0 });
        let at = |armed: &mut bool, x: i32, y: i32| {
            armed_target(
                (armed, false),
                top_left,
                work,
                &halves,
                band,
                false,
                false,
                None,
                EVERY_SIDE,
                x,
                y,
            )
        };
        let mut armed = false;
        assert_eq!(at(&mut armed, 10, 250), None, "off the side's middle");
        assert!(!armed);
        assert_eq!(at(&mut armed, 10, 300), Some(Target::Zone { zone: 0 }));
        let mut armed = false;
        assert_eq!(at(&mut armed, 300, 10), Some(Target::Maximize));
    }

    #[test]
    fn a_frame_wider_than_the_work_area_is_drawn_out_to_its_left_edge_under_the_pointer() {
        let work = Rect::new(0, 0, 1024, 738);
        assert_eq!(drawn_out_x(100, 1200, work, EVERY_SIDE, 900), 0);
        assert_eq!(
            drawn_out_x(100, 1200, work, EVERY_SIDE, 1100),
            0,
            "the pointer past the work area's right edge"
        );
        assert_eq!(
            drawn_out_x(100, 1200, work, Edges::RIGHT, 900),
            -176,
            "its right edge at the work area's when only the right side is open"
        );
    }

    #[test]
    fn only_a_free_drag_arms_on_the_top_row() {
        let halves = zl("1|1").zones(WORK);
        let at = |free: bool, armed: &mut bool, y: i32| {
            let top = Some(Target::Maximize);
            armed_target(
                (armed, free),
                top,
                WORK,
                &halves,
                BAND,
                false,
                false,
                None,
                EVERY_SIDE,
                900,
                y,
            )
        };
        let mut armed = false;
        assert_eq!(at(true, &mut armed, WORK.y + 10), None, "inside the band");
        assert!(!armed, "not armed below the top row");
        assert_eq!(at(true, &mut armed, WORK.y), Some(Target::Maximize));
        let mut armed = false;
        assert_eq!(
            at(false, &mut armed, WORK.y),
            None,
            "maximized, fullscreen or pressed on the row"
        );
        assert!(!armed);
    }

    #[test]
    fn the_bar_hides_every_drop_under_it_and_the_top_edge_above_it_maximizes() {
        let halves = zl("1|1").zones(WORK);
        let bar = Some(Rect::new(513, 24, 894, 90));
        assert_eq!(
            target_at(WORK, &halves, BAND, true, true, bar, EVERY_SIDE, 900, 80),
            None,
            "no zone under the bar"
        );
        assert_eq!(
            target_at(WORK, &halves, BAND, true, true, None, EVERY_SIDE, 900, 80),
            Some(Target::Zone { zone: 0 }),
            "the zone with no bar"
        );
        assert_eq!(
            target_at(WORK, &halves, BAND, true, true, bar, EVERY_SIDE, 900, 26),
            None,
            "the panel's top rows, in the top band"
        );
        assert_eq!(
            target_at(WORK, &halves, BAND, true, true, bar, EVERY_SIDE, 900, 5),
            Some(Target::Maximize),
            "the top edge above the panel"
        );
    }

    #[test]
    fn a_short_window_is_found_by_its_top_left() {
        let halves = zl("1|1").zones(WORK);
        assert_eq!(zone_of(&halves, halves[1]), Some(1));
        assert_eq!(
            zone_of(&halves, Rect::new(960, 0, 700, 990)),
            Some(1),
            "size limits keep it short"
        );
        assert_eq!(
            zone_of(&halves, Rect::new(961, 0, 700, 990)),
            Some(1),
            "a pixel off"
        );
    }

    #[test]
    fn a_window_is_found_by_the_zone_it_mostly_covers() {
        let z = zl("1|1:2").zones(WORK);
        let off = Rect::new(z[1].x - 11, z[1].y, z[1].width - 5, z[1].height - 7);
        assert_eq!(
            zone_of(&z, off),
            Some(1),
            "a few px off after a moved split"
        );
        let straddle = Rect::new(z[1].x, z[1].bottom() - 450, z[1].width, 1200);
        assert_eq!(zone_of(&z, straddle), None, "under half in each zone");
    }

    #[test]
    fn a_zone_is_taken_by_a_snapped_window_on_a_quarter_of_it_or_more() {
        let q = quarters().zones(WORK);
        let h = zl("1|1").zones(WORK);
        let free = |frames: &[Rect]| -> Vec<usize> {
            (0..q.len())
                .filter(|&i| !zone_taken(q[i], frames))
                .collect()
        };
        assert_eq!(
            free(&[q[0], h[1]]),
            vec![1],
            "a quarter and a half leave the other quarter"
        );
        assert_eq!(free(&[h[0], q[2]]), vec![3], "mirrored");
        assert_eq!(
            free(&[q[0], q[1], h[1]]),
            Vec::<usize>::new(),
            "two quarters and a half"
        );
        assert_eq!(
            free(&[q[0], q[1], q[2], q[3]]),
            Vec::<usize>::new(),
            "all four quarters"
        );
        let over = Rect::new(h[0].x, h[0].y, h[0].width + 6, h[0].height);
        assert_eq!(
            free(&[over]),
            vec![2, 3],
            "a few px past its half takes no right quarter"
        );
        assert!(
            zone_taken(h[1], &[q[2]]),
            "a quarter lies on half of a half"
        );
        let thirds = zl("1|1|1").zones(WORK);
        assert!(
            zone_taken(thirds[1], &[h[1]]),
            "a half on half of the middle third"
        );
        assert!(!zone_taken(h[1], &[]), "no window");
    }

    #[test]
    fn neighbours_touch_and_overlap() {
        let z = zl("1|1:2").zones(WORK);
        assert_eq!(
            neighbour(&z, 0, Dir::Right),
            Some(2),
            "the one holding zone 0's middle row"
        );
        assert_eq!(neighbour(&z, 1, Dir::Left), Some(0));
        assert_eq!(neighbour(&z, 1, Dir::Down), Some(2));
        assert_eq!(neighbour(&z, 2, Dir::Up), Some(1));
        assert_eq!(neighbour(&z, 0, Dir::Left), None);
        assert_eq!(neighbour(&z, 0, Dir::Up), None);
    }

    #[test]
    fn super_arrows_walk_halves() {
        let z = zl("1|1").zones(WORK);
        let step = |at, max, dir| key_step(WORK, &z, at, max, at.is_some(), 500, dir);
        assert_eq!(step(None, false, Dir::Left), KeyStep::Zone(0));
        assert_eq!(step(None, false, Dir::Right), KeyStep::Zone(1));
        assert_eq!(step(Some(0), false, Dir::Right), KeyStep::Zone(1));
        assert_eq!(step(Some(1), false, Dir::Right), KeyStep::NextOutput);
        assert_eq!(step(Some(0), false, Dir::Up), KeyStep::Maximize);
        assert_eq!(step(None, false, Dir::Up), KeyStep::Maximize);
        assert_eq!(step(None, true, Dir::Up), KeyStep::Maximize);
        assert_eq!(step(None, true, Dir::Down), KeyStep::Unmaximize);
        assert_eq!(step(Some(0), false, Dir::Down), KeyStep::Unsnap);
        assert_eq!(
            step(None, false, Dir::Down),
            KeyStep::Minimize,
            "a restored window minimizes"
        );
        assert_eq!(
            key_step(WORK, &z, None, false, true, 500, Dir::Down),
            KeyStep::Unsnap,
            "a snapped window off every zone gets its size from before the snap back"
        );
        assert_eq!(
            step(None, true, Dir::Left),
            KeyStep::Zone(0),
            "out of maximized to the left half"
        );
    }

    #[test]
    fn super_arrows_walk_thirds_and_quarters() {
        let t = zl("1|1|1").zones(WORK);
        assert_eq!(
            key_step(WORK, &t, Some(0), false, true, 500, Dir::Right),
            KeyStep::Zone(1)
        );
        assert_eq!(
            key_step(WORK, &t, Some(1), false, true, 500, Dir::Right),
            KeyStep::Zone(2)
        );
        assert_eq!(
            key_step(WORK, &t, Some(2), false, true, 500, Dir::Right),
            KeyStep::NextOutput
        );
        assert_eq!(
            key_step(WORK, &t, Some(1), false, true, 500, Dir::Left),
            KeyStep::Zone(0)
        );
        let q = zl("1:2|1:2").zones(WORK);
        assert_eq!(
            key_step(WORK, &q, Some(1), false, true, 700, Dir::Up),
            KeyStep::Zone(0)
        );
        assert_eq!(
            key_step(WORK, &q, Some(0), false, true, 200, Dir::Down),
            KeyStep::Zone(1)
        );
        assert_eq!(
            key_step(WORK, &q, Some(0), false, true, 200, Dir::Up),
            KeyStep::Maximize
        );
        assert_eq!(
            key_step(WORK, &q, Some(1), false, true, 700, Dir::Down),
            KeyStep::Unsnap
        );
        assert_eq!(
            key_step(WORK, &q, Some(3), false, true, 700, Dir::Left),
            KeyStep::Zone(1)
        );
        assert_eq!(
            key_step(WORK, &q, None, false, false, 700, Dir::Right),
            KeyStep::Zone(3),
            "its row on the right edge"
        );
    }

    fn arr(group: u64, layout: &str, members: &[(usize, WindowId)]) -> Arrangement {
        Arrangement {
            group,
            output: "DP-1".into(),
            layout: zl(layout),
            members: members.to_vec(),
        }
    }

    #[test]
    fn recents_update_a_group_merge_twins_and_keep_eight() {
        let (a, b, c) = (WindowId::next(), WindowId::next(), WindowId::next());
        let mut r = Recents::default();
        r.record(arr(1, "1|1", &[(0, a)]));
        r.record(arr(1, "1|1", &[(0, a), (1, b)]));
        assert_eq!(r.iter().count(), 1, "the group's entry is updated");
        r.record(arr(2, "1|1", &[(1, b), (0, a)]));
        assert_eq!(r.iter().count(), 1, "the same layout and members merge");
        assert_eq!(r.iter().next().unwrap().group, 2, "most recent first");
        r.record(arr(3, "2|1", &[(0, c)]));
        assert_eq!(r.iter().next().unwrap().group, 3);
        for g in 10..20 {
            r.record(arr(g, "1|1|1", &[(0, WindowId::next())]));
        }
        assert_eq!(r.iter().count(), RECENTS_MAX);
        let kept: Vec<u64> = r.iter().map(|a| a.group).collect();
        assert_eq!(kept, (12..20).rev().collect::<Vec<_>>(), "the oldest go");
    }

    #[test]
    fn a_closed_window_leaves_every_entry() {
        let (a, b) = (WindowId::next(), WindowId::next());
        let mut r = Recents::default();
        r.record(arr(1, "1|1", &[(0, a), (1, b)]));
        r.record(arr(2, "2|1", &[(0, a)]));
        r.forget_window(a);
        let left: Vec<_> = r.iter().map(|x| x.members.clone()).collect();
        assert_eq!(left, vec![vec![(1, b)]], "the entry left empty goes");
    }

    #[test]
    fn a_suggestion_needs_an_open_member_and_a_free_zone() {
        let (a, b, me, shut) = (
            WindowId::next(),
            WindowId::next(),
            WindowId::next(),
            WindowId::next(),
        );
        let mut r = Recents::default();
        r.record(arr(1, "1|1", &[(0, a), (1, b)]));
        r.record(arr(2, "1|1:2", &[(0, a), (2, me)]));
        r.record(arr(3, "2|1", &[(0, shut)]));
        let open = |w: WindowId| w != shut;
        let s = r.suggestions("DP-1", me, open);
        assert_eq!(
            s.len(),
            1,
            "halves are full; the shut window's entry has nobody open"
        );
        assert_eq!(s[0].layout, zl("1|1:2"));
        assert_eq!(
            s[0].filled,
            vec![(0, a)],
            "the window being snapped is left out"
        );
        assert_eq!(s[0].free(), vec![1, 2]);
        assert!(
            r.suggestions("HDMI-A-1", me, open).is_empty(),
            "another output's"
        );
    }

    #[test]
    fn a_closed_member_leaves_the_suggestion() {
        let (a, b, me) = (WindowId::next(), WindowId::next(), WindowId::next());
        let mut r = Recents::default();
        r.record(Arrangement {
            group: 1,
            output: "DP-1".into(),
            layout: zl("1:2|1:2"),
            members: vec![(0, a), (1, b)],
        });
        let s = r.suggestions("DP-1", me, |w| w != b);
        assert_eq!(s[0].filled, vec![(0, a)]);
        assert_eq!(s[0].free(), vec![1, 2, 3]);
    }
}
