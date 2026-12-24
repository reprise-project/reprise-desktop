use super::*;

#[test]
fn a_paste_moves_a_cut_copies_a_copy_and_ignores_a_cut_into_its_own_folder() {
    let dir = Path::new("/home/u/Documents");
    let here = dir.join("x.txt");
    let away = Path::new("/home/u/Desktop/x.txt");
    assert_eq!(plan_paste(true, false, away, dir), Some(DropOp::Move));
    assert_eq!(plan_paste(false, false, away, dir), Some(DropOp::Copy));
    assert_eq!(plan_paste(false, false, &here, dir), Some(DropOp::Copy));
    assert_eq!(plan_paste(true, false, &here, dir), None);
    assert_eq!(plan_paste(true, true, &here, dir), Some(DropOp::Shortcut));
}

#[test]
fn paste_greys_with_no_files_on_the_clipboard_but_ctrl_v_still_asks() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);

    repriseapp::fake_clipboard_files(true);
    assert!(
        ex.menu_state().can_paste,
        "files on the clipboard: Paste is live"
    );
    repriseapp::fake_clipboard_files(false);
    assert!(
        !ex.menu_state().can_paste,
        "no files on the clipboard: Paste greys"
    );

    let ctrl_v = repriseapp::KeyInput {
        sym: 'v' as u32,
        utf8: None,
        mods: repriseapp::Mods {
            ctrl: true,
            shift: false,
            alt: false,
        },
        edit: None,
    };
    assert!(
        ex.key_inner(ctrl_v, &mut ctx).paste_files,
        "Ctrl+V asks the clipboard anyway"
    );
}

/// Pastes `paths` as a cut (or a copy) and runs it to its end, a failure box answered Cancel:
/// whether the paste asked to trim the clipboard when it started, and the moved files its end
/// takes off the clipboard.
fn paste_to_its_end(
    ex: &mut Explorer,
    paths: Vec<PathBuf>,
    cut: bool,
    answer: impl FnOnce(&mut Explorer, &mut repriseapp::Ctx),
    ctx: &mut repriseapp::Ctx,
) -> (bool, Option<Vec<PathBuf>>) {
    ex.run(Command::Paste, ctx);
    let started = ex.pasted(FileClip { cut, paths }, ctx).cut_moved;
    answer(ex, ctx);
    let mut ended = ex.finish_puts(ctx);
    if ex.holds_a_job() {
        let cancel = reprisekit::controls::dlgtemplate::BUTTON_IDS[3];
        ended =
            ended.and(ex.dialog_outcome(reprisekit::controls::form::Event::Pressed(cancel), ctx));
        ended = ended.and(ex.finish_puts(ctx));
    }
    let ended = ended.cut_moved.into_iter().next();
    (!started.is_empty(), ended.map(|m| m.moved))
}

/// Pastes `paths` as the cut read `read` into the folder shown.
fn paste_cut(ex: &mut Explorer, paths: Vec<PathBuf>, read: u64, ctx: &mut repriseapp::Ctx) {
    ex.run(Command::Paste, ctx);
    let clip = FileClip { cut: true, paths };
    let started = ex.pasted_read(clip, Some(repriseapp::CutId(read)), ctx);
    assert_eq!(
        started.cut_moved,
        [],
        "a paste clears nothing when it starts"
    );
}

/// The cut reads each put's end trims, in order, till every put ran.
fn cut_clears(ex: &mut Explorer, ctx: &mut repriseapp::Ctx) -> Vec<u64> {
    let mut cleared = Vec::new();
    while ex.put.is_some() || !ex.put_queue.is_empty() {
        std::thread::sleep(std::time::Duration::from_millis(2));
        let reply = ex.poll_put(ctx).unwrap_or_default();
        cleared.extend(reply.cut_moved.iter().map(|m| m.read.0));
    }
    ex.finish_puts(ctx);
    cleared
}

#[test]
fn a_cut_moving_clears_its_own_read_and_not_a_cut_read_since_that_moved_nothing() {
    let t = tempfile::tempdir().expect("a temp dir");
    let (src, dest) = (t.path().join("src"), t.path().join("dest"));
    for d in [&src, &dest] {
        std::fs::create_dir(d).expect("mkdir");
    }
    std::fs::write(src.join("a.txt"), "a").expect("write");
    std::fs::write(dest.join("b.txt"), "b").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dest.clone()), &mut ctx);
    paste_cut(&mut ex, vec![src.join("a.txt")], 1, &mut ctx);
    assert!(ex.put.is_some(), "a's move runs");
    paste_cut(&mut ex, vec![dest.join("b.txt")], 2, &mut ctx);
    assert_eq!(
        cut_clears(&mut ex, &mut ctx),
        [1],
        "a's end clears a's read alone"
    );
}

#[test]
fn a_cut_queued_behind_another_is_cleared_at_its_own_end() {
    let t = tempfile::tempdir().expect("a temp dir");
    let [one, two, dest] = ["one", "two", "dest"].map(|n| t.path().join(n));
    for d in [&one, &two, &dest] {
        std::fs::create_dir(d).expect("mkdir");
    }
    std::fs::write(one.join("a.txt"), "a").expect("write");
    std::fs::write(two.join("b.txt"), "b").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dest.clone()), &mut ctx);
    paste_cut(&mut ex, vec![one.join("a.txt")], 1, &mut ctx);
    paste_cut(&mut ex, vec![two.join("b.txt")], 2, &mut ctx);
    assert_eq!(ex.put_queue.len(), 1, "b waits behind a");
    assert_eq!(
        cut_clears(&mut ex, &mut ctx),
        [1, 2],
        "each end clears its own read"
    );
    assert!(dest.join("a.txt").exists() && dest.join("b.txt").exists());
}

#[test]
fn a_cut_is_used_up_when_its_move_lands_and_a_copy_or_a_cut_left_in_place_is_not() {
    let t = tempfile::tempdir().expect("a temp dir");
    let [src, copies, dest] = ["src", "copies", "dest"].map(|n| t.path().join(n));
    for d in [&src, &copies, &dest] {
        std::fs::create_dir(d).expect("mkdir");
    }
    std::fs::write(src.join("a.txt"), "1").expect("write");
    let mut ctx = test_ctx();
    let mut paste = |into: &Path, cut: bool| {
        let mut ex = crate::tests::test_explorer(Place::Folder(into.to_path_buf()), &mut ctx);
        let paths = vec![src.join("a.txt")];
        paste_to_its_end(&mut ex, paths, cut, |_, _| {}, &mut ctx)
    };
    assert_eq!(paste(&copies, false), (false, None), "a copy stays");
    assert_eq!(
        paste(&src, true),
        (false, None),
        "a cut pasted into its own folder stays"
    );
    assert_eq!(
        paste(&dest, true),
        (false, Some(vec![src.join("a.txt")])),
        "a cut is used up when its move has landed, not when the paste starts"
    );
    assert!(dest.join("a.txt").exists() && !src.join("a.txt").exists());
}

#[test]
fn moving_out_the_only_subfolder_of_an_unopened_folder_takes_its_plus_away() {
    // A tempdir's default name is dotted, which the Folders tree hides.
    let t = tempfile::Builder::new()
        .prefix("tree")
        .tempdir()
        .expect("a temp dir");
    let [src, dest] = ["src", "dest"].map(|n| t.path().join(n));
    std::fs::create_dir_all(src.join("merge")).expect("mkdir");
    std::fs::create_dir(&dest).expect("mkdir");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dest.clone()), &mut ctx);
    ex.build_tree(&mut ctx);
    ex.show(Place::Folder(dest.clone()), &mut ctx);
    let plus = |ex: &Explorer| {
        let path = ex.tree_path_of(&Place::Folder(src.clone()))?;
        ex.tree
            .node(&path)
            .map(|n| (n.has_children, n.children.len()))
    };
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| plus(ex).is_some());
    assert_eq!(
        plus(&ex),
        Some((true, 0)),
        "src shows a + and is not opened"
    );

    paste_to_its_end(&mut ex, vec![src.join("merge")], true, |_, _| {}, &mut ctx);
    assert!(dest.join("merge").is_dir(), "merge moved");
    crate::tests::wake_until_seen(
        &mut ex,
        &mut ctx,
        |ex| plus(ex) == Some((false, 0)),
        |ex| format!("src's plus and children {:?}", plus(ex)),
    );
}

/// A cut of a.txt and b.txt pasted where a.txt is taken: Cancel at the replace box keeps the cut,
/// and Skip moves b.txt alone, which alone leaves the clipboard.
#[test]
fn a_cut_cancelled_at_the_replace_box_stays_and_a_skip_takes_only_the_moved_item_off() {
    let mut ctx = test_ctx();
    let mut paste = |answer: char| {
        let t = tempfile::tempdir().expect("a temp dir");
        let (src, dest) = (t.path().join("src"), t.path().join("dest"));
        for d in [&src, &dest] {
            std::fs::create_dir(d).expect("mkdir");
            std::fs::write(d.join("a.txt"), d.to_string_lossy().as_bytes()).expect("write");
        }
        std::fs::write(src.join("b.txt"), "b").expect("write");
        let mut ex = crate::tests::test_explorer(Place::Folder(dest.clone()), &mut ctx);
        let paths = vec![src.join("a.txt"), src.join("b.txt")];
        let key = |ex: &mut Explorer, ctx: &mut repriseapp::Ctx| {
            assert!(
                matches!(ex.dialog(), Some(Dialog::Replace(_))),
                "a.txt is asked about"
            );
            match answer {
                '\x1b' => ex.dialog_event(key_event_escape(), ctx),
                c => ex.dialog_event(key_event_alt(c), ctx),
            };
        };
        let (started, moved) = paste_to_its_end(&mut ex, paths, true, key, &mut ctx);
        let names = |m: Vec<PathBuf>| {
            m.iter()
                .map(|p| p.strip_prefix(&src).unwrap().into())
                .collect()
        };
        let moved: Option<Vec<PathBuf>> = moved.map(names);
        ((started, moved), src.join("b.txt").exists())
    };
    assert_eq!(
        paste('\x1b'),
        ((false, None), true),
        "Cancel keeps the cut and b.txt"
    );
    assert_eq!(
        paste('s'),
        ((false, Some(vec![PathBuf::from("b.txt")])), false),
        "Skip moves b.txt alone, and only b.txt leaves the cut"
    );
}

#[test]
fn a_cut_whose_every_item_fails_or_is_refused_stays_on_the_clipboard() {
    let t = tempfile::tempdir().expect("a temp dir");
    let (from, to) = (t.path().join("from"), t.path().join("to"));
    std::fs::create_dir_all(from.join("inner")).expect("mkdir");
    std::fs::create_dir(&to).expect("mkdir");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(to.clone()), &mut ctx);
    let gone = vec![from.join("gone.txt")];
    assert_eq!(
        paste_to_its_end(&mut ex, gone, true, |_, _| {}, &mut ctx),
        (false, None),
        "a move that fails keeps the cut"
    );
    let mut ex = crate::tests::test_explorer(Place::Folder(from.join("inner")), &mut ctx);
    let refused = paste_to_its_end(&mut ex, vec![from.clone()], true, |_, _| {}, &mut ctx);
    assert!(
        matches!(ex.dialog(), Some(Dialog::Message { .. })),
        "a folder pasted into its own tree is refused with a box"
    );
    assert_eq!(refused, (false, None), "and keeps the cut");
}

#[test]
fn a_paste_into_the_same_folder_lands_as_a_copy() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("a.txt"), "1").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);

    let reply = ex.run(Command::Paste, &mut ctx);
    assert!(reply.paste_files, "the clipboard was asked for");
    ex.pasted(
        FileClip {
            cut: false,
            paths: vec![dir.path().join("a.txt")],
        },
        &mut ctx,
    );
    assert!(
        ex.put.is_some(),
        "the copy runs on a job, not in the handler"
    );
    ex.finish_puts(&mut ctx);

    assert!(dir.path().join("Copy of a.txt").exists());
    assert!(ex.items.iter().any(|it| it.name == "Copy of a.txt"));
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::Copy));
}

#[test]
fn a_paste_selects_what_it_landed_in_place_of_the_source() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("a.txt"), "1").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.sv.selection.set_only(Some(0));

    ex.run(Command::Paste, &mut ctx);
    let clip = FileClip {
        cut: false,
        paths: vec![dir.path().join("a.txt")],
    };
    ex.pasted(clip, &mut ctx);
    ex.finish_puts(&mut ctx);

    assert_eq!(
        ex.selected_paths(),
        [dir.path().join("Copy of a.txt")],
        "the copy is selected, the source is not"
    );
}

#[test]
fn a_put_selects_no_landing_another_client_overtook() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("a.txt"), "1").expect("write");
    std::fs::write(dir.path().join("theirs.txt"), "theirs").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.run(Command::Paste, &mut ctx);
    let clip = FileClip {
        cut: false,
        paths: vec![dir.path().join("a.txt")],
    };
    ex.pasted(clip, &mut ctx);
    let put = ex.put.as_mut().expect("the paste runs on a job");
    put.note_landed(dir.path().join("theirs.txt"), true);
    ex.finish_puts(&mut ctx);

    assert_eq!(
        ex.selected_paths(),
        [dir.path().join("Copy of a.txt")],
        "the copy is selected, the overtaken landing's name is not"
    );
}

/// Cut puts the selection on the clipboard as a cut and fades its entries; Copy does neither.
#[test]
fn cut_marks_its_entries_and_copy_does_not() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("a.txt"), "1").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.sv.selection.set_only(Some(0));

    let reply = ex.run(Command::Cut, &mut ctx);
    assert_eq!(
        reply.copy_files,
        Some(FileClip {
            cut: true,
            paths: vec![dir.path().join("a.txt")],
        })
    );
    assert!(ex.sv.entries[0].cut);

    let reply = ex.run(Command::Copy, &mut ctx);
    assert_eq!(reply.copy_files.map(|c| c.cut), Some(false));
    assert!(!ex.sv.entries[0].cut);
}

/// The clipboard answers after Paste asked, so the window may have walked off in between. The Recycle
/// Bin has a real path, so "has a path" is not enough: the paste drops rather than writing files into the trash.
#[test]
fn a_paste_that_arrives_after_navigating_away_is_dropped() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("a.txt"), "1").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);

    ex.run(Command::Paste, &mut ctx);
    ex.run(Command::GoTo(Place::RecycleBin), &mut ctx);
    let reply = ex.pasted(
        FileClip {
            cut: false,
            paths: vec![dir.path().join("a.txt")],
        },
        &mut ctx,
    );
    assert_eq!(reply, Reply::none());
    assert!(ex.put.is_none(), "nothing was started");
    assert!(!dir.path().join("Copy of a.txt").exists());
    assert!(!ex.run(Command::Paste, &mut ctx).paste_files);
}

#[test]
fn pasting_a_folder_into_itself_is_refused_before_any_job_with_an_ok_box() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let reports = dir.path().join("Reports");
    std::fs::create_dir(&reports).expect("mkdir");
    std::fs::write(reports.join("x.txt"), "1").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(reports.clone()), &mut ctx);

    ex.run(Command::Paste, &mut ctx);
    ex.pasted(
        FileClip {
            cut: false,
            paths: vec![reports.clone()],
        },
        &mut ctx,
    );
    ex.finish_puts(&mut ctx);

    assert!(ex.put.is_none(), "no job started");
    let Some(Dialog::Message { title, text, .. }) = ex.dialog() else {
        panic!("a message box with OK alone");
    };
    assert_eq!(title, "Error Copying File or Folder");
    assert_eq!(
        text,
        "Cannot copy 'Reports': The destination folder is a subfolder of the source folder."
    );
    assert_eq!(
        std::fs::read_dir(&reports).expect("read").count(),
        1,
        "nothing was created"
    );
}

/// A cut of two files pasted where the second is gone: the first moves, the second fails with the
/// Skip / Retry / Cancel box, and the one undo holds only the move that happened.
#[test]
fn a_paste_whose_second_file_fails_keeps_the_first_and_names_the_second() {
    let home = tempfile::tempdir().expect("a temp dir");
    let from = home.path().join("from");
    let dir = home.path().join("to");
    std::fs::create_dir_all(&from).expect("mkdir");
    std::fs::create_dir_all(&dir).expect("mkdir");
    std::fs::write(from.join("a.txt"), "a").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.clone()), &mut ctx);

    ex.run(Command::Paste, &mut ctx);
    ex.pasted(
        FileClip {
            cut: true,
            paths: vec![from.join("a.txt"), from.join("gone.txt")],
        },
        &mut ctx,
    );
    ex.finish_puts(&mut ctx);

    assert!(dir.join("a.txt").is_file() && !from.join("a.txt").exists());
    let (title, text) = ex
        .answer_failed(reprisefs::progress::Decision::Abort, &mut ctx)
        .expect("the failure raises the failure box");
    assert_eq!(title, "Error Moving File or Folder");
    assert!(text.starts_with("Cannot move 'gone.txt': "), "{text}");
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::Move));
    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(from.join("a.txt").is_file(), "the one move is undone");
    assert_eq!(ex.undo, None, "and that was the whole batch");
}

/// A paste whose first file is gone holds on the failure box: Skip goes on and the second lands.
#[test]
fn skipping_a_failed_file_pastes_the_rest() {
    let home = tempfile::tempdir().expect("a temp dir");
    let (from, dir) = (home.path().join("from"), home.path().join("to"));
    std::fs::create_dir_all(&from).expect("mkdir");
    std::fs::create_dir_all(&dir).expect("mkdir");
    std::fs::write(from.join("b.txt"), "b").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.clone()), &mut ctx);

    ex.run(Command::Paste, &mut ctx);
    ex.pasted(
        FileClip {
            cut: false,
            paths: vec![from.join("gone.txt"), from.join("b.txt")],
        },
        &mut ctx,
    );
    ex.finish_puts(&mut ctx);

    assert!(!dir.join("b.txt").exists(), "the job holds on the failure");
    let (_, text) = ex
        .answer_failed(reprisefs::progress::Decision::Skip, &mut ctx)
        .expect("the failure box is up");
    assert!(text.starts_with("Cannot copy 'gone.txt': "), "{text}");
    assert!(dir.join("b.txt").is_file(), "Skip goes on to the next file");
    assert!(ex.dialog().is_none(), "and no error box follows");
}

/// Skip All goes on past every later failure of its paste, an unreadable file inside a folder too,
/// and one box at the end names them; the next paste asks again.
#[test]
fn skip_all_asks_no_more_in_its_paste_and_names_what_it_passed_over() {
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().expect("a temp dir");
    let (from, dir) = (home.path().join("from"), home.path().join("to"));
    std::fs::create_dir_all(from.join("Docs")).expect("mkdir");
    std::fs::create_dir_all(&dir).expect("mkdir");
    for name in ["Docs/a.txt", "Docs/locked.txt", "last.txt"] {
        std::fs::write(from.join(name), "x").expect("write");
    }
    let shut = std::fs::Permissions::from_mode(0o000);
    std::fs::set_permissions(from.join("Docs/locked.txt"), shut).expect("chmod");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.clone()), &mut ctx);
    let paste = |ex: &mut Explorer, ctx: &mut repriseapp::Ctx, names: &[&str]| {
        ex.run(Command::Paste, ctx);
        let paths = names.iter().map(|n| from.join(n)).collect();
        ex.pasted(FileClip { cut: false, paths }, ctx);
        ex.finish_puts(ctx);
    };

    paste(
        &mut ex,
        &mut ctx,
        &["gone1", "gone2", "Docs", "gone3", "last.txt"],
    );
    assert!(ex.holds_a_job(), "the first failure asks");
    ex.event(ex.dialog_win(), key_event_alt('a'), &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(dir.join("last.txt").is_file() && dir.join("Docs/a.txt").is_file());
    assert!(!dir.join("Docs/locked.txt").exists());
    let Some(Dialog::Message { title, text, .. }) = ex.dialog() else {
        panic!("one box names what was passed over");
    };
    assert_eq!(title, "Error Copying File or Folder");
    for line in [
        "Cannot copy 3 items: The file or folder no longer exists",
        "gone1",
        "gone2",
        "gone3",
        "Docs/locked.txt: Access is denied",
    ] {
        assert!(text.lines().any(|l| l == line), "{line}: {text}");
    }
    ex.event(ex.dialog_win(), key_event_escape(), &mut ctx);
    assert!(ex.dialog().is_none(), "Escape closes it");

    paste(&mut ex, &mut ctx, &["gone4", "gone5"]);
    assert!(ex.holds_a_job(), "another paste asks again");
}

#[test]
fn skip_all_asks_again_once_the_folder_pasted_into_takes_no_files() {
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().expect("a temp dir");
    let (from, dir) = (home.path().join("from"), home.path().join("to"));
    let _writable = super::Mode0700(dir.clone());
    for d in [&from, &dir] {
        std::fs::create_dir(d).expect("mkdir");
    }
    for n in 0..12 {
        std::fs::write(from.join(format!("f{n:02}")), "x").expect("write");
    }
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.clone()), &mut ctx);
    ex.run(Command::Paste, &mut ctx);
    let paths = (std::iter::once(from.join("gone")))
        .chain((0..12).map(|n| from.join(format!("f{n:02}"))))
        .collect();
    ex.pasted(FileClip { cut: false, paths }, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.holds_a_job(), "the missing file asks");
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).expect("chmod");
    ex.event(ex.dialog_win(), key_event_alt('a'), &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(
        ex.holds_a_job(),
        "the read-only folder asks despite Skip All"
    );
    ex.event(ex.dialog_win(), key_event_alt('a'), &mut ctx);
    ex.finish_puts(&mut ctx);
    let Some(Dialog::Message { text, .. }) = ex.dialog() else {
        panic!("one box names what was passed over");
    };
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines[..2],
        ["Cannot copy 12 items: Access is denied", "f00"]
    );
    let gone = "Cannot copy 'gone': The file or folder no longer exists.";
    assert_eq!((lines.len(), lines[14]), (15, gone), "{text}");
}

/// Skip All at a file inside a folder names it with the reason of those after it; one skipped by a
/// plain Skip before it says so.
#[test]
fn skip_all_at_a_file_in_a_folder_names_it_with_its_reason() {
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().expect("a temp dir");
    let (from, dir) = (home.path().join("from"), home.path().join("to"));
    std::fs::create_dir_all(from.join("Turn/sub")).expect("mkdir");
    std::fs::create_dir_all(&dir).expect("mkdir");
    for name in ["a", "b", "ok", "sub/c"] {
        let path = from.join("Turn").join(name);
        std::fs::write(&path, "x").expect("write");
        let mode = if name == "ok" { 0o600 } else { 0o000 };
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).expect("chmod");
    }
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.clone()), &mut ctx);
    ex.run(Command::Paste, &mut ctx);
    let paths = vec![from.join("Turn")];
    ex.pasted(FileClip { cut: false, paths }, &mut ctx);
    ex.finish_puts(&mut ctx);
    for key in ['s', 'a'] {
        assert!(ex.holds_a_job(), "a file that cannot be read asks");
        ex.event(ex.dialog_win(), key_event_alt(key), &mut ctx);
        ex.finish_puts(&mut ctx);
    }
    let Some(Dialog::Message { text, .. }) = ex.dialog() else {
        panic!("one box names what was passed over");
    };
    assert_eq!(
        *text,
        "These items of Turn were not copied:\n\n2 items: Access is denied\nTurn/b\nTurn/sub/c\n\n\
         Turn/a (skipped)"
    );
    assert!(dir.join("Turn/ok").is_file());
}

/// The failure box's close box is its Cancel: the held paste ends at the failed file.
#[test]
fn closing_the_failure_box_ends_its_paste() {
    let home = tempfile::tempdir().expect("a temp dir");
    let (from, dir) = (home.path().join("from"), home.path().join("to"));
    std::fs::create_dir_all(&from).expect("mkdir");
    std::fs::create_dir_all(&dir).expect("mkdir");
    std::fs::write(from.join("b.txt"), "b").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.clone()), &mut ctx);

    ex.run(Command::Paste, &mut ctx);
    ex.pasted(
        FileClip {
            cut: false,
            paths: vec![from.join("gone.txt"), from.join("b.txt")],
        },
        &mut ctx,
    );
    ex.finish_puts(&mut ctx);
    assert!(ex.holds_a_job(), "the paste holds on the failure box");

    ex.dialog_event(repriseapp::Event::CloseRequest, &mut ctx);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| !ex.busy());
    assert!(ex.dialog().is_none(), "no box follows");
    assert!(!dir.join("b.txt").exists(), "the paste ended at gone.txt");
}

/// A paste cancelled from its progress window, by its X or its Cancel, while it holds on a failed
/// item ends, and its failure box goes with it, whether up or waiting behind another box.
#[test]
fn a_paste_cancelled_from_its_progress_window_takes_its_failure_box_with_it() {
    let cancels = [
        ("X", repriseapp::Event::CloseRequest),
        ("Cancel", key_event_escape()),
    ];
    for (how, cancel) in cancels {
        for waiting in [false, true] {
            let home = tempfile::tempdir().expect("a temp dir");
            let (from, dir) = (home.path().join("from"), home.path().join("to"));
            std::fs::create_dir_all(&from).expect("mkdir");
            std::fs::create_dir_all(&dir).expect("mkdir");
            std::fs::write(from.join("b.txt"), "b").expect("write");
            let mut ctx = test_ctx();
            let mut ex = crate::tests::test_explorer(Place::Folder(dir.clone()), &mut ctx);
            if waiting {
                ex.message_box("Explorer", "Up first", &mut ctx);
            }
            ex.run(Command::Paste, &mut ctx);
            ex.pasted(
                FileClip {
                    cut: false,
                    paths: vec![from.join("gone.txt"), from.join("b.txt")],
                },
                &mut ctx,
            );
            let holds = |ex: &Explorer| {
                (ex.dialogs.iter()).any(|d| matches!(d, Dialog::Confirm(c) if c.job.is_some()))
            };
            crate::tests::wake_until(&mut ex, &mut ctx, holds);
            let p = &mut ex.put.as_mut().expect("the paste").progress;
            let accent = reprisekit::theme::Color::rgb(0, 0, 128);
            let cp = reprisekit::controls::copyprogress::CopyProgress::new(
                p.kind, &p.from, &p.to, accent,
            );
            p.shown = Some(crate::copydlg::Shown { cp, focused: false });

            ex.event(crate::copydlg::COPY, cancel.clone(), &mut ctx);
            crate::tests::wake_until(&mut ex, &mut ctx, |ex| !ex.busy());
            let case = format!("{how}, waiting: {waiting}");
            assert!(!holds(&ex), "the failure box is gone ({case})");
            assert_eq!(
                ex.dialogs.len(),
                waiting as usize,
                "the other box stays ({case})"
            );
            assert!(
                !dir.join("b.txt").exists(),
                "the paste ended at gone.txt ({case})"
            );
        }
    }
}

/// A failed item's box raised while the Open With chooser is up waits for it, and comes up once
/// Escape closes the chooser.
#[test]
fn a_failure_behind_the_chooser_comes_up_when_it_closes() {
    let home = tempfile::tempdir().expect("a temp dir");
    let (from, dir) = (home.path().join("from"), home.path().join("to"));
    std::fs::create_dir_all(&from).expect("mkdir");
    std::fs::create_dir_all(&dir).expect("mkdir");
    std::fs::write(from.join("b.txt"), "b").expect("write");
    std::fs::write(dir.join("x.txt"), "x").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.clone()), &mut ctx);
    ex.choose_program_for(&dir.join("x.txt"), None, &mut ctx);

    ex.run(Command::Paste, &mut ctx);
    ex.pasted(
        FileClip {
            cut: false,
            paths: vec![from.join("gone.txt"), from.join("b.txt")],
        },
        &mut ctx,
    );
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.boxes_waiting() > 0);
    assert!(matches!(ex.dialog(), Some(Dialog::ChooseProgram(_))));

    ex.event(crate::DIALOG, key_event_escape(), &mut ctx);
    assert!(ex.holds_a_job(), "the failure box comes up");
    ex.answer_failed(reprisefs::progress::Decision::Skip, &mut ctx);
    assert!(dir.join("b.txt").is_file(), "Skip goes on with the paste");
}

/// A delete question raised while a failed item's box is up waits behind it, and asks once the
/// failure is answered.
#[test]
fn a_delete_question_waits_behind_a_failed_items_box() {
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let (from, dir) = (home.path().join("from"), home.path().join("to"));
    std::fs::create_dir_all(&from).expect("mkdir");
    std::fs::create_dir_all(&dir).expect("mkdir");
    std::fs::write(from.join("b.txt"), "b").expect("write");
    std::fs::write(dir.join("x.txt"), "x").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.clone()), &mut ctx);
    ex.run(Command::Paste, &mut ctx);
    ex.pasted(
        FileClip {
            cut: false,
            paths: vec![from.join("gone.txt"), from.join("b.txt")],
        },
        &mut ctx,
    );
    ex.finish_puts(&mut ctx);
    assert!(ex.holds_a_job(), "the paste holds on the failure box");

    let x = ex.items.iter().position(|it| it.name == "x.txt");
    ex.sv.selection.set_only(x);
    ex.run(Command::Delete { erase: false }, &mut ctx);
    assert!(ex.holds_a_job(), "the paste's question stays up");

    ex.event(crate::DIALOG, key_event_alt('s'), &mut ctx);
    match ex.dialog() {
        Some(Dialog::Confirm(c)) => assert_eq!(c.paths, vec![dir.join("x.txt")]),
        _ => panic!("the delete asks next"),
    }
}

#[test]
fn a_file_pasted_onto_a_folders_name_lands_numbered() {
    let home = tempfile::tempdir().expect("a temp dir");
    let (from, dir) = (home.path().join("from"), home.path().join("to"));
    std::fs::create_dir_all(&from).expect("mkdir");
    std::fs::create_dir_all(dir.join("b.txt")).expect("mkdir");
    std::fs::write(from.join("b.txt"), "b").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.clone()), &mut ctx);
    ex.run(Command::Paste, &mut ctx);
    ex.pasted(
        FileClip {
            cut: false,
            paths: vec![from.join("b.txt")],
        },
        &mut ctx,
    );
    assert!(ex.dialog().is_none(), "nothing to ask");
    ex.finish_puts(&mut ctx);
    assert!(dir.join("b.txt").is_dir());
    assert_eq!(
        std::fs::read_to_string(dir.join("b (2).txt")).expect("read"),
        "b"
    );
}

/// Two windows share one undo history: Undo in the window that copied first reverses the other
/// window's later rename, which its Edit menu names, then its own copy.
#[test]
fn undo_in_one_window_reverses_the_newest_operation_of_any_window_first() {
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let config = home.path().join("config/reprise/config.toml");
    std::fs::create_dir_all(config.parent().expect("a folder")).expect("mkdir");
    std::fs::write(&config, "").expect("write");
    let (from, dir) = (home.path().join("from"), home.path().join("to"));
    std::fs::create_dir_all(&from).expect("mkdir");
    std::fs::create_dir_all(&dir).expect("mkdir");
    std::fs::write(from.join("a.txt"), "a").expect("write");
    std::fs::write(dir.join("b.txt"), "b").expect("write");
    let history = home.path().join("reprise-undo");
    let mut ctx = test_ctx();
    let mut copier = crate::tests::test_explorer(Place::Folder(dir.clone()), &mut ctx);
    let mut renamer = crate::tests::test_explorer(Place::Folder(dir.clone()), &mut ctx);
    copier.undos = reprisefs::undo::SharedUndo::at(history.clone());
    renamer.undos = reprisefs::undo::SharedUndo::at(history);

    copier.run(Command::Paste, &mut ctx);
    copier.pasted(
        FileClip {
            cut: false,
            paths: vec![from.join("a.txt")],
        },
        &mut ctx,
    );
    copier.finish_puts(&mut ctx);
    renamer.sv.selection.set_only(Some(0));
    renamer.run(Command::Rename, &mut ctx);
    let (_, edit) = renamer.sv.edit.as_mut().expect("the rename box");
    *edit = reprisekit::textedit::TextEdit::new("c.txt", false);
    renamer.commit_rename(&mut ctx);
    renamer.finish_puts(&mut ctx);
    assert!(dir.join("a.txt").is_file() && dir.join("c.txt").is_file());

    copier.sync_undo();
    assert_eq!(copier.undo, Some(reprisefs::undo::Label::Rename));
    copier.run(Command::Undo, &mut ctx);
    copier.finish_puts(&mut ctx);
    assert!(dir.join("b.txt").is_file() && !dir.join("c.txt").exists());
    assert_eq!(copier.undo, Some(reprisefs::undo::Label::Copy));
    copier.run(Command::Undo, &mut ctx);
    copier.finish_puts(&mut ctx);
    assert!(
        matches!(copier.dialog(), Some(Dialog::Confirm(_))),
        "Undo of the copy asks before recycling it"
    );
    copier.dialog_outcome(reprisekit::controls::form::Event::Default, &mut ctx);
    copier.finish_puts(&mut ctx);
    assert!(!dir.join("a.txt").exists() && from.join("a.txt").is_file());
    renamer.sync_undo();
    assert_eq!(renamer.undo, None);
}

/// An open menu's Undo row takes the entry it named, not one another window pushed since.
#[test]
fn the_undo_row_takes_only_the_entry_it_named() {
    use reprisefs::undo::{Undoable, file_id};
    let home = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(home.path().to_path_buf()), &mut ctx);
    let [named, later] = ["named", "later"].map(|n| home.path().join(n));
    let push = |ex: &Explorer, p: &std::path::Path| {
        std::fs::create_dir(p).expect("mkdir");
        ex.undos.push(Undoable::New(p.to_path_buf(), file_id(p)));
    };
    push(&ex, &named);
    ex.sync_undo();
    let menu = crate::menus::background_menu(&ex.menu_state());
    ex.popup = Some(crate::window::Popup::new((0, 0), menu, &ctx, false));
    push(&ex, &later);
    ex.sync_undo();
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::New));

    ex.popup = None;
    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(
        named.exists() && later.exists(),
        "its entry is no longer on top"
    );
    ex.sync_undo();
    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(named.exists() && !later.exists());
}

/// While another window's undo runs, the Undo rows grey and Ctrl+Z says why it does nothing.
#[test]
fn undo_greys_and_ctrl_z_says_so_while_another_window_undoes() {
    use reprisefs::undo::{SharedUndo, Undoable};
    let home = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(home.path().to_path_buf()), &mut ctx);
    let history = home.path().join("reprise-undo");
    ex.undos = SharedUndo::at(history.clone());
    let other = SharedUndo::at(history);
    other.push(Undoable::Copied(home.path().join("x"), None));
    other.push(Undoable::Copied(home.path().join("y"), None));
    let (undo, running) = other.take().expect("the other window's undo");

    ex.sync_undo();
    assert_eq!(ex.undo, None, "greyed");
    ex.run(Command::Undo, &mut ctx);
    match ex.dialog() {
        Some(Dialog::Message { text, .. }) => assert_eq!(text, "Another undo is still running."),
        d => panic!("a box: {:?}", d.is_some()),
    }
    ex.take_up();
    other.put_back(undo, running, 1, None, Default::default());
    ex.sync_undo();
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::Copy));
}

/// While a clear the history lock kept out waits to land, the Undo rows grey and Ctrl+Z, with no
/// undo running, shows no box.
#[test]
fn undo_greys_and_ctrl_z_says_nothing_while_a_clear_waits_to_land() {
    use reprisefs::undo::{SharedUndo, Undoable};
    let home = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(home.path().to_path_buf()), &mut ctx);
    let history = home.path().join("reprise-undo");
    ex.undos = SharedUndo::at(history.clone());
    let other = SharedUndo::at(history);
    other.push(Undoable::Copied(home.path().join("x"), None));
    let lock = std::fs::File::create(home.path().join("reprise-undo.lock")).expect("lock file");
    lock.lock().expect("lock");
    other.clear();

    ex.sync_undo();
    assert_eq!(ex.undo, None, "greyed");
    ex.run(Command::Undo, &mut ctx);
    assert!(ex.dialog().is_none(), "no undo runs to say so");
    drop(lock);
    other.settle();
    ex.sync_undo();
    assert_eq!(ex.undo, None, "the clear landed");
}

/// Ctrl+Z right after a rename, before the window's edit of the history lands, undoes the rename
/// once it does.
#[test]
fn ctrl_z_before_the_windows_own_edit_lands_undoes_it_once_it_does() {
    let home = tempfile::tempdir().expect("a temp dir");
    let dir = home.path();
    std::fs::create_dir(dir.join("b")).expect("mkdir");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.to_path_buf()), &mut ctx);
    ex.sv.selection.set_only(Some(0));
    ex.run(Command::Rename, &mut ctx);
    let (_, edit) = ex.sv.edit.as_mut().expect("the rename box");
    *edit = reprisekit::textedit::TextEdit::new("c", false);
    ex.commit_rename(&mut ctx);
    assert!(dir.join("c").is_dir());
    assert_eq!(ex.undo_edits_pending, 1, "the rename's entry is on its way");

    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(dir.join("b").is_dir() && !dir.join("c").exists());
    assert!(ex.dialog().is_none());
}

/// Ctrl+Y while one of the window's edits of the history is on its way redoes once it lands.
#[test]
fn ctrl_y_before_the_windows_own_edit_lands_redoes_once_it_does() {
    let home = tempfile::tempdir().expect("a temp dir");
    let dir = home.path();
    std::fs::create_dir(dir.join("b")).expect("mkdir");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.to_path_buf()), &mut ctx);
    ex.sv.selection.set_only(Some(0));
    ex.run(Command::Rename, &mut ctx);
    let (_, edit) = ex.sv.edit.as_mut().expect("the rename box");
    *edit = reprisekit::textedit::TextEdit::new("c", false);
    ex.commit_rename(&mut ctx);
    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(dir.join("b").is_dir());
    let (go, wait) = std::sync::mpsc::channel::<()>();
    ex.record_undos(&ctx, move |_| {
        let _ = wait.recv();
    });
    ex.sync_undo();
    assert_eq!(ex.redo, None, "greyed while the edit is on its way");

    ex.run(Command::Redo, &mut ctx);
    go.send(()).expect("the edit waits");
    ex.finish_puts(&mut ctx);
    assert!(dir.join("c").is_dir() && !dir.join("b").exists());
    assert!(ex.dialog().is_none());
}

/// An edit of the undo history that panics still comes off the window's count, so Undo and a
/// close go on, and the edits queued behind it run.
#[test]
fn a_panicking_undo_history_edit_frees_the_window_and_the_edits_behind_it_run() {
    use reprisefs::undo::Undoable;
    let home = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(home.path().to_path_buf()), &mut ctx);
    let (go, wait) = std::sync::mpsc::channel::<()>();
    ex.record_undos(&ctx, move |_| {
        let _ = wait.recv();
        panic!("an edit that panics");
    });
    let behind = home.path().join("behind");
    ex.record_undos(&ctx, move |undos| undos.push(Undoable::New(behind, None)));
    go.send(()).expect("the first edit waits");

    let start = std::time::Instant::now();
    while ex.busy() {
        assert!(
            start.elapsed() < std::time::Duration::from_secs(10),
            "the window is left busy"
        );
        std::thread::sleep(std::time::Duration::from_millis(2));
        ex.poll_jobs(&mut ctx);
    }
    assert_eq!((ex.undo_edits_pending, ex.jobs_pending), (0, 0));
    assert_eq!(
        ex.undo,
        Some(reprisefs::undo::Label::New),
        "the edit behind the panic ran"
    );
}

/// Undo of a move whose source folder vanished names what stays and keeps the batch, so Undo again
/// once the folder is back finishes the job.
#[test]
fn undo_after_the_source_folder_vanished_keeps_the_batch_for_a_retry() {
    let home = tempfile::tempdir().expect("a temp dir");
    let from = home.path().join("from");
    let dir = home.path().join("to");
    std::fs::create_dir_all(&from).expect("mkdir");
    std::fs::create_dir_all(&dir).expect("mkdir");
    std::fs::write(from.join("a.txt"), "a").expect("write");
    std::fs::write(from.join("b.txt"), "b").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.clone()), &mut ctx);

    ex.run(Command::Paste, &mut ctx);
    ex.pasted(
        FileClip {
            cut: true,
            paths: vec![from.join("a.txt"), from.join("b.txt")],
        },
        &mut ctx,
    );
    ex.finish_puts(&mut ctx);
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::Move));

    std::fs::remove_dir_all(&from).expect("rmdir");
    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);
    match ex.dialog().expect("the failure is reported") {
        Dialog::Message { title, text, .. } => {
            assert_eq!(title, "Some Items Were Not Put Back");
            assert!(text.contains("to/a.txt: ") && text.contains("to/b.txt: "));
        }
        _ => panic!("a message box"),
    }
    assert_eq!(
        ex.undo,
        Some(reprisefs::undo::Label::Move),
        "the batch stays for a retry"
    );
    assert!(dir.join("a.txt").is_file() && dir.join("b.txt").is_file());

    ex.take_up();
    std::fs::create_dir_all(&from).expect("mkdir");
    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(from.join("a.txt").is_file() && from.join("b.txt").is_file());
    assert_eq!(ex.undo, None);
}

/// A move takes an item off its old folder's `.hidden` and Undo Move puts it back, so it is hidden
/// again where it came from. One the list never named stays off it.
#[test]
fn undo_of_a_move_lists_a_hidden_item_again() {
    let home = tempfile::tempdir().expect("a temp dir");
    let from = home.path().join("from");
    let dir = home.path().join("to");
    std::fs::create_dir_all(&from).expect("mkdir");
    std::fs::create_dir_all(&dir).expect("mkdir");
    std::fs::write(from.join("a.txt"), "a").expect("write");
    std::fs::write(from.join("b.txt"), "b").expect("write");
    std::fs::write(from.join(".hidden"), "a.txt\n").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.clone()), &mut ctx);

    ex.run(Command::Paste, &mut ctx);
    ex.pasted(
        FileClip {
            cut: true,
            paths: vec![from.join("a.txt"), from.join("b.txt")],
        },
        &mut ctx,
    );
    ex.finish_puts(&mut ctx);
    let list = || std::fs::read_to_string(from.join(".hidden")).unwrap_or_default();
    assert_eq!(list(), "", "the move let go of the line");

    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(from.join("a.txt").is_file() && from.join("b.txt").is_file());
    assert_eq!(list(), "a.txt\n");
}

#[test]
fn undo_of_a_move_runs_on_a_job_after_the_handler_returns() {
    let home = tempfile::tempdir().expect("a temp dir");
    let (from, dir) = (home.path().join("from"), home.path().join("to"));
    std::fs::create_dir_all(&from).expect("mkdir");
    std::fs::create_dir_all(&dir).expect("mkdir");
    std::fs::write(from.join("a.txt"), "a").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.clone()), &mut ctx);
    ex.run(Command::Paste, &mut ctx);
    ex.pasted(
        FileClip {
            cut: true,
            paths: vec![from.join("a.txt")],
        },
        &mut ctx,
    );
    ex.finish_puts(&mut ctx);

    ex.run(Command::Undo, &mut ctx);
    assert!(
        dir.join("a.txt").is_file(),
        "the handler moves nothing back"
    );
    assert!(ex.busy(), "the undo is work a close waits for");
    while ex.removing.is_none() {
        std::thread::sleep(std::time::Duration::from_millis(2));
        ex.poll_jobs(&mut ctx);
    }
    assert_eq!(ex.undo, None, "its entry left the stack");
    let progress = &ex.removing.as_ref().expect("the undo's job").progress;
    assert_eq!(
        (progress.kind, &*progress.from, &*progress.to),
        (reprisekit::controls::copyprogress::Kind::Move, "to", "from"),
        "its dialog moves from where the item is back to where it was"
    );
    ex.finish_puts(&mut ctx);
    assert!(from.join("a.txt").is_file() && !dir.join("a.txt").exists());
    assert_eq!(ex.undo, None);
}

#[test]
fn a_close_waits_for_a_put_back_the_history_lock_kept_out() {
    use reprisefs::undo::{SharedUndo, Undoable};
    let home = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(home.path().to_path_buf()), &mut ctx);
    ex.undos = SharedUndo::at(home.path().join("reprise-undo"));
    // Their folder is gone, so both moves stay to try again.
    let moves = ["a.txt", "b.txt"].map(|n| {
        let to = home.path().join(n);
        std::fs::write(&to, n).expect("write");
        Undoable::Move {
            from: home.path().join("gone").join(n),
            id: reprisefs::undo::file_id(&to),
            to,
            listed: false,
            left: None,
            link: None,
        }
    });
    ex.undos.push_all(moves.into());

    ex.sync_undo();
    ex.run(Command::Undo, &mut ctx);
    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while ex.removing.is_none() {
        assert!(std::time::Instant::now() < end, "the undo's job started");
        std::thread::sleep(std::time::Duration::from_millis(2));
        ex.poll_jobs(&mut ctx);
    }
    let lock = std::fs::File::create(home.path().join("reprise-undo.lock")).expect("lock file");
    lock.lock().expect("lock");
    let held = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(3));
        drop(lock);
    });
    ex.finish_puts(&mut ctx);
    held.join().expect("the lock's thread");

    assert!(!ex.undos.retrying(), "the work ended with the retry");
    assert_eq!(
        ex.undo,
        Some(reprisefs::undo::Label::Move),
        "the batch's rest is back"
    );
}

#[test]
fn cancel_drops_the_pastes_waiting_behind_the_running_one() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("a.txt"), "1").expect("write");
    std::fs::write(dir.path().join("b.txt"), "2").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    for name in ["a.txt", "b.txt"] {
        ex.run(Command::Paste, &mut ctx);
        ex.pasted(
            FileClip {
                cut: false,
                paths: vec![dir.path().join(name)],
            },
            &mut ctx,
        );
    }
    assert_eq!(ex.put_queue.len(), 1, "the second paste waits");

    ex.cancel_puts();
    assert!(ex.put_queue.is_empty());
    ex.finish_puts(&mut ctx);

    assert!(
        !dir.path().join("Copy of b.txt").exists(),
        "the waiting paste never runs"
    );
}

/// Paste on a folder entry copies the clipboard's files into that folder, even after the window
/// has moved on, and a cut moves them.
#[test]
fn paste_on_a_folder_lands_the_clipboards_files_inside_it() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let sub = dir.path().join("Sub");
    std::fs::create_dir(&sub).expect("mkdir");
    std::fs::write(dir.path().join("a.txt"), "a").expect("write");
    std::fs::write(dir.path().join("b.txt"), "b").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let folder = ex
        .items
        .iter()
        .position(|it| it.is_dir)
        .expect("Sub is listed");

    ex.entry_menu_at(folder, (0, 0), &mut ctx, false);
    let reply = ex.run(Command::PasteOnItem, &mut ctx);
    assert!(reply.paste_files, "the clipboard was asked for");
    ex.pasted(
        FileClip {
            cut: false,
            paths: vec![dir.path().join("a.txt")],
        },
        &mut ctx,
    );
    ex.finish_puts(&mut ctx);
    assert_eq!(
        std::fs::read_to_string(sub.join("a.txt")).expect("read"),
        "a"
    );
    assert!(
        dir.path().join("a.txt").exists(),
        "a copy leaves the source"
    );

    ex.entry_menu_at(folder, (0, 0), &mut ctx, false);
    ex.run(Command::PasteOnItem, &mut ctx);
    ex.go(Place::Computer, &mut ctx);
    ex.pasted(
        FileClip {
            cut: true,
            paths: vec![dir.path().join("b.txt")],
        },
        &mut ctx,
    );
    ex.finish_puts(&mut ctx);
    assert!(
        sub.join("b.txt").exists(),
        "the folder was named by the menu"
    );
    assert!(!dir.path().join("b.txt").exists(), "a cut moves");
}

/// Paste on a launcher opens each clipboard file in its program, in its app scope, and copies
/// nothing into the folder.
#[test]
fn paste_on_a_launcher_opens_the_clipboards_files_in_its_program() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let bin = tempfile::tempdir().expect("a temp dir");
    let editor = crate::tests::program_in(bin.path(), "editor");
    reprisefs::apps::write_launcher(
        &dir.path().join("editor.desktop"),
        &format!(
            "[Desktop Entry]\nType=Application\nName=Editor\nExec={} %f\n",
            editor.display()
        ),
    )
    .expect("write");
    std::fs::write(dir.path().join("a.txt"), "1").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let launcher = ex
        .items
        .iter()
        .position(|it| it.shortcut.is_some())
        .expect("the launcher is listed");

    ex.entry_menu_at(launcher, (0, 0), &mut ctx, false);
    let reply = ex.run(Command::PasteOnItem, &mut ctx);
    assert!(reply.paste_files, "the clipboard was asked for");
    let paths = vec![dir.path().join("a.txt"), PathBuf::from("/srv/b.txt")];
    let reply = ex.pasted(FileClip { cut: true, paths }, &mut ctx);
    let reply = reply.and(ex.finish_puts(&mut ctx));
    assert_eq!(
        reply.spawn,
        [
            vec![editor.clone().into(), dir.path().join("a.txt").into()],
            vec![editor.into(), OsString::from("/srv/b.txt")],
        ]
    );
    assert_eq!(reply.spawn_app.as_ref().map(|a| a.as_str()), Some("editor"));
    assert!(ex.put.is_none(), "nothing is copied");
    assert!(dir.path().join("a.txt").exists(), "a cut file stays put");

    let reply = ex.run(Command::Paste, &mut ctx);
    assert!(reply.paste_files);
    ex.pasted(
        FileClip {
            cut: false,
            paths: vec![dir.path().join("a.txt")],
        },
        &mut ctx,
    );
    assert!(
        ex.put.is_some(),
        "a later Paste copies into the folder again"
    );
}

#[test]
fn paste_on_a_launcher_leaves_the_launcher_itself_out() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let bin = tempfile::tempdir().expect("a temp dir");
    let editor = crate::tests::program_in(bin.path(), "editor");
    let own = dir.path().join("editor.desktop");
    let text = format!(
        "[Desktop Entry]\nType=Application\nName=Editor\nExec={} %f\n",
        editor.display()
    );
    reprisefs::apps::write_launcher(&own, &text).expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let launcher = (ex.items.iter())
        .position(|it| it.shortcut.is_some())
        .expect("the launcher is listed");

    ex.entry_menu_at(launcher, (0, 0), &mut ctx, false);
    ex.run(Command::PasteOnItem, &mut ctx);
    let paths = vec![own, PathBuf::from("/srv/b.txt")];
    let reply = ex.pasted(FileClip { cut: false, paths }, &mut ctx);
    let reply = reply.and(ex.finish_puts(&mut ctx));
    assert_eq!(
        reply.spawn,
        [vec![editor.into(), OsString::from("/srv/b.txt")]]
    );
}

/// The `Exec=` line `exec` (with `{prog}` for a test program) pasted on with `a.txt` and `b.txt`:
/// what starts, and the program's path.
fn paste_on_launcher(exec: &str) -> (Vec<Vec<OsString>>, PathBuf, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("a temp dir");
    let bin = tempfile::tempdir().expect("a temp dir");
    let prog = crate::tests::program_in(bin.path(), "prog");
    let exec = exec.replace("{prog}", &prog.display().to_string());
    reprisefs::apps::write_launcher(
        &dir.path().join("prog.desktop"),
        &format!("[Desktop Entry]\nType=Application\nName=Prog\nExec={exec}\n"),
    )
    .expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let launcher = (ex.items.iter())
        .position(|it| it.shortcut.is_some())
        .expect("the launcher is listed");
    ex.entry_menu_at(launcher, (0, 0), &mut ctx, false);
    ex.run(Command::PasteOnItem, &mut ctx);
    let paths = vec![dir.path().join("a.txt"), dir.path().join("b.txt")];
    let reply = ex.pasted(FileClip { cut: false, paths }, &mut ctx);
    let reply = reply.and(ex.finish_puts(&mut ctx));
    assert!(ex.put.is_none(), "nothing is copied");
    (reply.spawn, prog, dir)
}

#[test]
fn paste_on_a_launcher_without_a_file_code_starts_nothing() {
    let (spawn, _, _dir) = paste_on_launcher("{prog} --new");
    assert!(spawn.is_empty(), "spawned {spawn:?}");
}

#[test]
fn paste_on_a_launcher_with_a_file_list_code_starts_it_once_with_every_file() {
    for code in ["%F", "%U"] {
        let (spawn, prog, dir) = paste_on_launcher(&format!("{{prog}} {code}"));
        let file = |name: &str| -> OsString {
            let path = dir.path().join(name);
            match code {
                "%F" => path.into(),
                _ => format!("file://{}", path.display()).into(),
            }
        };
        assert_eq!(
            spawn,
            [[prog.into(), file("a.txt"), file("b.txt")]],
            "{code}"
        );
    }
}

/// A mount's job asking for the whole window drawn and a quick one landing with it in one wake.
#[test]
fn jobs_landing_in_one_wake_keep_every_reply() {
    let mut ctx = test_ctx();
    let t = tempfile::tempdir().expect("a temp dir");
    let mut ex = crate::tests::test_explorer(Place::Folder(t.path().to_path_buf()), &mut ctx);
    let replies: [fn() -> Reply; 2] = [Reply::redraw_all, Reply::redraw];
    for reply in replies {
        ex.jobs_pending += 1;
        let done: JobDone = Box::new(move |_, _| reply());
        ex.jobs_tx.send(done).expect("send");
    }
    let got = ex.poll_jobs(&mut ctx).expect("two jobs landed");
    assert!(got.redraw_all, "the first job's redraw_all is kept");
    assert_eq!(ex.jobs_pending, 0);
}

/// A finished paste decides on refilling the Folders tree from its own items: the landed copy is
/// not read again on the window's thread, where a drive that stopped answering would freeze it.
#[test]
fn a_pasted_folder_refills_the_tree_without_reading_its_landed_copy() {
    let dir = tempfile::Builder::new()
        .prefix("tree")
        .tempdir()
        .expect("a temp dir shown in the tree");
    let src = tempfile::tempdir().expect("a temp dir");
    std::fs::create_dir(src.path().join("Reports")).expect("mkdir");
    std::fs::write(src.path().join("Reports/r.txt"), "x").expect("write");
    let mut ctx = test_ctx();
    let here = Place::Folder(dir.path().to_path_buf());
    let mut ex = crate::tests::test_explorer(here.clone(), &mut ctx);
    let path = ex.tree_path_of(&here).expect("the folder's node");
    let labels = |ex: &Explorer| -> Vec<String> {
        let node = ex.tree.node(&path).expect("node");
        node.children.iter().map(|n| n.label.clone()).collect()
    };
    assert!(labels(&ex).is_empty());

    ex.put_all(
        &[src.path().join("Reports")],
        dir.path(),
        &|_| Some(DropOp::Copy),
        false,
        &mut ctx,
    );
    let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !ex.put.as_ref().expect("a put").job.settled() {
        assert!(std::time::Instant::now() < end, "the folder lands");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    std::fs::rename(dir.path().join("Reports"), dir.path().join("Moved")).expect("rename");
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| {
        ex.put.is_none() && ex.filling.is_empty()
    });
    assert_eq!(labels(&ex), ["Moved"], "the node was read again");
}

#[test]
fn a_landed_folder_refills_its_destination_and_each_folder_a_move_left_once() {
    let moved = [
        Path::new("/srv/a/Photos"),
        Path::new("/srv/a/Music"),
        Path::new("/srv/b/Docs"),
    ];
    assert_eq!(
        tree_refills(Path::new("/srv/dest"), moved),
        [
            PathBuf::from("/srv/dest"),
            PathBuf::from("/srv/a"),
            PathBuf::from("/srv/b")
        ]
    );
}

#[test]
fn a_skipped_item_takes_its_folder_flag_with_it() {
    let item = |name: &str| PutItem {
        src: PathBuf::from("/srv").join(name),
        display_name: name.into(),
        is_app: false,
        tell: None,
        op: DropOp::Copy,
        shortcut: Box::new(|_| None),
        replace: None,
        sub: None,
        with: None,
    };
    let mut pending = PendingPut {
        label: None,
        bins: None,
        items: vec![item("a"), item("b.txt")],
        folders: vec![true, false],
        dir: PathBuf::from("/srv/dest"),
        select_landed: false,
        cut: None,
        zip: None,
        taken: Default::default(),
        same: Vec::new(),
        kind: Kind::Copy,
    };
    pending.apply(&[Verdict::Skip, Verdict::Put]);
    let ops = pending.ops();
    assert_eq!(ops.len(), 1);
    assert_eq!(
        (ops[0].0.as_path(), ops[0].3),
        (Path::new("/srv/b.txt"), false)
    );
    pending.apply(&[Verdict::Skip]);
    assert_eq!(pending.kind, Kind::Copy, "still a copy with nothing to put");
}

/// A failed item and the end of its job read in one wake: the put ends and says why, and no box
/// asks Skip, Retry or Cancel of a job that is over.
#[test]
fn a_failure_read_with_the_end_of_its_put_ends_the_put_and_says_why() {
    use std::os::unix::fs::PermissionsExt;
    let mut ctx = test_ctx();
    let t = tempfile::tempdir().expect("a temp dir");
    let dest = t.path().join("dest");
    std::fs::create_dir(&dest).expect("mkdir");
    std::fs::write(t.path().join("a.txt"), "a").expect("write");
    let mut ex = crate::tests::test_explorer(Place::Folder(t.path().to_path_buf()), &mut ctx);
    std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(0o555)).expect("chmod");
    let pending = PendingPut {
        label: None,
        bins: None,
        items: vec![PutItem {
            src: t.path().join("a.txt"),
            display_name: "a.txt".into(),
            is_app: false,
            tell: None,
            op: DropOp::Copy,
            shortcut: Box::new(|_| None),
            replace: None,
            sub: None,
            with: None,
        }],
        folders: vec![false],
        dir: dest.clone(),
        select_landed: false,
        cut: None,
        zip: None,
        taken: Default::default(),
        same: Vec::new(),
        kind: Kind::Copy,
    };
    let ops = pending.ops();
    ex.start_put(pending, ops, &ctx);
    let meter = ex.put.as_ref().expect("the put").progress.meter.clone();
    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !meter.asking() {
        assert!(std::time::Instant::now() < end, "the copy fails");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    // The job goes on and ends before Explorer reads its failure.
    meter.decide(reprisefs::progress::Decision::Skip);
    while std::sync::Arc::strong_count(&meter) > 3 {
        assert!(std::time::Instant::now() < end, "the job's threads return");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }

    ex.poll_put(&mut ctx);
    std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    assert!(ex.put.is_none(), "the put ended");
    assert!(!ex.holds_a_job(), "nothing asks about a job that ended");
    match ex.dialog() {
        Some(Dialog::Message { text, .. }) => assert!(text.contains("a.txt"), "{text}"),
        _ => panic!("the failure is shown"),
    }
}

/// Ctrl+V onto a taken name, then Enter, typed while the clipboard is slow: the paste lands and
/// asks to replace, and the Enter, typed before the question was up, does not answer Yes.
#[test]
fn enter_typed_ahead_of_a_paste_does_not_answer_the_replace_prompt_it_raises() {
    let mut ctx = test_ctx();
    let t = tempfile::tempdir().expect("a temp dir");
    let (src, dest) = (t.path().join("src"), t.path().join("dest"));
    for (d, body) in [(&src, "new"), (&dest, "old")] {
        std::fs::create_dir_all(d).expect("mkdir");
        std::fs::write(d.join("a.txt"), body).expect("write");
    }
    let mut ex = crate::tests::test_explorer(Place::Folder(dest.clone()), &mut ctx);
    let boxes = |ex: &Explorer| -> Vec<repriseapp::WinId> {
        let kids = ex.children().into_iter();
        kids.filter(|c| c.modal).map(|c| c.id).collect()
    };
    let mut wait = repriseapp::PasteWait::default();
    let mut asked_for = Vec::new();
    let ctrl_v = repriseapp::KeyInput {
        sym: 'v' as u32,
        utf8: None,
        mods: repriseapp::Mods {
            ctrl: true,
            ..Default::default()
        },
        edit: None,
    };
    for ev in [repriseapp::Event::Key(ctrl_v), enter()] {
        if let Some(ev) = wait.hold(repriseapp::MAIN, ev)
            && ex.event(repriseapp::MAIN, ev, &mut ctx).paste_files
        {
            asked_for.push(wait.begin(repriseapp::MAIN));
        }
    }
    assert_eq!(asked_for.len(), 1, "Ctrl+V asked for the clipboard");
    let clip = FileClip {
        cut: false,
        paths: vec![src.join("a.txt")],
    };
    wait.land(
        asked_for[0],
        Some(repriseapp::Event::PastedFiles(clip, None)),
    );
    while let Some((win, held)) = wait.pop() {
        let repriseapp::Held::Event(ev) = held else {
            continue;
        };
        let before = boxes(&ex);
        let gate = before.last().copied().filter(|_| win == repriseapp::MAIN);
        let to = wait.aim(win, &ev, gate);
        let key = matches!(ev, repriseapp::Event::Key(_) | repriseapp::Event::KeyUp(_));
        if !(key && gate.is_some() && to == repriseapp::MAIN) {
            ex.event(to, ev, &mut ctx);
        }
        wait.opened(&before, &boxes(&ex));
    }
    assert_eq!(
        asked(&ex),
        Some(("Confirm File Replace".to_string(), "a.txt".to_string()))
    );
    ex.finish_puts(&mut ctx);
    assert_eq!(
        std::fs::read_to_string(dest.join("a.txt")).expect("read"),
        "old"
    );
}

#[test]
fn a_start_menu_program_dropped_in_a_folder_lands_as_a_launcher() {
    use std::os::unix::fs::PermissionsExt;
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let menu = home.path().join("applications");
    std::fs::create_dir(&menu).expect("mkdir");
    let entry = "[Desktop Entry]\nType=Application\nName=Calculator\nExec=calc\n";
    std::fs::write(menu.join("calc.desktop"), entry).expect("write");
    let dir = home.path().join("folder");
    std::fs::create_dir(&dir).expect("mkdir");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.clone()), &mut ctx);

    ex.drop_into(&[menu.join("calc.desktop")], &dir, DropOp::Copy, &mut ctx);
    ex.finish_puts(&mut ctx);

    let landed = dir.join("calc.desktop");
    let mode = std::fs::metadata(&landed)
        .expect("landed")
        .permissions()
        .mode();
    assert_ne!(mode & 0o111, 0, "expected executable, mode {mode:o}");
    assert!(
        reprisefs::apps::read_trusted(&landed).is_some(),
        "expected trusted"
    );
}

#[test]
fn a_start_menu_program_dropped_in_a_folder_is_named_apart_from_its_twin() {
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let menu = home.path().join("applications");
    std::fs::create_dir(&menu).expect("mkdir");
    let entry = "[Desktop Entry]\nType=Application\nName=Calculator\nName[de]=Rechner\nExec=calc\n";
    std::fs::write(menu.join("calc.desktop"), entry).expect("write");
    let snap = format!("{entry}X-SnapInstanceName=calc\n");
    std::fs::write(menu.join("calc_calc.desktop"), snap).expect("write");
    let dir = home.path().join("folder");
    std::fs::create_dir(&dir).expect("mkdir");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.clone()), &mut ctx);
    ex.app_index = reprisefs::apps::scan(std::slice::from_ref(&menu)).into();

    ex.drop_into(
        &[menu.join("calc_calc.desktop")],
        &dir,
        DropOp::Copy,
        &mut ctx,
    );
    ex.finish_puts(&mut ctx);

    let text = std::fs::read_to_string(dir.join("calc_calc.desktop")).expect("landed");
    let kv = reprisefs::apps::desktop_entry_kv(&text);
    assert_eq!(kv["Name"], "Calculator (Snap)");
    assert_eq!(kv["Name[de]"], "Rechner (Snap)", "its translations stay");
}

#[test]
fn a_move_that_left_its_source_whole_is_undone_as_a_copy() {
    use reprisefs::ops::Stayed;
    let (src, dest) = (PathBuf::from("/a/x.txt"), PathBuf::from("/b/x.txt"));
    let undo = Undoable::landed(
        (&src, true),
        dest.clone(),
        false,
        None,
        None,
        Stayed::Whole,
        None,
    );
    assert!(
        matches!(&undo, Undoable::Copied(at, None) if *at == dest),
        "{undo:?}"
    );
    let was = Some(PathBuf::from("../x"));
    let undo = Undoable::landed(
        (&src, true),
        dest,
        false,
        None,
        None,
        Stayed::Nothing,
        was.clone(),
    );
    assert!(
        matches!(&undo, Undoable::Move { link, .. } if *link == was),
        "{undo:?}"
    );
}

#[test]
fn a_move_that_left_part_of_its_source_does_not_take_it_off_the_cut() {
    use reprisefs::ops::{Left, LeftOut, Stayed, Why};
    let gone = LeftOut::default();
    assert!(moved_whole(DropOp::Move, &gone));
    assert!(!moved_whole(DropOp::Copy, &gone), "a copy");
    let skipped = LeftOut {
        named: vec![Left {
            path: PathBuf::from("r.txt"),
            why: Why::Skipped,
        }],
        ..LeftOut::default()
    };
    assert!(!moved_whole(DropOp::Move, &skipped), "an entry left out");
    let part = LeftOut {
        stayed: Stayed::Part((1, 2)),
        ..LeftOut::default()
    };
    assert!(
        !moved_whole(DropOp::Move, &part),
        "the source folder stayed"
    );
}

/// Starts a copy of `a.txt` into `dest` and has its job end with `events`; returns the box shown.
fn put_ending_with(events: Vec<PutEvent>) -> Option<(String, String)> {
    let mut ctx = test_ctx();
    let t = tempfile::tempdir().expect("a temp dir");
    let dest = t.path().join("dest");
    std::fs::create_dir(&dest).expect("mkdir");
    std::fs::write(t.path().join("a.txt"), "a").expect("write");
    let mut ex = crate::tests::test_explorer(Place::Folder(t.path().to_path_buf()), &mut ctx);
    let pending = PendingPut {
        label: None,
        bins: None,
        items: vec![PutItem {
            src: t.path().join("a.txt"),
            display_name: "a.txt".into(),
            is_app: false,
            tell: None,
            op: DropOp::Copy,
            shortcut: Box::new(|_| None),
            replace: None,
            sub: None,
            with: None,
        }],
        folders: vec![false],
        dir: dest,
        select_landed: false,
        cut: None,
        zip: None,
        taken: Default::default(),
        same: Vec::new(),
        kind: Kind::Copy,
    };
    let ops = pending.ops();
    ex.start_put(pending, ops, &ctx);
    ex.put.as_mut().expect("the put").job = PutJob::replaying(1, events);
    ex.poll_put(&mut ctx);
    assert!(ex.put.is_none(), "the put ended");
    match ex.dialog() {
        Some(Dialog::Message { title, text, .. }) => Some((title.clone(), text.to_string())),
        _ => None,
    }
}

#[test]
fn a_put_whose_drive_did_not_confirm_the_writes_says_so_in_the_copys_error_box() {
    let drive_error = || reprisefs::ops::PutError::Io(std::io::Error::other("the drive failed"));
    let (title, text) = put_ending_with(vec![
        PutEvent::Unflushed {
            error: drive_error(),
        },
        PutEvent::Finished,
    ])
    .expect("an error box");
    assert_eq!(title, "Error Copying File or Folder");
    assert!(
        text.starts_with(
            "Some of the items may not have been written completely: the drive failed"
        ),
        "{text}"
    );

    let (_, text) = put_ending_with(vec![
        PutEvent::Failed {
            index: 0,
            error: drive_error(),
            merged: false,
            inside: false,
        },
        PutEvent::Unflushed {
            error: drive_error(),
        },
        PutEvent::Finished,
    ])
    .expect("an error box");
    assert!(text.starts_with("Cannot copy 'a.txt': "), "{text}");
}

#[test]
fn a_line_break_in_a_name_is_written_out_in_the_failure_at_a_jobs_end() {
    let error = std::io::Error::other("line\nbreak.jpg: no.");
    let (_, text) = put_ending_with(vec![
        PutEvent::Failed {
            index: 0,
            error: reprisefs::ops::PutError::Io(error),
            merged: false,
            inside: true,
        },
        PutEvent::Finished,
    ])
    .expect("an error box");
    assert_eq!(text, "Cannot copy 'a.txt': line\\u{a}break.jpg: no.");
}

#[test]
fn a_folder_that_stays_out_whole_for_one_item_in_it_says_so() {
    let one = "Cannot copy 'a.txt/q1/deep': ";
    let whole =
        "Cannot copy 'a.txt'. The whole folder has to be left out, because of 'q1/deep' in it: ";
    for (merged, inside, starts) in [
        (false, false, whole),
        (true, false, one),
        (false, true, one),
    ] {
        let occupied = reprisefs::ops::PutError::Occupied { folder: true };
        let failed = PutEvent::Failed {
            index: 0,
            error: reprisefs::ops::PutError::Inside("q1/deep".into(), Box::new(occupied)),
            merged,
            inside,
        };
        let (_, text) = put_ending_with(vec![failed, PutEvent::Finished]).expect("an error box");
        assert!(text.starts_with(starts), "{merged} {inside}: {text}");
    }
}

#[test]
fn a_put_that_left_an_unfinished_copy_on_a_lost_drive_names_it() {
    let ended = put_ending_with(vec![
        PutEvent::Unfinished {
            paths: vec!["/mnt/nas/.reprise-1-2.part".into()],
        },
        PutEvent::Finished,
    ]);
    let (title, text) = ended.expect("a box");
    assert_eq!(title, "Unfinished Copy Left Behind");
    assert!(
        text.starts_with("/mnt/nas/.reprise-1-2.part is an unfinished copy"),
        "{text}"
    );
}

#[test]
fn a_put_whose_copies_have_todays_date_says_so_once_something_landed() {
    let undated = || [PutEvent::Undated, PutEvent::Finished];
    assert_eq!(put_ending_with(undated().into()), None);
    let landed = PutEvent::Landed {
        index: 0,
        landed: "a.txt".into(),
        id: None,
        copied: None,
        replaced: false,
        overtaken: false,
        unlisted: false,
        left: Default::default(),
        over: Default::default(),
        relinked: None,
    };
    let events = [landed].into_iter().chain(undated()).collect();
    let (title, text) = put_ending_with(events).expect("a box");
    assert_eq!(title, "Some Dates Were Not Kept");
    assert_eq!(
        text,
        "Some items have today's date, because the drive or server did not let them keep their own."
    );
}

#[test]
fn a_look_for_taken_names_that_steps_past_the_deadline_brings_the_prompt_up() {
    let mut ctx = test_ctx();
    let t = tempfile::tempdir().expect("a temp dir");
    let (src, dest) = (t.path().join("src"), t.path().join("dest"));
    for d in [&src, &dest] {
        std::fs::create_dir_all(d.join("Photos")).expect("mkdir");
        std::fs::write(d.join("Photos/a.jpg"), "x").expect("write");
    }
    let mut ex = crate::tests::test_explorer(Place::Folder(dest.clone()), &mut ctx);
    ex.action_deadline = std::time::Duration::from_millis(800);
    ex.held = Some(Default::default());
    let (from, into) = (src.join("Photos"), dest.clone());
    let check = move || -> JobDone {
        for _ in 0..8 {
            std::thread::sleep(std::time::Duration::from_millis(200));
            assert!(reprisefs::progress::go_on());
        }
        Box::new(move |ex, ctx| ex.put_all(&[from], &into, &|_| Some(DropOp::Copy), false, ctx))
    };
    ex.check_put(&dest, "Paste", check, &mut ctx);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some());
    assert!(matches!(ex.dialog(), Some(Dialog::Replace(_))));
}

#[test]
fn a_look_for_taken_names_given_up_shows_the_box_and_ends() {
    let mut ctx = test_ctx();
    let t = tempfile::tempdir().expect("a temp dir");
    let (src, dest) = (t.path().join("src"), t.path().join("dest"));
    for d in [&src, &dest] {
        std::fs::create_dir_all(d.join("Photos")).expect("mkdir");
        std::fs::write(d.join("Photos/a.jpg"), "x").expect("write");
    }
    let mut ex = crate::tests::test_explorer(Place::Folder(dest.clone()), &mut ctx);
    ex.action_deadline = std::time::Duration::from_millis(20);
    ex.held = Some(Default::default());
    let (answer, answers) = std::sync::mpsc::channel::<()>();
    let (tell, found) = std::sync::mpsc::channel();
    let (from, into) = (src.join("Photos"), dest.clone());
    let check = move || -> JobDone {
        answers.recv().expect("the entry answers in the end");
        let put = (from.as_path(), DropOp::Copy, false);
        tell.send(reprisefs::replace::clashes([put], &into))
            .expect("the test waits");
        Box::new(|_, _| panic!("a look given up lands nothing"))
    };
    ex.check_put(&dest, "Paste", check, &mut ctx);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some());
    match ex.dialog() {
        Some(Dialog::Message { text, .. }) => {
            assert_eq!(&**text, "The location is not responding.")
        }
        _ => panic!("the give-up box is up"),
    }
    assert!(!ex.busy());
    answer.send(()).expect("the look waits");
    let found = found.recv_timeout(std::time::Duration::from_secs(30));
    assert_eq!(found, Ok(vec![None]), "it looks at nothing more");
    ex.wake(&mut ctx);
}
