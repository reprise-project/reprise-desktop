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

use crate::{compositor::State, window::WindowId};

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
    ids: Vec<Id>,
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

/// The border goes just inside or just outside the rect's edge. Global logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Edge {
    rect: Rectangle<i32, Logical>,
    outside: bool,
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

/// Deduplicated; `window` is the frame of one that shows. A whole output's border goes inside its edge, a window's and an area's outside.
fn edges<O, W: Copy>(
    targets: &[Captured<O, W>],
    output_rect: impl Fn(&O) -> Rectangle<i32, Logical>,
    window: impl Fn(W) -> Option<Rectangle<i32, Logical>>,
) -> Vec<Edge> {
    let mut out: Vec<Edge> = Vec::new();
    for t in targets {
        let edge = match t {
            Captured::Output(o) => Some(Edge { rect: output_rect(o), outside: false }),
            Captured::Window(w) => window(*w).map(|rect| Edge { rect, outside: true }),
            Captured::Region(o, r) => {
                let geo = output_rect(o);
                (Rectangle::new(geo.loc + r.loc, r.size).intersection(geo))
                    .map(|rect| Edge { rect, outside: true })
            }
        };
        if let Some(e) = edge
            && !out.contains(&e)
        {
            out.push(e);
        }
    }
    out
}

/// Top, bottom, left, right, in output-local physical pixels. A border outside its rect stays
/// inside `bounds`, so a maximized window's shows.
fn strips(
    edge: Edge,
    bounds: Rectangle<i32, Logical>,
    output: Rectangle<i32, Logical>,
    scale: f64,
) -> Option<[Rectangle<i32, Physical>; 4]> {
    let outer = if edge.outside {
        let mut r = edge.rect;
        r.loc -= (WIDTH, WIDTH).into();
        r.size += (2 * WIDTH, 2 * WIDTH).into();
        r.intersection(bounds)?
    } else {
        edge.rect
    };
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
    shared(state, true, None)
}

/// [`ongoing`], the remote desktop server's captures only `with_remote`, the screen recorder's of
/// output `recorded` none.
fn shared(
    state: &State,
    with_remote: bool,
    recorded: Option<&Output>,
) -> Vec<Captured<Output, WindowId>> {
    let mut targets = state.captures.targets(with_remote, recorded);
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
    // An area recording outlines its area, not the output the recorder captures.
    let area = crate::screenrecord::border_target(state);
    let recorded = match &area {
        Some(Captured::Region(o, _)) => Some(o),
        _ => None,
    };
    let mut targets = shared(state, state.config.remote_desktop.capture_border, recorded);
    targets.extend(area);
    if targets.is_empty() {
        return Vec::new();
    }
    edges(&targets, reprisescene::output_rect, |w| {
        let win = state.win(w).filter(|win| win.mapped)?;
        let shows = !state.window_locked(w)
            && !state.minimized_along_chain(w)
            && state.on_current_desktop(w);
        let f = win.frame_rect();
        shows.then(|| Rectangle::new((f.x, f.y).into(), (f.width, f.height).into()))
    })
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
    let live = !shared(state, false, None).is_empty();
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

/// For the screen only; none on a locked output.
pub fn elements(state: &mut State, output: &Output) -> Vec<SolidColorRenderElement> {
    if state.locked_on(output) {
        return Vec::new();
    }
    let edges = current_edges(state);
    if edges.is_empty() {
        return Vec::new();
    }
    let geo = reprisescene::output_rect(output);
    let bounds =
        state.scene.outputs().iter().map(reprisescene::output_rect).fold(geo, |a, b| a.merge(b));
    let scale = output.current_scale().fractional_scale();
    let rects: Vec<Rectangle<i32, Physical>> = edges
        .iter()
        .filter_map(|e| strips(*e, bounds, geo, scale))
        .flatten()
        .filter(|r| !r.is_empty())
        .collect();
    let ids = &mut state.capture_border.ids;
    if ids.len() < rects.len() {
        ids.resize_with(rects.len(), Id::new);
    }
    let [r, g, b] = COLOUR.map(|c| f32::from(c) / 255.0);
    rects
        .into_iter()
        .zip(ids.iter())
        .map(|(rect, id)| {
            SolidColorRenderElement::new(
                id.clone(),
                rect,
                CommitCounter::default(),
                [r, g, b, 1.0],
                Kind::Unspecified,
            )
        })
        .collect()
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
        let rows: [(&str, &[Target], Edge); 4] = [
            (
                "an output, inside its edge",
                &[Target::Output(1)],
                Edge { rect: rect(1920, 0, 1280, 1024), outside: false },
            ),
            (
                "an output captured twice",
                &[Target::Output(0), Target::Output(0)],
                Edge { rect: rect(0, 0, 1920, 1080), outside: false },
            ),
            (
                "a window, outside its frame",
                &[Target::Window(7)],
                Edge { rect: frame, outside: true },
            ),
            (
                "a region, outside it in global pixels",
                &[region],
                Edge { rect: rect(1930, 20, 300, 200), outside: true },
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
        let f = h.state.win(t).unwrap().frame_rect();
        let border = Edge { rect: rect(f.x, f.y, f.width, f.height), outside: true };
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
    fn strips_at_scale_1_inside_an_output() {
        let geo = rect(1920, 0, 1280, 1024);
        let edge = Edge { rect: geo, outside: false };
        let s = strips(edge, rect(0, 0, 3200, 1080), geo, 1.0).unwrap();
        let p = |x, y, w, h| Rectangle::<i32, Physical>::new((x, y).into(), (w, h).into());
        assert_eq!(
            s,
            [p(0, 0, 1280, 3), p(0, 1021, 1280, 3), p(0, 3, 3, 1018), p(1277, 3, 3, 1018),]
        );
    }

    #[test]
    fn strips_at_scale_2_are_six_pixels_outside_the_window() {
        let geo = rect(0, 0, 960, 540);
        let edge = Edge { rect: rect(100, 50, 200, 100), outside: true };
        let s = strips(edge, geo, geo, 2.0).unwrap();
        let p = |x, y, w, h| Rectangle::<i32, Physical>::new((x, y).into(), (w, h).into());
        assert_eq!(
            s,
            [p(194, 94, 412, 6), p(194, 300, 412, 6), p(194, 100, 6, 200), p(600, 100, 6, 200),]
        );
    }

    #[test]
    fn a_maximized_window_keeps_its_border_on_screen() {
        let geo = rect(0, 0, 1920, 1080);
        let edge = Edge { rect: rect(0, 0, 1920, 1050), outside: true };
        let s = strips(edge, geo, geo, 1.0).unwrap();
        assert_eq!(s[0].loc, (0, 0).into());
        assert_eq!(s[1].loc.y, 1050, "below the frame, above the taskbar");
        assert_eq!(s[3].loc.x, 1917);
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
        let screen = [Edge { rect: rect(0, 0, size.0, size.1), outside: false }];
        let mut rdp = h.connect_remote_capture(size);
        let mut s = rdp.ext_session(&mut h);
        rdp.ext_frame(&mut h, &mut s);
        rdp.ext_frame(&mut h, &mut s);
        assert!(h.state.privacy.sharing_shown(), "the Sharing icon shows");
        assert!(current_edges(&h.state).is_empty(), "no border");
        h.state.config.remote_desktop.capture_border = true;
        assert_eq!(current_edges(&h.state), screen, "bordered when set");
        h.state.config.remote_desktop.capture_border = false;
        let mut other = h.connect_capture(size);
        let mut t = other.ext_session(&mut h);
        other.ext_frame(&mut h, &mut t);
        other.ext_frame(&mut h, &mut t);
        assert_eq!(current_edges(&h.state), screen, "another capture is bordered");
    }

    #[test]
    fn an_area_recording_outlines_its_area_and_not_the_recorded_output() {
        let size = (64, 48);
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", size.0, size.1);
        let output = h.state.scene.outputs()[0].clone();
        let mut rec = h.connect_recorder_capture(size);
        let mut s = rec.ext_session(&mut h);
        rec.ext_frame(&mut h, &mut s);
        rec.ext_frame(&mut h, &mut s);
        let screen = Edge { rect: rect(0, 0, size.0, size.1), outside: false };
        assert_eq!(current_edges(&h.state), [screen], "a whole-screen recording");
        h.state.recording =
            Some(crate::screenrecord::Recording::running(crate::screenrecord::Target {
                output,
                area: Some(crate::raster::Rect::new(8, 4, 20, 10)),
            }));
        let area = Edge { rect: rect(8, 4, 20, 10), outside: true };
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
        let edge = Edge { rect: rect(2000, 10, 100, 100), outside: true };
        let here = rect(0, 0, 1920, 1080);
        assert!(strips(edge, rect(0, 0, 3200, 1080), here, 1.0).is_none());
    }
}
