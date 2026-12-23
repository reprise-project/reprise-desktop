use super::*;

/// The tree menu's Delete, Cut and Copy take the node's folder, not the file selected in the view.
#[test]
fn the_tree_menus_file_rows_take_the_node() {
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::Builder::new()
        .prefix("treemenu")
        .tempdir()
        .expect("a temp dir");
    let dir = home.path().join("folder");
    let sub = dir.join("Reports");
    std::fs::create_dir_all(&sub).expect("mkdir");
    std::fs::write(dir.join("a.txt"), "1").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.clone()), &mut ctx);
    ex.folders.show_hidden = true;
    ex.sv
        .selection
        .set_only(ex.items.iter().position(|it| it.name == "a.txt"));
    ex.build_tree(&mut ctx);
    ex.tree_follow(&Place::Folder(sub.clone()), &mut ctx);
    assert_eq!(ex.node_folder(), Some((sub.clone(), "Reports".to_string())));
    ex.node_menu(&mut ctx);

    let reply = ex.run(Command::NodeCopy, &mut ctx);
    assert_eq!(reply.copy_files.map(|c| c.paths), Some(vec![sub.clone()]));

    ex.run(Command::NodeDelete { erase: false }, &mut ctx);
    match ex.dialog() {
        Some(Dialog::Confirm(c)) => assert_eq!(c.paths, vec![sub.clone()]),
        other => panic!("no confirm box: {:?}", other.is_some()),
    }
    assert!(sub.exists());
    assert!(dir.join("a.txt").exists());
}

/// Shift+Delete on a Folders node asks to delete the folder for good, as it does in the list;
/// Delete asks to send it to the Recycle Bin.
#[test]
fn shift_delete_on_a_folders_node_asks_to_erase_it() {
    use reprisekit::textedit::keysym;
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let dir = home.path().join("folder");
    let sub = dir.join("Reports");
    std::fs::create_dir_all(&sub).expect("mkdir");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.clone()), &mut ctx);
    ex.folders.show_hidden = true;
    ex.build_tree(&mut ctx);
    ex.tree_follow(&Place::Folder(sub.clone()), &mut ctx);
    ex.tree.selected = ex.tree_path_of(&Place::Folder(sub.clone()));
    ex.focus = crate::Focus::Tree;

    let asked = |ex: &mut Explorer, ctx: &mut Ctx, shift: bool| {
        let mods = repriseapp::Mods {
            shift,
            ..Default::default()
        };
        let k = repriseapp::KeyInput {
            sym: keysym::DELETE,
            utf8: None,
            mods,
            edit: reprisekit::textedit::key_for(keysym::DELETE, false, shift, None),
        };
        ex.key(k, ctx);
        crate::tests::wake_until(ex, ctx, |ex| ex.dialog().is_some());
        let erase = match ex.dialog() {
            Some(Dialog::Confirm(c)) if c.paths == [sub.clone()] => c.erase,
            _ => panic!("no confirm box for the node"),
        };
        ex.dismiss_up(ctx);
        erase
    };
    assert!(
        !asked(&mut ex, &mut ctx, false),
        "Delete recycles the folder"
    );
    assert!(
        asked(&mut ex, &mut ctx, true),
        "Shift+Delete erases the folder"
    );
    assert!(sub.exists());
}

/// With the Folders tree focused on the folder shown, the file keys and the menus' file rows act on
/// that folder, never on the files selected in the list.
#[test]
fn file_commands_in_the_tree_act_on_the_shown_folder_not_on_the_lists_selection() {
    use crate::menus;
    use reprisekit::textedit::keysym;
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let dir = home.path().join("folder");
    std::fs::create_dir_all(&dir).expect("mkdir");
    std::fs::write(dir.join("a.txt"), "1").expect("write");
    let mut ctx = test_ctx();
    let here = Place::Folder(dir.clone());
    let mut ex = crate::tests::test_explorer(here.clone(), &mut ctx);
    ex.folders.show_hidden = true;
    ex.build_tree(&mut ctx);
    ex.tree_follow(&here, &mut ctx);
    ex.tree.selected = ex.tree_path_of(&here);
    ex.sv.selection.set_only(Some(0));
    ex.focus = crate::Focus::Tree;

    let press = |ex: &mut Explorer, ctx: &mut Ctx, sym: u32, ctrl: bool, shift: bool, alt: bool| {
        let mods = repriseapp::Mods { ctrl, shift, alt };
        let k = repriseapp::KeyInput {
            sym,
            utf8: None,
            mods,
            edit: reprisekit::textedit::key_for(sym, ctrl, shift, None),
        };
        ex.key(k, ctx)
    };
    let asked = |ex: &mut Explorer, ctx: &mut Ctx| {
        crate::tests::wake_until(ex, ctx, |ex| ex.dialog().is_some());
        let about = match ex.dialog() {
            Some(Dialog::Confirm(c)) => (c.paths.clone(), c.erase),
            _ => panic!("no confirm box"),
        };
        ex.dismiss_up(ctx);
        about
    };
    for shift in [false, true] {
        press(&mut ex, &mut ctx, keysym::DELETE, false, shift, false);
        assert_eq!(asked(&mut ex, &mut ctx), (vec![dir.clone()], shift));
    }
    for sym in ['c', 'x'] {
        let reply = press(&mut ex, &mut ctx, sym as u32, true, false, false);
        let taken = reply.copy_files.map(|c| c.paths);
        assert_eq!(taken, Some(vec![dir.clone()]), "Ctrl+{sym}");
    }
    let path = press(&mut ex, &mut ctx, 'C' as u32, true, true, false).copy;
    let want = reprisefs::ops::shell_paths([dir.as_path()]);
    assert_eq!(path, Some(want), "Copy as Path");
    press(&mut ex, &mut ctx, keysym::RETURN, false, false, true);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.props.is_some());
    let shown = ex.props.take().map(|p| p.info.path);
    assert_eq!(shown, Some(dir.clone()), "Alt+Enter");

    let state = ex.bar_menu_state();
    let bars: Vec<crate::commands::Menu> = menus::bar_menus(&state)
        .into_iter()
        .map(|(_, m)| m)
        .chain([menus::organize_menu(&state, &menus::no_glyphs)])
        .collect();
    let live: Vec<Command> = (bars.iter())
        .flat_map(|m| {
            (0..m.items().len())
                .filter(|&i| {
                    matches!(
                        m.items()[i],
                        reprisekit::controls::menu::MenuItem::Entry { enabled: true, .. }
                    )
                })
                .map(|i| m.command(&[i]))
        })
        .collect();
    for on_list in [
        Command::Cut,
        Command::Copy,
        Command::Delete { erase: false },
        Command::Rename,
        Command::Properties,
        Command::CreateShortcut,
        Command::CopyTo,
        Command::MoveTo,
        Command::Open,
        Command::Print,
    ] {
        assert!(!live.contains(&on_list), "{on_list:?} acts on the list");
    }
    let deletes = live
        .iter()
        .filter(|c| **c == Command::NodeDelete { erase: false });
    assert_eq!(
        deletes.count(),
        2,
        "File's and Organize's Delete take the node"
    );

    ex.focus = crate::Focus::View;
    press(&mut ex, &mut ctx, keysym::DELETE, false, false, false);
    assert_eq!(
        asked(&mut ex, &mut ctx).0,
        [dir.join("a.txt")],
        "in the list"
    );
    assert!(dir.join("a.txt").exists());
}

fn press_in_the_tree(ex: &mut Explorer, ctx: &mut Ctx, sym: u32, ctrl: bool, shift: bool) {
    let k = repriseapp::KeyInput {
        sym,
        utf8: None,
        mods: repriseapp::Mods {
            ctrl,
            shift,
            alt: false,
        },
        edit: reprisekit::textedit::key_for(sym, ctrl, shift, None),
    };
    ex.key(k, ctx);
}

/// Select All and Invert Selection from the Folders tree take the keyboard to the files, so Delete
/// asks about them and not about the tree's folder.
#[test]
fn delete_after_select_all_in_the_tree_asks_about_the_files() {
    use reprisekit::textedit::keysym;
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let dir = home.path().join("folder");
    std::fs::create_dir_all(&dir).expect("mkdir");
    let files = [dir.join("a.txt"), dir.join("b.txt")];
    for f in &files {
        std::fs::write(f, "1").expect("write");
    }
    let mut ctx = test_ctx();
    let here = Place::Folder(dir.clone());
    let mut ex = crate::tests::test_explorer(here.clone(), &mut ctx);
    ex.folders.show_hidden = true;
    ex.build_tree(&mut ctx);
    ex.tree_follow(&here, &mut ctx);
    ex.tree.selected = ex.tree_path_of(&here);
    for invert in [false, true] {
        ex.sv.selection.clear();
        ex.focus = crate::Focus::Tree;
        match invert {
            true => drop(ex.run(Command::InvertSelection, &mut ctx)),
            false => press_in_the_tree(&mut ex, &mut ctx, 'a' as u32, true, false),
        }
        assert_eq!(ex.focus, crate::Focus::View, "invert: {invert}");
        press_in_the_tree(&mut ex, &mut ctx, keysym::DELETE, false, false);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some());
        match ex.dialog() {
            Some(Dialog::Confirm(c)) => assert_eq!(c.paths, files, "invert: {invert}"),
            _ => panic!("no confirm box"),
        }
        ex.dismiss_up(&mut ctx);
    }
}

/// With the delete confirmation off, Delete and Shift+Delete in the Folders tree still ask, and
/// once the folder went the same key again deletes nothing.
#[test]
fn a_tree_delete_asks_with_the_confirmation_off_and_a_second_press_deletes_nothing() {
    use reprisekit::controls::form;
    use reprisekit::textedit::keysym;
    let _guard = lock(&TRASH_ENV);
    for shift in [false, true] {
        let home = tempfile::tempdir().expect("a temp dir");
        let data_home = DataHome::set(home.path());
        data_home.recycle_bin("confirm = false\n");
        let up = home.path().join("up");
        let dir = up.join("folder");
        std::fs::create_dir_all(&dir).expect("mkdir");
        std::fs::write(dir.join("a.txt"), "1").expect("write");
        std::fs::write(up.join("keep.txt"), "1").expect("write");
        let mut ctx = test_ctx();
        let here = Place::Folder(dir.clone());
        let mut ex = crate::tests::test_explorer(here.clone(), &mut ctx);
        ex.folders.show_hidden = true;
        ex.build_tree(&mut ctx);
        ex.tree_follow(&here, &mut ctx);
        ex.tree.selected = ex.tree_path_of(&here);
        ex.sv.selection.set_only(Some(0));
        ex.focus = crate::Focus::Tree;

        press_in_the_tree(&mut ex, &mut ctx, keysym::DELETE, false, shift);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some());
        match ex.dialog() {
            Some(Dialog::Confirm(c)) => {
                assert_eq!((&c.paths[..], c.erase), (&[dir.clone()][..], shift));
            }
            _ => panic!("no confirm box, shift: {shift}"),
        }
        assert!(dir.exists(), "nothing goes before Yes");
        ex.dialog_outcome(form::Event::Default, &mut ctx);
        ex.finish_puts(&mut ctx);
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.place != here);
        assert!(!dir.exists());
        assert_eq!(ex.place, Place::Folder(up.clone()));
        assert_eq!(ex.focus, crate::Focus::View);

        press_in_the_tree(&mut ex, &mut ctx, keysym::DELETE, false, shift);
        ex.finish_puts(&mut ctx);
        assert!(ex.dialog().is_none(), "nothing to ask about");
        assert!(up.join("keep.txt").exists(), "shift: {shift}");
    }
}

/// The delete of a folder from its Folders node in a window showing an archive inside it takes the
/// keyboard out of the tree too.
#[test]
fn deleting_the_folder_of_the_archive_shown_leaves_the_tree() {
    use reprisekit::controls::form;
    use reprisekit::textedit::keysym;
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let dir = home.path().join("up").join("folder");
    std::fs::create_dir_all(&dir).expect("mkdir");
    let mut ctx = test_ctx();
    let node = Place::Folder(dir.clone());
    let mut ex = crate::tests::test_explorer(node.clone(), &mut ctx);
    ex.folders.show_hidden = true;
    ex.build_tree(&mut ctx);
    ex.tree_follow(&node, &mut ctx);
    ex.tree.selected = ex.tree_path_of(&node);
    ex.focus = crate::Focus::Tree;
    press_in_the_tree(&mut ex, &mut ctx, keysym::DELETE, false, false);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some());
    ex.place = Place::Archive(dir.join("a.zip"), "in".into());
    ex.dialog_outcome(form::Event::Default, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(!dir.exists());
    assert_eq!(ex.focus, crate::Focus::View);
}

/// Yes to the delete of a Folders node that is neither the folder shown nor above it leaves the
/// keyboard in the tree and the view's selection as it was.
#[test]
fn deleting_another_folder_in_the_tree_keeps_the_views_selection() {
    use reprisekit::controls::form;
    use reprisekit::textedit::keysym;
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let shown = home.path().join("shown");
    let other = shown.join("Reports");
    std::fs::create_dir_all(&other).expect("mkdir");
    for name in ["a.txt", "b.txt"] {
        std::fs::write(shown.join(name), "1").expect("write");
    }
    let mut ctx = test_ctx();
    let here = Place::Folder(shown.clone());
    let mut ex = crate::tests::test_explorer(here.clone(), &mut ctx);
    ex.folders.show_hidden = true;
    ex.build_tree(&mut ctx);
    ex.tree_follow(&Place::Folder(other.clone()), &mut ctx);
    ex.tree.selected = ex.tree_path_of(&Place::Folder(other.clone()));
    ex.sv.selection.set_only(Some(2));
    ex.focus = crate::Focus::Tree;

    press_in_the_tree(&mut ex, &mut ctx, keysym::DELETE, false, false);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some());
    match ex.dialog() {
        Some(Dialog::Confirm(c)) => assert_eq!(c.paths, std::slice::from_ref(&other)),
        _ => panic!("no confirm box"),
    }
    ex.dialog_outcome(form::Event::Default, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(!other.exists());
    assert_eq!(ex.place, here);
    assert_eq!(ex.focus, crate::Focus::Tree);
    let picked = ex.sv.selection.single().map(|i| ex.items[i].name.clone());
    assert_eq!(picked.as_deref(), Some("b.txt"));
}

/// Home is no plain folder in the tree, so nothing cuts or deletes it, but Properties is its sheet.
#[test]
fn properties_on_homes_node_opens_homes_sheet() {
    use reprisekit::textedit::keysym;
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Home, &mut ctx);
    ex.build_tree(&mut ctx);
    ex.tree.selected = ex.tree_path_of(&Place::Home);
    ex.focus = crate::Focus::Tree;
    let node = ex.bar_menu_state().node.expect("the node's rows");
    assert_eq!((node.folder, node.sheet), (false, true));
    let k = repriseapp::KeyInput {
        sym: keysym::RETURN,
        utf8: None,
        mods: repriseapp::Mods {
            alt: true,
            ..Default::default()
        },
        edit: None,
    };
    ex.key(k, &mut ctx);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.props.is_some());
    let home = Place::Home.path().and_then(|p| p.canonicalize().ok());
    assert_eq!(ex.props.as_ref().map(|p| p.info.path.clone()), home);
}

/// A delete prompt wears a prompt's caption (no icon, close box alone); Properties the ? box; the window its own.
#[test]
fn a_delete_prompt_has_the_prompt_caption() {
    use repriseapp::Caption;
    let _guard = lock(&TRASH_ENV);
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("a.txt"), "1").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.sv.selection.set_only(Some(0));
    ex.run(Command::Delete { erase: false }, &mut ctx);
    assert!(
        matches!(ex.dialog(), Some(Dialog::Confirm(_))),
        "Delete asks"
    );
    assert_eq!(ex.caption(crate::dialogs::DIALOG), Caption::Prompt);
    assert_eq!(ex.caption(crate::props_dialog::PROPS), Caption::Help);
    assert_eq!(ex.caption(repriseapp::MAIN), Caption::Window);
}

/// A press on Yes holds the delete prompt up with Yes drawn pressed, through a redraw; the release
/// over Yes answers it. A press dragged off Yes and released answers nothing.
#[test]
fn the_delete_prompt_answers_on_the_release_over_its_button() {
    use reprisekit::controls::dlgtemplate::BUTTON_IDS;
    use reprisekit::raster::Canvas;
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let dir = home.path().join("folder");
    std::fs::create_dir(&dir).expect("mkdir");
    std::fs::write(dir.join("a.txt"), "1").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.clone()), &mut ctx);
    ex.sv.selection.set_only(Some(0));
    ex.run(Command::Delete { erase: false }, &mut ctx);
    let r = ex.box_form(ctx.size).expect("the prompt's form");
    let r = r.item(BUTTON_IDS[0]).expect("Yes").rect;
    let yes = (r.x + r.width / 2, r.y + r.height / 2);
    let off = (2, 2);
    let draw = |ex: &Explorer, ctx: &repriseapp::Ctx| {
        let mut c = Canvas::new(ctx.size.0 as u32, ctx.size.1 as u32);
        ex.draw_dialog(&mut c, ctx);
        c
    };
    let up = |ex: &Explorer| matches!(ex.dialog(), Some(Dialog::Confirm(_)));
    let still = draw(&ex, &ctx);

    ex.dialog_event(pointer_press(yes), &mut ctx);
    let motion = repriseapp::PointerInput::Motion { x: off.0, y: off.1 };
    ex.dialog_event(repriseapp::Event::Pointer(motion), &mut ctx);
    ex.dialog_event(pointer_release(off), &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(up(&ex), "a release off Yes leaves the prompt up");
    assert!(dir.join("a.txt").exists(), "a release off Yes keeps a.txt");
    assert!(draw(&ex, &ctx) == still, "Yes is drawn raised again");

    ex.dialog_event(pointer_press(yes), &mut ctx);
    assert!(up(&ex), "the press keeps the prompt up");
    assert!(draw(&ex, &ctx) != still, "Yes is drawn pressed");
    assert!(
        draw(&ex, &ctx) != still,
        "Yes stays pressed through a redraw"
    );
    ex.dialog_event(pointer_release(yes), &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(
        ex.dialog().is_none(),
        "the release over Yes answers the prompt"
    );
    assert!(
        !dir.join("a.txt").exists(),
        "Yes sends a.txt to the Recycle Bin"
    );
}

/// Right moves the delete prompt's focus from Yes to No, and Enter presses No: the prompt closes, the file stays.
#[test]
fn an_arrow_moves_the_delete_prompt_s_focus_and_enter_presses_it() {
    let _guard = lock(&TRASH_ENV);
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("a.txt"), "1").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.sv.selection.set_only(Some(0));
    ex.run(Command::Delete { erase: false }, &mut ctx);
    assert!(
        matches!(ex.dialog(), Some(Dialog::Confirm(_))),
        "Delete asks"
    );
    ex.dialog_event(right(), &mut ctx);
    assert!(
        matches!(ex.dialog(), Some(Dialog::Confirm(_))),
        "Right leaves the prompt up"
    );
    ex.dialog_event(enter(), &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.dialog().is_none(), "Enter on No closes the prompt");
    assert!(dir.path().join("a.txt").exists(), "Enter on No keeps a.txt");
}

/// Shift+Delete's prompt opens on No, so Enter keeps the file; Delete's opens on Yes.
#[test]
fn enter_on_the_shift_delete_prompt_keeps_the_file() {
    use reprisekit::controls::dlgtemplate::BUTTON_IDS;
    let _guard = lock(&TRASH_ENV);
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("a.txt"), "1").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.sv.selection.set_only(Some(0));
    let size = ctx.size;
    let focused = |ex: &Explorer| {
        let f = ex.box_form(size).expect("the prompt's form");
        f.focus().map(|i| f.items[i].id)
    };
    ex.run(Command::Delete { erase: false }, &mut ctx);
    assert_eq!(focused(&ex), Some(BUTTON_IDS[0]), "Delete opens on Yes");
    ex.take_up();
    ex.run(Command::Delete { erase: true }, &mut ctx);
    assert_eq!(
        focused(&ex),
        Some(BUTTON_IDS[1]),
        "Shift+Delete opens on No"
    );
    ex.dialog_event(enter(), &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.dialog().is_none(), "Enter closes the prompt");
    assert!(dir.path().join("a.txt").exists(), "Enter keeps a.txt");
}

#[test]
fn the_shift_delete_prompt_says_the_items_go_for_good() {
    let _guard = lock(&TRASH_ENV);
    let dir = tempfile::tempdir().expect("a temp dir");
    for name in ["a.txt", "b.txt"] {
        std::fs::write(dir.path().join(name), "1").expect("write");
    }
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let mut asked = |ex: &mut Explorer, picked: &[usize]| {
        ex.sv.selection.set = picked.iter().copied().collect();
        ex.run(Command::Delete { erase: true }, &mut ctx);
        let Some(Dialog::Confirm(c)) = ex.dialog() else {
            panic!("the prompt is up")
        };
        let text = c.text.clone();
        ex.take_up();
        text
    };
    assert_eq!(
        asked(&mut ex, &[0]),
        "Are you sure you want to permanently delete 'a.txt'?"
    );
    assert_eq!(
        asked(&mut ex, &[0, 1]),
        "Are you sure you want to permanently delete these 2 items?"
    );
}

/// A drive's node offers no file rows: Cut, Copy and Delete do nothing.
#[test]
fn the_tree_menus_file_rows_skip_a_drive() {
    let home = tempfile::Builder::new()
        .prefix("treedrive")
        .tempdir()
        .expect("a temp dir");
    let dir = home.path().join("folder");
    let stick = dir.join("Stick");
    std::fs::create_dir_all(&stick).expect("mkdir");
    std::fs::write(stick.join("a.txt"), "1").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.clone()), &mut ctx);
    ex.folders.show_hidden = true;
    ex.build_tree(&mut ctx);
    ex.tree_follow(&Place::Folder(stick.clone()), &mut ctx);
    assert!(ex.node_folder().is_some(), "a plain folder has file rows");

    ex.drive_mounts = vec![stick.clone()];
    assert_eq!(ex.node_folder(), None);
    ex.node_menu(&mut ctx);
    assert!(ex.run(Command::NodeCut, &mut ctx).copy_files.is_none());
    ex.run(Command::NodeDelete { erase: false }, &mut ctx);
    assert!(ex.dialog().is_none(), "Delete opens no confirm box");
    assert!(stick.join("a.txt").exists());
}

/// A removable drive's node has the rows its icon in Computer has.
#[test]
fn the_tree_menu_of_a_removable_drive_opens_its_sheet_and_disk_usage_and_ejects_it() {
    use reprisefs::itemmenu::Verb;
    use reprisefs::udisks::{Disk, Snapshot, Volume};
    let home = tempfile::Builder::new()
        .prefix("treestick")
        .tempdir()
        .expect("a temp dir");
    let dir = home.path().join("folder");
    let stick = dir.join("Stick");
    std::fs::create_dir_all(&stick).expect("mkdir");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.clone()), &mut ctx);
    ex.folders.show_hidden = true;
    ex.build_tree(&mut ctx);
    ex.tree_follow(&Place::Folder(stick.clone()), &mut ctx);
    ex.drive_mounts = vec![stick.clone()];
    ex.volumes = Snapshot {
        disks: vec![Disk {
            path: "/drives/stick".into(),
            removable: true,
            ..Default::default()
        }],
        volumes: vec![Volume {
            path: "/block/sdz1".into(),
            device: "/dev/sdz1".into(),
            disk: Some("/drives/stick".into()),
            mounts: vec![stick.clone()],
            ..Default::default()
        }],
        ..Default::default()
    };

    let (menu, _) = ex.node_menu(&mut ctx);
    let noted = ex.node_volume.as_ref().map(|v| v.path.as_str());
    assert_eq!(noted, Some("/block/sdz1"), "what Eject takes off");
    let live = |cmd: Command| {
        (0..menu.items().len()).any(|i| {
            menu.command(&[i]) == cmd
                && matches!(
                    &menu.items()[i],
                    reprisekit::controls::menu::MenuItem::Entry { enabled: true, .. }
                )
        })
    };
    for cmd in [
        Command::Node(Verb::DiskUsage),
        Command::Node(Verb::Eject),
        Command::NodeProperties,
    ] {
        assert!(live(cmd.clone()), "{cmd:?}");
    }
    let usage = ex.run(Command::Node(Verb::DiskUsage), &mut ctx);
    assert_eq!(
        usage.spawn[0].last().map(PathBuf::from),
        Some(stick.clone()),
        "Disk Usage on the drive"
    );
    ex.run(Command::NodeProperties, &mut ctx);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.props.is_some());
}

#[test]
fn delete_trashes_the_selection_and_undo_restores_it() {
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let dir = home.path().join("folder");
    std::fs::create_dir(&dir).expect("mkdir");
    std::fs::write(dir.join("a.txt"), "1").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.clone()), &mut ctx);
    ex.sv.selection.set_only(Some(0));

    ex.run(Command::Delete { erase: false }, &mut ctx);
    assert!(ex.dialog().is_some());
    assert!(dir.join("a.txt").exists());

    ex.delete_now(&[dir.join("a.txt")], &[], &mut ctx);
    ex.finish_puts(&mut ctx);

    assert!(!dir.join("a.txt").exists());
    assert_eq!(
        std::fs::read_dir(home.path().join("Trash/files"))
            .expect("the trash")
            .count(),
        1
    );
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::Delete));
    assert!(ex.items.is_empty(), "the view re-listed without it");

    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);

    assert_eq!(
        std::fs::read_to_string(dir.join("a.txt")).expect("read"),
        "1"
    );
    assert_eq!(ex.items.len(), 1, "the view re-listed with it back");
    assert_eq!(ex.sv.selection.set, [0].into(), "a.txt is the selection");
    assert_eq!(ex.undo, None);
}

/// A delete that makes room in a full Recycle Bin (1% of the drive here) erases its oldest item, and
/// that item's Undo leaves the stack with it instead of failing on the erased one.
#[test]
fn a_delete_that_purges_the_bin_drops_the_purged_items_undo() {
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let data_home = DataHome::set(home.path());
    data_home.recycle_bin("max_percent = 1\n");
    let dir = home.path().join("folder");
    std::fs::create_dir(&dir).expect("mkdir");
    let cap = reprisefs::bincap::drive_size(home.path()) / 100;
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.clone()), &mut ctx);
    for name in ["a.iso", "b.iso", "c.iso"] {
        let path = dir.join(name);
        std::fs::File::create(&path)
            .and_then(|f| f.set_len(cap * 2 / 5))
            .expect("a sparse file");
        ex.delete_now(&[path], &[], &mut ctx);
        ex.finish_puts(&mut ctx);
    }
    let trashed: Vec<_> = std::fs::read_dir(home.path().join("Trash/files"))
        .expect("the trash")
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert_eq!(trashed.len(), 2, "the oldest was erased: {trashed:?}");
    assert!(!trashed.iter().any(|n| n == "a.iso"));

    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);
    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);

    assert!(dir.join("b.iso").exists() && dir.join("c.iso").exists());
    assert_eq!(ex.undo, None, "a.iso's undo went with it");
    assert!(ex.dialog().is_none(), "no error box");
}

#[test]
fn undoing_a_delete_that_erased_its_own_first_items_puts_back_the_rest() {
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let data_home = DataHome::set(home.path());
    data_home.recycle_bin("max_percent = 1\n");
    let dir = home.path().join("folder");
    std::fs::create_dir(&dir).expect("mkdir");
    let cap = reprisefs::bincap::drive_size(home.path()) / 100;
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.clone()), &mut ctx);
    let paths: Vec<_> = ["z.iso", "a.iso", "m.iso"]
        .into_iter()
        .map(|name| {
            let path = dir.join(name);
            std::fs::File::create(&path)
                .and_then(|f| f.set_len(cap * 2 / 5))
                .expect("a sparse file");
            path
        })
        .collect();

    ex.delete_now(&paths, &[], &mut ctx);
    ex.finish_puts(&mut ctx);
    let binned = |p: &PathBuf| {
        let name = p.file_name().expect("a name");
        home.path().join("Trash/files").join(name).exists()
    };
    let kept: Vec<&PathBuf> = paths.iter().filter(|p| binned(p)).collect();
    assert_eq!(kept.len(), 2, "one was erased to make room");

    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);

    for p in kept {
        assert!(p.exists(), "{} is back", p.display());
    }
    assert!(ex.dialog().is_none(), "no error box");
    assert_eq!(ex.undo, None);
}

/// An item bigger than its whole Recycle Bin (1% of the drive here) raises "too big for the Recycle
/// Bin" before anything is deleted: No leaves it and trashes the rest of the batch, Yes erases it.
#[test]
fn an_item_too_big_for_the_bin_asks_to_be_deleted_for_good() {
    use reprisekit::controls::form;
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let data_home = DataHome::set(home.path());
    data_home.recycle_bin("max_percent = 1\n");
    let dir = home.path().join("folder");
    std::fs::create_dir(&dir).expect("mkdir");
    let cap = reprisefs::bincap::drive_size(home.path()) / 100;
    let (big, small) = (dir.join("big.iso"), dir.join("small.txt"));
    std::fs::File::create(&big)
        .and_then(|f| f.set_len(cap + 1))
        .expect("a sparse file");
    std::fs::write(&small, "s").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.clone()), &mut ctx);

    ex.delete_now(&[big.clone(), small.clone()], &[], &mut ctx);
    ex.finish_puts(&mut ctx);
    let Some(Dialog::Confirm(c)) = ex.dialog() else {
        panic!("the question is up")
    };
    assert_eq!(
        c.text,
        "'big.iso' is too big for the Recycle Bin. Do you want to delete it permanently?"
    );
    assert_eq!(c.title, "Confirm File Delete");
    assert_eq!(c.buttons(), ["&Yes", "Yes to &All", "&No", "Cancel"]);
    assert!(
        big.exists() && small.exists(),
        "nothing goes before the answer"
    );

    ex.dialog_outcome(form::Event::Pressed("btn2"), &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.dialog().is_none());
    assert!(big.exists(), "No leaves it");
    assert!(!small.exists(), "the rest of the batch is trashed");

    ex.delete_now(std::slice::from_ref(&big), &[], &mut ctx);
    ex.finish_puts(&mut ctx);
    let Some(Dialog::Confirm(c)) = ex.dialog() else {
        panic!("the question is up")
    };
    assert_eq!(c.buttons(), ["&Yes", "&No"], "one item: Yes or No");
    ex.dialog_outcome(form::Event::Default, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(!big.exists(), "Yes erases it");
    let trashed: Vec<_> = std::fs::read_dir(home.path().join("Trash/files"))
        .expect("the trash")
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert_eq!(trashed, ["small.txt"]);
}

#[test]
fn a_deleted_items_row_is_dim_while_its_size_is_read_and_not_under_the_question() {
    use reprisekit::controls::form;
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let data_home = DataHome::set(home.path());
    data_home.recycle_bin("max_percent = 1\n");
    let dir = home.path().join("folder");
    std::fs::create_dir(&dir).expect("mkdir");
    let cap = reprisefs::bincap::drive_size(home.path()) / 100;
    let big = dir.join("big.iso");
    std::fs::File::create(&big)
        .and_then(|f| f.set_len(cap + 1))
        .expect("a sparse file");
    std::fs::write(dir.join("small.txt"), "s").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir), &mut ctx);
    let dim = |ex: &Explorer| -> Vec<bool> { ex.sv.entries.iter().map(|e| e.cut).collect() };
    ex.delete_now(std::slice::from_ref(&big), &[], &mut ctx);
    assert_eq!(dim(&ex), [true, false]);
    ex.refresh(&mut ctx);
    assert_eq!(dim(&ex), [true, false], "in a new listing too");
    ex.sv.selection.set_only(Some(1));
    ex.clipboard(false, &mut ctx);
    assert_eq!(dim(&ex), [true, false], "and after a Copy");
    ex.finish_puts(&mut ctx);
    assert!(ex.dialog().is_some(), "the question is up");
    assert_eq!(dim(&ex), [false, false]);
    ex.refresh(&mut ctx);
    assert_eq!(dim(&ex), [false, false]);
    ex.dialog_outcome(form::Event::Pressed("btn1"), &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(big.exists() && dim(&ex) == [false, false], "No leaves it");
}

/// A drive set to remove files immediately asks the plain delete question and erases; with confirmation off nothing asks.
#[test]
fn remove_immediately_erases_and_the_prompt_can_be_turned_off() {
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let data_home = DataHome::set(home.path());
    data_home.recycle_bin("remove_immediately = true\n");
    let dir = home.path().join("folder");
    std::fs::create_dir(&dir).expect("mkdir");
    std::fs::write(dir.join("a.txt"), "1").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.clone()), &mut ctx);
    ex.sv.selection.set_only(Some(0));

    ex.run(Command::Delete { erase: false }, &mut ctx);
    let Some(Dialog::Confirm(c)) = ex.dialog() else {
        panic!("the prompt is up")
    };
    assert!(c.erase);
    assert_eq!(
        c.text,
        "Are you sure you want to permanently delete 'a.txt'?"
    );
    ex.take_up();

    data_home.recycle_bin("remove_immediately = true\nconfirm = false\n");
    ex.run(Command::Delete { erase: false }, &mut ctx);
    assert!(ex.dialog().is_none(), "no prompt");
    ex.finish_puts(&mut ctx);
    assert!(!dir.join("a.txt").exists());
    assert!(!home.path().join("Trash/files").exists(), "nothing trashed");
}

#[test]
fn a_permanent_delete_drops_the_undos_that_reach_it_and_keeps_a_later_rename() {
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let dir = home.path().join("folder");
    std::fs::create_dir(&dir).expect("mkdir");
    let copy = dir.join("big.bin");
    std::fs::write(&copy, "1").expect("write");
    std::fs::write(dir.join("b.txt"), "b").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.clone()), &mut ctx);
    use reprisefs::undo::{Undoable, file_id, landed};
    ex.undos.push(Undoable::Copied(copy.clone(), landed(&copy)));
    ex.undos.push(Undoable::Rename {
        from: dir.join("a.txt"),
        to: dir.join("b.txt"),
        id: file_id(&dir.join("b.txt")),
    });

    ex.delete_now(std::slice::from_ref(&copy), &[true], &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(!copy.exists());
    assert_eq!(
        ex.undo,
        Some(reprisefs::undo::Label::Rename),
        "the rename stays undoable"
    );

    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.dialog().is_none(), "no error box");
    assert!(dir.join("a.txt").exists(), "the rename was undone");
    assert_eq!(ex.undo, None, "the copy of the erased file went with it");
}

/// Undo of Create Shortcut asks about the shortcuts by that word, as what they open may be what is
/// selected, and keeps its name on the Undo and Redo rows.
#[test]
fn undo_of_create_shortcut_asks_about_the_shortcuts() {
    use reprisefs::undo::Label;
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let dir = home.path().join("folder");
    std::fs::create_dir(&dir).expect("mkdir");
    let bills = ["a.txt", "b.txt"].map(|n| dir.join(n));
    bills
        .iter()
        .for_each(|b| std::fs::write(b, "1").expect("write"));
    let shortcuts = || {
        let there = std::fs::read_dir(&dir).expect("read").flatten();
        there
            .filter(|e| e.path().extension() == Some("desktop".as_ref()))
            .count()
    };
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.clone()), &mut ctx);
    for (picked, asks) in [
        (
            &bills[..],
            "Are you sure you want to send these 2 shortcuts to the Recycle Bin? What they open stays where it is.",
        ),
        (
            &bills[..1],
            "Are you sure you want to send the shortcut 'Shortcut to a.txt' to the Recycle Bin? What it opens stays where it is.",
        ),
    ] {
        match picked.len() {
            1 => ex.sv.selection.set_only(Some(0)),
            _ => drop(ex.run(Command::SelectAll, &mut ctx)),
        }
        ex.run(Command::CreateShortcut, &mut ctx);
        ex.finish_puts(&mut ctx);
        assert_eq!(
            (shortcuts(), ex.undo),
            (picked.len(), Some(Label::Shortcut))
        );
        ex.run(Command::Undo, &mut ctx);
        ex.finish_puts(&mut ctx);
        let Some(Dialog::Confirm(c)) = ex.dialog() else {
            panic!("the question is up")
        };
        assert_eq!(c.text, asks);
        ex.dialog_event(key_event_alt('y'), &mut ctx);
        ex.finish_puts(&mut ctx);
        assert_eq!((shortcuts(), ex.redo), (0, Some(Label::Shortcut)));
        assert!(bills.iter().all(|b| b.exists()));
    }
}

/// Undo of a copy asks what Delete of the copies asks: closing the box keeps them and the Undo
/// row, Yes sends them to the Recycle Bin. With the confirmation off it asks nothing.
#[test]
fn undo_of_a_copy_asks_as_delete_of_the_copies_does() {
    use reprisefs::undo::{Undoable, landed};
    use reprisekit::controls::form;
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let data_home = DataHome::set(home.path());
    let dir = home.path().join("folder");
    std::fs::create_dir(&dir).expect("mkdir");
    let copies = ["a.txt", "b.txt", "c.txt"].map(|n| dir.join(n));
    for copy in &copies {
        std::fs::write(copy, "1").expect("write");
    }
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.clone()), &mut ctx);
    let batch = || {
        (copies.iter())
            .map(|c| Undoable::Copied(c.clone(), landed(c)))
            .collect()
    };
    ex.undos.push_all(batch());
    ex.sync_undo();

    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);
    let Some(Dialog::Confirm(c)) = ex.dialog() else {
        panic!("the Delete question is up")
    };
    assert_eq!(
        c.text,
        "Are you sure you want to send these 3 items to the Recycle Bin?"
    );
    ex.dialog_event(repriseapp::Event::CloseRequest, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.dialog().is_none());
    assert!(
        copies.iter().all(|c| c.exists()),
        "closing keeps the copies"
    );
    assert_eq!(
        ex.undo,
        Some(reprisefs::undo::Label::Copy),
        "and the Undo row"
    );

    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);
    ex.dialog_outcome(form::Event::Default, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.dialog().is_none());
    assert!(copies.iter().all(|c| !c.exists()), "Yes takes the copies");
    let binned = std::fs::read_dir(home.path().join("Trash/files")).map_or(0, |d| d.count());
    assert_eq!(binned, 3, "into the Recycle Bin");

    for copy in &copies {
        std::fs::write(copy, "1").expect("write");
    }
    ex.undos.push_all(batch());
    data_home.recycle_bin("confirm = false\n");
    ex.sync_undo();
    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(
        ex.dialog().is_none(),
        "no question with the confirmation off"
    );
    assert!(copies.iter().all(|c| !c.exists()), "the copies went");
}

/// Undo of a copy onto a drive that removes files immediately asks what Delete of the copy asks:
/// No keeps it and the Undo row, Yes erases it with nothing put in the bin.
#[test]
fn undo_of_a_copy_on_a_remove_immediately_drive_asks_then_erases() {
    use reprisekit::controls::form;
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let data_home = DataHome::set(home.path());
    data_home.recycle_bin("remove_immediately = true\n");
    let dir = home.path().join("folder");
    std::fs::create_dir(&dir).expect("mkdir");
    let copy = dir.join("copy.txt");
    std::fs::write(&copy, "1").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.clone()), &mut ctx);
    ex.undos.push(reprisefs::undo::Undoable::Copied(
        copy.clone(),
        reprisefs::undo::landed(&copy),
    ));
    ex.sync_undo();

    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);
    let Some(Dialog::Confirm(c)) = ex.dialog() else {
        panic!("the question is up")
    };
    assert_eq!(
        c.text,
        "Are you sure you want to permanently delete 'copy.txt'?"
    );
    assert_eq!(c.buttons(), ["&Yes", "&No"]);
    let no = reprisekit::controls::msgbox::button_id(1);
    ex.dialog_outcome(form::Event::Pressed(no), &mut ctx);
    assert!(ex.dialog().is_none());
    assert!(copy.exists(), "No keeps the copy");
    assert_eq!(
        ex.undo,
        Some(reprisefs::undo::Label::Copy),
        "and the Undo row"
    );

    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);
    ex.dialog_outcome(form::Event::Default, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.dialog().is_none());
    assert!(!copy.exists(), "Yes erases it");
    assert!(!home.path().join("Trash/files").exists(), "nothing trashed");
    assert_eq!(ex.undo, None);
}

/// The erase question's Yes acts on the entry it asked about, a New Text Document: a copy that
/// landed while that undo ran stays, and so does one that landed while the question was up.
#[test]
fn undos_erase_answer_erases_only_the_item_it_asked_about() {
    use reprisefs::undo::{Undoable, file_id};
    use reprisekit::controls::form;
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let data_home = DataHome::set(home.path());
    data_home.recycle_bin("remove_immediately = true\n");
    let dir = home.path().join("folder");
    std::fs::create_dir(&dir).expect("mkdir");
    let [asked, during, later] = ["asked.txt", "during.txt", "later.txt"].map(|n| dir.join(n));
    for copy in [&asked, &during, &later] {
        std::fs::write(copy, "1").expect("write");
    }
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.clone()), &mut ctx);
    ex.undos.push(Undoable::New(asked.clone(), file_id(&asked)));

    ex.sync_undo();
    ex.run(Command::Undo, &mut ctx);
    until_undo_runs(&mut ex, &mut ctx);
    ex.undos.push(Undoable::Copied(during.clone(), None));
    ex.finish_puts(&mut ctx);
    let Some(Dialog::Confirm(c)) = ex.dialog() else {
        panic!("the question is up")
    };
    assert!(c.text.starts_with("'asked.txt'"), "{}", c.text);
    ex.dialog_outcome(form::Event::Default, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(!asked.exists(), "Yes erases the item it asked about");
    assert!(during.exists(), "and not the one that landed meanwhile");

    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);
    ex.undos.push(Undoable::Copied(later.clone(), None));
    ex.dialog_outcome(form::Event::Default, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(
        during.exists() && later.exists(),
        "a newer top entry is not erased"
    );
}

/// Polls `ex` until the undo it was asked for took its entry and runs.
fn until_undo_runs(ex: &mut Explorer, ctx: &mut Ctx) {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while ex.removing.is_none() {
        assert!(std::time::Instant::now() < end, "the undo starts");
        std::thread::sleep(std::time::Duration::from_millis(2));
        ex.poll_jobs(ctx);
    }
}

/// The erase question counts the items of the entry it asks about, though a batch landed on top
/// before it came up.
#[test]
fn undos_erase_question_counts_the_entry_it_asks_about() {
    use reprisefs::undo::{Undoable, file_id};
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let data_home = DataHome::set(home.path());
    data_home.recycle_bin("remove_immediately = true\n");
    let dir = home.path().join("folder");
    std::fs::create_dir(&dir).expect("mkdir");
    let asked = dir.join("asked.txt");
    std::fs::write(&asked, "1").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.clone()), &mut ctx);
    ex.undos.push(Undoable::New(asked.clone(), file_id(&asked)));
    ex.sync_undo();

    ex.run(Command::Undo, &mut ctx);
    until_undo_runs(&mut ex, &mut ctx);
    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let tick = |what: &str| {
        assert!(std::time::Instant::now() < end, "{what}");
        std::thread::sleep(std::time::Duration::from_millis(2));
    };
    while ex.removing.is_some() {
        tick("the undo stops");
        ex.poll_removal(&mut ctx);
    }
    // The copy's entry is back on top before the window hears of it.
    while ex.undos.label().is_none() {
        tick("the copy's entry is back");
    }
    ex.undos.push_all(vec![
        Undoable::Copied(dir.join("x"), None),
        Undoable::Copied(dir.join("y"), None),
    ]);
    ex.finish_puts(&mut ctx);
    let Some(Dialog::Confirm(c)) = ex.dialog() else {
        panic!("the question is up")
    };
    assert!(c.text.starts_with("'asked.txt'"), "{}", c.text);
}

/// Delete on a drive that cannot hold a trash asks to delete for good, and says why.
#[test]
fn delete_on_a_drive_with_no_recycle_bin_says_so() {
    use std::os::unix::fs::PermissionsExt;
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let drive = home.path().join("drive");
    std::fs::create_dir(&drive).expect("mkdir");
    std::fs::write(drive.join("d.txt"), "d").expect("write");
    let table = home.path().join("mounts");
    let rows = format!(
        "/dev/a {} ext4 rw 0 0\n/dev/b {} vfat ro 0 0\n",
        home.path().display(),
        drive.display()
    );
    std::fs::write(&table, rows).expect("write");
    reprisefs::trash::set_mount_table(Some(table));
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(drive.clone()), &mut ctx);
    std::fs::set_permissions(&drive, std::fs::Permissions::from_mode(0o555)).expect("chmod");
    ex.sv.selection.set_only(Some(0));

    ex.run(Command::Delete { erase: false }, &mut ctx);

    std::fs::set_permissions(&drive, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    let Some(Dialog::Confirm(c)) = ex.dialog() else {
        panic!("a confirm box");
    };
    assert!(c.erase);
    assert_eq!(
        c.text,
        "This drive has no Recycle Bin. Are you sure you want to permanently delete 'd.txt'?"
    );
}

/// Delete on a network share asks once to delete for good, and Yes removes every item with no
/// question about its size.
#[test]
fn delete_on_a_network_share_asks_once_to_delete_for_good() {
    use reprisekit::controls::form;
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let share = home.path().join("gvfs");
    let dir = share.join("sftp:host=localhost/home/u");
    std::fs::create_dir_all(&dir).expect("mkdir");
    for name in ["a.txt", "b.txt", "c.png"] {
        std::fs::write(dir.join(name), "1").expect("write");
    }
    let table = home.path().join("mounts");
    let rows = format!(
        "/dev/a {} ext4 rw 0 0\ngvfsd-fuse {} fuse.gvfsd-fuse rw 0 0\n",
        home.path().display(),
        share.display()
    );
    std::fs::write(&table, rows).expect("write");
    reprisefs::trash::set_mount_table(Some(table));
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.clone()), &mut ctx);
    ex.run(Command::SelectAll, &mut ctx);

    ex.run(Command::Delete { erase: false }, &mut ctx);
    let Some(Dialog::Confirm(c)) = ex.dialog() else {
        panic!("a confirm box");
    };
    assert!(c.erase);
    assert_eq!(
        c.text,
        "None of these items can go to the Recycle Bin. Are you sure you want to permanently delete \
         these 3 items?"
    );

    ex.dialog_outcome(form::Event::Default, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.dialog().is_none(), "no second question");
    assert_eq!(std::fs::read_dir(&dir).expect("the share").count(), 0);
    let at_top: Vec<_> = (std::fs::read_dir(&share).expect("the share's top"))
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert_eq!(
        at_top,
        ["sftp:host=localhost"],
        "no trash made on the share"
    );
}

/// A Delete of local items and a share's (as the desktop asks for it) sends the local ones to the
/// Recycle Bin, where Undo takes them back, and deletes only the share's for good.
#[test]
fn a_mixed_delete_trashes_the_local_items_and_erases_only_the_shares() {
    use reprisekit::controls::form;
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let local = home.path().join("folder");
    let share = home.path().join("gvfs");
    let remote = share.join("sftp:host=localhost");
    std::fs::create_dir(&local).expect("mkdir");
    std::fs::create_dir_all(&remote).expect("mkdir");
    std::fs::write(local.join("a.txt"), "a").expect("write");
    std::fs::write(local.join("b.txt"), "b").expect("write");
    std::fs::write(remote.join("r.txt"), "r").expect("write");
    let table = home.path().join("mounts");
    let rows = format!(
        "/dev/a {} ext4 rw 0 0\ngvfsd-fuse {} fuse.gvfsd-fuse rw 0 0\n",
        home.path().display(),
        share.display()
    );
    std::fs::write(&table, rows).expect("write");
    reprisefs::trash::set_mount_table(Some(table));
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(local.clone()), &mut ctx);
    let paths = vec![
        local.join("a.txt"),
        remote.join("r.txt"),
        local.join("b.txt"),
    ];

    ex.confirm_delete_paths(paths, false, &mut ctx);
    ex.finish_puts(&mut ctx);
    let Some(Dialog::Confirm(c)) = ex.dialog() else {
        panic!("a confirm box");
    };
    assert_eq!(
        c.text,
        "1 of these items cannot go to the Recycle Bin and will be deleted permanently. The other \
         2 go to the Recycle Bin. Are you sure you want to delete these 3 items?"
    );

    ex.dialog_outcome(form::Event::Default, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.dialog().is_none(), "no second question");
    assert!(!remote.join("r.txt").exists(), "the share's item is gone");
    assert_eq!(
        std::fs::read_dir(&share).expect("the share's top").count(),
        1,
        "no trash made on the share"
    );
    let mut trashed: Vec<_> = (std::fs::read_dir(home.path().join("Trash/files")))
        .expect("the trash")
        .flatten()
        .map(|e| e.file_name())
        .collect();
    trashed.sort();
    assert_eq!(trashed, ["a.txt", "b.txt"]);
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::Delete));

    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert_eq!(
        std::fs::read_to_string(local.join("a.txt")).expect("a.txt"),
        "a"
    );
    assert_eq!(
        std::fs::read_to_string(local.join("b.txt")).expect("b.txt"),
        "b"
    );
    assert!(
        !remote.join("r.txt").exists(),
        "Undo has nothing to bring back from the share"
    );
}

#[test]
fn erasing_a_symlink_to_a_folder_removes_only_the_link() {
    let home = tempfile::tempdir().expect("a temp dir");
    let target = home.path().join("target");
    let dir = home.path().join("dir");
    std::fs::create_dir_all(&target).expect("mkdir");
    std::fs::create_dir_all(&dir).expect("mkdir");
    std::fs::write(target.join("x.txt"), "x").expect("write");
    let link = dir.join("link");
    std::os::unix::fs::symlink(&target, &link).expect("symlink");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.clone()), &mut ctx);

    ex.delete_now(std::slice::from_ref(&link), &[true], &mut ctx);
    ex.finish_puts(&mut ctx);

    assert!(!link.exists() && std::fs::symlink_metadata(&link).is_err());
    assert!(target.join("x.txt").is_file(), "the target is untouched");
    assert!(ex.dialog().is_none());
}

/// A folder deleted for good that cannot go whole names the entry inside that failed by its path
/// under the folder; one that fails itself reads as before.
#[test]
fn a_failed_folder_delete_names_the_entry_by_its_path_under_the_folder() {
    use reprisefs::progress::Decision;
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().expect("a temp dir");
    let (dir, src) = (home.path().join("folder"), home.path().join("folder/src"));
    let _writable = [
        Mode0700(dir.clone()),
        Mode0700(src.clone()),
        Mode0700(src.join("sub")),
    ];
    let shut = |p: &Path| {
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o500)).expect("chmod")
    };
    let open = |p: &Path| {
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o700)).expect("chmod")
    };
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(home.path().to_path_buf()), &mut ctx);
    let mut delete = |ex: &mut Explorer| {
        ex.delete_now(std::slice::from_ref(&src), &[true], &mut ctx);
        ex.finish_puts(&mut ctx);
        ex.answer_failed(Decision::Abort, &mut ctx)
            .map(|(_, text)| text)
    };
    let failed = |under: &str| Some(format!("Cannot delete src: {under}Access is denied"));

    std::fs::create_dir_all(&src).expect("mkdir");
    std::fs::write(src.join("f200000"), "x").expect("write");
    shut(&src);
    assert_eq!(delete(&mut ex), failed("f200000: "));
    open(&src);

    std::fs::create_dir(src.join("sub")).expect("mkdir");
    std::fs::write(src.join("sub/locked"), "x").expect("write");
    shut(&src.join("sub"));
    assert_eq!(delete(&mut ex), failed("sub/locked: "));
    open(&src.join("sub"));

    shut(&dir);
    assert_eq!(
        delete(&mut ex),
        failed(""),
        "the folder itself is named alone"
    );
    open(&dir);
    assert!(
        src.exists() && !src.join("sub").exists(),
        "what went stays gone"
    );
}

#[test]
fn skip_all_in_a_delete_asks_no_more_and_names_what_stays() {
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().expect("a temp dir");
    let shut = home.path().join("shut");
    let _writable = Mode0700(shut.clone());
    std::fs::create_dir(&shut).expect("mkdir");
    let paths = ["one", "two", "three"].map(|n| shut.join(n));
    let free = home.path().join("free");
    for p in paths.iter().chain([&free]) {
        std::fs::write(p, "x").expect("write");
    }
    std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o500)).expect("chmod");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(home.path().to_path_buf()), &mut ctx);
    let all: Vec<_> = paths.iter().cloned().chain([free.clone()]).collect();
    ex.delete_now(&all, &[true; 4], &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.holds_a_job(), "the first failure asks");
    ex.event(ex.dialog_win(), key_event_alt('a'), &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(paths.iter().all(|p| p.exists()) && !free.exists());
    let Some(Dialog::Message { text, .. }) = ex.dialog() else {
        panic!("one box names what stays");
    };
    assert_eq!(
        text,
        "Cannot delete 3 items: Access is denied\none\ntwo\nthree"
    );
}

/// Select All on the Desktop takes in its rows for the shell places; Copy and Delete act on the
/// files alone.
#[test]
fn a_selection_holding_desktop_rows_copies_and_deletes_its_files_alone() {
    let _guard = lock(&TRASH_ENV);
    let dir = tempfile::tempdir().expect("a temp dir");
    let file = dir.path().join("a.txt");
    std::fs::write(&file, "1").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::rows_over(dir.path(), &mut ctx);
    ex.run(Command::SelectAll, &mut ctx);
    assert_eq!(ex.sv.selection.len(), 6, "the five rows and the file");
    assert_eq!(ex.selected_paths(), std::slice::from_ref(&file));

    let reply = ex.run(Command::Copy, &mut ctx);
    assert_eq!(reply.copy_files.map(|c| c.paths), Some(vec![file.clone()]));
    let reply = ex.run(Command::CopyAsPath, &mut ctx);
    assert_eq!(
        reply.copy,
        Some(reprisefs::ops::shell_paths([file.as_path()]))
    );

    ex.run(Command::Delete { erase: false }, &mut ctx);
    match ex.dialog() {
        Some(Dialog::Confirm(c)) => {
            assert_eq!(c.paths, std::slice::from_ref(&file));
            assert!(
                c.text.contains("'a.txt'"),
                "the box names the file: {}",
                c.text
            );
        }
        other => panic!("no confirm box: {:?}", other.is_some()),
    }
}
