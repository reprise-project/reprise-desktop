use super::*;
use crate::pane::Plays;

/// Open With on one entry of a multi-selection runs the program in its app scope and raises the
/// chooser on the entry the menu was built for.
#[test]
fn open_with_runs_the_program_as_its_entry_on_the_entry_the_menu_was_built_for() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("a.txt"), "1").expect("write");
    std::fs::write(dir.path().join("b.txt"), "2").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.app_index = vec![app("Editor", "editor", &["text/plain"])].into();
    for it in &mut ex.items {
        it.mime = Some("text/plain".into());
    }
    let b = ex
        .items
        .iter()
        .position(|it| it.name == "b.txt")
        .expect("b.txt is listed");
    ex.sv.selection.set = (0..ex.items.len()).collect();
    assert_eq!(
        ex.build_open_with(b, &mut Default::default(), &mut ctx)
            .len(),
        1
    );

    let reply = ex.run(Command::OpenWith(0), &mut ctx);
    let argv = reply.spawn.first().expect("the program runs");
    assert_eq!(
        argv.last(),
        Some(&dir.path().join("b.txt").into_os_string())
    );
    assert_eq!(
        reply.spawn_app.as_ref().map(|a| a.as_str()),
        Some("editor"),
        "in the program's app scope"
    );

    ex.run(Command::ChooseProgram, &mut ctx);
    match ex.dialog() {
        Some(Dialog::ChooseProgram(c)) => assert_eq!(c.path, dir.path().join("b.txt")),
        other => panic!("no chooser: {:?}", other.is_some()),
    }
    match ex.dialog() {
        Some(Dialog::ChooseProgram(c)) => {
            assert_eq!(
                c.row_icons.len(),
                c.ow.list.rows.len(),
                "one icon slot per row"
            );
            assert!(c.ow.always.enabled, "Open With leaves the box live");
        }
        other => panic!("expected the chooser, got {:?}", other.is_some()),
    }
}

/// The mime-apps lists sit on a mount that stopped answering: Open With is built at once on the
/// lists last read, no second read starts while the first is out, and its late answer is taken by
/// the next menu, which starts no read of its own.
#[test]
fn open_with_builds_on_the_last_lists_while_their_read_does_not_answer() {
    use std::sync::{Arc, RwLock};
    use std::time::{Duration, Instant};
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("a.txt"), "1").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.app_index = vec![app("Editor", "editor", &["text/plain"])].into();
    for it in &mut ex.items {
        it.mime = Some("text/plain".into());
    }
    let rows = |ex: &mut crate::Explorer, ctx: &mut Ctx| {
        ex.build_open_with(0, &mut Default::default(), ctx).len()
    };
    assert_eq!(rows(&mut ex, &mut ctx), 1);
    let first = ex.defaults.clone();

    let gate = Arc::new(RwLock::new(()));
    let held = gate.write().unwrap();
    ex.held = Some(gate.clone());
    let start = Instant::now();
    assert_eq!(rows(&mut ex, &mut ctx), 1, "the last lists stand");
    assert!(ex.defaults_read.is_some(), "the read is kept");
    assert_eq!(rows(&mut ex, &mut ctx), 1);
    assert!(start.elapsed() < Duration::from_secs(5), "a menu waited");
    assert!(Arc::ptr_eq(&first, &ex.defaults));

    let next = Arc::new(RwLock::new(()));
    let next_held = next.write().unwrap();
    ex.held = Some(next.clone());
    drop(held);
    let until = Instant::now() + Duration::from_secs(30);
    while Arc::ptr_eq(&first, &ex.defaults) {
        assert!(Instant::now() < until, "the late answer was not taken");
        rows(&mut ex, &mut ctx);
        std::thread::yield_now();
    }
    assert!(ex.defaults_read.is_none());
    drop(next_held);
}

/// The installed programs' scan has not landed (an applications folder under a home that stopped
/// answering): Open With and the chooser build at once on none, and the scan lands on a wake.
#[test]
fn open_with_builds_while_the_programs_scan_has_not_landed() {
    use std::time::{Duration, Instant};
    const HANG: Duration = Duration::from_secs(30);
    let dir = tempfile::tempdir().expect("a temp dir");
    let file = dir.path().join("a.txt");
    std::fs::write(&file, "1").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    for it in &mut ex.items {
        it.mime = Some("text/plain".into());
    }
    let (go, gate) = std::sync::mpsc::channel::<()>();
    ex.app_index = crate::AppIndex::scanning(&ctx.wake, move || {
        let _ = gate.recv_timeout(HANG);
        vec![app("Editor", "editor", &["text/plain"])]
    });
    let start = Instant::now();
    let rows = ex
        .build_open_with(0, &mut Default::default(), &mut ctx)
        .len();
    ex.choose_program_for(&file, None, &mut ctx);
    assert!(start.elapsed() < HANG / 4, "Open With waited on the scan");
    assert_eq!(rows, 0, "no program yet");
    assert!(matches!(ex.take_up(), Some(Dialog::ChooseProgram(_))));

    go.send(()).expect("release the scan");
    let until = Instant::now() + HANG;
    while ex.app_index.is_scanning() {
        assert!(Instant::now() < until, "the scan never landed");
        ex.wake(&mut ctx);
        std::thread::yield_now();
    }
    let rows = ex
        .build_open_with(0, &mut Default::default(), &mut ctx)
        .len();
    assert_eq!(rows, 1, "the scanned program is offered");
}

/// `--open-with` raises the chooser just after the window starts its scan of the programs: the
/// chooser waits for the scan and lists them.
#[test]
fn open_with_at_the_start_lists_the_installed_programs() {
    use reprisekit::controls::grouplist::Row;
    let dir = tempfile::tempdir().expect("a temp dir");
    let file = dir.path().join("a.txt");
    std::fs::write(&file, "1").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.app_index = crate::AppIndex::scanning(&ctx.wake, || {
        // A scan parses every desktop file it finds.
        std::thread::sleep(std::time::Duration::from_millis(20));
        vec![app("Editor", "editor", &["text/plain"])]
    });
    ex.choose_program_for(&file, None, &mut ctx);
    let Some(Dialog::ChooseProgram(c)) = ex.take_up() else {
        panic!("expected the chooser");
    };
    let listed = c.ow.list.rows.iter().any(|r| match r {
        Row::Item { data, .. } => data.name == "Editor",
        Row::Group(_) => false,
    });
    assert!(listed, "the chooser lists Editor");
}

/// A read of the mime-apps lists that panicked is let go: the next ask reads them again.
#[test]
fn a_read_of_the_lists_that_panicked_lets_the_next_ask_read_again() {
    use std::time::{Duration, Instant};
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let panicked = repriseapp::listjob::Job::spawn(None, || -> reprisefs::props::Defaults {
        panic!("a read that panics")
    });
    ex.defaults_read = Some(panicked);
    let until = Instant::now() + Duration::from_secs(30);
    while ex.defaults_read.is_some() {
        assert!(
            Instant::now() < until,
            "the panicked read is still waited for"
        );
        ex.defaults(&ctx);
        std::thread::yield_now();
    }
}

/// A chooser opened from the keyboard shows its cues from the start; one opened with the pointer waits for a key.
#[test]
fn a_chooser_opened_by_key_shows_its_cues() {
    use reprisekit::cues::Cues;
    let dir = tempfile::tempdir().expect("a temp dir");
    let path = dir.path().join("a.txt");
    std::fs::write(&path, "1").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let cues = |ex: &crate::Explorer| match ex.dialog() {
        Some(Dialog::ChooseProgram(c)) => c.input.cues(),
        other => panic!("expected the chooser, got {:?}", other.is_some()),
    };
    ex.choose_program_for(&path, None, &mut ctx);
    assert_eq!(cues(&ex), Cues::NONE, "opened with the pointer");
    ex.take_up();
    ex.keyed = true;
    ex.choose_program_for(&path, None, &mut ctx);
    assert_eq!(cues(&ex), Cues::ALL, "opened from the keyboard");
}

/// OK in the chooser acts on release: a press only arms it, the release over it runs the program.
#[test]
fn chooser_ok_runs_the_program_on_release() {
    use repriseapp::{Event, Mods, PointerInput};
    let dir = tempfile::tempdir().expect("a temp dir");
    let path = dir.path().join("a.txt");
    std::fs::write(&path, "1").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.app_index = vec![app("Editor", "editor", &["text/plain"])].into();
    ex.choose_program_for(&path, None, &mut ctx);
    let ok = match ex.dialog() {
        Some(Dialog::ChooseProgram(c)) => {
            c.ow.layout(&ex.dialog_text, ex.dialog_px, (0, 0), &ctx.theme.controls())
                .ok
        }
        other => panic!("expected the chooser, got {:?}", other.is_some()),
    };
    let (x, y) = (ok.x + ok.width / 2, ok.y + ok.height / 2);
    let press = Event::Pointer(PointerInput::Press {
        x,
        y,
        button: crate::BTN_LEFT,
        time: 1000,
        mods: Mods::default(),
    });
    let reply = ex.dialog_event(press, &mut ctx);
    assert!(reply.spawn.is_empty(), "the press only arms OK");
    let release = Event::Pointer(PointerInput::Release {
        x,
        y,
        button: crate::BTN_LEFT,
        mods: Mods::default(),
    });
    let reply = ex.dialog_event(release, &mut ctx);
    let argv = reply.spawn.first().expect("the release runs the program");
    assert_eq!(argv.last(), Some(&path.clone().into_os_string()));
    assert_eq!(reply.spawn_app.as_ref().map(|a| a.as_str()), Some("editor"));
    assert!(ex.dialog().is_none(), "the chooser closes");
}

#[test]
fn ok_on_a_browsed_program_runs_it_on_the_file() {
    let _guard = lock(&TRASH_ENV);
    let dir = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(dir.path());
    std::fs::write(dir.path().join("b.txt"), "").unwrap();
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.choose_program_for(&dir.path().join("b.txt"), None, &mut ctx);
    let c = match ex.take_up() {
        Some(Dialog::ChooseProgram(c)) => c,
        _ => panic!("expected the chooser"),
    };
    let mut reply = ex.choose_program_ok(*c, "/usr/bin/nano".into(), true, &mut ctx);
    let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while reply.spawn.is_empty() {
        assert!(std::time::Instant::now() < until, "the program never ran");
        std::thread::yield_now();
        reply = ex.wake(&mut ctx);
    }
    let argv = reply.spawn.first().expect("one command");
    assert_eq!(argv[0], std::ffi::OsString::from("/usr/bin/nano"));
    assert_eq!(argv[1], dir.path().join("b.txt").into_os_string());
    // The default goes out off the loop; it lands under this test's home before the lock drops.
    let list = dir.path().join("config/mimeapps.list");
    let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !std::fs::read_to_string(&list).is_ok_and(|t| t.contains("=reprise-userapp-nano")) {
        assert!(
            std::time::Instant::now() < until,
            "the default never landed"
        );
        std::thread::yield_now();
    }
}

#[test]
fn a_program_that_cannot_be_kept_says_so_before_the_file_opens() {
    let _guard = lock(&TRASH_ENV);
    let dir = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(dir.path());
    let file = dir.path().join("b.txt");
    std::fs::write(&file, "").unwrap();
    std::fs::create_dir_all(dir.path().join("config/mimeapps.list")).unwrap();
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.app_index = vec![app("Editor", "editor", &["text/plain"])].into();
    ex.choose_program_for(&file, None, &mut ctx);
    let Some(Dialog::ChooseProgram(mut c)) = ex.take_up() else {
        panic!("expected the chooser");
    };
    c.mime = Some("text/plain".into());
    let reply = ex.choose_program_ok(*c, "editor.desktop".into(), true, &mut ctx);
    assert!(reply.spawn.is_empty(), "its window would cover the box");
    ex.answer_ends();
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some());
    let Some(Dialog::Message { text, .. }) = ex.dialog() else {
        panic!("the box about the choice");
    };
    assert!(text.starts_with("Editor could not be kept"), "{text}");
    let reply = ex.dialog_outcome(reprisekit::controls::form::Event::Cancel, &mut ctx);
    let argv = reply.spawn.first().expect("the file opens all the same");
    assert_eq!(argv.last(), Some(&file.into_os_string()));
    assert!(ex.dialog().is_none());
}

#[test]
fn browse_opens_the_program_picker_over_the_chooser() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("b.txt"), "").unwrap();
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.choose_program_for(&dir.path().join("b.txt"), None, &mut ctx);
    ex.chooser_event(key_event_alt('b'), &mut ctx);
    let kids = ex.children();
    assert!(
        kids.iter()
            .any(|k| k.id == crate::dialogs::PROGRAM_BROWSE && k.modal),
        "the picker is a modal child"
    );
    assert!(
        kids.iter().any(|k| k.id == crate::dialogs::DIALOG),
        "the chooser stays up under it"
    );
}

#[test]
fn the_program_picker_has_the_plain_caption_of_a_file_dialog() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("b.txt"), "").unwrap();
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.choose_program_for(&dir.path().join("b.txt"), None, &mut ctx);
    ex.chooser_event(key_event_alt('b'), &mut ctx);
    assert_eq!(
        ex.caption(crate::dialogs::DIALOG),
        repriseapp::Caption::Help
    );
    assert_eq!(
        ex.caption(crate::dialogs::PROGRAM_BROWSE),
        repriseapp::Caption::Window
    );
}

/// Open With a program whose `Path=` folder is gone raises the box saying so once the start fails.
#[test]
fn open_with_a_program_whose_folder_is_gone_says_so() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("a.txt"), "1").expect("write");
    let gone = dir.path().join("gone");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.app_index = vec![AppEntry {
        path: Some(gone.clone()),
        ..app("Editor", "editor", &["text/plain"])
    }]
    .into();
    for it in &mut ex.items {
        it.mime = Some("text/plain".into());
    }
    ex.sv.selection.set = [0].into_iter().collect();
    ex.build_open_with(0, &mut Default::default(), &mut ctx);
    let reply = ex.run(Command::OpenWith(0), &mut ctx);
    assert!(reply.spawn.is_empty(), "Explorer starts it itself");
    assert_eq!(reply.handoffs, 1, "once its token is in");
    crate::tests::hand(&mut ex, None, &mut ctx);
    match ex.dialog() {
        Some(Dialog::Message { text, .. }) => assert!(
            text.contains("'Editor'") && text.contains(&format!("{}, isn't", gone.display())),
            "{text}"
        ),
        other => panic!("no box: {:?}", other.is_some()),
    }
}

/// A program asks as its own icon does, whatever its name, also when it got its execute bit after
/// the shortcut was made.
#[test]
fn a_document_shortcut_opens_its_file_as_the_files_icon_does() {
    use reprisefs::program::Asked;
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().expect("a temp dir");
    let real = std::fs::canonicalize(dir.path()).expect("canonical");
    std::fs::write(real.join("setup.exe"), "MZ").expect("write");
    std::fs::write(real.join("tool"), b"\x7fELF\x02\x01\x01").expect("write");
    crate::tests::program_in(&real, "Holiday.jpg");
    std::os::unix::fs::symlink(real.join("Holiday.jpg"), real.join("link")).expect("link");
    let mut ctx = test_ctx();
    for name in ["setup.exe", "tool", "Holiday.jpg", "link"] {
        let mut ex = crate::tests::test_explorer(Place::Folder(real.clone()), &mut ctx);
        let i = (ex.items.iter().position(|it| it.name == name)).expect("listed");
        ex.sv.selection.set_only(Some(i));
        ex.run(Command::CreateShortcut, &mut ctx);
        ex.finish_puts(&mut ctx);
    }
    let shortcut = |name: &str| format!("Shortcut to {name}.desktop");
    if reprisefs::apps::read_trusted(&real.join(shortcut("tool"))).is_none() {
        eprintln!("SKIPPED: {} takes no user xattrs", real.display());
        return;
    }
    let runs = std::fs::Permissions::from_mode(0o755);
    std::fs::set_permissions(real.join("tool"), runs).expect("chmod");

    for (name, asked) in [
        ("setup.exe", Asked::Typed),
        ("tool", Asked::Binary),
        ("Holiday.jpg", Asked::Script),
        ("link", Asked::Script),
    ] {
        for file in [shortcut(name), name.to_string()] {
            let mut ex = crate::tests::test_explorer(Place::Folder(real.clone()), &mut ctx);
            ex.app_index = crate::tests::opener_index();
            let i = (ex.items.iter().position(|it| it.name == file)).expect("listed");
            ex.sv.selection.set_only(Some(i));
            let reply = ex.run(Command::Open, &mut ctx);
            assert!(
                reply.spawn.is_empty() && reply.handoffs == 0,
                "{file}: nothing runs yet"
            );
            match ex.dialog() {
                Some(Dialog::Confirm(c)) => {
                    assert_eq!(c.script.as_ref().map(|s| s.1.asked), Some(asked), "{file}");
                    assert_eq!(c.paths, [real.join(name)], "{file}");
                }
                other => panic!("{file}: no box asks: {:?}", other.is_some()),
            }
        }
    }
}

/// A shortcut to a launcher the person allowed launches it, as its own icon does.
#[test]
fn a_shortcut_to_an_allowed_launcher_launches_it() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let real = std::fs::canonicalize(dir.path()).expect("canonical");
    let tool = real.join("Tool.desktop");
    let text = |exec: &str| format!("[Desktop Entry]\nType=Application\nName=T\nExec={exec}\n");
    if reprisefs::apps::write_launcher(&tool, &text("/bin/sh --go")).is_err() {
        eprintln!("SKIPPED: {} takes no user xattrs", real.display());
        return;
    }
    let exec = format!("xdg-open {}", tool.display());
    reprisefs::apps::write_launcher(&real.join("To.desktop"), &text(&exec)).expect("write");
    let mut ctx = test_ctx();
    for name in ["Tool.desktop", "To.desktop"] {
        let mut ex = crate::tests::test_explorer(Place::Folder(real.clone()), &mut ctx);
        let i = (ex.items.iter())
            .position(|it| it.path.ends_with(name))
            .expect("listed");
        ex.sv.selection.set_only(Some(i));
        let reply = ex.run(Command::Open, &mut ctx);
        assert_eq!(reply.spawn, [["/bin/sh", "--go"]], "{name}");
        assert!(ex.dialog().is_none(), "{name}: no box");
    }
}

#[test]
fn a_shortcut_to_a_folder_opens_explorer_and_one_to_another_computer_is_refused() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let real = std::fs::canonicalize(dir.path()).expect("canonical");
    // What xdg-open reads `file://x/usr` as in this folder.
    std::fs::create_dir(real.join("x")).expect("mkdir");
    std::fs::write(real.join("x/usr"), "MZ").expect("write");
    let text = |exec: &str| {
        format!(
            "[Desktop Entry]\nType=Application\nName=T\nPath={}\nExec={exec}\n",
            real.display()
        )
    };
    let folder = text(&format!("xdg-open {}", real.join("x").display()));
    if reprisefs::apps::write_launcher(&real.join("Folder.desktop"), &folder).is_err() {
        eprintln!("SKIPPED: {} takes no user xattrs", real.display());
        return;
    }
    let away = text("xdg-open file://x/usr");
    reprisefs::apps::write_launcher(&real.join("Away.desktop"), &away).expect("write");
    let mut ctx = test_ctx();
    let mut open = |name: &str| {
        let mut ex = crate::tests::test_explorer(Place::Folder(real.clone()), &mut ctx);
        let i = (ex.items.iter())
            .position(|it| it.path.ends_with(name))
            .expect("listed");
        ex.sv.selection.set_only(Some(i));
        let reply = ex.run(Command::Open, &mut ctx);
        assert_eq!(reply.handoffs, 0, "{name}");
        (reply.spawn, ex.dialog().is_some())
    };
    let explorer = reprisefs::apps::open_folder_argv(&real.join("x"));
    assert_eq!(open("Folder.desktop"), (vec![explorer], false));
    assert_eq!(open("Away.desktop"), (Vec::new(), true), "a box says why");
}

/// A picture Paint saves offers Edit, which opens it in Paint, and Set as Desktop Background;
/// a GIF offers neither, and two pictures picked offer no background.
#[test]
fn a_picture_paint_saves_edits_in_paint_and_offers_the_background() {
    let dir = tempfile::tempdir().expect("a temp dir");
    for name in ["shot.png", "older.png", "anim.gif"] {
        std::fs::write(dir.path().join(name), "x").expect("write");
    }
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let at = |ex: &Explorer, name: &str| {
        (ex.items.iter())
            .position(|it| it.name == name)
            .expect("listed")
    };
    let (shot, gif) = (at(&ex, "shot.png"), at(&ex, "anim.gif"));
    ex.sv.selection.set_only(Some(shot));
    assert!(ex.offers_edit(shot));
    assert!(ex.offers_background(shot));
    let reply = ex.run(Command::Edit, &mut ctx);
    assert_eq!(
        reply.spawn,
        [reprisefs::program::paint_argv(&dir.path().join("shot.png"))]
    );
    assert_eq!(
        reply.spawn_app.as_ref().map(|a| a.as_str()),
        Some("reprise-paint")
    );
    ex.sv.selection.set_only(Some(gif));
    assert!(!ex.offers_edit(gif), "Paint does not save a GIF");
    assert!(!ex.offers_background(gif), "nor does the desktop show one");
    ex.sv.selection.set = [shot, at(&ex, "older.png")].into_iter().collect();
    assert!(!ex.offers_background(shot), "one picture at a time");
}

/// Rotate is offered on local pictures with a JPEG among them; one Undo turns every JPEG back, and
/// a box names the picture left as it was.
#[test]
fn rotate_turns_the_picked_jpegs_and_names_the_other_picture() {
    // Up to the first scan, all that a turn reads.
    let jpeg = [0xff, 0xd8, 0xff, 0xda, 0, 2];
    let dir = tempfile::tempdir().expect("a temp dir");
    for name in ["a.jpe", "b.jpg"] {
        std::fs::write(dir.path().join(name), jpeg).expect("write");
    }
    std::fs::write(dir.path().join("c.svg"), "x").expect("write");
    std::fs::write(dir.path().join("d.txt"), "x").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    for it in &mut ex.items {
        it.mime = match it.name.as_str() {
            "a.jpe" | "b.jpg" => Some("image/jpeg".into()),
            "c.svg" => Some("image/svg+xml".into()),
            _ => None,
        };
    }
    let at = |name: &str| (ex.items.iter().position(|it| it.name == name)).expect("listed");
    let [a, b, svg, txt] = ["a.jpe", "b.jpg", "c.svg", "d.txt"].map(at);
    for (picked, offered) in [
        (vec![a], true),
        (vec![a, b, svg], true),
        (vec![svg], false),
        (vec![a, txt], false),
    ] {
        ex.sv.selection.set = picked.iter().copied().collect();
        assert_eq!(ex.offers_rotate(), offered, "{picked:?}");
    }
    ex.sv.selection.set = [a, b, svg].into_iter().collect();
    ex.run(Command::Rotate(true), &mut ctx);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| {
        ex.undo == Some(reprisefs::undo::Label::Rotate) && ex.dialog().is_some()
    });
    let facing = |name: &str| {
        let bytes = std::fs::read(dir.path().join(name)).expect("read");
        reprisefs::orient::jpeg_exif(&bytes).and_then(reprisefs::orient::exif_facing)
    };
    let cw = Some(reprisefs::orient::Orient::CW);
    assert_eq!((facing("a.jpe"), facing("b.jpg")), (cw, cw));
    match ex.dialog() {
        Some(Dialog::Message { title, text, .. }) => assert_eq!(
            (title.as_str(), &**text),
            (
                "Error Rotating Pictures",
                "1 picture was not rotated:\n\nc.svg: The file holds no JPEG or PNG picture"
            )
        ),
        other => panic!("no box: {:?}", other.is_some()),
    }
    ex.event(crate::DIALOG, repriseapp::Event::CloseRequest, &mut ctx);
    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);
    let upright = Some(reprisefs::orient::Orient::UPRIGHT);
    assert_eq!((facing("a.jpe"), facing("b.jpg")), (upright, upright));
}

/// Ctrl+Z before a Rotate ends takes that Rotate back, not the action before it; after one that
/// turned nothing it takes back nothing.
#[test]
fn undo_during_a_rotate_waits_for_it_and_takes_it_back() {
    let jpeg = [0xff, 0xd8, 0xff, 0xda, 0, 2];
    let dir = tempfile::tempdir().expect("a temp dir");
    let [old, a] = ["old.jpg", "a.jpg"].map(|n| dir.path().join(n));
    std::fs::write(&a, jpeg).expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.items[0].mime = Some("image/jpeg".into());
    ex.sv.selection.set_only(Some(0));
    ex.undos.push(reprisefs::undo::Undoable::Rename {
        from: old.clone(),
        to: a.clone(),
        id: reprisefs::undo::file_id(&a),
    });
    ex.sync_undo();
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::Rename));

    ex.run(Command::Rotate(true), &mut ctx);
    assert_eq!((ex.undo, ex.undo_entry), (None, None), "the row greys");
    ex.run(Command::Undo, &mut ctx);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| {
        ex.undo == Some(reprisefs::undo::Label::Rename)
            && ex.redo == Some(reprisefs::undo::Label::Rotate)
    });
    let bytes = std::fs::read(&a).expect("still at its name");
    assert_eq!(
        reprisefs::orient::jpeg_exif(&bytes).and_then(reprisefs::orient::exif_facing),
        Some(reprisefs::orient::Orient::UPRIGHT)
    );

    std::fs::write(&a, "no picture").expect("write");
    ex.run(Command::Rotate(true), &mut ctx);
    ex.run(Command::Undo, &mut ctx);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some() && !ex.busy());
    assert!(a.exists() && !old.exists(), "the rename stays");
}

/// An explorer on a folder with a.jpg, renamed from old.jpg as its history's one entry, and b.jpg,
/// no picture.
fn renamed_picture(dir: &Path, ctx: &mut Ctx) -> Explorer {
    let [old, a, b] = ["old.jpg", "a.jpg", "b.jpg"].map(|n| dir.join(n));
    std::fs::write(&a, [0xff, 0xd8, 0xff, 0xda, 0, 2]).expect("write");
    std::fs::write(&b, "no picture").expect("write");
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.to_path_buf()), ctx);
    for it in &mut ex.items {
        it.mime = Some("image/jpeg".into());
    }
    ex.undos.push(reprisefs::undo::Undoable::Rename {
        from: old,
        id: reprisefs::undo::file_id(&a),
        to: a,
    });
    ex.sync_undo();
    ex
}

fn rotate_one(ex: &mut Explorer, name: &str, ctx: &mut Ctx) {
    let i = (ex.items.iter().position(|it| it.name == name)).expect("listed");
    ex.sv.selection.set_only(Some(i));
    ex.run(Command::Rotate(true), ctx);
}

#[test]
fn cancel_drops_the_undo_waiting_for_a_rotate() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let mut ex = renamed_picture(dir.path(), &mut ctx);
    let gone = dir.path().join("gone.txt");
    std::fs::write(&gone, "text").expect("write");
    let plan = vec![(gone, reprisefs::bincap::Plan::Erase)];
    let erase = crate::removing::PendingRemoval::delete(plan, None, String::new());
    ex.remove(erase, &ctx);
    rotate_one(&mut ex, "a.jpg", &mut ctx);
    ex.run(Command::Undo, &mut ctx);
    assert_eq!(ex.after_rotate, Some(false));
    ex.cancel_removals();
    assert_eq!(ex.after_rotate, None);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| !ex.busy());
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::Rename));
    assert!(dir.path().join("a.jpg").exists(), "the rename stays");
}

#[test]
fn undo_waits_past_a_rotate_that_turned_nothing_for_the_one_queued() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let mut ex = renamed_picture(dir.path(), &mut ctx);
    rotate_one(&mut ex, "b.jpg", &mut ctx);
    rotate_one(&mut ex, "a.jpg", &mut ctx);
    ex.run(Command::Undo, &mut ctx);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| {
        ex.undo == Some(reprisefs::undo::Label::Rename)
            && ex.redo == Some(reprisefs::undo::Label::Rotate)
    });
}

/// While one window rotates, a second one's Undo says so and leaves the action before it; the
/// Rotate's end, a Cancel and a close midway each let the second window's Undo in again.
#[test]
fn a_rotate_in_another_window_holds_undo_off_until_it_ends_is_cancelled_or_its_window_closes() {
    use reprisefs::undo::{Label, SharedUndo};
    enum Then {
        Ends,
        Cancel,
        Close,
    }
    for (then, left) in [
        (Then::Ends, &[Label::Rotate][..]),
        // It may have turned the picture already.
        (Then::Cancel, &[Label::Rename, Label::Rotate]),
        (Then::Close, &[Label::Rotate]),
    ] {
        let [dir, home] = [(); 2].map(|()| tempfile::tempdir().expect("a temp dir"));
        let history = SharedUndo::at(home.path().join("reprise-undo"));
        let (mut ctx, mut other_ctx) = (test_ctx(), test_ctx());
        let mut ex = renamed_picture(dir.path(), &mut ctx);
        let place = Place::Folder(dir.path().to_path_buf());
        let mut other = crate::tests::test_explorer(place, &mut other_ctx);
        ex.undos
            .take()
            .expect("its entry")
            .0
            .steps()
            .iter()
            .for_each(|u| history.push(u.clone()));
        (ex.undos, other.undos) = (history.clone(), history.clone());
        other.sync_undo();
        assert_eq!(other.undo, Some(Label::Rename));

        let gone = dir.path().join("gone.txt");
        std::fs::write(&gone, "text").expect("write");
        let plan = vec![(gone, reprisefs::bincap::Plan::Erase)];
        ex.remove(
            crate::removing::PendingRemoval::delete(plan, None, String::new()),
            &ctx,
        );
        rotate_one(&mut ex, "a.jpg", &mut ctx);
        assert_eq!(history.held(), None, "it has not started");
        crate::tests::wake_until(&mut ex, &mut ctx, |_| history.held().is_some());
        let entry = history.head().expect("the rename").0;
        other.sync_undo();
        assert_eq!(
            (other.undo, other.undo_entry),
            (None, None),
            "the row greys"
        );
        other.run(Command::Undo, &mut other_ctx);
        assert!(other.dialog().is_some(), "a box says why");
        assert!(dir.path().join("a.jpg").exists(), "the rename stays");
        other.undo_with(entry, true, &mut other_ctx);
        crate::tests::wake_until(&mut other, &mut other_ctx, |ex| {
            ex.dialogs.len() == 2 && !ex.busy()
        });

        match then {
            Then::Ends => {}
            Then::Cancel => ex.cancel_removals(),
            Then::Close => drop(ex.close(&mut ctx)),
        }
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| !ex.busy());
        assert_eq!(history.held(), None);
        let label = history.label().expect("an entry");
        assert!(left.contains(&label), "{label:?}");
    }
}

/// Set as Desktop Background writes the picture into the config off the loop; a config it cannot
/// write raises a box.
#[test]
fn set_as_background_writes_the_config_and_a_failure_says_so() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("shot.png"), "x").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.sv.selection.set_only(Some(0));
    let config = dir.path().join("reprise.toml");
    ex.set_background_in(config.clone(), &mut ctx);
    let written = std::fs::read_to_string(&config).expect("the config is written");
    assert!(written.contains("shot.png"), "{written}");
    assert!(ex.dialog().is_none());
    let blocked = dir.path().join("shot.png").join("reprise.toml");
    ex.set_background_in(blocked, &mut ctx);
    match ex.dialog() {
        Some(Dialog::Message { title, .. }) => {
            assert_eq!(title, "Error Setting Desktop Background")
        }
        other => panic!("no box: {:?}", other.is_some()),
    }
}

/// A Set as Desktop Background held on the config's lock past its deadline says the change may
/// still be made, and makes it once the lock is let go.
#[test]
fn set_as_background_held_on_the_config_lock_says_it_may_still_change() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("shot.png"), "x").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.action_deadline = std::time::Duration::from_millis(20);
    ex.held = Some(std::sync::Arc::new(std::sync::RwLock::new(())));
    ex.sv.selection.set_only(Some(0));
    let config = dir.path().join("reprise.toml");
    let lock_path = dir.path().join(".reprise.toml.lock");
    let lock = std::fs::File::create(&lock_path).expect("lock file");
    lock.lock().expect("lock");
    ex.set_background_in(config.clone(), &mut ctx);
    // The deadline is checked on the wakes below; the work must be past its change by then.
    wait_for_flock_waiter(&lock_path);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some());
    match ex.dialog() {
        Some(Dialog::Message { text, .. }) => assert_eq!(
            text,
            "The location is not responding. The change may still be made once it answers."
        ),
        other => panic!("no box: {:?}", other.is_some()),
    }
    lock.unlock().expect("unlock");
    let end = std::time::Instant::now() + crate::LIST_WAIT;
    while !std::fs::read_to_string(&config).is_ok_and(|t| t.contains("shot.png")) {
        assert!(std::time::Instant::now() < end, "the config is written");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// Waits until a thread blocks on the `flock` of `lock`: `/proc/locks` lists a blocked request
/// as `-> FLOCK ...` with the file's `major:minor:inode`.
fn wait_for_flock_waiter(lock: &Path) {
    use std::os::unix::fs::MetadataExt;
    let inode = format!(":{}", std::fs::metadata(lock).expect("the lock file").ino());
    let end = std::time::Instant::now() + crate::LIST_WAIT;
    loop {
        let locks = std::fs::read_to_string("/proc/locks").expect("/proc/locks");
        let waits = |l: &str| {
            let mut fields = l.split_whitespace();
            fields.nth(1) == Some("->") && fields.any(|f| f.ends_with(&inode))
        };
        if locks.lines().any(waits) {
            return;
        }
        assert!(
            std::time::Instant::now() < end,
            "the work waits on the config lock"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// Edit opens each picked file in its own editor and leaves out a file with none: a GIF picked
/// with a PNG and a text file reaches neither Paint nor the text editor.
#[test]
fn edit_leaves_out_a_picked_file_without_an_editor() {
    let dir = tempfile::tempdir().expect("a temp dir");
    for name in ["shot.png", "notes.txt", "anim.gif"] {
        std::fs::write(dir.path().join(name), "x").expect("write");
    }
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.app_index = vec![app("Editor", "editor", &["text/plain"])].into();
    for it in &mut ex.items {
        let mime = match it.name.as_str() {
            "shot.png" => "image/png",
            "notes.txt" => "text/plain",
            _ => "image/gif",
        };
        it.mime = Some(mime.into());
    }
    let shot = (ex.items.iter())
        .position(|it| it.name == "shot.png")
        .expect("listed");
    ex.sv.selection.set = (0..ex.items.len()).collect();
    assert!(ex.offers_edit(shot));
    let reply = ex.run(Command::Edit, &mut ctx);
    let mut opened: Vec<_> = (reply.spawn.iter())
        .chain(reply.spawn_each.iter().map(|(argv, ..)| argv))
        .filter_map(|argv| argv.last().cloned())
        .collect();
    opened.sort();
    assert_eq!(
        opened,
        [
            dir.path().join("notes.txt").into_os_string(),
            dir.path().join("shot.png").into_os_string(),
        ]
    );
    assert!(ex.dialog().is_none(), "no chooser for the GIF");
}

#[test]
fn a_chooser_held_short_by_the_work_area_keeps_ok_and_cancel_inside() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("b.txt"), "").unwrap();
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.choose_program_for(&dir.path().join("b.txt"), None, &mut ctx);
    let (_, h) = reprisekit::controls::openwith::client(&ex.forms.controls());
    ctx.size.1 = h - 41;
    ex.chooser_event(repriseapp::Event::Resized, &mut ctx);
    let Some(Dialog::ChooseProgram(cp)) = ex.dialog() else {
        panic!("no chooser");
    };
    let lay = (cp.ow).layout(
        &ex.dialog_text,
        ex.forms.fonts.size_px,
        (0, 0),
        &ex.forms.controls(),
    );
    for (r, what) in [
        (lay.ok, "OK"),
        (lay.cancel, "Cancel"),
        (lay.check, "the box"),
    ] {
        assert!(r.bottom() <= h - 41, "{what} ends inside the client: {r:?}");
    }
}

/// A music folder of three songs, a playlist and a text file, with each one's type set.
fn music_folder(ctx: &mut Ctx) -> (tempfile::TempDir, Explorer) {
    let dir = tempfile::tempdir().expect("a temp dir");
    for name in ["b.ogg", "a10.mp3", "a9.mp3", "list.m3u", "notes.txt"] {
        std::fs::write(dir.path().join(name), "x").expect("write");
    }
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), ctx);
    for it in &mut ex.items {
        let mime = match it.name.rsplit('.').next() {
            Some("ogg") => "audio/ogg",
            Some("mp3") => "audio/mpeg",
            Some("m3u") => "audio/x-mpegurl",
            _ => "text/plain",
        };
        it.mime = Some(mime.into());
    }
    ex.roots.music = vec![dir.path().to_path_buf()];
    ex.pane_key = None;
    ex.refresh_chrome(ctx);
    (dir, ex)
}

#[test]
fn play_all_starts_the_player_once_on_the_folders_songs_in_the_shown_order() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = music_folder(&mut ctx);
    ex.sv.sort = Some((0, false));
    ex.resort();
    assert_eq!(ex.taskpane.sections[0].title, "Music Tasks");
    assert_eq!(ex.pane_cmds[0], [Command::PlayAll]);
    assert!(
        (ex.cmdbar_acts.iter()).any(|a| a.run == Command::PlayAll),
        "the command bar's Play all"
    );
    let mut player = app("Player", "player", &["audio/ogg", "audio/mpeg"]);
    player.exec_line = "/bin/sh --enqueue %U".into();
    ex.app_index = vec![player].into();
    let reply = ex.run(Command::PlayAll, &mut ctx);
    assert_eq!(reply.spawn.len(), 1, "one start");
    let uri = |name: &str| format!("file://{}", dir.path().join(name).display());
    let argv: Vec<String> = (reply.spawn[0].iter())
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        argv[1..],
        std::iter::once("--enqueue".to_string())
            .chain(["b.ogg", "a10.mp3", "a9.mp3"].map(uri))
            .collect::<Vec<_>>()
    );
    assert_eq!(reply.spawn_app.as_ref().map(|a| a.as_str()), Some("player"));
}

#[test]
fn the_desktops_play_and_add_to_playlist_hand_the_player_every_song_in_their_order() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = music_folder(&mut ctx);
    let mut player = app("Player", "vlc", &["audio/mpeg"]);
    player.exec_line = "/bin/sh %U".into();
    ex.app_index = vec![player].into();
    let songs = ["a9.mp3", "a10.mp3"].map(|n| dir.path().join(n));
    let uris = songs.each_ref().map(|p| format!("file://{}", p.display()));
    for (enqueue, switches) in [
        (false, &[][..]),
        (true, &["--one-instance", "--playlist-enqueue"]),
    ] {
        let reply = ex.play_paths(songs.to_vec(), enqueue, &mut ctx);
        assert_eq!(reply.spawn.len(), 1, "one start");
        let argv: Vec<_> = (reply.spawn[0][1..].iter())
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let want: Vec<_> = (switches.iter().map(|s| s.to_string()))
            .chain(uris.clone())
            .collect();
        assert_eq!(argv, want);
    }

    ex.alone = true;
    let reply = ex.play_paths(songs.to_vec(), false, &mut ctx);
    assert_eq!(
        (reply.spawn.len(), reply.handoffs),
        (0, 1),
        "started before Explorer quits"
    );

    ex.app_index = Vec::new().into();
    ex.play_paths(songs.to_vec(), true, &mut ctx);
    assert!(
        matches!(ex.dialog(), Some(Dialog::Message { title, text, .. })
            if title == "Add to Playlist" && text.starts_with("No installed program plays"))
    );
}

#[test]
fn a_music_folder_without_songs_greys_play_all_and_leaves_it_off_the_command_bar() {
    let mut ctx = test_ctx();
    let (_dir, mut ex) = music_folder(&mut ctx);
    ex.items
        .retain(|it| !it.name.ends_with(".ogg") && !it.name.ends_with(".mp3"));
    ex.pane_key = None;
    ex.refresh_chrome(&mut ctx);
    assert_eq!(ex.taskpane.sections[0].title, "Music Tasks");
    let reprisekit::controls::taskpane::Body::Links(rows) = &ex.taskpane.sections[0].body else {
        panic!("links");
    };
    assert!(!rows[0].enabled, "greyed");
    assert!(!(ex.cmdbar_acts.iter()).any(|a| a.run == Command::PlayAll));
    assert!(ex.run(Command::PlayAll, &mut ctx).spawn.is_empty());
}

#[test]
fn a_player_that_takes_no_playlist_plays_only_the_first_song() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = music_folder(&mut ctx);
    let mut player = app("Player", "player", &["audio/ogg", "audio/mpeg"]);
    player.exec_line = "/bin/sh %f".into();
    ex.app_index = vec![player].into();
    let reply = ex.run(Command::PlayAll, &mut ctx);
    assert_eq!(reply.spawn.len(), 1, "one start");
    assert_eq!(
        reply.spawn[0].last().map(PathBuf::from),
        Some(dir.path().join("a9.mp3"))
    );
}

#[test]
fn a_player_whose_command_takes_no_file_starts_bare() {
    let mut ctx = test_ctx();
    let (_dir, mut ex) = music_folder(&mut ctx);
    let mut player = app("Player", "player", &["audio/ogg", "audio/mpeg"]);
    player.exec_line = "/bin/sh --library".into();
    ex.app_index = vec![player].into();
    let reply = ex.run(Command::PlayAll, &mut ctx);
    assert_eq!(reply.spawn.len(), 1, "one start");
    let argv: Vec<String> = (reply.spawn[0].iter())
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    assert_eq!(argv[1..], ["--library"]);
}

/// The arguments after the program of `argv`.
fn args(argv: &[std::ffi::OsString]) -> Vec<String> {
    (argv.iter().skip(1))
        .map(|a| a.to_string_lossy().into_owned())
        .collect()
}

#[test]
fn a_player_that_takes_many_files_gets_the_songs_themselves_though_it_takes_playlists() {
    let mut player = app("Player", "player", &["audio/mpeg", "audio/x-mpegurl"]);
    player.exec_line = "/bin/sh --enqueue %U".into();
    let plan = apps::launch_plan(&player, &repriseconf::current().terminal).expect("a plan");
    let songs = [PathBuf::from("/m/01 a.mp3"), PathBuf::from("/m/02 b.mp3")];
    let argvs = crate::fileops::play_argvs(&player, &plan, &songs, || panic!("no playlist"))
        .expect("not refused");
    let [argv] = &argvs[..] else {
        panic!("one start: {argvs:?}");
    };
    assert_eq!(
        args(argv),
        ["--enqueue", "file:///m/01%20a.mp3", "file:///m/02%20b.mp3"]
    );
}

#[test]
fn rhythmbox_by_its_id_or_its_program_gets_the_songs_last_first() {
    let mut player = app("Player", "player", &["audio/mpeg", "audio/x-mpegurl"]);
    player.exec_line = "/bin/sh %U".into();
    let plan = apps::launch_plan(&player, &repriseconf::current().terminal).expect("a plan");
    let songs = [PathBuf::from("/m/01 a.mp3"), PathBuf::from("/m/02 b.mp3")];
    let mut by_id = player.clone();
    by_id.id =
        reprisefs::apps::DesktopId::from_file_name("org.gnome.Rhythmbox3.desktop").expect("an id");
    let mut by_program = player.clone();
    by_program.exec_line = "/usr/bin/rhythmbox %U".into();
    let mut by_snap = player.clone();
    by_snap.exec_line = "env BAMF_DESKTOP_FILE_HINT=/var/lib/snapd/desktop/applications/rhythmbox_rhythmbox.desktop /snap/bin/rhythmbox %U".into();
    for rhythmbox in [by_id, by_program, by_snap] {
        let argvs = crate::fileops::play_argvs(&rhythmbox, &plan, &songs, || panic!("no list"))
            .expect("not refused");
        assert_eq!(
            args(&argvs[0]),
            ["file:///m/02%20b.mp3", "file:///m/01%20a.mp3"],
            "{}: last first, so it plays the first",
            rhythmbox.exec_line
        );
    }
}

/// A Music folder of albums: each folder's songs in natural order, a folder's subfolders where
/// their names fall, hidden folders and other files left out.
fn albums(ctx: &mut Ctx, files: &[&str]) -> (tempfile::TempDir, Explorer) {
    let dir = tempfile::tempdir().expect("a temp dir");
    for name in files {
        let path = dir.path().join(name);
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("mkdir");
        std::fs::write(path, "x").expect("write");
    }
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), ctx);
    ex.globs = std::sync::Arc::new(reprisefs::apps::MimeDb::parse([
        "50:audio/mpeg:*.mp3\n50:audio/ogg:*.ogg\n50:text/plain:*.txt\n",
    ]));
    // A user-dirs read that missed the window's start would put the session's roots back at the
    // next listing.
    crate::tests::wake_until(&mut ex, ctx, |_| crate::place::user_dirs_landed());
    ex.land_specials();
    ex.roots.music = vec![dir.path().to_path_buf()];
    ex.read_playable_below(ctx);
    read_below(&mut ex, ctx);
    (dir, ex)
}

/// Lands every read [`Explorer::read_playable_below`] started.
fn read_below(ex: &mut Explorer, ctx: &mut Ctx) {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !ex.reads.is_empty() && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(5));
        ex.take_reads(ctx);
    }
    assert!(ex.reads.is_empty(), "the songs below were read");
}

#[test]
fn play_all_in_a_music_folder_of_albums_plays_the_songs_below_by_path() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = albums(
        &mut ctx,
        &[
            "Album 10/01 Last.mp3",
            "Album 2/02 Second.mp3",
            "Album 2/01 First.mp3",
            "Album 2/notes.txt",
            "Album 2/Disc 1/01 Third.ogg",
            "Album 2/.hidden/01 Hidden.mp3",
            ".cache/01 Cached.mp3",
        ],
    );
    let reprisekit::controls::taskpane::Body::Links(rows) = &ex.taskpane.sections[0].body else {
        panic!("links");
    };
    assert!(rows[0].enabled, "Play all is live");
    assert!(
        (ex.cmdbar_acts.iter()).any(|a| a.run == Command::PlayAll),
        "the command bar's Play all"
    );
    let mut player = app("Player", "player", &["audio/ogg", "audio/mpeg"]);
    player.exec_line = "/bin/sh %F".into();
    ex.app_index = vec![player].into();
    let reply = ex.run(Command::PlayAll, &mut ctx);
    let played: Vec<_> = (reply.spawn.iter().flatten().skip(1))
        .map(PathBuf::from)
        .collect();
    let expected = [
        "Album 2/01 First.mp3",
        "Album 2/02 Second.mp3",
        "Album 2/Disc 1/01 Third.ogg",
        "Album 10/01 Last.mp3",
    ]
    .map(|name| dir.path().join(name));
    assert_eq!(played, expected);
}

#[test]
fn a_videos_folder_of_folders_plays_the_videos_below() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = albums(&mut ctx, &["Trip/01.mp4", "Trip/02 Song.mp3"]);
    ex.globs = std::sync::Arc::new(reprisefs::apps::MimeDb::parse([
        "50:audio/mpeg:*.mp3\n50:video/mp4:*.mp4\n",
    ]));
    ex.roots.videos = std::mem::take(&mut ex.roots.music);
    ex.read_playable_below(&mut ctx);
    read_below(&mut ex, &mut ctx);
    assert_eq!(
        ex.playable_below_here(),
        Some(("video/mp4", &[dir.path().join("Trip/01.mp4")][..]))
    );
}

#[test]
fn a_music_folder_with_no_songs_below_either_greys_play_all() {
    let mut ctx = test_ctx();
    let (_dir, mut ex) = albums(
        &mut ctx,
        &["Album/notes.txt", "Album/.hidden/01 Hidden.mp3"],
    );
    let reprisekit::controls::taskpane::Body::Links(rows) = &ex.taskpane.sections[0].body else {
        panic!("links");
    };
    assert!(!rows[0].enabled, "greyed");
    assert!(ex.run(Command::PlayAll, &mut ctx).spawn.is_empty());
}

#[test]
fn a_relist_keeps_the_songs_below_only_while_the_subfolders_stand() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = albums(&mut ctx, &["Album/01 First.mp3"]);
    assert!(ex.playable_below_here().is_some(), "the album's song");
    ex.read_playable_below(&mut ctx);
    assert!(
        ex.reads.is_empty(),
        "the same subfolders are not walked again"
    );
    assert!(ex.playable_below_here().is_some(), "and keep their songs");

    std::fs::remove_dir_all(dir.path().join("Album")).expect("rm");
    ex.items.retain(|it| !it.is_folder());
    ex.read_playable_below(&mut ctx);
    assert_eq!(ex.playable_below_here(), None, "the removed album's song");
    assert!(ex.run(Command::PlayAll, &mut ctx).spawn.is_empty());
}

#[test]
fn f5_walks_again_for_a_song_added_two_folders_down() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = albums(&mut ctx, &["Artist/Album/01 First.mp3"]);
    std::fs::write(dir.path().join("Artist/Album/02 Second.mp3"), "x").expect("write");
    ex.run(Command::Refresh, &mut ctx);
    let expected =
        ["01 First.mp3", "02 Second.mp3"].map(|n| dir.path().join("Artist/Album").join(n));
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| {
        ex.playable_below_here() == Some(("audio/mpeg", &expected[..]))
    });
}

#[test]
fn a_walk_a_newer_listing_superseded_lands_nothing() {
    let mut ctx = test_ctx();
    let (first, mut ex) = albums(&mut ctx, &["Album/01 First.mp3"]);
    let (second, other) = albums(&mut ctx, &["Album/02 Second.mp3"]);
    ex.playable_below = Default::default();
    ex.read_playable_below(&mut ctx);
    ex.place = other.place.clone();
    ex.items = other.items.clone();
    ex.roots.music = vec![first.path().to_path_buf(), second.path().to_path_buf()];
    ex.read_playable_below(&mut ctx);
    let reads = std::mem::take(&mut ex.reads);
    assert_eq!(reads.len(), 2, "two walks");
    let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let mut done: Vec<_> = reads.iter().map(|_| None).collect();
    while done.iter().any(Option::is_none) {
        assert!(std::time::Instant::now() < until, "the walks end");
        for (read, slot) in reads.iter().zip(&mut done) {
            if slot.is_none() {
                *slot = read.take();
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    for land in done.into_iter().rev().flatten() {
        land(&mut ex, &mut ctx);
    }
    let expected = [second.path().join("Album/02 Second.mp3")];
    assert_eq!(
        ex.playable_below_here(),
        Some(("audio/mpeg", &expected[..])),
        "the second folder's song, though the first walk landed last"
    );
}

#[test]
fn songs_below_leave_out_links_to_folders() {
    let (dir, elsewhere) = (
        tempfile::tempdir().expect("a temp dir"),
        tempfile::tempdir().expect("a temp dir"),
    );
    std::fs::create_dir(dir.path().join("Album")).expect("mkdir");
    std::fs::write(dir.path().join("Album/01.mp3"), "x").expect("write");
    std::fs::write(elsewhere.path().join("02.mp3"), "x").expect("write");
    std::os::unix::fs::symlink(elsewhere.path(), dir.path().join("Linked")).expect("link");
    let globs = reprisefs::apps::MimeDb::parse(["50:audio/mpeg:*.mp3\n"]);
    let below = crate::fileops::playable_below(Plays::Songs, dir.path(), &globs, &|| false);
    assert!(!below.more && below.unread.is_none());
    let (_, songs) = below.files.expect("songs");
    assert_eq!(songs, [dir.path().join("Album/01.mp3")]);
}

#[test]
fn songs_below_stop_at_their_caps_keeping_the_first_by_name() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let album = dir.path().join("Album");
    std::fs::create_dir(&album).expect("mkdir");
    for n in 0..crate::fileops::PLAYED_BELOW {
        std::fs::write(album.join(format!("{n}.mp3")), "x").expect("write");
    }
    std::fs::write(album.join("z cover.jpg"), "x").expect("write");
    let globs = reprisefs::apps::MimeDb::parse(["50:audio/mpeg:*.mp3\n"]);
    let below = || crate::fileops::playable_below(Plays::Songs, dir.path(), &globs, &|| false);
    assert!(!below().more, "every song is taken");
    std::fs::write(album.join("1000.mp3"), "x").expect("write");
    assert!(below().more, "one is left out");
    let (mime, songs) = below().files.expect("songs");
    assert_eq!(mime, "audio/mpeg");
    assert_eq!(songs.len(), crate::fileops::PLAYED_BELOW);
    assert_eq!(songs.last(), Some(&album.join("999.mp3")));

    let notes = dir.path().join("Notes");
    std::fs::remove_dir_all(&album).expect("rm");
    std::fs::create_dir(&notes).expect("mkdir");
    std::fs::write(notes.join("0.mp3"), "x").expect("write");
    std::fs::write(notes.join("z.mp3"), "x").expect("write");
    for n in 0..crate::fileops::ENTRIES_BELOW {
        std::fs::File::create(notes.join(format!("n{n}.txt"))).expect("write");
    }
    assert!(below().more, "z.mp3 may be a song");
    let (_, songs) = below().files.expect("songs");
    assert_eq!(
        songs,
        [notes.join("0.mp3")],
        "the entries read stop before z.mp3"
    );
}

/// Play Songs and Add to Playlist on a folder that plays nothing or not all of it say why.
#[test]
fn a_folder_that_does_not_play_whole_says_why() {
    use std::os::unix::fs::PermissionsExt;
    let mut ctx = test_ctx();
    let files = [
        "Shut/a.mp3",
        "Holds/Shut/a.mp3",
        "Notes/a.txt",
        "Deep/z.mp3",
    ];
    let (dir, mut ex) = albums(&mut ctx, &files);
    let mut player = app("Audacious", "audacious", &["audio/mpeg"]);
    player.exec_line = "/bin/sh %F".into();
    ex.app_index = vec![player].into();
    let mut said = |ex: &mut Explorer, folder: &str, run: Command| {
        menu_rows(ex, &[folder], &mut ctx);
        let reply = ex.run(run, &mut ctx);
        let text = match ex.dialog() {
            Some(Dialog::Message { text, .. }) => Some(text.to_string()),
            None => None,
            _ => panic!("a message"),
        };
        let reply = match text.is_some() {
            true => {
                assert!(reply.spawn.is_empty(), "no player's window over the box");
                ex.event(ex.dialog_win(), enter(), &mut ctx)
            }
            false => reply,
        };
        (reply.spawn.first().map_or(0, |argv| args(argv).len()), text)
    };
    let shut = |mode| {
        for at in ["Shut", "Holds/Shut"] {
            let mode = std::fs::Permissions::from_mode(mode);
            std::fs::set_permissions(dir.path().join(at), mode).expect("chmod");
        }
    };
    shut(0o000);
    if std::fs::read_dir(dir.path().join("Shut")).is_err() {
        for folder in ["Shut", "Holds"] {
            assert_eq!(
                said(&mut ex, folder, Command::PlaySelection),
                (0, Some("Cannot read 'Shut': Access is denied".into())),
                "{folder}"
            );
        }
        let song = dir.path().join("Holds/0.mp3");
        std::fs::File::create(&song).expect("write");
        for (run, count, says) in [
            (
                Command::PlaySelection,
                1,
                "The songs in 'Shut' do not play, as the folder cannot be read: Access is denied",
            ),
            (
                Command::AddToPlaylist,
                2,
                "The songs in 'Shut' are not added to the playlist, as the folder cannot be \
                 read: Access is denied",
            ),
        ] {
            assert_eq!(said(&mut ex, "Holds", run), (count, Some(says.into())));
        }
    }
    shut(0o755);
    assert_eq!(
        said(&mut ex, "Notes", Command::PlaySelection),
        (0, Some("There are no songs in 'Notes'.".into()))
    );

    let deep = dir.path().join("Deep");
    for n in 0..crate::fileops::ENTRIES_BELOW {
        std::fs::File::create(deep.join(format!("n{n}.txt"))).expect("write");
    }
    assert_eq!(
        said(&mut ex, "Deep", Command::PlaySelection),
        (
            0,
            Some(
                "There are no songs among the first 20,000 items in 'Deep'. Open a folder in it, \
                 and play the songs there."
                    .into()
            )
        )
    );

    let most = crate::fileops::PLAYED_BELOW;
    for n in 0..=most {
        std::fs::File::create(dir.path().join(format!("Holds/{n}.mp3"))).expect("write");
    }
    for (run, count, says) in [
        (
            Command::PlaySelection,
            most,
            "'Holds' is too large to play whole. Only the first 1,000 songs play.",
        ),
        (
            Command::AddToPlaylist,
            most + 1,
            "'Holds' is too large to add whole. Only the first 1,000 songs are added to the \
             playlist.",
        ),
    ] {
        assert_eq!(said(&mut ex, "Holds", run), (count, Some(says.into())));
    }
}

/// Add to Playlist on a folder shows for the player of MP3s: where its first song's own cannot be
/// handed files, the box names that one.
#[test]
fn a_player_without_a_playlist_to_add_to_is_named() {
    let mut ctx = test_ctx();
    let (_dir, mut ex) = albums(&mut ctx, &["Album/01.ogg", "Album/02.mp3"]);
    let mut player = app("Audacious", "audacious", &["audio/mpeg"]);
    player.exec_line = "/bin/sh %F".into();
    let mut plain = app("Plain Player", "plain", &["audio/ogg"]);
    plain.exec_line = "/bin/sh %F".into();
    ex.app_index = vec![player.clone(), plain].into();
    let added = |ex: &mut Explorer, ctx: &mut Ctx| {
        assert!(menu_rows(ex, &["Album"], ctx).contains(&Command::AddToPlaylist));
        ex.run(Command::AddToPlaylist, ctx);
        match ex.dialog() {
            Some(Dialog::Message { title, text, .. }) => {
                assert_eq!(title, "Add to Playlist");
                text.to_string()
            }
            _ => panic!("a box says why"),
        }
    };
    assert_eq!(
        added(&mut ex, &mut ctx),
        "Plain Player plays these files, but Explorer cannot add them to its playlist.\n\n\
         To use another program, choose it with Open With on one of the files, then try again."
    );
    ex.event(ex.dialog_win(), enter(), &mut ctx);
    ex.app_index = vec![player].into();
    assert!(
        added(&mut ex, &mut ctx).starts_with("No installed program plays these songs."),
        "none for its type"
    );
}

/// A window on a text file whose programs come from an [`crate::AppsWatch`] on `apps_dirs`.
fn watching_apps(apps_dirs: Vec<PathBuf>, ctx: &mut Ctx) -> (tempfile::TempDir, Explorer) {
    watching_apps_scanned(apps_dirs, reprisefs::apps::scan_dir, ctx)
}

/// [`watching_apps`] with each folder scanned by `scan`.
fn watching_apps_scanned(
    apps_dirs: Vec<PathBuf>,
    scan: fn(&Path) -> reprisefs::apps::DirApps,
    ctx: &mut Ctx,
) -> (tempfile::TempDir, Explorer) {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("a.txt"), "1").expect("write");
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), ctx);
    for it in &mut ex.items {
        it.mime = Some("text/plain".into());
    }
    let wine = crate::WineLookup {
        folders: Box::new(Vec::new),
        entry: Box::new(|| None),
    };
    let watch = crate::AppsWatch::new(apps_dirs, scan, wine).expect("inotify");
    ex.app_index = crate::AppIndex::watching(&ctx.wake, watch);
    (dir, ex)
}

/// Waits up to 30 s for the text file's Open With to offer `want` programs.
fn offers(ex: &mut Explorer, ctx: &mut Ctx, want: usize) {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        let n = ex.build_open_with(0, &mut Default::default(), ctx).len();
        if n == want {
            return;
        }
        assert!(
            std::time::Instant::now() < until,
            "{n} programs offered, not {want}"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn install_editor(dir: &Path, name: &str) {
    std::fs::create_dir_all(dir).expect("mkdir");
    std::fs::write(
        dir.join(format!("{name}.desktop")),
        format!("[Desktop Entry]\nType=Application\nName={name}\nExec=/bin/sh %f\nMimeType=text/plain;\n"),
    )
    .expect("write");
}

#[test]
fn a_program_installed_while_the_window_is_open_is_offered_by_open_with() {
    let apps = tempfile::tempdir().expect("a temp dir");
    std::fs::create_dir(apps.path().join("wine")).expect("mkdir");
    let mut ctx = test_ctx();
    let (_dir, mut ex) = watching_apps(vec![apps.path().to_path_buf()], &mut ctx);
    offers(&mut ex, &mut ctx, 0);
    install_editor(apps.path(), "Editor");
    offers(&mut ex, &mut ctx, 1);
    install_editor(&apps.path().join("wine"), "Notes");
    offers(&mut ex, &mut ctx, 2);
}

#[test]
fn an_applications_folder_made_after_the_window_opened_is_watched() {
    let root = tempfile::tempdir().expect("a temp dir");
    let apps = root.path().join("share/applications");
    let mut ctx = test_ctx();
    let (_dir, mut ex) = watching_apps(vec![apps.clone()], &mut ctx);
    offers(&mut ex, &mut ctx, 0);
    install_editor(&apps, "Editor");
    offers(&mut ex, &mut ctx, 1);
    install_editor(&apps, "Writer");
    offers(&mut ex, &mut ctx, 2);
    install_editor(&apps.join("wine/Programs"), "Notes");
    offers(&mut ex, &mut ctx, 3);
}

/// Held by [`a_folder_whose_scan_holds_leaves_the_other_folders_installs_offered`] while its
/// `held` folder is scanned.
static HELD_SCAN: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn scan_holding(dir: &Path) -> reprisefs::apps::DirApps {
    if dir.ends_with("held") {
        drop(HELD_SCAN.lock());
    }
    reprisefs::apps::scan_dir(dir)
}

#[test]
fn a_wine_installed_while_the_window_is_open_is_offered_and_goes_once_removed() {
    let (apps, bin) = (
        tempfile::tempdir().expect("a temp dir"),
        tempfile::tempdir().expect("a temp dir"),
    );
    let exe = bin.path().join("wine");
    let (folder, installed) = (bin.path().to_path_buf(), exe.clone());
    let wine = crate::WineLookup {
        folders: Box::new(move || vec![folder.clone()]),
        entry: Box::new(move || {
            let text = "[Desktop Entry]\nType=Application\nName=Wine\nExec=/bin/sh %f\n\
                        MimeType=text/plain;\n";
            let id = "reprise-wine.desktop".parse().ok()?;
            let entry = || reprisefs::apps::parse_desktop(text, &id);
            installed.exists().then(entry).flatten()
        }),
    };
    let mut ctx = test_ctx();
    let (_dir, mut ex) = watching_apps(Vec::new(), &mut ctx);
    let dirs = vec![apps.path().to_path_buf()];
    let watch = crate::AppsWatch::new(dirs, reprisefs::apps::scan_dir, wine).expect("inotify");
    ex.app_index = crate::AppIndex::watching(&ctx.wake, watch);
    offers(&mut ex, &mut ctx, 0);
    std::fs::write(&exe, "").expect("write");
    offers(&mut ex, &mut ctx, 1);
    std::fs::remove_file(&exe).expect("remove");
    offers(&mut ex, &mut ctx, 0);
}

/// Other programs a later scan lacks stay until the window closes, as its open menus index them.
#[test]
fn a_wine_without_an_entry_goes_from_an_open_window_once_removed() {
    let app = |id: &str| {
        let text = "[Desktop Entry]\nType=Application\nName=A\nExec=a %f\n\
                    MimeType=application/x-msdownload;\n";
        reprisefs::apps::parse_desktop(text, &id.parse().unwrap()).expect("an entry")
    };
    let mut index: crate::AppIndex = Vec::new().into();
    index.merge(vec![app("a.desktop"), app("reprise-wine.desktop")], true);
    let opens = |index: &crate::AppIndex| -> Vec<bool> {
        index.iter().map(|a| !a.mime_types.is_empty()).collect()
    };
    assert_eq!(opens(&index), [true, true]);
    index.merge(Vec::new(), true);
    assert_eq!(opens(&index), [true, false]);
    index.merge(vec![app("reprise-wine.desktop")], true);
    assert_eq!(opens(&index), [true, false, true], "installed again");
}

#[test]
fn a_folder_whose_scan_holds_leaves_the_other_folders_installs_offered() {
    let root = tempfile::tempdir().expect("a temp dir");
    let (held, live) = (root.path().join("held"), root.path().join("live"));
    install_editor(&held, "Writer");
    install_editor(&live, "Editor");
    let hold = HELD_SCAN.lock().expect("the held scan's lock");
    let mut ctx = test_ctx();
    let (_dir, mut ex) = watching_apps_scanned(vec![held, live.clone()], scan_holding, &mut ctx);
    offers(&mut ex, &mut ctx, 1);
    install_editor(&live.join("wine"), "Notes");
    offers(&mut ex, &mut ctx, 2);
    drop(hold);
    offers(&mut ex, &mut ctx, 3);
}

/// Held by [`a_user_folder_scanned_last_still_overrides_and_masks_the_system_s_programs`] while its
/// `user` folder is scanned.
static USER_SCAN: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn scan_user_last(dir: &Path) -> reprisefs::apps::DirApps {
    if dir.ends_with("user") {
        drop(USER_SCAN.lock());
    }
    reprisefs::apps::scan_dir(dir)
}

/// Waits up to 30 s for the text file's Open With to offer `want`, by name.
fn offers_names(ex: &mut Explorer, ctx: &mut Ctx, want: &[&str]) {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        let names: Vec<String> = (ex.build_open_with(0, &mut Default::default(), ctx))
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        if names == want {
            return;
        }
        assert!(
            std::time::Instant::now() < until,
            "{names:?} offered, not {want:?}"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[test]
fn a_user_folder_scanned_last_still_overrides_and_masks_the_system_s_programs() {
    let root = tempfile::tempdir().expect("a temp dir");
    let (user, system) = (root.path().join("user"), root.path().join("system"));
    install_editor(&system, "Firefox");
    install_editor(&system, "Gedit");
    std::fs::rename(
        system.join("Firefox.desktop"),
        system.join("firefox.desktop"),
    )
    .expect("mv");
    std::fs::create_dir_all(&user).expect("mkdir");
    std::fs::write(
        user.join("firefox.desktop"),
        "[Desktop Entry]\nType=Application\nName=My Firefox\nExec=/bin/sh %f\nMimeType=text/plain;\n",
    )
    .expect("write");
    std::fs::write(
        user.join("Gedit.desktop"),
        "[Desktop Entry]\nType=Application\nName=Gedit\nHidden=true\n",
    )
    .expect("write");
    let hold = USER_SCAN.lock().expect("the user scan's lock");
    let mut ctx = test_ctx();
    let (_dir, mut ex) = watching_apps_scanned(vec![user, system], scan_user_last, &mut ctx);
    let cache = || {
        let list = "[MIME Cache]\ntext/plain=Gedit.desktop;\n";
        reprisefs::props::Defaults::from_lists(vec![reprisefs::props::MimeList::parse(list)])
    };
    ex.defaults_read = Some(repriseapp::listjob::Job::spawn(None, cache));
    offers_names(&mut ex, &mut ctx, &["Firefox", "Gedit"]);
    drop(hold);
    offers_names(&mut ex, &mut ctx, &["My Firefox"]);
    let default = cache().default_app("text/plain", &ex.app_index);
    assert_eq!(
        default.map(|i| ex.app_index[i].name.as_str()),
        Some("My Firefox"),
        "the masked Gedit is no default"
    );
}

/// Picks `names` in `ex` and rebuilds the pane and the command bar.
fn pick_names(ex: &mut Explorer, names: &[&str], ctx: &mut Ctx) {
    ex.sv.selection.set = (ex.items.iter().enumerate())
        .filter(|(_, it)| names.contains(&it.name.as_str()))
        .map(|(i, _)| i)
        .collect();
    ex.refresh_chrome(ctx);
}

#[test]
fn play_selection_shows_only_while_two_songs_are_picked() {
    let mut ctx = test_ctx();
    let (_dir, mut ex) = music_folder(&mut ctx);
    let on_bar = |ex: &Explorer| (ex.cmdbar_acts.iter()).any(|a| a.run == Command::PlaySelection);
    for picked in [&[][..], &["a9.mp3"], &["a9.mp3", "notes.txt", "list.m3u"]] {
        pick_names(&mut ex, picked, &mut ctx);
        assert_eq!(ex.pane_cmds[0], [Command::PlayAll], "{picked:?} hides it");
        assert!(!on_bar(&ex), "{picked:?} leaves it off the command bar");
    }
    pick_names(&mut ex, &["a9.mp3", "b.ogg"], &mut ctx);
    assert_eq!(ex.pane_cmds[0], [Command::PlayAll, Command::PlaySelection]);
    let reprisekit::controls::taskpane::Body::Links(rows) = &ex.taskpane.sections[0].body else {
        panic!("links");
    };
    assert_eq!(rows[1].text, "Play selection");
    assert!(rows[1].enabled, "live");
    assert!(on_bar(&ex), "on the command bar");
}

#[test]
fn a_videos_folder_plays_its_videos_and_leaves_its_songs() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = music_folder(&mut ctx);
    for it in &mut ex.items {
        it.mime = (it.mime.take()).map(|m| m.replace("audio/mpeg", "video/mp4"));
    }
    ex.roots.videos = std::mem::take(&mut ex.roots.music);
    ex.pane_key = None;
    pick_names(&mut ex, &["a9.mp3", "a10.mp3", "b.ogg"], &mut ctx);
    assert_eq!(ex.taskpane.sections[0].title, "Video Tasks");
    assert_eq!(ex.pane_cmds[0], [Command::PlayAll, Command::PlaySelection]);
    assert!((ex.cmdbar_acts.iter()).any(|a| a.run == Command::PlayAll));
    let mut player = app("Player", "player", &["video/mp4", "audio/ogg"]);
    player.exec_line = "/bin/sh %F".into();
    ex.app_index = vec![player].into();
    let videos = ["a9.mp3", "a10.mp3"].map(|n| dir.path().join(n).display().to_string());
    for run in [Command::PlayAll, Command::PlaySelection] {
        let reply = ex.run(run, &mut ctx);
        assert_eq!(args(&reply.spawn[0]), videos);
    }
}

#[test]
fn play_selection_plays_only_the_picked_songs_in_the_shown_order() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = music_folder(&mut ctx);
    ex.sv.sort = Some((0, false));
    ex.resort();
    let mut player = app("Player", "player", &["audio/ogg", "audio/mpeg"]);
    player.exec_line = "/bin/sh --enqueue %U".into();
    ex.app_index = vec![player].into();
    pick_names(
        &mut ex,
        &["notes.txt", "b.ogg", "list.m3u", "a10.mp3"],
        &mut ctx,
    );
    let reply = ex.run(Command::PlaySelection, &mut ctx);
    assert_eq!(reply.spawn.len(), 1, "one start");
    let uri = |name: &str| format!("file://{}", dir.path().join(name).display());
    let argv: Vec<String> = (reply.spawn[0].iter())
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        argv[1..],
        std::iter::once("--enqueue".to_string())
            .chain(["b.ogg", "a10.mp3"].map(uri))
            .collect::<Vec<_>>()
    );
    assert_eq!(reply.spawn_app.as_ref().map(|a| a.as_str()), Some("player"));
}

/// The commands of the item menu's rows with `picked` picked.
fn menu_rows(ex: &mut Explorer, picked: &[&str], ctx: &mut Ctx) -> Vec<Command> {
    pick_names(ex, picked, ctx);
    let i = ex.sv.selection.set.iter().next().copied().expect("one");
    let state = ex.item_menu_state(i, &mut Default::default(), ctx);
    let item = state.item.as_ref().expect("an item");
    let menu = crate::menus::item_menu(&state, item.kind, &[], &[]);
    (0..menu.items().len())
        .map(|r| menu.command(&[r]))
        .collect()
}

#[test]
fn the_menu_plays_picked_songs_in_any_folder_and_adds_them_only_where_the_player_takes_them() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = music_folder(&mut ctx);
    ex.roots.music.clear();
    let mut player = app("Audacious", "audacious", &["audio/ogg", "audio/mpeg"]);
    player.exec_line = "/bin/sh %U".into();
    ex.app_index = vec![player.clone()].into();
    let songs = ["-b one.mp3", "a10.mp3"];
    let first = (ex.items.iter().position(|it| it.name == "a9.mp3")).expect("a9.mp3");
    ex.items[first].name = songs[0].into();
    ex.items[first].path = dir.path().join(songs[0]);
    for picked in [&songs[..1], &songs] {
        let rows = menu_rows(&mut ex, picked, &mut ctx);
        assert_eq!(
            rows[..3],
            [
                Command::Open,
                Command::PlaySelection,
                Command::AddToPlaylist
            ]
        );
    }
    let uris: Vec<String> = (ex.picked().map(|(_, it)| &it.path))
        .map(|p| format!("file://{}", reprisefs::trash::percent_encode(p)))
        .collect();
    assert!(uris.iter().any(|u| u.ends_with("/-b%20one.mp3")));
    let play = ex.run(Command::PlaySelection, &mut ctx);
    assert_eq!(play.spawn.len(), 1, "one start");
    assert_eq!(args(&play.spawn[0]), uris);
    let add = ex.run(Command::AddToPlaylist, &mut ctx);
    assert_eq!(add.spawn.len(), 1, "one start");
    assert_eq!(args(&add.spawn[0])[0], "--enqueue");
    assert_eq!(args(&add.spawn[0])[1..], uris);

    player.exec_line = "/bin/sh %u".into();
    ex.app_index = vec![player.clone()].into();
    for (picked, offered) in [(&songs[..1], true), (&songs, false)] {
        let rows = menu_rows(&mut ex, picked, &mut ctx);
        assert!(rows.contains(&Command::PlaySelection));
        assert_eq!(
            rows.contains(&Command::AddToPlaylist),
            offered,
            "{picked:?}"
        );
    }

    player.id = "player.desktop".parse().expect("an id");
    ex.app_index = vec![player].into();
    let rows = menu_rows(&mut ex, &songs, &mut ctx);
    assert!(rows.contains(&Command::PlaySelection));
    assert!(!rows.contains(&Command::AddToPlaylist), "an unknown player");
    let rows = menu_rows(&mut ex, &["a10.mp3", "notes.txt"], &mut ctx);
    assert!(!rows.contains(&Command::PlaySelection), "not songs alone");
}

/// Ctrl+A in an album's folder picks its cover and its notes too: the menu plays the songs, as the
/// command bar does, and offers nothing for the cover.
#[test]
fn an_albums_menu_plays_its_songs_with_its_cover_picked() {
    let mut ctx = test_ctx();
    let (dir, mut ex) = music_folder(&mut ctx);
    let cover = (ex.items.iter().position(|it| it.name == "notes.txt")).expect("notes.txt");
    ex.items[cover].name = "a cover.jpg".into();
    ex.items[cover].path = dir.path().join("a cover.jpg");
    ex.items[cover].mime = Some("image/jpeg".into());
    let mut player = app("Audacious", "audacious", &["audio/ogg", "audio/mpeg"]);
    player.exec_line = "/bin/sh %F".into();
    ex.app_index = vec![player].into();
    let rows = menu_rows(&mut ex, &["a cover.jpg", "a10.mp3", "b.ogg"], &mut ctx);
    for (row, offered) in [
        (Command::PlaySelection, true),
        (Command::AddToPlaylist, true),
        (Command::SortPhotos, false),
        (Command::Rotate(true), false),
    ] {
        assert_eq!(rows.contains(&row), offered, "{row:?}");
    }
    let songs = ["a10.mp3", "b.ogg"].map(|n| dir.path().join(n).display().to_string());
    let play = ex.run(Command::PlaySelection, &mut ctx);
    assert_eq!(args(&play.spawn[0]), songs);
    let add = ex.run(Command::AddToPlaylist, &mut ctx);
    assert_eq!(args(&add.spawn[0])[1..], songs);
}

#[test]
fn a_folder_in_music_plays_and_adds_its_songs_from_its_menu() {
    let mut ctx = test_ctx();
    let files = [
        "Album/02 Two.mp3",
        "Album/01 One.mp3",
        "Album/cover.txt",
        "Notes/a.txt",
    ];
    let (dir, mut ex) = albums(&mut ctx, &files);
    let mut player = app("Audacious", "audacious", &["audio/mpeg"]);
    player.exec_line = "/bin/sh %F".into();
    ex.app_index = vec![player].into();
    let songs = ["Album/01 One.mp3", "Album/02 Two.mp3"];
    let songs = songs.map(|n| dir.path().join(n).display().to_string());
    for (run, switch) in [
        (Command::PlaySelection, None),
        (Command::AddToPlaylist, Some("--enqueue")),
    ] {
        assert!(
            menu_rows(&mut ex, &["Album"], &mut ctx).contains(&run),
            "{run:?}"
        );
        let reply = ex.run(run, &mut ctx);
        let want: Vec<_> = switch
            .map(String::from)
            .into_iter()
            .chain(songs.clone())
            .collect();
        assert_eq!(args(&reply.spawn[0]), want);
    }
    menu_rows(&mut ex, &["Notes"], &mut ctx);
    ex.run(Command::PlaySelection, &mut ctx);
    assert!(
        matches!(ex.dialog(), Some(Dialog::Message { title, text, .. })
            if title == "Play" && text == "There are no songs in 'Notes'.")
    );

    let (_dir, mut ex) = albums(&mut ctx, &files);
    ex.roots.music.clear();
    let rows = menu_rows(&mut ex, &["Album"], &mut ctx);
    assert!(
        !rows.contains(&Command::PlaySelection),
        "a folder outside Music"
    );
}

#[test]
fn a_player_adds_files_by_its_enqueue_action_or_its_own_switch() {
    use reprisefs::apps::DesktopAction;
    use reprisekit::controls::openwith::Origin;
    let line = |id: &str, exec: &str, origin, action: Option<&str>| {
        let mut player = app("Player", id, &["audio/mpeg"]);
        (player.exec_line, player.origin) = (exec.into(), origin);
        player.actions.extend(action.map(|exec| DesktopAction {
            id: "enqueue".into(),
            name: "Enqueue".into(),
            icon: None,
            exec_line: exec.into(),
        }));
        reprisefs::media::enqueues(&player).map(|e| e.exec_line)
    };
    let vlc = "/usr/bin/vlc --started-from-file";
    let strawberry = "org.strawberrymusicplayer.strawberry";
    for (id, exec, origin, action, expected) in [
        (
            "audacious",
            "audacious %U",
            None,
            None,
            Some("audacious --enqueue %U"),
        ),
        (
            strawberry,
            "strawberry %U",
            None,
            None,
            Some("strawberry --append %U"),
        ),
        (
            "vlc",
            &format!("{vlc} %U"),
            None,
            None,
            Some(&*format!("{vlc} --one-instance --playlist-enqueue %U")),
        ),
        (
            "org.gnome.Rhythmbox3",
            "rhythmbox %U",
            None,
            None,
            Some("rhythmbox-client --enqueue %U"),
        ),
        (
            "any",
            "any %U",
            None,
            Some("any --add %U"),
            Some("any --add %U"),
        ),
        (
            "any",
            "flatpak run any @@u %U @@",
            Some(Origin::Flatpak),
            Some("flatpak run any --add @@u %U @@"),
            Some("flatpak run any --add @@u %U @@"),
        ),
        ("any", "any %U", None, Some("any --pause"), None),
        ("any", "any %U", None, None, None),
        ("audacious", "audacious", None, None, None),
        (
            strawberry,
            "flatpak run s @@u %U @@",
            Some(Origin::Flatpak),
            None,
            None,
        ),
    ] {
        assert_eq!(
            line(id, exec, origin, action).as_deref(),
            expected,
            "{id}: {exec}"
        );
    }
}

#[test]
fn a_playlist_lists_each_song_on_a_line_of_its_own() {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().expect("a temp dir");
    let not_utf8 = PathBuf::from(std::ffi::OsStr::from_bytes(b"/m/\xff.ogg"));
    let paths = [
        PathBuf::from("/m/a.ogg"),
        PathBuf::from("/m/odd\nname.ogg"),
        not_utf8.clone(),
        PathBuf::from("/m/b c.mp3"),
    ];
    let list = crate::fileops::write_playlist(dir.path(), &paths).expect("written");
    assert_eq!(list.parent(), Some(dir.path()));
    assert_eq!(
        std::fs::read_to_string(&list).expect("read"),
        "#EXTM3U\n/m/a.ogg\n/m/b c.mp3\n"
    );
    let mode = std::fs::metadata(&list).expect("stat").permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    let unlisted = [PathBuf::from("/m/odd\nname.ogg"), not_utf8];
    assert!(crate::fileops::write_playlist(dir.path(), &unlisted).is_err());
    let left = std::fs::read_dir(dir.path()).expect("list").count();
    assert_eq!(left, 1, "no list for songs no line can hold");
}

#[test]
fn each_playlist_has_a_name_of_its_own_and_only_the_newest_four_stay() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let other = dir.path().join("other.m3u8");
    std::fs::write(&other, "#EXTM3U\n").expect("write");
    let lists: Vec<PathBuf> = (0..6)
        .map(|i| {
            let song = PathBuf::from(format!("/m/{i}.ogg"));
            crate::fileops::write_playlist(dir.path(), &[song]).expect("written")
        })
        .collect();
    assert_eq!(
        std::fs::read_to_string(&lists[4]).expect("read"),
        "#EXTM3U\n/m/4.ogg\n",
        "a later list leaves an earlier one alone"
    );
    let mut left: Vec<PathBuf> = (std::fs::read_dir(dir.path()).expect("list"))
        .map(|e| e.expect("entry").path())
        .collect();
    left.sort();
    let mut kept = lists[2..].to_vec();
    kept.push(other);
    kept.sort();
    assert_eq!(left, kept, "the two oldest lists are gone");
}

#[test]
fn a_list_written_after_the_clock_stepped_back_stays_and_the_old_single_list_goes() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let later: Vec<PathBuf> = (0..4)
        .map(|i| {
            dir.path()
                .join(format!("reprise-play-all-9{i:018}-1-{i}.m3u8"))
        })
        .collect();
    let single = dir.path().join("reprise-play-all.m3u8");
    for list in later.iter().chain([&single]) {
        std::fs::write(list, "#EXTM3U\n").expect("write");
    }
    let song = PathBuf::from("/m/a.ogg");
    let new = crate::fileops::write_playlist(dir.path(), &[song]).expect("written");
    let mut left: Vec<PathBuf> = (std::fs::read_dir(dir.path()).expect("list"))
        .map(|e| e.expect("entry").path())
        .collect();
    left.sort();
    let mut kept = later[1..].to_vec();
    kept.push(new);
    kept.sort();
    assert_eq!(left, kept, "the new list and the three newest stay");
}

#[test]
fn a_sheet_open_before_the_lists_names_the_program_kept_for_its_ending() {
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let list = home.path().join("config/mimeapps.list");
    let text = "[Default Applications]\napplication/x-extension-zzq=mail.desktop\n";
    std::fs::write(&list, text).expect("write the list");
    let file = home.path().join("a.zzq");
    std::fs::write(&file, "x").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(home.path().to_path_buf()), &mut ctx);
    ex.app_index = vec![app("Mail", "mail", &[])].into();
    let (hold, held) = std::sync::mpsc::channel::<()>();
    ex.defaults_read = Some(repriseapp::listjob::Job::spawn(None, move || {
        let _ = held.recv();
        reprisefs::props::Defaults::read()
    }));
    ex.defaults_landed = false;
    ex.open_properties(&file, "a.zzq", "a.zzq", &mut ctx);
    let named = |ex: &Explorer| ex.props.as_ref().and_then(|p| p.info.opens_with.clone());
    let mut wait = |ex: &mut Explorer, want: &str| {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while named(ex).as_deref() != Some(want) {
            assert!(std::time::Instant::now() < until, "never {want:?}");
            ex.wake(&mut ctx);
            std::thread::yield_now();
        }
    };
    wait(&mut ex, "");
    drop(hold);
    wait(&mut ex, "Mail");
}

#[test]
fn ok_on_the_twin_of_a_hidden_default_runs_the_default_or_the_twin_once_it_is_gone() {
    let _guard = lock(&TRASH_ENV);
    let home = tempfile::tempdir().expect("a temp dir");
    let _data_home = DataHome::set(home.path());
    let list = home.path().join("config/mimeapps.list");
    let text = "[Default Applications]\ntext/plain=mail.desktop\n";
    std::fs::write(&list, text).expect("write the list");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(home.path().to_path_buf()), &mut ctx);
    let mut hidden = app("Mail", "mail", &["text/plain"]);
    hidden.shown = false;
    ex.app_index = vec![hidden, app("Mail", "mail_snap", &[])].into();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !ex.defaults_landed {
        assert!(
            std::time::Instant::now() < until,
            "the lists were never read"
        );
        ex.defaults(&ctx);
        std::thread::yield_now();
    }
    let default = ex.defaults(&ctx).default_app("text/plain", &ex.app_index);
    assert_eq!(default, Some(0), "the hidden program is the default");
    let file = home.path().join("a.txt");
    let plain = || Some("text/plain".to_string());
    ex.open_chooser(file.clone(), plain(), plain(), None, &mut ctx);
    let Some(Dialog::ChooseProgram(c)) = ex.take_up() else {
        panic!("expected the chooser");
    };
    let row = c.ow.chosen().map(|p| p.id.clone());
    assert_eq!(row.as_deref(), Some("mail_snap.desktop"));
    let jobs = ex.jobs_pending;
    let reply = ex.choose_program_ok(*c, row.unwrap_or_default(), true, &mut ctx);
    let argv = reply.spawn.first().expect("the program runs");
    assert_eq!(argv[0], std::ffi::OsString::from("/usr/bin/mail"));
    assert_eq!(ex.jobs_pending, jobs, "no default is written");
    assert_eq!(std::fs::read_to_string(&list).ok().as_deref(), Some(text));

    ex.open_chooser(file, plain(), plain(), None, &mut ctx);
    let Some(Dialog::ChooseProgram(c)) = ex.take_up() else {
        panic!("expected the chooser");
    };
    ex.app_index = vec![app("Mail", "mail_snap", &[])].into();
    let reply = ex.choose_program_ok(*c, "mail_snap.desktop".into(), false, &mut ctx);
    let argv = reply.spawn.first().expect("the twin runs");
    assert_eq!(
        argv[0],
        std::ffi::OsString::from("/usr/bin/mail_snap"),
        "with the default uninstalled, the row's own program"
    );
}
