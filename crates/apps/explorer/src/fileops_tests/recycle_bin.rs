use super::*;

/// A test that deletes without a [`DataHome`] gets the scratch Recycle Bin: its home trash in the
/// scratch home, no drives' trashes and default settings, whatever the developer's own are.
#[test]
fn a_test_without_a_data_home_gets_the_scratch_bin() {
    let _guard = lock(&TRASH_ENV);
    test_ctx();
    let bins = reprisefs::trash::Bins::system().expect("a bin");
    let scratch = crate::tests::scratch();
    assert_eq!(bins.home, scratch.join("data/Trash"));
    assert_eq!(bins.mounts, Vec::<PathBuf>::new());
    assert_eq!(bins.policy, reprisefs::bincap::Policy::default());
    let home = tempfile::tempdir().expect("a temp dir");
    drop(DataHome::set(home.path()));
    let again = reprisefs::trash::Bins::system().expect("a bin");
    assert_eq!(
        again.home, bins.home,
        "a data home puts the scratch one back"
    );
}

/// A test that starts the terminal while another holds a [`DataHome`] still starts the test one.
#[test]
fn a_data_home_keeps_the_test_terminal() {
    let _guard = lock(&TRASH_ENV);
    test_ctx();
    let term = crate::tests::scratch().join("term");
    let home = tempfile::tempdir().expect("a temp dir");
    let data_home = DataHome::set(home.path());
    assert_eq!(Path::new(&repriseconf::current().terminal), term);
    data_home.recycle_bin("max_percent = 1\n");
    assert_eq!(Path::new(&repriseconf::current().terminal), term);
}

/// Restore in the Recycle Bin puts the selected item back (with nothing selected, the rest). Undo
/// Restore sends it to the bin again, and Undo no longer offers to restore what Restore put back.
#[test]
fn restore_puts_the_selection_back_then_everything() {
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let dir = home.path().join("folder");
    std::fs::create_dir(&dir).expect("mkdir");
    for n in ["a.txt", "b.txt"] {
        std::fs::write(dir.join(n), n).expect("write");
    }
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.clone()), &mut ctx);
    ex.delete_now(&[dir.join("a.txt")], &[], &mut ctx);
    ex.delete_now(&[dir.join("b.txt")], &[], &mut ctx);
    ex.finish_puts(&mut ctx);
    ex.run(Command::GoTo(Place::RecycleBin), &mut ctx);
    assert_eq!(ex.items.len(), 2);

    let b = ex
        .items
        .iter()
        .position(|it| it.name == "b.txt")
        .expect("b");
    ex.sv.selection.set_only(Some(b));
    assert!(ex.run(Command::Open, &mut ctx).spawn.is_empty());
    assert!(
        ex.props.take().is_some(),
        "Open showed the Properties sheet"
    );
    ex.run(Command::Restore, &mut ctx);
    ex.finish_puts(&mut ctx);

    assert_eq!(
        std::fs::read_to_string(dir.join("b.txt")).expect("b"),
        "b.txt"
    );
    assert!(!dir.join("a.txt").exists(), "only the selection came back");
    assert_eq!(ex.items.len(), 1, "the bin re-listed without it");
    let left = ex.items[0].path.clone();
    assert_eq!(ex.selection_paths(), [left], "the item left is selected");
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::Restore));

    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.dialog().is_none(), "Undo Restore asks nothing");
    assert!(!dir.join("b.txt").exists(), "Undo sent b back to the bin");
    assert_eq!(ex.items.len(), 2);
    assert_eq!(
        ex.undo,
        Some(reprisefs::undo::Label::Delete),
        "a's delete is still undoable"
    );

    ex.sv.selection.set_only(None);
    ex.run(Command::Restore, &mut ctx);
    ex.finish_puts(&mut ctx);

    for n in ["a.txt", "b.txt"] {
        assert_eq!(std::fs::read_to_string(dir.join(n)).expect("restored"), n);
    }
    assert!(ex.items.is_empty());
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::Restore));
    assert!(ex.dialog().is_none(), "no error box");
}

/// Cut in the Recycle Bin and Paste in a folder puts the item in that folder without its record;
/// Undo sends it back to the bin.
#[test]
fn a_bin_item_cut_and_pasted_lands_in_the_folder_and_undo_bins_it_again() {
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let (dir, letters) = (home.path().join("folder"), home.path().join("Letters"));
    std::fs::create_dir(&dir).expect("mkdir");
    std::fs::create_dir(&letters).expect("mkdir");
    std::fs::write(dir.join("a.txt"), "a").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.clone()), &mut ctx);
    ex.delete_now(&[dir.join("a.txt")], &[], &mut ctx);
    ex.finish_puts(&mut ctx);
    ex.run(Command::GoTo(Place::RecycleBin), &mut ctx);
    ex.sv.selection.set_only(Some(0));
    let cut = ex.run(Command::Cut, &mut ctx);
    let clip = cut.copy_files.expect("Cut puts the item on the clipboard");
    assert!(clip.cut);

    ex.run(Command::GoTo(Place::Folder(letters.clone())), &mut ctx);
    ex.run(Command::Paste, &mut ctx);
    repriseapp::fake_clipboard_files_offered_here(true);
    let reply = ex.pasted(clip.clone(), &mut ctx);
    assert!(
        reply.cut_moved.is_empty(),
        "the cut stays while it restores"
    );
    let end = ex.finish_puts(&mut ctx);
    let moved = CutMoved {
        read: CutId(1),
        moved: clip.paths,
    };
    assert_eq!(
        end.cut_moved,
        [moved],
        "the restored cut leaves the clipboard"
    );
    assert!(ex.bin_cut.is_empty(), "its record goes with it");
    assert_eq!(read(&letters.join("a.txt")), "a");
    assert!(!dir.join("a.txt").exists());
    assert!(bin_bodies(home.path()).is_empty());
    let records = std::fs::read_dir(home.path().join("Trash/info")).expect("the records");
    assert_eq!(records.count(), 0, "no record stays behind");
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::Restore));

    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(
        !letters.join("a.txt").exists(),
        "Undo sent it back to the bin"
    );
    assert_eq!(bin_bodies(home.path()), ["a"]);
}

#[test]
fn a_bin_item_another_program_erased_leaves_nothing_selected() {
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let paths = ["a.txt", "b.txt"].map(|n| home.path().join(n));
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(home.path().to_path_buf()), &mut ctx);
    for path in &paths {
        std::fs::write(path, "x").expect("write");
        ex.delete_now(std::slice::from_ref(path), &[], &mut ctx);
    }
    ex.finish_puts(&mut ctx);
    ex.run(Command::GoTo(Place::RecycleBin), &mut ctx);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.items.len() == 2);
    ex.sv.selection.set_only(Some(0));
    let gone = ex.items[0].trashed.clone().expect("a record");
    std::fs::remove_file(&gone.files).expect("rm");
    std::fs::remove_file(&gone.info).expect("rm");
    ex.refresh(&mut ctx);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.items.len() == 1);
    assert!(ex.sv.selection.is_empty());
}

/// The bin item cut in this window was emptied and another file of its name trashed since: the
/// paste restores nothing and the other file stays in the bin.
#[test]
fn a_cut_bin_item_whose_slot_was_refilled_is_not_restored() {
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let (dir, other, letters) = (
        home.path().join("folder"),
        home.path().join("other"),
        home.path().join("Letters"),
    );
    for d in [&dir, &other, &letters] {
        std::fs::create_dir(d).expect("mkdir");
    }
    std::fs::write(dir.join("a.txt"), "cut").expect("write");
    std::fs::write(other.join("a.txt"), "other").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.clone()), &mut ctx);
    ex.delete_now(&[dir.join("a.txt")], &[], &mut ctx);
    ex.finish_puts(&mut ctx);
    ex.run(Command::GoTo(Place::RecycleBin), &mut ctx);
    ex.sv.selection.set_only(Some(0));
    let clip = (ex.run(Command::Cut, &mut ctx).copy_files).expect("the cut");

    let trash = home.path().join("Trash");
    std::fs::remove_file(trash.join("files/a.txt")).expect("empty");
    std::fs::remove_file(trash.join("info/a.txt.trashinfo")).expect("empty");
    ex.delete_now(&[other.join("a.txt")], &[], &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(
        trash.join("files/a.txt").exists(),
        "the other file took the slot"
    );

    ex.run(Command::GoTo(Place::Folder(letters.clone())), &mut ctx);
    ex.run(Command::Paste, &mut ctx);
    repriseapp::fake_clipboard_files_offered_here(true);
    ex.pasted(clip, &mut ctx);
    ex.finish_puts(&mut ctx);
    let (_, text) =
        (ex.answer_failed(reprisefs::progress::Decision::Abort, &mut ctx)).expect("a failure box");
    assert!(text.starts_with("Cannot restore a.txt"), "{text:?}");
    assert!(!letters.join("a.txt").exists(), "nothing restored");
    assert_eq!(bin_bodies(home.path()), ["other"]);
}

/// The window's cut item was restored and trashed again since, and the clipboard now holds
/// another window's cut of it: the paste restores what the bin holds now.
#[test]
fn a_bin_item_cut_elsewhere_restores_its_record_at_paste_time() {
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let (dir, other, letters) = (
        home.path().join("folder"),
        home.path().join("other"),
        home.path().join("Letters"),
    );
    for d in [&dir, &other, &letters] {
        std::fs::create_dir(d).expect("mkdir");
    }
    std::fs::write(dir.join("a.txt"), "a").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.clone()), &mut ctx);
    ex.delete_now(&[dir.join("a.txt")], &[], &mut ctx);
    ex.finish_puts(&mut ctx);
    ex.run(Command::GoTo(Place::RecycleBin), &mut ctx);
    ex.sv.selection.set_only(Some(0));
    let clip = (ex.run(Command::Cut, &mut ctx).copy_files).expect("the cut");
    ex.restore_items(vec![ex.bin_item(0).expect("a.txt")], &mut ctx);
    ex.finish_puts(&mut ctx);
    std::fs::rename(dir.join("a.txt"), other.join("a.txt")).expect("move");
    ex.delete_now(&[other.join("a.txt")], &[], &mut ctx);
    ex.finish_puts(&mut ctx);
    assert_eq!(
        ex.bin_cut.len(),
        1,
        "the window still holds its cut's record"
    );

    ex.run(Command::GoTo(Place::Folder(letters.clone())), &mut ctx);
    ex.run(Command::Paste, &mut ctx);
    repriseapp::fake_clipboard_files_offered_here(false);
    ex.pasted(clip, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.dialog().is_none(), "no failure box");
    assert_eq!(read(&letters.join("a.txt")), "a");
    assert!(bin_bodies(home.path()).is_empty());
}

/// A restore of a cut bin item into a read-only folder fails: the item stays in the bin and on
/// the clipboard, and a later paste into a writable folder restores it.
#[test]
fn a_failed_restore_keeps_the_bin_item_cut() {
    use std::os::unix::fs::PermissionsExt;
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let (dir, shut, letters) = (
        home.path().join("folder"),
        home.path().join("shut"),
        home.path().join("Letters"),
    );
    for d in [&dir, &shut, &letters] {
        std::fs::create_dir(d).expect("mkdir");
    }
    std::fs::write(dir.join("a.txt"), "a").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.clone()), &mut ctx);
    ex.delete_now(&[dir.join("a.txt")], &[], &mut ctx);
    ex.finish_puts(&mut ctx);
    ex.run(Command::GoTo(Place::RecycleBin), &mut ctx);
    ex.sv.selection.set_only(Some(0));
    let clip = (ex.run(Command::Cut, &mut ctx).copy_files).expect("the cut");

    ex.run(Command::GoTo(Place::Folder(shut.clone())), &mut ctx);
    std::fs::set_permissions(&shut, PermissionsExt::from_mode(0o555)).expect("chmod");
    ex.run(Command::Paste, &mut ctx);
    ex.pasted(clip.clone(), &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(
        matches!(ex.dialog(), Some(Dialog::Confirm(c)) if c.job.is_some()),
        "the failure asks"
    );
    let abort = reprisekit::controls::dlgtemplate::BUTTON_IDS[3];
    let end = ex.dialog_outcome(reprisekit::controls::form::Event::Pressed(abort), &mut ctx);
    let end = end.and(ex.finish_puts(&mut ctx));
    std::fs::set_permissions(&shut, PermissionsExt::from_mode(0o755)).expect("chmod back");
    assert!(end.cut_moved.is_empty(), "the cut stays on the clipboard");
    assert_eq!(bin_bodies(home.path()), ["a"]);

    ex.run(Command::GoTo(Place::Folder(letters.clone())), &mut ctx);
    ex.run(Command::Paste, &mut ctx);
    ex.pasted(clip, &mut ctx);
    let end = ex.finish_puts(&mut ctx);
    assert_eq!(
        end.cut_moved.len(),
        1,
        "the restored cut leaves the clipboard"
    );
    assert_eq!(read(&letters.join("a.txt")), "a");
}

/// A `--put` move of a bin item, the desktop's paste of a bin cut, restores it under its own name
/// and takes its record; one into the bin is refused and the item stays.
#[test]
fn a_put_move_of_a_bin_item_restores_it() {
    use reprisefs::ops::DropOp;
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let desk = home.path().join("Desktop");
    std::fs::create_dir(&desk).expect("mkdir");
    let mut ctx = test_ctx();
    let files = [("a.txt", "old"), ("a.txt", "new")];
    let (_, mut ex) = bin_under_new_files(home.path(), &files, &mut ctx);
    let bin = home.path().join("Trash");
    let numbered = bin.join("files/a.2.txt");
    assert!(numbered.exists(), "the second sits in the bin numbered");

    ex.put_paths(
        DropOp::Move,
        &[bin.join("files/a.txt")],
        &bin.join("files"),
        &mut ctx,
    );
    ex.finish_puts(&mut ctx);
    let text = match ex.dialog() {
        Some(Dialog::Message { text, .. }) => text.to_string(),
        _ => String::new(),
    };
    assert!(
        text.contains("Cannot paste a.txt into a folder of the Recycle Bin"),
        "{text:?}"
    );
    assert!(
        bin.join("info/a.txt.trashinfo").exists(),
        "it stays in the bin"
    );

    let mut ex = crate::tests::test_explorer(Place::Folder(desk.clone()), &mut ctx);
    ex.put_paths(
        DropOp::Move,
        std::slice::from_ref(&numbered),
        &desk,
        &mut ctx,
    );
    ex.finish_puts(&mut ctx);
    assert_eq!(read(&desk.join("a.txt")), "new");
    assert!(!numbered.exists() && !desk.join("a.2.txt").exists());
    assert!(
        !bin.join("info/a.2.txt.trashinfo").exists(),
        "no record stays behind"
    );
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::Restore));
}

/// A drag out of the bin offers a move alone, and its drop on a folder restores the item there
/// under its own name, taking its record; a copy drop leaves it in the bin.
#[test]
fn a_bin_item_dragged_onto_a_folder_is_restored_there() {
    use reprisefs::ops::DropOp;
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let desk = home.path().join("Desktop");
    std::fs::create_dir(&desk).expect("mkdir");
    let mut ctx = test_ctx();
    let (_, mut ex) = bin_under_new_files(home.path(), &[("a.txt", "old")], &mut ctx);
    let entry = home.path().join("Trash/files/a.txt");
    assert!(
        ex.arm_drag(0, crate::BTN_LEFT, 0, 0).is_some(),
        "the bin arms a drag"
    );
    let reply = ex.drag_motion(40, 40, &mut ctx);
    let out = reply.start_drag.expect("the drag started");
    assert_eq!(out.paths, std::slice::from_ref(&entry));
    assert!(out.moves_only, "a bin item is never copied");

    ex.drop_into(std::slice::from_ref(&entry), &desk, DropOp::Copy, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(entry.exists(), "a copy drop restores nothing");
    assert!(!desk.join("a.txt").exists());

    ex.drop_into(std::slice::from_ref(&entry), &desk, DropOp::Move, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert_eq!(read(&desk.join("a.txt")), "old");
    assert!(!entry.exists(), "it left the bin");
    assert!(
        !home.path().join("Trash/info/a.txt.trashinfo").exists(),
        "no record stays behind"
    );
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::Restore));
}

/// A drive's bin item pasted onto another drive, or a bin item pasted into a trash, is refused
/// with a box naming it as the bin shows it, and stays in the bin.
#[test]
fn a_bin_item_pastes_only_onto_its_drive_and_never_into_a_bin() {
    use std::os::unix::fs::MetadataExt;
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let uid = std::fs::metadata(home.path()).expect("stat").uid();
    let bin = home.path().join(format!("drive/.Trash-{uid}"));
    let letters = home.path().join("Letters");
    let trashed_folder = bin.join("files/folder/sub");
    for d in [trashed_folder.clone(), bin.join("info"), letters.clone()] {
        std::fs::create_dir_all(&d).expect("mkdir");
    }
    let item = bin.join("files/x.2.txt");
    std::fs::write(&item, "x").expect("write");
    let record = "[Trash Info]\nPath=x.txt\nDeletionDate=2026-12-19T10:00:00\n";
    std::fs::write(bin.join("info/x.2.txt.trashinfo"), record).expect("write");
    let mut ctx = test_ctx();
    let refused = |dir: &Path, ctx: &mut Ctx| {
        let mut ex = crate::tests::test_explorer(Place::Folder(dir.to_path_buf()), ctx);
        ex.run(Command::Paste, ctx);
        let clip = FileClip {
            cut: true,
            paths: vec![item.clone()],
        };
        ex.pasted(clip, ctx);
        ex.finish_puts(ctx);
        match ex.dialog() {
            Some(Dialog::Message { text, .. }) => text.to_string(),
            _ => String::new(),
        }
    };

    let text = refused(&letters, &mut ctx);
    assert!(
        text.contains("Cannot paste x.txt here")
            && text.contains("can be pasted only into a folder on that drive"),
        "another drive refuses x.txt: {text:?}"
    );
    assert!(!letters.join("x.txt").exists());
    for dir in [bin.join("files"), bin.join("info"), trashed_folder] {
        let text = refused(&dir, &mut ctx);
        assert!(
            text.contains("Cannot paste x.txt into a folder of the Recycle Bin"),
            "{} refuses x.txt: {text:?}",
            dir.display()
        );
    }
    assert_eq!(read(&item), "x", "it stays in the bin");
    assert!(bin.join("info/x.2.txt.trashinfo").exists());
}

/// A file on another drive goes to that drive's own trash. The Recycle Bin lists it beside the home
/// trash's items, Restore puts it back, Empty clears both.
#[test]
fn the_recycle_bin_holds_every_drives_trash() {
    use std::os::unix::fs::MetadataExt;
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let (dir, drive) = (home.path().join("folder"), home.path().join("drive"));
    std::fs::create_dir(&dir).expect("mkdir");
    std::fs::create_dir(&drive).expect("mkdir");
    std::fs::write(dir.join("h.txt"), "h").expect("write");
    std::fs::write(drive.join("d.txt"), "d").expect("write");
    let table = home.path().join("mounts");
    let rows = format!(
        "/dev/a {} ext4 rw 0 0\n/dev/b {} vfat rw 0 0\n",
        home.path().display(),
        drive.display()
    );
    std::fs::write(&table, rows).expect("write");
    reprisefs::trash::set_mount_table(Some(table));
    let uid = std::fs::metadata(home.path()).expect("stat").uid();
    let drive_files = drive.join(format!(".Trash-{uid}/files"));
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.clone()), &mut ctx);

    ex.delete_now(&[dir.join("h.txt"), drive.join("d.txt")], &[], &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(drive_files.join("d.txt").exists(), "on the drive's trash");
    assert!(home.path().join("Trash/files/h.txt").exists());

    ex.run(Command::GoTo(Place::RecycleBin), &mut ctx);
    assert_eq!(ex.items.len(), 2);
    let d = ex
        .items
        .iter()
        .position(|it| it.name == "d.txt")
        .expect("d");
    assert_eq!(ex.sv.entries[d].folder, drive.display().to_string());
    ex.sv.selection.set_only(Some(d));
    ex.run(Command::Restore, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert_eq!(
        std::fs::read_to_string(drive.join("d.txt")).expect("d"),
        "d"
    );
    assert_eq!(ex.items.len(), 1);

    ex.delete_now(&[drive.join("d.txt")], &[], &mut ctx);
    ex.finish_puts(&mut ctx);
    assert_eq!(ex.items.len(), 2, "the bin re-listed with it");
    empty_now(&mut ex, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.items.is_empty());
    assert_eq!(std::fs::read_dir(&drive_files).expect("files").count(), 0);
    assert!(ex.dialog().is_none(), "no error box");
}

#[test]
fn an_open_recycle_bin_lists_a_drives_trash_once_udisks_reports_it_mounted() {
    use reprisefs::udisks::{Snapshot, Volume};
    use std::os::unix::fs::MetadataExt;
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let drive = home.path().join("stick");
    let uid = std::fs::metadata(home.path()).expect("stat").uid();
    let files = drive.join(format!(".Trash-{uid}/files"));
    std::fs::create_dir_all(&files).expect("mkdir");
    std::fs::write(files.join("d.txt"), "d").expect("write");
    let table = home.path().join("mounts");
    let home_row = format!("/dev/a {} ext4 rw 0 0\n", home.path().display());
    std::fs::write(&table, &home_row).expect("write");
    reprisefs::trash::set_mount_table(Some(table.clone()));
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::RecycleBin, &mut ctx);
    assert!(ex.items.is_empty());
    let listed = |ex: &Explorer| ex.items.iter().any(|it| it.name == "d.txt");
    let stick = |mounts: Vec<PathBuf>, label: &str| Snapshot {
        filesystems: Vec::new(),
        volumes: vec![Volume {
            path: "/block/sdx1".into(),
            device: "/dev/sdx1".into(),
            label: Some(label.into()),
            filesystem: true,
            mounts,
            ..Default::default()
        }],
        ..Default::default()
    };

    ex.volumes_changed(stick(Vec::new(), "STICK"), &mut ctx);
    std::fs::write(
        &table,
        format!("{home_row}/dev/sdx1 {} vfat rw 0 0\n", drive.display()),
    )
    .expect("write");
    ex.volumes_changed(stick(vec![drive.clone()], "STICK"), &mut ctx);
    assert!(
        listed(&ex),
        "the stick's trashed file is listed once it mounts"
    );

    std::fs::write(&table, &home_row).expect("write");
    ex.volumes_changed(stick(vec![drive.clone()], "RENAMED"), &mut ctx);
    assert!(listed(&ex), "a change that moves no mount re-lists nothing");

    ex.volumes_changed(stick(Vec::new(), "RENAMED"), &mut ctx);
    assert!(!listed(&ex), "its file goes once the stick unmounts");
}

#[test]
fn properties_greys_for_several_items_of_the_bin() {
    use reprisekit::controls::menu::MenuItem;
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let gone = ["a.txt", "b.txt"].map(|n| home.path().join(n));
    for path in &gone {
        std::fs::write(path, "x").expect("write");
    }
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(home.path().into()), &mut ctx);
    ex.delete_now(&gone, &[], &mut ctx);
    ex.finish_puts(&mut ctx);
    ex.run(Command::GoTo(Place::RecycleBin), &mut ctx);
    assert_eq!(ex.items.len(), 2);
    for (picked, live) in [(vec![0], true), (vec![0, 1], false)] {
        ex.sv.selection.set = picked.into_iter().collect();
        let menu =
            crate::menus::item_menu(&ex.menu_state(), crate::menus::ItemKind::File, &[], &[]);
        let row = (0..menu.items().len())
            .find(|&i| menu.command(&[i]) == Command::Properties)
            .expect("a Properties row");
        let greyed = matches!(menu.items()[row], MenuItem::Entry { enabled: false, .. });
        assert_eq!(!greyed, live);
        ex.run(Command::Properties, &mut ctx);
        assert_eq!(ex.props.take().is_some(), live, "Alt+Enter does as the row");
    }
}

/// A folder in the Recycle Bin shows the bytes it holds in the Size column, the Details pane and
/// the preview, an empty one 0 bytes, and the status bar counts them, for the folder selected and
/// in the bin's total.
#[test]
fn a_recycled_folder_shows_and_counts_its_size() {
    use reprisefs::props::{format_size, short_size};
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let dir = home.path().join("folder");
    std::fs::create_dir_all(dir.join("big/inner")).expect("mkdir");
    std::fs::create_dir(dir.join("empty")).expect("mkdir");
    std::fs::write(dir.join("big/a"), [0u8; 3000]).expect("write");
    std::fs::write(dir.join("big/inner/b"), [0u8; 2000]).expect("write");
    std::fs::write(dir.join("c.txt"), [0u8; 200]).expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.clone()), &mut ctx);
    let gone = [dir.join("big"), dir.join("empty"), dir.join("c.txt")];
    ex.delete_now(&gone, &[], &mut ctx);
    ex.finish_puts(&mut ctx);
    ex.run(Command::GoTo(Place::RecycleBin), &mut ctx);
    let at = |name: &str| (ex.items.iter().position(|it| it.name == name)).expect(name);
    let (big, empty) = (at("big"), at("empty"));
    let e = &ex.sv.entries[big];
    assert!(e.sized, "the folder's Size cell shows its size");
    assert_eq!(e.size, 5000);
    let e = &ex.sv.entries[empty];
    assert!(e.sized, "an empty folder's Size cell shows 0 bytes");
    assert_eq!(e.size, 0);

    let facts = |i: usize| ex.facts_of(i).expect("facts").size;
    assert_eq!(facts(big), Some(format_size(5000)), "the preview");
    assert_eq!(facts(empty), Some(format_size(0)));
    let details = crate::window::details_text(
        "Recycle Bin",
        crate::place::FolderKind::System,
        &[&ex.items[big]],
        None,
        None,
        true,
    );
    let pane_size = format!("Size: {}", short_size(5000));
    assert!(
        details.iter().any(|(line, _)| *line == pane_size),
        "the Details pane: {details:?}"
    );

    ex.refresh_chrome(&mut ctx);
    assert_eq!(
        ex.status.panels[1].text,
        short_size(5200),
        "the bin's total"
    );
    ex.sv.selection.set_only(Some(big));
    ex.refresh_chrome(&mut ctx);
    assert_eq!(
        ex.status.panels[1].text,
        short_size(5000),
        "the folder selected"
    );
}

/// The Recycle Bin lists where each item came from and when it went, in its columns, status bar and
/// sheet, whose Restore puts the item back. Delete there asks, then deletes the item and its record for
/// good, and Undo no longer offers it, only the Restore; Copy copies nothing.
#[test]
fn the_bin_shows_origins_and_deletes_for_good() {
    use reprisekit::controls::{form, propsheet, shellview};
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let dir = home.path().join("folder");
    std::fs::create_dir(&dir).expect("mkdir");
    for n in ["a.txt", "b.txt"] {
        std::fs::write(dir.join(n), n).expect("write");
    }
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.clone()), &mut ctx);
    ex.delete_now(&[dir.join("a.txt"), dir.join("b.txt")], &[], &mut ctx);
    ex.finish_puts(&mut ctx);
    ex.run(Command::GoTo(Place::RecycleBin), &mut ctx);
    assert_eq!(ex.items.len(), 2);
    assert_eq!(ex.sv.fields, shellview::bin_fields());
    let shown = dir.display().to_string();
    assert!(ex.sv.entries.iter().all(|e| e.folder == shown));
    assert!(ex.sv.entries.iter().all(|e| !e.deleted.is_empty()));
    let at = |ex: &Explorer, n: &str| ex.items.iter().position(|it| it.name == n).expect(n);

    let a = at(&ex, "a.txt");
    ex.sv.selection.set_only(Some(a));
    ex.refresh_chrome(&mut ctx);
    let status = &ex.status.panels[0].text;
    assert!(
        status.starts_with(&format!("Original Location: {shown}; Type: ")),
        "{status}"
    );
    assert!(ex.run(Command::Copy, &mut ctx).copy_files.is_none());

    ex.run(Command::Properties, &mut ctx);
    let p = ex.props.as_ref().expect("the item's sheet");
    assert_eq!(p.restore, ex.bin_item(a));
    assert!(matches!(
        p.sheet.open().item("v_origin").map(|i| &i.control),
        Some(form::Control::Lines(lines)) if lines.concat() == shown
    ));
    let pressed = propsheet::Event::Page(0, form::Event::Pressed(crate::props_dialog::RESTORE));
    ex.props_outcome(pressed, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.props.is_none(), "Restore closed the sheet");
    assert_eq!(
        std::fs::read_to_string(dir.join("a.txt")).expect("a"),
        "a.txt"
    );
    assert_eq!(ex.items.len(), 1);

    let b = at(&ex, "b.txt");
    let files = ex.items[b].path.clone();
    let info = ex.items[b]
        .trashed
        .as_ref()
        .expect("b's record")
        .info
        .clone();
    ex.sv.selection.set_only(Some(b));
    ex.run(Command::Delete { erase: false }, &mut ctx);
    let Some(Dialog::Confirm(c)) = ex.take_up() else {
        panic!("Delete asks first");
    };
    assert!(c.erase, "the bin's Delete is for good");
    assert_eq!(c.title, "Confirm File Delete");
    assert!(c.text.contains("delete 'b.txt'?"), "{}", c.text);
    let items = c
        .bin
        .expect("raised in the bin, it keeps the items as listed");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].0, ex.bin_item(b).expect("b"));
    assert!(items[0].1.is_some());
    ex.erase_from_bin(items, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(std::fs::symlink_metadata(&files).is_err() && !info.exists());
    assert!(!dir.join("b.txt").exists());
    assert!(ex.items.is_empty());
    assert_eq!(
        ex.undo,
        Some(reprisefs::undo::Label::Restore),
        "only a's Restore is left to undo"
    );
    assert!(ex.dialog().is_none(), "no error box");
}

/// An item replaced in the bin under the same name since it was listed is left alone: Yes on the prompt
/// over the old one refuses, Restore on its sheet refuses, and the sheet closes on the next re-listing.
#[test]
fn the_bin_acts_only_on_the_item_it_listed() {
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let (one, two) = (home.path().join("one"), home.path().join("two"));
    for d in [&one, &two] {
        std::fs::create_dir(d).expect("mkdir");
        std::fs::write(d.join("a.txt"), d.display().to_string()).expect("write");
    }
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(one.clone()), &mut ctx);
    ex.delete_now(&[one.join("a.txt")], &[], &mut ctx);
    ex.finish_puts(&mut ctx);
    ex.run(Command::GoTo(Place::RecycleBin), &mut ctx);
    ex.sv.selection.set_only(Some(0));
    let listed = ex.items[0].trashed.as_deref().cloned().expect("a record");
    ex.run(Command::Properties, &mut ctx);
    ex.run(Command::Delete { erase: false }, &mut ctx);

    reprisefs::trash::restore_free(&listed).expect("put back");
    reprisefs::trash::trash(&two.join("a.txt"), None).expect("trash two");
    ex.dialog_event(key_event_alt('y'), &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(listed.files.exists(), "the new item stays");
    assert!(
        ex.answer_failed(reprisefs::progress::Decision::Abort, &mut ctx)
            .is_some(),
        "the failure box says why"
    );

    assert!(ex.props.is_none(), "the sheet went with its item");
    let stale = crate::fileops::BinItem {
        path: listed.files.clone(),
        record: Some(listed.clone()),
    };
    ex.restore_items(vec![stale], &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(listed.files.exists() && !two.join("a.txt").exists());
    assert!(
        ex.answer_failed(reprisefs::progress::Decision::Abort, &mut ctx)
            .is_some()
    );
}

/// Resizing a column or sorting in the Recycle Bin leaves the folder columns and sort settings alone; a folder still saves both.
#[test]
fn the_bins_columns_and_sort_are_not_saved_as_the_folders() {
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let dir = home.path().join("folder");
    std::fs::create_dir(&dir).expect("mkdir");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.clone()), &mut ctx);
    let (columns, sort) = (ex.settings.columns.clone(), ex.settings.sort.clone());
    let release = |ex: &mut Explorer, ctx: &mut Ctx| {
        ex.pointer(
            repriseapp::PointerInput::Release {
                x: 0,
                y: 0,
                button: crate::BTN_LEFT,
                mods: repriseapp::Mods::default(),
            },
            ctx,
        );
    };

    ex.run(Command::GoTo(Place::RecycleBin), &mut ctx);
    ex.resizing = Some((1, 100, 180));
    ex.sv.columns[1].width = 240;
    release(&mut ex, &mut ctx);
    ex.run(Command::Sort(4), &mut ctx);
    assert_eq!(ex.sv.sort, Some((4, true)), "the bin sorts by Type");
    assert_eq!(ex.settings.columns, columns, "folder widths kept");
    assert_eq!(ex.settings.sort, sort, "folder sort kept");

    ex.run(Command::GoTo(Place::Folder(dir)), &mut ctx);
    assert_eq!(ex.sv.columns.len(), 4);
    ex.resizing = Some((1, 100, 94));
    ex.sv.columns[1].width = 120;
    release(&mut ex, &mut ctx);
    ex.run(Command::Sort(2), &mut ctx);
    assert_eq!(
        ex.settings
            .width(reprisekit::controls::shellview::Field::Size),
        Some(120),
        "a folder saves its widths"
    );
    assert_eq!(
        ex.settings.folder_sort(),
        (2, true),
        "a folder saves its sort"
    );
}

/// Emptying the Recycle Bin drops the undos that would have restored a trashed file and keeps every
/// other one; a failed empty leaves the stack alone.
#[test]
fn emptying_the_bin_drops_only_the_trash_undos() {
    use std::os::unix::fs::PermissionsExt;
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let dir = home.path().join("folder");
    std::fs::create_dir(&dir).expect("mkdir");
    std::fs::write(dir.join("a.txt"), "1").expect("write");
    std::fs::rename(dir.join("a.txt"), dir.join("moved.txt")).expect("rename");
    std::fs::write(dir.join("b.txt"), "2").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.clone()), &mut ctx);

    ex.undos.push(Undoable::Move {
        from: dir.join("a.txt"),
        to: dir.join("moved.txt"),
        listed: false,
        id: None,
        left: None,
        link: None,
    });
    ex.delete_now(&[dir.join("b.txt")], &[], &mut ctx);
    ex.finish_puts(&mut ctx);
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::Delete));

    let files = home.path().join("Trash/files");
    let _writable_again = Mode0700(files.clone());
    let mode = |m: u32| {
        std::fs::set_permissions(&files, std::fs::Permissions::from_mode(m)).expect("chmod")
    };
    mode(0o500);
    empty_now(&mut ex, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(
        matches!(ex.dialog(), Some(crate::dialogs::Dialog::Message { .. })),
        "the failure is reported"
    );
    assert_eq!(std::fs::read_dir(&files).expect("the trash").count(), 1);
    assert_eq!(
        ex.undo,
        Some(reprisefs::undo::Label::Delete),
        "nothing was forgotten"
    );

    mode(0o700);
    ex.take_up();
    empty_now(&mut ex, &mut ctx);
    ex.finish_puts(&mut ctx);

    assert_eq!(std::fs::read_dir(&files).expect("the trash").count(), 0);
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::Move));
}

/// An item in the bin that cannot go whole is named in the failure by its path in the bin.
#[test]
fn a_failed_empty_names_the_entry_by_its_path_in_the_bin() {
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let src = home.path().join("src");
    std::fs::create_dir_all(src.join("sub")).expect("mkdir");
    std::fs::write(src.join("sub/locked"), "x").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(home.path().to_path_buf()), &mut ctx);
    ex.delete_now(std::slice::from_ref(&src), &[], &mut ctx);
    ex.finish_puts(&mut ctx);
    let sub = home.path().join("Trash/files/src/sub");
    let _writable_again = Mode0700(sub.clone());
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o500)).expect("chmod");

    empty_now(&mut ex, &mut ctx);
    ex.finish_puts(&mut ctx);
    let Some(Dialog::Message { text, .. }) = ex.dialog() else {
        panic!("the failure is reported");
    };
    assert_eq!(
        text,
        "Cannot empty the Recycle Bin: 1 item could not be deleted: src/sub/locked: Access is denied"
    );
}

/// Empty Recycle Bin of all that the bins hold, answered with Yes at once.
fn empty_now(ex: &mut Explorer, ctx: &mut Ctx) {
    let counted = reprisefs::trash::Bins::system().expect("a bin").counted();
    ex.empty_bin_now(&counted, ctx);
}

/// Emptying a bin whose question stands: `a.txt` was deleted, `meanwhile` runs, then Yes. What is
/// left in the bin's folder `files`, by name, and in `info`.
fn emptied_after(
    home: &Path,
    ctx: &mut Ctx,
    meanwhile: impl FnOnce(&mut Explorer, &mut Ctx),
) -> (Explorer, [Vec<String>; 2]) {
    let mut ex = crate::tests::test_explorer(Place::Folder(home.to_path_buf()), ctx);
    std::fs::write(home.join("a.txt"), "a").expect("write");
    ex.delete_now(&[home.join("a.txt")], &[], ctx);
    ex.finish_puts(ctx);
    // Deleted an hour ago: a delete in the test then never falls on the same clock tick.
    let record = std::fs::File::open(home.join("Trash/info/a.txt.trashinfo")).expect("a record");
    let hour_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
    record.set_modified(hour_ago).expect("set the time");
    ex.run(Command::GoTo(Place::RecycleBin), ctx);
    ex.run(Command::EmptyRecycleBin, ctx);
    ex.finish_puts(ctx);
    assert!(matches!(ex.dialog(), Some(Dialog::Confirm(c)) if c.text.contains("'a.txt'")));
    meanwhile(&mut ex, ctx);
    ex.dialog_event(key_event_alt('y'), ctx);
    ex.finish_puts(ctx);
    let left = ["files", "info"].map(|of| {
        let mut names: Vec<String> = std::fs::read_dir(home.join("Trash").join(of))
            .expect("the trash")
            .map(|e| e.expect("an entry").file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    });
    (ex, left)
}

#[test]
fn what_another_program_deletes_while_the_empty_question_stands_stays() {
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let mut ctx = test_ctx();
    let late = home.path().join("late.txt");
    std::fs::write(&late, "late").expect("write");
    let (ex, [files, info]) = emptied_after(home.path(), &mut ctx, |_, _| {
        reprisefs::trash::trash(&late, None).expect("trash");
    });
    assert_eq!(
        (files, info),
        (vec!["late.txt".into()], vec!["late.txt.trashinfo".into()])
    );
    assert!(ex.dialog().is_none(), "no error box");
    assert_eq!(ex.items.len(), 1, "the window lists it");
}

#[test]
fn a_delete_while_the_empty_question_stands_keeps_its_undo() {
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let mut ctx = test_ctx();
    let late = home.path().join("late.txt");
    std::fs::write(&late, "late").expect("write");
    let (mut ex, _) = emptied_after(home.path(), &mut ctx, |ex, ctx| {
        ex.delete_now(std::slice::from_ref(&late), &[], ctx);
        ex.finish_puts(ctx);
    });
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::Delete));
    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert_eq!(std::fs::read_to_string(&late).expect("back"), "late");
    assert_eq!(ex.undo, None, "a.txt's went with it");
}

/// The same file, restored and deleted again, is in the bin for a second time.
#[test]
fn an_item_restored_and_deleted_again_while_the_empty_question_stands_stays() {
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let mut ctx = test_ctx();
    let a = home.path().join("a.txt");
    let entry = home.path().join("Trash/files/a.txt");
    let (ex, [files, info]) = emptied_after(home.path(), &mut ctx, |_, _| {
        let listed = reprisefs::trash::trashed(&entry).expect("a record");
        reprisefs::trash::restore_free(&listed).expect("put back");
        reprisefs::trash::trash(&a, None).expect("trash");
    });
    assert_eq!(
        (files, info),
        (vec!["a.txt".into()], vec!["a.txt.trashinfo".into()])
    );
    assert!(ex.dialog().is_none(), "no error box");
}

#[test]
fn an_item_that_went_while_the_question_stood_is_no_error() {
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let mut ctx = test_ctx();
    let a = home.path().join("a.txt");
    let entry = home.path().join("Trash/files/a.txt");
    let back = || {
        let listed = reprisefs::trash::trashed(&entry).expect("a record");
        reprisefs::trash::restore_free(&listed).expect("put back");
    };
    let (mut ex, _) = emptied_after(home.path(), &mut ctx, |_, _| back());
    assert!(ex.dialog().is_none(), "Empty");
    assert!(a.exists());

    ex.delete_now(std::slice::from_ref(&a), &[], &mut ctx);
    ex.finish_puts(&mut ctx);
    ex.sv.selection.set_only(Some(0));
    ex.run(Command::Delete { erase: false }, &mut ctx);
    ex.finish_puts(&mut ctx);
    back();
    ex.dialog_event(key_event_alt('y'), &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.dialog().is_none(), "Delete on the picked item");
    assert!(a.exists());
}

/// Items that a program moved into the bin without a record: the name is all they share.
#[test]
fn a_picked_item_without_a_record_goes_only_while_it_is_the_one_picked() {
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let files = home.path().join("Trash/files");
    std::fs::create_dir_all(&files).expect("mkdir");
    let mut ctx = test_ctx();
    for other in [true, false] {
        std::fs::write(files.join("x"), "one").expect("write");
        let mut ex = crate::tests::test_explorer(Place::RecycleBin, &mut ctx);
        ex.sv.selection.set_only(Some(0));
        ex.run(Command::Delete { erase: false }, &mut ctx);
        ex.finish_puts(&mut ctx);
        if other {
            std::fs::write(home.path().join("two"), "two").expect("write");
            std::fs::rename(home.path().join("two"), files.join("x")).expect("rename");
        }
        ex.dialog_event(key_event_alt('y'), &mut ctx);
        ex.finish_puts(&mut ctx);
        assert_eq!(files.join("x").exists(), other);
        assert_eq!(ex.dialog().is_some(), other, "the box says that it changed");
    }
}

/// The new file has the path in the bin that the history knows the erased one by.
#[test]
fn a_file_deleted_under_an_erased_items_name_before_the_empty_ends_keeps_its_undo() {
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(home.path().to_path_buf()), &mut ctx);
    let a = home.path().join("a.txt");
    std::fs::write(&a, "old").expect("write");
    ex.delete_now(std::slice::from_ref(&a), &[], &mut ctx);
    ex.finish_puts(&mut ctx);
    // The window hears of the end of the job in `finish_puts`.
    empty_now(&mut ex, &mut ctx);
    while std::fs::symlink_metadata(home.path().join("Trash/info/a.txt.trashinfo")).is_ok() {
        std::thread::yield_now();
    }
    std::thread::sleep(std::time::Duration::from_millis(100));
    std::fs::write(&a, "new").expect("write");
    let (again, _) = reprisefs::trash::trash(&a, None).expect("trash");
    ex.undos.push(Undoable::Trash(again));
    ex.finish_puts(&mut ctx);

    assert_eq!(ex.undo, Some(reprisefs::undo::Label::Delete));
    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert_eq!(std::fs::read_to_string(&a).expect("back"), "new");
}

#[test]
fn an_empty_that_fails_drops_the_undos_of_what_went_and_keeps_that_of_what_stayed() {
    use std::os::unix::fs::PermissionsExt;
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(home.path().to_path_buf()), &mut ctx);
    let (stuck, a) = (home.path().join("stuck"), home.path().join("a.txt"));
    std::fs::create_dir_all(stuck.join("sub/f")).expect("mkdir");
    std::fs::write(&a, "a").expect("write");
    for path in [&stuck, &a] {
        ex.delete_now(std::slice::from_ref(path), &[], &mut ctx);
        ex.finish_puts(&mut ctx);
    }
    let sub = home.path().join("Trash/files/stuck/sub");
    let _writable_again = Mode0700(sub.clone());
    std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o500)).expect("chmod");
    empty_now(&mut ex, &mut ctx);
    ex.finish_puts(&mut ctx);

    assert!(matches!(ex.dialog(), Some(Dialog::Message { .. })));
    assert!(!home.path().join("Trash/files/a.txt").exists());
    let top = ex.undos.top(|_, u| match u {
        Undoable::Trash(t) => t.original.clone(),
        other => panic!("{other:?}"),
    });
    assert_eq!(top, Some(stuck));
}

#[test]
fn a_picked_item_of_a_drive_that_went_is_told_and_keeps_its_undo() {
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let drive = home.path().join("STICK");
    std::fs::create_dir(&drive).expect("mkdir");
    std::fs::write(drive.join("d.txt"), "d").expect("write");
    let table = home.path().join("mounts");
    let row = |at: &Path| format!("/dev/b {} vfat rw 0 0\n", at.display());
    std::fs::write(&table, row(home.path()) + &row(&drive)).expect("write");
    reprisefs::trash::set_mount_table(Some(table.clone()));
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(drive.clone()), &mut ctx);
    ex.delete_now(&[drive.join("d.txt")], &[], &mut ctx);
    ex.finish_puts(&mut ctx);
    ex.run(Command::GoTo(Place::RecycleBin), &mut ctx);
    let d = ex.bin_item(0).expect("d.txt");
    let now = reprisefs::trash::Arrival::of(&d.path, d.record.as_ref());
    std::fs::rename(&drive, home.path().join("away")).expect("rename");
    std::fs::write(&table, row(home.path())).expect("write");
    ex.erase_from_bin(vec![(d, now)], &mut ctx);
    ex.finish_puts(&mut ctx);

    let (_, text) = ex
        .answer_failed(reprisefs::progress::Decision::Abort, &mut ctx)
        .expect("a box says so");
    assert_eq!(
        text,
        "Cannot delete d.txt: the drive STICK is not connected"
    );
    ex.finish_puts(&mut ctx);
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::Delete));
}

/// STICK's bin holds an item and cannot be opened.
#[test]
fn an_empty_names_a_drive_whose_bin_could_not_be_read_with_and_without_other_items() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let drive = home.path().join("STICK");
    let uid = std::fs::metadata(home.path()).expect("stat").uid();
    let own = drive.join(format!(".Trash-{uid}"));
    std::fs::create_dir_all(own.join("files/kept")).expect("mkdir");
    let table = home.path().join("mounts");
    std::fs::write(&table, format!("/dev/b {} vfat rw 0 0\n", drive.display())).expect("write");
    reprisefs::trash::set_mount_table(Some(table));
    let _readable_again = Mode0700(own.clone());
    std::fs::set_permissions(&own, std::fs::Permissions::from_mode(0o000)).expect("chmod");
    let left_out = "The Recycle Bin of STICK could not be read, so its items stay.";
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::RecycleBin, &mut ctx);

    ex.run(Command::EmptyRecycleBin, &mut ctx);
    ex.finish_puts(&mut ctx);
    let Some(Dialog::Message { text, .. }) = ex.take_up() else {
        panic!("a box says why nothing happens");
    };
    assert_eq!(text.replace('\n', " "), left_out);

    std::fs::write(home.path().join("a.txt"), "a").expect("write");
    reprisefs::trash::trash(&home.path().join("a.txt"), None).expect("trash");
    ex.run(Command::EmptyRecycleBin, &mut ctx);
    ex.finish_puts(&mut ctx);
    let Some(Dialog::Confirm(c)) = ex.dialog() else {
        panic!("Empty asks first");
    };
    let asked = c.text.replace('\n', " ");
    assert_eq!(
        asked,
        format!("{left_out} Are you sure you want to permanently delete 'a.txt'?")
    );
    ex.dialog_event(key_event_alt('y'), &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.dialog().is_none(), "the question said it already");
    assert!(!home.path().join("Trash/files/a.txt").exists());
}

/// The question counts what goes, also what the view hides, and says so.
#[test]
fn the_empty_question_counts_hidden_items_too() {
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    for name in [".hidden", "seen"] {
        std::fs::write(home.path().join(name), "x").expect("write");
        reprisefs::trash::trash(&home.path().join(name), None).expect("trash");
    }
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::RecycleBin, &mut ctx);
    assert_eq!(ex.items.len(), 1);
    let question = "Are you sure you want to permanently delete these 2 items?";
    let hidden = "1 item in the Recycle Bin is hidden.";
    for (shown, asks) in [
        (false, format!("{hidden} {question}")),
        (true, question.to_string()),
    ] {
        ex.folders.show_hidden = shown;
        ex.run(Command::EmptyRecycleBin, &mut ctx);
        ex.finish_puts(&mut ctx);
        let Some(Dialog::Confirm(c)) = ex.take_up() else {
            panic!("Empty asks first");
        };
        assert_eq!(c.text.replace('\n', " "), asks);
    }
}

/// Two folders named `d` deleted from different places: the second sits in the bin as `d.2`, and
/// the listing, the Delete question, its sheet, the failures and Empty's question all call it `d`.
#[test]
fn a_numbered_duplicate_is_shown_under_its_original_name() {
    use reprisefs::progress::Decision;
    use std::os::unix::fs::PermissionsExt;
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let (one, two) = (home.path().join("one"), home.path().join("two"));
    for d in [&one, &two] {
        std::fs::create_dir_all(d.join("d/sub")).expect("mkdir");
        std::fs::write(d.join("d/sub/locked"), "x").expect("write");
    }
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(home.path().to_path_buf()), &mut ctx);
    for d in [&one, &two] {
        ex.delete_now(&[d.join("d")], &[], &mut ctx);
        ex.finish_puts(&mut ctx);
    }
    let numbered = home.path().join("Trash/files/d.2");
    assert!(numbered.is_dir(), "the second sits in the bin numbered");

    ex.run(Command::GoTo(Place::RecycleBin), &mut ctx);
    let names: Vec<&str> = ex.sv.entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["d", "d"]);
    let at = |ex: &Explorer| {
        ex.items
            .iter()
            .position(|it| it.path == numbered)
            .expect("d.2")
    };
    let shut = |p: &Path, m: u32| {
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).expect("chmod")
    };

    ex.sv.selection.set_only(Some(at(&ex)));
    ex.run(Command::Delete { erase: false }, &mut ctx);
    let Some(Dialog::Confirm(c)) = ex.take_up() else {
        panic!("Delete asks first");
    };
    assert!(c.text.contains("'d'"), "{}", c.text);

    ex.run(Command::Properties, &mut ctx);
    assert_eq!(ex.props.take().expect("the sheet").caption, "d");

    let _writable = [Mode0700(two.clone()), Mode0700(numbered.join("sub"))];
    shut(&two, 0o500);
    ex.restore_items(vec![ex.bin_item(at(&ex)).expect("d.2")], &mut ctx);
    ex.finish_puts(&mut ctx);
    let (_, text) = ex.answer_failed(Decision::Abort, &mut ctx).expect("a box");
    assert_eq!(
        text,
        format!(
            "Cannot restore d: you do not have permission to add files to {}",
            two.display()
        )
    );
    shut(&two, 0o700);

    shut(&numbered.join("sub"), 0o500);
    let d2 = ex.bin_item(at(&ex)).expect("d.2");
    let now = reprisefs::trash::Arrival::of(&d2.path, d2.record.as_ref());
    ex.erase_from_bin(vec![(d2, now)], &mut ctx);
    ex.finish_puts(&mut ctx);
    let (_, text) = ex.answer_failed(Decision::Abort, &mut ctx).expect("a box");
    assert_eq!(text, "Cannot delete d: sub/locked: Access is denied");

    let first = ex
        .items
        .iter()
        .position(|it| it.path != numbered)
        .expect("d");
    ex.restore_items(vec![ex.bin_item(first).expect("d")], &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(one.join("d").is_dir(), "the first is back");
    assert_eq!(ex.items.len(), 1);
    ex.confirm_empty_bin(&mut ctx);
    ex.finish_puts(&mut ctx);
    let Some(Dialog::Confirm(c)) = ex.take_up() else {
        panic!("Empty asks first");
    };
    assert!(c.text.contains("'d'"), "{}", c.text);
    empty_now(&mut ex, &mut ctx);
    ex.finish_puts(&mut ctx);
    let Some(Dialog::Message { text, .. }) = ex.dialog() else {
        panic!("the failure is reported");
    };
    assert_eq!(
        text,
        "Cannot empty the Recycle Bin: 1 item could not be deleted: d/sub/locked: Access is denied"
    );
}

/// `notes` deleted twice sits in the bin as `notes.2` for its second copy: the Type column, the
/// Details pane and its sheet read the type of `notes`, a plain "File".
#[test]
fn a_numbered_duplicate_is_typed_by_its_original_name() {
    use reprisekit::controls::form;
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let (one, two) = (home.path().join("one"), home.path().join("two"));
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(home.path().to_path_buf()), &mut ctx);
    // `notes.2` has a type no database describes: its sheet still keeps the listing's type.
    ex.globs = std::sync::Arc::new(reprisefs::apps::MimeDb::parse([
        "50:application/x-reprise-two:*.2\n",
    ]));
    ex.globs_landed = true;
    for d in [&one, &two] {
        std::fs::create_dir(d).expect("mkdir");
        std::fs::write(d.join("notes"), "x").expect("write");
        ex.delete_now(&[d.join("notes")], &[], &mut ctx);
        ex.finish_puts(&mut ctx);
    }
    let numbered = home.path().join("Trash/files/notes.2");
    assert!(numbered.is_file(), "the second sits in the bin numbered");

    ex.run(Command::GoTo(Place::RecycleBin), &mut ctx);
    let kinds: Vec<&str> = ex.items.iter().map(|it| it.kind.as_str()).collect();
    assert_eq!(kinds, ["File", "File"]);
    let at = ex
        .items
        .iter()
        .position(|it| it.path == numbered)
        .expect("notes.2");
    assert_eq!(ex.items[at].mime, None);
    ex.sv.selection.set_only(Some(at));
    ex.refresh_chrome(&mut ctx);
    assert!(
        ex.status.panels[0].text.contains("Type: File; "),
        "{}",
        ex.status.panels[0].text
    );

    ex.run(Command::Properties, &mut ctx);
    let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while ex.type_read.is_some() {
        assert!(
            std::time::Instant::now() < until,
            "the type read never landed"
        );
        ex.wake(&mut ctx);
        std::thread::yield_now();
    }
    let p = ex.props.as_ref().expect("the sheet");
    assert_eq!(p.info.type_name, "File");
    assert!(matches!(
        p.sheet.open().item("v_type").map(|i| &i.control),
        Some(form::Control::Lines(lines)) if lines == &["File"]
    ));
}

/// `files` deleted from `home/folder` to the bin with their bodies, new files put in their places
/// (a name ending in `/` a folder holding `r.txt`), and the window on the Recycle Bin.
fn bin_under_new_files(
    home: &Path,
    files: &[(&str, &str)],
    ctx: &mut repriseapp::Ctx,
) -> (PathBuf, Explorer) {
    let dir = home.join("folder");
    std::fs::create_dir(&dir).expect("mkdir");
    let write = |name: &str, body: &str| match name.strip_suffix('/') {
        Some(folder) => {
            std::fs::create_dir(dir.join(folder)).expect("mkdir");
            std::fs::write(dir.join(folder).join("r.txt"), body).expect("write");
        }
        None => std::fs::write(dir.join(name), body).expect("write"),
    };
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.clone()), ctx);
    for (name, body) in files {
        write(name, body);
        let path = dir.join(name.trim_end_matches('/'));
        ex.delete_now(&[path], &[], ctx);
        ex.finish_puts(ctx);
        write(name, &body.replace("old", "new"));
    }
    ex.run(Command::GoTo(Place::RecycleBin), ctx);
    assert_eq!(ex.items.len(), files.len());
    (dir, ex)
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).expect("read")
}

/// What the Recycle Bin's files but `skip` hold, sorted.
fn bin_bodies_except(home: &Path, skip: &Path) -> Vec<String> {
    let files = std::fs::read_dir(home.join("Trash/files")).expect("the bin");
    let mut bodies: Vec<String> = (files.flatten())
        .filter(|e| e.path() != skip)
        .map(|e| read(&e.path()))
        .collect();
    bodies.sort();
    bodies
}

/// What the Recycle Bin's files hold, sorted.
fn bin_bodies(home: &Path) -> Vec<String> {
    let files = std::fs::read_dir(home.join("Trash/files")).expect("the bin");
    let mut bodies: Vec<String> = files.flatten().map(|e| read(&e.path())).collect();
    bodies.sort();
    bodies
}

/// Restore onto taken names asks about each: Yes sends the file there to the bin and restores
/// over it, Skip leaves the item in the bin, Keep both restores it numbered. Undo puts the
/// replaced file back and both restored ones in the bin.
#[test]
fn restore_onto_a_taken_name_asks_and_carries_out_each_answer() {
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let mut ctx = test_ctx();
    let files = [("a.txt", "old a"), ("b.txt", "old b"), ("c.txt", "old c")];
    let (dir, mut ex) = bin_under_new_files(home.path(), &files, &mut ctx);

    ex.run(Command::Restore, &mut ctx);
    for (name, key) in [("a.txt", 'y'), ("b.txt", 's'), ("c.txt", 'k')] {
        assert_eq!(
            asked(&ex),
            Some(("Confirm File Replace".to_string(), name.to_string()))
        );
        let Some(Dialog::Replace(ask)) = ex.dialog() else {
            panic!("the question is up");
        };
        let named = crate::place::shown(&dir);
        assert_eq!(ask.fields.folder, Some(named), "the window shows the bin");
        ex.dialog_event(key_event_alt(key), &mut ctx);
    }
    assert!(ex.dialog().is_none());
    ex.finish_puts(&mut ctx);

    assert_eq!(read(&dir.join("a.txt")), "old a");
    assert_eq!(read(&dir.join("b.txt")), "new b");
    assert_eq!(read(&dir.join("c.txt")), "new c");
    assert_eq!(read(&dir.join("c (2).txt")), "old c");
    assert!(!dir.join("a (2).txt").exists() && !dir.join("b (2).txt").exists());
    assert_eq!(bin_bodies(home.path()), ["new a", "old b"]);
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::Restore));

    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert_eq!(read(&dir.join("a.txt")), "new a");
    assert!(!dir.join("c (2).txt").exists());
    assert_eq!(bin_bodies(home.path()), ["old a", "old b", "old c"]);
}

/// The process left by closing `ex`'s window with its first bin item's sheet up, Restore pressed
/// on that sheet and woken till a box comes up.
fn restored_from_kept_sheet(
    dir: &Path,
    mut ex: Explorer,
    ctx: &mut repriseapp::Ctx,
) -> crate::Lazy {
    use repriseapp::App;
    use reprisekit::controls::{form, propsheet};
    ex.sv.selection.set_only(Some(0));
    ex.run(Command::Properties, ctx);
    ex.finish_puts(ctx);
    assert!(ex.props.as_ref().is_some_and(|p| p.restore.is_some()));
    let mut app = crate::Lazy {
        start: crate::parse_args([dir.as_os_str().to_os_string()]),
        inner: Some(ex),
        units: reprisekit::theme::TextUnits::ONE,
    };
    let closed = app.event(crate::MAIN, repriseapp::Event::CloseRequest, ctx);
    assert!(!closed.quit, "the sheet keeps the process");
    let ex = app.inner.as_mut().expect("the process");
    let pressed = propsheet::Event::Page(0, form::Event::Pressed(crate::props_dialog::RESTORE));
    ex.props_outcome(pressed, ctx);
    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while app.inner.as_ref().is_some_and(|ex| ex.dialog().is_none()) {
        assert!(std::time::Instant::now() < end, "a box comes up");
        let woke = app.event(crate::MAIN, repriseapp::Event::Wake, ctx);
        assert!(!woke.quit, "no quit before the box");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    app
}

/// Sends `ev` to `win`, then wakes `app` till its process quits.
fn quit_after(
    app: &mut crate::Lazy,
    win: repriseapp::WinId,
    ev: repriseapp::Event,
    ctx: &mut repriseapp::Ctx,
) {
    use repriseapp::App;
    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let mut quit = app.event(win, ev, ctx).quit;
    while !quit {
        assert!(std::time::Instant::now() < end, "the process quits");
        quit = app.event(crate::MAIN, repriseapp::Event::Wake, ctx).quit;
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// The user is still there to answer, so the closed window's No to every clash does not apply.
#[test]
fn restore_from_a_sheet_its_closed_window_left_still_asks_about_a_taken_name() {
    use repriseapp::{Caption, Extended};
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let mut ctx = test_ctx();
    let (dir, ex) = bin_under_new_files(home.path(), &[("a.txt", "old a")], &mut ctx);
    let mut app = restored_from_kept_sheet(&dir, ex, &mut ctx);
    let ex = app.inner.as_ref().expect("the process");
    assert_eq!(
        asked(ex),
        Some(("Confirm File Replace".to_string(), "a.txt".to_string()))
    );
    let win = ex.dialog_win();
    assert_eq!(app.caption(win), Caption::Fixed, "with a task button");

    quit_after(&mut app, win, key_event_alt('y'), &mut ctx);
    assert_eq!(read(&dir.join("a.txt")), "old a");
    assert_eq!(bin_bodies(home.path()), ["new a"]);
}

/// The folder the item goes back to is read-only, so its move fails.
#[test]
fn a_restore_from_a_sheet_its_closed_window_left_tells_its_failure() {
    use std::os::unix::fs::PermissionsExt;
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let mut ctx = test_ctx();
    let (dir, ex) = bin_under_new_files(home.path(), &[("a.txt", "old a")], &mut ctx);
    std::fs::remove_file(dir.join("a.txt")).expect("rm");
    std::fs::set_permissions(&dir, PermissionsExt::from_mode(0o555)).expect("chmod");
    let mut app = restored_from_kept_sheet(&dir, ex, &mut ctx);
    std::fs::set_permissions(&dir, PermissionsExt::from_mode(0o755)).expect("chmod back");
    let ex = app.inner.as_ref().expect("the process");
    let Some(Dialog::Message { title, .. }) = ex.dialog() else {
        panic!("the failure is told in a box");
    };
    assert_eq!(title, "Error Restoring File or Folder");
    assert_eq!(bin_bodies(home.path()), ["old a"]);

    let win = ex.dialog_win();
    quit_after(&mut app, win, key_event_escape(), &mut ctx);
}

#[test]
fn cancel_on_a_restore_s_prompt_restores_nothing() {
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let mut ctx = test_ctx();
    let files = [("a.txt", "old a"), ("b.txt", "old b")];
    let (dir, mut ex) = bin_under_new_files(home.path(), &files, &mut ctx);
    std::fs::remove_file(dir.join("b.txt")).expect("remove");

    ex.run(Command::Restore, &mut ctx);
    ex.dialog_event(key_event_escape(), &mut ctx);
    ex.finish_puts(&mut ctx);

    assert!(ex.dialog().is_none() && ex.removing.is_none());
    assert_eq!(read(&dir.join("a.txt")), "new a");
    assert!(
        !dir.join("b.txt").exists(),
        "not even the item with a free name"
    );
    assert_eq!(bin_bodies(home.path()), ["old a", "old b"]);
}

/// A folder restored onto a folder merges: Yes on a file inside sends the file there to the bin.
#[test]
fn restore_onto_a_folder_merges_asking_about_each_clashing_file() {
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let mut ctx = test_ctx();
    let (dir, mut ex) = bin_under_new_files(home.path(), &[("D/", "old r")], &mut ctx);
    let bin_d = ex.items[0].path.clone();
    std::fs::write(bin_d.join("only.txt"), "only").expect("write");

    ex.run(Command::Restore, &mut ctx);
    assert_eq!(
        asked(&ex),
        Some(("Confirm Folder Replace".to_string(), "D".to_string()))
    );
    ex.dialog_event(key_event_alt('y'), &mut ctx);
    assert_eq!(
        asked(&ex),
        Some(("Confirm File Replace".to_string(), "r.txt".to_string()))
    );
    assert!(
        matches!(ex.dialog(), Some(Dialog::Replace(r)) if r.fields.folder.as_deref() == Some("D")),
        "the file inside names the folder 'D'"
    );
    assert!(
        matches!(ex.dialog(), Some(Dialog::Replace(r)) if !r.fields.keep_both),
        "a file inside a restore's merge offers no Keep both"
    );
    ex.dialog_event(key_event_alt('y'), &mut ctx);
    assert!(ex.dialog().is_none());
    ex.finish_puts(&mut ctx);

    assert_eq!(read(&dir.join("D/r.txt")), "old r");
    assert_eq!(read(&dir.join("D/only.txt")), "only");
    assert_eq!(bin_bodies(home.path()), ["new r"]);
}

/// Undo of a merge answered Yes on one file and Skip on another takes back what came in, puts the
/// replaced file back, and leaves the folder's own Undo Delete, since part of it stayed in the bin.
#[test]
fn undoing_a_restore_merge_takes_back_what_came_in_and_keeps_the_folder_s_undo_delete() {
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let mut ctx = test_ctx();
    let (dir, mut ex) = bin_under_new_files(home.path(), &[("D/", "old r")], &mut ctx);
    let bin_d = ex.items[0].path.clone();
    std::fs::write(bin_d.join("only.txt"), "only").expect("write");
    std::fs::write(bin_d.join("s.txt"), "old s").expect("write");
    std::fs::write(dir.join("D/s.txt"), "new s").expect("write");

    ex.run(Command::Restore, &mut ctx);
    for (name, key) in [("D", 'y'), ("r.txt", 'y'), ("s.txt", 's')] {
        assert_eq!(asked(&ex).map(|(_, n)| n).as_deref(), Some(name));
        ex.dialog_event(key_event_alt(key), &mut ctx);
    }
    ex.finish_puts(&mut ctx);
    assert_eq!(read(&dir.join("D/r.txt")), "old r");
    assert_eq!(read(&dir.join("D/only.txt")), "only");
    assert_eq!(read(&bin_d.join("s.txt")), "old s");
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::Restore));

    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);

    assert!(ex.dialog().is_none(), "nothing to report");
    assert_eq!(read(&dir.join("D/r.txt")), "new r");
    assert_eq!(read(&dir.join("D/s.txt")), "new s");
    assert!(!dir.join("D/only.txt").exists());
    for (name, body) in [("only.txt", "only"), ("r.txt", "old r"), ("s.txt", "old s")] {
        assert_eq!(read(&bin_d.join(name)), body);
    }
    let binned = std::fs::read_dir(home.path().join("Trash/files")).expect("the bin");
    assert_eq!(binned.count(), 1, "only the folder");
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::Delete));
}

/// A merge that takes the whole folder out of the bin drops the folder's Undo Delete: Undo of the
/// merge lists the folder again under a record of its own.
#[test]
fn undoing_a_whole_restore_merge_leaves_no_undo_delete_of_the_folder() {
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let mut ctx = test_ctx();
    let (dir, mut ex) = bin_under_new_files(home.path(), &[("D/", "old r")], &mut ctx);
    let bin_d = ex.items[0].path.clone();
    ex.run(Command::Restore, &mut ctx);
    for _ in ["D", "r.txt"] {
        ex.dialog_event(key_event_alt('y'), &mut ctx);
    }
    ex.finish_puts(&mut ctx);
    assert!(!bin_d.exists(), "the merge took all of it");
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::Restore));

    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);

    assert!(ex.dialog().is_none(), "nothing to report");
    assert_eq!(read(&dir.join("D/r.txt")), "new r");
    assert_eq!(read(&bin_d.join("r.txt")), "old r");
    assert_eq!(ex.undo, None);
}

/// An Undo of a merge that finds a merged file edited leaves it, with the file it replaced, and
/// names it; the rest goes back.
#[test]
fn undoing_a_restore_merge_names_an_edited_file_it_leaves() {
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let mut ctx = test_ctx();
    let (dir, mut ex) = bin_under_new_files(home.path(), &[("D/", "old r")], &mut ctx);
    let bin_d = ex.items[0].path.clone();
    std::fs::write(bin_d.join("only.txt"), "only").expect("write");
    ex.run(Command::Restore, &mut ctx);
    for _ in ["D", "r.txt"] {
        ex.dialog_event(key_event_alt('y'), &mut ctx);
    }
    ex.finish_puts(&mut ctx);
    std::fs::write(dir.join("D/r.txt"), "old r, edited").expect("write");

    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);

    match ex.dialog().expect("what stayed is reported") {
        Dialog::Message { text, .. } => assert!(
            text.contains("D/r.txt stays where it is")
                && text.contains("'r.txt' has changed since it was restored"),
            "{text}"
        ),
        _ => panic!("a message box"),
    }
    assert_eq!(read(&dir.join("D/r.txt")), "old r, edited");
    assert_eq!(read(&bin_d.join("only.txt")), "only");
    assert_eq!(bin_bodies_except(home.path(), &bin_d), ["new r"]);
}

/// A merge too big to undo, answered Skip on one file so the folder's Undo Delete would still
/// apply: Ctrl+Z after it reaches nothing.
#[test]
fn a_restore_merge_too_big_to_undo_leaves_nothing_earlier_to_undo() {
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let mut ctx = test_ctx();
    let (dir, mut ex) = bin_under_new_files(home.path(), &[("D/", "old r")], &mut ctx);
    let bin_d = ex.items[0].path.clone();
    for i in 0..=reprisefs::trash::MERGE_UNDO_MAX {
        std::fs::write(bin_d.join(format!("f{i}")), "f").expect("write");
    }
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::Delete));

    ex.run(Command::Restore, &mut ctx);
    for (name, key) in [("D", 'y'), ("r.txt", 's')] {
        assert_eq!(asked(&ex).map(|(_, n)| n).as_deref(), Some(name));
        ex.dialog_event(key_event_alt(key), &mut ctx);
    }
    ex.finish_puts(&mut ctx);

    assert!(dir.join("D/f0").exists() && bin_d.join("r.txt").exists());
    assert_eq!(ex.undo, None);
}

#[test]
fn a_restore_over_files_no_bin_takes_says_they_are_deleted_for_good_and_goes_on() {
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let data_home = DataHome::set(home.path());
    let mut ctx = test_ctx();
    let files = [("D/", "old r"), ("a.txt", "old a")];
    let (dir, mut ex) = bin_under_new_files(home.path(), &files, &mut ctx);
    data_home.recycle_bin("remove_immediately = true\n");

    ex.run(Command::Restore, &mut ctx);
    ex.dialog_event(key_event_alt('y'), &mut ctx);
    assert_eq!(asked(&ex).map(|(_, n)| n).as_deref(), Some("r.txt"));
    let told = |ex: &Explorer| matches!(ex.dialog(), Some(Dialog::Replace(r)) if r.fields.for_good);
    assert!(told(&ex), "the file inside the folder");
    ex.dialog_event(key_event_alt('y'), &mut ctx);
    assert_eq!(asked(&ex).map(|(_, n)| n).as_deref(), Some("a.txt"));
    assert!(told(&ex));
    ex.dialog_event(key_event_alt('y'), &mut ctx);
    ex.finish_puts(&mut ctx);

    assert!(ex.dialog().is_none(), "nothing failed");
    assert_eq!(read(&dir.join("D/r.txt")), "old r");
    assert_eq!(read(&dir.join("a.txt")), "old a");
    assert!(bin_bodies(home.path()).is_empty());
    assert_eq!((ex.undo, ex.redo), (None, None));
}

/// What holds the name changed between the prompt and its Yes: it stays, and the item comes back
/// numbered beside it.
#[test]
fn a_yes_on_a_restore_whose_clash_changed_since_replaces_nothing() {
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let mut ctx = test_ctx();
    let (dir, mut ex) = bin_under_new_files(home.path(), &[("a.txt", "old a")], &mut ctx);

    ex.run(Command::Restore, &mut ctx);
    assert!(asked(&ex).is_some());
    std::fs::write(dir.join("a.txt"), "saved again since").expect("write");
    ex.dialog_event(key_event_alt('y'), &mut ctx);
    ex.finish_puts(&mut ctx);

    assert_eq!(read(&dir.join("a.txt")), "saved again since");
    assert_eq!(read(&dir.join("a (2).txt")), "old a");
    assert!(
        bin_bodies(home.path()).is_empty(),
        "nothing went to the bin"
    );
    assert_eq!(
        ex.undo,
        Some(reprisefs::undo::Label::Restore),
        "the numbered item can be sent back"
    );
}

#[test]
fn undoing_a_restore_over_an_edited_file_says_it_changed_since_it_was_restored() {
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let mut ctx = test_ctx();
    let (dir, mut ex) = bin_under_new_files(home.path(), &[("a.txt", "old a")], &mut ctx);
    ex.run(Command::Restore, &mut ctx);
    assert!(asked(&ex).is_some());
    ex.dialog_event(key_event_alt('y'), &mut ctx);
    ex.finish_puts(&mut ctx);
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::Restore));
    std::fs::write(dir.join("a.txt"), "old a, edited since").expect("write");

    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);

    match ex.dialog().expect("the refusal is reported") {
        Dialog::Message { text, .. } => assert!(
            text.contains("'a.txt' has changed since it was restored"),
            "{text}"
        ),
        _ => panic!("a message box"),
    }
    assert_eq!(read(&dir.join("a.txt")), "old a, edited since");
}

/// Two items of one name from two folders, both restored over new files: Undo puts both replaced
/// files back, though the second went to the bin under the name the first freed.
#[test]
fn undoing_a_restore_of_two_same_named_items_brings_back_both_replaced_files() {
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let mut ctx = test_ctx();
    let dirs = [home.path().join("a"), home.path().join("b")];
    let mut ex = crate::tests::test_explorer(Place::Folder(home.path().to_path_buf()), &mut ctx);
    for dir in &dirs {
        std::fs::create_dir(dir).expect("mkdir");
        let notes = dir.join("notes.txt");
        std::fs::write(&notes, "old").expect("write");
        ex.delete_now(std::slice::from_ref(&notes), &[], &mut ctx);
        ex.finish_puts(&mut ctx);
        std::fs::write(&notes, "new").expect("write");
    }
    ex.run(Command::GoTo(Place::RecycleBin), &mut ctx);

    ex.run(Command::Restore, &mut ctx);
    for _ in &dirs {
        assert!(asked(&ex).is_some());
        ex.dialog_event(key_event_alt('y'), &mut ctx);
    }
    ex.finish_puts(&mut ctx);
    for dir in &dirs {
        assert_eq!(read(&dir.join("notes.txt")), "old");
    }

    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);
    for dir in &dirs {
        assert_eq!(read(&dir.join("notes.txt")), "new", "{}", dir.display());
    }
    assert_eq!(bin_bodies(home.path()), ["old", "old"]);
}

#[test]
fn ok_on_a_trashed_items_sheet_keeps_its_mode() {
    use reprisekit::controls::propsheet;
    use std::os::unix::fs::PermissionsExt;
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let dir = home.path().join("folder");
    let live = home.path().join("live");
    std::fs::create_dir(&dir).expect("mkdir");
    std::fs::create_dir(&live).expect("mkdir");
    let mode = |p: &Path| std::fs::metadata(p).expect("stat").permissions().mode() & 0o777;
    let chmod = |p: &Path, m| std::fs::set_permissions(p, std::fs::Permissions::from_mode(m));
    chmod(&live, 0o755).expect("chmod");
    let script = dir.join("run.sh");
    std::fs::write(&script, "#!/bin/sh\n").expect("write");
    chmod(&script, 0o755).expect("chmod");
    let link = dir.join("to-live");
    std::os::unix::fs::symlink(&live, &link).expect("symlink");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.clone()), &mut ctx);
    ex.delete_now(&[script, link], &[], &mut ctx);
    ex.finish_puts(&mut ctx);
    ex.run(Command::GoTo(Place::RecycleBin), &mut ctx);
    assert_eq!(ex.items.len(), 2);
    for name in ["run.sh", "to-live"] {
        let i = ex.items.iter().position(|it| it.name == name).expect(name);
        ex.sv.selection.set_only(Some(i));
        ex.run(Command::Properties, &mut ctx);
        ex.finish_puts(&mut ctx);
        let p = ex.props.as_ref().expect("the item's sheet");
        assert!(p.restore.is_some(), "{name}: the bin's sheet");
        assert_eq!(
            p.executable(),
            None,
            "{name}: the sheet has no Executable box"
        );
        assert!(
            !p.dirty(),
            "{name}: a sheet just opened has nothing to apply"
        );
        ex.props_outcome(propsheet::Event::Ok, &mut ctx);
        ex.finish_puts(&mut ctx);
        assert!(ex.props.is_none(), "{name}: OK closed the sheet");
        assert!(ex.dialog().is_none(), "{name}: OK raised no box");
    }
    let trashed = ex
        .items
        .iter()
        .find(|it| it.name == "run.sh")
        .expect("run.sh");
    assert_eq!(mode(&trashed.path), 0o755, "the trashed program's mode");
    assert_eq!(mode(&live), 0o755, "the linked folder's mode");
}

#[test]
fn a_bin_with_only_hidden_items_says_how_many() {
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let env = home.path().join(".env");
    std::fs::write(&env, "").expect("write");
    let mut ctx = test_ctx();
    let place = Place::Folder(home.path().to_path_buf());
    let mut ex = crate::tests::test_explorer(place, &mut ctx);
    ex.delete_now(&[env], &[], &mut ctx);
    ex.finish_puts(&mut ctx);
    ex.run(Command::GoTo(Place::RecycleBin), &mut ctx);
    let note = ex.sv.note.as_ref().map(|n| n.text.as_str());
    assert_eq!(note, Some("This folder holds only 1 hidden item."));
}
