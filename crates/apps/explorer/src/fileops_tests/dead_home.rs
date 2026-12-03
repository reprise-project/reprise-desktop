//! Actions on a home whose network mount stopped answering. Each test reruns itself in a child
//! process, whose test session gives it a home of its own; its `mimeapps.list` and
//! `user-dirs.dirs` turn into FIFOs once the window is up: a FIFO blocks its reader as a file on a
//! stopped mount does. A child still running after [`HANG`] is killed and fails its test.

use super::*;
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
