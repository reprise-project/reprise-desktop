//! The Default Programs page on a home whose network mount stopped answering. Each test reruns
//! itself in a child process with a config home of its own, whose `mimeapps.list` is a FIFO: it
//! blocks its reader as a file on a stopped mount does. A child still running after [`HANG`] is
//! killed and fails its test.

use super::*;
use std::time::{Duration, Instant};

const CHILD: &str = "SETTINGS_DEAD_HOME_CHILD";
const HANG: Duration = Duration::from_secs(30);

/// In the child, its `mimeapps.list`, made a FIFO; in the parent, runs test `name` in a child,
/// checks it passed in time, and returns None.
fn dead_home(name: &str) -> Option<PathBuf> {
    in_child(name)?;
    let list = reprisefs::props::user_mimeapps().expect("a config home");
    fifo(&list);
    Some(list)
}

/// Some in the child; in the parent, runs test `name` in a child, checks it passed in time, and
/// returns None.
fn in_child(name: &str) -> Option<()> {
    in_child_with(name, &[])
}

/// [`in_child`] with `env` set in the child too.
fn in_child_with(name: &str, env: &[(&str, &str)]) -> Option<()> {
    if std::env::var_os(CHILD).is_some() {
        return Some(());
    }
    let home = tempfile::tempdir().expect("a temp dir");
    let out = tempfile::NamedTempFile::new().expect("a temp file");
    let mut child = std::process::Command::new(std::env::current_exe().expect("this test"))
        .args(["--exact", &format!("tests::dead_home::{name}")])
        .env(CHILD, "1")
        .env("XDG_CONFIG_HOME", home.path().join("config"))
        .env("XDG_DATA_HOME", home.path().join("data"))
        .envs(env.iter().copied())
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

/// Makes `path` a FIFO in place of any file there.
fn fifo(path: &Path) {
    std::fs::create_dir_all(path.parent().expect("a parent")).expect("mkdir");
    let _ = std::fs::remove_file(path);
    let made = std::process::Command::new("mkfifo").arg(path).status();
    assert!(made.is_ok_and(|s| s.success()), "mkfifo");
}

/// Holds the home worker on a job it gave up on; the returned sender lets it go.
pub(super) fn stop_home(a: &mut SettingsApp) -> std::sync::mpsc::Sender<()> {
    let (go, gate) = std::sync::mpsc::channel::<()>();
    let held = a.home().send(move || {
        let _ = gate.recv();
    });
    assert_eq!(held.wait(Duration::ZERO), None);
    go
}

/// Lets a reader blocked on the FIFO `file` go: it reads `text`.
fn answer_with(file: &Path, text: &str) {
    let mut w = (std::fs::OpenOptions::new().write(true).open(file)).expect("open the FIFO");
    std::io::Write::write_all(&mut w, text.as_bytes()).expect("answer");
}

/// Lets a reader blocked on the FIFO `list` go: it reads it empty.
fn answer(list: &Path) {
    drop(std::fs::OpenOptions::new().write(true).open(list));
}

fn wake_until(a: &mut SettingsApp, what: &str, done: impl Fn(&SettingsApp) -> bool) {
    let until = Instant::now() + HANG;
    while !done(a) {
        assert!(Instant::now() < until, "{what}");
        a.wake();
        std::thread::yield_now();
    }
}

/// The close held for writes on home is past its wait.
fn close_wait_passed(a: &mut SettingsApp) {
    a.close_by = Some(Instant::now());
}

#[test]
fn the_default_programs_page_opens_while_the_lists_do_not_answer() {
    let Some(list) = dead_home("the_default_programs_page_opens_while_the_lists_do_not_answer")
    else {
        return;
    };
    let mut a = app("dead-home-page");
    a.open_page(Page::DefaultPrograms, None);
    let go = stop_home(&mut a);
    let start = Instant::now();
    a.ensure_defaults();
    assert!(start.elapsed() < HANG / 4, "the page waited on the lists");
    assert!(a.defaults.is_none() && a.defaults_read.is_some());

    go.send(()).expect("release");
    answer(&list);
    wake_until(&mut a, "the page never filled", |a| a.defaults.is_some());
}

#[test]
fn apply_on_default_programs_while_the_list_does_not_answer_lands_before_the_close() {
    let Some(list) = dead_home(
        "apply_on_default_programs_while_the_list_does_not_answer_lands_before_the_close",
    ) else {
        return;
    };
    let mut a = app("dead-home-apply");
    a.open_page(Page::DefaultPrograms, None);
    a.defaults = Some(defaultspage::tests::defaults());
    a.refill_defaults();
    if let Some(d) = a.defaults.as_mut() {
        d.set("text/plain", Some("zed.desktop"));
    }
    let go = stop_home(&mut a);
    let start = Instant::now();
    assert!(a.apply(), "the write is out");
    assert!(start.elapsed() < HANG / 4, "Apply waited on the list");
    assert!(a.hold_quit(), "the close waits for the write");
    assert!(!a.closed());

    go.send(()).expect("release");
    answer(&list);
    wake_until(&mut a, "the write never landed", |a| {
        a.defaults_writes.is_empty()
    });
    assert!(a.closed(), "the close is due");
    let text = std::fs::read_to_string(&list).expect("the list");
    assert!(text.contains("text/plain=zed.desktop"), "{text}");
    assert!(a.defaults.as_ref().is_some_and(|d| !d.dirty()));
}

/// A, B, then A again for one type while the list does not answer: the third Apply queues behind
/// B, though it equals the first, so A stays.
#[test]
fn apply_a_b_then_a_again_on_a_slow_list_keeps_the_last_choice() {
    let Some(list) = dead_home("apply_a_b_then_a_again_on_a_slow_list_keeps_the_last_choice")
    else {
        return;
    };
    let mut a = app("dead-home-aba");
    a.open_page(Page::DefaultPrograms, None);
    a.defaults = Some(defaultspage::tests::defaults());
    a.refill_defaults();
    let go = stop_home(&mut a);
    for id in ["zed.desktop", "vim.desktop", "zed.desktop"] {
        if let Some(d) = a.defaults.as_mut() {
            d.set("text/plain", Some(id));
        }
        assert!(a.apply(), "the write is out");
    }
    assert_eq!(a.defaults_writes.len(), 3, "each Apply is out");

    go.send(()).expect("release");
    answer(&list);
    wake_until(&mut a, "the writes never landed", |a| {
        a.defaults_writes.is_empty()
    });
    let text = std::fs::read_to_string(&list).expect("the list");
    assert!(text.contains("text/plain=zed.desktop"), "{text}");
}

/// OK with a Default Programs write held past the close's wait quits without it, once.
#[test]
fn a_close_held_for_a_write_quits_once_its_wait_passed() {
    let Some(_) = dead_home("a_close_held_for_a_write_quits_once_its_wait_passed") else {
        return;
    };
    let mut a = app("dead-home-close");
    a.open_page(Page::DefaultPrograms, None);
    a.defaults = Some(defaultspage::tests::defaults());
    a.refill_defaults();
    if let Some(d) = a.defaults.as_mut() {
        d.set("text/plain", Some("zed.desktop"));
    }
    let _held = stop_home(&mut a);
    assert!(a.apply(), "the write is out");
    assert!(a.hold_quit(), "the close waits for the write");
    close_wait_passed(&mut a);
    let until = Instant::now() + HANG;
    while !a.wake().quit {
        assert!(Instant::now() < until, "the close never ended");
        std::thread::yield_now();
    }
    assert!(!a.defaults_writes.is_empty(), "the write is still out");
}

/// The Pictures folder is looked up in the start scan's read of `user-dirs.dirs`, never read on
/// the loop: home's Pictures until that read lands, then the folder it names.
#[test]
fn the_pictures_folder_is_never_read_on_the_loop() {
    if in_child("the_pictures_folder_is_never_read_on_the_loop").is_none() {
        return;
    }
    let file = reprisefs::places::user_dirs_file();
    fifo(&file);
    let home = PathBuf::from(std::env::var_os("HOME").expect("a home"));
    let start = Instant::now();
    assert_eq!(
        wallpapers::pictures("Pictures"),
        Some(home.join("Pictures"))
    );
    wallpapers::start_dir();
    assert!(
        start.elapsed() < HANG / 4,
        "the loop waited on user-dirs.dirs"
    );

    let scan = std::thread::spawn(wallpapers::dirs);
    answer_with(&file, "XDG_PICTURES_DIR=\"$HOME/Pics\"\n");
    let dirs = scan.join().expect("the scan");
    assert!(dirs.contains(&home.join("Pics")), "{dirs:?}");
    assert_eq!(wallpapers::pictures("Pictures"), Some(home.join("Pics")));
}

#[test]
fn a_config_change_read_while_home_is_stuck_lands_on_a_wake() {
    let mut a = app("dead-home-config");
    std::fs::write(&a.path, "[taskbar]\nauto_hide = true\n").expect("write");
    let go = stop_home(&mut a);
    let start = Instant::now();
    assert!(!a.config_changed(), "nothing changes before the read lands");
    assert!(start.elapsed() < HANG / 4, "the loop waited on config.toml");
    assert!(!a.loaded.taskbar_auto_hide);

    go.send(()).expect("release");
    wake_until(&mut a, "the late read never landed", |a| {
        a.loaded.taskbar_auto_hide
    });
    assert!(a.config_text.contains("auto_hide"), "{}", a.config_text);
}

#[test]
fn a_config_read_that_lands_after_an_apply_leaves_the_applied_values() {
    let mut a = app("dead-home-config-apply");
    std::fs::write(&a.path, "").expect("write");
    let go = stop_home(&mut a);
    assert!(!a.config_changed());
    go.send(()).expect("release");
    let until = Instant::now() + HANG;
    while a.late.config.lock().expect("the slot").is_none() {
        assert!(Instant::now() < until, "the read never landed");
        std::thread::yield_now();
    }
    a.want.slow_keys = true;
    assert!(a.apply());
    a.wake();
    assert!(a.loaded.slow_keys && a.want.slow_keys);
}

#[test]
fn the_startup_list_read_while_home_is_stuck_lands_on_a_wake() {
    if in_child("the_startup_list_read_while_home_is_stuck_lands_on_a_wake").is_none() {
        return;
    }
    let mut a = app("dead-home-startup");
    let dir = a.user_autostart();
    std::fs::create_dir_all(&dir).expect("mkdir");
    std::fs::write(
        dir.join("late.desktop"),
        "[Desktop Entry]\nType=Application\nName=Late\nExec=true\n",
    )
    .expect("write");
    let go = stop_home(&mut a);
    let start = Instant::now();
    a.rescan();
    assert!(start.elapsed() < HANG / 4, "the loop waited on the scan");
    assert!(!a.entries.iter().any(|e| e.id == "late"));

    go.send(()).expect("release");
    wake_until(&mut a, "the late scan never landed", |a| {
        a.entries.iter().any(|e| e.id == "late")
    });
}

#[test]
fn a_startup_program_on_a_mount_that_does_not_answer_holds_no_save_and_its_mark_lands_later() {
    if in_child(
        "a_startup_program_on_a_mount_that_does_not_answer_holds_no_save_and_its_mark_lands_later",
    )
    .is_none()
    {
        return;
    }
    let mut a = app("dead-program");
    let dir = a.user_autostart();
    std::fs::create_dir_all(&dir).expect("mkdir");
    std::fs::write(
        dir.join("old.desktop"),
        "[Desktop Entry]\nType=Application\nName=Old\nExec=/opt/no-such-program\n",
    )
    .expect("write");
    let go = hold(a.programs());
    a.rescan();
    let row = |a: &SettingsApp| {
        let at = a.entries.iter().position(|e| e.id == "old");
        a.list.rows[at.expect("listed at once")].cells[0].clone()
    };
    assert_eq!(row(&a), "Old");

    a.want.slow_keys = true;
    assert!(a.apply());
    let written = std::fs::read_to_string(&a.path).expect("config.toml");
    assert!(written.contains("slow_keys"), "{written}");
    let colors = a.custom_colors;
    a.keep_state(|e| e.custom_colors(&colors));
    a.flush_writes(Instant::now() + HANG);
    assert!(!a.writes.pending(), "a close waits for no look");

    go.send(()).expect("release");
    wake_until(&mut a, "the mark never landed", |a| {
        row(a) == "Old (not found)"
    });
}

/// The app with its autostart folder in a temp dir, and Start the screen reader when I log on
/// ticked on a home that does not answer.
fn reader_logon_ticked_on_a_stuck_home(home: &Path) -> (SettingsApp, std::sync::mpsc::Sender<()>) {
    let mut a = app("dead-home-reader-logon");
    a.autostart_home = home.to_path_buf();
    let go = stop_home(&mut a);
    let at = Page::MagnifierFilters.index();
    a.sheet.pages[at].set_check(magnifierpage::READER_LOGON, true);
    let start = Instant::now();
    a.reader_logon_toggled();
    assert!(
        start.elapsed() < HANG / 4,
        "the loop waited on the autostart folder"
    );
    (a, go)
}

fn reader_logon_checked(a: &SettingsApp) -> Option<bool> {
    let page = &a.sheet.pages[Page::MagnifierFilters.index()];
    page.checked(magnifierpage::READER_LOGON)
}

#[test]
fn start_the_reader_at_logon_writes_its_entry_on_home_and_lists_it_once_home_answers() {
    let home = tempfile::tempdir().expect("a temp dir");
    let (mut a, go) = reader_logon_ticked_on_a_stuck_home(home.path());
    let file = (a.user_autostart()).join(format!("{}.desktop", autostart::READER));
    assert!(
        !file.exists(),
        "the entry is written on home, not on the loop"
    );
    assert_eq!(reader_logon_checked(&a), Some(true), "the tick stays");
    a.show_reader();
    assert_eq!(
        reader_logon_checked(&a),
        Some(true),
        "a reader poll keeps the tick"
    );

    go.send(()).expect("release");
    wake_until(&mut a, "the late write never landed", |a| {
        a.entries.iter().any(|e| e.id == autostart::READER)
    });
    assert!(file.exists());
    assert_eq!(reader_logon_checked(&a), Some(true));
    assert!(!a.error.is_shown());
}

/// The untick runs while the tick's write has landed on home but not on the sheet, which still
/// lists no entry.
#[test]
fn start_the_reader_at_logon_unticked_before_its_late_write_is_taken_in_ends_unticked() {
    let home = tempfile::tempdir().expect("a temp dir");
    let (mut a, go) = reader_logon_ticked_on_a_stuck_home(home.path());
    go.send(()).expect("release");
    let until = Instant::now() + HANG;
    while !a.home().idle() {
        assert!(Instant::now() < until, "the tick's write never ran");
        std::thread::yield_now();
    }

    let at = Page::MagnifierFilters.index();
    a.sheet.pages[at].set_check(magnifierpage::READER_LOGON, false);
    a.reader_logon_toggled();
    wake_until(&mut a, "the untick never landed", |a| {
        a.reader_logon_due.is_none()
    });
    assert!(!autostart::reader_at_logon(&a.entries, &a.desktops));
    assert_eq!(reader_logon_checked(&a), Some(false));
}

#[test]
fn start_the_reader_at_logon_says_a_late_failure_once_it_lands() {
    let home = tempfile::tempdir().expect("a temp dir");
    std::fs::write(home.path().join("autostart"), "").expect("a file where the folder goes");
    let (mut a, go) = reader_logon_ticked_on_a_stuck_home(home.path());
    assert!(!a.error.is_shown());

    go.send(()).expect("release");
    wake_until(&mut a, "the late failure never landed", |a| {
        a.error.is_shown() && reader_logon_checked(a) == Some(false)
    });
}

fn set_reader_logon(a: &mut SettingsApp, on: bool) {
    let at = Page::MagnifierFilters.index();
    a.sheet.pages[at].set_check(magnifierpage::READER_LOGON, on);
    a.reader_logon_toggled();
}

#[test]
fn a_close_waits_for_start_the_reader_at_logon_out_on_a_stuck_home() {
    let home = tempfile::tempdir().expect("a temp dir");
    let (mut a, go) = reader_logon_ticked_on_a_stuck_home(home.path());
    assert!(a.writes.pending(), "the tick is a write a close waits for");
    assert!(!a.quit_now(true), "the close waits for the write");

    go.send(()).expect("release");
    wake_until(&mut a, "the close never ended", |a| a.closed());
    let file = (a.user_autostart()).join(format!("{}.desktop", autostart::READER));
    assert!(file.exists());
}

#[test]
fn the_first_of_two_reader_at_logon_writes_landing_together_says_it_failed() {
    let home = tempfile::tempdir().expect("a temp dir");
    let blocker = home.path().join("autostart");
    std::fs::write(&blocker, "").expect("a file where the folder goes");
    let (mut a, go) = reader_logon_ticked_on_a_stuck_home(home.path());
    drop(a.home().send(move || std::fs::remove_file(&blocker)));
    set_reader_logon(&mut a, false);

    go.send(()).expect("release");
    let until = Instant::now() + HANG;
    while !a.home().idle() {
        assert!(Instant::now() < until, "the writes never ran");
        std::thread::yield_now();
    }
    a.wake();
    assert!(a.error.is_shown(), "the tick's failure is said");
}

#[test]
fn start_the_reader_at_logon_keeps_the_last_choice_while_a_later_write_is_out() {
    let home = tempfile::tempdir().expect("a temp dir");
    let mut a = app("dead-home-reader-logon-three");
    a.autostart_home = home.path().to_path_buf();
    set_reader_logon(&mut a, true);
    assert!(autostart::reader_at_logon(&a.entries, &a.desktops));
    let first = stop_home(&mut a);
    set_reader_logon(&mut a, false);
    let rest = stop_home(&mut a);
    set_reader_logon(&mut a, true);
    set_reader_logon(&mut a, false);

    first.send(()).expect("release");
    wake_until(&mut a, "the first untick was never taken in", |a| {
        a.writes.reader_logon_out() == 2
    });
    a.show_reader();
    assert_eq!(reader_logon_checked(&a), Some(false), "the last choice");

    rest.send(()).expect("release");
    wake_until(&mut a, "the later writes never landed", |a| {
        a.reader_logon_due.is_none()
    });
    assert!(!autostart::reader_at_logon(&a.entries, &a.desktops));
    assert_eq!(reader_logon_checked(&a), Some(false));
}

#[test]
fn start_the_reader_at_logon_unticked_writes_no_override_for_an_entry_a_session_unit_starts() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).expect("mkdir");
    let orca = bin.join(reprisefs::screenreader::PROGRAM);
    std::fs::write(&orca, "#!/bin/sh\n").expect("write");
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&orca, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    let system = dir.path().join("xdg");
    std::fs::create_dir_all(system.join("autostart")).expect("mkdir");
    std::fs::write(
        system.join("autostart/orca-autostart.desktop"),
        format!(
            "[Desktop Entry]\nType=Application\nName=Orca\nExec={}\nX-GNOME-HiddenUnderSystemd=true\n",
            orca.display()
        ),
    )
    .expect("write");
    let mut a = app("reader-logon-session-unit");
    a.autostart_home = dir.path().join("home");
    a.autostart_config_dirs = vec![system];
    let unit_program = std::fs::canonicalize(&orca).expect("canonical");
    a.session_units = std::collections::HashSet::from([unit_program]);

    set_reader_logon(&mut a, false);
    let file = a.user_autostart().join("orca-autostart.desktop");
    assert!(!file.exists(), "a session unit's entry gets no override");
    assert!(!a.error.is_shown());
}

#[test]
fn the_cursor_preview_is_blank_until_its_pointers_land() {
    let mut a = app("dead-home-cursor");
    let ground = (Color::rgb(0xFF, 0xFF, 0xFF), Color::rgb(0, 0, 0));
    let go = stop_home(&mut a);
    let start = Instant::now();
    a.refresh_preview(ground, 1);
    assert!(start.elapsed() < HANG / 4, "the loop waited on the theme");
    assert!(a.pointers.is_none() && a.preview_for.is_some());

    go.send(()).expect("release");
    wake_until(&mut a, "the pointers never landed", |a| {
        a.pointers.is_some()
    });
    assert!(a.preview_for.is_none(), "the preview draws again");
    a.refresh_preview(ground, 1);
    assert!(a.preview_for.is_some());
}

#[test]
fn a_config_reread_and_the_pointer_load_left_while_home_is_stuck_both_land() {
    let mut a = app("dead-home-two-reads");
    std::fs::write(&a.path, "[taskbar]\nauto_hide = true\n").expect("write");
    let ground = (Color::rgb(0xFF, 0xFF, 0xFF), Color::rgb(0, 0, 0));
    let go = stop_home(&mut a);
    assert!(!a.config_changed());
    a.refresh_preview(ground, 1);
    go.send(()).expect("release");
    wake_until(&mut a, "a read left behind never landed", |a| {
        a.loaded.taskbar_auto_hide && a.pointers.is_some()
    });
}

#[test]
fn forget_layouts_while_home_is_stuck_shows_them_gone_and_removes_them_once_it_answers() {
    let mut a = app("dead-home-forget");
    a.display.layouts = tmp("dead-home-forget").join("displays.toml");
    std::fs::write(&a.display.layouts, "[[layouts]]\n").expect("write");
    a.display.model.layouts_saved = true;
    let go = stop_home(&mut a);
    let start = Instant::now();
    a.forget_layouts();
    assert!(start.elapsed() < HANG / 4, "the loop waited on the removal");
    assert!(!a.display.model.layouts_saved);
    assert!(a.writes.pending(), "a close waits for the removal");

    go.send(()).expect("release");
    let until = Instant::now() + HANG;
    while a.display.layouts.exists() {
        assert!(Instant::now() < until, "the layouts were never removed");
        std::thread::yield_now();
    }
}

/// Holds `home` on a job it gave up on; the returned sender lets it go.
fn hold(home: &reprisexdg::worker::Worker) -> std::sync::mpsc::Sender<()> {
    let (go, gate) = std::sync::mpsc::channel::<()>();
    let held = home.send(move || {
        let _ = gate.recv();
    });
    assert_eq!(held.wait(Duration::ZERO), None);
    go
}

fn cursor_rows(a: &SettingsApp) -> usize {
    let page = &a.sheet.pages[Page::Cursor.index()];
    match page.item("cursor_theme").map(|i| &i.control) {
        Some(form::Control::Combo(c)) => c.items.len(),
        _ => panic!("the Cursor page has its theme combo"),
    }
}

#[test]
fn themes_that_land_late_fill_the_lists_and_leave_the_focus_and_an_open_list() {
    let mut a = app("dead-home-themes-in-place");
    let cursor = Page::Cursor.index();
    let page = &mut a.sheet.pages[cursor];
    page.focus_id("cursor_theme");
    if let Some(form::Control::Combo(c)) = page.item_mut("cursor_theme").map(|i| &mut i.control) {
        assert!(c.toggle(), "the list opens");
    }
    let themes = homeread::Themes {
        cursors: vec!["Alpha".into(), "Beta".into(), "Gamma".into()],
        ..Default::default()
    };
    a.themes_read(&themes);
    let page = &a.sheet.pages[cursor];
    assert_eq!(cursor_rows(&a), 4, "the default row and three themes");
    assert_eq!(
        page.focus().map(|i| page.items[i].id),
        Some("cursor_theme"),
        "the focus stays"
    );
    let open = match page.item("cursor_theme").map(|i| &i.control) {
        Some(form::Control::Combo(c)) => c.open,
        _ => None,
    };
    assert_eq!(open, Some(0), "the list stays open on the default row");
}

#[test]
fn a_start_on_a_home_that_does_not_answer_shows_the_defaults_until_config_and_themes_land() {
    let path = tmp("dead-home-start").join("config.toml");
    std::fs::write(&path, "[taskbar]\nauto_hide = true\n").expect("write");
    let wake = Arc::default();
    let home = homeread::worker(&wake);
    let go = hold(&home);
    let start = Instant::now();
    let mut a = SettingsApp::open_on(home, wake, path, "us".into());
    assert!(start.elapsed() < HANG / 4, "the start waited on home");
    assert!(
        !a.loaded.taskbar_auto_hide,
        "the defaults until config.toml lands"
    );
    assert_eq!(
        cursor_rows(&a),
        1,
        "only the default row until the themes land"
    );
    go.send(()).expect("release");
    let themes = homeread::Themes::read();
    wake_until(&mut a, "config.toml and the themes never landed", |a| {
        a.loaded.taskbar_auto_hide && cursor_rows(a) == 1 + themes.cursors.len()
    });
    assert!(!a.config_unread);
    assert!(a.config_text.contains("auto_hide"), "{}", a.config_text);
}

#[test]
fn the_saved_layouts_read_at_an_output_change_while_home_is_stuck_land_on_a_wake() {
    let mut a = app("dead-home-layouts");
    a.display.layouts = tmp("dead-home-layouts-file").join("displays.toml");
    std::fs::write(&a.display.layouts, "[[layouts]]\n").expect("write");
    let go = stop_home(&mut a);
    let start = Instant::now();
    let dp = repriseapp::heads::Head {
        name: "DP-1".into(),
        enabled: true,
        ..Default::default()
    };
    a.heads_changed(vec![dp], &mut Default::default());
    assert!(start.elapsed() < HANG / 4, "the loop waited on the layouts");
    assert!(
        !a.display.model.layouts_saved,
        "not known until the read lands"
    );
    go.send(()).expect("release");
    wake_until(&mut a, "the layouts never landed", |a| {
        a.display.model.layouts_saved
    });
    assert_eq!(a.display.layouts_text, "[[layouts]]\n");
}

#[test]
fn a_layouts_read_that_lands_after_the_sheet_saved_them_leaves_them_saved() {
    let mut a = app("dead-home-layouts-mark");
    a.display.layouts = tmp("dead-home-layouts-mark-file").join("displays.toml");
    let go = stop_home(&mut a);
    a.reread_layouts();
    a.mark_layouts(true);
    go.send(()).expect("release");
    let until = Instant::now() + HANG;
    while a.late.layouts.lock().expect("the slot").is_none() {
        assert!(Instant::now() < until, "the read never landed");
        std::thread::yield_now();
    }
    a.wake();
    assert!(a.display.model.layouts_saved, "the older read is dropped");
}

/// Waits until the late layouts read landed in its slot.
fn layouts_landed(a: &SettingsApp) {
    let until = Instant::now() + HANG;
    while a.late.layouts.lock().expect("the slot").is_none() {
        assert!(Instant::now() < until, "the read never landed");
        std::thread::yield_now();
    }
}

#[test]
fn use_my_display_settings_waiting_on_a_layouts_read_the_sheet_made_stale_is_dropped() {
    let mut a = app("dead-home-login-due");
    a.display.layouts = tmp("dead-home-login-due-file").join("displays.toml");
    let go = stop_home(&mut a);
    a.login_use_displays();
    assert_eq!(a.display.login_due, Some(0), "it waits for the layouts");
    a.mark_layouts(true);
    go.send(()).expect("release");
    layouts_landed(&a);
    a.wake();
    assert_eq!(a.display.login_due, None, "a later read does not run it");
    assert!(!a.error.is_shown(), "it did not run");
}

#[test]
fn use_my_display_settings_outlasts_a_layouts_read_asked_before_it() {
    let mut a = app("dead-home-login-older");
    a.display.layouts = tmp("dead-home-login-older-file").join("displays.toml");
    let go = stop_home(&mut a);
    a.mark_layouts(true);
    a.login_use_displays();
    assert_eq!(a.display.login_due, Some(1));
    // A read asked before the mark, landing first.
    *a.late.layouts.lock().expect("the slot") = Some((0, (false, String::new())));
    a.wake();
    assert_eq!(
        a.display.login_due,
        Some(1),
        "an older read leaves it waiting"
    );
    go.send(()).expect("release");
    layouts_landed(&a);
    a.wake();
    assert_eq!(a.display.login_due, None);
    // With no screens listed, running it says so.
    assert!(a.error.is_shown(), "the read it waited on ran it");
}

#[test]
fn a_custom_colour_edited_before_the_state_file_lands_goes_onto_its_palette() {
    use reprisekit::theme::Color;
    let dir = tmp("dead-home-colours-state");
    let state = dir.join("settings.toml");
    let mut kept = [Color::rgb(0x10, 0x20, 0x30); reprisekit::controls::colordlg::CUSTOM];
    kept[3] = Color::rgb(0x40, 0x50, 0x60);
    crate::winstate::save_custom_colors(&state, &kept);
    let mut a = app("dead-home-colours");
    a.state_path = Some(state.clone());
    let go = stop_home(&mut a);
    let (saved, _) = a.read_state(state.clone(), dir.join("compositor.toml"));
    a.custom_colors = saved.custom_colors;
    assert!(a.state_unread.is_some());
    let mut edited = a.custom_colors;
    edited[0] = Color::rgb(0xFF, 0, 0);
    a.set_custom_colors(edited);
    assert_eq!(
        crate::winstate::read_all(&state).custom_colors,
        kept,
        "nothing is written before the read lands"
    );
    go.send(()).expect("release");
    wake_until(&mut a, "the state file never landed", |a| {
        a.state_unread.is_none()
    });
    let mut want = kept;
    want[0] = Color::rgb(0xFF, 0, 0);
    assert_eq!(a.custom_colors, want);
    writes_landed(&mut a);
    assert_eq!(crate::winstate::read_all(&state).custom_colors, want);
}

/// Whether control `id` on `page` takes input.
fn lit(a: &SettingsApp, page: Page, id: &str) -> bool {
    match a.sheet.pages[page.index()].item(id).map(|i| &i.control) {
        Some(form::Control::Radio { enabled, .. } | form::Control::Button { enabled, .. }) => {
            *enabled
        }
        other => panic!("{id} is a radio or button: {other:?}"),
    }
}

#[test]
fn the_proxy_rows_stay_greyed_until_the_proxy_file_lands() {
    let mut a = app("dead-home-proxy");
    a.proxy.file = tmp("dead-home-proxy-file").join(reprisefs::proxy::FILE);
    std::fs::write(&a.proxy.file, "http_proxy=http://proxy.lan:3128\n").expect("write");
    let go = stop_home(&mut a);
    let start = Instant::now();
    a.read_proxy();
    assert!(
        start.elapsed() < HANG / 4,
        "the loop waited on the proxy file"
    );
    let radios = [pages::PROXY_NONE, pages::PROXY_MANUAL, pages::PROXY_AUTO];
    let checked = |a: &SettingsApp, id| a.sheet.pages[Page::Network.index()].checked(id);
    for id in radios {
        assert!(!lit(&a, Page::Network, id), "{id} greyed until read");
        assert_eq!(checked(&a, id), Some(false), "{id} unchecked until read");
    }
    a.revert();
    for id in radios {
        assert!(!lit(&a, Page::Network, id), "{id} greyed after Cancel");
    }
    assert!(a.apply());
    assert_eq!(
        std::fs::read_to_string(&a.proxy.file).expect("the file"),
        "http_proxy=http://proxy.lan:3128\n",
        "Apply leaves the unread file alone"
    );

    go.send(()).expect("release");
    wake_until(&mut a, "the proxy file never landed", |a| {
        lit(a, Page::Network, pages::PROXY_MANUAL)
    });
    assert_eq!(a.proxy.loaded.mode, reprisefs::proxy::Mode::Manual);
    assert!(!a.proxy_dirty());
}

#[test]
fn quick_launch_add_stays_greyed_until_the_folder_lands() {
    let mut a = app("dead-home-quick");
    let dir = tmp("dead-home-quick-dir");
    std::fs::write(
        dir.join("notes.desktop"),
        "[Desktop Entry]\nType=Application\nName=Notes\nExec=reprise-notes\n",
    )
    .expect("write");
    a.quick_dir = Some(dir);
    let go = stop_home(&mut a);
    let start = Instant::now();
    a.quick_reload(None);
    assert!(start.elapsed() < HANG / 4, "the loop waited on the folder");
    assert!(
        !lit(&a, Page::StartMenu, quickpage::ADD),
        "greyed until listed"
    );
    assert!(a.quick.is_empty());

    go.send(()).expect("release");
    wake_until(&mut a, "the folder never landed", |a| {
        lit(a, Page::StartMenu, quickpage::ADD)
    });
    let names: Vec<_> = a.quick.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names, ["Notes"]);
}

#[test]
fn a_program_button_stays_greyed_until_its_entry_lands() {
    let mut a = app("dead-home-links");
    let dir = tmp("dead-home-links-apps");
    std::fs::write(
        dir.join("reprise-sound.desktop"),
        "[Desktop Entry]\nType=Application\nName=Sounds\nExec=reprise-sound\n",
    )
    .expect("write");
    a.app_dirs = vec![dir];
    let go = stop_home(&mut a);
    let start = Instant::now();
    a.find_links();
    assert!(start.elapsed() < HANG / 4, "the loop waited on the entries");
    assert!(!lit(&a, Page::Sound, pages::AUDIO_DEVICES));
    a.themes_read(&homeread::Themes::default());
    assert!(
        !lit(&a, Page::Sound, pages::AUDIO_DEVICES),
        "a rebuilt Sound page keeps it greyed"
    );

    go.send(()).expect("release");
    wake_until(&mut a, "the entries never landed", |a| {
        lit(a, Page::Sound, pages::AUDIO_DEVICES)
    });
}

#[test]
fn a_program_button_starts_the_entry_read_off_the_loop_and_nothing_before_it_lands() {
    let mut a = app("dead-home-open");
    let dir = tmp("dead-home-open-apps");
    let entry = dir.join("reprise-sound.desktop");
    std::fs::write(
        &entry,
        "[Desktop Entry]\nType=Application\nName=Sounds\nExec=reprise-sound\n",
    )
    .expect("write");
    a.app_dirs = vec![dir];
    let go = stop_home(&mut a);
    a.find_links();
    let r = a.open_program("reprise-sound.desktop", &[]);
    assert!(r.spawn.is_empty(), "nothing starts before the entry lands");

    go.send(()).expect("release");
    wake_until(&mut a, "the entries never landed", |a| {
        lit(a, Page::Sound, pages::AUDIO_DEVICES)
    });
    std::fs::remove_file(&entry).expect("remove");
    let r = a.open_program("reprise-sound.desktop", &[]);
    assert_eq!(
        r.spawn,
        [vec![std::ffi::OsString::from("reprise-sound")]],
        "the entry read off the loop starts it"
    );
}

#[test]
fn a_programs_name_shows_once_its_entry_lands() {
    if in_child("a_programs_name_shows_once_its_entry_lands").is_none() {
        return;
    }
    let data = reprisexdg::data_home().expect("a data home");
    let apps = data.join("applications");
    std::fs::create_dir_all(&apps).expect("mkdir");
    std::fs::write(
        apps.join("org.example.Talk.desktop"),
        "[Desktop Entry]\nType=Application\nName=Talk\nExec=talk\n",
    )
    .expect("write");
    let dir = tmp("dead-home-names");
    std::fs::write(
        dir.join("config.toml"),
        "[[global_shortcuts]]\napp = \"org.example.Talk\"\nid = \"talk\"\n\
         description = \"Hold to talk\"\nkeys = \"Pause\"\n",
    )
    .expect("write");
    let mut a = SettingsApp::open(dir.join("config.toml"), "us".into());
    a.app_names.clear();
    let go = stop_home(&mut a);
    let start = Instant::now();
    a.read_app_names();
    assert!(start.elapsed() < HANG / 4, "the loop waited on the entries");
    assert!(a.app_names.is_empty());

    go.send(()).expect("release");
    wake_until(&mut a, "the names never landed", |a| {
        a.app_names.get("org.example.Talk").map(String::as_str) == Some("Talk")
    });
    let n = a.want.shortcuts.len();
    assert_eq!(a.shortcuts.rows[n].cells[1], "Talk: Hold to talk");
}

#[test]
fn the_page_kept_at_a_focus_out_while_home_is_stuck_lands_once_it_answers() {
    let mut a = app("dead-home-page");
    let state = tmp("dead-home-page-state").join("settings.toml");
    a.state_path = Some(state.clone());
    let mut ctx = test_ctx();
    let go = stop_home(&mut a);
    let start = Instant::now();
    a.open_page(Page::TextKeys, None);
    a.event(MAIN, Event::Focus(false), &mut ctx);
    a.open_page(Page::Mouse, None);
    a.event(MAIN, Event::Focus(false), &mut ctx);
    assert!(
        start.elapsed() < HANG / 4,
        "the loop waited on the state file"
    );
    assert!(!state.exists(), "nothing is written while home is stuck");

    go.send(()).expect("release");
    writes_landed(&mut a);
    assert_eq!(crate::winstate::page(&state), Some(Page::Mouse));
}

#[test]
fn a_close_waits_for_the_state_write_out_and_quits_once_it_lands() {
    let mut a = app("dead-home-close-state");
    let state = tmp("dead-home-close-state-file").join("settings.toml");
    a.state_path = Some(state.clone());
    let go = stop_home(&mut a);
    a.open_page(Page::Mouse, None);
    assert!(!a.quit_now(true), "the close waits for the write");
    assert!(!a.closed());

    go.send(()).expect("release");
    wake_until(&mut a, "the close never ended", |a| a.closed());
    assert!(a.quit_now(true));
    assert_eq!(crate::winstate::page(&state), Some(Page::Mouse));
}

#[test]
fn a_close_held_for_a_state_write_quits_without_it_once_its_wait_passed() {
    let mut a = app("dead-home-close-state-late");
    let state = tmp("dead-home-close-state-late-file").join("settings.toml");
    a.state_path = Some(state.clone());
    let _held = stop_home(&mut a);
    a.open_page(Page::Mouse, None);
    assert!(!a.quit_now(true), "the close waits for the write");
    close_wait_passed(&mut a);
    let until = Instant::now() + HANG;
    while !a.wake().quit {
        assert!(Instant::now() < until, "the close never ended");
        std::thread::yield_now();
    }
    assert!(a.writes.pending(), "the write is still out");
    assert!(!state.exists());
}

/// Holds the home worker on a job no wait gave up on; the returned sender lets it go.
fn busy_home(a: &mut SettingsApp) -> std::sync::mpsc::Sender<()> {
    let (go, gate) = std::sync::mpsc::channel::<()>();
    drop(a.home().send(move || {
        let _ = gate.recv();
    }));
    go
}

fn says_home_does_not_answer(a: &SettingsApp) -> bool {
    let text = reprisekit::tr!("apply-home-does-not-answer");
    a.error.boxes().any(|b| b.fields.text == text)
}

#[test]
fn apply_past_its_wait_says_home_does_not_answer_and_a_later_apply_writes_once() {
    let path = tmp("dead-home-apply-config").join("config.toml");
    std::fs::write(&path, "").expect("write");
    let mut a = SettingsApp::open(path.clone(), "us".into());
    a.want.slow_keys = true;
    let go = busy_home(&mut a);
    let start = Instant::now();
    assert!(!a.apply());
    let waited = start.elapsed();
    assert!(
        waited >= crate::applyjob::WRITE_WAIT && waited < HANG / 4,
        "Apply waits its bound: {waited:?}"
    );
    assert!(says_home_does_not_answer(&a));
    assert!(
        a.dirty() && !a.loaded.slow_keys,
        "the change stays unapplied"
    );

    go.send(()).expect("release");
    wake_until(&mut a, "the write never answered", home_idle);
    assert_eq!(
        std::fs::read_to_string(&path).expect("read"),
        "",
        "nothing is written once Apply gave up"
    );
    assert!(a.dirty() && !a.loaded.slow_keys);
    let sent = a.late.writes_sent;
    assert!(a.apply());
    assert_eq!(a.late.writes_sent, sent + 1, "written once");
    let text = std::fs::read_to_string(&path).expect("read");
    assert!(text.contains("slow_keys = true"), "{text}");
}

fn home_idle(a: &SettingsApp) -> bool {
    a.home.as_ref().is_none_or(|h| h.idle())
}

#[test]
fn ok_while_home_is_stuck_keeps_the_sheet_open_and_the_given_up_writes_leave_the_newer_values() {
    let path = tmp("dead-home-apply-stale").join("config.toml");
    std::fs::write(&path, "").expect("write");
    let mut a = SettingsApp::open(path.clone(), "us".into());
    a.want.slow_keys = true;
    let go = busy_home(&mut a);
    assert!(!a.apply());
    a.want.slow_keys = false;
    a.want.mouse_keys = true;
    let start = Instant::now();
    a.sheet_event(propsheet::Event::Ok);
    assert!(start.elapsed() < HANG / 4, "OK waits its bound only");
    assert!(a.display.pending.is_none(), "the sheet stays open");
    assert!(says_home_does_not_answer(&a));

    go.send(()).expect("release");
    wake_until(&mut a, "the writes never answered", home_idle);
    assert!(
        !a.loaded.slow_keys && !a.loaded.mouse_keys,
        "the given-up writes applied nothing"
    );
    assert_eq!(std::fs::read_to_string(&path).expect("read"), "");
    assert!(
        a.want.mouse_keys && !a.want.slow_keys,
        "the newer values stay"
    );
    assert!(a.apply());
    let text = std::fs::read_to_string(&path).expect("read");
    assert!(
        text.contains("mouse_keys = true") && !text.contains("slow_keys"),
        "{text}"
    );
}

/// config.toml's edit, holding after the job committed until the returned sender lets it go.
fn held_edit(
    edit: impl FnOnce(&str) -> Result<String, String> + Send + 'static,
) -> (std::sync::mpsc::Sender<()>, crate::applyjob::ConfigEdit) {
    let (go, gate) = std::sync::mpsc::channel::<()>();
    let held = move |text: &str| {
        let _ = gate.recv();
        edit(text)
    };
    (go, Box::new(held))
}

#[test]
fn a_press_committed_before_its_bound_lands_every_part_and_holds_the_close_until_then() {
    use crate::applyjob::{Pressed, Sent, Writes};
    let dir = tmp("dead-home-commit");
    let path = dir.join("config.toml");
    std::fs::write(&path, "").expect("write");
    let mut a = SettingsApp::open(path.clone(), "us".into());
    a.want.slow_keys = true;
    let (want, loaded) = (a.want.clone(), a.loaded.clone());
    let (go, edit) = held_edit(move |text| model::save(text, &want, &loaded));
    let conf = dir.join("locale.conf");
    let choice = reprisefs::region::Choice {
        language: "de_DE.UTF-8".into(),
        formats: None,
    };
    let writes = Writes {
        config: Some((path.clone(), edit)),
        region: Some((conf.clone(), choice.clone())),
        ..Writes::default()
    };
    let sent = Sent {
        want: Some(a.want.clone()),
        region: Some(choice),
        ..Sent::default()
    };
    assert_eq!(a.write_home(writes, sent), Pressed::Landing);
    assert!(
        !says_home_does_not_answer(&a),
        "no box for writes under way"
    );
    assert!(!a.quit_now(true), "the close waits for the writes");

    go.send(()).expect("release");
    let until = Instant::now() + HANG;
    while !a.wake().quit {
        assert!(Instant::now() < until, "the close never ended");
        std::thread::yield_now();
    }
    assert!(
        a.loaded.slow_keys && !a.dirty(),
        "the sheet shows it applied"
    );
    let text = std::fs::read_to_string(&path).expect("read");
    assert!(text.contains("slow_keys = true"), "{text}");
    let locale = std::fs::read_to_string(&conf).expect("the later part landed too");
    assert!(locale.contains("de_DE.UTF-8"), "{locale}");
}

#[test]
fn a_restore_landing_after_its_reread_was_dropped_shows_the_defaults() {
    use crate::applyjob::{Pressed, Sent, Writes};
    let path = tmp("dead-home-restore-late").join("config.toml");
    std::fs::write(&path, "[accessibility]\nslow_keys = true\n").expect("write");
    let mut a = SettingsApp::open(path.clone(), "us".into());
    assert!(a.want.slow_keys);
    let (go, edit) = held_edit(|_| Ok(String::new()));
    let writes = Writes {
        config: Some((path.clone(), edit)),
        ..Writes::default()
    };
    assert_eq!(a.write_home(writes, Sent::default()), Pressed::Landing);
    assert!(!a.config_changed(), "the reread is left behind the write");

    go.send(()).expect("release");
    wake_until(&mut a, "the writes never landed", |a| {
        !a.writes_late() && home_idle(a)
    });
    a.wake();
    assert!(!a.want.slow_keys && !a.loaded.slow_keys);
    let page = &a.sheet.pages[Page::TextKeys.index()];
    assert_eq!(
        page.checked("slow_keys"),
        Some(false),
        "the page shows the default"
    );
}

#[test]
fn a_startup_change_alone_on_a_home_that_does_not_answer_says_so_and_writes_nothing_late() {
    use crate::applyjob::{Autostart, Pressed, Sent, Writes};
    use std::os::unix::fs::FileTypeExt;
    let dir = tmp("dead-home-startup-only");
    let entry = dir.join("app.desktop");
    fifo(&entry);
    let mut a = app("dead-home-startup-only-app");
    let e = reprisefs::autostart::Entry {
        id: "app".into(),
        name: "App".into(),
        exec: "app".into(),
        exec_line: "app".into(),
        hidden: false,
        only_show_in: Vec::new(),
        not_show_in: Vec::new(),
        try_exec: None,
        path: None,
        terminal: false,
        under_systemd: false,
        user: true,
        stand_in: false,
    };
    let writes = Writes {
        autostart: Some(Autostart {
            dir: dir.clone(),
            desktops: Vec::new(),
            config_dirs: Vec::new(),
            moved: vec![(e, false)],
        }),
        ..Writes::default()
    };
    assert_eq!(a.write_home(writes, Sent::default()), Pressed::Unanswered);
    assert!(says_home_does_not_answer(&a));

    answer_with(&entry, "[Desktop Entry]\nExec=app\n");
    wake_until(&mut a, "the job never ended", home_idle);
    let kept = std::fs::metadata(&entry).expect("the entry");
    assert!(
        kept.file_type().is_fifo(),
        "nothing is written once Apply gave up"
    );
}

#[test]
fn an_import_made_while_an_apply_is_landing_reaches_the_sheet() {
    use crate::applyjob::{Pressed, Sent, Writes};
    let path = tmp("dead-home-import-late").join("config.toml");
    std::fs::write(&path, "").expect("write");
    let mut a = SettingsApp::open(path.clone(), "us".into());
    a.want.slow_keys = true;
    let (want, loaded) = (a.want.clone(), a.loaded.clone());
    let (go, edit) = held_edit(move |text| model::save(text, &want, &loaded));
    let writes = Writes {
        config: Some((path.clone(), edit)),
        ..Writes::default()
    };
    let sent = Sent {
        want: Some(a.want.clone()),
        ..Sent::default()
    };
    assert_eq!(a.write_home(writes, sent), Pressed::Landing);
    go.send(()).expect("release");
    let until = Instant::now() + HANG;
    while !home_idle(&a) {
        assert!(Instant::now() < until, "the job never ended");
        std::thread::yield_now();
    }

    // The Import lands after the job's write and before its answer is taken in.
    std::fs::write(&path, "[accessibility]\nmouse_keys = true\n").expect("import");
    let held = stop_home(&mut a);
    assert!(!a.config_changed(), "the reread is left behind");
    held.send(()).expect("release");
    wake_until(&mut a, "the reread never landed", |a| {
        !a.writes_late() && home_idle(a)
    });
    a.wake();
    assert!(a.loaded.mouse_keys && a.want.mouse_keys, "the Import shows");
}

#[test]
fn a_close_past_its_wait_on_an_apply_still_landing_shows_the_sheet_and_a_second_close_quits() {
    use crate::applyjob::{Pressed, Sent, Writes};
    let path = tmp("dead-home-close-landing").join("config.toml");
    std::fs::write(&path, "").expect("write");
    let mut a = SettingsApp::open(path.clone(), "us".into());
    a.want.slow_keys = true;
    let (want, loaded) = (a.want.clone(), a.loaded.clone());
    let (go, edit) = held_edit(move |text| model::save(text, &want, &loaded));
    let writes = Writes {
        config: Some((path.clone(), edit)),
        ..Writes::default()
    };
    assert_eq!(a.write_home(writes, Sent::default()), Pressed::Landing);
    assert!(!a.quit_now(true), "the close waits for the writes");
    close_wait_passed(&mut a);
    let told = reprisekit::tr!("apply-home-still-saving-at-close");
    wake_until(&mut a, "the close never said so", |a| {
        a.error.boxes().any(|b| b.fields.text == told)
    });
    assert!(!a.closing, "the sheet shows again");
    a.error.close();
    assert!(a.quit_now(true), "a second close quits");
    drop(go);
}

fn says_still_saving_at_close(a: &SettingsApp) -> bool {
    let told = reprisekit::tr!("apply-home-still-saving-at-close");
    a.error.boxes().any(|b| b.fields.text == told)
}

/// The app with its autostart folder under `home`, and Startup's Add... of a file there sent to
/// a home that does not answer; the sender lets home go.
fn startup_add_on_a_stuck_home(home: &Path) -> (SettingsApp, std::sync::mpsc::Sender<()>) {
    let mut a = app("dead-home-startup-add");
    a.autostart_home = home.to_path_buf();
    let go = stop_home(&mut a);
    a.add_startup(&home.join("zed.desktop"), None);
    assert!(a.writes.asked_out(), "the add is out");
    (a, go)
}

/// A close held for `a`'s write still out passes its wait: the sheet shows again with a box, and
/// a second close quits once its own wait passed.
fn close_past_its_wait_says_so_and_a_second_close_quits(a: &mut SettingsApp) {
    assert!(!a.quit_now(true), "the close waits for the write");
    close_wait_passed(a);
    wake_until(a, "the close never said so", says_still_saving_at_close);
    assert!(!a.closing, "the sheet shows again");
    a.error.close();
    if !a.quit_now(true) {
        close_wait_passed(a);
        let until = Instant::now() + HANG;
        while !a.wake().quit {
            assert!(Instant::now() < until, "the second close never ended");
            std::thread::yield_now();
        }
    }
    assert!(!says_still_saving_at_close(a), "the box is said once");
}

#[test]
fn a_close_past_its_wait_on_a_startup_add_still_out_shows_the_sheet_and_a_second_close_quits() {
    let home = tempfile::tempdir().expect("a temp dir");
    let (mut a, _held) = startup_add_on_a_stuck_home(home.path());
    close_past_its_wait_says_so_and_a_second_close_quits(&mut a);
}

#[test]
fn a_close_past_its_wait_on_a_reader_at_logon_write_out_shows_the_sheet_and_a_second_close_quits() {
    let home = tempfile::tempdir().expect("a temp dir");
    let (mut a, _held) = reader_logon_ticked_on_a_stuck_home(home.path());
    close_past_its_wait_says_so_and_a_second_close_quits(&mut a);
}

/// A failure landing while a close waits for it brings the sheet back under its box.
fn failure_during_a_held_close_shows_the_sheet(
    a: &mut SettingsApp,
    go: std::sync::mpsc::Sender<()>,
) {
    assert!(!a.quit_now(true), "the close waits for the write");
    assert!(a.closing);
    go.send(()).expect("release");
    wake_until(a, "the failure never landed", |a| a.error.is_shown());
    assert!(!a.closing, "the sheet shows again under the box");
    assert_eq!(a.close_by, None, "no close is left waiting");
}

#[test]
fn a_startup_add_failing_while_a_close_waits_shows_the_sheet_under_its_box() {
    let home = tempfile::tempdir().expect("a temp dir");
    std::fs::write(home.path().join("autostart"), "").expect("a file where the folder goes");
    let (mut a, go) = startup_add_on_a_stuck_home(home.path());
    failure_during_a_held_close_shows_the_sheet(&mut a, go);
}

#[test]
fn a_reader_at_logon_write_failing_while_a_close_waits_shows_the_sheet_under_its_box() {
    let home = tempfile::tempdir().expect("a temp dir");
    std::fs::write(home.path().join("autostart"), "").expect("a file where the folder goes");
    let (mut a, go) = reader_logon_ticked_on_a_stuck_home(home.path());
    failure_during_a_held_close_shows_the_sheet(&mut a, go);
}
