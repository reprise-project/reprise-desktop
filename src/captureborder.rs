//! The red border around each output, window and area being captured (`[privacy] capture_border`,
//! `[remote_desktop] capture_border`). Only the screen's own frames add it, so no capture shows it.

use std::time::{Duration, Instant};

use smithay::{
    backend::renderer::{
        element::{Id, Kind, solid::SolidColorRenderElement},
        utils::CommitCounter,
    },
    output::Output,
    reexports::{
        calloop::{RegistrationToken, timer::TimeoutAction},
        wayland_server::backend::ClientId,
    },
    utils::{Logical, Physical, Rectangle},
};

use reprisescene::{Mark, NodeId};

use crate::{compositor::State, raster::Rect, window::WindowId};

const COLOUR: [u8; 3] = [0xFF, 0x20, 0x20];
/// Design pixels; whole physical pixels at the output's scale.
const WIDTH: i32 = 3;

/// Two wlr-screencopy frames of one area this close together are a recording, not screenshots.
const SUSTAIN: Duration = Duration::from_secs(1);
/// How long a wlr recording outlives its last frame.
#[cfg(not(test))]
pub const HOLD: Duration = Duration::from_secs(1);
/// Shorter than the sharing dot's test hold, so tests see the dot outlast it.
#[cfg(test)]
pub const HOLD: Duration = Duration::from_millis(300);
const TICK: Duration = Duration::from_millis(250);

/// How long balloons wait after the last share ended: as long as the sharing dot outlives a
/// capture.
#[cfg(not(test))]
const SHARE_HOLD: Duration = Duration::from_secs(5);
#[cfg(test)]
const SHARE_HOLD: Duration = Duration::from_millis(500);

/// The output, for an area its output-local logical rect, and the client asking.
pub type WlrKey = (Output, Option<Rectangle<i32, Logical>>, Option<ClientId>);

#[derive(Default)]
pub struct CaptureBorder {
    tracks: Vec<Track<WlrKey>>,
    tick: Option<RegistrationToken>,
    ids: Vec<[Id; 4]>,
    shown: Vec<Edge>,
    share: Share,
}

/// The ongoing captures but the remote desktop server's.
#[derive(Default)]
enum Share {
    #[default]
    None,
    Live,
    /// They ended [`SHARE_HOLD`] ago at most.
    Held(RegistrationToken),
}

struct Track<K> {
    key: K,
    last: Instant,
    sustained: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Captured<O, W> {
    Output(O),
    Window(W),
    /// In output-local logical pixels.
    Region(O, Rectangle<i32, Logical>),
}

/// A border just inside `rect`'s edge, in global logical pixels; a window's is stacked with it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Edge<W = WindowId> {
    rect: Rectangle<i32, Logical>,
    window: Option<W>,
}

/// A second frame within `SUSTAIN` marks a recording.
fn arrive<K: PartialEq>(tracks: &mut Vec<Track<K>>, key: K, now: Instant) {
    match tracks.iter_mut().find(|t| t.key == key) {
        Some(t) => {
            t.sustained = now.duration_since(t.last) <= SUSTAIN;
            t.last = now;
        }
        None => tracks.push(Track { key, last: now, sustained: false }),
    }
}

/// The recording ran all the while its `copy_with_damage` frame waited, so it holds as after a
/// frame of a sustained run.
fn filled<K: PartialEq>(tracks: &mut [Track<K>], key: &K, now: Instant) {
    if let Some(t) = tracks.iter_mut().find(|t| t.key == *key) {
        t.last = now;
        t.sustained = true;
    }
}

fn prune<K: PartialEq>(tracks: &mut Vec<Track<K>>, waiting: &[K], now: Instant) {
    tracks.retain(|t| waiting.contains(&t.key) || now.duration_since(t.last) <= SUSTAIN.max(HOLD));
}

/// The wlr captures that get a border: sustained ones, and any with a `copy_with_damage` frame
/// waiting, which only a recorder asks for.
fn live_wlr<'a, K: PartialEq>(
    tracks: &'a [Track<K>],
    waiting: &[K],
    now: Instant,
) -> impl Iterator<Item = &'a K> {
    tracks
        .iter()
        .filter(move |t| {
            waiting.contains(&t.key) || (t.sustained && now.duration_since(t.last) <= HOLD)
        })
        .map(|t| &t.key)
}

/// The border, the sharing dot and a virtual screen's frame rate all go by these.
pub fn recorded_wlr(state: &State) -> Vec<WlrKey> {
    let waiting = state.captures.wlr_waiting();
    let live = live_wlr(&state.capture_border.tracks, &waiting, Instant::now());
    live.cloned().collect()
}

pub fn last_recorded(state: &State) -> Option<Instant> {
    let tracks = &state.capture_border.tracks;
    tracks.iter().filter(|t| t.sustained).map(|t| t.last).max()
}

/// Deduplicated; `window` is the border's rect round one that shows.
fn edges<O, W: Copy + PartialEq>(
    targets: &[Captured<O, W>],
    output_rect: impl Fn(&O) -> Rectangle<i32, Logical>,
    window: impl Fn(W) -> Option<Rectangle<i32, Logical>>,
) -> Vec<Edge<W>> {
    let mut out: Vec<Edge<W>> = Vec::new();
    for t in targets {
        let (rect, window) = match t {
            Captured::Output(o) => (Some(output_rect(o)), None),
            Captured::Window(w) => (window(*w), Some(*w)),
            Captured::Region(o, r) => {
                let geo = output_rect(o);
                let round = |mut r: Rectangle<i32, Logical>| {
                    r.loc -= (WIDTH, WIDTH).into();
                    r.size += (2 * WIDTH, 2 * WIDTH).into();
                    r.intersection(geo)
                };
                let area = Rectangle::new(geo.loc + r.loc, r.size).intersection(geo);
                (area.and_then(round), None)
            }
        };
        if let Some(e) = rect.map(|rect| Edge { rect, window })
            && !out.contains(&e)
        {
            out.push(e);
        }
    }
    out
}

/// Top, bottom, left, right, in output-local physical pixels.
fn strips(
    outer: Rectangle<i32, Logical>,
    output: Rectangle<i32, Logical>,
    scale: f64,
) -> Option<[Rectangle<i32, Physical>; 4]> {
    if !outer.overlaps(output) {
        return None;
    }
    let px = |v: i32, origin: i32| (f64::from(v - origin) * scale).round() as i32;
    let x0 = px(outer.loc.x, output.loc.x);
    let y0 = px(outer.loc.y, output.loc.y);
    let x1 = px(outer.loc.x + outer.size.w, output.loc.x);
    let y1 = px(outer.loc.y + outer.size.h, output.loc.y);
    let w = ((f64::from(WIDTH) * scale).round() as i32).max(1);
    let rect = |x, y, w: i32, h: i32| Rectangle::new((x, y).into(), (w.max(0), h.max(0)).into());
    Some([
        rect(x0, y0, x1 - x0, w),
        rect(x0, y1 - w, x1 - x0, w),
        rect(x0, y0 + w, w, y1 - y0 - 2 * w),
        rect(x1 - w, y0 + w, w, y1 - y0 - 2 * w),
    ])
}

/// What is being recorded or shared now; a screenshot is neither. The border and the sharing
/// indicator go by this, the automatic Do Not Disturb by [`holds_balloons`].
pub fn ongoing(state: &State) -> Vec<Captured<Output, WindowId>> {
    shared(state, true, true)
}

/// [`ongoing`], the remote desktop server's captures only `with_remote`, the screen recorder's
/// `with_recorder`.
fn shared(
    state: &State,
    with_remote: bool,
    with_recorder: bool,
) -> Vec<Captured<Output, WindowId>> {
    let mut targets = state.captures.targets(with_remote, with_recorder);
    targets.extend(recorded_wlr(state).into_iter().map(|(o, r, _)| match r {
        Some(r) => Captured::Region(o, r),
        None => Captured::Output(o),
    }));
    targets
}

fn current_edges(state: &State) -> Vec<Edge> {
    if !state.config.capture_border {
        return Vec::new();
    }
    // The recorder captures before its first picture is in the file, and a whole output for an area.
    let mut targets = shared(state, state.config.remote_desktop.capture_border, false);
    targets.extend(crate::screenrecord::border_target(state));
    if targets.is_empty() {
        return Vec::new();
    }
    edges(&targets, reprisescene::output_rect, |w| {
        let win = state.win(w).filter(|win| win.mapped)?;
        let shows = !state.window_locked(w)
            && !state.minimized_along_chain(w)
            && state.on_current_desktop(w);
        let frame = win.visible_frame();
        let r = frame.inset(-WIDTH).intersect(&room(state, frame));
        (shows && !r.is_empty())
            .then(|| Rectangle::new((r.x, r.y).into(), (r.width, r.height).into()))
    })
}

/// Where a border round `frame` shows: on the outputs under it, above any taskbar it leaves free.
fn room(state: &State, frame: Rect) -> Rect {
    let on = |o: &Output| {
        let whole = state.layout_box(Some(o));
        let usable = state.usable_area(Some(o));
        let part = frame.intersect(&whole);
        if part.intersect(&usable) == part { usable } else { whole }
    };
    (state.scene.outputs().iter())
        .filter(|o| state.layout_box(Some(o)).intersects(frame))
        .map(on)
        .fold(Rect::default(), |a, b| a.join(&b))
}

/// Whether the screen is shared, or was until [`SHARE_HOLD`] ago, with anyone but the remote
/// desktop server: its client is the user at another screen, who gets the balloons there.
pub fn holds_balloons(state: &State) -> bool {
    !matches!(state.capture_border.share, Share::None)
}

#[cfg(test)]
pub fn set_shared(state: &mut State, on: bool) {
    state.privacy.set_sharing(on);
    state.capture_border.share = if on { Share::Live } else { Share::None };
}

fn follow_share(state: &mut State) {
    let live = !shared(state, false, true).is_empty();
    match (&state.capture_border.share, live) {
        (Share::Live, true) | (Share::None | Share::Held(_), false) => return,
        (Share::None, true) => state.capture_border.share = Share::Live,
        (Share::Held(_), true) => {
            let held = std::mem::replace(&mut state.capture_border.share, Share::Live);
            if let Share::Held(t) = held {
                state.handle.remove(t);
            }
        }
        (Share::Live, false) => {
            let held = crate::timers::once(&state.handle, SHARE_HOLD, |state| {
                state.capture_border.share = Share::None;
                crate::notifyview::suppress_changed(state);
            });
            state.capture_border.share = Share::Held(held);
        }
    }
    crate::notifyview::suppress_changed(state);
}

/// For the screen only, none on a locked output: what goes over all else, and the windows' borders.
pub fn elements(state: &mut State, output: &Output) -> (Vec<SolidColorRenderElement>, Vec<Mark>) {
    let (mut top, mut marks) = (Vec::new(), Vec::new());
    if state.locked_on(output) {
        return (top, marks);
    }
    let edges = current_edges(state);
    let geo = reprisescene::output_rect(output);
    let scale = output.current_scale().fractional_scale();
    let [r, g, b] = COLOUR.map(|c| f32::from(c) / 255.0);
    let ids = &mut state.capture_border.ids;
    ids.resize_with(ids.len().max(edges.len()), || std::array::from_fn(|_| Id::new()));
    for (edge, ids) in edges.iter().zip(ids.iter()) {
        let Some(rects) = strips(edge.rect, geo, scale) else {
            continue;
        };
        let strips =
            (rects.into_iter().zip(ids)).filter(|(rect, _)| !rect.is_empty()).map(|(rect, id)| {
                SolidColorRenderElement::new(
                    id.clone(),
                    rect,
                    CommitCounter::default(),
                    [r, g, b, 1.0],
                    Kind::Unspecified,
                )
            });
        match edge.window.and_then(|w| state.windows.iter().find(|x| x.id == w)) {
            Some(w) => {
                let mut over = vec![w.dim.into(), w.surface.into()];
                over.extend(w.frame.map(NodeId::from));
                marks.push(Mark { over, strips: strips.collect() });
            }
            None => top.extend(strips),
        }
    }
    (top, marks)
}

pub fn refresh(state: &mut State) {
    follow_share(state);
    let now = current_edges(state);
    if now != state.capture_border.shown {
        log::info!("capture border around {} rects", now.len());
        state.capture_border.shown = now;
        crate::backend::schedule_all(state, crate::backend::Ask::Scene);
    }
}

/// A frame arrived, filled or waiting; the caller refreshes the border.
pub fn wlr_frame(state: &mut State, key: WlrKey) {
    arrive(&mut state.capture_border.tracks, key, Instant::now());
    if state.capture_border.tick.is_none() {
        state.capture_border.tick = Some(crate::timers::every(&state.handle, TICK, tick));
    }
}

/// A waiting frame was filled: the border and the dot hold until the recorder's next copy.
pub fn wlr_filled(state: &mut State, key: &WlrKey) {
    filled(&mut state.capture_border.tracks, key, Instant::now());
}

/// Client `id`'s captures were stopped: they end without a hold.
pub fn wlr_forget(state: &mut State, id: &ClientId) {
    (state.capture_border.tracks).retain(|t| t.key.2.as_ref() != Some(id));
}

pub fn wlr_live(state: &State, key: &WlrKey) -> bool {
    recorded_wlr(state).contains(key)
}

/// Runs while wlr captures are tracked. A recording ends here, with no request of its own, so the
/// sharing dot hears of it too.
fn tick(state: &mut State) -> TimeoutAction {
    let waiting = state.captures.wlr_waiting();
    prune(&mut state.capture_border.tracks, &waiting, Instant::now());
    crate::privacy::captures_changed(state);
    refresh(state);
    if state.capture_border.tracks.is_empty() {
        state.capture_border.tick = None;
        return TimeoutAction::Drop;
    }
    TimeoutAction::ToDuration(TICK)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: i32, y: i32, w: i32, h: i32) -> Rectangle<i32, Logical> {
        Rectangle::new((x, y).into(), (w, h).into())
    }

    fn output(o: &u8) -> Rectangle<i32, Logical> {
        match o {
            0 => rect(0, 0, 1920, 1080),
            _ => rect(1920, 0, 1280, 1024),
        }
    }

    #[test]
    fn each_captured_target_has_one_border() {
        type Target = Captured<u8, u8>;
        let frame = rect(100, 80, 640, 480);
        let region = Target::Region(1, rect(10, 20, 300, 200));
        let rows: [(&str, &[Target], Edge<u8>); 4] = [
            (
                "an output, inside its edge",
                &[Target::Output(1)],
                Edge { rect: rect(1920, 0, 1280, 1024), window: None },
            ),
            (
                "an output captured twice",
                &[Target::Output(0), Target::Output(0)],
                Edge { rect: rect(0, 0, 1920, 1080), window: None },
            ),
            (
                "a window, stacked with it",
                &[Target::Window(7)],
                Edge { rect: frame, window: Some(7) },
            ),
            (
                "a region, outside it in global pixels",
                &[region],
                Edge { rect: rect(1927, 17, 306, 206), window: None },
            ),
        ];
        for (target, captured, edge) in rows {
            assert_eq!(edges(captured, output, |_| Some(frame)), [edge], "{target}");
        }
    }

    #[test]
    fn a_captured_window_has_its_border_only_while_it_shows() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 640, 480);
        h.state.set_desktop_count(2);
        let mut c = h.connect();
        let t = h.map_toplevel(&mut c, "test.app", 200, 100).id;
        let mut viewer = h.connect_app_capture((640, 480), "test.viewer");
        let _cast = viewer.window_session(&mut h);
        h.state.win_mut(t).unwrap().client_shadow = crate::raster::Insets::new(10, 10, 5, 15);
        let f = h.state.win(t).unwrap().visible_frame();
        let around = rect(f.x - 3, f.y - 3, f.width + 6, f.height + 6);
        let border = Edge { rect: around, window: Some(t) };
        assert_eq!(current_edges(&h.state), [border]);
        h.state.set_minimized(t, true);
        assert_eq!(current_edges(&h.state), [], "minimized");
        h.state.set_minimized(t, false);
        assert_eq!(current_edges(&h.state), [border], "back");
        h.state.switch_desktop(1);
        assert_eq!(current_edges(&h.state), [], "on another desktop");
        h.state.switch_desktop(0);
        assert_eq!(current_edges(&h.state), [border], "its desktop again");
        h.state.lock.helpers.finger = |_| None;
        crate::lockview::lock(&mut h.state);
        assert_eq!(current_edges(&h.state), [], "under the lock");
    }

    #[test]
    fn a_single_wlr_frame_gets_no_border_and_sustained_frames_do() {
        let t0 = Instant::now();
        let mut tracks = Vec::new();
        arrive(&mut tracks, 'a', t0);
        assert_eq!(live_wlr(&tracks, &[], t0).count(), 0, "a screenshot");
        arrive(&mut tracks, 'a', t0 + Duration::from_millis(40));
        let at = |ms| t0 + Duration::from_millis(ms);
        assert_eq!(live_wlr(&tracks, &[], at(40)).collect::<Vec<_>>(), [&'a']);
        assert_eq!(live_wlr(&tracks, &[], at(40) + HOLD).count(), 1, "held");
        assert_eq!(live_wlr(&tracks, &[], at(100) + HOLD).count(), 0, "hold over");
        arrive(&mut tracks, 'b', t0);
        arrive(&mut tracks, 'b', at(3000));
        assert_eq!(live_wlr(&tracks, &[], at(3000)).count(), 0, "two screenshots far apart");
    }

    #[test]
    fn a_waiting_damage_frame_keeps_the_border_until_it_goes() {
        let t0 = Instant::now();
        let mut tracks = Vec::new();
        arrive(&mut tracks, 'a', t0);
        let late = t0 + Duration::from_secs(60);
        assert_eq!(live_wlr(&tracks, &['a'], late).count(), 1);
        prune(&mut tracks, &['a'], late);
        assert_eq!(tracks.len(), 1);
        prune(&mut tracks, &[], late);
        assert!(tracks.is_empty());
    }

    #[test]
    fn a_recording_resumed_after_a_still_wait_keeps_its_border_until_its_next_copies() {
        let t0 = Instant::now();
        let at = |ms| t0 + Duration::from_millis(ms);
        let mut tracks = Vec::new();
        arrive(&mut tracks, 'a', at(0));
        arrive(&mut tracks, 'a', at(16));
        assert_eq!(live_wlr(&tracks, &['a'], at(5016)).count(), 1, "waiting");
        filled(&mut tracks, &'a', at(5016));
        for t in [5016, 5040] {
            assert_eq!(
                live_wlr(&tracks, &[], at(t)).count(),
                1,
                "{t} ms: the filled copy holds the border"
            );
        }
        let end = at(5016 + HOLD.as_millis() as u64 + 1);
        assert_eq!(live_wlr(&tracks, &[], end).count(), 0, "a lone fill holds");
        arrive(&mut tracks, 'a', at(5040));
        arrive(&mut tracks, 'a', at(5056));
        let t = 5056 + HOLD.as_millis() as u64;
        assert_eq!(live_wlr(&tracks, &[], at(t)).count(), 1, "a run again");
        assert_eq!(live_wlr(&tracks, &[], at(t + 1)).count(), 0, "hold over");
    }

    #[test]
    fn strips_are_three_px_wide_at_scale_1_and_six_at_scale_2() {
        let p = |x, y, w, h| Rectangle::<i32, Physical>::new((x, y).into(), (w, h).into());
        let geo = rect(1920, 0, 1280, 1024);
        let s = strips(geo, geo, 1.0).unwrap();
        assert_eq!(
            s,
            [p(0, 0, 1280, 3), p(0, 1021, 1280, 3), p(0, 3, 3, 1018), p(1277, 3, 3, 1018)]
        );
        let s = strips(rect(97, 47, 206, 106), rect(0, 0, 960, 540), 2.0).unwrap();
        assert_eq!(
            s,
            [p(194, 94, 412, 6), p(194, 300, 412, 6), p(194, 100, 6, 200), p(600, 100, 6, 200)]
        );
    }

    #[test]
    fn gl_a_windows_border_shows_whole_on_its_screen_and_lies_below_what_covers_it() {
        use smithay::backend::renderer::element::Element as _;
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 640, 480);
        h.output("TEST-2", 640, 480);
        let output = h.state.scene.outputs()[0].clone();
        let mut c = h.connect();
        let t = h.map_toplevel(&mut c, "test.app", 200, 100).id;
        let mut viewer = h.connect_app_capture((640, 480), "test.viewer");
        let _cast = viewer.window_session(&mut h);
        h.state.set_maximized(t, true);
        let cover = h.map_toplevel(&mut c, "test.cover", 200, 100).id;
        let u = h.state.usable_area(Some(&output));
        assert!(u.height < 480, "a taskbar");
        let whole = Edge { rect: rect(u.x, u.y, u.width, u.height), window: Some(t) };
        assert_eq!(current_edges(&h.state), [whole]);
        let (top, marks) = elements(&mut h.state, &output);
        assert!(top.is_empty());
        let strip = marks[0].strips[0].id().clone();
        let mut renderer = reprisefx::headless::renderer();
        let s = &mut h.state;
        let parts = crate::render::Parts {
            scene: &s.scene,
            cursor: &s.cursor,
            cursors: &mut s.cursors,
            pointer: Default::default(),
            scanout: false,
            marks: &marks,
        };
        let shown =
            crate::render::output_elements(&mut renderer, parts, &output, (0, 0).into(), false);
        let of = |w| Id::from_wayland_resource(s.scene.surface(s.win(w).unwrap().surface).unwrap());
        let at = |id: Id| shown.iter().position(|e| *e.id() == id).unwrap();
        assert!(at(of(cover)) < at(strip.clone()) && at(strip) < at(of(t)));
    }

    #[test]
    fn balloons_wait_for_an_apps_share_and_not_for_the_remote_desktop_server() {
        let size = (1024, 768);
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", size.0, size.1);
        let up = |h: &crate::harness::Harness| crate::notifyview::balloon_up(&h.state);
        let note = |id| {
            let mut n = crate::tray::Notification::new(id, format!("n{id}"), "x".into());
            n.app = "Mail".into();
            n
        };
        let mut rdp = h.connect_remote_capture(size);
        let mut remote = rdp.ext_session(&mut h);
        rdp.ext_frame(&mut h, &mut remote);
        rdp.ext_frame(&mut h, &mut remote);
        assert!(h.state.privacy.sharing_shown(), "the dot shows");
        crate::notifyview::show(&mut h.state, note(1));
        assert!(up(&h), "the remote desktop server's capture holds nothing");
        let mut app = h.connect_app_capture(size, "org.example.Call");
        let mut call = app.ext_session(&mut h);
        app.ext_frame(&mut h, &mut call);
        app.ext_frame(&mut h, &mut call);
        assert!(!up(&h), "a share joining it takes the balloon down");
        app.ext_end(&mut h, call);
        assert!(!up(&h), "held a moment longer");
        h.until("the balloon comes back", crate::notifyview::balloon_up);
        rdp.ext_end(&mut h, remote);
        assert!(up(&h), "the remote client leaving takes nothing down");
    }

    #[test]
    fn a_remote_desktop_capture_is_shared_without_a_border_and_another_capture_has_one() {
        let size = (64, 48);
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", size.0, size.1);
        let screen = [Edge { rect: rect(0, 0, size.0, size.1), window: None }];
        let mut rdp = h.connect_remote_capture(size);
        let mut s = rdp.ext_session(&mut h);
        rdp.ext_frame(&mut h, &mut s);
        rdp.ext_frame(&mut h, &mut s);
        assert!(h.state.privacy.sharing_shown(), "the Sharing icon shows");
        assert!(current_edges(&h.state).is_empty());
        h.state.config.remote_desktop.capture_border = true;
        assert_eq!(current_edges(&h.state), screen, "bordered when set");
        h.state.config.remote_desktop.capture_border = false;
        let mut other = h.connect_capture(size);
        let mut t = other.ext_session(&mut h);
        other.ext_frame(&mut h, &mut t);
        other.ext_frame(&mut h, &mut t);
        assert_eq!(current_edges(&h.state), screen);
    }

    #[test]
    fn an_area_recording_outlines_its_area_and_not_the_recorded_output() {
        use crate::screenrecord::{Part, Recording, Target};
        let size = (64, 48);
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", size.0, size.1);
        let output = h.state.scene.outputs()[0].clone();
        let mut rec = h.connect_recorder_capture(size);
        let mut s = rec.ext_session(&mut h);
        rec.ext_frame(&mut h, &mut s);
        rec.ext_frame(&mut h, &mut s);
        assert_eq!(current_edges(&h.state), [], "no picture is in the file");
        let screen = Edge { rect: rect(0, 0, size.0, size.1), window: None };
        let records = |part| Some(Recording::running(Target { output: output.clone(), part }));
        h.state.recording = records(Part::Screen);
        assert_eq!(current_edges(&h.state), [screen], "a whole-screen recording");
        h.state.recording = records(Part::Area(crate::raster::Rect::new(8, 4, 20, 10)));
        let area = Edge { rect: rect(5, 1, 26, 16), window: None };
        assert_eq!(current_edges(&h.state), [area]);
        let mut other = h.connect_capture(size);
        let mut t = other.ext_session(&mut h);
        other.ext_frame(&mut h, &mut t);
        other.ext_frame(&mut h, &mut t);
        assert_eq!(
            current_edges(&h.state),
            [screen, area],
            "another app's capture of the screen keeps its border"
        );
    }

    #[test]
    fn a_border_off_this_output_draws_nothing_here() {
        assert!(strips(rect(2000, 10, 100, 100), rect(0, 0, 1920, 1080), 1.0).is_none());
    }
}
