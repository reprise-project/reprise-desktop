use smithay::output::Output;

use crate::harness::{Harness, LockScreen, TestClient, Toplevel};
use crate::raster::Rect;
use crate::snap::ZoneLayout;
use crate::window::WindowId;

fn remotes(h: &Harness) -> Vec<Output> {
    crate::virtualout::remote_outputs(&h.state)
}

fn frame(h: &Harness, w: WindowId) -> Rect {
    h.state.win(w).expect("the window").frame_rect()
}

fn centre_on(r: Rect, b: Rect) -> bool {
    b.contains(r.x + r.width / 2, r.y + r.height / 2)
}

/// `r`'s top-left as fractions of `area`.
fn rel(r: Rect, area: Rect) -> (f64, f64) {
    (
        f64::from(r.x - area.x) / f64::from(area.width),
        f64::from(r.y - area.y) / f64::from(area.height),
    )
}

fn near(a: (f64, f64), b: (f64, f64), area: Rect) {
    let px = ((a.0 - b.0) * f64::from(area.width)).abs();
    let py = ((a.1 - b.1) * f64::from(area.height)).abs();
    assert!(px <= 1.0 && py <= 1.0, "{a:?} is {b:?} of {area:?}");
}

/// The point at fractions `f` of `area`.
fn at(area: Rect, f: (f64, f64)) -> (i32, i32) {
    (
        area.x + (f.0 * f64::from(area.width)) as i32,
        area.y + (f.1 * f64::from(area.height)) as i32,
    )
}

fn area(h: &Harness, o: &Output) -> Rect {
    h.state.usable_area(Some(o))
}

fn place(h: &mut Harness, c: &mut TestClient, t: Toplevel, o: &Output, f: (f64, f64)) {
    let (x, y) = at(area(h, o), f);
    h.state.move_to(t.id, x, y);
    h.roundtrip(c);
}

struct Session {
    portal: TestClient,
    lock: LockScreen,
}

fn begin(h: &mut Harness, layout: &[(i32, i32, i32, i32, u32)]) -> Session {
    let mut portal = h.connect_portal();
    let lock = portal.lock_screen();
    lock.set_layout(layout);
    h.roundtrip(&mut portal);
    Session { portal, lock }
}

fn end(h: &mut Harness, mut s: Session, c: &mut TestClient) {
    s.lock.object.destroy();
    h.roundtrip(&mut s.portal);
    h.roundtrip(c);
}

#[test]
fn lock_mode_moves_each_window_to_the_same_relative_place_on_a_remote_screen() {
    let mut h = Harness::new();
    let edp = h.output("eDP-1", 1920, 1080);
    let dp = h.output("DP-2", 1280, 1024);
    let mut c = h.connect();
    let a = h.map_toplevel(&mut c, "a", 400, 300);
    place(&mut h, &mut c, a, &edp, (0.25, 0.25));
    let b = h.map_toplevel(&mut c, "b", 300, 200);
    place(&mut h, &mut c, b, &dp, (0.5, 0.1));
    let hidden = h.map_toplevel(&mut c, "hidden", 300, 200);
    place(&mut h, &mut c, hidden, &edp, (0.6, 0.5));
    h.state.set_minimized(hidden.id, true);
    let away = h.map_toplevel(&mut c, "away", 300, 200);
    place(&mut h, &mut c, away, &dp, (0.2, 0.6));
    h.state.win_mut(away.id).expect("the window").desktop = 1;
    let before = |h: &Harness, t: Toplevel, o: &Output| rel(frame(h, t.id), area(h, o));
    let (ra, rb) = (before(&h, a, &edp), before(&h, b, &dp));
    let width = frame(&h, a.id).width;
    let (rh, rw) = (before(&h, hidden, &edp), before(&h, away, &dp));
    let s = begin(
        &mut h,
        &[(0, 0, 2560, 1440, 100), (2560, 0, 1920, 1080, 100)],
    );
    h.roundtrip(&mut c);
    let r = remotes(&h);
    let on = |h: &Harness, t: Toplevel, o: &Output, f: (f64, f64)| {
        let fr = frame(h, t.id);
        assert!(
            centre_on(fr, h.state.layout_box(Some(o))),
            "{fr:?} on {}",
            o.name()
        );
        near(rel(fr, area(h, o)), f, area(h, o));
    };
    on(&h, a, &r[0], ra);
    on(&h, b, &r[1], rb);
    on(&h, hidden, &r[0], rh);
    on(&h, away, &r[1], rw);
    assert_eq!(frame(&h, a.id).width, width, "the size stays");
    near(ra, (0.25, 0.25), area(&h, &r[0]));
    end(&mut h, s, &mut c);
}

#[test]
fn screens_past_the_remote_count_send_their_windows_to_the_remote_primary() {
    let mut h = Harness::new();
    h.output("eDP-1", 1920, 1080);
    let dp = h.output("DP-2", 1280, 1024);
    let mut c = h.connect();
    let b = h.map_toplevel(&mut c, "b", 300, 200);
    place(&mut h, &mut c, b, &dp, (0.5, 0.5));
    let _s = begin(&mut h, &[(0, 0, 1920, 1080, 100)]);
    h.roundtrip(&mut c);
    let r = remotes(&h);
    let f = frame(&h, b.id);
    assert!(centre_on(f, h.state.layout_box(Some(&r[0]))), "{f:?}");
    near(rel(f, area(&h, &r[0])), (0.5, 0.5), area(&h, &r[0]));
}

fn halves() -> ZoneLayout {
    ZoneLayout::parse("1|1").expect("a layout")
}

#[test]
fn leaving_lock_mode_brings_each_window_back_where_it_was() {
    let mut h = Harness::new();
    let edp = h.output("eDP-1", 1920, 1080);
    let dp = h.output("DP-2", 1280, 1024);
    let mut c = h.connect();
    let normal = h.map_toplevel(&mut c, "normal", 500, 400);
    place(&mut h, &mut c, normal, &dp, (0.3, 0.2));
    let max = h.map_toplevel(&mut c, "max", 500, 400);
    place(&mut h, &mut c, max, &edp, (0.1, 0.1));
    h.state.set_maximized(max.id, true);
    let full = h.map_toplevel(&mut c, "full", 500, 400);
    place(&mut h, &mut c, full, &dp, (0.2, 0.4));
    h.state.set_fullscreen(full.id, true);
    let zoned = h.map_toplevel(&mut c, "zoned", 500, 400);
    let d = area(&h, &dp);
    let zone = Rect::new(d.x + d.width / 2, d.y, d.width / 2, d.height);
    h.state.snap_to_zone(zoned.id, zone);
    let left = h.map_toplevel(&mut c, "left", 500, 400);
    let right = h.map_toplevel(&mut c, "right", 500, 400);
    h.state.apply_layout(&edp, halves(), false, left.id, 0);
    h.state.apply_layout(&edp, halves(), false, right.id, 1);
    h.roundtrip(&mut c);
    assert!(h.state.wm.snap.shares_group(left.id, right.id));
    let ws = [normal, max, full, zoned, left, right].map(|t| t.id);
    let kept = |h: &Harness| {
        ws.map(|w| {
            let win = h.state.win(w).expect("the window");
            (
                win.frame_rect(),
                win.saved,
                win.saved_fullscreen,
                win.snapped,
            )
        })
    };
    let home = kept(&h);

    let s = begin(&mut h, &[(0, 0, 2560, 1440, 100)]);
    h.roundtrip(&mut c);
    let r = remotes(&h)[0].clone();
    let rbox = h.state.layout_box(Some(&r));
    for w in ws {
        assert!(
            centre_on(frame(&h, w), rbox),
            "{:?} is on the remote",
            frame(&h, w)
        );
    }
    assert_eq!(frame(&h, max.id), area(&h, &r), "maximized on the remote");
    assert_eq!(frame(&h, full.id), rbox, "full screen on the remote");
    let ra = area(&h, &r);
    assert_eq!(
        frame(&h, left.id),
        Rect::new(ra.x, ra.y, ra.width / 2, ra.height),
        "the left zone of the remote"
    );
    assert!(h.state.wm.snap.shares_group(left.id, right.id));
    assert_eq!(
        frame(&h, zoned.id),
        Rect::new(ra.x + ra.width / 2, ra.y, ra.width / 2, ra.height),
        "the same zone of the remote"
    );
    assert!(h.state.win(max.id).is_some_and(|w| w.maximized));

    end(&mut h, s, &mut c);
    assert_eq!(kept(&h), home);
    assert!(h.state.win(max.id).is_some_and(|w| w.maximized));
    assert!(h.state.win(full.id).is_some_and(|w| w.fullscreen));
    assert!(h.state.wm.snap.shares_group(left.id, right.id));
    for w in ws {
        assert!(
            h.state.win(w).is_some_and(|w| w.home.is_none()),
            "homes are spent"
        );
    }
}

#[test]
fn resizing_the_remote_screen_keeps_windows_in_their_relative_place() {
    let mut h = Harness::new();
    h.output("eDP-1", 1920, 1080);
    let mut c = h.connect();
    let a = h.map_toplevel(&mut c, "a", 400, 300);
    let b = h.map_toplevel(&mut c, "b", 400, 300);
    let max = h.map_toplevel(&mut c, "max", 400, 300);
    let mut s = begin(
        &mut h,
        &[(0, 0, 1920, 1080, 100), (1920, 0, 1920, 1080, 100)],
    );
    let r = remotes(&h);
    let to = |h: &mut Harness, c: &mut TestClient, t: Toplevel, o: &Output, f: (f64, f64)| {
        let (x, y) = at(h.state.layout_box(Some(o)), f);
        h.state.move_to(t.id, x, y);
        h.roundtrip(c);
    };
    to(&mut h, &mut c, a, &r[0], (0.25, 0.25));
    to(&mut h, &mut c, b, &r[1], (0.5, 0.125));
    to(&mut h, &mut c, max, &r[1], (0.25, 0.25));
    h.state.set_maximized(max.id, true);
    h.roundtrip(&mut c);
    let rels = |h: &Harness| {
        let areas = [0, 1].map(|i| area(h, &r[i]));
        (
            rel(frame(h, a.id), areas[0]),
            rel(frame(h, b.id), areas[1]),
            areas,
        )
    };
    let (ra, rb, _) = rels(&h);
    for (w0, h0, w1, h1) in [
        (2560, 1440, 1920, 1080),
        (1280, 720, 1920, 1080),
        (2560, 1440, 2560, 1440),
        (1920, 1080, 1280, 1024),
    ] {
        s.lock
            .set_layout(&[(0, 0, w0, h0, 100), (w0, 0, w1, h1, 100)]);
        h.roundtrip(&mut s.portal);
        h.roundtrip(&mut c);
        let boxes = [0, 1].map(|i| h.state.layout_box(Some(&r[i])));
        assert_eq!(boxes[0].width, w0, "the remote screen took the new size");
        let (a1, b1, areas) = rels(&h);
        near(a1, ra, areas[0]);
        near(b1, rb, areas[1]);
        assert_eq!(
            frame(&h, max.id),
            area(&h, &r[1]),
            "maximized on its own screen"
        );
    }
}

#[test]
fn resizing_the_remote_screen_keeps_a_zoned_window_filling_its_zone() {
    let mut h = Harness::new();
    h.output("eDP-1", 1920, 1080);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "zoned", 400, 300);
    let mut s = begin(&mut h, &[(0, 0, 1920, 1080, 100)]);
    let r = remotes(&h)[0].clone();
    let right = |a: Rect| Rect::new(a.x + a.width / 2, a.y, a.width / 2, a.height);
    h.state.snap_to_zone(t.id, right(area(&h, &r)));
    h.roundtrip(&mut c);
    s.lock.set_layout(&[(0, 0, 2560, 1440, 100)]);
    h.roundtrip(&mut s.portal);
    h.roundtrip(&mut c);
    assert_eq!(
        frame(&h, t.id),
        right(area(&h, &r)),
        "the right half of the remote's work area"
    );
}

#[test]
fn a_remote_screen_going_away_keeps_its_maximized_window_on_the_remote_side_and_its_home() {
    let mut h = Harness::new();
    h.output("eDP-1", 1920, 1080);
    let dp = h.output("DP-2", 1280, 1024);
    let mut c = h.connect();
    let max = h.map_toplevel(&mut c, "max", 500, 400);
    place(&mut h, &mut c, max, &dp, (0.1, 0.1));
    h.state.set_maximized(max.id, true);
    let normal = h.map_toplevel(&mut c, "normal", 300, 200);
    place(&mut h, &mut c, normal, &dp, (0.25, 0.25));
    let mut s = begin(
        &mut h,
        &[(0, 0, 1920, 1080, 100), (1920, 0, 2560, 1440, 100)],
    );
    h.roundtrip(&mut c);
    let r = remotes(&h);
    assert_eq!(frame(&h, max.id), area(&h, &r[1]), "maximized on REMOTE-2");
    let on_second = rel(frame(&h, normal.id), area(&h, &r[1]));
    s.lock.set_layout(&[(0, 0, 1920, 1080, 100)]);
    h.roundtrip(&mut s.portal);
    h.roundtrip(&mut c);
    assert_eq!(
        frame(&h, max.id),
        area(&h, &r[0]),
        "maximized on the remote primary"
    );
    let win = h.state.win(max.id).expect("the window");
    assert!(
        win.maximized && win.home.is_some(),
        "still maximized, its home kept"
    );
    let first = area(&h, &r[0]);
    near(rel(frame(&h, normal.id), first), on_second, first);
    end(&mut h, s, &mut c);
    assert_eq!(frame(&h, max.id), area(&h, &dp), "maximized on DP-2 again");
    near(
        rel(frame(&h, normal.id), area(&h, &dp)),
        (0.25, 0.25),
        area(&h, &dp),
    );
}

#[test]
fn lock_mode_keeps_the_last_session_and_writes_no_open_here_rule() {
    let mut h = Harness::new();
    h.output("eDP-1", 1920, 1080);
    h.state.config.session.restore = true;
    h.state.app_index = vec![
        reprisefs::apps::parse_desktop(
            "[Desktop Entry]\nType=Application\nName=app\nExec=app\n",
            &"app.desktop".parse().unwrap(),
        )
        .expect("an entry"),
    ];
    let _s = begin(&mut h, &[(0, 0, 1920, 1080, 100)]);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "app", 400, 300);
    crate::session::save(&mut h.state);
    assert!(
        h.state.session.apps.is_empty(),
        "{:?}",
        h.state.session.apps
    );
    assert_eq!(
        h.state.open_here_state(t.id),
        crate::winmenu::OpenHereState::Greyed
    );
    h.state.toggle_open_here(t.id);
    assert!(!crate::windowrules::has_open_here(
        &h.state.config.window_rules,
        "app"
    ));
}

#[test]
fn a_window_on_a_remote_screen_moves_below_a_taskbar_moved_to_the_top() {
    let mut h = Harness::new();
    h.output("eDP-1", 1920, 1080);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "a", 400, 300);
    let _s = begin(&mut h, &[(0, 0, 1920, 1080, 100)]);
    let r = remotes(&h);
    let b = h.state.layout_box(Some(&r[0]));
    h.state.move_to(t.id, b.x + 100, b.y);
    h.roundtrip(&mut c);
    let top = crate::config::Config::parse("[taskbar]\nposition = \"top\"\n").unwrap();
    crate::configwatch::reload(&mut h.state, top);
    h.roundtrip(&mut c);
    let a = area(&h, &r[0]);
    assert!(a.y > b.y, "the remote screen's bar went to the top: {a:?}");
    assert_eq!(frame(&h, t.id).y, a.y, "the window moved below it");
}

#[test]
fn a_window_on_a_remote_screen_moves_below_a_panel_that_reserves_its_top() {
    let mut h = Harness::new();
    h.output("eDP-1", 1920, 1080);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "a", 400, 300);
    let _s = begin(&mut h, &[(0, 0, 1920, 1080, 100)]);
    let r = remotes(&h);
    let b = h.state.layout_box(Some(&r[0]));
    h.state.move_to(t.id, b.x + 100, b.y);
    h.roundtrip(&mut c);
    h.remote_pointer_to(f64::from(b.x + 960), f64::from(b.y + 540));
    h.map_reserving_panel(&mut c, 40);
    h.roundtrip(&mut c);
    let a = area(&h, &r[0]);
    assert_eq!(
        a.y,
        b.y + 40,
        "the panel reserves the remote screen's top 40 px"
    );
    assert_eq!(frame(&h, t.id).y, a.y, "the window moved below it");
}

/// The client resizes the one Remote output to `w`x`h`.
fn resize_remote(h: &mut Harness, s: &mut Session, c: &mut TestClient, (w, ht): (i32, i32)) {
    s.lock.set_layout(&[(0, 0, w, ht, 100)]);
    h.roundtrip(&mut s.portal);
    h.roundtrip(c);
}

#[test]
fn resizing_the_remote_screen_keeps_a_window_in_the_taskbar_corner() {
    let mut h = Harness::new();
    h.output("eDP-1", 1920, 1080);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "a", 400, 300);
    let mut s = begin(&mut h, &[(0, 0, 1600, 1000, 100)]);
    let r = remotes(&h)[0].clone();
    let a = area(&h, &r);
    assert!(
        a.bottom() < h.state.layout_box(Some(&r)).bottom(),
        "a bottom taskbar"
    );
    let f = frame(&h, t.id);
    h.state
        .move_to(t.id, a.right() - f.width, a.bottom() - f.height);
    h.roundtrip(&mut c);
    let put = frame(&h, t.id);
    for size in [(1280, 720), (1920, 1080), (1024, 768)] {
        resize_remote(&mut h, &mut s, &mut c, size);
        let a = area(&h, &r);
        assert_eq!(a.width, size.0, "the remote screen took the new size");
        let f = frame(&h, t.id);
        assert_eq!(
            (f.right(), f.bottom()),
            (a.right(), a.bottom()),
            "at {size:?} the window rests on the taskbar at the right edge"
        );
    }
    resize_remote(&mut h, &mut s, &mut c, (1600, 1000));
    assert_eq!(frame(&h, t.id), put, "back at its first place");
}

#[test]
fn shrinking_and_growing_the_remote_screen_puts_a_window_the_shrink_pressed_onto_the_taskbar_back()
{
    let mut h = Harness::new();
    h.output("eDP-1", 1920, 1080);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "a", 400, 300);
    let mut s = begin(&mut h, &[(0, 0, 1920, 1080, 100)]);
    let r = remotes(&h)[0].clone();
    let a = area(&h, &r);
    let f = frame(&h, t.id);
    h.state
        .move_to(t.id, a.x + 600, a.bottom() - f.height - 100);
    h.roundtrip(&mut c);
    let put = frame(&h, t.id);
    resize_remote(&mut h, &mut s, &mut c, (1280, 720));
    assert_eq!(
        frame(&h, t.id).bottom(),
        area(&h, &r).bottom(),
        "the shrink pressed the window onto the taskbar"
    );
    resize_remote(&mut h, &mut s, &mut c, (1920, 1080));
    assert_eq!(
        frame(&h, t.id),
        put,
        "grown back, the window is 100 px above the taskbar again"
    );
}

#[test]
fn shrinking_and_growing_the_remote_screen_keeps_windows_against_a_top_panel_and_the_taskbar() {
    let mut h = Harness::new();
    h.output("eDP-1", 1920, 1080);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "a", 400, 300);
    let u = h.map_toplevel(&mut c, "b", 400, 300);
    let (mut s, r, _bar) = below_a_panel(&mut h, &mut c, t);
    let a = area(&h, &r);
    let f = frame(&h, u.id);
    h.state.move_to(u.id, a.x + 200, a.bottom() - f.height);
    h.roundtrip(&mut c);
    let put = [t, u].map(|w| frame(&h, w.id));
    resize_remote(&mut h, &mut s, &mut c, (1280, 720));
    let a = area(&h, &r);
    assert_eq!(a.width, 1280, "the remote screen took the new size");
    assert_eq!(frame(&h, t.id).y, a.y, "a still rests below the panel");
    assert_eq!(
        frame(&h, u.id).bottom(),
        a.bottom(),
        "b still rests on the taskbar"
    );
    resize_remote(&mut h, &mut s, &mut c, (1920, 1080));
    assert_eq!(
        [t, u].map(|w| frame(&h, w.id)),
        put,
        "grown back, a rests below the panel and b on the taskbar"
    );
}

#[test]
fn shrinking_and_growing_the_remote_screen_keeps_a_window_in_the_middle_at_its_relative_place() {
    let mut h = Harness::new();
    h.output("eDP-1", 1920, 1080);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "a", 400, 300);
    let mut s = begin(&mut h, &[(0, 0, 1920, 1080, 100)]);
    let r = remotes(&h)[0].clone();
    place(&mut h, &mut c, t, &r, (0.4, 0.4));
    let put = frame(&h, t.id);
    let was = rel(put, area(&h, &r));
    resize_remote(&mut h, &mut s, &mut c, (1280, 720));
    let a = area(&h, &r);
    assert_eq!(a.width, 1280, "the remote screen took the new size");
    near(rel(frame(&h, t.id), a), was, a);
    resize_remote(&mut h, &mut s, &mut c, (1920, 1080));
    let a = area(&h, &r);
    near(rel(frame(&h, t.id), a), was, a);
}

#[test]
fn a_window_maximized_on_the_taskbar_restores_onto_it_after_a_shrink_and_a_grow() {
    let mut h = Harness::new();
    h.output("eDP-1", 1920, 1080);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "a", 400, 300);
    let mut s = begin(&mut h, &[(0, 0, 1920, 1080, 100)]);
    let r = remotes(&h)[0].clone();
    let a = area(&h, &r);
    let f = frame(&h, t.id);
    h.state.move_to(t.id, a.x + 600, a.bottom() - f.height);
    h.roundtrip(&mut c);
    let put = frame(&h, t.id);
    h.state.set_maximized(t.id, true);
    h.roundtrip(&mut c);
    resize_remote(&mut h, &mut s, &mut c, (1280, 720));
    resize_remote(&mut h, &mut s, &mut c, (1920, 1080));
    h.state.set_maximized(t.id, false);
    h.roundtrip(&mut c);
    assert_eq!(
        frame(&h, t.id),
        put,
        "restored onto the taskbar at its place"
    );
}

#[test]
fn a_maximized_window_restores_to_its_place_above_the_taskbar_after_a_shrink_and_a_grow() {
    let mut h = Harness::new();
    h.output("eDP-1", 1920, 1080);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "a", 400, 300);
    let mut s = begin(&mut h, &[(0, 0, 1920, 1080, 100)]);
    let r = remotes(&h)[0].clone();
    let a = area(&h, &r);
    let f = frame(&h, t.id);
    h.state
        .move_to(t.id, a.x + 600, a.bottom() - f.height - 100);
    h.roundtrip(&mut c);
    let put = frame(&h, t.id);
    h.state.set_maximized(t.id, true);
    h.roundtrip(&mut c);
    resize_remote(&mut h, &mut s, &mut c, (1280, 720));
    let saved = h
        .state
        .win(t.id)
        .and_then(|w| w.saved)
        .expect("a restore rect");
    assert_eq!(
        saved.bottom(),
        area(&h, &r).bottom(),
        "the shrink pressed the restore rect onto the taskbar"
    );
    resize_remote(&mut h, &mut s, &mut c, (1920, 1080));
    h.state.set_maximized(t.id, false);
    h.roundtrip(&mut c);
    assert_eq!(
        frame(&h, t.id),
        put,
        "restored 100 px above the taskbar at its place"
    );
}

#[test]
fn a_shrink_cuts_a_window_too_large_for_the_remote_screen_and_a_grow_gives_its_size_back() {
    let mut h = Harness::new();
    h.output("eDP-1", 1920, 1080);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "a", 1000, 800);
    let mut s = begin(&mut h, &[(0, 0, 1920, 1080, 100)]);
    let r = remotes(&h)[0].clone();
    let a = area(&h, &r);
    h.state.move_to(t.id, a.x, a.y);
    h.roundtrip(&mut c);
    let put = frame(&h, t.id);
    resize_remote(&mut h, &mut s, &mut c, (1280, 720));
    h.roundtrip(&mut c);
    let a = area(&h, &r);
    let f = frame(&h, t.id);
    assert!(
        a.contains(f.x, f.y) && f.bottom() <= a.bottom() && f.right() <= a.right(),
        "{f:?} cut to fit {a:?}"
    );
    resize_remote(&mut h, &mut s, &mut c, (1920, 1080));
    h.roundtrip(&mut c);
    assert_eq!(frame(&h, t.id), put, "its place and size back");
}

#[test]
fn a_tab_shown_after_its_group_moved_stays_with_the_group_through_a_resize() {
    let mut h = Harness::new();
    h.output("eDP-1", 1920, 1080);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "a", 400, 300);
    let u = h.map_toplevel(&mut c, "b", 400, 300);
    let mut s = begin(&mut h, &[(0, 0, 1920, 1080, 100)]);
    let r = remotes(&h)[0].clone();
    h.state.join_tabs(t.id, u.id, 1, false);
    h.roundtrip(&mut c);
    h.state.select_tab(u.id);
    h.roundtrip(&mut c);
    assert!(h.state.tabs.groups.is_hidden(t.id), "a is the hidden tab");
    let a = area(&h, &r);
    let f = frame(&h, u.id);
    h.state
        .move_to(u.id, a.x + 600, a.bottom() - f.height - 100);
    h.roundtrip(&mut c);
    resize_remote(&mut h, &mut s, &mut c, (1280, 720));
    let a = area(&h, &r);
    h.state.move_to(u.id, a.x, a.y);
    h.state.user_placed(u.id);
    h.roundtrip(&mut c);
    h.state.select_tab(t.id);
    h.roundtrip(&mut c);
    let g = frame(&h, t.id);
    assert_eq!(
        (g.x, g.y),
        (a.x, a.y),
        "the shown tab is where the group went"
    );
    resize_remote(&mut h, &mut s, &mut c, (1024, 768));
    let a = area(&h, &r);
    let g = frame(&h, t.id);
    assert_eq!(
        (g.x, g.y),
        (a.x, a.y),
        "the shown tab stays at the group's corner"
    );
}

#[test]
fn a_resize_moves_a_hidden_tab_with_its_shown_tab_once() {
    let mut h = Harness::new();
    h.output("eDP-1", 1920, 1080);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "a", 400, 300);
    let u = h.map_toplevel(&mut c, "b", 400, 300);
    let mut s = begin(&mut h, &[(0, 0, 1920, 1080, 100)]);
    let r = remotes(&h)[0].clone();
    h.state.join_tabs(t.id, u.id, 1, false);
    h.roundtrip(&mut c);
    h.state.select_tab(t.id);
    h.roundtrip(&mut c);
    assert!(h.state.tabs.groups.is_hidden(u.id), "b is the hidden tab");
    let a = area(&h, &r);
    let f = frame(&h, t.id);
    h.state.move_to(t.id, a.x + 600, a.bottom() - f.height);
    h.roundtrip(&mut c);
    resize_remote(&mut h, &mut s, &mut c, (1280, 720));
    let (g, b) = (frame(&h, t.id), frame(&h, u.id));
    assert_eq!(
        g.bottom(),
        area(&h, &r).bottom(),
        "the shown tab rests on the taskbar"
    );
    assert_eq!(
        (b.x, b.y),
        (g.x, g.y),
        "the hidden tab is at the shown tab's place"
    );
}

/// Tabs `a` and `b` on the one 1920x1080 Remote output, `a` shown 100 px above the taskbar at
/// the frame returned.
fn group_above_the_taskbar(h: &mut Harness) -> (TestClient, Session, Output, [Toplevel; 2], Rect) {
    h.output("eDP-1", 1920, 1080);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "a", 400, 300);
    let u = h.map_toplevel(&mut c, "b", 400, 300);
    let s = begin(h, &[(0, 0, 1920, 1080, 100)]);
    let r = remotes(h)[0].clone();
    h.state.join_tabs(u.id, t.id, 1, false);
    h.roundtrip(&mut c);
    h.state.select_tab(t.id);
    h.roundtrip(&mut c);
    assert!(h.state.tabs.groups.is_hidden(u.id), "b is the hidden tab");
    let a = area(h, &r);
    let f = frame(h, t.id);
    h.state
        .move_to(t.id, a.x + 600, a.bottom() - f.height - 100);
    h.roundtrip(&mut c);
    let put = frame(h, t.id);
    (c, s, r, [t, u], put)
}

#[test]
fn a_tab_shown_after_a_shrink_pressed_its_group_goes_back_with_the_group_on_a_grow() {
    let mut h = Harness::new();
    let (mut c, mut s, r, [t, u], put) = group_above_the_taskbar(&mut h);
    resize_remote(&mut h, &mut s, &mut c, (1280, 720));
    assert_eq!(
        frame(&h, t.id).bottom(),
        area(&h, &r).bottom(),
        "the shrink pressed the group onto the taskbar"
    );
    h.state.select_tab(u.id);
    h.roundtrip(&mut c);
    resize_remote(&mut h, &mut s, &mut c, (1920, 1080));
    assert_eq!(
        frame(&h, u.id),
        put,
        "grown back, the shown tab is 100 px above the taskbar again"
    );
}

#[test]
fn a_tab_shown_after_a_shrink_restores_to_the_groups_place_above_the_taskbar() {
    let mut h = Harness::new();
    let (mut c, mut s, _, [t, u], put) = group_above_the_taskbar(&mut h);
    h.state.set_maximized(t.id, true);
    h.roundtrip(&mut c);
    resize_remote(&mut h, &mut s, &mut c, (1280, 720));
    h.state.select_tab(u.id);
    h.roundtrip(&mut c);
    resize_remote(&mut h, &mut s, &mut c, (1920, 1080));
    h.state.set_maximized(u.id, false);
    h.roundtrip(&mut c);
    assert_eq!(
        frame(&h, u.id),
        put,
        "restored 100 px above the taskbar at the group's place"
    );
}

#[test]
fn a_window_and_a_restore_rect_pressed_through_ten_sizes_and_freed_go_back_to_their_exact_place() {
    let mut h = Harness::new();
    h.output("eDP-1", 1920, 1080);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "a", 400, 300);
    let m = h.map_toplevel(&mut c, "b", 400, 300);
    let mut s = begin(&mut h, &[(0, 0, 1920, 1080, 100)]);
    let r = remotes(&h)[0].clone();
    let a = area(&h, &r);
    let f = frame(&h, t.id);
    h.state
        .move_to(t.id, a.x + 1101, a.bottom() - f.height - 77);
    h.state.move_to(m.id, a.x + 201, a.bottom() - f.height - 77);
    h.roundtrip(&mut c);
    let put = [t, m].map(|w| frame(&h, w.id));
    h.state.set_maximized(m.id, true);
    h.roundtrip(&mut c);
    for size in [
        (1280, 720),
        (1366, 768),
        (1024, 600),
        (1152, 648),
        (1280, 768),
        (1024, 700),
        (1200, 740),
        (1360, 720),
        (1100, 650),
        (1280, 800),
    ] {
        resize_remote(&mut h, &mut s, &mut c, size);
        assert_eq!(
            frame(&h, t.id).bottom(),
            area(&h, &r).bottom(),
            "at {size:?} the window rests on the taskbar"
        );
    }
    for size in [(1600, 900), (1440, 1000)] {
        resize_remote(&mut h, &mut s, &mut c, size);
        assert!(
            frame(&h, t.id).bottom() < area(&h, &r).bottom(),
            "at {size:?} the window fits above the taskbar"
        );
    }
    resize_remote(&mut h, &mut s, &mut c, (1920, 1080));
    h.state.set_maximized(m.id, false);
    h.roundtrip(&mut c);
    assert_eq!(
        [t, m].map(|w| frame(&h, w.id)),
        put,
        "both 77 px above the taskbar at their places"
    );
}

#[test]
fn a_window_a_shrink_pressed_that_fits_again_at_a_middle_size_goes_back_to_its_exact_place() {
    let mut h = Harness::new();
    h.output("eDP-1", 1920, 1080);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "a", 400, 323);
    let mut s = begin(&mut h, &[(0, 0, 1920, 1080, 100)]);
    let r = remotes(&h)[0].clone();
    let a = area(&h, &r);
    h.state.move_to(t.id, a.x + 601, a.y + 601);
    h.roundtrip(&mut c);
    let put = frame(&h, t.id);
    assert_eq!(put.height, 349, "a 349 px frame");
    resize_remote(&mut h, &mut s, &mut c, (1280, 720));
    assert_eq!(
        frame(&h, t.id).bottom(),
        area(&h, &r).bottom(),
        "the shrink pressed the window onto the taskbar"
    );
    resize_remote(&mut h, &mut s, &mut c, (1600, 900));
    assert!(
        frame(&h, t.id).bottom() < area(&h, &r).bottom(),
        "at 1600x900 the window fits above the taskbar"
    );
    resize_remote(&mut h, &mut s, &mut c, (1920, 1080));
    assert_eq!(frame(&h, t.id), put, "back at y 601");
}

/// `t` on the one 1920x1080 Remote output 100 px above the taskbar, pressed onto it by a shrink
/// to 1280x720 and back at its place after a grow, still keeping the shrink's way.
fn pressed_and_back(h: &mut Harness, c: &mut TestClient, t: Toplevel) -> (Session, Output) {
    let mut s = begin(h, &[(0, 0, 1920, 1080, 100)]);
    let r = remotes(h)[0].clone();
    let a = area(h, &r);
    let f = frame(h, t.id);
    h.state
        .move_to(t.id, a.x + 600, a.bottom() - f.height - 100);
    h.roundtrip(c);
    let put = frame(h, t.id);
    resize_remote(h, &mut s, c, (1280, 720));
    resize_remote(h, &mut s, c, (1920, 1080));
    assert_eq!(frame(h, t.id), put, "back 100 px above the taskbar");
    let way = h.state.win(t.id).and_then(|w| w.way.as_ref());
    assert!(way.is_some_and(|k| k.taken.is_some()), "the way stays");
    (s, r)
}

#[test]
fn a_window_moved_by_hand_after_a_shrink_and_a_grow_comes_back_to_its_new_place() {
    let mut h = Harness::new();
    h.output("eDP-1", 1920, 1080);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "a", 400, 300);
    let (mut s, r) = pressed_and_back(&mut h, &mut c, t);
    let a = area(&h, &r);
    let f = frame(&h, t.id);
    h.state
        .move_to(t.id, a.x + 300, a.bottom() - f.height - 150);
    h.state.user_placed(t.id);
    let way = h.state.win(t.id).and_then(|w| w.way.as_ref());
    assert!(way.is_none(), "the hand's move drops the kept place");
    h.roundtrip(&mut c);
    let moved = frame(&h, t.id);
    resize_remote(&mut h, &mut s, &mut c, (1280, 720));
    assert_eq!(
        frame(&h, t.id).bottom(),
        area(&h, &r).bottom(),
        "the shrink pressed the window onto the taskbar"
    );
    resize_remote(&mut h, &mut s, &mut c, (1920, 1080));
    assert_eq!(
        frame(&h, t.id),
        moved,
        "grown back, the window is 150 px above the taskbar at x 300"
    );
}

#[test]
fn a_window_sized_by_hand_after_a_shrink_and_a_grow_comes_back_at_its_new_size() {
    let mut h = Harness::new();
    h.output("eDP-1", 1920, 1080);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "a", 400, 300);
    let (mut s, r) = pressed_and_back(&mut h, &mut c, t);
    let was = frame(&h, t.id);
    h.state.request_size(t.id, 460, 340);
    h.roundtrip(&mut c);
    h.state.user_placed(t.id);
    h.roundtrip(&mut c);
    let sized = frame(&h, t.id);
    assert_eq!(
        (
            sized.x,
            sized.y,
            sized.width - was.width,
            sized.height - was.height
        ),
        (was.x, was.y, 60, 40),
        "the bottom-right corner went 60 px right and 40 px down"
    );
    resize_remote(&mut h, &mut s, &mut c, (1280, 720));
    assert_eq!(
        frame(&h, t.id).bottom(),
        area(&h, &r).bottom(),
        "the shrink pressed the window onto the taskbar"
    );
    resize_remote(&mut h, &mut s, &mut c, (1920, 1080));
    assert_eq!(
        frame(&h, t.id),
        sized,
        "grown back, the window is 60 px above the taskbar at its new size"
    );
}

/// Remote screen sizes at which a 400x300 window at 701,397 on 1920x1080 still fits above the
/// taskbar, their ratios uneven so each carry rounds.
const UNPRESSED_SIZES: [(i32, i32); 7] = [
    (1366, 768),
    (1024, 700),
    (1152, 648),
    (1600, 900),
    (1280, 800),
    (1440, 1000),
    (1100, 650),
];

#[test]
fn a_window_no_resize_pressed_goes_back_to_its_exact_place_through_many_sizes() {
    let mut h = Harness::new();
    h.output("eDP-1", 1920, 1080);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "a", 400, 300);
    let mut s = begin(&mut h, &[(0, 0, 1920, 1080, 100)]);
    let r = remotes(&h)[0].clone();
    let a = area(&h, &r);
    h.state.move_to(t.id, a.x + 701, a.y + 397);
    h.roundtrip(&mut c);
    let put = frame(&h, t.id);
    let was = rel(put, a);
    for size in UNPRESSED_SIZES {
        resize_remote(&mut h, &mut s, &mut c, size);
        let a = area(&h, &r);
        assert!(
            frame(&h, t.id).bottom() < a.bottom(),
            "at {size:?} the window fits above the taskbar"
        );
        near(rel(frame(&h, t.id), a), was, a);
    }
    resize_remote(&mut h, &mut s, &mut c, (1920, 1080));
    assert_eq!(frame(&h, t.id), put, "back at 701,397");
}

#[test]
fn a_window_maximized_through_many_sizes_restores_to_its_exact_place() {
    let mut h = Harness::new();
    h.output("eDP-1", 1920, 1080);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "a", 400, 300);
    let mut s = begin(&mut h, &[(0, 0, 1920, 1080, 100)]);
    let r = remotes(&h)[0].clone();
    let a = area(&h, &r);
    h.state.move_to(t.id, a.x + 701, a.y + 397);
    h.roundtrip(&mut c);
    let put = frame(&h, t.id);
    h.state.set_maximized(t.id, true);
    h.roundtrip(&mut c);
    for size in UNPRESSED_SIZES {
        resize_remote(&mut h, &mut s, &mut c, size);
    }
    resize_remote(&mut h, &mut s, &mut c, (1920, 1080));
    h.state.set_maximized(t.id, false);
    h.roundtrip(&mut c);
    assert_eq!(frame(&h, t.id), put, "restored at 701,397");
}

#[test]
fn a_fullscreen_tab_shown_after_a_shrink_leaves_fullscreen_at_the_groups_place() {
    let mut h = Harness::new();
    let (mut c, mut s, _, [t, u], put) = group_above_the_taskbar(&mut h);
    let full = |h: &Harness, w| h.state.win(w).is_some_and(|w| w.fullscreen);
    h.state.select_tab(u.id);
    h.state.set_fullscreen(u.id, true);
    h.roundtrip(&mut c);
    h.state.select_tab(t.id);
    h.roundtrip(&mut c);
    assert!(!full(&h, u.id), "b's full screen waits while a shows");
    resize_remote(&mut h, &mut s, &mut c, (1280, 720));
    h.state.select_tab(u.id);
    h.roundtrip(&mut c);
    assert!(full(&h, u.id), "b is full screen again");
    resize_remote(&mut h, &mut s, &mut c, (1920, 1080));
    h.state.set_fullscreen(u.id, false);
    h.roundtrip(&mut c);
    assert_eq!(
        frame(&h, u.id),
        put,
        "back 100 px above the taskbar at the group's place"
    );
}

#[test]
fn a_tab_shown_for_a_fullscreen_one_after_a_shrink_has_the_groups_place_on_a_grow() {
    let mut h = Harness::new();
    let (mut c, mut s, r, [t, u], put) = group_above_the_taskbar(&mut h);
    let full = |h: &Harness, w| h.state.win(w).is_some_and(|w| w.fullscreen);
    h.state.set_fullscreen(t.id, true);
    h.roundtrip(&mut c);
    resize_remote(&mut h, &mut s, &mut c, (1280, 720));
    h.state.select_tab(u.id);
    h.roundtrip(&mut c);
    assert!(!full(&h, u.id), "b shows as it was");
    assert_eq!(
        frame(&h, u.id).bottom(),
        area(&h, &r).bottom(),
        "at the group's place, which the shrink pressed onto the taskbar"
    );
    resize_remote(&mut h, &mut s, &mut c, (1920, 1080));
    assert_eq!(
        frame(&h, u.id),
        put,
        "grown back, b is 100 px above the taskbar"
    );
    h.state.select_tab(t.id);
    h.roundtrip(&mut c);
    assert!(full(&h, t.id), "a is full screen again");
    h.state.set_fullscreen(t.id, false);
    h.roundtrip(&mut c);
    assert_eq!(frame(&h, t.id), put, "and leaves to the same place");
}

#[test]
fn a_tab_that_cannot_take_a_cut_groups_size_goes_back_with_the_group_on_a_grow() {
    let mut h = Harness::new();
    h.output("eDP-1", 1920, 1080);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "a", 1000, 800);
    let u = h.map_toplevel(&mut c, "b", 1000, 800);
    c.side.shells[u.shell].toplevel.set_min_size(1000, 800);
    h.draw_self(&mut c, u, 0xff_ff_ff_ff);
    let mut s = begin(&mut h, &[(0, 0, 1920, 1080, 100)]);
    let r = remotes(&h)[0].clone();
    h.state.join_tabs(u.id, t.id, 1, false);
    h.roundtrip(&mut c);
    h.state.select_tab(t.id);
    h.roundtrip(&mut c);
    let a = area(&h, &r);
    h.state.move_to(t.id, a.x + 100, a.y + 100);
    h.roundtrip(&mut c);
    let put = frame(&h, t.id);
    resize_remote(&mut h, &mut s, &mut c, (1280, 720));
    h.roundtrip(&mut c);
    let cut = frame(&h, t.id);
    assert!(cut.height < put.height, "the shrink cut the group: {cut:?}");
    h.state.select_tab(u.id);
    h.roundtrip(&mut c);
    resize_remote(&mut h, &mut s, &mut c, (1920, 1080));
    h.roundtrip(&mut c);
    assert_eq!(frame(&h, u.id), put, "the group's place and size back");
}

#[test]
fn closing_the_shown_tab_of_a_pressed_group_leaves_the_next_one_the_groups_place() {
    let mut h = Harness::new();
    let (mut c, mut s, _, [t, u], put) = group_above_the_taskbar(&mut h);
    resize_remote(&mut h, &mut s, &mut c, (1280, 720));
    c.destroy(t);
    h.roundtrip(&mut c);
    assert!(!h.state.tabs.groups.is_hidden(u.id), "b shows in a's place");
    resize_remote(&mut h, &mut s, &mut c, (1920, 1080));
    assert_eq!(
        frame(&h, u.id),
        put,
        "grown back, b is 100 px above the taskbar"
    );
}

#[test]
fn each_tab_of_three_shown_after_a_shrink_has_the_groups_place_on_a_grow() {
    let mut h = Harness::new();
    let (mut c, mut s, _, [t, u], put) = group_above_the_taskbar(&mut h);
    let v = h.map_toplevel(&mut c, "c", 400, 300);
    h.state.join_tabs(v.id, t.id, 2, false);
    h.roundtrip(&mut c);
    h.state.select_tab(t.id);
    h.roundtrip(&mut c);
    assert_eq!(frame(&h, t.id), put, "a shows at the group's place");
    resize_remote(&mut h, &mut s, &mut c, (1280, 720));
    h.state.select_tab(v.id);
    h.roundtrip(&mut c);
    resize_remote(&mut h, &mut s, &mut c, (1920, 1080));
    assert_eq!(frame(&h, v.id), put, "c is back at the group's place");
    h.state.select_tab(u.id);
    h.roundtrip(&mut c);
    assert_eq!(frame(&h, u.id), put, "and so is b once picked");
}

#[test]
fn a_maximized_group_whose_remote_screens_swapped_keeps_its_hidden_tab_on_its_frame() {
    let mut h = Harness::new();
    h.output("eDP-1", 1920, 1080);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "a", 400, 300);
    let u = h.map_toplevel(&mut c, "b", 400, 300);
    let mut s = begin(
        &mut h,
        &[(0, 0, 1920, 1080, 100), (1920, 0, 1920, 1080, 100)],
    );
    let r = remotes(&h);
    place(&mut h, &mut c, t, &r[1], (0.3, 0.3));
    h.state.join_tabs(u.id, t.id, 1, false);
    h.roundtrip(&mut c);
    h.state.select_tab(t.id);
    h.state.set_maximized(t.id, true);
    h.roundtrip(&mut c);
    assert_eq!(
        frame(&h, u.id),
        frame(&h, t.id),
        "the hidden tab shares the maximized frame on REMOTE-2"
    );
    // The same sizes, so no client commits a new size.
    s.lock
        .set_layout(&[(1920, 0, 1920, 1080, 100), (0, 0, 1920, 1080, 100)]);
    h.roundtrip(&mut s.portal);
    h.roundtrip(&mut c);
    assert_eq!(
        frame(&h, t.id),
        area(&h, &r[1]),
        "maximized on REMOTE-2 at its new place"
    );
    assert_eq!(
        frame(&h, u.id),
        frame(&h, t.id),
        "the hidden tab went with it"
    );
}

#[test]
fn a_fullscreen_window_leaves_fullscreen_at_its_place_above_the_taskbar_after_a_shrink_and_a_grow()
{
    let mut h = Harness::new();
    h.output("eDP-1", 1920, 1080);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "a", 400, 300);
    let mut s = begin(&mut h, &[(0, 0, 1920, 1080, 100)]);
    let r = remotes(&h)[0].clone();
    let a = area(&h, &r);
    let f = frame(&h, t.id);
    h.state
        .move_to(t.id, a.x + 600, a.bottom() - f.height - 100);
    h.roundtrip(&mut c);
    let put = frame(&h, t.id);
    h.state.set_fullscreen(t.id, true);
    h.roundtrip(&mut c);
    resize_remote(&mut h, &mut s, &mut c, (1280, 720));
    let saved = (h.state.win(t.id))
        .and_then(|w| w.saved_fullscreen)
        .expect("a restore rect");
    assert_eq!(
        saved.bottom(),
        area(&h, &r).bottom(),
        "the shrink pressed the restore rect onto the taskbar"
    );
    resize_remote(&mut h, &mut s, &mut c, (1920, 1080));
    h.state.set_fullscreen(t.id, false);
    h.roundtrip(&mut c);
    assert_eq!(
        frame(&h, t.id),
        put,
        "back 100 px above the taskbar at its place"
    );
}

#[test]
fn a_maximized_window_too_large_for_a_shrunk_remote_screen_restores_to_its_place_and_size() {
    let mut h = Harness::new();
    h.output("eDP-1", 1920, 1080);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "a", 1000, 800);
    let mut s = begin(&mut h, &[(0, 0, 1920, 1080, 100)]);
    let r = remotes(&h)[0].clone();
    let a = area(&h, &r);
    h.state.move_to(t.id, a.x + 100, a.y + 100);
    h.roundtrip(&mut c);
    let put = frame(&h, t.id);
    h.state.set_maximized(t.id, true);
    h.roundtrip(&mut c);
    resize_remote(&mut h, &mut s, &mut c, (1280, 720));
    let a = area(&h, &r);
    let saved = (h.state.win(t.id))
        .and_then(|w| w.saved)
        .expect("a restore rect");
    assert!(
        a.contains(saved.x, saved.y) && saved.bottom() <= a.bottom() && saved.right() <= a.right(),
        "{saved:?} cut to fit {a:?}"
    );
    resize_remote(&mut h, &mut s, &mut c, (1920, 1080));
    h.state.set_maximized(t.id, false);
    h.roundtrip(&mut c);
    h.roundtrip(&mut c);
    assert_eq!(frame(&h, t.id), put, "its place and size back");
}

#[test]
fn a_restore_rect_on_another_remote_screen_moves_with_that_screen() {
    let mut h = Harness::new();
    h.output("eDP-1", 1920, 1080);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "a", 400, 300);
    let mut s = begin(
        &mut h,
        &[(0, 0, 1920, 1080, 100), (1920, 0, 1920, 1080, 100)],
    );
    let r = remotes(&h);
    place(&mut h, &mut c, t, &r[0], (0.4, 0.4));
    let put = frame(&h, t.id);
    let was = rel(put, area(&h, &r[0]));
    h.state.set_fullscreen_on(t.id, true, Some(r[1].clone()));
    h.roundtrip(&mut c);
    assert_eq!(
        frame(&h, t.id),
        h.state.layout_box(Some(&r[1])),
        "full screen on REMOTE-2"
    );
    s.lock
        .set_layout(&[(0, 0, 1920, 1080, 100), (1920, 0, 1280, 720, 100)]);
    h.roundtrip(&mut s.portal);
    h.roundtrip(&mut c);
    let saved = |h: &Harness| h.state.win(t.id).and_then(|w| w.saved_fullscreen);
    assert_eq!(
        saved(&h),
        Some(put),
        "REMOTE-1 kept its size, so the restore rect stays"
    );
    s.lock
        .set_layout(&[(0, 0, 1280, 720, 100), (1280, 0, 1280, 720, 100)]);
    h.roundtrip(&mut s.portal);
    h.roundtrip(&mut c);
    let a = area(&h, &r[0]);
    near(rel(saved(&h).expect("a restore rect"), a), was, a);
    h.state.set_fullscreen(t.id, false);
    h.roundtrip(&mut c);
    near(rel(frame(&h, t.id), a), was, a);
}

#[test]
fn lock_mode_keeps_a_window_in_the_taskbar_corner_on_a_smaller_remote_screen_and_back() {
    let mut h = Harness::new();
    let edp = h.output("eDP-1", 1920, 1080);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "a", 400, 300);
    let a = area(&h, &edp);
    let f = frame(&h, t.id);
    h.state
        .move_to(t.id, a.right() - f.width, a.bottom() - f.height);
    h.roundtrip(&mut c);
    let put = frame(&h, t.id);
    let s = begin(&mut h, &[(0, 0, 1280, 720, 100)]);
    let r = remotes(&h)[0].clone();
    let a = area(&h, &r);
    let f = frame(&h, t.id);
    assert_eq!(
        (f.right(), f.bottom()),
        (a.right(), a.bottom()),
        "on the remote screen it rests on the taskbar at the right edge"
    );
    end(&mut h, s, &mut c);
    assert_eq!(frame(&h, t.id), put, "back at its place here");
}

#[test]
fn a_window_a_remote_panel_pushed_down_goes_back_up_when_the_panel_goes_after_a_resize() {
    let mut h = Harness::new();
    h.output("eDP-1", 1920, 1080);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "a", 400, 300);
    let mut s = begin(&mut h, &[(0, 0, 1920, 1080, 100)]);
    let r = remotes(&h)[0].clone();
    let b = h.state.layout_box(Some(&r));
    h.state.move_to(t.id, b.x + 600, b.y);
    h.roundtrip(&mut c);
    h.remote_pointer_to(f64::from(b.x + 960), f64::from(b.y + 540));
    let mut bar = h.connect();
    h.map_reserving_panel(&mut bar, 40);
    h.roundtrip(&mut c);
    assert_eq!(frame(&h, t.id).y, b.y + 40, "below the panel");
    s.lock.set_layout(&[(0, 0, 1280, 720, 100)]);
    h.roundtrip(&mut s.portal);
    h.roundtrip(&mut c);
    let b = h.state.layout_box(Some(&r));
    assert_eq!(b.width, 1280, "the remote screen took the new size");
    assert_eq!(frame(&h, t.id).y, b.y + 40, "still below the panel");
    drop(bar);
    h.dispatch();
    h.roundtrip(&mut c);
    assert_eq!(area(&h, &r).y, b.y, "the panel went");
    let f = frame(&h, t.id);
    assert_eq!(
        (f.x, f.y),
        (b.x + 400, b.y),
        "back at the top, at its place relative to the screen"
    );
}

/// Lock mode on one 1920x1080 Remote output with a 40 px top panel, and `t` put by hand just
/// below the panel.
fn below_a_panel(
    h: &mut Harness,
    c: &mut TestClient,
    t: Toplevel,
) -> (Session, Output, TestClient) {
    let s = begin(h, &[(0, 0, 1920, 1080, 100)]);
    let r = remotes(h)[0].clone();
    let b = h.state.layout_box(Some(&r));
    h.remote_pointer_to(f64::from(b.x + 960), f64::from(b.y + 540));
    let mut bar = h.connect();
    h.map_reserving_panel(&mut bar, 40);
    h.roundtrip(c);
    let a = area(h, &r);
    assert_eq!(a.y, b.y + 40, "the panel reserves the top 40 px");
    h.state.move_to(t.id, a.x + 600, a.y);
    h.roundtrip(c);
    (s, r, bar)
}

#[test]
fn resizing_the_remote_screen_keeps_a_window_put_below_its_panel_below_it() {
    let mut h = Harness::new();
    h.output("eDP-1", 1920, 1080);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "a", 400, 300);
    let (mut s, r, _bar) = below_a_panel(&mut h, &mut c, t);
    s.lock.set_layout(&[(0, 0, 1280, 720, 100)]);
    h.roundtrip(&mut s.portal);
    h.roundtrip(&mut c);
    let b = h.state.layout_box(Some(&r));
    assert_eq!(b.width, 1280, "the remote screen took the new size");
    assert_eq!(area(&h, &r).y, b.y + 40, "the panel still reserves 40 px");
    assert_eq!(frame(&h, t.id).y, b.y + 40, "still just below the panel");
}

#[test]
fn a_local_screen_plugged_in_in_lock_mode_moves_remote_windows_with_their_screen() {
    let mut h = Harness::new();
    h.output("eDP-1", 1920, 1080);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "a", 400, 300);
    let u = h.map_toplevel(&mut c, "b", 400, 300);
    let (_s, r, _bar) = below_a_panel(&mut h, &mut c, t);
    let b = h.state.layout_box(Some(&r));
    h.state.move_to(u.id, b.x + 900, b.y + 540);
    h.roundtrip(&mut c);
    let offsets = |h: &Harness, b: Rect| {
        [t, u].map(|w| {
            let f = frame(h, w.id);
            (f.x - b.x, f.y - b.y)
        })
    };
    let before = offsets(&h, b);
    h.output("DP-2", 1280, 1024);
    h.roundtrip(&mut c);
    let moved = h.state.layout_box(Some(&r));
    assert_ne!(
        moved.x, b.x,
        "the remote screen moved right of the new screen"
    );
    assert_eq!((moved.width, moved.height), (b.width, b.height));
    assert_eq!(
        offsets(&h, moved),
        before,
        "each window kept its place on its screen"
    );
}

#[test]
fn resizing_the_remote_screen_keeps_a_rolled_up_window_resting_on_the_taskbar_when_rolled_down() {
    let mut h = Harness::new();
    h.output("eDP-1", 1920, 1080);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "a", 400, 300);
    let mut s = begin(&mut h, &[(0, 0, 1920, 1080, 100)]);
    let r = remotes(&h)[0].clone();
    let a = area(&h, &r);
    let f = frame(&h, t.id);
    h.state.move_to(t.id, a.x + 600, a.bottom() - f.height);
    h.roundtrip(&mut c);
    h.state.set_shaded(t.id, true);
    h.roundtrip(&mut c);
    s.lock.set_layout(&[(0, 0, 1280, 720, 100)]);
    h.roundtrip(&mut s.portal);
    h.roundtrip(&mut c);
    let a = area(&h, &r);
    assert_eq!(a.width, 1280, "the remote screen took the new size");
    h.state.set_shaded(t.id, false);
    h.roundtrip(&mut c);
    assert_eq!(
        frame(&h, t.id).bottom(),
        a.bottom(),
        "rolled down, it rests on the taskbar"
    );
}

#[test]
fn a_window_moved_in_lock_mode_goes_back_to_its_place_from_before_the_session() {
    let mut h = Harness::new();
    let edp = h.output("eDP-1", 1920, 1080);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "a", 500, 400);
    place(&mut h, &mut c, t, &edp, (0.4, 0.45));
    let home = frame(&h, t.id);
    let s = begin(&mut h, &[(0, 0, 2560, 1440, 100)]);
    let r = remotes(&h)[0].clone();
    place(&mut h, &mut c, t, &r, (0.05, 0.05));
    near(
        rel(frame(&h, t.id), area(&h, &r)),
        (0.05, 0.05),
        area(&h, &r),
    );
    end(&mut h, s, &mut c);
    assert_eq!(
        frame(&h, t.id),
        home,
        "back at its place from before the session"
    );
}

#[test]
fn new_windows_in_lock_mode_open_on_a_remote_screen() {
    let mut h = Harness::new();
    h.output("eDP-1", 1920, 1080);
    h.pointer_to(400.0, 300.0);
    let _s = begin(&mut h, &[(0, 0, 1920, 1080, 100)]);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "new", 400, 300);
    let r = remotes(&h);
    let f = frame(&h, t.id);
    assert!(centre_on(f, h.state.layout_box(Some(&r[0]))), "{f:?}");
}

#[test]
fn a_window_opened_in_lock_mode_goes_to_the_console_primary_after() {
    let mut h = Harness::new();
    let edp = h.output("eDP-1", 1920, 1080);
    h.output("DP-2", 1280, 1024);
    let s = begin(
        &mut h,
        &[(0, 0, 1920, 1080, 100), (1920, 0, 2560, 1440, 100)],
    );
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "new", 400, 300);
    let r = remotes(&h);
    place(&mut h, &mut c, t, &r[1], (0.25, 0.25));
    end(&mut h, s, &mut c);
    let f = frame(&h, t.id);
    assert!(centre_on(f, h.state.layout_box(Some(&edp))), "{f:?}");
    near(rel(f, area(&h, &edp)), (0.25, 0.25), area(&h, &edp));
}

#[test]
fn desktop_icons_and_notifications_follow_the_remote_primary_in_lock_mode() {
    let mut h = Harness::new();
    let edp = h.output("eDP-1", 1920, 1080);
    let mut c = h.connect();
    let s = begin(
        &mut h,
        &[(0, 0, 2560, 1440, 100), (2560, 0, 1920, 1080, 100)],
    );
    let r = remotes(&h);
    assert_eq!(h.state.first_output(), Some(r[0].clone()));
    assert_eq!(h.state.desktop_area(), area(&h, &r[0]), "the icons' area");
    let n = crate::tray::Notification::new(1, "n".into(), "x".into());
    crate::notifyview::show(&mut h.state, n);
    let rbox = h.state.layout_box(Some(&r[0]));
    let balloons = crate::notifyview::balloon_origins(&h.state);
    assert!(!balloons.is_empty(), "a balloon shows");
    for (x, y) in balloons {
        assert!(rbox.contains(x, y), "the balloon at {x},{y} is on {rbox:?}");
    }
    end(&mut h, s, &mut c);
    assert_eq!(h.state.first_output(), Some(edp.clone()));
    assert_eq!(h.state.desktop_area(), area(&h, &edp));
}

#[test]
fn the_saved_display_layout_never_records_a_remote_screen() {
    let mut h = Harness::new();
    h.head("eDP-1", 1920, 1080);
    let _s = begin(&mut h, &[(0, 0, 2560, 1440, 100)]);
    h.state.outputs_reloaded(false);
    h.dispatch();
    crate::state::flush();
    assert_eq!(h.state.saved_primary(), Some("eDP-1"));
    let r = remotes(&h);
    assert_eq!(h.state.saved_layout_of(&r[0]), None);
    let file = std::fs::read_to_string(&h.state.saved_layouts.path).expect("the saved layouts");
    assert!(!file.contains("REMOTE"), "{file}");
}

#[test]
fn a_session_with_no_monitor_yet_takes_its_windows_to_the_first_monitor_at_their_relative_places() {
    let mut h = Harness::new();
    let mut c = h.connect();
    let s = begin(&mut h, &[(0, 0, 1024, 768, 100)]);
    h.roundtrip(&mut c);
    let r = remotes(&h)[0].clone();
    let t = h.map_toplevel(&mut c, "t", 400, 300);
    place(&mut h, &mut c, t, &r, (0.25, 0.25));
    let from = rel(frame(&h, t.id), area(&h, &r));
    let width = frame(&h, t.id).width;
    end(&mut h, s, &mut c);

    let monitor = h.output("Virtual-1", 1920, 1080);
    h.roundtrip(&mut c);
    near(
        rel(frame(&h, t.id), area(&h, &monitor)),
        from,
        area(&h, &monitor),
    );
    assert_eq!(frame(&h, t.id).width, width, "the size stays");
}

/// A session with no monitor whose window `t` lock mode left on a 1024x768 client screen at
/// (0.25, 0.25) of its work area; that place, as `rel` gives it.
fn held_window(h: &mut Harness, c: &mut TestClient) -> (Toplevel, (f64, f64)) {
    let s = begin(h, &[(0, 0, 1024, 768, 100)]);
    h.roundtrip(c);
    let r = remotes(h)[0].clone();
    let t = h.map_toplevel(c, "t", 400, 300);
    place(h, c, t, &r, (0.25, 0.25));
    let from = rel(frame(h, t.id), area(h, &r));
    end(h, s, c);
    (t, from)
}

#[test]
fn a_window_back_from_lock_mode_stays_put_when_another_monitor_comes() {
    let mut h = Harness::new();
    let mut c = h.connect();
    let (t, _) = held_window(&mut h, &mut c);
    let s = begin(&mut h, &[(0, 0, 1024, 768, 100)]);
    h.roundtrip(&mut c);
    let monitor = h.output("HDMI-A-1", 1920, 1080);
    h.roundtrip(&mut c);
    end(&mut h, s, &mut c);
    let back = frame(&h, t.id);
    assert!(
        centre_on(back, h.state.layout_box(Some(&monitor))),
        "{back:?}"
    );

    h.output("DP-1", 1280, 1024);
    h.roundtrip(&mut c);
    assert_eq!(frame(&h, t.id), back, "the window stays");
}

#[test]
fn a_snap_group_waiting_for_a_monitor_fills_its_zones_there() {
    let mut h = Harness::new();
    let mut c = h.connect();
    let s = begin(&mut h, &[(0, 0, 1024, 768, 100)]);
    h.roundtrip(&mut c);
    let r = remotes(&h)[0].clone();
    let left = h.map_toplevel(&mut c, "left", 300, 200);
    let right = h.map_toplevel(&mut c, "right", 300, 200);
    h.state.apply_layout(&r, halves(), false, left.id, 0);
    h.state.apply_layout(&r, halves(), false, right.id, 1);
    h.roundtrip(&mut c);
    assert!(h.state.wm.snap.shares_group(left.id, right.id));
    end(&mut h, s, &mut c);

    let monitor = h.output("HDMI-A-1", 1920, 1080);
    h.roundtrip(&mut c);
    let a = area(&h, &monitor);
    assert_eq!(
        frame(&h, left.id),
        Rect::new(a.x, a.y, a.width / 2, a.height),
        "the left half of the monitor"
    );
    assert!(centre_on(
        frame(&h, right.id),
        Rect::new(a.x + a.width / 2, a.y, a.width / 2, a.height)
    ));
    assert_eq!(h.state.wm.snap.group_output(left.id), Some("HDMI-A-1"));
}

#[test]
fn a_waiting_window_takes_its_relative_place_on_a_monitor_placed_off_the_origin() {
    let mut h = Harness::new();
    let mut c = h.connect();
    let (t, from) = held_window(&mut h, &mut c);

    let monitor = h.add_output("HDMI-A-1", 1920, 1080, Some((1920, 0)));
    h.dispatch();
    h.roundtrip(&mut c);
    assert_eq!(h.state.layout_box(Some(&monitor)).x, 1920);
    near(
        rel(frame(&h, t.id), area(&h, &monitor)),
        from,
        area(&h, &monitor),
    );
}

/// `[[outputs]]` making `name` the primary.
fn primary(name: &str) -> crate::config::OutputConfig {
    crate::config::OutputConfig {
        name: name.into(),
        scale: Some(1.0),
        mode: None,
        adaptive_sync: None,
        transform: Default::default(),
        position: None,
        primary: true,
        icc_profile: None,
    }
}

#[test]
fn waiting_windows_go_to_the_console_primary_of_the_monitors_that_come_together() {
    let mut h = Harness::new();
    h.state.config.outputs = vec![primary("HDMI-A-1")];
    let mut c = h.connect();
    let (t, from) = held_window(&mut h, &mut c);

    h.add_output("DP-1", 1280, 1024, None);
    let primary = h.add_output("HDMI-A-1", 1920, 1080, None);
    h.dispatch();
    h.roundtrip(&mut c);
    let f = frame(&h, t.id);
    assert!(centre_on(f, h.state.layout_box(Some(&primary))), "{f:?}");
    near(rel(f, area(&h, &primary)), from, area(&h, &primary));
}

#[test]
fn a_window_back_from_lock_mode_lands_on_the_standby_and_a_monitor_takes_it_in_place() {
    let mut h = Harness::new();
    crate::standby::rdp_changed(&mut h.state, true);
    let mut c = h.connect();
    let s = begin(&mut h, &[(0, 0, 2560, 1440, 100)]);
    h.roundtrip(&mut c);
    let r = remotes(&h)[0].clone();
    let t = h.map_toplevel(&mut c, "t", 400, 300);
    place(&mut h, &mut c, t, &r, (0.75, 0.5));
    let from = rel(frame(&h, t.id), area(&h, &r));
    end(&mut h, s, &mut c);
    let standby = (h.state.scene.outputs().iter())
        .find(|o| crate::backend::is_virtual(o))
        .cloned()
        .expect("the standby holds the desktop");
    let f = frame(&h, t.id);
    assert!(centre_on(f, h.state.layout_box(Some(&standby))), "{f:?}");
    near(rel(f, area(&h, &standby)), from, area(&h, &standby));

    h.output("HDMI-A-1", 1920, 1080);
    h.roundtrip(&mut c);
    assert_eq!(frame(&h, t.id), f, "the window stays where it is");
}

#[test]
fn a_snap_group_whose_monitor_left_breaks_up_and_its_windows_go_to_the_remote_screen() {
    let mut h = Harness::new();
    let edp = h.output("eDP-1", 1920, 1080);
    let hdmi = h.output("HDMI-A-1", 1920, 1080);
    let mut c = h.connect();
    let left = h.map_toplevel(&mut c, "left", 300, 200);
    let right = h.map_toplevel(&mut c, "right", 300, 200);
    h.state.apply_layout(&hdmi, halves(), false, left.id, 0);
    h.state.apply_layout(&hdmi, halves(), false, right.id, 1);
    h.roundtrip(&mut c);
    let zones = [frame(&h, left.id), frame(&h, right.id)];
    h.state.scene.remove_output(&hdmi);
    h.state.output_removed(&hdmi);
    h.roundtrip(&mut c);
    let ebox = h.state.layout_box(Some(&edp));
    for t in [left, right] {
        assert_eq!(h.state.wm.snap.group_of(t.id), None, "out of the group");
        assert!(centre_on(frame(&h, t.id), ebox), "on eDP-1");
    }

    h.output("HDMI-A-1", 1920, 1080);
    h.roundtrip(&mut c);
    for (t, zone) in [left, right].into_iter().zip(zones) {
        let win = h.state.win(t.id).expect("the window");
        assert!(
            win.snapped.is_none(),
            "a normal window with no rect from before the snap"
        );
        assert_eq!(h.state.wm.snap.group_of(t.id), None);
        assert_eq!(
            win.frame_rect(),
            zone,
            "back on HDMI-A-1 at its zone's place and size"
        );
    }

    let _s = begin(&mut h, &[(0, 0, 1024, 768, 100)]);
    h.roundtrip(&mut c);
    let rbox = h.state.layout_box(Some(&remotes(&h)[0]));
    for t in [left, right] {
        assert!(centre_on(frame(&h, t.id), rbox), "on the client's screen");
    }
}

#[test]
fn waiting_windows_wait_for_a_deferred_monitor_enable_and_go_to_the_console_primary() {
    let mut h = Harness::new();
    h.state.config.outputs = vec![primary("HDMI-A-1")];
    let mut c = h.connect();
    let (t, from) = held_window(&mut h, &mut c);

    h.state.test_outputs_pending = true;
    h.output("DP-1", 1280, 1024);
    h.roundtrip(&mut c);
    h.state.test_outputs_pending = false;
    let primary = h.output("HDMI-A-1", 1920, 1080);
    h.roundtrip(&mut c);
    let f = frame(&h, t.id);
    assert!(centre_on(f, h.state.layout_box(Some(&primary))), "{f:?}");
    near(rel(f, area(&h, &primary)), from, area(&h, &primary));
}

fn set_scale(h: &mut Harness, c: &mut TestClient, o: &Output, scale: f64) {
    let scale = smithay::output::Scale::Fractional(scale);
    o.change_current_state(None, None, Some(scale), None);
    h.state.update_layout();
    h.roundtrip(c);
}

#[test]
fn a_window_opened_while_another_waits_for_a_monitor_keeps_its_way_back_when_that_one_lands() {
    let mut h = Harness::new();
    let mut c = h.connect();
    let (t, _) = held_window(&mut h, &mut c);
    h.state.test_outputs_pending = true;
    let dp = h.output("DP-1", 1920, 1080);
    h.roundtrip(&mut c);
    let u = h.map_toplevel(&mut c, "u", 400, 300);
    h.state.move_to(u.id, 1400, 700);
    h.roundtrip(&mut c);
    let before = frame(&h, u.id);
    set_scale(&mut h, &mut c, &dp, 2.0);
    assert_ne!(frame(&h, u.id), before, "held inside DP-1 at 200%");
    assert!(crate::console::homes::is_held(&h.state, t.id));

    h.state.test_outputs_pending = false;
    h.output("HDMI-A-1", 1920, 1080);
    h.roundtrip(&mut c);
    assert!(!crate::console::homes::is_held(&h.state, t.id), "landed");
    set_scale(&mut h, &mut c, &dp, 1.0);
    assert_eq!(frame(&h, u.id), before, "back at its place at 100%");
}

#[test]
fn a_window_whose_monitor_left_in_lock_mode_goes_home_when_it_comes_back() {
    let mut h = Harness::new();
    let edp = h.output("eDP-1", 1920, 1080);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "t", 500, 400);
    place(&mut h, &mut c, t, &edp, (0.3, 0.2));
    let home = frame(&h, t.id);
    let s = begin(&mut h, &[(0, 0, 1024, 768, 100)]);
    h.roundtrip(&mut c);
    let r = remotes(&h)[0].clone();
    place(&mut h, &mut c, t, &r, (0.5, 0.4));
    h.state.scene.remove_output(&edp);
    h.state.output_removed(&edp);
    end(&mut h, s, &mut c);
    assert!(
        h.state.win(t.id).is_some_and(|w| w.home.is_none()),
        "homes are spent"
    );

    h.output("eDP-1", 1920, 1080);
    h.roundtrip(&mut c);
    assert_eq!(frame(&h, t.id), home, "back at its home");
}

#[test]
fn a_window_waiting_for_its_monitor_keeps_its_home_through_a_reconnect() {
    let mut h = Harness::new();
    let edp = h.output("eDP-1", 1920, 1080);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "t", 500, 400);
    place(&mut h, &mut c, t, &edp, (0.3, 0.2));
    let home = frame(&h, t.id);
    let s = begin(&mut h, &[(0, 0, 1024, 768, 100)]);
    h.roundtrip(&mut c);
    let r = remotes(&h)[0].clone();
    place(&mut h, &mut c, t, &r, (0.5, 0.4));
    h.state.scene.remove_output(&edp);
    h.state.output_removed(&edp);
    end(&mut h, s, &mut c);

    let s = begin(&mut h, &[(0, 0, 1024, 768, 100)]);
    h.roundtrip(&mut c);
    h.output("eDP-1", 1920, 1080);
    h.roundtrip(&mut c);
    end(&mut h, s, &mut c);
    assert_eq!(frame(&h, t.id), home, "back at its home");
}

#[test]
fn a_background_session_takes_its_windows_to_its_first_monitor_at_their_relative_places() {
    let mut h = Harness::new();
    crate::standby::rdp_changed(&mut h.state, true);
    crate::lockview::seat_away(&mut h.state, true);
    let mut c = h.connect();
    let s = begin(&mut h, &[(0, 0, 1024, 768, 100)]);
    h.roundtrip(&mut c);
    let r = remotes(&h)[0].clone();
    let t = h.map_toplevel(&mut c, "t", 200, 150);
    place(&mut h, &mut c, t, &r, (0.75, 0.5));
    let from = rel(frame(&h, t.id), area(&h, &r));
    end(&mut h, s, &mut c);

    h.state.test_outputs_pending = true;
    crate::lockview::seat_away(&mut h.state, false);
    h.roundtrip(&mut c);
    let monitor = h.output("eDP-1", 1440, 900);
    h.state.test_outputs_pending = false;
    h.roundtrip(&mut c);
    let f = frame(&h, t.id);
    assert!(centre_on(f, h.state.layout_box(Some(&monitor))), "{f:?}");
    near(rel(f, area(&h, &monitor)), from, area(&h, &monitor));
}

#[test]
fn a_window_waiting_for_a_monitor_takes_its_relative_place_on_the_next_remote_screen() {
    let mut h = Harness::new();
    let mut c = h.connect();
    let (t, from) = held_window(&mut h, &mut c);

    let _s = begin(&mut h, &[(0, 0, 2560, 1440, 100)]);
    h.roundtrip(&mut c);
    let r = remotes(&h)[0].clone();
    near(rel(frame(&h, t.id), area(&h, &r)), from, area(&h, &r));
}

/// Two client screens side by side: 1280x720, then 1024x768.
const TWO: [(i32, i32, i32, i32, u32); 2] = [(0, 0, 1280, 720, 100), (1280, 0, 1024, 768, 100)];

#[test]
fn each_window_goes_back_to_the_client_screen_it_left() {
    let mut h = Harness::new();
    let mut c = h.connect();
    let s = begin(&mut h, &TWO);
    h.roundtrip(&mut c);
    let r = remotes(&h);
    let a = h.map_toplevel(&mut c, "a", 300, 200);
    let b = h.map_toplevel(&mut c, "b", 300, 200);
    place(&mut h, &mut c, a, &r[0], (0.25, 0.25));
    place(&mut h, &mut c, b, &r[1], (0.5, 0.4));
    end(&mut h, s, &mut c);
    let monitor = h.output("eDP-1", 1440, 900);
    h.roundtrip(&mut c);
    let on_console = |h: &Harness, t: Toplevel| rel(frame(h, t.id), area(h, &monitor));
    let (fa, fb) = (on_console(&h, a), on_console(&h, b));

    let _s = begin(&mut h, &TWO);
    h.roundtrip(&mut c);
    let r = remotes(&h);
    near(rel(frame(&h, a.id), area(&h, &r[0])), fa, area(&h, &r[0]));
    near(rel(frame(&h, b.id), area(&h, &r[1])), fb, area(&h, &r[1]));
}

#[test]
fn a_window_whose_client_screen_is_gone_goes_to_the_client_primary() {
    let mut h = Harness::new();
    let monitor = h.output("eDP-1", 1440, 900);
    let mut c = h.connect();
    let s = begin(&mut h, &TWO);
    h.roundtrip(&mut c);
    let b = h.map_toplevel(&mut c, "b", 300, 200);
    let r = remotes(&h);
    place(&mut h, &mut c, b, &r[1], (0.5, 0.4));
    end(&mut h, s, &mut c);
    let from = rel(frame(&h, b.id), area(&h, &monitor));

    let _s = begin(&mut h, &[(0, 0, 1024, 768, 100)]);
    h.roundtrip(&mut c);
    let r = remotes(&h)[0].clone();
    near(rel(frame(&h, b.id), area(&h, &r)), from, area(&h, &r));
}

#[test]
fn windows_on_the_standby_take_their_relative_places_on_the_client_screen() {
    let mut h = Harness::new();
    crate::standby::rdp_changed(&mut h.state, true);
    let mut c = h.connect();
    let standby = (h.state.scene.outputs().iter())
        .find(|o| crate::backend::is_virtual(o))
        .cloned()
        .expect("the standby holds the desktop");
    let t = h.map_toplevel(&mut c, "t", 200, 150);
    place(&mut h, &mut c, t, &standby, (0.75, 0.5));
    let from = rel(frame(&h, t.id), area(&h, &standby));

    let _s = begin(&mut h, &[(0, 0, 1024, 768, 100)]);
    h.roundtrip(&mut c);
    let r = remotes(&h)[0].clone();
    near(rel(frame(&h, t.id), area(&h, &r)), from, area(&h, &r));
}

#[test]
fn a_window_larger_than_the_remote_screen_goes_home_after_two_sessions_in_a_row() {
    let mut h = Harness::new();
    let one = h.add_output("Virtual-1", 1920, 1080, Some((0, 0)));
    h.add_output("Virtual-2", 1440, 900, Some((1920, 0)));
    h.dispatch();
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "big", 1800, 900);
    h.state.move_to(t.id, 24, 24);
    h.roundtrip(&mut c);
    let home = frame(&h, t.id);
    assert!(h.state.layout_box(Some(&one)).contains(home.x, home.y));
    c.side.shells[t.shell].fits_bounds = true;
    let small = [(0, 0, 1024, 700, 100)];
    // Under the console's lock the program acks each configure and draws nothing, as it gets no
    // frame callbacks.
    let paused = |c: &mut TestClient, on: bool| c.side.shells[t.shell].paused = on;

    for n in 1..=2 {
        let s = begin(&mut h, &small);
        h.roundtrip(&mut c);
        let rbox = h.state.layout_box(Some(&remotes(&h)[0]));
        let f = frame(&h, t.id);
        assert_eq!(
            (f.x, f.y),
            (rbox.x, rbox.y),
            "session {n} at the remote corner"
        );
        assert!(f.width < home.width, "session {n} fits the remote screen");
        paused(&mut c, true);
        let heard = c.side.shells[t.shell].asks.len();
        end(&mut h, s, &mut c);
        assert!(c.heard_suspended(t), "session {n} ends under the lock");
        let asks = &c.side.shells[t.shell].asks;
        let back = (home.width - 8, home.height - 26);
        assert_eq!(
            asks[heard..].last(),
            Some(&back),
            "session {n}'s end asks for its own size"
        );
        assert_ne!(asks[heard - 1], back, "session {n}'s end asks it anew");
        paused(&mut c, false);
    }
    crate::lockview::unlock(&mut h.state);
    let back = c.side.shells[t.shell].asked();
    h.resize_self(&mut c, t, back.0, back.1);
    assert_eq!(frame(&h, t.id), home, "back at its place and size");
}

#[test]
fn a_left_edge_drag_the_lock_ends_before_its_size_lands_keeps_the_right_edge_after_lock_mode() {
    let mut h = Harness::new();
    let one = h.add_output("Virtual-1", 1920, 1080, Some((0, 0)));
    h.dispatch();
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "app", 600, 400);
    h.state.move_to(t.id, 300, 200);
    h.roundtrip(&mut c);
    let start = frame(&h, t.id);
    c.side.shells[t.shell].paused = true;
    h.state
        .begin_resize(t.id, reprisekit::classic::frame::Edges::LEFT);
    h.state.request_size(t.id, 700, 400);
    h.roundtrip(&mut c);
    crate::lockview::lock(&mut h.state);
    h.roundtrip(&mut c);
    let s = begin(&mut h, &[(0, 0, 1024, 700, 100)]);
    h.roundtrip(&mut c);
    let home = (h.state.win(t.id).and_then(|x| x.home.as_ref()))
        .map(|x| x.rel.at(area(&h, &one)))
        .expect("a home");
    assert!(
        (home.right() - start.right()).abs() <= 1 && (home.width - start.width - 100).abs() <= 1,
        "the home is the drag's frame, grown to the left: {home:?}"
    );
    end(&mut h, s, &mut c);
    crate::lockview::unlock(&mut h.state);
    c.side.shells[t.shell].paused = false;
    let back = c.side.shells[t.shell].asked();
    h.resize_self(&mut c, t, back.0, back.1);
    let f = frame(&h, t.id);
    assert_eq!(
        (f.right(), f.y, f.width),
        (start.right(), start.y, start.width + 100),
        "the drag's frame, grown to the left"
    );
}

#[test]
fn a_window_near_the_top_right_keeps_its_gap_on_a_smaller_remote_screen_and_comes_back() {
    let mut h = Harness::new();
    h.output("eDP-1", 1920, 1080);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, "note", 200, 180);
    let (w, gap) = (frame(&h, t.id).width, 10);
    let b = h.state.usable_area(h.state.first_output().as_ref());
    h.state.move_to(t.id, b.right() - gap - w, b.y + gap);
    h.roundtrip(&mut c);
    let s = begin(&mut h, &[(0, 0, 1280, 720, 100)]);
    h.roundtrip(&mut c);
    let r = remotes(&h)[0].clone();
    let f = frame(&h, t.id);
    assert_eq!(
        area(&h, &r).right() - f.right(),
        gap,
        "{f:?} keeps its gap from the right edge"
    );
    end(&mut h, s, &mut c);
    let back = frame(&h, t.id);
    assert_eq!(
        b.right() - back.right(),
        gap,
        "{back:?} is back at its place"
    );
}
