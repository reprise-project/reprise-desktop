use super::*;

/// Close during a copy hides the window and quits once the copy has landed and recorded its undo.
#[test]
fn close_waits_for_a_copy_in_flight() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("a.txt"), "1").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.run(Command::Paste, &mut ctx);
    ex.pasted(
        FileClip {
            cut: false,
            paths: vec![dir.path().join("a.txt")],
        },
        &mut ctx,
    );
    assert!(ex.put.is_some());

    let reply = ex.run(Command::Close, &mut ctx);
    assert!(!reply.quit, "the copy is still out");
    assert!(ex.closing);

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let quit = loop {
        if ex.wake(&mut ctx).quit {
            break true;
        }
        if std::time::Instant::now() > deadline {
            break false;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    };
    assert!(quit, "the wake after the copy quits");
    assert!(dir.path().join("Copy of a.txt").exists());
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::Copy));
}

#[test]
fn log_off_is_held_off_while_a_copy_runs_and_let_go_once_it_lands() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("a.txt"), "1").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    assert_eq!(ex.logout_reason(), None);
    ex.run(Command::Paste, &mut ctx);
    let clip = FileClip {
        cut: false,
        paths: vec![dir.path().join("a.txt")],
    };
    ex.pasted(clip, &mut ctx);
    ex.hold_logout();
    assert_eq!(ex.logout_held, Some("Copying files".to_string()));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while ex.put.is_some() {
        assert!(std::time::Instant::now() < deadline, "the copy lands");
        ex.wake(&mut ctx);
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    ex.hold_logout();
    assert_eq!(ex.logout_held, None);
}

#[test]
fn close_when_idle_quits_at_once() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    assert!(ex.run(Command::Close, &mut ctx).quit);
    assert!(!ex.closing);
}

#[test]
fn a_close_after_a_put_gave_up_waits_for_its_stuck_call_to_return() {
    let mut ctx = test_ctx();
    let t = tempfile::tempdir().expect("a temp dir");
    let dest = t.path().join("dest");
    std::fs::create_dir_all(&dest).expect("mkdir");
    std::fs::write(t.path().join("a.txt"), "a").expect("write");
    let mut ex = crate::tests::test_explorer(Place::Folder(dest.clone()), &mut ctx);
    ex.action_deadline = std::time::Duration::from_millis(20);
    let (release, gate) = std::sync::mpsc::channel::<()>();
    let gate = std::sync::Mutex::new(gate);
    let pending = PendingPut {
        label: None,
        bins: None,
        items: vec![PutItem {
            src: t.path().join("a.txt"),
            display_name: "a.txt".into(),
            is_app: false,
            tell: None,
            op: DropOp::Shortcut,
            shortcut: Box::new(move |_| {
                let _ = gate.lock().expect("gate").recv();
                Some(String::new())
            }),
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
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some());
    match ex.dialog() {
        Some(Dialog::Message { text, .. }) => {
            assert!(text.ends_with("The location is not responding."), "{text}")
        }
        _ => panic!("the give-up box is up"),
    }
    ex.take_up();
    assert!(!ex.close(&mut ctx).quit, "the stuck call is still out");
    release.send(()).expect("release");
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| !ex.busy());
    assert!(
        ex.wake(&mut ctx).quit,
        "the window quits once the call returns"
    );
}

/// A failure that lands after the folder window closed comes up on its own, with a task button,
/// and the process ends only once it is answered.
#[test]
fn a_failure_landing_after_the_window_closed_comes_up_and_the_process_waits_for_it() {
    use repriseapp::{App, Caption, Extended};
    let dir = tempfile::tempdir().expect("a temp dir");
    let one = dir.path().join("one.txt");
    std::fs::write(&one, "1").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let gate = std::sync::Arc::new(std::sync::RwLock::new(()));
    let renaming = gate.write().expect("lock");
    ex.held = Some(gate.clone());
    ex.sv.selection.set_only(Some(0));
    ex.sv.edit = Some((0, reprisekit::textedit::TextEdit::new("two.txt", false)));
    ex.commit_rename(&mut ctx);
    ex.held = None;
    let mut app = crate::Lazy {
        start: crate::parse_args([dir.path().as_os_str().to_os_string()]),
        inner: Some(ex),
        units: reprisekit::theme::TextUnits::ONE,
    };
    let ex = app.inner.as_mut().expect("the window");
    assert!(!ex.close(&mut ctx).quit, "the rename is still out");
    std::fs::remove_file(&one).expect("rm");
    drop(renaming);
    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while app.inner.as_ref().is_some_and(|ex| ex.dialog().is_none()) {
        assert!(std::time::Instant::now() < end, "the rename lands");
        let woke = app.event(crate::MAIN, repriseapp::Event::Wake, &mut ctx);
        assert!(!woke.quit, "no quit with the failure owed");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let win = app.inner.as_ref().expect("the window").dialog_win();
    assert!(app.children().iter().any(|c| c.id == win), "the box shows");
    assert_eq!(app.caption(win), Caption::Fixed, "with a task button");
    assert!(
        !app.event(crate::MAIN, repriseapp::Event::Wake, &mut ctx)
            .quit
    );
    assert!(app.event(win, key_event_escape(), &mut ctx).quit);
}

/// The process around a folder window that `close` leaves with a Properties sheet up.
fn closed_with_sheet(
    dir: &std::path::Path,
    path: &std::path::Path,
    ctx: &mut repriseapp::Ctx,
) -> crate::Lazy {
    use repriseapp::App;
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.to_path_buf()), ctx);
    let name = path.file_name().expect("a name").to_string_lossy();
    ex.open_properties(path, &name, &name, ctx);
    ex.finish_puts(ctx);
    assert!(ex.props.is_some(), "the sheet is up");
    let mut app = crate::Lazy {
        start: crate::parse_args([dir.as_os_str().to_os_string()]),
        inner: Some(ex),
        units: reprisekit::theme::TextUnits::ONE,
    };
    let closed = app.event(crate::MAIN, repriseapp::Event::CloseRequest, ctx);
    assert!(!closed.quit, "the sheet keeps the process");
    app
}

/// Closing the folder window leaves its Properties sheet up, ownerless, with its unapplied
/// Read-only box; Apply still writes it, and Cancel on the last sheet ends the process.
#[test]
fn a_properties_sheet_outlives_its_folder_window() {
    use crate::props_dialog::PROPS;
    use repriseapp::{App, Extended};
    use reprisekit::controls::{filesheet::READ_ONLY, propsheet};
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().expect("a temp dir");
    let file = dir.path().join("n1.txt");
    std::fs::write(&file, "1").expect("write");
    std::fs::set_permissions(&file, PermissionsExt::from_mode(0o644)).expect("chmod");
    let mut ctx = test_ctx();
    let mut app = closed_with_sheet(dir.path(), &file, &mut ctx);
    assert!(app.hidden(), "the folder window is gone");
    assert!(
        app.children().iter().any(|c| c.id == PROPS),
        "the sheet stays"
    );

    let ex = app.inner.as_mut().expect("the process");
    (ex.props.as_mut().expect("the sheet").sheet.open_mut()).set_check(READ_ONLY, true);
    ex.props_outcome(propsheet::Event::Apply, &mut ctx);
    ex.finish_puts(&mut ctx);
    let mode = std::fs::metadata(&file).expect("stat").permissions().mode();
    assert_eq!(mode & 0o222, 0, "Apply wrote Read-only");
    assert!(
        !app.event(crate::MAIN, repriseapp::Event::Wake, &mut ctx)
            .quit
    );

    let ex = app.inner.as_mut().expect("the process");
    ex.props_outcome(propsheet::Event::Cancel, &mut ctx);
    assert!(
        app.event(crate::MAIN, repriseapp::Event::Wake, &mut ctx)
            .quit,
        "the last window gone, the process quits"
    );
}

/// A folder's sheet left by its closed window still asks whether Read-only goes down the tree,
/// and its OK writes the answer.
#[test]
fn a_closed_windows_folder_sheet_still_asks_about_its_subfolders() {
    use repriseapp::App;
    use reprisekit::controls::{filesheet::READ_ONLY, propsheet};
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().expect("a temp dir");
    let folder = dir.path().join("T5");
    std::fs::create_dir_all(&folder).expect("mkdir");
    std::fs::write(folder.join("a.txt"), "a").expect("write");
    let mut ctx = test_ctx();
    let mut app = closed_with_sheet(dir.path(), &folder, &mut ctx);

    let ex = app.inner.as_mut().expect("the process");
    (ex.props.as_mut().expect("the sheet").sheet.open_mut()).set_check(READ_ONLY, true);
    ex.props_outcome(propsheet::Event::Ok, &mut ctx);
    assert!(
        !app.event(crate::MAIN, repriseapp::Event::Wake, &mut ctx)
            .quit
    );
    let ex = app.inner.as_mut().expect("the process");
    let Some(Dialog::AttrConfirm(a)) = ex.take_up() else {
        panic!("Confirm Attribute Changes stays up over the sheet");
    };
    ex.attrs_confirmed(a, &mut ctx);
    ex.finish_puts(&mut ctx);
    let mode = |p: &std::path::Path| std::fs::metadata(p).expect("stat").permissions().mode();
    let locked = mode(&folder.join("a.txt")) & 0o222;
    for p in [folder.join("a.txt"), folder.clone()] {
        std::fs::set_permissions(&p, PermissionsExt::from_mode(0o755)).expect("chmod back");
    }
    assert_eq!(locked, 0, "Read-only went down the tree");
    assert!(
        app.event(crate::MAIN, repriseapp::Event::Wake, &mut ctx)
            .quit,
        "OK closed the last sheet"
    );
}

#[test]
fn a_window_closed_with_a_sheet_up_stops_watching_and_listing() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let file = dir.path().join("n1.txt");
    std::fs::write(&file, "1").expect("write");
    let mut ctx = test_ctx();
    let mut app = closed_with_sheet(dir.path(), &file, &mut ctx);
    let ex = app.inner.as_mut().expect("the process");
    assert!(ex.watch.is_none(), "the folder watch is dropped");

    std::fs::write(dir.path().join("n2.txt"), "2").expect("write");
    ex.refresh(&mut ctx);
    assert!(
        ex.items.iter().all(|it| it.name != "n2.txt"),
        "the hidden view is not listed again"
    );
}
