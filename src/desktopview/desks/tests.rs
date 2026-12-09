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
    let area = h.state.usable_area(Some(two));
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
    let scale = |name: &str| view.drawn[index(&h, name)].as_ref().map(|k| k.scale);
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
