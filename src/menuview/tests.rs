use super::*;
use crate::keys;
use crate::startmenu::KeyStops;

#[test]
fn the_edit_menu_over_the_start_panel_unrolls_facing_the_press() {
    let mut config = crate::config::Config::default();
    config.startmenu_style = crate::config::StartMenuStyle::Glass;
    config.effects.menu_animation = crate::config::MenuAnimation::Slide;
    let mut h = crate::harness::Harness::with_config(config);
    h.output("TEST-1", 1024, 768);
    h.pointer_to(512.0, 400.0);
    h.state.toggle_start_from_keys();
    h.dispatch();
    assert!(h.state.start_panel.is_some(), "the Start panel is open");
    h.pointer_to(600.0, 100.0);
    assert!(h.state.open_edit_menu(Some((600, 100))));
    let menu = h.state.menus.first().expect("the edit menu is open");
    assert_eq!(
        menu.opening,
        Some(Opening::Unroll(UnrollFrom::Top)),
        "hanging below the press, it unrolls down from it, not up from the bottom bar"
    );
    assert!(menu.from.holds_bar(), "it keeps an auto-hidden bar shown");
}

#[test]
fn under_reduce_motion_the_start_panel_and_its_menus_open_whole() {
    let config = crate::config::Config::parse(
        "startmenu_style = \"glass\"\n[effects]\nreduce_motion = true\nmenu_animation = \"slide\"\n",
    )
    .unwrap();
    let mut h = crate::harness::Harness::with_config(config);
    h.output("TEST-1", 1024, 768);
    h.pointer_to(512.0, 400.0);
    h.state.toggle_start_from_keys();
    h.dispatch();
    assert!(h.state.start_panel.is_some(), "the Start panel is open");
    h.pointer_to(600.0, 100.0);
    assert!(h.state.open_edit_menu(Some((600, 100))));
    let menu = h.state.menus.first().expect("the edit menu is open");
    assert_eq!(menu.opening, None, "neither unrolled nor faded");
}

#[test]
fn an_open_start_menu_row_takes_an_icon_installed_while_it_is_open() {
    let config = crate::config::Config {
        startmenu: vec![MenuEntry::item(
            "Probe",
            "reprise-probe",
            MenuTarget::Programs,
        )],
        ..Default::default()
    };
    let mut h = crate::harness::Harness::with_config(config);
    let root = crate::harness::scratch().join("menu-icons");
    let apps = root.join("hicolor/scalable/apps");
    std::fs::create_dir_all(&apps).unwrap();
    std::fs::write(
        root.join("hicolor/index.theme"),
        "[Icon Theme]\nName=Hicolor\nDirectories=scalable/apps\n\n\
         [scalable/apps]\nSize=48\nMinSize=8\nMaxSize=512\nType=Scalable\n",
    )
    .unwrap();
    h.state
        .icons
        .set_theme(reprisekit::icontheme::IconTheme::load("hicolor", &[root]));
    h.output("TEST-1", 1024, 768);
    let bar = h.state.bars[0].tree;
    h.state.open_start_menu(bar);
    let icon = |h: &crate::harness::Harness| match &h.state.menus[0].items[0] {
        MenuItem::Entry { icon, .. } => icon
            .as_ref()
            .map(|c| c.get(c.width as i32 / 2, c.height as i32 / 2)),
        MenuItem::Separator | MenuItem::Heading(_) => None,
    };
    assert_eq!(icon(&h), None, "no file has the name yet");
    std::fs::write(
        apps.join("reprise-probe.svg"),
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect width="16" height="16" fill="#ff0000"/></svg>"##,
    )
    .unwrap();
    h.state.icons.reload();
    h.state.relook_menu_icons();
    h.dispatch();
    assert_eq!(
        icon(&h),
        Some(0xFFFF_0000),
        "the open row wears the new file once it lands"
    );
}

#[test]
fn a_row_waiting_on_an_icon_file_shows_its_cold_stand_in_once_that_lands() {
    let file = "/srv/icons/probe.png";
    let config = crate::config::Config {
        startmenu: vec![MenuEntry::item("Probe", file, MenuTarget::Programs)],
        ..Default::default()
    };
    let mut h = crate::harness::Harness::with_config(config);
    crate::fsjobs::setup(&mut h.state);
    let root = crate::icon::svg_theme(&[crate::icon::STAND_IN], &[]);
    let theme = reprisekit::icontheme::IconTheme::load("test", std::slice::from_ref(&root));
    h.state.icons.set_theme(theme);
    // The file's job never starts; the stand-in loads on the loop.
    h.state.fsjobs.refuse_threads = true;
    h.output("TEST-1", 1024, 768);
    let bar = h.state.bars[0].tree;
    h.state.open_start_menu(bar);
    let icon = |h: &crate::harness::Harness| match &h.state.menus[0].items[0] {
        MenuItem::Entry { icon, .. } => icon.clone().expect("the row's icon"),
        MenuItem::Separator | MenuItem::Heading(_) => unreachable!(),
    };
    assert!(
        icon(&h).pixels.iter().all(|&p| p == 0),
        "nothing has landed"
    );
    h.dispatch();
    assert!(crate::icon::red(&icon(&h)), "the row shows the stand-in");
    let waits = &h.state.menus[0].icons.waits;
    assert!(
        waits.iter().any(|(row, f, _)| *row == 0 && f == file),
        "the row still waits on its file: {waits:?}"
    );
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_rows_own_icon_ends_its_wait_on_the_stand_in() {
    let (file, stand_in) = ("/srv/icons/app.png", crate::icon::STAND_IN);
    let waits = || vec![(0, file.to_string(), 16), (0, stand_in.to_string(), 16)];
    let width = |items: &[MenuItem]| match &items[0] {
        MenuItem::Entry { icon, .. } => icon.as_ref().map(|c| c.width),
        MenuItem::Separator | MenuItem::Heading(_) => None,
    };
    let (own, shown) = (Some(Canvas::new(16, 16)), Some(Canvas::new(8, 8)));

    let mut items = vec![MenuItem::entry("Aaa")];
    let mut w = waits();
    assert!(!land_icon(&mut items, &mut w, file, 16, &own).is_empty());
    assert!(w.is_empty(), "the stand-in is no longer waited on");
    assert!(land_icon(&mut items, &mut w, stand_in, 16, &shown).is_empty());
    assert_eq!(width(&items), Some(16), "the late stand-in leaves the icon");

    let mut items = vec![MenuItem::entry("Aaa")];
    let mut w = waits();
    assert!(!land_icon(&mut items, &mut w, stand_in, 16, &shown).is_empty());
    assert_eq!(width(&items), Some(8));
    assert_eq!(
        w,
        [(0, file.to_string(), 16)],
        "the file is still waited on"
    );
    assert!(!land_icon(&mut items, &mut w, file, 16, &own).is_empty());
    assert_eq!(width(&items), Some(16));
}

#[test]
fn an_icon_file_lands_on_its_waiting_rows_only() {
    let (file, other) = ("/srv/icons/app.png", "/srv/icons/other.png");
    let mut items = vec![
        MenuItem::entry("Aaa"),
        MenuItem::entry("Bbb"),
        MenuItem::entry("Ccc"),
    ];
    let mut waits = vec![(0, file.to_string(), 16), (2, other.to_string(), 16)];
    let art = Some(Canvas::new(16, 16));
    assert!(
        land_icon(&mut items, &mut waits, file, 32, &art).is_empty(),
        "another size is its own decode"
    );
    assert!(!land_icon(&mut items, &mut waits, file, 16, &art).is_empty());
    let icon_width = |it: &MenuItem| match it {
        MenuItem::Entry { icon, .. } => icon.as_ref().map(|c| c.width),
        MenuItem::Separator | MenuItem::Heading(_) => None,
    };
    assert_eq!(
        items.iter().map(icon_width).collect::<Vec<_>>(),
        [Some(16), None, None]
    );
    assert_eq!(waits, [(2, other.to_string(), 16)]);
}

/// Side by side, the pointer on the first.
fn two_outputs() -> (crate::harness::Harness, crate::harness::TestClient) {
    let mut h = crate::harness::Harness::new();
    h.add_output("TEST-1", 1024, 768, Some((0, 0)));
    h.add_output("TEST-2", 1024, 768, Some((1024, 0)));
    h.dispatch();
    let c = h.connect();
    h.pointer_to(300.0, 300.0);
    (h, c)
}

fn keyboard(h: &crate::harness::Harness) -> Option<WindowId> {
    let held = h.state.seat.get_keyboard().and_then(|k| k.current_focus());
    (h.state.windows.iter())
        .find(|w| held.as_ref() == Some(w.wl_surface()))
        .map(|w| w.id)
}

/// Bottom to top: the normal layer, then the on-top one.
fn stacking(h: &crate::harness::Harness) -> Vec<WindowId> {
    let layers = [h.state.layers.windows, h.state.layers.on_top];
    let trees = layers.map(|l| h.state.scene.children(l)).concat();
    let window = |t| h.state.windows.iter().find(|w| w.tree.node() == t);
    trees
        .iter()
        .filter_map(|&t| window(t).map(|w| w.id))
        .collect()
}

fn minimized(h: &crate::harness::Harness, w: WindowId) -> bool {
    h.state.win(w).is_some_and(|x| x.minimized)
}

#[test]
fn show_desktop_and_back_gives_the_keyboard_back_to_the_window_that_had_it() {
    let (mut h, mut c) = two_outputs();
    let [notepad, explorer, settings, terminal, clock] =
        ["notepad", "explorer", "settings", "terminal", "clock"]
            .map(|id| h.map_toplevel(&mut c, id, 300, 200));
    h.state.move_to(notepad.id, 100, 100);
    h.state.move_to(explorer.id, 200, 150);
    h.state.move_to(settings.id, 1124, 100);
    h.state.move_to(terminal.id, 1224, 150);
    h.state.move_to(clock.id, 1324, 400);
    h.state.set_on_top(clock.id, true);
    let save = h.map_modal(&mut c, "notepad", notepad, (200, 100));
    h.state.focus_window(notepad.id);
    assert_eq!(h.state.focused, Some(save.id), "the box has the keyboard");
    let before = stacking(&h);
    let all = [notepad, explorer, settings, terminal, clock].map(|t| t.id);
    h.state.toggle_show_desktop();
    assert!(
        all.iter().all(|&w| minimized(&h, w)),
        "the first press minimizes every window"
    );
    h.state.toggle_show_desktop();
    assert!(
        all.iter().all(|&w| !minimized(&h, w)),
        "the second press restores every window"
    );
    assert_eq!(
        h.state.focused,
        Some(save.id),
        "Notepad's box has the focus again"
    );
    assert_eq!(keyboard(&h), Some(save.id), "and the seat's keyboard");
    assert_eq!(stacking(&h), before, "stacked as before");
    let clock_tree = h.state.win(clock.id).expect("window").tree.node();
    assert!(
        h.state
            .scene
            .children(h.state.layers.on_top)
            .contains(&clock_tree),
        "the clock is still on top"
    );
}

#[test]
fn show_desktop_a_press_on_the_desktop_and_back_restores_the_stack_and_the_active_window() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let mut c = h.connect();
    let [settings, notes, left, right] = ["settings", "notes", "explorer.left", "explorer.right"]
        .map(|id| h.map_toplevel(&mut c, id, 300, 200).id);
    h.state.move_to(settings, 100, 100);
    h.state.move_to(notes, 200, 150);
    h.state.move_to(left, 0, 0);
    h.state.move_to(right, 512, 0);
    h.state.focus_window(right);
    h.state.focus_window(left);
    let before = stacking(&h);
    h.state.toggle_show_desktop();
    h.click(900.0, 600.0);
    h.roundtrip(&mut c);
    assert!(h.state.desktop_holds(), "the press lands on the desktop");
    h.state.toggle_show_desktop();
    assert_eq!(stacking(&h), before, "stacked as before");
    assert_eq!(
        h.state.focused,
        Some(left),
        "the left Explorer is active again"
    );
    assert_eq!(keyboard(&h), Some(left), "and has the seat's keyboard");
}

#[test]
fn show_desktop_back_leaves_the_desktop_the_keyboard_when_no_window_on_its_screen_takes_it() {
    let (mut h, mut c) = two_outputs();
    let here = h.map_toplevel(&mut c, "here", 300, 200);
    let there = h.map_toplevel(&mut c, "there", 300, 200).id;
    h.state.move_to(here.id, 100, 100);
    h.state.move_to(there, 1200, 100);
    let on = |h: &crate::harness::Harness, w| h.state.window_output(w).map(|o| o.name());
    assert_eq!(on(&h, there).as_deref(), Some("TEST-2"));
    h.state.focus_window(here.id);
    h.state.toggle_show_desktop();
    c.destroy(here);
    h.roundtrip(&mut c);
    h.click(600.0, 600.0);
    h.roundtrip(&mut c);
    assert!(h.state.desktop_holds(), "the press lands on the desktop");
    h.state.toggle_show_desktop();
    assert!(
        !h.state.win(there).expect("the window").minimized,
        "the window on TEST-2 comes back"
    );
    assert!(h.state.desktop_holds(), "the desktop keeps the keyboard");
    assert_eq!(keyboard(&h), None, "no window has the seat's keyboard");
}

#[test]
fn minimize_all_then_restore_brings_back_only_what_it_minimized_stacked_and_focused_as_before() {
    use crate::config::Action;
    let (mut h, mut c) = two_outputs();
    let [notepad, explorer, settings, terminal, clock] =
        ["notepad", "explorer", "settings", "terminal", "clock"]
            .map(|id| h.map_toplevel(&mut c, id, 300, 200).id);
    h.state.move_to(notepad, 100, 100);
    h.state.move_to(explorer, 200, 150);
    h.state.move_to(settings, 1124, 100);
    h.state.move_to(terminal, 1224, 150);
    h.state.set_minimized(clock, true);
    h.state.focus_window(terminal);
    let before = stacking(&h);
    h.state.run_action(&Action::MinimizeAll, 0);
    let all = [notepad, explorer, settings, terminal];
    assert!(
        all.iter().all(|&w| minimized(&h, w)),
        "every window on both screens goes down"
    );
    h.state.run_action(&Action::MinimizeAll, 0);
    assert!(
        all.iter().all(|&w| minimized(&h, w)),
        "a second press leaves them down"
    );
    h.state.set_minimized(explorer, false);
    h.state.set_minimized(explorer, true);
    let calc = h.map_toplevel(&mut c, "calc", 300, 200).id;
    h.state.run_action(&Action::RestoreMinimized, 0);
    for w in [notepad, settings, terminal] {
        assert!(!minimized(&h, w), "{w:?} comes back");
    }
    assert!(minimized(&h, explorer), "Explorer came back by other means");
    assert!(minimized(&h, clock), "Clock was down before");
    assert!(!minimized(&h, calc), "Calc opened after and stays");
    let order = |h: &crate::harness::Harness| {
        let mut s = stacking(h);
        s.retain(|w| [notepad, settings, terminal].contains(w));
        s
    };
    let mut was = before;
    was.retain(|w| [notepad, settings, terminal].contains(w));
    assert_eq!(order(&h), was, "stacked as before");
    assert_eq!(
        h.state.focused,
        Some(terminal),
        "Terminal has the keyboard again"
    );
    h.state.run_action(&Action::RestoreMinimized, 0);
    assert!(
        minimized(&h, explorer) && minimized(&h, clock),
        "a second restore brings back nothing"
    );
}

#[test]
fn show_desktop_and_back_leaves_a_window_minimized_before_it_minimized() {
    let (mut h, mut c) = two_outputs();
    let [notepad, explorer] =
        ["notepad", "explorer"].map(|id| h.map_toplevel(&mut c, id, 300, 200).id);
    h.state.set_minimized(explorer, true);
    h.state.focus_window(notepad);
    h.state.toggle_show_desktop();
    assert!(minimized(&h, notepad), "the first press minimizes Notepad");
    h.state.toggle_show_desktop();
    assert!(!minimized(&h, notepad), "the second press restores it");
    assert!(minimized(&h, explorer), "Explorer stays minimized");
    assert_eq!(h.state.focused, Some(notepad));
}

#[test]
fn a_window_restored_on_its_own_between_the_presses_makes_the_second_restore_every_window() {
    let (mut h, mut c) = two_outputs();
    let [notepad, explorer] =
        ["notepad", "explorer"].map(|id| h.map_toplevel(&mut c, id, 300, 200).id);
    h.state.set_minimized(explorer, true);
    h.state.focus_window(notepad);
    h.state.toggle_show_desktop();
    h.state.set_minimized(notepad, false);
    h.state.set_minimized(notepad, true);
    h.state.toggle_show_desktop();
    assert!(
        !minimized(&h, notepad) && !minimized(&h, explorer),
        "both come back"
    );
}

#[test]
fn a_window_restored_on_its_own_between_the_presses_stays_out_of_the_second() {
    let (mut h, mut c) = two_outputs();
    let [notepad, explorer, terminal] =
        ["notepad", "explorer", "terminal"].map(|id| h.map_toplevel(&mut c, id, 300, 200).id);
    h.state.set_minimized(explorer, true);
    h.state.toggle_show_desktop();
    h.state.set_minimized(notepad, false);
    h.state.set_minimized(notepad, true);
    h.state.toggle_show_desktop();
    assert!(
        !minimized(&h, terminal),
        "the first press minimized Terminal"
    );
    assert!(minimized(&h, notepad), "Notepad came back by other means");
    assert!(minimized(&h, explorer), "Explorer was minimized before");
}

#[test]
fn a_press_on_another_desktop_leaves_this_desktops_record() {
    let (mut h, mut c) = two_outputs();
    h.state.set_desktop_count(2);
    let [notepad, explorer] =
        ["notepad", "explorer"].map(|id| h.map_toplevel(&mut c, id, 300, 200).id);
    h.state.set_minimized(explorer, true);
    h.state.toggle_show_desktop();
    h.state.switch_desktop(1);
    h.state.toggle_show_desktop();
    h.state.switch_desktop(0);
    h.state.toggle_show_desktop();
    assert!(!minimized(&h, notepad), "the press here minimized Notepad");
    assert!(minimized(&h, explorer), "Explorer was minimized before");
}

#[test]
fn once_every_window_a_press_minimized_is_closed_or_back_the_next_restores_every_window() {
    let (mut h, mut c) = two_outputs();
    let [notepad, explorer, terminal] =
        ["notepad", "explorer", "terminal"].map(|id| h.map_toplevel(&mut c, id, 300, 200));
    h.state.set_minimized(explorer.id, true);
    h.state.toggle_show_desktop();
    c.destroy(notepad);
    h.roundtrip(&mut c);
    h.state.set_minimized(terminal.id, false);
    h.state.set_minimized(terminal.id, true);
    h.state.toggle_show_desktop();
    assert!(
        !minimized(&h, terminal.id) && !minimized(&h, explorer.id),
        "no record left: every minimized window comes back"
    );
}

#[test]
fn a_window_moved_to_another_desktop_and_back_leaves_the_record() {
    let (mut h, mut c) = two_outputs();
    h.state.set_desktop_count(2);
    let [notepad, explorer] =
        ["notepad", "explorer"].map(|id| h.map_toplevel(&mut c, id, 300, 200).id);
    h.state.toggle_show_desktop();
    h.state.move_to_desktop(&[notepad], 1);
    h.state.move_to_desktop(&[notepad], 0);
    h.state.toggle_show_desktop();
    assert!(!minimized(&h, explorer), "the press minimized Explorer");
    assert!(
        minimized(&h, notepad),
        "Notepad left the record when it moved"
    );
}

#[test]
fn a_removed_desktops_record_joins_the_last_ones() {
    let (mut h, mut c) = two_outputs();
    h.state.set_desktop_count(2);
    let [notepad, explorer, terminal, clock] = ["notepad", "explorer", "terminal", "clock"]
        .map(|id| h.map_toplevel(&mut c, id, 300, 200).id);
    h.state.move_to_desktop(&[notepad, explorer], 1);
    h.state.set_minimized(terminal, true);
    h.state.toggle_show_desktop();
    h.state.switch_desktop(1);
    h.state.set_minimized(explorer, true);
    h.state.toggle_show_desktop();
    h.state.set_desktop_count(1);
    h.state.toggle_show_desktop();
    assert!(
        !minimized(&h, clock) && !minimized(&h, notepad),
        "both desktops' presses come back"
    );
    assert!(
        minimized(&h, terminal) && minimized(&h, explorer),
        "the windows minimized by hand stay"
    );
}

#[test]
fn show_desktop_and_back_without_the_focused_window_focuses_the_last_one_on_the_pointers_output() {
    let (mut h, mut c) = two_outputs();
    let [explorer, notepad, terminal] =
        ["explorer", "notepad", "terminal"].map(|id| h.map_toplevel(&mut c, id, 300, 200));
    h.state.move_to(explorer.id, 100, 100);
    h.state.move_to(notepad.id, 200, 150);
    h.state.move_to(terminal.id, 1124, 100);
    h.state.focus_window(explorer.id);
    h.state.focus_window(terminal.id);
    h.state.focus_window(notepad.id);
    h.state.toggle_show_desktop();
    c.destroy(notepad);
    h.roundtrip(&mut c);
    h.pointer_to(300.0, 300.0);
    h.state.toggle_show_desktop();
    assert_eq!(
        h.state.focused,
        Some(explorer.id),
        "Explorer, on the pointer's output"
    );
}

#[test]
fn restart_into_opens_no_submenu_once_there_is_nowhere_to_restart_into() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let (items, rows) = crate::startmenu::shutdown_menu(
        false,
        reprisekit::powerpanel::Leave::SwitchUser { live: true },
        true,
        false,
    );
    let at = (rows.iter())
        .position(|r| *r == Some(crate::startmenu::StartRow::RestartInto))
        .unwrap();
    let kind = MenuKind::StartPanel { rows };
    h.state
        .push_context_menu((10, 10), items, kind, MenuFrom::Elsewhere);
    h.state.open_submenu(0, at);
    assert_eq!(h.state.menus.len(), 1, "logind offers nothing now");
    h.state.boot_targets = vec![crate::restartinto::BootTarget {
        entry: Some("a.conf".into()),
        title: "A".into(),
        password: false,
    }];
    h.state.open_submenu(0, at);
    assert_eq!(h.state.menus.len(), 2);
}

#[test]
fn an_overflow_rows_pick_names_its_bar_and_button() {
    use crate::taskbar::TaskKey;
    let mut scene = crate::compositor::DeskScene::new();
    let bar = scene.tree_create(scene.root());
    let w = WindowId::next();
    let kind = MenuKind::TaskOverflow {
        bar,
        keys: vec![TaskKey::Pin(2), TaskKey::Window(w), TaskKey::Dialog(9)],
    };
    assert_eq!(
        kind.pick(1),
        MenuPick::TaskOverflow {
            bar,
            key: TaskKey::Window(w)
        }
    );
    assert_eq!(kind.pick(3), MenuPick::Nothing);
}

#[test]
fn an_overflow_row_finds_its_button_after_the_row_changes() {
    use crate::taskbar::{Slot, find_task, task_key};
    let mut scene = crate::compositor::DeskScene::new();
    let bar = scene.tree_create(scene.root());
    let [a, b, c] = [WindowId::next(), WindowId::next(), WindowId::next()];
    let row = |ws: &[WindowId]| -> Vec<Slot<WindowId>> {
        (ws.iter())
            .map(|&w| Slot {
                windows: vec![w],
                pin: None,
                run: None,
                dialog: None,
            })
            .collect()
    };
    let opened = row(&[a, b, c]);
    let kind = MenuKind::TaskOverflow {
        bar,
        keys: (1..3).filter_map(|i| task_key(&opened, i)).collect(),
    };
    let MenuPick::TaskOverflow { key, .. } = kind.pick(1) else {
        panic!("row 1 is c's button");
    };
    let a_closed = row(&[b, c]);
    assert_eq!(find_task(&a_closed, &key), Some(1), "one place up");
    assert_eq!(find_task(&row(&[a, b]), &key), None, "gone");
}

#[test]
fn a_quick_overflow_row_launches_its_own_file() {
    let mut scene = crate::compositor::DeskScene::new();
    let bar = scene.tree_create(scene.root());
    let kind = MenuKind::QuickOverflow {
        bar,
        files: vec!["c.desktop".into(), "d.desktop".into()],
    };
    assert_eq!(kind.pick(1), MenuPick::QuickOverflow("d.desktop".into()));
    assert_eq!(kind.pick(2), MenuPick::Nothing);
}

fn quick_item(file: &str, extra: &str) -> crate::quicklaunch::QuickItem {
    let text = format!("[Desktop Entry]\nType=Application\nName={file}\nExec=run\n{extra}");
    let id = file.parse().unwrap();
    crate::quicklaunch::QuickItem {
        file: file.into(),
        entry: crate::quicklaunch::parse(&text, &id, "foot", false).unwrap(),
        app: reprisefs::apps::parse_desktop(&text, &id),
    }
}

/// With every Quick Launch item behind the » menu.
fn open_quick_overflow(h: &mut crate::harness::Harness) {
    let bar = &mut h.state.bars[0];
    bar.layout.quick.clear();
    bar.layout.quick_more = Some(Rect::new(100, 740, 12, 22));
    let tree = bar.tree;
    h.state.open_quick_overflow(tree);
}

/// Every icon the open menu waits on.
fn land_menu_icons(h: &mut crate::harness::Harness) {
    crate::icon::land_until(h, |h| {
        h.state.icon_jobs.decoding.is_empty() && h.state.menus[0].icons.waits.is_empty()
    });
}

/// In the open menu.
fn row_icon_middle(h: &crate::harness::Harness, row: usize) -> Option<u32> {
    match &h.state.menus[0].items[row] {
        MenuItem::Entry { icon, .. } => {
            (icon.as_ref()).map(|c| c.get(c.width as i32 / 2, c.height as i32 / 2))
        }
        MenuItem::Separator | MenuItem::Heading(_) => None,
    }
}

/// What [`crate::icon::svg_theme`] and [`green_icon`] draw.
const RED: u32 = 0xFFFF_0000;
const GREEN: u32 = 0xFF00_FF00;

/// Adds theme icon `name` to [`crate::icon::svg_theme`] root `root`.
fn green_icon(root: &std::path::Path, name: &str) {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect width="16" height="16" fill="#0f0"/></svg>"##;
    std::fs::write(root.join(format!("test/scalable/apps/{name}.svg")), svg).unwrap();
}

#[test]
fn a_quick_overflow_row_with_no_icon_or_an_unknown_one_shows_the_program_icon() {
    use reprisekit::icontheme::{IconCache, IconTheme};
    let mut h = crate::harness::Harness::new();
    let output = h.output("TEST-1", 1024, 768);
    let px = h.state.context_icon_px(&output);
    let mut program = Canvas::new(px as u32, px as u32);
    program.fill_rect(program.bounds(), reprisekit::theme::Color::rgb(0, 0, 255));
    h.state.icons = IconCache::new(IconTheme::load("none", &[]));
    let theme = h.state.icons.theme();
    let art = (crate::icon::STAND_IN.to_string(), px, Some(program.clone()));
    h.state.icons.put_icons(&theme, vec![art]);
    h.state.quicklaunch = vec![
        quick_item("a.desktop", ""),
        quick_item("b.desktop", "Icon=no-such-icon\n"),
    ];
    open_quick_overflow(&mut h);
    let rows = &h.state.menus.first().expect("the » menu is open").items;
    assert_eq!(rows.len(), 2, "both launchers are hidden");
    for row in rows {
        let MenuItem::Entry { icon, label, .. } = row else {
            panic!("an entry row");
        };
        assert_eq!(
            icon.as_ref(),
            Some(&program),
            "{label} shows the program icon"
        );
    }
}

#[test]
fn a_quick_overflow_row_whose_icon_file_fails_to_decode_shows_the_program_icon() {
    use reprisekit::icontheme::{IconCache, IconTheme};
    let root = crate::icon::svg_theme(&[crate::icon::STAND_IN], &[]);
    let broken = root.join("broken.png");
    std::fs::write(&broken, b"not a png").unwrap();
    let mut h = crate::harness::Harness::new();
    crate::fsjobs::setup(&mut h.state);
    h.output("TEST-1", 1024, 768);
    h.state.icons = IconCache::new(IconTheme::load("test", std::slice::from_ref(&root)));
    let icon = format!("Icon={}\n", broken.display());
    h.state.quicklaunch = vec![quick_item("a.desktop", &icon)];
    open_quick_overflow(&mut h);
    land_menu_icons(&mut h);
    assert_eq!(
        row_icon_middle(&h, 0),
        Some(RED),
        "the row shows the program icon"
    );
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_quick_overflow_row_whose_icon_a_new_theme_lacks_shows_the_program_icon() {
    use reprisekit::icontheme::{IconCache, IconTheme};
    let stand_in = crate::icon::STAND_IN;
    let first = crate::icon::svg_theme(&[stand_in], &[]);
    green_icon(&first, "reprise-probe");
    let second = crate::icon::svg_theme(&[stand_in], &[]);
    let mut h = crate::harness::Harness::new();
    crate::fsjobs::setup(&mut h.state);
    h.output("TEST-1", 1024, 768);
    h.state.icons = IconCache::new(IconTheme::load("test", std::slice::from_ref(&first)));
    h.state.quicklaunch = vec![quick_item("a.desktop", "Icon=reprise-probe\n")];
    open_quick_overflow(&mut h);
    land_menu_icons(&mut h);
    assert_eq!(
        row_icon_middle(&h, 0),
        Some(GREEN),
        "the row shows its own icon"
    );
    h.state
        .icons
        .set_theme(IconTheme::load("test", std::slice::from_ref(&second)));
    h.state.relook_menu_icons();
    land_menu_icons(&mut h);
    assert_eq!(
        row_icon_middle(&h, 0),
        Some(RED),
        "the row shows the program icon"
    );
    for root in [first, second] {
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn a_menu_row_asks_for_its_pending_icon_once() {
    use reprisekit::icontheme::{IconCache, IconTheme};
    let root = crate::icon::svg_theme(&["reprise-probe"], &[]);
    let mut h = crate::harness::Harness::new();
    h.state.icons = IconCache::new(IconTheme::load("test", std::slice::from_ref(&root)));
    let waits = h.state.icons.waits();
    let names = crate::quicklaunch::icon_names(Some("reprise-probe"));
    h.state
        .menu_icon_first(0, names, 16, &mut RowIcons::default());
    assert_eq!(h.state.icons.waits(), waits + 1);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_task_overflow_row_whose_window_icon_fails_shows_its_app_icon() {
    use reprisekit::icontheme::{IconCache, IconTheme};
    let root = crate::icon::svg_theme(&[], &["reprise-broken"]);
    green_icon(&root, "editor");
    let mut h = crate::harness::Harness::new();
    crate::fsjobs::setup(&mut h.state);
    h.output("TEST-1", 1024, 768);
    h.state.icons = IconCache::new(IconTheme::load("test", std::slice::from_ref(&root)));
    let mut c = h.connect();
    let a = h.map_titled(&mut c, "editor", "Editor", (300, 200));
    h.dispatch();
    h.state.win_mut(a.id).expect("the window").icon_name = Some("reprise-broken".into());
    let bar = &mut h.state.bars[0];
    bar.layout.tasks.clear();
    bar.layout.more = Some(Rect::new(600, 740, 20, 22));
    let tree = bar.tree;
    h.state.open_task_overflow(tree);
    land_menu_icons(&mut h);
    assert_eq!(
        row_icon_middle(&h, 0),
        Some(GREEN),
        "the row shows the app's icon"
    );
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_window_list_hangs_off_its_button_or_the_more_cell() {
    use reprisekit::taskbar::{Bands, BarSpan, ClockText, Edge, TaskbarCounts, TaskbarLayout};
    let glass = reprisekit::interfaces::theme_for(reprisekit::interface::Interface::Glass);
    let span = BarSpan {
        edge: Edge::Left,
        length: 400,
        thickness: 60,
    };
    let counts = TaskbarCounts {
        tasks: 8,
        ..TaskbarCounts::default()
    };
    let shape = glass.taskbar_shape();
    let l = TaskbarLayout::compute_on(
        &glass.metrics,
        &shape,
        span,
        true,
        counts,
        ClockText::default(),
        Bands::default(),
    );
    let more = l.more.expect("eight 40 px buttons overrun 400 px");
    assert_eq!(l.tasks.len(), 6);
    assert_eq!(
        list_anchor(&l, 1),
        l.tasks[1],
        "a button on the column: itself"
    );
    assert_eq!(
        list_anchor(&l, 7),
        more,
        "past the column's end: the » cell"
    );
    let p = crate::barplace::place(Rect::new(0, 0, 1920, 1080), Edge::Left, 60);
    assert_eq!(
        p.anchor_point(list_anchor(&l, 7)),
        (60, 314),
        "right of the bar, level with »"
    );
}

#[test]
fn escape_in_a_start_panel_popup_closes_the_popup_only() {
    use crate::keyroute::{KeyPress, KeyRoute, Modes, route};
    use reprisekit::controls::menu::{KeyAct, MenuKey, key_act};
    let modes = Modes {
        start_panel_open: true,
        menus_open: true,
        ..Modes::default()
    };
    let escape = KeyPress {
        syms: vec![keys::KEY_Escape],
        lower: vec![keys::KEY_Escape],
        mods: 0,
        pressed: true,
        place: None,
        latin: None,
    };
    assert_eq!(
        route(&modes, &escape, &[], &[]).route,
        KeyRoute::Menu(keys::KEY_Escape)
    );
    let (items, rows) = crate::startmenu::shutdown_menu(
        false,
        reprisekit::powerpanel::Leave::SwitchUser { live: false },
        false,
        false,
    );
    assert_eq!(
        key_act(&items, Some(0), MenuKey::Escape, KeyStops::Enabled),
        KeyAct::CloseTopmost
    );
    let kind = MenuKind::StartPanel { rows };
    assert!(
        !pick_closes_start_panel(&kind.pick(0)),
        "Log off is the panel's"
    );
    assert!(pick_closes_start_panel(&MenuPick::Taskbar(
        TaskbarCommand::Cascade
    )));
}

#[test]
fn the_start_menu_docks_on_the_screen_side_of_the_bar() {
    use reprisekit::taskbar::{Edge, StartMenuDock};
    let screen = Rect::new(0, 0, 1920, 1080);
    let at = |dock: StartMenuDock, edge: Edge, height: i32| {
        let p = crate::barplace::place(screen, edge, 30);
        let start = Rect::new(2, p.shown.y + 4, 54, 22);
        start_menu_at(
            dock,
            &p,
            start,
            (300, height),
            crate::barplace::usable(screen, &p),
        )
        .1
    };
    assert_eq!(
        at(StartMenuDock::Into(4), Edge::Bottom, 400),
        1050 + 4 - 400
    );
    assert_eq!(at(StartMenuDock::OnTop, Edge::Bottom, 400), 1050 - 400);
    assert_eq!(at(StartMenuDock::Into(4), Edge::Bottom, 2000), 0);
    assert_eq!(at(StartMenuDock::Into(4), Edge::Top, 400), 30 - 4);
    assert_eq!(at(StartMenuDock::OnTop, Edge::Top, 400), 30);
    assert_eq!(at(StartMenuDock::Into(4), Edge::Top, 1054), 30 - 4);
    assert_eq!(at(StartMenuDock::OnTop, Edge::Top, 1060), 1080 - 1060);
    assert_eq!(at(StartMenuDock::Into(4), Edge::Top, 1060), 1080 - 1060);
    assert_eq!(at(StartMenuDock::OnTop, Edge::Top, 2000), 0);
}

#[test]
fn a_hidden_bars_start_menu_stands_on_its_reveal_line() {
    use reprisekit::taskbar::{Edge, StartMenuDock};
    let screen = Rect::new(0, 0, 1920, 1080);
    let at = |dock: StartMenuDock, edge: Edge, height: i32| {
        let p = crate::barplace::place_hiding(screen, edge, 30, Some(1.0));
        let start = Rect::new(2, p.shown.y + 4, 54, 22);
        start_menu_at(
            dock,
            &p,
            start,
            (300, height),
            crate::barplace::usable(screen, &p),
        )
        .1
    };
    for dock in [StartMenuDock::Into(4), StartMenuDock::OnTop] {
        assert_eq!(
            at(dock, Edge::Bottom, 400) + 400,
            1078,
            "{dock:?}: over a bottom bar the menu's foot is the line's top"
        );
        assert_eq!(
            at(dock, Edge::Top, 400),
            2,
            "{dock:?}: under a top bar the menu's top is the line's foot"
        );
        assert_eq!(
            at(dock, Edge::Bottom, 2000),
            0,
            "{dock:?}: a tall menu stops at the top"
        );
        assert_eq!(
            at(dock, Edge::Top, 2000),
            0,
            "{dock:?}: and starts at the top"
        );
    }
    for edge in [Edge::Bottom, Edge::Right] {
        let p = crate::barplace::place_hiding(screen, edge, 30, Some(1.0));
        assert_eq!(
            start_menu_shadow_floor(StartMenuDock::Into(4), &p),
            Some(0),
            "{edge:?}"
        );
    }
    let shown = crate::barplace::place_hiding(screen, Edge::Bottom, 30, Some(0.0));
    assert_eq!(
        start_menu_shadow_floor(StartMenuDock::Into(4), &shown),
        None,
        "its shadow falls on the bar it reaches into"
    );
    let hidden = crate::barplace::place_hiding(screen, Edge::Bottom, 30, Some(1.0));
    assert_eq!(
        start_submenu_shadow_floor(StartMenuDock::Into(4), &hidden, 700),
        Some(1078 - 700)
    );
    assert_eq!(
        start_submenu_shadow_floor(StartMenuDock::Into(4), &shown, 700),
        None
    );
    let area = crate::barplace::usable(screen, &shown);
    assert_eq!(
        start_menu_at(
            StartMenuDock::Into(4),
            &shown,
            Rect::new(2, shown.shown.y + 4, 54, 22),
            (300, 400),
            area
        )
        .1,
        1050 + 4 - 400
    );
}

#[test]
fn the_tray_cells_menus_pick_their_rows() {
    use crate::nightlight::Row;
    let night = MenuKind::NightLight(vec![Some(Row::Resume), None, Some(Row::Settings)]);
    assert_eq!(night.pick(0), MenuPick::NightLight(Row::Resume));
    assert_eq!(night.pick(1), MenuPick::Nothing);
    assert_eq!(night.pick(2), MenuPick::NightLight(Row::Settings));
}

#[test]
fn documents_folders_have_their_infotips() {
    let docs = MenuKind::Documents {
        paths: vec![
            Some("/home/u/Documents".into()),
            None,
            Some("/tmp/a.txt".into()),
        ],
        tips: vec![crate::desktop::document_tip("folder-documents"), None, None],
        dirs: true,
        icon_px: 16,
        widest: None,
        grows_left: false,
        clears: false,
    };
    assert_eq!(
        docs.tip(0).as_deref(),
        Some("Contains letters, reports, and other documents and files.")
    );
    assert_eq!(docs.tip(1), None);
    assert_eq!(docs.tip(2), None);
}

#[test]
fn beside_a_side_bar_the_start_menu_hangs_level_with_start() {
    use reprisekit::taskbar::{Edge, StartMenuDock};
    let screen = Rect::new(0, 0, 1920, 1080);
    let at = |dock, edge, start: Rect, height| {
        let p = crate::barplace::place(screen, edge, 60);
        start_menu_at(
            dock,
            &p,
            start,
            (300, height),
            crate::barplace::usable(screen, &p),
        )
    };
    let start = Rect::new(2, 2, 54, 22);
    assert_eq!(
        at(StartMenuDock::Into(4), Edge::Left, start, 400),
        (60 - 4, 2),
        "4 px into a left bar, level with Start's top"
    );
    assert_eq!(at(StartMenuDock::OnTop, Edge::Left, start, 400), (60, 2));
    let start = Rect::new(1864, 2, 54, 22);
    assert_eq!(
        at(StartMenuDock::Into(4), Edge::Right, start, 400),
        (1860 + 4 - 300, 2)
    );
    assert_eq!(
        at(StartMenuDock::OnTop, Edge::Right, start, 400),
        (1860 - 300, 2)
    );
    let low = Rect::new(2, 1000, 54, 22);
    assert_eq!(at(StartMenuDock::OnTop, Edge::Left, low, 400).1, 1080 - 400);
    assert_eq!(at(StartMenuDock::OnTop, Edge::Left, start, 2000).1, 0);
    let narrow = Rect::new(1920, 0, 320, 1080);
    let side = |dock, edge| {
        let p = crate::barplace::place(narrow, edge, 60);
        let start = Rect::new(p.shown.x + 2, 2, 54, 22);
        start_menu_at(
            dock,
            &p,
            start,
            (300, 400),
            crate::barplace::usable(narrow, &p),
        )
        .0
    };
    for dock in [StartMenuDock::Into(4), StartMenuDock::OnTop] {
        assert_eq!(
            side(dock, Edge::Right),
            1920,
            "{dock:?}: a right bar's menu stops at the output's left edge"
        );
        assert_eq!(
            side(dock, Edge::Left),
            2240 - 300,
            "{dock:?}: a left bar's menu stops at the output's right edge"
        );
    }
    let p = crate::barplace::place_hiding(screen, Edge::Left, 60, Some(1.0));
    let area = crate::barplace::usable(screen, &p);
    assert_eq!(
        start_menu_at(StartMenuDock::Into(4), &p, start, (300, 400), area).0,
        2
    );
}

#[test]
fn a_menu_at_an_outputs_edge_asks_and_draws_only_on_its_own_output() {
    let mut h = crate::harness::Harness::new();
    let left = h.output("TEST-1", 1024, 768);
    let right = h.output("TEST-2", 1024, 768);
    let open = |h: &mut crate::harness::Harness, at: (i32, i32)| {
        h.state.open_desktop_menu(at);
        h.run_for(400);
        let m = h.state.menus.last().expect("the menu is open");
        let scene = &h.state.scene;
        let (pos, _) = scene.coords(m.shadow).expect("placed");
        let size = scene.buffer_size(m.shadow).expect("the shadow is drawn");
        let full = smithay::utils::Rectangle::new(pos, size);
        let shown = scene.extents(m.shadow).expect("the shadow shows");
        let on_right = (scene
            .leaves_in(reprisescene::output_rect(&right).unwrap())
            .iter())
        .filter(|&&n| scene.find_data(n).map(|(t, _)| t) == Some(m.tree.into()))
        .count();
        (full, shown, on_right, scene.outputs_of(m.tree))
    };
    let hover_asks = |h: &mut crate::harness::Harness| {
        crate::backend::take_asks();
        h.state.menu_hover(0, Some(0));
        let mut asked: Vec<String> = crate::backend::take_asks()
            .into_iter()
            .map(|(o, _)| o)
            .collect();
        asked.dedup();
        h.state.close_menu();
        asked
    };

    let (full, shown, on_right, outputs) = open(&mut h, (300, 300));
    assert_eq!(shown, full, "away from the edge the whole shadow shows");
    assert_eq!((on_right, outputs), (0, vec![left.clone()]));
    assert_eq!(hover_asks(&mut h), vec!["TEST-1"]);

    let (full, shown, on_right, outputs) = open(&mut h, (1023, 300));
    assert!(
        full.loc.x + full.size.w > 1024,
        "the shadow reaches past TEST-1's right edge: {full:?}"
    );
    assert_eq!(
        shown,
        smithay::utils::Rectangle::new(full.loc, (1024 - full.loc.x, full.size.h).into()),
        "the shadow stops at x = 1024"
    );
    assert_eq!(on_right, 0, "nothing of the menu draws on TEST-2");
    assert_eq!(outputs, vec![left]);
    assert_eq!(hover_asks(&mut h), vec!["TEST-1"]);
}

#[test]
fn an_open_menus_shadow_follows_its_output_when_the_output_grows() {
    let mut h = crate::harness::Harness::new();
    let left = h.output("TEST-1", 1024, 768);
    let right = h.output("TEST-2", 1024, 768);
    h.state.open_desktop_menu((1023, 300));
    h.run_for(400);
    let shadow = h.state.menus[0].shadow;
    let (pos, _) = h.state.scene.coords(shadow).expect("placed");
    let size = h
        .state
        .scene
        .buffer_size(shadow)
        .expect("the shadow is drawn");
    let full = smithay::utils::Rectangle::new(pos, size);
    assert_ne!(h.state.scene.extents(shadow), Some(full), "cut at x = 1024");
    let mode = smithay::output::Mode {
        size: (1280, 768).into(),
        refresh: 60_000,
    };
    left.change_current_state(Some(mode), None, None, None);
    h.state.update_layout();
    assert!(!h.state.menus.is_empty(), "the menu stays open");
    assert_eq!(right.current_location().x, 1280);
    assert_eq!(
        h.state.scene.extents(shadow),
        Some(full),
        "inside the wider TEST-1 the whole shadow shows"
    );
}

#[test]
fn a_key_in_a_menu_asks_only_the_outputs_the_menu_is_on() {
    const KEY_DOWN: u32 = 108;
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    h.output("TEST-2", 1024, 768);
    h.state.open_desktop_menu((300, 300));
    h.run_for(400);
    crate::backend::take_asks();
    h.key(KEY_DOWN, true);
    h.key(KEY_DOWN, false);
    let mut asked: Vec<String> = (crate::backend::take_asks().into_iter())
        .map(|(o, _)| o)
        .collect();
    asked.dedup();
    assert_eq!(asked, ["TEST-1"], "the highlight moves on TEST-1 only");
}

#[test]
fn a_menus_fade_in_steps_on_its_outputs_frames_over_its_time() {
    let mut config = crate::config::Config::default();
    config.effects.menu_animation = crate::config::MenuAnimation::Fade;
    let mut h = crate::harness::Harness::with_config(config);
    h.output("TEST-1", 1024, 768);
    h.output("TEST-2", 1024, 768);
    h.state.open_desktop_menu((300, 300));
    let (tree, opened) = (h.state.menus[0].tree, h.state.menus[0].opened);
    assert_eq!(h.state.menus[0].opening, Some(Opening::Fade));
    let ms = std::time::Duration::from_millis(h.state.config.theme.metrics.menu_fade_ms as u64);
    crate::animclock::step(&mut h.state, opened + ms / 2);
    let half = h.state.scene.opacity(tree).unwrap();
    assert!((half - 0.5).abs() < 1e-3, "half way, half shown: {half}");
    crate::animclock::assert_steps_until(
        &mut h.state,
        crate::animclock::Anim::MenuOpen,
        &["TEST-1"],
        opened + ms / 2,
        opened + ms,
    );
    assert_eq!(
        h.state.scene.opacity(tree),
        Some(1.0),
        "shown whole at its end"
    );
    assert_eq!(h.state.menus[0].opening, None, "the opening ended");
}

#[test]
fn a_menu_fading_in_from_nothing_asks_its_first_frame_on_the_next_turn() {
    let mut config = crate::config::Config::default();
    config.effects.menu_animation = crate::config::MenuAnimation::Fade;
    let mut h = crate::harness::Harness::with_config(config);
    h.output("TEST-1", 1024, 768);
    h.output("TEST-2", 1024, 768);
    h.state.open_desktop_menu((300, 300));
    crate::backend::take_asks();
    h.dispatch();
    assert_eq!(crate::backend::take_asked_outputs(), ["TEST-1"]);
}

#[test]
fn a_row_whose_submenu_is_open_shows_no_tip() {
    let config = crate::config::Config {
        startmenu: vec![
            MenuEntry::item(
                "Folder",
                "folder",
                MenuTarget::Submenu(vec![MenuEntry::spawn("Inside", "folder", "true")]),
            )
            .tipped("Holds a program"),
        ],
        ..Default::default()
    };
    let mut h = crate::harness::Harness::with_config(config);
    h.output("TEST-1", 800, 600);
    let bar = h.state.bars[0].tree;
    h.state.open_start_menu(bar);
    h.state.menu_hover(0, Some(0));
    assert!(
        h.state.tooltip.up_or_waiting(),
        "the closed folder's tip waits"
    );
    h.state.open_submenu(0, 0);
    assert!(
        !h.state.tooltip.up_or_waiting(),
        "opening the folder takes its tip down"
    );
    h.state.menu_hover(1, Some(0));
    h.state.menu_hover(0, Some(0));
    assert!(
        !h.state.tooltip.up_or_waiting(),
        "back on the open folder's row: no tip"
    );
}

#[test]
fn a_start_folder_too_wide_for_columns_scrolls_by_keys_wheel_and_arrows() {
    let programs = (1..=60)
        .map(|i| {
            let label = format!("Test Program Number {i:02} With A Long Name");
            MenuEntry::spawn(&label, "utilities-terminal", "true")
        })
        .collect();
    let config = crate::config::Config {
        startmenu: vec![MenuEntry::item(
            "Folder",
            "folder",
            MenuTarget::Submenu(programs),
        )],
        ..Default::default()
    };
    let mut h = crate::harness::Harness::with_config(config);
    h.output("TEST-1", 800, 300);
    let bar = h.state.bars[0].tree;
    h.state.open_start_menu(bar);
    h.state.open_submenu(0, 0);
    let first = |h: &crate::harness::Harness| h.state.menus[1].layout.scroll.map(|sc| sc.first);
    assert_eq!(first(&h), Some(0), "the folder scrolls in one column");
    h.state.menu_key(crate::keys::KEY_Up);
    let m = &h.state.menus[1];
    assert_eq!(m.hovered, Some(59));
    assert!(
        m.layout.shown(59),
        "Up wraps to the last row and scrolls it into view"
    );
    let bottom = first(&h).unwrap();
    let (x, y) = (m.x + 20, m.y + m.layout.height / 2);
    h.pointer_to(f64::from(x), f64::from(y));
    assert!(h.state.menu_wheel(1, -120, 0.0));
    assert!(first(&h).unwrap() < bottom, "the wheel scrolls it back up");
    let after_wheel = first(&h).unwrap();
    let m = &h.state.menus[1];
    let (x, y) = (m.x + 20, m.y + 1);
    h.state.menu_arrow_hover(1, f64::from(x), f64::from(y));
    assert_eq!(
        first(&h),
        Some(after_wheel - 1),
        "the up arrow scrolls a row"
    );
}

#[test]
fn every_window_menu_and_window_list_row_with_an_arrow_opens_a_submenu() {
    use crate::winmenu::{OpenHereState, TabRows, WindowMenuState};
    let arrows = |items: &[MenuItem]| -> Vec<bool> {
        let arrow = |i: &MenuItem| matches!(i, MenuItem::Entry { submenu: true, .. });
        items.iter().map(arrow).collect()
    };
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let st = WindowMenuState {
        maximized: false,
        minimized: false,
        snapped: false,
        from_taskbar: true,
        can_minimize: true,
        resizable: true,
        on_top: false,
        open_here: OpenHereState::Off,
        mini: false,
        mini_view: true,
        desktops: 2,
        screens: 1,
        sticky: false,
        tabs: Some(TabRows {
            targets: true,
            grouped: false,
        }),
        shade: Some(false),
    };
    let (items, rows) = crate::winmenu::with_recent(crate::winmenu::window_menu(st, None));
    let window = WindowId::next();
    let kind = MenuKind::Window { window, rows };
    (h.state).push_context_menu((10, 10), items.clone(), kind, MenuFrom::Elsewhere);
    let opens: Vec<bool> = (0..items.len())
        .map(|i| h.state.row_opens_submenu(0, i))
        .collect();
    assert_eq!(
        opens,
        arrows(&items),
        "Recent Files, Move to Desktop and Add to Tabs of open submenus"
    );
    h.state.close_menu();

    let titles = ["a".to_string(), "b".to_string()];
    let (items, rows) = crate::taskbar::window_list(&titles, 2, true);
    let kind = MenuKind::WindowList {
        windows: vec![window, WindowId::next()],
        rows,
        button: 0,
    };
    (h.state).push_context_menu((10, 10), items.clone(), kind, MenuFrom::Elsewhere);
    let opens: Vec<bool> = (0..items.len())
        .map(|i| h.state.row_opens_submenu(0, i))
        .collect();
    assert_eq!(
        opens,
        arrows(&items),
        "Recent Files and Move to Desktop open submenus"
    );
}

#[test]
fn a_recent_document_whose_type_icon_the_theme_lacks_falls_back_to_the_generic_one() {
    let dir = crate::harness::scratch().join("documents-icons");
    std::fs::create_dir_all(&dir).unwrap();
    let pdf = dir.join("manual.pdf");
    std::fs::write(&pdf, "").unwrap();
    let xbel = dir.join("recently-used.xbel");
    let mark = format!("<bookmark href=\"file://{}\"></bookmark>", pdf.display());
    std::fs::write(&xbel, format!("<xbel>{mark}</xbel>")).unwrap();
    let config = crate::config::Config::parse("[appearance]\ninterface = \"classic\"\n").unwrap();
    let mut h = crate::harness::Harness::with_config(config);
    h.output("TEST-1", 1920, 1080);
    h.state.recent = crate::recentdocs::RecentDocs::reading(xbel);
    h.state.refresh_recent();
    h.until("the recent files read", |s| {
        !s.recent.current(10).is_empty()
    });
    let (items, _, icons) = h.state.documents_rows(16, false);
    let row = (items.iter())
        .position(|it| matches!(it, crate::startmenu::MenuItem::Entry { label, .. } if label == "manual.pdf"))
        .expect("the PDF's row");
    let names = (icons.from.iter()).find_map(|(r, from, _)| match from {
        RowIcon::Names(names) if *r == row => Some(names.clone()),
        _ => None,
    });
    assert_eq!(
        names,
        Some(vec![
            "application-pdf".to_string(),
            "text-x-generic".to_string()
        ])
    );
}

#[test]
fn a_documents_menu_of_files_on_a_stopped_drive_leaves_file_jobs_their_threads() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    if !crate::harness::in_child_with_mounts(
        "menuview::tests::a_documents_menu_of_files_on_a_stopped_drive_leaves_file_jobs_their_threads",
    ) {
        return;
    }
    let dir = crate::harness::scratch().join("documents-stopped");
    let drive = dir.join("drive");
    let marks: String = (0..=crate::fsjobs::MAX_THREADS)
        .map(|i| {
            let folder = drive.join(i.to_string());
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join("a.txt"), "").unwrap();
            format!(
                "<bookmark href=\"file://{}/a.txt\"></bookmark>\n",
                folder.display()
            )
        })
        .collect();
    let xbel = dir.join("recently-used.xbel");
    std::fs::write(&xbel, format!("<xbel>{marks}</xbel>")).unwrap();
    let config = crate::config::Config::parse("[appearance]\ninterface = \"classic\"\n").unwrap();
    let mut h = crate::harness::Harness::with_config(config);
    h.output("TEST-1", 1024, 768);
    h.state.recent = crate::recentdocs::RecentDocs::reading(xbel);
    crate::fsjobs::setup(&mut h.state);
    crate::recentwatch::setup(&mut h.state);
    h.state.refresh_recent();
    h.until("the recent files", |s| {
        s.recent.current(usize::MAX).len() > crate::fsjobs::MAX_THREADS
    });
    let bar = h.state.bars[0].tree;
    h.state.toggle_start(bar);
    let MenuKind::Entries(entries) = &h.state.menus[0].kind else {
        panic!("a Classic Start menu");
    };
    let row = (entries.iter())
        .position(|e| {
            matches!(e, crate::config::MenuEntry::Item { target, .. }
                if *target == crate::config::MenuTarget::Documents)
        })
        .expect("a Documents row");
    let stopped = crate::harness::StoppedMount::over(&drive);
    h.state.open_submenu(0, row);
    let MenuKind::Documents { paths, .. } = &h.state.menus[1].kind else {
        panic!("the Documents menu");
    };
    let listed = paths.iter().flatten().filter(|p| p.starts_with(&drive));
    assert_eq!(listed.count(), crate::fsjobs::MAX_THREADS + 1);
    crate::recentwatch::follow_recent(&mut h.state);
    let landed = Arc::new(AtomicBool::new(false));
    let lands = landed.clone();
    h.state.spawn_fs_job(move || {
        lands.store(true, Ordering::Release);
        Box::new(|_| {})
    });
    h.until("a file job lands", |_| landed.load(Ordering::Acquire));
    drop(stopped);
}

#[test]
fn a_documents_submenu_narrows_to_the_room_beside_its_parent() {
    let dir = crate::harness::scratch().join("documents-room");
    std::fs::create_dir_all(&dir).unwrap();
    let file = |name: &str| {
        let p = dir.join(name);
        std::fs::write(&p, "").unwrap();
        p
    };
    let xbel = dir.join("recently-used.xbel");
    let write = |paths: &[&std::path::Path]| {
        let marks: String = (paths.iter())
            .map(|p| format!("<bookmark href=\"file://{}\"></bookmark>\n", p.display()))
            .collect();
        std::fs::write(&xbel, format!("<xbel>{marks}</xbel>")).unwrap();
    };
    let long =
        file("a long file name that runs well past what a menu row beside Start can hold.txt");
    let longer =
        file("an even longer file name that runs further still past any menu row beside Start.txt");
    let short = file("s.txt");
    let cases = [
        (960, 540, 200, "bottom", true),
        (960, 540, 200, "right", true),
        (1920, 1080, 100, "bottom", false),
    ];
    for (sw, sh, text, position, cut) in cases {
        write(&[&long]);
        let config = crate::config::Config::parse(&format!(
            "[appearance]\ninterface = \"classic\"\n[accessibility]\ntext_size = {text}\n\
             [taskbar]\nposition = \"{position}\"\n"
        ))
        .unwrap();
        let mut h = crate::harness::Harness::with_config(config);
        h.output("TEST-1", sw, sh);
        h.state.recent = crate::recentdocs::RecentDocs::reading(xbel.clone());
        let bar = h.state.bars[0].tree;
        h.state.toggle_start(bar);
        let MenuKind::Entries(entries) = &h.state.menus[0].kind else {
            panic!("a Classic Start menu");
        };
        let row = (entries.iter())
            .position(|e| {
                matches!(e, crate::config::MenuEntry::Item { target, .. }
                    if *target == crate::config::MenuTarget::Documents)
            })
            .expect("a Documents row");
        h.state.open_submenu(0, row);
        let at = format!("{sw}x{sh} at {text}%, taskbar {position}");
        let menu = |h: &crate::harness::Harness| {
            let m = &h.state.menus[1];
            let labels: Vec<String> = (m.items.iter())
                .filter_map(|it| match it {
                    MenuItem::Entry { label, .. } => Some(label.clone()),
                    _ => None,
                })
                .collect();
            (Rect::new(m.x, m.y, m.layout.width, m.layout.height), labels)
        };
        let start = Rect::new(
            h.state.menus[0].x,
            h.state.menus[0].y,
            h.state.menus[0].layout.width,
            h.state.menus[0].layout.height,
        );
        let usable = h.state.usable_area(None);
        let left = position == "right";
        let beside = |r: Rect| {
            let clear = if left {
                r.right() <= start.x + 8
            } else {
                r.x >= start.right() - 8
            };
            clear && r.x >= usable.x && r.right() <= usable.right()
        };
        let width_of = |p: &std::path::Path| {
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            (h.state.text).measure(&name, false, h.state.config.theme.fonts.size_px)
        };
        let (long_w, longer_w) = (width_of(&long), width_of(&longer));
        let (docs, _) = menu(&h);
        assert!(
            beside(docs),
            "{at}: beside Start {start:?}, not over it: {docs:?}"
        );
        assert_eq!(docs.width < long_w, cut, "{at}: {docs:?}");
        let kept_edge = |r: Rect| {
            if left {
                r.right() == docs.right()
            } else {
                r.x == docs.x
            }
        };

        write(&[&longer, &long]);
        h.state.refresh_recent();
        let (wider, labels) = menu(&h);
        assert!(
            labels.iter().any(|l| l.starts_with("an even longer")),
            "{at}: relisted {labels:?}"
        );
        assert!(beside(wider), "{at}: relisted beside Start: {wider:?}");
        assert!(kept_edge(wider), "{at}: keeps its edge by Start: {wider:?}");
        assert_eq!(wider.width < longer_w, cut, "{at}: {wider:?}");

        write(&[&short]);
        h.state.refresh_recent();
        let (narrower, labels) = menu(&h);
        assert!(
            labels.iter().any(|l| l == "s.txt") && !labels.iter().any(|l| l.starts_with("a")),
            "{at}: relisted {labels:?}"
        );
        assert!(
            narrower.width <= wider.width,
            "{at}: no wider: {narrower:?}"
        );
        assert!(kept_edge(narrower), "{at}: no gap by Start: {narrower:?}");
    }
}

/// Classic Start > Programs > Accessories, Accessories (depth 2) listing Notepad alone.
pub(crate) fn accessories_cascade() -> crate::harness::Harness {
    accessories_cascade_with("reprise-notepad.desktop")
}

pub(crate) fn accessories_cascade_with(id: &str) -> crate::harness::Harness {
    let config = crate::config::Config::parse("[appearance]\ninterface = \"classic\"\n").unwrap();
    let mut h = crate::harness::Harness::with_config(config);
    h.output("TEST-1", 1024, 768);
    h.state.app_index = vec![AppEntry {
        plain_name: None,
        name: "Notepad".into(),
        exec_line: "reprise-notepad".into(),
        terminal: false,
        id: id.parse().unwrap(),
        icon: None,
        startup_wm_class: None,
        categories: vec!["Utility".into()],
        mime_types: Vec::new(),
        shown: true,
        path: None,
        actions: Vec::new(),
        dbus_activatable: false,
        origin: None,
        added_from: None,
    }];
    let bar = h.state.bars[0].tree;
    h.state.toggle_start(bar);
    let MenuKind::Entries(entries) = &h.state.menus[0].kind else {
        panic!("a Classic Start menu");
    };
    let programs = (entries.iter())
        .position(|e| {
            matches!(
                e,
                MenuEntry::Item {
                    target: MenuTarget::Programs,
                    ..
                }
            )
        })
        .expect("a Programs row");
    h.state.open_submenu(0, programs);
    h.state.open_submenu(1, 0);
    assert!(
        matches!(&h.state.menus[2].kind, MenuKind::Programs(apps) if apps.iter().count() == 1),
        "Accessories lists Notepad"
    );
    h
}

#[test]
fn a_greyed_uninstall_says_why_under_the_pointer_on_a_click_and_to_a_screen_reader() {
    use crate::startmenu::{Uninstall, no_packagekit_tip};
    let mut h = accessories_cascade();
    let id = h.state.app_index[0].id.clone();
    h.state.app_uninstall.insert(id, Uninstall::Greyed);
    assert!(h.state.open_row_menu(2, 0, (300, 300)));
    let m = &h.state.menus[3];
    let row = m.items.iter().position(|i| match i {
        MenuItem::Entry { label, .. } => label == "Uninstall...",
        _ => false,
    });
    let r = m.layout.rows[row.expect("an Uninstall row")];
    let (x, y) = (m.x + r.x + r.width / 2, m.y + r.y + r.height / 2);
    let first = m.y + m.layout.rows[0].y + 2;
    let why = no_packagekit_tip();
    let tree = h.state.menus_access().unwrap();
    assert!((tree.nodes()).any(|(_, n)| n.description() == Some(why.as_str())));

    h.pointer_to(f64::from(x), f64::from(y));
    assert_eq!(h.state.tooltip.info_shown(), None, "the pointer just came");
    h.run_for(1000);
    assert_eq!(h.state.tooltip.info_shown(), Some(why.as_str()));

    h.pointer_to(f64::from(x), f64::from(first));
    assert_eq!(h.state.tooltip.info_shown(), None);
    h.pointer_to(f64::from(x), f64::from(y));
    h.button(crate::input::BTN_LEFT, true);
    h.button(crate::input::BTN_LEFT, false);
    assert_eq!(h.state.tooltip.info_shown(), Some(why.as_str()), "at once");
    assert_eq!(h.state.menus.len(), 4, "the menu stays");
}

#[test]
fn a_program_rows_menu_opens_over_the_cascade_and_leaves_it_open() {
    crate::spawn::record();
    let mut h = accessories_cascade();
    let m = &h.state.menus[2];
    h.pointer_to(f64::from(m.x + 20), f64::from(m.y + 8));
    h.state.menu_row_press(2, Some(0), crate::input::BTN_RIGHT);
    assert_eq!(
        h.state.menus.len(),
        4,
        "Start, Programs, Accessories and the program's menu"
    );
    assert_eq!(h.state.menus[3].parent_row, Some(0));
    assert!(matches!(h.state.menus[3].kind, MenuKind::StartPanel { .. }));

    h.state.menu_key(keys::KEY_Escape);
    assert_eq!(h.state.menus.len(), 3, "Esc closes the program's menu only");
    assert_eq!(
        h.state.menus[2].hovered,
        Some(0),
        "the keys stay on its row"
    );

    h.state.menu_key(keys::KEY_Menu);
    assert_eq!(
        h.state.menus.len(),
        4,
        "the Menu key opens it over the cascade"
    );
    assert_eq!(h.state.menus[3].parent_row, Some(0));
    h.state.menu_key(keys::KEY_Escape);

    h.state.menu_row_press(2, Some(0), crate::input::BTN_RIGHT);
    let MenuKind::StartPanel { rows } = &h.state.menus[3].kind else {
        panic!("the program's menu");
    };
    let pin = (rows.iter())
        .position(|r| matches!(r, Some(crate::startmenu::StartRow::PinStart(_))))
        .expect("Pin to Start Menu");
    h.state.menu_activate(3, pin);
    assert_eq!(h.state.menus.len(), 3, "a pin leaves the cascade open");
    let notepad = "reprise-notepad.desktop".parse().unwrap();
    assert!(h.state.launches.is_pinned(&notepad));

    h.state.menu_row_press(2, Some(0), crate::input::BTN_RIGHT);
    let MenuKind::StartPanel { rows } = &h.state.menus[3].kind else {
        panic!("the program's menu");
    };
    let open = (rows.iter())
        .position(|r| matches!(r, Some(crate::startmenu::StartRow::Open(_))))
        .expect("Open");
    h.state.menu_activate(3, open);
    assert!(h.state.menus.is_empty(), "Open closes every menu");
}

/// On screen.
fn row_middle(h: &crate::harness::Harness, depth: usize, row: usize) -> (f64, f64) {
    let m = &h.state.menus[depth];
    let r = m.layout.rows[row];
    let (x, y) = (m.x + m.shift.0 + r.x, m.y + m.shift.1 + r.y);
    (f64::from(x + r.width / 2), f64::from(y + r.height / 2))
}

#[test]
fn a_click_on_a_folder_whose_submenu_the_hover_opened_keeps_it_open_and_gives_it_the_keys() {
    let mut h = accessories_cascade();
    let programs = h.state.menus[1]
        .parent_row
        .expect("Programs hangs off a row");
    h.state.close_menus_above(1);
    let (x, y) = row_middle(&h, 1, 0);
    h.pointer_to(x, y);
    h.until("the hover opens Accessories", |s| s.menus.len() == 3);
    h.click(x, y);
    assert_eq!(h.state.menus.len(), 3, "Accessories stays open");
    assert_eq!(h.state.menus[2].parent_row, Some(0));
    h.state.menu_key(keys::KEY_Down);
    assert_eq!(h.state.menus[2].hovered, Some(0), "Down lights Notepad");

    let (x, y) = row_middle(&h, 0, programs);
    h.click(x, y);
    assert_eq!(
        h.state.menus.len(),
        2,
        "Programs stays, Accessories under it closes"
    );
    assert_eq!(h.state.menus[1].parent_row, Some(programs));

    h.state.close_menus_above(1);
    let (x, y) = row_middle(&h, 1, 0);
    h.click(x, y);
    assert_eq!(h.state.menus.len(), 3, "a click opens a closed folder");
}

#[test]
fn a_cascade_keeps_the_rows_its_open_submenus_hang_off_lit() {
    let mut h = accessories_cascade();
    let programs = h.state.menus[1]
        .parent_row
        .expect("Programs hangs off a row");
    let (x, y) = row_middle(&h, 0, programs);
    h.pointer_to(x, y);
    let m = &h.state.menus[0];
    h.pointer_to(f64::from(m.x + m.shift.0 + 1), y);
    assert_eq!(
        h.state.menus[0].hovered, None,
        "the menu's frame lights no row"
    );

    let (x, y) = row_middle(&h, 2, 0);
    h.pointer_to(x, y);
    let lit: Vec<_> = h.state.menus.iter().map(|m| m.hovered).collect();
    assert_eq!(
        lit,
        [Some(programs), Some(0), Some(0)],
        "Programs, Accessories and Notepad are lit"
    );

    h.pointer_to(1000.0, 700.0);
    let lit: Vec<_> = h.state.menus.iter().map(|m| m.hovered).collect();
    assert_eq!(
        lit,
        [Some(programs), Some(0), None],
        "off the menus, Programs and Accessories stay lit"
    );
}

#[test]
fn a_lead_row_goes_dark_when_a_pending_close_shuts_its_submenu_after_the_pointer_left() {
    let mut h = accessories_cascade();
    let MenuKind::Entries(entries) = &h.state.menus[0].kind else {
        panic!("a Classic Start menu");
    };
    let plain = (entries.iter())
        .position(|e| {
            matches!(
                e,
                MenuEntry::Item {
                    target: MenuTarget::Action(_),
                    ..
                }
            )
        })
        .expect("a row that opens no submenu");
    let (x, y) = row_middle(&h, 0, plain);
    h.pointer_to(x, y);
    h.pointer_to(1000.0, 700.0);
    assert_eq!(h.state.menus[0].hovered, None, "Programs is not relit");

    h.run_for(400);
    assert_eq!(h.state.menus.len(), 1, "the pending close shut Programs");
    assert_eq!(h.state.menus[0].hovered, None, "no row of Start is lit");
}

#[test]
fn resting_on_a_submenus_frame_keeps_it_open_with_its_lead_row_lit() {
    let mut h = accessories_cascade();
    let programs = h.state.menus[1]
        .parent_row
        .expect("Programs hangs off a row");
    let MenuKind::Entries(entries) = &h.state.menus[0].kind else {
        panic!("a Classic Start menu");
    };
    let plain = (entries.iter())
        .position(|e| {
            matches!(
                e,
                MenuEntry::Item {
                    target: MenuTarget::Action(_),
                    ..
                }
            )
        })
        .expect("a row that opens no submenu");
    let (x, y) = row_middle(&h, 0, plain);
    h.pointer_to(x, y);
    let (_, y) = row_middle(&h, 1, 0);
    let m = &h.state.menus[1];
    h.pointer_to(f64::from(m.x + m.shift.0 + 1), y);
    assert_eq!(h.state.menus[1].hovered, None, "the frame lights no row");

    h.run_for(400);
    assert_eq!(h.state.menus.len(), 3, "Programs and Accessories stay open");
    assert_eq!(
        h.state.menus[0].hovered,
        Some(programs),
        "Programs stays lit"
    );
}

/// An Unpin waits for the Pin before it, so the Pin's scan never lands last and brings the unpinned
/// button back.
#[test]
fn quick_launch_pins_and_unpins_land_in_the_order_asked() {
    if !crate::harness::in_child(
        "menuview::tests::quick_launch_pins_and_unpins_land_in_the_order_asked",
    ) {
        return;
    }
    let apps = reprisefs::apps::user_applications_dir().expect("a data home");
    std::fs::create_dir_all(&apps).expect("mkdir");
    for name in ["Writer", "Paint"] {
        let text = format!("[Desktop Entry]\nType=Application\nName={name}\nExec=x %f\n");
        std::fs::write(apps.join(format!("{}.desktop", name.to_lowercase())), text).expect("write");
    }
    let id = |s: &str| -> reprisefs::apps::DesktopId { s.parse().expect("an id") };
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    h.state
        .quick_add(vec![apps.join("paint.desktop")], None, Vec::new());
    let paint = h.state.quick_file_of(&id("paint.desktop")).expect("pinned");
    let paint_file = reprisefs::quicklaunch::dir()
        .expect("a config home")
        .join(&paint);

    crate::fsjobs::setup(&mut h.state);
    let (go, gate) = std::sync::mpsc::channel::<()>();
    drop(super::activate::QUICK_JOBS.send(move || gate.recv().is_ok()));
    h.state
        .quick_add(vec![apps.join("writer.desktop")], None, Vec::new());
    h.state.quick_remove(&paint);
    h.wait_out(200);
    assert!(
        paint_file.exists(),
        "the Unpin waits for the Quick Launch work asked before it"
    );
    drop(go);
    h.until("the Unpin lands", |s| {
        s.quick_file_of(&id("paint.desktop")).is_none()
    });
    assert!(
        h.state.quick_file_of(&id("writer.desktop")).is_some(),
        "the Pin landed first"
    );
}

#[test]
fn an_open_menu_widens_to_its_labels_in_place_when_the_face_changes() {
    reprisekit::pins::fonts();
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    h.state.open_desktop_menu((300, 300));
    let (narrow, at) = (
        h.state.menus[0].layout.clone(),
        (h.state.menus[0].x, h.state.menus[0].y),
    );
    let mut cfg = h.state.config.clone();
    cfg.theme.fonts.family = vec!["DejaVu Sans".into()];
    crate::configwatch::reload(&mut h.state, cfg);
    let m = &h.state.menus[0];
    let theme = h.state.menu_theme(m.skin, 1);
    let wanted = MenuStyle::context_for(&theme, &m.items).at_scale(1).fit(
        &h.state.text,
        &m.items,
        theme.fonts.size_px,
        1024,
    );
    assert!(
        wanted.width > narrow.width,
        "DejaVu Sans runs wider than Tahoma"
    );
    assert_eq!(
        m.layout.width, wanted.width,
        "the menu is as wide as its longest label"
    );
    assert_eq!(m.layout.height, narrow.height, "the rows stay");
    assert_eq!((m.x, m.y), at, "the menu stays where it opened");
}

#[test]
fn a_menu_widened_by_a_face_change_stays_inside_the_usable_area() {
    reprisekit::pins::fonts();
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    h.state.open_desktop_menu((1023, 300));
    let narrow = h.state.menus[0].layout.width;
    let mut cfg = h.state.config.clone();
    cfg.theme.fonts.family = vec!["DejaVu Sans".into()];
    crate::configwatch::reload(&mut h.state, cfg);
    let m = &h.state.menus[0];
    assert!(
        m.layout.width > narrow,
        "DejaVu Sans runs wider than Tahoma"
    );
    let usable = h.state.usable_area(Some(&m.output));
    assert_eq!(
        m.x + m.layout.width,
        usable.right(),
        "its right edge on the output's"
    );
    let (pos, _) = h.state.scene.coords(m.buffer).expect("placed");
    assert_eq!(pos.x, m.x, "drawn where it stands");
}

#[test]
fn a_submenu_goes_beside_its_widened_parent_when_the_face_changes() {
    reprisekit::pins::fonts();
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    h.state.open_desktop_menu((300, 300));
    assert!(
        h.state.row_opens_submenu(0, 0),
        "Arrange Icons By opens one"
    );
    h.state.open_submenu(0, 0);
    assert_eq!(h.state.menus.len(), 2);
    let (parent_right, was) = (
        h.state.menus[0].x + h.state.menus[0].layout.width,
        h.state.menus[1].x,
    );
    let mut cfg = h.state.config.clone();
    cfg.theme.fonts.family = vec!["DejaVu Sans".into()];
    crate::configwatch::reload(&mut h.state, cfg);
    let (parent, sub) = (&h.state.menus[0], &h.state.menus[1]);
    assert!(
        parent.x + parent.layout.width > parent_right,
        "the parent widened"
    );
    let usable = h.state.usable_area(Some(&sub.output));
    let beside = super::submenu::place_beside(parent, 0, &sub.layout, usable, sub.skin);
    assert_eq!(
        Some((sub.x, sub.y)),
        beside,
        "beside the parent's row as it stands now"
    );
    assert!(sub.x > was, "moved right with the parent's edge");
}

#[test]
fn a_documents_menu_standing_left_keeps_its_right_edge_when_the_face_changes() {
    reprisekit::pins::fonts();
    let mut h = crate::harness::Harness::new();
    let output = h.output("TEST-1", 1024, 768);
    let items: Vec<MenuItem> = ["a quarterly report.txt", "notes from the meeting.txt"]
        .map(MenuItem::entry)
        .to_vec();
    let theme = h.state.menu_theme(Skin::Theme, 1);
    let style = MenuStyle::context_for(&theme, &items).fit(
        &h.state.text,
        &items,
        theme.fonts.size_px,
        1024,
    );
    let layout = MenuLayout::compute_styled(&style, &items, usize::MAX);
    let n = items.len();
    let kind = MenuKind::Documents {
        paths: vec![None; n],
        tips: vec![None; n],
        dirs: false,
        icon_px: 16,
        widest: None,
        grows_left: true,
        clears: false,
    };
    let right = 600 + layout.width;
    h.state.push_menu(
        0,
        (600, 200),
        layout,
        items,
        output,
        kind,
        MenuFrom::Elsewhere,
    );
    let narrow = h.state.menus[0].layout.width;
    let mut cfg = h.state.config.clone();
    cfg.theme.fonts.family = vec!["DejaVu Sans".into()];
    crate::configwatch::reload(&mut h.state, cfg);
    let m = &h.state.menus[0];
    assert!(
        m.layout.width > narrow,
        "DejaVu Sans runs wider than Tahoma"
    );
    assert_eq!(m.x + m.layout.width, right, "its right edge stays");
    assert_eq!(m.y, 200);
}

#[test]
fn an_open_menu_moves_up_with_a_usable_area_whose_bottom_moved_up() {
    let mut h = crate::harness::Harness::new();
    let output = h.output("TEST-1", 1024, 768);
    h.state.open_desktop_menu((300, 700));
    let m = &h.state.menus[0];
    let height = m.layout.height;
    assert!(
        m.y + height > 520,
        "the menu reaches below the smaller mode's bottom"
    );
    let mode = smithay::output::Mode {
        size: (1024, 600).into(),
        refresh: 60_000,
    };
    output.change_current_state(Some(mode), None, None, None);
    h.state.update_layout();
    let m = &h.state.menus[0];
    let usable = h.state.usable_area(Some(&output));
    assert!(
        m.y + height <= usable.bottom(),
        "the whole menu above the bottom"
    );
    let (pos, _) = h.state.scene.coords(m.buffer).expect("placed");
    assert_eq!(pos.y, m.y, "drawn where it stands");
}

fn fading(menu_animation: &str, reduce_motion: bool) -> crate::harness::Harness {
    let config = crate::config::Config::parse(&format!(
        "[effects]\nmenu_animation = \"{menu_animation}\"\nreduce_motion = {reduce_motion}\n"
    ))
    .unwrap();
    let mut h = crate::harness::Harness::with_config(config);
    h.output("TEST-1", 1024, 768);
    h.output("TEST-2", 1024, 768);
    crate::animclock::hold_clock_at(Instant::now() + std::time::Duration::from_secs(60));
    h
}

fn settle(h: &mut crate::harness::Harness) {
    crate::animclock::step(
        &mut h.state,
        crate::animclock::now() + std::time::Duration::from_secs(1),
    );
}

const CLOSE_FADE: std::time::Duration = std::time::Duration::from_millis(100);

#[test]
fn a_closed_menu_takes_no_input_and_fades_out_on_its_output_then_goes() {
    for style in ["fade", "slide"] {
        let mut h = fading(style, false);
        h.state.open_desktop_menu((300, 300));
        let tree = h.state.menus[0].tree;
        settle(&mut h);
        let closed = crate::animclock::now();
        assert!(matches!(
            h.state.scene_hit((310.0, 310.0).into()),
            crate::input::Hit::Menu { .. }
        ));
        h.state.close_menu();
        assert!(
            h.state.menus.is_empty(),
            "{style}: the stack is empty at once"
        );
        assert_eq!(h.state.popup_fades.leaving(), [tree], "{style}");
        assert!(
            !matches!(
                h.state.scene_hit((310.0, 310.0).into()),
                crate::input::Hit::Menu { .. }
            ),
            "{style}: a click on it goes to what is under it"
        );
        crate::animclock::step(&mut h.state, closed + CLOSE_FADE / 2);
        let half = h.state.scene.opacity(tree).unwrap();
        assert!(
            (half - 0.5).abs() < 0.02,
            "{style}: half way, half shown: {half}"
        );
        crate::animclock::assert_steps_until(
            &mut h.state,
            crate::animclock::Anim::PopupFade,
            &["TEST-1"],
            closed + CLOSE_FADE / 2,
            closed + CLOSE_FADE + std::time::Duration::from_millis(1),
        );
        assert_eq!(
            h.state.scene.opacity(tree),
            None,
            "{style}: gone at its end"
        );
        assert!(h.state.popup_fades.leaving().is_empty());
    }
}

#[test]
fn the_log_off_box_greys_the_screen_without_the_menu_that_opened_it() {
    let mut h = fading("fade", false);
    h.state.open_desktop_menu((300, 300));
    let tree = h.state.menus[0].tree;
    settle(&mut h);
    h.state.close_menu();
    h.state.run_action(&crate::config::Action::LogOff, 0);
    assert_eq!(h.state.dialogs.views.len(), 1, "the Log Off box");
    assert!(h.state.popup_fades.leaving().is_empty());
    assert_eq!(h.state.scene.opacity(tree), None, "the closed menu is gone");
}

#[test]
fn a_menu_opened_again_during_its_fade_out_fades_back_in_from_where_it_got() {
    let mut h = fading("slide", false);
    h.state.open_desktop_menu((300, 300));
    let old = h.state.menus[0].tree;
    settle(&mut h);
    let closed = crate::animclock::now();
    h.state.close_menu();
    crate::animclock::step(&mut h.state, closed + CLOSE_FADE / 2);
    let at = h.state.scene.opacity(old).unwrap();
    h.state.open_desktop_menu((300, 300));
    assert_eq!(h.state.scene.opacity(old), None, "the fading tree gave way");
    assert!(h.state.popup_fades.leaving().is_empty());
    let m = &h.state.menus[0];
    assert_eq!(
        m.opening,
        Some(Opening::Fade),
        "it fades back in, not unrolls"
    );
    let now = h.state.scene.opacity(m.tree).unwrap();
    assert!((now - at).abs() < 0.02, "it starts at {at}, got {now}");
    let tree = m.tree;
    settle(&mut h);
    assert_eq!(h.state.scene.opacity(tree), Some(1.0));
}

#[test]
fn a_menu_closed_during_its_fade_in_fades_out_from_where_it_got() {
    let mut h = fading("fade", false);
    h.state.open_desktop_menu((300, 300));
    let (tree, opened) = (h.state.menus[0].tree, h.state.menus[0].opened);
    crate::animclock::step(&mut h.state, opened + std::time::Duration::from_millis(75));
    h.state.close_menu();
    let at = h.state.scene.opacity(tree).unwrap();
    assert!((at - 0.5).abs() < 0.02, "half shown when it closed: {at}");
    crate::animclock::step(&mut h.state, crate::animclock::now() + CLOSE_FADE / 4);
    let now = h.state.scene.opacity(tree).unwrap();
    assert!(now < at, "it only fades out: {now}");
}

#[test]
fn a_submenu_closing_under_its_open_parent_fades_alone() {
    let mut h = fading("fade", false);
    let programs = vec![MenuEntry::spawn(
        "Test Program",
        "utilities-terminal",
        "true",
    )];
    h.state.config.startmenu = vec![MenuEntry::item(
        "Folder",
        "folder",
        MenuTarget::Submenu(programs),
    )];
    let bar = h.state.bars[0].tree;
    h.state.open_start_menu(bar);
    h.state.open_submenu(0, 0);
    settle(&mut h);
    let (parent, sub) = (h.state.menus[0].tree, h.state.menus[1].tree);
    h.state.close_menus_above(0);
    assert_eq!(h.state.popup_fades.leaving(), [sub]);
    settle(&mut h);
    assert_eq!(
        h.state.scene.opacity(parent),
        Some(1.0),
        "the parent stays whole"
    );
    h.state.open_submenu(0, 0);
    settle(&mut h);
    let sub = h.state.menus[1].tree;
    h.state.close_menu();
    assert_eq!(
        h.state.popup_fades.leaving(),
        [parent, sub],
        "the whole stack fades together"
    );
}

#[test]
fn without_menu_animation_or_under_reduce_motion_a_closed_menu_goes_at_once() {
    for (style, reduce) in [("none", false), ("fade", true)] {
        let mut h = fading(style, reduce);
        h.state.open_desktop_menu((300, 300));
        let tree = h.state.menus[0].tree;
        h.state.close_menu();
        assert_eq!(h.state.scene.opacity(tree), None, "{style} {reduce}");
        assert!(
            !h.state
                .anim_clock
                .running(crate::animclock::Anim::PopupFade)
        );
    }
}

#[test]
fn a_menu_closed_mid_unroll_fades_from_how_far_it_unrolled() {
    let mut h = fading("slide", false);
    h.state.open_desktop_menu((300, 300));
    let (old, opened) = (h.state.menus[0].tree, h.state.menus[0].opened);
    crate::animclock::pass(45);
    let ms = h.state.config.theme.metrics.menu_fade_ms as f32;
    let t = crate::popupfade::progress(opened, crate::animclock::now(), ms);
    h.state.close_menu();
    let at = h.state.scene.opacity(old).unwrap();
    assert!(
        at > 0.2 && at <= t + 0.02,
        "it fades from its unroll, {t}, not whole: {at}"
    );
    h.state.open_desktop_menu((300, 300));
    let now = h.state.scene.opacity(h.state.menus[0].tree).unwrap();
    assert!(
        now <= at + 0.02,
        "the reopen starts no fuller than shown: {now}"
    );
}

#[test]
fn a_menu_fading_on_an_output_that_goes_goes_with_it() {
    let mut h = fading("fade", false);
    h.state.open_desktop_menu((300, 300));
    let (tree, one) = (h.state.menus[0].tree, h.state.menus[0].output.clone());
    settle(&mut h);
    h.state.close_menu();
    h.state.output_removed(&one);
    assert!(h.state.popup_fades.leaving().is_empty());
    assert_eq!(h.state.scene.opacity(tree), None);
}

#[test]
fn a_reload_that_turns_menu_animation_off_ends_a_fade_at_once() {
    let mut h = fading("fade", false);
    h.state.open_desktop_menu((300, 300));
    let tree = h.state.menus[0].tree;
    settle(&mut h);
    h.state.close_menu();
    assert_eq!(h.state.popup_fades.leaving(), [tree]);
    let off = crate::config::Config::parse("[effects]\nmenu_animation = \"none\"\n").unwrap();
    crate::configwatch::reload(&mut h.state, off);
    assert!(h.state.popup_fades.leaving().is_empty());
    assert_eq!(h.state.scene.opacity(tree), None);
}

#[test]
fn control_panel_lists_settings_pages_among_the_programs_while_settings_is_installed() {
    let app = |file: &str, name: &str| {
        let id = reprisefs::apps::DesktopId::from_file_name(file).unwrap();
        let text = format!(
            "[Desktop Entry]\nType=Application\nName={name}\nExec={}\nIcon=preferences-system\nCategories=Settings;\n",
            id.stem()
        );
        reprisefs::apps::parse_desktop(&text, &id).unwrap()
    };
    let index = [
        app("reprise-datetime.desktop", "Date and Time"),
        app("org.example.Mouse.desktop", "Mouse"),
        app("reprise-settings.desktop", "Reprise Settings"),
    ];
    let menu = super::submenu::control_panel_rows(&index, None);
    let names: Vec<&str> = menu.iter().map(|(_, name)| name).collect();
    assert_eq!(
        names,
        [
            "Appearance",
            "Background",
            "Date and Time",
            "Display",
            "Fonts and Icons",
            "Keyboard",
            "Mouse",
            "Region and Language",
            "Reprise Settings",
            "Text and Keys",
        ]
    );
    let display = menu.get(3).unwrap();
    assert_eq!(
        reprisefs::apps::launch_argv(display, "").unwrap(),
        ["reprise-settings", "--page=display"]
    );
    assert_eq!(display.icon.as_deref(), Some("preferences-desktop-display"));
    assert_eq!(
        display.id, index[2].id,
        "a page row carries reprise-settings.desktop's id"
    );
    assert!(menu.program(3).is_none(), "a page row is no program");
    assert_eq!(
        menu.program(2).map(|a| a.name.as_str()),
        Some("Date and Time")
    );
    let mouse = menu.get(6).unwrap();
    assert_eq!(
        mouse.exec_line, "reprise-settings --page=mouse",
        "the Mouse page row stands in for the program named Mouse"
    );

    assert_eq!(menu.page(6), Some("control-panel-mouse"));
    assert_eq!(menu.page(2), None, "a program is no page");

    let without = super::submenu::control_panel_rows(&index[..2], None);
    let names: Vec<&str> = without.iter().map(|(_, name)| name).collect();
    assert_eq!(names, ["Date and Time", "Mouse"], "no Settings, no pages");

    let shown = ["control-panel-display".to_string()];
    let menu = super::submenu::control_panel_rows(&index, Some(&shown));
    let names: Vec<&str> = menu.iter().map(|(_, name)| name).collect();
    assert_eq!(
        names,
        ["Date and Time", "Display", "Reprise Settings"],
        "only the pages shown; hidden Mouse still keeps the program named Mouse out"
    );
    assert_eq!(menu.page(1), Some("control-panel-display"));
    assert_eq!(menu.page(2), None, "a program");
}

#[test]
fn control_panel_lists_another_program_of_a_reprise_name_after_it_with_their_makers() {
    let app = |file: &str| {
        let id = reprisefs::apps::DesktopId::from_file_name(file).unwrap();
        let text = format!(
            "[Desktop Entry]\nType=Application\nName=Date and Time\nExec={}\nCategories=Settings;\n",
            id.stem()
        );
        reprisefs::apps::parse_desktop(&text, &id).unwrap()
    };
    let index = [
        app("reprise-datetime.desktop"),
        app("org.example.Clock.desktop"),
    ];
    let menu = super::submenu::control_panel_rows(&index, None);
    let names: Vec<&str> = menu.iter().map(|(_, name)| name).collect();
    assert_eq!(
        names,
        ["Date and Time (Reprise)", "Date and Time (Example)"]
    );
}

const KEY_E: u32 = 18;
const KEY_R: u32 = 19;
const KEY_A: u32 = 30;
const KEY_L: u32 = 38;
const KEY_K: u32 = 37;
const KEY_U: u32 = 22;
const KEY_C: u32 = 46;
const KEY_T: u32 = 20;
const KEY_O: u32 = 24;
const KEY_P: u32 = 25;
const KEY_APOSTROPHE: u32 = 40;
const KEY_LEFTSHIFT: u32 = 42;
const KEY_Z: u32 = 44;
const KEY_N: u32 = 49;
const KEY_LEFTALT: u32 = 56;

/// With no programs.
fn classic_start_from_keys_with(config: &str) -> crate::harness::Harness {
    let text = format!("[appearance]\ninterface = \"classic\"\n{config}");
    let mut h = crate::harness::Harness::with_config(crate::config::Config::parse(&text).unwrap());
    h.output("TEST-1", 1024, 768);
    h.pointer_to(512.0, 400.0);
    h.state.toggle_start_from_keys();
    h.dispatch();
    assert_eq!(h.state.menus.len(), 1, "Classic Start is open");
    h
}

fn classic_start_from_keys() -> crate::harness::Harness {
    classic_start_from_keys_with("")
}

fn tap(h: &mut crate::harness::Harness, code: u32) {
    h.key(code, true);
    h.key(code, false);
}

fn launcher_query(h: &crate::harness::Harness) -> Option<String> {
    (h.state.launcher.as_ref()).map(|v| v.model.query().to_string())
}

#[test]
fn a_letter_no_classic_start_row_takes_opens_the_launcher_with_it_typed() {
    let mut h = classic_start_from_keys();
    h.key(KEY_LEFTSHIFT, true);
    tap(&mut h, KEY_T);
    h.key(KEY_LEFTSHIFT, false);
    assert!(h.state.menus.is_empty(), "Start closes");
    tap(&mut h, KEY_E);
    assert_eq!(launcher_query(&h).as_deref(), Some("Te"));
}

#[test]
fn keys_from_classic_start_wait_in_order_for_the_input_methods_grab() {
    let mut h = classic_start_from_keys_with("[keyboard]\nlayout = \"us\"\nvariant = \"intl\"\n");
    let mut m = h.connect();
    m.input_method();
    h.roundtrip(&mut m);
    tap(&mut h, KEY_APOSTROPHE);
    tap(&mut h, KEY_E);
    h.roundtrip(&mut m);
    assert!(h.state.menus.is_empty(), "the dead key closes Start");
    assert!(
        m.side.ims[0].active(),
        "the input method serves the launcher"
    );
    m.grab_keyboard(0);
    h.roundtrip(&mut m);
    h.roundtrip(&mut m);
    assert_eq!(
        m.side.ims[0].grab_keys,
        [
            (KEY_APOSTROPHE, true),
            (KEY_APOSTROPHE, false),
            (KEY_E, true),
            (KEY_E, false)
        ],
        "the grab hears the dead key and the letter typed before it came, in order"
    );
    assert_eq!(launcher_query(&h).as_deref(), Some(""), "until it commits");
}

#[test]
fn keys_from_classic_start_with_an_input_method_that_never_grabs_are_typed_in_order() {
    let mut h = classic_start_from_keys();
    let mut m = h.connect();
    m.input_method();
    h.roundtrip(&mut m);
    tap(&mut h, KEY_N);
    tap(&mut h, KEY_O);
    assert_eq!(
        launcher_query(&h).as_deref(),
        Some(""),
        "the keys wait for a grab"
    );
    h.run_for(300);
    assert_eq!(launcher_query(&h).as_deref(), Some("no"), "and none came");
}

#[test]
fn a_letter_in_classic_start_during_a_drag_leaves_start_open() {
    let mut h = classic_start_from_keys();
    h.state.interaction = crate::input::Interaction::StartRowDrag {
        x0: 512.0,
        y0: 400.0,
        started: true,
    };
    tap(&mut h, KEY_Z);
    assert_eq!(h.state.menus.len(), 1, "Start stays open under the drag");
    assert_eq!(launcher_query(&h), None);
}

#[test]
fn a_letter_in_a_menu_outside_start_opens_no_launcher() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    h.state.open_desktop_menu((300, 300));
    tap(&mut h, KEY_Z);
    assert_eq!(h.state.menus.len(), 1, "the desktop menu stays open");
    assert_eq!(launcher_query(&h), None);
}

#[test]
fn an_access_key_in_classic_start_runs_its_row_and_a_folder_passes_other_letters_on() {
    let mut h = classic_start_from_keys();
    tap(&mut h, KEY_P);
    assert_eq!(h.state.menus.len(), 2, "P opens Programs");
    assert_eq!(launcher_query(&h), None);
    h.key(KEY_LEFTALT, true);
    tap(&mut h, KEY_Z);
    h.key(KEY_LEFTALT, false);
    assert_eq!(launcher_query(&h), None, "Alt+Z is no search");
    h.state.set_menu_hover(1, None);
    tap(&mut h, KEY_R);
    assert_eq!(
        h.state.menus.len(),
        2,
        "Start's R under Programs with no lit row stays put"
    );
    assert_eq!(launcher_query(&h), None);
    tap(&mut h, KEY_Z);
    assert!(h.state.menus.is_empty());
    assert_eq!(
        launcher_query(&h).as_deref(),
        Some("rz"),
        "the R Start kept leads the search; Alt+Z ended the word before it"
    );
}

/// With no programs.
fn blue_start_from_keys() -> crate::harness::Harness {
    let config = crate::config::Config::parse("[appearance]\ninterface = \"blue\"\n").unwrap();
    let mut h = crate::harness::Harness::with_config(config);
    h.output("TEST-1", 1024, 768);
    h.pointer_to(512.0, 400.0);
    h.state.toggle_start_from_keys();
    h.dispatch();
    assert!(h.state.start_panel.is_some(), "Blue Start is open");
    h
}

#[test]
fn a_letter_no_blue_start_row_takes_opens_the_launcher_with_it_typed() {
    let mut h = blue_start_from_keys();
    h.key(KEY_LEFTSHIFT, true);
    tap(&mut h, KEY_Z);
    h.key(KEY_LEFTSHIFT, false);
    assert!(h.state.start_panel.is_none(), "Start closes");
    tap(&mut h, KEY_E);
    assert_eq!(launcher_query(&h).as_deref(), Some("Ze"));
}

#[test]
fn an_access_key_in_blue_start_runs_its_row_and_its_menu_passes_other_letters_on() {
    let mut h = blue_start_from_keys();
    h.key(KEY_LEFTALT, true);
    tap(&mut h, KEY_Z);
    h.key(KEY_LEFTALT, false);
    assert_eq!(launcher_query(&h), None, "Alt+Z is no search");
    tap(&mut h, KEY_A);
    assert_eq!(h.state.menus.len(), 1, "A opens All Programs");
    assert_eq!(launcher_query(&h), None);
    h.state.set_menu_hover(0, None);
    tap(&mut h, KEY_C);
    assert!(
        h.state.start_panel.is_some() && launcher_query(&h).is_none(),
        "the panel's C under All Programs with no lit row stays put"
    );
    tap(&mut h, KEY_Z);
    assert!(h.state.menus.is_empty() && h.state.start_panel.is_none());
    assert_eq!(
        launcher_query(&h).as_deref(),
        Some("acz"),
        "the A and C Start kept lead the search; Alt+Z ended the word before them"
    );
}

#[test]
fn a_word_starting_with_a_session_rows_letter_searches_from_classic_and_blue_start() {
    let starts: [fn() -> crate::harness::Harness; 2] =
        [classic_start_from_keys, blue_start_from_keys];
    for start in starts {
        let mut h = start();
        for code in [KEY_L, KEY_O, KEY_O, KEY_K] {
            tap(&mut h, code);
        }
        assert_eq!(
            launcher_query(&h).as_deref(),
            Some("look"),
            "L is not Log Off's key"
        );
        let mut h = start();
        tap(&mut h, KEY_U);
        assert_eq!(
            launcher_query(&h).as_deref(),
            Some("u"),
            "U is not Turn Off's key"
        );
    }
}

#[test]
fn a_word_typed_into_start_reaches_the_launcher_whole() {
    const KEY_DOWN: u32 = 108;
    let mut h = blue_start_from_keys();
    tap(&mut h, KEY_A);
    assert_eq!(h.state.menus.len(), 1, "A opens All Programs");
    tap(&mut h, KEY_Z);
    tap(&mut h, KEY_E);
    assert_eq!(launcher_query(&h).as_deref(), Some("aze"));

    let mut h = blue_start_from_keys();
    tap(&mut h, KEY_A);
    tap(&mut h, KEY_DOWN);
    tap(&mut h, KEY_Z);
    assert_eq!(
        launcher_query(&h).as_deref(),
        Some("z"),
        "Down ends the word"
    );

    let mut h = classic_start_from_keys();
    tap(&mut h, KEY_P);
    assert_eq!(h.state.menus.len(), 2, "P opens Programs");
    h.state.toggle_start_from_keys();
    h.state.toggle_start_from_keys();
    h.dispatch();
    tap(&mut h, KEY_Z);
    assert_eq!(
        launcher_query(&h).as_deref(),
        Some("z"),
        "Start opened again starts a new word"
    );
}

#[test]
fn start_opened_over_the_launcher_closes_it_and_the_next_search_starts_empty() {
    for mut h in [classic_start_from_keys(), blue_start_from_keys()] {
        tap(&mut h, KEY_Z);
        tap(&mut h, KEY_Z);
        assert_eq!(launcher_query(&h).as_deref(), Some("zz"));
        h.state.toggle_start_from_keys();
        h.dispatch();
        assert!(
            !h.state.menus.is_empty() || h.state.start_panel.is_some(),
            "Start is open"
        );
        assert_eq!(launcher_query(&h), None, "the launcher closed under Start");
        tap(&mut h, KEY_Z);
        assert_eq!(launcher_query(&h).as_deref(), Some("z"));
    }
}

#[test]
fn a_letter_typed_into_a_start_rows_menu_stays_out_of_the_search() {
    let mut h = accessories_cascade();
    h.state.menu_row_press(2, Some(0), crate::input::BTN_RIGHT);
    assert_eq!(h.state.menus.len(), 4, "Notepad's menu is open");
    tap(&mut h, KEY_Z);
    assert_eq!(h.state.menus.len(), 4, "Notepad's menu stays open");
    h.state.close_menus_above(2);
    tap(&mut h, KEY_E);
    assert_eq!(
        launcher_query(&h).as_deref(),
        Some("e"),
        "only the letters Start took lead the search"
    );
}
