//! Actions on a home whose network mount stopped answering. Each test reruns itself in a child
//! process, whose test session gives it a home of its own; its `mimeapps.list` and
//! `user-dirs.dirs` turn into FIFOs once the window is up: a FIFO blocks its reader as a file on a
//! stopped mount does. A child still running after [`HANG`] is killed and fails its test.

use super::*;
use reprisekit::controls::shellview::Field;
use std::path::Path;
use std::time::{Duration, Instant};

const CHILD: &str = "EXPLORER_DEAD_HOME_CHILD";
const HANG: Duration = Duration::from_secs(30);

/// In the child, its home, holding a Desktop folder that `user-dirs.dirs` names; in the parent,
/// runs test `name` in a child, checks it passed in time, and returns None.
fn dead_home(name: &str) -> Option<PathBuf> {
    if std::env::var_os(CHILD).is_some() {
        let home = PathBuf::from(std::env::var_os("HOME").expect("a test home"));
        std::fs::create_dir_all(home.join("Desktop")).expect("mkdir");
        let dirs = "XDG_DESKTOP_DIR=\"$HOME/Desktop\"\n";
        let file = reprisefs::places::user_dirs_file();
        std::fs::create_dir_all(file.parent().expect("a config home")).expect("mkdir");
        std::fs::write(file, dirs).expect("write");
        return Some(home);
    }
    let out = tempfile::NamedTempFile::new().expect("a temp file");
    let mut child = std::process::Command::new(std::env::current_exe().expect("this test"))
        .args(["--exact", &format!("fileops::tests::dead_home::{name}")])
        .env(CHILD, "1")
        .env_remove("XDG_CURRENT_DESKTOP")
        .stdout(out.reopen().expect("reopen"))
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("rerun the test");
    let until = Instant::now() + HANG;
    let status = loop {
        if let Some(status) = child.try_wait().expect("wait") {
            break status;
        }
        if Instant::now() > until {
            let _ = child.kill();
            let _ = child.wait();
            panic!("{name} hung on the stopped home");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let printed = std::fs::read_to_string(out.path()).unwrap_or_default();
    assert!(status.success(), "the child failed:\n{printed}");
    assert!(printed.contains("1 passed"), "the child ran the test");
    None
}

/// Turns the home's lists into FIFOs. `ex` stops waiting on its reads, as a test's listing wait
/// is a minute: an action that waits on the home now hangs, one that reads off the loop does not.
fn stop(ex: &mut Explorer) {
    ex.held = Some(Default::default());
    let mimeapps = reprisefs::props::user_mimeapps().expect("a config home");
    for at in [mimeapps, reprisefs::places::user_dirs_file()] {
        let _ = std::fs::remove_file(&at);
        let made = std::process::Command::new("mkfifo").arg(&at).status();
        assert!(made.is_ok_and(|s| s.success()), "mkfifo");
    }
}

/// A window over a folder holding `a.txt`, picked, with one text editor installed.
fn text_window(dir: &Path, ctx: &mut Ctx) -> Explorer {
    std::fs::write(dir.join("a.txt"), "1").expect("write");
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.to_path_buf()), ctx);
    ex.app_index = vec![app("Editor", "editor", &["text/plain"])].into();
    for it in &mut ex.items {
        it.mime = Some("text/plain".into());
    }
    ex.sv.selection.set_only(Some(0));
    ex
}

fn quick(start: Instant, what: &str) {
    assert!(start.elapsed() < HANG / 4, "{what} waited on the home");
}

#[test]
fn edit_on_a_text_file_waits_on_no_mime_apps_list() {
    let Some(_) = dead_home("edit_on_a_text_file_waits_on_no_mime_apps_list") else {
        return;
    };
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let mut ex = text_window(dir.path(), &mut ctx);
    stop(&mut ex);
    let start = Instant::now();
    ex.run(Command::Edit, &mut ctx);
    quick(start, "Edit");
}

#[test]
fn send_to_desktop_makes_its_shortcut_in_the_folder_the_menu_read() {
    let Some(home) = dead_home("send_to_desktop_makes_its_shortcut_in_the_folder_the_menu_read")
    else {
        return;
    };
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let mut ex = text_window(dir.path(), &mut ctx);
    let until = Instant::now() + HANG;
    while !ex.build_send_to(&mut Default::default(), &mut ctx)[1].1 {
        assert!(Instant::now() < until, "the Desktop row never came live");
    }
    stop(&mut ex);
    let start = Instant::now();
    ex.send_to(1, &mut ctx);
    quick(start, "Send To > Desktop");
    let made = || std::fs::read_dir(home.join("Desktop")).map_or(0, |d| d.count());
    let until = Instant::now() + HANG;
    while made() == 0 {
        assert!(Instant::now() < until, "no shortcut on the desktop");
        ex.wake(&mut ctx);
        std::thread::yield_now();
    }
}

#[test]
fn always_use_writes_the_default_off_the_loop() {
    let Some(_) = dead_home("always_use_writes_the_default_off_the_loop") else {
        return;
    };
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let mut ex = text_window(dir.path(), &mut ctx);
    ex.choose_program_for(&dir.path().join("a.txt"), None, &mut ctx);
    let Some(Dialog::ChooseProgram(mut c)) = ex.take_up() else {
        panic!("expected the chooser");
    };
    c.mime = Some("text/plain".into());
    stop(&mut ex);
    let start = Instant::now();
    let id = ex.app_index[0].id.to_string();
    ex.choose_program_ok(*c, id.clone(), true, &mut ctx);
    quick(start, "Always use");

    let list = reprisefs::props::user_mimeapps().expect("a config home");
    drop(std::fs::OpenOptions::new().write(true).open(&list));
    let until = Instant::now() + HANG;
    // Read only once it is a file again: a FIFO's reader waits for a writer.
    let landed = || {
        std::fs::metadata(&list).is_ok_and(|m| m.is_file())
            && std::fs::read_to_string(&list).is_ok_and(|t| t.contains(&format!("text/plain={id}")))
    };
    while !landed() {
        assert!(Instant::now() < until, "the default never landed");
        std::thread::yield_now();
    }
}

/// How many of this process's fds are open on `path`.
fn opened(path: &Path) -> usize {
    let entries = std::fs::read_dir("/proc/self/fd").expect("the fd table");
    (entries.flatten())
        .filter(|e| std::fs::read_link(e.path()).is_ok_and(|p| p == path))
        .count()
}

/// The first write waits on the list's lock, which the test holds; the lock file then moves
/// away, so a second write that does not queue behind the first takes a fresh lock and lands
/// before it.
#[test]
fn always_use_twice_on_a_slow_home_keeps_the_last_choice() {
    let Some(_) = dead_home("always_use_twice_on_a_slow_home_keeps_the_last_choice") else {
        return;
    };
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let mut ex = text_window(dir.path(), &mut ctx);
    ex.app_index.push(app("Writer", "writer", &["text/plain"]));
    let ids: Vec<String> = ex.app_index.iter().map(|a| a.id.to_string()).collect();
    let mut choosers = Vec::new();
    for _ in &ids {
        ex.choose_program_for(&dir.path().join("a.txt"), None, &mut ctx);
        let Some(Dialog::ChooseProgram(mut c)) = ex.take_up() else {
            panic!("expected the chooser");
        };
        c.mime = Some("text/plain".into());
        choosers.push(c);
    }
    let list = reprisefs::props::user_mimeapps().expect("a config home");
    let lock_at = std::fs::canonicalize(list.parent().expect("a dir"))
        .expect("the config home")
        .join(".mimeapps.list.lock");
    let lock = std::fs::File::create(&lock_at).expect("the lock file");
    lock.lock().expect("the lock");
    let mut choosers = choosers.into_iter().zip(&ids);
    let (c, first) = choosers.next().expect("two choosers");
    ex.choose_program_ok(*c, first.clone(), true, &mut ctx);
    let until = Instant::now() + HANG;
    while opened(&lock_at) < 2 {
        assert!(
            Instant::now() < until,
            "the first write never took the lock"
        );
        std::thread::yield_now();
    }
    std::fs::rename(&lock_at, lock_at.with_extension("held")).expect("move the lock");
    let (c, last) = choosers.next().expect("two choosers");
    ex.choose_program_ok(*c, last.clone(), true, &mut ctx);
    let chose = |id: &str| {
        std::fs::read_to_string(&list).is_ok_and(|t| t.contains(&format!("text/plain={id}")))
    };
    // A second write beside the first lands now; one queued behind it waits for the lock.
    let beside = Instant::now() + Duration::from_secs(1);
    while Instant::now() < beside && !chose(last) {
        std::thread::yield_now();
    }
    drop(lock);

    while ex.jobs_pending > 0 {
        assert!(Instant::now() < until, "the writes never landed");
        ex.wake(&mut ctx);
        std::thread::yield_now();
    }
    assert!(chose(last), "the last choice stays");
}

#[test]
fn a_window_opens_and_lists_its_places_while_user_dirs_does_not_answer() {
    let Some(_) = dead_home("a_window_opens_and_lists_its_places_while_user_dirs_does_not_answer")
    else {
        return;
    };
    let file = reprisefs::places::user_dirs_file();
    std::fs::remove_file(&file).expect("remove");
    let made = std::process::Command::new("mkfifo").arg(&file).status();
    assert!(made.is_ok_and(|s| s.success()), "mkfifo");
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let start = Instant::now();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let (favorites, _) = ex.nav_places();
    quick(start, "Opening a window");
    assert!(favorites.iter().any(|(_, p)| *p == Place::Desktop));

    std::fs::write(&file, "XDG_MUSIC_DIR=\"$HOME/Musik\"\n").expect("answer the read");
    let until = Instant::now() + HANG;
    while !ex.specials.iter().any(|(p, _)| p.ends_with("Musik")) {
        assert!(
            Instant::now() < until,
            "the special folders kept the fallback"
        );
        ex.wake(&mut ctx);
        std::thread::yield_now();
    }
}

/// A FIFO cannot stand for a folder, as listing one fails at once, so the test holds the
/// Templates folder's read instead.
#[test]
fn a_folder_lists_while_the_templates_folder_does_not_answer() {
    let Some(home) = dead_home("a_folder_lists_while_the_templates_folder_does_not_answer") else {
        return;
    };
    std::fs::create_dir_all(home.join("Templates")).expect("mkdir");
    std::fs::write(home.join("Templates/Letter.txt"), "").expect("write");
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("a.txt"), "1").expect("write");
    let held = crate::place::TEMPLATES_HELD
        .write()
        .expect("the templates' gate");
    let mut ctx = test_ctx();
    let start = Instant::now();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let until = Instant::now() + HANG;
    while ex.items.is_empty() {
        assert!(Instant::now() < until, "the folder never listed");
        ex.wake(&mut ctx);
        std::thread::yield_now();
    }
    quick(start, "Listing a folder");
    assert!(ex.templates.is_empty(), "no templates read yet");

    drop(held);
    let until = Instant::now() + HANG;
    while ex.templates.is_empty() {
        assert!(
            Instant::now() < until,
            "the next listing never took the templates"
        );
        ex.refresh(&mut ctx);
        ex.wake(&mut ctx);
        std::thread::yield_now();
    }
    assert_eq!(ex.templates[0].label, "Letter");
}

#[test]
fn a_window_reads_and_writes_its_settings_off_the_loop_while_the_state_file_does_not_answer() {
    let Some(_) = dead_home(
        "a_window_reads_and_writes_its_settings_off_the_loop_while_the_state_file_does_not_answer",
    ) else {
        return;
    };
    let file = repriseconf::statefile::path("explorer");
    std::fs::create_dir_all(file.parent().expect("a state dir")).expect("mkdir");
    let made = std::process::Command::new("mkfifo").arg(&file).status();
    assert!(made.is_ok_and(|s| s.success()), "mkfifo");
    let start = Instant::now();
    let settings = crate::settings::Settings::load();
    quick(start, "Reading the settings");
    assert_eq!(settings, crate::settings::Settings::default().clamped());

    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let _ = ex.run(Command::ToggleStatusBar, &mut ctx);
    let start = Instant::now();
    let closed = ex.close(&mut ctx);
    quick(start, "Closing with a settings change");
    assert!(!closed.quit, "the close waits for the write");
    // The read gave up on the file, so the write's own job waits for nothing.
    std::thread::sleep(Duration::from_millis(200));
    assert!(
        !ex.wake(&mut ctx).quit,
        "the close still waits for the write"
    );
}

#[test]
fn a_window_lists_while_the_users_mime_globs_do_not_answer() {
    let Some(_) = dead_home("a_window_lists_while_the_users_mime_globs_do_not_answer") else {
        return;
    };
    // The test session points the data home at a folder of its own.
    let mut ctx = test_ctx();
    let globs2 = reprisexdg::data_home()
        .expect("a data home")
        .join("mime/globs2");
    std::fs::create_dir_all(globs2.parent().expect("a mime dir")).expect("mkdir");
    let made = std::process::Command::new("mkfifo").arg(&globs2).status();
    assert!(made.is_ok_and(|s| s.success()), "mkfifo");
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("a.rpt"), "1").expect("write");
    let start = Instant::now();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    quick(start, "Opening a window");
    assert_eq!(ex.items.len(), 1, "the folder lists");

    std::fs::write(&globs2, "50:application/x-reprise-test:*.rpt\n").expect("answer the read");
    let typed = |ex: &Explorer| {
        ex.items.first().and_then(|it| it.mime.as_deref()) == Some("application/x-reprise-test")
    };
    let until = Instant::now() + HANG;
    while !typed(&ex) {
        assert!(
            Instant::now() < until,
            "the items kept the fallback's types"
        );
        ex.wake(&mut ctx);
        std::thread::yield_now();
    }
}

#[test]
fn a_zips_menu_and_a_drop_onto_it_wait_on_no_mime_apps_list() {
    let Some(_) = dead_home("a_zips_menu_and_a_drop_onto_it_wait_on_no_mime_apps_list") else {
        return;
    };
    let mut ctx = test_ctx();
    let (_t, zip, mut ex) = super::into_zip::zip_beside(&[("a.txt", "1")], &[], &mut ctx);
    let i = (ex.items.iter().position(|it| it.path == zip)).expect("the zip listed");
    stop(&mut ex);
    let start = Instant::now();
    let _ = ex.item_menu_state(i, &mut Default::default(), &mut ctx);
    assert_eq!(ex.entry_dir(i), Some(zip), "the zip takes a drop");
    quick(start, "The zip's menu and a drop onto it");
}

#[test]
fn a_folder_holding_a_zip_lists_while_the_mime_apps_list_does_not_answer() {
    let Some(_) =
        dead_home("a_folder_holding_a_zip_lists_while_the_mime_apps_list_does_not_answer")
    else {
        return;
    };
    let mut ctx = test_ctx();
    let mimeapps = reprisefs::props::user_mimeapps().expect("a config home");
    std::fs::create_dir_all(mimeapps.parent().expect("a config dir")).expect("mkdir");
    let _ = std::fs::remove_file(&mimeapps);
    let made = std::process::Command::new("mkfifo").arg(&mimeapps).status();
    assert!(made.is_ok_and(|s| s.success()), "mkfifo");
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("a.zip"), "").expect("write");
    let start = Instant::now();
    let ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    quick(start, "Listing a folder holding a zip");
    assert_eq!(ex.items.len(), 1, "the folder lists");
}

#[test]
fn a_folder_lists_its_types_while_the_users_mime_database_does_not_answer() {
    let Some(home) =
        dead_home("a_folder_lists_its_types_while_the_users_mime_database_does_not_answer")
    else {
        return;
    };
    let system = tempfile::tempdir().expect("a temp dir");
    let mime = system.path().join("mime");
    std::fs::create_dir_all(mime.join("text")).expect("mkdir");
    std::fs::write(mime.join("globs2"), "50:text/plain:*.txt\n").expect("write");
    let xml = "<mime-type type=\"text/plain\">\n<comment>Plain Words</comment>\n</mime-type>\n";
    std::fs::write(mime.join("text/plain.xml"), xml).expect("write");
    let exports = home.join(".local/share/flatpak/exports/share");
    // SAFETY: the child runs this one test, so nothing else reads the environment.
    unsafe {
        std::env::set_var(
            "XDG_DATA_DIRS",
            format!("{}:{}", exports.display(), system.path().display()),
        )
    };
    // The test session points the data home at a folder of its own.
    let mut ctx = test_ctx();
    let data_home = reprisexdg::data_home().expect("a data home");
    for at in [data_home, exports] {
        let fifo = at.join("mime/text/plain.xml");
        std::fs::create_dir_all(fifo.parent().expect("a type dir")).expect("mkdir");
        let made = std::process::Command::new("mkfifo").arg(&fifo).status();
        assert!(made.is_ok_and(|s| s.success()), "mkfifo");
    }
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("a.txt"), "1").expect("write");
    let start = Instant::now();
    let ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    quick(start, "Listing a text file");
    assert_eq!(ex.items.len(), 1, "the folder lists");
    assert_eq!(ex.items[0].kind, "Plain Words", "the system's description");
}

/// The sheet `ex` opens for its picked entry, past its read: its Opens with line.
fn sheet_opens_with(ex: &mut Explorer, ctx: &mut Ctx) -> Option<String> {
    ex.props = None;
    let start = Instant::now();
    ex.properties(ctx);
    while ex.props.is_none() {
        assert!(ex.dialog().is_none(), "the sheet opens, not a box");
        assert!(Instant::now() < start + HANG, "the sheet never opened");
        ex.wake(ctx);
        std::thread::yield_now();
    }
    quick(start, "Properties");
    ex.props.as_ref().and_then(|p| p.info.opens_with.clone())
}

#[test]
fn properties_of_a_local_file_open_while_the_mime_apps_list_does_not_answer() {
    let Some(_) =
        dead_home("properties_of_a_local_file_open_while_the_mime_apps_list_does_not_answer")
    else {
        return;
    };
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let mut ex = text_window(dir.path(), &mut ctx);
    ex.globs = std::sync::Arc::new(reprisefs::apps::MimeDb::parse(["50:text/plain:*.txt\n"]));
    let until = Instant::now() + HANG;
    while !ex.defaults_landed {
        assert!(Instant::now() < until, "the lists were never read");
        ex.defaults(&ctx);
        std::thread::yield_now();
    }
    stop(&mut ex);
    assert_eq!(
        sheet_opens_with(&mut ex, &mut ctx).as_deref(),
        Some("Editor"),
        "the last read of the lists"
    );

    let (hold, held) = std::sync::mpsc::channel::<()>();
    ex.defaults_read = Some(repriseapp::listjob::Job::spawn(None, move || {
        let _ = held.recv();
        reprisefs::props::Defaults::default()
    }));
    ex.defaults_landed = false;
    assert_eq!(
        sheet_opens_with(&mut ex, &mut ctx).as_deref(),
        Some(""),
        "blank before any read lands"
    );
    drop(hold);
    let named = |ex: &Explorer| ex.props.as_ref().and_then(|p| p.info.opens_with.clone());
    let until = Instant::now() + HANG;
    while named(&ex).as_deref() != Some("Editor") {
        assert!(
            Instant::now() < until,
            "the open sheet never named the program"
        );
        ex.wake(&mut ctx);
        std::thread::yield_now();
    }
}

/// A window over a folder holding `a.rpt`, `b.rpt` and `link` to `a.rpt`, typed by globs it
/// keeps, whose type only a FIFO under the data home describes; the FIFO's path.
fn home_typed_window(dir: &Path, ctx: &mut Ctx) -> (Explorer, PathBuf) {
    let system = dir.join("system");
    std::fs::create_dir(&system).expect("mkdir");
    // SAFETY: the child runs this one test, so nothing else reads the environment.
    unsafe { std::env::set_var("XDG_DATA_DIRS", &system) };
    // The test session points the data home at a folder of its own.
    let data_home = reprisexdg::data_home().expect("a data home");
    let described = data_home.join("mime/application/x-reprise-test.xml");
    std::fs::create_dir_all(described.parent().expect("a type dir")).expect("mkdir");
    let made = std::process::Command::new("mkfifo")
        .arg(&described)
        .status();
    assert!(made.is_ok_and(|s| s.success()), "mkfifo");
    let files = dir.join("files");
    std::fs::create_dir(&files).expect("mkdir");
    for name in ["a.rpt", "b.rpt"] {
        std::fs::write(files.join(name), "1").expect("write");
    }
    std::os::unix::fs::symlink("a.rpt", files.join("link")).expect("symlink");
    let mut ex = crate::tests::test_explorer(Place::Folder(files), ctx);
    // The window keeps these globs: a landing read would replace them.
    ex.globs = std::sync::Arc::new(reprisefs::apps::MimeDb::parse([
        "50:application/x-reprise-test:*.rpt\n",
    ]));
    ex.globs_landed = true;
    (ex, described)
}

/// Waits for the sheet `open` puts up, without a box and without waiting on the home.
fn sheet_of(ex: &mut Explorer, ctx: &mut Ctx, open: impl FnOnce(&mut Explorer, &mut Ctx)) {
    ex.props = None;
    let start = Instant::now();
    open(ex, ctx);
    while ex.props.is_none() {
        assert!(ex.dialog().is_none(), "the sheet opens, not a box");
        assert!(Instant::now() < start + HANG, "the sheet never opened");
        ex.wake(ctx);
        std::thread::yield_now();
    }
    quick(start, "Properties");
}

/// The text of label `id` on any of the open sheet's pages.
fn sheet_label(ex: &Explorer, id: &str) -> String {
    let p = ex.props.as_ref().expect("the sheet");
    let found = p.sheet.pages.iter().find_map(|f| f.item(id));
    match &found.expect("the label").control {
        reprisekit::controls::form::Control::Label { text, .. } => text.clone(),
        reprisekit::controls::form::Control::Lines(lines) => lines.join("\n"),
        other => panic!("{id} is a label, not {other:?}"),
    }
}

fn answer(described: &Path) {
    let xml = "<mime-type type=\"application/x-reprise-test\">\n<comment>R&D Report</comment>\n";
    std::fs::write(described, xml).expect("answer the read");
}

#[test]
fn properties_of_a_file_only_the_users_mime_database_types_open_while_it_does_not_answer() {
    let Some(_) = dead_home(
        "properties_of_a_file_only_the_users_mime_database_types_open_while_it_does_not_answer",
    ) else {
        return;
    };
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let (mut ex, described) = home_typed_window(dir.path(), &mut ctx);
    let a = (ex.items.iter().position(|it| it.name == "a.rpt")).expect("a.rpt listed");
    ex.sv.selection.set_only(Some(a));
    sheet_of(&mut ex, &mut ctx, |ex, ctx| drop(ex.properties(ctx)));
    assert_eq!(sheet_label(&ex, "v_type"), "", "blank before home answers");
    for _ in 0..3 {
        ex.wake(&mut ctx);
    }
    assert!(ex.type_read.is_some(), "a read is still out");
    assert_eq!(sheet_label(&ex, "v_type"), "", "still blank");

    answer(&described);
    let until = Instant::now() + HANG;
    while sheet_label(&ex, "v_type") != "R&&D Report" {
        assert!(
            Instant::now() < until,
            "the open sheet never named the type"
        );
        ex.wake(&mut ctx);
        std::thread::yield_now();
    }
    let p = ex.props.as_ref().expect("the sheet");
    assert_eq!(p.info.type_name, "R&D Report");
}

#[test]
fn properties_of_paths_and_a_symlink_open_while_home_alone_types_them() {
    let Some(_) = dead_home("properties_of_paths_and_a_symlink_open_while_home_alone_types_them")
    else {
        return;
    };
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let (mut ex, described) = home_typed_window(dir.path(), &mut ctx);
    let files = dir.path().join("files");
    let both = [files.join("a.rpt"), files.join("b.rpt")];
    sheet_of(&mut ex, &mut ctx, |ex, ctx| {
        drop(ex.open_paths_properties(&both, ctx))
    });
    let set = ex
        .props
        .as_ref()
        .and_then(|p| p.set.clone())
        .expect("a set");
    assert_eq!(set.type_text(), "All of type RPT File", "the generic type");

    sheet_of(&mut ex, &mut ctx, |ex, ctx| {
        drop(ex.open_path_properties(&files.join("a.rpt"), ctx))
    });
    assert_eq!(sheet_label(&ex, "v_type"), "", "blank before home answers");

    sheet_of(&mut ex, &mut ctx, |ex, ctx| {
        drop(ex.open_path_properties(&files.join("link"), ctx))
    });
    assert_eq!(sheet_label(&ex, "v_type"), "Shortcut");
    assert_eq!(
        sheet_label(&ex, "sc_type"),
        "",
        "the target's type is blank"
    );

    answer(&described);
    let until = Instant::now() + HANG;
    while sheet_label(&ex, "sc_type") != "R&&D Report" {
        assert!(
            Instant::now() < until,
            "the open sheet never named the target's type"
        );
        ex.wake(&mut ctx);
        std::thread::yield_now();
    }
}

/// The Type column's text of the entry named `name`, and its item's.
fn listed_type(ex: &Explorer, name: &str) -> (String, String) {
    let i = (ex.items.iter().position(|it| it.name == name)).expect(name);
    (ex.items[i].kind.clone(), ex.sv.entries[i].kind.clone())
}

fn pair(text: &str) -> (String, String) {
    (text.to_string(), text.to_string())
}

#[test]
fn a_folder_lists_at_once_while_home_alone_types_its_files_and_fills_the_type_in_later() {
    let Some(_) = dead_home(
        "a_folder_lists_at_once_while_home_alone_types_its_files_and_fills_the_type_in_later",
    ) else {
        return;
    };
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let (mut ex, described) = home_typed_window(dir.path(), &mut ctx);
    std::fs::write(dir.path().join("files/x.rbz"), "1").expect("write");
    let start = Instant::now();
    drop(ex.refresh(&mut ctx));
    quick(start, "Listing a folder home alone types");
    assert_eq!(
        listed_type(&ex, "a.rpt"),
        pair("RPT File"),
        "the generic type"
    );
    assert_eq!(listed_type(&ex, "b.rpt"), pair("RPT File"));
    assert_eq!(listed_type(&ex, "link"), pair("Shortcut"));
    for _ in 0..3 {
        ex.wake(&mut ctx);
    }
    assert!(ex.type_read.is_some(), "one read is out for both files");
    assert_eq!(listed_type(&ex, "a.rpt"), pair("RPT File"), "still generic");

    let files = dir.path().join("files");
    let link = (ex.items.iter().position(|it| it.name == "link")).expect("link");
    ex.sv.selection.set_only(Some(link));
    let start = Instant::now();
    ex.refresh_chrome(&mut ctx);
    quick(start, "The link's status");
    let want = format!("Location: {}", files.display());
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.status.panels[0].text == want);

    let by_type = ex.sv.fields.iter().position(|f| *f == Field::Kind);
    ex.sv.sort = Some((by_type.expect("a Type column"), true));
    ex.resort();
    let b = (ex.items.iter().position(|it| it.name == "b.rpt")).expect("b.rpt");
    ex.sv.selection.set_only(Some(b));
    assert_eq!(
        names(&ex),
        ["x.rbz", "a.rpt", "b.rpt", "link"],
        "RBZ File first"
    );

    answer(&described);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| {
        listed_type(ex, "b.rpt") == pair("R&D Report")
    });
    assert_eq!(listed_type(&ex, "a.rpt"), pair("R&D Report"));
    assert!(ex.items.iter().all(|it| it.describing.is_none()));
    assert_eq!(
        names(&ex),
        ["a.rpt", "b.rpt", "x.rbz", "link"],
        "sorted again"
    );
    let b = files.join("b.rpt");
    assert_eq!(
        ex.selection_paths(),
        std::slice::from_ref(&b),
        "the pick stays on b.rpt"
    );
    assert_eq!(ex.focused_path(), Some(b));
}

/// The names of the items and of their rows, which must agree.
fn names(ex: &Explorer) -> Vec<String> {
    let items: Vec<String> = ex.items.iter().map(|it| it.name.clone()).collect();
    let rows: Vec<String> = ex.sv.entries.iter().map(|e| e.name.clone()).collect();
    assert_eq!(items, rows, "each row shows its item");
    items
}

/// Types `text` into the Search field and lets it hold still.
fn narrow_to(ex: &mut Explorer, text: &str, ctx: &mut Ctx) {
    ex.search_focus();
    ex.navrow.search.clear();
    ex.navrow
        .search
        .key(reprisekit::textedit::EditKey::Insert(text.into()));
    let t0 = Instant::now();
    ex.follow_search_text(t0, ctx);
    drop(ex.follow_search_text(t0 + crate::search::NARROW_AFTER, ctx));
}

#[test]
fn a_row_the_search_field_hides_takes_its_type_once_home_answers() {
    let Some(_) = dead_home("a_row_the_search_field_hides_takes_its_type_once_home_answers") else {
        return;
    };
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let (mut ex, described) = home_typed_window(dir.path(), &mut ctx);
    drop(ex.refresh(&mut ctx));
    narrow_to(&mut ex, "a", &mut ctx);
    assert_eq!(names(&ex), ["a.rpt"]);

    answer(&described);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| {
        listed_type(ex, "a.rpt") == pair("R&D Report")
    });
    let whole = &ex.whole.as_ref().expect("the whole listing").listed.items;
    let b = whole.iter().find(|it| it.name == "b.rpt").expect("b.rpt");
    assert_eq!(
        (b.kind.as_str(), b.describing.as_deref()),
        ("R&D Report", None)
    );

    narrow_to(&mut ex, "", &mut ctx);
    assert_eq!(listed_type(&ex, "b.rpt"), pair("R&D Report"));
    assert!(ex.type_read.is_none(), "no second read");
}

#[test]
fn a_recycle_bin_row_and_its_sheet_take_their_type_once_home_answers() {
    let Some(_) = dead_home("a_recycle_bin_row_and_its_sheet_take_their_type_once_home_answers")
    else {
        return;
    };
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let (mut ex, described) = home_typed_window(dir.path(), &mut ctx);
    ex.delete_now(&[dir.path().join("files/a.rpt")], &[], &mut ctx);
    ex.finish_puts(&mut ctx);
    drop(ex.run(Command::GoTo(Place::RecycleBin), &mut ctx));
    assert_eq!(
        listed_type(&ex, "a.rpt"),
        pair("RPT File"),
        "the generic type"
    );
    let a = (ex.items.iter().position(|it| it.name == "a.rpt")).expect("a.rpt");
    ex.sv.selection.set_only(Some(a));
    sheet_of(&mut ex, &mut ctx, |ex, ctx| {
        drop(ex.run(Command::Properties, ctx))
    });
    assert_eq!(
        sheet_label(&ex, "v_type"),
        "RPT File",
        "the sheet waits too"
    );

    answer(&described);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| {
        sheet_label(ex, "v_type") == "R&D Report"
    });
    assert_eq!(listed_type(&ex, "a.rpt"), pair("R&D Report"));
}

#[test]
fn a_compressed_folder_lists_at_once_while_home_alone_types_its_files() {
    let Some(_) = dead_home("a_compressed_folder_lists_at_once_while_home_alone_types_its_files")
    else {
        return;
    };
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let (mut ex, described) = home_typed_window(dir.path(), &mut ctx);
    let files = dir.path().join("files");
    let made = std::process::Command::new("bsdtar")
        .current_dir(&files)
        .args(["-a", "-cf", "../pack.zip", "a.rpt"])
        .status()
        .expect("bsdtar runs");
    assert!(made.success());
    let zip = dir.path().join("pack.zip");
    let start = Instant::now();
    drop(ex.show(Place::Archive(zip, PathBuf::new()), &mut ctx));
    quick(start, "Listing a compressed folder home alone types");
    assert_eq!(
        listed_type(&ex, "a.rpt"),
        pair("RPT File"),
        "the generic type"
    );

    answer(&described);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| {
        listed_type(ex, "a.rpt") == pair("R&D Report")
    });
}
