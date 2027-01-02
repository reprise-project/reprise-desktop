use std::time::Instant;

use reprisekit::classic::frame::Edges;

use crate::harness::{Harness, TestClient, Toplevel};
use crate::mapfocus::NOTE_APP_ID;
use crate::raster::Rect;
use crate::snap::ZoneLayout;
use crate::window::WindowId;

use super::{Lists, SavedApp, TitleSalt};

type Saved = (Lists, TitleSalt);

fn desk() -> (Harness, TestClient) {
    let mut h = Harness::new();
    h.output("DP-1", 1920, 1080);
    h.state.app_index = vec![
        reprisefs::apps::parse_desktop(
            "[Desktop Entry]\nType=Application\nName=Foot\nExec=foot\n",
            &"foot.desktop".parse().unwrap(),
        )
        .unwrap(),
    ];
    let c = h.connect();
    (h, c)
}

/// The session `h` would restore at the next login.
fn saved(h: &mut Harness) -> Saved {
    super::save(&mut h.state);
    let s = &h.state.session;
    (s.lists.clone(), s.salt)
}

/// A fresh desktop restoring `saved`, as if restore had just started its apps.
fn restoring((lists, salt): Saved) -> (Harness, TestClient) {
    let (mut h, c) = desk();
    let s = &mut h.state.session;
    (s.lists, s.salt) = (lists.clone(), salt);
    super::await_windows(&mut h.state, &lists.apps, &[], Instant::now());
    (h, c)
}

fn foot(h: &mut Harness, c: &mut TestClient, title: &str) -> WindowId {
    let t: Toplevel = h.map_titled(c, "foot", title, (500, 400));
    t.id
}

fn halves() -> ZoneLayout {
    ZoneLayout::parse("1|1").unwrap()
}

fn frame(h: &Harness, w: WindowId) -> Rect {
    h.state.win(w).unwrap().frame_rect()
}

/// Snaps `left` and `right` side by side and drags the border between them by `by` px.
fn pair_up(h: &mut Harness, c: &mut TestClient, left: WindowId, right: WindowId, by: i32) {
    let out = h.state.scene.outputs()[0].clone();
    h.state.apply_layout(&out, halves(), false, left, 0);
    h.state.apply_layout(&out, halves(), false, right, 1);
    h.roundtrip(c);
    drag_border(h, c, left, by);
}

fn drag_border(h: &mut Harness, c: &mut TestClient, left: WindowId, by: i32) {
    let x = f64::from(frame(h, left).right() - 1);
    h.pointer_to(x, 300.0);
    h.state.begin_resize(left, Edges::RIGHT);
    h.pointer_to(x + f64::from(by), 300.0);
    h.roundtrip(c);
    h.state.end_interaction();
    h.roundtrip(c);
}

/// A session with foot windows "left" and "right" snapped side by side, the border between them
/// moved, and one titled `loose` outside them when given.
fn snapped_pair_and(loose: Option<&str>) -> (Saved, [Rect; 2]) {
    let (mut h, mut c) = desk();
    if let Some(t) = loose {
        foot(&mut h, &mut c, t);
    }
    let left = foot(&mut h, &mut c, "left");
    let right = foot(&mut h, &mut c, "right");
    pair_up(&mut h, &mut c, left, right, 150);
    assert!(h.state.wm.snap.shares_group(left, right));
    let zones = [frame(&h, left), frame(&h, right)];
    assert_eq!(zones[0].width, zones[1].width + 300);
    (saved(&mut h), zones)
}

fn snapped_pair() -> (Saved, [Rect; 2]) {
    snapped_pair_and(None)
}

#[test]
fn the_state_file_holds_no_window_title_and_still_tells_the_windows_apart() {
    let path = crate::harness::scratch().join("title-marks.toml");
    crate::state::OWN_PATH.set(Some(path.clone()));
    let (mut h, mut c) = desk();
    let one = foot(&mut h, &mut c, "secret page one");
    let two = foot(&mut h, &mut c, "secret page two");
    let left = foot(&mut h, &mut c, "secret page left");
    let tabs = ["a", "b"].map(|t| foot(&mut h, &mut c, &format!("secret page {t}")));
    h.state.join_tabs(tabs[1], tabs[0], usize::MAX, false);
    let out = h.state.scene.outputs()[0].clone();
    h.state.apply_layout(&out, halves(), false, left, 0);
    h.state.move_to(one, 100, 100);
    h.state.move_to(two, 700, 300);
    h.roundtrip(&mut c);
    let places = [one, two, left].map(|w| frame(&h, w));
    saved(&mut h);
    crate::state::flush();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("[[session_tabs]]") && text.contains("[[session_snaps]]"));
    assert!(!text.contains("secret"), "{text}");

    let p = crate::state::load_from(&path);
    let salt = p.session_salt.expect("the file keeps its salt");
    let (mut h, mut c) = restoring((p.session_lists(), salt));
    let b = foot(&mut h, &mut c, "secret page b");
    let left = foot(&mut h, &mut c, "secret page left");
    let two = foot(&mut h, &mut c, "secret page two");
    let one = foot(&mut h, &mut c, "secret page one");
    let a = foot(&mut h, &mut c, "secret page a");
    h.roundtrip(&mut c);
    assert_eq!([one, two, left].map(|w| frame(&h, w)), places);
    assert_eq!(h.state.tabs.groups.members_of(a), [a, b]);
}

#[test]
fn a_two_tab_group_comes_back_in_its_order_with_its_tab_shown() {
    let (mut h, mut c) = desk();
    let a = foot(&mut h, &mut c, "a");
    let b = foot(&mut h, &mut c, "b");
    h.state.join_tabs(b, a, usize::MAX, false);
    h.state.select_tab(a);
    let s = saved(&mut h);
    assert_eq!(s.0.tabs.len(), 1);
    drop(h);

    let (mut h, mut c) = restoring(s);
    let b = foot(&mut h, &mut c, "b");
    assert!(h.state.tabs.groups.group_of(b).is_none(), "no group of one");
    let a = foot(&mut h, &mut c, "a");
    assert_eq!(h.state.tabs.groups.members_of(a), [a, b], "the saved tab order");
    assert_eq!(h.state.tabs.groups.shown_of(a), a, "the tab that showed");
}

fn depth(h: &Harness, w: WindowId) -> usize {
    let tree = h.state.win(w).unwrap().tree;
    let parent = h.state.scene.parent(tree).unwrap();
    let siblings = h.state.scene.children(parent);
    siblings.iter().position(|&n| n == tree.node()).unwrap()
}

#[test]
fn the_active_tab_back_after_a_window_over_its_groups_other_tab_stands_in_front() {
    let (mut h, mut c) = desk();
    let gamma = foot(&mut h, &mut c, "gamma");
    foot(&mut h, &mut c, "beta");
    let delta = foot(&mut h, &mut c, "delta");
    h.state.join_tabs(delta, gamma, usize::MAX, false);
    assert_eq!(h.state.focused, Some(delta));
    let s = saved(&mut h);
    drop(h);

    let (mut h, mut c) = restoring(s);
    let gamma = foot(&mut h, &mut c, "gamma");
    let beta = foot(&mut h, &mut c, "beta");
    h.state.focus_window(beta);
    let delta = foot(&mut h, &mut c, "delta");
    assert_eq!(h.state.tabs.groups.members_of(gamma), [gamma, delta]);
    assert_eq!(h.state.focused, Some(delta), "active at the save");
    assert!(depth(&h, delta) > depth(&h, beta));
}

#[test]
fn the_focused_tab_a_new_title_moves_to_its_own_group_stays_in_front() {
    let (mut h, mut c) = desk();
    for [one, two] in [["a", "b"], ["c", "d"]] {
        let one = foot(&mut h, &mut c, one);
        let two = foot(&mut h, &mut c, two);
        h.state.join_tabs(two, one, usize::MAX, false);
    }
    let (mut h, mut c) = restoring(saved(&mut h));
    let own = foot(&mut h, &mut c, "c");
    let guessed = foot(&mut h, &mut c, "a");
    let d = h.map_titled(&mut c, "foot", "~", (500, 400));
    h.state.focus_window(d.id);
    assert_eq!(h.state.tabs.groups.members_of(guessed), [guessed, d.id]);
    c.side.shells[d.shell].toplevel.set_title("d".into());
    h.roundtrip(&mut c);
    assert_eq!(h.state.tabs.groups.members_of(own), [own, d.id]);
    assert_eq!(h.state.focused, Some(d.id));
    assert!(depth(&h, d.id) > depth(&h, guessed));
}

#[test]
fn a_left_right_snap_pair_comes_back_into_its_zones_in_one_group() {
    let (s, zones) = snapped_pair();
    assert_eq!(s.0.snaps.len(), 1);
    let before = s.0.apps[0].windows[0].before.clone().unwrap();
    let (mut h, mut c) = restoring(s);
    let right = foot(&mut h, &mut c, "right");
    h.roundtrip(&mut c);
    assert!(h.state.wm.snap.group_of(right).is_some(), "snapped back alone");
    assert_eq!(frame(&h, right), zones[1]);
    let left = foot(&mut h, &mut c, "left");
    h.roundtrip(&mut c);
    assert!(h.state.wm.snap.shares_group(left, right), "one group again");
    assert_eq!(frame(&h, left), zones[0], "the left zone");
    assert_eq!(frame(&h, right), zones[1], "the right zone");
    h.state.unsnap(left);
    h.roundtrip(&mut c);
    assert_eq!(h.state.win(left).unwrap().client_size(), (500, 400), "as before the snap");
    assert_eq!((frame(&h, left).x, frame(&h, left).y), (before.x, before.y));
}

/// A session with windows of `apps` titled "a" and "b" in tabs in the left half, "right" beside
/// them at a moved border and "notes" loose.
fn tabs_in_a_half(apps: [&str; 4]) -> (Saved, [Rect; 2]) {
    let (mut h, mut c) = desk();
    index(&mut h, &apps);
    let titles = ["a", "b", "right", "notes"];
    let [a, b, right, _] =
        [0, 1, 2, 3].map(|i| h.map_titled(&mut c, apps[i], titles[i], (500, 400)).id);
    h.state.join_tabs(b, a, usize::MAX, false);
    pair_up(&mut h, &mut c, b, right, 150);
    let zones = [frame(&h, b), frame(&h, right)];
    (saved(&mut h), zones)
}

#[test]
fn a_tab_group_in_a_half_comes_back_there_and_shares_the_border_with_its_neighbour() {
    let apps = ["a", "b", "right", "notes"];
    let (s, zones) = tabs_in_a_half(apps);
    for (first, order) in [
        (&[][..], ["a", "b", "right"]),
        (&["b"], ["b", "right", "a"]),
        (&["right"], ["right", "b", "a"]),
        (&["a", "b"], ["b", "a", "right"]),
    ] {
        // Logged off again before the rest was back.
        let (mut h, mut c) = restoring(s.clone());
        index(&mut h, &apps);
        for app in first {
            back(&mut h, &mut c, app);
        }
        let (mut h, mut c) = restoring(saved(&mut h));
        let [one, two, three] = order.map(|app| back(&mut h, &mut c, app));
        h.roundtrip(&mut c);
        let at = |app| [one, two, three][order.iter().position(|&o| o == app).unwrap()];
        let (left, right) = (at("b"), at("right"));
        assert_eq!(h.state.tabs.groups.members_of(left), [at("a"), left], "{order:?}");
        assert_eq!([frame(&h, left), frame(&h, right)], zones, "{order:?}");
        drag_border(&mut h, &mut c, left, -300);
        let now = [frame(&h, left), frame(&h, right)];
        assert_eq!(now[0].right(), zones[0].right() - 300, "{order:?}");
        assert_eq!(now[1].x, now[0].right(), "{order:?}");
        h.state.unsnap(left);
        h.roundtrip(&mut c);
        assert_eq!(h.state.win(left).unwrap().client_size(), (500, 400), "{order:?}");
    }
}

#[test]
fn a_window_guessed_into_a_tab_group_in_a_half_leaves_it_for_the_place_its_title_names() {
    let (s, zones) = tabs_in_a_half(["foot"; 4]);
    for (title, tabbed) in [("notes", false), ("notes", true), ("right", true)] {
        let loose = title == "notes";
        let (mut h, mut c) = restoring(s.clone());
        let guess = h.map_titled(&mut c, "foot", "~", (500, 400));
        h.roundtrip(&mut c);
        assert_eq!(frame(&h, guess.id), zones[0], "the first tab's place");
        let b = tabbed.then(|| foot(&mut h, &mut c, "b"));
        if !loose {
            foot(&mut h, &mut c, "guessed into the right half");
        }
        h.state.select_tab(guess.id);
        c.side.shells[guess.shell].toplevel.set_title(title.into());
        h.roundtrip(&mut c);
        assert_eq!(h.state.wm.snap.group_of(guess.id).is_none(), loose);
        assert_eq!(h.state.win(guess.id).unwrap().snapped.is_none(), loose);
        let b = b.unwrap_or_else(|| foot(&mut h, &mut c, "b"));
        let right = if loose { foot(&mut h, &mut c, "right") } else { guess.id };
        h.roundtrip(&mut c);
        assert!(h.state.wm.snap.shares_group(b, right), "{title} tabbed {tabbed}");
        assert_eq!([frame(&h, b), frame(&h, right)], zones, "{title} tabbed {tabbed}");
    }
}

#[test]
fn snapped_windows_back_under_new_titles_fill_their_zones_in_saved_order() {
    let (s, zones) = snapped_pair();
    let (mut h, mut c) = restoring(s);
    let first = foot(&mut h, &mut c, "~");
    let second = foot(&mut h, &mut c, "~");
    h.roundtrip(&mut c);
    assert!(h.state.wm.snap.shares_group(first, second));
    assert_eq!([frame(&h, first), frame(&h, second)], zones);
}

#[test]
fn a_snapped_window_moves_to_the_zone_its_title_names_unless_the_user_moved_it() {
    for moved in [false, true] {
        let (s, zones) = snapped_pair();
        let (mut h, mut c) = restoring(s);
        let one = h.map_titled(&mut c, "foot", "~", (500, 400));
        let two = h.map_titled(&mut c, "foot", "~", (500, 400));
        h.roundtrip(&mut c);
        if moved {
            h.state.unsnap(two.id);
            h.roundtrip(&mut c);
        }
        let stood = frame(&h, two.id);
        c.side.shells[one.shell].toplevel.set_title("right".into());
        h.roundtrip(&mut c);
        h.roundtrip(&mut c);
        if moved {
            assert_eq!([frame(&h, one.id), frame(&h, two.id)], [zones[0], stood]);
            continue;
        }
        assert!(h.state.wm.snap.shares_group(one.id, two.id));
        assert_eq!([frame(&h, one.id), frame(&h, two.id)], [zones[1], zones[0]]);
        c.side.shells[two.shell].toplevel.set_title("left".into());
        h.roundtrip(&mut c);
        assert_eq!([frame(&h, one.id), frame(&h, two.id)], [zones[1], zones[0]]);
    }
}

#[test]
fn a_free_window_takes_the_zone_its_title_names_from_one_guessed_into_it() {
    for free_first in [false, true] {
        let (s, zones) = snapped_pair_and(Some("notes"));
        let (mut h, mut c) = restoring(s);
        let [notes, right, left] =
            std::array::from_fn(|_| h.map_titled(&mut c, "foot", "~", (500, 400)));
        h.roundtrip(&mut c);
        assert_eq!(frame(&h, notes.id), zones[0], "guessed into it");
        let mut titles = [(&notes, "notes"), (&left, "left"), (&right, "right")];
        if free_first {
            titles.swap(0, 1);
        }
        for (w, title) in titles {
            c.side.shells[w.shell].toplevel.set_title(title.into());
            h.roundtrip(&mut c);
            h.roundtrip(&mut c);
        }
        assert_eq!([frame(&h, left.id), frame(&h, right.id)], zones);
        assert!(h.state.wm.snap.shares_group(left.id, right.id));
        assert!(h.state.win(notes.id).unwrap().snapped.is_none());
    }
}

#[test]
fn a_window_that_maps_with_a_zones_title_puts_a_guess_out_unless_the_user_moved_it() {
    for moved in [false, true] {
        let (s, zones) = snapped_pair_and(Some("notes"));
        let (mut h, mut c) = restoring(s);
        let guess = foot(&mut h, &mut c, "~");
        h.roundtrip(&mut c);
        assert_eq!(frame(&h, guess), zones[0], "guessed into it");
        if moved {
            h.state.unsnap(guess);
            h.roundtrip(&mut c);
        }
        let stood = frame(&h, guess);
        let left = foot(&mut h, &mut c, "left");
        h.roundtrip(&mut c);
        let want = if moved { [zones[1], stood] } else { zones };
        assert_eq!([frame(&h, left), frame(&h, guess)], want);
    }
}

#[test]
fn a_window_moves_to_the_desktop_and_frame_its_title_names_unless_the_user_moved_it() {
    let (mut h, mut c) = desk();
    h.state.desktops.count = 2;
    let one = foot(&mut h, &mut c, "one");
    let two = foot(&mut h, &mut c, "two");
    h.state.move_to(one, 100, 100);
    h.state.move_to(two, 700, 300);
    h.state.move_to_desktop(&[two], 1);
    h.roundtrip(&mut c);
    let at = [frame(&h, one), frame(&h, two)];
    let s = saved(&mut h);
    for moved in [false, true] {
        let (mut h, mut c) = restoring(s.clone());
        h.state.desktops.count = 2;
        let a = h.map_titled(&mut c, "foot", "~", (500, 400));
        let b = h.map_titled(&mut c, "foot", "~", (500, 400));
        h.roundtrip(&mut c);
        if moved {
            h.state.move_to(b.id, 900, 500);
        }
        c.side.shells[a.shell].toplevel.set_title("two".into());
        h.roundtrip(&mut c);
        h.roundtrip(&mut c);
        let desktops = [a.id, b.id].map(|w| h.state.win(w).unwrap().desktop);
        match moved {
            true => {
                assert_eq!(desktops, [0, 1]);
                assert_eq!(frame(&h, a.id), at[0]);
            }
            false => {
                assert_eq!(desktops, [1, 0]);
                assert_eq!([frame(&h, a.id), frame(&h, b.id)], [at[1], at[0]]);
            }
        }
    }
}

#[test]
fn untitled_windows_fill_the_tab_group_first_and_then_the_snap_zones() {
    let (mut h, mut c) = desk();
    let a = foot(&mut h, &mut c, "a");
    let b = foot(&mut h, &mut c, "b");
    h.state.join_tabs(b, a, usize::MAX, false);
    let left = foot(&mut h, &mut c, "left");
    let right = foot(&mut h, &mut c, "right");
    let out = h.state.scene.outputs()[0].clone();
    h.state.apply_layout(&out, halves(), false, left, 0);
    h.state.apply_layout(&out, halves(), false, right, 1);
    let s = saved(&mut h);
    assert_eq!((s.0.tabs.len(), s.0.snaps.len()), (1, 1));
    let (mut h, mut c) = restoring(s);
    let w: Vec<WindowId> = (0..4).map(|_| foot(&mut h, &mut c, "~")).collect();
    h.roundtrip(&mut c);
    let snap = &h.state.wm.snap;
    let tabs = &h.state.tabs.groups;
    assert_eq!(tabs.members_of(w[0]), [w[0], w[1]]);
    assert!(snap.group_of(w[0]).is_none() && snap.group_of(w[1]).is_none());
    assert!(snap.shares_group(w[2], w[3]), "the next two the snap pair");
    assert!(tabs.group_of(w[2]).is_none() && tabs.group_of(w[3]).is_none());
}

#[test]
fn a_snap_group_goes_back_to_its_desktop() {
    let (mut s, _) = snapped_pair();
    s.0.snaps[0].desktop = 1;
    let (mut h, mut c) = restoring(s);
    let left = foot(&mut h, &mut c, "left");
    let right = foot(&mut h, &mut c, "right");
    assert_eq!(h.state.win(left).unwrap().desktop, 1);
    assert_eq!(h.state.win(right).unwrap().desktop, 1);
    assert!(h.state.wm.snap.shares_group(left, right));
}

#[test]
fn a_snap_group_whose_monitor_is_gone_opens_its_windows_unsnapped() {
    let (mut s, _) = snapped_pair();
    s.0.snaps[0].monitor = "Gone|Monitor|1".into();
    let (mut h, mut c) = restoring(s);
    let left = foot(&mut h, &mut c, "left");
    let right = foot(&mut h, &mut c, "right");
    assert!(h.state.wm.snap.group_of(left).is_none());
    assert!(h.state.wm.snap.group_of(right).is_none());
    assert!(h.state.win(left).unwrap().snapped.is_none());
}

#[test]
fn windows_that_name_their_argument_each_start_their_program_with_it() {
    let (mut h, mut c) = desk();
    let m = c.bind_window();
    for arg in ["/d/a.txt", "/d/b.txt"] {
        h.map_toplevel_after(&mut c, "foot", 500, 400, |h, c, t| {
            m.set_reopen(&c.side.shells[t.shell].toplevel, Some(arg.into()));
            h.roundtrip(c);
        });
    }
    foot(&mut h, &mut c, "untitled");
    let (Lists { apps, .. }, _) = saved(&mut h);
    let entry = &h.state.app_index[0];
    let argvs: Vec<Vec<String>> = super::start_argvs(&apps[0], entry, "")
        .into_iter()
        .map(|a| a.into_iter().map(|a| a.into_string().unwrap()).collect())
        .collect();
    assert_eq!(
        argvs,
        [vec!["foot", "/d/a.txt"], vec!["foot", "/d/b.txt"], vec!["foot"]],
        "one start per argument, one plain for the window naming none"
    );
    crate::spawn::record();
    let (mut h, _c) = desk();
    h.state.session.lists.apps = apps;
    super::restore_now(&mut h.state, &[]);
    assert_eq!(crate::spawn::recorded_restored(), 3);
}

#[test]
fn a_program_short_of_a_snapped_window_starts_again_as_a_restored_one() {
    let (mut h, mut c) = restoring(snapped_pair().0);
    crate::spawn::record();
    foot(&mut h, &mut c, "left");
    h.dispatch();
    crate::harness::clock::advance(super::RESTART_SETTLE);
    h.dispatch();
    assert_eq!(crate::spawn::recorded_restored(), 1);
}

/// Adds a desktop entry `id` to `h`'s app index, hidden from the Start menu when not `shown`.
fn install(h: &mut Harness, id: &str, shown: bool) {
    let hidden = if shown { "" } else { "NoDisplay=true\n" };
    let entry = format!("[Desktop Entry]\nType=Application\nName={id}\nExec={id}\n{hidden}");
    let parsed =
        reprisefs::apps::parse_desktop_any(&entry, &format!("{id}.desktop").parse().unwrap());
    h.state.app_index.push(parsed.unwrap());
}

/// The app ids `h` saves after mapping a window of each (app id, client pid) in `windows`.
fn saved_ids(h: &mut Harness, windows: &[(&str, i32)]) -> Vec<String> {
    let mut clients = Vec::new();
    for &(app, pid) in windows {
        let mut c = h.connect_as(pid);
        h.map_toplevel(&mut c, app, 400, 300);
        clients.push(c);
    }
    let (Lists { apps, .. }, _) = saved(h);
    apps.into_iter().map(|a| a.app_id).collect()
}

#[test]
fn a_hidden_helper_the_bus_started_is_not_saved_while_a_hidden_app_in_a_scope_is() {
    let (mut h, mut c) = desk();
    install(&mut h, "gimp", false);
    install(&mut h, "gcr-prompter", false);
    foot(&mut h, &mut c, "a");
    let ids = saved_ids(
        &mut h,
        &[("gimp", super::TEST_SCOPED_PID), ("gcr-prompter", super::TEST_BUS_HELPER_PID)],
    );
    assert_eq!(ids, ["foot", "gimp"]);
}

#[test]
fn a_flatpak_window_with_a_host_app_id_is_not_restored() {
    let (mut h, _c) = desk();
    let mut other = h.connect_in_flatpak("org.other.App");
    h.map_toplevel(&mut other, "foot", 400, 300);
    let mut unproven = h.connect_sandboxed();
    h.map_toplevel(&mut unproven, "foot", 400, 300);
    let mut snap = h.connect_in_snap("chromium_chromium");
    h.map_toplevel(&mut snap, "foot", 400, 300);
    let (Lists { apps, .. }, _) = saved(&mut h);
    assert!(apps.is_empty(), "nothing saved, got {apps:?}");
}

#[test]
fn a_window_left_out_keeps_no_zone_in_its_snap_group() {
    let (mut h, mut c) = desk();
    let left = foot(&mut h, &mut c, "left");
    let mut other = h.connect_in_flatpak("org.other.App");
    let right: Toplevel = h.map_titled(&mut other, "foot", "right", (500, 400));
    let out = h.state.scene.outputs()[0].clone();
    h.state.apply_layout(&out, halves(), false, left, 0);
    h.state.apply_layout(&out, halves(), false, right.id, 1);
    h.roundtrip(&mut c);
    h.roundtrip(&mut other);
    assert!(h.state.wm.snap.shares_group(left, right.id));
    let (Lists { apps, snaps, .. }, _) = saved(&mut h);
    let places: Vec<_> = (apps.iter().flat_map(|a| &a.windows)).map(|w| w.place).collect();
    assert_eq!((places, snaps.len()), (vec![super::Place::Zone(0, 0)], 1));
}

#[test]
fn a_snap_window_under_its_own_snap_entry_is_restored() {
    let (mut h, _c) = desk();
    let entry =
        "[Desktop Entry]\nType=Application\nName=Firefox\nExec=firefox\nStartupWMClass=firefox\n";
    let parsed =
        reprisefs::apps::parse_desktop_any(entry, &"firefox_firefox.desktop".parse().unwrap());
    h.state.app_index.push(parsed.unwrap());
    let mut firefox = h.connect_in_snap("firefox_firefox");
    h.map_toplevel(&mut firefox, "firefox", 400, 300);
    let (Lists { apps, .. }, _) = saved(&mut h);
    let ids: Vec<_> = apps.iter().map(|a| a.app_id.as_str()).collect();
    assert_eq!(ids, ["firefox"]);
}

#[test]
fn a_flatpak_window_under_its_own_app_id_is_restored() {
    let (mut h, _c) = desk();
    install(&mut h, "org.example.Chars", true);
    let mut chars = h.connect_in_flatpak("org.example.Chars");
    h.map_toplevel(&mut chars, "org.example.Chars", 400, 300);
    let (Lists { apps, .. }, _) = saved(&mut h);
    let ids: Vec<_> = apps.iter().map(|a| a.app_id.as_str()).collect();
    assert_eq!(ids, ["org.example.Chars"]);
}

#[test]
fn a_program_a_service_runs_is_saved_when_its_entry_is_shown() {
    let (mut h, _c) = desk();
    install(&mut h, "org.gnome.Papers", true);
    install(&mut h, "reprise-explorer", true);
    let ids = saved_ids(
        &mut h,
        &[
            ("org.gnome.Papers", super::TEST_BUS_APP_PID),
            ("reprise-explorer", super::TEST_FILE_MANAGER_PID),
        ],
    );
    assert_eq!(ids, ["org.gnome.Papers", "reprise-explorer"]);
}

#[test]
fn a_restored_window_naming_its_argument_goes_back_to_its_desktop() {
    let (mut h, mut c) = desk();
    let m = c.bind_window();
    let named = |h: &mut Harness, c: &mut TestClient, arg: &str| {
        h.map_toplevel_after(c, "foot", 500, 400, |h, c, t| {
            m.set_reopen(&c.side.shells[t.shell].toplevel, Some(arg.into()));
            h.roundtrip(c);
        })
    };
    h.state.desktops.count = 3;
    let a = named(&mut h, &mut c, "/d/a.txt");
    let b = named(&mut h, &mut c, "/d/b.txt");
    h.state.win_mut(a.id).unwrap().desktop = 1;
    h.state.win_mut(b.id).unwrap().desktop = 2;
    let s = saved(&mut h);
    let (mut h, mut c) = restoring(s);
    h.state.desktops.count = 3;
    let m = c.bind_window();
    let named = |h: &mut Harness, c: &mut TestClient, arg: &str| {
        h.map_toplevel_after(c, "foot", 500, 400, |h, c, t| {
            m.set_reopen(&c.side.shells[t.shell].toplevel, Some(arg.into()));
            h.roundtrip(c);
        })
    };
    let b = named(&mut h, &mut c, "/d/b.txt");
    let a = named(&mut h, &mut c, "/d/a.txt");
    assert_eq!(h.state.win(b.id).unwrap().desktop, 2);
    assert_eq!(h.state.win(a.id).unwrap().desktop, 1, "not only the first back");
}

#[test]
fn two_windows_of_one_program_naming_nothing_each_come_back_on_their_desktop_in_their_frame() {
    let (mut h, mut c) = desk();
    h.state.desktops.count = 2;
    let one = foot(&mut h, &mut c, "Untitled");
    let two = foot(&mut h, &mut c, "Untitled");
    h.state.move_to_desktop(&[two], 1);
    h.state.set_maximized(two, true);
    h.roundtrip(&mut c);
    let at = frame(&h, one);
    let s = saved(&mut h);
    assert_eq!(s.0.apps[0].starts(), [None]);
    let (mut h, mut c) = restoring(s);
    h.state.desktops.count = 2;
    let one = foot(&mut h, &mut c, "Untitled");
    let two = foot(&mut h, &mut c, "Untitled");
    h.roundtrip(&mut c);
    let win = |w| h.state.win(w).unwrap();
    assert_eq!((win(one).desktop, win(two).desktop), (0, 1));
    assert_eq!(frame(&h, one), at, "the first in its own frame");
    assert!(!win(one).maximized);
    assert!(win(two).maximized, "the second maximized");
}

#[test]
fn a_snapped_window_maximized_at_the_end_comes_back_maximized() {
    let (mut h, mut c) = desk();
    let left = foot(&mut h, &mut c, "left");
    let right = foot(&mut h, &mut c, "right");
    let out = h.state.scene.outputs()[0].clone();
    h.state.apply_layout(&out, halves(), false, left, 0);
    h.state.apply_layout(&out, halves(), false, right, 1);
    h.state.set_maximized(left, true);
    h.roundtrip(&mut c);
    let s = saved(&mut h);
    let places: Vec<_> = s.0.apps[0].windows.iter().map(|w| w.place).collect();
    assert_eq!(
        places,
        [super::Place::Loose, super::Place::Zone(0, 1)],
        "the maximized window left the snap group"
    );
    let (mut h, mut c) = restoring(s);
    let left = foot(&mut h, &mut c, "left");
    h.roundtrip(&mut c);
    assert!(h.state.win(left).unwrap().maximized);
    assert!(h.state.wm.snap.group_of(left).is_none());
}

#[test]
fn a_maximized_window_on_the_second_output_and_desktop_comes_back_there() {
    let two = |h: &mut Harness| {
        h.output("DP-2", 1440, 900);
        h.state.desktops.count = 2;
    };
    let (mut h, mut c) = desk();
    two(&mut h);
    let w = foot(&mut h, &mut c, "~");
    h.state.move_to(w, 2100, 50);
    h.state.move_to_desktop(&[w], 1);
    h.state.set_maximized(w, true);
    h.roundtrip(&mut c);
    let at = frame(&h, w);
    assert_eq!(at.x, 1920, "maximized on DP-2");
    let mut s = saved(&mut h);
    // A normal frame near the output's right edge: a maximized first buffer there would centre
    // past it.
    let kept = s.0.apps[0].windows[0].frame.as_mut().unwrap();
    (kept.x, kept.width) = (1400, 100);
    let (mut h, mut c) = restoring(s);
    two(&mut h);
    let w = foot(&mut h, &mut c, "~");
    h.roundtrip(&mut c);
    h.run_for(50);
    h.roundtrip(&mut c);
    let win = h.state.win(w).unwrap();
    assert_eq!((win.desktop, win.maximized), (1, true));
    assert_eq!(frame(&h, w), at);
}

#[test]
fn a_fixed_size_window_comes_back_in_its_place_at_the_size_it_has_now() {
    let fixed = |h: &mut Harness, c: &mut TestClient, (width, height): (i32, i32)| {
        let t = h.open_toplevel(c, "foot", |t| {
            t.set_min_size(width, height);
            t.set_max_size(width, height);
        });
        h.resize_self(c, t, width, height);
        h.roundtrip(c);
        t.id
    };
    let (mut h, mut c) = desk();
    h.output("DP-2", 1440, 900);
    let w = fixed(&mut h, &mut c, (300, 200));
    h.state.move_to(w, 3000, 50);
    let at = frame(&h, w);
    let s = saved(&mut h);
    let grown = Rect { x: 3360 - 456, width: at.width + 150, height: at.height + 100, ..at };
    for (screens, text_size, size, want, what) in [
        (2, 100, (300, 200), at, "as it was"),
        (2, 150, (450, 300), grown, "larger with the text, inside the screen"),
        (1, 100, (300, 200), Rect { x: at.x - 1920, ..at }, "without its screen"),
    ] {
        let (mut h, mut c) = restoring(s.clone());
        h.state.config.accessibility.text_size = text_size;
        if screens == 2 {
            h.output("DP-2", 1440, 900);
        }
        let w = fixed(&mut h, &mut c, size);
        assert_eq!(frame(&h, w), want, "{what}");
    }

    let (mut h, mut c) = desk();
    let first = fixed(&mut h, &mut c, (300, 200));
    let centred = frame(&h, first);
    h.state.destroy_window(first);
    let main = h.map_toplevel(&mut c, "foot", 500, 400);
    h.state.move_to(main.id, 40, 50);
    h.state.set_maximized(main.id, true);
    let s = saved(&mut h);
    let (mut h, mut c) = restoring(s);
    let splash = fixed(&mut h, &mut c, (300, 200));
    assert_eq!(frame(&h, splash), centred, "a splash ahead of a maximized window");
}

#[test]
fn restore_starts_a_program_at_most_32_times() {
    let windows = (0..200)
        .map(|i| super::SavedWindow { reopen: Some(format!("/d/{i}")), ..Default::default() });
    let foot = SavedApp {
        app_id: "foot".into(),
        entry: "foot.desktop".into(),
        windows: windows.chain([super::SavedWindow::default()]).collect(),
    };
    crate::spawn::record();
    let (mut h, _c) = desk();
    h.state.session.lists.apps = vec![foot];
    super::restore_now(&mut h.state, &[]);
    assert_eq!(crate::spawn::recorded().len(), super::MAX_STARTS);
}

#[test]
fn a_program_in_no_group_whose_own_windows_come_back_late_is_not_started_again() {
    let (mut h, mut c) = desk();
    for t in ["a", "b", "c"] {
        foot(&mut h, &mut c, t);
    }
    let (mut h, mut c) = restoring(saved(&mut h));
    foot(&mut h, &mut c, "a");
    assert_eq!(h.state.session.restoring.restart("foot", Instant::now()), 0, "none for b and c");
}

#[test]
fn two_windows_naming_one_folder_each_start_and_come_back_on_their_desktop_in_their_frame() {
    let named = |h: &mut Harness, c: &mut TestClient| {
        let m = c.bind_window();
        h.map_toplevel_after(c, "foot", 500, 400, |h, c, t| {
            m.set_reopen(&c.side.shells[t.shell].toplevel, Some("/etc".into()));
            h.roundtrip(c);
        })
        .id
    };
    let (mut h, mut c) = desk();
    h.state.desktops.count = 2;
    let wide = named(&mut h, &mut c);
    let other = named(&mut h, &mut c);
    h.state.move_to_desktop(&[wide], 1);
    h.state.set_maximized(wide, true);
    h.roundtrip(&mut c);
    let at = frame(&h, other);
    let s = saved(&mut h);
    assert_eq!(s.0.apps[0].starts(), [Some("/etc"), Some("/etc")]);
    let (mut h, mut c) = restoring(s);
    h.state.desktops.count = 2;
    // Both start at once: each plans the maximized window's place before either maps.
    let m = c.bind_window();
    let [one, two] =
        [(); 2].map(|_| h.open_toplevel(&mut c, "foot", |t| m.set_reopen(t, Some("/etc".into()))));
    for t in [one, two] {
        let (w, ht) = c.side.shells[t.shell].asked();
        h.resize_self(&mut c, t, w.max(500), ht.max(400));
    }
    h.roundtrip(&mut c);
    let win = |t: crate::harness::Toplevel| h.state.win(t.id).unwrap();
    assert_eq!((win(one).desktop, win(two).desktop), (1, 0));
    assert!(win(one).maximized, "the first back takes the maximized window's place");
    assert!(!win(two).maximized, "the second opens normal");
    assert_eq!(frame(&h, two.id), at, "in its own frame");
}

#[test]
fn a_program_maximizing_its_own_window_keeps_it_maximized_when_matched_by_order() {
    let (mut h, mut c) = desk();
    foot(&mut h, &mut c, "a");
    let b = foot(&mut h, &mut c, "b");
    h.state.set_maximized(b, true);
    h.roundtrip(&mut c);
    let (mut h, mut c) = restoring(saved(&mut h));
    let asks = |title: &'static str, max: bool| {
        move |t: &wayland_protocols::xdg::shell::client::xdg_toplevel::XdgToplevel| {
            t.set_title(title.into());
            if max {
                t.set_maximized();
            }
        }
    };
    let own = h.open_toplevel(&mut c, "foot", asks("new", true));
    let (w, ht) = c.side.shells[own.shell].asked();
    h.resize_self(&mut c, own, w.max(500), ht.max(400));
    let other = h.open_toplevel(&mut c, "foot", asks("other", false));
    let (w, ht) = c.side.shells[other.shell].asked();
    h.resize_self(&mut c, other, w.max(500), ht.max(400));
    h.roundtrip(&mut c);
    assert!(h.state.win(own.id).unwrap().maximized, "its client asked");
    assert!(!h.state.win(other.id).unwrap().maximized, "the normal saved window is left");
}

#[test]
fn a_restored_program_back_under_another_app_id_from_its_entrys_scope_takes_its_saved_place() {
    let (mut h, _c) = desk();
    install(&mut h, "gtk3-demo", true);
    h.state.desktops.count = 2;
    let mut x11 = h.connect_as(i32::MAX - 100);
    let old = h.map_toplevel(&mut x11, "Gtk3-demo", 500, 400).id;
    h.state.move_to_desktop(&[old], 1);
    h.roundtrip(&mut x11);
    let at = frame(&h, old);
    let s = saved(&mut h);
    assert_eq!(s.0.apps[0].app_id, "Gtk3-demo");
    let (mut h, _c) = restoring(s);
    h.state.desktops.count = 2;
    let mut other = h.connect_as(i32::MAX - 101);
    let unrelated = h.map_toplevel(&mut other, "gtk3-demo", 500, 400).id;
    let mut started = h.connect_as(super::TEST_RESTORED_DEMO_PID);
    let back = h.open_toplevel(&mut started, "gtk3-demo", |_| {});
    let planned = h.state.win(back.id).unwrap().placement.clone();
    assert_eq!(planned.and_then(|p| p.desktop), Some(1), "planned at its first configure");
    h.resize_self(&mut started, back, 500, 400);
    let back = back.id;
    let again = h.map_toplevel(&mut started, "gtk3-demo", 500, 400).id;
    h.roundtrip(&mut started);
    let desktop = |w| h.state.win(w).unwrap().desktop;
    assert_eq!(desktop(unrelated), 0, "a window from no restore scope");
    assert_eq!(desktop(back), 1, "the restore's window on its saved desktop");
    assert_eq!(frame(&h, back), at, "in its saved frame");
    assert_eq!(desktop(again), 0, "its saved window is taken");
}

#[test]
fn an_x11_window_drawing_its_own_shadow_is_saved_at_the_frame_it_shows_and_comes_back_there() {
    let (mut h, _c) = desk();
    let x = h.connect_x11();
    install(&mut h, "Gtk3-demo", true);
    let w = h.map_x11_csd(&x, "Gtk3-demo", (852, 699), [26, 26, 23, 29]);
    h.state.move_to(w, 560, 320);
    let s = saved(&mut h);
    let f = s.0.apps[0].windows[0].frame.clone().expect("a saved frame");
    assert_eq!((f.x, f.y, f.width, f.height), (586, 343, 800, 647), "the frame inside its shadow");
    drop(x);
    let (mut h, mut c) = restoring(s);
    let back = h.map_toplevel(&mut c, "Gtk3-demo", 500, 400).id;
    assert_eq!(frame(&h, back), Rect::new(586, 343, 800, 647));
}

#[test]
fn a_native_window_saved_at_the_work_areas_corner_comes_back_under_x11_with_its_shadow_outside() {
    for snapped in [false, true] {
        let (mut h, mut c) = desk();
        install(&mut h, "Gtk3-demo", true);
        let native = h.map_toplevel(&mut c, "Gtk3-demo", 800, 600).id;
        let area = h.state.usable_area(None);
        h.state.move_to(native, area.x, area.y);
        h.roundtrip(&mut c);
        let mut want = frame(&h, native);
        if snapped {
            let out = h.state.scene.outputs()[0].clone();
            h.state.apply_layout(&out, halves(), false, native, 0);
            h.roundtrip(&mut c);
        }
        let at = frame(&h, native);
        let mut s = saved(&mut h);
        if let Some(before) = &mut s.0.apps[0].windows[0].before {
            // From a higher screen.
            before.height = area.height + 200;
            want.height = area.height;
        }
        let (mut h, _c) = restoring(s);
        let x = h.connect_x11();
        let back = h.map_x11_csd(&x, "Gtk3-demo", (500, 400), [26, 26, 23, 29]);
        for frame in [at, want] {
            h.x11_settle(back);
            let win = h.state.win(back).unwrap();
            assert_eq!(win.shown_frame(win.frame_rect()), frame, "snapped {snapped}");
            h.state.unsnap(back);
        }
    }
}

/// A session holding two "Gtk3-demo" windows, as an X11 program saves them, titled "a" and "b",
/// arranged by `arrange`, and their frames.
fn demo_pair(arrange: impl FnOnce(&mut Harness, WindowId, WindowId)) -> (Saved, [Rect; 2]) {
    let (mut h, _c) = desk();
    install(&mut h, "gtk3-demo", true);
    let mut x11 = h.connect_as(i32::MAX - 100);
    let a = h.map_titled(&mut x11, "Gtk3-demo", "a", (500, 400)).id;
    let b = h.map_titled(&mut x11, "Gtk3-demo", "b", (500, 400)).id;
    arrange(&mut h, a, b);
    h.roundtrip(&mut x11);
    let frames = [frame(&h, a), frame(&h, b)];
    (saved(&mut h), frames)
}

/// `saved` restoring, and its windows titled "b" and "a" back natively as "gtk3-demo" from the
/// restore's app scope.
fn demo_pair_back(saved: Saved) -> (Harness, TestClient, WindowId, WindowId) {
    let (mut h, _c) = restoring(saved);
    install(&mut h, "gtk3-demo", true);
    let mut started = h.connect_as(super::TEST_RESTORED_DEMO_PID);
    let b = h.map_titled(&mut started, "gtk3-demo", "b", (500, 400)).id;
    let a = h.map_titled(&mut started, "gtk3-demo", "a", (500, 400)).id;
    h.roundtrip(&mut started);
    (h, started, a, b)
}

#[test]
fn a_tab_group_back_under_another_app_id_from_its_entrys_scope_regroups() {
    let (s, _) = demo_pair(|h, a, b| {
        h.state.join_tabs(b, a, usize::MAX, false);
        h.state.select_tab(a);
    });
    assert_eq!(s.0.tabs.len(), 1);
    let (h, _c, a, b) = demo_pair_back(s);
    assert_eq!(h.state.tabs.groups.members_of(a), [a, b], "the saved tab order");
    assert_eq!(h.state.tabs.groups.shown_of(a), a, "the tab that showed");
}

#[test]
fn a_snap_pair_back_under_another_app_id_from_its_entrys_scope_resnaps() {
    let (s, zones) = demo_pair(|h, a, b| {
        let out = h.state.scene.outputs()[0].clone();
        h.state.apply_layout(&out, halves(), false, a, 0);
        h.state.apply_layout(&out, halves(), false, b, 1);
    });
    assert_eq!(s.0.snaps.len(), 1);
    let (h, _c, a, b) = demo_pair_back(s);
    assert!(h.state.wm.snap.shares_group(a, b), "one group again");
    assert_eq!([frame(&h, a), frame(&h, b)], zones);
}

/// `h`'s app index with an entry per `ids`, each starting the program of its name.
fn index(h: &mut Harness, ids: &[&str]) {
    h.state.app_index = (ids.iter())
        .map(|id| {
            let text = format!("[Desktop Entry]\nType=Application\nName={id}\nExec={id}\n");
            reprisefs::apps::parse_desktop(&text, &format!("{id}.desktop").parse().unwrap())
                .unwrap()
        })
        .collect();
}

fn row(h: &Harness) -> Vec<String> {
    (h.state.bars[0].slots.iter())
        .flat_map(|s| &s.windows)
        .map(|&w| h.state.win(w).unwrap().app())
        .collect()
}

/// Windows of `ids` opened in order with the one at `active` focused, saved, and a fresh desktop
/// restoring them: the restore started those `started` keeps, and autostart brought back those
/// `own` keeps.
fn restoring_apps(
    ids: &[&str],
    active: usize,
    started: impl Fn(&str) -> bool,
    own: impl Fn(&str) -> bool,
) -> (Harness, TestClient) {
    restoring_arranged(ids, |h, open| h.state.focus_window(open[active]), started, own)
}

/// [`restoring_apps`] with the windows left as `arrange` puts them.
fn restoring_arranged(
    ids: &[&str],
    arrange: impl FnOnce(&mut Harness, &[WindowId]),
    started: impl Fn(&str) -> bool,
    own: impl Fn(&str) -> bool,
) -> (Harness, TestClient) {
    let (mut h, mut c) = desk();
    index(&mut h, ids);
    let open: Vec<WindowId> =
        (ids.iter()).map(|a| h.map_titled(&mut c, a, a, (500, 400)).id).collect();
    arrange(&mut h, &open);
    let (lists, salt) = saved(&mut h);
    drop(h);
    let (mut h, c) = desk();
    index(&mut h, &[ids, &["foot"]].concat());
    let s = &mut h.state.session;
    (s.lists, s.salt) = (lists.clone(), salt);
    let pick = |keep: &dyn Fn(&str) -> bool| -> Vec<SavedApp> {
        lists.apps.iter().filter(|a| keep(&a.app_id)).cloned().collect()
    };
    super::await_windows(&mut h.state, &pick(&started), &pick(&own), Instant::now());
    (h, c)
}

fn back(h: &mut Harness, c: &mut TestClient, app: &str) -> WindowId {
    h.map_titled(c, app, app, (500, 400)).id
}

#[test]
fn windows_back_in_another_order_take_their_saved_task_buttons_and_the_active_one_is_active() {
    // delta's own autostart brings it back, so the restore starts only the others.
    let (mut h, mut c) = restoring_apps(
        &["alpha", "bravo", "charlie", "delta"],
        2,
        |a| a != "delta",
        |a| a == "delta",
    );
    back(&mut h, &mut c, "delta");
    back(&mut h, &mut c, "foot");
    let alpha = back(&mut h, &mut c, "alpha");
    let charlie = back(&mut h, &mut c, "charlie");
    back(&mut h, &mut c, "bravo");
    h.state.redraw_taskbars();
    assert_eq!(
        row(&h),
        ["alpha", "foot", "bravo", "charlie", "delta"],
        "the saved order, with the window outside the restore keeping its place"
    );
    assert_eq!(h.state.focused, Some(charlie), "the window active at the save");
    h.state.anchor_units(vec![(vec![alpha], None, 0)]);
    assert_eq!(
        h.state.win(alpha).unwrap().restored_rank,
        None,
        "a dragged button keeps its new place"
    );
}

/// Window `app` from a program of its own.
fn back_alone(h: &mut Harness, app: &str) -> (TestClient, Toplevel) {
    let mut c = h.connect_as(i32::MAX - 200 - h.state.windows.len() as i32);
    let t = h.map_titled(&mut c, app, app, (500, 400));
    (c, t)
}

/// The app ids of the windows, the lowest first, on the screen and as the keyboard falls to them.
fn lying(h: &Harness) -> [Vec<String>; 2] {
    let app = |w: &WindowId| h.state.win(*w).unwrap().app();
    [
        crate::window::tests::stacking(h).iter().map(app).collect(),
        h.state.focus_order.iter().map(app).filter(|a| a != NOTE_APP_ID).collect(),
    ]
}

/// The app with the keyboard.
fn holder(h: &Harness) -> Option<String> {
    h.state.focused.and_then(|f| h.state.win(f)).map(|x| x.app())
}

#[test]
fn restored_windows_lie_as_they_lay_in_whatever_order_they_come_back() {
    type Arrange = fn(&mut Harness, &[WindowId]);
    let opened: Arrange = |_, _| {};
    let picked: Arrange = |h, w| h.state.focus_window(w[1]);
    let minimized: Arrange = |h, w| h.state.set_minimized(w[3], true);
    let written: Arrange = |h, w| {
        h.state.focus_window(w[2]);
        h.state.focus_window(w[3]);
    };
    let (ids, noted) =
        (["alpha", "bravo", "charlie", "delta"], ["alpha", "bravo", NOTE_APP_ID, "delta"]);
    for (ids, arrange, want) in [
        (ids, opened, ids),
        (ids, picked, ["alpha", "charlie", "delta", "bravo"]),
        (ids, minimized, ["delta", "alpha", "bravo", "charlie"]),
        (noted, written, noted),
    ] {
        let orders = [[3, 2, 1, 0], [1, 3, 0, 2], [0, 1, 2, 3], [2, 0, 3, 1], [0, 2, 1, 3]];
        for (order, locked) in orders.into_iter().flat_map(|o| [(o, false), (o, true)]) {
            let (mut h, _c) = restoring_arranged(&ids, arrange, |_| true, |_| false);
            if locked {
                crate::lockview::lock(&mut h.state);
            }
            let program = |i: &&usize| want[**i] != NOTE_APP_ID;
            let mut back = Vec::new();
            for n in 0..order.len() {
                back.push(back_alone(&mut h, want[order[n]]));
                let top = order[..=n].iter().filter(program).max().map(|&i| want[i]);
                assert_eq!(holder(&h).as_deref(), top, "{n} of {order:?}");
            }
            let programs: Vec<&str> = want.into_iter().filter(|a| *a != NOTE_APP_ID).collect();
            let [shown, keyed] = lying(&h);
            assert_eq!(shown, want, "back as {order:?}");
            assert_eq!(keyed, programs, "back as {order:?}");
            assert!(h.state.windows.iter().all(|x| x.attention.is_none()), "{order:?}");
            if locked {
                assert!(h.state.keyboard().current_focus().is_none(), "{order:?}");
                crate::lockview::unlock(&mut h.state);
                assert_eq!(holder(&h).as_deref(), programs.last().copied(), "{order:?}");
            }
            assert!(h.state.keyboard().current_focus().is_some(), "{order:?}, locked {locked}");
            h.state.destroy_window(h.state.focused.unwrap());
            let next = programs.iter().nth_back(1).copied();
            assert_eq!(holder(&h).as_deref(), next, "once that one closed, back as {order:?}");
        }
    }
}

#[test]
fn a_tab_group_lies_where_its_shown_tab_lay() {
    // delta shows alpha's group, so the group lies over bravo and under charlie.
    let group = |h: &mut Harness, w: &[WindowId]| {
        h.state.join_tabs(w[3], w[0], usize::MAX, false);
        h.state.focus_window(w[2]);
    };
    for order in [["alpha", "bravo", "charlie", "delta"], ["charlie", "alpha", "delta", "bravo"]] {
        let ids = ["alpha", "bravo", "charlie", "delta"];
        let (mut h, _c) = restoring_arranged(&ids, group, |_| true, |_| false);
        let back = order.map(|a| back_alone(&mut h, a));
        let of = |a: &str| back[order.iter().position(|o| *o == a).unwrap()].1.id;
        assert_eq!(h.state.tabs.groups.shown_of(of("alpha")), of("delta"), "{order:?}");
        let depths = ["bravo", "delta", "charlie"].map(|a| depth(&h, of(a)));
        assert!(depths.is_sorted(), "back as {order:?}: {depths:?}");
    }
}

#[test]
fn a_window_back_late_goes_over_none_the_user_used_since() {
    type Use = fn(&mut Harness, &mut TestClient, Toplevel);
    let click: Use = |h, _, alpha| {
        let (x, y) = h.state.win(alpha.id).unwrap().client_origin();
        h.click(f64::from(x) + 4.0, f64::from(y) + 4.0);
    };
    let typed: Use = |h, _, _| h.tap_key(30);
    let typed_and_left: Use = |h, c, _| {
        h.tap_key(30);
        let own = h.map_toplevel(c, "foot", 500, 400);
        h.state.focus_window(own.id);
    };
    let desktop: Use = |h, _, _| {
        h.tap_key(30);
        h.click(1800.0, 900.0);
    };
    for (what, used, want, front) in [
        ("clicked", click, vec!["bravo", "alpha"], Some("alpha")),
        ("typed into", typed, vec!["bravo", "alpha"], Some("alpha")),
        ("typed into and left", typed_and_left, vec!["bravo", "alpha", "foot"], Some("foot")),
        ("typed into, then the desktop pressed", desktop, vec!["bravo", "alpha"], None),
    ] {
        let (mut h, mut c) = restoring_apps(&["alpha", "bravo"], 1, |_| true, |_| false);
        let (_a, alpha) = back_alone(&mut h, "alpha");
        used(&mut h, &mut c, alpha);
        let (_b, bravo) = back_alone(&mut h, "bravo");
        assert_eq!(lying(&h), [want.clone(), want], "{what}");
        assert_eq!(holder(&h).as_deref(), front, "{what}");
        assert!(h.state.win(bravo.id).unwrap().attention.is_some(), "{what}");
    }
}

#[test]
fn a_question_of_a_restored_window_under_another_flashes_the_button_of_its_window() {
    for charlie_first in [false, true] {
        let (mut h, _c) = restoring_apps(&["alpha", "bravo", "charlie"], 2, |_| true, |_| false);
        let mut charlie = charlie_first.then(|| back_alone(&mut h, "charlie"));
        let (mut b, bravo) = back_alone(&mut h, "bravo");
        let asks = h.map_modal(&mut b, "bravo", bravo, (200, 100));
        let (_a, alpha) = back_alone(&mut h, "alpha");
        assert!(crate::window::tests::above(&h, bravo.id, alpha.id));
        let lit = |h: &Harness| h.state.win(bravo.id).unwrap().attention.is_some();
        if charlie.is_none() {
            assert_eq!((h.state.focused, lit(&h)), (Some(asks.id), false), "in front so far");
            charlie = Some(back_alone(&mut h, "charlie"));
        }
        assert_eq!(h.state.focused, charlie.map(|(_, t)| t.id), "{charlie_first}");
        assert!(lit(&h), "{charlie_first}");
        assert!(crate::window::tests::above(&h, asks.id, bravo.id));
    }
}

#[test]
fn a_restored_window_waits_under_a_listed_programs_box() {
    let (mut h, mut c) = restoring_apps(&["alpha", "bravo"], 1, |_| true, |_| false);
    back(&mut h, &mut c, "alpha");
    let mut wallet = h.connect_as(crate::mapfocus::TEST_LISTED_PROMPT_PID);
    let asks = h.map_modal_of(&mut wallet, "org.kde.ksecretd", None, (300, 200));
    assert_eq!(h.state.focused, Some(asks.id));
    let bravo = back(&mut h, &mut c, "bravo");
    assert_eq!(h.state.focused, Some(asks.id));
    drop(wallet);
    h.until("the box goes", |s| s.windows.len() == 2);
    assert_eq!(h.state.focused, Some(bravo), "the window active at the save");
}

#[test]
fn the_saved_active_window_leaves_the_keyboard_where_a_user_turn_put_it() {
    let (mut h, mut c) = restoring_apps(&["alpha", "bravo"], 1, |_| true, |_| false);
    back(&mut h, &mut c, "alpha");
    // The user moves to the taskbar by key before the window active at the save is back.
    h.state.turns.key_to(None, false);
    h.state.focus_taskbar(false);
    let bravo = back(&mut h, &mut c, "bravo");
    assert_ne!(h.state.focused, Some(bravo), "the window active at the save");
    assert!(h.state.bar_shared.keys.is_some(), "the keyboard stays on the taskbar");
}

#[test]
fn the_saved_active_window_has_the_keyboard_once_a_box_of_reprises_own_closes() {
    let (mut h, mut c) = restoring_apps(&["alpha", "bravo"], 1, |_| true, |_| false);
    back(&mut h, &mut c, "alpha");
    let why = crate::dialog::Dialog::error("Turn Off", "It failed.".into());
    h.state.open_dialog(why);
    let bravo = back(&mut h, &mut c, "bravo");
    assert!(h.state.dialogs.active, "an Enter still closes the box");
    h.state.close_dialog_at(0);
    assert_eq!(h.state.focused, Some(bravo));
}

#[test]
fn a_window_of_an_app_the_restore_left_out_is_weighed_as_any_window() {
    // bravo is excluded now: neither the restore nor its own autostart brings it back.
    let (mut h, mut c) = restoring_apps(&["alpha", "bravo"], 0, |a| a == "alpha", |_| false);
    back(&mut h, &mut c, "alpha");
    let bravo = back(&mut h, &mut c, "bravo");
    let win = h.state.win(bravo).unwrap();
    assert_eq!(win.restored_rank, None);
    assert!(
        h.state.focused == Some(bravo) || win.attention.is_some(),
        "it takes the keyboard or flags its button"
    );
}

#[test]
fn a_document_shortcut_does_not_start_again_with_the_session() {
    // Such an entry is a window's when its `StartupWMClass` names the program its file runs in.
    let (mut h, mut c) = desk();
    foot(&mut h, &mut c, "game");
    let (Lists { apps, .. }, _) = saved(&mut h);
    let mut entry = h.state.app_index[0].clone();
    assert_eq!(super::start_argvs(&apps[0], &entry, "").len(), 1);
    entry.exec_line = "xdg-open /home/u/game.exe".into();
    assert!(super::start_argvs(&apps[0], &entry, "").is_empty());
}
