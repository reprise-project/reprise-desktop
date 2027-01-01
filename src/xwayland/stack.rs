//! The X stacking order of the managed windows. Whichever surface the pointer is sent to, Xwayland
//! gives clicks, the wheel and hover to the top X window there, so X stacks its windows as the
//! desktop shows them, and one whose client does not show lies below all that do.

use smithay::xwayland::{X11Surface, xwm::X11Window};

use crate::compositor::State;

/// What X was last told.
#[derive(Default)]
pub(super) struct Told {
    /// The scene's count of changes when `order` was read from it.
    changes: u64,
    /// The managed windows, the top one first.
    order: Vec<X11Window>,
}

impl Told {
    /// X put `window` over all others.
    pub(super) fn raised(&mut self, window: X11Window) {
        self.order.retain(|&w| w != window);
        self.order.insert(0, window);
    }
}

impl State {
    /// Runs before the turn's pointer events are flushed, so Xwayland is sent the order first.
    pub fn refresh_x11_stack(&mut self) {
        let (scene, told) = (&self.scene, &mut self.xwayland.told_stack);
        let changes = scene.changes();
        let Some(wm) = self.xwayland.wm.as_mut().filter(|_| told.changes != changes) else {
            return;
        };
        told.changes = changes;
        let mut windows: Vec<(&X11Surface, bool)> = crate::window::stacked(scene, &self.windows)
            .rev()
            .filter(|w| !w.override_redirect)
            .filter_map(|w| Some((w.x11()?, scene.coords(w.content)?.1)))
            .collect();
        windows.sort_by_key(|&(_, shown)| !shown);
        let order: Vec<X11Window> = windows.iter().map(|(x, _)| x.window_id()).collect();
        if told.order == order {
            return;
        }
        told.order = order;
        let stacked = wm.update_stacking_order_downwards(windows.into_iter().map(|(x, _)| x));
        super::tell("stack", stacked);
    }
}

#[cfg(test)]
mod tests {
    use x11rb::{protocol::xproto::ConnectionExt as _, rust_connection::RustConnection};

    use super::*;
    use crate::harness::{
        Harness,
        x11::{X11Client, await_x, x_answer, x_once},
    };
    use crate::window::WindowId;
    use crate::xwayland::{helper::top_of, tests::typing_beside_x11};

    /// A window its program shows without the keyboard.
    fn map_unfocused(h: &mut Harness, x: &X11Client) -> WindowId {
        h.map_x11_set(x, "tool", (300, 200), ("_NET_WM_USER_TIME", &[0]))
    }

    /// Asserts that the X server stacks `want` in this order, the top one first.
    #[track_caller]
    fn assert_stacked(h: &mut Harness, x: &X11Client, want: &[WindowId], what: &str) {
        let want: Vec<X11Window> = want.iter().map(|&w| h.x11_id(w)).collect();
        let root = x.root();
        let stacked = |c: &RustConnection| {
            let tops = c.query_tree(root).unwrap().reply().unwrap().children;
            let mut found = want.clone();
            found.sort_by_cached_key(|&w| {
                let top = top_of(c, root, w);
                std::cmp::Reverse(tops.iter().position(|&t| t == top))
            });
            found
        };
        assert_eq!(x_answer(h, x, &want, stacked), want, "{what}");
    }

    #[test]
    fn an_x11_window_that_does_not_show_lies_under_those_that_do() {
        type Hide = fn(&mut State, WindowId, [WindowId; 2]);
        let ways: [(&str, Hide); 4] = [
            ("minimized", |s, _, [_, w]| s.set_minimized(w, true)),
            ("on another desktop", |s, _, [_, w]| s.move_to_desktop(&[w], 1)),
            ("rolled up", |s, _, [_, w]| s.set_shaded(w, true)),
            ("a hidden tab", |s, files, [under, w]| {
                s.join_tabs(w, under, 1, false);
                s.focus_window(files);
                s.select_tab(under);
            }),
        ];
        let (mut h, x, (_files, files)) = typing_beside_x11();
        for (what, hide) in ways {
            let [under, w] = [(); 2].map(|()| map_unfocused(&mut h, &x));
            assert_stacked(&mut h, &x, &[w, under], what);
            hide(&mut h.state, files, [under, w]);
            assert_stacked(&mut h, &x, &[under, w], what);
        }
    }

    #[test]
    fn x11_windows_kept_on_top_lie_over_the_others_in_the_desktops_order() {
        let (mut h, x, _files) = typing_beside_x11();
        let [a, b, c, d, e] = [(); 5].map(|()| map_unfocused(&mut h, &x));
        h.state.set_on_top(a, true);
        h.state.set_on_top(c, true);
        assert_stacked(&mut h, &x, &[c, a, e, d, b], "two of five");
        // Already the top one of the others: the order stays the same, and X raised it.
        h.state.focus_window(e);
        assert_stacked(&mut h, &x, &[c, a, e, d, b], "the active one too");
    }

    #[test]
    fn an_x11_window_that_maps_behind_another_lies_under_it_and_its_menu() {
        let (mut h, x, _files) = typing_beside_x11();
        let active = h.map_x11(&x, "editor", 300, 200);
        h.state.focus_window(active);
        // Of another program than the one that maps next.
        h.state.win_mut(active).unwrap().x11_pid = Some(i32::MAX - 860);
        let menu = h.map_x11_override(&x, 80, 40, Some("_NET_WM_WINDOW_TYPE_POPUP_MENU"));
        let late = map_unfocused(&mut h, &x);
        assert_eq!(h.state.focused, Some(active));
        assert_stacked(&mut h, &x, &[menu, active, late], "behind");
        h.state.focus_window(late);
        assert_stacked(&mut h, &x, &[late, menu, active], "clicked");
    }
    #[test]
    fn the_wheel_in_a_hole_of_an_x11_window_goes_to_the_x11_window_below() {
        use smithay::backend::input::{Axis, AxisSource, InputTime};
        use x11rb::protocol::{Event, xproto::*};

        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let x = h.connect_x11();
        let below = h.map_x11(&x, "below", 400, 200);
        let xid = Harness::create_x11(&x, "above", (300, 200), None, &[], None);
        let part = |width| [Rectangle { x: 0, y: 0, width, height: 200 }];
        x.cut_out(xid, Some(&part(100)));
        let above = h.show_x11(&x, xid);
        for w in [below, above] {
            h.state.move_to(w, 100, 100);
            let heard = ChangeWindowAttributesAux::new().event_mask(EventMask::BUTTON_PRESS);
            x.conn().change_window_attributes(h.x11_id(w), &heard).unwrap();
        }
        let frame = h.state.win(above).unwrap().geom.client;
        // `w` hears the wheel at column `at` of the two windows.
        let hears = |h: &mut Harness, w: WindowId, at: i32, what: &str| {
            let want = h.x11_id(w);
            h.x11_handled(&x, above, what);
            h.pointer_to(f64::from(100 + frame.x + at), f64::from(100 + frame.y + 50));
            let end = std::time::Instant::now() + crate::harness::CEILING;
            loop {
                let notch = smithay::input::pointer::AxisFrame::new(InputTime::now())
                    .source(AxisSource::Wheel)
                    .value(Axis::Vertical, 15.0)
                    .v120(Axis::Vertical, 120);
                h.from(crate::inputproto::InputSource::Physical, |s| s.handle_wheel(notch));
                let heard = x_once(h, &x, |c| {
                    await_x(c, |e| match e {
                        Event::ButtonPress(e) => Some(e.event),
                        _ => None,
                    })
                });
                // Xwayland may take the wheel before the window manager's last request.
                if heard == want {
                    break;
                }
                assert!(std::time::Instant::now() < end, "{what}");
            }
        };
        hears(&mut h, below, 200, "opened with a hole");
        x.cut_out(xid, Some(&part(300)));
        hears(&mut h, above, 200, "the hole closed");
        x.cut_out(xid, Some(&part(100)));
        hears(&mut h, below, 200, "cut out again");
        x.cut_out(xid, None);
        x.conn().configure_window(xid, &ConfigureWindowAux::new().width(400)).unwrap();
        h.x11_handled(&x, above, "wider");
        h.x11_settle(above);
        hears(&mut h, above, 350, "whole and wider");
    }
}
