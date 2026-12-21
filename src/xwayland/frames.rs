//! What X11 programs read of Reprise's frames: each managed window's `_NET_FRAME_EXTENTS` and the
//! root window's `_NET_WORKAREA`, written through the helper connection at the end of every loop
//! turn where they changed. Toolkits place dialogs and keep them on screen with these.

use std::collections::HashMap;

use crate::compositor::State;
use crate::raster::Rect;

use super::helper::Req;

/// What X was last told: each window's extents by X window id, and the work area with the
/// desktop count it was repeated for.
#[derive(Default)]
pub(super) struct Told {
    extents: HashMap<u32, [u32; 4]>,
    work_area: Option<([u32; 4], usize)>,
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

/// One desktop's `_NET_WORKAREA` entry: `area` in X pixels at `scale`.
fn work_area(area: Rect, scale: f64) -> [u32; 4] {
    let x = |n: i32| (f64::from(n) * scale).round().max(0.0) as u32;
    [x(area.x), x(area.y), x(area.width), x(area.height)]
}

impl State {
    /// Writes each mapped X11 window's frame extents and the primary output's work area where
    /// they differ from what X was last told.
    pub fn refresh_x11_frames(&mut self) {
        if self.xwayland.helper.is_none() {
            return;
        }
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
        let area = self.usable_area(self.first_output().as_ref());
        let now = (work_area(area, scale), self.desktops.count.max(1));
        let told = &mut self.xwayland.told_frames;
        if told.work_area != Some(now) {
            told.work_area = Some(now);
            self.xwayland.send(Req::WorkArea(now.0.repeat(now.1)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
}
