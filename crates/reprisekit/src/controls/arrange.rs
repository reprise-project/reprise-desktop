use crate::access::{self, Tree, accesskit};
use crate::classic::widgets::draw_focus_ring;
use crate::look::widgets::draw_field_frame;
use crate::look::{Paint, panel};
use crate::raster::{Canvas, EdgeStyle, Rect};
use crate::schemes::is_high_contrast;
use crate::text::{Align, TextRenderer};
use crate::theme::Theme;
use accesskit::{NodeId, Role};

const FILL: f64 = 0.75;
/// Well px within which a dragged tile's edge lines up with a neighbour's.
const SNAP_PX: f64 = 8.0;
pub const BADGE: i32 = 200;
/// Px kept clear each side of a badge's label.
const BADGE_PAD: i32 = 16;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tile {
    pub number: u32,
    pub name: String,
    /// Place and logical size in the compositor's layout.
    pub pos: (i32, i32),
    pub size: (i32, i32),
}

impl Tile {
    pub fn rect(&self) -> Rect {
        Rect::new(self.pos.0, self.pos.1, self.size.0, self.size.1)
    }
}

/// Maps layout coordinates into the well: `x * scale + ox`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit {
    pub scale: f64,
    pub ox: f64,
    pub oy: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Held {
    tile: usize,
    /// Where the press landed, in form coordinates.
    from: (i32, i32),
    start: (i32, i32),
    /// The press's fit, kept so the well does not zoom while a tile moves.
    fit: Fit,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Arrange {
    pub tiles: Vec<Tile>,
    pub selected: usize,
    pub enabled: bool,
    held: Option<Held>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    pub frame: Rect,
    pub inner: Rect,
    pub fit: Fit,
}

fn overlaps(a: Rect, b: Rect) -> bool {
    a.x < b.right() && b.x < a.right() && a.y < b.bottom() && b.y < a.bottom()
}

pub fn touches(a: Rect, b: Rect) -> bool {
    if overlaps(a, b) {
        return false;
    }
    let side = (a.right() == b.x || b.right() == a.x) && a.y < b.bottom() && b.y < a.bottom();
    let flat = (a.bottom() == b.y || b.bottom() == a.y) && a.x < b.right() && b.x < a.right();
    side || flat
}

pub fn whole(tiles: &[Tile]) -> bool {
    let r: Vec<Rect> = tiles.iter().map(Tile::rect).collect();
    for i in 0..r.len() {
        for j in i + 1..r.len() {
            if overlaps(r[i], r[j]) {
                return false;
            }
        }
    }
    let mut seen = vec![false; r.len()];
    let mut stack: Vec<usize> = (!r.is_empty()).then_some(0).into_iter().collect();
    while let Some(i) = stack.pop() {
        if std::mem::replace(&mut seen[i], true) {
            continue;
        }
        stack.extend((0..r.len()).filter(|&j| !seen[j] && touches(r[i], r[j])));
    }
    seen.iter().all(|s| *s)
}

fn bounds(tiles: &[Tile]) -> Option<Rect> {
    tiles.iter().map(Tile::rect).reduce(|a, b| a.union(&b))
}

fn align(v: i32, to: &[i32], snap: i32) -> i32 {
    to.iter()
        .copied()
        .filter(|t| (t - v).abs() <= snap)
        .min_by_key(|t| (t - v).abs())
        .unwrap_or(v)
}

/// Left of, right of, above and below `o` for a tile of `size`: `y` places the
/// first two, `x` the last two.
fn beside(o: Rect, (w, h): (i32, i32), x: i32, y: i32) -> [(i32, i32); 4] {
    [(o.x - w, y), (o.right(), y), (x, o.y - h), (x, o.bottom())]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    Left,
    Right,
    Up,
    Down,
}

/// The next place in `dir` for a tile of `size` at `from` among `others`: against an
/// edge, lined up with it or keeping `from`'s offset, overlapping none. A place
/// straight along `dir` comes first, then the least sideways shift, then the nearest.
pub fn shove(others: &[Rect], size: (i32, i32), from: (i32, i32), dir: Dir) -> Option<(i32, i32)> {
    let (w, h) = size;
    let mut best: Option<((i32, i32), (i32, i32))> = None;
    for o in others {
        for x in [o.x, o.right() - w, from.0] {
            for y in [o.y, o.bottom() - h, from.1] {
                for at in beside(*o, size, x, y) {
                    let (dx, dy) = (at.0 - from.0, at.1 - from.1);
                    let (ahead, side) = match dir {
                        Dir::Left => (-dx, dy),
                        Dir::Right => (dx, dy),
                        Dir::Up => (-dy, dx),
                        Dir::Down => (dy, dx),
                    };
                    let r = Rect::new(at.0, at.1, w, h);
                    if ahead <= 0 || !touches(r, *o) || others.iter().any(|q| overlaps(r, *q)) {
                        continue;
                    }
                    let rank = (side.abs(), ahead);
                    if best.is_none_or(|(_, b)| rank < b) {
                        best = Some((at, rank));
                    }
                }
            }
        }
    }
    best.map(|(at, _)| at)
}

pub fn snap(others: &[Rect], size: (i32, i32), want: (i32, i32), snap: i32) -> Option<(i32, i32)> {
    let (w, h) = size;
    let mut best: Option<((i32, i32), i64)> = None;
    for o in others {
        let y = align(
            want.1.clamp(o.y - h + 1, o.bottom() - 1),
            &[o.y, o.bottom() - h],
            snap,
        );
        let x = align(
            want.0.clamp(o.x - w + 1, o.right() - 1),
            &[o.x, o.right() - w],
            snap,
        );
        for at in beside(*o, size, x, y) {
            let r = Rect::new(at.0, at.1, w, h);
            if others.iter().any(|q| overlaps(r, *q)) {
                continue;
            }
            let d = i64::from(at.0 - want.0).pow(2) + i64::from(at.1 - want.1).pow(2);
            if best.is_none_or(|(_, bd)| d < bd) {
                best = Some((at, d));
            }
        }
    }
    best.map(|(at, _)| at)
}

/// Start of a tile of `len` along an edge shared with a neighbour spanning `was`, now `now`:
/// lined up at the start as before, else the end, else the old offset while it still touches.
fn line_up(child: (i32, i32), was: (i32, i32), now: (i32, i32), len: i32) -> i32 {
    if child.0 == was.0 {
        return now.0;
    }
    if child.1 == was.1 {
        return now.1 - len;
    }
    let v = now.0 + child.0 - was.0;
    if v >= now.1 || v + len <= now.0 {
        now.0
    } else {
        v
    }
}

/// `r` with its axes swapped, so one solver serves both.
fn turned(r: Rect) -> Rect {
    Rect::new(r.y, r.x, r.height, r.width)
}

/// Whether the spans `a` and `b` share a stretch.
fn spans_meet(a: (i32, i32), b: (i32, i32)) -> bool {
    a.0 < b.1 && b.0 < a.1
}

/// The pairs (i, j) of `old` that lie side by side, `i` left of `j`.
fn left_of(old: &[Rect]) -> Vec<(usize, usize)> {
    let n = old.len();
    let mut pairs = Vec::new();
    for i in 0..n {
        for j in 0..n {
            let (a, b) = (old[i], old[j]);
            if i != j && spans_meet((a.y, a.bottom()), (b.y, b.bottom())) && a.right() <= b.x {
                pairs.push((i, j));
            }
        }
    }
    pairs
}

/// Each tile's x at its new width, taken left to right by the pairs of [`left_of`] and `extra`
/// (None when they loop): against the farthest tile on its left if it touched one there, else
/// lined up with a placed tile above or below, preferring one it meets in `across`, else as was.
fn solve_axis(
    old: &[Rect],
    widths: &[i32],
    anchor: usize,
    extra: &[(usize, usize)],
    across: Option<(&[i32], &[i32])>,
) -> Option<Vec<i32>> {
    let n = old.len();
    let pairs: Vec<(usize, usize)> = left_of(old)
        .into_iter()
        .chain(extra.iter().copied())
        .collect();
    let meet = |c: usize, p: usize| {
        across.is_some_and(|(at, len)| at[c] == at[p] + len[p] || at[c] + len[c] == at[p])
    };
    let stacked = |a: Rect, b: Rect| touches(a, b) && a.right() != b.x && b.right() != a.x;
    let mut done = vec![false; n];
    let mut x = vec![0; n];
    for _ in 0..n {
        let ready = (0..n).filter(|&j| !done[j] && pairs.iter().all(|&(i, b)| b != j || done[i]));
        let fed = |j: usize| {
            pairs
                .iter()
                .any(|&(i, b)| b == j && touches(old[i], old[j]))
        };
        let held = |j: usize| (0..n).any(|p| done[p] && stacked(old[j], old[p]));
        let j = ready.min_by_key(|&j| (j != anchor, !fed(j), !held(j)))?;
        let reach = (pairs.iter().filter(|p| p.1 == j))
            .map(|&(i, _)| x[i] + widths[i])
            .max();
        let base = match reach {
            Some(r) if fed(j) => r,
            _ if j == anchor => old[j].x,
            _ => (0..n)
                .filter(|&p| done[p] && stacked(old[j], old[p]))
                .min_by_key(|&p| !meet(j, p))
                .map_or(old[j].x, |p| {
                    line_up(
                        (old[j].x, old[j].right()),
                        (old[p].x, old[p].right()),
                        (x[p], x[p] + widths[p]),
                        widths[j],
                    )
                }),
        };
        x[j] = reach.map_or(base, |r| base.max(r));
        done[j] = true;
    }
    Some(x)
}

/// Which of `rects` join `from` through touching edges.
fn joined(rects: &[Rect], from: usize) -> Vec<bool> {
    let mut seen = vec![false; rects.len()];
    let mut stack = vec![from];
    while let Some(i) = stack.pop() {
        if std::mem::replace(&mut seen[i], true) {
            continue;
        }
        stack.extend((0..rects.len()).filter(|&j| !seen[j] && touches(rects[i], rects[j])));
    }
    seen
}

/// Whether `now` keeps the order every pair of `old` had side by side or one above the other.
fn kept(old: &[Rect], now: &[Rect]) -> bool {
    let (rows, cols) = (
        left_of(old),
        left_of(&old.iter().map(|r| turned(*r)).collect::<Vec<_>>()),
    );
    rows.iter().all(|&(i, j)| now[i].right() <= now[j].x)
        && cols.iter().all(|&(i, j)| now[i].bottom() <= now[j].y)
}

/// The shortest move of the tiles `part` marks that sets one flush against a tile it lay beside,
/// lined up as before, and joins more tiles to `anchor`, keeping every order and overlapping none.
fn rejoin(old: &[Rect], now: &[Rect], part: &[bool], anchor: usize) -> Option<(i32, i32)> {
    let n = old.len();
    let held = |rects: &[Rect]| joined(rects, anchor).iter().filter(|j| **j).count();
    let was = held(now);
    let mut best: Option<(i32, (i32, i32))> = None;
    for j in (0..n).filter(|&j| part[j]) {
        for i in (0..n).filter(|&i| !part[i]) {
            let (o, p, a, b) = (old[j], old[i], now[j], now[i]);
            let along = |o0: i32, p0: i32, a0: i32, a1: i32, b0: i32, b1: i32| {
                [b0 - a0, b1 - a1, b0 + o0 - p0 - a0]
            };
            let mut moves = Vec::new();
            if spans_meet((o.y, o.bottom()), (p.y, p.bottom())) {
                let dx = if o.x < p.x {
                    b.x - a.right()
                } else {
                    b.right() - a.x
                };
                let dys = along(o.y, p.y, a.y, a.bottom(), b.y, b.bottom());
                moves.extend(dys.map(|dy| (dx, dy)));
            }
            if spans_meet((o.x, o.right()), (p.x, p.right())) {
                let dy = if o.y < p.y {
                    b.y - a.bottom()
                } else {
                    b.bottom() - a.y
                };
                let dxs = along(o.x, p.x, a.x, a.right(), b.x, b.right());
                moves.extend(dxs.map(|dx| (dx, dy)));
            }
            for (dx, dy) in moves {
                let moved: Vec<Rect> = (0..n)
                    .map(|t| {
                        let r = now[t];
                        if part[t] {
                            Rect::new(r.x + dx, r.y + dy, r.width, r.height)
                        } else {
                            r
                        }
                    })
                    .collect();
                let clear = (0..n)
                    .all(|t| !part[t] || (0..n).all(|u| part[u] || !overlaps(moved[t], moved[u])));
                let met = held(&moved) > was;
                let cost = dx.abs() + dy.abs();
                if clear && met && kept(old, &moved) && best.is_none_or(|(c, _)| cost < c) {
                    best = Some((cost, (dx, dy)));
                }
            }
        }
    }
    best.map(|(_, m)| m)
}

/// Lays `tiles` (new sizes) out again from `before` (a whole layout) keeping every side-by-side and
/// above-below order; `anchor` stays put unless an output ended left of or above it.
pub fn resize(before: &[Tile], tiles: &mut [Tile], anchor: usize) {
    let n = tiles.len();
    debug_assert!(
        anchor < n && before.len() == n,
        "resize takes the same tiles twice"
    );
    if anchor >= n || before.len() != n {
        if n > 0 {
            settle(tiles, anchor.min(n - 1));
        }
        return;
    }
    let old: Vec<Rect> = before.iter().map(Tile::rect).collect();
    let across: Vec<Rect> = old.iter().map(|r| turned(*r)).collect();
    let (widths, heights): (Vec<i32>, Vec<i32>) = tiles.iter().map(|t| t.size).unzip();
    let (mut extra_x, mut extra_y) = (Vec::new(), Vec::new());
    let mut placed = None;
    for _ in 0..n * n + 1 {
        let Some((xs, ys)) = (|| {
            let mut xs = solve_axis(&old, &widths, anchor, &extra_x, None)?;
            let mut ys = solve_axis(&across, &heights, anchor, &extra_y, Some((&xs, &widths)))?;
            for _ in 0..2 {
                xs = solve_axis(&old, &widths, anchor, &extra_x, Some((&ys, &heights)))?;
                ys = solve_axis(&across, &heights, anchor, &extra_y, Some((&xs, &widths)))?;
            }
            Some((xs, ys))
        })() else {
            break;
        };
        let now: Vec<Rect> = (0..n)
            .map(|i| Rect::new(xs[i], ys[i], widths[i], heights[i]))
            .collect();
        let clash = (0..n)
            .flat_map(|i| (i + 1..n).map(move |j| (i, j)))
            .find(|&(i, j)| overlaps(now[i], now[j]));
        let Some((i, j)) = clash else {
            placed = Some(now);
            break;
        };
        let apart = |a: usize, b: usize| (old[a].right() <= old[b].x, old[a].bottom() <= old[b].y);
        let ((ix, iy), (jx, jy)) = (apart(i, j), apart(j, i));
        if !(ix || jx) || !(iy || jy) {
            break;
        }
        let (a, b) = if ix { (i, j) } else { (j, i) };
        let (c, d) = if iy { (i, j) } else { (j, i) };
        if now[a].right() - now[b].x <= now[c].bottom() - now[d].y {
            extra_x.push((a, b));
        } else {
            extra_y.push((c, d));
        }
    }
    for _ in 0..n {
        let Some(now) = placed.as_mut() else {
            break;
        };
        let main = joined(now, anchor);
        let Some(cut) = (0..n).find(|&t| !main[t]) else {
            break;
        };
        let part = joined(now, cut);
        let order = (0..n)
            .filter(|&t| part[t])
            .chain((0..n).filter(|&t| !part[t]));
        let alone = order.map(|t| (0..n).map(|u| u == t).collect());
        let moved = std::iter::once(part.clone())
            .chain(alone)
            .find_map(|p: Vec<bool>| rejoin(&old, now, &p, anchor).map(|m| (p, m)));
        let Some((part, (dx, dy))) = moved else {
            placed = None;
            break;
        };
        for (r, _) in now.iter_mut().zip(&part).filter(|(_, p)| **p) {
            *r = Rect::new(r.x + dx, r.y + dy, r.width, r.height);
        }
    }
    let placed = placed.filter(|now| joined(now, anchor).iter().all(|j| *j));
    if let Some(now) = placed {
        for (t, r) in tiles.iter_mut().zip(&now) {
            t.pos = (r.x, r.y);
        }
        if let (Some(was), Some(now)) = (bounds(before), bounds(tiles)) {
            for t in tiles.iter_mut() {
                t.pos = (t.pos.0 + was.x - now.x, t.pos.1 + was.y - now.y);
            }
        }
        return;
    }
    let sizes: Vec<_> = tiles.iter().map(|t| t.size).collect();
    log::warn!(
        "resize could not keep the order of {n} outputs, settling instead: {before:?} anchor {anchor} sizes {sizes:?}"
    );
    debug_assert!(
        false,
        "resize could not keep the order of {before:?} anchor {anchor} sizes {sizes:?}"
    );
    for (t, b) in tiles.iter_mut().zip(before) {
        t.pos = b.pos;
    }
    settle(tiles, anchor);
}

/// Snaps the tiles out from `fixed` so each touches one placed before it and overlaps none,
/// then moves the layout to the origin. A copy (a tile at a placed tile's top-left) stays.
pub fn settle(tiles: &mut [Tile], fixed: usize) {
    if fixed >= tiles.len() {
        return;
    }
    let mut placed = vec![fixed];
    let mut left: Vec<usize> = (0..tiles.len()).filter(|&i| i != fixed).collect();
    while !left.is_empty() {
        let rects: Vec<Rect> = placed.iter().map(|&i| tiles[i].rect()).collect();
        let fine = left.iter().position(|&i| {
            let r = tiles[i].rect();
            rects.iter().any(|p| (p.x, p.y) == (r.x, r.y))
                || rects.iter().any(|p| touches(r, *p)) && !rects.iter().any(|p| overlaps(r, *p))
        });
        let k = fine.unwrap_or_else(|| {
            let gap = |i: usize| {
                let r = tiles[i].rect();
                rects
                    .iter()
                    .map(|p| {
                        let dx = (p.x - r.right()).max(r.x - p.right()).max(0);
                        let dy = (p.y - r.bottom()).max(r.y - p.bottom()).max(0);
                        i64::from(dx).pow(2) + i64::from(dy).pow(2)
                    })
                    .min()
                    .unwrap_or(0)
            };
            (0..left.len())
                .min_by_key(|&j| gap(left[j]))
                .expect("left is not empty")
        });
        let i = left.remove(k);
        if fine.is_none()
            && let Some(at) = snap(&rects, tiles[i].size, tiles[i].pos, 0)
        {
            tiles[i].pos = at;
        }
        placed.push(i);
    }
    if let Some(b) = bounds(tiles) {
        for t in tiles.iter_mut() {
            t.pos = (t.pos.0 - b.x, t.pos.1 - b.y);
        }
    }
}

fn fit(tiles: &[Tile], inner: Rect) -> Fit {
    let Some(b) = bounds(tiles).filter(|b| b.width > 0 && b.height > 0) else {
        return Fit {
            scale: 1.0,
            ox: f64::from(inner.x),
            oy: f64::from(inner.y),
        };
    };
    let scale = (f64::from(inner.width) * FILL / f64::from(b.width))
        .min(f64::from(inner.height) * FILL / f64::from(b.height));
    let cx = f64::from(inner.x) + f64::from(inner.width) / 2.0;
    let cy = f64::from(inner.y) + f64::from(inner.height) / 2.0;
    Fit {
        scale,
        ox: cx - (f64::from(b.x) + f64::from(b.width) / 2.0) * scale,
        oy: cy - (f64::from(b.y) + f64::from(b.height) / 2.0) * scale,
    }
}

pub fn layout(r: Rect, a: &Arrange) -> Layout {
    let inner = r.inset(2);
    Layout {
        frame: r,
        inner,
        fit: a.held.map_or_else(|| fit(&a.tiles, inner), |h| h.fit),
    }
}

impl Arrange {
    pub fn new(tiles: Vec<Tile>, selected: usize) -> Arrange {
        let selected = selected.min(tiles.len().saturating_sub(1));
        Arrange {
            tiles,
            selected,
            enabled: true,
            held: None,
        }
    }

    pub fn tile_rect(&self, lay: &Layout, k: usize) -> Rect {
        let Some(t) = self.tiles.get(k) else {
            return Rect::default();
        };
        let f = lay.fit;
        let x0 = (f64::from(t.pos.0) * f.scale + f.ox).round() as i32;
        let y0 = (f64::from(t.pos.1) * f.scale + f.oy).round() as i32;
        let x1 = (f64::from(t.pos.0 + t.size.0) * f.scale + f.ox).round() as i32;
        let y1 = (f64::from(t.pos.1 + t.size.1) * f.scale + f.oy).round() as i32;
        Rect::new(x0, y0, (x1 - x0).max(1), (y1 - y0).max(1))
    }

    pub fn hit(&self, lay: &Layout, x: i32, y: i32) -> Option<usize> {
        if !lay.inner.contains(x, y) {
            return None;
        }
        let picked = std::iter::once(self.selected).filter(|&k| k < self.tiles.len());
        picked
            .chain((0..self.tiles.len()).rev())
            .find(|&k| self.tile_rect(lay, k).contains(x, y))
    }

    pub fn press(&mut self, lay: &Layout, k: usize, x: i32, y: i32) {
        if k >= self.tiles.len() {
            return;
        }
        self.selected = k;
        self.held = Some(Held {
            tile: k,
            from: (x, y),
            start: self.tiles[k].pos,
            fit: lay.fit,
        });
    }

    pub fn holding(&self) -> bool {
        self.held.is_some()
    }

    pub fn drag(&mut self, x: i32, y: i32) -> bool {
        let Some(h) = self.held else {
            return false;
        };
        let s = h.fit.scale.max(1e-6);
        let want = (
            h.start.0 + (f64::from(x - h.from.0) / s).round() as i32,
            h.start.1 + (f64::from(y - h.from.1) / s).round() as i32,
        );
        let copies = self.copies_of(h.tile);
        let (others, size) = self.around(&copies);
        let to = match snap(&others, size, want, (SNAP_PX / s).round() as i32) {
            Some(at) if self.reaches(&copies, &others, at) => at,
            Some(_) => self.tiles[h.tile].pos,
            None => h.start,
        };
        let moved = self.tiles[h.tile].pos != to;
        self.place(&copies, to);
        moved
    }

    /// Lets go of the held tile, settling the layout if it moved. True either way: the
    /// press picked a tile.
    pub fn drop_held(&mut self) -> bool {
        let Some(h) = self.held.take() else {
            return false;
        };
        if self.tiles[h.tile].pos != h.start {
            settle(&mut self.tiles, h.tile);
        }
        true
    }

    pub fn cancel_held(&mut self) {
        if let Some(h) = self.held.take() {
            let copies = self.copies_of(h.tile);
            self.place(&copies, h.start);
        }
    }

    /// Move the picked tile and its copies to their next place in `dir` ([`shove`]),
    /// settling the rest around them as a drop does. False when nothing lies that way.
    pub fn shove(&mut self, dir: Dir) -> bool {
        let k = self.selected;
        if self.held.is_some() || k >= self.tiles.len() {
            return false;
        }
        let copies = self.copies_of(k);
        let (others, size) = self.around(&copies);
        let Some(to) = shove(&others, size, self.tiles[k].pos, dir) else {
            return false;
        };
        self.place(&copies, to);
        settle(&mut self.tiles, k);
        true
    }

    /// Tile `k` and every tile at its top-left, which move as one.
    fn copies_of(&self, k: usize) -> Vec<usize> {
        let at = self.tiles[k].pos;
        (0..self.tiles.len())
            .filter(|&i| self.tiles[i].pos == at)
            .collect()
    }

    /// The rects of the tiles outside `copies`, and the size the copies cover together.
    fn around(&self, copies: &[usize]) -> (Vec<Rect>, (i32, i32)) {
        let others = (self.tiles.iter().enumerate())
            .filter(|(i, _)| !copies.contains(i))
            .map(|(_, t)| t.rect())
            .collect();
        let size = copies
            .iter()
            .map(|&i| self.tiles[i].size)
            .fold((0, 0), |a, b| (a.0.max(b.0), a.1.max(b.1)));
        (others, size)
    }

    /// Whether one of `copies` at `at` touches one of `others`. Copies of different sizes snap
    /// as their bounding box, whose corner may touch a tile no copy covers.
    fn reaches(&self, copies: &[usize], others: &[Rect], at: (i32, i32)) -> bool {
        copies.iter().any(|&i| {
            let (w, h) = self.tiles[i].size;
            (others.iter()).any(|o| touches(Rect::new(at.0, at.1, w, h), *o))
        })
    }

    fn place(&mut self, copies: &[usize], at: (i32, i32)) {
        for &i in copies {
            self.tiles[i].pos = at;
        }
    }

    /// The tiles grouped by top-left, in tile order: tiles at one top-left are copies showing
    /// one desktop, drawn as one tile.
    pub fn copies(&self) -> Vec<Vec<usize>> {
        let mut groups: Vec<Vec<usize>> = Vec::new();
        for (k, t) in self.tiles.iter().enumerate() {
            match groups.iter_mut().find(|g| self.tiles[g[0]].pos == t.pos) {
                Some(g) => g.push(k),
                None => groups.push(vec![k]),
            }
        }
        groups
    }

    /// The rect group `g` of [`Arrange::copies`] is drawn in: the union of its tiles.
    fn group_rect(&self, lay: &Layout, g: &[usize]) -> Rect {
        (g.iter().map(|&k| self.tile_rect(lay, k)))
            .reduce(|a, b| a.union(&b))
            .unwrap_or_default()
    }

    pub fn step(&mut self, key: Step) -> bool {
        let n = self.tiles.len();
        if n == 0 {
            return false;
        }
        let to = match key {
            Step::Back => self.selected.saturating_sub(1),
            Step::Forward => (self.selected + 1).min(n - 1),
            Step::First => 0,
            Step::Last => n - 1,
        };
        let moved = to != self.selected;
        self.selected = to;
        moved
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Back,
    Forward,
    First,
    Last,
}

pub fn draw(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    a: &Arrange,
    lay: &Layout,
    cue: bool,
    px: u32,
) {
    let Paint { cs, s, .. } = *p;
    let well = lay.frame.scaled(s);
    c.fill_rect(well, cs.button_shadow);
    draw_field_frame(c, p, well, cs.button_shadow);
    let clip = lay.inner.scaled(s);
    let (picked, mut order): (Vec<_>, Vec<_>) =
        (a.copies().into_iter()).partition(|g| g.contains(&a.selected));
    order.extend(picked);
    let least = (order.iter())
        .map(|g| {
            let r = a.group_rect(lay, g).scaled(s);
            r.width.min(r.height).max(0) as u32
        })
        .min()
        .unwrap_or(0);
    let size = (px * 2).min(least * 3 / 5).max(1);
    // A High Contrast scheme's frame colour is its desktop's: a line in the number's ink instead,
    // and the picked monitor filled.
    let flat = is_high_contrast(cs);
    c.with_clip(clip, |c| {
        for g in order {
            let r = a.group_rect(lay, &g).scaled(s);
            let picked = g.contains(&a.selected);
            let (fill, ink) = match (a.enabled, flat && picked) {
                (true, true) => (cs.hilight, cs.hilight_text),
                (true, false) => (cs.background, cs.desktop_text),
                (false, _) => (cs.button_face, cs.gray_text),
            };
            let line = match flat {
                true if a.enabled => cs.desktop_text,
                true => cs.gray_text,
                false if picked && a.enabled => cs.hilight,
                false => cs.window_frame,
            };
            let t = if picked { 2 * s } else { s };
            c.fill_rect(r, line);
            c.fill_rect(r.inset(t), fill);
            let numbers: Vec<String> = g.iter().map(|&k| a.tiles[k].number.to_string()).collect();
            text.draw(c, r, &numbers.join(" | "), true, ink, Align::Center, size);
            if picked && cue {
                draw_focus_ring(c, r.inset(t + s), s, cs.hilight_text);
            }
        }
    });
}

pub fn access(
    a: &Arrange,
    lay: &Layout,
    tree: &mut Tree,
    parent: NodeId,
    key: impl std::hash::Hash + Copy,
) -> NodeId {
    let mut n = access::named(
        Role::ListBox,
        lay.frame,
        &tr!("arrange-monitor-arrangement"),
    );
    access::focusable(&mut n, a.enabled);
    let id = tree.push(parent, (key, "arrange"), n);
    for (k, t) in a.tiles.iter().enumerate() {
        let r = a.tile_rect(lay, k);
        let mut o = access::titled(Role::ListBoxOption, r, &format!("{}. {}", t.number, t.name));
        o.set_selected(a.selected == k);
        o.set_description(format!("At {}, {}", t.pos.0, t.pos.1));
        tree.push(id, (key, k), o);
    }
    id
}

/// Identify's number for an output, or the numbers of copies showing one box joined as the well
/// joins them: a raised box, or under glass a glass panel whose canvas reaches
/// [`panel::margin`] past the badge. A label too wide for the badge is drawn smaller.
pub fn draw_badge(theme: &Theme, text: &TextRenderer, numbers: &[u32]) -> Canvas {
    let p = theme.paint();
    let (cs, s) = (p.cs, p.s);
    let digits: Vec<String> = numbers.iter().map(u32::to_string).collect();
    let digits = digits.join(" | ");
    let full = theme.fonts.size_px * 12;
    let room = (BADGE - 2 * BADGE_PAD) * s;
    let wide = text.measure(&digits, true, full);
    let size = match wide > room {
        true => (i64::from(full) * i64::from(room) / i64::from(wide)).max(1) as u32,
        false => full,
    };
    if let Some((style, spec)) = panel::glass(theme) {
        return panel::draw(style, spec, BADGE, BADGE, s, |c| {
            let b = c.bounds();
            let x = (b.width - text.measure(&digits, true, size)) / 2;
            let baseline = text.baseline(b, true, size).unwrap_or(b.bottom());
            text.draw_run(c, x, baseline, b, &digits, true, panel::ink(&p), size);
        });
    }
    let mut c = Canvas::new((BADGE * s) as u32, (BADGE * s) as u32);
    c.fill_rect(c.bounds(), cs.button_face);
    c.edge_t(c.bounds(), EdgeStyle::WindowRaised, cs, s);
    let b = c.bounds();
    text.draw(
        &mut c,
        b,
        &digits,
        true,
        cs.button_text,
        Align::Center,
        size,
    );
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tile(n: u32, pos: (i32, i32), size: (i32, i32)) -> Tile {
        Tile {
            number: n,
            name: format!("OUT-{n}"),
            pos,
            size,
        }
    }

    fn rects(tiles: &[Tile]) -> Vec<Rect> {
        tiles.iter().map(Tile::rect).collect()
    }

    /// A tile dragged near a neighbour lands against its nearest edge,
    /// its top lined up when within the snap distance, and never inside.
    #[test]
    fn a_dragged_tile_snaps_to_the_nearest_edge_and_lines_up() {
        let a = [Rect::new(0, 0, 1920, 1080)];
        assert_eq!(snap(&a, (1280, 1024), (1950, 20), 50), Some((1920, 0)));
        assert_eq!(snap(&a, (1280, 1024), (1950, 300), 50), Some((1920, 300)));
        assert_eq!(snap(&a, (1280, 1024), (100, 1200), 50), Some((100, 1080)));
        assert_eq!(
            snap(&a, (1280, 1024), (-1300, 40), 50),
            Some((-1280, 56)),
            "bottoms lined up"
        );
        assert_eq!(
            snap(&a, (1280, 1024), (500, 200), 0),
            Some((500, 1080)),
            "dropped inside, it leaves by the nearest edge"
        );
        assert_eq!(
            snap(&a, (1280, 1024), (4000, 1050), 0),
            Some((1920, 1050)),
            "far to the right, it comes back to the edge"
        );
        assert_eq!(snap(&[], (10, 10), (0, 0), 0), None);
    }

    /// With two neighbours a tile never lands overlapping either.
    #[test]
    fn a_snapped_place_overlaps_no_other_tile() {
        let others = [Rect::new(0, 0, 1920, 1080), Rect::new(1920, 0, 1920, 1080)];
        let at = snap(&others, (1920, 1080), (1800, 0), 0).unwrap();
        let r = Rect::new(at.0, at.1, 1920, 1080);
        assert!(others.iter().all(|o| !overlaps(r, *o)), "{at:?}");
        assert!(others.iter().any(|o| touches(r, *o)), "{at:?}");
    }

    #[test]
    fn the_drop_closes_gaps_and_moves_the_layout_to_the_origin() {
        let mut t = vec![
            tile(1, (0, 0), (100, 100)),
            tile(2, (100, 0), (100, 100)),
            tile(3, (200, 0), (100, 100)),
        ];
        t[1].pos = (0, 100);
        settle(&mut t, 1);
        let r = rects(&t);
        assert_eq!(r[0], Rect::new(0, 0, 100, 100), "touching: it stays");
        assert_eq!(r[1], Rect::new(0, 100, 100, 100));
        assert!(
            touches(r[2], r[0]) || touches(r[2], r[1]),
            "the third came back: {:?}",
            r[2]
        );
        for i in 0..3 {
            for j in 0..3 {
                assert!(i == j || !overlaps(r[i], r[j]), "{i} and {j} overlap");
            }
        }
        let mut t = vec![tile(1, (-50, 20), (100, 100)), tile(2, (50, 20), (80, 60))];
        settle(&mut t, 0);
        assert_eq!((t[0].pos, t[1].pos), ((0, 0), (100, 0)));
    }

    #[test]
    fn an_overlap_is_settled_to_an_edge() {
        let mut t = vec![
            tile(1, (0, 0), (2560, 1440)),
            tile(2, (1920, 0), (1920, 1080)),
        ];
        assert!(!whole(&t));
        settle(&mut t, 0);
        assert_eq!(t[1].pos, (2560, 0));
        assert!(whole(&t));
        let apart = [tile(1, (0, 0), (10, 10)), tile(2, (11, 0), (10, 10))];
        assert!(!whole(&apart), "a 1 px gap");
        let corner = [tile(1, (0, 0), (10, 10)), tile(2, (10, 10), (10, 10))];
        assert!(!whole(&corner), "corners alone do not join");
        assert!(whole(&[]) && whole(&apart[..1]));
    }

    /// `before` resized to `sizes` around `anchor`: the places, checked whole.
    fn resized(before: &[Tile], sizes: &[(i32, i32)], anchor: usize) -> Vec<(i32, i32)> {
        let mut t = before.to_vec();
        for (t, s) in t.iter_mut().zip(sizes) {
            t.size = *s;
        }
        resize(before, &mut t, anchor);
        assert!(whole(&t), "{t:?}");
        t.iter().map(|t| t.pos).collect()
    }

    #[test]
    fn a_left_output_that_grows_keeps_its_place_and_pushes_its_right_neighbour() {
        let before = [tile(1, (0, 0), (960, 540)), tile(2, (960, 0), (1440, 900))];
        assert_eq!(
            resized(&before, &[(1920, 1080), (1440, 900)], 0),
            [(0, 0), (1920, 0)]
        );
    }

    #[test]
    fn a_left_output_that_shrinks_pulls_its_right_neighbour_in() {
        let before = [
            tile(1, (0, 0), (1920, 1080)),
            tile(2, (1920, 0), (1440, 900)),
        ];
        assert_eq!(
            resized(&before, &[(960, 540), (1440, 900)], 0),
            [(0, 0), (960, 0)]
        );
    }

    #[test]
    fn a_right_output_that_changes_leaves_its_left_neighbour_and_keeps_its_place() {
        let before = [
            tile(1, (0, 0), (1920, 1080)),
            tile(2, (1920, 0), (1440, 900)),
        ];
        assert_eq!(
            resized(&before, &[(1920, 1080), (720, 450)], 1),
            [(0, 0), (1920, 0)]
        );
        assert_eq!(
            resized(&before, &[(1920, 1080), (2880, 1800)], 1),
            [(0, 0), (1920, 0)]
        );
    }

    #[test]
    fn an_output_left_of_the_changed_one_moves_with_its_left_edge() {
        let before = [
            tile(1, (0, 0), (1920, 1080)),
            tile(2, (1920, 0), (1440, 900)),
        ];
        assert_eq!(
            resized(&before, &[(960, 540), (1440, 900)], 1),
            [(0, 0), (960, 0)],
            "it ends against the anchor's left edge, and the layout's corner stays at the origin"
        );
    }

    #[test]
    fn a_bottom_lined_up_neighbour_stays_lined_up_and_the_corner_stays_put() {
        let before = [
            tile(1, (0, 0), (1920, 1080)),
            tile(2, (1920, 180), (1440, 900)),
        ];
        assert_eq!(
            resized(&before, &[(960, 540), (1440, 900)], 0),
            [(0, 360), (960, 0)]
        );
        let offset = [
            tile(1, (0, 0), (1920, 1080)),
            tile(2, (1920, 100), (1280, 720)),
        ];
        assert_eq!(
            resized(&offset, &[(2560, 1440), (1280, 720)], 0),
            [(0, 0), (2560, 100)],
            "an offset along the edge is kept"
        );
        assert_eq!(
            resized(&offset, &[(960, 90), (1280, 720)], 0),
            [(0, 0), (960, 0)],
            "an offset past the shrunk edge lines the tops up"
        );
    }

    #[test]
    fn a_vertical_stack_follows_the_top_outputs_height() {
        let before = [
            tile(1, (0, 0), (1920, 1080)),
            tile(2, (0, 1080), (1440, 900)),
        ];
        assert_eq!(
            resized(&before, &[(960, 540), (1440, 900)], 0),
            [(0, 0), (0, 540)]
        );
        assert_eq!(
            resized(&before, &[(2560, 1440), (1440, 900)], 0),
            [(0, 0), (0, 1440)]
        );
        assert_eq!(
            resized(&before, &[(1920, 1080), (2880, 1800)], 1),
            [(0, 0), (0, 1080)],
            "the lower one grows down"
        );
        let right_lined = [
            tile(1, (0, 0), (1920, 1080)),
            tile(2, (480, 1080), (1440, 900)),
        ];
        assert_eq!(
            resized(&right_lined, &[(1920, 1080), (720, 450)], 1),
            [(0, 0), (1200, 1080)],
            "right edges stay lined up"
        );
        assert_eq!(
            resized(&right_lined, &[(960, 540), (1440, 900)], 0),
            [(480, 0), (0, 540)]
        );
    }

    #[test]
    fn a_row_of_three_keeps_its_order_as_the_middle_one_changes() {
        let before = [
            tile(1, (0, 0), (1920, 1080)),
            tile(2, (1920, 0), (1920, 1080)),
            tile(3, (3840, 0), (1280, 1024)),
        ];
        let sizes = [(1920, 1080), (960, 540), (1280, 1024)];
        assert_eq!(resized(&before, &sizes, 1), [(0, 0), (1920, 0), (2880, 0)]);
        let sizes = [(1920, 1080), (3840, 2160), (1280, 1024)];
        assert_eq!(resized(&before, &sizes, 1), [(0, 0), (1920, 0), (5760, 0)]);
        let sizes = [(960, 540), (1920, 1080), (1280, 1024)];
        assert_eq!(
            resized(&before, &sizes, 0),
            [(0, 0), (960, 0), (2880, 0)],
            "the first one shrinking pulls both in"
        );
    }

    #[test]
    fn a_neighbour_that_would_overlap_is_pushed_on_past_it() {
        let before = [
            tile(1, (0, 0), (1920, 1080)),
            tile(2, (1920, 0), (1920, 1080)),
            tile(3, (0, 1080), (1920, 1080)),
        ];
        assert_eq!(
            resized(&before, &[(960, 540), (1920, 1080), (1920, 1080)], 0),
            [(0, 0), (960, 0), (0, 1080)],
            "below the first it would run under the second, so it goes below that"
        );
    }

    /// Every pair that lay side by side or one above the other in `before` keeps that order in
    /// `after`.
    fn sides_kept(before: &[Tile], after: &[(i32, i32)], sizes: &[(i32, i32)]) {
        let now: Vec<Rect> = (after.iter().zip(sizes))
            .map(|(p, s)| Rect::new(p.0, p.1, s.0, s.1))
            .collect();
        for i in 0..before.len() {
            for j in 0..before.len() {
                let (a, b) = (before[i].rect(), before[j].rect());
                if spans_meet((a.y, a.bottom()), (b.y, b.bottom())) && a.right() <= b.x {
                    assert!(now[i].right() <= now[j].x, "{i} stays left of {j}: {now:?}");
                }
                if spans_meet((a.x, a.right()), (b.x, b.right())) && a.bottom() <= b.y {
                    assert!(now[i].bottom() <= now[j].y, "{i} stays above {j}: {now:?}");
                }
            }
        }
    }

    /// `before` with each output in turn at half, four thirds and turned, every result whole
    /// with the order kept, and unchanged around each anchor, every place kept.
    fn resizes_keep_order(before: &[Tile]) {
        let places: Vec<_> = before.iter().map(|t| t.pos).collect();
        for anchor in 0..before.len() {
            let (w, h) = before[anchor].size;
            for size in [(w / 2, h / 2), (w * 4 / 3, h * 4 / 3), (h, w)] {
                let mut sizes: Vec<_> = before.iter().map(|t| t.size).collect();
                sizes[anchor] = size;
                let after = resized(before, &sizes, anchor);
                sides_kept(before, &after, &sizes);
            }
            let sizes: Vec<_> = before.iter().map(|t| t.size).collect();
            assert_eq!(resized(before, &sizes, anchor), places, "{before:?}");
        }
    }

    /// `before` with every pair of outputs changed at once, as turning every panel does.
    fn pair_resizes_keep_order(before: &[Tile]) {
        let changes = |(w, h): (i32, i32)| [(w / 2, h / 2), (w * 4 / 3, h * 4 / 3), (h, w)];
        for a in 0..before.len() {
            for b in a + 1..before.len() {
                for sa in changes(before[a].size) {
                    for sb in changes(before[b].size) {
                        let mut sizes: Vec<_> = before.iter().map(|t| t.size).collect();
                        (sizes[a], sizes[b]) = (sa, sb);
                        for anchor in [a, b] {
                            let after = resized(before, &sizes, anchor);
                            sides_kept(before, &after, &sizes);
                        }
                    }
                }
            }
        }
    }

    /// Every order of `0..n`.
    fn orders(n: usize) -> Vec<Vec<usize>> {
        if n == 0 {
            return vec![Vec::new()];
        }
        let mut all = Vec::new();
        for rest in orders(n - 1) {
            for at in 0..n {
                let mut o = rest.clone();
                o.insert(at, n - 1);
                all.push(o);
            }
        }
        all
    }

    #[test]
    fn three_over_one_and_one_over_three_keep_their_rows_in_any_output_order() {
        let wide = |y| tile(0, (0, y), (3840, 1080));
        let row = |y| [0, 1280, 2560].map(|x| tile(0, (x, y), (1280, 1024)));
        let over: Vec<Tile> = [&[wide(1024)][..], &row(0)[..]].concat();
        let under: Vec<Tile> = [&[wide(0)][..], &row(1080)[..]].concat();
        for shape in [over, under] {
            for order in orders(4) {
                let mut t = vec![tile(0, (0, 0), (0, 0)); 4];
                for (from, &to) in order.iter().enumerate() {
                    t[to] = tile(to as u32 + 1, shape[from].pos, shape[from].size);
                }
                resizes_keep_order(&t);
            }
        }
        let t = [
            tile(1, (0, 1024), (3840, 1080)),
            tile(2, (0, 0), (1280, 1024)),
            tile(3, (2560, 0), (1280, 1024)),
            tile(4, (1280, 0), (1280, 1024)),
        ];
        let sizes = [(1920, 540), (1280, 1024), (1280, 1024), (1280, 1024)];
        assert_eq!(
            resized(&t, &sizes, 0),
            [(0, 1024), (0, 0), (2560, 0), (1280, 0)],
            "the row stays in order above the shrunk screen"
        );
    }

    /// Every layout of up to four outputs built by putting each new one against a side of one
    /// already there, start, end or 300 px along, at one of three sizes.
    fn built(n: usize) -> Vec<Vec<Tile>> {
        let sizes = [(1920, 1080), (1280, 1024), (2560, 1440)];
        let mut layouts = vec![vec![tile(1, (0, 0), sizes[0])]];
        let mut seen = std::collections::HashSet::new();
        for k in 1..n {
            let mut next = Vec::new();
            for l in &layouts {
                for e in l.iter().map(Tile::rect) {
                    for (w, h) in sizes {
                        let xs = [e.x, e.right() - w, e.x + 300];
                        let ys = [e.y, e.bottom() - h, e.y + 300];
                        let mut at = Vec::new();
                        for y in ys {
                            at.push((e.right(), y));
                            at.push((e.x - w, y));
                        }
                        for x in xs {
                            at.push((x, e.bottom()));
                            at.push((x, e.y - h));
                        }
                        for pos in at {
                            let r = Rect::new(pos.0, pos.1, w, h);
                            if !touches(r, e) || l.iter().any(|t| overlaps(r, t.rect())) {
                                continue;
                            }
                            let mut grown = l.clone();
                            grown.push(tile(k as u32 + 1, pos, (w, h)));
                            let mut key: Vec<_> = grown.iter().map(|t| (t.pos, t.size)).collect();
                            key.sort();
                            if seen.insert(key) {
                                next.push(grown);
                            }
                        }
                    }
                }
            }
            layouts = next;
        }
        layouts
    }

    #[test]
    fn every_built_layout_keeps_its_order_whichever_output_changes() {
        let mut count = 0;
        for n in 2..=4 {
            for l in built(n) {
                assert!(whole(&l));
                resizes_keep_order(&l);
                count += 1;
            }
        }
        assert!(count > 30_000, "{count} layouts");
    }

    #[test]
    fn every_built_layout_keeps_its_order_when_two_outputs_change_at_once() {
        for n in 2..=3 {
            for l in built(n) {
                pair_resizes_keep_order(&l);
            }
        }
    }

    #[test]
    fn a_grid_stays_a_grid_whichever_output_changes() {
        let before = [
            tile(1, (0, 0), (1920, 1080)),
            tile(2, (1920, 0), (1920, 1080)),
            tile(3, (0, 1080), (1920, 1080)),
            tile(4, (1920, 1080), (1920, 1080)),
        ];
        for anchor in 0..4 {
            for size in [(960, 540), (2560, 1440)] {
                let mut sizes = [(1920, 1080); 4];
                sizes[anchor] = size;
                let after = resized(&before, &sizes, anchor);
                sides_kept(&before, &after, &sizes);
            }
        }
        let shrunk = [(960, 540), (1920, 1080), (1920, 1080), (1920, 1080)];
        assert_eq!(
            resized(&before, &shrunk, 0),
            [(0, 0), (960, 0), (0, 1080), (1920, 1080)],
            "the lower right one takes x from its left neighbour and y from the one above"
        );
        let grown = [(2560, 1440), (1920, 1080), (1920, 1080), (1920, 1080)];
        assert_eq!(
            resized(&before, &grown, 0),
            [(0, 0), (2560, 0), (0, 1440), (1920, 1440)]
        );
    }

    #[test]
    fn an_output_beside_a_tall_one_and_below_another_keeps_both_sides() {
        let before = [
            tile(1, (0, 0), (1920, 1080)),
            tile(2, (1920, 0), (1920, 2160)),
            tile(3, (0, 1080), (1920, 1080)),
        ];
        let sizes = [(960, 540), (1920, 2160), (1920, 1080)];
        let after = resized(&before, &sizes, 0);
        sides_kept(&before, &after, &sizes);
        assert_eq!(
            after,
            [(0, 540), (1920, 0), (0, 1080)],
            "the third stays below the first and left of the tall one, bottoms lined up"
        );
    }

    #[test]
    fn an_output_beside_two_stays_against_the_one_that_kept_its_size() {
        let before = [
            tile(1, (0, 1080), (1920, 1080)),
            tile(2, (1920, 0), (1920, 2160)),
            tile(3, (0, 0), (1440, 1080)),
        ];
        assert_eq!(
            resized(&before, &[(960, 540), (1920, 2160), (1440, 1080)], 0),
            [(0, 1080), (1440, 0), (0, 0)],
            "the tall one stays right of the upper one"
        );
        let turned: Vec<Tile> = (before.iter())
            .map(|t| tile(t.number, (t.pos.1, t.pos.0), (t.size.1, t.size.0)))
            .collect();
        assert_eq!(
            resized(&turned, &[(540, 960), (2160, 1920), (1080, 1440)], 0),
            [(1080, 0), (0, 1440), (0, 0)],
            "the wide one stays below the left one"
        );
    }

    #[test]
    fn unchanged_sizes_leave_every_place() {
        let before = [
            tile(1, (100, 50), (1920, 1080)),
            tile(2, (2020, 300), (1440, 900)),
            tile(3, (580, 1130), (1280, 1024)),
        ];
        let sizes: Vec<_> = before.iter().map(|t| t.size).collect();
        let places: Vec<_> = before.iter().map(|t| t.pos).collect();
        for anchor in 0..3 {
            assert_eq!(resized(&before, &sizes, anchor), places);
        }
    }

    fn well() -> (Arrange, Layout) {
        let a = Arrange::new(
            vec![
                tile(1, (0, 0), (1920, 1080)),
                tile(2, (1920, 0), (1280, 1024)),
            ],
            0,
        );
        let lay = layout(Rect::new(20, 44, 358, 108), &a);
        (a, lay)
    }

    #[test]
    fn the_tiles_fit_the_well_and_share_their_edge() {
        let (a, lay) = well();
        assert_eq!(lay.inner, Rect::new(22, 46, 354, 104));
        let (r1, r2) = (a.tile_rect(&lay, 0), a.tile_rect(&lay, 1));
        assert_eq!(r1, Rect::new(83, 59, 139, 78));
        assert_eq!(r2, Rect::new(222, 59, 93, 74));
        assert_eq!(r1.right(), r2.x);
        assert_eq!(a.hit(&lay, r2.x + 5, r2.y + 5), Some(1));
        assert_eq!(a.hit(&lay, 24, 48), None, "the well's bare floor");
    }

    #[test]
    fn a_drag_moves_the_held_tile_and_the_drop_lets_go() {
        let (mut a, lay) = well();
        let r2 = a.tile_rect(&lay, 1);
        a.press(&lay, 1, r2.x + 4, r2.y + 4);
        assert_eq!(a.selected, 1);
        assert!(a.holding());
        assert!(a.drag(r2.x - 60, r2.y + 70));
        assert_eq!(a.tiles[1].pos.1, 1080);
        assert_eq!(layout(lay.frame, &a).fit, lay.fit, "no zoom mid-drag");
        assert!(a.drop_held());
        assert!(!a.holding() && !a.drop_held());
        assert!(touches(a.tiles[0].rect(), a.tiles[1].rect()));
    }

    #[test]
    fn ctrl_right_moves_a_tile_from_left_of_to_right_of_its_neighbour() {
        let (mut a, _) = well();
        assert!(a.shove(Dir::Right));
        let (r1, r2) = (a.tiles[0].rect(), a.tiles[1].rect());
        assert_eq!(
            r1,
            Rect::new(1280, 0, 1920, 1080),
            "right of 2, tops lined up"
        );
        assert_eq!(r2, Rect::new(0, 0, 1280, 1024));
        assert!(a.shove(Dir::Left), "and back");
        assert_eq!((a.tiles[0].pos, a.tiles[1].pos), ((0, 0), (1920, 0)));
    }

    #[test]
    fn ctrl_down_slides_a_tile_along_the_edge_then_below() {
        let (mut a, _) = well();
        a.selected = 1;
        assert!(a.shove(Dir::Down));
        assert_eq!(a.tiles[1].pos, (1920, 56), "bottoms lined up");
        assert!(a.shove(Dir::Down));
        assert_eq!(a.tiles[1].pos, (640, 1080), "below 1, right edges lined up");
        assert_eq!(a.tiles[0].pos, (0, 0));
        assert!(!a.shove(Dir::Down), "nothing lies further down");
    }

    #[test]
    fn a_shove_past_the_outer_edge_does_nothing() {
        let (mut a, _) = well();
        a.selected = 1;
        let before = a.tiles.clone();
        assert!(!a.shove(Dir::Right));
        assert_eq!(a.tiles, before);
        let mut one = Arrange::new(vec![tile(1, (0, 0), (1920, 1080))], 0);
        for d in [Dir::Left, Dir::Right, Dir::Up, Dir::Down] {
            assert!(!one.shove(d), "{d:?} with one monitor");
        }
    }

    #[test]
    fn a_shoved_tile_overlaps_none_and_keeps_the_layout_whole() {
        let mut a = Arrange::new(
            vec![
                tile(1, (0, 0), (100, 100)),
                tile(2, (100, 0), (100, 100)),
                tile(3, (200, 0), (100, 100)),
            ],
            1,
        );
        for d in [
            Dir::Down,
            Dir::Right,
            Dir::Up,
            Dir::Up,
            Dir::Left,
            Dir::Left,
        ] {
            a.shove(d);
            assert!(whole(&a.tiles), "after {d:?}: {:?}", a.tiles);
        }
    }

    /// Presses and releases tile `k` of `a` with no motion in between.
    fn clicked(a: &mut Arrange, k: usize) -> bool {
        let lay = layout(Rect::new(0, 0, 358, 108), a);
        let r = a.tile_rect(&lay, k);
        a.press(&lay, k, r.x + 2, r.y + 2);
        a.drop_held()
    }

    #[test]
    fn a_click_on_a_copied_well_keeps_the_copy() {
        for k in [0, 1] {
            let [(_, mut a), _] = copied_and_alone();
            assert!(clicked(&mut a, k), "the pick is reported");
            assert_eq!(a.selected, k);
            assert_eq!(a.copies(), [vec![0, 1]], "click on {k}");
            assert_eq!((a.tiles[0].pos, a.tiles[1].pos), ((0, 0), (0, 0)));
        }
    }

    #[test]
    fn a_click_leaves_a_layout_off_the_origin_in_place() {
        let mut a = Arrange::new(
            vec![
                tile(1, (-50, 20), (1920, 1080)),
                tile(2, (1870, 20), (1280, 1024)),
            ],
            0,
        );
        let before = a.tiles.clone();
        assert!(clicked(&mut a, 1));
        assert_eq!(a.tiles, before);
    }

    /// Displays 1 and 2 copied at (0, 0), display 3 right of them.
    fn copied_and_beside() -> Arrange {
        Arrange::new(
            vec![
                tile(1, (0, 0), (1920, 1080)),
                tile(2, (0, 0), (1280, 1024)),
                tile(3, (1920, 0), (1280, 1024)),
            ],
            0,
        )
    }

    #[test]
    fn a_click_on_a_lone_tile_keeps_the_copy_beside_it() {
        let mut a = copied_and_beside();
        let before = a.tiles.clone();
        assert!(clicked(&mut a, 2));
        assert_eq!(a.tiles, before);
    }

    #[test]
    fn a_dragged_copy_moves_with_its_copies() {
        let mut a = copied_and_beside();
        let lay = layout(Rect::new(0, 0, 358, 108), &a);
        let r = a.tile_rect(&lay, 1);
        a.press(&lay, 1, r.x + 2, r.y + 2);
        assert!(a.drag(r.x + 2 + 150, r.y + 2 + 80));
        assert_eq!(a.copies(), [vec![0, 1], vec![2]], "mid-drag");
        assert!(a.drop_held());
        assert_eq!(a.copies(), [vec![0, 1], vec![2]], "dropped");
        assert_eq!(a.tiles[2].pos, (0, 0), "3 keeps the top-left corner");
        assert!(touches(a.tiles[0].rect(), a.tiles[2].rect()));
        assert!(!overlaps(a.tiles[0].rect(), a.tiles[2].rect()));
    }

    #[test]
    fn a_cancelled_drag_puts_the_copies_back_together() {
        let mut a = copied_and_beside();
        let before = a.tiles.clone();
        let lay = layout(Rect::new(0, 0, 358, 108), &a);
        let r = a.tile_rect(&lay, 0);
        a.press(&lay, 0, r.x + 2, r.y + 2);
        assert!(a.drag(r.x + 2 + 150, r.y + 2 + 80));
        a.cancel_held();
        assert_eq!(a.tiles, before);
    }

    #[test]
    fn a_dragged_lone_tile_leaves_the_copy_whole() {
        let mut a = copied_and_beside();
        let lay = layout(Rect::new(0, 0, 358, 108), &a);
        let r = a.tile_rect(&lay, 2);
        a.press(&lay, 2, r.x + 2, r.y + 2);
        assert!(a.drag(r.x + 2 - 60, r.y + 2 + 80));
        assert!(a.drop_held());
        assert_eq!(a.copies(), [vec![0, 1], vec![2]]);
        assert!(touches(a.tiles[0].rect(), a.tiles[2].rect()));
    }

    #[test]
    fn copies_of_two_sizes_drop_where_the_drag_showed_them() {
        let mut a = Arrange::new(
            vec![
                tile(1, (0, 0), (1920, 1000)),
                tile(2, (0, 0), (1800, 1200)),
                tile(3, (1920, 0), (1000, 800)),
            ],
            0,
        );
        let lay = layout(Rect::new(0, 0, 358, 108), &a);
        let r = a.tile_rect(&lay, 0);
        a.press(&lay, 0, r.x + 2, r.y + 2);
        let up = (1100.0 * lay.fit.scale).round() as i32;
        a.drag(r.x + 2, r.y + 2 - up);
        let shown = a.tiles.clone();
        assert!(a.drop_held());
        let (dx, dy) = (
            shown[2].pos.0 - a.tiles[2].pos.0,
            shown[2].pos.1 - a.tiles[2].pos.1,
        );
        for (s, t) in shown.iter().zip(&a.tiles) {
            assert_eq!(
                (s.pos.0 - dx, s.pos.1 - dy),
                t.pos,
                "{shown:?} dropped as {:?}",
                a.tiles
            );
        }
        assert_eq!(a.copies(), [vec![0, 1], vec![2]]);
        assert!(touches(a.tiles[0].rect(), a.tiles[2].rect()));
    }

    #[test]
    fn a_shoved_copy_moves_with_its_copies() {
        let mut a = copied_and_beside();
        a.selected = 1;
        assert!(a.shove(Dir::Right));
        assert_eq!(a.copies(), [vec![0, 1], vec![2]]);
        assert_eq!(a.tiles[0].pos, (1280, 0), "right of 3, tops lined up");
        assert_eq!(a.tiles[2].pos, (0, 0));
    }

    #[test]
    fn the_keys_walk_the_pick() {
        let (mut a, _) = well();
        assert!(a.step(Step::Forward));
        assert!(!a.step(Step::Forward));
        assert!(a.step(Step::First));
        assert!(a.step(Step::Last));
        assert_eq!(a.selected, 1);
    }

    #[test]
    fn the_well_draws_its_tiles() {
        let theme = Theme::default();
        let cs = &theme.colors;
        let text = TextRenderer::load(&theme.fonts);
        let (a, lay) = well();
        let mut c = Canvas::new(400, 200);
        draw(
            &mut c,
            &text,
            &theme.paint(),
            &a,
            &lay,
            false,
            theme.fonts.size_px,
        );
        assert_eq!(c.get(24, 48), cs.button_shadow.argb());
        let (r1, r2) = (a.tile_rect(&lay, 0), a.tile_rect(&lay, 1));
        assert_eq!(c.get(r1.x, r1.y), cs.hilight.argb());
        assert_eq!(c.get(r1.x + 1, r1.y + 1), cs.hilight.argb());
        assert_eq!(c.get(r1.x + 2, r1.y + 2), cs.background.argb());
        assert_eq!(c.get(r2.right() - 1, r2.y), cs.window_frame.argb());
        assert_eq!(c.get(r2.right() - 2, r2.y + 1), cs.background.argb());
        let ink = (r2.y..r2.bottom())
            .flat_map(|y| (r2.x..r2.right()).map(move |x| (x, y)))
            .filter(|&(x, y)| c.get(x, y) == cs.desktop_text.argb())
            .count();
        assert!(ink > 20, "the number 2 is drawn: {ink} px");
    }

    #[test]
    fn every_monitor_is_outlined_and_the_picked_one_filled_under_high_contrast() {
        let (mut a, lay) = well();
        for contrast in crate::glass::contrast::Contrast::ALL {
            let theme = Theme {
                colors: contrast.colors(),
                ..Theme::default()
            };
            let cs = &theme.colors;
            let text = TextRenderer::load(&theme.fonts);
            for enabled in [true, false] {
                a.enabled = enabled;
                let mut c = Canvas::new(400, 200);
                let px = theme.fonts.size_px;
                draw(&mut c, &text, &theme.paint(), &a, &lay, false, px);
                let line = if enabled {
                    cs.desktop_text
                } else {
                    cs.gray_text
                };
                assert!(
                    line.contrast(cs.button_shadow) >= 1.5,
                    "{contrast:?}: {line:?}"
                );
                for k in 0..2 {
                    let r = a.tile_rect(&lay, k);
                    let at = (c.get(r.x, r.y), c.get(r.right() - 1, r.bottom() - 1));
                    assert_eq!(at, (line.argb(), line.argb()), "{contrast:?} {k} {enabled}");
                    let fill = match (enabled, k) {
                        (true, 0) => cs.hilight,
                        (true, _) => cs.background,
                        _ => cs.button_face,
                    };
                    let at = c.get(r.x + 2, r.y + 2);
                    assert_eq!(at, fill.argb(), "{contrast:?} {k} {enabled}");
                }
            }
        }
    }

    fn drawn(theme: &Theme, a: &Arrange, s: i32) -> Canvas {
        let theme = theme.scaled(s);
        let text = TextRenderer::load(&theme.fonts);
        let lay = layout(Rect::new(0, 0, 358, 108), a);
        let mut c = Canvas::new((358 * s) as u32, (108 * s) as u32);
        draw(
            &mut c,
            &text,
            &theme.paint(),
            a,
            &lay,
            false,
            theme.fonts.size_px,
        );
        c
    }

    /// A 1920x1080 copy of a 1280x1024 display at its top-left, and display 2 shown alone.
    fn copied_and_alone() -> [(&'static str, Arrange); 2] {
        let copied = Arrange::new(
            vec![tile(1, (0, 0), (1920, 1080)), tile(2, (0, 0), (1280, 1024))],
            1,
        );
        let alone = Arrange::new(vec![tile(2, (0, 0), (1920, 1080))], 0);
        [("copied", copied), ("2 alone", alone)]
    }

    #[test]
    fn copies_are_one_tile_with_both_numbers() {
        let theme = Theme::default();
        let cs = &theme.colors;
        let [(_, copied), _] = copied_and_alone();
        assert_eq!(copied.copies(), [vec![0, 1]]);
        let lay = layout(Rect::new(0, 0, 358, 108), &copied);
        let union = copied.group_rect(&lay, &[0, 1]);
        assert_eq!(union, copied.tile_rect(&lay, 0), "the larger copy's rect");
        let c = drawn(&theme, &copied, 1);
        assert_eq!(
            c.get(union.x, union.y),
            cs.hilight.argb(),
            "picked through 2"
        );
        let ink = |c: &Canvas| {
            (union.y..union.bottom())
                .flat_map(|y| (union.x..union.right()).map(move |x| (x, y)))
                .filter(|&(x, y)| c.get(x, y) == cs.desktop_text.argb())
                .count()
        };
        let one = drawn(
            &theme,
            &Arrange::new(vec![tile(1, (0, 0), (1920, 1080))], 0),
            1,
        );
        assert!(
            ink(&c) > 2 * ink(&one),
            "\"1 | 2\" holds more ink than \"1\": {} against {}",
            ink(&c),
            ink(&one)
        );
        assert_eq!(well().0.copies(), [vec![0], vec![1]], "side by side: two");
    }

    #[test]
    fn copied_and_lone_tiles_pin_in_every_look() {
        crate::pins::fonts();
        let looks = [
            ("Classic", Theme::default()),
            (
                "Blue",
                crate::interfaces::blue_theme(crate::blue::Variant::ALL[0]),
            ),
            (
                "Glass",
                crate::interfaces::theme_for(crate::interface::Interface::Glass),
            ),
        ];
        let mut got = Vec::new();
        for (name, theme) in &looks {
            for (state, a) in copied_and_alone() {
                for s in [1, 2] {
                    let c = drawn(theme, &a, s);
                    got.push((format!("{name} {state} {s}"), fnv(&c)));
                }
            }
        }
        crate::pins::check("arrange_copies", &got);
    }

    use crate::pins::fnv;

    #[test]
    fn the_badge_is_a_raised_box_with_its_number() {
        let theme = Theme::default();
        let cs = &theme.colors;
        let text = TextRenderer::load(&theme.fonts);
        let c = draw_badge(&theme, &text, &[1]);
        assert_eq!((c.width, c.height), (BADGE as u32, BADGE as u32));
        assert_eq!(c.get(1, 1), cs.button_hilight.argb());
        assert_eq!(c.get(BADGE - 1, BADGE - 1), cs.button_dk_shadow.argb());
        assert_eq!(c.get(8, 8), cs.button_face.argb());
        let mid = (70..130)
            .filter(|&y| c.get(BADGE / 2, y) == cs.button_text.argb())
            .count();
        assert!(mid > 10, "the stem of the 1 runs down the middle: {mid} px");
    }

    #[test]
    fn a_badge_for_copies_carries_both_numbers_inside_its_box() {
        let theme = Theme::default();
        let ink = theme.colors.button_text.argb();
        let text = TextRenderer::load(&theme.fonts);
        let c = draw_badge(&theme, &text, &[1, 2]);
        assert_eq!((c.width, c.height), (BADGE as u32, BADGE as u32));
        let inside = 2..BADGE - 2;
        let inked: Vec<i32> = (inside.clone())
            .filter(|&x| inside.clone().any(|y| c.get(x, y) == ink))
            .collect();
        let (first, last) = (inked[0], inked[inked.len() - 1]);
        assert!(
            first >= BADGE_PAD && last < BADGE - BADGE_PAD,
            "{first}..{last}"
        );
        assert!(
            inked.windows(2).filter(|w| w[1] > w[0] + 1).count() >= 2,
            "two digits and a bar between: {inked:?}"
        );
    }

    #[test]
    fn under_glass_the_badge_is_a_glass_panel_with_white_digits() {
        let theme = crate::interfaces::theme_for(crate::interface::Interface::Glass);
        let text = TextRenderer::load(&theme.fonts);
        let c = draw_badge(&theme, &text, &[1]);
        let m = panel::margin(&theme);
        assert_eq!(
            (c.width as i32, c.height as i32),
            (BADGE + m.left + m.right, BADGE + m.top + m.bottom),
            "the badge and its shadow"
        );
        let a = |x: i32, y: i32| c.get(m.left + x, m.top + y) >> 24;
        assert!(a(20, 20) > 0 && a(20, 20) < 0xFF, "translucent glass");
        assert_eq!(c.get(0, 0) >> 24, 0, "nothing past the shadow's corner");
        let white = panel::ink(&theme.paint()).argb();
        let mid = (70..130)
            .filter(|&y| c.get(m.left + BADGE / 2, m.top + y) == white)
            .count();
        assert!(mid > 10, "the white stem of the 1: {mid} px");
        let c2 = draw_badge(&theme.scaled(2), &text, &[1]);
        assert_eq!((c2.width, c2.height), (c.width * 2, c.height * 2));
    }
}
