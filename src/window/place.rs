use reprisekit::classic::frame::{CaptionButton, Chrome, Edges, FrameGeometry};
use smithay::utils::Serial;

use crate::compositor::State;
use crate::raster::Rect;
use crate::theme::Metrics;
use crate::windowrules::{Want, WindowState};

use super::{SizeLimits, Window, WindowId};

/// Edges a drag-resize pins; an xdg client picks its own size, so a LEFT/TOP drag moves the frame
/// once the new size arrives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResizeAnchor {
    pub edges: Edges,
    pub right: i32,
    pub bottom: i32,
}

pub fn anchored_position(a: &ResizeAnchor, total: (i32, i32), current: (i32, i32)) -> (i32, i32) {
    let (mut x, mut y) = current;
    if a.edges.contains(Edges::LEFT) {
        x = a.right - total.0;
    }
    if a.edges.contains(Edges::TOP) {
        y = a.bottom - total.1;
    }
    (x, y)
}

/// Whether the last configure sent (`sent`) is not yet acked by the client (`acked`).
pub fn size_unacked(sent: Option<Serial>, acked: Option<Serial>) -> bool {
    sent.is_some_and(|s| acked.is_none_or(|a| a < s))
}

/// Whether the anchor is done after the drag: the client committed the last configure sent; with
/// none sent (X11), any resize commit is the last.
pub fn anchor_done(sent: Option<Serial>, acked: Option<Serial>, resized: bool) -> bool {
    match sent {
        Some(_) => !size_unacked(sent, acked),
        None => resized,
    }
}

pub fn cascade_position(index: usize, area: Rect, m: &Metrics) -> (i32, i32) {
    let step = m.cascade_step * (index % 10) as i32;
    let x = area.x + m.cascade_origin + step;
    let y = area.y + m.cascade_origin + step;
    let max_y = area.bottom() - m.caption_height - 2 * m.frame_width;
    (x.min(area.right() - 64), y.min(max_y.max(area.y)))
}

pub fn cascade_from(prev: (i32, i32), size: (i32, i32), area: Rect, m: &Metrics) -> (i32, i32) {
    let (x, y) = (prev.0 + m.cascade_step, prev.1 + m.cascade_step);
    if x + size.0 > area.right() || y + size.1 > area.bottom() {
        (area.x + m.cascade_origin, area.y + m.cascade_origin)
    } else {
        (x, y)
    }
}

/// Where a window that keeps its own place (a note) and has none yet opens: the work area's top
/// right, clear of the desktop's icons down the left, or a step down and left of `prev`, the
/// newest of its program's, back at the top right once that would leave the area.
pub fn top_right_cascade(
    prev: Option<(i32, i32)>,
    size: (i32, i32),
    area: Rect,
    m: &Metrics,
) -> (i32, i32) {
    let first = (
        area.right() - m.cascade_origin - size.0,
        area.y + m.cascade_origin,
    );
    let Some((x, y)) = prev.map(|(x, y)| (x - m.cascade_step, y + m.cascade_step)) else {
        return keep_inside(first, size, area);
    };
    if x < area.x || y + size.1 > area.bottom() {
        keep_inside(first, size, area)
    } else {
        (x, y)
    }
}

pub fn keep_inside(origin: (i32, i32), size: (i32, i32), area: Rect) -> (i32, i32) {
    let max_x = (area.right() - size.0).max(area.x);
    let max_y = (area.bottom() - size.1).max(area.y);
    (origin.0.clamp(area.x, max_x), origin.1.clamp(area.y, max_y))
}

/// The first of `outputs` (each a layout box and what else the caller pairs with it) that a
/// kept frame's title bar `bar` lands on.
pub fn landing<T>(bar: Rect, outputs: &[(Rect, T)]) -> Option<&(Rect, T)> {
    outputs
        .iter()
        .find(|(b, _)| b.width > 0 && bar.intersects(*b))
}

pub fn below_top_bar(y: i32, p: &crate::barplace::BarPlacement) -> i32 {
    match p.edge {
        reprisekit::taskbar::Edge::Top => y.max(p.reserved.bottom()),
        _ => y,
    }
}

pub fn rect_below_top_bar(r: Rect, p: &crate::barplace::BarPlacement) -> Rect {
    Rect::new(r.x, below_top_bar(r.y, p), r.width, r.height)
}

pub fn fit_size(size: (i32, i32), area: Rect) -> (i32, i32) {
    (
        size.0.min(area.width).max(1),
        size.1.min(area.height).max(1),
    )
}

/// The largest client a normal window of `chrome` has in `area`: the xdg-toplevel bounds.
pub fn area_client(m: &Metrics, area: Rect, chrome: Chrome) -> (i32, i32) {
    FrameGeometry::client_size_for_total(m, area.width, area.height, false, chrome)
}

/// `size` after its bounds went from `was` to `now`: a side that fitted `was` and is longer
/// than `now` takes `now`'s; any other side keeps its length.
pub(super) fn shrunk_into(size: (i32, i32), was: (i32, i32), now: (i32, i32)) -> (i32, i32) {
    let side = |v: i32, was: i32, now: i32| if v <= was && v > now { now } else { v };
    (side(size.0, was.0, now.0), side(size.1, was.1, now.1))
}

/// A size the work area took from a window: the size it had (`from`) and the one it was last
/// asked for (`to`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shrunk {
    pub from: (i32, i32),
    pub to: (i32, i32),
}

/// A frame origin an output change moved the window from (`from`) and the one it was put at
/// (`to`); it goes back to `from` once that is on again, unless it left `to` since. One a shrink
/// nudged inside, not rescued, keeps the xdg bounds it had before (`room`) and waits for them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rescued {
    pub from: (i32, i32),
    pub to: (i32, i32),
    pub room: Option<(i32, i32)>,
}

/// Where a carry to another output (`move_to_output`) took a window from: frame `was`, relative
/// to output `from`'s usable area `area` at the time, its origin put at `to`. Carried back to
/// `from` while still at `to` and with `from`'s area unchanged, it returns to `was` exactly, where
/// a second carry in proportion could land a pixel off, or wider when its client held a minimum
/// size on the way. A move, resize, roll-up, snap, maximize or fullscreen clears it; a client
/// resizing itself does not, and the carry back then gives the frame it had on `from`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Carried {
    pub from: String,
    pub area: Rect,
    pub was: Rect,
    pub to: (i32, i32),
}

/// A frame origin a grow pushed the window from (`from`) to stay inside the work area, and the
/// one it was put at (`to`); it goes back to `from` once its frame sticks out of the work area
/// there no further than it did before the push (`over`), unless it left `to` since.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pushed {
    pub from: (i32, i32),
    pub to: (i32, i32),
    pub over: [i32; 4],
}

/// Whether `r` lies wholly inside `area`.
fn within(r: Rect, area: Rect) -> bool {
    r.x >= area.x && r.y >= area.y && r.right() <= area.right() && r.bottom() <= area.bottom()
}

/// [`overhang`] `over` measured at `here`, carried to `from`, where a nudge took the frame from:
/// the nudge moved it only along axes it was inside on, so those stuck out nowhere.
fn nudged_over(over: [i32; 4], from: (i32, i32), here: (i32, i32)) -> [i32; 4] {
    let [l, t, r, b] = over;
    let (x, y) = (from.0 == here.0, from.1 == here.1);
    [
        l * i32::from(x),
        t * i32::from(y),
        r * i32::from(x),
        b * i32::from(y),
    ]
}

/// How far `r` sticks out of `area` past its left, top, right and bottom edges, 0 where inside.
fn overhang(r: Rect, area: Rect) -> [i32; 4] {
    [
        area.x - r.x,
        area.y - r.y,
        r.right() - area.right(),
        r.bottom() - area.bottom(),
    ]
    .map(|d| d.max(0))
}

/// The size a window of `size` is asked for when its bounds go from `was` to `now`: one still at
/// its shrink's `to` regrows towards `from`, any other is [`shrunk_into`] `now`.
pub(super) fn rebound(
    size: (i32, i32),
    shrunk: Option<Shrunk>,
    was: (i32, i32),
    now: (i32, i32),
) -> ((i32, i32), Option<Shrunk>) {
    let (from, fit) = match shrunk.filter(|k| k.to == size) {
        Some(k) => (k.from, (k.from.0.min(now.0), k.from.1.min(now.1))),
        None => (size, shrunk_into(size, was, now)),
    };
    (fit, (fit != from).then_some(Shrunk { from, to: fit }))
}

/// Where `frame` goes when its client of `client` is asked to take `fit` inside `area`:
/// inside `area` at the new size, moved as little as that takes.
pub(super) fn shrunk_origin(
    frame: Rect,
    client: (i32, i32),
    fit: (i32, i32),
    area: Rect,
) -> (i32, i32) {
    let size = (
        frame.width - client.0 + fit.0,
        frame.height - client.1 + fit.1,
    );
    keep_inside((frame.x, frame.y), size, area)
}

/// Where `frame` goes when its work area went from `was` to `area` and its bounds narrowed on
/// the axes `narrowed` (x, y): on each such axis a frame that was inside `was` moves inside
/// `area` as little as it takes; on any other axis it keeps its place.
pub(super) fn narrowed_inside(
    frame: Rect,
    was: Rect,
    area: Rect,
    narrowed: (bool, bool),
) -> (i32, i32) {
    let axis =
        |on: bool, at: i32, len: i32, (was_at, was_len): (i32, i32), (lo, room): (i32, i32)| {
            if !on || at < was_at || at + len > was_at + was_len {
                return at;
            }
            at.clamp(lo, (lo + room - len).max(lo))
        };
    (
        axis(
            narrowed.0,
            frame.x,
            frame.width,
            (was.x, was.width),
            (area.x, area.width),
        ),
        axis(
            narrowed.1,
            frame.y,
            frame.height,
            (was.y, was.height),
            (area.y, area.height),
        ),
    )
}

/// Client size for a first configure; a CSD client is asked for the whole frame. A normal size
/// fits `area` and goes under the client's `limits` only where they would not fit it. A fixed-size
/// window asking to be maximized is asked for its one size; a resizable one whose `chrome` has no
/// Maximize is treated as asking for none.
pub fn first_configure_size(
    m: &Metrics,
    want: &Want,
    limits: SizeLimits,
    screen: Rect,
    area: Rect,
    chrome: Chrome,
) -> Option<(i32, i32)> {
    let resizable = limits.resizable();
    let maximizable = chrome.buttons.has(CaptionButton::Maximize);
    match want.state {
        Some(WindowState::Fullscreen) => Some((screen.width, screen.height)),
        Some(WindowState::Maximized) if maximizable => Some(FrameGeometry::client_size_for_total(
            m,
            area.width,
            area.height,
            true,
            chrome,
        )),
        Some(WindowState::Maximized) if !resizable => {
            let most = area_client(m, area, chrome);
            Some((limits.min.0.min(most.0), limits.min.1.min(most.1)))
        }
        _ => want.size.map(|s| {
            let (w, h) = fit_size(s, area);
            let client = FrameGeometry::client_size_for_total(m, w, h, false, chrome);
            let (cw, ch) = crate::snap::commit_size(client, limits);
            let most = area_client(m, area, chrome);
            (cw.min(most.0), ch.min(most.1))
        }),
    }
}

/// Where a frame that was `was` and is now `now` goes to stay inside `area`: moved as little as
/// keeps it there, when it was inside and grew past an edge. `None` leaves it where it is.
pub fn grown_back_inside(was: Rect, now: Rect, area: Rect) -> Option<(i32, i32)> {
    let inside = |r: Rect| within(r, area);
    let grew = now.width > was.width || now.height > was.height;
    if area.width <= 0 || !grew || !inside(was) || inside(now) {
        return None;
    }
    let to = keep_inside((now.x, now.y), (now.width, now.height), area);
    (to != (now.x, now.y)).then_some(to)
}

/// Where a frame that was `was` in work area `was_area` and is `now` in `area` after a look or
/// text size change goes: inside `area` as `keep_inside` puts it, when it was wholly on `screen`,
/// its frame or the taskbar grew, and it now leaves the work area. `None` leaves it where it is.
pub fn retheme_back_inside(
    was: Rect,
    now: Rect,
    screen: Rect,
    was_area: Rect,
    area: Rect,
) -> Option<(i32, i32)> {
    let grew = now.width > was.width || now.height > was.height;
    let shrank = !within(was_area, area);
    if area.width <= 0 || !(grew || shrank) || !within(was, screen) || within(now, area) {
        return None;
    }
    let to = keep_inside((now.x, now.y), (now.width, now.height), area);
    (to != (now.x, now.y)).then_some(to)
}

/// A tool window's frame origin: beside its owner `parent` where it fits wholly in `area`, tried
/// right, left, above and below in turn, each lined up with the owner's top or left edge; else
/// in the top right corner of `inner`, the owner's client area below its menu bar, so it never
/// covers the caption buttons. Pushed inside `area`.
pub fn beside(parent: Rect, inner: Rect, size: (i32, i32), area: Rect) -> (i32, i32) {
    let (w, h) = size;
    [
        (parent.right(), parent.y),
        (parent.x - w, parent.y),
        (parent.x, parent.y - h),
        (parent.x, parent.bottom()),
    ]
    .into_iter()
    .find(|&(x, y)| x >= area.x && y >= area.y && x + w <= area.right() && y + h <= area.bottom())
    .unwrap_or_else(|| keep_inside((inner.right() - w, inner.y), size, area))
}

/// A dialog's frame origin: centred on its owner (or on `area` if ownerless), pushed inside `area`.
pub fn centre_on(parent: Rect, size: (i32, i32), area: Rect) -> (i32, i32) {
    let x = parent.x + (parent.width - size.0) / 2;
    let y = parent.y + (parent.height - size.1) / 2;
    keep_inside((x, y), size, area)
}

impl State {
    /// A maximized or fullscreen `w`'s output at its origin (its size lags), else the one under its
    /// centre; in lock mode only Remote outputs count, the remote primary when neither is one.
    pub(crate) fn fit_output(&self, w: WindowId) -> Option<smithay::output::Output> {
        let win = self.win(w)?;
        let r = win.frame_rect();
        let at_origin = |o: &&smithay::output::Output| {
            let (b, a) = (self.layout_box(Some(o)), self.usable_area(Some(o)));
            (b.x, b.y) == (r.x, r.y) || (a.x, a.y) == (r.x, r.y)
        };
        let fitted = (win.maximized || win.fullscreen)
            .then(|| self.scene.outputs().iter().find(at_origin).cloned())
            .flatten();
        let (cx, cy) = (r.x + r.width / 2, r.y + r.height / 2);
        if !crate::console::remote_side(self) {
            return fitted.or_else(|| self.output_at(f64::from(cx), f64::from(cy)));
        }
        let remotes = crate::virtualout::remote_outputs(self);
        (fitted.filter(crate::virtualout::is_remote))
            .or_else(|| (remotes.into_iter()).find(|o| self.layout_box(Some(o)).contains(cx, cy)))
            .or_else(|| self.first_output())
    }

    /// Whether a client's fullscreen output is one to fill: laid out, and in lock mode a Remote
    /// one.
    pub(crate) fn fullscreen_target(&self, output: &smithay::output::Output) -> bool {
        self.scene.outputs().contains(output)
            && self.layout_box(Some(output)).width > 0
            && crate::console::on_desk(self, output)
    }

    /// The output an xdg toplevel's pending fullscreen request names, when it still exists.
    pub(crate) fn asked_fullscreen_output(&self, w: WindowId) -> Option<smithay::output::Output> {
        let t = self.win(w)?.xdg()?;
        let named = t.with_pending_state(|s| s.fullscreen_output.clone())?;
        smithay::output::Output::from_resource(&named)
    }

    pub fn output_box_for_window(&self, w: WindowId) -> Rect {
        let Some(r) = self.win(w).map(Window::frame_rect) else {
            return Rect::default();
        };
        let out = self.fit_output(w);
        let b = self.layout_box(out.as_ref());
        if b.width <= 0 {
            return r;
        }
        b
    }

    pub fn draw_scale_for_window(&self, w: WindowId) -> i32 {
        let Some(r) = self.win(w).map(Window::frame_rect) else {
            return 1;
        };
        let out = self.output_at((r.x + r.width / 2) as f64, (r.y + r.height / 2) as f64);
        self.draw_scale_at(out.as_ref())
    }

    pub fn centre_window(&mut self, w: WindowId, output: Option<&smithay::output::Output>) {
        let Some(win) = self.win(w) else {
            return;
        };
        if win.maximized || win.fullscreen || self.layout_box(output).width <= 0 {
            return;
        }
        self.cancel_interaction_for(w);
        let area = self.usable_area(output);
        let Some(win) = self.win_mut(w) else {
            return;
        };
        win.snapped = None;
        let r = win.frame_rect();
        let (x, y) = centre_on(area, (r.width, r.height), area);
        self.move_to(w, x, y);
    }

    /// A window that was inside the work area and grew past it on its own (a program growing
    /// with the text size) moves back in as little as it takes, and returns once it fits its old
    /// place ([`Pushed`]); one the user is sizing, or one already partly outside, stays put.
    pub(super) fn keep_grown_inside(&mut self, w: WindowId, was: Rect) {
        let Some(win) = self.win(w) else {
            return;
        };
        let now = win.frame_rect();
        let user = win.resize_anchor.is_some()
            || win.maximized
            || win.fullscreen
            || self.interaction.is_resize_of(w)
            || self.wm.snap.follows_drag(w);
        let area = self.usable_area_for_window(w);
        if let Some(at) = grown_back_inside(was, now, area).filter(|_| !user) {
            self.push_inside(w, at, [0; 4]);
        }
    }

    /// Move `w` to `at`, inside the work area its frame grew out of, remembering where it was
    /// and how far it stuck out there (`over`): the place an earlier push or a shrink's nudge
    /// took it from while it is still where that put it, through both when a nudge followed a
    /// push.
    fn push_inside(&mut self, w: WindowId, at: (i32, i32), over: [i32; 4]) {
        let Some(win) = self.win(w) else {
            return;
        };
        let here = (win.x, win.y);
        let pushed_from = |to| win.pushed.filter(|p| p.to == to).map(|p| (p.from, p.over));
        let nudged = win.rescued.filter(|k| k.to == here && k.room.is_some());
        let (from, over) = pushed_from(here)
            .or(nudged.and_then(|k| pushed_from(k.from)))
            .or(nudged.map(|k| (k.from, nudged_over(over, k.from, here))))
            .unwrap_or((here, over));
        self.move_to(w, at.0, at.1);
        if let Some(win) = self.win_mut(w) {
            win.pushed = Some(Pushed { from, to: at, over });
        }
    }

    /// A pushed `w` still where the push put it goes back once its frame sticks out of the work
    /// area at its old place no further than it did there. One a shrink nudged or an output
    /// change rescued on from there waits for that to return it first.
    pub(crate) fn return_pushed(&mut self, w: WindowId) {
        let Some(win) = self.win(w) else {
            return;
        };
        let Some(p) = win.pushed else {
            return;
        };
        let here = (win.x, win.y);
        let nudged_on = win.rescued.is_some_and(|k| k.to == here && k.from == p.to);
        if nudged_on {
            return;
        }
        if here != p.to || win.maximized || win.fullscreen || win.snapped.is_some() {
            if let Some(win) = self.win_mut(w) {
                win.pushed = None;
            }
            return;
        }
        let r = win.frame_rect();
        let back = Rect::new(p.from.0, p.from.1, r.width, r.height);
        let fits = |(_, area)| {
            overhang(back, area)
                .iter()
                .zip(p.over)
                .all(|(&n, o)| n <= o)
        };
        if !self.screen_and_area(back).is_some_and(fits) {
            return;
        }
        self.move_to(w, p.from.0, p.from.1);
        if let Some(win) = self.win_mut(w) {
            win.pushed = None;
        }
    }

    /// The screen and work area of the output under `r`'s centre; `None` off every output.
    pub(crate) fn screen_and_area(&self, r: Rect) -> Option<(Rect, Rect)> {
        let out = self.output_at(f64::from(r.x + r.width / 2), f64::from(r.y + r.height / 2));
        let screen = self.layout_box(out.as_ref());
        (screen.width > 0).then(|| (screen, self.usable_area(out.as_ref())))
    }

    /// After a look or text size change re-lays out `w`'s frame (it was `was` in work area
    /// `was_area`), a normal window that was on screen moves back inside the work area if its
    /// frame or the taskbar grew ([`Pushed`]). Maximized and snapped ones refit on their own.
    pub(crate) fn keep_on_screen_inside(&mut self, w: WindowId, was: Rect, was_area: Rect) {
        let Some(win) = self.win(w) else {
            return;
        };
        if win.maximized || win.fullscreen || win.snapped.is_some() {
            return;
        }
        let now = win.frame_rect();
        let Some((screen, area)) = self.screen_and_area(was) else {
            return;
        };
        if let Some(at) = retheme_back_inside(was, now, screen, was_area, area) {
            self.push_inside(w, at, overhang(was, was_area));
        }
    }

    /// Send xdg toplevel `w` the bounds of the work area its frame's centre is on, when they
    /// differ from the ones it last heard.
    pub fn refresh_bounds(&mut self, w: WindowId) {
        if self.set_bounds(w, false).0 {
            self.send_configure(w);
        }
    }

    /// Put the bounds `refresh_bounds` sends into `w`'s pending state; true when they changed.
    /// With `shrink` (the work area changed under the window) a normal window is also asked for
    /// the size [`rebound`] gives it, and the frame origin that keeps it inside the work area at
    /// that size comes back with it; at its own size, the origin [`narrowed_inside`] gives.
    pub(super) fn set_bounds(&mut self, w: WindowId, shrink: bool) -> (bool, Option<(i32, i32)>) {
        let Some(win) = self.win(w).filter(|w| w.mapped) else {
            return (false, None);
        };
        let Some(t) = win.xdg() else {
            return (false, None);
        };
        let r = win.frame_rect();
        let out = self.output_at((r.x + r.width / 2) as f64, (r.y + r.height / 2) as f64);
        let area = self.usable_area(out.as_ref());
        if out.is_none() || area.width <= 0 || area.height <= 0 {
            return (false, None);
        }
        let most = area_client(&self.config.theme.metrics, area, win.chrome());
        let shrink = shrink && !win.maximized && !win.fullscreen && win.snapped.is_none();
        let own = win.client_size();
        let mut shrunk = win.shrunk;
        // A frame whose centre is off the area is on its way elsewhere (a lock mode's end).
        let was_area =
            (win.bounds_area).filter(|_| area.contains(r.x + r.width / 2, r.y + r.height / 2));
        let (changed, to) = t.with_pending_state(|s| {
            let was = s.bounds.replace(most.into());
            let mut to = None;
            if shrink && let Some(was) = was {
                // The size the configure would repeat, else the one the window took itself.
                let size = s.size.map_or(own, |z| (z.w, z.h));
                let fit;
                (fit, shrunk) = rebound(size, shrunk, (was.w, was.h), most);
                let at = if fit != size {
                    s.size = Some(fit.into());
                    Some(shrunk_origin(r, own, fit, area))
                } else {
                    let narrowed = (most.0 < was.w, most.1 < was.h);
                    was_area.map(|old| narrowed_inside(r, old, area, narrowed))
                };
                to = at.filter(|&at| at != (r.x, r.y));
            }
            (was != s.bounds, to)
        });
        if let Some(win) = self.win_mut(w) {
            win.bounds_area = Some(area);
            if shrink {
                win.shrunk = shrunk;
            }
        }
        (changed, to)
    }

    pub fn usable_area_for_window(&self, w: WindowId) -> Rect {
        let Some(r) = self.win(w).map(Window::frame_rect) else {
            return Rect::default();
        };
        let out = self.fit_output(w);
        if self.layout_box(out.as_ref()).width <= 0 {
            return r;
        }
        self.usable_area(out.as_ref())
    }
}
