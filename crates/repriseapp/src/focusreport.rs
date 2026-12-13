//! Reprise's private `reprise_focus_v1` protocol, generated from the same XML the compositor
//! builds its side from: while the magnifier zooms in and follows the focus, each window reports
//! where its focused control sits, read off its access tree ([`Host::report_focus`]).

use reprisekit::access::{Tree, accesskit};
use reprisekit::raster::Rect;
use smithay_client_toolkit::dispatch2::Dispatch2;
use wayland_client::{Connection, QueueHandle};

use crate::Host;

#[allow(
    non_upper_case_globals,
    non_camel_case_types,
    unused_imports,
    dead_code,
    clippy::all
)]
pub(crate) mod proto {
    // The scanner macros open the XML with File::open, which leaves cargo no
    // dependency edge, so this keeps an edit to the protocol rebuilding us.
    const _: &[u8] = include_bytes!("../../../protocols/reprise-focus-v1.xml");

    pub mod __interfaces {
        use wayland_client::backend as wayland_backend;
        use wayland_client::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("../../protocols/reprise-focus-v1.xml");
    }
    use self::__interfaces::*;
    use wayland_client;
    use wayland_client::protocol::*;
    wayland_scanner::generate_client_code!("../../protocols/reprise-focus-v1.xml");
}

use proto::reprise_focus_v1::{self, RepriseFocusV1};

/// The focused control in `tree`, in whole pixels covering it.
pub(crate) fn focus_rect(tree: &Tree) -> Option<Rect> {
    let accesskit::Rect { x0, y0, x1, y1 } = tree.focus_bounds()?;
    let (x, y) = (x0.floor() as i32, y0.floor() as i32);
    Some(Rect::new(x, y, x1.ceil() as i32 - x, y1.ceil() as i32 - y))
}

/// The manager's `follow`: start or stop reporting.
pub(crate) struct Follow;

impl Dispatch2<RepriseFocusV1, Host> for Follow {
    fn event(
        &self,
        host: &mut Host,
        _: &RepriseFocusV1,
        event: reprise_focus_v1::Event,
        _: &Connection,
        _: &QueueHandle<Host>,
    ) {
        let reprise_focus_v1::Event::Follow { on } = event;
        host.focus_follow = on != 0;
        if !host.focus_follow {
            return;
        }
        let ids: Vec<_> = host.slots.iter().map(|s| s.id).collect();
        for s in &mut host.slots {
            s.access.state.reported = None;
            s.access.state.dirty = true;
        }
        for id in ids {
            host.publish(id);
        }
    }
}

impl Host {
    /// Tells the compositor where window `i`'s focused control is, when that changed since the
    /// last report.
    pub(crate) fn report_focus(&mut self, i: usize, rect: Option<Rect>) {
        let Some(m) = self.focus_reports.as_ref() else {
            return;
        };
        let s = &mut self.slots[i];
        if s.access.state.reported == Some(rect) {
            return;
        }
        s.access.state.reported = Some(rect);
        let surface = s.window.wl_surface();
        match rect {
            Some(r) => m.set(surface, r.x, r.y, r.width, r.height),
            None => m.clear(surface),
        }
    }
}

#[cfg(test)]
mod tests {
    use reprisekit::access::{ROOT, Tree, accesskit, node};
    use reprisekit::raster::Rect;

    use super::focus_rect;

    #[test]
    fn a_focus_between_pixels_reports_the_whole_pixels_covering_it() {
        let mut t = Tree::window("Settings", (400, 300));
        let mut pane = node(accesskit::Role::Pane, Rect::new(0, 0, 200, 100));
        pane.set_transform(accesskit::Affine::translate((0.5, 0.25)));
        let pane = t.push(ROOT, "pane", pane);
        let check = node(accesskit::Role::CheckBox, Rect::new(5, 6, 80, 20));
        let check = t.push(pane, "check", check);
        assert_eq!(
            focus_rect(&t),
            Some(Rect::new(0, 0, 400, 300)),
            "the window"
        );
        t.set_focus(check);
        assert_eq!(focus_rect(&t), Some(Rect::new(5, 6, 81, 21)));
    }
}
