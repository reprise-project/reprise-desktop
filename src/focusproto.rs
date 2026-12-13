//! `reprise_focus_v1`: while the magnifier zooms in and follows the focus, programs report
//! where their focused control sits (`State::magnifier_focus` holds it). Glue only.

use std::cell::Cell;

use smithay::desktop::find_popup_root_surface;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::reexports::wayland_server::{Client, DataInit, DisplayHandle, New, Resource};
use smithay::utils::Rectangle;
use smithay::wayland::compositor::with_states;
use smithay::wayland::{Dispatch2, GlobalDispatch2};

use crate::compositor::State;
use crate::raster::Rect;

use proto::reprise_focus_v1::{self, RepriseFocusV1};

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
    const _: &[u8] = include_bytes!("../protocols/reprise-focus-v1.xml");

    use smithay::reexports::wayland_server;
    use smithay::reexports::wayland_server::protocol::*;

    pub mod __interfaces {
        use smithay::reexports::wayland_server::backend as wayland_backend;
        use smithay::reexports::wayland_server::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("protocols/reprise-focus-v1.xml");
    }
    use self::__interfaces::*;

    wayland_scanner::generate_server_code!("protocols/reprise-focus-v1.xml");
}

const VERSION: u32 = 1;

/// A reported place can sit at most this far out in any direction, so mapping it to the
/// screen cannot overflow.
const REACH: i32 = 1 << 16;

pub fn advertise(dh: &DisplayHandle) {
    dh.create_global::<State, RepriseFocusV1, _>(VERSION, FocusGlobal);
}

/// The bound managers and whether they are asked to report.
#[derive(Default)]
pub struct Reports {
    managers: Vec<RepriseFocusV1>,
    following: bool,
    /// Counts each turn on; a place reported under an older one is stale.
    epoch: u32,
}

/// The place last reported for a surface, under [`Reports::epoch`].
#[derive(Default)]
struct Reported(Cell<Option<(u32, Rect)>>);

/// Turns reporting on while a zoomed output follows the focus, off otherwise.
pub fn sync(state: &mut State, following: bool) {
    let r = &mut state.magnifier.focus_reports;
    r.managers.retain(Resource::is_alive);
    if r.following == following {
        return;
    }
    r.following = following;
    if following {
        r.epoch = r.epoch.wrapping_add(1);
    }
    for m in &r.managers {
        m.follow(u32::from(following));
    }
}

/// The focused control reported for the surface hearing the keys, in layout coordinates.
pub fn reported(state: &State) -> Option<Rect> {
    let r = &state.magnifier.focus_reports;
    if !r.following {
        return None;
    }
    let keys = state.client_hearing_keys()?;
    let current = |surface: &WlSurface| {
        with_states(surface, |s| {
            s.data_map.get::<Reported>().and_then(|p| p.0.get())
        })
        .filter(|&(epoch, _)| epoch == r.epoch)
        .map(|(_, rect)| (surface.clone(), rect))
    };
    // A menu open in a popup takes the keys while its program reports on the toplevel.
    let (surface, rect) = current(&keys).or_else(|| {
        let root = find_popup_root_surface(&state.popups.find_popup(&keys)?).ok()?;
        current(&root)
    })?;
    let local = Rectangle::new((rect.x, rect.y).into(), (rect.width, rect.height).into());
    state.surface_rect(&surface, local)
}

fn store(state: &mut State, surface: &WlSurface, rect: Option<Rect>) {
    let r = &state.magnifier.focus_reports;
    if !r.following {
        return;
    }
    let now = rect.map(|rect| (r.epoch, rect));
    let was = with_states(surface, |s| {
        s.data_map.insert_if_missing(Reported::default);
        let p = s.data_map.get::<Reported>().expect("inserted above");
        p.0.replace(now)
    });
    if was != now && state.client_hearing_keys().as_ref() == Some(surface) {
        let zoomed: Vec<_> = (state.scene.outputs().iter())
            .filter(|o| state.magnifier.zooms(o))
            .cloned()
            .collect();
        for o in &zoomed {
            crate::backend::schedule(state, o);
        }
    }
}

pub struct FocusGlobal;

pub struct FocusData;

impl GlobalDispatch2<RepriseFocusV1, State> for FocusGlobal {
    fn bind(
        &self,
        state: &mut State,
        _dh: &DisplayHandle,
        _client: &Client,
        resource: New<RepriseFocusV1>,
        data_init: &mut DataInit<'_, State>,
    ) {
        let m = data_init.init(resource, FocusData);
        let r = &mut state.magnifier.focus_reports;
        r.managers.retain(Resource::is_alive);
        m.follow(u32::from(r.following));
        r.managers.push(m);
    }

    fn can_view(&self, client: &Client) -> bool {
        crate::sandbox::client_may_see(client, "reprise_focus_v1")
    }
}

impl Dispatch2<RepriseFocusV1, State> for FocusData {
    fn request(
        &self,
        state: &mut State,
        client: &Client,
        _resource: &RepriseFocusV1,
        request: reprise_focus_v1::Request,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        let (surface, rect) = match request {
            reprise_focus_v1::Request::Destroy => return,
            reprise_focus_v1::Request::Set {
                surface,
                x,
                y,
                width,
                height,
            } => {
                let rect = Rect::new(
                    x.clamp(-REACH, REACH),
                    y.clamp(-REACH, REACH),
                    width.clamp(0, REACH),
                    height.clamp(0, REACH),
                );
                (surface, Some(rect))
            }
            reprise_focus_v1::Request::Clear { surface } => (surface, None),
        };
        if surface.client().map(|c| c.id()) == Some(client.id()) {
            store(state, &surface, rect);
        }
    }
}

#[cfg(test)]
mod tests {
    use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
    use smithay::utils::Rectangle;

    use crate::harness::Harness;
    use crate::harness::focus_client::reprise_focus_v1::RepriseFocusV1;
    use crate::magnifier::ZoomStep;
    use crate::raster::Rect;

    /// What the zoomed output's view holds, in layout coordinates.
    fn held(h: &Harness) -> Option<Rect> {
        let o = h.state.scene.outputs()[0].clone();
        let (x, y, w, ht) = h.state.magnifier_focus(&o)?;
        Some(Rect::new(x as i32, y as i32, w as i32, ht as i32))
    }

    #[test]
    fn the_zoomed_view_holds_the_focused_control_a_program_reports() {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let focus: RepriseFocusV1 = c.bind("reprise_focus_v1", 1);
        let t = h.map_toplevel(&mut c, "test.app", 600, 500);
        h.pointer_to(900.0, 700.0);
        h.state.zoom(ZoomStep::In);
        h.roundtrip(&mut c);
        assert_eq!(c.side.focus_follow, [0, 1], "asked to report once zoomed");
        let frame = h.state.win(t.id).expect("the window").frame_rect();
        assert_eq!(held(&h), Some(frame), "nothing reported: the window");

        let surface = c.side.shells[t.shell].surface.clone();
        focus.set(&surface, 500, 400, 80, 24);
        h.roundtrip(&mut c);
        let server = h.state.win(t.id).expect("the window").wl_surface().clone();
        let at = |x, y, w, hh| {
            h.state
                .surface_rect(&server, Rectangle::new((x, y).into(), (w, hh).into()))
        };
        assert_eq!(held(&h), at(500, 400, 80, 24), "the reported control");

        focus.clear(&surface);
        h.roundtrip(&mut c);
        assert_eq!(held(&h), Some(frame), "cleared: the window again");
    }

    #[test]
    fn an_open_menu_popup_holds_the_report_of_its_toplevel() {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let focus: RepriseFocusV1 = c.bind("reprise_focus_v1", 1);
        let t = h.map_toplevel(&mut c, "test.app", 600, 500);
        h.pointer_to(900.0, 700.0);
        h.state.zoom(ZoomStep::In);
        h.roundtrip(&mut c);
        let surface = c.side.shells[t.shell].surface.clone();
        focus.set(&surface, 500, 400, 80, 24);
        h.roundtrip(&mut c);
        let reported = held(&h);

        let popup = h.map_popup(&mut c, t, 120, 90);
        use wayland_client::Proxy;
        let server: WlSurface = c
            .server
            .object_from_protocol_id(&h.state.dh, popup.surface.id().protocol_id())
            .expect("the popup's surface on the compositor's side");
        assert_eq!(
            h.state.client_hearing_keys(),
            Some(server),
            "the menu takes the keys"
        );
        assert_eq!(held(&h), reported, "the toplevel's reported control");
    }

    #[test]
    fn binding_drops_managers_already_gone() {
        let mut h = Harness::new();
        let mut c = h.connect();
        for _ in 0..3 {
            let focus: RepriseFocusV1 = c.bind("reprise_focus_v1", 1);
            focus.destroy();
        }
        let _focus: RepriseFocusV1 = c.bind("reprise_focus_v1", 1);
        h.roundtrip(&mut c);
        assert_eq!(h.state.magnifier.focus_reports.managers.len(), 1);
    }

    #[test]
    fn a_report_holds_only_while_zoomed_and_following_the_focus() {
        use repriseconf::config::Follow;
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let focus: RepriseFocusV1 = c.bind("reprise_focus_v1", 1);
        let t = h.map_toplevel(&mut c, "test.app", 600, 500);
        let surface = c.side.shells[t.shell].surface.clone();
        h.pointer_to(900.0, 700.0);
        focus.set(&surface, 500, 400, 80, 24);
        h.roundtrip(&mut c);
        h.state.zoom(ZoomStep::In);
        h.roundtrip(&mut c);
        let frame = h.state.win(t.id).expect("the window").frame_rect();
        assert_eq!(held(&h), Some(frame), "a report sent unzoomed is not kept");

        focus.set(&surface, 500, 400, 80, 24);
        h.roundtrip(&mut c);
        assert_ne!(held(&h), Some(frame));
        h.state.zoom(ZoomStep::Reset);
        h.state.zoom(ZoomStep::In);
        h.roundtrip(&mut c);
        assert_eq!(c.side.focus_follow, [0, 1, 0, 1]);
        assert_eq!(
            held(&h),
            Some(frame),
            "a report from the last zoom is stale"
        );

        h.state.config.accessibility.magnifier_follow = Follow::Pointer;
        h.state.sync_caret_reports();
        h.roundtrip(&mut c);
        assert_eq!(
            c.side.focus_follow,
            [0, 1, 0, 1, 0],
            "pointer only asks for none"
        );
    }

    #[test]
    fn a_sandboxed_client_is_not_offered_the_global() {
        let mut h = Harness::new();
        let offered = |c: &crate::harness::TestClient| c.offered("reprise_focus_v1");
        let mut host = h.connect();
        h.roundtrip(&mut host);
        assert!(offered(&host), "a program outside a sandbox gets it");
        let mut boxed = h.connect_sandboxed();
        h.roundtrip(&mut boxed);
        assert!(!offered(&boxed), "a Flatpak app does not");
    }
}
