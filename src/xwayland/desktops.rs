//! Reprise's desktops as X11 programs see them: the root window's `_NET_NUMBER_OF_DESKTOPS`,
//! `_NET_CURRENT_DESKTOP` and `_NET_DESKTOP_NAMES`, and each managed window's `_NET_WM_DESKTOP`,
//! written where they changed at the end of a loop turn that set `Toplevels::dirty`. A program's request to move a window
//! or show a desktop takes the window menu's and the pager's paths.

use smithay::xwayland::{X11Surface, xwm::SpaceAssignment};

use crate::compositor::State;
use crate::desktops::Desktops;
use crate::window::WindowId;

/// What the root window was last told: the desktops and `[workspaces] names`.
pub(super) type Told = (Desktops, Vec<String>);

/// `_NET_WM_DESKTOP` for a window on desktop `desktop`, None for one on every desktop.
fn assignment(desktop: Option<usize>) -> SpaceAssignment {
    match desktop {
        Some(n) => SpaceAssignment::Single(index(n)),
        None => SpaceAssignment::All,
    }
}

/// Desktop `n` as an X index; never the all-desktops value.
fn index(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX).min(u32::MAX - 1)
}

/// The desktop an X index names among `count`, None past the last.
fn desktop(index: u32, count: usize) -> Option<usize> {
    usize::try_from(index).ok().filter(|&n| n < count)
}

/// The desktop a program set on its window before map, None on every desktop as `desktop_of`
/// reads it; no choice for no property or a desktop past the last.
fn premap(asked: Option<SpaceAssignment>, count: usize) -> Option<Option<usize>> {
    match asked? {
        SpaceAssignment::All => Some(None),
        SpaceAssignment::Single(i) => desktop(i, count).map(Some),
    }
}

impl State {
    /// Puts X11 window `w`, mapping without a parent or a rule's desktop, where its program set
    /// `_NET_WM_DESKTOP` before map.
    pub(crate) fn x11_premap_desktop(&mut self, w: WindowId) {
        let count = self.desktops.count;
        let Some(win) = self.win_mut(w) else {
            return;
        };
        match win.x11().and_then(|x| premap(x.space_assignment(), count)) {
            Some(None) => win.sticky = true,
            Some(Some(n)) => win.desktop = n,
            None => {}
        }
    }

    /// The `_NET_WM_DESKTOP` Reprise gives window `w`: its owner chain's desktop.
    fn x11_assignment(&self, w: WindowId) -> SpaceAssignment {
        assignment(self.desktop_of(w))
    }

    /// Writes the root window's desktops where they changed since last told, and each mapped X11
    /// window's desktop where it differs from the one X has; whether it wrote any.
    pub fn refresh_x11_desktops(&mut self) -> bool {
        let Some(wm) = self.xwayland.wm.as_mut() else {
            return false;
        };
        let mut wrote = false;
        let (d, names) = (self.desktops, &self.config.workspace_names);
        if (self.xwayland.told_desktops.as_ref()).is_none_or(|t| t.0 != d || t.1 != *names) {
            let shown: Vec<String> = (0..d.count)
                .map(|n| crate::config::desktop_name(names, n))
                .collect();
            let shown: Vec<&str> = shown.iter().map(String::as_str).collect();
            wrote = true;
            match wm.set_spaces(index(d.count), index(d.current), &shown) {
                Ok(()) => self.xwayland.told_desktops = Some((d, names.clone())),
                Err(e) => log::debug!("x11 desktops: {e}"),
            }
        }
        for win in self
            .windows
            .iter()
            .filter(|w| w.mapped && !w.override_redirect)
        {
            if let Some(x) = win.x11() {
                let want = self.x11_assignment(win.id);
                if x.space_assignment() != Some(want) {
                    write(x, want);
                    wrote = true;
                }
            }
        }
        wrote
    }

    /// Writes `w`'s desktop to X whatever X has: a program learns it at map and after a refusal.
    pub(super) fn write_x11_desktop(&self, w: WindowId) {
        if let Some(x) = self.win(w).and_then(|w| w.x11()) {
            write(x, self.x11_assignment(w));
        }
    }

    /// An X11 program asks to put `x` on desktop `asked`: on every desktop, or on one of them as the
    /// window menu moves it. A desktop past the last is refused.
    pub(super) fn x11_desktop_request(&mut self, x: &X11Surface, asked: SpaceAssignment) {
        let Some(w) = self.mapped_x11(x) else {
            return;
        };
        match asked {
            SpaceAssignment::All => self.set_all_desktops(w, true),
            SpaceAssignment::Single(i) => {
                let Some(n) = desktop(i, self.desktops.count) else {
                    return;
                };
                self.set_all_desktops(w, false);
                self.move_to_desktop(&[w], n);
            }
        }
    }

    /// An X11 pager asks to show desktop `index`, as a click on the pager does.
    pub(super) fn x11_current_desktop_request(&mut self, index: u32) {
        if let Some(n) = desktop(index, self.desktops.count) {
            self.switch_desktop(n);
        }
    }
}

fn write(x: &X11Surface, assignment: SpaceAssignment) {
    if let Err(e) = x.set_space_assignment(Some(assignment)) {
        log::debug!("x11 desktop: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_desktop_is_its_index_and_every_desktop_the_all_value() {
        assert_eq!(assignment(Some(0)), SpaceAssignment::Single(0));
        assert_eq!(assignment(Some(3)), SpaceAssignment::Single(3));
        assert_eq!(assignment(None), SpaceAssignment::All);
        assert_eq!(
            assignment(Some(usize::MAX)),
            SpaceAssignment::Single(0xFFFF_FFFE),
            "a desktop index never reads as every desktop"
        );
    }

    #[test]
    fn a_requested_desktop_past_the_last_is_none() {
        assert_eq!(desktop(0, 4), Some(0));
        assert_eq!(desktop(3, 4), Some(3));
        assert_eq!(desktop(4, 4), None);
        assert_eq!(desktop(0xFFFF_FFFE, 4), None);
    }

    #[test]
    fn a_desktop_set_before_map_is_no_choice_when_unset_or_past_the_last() {
        let premap = |a, count| premap(Some(a), count);
        assert_eq!(premap(SpaceAssignment::All, 3), Some(None));
        assert_eq!(premap(SpaceAssignment::Single(2), 3), Some(Some(2)));
        assert_eq!(premap(SpaceAssignment::Single(0), 3), Some(Some(0)));
        assert_eq!(premap(SpaceAssignment::Single(3), 3), None);
        assert_eq!(premap(SpaceAssignment::Single(0xFFFF_FFFE), 3), None);
        assert_eq!(super::premap(None, 3), None, "no property is no choice");
    }

    use x11rb::{
        connection::Connection as _,
        protocol::xproto::{AtomEnum, ClientMessageEvent, ConnectionExt as _, EventMask, PropMode},
        rust_connection::RustConnection,
        wrapper::ConnectionExt as _,
    };

    use crate::harness::{
        Harness,
        x11::{X11Client, x_answer, x_once},
    };

    const ALL: u32 = 0xFFFF_FFFF;

    /// A harness with three desktops, the first named "Work", and an X client; None without
    /// Xwayland.
    fn three_desktops() -> Option<(Harness, X11Client)> {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.config.workspace_names = vec!["Work".into()];
        h.state.set_desktop_count(3);
        let x = h.connect_x11()?;
        Some((h, x))
    }

    fn atom(conn: &RustConnection, name: &str) -> u32 {
        (conn.intern_atom(false, name.as_bytes()).unwrap())
            .reply()
            .unwrap()
            .atom
    }

    /// Window `window`'s property `name` as 32-bit values, empty when unset.
    fn prop32(conn: &RustConnection, window: u32, name: &str) -> Vec<u32> {
        (conn.get_property(false, window, atom(conn, name), AtomEnum::ANY, 0, 1024))
            .unwrap()
            .reply()
            .unwrap()
            .value32()
            .map(Iterator::collect)
            .unwrap_or_default()
    }

    fn xid(h: &Harness, w: WindowId) -> u32 {
        (h.state.win(w))
            .and_then(|w| w.x11())
            .map(|x| x.window_id())
            .expect("an X11 window")
    }

    /// The X client sends the root window an EWMH message `name` about `window`.
    fn ask(x: &X11Client, window: u32, name: &str, data: [u32; 5]) {
        let conn = x.conn();
        let event = ClientMessageEvent::new(32, window, atom(conn, name), data);
        let mask = EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY;
        conn.send_event(false, x.root(), mask, event).unwrap();
        conn.flush().unwrap();
    }

    #[test]
    fn an_x11_window_reads_its_desktop_as_it_moves_and_the_all_value_on_every_desktop() {
        let Some((mut h, x)) = three_desktops() else {
            return;
        };
        let w = h.map_x11(&x, "test.desk", 200, 150);
        let id = xid(&h, w);
        let read = |want: u32, h: &mut Harness| {
            x_answer(h, &x, &vec![want], |c| prop32(c, id, "_NET_WM_DESKTOP"))
        };
        assert_eq!(read(0, &mut h), [0], "a window mapped on desktop 1 reads 0");
        h.state.move_to_desktop(&[w], 2);
        assert_eq!(read(2, &mut h), [2], "moved to desktop 3 it reads 2");
        h.state.set_all_desktops(w, true);
        assert_eq!(
            read(ALL, &mut h),
            [ALL],
            "on every desktop it reads 0xFFFFFFFF"
        );
        h.state.set_all_desktops(w, false);
        assert_eq!(
            read(0, &mut h),
            [0],
            "back on the shown desktop 1 it reads 0"
        );
    }

    #[test]
    fn the_root_window_holds_the_desktop_count_the_shown_desktop_and_the_names() {
        let Some((mut h, x)) = three_desktops() else {
            return;
        };
        h.map_x11(&x, "test.desk", 200, 150);
        let root = x.root();
        h.state.switch_desktop(1);
        let current = x_answer(&mut h, &x, &vec![1], |c| {
            prop32(c, root, "_NET_CURRENT_DESKTOP")
        });
        assert_eq!(current, [1], "desktop 2 shows");
        let count = x_once(&mut h, &x, |c| prop32(c, root, "_NET_NUMBER_OF_DESKTOPS"));
        assert_eq!(count, [3]);
        let names = x_once(&mut h, &x, |c| {
            let names = atom(c, "_NET_DESKTOP_NAMES");
            (c.get_property(false, root, names, AtomEnum::ANY, 0, 1024))
                .unwrap()
                .reply()
                .unwrap()
                .value
        });
        assert_eq!(names, b"Work\0Desktop 2\0Desktop 3\0");
        let (supported, wanted) = x_once(&mut h, &x, |c| {
            let wanted: Vec<u32> = ["_NET_NUMBER_OF_DESKTOPS", "_NET_CURRENT_DESKTOP"]
                .iter()
                .chain(&["_NET_DESKTOP_NAMES", "_NET_WM_DESKTOP"])
                .map(|n| atom(c, n))
                .collect();
            (prop32(c, root, "_NET_SUPPORTED"), wanted)
        });
        for a in wanted {
            assert!(supported.contains(&a), "_NET_SUPPORTED lists atom {a}");
        }
        h.state.set_desktop_count(2);
        let count = x_answer(&mut h, &x, &vec![2], |c| {
            prop32(c, root, "_NET_NUMBER_OF_DESKTOPS")
        });
        assert_eq!(count, [2], "a reload to two desktops reads 2");
    }

    #[test]
    fn x11_is_told_a_new_desktop_name_a_reloads_names_and_an_owned_windows_desktop() {
        let Some((mut h, x)) = three_desktops() else {
            return;
        };
        let owner = h.map_x11(&x, "test.desk", 200, 150);
        h.state.rename_desktop(1, "Chat".into());
        h.dispatch();
        let names = |h: &Harness| h.state.xwayland.told_desktops.as_ref().unwrap().1.clone();
        assert_eq!(names(&h), ["Work", "Chat"]);
        let mut config = h.state.config.clone();
        config.workspace_names = vec!["Mail".into()];
        crate::configwatch::reload(&mut h.state, config);
        h.dispatch();
        assert_eq!(names(&h), ["Mail"]);
        h.state.move_to_desktop(&[owner], 2);
        let w = h.map_x11(&x, "test.desk", 100, 80);
        let told = |h: &Harness| h.state.win(w).unwrap().x11().unwrap().space_assignment();
        h.dispatch();
        assert_eq!(told(&h), Some(SpaceAssignment::Single(0)));
        let parent = xid(&h, owner);
        (x.conn())
            .change_property32(
                PropMode::REPLACE,
                xid(&h, w),
                AtomEnum::WM_TRANSIENT_FOR,
                AtomEnum::WINDOW,
                &[parent],
            )
            .unwrap();
        x.conn().flush().unwrap();
        h.until("the window takes its owner's desktop", |s| {
            s.desktop_of(w) == Some(2)
        });
        assert_eq!(told(&h), Some(SpaceAssignment::Single(2)));
    }

    #[test]
    fn an_x11_program_moves_its_window_and_shows_a_desktop_as_the_pager_does() {
        let Some((mut h, x)) = three_desktops() else {
            return;
        };
        let w = h.map_x11(&x, "test.desk", 200, 150);
        let id = xid(&h, w);
        ask(&x, id, "_NET_WM_DESKTOP", [2, 2, 0, 0, 0]);
        h.until("the window moves to desktop 3", |s| {
            s.desktop_of(w) == Some(2)
        });
        assert_eq!(h.state.desktops.current, 0, "desktop 1 stays shown");
        ask(&x, id, "_NET_WM_DESKTOP", [ALL, 2, 0, 0, 0]);
        h.until("the window is on every desktop", |s| {
            s.desktop_of(w).is_none()
        });
        ask(&x, id, "_NET_WM_DESKTOP", [1, 2, 0, 0, 0]);
        h.until("the window moves to desktop 2", |s| {
            s.desktop_of(w) == Some(1)
        });
        ask(&x, id, "_NET_WM_DESKTOP", [3, 2, 0, 0, 0]);
        ask(&x, x.root(), "_NET_CURRENT_DESKTOP", [7, 0, 0, 0, 0]);
        ask(&x, x.root(), "_NET_CURRENT_DESKTOP", [2, 0, 0, 0, 0]);
        h.until("desktop 3 shows", |s| s.desktops.current == 2);
        assert_eq!(
            h.state.desktop_of(w),
            Some(1),
            "a desktop past the last leaves the window on desktop 2"
        );
    }

    #[test]
    fn an_x11_program_moving_its_asking_window_leaves_the_ask_on() {
        let Some((mut h, x)) = three_desktops() else {
            return;
        };
        let w = h.map_x11(&x, "test.desk", 200, 150);
        h.map_x11(&x, "test.other", 200, 150);
        h.state.ask_attention(w);
        ask(&x, xid(&h, w), "_NET_WM_DESKTOP", [2, 2, 0, 0, 0]);
        h.until("the window moves to desktop 3", |s| {
            s.desktop_of(w) == Some(2)
        });
        assert!(h.state.pager_buttons()[2].attention, "desktop 3 is marked");
    }

    #[test]
    fn an_x11_window_opens_on_the_desktop_its_program_set_before_map() {
        let Some((mut h, x)) = three_desktops() else {
            return;
        };
        let w = h.map_x11_set(&x, "test.desk", (200, 150), ("_NET_WM_DESKTOP", &[2]));
        assert_eq!(h.state.desktop_of(w), Some(2), "it opens on desktop 3");
        assert_eq!(h.state.desktops.current, 0, "desktop 1 stays shown");
        let id = xid(&h, w);
        let read = x_answer(&mut h, &x, &vec![2], |c| prop32(c, id, "_NET_WM_DESKTOP"));
        assert_eq!(read, [2], "its property keeps 2");

        let all = h.map_x11_set(&x, "test.desk", (200, 150), ("_NET_WM_DESKTOP", &[ALL]));
        assert_eq!(h.state.desktop_of(all), None, "ALL opens on every desktop");
        let id = xid(&h, all);
        let read = x_answer(&mut h, &x, &vec![ALL], |c| prop32(c, id, "_NET_WM_DESKTOP"));
        assert_eq!(read, [ALL]);
    }

    #[test]
    fn an_x11_window_set_to_desktop_1_opens_there_while_desktop_2_shows() {
        let Some((mut h, x)) = three_desktops() else {
            return;
        };
        h.state.switch_desktop(1);
        let w = h.map_x11_set(&x, "test.desk", (200, 150), ("_NET_WM_DESKTOP", &[0]));
        assert_eq!(h.state.desktop_of(w), Some(0), "it opens on desktop 1");
        assert_eq!(h.state.desktops.current, 1, "desktop 2 stays shown");
    }

    #[test]
    fn an_x11_window_unset_or_set_past_the_last_desktop_opens_on_the_shown_desktop() {
        let Some((mut h, x)) = three_desktops() else {
            return;
        };
        h.state.switch_desktop(1);
        let w = h.map_x11(&x, "test.desk", 200, 150);
        assert_eq!(h.state.desktop_of(w), Some(1), "unset opens on desktop 2");
        for asked in [3, 0xFFFF_FFFE] {
            let w = h.map_x11_set(&x, "test.desk", (200, 150), ("_NET_WM_DESKTOP", &[asked]));
            assert_eq!(h.state.desktop_of(w), Some(1), "{asked} opens on desktop 2");
            let id = xid(&h, w);
            let read = x_answer(&mut h, &x, &vec![1], |c| prop32(c, id, "_NET_WM_DESKTOP"));
            assert_eq!(read, [1], "{asked} is written over with 1");
        }
    }

    #[test]
    fn an_x11_window_withdrawn_and_mapped_again_opens_on_the_shown_desktop() {
        let Some((mut h, x)) = three_desktops() else {
            return;
        };
        let w = h.map_x11(&x, "test.desk", 200, 150);
        h.state.move_to_desktop(&[w], 2);
        let id = xid(&h, w);
        x_answer(&mut h, &x, &vec![2], |c| prop32(c, id, "_NET_WM_DESKTOP"));
        h.hide_x11(&x, w);
        let unset = x_answer(&mut h, &x, &vec![], |c| prop32(c, id, "_NET_WM_DESKTOP"));
        assert_eq!(unset, Vec::<u32>::new(), "withdrawn, it has no desktop");
        h.state.switch_desktop(1);
        let again = h.reshow_x11(&x, id);
        assert_eq!(h.state.desktop_of(again), Some(1), "it opens on desktop 2");
    }

    #[test]
    fn a_window_rule_s_desktop_wins_over_the_one_an_x11_program_set() {
        let Some((mut h, x)) = three_desktops() else {
            return;
        };
        h.state.config.window_rules = vec![crate::windowrules::WindowRule {
            app_id: "test.ruled".into(),
            desktop: Some(1),
            ..Default::default()
        }];
        for asked in [2, ALL] {
            let w = h.map_x11_set(&x, "test.ruled", (200, 150), ("_NET_WM_DESKTOP", &[asked]));
            assert_eq!(h.state.desktop_of(w), Some(1), "{asked} opens on desktop 2");
        }
    }

    #[test]
    fn a_window_rule_s_sticky_false_wins_over_every_desktop_an_x11_program_set() {
        let Some((mut h, x)) = three_desktops() else {
            return;
        };
        h.state.config.window_rules = vec![crate::windowrules::WindowRule {
            app_id: "test.ruled".into(),
            sticky: Some(false),
            ..Default::default()
        }];
        let w = h.map_x11_set(&x, "test.ruled", (200, 150), ("_NET_WM_DESKTOP", &[ALL]));
        assert_eq!(
            h.state.desktop_of(w),
            Some(0),
            "it opens on desktop 1 alone"
        );
    }

    #[test]
    fn a_window_opened_on_another_desktop_is_unfocused_and_its_pager_button_asks_for_attention() {
        let Some((mut h, x)) = three_desktops() else {
            return;
        };
        let here = h.map_x11(&x, "test.desk", 200, 150);
        assert_eq!(h.state.focused, Some(here));
        let w = h.map_x11_set(&x, "test.desk", (200, 150), ("_NET_WM_DESKTOP", &[2]));
        assert_eq!(
            h.state.focused,
            Some(here),
            "the shown window keeps the focus"
        );
        assert!(h.state.win(w).unwrap().attention.is_some());
        let asks: Vec<bool> = (h.state.pager_buttons().iter())
            .map(|p| p.attention)
            .collect();
        assert_eq!(asks, [false, false, true], "desktop 3 asks for attention");
    }

    #[test]
    fn an_x11_dialog_takes_its_owner_s_desktop_whatever_its_program_set_and_keeps_it() {
        let Some((mut h, x)) = three_desktops() else {
            return;
        };
        // None: the owner is on every desktop. Desktop 1 stays shown throughout.
        for (owner_on, asked) in [(Some(0), 2), (Some(0), ALL), (Some(2), 1), (Some(2), ALL)]
            .into_iter()
            .chain([(None, 2)])
        {
            let owner = h.map_x11(&x, "test.desk", 300, 200);
            match owner_on {
                Some(n) => h.state.move_to_desktop(&[owner], n),
                None => h.state.set_all_desktops(owner, true),
            }
            let owner_xid = xid(&h, owner);
            let prop = ("_NET_WM_DESKTOP", &[asked][..]);
            let d = h.map_x11_owned_set(&x, "test.desk", (200, 150), owner_xid, prop);
            assert_eq!(h.state.owner(d), Some(owner));
            let with = format!("owner on {owner_on:?}, {asked} asked");
            assert_eq!(h.state.desktop_of(d), owner_on, "{with}: with its owner");
            h.hide_x11(&x, owner);
            assert_eq!(
                h.state.desktop_of(d),
                owner_on,
                "{with}: still there once its owner is gone"
            );
            h.hide_x11(&x, d);
        }
    }

    #[test]
    fn an_x11_dialog_whose_owner_moved_after_it_opened_stays_on_the_owner_s_last_desktop() {
        let Some((mut h, x)) = three_desktops() else {
            return;
        };
        let owner = h.map_x11(&x, "test.desk", 300, 200);
        let owner_xid = xid(&h, owner);
        let prop = ("_NET_WM_DESKTOP", &[0][..]);
        let d = h.map_x11_owned_set(&x, "test.desk", (200, 150), owner_xid, prop);
        h.state.move_to_desktop(&[owner], 2);
        h.hide_x11(&x, owner);
        assert_eq!(h.state.desktop_of(d), Some(2));
    }
}
