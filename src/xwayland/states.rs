//! `_NET_WM_STATE` of the managed X11 windows: what their programs ask for, and what Reprise writes
//! back.

use std::path::Path;

use reprisefs::apps::{AppEntry, exec_argv};
use reprisefs::wine::is_loader;
use smithay::xwayland::X11Surface;
use x11rb::errors::ConnectionError;

use super::tell;
use crate::compositor::State;
use crate::window::{Window, WindowId};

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

    pub(super) fn x11_minimize(&mut self, x: &X11Surface) {
        self.x11_state(x, X11Surface::set_hidden, true, |s, w| s.set_minimized(w, true));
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

    /// A second start may bring a hidden window up only where its program hears that it is
    /// minimized. An entry in Wine that names no class may start any program there.
    pub(crate) fn tell_started(&mut self, entry: &AppEntry) {
        let wine = entry.startup_wm_class.is_none()
            && exec_argv(&entry.exec_line).iter().any(|arg| is_loader(Path::new(arg)));
        self.tell_minimized(|s, win| {
            s.app_of(win.id).as_ref() == Some(&entry.id) || wine && s.runs_in_wine(win.id)
        });
    }

    /// Until then they take themselves for shown. Those in Wine stay down at the next Show Desktop
    /// or shake, as Wine would take one back behind another for the active window.
    pub(crate) fn tell_minimized(&mut self, its: impl Fn(&State, &Window) -> bool) {
        let told: Vec<_> = (self.windows.iter())
            .filter(|w| w.minimized && its(self, w))
            .filter_map(|w| Some((w.id, w.x11()?.clone())))
            .collect();
        for (w, x) in told {
            tell("hidden", x.set_hidden(true));
            if self.runs_in_wine(w) {
                self.shown_desktops.forget(w);
                self.wm.shake.forget(w);
            }
        }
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
            .and_then(|()| if win.hidden() { Ok(()) } else { x.set_hidden(false) })
            .and_then(|()| x.set_above(win.on_top));
        tell("state", written);
        self.write_x11_desktop(w);
    }
}

#[cfg(test)]
mod tests {
    use x11rb::connection::Connection as _;
    use x11rb::protocol::{
        Event,
        xproto::{AtomEnum, ChangeWindowAttributesAux, ConnectionExt as _, EventMask, PropMode},
    };
    use x11rb::wrapper::ConnectionExt as _;

    use super::*;
    use crate::config::Action;
    use crate::harness::{
        Harness,
        x11::{X11Client, await_x, x_answer, x_atom, x_once, x_prop32},
    };
    use crate::xwayland::tests::typing_beside_x11;

    const STATE: &str = "_NET_WM_STATE";
    const ABOVE: &str = "_NET_WM_STATE_ABOVE";
    const HIDDEN: &str = "_NET_WM_STATE_HIDDEN";
    const MODAL: &str = "_NET_WM_STATE_MODAL";
    const STICKY: &str = "_NET_WM_STATE_STICKY";
    const SKIP_TASKBAR: &str = "_NET_WM_STATE_SKIP_TASKBAR";
    const NORMAL: u32 = 1;
    const ICONIC: u32 = 3;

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

    fn told(h: &mut Harness, x: &X11Client, xid: u32, want: u32) -> Option<u32> {
        x_answer(h, x, &Some(want), |c| x_prop32(c, xid, "WM_STATE").first().copied())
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
    fn a_form_out_of_the_taskbar_has_the_button_of_an_owner_that_draws_nothing() {
        let (mut h, x, (_files, typing)) = typing_beside_x11();
        // No size and an empty shape, as the application window of a Delphi program.
        let owner = Harness::create_x11(&x, "game.exe", (1, 1), None, &[], None);
        x.cut_out(owner, Some(&[]));
        let (name, text) = (AtomEnum::WM_NAME, AtomEnum::STRING);
        (x.conn().change_property8(PropMode::REPLACE, owner, name, text, b"Game")).expect("title");
        let form = |x: &X11Client, owner, props: &[(&str, &[u32])]| {
            let id = Harness::create_x11(x, "game.exe", (300, 200), Some(owner), props, None);
            x.set_atoms(id, STATE, &[SKIP_TASKBAR]);
            id
        };
        let splash = form(&x, owner, &[("_MOTIF_WM_HINTS", &[2, 0, 0, 0, 0])]);
        let main = form(&x, owner, &[]);
        let never_shown = form(&x, owner, &[]);
        let second = form(&x, never_shown, &[]);
        let buttons = |s: &State| -> Vec<(WindowId, String)> {
            (s.bars[0].slots.iter().flat_map(|b| &b.windows))
                .filter(|&&w| w != typing)
                .map(|&w| (w, s.window_name(w)))
                .collect()
        };
        let game = |w| vec![(w, "Game".to_string())];
        h.state.switch_desktop(1);
        let early = h.show_x11(&x, main);
        // One that asks for attention blinks, which draws the taskbar again.
        h.state.focus_window(early);
        h.run_for(1000);
        assert_eq!(buttons(&h.state), [], "no owner yet");
        x.conn().map_window(owner).expect("map_window");
        x.conn().flush().expect("X flush");
        h.until("its owner comes", |s| buttons(s) == game(early));
        h.hide_x11(&x, early);
        let mut places = Vec::new();
        for (round, desktop) in [None, Some(0), Some(1)].into_iter().enumerate() {
            let other = h.show_x11(&x, second);
            assert_eq!(buttons(&h.state), game(other), "round {round}, the second form alone");
            let form = h.show_x11(&x, main);
            places.push(h.state.win(form).unwrap().frame_rect());
            assert_eq!(buttons(&h.state), game(form), "round {round}, two forms");
            h.state.focus_window(other);
            let active = h.state.active_task_window();
            assert_eq!(active, Some(form), "round {round}, the second in front");
            h.hide_x11(&x, other);
            assert_eq!(buttons(&h.state), game(form), "round {round}");
            h.state.set_all_desktops(form, desktop.is_none());
            if let Some(n) = desktop {
                h.state.move_to_desktop(&[form], n);
                h.state.switch_desktop(n);
            }
            h.state.focus_window(form);
            h.hide_x11(&x, form);
            assert_eq!(buttons(&h.state), [], "round {round}, no form and not minimized");
            x.ask(owner, "WM_CHANGE_STATE", [3, 0, 0, 0, 0]);
            h.until("its owner has the button", |s| !buttons(s).is_empty());
            let app = h.state.window_for_x11_id(owner).expect("the owner");
            assert_eq!(buttons(&h.state), game(app), "round {round}, minimized");
            let win = h.state.win(app).unwrap();
            assert!(win.minimized && !win.placeable() && !win.can_maximize(), "round {round}");
            assert!(win.keyboard_seq.is_none() && win.attention.is_none(), "round {round}");
            assert_eq!(h.state.desktop_of(app), desktop, "round {round}, minimized");
            let left_up = h.show_x11(&x, second);
            assert_eq!(buttons(&h.state), game(app), "round {round}, minimized but for a box");
            h.hide_x11(&x, left_up);
            h.state.set_minimized(app, false);
        }
        assert!(places.iter().all(|p| *p == places[0]), "minimized and back: {places:?}");
        let alone = h.show_x11(&x, splash);
        assert_eq!(buttons(&h.state), game(alone));
        let form = h.show_x11(&x, main);
        let app = h.state.window_for_x11_id(owner).expect("the owner");
        h.state.handle_commit(app);
        assert_eq!(buttons(&h.state), game(form), "its owner is painted once more");
        x.conn().unmap_window(owner).expect("unmap_window");
        x.conn().flush().expect("X flush");
        h.until("its program hides the owner", |s| buttons(s).is_empty());
        x.set_atoms(owner, STATE, &[SKIP_TASKBAR]);
        x.conn().map_window(owner).expect("map_window");
        x.conn().flush().expect("X flush");
        h.until("the owner is back", |s| s.window_for_x11_id(owner).is_some());
        assert_eq!(buttons(&h.state), [], "an owner out of the taskbar");
    }

    #[test]
    fn show_desktop_and_a_shake_leave_it_to_an_x11_program_to_be_minimized() {
        let (mut h, x, (_files, typing)) = typing_beside_x11();
        h.state.config.window_shake = true;
        let w = h.map_x11(&x, "test.player", 200, 150);
        let xid = h.x11_id(w);
        for (way, itself) in [(Action::ShowDesktop, false), (Action::MinimizeOthers, true)] {
            h.state.focus_window(typing);
            h.state.run_action(&way, 0);
            assert!(h.state.win(w).unwrap().minimized, "{way:?}");
            ask(&mut h, &x, w, ABOVE, true);
            assert!(read(&mut h, &x, xid, ABOVE, true), "{way:?}");
            assert!(read(&mut h, &x, xid, HIDDEN, true), "{way:?}");
            assert_eq!(x.first_value(xid, "WM_STATE"), Some(NORMAL), "{way:?}");
            if itself {
                x.ask(xid, "WM_CHANGE_STATE", [ICONIC, 0, 0, 0, 0]);
                assert_eq!(told(&mut h, &x, xid, ICONIC), Some(ICONIC), "{way:?}, by itself");
            }
            h.state.run_action(&way, 0);
            assert!(!h.state.win(w).unwrap().minimized, "{way:?}");
            assert_eq!(told(&mut h, &x, xid, NORMAL), Some(NORMAL), "{way:?}, back");
            assert!(!read(&mut h, &x, xid, HIDDEN, false), "{way:?}, back");
            ask(&mut h, &x, w, ABOVE, false);
        }
    }

    #[test]
    fn a_start_tells_its_programs_windows_that_show_desktop_minimized_them() {
        use crate::harness::app;
        let class = |class: &str, entry| reprisefs::apps::AppEntry {
            startup_wm_class: Some(class.to_string()),
            ..entry
        };
        let pad = class("pad.exe", app("wine-Programs-Pad.desktop", "Pad", "wine pad.lnk"));
        let any = app("text.desktop", "Pad", "wine start %f");
        let other = class("x.exe", app("x.desktop", "X", "wine x"));
        let (wine, tool) = ("app-reprise-wine-1ax2.scope", "app-reprise-tool-1.scope");
        for (what, started, runs_in, minimized) in [
            ("its own entry", pad.clone(), wine, true),
            ("its own entry outside Wine", pad.clone(), tool, true),
            ("Wine's for a type of file", any, wine, true),
            ("another program's in Wine", other, wine, false),
            ("one outside Wine", app("text.desktop", "Text", "text %f"), wine, false),
        ] {
            for way in [Action::ShowDesktop, Action::MinimizeOthers] {
                let what = format!("{what}, {way:?}");
                let (mut h, x, (_files, typing)) = typing_beside_x11();
                h.state.config.window_shake = true;
                h.state.xwayland.proc = crate::sandbox::test_proc(runs_in, None);
                h.state.app_index = vec![pad.clone(), started.clone()];
                crate::spawn::record();
                let w = h.map_x11(&x, "pad.exe", 200, 150);
                h.state.focus_window(typing);
                h.state.run_action(&way, 0);
                // The event of Show Desktop's own mark would send the next write along.
                h.x11_handled(&x, w, "hidden");
                h.state.launch_entry(&started);
                let x11 = h.state.win(w).unwrap().x11().unwrap();
                assert_eq!(x11.is_hidden(), minimized, "{what}");
                let (xid, want) = (h.x11_id(w), if minimized { ICONIC } else { NORMAL });
                assert_eq!(told(&mut h, &x, xid, want), Some(want), "{what}");
                h.state.run_action(&way, 0);
                let stays = minimized && runs_in == wine;
                assert_eq!(h.state.win(w).unwrap().minimized, stays, "{what}, once more");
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
