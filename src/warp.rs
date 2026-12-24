//! wp-pointer-warp-v1: a client moves the pointer to a point of a surface in the tree it has
//! pointer focus on, given the serial of the latest enter.

use smithay::{
    backend::{input::InputTime, renderer::utils::with_renderer_surface_state},
    input::pointer::ClickGrab,
    reexports::wayland_server::protocol::{wl_pointer::WlPointer, wl_surface::WlSurface},
    utils::{Logical, Point, Rectangle, Serial, Size},
    wayland::{
        compositor::{RectangleKind, SurfaceAttributes, with_states},
        pointer_warp::PointerWarpHandler,
    },
};

use crate::{
    compositor::State,
    constraint::{inside, root_of},
};

type Rects = Vec<(RectangleKind, Rectangle<i32, Logical>)>;

#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
    /// The shell or a grab other than a button's own holds the pointer.
    Busy,
    /// The surface is not in the tree under the pointer.
    Unfocused,
    Serial,
    /// Off the surface or its input region.
    Outside,
    /// Something else takes the pointer there.
    Covered,
}

struct Ask {
    busy: bool,
    /// Layout point of the target surface's (0, 0), when it shares the focused surface's tree.
    origin: Option<Point<f64, Logical>>,
    last_enter: Option<Serial>,
    serial: Serial,
    /// The target's size, none while unmapped.
    size: Option<Size<i32, Logical>>,
    region: Option<Rects>,
    at: Point<f64, Logical>,
}

/// The layout point a warp moves the pointer to.
fn judge(ask: Ask) -> Result<Point<f64, Logical>, Refused> {
    if ask.busy {
        return Err(Refused::Busy);
    }
    let origin = ask.origin.ok_or(Refused::Unfocused)?;
    if ask.last_enter != Some(ask.serial) {
        return Err(Refused::Serial);
    }
    let size = ask.size.ok_or(Refused::Outside)?;
    let on_surface = inside(&[(RectangleKind::Add, Rectangle::from_size(size))], ask.at);
    if !on_surface || ask.region.is_some_and(|r| !inside(&r, ask.at)) {
        return Err(Refused::Outside);
    }
    Ok(origin + ask.at)
}

impl State {
    pub fn warp(
        &mut self,
        surface: &WlSurface,
        at: Point<f64, Logical>,
        serial: Serial,
    ) -> Result<(), Refused> {
        let pointer = self.seat.get_pointer().ok_or(Refused::Unfocused)?;
        let busy = !self.shell_leaves_pointer()
            || !self.menus.is_empty()
            || pointer
                .with_grab(|_, g| !g.is::<ClickGrab<State>>())
                .unwrap_or(false);
        let seat_focus = pointer.current_focus().and_then(|f| f.surface().cloned());
        let origin = self
            .pointers
            .focus
            .as_ref()
            .filter(|(f, _)| Some(f) == seat_focus.as_ref() && root_of(f) == root_of(surface))
            .and_then(|_| {
                // The target's own output decides the origin: one surface has one per output.
                let near = self
                    .scene
                    .surface_box(surface, pointer.current_location())?
                    .loc
                    + at;
                Some(self.scene.surface_box(surface, near)?.loc)
            });
        let target = judge(Ask {
            busy,
            origin,
            last_enter: pointer.last_enter(),
            serial,
            size: with_renderer_surface_state(surface, |s| s.surface_size()).flatten(),
            region: with_states(surface, |st| {
                (st.cached_state.get::<SurfaceAttributes>().current())
                    .input_region
                    .as_ref()
                    .map(|r| r.rects.clone())
            }),
            at,
        })?;
        let target = self.clamp_to_layout(target);
        let there = self.scene_hit(target).client();
        if there.is_none_or(|(s, _)| root_of(&s) != root_of(surface)) {
            return Err(Refused::Covered);
        }
        self.pointer_led_to(target, InputTime::now());
        self.refresh_constraint();
        Ok(())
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
            log::debug!("pointer warp on {surface:?} refused: {why:?}");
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
            size: Some((200, 100).into()),
            region: None,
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
    fn a_warp_on_the_focused_surface_lands_at_its_point() {
        assert_eq!(judge(ask()), Ok((120.0, 80.0).into()));
    }

    #[test]
    fn a_warp_while_the_shell_holds_the_pointer_is_refused() {
        let a = Ask {
            busy: true,
            ..ask()
        };
        assert_eq!(judge(a), Err(Refused::Busy));
    }

    #[test]
    fn a_surface_outside_the_focused_tree_is_refused() {
        let a = Ask {
            origin: None,
            ..ask()
        };
        assert_eq!(judge(a), Err(Refused::Unfocused));
    }

    #[test]
    fn only_the_latest_enter_serial_is_accepted() {
        let a = Ask {
            serial: Serial::from(6),
            ..ask()
        };
        assert_eq!(judge(a), Err(Refused::Serial));
        let a = Ask {
            last_enter: None,
            ..ask()
        };
        assert_eq!(judge(a), Err(Refused::Serial), "no enter since the leave");
    }

    #[test]
    fn a_point_off_the_surface_is_refused() {
        for at in [(200.0, 10.0), (-0.5, 10.0), (10.0, 100.0)] {
            let a = Ask {
                at: at.into(),
                ..ask()
            };
            assert_eq!(judge(a), Err(Refused::Outside), "{at:?}");
        }
        let a = Ask {
            size: None,
            ..ask()
        };
        assert_eq!(judge(a), Err(Refused::Outside), "an unmapped surface");
        let a = Ask {
            at: (199.5, 99.5).into(),
            ..ask()
        };
        assert_eq!(judge(a), Ok((299.5, 149.5).into()), "the last pixel");
    }

    #[test]
    fn a_point_outside_the_input_region_is_refused() {
        let region = vec![
            (
                RectangleKind::Add,
                Rectangle::new((0, 0).into(), (200, 100).into()),
            ),
            (
                RectangleKind::Subtract,
                Rectangle::new((0, 0).into(), (50, 50).into()),
            ),
        ];
        let a = Ask {
            region: Some(region.clone()),
            ..ask()
        };
        assert_eq!(judge(a), Err(Refused::Outside));
        let a = Ask {
            region: Some(region),
            at: (60.0, 30.0).into(),
            ..ask()
        };
        assert_eq!(judge(a), Ok((160.0, 80.0).into()));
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
        let enter = (h.state.seat.get_pointer())
            .and_then(|p| p.last_enter())
            .expect("an enter");

        assert_eq!(
            h.state.warp(&other, (10.0, 10.0).into(), enter),
            Err(Refused::Unfocused)
        );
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
        let enter = (h.state.seat.get_pointer())
            .and_then(|p| p.last_enter())
            .expect("an enter");
        assert_eq!(h.state.warp(&surface, (10.0, 20.0).into(), enter), Ok(()));
        let (to, origin) = h
            .state
            .pointers
            .focus
            .clone()
            .expect("the client has the pointer");
        assert_eq!(to, surface);
        let local = h.state.pointer_location() - origin;
        assert!(
            (local.x - 10.0).abs() < 1e-9 && (local.y - 20.0).abs() < 1e-9,
            "sent {local:?}"
        );
        assert_eq!(
            (origin.x * 1.5).fract(),
            0.0,
            "{origin:?} is a whole device pixel"
        );
    }
}
