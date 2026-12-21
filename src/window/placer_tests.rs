//! The placing pass driven as Settings drives it: through a config reload.

use crate::harness::{Harness, LEFT, TestClient, Toplevel};
use crate::raster::Rect;
use crate::window::WindowId;
use smithay::output::Output;

const GLASS: &str = "[appearance]\ninterface = \"glass\"\n";
/// A setting that changes no window's room.
const WALLPAPER: &str = "[wallpaper]\nposition = \"center\"\n";

/// Glass on V-1 (1920x1080) and V-2 (1440x900) right of it.
fn glass_two() -> (Harness, TestClient) {
    let mut h = Harness::with_config(crate::config::Config::parse(GLASS).unwrap());
    h.head("V-1", 1920, 1080);
    h.head("V-2", 1440, 900);
    let c = h.connect();
    (h, c)
}

/// Reload Glass with `extra`, then let a scale warm finish and the clients answer.
fn reload(h: &mut Harness, c: &mut TestClient, extra: &str) {
    let cfg = crate::config::Config::parse(&format!("{GLASS}{extra}")).unwrap();
    crate::configwatch::reload(&mut h.state, cfg);
    h.until("the scale warm ends", |s| s.scale_warm.is_none());
    h.roundtrip(c);
    h.roundtrip(c);
    assert_settled(h, c);
}

/// A pass over the layout the last one left changes nothing: no window's frame, way, restore
/// ways, ask or configure.
fn assert_settled(h: &mut Harness, c: &mut TestClient) {
    let seen = |h: &Harness, c: &TestClient| {
        let windows: Vec<_> = (h.state.windows.iter())
            .map(|w| {
                let pending = (w.xdg()).and_then(|t| t.with_pending_state(|s| s.size));
                (
                    w.frame_rect(),
                    w.way.clone(),
                    w.restore_ways.clone(),
                    w.last_ask,
                    pending.map(|s| (s.w, s.h)),
                )
            })
            .collect();
        let heard: Vec<usize> = c.side.shells.iter().map(|s| s.configures).collect();
        (windows, heard)
    };
    let was = seen(h, c);
    // The pass runs with the pointer on another screen: a lodged window stays where it went.
    let p = h.state.pointer_location();
    let (px, py) = (p.x.floor() as i32, p.y.floor() as i32);
    let boxes: Vec<Rect> = (h.state.scene.outputs().iter())
        .map(|o| h.state.layout_box(Some(o)))
        .collect();
    if let Some(b) = boxes.iter().find(|b| !b.contains(px, py)) {
        h.pointer_to(f64::from(b.x + b.width / 2), f64::from(b.y + b.height / 2));
    }
    h.state.refit_maximized();
    h.roundtrip(c);
    h.pointer_to(p.x, p.y);
    assert_eq!(
        seen(h, c),
        was,
        "a second pass over the same layout changes nothing"
    );
}

/// `o` unplugged and the pass that follows run, then settled.
fn unplug(h: &mut Harness, c: &mut TestClient, o: &smithay::output::Output) {
    h.state.scene.remove_output(o);
    h.state.output_removed(o);
    h.roundtrip(c);
    assert_settled(h, c);
}

/// A `size` monitor named `name` plugged in at `at` (next to the others for None), and the pass
/// that follows run, then settled.
fn plug(
    h: &mut Harness,
    c: &mut TestClient,
    name: &str,
    (w, hh): (i32, i32),
    at: Option<(i32, i32)>,
) {
    h.add_output(name, w, hh, at);
    h.dispatch();
    h.state.refit_maximized();
    h.roundtrip(c);
    assert_settled(h, c);
}

fn v2_scale(scale: &str) -> String {
    format!("[[outputs]]\nname = \"V-2\"\nscale = {scale}\n")
}

fn text(size: u32) -> String {
    format!("[accessibility]\ntext_size = {size}\n")
}

fn output(h: &Harness, name: &str) -> smithay::output::Output {
    (h.state.scene.outputs().iter())
        .find(|o| o.name() == name)
        .cloned()
        .unwrap()
}

fn frame(h: &Harness, t: impl Into<WindowId>) -> Rect {
    h.state.win(t.into()).unwrap().frame_rect()
}

/// Where `t`'s caption buttons are: its title bar's right end.
fn buttons(h: &Harness, t: impl Into<WindowId>) -> (i32, i32) {
    let r = frame(h, t);
    let m = &h.state.config.theme.metrics;
    (
        r.right() - m.frame_width - m.caption_height / 2,
        r.y + m.frame_width + m.caption_height / 2,
    )
}

/// A `w`x`h` window framed at `at`.
fn open(h: &mut Harness, c: &mut TestClient, w: i32, hh: i32, at: (i32, i32)) -> Toplevel {
    let t = h.map_toplevel(c, "test.app", w, hh);
    h.roundtrip(c);
    h.state.move_to(t.id, at.0, at.1);
    h.roundtrip(c);
    t
}

/// Eight 576x340 windows cascaded on V-2, the last ones past where its 200% box ends.
fn cascade(h: &mut Harness, c: &mut TestClient) -> Vec<Toplevel> {
    (0..8)
        .map(|k| open(h, c, 576, 340, (1920 + 40 + 90 * k, 40 + 50 * k)))
        .collect()
}

fn assert_apart(h: &Harness, ts: &[Toplevel]) {
    let step = h.state.config.theme.metrics.cascade_step;
    for (i, a) in ts.iter().enumerate() {
        for b in &ts[i + 1..] {
            let (pa, pb) = (buttons(h, *a), buttons(h, *b));
            assert!(
                (pa.0 - pb.0).abs() >= step || (pa.1 - pb.1).abs() >= step,
                "caption buttons at {pa:?} and {pb:?} are a cascade step apart"
            );
        }
    }
}

#[test]
fn a_larger_scale_on_the_other_screen_keeps_its_windows_on_it_apart_and_gives_them_back() {
    let (mut h, mut c) = glass_two();
    let ts = cascade(&mut h, &mut c);
    let before: Vec<Rect> = ts.iter().map(|&t| frame(&h, t)).collect();
    h.pointer_to(500.0, 500.0);
    reload(&mut h, &mut c, &v2_scale("2"));
    let v2 = output(&h, "V-2");
    let (b, area) = (
        h.state.layout_box(Some(&v2)),
        h.state.usable_area(Some(&v2)),
    );
    assert_eq!((b.width, b.height), (720, 450));
    for &t in &ts {
        let r = frame(&h, t);
        assert!(
            r.x >= area.x
                && r.y >= area.y
                && r.right() <= area.right()
                && r.bottom() <= area.bottom(),
            "{r:?} lies inside V-2's work area {area:?}"
        );
    }
    assert_apart(&h, &ts);
    reload(&mut h, &mut c, "");
    let after: Vec<Rect> = ts.iter().map(|&t| frame(&h, t)).collect();
    assert_eq!(
        after, before,
        "back at 100% every window has its place and size"
    );
}

#[test]
fn a_text_size_step_after_a_scale_step_keeps_every_caption_on_the_narrow_screen() {
    let (mut h, mut c) = glass_two();
    let ts = cascade(&mut h, &mut c);
    reload(&mut h, &mut c, &v2_scale("2"));
    reload(&mut h, &mut c, &format!("{}{}", v2_scale("2"), text(150)));
    for &t in &ts {
        let (w, hh) = c.side.shells[t.shell].size;
        h.resize_self(&mut c, t, w * 3 / 2, hh * 3 / 2);
    }
    let area = h.state.usable_area(Some(&output(&h, "V-2")));
    for &t in &ts {
        let (x, y) = buttons(&h, t);
        assert!(
            area.contains(x, y),
            "the caption buttons at ({x}, {y}) lie in V-2's work area {area:?}"
        );
    }
    assert_settled(&mut h, &mut c);
}

#[test]
fn a_window_whose_centre_lands_in_the_taskbar_band_moves_inside_the_smaller_work_area() {
    let (mut h, mut c) = glass_two();
    let t = open(&mut h, &mut c, 576, 300, (2000, 263));
    reload(&mut h, &mut c, &v2_scale("2"));
    let area = h.state.usable_area(Some(&output(&h, "V-2")));
    let r = frame(&h, t);
    assert!(
        r.bottom() <= area.bottom() && r.y >= area.y,
        "{r:?} moved inside V-2's work area {area:?}"
    );
}

#[test]
fn a_window_cut_and_moved_at_200_percent_comes_back_after_a_text_size_round_trip() {
    let (mut h, mut c) = glass_two();
    let t = open(&mut h, &mut c, 900, 600, (2300, 200));
    let before = frame(&h, t);
    reload(&mut h, &mut c, &v2_scale("2"));
    let cut = c.side.shells[t.shell].size;
    assert!(cut.0 < 900, "the window is cut to V-2's room: {cut:?}");
    reload(&mut h, &mut c, &format!("{}{}", v2_scale("2"), text(150)));
    h.resize_self(&mut c, t, cut.0 * 3 / 2, cut.1 * 3 / 2);
    let v2 = h.state.layout_box(Some(&output(&h, "V-2")));
    let (x, y) = buttons(&h, t);
    assert!(
        v2.contains(x, y),
        "the grown window's buttons stay on V-2 {v2:?}"
    );
    reload(&mut h, &mut c, &v2_scale("2"));
    h.resize_self(&mut c, t, cut.0, cut.1);
    reload(&mut h, &mut c, "");
    assert_eq!(
        frame(&h, t),
        before,
        "back at 100% and text 100%: place and size"
    );
}

#[test]
fn programs_that_grow_with_the_text_size_come_back_exactly_after_a_text_size_round_trip() {
    let (mut h, mut c) = glass_two();
    h.pointer_to(500.0, 500.0);
    let ts: Vec<Toplevel> = (0..3)
        .map(|k| open(&mut h, &mut c, 600, 380, (1960 + 25 * k, 30 + 25 * k)))
        .collect();
    let frames = |h: &Harness| ts.iter().map(|&t| frame(h, t)).collect::<Vec<_>>();
    let before = frames(&h);
    reload(&mut h, &mut c, &v2_scale("1.5"));
    reload(&mut h, &mut c, &format!("{}{}", v2_scale("1.5"), text(150)));
    for &t in &ts {
        h.resize_self(&mut c, t, 900, 570);
    }
    assert_settled(&mut h, &mut c);
    assert_apart(&h, &ts);
    reload(&mut h, &mut c, &v2_scale("1.5"));
    // A program asked for no size shrinks with the text; one asked for a size keeps it.
    for &t in &ts {
        if c.side.shells[t.shell].size == (900, 570) {
            h.resize_self(&mut c, t, 600, 380);
        }
    }
    assert_settled(&mut h, &mut c);
    reload(&mut h, &mut c, "");
    assert_eq!(frames(&h), before, "back at 100%: every place and size");
}

#[test]
fn a_window_hanging_into_the_band_that_grows_its_centre_off_the_screen_stays_on_it() {
    let (mut h, mut c) = glass_two();
    let t = open(&mut h, &mut c, 576, 340, (2056, 100));
    reload(&mut h, &mut c, &v2_scale("2"));
    h.resize_self(&mut c, t, 860, 520);
    let v2 = h.state.layout_box(Some(&output(&h, "V-2")));
    let (x, y) = buttons(&h, t);
    assert!(
        v2.contains(x, y),
        "the caption buttons ({x}, {y}) stay on V-2 {v2:?}"
    );
    assert_settled(&mut h, &mut c);
}

#[test]
fn a_window_resizing_at_the_change_is_placed_once_its_size_lands() {
    resizing_at_the_change_is_placed_once_its_size_lands(false);
}

#[test]
fn an_x11_window_resizing_at_the_change_is_placed_once_its_size_lands() {
    resizing_at_the_change_is_placed_once_its_size_lands(true);
}

/// An xdg toplevel, or an X11 window for `x11`, asked for a new size as V-2's scale changes.
fn resizing_at_the_change_is_placed_once_its_size_lands(x11: bool) {
    let (mut h, mut c) = glass_two();
    let (t, client) = if x11 {
        let Some(x) = h.connect_x11() else {
            return;
        };
        let t = h.map_x11(&x, "test.app", 400, 300);
        h.state.move_to(t, 2600, 300);
        h.x11_settle(t);
        (t, Some(x))
    } else {
        (open(&mut h, &mut c, 400, 300, (2600, 300)).id, None)
    };
    h.state.request_size(t, 560, 360);
    assert!(h.state.win(t).unwrap().size_pending());
    let cfg = crate::config::Config::parse(&format!("{GLASS}{}", v2_scale("2"))).unwrap();
    crate::configwatch::reload(&mut h.state, cfg);
    h.until("the scale warm ends", |s| s.scale_warm.is_none());
    h.roundtrip(&mut c);
    h.roundtrip(&mut c);
    if client.is_some() {
        h.x11_settle(t);
    }
    assert_settled(&mut h, &mut c);
    let area = h.state.usable_area(Some(&output(&h, "V-2")));
    let (x, y) = buttons(&h, t);
    assert!(
        area.contains(x, y),
        "the buttons ({x}, {y}) lie in V-2's work area {area:?}"
    );
}

#[test]
fn a_client_with_a_minimum_above_the_room_keeps_its_buttons_on_and_regrows() {
    let (mut h, mut c) = glass_two();
    let t = h.open_toplevel(&mut c, "test.app", |t| t.set_min_size(800, 500));
    h.roundtrip(&mut c);
    h.resize_self(&mut c, t, 1000, 600);
    h.state.move_to(t.id, 2100, 150);
    h.roundtrip(&mut c);
    let before = frame(&h, t);
    reload(&mut h, &mut c, &v2_scale("2"));
    let v2 = output(&h, "V-2");
    let (b, area) = (
        h.state.layout_box(Some(&v2)),
        h.state.usable_area(Some(&v2)),
    );
    let r = frame(&h, t);
    assert_eq!(
        (r.right(), r.y),
        (area.right(), area.y),
        "its right and top edges meet the room's"
    );
    let (x, y) = buttons(&h, t);
    assert!(b.contains(x, y), "its buttons ({x}, {y}) are on V-2 {b:?}");
    reload(&mut h, &mut c, &v2_scale("1.5"));
    reload(&mut h, &mut c, "");
    assert_eq!(frame(&h, t), before, "back at 100%: place and size");
}

#[test]
fn a_client_that_takes_more_than_it_is_asked_hears_the_ask_once() {
    let (mut h, mut c) = glass_two();
    let t = open(&mut h, &mut c, 1000, 600, (2100, 150));
    c.side.shells[t.shell].floor = (1000, 600);
    reload(&mut h, &mut c, &v2_scale("2"));
    let asked = c.side.shells[t.shell].asked();
    assert!(asked.0 < 1000, "the pass asked for a cut: {asked:?}");
    let heard = c.side.shells[t.shell].configures;
    for _ in 0..3 {
        h.state.refit_maximized();
        h.roundtrip(&mut c);
    }
    assert_eq!(c.side.shells[t.shell].configures, heard, "no ask repeats");
    let area = h.state.usable_area(Some(&output(&h, "V-2")));
    let (x, y) = buttons(&h, t);
    assert!(
        area.contains(x, y),
        "its buttons ({x}, {y}) lie in the work area {area:?}"
    );
    assert_settled(&mut h, &mut c);
}

#[test]
fn windows_wider_than_their_room_that_draw_their_minimum_settle_in_one_pass() {
    let mut h = Harness::new();
    let a = h.output("A-1", 1920, 1080);
    let b = h.output("B-1", 1920, 1080);
    let mut c = h.connect();
    let ts = [(1930, 100), (1930, 200)].map(|(x, y)| {
        let t = h.open_toplevel(&mut c, "test.app", |t| t.set_min_size(1940, 600));
        h.roundtrip(&mut c);
        h.resize_self(&mut c, t, 1940, 600);
        h.state.move_to(t.id, x, y);
        h.roundtrip(&mut c);
        // Wider than A-1's room at their minimum, they draw at it whatever they are asked.
        c.side.shells[t.shell].floor = (1940, 600);
        t
    });
    h.pointer_to(500.0, 500.0);
    unplug(&mut h, &mut c, &b);
    let area = h.state.usable_area(Some(&a));
    let held = |h: &Harness| ts.iter().all(|&t| frame(h, t).right() == area.right());
    assert!(held(&h), "their right edges meet A-1's work area's");
    assert_apart(&h, &ts);
    plug(&mut h, &mut c, "Z-1", (1920, 1080), Some((-1920, 0)));
    assert_eq!(h.state.usable_area(Some(&a)), area, "A-1's work area stays");
    assert!(held(&h), "no window hangs further onto Z-1");
    assert_apart(&h, &ts);
}

#[test]
fn windows_of_an_unplugged_screen_stay_where_the_pointer_was_when_it_went() {
    let mut h = Harness::new();
    let a = h.output("A-1", 1920, 1080);
    h.output("B-1", 1920, 1080);
    let c3 = h.output("C-1", 1920, 1080);
    let mut c = h.connect();
    let t = open(&mut h, &mut c, 400, 300, (4200, 300));
    h.pointer_to(500.0, 500.0);
    unplug(&mut h, &mut c, &c3);
    let on_a = frame(&h, t);
    let b = h.state.layout_box(Some(&a));
    assert!(
        b.contains(on_a.x + on_a.width / 2, on_a.y + on_a.height / 2),
        "lodged on A-1"
    );
    h.pointer_to(2500.0, 500.0);
    crate::configwatch::reload(
        &mut h.state,
        crate::config::Config::parse(&text(150)).unwrap(),
    );
    h.roundtrip(&mut c);
    assert_settled(&mut h, &mut c);
    let r = frame(&h, t);
    assert!(
        b.contains(r.x + r.width / 2, r.y + r.height / 2),
        "{r:?} stays on A-1"
    );
}

#[test]
fn a_maximized_window_restores_inside_its_screen_after_the_screen_left_of_it_scales() {
    let (mut h, mut c) = glass_two();
    let t = open(&mut h, &mut c, 400, 300, (2100, 200));
    h.state.set_maximized(t.id, true);
    h.roundtrip(&mut c);
    reload(&mut h, &mut c, "[[outputs]]\nname = \"V-1\"\nscale = 2\n");
    h.state.set_maximized(t.id, false);
    h.roundtrip(&mut c);
    let v2 = h.state.layout_box(Some(&output(&h, "V-2")));
    assert_eq!(v2.x, 960, "V-2 moved left with V-1's scale");
    let r = frame(&h, t);
    assert_eq!(
        (r.x, r.y),
        (2100 - 960, 200),
        "restored where it was on V-2"
    );
    assert_settled(&mut h, &mut c);
}

#[test]
fn a_maximized_window_at_its_largest_size_restores_with_its_buttons_on_a_screen_after_theirs_left()
{
    let (mut h, mut c) = glass_two();
    let t = h.open_toplevel(&mut c, "test.app", |t| t.set_max_size(600, 400));
    h.roundtrip(&mut c);
    h.resize_self(&mut c, t, 600, 400);
    h.state.move_to(t.id, 1920 - 400, 200);
    h.roundtrip(&mut c);
    let was = frame(&h, t);
    assert!(buttons(&h, t).0 > 1920, "its buttons hang on V-2");
    h.state.set_maximized(t.id, true);
    h.roundtrip(&mut c);
    // Its largest size stays, as a client that keeps to its maximum answers.
    h.resize_self(&mut c, t, 600, 400);
    h.pointer_to(500.0, 500.0);
    let v2 = output(&h, "V-2");
    unplug(&mut h, &mut c, &v2);
    h.state.set_maximized(t.id, false);
    h.roundtrip(&mut c);
    let v1 = h.state.layout_box(Some(&output(&h, "V-1")));
    let (x, y) = buttons(&h, t);
    assert!(
        v1.contains(x, y),
        "its buttons ({x}, {y}) are on V-1 {v1:?}"
    );
    assert_eq!(frame(&h, t).y, was.y, "restored at its own height");
    assert_settled(&mut h, &mut c);
    replug_v2(&mut h, &mut c);
    assert_eq!(frame(&h, t), was, "back at its place once V-2 returns");
    assert_eq!(h.state.win(t.id).unwrap().way, None, "its way goes");
    assert_settled(&mut h, &mut c);
}

/// V-2 plugged in again right of V-1, after a test took it out.
fn replug_v2(h: &mut Harness, c: &mut TestClient) {
    plug(h, c, "V-2", (1440, 900), None);
    assert_eq!(
        h.state.layout_box(Some(&output(h, "V-2"))),
        Rect::new(1920, 0, 1440, 900)
    );
}

#[test]
fn a_window_pulled_in_for_its_buttons_goes_back_to_its_place_when_their_screen_returns() {
    let (mut h, mut c) = glass_two();
    let t = open(&mut h, &mut c, 600, 400, (1920 - 400, 200));
    let was = frame(&h, t);
    assert!(buttons(&h, t).0 > 1920, "its buttons hang on V-2");
    h.pointer_to(500.0, 500.0);
    let v2 = output(&h, "V-2");
    unplug(&mut h, &mut c, &v2);
    let v1 = h.state.layout_box(Some(&output(&h, "V-1")));
    let (x, y) = buttons(&h, t);
    assert!(
        v1.contains(x, y),
        "its buttons ({x}, {y}) are on V-1 {v1:?}"
    );
    replug_v2(&mut h, &mut c);
    assert_eq!(frame(&h, t), was, "back at its place once V-2 returns");
    assert_eq!(h.state.win(t.id).unwrap().way, None, "its way goes");
    assert_settled(&mut h, &mut c);
}

/// V-2 left of V-1, V-1 a little lower.
const SWAPPED: &str = "[[outputs]]\nname = \"V-2\"\nposition = [0, 0]\n\
                       [[outputs]]\nname = \"V-1\"\nposition = [1440, 55]\n";

#[test]
fn a_window_straddling_the_seam_keeps_its_title_bar_on_a_screen_when_the_screens_swap_sides() {
    let (mut h, mut c) = glass_two();
    let t = open(&mut h, &mut c, 968, 860, (1920 - 483, 20));
    let user = frame(&h, t);
    assert!(centred_on(&h, t, "V-2"), "its centre is on V-2");
    reload(&mut h, &mut c, SWAPPED);
    let v2 = h.state.layout_box(Some(&output(&h, "V-2")));
    let r = frame(&h, t);
    let (x, y) = crate::window::way::title_end(r, buttons(&h, t));
    assert!(
        v2.contains(x, y),
        "its title bar's left end ({x}, {y}) is on V-2 {v2:?}"
    );
    assert_eq!(
        (r.x, r.y, r.width),
        (v2.x, user.y, user.width),
        "it moves whole onto V-2's left edge"
    );
    reload(&mut h, &mut c, "");
    assert_eq!(
        frame(&h, t),
        user,
        "back at its place once the screens swap back"
    );
}

/// V-1 above V-2, their left edges in line.
const V1_ABOVE: &str = "[[outputs]]\nname = \"V-1\"\nposition = [0, 0]\n\
                       [[outputs]]\nname = \"V-2\"\nposition = [0, 1080]\n";
/// [`V1_ABOVE`] with V-1 moved right, off the rows above V-2's left end.
const V1_ABOVE_APART: &str = "[[outputs]]\nname = \"V-1\"\nposition = [300, 0]\n\
                             [[outputs]]\nname = \"V-2\"\nposition = [0, 1080]\n";

#[test]
fn a_window_whose_title_bar_hangs_onto_the_screen_above_drops_only_its_top_overhang_when_it_moves()
{
    let (mut h, mut c) = glass_two();
    reload(&mut h, &mut c, V1_ABOVE);
    // 15 past V-2's left edge, its title bar on V-1 above.
    let t = open(&mut h, &mut c, 968, 860, (-15, 1050));
    let user = frame(&h, t);
    assert!(centred_on(&h, t, "V-2"), "its centre is on V-2");
    reload(&mut h, &mut c, V1_ABOVE_APART);
    let v2 = h.state.layout_box(Some(&output(&h, "V-2")));
    let r = frame(&h, t);
    let (x, y) = crate::window::way::title_end(r, buttons(&h, t));
    assert!(
        v2.contains(x, y),
        "its title bar's left end ({x}, {y}) is on V-2 {v2:?}"
    );
    assert_eq!(
        (r.x, r.y, r.width),
        (user.x, v2.y, user.width),
        "it keeps its left overhang and moves down onto V-2"
    );
}

#[test]
fn a_maximized_window_straddling_the_seam_restores_with_its_title_bar_on_a_screen_after_a_swap() {
    let (mut h, mut c) = glass_two();
    let t = open(&mut h, &mut c, 968, 860, (1920 - 483, 20));
    let user = frame(&h, t);
    h.state.set_maximized(t.id, true);
    h.roundtrip(&mut c);
    reload(&mut h, &mut c, SWAPPED);
    h.state.set_maximized(t.id, false);
    h.roundtrip(&mut c);
    let v2 = h.state.layout_box(Some(&output(&h, "V-2")));
    let r = frame(&h, t);
    let (x, y) = crate::window::way::title_end(r, buttons(&h, t));
    assert!(
        v2.contains(x, y),
        "its title bar's left end ({x}, {y}) is on V-2 {v2:?}"
    );
    assert_eq!(
        (r.x, r.y, r.width),
        (v2.x, user.y, user.width),
        "restored whole onto V-2's left edge"
    );
}

#[test]
fn a_window_whose_buttons_hang_on_a_short_screen_stays_on_its_spot_rather_than_step_them_off_it() {
    let mut h = Harness::with_config(crate::config::Config::parse(GLASS).unwrap());
    h.head("V-1", 1920, 1080);
    h.head("V-2", 1440, 100);
    let mut c = h.connect();
    let step = h.state.config.theme.metrics.cascade_step;
    let a = open(&mut h, &mut c, 600, 60, (1500, 0));
    let user = frame(&h, a);
    let (bx, by) = buttons(&h, a);
    assert!(bx > 1920, "its buttons hang on V-2");
    // A top panel holds it down to where one step more takes its buttons below V-2.
    let zone = 100 - by - step / 2;
    let b = open(&mut h, &mut c, 400, 20, (0, 0));
    let width = frame(&h, b).width;
    h.state.move_to(b.id, user.right() - width, zone);
    h.roundtrip(&mut c);
    assert_eq!(
        buttons(&h, b),
        (bx, by + zone),
        "the other window's buttons hold that spot"
    );
    h.pointer_to(500.0, 500.0);
    h.map_reserving_panel(&mut c, zone);
    h.roundtrip(&mut c);
    let r = frame(&h, a);
    assert_ne!((r.x, r.y), (user.x, user.y), "the panel displaced it");
    let v2 = h.state.layout_box(Some(&output(&h, "V-2")));
    let (x, y) = buttons(&h, a);
    assert!(
        v2.contains(x, y),
        "its buttons ({x}, {y}) stay on V-2 {v2:?}"
    );
    assert_settled(&mut h, &mut c);
}

#[test]
fn a_window_stepped_down_whose_buttons_a_shrinking_neighbour_leaves_is_spaced_again_at_once() {
    let (mut h, mut c) = glass_two();
    let step = h.state.config.theme.metrics.cascade_step;
    let a = open(&mut h, &mut c, 600, 60, (1500, 0));
    let user = frame(&h, a);
    let (bx, by) = buttons(&h, a);
    assert!(bx > 1920, "its buttons hang on V-2");
    // A top panel holds it down to where its buttons stay on V-2 at 150% (600 tall), and the
    // step spacing then takes does not.
    let zone = 600 - by - step / 2;
    let b = open(&mut h, &mut c, 400, 20, (0, 0));
    let width = frame(&h, b).width;
    h.state.move_to(b.id, user.right() - width, zone);
    h.roundtrip(&mut c);
    assert_eq!(
        buttons(&h, b),
        (bx, by + zone),
        "the other window's buttons hold that spot"
    );
    h.pointer_to(500.0, 500.0);
    h.map_reserving_panel(&mut c, zone);
    h.roundtrip(&mut c);
    assert_settled(&mut h, &mut c);
    assert_eq!(
        frame(&h, a),
        Rect::new(user.x, zone + step, user.width, user.height),
        "spacing stepped it down, clear of the other window's buttons"
    );
    reload(&mut h, &mut c, &v2_scale("1.5"));
    let v2 = h.state.layout_box(Some(&output(&h, "V-2")));
    assert_eq!(v2.height, 600);
    let (x, y) = buttons(&h, a);
    assert!(
        (h.state.scene.outputs().iter()).any(|o| h.state.layout_box(Some(o)).contains(x, y)),
        "its buttons ({x}, {y}) are on a screen"
    );
}

#[test]
fn a_tab_group_on_a_scaled_screen_stays_one_frame() {
    let (mut h, mut c) = glass_two();
    let a = open(&mut h, &mut c, 576, 340, (2700, 300));
    let b = open(&mut h, &mut c, 576, 340, (2000, 100));
    h.state.join_tabs(b.id, a.id, 1, false);
    h.roundtrip(&mut c);
    reload(&mut h, &mut c, &v2_scale("2"));
    let (ra, rb) = (frame(&h, a), frame(&h, b));
    assert_eq!((ra.x, ra.y), (rb.x, rb.y), "both tabs share one origin");
    let area = h.state.usable_area(Some(&output(&h, "V-2")));
    let (x, y) = buttons(&h, a);
    assert!(
        area.contains(x, y),
        "the group's buttons lie in the work area {area:?}"
    );
}

#[test]
fn a_tab_shown_after_a_scale_pressed_its_group_goes_back_with_the_group() {
    let (mut h, mut c) = glass_two();
    let a = open(&mut h, &mut c, 400, 300, (2520, 400));
    let b = open(&mut h, &mut c, 400, 300, (2000, 100));
    h.state.join_tabs(b.id, a.id, 1, false);
    h.roundtrip(&mut c);
    assert!(h.state.tabs.groups.is_hidden(a.id), "a is the hidden tab");
    let put = frame(&h, b);
    reload(&mut h, &mut c, &v2_scale("2"));
    let area = h.state.usable_area(Some(&output(&h, "V-2")));
    let pressed = frame(&h, b);
    assert!(
        pressed.right() <= area.right() && pressed.bottom() <= area.bottom(),
        "{pressed:?} pressed into V-2's work area {area:?}"
    );
    h.state.select_tab(a.id);
    h.roundtrip(&mut c);
    reload(&mut h, &mut c, "");
    assert_eq!(frame(&h, a), put, "back at 100% the group has its place");
}

#[test]
fn a_window_a_larger_scale_cut_is_kept_and_reopens_at_its_users_place_and_size() {
    let (mut h, mut c) = glass_two();
    h.pointer_to(500.0, 500.0);
    let t = open(&mut h, &mut c, 300, 200, (1920 + 200, 100));
    h.state.request_size(t.id, 1000, 600);
    h.roundtrip(&mut c);
    let user = frame(&h, t);
    reload(&mut h, &mut c, &v2_scale("2"));
    let cut = frame(&h, t);
    assert!(
        cut.width < user.width && cut.x != user.x,
        "cut and moved: {cut:?}"
    );
    let kept = |h: &Harness| {
        let k = h
            .state
            .wm
            .kept
            .get(&h.state.output_set(), "test.app")
            .unwrap();
        (k.x, k.y, k.width, k.height, k.client, k.picked, k.text_size)
    };
    let want = (200, 100, 1000, 600, true, false, 100);
    h.state.remember_open_windows();
    assert_eq!(kept(&h), want, "a session save keeps the user's frame");
    c.destroy(t);
    h.roundtrip(&mut c);
    assert_eq!(kept(&h), want, "closing keeps the user's frame");
    reload(&mut h, &mut c, "");
    let t = h.map_toplevel(&mut c, "test.app", 300, 200);
    let win = h.state.win(t.id).unwrap();
    let asked = win.xdg().and_then(|x| x.with_pending_state(|s| s.size));
    assert_eq!(
        (win.x, win.y, asked.map(|s| (s.w, s.h))),
        (user.x, user.y, Some((1000, 600))),
        "reopened at 100% where and as large as the user left it"
    );
}

#[test]
fn a_program_a_larger_scale_cut_still_picks_its_own_size_when_reopened() {
    let (mut h, mut c) = glass_two();
    let t = open(&mut h, &mut c, 1000, 600, (1920 + 200, 100));
    reload(&mut h, &mut c, &v2_scale("2"));
    assert!(frame(&h, t).width < 1000, "cut");
    c.destroy(t);
    h.roundtrip(&mut c);
    let k = h
        .state
        .wm
        .kept
        .get(&h.state.output_set(), "test.app")
        .unwrap();
    assert_eq!(
        (k.x, k.y, k.picked),
        (200, 100, true),
        "the user's place, the size left out"
    );
}

/// A 1000x600 window at (2100, 150) on V-2, the pointer on V-1.
fn large_on_v2(h: &mut Harness, c: &mut TestClient) -> Toplevel {
    h.pointer_to(500.0, 500.0);
    open(h, c, 1000, 600, (2100, 150))
}

#[test]
fn a_window_a_larger_text_size_cut_takes_the_users_size_back_when_the_text_size_returns() {
    let (mut h, mut c) = glass_two();
    let area = h.state.usable_area(Some(&output(&h, "V-1")));
    let t = open(&mut h, &mut c, 800, 400, (100, 100));
    let chrome = frame(&h, t).height - 400;
    h.state.request_size(t.id, 800, area.height - 15 - chrome);
    h.roundtrip(&mut c);
    h.state.move_to(t.id, area.x + 100, area.y + 10);
    h.roundtrip(&mut c);
    let before = frame(&h, t);
    reload(&mut h, &mut c, &text(150));
    let cut = c.side.shells[t.shell].size;
    assert!(
        cut.1 < area.height - 15 - chrome,
        "the larger text cut it: {cut:?}"
    );
    // A program grows with the larger text; back at 100% it takes the user's size again.
    h.resize_self(&mut c, t, cut.0 + 40, cut.1);
    reload(&mut h, &mut c, "");
    assert_eq!(frame(&h, t), before, "back at text 100%: place and size");
}

/// Where `t`'s title bar takes a press.
fn title(h: &Harness, t: Toplevel) -> (f64, f64) {
    let w = h.state.win(t.id).unwrap();
    let cap = w.geom.caption;
    let (x, y) = (w.x + cap.x + cap.width / 3, w.y + cap.y + cap.height / 2);
    (f64::from(x), f64::from(y))
}

#[test]
fn a_click_on_a_displaced_windows_title_keeps_its_way_back() {
    let (mut h, mut c) = glass_two();
    let t = large_on_v2(&mut h, &mut c);
    let before = frame(&h, t);
    reload(&mut h, &mut c, &v2_scale("2"));
    let displaced = frame(&h, t);
    assert_ne!(displaced, before, "displaced at 200%");
    let (x, y) = title(&h, t);
    h.click(x, y);
    h.roundtrip(&mut c);
    assert_eq!(frame(&h, t), displaced, "the click moved nothing");
    reload(&mut h, &mut c, "");
    assert_eq!(frame(&h, t), before, "back at 100%: place and size");
}

#[test]
fn a_click_on_a_displaced_windows_border_keeps_its_way_back() {
    let (mut h, mut c) = glass_two();
    let t = large_on_v2(&mut h, &mut c);
    let before = frame(&h, t);
    reload(&mut h, &mut c, &v2_scale("2"));
    let displaced = frame(&h, t);
    let (x, y) = (displaced.x + 1, displaced.y + displaced.height / 2);
    h.pointer_to(f64::from(x), f64::from(y));
    h.button(LEFT, true);
    assert!(
        matches!(
            h.state.interaction,
            crate::input::Interaction::Resize { .. }
        ),
        "the press is on the left border"
    );
    h.pointer_to(f64::from(x) + 0.3, f64::from(y));
    h.state.settle_moves();
    h.button(LEFT, false);
    h.roundtrip(&mut c);
    h.roundtrip(&mut c);
    assert_eq!(frame(&h, t), displaced, "the click sized nothing");
    reload(&mut h, &mut c, "");
    assert_eq!(frame(&h, t), before, "back at 100%: place and size");
}

/// `large_on_v2` drawn by a client that stays 1000x600 whatever it is asked, moved by 200% on
/// V-2 with the pass's smaller size not answered yet. Returns it and its frame at 100%.
fn displaced_asking(h: &mut Harness, c: &mut TestClient) -> (Toplevel, Rect) {
    let t = large_on_v2(h, c);
    c.side.shells[t.shell].floor = (1000, 600);
    let before = frame(h, t);
    let cfg = crate::config::Config::parse(&format!("{GLASS}{}", v2_scale("2"))).unwrap();
    crate::configwatch::reload(&mut h.state, cfg);
    h.until("the scale warm ends", |s| s.scale_warm.is_none());
    assert!(
        h.state.win(t.id).unwrap().size_pending(),
        "the pass's size is not answered"
    );
    (t, before)
}

/// The client answers the pass while the button is down, at a size other than the one asked.
fn answer_under_the_press(h: &mut Harness, c: &mut TestClient, t: Toplevel, at: (f64, f64)) {
    h.pointer_to(at.0, at.1);
    h.button(LEFT, true);
    h.roundtrip(c);
    h.roundtrip(c);
    let w = h.state.win(t.id).unwrap();
    let put = w.way.as_ref().and_then(|k| k.put).expect("a pass put it").0;
    assert!(!w.size_pending(), "the client answered");
    assert_ne!(
        (put.width, put.height),
        w.geom.total,
        "the frame is not the size the pass asked"
    );
}

#[test]
fn a_title_click_on_a_displaced_window_answering_another_size_keeps_its_way_back() {
    let (mut h, mut c) = glass_two();
    let (t, before) = displaced_asking(&mut h, &mut c);
    let displaced = frame(&h, t);
    let at = title(&h, t);
    answer_under_the_press(&mut h, &mut c, t, at);
    h.button(LEFT, false);
    h.roundtrip(&mut c);
    assert_eq!(
        (frame(&h, t).x, frame(&h, t).y),
        (displaced.x, displaced.y),
        "the click moved nothing"
    );
    reload(&mut h, &mut c, "");
    assert_eq!(frame(&h, t), before, "back at 100%: place and size");
}

#[test]
fn a_border_click_on_a_displaced_window_answering_another_size_keeps_its_way_back() {
    let (mut h, mut c) = glass_two();
    let (t, before) = displaced_asking(&mut h, &mut c);
    let displaced = frame(&h, t);
    let (x, y) = (
        f64::from(displaced.x + 1),
        f64::from(displaced.y + displaced.height / 2),
    );
    answer_under_the_press(&mut h, &mut c, t, (x, y));
    assert!(
        matches!(
            h.state.interaction,
            crate::input::Interaction::Resize { .. }
        ),
        "the press is on the left border"
    );
    h.pointer_to(x + 0.3, y);
    h.state.settle_moves();
    h.button(LEFT, false);
    h.roundtrip(&mut c);
    h.roundtrip(&mut c);
    assert_eq!(
        (frame(&h, t).x, frame(&h, t).y),
        (displaced.x, displaced.y),
        "the click moved nothing"
    );
    reload(&mut h, &mut c, "");
    assert_eq!(frame(&h, t), before, "back at 100%: place and size");
}

#[test]
fn a_border_drag_on_a_displaced_window_drops_its_way_back() {
    let (mut h, mut c) = glass_two();
    let t = large_on_v2(&mut h, &mut c);
    reload(&mut h, &mut c, &v2_scale("2"));
    let displaced = frame(&h, t);
    let (x, y) = (
        f64::from(displaced.right() - 2),
        f64::from(displaced.y + displaced.height / 2),
    );
    h.pointer_to(x, y);
    h.button(LEFT, true);
    h.pointer_to(x - 40.0, y);
    h.roundtrip(&mut c);
    h.button(LEFT, false);
    h.roundtrip(&mut c);
    h.roundtrip(&mut c);
    let sized = frame(&h, t);
    assert_eq!(sized.width, displaced.width - 40, "the user's size");
    assert!(h.state.win(t.id).unwrap().way.is_none(), "the way is gone");
    reload(&mut h, &mut c, "");
    assert_eq!(frame(&h, t), sized, "at 100% it stays as the user left it");
}

#[test]
fn a_size_a_scale_change_met_keeps_the_users_size() {
    let (mut h, mut c) = glass_two();
    let t = open(&mut h, &mut c, 300, 200, (2000, 100));
    let r = frame(&h, t);
    let (x, y) = (f64::from(r.right() - 2), f64::from(r.y + r.height / 2));
    h.pointer_to(x, y);
    h.button(LEFT, true);
    assert!(
        matches!(
            h.state.interaction,
            crate::input::Interaction::Resize { .. }
        ),
        "the press is on the right border"
    );
    let cfg = crate::config::Config::parse(&format!("{GLASS}{}", v2_scale("2"))).unwrap();
    crate::configwatch::reload(&mut h.state, cfg);
    h.until("the scale warm ends", |s| s.scale_warm.is_none());
    h.roundtrip(&mut c);
    h.pointer_to(x + 40.0, y);
    h.roundtrip(&mut c);
    h.button(LEFT, false);
    h.roundtrip(&mut c);
    h.roundtrip(&mut c);
    assert_eq!(frame(&h, t).width, r.width + 40, "the user's size");
    reload(&mut h, &mut c, &format!("{}{WALLPAPER}", v2_scale("2")));
    assert_eq!(frame(&h, t).width, r.width + 40, "another setting keeps it");
}

#[test]
fn a_displaced_window_dragged_by_its_title_stays_where_it_was_dropped() {
    let (mut h, mut c) = glass_two();
    let t = large_on_v2(&mut h, &mut c);
    reload(&mut h, &mut c, &v2_scale("2"));
    let displaced = frame(&h, t);
    let (x, y) = title(&h, t);
    h.pointer_to(x, y);
    h.button(LEFT, true);
    for k in 1..=6 {
        h.pointer_to(x - f64::from(10 * k), y + f64::from(5 * k));
    }
    h.button(LEFT, false);
    h.roundtrip(&mut c);
    let dropped = frame(&h, t);
    assert_eq!(
        (dropped.x, dropped.y),
        (displaced.x - 60, displaced.y + 30),
        "dragged"
    );
    reload(&mut h, &mut c, "");
    let r = frame(&h, t);
    assert_eq!(
        (r.x, r.y),
        (dropped.x, dropped.y),
        "the dragged window stays where it was dropped"
    );
}

#[test]
fn a_window_growing_past_its_work_area_on_its_own_keeps_its_top_left_corner_in_it() {
    let (mut h, mut c) = glass_two();
    reload(&mut h, &mut c, &v2_scale("2"));
    let t = open(&mut h, &mut c, 300, 200, (2000, 100));
    h.resize_self(&mut c, t, 900, 600);
    let area = h.state.usable_area(Some(&output(&h, "V-2")));
    let grown = frame(&h, t);
    assert!(
        grown.width > area.width && grown.height > area.height,
        "{grown:?} outgrew V-2's work area {area:?}"
    );
    assert_eq!((grown.x, grown.y), (area.x, area.y), "its top-left corner");
    reload(&mut h, &mut c, &format!("{}{WALLPAPER}", v2_scale("2")));
    assert_eq!(frame(&h, t), grown, "another setting leaves it there");
}

#[test]
fn a_window_moved_in_by_its_first_growth_keeps_its_top_left_corner_when_it_outgrows_the_area() {
    let (mut h, mut c) = glass_two();
    reload(&mut h, &mut c, &v2_scale("2"));
    let t = open(&mut h, &mut c, 300, 200, (2000, 100));
    let area = h.state.usable_area(Some(&output(&h, "V-2")));
    h.resize_self(&mut c, t, 600, 330);
    let moved = frame(&h, t);
    assert!(
        moved.width <= area.width && moved.bottom() == area.bottom(),
        "{moved:?} was moved up inside {area:?}"
    );
    h.resize_self(&mut c, t, 900, 600);
    let grown = frame(&h, t);
    assert!(grown.width > area.width, "{grown:?} outgrew {area:?}");
    assert_eq!((grown.x, grown.y), (area.x, area.y), "its top-left corner");
}

#[test]
fn a_program_that_grew_past_the_work_area_is_not_cut_by_another_setting() {
    let (mut h, mut c) = glass_two();
    h.pointer_to(500.0, 500.0);
    let t = open(&mut h, &mut c, 300, 200, (2000, 100));
    reload(&mut h, &mut c, &v2_scale("2"));
    h.resize_self(&mut c, t, 900, 600);
    let grown = frame(&h, t);
    let area = h.state.usable_area(Some(&output(&h, "V-2")));
    assert!(grown.width > area.width, "it grew past V-2's work area");
    reload(&mut h, &mut c, &format!("{}{WALLPAPER}", v2_scale("2")));
    assert_eq!(
        c.side.shells[t.shell].size,
        (900, 600),
        "its own size stays"
    );
    assert_eq!(frame(&h, t), grown, "and its place");
    let win = h.state.win(t.id).unwrap();
    let pending = (win.xdg()).and_then(|x| x.with_pending_state(|s| s.size));
    assert!(
        pending.is_none_or(|s| (s.w, s.h) == (900, 600)),
        "no cut is asked: {pending:?}"
    );
}

/// V-2 above V-1, its box at negative y.
const STACKED: &str = "[[outputs]]\nname = \"V-1\"\nposition = [0, 0]\n\
                       [[outputs]]\nname = \"V-2\"\nposition = [240, -900]\n";

#[test]
fn a_window_on_a_screen_stacked_above_keeps_its_place_through_its_scale_and_an_unplug() {
    let (mut h, mut c) = glass_two();
    reload(&mut h, &mut c, STACKED);
    let v2 = output(&h, "V-2");
    assert_eq!(
        h.state.layout_box(Some(&v2)),
        Rect::new(240, -900, 1440, 900)
    );
    let t = open(&mut h, &mut c, 600, 400, (1000, -700));
    let user = frame(&h, t);
    h.pointer_to(500.0, 500.0);
    reload(
        &mut h,
        &mut c,
        &STACKED.replace("-900]\n", "-900]\nscale = 2\n"),
    );
    let b = h.state.layout_box(Some(&v2));
    let (x, y) = buttons(&h, t);
    assert!(
        centred_on(&h, t, "V-2") && b.contains(x, y),
        "{:?} and its buttons stay on V-2 {b:?} at 200%",
        frame(&h, t)
    );
    reload(&mut h, &mut c, STACKED);
    assert_eq!(frame(&h, t), user, "back at its place at 100%");
    unplug(&mut h, &mut c, &v2);
    assert!(centred_on(&h, t, "V-1"), "lodged on V-1");
    plug(&mut h, &mut c, "V-2", (1440, 900), Some((240, -900)));
    assert_eq!(frame(&h, t), user, "back at its place once V-2 returns");
    assert_eq!(h.state.win(t.id).unwrap().way, None, "its way goes");
}

#[test]
fn a_maximized_window_whose_restore_a_larger_scale_cut_regrows_once_unmaximized() {
    let (mut h, mut c) = glass_two();
    let t = large_on_v2(&mut h, &mut c);
    let before = frame(&h, t);
    h.state.set_maximized(t.id, true);
    h.roundtrip(&mut c);
    reload(&mut h, &mut c, &v2_scale("2"));
    h.state.set_maximized(t.id, false);
    h.roundtrip(&mut c);
    assert!(frame(&h, t).width < 1000, "restored cut to V-2 at 200%");
    reload(&mut h, &mut c, "");
    assert_eq!(frame(&h, t), before, "back at 100%: place and size");
}

#[test]
fn a_full_screen_window_whose_restore_a_larger_scale_cut_regrows_once_it_leaves_full_screen() {
    let (mut h, mut c) = glass_two();
    let t = large_on_v2(&mut h, &mut c);
    let before = frame(&h, t);
    h.state.set_fullscreen(t.id, true);
    h.roundtrip(&mut c);
    reload(&mut h, &mut c, &v2_scale("2"));
    h.state.set_fullscreen(t.id, false);
    h.roundtrip(&mut c);
    assert!(frame(&h, t).width < 1000, "restored cut to V-2 at 200%");
    reload(&mut h, &mut c, "");
    assert_eq!(frame(&h, t), before, "back at 100%: place and size");
}

#[test]
fn a_snapped_window_whose_restore_a_larger_scale_cut_regrows_once_unsnapped() {
    let (mut h, mut c) = glass_two();
    let t = large_on_v2(&mut h, &mut c);
    let before = frame(&h, t);
    let area = h.state.usable_area(Some(&output(&h, "V-2")));
    let half = Rect::new(area.x, area.y, area.width / 2, area.height);
    h.state.snap_to_zone(t.id, half);
    h.roundtrip(&mut c);
    reload(&mut h, &mut c, &v2_scale("2"));
    h.state.unsnap(t.id);
    h.roundtrip(&mut c);
    assert!(frame(&h, t).width < 1000, "unsnapped cut to V-2 at 200%");
    reload(&mut h, &mut c, "");
    assert_eq!(frame(&h, t), before, "back at 100%: place and size");
}

/// The left half of `name`'s work area.
fn left_half(h: &Harness, name: &str) -> Rect {
    let area = h.state.usable_area(Some(&output(h, name)));
    Rect::new(area.x, area.y, area.width / 2, area.height)
}

#[test]
fn a_lone_snapped_window_moves_with_its_screen_when_the_screen_left_of_it_scales() {
    let (mut h, mut c) = glass_two();
    let t = open(&mut h, &mut c, 400, 300, (2100, 200));
    h.state.snap_to_zone(t.id, left_half(&h, "V-2"));
    h.roundtrip(&mut c);
    assert_eq!(h.state.wm.snap.group_of(t.id), None, "in no snap group");
    reload(&mut h, &mut c, "[[outputs]]\nname = \"V-1\"\nscale = 2\n");
    assert_eq!(h.state.layout_box(Some(&output(&h, "V-2"))).x, 960);
    assert_eq!(frame(&h, t), left_half(&h, "V-2"), "its zone on V-2");
    assert!(
        h.state.win(t.id).unwrap().snapped.is_some(),
        "still snapped"
    );
}

#[test]
fn a_lone_snapped_window_takes_its_share_of_its_screen_at_a_new_scale() {
    let (mut h, mut c) = glass_two();
    let t = open(&mut h, &mut c, 400, 300, (2100, 200));
    h.state.snap_to_zone(t.id, left_half(&h, "V-2"));
    h.roundtrip(&mut c);
    reload(&mut h, &mut c, &v2_scale("2"));
    assert_eq!(frame(&h, t), left_half(&h, "V-2"), "the left half at 200%");
    reload(&mut h, &mut c, "");
    assert_eq!(frame(&h, t), left_half(&h, "V-2"), "the left half at 100%");
}

#[test]
fn a_lone_snapped_window_that_has_not_drawn_its_last_zone_takes_the_next_one() {
    let (mut h, mut c) = glass_two();
    let t = open(&mut h, &mut c, 400, 300, (2100, 200));
    h.state.snap_to_zone(t.id, left_half(&h, "V-2"));
    h.roundtrip(&mut c);
    // Both passes run before the client reads a configure.
    for extra in [v2_scale("2"), String::new()] {
        let cfg = crate::config::Config::parse(&format!("{GLASS}{extra}")).unwrap();
        crate::configwatch::reload(&mut h.state, cfg);
        h.until("the scale warm ends", |s| s.scale_warm.is_none());
        assert!(
            h.state.win(t.id).unwrap().size_pending(),
            "the zone's size is not drawn"
        );
    }
    h.roundtrip(&mut c);
    h.roundtrip(&mut c);
    assert_eq!(frame(&h, t), left_half(&h, "V-2"), "the left half at 100%");
}

/// A window snapped into V-1's left half outside any snap group.
fn lone_left_on_v1(h: &mut Harness, c: &mut TestClient) -> Toplevel {
    let t = open(h, c, 400, 300, (100, 200));
    h.state.snap_to_zone(t.id, left_half(h, "V-1"));
    h.roundtrip(c);
    assert_eq!(h.state.wm.snap.group_of(t.id), None, "in no snap group");
    t
}

fn centred_on(h: &Harness, t: Toplevel, name: &str) -> bool {
    let r = frame(h, t);
    let b = h.state.layout_box(Some(&output(h, name)));
    b.contains(r.x + r.width / 2, r.y + r.height / 2)
}

/// Grow the taskbars with the text size: V-1's work area changes and V-2 stays where it is.
fn change_v1_work_area(h: &mut Harness, c: &mut TestClient) {
    let area = h.state.usable_area(Some(&output(h, "V-1")));
    let v2 = h.state.layout_box(Some(&output(h, "V-2")));
    reload(h, c, &text(150));
    let now = h.state.usable_area(Some(&output(h, "V-1")));
    assert_ne!(now, area, "V-1's work area changed");
    assert_eq!(h.state.layout_box(Some(&output(h, "V-2"))), v2);
}

#[test]
fn a_lone_snapped_window_carried_off_its_zone_stays_on_the_screen_it_went_to() {
    let (mut h, mut c) = glass_two();
    let t = lone_left_on_v1(&mut h, &mut c);
    // Astride both halves and low enough that neither holds half of it: the carry finds no zone.
    let area = h.state.usable_area(Some(&output(&h, "V-1")));
    h.state.move_to(t.id, area.x + area.width / 4, area.y + 400);
    h.roundtrip(&mut c);
    h.state.move_to_output(t.id, &output(&h, "V-2"));
    h.roundtrip(&mut c);
    let w = h.state.win(t.id).unwrap();
    assert!(w.snapped.is_some(), "still snapped");
    assert_eq!(h.state.wm.snap.group_of(t.id), None, "in no zone on V-2");
    assert!(centred_on(&h, t, "V-2"), "carried to V-2");
    change_v1_work_area(&mut h, &mut c);
    assert!(centred_on(&h, t, "V-2"), "still on V-2: {:?}", frame(&h, t));
}

/// `lone_left_on_v1` carried with Super+Shift+Right astride V-1's halves, so the carry finds no
/// zone on V-2.
fn carried_off_its_zone(h: &mut Harness, c: &mut TestClient) -> Toplevel {
    let t = lone_left_on_v1(h, c);
    let area = h.state.usable_area(Some(&output(h, "V-1")));
    h.state.move_to(t.id, area.x + area.width / 4, area.y + 400);
    h.roundtrip(c);
    h.state.move_to_output(t.id, &output(h, "V-2"));
    h.roundtrip(c);
    t
}

#[test]
fn a_snapped_window_off_its_zone_moves_with_its_screen_when_the_screen_left_of_it_scales() {
    let (mut h, mut c) = glass_two();
    let t = carried_off_its_zone(&mut h, &mut c);
    let v2 = h.state.layout_box(Some(&output(&h, "V-2")));
    let before = frame(&h, t);
    reload(&mut h, &mut c, "[[outputs]]\nname = \"V-1\"\nscale = 2\n");
    let moved = h.state.layout_box(Some(&output(&h, "V-2")));
    assert_eq!(moved.x, 960, "V-2 moved left");
    let r = frame(&h, t);
    assert_eq!(
        (r.x - moved.x, r.y - moved.y, r.width, r.height),
        (
            before.x - v2.x,
            before.y - v2.y,
            before.width,
            before.height
        ),
        "the same place on V-2"
    );
    assert!(
        h.state.win(t.id).unwrap().snapped.is_some(),
        "its snap kept for Super+Down"
    );
}

#[test]
fn a_snapped_window_restored_off_its_zone_moves_with_its_screen_when_the_screen_left_of_it_scales()
{
    let (mut h, mut c) = glass_two();
    let t = lone_left_on_v1(&mut h, &mut c);
    h.state.key_snap(crate::snap::Dir::Up);
    h.roundtrip(&mut c);
    h.state.move_to_output(t.id, &output(&h, "V-2"));
    h.roundtrip(&mut c);
    h.state.key_snap(crate::snap::Dir::Down);
    h.roundtrip(&mut c);
    assert!(h.state.win(t.id).unwrap().snapped.is_some(), "snapped");
    let v2 = h.state.layout_box(Some(&output(&h, "V-2")));
    let before = frame(&h, t);
    reload(&mut h, &mut c, "[[outputs]]\nname = \"V-1\"\nscale = 2\n");
    let moved = h.state.layout_box(Some(&output(&h, "V-2")));
    let r = frame(&h, t);
    assert_eq!(
        (r.x - moved.x, r.y - moved.y),
        (before.x - v2.x, before.y - v2.y),
        "the same place on V-2"
    );
}

#[test]
fn a_window_snapped_by_keys_carried_maximized_and_restored_stays_when_the_screen_it_left_scales() {
    // Both placed, so V-1's scale leaves V-2 where it is.
    let pin = "[[outputs]]\nname = \"V-1\"\nposition = [0, 0]\n\
               [[outputs]]\nname = \"V-2\"\nposition = [1920, 0]\n";
    let (mut h, mut c) = glass_two();
    reload(&mut h, &mut c, pin);
    let t = open(&mut h, &mut c, 400, 300, (100, 200));
    h.state.focus_window(t.id);
    for dir in [crate::snap::Dir::Left, crate::snap::Dir::Up] {
        h.state.key_snap(dir);
        h.roundtrip(&mut c);
    }
    h.state.move_to_output(t.id, &output(&h, "V-2"));
    h.roundtrip(&mut c);
    h.state.key_snap(crate::snap::Dir::Down);
    h.roundtrip(&mut c);
    assert_eq!(
        h.state.wm.snap.group_of(t.id),
        None,
        "out of its group on V-1"
    );
    let before = frame(&h, t);
    assert!(centred_on(&h, t, "V-2"), "on V-2: {before:?}");
    let scaled = pin.replace("position = [0, 0]\n", "position = [0, 0]\nscale = 2\n");
    reload(&mut h, &mut c, &scaled);
    assert_eq!(h.state.layout_box(Some(&output(&h, "V-2"))).x, 1920);
    assert_eq!(frame(&h, t), before, "V-2 did not move, nor did the window");
}

#[test]
fn a_window_snapped_by_keys_carried_full_screen_and_restored_stays_when_the_screen_it_left_scales()
{
    let pin = "[[outputs]]\nname = \"V-1\"\nposition = [0, 0]\n\
               [[outputs]]\nname = \"V-2\"\nposition = [1920, 0]\n";
    let (mut h, mut c) = glass_two();
    reload(&mut h, &mut c, pin);
    let t = open(&mut h, &mut c, 400, 300, (100, 200));
    h.state.focus_window(t.id);
    h.state.key_snap(crate::snap::Dir::Left);
    h.roundtrip(&mut c);
    assert!(
        h.state.wm.snap.group_of(t.id).is_some(),
        "in a group on V-1"
    );
    h.state.set_fullscreen(t.id, true);
    h.roundtrip(&mut c);
    h.state.move_to_output(t.id, &output(&h, "V-2"));
    h.roundtrip(&mut c);
    h.state.set_fullscreen(t.id, false);
    h.roundtrip(&mut c);
    assert_eq!(
        h.state.wm.snap.group_of(t.id),
        None,
        "out of its group on V-1"
    );
    let before = frame(&h, t);
    assert!(centred_on(&h, t, "V-2"), "on V-2: {before:?}");
    let scaled = pin.replace("position = [0, 0]\n", "position = [0, 0]\nscale = 2\n");
    reload(&mut h, &mut c, &scaled);
    assert_eq!(h.state.layout_box(Some(&output(&h, "V-2"))).x, 1920);
    assert_eq!(frame(&h, t), before, "V-2 did not move, nor did the window");
}

#[test]
fn a_lone_snapped_window_carried_maximized_stays_on_the_screen_it_went_to() {
    let (mut h, mut c) = glass_two();
    let t = lone_left_on_v1(&mut h, &mut c);
    h.state.key_snap(crate::snap::Dir::Up);
    h.roundtrip(&mut c);
    let w = h.state.win(t.id).unwrap();
    assert!(
        w.maximized && w.snapped.is_some(),
        "maximized, its snap kept"
    );
    h.state.move_to_output(t.id, &output(&h, "V-2"));
    h.roundtrip(&mut c);
    h.state.key_snap(crate::snap::Dir::Down);
    h.roundtrip(&mut c);
    let w = h.state.win(t.id).unwrap();
    assert!(
        !w.maximized && w.snapped.is_some(),
        "restored, its snap kept"
    );
    assert!(centred_on(&h, t, "V-2"), "restored on V-2");
    change_v1_work_area(&mut h, &mut c);
    assert!(centred_on(&h, t, "V-2"), "still on V-2: {:?}", frame(&h, t));
}

#[test]
fn super_left_up_right_down_restores_the_window_to_its_own_place() {
    use crate::snap::Dir;
    let (mut h, mut c) = glass_two();
    let t = open(&mut h, &mut c, 720, 420, (300, 200));
    h.state.focus_window(t.id);
    let before = frame(&h, t);
    for dir in [Dir::Left, Dir::Up, Dir::Right, Dir::Down] {
        h.state.key_snap(dir);
        h.roundtrip(&mut c);
    }
    h.roundtrip(&mut c);
    let w = h.state.win(t.id).unwrap();
    assert!(!w.maximized && w.snapped.is_none(), "restored");
    assert_eq!(frame(&h, t), before, "back at 300,200");
}

#[test]
fn windows_pushed_against_the_right_edge_at_one_height_step_apart_uncut() {
    let (mut h, mut c) = glass_two();
    h.pointer_to(500.0, 500.0);
    let a = open(&mut h, &mut c, 500, 300, (2220, 40));
    let b = open(&mut h, &mut c, 500, 300, (2420, 40));
    reload(&mut h, &mut c, &v2_scale("2"));
    let area = h.state.usable_area(Some(&output(&h, "V-2")));
    assert_eq!(
        frame(&h, a).right(),
        area.right(),
        "pushed against the right edge"
    );
    assert_apart(&h, &[a, b]);
    for t in [a, b] {
        assert_eq!(c.side.shells[t.shell].size, (500, 300), "moved, not cut");
    }
}

#[test]
fn windows_too_wide_to_step_right_lodged_on_one_screen_step_apart_uncut_inside_it() {
    let mut h = Harness::new();
    let a = h.output("A-1", 1920, 1080);
    let b = h.output("B-1", 1920, 1080);
    let mut c = h.connect();
    let ts = [
        open(&mut h, &mut c, 1900, 600, (1930, 100)),
        open(&mut h, &mut c, 1900, 600, (1930, 200)),
    ];
    h.pointer_to(500.0, 500.0);
    unplug(&mut h, &mut c, &b);
    assert_apart(&h, &ts);
    let area = h.state.usable_area(Some(&a));
    for t in ts {
        assert_eq!(c.side.shells[t.shell].size, (1900, 600), "moved, not cut");
        let r = frame(&h, t);
        assert!(
            r.x >= area.x && r.right() <= area.right() && r.bottom() <= area.bottom(),
            "{r:?} inside A-1's work area {area:?}"
        );
    }
}

#[test]
fn programs_that_grew_past_the_work_area_step_down_apart_uncut_beside_a_screen_to_their_left() {
    let (mut h, mut c) = glass_two();
    h.pointer_to(500.0, 500.0);
    let ts: Vec<Toplevel> = (0..4)
        .map(|k| open(&mut h, &mut c, 300, 200, (1960 + 40 * k, 60 + 30 * k)))
        .collect();
    reload(&mut h, &mut c, &v2_scale("2"));
    for &t in &ts {
        h.resize_self(&mut c, t, 900, 600);
    }
    assert_settled(&mut h, &mut c);
    let frames = |h: &Harness| ts.iter().map(|&t| frame(h, t)).collect::<Vec<_>>();
    let grown = frames(&h);
    assert_apart(&h, &ts);
    assert!(
        grown.iter().all(|r| r.x == grown[0].x),
        "they step down, not further onto V-1: {grown:?}"
    );
    for &t in &ts {
        assert_eq!(
            c.side.shells[t.shell].size,
            (900, 600),
            "its own size stays"
        );
    }
    reload(&mut h, &mut c, &format!("{}{WALLPAPER}", v2_scale("2")));
    assert_eq!(frames(&h), grown, "another setting moves none of them");
}

#[test]
fn a_lodged_window_that_resizes_itself_keeps_its_spot() {
    let mut h = Harness::new();
    h.output("A-1", 1920, 1080);
    let b = h.output("B-1", 1920, 1080);
    let mut c = h.connect();
    let t = open(&mut h, &mut c, 400, 300, (2200, 300));
    h.pointer_to(500.0, 500.0);
    unplug(&mut h, &mut c, &b);
    let lodged = frame(&h, t);
    assert!(lodged.right() <= 1920, "lodged on A-1: {lodged:?}");
    h.resize_self(&mut c, t, 600, 400);
    let r = frame(&h, t);
    assert_eq!((r.x, r.y), (lodged.x, lodged.y), "it keeps its spot");
    assert_settled(&mut h, &mut c);
}

#[test]
fn a_frame_keeps_its_overhang_and_one_too_large_meets_the_right_or_left_and_top_edges() {
    use super::way::{held, room};
    let area = Rect::new(0, 0, 720, 410);
    assert_eq!(
        held((600, 300), (300, 200), area, false),
        (420, 210),
        "moved inside by as little as it takes"
    );
    let parked = room(area, [0, 0, 0, 100]);
    assert_eq!(
        held((100, 300), (300, 200), parked, false),
        (100, 300),
        "the bottom overhang it had stays"
    );
    assert_eq!(
        held((100, 50), (800, 500), area, false),
        (-80, 0),
        "right and top edges win"
    );
    assert_eq!(
        held((100, 50), (800, 500), area, true),
        (0, 0),
        "grown on its own, the left and top edges win"
    );
}

#[test]
fn a_frame_on_a_taken_spot_steps_away_from_the_room_edges_until_its_buttons_are_clear() {
    use super::way::{Bounds, spaced};
    let area = Rect::new(0, 0, 720, 410);
    let alone = Bounds {
        room: area,
        screens: Vec::new(),
        output: Rect::new(0, -40, 720, 450),
        left: Vec::new(),
    };
    let corner = |r: Rect| (r.right() - 8, r.y + 8);
    let frame = Rect::new(420, 210, 300, 200);
    let space = |f: Rect, axes, b: &Bounds| spaced(f, axes, b, 24, &[corner(f)], corner);
    assert_eq!(
        spaced(frame, (true, true), &alone, 24, &[(0, 0)], corner),
        frame,
        "a free spot stays"
    );
    assert_eq!(
        space(frame, (true, true), &alone),
        Rect::new(396, 186, 300, 200),
        "a step away from both edges, whole"
    );
    assert_eq!(
        space(frame, (true, false), &alone),
        Rect::new(396, 210, 300, 200),
        "along x alone, left of the right edge"
    );
    let wide = Rect::new(0, 210, 720, 200);
    assert_eq!(
        space(wide, (true, false), &alone),
        Rect::new(0, 186, 720, 200),
        "a frame filling the room's width steps up, inside the room"
    );
    let large = Rect::new(-80, 0, 800, 500);
    assert_eq!(
        space(large, (true, true), &alone),
        Rect::new(-104, 24, 800, 500),
        "a frame larger than the room moves left and down, whole"
    );
    let beside = Bounds {
        left: vec![Rect::new(-720, -40, 720, 450)],
        ..alone.clone()
    };
    assert_eq!(
        space(large, (true, true), &beside),
        Rect::new(-80, 24, 800, 500),
        "with a screen to the left it steps down"
    );
    assert_eq!(
        space(wide, (true, false), &beside),
        Rect::new(0, 186, 720, 200),
        "a frame displaced along x alone steps up, clear of the screen to the left"
    );
    let narrow = Bounds {
        output: Rect::new(300, -40, 420, 450),
        ..alone.clone()
    };
    assert_eq!(
        space(large, (true, true), &narrow),
        Rect::new(-80, 24, 800, 500),
        "a frame whose centre can't go left steps down"
    );
    let above = Bounds {
        left: vec![Rect::new(-720, -40, 720, 240)],
        ..alone.clone()
    };
    let over = Rect::new(-80, 210, 800, 200);
    assert_eq!(
        space(over, (true, true), &alone),
        Rect::new(-104, 186, 800, 200),
        "a frame wider than the room, with no screen to the left, steps up and left"
    );
    assert_eq!(
        space(over, (true, true), &above),
        Rect::new(-104, 210, 800, 200),
        "past the left edge it stays below a screen there that ends above it"
    );
}

#[test]
fn a_frame_whose_buttons_hang_on_a_shorter_screen_steps_only_where_they_stay_on_one() {
    use super::way::{Bounds, spaced};
    let (home, right) = (Rect::new(0, 0, 1920, 1080), Rect::new(1920, 0, 1280, 720));
    let bounds = Bounds {
        room: Rect::new(0, 0, 2100, 1080),
        screens: vec![home, right],
        output: home,
        left: Vec::new(),
    };
    let corner = |r: Rect| (r.right() - 15, r.y + 15);
    let frame = Rect::new(1750, 690, 200, 100);
    assert!(right.contains(corner(frame).0, corner(frame).1));
    assert_eq!(
        spaced(frame, (false, true), &bounds, 24, &[corner(frame)], corner),
        Rect::new(1750, 378, 200, 100),
        "no step down takes its buttons below the right screen: it steps up"
    );
}

#[test]
fn a_window_held_against_the_right_edge_stays_when_another_is_dropped_on_its_buttons() {
    let (mut h, mut c) = glass_two();
    h.pointer_to(500.0, 500.0);
    let a = open(&mut h, &mut c, 500, 300, (2420, 40));
    let b = open(&mut h, &mut c, 500, 300, (1960, 60));
    reload(&mut h, &mut c, &v2_scale("2"));
    let held = frame(&h, a);
    let area = h.state.usable_area(Some(&output(&h, "V-2")));
    assert_eq!(held.right(), area.right(), "pushed against the right edge");
    h.state.move_to(b.id, held.x, held.y);
    h.roundtrip(&mut c);
    let dropped = frame(&h, b);
    reload(&mut h, &mut c, &format!("{}{WALLPAPER}", v2_scale("2")));
    assert_eq!(
        (frame(&h, a), frame(&h, b)),
        (held, dropped),
        "another setting moves neither"
    );
}

#[test]
fn always_open_here_on_a_lodged_window_names_the_screen_it_is_on() {
    let mut h = Harness::new();
    let a = h.output("A-1", 1920, 1080);
    let b = h.output("B-1", 1920, 1080);
    let mut c = h.connect();
    let t = open(&mut h, &mut c, 400, 300, (2200, 300));
    h.pointer_to(500.0, 500.0);
    unplug(&mut h, &mut c, &b);
    h.state.toggle_open_here(t.id);
    let rule = (h.state.config.window_rules.iter())
        .find(|r| r.app_id == "test.app")
        .unwrap();
    let r = frame(&h, t);
    assert_eq!(
        (rule.output.clone(), rule.position),
        (h.state.monitor_id(&a).map(|m| m.0), Some((r.x, r.y))),
        "the rule names A-1 and the window's place on it"
    );
}

#[test]
fn a_window_held_by_its_title_through_a_scale_change_is_spaced_when_let_go_and_stays() {
    let (mut h, mut c) = glass_two();
    let b = open(&mut h, &mut c, 500, 300, (2420, 40));
    let t = open(&mut h, &mut c, 500, 300, (2420, 40));
    let (x, y) = title(&h, t);
    h.pointer_to(x, y);
    h.button(LEFT, true);
    let cfg = crate::config::Config::parse(&format!("{GLASS}{}", v2_scale("2"))).unwrap();
    crate::configwatch::reload(&mut h.state, cfg);
    h.until("the scale warm ends", |s| s.scale_warm.is_none());
    h.roundtrip(&mut c);
    h.button(LEFT, false);
    h.roundtrip(&mut c);
    assert_apart(&h, &[b, t]);
    let let_go = (frame(&h, b), frame(&h, t));
    reload(&mut h, &mut c, &format!("{}{WALLPAPER}", v2_scale("2")));
    assert_eq!(
        (frame(&h, b), frame(&h, t)),
        let_go,
        "another setting moves neither"
    );
}

/// Press `t`'s title and drag it, with V-2 going to 200% halfway.
fn drag_across_a_scale_change(h: &mut Harness, c: &mut TestClient, t: Toplevel) {
    let (x, y) = title(h, t);
    h.pointer_to(x, y);
    h.button(LEFT, true);
    for k in 1..=12 {
        h.pointer_to(x - f64::from(10 * k), y + f64::from(5 * k));
        if k == 6 {
            let cfg = crate::config::Config::parse(&format!("{GLASS}{}", v2_scale("2"))).unwrap();
            crate::configwatch::reload(&mut h.state, cfg);
            h.until("the scale warm ends", |s| s.scale_warm.is_none());
            h.roundtrip(c);
        }
    }
}

#[test]
fn a_drag_a_scale_change_met_that_is_cancelled_leaves_the_window_where_it_was_let_go() {
    let (mut h, mut c) = glass_two();
    let t = open(&mut h, &mut c, 400, 300, (2100, 150));
    drag_across_a_scale_change(&mut h, &mut c, t);
    h.state.cancel_interaction_for(t.id);
    h.button(LEFT, false);
    h.roundtrip(&mut c);
    let left = frame(&h, t);
    reload(&mut h, &mut c, &format!("{}{WALLPAPER}", v2_scale("2")));
    assert_eq!(frame(&h, t), left, "another setting leaves it there");
}

#[test]
fn a_drag_a_scale_change_met_that_joins_a_tab_group_leaves_the_group_where_it_is() {
    let (mut h, mut c) = glass_two();
    let b = open(&mut h, &mut c, 400, 300, (2300, 100));
    let t = open(&mut h, &mut c, 400, 300, (2100, 150));
    drag_across_a_scale_change(&mut h, &mut c, t);
    h.state.settle_moves();
    h.state.tabs.drop = Some(crate::tabview::Drop {
        dragged: t.id,
        target: b.id,
        slot: 1,
        since: std::time::Instant::now(),
        armed: true,
    });
    h.button(LEFT, false);
    h.roundtrip(&mut c);
    assert!(h.state.tabs.groups.group_of(t.id).is_some(), "joined");
    let joined = (frame(&h, t), frame(&h, b));
    reload(&mut h, &mut c, &format!("{}{WALLPAPER}", v2_scale("2")));
    assert_eq!(
        (frame(&h, t), frame(&h, b)),
        joined,
        "another setting leaves the group there"
    );
}

#[test]
fn a_monitor_is_found_again_when_a_twin_adds_or_drops_its_connector() {
    use super::way::{Laid, Screen, find};
    let laid = |id: &str, c: &str| Laid {
        screen: Screen {
            id: id.into(),
            connector: c.into(),
        },
        b: Rect::new(0, 0, 10, 10),
        area: Rect::new(0, 0, 10, 10),
    };
    let twin = Screen {
        id: "Dell|U27|1|DP-2".into(),
        connector: "DP-2".into(),
    };
    assert!(
        find(&[laid("Dell|U27|1", "DP-2")], &twin).is_some(),
        "the twin left: same monitor"
    );
    assert!(
        find(&[laid("Dell|U24|9", "DP-2")], &twin).is_none(),
        "another monitor on the port"
    );
}

#[test]
fn windows_that_grew_with_a_larger_text_size_take_the_users_sizes_back_when_it_returns() {
    let (mut h, mut c) = glass_two();
    h.pointer_to(500.0, 500.0);
    let ts: Vec<Toplevel> = (0..4)
        .map(|k| open(&mut h, &mut c, 568, 328, (1920 + 24 * k, 128 + 24 * k)))
        .collect();
    let frames = |h: &Harness| ts.iter().map(|&t| frame(h, t)).collect::<Vec<_>>();
    let before = frames(&h);
    reload(&mut h, &mut c, &v2_scale("2"));
    let at200 = frames(&h);
    reload(&mut h, &mut c, &format!("{}{}", v2_scale("2"), text(150)));
    for &t in &ts {
        h.resize_self(&mut c, t, 800, 420);
    }
    reload(&mut h, &mut c, &v2_scale("2"));
    assert_eq!(
        frames(&h),
        at200,
        "back at text 100%: the 200% places and sizes"
    );
    reload(&mut h, &mut c, "");
    assert_eq!(
        frames(&h),
        before,
        "back at 100%: the user's places and sizes"
    );
}

/// A 600x780 client with a 600x700 minimum on V-2, which fits V-2's work area at 100% and not at
/// 125%.
fn tall_minimum_on_v2(h: &mut Harness, c: &mut TestClient) -> Toplevel {
    let t = h.open_toplevel(c, "test.app", |t| t.set_min_size(600, 700));
    h.roundtrip(c);
    h.resize_self(c, t, 600, 780);
    h.state.move_to(t.id, 2000, 20);
    h.roundtrip(c);
    t
}

/// `t`'s frame lies inside V-2's work area from top to bottom, and its last ask stayed inside
/// the bounds that came with it.
fn assert_fits_v2_height(h: &Harness, c: &TestClient, t: Toplevel) {
    let area = h.state.usable_area(Some(&output(h, "V-2")));
    let r = frame(h, t);
    assert!(
        r.y >= area.y && r.bottom() <= area.bottom(),
        "{r:?} fits the work area's height {area:?}"
    );
    let shell = &c.side.shells[t.shell];
    assert!(
        shell.asked().1 <= shell.bounds.1,
        "asked {:?} inside the bounds {:?}",
        shell.asked(),
        shell.bounds
    );
}

#[test]
fn a_window_whose_minimum_a_smaller_work_area_passes_is_cut_to_the_bounds_sent_with_it() {
    let (mut h, mut c) = glass_two();
    let t = tall_minimum_on_v2(&mut h, &mut c);
    reload(&mut h, &mut c, &v2_scale("1.25"));
    assert_fits_v2_height(&h, &c, t);
}

#[test]
fn a_snapped_window_whose_minimum_a_smaller_work_area_passes_is_cut_to_the_bounds_sent_with_it() {
    let (mut h, mut c) = glass_two();
    let t = tall_minimum_on_v2(&mut h, &mut c);
    h.state.focus_window(t.id);
    // Super+Right.
    for (key, down) in [(125, true), (106, true), (106, false), (125, false)] {
        h.key(key, down);
    }
    h.roundtrip(&mut c);
    assert!(h.state.wm.snap.group_of(t.id).is_some(), "snapped right");
    reload(&mut h, &mut c, &v2_scale("1.25"));
    assert!(h.state.wm.snap.group_of(t.id).is_some(), "still snapped");
    assert_fits_v2_height(&h, &c, t);
}

/// A driven output put at `at` at `scale`.
fn put(at: (i32, i32), scale: f64) -> crate::output::HeadRequest {
    crate::output::HeadRequest {
        enabled: true,
        mode: None,
        position: Some(at),
        transform: smithay::utils::Transform::Normal,
        scale,
        adaptive_sync: None,
    }
}

type Placed = ((i32, i32), f64);

/// V-1 (1920x1080) and V-2 (1440x900), each at its place and scale.
fn two_at(v1: Placed, v2: Placed) -> (Harness, TestClient, Output, Output) {
    let mut h = Harness::new();
    let a = h.head("V-1", 1920, 1080);
    let b = h.head("V-2", 1440, 900);
    let mut c = h.connect();
    assert!(h.state.apply_head(&a, &put(v1.0, v1.1)));
    assert!(h.state.apply_head(&b, &put(v2.0, v2.1)));
    h.state.update_layout();
    h.roundtrip(&mut c);
    (h, c, a, b)
}

fn assert_maximized_on(h: &Harness, t: Toplevel, o: &Output) {
    let win = h.state.win(t.id).unwrap();
    assert!(win.maximized, "still maximized");
    assert_eq!(
        win.frame_rect(),
        h.state.usable_area(Some(o)),
        "fills {}'s work area",
        o.name()
    );
}

/// `t` opened on V-2 of [`two_at`] and maximized there.
fn maximized_on_v2(h: &mut Harness, c: &mut TestClient, v2: &Output) -> Toplevel {
    let b = h.state.usable_area(Some(v2));
    let t = open(h, c, 540, 500, (b.x + 100, b.y + 100));
    h.state.set_maximized(t.id, true);
    h.roundtrip(c);
    assert_maximized_on(h, t, v2);
    t
}

fn project(h: &mut Harness, c: &mut TestClient, p: repriseconf::projection::Projection) {
    h.state.project(p);
    h.dispatch();
    h.roundtrip(c);
}

#[test]
fn a_maximized_window_stays_maximized_on_its_screen_when_the_screens_swap_sides() {
    let (mut h, mut c, a, b) = two_at(((0, 0), 1.0), ((1920, 0), 1.5));
    let t = open(&mut h, &mut c, 540, 500, (100, 100));
    h.state.set_maximized(t.id, true);
    h.roundtrip(&mut c);
    for (v1, v2) in [((960, 0), (0, 0)), ((0, 0), (1920, 0))] {
        assert!(h.state.apply_head(&b, &put(v2, 1.5)));
        assert!(h.state.apply_head(&a, &put(v1, 1.0)));
        h.state.update_layout();
        h.roundtrip(&mut c);
        assert_eq!(h.state.layout_box(Some(&a)).x, v1.0, "V-1 moved");
        assert_maximized_on(&h, t, &a);
        assert_settled(&mut h, &mut c);
    }
}

#[test]
fn a_maximized_window_is_drawn_on_its_screen_when_screens_of_one_size_swap_sides() {
    let mut h = Harness::new();
    let a = h.head("V-1", 1920, 1080);
    let b = h.head("V-2", 1920, 1080);
    let mut c = h.connect();
    assert!(h.state.apply_head(&a, &put((0, 0), 1.0)));
    assert!(h.state.apply_head(&b, &put((1920, 0), 1.0)));
    h.state.update_layout();
    h.roundtrip(&mut c);
    let t = maximized_on_v2(&mut h, &mut c, &b);
    assert!(h.state.apply_head(&b, &put((0, 0), 1.0)));
    assert!(h.state.apply_head(&a, &put((1920, 0), 1.0)));
    h.state.update_layout();
    h.roundtrip(&mut c);
    assert_maximized_on(&h, t, &b);
    let win = h.state.win(t.id).unwrap();
    assert_eq!(
        h.state.scene.position(win.tree),
        Some((win.x, win.y).into()),
        "the frame is drawn at V-2's work area origin"
    );
    assert_settled(&mut h, &mut c);
}

#[test]
fn a_maximized_window_fills_its_screen_after_duplicate_only_2_and_extend() {
    use repriseconf::projection::Projection;
    let (mut h, mut c, _, b) = two_at(((0, 0), 2.0), ((960, 0), 1.25));
    let t = maximized_on_v2(&mut h, &mut c, &b);
    for p in [
        Projection::Duplicate,
        Projection::Only(1),
        Projection::Extend,
    ] {
        project(&mut h, &mut c, p);
    }
    assert_maximized_on(&h, t, &b);
    assert_settled(&mut h, &mut c);
}

#[test]
fn a_maximized_window_goes_back_maximized_to_its_screen_plugged_in_again() {
    let (mut h, mut c, a, b) = two_at(((0, 0), 1.0), ((1920, 0), 1.5));
    let t = maximized_on_v2(&mut h, &mut c, &b);
    h.pointer_to(500.0, 500.0);
    let off = crate::output::HeadRequest {
        enabled: false,
        ..put((1920, 0), 1.5)
    };
    assert!(h.state.apply_head(&b, &off));
    h.state.update_layout();
    h.roundtrip(&mut c);
    assert_maximized_on(&h, t, &a);
    assert!(h.state.apply_head(&b, &put((1920, 0), 1.5)));
    h.state.update_layout();
    // A second pass before the client answers the first, as a work area settling runs.
    h.state.refit_maximized();
    h.roundtrip(&mut c);
    assert_maximized_on(&h, t, &b);
    assert_settled(&mut h, &mut c);
}

#[test]
fn a_window_gathered_by_only_1_onto_a_taken_spot_stays_inside_the_work_area() {
    use repriseconf::projection::Projection;
    let (mut h, mut c, a, b) = two_at(((0, 0), 2.0), ((960, 0), 1.25));
    let area = h.state.usable_area(Some(&a));
    let probe = open(&mut h, &mut c, 100, 100, (area.x, area.y));
    let f = frame(&h, probe);
    let client = (area.width - (f.width - 100), area.height - (f.height - 100));
    h.resize_self(&mut c, probe, client.0, client.1);
    h.roundtrip(&mut c);
    assert_eq!(frame(&h, probe), area, "a window fills V-1's work area");
    let v2 = h.state.usable_area(Some(&b));
    let t = open(&mut h, &mut c, client.0, client.1, (v2.x + 40, v2.y + 40));
    h.pointer_to(100.0, 100.0);
    project(&mut h, &mut c, Projection::Only(0));
    assert_eq!(frame(&h, t), area, "inside V-1's work area");
    assert_settled(&mut h, &mut c);
}

/// A window opened on V-2 at 150% whose client draws 1300x800 at least, larger than the work
/// area.
fn opened_large(h: &mut Harness, c: &mut TestClient) -> Toplevel {
    opened_at_least(h, c, (1300, 800))
}

/// A window whose client draws `size` at least, from its first commit.
fn opened_at_least(h: &mut Harness, c: &mut TestClient, size: (i32, i32)) -> Toplevel {
    let t = h.open_toplevel(c, "test.app", |t| t.set_min_size(size.0, size.1));
    h.roundtrip(c);
    h.resize_self(c, t, size.0, size.1);
    c.side.shells[t.shell].floor = size;
    h.roundtrip(c);
    t
}

#[test]
fn a_window_that_opened_larger_than_its_work_area_keeps_its_top_left_corner_at_a_scale_change() {
    let (mut h, mut c) = glass_two();
    reload(&mut h, &mut c, &v2_scale("1.5"));
    h.pointer_to(2400.0, 300.0);
    let t = opened_large(&mut h, &mut c);
    let opened = frame(&h, t);
    let area = h.state.usable_area(Some(&output(&h, "V-2")));
    assert_eq!(
        (opened.x, opened.y),
        (area.x, area.y),
        "opened at its top left"
    );
    reload(&mut h, &mut c, &v2_scale("2"));
    let r = frame(&h, t);
    let area = h.state.usable_area(Some(&output(&h, "V-2")));
    assert!(r.width > area.width, "{r:?} is wider than {area:?}");
    assert_eq!((r.x, r.y), (area.x, area.y), "its top-left corner stays");
    reload(&mut h, &mut c, &v2_scale("1.5"));
    assert_eq!(frame(&h, t), opened, "back where it opened");
}

#[test]
fn two_windows_that_opened_larger_than_their_work_area_stay_a_step_apart_at_a_scale_change() {
    let (mut h, mut c) = glass_two();
    reload(&mut h, &mut c, &v2_scale("1.5"));
    h.pointer_to(2400.0, 300.0);
    let ts = [0, 1].map(|_| opened_large(&mut h, &mut c));
    let step = h.state.config.theme.metrics.cascade_step;
    let opened = ts.map(|t| frame(&h, t));
    let area = h.state.usable_area(Some(&output(&h, "V-2")));
    assert_eq!(
        opened.map(|r| (r.x, r.y)),
        [(area.x, area.y), (area.x, area.y + step)],
        "the second opened a step down"
    );
    reload(&mut h, &mut c, &v2_scale("2"));
    let area = h.state.usable_area(Some(&output(&h, "V-2")));
    assert_eq!(
        ts.map(|t| (frame(&h, t).x, frame(&h, t).y)),
        [(area.x, area.y), (area.x, area.y + step)],
        "each keeps its left edge on V-2, a step apart"
    );
    reload(&mut h, &mut c, &v2_scale("1.5"));
    assert_eq!(ts.map(|t| frame(&h, t)), opened, "back where they opened");
}

/// Two windows opened on V-2 at 150% with clients of at least `size`, a step apart at their
/// area's top left, keep those places at 200% and back at 150%.
fn two_opened_at_least_stay_a_step_apart(size: (i32, i32)) {
    let (mut h, mut c) = glass_two();
    reload(&mut h, &mut c, &v2_scale("1.5"));
    h.pointer_to(2400.0, 300.0);
    let ts = [0, 1].map(|_| opened_at_least(&mut h, &mut c, size));
    let step = h.state.config.theme.metrics.cascade_step;
    let opened = ts.map(|t| frame(&h, t));
    let area = h.state.usable_area(Some(&output(&h, "V-2")));
    assert_eq!(
        opened.map(|r| (r.x, r.y)),
        [(area.x, area.y), (area.x, area.y + step)],
        "the second opened a step down"
    );
    reload(&mut h, &mut c, &v2_scale("2"));
    let area = h.state.usable_area(Some(&output(&h, "V-2")));
    assert_eq!(
        ts.map(|t| (frame(&h, t).x, frame(&h, t).y)),
        [(area.x, area.y), (area.x, area.y + step)],
        "each keeps its left edge on V-2, a step apart"
    );
    reload(&mut h, &mut c, &v2_scale("1.5"));
    assert_eq!(ts.map(|t| frame(&h, t)), opened, "back where they opened");
}

#[test]
fn two_windows_whose_centres_leave_the_screen_at_a_scale_change_stay_a_step_apart() {
    two_opened_at_least_stay_a_step_apart((1500, 800));
}

#[test]
fn two_windows_that_opened_with_their_centres_off_the_screen_stay_a_step_apart() {
    two_opened_at_least_stay_a_step_apart((2000, 800));
}

#[test]
fn a_window_snap_assist_fills_from_across_the_seam_hears_its_own_screens_bounds() {
    let pin = "[[outputs]]\nname = \"V-1\"\nposition = [0, 0]\nscale = 1.5\n\
               [[outputs]]\nname = \"V-2\"\nposition = [1280, 0]\n";
    let (mut h, mut c) = glass_two();
    reload(&mut h, &mut c, pin);
    // As wide as V-1, so its old size at the right half's origin is centred on V-2.
    let b = open(&mut h, &mut c, 1264, 480, (0, 56));
    let a = open(&mut h, &mut c, 400, 300, (100, 200));
    h.state.focus_window(a.id);
    h.state.key_snap(crate::snap::Dir::Left);
    h.roundtrip(&mut c);
    assert!(h.state.snap_assist_open(), "snap assist offers b");
    let v = h.state.overview.view.as_ref().unwrap();
    let i = v.windows.iter().position(|&w| w == b.id).unwrap();
    let heard = c.side.shells[b.shell].heard.len();
    h.state.overview_activate(i);
    h.roundtrip(&mut c);
    h.roundtrip(&mut c);
    let zone = frame(&h, b);
    let area = h.state.usable_area(Some(&output(&h, "V-1")));
    assert_eq!(
        (zone.x, zone.y, zone.height),
        (area.x + area.width / 2, area.y, area.height),
        "b fills V-1's right half"
    );
    let m = &h.state.config.theme.metrics;
    let chrome = h.state.win(b.id).unwrap().chrome();
    let bounds = crate::window::area_client(m, area, chrome);
    let shell = &c.side.shells[b.shell];
    assert_eq!(shell.bounds, bounds, "b's bounds are V-1's");
    assert!(
        shell.heard[heard..].iter().all(|&h| h == bounds),
        "b hears no other screen's bounds on its way to the zone: {:?}",
        &shell.heard[heard..]
    );
    for scale in ["1.25", "1"] {
        reload(&mut h, &mut c, &format!("{pin}scale = {scale}\n"));
        assert_eq!(frame(&h, b), zone, "b keeps its zone with V-2 at {scale}");
    }
}
