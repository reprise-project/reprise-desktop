//! `reprise_focus_v1`: while the magnifier zooms in and follows the focus, programs report
//! where their focused control sits (`State::magnifier_focus` holds it). Glue only. A program
//! that never binds it may have its focus heard over AT-SPI instead ([`heard`]).

use std::cell::Cell;
use std::time::{Duration, Instant};

use smithay::desktop::find_popup_root_surface;
use smithay::reexports::wayland_server::backend::ObjectId;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::reexports::wayland_server::{Client, DataInit, DisplayHandle, New, Resource};
use smithay::utils::Rectangle;
use smithay::wayland::compositor::with_states;
use smithay::wayland::shell::xdg::SurfaceCachedState;
use smithay::wayland::{Dispatch2, GlobalDispatch2};

use crate::compositor::State;
use crate::raster::Rect;
use crate::spifocus::Origin;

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

/// A program that moves the keys itself with a menu's popup grab sends its AT-SPI focus and its
/// Wayland request on separate sockets, so that focus can be heard up to this long before the keys
/// move. A new window's first focus comes after the keys enter it.
const HEARD_EARLY: Duration = Duration::from_millis(50);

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
    /// The surface the keys last moved to, and when.
    keys: Option<(Option<ObjectId>, Instant)>,
    /// The last focus heard and the surface it was kept for.
    last_heard: Option<(crate::spifocus::Heard, WlSurface)>,
    pub spi: crate::spifocus::Spi,
}

/// The places last reported for a surface, each under [`Reports::epoch`]: by the program itself
/// and heard over AT-SPI.
#[derive(Default)]
struct Reported {
    own: Cell<Option<(u32, Rect)>>,
    heard: Cell<Option<(u32, Rect)>>,
}

#[derive(Clone, Copy)]
enum Source {
    Own,
    Heard,
}

impl Reported {
    fn cell(&self, source: Source) -> &Cell<Option<(u32, Rect)>> {
        match source {
            Source::Own => &self.own,
            Source::Heard => &self.heard,
        }
    }
}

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
    crate::spifocus::sync(state, following);
}

/// The focused control reported for the surface hearing the keys, in layout coordinates.
pub fn reported(state: &State) -> Option<Rect> {
    let r = &state.magnifier.focus_reports;
    if !r.following {
        return None;
    }
    let keys = state.client_hearing_keys()?;
    let current = |surface: &WlSurface| {
        let fresh = |p: Option<(u32, Rect)>| p.filter(|&(epoch, _)| epoch == r.epoch);
        with_states(surface, |s| {
            let p = s.data_map.get::<Reported>()?;
            fresh(p.own.get()).or_else(|| fresh(p.heard.get()))
        })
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

/// The keys moved to `focused`: a focus heard over AT-SPI more than [`HEARD_EARLY`] before then
/// was another surface's, and one heard since goes with the keys.
pub fn keys_moved(state: &mut State, focused: Option<&WlSurface>) {
    let id = focused.map(Resource::id);
    let r = &mut state.magnifier.focus_reports;
    if r.keys.as_ref().is_some_and(|(held, _)| *held == id) {
        return;
    }
    let now = Instant::now();
    r.keys = Some((id, now));
    let Some((last, kept_on)) = r.last_heard.take() else {
        return;
    };
    if now.saturating_duration_since(last.at) > HEARD_EARLY {
        return;
    }
    // Moved once the focus change is done, outside the seat's locks. The old surface keeps it
    // unless it went to a menu of the old surface, where it was the menu's focus.
    state.insert_idle_woken(move |state| {
        heard(state, last);
        let r = &state.magnifier.focus_reports;
        let root = |on: &WlSurface| find_popup_root_surface(&state.popups.find_popup(on)?).ok();
        let to_its_menu = |(_, on): &(_, WlSurface)| root(on).as_ref() == Some(&kept_on);
        if r.last_heard.as_ref().is_some_and(to_its_menu) && kept_on.is_alive() {
            store(state, &kept_on, None, Source::Heard);
        }
    });
}

/// A focused object's extents heard over AT-SPI, kept for the surface hearing the keys when its
/// program sent them after, or just before, the keys moved there and reports nothing over
/// `reprise_focus_v1`.
pub fn heard(state: &mut State, heard: crate::spifocus::Heard) {
    let r = &state.magnifier.focus_reports;
    let stale =
        |&(_, since): &(_, Instant)| since.saturating_duration_since(heard.at) > HEARD_EARLY;
    if !r.following || r.keys.as_ref().is_some_and(stale) {
        return;
    }
    let Some(keys) = state.client_hearing_keys() else {
        return;
    };
    let Some(client) = keys.client() else {
        return;
    };
    let pid = i32::try_from(heard.who.pid).ok();
    if pid.is_none() || state.pid_of_client(&client.id()) != pid {
        return;
    }
    let reports = |m: &RepriseFocusV1| m.client().is_some_and(|c| c.id() == client.id());
    if r.managers.iter().any(|m| m.is_alive() && reports(m)) {
        return;
    }
    let rect = clamped(heard.rect);
    if rect.width <= 0 || rect.height <= 0 {
        return;
    }
    let at = match heard.who.origin {
        Origin::Surface => (0, 0),
        Origin::Geometry => with_states(&keys, |s| {
            let g = s
                .cached_state
                .get::<SurfaceCachedState>()
                .current()
                .geometry;
            g.map_or((0, 0), |g| (g.loc.x, g.loc.y))
        }),
    };
    let rect = Rect::new(
        rect.x.saturating_add(at.0),
        rect.y.saturating_add(at.1),
        rect.width,
        rect.height,
    );
    store(state, &keys, Some(clamped(rect)), Source::Heard);
    state.magnifier.focus_reports.last_heard = Some((heard, keys));
}

fn clamped(rect: Rect) -> Rect {
    Rect::new(
        rect.x.clamp(-REACH, REACH),
        rect.y.clamp(-REACH, REACH),
        rect.width.clamp(0, REACH),
        rect.height.clamp(0, REACH),
    )
}

fn store(state: &mut State, surface: &WlSurface, rect: Option<Rect>, source: Source) {
    let r = &state.magnifier.focus_reports;
    if !r.following {
        return;
    }
    let now = rect.map(|rect| (r.epoch, rect));
    let was = with_states(surface, |s| {
        s.data_map.insert_if_missing(Reported::default);
        let p = s.data_map.get::<Reported>().expect("inserted above");
        p.cell(source).replace(now)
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
            } => (surface, Some(clamped(Rect::new(x, y, width, height)))),
            reprise_focus_v1::Request::Clear { surface } => (surface, None),
        };
        if surface.client().map(|c| c.id()) == Some(client.id()) {
            store(state, &surface, rect, Source::Own);
        }
    }
}

#[cfg(test)]
mod tests {
    use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
    use smithay::utils::Rectangle;

    use std::time::Duration;

    use super::HEARD_EARLY;
    use crate::harness::Harness;
    use crate::harness::focus_client::reprise_focus_v1::RepriseFocusV1;
    use crate::magnifier::ZoomStep;
    use crate::raster::Rect;
    use crate::spifocus::{Heard, Origin, Who};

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

    /// A zoomed output over a 600x500 window of a client that binds no `reprise_focus_v1`
    /// unless `binds`, the window's frame, and the pid its program has.
    fn zoomed_window(binds: bool) -> (Harness, crate::harness::TestClient, Rect, u32) {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        if binds {
            let _: RepriseFocusV1 = c.bind("reprise_focus_v1", 1);
        }
        let t = h.map_toplevel(&mut c, "test.app", 600, 500);
        h.pointer_to(900.0, 700.0);
        h.state.zoom(ZoomStep::In);
        h.roundtrip(&mut c);
        let w = h.state.win(t.id).expect("the window");
        let frame = w.frame_rect();
        let pid = h
            .state
            .surface_pid(w.wl_surface())
            .expect("the client's pid");
        (h, c, frame, u32::try_from(pid).expect("a pid"))
    }

    fn heard_at(pid: u32, x: i32, y: i32, w: i32, hh: i32) -> Heard {
        Heard {
            who: Who {
                pid,
                origin: Origin::Surface,
            },
            rect: Rect::new(x, y, w, hh),
            at: std::time::Instant::now(),
        }
    }

    /// Where `x, y, w, hh` in the coordinates of the surface hearing the keys sits on the screen.
    fn on_screen(h: &Harness, x: i32, y: i32, w: i32, hh: i32) -> Option<Rect> {
        let keys = h
            .state
            .client_hearing_keys()
            .expect("a surface hears the keys");
        (h.state).surface_rect(&keys, Rectangle::new((x, y).into(), (w, hh).into()))
    }

    #[test]
    fn the_zoomed_view_holds_the_focus_heard_over_atspi_from_the_program_with_the_keys() {
        let (mut h, _c, frame, pid) = zoomed_window(false);
        crate::focusproto::heard(&mut h.state, heard_at(pid, 500, 400, 80, 24));
        assert_eq!(held(&h), on_screen(&h, 500, 400, 80, 24));
        assert_ne!(held(&h), Some(frame));

        crate::focusproto::heard(&mut h.state, heard_at(pid, 20, 30, 90, 22));
        assert_eq!(held(&h), on_screen(&h, 20, 30, 90, 22), "the next focus");
    }

    /// The program maps a second window and the keys move to it; its frame.
    fn second_window_takes_the_keys(h: &mut Harness, c: &mut crate::harness::TestClient) -> Rect {
        let b = h.map_toplevel(c, "test.app", 400, 300);
        h.state.focus_window(b.id);
        h.roundtrip(c);
        h.state.win(b.id).expect("the second window").frame_rect()
    }

    /// `heard` with its time set `before` the keys last moved.
    fn heard_before_the_keys(h: &Harness, mut heard: Heard, before: Duration) -> Heard {
        let keys = &h.state.magnifier.focus_reports.keys;
        let (_, since) = keys.as_ref().expect("the keys moved");
        heard.at = *since - before;
        heard
    }

    #[test]
    fn a_focus_heard_before_the_keys_moved_to_another_window_of_the_program_is_dropped() {
        let (mut h, mut c, _frame, pid) = zoomed_window(false);
        let frame_b = second_window_takes_the_keys(&mut h, &mut c);
        let late = heard_at(pid, 500, 400, 80, 24);
        let late = heard_before_the_keys(&h, late, HEARD_EARLY + Duration::from_millis(1));
        crate::focusproto::heard(&mut h.state, late);
        assert_eq!(
            held(&h),
            Some(frame_b),
            "the first window's focus came late"
        );

        crate::focusproto::heard(&mut h.state, heard_at(pid, 20, 30, 90, 22));
        assert_eq!(
            held(&h),
            on_screen(&h, 20, 30, 90, 22),
            "the second window's"
        );
    }

    #[test]
    fn a_focus_heard_just_before_the_program_moved_the_keys_is_held() {
        let (mut h, mut c, _frame, pid) = zoomed_window(false);
        second_window_takes_the_keys(&mut h, &mut c);
        let early = heard_at(pid, 20, 30, 90, 22);
        let early = heard_before_the_keys(&h, early, HEARD_EARLY);
        crate::focusproto::heard(&mut h.state, early);
        assert_eq!(held(&h), on_screen(&h, 20, 30, 90, 22));
    }

    #[test]
    fn a_focus_heard_just_before_the_keys_moved_goes_with_them() {
        let (mut h, mut c, _frame, pid) = zoomed_window(false);
        let mut early = heard_at(pid, 20, 30, 90, 22);
        // Stamped after any time the move can take, so it lands within HEARD_EARLY however slow.
        early.at += Duration::from_secs(3600);
        crate::focusproto::heard(&mut h.state, early);
        second_window_takes_the_keys(&mut h, &mut c);
        assert_eq!(held(&h), on_screen(&h, 20, 30, 90, 22));
    }

    /// Dates the last focus heard far enough back that the next move of the keys leaves it.
    fn heard_long_ago(h: &mut Harness) {
        let r = &mut h.state.magnifier.focus_reports;
        let (last, _) = r.last_heard.as_mut().expect("a focus was heard");
        last.at -= Duration::from_secs(7200);
    }

    #[test]
    fn a_window_keeps_its_heard_focus_when_its_program_opens_another_window_just_after() {
        let (mut h, mut c, _frame, pid) = zoomed_window(false);
        let keys = h
            .state
            .client_hearing_keys()
            .expect("the window hears the keys");
        let a = h.state.window_for_surface(&keys).expect("its window");
        let mut early = heard_at(pid, 20, 30, 90, 22);
        early.at += Duration::from_secs(3600);
        crate::focusproto::heard(&mut h.state, early);
        second_window_takes_the_keys(&mut h, &mut c);
        heard_long_ago(&mut h);
        h.state.focus_window(a);
        h.roundtrip(&mut c);
        assert_eq!(held(&h), on_screen(&h, 20, 30, 90, 22));
    }

    #[test]
    fn a_focus_heard_just_before_a_menu_took_the_keys_leaves_its_window() {
        let (mut h, mut c, frame, pid) = zoomed_window(false);
        let keys = h
            .state
            .client_hearing_keys()
            .expect("the window hears the keys");
        let id = h.state.window_for_surface(&keys).expect("its window");
        let t = crate::harness::Toplevel { id, shell: 0 };
        let mut early = heard_at(pid, 20, 30, 90, 22);
        early.at += Duration::from_secs(3600);
        crate::focusproto::heard(&mut h.state, early);
        let popup = h.map_popup(&mut c, t, 120, 90);
        heard_long_ago(&mut h);
        popup.popup.destroy();
        popup.xdg.destroy();
        popup.surface.destroy();
        h.roundtrip(&mut c);
        assert_eq!(h.state.client_hearing_keys(), Some(keys));
        assert_eq!(held(&h), Some(frame), "the menu's focus closed with it");
    }

    #[test]
    fn a_focus_the_next_keys_holder_refuses_stays_with_its_window() {
        let (mut h, mut c, _frame, pid) = zoomed_window(false);
        let mut early = heard_at(pid, 20, 30, 90, 22);
        early.at += Duration::from_secs(3600);
        let keys = h
            .state
            .client_hearing_keys()
            .expect("the window hears the keys");
        let a = h.state.window_for_surface(&keys).expect("its window");
        crate::focusproto::heard(&mut h.state, early);
        let mut reporter = h.connect();
        let _: RepriseFocusV1 = reporter.bind("reprise_focus_v1", 1);
        let b = h.map_toplevel(&mut reporter, "test.reporter", 400, 300);
        h.state.focus_window(b.id);
        h.roundtrip(&mut reporter);
        h.state.focus_window(a);
        h.roundtrip(&mut c);
        assert_eq!(held(&h), on_screen(&h, 20, 30, 90, 22));
    }

    #[test]
    fn a_focus_counted_from_the_window_geometry_is_moved_by_the_geometrys_corner() {
        let (mut h, mut c, _frame, pid) = zoomed_window(false);
        let shell = &c.side.shells[0];
        shell.xdg.set_window_geometry(10, 12, 580, 476);
        shell.surface.commit();
        h.roundtrip(&mut c);
        let mut heard = heard_at(pid, 500, 400, 80, 24);
        heard.who.origin = Origin::Geometry;
        crate::focusproto::heard(&mut h.state, heard);
        assert_eq!(held(&h), on_screen(&h, 510, 412, 80, 24));
    }

    #[test]
    fn a_focus_heard_from_another_process_or_with_no_size_is_dropped() {
        let (mut h, _c, frame, pid) = zoomed_window(false);
        crate::focusproto::heard(&mut h.state, heard_at(pid + 1, 500, 400, 80, 24));
        assert_eq!(held(&h), Some(frame), "another program's focus");
        crate::focusproto::heard(&mut h.state, heard_at(pid, 500, 400, 0, 24));
        crate::focusproto::heard(&mut h.state, heard_at(pid, -1, -1, -1, -1));
        assert_eq!(held(&h), Some(frame), "an object with no extents");
    }

    #[test]
    fn a_program_reporting_its_own_focus_is_not_followed_over_atspi() {
        let (mut h, _c, frame, pid) = zoomed_window(true);
        crate::focusproto::heard(&mut h.state, heard_at(pid, 500, 400, 80, 24));
        assert_eq!(held(&h), Some(frame));
    }

    #[test]
    fn a_focus_heard_unzoomed_or_in_an_earlier_zoom_is_not_held() {
        let (mut h, mut c, frame, pid) = zoomed_window(false);
        crate::focusproto::heard(&mut h.state, heard_at(pid, 500, 400, 80, 24));
        h.state.zoom(ZoomStep::Reset);
        h.roundtrip(&mut c);
        crate::focusproto::heard(&mut h.state, heard_at(pid, 20, 30, 90, 22));
        h.state.zoom(ZoomStep::In);
        h.roundtrip(&mut c);
        assert_eq!(held(&h), Some(frame));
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
