use super::*;

#[test]
fn send_to_zip_packs_the_set_into_one_zip_named_after_the_folder() {
    let tmp = tempfile::tempdir().expect("a temp dir");
    let d = tmp.path().join("Photos");
    std::fs::create_dir(&d).expect("mkdir");
    std::fs::write(d.join("a.txt"), "1").expect("write");
    std::fs::write(d.join("b.txt"), "2").expect("write");
    std::fs::write(d.join("Photos.zip"), "").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(d.clone()), &mut ctx);
    let at = |name: &str| ex.index_of(&d.join(name)).unwrap();
    let (a, b) = (at("a.txt"), at("b.txt"));
    ex.sv.selection.set_only(Some(a));
    ex.sv.selection.set.insert(b);
    ex.send_to = vec![SendToRow {
        label: "Compressed (zipped) Folder".into(),
        icons: &["application-zip"],
        dest: SendTo::Zip,
        enabled: true,
    }];

    let reply = ex.send_to(0, &mut ctx);
    assert!(reply.spawn.is_empty(), "the zip is made on a job");
    ex.finish_extracts(reprisefs::progress::Decision::Abort, &mut ctx);
    let zip = d.join("Photos (2).zip");
    let listed = std::process::Command::new("bsdtar")
        .arg("-tf")
        .arg(&zip)
        .output()
        .expect("bsdtar runs");
    let mut names: Vec<String> = String::from_utf8_lossy(&listed.stdout)
        .lines()
        .map(String::from)
        .collect();
    names.sort();
    assert_eq!(names, ["a.txt", "b.txt"]);
    assert_eq!(ex.selected_paths(), [zip], "the new zip is selected");
}

#[test]
fn send_to_a_folder_copies_on_a_job() {
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let dir = tempfile::tempdir().expect("a temp dir");
    let dest = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("a.txt"), "1").expect("write");
    std::fs::write(dir.path().join("b.txt"), "2").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.sv.selection.set_only(Some(0));
    ex.sv.selection.set.insert(1);
    ex.send_to = vec![SendToRow {
        label: "Docs".into(),
        icons: &["folder-documents"],
        dest: SendTo::Folder(dest.path().to_path_buf()),
        enabled: true,
    }];

    ex.send_to(0, &mut ctx);
    assert!(
        ex.put.is_some(),
        "the copy runs on a job, not in the handler"
    );
    ex.finish_puts(&mut ctx);

    assert!(dest.path().join("a.txt").exists());
    assert!(dest.path().join("b.txt").exists());
    assert!(dir.path().join("a.txt").exists(), "Send To never moves");
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::Copy));
    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(
        matches!(ex.dialog(), Some(Dialog::Confirm(_))),
        "Undo asks what Delete of the copies asks"
    );
    ex.dialog_outcome(reprisekit::controls::form::Event::Default, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(!dest.path().join("a.txt").exists(), "one undo takes both");
    assert!(!dest.path().join("b.txt").exists(), "one undo takes both");
}

/// A drive listed under a mount root in `table`, for Send To.
fn send_drive(t: &Path) -> (reprisefs::sendto::Drives, PathBuf) {
    let (root, table) = (t.join("media"), t.join("mounts"));
    let stick = root.join("STICK");
    std::fs::create_dir_all(&stick).expect("mkdir");
    let line = format!("/dev/sdb1 {} vfat rw 0 0\n", stick.display());
    std::fs::write(&table, line).expect("write");
    let scanner = reprisefs::places::MountedDrives::at(table, vec![root]);
    (reprisefs::sendto::Drives::new(scanner), stick)
}

fn send_row(ex: &mut Explorer, ctx: &mut Ctx) -> (usize, bool) {
    let rows = ex.build_send_to(&mut Default::default(), ctx);
    let i = rows
        .iter()
        .position(|(l, ..)| l == "STICK")
        .expect("the drive's row");
    (i, rows[i].1)
}

#[test]
fn a_send_to_drive_whose_stat_is_out_greys_its_row_and_a_send_past_the_deadline_copies_nothing() {
    let t = tempfile::tempdir().expect("a temp dir");
    let src = t.path().join("src");
    std::fs::create_dir(&src).expect("mkdir");
    std::fs::write(src.join("a.txt"), "1").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(src.clone()), &mut ctx);
    let stick;
    (ex.send.drives, stick) = send_drive(t.path());
    ex.sv.selection.set_only(Some(0));
    assert!(send_row(&mut ex, &mut ctx).1, "STICK answered");

    let gate = std::sync::Arc::new(std::sync::RwLock::new(()));
    let closed = gate.write().expect("lock");
    ex.held = Some(gate.clone());
    assert!(!send_row(&mut ex, &mut ctx).1, "STICK's new stat is out");
    drop(closed);
    ex.held = None;
    let (i, enabled) = send_row(&mut ex, &mut ctx);
    assert!(enabled, "STICK answered again");

    let closed = gate.write().expect("lock");
    ex.held = Some(gate.clone());
    ex.action_deadline = std::time::Duration::from_millis(20);
    ex.send_to(i, &mut ctx);
    assert!(ex.busy(), "the send waits on STICK's stat");
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some());
    match ex.dialog() {
        Some(Dialog::Message { title, text, .. }) => assert_eq!(
            (title.as_str(), text.as_str()),
            ("Send To", "The location is not responding.")
        ),
        _ => panic!("the give-up box is up"),
    }
    assert!(!ex.busy());
    drop(closed);
    ex.held = None;
    ex.take_up();
    // The menu's rows wait on the late stat, so it has landed once they are built.
    let (i, enabled) = send_row(&mut ex, &mut ctx);
    assert!(enabled, "the late stat landed");
    ex.finish_puts(&mut ctx);
    assert!(!stick.join("a.txt").exists(), "the late stat sends nothing");

    // A copy's flush to the drive can sit behind other writes for longer than 20 ms.
    ex.action_deadline = crate::acting::ACTION_DEADLINE;
    ex.send_to(i, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(
        stick.join("a.txt").exists(),
        "a send to STICK answering copies"
    );
}

#[test]
fn a_selected_folder_greys_mail_recipient_and_sends_no_mail() {
    let tmp = tempfile::tempdir().expect("a temp dir");
    let d = tmp.path();
    std::fs::write(d.join("a.txt"), "1").expect("write");
    std::fs::create_dir(d.join("Sub")).expect("mkdir");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(d.to_path_buf()), &mut ctx);
    let mail = |ex: &mut crate::Explorer, ctx: &mut Ctx| {
        let rows = ex.send_rows(ctx);
        rows.iter()
            .find(|r| r.dest == SendTo::Mail)
            .unwrap()
            .enabled
    };
    ex.sv.selection.set_only(ex.index_of(&d.join("a.txt")));
    assert!(mail(&mut ex, &mut ctx), "a file sends");
    ex.sv.selection.set.extend(ex.index_of(&d.join("Sub")));
    assert!(
        !mail(&mut ex, &mut ctx),
        "a folder among them greys the row"
    );
    let paths = ex.selected_paths();
    let reply = ex.mail(paths, &mut ctx);
    assert!(
        reply.spawn.is_empty() && ex.dialog().is_none(),
        "nothing sent"
    );
}

#[test]
fn mail_recipient_with_a_browser_for_mail_shows_a_box_and_runs_nothing() {
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let d = home.path().join("folder");
    std::fs::create_dir(&d).expect("mkdir");
    std::fs::write(d.join("a.png"), "1").expect("write");
    let list = "[Default Applications]\nx-scheme-handler/mailto=firefox.desktop\n";
    std::fs::write(home.path().join("config/mimeapps.list"), list).expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(d.clone()), &mut ctx);
    let mut firefox = app("Firefox", "firefox", &["x-scheme-handler/mailto"]);
    firefox.categories = vec!["Network".into(), "WebBrowser".into()];
    ex.app_index = vec![firefox].into();
    ex.sv.selection.set_only(ex.index_of(&d.join("a.png")));
    let reply = ex.mail(ex.selected_paths(), &mut ctx);
    assert!(reply.spawn.is_empty(), "xdg-email does not run");
    let Some(Dialog::Message { text, .. }) = ex.dialog() else {
        panic!("a box says why");
    };
    assert_eq!(
        text,
        "The default mail program, Firefox, is a web browser, which cannot attach files. Choose a \
         mail program in Default Programs, then try again."
    );
}

#[test]
fn mail_recipient_before_the_lists_are_read_leaves_the_program_to_xdg_email() {
    let tmp = tempfile::tempdir().expect("a temp dir");
    let d = tmp.path().join("folder");
    std::fs::create_dir(&d).expect("mkdir");
    std::fs::write(d.join("a.png"), "1").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(d.clone()), &mut ctx);
    let mut firefox = app("Firefox", "firefox", &["x-scheme-handler/mailto"]);
    firefox.categories = vec!["Network".into(), "WebBrowser".into()];
    ex.app_index = vec![firefox].into();
    let (hold, held) = std::sync::mpsc::channel::<()>();
    ex.defaults_read = Some(repriseapp::listjob::Job::spawn(None, move || {
        let _ = held.recv();
        reprisefs::props::Defaults::default()
    }));
    ex.defaults_landed = false;
    ex.sv.selection.set_only(ex.index_of(&d.join("a.png")));
    let reply = ex.mail(ex.selected_paths(), &mut ctx);
    match ex.dialog() {
        Some(Dialog::Message { text, .. }) => assert!(text.contains("xdg-utils"), "{text}"),
        Some(_) => panic!("only the box saying xdg-email is missing"),
        None => assert_eq!(reply.spawn[0][0], "xdg-email"),
    }
    drop(hold);
}

#[test]
fn a_put_of_shortcuts_runs_as_making_shortcuts() {
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let dir = tempfile::tempdir().expect("a temp dir");
    let dest = tempfile::tempdir().expect("a temp dir");
    let paths: Vec<PathBuf> = ["a.txt", "b.txt"]
        .iter()
        .map(|n| dir.path().join(n))
        .collect();
    for p in &paths {
        std::fs::write(p, "1").expect("write");
    }
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);

    ex.put_all(
        &paths,
        dest.path(),
        &|_| Some(DropOp::Shortcut),
        false,
        &mut ctx,
    );
    let kind = ex.put.as_ref().expect("the shortcuts' job").progress.kind;
    assert_eq!(kind, reprisekit::controls::copyprogress::Kind::Shortcut);
    ex.finish_puts(&mut ctx);
    assert_eq!(
        std::fs::read_dir(dest.path()).expect("list").count(),
        2,
        "one shortcut each"
    );
}
