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
    /// The frame's size before the drag.
    pub from: (i32, i32),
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

/// Room for the header bar an owner drawing its own frame keeps atop its client area, a GTK
/// header bar up to 1.5x text scaling: a tool window's fallback corner sits below it, clear of
/// the owner's buttons.
pub const CSD_HEADER: i32 = 64;

/// A tool window's frame origin: beside its owner `parent`, else in the corner of `inner`, the
/// owner's client below its menu bar or header bar ([`reprisekit::toolplace`]). Pushed inside
/// `area`.
pub fn beside(parent: Rect, inner: Rect, size: (i32, i32), area: Rect) -> (i32, i32) {
    reprisekit::toolplace::beside(parent, size, area).unwrap_or_else(|| {
        let c = reprisekit::toolplace::corner(inner, size);
        keep_inside((c.x, c.y), size, area)
    })
}

/// A dialog's frame origin: centred on its owner (or on `area` if ownerless), pushed inside `area`.
pub fn centre_on(parent: Rect, size: (i32, i32), area: Rect) -> (i32, i32) {
    let x = parent.x + (parent.width - size.0) / 2;
    let y = parent.y + (parent.height - size.1) / 2;
    keep_inside((x, y), size, area)
}

impl State {
    /// A maximized or fullscreen `w`'s output at its origin (its size lags), else the one its frame
    /// is on ([`State::output_for_frame`]), never a copy of either; in lock mode only Remote
    /// outputs count, the remote primary when neither is one.
    pub(crate) fn fit_output(&self, w: WindowId) -> Option<smithay::output::Output> {
        let win = self.win(w)?;
        let r = win.frame_rect();
        let at_origin = |o: &&smithay::output::Output| {
            let (b, a) = (self.layout_box(Some(o)), self.usable_area(Some(o)));
            (b.x, b.y) == (r.x, r.y) || (a.x, a.y) == (r.x, r.y)
        };
        let fitted = (win.maximized || win.fullscreen)
            .then(|| self.own_outputs().iter().find(at_origin).cloned())
            .flatten();
        if !crate::console::remote_side(self) {
            return fitted.or_else(|| self.output_for_frame(r));
        }
        let (cx, cy) = (r.x + r.width / 2, r.y + r.height / 2);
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

    /// What window `w`'s frame draws for: the target of the output with the highest scale among
    /// those its frame meets; on equal scales, the output under its middle.
    pub fn target_for_window(&self, w: WindowId) -> reprisekit::raster::Target {
        let Some(r) = self.win(w).map(Window::frame_rect) else {
            return reprisekit::raster::Target::plain(1);
        };
        let middle = self.output_at((r.x + r.width / 2) as f64, (r.y + r.height / 2) as f64);
        let frame = smithay::utils::Rectangle::new((r.x, r.y).into(), (r.width, r.height).into());
        let scale = |o: &smithay::output::Output| o.current_scale().fractional_scale();
        let sharper = (self.scene.outputs().iter())
            .filter(|o| reprisescene::output_rect(o).is_some_and(|a| a.overlaps(frame)))
            .filter(|o| middle.as_ref().is_none_or(|m| scale(o) > scale(m)))
            .max_by(|a, b| scale(a).total_cmp(&scale(b)));
        self.target_at(sharper.or(middle.as_ref()))
    }

    pub fn centre_window(&mut self, w: WindowId, output: Option<&smithay::output::Output>) {
        let Some(win) = self.win(w) else {
            return;
        };
        if win.maximized || win.fullscreen || self.layout_box(output).width <= 0 {
            return;
        }
        self.cancel_interaction_for(w);
        self.wm.snap.leave_group(w);
        let area = self.usable_area(output);
        let Some(win) = self.win_mut(w) else {
            return;
        };
        win.snapped = None;
        let r = win.frame_rect();
        let (x, y) = centre_on(area, (r.width, r.height), area);
        self.move_to(w, x, y);
    }

    /// Send xdg toplevel `w` the bounds of the work area it is placed on, when they differ from
    /// the ones it last heard; during a placing pass its end sends them.
    pub fn refresh_bounds(&mut self, w: WindowId) {
        if self.set_bounds(w) && !self.placing {
            self.send_configure(w);
        }
    }

    /// Move `w` to `(x, y)` ahead of a size ask for frame size `size` there. The move sends no
    /// bounds of its own, which would come from its old size at the new place: the ask carries
    /// those of the output under the asked frame's centre, or keeps the ones it had when that
    /// output has no usable area.
    pub fn move_for_ask(&mut self, w: WindowId, (x, y): (i32, i32), size: (i32, i32)) {
        let pending = |s: &Self| s.win(w).and_then(Window::xdg).cloned();
        let kept = pending(self).map(|t| t.with_pending_state(|s| s.bounds));
        let was = std::mem::replace(&mut self.placing, true);
        self.move_to(w, x, y);
        self.placing = was;
        if let (Some(t), Some(kept)) = (pending(self), kept) {
            t.with_pending_state(|s| s.bounds = kept);
        }
        self.set_bounds_at(w, Some(Rect::new(x, y, size.0, size.1)));
    }

    /// Put the bounds `refresh_bounds` sends into `w`'s pending state; true when they changed.
    /// They come from the output a maximized or fullscreen window fills, else the one its way
    /// puts it on, else the one its frame is on ([`State::output_for_frame`]).
    pub(crate) fn set_bounds(&mut self, w: WindowId) -> bool {
        self.set_bounds_at(w, None)
    }

    /// [`State::set_bounds`], or with `to`, the frame `w` is about to have, the bounds of the
    /// output that frame is on.
    fn set_bounds_at(&mut self, w: WindowId, to: Option<Rect>) -> bool {
        let Some(win) = self.win(w).filter(|w| w.mapped) else {
            return false;
        };
        let Some(t) = win.xdg() else {
            return false;
        };
        let out = match (to, win.maximized || win.fullscreen) {
            (Some(r), _) => self.output_for_frame(r),
            (None, true) => self.fit_output(w),
            (None, false) => {
                (self.way_output(w)).or_else(|| self.output_for_frame(win.frame_rect()))
            }
        };
        let area = self.usable_area(out.as_ref());
        if out.is_none() || area.width <= 0 || area.height <= 0 {
            return false;
        }
        let most = area_client(&self.config.theme.metrics, area, win.chrome());
        t.with_pending_state(|s| {
            let was = s.bounds.replace(most.into());
            was != s.bounds
        })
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
