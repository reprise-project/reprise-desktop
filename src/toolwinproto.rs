//! `reprise_tool_window_v1`: a client hears where each of its tool windows sits relative to its
//! owner's client area. [`State::refresh_tool_frames`] runs at each turn's end and sends a
//! manager every rectangle it has not heard yet, so a map, a drag, a snap or an owner resize all
//! reach it without a hook of their own.

use std::collections::HashMap;

use smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::XdgToplevel;
use smithay::reexports::wayland_server::backend::ClientId;
use smithay::reexports::wayland_server::{Client, DataInit, DisplayHandle, New, Resource};
use smithay::wayland::{Dispatch2, GlobalDispatch2};

use crate::compositor::State;
use crate::raster::Rect;
use crate::window::WindowId;

use proto::reprise_tool_window_v1::{self, RepriseToolWindowV1};

#[allow(
    dead_code,
    non_camel_case_types,
    non_upper_case_globals,
    unused_imports,
    clippy::all
)]
pub mod proto {
    // The scanner macros open the XML with File::open, which leaves cargo no
    // dependency edge; this keeps an edit to the protocol rebuilding us.
    const _: &[u8] = include_bytes!("../protocols/reprise-tool-window-v1.xml");

    use smithay::reexports::wayland_protocols::xdg::shell::server::*;
    use smithay::reexports::wayland_server;
    use smithay::reexports::wayland_server::protocol::*;

    pub mod __interfaces {
        use smithay::reexports::wayland_protocols::xdg::shell::server::__interfaces::*;
        use smithay::reexports::wayland_server::backend as wayland_backend;
        use smithay::reexports::wayland_server::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("protocols/reprise-tool-window-v1.xml");
    }
    use self::__interfaces::*;

    wayland_scanner::generate_server_code!("protocols/reprise-tool-window-v1.xml");
}

const VERSION: u32 = 1;

pub fn advertise(dh: &DisplayHandle) {
    dh.create_global::<State, RepriseToolWindowV1, _>(VERSION, ToolWindowGlobal);
}

/// Each bound manager and the frame it last heard for each tool window.
#[derive(Default)]
pub struct ToolWindows {
    bound: Vec<(RepriseToolWindowV1, HashMap<WindowId, Rect>)>,
    /// Managers `refresh_tool_frames` looked up the client of.
    #[cfg(test)]
    looked_up: usize,
}

pub struct ToolWindowGlobal;

pub struct ToolWindowData;

impl GlobalDispatch2<RepriseToolWindowV1, State> for ToolWindowGlobal {
    fn bind(
        &self,
        state: &mut State,
        _dh: &DisplayHandle,
        _client: &Client,
        resource: New<RepriseToolWindowV1>,
        data_init: &mut DataInit<'_, State>,
    ) {
        let m = data_init.init(resource, ToolWindowData);
        state.tool_windows.bound.push((m, HashMap::new()));
    }

    fn can_view(&self, client: &Client) -> bool {
        crate::sandbox::client_may_see(client, "reprise_tool_window_v1")
    }
}

impl Dispatch2<RepriseToolWindowV1, State> for ToolWindowData {
    fn request(
        &self,
        _state: &mut State,
        _client: &Client,
        _resource: &RepriseToolWindowV1,
        request: reprise_tool_window_v1::Request,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        match request {
            reprise_tool_window_v1::Request::Destroy => {}
        }
    }

    fn destroyed(&self, state: &mut State, _client: ClientId, resource: &RepriseToolWindowV1) {
        state.tool_windows.bound.retain(|(m, _)| m != resource);
    }
}

impl State {
    /// The frame of tool window `w` relative to its owner's client area, with its toplevel; none
    /// for an owner of another client (an xdg-foreign parent), whose place stays its own.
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

    /// Send each manager the tool frames of its client that changed since it last heard them.
    pub fn refresh_tool_frames(&mut self) {
        if self.tool_windows.bound.is_empty() {
            return;
        }
        let now: Vec<(WindowId, XdgToplevel, Rect)> = (self.windows.iter())
            .filter(|w| w.tool)
            .filter_map(|w| self.tool_frame(w.id).map(|(t, r)| (w.id, t, r)))
            .collect();
        if now.is_empty() {
            for (_, heard) in &mut self.tool_windows.bound {
                heard.clear();
            }
            return;
        }
        #[cfg(test)]
        {
            self.tool_windows.looked_up += self.tool_windows.bound.len();
        }
        for (m, heard) in &mut self.tool_windows.bound {
            let client = m.client().map(|c| c.id());
            heard.retain(|w, _| now.iter().any(|(id, ..)| id == w));
            for (w, toplevel, r) in &now {
                if toplevel.client().map(|c| c.id()) != client || heard.get(w) == Some(r) {
                    continue;
                }
                m.frame(toplevel, r.x, r.y, r.width, r.height);
                heard.insert(*w, *r);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::harness::{Harness, TestClient, Toplevel};
    use crate::raster::Rect;

    /// The frame of `tool` relative to `owner`'s client area, as the compositor holds them.
    fn relative(h: &Harness, tool: Toplevel, owner: Toplevel) -> Rect {
        let (t, o) = (
            h.state.win(tool.id).unwrap(),
            h.state.win(owner.id).unwrap(),
        );
        let f = t.frame_rect();
        let (ox, oy) = (o.x + o.geom.client.x, o.y + o.geom.client.y);
        Rect::new(f.x - ox, f.y - oy, f.width, f.height)
    }

    fn last(c: &TestClient) -> Option<Rect> {
        c.side.tool_frames.last().copied()
    }

    #[test]
    fn a_tool_window_reports_its_frame_over_its_owner_on_map_and_after_each_move() {
        let mut h = Harness::new();
        h.output("o", 1024, 768);
        let mut c = h.connect();
        let _m = c.bind_tool_window();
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
        assert!(
            moved.x < 400 && moved.y < 300,
            "now over the owner: {moved:?}"
        );

        h.state.move_to(owner.id, 300, 120);
        h.roundtrip(&mut c);
        assert_eq!(
            last(&c),
            Some(relative(&h, tool, owner)),
            "a move of the owner"
        );
        h.state.set_maximized(owner.id, true);
        h.roundtrip(&mut c);
        assert_eq!(
            last(&c),
            Some(relative(&h, tool, owner)),
            "a maximize of the owner"
        );
        let heard = c.side.tool_frames.len();
        h.roundtrip(&mut c);
        assert_eq!(c.side.tool_frames.len(), heard, "nothing again unchanged");
    }

    #[test]
    fn a_manager_is_looked_up_only_while_a_tool_window_shows_and_goes_with_its_client() {
        let mut h = Harness::new();
        h.output("o", 1024, 768);
        let mut other = h.connect();
        let _theirs = other.bind_tool_window();
        h.roundtrip(&mut other);
        let mut c = h.connect();
        let _m = c.bind_tool_window();
        let owner = h.map_toplevel(&mut c, "test.app", 400, 300);
        h.roundtrip(&mut c);
        assert_eq!(h.state.tool_windows.bound.len(), 2);
        assert_eq!(h.state.tool_windows.looked_up, 0, "no tool window");
        h.state.drop_client(other.server.id());
        h.dispatch();
        assert_eq!(h.state.tool_windows.bound.len(), 1, "the client is gone");

        let tag = crate::window::TOOL_WINDOW_TAG;
        let tool = h.map_dialog(&mut c, "test.app", Some(owner), tag, (200, 80));
        h.roundtrip(&mut c);
        assert_eq!(last(&c), Some(relative(&h, tool, owner)));
        c.destroy(tool);
        h.roundtrip(&mut c);
        h.dispatch();
        let looked_up = h.state.tool_windows.looked_up;
        h.roundtrip(&mut c);
        assert_eq!(h.state.tool_windows.looked_up, looked_up, "it closed");
        assert!(h.state.tool_windows.bound[0].1.is_empty());
    }

    #[test]
    fn a_plain_dialog_and_another_clients_tool_window_are_not_reported() {
        let mut h = Harness::new();
        h.output("o", 1024, 768);
        let mut c = h.connect();
        let _m = c.bind_tool_window();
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
        let _m = c.bind_tool_window();
        let mut other = h.connect();
        let theirs = h.map_toplevel(&mut other, "other.app", 400, 300);
        let tool = h.map_dialog(
            &mut c,
            "test.app",
            None,
            crate::window::TOOL_WINDOW_TAG,
            (200, 80),
        );
        let parent = h.state.win(theirs.id).unwrap().wl_surface().clone();
        let child = h.state.win(tool.id).unwrap().wl_surface().clone();
        // What xdg-foreign's set_parent_of does with an imported handle.
        with_states(&child, |s| {
            let data = s.data_map.get::<XdgToplevelSurfaceData>().unwrap();
            crate::mutex::lock(data).parent = Some(parent);
        });
        h.state.on_parent_changed(tool.id);
        assert_eq!(h.state.owner(tool.id), Some(theirs.id));
        h.state.move_to(theirs.id, 200, 150);
        h.roundtrip(&mut c);
        assert_eq!(
            c.side.tool_frames,
            [],
            "the other client's place stays its own"
        );
    }
}
