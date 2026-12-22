//! pointer-constraints-v1 and relative-pointer-v1: a client locks the pointer or confines it to a
//! region, and reads raw motion. A constraint holds only while the pointer is over its surface and
//! region, the window has the keyboard, and nothing of the compositor's wants the pointer; losing
//! any releases it on the next motion.

use smithay::{
    backend::{input::InputTime, renderer::utils::with_renderer_surface_state},
    input::pointer::{PointerHandle, RelativeMotionEvent},
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Logical, Point, Rectangle, Size},
    wayland::{
        compositor::{RectangleKind, get_parent},
        pointer_constraints::{
            ConstraintRemove, PointerConstraint, PointerConstraintsHandler, with_pointer_constraint,
        },
    },
};

use crate::{compositor::State, input::Interaction, window::WindowId};

enum Held {
    Free,
    Locked,
    Confined(Option<Vec<(RectangleKind, Rectangle<i32, Logical>)>>),
}

/// Where an absolute device (a VM's tablet, a touchpad in absolute mode) last put the pointer, so
/// its relative motion is its own move rather than its distance from a locked pointer.
#[derive(Default)]
pub struct AbsoluteTrail(Option<(String, Point<f64, Logical>)>);

impl AbsoluteTrail {
    /// How far `device` moved to `pos` since its last point; nothing for its first point or the
    /// first after another device's.
    pub fn step(&mut self, device: String, pos: Point<f64, Logical>) -> Point<f64, Logical> {
        let moved = match &self.0 {
            Some((last_device, last)) if *last_device == device => pos - *last,
            _ => Point::default(),
        };
        self.0 = Some((device, pos));
        moved
    }
}

impl State {
    /// Move the pointer by `delta` (held by a lock or confinement) and send `relative`, the
    /// accelerated and raw device motion, to relative-pointer clients.
    pub fn pointer_moved(
        &mut self,
        delta: Point<f64, Logical>,
        relative: (Point<f64, Logical>, Point<f64, Logical>),
        time: InputTime,
    ) {
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        if !self.desktop_locked() {
            pointer.relative_motion(
                self,
                self.pointers.focus.clone().map(|(s, o)| (s.into(), o)),
                &RelativeMotionEvent {
                    delta: relative.0,
                    delta_unaccel: relative.1,
                    time,
                },
            );
        }
        self.refresh_constraint();
        match self.constrain(&pointer, delta) {
            Some(pos) => {
                self.pointer_to(pos, time);
                self.refresh_constraint();
            }
            None => pointer.frame(self),
        }
    }

    /// Whether the window hearing the keys has the pointer locked, as a game in play does.
    pub fn keys_go_to_a_locked_pointer(&self) -> bool {
        let (Some(surface), Some(pointer)) = (&self.pointers.constrained, self.seat.get_pointer())
        else {
            return false;
        };
        let locked = with_pointer_constraint(surface, &pointer, |c| {
            c.is_some_and(|c| c.is_active() && matches!(&*c, PointerConstraint::Locked(_)))
        });
        locked
            && self
                .client_hearing_keys()
                .is_some_and(|focus| root_of(&focus) == root_of(surface))
    }

    fn constrain(
        &self,
        pointer: &PointerHandle<State>,
        delta: Point<f64, Logical>,
    ) -> Option<Point<f64, Logical>> {
        let pos = self.pointer_location();
        let Some(surface) = self.pointers.constrained.as_ref() else {
            return Some(pos + delta);
        };
        let held = with_pointer_constraint(surface, pointer, |c| match c {
            Some(c) if c.is_active() => match &*c {
                PointerConstraint::Locked(_) => Held::Locked,
                PointerConstraint::Confined(c) => {
                    Held::Confined(c.region().map(|r| r.rects.clone()))
                }
            },
            _ => Held::Free,
        });
        match held {
            Held::Free => Some(pos + delta),
            Held::Locked => None,
            Held::Confined(rects) => {
                // Read outside the constraint's closure: it holds the surface's state lock, which
                // `surface_size` takes too.
                let size = surface_size(surface);
                let rects = within_surface(rects, size);
                let Some(origin) = self.focus_origin(surface) else {
                    return Some(pos + delta);
                };
                let from = last_cell(pos - origin, size);
                let mut to = confine(&rects, from, pos + delta - origin);
                // The pixels the surface takes can end short of its last logical column or row.
                if let Some(b) = self.scene.surface_box(surface, pos) {
                    let end = |p: f64, len: f64| p.min(len - 1.0 / 256.0);
                    to = Point::from((end(to.x, b.size.w), end(to.y, b.size.h)));
                    if !inside(&rects, to) {
                        to = from;
                    }
                }
                Some(to + origin)
            }
        }
    }

    fn focus_origin(&self, surface: &WlSurface) -> Option<Point<f64, Logical>> {
        self.pointers
            .focus
            .as_ref()
            .filter(|(s, _)| s == surface)
            .map(|(_, o)| *o)
    }

    /// The surface whose constraint should hold, and its origin.
    fn wanted_constraint(&self) -> Option<(WlSurface, Point<f64, Logical>)> {
        // Menus, the switcher, the launcher and panels take the keys an idle before the window's
        // keyboard is withheld; a dialog with the keyboard leaves no client one.
        if self.desktop_locked()
            || self.interaction != Interaction::Idle
            || !self.menus.is_empty()
            || self.switcher.is_open()
            || self.launcher.is_some()
            || self.start_panel.is_some()
            || self.panels.clipview.is_some()
            || self.panels.emojiview.is_some()
            || self.panels.takes_pointer()
            || crate::notifyview::reply_focused(self)
            || self.dialog_has_keyboard()
        {
            return None;
        }
        let pointer = self.seat.get_pointer()?;
        let surface = pointer.current_focus()?.surface()?.clone();
        if !with_pointer_constraint(&surface, &pointer, |c| c.is_some()) {
            return None;
        }
        let origin = self.focus_origin(&surface)?;
        let keyboard = self.client_hearing_keys()?;
        if root_of(&surface) != root_of(&keyboard) {
            return None;
        }
        let at = last_cell(self.pointer_location() - origin, surface_size(&surface)).to_i32_floor();
        with_pointer_constraint(&surface, &pointer, |c| {
            c.is_some_and(|c| c.region().is_none_or(|r| r.contains(at)))
        })
        .then_some((surface, origin))
    }

    pub fn refresh_constraint(&mut self) {
        if let (Some(at), Some(pointer)) =
            (self.pointers.released_at.take(), self.seat.get_pointer())
        {
            pointer.set_location(at);
            self.redraw_content();
        }
        let next = self.wanted_constraint();
        if next.as_ref().map(|(s, _)| s) != self.pointers.constrained.as_ref() {
            if let Some(prev) = self.pointers.constrained.take() {
                self.release_constraint(&prev);
            }
            if let (Some((s, _)), Some(pointer)) = (&next, self.seat.get_pointer()) {
                log::debug!("pointer constraint on {s:?} active");
                with_pointer_constraint(s, &pointer, |c| {
                    if let Some(c) = c {
                        c.activate();
                    }
                });
            }
        }
        if let Some((s, origin)) = next {
            self.pointers.constrained_origin = match self.window_origin(&s) {
                Some((w, at)) => (Some(w), origin - at),
                None => (None, origin),
            };
            self.pointers.constrained = Some(s);
        }
    }

    fn release_constraint(&mut self, surface: &WlSurface) {
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        log::debug!("pointer constraint on {surface:?} released");
        let hint = with_pointer_constraint(surface, &pointer, |c| {
            let c = c?;
            let hint = match &*c {
                PointerConstraint::Locked(l) if c.is_active() => l.cursor_position_hint(),
                _ => None,
            };
            c.deactivate();
            hint
        });
        if let Some(hint) = hint {
            pointer.set_location(self.hint_at(surface, hint));
            self.redraw_content();
        }
    }

    /// Where lock `hint` on `surface` puts the pointer, also after the pointer has left it.
    fn hint_at(&self, surface: &WlSurface, hint: Point<f64, Logical>) -> Point<f64, Logical> {
        let origin = self.focus_origin(surface).unwrap_or_else(|| {
            let (w, at) = self.pointers.constrained_origin;
            match w.and_then(|w| self.window_origin(surface).filter(|(o, _)| *o == w)) {
                Some((_, window)) => window + at,
                None => at,
            }
        });
        origin + hint
    }

    fn window_origin(&self, surface: &WlSurface) -> Option<(WindowId, Point<f64, Logical>)> {
        let w = self.window_for_surface(&root_of(surface))?;
        let (x, y) = self.win(w)?.surface_origin();
        Some((w, Point::from((f64::from(x), f64::from(y)))))
    }
}

impl PointerConstraintsHandler for State {
    fn new_constraint(&mut self, _surface: &WlSurface, _pointer: &PointerHandle<Self>) {
        self.refresh_constraint();
    }

    fn remove_constraint(
        &mut self,
        surface: &WlSurface,
        pointer: &PointerHandle<Self>,
        why: ConstraintRemove,
    ) {
        // The client destroyed it, or the pointer is leaving and Smithay deactivates it after this
        // returns; runs under the pointer's lock, so a lock's hint waits for `refresh_constraint`.
        if self.pointers.constrained.as_ref() != Some(surface) {
            return;
        }
        self.pointers.constrained = None;
        if !matches!(why, ConstraintRemove::PointerLeave(_)) {
            return;
        }
        let hint = with_pointer_constraint(surface, pointer, |c| match c.as_deref() {
            Some(PointerConstraint::Locked(l)) => l.cursor_position_hint(),
            _ => None,
        });
        if let Some(hint) = hint {
            self.pointers.released_at = Some(self.hint_at(surface, hint));
            self.insert_idle_woken(|state| state.refresh_constraint());
        }
    }
}

pub(crate) fn root_of(surface: &WlSurface) -> WlSurface {
    let mut root = surface.clone();
    while let Some(parent) = get_parent(&root) {
        root = parent;
    }
    root
}

fn surface_size(surface: &WlSurface) -> Size<i32, Logical> {
    with_renderer_surface_state(surface, |s| s.surface_size())
        .flatten()
        .unwrap_or_default()
}

/// A confine region with its Add rects clipped to the surface; no region confines to the surface.
fn within_surface(
    rects: Option<Vec<(RectangleKind, Rectangle<i32, Logical>)>>,
    size: Size<i32, Logical>,
) -> Vec<(RectangleKind, Rectangle<i32, Logical>)> {
    let whole = Rectangle::from_size(size);
    match rects {
        Some(rects) => (rects.into_iter())
            .filter_map(|(kind, r)| match kind {
                RectangleKind::Add => r.intersection(whole).map(|r| (kind, r)),
                RectangleKind::Subtract => Some((kind, r)),
            })
            .collect(),
        None => vec![(RectangleKind::Add, whole)],
    }
}

/// `p`, surface-local, kept on the surface's last column and row: the pixel a surface's layout box
/// adds past what it draws reports a point just past its size (see `reprisescene`'s grid).
fn last_cell(p: Point<f64, Logical>, size: Size<i32, Logical>) -> Point<f64, Logical> {
    let inside = |p: f64, len: i32| p.min(f64::from(len) - 1.0 / 256.0);
    Point::from((inside(p.x, size.w), inside(p.y, size.h)))
}

pub(crate) fn inside(
    rects: &[(RectangleKind, Rectangle<i32, Logical>)],
    p: Point<f64, Logical>,
) -> bool {
    let p = Point::<i32, Logical>::from((p.x.floor() as i32, p.y.floor() as i32));
    let mut inside = false;
    for (kind, r) in rects {
        if r.contains(p) {
            inside = matches!(kind, RectangleKind::Add);
        }
    }
    inside
}

pub fn confine(
    rects: &[(RectangleKind, Rectangle<i32, Logical>)],
    from: Point<f64, Logical>,
    to: Point<f64, Logical>,
) -> Point<f64, Logical> {
    if inside(rects, to) {
        return to;
    }
    if !inside(rects, from) {
        return from;
    }
    let clamped = rects
        .iter()
        .filter(|(k, r)| matches!(k, RectangleKind::Add) && inside(&[(*k, *r)], from))
        .map(|(_, r)| {
            let max_x = f64::from(r.loc.x) + f64::from(r.size.w) - 1.0 / 256.0;
            let max_y = f64::from(r.loc.y) + f64::from(r.size.h) - 1.0 / 256.0;
            Point::from((
                to.x.clamp(f64::from(r.loc.x), max_x),
                to.y.clamp(f64::from(r.loc.y), max_y),
            ))
        })
        .find(|p| inside(rects, *p));
    if let Some(p) = clamped {
        return p;
    }
    [Point::from((to.x, from.y)), Point::from((from.x, to.y))]
        .into_iter()
        .find(|p| inside(rects, *p))
        .unwrap_or(from)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn add(x: i32, y: i32, w: i32, h: i32) -> (RectangleKind, Rectangle<i32, Logical>) {
        (
            RectangleKind::Add,
            Rectangle::new((x, y).into(), (w, h).into()),
        )
    }

    fn sub(x: i32, y: i32, w: i32, h: i32) -> (RectangleKind, Rectangle<i32, Logical>) {
        (
            RectangleKind::Subtract,
            Rectangle::new((x, y).into(), (w, h).into()),
        )
    }

    fn p(x: f64, y: f64) -> Point<f64, Logical> {
        (x, y).into()
    }

    #[test]
    fn an_absolute_device_moves_by_its_own_steps() {
        let mut trail = AbsoluteTrail::default();
        assert_eq!(trail.step("tablet".into(), p(960.0, 540.0)), p(0.0, 0.0));
        assert_eq!(trail.step("tablet".into(), p(998.0, 540.0)), p(38.0, 0.0));
        assert_eq!(
            trail.step("tablet".into(), p(1036.0, 540.0)),
            p(38.0, 0.0),
            "a step, not the distance from where the pointer was locked"
        );
        assert_eq!(trail.step("spice".into(), p(10.0, 10.0)), p(0.0, 0.0));
        assert_eq!(trail.step("spice".into(), p(5.0, 30.0)), p(-5.0, 20.0));
    }

    #[test]
    fn a_move_inside_the_region_is_kept() {
        let r = [add(0, 0, 100, 50)];
        assert_eq!(confine(&r, p(10.0, 10.0), p(40.5, 20.0)), p(40.5, 20.0));
    }

    #[test]
    fn a_move_past_an_edge_slides_along_it() {
        let r = [add(0, 0, 100, 50)];
        let q = confine(&r, p(90.0, 10.0), p(130.0, 30.0));
        assert!(q.x < 100.0 && q.x > 99.0, "stops at the right edge: {q:?}");
        assert_eq!(q.y, 30.0, "the other axis still moves");
        let q = confine(&r, p(5.0, 5.0), p(-20.0, -20.0));
        assert_eq!(q, p(0.0, 0.0));
    }

    #[test]
    fn a_cut_out_stops_the_pointer_at_its_edge() {
        let r = [add(0, 0, 100, 100), sub(40, 0, 20, 100)];
        let q = confine(&r, p(30.0, 50.0), p(45.0, 60.0));
        assert_eq!(q, p(30.0, 60.0), "only the axis that stays clear moves");
        let q = confine(&r, p(30.0, 50.0), p(45.0, 50.0));
        assert_eq!(q, p(30.0, 50.0));
    }

    #[test]
    fn a_pointer_already_outside_does_not_move() {
        let r = [add(0, 0, 10, 10)];
        assert_eq!(confine(&r, p(20.0, 20.0), p(30.0, 30.0)), p(20.0, 20.0));
    }

    #[test]
    fn a_later_rect_decides_the_point() {
        let r = [add(0, 0, 10, 10), sub(0, 0, 5, 5), add(2, 2, 1, 1)];
        assert!(inside(&r, p(2.5, 2.5)));
        assert!(!inside(&r, p(1.0, 1.0)));
        assert!(inside(&r, p(7.0, 7.0)));
    }

    #[test]
    fn a_focus_change_from_an_idle_rechecks_the_constraint_without_waiting_for_an_event() {
        use smithay::input::SeatHandler;
        let mut h = crate::harness::Harness::new();
        let mut c = h.connect();
        h.state.pointers.constrained = Some(h.bare_surface(&mut c));
        h.run_for(200);
        let waited = h.after_idle(|state| {
            let seat = state.seat.clone();
            state.focus_changed(&seat, None);
        });
        assert_eq!(
            h.state.pointers.constrained, None,
            "nothing under the pointer wants it, so the check released it"
        );
        assert!(
            waited < std::time::Duration::from_secs(1),
            "the poll returned at once, not after its 3 s timeout"
        );
    }

    #[test]
    fn confine_with_an_overflowing_region_stays_inside() {
        let r = [add(1, 1, i32::MAX, i32::MAX)];
        assert_eq!(confine(&r, p(50.0, 50.0), p(0.0, 50.0)), p(1.0, 50.0));
        assert_eq!(confine(&r, p(50.0, 50.0), p(50.0, 0.5)), p(50.0, 1.0));
    }

    #[test]
    fn a_region_is_clipped_to_the_surface() {
        let size = Size::from((300, 200));
        let clip = |rects| {
            (within_surface(rects, size).into_iter())
                .map(|(k, r)| (matches!(k, RectangleKind::Add), r))
                .collect::<Vec<_>>()
        };
        let rect = |x, y, w, h| Rectangle::new((x, y).into(), (w, h).into());
        assert_eq!(
            clip(Some(vec![add(1, 1, i32::MAX, i32::MAX)])),
            [(true, rect(1, 1, 299, 199))]
        );
        assert_eq!(
            clip(Some(vec![add(400, 0, 10, 10), sub(5, 5, 900, 900)])),
            [(false, rect(5, 5, 900, 900))],
            "an Add rect off the surface is dropped, a Subtract rect is kept as is"
        );
        assert_eq!(clip(None), [(true, rect(0, 0, 300, 200))]);
    }

    #[test]
    fn a_region_reaching_past_i32_max_holds_the_pointer_inside_the_surface() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let t = h.map_toplevel(&mut c, "test.app", 300, 200);
        let (x, y) = h.state.win(t.id).unwrap().surface_origin();
        h.pointer_to(f64::from(x + 50), f64::from(y + 50));
        h.confine_pointer_in(&mut c, t, Some((1, 1, i32::MAX, i32::MAX)));
        h.state.refresh_constraint();
        let main = h.state.win(t.id).unwrap().wl_surface().clone();
        assert_eq!(h.state.pointers.constrained.as_ref(), Some(&main));

        let push = Point::from((-60.0, 0.0));
        h.state.pointer_moved(push, (push, push), InputTime::now());
        assert_eq!(
            h.state.pointer_location(),
            p(f64::from(x + 1), f64::from(y + 50)),
            "held at the region's left edge"
        );
        let push = Point::from((1000.0, 0.0));
        h.state.pointer_moved(push, (push, push), InputTime::now());
        let at = h.state.pointer_location();
        assert!(
            at.x < f64::from(x + 300) && at.x > f64::from(x + 299),
            "held at the surface's right edge: {at:?}"
        );
    }

    #[test]
    fn a_confined_pointer_goes_free_under_the_calendar_and_the_overview() {
        const KEY_ESC: u32 = 1;
        let opens: [fn(&mut crate::harness::Harness); 2] = [
            |h| {
                let bar = h.state.bars[0].tree;
                crate::calendarview::clock_press(&mut h.state, bar, (0, 0), 0, false);
            },
            |h| h.state.open_overview(),
        ];
        for open in opens {
            let mut h = crate::harness::Harness::new();
            h.output("TEST-1", 1024, 768);
            let mut c = h.connect();
            let t = h.map_toplevel(&mut c, "test.app", 300, 200);
            let (x, y) = h.state.win(t.id).unwrap().surface_origin();
            h.pointer_to(f64::from(x + 50), f64::from(y + 50));
            h.confine_pointer(&mut c, t);
            h.state.refresh_constraint();
            let main = h.state.win(t.id).unwrap().wl_surface().clone();
            assert_eq!(h.state.pointers.constrained.as_ref(), Some(&main));

            open(&mut h);
            h.run_for(20);
            h.state.refresh_constraint();
            assert_eq!(h.state.pointers.constrained, None, "free while it is open");

            h.key(KEY_ESC, true);
            h.key(KEY_ESC, false);
            h.run_for(20);
            h.state.refresh_constraint();
            assert_eq!(
                h.state.pointers.constrained.as_ref(),
                Some(&main),
                "confined again"
            );
        }
    }

    #[test]
    fn a_pointer_lock_released_by_the_overview_puts_the_pointer_at_its_hint() {
        for oneshot in [true, false] {
            let mut h = crate::harness::Harness::new();
            h.output("TEST-1", 1024, 768);
            let mut c = h.connect();
            let t = h.map_toplevel(&mut c, "test.app", 300, 200);
            let (x, y) = h.state.win(t.id).unwrap().surface_origin();
            h.pointer_to(f64::from(x + 50), f64::from(y + 50));
            h.lock_pointer(&mut c, t, oneshot, (120.0, 80.0));
            h.state.refresh_constraint();
            let main = h.state.win(t.id).unwrap().wl_surface().clone();
            assert_eq!(h.state.pointers.constrained.as_ref(), Some(&main));

            h.state.open_overview();
            h.run_for(20);
            h.state.refresh_constraint();
            assert_eq!(
                h.state.pointers.constrained, None,
                "free under the overview"
            );
            assert_eq!(
                h.state.pointer_location(),
                p(f64::from(x + 120), f64::from(y + 80)),
                "released at the hint, (120, 80) in the window (oneshot: {oneshot})"
            );
        }
    }
}
