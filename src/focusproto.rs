//! `reprise_focus_v1`: programs report where their focused control sits, for the magnifier to
//! follow. One that never binds it is heard over AT-SPI instead ([`heard`]).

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

crate::protocol::server_protocol!("protocols/reprise-focus-v1.xml");

const VERSION: u32 = 1;

/// How far out a reported place may sit, so mapping it to the screen cannot overflow.
const REACH: i32 = 1 << 16;

/// A program that moves the keys itself with a popup grab sends its AT-SPI focus and its Wayland
/// request on separate sockets, so that focus can come this long before the keys move.
const HEARD_EARLY: Duration = Duration::from_millis(50);

pub fn advertise(dh: &DisplayHandle) {
    dh.create_global::<State, RepriseFocusV1, _>(VERSION, FocusGlobal);
}

#[derive(Default)]
pub struct Reports {
    managers: Vec<RepriseFocusV1>,
    following: bool,
    /// Counts each turn on; a place reported under an older one is stale.
    epoch: u32,
    /// The surface the keys last moved to, and when.
    keys: Option<(Option<ObjectId>, Instant)>,
    /// With the surface it was kept for.
    last_heard: Option<(crate::spifocus::Heard, WlSurface)>,
    pub spi: crate::spifocus::Spi,
}

/// By the program itself and over AT-SPI, each with its [`Reports::epoch`].
#[derive(Default)]
struct Reported {
    own: Cell<Option<(u32, Rect, Origin)>>,
    heard: Cell<Option<(u32, Rect, Origin)>>,
}

#[derive(Clone, Copy)]
enum Source {
    Own,
    Heard,
}

impl Reported {
    fn cell(&self, source: Source) -> &Cell<Option<(u32, Rect, Origin)>> {
        match source {
            Source::Own => &self.own,
            Source::Heard => &self.heard,
        }
    }
}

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

/// In layout coordinates.
pub fn reported(state: &State) -> Option<Rect> {
    let r = &state.magnifier.focus_reports;
    if !r.following {
        return None;
    }
    let keys = state.client_hearing_keys()?;
    let current = |surface: &WlSurface| {
        let fresh = |p: Option<(u32, Rect, Origin)>| p.filter(|&(epoch, ..)| epoch == r.epoch);
        with_states(surface, |s| {
            let p = s.data_map.get::<Reported>()?;
            fresh(p.own.get()).or_else(|| fresh(p.heard.get()))
        })
        .map(|(_, rect, origin)| (surface.clone(), rect, origin))
    };
    let root = || find_popup_root_surface(&state.popups.find_popup(&keys)?).ok();
    // A menu open in a popup takes the keys while its program reports on the toplevel.
    let (surface, rect, origin) = current(&keys).or_else(|| current(&root()?))?;
    let (surface, rect) = match origin {
        Origin::Surface => (surface, rect),
        Origin::Geometry => {
            let surface = root().unwrap_or(surface);
            let at = with_states(&surface, |s| {
                let g = s.cached_state.get::<SurfaceCachedState>().current().geometry;
                g.map_or((0, 0), |g| (g.loc.x, g.loc.y))
            });
            let (x, y) = (rect.x.saturating_add(at.0), rect.y.saturating_add(at.1));
            (surface, clamped(Rect::new(x, y, rect.width, rect.height)))
        }
    };
    let local = Rectangle::new((rect.x, rect.y).into(), (rect.width, rect.height).into());
    state.surface_rect(&surface, local)
}

/// A focus heard over AT-SPI more than [`HEARD_EARLY`] ago was another surface's; one heard since
/// goes with the keys.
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
    // Once the focus change is done, outside the seat's locks. The old surface keeps it unless it
    // went to a menu of its own.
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

/// Kept only for the surface hearing the keys, and only while its program reports nothing over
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
    if !state.program_of(&client.id()).runs_as(pid, heard.who.app.as_deref()) {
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
    store(state, &keys, Some((rect, heard.who.origin)), Source::Heard);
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

fn store(state: &mut State, surface: &WlSurface, at: Option<(Rect, Origin)>, source: Source) {
    let r = &state.magnifier.focus_reports;
    if !r.following {
        return;
    }
    let now = at.map(|(rect, origin)| (r.epoch, rect, origin));
    let was = with_states(surface, |s| {
        s.data_map.get_or_insert(Reported::default).cell(source).replace(now)
    });
    if was != now && state.client_hearing_keys().as_ref() == Some(surface) {
        let zoomed: Vec<_> =
            (state.scene.outputs().iter()).filter(|o| state.magnifier.zooms(o)).cloned().collect();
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
        _client: &Client,
        _resource: &RepriseFocusV1,
        request: reprise_focus_v1::Request,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        let (surface, at) = match request {
            reprise_focus_v1::Request::Destroy => return,
            reprise_focus_v1::Request::Set { surface, x, y, width, height } => {
                let rect = clamped(Rect::new(x, y, width, height));
                (surface, Some((rect, Origin::Surface)))
            }
            reprise_focus_v1::Request::Clear { surface } => (surface, None),
        };
        store(state, &surface, at, Source::Own);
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

    /// In layout coordinates.
    fn held(h: &Harness) -> Option<Rect> {
        let o = h.state.scene.outputs()[0].clone();
        let (x, y, w, ht) = h.state.magnifier_focus(&o)?;
        Some(Rect::new(x as i32, y as i32, w as i32, ht as i32))
    }

    #[test]
    fn the_zoomed_view_holds_the_focused_control_a_program_reports() {
        let (mut h, mut c) = Harness::new().screen_and_client();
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
            h.state.surface_rect(&server, Rectangle::new((x, y).into(), (w, hh).into()))
        };
        assert_eq!(held(&h), at(500, 400, 80, 24), "the reported control");

        focus.clear(&surface);
        h.roundtrip(&mut c);
        assert_eq!(held(&h), Some(frame), "cleared: the window again");
    }

    #[test]
    fn an_open_menu_popup_holds_the_report_of_its_toplevel() {
        let (mut h, mut c) = Harness::new().screen_and_client();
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

        let server: WlSurface = h.server_object(&c, &popup.surface);
        assert_eq!(h.state.client_hearing_keys(), Some(server), "the menu takes the keys");
        assert_eq!(held(&h), reported, "the toplevel's reported control");
    }

    /// `binds`: the client binds `reprise_focus_v1`. Returns the window's frame and its program's
    /// pid too.
    fn zoomed_window(binds: bool) -> (Harness, crate::harness::TestClient, Rect, u32) {
        let (mut h, mut c) = Harness::new().screen_and_client();
        if binds {
            let _: RepriseFocusV1 = c.bind("reprise_focus_v1", 1);
        }
        let (frame, pid) = zoom_over(&mut h, &mut c);
        (h, c, frame, pid)
    }

    /// Maps `c`'s window and zooms in; its frame and `c`'s pid.
    fn zoom_over(h: &mut Harness, c: &mut crate::harness::TestClient) -> (Rect, u32) {
        let t = h.map_toplevel(c, "test.app", 600, 500);
        h.pointer_to(900.0, 700.0);
        h.state.zoom(ZoomStep::In);
        h.roundtrip(c);
        let w = h.state.win(t.id).expect("the window");
        let frame = w.frame_rect();
        let pid = h.state.surface_pid(w.wl_surface()).expect("the client's pid");
        (frame, u32::try_from(pid).expect("a pid"))
    }

    fn heard_at(pid: u32, x: i32, y: i32, w: i32, hh: i32) -> Heard {
        Heard {
            who: Who { pid, app: None, origin: Origin::Surface },
            rect: Rect::new(x, y, w, hh),
            at: std::time::Instant::now(),
        }
    }

    /// From the coordinates of the surface hearing the keys.
    fn on_screen(h: &Harness, x: i32, y: i32, w: i32, hh: i32) -> Option<Rect> {
        let keys = h.state.client_hearing_keys().expect("a surface hears the keys");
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

    /// Returns the second window's frame.
    fn second_window_takes_the_keys(h: &mut Harness, c: &mut crate::harness::TestClient) -> Rect {
        let b = h.map_toplevel(c, "test.app", 400, 300);
        h.state.focus_window(b.id);
        h.roundtrip(c);
        h.state.win(b.id).expect("the second window").frame_rect()
    }

    fn heard_before_the_keys(h: &Harness, mut heard: Heard, before: Duration) -> Heard {
        let keys = &h.state.magnifier.focus_reports.keys;
        let (_, since) = keys.as_ref().expect("the keys moved");
        heard.at = *since - before;
        heard
    }

    #[test]
    fn a_focus_heard_too_long_before_the_keys_moved_to_another_window_of_the_program_is_dropped() {
        for (before, holds) in
            [(HEARD_EARLY, true), (HEARD_EARLY + Duration::from_millis(1), false)]
        {
            let (mut h, mut c, _frame, pid) = zoomed_window(false);
            let frame_b = second_window_takes_the_keys(&mut h, &mut c);
            let heard = heard_before_the_keys(&h, heard_at(pid, 20, 30, 90, 22), before);
            crate::focusproto::heard(&mut h.state, heard);
            let want = if holds { on_screen(&h, 20, 30, 90, 22) } else { Some(frame_b) };
            assert_eq!(held(&h), want, "heard {before:?} before");

            crate::focusproto::heard(&mut h.state, heard_at(pid, 200, 130, 80, 24));
            assert_eq!(held(&h), on_screen(&h, 200, 130, 80, 24), "the second window's");
        }
    }

    #[test]
    fn a_focus_heard_just_before_the_keys_moved_goes_with_them() {
        let (mut h, mut c, _frame, pid) = zoomed_window(false);
        let mut early = heard_at(pid, 20, 30, 90, 22);
        // Later than the move can take, so it counts as heard within HEARD_EARLY however slow.
        early.at += Duration::from_secs(3600);
        crate::focusproto::heard(&mut h.state, early);
        second_window_takes_the_keys(&mut h, &mut c);
        assert_eq!(held(&h), on_screen(&h, 20, 30, 90, 22));
    }

    /// Far enough back that the next move of the keys leaves it.
    fn heard_long_ago(h: &mut Harness) {
        let r = &mut h.state.magnifier.focus_reports;
        let (last, _) = r.last_heard.as_mut().expect("a focus was heard");
        last.at -= Duration::from_secs(7200);
    }

    #[test]
    fn a_window_keeps_its_heard_focus_when_its_program_opens_another_window_just_after() {
        let (mut h, mut c, _frame, pid) = zoomed_window(false);
        let keys = h.state.client_hearing_keys().expect("the window hears the keys");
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
        let keys = h.state.client_hearing_keys().expect("the window hears the keys");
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
        let keys = h.state.client_hearing_keys().expect("the window hears the keys");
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
        let keys = h.state.client_hearing_keys().expect("the window hears the keys");
        let id = h.state.window_for_surface(&keys).expect("its window");
        let shell = &c.side.shells[0];
        shell.xdg.set_window_geometry(10, 12, 580, 476);
        shell.surface.commit();
        h.roundtrip(&mut c);
        let mut heard = heard_at(pid, 500, 400, 80, 24);
        heard.who.origin = Origin::Geometry;
        crate::focusproto::heard(&mut h.state, heard.clone());
        let want = on_screen(&h, 510, 412, 80, 24);
        assert_eq!(held(&h), want);

        let t = crate::harness::Toplevel { id, shell: 0 };
        h.map_popup_with(&mut c, t, 120, 90, |p| p.set_anchor_rect(300, 200, 1, 1));
        assert_ne!(h.state.client_hearing_keys(), Some(keys), "the menu takes the keys");
        heard.at = std::time::Instant::now();
        crate::focusproto::heard(&mut h.state, heard);
        assert_eq!(held(&h), want, "an item of the window's menu");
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
    fn a_focus_heard_from_the_bus_proxy_of_the_flatpak_app_with_the_keys_is_held() {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect_in_flatpak_as("org.example.App", i32::MAX - 40);
        let (frame, pid) = zoom_over(&mut h, &mut c);
        for (app, kept) in
            [(None, false), (Some("org.example.Other"), false), (Some("org.example.App"), true)]
        {
            let mut focus = heard_at(pid - 1, 500, 400, 80, 24);
            focus.who.app = app.map(Into::into);
            crate::focusproto::heard(&mut h.state, focus);
            let want = if kept { on_screen(&h, 500, 400, 80, 24) } else { Some(frame) };
            assert_eq!(held(&h), want, "{app:?}");
        }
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
        let (mut h, mut c) = Harness::new().screen_and_client();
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
        assert_eq!(held(&h), Some(frame), "a report from the last zoom is stale");

        h.state.config.accessibility.magnifier_follow = Follow::Pointer;
        h.state.sync_focus_reports();
        h.roundtrip(&mut c);
        assert_eq!(c.side.focus_follow, [0, 1, 0, 1, 0], "pointer only asks for none");
    }
}
