use super::*;

fn frame(x: i32) -> Remembered {
    Remembered {
        output: "DP-1".into(),
        x,
        y: 20,
        width: 640,
        height: 480,
        maximized: false,
        text_size: 100,
        client: false,
        picked: false,
        asked: None,
    }
}

fn kept() -> KeptFrames {
    KeptFrames::empty(PathBuf::from("/nowhere"))
}

#[test]
fn frames_are_kept_per_set_of_screens_and_read_back_from_the_text() {
    let mut k = kept();
    assert!(k.store("eDP-1", "org.example.A", frame(10)));
    assert!(k.store("Dell U2720Q + eDP-1", "org.example.A", frame(900)));
    assert_eq!(k.get("eDP-1", "org.example.A"), Some(&frame(10)));
    assert_eq!(
        k.get("Dell U2720Q + eDP-1", "org.example.A"),
        Some(&frame(900))
    );
    assert_eq!(k.get("eDP-1", "org.example.B"), None);
    let back = KeptFrames::parse(PathBuf::from("/nowhere"), &k.text());
    assert_eq!(back.get("eDP-1", "org.example.A"), Some(&frame(10)));
    assert_eq!(back.clock, 2, "the stamps come back");
}

#[test]
fn storing_the_newest_frame_again_needs_no_write() {
    let mut k = kept();
    assert!(k.store("s", "a", frame(1)));
    assert!(!k.store("s", "a", frame(1)));
    assert!(k.store("s", "b", frame(1)));
    assert!(k.store("s", "a", frame(1)), "a becomes the newest again");
}

#[test]
fn the_least_recently_stored_app_goes_past_the_cap() {
    let mut k = kept();
    for i in 0..APPS_MAX {
        k.store("s", &format!("app{i}"), frame(1));
    }
    k.store("s", "app0", frame(2));
    k.store("s", "new", frame(1));
    assert_eq!(k.sets["s"].len(), APPS_MAX);
    assert!(k.get("s", "app0").is_some(), "stored again, so kept");
    assert!(k.get("s", "app1").is_none(), "the oldest went");
}

#[test]
fn a_key_longer_than_a_file_name_is_neither_kept_nor_read_back() {
    let (most, over) = ("a".repeat(KEY_MAX), "a".repeat(KEY_MAX + 1));
    let mut k = kept();
    assert!(k.store("s", &most, frame(1)));
    assert!(!k.store("s", &over, frame(1)), "nothing to write");
    assert!(k.get("s", &most).is_some() && k.get("s", &over).is_none());
    let older = k.text().replace(&most, &over);
    let text = format!("{}{}", k.text(), older.replace("[s.", "[t."));
    let k = KeptFrames::parse(PathBuf::from("/nowhere"), &text);
    assert!(k.get("s", &most).is_some());
    assert!(k.get("t", &over).is_none(), "an older build's entry goes");
}

#[test]
fn the_set_stored_to_least_recently_goes_past_the_cap() {
    let mut k = kept();
    for i in 0..=SETS_MAX {
        k.store(&format!("set{i}"), "a", frame(1));
    }
    assert_eq!(k.sets.len(), SETS_MAX);
    assert!(k.get("set0", "a").is_none());
    assert!(k.get(&format!("set{SETS_MAX}"), "a").is_some());
}

#[test]
fn an_entry_that_does_not_read_is_dropped_alone() {
    let text = "[s.good]\noutput = \"DP-1\"\nx = 1\ny = 2\nwidth = 300\nheight = 400\nused = 7\n\
                [s.bad]\nx = \"left\"\n";
    let k = KeptFrames::parse(PathBuf::from("/nowhere"), text);
    assert!(k.get("s", "good").is_some());
    assert!(k.get("s", "bad").is_none());
    assert_eq!(k.clock, 7);
    assert!(
        KeptFrames::parse(PathBuf::from("/nowhere"), "not toml [")
            .sets
            .is_empty()
    );
}

#[test]
fn a_frame_under_the_smallest_kept_size_is_neither_stored_nor_read_back() {
    let tiny = Remembered {
        width: 75,
        height: 32,
        ..frame(1)
    };
    let mut k = kept();
    assert!(k.store("s", "a", frame(1)));
    assert!(!k.store("s", "a", tiny), "75x32 is not stored");
    assert_eq!(k.get("s", "a"), Some(&frame(1)), "the kept frame stays");
    let text = "[s.a]\noutput = \"DP-1\"\nx = 1\ny = 2\nwidth = 75\nheight = 32\nused = 1\n\
                [s.b]\noutput = \"DP-1\"\nx = 1\ny = 2\nwidth = 640\nheight = 32\nused = 2\n\
                [s.c]\noutput = \"DP-1\"\nx = 1\ny = 2\nwidth = 100\nheight = 50\nused = 3\n";
    let k = KeptFrames::parse(PathBuf::from("/nowhere"), text);
    assert_eq!(k.get("s", "a"), None, "75x32 is dropped");
    assert_eq!(k.get("s", "b"), None, "32 high is dropped");
    assert!(k.get("s", "c").is_some(), "{MIN_SIZE:?} is kept");
}

use crate::harness::{Harness, TestClient, Toplevel};

const APP: &str = "org.example.Notes";

fn one_screen() -> Harness {
    let mut h = Harness::new();
    h.output("TEST-1", 1920, 1080);
    h
}

fn close(h: &mut Harness, c: &mut TestClient, t: Toplevel) {
    c.destroy(t);
    h.roundtrip(c);
    assert!(h.state.win(t.id).is_none(), "the window went");
}

/// The user sizes `t`'s client to `(w, hh)`.
fn resize(h: &mut Harness, c: &mut TestClient, t: Toplevel, w: i32, hh: i32) {
    h.state.request_size(t.id, w, hh);
    h.roundtrip(c);
}

/// Opens `APP`, gives it frame `(x, y, w, h)` and closes it.
fn leave_at(h: &mut Harness, c: &mut TestClient, (x, y): (i32, i32), (w, hh): (i32, i32)) {
    let t = h.map_toplevel(c, APP, 300, 200);
    resize(h, c, t, w, hh);
    h.state.move_to(t.id, x, y);
    close(h, c, t);
}

fn frame_of(h: &Harness, t: Toplevel) -> crate::raster::Rect {
    h.state.win(t.id).unwrap().frame_rect()
}

/// The frame around the client size the compositor last asked of `t`.
fn asked(h: &Harness, t: Toplevel) -> (i32, i32) {
    let win = h.state.win(t.id).unwrap();
    let size = win.xdg().and_then(|x| x.with_pending_state(|s| s.size));
    let (cw, ch) = size.map_or((0, 0), |s| (s.w, s.h));
    let m = &h.state.config.theme.metrics;
    reprisekit::classic::frame::FrameGeometry::layout(m, cw, ch, false, win.chrome()).total
}

/// `APP` asking to open maximized, mapped at the size its first configure asked for.
fn open_maximized(h: &mut Harness, c: &mut TestClient) -> Toplevel {
    let t = h.open_toplevel(c, APP, |t| t.set_maximized());
    let size = c.side.shells[t.shell].asked();
    h.resize_self(c, t, size.0, size.1);
    assert!(h.state.win(t.id).unwrap().maximized);
    t
}

#[test]
fn a_window_that_opened_maximized_at_its_own_request_is_not_kept_at_the_maximized_size() {
    let mut h = one_screen();
    let mut c = h.connect();
    let t = open_maximized(&mut h, &mut c);
    close(&mut h, &mut c, t);
    let t = open_maximized(&mut h, &mut c);
    c.side.shells[t.shell].toplevel.unset_maximized();
    h.roundtrip(&mut c);
    assert_eq!(
        asked_client(&h, t),
        (0, 0),
        "restored, it picks its own size"
    );
}

#[test]
fn a_program_reopens_where_and_at_the_size_its_last_window_closed() {
    let mut h = one_screen();
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, APP, 300, 200);
    let first = frame_of(&h, t);
    resize(&mut h, &mut c, t, 500, 400);
    let left = frame_of(&h, t);
    h.state.move_to(t.id, 400, 300);
    close(&mut h, &mut c, t);
    let t = h.map_toplevel(&mut c, APP, 300, 200);
    let r = frame_of(&h, t);
    assert_eq!((r.x, r.y), (400, 300));
    assert_ne!((first.x, first.y), (400, 300), "not where a new one opens");
    assert_eq!(
        asked(&h, t),
        (left.width, left.height),
        "the size it was left at"
    );
    let again = h.map_toplevel(&mut c, APP, 300, 200);
    let r2 = frame_of(&h, again);
    assert!(
        r2.x > r.x && r2.y > r.y,
        "a second window cascades from the first: {r2:?} after {r:?}"
    );
}

#[test]
fn an_x11_window_drawing_its_own_shadow_is_kept_at_the_frame_it_shows_and_reopens_around_it() {
    let mut h = one_screen();
    let Some(x) = h.connect_x11() else {
        return;
    };
    let set = h.state.output_set();
    let shadow = [26, 26, 23, 29];
    let t = h.map_x11_csd(&x, APP, (852, 699), shadow);
    h.state.move_to(t, 400, 300);
    h.hide_x11(&x, t);
    let k = h.state.wm.kept.get(&set, APP).expect("a kept frame");
    assert_eq!(
        (k.x, k.y, k.width, k.height),
        (426, 323, 800, 647),
        "the frame inside its shadow"
    );
    let t = h.map_x11_csd(&x, APP, (852, 699), shadow);
    assert_eq!(
        h.state.win(t).unwrap().frame_rect(),
        crate::raster::Rect::new(400, 300, 852, 699),
        "its shadow around that frame"
    );
}

#[test]
fn an_x11_window_drawing_its_own_shadow_reopens_with_its_frame_at_the_work_areas_corner_and_height()
{
    let mut h = one_screen();
    let Some(x) = h.connect_x11() else {
        return;
    };
    let out = h.state.scene.outputs()[0].clone();
    let area = h.state.usable_area(Some(&out));
    let kept = Remembered {
        output: h.state.monitor_id(&out).unwrap(),
        x: area.x,
        y: area.y,
        width: 800,
        height: area.height,
        maximized: false,
        text_size: 100,
        client: true,
        picked: false,
        asked: None,
    };
    let set = h.state.output_set();
    h.state.wm.kept.store(&set, APP, kept);
    let t = h.map_x11_csd(&x, APP, (600, 500), [26, 26, 23, 29]);
    h.until("the X11 window takes its kept size", |s| {
        s.win(t).unwrap().frame_rect().height == area.height + 52
    });
    let win = h.state.win(t).unwrap();
    assert_eq!(
        win.shown_frame(win.frame_rect()),
        crate::raster::Rect::new(area.x, area.y, 800, area.height),
        "its frame fills the work area's height from its corner, the shadow outside"
    );
}

#[test]
fn an_x11_window_maximized_before_its_shadow_is_known_restores_to_the_frame_it_showed() {
    let mut h = one_screen();
    let Some(x) = h.connect_x11() else {
        return;
    };
    let t = h.map_x11_csd(&x, APP, (600, 500), [0; 4]);
    h.state.move_to(t, 400, 300);
    h.state.set_maximized(t, true);
    h.set_x11_property(&x, t, "_GTK_FRAME_EXTENTS", &[26, 26, 23, 29]);
    h.until("the shadow is known", |s| {
        s.win(t).unwrap().client_shadow != crate::raster::Insets::ZERO
    });
    let win = h.state.win(t).unwrap();
    assert_eq!(
        win.shown_frame(win.normal_frame()),
        crate::raster::Rect::new(400, 300, 600, 500),
        "the normal frame shows where it did"
    );
    h.state.set_maximized(t, false);
    let asked = h.state.win(t).unwrap().x11().unwrap().last_configure();
    assert_eq!(
        (asked.loc.x, asked.loc.y, asked.size.w, asked.size.h),
        (374, 277, 652, 552),
        "restored with its shadow around that frame"
    );
}

#[test]
fn an_x11_window_restored_before_its_shadow_is_known_grows_around_the_frame_it_restored_to() {
    let mut h = one_screen();
    let Some(x) = h.connect_x11() else {
        return;
    };
    let t = h.map_x11_csd(&x, APP, (600, 500), [0; 4]);
    h.state.move_to(t, 400, 300);
    h.state.set_maximized(t, true);
    h.state.set_maximized(t, false);
    h.set_x11_property(&x, t, "_GTK_FRAME_EXTENTS", &[26, 26, 23, 29]);
    h.until("the shadow is known", |s| {
        s.win(t).unwrap().client_shadow != crate::raster::Insets::ZERO
    });
    let asked = h.state.win(t).unwrap().x11().unwrap().last_configure();
    assert_eq!(
        (asked.loc.x, asked.loc.y, asked.size.w, asked.size.h),
        (374, 277, 652, 552),
        "its shadow around the frame it restored to"
    );
}

#[test]
fn an_x11_window_whose_shadow_comes_before_it_draws_its_restored_size_grows_the_size_it_was_asked()
{
    let mut h = one_screen();
    let Some(x) = h.connect_x11() else {
        return;
    };
    let t = h.map_x11_csd(&x, APP, (600, 500), [0; 4]);
    h.state.move_to(t, 400, 300);
    h.state.set_maximized(t, true);
    h.state.win_mut(t).unwrap().saved = Some(crate::raster::Rect::new(400, 300, 700, 560));
    h.state.set_maximized(t, false);
    h.set_x11_property(&x, t, "_GTK_FRAME_EXTENTS", &[26, 26, 23, 29]);
    h.until("the shadow is known", |s| {
        s.win(t).unwrap().client_shadow != crate::raster::Insets::ZERO
    });
    let win = h.state.win(t).unwrap();
    assert_eq!(
        win.client_size(),
        (600, 500),
        "the client has not drawn its restored size"
    );
    let asked = win.x11().unwrap().last_configure();
    assert_eq!(
        (asked.loc.x, asked.loc.y, asked.size.w, asked.size.h),
        (374, 277, 752, 612),
        "its shadow around the 700x560 frame it restored to"
    );
    assert_eq!(
        win.way.as_ref().map(|k| (k.at, k.size)),
        Some(((374, 277), (752, 612))),
        "its commit is held at that rect"
    );
}

#[test]
fn an_x11_window_snapped_after_its_restore_keeps_its_zone_when_its_shadow_comes() {
    let mut h = one_screen();
    let Some(x) = h.connect_x11() else {
        return;
    };
    let t = h.map_x11_csd(&x, APP, (600, 500), [0; 4]);
    h.state.move_to(t, 400, 300);
    h.state.set_maximized(t, true);
    h.state.set_maximized(t, false);
    h.state
        .snap_place(t, crate::raster::Rect::new(0, 0, 960, 1050));
    h.set_x11_property(&x, t, "_GTK_FRAME_EXTENTS", &[26, 26, 23, 29]);
    h.until("the shadow is known", |s| {
        s.win(t).unwrap().client_shadow != crate::raster::Insets::ZERO
    });
    let asked = h.state.win(t).unwrap().x11().unwrap().last_configure();
    assert_eq!(
        (asked.loc.x, asked.loc.y, asked.size.w, asked.size.h),
        (0, 0, 960, 1050),
        "the zone"
    );
}

#[test]
fn an_x11_window_switching_to_its_own_frame_keeps_the_shadow_it_set_before() {
    let mut h = one_screen();
    let Some(x) = h.connect_x11() else {
        return;
    };
    let shadow = [26, 26, 23, 29];
    let t = h.map_x11_set(&x, APP, (852, 699), ("_GTK_FRAME_EXTENTS", &shadow));
    h.set_x11_property(&x, t, "_MOTIF_WM_HINTS", &[2, 0, 0, 0, 0]);
    h.until("it draws its own frame", |s| s.win(t).unwrap().csd);
    assert_eq!(
        h.state.win(t).unwrap().client_shadow,
        crate::raster::Insets::new(26, 23, 26, 29),
        "the shadow set while Reprise drew its frame"
    );
}

#[test]
fn a_size_the_program_took_itself_is_left_out_and_one_it_was_given_is_kept() {
    let mut h = one_screen();
    let mut c = h.connect();
    let set = h.state.output_set();
    let t = h.map_toplevel(&mut c, APP, 300, 200);
    h.resize_self(&mut c, t, 900, 700);
    h.state.move_to(t.id, 400, 300);
    close(&mut h, &mut c, t);
    assert!(h.state.wm.kept.get(&set, APP).is_some_and(|k| k.picked));
    let t = h.map_toplevel(&mut c, APP, 300, 200);
    let r = frame_of(&h, t);
    assert_eq!((r.x, r.y), (400, 300), "the place is kept");
    assert_eq!(asked_client(&h, t), (0, 0), "it picks its own size again");
    resize(&mut h, &mut c, t, 500, 400);
    close(&mut h, &mut c, t);
    let t = h.map_toplevel(&mut c, APP, 300, 200);
    assert_eq!(asked_client(&h, t), (500, 400), "the size the user gave");
}

#[test]
fn a_kept_size_the_program_then_grows_out_of_is_left_out() {
    let mut h = one_screen();
    let mut c = h.connect();
    let set = h.state.output_set();
    leave_at(&mut h, &mut c, (400, 300), (500, 400));
    let t = h.map_toplevel(&mut c, APP, 300, 200);
    assert_eq!(asked_client(&h, t), (500, 400), "opens at the kept size");
    h.resize_self(&mut c, t, 500, 400);
    h.resize_self(&mut c, t, 900, 700);
    close(&mut h, &mut c, t);
    assert!(h.state.wm.kept.get(&set, APP).is_some_and(|k| k.picked));
    let t = h.map_toplevel(&mut c, APP, 300, 200);
    assert_eq!(asked_client(&h, t), (0, 0), "it picks its own size again");
}

#[test]
fn a_programs_tiny_first_window_leaves_its_kept_size_alone() {
    let mut h = one_screen();
    let mut c = h.connect();
    let set = h.state.output_set();
    let t = h.map_toplevel(&mut c, APP, 75, 32);
    close(&mut h, &mut c, t);
    assert_eq!(h.state.wm.kept.get(&set, APP), None, "nothing kept fresh");
    leave_at(&mut h, &mut c, (400, 300), (500, 400));
    let kept = h.state.wm.kept.get(&set, APP).cloned();
    let t = h.map_toplevel(&mut c, APP, 300, 200);
    h.resize_self(&mut c, t, 75, 32);
    close(&mut h, &mut c, t);
    assert_eq!(h.state.wm.kept.get(&set, APP).cloned(), kept);
    let t = h.map_toplevel(&mut c, APP, 300, 200);
    assert_eq!(
        asked_client(&h, t),
        (500, 400),
        "opens at the size kept before"
    );
}

#[test]
fn a_small_window_with_no_title_of_its_own_opens_without_the_kept_frame() {
    use crate::placement::Subject;
    use crate::windowrules::WindowState;
    let mut h = one_screen();
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, APP, 300, 200);
    h.state.set_maximized(t.id, true);
    h.roundtrip(&mut c);
    close(&mut h, &mut c, t);
    let plan = |title: &str, size| {
        let s = Subject {
            app: APP.into(),
            key: APP.into(),
            title: title.into(),
            placeable: true,
            fixed: false,
            chrome: reprisekit::frame::Chrome::WINDOW,
            size,
            own_place: false,
            user_size: None,
            shadow: Default::default(),
        };
        h.state.plan_for(&s, None, None).and_then(|w| w.state)
    };
    assert_eq!(
        plan("", Some((75, 32))),
        None,
        "a placeholder opens as it is"
    );
    assert_eq!(
        plan("", Some((300, 32))),
        None,
        "32 high is under the floor"
    );
    assert_eq!(
        plan("org.example.notes", Some((75, 32))),
        None,
        "its program's name is no title of its own"
    );
    let max = Some(WindowState::Maximized);
    assert_eq!(
        plan("Notes", Some((75, 32))),
        max,
        "a titled one is maximized"
    );
    assert_eq!(
        plan("", Some((MIN_SIZE.0, MIN_SIZE.1))),
        max,
        "the floor itself is kept"
    );
    assert_eq!(
        plan("", None),
        max,
        "a size not known yet is no placeholder"
    );
}

#[test]
fn a_frameless_window_at_a_place_of_its_own_opens_without_the_kept_frame() {
    use crate::placement::Subject;
    use crate::windowrules::WindowState;
    let mut h = one_screen();
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, APP, 300, 200);
    h.state.set_maximized(t.id, true);
    h.roundtrip(&mut c);
    close(&mut h, &mut c, t);
    let plan = |own_place| {
        let s = Subject {
            app: APP.into(),
            key: APP.into(),
            title: "Notes".into(),
            placeable: true,
            fixed: false,
            chrome: reprisekit::frame::Chrome::WINDOW,
            size: Some((206, 344)),
            own_place,
            user_size: None,
            shadow: Default::default(),
        };
        h.state.plan_for(&s, None, None).and_then(|w| w.state)
    };
    assert_eq!(plan(true), None, "a splash screen opens where it asks");
    assert_eq!(plan(false), Some(WindowState::Maximized));
}

#[test]
fn an_x11_window_asking_a_new_user_size_keeps_it_and_the_same_one_takes_the_kept_size() {
    use crate::placement::Subject;
    use crate::windowrules::Position;
    let mut h = one_screen();
    let mut c = h.connect();
    leave_at(&mut h, &mut c, (300, 200), (900, 700));
    let set = h.state.output_set();
    let mut kept = h.state.wm.kept.get(&set, APP).expect("kept").clone();
    kept.asked = Some((484, 316));
    h.state.wm.kept.store(&set, APP, kept);
    let plan = |user_size| {
        let s = Subject {
            app: APP.into(),
            key: APP.into(),
            title: "Notes".into(),
            placeable: true,
            fixed: false,
            chrome: reprisekit::frame::Chrome::WINDOW,
            size: Some((484, 316)),
            own_place: false,
            user_size,
            shadow: Default::default(),
        };
        let w = h.state.plan_for(&s, None, None).expect("a kept frame");
        (w.size, w.position)
    };
    let (size, at) = plan(Some((604, 556)));
    assert_eq!(size, None, "a new user size is the program's own");
    assert_eq!(at, Some(Position::At(300, 200)), "at the kept place");
    assert!(
        plan(Some((484, 316))).0.is_some(),
        "the user size it asked last time takes the kept size"
    );
    assert!(plan(None).0.is_some(), "no user size takes the kept size");
}

#[test]
fn an_x11_window_shown_again_with_its_dragged_size_as_the_user_size_keeps_the_first_one() {
    use x11rb::properties::{WmSizeHints, WmSizeHintsSpecification};
    let mut h = one_screen();
    let Some(x) = h.connect_x11() else {
        return;
    };
    let set = h.state.output_set();
    let user = |w, hh| {
        let mut hints = WmSizeHints::new();
        hints.size = Some((WmSizeHintsSpecification::UserSpecified, w, hh));
        hints
    };
    let client = |h: &Harness, t| {
        let win = h.state.win(t).expect("the window");
        (win.client_w, win.client_h)
    };
    let drawn = |h: &mut Harness, t| {
        let out = h.state.scene.outputs()[0].clone();
        h.show_frames();
        crate::backend::send_frame_callbacks(&mut h.state, &out);
        h.x11_settle(t);
    };
    let t = h.map_x11_hinted(&x, APP, (500, 300), (0, 0), &user(500, 300));
    drawn(&mut h, t);
    h.state.request_size(t, 700, 400);
    drawn(&mut h, t);
    let xid = h.hide_x11(&x, t);
    h.set_x11_size_hints(&x, xid, &user(700, 400));
    let t = h.reshow_x11(&x, xid);
    drawn(&mut h, t);
    assert_eq!(client(&h, t), (700, 400), "the size the user dragged");
    h.hide_x11(&x, t);
    let kept = h.state.wm.kept.get(&set, APP).expect("a kept frame");
    assert_eq!(
        kept.asked,
        Some((500, 300)),
        "the user size of the first map"
    );
    let t = h.map_x11_hinted(&x, APP, (500, 300), (0, 0), &user(500, 300));
    drawn(&mut h, t);
    assert_eq!(
        client(&h, t),
        (700, 400),
        "the next launch opens at the kept size"
    );
}

#[test]
fn a_maximized_program_reopens_maximized_on_the_screen_it_was_on() {
    let mut h = one_screen();
    let two = h.output("TEST-2", 1280, 1024);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, APP, 300, 200);
    let b = h.state.layout_box(Some(&two));
    h.state.move_to(t.id, b.x + 50, b.y + 60);
    h.state.set_maximized(t.id, true);
    h.roundtrip(&mut c);
    close(&mut h, &mut c, t);
    h.pointer_to(10.0, 10.0);
    let t = h.map_toplevel(&mut c, APP, 300, 200);
    h.roundtrip(&mut c);
    let win = h.state.win(t.id).unwrap();
    assert!(win.maximized, "maximized again");
    let r = win.frame_rect();
    assert!(
        b.contains(r.x + r.width / 2, r.y + r.height / 2),
        "on TEST-2: {r:?}"
    );
    let saved = win.saved.expect("a frame to restore to");
    assert_eq!(
        (saved.x, saved.y),
        (b.x + 50, b.y + 60),
        "restores where it was"
    );
}

#[test]
fn a_program_closed_while_snapped_reopens_at_its_frame_from_before_the_snap() {
    let mut h = one_screen();
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, APP, 300, 200);
    resize(&mut h, &mut c, t, 500, 400);
    h.state.move_to(t.id, 400, 300);
    let before = frame_of(&h, t);
    h.state
        .snap_to_zone(t.id, crate::raster::Rect::new(0, 0, 960, 1040));
    h.roundtrip(&mut c);
    assert_eq!(frame_of(&h, t).height, 1040, "snapped to the left half");
    close(&mut h, &mut c, t);
    let t = h.map_toplevel(&mut c, APP, 300, 200);
    let r = frame_of(&h, t);
    assert_eq!((r.x, r.y), (400, 300), "where it was before the snap");
    assert_eq!(
        asked(&h, t),
        (before.width, before.height),
        "the size from before the snap"
    );
}

#[test]
fn each_set_of_screens_keeps_its_own_place() {
    let mut h = one_screen();
    let mut c = h.connect();
    leave_at(&mut h, &mut c, (400, 300), (500, 400));
    let undocked = h.state.output_set();
    let two = h.output("TEST-2", 1280, 1024);
    assert_ne!(h.state.output_set(), undocked);
    let t = h.map_toplevel(&mut c, APP, 300, 200);
    assert_ne!(
        (frame_of(&h, t).x, frame_of(&h, t).y),
        (400, 300),
        "nothing kept for two screens yet"
    );
    let b = h.state.layout_box(Some(&two));
    h.state.move_to(t.id, b.x + 100, b.y + 100);
    close(&mut h, &mut c, t);
    h.state.scene.remove_output(&two);
    h.state.output_removed(&two);
    let t = h.map_toplevel(&mut c, APP, 300, 200);
    assert_eq!((frame_of(&h, t).x, frame_of(&h, t).y), (400, 300));
    close(&mut h, &mut c, t);
    let two = h.output("TEST-2", 1280, 1024);
    let b = h.state.layout_box(Some(&two));
    let t = h.map_toplevel(&mut c, APP, 300, 200);
    assert_eq!(
        (frame_of(&h, t).x, frame_of(&h, t).y),
        (b.x + 100, b.y + 100),
        "docked again: the docked place"
    );
}

#[test]
fn a_monitor_back_on_another_connector_keeps_its_programs_places() {
    let mut h = Harness::new();
    h.monitor("eDP-1", "panel", 1920, 1080);
    let dock = h.monitor("DP-5", "dock", 1280, 1024);
    let mut c = h.connect();
    let b = h.state.layout_box(Some(&dock));
    leave_at(&mut h, &mut c, (b.x + 100, b.y + 80), (500, 400));
    let set = h.state.output_set();
    h.state.scene.remove_output(&dock);
    h.state.output_removed(&dock);
    let dock = h.monitor("DP-7", "dock", 1280, 1024);
    assert_eq!(h.state.output_set(), set, "the same set of monitors");
    let b = h.state.layout_box(Some(&dock));
    h.pointer_to(10.0, 10.0);
    let t = h.map_toplevel(&mut c, APP, 300, 200);
    let r = frame_of(&h, t);
    assert_eq!(
        (r.x, r.y),
        (b.x + 100, b.y + 80),
        "where it was left, on DP-7"
    );
}

#[test]
fn twin_monitors_have_one_id_wherever_it_is_asked() {
    let mut h = Harness::new();
    let one = h.output("TEST-1", 1920, 1080);
    let two = h.output("TEST-2", 1280, 1024);
    let ids: Vec<_> = [&one, &two]
        .map(|o| h.state.monitor_id(o).expect("in the layout"))
        .into();
    assert_ne!(ids[0], ids[1], "serial-less twins told apart");
    for (o, id) in [&one, &two].into_iter().zip(&ids) {
        assert_eq!(h.state.output_of_monitor(id).as_ref(), Some(o));
    }
    let set: Vec<String> = ids.iter().map(|id| id.0.clone()).collect();
    assert_eq!(h.state.output_set(), crate::outputset::fingerprint(set));
}

/// Keeps a frame for `APP` at (`x`, `y`) on the monitor on connector `output`.
fn keep(h: &mut Harness, output: &str, x: i32, y: i32) {
    keep_for(h, APP, output, x, y);
}

/// [`keep`] for `app`.
fn keep_for(h: &mut Harness, app: &str, output: &str, x: i32, y: i32) {
    let set = h.state.output_set();
    let monitor = (h.state.monitors().into_iter())
        .find_map(|(o, id)| (o.name() == output).then_some(id))
        .unwrap_or_else(|| output.into());
    h.state.wm.kept.store(
        &set,
        app,
        Remembered {
            output: monitor,
            x,
            y,
            width: 500,
            height: 400,
            maximized: false,
            text_size: 100,
            client: false,
            picked: false,
            asked: None,
        },
    );
}

#[test]
fn a_kept_place_off_every_screen_opens_at_the_default_place() {
    let mut h = one_screen();
    let mut c = h.connect();
    let fresh = h.map_toplevel(&mut c, "org.example.Other", 300, 200);
    let default = (frame_of(&h, fresh).x, frame_of(&h, fresh).y);
    close(&mut h, &mut c, fresh);
    for (output, x, y, why) in [
        ("TEST-1", 2500, 100, "right of the screen"),
        ("TEST-1", 100, -200, "above the screen"),
        ("GONE-1", 100, 100, "on a screen not in the layout"),
    ] {
        keep(&mut h, output, x, y);
        let t = h.map_toplevel(&mut c, APP, 300, 200);
        let r = frame_of(&h, t);
        assert_eq!((r.x, r.y), default, "{why}");
        assert_eq!(asked(&h, t), (500, 400), "{why}: the kept size stays");
        close(&mut h, &mut c, t);
    }
}

#[test]
fn a_kept_place_with_its_title_bar_on_screen_moves_inside_the_work_area() {
    let mut h = one_screen();
    let mut c = h.connect();
    keep(&mut h, "TEST-1", 1700, 900);
    let t = h.map_toplevel(&mut c, APP, 300, 200);
    let r = frame_of(&h, t);
    let area = h.state.usable_area(h.state.scene.outputs().first());
    assert_eq!((r.x, r.y), (area.right() - 500, area.bottom() - 400));
}

/// `APP` started from a click on `output`'s screen as process `pid`, its first window mapped.
fn launch_on(
    h: &mut Harness,
    output: &smithay::output::Output,
    pid: i32,
) -> (TestClient, Toplevel) {
    let b = h.state.layout_box(Some(output));
    h.pointer_to(f64::from(b.x + 300), f64::from(b.y + 300));
    crate::spawn::record_as(pid);
    let launch = h.state.new_launch();
    assert_eq!(launch.output, Some(output.name()));
    assert!(crate::spawn::spawn("true", &h.state.env, Some(&launch)));
    let mut started = h.connect_as(pid);
    let t = h.map_toplevel(&mut started, APP, 300, 200);
    h.roundtrip(&mut started);
    (started, t)
}

#[test]
fn a_program_started_on_another_screen_opens_there_at_its_kept_place_and_size() {
    const PID: i32 = i32::MAX - 4101;
    let mut h = one_screen();
    let one = h.state.scene.outputs()[0].clone();
    let two = h.output("TEST-2", 1280, 1024);
    let (a, b) = (
        h.state.layout_box(Some(&one)),
        h.state.layout_box(Some(&two)),
    );
    keep(&mut h, "TEST-2", 600, 500);
    let (mut c, t) = launch_on(&mut h, &one, PID);
    let r = frame_of(&h, t);
    assert_eq!(
        (r.x, r.y),
        (a.x + 600, a.y + 500),
        "TEST-2's place on TEST-1"
    );
    assert_eq!(asked(&h, t), (500, 400), "at the kept size");
    close(&mut h, &mut c, t);
    keep(&mut h, "TEST-2", 600, 500);
    let (mut c, t) = launch_on(&mut h, &two, PID);
    let r = frame_of(&h, t);
    assert_eq!((r.x, r.y), (b.x + 600, b.y + 500), "kept on TEST-2");
    close(&mut h, &mut c, t);
    keep(&mut h, "TEST-1", 1700, 300);
    let (_c, t) = launch_on(&mut h, &two, PID);
    let r = frame_of(&h, t);
    let area = h.state.usable_area(Some(&two));
    assert_eq!(
        (r.x, r.y),
        (area.right() - 500, b.y + 300),
        "moved inside TEST-2's work area"
    );
}

#[test]
fn a_start_handed_to_a_running_program_opens_its_window_on_the_starts_screen() {
    const HANDED: &str = "org.example.Handed";
    let mut h = one_screen();
    let one = h.state.scene.outputs()[0].clone();
    let two = h.output("TEST-2", 1280, 1024);
    let entry = "[Desktop Entry]\nType=Application\nName=Handed\nExec=true\nDBusActivatable=true\n";
    let id: reprisefs::apps::DesktopId = format!("{HANDED}.desktop").parse().unwrap();
    let entry = reprisefs::apps::parse_desktop(entry, &id).expect("an entry");
    h.state.app_index = vec![entry.clone()];
    keep_for(&mut h, HANDED, "TEST-2", 600, 500);
    h.pointer_to(300.0, 300.0);
    crate::spawn::record();
    h.state.launch_entry(&entry);
    h.pointer_to(f64::from(h.state.layout_box(Some(&two)).x + 300), 300.0);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, HANDED, 300, 200);
    let a = h.state.layout_box(Some(&one));
    assert_eq!(
        (frame_of(&h, t).x, frame_of(&h, t).y),
        (a.x + 600, a.y + 500)
    );
}

#[test]
fn a_start_handed_to_a_running_copy_by_its_own_means_opens_on_the_starts_screen_once() {
    const FORWARDED: &str = "org.example.Forwarded";
    const PID: i32 = i32::MAX - 4102;
    let mut h = one_screen();
    let one = h.state.scene.outputs()[0].clone();
    let two = h.output("TEST-2", 1280, 1024);
    let entry = "[Desktop Entry]\nType=Application\nName=Forwarded\nExec=true\n";
    let id: reprisefs::apps::DesktopId = format!("{FORWARDED}.desktop").parse().unwrap();
    let entry = reprisefs::apps::parse_desktop(entry, &id).expect("an entry");
    h.state.app_index = vec![entry.clone()];
    keep_for(&mut h, FORWARDED, "TEST-2", 600, 500);
    h.pointer_to(300.0, 300.0);
    crate::spawn::record_as(PID);
    h.state.launch_entry(&entry);
    assert_eq!(crate::spawn::recorded().len(), 1, "started by its Exec");
    let b = h.state.layout_box(Some(&two));
    h.pointer_to(f64::from(b.x + 300), 300.0);
    let mut older = h.connect();
    let t = h.map_toplevel(&mut older, FORWARDED, 300, 200);
    let a = h.state.layout_box(Some(&one));
    assert_eq!(
        (frame_of(&h, t).x, frame_of(&h, t).y),
        (a.x + 600, a.y + 500),
        "the window the running copy opens goes to TEST-1"
    );
    close(&mut h, &mut older, t);
    keep_for(&mut h, FORWARDED, "TEST-2", 600, 500);
    let next = h.map_toplevel(&mut older, FORWARDED, 300, 200);
    assert_eq!(
        (frame_of(&h, next).x, frame_of(&h, next).y),
        (b.x + 600, b.y + 500),
        "its next window opens at its kept place on TEST-2"
    );
}

#[test]
fn a_file_explorer_opens_with_a_running_copy_opens_on_the_screen_it_was_opened_from() {
    const FORWARDED: &str = "org.example.Forwarded";
    const PID: i32 = i32::MAX - 4103;
    const EXPLORER: i32 = i32::MAX - 4104;
    let mut h = one_screen();
    let one = h.state.scene.outputs()[0].clone();
    let two = h.output("TEST-2", 1280, 1024);
    let entry = "[Desktop Entry]\nType=Application\nName=Forwarded\nExec=true %u\n";
    let id: reprisefs::apps::DesktopId = format!("{FORWARDED}.desktop").parse().unwrap();
    h.state.app_index = vec![reprisefs::apps::parse_desktop(entry, &id).expect("an entry")];
    keep_for(&mut h, FORWARDED, "TEST-2", 600, 500);
    let mut ex = h.connect_as(EXPLORER);
    let explorer = h.map_toplevel(&mut ex, "reprise-explorer", 300, 200);
    h.state.focus_window(explorer.id);
    h.roundtrip(&mut ex);
    h.pointer_to(300.0, 300.0);
    crate::spawn::record_as(PID);
    let start = reprisebus::tray::Start {
        argv: vec!["true".into(), "/tmp/page.html".into()],
        app: Some(FORWARDED.into()),
        entry: true,
        ..Default::default()
    };
    h.state.start_asked(start, &[EXPLORER], None, |_| {});
    h.dispatch();
    assert_eq!(crate::spawn::recorded().len(), 1, "started by its Exec");
    let b = h.state.layout_box(Some(&two));
    h.pointer_to(f64::from(b.x + 300), 300.0);
    let mut older = h.connect();
    let t = h.map_toplevel(&mut older, FORWARDED, 300, 200);
    let a = h.state.layout_box(Some(&one));
    assert_eq!(
        (frame_of(&h, t).x, frame_of(&h, t).y),
        (a.x + 600, a.y + 500),
        "the window the running copy opens goes to TEST-1"
    );
}

#[test]
fn a_window_rule_place_and_size_beat_the_kept_ones() {
    let config = crate::config::Config {
        window_rules: vec![crate::windowrules::WindowRule {
            app_id: APP.into(),
            position: Some((40, 50)),
            size: Some((700, 500)),
            ..Default::default()
        }],
        ..Default::default()
    };
    let mut h = Harness::with_config(config);
    h.output("TEST-1", 1920, 1080);
    let mut c = h.connect();
    leave_at(&mut h, &mut c, (400, 300), (500, 400));
    let t = h.map_toplevel(&mut c, APP, 300, 200);
    let r = frame_of(&h, t);
    assert_eq!((r.x, r.y), (40, 50));
    assert_eq!(asked(&h, t), (700, 500));
}

#[test]
#[expect(clippy::field_reassign_with_default)]
fn with_remembering_off_nothing_is_kept_or_used() {
    let mut config = crate::config::Config::default();
    config.remember_windows = false;
    let mut h = Harness::with_config(config);
    h.output("TEST-1", 1920, 1080);
    let mut c = h.connect();
    leave_at(&mut h, &mut c, (400, 300), (500, 400));
    assert_eq!(h.state.wm.kept.get(&h.state.output_set(), APP), None);
    keep(&mut h, "TEST-1", 400, 300);
    let t = h.map_toplevel(&mut c, APP, 300, 200);
    assert_ne!((frame_of(&h, t).x, frame_of(&h, t).y), (400, 300));
}

#[test]
fn forgetting_drops_every_kept_place() {
    let mut h = one_screen();
    let mut c = h.connect();
    leave_at(&mut h, &mut c, (400, 300), (500, 400));
    h.state.forget_window_frames();
    assert_eq!(h.state.wm.kept.get(&h.state.output_set(), APP), None);
    let t = h.map_toplevel(&mut c, APP, 300, 200);
    assert_ne!((frame_of(&h, t).x, frame_of(&h, t).y), (400, 300));
}

#[test]
fn a_harness_forgetting_its_frames_leaves_another_harness_file_alone() {
    let kept = one_screen();
    std::fs::write(&kept.state.wm.kept.path, "kept").unwrap();
    let mut other = one_screen();
    other.state.forget_window_frames();
    crate::state::flush();
    assert_eq!(
        std::fs::read_to_string(&kept.state.wm.kept.path).unwrap(),
        "kept"
    );
}

#[test]
fn reloading_reads_the_file_and_drops_the_pending_write() {
    let mut h = one_screen();
    let mut c = h.connect();
    leave_at(&mut h, &mut c, (400, 300), (500, 400));
    let set = h.state.output_set();
    let mut imported = KeptFrames::empty(h.state.wm.kept.path.clone());
    let mut frame = h.state.wm.kept.get(&set, APP).cloned().unwrap();
    (frame.x, frame.y) = (40, 50);
    imported.store(&set, APP, frame.clone());
    std::fs::write(&imported.path, imported.text()).unwrap();
    h.state.reload_remembered();
    assert_eq!(h.state.wm.kept.get(&set, APP), Some(&frame));
    h.state.save_remembered();
    assert_eq!(
        std::fs::read_to_string(&imported.path).unwrap(),
        imported.text(),
        "the write that waited for the old frames is dropped"
    );
}

#[test]
fn each_tagged_window_of_an_app_reopens_at_its_own_place() {
    let mut h = one_screen();
    let mut c = h.connect();
    leave_at(&mut h, &mut c, (600, 500), (500, 400));
    let a = h.map_dialog(&mut c, APP, None, "note-a", (200, 200));
    let b = h.map_dialog(&mut c, APP, None, "note-b", (200, 200));
    h.state.move_to(a.id, 100, 120);
    h.state.move_to(b.id, 900, 140);
    close(&mut h, &mut c, a);
    close(&mut h, &mut c, b);
    let b = h.map_dialog(&mut c, APP, None, "note-b", (200, 200));
    let a = h.map_dialog(&mut c, APP, None, "note-a", (200, 200));
    assert_eq!((frame_of(&h, a).x, frame_of(&h, a).y), (100, 120));
    assert_eq!((frame_of(&h, b).x, frame_of(&h, b).y), (900, 140));
    let plain = h.map_toplevel(&mut c, APP, 300, 200);
    assert_eq!(
        (frame_of(&h, plain).x, frame_of(&h, plain).y),
        (600, 500),
        "an untagged window keeps the app's own place"
    );
}

#[test]
fn a_kept_apps_second_window_as_tall_as_the_work_area_opens_inside_it() {
    let mut h = one_screen();
    let mut c = h.connect();
    let area = h.state.usable_area(h.state.scene.outputs().first());
    leave_at(&mut h, &mut c, (area.x, area.y), (600, area.height));
    let t = h.map_toplevel(&mut c, APP, 300, 200);
    let first = frame_of(&h, t);
    assert_eq!(first.height, area.height, "the kept frame fills the height");
    let client = h.state.win(t.id).unwrap().geom.client;
    let t = h.map_toplevel(&mut c, APP, client.width, client.height);
    let r = frame_of(&h, t);
    assert_eq!((r.y, r.bottom()), (area.y, area.bottom()));
    assert!(r.x > first.x, "the second window still cascades: {r:?}");
}

fn switch_to(h: &mut Harness, i: reprisekit::interface::Interface) {
    let text = format!("[appearance]\ninterface = \"{}\"\n", i.as_str());
    crate::configwatch::reload(&mut h.state, crate::config::Config::parse(&text).unwrap());
}

/// The client size the compositor last asked of `t`.
fn asked_client(h: &Harness, t: Toplevel) -> (i32, i32) {
    let win = h.state.win(t.id).unwrap();
    let size = win.xdg().and_then(|x| x.with_pending_state(|s| s.size));
    size.map_or((0, 0), |s| (s.w, s.h))
}

#[test]
fn a_size_kept_under_one_interface_opens_at_the_same_client_size_under_the_others() {
    use reprisekit::interface::Interface::{self, Blue, Classic, Glass};
    use smithay::output::Scale;
    let all = [Classic, Blue, Glass];
    let outer = |i: Interface| {
        let m = reprisekit::interfaces::theme_for(i).metrics;
        crate::placement::frame_added(&m, reprisekit::frame::Chrome::WINDOW)
    };
    assert_ne!(outer(Classic), outer(Glass), "the frames differ");
    for scale in [1.0, 2.0] {
        let mut h = Harness::new();
        let o = h.output("TEST-1", 1920, 1080);
        o.change_current_state(None, None, Some(Scale::Fractional(scale)), None);
        h.state.update_layout();
        let mut c = h.connect();
        for from in all {
            for to in all.into_iter().filter(|&i| i != from) {
                switch_to(&mut h, from);
                let t = h.map_toplevel(&mut c, APP, 300, 200);
                resize(&mut h, &mut c, t, 420, 310);
                close(&mut h, &mut c, t);
                switch_to(&mut h, to);
                let t = h.map_toplevel(&mut c, APP, 300, 200);
                assert_eq!(
                    asked_client(&h, t),
                    (420, 310),
                    "kept under {from:?}, opened under {to:?} at scale {scale}"
                );
                close(&mut h, &mut c, t);
            }
        }
    }
}

#[test]
fn a_frame_size_from_an_older_file_opens_as_that_frame_once_and_is_kept_as_the_client_size() {
    let mut h = one_screen();
    switch_to(&mut h, reprisekit::interface::Interface::Glass);
    let set = h.state.output_set();
    let text = format!(
        "[\"{set}\".\"{APP}\"]\noutput = \"TEST-1\"\nx = 100\ny = 80\nwidth = 500\nheight = 400\n"
    );
    h.state.wm.kept = KeptFrames::parse(h.state.wm.kept.path.clone(), &text);
    assert!(!h.state.wm.kept.get(&set, APP).unwrap().client);
    let mut c = h.connect();
    let t = h.map_toplevel(&mut c, APP, 300, 200);
    assert_eq!(asked(&h, t), (500, 400), "the old size is the frame's");
    let client = asked_client(&h, t);
    assert!(
        client.0 < 500 && client.1 < 400,
        "{client:?} inside the frame"
    );
    h.resize_self(&mut c, t, client.0, client.1);
    close(&mut h, &mut c, t);
    let kept = h.state.wm.kept.get(&set, APP).unwrap();
    assert_eq!(
        (kept.width, kept.height, kept.client),
        (client.0, client.1, true)
    );
    let back = KeptFrames::parse(PathBuf::from("/nowhere"), &h.state.wm.kept.text());
    assert_eq!(
        back.get(&set, APP),
        Some(kept),
        "the file says the size is the client's"
    );
}

fn text_size(h: &mut Harness, size: u32) {
    let text = format!("[accessibility]\ntext_size = {size}\n");
    crate::configwatch::reload(&mut h.state, crate::config::Config::parse(&text).unwrap());
}

/// The client size and text size `APP`'s kept frame holds.
fn kept_size(h: &Harness) -> (i32, i32, u32) {
    let f = h.state.wm.kept.get(&h.state.output_set(), APP).unwrap();
    (f.width, f.height, f.text_size)
}

#[test]
fn a_size_is_kept_at_the_text_size_it_was_set_at_not_the_one_it_closed_at() {
    let mut h = one_screen();
    let mut c = h.connect();
    text_size(&mut h, 200);
    let t = h.map_toplevel(&mut c, APP, 300, 200);
    h.resize_self(&mut c, t, 1136, 656);
    text_size(&mut h, 100);
    close(&mut h, &mut c, t);
    assert_eq!(
        kept_size(&h),
        (1136, 656, 200),
        "a size set at 200 and closed under 100 is kept at 200"
    );
    let t = h.map_toplevel(&mut c, APP, 300, 200);
    h.resize_self(&mut c, t, 600, 400);
    text_size(&mut h, 200);
    close(&mut h, &mut c, t);
    assert_eq!(
        kept_size(&h),
        (600, 400, 100),
        "a size set at 100 and closed under 200 is kept at 100"
    );
}
