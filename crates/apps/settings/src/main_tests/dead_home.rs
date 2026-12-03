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
    if std::env::var_os(CHILD).is_some() {
        let list = reprisefs::props::user_mimeapps().expect("a config home");
        std::fs::create_dir_all(list.parent().expect("a config dir")).expect("mkdir");
        let made = std::process::Command::new("mkfifo").arg(&list).status();
        assert!(made.is_ok_and(|s| s.success()), "mkfifo");
        return Some(list);
    }
    let home = tempfile::tempdir().expect("a temp dir");
    let out = tempfile::NamedTempFile::new().expect("a temp file");
    let mut child = std::process::Command::new(std::env::current_exe().expect("this test"))
        .args(["--exact", &format!("tests::dead_home::{name}")])
        .env(CHILD, "1")
        .env("XDG_CONFIG_HOME", home.path().join("config"))
        .env("XDG_DATA_HOME", home.path().join("data"))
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

/// Holds the home worker on a job it gave up on; the returned sender lets it go.
fn stop_home(a: &mut SettingsApp) -> std::sync::mpsc::Sender<()> {
    let (go, gate) = std::sync::mpsc::channel::<()>();
    let held = a.home().send(move || {
        let _ = gate.recv();
    });
    assert_eq!(held.wait(Duration::ZERO), None);
    go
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
    let until = Instant::now() + HANG;
    while !a.wake().quit {
        assert!(Instant::now() < until, "the close never ended");
        std::thread::yield_now();
    }
    assert!(!a.defaults_writes.is_empty(), "the write is still out");
}
