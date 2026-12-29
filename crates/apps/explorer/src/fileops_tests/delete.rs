use super::*;
use reprisebus::testsession::TestDir as _;
use reprisefs::itemmenu::Verb;
use reprisefs::undo::{item_id, landed};
use reprisekit::controls::dlgtemplate::BUTTON_IDS;
use reprisekit::controls::form;
use reprisekit::textedit::keysym;
use std::os::unix::fs::PermissionsExt;

#[test]
fn the_tree_menus_file_rows_take_the_node() {
    let _guard = lock(&TRASH_ENV);
    let home = crate::tests::shown_dir();
    let dir = home.path().join("folder");
    let sub = dir.folder("Reports");
    dir.file("a.txt", "1");
    let (mut ctx, mut ex) = folder_window(&dir);
    ex.folders.show_hidden = true;
    ex.sv.selection.set_only(ex.items.iter().position(|it| it.name == "a.txt"));
    ex.build_tree(&mut ctx);
    ex.tree_follow(&Place::Folder(sub.clone()), &mut ctx);
    assert_eq!(
        ex.folder_at(ex.tree.selected.as_ref().expect("a node")),
        Some((sub.clone(), "Reports".to_string()))
    );
    ex.node_menu(&mut ctx);

    let reply = ex.run(Command::Node(Verb::Copy), &mut ctx);
    assert_eq!(reply.copy_files.map(|c| c.paths), Some(vec![sub.clone()]));

    ex.run(Command::NodeDelete { erase: false }, &mut ctx);
    match ex.dialog() {
        Some(Dialog::Confirm(c)) => assert_eq!(c.paths(), vec![sub.clone()]),
        other => panic!("no confirm box: {:?}", other.is_some()),
    }
    assert!(sub.exists());
    assert!(dir.join("a.txt").exists());
}

#[test]
fn file_commands_in_the_tree_act_on_the_shown_folder_not_on_the_lists_selection() {
    use crate::menus;
    let home = OwnBin::new();
    let dir = home.folder();
    dir.file("a.txt", "1");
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
        let k = repriseapp::KeyInput::pressed(sym, None, mods);
        ex.key(k, ctx)
    };
    let asked = |ex: &mut Explorer, ctx: &mut Ctx| {
        wake_until(ex, ctx, |ex| ex.dialog().is_some());
        let about = match ex.dialog() {
            Some(Dialog::Confirm(c)) => (c.paths().to_vec(), c.asks.erases()),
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
    wake_until(&mut ex, &mut ctx, |ex| ex.props.is_some());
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
    let deletes = live.iter().filter(|c| **c == Command::NodeDelete { erase: false });
    assert_eq!(deletes.count(), 2, "File's and Organize's Delete take the node");

    ex.focus = crate::Focus::View;
    for (sym, shift) in [(keysym::DELETE, false), (keysym::DELETE, true), (keysym::KP_DELETE, true)]
    {
        let reply = press(&mut ex, &mut ctx, sym, false, shift, false);
        assert!(reply.copy.is_none() && reply.copy_files.is_none());
        let want = (vec![dir.join("a.txt")], shift);
        assert_eq!(asked(&mut ex, &mut ctx), want, "in the list");
    }
    assert!(dir.join("a.txt").exists());
}

fn press_in_the_tree(ex: &mut Explorer, ctx: &mut Ctx, sym: u32, ctrl: bool, shift: bool) {
    let k = repriseapp::KeyInput::pressed(sym, None, repriseapp::Mods { ctrl, shift, alt: false });
    ex.key(k, ctx);
}

#[test]
fn delete_after_select_all_in_the_tree_asks_about_the_files() {
    let home = OwnBin::new();
    let dir = home.folder();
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
        wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some());
        match ex.dialog() {
            Some(Dialog::Confirm(c)) => assert_eq!(c.paths(), files, "invert: {invert}"),
            _ => panic!("no confirm box"),
        }
        ex.dismiss_up(&mut ctx);
    }
}

#[test]
fn a_tree_delete_asks_with_the_confirmation_off_and_a_second_press_deletes_nothing() {
    for shift in [false, true] {
        let home = OwnBin::new();
        home.recycle_bin("confirm = false\n");
        let up = home.path().join("up");
        let dir = up.folder("folder");
        dir.file("a.txt", "1");
        up.file("keep.txt", "1");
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
        wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some());
        match ex.dialog() {
            Some(Dialog::Confirm(c)) => {
                assert_eq!((c.paths(), c.asks.erases()), (&[dir.clone()][..], shift));
            }
            _ => panic!("no confirm box, shift: {shift}"),
        }
        assert!(dir.exists(), "nothing goes before Yes");
        ex.dialog_outcome(form::Event::Pressed(BUTTON_IDS[0]), &mut ctx);
        ex.finish_puts(&mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| ex.place != here);
        assert!(!dir.exists());
        assert_eq!(ex.place, Place::Folder(up.clone()));
        assert_eq!(ex.focus, crate::Focus::View);

        press_in_the_tree(&mut ex, &mut ctx, keysym::DELETE, false, shift);
        ex.finish_puts(&mut ctx);
        assert!(ex.dialog().is_none(), "nothing to ask about");
        assert!(up.join("keep.txt").exists(), "shift: {shift}");
    }
}

#[test]
fn deleting_the_folder_of_the_archive_shown_leaves_the_tree() {
    let home = OwnBin::new();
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
    wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some());
    ex.place = Place::Archive(dir.join("a.zip"), "in".into());
    ex.dialog_outcome(form::Event::Default, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(!dir.exists());
    assert_eq!(ex.focus, crate::Focus::View);
}

#[test]
fn deleting_another_folder_in_the_tree_keeps_the_views_selection() {
    let home = OwnBin::new();
    let shown = home.path().join("shown");
    let other = shown.folder("Reports");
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
    wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some());
    match ex.dialog() {
        Some(Dialog::Confirm(c)) => assert_eq!(c.paths(), std::slice::from_ref(&other)),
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

#[test]
fn properties_on_homes_node_opens_homes_sheet() {
    let (mut ctx, mut ex) = crate::tests::window_at(test_ctx(), Place::Home);
    ex.build_tree(&mut ctx);
    ex.tree.selected = ex.tree_path_of(&Place::Home);
    ex.focus = crate::Focus::Tree;
    let node = ex.bar_menu_state().node.expect("the node's rows");
    assert_eq!((node.folder, node.sheet), (false, true));
    let k = repriseapp::KeyInput::pressed(keysym::RETURN, None, repriseapp::Mods::ALT);
    ex.key(k, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.props.is_some());
    let home = Place::Home.path().and_then(|p| p.canonicalize().ok());
    assert_eq!(ex.props.as_ref().map(|p| p.info.path.clone()), home);
}

#[test]
fn a_delete_prompt_has_the_prompt_caption() {
    use repriseapp::Caption;
    let _guard = lock(&TRASH_ENV);
    let dir = tempfile::tempdir().expect("a temp dir");
    dir.file("a.txt", "1");
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.sv.selection.set_only(Some(0));
    ex.run(Command::Delete { erase: false }, &mut ctx);
    assert!(matches!(ex.dialog(), Some(Dialog::Confirm(_))));
    assert_eq!(ex.caption(crate::dialogs::DIALOG), Caption::Prompt);
    assert_eq!(ex.caption(crate::props_dialog::PROPS), Caption::Help);
    assert_eq!(ex.caption(repriseapp::MAIN), Caption::Window);
}

#[test]
fn the_delete_prompt_answers_on_the_release_over_its_button() {
    use reprisekit::raster::Canvas;
    let home = OwnBin::new();
    let dir = home.folder();
    dir.file("a.txt", "1");
    let (mut ctx, mut ex) = folder_window(&dir);
    ex.sv.selection.set_only(Some(0));
    ex.run(Command::Delete { erase: false }, &mut ctx);
    let r = ex.box_form(ctx.size).expect("the prompt's form");
    let r = r.item(BUTTON_IDS[0]).expect("Yes").rect;
    let yes = (r.x + r.width / 2, r.y + r.height / 2);
    let off = (2, 2);
    let draw = |ex: &mut Explorer, ctx: &repriseapp::Ctx| {
        let mut c = Canvas::new(ctx.size.0 as u32, ctx.size.1 as u32);
        ex.draw_dialog(&mut c, ctx);
        c
    };
    let up = |ex: &Explorer| matches!(ex.dialog(), Some(Dialog::Confirm(_)));
    let still = draw(&mut ex, &ctx);

    ex.dialog_event(pointer_press(yes), &mut ctx);
    let motion = repriseapp::PointerInput::Motion { x: off.0, y: off.1 };
    ex.dialog_event(repriseapp::Event::Pointer(motion), &mut ctx);
    ex.dialog_event(pointer_release(off), &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(up(&ex), "a release off Yes leaves the prompt up");
    assert!(dir.join("a.txt").exists(), "a release off Yes keeps a.txt");
    assert!(draw(&mut ex, &ctx) == still, "Yes is drawn raised again");

    ex.dialog_event(pointer_press(yes), &mut ctx);
    assert!(up(&ex));
    assert!(draw(&mut ex, &ctx) != still, "Yes is drawn pressed");
    assert!(draw(&mut ex, &ctx) != still, "Yes stays pressed through a redraw");
    ex.dialog_event(pointer_release(yes), &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.dialog().is_none());
    assert!(!dir.join("a.txt").exists(), "Yes sends a.txt to the Recycle Bin");
}

#[test]
fn enter_on_the_shift_delete_prompt_keeps_the_file() {
    let _guard = lock(&TRASH_ENV);
    let dir = tempfile::tempdir().expect("a temp dir");
    for name in ["a.txt", "b.txt"] {
        std::fs::write(dir.path().join(name), "1").expect("write");
    }
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.sv.selection.set_only(Some(0));
    let size = ctx.size;
    let focused = |ex: &Explorer| {
        let f = ex.box_form(size).expect("the prompt's form");
        f.focus().map(|i| f.items[i].id)
    };
    ex.run(Command::Delete { erase: false }, &mut ctx);
    assert_eq!(focused(&ex), Some(BUTTON_IDS[0]), "Delete opens on Yes");
    ex.take_up();
    ex.sv.selection.set = [0, 1].into_iter().collect();
    ex.run(Command::Delete { erase: true }, &mut ctx);
    let Some(Dialog::Confirm(c)) = ex.dialog() else { panic!("the prompt is up") };
    assert_eq!(c.text, "Are you sure you want to permanently delete these 2 items?");
    ex.take_up();
    ex.sv.selection.set_only(Some(0));
    ex.run(Command::Delete { erase: true }, &mut ctx);
    assert_eq!(focused(&ex), Some(BUTTON_IDS[1]), "Shift+Delete opens on No");
    ex.dialog_event(enter(), &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.dialog().is_none());
    assert!(dir.path().join("a.txt").exists());
}

#[test]
fn a_late_yes_leaves_a_file_that_was_saved_over_the_name_and_says_so() {
    let home = OwnBin::new();
    let dir = home.folder();
    let draft = dir.file("draft.txt", "old");
    let (mut ctx, mut ex) = folder_window(&dir);
    ex.sv.selection.set_only(Some(0));
    ex.run(Command::Delete { erase: true }, &mut ctx);
    std::fs::rename(home.path().file("new", "newer"), &draft).expect("a save");
    ex.dialog_outcome(form::Event::Pressed(BUTTON_IDS[0]), &mut ctx);
    ex.finish_puts(&mut ctx);
    let said = ex.answer_failed(reprisefs::progress::Decision::Abort, &mut ctx);
    assert_eq!(
        said.expect("a box").1,
        "Cannot delete 'draft.txt': it was changed or replaced after you were asked, and was not \
         deleted. To delete it as it is now, delete it again."
    );
    assert_eq!(std::fs::read_to_string(&draft).expect("it stays"), "newer");
}

#[test]
fn the_tree_menus_file_rows_skip_a_drive() {
    let home = crate::tests::shown_dir();
    let dir = home.path().join("folder");
    let stick = dir.folder("Stick");
    stick.file("a.txt", "1");
    let (mut ctx, mut ex) = folder_window(&dir);
    ex.folders.show_hidden = true;
    ex.build_tree(&mut ctx);
    ex.tree_follow(&Place::Folder(stick.clone()), &mut ctx);
    assert!(
        ex.folder_at(ex.tree.selected.as_ref().expect("a node")).is_some(),
        "a plain folder has file rows"
    );

    ex.drive_mounts = vec![stick.clone()];
    assert_eq!(ex.folder_at(ex.tree.selected.as_ref().expect("a node")), None);
    ex.node_menu(&mut ctx);
    assert!(ex.run(Command::Node(Verb::Cut), &mut ctx).copy_files.is_none());
    ex.run(Command::NodeDelete { erase: false }, &mut ctx);
    assert!(ex.dialog().is_none());
    assert!(stick.join("a.txt").exists());
}

#[test]
fn the_tree_menu_of_a_removable_drive_opens_its_sheet_and_disk_usage_and_ejects_it() {
    use reprisefs::udisks::{Disk, Snapshot, Volume};
    let home = crate::tests::shown_dir();
    let dir = home.path().join("folder");
    let stick = dir.folder("Stick");
    let (mut ctx, mut ex) = folder_window(&dir);
    ex.folders.show_hidden = true;
    ex.build_tree(&mut ctx);
    ex.tree_follow(&Place::Folder(stick.clone()), &mut ctx);
    ex.drive_mounts = vec![stick.clone()];
    ex.volumes = Snapshot {
        disks: vec![Disk { path: "/drives/stick".into(), removable: true, ..Default::default() }],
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
        Command::Node(Verb::Properties),
    ] {
        assert!(live(cmd.clone()), "{cmd:?}");
    }
    let usage = ex.run(Command::Node(Verb::DiskUsage), &mut ctx);
    assert_eq!(usage.spawn[0].last().map(PathBuf::from), Some(stick.clone()));
    ex.run(Command::Node(Verb::Properties), &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.props.is_some());
}

#[test]
fn delete_trashes_the_selection_and_undo_restores_it() {
    let home = OwnBin::new();
    let dir = home.folder();
    dir.file("a.txt", "1");
    let (mut ctx, mut ex) = folder_window(&dir);
    ex.sv.selection.set_only(Some(0));

    ex.run(Command::Delete { erase: false }, &mut ctx);
    assert!(ex.take_up().is_some());
    assert!(dir.join("a.txt").exists());

    ex.trash_now(&[dir.join("a.txt")], &mut ctx);
    ex.finish_puts(&mut ctx);

    assert!(!dir.join("a.txt").exists());
    assert_eq!(std::fs::read_dir(home.path().join("Trash/files")).expect("the trash").count(), 1);
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::Delete));
    assert!(ex.items.is_empty(), "the view re-listed without it");

    crate::tests::undo_at_a_link(&mut ex, (&dir, &home.path().folder("away")), &mut ctx);
    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);

    assert_eq!(std::fs::read_to_string(dir.join("a.txt")).expect("read"), "1");
    assert_eq!(ex.items.len(), 1, "the view re-listed with it back");
    assert_eq!(ex.sv.selection.set, [0].into(), "a.txt is the selection");
    assert_eq!(ex.undo, None);
}

#[test]
fn a_delete_that_purges_the_bin_drops_the_purged_items_undo() {
    let home = OwnBin::new();
    home.recycle_bin("max_percent = 1\n");
    let dir = home.folder();
    let cap = reprisefs::bincap::drive_size(home.path()) / 100;
    let (mut ctx, mut ex) = folder_window(&dir);
    for name in ["a.iso", "b.iso", "c.iso"] {
        let path = dir.join(name);
        std::fs::File::create(&path).and_then(|f| f.set_len(cap * 2 / 5)).expect("a sparse file");
        ex.trash_now(&[path], &mut ctx);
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
    assert!(ex.dialog().is_none());
}

#[test]
fn undoing_a_delete_that_erased_its_own_first_items_puts_back_the_rest() {
    let home = OwnBin::new();
    home.recycle_bin("max_percent = 1\n");
    let dir = home.folder();
    let cap = reprisefs::bincap::drive_size(home.path()) / 100;
    let (mut ctx, mut ex) = folder_window(&dir);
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

    ex.trash_now(&paths, &mut ctx);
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
    assert!(ex.dialog().is_none());
    assert_eq!(ex.undo, None);
}

#[test]
fn an_item_too_big_for_the_bin_asks_to_be_deleted_for_good() {
    let home = OwnBin::new();
    home.recycle_bin("max_percent = 1\n");
    let dir = home.folder();
    let cap = reprisefs::bincap::drive_size(home.path()) / 100;
    let (big, small) = (dir.join("big.iso"), dir.join("small.txt"));
    std::fs::File::create(&big).and_then(|f| f.set_len(cap + 1)).expect("a sparse file");
    std::fs::write(&small, "s").expect("write");
    let (mut ctx, mut ex) = folder_window(&dir);

    ex.trash_now(&[big.clone(), small.clone()], &mut ctx);
    ex.finish_puts(&mut ctx);
    let Some(Dialog::Confirm(c)) = ex.dialog() else { panic!("the question is up") };
    assert_eq!(
        c.text,
        "'big.iso' is too big for the Recycle Bin. Do you want to delete it permanently?"
    );
    assert_eq!(c.title, "Confirm File Delete");
    assert_eq!(c.buttons(), ["&Yes", "Yes to &All", "&No", "Cancel"]);
    assert!(big.exists() && small.exists(), "nothing goes before the answer");

    ex.dialog_outcome(form::Event::Pressed("btn2"), &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.dialog().is_none());
    assert!(big.exists(), "No leaves it");
    assert!(!small.exists(), "the rest of the batch is trashed");

    ex.trash_now(std::slice::from_ref(&big), &mut ctx);
    ex.finish_puts(&mut ctx);
    let Some(Dialog::Confirm(c)) = ex.dialog() else { panic!("the question is up") };
    assert_eq!(c.buttons(), ["&Yes", "&No"], "one item: Yes or No");
    ex.dialog_outcome(form::Event::Pressed(BUTTON_IDS[0]), &mut ctx);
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
    let home = OwnBin::new();
    home.recycle_bin("max_percent = 1\n");
    let dir = home.folder();
    let cap = reprisefs::bincap::drive_size(home.path()) / 100;
    let big = dir.join("big.iso");
    std::fs::File::create(&big).and_then(|f| f.set_len(cap + 1)).expect("a sparse file");
    dir.file("small.txt", "s");
    let (mut ctx, mut ex) = folder_window(dir);
    let dim = |ex: &Explorer| -> Vec<bool> { ex.sv.entries.iter().map(|e| e.cut).collect() };
    ex.trash_now(std::slice::from_ref(&big), &mut ctx);
    assert_eq!(dim(&ex), [true, false]);
    ex.refresh(&mut ctx);
    assert_eq!(dim(&ex), [true, false], "in a new listing too");
    ex.sv.selection.set_only(Some(1));
    ex.clipboard(false, &mut ctx);
    assert_eq!(dim(&ex), [true, false], "and after a Copy");
    ex.finish_puts(&mut ctx);
    assert!(ex.dialog().is_some());
    assert_eq!(dim(&ex), [false, false]);
    ex.refresh(&mut ctx);
    assert_eq!(dim(&ex), [false, false]);
    ex.dialog_outcome(form::Event::Pressed("btn1"), &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(big.exists() && dim(&ex) == [false, false], "No leaves it");
}

#[test]
fn a_delete_for_good_asks_with_the_prompt_turned_off() {
    let home = OwnBin::new();
    let dir = home.folder();
    dir.file("a.txt", "1");
    let (mut ctx, mut ex) = folder_window(&dir);
    ex.sv.selection.set_only(Some(0));
    for (settings, shift) in
        [("confirm = false\nremove_immediately = true\n", false), ("confirm = false\n", true)]
    {
        home.recycle_bin(settings);
        ex.run(Command::Delete { erase: shift }, &mut ctx);
        let Some(Dialog::Confirm(c)) = ex.dialog() else { panic!("no question: {settings}") };
        assert!(c.asks.erases());
        assert_eq!(c.text, "Are you sure you want to permanently delete 'a.txt'?");
        ex.dialog_event(enter(), &mut ctx);
        ex.finish_puts(&mut ctx);
        assert!(dir.join("a.txt").exists(), "Enter is No: {settings}");
    }
    ex.run(Command::Delete { erase: true }, &mut ctx);
    ex.dialog_outcome(form::Event::Pressed(BUTTON_IDS[0]), &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(!dir.join("a.txt").exists());
    assert!(!home.path().join("Trash/files").exists());
}

#[test]
fn a_held_delete_takes_the_selection_once_and_edits_a_name_on() {
    use repriseapp::Event::{Key, KeyUp};
    let home = OwnBin::new();
    home.recycle_bin("confirm = false\n");
    let dir = home.folder();
    for name in ["a.txt", "b.txt", "c.txt"] {
        dir.file(name, "1");
    }
    let (mut ctx, mut ex) = folder_window(&dir);
    ex.sv.selection.set_only(Some(0));
    let delete = || crate::tests::key_in(keysym::DELETE);
    for (ev, left) in
        [(Key(delete()), 2), (Key(delete()), 2), (KeyUp(delete()), 2), (Key(delete()), 1)]
    {
        ex.event(repriseapp::MAIN, ev, &mut ctx);
        ex.finish_puts(&mut ctx);
        assert_eq!(ex.items.len(), left);
    }
    ex.event(repriseapp::MAIN, KeyUp(delete()), &mut ctx);
    ex.run(Command::Rename, &mut ctx);
    ex.event(repriseapp::MAIN, Key(delete()), &mut ctx);
    ex.event(repriseapp::MAIN, Key(delete()), &mut ctx);
    assert_eq!(ex.text_field().map(|e| e.text()), Some("txt"));
}

#[test]
fn broken_settings_lead_each_deletes_question_and_open_no_sheet_of_defaults() {
    const UNREAD: &str = "The Recycle Bin settings in config.toml cannot be read: line 3";
    type Ask = fn(&mut Explorer, PathBuf, &mut Ctx) -> Reply;
    let asks: [(&str, Ask); 3] = [
        ("the window", |ex, _, ctx| ex.confirm_delete(false, ctx)),
        ("the tree", |ex, path, ctx| ex.confirm_node_delete(path, "a.txt".into(), false, ctx)),
        ("the desktop", |ex, path, ctx| ex.confirm_delete_paths(vec![path], false, ctx)),
    ];
    for (from, ask) in asks {
        let home = OwnBin::new();
        home.recycle_bin("remove_immediately = tru\n");
        let dir = home.folder();
        dir.file("a.txt", "1");
        let (mut ctx, mut ex) = folder_window(&dir);
        ex.sv.selection.set_only(Some(0));
        ask(&mut ex, dir.join("a.txt"), &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some());
        let Some(Dialog::Confirm(c)) = ex.dialog() else { panic!("no confirm box from {from}") };
        assert!(!c.asks.erases() && c.text.starts_with(UNREAD), "{from}: {}", c.text);
        ex.take_up();

        ex.open_bin_props(&mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some());
        assert!(ex.bin_props.is_none());
        let Some(Dialog::Message { text, .. }) = ex.dialog() else { panic!("no box says why") };
        assert!(text.starts_with(UNREAD), "{text}");
    }

    let _home = OwnBin::new();
    std::fs::write(reprisefs::configfile::path(), "\n").expect("write");
    let (mut ctx, mut ex) = crate::tests::window_at(test_ctx(), Place::RecycleBin);
    ex.open_bin_props(&mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.bin_props.is_some() || ex.dialog().is_some());
    assert!(ex.bin_props.is_some(), "OK can fill an empty file");
}

#[test]
fn a_permanent_delete_drops_the_undos_that_reach_it_and_keeps_a_later_rename() {
    let home = OwnBin::new();
    let dir = home.folder();
    let copy = dir.file("big.bin", "1");
    dir.file("b.txt", "b");
    let (mut ctx, mut ex) = crate::tests::folder_window(dir.clone());
    ex.undos.push(Undoable::Landed(copy.clone(), landed(&copy), reprisefs::undo::Label::Copy));
    ex.undos.push(Undoable::Rename {
        from: dir.join("a.txt"),
        to: dir.join("b.txt"),
        id: item_id(&dir.join("b.txt")),
    });

    ex.erase_now(std::slice::from_ref(&copy), &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(!copy.exists());
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::Rename));

    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.dialog().is_none());
    assert!(dir.join("a.txt").exists(), "the rename was undone");
    assert_eq!(ex.undo, None, "the copy of the erased file went with it");
}

#[test]
fn what_a_removal_was_given_up_on_for_reaches_the_history_once_it_is_made() {
    use reprisefs::removal::{RemoveEvent, RemoveJob, Removed};
    use reprisefs::undo::Reversed;
    let renamed = |from: &Path, to: &Path| Undoable::Rename {
        from: from.into(),
        to: to.into(),
        id: item_id(to),
    };
    let made_late = |ex: &mut Explorer, removed: Removed, ctx: &mut Ctx| {
        until("the job starts", || {
            ex.poll_jobs(ctx);
            ex.removing.is_some()
        });
        let error = std::io::ErrorKind::TimedOut.into();
        let r = ex.removing.as_mut().expect("the job");
        let shown = (r.progress.kind, r.progress.from.clone(), r.progress.to.clone());
        r.job = RemoveJob::replaying(vec![
            RemoveEvent::Failed { index: 0, error },
            RemoveEvent::Finished,
            RemoveEvent::Done { index: 0, removed },
        ]);
        ex.finish_puts(ctx);
        assert!(ex.dialog().is_some(), "the give-up is told");
        ex.take_up();
        shown
    };
    let home = OwnBin::new();
    let dir = home.folder();
    let [a, b] = ["a.txt", "b.txt"].map(|n| dir.join(n));
    std::fs::write(&b, "b").expect("write");
    let (mut ctx, mut ex) = folder_window(&dir);

    ex.undos.push(renamed(&a, &b));
    ex.sync_undo();
    ex.run(Command::Undo, &mut ctx);
    let mut reversed = Reversed::default();
    reversed.inverses.push(renamed(&b, &a));
    let shown = made_late(&mut ex, Removed::Undone(reversed), &mut ctx);
    let here = ex.title_of(&ex.place);
    assert_eq!(shown, (reprisekit::controls::copyprogress::Kind::Rename, here.clone(), here));
    assert_eq!((ex.undo, ex.redo), (None, Some(Label::Rename)), "the undo went through");

    std::fs::write(&b, "b").expect("write");
    ex.undos.push(renamed(&a, &b));
    ex.erase_now(std::slice::from_ref(&b), &mut ctx);
    made_late(&mut ex, Removed::Erased, &mut ctx);
    assert_eq!(ex.undo, None);

    // Every name is back as far as the job can tell, and one could not go back.
    let via = dir.join("a (2).txt");
    let one = Some("1 item keeps its new name. Undo gives it the old one back.");
    let two = Some("2 items keep their new names. Undo gives them the old ones back.");
    for (stand, said) in [
        (vec![], None),
        (vec![renamed(&a, &via)], one),
        (vec![renamed(&a, &via), renamed(&b, &a)], two),
        (vec![renamed(&a, &via), renamed(&b, &a), renamed(&via, &b)], two),
    ] {
        let undo = said.map(|_| Label::Rename);
        let steps = vec![(a.clone(), b.clone())];
        ex.remove(crate::removing::PendingRemoval::rename(steps, vec![b.clone()], "".into()), &ctx);
        let denied = std::io::ErrorKind::PermissionDenied.into();
        made_late(&mut ex, Removed::Renamed { stand, failed: Some((b.clone(), denied)) }, &mut ctx);
        assert_eq!(ex.undo, undo);
        match ex.dialog() {
            Some(Dialog::Message { text, .. }) => {
                let kept = text.to_string().split_once("\n\n").map(|(_, kept)| kept.to_string());
                assert_eq!(kept.as_deref(), said);
            }
            _ => panic!("the error is told"),
        }
        ex.take_up();
    }
}

#[test]
fn undo_of_create_shortcut_asks_about_the_shortcuts() {
    let home = OwnBin::new();
    let dir = home.folder();
    let bills = ["a.txt", "b.txt"].map(|n| dir.join(n));
    bills.iter().for_each(|b| std::fs::write(b, "1").expect("write"));
    let shortcuts = || {
        let there = std::fs::read_dir(&dir).expect("read").flatten();
        there.filter(|e| e.path().extension() == Some("desktop".as_ref())).count()
    };
    let (mut ctx, mut ex) = folder_window(&dir);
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
        assert_eq!((shortcuts(), ex.undo), (picked.len(), Some(Label::Shortcut)));
        ex.run(Command::Undo, &mut ctx);
        ex.finish_puts(&mut ctx);
        let Some(Dialog::Confirm(c)) = ex.dialog() else { panic!("the question is up") };
        assert_eq!(c.text, asks);
        ex.dialog_event(alt('y'), &mut ctx);
        ex.finish_puts(&mut ctx);
        assert_eq!((shortcuts(), ex.redo), (0, Some(Label::Shortcut)));
        assert!(bills.iter().all(|b| b.exists()));
    }
}

#[test]
fn undo_of_a_copy_asks_as_delete_of_the_copies_does() {
    let home = OwnBin::new();
    let dir = home.folder();
    let copies = ["a.txt", "b.txt", "c.txt"].map(|n| dir.join(n));
    for copy in &copies {
        std::fs::write(copy, "1").expect("write");
    }
    let (mut ctx, mut ex) = folder_window(&dir);
    let batch = || {
        (copies.iter())
            .map(|c| Undoable::Landed(c.clone(), landed(c), reprisefs::undo::Label::Copy))
            .collect()
    };
    ex.undos.push_all(batch());
    ex.sync_undo();

    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);
    let Some(Dialog::Confirm(c)) = ex.dialog() else { panic!("the Delete question is up") };
    assert_eq!(
        c.text,
        "Undo removes only the copies. Are you sure you want to send these 3 items to the Recycle Bin?"
    );
    ex.dialog_event(repriseapp::Event::CloseRequest, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.dialog().is_none());
    assert!(copies.iter().all(|c| c.exists()), "closing keeps the copies");
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::Copy), "and the Undo row");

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
    home.recycle_bin("confirm = false\n");
    ex.sync_undo();
    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.dialog().is_none(), "no question with the confirmation off");
    assert!(copies.iter().all(|c| !c.exists()));
}

#[test]
fn undo_of_a_copy_on_a_remove_immediately_drive_asks_then_erases() {
    let home = OwnBin::new();
    home.recycle_bin("remove_immediately = true\n");
    let dir = home.folder();
    let copy = dir.file("copy.txt", "1");
    let (mut ctx, mut ex) = folder_window(&dir);
    ex.undos.push(reprisefs::undo::Undoable::Landed(
        copy.clone(),
        reprisefs::undo::landed(&copy),
        reprisefs::undo::Label::Copy,
    ));
    ex.sync_undo();

    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);
    let Some(Dialog::Confirm(c)) = ex.dialog() else { panic!("the question is up") };
    let folder = file_label(&dir);
    assert_eq!(
        c.text,
        format!(
            "Undo removes only the copy in '{folder}'. Are you sure you want to permanently delete 'copy.txt'?"
        )
    );
    assert_eq!(c.buttons(), ["&Yes", "&No"]);
    let no = reprisekit::controls::msgbox::button_id(1);
    ex.dialog_outcome(form::Event::Pressed(no), &mut ctx);
    assert!(ex.dialog().is_none());
    assert!(copy.exists(), "No keeps the copy");
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::Copy), "and the Undo row");

    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);
    ex.dialog_outcome(form::Event::Pressed(BUTTON_IDS[0]), &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.dialog().is_none());
    assert!(!copy.exists(), "Yes erases it");
    assert!(!home.path().join("Trash/files").exists());
    assert_eq!(ex.undo, None);
}

#[test]
fn undos_erase_answer_erases_only_the_item_it_asked_about() {
    let home = OwnBin::new();
    home.recycle_bin("remove_immediately = true\n");
    let dir = home.folder();
    let [asked, during, later] = ["asked.txt", "during.txt", "later.txt"].map(|n| dir.join(n));
    for copy in [&asked, &during, &later] {
        std::fs::write(copy, "1").expect("write");
    }
    let (mut ctx, mut ex) = crate::tests::folder_window(dir.clone());
    ex.undos.push(Undoable::New(asked.clone(), item_id(&asked)));

    ex.sync_undo();
    ex.run(Command::Undo, &mut ctx);
    until_undo_runs(&mut ex, &mut ctx);
    ex.undos.push(Undoable::Landed(during.clone(), None, reprisefs::undo::Label::Copy));
    ex.finish_puts(&mut ctx);
    let Some(Dialog::Confirm(c)) = ex.dialog() else { panic!("the question is up") };
    assert!(c.text.starts_with("'asked.txt'"), "{}", c.text);
    ex.dialog_outcome(form::Event::Pressed(BUTTON_IDS[0]), &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(!asked.exists());
    assert!(during.exists(), "and not the one that landed meanwhile");

    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);
    ex.undos.push(Undoable::Landed(later.clone(), None, reprisefs::undo::Label::Copy));
    ex.dialog_outcome(form::Event::Pressed(BUTTON_IDS[0]), &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(during.exists() && later.exists(), "a newer top entry is not erased");
}

/// Polls `ex` until the undo it was asked for took its entry and runs.
pub(super) fn until_undo_runs(ex: &mut Explorer, ctx: &mut Ctx) {
    until("the undo starts", || {
        ex.poll_jobs(ctx);
        ex.removing.is_some()
    });
}

#[test]
fn undos_erase_question_counts_the_entry_it_asks_about() {
    let home = OwnBin::new();
    home.recycle_bin("remove_immediately = true\n");
    let dir = home.folder();
    let asked = dir.file("asked.txt", "1");
    let (mut ctx, mut ex) = crate::tests::folder_window(dir.clone());
    ex.undos.push(Undoable::New(asked.clone(), item_id(&asked)));
    ex.sync_undo();

    ex.run(Command::Undo, &mut ctx);
    until_undo_runs(&mut ex, &mut ctx);
    until("the undo stops", || {
        ex.poll_removal(&mut ctx);
        ex.removing.is_none()
    });
    // The copy's entry is back on top before the window hears of it.
    until("the copy's entry is back", || ex.undos.label().is_some());
    ex.undos.push_all(vec![
        Undoable::Landed(dir.join("x"), None, reprisefs::undo::Label::Copy),
        Undoable::Landed(dir.join("y"), None, reprisefs::undo::Label::Copy),
    ]);
    ex.finish_puts(&mut ctx);
    let Some(Dialog::Confirm(c)) = ex.dialog() else { panic!("the question is up") };
    assert!(c.text.starts_with("'asked.txt'"), "{}", c.text);
    assert!(ex.by_itself(ex.dialog_win()), "it came as the undo stopped");
}

#[test]
fn delete_on_a_drive_with_no_recycle_bin_says_so() {
    let home = OwnBin::new();
    let drive = home.path().folder("drive");
    drive.file("d.txt", "d");
    let table = home.path().join("mounts");
    let rows = format!(
        "/dev/a {} ext4 rw 0 0\n/dev/b {} vfat ro 0 0\n",
        home.path().display(),
        drive.display()
    );
    std::fs::write(&table, rows).expect("write");
    reprisefs::trash::set_mount_table(Some(table));
    let (mut ctx, mut ex) = folder_window(&drive);
    std::fs::set_permissions(&drive, std::fs::Permissions::from_mode(0o555)).expect("chmod");
    ex.sv.selection.set_only(Some(0));

    ex.run(Command::Delete { erase: false }, &mut ctx);

    std::fs::set_permissions(&drive, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    let Some(Dialog::Confirm(c)) = ex.dialog() else {
        panic!("a confirm box");
    };
    assert!(c.asks.erases());
    assert_eq!(
        c.text,
        "This drive has no Recycle Bin. Are you sure you want to permanently delete 'd.txt'?"
    );
}

#[test]
fn delete_on_a_mounted_drives_root_is_refused_unasked() {
    type Ask = fn(&mut Explorer, PathBuf, &mut Ctx) -> Reply;
    let asks: [Ask; 3] = [
        |ex, _, ctx| ex.confirm_delete(false, ctx),
        |ex, path, ctx| ex.confirm_node_delete(path, "proc".into(), false, ctx),
        |ex, path, ctx| ex.confirm_delete_paths(vec![path], false, ctx),
    ];
    for ask in asks {
        let _home = OwnBin::new();
        let (mut ctx, mut ex) = folder_window("/");
        ex.sv.selection.set_only(ex.index_of(Path::new("/proc")));
        ask(&mut ex, "/proc".into(), &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some());
        let Some(Dialog::Message { text, .. }) = ex.dialog() else { panic!("no box says why") };
        assert_eq!(text, "Cannot delete 'proc': /proc is the root of a mounted drive.");
    }
}

#[test]
fn delete_on_a_network_share_asks_once_to_delete_for_good() {
    let home = OwnBin::new();
    let share = home.path().join("gvfs");
    let dir = share.folder("sftp:host=localhost/home/u");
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
    let (mut ctx, mut ex) = folder_window(&dir);
    ex.run(Command::SelectAll, &mut ctx);

    ex.run(Command::Delete { erase: false }, &mut ctx);
    let Some(Dialog::Confirm(c)) = ex.dialog() else {
        panic!("a confirm box");
    };
    assert!(c.asks.erases());
    assert_eq!(
        c.text,
        "None of these items can go to the Recycle Bin. Are you sure you want to permanently delete \
         these 3 items?"
    );

    ex.dialog_outcome(form::Event::Pressed(BUTTON_IDS[0]), &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.dialog().is_none());
    assert_eq!(std::fs::read_dir(&dir).expect("the share").count(), 0);
    let at_top: Vec<_> = (std::fs::read_dir(&share).expect("the share's top"))
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert_eq!(at_top, ["sftp:host=localhost"], "no trash made on the share");
}

#[test]
fn a_mixed_delete_trashes_the_local_items_and_erases_only_the_shares() {
    let home = OwnBin::new();
    let local = home.path().join("folder");
    let share = home.path().join("gvfs");
    let remote = share.join("sftp:host=localhost");
    std::fs::create_dir(&local).expect("mkdir");
    std::fs::create_dir_all(&remote).expect("mkdir");
    local.file("a.txt", "a");
    local.file("b.txt", "b");
    remote.file("r.txt", "r");
    let table = home.path().join("mounts");
    let rows = format!(
        "/dev/a {} ext4 rw 0 0\ngvfsd-fuse {} fuse.gvfsd-fuse rw 0 0\n",
        home.path().display(),
        share.display()
    );
    std::fs::write(&table, rows).expect("write");
    reprisefs::trash::set_mount_table(Some(table));
    let (mut ctx, mut ex) = folder_window(&local);
    let paths = vec![local.join("a.txt"), remote.join("r.txt"), local.join("b.txt")];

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

    ex.dialog_outcome(form::Event::Pressed(BUTTON_IDS[0]), &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.dialog().is_none());
    assert!(!remote.join("r.txt").exists());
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
    assert_eq!(std::fs::read_to_string(local.join("a.txt")).expect("a.txt"), "a");
    assert_eq!(std::fs::read_to_string(local.join("b.txt")).expect("b.txt"), "b");
    assert!(!remote.join("r.txt").exists(), "Undo has nothing to bring back from the share");
}

#[test]
fn erasing_a_symlink_to_a_folder_removes_only_the_link() {
    let (_home, target, dir) = two_folders(&[("x.txt", "x")], &[]);
    let link = dir.join("link");
    std::os::unix::fs::symlink(&target, &link).expect("symlink");
    let (mut ctx, mut ex) = folder_window(&dir);

    ex.erase_now(std::slice::from_ref(&link), &mut ctx);
    ex.finish_puts(&mut ctx);

    assert!(!link.exists() && std::fs::symlink_metadata(&link).is_err());
    assert!(target.join("x.txt").is_file());
    assert!(ex.dialog().is_none());
}

#[test]
fn a_failed_folder_delete_names_the_entry_by_its_path_under_the_folder() {
    use reprisefs::progress::Decision;
    let home = tempfile::tempdir().expect("a temp dir");
    let (dir, src) = (home.path().join("folder"), home.path().join("folder/src"));
    let _writable = [Mode0700(dir.clone()), Mode0700(src.clone()), Mode0700(src.join("sub"))];
    let shut = |p: &Path| {
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o500)).expect("chmod")
    };
    let open = |p: &Path| {
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o700)).expect("chmod")
    };
    let (mut ctx, mut ex) = folder_window(home.path());
    let mut delete = |ex: &mut Explorer| {
        ex.erase_now(std::slice::from_ref(&src), &mut ctx);
        ex.finish_puts(&mut ctx);
        ex.answer_failed(Decision::Abort, &mut ctx).map(|(_, text)| text)
    };
    let failed = |under: &str| Some(format!("Cannot delete 'src': {under}Access is denied."));

    src.file("f200000", "x");
    shut(&src);
    assert_eq!(delete(&mut ex), failed("f200000: "));
    open(&src);

    src.file("sub/locked", "x");
    shut(&src.join("sub"));
    assert_eq!(delete(&mut ex), failed("sub/locked: "));
    open(&src.join("sub"));

    shut(&dir);
    assert_eq!(delete(&mut ex), failed(""), "the folder itself is named alone");
    open(&dir);
    assert!(src.exists() && !src.join("sub").exists(), "what went stays gone");
}

#[test]
fn skip_all_in_a_delete_asks_no_more_and_names_what_stays() {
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
    let (mut ctx, mut ex) = folder_window(home.path());
    let all: Vec<_> = paths.iter().cloned().chain([free.clone()]).collect();
    ex.erase_now(&all, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.holds_a_job(), "the first failure asks");
    ex.event(ex.dialog_win(), alt('a'), &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(paths.iter().all(|p| p.exists()) && !free.exists());
    let Some(Dialog::Message { text, .. }) = ex.dialog() else {
        panic!("one box names what stays");
    };
    assert_eq!(text, "Cannot delete 3 items: Access is denied\none\ntwo\nthree");
}

#[test]
fn a_selection_holding_desktop_rows_copies_and_deletes_its_files_alone() {
    let _guard = lock(&TRASH_ENV);
    let dir = tempfile::tempdir().expect("a temp dir");
    let file = dir.file("a.txt", "1");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::rows_over(dir.path(), &mut ctx);
    ex.run(Command::SelectAll, &mut ctx);
    assert_eq!(ex.sv.selection.len(), 6, "the five rows and the file");
    assert_eq!(ex.selected_paths(), std::slice::from_ref(&file));

    let reply = ex.run(Command::Copy, &mut ctx);
    assert_eq!(reply.copy_files.map(|c| c.paths), Some(vec![file.clone()]));
    let reply = ex.run(Command::CopyAsPath, &mut ctx);
    assert_eq!(reply.copy, Some(reprisefs::ops::shell_paths([file.as_path()])));

    ex.run(Command::Delete { erase: false }, &mut ctx);
    match ex.dialog() {
        Some(Dialog::Confirm(c)) => {
            assert_eq!(c.paths(), std::slice::from_ref(&file));
            assert!(c.text.contains("'a.txt'"), "the box names the file: {}", c.text);
        }
        other => panic!("no confirm box: {:?}", other.is_some()),
    }
}
