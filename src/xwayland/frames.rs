//! What X11 programs read of Reprise's frames: each managed window's `_NET_FRAME_EXTENTS` and the
//! root window's `_NET_WORKAREA`, written through the helper connection where they changed at the
//! end of a loop turn that set `Toplevels::dirty`. Toolkits place dialogs and keep them on screen with these.
//!
//! `_NET_WORKAREA` holds one screen's work area, the primary's. GTK and Chromium apply it to
//! RandR's primary output only, so the helper makes the output of the same name RandR's primary.

use std::collections::HashMap;

use crate::compositor::State;
use crate::raster::Rect;

use super::helper::Req;

/// What X was last told: each window's extents by X window id, the work area with the desktop
/// count it was repeated for, and the primary output's name.
#[derive(Default)]
pub(super) struct Told {
    extents: HashMap<u32, [u32; 4]>,
    work_area: Option<([u32; 4], usize)>,
    primary: Option<String>,
}

/// `_NET_FRAME_EXTENTS` (left, right, top, bottom) of a frame `total` around `client`, in X
/// pixels at `scale`.
fn extents(client: Rect, total: (i32, i32), scale: f64) -> [u32; 4] {
    let x = |n: i32| (f64::from(n.max(0)) * scale).round() as u32;
    [
        x(client.x),
        x(total.0 - client.right()),
        x(client.y),
        x(total.1 - client.bottom()),
    ]
}

/// One desktop's `_NET_WORKAREA` entry: `area` in X pixels at `scale`, less any part left of or
/// above the root window.
fn work_area(area: Rect, scale: f64) -> [u32; 4] {
    let x = |n: i32| (f64::from(n) * scale).round();
    let (left, top) = (x(area.x).max(0.0), x(area.y).max(0.0));
    let (right, bottom) = (x(area.right()).max(left), x(area.bottom()).max(top));
    [left, top, right - left, bottom - top].map(|n| n as u32)
}

impl State {
    /// Writes each mapped X11 window's frame extents, the primary output's work area and which
    /// output is primary where they differ from what X was last told; whether any did.
    pub fn refresh_x11_frames(&mut self) -> bool {
        if self.xwayland.helper.is_none() {
            return false;
        }
        let mut wrote = false;
        let scale = self.x11_scale();
        let told = &mut self.xwayland.told_frames;
        let mut live = 0;
        for w in (self.windows.iter()).filter(|w| w.mapped && !w.override_redirect) {
            let Some(x) = w.x11() else {
                continue;
            };
            live += 1;
            let e = extents(w.geom.client, w.geom.total, scale);
            let window = x.window_id();
            if told.extents.insert(window, e) != Some(e)
                && let Some(h) = &self.xwayland.helper
            {
                h.send(Req::FrameExtents(window, e));
                wrote = true;
            }
        }
        if told.extents.len() > live {
            let windows = &self.windows;
            told.extents.retain(|&id, _| {
                windows
                    .iter()
                    .any(|w| w.mapped && w.x11().is_some_and(|x| x.window_id() == id))
            });
        }
        let primary = self.first_output();
        let area = self.usable_area(primary.as_ref());
        let now = (work_area(area, scale), self.desktops.count.max(1));
        let told = &mut self.xwayland.told_frames;
        if told.work_area != Some(now) {
            told.work_area = Some(now);
            wrote = true;
            self.xwayland.send(Req::WorkArea(now.0.repeat(now.1)));
        }
        let name = primary.map(|o| o.name());
        let told = &mut self.xwayland.told_frames;
        if told.primary != name {
            told.primary.clone_from(&name);
            wrote = true;
            if let Some(name) = name {
                self.xwayland.send(Req::Primary(name));
            }
        }
        wrote
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use smithay::output::Scale;
    use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _};
    use x11rb::rust_connection::RustConnection;

    use crate::harness::{
        Harness,
        x11::{x_answer, x_once},
    };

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

    #[test]
    fn an_x11_window_reads_its_frame_extents_and_the_root_the_work_area() {
        let mut h = Harness::new();
        let out = h.output("TEST-1", 1024, 768);
        let Some(x) = h.connect_x11() else {
            return;
        };
        let w = h.map_x11(&x, "test.frame", 200, 150);
        let win = h.state.win(w).expect("window");
        let id = win.x11().expect("an X11 window").window_id();
        let want = extents(win.geom.client, win.geom.total, 1.0).to_vec();
        assert!(want[2] > want[0], "a title bar above the client: {want:?}");
        let read = x_answer(&mut h, &x, &want, |c| prop32(c, id, "_NET_FRAME_EXTENTS"));
        assert_eq!(read, want);
        let area = h.state.usable_area(Some(&out));
        let want = work_area(area, 1.0).repeat(h.state.desktops.count);
        let root = x.root();
        let read = x_answer(&mut h, &x, &want, |c| prop32(c, root, "_NET_WORKAREA"));
        assert_eq!(read, want);
        let (supported, wanted) = x_once(&mut h, &x, |c| {
            let wanted = ["_NET_FRAME_EXTENTS", "_NET_WORKAREA"].map(|n| atom(c, n));
            (prop32(c, root, "_NET_SUPPORTED"), wanted)
        });
        for a in wanted {
            assert!(supported.contains(&a), "_NET_SUPPORTED lists atom {a}");
        }
    }

    #[test]
    fn randrs_primary_output_follows_the_primary_screen() {
        use x11rb::protocol::randr::ConnectionExt as _;
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        h.output("TEST-2", 1024, 768);
        let Some(x) = h.connect_x11() else {
            return;
        };
        let root = x.root();
        let primary = |c: &RustConnection| {
            c.randr_query_version(1, 3).unwrap().reply().unwrap();
            let res = (c.randr_get_screen_resources_current(root).unwrap())
                .reply()
                .unwrap();
            let o = c
                .randr_get_output_primary(root)
                .unwrap()
                .reply()
                .unwrap()
                .output;
            (res.outputs.contains(&o))
                .then(|| c.randr_get_output_info(o, res.config_timestamp))
                .map(|info| String::from_utf8(info.unwrap().reply().unwrap().name).unwrap())
        };
        for name in ["TEST-1", "TEST-2"] {
            if name != "TEST-1" {
                assert!(h.state.set_primary(name));
            }
            let want = Some(name.to_string());
            assert_eq!(x_answer(&mut h, &x, &want, primary), want);
        }
    }

    #[test]
    fn x11_is_told_each_change_of_a_frame_and_the_work_area_on_its_turn() {
        use crate::config::Config;
        let mut h = Harness::new();
        let first = h.output("TEST-1", 1024, 768);
        let Some(x) = h.connect_x11() else {
            return;
        };
        let w = h.map_x11(&x, "test.frame", 200, 150);
        let id = h.state.win(w).and_then(|w| w.x11()).unwrap().window_id();
        let told = |h: &mut Harness| {
            h.dispatch();
            let t = &h.state.xwayland.told_frames;
            (t.extents.get(&id).copied(), t.work_area, t.primary.clone())
        };
        let mut was = told(&mut h);
        let mut c = h.connect();
        let mut changed = |h: &mut Harness, what: &str| {
            let now = told(h);
            assert_ne!(now, was, "{what}");
            was = now;
        };
        h.state.set_shaded(w, true);
        h.state.set_shaded(w, false);
        h.state.set_fullscreen(w, true);
        changed(&mut h, "a fullscreen window has no frame");
        h.state.set_fullscreen(w, false);
        changed(&mut h, "its frame is back");
        let _panel = h.map_reserving_panel(&mut c, 40);
        changed(&mut h, "a panel reserves a strip");
        let hidden = "[taskbar]\nauto_hide = true\n";
        crate::configwatch::reload(&mut h.state, Config::parse(hidden).unwrap());
        changed(&mut h, "the taskbar hides");
        h.state.set_desktop_count(3);
        changed(&mut h, "three desktops, one work area each");
        h.output("TEST-2", 1280, 1024);
        assert!(h.state.set_primary("TEST-2"));
        changed(&mut h, "another primary screen");
        assert!(h.state.set_primary(&first.name()));
        changed(&mut h, "the first again");
        first.change_current_state(None, None, Some(Scale::Integer(2)), None);
        h.state.update_layout();
        changed(&mut h, "the primary screen at scale 2");
        h.hide_x11(&x, w);
        changed(&mut h, "an unmapped window is forgotten");
    }

    #[test]
    fn extents_are_the_frame_around_the_client_left_right_top_bottom() {
        let client = Rect::new(4, 23, 200, 100);
        assert_eq!(extents(client, (208, 127), 1.0), [4, 4, 23, 4]);
        assert_eq!(extents(client, (208, 127), 2.0), [8, 8, 46, 8]);
    }

    #[test]
    fn a_frameless_window_has_no_extents() {
        let client = Rect::new(0, 0, 200, 100);
        assert_eq!(extents(client, (200, 100), 1.0), [0; 4]);
    }

    #[test]
    fn the_work_area_is_in_x_pixels() {
        let area = Rect::new(0, 0, 1024, 738);
        assert_eq!(work_area(area, 1.0), [0, 0, 1024, 738]);
        assert_eq!(work_area(area, 2.0), [0, 0, 2048, 1476]);
    }

    #[test]
    fn a_work_area_left_of_or_above_the_root_keeps_only_its_part_on_it() {
        assert_eq!(
            work_area(Rect::new(-100, -30, 1024, 738), 1.0),
            [0, 0, 924, 708]
        );
        assert_eq!(
            work_area(Rect::new(-1920, 0, 1920, 1050), 1.0),
            [0, 0, 0, 1050]
        );
    }
}
