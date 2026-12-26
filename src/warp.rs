//! wp-pointer-warp-v1: a client moves the pointer to a point of a surface in the tree it has
//! pointer focus on, given the serial of the latest enter.

use smithay::{
    backend::input::InputTime,
    input::pointer::ClickGrab,
    reexports::wayland_server::protocol::{wl_pointer::WlPointer, wl_surface::WlSurface},
    utils::{Logical, Point, Serial},
    wayland::pointer_warp::PointerWarpHandler,
};

use crate::{
    compositor::State,
    constraint::{root_of, takes_point},
};

struct Ask {
    busy: bool,
    /// Layout point of the target surface's (0, 0), when it shares the focused surface's tree.
    origin: Option<Point<f64, Logical>>,
    last_enter: Option<Serial>,
    serial: Serial,
    /// `at` is on the target, where that takes the pointer.
    takes: bool,
    at: Point<f64, Logical>,
}

/// The layout point a warp moves the pointer to.
fn judge(ask: Ask) -> Result<Point<f64, Logical>, &'static str> {
    if ask.busy {
        return Err("the pointer is held");
    }
    let origin = ask.origin.ok_or("not under the pointer")?;
    if ask.last_enter != Some(ask.serial) {
        return Err("an old serial");
    }
    if !ask.takes {
        return Err("off the surface");
    }
    Ok(origin + ask.at)
}

impl State {
    pub fn warp(
        &mut self,
        surface: &WlSurface,
        at: Point<f64, Logical>,
        serial: Serial,
    ) -> Result<(), &'static str> {
        let pointer = self.pointer();
        let busy = !self.shell_leaves_pointer()
            || !self.menus.is_empty()
            || pointer.with_grab(|_, g| !g.is::<ClickGrab<State>>()).unwrap_or(false);
        let seat_focus = pointer.current_focus().and_then(|f| f.surface().cloned());
        let origin = self
            .pointers
            .focus
            .as_ref()
            .filter(|(f, _)| Some(f) == seat_focus.as_ref() && root_of(f) == root_of(surface))
            .and_then(|_| {
                // The target's own output decides the origin: one surface has one per output.
                let near = self.scene.surface_box(surface, pointer.current_location())?.loc + at;
                Some(self.scene.surface_box(surface, near)?.loc)
            });
        let target = judge(Ask {
            busy,
            origin,
            last_enter: pointer.last_enter(),
            serial,
            takes: takes_point(surface, at),
            at,
        })?;
        let target = self.uncovered(surface, target).ok_or("something covers it")?;
        self.pointer_led_to(target, InputTime::now());
        self.refresh_constraint();
        Ok(())
    }
}

impl State {
    /// `at` held to the screens; None where something else lies over `surface`'s window.
    pub(crate) fn uncovered(
        &self,
        surface: &WlSurface,
        at: Point<f64, Logical>,
    ) -> Option<Point<f64, Logical>> {
        let at = self.clamp_to_layout(at);
        let (there, _) = self.scene_hit(at).client()?;
        (root_of(&there) == root_of(surface)).then_some(at)
    }
}

impl PointerWarpHandler for State {
    fn warp_pointer(
        &mut self,
        surface: WlSurface,
        _pointer: WlPointer,
        pos: Point<f64, Logical>,
        serial: Serial,
    ) {
        if let Err(why) = self.warp(&surface, pos, serial) {
            log::debug!("pointer warp on {surface:?} refused: {why}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask() -> Ask {
        Ask {
            busy: false,
            origin: Some((100.0, 50.0).into()),
            last_enter: Some(Serial::from(7)),
            serial: Serial::from(7),
            takes: true,
            at: (20.0, 30.0).into(),
        }
    }

    #[test]
    fn a_warp_stays_off_what_covers_the_window_and_the_click_after_it_answers_no_prompt() {
        use crate::harness::{Harness, LEFT, clock::advance};
        use reprisekit::controls::form::CONSENT_ARM;
        let mut h = Harness::new();
        let ((mut p, prompt), (mut c, app)) = crate::consent::tests::prompt_and_window(&mut h);
        h.state.move_to(app.id, 100, 100);
        h.state.move_to(prompt.id, 250, 100);
        h.pointer_to(130.0, 200.0);
        advance(CONSENT_ARM);
        h.roundtrip(&mut c);
        let from = h.state.pointer_location();
        let at = c.side.pointer_at;
        c.warp_pointer(app, (at.0 + 170.0, at.1));
        h.roundtrip(&mut c);
        assert_eq!(h.state.pointer_location(), from, "the prompt covers it");
        c.warp_pointer(app, (at.0 + 110.0, at.1));
        h.roundtrip(&mut c);
        assert_eq!(h.state.pointer_location(), (240.0, 200.0).into());
        h.pointer_to(260.0, 200.0);
        for heard in [0, 2] {
            h.button(LEFT, true);
            h.button(LEFT, false);
            h.roundtrip(&mut p);
            assert_eq!(p.side.buttons.len(), heard);
            advance(CONSENT_ARM * 2);
        }
    }

    #[test]
    fn a_warp_while_the_shell_holds_the_pointer_is_refused() {
        let a = Ask { busy: true, ..ask() };
        assert_eq!(judge(a), Err("the pointer is held"));
    }

    #[test]
    fn only_the_latest_enter_serial_is_accepted() {
        let a = Ask { serial: Serial::from(6), ..ask() };
        assert_eq!(judge(a), Err("an old serial"));
        let a = Ask { last_enter: None, ..ask() };
        assert_eq!(judge(a), Err("an old serial"), "no enter since the leave");
    }

    #[test]
    fn a_warp_moves_the_pointer_within_the_window_under_it_only() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let behind = h.map_toplevel(&mut c, "test.behind", 300, 200);
        let front = h.map_toplevel(&mut c, "test.front", 300, 200);
        let w = h.state.win(front.id).expect("the window");
        let (surface, (sx, sy)) = (w.wl_surface().clone(), w.surface_origin());
        let other = (h.state.win(behind.id).expect("the window").wl_surface()).clone();
        h.pointer_to(f64::from(sx + 150), f64::from(sy + 100));
        let enter = h.state.pointer().last_enter().expect("an enter");

        assert_eq!(h.state.warp(&other, (10.0, 10.0).into(), enter), Err("not under the pointer"));
        assert_eq!(h.state.warp(&surface, (300.0, 10.0).into(), enter), Err("off the surface"));
        h.button(crate::harness::LEFT, true);
        assert_eq!(
            h.state.warp(&surface, (10.0, 20.0).into(), enter),
            Ok(()),
            "a button's own grab allows it"
        );
        assert_eq!(
            h.state.pointer_location(),
            Point::from((f64::from(sx + 10), f64::from(sy + 20)))
        );
    }

    #[test]
    fn at_a_fractional_scale_a_warp_sends_the_client_the_point_it_asked_for() {
        let mut h = crate::harness::Harness::new();
        let o = h.output("TEST-1", 1024, 768);
        let fractional = smithay::output::Scale::Fractional(1.5);
        o.change_current_state(None, None, Some(fractional), None);
        h.state.update_layout();
        let mut c = h.connect();
        let t = h.map_toplevel(&mut c, "test.warp", 300, 200);
        let w = h.state.win(t.id).expect("the window");
        let (x, y) = (w.x, w.y);
        if w.surface_origin().0 % 2 == 0 {
            h.state.move_to(t.id, x + 1, y);
        }
        let w = h.state.win(t.id).expect("the window");
        let (surface, (sx, sy)) = (w.wl_surface().clone(), w.surface_origin());
        assert_eq!(sx % 2, 1, "an odd x lands between device pixels");
        h.pointer_to(f64::from(sx + 150), f64::from(sy + 100));
        let enter = h.state.pointer().last_enter().expect("an enter");
        assert_eq!(h.state.warp(&surface, (10.0, 20.0).into(), enter), Ok(()));
        let (to, origin) = h.state.pointers.focus.clone().expect("the client has the pointer");
        assert_eq!(to, surface);
        let local = h.state.pointer_location() - origin;
        assert!((local.x - 10.0).abs() < 1e-9 && (local.y - 20.0).abs() < 1e-9, "sent {local:?}");
        assert_eq!((origin.x * 1.5).fract(), 0.0, "{origin:?} is a whole device pixel");
    }
}
