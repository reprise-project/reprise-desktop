//! Tests for `menus.rs`, kept apart so that file stays under 800 lines.

use super::*;
fn enabled(items: &[MenuItem], i: usize) -> bool {
    matches!(items[i], MenuItem::Entry { enabled: true, .. })
}

fn label(items: &[MenuItem], i: usize) -> &str {
    match &items[i] {
        MenuItem::Entry { label, .. } => label,
        MenuItem::Separator | MenuItem::Heading(_) => "",
    }
}

fn label_of(item: &MenuItem) -> String {
    label(std::slice::from_ref(item), 0).to_string()
}

fn bar_rows(state: &MenuState, t: usize) -> Vec<MenuItem> {
    bar_menus(state)[t].1.items().to_vec()
}

#[test]
fn every_row_with_no_linux_counterpart_is_greyed() {
    let s = MenuState::default();
    assert!(!enabled(&bar_rows(&s, 2), 13));
}

#[test]
fn copy_and_move_to_folder_take_the_selected_files_to_the_folder_picker() {
    let rows = |s: &MenuState| {
        let edit = bar_rows(s, 1);
        [enabled(&edit, 8), enabled(&edit, 9)]
    };
    let file = MenuState {
        selection: 1,
        ..Default::default()
    };
    assert_eq!(label(&bar_rows(&file, 1), 8), "Copy To Folder...");
    assert_eq!(label(&bar_rows(&file, 1), 9), "Move To Folder...");
    assert_eq!(command_for(1, &[8], &file), Command::CopyTo);
    assert_eq!(command_for(1, &[9], &file), Command::MoveTo);
    assert_eq!(rows(&file), [true, true]);
    assert_eq!(
        rows(&MenuState::default()),
        [false, false],
        "nothing selected"
    );
    let read_only = MenuState {
        read_only: true,
        ..file.clone()
    };
    assert_eq!(
        rows(&read_only),
        [true, false],
        "a read-only place copies out"
    );
    let shell = MenuState {
        shell_rows: 1,
        ..file.clone()
    };
    assert_eq!(rows(&shell), [false, false], "only desktop rows selected");
    let bin = MenuState {
        bin: Some(1),
        ..read_only
    };
    assert_eq!(
        rows(&bin),
        [false, false],
        "the Recycle Bin restores instead"
    );
}

#[test]
fn a_folder_sorts_from_tools_and_organize_whatever_is_picked_and_one_of_photos_from_its_menu() {
    let sorts = "Sort into Folders by Date...";
    let run = |m: &Menu| {
        let at = m.items().iter().position(|i| label_of(i) == sorts)?;
        Some((enabled(m.items(), at), m.command(&[at])))
    };
    let photos = MenuState {
        sort_photos_here: true,
        sort_files_here: true,
        selection: 1,
        ..MenuState::default()
    };
    let read_only = MenuState {
        read_only: true,
        ..photos.clone()
    };
    for (state, want) in [
        (&photos, Some((true, Command::SortPhotosHere))),
        (&read_only, Some((false, Command::SortPhotosHere))),
        (&MenuState::default(), None),
    ] {
        let organize = organize_menu(state, &no_glyphs);
        for menu in [&bar_menus(state)[4].1, &organize, &background_menu(state)] {
            assert_eq!(run(menu), want);
        }
    }
    let bills = MenuState {
        sort_photos_here: false,
        ..photos.clone()
    };
    let here = Some((true, Command::SortPhotosHere));
    assert_eq!(run(&bar_menus(&bills)[4].1), here);
    assert_eq!(run(&organize_menu(&bills, &no_glyphs)), here);
    assert_eq!(run(&background_menu(&bills)), None);
}

#[test]
fn the_tools_rows() {
    let tools = bar_rows(&MenuState::default(), 4);
    let labels: Vec<&str> = (0..tools.len()).map(|i| label(&tools, i)).collect();
    assert_eq!(labels, ["Synchronize...", "", "Folder Options..."]);
    assert!(!enabled(&tools, 0), "Synchronize has nothing behind it");
    assert!(enabled(&tools, 2));
    assert_eq!(
        command_for(4, &[2], &MenuState::default()),
        Command::FolderOptions
    );
}

#[test]
fn favorites_rows_follow_the_bookmarks() {
    let mut s = MenuState::default();
    let rows = bar_rows(&s, 3);
    let labels: Vec<&str> = (0..rows.len()).map(|i| label(&rows, i)).collect();
    assert_eq!(labels, ["Add to Favorites...", "Organize Favorites..."]);
    assert!(!enabled(&rows, 0), "no folder shown");
    assert!(enabled(&rows, 1));
    let go = Command::GoTo(Place::Home);
    s.can_add_favorite = true;
    s.favorites = vec![
        crate::favorites::MenuRow {
            label: "R&D".into(),
            go: Some(go.clone()),
            icon: crate::favorites::RowIcon::Folder,
        },
        crate::favorites::MenuRow {
            label: "Recent".into(),
            go: None,
            icon: crate::favorites::RowIcon::Server,
        },
    ];
    let (folder, server) = (Canvas::new(16, 16), Canvas::new(8, 8));
    s.favorite_icons = [Some(folder.clone()), Some(server.clone())];
    let rows = bar_rows(&s, 3);
    let icon = |i: usize| match &rows[i] {
        MenuItem::Entry { icon, .. } => icon.as_ref().map(|c| c.width),
        _ => None,
    };
    assert_eq!(
        (icon(3), icon(4)),
        (Some(folder.width), Some(server.width)),
        "a folder wears the folder icon, a server address the server's"
    );
    assert!(enabled(&rows, 0));
    assert_eq!(label(&rows, 3), "R&D", "an ampersand is no access key");
    assert!(enabled(&rows, 3) && !enabled(&rows, 4));
    assert_eq!(command_for(3, &[0], &s), Command::AddFavorite);
    assert_eq!(command_for(3, &[1], &s), Command::OrganizeFavorites);
    assert_eq!(command_for(3, &[3], &s), go);
}

#[test]
fn help_rows() {
    let s = MenuState::default();
    let help = bar_rows(&s, 5);
    assert_eq!(help.len(), 3);
    assert_eq!(label(&help, 0), "Help and Support");
    assert_eq!(label(&help, 2), "About Explorer");
}

#[test]
fn the_mode_rows_carry_access_keys() {
    let view = bar_rows(&MenuState::default(), 2);
    // "Choose Details..." is another h and "Tiles" another l if a marker slips.
    for (key, want) in [('a', 4), ('h', 5), ('s', 6), ('n', 7), ('l', 8), ('d', 9)] {
        assert_eq!(
            reprisekit::controls::menu::rows_for_key(&view, key).next(),
            Some(want),
            "View + {key}"
        );
    }
}

#[test]
fn the_current_mode_is_the_bulleted_row() {
    for (mode, want) in [
        (Mode::LargeThumbnails, 4),
        (Mode::Thumbnails, 5),
        (Mode::Tiles, 6),
        (Mode::Icons, 7),
        (Mode::List, 8),
        (Mode::Details, 9),
    ] {
        let view = bar_rows(
            &MenuState {
                mode,
                ..Default::default()
            },
            2,
        );
        for (i, item) in view.iter().enumerate().take(10).skip(4) {
            let MenuItem::Entry { checked, radio, .. } = item else {
                panic!("view row {i} is a separator");
            };
            assert!(radio, "view row {i} is not a radio row");
            assert_eq!(*checked, i == want, "view row {i} for {mode:?}");
        }
    }
}

#[test]
fn the_views_drop_bullets_the_same_row() {
    let m = views_menu(Mode::List, &no_glyphs);
    assert_eq!(m.items().len(), 6);
    assert_eq!(m.command(&[4]), Command::Mode(Mode::List));
    let MenuItem::Entry { checked, .. } = &m.items()[4] else {
        panic!("not an entry");
    };
    assert!(checked);
}

#[test]
fn edits_first_row_is_undo_and_names_the_action() {
    let state = MenuState::default();
    assert_eq!(command_for(1, &[0], &state), Command::Undo);
    let edit = bar_rows(&state, 1);
    assert!(!enabled(&edit, 0));
    assert_eq!(label(&edit, 0), "Undo");

    let state = MenuState {
        can_undo: Some(reprisefs::undo::Label::Delete),
        ..Default::default()
    };
    let edit = bar_rows(&state, 1);
    assert!(enabled(&edit, 0));
    assert_eq!(label(&edit, 0), "Undo Delete");
}

#[test]
fn the_undo_and_redo_rows_name_each_kind_of_action() {
    let names: [&str; reprisefs::undo::Label::ALL.len()] = [
        "Move",
        "Rename",
        "Delete",
        "Copy",
        "Extract",
        "New",
        "Restore",
        "Rotate",
        "Permissions",
        "Create Shortcut",
        "Sort",
    ];
    for (kind, name) in reprisefs::undo::Label::ALL.into_iter().zip(names) {
        let state = MenuState {
            can_undo: Some(kind),
            can_redo: Some(kind),
            ..Default::default()
        };
        let edit = bar_rows(&state, 1);
        assert_eq!(label(&edit, 0), format!("Undo {name}"));
        assert_eq!(label(&edit, 1), format!("Redo {name}"));
    }
}

#[test]
fn redo_follows_undo_in_edit_and_organize_and_joins_the_background_menu_when_there_is_one() {
    let none = MenuState::default();
    let redo = MenuState {
        can_redo: Some(reprisefs::undo::Label::Move),
        ..Default::default()
    };
    assert_eq!(command_for(1, &[1], &none), Command::Redo);
    assert!(!enabled(&bar_rows(&none, 1), 1));
    assert_eq!(label(&bar_rows(&redo, 1), 1), "Redo Move");
    assert!(enabled(&bar_rows(&redo, 1), 1));
    for s in [&none, &redo] {
        let organize = organize_menu(s, &no_glyphs);
        let at = (organize.items().iter())
            .position(|i| label_of(i) == "Undo")
            .expect("Organize's Undo");
        assert!(label_of(&organize.items()[at + 1]).starts_with("Redo"));
    }
    let rows = |s: &MenuState| -> Vec<String> {
        background_menu(s).items().iter().map(label_of).collect()
    };
    assert!(!rows(&none).iter().any(|l| l.starts_with("Redo")));
    assert!(rows(&redo).contains(&"Redo Move".to_string()));
}

#[test]
fn files_item_rows_grey_with_no_selection() {
    let none = bar_rows(&MenuState::default(), 0);
    for i in [2, 3, 4] {
        assert!(!enabled(&none, i), "file row {i}");
    }
    // Properties opens the folder's own sheet; it greys only where no folder
    // is behind the place (Computer, the Recycle Bin).
    assert!(enabled(&none, 5), "Properties is the folder's own sheet");
    let nowhere = bar_rows(
        &MenuState {
            read_only: true,
            ..Default::default()
        },
        0,
    );
    assert!(!enabled(&nowhere, 5), "no sheet where there is no folder");
    let some = bar_rows(
        &MenuState {
            selection: 1,
            ..Default::default()
        },
        0,
    );
    for i in [2, 3, 4, 5] {
        assert!(enabled(&some, i), "file row {i}");
    }
    assert!(enabled(&none, 7));
}

#[test]
fn paste_greys_without_a_clipboard_and_in_a_read_only_place() {
    assert!(!enabled(&bar_rows(&MenuState::default(), 1), 5));
    let s = MenuState {
        can_paste: true,
        ..Default::default()
    };
    assert!(enabled(&bar_rows(&s, 1), 5));
    let s = MenuState {
        can_paste: true,
        read_only: true,
        ..Default::default()
    };
    assert!(!enabled(&bar_rows(&s, 1), 5));
}

#[test]
fn a_picture_alone_lights_paste_but_not_paste_shortcut() {
    let s = MenuState {
        can_paste_image: true,
        ..Default::default()
    };
    let edit = bar_rows(&s, 1);
    assert!(enabled(&edit, 5), "Paste");
    assert!(!enabled(&edit, 6), "Paste Shortcut links files only");
}

#[test]
fn the_status_bar_row_checks_itself() {
    let on = bar_rows(&MenuState::default(), 2);
    let MenuItem::Entry { checked, .. } = &on[1] else {
        panic!("not an entry");
    };
    assert!(checked);
    let off = bar_rows(
        &MenuState {
            status_bar: false,
            ..Default::default()
        },
        2,
    );
    let MenuItem::Entry { checked, .. } = &off[1] else {
        panic!("not an entry");
    };
    assert!(!checked);
}

#[test]
fn hidden_items_is_ticked_with_hidden_items_shown_and_takes_ctrl_h_from_history() {
    let row = |hidden| {
        let rows = bar_rows(
            &MenuState {
                hidden,
                ..Default::default()
            },
            2,
        );
        match &rows[12] {
            MenuItem::Entry {
                label,
                checked,
                shortcut,
                ..
            } => (label.clone(), *checked, shortcut.clone()),
            MenuItem::Separator | MenuItem::Heading(_) => panic!("not an entry"),
        }
    };
    assert_eq!(
        row(false),
        ("Hidden Items".into(), false, Some("Ctrl+H".into()))
    );
    assert!(row(true).1);
    let bar = bar_menus(&MenuState::default())[2]
        .1
        .at(&[2])
        .expect("Explorer Bar")
        .clone();
    let history = &bar.items()[1];
    assert!(
        matches!(history, MenuItem::Entry { label, shortcut: None, .. } if label == "History"),
        "{history:?}"
    );
}

#[test]
fn command_for_maps_the_menu_rows() {
    let s = MenuState::default();
    assert_eq!(command_for(0, &[7], &s), Command::ConnectToServer);
    assert_eq!(command_for(0, &[9], &s), Command::NewWindow);
    assert_eq!(command_for(0, &[10], &s), Command::Close);
    assert_eq!(command_for(2, &[1], &s), Command::ToggleStatusBar);
    assert_eq!(command_for(2, &[7], &s), Command::Mode(Mode::Icons));
    assert_eq!(command_for(2, &[12], &s), Command::ToggleHidden);
    assert_eq!(command_for(2, &[16], &s), Command::Refresh);
    assert_eq!(command_for(5, &[2], &s), Command::About);
    assert_eq!(command_for(0, &[0], &s), Command::Nothing);
    assert_eq!(command_for(0, &[1], &s), Command::Nothing);
    assert_eq!(command_for(9, &[0], &s), Command::Nothing);
    assert_eq!(command_for(0, &[99], &s), Command::Nothing);
}

#[test]
fn the_bars_submenu_rows_dispatch() {
    let s = MenuState::default();
    assert_eq!(command_for(0, &[0, 0], &s), Command::NewFolder);
    assert_eq!(command_for(0, &[0, 3], &s), Command::NewTextDocument);
    let s = MenuState {
        templates: vec![reprisefs::templates::Template {
            path: "/home/u/Templates/Report.odt".into(),
            label: "Report".into(),
        }],
        ..MenuState::default()
    };
    assert_eq!(
        command_for(0, &[0, 4], &s),
        Command::NewFrom("/home/u/Templates/Report.odt".into()),
        "a template's row under Text Document"
    );
    assert_eq!(command_for(2, &[0, 0], &s), Command::ToggleToolbar(0));
    assert_eq!(command_for(2, &[0, 1], &s), Command::ToggleToolbar(1));
    assert_eq!(command_for(2, &[2, 2], &s), Command::ToggleFolders);
    for i in 0..4 {
        assert_eq!(command_for(2, &[11, i], &s), Command::Sort(i));
    }
    let moved = MenuState {
        sort_cols: vec![Some(0), Some(2), Some(1), Some(3)],
        ..MenuState::default()
    };
    let sorts: Vec<Command> = (0..4).map(|i| command_for(2, &[11, i], &moved)).collect();
    assert_eq!(
        sorts,
        [0, 2, 1, 3].map(Command::Sort),
        "Size and Type sort the columns a drag moved them to"
    );
    let hidden = MenuState {
        sort_cols: vec![Some(0), None, Some(1), Some(2)],
        ..MenuState::default()
    };
    let sorts: Vec<Command> = (0..4).map(|i| command_for(2, &[11, i], &hidden)).collect();
    assert_eq!(
        sorts,
        [
            Command::Sort(0),
            Command::Nothing,
            Command::Sort(1),
            Command::Sort(2)
        ],
        "a hidden Size has no column to sort"
    );
    assert_eq!(command_for(2, &[15, 0], &s), Command::Back);
    assert_eq!(command_for(2, &[15, 1], &s), Command::Forward);
    assert_eq!(command_for(2, &[15, 2], &s), Command::Up);
    assert_eq!(
        command_for(2, &[15, 6], &s),
        Command::GoTo(Place::Documents)
    );
    assert_eq!(command_for(2, &[15, 7], &s), Command::GoTo(Place::Home));
    assert_eq!(command_for(2, &[15, 8], &s), Command::GoTo(Place::Computer));
    assert_eq!(
        command_for(2, &[15, 9], &s),
        Command::GoTo(Place::network())
    );
}

#[test]
fn the_toolbars_submenu_checks_what_is_shown() {
    let s = MenuState {
        toolbars: [true, false, false],
        ..Default::default()
    };
    let sub = bar_menus(&s)[2].1.at(&[0]).expect("Toolbars").clone();
    let rows = sub.items();
    assert_eq!(label(rows, 0), "Standard Buttons");
    let MenuItem::Entry { checked, .. } = &rows[0] else {
        panic!()
    };
    assert!(checked);
    let MenuItem::Entry { checked, .. } = &rows[1] else {
        panic!()
    };
    assert!(!checked, "the Address Bar is off");
    assert!(!enabled(rows, 2));
}

#[test]
fn the_arrange_submenu_bullets_the_sort_column() {
    let s = MenuState {
        sort: (2, true),
        ..Default::default()
    };
    let sub = bar_menus(&s)[2].1.at(&[11]).expect("Arrange").clone();
    for i in 0..4 {
        let MenuItem::Entry { checked, radio, .. } = &sub.items()[i] else {
            panic!("row {i}")
        };
        assert!(radio);
        assert_eq!(*checked, i == 2, "row {i}");
    }
}

#[test]
fn show_in_groups_checks_its_state_and_greys_where_it_cannot_change() {
    let row = |groups| {
        let s = MenuState {
            groups,
            ..Default::default()
        };
        let sub = arrange_menu(&s);
        let i = (0..sub.items().len())
            .find(|&i| label(sub.items(), i).replace('&', "") == "Show in Groups")
            .expect("the row");
        let MenuItem::Entry {
            checked, enabled, ..
        } = &sub.items()[i]
        else {
            panic!()
        };
        (*checked, *enabled, sub.command(&[i]))
    };
    assert_eq!(row((false, true)), (false, true, Command::ShowInGroups));
    assert_eq!(row((true, true)), (true, true, Command::ShowInGroups));
    assert_eq!(
        row((true, false)),
        (true, false, Command::ShowInGroups),
        "Computer's own groups"
    );
    let bg = background_menu(&MenuState::default());
    assert!(
        (bg.items().iter()).any(|it| label_of(it).replace('&', "") == "Arrange Icons By"),
        "the background menu has Arrange Icons By"
    );
}

#[test]
fn customize_this_folder_is_live_where_the_folder_has_that_page() {
    for on in [false, true] {
        let m = background_menu(&MenuState {
            customize: on,
            ..MenuState::default()
        });
        let i = (0..m.items().len())
            .find(|&i| m.command(&[i]) == Command::Customize)
            .expect("the row");
        assert_eq!(enabled(m.items(), i), on);
    }
}

#[test]
fn a_printable_file_has_print_under_open() {
    let plain = MenuState::default();
    let printable = MenuState {
        print: true,
        ..MenuState::default()
    };
    let m = item_menu(&printable, ItemKind::File, &[], &[]);
    assert_eq!(label(m.items(), 1), "Print");
    assert_eq!(m.command(&[1]), Command::Print);
    assert_eq!(label(m.items(), 2), "Open With");
    let m = item_menu(&plain, ItemKind::File, &[], &[]);
    assert_eq!(
        label(m.items(), 1),
        "Open With",
        "no Print row without print"
    );
}

#[test]
fn the_context_menus_answer_for_their_submenu_rows() {
    let s = MenuState::default();
    let apps = [("Notepad".to_string(), None), ("Browser".to_string(), None)];
    let m = item_menu(
        &s,
        ItemKind::File,
        &apps,
        &[("Desktop".to_string(), true, None)],
    );
    assert_eq!(label(m.items(), 1), "Open With");
    assert_eq!(m.command(&[1, 0]), Command::OpenWith(0));
    assert_eq!(m.command(&[1, 1]), Command::OpenWith(1));
    assert_eq!(m.command(&[1, 3]), Command::ChooseProgram);
    assert_eq!(label(m.items(), 3), "Send To");
    assert_eq!(m.command(&[3, 0]), Command::SendTo(0));
    let m = item_menu(&s, ItemKind::File, &[], &[]);
    assert_eq!(m.command(&[1, 0]), Command::ChooseProgram);
    assert!(!enabled(m.items(), 3), "Send To with no targets");

    let m = background_menu(&s);
    assert_eq!(m.command(&[0, 5]), Command::Mode(Mode::Details));
    assert_eq!(m.command(&[2, 1]), Command::Sort(1));
    assert_eq!(m.command(&[12, 0]), Command::NewFolder);
    assert_eq!(m.command(&[12, 3]), Command::NewTextDocument);
}

#[test]
fn the_tree_menus_first_row_follows_the_node() {
    let s = MenuState::default();
    for folder in [false, true] {
        let menu = |expanded, has_children| match folder {
            false => tree_menu(expanded, has_children, false, None, DriveRows::default()),
            true => tree_folder_menu(expanded, has_children, true, &s, &[]),
        };
        let shut = menu(false, true);
        assert_eq!(label(shut.items(), 0), "Expand");
        assert!(enabled(shut.items(), 0));
        assert_eq!(shut.command(&[0]), Command::ToggleNode);
        let open = menu(true, true);
        assert_eq!(label(open.items(), 0), "Collapse");
        let leaf = menu(false, false);
        assert!(!enabled(leaf.items(), 0));
    }
}

/// Every live row of a menu with its command.
fn live(m: &Menu) -> Vec<(String, Command)> {
    (0..m.items().len())
        .filter(|&i| enabled(m.items(), i))
        .map(|i| (label(m.items(), i).to_string(), m.command(&[i])))
        .collect()
}

/// The tree menu of a node that is not a plain folder greys the file rows; the Recycle Bin's
/// opens its own sheet.
#[test]
fn the_tree_menu_of_a_place_greys_its_file_rows() {
    let open = [
        ("Expand".to_string(), Command::ToggleNode),
        ("Open".to_string(), Command::OpenNode),
    ];
    assert_eq!(
        live(&tree_menu(false, true, false, None, DriveRows::default())),
        open
    );
    let bin = tree_menu(false, true, true, None, DriveRows::default());
    let props = ("Properties".to_string(), Command::NodeProperties);
    assert_eq!(live(&bin), [open[0].clone(), open[1].clone(), props]);
}

#[test]
fn a_drives_tree_menu_offers_disk_usage_eject_and_its_sheet() {
    let drive = DriveRows {
        disk_usage: true,
        eject: Some(false),
    };
    let rows = |drive| live(&tree_menu(false, true, true, None, drive));
    let named = |label: &str, cmd| (label.to_string(), cmd);
    assert_eq!(
        rows(drive),
        [
            named("Expand", Command::ToggleNode),
            named("Open", Command::OpenNode),
            named("Disk Usage", Command::Node(Verb::DiskUsage)),
            named("Eject", Command::Node(Verb::Eject)),
            named("Properties", Command::NodeProperties),
        ]
    );
    let share = DriveRows {
        eject: Some(true),
        ..drive
    };
    assert_eq!(
        rows(share)[3],
        named("Disconnect", Command::Node(Verb::Eject))
    );
}

/// A plain folder's tree menu is the file list's menu for that folder, each row acting on the
/// node, never on the view's selection.
#[test]
fn a_tree_folders_menu_holds_the_lists_folder_rows_on_the_node() {
    let s = MenuState {
        selection: 1,
        can_paste: true,
        pinned: Some(false),
        compress: Some("src.zip".into()),
        local_paths: true,
        sort_photos: true,
        ..MenuState::default()
    };
    let targets = [
        ("Desktop (create shortcut)".to_string(), true, None),
        ("Mail Recipient".to_string(), false, None),
    ];
    let m = tree_folder_menu(false, true, true, &s, &targets);
    let rows: Vec<(String, bool, Command)> = (0..m.items().len())
        .filter(|&i| !label(m.items(), i).is_empty())
        .map(|i| {
            let l = label(m.items(), i).to_string();
            (l, enabled(m.items(), i), m.command(&[i]))
        })
        .collect();
    let want = [
        ("Expand", true, Command::ToggleNode),
        ("Open", true, Command::OpenNode),
        ("Open in New Tab", true, Command::Node(Verb::OpenInNewTab)),
        (
            "Open in New Window",
            true,
            Command::Node(Verb::OpenInNewWindow),
        ),
        ("Open in Terminal", true, Command::Node(Verb::OpenTerminal)),
        ("Pin to Places", true, Command::NodePin(true)),
        ("Disk Usage", true, Command::Node(Verb::DiskUsage)),
        (
            "Sort into Folders by Date...",
            true,
            Command::Node(Verb::SortPhotos),
        ),
        ("Sharing and Security...", false, Command::Nothing),
        ("Compress to 'src.zip'", true, Command::Node(Verb::Compress)),
        ("Send To", true, Command::Nothing),
        ("Cut", true, Command::NodeCut),
        ("Copy", true, Command::NodeCopy),
        ("Paste", true, Command::Node(Verb::Paste)),
        ("Copy as Path", true, Command::Node(Verb::CopyAsPath)),
        ("Create Shortcut", true, Command::Node(Verb::CreateShortcut)),
        ("Delete", true, Command::NodeDelete { erase: false }),
        ("Rename", true, Command::NodeRename),
        ("Properties", true, Command::NodeProperties),
    ]
    .map(|(l, on, c)| (l.to_string(), on, c));
    assert_eq!(rows, want);
    let favorite = tree_folder_menu(false, true, false, &s, &targets);
    let rename = (0..favorite.items().len())
        .find(|&i| label(favorite.items(), i) == "Rename")
        .expect("Rename");
    assert!(
        !enabled(favorite.items(), rename),
        "a Favorites row greys Rename"
    );
    let send = (0..m.items().len())
        .find(|&i| label(m.items(), i) == "Send To")
        .expect("Send To");
    assert_eq!(m.command(&[send, 0]), Command::NodeSendTo(0));
    assert!(m.tree().child(send).is_some_and(|t| t.items().len() == 2));
    let bold = |i: usize| matches!(m.items()[i], MenuItem::Entry { bold: true, .. });
    assert!(bold(0) && !bold(1), "Expand is the default, not Open");

    let empty = MenuState {
        can_paste: false,
        ..s
    };
    let m = tree_folder_menu(true, true, true, &empty, &[]);
    let paste = (0..m.items().len()).find(|&i| label(m.items(), i) == "Paste");
    assert!(paste.is_some_and(|i| !enabled(m.items(), i)), "Paste greys");
}

#[test]
fn a_folders_menu_explores_and_a_files_opens_with() {
    let s = MenuState::default();
    let m = item_menu(&s, ItemKind::Folder, &[], &[]);
    assert_eq!(label(m.items(), 1), "Open in New Tab");
    assert_eq!(m.command(&[1]), Command::OpenInNewTab);
    assert_eq!(label(m.items(), 2), "Open in New Window");
    assert_eq!(m.command(&[2]), Command::OpenInNewWindow);
    assert_eq!(label(m.items(), 3), "Explore");
    assert_eq!(m.command(&[3]), Command::Explore);
    assert_eq!(label(m.items(), 5), "Disk Usage");
    assert_eq!(m.command(&[5]), Command::DiskUsage);
    assert_eq!(label(m.items(), 7), "Sharing and Security...");
    let m = item_menu(&s, ItemKind::File, &[("Notepad".into(), None)], &[]);
    assert_eq!(label(m.items(), 1), "Open With");
    assert!(enabled(m.items(), 1));
}

#[test]
fn an_archives_menu_extracts_all_here_or_into_its_folder() {
    let s = MenuState::default();
    let plain = item_menu(&s, ItemKind::File, &[], &[]);
    let rows = |m: &Menu| {
        (0..m.items().len())
            .map(|i| label(m.items(), i).to_string())
            .collect::<Vec<_>>()
    };
    assert!(!rows(&plain).iter().any(|r| r.starts_with("Extract")));
    let s = MenuState {
        extract: Some("pack/".into()),
        ..MenuState::default()
    };
    let m = item_menu(&s, ItemKind::File, &[], &[]);
    let at = rows(&m)
        .iter()
        .position(|r| r == "Extract Here")
        .expect("Extract Here");
    assert_eq!(label(m.items(), at - 2), "Open With", "under Open With");
    assert_eq!(label(m.items(), at - 1), "Extract All...");
    assert_eq!(m.command(&[at - 1]), Command::ExtractAll);
    assert_eq!(m.command(&[at]), Command::Extract { here: true });
    assert_eq!(label(m.items(), at + 1), "Extract to pack/");
    assert_eq!(m.command(&[at + 1]), Command::Extract { here: false });
}

#[test]
fn a_compressed_folders_entries_open_copy_or_extract_and_nothing_else() {
    for (extracts, extract) in [(Some("R&D"), "Extract to R&D"), (None, "Extract")] {
        let s = MenuState {
            archive: true,
            extract_entries: extracts.map(String::from),
            read_only: true,
            ..MenuState::default()
        };
        for kind in [ItemKind::File, ItemKind::Folder] {
            let m = item_menu(&s, kind, &[], &[]);
            let rows: Vec<&str> = (0..m.items().len()).map(|i| label(m.items(), i)).collect();
            let want = ["Open", "", "Copy", "", extract, "Extract All..."];
            assert_eq!(rows, want, "{kind:?}");
            assert_eq!(m.command(&[0]), Command::Open);
            assert_eq!(m.command(&[2]), Command::Copy);
            assert_eq!(m.command(&[4]), Command::ExtractEntries);
            assert_eq!(
                enabled(m.items(), 4),
                extracts.is_some(),
                "Extract is live with a folder to go to"
            );
            assert_eq!(m.command(&[5]), Command::ExtractAll);
        }
    }
}

#[test]
fn a_compressed_folder_offers_extract_all_in_file_and_the_background_menu() {
    let shown = |archive| MenuState {
        archive,
        read_only: true,
        ..MenuState::default()
    };
    let find = |m: &Menu| (0..m.items().len()).find(|&i| label(m.items(), i) == "Extract All...");
    let file = &bar_menus(&shown(true))[0].1;
    let i = find(file).expect("File has Extract All...");
    assert!(enabled(file.items(), i));
    assert_eq!(file.command(&[i]), Command::ExtractAll);
    let bg = background_menu(&shown(true));
    assert_eq!(find(&bg), Some(0), "the background menu opens on it");
    assert!(enabled(bg.items(), 0));
    assert_eq!(bg.command(&[0]), Command::ExtractAll);

    assert_eq!(find(&bar_menus(&shown(false))[0].1), None);
    assert_eq!(find(&background_menu(&shown(false))), None);
}

#[test]
fn file_starts_with_the_selected_files_own_rows_then_its_own() {
    let s = MenuState {
        selection: 1,
        print: true,
        edit: true,
        local_paths: true,
        compress: Some("notes.zip".into()),
        item: Some(ItemRows {
            kind: ItemKind::File,
            open_with: vec![("Notepad".into(), None)],
            send_to: vec![("Desktop".into(), true, None)],
        }),
        ..MenuState::default()
    };
    let file = &bar_menus(&s)[0].1;
    let rows: Vec<&str> = (0..file.items().len())
        .map(|i| label(file.items(), i))
        .collect();
    let want = [
        "Open",
        "Print",
        "Edit",
        "Open With",
        "",
        "Compress to 'notes.zip'",
        "Send To",
        "",
        "Copy as Path",
        "",
        "New",
        "",
        "Create Shortcut",
        "Delete",
        "Rename",
        "Properties",
    ];
    assert_eq!(rows[..want.len()], want);
    assert_eq!(file.command(&[0]), Command::Open);
    assert_eq!(file.command(&[3, 0]), Command::OpenWith(0));
    assert_eq!(file.command(&[6, 0]), Command::SendTo(0));
    assert_eq!(file.command(&[8]), Command::CopyAsPath);

    let ejects = MenuState {
        eject: true,
        ..s.clone()
    };
    let file = &bar_menus(&ejects)[0].1;
    let ejects = (0..file.items().len()).filter(|&i| label(file.items(), i) == "Eject");
    assert_eq!(ejects.count(), 1, "Eject shows once");

    let none = MenuState {
        item: None,
        ..s.clone()
    };
    assert_eq!(label(bar_menus(&none)[0].1.items(), 0), "New");
    let bin = MenuState { bin: Some(1), ..s };
    assert_eq!(label(bar_menus(&bin)[0].1.items(), 0), "Restore");
}

#[test]
fn a_zip_that_takes_files_deletes_and_renames_its_entries() {
    let s = MenuState {
        selection: 1,
        archive: true,
        extract_entries: Some("Downloads".into()),
        read_only: true,
        into_zip: true,
        ..MenuState::default()
    };
    let m = item_menu(&s, ItemKind::File, &[], &[]);
    let rows: Vec<&str> = (0..m.items().len()).map(|i| label(m.items(), i)).collect();
    let want = [
        "Open",
        "",
        "Copy",
        "",
        "Extract to Downloads",
        "Extract All...",
        "",
        "Delete",
        "Rename",
    ];
    assert_eq!(rows, want);
    assert_eq!(m.command(&[7]), Command::Delete { erase: false });
    assert_eq!(m.command(&[8]), Command::Rename);
    assert!(enabled_by_label(&bar_rows(&s, 0), "Delete"));
    assert!(enabled_by_label(&bar_rows(&s, 0), "Rename"));
    assert!(
        !enabled_by_label(&bar_rows(&s, 1), "Cut"),
        "an entry is not cut"
    );
    let organize = organize_menu(&s, &no_glyphs);
    assert!(enabled_by_label(organize.items(), "Delete"));
    assert!(enabled_by_label(organize.items(), "Rename"));
    let shut = MenuState {
        into_zip: false,
        ..s
    };
    assert!(!enabled_by_label(&bar_rows(&shut, 0), "Delete"));
    assert!(!enabled_by_label(&bar_rows(&shut, 0), "Rename"));
    assert_eq!(item_menu(&shut, ItemKind::File, &[], &[]).items().len(), 6);
}

#[test]
fn compress_to_names_its_zip_above_send_to_on_files_and_folders() {
    let rows = |m: &Menu| {
        (0..m.items().len())
            .map(|i| label(m.items(), i).to_string())
            .collect::<Vec<_>>()
    };
    let plain = item_menu(&MenuState::default(), ItemKind::File, &[], &[]);
    assert!(!rows(&plain).iter().any(|r| r.starts_with("Compress")));
    let s = MenuState {
        extract: Some("pack/".into()),
        compress: Some("R&D.zip".into()),
        ..MenuState::default()
    };
    for kind in [ItemKind::File, ItemKind::Folder] {
        let m = item_menu(&s, kind, &[], &[]);
        let at = rows(&m)
            .iter()
            .position(|r| r == "Compress to 'R&D.zip'")
            .expect("Compress to");
        assert_eq!(m.command(&[at]), Command::Compress);
        assert_eq!(label(m.items(), at + 1), "Send To", "{kind:?}");
    }
    let m = item_menu(&s, ItemKind::File, &[], &[]);
    let at = rows(&m).iter().position(|r| r == "Extract to pack/");
    assert_eq!(
        at.map(|i| label(m.items(), i + 2)),
        Some("Compress to 'R&D.zip'"),
        "past the separator under Extract"
    );
}

#[test]
fn compress_to_and_extract_grey_without_their_programs() {
    let live = |no_bsdtar, cannot_extract| {
        let s = MenuState {
            extract: Some("pack/".into()),
            compress: Some("pack.zip".into()),
            no_bsdtar,
            cannot_extract,
            ..MenuState::default()
        };
        let m = item_menu(&s, ItemKind::File, &[], &[]);
        [
            "Extract All...",
            "Extract Here",
            "Extract to pack/",
            "Compress to 'pack.zip'",
        ]
        .map(|want| {
            let i = (0..m.items().len()).find(|&i| label(m.items(), i) == want);
            enabled(m.items(), i.expect(want))
        })
    };
    assert_eq!(live(false, false), [true; 4]);
    assert_eq!(live(true, false), [true, true, true, false]);
    assert_eq!(live(false, true), [false, false, false, true]);
}

#[test]
fn a_zip_that_takes_writes_has_add_a_password_under_its_extract_rows() {
    use reprisefs::zipwrite::Rekey;
    let rows = |zip_password: Option<bool>| {
        let s = MenuState {
            extract: Some("pack/".into()),
            zip_password,
            ..MenuState::default()
        };
        let m = item_menu(&s, ItemKind::File, &[], &[]);
        let at = (0..m.items().len()).position(|i| label(m.items(), i) == "Extract to pack/");
        let at = at.expect("Extract to");
        (at + 1..m.items().len())
            .map(|i| (label(m.items(), i).to_string(), m.command(&[i])))
            .take_while(|(_, c)| matches!(c, Command::Password(_)))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        rows(Some(false)),
        [(
            "Add a Password...".to_string(),
            Command::Password(Rekey::Add)
        )]
    );
    assert_eq!(
        rows(Some(true)),
        [
            (
                "Remove Password...".to_string(),
                Command::Password(Rekey::Remove)
            ),
            (
                "Change Password...".to_string(),
                Command::Password(Rekey::Change)
            ),
        ],
        "a zip with a password"
    );
    assert!(rows(None).is_empty(), "no zip that takes writes");
}

#[test]
fn a_disk_images_menu_mounts_by_default_and_still_opens() {
    let bold = |m: &Menu, i: usize| matches!(&m.items()[i], MenuItem::Entry { bold: true, .. });
    let s = MenuState {
        disk_image: true,
        ..MenuState::default()
    };
    let m = item_menu(&s, ItemKind::File, &[], &[]);
    assert_eq!(label(m.items(), 0), "Mount");
    assert!(bold(&m, 0), "the default row");
    assert_eq!(m.command(&[0]), Command::MountImage);
    assert_eq!(label(m.items(), 1), "Open");
    assert!(!bold(&m, 1));
    assert_eq!(m.command(&[1]), Command::Open);
    let plain = item_menu(&MenuState::default(), ItemKind::File, &[], &[]);
    assert_eq!(label(plain.items(), 0), "Open");
    assert!(bold(&plain, 0));
    assert_eq!(label(plain.items(), 1), "Open With", "no Mount row");
}

#[test]
fn a_launcher_has_paste_under_copy_and_no_open_with() {
    let s = MenuState {
        selection: 1,
        can_paste: true,
        read_only: true,
        ..Default::default()
    };
    let m = item_menu(
        &s,
        ItemKind::Launcher { takes_files: true },
        &[("Notepad".into(), None)],
        &[],
    );
    let labels: Vec<&str> = (0..m.items().len()).map(|i| label(m.items(), i)).collect();
    assert_eq!(
        labels,
        [
            "Open",
            "Run as...",
            "Edit as Text",
            "",
            "Send To",
            "",
            "Cut",
            "Copy",
            "Paste",
            "Copy as Path",
            "",
            "Create Shortcut",
            "Delete",
            "Rename",
            "",
            "Properties"
        ]
    );
    assert_eq!(m.command(&[8]), Command::PasteOnItem);
    assert!(
        enabled(m.items(), 8),
        "Paste opens files, so a read-only place keeps it"
    );
    let file = item_menu(&s, ItemKind::File, &[], &[]);
    assert!(
        (0..file.items().len()).all(|i| file.command(&[i]) != Command::PasteOnItem),
        "a plain file has no Paste"
    );
    let no_files = item_menu(&s, ItemKind::Launcher { takes_files: false }, &[], &[]);
    assert_eq!(no_files.command(&[8]), Command::PasteOnItem);
    assert!(
        !enabled(no_files.items(), 8),
        "Paste greys on a launcher whose command takes no file"
    );
}

#[test]
fn a_folder_has_paste_into_it_under_copy() {
    let s = MenuState {
        selection: 1,
        can_paste: true,
        ..Default::default()
    };
    let m = item_menu(&s, ItemKind::Folder, &[], &[]);
    let copy = (0..m.items().len())
        .position(|i| label(m.items(), i) == "Copy")
        .expect("Copy");
    assert_eq!(label(m.items(), copy + 1), "Paste");
    assert_eq!(m.command(&[copy + 1]), Command::PasteOnItem);
    assert!(enabled(m.items(), copy + 1));
    let read_only = MenuState {
        read_only: true,
        ..s
    };
    let m = item_menu(&read_only, ItemKind::Folder, &[], &[]);
    assert!(
        !enabled(m.items(), copy + 1),
        "a drive under Computer takes no paste"
    );
}

#[test]
fn a_read_only_place_greys_every_writing_row() {
    let s = MenuState {
        read_only: true,
        selection: 1,
        can_paste: true,
        ..Default::default()
    };
    let m = item_menu(&s, ItemKind::File, &[], &[]);
    for (i, _) in m.items().iter().enumerate() {
        let c = m.command(&[i]);
        if matches!(
            c,
            Command::Cut | Command::Delete { .. } | Command::Rename | Command::CreateShortcut
        ) {
            assert!(!enabled(m.items(), i), "row {i} ({c:?})");
        }
    }
    assert!(!enabled(background_menu(&s).items(), 7), "Paste");
}

#[test]
fn send_to_rows_carry_their_icons() {
    let s = MenuState::default();
    let send_to = [
        (
            "Mail Recipient".to_string(),
            true,
            Some(Canvas::new(16, 16)),
        ),
        ("Desktop (create shortcut)".to_string(), false, None),
    ];
    let m = item_menu(&s, ItemKind::File, &[], &send_to);
    let rows = m.at(&[3]).expect("the Send To submenu").items();
    assert!(
        matches!(&rows[0], MenuItem::Entry { icon: Some(_), .. }),
        "Mail Recipient wears its icon"
    );
    assert!(!enabled(rows, 1), "Desktop (create shortcut) is greyed");
}

#[test]
fn an_ampersand_in_a_program_or_target_name_shows_and_is_no_access_key() {
    let s = MenuState {
        selection: 1,
        ..Default::default()
    };
    let open_with = [("R&D Viewer".to_string(), None)];
    let send_to = [("R&D share".to_string(), true, None)];
    let m = item_menu(&s, ItemKind::File, &open_with, &send_to);
    let sub = |name: &str| {
        let at = (0..m.items().len())
            .find(|&i| label(m.items(), i) == name)
            .unwrap_or_else(|| panic!("a {name} row"));
        m.at(&[at]).unwrap().items()
    };
    for (rows, want) in [
        (sub("Open With"), "R&D Viewer"),
        (sub("Send To"), "R&D share"),
    ] {
        assert_eq!(label(rows, 0), want);
        assert_eq!(
            rows[0].access_key(),
            Some('r'),
            "{want}: the first letter, not D"
        );
    }
    let s = MenuState {
        extract: Some("R&D/".into()),
        ..s
    };
    let m = item_menu(&s, ItemKind::File, &[], &[]);
    let row = (m.items().iter())
        .find(|r| matches!(r, MenuItem::Entry { label, .. } if label.starts_with("Extract to")))
        .expect("an Extract to row");
    assert!(matches!(row, MenuItem::Entry { label, .. } if label == "Extract to R&D/"));
    assert_eq!(row.access_key(), Some('a'), "Extract to's own key");
}

/// Eject sits alone between Sharing and Security... and Copy, on access key j.
#[test]
fn only_a_removable_drives_menu_has_eject() {
    let fixed = MenuState {
        read_only: true,
        selection: 1,
        ..Default::default()
    };
    let has_eject = |m: &Menu| (0..m.items().len()).any(|i| m.command(&[i]) == Command::Eject);
    assert!(!has_eject(&item_menu(&fixed, ItemKind::Folder, &[], &[])));
    let s = MenuState {
        eject: true,
        ..fixed
    };
    let m = item_menu(&s, ItemKind::Folder, &[], &[]);
    let rows = m.items();
    let at = (0..rows.len())
        .find(|&i| m.command(&[i]) == Command::Eject)
        .expect("an Eject row");
    assert_eq!(label(rows, at), "Eject");
    assert!(enabled(rows, at));
    assert!(matches!(
        rows[at],
        MenuItem::Entry {
            mnemonic: Some(1),
            ..
        }
    ));
    assert!(matches!(rows[at - 1], MenuItem::Separator));
    assert!(matches!(rows[at + 1], MenuItem::Separator));
    assert_eq!(label(rows, 4), "Disk Usage", "on a drive too");
    assert_eq!(label(rows, 6), "Sharing and Security...");
    assert_eq!(label(rows, at + 3), "Copy", "Cut then Copy follow Eject");
}

/// File's Eject is its own group under New, there only for a removable drive.
#[test]
fn the_file_menu_ejects_a_removable_drive() {
    let fixed = MenuState {
        read_only: true,
        selection: 1,
        ..Default::default()
    };
    let file = bar_rows(&fixed, 0);
    assert_eq!(
        label(&file, 2),
        "Create Shortcut",
        "no Eject on a fixed drive"
    );
    let removable = MenuState {
        eject: true,
        ..fixed
    };
    let file = bar_rows(&removable, 0);
    assert_eq!(label(&file, 2), "Eject");
    assert!(enabled(&file, 2));
    assert!(matches!(file[3], MenuItem::Separator));
    assert_eq!(command_for(0, &[2], &removable), Command::Eject);
    let share = MenuState {
        share: true,
        ..removable
    };
    assert_eq!(label(&bar_rows(&share, 0), 2), "Disconnect");
}

/// A Recycle Bin item's menu: Restore, greyed Cut and Copy as Path, Delete (for good), then
/// Properties as the bold default.
#[test]
fn a_recycle_bin_items_menu_is_restore_cut_delete_properties() {
    let s = MenuState {
        read_only: true,
        selection: 1,
        bin: Some(2),
        ..Default::default()
    };
    let m = item_menu(&s, ItemKind::File, &[("Notepad".into(), None)], &[]);
    let rows = m.items();
    let labels: Vec<&str> = (0..rows.len()).map(|i| label(rows, i)).collect();
    assert_eq!(
        labels,
        [
            "Restore",
            "",
            "Cut",
            "Copy as Path",
            "",
            "Delete",
            "",
            "Properties"
        ]
    );
    assert_eq!(m.command(&[0]), Command::Restore);
    assert!(enabled(rows, 0));
    assert!(enabled(rows, 2), "Cut moves the item out on a paste");
    assert_eq!(m.command(&[2]), Command::Cut);
    let edit = bar_rows(&s, 1);
    assert!(enabled_by_label(&edit, "Cut") && !enabled_by_label(&edit, "Copy"));
    assert!(
        !enabled(rows, 3),
        "Copy as Path greys: the item has no path of its own"
    );
    assert!(enabled(rows, 5));
    assert_eq!(m.command(&[5]), Command::Delete { erase: true });
    assert_eq!(m.command(&[7]), Command::Properties);
    assert!(matches!(rows[7], MenuItem::Entry { bold: true, .. }));
    for (key, want) in [('e', 0), ('r', 7)] {
        assert_eq!(
            reprisekit::controls::menu::rows_for_key(rows, key).next(),
            Some(want),
            "bin item menu + {key}"
        );
    }
}

/// Copy as Path sits under a file's Copy (under Paste for a folder), live only when the selection has local paths.
#[test]
fn copy_as_path_follows_copy_and_greys_without_local_paths() {
    for local in [true, false] {
        let s = MenuState {
            selection: 1,
            local_paths: local,
            ..Default::default()
        };
        let m = item_menu(&s, ItemKind::File, &[], &[]);
        let rows = m.items();
        let copy = (0..rows.len())
            .find(|&i| label(rows, i) == "Copy")
            .expect("Copy");
        assert_eq!(label(rows, copy + 1), "Copy as Path");
        assert_eq!(m.command(&[copy + 1]), Command::CopyAsPath);
        assert_eq!(enabled(rows, copy + 1), local);
    }
}

/// File leads with Restore over a selection, else Empty Recycle Bin (greyed when empty).
#[test]
fn files_first_row_in_the_recycle_bin_is_restore_or_empty() {
    let bin = |selection, n| MenuState {
        read_only: true,
        selection,
        bin: Some(n),
        ..Default::default()
    };
    let file = |s: &MenuState| (bar_rows(s, 0), command_for(0, &[0], s));

    let (rows, cmd) = file(&bin(1, 3));
    assert_eq!(label(&rows, 0), "Restore");
    assert!(enabled(&rows, 0));
    assert_eq!(cmd, Command::Restore);
    assert!(enabled(&rows, 5), "Properties of the selection");

    let (rows, cmd) = file(&bin(0, 3));
    assert_eq!(label(&rows, 0), "Empty Recycle Bin");
    assert!(enabled(&rows, 0));
    assert_eq!(cmd, Command::EmptyRecycleBin);

    assert!(!enabled(&file(&bin(0, 0)).0, 0), "an empty bin greys it");
}

#[test]
fn the_recycle_bin_deletes_for_good_and_copies_nothing() {
    let s = MenuState {
        read_only: true,
        selection: 1,
        bin: Some(2),
        ..Default::default()
    };
    let file = bar_rows(&s, 0);
    assert_eq!(label(&file, 3), "Delete");
    assert!(enabled(&file, 3));
    assert_eq!(command_for(0, &[3], &s), Command::Delete { erase: true });
    assert!(
        !enabled(&file, 2) && !enabled(&file, 4),
        "Create Shortcut and Rename grey"
    );
    let none = MenuState {
        selection: 0,
        ..s.clone()
    };
    assert!(!enabled(&bar_rows(&none, 0), 3), "nothing to delete");

    let edit = bar_rows(&s, 1);
    assert_eq!(label(&edit, 4), "Copy");
    assert!(!enabled(&edit, 4));
    assert!(enabled(&edit, 3), "Cut takes the item out of the bin");

    let arrange = arrange_menu(&s);
    let items = arrange.items();
    let sorts: Vec<&str> = (0..6).map(|i| label(items, i)).collect();
    assert_eq!(
        sorts,
        [
            "Name",
            "Original Location",
            "Date Deleted",
            "Size",
            "Type",
            "Modified"
        ]
    );
}

#[test]
fn a_scripts_menu_runs_it_in_place_of_open_with_the_default_bold() {
    use reprisefs::program::ScriptOpen::{Run, Terminal};
    let bold =
        |items: &[MenuItem], i: usize| matches!(&items[i], MenuItem::Entry { bold: true, .. });
    let s = MenuState::default();
    let m = item_menu(&s, ItemKind::Script(Terminal), &[], &[]);
    assert_eq!(label(m.items(), 0), "Run");
    assert_eq!(label(m.items(), 1), "Run in Terminal");
    assert_eq!(m.command(&[0]), Command::Run(Run));
    assert_eq!(m.command(&[1]), Command::Run(Terminal));
    assert!(!bold(m.items(), 0) && bold(m.items(), 1));
    assert_eq!(label(m.items(), 2), "Open With", "a script is still a file");
    let m = item_menu(&s, ItemKind::Script(Run), &[], &[]);
    assert!(bold(m.items(), 0) && !bold(m.items(), 1));
    let m = item_menu(&s, ItemKind::File, &[], &[]);
    assert_eq!(
        label(m.items(), 0),
        "Open",
        "a binary or document keeps Open"
    );
}

#[test]
fn open_in_terminal_shows_on_a_folder_and_the_background_of_a_place_on_disk() {
    let rows = |m: &Menu| -> Vec<(String, Command)> {
        (0..m.items().len())
            .map(|i| (label(m.items(), i).to_string(), m.command(&[i])))
            .collect()
    };
    let has = |m: &Menu, cmd: Command| rows(m).contains(&("Open in Terminal".into(), cmd));
    let s = MenuState::default();
    let folder = item_menu(&s, ItemKind::Folder, &[], &[]);
    assert_eq!(
        rows(&folder)[4],
        ("Open in Terminal".into(), Command::OpenTerminal)
    );
    assert!(enabled(folder.items(), 4));
    let back = background_menu(&s);
    assert_eq!(
        rows(&back)[4],
        ("Open in Terminal".into(), Command::OpenTerminalHere)
    );
    for kind in [
        ItemKind::File,
        ItemKind::Launcher { takes_files: true },
        ItemKind::Script(ScriptOpen::Run),
    ] {
        assert!(
            !has(&item_menu(&s, kind, &[], &[]), Command::OpenTerminal),
            "{kind:?}"
        );
    }

    let computer = MenuState {
        read_only: true,
        ..MenuState::default()
    };
    assert!(!has(&background_menu(&computer), Command::OpenTerminalHere));
    let drive = item_menu(&computer, ItemKind::Folder, &[], &[]);
    assert!(!has(&drive, Command::OpenTerminal));
    let bin = MenuState {
        read_only: true,
        bin: Some(1),
        ..MenuState::default()
    };
    assert!(!has(&background_menu(&bin), Command::OpenTerminalHere));
    assert!(!has(
        &item_menu(&bin, ItemKind::Folder, &[], &[]),
        Command::OpenTerminal
    ));
}

#[test]
fn a_lone_folders_menu_pins_or_unpins_it() {
    let pinned = |p| MenuState {
        pinned: p,
        ..MenuState::default()
    };
    let m = item_menu(&pinned(Some(false)), ItemKind::Folder, &[], &[]);
    assert_eq!(label(m.items(), 5), "Pin to Places");
    assert_eq!(m.command(&[5]), Command::Pin(true));
    let m = item_menu(&pinned(Some(true)), ItemKind::Folder, &[], &[]);
    assert_eq!(label(m.items(), 5), "Unpin from Places");
    assert_eq!(m.command(&[5]), Command::Pin(false));
    assert_eq!(label(m.items(), 6), "Disk Usage", "under the pin row");
    let m = item_menu(&pinned(None), ItemKind::Folder, &[], &[]);
    assert_eq!(label(m.items(), 5), "Disk Usage", "no pin row");
}

#[test]
fn a_tree_node_with_a_folder_pins_or_unpins_it() {
    let m = tree_menu(false, true, false, Some(false), DriveRows::default());
    assert_eq!(label(m.items(), 2), "Pin to Places");
    assert_eq!(m.command(&[2]), Command::NodePin(true));
    let m = tree_menu(false, true, false, Some(true), DriveRows::default());
    assert_eq!(label(m.items(), 2), "Unpin from Places");
    assert_eq!(m.command(&[2]), Command::NodePin(false));
    let m = tree_menu(false, true, false, None, DriveRows::default());
    assert!(!(0..m.items().len()).any(|i| matches!(m.command(&[i]), Command::NodePin(_))));
}

#[test]
fn the_recycle_bin_with_nothing_selected_offers_properties() {
    let bin = MenuState {
        read_only: true,
        bin: Some(0),
        ..MenuState::default()
    };
    let live = |m: &Menu| {
        (0..m.items().len())
            .any(|i| m.command(&[i]) == Command::Properties && enabled(m.items(), i))
    };
    assert!(live(&bar_menus(&bin)[0].1), "File > Properties");
    assert!(live(&background_menu(&bin)), "the background's Properties");
    let computer = MenuState {
        read_only: true,
        ..MenuState::default()
    };
    assert!(!live(&background_menu(&computer)), "Computer has none");
}

fn enabled_by_label(items: &[MenuItem], want: &str) -> bool {
    let i = (0..items.len()).find(|&i| label(items, i) == want);
    enabled(items, i.unwrap_or_else(|| panic!("a {want} row")))
}

#[test]
fn a_shell_rows_menu_opens_it_and_has_properties_where_its_place_has_a_sheet() {
    for (place, sheet) in [
        (Place::Documents, true),
        (Place::Home, true),
        (Place::Computer, false),
        (Place::network(), false),
        (Place::RecycleBin, true),
    ] {
        let m = shell_row_menu(&place);
        let rows = m.items();
        let labels: Vec<&str> = (0..rows.len()).map(|i| label(rows, i)).collect();
        assert_eq!(
            labels,
            [
                "Open",
                "Open in New Tab",
                "Open in New Window",
                "Explore",
                "",
                "Properties"
            ],
            "{place:?}"
        );
        assert!(matches!(rows[0], MenuItem::Entry { bold: true, .. }));
        assert_eq!(enabled(rows, 5), sheet, "{place:?}'s Properties");
        assert_eq!(m.command(&[0]), Command::Open);
        assert_eq!(m.command(&[5]), Command::Properties);
    }
}

#[test]
fn the_file_rows_grey_while_only_desktop_rows_are_selected() {
    let only_rows = MenuState {
        selection: 2,
        shell_rows: 2,
        ..Default::default()
    };
    let with_a_file = MenuState {
        selection: 3,
        ..only_rows.clone()
    };
    for (title, want) in [
        (0, "Create Shortcut"),
        (0, "Delete"),
        (0, "Rename"),
        (1, "Cut"),
        (1, "Copy"),
    ] {
        assert!(
            !enabled_by_label(&bar_rows(&only_rows, title), want),
            "{want} greys"
        );
        assert!(
            enabled_by_label(&bar_rows(&with_a_file, title), want),
            "{want} takes the file"
        );
    }
    assert!(enabled_by_label(&bar_rows(&only_rows, 0), "Properties"));
}

#[test]
fn properties_greys_while_the_selected_rows_have_no_sheet() {
    let sheetless = MenuState {
        selection: 1,
        shell_rows: 1,
        sheetless: true,
        ..Default::default()
    };
    assert!(!enabled_by_label(&bar_rows(&sheetless, 0), "Properties"));
    assert!(!enabled_by_label(
        background_menu(&sheetless).items(),
        "Properties"
    ));
    let with_sheet = MenuState {
        sheetless: false,
        ..sheetless.clone()
    };
    assert!(enabled_by_label(&bar_rows(&with_sheet, 0), "Properties"));
    assert!(enabled_by_label(
        background_menu(&with_sheet).items(),
        "Properties"
    ));
}

/// Adds to `out` each access key rows of one level of `tree` share, under `path`. A greyed row
/// counts: a key it shares still moves the lit row onto it.
fn shared_keys(tree: &reprisekit::controls::menu::MenuTree, path: &str, out: &mut Vec<String>) {
    let mut keys: std::collections::BTreeMap<char, Vec<&str>> = Default::default();
    for (i, item) in tree.items().iter().enumerate() {
        let MenuItem::Entry { label, .. } = item else {
            continue;
        };
        if let Some(key) = item.clone().enabled(true).access_key() {
            let same = keys.entry(key).or_default();
            if !same.contains(&label.as_str()) {
                same.push(label);
            }
        }
        if let Some(child) = tree.child(i) {
            shared_keys(child, &format!("{path} > {label}"), out);
        }
    }
    for (key, same) in keys.into_iter().filter(|(_, s)| s.len() > 1) {
        out.push(format!("{path}: '{key}' on {same:?}"));
    }
}

#[test]
fn no_two_rows_of_a_menu_in_any_look_share_an_access_key() {
    let states = [
        MenuState::default(),
        MenuState {
            selection: 1,
            can_paste: true,
            can_undo: Some(reprisefs::undo::Label::Delete),
            can_redo: Some(reprisefs::undo::Label::Delete),
            extract: Some("photos".into()),
            compress: Some("photos.zip".into()),
            local_paths: true,
            disk_image: true,
            relabel: true,
            pinned: Some(false),
            eject: true,
            can_connect: true,
            can_add_favorite: true,
            ..MenuState::default()
        },
        MenuState {
            selection: 1,
            eject: true,
            share: true,
            pinned: Some(true),
            ..MenuState::default()
        },
        MenuState {
            selection: 1,
            print: true,
            edit: true,
            allow_launching: true,
            compress: Some("notes.zip".into()),
            local_paths: true,
            ..MenuState::default()
        },
        MenuState {
            selection: 1,
            print: true,
            edit: true,
            rotate: true,
            background: true,
            compress: Some("photo.zip".into()),
            local_paths: true,
            ..MenuState::default()
        },
        MenuState {
            selection: 2,
            print: true,
            edit: true,
            rotate: true,
            sort_photos: true,
            compress: Some("photos.zip".into()),
            local_paths: true,
            ..MenuState::default()
        },
        MenuState {
            can_paste: true,
            can_undo: Some(reprisefs::undo::Label::Move),
            can_redo: Some(reprisefs::undo::Label::Move),
            sort_photos_here: true,
            sort_files_here: true,
            ..MenuState::default()
        },
        MenuState {
            selection: 1,
            sort_photos: true,
            pinned: Some(false),
            compress: Some("Pictures.zip".into()),
            local_paths: true,
            ..MenuState::default()
        },
        MenuState {
            selection: 1,
            play: true,
            enqueue: true,
            compress: Some("song.zip".into()),
            local_paths: true,
            ..MenuState::default()
        },
        MenuState {
            bin: Some(2),
            selection: 1,
            ..MenuState::default()
        },
        MenuState {
            selection: 1,
            archive: true,
            extract_entries: Some("Downloads".into()),
            into_zip: true,
            read_only: true,
            ..MenuState::default()
        },
    ];
    let apps = [("Notepad".to_string(), None)];
    let targets = [("Desktop".to_string(), true, None)];
    let looks = [false, true].map(|shell| states.clone().map(|s| MenuState { shell, ..s }));
    let mut found = Vec::new();
    for (n, s) in looks.iter().flatten().enumerate() {
        for (title, menu) in bar_menus(s) {
            shared_keys(&menu.tree(), &format!("{n} {title}"), &mut found);
        }
        for expanded in [false, true] {
            let m = tree_folder_menu(expanded, true, true, s, &targets);
            shared_keys(&m.tree(), &format!("{n} tree folder"), &mut found);
        }
        shared_keys(
            &background_menu(s).tree(),
            &format!("{n} background"),
            &mut found,
        );
        shared_keys(
            &organize_menu(s, &no_glyphs).tree(),
            &format!("{n} organize"),
            &mut found,
        );
        let kinds = [
            ItemKind::Folder,
            ItemKind::File,
            ItemKind::Script(ScriptOpen::Run),
            ItemKind::Script(ScriptOpen::Terminal),
            ItemKind::Launcher { takes_files: true },
        ];
        for kind in kinds {
            // A launcher's type never prints or plays, so its Paste has P alone.
            let launcher = matches!(kind, ItemKind::Launcher { .. });
            let s = &MenuState {
                print: s.print && !launcher,
                play: s.play && !launcher,
                ..s.clone()
            };
            let m = item_menu(s, kind, &apps, &targets);
            shared_keys(&m.tree(), &format!("{n} {kind:?}"), &mut found);
        }
    }
    let ejects = [None, Some(false), Some(true)];
    let drives = ejects.map(|eject| DriveRows {
        disk_usage: true,
        eject,
    });
    for drive in [DriveRows::default()].into_iter().chain(drives) {
        for pinned in [None, Some(false), Some(true)] {
            let m = tree_menu(true, true, true, pinned, drive);
            shared_keys(&m.tree(), &format!("tree {drive:?} {pinned:?}"), &mut found);
        }
    }
    shared_keys(
        &views_menu(Mode::Icons, &no_glyphs).tree(),
        "views",
        &mut found,
    );
    let drop = drop_menu(DropOp::Move, repriseapp::Actions::ALL);
    shared_keys(&drop.tree(), "drop", &mut found);
    assert!(
        found.is_empty(),
        "rows sharing an access key:\n{}",
        found.join("\n")
    );
}

#[test]
fn a_compressed_folder_of_a_zip_that_takes_files_pastes_and_makes_new_items() {
    let s = MenuState {
        archive: true,
        read_only: true,
        into_zip: true,
        can_paste: true,
        ..MenuState::default()
    };
    let back = background_menu(&s);
    assert!(enabled_by_label(back.items(), "Paste"));
    assert!(!enabled_by_label(back.items(), "Paste Shortcut"));
    assert!(enabled_by_label(back.items(), "New"));
    assert!(enabled_by_label(&bar_rows(&s, 1), "Paste"));
    assert!(enabled_by_label(
        organize_menu(&s, &no_glyphs).items(),
        "Paste"
    ));
    for (row, live) in [
        ("Folder", true),
        ("Shortcut...", false),
        ("Text Document", true),
        ("Compressed (zipped) Folder", true),
    ] {
        assert_eq!(enabled_by_label(new_menu(&s).items(), row), live, "{row}");
    }
    let shut = MenuState {
        into_zip: false,
        ..s
    };
    assert!(!enabled_by_label(background_menu(&shut).items(), "Paste"));
    assert!(!enabled_by_label(background_menu(&shut).items(), "New"));
    assert!(!enabled_by_label(
        organize_menu(&shut, &no_glyphs).items(),
        "Paste"
    ));
}

/// The rows `m` gives an icon, by label, submenu rows included.
fn worn(m: &Menu) -> Vec<String> {
    let tree = m.tree();
    let mut out = Vec::new();
    for (i, item) in m.items().iter().enumerate() {
        if let MenuItem::Entry {
            label,
            icon: Some(_),
            ..
        } = item
        {
            out.push(label.replace('&', ""));
        }
        if let Some(sub) = tree.child(i) {
            for item in sub.items() {
                if let MenuItem::Entry {
                    label,
                    icon: Some(_),
                    ..
                } = item
                {
                    out.push(format!("> {}", label.replace('&', "")));
                }
            }
        }
    }
    out
}

fn some_glyph(_: CmdGlyph) -> Option<Canvas> {
    Some(Canvas::new(16, 16))
}

#[test]
fn organize_puts_glyphs_on_the_clipboard_rows_layout_delete_and_the_hidden_panes() {
    let state = MenuState {
        layout: [false, false, false, true],
        ..MenuState::default()
    };
    assert_eq!(
        worn(&organize_menu(&state, &some_glyph)),
        [
            "Cut",
            "Copy",
            "Paste",
            "Layout",
            "> Details pane",
            "> Preview pane",
            "Delete"
        ],
        "the shown navigation pane keeps its check in place of a glyph"
    );
    assert_eq!(
        worn(&organize_menu(&state, &no_glyphs)),
        Vec::<String>::new()
    );
}

#[test]
fn every_views_row_wears_its_glyph_and_the_current_one_stays_checked() {
    let m = views_menu(Mode::Details, &some_glyph);
    assert_eq!(worn(&m).len(), 6);
    let MenuItem::Entry { checked, .. } = &m.items()[5] else {
        panic!("not an entry");
    };
    assert!(checked, "Details is the current mode");
}

#[test]
fn a_text_files_menu_has_edit_under_print_and_copy_as_path_under_copy() {
    let s = MenuState {
        print: true,
        edit: true,
        local_paths: true,
        ..MenuState::default()
    };
    let m = item_menu(&s, ItemKind::File, &[], &[]);
    assert_eq!(label(m.items(), 2), "Edit");
    assert_eq!(m.command(&[2]), Command::Edit);
    assert_eq!(label(m.items(), 3), "Open With");
    let at = (0..m.items().len())
        .find(|&i| m.command(&[i]) == Command::CopyAsPath)
        .expect("Copy as Path");
    assert_eq!(label(m.items(), at - 1), "Copy");
    assert!(enabled(m.items(), at));
}

#[test]
fn arrange_icons_by_gives_each_row_its_own_access_key() {
    for (songs, pictures, rows) in [
        (&[][..], false, 7),
        (&[Field::Length], false, 8),
        (&crate::settings::SONG_FIELDS, false, 12),
        (&crate::settings::SONG_FIELDS, true, 14),
    ] {
        let arrange = arrange_menu(&MenuState {
            songs: songs.to_vec(),
            pictures,
            ..MenuState::default()
        });
        let mut keys: Vec<char> = (arrange.items().iter())
            .filter_map(|i| match i {
                MenuItem::Entry {
                    label,
                    mnemonic: Some(at),
                    ..
                } => label.chars().nth(*at)?.to_lowercase().next(),
                _ => None,
            })
            .collect();
        assert_eq!(keys.len(), rows);
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), rows, "songs {songs:?}, pictures {pictures}");
    }
}

#[test]
fn a_music_folders_arrange_icons_by_sorts_artist_album_and_length_after_modified() {
    let s = MenuState {
        songs: crate::settings::SONG_FIELDS[2..].to_vec(),
        sort: (2, true),
        sort_cols: vec![
            Some(0),
            Some(4),
            Some(5),
            Some(6),
            Some(1),
            Some(2),
            Some(3),
        ],
        ..MenuState::default()
    };
    let arrange = arrange_menu(&s);
    let rows: Vec<(String, Command)> = (4..7)
        .map(|i| {
            (
                label(arrange.items(), i).replace('&', ""),
                arrange.command(&[i]),
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            ("Artist".to_string(), Command::Sort(1)),
            ("Album".to_string(), Command::Sort(2)),
            ("Length".to_string(), Command::Sort(3)),
        ]
    );
    let MenuItem::Entry { checked, .. } = &arrange.items()[5] else {
        panic!("Album's row")
    };
    assert!(checked, "sorted by Album, its row carries the bullet");
}

#[test]
fn a_videos_folders_arrange_icons_by_adds_length_alone() {
    let arrange = arrange_menu(&MenuState {
        songs: vec![Field::Length],
        sort_cols: vec![Some(0), Some(2), Some(3), Some(4), Some(1)],
        ..MenuState::default()
    });
    assert_eq!(label(arrange.items(), 4).replace('&', ""), "Length");
    assert_eq!(arrange.command(&[4]), Command::Sort(1));
    assert_eq!(arrange.items()[5], MenuItem::Separator);
}

#[test]
fn a_picture_folders_arrange_icons_by_ends_in_date_taken_and_dimensions() {
    let s = MenuState {
        pictures: true,
        sort_cols: [0, 3, 4, 5, 1, 2].map(Some).to_vec(),
        ..MenuState::default()
    };
    let arrange = arrange_menu(&s);
    let rows = [4, 5].map(|i| {
        let label = label(arrange.items(), i).replace('&', "");
        (label, arrange.command(&[i]))
    });
    assert_eq!(
        rows,
        [
            ("Date Taken".to_string(), Command::Sort(1)),
            ("Dimensions".to_string(), Command::Sort(2)),
        ]
    );
}

/// Every row of `m` and its submenus that shows a shortcut, as (label, shortcut).
fn keyed_rows(m: &Menu) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (i, item) in m.items().iter().enumerate() {
        if let MenuItem::Entry {
            label,
            shortcut: Some(s),
            ..
        } = item
        {
            out.push((label.clone(), s.clone()));
        }
        if let Some(sub) = m.at(&[i]) {
            out.extend(keyed_rows(sub));
        }
    }
    out
}

#[test]
fn the_menu_bar_shows_the_keys_that_run_its_rows() {
    let s = MenuState {
        selection: 1,
        ..Default::default()
    };
    let shown: Vec<_> = bar_menus(&s)
        .iter()
        .flat_map(|(_, m)| keyed_rows(m))
        .collect();
    let want = [
        ("Folder", "Ctrl+Shift+N"),
        ("New Window", "Ctrl+N"),
        ("Undo", "Ctrl+Z"),
        ("Redo", "Ctrl+Y"),
        ("Cut", "Ctrl+X"),
        ("Copy", "Ctrl+C"),
        ("Paste", "Ctrl+V"),
        ("Select All", "Ctrl+A"),
        ("Favorites", "Ctrl+I"),
        ("Hidden Items", "Ctrl+H"),
        ("Back", "Alt+Left"),
        ("Forward", "Alt+Right"),
    ];
    let want: Vec<_> = want.map(|(l, s)| (l.to_string(), s.to_string())).into();
    assert_eq!(shown, want);
}

#[test]
fn new_rows_wear_their_icons_row_by_row_past_the_templates() {
    let icon = |w| Some(Canvas::new(w, 1));
    let s = MenuState {
        templates: vec![reprisefs::templates::Template {
            path: "/t/Report.odt".into(),
            label: "Report".into(),
        }],
        new_icons: vec![icon(1), None, None, icon(4), icon(5), icon(6)],
        ..MenuState::default()
    };
    let worn: Vec<Option<u32>> = (new_menu(&s).items().iter())
        .map(|it| match it {
            MenuItem::Entry { icon, .. } => icon.as_ref().map(|c| c.width),
            _ => None,
        })
        .collect();
    assert_eq!(worn, [Some(1), None, None, Some(4), Some(5), Some(6)]);
}
