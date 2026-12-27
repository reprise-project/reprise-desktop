//! `reprise_window_v1`: what a client asks for and hears about its own toplevels. Glue only:
//! [`Window`](crate::window::Window) holds what was asked for, and [`State::refresh_tool_frames`]
//! sends the tool windows' places at each turn's end, so no map, drag, snap or resize needs a hook.

use std::collections::HashMap;

use smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::XdgToplevel;
use smithay::reexports::wayland_server::backend::ClientId;
use smithay::reexports::wayland_server::{Client, DataInit, DisplayHandle, New, Resource, WEnum};
use smithay::wayland::{Dispatch2, GlobalDispatch2};

use crate::compositor::State;
use crate::raster::Rect;
use crate::window::WindowId;

use proto::reprise_window_v1::{self, Caption, RepriseWindowV1};

crate::protocol::server_protocol!(
    "protocols/reprise-window-v1.xml",
    wayland_protocols::xdg::shell::server
);

const VERSION: u32 = 4;

pub fn advertise(dh: &DisplayHandle) {
    dh.create_global::<State, RepriseWindowV1, _>(VERSION, WindowGlobal);
}

/// Each bound manager and the tool frames it last heard.
#[derive(Default)]
pub struct Managers {
    bound: Vec<(RepriseWindowV1, HashMap<WindowId, Rect>)>,
    /// Counts client lookups of managers for tool frames.
    #[cfg(test)]
    looked_up: usize,
}

pub struct WindowGlobal;

pub struct WindowData;

impl GlobalDispatch2<RepriseWindowV1, State> for WindowGlobal {
    fn bind(
        &self,
        state: &mut State,
        _dh: &DisplayHandle,
        _client: &Client,
        resource: New<RepriseWindowV1>,
        data_init: &mut DataInit<'_, State>,
    ) {
        let m = data_init.init(resource, WindowData);
        state.window_managers.bound.push((m, HashMap::new()));
    }

    fn can_view(&self, client: &Client) -> bool {
        crate::sandbox::client_may_see(client, "reprise_window_v1")
    }
}

/// Bytes.
const ARGUMENT_MAX: usize = 1024;

/// None for null, empty, over [`ARGUMENT_MAX`] or holding a control character.
fn argument(a: Option<String>) -> Option<String> {
    a.filter(|a| !a.is_empty() && a.len() <= ARGUMENT_MAX && !a.contains(char::is_control))
}

impl Dispatch2<RepriseWindowV1, State> for WindowData {
    fn request(
        &self,
        state: &mut State,
        _client: &Client,
        _resource: &RepriseWindowV1,
        request: reprise_window_v1::Request,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        match request {
            reprise_window_v1::Request::Destroy => {}
            reprise_window_v1::Request::HoldOpensMenu { toplevel, serial } => {
                if let Some(w) = state.window_of_toplevel(&toplevel) {
                    state.hold_offered(w, serial.into());
                }
            }
            reprise_window_v1::Request::SetOnTop { toplevel, on_top } => {
                let Some(w) = state.window_of_toplevel(&toplevel) else {
                    return;
                };
                let on = on_top != 0;
                match state.win_mut(w) {
                    Some(win) if !win.mapped => win.on_top = on,
                    Some(_) => state.ask_on_top(w, on),
                    None => {}
                }
            }
            reprise_window_v1::Request::SetCaption { toplevel, caption } => {
                let Some(w) = state.window_of_toplevel(&toplevel) else {
                    return;
                };
                let bare = caption == WEnum::Value(Caption::Bare);
                if let Some(win) = state.win_mut(w)
                    && win.bare_caption != bare
                {
                    win.bare_caption = bare;
                    state.redraw_caption(w);
                }
            }
            reprise_window_v1::Request::SetReopen { toplevel, argument: a } => {
                let Some(w) = state.window_of_toplevel(&toplevel) else {
                    return;
                };
                let a = argument(a);
                if let Some(win) = state.win_mut(w)
                    && win.reopen != a
                {
                    win.reopen = a;
                    state.session.owe();
                    state.replan_unmapped(w);
                }
            }
        }
    }

    fn destroyed(&self, state: &mut State, _client: ClientId, resource: &RepriseWindowV1) {
        state.window_managers.bound.retain(|(m, _)| m != resource);
    }
}

impl State {
    pub(crate) fn window_of_toplevel(&self, t: &XdgToplevel) -> Option<WindowId> {
        self.windows.iter().find(|w| w.xdg().is_some_and(|x| x.xdg_toplevel() == t)).map(|w| w.id)
    }

    /// Tells `w`'s client something of `w` through each manager it bound.
    fn tell_client(&self, w: WindowId, tell: impl Fn(&RepriseWindowV1, &XdgToplevel)) {
        let Some(t) = self.win(w).and_then(|x| x.xdg()).map(|t| t.xdg_toplevel()) else {
            return;
        };
        let client = t.client().map(|c| c.id());
        for (m, _) in &self.window_managers.bound {
            if m.client().map(|c| c.id()) == client {
                tell(m, t);
            }
        }
    }

    pub fn on_top_changed(&self, w: WindowId) {
        let on = self.win(w).is_some_and(|x| x.on_top);
        if let Some(x) = self.win(w).and_then(|x| x.x11()) {
            crate::xwayland::tell("above", x.set_above(on));
        }
        self.tell_client(w, |m, t| m.on_top_changed(t, u32::from(on)));
    }

    pub(crate) fn tell_keyboard_kept(&self, w: WindowId) {
        self.tell_client(w, |m, t| {
            if m.version() >= reprise_window_v1::EVT_KEYBOARD_KEPT_SINCE {
                m.keyboard_kept(t);
            }
        });
    }

    pub(crate) fn tell_finger_presses(&self, w: WindowId) {
        self.tell_client(w, |m, t| {
            if m.version() >= reprise_window_v1::EVT_FINGER_PRESSES_SINCE {
                m.finger_presses(t);
            }
        });
    }

    /// Relative to its owner's client area. None for an owner of another client (an xdg-foreign
    /// parent), whose place stays its own.
    fn tool_frame(&self, w: WindowId) -> Option<(XdgToplevel, Rect)> {
        let win = self.win(w).filter(|x| x.tool && x.mapped)?;
        let toplevel = win.xdg()?.xdg_toplevel().clone();
        let o = self.win(self.owner(w)?)?;
        let client = |t: &XdgToplevel| t.client().map(|c| c.id());
        if o.xdg().map(|x| client(x.xdg_toplevel())) != Some(client(&toplevel)) {
            return None;
        }
        let f = win.frame_rect();
        let (ox, oy) = (o.x + o.geom.client.x, o.y + o.geom.client.y);
        Some((toplevel, Rect::new(f.x - ox, f.y - oy, f.width, f.height)))
    }

    /// Only frames that changed since a manager last heard them.
    pub fn refresh_tool_frames(&mut self) {
        if self.window_managers.bound.is_empty() {
            return;
        }
        let now: Vec<(WindowId, XdgToplevel, Rect)> = (self.windows.iter())
            .filter(|w| w.tool)
            .filter_map(|w| self.tool_frame(w.id).map(|(t, r)| (w.id, t, r)))
            .collect();
        if now.is_empty() {
            for (_, heard) in &mut self.window_managers.bound {
                heard.clear();
            }
            return;
        }
        #[cfg(test)]
        {
            self.window_managers.looked_up += self.window_managers.bound.len();
        }
        for (m, heard) in &mut self.window_managers.bound {
            let client = m.client().map(|c| c.id());
            heard.retain(|w, _| now.iter().any(|(id, ..)| id == w));
            for (w, toplevel, r) in &now {
                if toplevel.client().map(|c| c.id()) != client || heard.get(w) == Some(r) {
                    continue;
                }
                m.tool_frame(toplevel, r.x, r.y, r.width, r.height);
                heard.insert(*w, *r);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::harness::window_client::reprise_window_v1::Caption;
    use crate::harness::{Harness, TestClient, Toplevel};
    use crate::raster::Rect;
    use crate::window::{WindowId, tests::above};
    use reprisescene::NodeId;

    /// As the compositor holds them.
    fn relative(h: &Harness, tool: Toplevel, owner: Toplevel) -> Rect {
        let (t, o) = (h.state.win(tool.id).unwrap(), h.state.win(owner.id).unwrap());
        let f = t.frame_rect();
        let (ox, oy) = (o.x + o.geom.client.x, o.y + o.geom.client.y);
        Rect::new(f.x - ox, f.y - oy, f.width, f.height)
    }

    fn last(c: &TestClient) -> Option<Rect> {
        c.side.tool_frames.last().copied()
    }

    #[test]
    fn a_client_keeps_its_window_on_top_and_hears_the_window_menu_change_it() {
        let mut h = Harness::new();
        h.output("o", 800, 600);
        let mut c = h.connect();
        let m = c.bind_window();
        let t = h.map_toplevel(&mut c, "app", 200, 100);
        h.roundtrip(&mut c);
        assert_eq!(c.side.on_top, [false], "the map tells the state");
        m.set_on_top(&c.side.shells[t.shell].toplevel, 1);
        h.roundtrip(&mut c);
        assert!(h.state.win(t.id).is_some_and(|w| w.on_top));
        assert_eq!(c.side.on_top, [false, true]);
        h.state.set_on_top(t.id, false);
        h.roundtrip(&mut c);
        assert_eq!(c.side.on_top, [false, true, false], "the window menu's change is heard");
    }

    #[test]
    fn an_ask_before_the_map_holds_from_the_map_on() {
        let mut h = Harness::new();
        h.output("o", 800, 600);
        let mut c = h.connect();
        let m = c.bind_window();
        let t = h.map_toplevel_after(&mut c, "app", 200, 100, |hs, c, t| {
            m.set_on_top(&c.side.shells[t.shell].toplevel, 1);
            hs.roundtrip(c);
        });
        h.roundtrip(&mut c);
        assert!(h.state.win(t.id).is_some_and(|w| w.on_top));
        assert_eq!(c.side.on_top, [true]);
    }

    #[test]
    fn a_program_that_keeps_its_window_on_top_covers_nothing_the_person_is_in() {
        type Front = fn(&mut Harness, &mut TestClient) -> WindowId;
        let plain: Front = |h, c| h.map_toplevel(c, "front", 300, 200).id;
        let kept: Front = |h, c| {
            let w = h.map_toplevel(c, "front", 300, 200).id;
            h.state.set_on_top(w, true);
            w
        };
        let modal: Front = |h, c| {
            let owner = h.map_toplevel(c, "front", 300, 200);
            h.map_modal(c, "front", owner, (200, 100)).id
        };
        let full: Front = |h, c| {
            let w = h.map_toplevel(c, "front", 300, 200).id;
            h.state.set_fullscreen(w, true);
            w
        };
        // Whether the asking window lies over it, and one that opens over it without the keyboard.
        for (what, open, over, opens_over) in [
            ("a plain window", plain, true, true),
            ("one on top", kept, false, true),
            ("a modal box", modal, false, false),
            ("a full-screen window", full, false, false),
        ] {
            let mut h = Harness::new();
            h.output("o", 800, 600);
            let mut c = h.connect_as(i32::MAX - 300);
            let m = c.bind_window();
            let player = h.map_toplevel(&mut c, "player", 300, 200);
            let list = h.map_dialog(&mut c, "player", Some(player), "", (100, 60));
            let mut other = h.connect_as(i32::MAX - 301);
            let front = open(&mut h, &mut other);
            h.state.focus_window(front);
            for (on, covered) in [(1, over), (0, false), (1, over)] {
                m.set_on_top(&c.side.shells[player.shell].toplevel, on);
                h.roundtrip(&mut c);
                assert_eq!(h.state.win(player.id).map(|w| w.on_top), Some(on == 1));
                for w in [player.id, list.id] {
                    assert_eq!(above(&h, w, front), covered, "{what}, asked {on}");
                }
                assert!(above(&h, list.id, player.id), "{what}, asked {on}");
            }
            let late = h.map_toplevel_after(&mut c, "player", 200, 100, |h, c, t| {
                m.set_on_top(&c.side.shells[t.shell].toplevel, 1);
                h.roundtrip(c);
            });
            assert_eq!(h.state.focused, Some(front), "{what}");
            assert_eq!(above(&h, late.id, front), over, "{what}, asked before the map");
            h.state.map_on_top_unfocused(late.id);
            assert_eq!(above(&h, late.id, front), opens_over, "{what}");
        }
    }

    #[test]
    fn a_consent_prompt_stays_above_an_on_top_window() {
        let mut h = Harness::new();
        h.output("o", 800, 600);
        let mut c = h.connect();
        let m = c.bind_window();
        let app = h.map_toplevel(&mut c, "app", 400, 300);
        m.set_on_top(&c.side.shells[app.shell].toplevel, 1);
        h.roundtrip(&mut c);
        let mut p = h.connect_as(crate::mapfocus::TEST_PROMPT_PID);
        let prompt = h.map_toplevel(&mut p, crate::mapfocus::CONSENT_APP_ID, 300, 150);
        h.state.focus_window(app.id);
        let password = h.map_toplevel(&mut p, "reprise.polkit", 300, 150);
        h.state.focus_window(app.id);
        h.roundtrip(&mut c);
        let layer =
            |h: &Harness, w: WindowId| h.state.win(w).and_then(|x| h.state.scene.parent(x.tree));
        let l = &h.state.layers;
        assert_eq!(layer(&h, app.id), Some(l.on_top));
        assert_eq!(layer(&h, prompt.id), Some(l.prompts), "the prompt");
        assert_eq!(
            layer(&h, password.id),
            Some(l.windows),
            "a password box stacks like any window"
        );
        let root = h.state.scene.children(h.state.scene.root());
        let at = |t| root.iter().position(|&n| n == NodeId::from(t));
        assert!(at(l.prompts) > at(l.on_top));
    }

    #[test]
    fn a_sandboxed_client_claiming_the_portals_pid_draws_no_consent_prompt() {
        let mut h = Harness::new();
        h.output("o", 800, 600);
        let (_c, app) = h.client("app", 400, 300);
        let mut boxed = h.connect_sandboxed_as(crate::mapfocus::TEST_PROMPT_PID);
        let fake = h.map_toplevel(&mut boxed, crate::mapfocus::CONSENT_APP_ID, 300, 150);
        let w = h.state.win(fake.id).unwrap();
        assert!(!w.consent);
        assert_eq!(h.state.scene.parent(w.tree), Some(h.state.layers.windows));
        assert_eq!(h.state.client_pid(fake.id), Some(crate::mapfocus::TEST_PROMPT_PID));
        assert_eq!(h.state.prompt_pid(fake.id), None, "no prompt rights");
        assert!(h.state.prompt_pid(app.id).is_some());
    }

    #[test]
    fn a_bare_caption_draws_no_title_and_follows_each_set() {
        let (mut h, mut c) = Harness::new().screen_and_client();
        let m = c.bind_window();
        let t = h.map_toplevel_after(&mut c, "ed", 300, 200, |h, c, t| {
            let top = &c.side.shells[t.shell].toplevel;
            top.set_title("Notes".into());
            m.set_caption(top, Caption::Bare);
            h.roundtrip(c);
        });
        let top = c.side.shells[t.shell].toplevel.clone();
        let bar = |h: &Harness| {
            let frame = h.state.win(t.id).expect("the window").frame;
            h.state.scene.buffer_canvas(frame[0]).expect("a drawn caption")
        };
        assert!(h.state.win(t.id).unwrap().bare_caption, "asked before the map");
        let bare = bar(&h);
        top.set_title("A much longer title".into());
        h.roundtrip(&mut c);
        assert!(bar(&h) == bare, "the title is not drawn");
        assert_eq!(h.state.win(t.id).unwrap().title(), "A much longer title");

        m.set_caption(&top, Caption::Full);
        h.roundtrip(&mut c);
        assert!(!h.state.win(t.id).unwrap().bare_caption);
        assert!(bar(&h) != bare, "full draws the icon and the title again");
        m.set_caption(&top, Caption::Bare);
        h.roundtrip(&mut c);
        assert!(bar(&h) == bare, "bare again");
    }

    #[test]
    fn a_bare_captions_icon_place_moves_the_window_like_the_rest() {
        use reprisekit::frame::FrameHit;
        let (mut h, mut c) = Harness::new().screen_and_client();
        let m = c.bind_window();
        let t = h.map_toplevel(&mut c, "ed", 300, 200);
        let hit = |h: &Harness| {
            let win = h.state.win(t.id).expect("the window");
            let r = win.geom.caption;
            let (x, y) = (win.x + r.x + 4, win.y + r.y + r.height / 2);
            win.hit_at(f64::from(x), f64::from(y), &h.state.config.theme.metrics)
        };
        assert_eq!(hit(&h), FrameHit::Icon);
        m.set_caption(&c.side.shells[t.shell].toplevel, Caption::Bare);
        h.roundtrip(&mut c);
        assert_eq!(hit(&h), FrameHit::Title);
    }

    #[test]
    fn a_window_keeps_the_argument_its_client_names_and_drops_a_bad_one() {
        let (mut h, mut c) = Harness::new().screen_and_client();
        let m = c.bind_window();
        let t = h.map_toplevel_after(&mut c, "ed", 300, 200, |h, c, t| {
            m.set_reopen(&c.side.shells[t.shell].toplevel, Some("/d/a.txt".into()));
            h.roundtrip(c);
        });
        let arg = |h: &Harness| h.state.win(t.id).unwrap().reopen.clone();
        assert_eq!(arg(&h).as_deref(), Some("/d/a.txt"), "named before the map");
        for bad in [None, Some(""), Some("a\nb")] {
            m.set_reopen(&c.side.shells[t.shell].toplevel, Some("/d/a.txt".into()));
            m.set_reopen(&c.side.shells[t.shell].toplevel, bad.map(String::from));
            h.roundtrip(&mut c);
            assert_eq!(arg(&h), None, "{bad:?} names none");
        }
    }

    #[test]
    fn an_argument_over_1024_bytes_names_none() {
        let longest = "/".repeat(super::ARGUMENT_MAX);
        assert_eq!(super::argument(Some(longest.clone())), Some(longest));
        assert_eq!(super::argument(Some("/".repeat(1025))), None);
    }

    #[test]
    fn a_tool_window_reports_its_frame_over_its_owner_on_map_and_after_each_move() {
        let mut h = Harness::new();
        h.output("o", 1024, 768);
        let mut c = h.connect();
        let _m = c.bind_window();
        let owner = h.map_toplevel(&mut c, "test.app", 400, 300);
        h.state.move_to(owner.id, 100, 100);
        let tool = h.map_dialog(
            &mut c,
            "test.app",
            Some(owner),
            crate::window::TOOL_WINDOW_TAG,
            (200, 80),
        );
        h.roundtrip(&mut c);
        let mapped = relative(&h, tool, owner);
        assert_eq!(last(&c), Some(mapped), "the map tells where it went");
        assert!(mapped.x >= 400, "beside the owner: {mapped:?}");

        h.state.move_to(tool.id, 150, 180);
        h.roundtrip(&mut c);
        let moved = relative(&h, tool, owner);
        assert_eq!(last(&c), Some(moved), "a move of the tool window");
        assert!(moved.x < 400 && moved.y < 300, "now over the owner: {moved:?}");

        h.state.move_to(owner.id, 300, 120);
        h.roundtrip(&mut c);
        assert_eq!(last(&c), Some(relative(&h, tool, owner)), "a move of the owner");
        h.state.set_maximized(owner.id, true);
        h.roundtrip(&mut c);
        assert_eq!(last(&c), Some(relative(&h, tool, owner)), "a maximize of the owner");
        let heard = c.side.tool_frames.len();
        h.roundtrip(&mut c);
        assert_eq!(c.side.tool_frames.len(), heard);
    }

    #[test]
    fn a_manager_is_looked_up_only_while_a_tool_window_shows_and_goes_with_its_client() {
        let mut h = Harness::new();
        h.output("o", 1024, 768);
        let mut other = h.connect();
        let _theirs = other.bind_window();
        h.roundtrip(&mut other);
        let mut c = h.connect();
        let _m = c.bind_window();
        let owner = h.map_toplevel(&mut c, "test.app", 400, 300);
        h.roundtrip(&mut c);
        assert_eq!(h.state.window_managers.bound.len(), 2);
        assert_eq!(h.state.window_managers.looked_up, 0, "no tool window");
        h.state.drop_client(other.server.id());
        h.dispatch();
        assert_eq!(h.state.window_managers.bound.len(), 1);

        let tag = crate::window::TOOL_WINDOW_TAG;
        let tool = h.map_dialog(&mut c, "test.app", Some(owner), tag, (200, 80));
        h.roundtrip(&mut c);
        assert_eq!(last(&c), Some(relative(&h, tool, owner)));
        c.destroy(tool);
        h.roundtrip(&mut c);
        h.dispatch();
        let looked_up = h.state.window_managers.looked_up;
        h.roundtrip(&mut c);
        assert_eq!(h.state.window_managers.looked_up, looked_up, "it closed");
        assert!(h.state.window_managers.bound[0].1.is_empty());
    }

    #[test]
    fn a_plain_dialog_and_another_clients_tool_window_are_not_reported() {
        let mut h = Harness::new();
        h.output("o", 1024, 768);
        let mut c = h.connect();
        let _m = c.bind_window();
        let mut other = h.connect();
        let owner = h.map_toplevel(&mut c, "test.app", 400, 300);
        h.map_dialog(&mut c, "test.app", Some(owner), "", (200, 80));
        let theirs = h.map_toplevel(&mut other, "other.app", 400, 300);
        h.map_dialog(
            &mut other,
            "other.app",
            Some(theirs),
            crate::window::TOOL_WINDOW_TAG,
            (200, 80),
        );
        h.roundtrip(&mut c);
        assert_eq!(c.side.tool_frames, []);
    }

    #[test]
    fn a_tool_window_parented_to_another_clients_window_is_not_reported() {
        use smithay::wayland::compositor::with_states;
        use smithay::wayland::shell::xdg::XdgToplevelSurfaceData;
        let mut h = Harness::new();
        h.output("o", 1024, 768);
        let mut c = h.connect();
        let _m = c.bind_window();
        let (_other, theirs) = h.client("other.app", 400, 300);
        let tool =
            h.map_dialog(&mut c, "test.app", None, crate::window::TOOL_WINDOW_TAG, (200, 80));
        let parent = h.state.win(theirs.id).unwrap().wl_surface().clone();
        let child = h.state.win(tool.id).unwrap().wl_surface().clone();
        // What xdg-foreign's set_parent_of does with an imported handle.
        with_states(&child, |s| {
            let data = s.data_map.get::<XdgToplevelSurfaceData>().unwrap();
            reprisebus::mutex::lock(data).parent = Some(parent);
        });
        h.state.on_parent_changed(tool.id);
        assert_eq!(h.state.owner(tool.id), Some(theirs.id));
        h.state.move_to(theirs.id, 200, 150);
        h.roundtrip(&mut c);
        assert_eq!(c.side.tool_frames, [], "the other client's place stays its own");
    }
}
