use std::collections::BTreeMap;
use std::path::PathBuf;

use reprisekit::selection::Mods;
use smithay::output::{Output, Scale};

use super::*;
use crate::desktop::IconMove;
use crate::desktopview::DesktopCommand;
use crate::dragview::{DropOp, DropTarget};
use crate::harness::Harness;

const ONE: &str = "Reprise|Test|1";
const TWO: &str = "Reprise|Test|2";
/// The ids an icon placed on TEST-1 or TEST-2 is saved under (`State::saved_monitors`).
const SAVED_ONE: &str = "Reprise|Test|1|TEST-1";
const SAVED_TWO: &str = "Reprise|Test|2|TEST-2";

/// TEST-1, the primary, and TEST-2 to its right, both 1024x768, and a desktop of `files` (no
/// system icons) with the saved `cells` and `screens` an earlier session left.
fn two_screens(
    name: &str,
    files: &[&str],
    cells: BTreeMap<String, (i32, i32)>,
    screens: BTreeMap<String, MonitorId>,
) -> (Harness, PathBuf, Output, Output) {
    let persisted = crate::state::Persisted {
        desktop_cells: Some(cells),
        desktop_cells_from: Some(crate::state::positions_stamp(&BTreeMap::new())),
        desktop_screens: screens,
        ..Default::default()
    };
    desktop_of(name, files, persisted, (1024, 768))
}

/// TEST-1, the primary, of size `one`, and TEST-2 to its right, 1024x768.
fn desktop_of(
    name: &str,
    files: &[&str],
    persisted: crate::state::Persisted,
    one: (i32, i32),
) -> (Harness, PathBuf, Output, Output) {
    let mut h = Harness::new();
    let one = h.monitor("TEST-1", "1", one.0, one.1);
    let two = h.monitor("TEST-2", "2", 1024, 768);
    h.state.config.system_icons.clear();
    let desk = crate::harness::scratch().join(name);
    let _ = std::fs::remove_dir_all(&desk);
    std::fs::create_dir_all(&desk).unwrap();
    for f in files {
        std::fs::write(desk.join(f), "").unwrap();
    }
    crate::desktopview::create(&mut h.state, desk.clone(), persisted, None);
    h.state.rescan_desktop();
    settle(&mut h);
    (h, desk, one, two)
}

/// Lays the desktop out as if its areas had held long enough for new icons to pin their cells.
fn settle(h: &mut Harness) {
    if let Some(view) = h.state.desktop.as_mut() {
        view.area_changed = None;
    }
    h.state.relayout_desktop();
}

fn index(h: &Harness, name: &str) -> usize {
    let view = h.state.desktop.as_ref().unwrap();
    view.entries.iter().position(|e| e.name == name).unwrap()
}

fn rect(h: &Harness, name: &str) -> Rect {
    h.state.desktop.as_ref().unwrap().cells[index(h, name)]
}

/// The column and row `name` stands in on `out`, None when it stands elsewhere.
fn cell_on(h: &Harness, out: &Output, name: &str) -> Option<(i32, i32)> {
    let area = h.state.usable_area(Some(out));
    let r = rect(h, name);
    (area.contains(r.x, r.y)).then(|| desktop::cell_at(h.state.desktop_grid(), area, r.x, r.y))
}

fn saved(h: &Harness, name: &str) -> (Option<(i32, i32)>, Option<String>) {
    let view = h.state.desktop.as_ref().unwrap();
    let screen = view.screens.get(name).map(|s| s.0.clone());
    (view.positions.get(name).copied(), screen)
}

fn on_two(h: &Harness, two: &Output, cell: (i32, i32)) -> DeskCell {
    on_desk(h, two, cell)
}

fn on_desk(h: &Harness, out: &Output, cell: (i32, i32)) -> DeskCell {
    let area = h.state.usable_area(Some(out));
    let grid = h.state.desktop_grid();
    let r = desktop::cell_rect(grid, area, cell.0, cell.1);
    h.state
        .desk_cell_at(r.x + 1, r.y + 1)
        .expect("TEST-2's desk")
}

fn unplug(h: &mut Harness, o: &Output) {
    h.state.scene.remove_output(o);
    h.state.output_removed(o);
    h.dispatch();
    settle(h);
}

#[test]
fn an_icon_saved_on_another_output_stands_there_and_the_rest_flow_on_the_primary() {
    let cells = BTreeMap::from([("b.txt".to_string(), (2, 1))]);
    let screens = BTreeMap::from([("b.txt".to_string(), TWO.into())]);
    let (h, _, one, two) = two_screens("desks-saved", &["a.txt", "b.txt", "c.txt"], cells, screens);
    assert_eq!(cell_on(&h, &two, "b.txt"), Some((2, 1)));
    assert_eq!(cell_on(&h, &one, "a.txt"), Some((0, 0)));
    assert_eq!(
        cell_on(&h, &one, "c.txt"),
        Some((0, 1)),
        "the primary fills on its own"
    );
    let one_id = SAVED_ONE.to_string();
    assert_eq!(
        saved(&h, "a.txt"),
        (Some((0, 0)), Some(one_id)),
        "a pin keeps its output"
    );
}

#[test]
fn a_drop_on_the_second_output_lands_there_and_is_accepted() {
    let (mut h, _, _, two) =
        two_screens("desks-drop", &["a.txt"], BTreeMap::new(), BTreeMap::new());
    let sources = h.state.drag_sources(index(&h, "a.txt"));
    let b = h.state.usable_area(Some(&two));
    let at = smithay::utils::Point::from((f64::from(b.x + 200), 300.0));
    let target = h
        .state
        .drop_target_at(&sources, at)
        .expect("a drop on TEST-2 is taken");
    let want = DeskCell {
        screen: Some(SAVED_TWO.into()),
        cell: desktop::cell_at(h.state.desktop_grid(), b, b.x + 200, 300),
    };
    assert_eq!(target, DropTarget::Desktop(want.clone()));
    h.state.perform_all(&sources, &target, DropOp::Move);
    assert_eq!(cell_on(&h, &two, "a.txt"), Some(want.cell));
    assert_eq!(
        saved(&h, "a.txt"),
        (Some(want.cell), Some(SAVED_TWO.into()))
    );
}

#[test]
fn a_new_folder_made_from_the_menu_on_the_second_output_lands_under_the_menu() {
    let (mut h, desk, _, two) =
        two_screens("desks-new", &["a.txt"], BTreeMap::new(), BTreeMap::new());
    let at = on_two(&h, &two, (3, 2));
    let b = h.state.usable_area(Some(&two));
    let grid = h.state.desktop_grid();
    let r = desktop::cell_rect(grid, b, 3, 2);
    h.state.desktop_menu_at = Some((r.x + 1, r.y + 1));
    h.state.desktop_command(DesktopCommand::NewFolder, None);
    let made = |h: &Harness| {
        (h.state.desktop.as_ref().unwrap().entries.iter())
            .find(|e| e.is_dir && e.path.parent() == Some(desk.as_path()))
            .map(|e| e.name.clone())
    };
    h.until("the new folder is listed", |s| {
        (s.desktop.as_ref().unwrap().entries.iter()).any(|e| e.is_dir)
    });
    let name = made(&h).expect("the new folder");
    assert_eq!(cell_on(&h, &two, &name), Some(at.cell));
}

#[test]
fn an_icon_whose_output_is_unplugged_stands_on_the_primary_and_returns_with_it() {
    let (mut h, _, one, two) = two_screens(
        "desks-unplug",
        &["a.txt", "b.txt"],
        BTreeMap::new(),
        BTreeMap::new(),
    );
    let at = on_two(&h, &two, (3, 2));
    h.state.place_icon("b.txt", at.clone());
    assert_eq!(cell_on(&h, &two, "b.txt"), Some((3, 2)));
    unplug(&mut h, &two);
    assert_eq!(
        cell_on(&h, &one, "a.txt"),
        Some((0, 0)),
        "the primary's icon stays"
    );
    assert_eq!(
        cell_on(&h, &one, "b.txt"),
        Some((3, 2)),
        "its saved cell, free on the primary"
    );
    assert_eq!(
        saved(&h, "b.txt"),
        (Some((3, 2)), Some(SAVED_TWO.into())),
        "its own cell stays saved"
    );
    let two = h.monitor("TEST-2", "2", 1024, 768);
    settle(&mut h);
    assert_eq!(cell_on(&h, &two, "b.txt"), Some((3, 2)), "back in its cell");
}

#[test]
fn icons_of_a_swapped_primary_keep_their_saved_cells_and_return_with_it() {
    let cells = BTreeMap::from([
        ("a.txt".to_string(), (3, 2)),
        ("b.txt".to_string(), (5, 5)),
        ("c.txt".to_string(), (3, 2)),
    ]);
    let screens = BTreeMap::from([
        ("a.txt".to_string(), ONE.into()),
        ("b.txt".to_string(), ONE.into()),
        ("c.txt".to_string(), TWO.into()),
    ]);
    let (mut h, _, one, two) =
        two_screens("desks-swap", &["a.txt", "b.txt", "c.txt"], cells, screens);
    assert_eq!(h.state.monitor_id(&one), Some(ONE.into()));
    assert_eq!(cell_on(&h, &one, "a.txt"), Some((3, 2)));
    unplug(&mut h, &one);
    assert_eq!(
        cell_on(&h, &two, "c.txt"),
        Some((3, 2)),
        "TEST-2's own first"
    );
    assert_eq!(
        cell_on(&h, &two, "b.txt"),
        Some((5, 5)),
        "a free saved cell"
    );
    assert_eq!(
        cell_on(&h, &two, "a.txt"),
        Some((3, 3)),
        "the free cell nearest a taken one"
    );
    assert_eq!(
        saved(&h, "a.txt"),
        (Some((3, 2)), Some(ONE.into())),
        "a layout on TEST-2 pins nothing over"
    );
    let one = h.monitor("TEST-1", "1", 1024, 768);
    settle(&mut h);
    assert_eq!(cell_on(&h, &one, "a.txt"), Some((3, 2)), "back in its cell");
    assert_eq!(cell_on(&h, &one, "b.txt"), Some((5, 5)));
}

#[test]
fn an_icon_past_a_full_primary_flows_onto_the_next_output_unpinned_and_comes_back() {
    let names: Vec<String> = (0..64).map(|i| format!("f{i:02}.txt")).collect();
    let files: Vec<&str> = names.iter().map(String::as_str).collect();
    let (mut h, desk, one, two) = desktop_of(
        "desks-carry",
        &[],
        crate::state::Persisted::default(),
        (300, 300),
    );
    let area = h.state.usable_area(Some(&one));
    let grid = h.state.desktop_grid();
    let fits = desktop::columns(grid, area) * desktop::rows_per_column(grid, area);
    assert!(fits < files.len(), "TEST-1 holds {fits} icons");
    for f in &files[..fits] {
        std::fs::write(desk.join(f), "").unwrap();
    }
    let read = |h: &mut Harness, n: usize| {
        h.state.rescan_desktop();
        h.until("the desktop read", |s| {
            s.desktop.as_ref().unwrap().entries.len() == n
        });
        settle(h);
    };
    read(&mut h, fits);
    let last = files[fits];
    std::fs::write(desk.join(last), "").unwrap();
    read(&mut h, fits + 1);
    assert_eq!(cell_on(&h, &two, last), Some((0, 0)), "carried onto TEST-2");
    assert_eq!(saved(&h, last), (None, None), "and left unpinned there");
    std::fs::remove_file(desk.join(files[0])).unwrap();
    read(&mut h, fits);
    assert_eq!(
        cell_on(&h, &one, last),
        Some((0, 0)),
        "back in TEST-1's freed cell"
    );
    assert_eq!(saved(&h, last), (Some((0, 0)), Some(SAVED_ONE.into())));
}

#[test]
fn an_icon_saved_over_another_on_a_full_primary_stands_on_the_next_output_and_keeps_its_cell() {
    let (h, _, one, _) = desktop_of(
        "desks-stacked-size",
        &[],
        crate::state::Persisted::default(),
        (300, 300),
    );
    let (area, grid) = (h.state.usable_area(Some(&one)), h.state.desktop_grid());
    let (cols, rows) = (
        desktop::columns(grid, area),
        desktop::rows_per_column(grid, area),
    );
    drop(h);
    let mut cells: BTreeMap<String, (i32, i32)> = (0..cols * rows)
        .map(|i| {
            (
                format!("f{i:02}.txt"),
                ((i / rows) as i32, (i % rows) as i32),
            )
        })
        .collect();
    cells.insert("f00b.txt".into(), (0, 0));
    let files: Vec<&str> = cells.keys().map(String::as_str).collect();
    let persisted = crate::state::Persisted {
        desktop_cells: Some(cells.clone()),
        desktop_cells_from: Some(crate::state::positions_stamp(&BTreeMap::new())),
        ..Default::default()
    };
    let (h, _, one, two) = desktop_of("desks-stacked", &files, persisted, (300, 300));
    let (over, under): (Vec<&str>, Vec<&str>) =
        (files.iter()).partition(|f| cell_on(&h, &two, f).is_some());
    assert_eq!(over.len(), 1, "{over:?} on TEST-2");
    assert!(over[0].starts_with("f00"), "{over:?}");
    assert_eq!(cell_on(&h, &two, over[0]), Some((0, 0)));
    for f in under {
        assert_eq!(cell_on(&h, &one, f), Some(cells[f]), "{f}");
    }
    assert_eq!(saved(&h, over[0]).0, Some((0, 0)));
}

#[test]
fn a_remote_session_keeps_the_console_primarys_cells_and_records_its_id() {
    let cells = BTreeMap::from([("a.txt".to_string(), (3, 2))]);
    let screens = BTreeMap::from([
        ("a.txt".to_string(), ONE.into()),
        ("c.txt".to_string(), TWO.into()),
    ]);
    let (mut h, ..) = two_screens("desks-remote", &["a.txt", "b.txt", "c.txt"], cells, screens);
    let mut portal = h.connect_portal();
    let lock = portal.lock_screen();
    lock.set_layout(&[(0, 0, 1024, 768, 100)]);
    h.roundtrip(&mut portal);
    assert!(crate::console::remote_side(&h.state));
    settle(&mut h);
    let remote = crate::virtualout::remote_outputs(&h.state)[0].clone();
    assert_eq!(cell_on(&h, &remote, "a.txt"), Some((3, 2)));
    let area = h.state.usable_area(Some(&remote));
    let r = desktop::cell_rect(h.state.desktop_grid(), area, 4, 4);
    let at = h
        .state
        .desk_cell_at(r.x + 1, r.y + 1)
        .expect("the remote desk");
    h.state.place_icon("b.txt", at);
    assert_eq!(cell_on(&h, &remote, "b.txt"), Some((4, 4)));
    assert_eq!(
        saved(&h, "b.txt"),
        (Some((4, 4)), Some(SAVED_ONE.into())),
        "a placement there records the console primary"
    );
    h.state.arrange_by(desktop::ArrangeBy::Name);
    assert_eq!(
        saved(&h, "c.txt").1,
        Some(SAVED_TWO.into()),
        "an Arrange there keeps the console's second monitor"
    );
}

#[test]
fn a_pair_dragged_onto_the_second_output_stays_side_by_side() {
    let cells = BTreeMap::from([("a.txt".to_string(), (0, 0)), ("b.txt".to_string(), (1, 0))]);
    let (mut h, _, _, two) = two_screens("desks-pair", &["a.txt", "b.txt"], cells, BTreeMap::new());
    let (a, b) = (index(&h, "a.txt"), index(&h, "b.txt"));
    if let Some(view) = h.state.desktop.as_mut() {
        view.selection.set = [a, b].into();
        view.selection.focus = Some(a);
    }
    let sources = h.state.drag_sources(a);
    assert_eq!(sources.len(), 2);
    h.state.perform_all(
        &sources,
        &DropTarget::Desktop(on_two(&h, &two, (5, 5))),
        DropOp::Move,
    );
    assert_eq!(cell_on(&h, &two, "a.txt"), Some((5, 5)));
    assert_eq!(
        cell_on(&h, &two, "b.txt"),
        Some((6, 5)),
        "right of a, as dragged"
    );
}

#[test]
fn auto_arrange_and_arrange_by_pack_each_output_and_keep_the_icons_outputs() {
    let files = ["a.txt", "b.txt", "c.txt", "d.txt"];
    let (mut h, _, one, two) =
        two_screens("desks-arrange", &files, BTreeMap::new(), BTreeMap::new());
    h.state.place_icon("d.txt", on_two(&h, &two, (4, 4)));
    h.state.place_icon("c.txt", on_two(&h, &two, (2, 3)));
    h.state.arrange_by(desktop::ArrangeBy::Name);
    assert_eq!(cell_on(&h, &one, "a.txt"), Some((0, 0)));
    assert_eq!(cell_on(&h, &one, "b.txt"), Some((0, 1)));
    assert_eq!(cell_on(&h, &two, "c.txt"), Some((0, 0)));
    assert_eq!(cell_on(&h, &two, "d.txt"), Some((0, 1)));
    h.state.place_icon("a.txt", on_two(&h, &two, (5, 5)));
    let auto = |h: &mut Harness| {
        h.state.desktop_command(DesktopCommand::AutoArrange, None);
    };
    auto(&mut h);
    assert!(h.state.desktop_auto_arrange());
    assert_eq!(cell_on(&h, &one, "b.txt"), Some((0, 0)));
    assert_eq!(cell_on(&h, &two, "a.txt"), Some((0, 0)));
    assert_eq!(cell_on(&h, &two, "c.txt"), Some((0, 1)));
    assert_eq!(cell_on(&h, &two, "d.txt"), Some((0, 2)));
    h.state.place_icon("b.txt", on_two(&h, &two, (3, 3)));
    assert_eq!(
        cell_on(&h, &two, "b.txt"),
        Some((0, 1)),
        "under Auto Arrange a drop takes the output and flows in order"
    );
    assert_eq!(saved(&h, "b.txt"), (None, Some(SAVED_TWO.into())));
}

#[test]
fn under_auto_arrange_every_icon_goes_to_the_primary_picked_and_returns_with_it() {
    let files = ["a.txt", "b.txt", "c.txt"];
    let (mut h, _, one, two) = two_screens(
        "desks-primary-auto",
        &files,
        BTreeMap::new(),
        BTreeMap::new(),
    );
    h.state.place_icon("b.txt", on_two(&h, &two, (4, 4)));
    (h.state).desktop_command(DesktopCommand::AutoArrange, None);
    h.state.place_icon("c.txt", on_desk(&h, &one, (3, 3)));
    let all_on = |h: &Harness, out: &Output, what: &str| {
        for (row, name) in (0..).zip(files) {
            assert_eq!(cell_on(h, out, name), Some((0, row)), "{name}: {what}");
        }
    };
    for (name, out) in [("TEST-2", &two), ("TEST-1", &one), ("TEST-2", &two)] {
        assert!(h.state.set_primary(name));
        settle(&mut h);
        all_on(&h, out, "on the primary picked");
    }
    unplug(&mut h, &two);
    all_on(&h, &one, "on the one left");
    let two = h.monitor("TEST-2", "2", 1024, 768);
    settle(&mut h);
    all_on(&h, &two, "back with the primary");
}

#[test]
fn without_auto_arrange_every_icon_stays_on_its_output_when_another_primary_is_picked() {
    // An older build saved a.txt's cell with no output.
    let cells = BTreeMap::from([("a.txt".to_string(), (2, 1)), ("b.txt".to_string(), (3, 3))]);
    let screens = BTreeMap::from([("b.txt".to_string(), TWO.into())]);
    let files = ["a.txt", "b.txt", "c.txt"];
    let (mut h, _, one, two) = two_screens("desks-primary-free", &files, cells, screens);
    let stay = |h: &Harness, what: &str| {
        assert_eq!(cell_on(h, &one, "a.txt"), Some((2, 1)), "{what}");
        assert_eq!(cell_on(h, &two, "b.txt"), Some((3, 3)), "{what}");
        assert_eq!(cell_on(h, &one, "c.txt"), Some((0, 0)), "{what}");
    };
    stay(&h, "at first");
    for name in ["TEST-2", "TEST-1"] {
        assert!(h.state.set_primary(name));
        settle(&mut h);
        stay(&h, name);
    }
    unplug(&mut h, &one);
    assert_eq!(cell_on(&h, &two, "a.txt"), Some((2, 1)));
    let one = h.monitor("TEST-1", "1", 1024, 768);
    settle(&mut h);
    assert_eq!(cell_on(&h, &one, "a.txt"), Some((2, 1)), "back in its cell");
    assert_eq!(cell_on(&h, &one, "c.txt"), Some((0, 0)));
}

/// Reloads the config with `name` the primary one in `[[outputs]]`.
fn reload_primary(h: &mut Harness, name: &str) {
    let mut cfg = h.state.config.clone();
    cfg.outputs = vec![crate::config::OutputConfig {
        name: name.into(),
        scale: Some(1.0),
        mode: None,
        adaptive_sync: None,
        transform: Default::default(),
        position: None,
        primary: true,
        icc_profile: None,
    }];
    crate::configwatch::reload(&mut h.state, cfg);
    h.dispatch();
    settle(h);
}

/// Puts `out` at `at` in the layout, over the output there as a copy or beside it.
fn put(h: &mut Harness, out: &Output, at: (i32, i32)) {
    let req = crate::output::HeadRequest {
        enabled: true,
        mode: None,
        position: Some(at),
        transform: smithay::utils::Transform::Normal,
        scale: 1.0,
        adaptive_sync: None,
    };
    assert!(h.state.apply_head(out, &req));
}

#[test]
fn an_icon_flowed_on_from_a_full_primary_stays_in_its_cell_when_another_is_picked() {
    // TEST-1 is 40 px wider than its last whole column.
    let names: Vec<String> = (0..64).map(|i| format!("f{i:02}.txt")).collect();
    let files: Vec<&str> = names.iter().map(String::as_str).collect();
    let persisted = crate::state::Persisted::default();
    let (mut h, _, one, two) = desktop_of("desks-primary-full", &files, persisted, (340, 300));
    let stand = |h: &Harness| -> Vec<_> {
        (files.iter())
            .map(|f| (cell_on(h, &one, f), cell_on(h, &two, f)))
            .collect()
    };
    let before = stand(&h);
    let cells: std::collections::BTreeSet<_> = before.iter().collect();
    assert_eq!(cells.len(), files.len(), "one icon in a cell");
    assert!(before.iter().any(|(a, _)| a.is_some()));
    assert!(before.iter().any(|(_, b)| b.is_some()), "TEST-1 is full");
    assert!(before.iter().all(|(a, b)| a.is_some() || b.is_some()));
    for name in ["TEST-2", "TEST-1"] {
        assert!(h.state.set_primary(name));
        settle(&mut h);
        assert_eq!(stand(&h), before, "{name}");
    }
}

#[test]
fn a_primary_moved_in_the_config_settles_the_icons_as_one_picked_in_settings() {
    for auto in [false, true] {
        let cells = BTreeMap::from([("a.txt".to_string(), (0, 1)), ("b.txt".to_string(), (0, 0))]);
        let screens = BTreeMap::from([("b.txt".to_string(), TWO.into())]);
        let files = ["a.txt", "b.txt"];
        let name = format!("desks-primary-config-{auto}");
        let (mut h, _, one, two) = two_screens(&name, &files, cells, screens);
        h.state.desktop.as_mut().unwrap().auto_arrange = auto;
        settle(&mut h);
        reload_primary(&mut h, "TEST-2");
        assert_eq!(h.state.first_output(), Some(two.clone()));
        let a = match auto {
            true => cell_on(&h, &two, "a.txt"),
            false => cell_on(&h, &one, "a.txt"),
        };
        assert_eq!(a, Some((0, i32::from(!auto))), "auto {auto}");
        reload_primary(&mut h, "TEST-1");
        let b = match auto {
            true => cell_on(&h, &one, "b.txt"),
            false => cell_on(&h, &two, "b.txt"),
        };
        assert_eq!(b, Some((0, i32::from(auto))), "auto {auto}");
    }
}

#[test]
fn icons_stay_together_when_mirrored_outputs_take_another_primary_and_part_again() {
    for auto in [false, true] {
        let files = ["a.txt", "b.txt", "c.txt"];
        let cells = BTreeMap::from([("a.txt".to_string(), (2, 1))]);
        let name = format!("desks-primary-mirrored-{auto}");
        let (mut h, _, one, two) = two_screens(&name, &files, cells, BTreeMap::new());
        let view = h.state.desktop.as_mut().unwrap();
        view.auto_arrange = auto;
        view.screens.insert("b.txt".into(), SAVED_ONE.into());
        view.screens.remove("c.txt");
        put(&mut h, &one, (0, 0));
        put(&mut h, &two, (0, 0));
        h.state.update_layout();
        settle(&mut h);
        assert_eq!(h.state.copy_source(&two), Some(&one));
        assert!(h.state.set_primary("TEST-2"));
        settle(&mut h);
        assert_eq!(h.state.copy_source(&one), Some(&two));
        put(&mut h, &two, (1024, 0));
        h.state.update_layout();
        settle(&mut h);
        let home = if auto { &two } else { &one };
        for f in files {
            assert!(cell_on(&h, home, f).is_some(), "{f}, auto {auto}");
        }
    }
}

#[test]
fn a_primary_nothing_names_is_primary_again_once_plugged_back() {
    let files = ["a.txt", "b.txt"];
    let (mut h, _, one, two) = two_screens(
        "desks-primary-unnamed",
        &files,
        BTreeMap::new(),
        BTreeMap::new(),
    );
    (h.state).desktop_command(DesktopCommand::AutoArrange, None);
    h.state.desktop.as_mut().unwrap().screens.clear();
    unplug(&mut h, &one);
    assert!(cell_on(&h, &two, "a.txt").is_some());
    let one = h.monitor("TEST-1", "1", 1024, 768);
    settle(&mut h);
    assert_eq!(h.state.first_output(), Some(one.clone()));
    for f in files {
        assert!(cell_on(&h, &one, f).is_some(), "{f}");
    }
}

#[test]
fn the_primary_a_late_saved_layout_names_moves_no_icon_with_an_output_on_record() {
    let files = ["a.txt", "b.txt"];
    let screens = BTreeMap::from([("a.txt".to_string(), ONE.into())]);
    let (mut h, _, one, two) = two_screens("desks-primary-late", &files, BTreeMap::new(), screens);
    h.state.test_heads.extend([one.clone(), two.clone()]);
    assert!(h.state.set_primary("TEST-2"));
    crate::state::flush();
    let saved = std::mem::take(&mut h.state.saved_layouts);
    (h.state.saved_layouts.path, h.state.saved_layouts.owed) = (saved.path, true);
    let view = h.state.desktop.as_mut().unwrap();
    view.auto_arrange = true;
    view.screens.remove("b.txt");
    h.state.update_layout();
    settle(&mut h);
    assert_eq!(h.state.first_output(), Some(one.clone()));
    h.state.layouts_landed();
    settle(&mut h);
    assert_eq!(h.state.first_output(), Some(two.clone()));
    assert_eq!(cell_on(&h, &one, "a.txt"), Some((0, 0)));
    assert_eq!(cell_on(&h, &two, "b.txt"), Some((0, 0)));
}

#[test]
fn the_arrow_keys_cross_between_outputs_in_layout_order() {
    let cells = BTreeMap::from([("a.txt".to_string(), (4, 3)), ("b.txt".to_string(), (0, 5))]);
    let screens = BTreeMap::from([("b.txt".to_string(), TWO.into())]);
    let (mut h, ..) = two_screens("desks-keys", &["a.txt", "b.txt"], cells, screens);
    let (a, b) = (index(&h, "a.txt"), index(&h, "b.txt"));
    h.state.select_icon(Some(a));
    h.state.navigate(IconMove::Right, Mods::default());
    let focus = |h: &Harness| h.state.desktop.as_ref().unwrap().selection.focus;
    assert_eq!(focus(&h), Some(b), "Right from the primary reaches TEST-2");
    h.state.navigate(IconMove::Left, Mods::default());
    assert_eq!(focus(&h), Some(a));
    h.state.navigate(IconMove::End, Mods::default());
    assert_eq!(focus(&h), Some(b), "End is the last icon across the layout");
}

#[test]
fn a_band_from_the_primary_onto_the_second_output_selects_icons_on_both() {
    let cells = BTreeMap::from([("a.txt".to_string(), (0, 0)), ("b.txt".to_string(), (0, 0))]);
    let screens = BTreeMap::from([("b.txt".to_string(), TWO.into())]);
    let (mut h, _, _, two) = two_screens("desks-band", &["a.txt", "b.txt"], cells, screens);
    let b = h.state.usable_area(Some(&two));
    h.state.desktop_press(None, (5, 5), 0, Mods::default());
    h.state.drag_marquee(f64::from(b.x + 60), 60.0);
    let view = h.state.desktop.as_ref().unwrap();
    assert!(view.selection.is(index(&h, "a.txt")) && view.selection.is(index(&h, "b.txt")));
}

#[test]
fn cells_saved_before_the_desktop_spanned_outputs_stand_on_the_primary() {
    let cells = BTreeMap::from([("b.txt".to_string(), (2, 1))]);
    let (h, _, one, _) = two_screens("desks-old", &["a.txt", "b.txt"], cells, BTreeMap::new());
    assert_eq!(cell_on(&h, &one, "b.txt"), Some((2, 1)));
    assert_eq!(
        saved(&h, "b.txt"),
        (Some((2, 1)), None),
        "left as it was saved"
    );

    // Cells an older build moved since are all its one output's: their outputs are dropped.
    let persisted = crate::state::Persisted {
        desktop_positions: BTreeMap::from([("b.txt".to_string(), (1, 1))]),
        desktop_cells: Some(BTreeMap::from([("b.txt".to_string(), (2, 1))])),
        desktop_cells_from: Some("an older build's".into()),
        desktop_screens: BTreeMap::from([("b.txt".to_string(), TWO.into())]),
        ..Default::default()
    };
    let (h, _, one, _) = desktop_of("desks-older", &["a.txt", "b.txt"], persisted, (1024, 768));
    assert_eq!(cell_on(&h, &one, "b.txt"), Some((1, 1)));
}

#[test]
fn each_output_draws_its_icons_at_its_own_scale() {
    let screens = BTreeMap::from([("b.txt".to_string(), TWO.into())]);
    let (mut h, _, _, two) =
        two_screens("desks-scale", &["a.txt", "b.txt"], BTreeMap::new(), screens);
    two.change_current_state(None, None, Some(Scale::Fractional(2.0)), None);
    h.state.update_layout();
    settle(&mut h);
    assert_eq!(
        h.state.usable_area(Some(&two)).width,
        512,
        "TEST-2 is laid out at scale 2"
    );
    assert!(cell_on(&h, &two, "b.txt").is_some());
    let view = h.state.desktop.as_ref().unwrap();
    let scale = |name: &str| {
        view.drawn[index(&h, name)]
            .as_ref()
            .map(|k| k.target.scale())
    };
    assert_eq!(scale("a.txt"), Some(1));
    assert_eq!(scale("b.txt"), Some(2));
}

#[test]
fn an_icon_on_one_of_two_alike_monitors_stays_on_it_as_the_other_comes_and_goes() {
    let mut h = Harness::new();
    let one = h.monitor("TEST-1", "1", 1024, 768);
    let a = h.monitor("TEST-2", "", 1024, 768);
    let b = h.monitor("TEST-3", "", 1024, 768);
    h.state.config.system_icons.clear();
    let desk = crate::harness::scratch().join("desks-alike");
    let _ = std::fs::remove_dir_all(&desk);
    std::fs::create_dir_all(&desk).unwrap();
    std::fs::write(desk.join("a.txt"), "").unwrap();
    std::fs::write(desk.join("b.txt"), "").unwrap();
    crate::desktopview::create(&mut h.state, desk, Default::default(), None);
    h.state.rescan_desktop();
    settle(&mut h);
    let at = on_two(&h, &b, (3, 2));
    h.state.place_icon("a.txt", at);
    assert_eq!(
        saved(&h, "a.txt").1.as_deref(),
        Some("Reprise|Test||TEST-3")
    );
    unplug(&mut h, &a);
    assert_eq!(
        cell_on(&h, &b, "a.txt"),
        Some((3, 2)),
        "unplugging the other one leaves it on TEST-3, not on the primary"
    );
    assert_eq!(cell_on(&h, &one, "a.txt"), None);
    let at = on_two(&h, &b, (5, 1));
    h.state.place_icon("b.txt", at);
    assert_eq!(
        saved(&h, "b.txt").1.as_deref(),
        Some("Reprise|Test||TEST-3"),
        "placed while TEST-3 is the only one of its model, saved with its connector"
    );
    h.monitor("TEST-2", "", 1024, 768);
    settle(&mut h);
    assert_eq!(
        cell_on(&h, &b, "a.txt"),
        Some((3, 2)),
        "plugging it back too"
    );
    assert_eq!(cell_on(&h, &b, "b.txt"), Some((5, 1)));
}

#[test]
fn a_drop_on_the_cell_of_an_icon_saved_without_a_connector_takes_it() {
    let cells = BTreeMap::from([("b.txt".to_string(), (2, 1))]);
    let screens = BTreeMap::from([("b.txt".to_string(), TWO.into())]);
    let (mut h, _, _, two) = two_screens("desks-bare-evict", &["a.txt", "b.txt"], cells, screens);
    assert_eq!(cell_on(&h, &two, "b.txt"), Some((2, 1)));
    let at = on_two(&h, &two, (2, 1));
    h.state.place_icon("a.txt", at);
    assert_eq!(cell_on(&h, &two, "a.txt"), Some((2, 1)));
    assert_ne!(
        saved(&h, "b.txt").0,
        Some((2, 1)),
        "the icon that held the cell gives it up and flows"
    );
    assert_ne!(cell_on(&h, &two, "b.txt"), Some((2, 1)));
}

/// A name with no break, wider than any cell.
const WIDE: &str = "a_name_with_no_break_wider_than_any_cell";

/// Pins each of `names` to its desk's cell and lays the desktop out.
fn pin(h: &mut Harness, names: &[(&str, &str, (i32, i32))]) {
    let view = h.state.desktop.as_mut().unwrap();
    for &(name, screen, cell) in names {
        view.positions.insert(name.to_string(), cell);
        view.screens.insert(name.to_string(), screen.into());
    }
    settle(h);
}

/// Renames `name`, on `out`, whose box centred on its cell would leave `out`'s usable area, and
/// checks the box moved back inside: the icon's drawing, the box presses land in and the reader's
/// field all lie there, on `out` alone.
fn rename_stays_inside(h: &mut Harness, name: &str, out: &Output) {
    let i = index(h, name);
    let area = h.state.usable_area(Some(out));
    h.state.begin_rename(i);
    let edit = &h.state.desktop.as_ref().unwrap().rename.as_ref().unwrap().1;
    let (theme, grid) = (&h.state.config.theme, h.state.desktop_grid());
    let free = desktop::edit_layout(theme, &h.state.text, edit, grid).rect;
    let cell = rect(h, name);
    let free = Rect::new(cell.x + free.x, cell.y + free.y, free.width, free.height);
    assert_ne!(
        free.kept_in(area),
        free,
        "{name}'s box centred on its cell leaves its desk"
    );

    let node = h.state.desktop.as_ref().unwrap().nodes[i];
    let e = h
        .state
        .scene
        .extents(node)
        .expect("the renamed icon's extents");
    let drawn = Rect::new(e.loc.x, e.loc.y, e.size.w, e.size.h);
    let on: Vec<String> = (h.state.scene.outputs_of(node).iter())
        .map(Output::name)
        .collect();
    assert_eq!(on, [out.name()], "{name} is drawn on its own output alone");
    assert_eq!(
        drawn.kept_in(area),
        drawn,
        "{name} is drawn inside {area:?}"
    );
    let r = h.state.rename_box().expect("the rename's box").rect();
    assert_eq!(r.kept_in(area), r, "{name}'s box is inside {area:?}");
    assert!(
        drawn.contains(r.x, r.y),
        "{name}'s box {r:?} is in its drawing {drawn:?}"
    );

    let desks = h.state.desks();
    let all = (desks.iter()).fold(desks[0].area, |a, d| a.union(&d.area));
    let tree = h.state.desktop_access().expect("the desktop's tree");
    let field = tree.get(tree.focus()).expect("the rename field");
    let at = Rect::new(r.x - all.x, r.y - all.y, r.width, r.height);
    assert_eq!(
        field.bounds(),
        Some(reprisekit::access::bounds(at)),
        "{name}'s field is its box"
    );

    let (x, y) = (r.x + 1, r.y + 1);
    assert!(
        h.state.rename_press(x.into(), y.into(), 0),
        "{name}'s box takes a press at its corner"
    );
    assert!(
        h.state.desktop.as_ref().unwrap().rename.is_some(),
        "{name} is still renamed"
    );
    h.state.cancel_rename();
}

#[test]
fn a_rename_box_past_its_desks_edge_moves_back_inside_and_stays_on_its_output() {
    let (left, right) = (format!("l_{WIDE}.txt"), format!("r_{WIDE}.txt"));
    let low = format!(
        "{}.txt",
        ["a b c d e f g h i j k l m n o p q r s t u v w x y z"; 3].join(" ")
    );
    let files = [left.as_str(), right.as_str(), low.as_str()];
    let (mut h, _, one, two) = two_screens(
        "desks-rename-edge",
        &files,
        BTreeMap::new(),
        BTreeMap::new(),
    );
    let (grid, area) = (h.state.desktop_grid(), h.state.usable_area(Some(&one)));
    let last = desktop::columns(grid, area) as i32 - 1;
    let bottom = desktop::rows_per_column(grid, area) as i32 - 1;
    pin(
        &mut h,
        &[
            (&left, TWO, (0, 0)),
            (&right, ONE, (last, 0)),
            (&low, ONE, (1, bottom)),
        ],
    );
    assert_eq!(cell_on(&h, &two, &left), Some((0, 0)), "TEST-2's left edge");
    assert_eq!(
        cell_on(&h, &one, &right),
        Some((last, 0)),
        "TEST-1's right edge"
    );
    assert_eq!(
        cell_on(&h, &one, &low),
        Some((1, bottom)),
        "TEST-1's bottom row"
    );
    rename_stays_inside(&mut h, &left, &two);
    rename_stays_inside(&mut h, &right, &one);
    rename_stays_inside(&mut h, &low, &one);
}

/// Renames `name` on `out` while the input method composes `word`, which takes the box centred
/// on its cell past `out`'s desk, and checks the box with the composition is kept inside the
/// desk, is the box drawn, and maps presses at its ends to the committed text's ends.
fn composing_rename_stays_inside(
    h: &mut Harness,
    m: &mut crate::harness::TestClient,
    name: &str,
    out: &Output,
    word: &str,
) {
    let i = index(h, name);
    let area = h.state.usable_area(Some(out));
    h.state.begin_rename(i);
    h.roundtrip(m);
    h.run_for(20);
    assert!(
        h.state.ime.field.active(),
        "{name}'s box has the input method"
    );
    m.im_preedit_string(0, word);
    h.roundtrip(m);
    h.run_for(20);
    let at = word.len() as i32;
    let preedit = reprisekit::textedit::Preedit::new(word.into(), at, at).unwrap();
    assert_eq!(
        h.state.ime_field_preedit(crate::caret::Editor::Rename),
        Some(preedit.clone()),
        "{name}'s box composes {word}"
    );
    let edit = h
        .state
        .desktop
        .as_ref()
        .unwrap()
        .rename
        .as_ref()
        .unwrap()
        .1
        .clone();
    let (composed, _, _) = preedit.compose(&edit);
    let (theme, grid) = (&h.state.config.theme, h.state.desktop_grid());
    let free = desktop::edit_layout(theme, &h.state.text, &composed, grid).rect;
    let cell = rect(h, name);
    let free = Rect::new(cell.x + free.x, cell.y + free.y, free.width, free.height);
    assert_ne!(
        free.kept_in(area),
        free,
        "{name}'s composing box centred on its cell leaves its desk"
    );
    let r = h.state.rename_box().expect("the rename's box").rect();
    assert_eq!(
        r,
        free.kept_in(area),
        "{name}'s composing box is kept inside {area:?}"
    );
    let tree = h.state.desktop_access().expect("the desktop's tree");
    let run = tree.get(tree.focus()).expect("the rename field").children()[0];
    assert_eq!(
        tree.get(run).unwrap().value(),
        Some(composed.text()),
        "{name}'s field reads the text its box shows"
    );

    let node = h.state.desktop.as_ref().unwrap().nodes[i];
    let e = (h.state.scene.extents(node)).expect("the renamed icon's extents");
    let drawn = Rect::new(e.loc.x, e.loc.y, e.size.w, e.size.h);
    assert_eq!(
        drawn.union(&r),
        drawn,
        "{name}'s box {r:?} is in its drawing {drawn:?}"
    );
    assert!(
        r.x == drawn.x || r.right() == drawn.right(),
        "{name}'s box {r:?} past its cell sets its drawing's edge {drawn:?}"
    );

    let b = h.state.rename_box().expect("the rename's box");
    let y = f64::from(r.y + r.height / 2);
    for (x, want) in [(r.x + 1, 0), (r.right() - 2, edit.text().len())] {
        assert_eq!(
            b.index_at(&h.state.text, x.into(), y),
            want,
            "{name}: a point at {x} is at {want} in the committed text"
        );
    }
    h.state.cancel_rename();
}

#[test]
fn a_composing_rename_box_at_a_desks_edge_stays_inside_and_is_the_box_drawn() {
    let (mut h, _, one, two) = two_screens(
        "desks-rename-compose",
        &["l.txt", "r.txt"],
        BTreeMap::new(),
        BTreeMap::new(),
    );
    let mut m = h.connect();
    m.input_method();
    h.roundtrip(&mut m);
    let (grid, area) = (h.state.desktop_grid(), h.state.usable_area(Some(&one)));
    let last = desktop::columns(grid, area) as i32 - 1;
    pin(&mut h, &[("l.txt", TWO, (0, 0)), ("r.txt", ONE, (last, 0))]);
    assert_eq!(
        cell_on(&h, &two, "l.txt"),
        Some((0, 0)),
        "TEST-2's left edge"
    );
    assert_eq!(
        cell_on(&h, &one, "r.txt"),
        Some((last, 0)),
        "TEST-1's right edge"
    );
    composing_rename_stays_inside(&mut h, &mut m, "l.txt", &two, WIDE);
    composing_rename_stays_inside(&mut h, &mut m, "r.txt", &one, WIDE);
}

#[test]
fn a_rename_box_stays_inside_a_desk_with_its_bar_on_the_left_and_at_scale_2() {
    let config = crate::config::Config::parse("[taskbar]\nposition = \"left\"\n").unwrap();
    let mut h = Harness::with_config(config);
    let one = h.monitor("TEST-1", "1", 1024, 768);
    let two = h.monitor("TEST-2", "2", 1024, 768);
    two.change_current_state(None, None, Some(Scale::Fractional(2.0)), None);
    h.state.update_layout();
    h.state.config.system_icons.clear();
    let (first, left, right) = (
        format!("a_{WIDE}.txt"),
        format!("l_{WIDE}.txt"),
        format!("r_{WIDE}.txt"),
    );
    let desk = crate::harness::scratch().join("desks-rename-bar-left");
    let _ = std::fs::remove_dir_all(&desk);
    std::fs::create_dir_all(&desk).unwrap();
    for f in [&first, &left, &right] {
        std::fs::write(desk.join(f), "").unwrap();
    }
    crate::desktopview::create(&mut h.state, desk, Default::default(), None);
    h.state.rescan_desktop();
    let (grid, area) = (h.state.desktop_grid(), h.state.usable_area(Some(&two)));
    assert!(
        h.state.usable_area(Some(&one)).x > 0,
        "TEST-1's bar takes its left"
    );
    assert_eq!(
        h.state.draw_scale_at(Some(&two)),
        2,
        "TEST-2 draws at scale 2"
    );
    let last = desktop::columns(grid, area) as i32 - 1;
    pin(
        &mut h,
        &[
            (&first, ONE, (0, 0)),
            (&left, TWO, (0, 0)),
            (&right, TWO, (last, 0)),
        ],
    );
    assert_eq!(
        cell_on(&h, &one, &first),
        Some((0, 0)),
        "beside TEST-1's bar"
    );
    assert_eq!(
        cell_on(&h, &two, &left),
        Some((0, 0)),
        "beside TEST-2's bar"
    );
    assert_eq!(
        cell_on(&h, &two, &right),
        Some((last, 0)),
        "TEST-2's right edge"
    );
    rename_stays_inside(&mut h, &first, &one);
    rename_stays_inside(&mut h, &left, &two);
    rename_stays_inside(&mut h, &right, &two);
}

/// A desktop with `on_one` pinned on TEST-1 and `on_two` on TEST-2, its frame asks taken.
fn one_icon_on_each(name: &str, on_one: &str, on_two: &str) -> (Harness, PathBuf, Output, Output) {
    let (mut h, desk, one, two) =
        two_screens(name, &[on_one, on_two], BTreeMap::new(), BTreeMap::new());
    pin(&mut h, &[(on_one, ONE, (0, 0)), (on_two, TWO, (0, 0))]);
    assert_eq!(cell_on(&h, &one, on_one), Some((0, 0)));
    assert_eq!(cell_on(&h, &two, on_two), Some((0, 0)));
    crate::backend::take_asks();
    (h, desk, one, two)
}

#[test]
fn a_rename_or_select_of_an_icon_asks_a_frame_from_its_output_alone() {
    let (mut h, ..) = one_icon_on_each("desks-asks-one", "a.txt", "b.txt");
    let b = index(&h, "b.txt");
    h.state.begin_rename(b);
    assert_eq!(crate::backend::take_scene_outputs(), ["TEST-2"], "rename");
    h.state.cancel_rename();
    h.state.select_icon(None);
    assert_eq!(crate::backend::take_scene_outputs(), ["TEST-2"], "deselect");
    h.state.select_icon(Some(b));
    assert_eq!(crate::backend::take_scene_outputs(), ["TEST-2"], "select");
}

#[test]
fn an_icon_added_or_removed_asks_a_frame_from_its_output() {
    // The icons fill their nodes in name order, so each change here is to the last icon.
    let (mut h, desk, ..) = one_icon_on_each("desks-asks-added", "b.txt", "a.txt");
    let read = |h: &mut Harness, n: usize| {
        h.state.rescan_desktop();
        h.until("the desktop read", |s| {
            s.desktop.as_ref().unwrap().entries.len() == n
        });
    };
    std::fs::remove_file(desk.join("b.txt")).unwrap();
    read(&mut h, 1);
    assert_eq!(crate::backend::take_scene_outputs(), ["TEST-1"], "removed");
    let view = h.state.desktop.as_mut().unwrap();
    view.positions.insert("c.txt".into(), (2, 2));
    view.screens.insert("c.txt".into(), TWO.into());
    std::fs::write(desk.join("c.txt"), "").unwrap();
    read(&mut h, 2);
    assert_eq!(crate::backend::take_scene_outputs(), ["TEST-2"], "added");
}

#[test]
fn an_icon_moved_to_another_output_asks_a_frame_from_both() {
    let (mut h, _, _, two) = one_icon_on_each("desks-asks-moved", "a.txt", "b.txt");
    let at = on_two(&h, &two, (3, 2));
    h.state.place_icon("a.txt", at);
    assert_eq!(crate::backend::take_scene_outputs(), ["TEST-1", "TEST-2"]);
}
