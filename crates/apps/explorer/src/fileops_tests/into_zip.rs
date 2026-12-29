use super::*;
use crate::copydlg::TOLD;
use reprisebus::testsession::TestDir as _;
use std::os::unix::fs::PermissionsExt;

/// [`unread_zip_beside`] once the window read the mime-apps lists, as a menu or a drag entering
/// it does.
pub(super) fn zip_beside(
    in_zip: &[(&str, &str)],
    outside: &[(&str, &str)],
    ctx: &mut repriseapp::Ctx,
) -> (tempfile::TempDir, PathBuf, Explorer) {
    let (t, zip, mut ex) = unread_zip_beside(in_zip, outside, ctx);
    let _ = ex.defaults(ctx);
    (t, zip, ex)
}

/// A folder holding `a.zip` (made by bsdtar from `in_zip`, name and contents) and the files
/// `outside` beside it, with Explorer showing it.
fn unread_zip_beside(
    in_zip: &[(&str, &str)],
    outside: &[(&str, &str)],
    ctx: &mut repriseapp::Ctx,
) -> (tempfile::TempDir, PathBuf, Explorer) {
    let t = tempfile::tempdir().expect("a temp dir");
    let (src, dir) = (t.path().join("src"), t.path().join("dir"));
    std::fs::create_dir_all(&src).expect("mkdir");
    std::fs::create_dir_all(&dir).expect("mkdir");
    for (name, body) in in_zip {
        let path = src.join(name);
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("mkdir");
        std::fs::write(path, body).expect("write");
    }
    let zip = dir.join("a.zip");
    let made = std::process::Command::new("bsdtar")
        .args(["-c", "--format", "zip", "-f"])
        .arg(&zip)
        .arg("-C")
        .arg(&src)
        .args(in_zip.iter().map(|(n, _)| n))
        .env("LC_ALL", "C.UTF-8")
        .status()
        .expect("bsdtar runs");
    assert!(made.success());
    for (name, body) in outside {
        std::fs::write(dir.join(name), body).expect("write");
    }
    let ex = crate::tests::test_explorer(Place::Folder(dir), ctx);
    (t, zip, ex)
}

/// The zip's entries and their contents, by name.
pub(super) fn zip_holds(zip: &Path) -> Vec<(String, String)> {
    let entries = reprisefs::archive::list(zip, &Default::default()).expect("the zip lists");
    let mut held: Vec<(String, String)> = (entries.iter())
        .map(|e| {
            let argv = reprisefs::archive::open_argv(zip, &e.path);
            let out = std::process::Command::new(&argv[0])
                .args(&argv[1..])
                .env("LC_ALL", "C.UTF-8")
                .output();
            let body = String::from_utf8_lossy(&out.expect("bsdtar runs").stdout).into_owned();
            (e.path.display().to_string(), body)
        })
        .collect();
    held.sort();
    held
}

#[test]
fn new_compressed_folder_writes_an_empty_zip_and_starts_a_rename() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let (mut ctx, mut ex) = folder_window(dir.path());

    ex.run(Command::NewCompressedFolder, &mut ctx);

    let made = dir.path().join("New Compressed (zipped) Folder.zip");
    assert_eq!(std::fs::read(&made).expect("read"), reprisefs::zipwrite::EMPTY_ZIP);
    let i = ex.index_of(&made).expect("the zip is listed");
    assert_eq!(ex.sv.edit.as_ref().map(|(j, _)| *j), Some(i));
    assert!(zip_holds(&made).is_empty());
}

#[test]
fn a_zip_takes_no_drop_until_the_mime_apps_lists_are_read() {
    let mut ctx = test_ctx();
    let (_t, zip, mut ex) = unread_zip_beside(&[("a.txt", "1")], &[], &mut ctx);
    let i = ex.index_of(&zip).expect("the zip is listed");
    let held = Held::reads(&mut ex);
    let _ = ex.item_menu_state(i, &mut Default::default(), &mut ctx);
    assert_eq!(ex.entry_dir(i), None, "no read has landed");
    drop(held);
    until("the menu's read landed", || {
        let _ = ex.item_menu_state(i, &mut Default::default(), &mut ctx);
        ex.entry_dir(i).is_some()
    });
    assert_eq!(ex.entry_dir(i), Some(zip));
}

#[test]
fn the_menu_of_a_zip_says_whether_it_has_a_password_as_it_opens() {
    let mut ctx = test_ctx();
    let (t, zip, mut ex) = zip_beside(&[("a.txt", "1")], &[], &mut ctx);
    ex.select_paths(std::slice::from_ref(&zip));
    let said = |ex: &mut Explorer, ctx: &mut repriseapp::Ctx| {
        let i = ex.index_of(&zip).expect("the zip is listed");
        ex.item_menu_state(i, &mut Default::default(), ctx).facts.zip_password
    };
    assert_eq!(said(&mut ex, &mut ctx), Some(false));
    let locks = std::process::Command::new("bsdtar")
        .args(["-c", "--format", "zip", "--options", "zip:encryption=aes256"])
        .args(["--passphrase", "pw", "-C"])
        .arg(t.path().join("src"))
        .arg("-f")
        .args([&zip, Path::new("a.txt")])
        .status();
    assert!(locks.expect("bsdtar runs").success());
    assert_eq!(said(&mut ex, &mut ctx), Some(true));
    std::fs::set_permissions(&zip, std::fs::Permissions::from_mode(0o444)).expect("chmod");
    ex.refresh(&mut ctx);
    assert_eq!(said(&mut ex, &mut ctx), None, "a read-only zip has no such row");
}

#[test]
fn a_file_dropped_on_a_zip_goes_into_it_as_a_copy() {
    let mut ctx = test_ctx();
    let (_t, zip, mut ex) = zip_beside(&[("kept.txt", "kept")], &[("new.txt", "new")], &mut ctx);
    let new = zip.with_file_name("new.txt");
    let i = ex.index_of(&zip).expect("the zip is listed");
    assert_eq!(ex.entry_dir(i), Some(zip.clone()));

    ex.drop_into(std::slice::from_ref(&new), (&zip, None), DropOp::Move, &mut ctx);
    ex.finish_extracts(reprisefs::progress::Decision::Abort, &mut ctx);

    assert_eq!(
        zip_holds(&zip),
        [("kept.txt".into(), "kept".into()), ("new.txt".into(), "new".into())]
    );
    assert!(new.exists());
    assert_eq!(ex.selected_paths(), [zip]);
}

/// Takes the flag that a name is UTF-8 off each name of `zip`, as a Mac leaves it out.
fn unflag(zip: &Path) {
    let mut bytes = std::fs::read(zip).expect("read");
    for (mark, flags) in [(b"PK\x03\x04", 7), (b"PK\x01\x02", 9)] {
        let at: Vec<usize> =
            (0..bytes.len() - 4).filter(|&i| bytes[i..].starts_with(mark)).collect();
        at.into_iter().for_each(|i| bytes[i + flags] &= !8);
    }
    std::fs::write(zip, bytes).expect("write");
}

#[test]
fn a_name_the_zip_holds_asks_first_and_yes_replaces_its_entry() {
    let mut ctx = test_ctx();
    let apart = "u\u{308}.txt";
    // The folder pasted into as the window has it and as the zip does, and the zip's file.
    for (shown, held, file) in [
        ("", "", "\u{fc}.txt"),
        ("\u{fc}", "u\u{308}", "u\u{308}/u\u{308}.txt"),
        ("u\u{308}", "\u{fc}", "\u{fc}/\u{fc}.txt"),
    ] {
        let in_zip = [(file, "old"), ("b.txt", "b")];
        let (_t, zip, _) = zip_beside(&in_zip, &[(apart, "newer")], &mut ctx);
        unflag(&zip);
        let mut ex = zip_view(&zip, shown, &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| !ex.items.is_empty());
        assert_eq!(ex.place, Place::Archive(zip.clone(), held.into()));
        ex.paste = Some(PasteTo::Zip(zip.join(shown)));
        let new = zip.with_file_name(apart);
        ex.pasted(FileClip { cut: false, paths: vec![new] }, &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some() || ex.extracting.is_some());
        match ex.dialog() {
            Some(Dialog::Replace(r)) => match &r.fields.subject {
                replacebox::Subject::File { existing, incoming } => {
                    assert_eq!(r.fields.name, apart);
                    assert_eq!(
                        (existing.size.as_str(), incoming.size.as_str()),
                        ("3 bytes", "5 bytes"),
                        "the zip's entry and the file pasted"
                    );
                    assert!(!r.fields.keep_both, "a put into a zip replaces: no Keep both");
                    assert!(r.fields.for_good, "a zip has no Recycle Bin");
                }
                replacebox::Subject::Folder(_) => panic!("a file clash shows both files"),
            },
            _ => panic!("no replace prompt for {shown:?} in {file:?}"),
        }
        ex.event(crate::DIALOG, alt('y'), &mut ctx);
        ex.finish_extracts(reprisefs::progress::Decision::Abort, &mut ctx);
        let joined = reprisefs::archive::joined(Path::new(file)).display().to_string();
        assert_eq!(zip_holds(&zip), [("b.txt".into(), "b".into()), (joined, "newer".into())]);
    }
}

/// Another program's write of `dir/name` into the folder `under` of `zip`.
fn add_meanwhile(zip: &Path, (dir, name): (&Path, &str), under: &str) {
    use reprisefs::archive::list;
    use reprisefs::extract::{ArchiveEvent, ArchiveJob};
    let add = reprisefs::zipwrite::Adding {
        dir: dir.into(),
        names: vec![name.into()],
        under: under.into(),
        over: reprisefs::zipwrite::Over::Replaces,
    };
    let shown = list(zip, &reprisefs::progress::Meter::default()).expect("the zip lists");
    let mut job = ArchiveJob::add_to_zip(zip.into(), vec![add], shown.into(), || {});
    let mut events = Vec::new();
    until("the job ends", || {
        events.extend(job.poll());
        job.is_finished()
    });
    assert!(matches!(events[..], [ArchiveEvent::Landed { .. }, _]), "{events:?}");
}

#[test]
fn a_file_the_zip_got_while_the_prompt_was_up_stays_and_the_box_names_it() {
    let mut ctx = test_ctx();
    let mine = [("a.txt", "newer"), ("b.txt", "mine")];
    let (t, zip, mut ex) = zip_beside(&[("a.txt", "old")], &mine, &mut ctx);
    let paths = mine.map(|(name, _)| zip.with_file_name(name));
    ex.drop_into(&paths, (&zip, None), DropOp::Copy, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some());
    let other = t.folder("other");
    other.file("b.txt", "theirs");
    add_meanwhile(&zip, (&other, "b.txt"), "");
    let held = zip_holds(&zip);

    ex.event(crate::DIALOG, alt('y'), &mut ctx);
    ex.finish_extracts(reprisefs::progress::Decision::Abort, &mut ctx);
    let Some(Dialog::Message { text, .. }) = ex.dialog() else {
        panic!("a message box");
    };
    let name = zip.file_name().expect("a name").to_string_lossy();
    assert_eq!(
        text,
        &format!(
            "Cannot update {name}: 'b.txt' came into it or changed there after you started this, \
             so nothing was added. Try again to be asked about it."
        )
    );
    assert_eq!(zip_holds(&zip), held);
}

/// The files `name` of the folders `one` and `two` made beside `zip`, holding their folder's name.
fn namesakes(zip: &Path, name: &str) -> [PathBuf; 2] {
    ["one", "two"].map(|dir| {
        let path = zip.with_file_name(dir).join(name);
        std::fs::create_dir(path.parent().expect("a parent")).expect("mkdir");
        std::fs::write(&path, dir).expect("write");
        path
    })
}

fn left_out_box(left: &Path) -> String {
    format!(
        "This item was not compressed:\n\n{} (an item of that name is there already)",
        left.display()
    )
}

#[test]
fn of_files_sharing_a_name_the_first_goes_into_a_zip_and_a_box_names_the_other() {
    let mut ctx = test_ctx();
    let (_t, zip, mut ex) = zip_beside(&[("kept.txt", "kept")], &[], &mut ctx);
    let [one, two] = namesakes(&zip, "a.txt");
    let paths = [one.clone(), one, two.clone(), two.clone()];
    ex.drop_into(&paths, (&zip, None), DropOp::Copy, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.extracting.is_some());
    ex.finish_extracts(reprisefs::progress::Decision::Abort, &mut ctx);
    let Some(Dialog::Message { text, .. }) = ex.dialog() else {
        panic!("a box names the file left out");
    };
    assert_eq!(text, &left_out_box(&two));
    assert_eq!(
        zip_holds(&zip),
        [("a.txt".into(), "one".into()), ("kept.txt".into(), "kept".into())]
    );
}

#[test]
fn a_file_left_out_of_a_zip_for_its_name_is_named_though_the_first_is_skipped() {
    let mut ctx = test_ctx();
    let (_t, zip, mut ex) = zip_beside(&[("a.txt", "old")], &[], &mut ctx);
    let [one, two] = namesakes(&zip, "a.txt");
    ex.drop_into(&[one, two.clone()], (&zip, None), DropOp::Copy, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some());
    ex.event(crate::DIALOG, alt('s'), &mut ctx);
    let Some(Dialog::Message { text, .. }) = ex.dialog() else {
        panic!("a box names the file left out");
    };
    assert_eq!(text, &left_out_box(&two));
    assert!(ex.extracting.is_none());
}

#[test]
fn a_folder_put_into_a_zip_inside_it_is_refused_with_a_box_that_says_why() {
    let mut ctx = test_ctx();
    let (_t, zip, mut ex) = zip_beside(&[("a.txt", "a")], &[], &mut ctx);
    let dir = zip.parent().expect("a folder").to_path_buf();
    ex.drop_into(std::slice::from_ref(&dir), (&zip, None), DropOp::Copy, &mut ctx);
    let Some(Dialog::Message { text, .. }) = ex.dialog() else {
        panic!("a message box");
    };
    let why = reprisefs::ops::PutError::Subfolder;
    let (_, said) = DropOp::Copy.failure(&crate::fileops::file_label(&dir), &why);
    assert_eq!(text, &said);
    assert!(ex.extracting.is_none());
}

#[test]
fn no_on_the_prompt_adds_nothing_and_leaves_the_zip_as_it_was() {
    let mut ctx = test_ctx();
    let (_t, zip, mut ex) = zip_beside(&[("a.txt", "old")], &[("a.txt", "newer")], &mut ctx);
    let before = std::fs::read(&zip).expect("read");
    ex.drop_into(&[zip.with_file_name("a.txt")], (&zip, None), DropOp::Copy, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some());
    ex.event(crate::DIALOG, alt('s'), &mut ctx);
    assert!(ex.extracting.is_none());
    assert_eq!(std::fs::read(&zip).expect("read"), before);
}

/// What the folder box up says of the files inside, and the folder it is about.
fn folder_box(ex: &Explorer) -> Option<(replacebox::Inside, &str)> {
    match ex.dialog() {
        Some(Dialog::Replace(r)) => match r.fields.subject {
            replacebox::Subject::Folder(inside) => Some((inside, &r.fields.name)),
            replacebox::Subject::File { .. } => None,
        },
        _ => None,
    }
}

#[test]
fn a_folder_put_into_a_zip_replaces_its_files_as_its_box_says() {
    use replacebox::Inside;
    let names = ["a.txt", "b.txt", "Reports/r.txt", "Reports/sub/s.txt"];
    let held = names.map(|n| (format!("docs/{n}"), "old"));
    let in_zip: Vec<_> = held.iter().map(|(n, body)| (n.as_str(), *body)).collect();
    // The keys pressed on the boxes of a.txt and b.txt, what the box of Reports then says, and
    // which of the zip's files hold the new text after its Yes.
    let cases: [(&str, &[&str], Inside, &[&str]); 5] = [
        ("Reports alone", &[], Inside::Replaced, &names[2..]),
        ("two skipped", &["s", "s"], Inside::Replaced, &names[2..]),
        ("two replaced", &["y", "y"], Inside::Replaced, &names),
        ("a Skip for all", &["as"], Inside::Answered, &[]),
        ("a Yes for all", &["ay"], Inside::Replaced, &names),
    ];
    for (what, keys, says, replaced) in cases {
        for dropped in [false, true] {
            let mut ctx = test_ctx();
            let (_t, zip, _) = zip_beside(&in_zip, &[], &mut ctx);
            let from = zip.with_file_name("from");
            std::fs::create_dir_all(from.join("Reports/sub")).expect("mkdir");
            for name in names.iter().chain(&["Reports/new.txt"]) {
                std::fs::write(from.join(name), "newer").expect("write");
            }
            let items = match keys.is_empty() {
                true => &["Reports"][..],
                false => &["a.txt", "b.txt", "Reports"],
            };
            let paths: Vec<_> = items.iter().map(|n| from.join(n)).collect();
            let mut ex = zip_view(&zip, "docs", &mut ctx);
            if dropped {
                ex.drop_into(&paths, (&zip.join("docs"), None), DropOp::Copy, &mut ctx);
            } else {
                ex.begin_paste(false, &ctx);
                ex.pasted(FileClip { cut: false, paths }, &mut ctx);
            }
            let asked = |ex: &Explorer| matches!(ex.dialog(), Some(Dialog::Replace(_)));
            wake_until(&mut ex, &mut ctx, asked);
            for keys in keys {
                for key in keys.chars() {
                    ex.event(ex.dialog_win(), alt(key), &mut ctx);
                }
                wake_until(&mut ex, &mut ctx, asked);
            }
            let at = format!("{what}, dropped: {dropped}");
            assert_eq!(folder_box(&ex), Some((says, "Reports")), "{at}");
            ex.event(ex.dialog_win(), alt('y'), &mut ctx);
            assert!(ex.dialog().is_none(), "{at}: no question follows");
            ex.finish_extracts(reprisefs::progress::Decision::Abort, &mut ctx);

            let files = zip_holds(&zip);
            let body = |name: &str| {
                let name = format!("docs/{name}");
                (files.iter().find(|(n, _)| *n == name)).map(|(_, body)| body.as_str())
            };
            for name in names {
                let now = if replaced.contains(&name) { "newer" } else { "old" };
                assert_eq!(body(name), Some(now), "{at}: {name}");
            }
            assert_eq!(body("Reports/new.txt"), Some("newer"), "{at}");
        }
    }
}

#[test]
fn a_zips_item_menu_pastes_into_it() {
    let mut ctx = test_ctx();
    // The menu reads the mime-apps lists before it picks its Paste.
    let (_t, zip, mut ex) = unread_zip_beside(&[("a.txt", "a")], &[], &mut ctx);
    let i = ex.index_of(&zip).expect("listed");
    ex.sv.selection.set_only(Some(i));
    ex.entry_menu_at(i, (0, 0), &mut ctx, false);
    assert!(matches!(&ex.menu_paste, Some(PasteTo::Zip(z)) if *z == zip));
}

#[test]
fn a_read_only_zip_takes_no_drop_and_its_menu_has_no_paste() {
    let mut ctx = test_ctx();
    let (_t, zip, _) = zip_beside(&[("a.txt", "a")], &[], &mut ctx);
    std::fs::set_permissions(&zip, std::fs::Permissions::from_mode(0o444)).expect("chmod");
    let dir = zip.parent().expect("a folder").to_path_buf();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir), &mut ctx);
    let i = ex.index_of(&zip).expect("listed");
    assert_eq!(ex.entry_dir(i), None, "the drop is refused");
    ex.sv.selection.set_only(Some(i));
    ex.entry_menu_at(i, (0, 0), &mut ctx, false);
    assert!(ex.menu_paste.is_none());
}

#[test]
fn a_file_onto_a_folder_of_its_name_in_the_zip_or_the_reverse_is_refused_naming_what_is_there() {
    for (held, put, there) in
        [("photos/a.jpg", "photos", "folder"), ("photos", "photos/a.jpg", "file")]
    {
        let mut ctx = test_ctx();
        let (_t, zip, mut ex) = zip_beside(&[(held, "a")], &[], &mut ctx);
        let before = std::fs::read(&zip).expect("read");
        let put = zip.with_file_name(put);
        std::fs::create_dir_all(put.parent().expect("a parent")).expect("mkdir");
        std::fs::write(&put, "b").expect("write");
        let photos = zip.with_file_name("photos");
        ex.drop_into(&[photos], (&zip, None), DropOp::Copy, &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some());
        let Some(Dialog::Message { text, .. }) = ex.dialog() else {
            panic!("a box says why");
        };
        let why = format!("There is already a {there} with the same name in this location.");
        assert_eq!(*text, format!("Cannot copy 'photos': {why}"));
        assert!(ex.extracting.is_none(), "no job starts");
        assert_eq!(std::fs::read(&zip).expect("read"), before);
    }
}

/// Explorer showing the folder `inner` of the zip `zip`.
pub(super) fn zip_view(zip: &Path, inner: &str, ctx: &mut repriseapp::Ctx) -> Explorer {
    crate::tests::test_explorer(Place::Archive(zip.to_path_buf(), inner.into()), ctx)
}

#[test]
fn a_paste_or_drop_in_a_compressed_folder_goes_into_that_folder_of_the_zip() {
    let mut ctx = test_ctx();
    let (_t, zip, _) = zip_beside(
        &[("docs/old.txt", "old")],
        &[("new.txt", "new"), ("more.txt", "more")],
        &mut ctx,
    );
    let mut ex = zip_view(&zip, "docs", &mut ctx);
    assert!(ex.zip_view().is_some(), "the zip takes files");
    let state = ex.menu_state();
    assert!(state.into_zip, "Paste and New are live");
    let paste = ex.begin_paste(false, &ctx);
    assert!(paste.paste_files);
    ex.pasted(FileClip { cut: false, paths: vec![zip.with_file_name("new.txt")] }, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.extracting.is_some());
    ex.finish_extracts(reprisefs::progress::Decision::Abort, &mut ctx);
    let docs = zip.join("docs");
    ex.drop_into(&[zip.with_file_name("more.txt")], (&docs, None), DropOp::Move, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.extracting.is_some());
    ex.finish_extracts(reprisefs::progress::Decision::Abort, &mut ctx);
    assert_eq!(
        zip_holds(&zip),
        [
            ("docs/more.txt".into(), "more".into()),
            ("docs/new.txt".into(), "new".into()),
            ("docs/old.txt".into(), "old".into()),
        ]
    );
    assert!(zip.with_file_name("more.txt").exists(), "a drop copies");
    assert!(
        !ex.takes_drop(&[docs.join("old.txt")], &docs),
        "the zip's own entries do not drop back into it"
    );
}

#[test]
fn a_drag_onto_a_compressed_folders_folder_is_taken_and_lands_in_it() {
    use repriseapp::{Actions, DragAction, Dropped, Offered, Uri};
    let mut ctx = test_ctx();
    let (_t, zip, _) = zip_beside(&[("docs/old.txt", "old")], &[("more.txt", "more")], &mut ctx);
    let mut ex = zip_view(&zip, "docs", &mut ctx);
    let v = ex.layout(&ctx).view;
    let bg = (v.x + v.width - 30, v.y + v.height - 30);
    let more = zip.with_file_name("more.txt");
    let files = Offered { files: true, link: false, text: true };
    ex.drag_enter(bg.0, bg.1, files, false, &ctx);
    let r = ex.drag_files(vec![more.clone()], &ctx);
    assert!(r.drag_accept.flatten().is_some());

    ex.drag_landed(bg.0, bg.1, repriseapp::DropId(0), &ctx);
    ex.drag_drop(
        bg,
        Dropped::Files(vec![more]),
        DragAction::Copy,
        Actions::ALL,
        repriseapp::DropId(0),
        &mut ctx,
    );
    wake_until(&mut ex, &mut ctx, |ex| ex.extracting.is_some());
    ex.finish_extracts(reprisefs::progress::Decision::Abort, &mut ctx);
    assert_eq!(
        zip_holds(&zip),
        [("docs/more.txt".into(), "more".into()), ("docs/old.txt".into(), "old".into()),]
    );

    let page = Offered { files: false, link: true, text: true };
    let r = ex.drag_enter(bg.0, bg.1, page, false, &ctx);
    assert!(r.drag_accept.flatten().is_some(), "a browser's drag");
    ex.drag_landed(bg.0, bg.1, repriseapp::DropId(1), &ctx);
    let dropped = Dropped::Uris(vec![
        Uri::Picture { name: "cat.png".into(), bytes: b"cat"[..].into() },
        Uri::Url { url: "https://a.org/".into(), title: None },
    ]);
    let copy = DragAction::Copy;
    ex.drag_drop(bg, dropped, copy, Actions::ALL, repriseapp::DropId(1), &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.extracting.is_some());
    ex.finish_extracts(reprisefs::progress::Decision::Abort, &mut ctx);
    let held = zip_holds(&zip);
    let names: Vec<_> = held.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["docs/a.org.desktop", "docs/cat.png", "docs/more.txt", "docs/old.txt"]);
    assert_eq!(held[1].1, "cat");
}

#[test]
fn news_queued_in_a_compressed_folder_each_put_a_new_name_into_the_zip() {
    let mut ctx = test_ctx();
    let (_t, zip, _) = zip_beside(&[("docs/old.txt", "old")], &[], &mut ctx);
    let mut ex = zip_view(&zip, "docs", &mut ctx);
    ex.run(Command::NewFolder, &mut ctx);
    ex.run(Command::NewFolder, &mut ctx);
    ex.run(Command::NewTextDocument, &mut ctx);
    ex.finish_extracts(reprisefs::progress::Decision::Abort, &mut ctx);
    assert_eq!(TOLD.take(), Some(("Created 1 item".into(), "In a.zip".into())));
    let entries = reprisefs::archive::list(&zip, &Default::default()).expect("the zip lists");
    let mut held: Vec<(String, reprisefs::archive::Kind)> =
        (entries.iter()).map(|e| (e.path.display().to_string(), e.kind)).collect();
    held.sort();
    use reprisefs::archive::Kind;
    assert_eq!(
        held,
        [
            ("docs/New Folder".into(), Kind::Folder),
            ("docs/New Folder (2)".into(), Kind::Folder),
            ("docs/New Text Document.txt".into(), Kind::File),
            ("docs/old.txt".into(), Kind::File),
        ]
    );
    wake_until(&mut ex, &mut ctx, |ex| ex.renaming());
    assert_eq!(ex.selection_paths(), [zip.join("docs/New Folder")], "its name is typed over");
}

#[test]
fn a_compressed_folder_of_a_read_only_zip_or_a_tar_takes_nothing() {
    let mut ctx = test_ctx();
    let (t, zip, _) = zip_beside(&[("a.txt", "a")], &[], &mut ctx);
    std::fs::set_permissions(&zip, std::fs::Permissions::from_mode(0o444)).expect("chmod");
    let tar = t.path().join("dir/b.tar");
    let made = std::process::Command::new("bsdtar")
        .arg("-cf")
        .arg(&tar)
        .arg("-C")
        .arg(t.path().join("src"))
        .arg("a.txt")
        .status()
        .expect("bsdtar runs");
    assert!(made.success());
    for archive in [&zip, &tar] {
        let mut ex = zip_view(archive, "", &mut ctx);
        assert!(ex.zip_view().is_none(), "{archive:?} takes no files");
        assert!(!ex.menu_state().into_zip);
        assert!(!ex.begin_paste(false, &ctx).paste_files);
        assert!(ex.drop_dir().is_none(), "a drop is refused");
    }
}

/// `ex` with New of the folder `made` on top of its undo history, as an earlier action left it.
fn with_earlier(ex: &mut Explorer, ctx: &mut repriseapp::Ctx, made: &Path) {
    std::fs::create_dir(made).expect("mkdir");
    let entry = reprisefs::undo::Undoable::New(made.to_path_buf(), reprisefs::undo::item_id(made));
    ex.record_undos(ctx, move |u| u.push(entry));
    wake_until(ex, ctx, |ex| ex.undo == Some(reprisefs::undo::Label::New));
}

fn paste_into(ex: &mut Explorer, paths: Vec<PathBuf>, ctx: &mut repriseapp::Ctx) {
    ex.begin_paste(false, ctx);
    ex.pasted(FileClip { cut: false, paths }, ctx);
    wake_until(ex, ctx, |ex| ex.extracting.is_some());
    ex.finish_extracts(reprisefs::progress::Decision::Abort, ctx);
    wake_until(ex, ctx, |ex| ex.undo_edits_pending == 0);
}

#[test]
fn undo_after_a_paste_into_a_compressed_folder_takes_out_what_it_added_and_nothing_else() {
    let mut ctx = test_ctx();
    let (t, zip, _) = zip_beside(&[("docs/old.txt", "old")], &[("new.txt", "new")], &mut ctx);
    let sub = zip.with_file_name("sub");
    sub.file("in.txt", "in");
    let before = zip_holds(&zip);
    let mut ex = zip_view(&zip, "docs", &mut ctx);
    let earlier = t.path().join("earlier");
    with_earlier(&mut ex, &mut ctx, &earlier);

    paste_into(&mut ex, vec![zip.with_file_name("new.txt"), sub.clone()], &mut ctx);
    assert_eq!(TOLD.take(), Some(("Compressed 2 items".into(), "Into a.zip".into())));
    assert_eq!(zip_holds(&zip).len(), 4, "the file and the folder went in");
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::Copy));

    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.dialog().is_none());
    assert_eq!(zip_holds(&zip), before);
    assert!(sub.join("in.txt").is_file() && zip.with_file_name("new.txt").is_file());
    assert!(earlier.is_dir(), "the earlier action is left alone");
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::New), "the earlier entry is next");
}

#[test]
fn a_paste_that_replaced_a_zips_file_leaves_undo_nothing_from_before_it_to_reach() {
    let mut ctx = test_ctx();
    let (t, zip, mut ex) = zip_beside(&[("a.txt", "old")], &[("a.txt", "newer")], &mut ctx);
    let earlier = t.path().join("earlier");
    with_earlier(&mut ex, &mut ctx, &earlier);
    ex.drop_into(&[zip.with_file_name("a.txt")], (&zip, None), DropOp::Copy, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some());
    ex.event(crate::DIALOG, alt('y'), &mut ctx);
    ex.finish_extracts(reprisefs::progress::Decision::Abort, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.undo_edits_pending == 0);
    assert_eq!(zip_holds(&zip), [("a.txt".into(), "newer".into())]);
    assert_eq!(ex.undo, None, "the replaced contents cannot come back");
    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(earlier.is_dir(), "the entry from before the paste is gone");
}

#[test]
fn undo_of_a_paste_into_a_zip_refuses_a_folder_that_took_an_entry_since() {
    let mut ctx = test_ctx();
    let (_t, zip, _) = zip_beside(&[("a.txt", "a")], &[("later.txt", "later")], &mut ctx);
    let sub = zip.with_file_name("sub");
    sub.file("in.txt", "in");
    let mut ex = zip_view(&zip, "", &mut ctx);
    paste_into(&mut ex, vec![sub], &mut ctx);
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::Copy));
    add_meanwhile(&zip, (zip.parent().expect("a parent"), "later.txt"), "sub");
    let held = zip_holds(&zip);

    let refused = "Cannot undo: 'sub' in a.zip has changed since it went in.";
    let left = "Undo failed twice, so this action is no longer on the Undo list. The next Undo \
                takes back the action before it.";
    for said in [refused.to_string(), format!("{refused}\n\n{left}")] {
        assert_eq!(ex.undo, Some(reprisefs::undo::Label::Copy));
        ex.run(Command::Undo, &mut ctx);
        ex.finish_puts(&mut ctx);
        match ex.dialog().expect("the refusal is reported") {
            Dialog::Message { text, .. } => assert_eq!(*text, said),
            _ => panic!("a message box"),
        }
        ex.event(crate::DIALOG, key_event_escape(), &mut ctx);
    }
    assert_eq!(ex.undo, None);
    assert_eq!(zip_holds(&zip), held);
}

#[test]
fn undo_of_new_in_an_empty_zip_writes_it_empty_again() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let zip = dir.file("e.zip", reprisefs::zipwrite::EMPTY_ZIP);
    let mut ctx = test_ctx();
    let mut ex = zip_view(&zip, "", &mut ctx);
    ex.run(Command::NewFolder, &mut ctx);
    ex.finish_extracts(reprisefs::progress::Decision::Abort, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.undo == Some(reprisefs::undo::Label::New));

    ex.run(Command::Undo, &mut ctx);
    reprisebus::testbus::until("the undo started", || {
        ex.poll_jobs(&mut ctx);
        ex.removing.is_some()
    });
    let progress = &mut ex.removing.as_mut().expect("the undo runs").progress;
    progress.show_unwatched();
    let note = progress.end_note("e.zip", 1, None).expect("a balloon");
    assert_eq!(note, ("Deleted 1 item".into(), "From e.zip".into()), "not the zip itself");
    ex.finish_puts(&mut ctx);
    assert!(ex.dialog().is_none());
    assert_eq!(std::fs::read(&zip).expect("read"), reprisefs::zipwrite::EMPTY_ZIP);
}

/// `ex` showing a compressed folder with its item at `path` selected.
fn select_in(ex: &mut Explorer, path: &Path, ctx: &mut repriseapp::Ctx) {
    wake_until(ex, ctx, |ex| !ex.items.is_empty());
    let at = ex.items.iter().position(|it| it.path == path);
    assert!(at.is_some(), "{} is listed", path.display());
    ex.sv.selection.set_only(at);
}

fn answer_yes(ex: &mut Explorer, ctx: &mut repriseapp::Ctx) {
    ex.event(ex.dialog_win(), alt('y'), ctx);
    ex.finish_extracts(reprisefs::progress::Decision::Abort, ctx);
    wake_until(ex, ctx, |ex| ex.undo_edits_pending == 0);
}

#[test]
fn delete_in_a_compressed_folder_asks_then_takes_the_entry_out_and_undo_puts_it_back() {
    let mut ctx = test_ctx();
    let (t, zip, _) = zip_beside(
        &[("docs/old.txt", "old"), ("docs/zed.txt", "zed"), ("top.txt", "top")],
        &[],
        &mut ctx,
    );
    let before = zip_holds(&zip);
    let mut ex = zip_view(&zip, "docs", &mut ctx);
    ex.undos = reprisefs::undo::SharedUndo::at(t.path().join("reprise-undo"));
    select_in(&mut ex, &zip.join("docs/old.txt"), &mut ctx);
    ex.run(Command::Delete { erase: false }, &mut ctx);
    match ex.dialog() {
        Some(Dialog::Confirm(c)) => {
            assert_eq!(c.title, "Confirm File Delete");
            assert_eq!(c.text, "Are you sure you want to delete 'old.txt'?");
            assert_eq!(c.paths(), [PathBuf::from("docs/old.txt")]);
        }
        _ => panic!("the Confirm box"),
    }
    answer_yes(&mut ex, &mut ctx);
    assert_eq!(TOLD.take(), Some(("Deleted 1 item".into(), "From a.zip".into())));
    assert_eq!(
        zip_holds(&zip),
        [("docs/zed.txt".into(), "zed".into()), ("top.txt".into(), "top".into())]
    );
    wake_until(&mut ex, &mut ctx, |ex| ex.items.len() == 1);
    assert_eq!(
        ex.selection_paths(),
        [zip.join("docs/zed.txt")],
        "the entry beside it takes the selection"
    );
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::Delete));

    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.dialog().is_none());
    assert_eq!(zip_holds(&zip), before);
}

#[test]
fn a_folder_shown_whose_accent_a_delete_in_it_joined_stays_shown() {
    let mut ctx = test_ctx();
    let (t, zip, _) =
        zip_beside(&[("u\u{308}/a.txt", "a"), ("u\u{308}/b.txt", "b")], &[], &mut ctx);
    unflag(&zip);
    let mut ex = zip_view(&zip, "u\u{308}", &mut ctx);
    ex.undos = reprisefs::undo::SharedUndo::at(t.path().join("reprise-undo"));
    // The temp folder's name starts with a dot.
    ex.folders.show_hidden = true;
    let _ = ex.defaults(&ctx);
    ex.build_tree(&mut ctx);
    ex.show(ex.place.clone(), &mut ctx);
    let in_tree = |ex: &Explorer| {
        ex.tree.selected.is_some() && ex.tree.selected == ex.tree_path_of(&ex.place)
    };
    wake_until(&mut ex, &mut ctx, in_tree);
    select_in(&mut ex, &zip.join("u\u{308}/a.txt"), &mut ctx);
    ex.run(Command::Delete { erase: false }, &mut ctx);
    answer_yes(&mut ex, &mut ctx);
    let there = Place::Archive(zip.clone(), "\u{fc}".into());
    wake_until(&mut ex, &mut ctx, |ex| ex.place == there);
    assert!(ex.index_of(&zip.join("\u{fc}/b.txt")).is_some());
    wake_until(&mut ex, &mut ctx, in_tree);
}

/// The text of the box, if any, after `command`, whose job ends once `meanwhile` ran and `new`, the
/// file the history is written to first, cannot be made.
fn box_once_unsaved(
    ex: &mut Explorer,
    (command, new): (Command, &Path),
    ctx: &mut repriseapp::Ctx,
    meanwhile: impl FnOnce(&mut Explorer),
) -> Option<String> {
    ex.run(command, ctx);
    reprisebus::testbus::until("the job started", || {
        ex.poll_jobs(ctx);
        ex.removing.is_some()
    });
    std::fs::create_dir(new).expect("mkdir");
    meanwhile(ex);
    ex.finish_puts(ctx);
    std::fs::remove_dir(new).expect("rmdir");
    assert!(ex.dialogs.len() <= 1, "one box");
    ex.dialog().map(|d| match d {
        Dialog::Message { text, .. } => text.to_string(),
        _ => panic!("a message box"),
    })
}

#[test]
fn an_undo_or_redo_the_history_cannot_take_back_keeps_its_entry() {
    let mut ctx = test_ctx();
    for cancel in [true, false] {
        let (t, zip, _) = zip_beside(&[("old.txt", "old"), ("top.txt", "top")], &[], &mut ctx);
        let mut ex = zip_view(&zip, "", &mut ctx);
        let new = t.path().join("reprise-undo.new");
        ex.undos = reprisefs::undo::SharedUndo::at(new.with_extension(""));
        select_in(&mut ex, &zip.join("old.txt"), &mut ctx);
        ex.run(Command::Delete { erase: false }, &mut ctx);
        answer_yes(&mut ex, &mut ctx);
        // A window that the zip's folder does not go away under.
        let mut ex = crate::tests::test_explorer(Place::Folder(t.path().into()), &mut ctx);
        ex.undos = reprisefs::undo::SharedUndo::at(new.with_extension(""));
        ex.sync_undo();

        std::fs::create_dir(&new).expect("mkdir");
        ex.run(Command::Undo, &mut ctx);
        ex.finish_puts(&mut ctx);
        match ex.dialog() {
            Some(Dialog::Message { text, .. }) => assert_eq!(
                text.to_string(),
                "Cannot undo: the Undo list could not be saved: Is a directory."
            ),
            _ => panic!("a message box"),
        }
        ex.event(ex.dialog_win(), key_event_escape(), &mut ctx);
        assert!(ex.dialog().is_none(), "closed");
        assert_eq!(ex.undo, Some(reprisefs::undo::Label::Delete), "nothing is lost yet");
        std::fs::remove_dir(&new).expect("rmdir");

        // A job that writes into the zip waits for it.
        let held = std::fs::File::open(&zip).expect("the zip");
        held.lock().expect("lock");
        let dir = zip.parent().expect("a folder");
        let said = box_once_unsaved(&mut ex, (Command::Undo, &new), &mut ctx, |ex| {
            match cancel {
                true => drop(ex.cancel_removals(&mut test_ctx())),
                false => std::fs::rename(dir, t.path().join("away")).expect("rename"),
            }
            drop(held);
        });
        let gone = "Cannot undo: The file or folder no longer exists.";
        assert_eq!(said.is_none(), cancel);
        assert!(
            said.is_none_or(|said| said.starts_with(&format!("{gone} You can try Undo again")))
        );
        assert_eq!(ex.undo, Some(reprisefs::undo::Label::Delete));
        if cancel {
            ex.run(Command::Undo, &mut ctx);
            ex.finish_puts(&mut ctx);
            assert_eq!(zip_holds(&zip).len(), 2, "the next try puts it back");
        }
    }

    let t = tempfile::tempdir().expect("a temp dir");
    let [from, to, new] = ["old", "new", "reprise-undo.new"].map(|n| t.path().join(n));
    std::fs::write(&to, "").expect("write");
    let mut ex = crate::tests::test_explorer(Place::Folder(t.path().to_path_buf()), &mut ctx);
    ex.undos = reprisefs::undo::SharedUndo::at(new.with_extension(""));
    let id = reprisefs::undo::item_id(&to);
    ex.undos.push(reprisefs::undo::Undoable::Rename { from, to: to.clone(), id });
    ex.sync_undo();
    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);
    std::fs::write(&to, "another").expect("write");
    let said = box_once_unsaved(&mut ex, (Command::Redo, &new), &mut ctx, |_| ());
    assert_eq!(said, Some(format!("Cannot redo: {} already exists.", to.display())));
    assert_eq!(ex.redo, Some(reprisefs::undo::Label::Rename));
}

#[test]
fn a_zip_deletes_undo_outlives_a_permanent_delete_of_an_unrelated_file() {
    let mut ctx = test_ctx();
    let (t, zip, _) =
        zip_beside(&[("docs/old.txt", "old"), ("top.txt", "top")], &[("tmp.log", "log")], &mut ctx);
    let before = zip_holds(&zip);
    let mut ex = zip_view(&zip, "docs", &mut ctx);
    ex.undos = reprisefs::undo::SharedUndo::at(t.path().join("reprise-undo"));
    select_in(&mut ex, &zip.join("docs/old.txt"), &mut ctx);
    ex.run(Command::Delete { erase: false }, &mut ctx);
    answer_yes(&mut ex, &mut ctx);
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::Delete));

    let log = t.path().join("dir/tmp.log");
    ex.erase_now(std::slice::from_ref(&log), &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(!log.exists());
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::Delete), "the zip's Delete is still on top");

    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.dialog().is_none());
    assert_eq!(zip_holds(&zip), before, "its kept copy put the entry back");
}

#[test]
fn a_delete_in_a_compressed_folder_whose_copy_cannot_be_kept_asks_again_to_delete_for_good() {
    let mut ctx = test_ctx();
    for changed in [false, true] {
        let (t, zip, _) = zip_beside(&[("docs/old.txt", "old"), ("top.txt", "top")], &[], &mut ctx);
        let before = zip_holds(&zip);
        let mut ex = zip_view(&zip, "", &mut ctx);
        // A window's own history, which outlives no copy.
        ex.undos = reprisefs::undo::SharedUndo::default();
        select_in(&mut ex, &zip.join("docs"), &mut ctx);
        ex.run(Command::Delete { erase: false }, &mut ctx);
        answer_yes(&mut ex, &mut ctx);
        assert_eq!(zip_holds(&zip), before);
        match ex.dialog() {
            Some(Dialog::Confirm(c)) => {
                assert_eq!(c.title, "Confirm Folder Delete");
                assert_eq!(
                    c.text,
                    "This cannot be undone: Undo could not keep a copy of it, as there is no folder \
                     to keep it in. Are you sure you want to remove the folder 'docs' and all its \
                     contents?"
                );
            }
            _ => panic!("the Confirm box again"),
        }
        if changed {
            let other = t.folder("other");
            other.file("old.txt", "newer");
            add_meanwhile(&zip, (&other, "old.txt"), "docs");
            let held = zip_holds(&zip);
            answer_yes(&mut ex, &mut ctx);
            let Some(Dialog::Message { text, .. }) = ex.dialog() else { panic!("a message box") };
            assert!(
                text.to_string().ends_with(
                    "'docs/old.txt' came into it or changed there after you started this, so nothing \
                     was deleted. Try again to be asked about it."
                ),
                "{text}"
            );
            assert_eq!(zip_holds(&zip), held);
            continue;
        }
        answer_yes(&mut ex, &mut ctx);
        assert_eq!(zip_holds(&zip), [("top.txt".into(), "top".into())]);
        assert_eq!(ex.undo, None, "a Delete for good leaves nothing to undo");
    }
}

#[test]
fn a_delete_in_a_zip_on_an_encrypted_drive_asks_once_and_leaves_no_copy_for_undo() {
    let mut ctx = test_ctx();
    let (t, packed, _) = zip_beside(&[("a.txt", "a"), ("b.txt", "b")], &[], &mut ctx);
    // A zip out of a zip on an encrypted drive lies in memory, and counts as on that drive.
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").expect("a test session");
    let zip = Path::new(&runtime).folder("reprise-archives/delete").join("a.zip");
    std::fs::copy(&packed, &zip).expect("copy");
    let mut ex = zip_view(&zip, "", &mut ctx);
    ex.undos = reprisefs::undo::SharedUndo::at(t.path().join("reprise-undo"));
    let asked = |ex: &mut Explorer, ctx: &mut repriseapp::Ctx| {
        ex.run(Command::Delete { erase: false }, ctx);
        match ex.dialog() {
            Some(Dialog::Confirm(c)) => c.text.clone(),
            _ => panic!("the Confirm box"),
        }
    };
    ex.run(Command::SelectAll, &mut ctx);
    let both = asked(&mut ex, &mut ctx);
    assert!(
        both.starts_with(
            "This cannot be undone: Undo could not keep a copy of them, as the copy would not be \
             encrypted. "
        ),
        "{both}"
    );
    ex.event(ex.dialog_win(), alt('n'), &mut ctx);
    select_in(&mut ex, &zip.join("a.txt"), &mut ctx);
    assert_eq!(
        asked(&mut ex, &mut ctx),
        "This cannot be undone: Undo could not keep a copy of it, as the copy would not be \
         encrypted. Are you sure you want to delete 'a.txt'?"
    );
    answer_yes(&mut ex, &mut ctx);
    assert!(ex.dialog().is_none());
    assert_eq!(zip_holds(&zip), [("b.txt".into(), "b".into())]);
    assert_eq!(ex.undo, None);
    assert!(!ex.undos.kept_dir().expect("a folder").exists());
}

#[test]
fn rename_in_a_compressed_folder_renames_and_selects_the_entry_refuses_a_held_name_and_undoes() {
    let mut ctx = test_ctx();
    let (_t, zip, _) = zip_beside(&[("a.txt", "a"), ("b.txt", "b")], &[], &mut ctx);
    let before = zip_holds(&zip);
    let mut ex = zip_view(&zip, "", &mut ctx);
    select_in(&mut ex, &zip.join("a.txt"), &mut ctx);
    ex.run(Command::Rename, &mut ctx);
    let (i, _) = ex.sv.edit.clone().expect("the box is up");
    ex.sv.edit = Some((i, reprisekit::textedit::TextEdit::new("b.txt", false)));
    ex.commit_rename(&mut ctx);
    match ex.dialog() {
        Some(Dialog::Message { text, .. }) => assert!(text.contains("already exists"), "{text}"),
        _ => panic!("the clash's box"),
    }
    assert_eq!(zip_holds(&zip), before);
    ex.dismiss_up(&mut ctx);

    ex.run(Command::Rename, &mut ctx);
    ex.sv.edit = Some((i, reprisekit::textedit::TextEdit::new("c\u{301}.txt", false)));
    ex.commit_rename(&mut ctx);
    ex.finish_extracts(reprisefs::progress::Decision::Abort, &mut ctx);
    assert_eq!(TOLD.take(), Some(("Renamed 1 item".into(), "In a.zip".into())));
    wake_until(&mut ex, &mut ctx, |ex| ex.undo_edits_pending == 0);
    assert_eq!(zip_holds(&zip), [("b.txt".into(), "b".into()), ("\u{107}.txt".into(), "a".into())]);
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::Rename));
    let renamed = zip.join("\u{107}.txt");
    wake_until(&mut ex, &mut ctx, |ex| ex.index_of(&renamed).is_some());
    assert_eq!(ex.sv.selection.single(), ex.index_of(&renamed));

    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.dialog().is_none());
    assert_eq!(zip_holds(&zip), before);
}

#[test]
fn a_window_in_a_zips_folder_follows_its_rename_and_the_undo_of_it() {
    let mut ctx = test_ctx();
    let (t, zip, _) = zip_beside(&[("docs/in/a.txt", "a")], &[], &mut ctx);
    let at = |inner: &str| Place::Archive(zip.clone(), inner.into());
    let mut ex = zip_view(&zip, "docs/in", &mut ctx);
    ex.undos = reprisefs::undo::SharedUndo::at(t.path().join("reprise-undo"));
    // The temp folder's name starts with a dot.
    ex.folders.show_hidden = true;
    ex.build_tree(&mut ctx);
    ex.show(at("docs/in"), &mut ctx);
    ex.go(at(""), &mut ctx);
    select_in(&mut ex, &zip.join("docs"), &mut ctx);
    ex.run(Command::Rename, &mut ctx);
    let (i, _) = ex.sv.edit.clone().expect("the box is up");
    ex.sv.edit = Some((i, reprisekit::textedit::TextEdit::new("papers", false)));
    ex.commit_rename(&mut ctx);
    ex.finish_extracts(reprisefs::progress::Decision::Abort, &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.undo_edits_pending == 0);

    ex.run(Command::Back, &mut ctx);
    assert_eq!(ex.place, at("papers/in"), "Back goes to the folder by its new name");
    select_in(&mut ex, &zip.join("papers/in/a.txt"), &mut ctx);
    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert_eq!(ex.place, at("docs/in"));
    wake_until(&mut ex, &mut ctx, |ex| ex.index_of(&zip.join("docs/in/a.txt")).is_some());
    let docs = |ex: &Explorer| {
        let path = ex.tree_path_of(&at("docs"))?;
        Some(ex.tree.node(&path)?.label.clone())
    };
    wake_until(&mut ex, &mut ctx, |ex| docs(ex).as_deref() == Some("docs"));
}
