use super::*;
use crate::document::write_recovery;
use crate::pending::PendingAction;
use crate::tests::{rerun, stop_home, test_ctx};
use repriseapp::{App, Event, Extended, KeyInput, MAIN};
use reprisefs::recovery::Claim;
use reprisekit::controls::multiedit::MultiEdit;
use std::time::Instant;

fn letter(c: &str) -> Event {
    Event::Key(KeyInput {
        sym: u32::from(c.as_bytes()[0]),
        utf8: Some(c.into()),
        mods: repriseapp::Mods::default(),
        edit: Some(reprisekit::textedit::EditKey::Insert(c.into())),
    })
}

/// A Notepad showing "old", unsaved as nothing, whose next open waits on the returned sender.
fn held_open() -> (Notepad, std::sync::mpsc::Sender<()>) {
    let mut np = Notepad::new(None);
    np.edit = MultiEdit::new("old");
    let (go, gate) = std::sync::mpsc::channel();
    np.open_gate = Some(gate);
    (np, go)
}

/// Takes wakes until the open out lands.
fn landed(np: &mut Notepad) {
    let until = Instant::now() + Duration::from_secs(30);
    while np.take_opening().is_none() {
        assert!(Instant::now() < until, "the open never landed");
        std::thread::yield_now();
    }
}

/// Waits until the held open's job ended: it drops its gate last.
fn ended(go: &std::sync::mpsc::Sender<()>) {
    let until = Instant::now() + Duration::from_secs(30);
    while go.send(()).is_ok() {
        assert!(Instant::now() < until, "the job never ended");
        std::thread::yield_now();
    }
}

fn box_text(np: &Notepad) -> Option<(String, Vec<String>)> {
    match np.asks.up() {
        Some((b, Ask::Opening)) => Some((b.fields.text.clone(), b.fields.buttons.clone())),
        _ => None,
    }
}

#[test]
fn an_open_past_the_wait_shows_its_box_holds_input_and_lands_on_a_wake() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("a.txt");
    std::fs::write(&path, "new").expect("write");
    let (mut np, go) = held_open();
    np.open_within(path.clone(), None, Missing::Fails, Duration::ZERO);
    assert_eq!(
        box_text(&np),
        Some(("Opening a.txt...".into(), vec!["Cancel".into()]))
    );
    let mut ctx = test_ctx();
    np.event(MAIN, letter("x"), &mut ctx);
    assert_eq!(
        np.edit.text(),
        "old",
        "the document takes no keys meanwhile"
    );
    assert!(np.take_opening().is_none());

    go.send(()).expect("release");
    landed(&mut np);
    assert_eq!(np.edit.text(), "new");
    assert_eq!(np.path, Some(path.clone()));
    assert_eq!(seen(np.stamp), seen(Stamp::of(&path)), "stamped on the job");
    assert!(np.asks.is_empty(), "the box goes");
    np.event(MAIN, letter("x"), &mut ctx);
    assert_eq!(np.edit.text(), "xnew");
}

#[test]
fn cancel_drops_an_open_past_the_wait() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("a.txt");
    std::fs::write(&path, "new").expect("write");
    let (mut np, go) = held_open();
    np.open_within(path, None, Missing::Fails, Duration::ZERO);
    np.answer_box(Some(0));
    assert!(!np.opening());
    go.send(()).expect("release");
    ended(&go);
    let mut ctx = test_ctx();
    np.event(MAIN, Event::Wake, &mut ctx);
    np.event(MAIN, letter("x"), &mut ctx);
    assert_eq!(
        np.edit.text(),
        "xold",
        "the old document stays and takes keys"
    );
    assert_eq!(np.path, None);
}

#[test]
fn an_open_that_fails_after_the_wait_says_why_over_the_window_it_started_from() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("gone.txt");
    let (mut np, go) = held_open();
    np.open_dialog();
    np.event_win = crate::OPEN;
    np.open_within(path, None, Missing::Fails, Duration::ZERO);
    np.event_win = MAIN;
    go.send(()).expect("release");
    landed(&mut np);
    let (b, ask) = np.asks.up().expect("a box is up");
    assert!(matches!(ask, Ask::Error));
    assert!(b.fields.text.contains("File not found."));
    assert_eq!(np.asks.win().and_then(|w| np.parent(w)), Some(crate::OPEN));
    assert!(np.open.is_some(), "Open stays up for another pick");
    assert_eq!(np.edit.text(), "old");
}

/// Both reads end before the wake that takes them, the recovered text's first.
#[test]
fn a_recovered_text_landing_while_an_open_is_out_opens_in_a_notepad_of_its_own() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("recovery");
    let kept = write_recovery(&dir, 1, "a", &["kept"], Format::default()).expect("write");
    let path = tmp.path().join("a.txt");
    std::fs::write(&path, "new").expect("write");
    let mut np = Notepad::new(None);
    np.rescue_dir = Some(dir);
    let home = stop_home(&mut np);
    np.open_recovered(kept.clone(), None);
    let (go, gate) = std::sync::mpsc::channel();
    np.open_gate = Some(gate);
    np.open_within(path, None, Missing::Fails, Duration::ZERO);
    home.send(()).expect("release home");
    go.send(()).expect("release the open");
    ended(&go);
    let read = np.home().send(|| ()).wait(Duration::from_secs(30));
    assert!(read.is_some(), "the recovery file was read");
    let reply = np.event(MAIN, Event::Wake, &mut test_ctx());
    assert_eq!(reply.spawn, vec![crate::file::recovered_argv(&kept)]);
    assert_eq!(np.edit.text(), "new");
    assert_eq!(
        np.rescued, None,
        "the opened file's save leaves the recovery file"
    );
}

/// No on Save changes, then Cancel on the open: the text stays unsaved with its recovery file;
/// an open that lands lets both go.
#[test]
fn cancel_on_an_open_after_no_keeps_the_text_and_its_recovery_file() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("recovery");
    let kept = write_recovery(&dir, 1, "a", &["old"], Format::default()).expect("write");
    let path = tmp.path().join("a.txt");
    std::fs::write(&path, "new").expect("write");
    let recovered = |go: &mut Option<std::sync::mpsc::Sender<()>>| {
        let (mut np, sender) = held_open();
        np.rescue_dir = Some(dir.clone());
        np.edit.mark_unsaved();
        np.rescued = Some(Claim::unlocked(&kept));
        np.confirm_then(PendingAction::OpenFile(path.clone()));
        np.answer_box(Some(1));
        assert!(box_text(&np).is_some(), "the open is out");
        *go = Some(sender);
        np
    };
    let mut go = None;
    let mut np = recovered(&mut go);
    np.answer_box(Some(0));
    assert!(np.dirty(), "still unsaved");
    assert_eq!(np.edit.text(), "old");
    assert_eq!(np.rescued, Some(Claim::unlocked(&kept)));
    assert!(kept.exists());

    let mut np = recovered(&mut go);
    go.take().expect("held").send(()).expect("release");
    landed(&mut np);
    assert_eq!(np.edit.text(), "new");
    assert!(!np.dirty());
    assert!(!kept.exists(), "the discarded text's recovery file goes");
}

/// A sparse file one byte over the open limit reads as zeros.
#[test]
fn a_file_over_the_limit_is_paged_on_the_job() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("big.log");
    let f = std::fs::File::create(&path).expect("create");
    f.set_len(MAX_OPEN_BYTES + 1).expect("grow");
    let (mut np, go) = held_open();
    np.open_within(path.clone(), None, Missing::Fails, Duration::ZERO);
    assert!(np.paged.is_none());
    go.send(()).expect("release");
    landed(&mut np);
    assert!(np.paged.is_some(), "shown a page at a time");
    assert_eq!(np.path, Some(path.clone()));
    assert_eq!(seen(np.stamp), seen(Stamp::of(&path)));
}

#[test]
fn a_missing_name_opens_as_a_new_file_only_where_asked() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("missing.txt");
    let (new, stamp) = read(&path, None, Missing::New);
    assert!(matches!(new, Ok(Read::Whole(ref t, _)) if t.is_empty()));
    assert!(stamp.is_none());
    let (failed, _) = read(&path, None, Missing::Fails);
    assert!(failed.is_err_and(|e| e.kind() == io::ErrorKind::NotFound));
}

const NAMESPACE: [&str; 4] = ["unshare", "--user", "--map-root-user", "--mount"];

/// Set (to anything but 0) where the host allows a user namespace and FUSE: a stopped-mount test
/// fails there instead of skipping.
const REQUIRE_MOUNTS: &str = "REPRISE_TEST_MOUNTS";

/// Reports that a test could not run here: fails it under [`REQUIRE_MOUNTS`].
fn skipped(why: &str) {
    use std::io::Write;
    let required = std::env::var_os(REQUIRE_MOUNTS).is_some_and(|v| v != "0");
    assert!(!required, "{why}, and {REQUIRE_MOUNTS} is set");
    // Past libtest's capture: the child's stdout is what its parent relays.
    let _ = writeln!(std::io::stdout(), "skipped: {why}");
}

/// In the child, true; in the parent, reruns test `test` as root of a user and mount namespace
/// of its own ([`rerun`]) and returns false.
fn in_namespace(test: &str) -> bool {
    if std::env::var_os(crate::tests::CHILD).is_some() {
        return true;
    }
    let probe = std::process::Command::new(NAMESPACE[0])
        .args(&NAMESPACE[1..])
        .arg("true")
        .status();
    if !probe.is_ok_and(|s| s.success()) {
        skipped("no user and mount namespace here");
        return false;
    }
    rerun(test, &NAMESPACE)
}

/// A FUSE file system over a folder that never answers, as a network mount that stopped
/// answering: a call under it blocks until the mount is dropped, which fails it with `ENOTCONN`.
struct StoppedMount {
    dir: std::ffi::CString,
    device: Option<std::fs::File>,
}

impl StoppedMount {
    /// Mounts over `dir`, in the child of [`in_namespace`]; None, [`skipped`], where the host
    /// allows no FUSE mount.
    fn over(dir: &Path) -> Option<StoppedMount> {
        use std::os::fd::AsRawFd;
        use std::os::unix::ffi::OsStrExt;
        let device = (std::fs::OpenOptions::new().read(true).write(true))
            .open("/dev/fuse")
            .ok();
        let target = std::ffi::CString::new(dir.as_os_str().as_bytes()).expect("a path");
        let mounted = device.filter(|d| {
            let options = format!("fd={},rootmode=40000,user_id=0,group_id=0\0", d.as_raw_fd());
            // SAFETY: every pointer is a NUL-terminated string that outlives the call.
            let done = unsafe {
                libc::mount(
                    c"stopped".as_ptr(),
                    target.as_ptr(),
                    c"fuse".as_ptr(),
                    0,
                    options.as_ptr().cast(),
                )
            };
            done == 0
        });
        if mounted.is_none() {
            skipped("no FUSE mount here");
        }
        Some(StoppedMount {
            dir: target,
            device: Some(mounted?),
        })
    }
}

impl Drop for StoppedMount {
    fn drop(&mut self) {
        // Closing the last device aborts the connection, failing every call waiting on it.
        drop(self.device.take());
        // SAFETY: `dir` is a NUL-terminated path that outlives the call.
        unsafe { libc::umount2(self.dir.as_ptr(), libc::MNT_DETACH) };
    }
}

/// Neither the open, nor its box, nor its Cancel touches the file on the loop.
#[test]
fn an_open_on_a_stopped_mount_never_holds_the_window() {
    if !in_namespace("opening::tests::an_open_on_a_stopped_mount_never_holds_the_window") {
        return;
    }
    let tmp = tempfile::tempdir().expect("tempdir");
    let Some(_stopped) = StoppedMount::over(tmp.path()) else {
        return;
    };
    let mut np = Notepad::new(None);
    np.edit = MultiEdit::new("old");
    let mut ctx = test_ctx();
    np.open_within(
        tmp.path().join("a.txt"),
        None,
        Missing::Fails,
        Duration::from_millis(50),
    );
    assert!(box_text(&np).is_some(), "the box is up");
    np.event(MAIN, Event::Wake, &mut ctx);
    np.answer_box(Some(0));
    np.event(MAIN, letter("x"), &mut ctx);
    assert_eq!(np.edit.text(), "xold");
}

fn seen(stamp: Option<Stamp>) -> Option<crate::document::Seen> {
    stamp.map(|s| s.file)
}
