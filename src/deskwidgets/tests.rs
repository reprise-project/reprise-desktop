use super::*;
use crate::harness::Harness;
use std::collections::BTreeMap;

const CELL: desktop::Cell = desktop::Cell::square(desktop::CELL);

#[test]
fn the_store_reads_back_what_it_wrote_and_starts_over_on_a_bad_file() {
    let mut s = Store {
        face: Face::Digital,
        seconds: true,
        meter: MeterStyle::Graph,
        ..Store::default()
    };
    s.homes.insert(Kind::Clock, "Reprise|Test|0".into());
    let cells = BTreeMap::from([
        ("Reprise|Test|0".to_string(), (9, 0)),
        ("DP-2".into(), (0, 3)),
    ]);
    s.cells.insert(Kind::Clock, cells);
    s.cells
        .insert(Kind::Meter, BTreeMap::from([("DP-2".to_string(), (2, 2))]));
    let text = s.render();
    assert!(text.contains("face = \"digital\""), "{text}");
    assert_eq!(Store::parse(&text), s);
    assert_eq!(Store::parse("clock = 3\n"), Store::default());
    assert_eq!(
        Store::parse("[clock]\nface = \"sundial\"\n").face,
        Face::Analog,
        "an unknown face reads as the default"
    );
}

#[test]
fn a_new_widget_takes_the_top_right_clear_of_icons_and_a_saved_one_keeps_its_cell() {
    // 10 columns, 8 rows.
    let area = Rect::new(0, 0, 750, 600);
    let icons = HashSet::from([(9, 0), (9, 1)]);
    let got = arrange(
        CELL,
        area,
        &[
            Placing {
                kind: Kind::Clock,
                size: (129, 129),
                saved: None,
            },
            Placing {
                kind: Kind::Meter,
                size: (210, 54),
                saved: None,
            },
            Placing {
                kind: Kind::Calendar,
                size: (178, 166),
                saved: Some((0, 0)),
            },
        ],
        &icons,
    );
    let spots: Vec<_> = got.iter().map(|(s, new)| (s.cell, s.span, *new)).collect();
    assert_eq!(
        spots,
        [
            ((7, 0), (2, 2), true),
            ((7, 2), (3, 1), true),
            ((0, 0), (3, 3), false),
        ]
    );
}

#[test]
fn a_saved_spot_another_widget_holds_moves_to_the_nearest_free_one() {
    let area = Rect::new(0, 0, 750, 600);
    let got = arrange(
        CELL,
        area,
        &[
            Placing {
                kind: Kind::Clock,
                size: (129, 129),
                saved: Some((4, 4)),
            },
            Placing {
                kind: Kind::Meter,
                size: (210, 54),
                saved: Some((4, 4)),
            },
        ],
        &HashSet::new(),
    );
    assert_eq!(got[0].0.cell, (4, 4));
    assert_eq!(got[1].0.cell, (4, 3), "just above the clock");
}

#[test]
fn a_dropped_widget_lands_on_the_cell_its_cells_corner_is_nearest() {
    // A 129 px panel spans two 75 px cells, centred 10 px in.
    assert_eq!(
        drop_corner(CELL, (2, 2), (129, 129), (160.0, 85.0)),
        (150 + 37, 75 + 37)
    );
    let at = |p: (i32, i32)| (p.0.div_euclid(75), p.1.div_euclid(75));
    assert_eq!(
        at(drop_corner(CELL, (2, 2), (129, 129), (160.0, 85.0))),
        (2, 1)
    );
    assert_eq!(
        at(drop_corner(CELL, (2, 2), (129, 129), (200.0, 85.0))),
        (3, 1)
    );
}

#[test]
fn the_widgets_menu_ticks_what_stands_and_a_widget_menu_ends_in_remove() {
    let (items, commands) = widgets_menu(&[Kind::Meter]);
    let ticks: Vec<bool> = (items.iter())
        .map(|i| matches!(i, MenuItem::Entry { checked: true, .. }))
        .collect();
    assert_eq!(ticks, [false, false, true]);
    assert_eq!(commands[0], Some(DesktopCommand::ToggleWidget(Kind::Clock)));
    let store = Store {
        face: Face::Digital,
        ..Store::default()
    };
    let (items, commands) = widget_menu(Kind::Clock, &store);
    assert!(
        matches!(&items[1], MenuItem::Entry { label, checked: true, radio: true, .. } if label == "Digital")
    );
    assert_eq!(
        commands.last(),
        Some(&Some(DesktopCommand::RemoveWidget(Kind::Clock)))
    );
    let (items, _) = widget_menu(Kind::Calendar, &store);
    assert_eq!(items.len(), 1, "the calendar has only Remove");
}

/// Widgets stand on the grid, the icons flow round them, a drag moves one, and a fresh session
/// reading the store puts them back.
#[test]
fn widgets_stand_clear_of_icons_move_by_drag_and_come_back_after_a_restart() {
    let own = crate::harness::scratch().join("widgets-restart.toml");
    store::OWN_PATH.set(Some(own));
    let mut h = Harness::new();
    let out = h.output("TEST-1", 1024, 768);
    h.state.setup_widgets();
    let desk = std::env::temp_dir().join(format!("reprise-desk-widgets-{}", std::process::id()));
    crate::desktopview::create(&mut h.state, desk, Default::default(), None);
    let names = ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j"];
    let view = h.state.desktop.as_mut().unwrap();
    for n in names {
        view.entries.push(desktop::DesktopEntry {
            name: n.into(),
            label: n.into(),
            icon: "text-x-generic".into(),
            target: desktop::Target::Open(n.into()),
            path: n.into(),
            shortcut: false,
            broken: false,
            kind: desktop::Kind::File,
            is_dir: false,
            allow_launching: false,
            picture: None,
            zip: None,
            facts: Default::default(),
        });
    }
    h.state.config.desktop_widgets = vec![Kind::Clock, Kind::Calendar, Kind::Meter];
    h.state.relayout_desktop();
    assert_eq!(h.state.widgets.shown.len(), 3);
    let grid = h.state.desktop_grid();
    let area = h.state.usable_area(Some(&out));
    let blocked = h.state.icon_blocked_on(&out);
    let view = h.state.desktop.as_ref().unwrap();
    for r in &view.cells {
        let c = desktop::cell_at(grid, area, r.x, r.y);
        assert!(!blocked.contains(&c), "an icon at {c:?} under a widget");
    }
    let spots: Vec<Spot> = h.state.widgets.shown.iter().map(|s| s.spot).collect();
    for (i, a) in spots.iter().enumerate() {
        for b in &spots[i + 1..] {
            assert!(!a.overlaps(*b), "{a:?} and {b:?} overlap");
        }
    }

    let clock = h.state.widget_panel(Kind::Clock).unwrap();
    let grab = (f64::from(clock.x + 20), f64::from(clock.y + 20));
    h.pointer_to(grab.0, grab.1);
    h.button(crate::harness::LEFT, true);
    h.pointer_to(grab.0 - 30.0, grab.1);
    h.pointer_to(f64::from(area.x + 20), f64::from(area.y + 20));
    h.button(crate::harness::LEFT, false);
    let moved = h
        .state
        .widgets
        .shown
        .iter()
        .find(|s| s.kind == Kind::Clock)
        .unwrap()
        .spot;
    assert_eq!(moved.cell, (0, 0), "the clock dropped at the top-left cell");
    let view = h.state.desktop.as_ref().unwrap();
    let first = desktop::cell_at(grid, area, view.cells[0].x, view.cells[0].y);
    assert!(
        !moved.cells().any(|c| c == first),
        "the first icon made way: {first:?}"
    );
    let before: Vec<(Kind, Spot)> = h
        .state
        .widgets
        .shown
        .iter()
        .map(|s| (s.kind, s.spot))
        .collect();
    crate::state::flush();

    let mut again = Harness::new();
    again.output("TEST-1", 1024, 768);
    again.state.setup_widgets();
    again.state.config.desktop_widgets = vec![Kind::Clock, Kind::Calendar, Kind::Meter];
    again.state.relayout_desktop();
    let after: Vec<(Kind, Spot)> = again
        .state
        .widgets
        .shown
        .iter()
        .map(|s| (s.kind, s.spot))
        .collect();
    assert_eq!(after, before, "every widget back where it stood");
    let _ = std::fs::remove_file(store::path());
}

#[test]
fn the_meter_samples_only_while_its_desktop_shows() {
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    h.state.config.desktop_widgets = vec![Kind::Meter];
    h.state.relayout_desktop();
    h.state.sample_meter();
    assert_eq!(
        h.state.widgets.meter.memory.len(),
        1,
        "a sample on a showing desktop"
    );
    h.state.widgets.cpu_before = None;
    crate::lockview::lock(&mut h.state);
    h.state.sample_meter();
    assert_eq!(h.state.widgets.meter.memory.len(), 1, "none while locked");
}

#[test]
fn a_covered_desktop_ticks_each_minute_and_a_relayout_keeps_the_timer() {
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    h.state.config.desktop_widgets = vec![Kind::Clock, Kind::Meter];
    h.state.relayout_desktop();
    let timer = h.state.widgets.timer;
    assert_eq!(
        timer.map(|t| t.1),
        Some(true),
        "the meter ticks each second"
    );
    h.state.relayout_desktop();
    assert_eq!(h.state.widgets.timer, timer, "a relayout keeps the timer");
    crate::lockview::lock(&mut h.state);
    assert_eq!(
        h.state.widgets.timer.map(|t| t.1),
        Some(false),
        "locked, it ticks each minute"
    );
    crate::lockview::unlock(&mut h.state);
    assert_eq!(
        h.state.widgets.timer.map(|t| t.1),
        Some(true),
        "unlocked, each second again"
    );
    h.state.config.desktop_widgets.clear();
    h.state.relayout_desktop();
    assert!(h.state.widgets.timer.is_none(), "no widget, no timer");
}

#[test]
fn a_desktop_made_after_the_widgets_stand_lies_under_them() {
    store::OWN_PATH.set(Some(crate::harness::scratch().join("widgets-under.toml")));
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    h.state.setup_widgets();
    h.state.config.desktop_widgets = vec![Kind::Clock];
    h.state.relayout_desktop();
    assert_eq!(h.state.widgets.shown.len(), 1);
    let desk = std::env::temp_dir().join(format!("reprise-desk-under-{}", std::process::id()));
    crate::desktopview::create(&mut h.state, desk, Default::default(), None);
    let kids = h.state.scene.children(h.state.layers.background);
    let at = |want: fn(&SceneOwner) -> bool| {
        (kids.iter()).position(|&n| h.state.scene.data(n).is_some_and(want))
    };
    let desktop = at(|o| matches!(o, SceneOwner::Desktop)).expect("the desktop's tree");
    let widget = at(|o| matches!(o, SceneOwner::DeskWidget(_))).expect("the clock's tree");
    assert!(
        desktop < widget,
        "the desktop's tree lies under the clock's"
    );
}

#[test]
fn a_font_landing_draws_the_widgets_again() {
    store::OWN_PATH.set(Some(crate::harness::scratch().join("widgets-fonts.toml")));
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    h.state.config.desktop_widgets = vec![Kind::Calendar];
    h.state.relayout_desktop();
    let buffer = h.state.widgets.shown[0].buffer;
    assert!(
        h.state.scene.buffer_has_pixels(buffer),
        "drawn at the start"
    );
    h.state.scene.buffer_clear(buffer);
    h.state.fonts_landed = h.state.fonts_landed.wrapping_add(1);
    crate::configwatch::fonts_landed(&mut h.state);
    assert!(
        h.state.scene.buffer_has_pixels(buffer),
        "drawn again after the landing"
    );
}

#[test]
fn a_widget_on_one_of_two_alike_monitors_stays_on_it_as_the_other_comes_and_goes() {
    store::OWN_PATH.set(Some(crate::harness::scratch().join("widgets-alike.toml")));
    let mut h = Harness::new();
    h.monitor("TEST-1", "1", 1024, 768);
    let a = h.monitor("TEST-2", "", 1024, 768);
    let b = h.monitor("TEST-3", "", 1024, 768);
    let id = h.state.monitor_id(&b).unwrap().0;
    assert_eq!(id, "Reprise|Test||TEST-3");
    let mut s = store::Store::default();
    s.homes.insert(Kind::Clock, id.clone());
    s.cells.insert(Kind::Clock, BTreeMap::from([(id, (1, 2))]));
    h.state.take_widgets(s);
    h.state.config.desktop_widgets = vec![Kind::Clock];
    let stands = |h: &mut Harness| {
        h.state.relayout_desktop();
        let w = &h.state.widgets.shown[0];
        (w.output.name(), w.spot)
    };
    let there = stands(&mut h);
    assert_eq!(there.0, "TEST-3");
    h.state.scene.remove_output(&a);
    h.state.output_removed(&a);
    h.dispatch();
    assert_eq!(
        stands(&mut h),
        there,
        "unplugging the other one leaves it in its cell"
    );
    h.monitor("TEST-2", "", 1024, 768);
    assert_eq!(stands(&mut h), there, "plugging it back too");
}

#[test]
fn a_widget_draws_again_only_when_its_outputs_target_changes() {
    use reprisekit::raster::{Lcd, Order, Subpixel};
    store::OWN_PATH.set(Some(crate::harness::scratch().join("widgets-target.toml")));
    let mut h = Harness::new();
    let out = h.output("TEST-1", 1024, 768);
    crate::output::set_panel_order(&out, Order::Rgb);
    h.state.config.desktop_widgets = vec![Kind::Calendar];
    h.state.relayout_desktop();
    let buffer = h.state.widgets.shown[0].buffer;
    let drawn_for = |h: &Harness| h.state.widgets.shown[0].drawn.as_ref().map(|d| d.1.lcd());
    assert_eq!(drawn_for(&h), Some(None), "drawn grey with subpixel off");
    h.state.scene.buffer_clear(buffer);
    h.state.widgets_cover_changed();
    assert!(
        !h.state.scene.buffer_has_pixels(buffer),
        "the same target keeps what was drawn"
    );
    h.state.config.subpixel = Subpixel::Auto;
    h.state.widgets_cover_changed();
    assert!(
        h.state.scene.buffer_has_pixels(buffer),
        "a new target draws again"
    );
    assert_eq!(drawn_for(&h), Some(Some(Lcd::Rgb)));
}
