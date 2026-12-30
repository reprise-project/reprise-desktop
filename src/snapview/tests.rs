use crate::harness::keys::*;
use crate::snap::{ActiveLayout, ZoneLayout};

use super::groups::{followed, partner_sides};
use super::*;
use crate::harness::{Harness, LEFT};
use crate::snappickerview::{PickCell, pick};
use reprisekit::controls::menu::MenuItem;

const WORK: Rect = Rect::new(0, 0, 1920, 1032);

fn all(_: WindowId) -> bool {
    true
}

fn k(output: &str) -> (String, usize) {
    (output.to_string(), 0)
}

fn halves() -> ZoneLayout {
    ZoneLayout::parse("1|1").unwrap()
}

#[test]
fn a_grouped_window_is_tiled_until_it_maximizes() {
    let sides = Some(Edges::LEFT | Edges::TOP);
    assert_eq!(tiled(false, false, sides), Edges::LEFT | Edges::TOP);
    assert_eq!(tiled(true, false, sides), Edges::NONE, "maximized has its own state");
    assert_eq!(tiled(false, true, sides), Edges::NONE, "and fullscreen");
    assert_eq!(tiled(false, false, None), Edges::NONE, "out of every group");
}

#[test]
fn a_snapped_window_is_tiled_on_the_area_edge_and_against_neighbours() {
    let (a, b) = (WindowId::next(), WindowId::next());
    let outer = Edges::RIGHT | Edges::TOP | Edges::BOTTOM;
    let mut s = Snapping::default();
    s.new_group(a, "DP-1", &halves(), Splits::new(&halves(), WORK), 1);
    assert_eq!(s.tiled_sides(a, &all), Some(outer), "a right half alone");
    s.join_group(a, b, 0);
    assert_eq!(s.tiled_sides(a, &all), Some(outer | Edges::LEFT), "beside a left half");
    assert_eq!(s.tiled_sides(a, &|m| m != b), Some(outer), "the left half off screen");
    assert_eq!(s.tiled_sides(WindowId::next(), &all), None);

    let quarters = ZoneLayout::parse("1:2|1:2").unwrap();
    let (c, d) = (WindowId::next(), WindowId::next());
    let mut s = Snapping::default();
    s.new_group(c, "DP-1", &quarters, Splits::new(&quarters, WORK), 2);
    assert_eq!(
        s.tiled_sides(c, &all),
        Some(Edges::TOP | Edges::RIGHT),
        "a top right quarter alone"
    );
    s.join_group(c, d, 3);
    assert_eq!(
        s.tiled_sides(c, &all),
        Some(Edges::TOP | Edges::RIGHT | Edges::BOTTOM),
        "above a bottom right quarter"
    );
    assert_eq!(s.tiled_sides(d, &all), Some(Edges::BOTTOM | Edges::RIGHT | Edges::TOP));
}

#[test]
fn a_snapped_pair_stays_tiled_facing_each_other_across_a_desktop_switch() {
    use smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::State as Xdg;
    let mut h = crate::harness::Harness::new();
    let out = h.output("TEST-1", 1024, 768);
    let (mut c, a) = h.client("a", 300, 200);
    let b = h.map_toplevel(&mut c, "b", 300, 200);
    h.state.set_desktop_count(2);
    h.state.apply_layout(&out, halves(), false, a.id, 0);
    h.state.apply_layout(&out, halves(), false, b.id, 1);
    h.roundtrip(&mut c);
    h.state.sync_tiled();
    let faces = |h: &crate::harness::Harness| {
        let states = |w: WindowId, s: Xdg| {
            let t = h.state.win(w).and_then(Window::xdg).expect("an xdg window");
            t.with_pending_state(|p| p.states.contains(s))
        };
        (states(a.id, Xdg::TiledRight), states(b.id, Xdg::TiledLeft))
    };
    assert_eq!(faces(&h), (true, true), "the halves face each other");
    h.state.switch_desktop(1);
    h.state.sync_tiled();
    assert_eq!(faces(&h), (true, true), "kept while desktop 2 shows");
    h.state.switch_desktop(0);
    h.state.sync_tiled();
    assert_eq!(faces(&h), (true, true), "and back on desktop 1");
}

#[test]
fn groups_record_their_arrangement() {
    let (a, b) = (WindowId::next(), WindowId::next());
    let mut s = Snapping::default();
    let g = s.new_group(a, "DP-1", &halves(), Splits::new(&halves(), WORK), 0);
    s.join_group(a, b, 1);
    assert_eq!(s.group_of(b), Some(g));
    let r: Vec<_> = s.recents.iter().cloned().collect();
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].members, vec![(0, a), (1, b)]);
    s.active.insert(k("DP-1"), ActiveLayout::new(halves(), true, WORK));
    s.key_zone(b, "DP-1", WORK, 0, false, &[a, b]);
    assert_eq!(s.group_of(b), Some(g), "a step inside its own group keeps it");
}

#[test]
fn a_drop_into_the_active_layout_joins_its_group() {
    let (a, b, c, d) = (WindowId::next(), WindowId::next(), WindowId::next(), WindowId::next());
    let mut s = Snapping::default();
    let quarters = ZoneLayout::parse("1:2|1:2").unwrap();
    s.apply(a, "DP-1", quarters.clone(), true, true, WORK, 0, all);
    let g = s.group_of(a);
    s.apply(b, "DP-1", quarters.clone(), true, true, WORK, 2, all);
    assert_eq!(s.group_of(b), g, "the quarters' group");
    assert_eq!(s.free_zones(b, 4, |_| true), vec![1, 3]);
    s.apply(c, "DP-1", quarters.clone(), true, true, WORK, 2, all);
    assert_eq!(s.group_of(c), g);
    assert_eq!(s.group_of(b), g, "covered, still in its zone");
    assert_eq!([a, b, c].map(|w| s.is_covered(w, &[a, b, c])), [false, true, false]);
    assert_eq!([a, b, c].map(|w| s.is_covered(w, &[c, b])), [false, false, true], "b raised");
    s.apply(d, "DP-1", halves(), true, true, WORK, 0, all);
    assert_ne!(s.group_of(d), g, "another layout starts a group");
    s.apply(b, "DP-1", halves(), true, false, WORK, 1, all);
    assert_ne!(s.group_of(b), s.group_of(d), "a suggestion's pick starts its own");
}

#[test]
fn a_layout_with_no_member_on_screen_is_not_active() {
    let (a, b) = (WindowId::next(), WindowId::next());
    let mut s = Snapping::default();
    let quarters = ZoneLayout::parse("1:2|1:2").unwrap();
    s.apply(a, "DP-1", quarters.clone(), true, true, WORK, 0, all);
    // `a` minimized, or another desktop shown.
    let away = |m: WindowId| m != a;
    let (layout, explicit, _) = s.active_target("DP-1", WORK, &away);
    assert_eq!(layout, halves(), "the halves, as with no layout");
    assert!(!explicit, "no zone targets");
    assert_eq!(
        s.outlined_target(
            "DP-1",
            WORK,
            repriseconf::config::SNAP_DISTANCE_DEFAULT,
            true,
            None,
            crate::snap::EVERY_SIDE,
            (&mut true, false),
            None,
            500,
            300,
            &away
        ),
        None,
        "a release off the edges drops nowhere"
    );
    assert!(
        (s.outlined_target(
            "DP-1",
            WORK,
            repriseconf::config::SNAP_DISTANCE_DEFAULT,
            true,
            None,
            crate::snap::EVERY_SIDE,
            (&mut true, false),
            None,
            500,
            300,
            &all
        ))
        .is_some(),
        "with `a` on screen it drops into a quarter"
    );
    s.apply(b, "DP-1", quarters, true, true, WORK, 1, away);
    assert_ne!(s.group_of(b), s.group_of(a), "`b` joins no hidden group");
}

#[test]
fn a_member_moved_to_another_desktop_leaves_its_group() {
    let (a, b, c) = (WindowId::next(), WindowId::next(), WindowId::next());
    let mut s = Snapping::default();
    let g = s.new_group(a, "DP-1", &halves(), Splits::new(&halves(), WORK), 0);
    s.join_group(a, b, 1);
    s.join_group(a, c, 1);
    let on = |b_at: Option<usize>| move |w: WindowId| if w == b { b_at } else { Some(0) };
    s.settle_desktops(on(None));
    assert_eq!(s.group_of(b), Some(g), "on every desktop: stays");
    s.settle_desktops(on(Some(0)));
    assert_eq!(s.group_of(b), Some(g), "still on the group's desktop");
    s.settle_desktops(on(Some(1)));
    assert_eq!(s.group_of(b), None, "moved to the second desktop");
    assert_eq!(s.group_of(a), Some(g));
    assert_eq!(s.group_of(c), Some(g));
    s.settle_desktops(|_| Some(1));
    assert_eq!(s.group_of(a), None);
    assert!(!s.active.contains_key(&k("DP-1")), "the layout went with the last member");
}

#[test]
fn a_group_on_every_desktop_moves_to_the_desktop_shown() {
    let (a, b, c) = (WindowId::next(), WindowId::next(), WindowId::next());
    let mut s = Snapping::default();
    let thirds = ZoneLayout::parse("1|1|1").unwrap();
    s.apply(a, "DP-1", halves(), true, true, WORK, 0, all);
    s.apply(b, "DP-1", halves(), true, true, WORK, 1, all);
    let g = s.group_of(a).expect("snapped");
    s.desktop = 2;
    s.apply(c, "DP-1", thirds.clone(), true, true, WORK, 0, all);
    let sticky = |w: WindowId| (w == c).then_some(2);
    s.desktop = 1;
    s.settle_desktops(sticky);
    assert_eq!((s.group_of(a), s.group_of(b)), (Some(g), Some(g)));
    let on_1 = |m: WindowId| m != c;
    assert_eq!(s.active_target("DP-1", WORK, &on_1).0, halves());
    assert_eq!(
        s.landing("DP-1", &halves(), true, WORK, &on_1).0,
        Some(g),
        "a drop on the second desktop joins it"
    );
    assert!(!s.active.contains_key(&k("DP-1")), "the first desktop's layout went with it");
    s.desktop = 2;
    s.settle_desktops(sticky);
    assert_eq!(
        s.active_target("DP-1", WORK, &all).0,
        thirds,
        "the third desktop keeps its own layout"
    );
    assert_eq!(s.group_of(a), Some(g));
}

#[test]
fn a_group_with_a_member_on_one_desktop_stays_there() {
    let (a, b) = (WindowId::next(), WindowId::next());
    let mut s = Snapping::default();
    s.apply(a, "DP-1", halves(), true, true, WORK, 0, all);
    s.apply(b, "DP-1", halves(), true, true, WORK, 1, all);
    let g = s.group_of(a).expect("snapped");
    s.desktop = 1;
    s.settle_desktops(|w| (w == b).then_some(0));
    assert_eq!((s.group_of(a), s.group_of(b)), (Some(g), Some(g)));
    let only_a = |m: WindowId| m == a;
    assert_eq!(
        s.landing("DP-1", &halves(), true, WORK, &only_a).0,
        None,
        "`b` is not on the second desktop: the group does not count there"
    );
    assert!(s.active.contains_key(&k("DP-1")));
}

#[test]
fn each_desktop_keeps_its_own_layout() {
    let (a, b) = (WindowId::next(), WindowId::next());
    let mut s = Snapping::default();
    let quarters = ZoneLayout::parse("1:2|1:2").unwrap();
    let thirds = ZoneLayout::parse("1|1|1").unwrap();
    s.apply(a, "DP-1", quarters.clone(), true, true, WORK, 0, all);
    // `a` is off screen.
    s.desktop = 1;
    let away = |m: WindowId| m != a;
    s.apply(b, "DP-1", thirds.clone(), true, true, WORK, 2, away);
    assert_eq!(s.active_target("DP-1", WORK, &away).0, thirds);
    s.desktop = 0;
    let back = |m: WindowId| m != b;
    let (layout, explicit, _) = s.active_target("DP-1", WORK, &back);
    assert_eq!(layout, quarters, "the first desktop's pick stayed");
    assert!(explicit);
    s.forget_window(b);
    assert!(
        !s.active.contains_key(&("DP-1".into(), 1)),
        "the second desktop's layout went with its last window"
    );
    assert!(s.active.contains_key(&k("DP-1")));
}

#[test]
fn a_suggestions_pick_brings_back_only_members_that_can_fill_a_zone() {
    let (a, b, c, d) = (WindowId::next(), WindowId::next(), WindowId::next(), WindowId::next());
    let mut s = Snapping::default();
    let thirds = ZoneLayout::parse("1|1|1").unwrap();
    let sug = Suggestion {
        layout: thirds,
        // `c` claims zone 1 first; `d` cannot fill one.
        filled: vec![(1, c), (1, b), (2, d), (0, a)],
    };
    let fills = |m: WindowId| m != d;
    let SuggestionPick { zones, members } =
        (s.apply_suggestion(a, "DP-1", &sug, WORK, 0, all, fills)).unwrap();
    assert_eq!(members, vec![(c, zones[1])], "one member per zone");
    assert_eq!(s.group_of(c), s.group_of(a));
    assert_eq!(s.group_of(b), None);
    assert_eq!(s.group_of(d), None, "it claims no zone");
    assert_eq!(s.free_zones(a, 3, all), vec![2]);
    assert!(
        (s.apply_suggestion(a, "DP-1", &sug, WORK, 5, all, fills)).is_none(),
        "a zone the layout lacks"
    );
}

#[test]
fn a_corner_drop_outlines_where_it_lands_with_two_groups() {
    let (a, b, c) = (WindowId::next(), WindowId::next(), WindowId::next());
    let mut s = Snapping::default();
    let quarters = ZoneLayout::parse("1:2|1:2").unwrap();
    s.apply(a, "DP-1", quarters.clone(), true, true, WORK, 1, all);
    // The same layout again starts a newer group.
    s.apply(b, "DP-1", quarters.clone(), true, false, WORK, 0, all);
    s.move_splits(a, WORK, &[(true, 960, 1100)]);
    // The top-right corner.
    let (target, outline) = s
        .outlined_target(
            "DP-1",
            WORK,
            repriseconf::config::SNAP_DISTANCE_DEFAULT,
            true,
            None,
            crate::snap::EVERY_SIDE,
            (&mut true, false),
            None,
            1919,
            0,
            &all,
        )
        .unwrap();
    assert_eq!(target, Target::Corner { quarter: 2 });
    assert_eq!(outline, Rect::new(1100, 0, 820, 516), "the moved group's cut");
    let (layout, _, zone) = s.target_layout("DP-1", WORK, target, &all).unwrap();
    let (joins, _) = s.landing("DP-1", &layout, true, WORK, &all);
    assert_eq!(joins, s.group_of(a));
    let landed = s.apply(c, "DP-1", layout, true, true, WORK, zone, all);
    assert_eq!(landed.map(|z| z[2]), Some(outline));
    assert_eq!(s.group_of(c), joins, "in the group the outline showed");
}

#[test]
fn a_suggestion_tile_outlines_where_its_pick_lands() {
    let (a, b, c) = (WindowId::next(), WindowId::next(), WindowId::next());
    let mut s = Snapping::default();
    let quarters = ZoneLayout::parse("1:2|1:2").unwrap();
    s.apply(a, "DP-1", quarters.clone(), true, true, WORK, 1, all);
    s.apply(b, "DP-1", quarters.clone(), true, false, WORK, 0, all);
    s.move_splits(a, WORK, &[(true, 960, 1100)]);
    let (joins, tile) = s.landing("DP-1", &quarters, false, WORK, &all);
    assert_eq!(joins, None, "a suggestion starts its own group");
    assert_eq!(tile[2].x, 1100, "cut as the active layout is");
    let landed = s.apply(c, "DP-1", quarters, true, false, WORK, 2, all);
    assert_eq!(landed, Some(tile));
}

#[test]
fn a_key_step_joins_the_group_a_drop_joins() {
    let (a, b) = (WindowId::next(), WindowId::next());
    let mut s = Snapping::default();
    let quarters = ZoneLayout::parse("1:2|1:2").unwrap();
    s.apply(a, "DP-1", quarters.clone(), true, true, WORK, 0, all);
    s.apply(b, "DP-1", quarters, true, false, WORK, 1, all);
    s.move_splits(a, WORK, &[(true, 960, 1100)]);
    let outline = s.active[&k("DP-1")].clone().splits.zones(WORK).to_vec();
    // b leaves its own, newer group for a's.
    assert_eq!(s.key_zone(b, "DP-1", WORK, 2, false, &[a, b]).map(|l| l.zones), Some(outline));
    assert_eq!(s.group_of(b), s.group_of(a));
    assert_eq!(s.key_zone(b, "DP-1", WORK, 4, false, &[a, b]), None, "no fifth zone");
}

#[test]
fn a_super_arrow_step_swaps_with_the_member_holding_the_zone() {
    let (x, y, z) = (WindowId::next(), WindowId::next(), WindowId::next());
    let mut s = Snapping::default();
    let half_quarters = ZoneLayout::parse("1|1:2").unwrap();
    for (w, zone) in [(x, 0), (y, 1), (z, 2)] {
        s.apply(w, "DP-1", half_quarters.clone(), true, true, WORK, zone, all);
    }
    s.move_splits(y, WORK, &[(true, 960, 1150)]);
    let g = s.group_of(x);
    let zones = |s: &Snapping| [x, y, z].map(|w| s.member_zone(w, "DP-1", &all));
    let step = |s: &mut Snapping, w: WindowId, dir: Dir| {
        let (_, _, rects) = s.active_target("DP-1", WORK, &all);
        let at = s.member_zone(w, "DP-1", &all);
        let KeyStep::Zone(i) = crate::snap::key_step(WORK, &rects, at, false, true, 0, dir) else {
            panic!("{dir:?} steps into a zone");
        };
        s.key_zone(w, "DP-1", WORK, i, false, &[x, y, z]).unwrap().swapped
    };
    assert_eq!(step(&mut s, y, Dir::Down), Some((z, 1)));
    assert_eq!(zones(&s), [Some(0), Some(2), Some(1)]);
    assert_eq!(step(&mut s, y, Dir::Up), Some((z, 2)));
    assert_eq!(zones(&s), [Some(0), Some(1), Some(2)]);
    assert_eq!(step(&mut s, z, Dir::Up), Some((y, 2)), "z moves up, y down");
    assert_eq!(zones(&s), [Some(0), Some(2), Some(1)]);
    assert!([x, y, z].iter().all(|&w| s.group_of(w) == g));
}

#[test]
fn a_super_arrow_snap_leaves_free_only_the_zones_no_member_holds() {
    let (a, b) = (WindowId::next(), WindowId::next());
    let mut s = Snapping::default();
    let l = s.key_zone(a, "DP-1", WORK, 0, false, &[a, b]).unwrap();
    assert_eq!(s.free_zones(a, l.zones.len(), all), vec![1]);
    let l = s.key_zone(b, "DP-1", WORK, 1, false, &[a, b]).unwrap();
    assert_eq!(s.free_zones(b, l.zones.len(), all), Vec::<usize>::new());
    let l = s.key_zone(a, "DP-1", WORK, 1, false, &[a, b]).unwrap();
    assert_eq!(l.swapped, Some((b, 0)));
    assert_eq!(s.free_zones(a, l.zones.len(), all), Vec::<usize>::new(), "a swap");
}

#[test]
fn a_step_from_outside_a_zone_covers_the_occupant_and_one_from_inside_swaps_with_the_upper() {
    let (a, b, c) = (WindowId::next(), WindowId::next(), WindowId::next());
    let mut s = Snapping::default();
    s.apply(a, "DP-1", halves(), true, true, WORK, 0, all);
    s.apply(b, "DP-1", halves(), true, true, WORK, 1, all);
    let l = s.key_zone(c, "DP-1", WORK, 1, false, &[a, b, c]).unwrap();
    assert_eq!(l.swapped, None, "a free window");
    let l = s.key_zone(a, "DP-1", WORK, 1, true, &[a, b, c]).unwrap();
    assert_eq!(l.swapped, None, "a maximized window");
    // c came into the zone after b, and b was raised since.
    let stack = [c, b, a];
    let step = |s: &mut Snapping, z| s.key_zone(a, "DP-1", WORK, z, false, &stack);
    assert_eq!([0, 1].map(|z| step(&mut s, z).unwrap().swapped), [None, Some((b, 0))]);
    assert_eq!([b, c].map(|w| s.member_zone(w, "DP-1", &all)), [Some(0), Some(1)]);
}

#[test]
fn a_window_outside_the_active_layouts_groups_has_no_member_zone() {
    let (a, b) = (WindowId::next(), WindowId::next());
    let mut s = Snapping::default();
    let thirds = ZoneLayout::parse("1|1|1").unwrap();
    s.apply(a, "DP-1", halves(), true, true, WORK, 1, all);
    assert_eq!(s.member_zone(a, "DP-1", &all), Some(1));
    assert_eq!(s.member_zone(a, "DP-2", &all), None, "another output");
    assert_eq!(s.member_zone(b, "DP-1", &all), None, "in no group");
    s.apply(b, "DP-1", thirds, true, true, WORK, 2, all);
    assert_eq!(s.member_zone(b, "DP-1", &all), Some(2));
    assert_eq!(s.member_zone(a, "DP-1", &all), None, "its halves are no longer the active layout");
}

#[test]
fn a_drop_into_a_layout_on_another_output_starts_a_group_there() {
    let (a, b) = (WindowId::next(), WindowId::next());
    let mut s = Snapping::default();
    s.apply(a, "DP-1", halves(), true, true, WORK, 0, all);
    s.join_group(a, b, 1);
    let first = s.group_of(a);
    s.apply(b, "DP-2", halves(), false, true, WORK, 0, all);
    let second = s.group_of(b);
    assert!(second.is_some() && second != first, "not DP-1's group");
    assert_eq!(s.member_zone(b, "DP-2", &all), Some(0));
    assert_eq!(s.group_of(a), first, "DP-1 keeps its group");
    assert!(s.active.contains_key(&k("DP-1")));
    s.apply(a, "DP-2", halves(), false, true, WORK, 1, all);
    assert_eq!(s.group_of(a), second, "joins the group on DP-2");
    assert!(!s.active.contains_key(&k("DP-1")), "DP-1's layout went with its last window");
}

#[test]
fn a_cancelled_move_puts_the_window_back_in_its_group() {
    let (a, b, c) = (WindowId::next(), WindowId::next(), WindowId::next());
    let mut s = Snapping::default();
    s.apply(a, "DP-1", halves(), true, true, WORK, 0, all);
    let minimized = WindowId::next();
    s.join_group(a, minimized, 1);
    s.join_group(a, b, 1);
    let g = s.group_of(b);
    s.begin_move(b);
    s.leave_group(b);
    s.cancel_move(b);
    assert_eq!([s.group_of(b), s.group_of(minimized)], [g; 2]);
    assert_eq!(s.free_zones(a, 2, |_| true), Vec::<usize>::new());
    // Its group and the active layout went with it; both come back.
    let thirds = ZoneLayout::parse("1|1|1").unwrap();
    s.apply(c, "DP-2", thirds.clone(), true, true, WORK, 2, all);
    let g = s.group_of(c);
    s.begin_move(c);
    s.leave_group(c);
    assert!(!s.active.contains_key(&k("DP-2")));
    s.cancel_move(c);
    assert_eq!(s.group_of(c), g);
    assert_eq!(s.active.get(&k("DP-2")).map(|l| &l.layout), Some(&thirds));
    assert_eq!(s.recents.iter().next().map(|r| r.members.clone()), Some(vec![(2, c)]));
    s.cancel_move(c);
    assert_eq!(s.group_of(c), g, "a second cancel changes nothing");
}

#[test]
fn a_released_or_closed_window_has_no_move_to_cancel() {
    let (a, b) = (WindowId::next(), WindowId::next());
    let mut s = Snapping::default();
    s.apply(a, "DP-1", halves(), true, true, WORK, 0, all);
    s.join_group(a, b, 1);
    s.begin_move(b);
    s.end_move();
    s.leave_group(b);
    s.cancel_move(b);
    assert_eq!(s.group_of(b), None, "released: nothing to put back");
    s.begin_move(a);
    s.forget_window(a);
    s.cancel_move(a);
    assert_eq!(s.group_of(a), None, "closed: not brought back");
    assert!(!s.active.contains_key(&k("DP-1")));
}

#[test]
fn a_follower_riding_two_sides_takes_both_from_its_first_frame() {
    let (tr, bl) = (WindowId::next(), WindowId::next());
    let tr_start = Rect::new(960, 0, 960, 516);
    let partners = [
        Partner { window: tr, side: Edges::RIGHT, edge: Edges::LEFT, start: tr_start },
        Partner {
            window: bl,
            side: Edges::BOTTOM,
            edge: Edges::TOP,
            start: Rect::new(0, 516, 960, 516),
        },
        // Picked after the first side had moved it.
        Partner {
            window: tr,
            side: Edges::BOTTOM,
            edge: Edges::BOTTOM,
            start: Rect::new(1000, 0, 920, 516),
        },
    ];
    let by = partner_sides(&partners);
    assert_eq!(by.len(), 2, "each follower once");
    let (w, start, sides) = &by[0];
    assert_eq!((*w, *start), (tr, tr_start), "its first entry's frame");
    let sized = Rect::new(0, 0, 1040, 600);
    assert_eq!(
        followed(*start, sides, sized),
        (Rect::new(1040, 0, 880, 600), Edges::LEFT | Edges::BOTTOM)
    );
    assert_eq!(followed(by[1].1, &by[1].2, sized), (Rect::new(0, 600, 960, 432), Edges::TOP));
}

#[test]
fn a_size_takes_its_window_off_its_zone_only_by_a_side_no_member_followed() {
    let (a, b) = (WindowId::next(), WindowId::next());
    let (left, right) = (Rect::new(0, 0, 960, 1032), Rect::new(960, 0, 960, 1032));
    let mut s = Snapping::default();
    s.new_group(a, "DP-1", &halves(), Splits::new(&halves(), WORK), 0);
    s.join_group(a, b, 1);
    // `follows`: None while b is hidden.
    let size = |s: &mut Snapping, w: WindowId, edges: Edges, last: Rect, follows: Option<bool>| {
        s.resize = Some((w, left, edges));
        s.last = Some(last);
        s.partners = (follows.is_some_and(|f| f).then_some(Partner {
            window: b,
            side: Edges::RIGHT,
            edge: Edges::LEFT,
            start: right,
        }))
        .into_iter()
        .collect();
        s.open = (follows.is_none().then_some((Edges::RIGHT, 1760))).into_iter().collect();
        s.end_resize()
    };
    let wider = Rect::new(0, 0, 1040, 1032);
    let (followers, end) = size(&mut s, a, Edges::RIGHT, wider, Some(true));
    assert_eq!(followers, vec![b]);
    let end = end.expect("the size moved its window");
    assert_eq!(end.moves, vec![(true, 960, 1040)]);
    assert!(!end.off_zone, "the shared side moved: both stay in their zones");
    assert_eq!((s.resize, s.last, s.partners.len(), s.open.len()), (None, None, 0, 0));
    let shorter = Rect::new(0, 100, 1040, 932);
    let end = size(&mut s, a, Edges::RIGHT | Edges::TOP, shorter, Some(true)).1;
    let end = end.expect("moved");
    assert!(end.off_zone, "the top side had no follower");
    assert_eq!(end.moves, vec![(true, 960, 1040)], "only the followed split");
    let end = size(&mut s, a, Edges::RIGHT, wider, Some(false)).1;
    assert!(end.expect("moved").off_zone, "b beside it did not follow");
    let end = size(&mut s, a, Edges::RIGHT, wider, None).1;
    let end = end.expect("moved");
    assert!(!end.off_zone, "the side faces only b's zone, b hidden");
    assert_eq!(end.moves, vec![(true, 960, 1040)], "its split moved");
    let end = size(&mut s, a, Edges::RIGHT, left, None).1;
    let end = end.expect("sized");
    assert!(!end.off_zone, "a size that moved nothing");
    assert_eq!(end.moves, Vec::new());
    let c = WindowId::next();
    let end = size(&mut s, c, Edges::RIGHT, wider, Some(false)).1;
    assert!(end.expect("moved").off_zone, "an ungrouped window's side moved");
    s.resize = None;
    assert_eq!(s.end_resize(), (Vec::new(), None), "no side picked yet");
}

#[test]
fn a_window_shares_a_group_only_with_its_members() {
    let (a, b, c, d) = (WindowId::next(), WindowId::next(), WindowId::next(), WindowId::next());
    let mut s = Snapping::default();
    s.new_group(a, "DP-1", &halves(), Splits::new(&halves(), WORK), 0);
    s.join_group(a, b, 1);
    s.new_group(
        c,
        "DP-1",
        &ZoneLayout::parse("1|1|1").unwrap(),
        Splits::new(&ZoneLayout::parse("1|1|1").unwrap(), WORK),
        0,
    );
    assert!(s.shares_group(a, a));
    assert!(s.shares_group(a, b), "a member");
    assert!(!s.shares_group(a, c), "another group's");
    assert!(!s.shares_group(a, d), "in no group");
    assert!(!s.shares_group(d, WindowId::next()), "neither grouped");
}

#[test]
fn free_zones_count_only_the_groups_own_members() {
    let (a, b, old0, old1, shut) =
        (WindowId::next(), WindowId::next(), WindowId::next(), WindowId::next(), WindowId::next());
    let mut s = Snapping::default();
    // Halves from before sit on the quarters' top corners.
    s.new_group(old0, "DP-1", &halves(), Splits::new(&halves(), WORK), 0);
    s.join_group(old0, old1, 1);
    let quarters = ZoneLayout::parse("1:2|1:2").unwrap();
    s.new_group(a, "DP-1", &quarters, Splits::new(&quarters, WORK), 0);
    let live = |m: WindowId| m != shut;
    assert_eq!(s.free_zones(a, 4, live), vec![1, 2, 3], "the halves fill none");
    s.join_group(a, b, 3);
    s.join_group(a, shut, 1);
    assert_eq!(s.free_zones(a, 4, live), vec![1, 2], "a member not on screen fills nothing");
    assert_eq!(s.free_zones(WindowId::next(), 2, live), vec![0, 1]);
}

#[test]
fn a_new_layout_stays_when_its_window_was_the_only_one_grouped() {
    let a = WindowId::next();
    let mut s = Snapping::default();
    let work = Rect::new(0, 0, 1920, 1032);
    let thirds = ZoneLayout::parse("1|1|1").unwrap();
    s.apply(a, "DP-1", halves(), true, false, work, 0, all);
    let zones = s.apply(a, "DP-1", thirds.clone(), true, false, work, 2, all);
    assert_eq!(zones, Some(thirds.zones(work)));
    assert_eq!(s.active.get(&k("DP-1")).map(|l| &l.layout), Some(&thirds));
    assert_eq!(s.groups.len(), 1);
    assert_eq!(s.groups[0].layout, thirds);
    assert_eq!(s.groups[0].members, vec![(2, a)]);
}

#[test]
fn outputs_gone_drop_their_layouts() {
    let a = WindowId::next();
    let mut s = Snapping::default();
    let work = Rect::new(0, 0, 1920, 1032);
    s.active.insert(k("DP-1"), ActiveLayout::new(halves(), true, work));
    s.active.insert(k("DP-2"), ActiveLayout::new(halves(), true, work));
    s.new_group(a, "DP-1", &halves(), Splits::new(&halves(), WORK), 0);
    s.new_group(WindowId::next(), "DP-2", &halves(), Splits::new(&halves(), WORK), 0);
    s.outputs_gone(&["DP-1".to_string()]);
    assert!(s.active.contains_key(&k("DP-1")));
    assert!(!s.active.contains_key(&k("DP-2")));
}

#[test]
fn a_group_keeps_its_own_splits_through_a_refit() {
    let (a, b, c, d) = (WindowId::next(), WindowId::next(), WindowId::next(), WindowId::next());
    let mut s = Snapping::default();
    let thirds = ZoneLayout::parse("1|1|1").unwrap();
    s.apply(a, "DP-1", halves(), true, false, WORK, 0, all);
    s.join_group(a, b, 1);
    s.move_splits(a, WORK, &[(true, 960, 1100)]);
    assert_eq!(
        s.active[&k("DP-1")].clone().splits.zones(WORK)[0].right(),
        1100,
        "the active layout's split moves with its group"
    );
    // The halves keep their moved split.
    s.apply(c, "DP-1", thirds.clone(), true, false, WORK, 0, all);
    s.join_group(c, d, 1);
    s.move_splits(c, WORK, &[(true, 640, 700)]);
    s.move_splits(a, WORK, &[(true, 1100, 1200)]);
    let mut active = s.active[&k("DP-1")].clone();
    assert_eq!(
        active.splits.zones(WORK)[1],
        Rect::new(700, 0, 580, 1032),
        "the halves' resize leaves the thirds' split"
    );
    // From x 60, scaled by 1860/1920: 1200 is 1163 (1162.5 rounded up), 700 is 678, 1280 is 1240.
    let moved = Rect::new(60, 0, 1860, 1032);
    let mut moves = s.refit("DP-1", moved);
    moves.sort_by_key(|m| (m.1.x, m.1.width));
    assert_eq!(
        moves,
        vec![
            (c, Rect::new(60, 0, 678, 1032)),
            (a, Rect::new(60, 0, 1163, 1032)),
            (d, Rect::new(738, 0, 562, 1032)),
            (b, Rect::new(1223, 0, 697, 1032)),
        ]
    );
    assert!(s.refit("DP-1", moved).is_empty(), "laid on the new area once");
    let back = s.refit("DP-1", WORK);
    assert!(
        back.contains(&(b, Rect::new(1200, 0, 720, 1032))),
        "back on the first area, the split is where the drag left it"
    );
}

#[test]
fn a_size_cut_short_by_a_snap_leaves_the_next_press_on_an_edge_in_its_zone() {
    let (mut h, mut c, t) = Harness::new().screen_and_window("test.app", 300, 200);
    super_arrow(&mut h, &mut c, KEY_LEFT);
    let r = h.state.win(t.id).expect("window").frame_rect();
    assert_eq!((r.x, r.width), (0, 512), "the left half");
    let mid = f64::from(r.y + r.height / 2);
    h.pointer_to(f64::from(r.right()) - 1.0, mid);
    h.button(LEFT, true);
    assert!(h.state.interaction.is_resize_of(t.id), "the right edge sizes");
    h.pointer_to(f64::from(r.right()) + 59.0, mid);
    h.roundtrip(&mut c);
    super_arrow(&mut h, &mut c, KEY_RIGHT);
    h.button(LEFT, false);
    let r = h.state.win(t.id).expect("window").frame_rect();
    assert_eq!((r.x, r.width), (512, 512), "the right half");
    let in_zone = |h: &Harness| {
        h.state.wm.snap.group_of(t.id).is_some()
            && h.state.win(t.id).is_some_and(|w| w.snapped.is_some())
    };
    assert!(in_zone(&h), "snapped into the right half");
    h.pointer_to(f64::from(r.x), mid);
    h.button(LEFT, true);
    assert!(h.state.interaction.is_resize_of(t.id), "the left edge sizes");
    h.button(LEFT, false);
    h.roundtrip(&mut c);
    assert!(in_zone(&h), "a press without a move keeps the zone");
}

/// Also takes the client's answer.
fn super_arrow(h: &mut crate::harness::Harness, c: &mut crate::harness::TestClient, key: u32) {
    h.key(KEY_LEFTMETA, true);
    h.tap_key(key);
    h.key(KEY_LEFTMETA, false);
    h.roundtrip(c);
}

#[test]
fn a_snapped_window_held_within_the_slop_keeps_its_zone_and_group() {
    let (mut h, mut c, t) = Harness::new().screen_and_window("test.app", 300, 200);
    super_arrow(&mut h, &mut c, KEY_LEFT);
    let zone = h.state.win(t.id).expect("window").frame_rect();
    assert_eq!((zone.x, zone.width), (0, 512), "the left half");
    let (x, y) = (f64::from(zone.x + 60), f64::from(zone.y + 10));
    h.pointer_to(x, y);
    h.button(LEFT, true);
    assert!(
        matches!(h.state.interaction, Interaction::Move { window, .. } if window == t.id),
        "the caption moves"
    );
    let slop = f64::from(crate::desktop::DRAG_PX) - 1.0;
    h.pointer_to(x + slop, y + slop);
    h.roundtrip(&mut c);
    let w = h.state.win(t.id).expect("window");
    assert_eq!(w.frame_rect(), zone, "a jitter moves nothing");
    assert!(w.snapped.is_some());
    assert!(h.state.wm.snap.group_of(t.id).is_some());
    h.pointer_to(x + 40.0, y + 40.0);
    h.roundtrip(&mut c);
    assert!(h.state.wm.snap.group_of(t.id).is_none(), "a real move leaves the group");
    assert_ne!(
        h.state.win(t.id).expect("window").frame_rect().width,
        512,
        "and takes back the size from before the snap"
    );
    h.button(LEFT, false);
}

#[test]
fn super_arrows_step_through_the_zones_to_the_next_output_and_back_out() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    h.output("TEST-2", 1024, 768);
    let (mut c, t) = h.client("test.app", 300, 200);
    let before = h.state.win(t.id).expect("window").frame_rect();
    let frame = |h: &crate::harness::Harness| {
        let r = h.state.win(t.id).expect("window").frame_rect();
        (r.x, r.width)
    };
    let base = (h.state.scene.outputs().iter())
        .map(|o| h.state.layout_box(Some(o)))
        .map(|b| b.x)
        .collect::<Vec<_>>();
    let (first, second) = (base[0].min(base[1]), base[0].max(base[1]));
    let on_first = before.x < second;
    assert!(on_first, "the window maps on the left output");

    super_arrow(&mut h, &mut c, KEY_LEFT);
    assert_eq!(frame(&h), (first, 512), "the left half");
    super_arrow(&mut h, &mut c, KEY_RIGHT);
    assert_eq!(frame(&h), (first + 512, 512), "the right half");
    super_arrow(&mut h, &mut c, KEY_RIGHT);
    assert_eq!(frame(&h), (second, 512), "the next output's left half");
    super_arrow(&mut h, &mut c, KEY_UP);
    assert!(h.state.win(t.id).expect("window").maximized);
    super_arrow(&mut h, &mut c, KEY_DOWN);
    let w = h.state.win(t.id).expect("window");
    assert!(!w.maximized && w.snapped.is_some(), "back in its zone");
    assert_eq!(frame(&h), (second, 512));
    super_arrow(&mut h, &mut c, KEY_DOWN);
    let w = h.state.win(t.id).expect("window");
    assert!(w.snapped.is_none());
    assert_eq!(
        (w.frame_rect().width, w.frame_rect().height),
        (before.width, before.height),
        "the size from before the snap"
    );
    assert!(w.frame_rect().x >= second, "restored on the output the snap carried it to");
}

#[test]
fn the_window_menus_restore_takes_a_snapped_window_back_to_its_size_from_before() {
    let (mut h, mut c, t) = crate::harness::Harness::new().screen_and_window("test.app", 300, 200);
    let before = h.state.win(t.id).expect("window").frame_rect();
    super_arrow(&mut h, &mut c, KEY_LEFT);
    assert!(h.state.win(t.id).expect("window").snapped.is_some());
    h.state.open_window_menu(t.id, (100, 100), false);
    let restore = (h.state.menus[0].items.iter())
        .position(
            |i| matches!(i, MenuItem::Entry { label, enabled: true, .. } if label == "Restore"),
        )
        .expect("a live Restore on a snapped window");
    h.state.menu_activate(0, restore);
    h.roundtrip(&mut c);
    let w = h.state.win(t.id).expect("window");
    assert!(w.snapped.is_none() && !w.maximized);
    assert!(h.state.wm.snap.group_of(t.id).is_none());
    assert_eq!(
        (w.frame_rect().width, w.frame_rect().height),
        (before.width, before.height),
        "the size from before the snap, as Super+Down gives"
    );
}

#[test]
fn a_keyboard_size_of_a_snapped_windows_outer_edge_takes_it_out_of_its_group() {
    let (mut h, mut c, t) = crate::harness::Harness::new().screen_and_window("test.app", 300, 200);
    super_arrow(&mut h, &mut c, KEY_LEFT);
    assert!(h.state.wm.snap.group_of(t.id).is_some());
    h.state.begin_key_size(t.id);
    for key in [KEY_LEFT, KEY_RIGHT, KEY_ENTER] {
        h.tap_key(key);
        h.roundtrip(&mut c);
    }
    assert!(!h.state.interaction.is_resize_of(t.id), "Enter ends the size");
    let w = h.state.win(t.id).expect("window");
    assert!(w.frame_rect().x > 0, "the left edge moved in");
    assert!(w.snapped.is_none(), "no size from before the snap");
    assert!(
        h.state.wm.snap.group_of(t.id).is_none(),
        "out of its group, as a pointer size of that edge"
    );
}

#[test]
fn a_lone_snapped_window_sized_from_its_inner_edge_stays_snapped() {
    let (mut h, mut c, t) = crate::harness::Harness::new().screen_and_window("test.app", 300, 200);
    let before = h.state.win(t.id).expect("window").frame_rect();
    super_arrow(&mut h, &mut c, KEY_LEFT);
    let half = h.state.win(t.id).expect("window").frame_rect();
    h.state.begin_key_size(t.id);
    for key in [KEY_RIGHT, KEY_LEFT, KEY_ENTER] {
        h.tap_key(key);
        h.roundtrip(&mut c);
    }
    let w = h.state.win(t.id).expect("window");
    let r = w.frame_rect();
    assert!(r.width < half.width, "the right edge moved in");
    assert_eq!((r.x, r.y, r.height), (half.x, half.y, half.height));
    assert!(w.snapped.is_some());
    let work = h.state.usable_area(None);
    assert_eq!(h.state.wm.snap.member_rect(t.id, work), Some(r), "its zone took the moved split");
    super_arrow(&mut h, &mut c, KEY_DOWN);
    let w = h.state.win(t.id).expect("window");
    assert!(w.snapped.is_none(), "Super+Down unsnaps it");
    assert_eq!(
        (w.frame_rect().width, w.frame_rect().height),
        (before.width, before.height),
        "the size from before the snap"
    );
}

#[test]
fn a_lone_snapped_windows_inner_edge_stops_short_of_the_screen_and_its_next_zone_starts_over() {
    let (mut h, mut c, t) = crate::harness::Harness::new().screen_and_window("test.app", 300, 200);
    super_arrow(&mut h, &mut c, KEY_LEFT);
    let r = h.state.win(t.id).expect("window").frame_rect();
    let mid = f64::from(r.y + r.height / 2);
    h.pointer_to(f64::from(r.right()) - 1.0, mid);
    h.button(LEFT, true);
    for x in [700.0, 1000.0] {
        h.pointer_to(x, mid);
        h.roundtrip(&mut c);
    }
    h.button(LEFT, false);
    h.roundtrip(&mut c);
    let w = h.state.win(t.id).expect("window");
    assert_eq!(
        w.frame_rect().right(),
        1024 - crate::snap::OPEN_ZONE_MIN,
        "the empty right zone keeps its floor"
    );
    assert!(w.snapped.is_some());
    super_arrow(&mut h, &mut c, KEY_RIGHT);
    let r = h.state.win(t.id).expect("window").frame_rect();
    assert_eq!((r.x, r.width), (512, 512), "the right half, not what the drag left");
}

fn drag_frame(
    h: &mut crate::harness::Harness,
    c: &mut crate::harness::TestClient,
    from: (i32, i32),
    to: (i32, i32),
) {
    h.pointer_to(f64::from(from.0), f64::from(from.1));
    h.button(crate::harness::LEFT, true);
    h.pointer_to(f64::from(to.0), f64::from(to.1));
    h.roundtrip(c);
    h.button(crate::harness::LEFT, false);
    h.roundtrip(c);
}

#[test]
fn a_snapped_pair_follows_the_tab_that_shows() {
    let mut h = crate::harness::Harness::new();
    let o = h.output("TEST-1", 1024, 768);
    let (mut c, mut other) = (h.connect(), h.connect());
    let a = h.map_toplevel(&mut c, "test.a", 300, 200);
    let t = h.map_toplevel(&mut c, "test.t", 300, 200);
    let b = h.map_toplevel(&mut other, "test.b", 300, 200);
    h.state.apply_layout(&o, halves(), true, a.id, 0);
    h.state.apply_layout(&o, halves(), true, b.id, 1);
    h.state.close_overview();
    h.roundtrip(&mut c);
    h.roundtrip(&mut other);
    let paired = |h: &crate::harness::Harness| {
        let g = h.state.wm.snap.group_of(b.id).expect("b's group");
        [a, t].map(|m| h.state.wm.snap.group_of(m.id) == Some(g))
    };
    h.state.join_tabs(t.id, a.id, usize::MAX, false);
    h.roundtrip(&mut c);
    assert_eq!(paired(&h), [false, true], "t joined in front");
    drag_frame(&mut h, &mut other, (513, 400), (600, 400));
    h.roundtrip(&mut c);
    let [left, right] = [t, b].map(|w| h.state.win(w.id).expect("window").frame_rect());
    assert_eq!((left.right(), right.x > 550), (right.x, true), "both follow the line");
    h.state.select_tab(a.id);
    assert_eq!(paired(&h), [true, false], "a picked");
    h.state.leave_tabs(a.id);
    assert_eq!(paired(&h), [false, true], "a left");
    h.state.join_tabs(a.id, t.id, usize::MAX, false);
    c.destroy(a);
    h.roundtrip(&mut c);
    assert_eq!(paired(&h), [false, true], "a closed");
    h.state.focus_window(t.id);
    h.state.join_leader(b.id, t.id);
    assert_eq!(h.state.wm.snap.group_of(b.id), None, "b went in behind");
}

#[test]
fn a_window_snapped_over_another_leaves_it_in_its_zone() {
    let (mut h, mut c, a) = crate::harness::Harness::new().screen_and_window("test.a", 300, 200);
    let frames = |h: &crate::harness::Harness, ws: &[crate::harness::Toplevel]| {
        ws.iter().map(|w| h.state.win(w.id).expect("window").frame_rect()).collect::<Vec<_>>()
    };
    super_arrow(&mut h, &mut c, KEY_LEFT);
    let b = h.map_toplevel(&mut c, "test.b", 300, 200);
    super_arrow(&mut h, &mut c, KEY_LEFT);
    assert!(h.state.snap_assist_open(), "a covered window is offered for the free half");
    h.state.close_overview();
    drag_frame(&mut h, &mut c, (511, 400), (600, 400));
    let at = frames(&h, &[a, b]);
    assert_eq!((at[0], at[1].right() > 550), (at[1], true), "both take the zone's new size");
    super_arrow(&mut h, &mut c, KEY_RIGHT);
    let at = frames(&h, &[a, b]);
    assert_eq!(at[0].right(), at[1].x, "side by side");
    drag_frame(&mut h, &mut c, (at[1].x + 1, 400), (400, 400));
    let at = frames(&h, &[a, b]);
    assert_eq!((at[0].right(), at[1].x < 450), (at[1].x, true), "both follow the line");
    let third = h.map_toplevel_after(&mut c, "test.c", 300, 200, |_, c, t| {
        c.side.shells[t.shell].toplevel.set_min_size(350, 100);
    });
    super_arrow(&mut h, &mut c, KEY_LEFT);
    h.state.focus_window(a.id);
    let line = frames(&h, &[a])[0].right();
    drag_frame(&mut h, &mut c, (line + 1, 400), (300, 400));
    let at = frames(&h, &[a, b, third]);
    assert_eq!((at[0].right(), at[1].x < 350), (at[1].x, true), "a, raised over the third, and b");
    assert!(at[2].width > 350, "its smallest size held no border");
}

#[test]
fn a_covered_window_fills_its_zone_once_it_shows_again() {
    let quarters = crate::snap::quarters();
    for (layout, zone, second) in [(halves(), 1, Edges::LEFT), (quarters, 3, Edges::TOP)] {
        let mut h = crate::harness::Harness::new();
        let o = h.output("TEST-1", 1024, 768);
        let (mut c, mut other) = (h.connect(), h.connect());
        let covered = h.map_toplevel(&mut other, "test.covered", 300, 200);
        h.state.apply_layout(&o, layout.clone(), true, covered.id, zone);
        h.roundtrip(&mut other);
        let shown: Vec<_> = (0..layout.zone_count())
            .map(|z| {
                let w = h.map_toplevel(&mut c, "test.shown", 300, 200);
                h.state.apply_layout(&o, layout.clone(), true, w.id, z);
                w
            })
            .collect();
        let front = shown[zone];
        h.state.close_overview();
        h.roundtrip(&mut c);
        let frame = |h: &crate::harness::Harness, w: crate::harness::Toplevel| {
            h.state.win(w.id).expect("window").frame_rect()
        };
        let before = frame(&h, front);
        assert_eq!(frame(&h, covered), before);
        // Covered, its program answers no size in between.
        for side in [Edges::LEFT, second] {
            let r = frame(&h, front);
            let (from, by) = match side {
                Edges::LEFT => ((r.x + 1, r.y + r.height / 2), (80, 0)),
                _ => ((r.x + r.width / 2, r.y + 1), (0, 80)),
            };
            drag_frame(&mut h, &mut c, from, (from.0 - by.0, from.1 - by.1));
        }
        let r = frame(&h, front);
        assert!(r.x < before.x - 50 && r.right() == before.right(), "{zone}: {r:?}");
        h.state.focus_window(covered.id);
        h.roundtrip(&mut other);
        assert_eq!(frame(&h, covered), r, "{zone}");
    }
}

#[test]
fn a_quarters_inner_edge_sized_past_a_shown_members_split_leaves_that_members_zone() {
    for zone in [3, 1] {
        let mut h = crate::harness::Harness::new();
        let o = h.output("TEST-1", 1024, 768);
        let (mut c, a) = h.client("test.a", 300, 200);
        let b = h.map_toplevel(&mut c, "test.b", 300, 200);
        h.state.apply_layout(&o, crate::snap::quarters(), true, a.id, 0);
        h.state.apply_layout(&o, crate::snap::quarters(), true, b.id, zone);
        h.state.close_overview();
        h.roundtrip(&mut c);
        let work = h.state.usable_area(None);
        let b_zone = h.state.wm.snap.member_rect(b.id, work);
        let r = h.state.win(a.id).expect("window").frame_rect();
        assert_eq!((r.x, r.right()), (0, 512), "the top left quarter");
        let mid = r.y + r.height / 2;
        drag_frame(&mut h, &mut c, (r.right() - 1, mid), (700, mid));
        assert_eq!(h.state.wm.snap.member_rect(b.id, work), b_zone, "zone {zone} keeps its split");
        assert!(
            h.state.wm.snap.group_of(a.id).is_none(),
            "a side whose split bounds a shown member takes the window off its zone"
        );
        assert!(h.state.win(a.id).expect("window").frame_rect().right() > 512, "with no wall");
    }
}

#[test]
fn an_inner_edge_facing_a_zone_narrower_than_its_floor_stays_put() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 300, 768);
    let (mut c, t) = h.client("test.app", 100, 100);
    super_arrow(&mut h, &mut c, KEY_LEFT);
    let r = h.state.win(t.id).expect("window").frame_rect();
    assert_eq!(r.right(), 150, "the left half");
    let mid = r.y + r.height / 2;
    drag_frame(&mut h, &mut c, (r.right() - 1, mid), (250, mid));
    let w = h.state.win(t.id).expect("window");
    assert_eq!(w.frame_rect().right(), 150, "held at its own zone's side");
    assert!(w.snapped.is_some());
}

#[test]
fn a_corner_drag_off_the_screen_edge_unsnaps_with_its_inner_edge_unheld() {
    let (mut h, mut c, t) = crate::harness::Harness::new().screen_and_window("test.app", 300, 200);
    super_arrow(&mut h, &mut c, KEY_LEFT);
    let r = h.state.win(t.id).expect("window").frame_rect();
    drag_frame(&mut h, &mut c, (r.right() - 1, r.bottom() - 1), (1000, 600));
    let w = h.state.win(t.id).expect("window");
    assert!(
        w.frame_rect().right() > 1024 - crate::snap::OPEN_ZONE_MIN,
        "the right side goes past the open zone's floor: {:?}",
        w.frame_rect()
    );
    assert!(h.state.wm.snap.group_of(t.id).is_none());
}

#[test]
fn a_shadow_margin_on_a_tiled_side_leaves_the_divider_to_the_pointer() {
    use crate::input::Hit;
    let (mut h, mut c) = crate::harness::Harness::new().screen_and_client();
    let framed = h.map_toplevel(&mut c, "test.framed", 300, 200).id;
    super_arrow(&mut h, &mut c, KEY_LEFT);
    let shadowed = h.map_toplevel_after(&mut c, "test.shadowed", 350, 250, |h, c, t| {
        (c.side.shells[t.shell].xdg).set_window_geometry(25, 25, 300, 200);
        h.roundtrip(c);
    });
    super_arrow(&mut h, &mut c, KEY_RIGHT);
    h.state.settle_moves();
    let left = h.state.win(framed).expect("window").frame_rect();
    let right = h.state.win(shadowed.id).expect("window").frame_rect();
    assert_eq!(left.right(), right.x);
    let border = (left.right() - 2, right.y + right.height / 2);
    assert_eq!(grip_at(&h, border), Some((shadowed.id, Edges::LEFT)), "our grip, not the margin");
    let border = (f64::from(border.0), f64::from(border.1));
    let inside = (f64::from(right.x + 2), border.1);
    assert!(
        matches!(
            h.state.scene_hit(inside.into()),
            Hit::Surface { window: Some(w), .. } if w == shadowed.id
        ),
        "the right window keeps its own area"
    );
    h.state.set_minimized(framed, true);
    h.state.settle_moves();
    assert!(
        matches!(
            h.state.scene_hit(border.into()),
            Hit::Surface { window: Some(w), .. } if w == shadowed.id
        ),
        "with no neighbour the margin is the client's again"
    );
}

fn grip_at(h: &Harness, (x, y): (i32, i32)) -> Option<(WindowId, Edges)> {
    use reprisekit::classic::frame::FrameHit;
    match h.state.scene_hit((f64::from(x), f64::from(y)).into()) {
        crate::input::Hit::Frame { window, hit: FrameHit::Resize(e) } => Some((window, e)),
        _ => None,
    }
}

#[test]
fn a_snapped_window_without_our_frame_takes_our_grip_past_its_inner_sides() {
    let mut h = Harness::with_toml("[appearance]\ninterface = \"glass\"\n");
    let out = h.output("TEST-1", 1024, 768);
    let (mut c, bare) = h.client("test.bare", 300, 200);
    let bare = bare.id;
    h.state.set_csd(bare, true);
    let frame = |h: &Harness, w: WindowId| h.state.win(w).expect("window").frame_rect();
    // How far past the window's left and right side the grip reaches, beside its middle.
    let reach = |h: &mut Harness, w: WindowId| {
        h.state.settle_moves();
        let r = frame(h, w);
        let y = r.y + r.height / 2;
        let left = (1..30).take_while(|d| grip_at(h, (r.x - d, y)) == Some((w, Edges::LEFT)));
        let right =
            (0..30).take_while(|d| grip_at(h, (r.right() + d, y)) == Some((w, Edges::RIGHT)));
        (left.count(), right.count())
    };
    assert_eq!(reach(&mut h, bare), (0, 0), "not snapped");
    super_arrow(&mut h, &mut c, KEY_RIGHT);
    assert_eq!(reach(&mut h, bare), (8, 0), "the right half alone, as wide as our frame's");
    super_arrow(&mut h, &mut c, KEY_LEFT);
    assert_eq!(reach(&mut h, bare), (0, 8), "the left half alone");
    let r = frame(&h, bare);
    let mid = r.y + r.height / 2;
    drag_frame(&mut h, &mut c, (r.right() + 2, mid), (r.right() - 98, mid));
    assert_eq!(frame(&h, bare), Rect { width: r.width - 100, ..r }, "a drag sizes it");
    assert!(h.state.wm.snap.group_of(bare).is_some(), "in its zone");

    h.state.set_maximized(bare, true);
    h.roundtrip(&mut c);
    assert!(!h.state.scene.enabled(h.state.win(bare).expect("window").grip), "maximized");
    h.state.set_maximized(bare, false);

    h.state.apply_layout(&out, crate::snap::quarters(), true, bare, 0);
    h.roundtrip(&mut c);
    assert_eq!(reach(&mut h, bare), (0, 8), "a quarter");
    let r = frame(&h, bare);
    let corner = Some((bare, Edges::RIGHT | Edges::BOTTOM));
    assert_eq!(grip_at(&h, (r.right(), r.bottom())), corner, "a quarter's inner corner");

    for framed in [true, false] {
        let under = h.map_toplevel(&mut c, "test.under", 300, 200).id;
        h.state.set_csd(under, !framed);
        h.state.apply_layout(&out, halves(), true, under, 0);
        let cover = h.map_toplevel(&mut c, "test.cover", 300, 200).id;
        h.state.set_maximized(cover, true);
        h.state.apply_layout(&out, halves(), true, bare, 1);
        h.state.close_overview();
        h.roundtrip(&mut c);
        let what = format!("beside a covered half, its frame ours: {framed}");
        assert!(h.state.wm.snap.shares_group(bare, under), "{what}");
        assert_eq!(reach(&mut h, bare), (4, 0), "{what}");
        let (r, u) = (frame(&h, bare), frame(&h, under));
        let mid = r.y + r.height / 2;
        drag_frame(&mut h, &mut c, (r.x - 2, mid), (r.x + 98, mid));
        assert_eq!(frame(&h, bare).x, r.x + 100, "{what}");
        assert_eq!(frame(&h, under).right(), u.right() + 100, "it follows, {what}");
    }
}

#[test]
fn the_snap_outline_asks_for_frames_only_on_its_output() {
    for look in ["classic", "glass"] {
        let text = format!("[appearance]\ninterface = \"{look}\"\n");
        let mut h = crate::harness::Harness::with_toml(&text);
        h.output("TEST-1", 1024, 768);
        h.output("TEST-2", 1024, 768);
        for (what, target) in [
            ("show", Some(Rect::new(0, 0, 512, 768))),
            ("move", Some(Rect::new(512, 0, 512, 768))),
            ("hide", None),
        ] {
            crate::backend::take_asks();
            h.state.show_snap_outline(target);
            let asked = crate::backend::take_asked_outputs();
            assert_eq!(asked, ["TEST-1"], "{look} {what}");
        }
    }
}

#[test]
fn the_glass_snap_preview_lies_just_under_the_dragged_window() {
    let (mut h, mut c, _) = crate::harness::Harness::with_toml(
        "[appearance]\ninterface = \"glass\"\n[effects]\nreduce_motion = true\n",
    )
    .screen_and_window("test.other", 300, 200);
    let t = h.map_toplevel(&mut c, "test.app", 300, 200);
    h.state.move_to(t.id, 300, 300);
    let r = h.state.win(t.id).expect("window").frame_rect();
    h.pointer_to(f64::from(r.x + r.width / 2), f64::from(r.y + 10));
    h.button(crate::harness::LEFT, true);
    for (x, y) in [(300.0, 300.0), (100.0, 300.0), (0.0, 300.0)] {
        h.pointer_to(x, y);
        h.roundtrip(&mut c);
        h.state.settle_moves();
    }
    let preview = h.state.wm.snap.tree.expect("the left half is previewed");
    let window = h.state.win(t.id).expect("window").tree;
    let parent = h.state.scene.parent(window).expect("a stacked window");
    assert_eq!(
        h.state.scene.parent(preview),
        Some(parent),
        "the preview is stacked among the windows"
    );
    let order = h.state.scene.children(parent);
    let at = |n: reprisescene::NodeId| order.iter().position(|&c| c == n);
    assert_eq!(at(preview.into()).map(|i| i + 1), at(window.into()));
    h.button(crate::harness::LEFT, false);
    h.roundtrip(&mut c);
    assert!(h.state.wm.snap.tree.is_none());
}

#[test]
fn the_snap_bar_asks_for_frames_only_on_its_output() {
    let mut h = Harness::with_toml("[effects]\nreduce_motion = true\n");
    let one = h.output("TEST-1", 1024, 768);
    h.output("TEST-2", 1024, 768);
    let (mut c, t) = h.client("test.app", 300, 200);
    let r = h.state.win(t.id).expect("window").frame_rect();
    let (x, y) = (f64::from(r.x + 60), f64::from(r.y + 10));
    h.pointer_to(x, y);
    h.button(LEFT, true);
    for (x, y) in [(512.0, 40.0), (512.0, 5.0)] {
        h.pointer_to(x, y);
        h.roundtrip(&mut c);
        h.state.settle_moves();
    }
    assert!(crate::snapbarview::bar_rect(&h.state, &one).is_some(), "the bar shows on TEST-1");
    crate::backend::take_asks();
    h.button(LEFT, false);
    crate::snapbarview::frame(&mut h.state, &one);
    h.roundtrip(&mut c);
    assert!(
        crate::snapbarview::bar_rect(&h.state, &one).is_none(),
        "the bar is gone once released"
    );
    assert_eq!(crate::backend::take_asked_outputs(), ["TEST-1"]);
}

#[test]
fn the_snap_bar_thumbnail_asks_for_frames_only_where_it_and_its_window_show() {
    use crate::backend::take_asked_outputs;
    let mut h = Harness::with_toml("[effects]\nreduce_motion = true\n");
    h.output("TEST-1", 1024, 768);
    h.output("TEST-2", 1024, 768);
    let (mut c, t) = h.client("test.app", 300, 200);
    let r = h.state.win(t.id).expect("window").frame_rect();
    let (x, y) = (f64::from(r.x + 60), f64::from(r.y + 10));
    let mut to = |h: &mut Harness, x: f64, y: f64| {
        h.pointer_to(x, y);
        h.roundtrip(&mut c);
        h.state.settle_moves();
    };
    h.pointer_to(x, y);
    h.button(LEFT, true);
    for (dx, y) in [(40.0, 40.0), (50.0, 30.0)] {
        to(&mut h, x + dx, y);
    }
    let (zx, zy) = crate::snapbarview::zone_middle(&h.state).expect("a zone on the bar");
    to(&mut h, zx, zy);
    to(&mut h, zx, zy - 20.0);
    assert!(!crate::snapbarview::thumb_shown(&h.state), "off the zones");
    let (zx, zy) = crate::snapbarview::zone_middle(&h.state).expect("a zone on the bar");
    take_asked_outputs();
    to(&mut h, zx, zy);
    assert!(crate::snapbarview::thumb_shown(&h.state));
    assert_eq!(take_asked_outputs(), ["TEST-1"]);
    to(&mut h, zx + 4.0, zy);
    assert_eq!(take_asked_outputs(), ["TEST-1"], "it follows on TEST-1");
    to(&mut h, zx, zy + 150.0);
    assert!(!crate::snapbarview::thumb_shown(&h.state));
    assert_eq!(take_asked_outputs(), ["TEST-1"]);
}

#[test]
fn a_drag_to_the_side_of_an_output_with_no_work_area_left_snaps_nothing() {
    let mut h = crate::harness::Harness::new();
    h.add_output("TEST-1", 1024, 768, Some((0, 0)));
    let two = h.add_output("TEST-2", 1024, 768, Some((0, 768)));
    h.dispatch();
    let (mut c, t) = h.client("test.app", 300, 200);
    h.state.move_to(t.id, 300, 1000);
    h.pointer_to(500.0, 1100.0);
    h.map_reserving_panel(&mut c, 768);
    assert_eq!(h.state.usable_area(Some(&two)).height, 0, "the panel reserves all of TEST-2");
    let r = h.state.win(t.id).expect("window").frame_rect();
    h.pointer_to(f64::from(r.x + r.width / 2), f64::from(r.y + 10));
    h.button(crate::harness::LEFT, true);
    h.pointer_to(0.0, 1300.0);
    h.button(crate::harness::LEFT, false);
    assert_eq!(h.state.interaction, Interaction::Idle);
    assert!(h.state.win(t.id).is_some_and(|w| w.snapped.is_none()));
}

#[test]
fn a_rolled_up_snapped_window_stays_rolled_up_as_its_work_area_moves() {
    let (mut h, mut c, t) = Harness::new().screen_and_window("test.app", 300, 200);
    super_arrow(&mut h, &mut c, KEY_LEFT);
    assert!(h.state.wm.snap.group_of(t.id).is_some());
    h.state.set_shaded(t.id, true);
    assert!(h.state.win(t.id).expect("window").shaded);
    let before = h.state.win(t.id).expect("window").frame_rect();
    let mut panel = h.connect();
    h.map_reserving_panel(&mut panel, 40);
    h.roundtrip(&mut c);
    let w = h.state.win(t.id).expect("window");
    assert!(w.shaded);
    assert_ne!(w.frame_rect().y, before.y, "moved with the work area");
}

/// Also takes the client's answer.
fn super_shift_arrow(
    h: &mut crate::harness::Harness,
    c: &mut crate::harness::TestClient,
    key: u32,
) {
    h.key(KEY_LEFTMETA, true);
    h.key(KEY_LEFTSHIFT, true);
    h.tap_key(key);
    h.key(KEY_LEFTSHIFT, false);
    h.key(KEY_LEFTMETA, false);
    h.roundtrip(c);
}

fn two_sizes() -> (crate::harness::Harness, crate::harness::TestClient, WindowId, Output, Output) {
    let mut h = crate::harness::Harness::new();
    let small = h.add_output("TEST-1", 1024, 768, Some((0, 0)));
    let big = h.add_output("TEST-2", 2048, 1536, Some((1024, 0)));
    h.dispatch();
    let (c, t) = h.client("test.app", 300, 200);
    assert!(
        h.state.layout_box(Some(&small)).contains(
            h.state.win(t.id).expect("window").frame_rect().x,
            h.state.win(t.id).expect("window").frame_rect().y
        ),
        "the window maps on the small output"
    );
    (h, c, t.id, small, big)
}

#[test]
fn super_shift_arrows_carry_a_window_that_fits_to_the_other_output_at_its_size() {
    let (mut h, mut c, w, small, big) = two_sizes();
    h.state.move_to(w, 100, 120);
    h.roundtrip(&mut c);
    let frame = |h: &crate::harness::Harness| h.state.win(w).expect("window").frame_rect();
    let before = frame(&h);
    let (sw, bw) = (h.state.usable_area(Some(&small)), h.state.usable_area(Some(&big)));
    super_shift_arrow(&mut h, &mut c, KEY_RIGHT);
    let r = frame(&h);
    assert_eq!(r, crate::snap::carried_frame(before, sw, bw));
    assert_eq!(
        (r.x, r.width, r.height),
        (1024 + 200, before.width, before.height),
        "twice as far in, at its size"
    );
    assert!(bw.contains(r.x, r.y) && r.bottom() <= bw.bottom(), "inside the big work area");
    super_shift_arrow(&mut h, &mut c, KEY_RIGHT);
    let back = frame(&h);
    assert_eq!((back.x, back.width), (before.x, before.width), "Right wraps to the first");
    assert_eq!(back, before);
    super_shift_arrow(&mut h, &mut c, KEY_LEFT);
    assert_eq!(frame(&h).x, 1024 + 200, "Left wraps to the last");
}

#[test]
fn the_window_menus_move_to_screen_lists_the_other_output_and_carries_the_window_there() {
    let (mut h, mut c, w, small, big) = two_sizes();
    h.state.move_to(w, 100, 120);
    h.roundtrip(&mut c);
    let before = h.state.win(w).expect("window").frame_rect();
    let (sw, bw) = (h.state.usable_area(Some(&small)), h.state.usable_area(Some(&big)));
    h.state.open_window_menu(w, (100, 100), false);
    let at = (h.state.menus[0].items.iter())
        .position(|i| matches!(i, MenuItem::Entry { label, .. } if label == "Move to Screen"))
        .expect("a Move to Screen row with two outputs");
    h.state.menu_activate(0, at);
    let labels: Vec<&str> = (h.state.menus[1].items.iter())
        .filter_map(|i| match i {
            MenuItem::Entry { label, .. } => Some(label.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(labels.len(), 1, "only the other output: {labels:?}");
    h.state.menu_activate(1, 0);
    h.roundtrip(&mut c);
    let r = h.state.win(w).expect("window").frame_rect();
    assert_eq!(r, crate::snap::carried_frame(before, sw, bw));
}

#[test]
fn move_to_screen_numbers_two_identical_monitors_as_display_settings_does() {
    let mut h = crate::harness::Harness::new();
    h.head("TEST-1", 1024, 768);
    h.head("TEST-2", 1024, 768);
    let (_c, t) = h.client("test.app", 300, 200);
    h.state.open_window_menu(t.id, (100, 100), false);
    let at = (h.state.menus[0].items.iter())
        .position(|i| matches!(i, MenuItem::Entry { label, .. } if label == "Move to Screen"))
        .expect("a Move to Screen row with two outputs");
    h.state.menu_activate(0, at);
    let rows: Vec<(&str, Option<usize>)> = (h.state.menus[1].items.iter())
        .filter_map(|i| match i {
            MenuItem::Entry { label, mnemonic, .. } => Some((label.as_str(), *mnemonic)),
            _ => None,
        })
        .collect();
    assert_eq!(
        rows,
        [("2. Test (TEST-2)", Some(0))],
        "the other display by its number, keyed by it"
    );
}

#[test]
fn a_maximized_window_carried_to_the_other_output_stays_maximized_there() {
    let (mut h, mut c, w, small, big) = two_sizes();
    let normal = h.state.win(w).expect("window").frame_rect();
    h.state.set_maximized(w, true);
    h.roundtrip(&mut c);
    super_shift_arrow(&mut h, &mut c, KEY_RIGHT);
    let win = h.state.win(w).expect("window");
    assert!(win.maximized);
    assert_eq!(win.frame_rect(), h.state.usable_area(Some(&big)));
    h.state.set_maximized(w, false);
    h.roundtrip(&mut c);
    let r = h.state.win(w).expect("window").frame_rect();
    let (sw, bw) = (h.state.usable_area(Some(&small)), h.state.usable_area(Some(&big)));
    assert_eq!(
        r,
        crate::snap::carried_frame(normal, sw, bw),
        "it restores at its size on the big output"
    );
}

#[test]
fn super_shift_arrows_shrink_only_a_window_too_large_for_the_other_output() {
    let mut h = crate::harness::Harness::new();
    let big = h.add_output("TEST-1", 1920, 1080, Some((0, 0)));
    let small = h.add_output("TEST-2", 1440, 900, Some((1920, 0)));
    h.dispatch();
    let mut c = h.connect();
    let w = h.map_toplevel(&mut c, "test.app", 592, 278).id;
    h.state.move_to(w, 214, 163);
    h.roundtrip(&mut c);
    h.state.focus_window(w);
    let frame = |h: &crate::harness::Harness| h.state.win(w).expect("window").frame_rect();
    let fits = frame(&h);
    super_shift_arrow(&mut h, &mut c, KEY_RIGHT);
    let r = frame(&h);
    assert_eq!((r.width, r.height), (fits.width, fits.height), "it fits: same size");
    assert!(h.state.usable_area(Some(&small)).contains(r.x, r.y), "on TEST-2");
    super_shift_arrow(&mut h, &mut c, KEY_LEFT);
    assert_eq!(frame(&h), fits);
    let large = h.map_toplevel(&mut c, "test.app", 1500, 800).id;
    h.state.move_to(large, 100, 100);
    h.roundtrip(&mut c);
    h.state.focus_window(large);
    let before = h.state.win(large).expect("window").frame_rect();
    super_shift_arrow(&mut h, &mut c, KEY_RIGHT);
    let (sw, tw) = (h.state.usable_area(Some(&big)), h.state.usable_area(Some(&small)));
    let carried = h.state.win(large).expect("window").frame_rect();
    assert_eq!(
        carried,
        crate::snap::carried_frame(before, sw, tw),
        "too wide for TEST-2: the width in proportion, the height kept"
    );
    assert_eq!(carried.height, before.height);
    assert!(
        carried.width <= tw.width && carried.width < before.width,
        "the width shrinks to fit TEST-2: {} of {}",
        carried.width,
        tw.width
    );
}

#[test]
fn super_shift_arrow_round_trips_put_a_window_too_tall_for_the_other_output_back() {
    let mut h = crate::harness::Harness::new();
    let short = h.add_output("TEST-1", 1536, 864, Some((0, 0)));
    let tall = h.add_output("TEST-2", 1440, 900, Some((1536, 0)));
    h.dispatch();
    let mut c = h.connect();
    // On TEST-2, where it fits.
    h.pointer_to(2200.0, 400.0);
    let w = h.map_toplevel(&mut c, "test.app", 944, 850).id;
    h.state.move_to(w, 2005, 196);
    h.roundtrip(&mut c);
    h.state.focus_window(w);
    let frame = |h: &crate::harness::Harness| h.state.win(w).expect("window").frame_rect();
    let before = frame(&h);
    let low = h.state.usable_area(Some(&short));
    assert!(before.height > low.height, "too tall for TEST-1: {before:?}");
    for round in 0..3 {
        super_shift_arrow(&mut h, &mut c, KEY_LEFT);
        let there = frame(&h);
        assert!(
            there.width == before.width && there.height <= low.height,
            "round {round}: only the height shrinks on TEST-1: {there:?} in {low:?}"
        );
        super_shift_arrow(&mut h, &mut c, KEY_RIGHT);
        assert_eq!(frame(&h), before, "round {round}: back where it was on TEST-2");
    }
    assert!(h.state.layout_box(Some(&tall)).contains(before.x, before.y));
}

#[test]
fn super_up_fits_a_maximized_window_that_does_not_fill_its_screen() {
    let (mut h, mut c, t) = crate::harness::Harness::new().screen_and_window("test.app", 300, 200);
    h.roundtrip(&mut c);
    h.state.focus_window(t.id);
    h.state.set_maximized(t.id, true);
    h.roundtrip(&mut c);
    let frame = |h: &crate::harness::Harness| h.state.win(t.id).expect("window").frame_rect();
    let full = frame(&h);
    h.resize_self(&mut c, t, 300, 200);
    h.roundtrip(&mut c);
    assert_ne!(frame(&h), full, "its client drew a smaller size");
    super_arrow(&mut h, &mut c, KEY_UP);
    assert!(h.state.win(t.id).expect("window").maximized);
    assert_eq!(frame(&h), full);
}

#[test]
fn a_fullscreen_window_carried_to_the_other_output_fills_it_and_leaves_fullscreen_there() {
    let (mut h, mut c, w, small, big) = two_sizes();
    h.state.move_to(w, 100, 120);
    h.roundtrip(&mut c);
    let normal = h.state.win(w).expect("window").frame_rect();
    h.state.set_fullscreen(w, true);
    h.roundtrip(&mut c);
    super_shift_arrow(&mut h, &mut c, KEY_RIGHT);
    let win = h.state.win(w).expect("window");
    assert!(win.fullscreen);
    assert_eq!(win.frame_rect(), h.state.layout_box(Some(&big)));
    h.state.set_fullscreen(w, false);
    h.roundtrip(&mut c);
    let (sw, bw) = (h.state.usable_area(Some(&small)), h.state.usable_area(Some(&big)));
    assert_eq!(
        h.state.win(w).expect("window").frame_rect(),
        crate::snap::carried_frame(normal, sw, bw)
    );
}

#[test]
fn a_maximized_fullscreen_window_carried_to_the_other_output_leaves_fullscreen_maximized_there() {
    let (mut h, mut c, w, _, big) = two_sizes();
    h.state.set_maximized(w, true);
    h.state.set_fullscreen(w, true);
    h.roundtrip(&mut c);
    super_shift_arrow(&mut h, &mut c, KEY_RIGHT);
    assert_eq!(h.state.win(w).expect("window").frame_rect(), h.state.layout_box(Some(&big)));
    h.state.set_fullscreen(w, false);
    h.roundtrip(&mut c);
    let win = h.state.win(w).expect("window");
    assert!(win.maximized);
    assert_eq!(win.frame_rect(), h.state.usable_area(Some(&big)));
}

#[test]
fn a_snapped_window_carried_to_the_other_output_takes_the_same_zone_there() {
    let (mut h, mut c, w, _, big) = two_sizes();
    super_arrow(&mut h, &mut c, KEY_LEFT);
    assert!(h.state.wm.snap.group_of(w).is_some());
    super_shift_arrow(&mut h, &mut c, KEY_RIGHT);
    let bw = h.state.usable_area(Some(&big));
    let win = h.state.win(w).expect("window");
    assert!(win.snapped.is_some());
    assert_eq!(win.frame_rect(), Rect::new(bw.x, bw.y, bw.width / 2, bw.height));
    let live = h.state.snap_live();
    assert_eq!(
        h.state.wm.snap.member_zone(w, &big.name(), &|m| live.contains(&m)),
        Some(0),
        "a member of the big output's group"
    );
    assert!(!h.state.snap_assist_open(), "no snap assist for a carry");
    super_arrow(&mut h, &mut c, KEY_DOWN);
    let r = h.state.win(w).expect("window").frame_rect();
    assert!(bw.contains(r.x, r.y), "unsnapped, it stays on the big output");
}

#[test]
fn a_snapped_window_carried_maximized_or_fullscreen_goes_back_to_the_same_zone_there() {
    for (maximized, fullscreen, x11) in [
        (true, false, false),
        (false, true, false),
        (true, true, false),
        (true, false, true),
        (false, true, true),
    ] {
        let (mut h, mut c, mut w, _, big) = two_sizes();
        let x = x11.then(|| h.connect_x11());
        if let Some(x) = &x {
            w = h.map_x11_csd(x, "test.x11", (452, 352), [26, 26, 23, 29]);
            h.state.move_to(w, 100, 120);
            h.state.focus_window(w);
        }
        super_arrow(&mut h, &mut c, KEY_RIGHT);
        if maximized {
            super_arrow(&mut h, &mut c, KEY_UP);
        }
        assert_eq!(h.state.win(w).expect("window").maximized, maximized);
        h.state.set_fullscreen(w, fullscreen);
        h.roundtrip(&mut c);
        super_shift_arrow(&mut h, &mut c, KEY_RIGHT);
        h.state.set_fullscreen(w, false);
        h.roundtrip(&mut c);
        if maximized {
            super_arrow(&mut h, &mut c, KEY_DOWN);
        }
        if x11 {
            h.x11_settle(w);
        }
        let bw = h.state.usable_area(Some(&big));
        let win = h.state.win(w).expect("window");
        assert_eq!(
            win.shown_frame(win.frame_rect()),
            Rect::new(bw.x + bw.width / 2, bw.y, bw.width / 2, bw.height),
            "maximized: {maximized}, fullscreen: {fullscreen}, X11: {x11}"
        );
        let other = h.map_toplevel(&mut c, "other.app", 300, 200).id;
        h.state.move_to_output(other, &big);
        super_arrow(&mut h, &mut c, KEY_LEFT);
        assert!(h.state.wm.snap.shares_group(w, other), "one border with a window snapped beside");
    }
}

#[test]
fn a_window_of_a_picked_or_corner_layout_keeps_its_zone_on_the_other_output_and_back() {
    let thirds = ZoneLayout::parse("1|1|1").unwrap();
    let quarters = crate::snap::quarters();
    for (layout, zone, corner) in
        [(&quarters, 0, true), (&quarters, 1, true), (&quarters, 3, false), (&thirds, 1, false)]
    {
        for (held, over) in [(false, None), (true, None), (false, Some(true)), (false, Some(false))]
        {
            let (mut h, mut c, w, small, big) = two_sizes();
            if held {
                let other = h.map_toplevel(&mut c, "other.app", 300, 200).id;
                h.state.move_to_output(other, &big);
                super_arrow(&mut h, &mut c, KEY_LEFT);
                h.state.close_overview();
                h.state.focus_window(w);
            }
            if corner {
                let y = if zone == 1 { 767.0 } else { 0.0 };
                caption_drag(&mut h, &mut c, w, &[(500.0, 400.0), (0.0, y)]);
            } else {
                pick(&mut h.state, w, &small, &PickCell::Layout(layout.clone()), zone);
                h.roundtrip(&mut c);
            }
            h.state.close_overview();
            let zone_on =
                |h: &Harness, o: &Output| layout.zones(h.state.usable_area(Some(o)))[zone];
            let frame = |h: &Harness| h.state.win(w).expect("window").frame_rect();
            assert_eq!(frame(&h), zone_on(&h, &small));
            let to_restore = |h: &mut Harness, on: bool| match over {
                Some(true) => h.state.set_maximized(w, on),
                Some(false) => h.state.set_fullscreen(w, on),
                None => {}
            };
            let row = format!("{layout:?} {zone}, another there: {held}, maximized: {over:?}");
            to_restore(&mut h, true);
            h.roundtrip(&mut c);
            super_shift_arrow(&mut h, &mut c, KEY_RIGHT);
            to_restore(&mut h, false);
            h.roundtrip(&mut c);
            assert_eq!(frame(&h), zone_on(&h, &big), "there, {row}");
            if corner && !held {
                let other = h.map_toplevel(&mut c, "other.app", 300, 200).id;
                h.state.move_to_output(other, &big);
                h.state.focus_window(other);
                super_arrow(&mut h, &mut c, KEY_RIGHT);
                assert_eq!(
                    h.state.win(other).expect("window").frame_rect(),
                    halves().zones(h.state.usable_area(Some(&big)))[1],
                    "over quarters that a corner drop made, a half"
                );
                h.state.close_overview();
                h.state.focus_window(w);
            }
            super_shift_arrow(&mut h, &mut c, KEY_LEFT);
            assert_eq!(frame(&h), zone_on(&h, &small), "back, {row}");
        }
    }
}

#[test]
fn super_down_walks_maximized_and_snapped_back_to_restored_then_minimizes() {
    let (mut h, mut c, t) = crate::harness::Harness::new().screen_and_window("test.app", 300, 200);
    let before = h.state.win(t.id).expect("window").frame_rect();
    let restored = |h: &crate::harness::Harness| {
        let w = h.state.win(t.id).expect("window");
        assert!(!w.maximized && w.snapped.is_none() && !w.minimized);
        assert_eq!(w.frame_rect(), before);
    };

    super_arrow(&mut h, &mut c, KEY_UP);
    assert!(h.state.win(t.id).expect("window").maximized);
    super_arrow(&mut h, &mut c, KEY_DOWN);
    restored(&h);
    super_arrow(&mut h, &mut c, KEY_DOWN);
    assert!(h.state.win(t.id).expect("window").minimized);
    h.state.set_minimized(t.id, false);
    h.roundtrip(&mut c);
    restored(&h);

    super_arrow(&mut h, &mut c, KEY_LEFT);
    assert!(h.state.win(t.id).expect("window").snapped.is_some());
    super_arrow(&mut h, &mut c, KEY_DOWN);
    restored(&h);
    super_arrow(&mut h, &mut c, KEY_DOWN);
    assert!(h.state.win(t.id).expect("window").minimized);
    super_arrow(&mut h, &mut c, KEY_DOWN);
    assert!(h.state.win(t.id).expect("window").minimized, "a further press leaves it minimized");
}

#[test]
fn super_down_minimizes_only_what_the_title_bar_could() {
    let (mut h, mut c, main) =
        crate::harness::Harness::new().screen_and_window("test.app", 300, 200);
    let fixed = h.map_toplevel_after(&mut c, "fixed.app", 300, 200, |hs, c, t| {
        let top = &c.side.shells[t.shell].toplevel;
        top.set_min_size(300, 200);
        top.set_max_size(300, 200);
        hs.roundtrip(c);
    });
    assert!(!h.state.win(fixed.id).expect("window").snappable());
    assert_eq!(h.state.focused, Some(fixed.id));
    super_arrow(&mut h, &mut c, KEY_DOWN);
    assert!(
        h.state.win(fixed.id).expect("window").minimized,
        "a fixed-size window has a Minimize button and is always restored"
    );

    h.state.focus_window(main.id);
    h.state.set_fullscreen(main.id, true);
    h.roundtrip(&mut c);
    super_arrow(&mut h, &mut c, KEY_DOWN);
    let w = h.state.win(main.id).expect("window");
    assert!(w.fullscreen && !w.minimized, "a fullscreen window is off the chain");
    h.state.set_fullscreen(main.id, false);
    h.roundtrip(&mut c);

    let dialog = h.map_modal(&mut c, "test.app", main, (200, 100));
    assert_eq!(h.state.focused, Some(dialog.id));
    super_arrow(&mut h, &mut c, KEY_DOWN);
    assert!(!h.state.win(dialog.id).expect("window").minimized, "a dialog has no Minimize button");
    assert!(!h.state.win(main.id).expect("window").minimized);
}

#[test]
fn super_down_leaves_unowned_prompts_fixed_dialogs_and_override_redirect_windows_alone() {
    use crate::window::{FIXED_DIALOG_TAG, PROMPT_TAG};
    let (mut h, mut c) = crate::harness::Harness::new().screen_and_client();
    let prompt = h.map_dialog(&mut c, "test.app", None, PROMPT_TAG, (300, 200));
    let fixed = h.map_dialog(&mut c, "test.app", None, FIXED_DIALOG_TAG, (300, 200));
    let popup = h.map_toplevel(&mut c, "test.app", 200, 100);
    if let Some(w) = h.state.win_mut(popup.id) {
        w.override_redirect = true;
    }
    for (t, what) in
        [(prompt, "a prompt"), (fixed, "a fixed dialog"), (popup, "an override-redirect window")]
    {
        h.state.focus_window(t.id);
        assert_eq!(h.state.focused, Some(t.id), "{what} has the focus");
        super_arrow(&mut h, &mut c, KEY_DOWN);
        assert!(!h.state.win(t.id).expect("window").minimized, "{what} has no Minimize and stays");
    }
}

#[test]
fn super_down_leaves_a_maximized_window_that_turned_fixed_size_maximized() {
    let (mut h, mut c, t) = crate::harness::Harness::new().screen_and_window("test.app", 300, 200);
    super_arrow(&mut h, &mut c, KEY_UP);
    assert!(h.state.win(t.id).expect("window").maximized);
    let (w, ht) = c.side.shells[t.shell].size;
    let top = c.side.shells[t.shell].toplevel.clone();
    top.set_min_size(w, ht);
    top.set_max_size(w, ht);
    h.draw_self(&mut c, t, 0xff_ff_ff_ff);
    let win = h.state.win(t.id).expect("window");
    assert!(!win.snappable(), "fixed size");
    assert!(win.maximized);
    super_arrow(&mut h, &mut c, KEY_DOWN);
    let win = h.state.win(t.id).expect("window");
    assert!(win.maximized && !win.minimized, "no step from maximized without a resize");
}

/// Every motion along `path` settles.
fn caption_drag(
    h: &mut crate::harness::Harness,
    c: &mut crate::harness::TestClient,
    t: WindowId,
    path: &[(f64, f64)],
) {
    let r = h.state.win(t).expect("window").frame_rect();
    h.pointer_to(f64::from(r.x + r.width / 2), f64::from(r.y + 10));
    h.button(crate::harness::LEFT, true);
    for &(x, y) in path {
        h.pointer_to(x, y);
        h.roundtrip(c);
        h.state.settle_moves();
    }
    h.button(crate::harness::LEFT, false);
    h.roundtrip(c);
}

#[test]
fn a_window_minimized_while_dragged_stays_minimized_after_the_release() {
    let (mut h, mut c, t) = crate::harness::Harness::new().screen_and_window("test.app", 300, 200);
    h.state.move_to(t.id, 300, 300);
    let dialog = h.map_dialog(&mut c, "test.app", Some(t), "", (120, 80));
    for held in [t.id, dialog.id] {
        let r = h.state.win(held).expect("window").frame_rect();
        h.pointer_to(f64::from(r.x + r.width / 2), f64::from(r.y + 10));
        h.button(crate::harness::LEFT, true);
        h.pointer_to(512.0, 200.0);
        h.state.settle_moves();
        assert!(h.state.interaction.acts_on(held));
        h.state.set_minimized(t.id, true);
        assert!(!h.state.interaction.acts_on(held), "the drag ends");
        h.pointer_to(512.0, 0.0);
        h.button(crate::harness::LEFT, false);
        h.roundtrip(&mut c);
        let win = h.state.win(t.id).expect("window");
        assert!(win.minimized && !win.maximized);
        h.state.set_minimized(t.id, false);
    }
}

#[test]
fn a_drop_on_the_top_edge_beside_the_bars_tiles_maximizes() {
    for (screen, size, at, path) in [
        ((1024, 768), (300, 200), (300, 300), [(512, 100), (512, 40), (512, 0)]),
        ((720, 450), (584, 300), (68, 60), [(360, 120), (360, 60), (300, 0)]),
    ] {
        let config = crate::config::Config::parse("[effects]\nreduce_motion = true\n");
        let mut h = crate::harness::Harness::with_config(config.unwrap());
        let out = h.output("TEST-1", screen.0, screen.1);
        let (mut c, t) = h.client("test.app", size.0, size.1);
        h.state.move_to(t.id, at.0, at.1);
        let r = h.state.win(t.id).expect("window").frame_rect();
        h.pointer_to(f64::from(r.x + r.width / 2), f64::from(r.y + 10));
        h.button(crate::harness::LEFT, true);
        for (x, y) in path {
            h.pointer_to(f64::from(x), f64::from(y));
            h.roundtrip(&mut c);
            h.state.settle_moves();
        }
        let bar = crate::snapbarview::bar_rect(&h.state, &out).expect("the bar is out");
        assert!(
            (bar.x..bar.right()).contains(&path[2].0) && bar.y > 0,
            "the pointer is above the bar's panel: {bar:?}"
        );
        assert!(bar.x > 0 && bar.right() < screen.0, "the bar inside the screen: {bar:?}");
        h.button(crate::harness::LEFT, false);
        h.roundtrip(&mut c);
        assert!(h.state.win(t.id).expect("window").maximized, "maximized at {screen:?}");
    }
}

#[test]
fn a_window_dropped_above_the_work_area_keeps_its_title_bar_on_screen() {
    let text = "[window_snapping]\nenabled = false\n";
    for (maximized, drag) in
        [(false, [(512.0, 100.0), (512.0, 0.0)]), (true, [(512.0, 300.0), (512.0, 2.0)])]
    {
        let mut h = crate::harness::Harness::with_toml(text);
        let out = h.output("TEST-1", 1024, 768);
        let (mut c, t) = h.client("test.app", 300, 200);
        h.state.move_to(t.id, 300, 300);
        h.state.set_maximized(t.id, maximized);
        h.roundtrip(&mut c);
        caption_drag(&mut h, &mut c, t.id, &drag);
        let w = h.state.win(t.id).expect("window");
        assert!(!w.maximized, "neither snapped nor maximized still, begun maximized: {maximized}");
        let top = h.state.usable_area(Some(&out)).y;
        assert_eq!(w.frame_rect().y, top, "begun maximized: {maximized}");
    }
}

#[test]
fn an_x11_window_drawing_its_own_shadow_dropped_above_the_work_area_shows_its_frame_at_the_top() {
    let mut h = crate::harness::Harness::with_toml("[window_snapping]\nenabled = false\n");
    let out = h.output("TEST-1", 1024, 768);
    let x = h.connect_x11();
    let t = h.map_x11_csd(&x, "test.app", (452, 352), [26, 26, 23, 29]);
    h.state.move_to(t, 300, 300);
    h.pointer_to(500.0, 400.0);
    h.button(crate::harness::LEFT, true);
    h.state.begin_move(t, true);
    h.pointer_to(500.0, 69.0);
    h.state.settle_moves();
    h.button(crate::harness::LEFT, false);
    let w = h.state.win(t).expect("window");
    assert_eq!(w.shown_frame(w.frame_rect()).y, h.state.usable_area(Some(&out)).y);
}

#[test]
fn an_x11_window_drawing_its_own_shadow_dragged_out_of_maximized_keeps_its_title_bar_under_the_pointer()
 {
    let mut h = crate::harness::Harness::with_toml("[window_snapping]\nenabled = false\n");
    h.output("TEST-1", 1024, 768);
    let x = h.connect_x11();
    let t = h.map_x11_csd(&x, "test.app", (452, 352), [26, 26, 23, 29]);
    h.state.set_maximized(t, true);
    let top = h.state.win(t).expect("window").frame_rect().y;
    h.pointer_to(500.0, f64::from(top + 10));
    h.button(crate::harness::LEFT, true);
    h.state.begin_move(t, true);
    h.pointer_to(600.0, 400.0);
    h.state.settle_moves();
    h.button(crate::harness::LEFT, false);
    let w = h.state.win(t).expect("window");
    assert!(!w.maximized);
    assert_eq!(
        w.shown_frame(w.frame_rect()).y,
        390,
        "the title bar's top is 10 px above the pointer, as pressed"
    );
}

#[test]
fn an_x11_window_drawing_its_own_shadow_shows_its_frame_in_its_zone_and_shares_the_border() {
    let mut h = Harness::new();
    let out = h.output("TEST-1", 1024, 768);
    let area = h.state.usable_area(Some(&out));
    let x = h.connect_x11();
    let t = h.map_x11_csd(&x, "test.app", (480, 380), [40, 40, 30, 50]);
    let least = x11rb::properties::WmSizeHints { min_size: Some((300, 200)), ..Default::default() };
    h.set_x11_size_hints(&x, h.x11_id(t), &least);
    h.until("its smallest size is known", |s| s.win(t).unwrap().size_limits().min.0 == 300);
    let (mut c, other) = h.client("test.other", 300, 200);
    h.state.apply_layout(&out, halves(), false, other.id, 1);
    h.state.apply_layout(&out, halves(), false, t, 0);
    let mut fills = |h: &mut Harness, line: i32| {
        h.x11_settle(t);
        h.roundtrip(&mut c);
        let (t, o) = (h.state.win(t).unwrap(), h.state.win(other.id).unwrap());
        let left = Rect::new(area.x, area.y, line - area.x, area.height);
        assert_eq!((t.shown_frame(t.frame_rect()), o.frame_rect().x), (left, line));
        assert_eq!(h.state.active_zones(&out).0[0], left, "its zone");
    };
    let half = area.x + area.width / 2;
    fills(&mut h, half);
    let kept = h.state.frame_of(t).unwrap();
    assert_eq!((kept.x, kept.y, kept.width, kept.height), (0, 0, half, area.height));

    h.state.focus_window(t);
    h.state.settle_moves();
    let y = area.y + 300;
    assert_eq!(grip_at(&h, (half + 1, y)), Some((t, Edges::RIGHT)));
    let beside = h.state.scene_hit((f64::from(half + 10), f64::from(y)).into());
    assert!(
        matches!(beside, crate::input::Hit::Surface { window: Some(w), .. } if w == other.id),
        "its shadow leaves the neighbour to the pointer"
    );
    for (w, edge, to, line) in [
        (t, Edges::RIGHT, half - 60, half - 60),
        (other.id, Edges::LEFT, area.x + 10, area.x + 300 - 80),
    ] {
        let from = h.state.win(other.id).unwrap().frame_rect().x;
        h.pointer_to(f64::from(from), f64::from(y));
        h.state.begin_resize(w, edge);
        h.pointer_to(f64::from(to), f64::from(y));
        h.state.settle_moves();
        h.state.end_interaction();
        fills(&mut h, line);
    }

    h.state.begin_key_size(other.id);
    for key in [KEY_LEFT, KEY_RIGHT, KEY_RIGHT] {
        h.tap_key(key);
    }
    h.x11_settle(t);
    h.tap_key(KEY_ESC);
    fills(&mut h, area.x + 300 - 80);

    h.state.centre_window(t);
    let centred = h.state.win(t).unwrap();
    assert_eq!(centred.shown_frame(centred.frame_rect()).y, area.y, "as high as the work area");
}

/// 600 px tall, its top 5 px above TEST-1; drag snapping is off.
fn above_the_top() -> (crate::harness::Harness, crate::harness::TestClient, WindowId) {
    let (mut h, c, t) = crate::harness::Harness::with_toml("[window_snapping]\nenabled = false\n")
        .screen_and_window("test.app", 300, 600);
    h.state.move_to(t.id, 300, -5);
    (h, c, t.id)
}

fn top_of(h: &crate::harness::Harness, w: WindowId) -> i32 {
    h.state.win(w).expect("window").frame_rect().y
}

#[test]
fn a_caption_click_that_moves_nothing_leaves_a_window_above_the_work_area() {
    let (mut h, mut c, w) = above_the_top();
    let r = h.state.win(w).expect("window").frame_rect();
    h.pointer_to(f64::from(r.x + r.width / 2), f64::from(r.y + 12));
    h.button(crate::harness::LEFT, true);
    h.button(crate::harness::LEFT, false);
    h.roundtrip(&mut c);
    assert_eq!(top_of(&h, w), -5);
}

#[test]
fn a_super_drag_leaves_a_window_above_the_work_area() {
    let (mut h, mut c, w) = above_the_top();
    h.key(KEY_LEFTMETA, true);
    h.pointer_to(450.0, 300.0);
    h.button(crate::harness::LEFT, true);
    h.pointer_to(450.0, 260.0);
    h.roundtrip(&mut c);
    h.state.settle_moves();
    h.button(crate::harness::LEFT, false);
    h.key(KEY_LEFTMETA, false);
    h.roundtrip(&mut c);
    assert_eq!(top_of(&h, w), -45);
}

#[test]
fn a_keyboard_move_leaves_a_window_above_the_work_area() {
    let (mut h, mut c, w) = above_the_top();
    h.state.begin_key_move(w);
    for _ in 0..5 {
        h.state.interaction_key(crate::keys::KEY_Up);
    }
    h.state.settle_moves();
    let moved = top_of(&h, w);
    assert!(moved < -5, "the arrows move it up: {moved}");
    h.state.interaction_key(crate::keys::KEY_Return);
    h.roundtrip(&mut c);
    assert_eq!(top_of(&h, w), moved);
}

/// Drops a window with its top 2 px above the seam between two stacked outputs, drag snapping off
/// and the taskbars at `position`. Returns its top.
fn seam_drop(position: &str) -> i32 {
    let text =
        format!("[window_snapping]\nenabled = false\n[taskbar]\nposition = \"{position}\"\n");
    let mut h = crate::harness::Harness::with_toml(&text);
    h.add_output("TEST-1", 1024, 768, Some((0, 0)));
    h.add_output("TEST-2", 1024, 768, Some((0, 768)));
    h.dispatch();
    let (mut c, t) = h.client("test.app", 300, 200);
    h.state.move_to(t.id, 300, 1000);
    caption_drag(&mut h, &mut c, t.id, &[(512.0, 900.0), (512.0, 776.0)]);
    h.state.win(t.id).expect("window").frame_rect().y
}

#[test]
fn a_drop_with_its_title_bar_on_the_output_above_stays_there() {
    assert_eq!(seam_drop("left"), 766);
}

#[test]
fn a_drop_with_its_title_bar_under_the_output_aboves_taskbar_comes_down() {
    assert_eq!(seam_drop("bottom"), 768);
}

#[test]
fn a_window_maximized_by_a_drop_on_another_output_restores_on_that_output() {
    let (mut h, mut c, w, _, big) = two_sizes();
    h.state.move_to(w, 100, 120);
    h.roundtrip(&mut c);
    let before = h.state.win(w).expect("window").frame_rect();
    caption_drag(&mut h, &mut c, w, &[(1500.0, 300.0), (1500.0, 0.0)]);
    assert!(h.state.win(w).expect("window").maximized);
    h.state.set_maximized(w, false);
    h.roundtrip(&mut c);
    let r = h.state.win(w).expect("window").frame_rect();
    let bw = h.state.usable_area(Some(&big));
    assert_eq!(
        r,
        Rect::new(1500 - before.width / 2, bw.y, before.width, before.height),
        "its size where it was let go, inside the big output's work area"
    );
}

#[test]
fn a_top_edge_drop_maximizes_on_the_output_under_the_pointer() {
    let mut h = crate::harness::Harness::new();
    let small = h.add_output("TEST-1", 1024, 768, Some((0, 0)));
    let big = h.add_output("TEST-2", 2048, 1536, Some((1024, 0)));
    h.dispatch();
    let mut c = h.connect();
    let w = h.map_toplevel(&mut c, "test.app", 800, 300).id;
    h.state.move_to(w, 100, 120);
    h.roundtrip(&mut c);
    let r = h.state.win(w).expect("window").frame_rect();
    h.pointer_to(f64::from(r.x + 30), f64::from(r.y + 10));
    h.button(crate::harness::LEFT, true);
    for (x, y) in [(1000.0, 300.0), (1000.0, 0.0)] {
        h.pointer_to(x, y);
        h.roundtrip(&mut c);
        h.state.settle_moves();
    }
    let at = h.state.win(w).expect("window").frame_rect();
    assert_eq!(
        h.state.output_most_over(at).map(|o| o.name()),
        Some(big.name()),
        "most of the window hangs over TEST-2: {at:?}"
    );
    h.button(crate::harness::LEFT, false);
    h.roundtrip(&mut c);
    let win = h.state.win(w).expect("window");
    assert!(win.maximized);
    assert_eq!(win.frame_rect(), h.state.usable_area(Some(&small)));
}

#[test]
fn a_window_centred_on_no_output_snaps_on_the_output_most_under_it() {
    let mut h = crate::harness::Harness::new();
    h.add_output("TEST-1", 1024, 768, Some((0, 0)));
    let short = h.add_output("TEST-2", 1024, 300, Some((1024, 0)));
    h.dispatch();
    let mut c = h.connect();
    let w = h.map_toplevel(&mut c, "test.app", 300, 900).id;
    h.state.move_to(w, 1100, 0);
    h.roundtrip(&mut c);
    let r = h.state.win(w).expect("window").frame_rect();
    let centre = (f64::from(r.x + r.width / 2), f64::from(r.y + r.height / 2));
    assert_eq!(h.state.output_under(centre.0, centre.1), None, "its centre is on no output: {r:?}");
    assert_eq!(h.state.output_for_frame(r), Some(short.clone()));
    super_arrow(&mut h, &mut c, KEY_LEFT);
    let work = h.state.usable_area(Some(&short));
    let r = h.state.win(w).expect("window").frame_rect();
    assert_eq!((r.x, r.y), (work.x, work.y), "TEST-2's left half: {r:?}");
}

#[test]
fn a_window_snapped_by_a_drop_on_another_output_restores_on_that_output() {
    let (mut h, mut c, w, _, big) = two_sizes();
    h.state.move_to(w, 100, 120);
    h.roundtrip(&mut c);
    let before = h.state.win(w).expect("window").frame_rect();
    caption_drag(&mut h, &mut c, w, &[(1500.0, 300.0), (3060.0, 700.0)]);
    let win = h.state.win(w).expect("window");
    let bw = h.state.usable_area(Some(&big));
    assert_eq!(
        win.snapped,
        Some(Rect::new(bw.right() - before.width, 690, before.width, before.height)),
        "its size where it was let go, inside the big output's work area"
    );
}

#[test]
fn a_window_dropped_on_a_smaller_output_it_does_not_fit_fills_its_work_area() {
    let mut h = crate::harness::Harness::with_toml("[window_snapping]\nenabled = false\n");
    let small = h.add_output("TEST-1", 1024, 768, Some((0, 0)));
    h.add_output("TEST-2", 2048, 1536, Some((1024, 0)));
    h.dispatch();
    let mut c = h.connect();
    // On TEST-2, where it fits.
    h.pointer_to(2000.0, 700.0);
    let w = h.map_toplevel(&mut c, "test.app", 1500, 1000).id;
    h.state.move_to(w, 1100, 100);
    h.roundtrip(&mut c);
    caption_drag(&mut h, &mut c, w, &[(800.0, 300.0), (500.0, 300.0)]);
    assert_eq!(
        h.state.win(w).expect("window").frame_rect(),
        h.state.usable_area(Some(&small)),
        "too wide and too tall: cut to the small output's work area"
    );
}

#[test]
fn a_drop_mostly_on_its_own_output_keeps_its_size_with_the_pointer_on_the_next() {
    let mut h = crate::harness::Harness::with_toml("[window_snapping]\nenabled = false\n");
    h.add_output("TEST-1", 1920, 1080, Some((0, 0)));
    h.add_output("TEST-2", 1024, 768, Some((1920, 0)));
    h.dispatch();
    let mut c = h.connect();
    let w = h.map_toplevel(&mut c, "test.app", 1700, 600).id;
    h.state.move_to(w, 100, 100);
    h.roundtrip(&mut c);
    let before = h.state.win(w).expect("window").frame_rect();
    let grab = (f64::from(before.right() - 150), f64::from(before.y + 10));
    h.pointer_to(grab.0, grab.1);
    h.button(crate::harness::LEFT, true);
    h.pointer_to(grab.0 + 300.0, grab.1);
    assert!(h.state.pointer_location().x > 1920.0, "the pointer on TEST-2");
    h.roundtrip(&mut c);
    h.state.settle_moves();
    h.button(crate::harness::LEFT, false);
    h.roundtrip(&mut c);
    assert_eq!(
        h.state.win(w).expect("window").frame_rect(),
        Rect::new(before.x + 300, before.y, before.width, before.height)
    );
}

#[test]
fn a_window_dropped_on_another_output_it_fits_keeps_its_size() {
    let (mut h, mut c, w, _, _) = two_sizes();
    let before = h.state.win(w).expect("window").frame_rect();
    caption_drag(&mut h, &mut c, w, &[(1500.0, 400.0)]);
    let r = h.state.win(w).expect("window").frame_rect();
    assert_eq!((r.width, r.height), (before.width, before.height));
}

#[test]
fn a_snap_into_a_zone_narrower_than_the_windows_minimum_stays_on_its_output() {
    let mut h = crate::harness::Harness::new();
    let narrow = h.add_output("TEST-1", 720, 450, Some((0, 0)));
    h.add_output("TEST-2", 1024, 768, Some((720, 0)));
    h.dispatch();
    let (mut c, t) = h.client("test.app", 450, 200);
    let top = c.side.shells[t.shell].toplevel.clone();
    top.set_min_size(400, 100);
    h.draw_self(&mut c, t, 0xff_ff_ff_ff);
    h.state.move_to(t.id, 100, 50);
    h.roundtrip(&mut c);
    h.state.focus_window(t.id);
    super_arrow(&mut h, &mut c, KEY_RIGHT);
    let r = h.state.win(t.id).expect("window").frame_rect();
    let work = h.state.usable_area(Some(&narrow));
    assert!(r.width > work.width / 2, "wider than the half: {r:?}");
    assert_eq!(r.right(), work.right(), "its right side on the output's: {r:?}");
}

#[test]
fn a_drag_along_the_top_band_from_a_title_bar_inside_it_maximizes() {
    let mut h = crate::harness::Harness::with_toml("[effects]\nreduce_motion = true\n");
    h.output("TEST-1", 720, 450);
    let (mut c, t) = h.client("test.app", 400, 300);
    h.state.move_to(t.id, 100, 0);
    let r = h.state.win(t.id).expect("window").frame_rect();
    let (x, y) = (f64::from(r.x + r.width / 2), f64::from(r.y + 10));
    caption_drag(&mut h, &mut c, t.id, &[(x + 8.0, y - 4.0)]);
    assert!(!h.state.win(t.id).expect("window").maximized, "a nudge inside the band");
    h.state.move_to(t.id, 100, 0);
    caption_drag(&mut h, &mut c, t.id, &[(260.0, 5.0), (220.0, 0.0)]);
    assert!(h.state.win(t.id).expect("window").maximized);
}

#[test]
fn a_snapped_window_dragged_sideways_along_the_top_band_comes_out_free() {
    let (mut h, mut c, t) = crate::harness::Harness::with_toml("[effects]\nreduce_motion = true\n")
        .screen_and_window("test.app", 300, 200);
    h.state.focus_window(t.id);
    super_arrow(&mut h, &mut c, KEY_LEFT);
    assert!(h.state.win(t.id).expect("window").snapped.is_some());
    caption_drag(&mut h, &mut c, t.id, &[(500.0, 10.0), (800.0, 10.0)]);
    let win = h.state.win(t.id).expect("window");
    assert!(!win.maximized && win.snapped.is_none(), "free: {:?}", win.frame_rect());
}

/// Drags a window from the left half by its title bar onto the usable area's top row, in ten steps
/// as a hand would.
fn snapped_window_dragged_up_maximizes(config: &str) -> bool {
    let mut h = crate::harness::Harness::with_toml(config);
    let out = h.output("TEST-1", 1024, 768);
    let (mut c, t) = h.client("test.app", 300, 200);
    h.state.focus_window(t.id);
    super_arrow(&mut h, &mut c, KEY_LEFT);
    let work = h.state.usable_area(Some(&out));
    let r = h.state.win(t.id).expect("window").frame_rect();
    let band = h.state.config.window_snapping.distance;
    assert!(
        h.state.win(t.id).expect("window").snapped.is_some() && r.y + 10 < work.y + band,
        "a snapped title bar in the top band: {r:?} over {work:?}"
    );
    let (x, y) = (f64::from(r.x + r.width / 2), f64::from(r.y + 10));
    let rise = y - f64::from(work.y);
    let path: Vec<(f64, f64)> =
        (1..=10).map(|i| (x - 10.0 * f64::from(i), y - rise * f64::from(i) / 10.0)).collect();
    caption_drag(&mut h, &mut c, t.id, &path);
    h.state.win(t.id).expect("window").maximized
}

#[test]
fn a_snapped_window_dragged_up_onto_the_top_row_maximizes() {
    for bar in ["", "[taskbar]\nposition = \"top\"\n"] {
        let config = format!("[effects]\nreduce_motion = true\n{bar}");
        assert!(snapped_window_dragged_up_maximizes(&config), "{bar}");
    }
}

#[test]
fn a_snapped_window_pressed_on_the_top_row_and_slid_along_it_comes_out_free() {
    let (mut h, mut c, t) = crate::harness::Harness::with_toml("[effects]\nreduce_motion = true\n")
        .screen_and_window("test.app", 300, 200);
    h.state.focus_window(t.id);
    super_arrow(&mut h, &mut c, KEY_LEFT);
    assert!(h.state.win(t.id).expect("window").snapped.is_some());
    // As a client-drawn caption flush to the top does.
    h.pointer_to(256.0, 0.0);
    h.button(crate::harness::LEFT, true);
    h.state.begin_move(t.id, true);
    for x in [300.0, 400.0, 500.0, 600.0] {
        h.pointer_to(x, 0.0);
        h.roundtrip(&mut c);
        h.state.settle_moves();
    }
    h.button(crate::harness::LEFT, false);
    h.roundtrip(&mut c);
    let win = h.state.win(t.id).expect("window");
    assert!(!win.maximized && win.snapped.is_none(), "free: {:?}", win.frame_rect());
}

#[test]
fn a_maximized_window_slid_sideways_that_brushes_the_top_row_comes_out_restored() {
    let (mut h, mut c, t) = crate::harness::Harness::with_toml("[effects]\nreduce_motion = true\n")
        .screen_and_window("test.app", 300, 200);
    h.state.set_maximized(t.id, true);
    h.roundtrip(&mut c);
    caption_drag(&mut h, &mut c, t.id, &[(700.0, 10.0), (750.0, 0.0), (900.0, 10.0)]);
    let win = h.state.win(t.id).expect("window");
    assert!(!win.maximized, "restored: {:?}", win.frame_rect());
}

#[test]
fn a_maximized_window_slid_along_the_top_band_onto_another_output_maximizes_there() {
    let mut h = crate::harness::Harness::with_toml("[effects]\nreduce_motion = true\n");
    h.add_output("TEST-1", 1024, 768, Some((0, 0)));
    let right = h.add_output("TEST-2", 1024, 768, Some((1024, 0)));
    h.dispatch();
    let (mut c, t) = h.client("test.app", 300, 200);
    h.state.set_maximized(t.id, true);
    h.roundtrip(&mut c);
    assert!(h.state.win(t.id).expect("window").frame_rect().right() <= 1024);
    let path = [(700.0, 10.0), (1100.0, 10.0), (1500.0, 10.0)];
    caption_drag(&mut h, &mut c, t.id, &path);
    let win = h.state.win(t.id).expect("window");
    assert!(win.maximized, "maximized: {:?}", win.frame_rect());
    let r = win.frame_rect();
    assert!(h.state.layout_box(Some(&right)).contains(r.x, r.y), "on TEST-2: {r:?}");
}

/// The button stays down.
fn super_drag_out_of_fullscreen(
    h: &mut Harness,
    c: &mut crate::harness::TestClient,
    w: WindowId,
    to: (f64, f64),
) {
    h.state.set_fullscreen(w, true);
    h.roundtrip(c);
    h.key(KEY_LEFTMETA, true);
    h.pointer_to(512.0, 384.0);
    h.button(LEFT, true);
    h.key(KEY_LEFTMETA, false);
    h.pointer_to(to.0, to.1);
    h.roundtrip(c);
    h.state.settle_moves();
}

#[test]
fn a_fullscreen_window_dragged_with_super_comes_out_at_its_size_from_before() {
    let (mut h, mut c, t) = crate::harness::Harness::with_toml("[effects]\nreduce_motion = true\n")
        .screen_and_window("test.app", 300, 200);
    h.state.move_to(t.id, 100, 120);
    h.roundtrip(&mut c);
    let before = h.state.win(t.id).expect("window").frame_rect();
    super_drag_out_of_fullscreen(&mut h, &mut c, t.id, (600.0, 400.0));
    h.button(LEFT, false);
    h.roundtrip(&mut c);
    let win = h.state.win(t.id).expect("window");
    assert!(!win.fullscreen && !win.maximized);
    let r = win.frame_rect();
    assert_eq!((r.width, r.height), (before.width, before.height));
    assert!(
        (r.x..r.right()).contains(&600) && (r.y..r.bottom()).contains(&400),
        "under the pointer: {r:?}"
    );

    super_drag_out_of_fullscreen(&mut h, &mut c, t.id, (0.0, 400.0));
    h.button(LEFT, false);
    h.roundtrip(&mut c);
    let win = h.state.win(t.id).expect("window");
    assert_eq!(win.snapped, Some(r), "dropped on an edge");

    let half = win.frame_rect();
    h.state.close_overview();
    super_drag_out_of_fullscreen(&mut h, &mut c, t.id, (600.0, 400.0));
    h.tap_key(KEY_ESC);
    h.roundtrip(&mut c);
    let win = h.state.win(t.id).expect("window");
    assert_eq!((win.frame_rect(), win.snapped), (half, Some(r)), "Escape");
}

#[test]
fn super_shift_up_and_down_carry_a_window_between_stacked_outputs() {
    let mut h = crate::harness::Harness::new();
    let upper = h.add_output("TEST-1", 1280, 720, Some((0, 0)));
    let lower = h.add_output("TEST-2", 1440, 900, Some((71, 720)));
    h.dispatch();
    let mut c = h.connect();
    let w = h.map_toplevel(&mut c, "test.app", 300, 200).id;
    h.state.move_to(w, 200, 900);
    h.roundtrip(&mut c);
    h.state.focus_window(w);
    let on = |h: &crate::harness::Harness, o: &Output| {
        let r = h.state.win(w).expect("window").frame_rect();
        h.state.usable_area(Some(o)).contains(r.x, r.y)
    };
    super_shift_arrow(&mut h, &mut c, KEY_LEFT);
    assert!(on(&h, &lower), "nothing beside it");
    super_shift_arrow(&mut h, &mut c, KEY_UP);
    assert!(on(&h, &upper));
    super_shift_arrow(&mut h, &mut c, KEY_DOWN);
    assert!(on(&h, &lower));
}

#[test]
fn a_window_with_a_large_minimum_fits_the_smaller_screen_it_is_carried_to_and_comes_back() {
    for (min, at, snapped) in
        [(375, (24, 24), false), (600, (900, 500), false), (600, (900, 500), true)]
    {
        let mut h = crate::harness::Harness::new();
        h.add_output("TEST-1", 1920, 1080, Some((0, 0)));
        let small = h.add_output("TEST-2", 720, 450, Some((1920, 0)));
        h.dispatch();
        let (mut c, t) = h.client("test.app", 720, 400);
        let top = c.side.shells[t.shell].toplevel.clone();
        top.set_min_size(min, 100);
        h.draw_self(&mut c, t, 0xff_ff_ff_ff);
        h.state.move_to(t.id, at.0, at.1);
        h.roundtrip(&mut c);
        h.state.focus_window(t.id);
        let frame = |h: &Harness| h.state.win(t.id).expect("window").frame_rect();
        let before = frame(&h);
        if snapped {
            super_arrow(&mut h, &mut c, KEY_LEFT);
        }
        super_shift_arrow(&mut h, &mut c, KEY_RIGHT);
        if snapped {
            super_arrow(&mut h, &mut c, KEY_DOWN);
        }
        let (there, work) = (frame(&h), h.state.usable_area(Some(&small)));
        assert_eq!(there.intersect(&work), there, "at least {min} wide, snapped: {snapped}");
        super_shift_arrow(&mut h, &mut c, KEY_RIGHT);
        assert_eq!(frame(&h), before, "at least {min} wide, snapped: {snapped}");
    }
}

#[test]
fn super_shift_right_onto_a_smaller_screen_asks_a_fixed_size_window_to_fit_it() {
    let mut h = crate::harness::Harness::new();
    h.add_output("TEST-1", 1920, 1080, Some((0, 0)));
    let small = h.add_output("TEST-2", 720, 450, Some((1920, 0)));
    h.dispatch();
    let (mut c, t) = h.client("test.app", 795, 621);
    let top = c.side.shells[t.shell].toplevel.clone();
    top.set_min_size(795, 621);
    top.set_max_size(795, 621);
    h.draw_self(&mut c, t, 0xff_ff_ff_ff);
    h.state.move_to(t.id, 100, 100);
    h.roundtrip(&mut c);
    h.state.focus_window(t.id);
    super_shift_arrow(&mut h, &mut c, KEY_RIGHT);
    let shell = &c.side.shells[t.shell];
    let win = h.state.win(t.id).expect("window");
    let most = crate::window::area_client(
        &h.state.config.theme.metrics,
        h.state.usable_area(Some(&small)),
        win.chrome(),
    );
    assert_eq!(shell.bounds, most, "TEST-2's bounds");
    let asked = shell.asked();
    assert!(asked.0 <= most.0 && asked.1 <= most.1, "{asked:?} inside {most:?}");
    assert!(win.frame_rect().x >= 1920, "on TEST-2");
}

/// TEST-2 is smaller and right of TEST-1; Super+Shift+Right carries a window from `at` to it.
fn carried_right(
    at: (i32, i32),
) -> (crate::harness::Harness, crate::harness::TestClient, WindowId, Output) {
    let mut h = crate::harness::Harness::new();
    let first = h.add_output("TEST-1", 1920, 1080, Some((0, 0)));
    h.add_output("TEST-2", 1440, 900, Some((1920, 0)));
    h.dispatch();
    let mut c = h.connect();
    let w = h.map_toplevel(&mut c, "test.app", 576, 336).id;
    h.state.move_to(w, at.0, at.1);
    h.roundtrip(&mut c);
    h.state.focus_window(w);
    super_shift_arrow(&mut h, &mut c, KEY_RIGHT);
    (h, c, w, first)
}

#[test]
fn a_split_dragged_between_frames_sizes_both_windows_once() {
    let mut h = crate::harness::Harness::new();
    let o = crate::input::tests::captured_screen(&mut h);
    let mut c = h.connect();
    let [a, b] = ["a.app", "b.app"].map(|id| h.map_toplevel(&mut c, id, 300, 200));
    for (t, key) in [(a, KEY_LEFT), (b, KEY_RIGHT)] {
        h.state.focus_window(t.id);
        super_arrow(&mut h, &mut c, key);
        h.state.close_overview();
    }
    assert!(h.state.wm.snap.shares_group(a.id, b.id));
    let split = h.state.win(a.id).expect("a").frame_rect().right();
    h.pointer_to(f64::from(split - 1), 300.0);
    h.state.begin_resize(a.id, Edges::RIGHT);
    h.roundtrip(&mut c);
    let was = [a, b].map(|t| c.side.shells[t.shell].asked());
    for t in [a, b] {
        c.side.shells[t.shell].asks.clear();
    }
    for i in 0..30 {
        h.pointer_to(f64::from(split + i), 300.0);
    }
    crate::virtualout::tick_now(&mut h.state, &o);
    h.roundtrip(&mut c);
    // Leaving its zone untiles a window, in a configure of its own.
    c.side.shells[a.shell].asks.dedup();
    c.side.shells[b.shell].asks.dedup();
    assert_eq!(c.side.shells[a.shell].asks, [(was[0].0 + 30, was[0].1)], "the dragged one");
    assert_eq!(c.side.shells[b.shell].asks, [(was[1].0 - 30, was[1].1)], "its neighbour");
}

#[test]
fn a_carry_back_after_an_edge_resize_keeps_the_new_size() {
    let (mut h, mut c, w, first) = carried_right((32, 32));
    let there = h.state.win(w).expect("window").frame_rect();
    let (x, y) = (f64::from(there.right() - 1), f64::from(there.y + 100));
    h.pointer_to(x, y);
    h.state.begin_resize(w, Edges::RIGHT);
    h.pointer_to(x + 90.0, y);
    h.roundtrip(&mut c);
    h.state.end_interaction();
    h.roundtrip(&mut c);
    let sized = h.state.win(w).expect("window").frame_rect();
    assert_eq!((sized.x, sized.width), (there.x, there.width + 90));
    let from = h.state.usable_area(h.state.output_at(f64::from(sized.x), 0.0).as_ref());
    super_shift_arrow(&mut h, &mut c, KEY_LEFT);
    let to = h.state.usable_area(Some(&first));
    assert_eq!(
        h.state.win(w).expect("window").frame_rect(),
        crate::snap::carried_frame(sized, from, to),
        "from the resized frame"
    );
}

#[test]
fn a_carry_back_after_the_first_output_changed_scale_stays_on_it() {
    let (mut h, mut c, w, first) = carried_right((1200, 600));
    h.rescale(&first, 2.0);
    h.roundtrip(&mut c);
    super_shift_arrow(&mut h, &mut c, KEY_LEFT);
    let r = h.state.win(w).expect("window").frame_rect();
    let work = h.state.usable_area(Some(&first));
    assert!(
        r.x >= work.x && r.y >= work.y && r.right() <= work.right() && r.bottom() <= work.bottom(),
        "inside TEST-1's work area {work:?}: {r:?}"
    );
}

#[test]
fn a_window_rolled_up_when_carried_and_down_since_comes_back_at_its_full_height() {
    // The second is wider than TEST-2.
    for width in [576, 1500] {
        let mut h = crate::harness::Harness::new();
        let first = h.add_output("TEST-1", 1920, 1080, Some((0, 0)));
        let second = h.add_output("TEST-2", 1440, 900, Some((1920, 0)));
        h.dispatch();
        let mut c = h.connect();
        let w = h.map_toplevel(&mut c, "test.app", width, 336).id;
        h.state.move_to(w, 32, 32);
        h.roundtrip(&mut c);
        h.state.focus_window(w);
        h.state.set_shaded(w, true);
        super_shift_arrow(&mut h, &mut c, KEY_RIGHT);
        h.state.set_shaded(w, false);
        h.roundtrip(&mut c);
        let there = h.state.win(w).expect("window").frame_rect();
        assert!(there.height > 300, "rolled down: {there:?}");
        super_shift_arrow(&mut h, &mut c, KEY_LEFT);
        let (from, to) = (h.state.usable_area(Some(&second)), h.state.usable_area(Some(&first)));
        assert_eq!(
            h.state.win(w).expect("window").frame_rect(),
            crate::snap::carried_frame(there, from, to),
            "from the rolled-down frame"
        );
    }
}

#[test]
fn a_snapped_window_dragged_along_the_top_band_into_a_corner_takes_its_quarter() {
    let mut h = crate::harness::Harness::with_toml("[effects]\nreduce_motion = true\n");
    let out = h.output("TEST-1", 1024, 768);
    let (mut c, t) = h.client("test.app", 300, 200);
    h.state.focus_window(t.id);
    super_arrow(&mut h, &mut c, KEY_LEFT);
    assert!(h.state.wm.snap.group_of(t.id).is_some());
    caption_drag(&mut h, &mut c, t.id, &[(200.0, 10.0), (100.0, 5.0), (0.0, 0.0)]);
    let work = h.state.usable_area(Some(&out));
    let quarter = crate::snap::quarters().zones(work)[0];
    let win = h.state.win(t.id).expect("window");
    assert_eq!(win.frame_rect(), quarter);
    assert!(win.snapped.is_some());
}

/// Returns its frame from before the snap.
fn snapped_wide(
    h: &mut crate::harness::Harness,
    c: &mut crate::harness::TestClient,
    key: u32,
) -> (WindowId, Rect) {
    let t = h.map_toplevel(c, "test.app", 900, 400);
    let before = h.state.win(t.id).expect("window").frame_rect();
    h.state.focus_window(t.id);
    super_arrow(h, c, key);
    assert!(h.state.win(t.id).expect("window").snapped.is_some());
    (t.id, before)
}

/// The client does not answer.
fn draw_out(h: &mut crate::harness::Harness, w: WindowId, x: f64, to: (f64, f64)) -> Rect {
    let r = h.state.win(w).expect("window").frame_rect();
    h.pointer_to(x, f64::from(r.y + 10));
    h.button(crate::harness::LEFT, true);
    h.pointer_to(to.0, to.1);
    h.state.settle_moves();
    h.state.win(w).expect("window").frame_rect()
}

#[test]
fn a_window_drawn_out_of_its_snap_lands_inside_the_screen_at_its_size_from_before() {
    for (press, x) in [(768.0, 780.0), (950.0, 960.0)] {
        let mut h = crate::harness::Harness::new();
        let out = h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let (w, before) = snapped_wide(&mut h, &mut c, KEY_RIGHT);
        // The restored frame would reach past the screen's right edge.
        let r = draw_out(&mut h, w, press, (x, 60.0));
        let work = h.state.usable_area(Some(&out));
        assert_eq!(
            r.x,
            work.right() - before.width,
            "pressed at {press}: its right edge at the screen's, before the client takes the size"
        );
        assert!(
            (r.x..r.x + before.width).contains(&(x as i32)),
            "pressed at {press}: the pointer over its title bar: {r:?}"
        );
    }
}

#[test]
fn a_window_drawn_out_toward_another_output_is_not_held_on_its_own() {
    let mut h = crate::harness::Harness::new();
    h.add_output("TEST-1", 1024, 768, Some((0, 0)));
    h.add_output("TEST-2", 1024, 768, Some((1024, 0)));
    h.dispatch();
    let mut c = h.connect();
    let (w, before) = snapped_wide(&mut h, &mut c, KEY_RIGHT);
    let zone = h.state.win(w).expect("window").frame_rect();
    assert!(zone.right() <= 1024, "snapped on TEST-1: {zone:?}");
    let r = draw_out(&mut h, w, 768.0, (780.0, 60.0));
    assert_eq!(r.x, 780 - before.width / 2, "held where the press's share puts it");
    assert!(r.x + before.width > 1024, "reaching onto TEST-2");
}

#[test]
fn a_window_drawn_out_of_its_snap_and_parked_off_screen_stays_there() {
    let mut h = crate::harness::Harness::with_toml("[effects]\nreduce_motion = true\n");
    let out = h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let (w, _) = snapped_wide(&mut h, &mut c, KEY_LEFT);
    let r = draw_out(&mut h, w, 256.0, (200.0, 300.0));
    let work = h.state.usable_area(Some(&out));
    assert_eq!(r.x, work.x, "drawn out inside the screen");
    h.roundtrip(&mut c);
    h.pointer_to(100.0, 300.0);
    h.roundtrip(&mut c);
    h.state.settle_moves();
    h.button(crate::harness::LEFT, false);
    h.roundtrip(&mut c);
    let win = h.state.win(w).expect("window");
    assert!(win.snapped.is_none() && !win.maximized);
    assert_eq!(win.frame_rect().x, work.x - 100, "where the drag left it");
}

/// V-2, right of V-1, goes to 200% mid-drag; `drop` picks a point in its new box. Whether the drop
/// snapped the window.
fn scaled_mid_drag(look: &str, drop: impl Fn(Rect) -> (f64, f64)) -> bool {
    let text = format!("[appearance]\ninterface = \"{look}\"\n[effects]\nreduce_motion = true\n");
    let cfg = |extra: &str| crate::config::Config::parse(&format!("{text}{extra}")).unwrap();
    let mut h = crate::harness::Harness::with_config(cfg(""));
    h.head("V-1", 1920, 1080);
    h.head("V-2", 1920, 1080);
    let (mut c, t) = h.client("test.app", 400, 300);
    h.state.move_to(t.id, 2300, 400);
    h.roundtrip(&mut c);
    let w = h.state.win(t.id).expect("window");
    let cap = w.geom.caption;
    let (x, y) = (w.x + cap.x + cap.width / 3, w.y + cap.y + cap.height / 2);
    h.pointer_to(f64::from(x), f64::from(y));
    h.button(crate::harness::LEFT, true);
    for k in 1..=4 {
        h.pointer_to(f64::from(x - 10 * k), f64::from(y + 10 * k));
        h.roundtrip(&mut c);
        h.state.settle_moves();
    }
    let scaled = cfg("[[outputs]]\nname = \"V-2\"\nscale = 2\n");
    crate::configwatch::reload(&mut h.state, scaled);
    h.until("the scale warm ends", |s| s.scale_warm.is_none());
    h.roundtrip(&mut c);
    let v2 = (h.state.scene.outputs().iter()).find(|o| o.name() == "V-2").cloned().expect("V-2");
    let (dx, dy) = drop(h.state.layout_box(Some(&v2)));
    for (px, py) in [(dx, dy + 200.0), (dx, dy + 40.0), (dx, dy)] {
        h.pointer_to(px, py);
        h.roundtrip(&mut c);
        h.state.settle_moves();
    }
    h.button(crate::harness::LEFT, false);
    h.roundtrip(&mut c);
    h.state.win(t.id).expect("window").snapped.is_some()
}

#[test]
fn a_drag_whose_output_scales_mid_drag_snaps_on_its_side_edge() {
    for look in ["classic", "glass"] {
        let side = |b: Rect| (f64::from(b.right() - 1), f64::from(b.y + b.height / 2));
        assert!(scaled_mid_drag(look, side), "{look}");
    }
}

#[test]
fn snap_assist_offers_only_the_quarters_no_snapped_window_lies_on() {
    let (mut h, mut c) =
        crate::harness::Harness::with_toml("[effects]\nreduce_motion = true\n").screen_and_client();
    let a = h.map_toplevel(&mut c, "test.a", 300, 200).id;
    super_arrow(&mut h, &mut c, KEY_LEFT);
    let b = h.map_toplevel(&mut c, "test.b", 300, 200).id;
    super_arrow(&mut h, &mut c, KEY_RIGHT);
    let d = h.map_toplevel(&mut c, "test.d", 300, 200).id;
    h.state.move_to(d, 300, 300);
    let e = h.map_toplevel(&mut c, "test.e", 300, 200).id;
    h.state.move_to(e, 600, 600);
    assert!(!h.state.snap_assist_open(), "the halves leave no zone free");

    caption_drag(&mut h, &mut c, a, &[(300.0, 300.0), (2.0, 2.0)]);
    assert_eq!(
        h.state.win(a).expect("window").frame_rect().width,
        512,
        "a takes the top-left quarter"
    );
    assert_eq!(
        h.state.assist_zones(),
        Some(vec![1]),
        "only the bottom-left quarter, b still fills the right half"
    );
    h.state.close_overview();

    h.state.focus_window(d);
    caption_drag(&mut h, &mut c, d, &[(300.0, 300.0), (2.0, 766.0)]);
    assert_eq!(
        h.state.wm.snap.group_of(d),
        h.state.wm.snap.group_of(a),
        "d fills the bottom-left quarter beside a"
    );
    assert_eq!(h.state.assist_zones(), None, "two quarters and a half: no snap assist");

    caption_drag(&mut h, &mut c, b, &[(700.0, 300.0), (1022.0, 2.0)]);
    assert_eq!(
        h.state.assist_zones(),
        Some(vec![3]),
        "b leaves the right half for the top-right quarter: the bottom-right one is free"
    );
}

#[test]
fn a_caption_drag_under_snap_assist_closes_it_and_moves_the_window() {
    let (mut h, mut c) =
        crate::harness::Harness::with_toml("[effects]\nreduce_motion = true\n").screen_and_client();
    let b = h.map_toplevel(&mut c, "test.b", 300, 200).id;
    h.state.move_to(b, 100, 100);
    let a = h.map_toplevel(&mut c, "test.a", 300, 200).id;
    h.state.move_to(a, 400, 300);
    for (end, snapped) in [((1022.0, 2.0), 512), ((1022.0, 400.0), 512)] {
        caption_drag(&mut h, &mut c, a, &[(700.0, 300.0), end]);
        let r = h.state.win(a).expect("window").frame_rect();
        assert_eq!(r.width, snapped, "a snaps to the right at {end:?}");
        assert!(h.state.snap_assist_open(), "snap assist offers b");
        caption_drag(&mut h, &mut c, a, &[(600.0, 400.0), (500.0, 400.0)]);
        assert!(!h.state.snap_assist_open(), "the press closes snap assist");
        let w = h.state.win(a).expect("window");
        assert!(w.snapped.is_none(), "the drag takes a out of its zone");
        assert_ne!(w.frame_rect(), r, "and moves it");
    }
}

#[test]
fn a_press_in_a_window_under_snap_assist_closes_it_and_reaches_the_program() {
    let (mut h, mut c) =
        crate::harness::Harness::with_toml("[effects]\nreduce_motion = true\n").screen_and_client();
    let b = h.map_toplevel(&mut c, "test.b", 300, 200).id;
    h.state.move_to(b, 100, 100);
    let t = h.map_toplevel(&mut c, "test.a", 300, 200);
    let a = t.id;
    h.state.move_to(a, 400, 300);
    caption_drag(&mut h, &mut c, a, &[(700.0, 300.0), (1022.0, 400.0)]);
    let r = h.state.win(a).expect("window").frame_rect();
    assert!(h.state.snap_assist_open(), "snap assist offers b");
    c.side.buttons.clear();
    h.pointer_to(f64::from(r.x + r.width / 2), f64::from(r.y + r.height / 2));
    h.button(crate::harness::LEFT, true);
    h.roundtrip(&mut c);
    assert!(!h.state.snap_assist_open());
    assert_eq!(c.side.buttons, [(crate::harness::LEFT, true)], "a hears the press");
    let seat = c.seat().clone();
    c.side.shells[t.shell].toplevel._move(&seat, c.side.button_serial);
    h.roundtrip(&mut c);
    for (x, y) in [(600.0, 400.0), (500.0, 400.0)] {
        h.pointer_to(x, y);
        h.roundtrip(&mut c);
        h.state.settle_moves();
    }
    h.button(crate::harness::LEFT, false);
    h.roundtrip(&mut c);
    let w = h.state.win(a).expect("window");
    assert!(w.snapped.is_none(), "the program's own move takes a out of its zone");
    assert_ne!(w.frame_rect(), r, "and moves it");
}

#[test]
fn a_click_on_a_task_button_under_snap_assist_closes_it_and_brings_the_window_up() {
    let (mut h, mut c) =
        crate::harness::Harness::with_toml("[effects]\nreduce_motion = true\n").screen_and_client();
    let [b, a] = ["test.b", "test.a"].map(|id| h.map_toplevel(&mut c, id, 300, 200).id);
    super_arrow(&mut h, &mut c, KEY_LEFT);
    assert!(h.state.snap_assist_open(), "snap assist offers b");
    assert_eq!(h.state.focused, Some(a));
    let bar = &h.state.bars[0];
    let i = bar.slots.iter().position(|s| s.windows.contains(&b)).expect("b's button");
    let (x, y) = h.bar_centre(0, bar.layout.tasks[i]);
    h.click(x, y);
    h.roundtrip(&mut c);
    assert!(!h.state.snap_assist_open());
    assert_eq!(h.state.focused, Some(b));
}

#[test]
fn over_quarters_a_corner_drop_made_super_right_takes_a_floating_window_to_the_right_half() {
    let mut h = crate::harness::Harness::with_toml("[effects]\nreduce_motion = true\n");
    let out = h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let [a, b, t] = ["a.app", "b.app", "c.app"].map(|id| h.map_toplevel(&mut c, id, 300, 200).id);
    let work = h.state.usable_area(Some(&out));
    let quad = crate::snap::quarters().zones(work);
    h.state.focus_window(a);
    super_arrow(&mut h, &mut c, KEY_LEFT);
    h.state.close_overview();
    h.state.focus_window(b);
    super_arrow(&mut h, &mut c, KEY_RIGHT);
    h.state.close_overview();
    let mid = work.x + work.width / 2;
    let split = mid + 100;
    h.state.wm.snap.move_splits(a, work, &[(true, mid, split)]);
    h.state.focus_window(t);
    caption_drag(&mut h, &mut c, t, &[(700.0, 300.0), (1022.0, 2.0)]);
    assert_eq!(h.state.win(t).expect("window").frame_rect(), quad[2]);
    assert_eq!(h.state.free_zones(t, &quad), Vec::new(), "the halves fill every other quarter");
    h.state.close_overview();
    h.state.apply_layout(&out, crate::snap::quarters(), true, b, 3);
    h.state.close_overview();
    assert_eq!(h.state.free_zones(b, &quad), Vec::new(), "the left half fills both left quarters");
    caption_drag(&mut h, &mut c, t, &[(700.0, 300.0), (500.0, 400.0)]);
    assert!(h.state.wm.snap.group_of(t).is_none(), "c floats");
    h.state.focus_window(t);
    super_arrow(&mut h, &mut c, KEY_RIGHT);
    let half = Rect::new(split, work.y, work.x + work.width - split, work.height);
    assert_eq!(h.state.win(t).expect("window").frame_rect(), half);
    assert_eq!(h.state.wm.snap.group_of(t), h.state.wm.snap.group_of(a));
    assert!(h.state.overview.view.is_none(), "no free zone to offer");
}

#[test]
fn beside_two_quarters_super_left_takes_a_floating_window_to_a_quarter() {
    let text = "[effects]\nreduce_motion = true\n";
    for order in [["drop", "pick"], ["pick", "drop"]] {
        let mut h = crate::harness::Harness::with_toml(text);
        let out = h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let [a, b, t] =
            ["a.app", "b.app", "c.app"].map(|id| h.map_toplevel(&mut c, id, 300, 200).id);
        let work = h.state.usable_area(Some(&out));
        let quad = crate::snap::quarters().zones(work);
        for step in order {
            if step == "drop" {
                h.state.focus_window(a);
                caption_drag(&mut h, &mut c, a, &[(700.0, 300.0), (1022.0, 766.0)]);
            } else {
                pick(&mut h.state, b, &out, &PickCell::Layout(crate::snap::quarters()), 2);
            }
            h.state.close_overview();
        }
        assert_eq!(h.state.win(a).expect("window").frame_rect(), quad[3], "{order:?}");
        h.state.move_to(t, 300, 60);
        h.state.focus_window(t);
        super_arrow(&mut h, &mut c, KEY_LEFT);
        let at = h.state.win(t).expect("window").frame_rect();
        assert_eq!(at, quad[0], "the top left quarter, {order:?}");
    }
}

#[test]
fn a_grouped_frame_switch_fills_the_zone_its_group_resize_left() {
    let mut h = crate::harness::Harness::with_toml("[effects]\nreduce_motion = true\n");
    let out = h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let [a, b] = ["a.app", "b.app"].map(|id| h.map_toplevel(&mut c, id, 300, 200));
    let work = h.state.usable_area(Some(&out));
    h.state.focus_window(a.id);
    super_arrow(&mut h, &mut c, KEY_LEFT);
    h.state.close_overview();
    h.state.focus_window(b.id);
    super_arrow(&mut h, &mut c, KEY_RIGHT);
    h.state.close_overview();
    assert!(h.state.wm.snap.group_of(a.id).is_some());
    assert!(h.state.wm.snap.shares_group(a.id, b.id));
    let mid = work.x + work.width / 2;
    let split = mid + 100;
    h.state.wm.snap.move_splits(a.id, work, &[(true, mid, split)]);
    let left = Rect::new(work.x, work.y, split - work.x, work.height);
    for csd in [true, false] {
        h.state.set_csd(a.id, csd);
        h.roundtrip(&mut c);
        let asked = c.side.shells[a.shell].asked();
        h.resize_self(&mut c, a, asked.0, asked.1);
        h.roundtrip(&mut c);
        assert_eq!(
            h.state.win(a.id).expect("window").frame_rect(),
            left,
            "the left zone up to the moved split, csd {csd}"
        );
    }
}

/// Drags the left edge `inward` px right after the snap. Returns the frame before full screen.
fn snapped_right_then_sized(
    h: &mut crate::harness::Harness,
    c: &mut crate::harness::TestClient,
    inward: i32,
) -> (crate::harness::Toplevel, Rect) {
    h.output("TEST-1", 1024, 768);
    let t = h.map_toplevel(c, "test.app", 300, 200);
    super_arrow(h, c, KEY_RIGHT);
    let zone = h.state.win(t.id).expect("window").frame_rect();
    assert!(h.state.win(t.id).expect("window").snapped.is_some(), "snapped");
    if inward != 0 {
        let (x, y) = (f64::from(zone.x), f64::from(zone.y + 100));
        h.pointer_to(x, y);
        h.state.begin_resize(t.id, Edges::LEFT);
        h.pointer_to(x + f64::from(inward), y);
        h.roundtrip(c);
        h.state.end_interaction();
        h.roundtrip(c);
    }
    (t, h.state.win(t.id).expect("window").frame_rect())
}

/// As a page's player does.
fn fullscreen_round_trip(
    h: &mut crate::harness::Harness,
    c: &mut crate::harness::TestClient,
    t: crate::harness::Toplevel,
) -> Rect {
    c.side.shells[t.shell].toplevel.set_fullscreen(None);
    h.roundtrip(c);
    assert!(h.state.win(t.id).expect("window").fullscreen, "full screen");
    c.side.shells[t.shell].toplevel.unset_fullscreen();
    h.roundtrip(c);
    let win = h.state.win(t.id).expect("window");
    assert!(!win.fullscreen, "out of full screen");
    win.frame_rect()
}

#[test]
fn a_snapped_window_leaves_full_screen_at_its_frame_from_before() {
    for inward in [0, 60] {
        let mut h = crate::harness::Harness::new();
        let mut c = h.connect();
        let (t, before) = snapped_right_then_sized(&mut h, &mut c, inward);
        let work = h.state.usable_area_for_window(t.id);
        assert_eq!((before.right(), before.width), (work.right(), work.width / 2 - inward));
        assert_eq!(
            fullscreen_round_trip(&mut h, &mut c, t),
            before,
            "its left edge sized {inward} px inward"
        );
    }
}

#[test]
fn super_down_puts_a_window_from_the_right_edge_back_where_it_was_before_its_snap() {
    let (mut h, mut c, t) = crate::harness::Harness::new().screen_and_window("test.app", 230, 200);
    h.state.move_to(t.id, 780, 100);
    h.roundtrip(&mut c);
    let before = h.state.win(t.id).expect("window").frame_rect();
    super_arrow(&mut h, &mut c, KEY_LEFT);
    assert!(h.state.win(t.id).expect("window").snapped.is_some());
    super_arrow(&mut h, &mut c, KEY_DOWN);
    assert_eq!(h.state.win(t.id).expect("window").frame_rect(), before);
}

/// TEST-2 is smaller than the window, which starts on TEST-1.
fn on_the_larger() -> (Harness, crate::harness::TestClient, crate::harness::Toplevel, Rect) {
    let mut h = Harness::with_toml("[effects]\nreduce_motion = true\n");
    h.add_output("TEST-1", 1920, 1080, Some((0, 0)));
    h.add_output("TEST-2", 960, 600, Some((1920, 0)));
    h.dispatch();
    let (mut c, t) = h.client("test.app", 1200, 700);
    h.state.move_to(t.id, 500, 101);
    h.roundtrip(&mut c);
    h.state.focus_window(t.id);
    let before = h.state.win(t.id).expect("window").frame_rect();
    (h, c, t, before)
}

fn replug_the_larger(h: &mut Harness, c: &mut crate::harness::TestClient) {
    let larger = h.state.scene.outputs()[0].clone();
    assert_eq!(larger.name(), "TEST-1");
    h.unplug(&larger);
    h.roundtrip(c);
    h.add_output("TEST-1", 1920, 1080, Some((0, 0)));
    h.dispatch();
    h.state.refit_maximized();
    h.roundtrip(c);
}

fn double_click_caption(h: &mut Harness, c: &mut crate::harness::TestClient, w: WindowId) {
    let r = h.state.win(w).expect("window").frame_rect();
    for _ in 0..2 {
        h.click(f64::from(r.x + r.width / 2), f64::from(r.y + 10));
    }
    h.roundtrip(c);
}

#[test]
fn a_snapped_window_comes_out_at_its_place_from_before_whatever_came_between() {
    type Steps = fn(&mut Harness, &mut crate::harness::TestClient, crate::harness::Toplevel);
    let rows: [(&str, Steps); 20] = [
        ("snapped", |h, c, _| super_arrow(h, c, KEY_LEFT)),
        ("snapped left, then right", |h, c, _| {
            super_arrow(h, c, KEY_LEFT);
            super_arrow(h, c, KEY_RIGHT);
        }),
        ("dropped into a corner", |h, c, t| {
            caption_drag(h, c, t.id, &[(700.0, 600.0), (0.0, 1079.0)]);
        }),
        ("its inner edge moved", |h, c, t| {
            super_arrow(h, c, KEY_LEFT);
            h.pointer_to(959.0, 300.0);
            h.state.begin_resize(t.id, Edges::RIGHT);
            h.pointer_to(1100.0, 300.0);
            h.roundtrip(c);
            h.state.end_interaction();
            h.roundtrip(c);
        }),
        ("one of a pair whose divider moved", |h, c, t| {
            super_arrow(h, c, KEY_LEFT);
            h.state.close_overview();
            let other = h.map_toplevel(c, "other.app", 300, 200);
            h.state.focus_window(other.id);
            super_arrow(h, c, KEY_RIGHT);
            h.pointer_to(960.0, 300.0);
            h.state.begin_resize(other.id, Edges::LEFT);
            h.pointer_to(1100.0, 300.0);
            h.roundtrip(c);
            h.state.end_interaction();
            h.roundtrip(c);
            h.state.focus_window(t.id);
            assert_eq!(h.state.win(t.id).expect("window").frame_rect().width, 1100);
        }),
        ("minimized and back", |h, c, t| {
            super_arrow(h, c, KEY_LEFT);
            h.state.set_minimized(t.id, true);
            h.state.set_minimized(t.id, false);
            h.roundtrip(c);
        }),
        ("maximized", |h, c, t| {
            super_arrow(h, c, KEY_LEFT);
            double_click_caption(h, c, t.id);
            assert!(h.state.win(t.id).expect("window").maximized);
        }),
        ("maximized and restored", |h, c, t| {
            super_arrow(h, c, KEY_LEFT);
            double_click_caption(h, c, t.id);
            double_click_caption(h, c, t.id);
            assert!(!h.state.win(t.id).expect("window").maximized);
        }),
        ("full screen and back", |h, c, t| {
            super_arrow(h, c, KEY_LEFT);
            fullscreen_round_trip(h, c, t);
        }),
        ("maximized, full screen and back", |h, c, t| {
            super_arrow(h, c, KEY_LEFT);
            super_arrow(h, c, KEY_UP);
            fullscreen_round_trip(h, c, t);
        }),
        ("to the smaller screen and back", |h, c, _| {
            super_arrow(h, c, KEY_LEFT);
            super_shift_arrow(h, c, KEY_RIGHT);
            super_shift_arrow(h, c, KEY_LEFT);
        }),
        ("to the smaller screen at 150 % and back", |h, c, _| {
            let small = h.state.scene.outputs()[1].clone();
            h.rescale(&small, 1.5);
            super_arrow(h, c, KEY_LEFT);
            super_shift_arrow(h, c, KEY_RIGHT);
            super_shift_arrow(h, c, KEY_LEFT);
        }),
        ("to the smaller screen, narrower there, and back", |h, c, t| {
            super_arrow(h, c, KEY_LEFT);
            super_shift_arrow(h, c, KEY_RIGHT);
            h.pointer_to(2399.0, 300.0);
            h.state.begin_resize(t.id, Edges::RIGHT);
            h.pointer_to(2300.0, 300.0);
            h.roundtrip(c);
            h.state.end_interaction();
            h.roundtrip(c);
            super_shift_arrow(h, c, KEY_LEFT);
        }),
        ("there and back, maximized and restored there", |h, c, t| {
            super_arrow(h, c, KEY_LEFT);
            super_shift_arrow(h, c, KEY_RIGHT);
            double_click_caption(h, c, t.id);
            double_click_caption(h, c, t.id);
            super_shift_arrow(h, c, KEY_LEFT);
        }),
        ("there maximized, back in full screen", |h, c, t| {
            super_arrow(h, c, KEY_LEFT);
            super_arrow(h, c, KEY_UP);
            super_shift_arrow(h, c, KEY_RIGHT);
            c.side.shells[t.shell].toplevel.set_fullscreen(None);
            h.roundtrip(c);
            super_shift_arrow(h, c, KEY_LEFT);
            c.side.shells[t.shell].toplevel.unset_fullscreen();
            h.roundtrip(c);
        }),
        ("its screen unplugged and back", |h, c, _| {
            super_arrow(h, c, KEY_LEFT);
            replug_the_larger(h, c);
        }),
        ("maximized, its screen unplugged and back", |h, c, _| {
            super_arrow(h, c, KEY_LEFT);
            super_arrow(h, c, KEY_UP);
            replug_the_larger(h, c);
        }),
        ("into a zone of the smaller screen and back", |h, c, t| {
            let small = h.state.scene.outputs()[1].clone();
            let half = halves().zones(h.state.usable_area(Some(&small)))[0];
            h.state.snap_to_zone(t.id, half);
            super_shift_arrow(h, c, KEY_LEFT);
        }),
        ("snapped on over the edge and back", |h, c, _| {
            super_arrow(h, c, KEY_RIGHT);
            super_arrow(h, c, KEY_RIGHT);
            super_arrow(h, c, KEY_LEFT);
        }),
        ("carried there, snapped there, carried back", |h, c, _| {
            super_shift_arrow(h, c, KEY_RIGHT);
            super_arrow(h, c, KEY_LEFT);
            super_shift_arrow(h, c, KEY_LEFT);
        }),
    ];
    let mut wrong = Vec::new();
    for (name, steps) in rows {
        for dragged in [false, true] {
            let (mut h, mut c, t, before) = on_the_larger();
            steps(&mut h, &mut c, t);
            h.state.close_overview();
            if dragged {
                caption_drag(&mut h, &mut c, t.id, &[(700.0, 500.0), (720.0, 520.0)]);
            } else {
                if h.state.win(t.id).expect("window").maximized {
                    super_arrow(&mut h, &mut c, KEY_DOWN);
                }
                super_arrow(&mut h, &mut c, KEY_DOWN);
            }
            let r = h.state.win(t.id).expect("window").frame_rect();
            let same = (r.width, r.height) == (before.width, before.height);
            if !same || (!dragged && r != before) {
                wrong.push((name, dragged, r));
            }
        }
    }
    assert_eq!(wrong, Vec::new(), "from {:?}", on_the_larger().3);
}
