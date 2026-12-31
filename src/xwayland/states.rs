//! `_NET_WM_STATE` of the managed X11 windows: what their programs ask for, and what Reprise writes
//! back.

use smithay::xwayland::X11Surface;
use x11rb::errors::ConnectionError;

use super::tell;
use crate::compositor::State;
use crate::window::WindowId;

impl State {
    /// Writes the state asked for before `apply` weighs it, so one refused is written back: Wine
    /// takes no other state until it hears of the one it asked for. `map_managed` reads it too.
    fn x11_state(
        &mut self,
        x: &X11Surface,
        set: fn(&X11Surface, bool) -> Result<(), ConnectionError>,
        on: bool,
        apply: impl FnOnce(&mut State, WindowId),
    ) {
        if x.is_override_redirect() {
            return;
        }
        tell("state", set(x, on));
        if let Some(w) = self.mapped_x11(x) {
            apply(self, w);
            self.write_x11_state(w);
        }
    }

    pub(super) fn x11_maximize(&mut self, x: &X11Surface, on: bool) {
        self.x11_state(x, X11Surface::set_maximized, on, |s, w| s.set_maximized(w, on));
    }

    pub(super) fn x11_fullscreen(&mut self, x: &X11Surface, on: bool) {
        self.x11_state(x, X11Surface::set_fullscreen, on, |s, w| {
            if s.tabs.ask_fullscreen(w, on) {
                s.set_fullscreen(w, on);
            }
        });
    }

    /// Refused as `reprise_window_v1` is: a sandboxed program keeps no window on top.
    pub(super) fn x11_above(&mut self, x: &X11Surface, on: bool) {
        self.x11_state(x, X11Surface::set_above, on, |s, w| {
            if !on || s.x11_from_host(w) {
                s.ask_on_top(w, on);
            }
        });
    }

    pub(super) fn x11_modal(&mut self, x: &X11Surface, on: bool) {
        self.x11_state(x, X11Surface::set_modal, on, |s, w| s.modal_changed(w, on));
    }

    pub(super) fn x11_stick(&mut self, x: &X11Surface, on: bool) {
        self.x11_state(x, X11Surface::set_sticky, on, |s, w| s.set_all_desktops(w, on));
    }

    pub(super) fn x11_skip_taskbar(&mut self, x: &X11Surface, on: bool) {
        self.x11_state(x, X11Surface::set_skip_taskbar, on, |s, _| s.redraw_taskbars());
    }

    /// Writes the states that Reprise holds, and the window's desktop, back to its X11 client.
    pub fn write_x11_state(&self, w: WindowId) {
        let Some(win) = self.win(w) else {
            return;
        };
        let Some(x) = win.x11() else {
            return;
        };
        let written = x
            .set_maximized(win.maximized)
            .and_then(|()| x.set_fullscreen(win.fullscreen))
            .and_then(|()| x.set_hidden(win.hidden()))
            .and_then(|()| x.set_above(win.on_top));
        tell("state", written);
        self.write_x11_desktop(w);
    }
}

#[cfg(test)]
mod tests {
    use x11rb::protocol::{
        Event,
        xproto::{ChangeWindowAttributesAux, ConnectionExt as _, EventMask},
    };

    use super::*;
    use crate::harness::{
        Harness,
        x11::{X11Client, await_x, x_answer, x_atom, x_once, x_prop32},
    };
    use crate::xwayland::tests::typing_beside_x11;

    const STATE: &str = "_NET_WM_STATE";
    const ABOVE: &str = "_NET_WM_STATE_ABOVE";
    const MODAL: &str = "_NET_WM_STATE_MODAL";
    const STICKY: &str = "_NET_WM_STATE_STICKY";
    const SKIP_TASKBAR: &str = "_NET_WM_STATE_SKIP_TASKBAR";

    type Has = fn(&State, WindowId) -> bool;

    /// A state and whether Reprise has it on a window.
    const STATES: [(&str, Has); 4] = [
        (ABOVE, |s, w| s.win(w).is_some_and(|x| x.on_top)),
        (MODAL, |s, w| s.win(w).is_some_and(|x| x.is_modal())),
        (STICKY, |s, w| s.desktop_of(w).is_none()),
        (SKIP_TASKBAR, |s, w| s.bars[0].slots.iter().all(|b| !b.windows.contains(&w))),
    ];

    /// Waits for `want`; what X says in the end.
    fn read(h: &mut Harness, x: &X11Client, xid: u32, state: &str, want: bool) -> bool {
        x_answer(h, x, &want, |c| x_prop32(c, xid, STATE).contains(&x_atom(c, state)))
    }

    /// `x` asks for `state` on or off on mapped `w`, and Reprise has heard it.
    fn ask(h: &mut Harness, x: &X11Client, w: WindowId, state: &str, on: bool) {
        x.ask(h.x11_id(w), STATE, [on.into(), x.atom(state), 0, 1, 0]);
        h.x11_handled(x, w, &format!("{state} {on}"));
    }

    #[test]
    fn a_state_an_x11_program_asks_for_is_listed_done_and_read_back() {
        let (mut h, x, _other) = typing_beside_x11();
        let root = x.root();
        let w = h.map_x11(&x, "test.player", 200, 150);
        let xid = h.x11_id(w);
        for (state, has) in STATES {
            let listed = |c: &_, state: &str| {
                x_prop32(c, root, "_NET_SUPPORTED").contains(&x_atom(c, state))
            };
            assert!(x_once(&mut h, &x, |c| listed(c, state)), "{state}");
            for on in [true, false] {
                ask(&mut h, &x, w, state, on);
                assert_eq!(has(&h.state, w), on, "{state} {on}");
                assert_eq!(read(&mut h, &x, xid, state, on), on, "{state} {on}");
            }
            let early = h.map_x11_atoms(&x, "test.player", (200, 150), &[(STATE, &[state])]);
            assert!(has(&h.state, early), "{state} before the map");
            let xid = h.x11_id(early);
            assert!(read(&mut h, &x, xid, state, true), "{state} before the map");
            for unserved in ["BELOW", "SHADED", "SKIP_PAGER"] {
                let unserved = format!("_NET_WM_STATE_{unserved}");
                assert!(!x_once(&mut h, &x, |c| listed(c, &unserved)), "{unserved}");
            }
        }
    }

    #[test]
    fn an_x11_program_reads_what_the_window_menu_changed() {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let x = h.connect_x11();
        let w = h.map_x11(&x, "test.player", 200, 150);
        let xid = h.x11_id(w);
        for on in [true, false] {
            h.state.set_on_top(w, on);
            assert_eq!(read(&mut h, &x, xid, ABOVE, on), on);
            h.state.set_all_desktops(w, on);
            assert_eq!(read(&mut h, &x, xid, STICKY, on), on);
        }
    }

    #[test]
    fn an_x11_window_shown_again_is_on_top_only_where_its_program_asked_anew() {
        let (mut h, x, _other) = typing_beside_x11();
        let w = h.map_x11_atoms(&x, "test.player", (200, 150), &[(STATE, &[ABOVE])]);
        let xid = h.hide_x11(&x, w);
        x.set_atoms(xid, STATE, &[]);
        let w = h.show_x11(&x, xid);
        assert!(!h.state.win(w).unwrap().on_top);
    }

    #[test]
    fn a_sandboxed_x11_program_keeps_no_window_on_top_and_hears_so() {
        let (mut h, x, _other) = typing_beside_x11();
        let snap = "snap.giraffe.giraffe-0b7a2c1e-5d3f-4a8b-9c6d-1e2f3a4b5c6d.scope";
        let host =
            std::mem::replace(&mut h.state.xwayland.proc, crate::sandbox::test_proc(snap, None));
        let early = h.map_x11_atoms(&x, "test.player", (200, 150), &[(STATE, &[ABOVE])]);
        assert!(!h.state.win(early).unwrap().on_top, "before the map");
        let claims_init = ("_NET_WM_PID", &[1][..]);
        let w = h.map_x11_set(&x, "test.player", (200, 150), claims_init);
        assert_eq!(h.state.client_pid(w), Some(std::process::id() as i32), "its connection's");
        let xid = h.x11_id(w);
        let events = ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE);
        x.conn().change_window_attributes(xid, &events).unwrap();
        ask(&mut h, &x, w, ABOVE, true);
        assert!(!h.state.win(w).unwrap().on_top);
        let state = x_once(&mut h, &x, |c| x_atom(c, STATE));
        x_once(&mut h, &x, |c| {
            await_x(c, |e| matches!(e, Event::PropertyNotify(p) if p.atom == state).then_some(()))
        });
        assert!(!read(&mut h, &x, xid, ABOVE, false));

        h.state.xwayland.proc = host;
        let w = h.map_x11(&x, "test.player", 200, 150);
        ask(&mut h, &x, w, ABOVE, true);
        assert!(h.state.win(w).unwrap().on_top, "the same program out of its sandbox");
    }

    #[test]
    fn an_x11_box_that_turns_modal_takes_the_keyboard_from_its_owner_alone() {
        for (what, takes) in [("its owner", true), ("the lock", false), ("a prompt", false)] {
            let mut h = Harness::new();
            h.output("TEST-1", 1024, 768);
            let x = h.connect_x11();
            let owner = h.map_x11(&x, "test.editor", 400, 300);
            let xid = h.x11_id(owner);
            let unfocused = ("_NET_WM_USER_TIME", &[0][..]);
            let dialog = h.map_x11_owned_set(&x, "test.editor", (120, 80), xid, unfocused);
            assert_eq!(h.state.focused, Some(owner), "{what}");
            let mut asker = h.connect_as(crate::mapfocus::TEST_PROMPT_PID);
            let front = match what {
                "the lock" => {
                    crate::lockview::lock(&mut h.state);
                    h.dispatch();
                    h.state.focused
                }
                "a prompt" => Some(h.map_toplevel(&mut asker, "reprise.polkit", 300, 200).id),
                _ => Some(dialog),
            };
            ask(&mut h, &x, dialog, MODAL, true);
            assert_eq!(h.state.focused, front, "{what}");
            assert_eq!(h.state.focused == Some(dialog), takes, "{what}");
        }
    }
}
