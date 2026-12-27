//! pointer-constraints-v1 and relative-pointer-v1. A constraint holds only while the pointer is
//! over its surface and region, the window has the keyboard, and nothing of the compositor's wants
//! the pointer; losing any releases it on the next motion.

use smithay::{
    backend::{input::InputTime, renderer::utils::with_renderer_surface_state},
    input::pointer::{PointerHandle, RelativeMotionEvent},
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Logical, Point, Rectangle, Size},
    wayland::{
        compositor::{RectangleKind, SurfaceAttributes, get_parent, with_states},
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

/// Where an absolute device (a VM's tablet) last put the pointer, so its relative motion is its own
/// move rather than its distance from a locked pointer.
#[derive(Default)]
pub struct AbsoluteTrail(Option<(String, Point<f64, Logical>)>);

impl AbsoluteTrail {
    /// `device`'s move since its last point; nothing for its first or the first after another
    /// device's.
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
        let pointer = self.pointer();
        if !self.desktop_locked() {
            pointer.relative_motion(
                self,
                self.pointers.focus.clone().map(|(s, o)| (s.into(), o)),
                &RelativeMotionEvent { delta: relative.0, delta_unaccel: relative.1, time },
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

    /// The window hearing the keys has the pointer locked or confined, as a game in play does.
    pub fn keys_go_to_a_constrained_pointer(&self) -> bool {
        let Some(surface) = &self.pointers.constrained else {
            return false;
        };
        let pointer = self.pointer();
        let held = with_pointer_constraint(surface, &pointer, |c| c.is_some_and(|c| c.is_active()));
        held && self.client_hearing_keys().is_some_and(|focus| root_of(&focus) == root_of(surface))
    }

    /// Where `delta` takes the pointer, past the screens' edge too; `None` while it is locked.
    pub(crate) fn constrain(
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
                // Read outside the constraint's closure, which holds the surface's state lock
                // `surface_size` takes.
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
        self.pointers.focus.as_ref().filter(|(s, _)| s == surface).map(|(_, o)| *o)
    }

    /// With the surface's origin.
    fn wanted_constraint(&self) -> Option<(WlSurface, Point<f64, Logical>)> {
        if self.desktop_locked() || self.interaction != Interaction::Idle {
            return None;
        }
        let pointer = self.pointer();
        let surface = pointer.current_focus()?.surface()?.clone();
        // A menu, panel or dialog takes the keys an idle before the window's keyboard is withheld.
        if !with_pointer_constraint(&surface, &pointer, |c| c.is_some()) || self.withholds_client()
        {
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
        if let Some(at) = self.pointers.released_at.take() {
            self.pointer().set_location(at);
            self.note_led(None);
            self.pointers.looked_at = None;
            self.redraw_content();
        }
        let next = self.wanted_constraint();
        if next.as_ref().map(|(s, _)| s) != self.pointers.constrained.as_ref() {
            if let Some(prev) = self.pointers.constrained.take() {
                self.release_constraint(&prev);
            }
            if let Some((s, _)) = &next {
                with_pointer_constraint(s, &self.pointer(), |c| {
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
        let pointer = self.pointer();
        let hint = with_pointer_constraint(surface, &pointer, |c| {
            let c = c?;
            let hint = if c.is_active() { hint_of(&c) } else { None };
            c.deactivate();
            hint
        });
        if let Some(at) = hint.and_then(|hint| self.hint_at(surface, hint)) {
            pointer.set_location(at);
            self.note_led(None);
            self.pointers.looked_at = None;
            self.redraw_content();
        }
    }

    /// `hint` in layout space, also after the pointer has left `surface`; None for one off it, or
    /// under something else: the program picks the moment, and the next click may be on its way.
    fn hint_at(
        &self,
        surface: &WlSurface,
        hint: Point<f64, Logical>,
    ) -> Option<Point<f64, Logical>> {
        if !takes_point(surface, hint) {
            return None;
        }
        // The window first: the pointer's focus keeps the place that a window has moved from.
        let (w, at) = self.pointers.constrained_origin;
        let window = self.window_origin(surface).filter(|(now, _)| Some(*now) == w);
        let origin = (window.map(|(_, window)| window + at))
            .or_else(|| self.focus_origin(surface))
            .unwrap_or(at);
        self.uncovered(surface, origin + hint)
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
        let hint = match &why {
            ConstraintRemove::Destroyed(c) => hint_of(c),
            ConstraintRemove::PointerLeave(_) => {
                with_pointer_constraint(surface, pointer, |c| c.and_then(|c| hint_of(&c)))
            }
        };
        if let Some(at) = hint.and_then(|hint| self.hint_at(surface, hint)) {
            self.pointers.released_at = Some(at);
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

fn hint_of(constraint: &PointerConstraint) -> Option<Point<f64, Logical>> {
    match constraint {
        PointerConstraint::Locked(l) => l.cursor_position_hint(),
        PointerConstraint::Confined(_) => None,
    }
}

/// Whether `at`, surface-local, is where `surface` takes the pointer: a program may move it there.
pub(crate) fn takes_point(surface: &WlSurface, at: Point<f64, Logical>) -> bool {
    let region = with_states(surface, |st| {
        let mut attributes = st.cached_state.get::<SurfaceAttributes>();
        attributes.current().input_region.as_ref().map(|r| r.rects.clone())
    });
    on_surface(surface_size(surface), region, at)
}

fn on_surface(
    size: Size<i32, Logical>,
    input: Option<Vec<(RectangleKind, Rectangle<i32, Logical>)>>,
    at: Point<f64, Logical>,
) -> bool {
    inside(&[(RectangleKind::Add, Rectangle::from_size(size))], at)
        && input.is_none_or(|r| inside(&r, at))
}

fn surface_size(surface: &WlSurface) -> Size<i32, Logical> {
    with_renderer_surface_state(surface, |s| s.surface_size()).flatten().unwrap_or_default()
}

/// The Add rects clipped to the surface; no region confines to the whole surface.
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
    use crate::harness::Harness;
    use crate::harness::keys::*;
    use wayland_protocols::wp::pointer_constraints::zv1::client::zwp_locked_pointer_v1::ZwpLockedPointerV1;

    fn add(x: i32, y: i32, w: i32, h: i32) -> (RectangleKind, Rectangle<i32, Logical>) {
        (RectangleKind::Add, Rectangle::new((x, y).into(), (w, h).into()))
    }

    fn sub(x: i32, y: i32, w: i32, h: i32) -> (RectangleKind, Rectangle<i32, Logical>) {
        (RectangleKind::Subtract, Rectangle::new((x, y).into(), (w, h).into()))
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
        let mut h = Harness::new();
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
    fn a_program_moves_the_pointer_only_onto_its_surface_where_that_takes_it() {
        let size = Size::from((200, 100));
        let hole = Some(vec![add(0, 0, 200, 100), sub(0, 0, 50, 50)]);
        for (region, at, on) in [
            (None, p(199.5, 99.5), true),
            (None, p(200.0, 10.0), false),
            (None, p(-0.5, 10.0), false),
            (None, p(10.0, 100.0), false),
            (hole.clone(), p(20.0, 30.0), false),
            (hole, p(60.0, 30.0), true),
        ] {
            assert_eq!(on_surface(size, region, at), on, "{at:?}");
        }
        assert!(!on_surface(Size::default(), None, p(0.0, 0.0)), "an unmapped surface");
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
        assert_eq!(clip(Some(vec![add(1, 1, i32::MAX, i32::MAX)])), [(true, rect(1, 1, 299, 199))]);
        assert_eq!(
            clip(Some(vec![add(400, 0, 10, 10), sub(5, 5, 900, 900)])),
            [(false, rect(5, 5, 900, 900))],
            "an Add rect off the surface is dropped, a Subtract rect is kept as is"
        );
        assert_eq!(clip(None), [(true, rect(0, 0, 300, 200))]);
    }

    #[test]
    fn a_region_reaching_past_i32_max_holds_the_pointer_inside_the_surface() {
        let (mut h, mut c, t) = Harness::new().screen_and_window("test.app", 300, 200);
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
    fn a_confined_pointer_goes_free_under_the_calendar_and_the_overview_and_once_dragged_out() {
        use crate::harness::LEFT;
        type Step = fn(&mut Harness);
        fn step(h: &mut Harness, dx: f64) {
            let at = h.state.pointer_location();
            h.pointer_to(at.x + dx, at.y);
        }
        let close: Step = |h| h.tap_key(KEY_ESC);
        let cases: [(bool, Step, Step); 3] = [
            (
                true,
                |h| {
                    let bar = h.state.bars[0].tree;
                    crate::calendarview::clock_press(&mut h.state, bar, (0, 0), 0, false);
                },
                close,
            ),
            (true, |h| h.state.open_overview(), close),
            (
                false,
                |h| {
                    h.button(LEFT, true);
                    step(h, -60.0);
                },
                |h| {
                    h.button(LEFT, false);
                    step(h, 60.0);
                },
            ),
        ];
        for (confined, open, close) in cases {
            let (mut h, mut c, t) = Harness::new().screen_and_window("test.app", 300, 200);
            let (x, y) = h.state.win(t.id).unwrap().surface_origin();
            h.pointer_to(f64::from(x + 50), f64::from(y + 50));
            let main = h.state.win(t.id).unwrap().wl_surface().clone();
            if confined {
                h.confine_pointer(&mut c, t);
                h.state.refresh_constraint();
                assert_eq!(h.state.pointers.constrained.as_ref(), Some(&main));
            }

            open(&mut h);
            h.run_for(20);
            if !confined {
                h.confine_pointer(&mut c, t);
            }
            h.state.refresh_constraint();
            assert_eq!(h.state.pointers.constrained, None, "free until it is over");

            close(&mut h);
            h.run_for(20);
            h.state.refresh_constraint();
            assert_eq!(h.state.pointers.constrained.as_ref(), Some(&main), "confined again");
        }
    }

    #[test]
    fn a_pointer_lock_that_ends_puts_the_pointer_at_a_hint_on_its_window() {
        let overview: fn(&mut Harness, ZwpLockedPointerV1) = |h, _| h.state.open_overview();
        let program: fn(&mut Harness, ZwpLockedPointerV1) = |_, lock| lock.destroy();
        let minimize: fn(&mut Harness, ZwpLockedPointerV1) = |h, _| {
            let w = h.state.focused.expect("the program's window");
            h.state.set_minimized(w, true);
        };
        let other: fn(&mut Harness, ZwpLockedPointerV1) = |h, _| {
            let ids: Vec<_> = h.state.windows.iter().map(|w| w.id).collect();
            let other = ids.into_iter().find(|w| Some(*w) != h.state.focused);
            h.state.focus_window(other.expect("the other window"));
        };
        for (what, ends, oneshot, hint, to) in [
            ("minimizing, under another", minimize, false, (220.0, 80.0), (50, 50)),
            ("another window's turn", other, true, (120.0, 80.0), (120, 80)),
            ("another window's turn", other, false, (120.0, 80.0), (120, 80)),
            ("another window's turn", other, false, (400.0, 80.0), (50, 50)),
            ("the program, under another", program, false, (220.0, 80.0), (50, 50)),
            ("the overview, over it", overview, false, (120.0, 80.0), (50, 50)),
            ("the program", program, false, (120.0, 80.0), (120, 80)),
            ("the program", program, false, (400.0, 80.0), (50, 50)),
        ] {
            let (mut h, mut c, over) = Harness::new().screen_and_window("other.app", 300, 200);
            let t = h.map_toplevel(&mut c, "test.app", 300, 200);
            h.state.move_to(t.id, 100, 100);
            h.state.move_to(over.id, 300, 100);
            h.state.set_on_top(over.id, true);
            h.state.focus_window(t.id);
            let (x, y) = h.state.win(t.id).unwrap().surface_origin();
            h.pointer_to(f64::from(x + 50), f64::from(y + 50));
            let lock = h.lock_pointer(&mut c, t, oneshot, hint);
            h.state.refresh_constraint();
            let main = h.state.win(t.id).unwrap().wl_surface().clone();
            assert_eq!(h.state.pointers.constrained.as_ref(), Some(&main));

            ends(&mut h, lock);
            h.roundtrip(&mut c);
            h.run_for(20);
            assert_eq!(h.state.pointers.constrained, None, "{what} ended it");
            assert_eq!(
                h.state.pointer_location(),
                p(f64::from(x + to.0), f64::from(y + to.1)),
                "{what}, hint {hint:?}, oneshot: {oneshot}"
            );
        }
    }

    #[test]
    fn a_pointer_lock_that_never_held_the_pointer_moves_nothing_as_it_ends() {
        let (mut h, mut c, t) = Harness::new().screen_and_window("test.app", 300, 200);
        h.pointer_to(5.0, 5.0);
        let lock = h.lock_pointer(&mut c, t, false, (120.0, 80.0));
        assert_eq!(h.state.pointers.constrained, None, "the pointer is not on the window");
        lock.destroy();
        h.roundtrip(&mut c);
        h.run_for(20);
        assert_eq!(h.state.pointer_location(), p(5.0, 5.0));
    }
}
