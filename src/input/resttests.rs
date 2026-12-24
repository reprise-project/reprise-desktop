//! A pointer that rests while what lies under it changes.

use super::*;
use crate::harness::{Harness, LEFT, TestClient, Toplevel};

const AT: (f64, f64) = (512.0, 384.0);

/// Two programs' windows, `a` over `b`, the pointer resting on both.
struct Rest {
    h: Harness,
    a: (TestClient, Toplevel),
    b: (TestClient, Toplevel),
}

impl Rest {
    fn new(config: &str) -> Rest {
        let mut h = Harness::with_config(crate::config::Config::parse(config).expect("config"));
        h.output("TEST-1", 1024, 768);
        let (mut ca, mut cb) = (h.connect(), h.connect());
        let b = h.map_toplevel(&mut cb, "b", 600, 400);
        h.state.move_to(b.id, 180, 160);
        let a = h.map_toplevel(&mut ca, "a", 600, 400);
        h.state.move_to(a.id, 200, 140);
        h.pointer_to(AT.0, AT.1);
        let mut r = Rest {
            h,
            a: (ca, a),
            b: (cb, b),
        };
        r.hear();
        r
    }

    fn hear(&mut self) {
        self.h.roundtrip(&mut self.a.0);
        self.h.roundtrip(&mut self.b.0);
    }

    fn hides(&mut self, w: WindowId) {
        self.h.state.set_minimized(w, true);
        self.h.dispatch();
    }

    /// The surface that hears the pointer and the one Reprise last sent it to.
    fn focus(&self) -> (Option<WlSurface>, Option<WlSurface>) {
        let pointer = self.h.state.seat.get_pointer().expect("a pointer");
        let heard = pointer.current_focus().and_then(|f| f.surface().cloned());
        let sent = self.h.state.pointers.focus.as_ref().map(|f| f.0.clone());
        (heard, sent)
    }

    fn surface(&self, w: WindowId) -> WlSurface {
        self.h
            .state
            .win(w)
            .expect("the window")
            .wl_surface()
            .clone()
    }
}

/// Whether the press goes to `a`'s program, else to `b`'s.
type Row = (&'static str, bool, fn(&mut Rest));

const CHANGES: &[Row] = &[
    ("a window opens", false, |r| {
        r.h.map_toplevel(&mut r.b.0, "new", 700, 500);
    }),
    ("the window closes", false, |r| {
        r.a.0.destroy(r.a.1);
    }),
    ("the window is minimized", false, |r| r.hides(r.a.1.id)),
    ("a window is restored", true, |r| {
        r.hides(r.a.1.id);
        r.h.pointer_to(AT.0, AT.1);
        r.h.state.set_minimized(r.a.1.id, false);
    }),
    ("another window comes to the front", false, |r| {
        r.h.state.focus_window(r.b.1.id);
    }),
    ("the window moves off", false, |r| {
        r.h.state.move_to(r.a.1.id, 900, 700);
    }),
    ("the window moves a little", true, |r| {
        r.h.state.move_to(r.a.1.id, 230, 150);
    }),
    ("a window beside the pointer is maximized", true, |r| {
        r.h.state.move_to(r.a.1.id, 900, 700);
        r.h.dispatch();
        r.h.state.set_maximized(r.a.1.id, true);
    }),
    ("another tab is picked", false, |r| {
        r.h.state.join_tabs(r.b.1.id, r.a.1.id, 1, false);
        r.h.state.select_tab(r.a.1.id);
        r.h.dispatch();
        r.h.state.select_tab(r.b.1.id);
    }),
    ("another desktop is shown", false, |r| {
        r.h.state.move_to_desktop(&[r.b.1.id], 1);
        r.h.state.switch_desktop_as(1, false);
    }),
    ("a program's list opens", true, |r| {
        r.h.map_popup_ungrabbed(&mut r.a.0, r.a.1, (800, 700));
    }),
    ("a program's menu opens", true, |r| {
        r.h.map_popup(&mut r.a.0, r.a.1, 800, 700);
    }),
    ("a program's menu closes", true, |r| {
        let menu = r.h.map_popup(&mut r.a.0, r.a.1, 800, 700);
        r.h.pointer_to(AT.0, AT.1);
        r.a.0.hide_popup(&menu);
    }),
    ("Reprise's menu closes", true, |r| {
        let at = (AT.0 as i32 - 5, AT.1 as i32 - 5);
        r.h.state.open_window_menu(r.a.1.id, at, false);
        r.h.pointer_to(AT.0, AT.1);
        r.h.state.close_menu();
    }),
    ("a panel over everything opens", false, |r| {
        r.h.map_flyout(&mut r.b.0);
    }),
    ("a panel over everything closes", true, |r| {
        let panel = r.h.map_flyout(&mut r.b.0);
        panel.destroy();
    }),
    ("the window lets clicks through", false, |r| {
        let surface = r.a.0.side.shells[r.a.1.shell].surface.clone();
        r.a.0.take_no_input_on(&surface);
    }),
    ("a part of the window goes", true, |r| {
        let (_, part) =
            r.h.map_subsurface(&mut r.a.0, r.a.1, (10, 10), (600, 400), !0);
        r.h.pointer_to(AT.0, AT.1);
        part.destroy();
    }),
    ("the desktop is unlocked", false, |r| {
        crate::lockview::lock(&mut r.h.state);
        r.a.0.destroy(r.a.1);
        r.hear();
        crate::lockview::unlock(&mut r.h.state);
    }),
];

#[test]
fn a_press_with_no_motion_before_it_goes_to_what_came_under_the_pointer() {
    let mut wrong = Vec::new();
    for &(what, to_a, change) in CHANGES {
        let mut r = Rest::new("");
        change(&mut r);
        r.hear();
        r.a.0.side.buttons.clear();
        r.b.0.side.buttons.clear();
        let Hit::Surface { origin, .. } = r.h.state.scene_hit(AT.into()) else {
            panic!("{what}: a program lies under the pointer");
        };
        r.h.button(LEFT, true);
        r.h.button(LEFT, false);
        r.hear();
        let click = [(LEFT, true), (LEFT, false)];
        let (heard, other) = if to_a {
            (&r.a.0.side, &r.b.0.side)
        } else {
            (&r.b.0.side, &r.a.0.side)
        };
        let at = (AT.0 - origin.x, AT.1 - origin.y);
        if heard.buttons != click || !other.buttons.is_empty() || heard.pointer_at != at {
            wrong.push(format!(
                "{what}: {:?} at {:?}, not {at:?}; the other {:?}",
                heard.buttons, heard.pointer_at, other.buttons
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_press_or_a_wheel_in_the_turn_of_the_change_goes_to_what_came_under_the_pointer() {
    use smithay::backend::input::{Axis, InputTime};
    use smithay::input::pointer::AxisFrame;
    for wheel in [false, true] {
        let mut r = Rest::new("");
        r.h.state.move_to(r.a.1.id, 900, 700);
        if wheel {
            r.h.from(crate::inputproto::InputSource::Physical, |s| {
                s.handle_axis(AxisFrame::new(InputTime::now()).value(Axis::Vertical, 15.0));
            });
        } else {
            r.h.button(LEFT, true);
        }
        r.hear();
        let heard = |c: &TestClient| (c.side.buttons.len(), c.side.axes.len());
        let once = (usize::from(!wheel), usize::from(wheel));
        assert_eq!((heard(&r.a.0), heard(&r.b.0)), ((0, 0), once));
    }
}

#[test]
fn an_x11_window_that_opens_under_a_resting_pointer_takes_it() {
    let mut r = Rest::new("");
    let Some(x) = r.h.connect_x11() else {
        return;
    };
    let w = r.h.map_x11(&x, "x", 700, 500);
    r.h.until("the pointer enters it", |s| {
        let focus = s.seat.get_pointer().and_then(|p| p.current_focus());
        focus.is_some_and(|f| f == *s.win(w).expect("the window").wl_surface())
    });
}

#[test]
fn a_held_or_hidden_pointer_stays_with_its_window_until_it_is_let_go() {
    use smithay::input::pointer::{CursorIcon, CursorImageStatus};
    type Hold = (&'static str, fn(&mut Rest), fn(&mut Rest));
    let rows: [Hold; 5] = [
        (
            "a button is held",
            |r| r.h.button(LEFT, true),
            |r| r.h.button(LEFT, false),
        ),
        (
            "the pointer is locked",
            |r| {
                // Where a lock that ends puts the pointer: where it is.
                let at = r.a.0.side.pointer_at;
                r.h.lock_pointer(&mut r.a.0, r.a.1, false, at);
                r.h.state.refresh_constraint();
                assert!(r.h.state.pointers.constrained.is_some(), "a has the lock");
            },
            |r| {
                r.h.state.focus_window(r.b.1.id);
                r.h.state.refresh_constraint();
                r.h.state.move_to(r.b.1.id, 180, 160);
            },
        ),
        (
            "the program hides the cursor",
            |r| r.h.state.cursor = CursorImageStatus::Hidden,
            |r| r.h.state.cursor = CursorImageStatus::Named(CursorIcon::Default),
        ),
        (
            "a finger is down",
            |r| {
                r.h.add_touchscreen();
                r.a.0.bind_touch();
                r.hear();
                r.h.finger_down(0, AT.0, AT.1);
            },
            |r| r.h.finger_up(0),
        ),
        (
            "a pen is on a program's window",
            |r| {
                let on = r.surface(r.a.1.id);
                r.h.state.put_pen_on(Some(on));
            },
            |r| r.h.state.put_pen_on(None),
        ),
    ];
    for (what, hold, let_go) in rows {
        let mut r = Rest::new("");
        hold(&mut r);
        r.hear();
        let kept = r.focus();
        assert_eq!(kept.0, Some(r.surface(r.a.1.id)), "{what}: a has it");
        r.h.state.move_to(r.a.1.id, 900, 700);
        r.hear();
        assert_eq!(r.focus(), kept, "{what}");
        let_go(&mut r);
        r.hear();
        let b = Some(r.surface(r.b.1.id));
        assert_eq!(r.focus(), (b.clone(), b), "{what}, and then let go");
    }
}

#[test]
fn a_window_that_comes_under_a_resting_pointer_gets_no_turn_no_keyboard_and_no_raise() {
    let mut r = Rest::new("");
    let mut top = r.h.connect();
    let own = r.h.map_toplevel(&mut top, "own", 100, 60);
    r.h.state.move_to(own.id, 5, 5);
    r.h.dispatch();
    let order = |s: &State| s.windows.iter().map(|w| w.id).collect::<Vec<_>>();
    let was = (r.h.state.turns.count(), order(&r.h.state));
    r.h.state.move_to(r.a.1.id, 900, 700);
    r.hear();
    assert_eq!(r.focus().0, Some(r.surface(r.b.1.id)), "b has it");
    assert_eq!(r.h.state.focused, Some(own.id), "the keyboard stays");
    assert_eq!((r.h.state.turns.count(), order(&r.h.state)), was);
}

#[test]
fn a_change_that_leaves_the_pointer_over_the_same_spot_tells_its_program_nothing() {
    let heard = |r: &Rest| (r.a.0.side.motions, r.a.0.side.pointer_enters);
    for menu in [false, true] {
        let mut r = Rest::new("");
        if menu {
            r.h.map_popup(&mut r.a.0, r.a.1, 800, 700);
        }
        r.hear();
        let was = heard(&r);
        r.h.draw_self(&mut r.a.0, r.a.1, 0xff20_4060);
        r.h.state.move_to(r.b.1.id, 170, 150);
        r.hear();
        assert_eq!(heard(&r), was, "a menu open: {menu}");
        r.h.settle_animations();
        r.h.dispatch();
        super::pointer::SCENE_HITS.set(0);
        r.h.dispatch();
        assert_eq!(super::pointer::SCENE_HITS.get(), 0, "an idle turn");
    }
}

#[test]
fn a_caption_button_that_comes_under_a_resting_pointer_lights_and_shows_its_tip_only_on_motion() {
    let mut r = Rest::new("[appearance]\ninterface = \"blue\"\n");
    let close = FrameHit::Button(reprisekit::frame::CaptionButton::Close);
    let on_close = |h: &Harness, w: WindowId| {
        let f = h.state.win(w).expect("the window").frame_rect();
        let over = |x: i32, y: i32| {
            h.state
                .win(w)
                .unwrap()
                .hit_at(x.into(), y.into(), &h.state.config.theme.metrics)
        };
        (f.y..f.bottom())
            .flat_map(|y| (f.x..f.right()).rev().map(move |x| (x, y)))
            .find(|&(x, y)| over(x, y) == close && over(x - 4, y + 4) == close)
            .map(|(x, y)| (x - 2 - f.x, y + 2 - f.y))
            .expect("a close button")
    };
    let a = r.a.1.id;
    let (dx, dy) = on_close(&r.h, a);
    r.h.state.move_to(a, AT.0 as i32 - dx, AT.1 as i32 - dy);
    r.h.dispatch();
    assert!(r.h.state.win(a).unwrap().hot.is_some(), "it lights");
    assert!(!r.h.state.tooltip.up_or_waiting(), "no tip by itself");
    r.h.pointer_to(AT.0 + 1.0, AT.1);
    assert!(r.h.state.tooltip.up_or_waiting(), "a motion brings it");
}

#[test]
fn the_cursor_takes_the_arrow_of_a_window_edge_the_pointer_comes_to_from_a_program() {
    use smithay::input::pointer::{CursorIcon, CursorImageStatus};
    for moves in [true, false] {
        let mut r = Rest::new("");
        let f = r.h.state.win(r.a.1.id).expect("a").frame_rect();
        let (x, y) = (f.x + 1, f.y + f.height / 2);
        if moves {
            r.h.pointer_to(f64::from(x), f64::from(y));
        } else {
            let (dx, dy) = (AT.0 as i32 - x, AT.1 as i32 - y);
            r.h.state.move_to(r.a.1.id, f.x + dx, f.y + dy);
            r.h.dispatch();
        }
        let arrow = CursorImageStatus::Named(CursorIcon::WResize);
        assert_eq!(r.h.state.cursor, arrow, "the pointer moves: {moves}");
    }
}
