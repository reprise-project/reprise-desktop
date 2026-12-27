use super::*;
use crate::document::write_recovery;
use crate::menu::{row, title};
use crate::pending::PendingAction;
use crate::tests::{test_ctx, test_icons};
use repriseapp::recent::Recent;
use repriseapp::{App, DragAction, DropId, Dropped, Event, Extended, KeyInput, MAIN};
use reprisebus::testbus::held;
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

/// The next open waits on the returned sender.
fn held_open() -> (Notepad, std::sync::mpsc::Sender<()>) {
    let mut np = Notepad::new(None);
    np.edit = MultiEdit::new("old");
    let (go, gate) = std::sync::mpsc::channel();
    np.open_gate = Some(gate);
    (np, go)
}

/// The reply to the wake that the open landed on.
fn landed(np: &mut Notepad) -> repriseapp::Reply {
    let until = Instant::now() + Duration::from_secs(30);
    let mut ctx = test_ctx();
    loop {
        let reply = np.event(MAIN, Event::Wake, &mut ctx);
        if !np.opening() {
            return reply;
        }
        assert!(Instant::now() < until, "the open never landed");
        std::thread::yield_now();
    }
}

/// The held open's job drops its gate last.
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
    np.open_within(path.clone(), None, Missing::Asks, Duration::ZERO);
    assert_eq!(box_text(&np), Some(("Opening a.txt...".into(), vec!["Cancel".into()])));
    let mut ctx = test_ctx();
    np.event(MAIN, letter("x"), &mut ctx);
    assert_eq!(np.edit.text(), "old");
    assert!(np.take_opening().is_none());

    go.send(()).expect("release");
    landed(&mut np);
    assert_eq!(np.edit.text(), "new");
    assert_eq!(np.path, Some(path.clone()));
    assert_eq!(seen(np.stamp), seen(Stamp::of(&path)), "stamped on the job");
    assert!(np.asks.is_empty());
    np.event(MAIN, letter("x"), &mut ctx);
    assert_eq!(np.edit.text(), "xnew");
}

#[test]
fn cancel_drops_an_open_past_the_wait() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("a.txt");
    std::fs::write(&path, "new").expect("write");
    let (mut np, go) = held_open();
    np.open_within(path, None, Missing::Asks, Duration::ZERO);
    np.answer_box(Some(0));
    assert!(!np.opening());
    go.send(()).expect("release");
    ended(&go);
    let mut ctx = test_ctx();
    np.event(MAIN, Event::Wake, &mut ctx);
    np.event(MAIN, letter("x"), &mut ctx);
    assert_eq!(np.edit.text(), "xold");
    assert_eq!(np.path, None);
}

#[test]
fn an_open_that_fails_after_the_wait_says_why_over_the_window_it_started_from() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("gone/a.txt");
    let (mut np, go) = held_open();
    np.open_dialog();
    np.event_win = crate::OPEN;
    np.open_within(path, None, Missing::Asks, Duration::ZERO);
    np.event_win = MAIN;
    go.send(()).expect("release");
    landed(&mut np);
    let (b, ask) = np.asks.up().expect("a box is up");
    assert!(matches!(ask, Ask::Error));
    assert!(b.fields.text.contains(&tr!("open-folder-away")));
    assert_eq!(np.asks.win().and_then(|w| np.parent(w)), Some(crate::OPEN));
    assert!(np.open.is_some());
    assert_eq!(np.edit.text(), "old");
}

#[test]
fn a_recovered_text_landing_while_an_open_is_out_opens_in_a_notepad_of_its_own() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("recovery");
    let kept = write_recovery(&dir, 1, "a", &["kept"], Format::default()).expect("write");
    let path = tmp.path().join("a.txt");
    std::fs::write(&path, "new").expect("write");
    let mut np = Notepad::new(None);
    np.rescue_dir = Some(dir);
    let home = held(np.home());
    np.open_recovered(kept.clone(), None);
    let (go, gate) = std::sync::mpsc::channel();
    np.open_gate = Some(gate);
    np.open_within(path, None, Missing::Asks, Duration::ZERO);
    home.send(()).expect("release home");
    let read = np.home().send(|| ()).wait(Duration::from_secs(30));
    assert!(read.is_some(), "the recovery file was read");
    go.send(()).expect("release the open");
    assert_eq!(landed(&mut np).spawn, vec![crate::file::recovered_argv(&kept)]);
    assert_eq!(np.edit.text(), "new");
    assert_eq!(np.rescued, None, "the opened file's save leaves the recovery file");
}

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
        np.confirm_then(PendingAction::OpenFile(path.clone(), Missing::Asks));
        np.answer_box(Some(1));
        assert!(box_text(&np).is_some());
        *go = Some(sender);
        np
    };
    let mut go = None;
    let mut np = recovered(&mut go);
    np.answer_box(Some(0));
    assert!(np.dirty());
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

#[test]
fn a_file_over_the_limit_is_paged_on_the_job() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("big.log");
    let f = std::fs::File::create(&path).expect("create");
    f.set_len(MAX_OPEN_BYTES + 1).expect("grow");
    let (mut np, go) = held_open();
    np.open_within(path.clone(), None, Missing::Asks, Duration::ZERO);
    assert!(np.paged.is_none());
    go.send(()).expect("release");
    landed(&mut np);
    assert!(np.paged.is_some());
    assert_eq!(np.path, Some(path.clone()));
    assert_eq!(seen(np.stamp), seen(Stamp::of(&path)));
}

#[test]
fn every_way_to_a_missing_name_asks_before_it_makes_a_new_file() {
    type Way = fn(&Path) -> Notepad;
    let ways: [(&str, Way); 4] = [
        ("command line", |path| Notepad::new(Some(path.into()))),
        ("drop", |path| {
            let mut np = Notepad::new(None);
            let data = Dropped::Files(vec![path.into()]);
            let (action, source) = (DragAction::Copy, Default::default());
            let ev = Event::DragDrop { x: 9, y: 9, data, action, source, drop: DropId(1) };
            np.event(MAIN, ev, &mut test_ctx());
            np
        }),
        ("recent files", |path| {
            let xbel = path.with_file_name("recently-used.xbel");
            std::fs::write(path, "").expect("write");
            let mut np = Notepad::new(None);
            np.recent = Recent::at(crate::DESKTOP, Some(xbel));
            np.recent.record(path);
            np.recent.settle();
            np.sync_menus();
            std::fs::remove_file(path).expect("remove");
            np.command(title::FILE, row::RECENT, &test_ctx());
            np
        }),
        ("Open box", |path| {
            let mut np = Notepad::new(None);
            np.open_dialog();
            np.host.folder = path.parent().map(|dir| np.host.folders.id(dir));
            np.open_accept("missing.txt", &mut test_icons());
            np
        }),
    ];
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("missing.txt");
    for (way, open) in ways {
        let mut np = open(&path);
        let (b, ask) = np.asks.up().expect(way);
        assert!(matches!(ask, Ask::MakeNew(..)), "{way}");
        assert_eq!(b.fields.text, "missing.txt is not there. Make a new file?");
        assert_eq!(b.fields.default, 1, "{way}: Enter is No");
        np.answer_box(Some(1));
        assert_eq!((np.path.as_ref(), np.edit.text().as_str()), (None, ""), "{way}");

        let mut np = open(&path);
        np.answer_box(Some(0));
        assert_eq!((np.path.as_ref(), np.edit.text().as_str()), (Some(&path), ""), "{way}");
        assert!(np.stamp.is_none() && np.open.is_none(), "{way}");

        let mut np = open(&path);
        std::fs::write(&path, "back").expect("write");
        np.answer_box(Some(0));
        assert_eq!(np.edit.text(), "back", "{way}: its drive was unlocked meanwhile");
        std::fs::remove_file(&path).expect("remove");
        np.confirm_then(PendingAction::OpenFile(path.clone(), Missing::Asks));
        assert!(matches!(np.asks.up(), Some((_, Ask::Error))), "{way}");
        assert_eq!(np.edit.text(), "back", "{way}: the last there is of the file");
    }

    let (locked, link) = (tmp.path().join("locked/note.txt"), tmp.path().join("link.txt"));
    std::os::unix::fs::symlink("locked/note.txt", &link).expect("link");
    for path in [locked, link] {
        let (away, _) = read(&path, None, Missing::New);
        let why = away.err().map(|e| e.to_string());
        assert_eq!(why, Some(tr!("open-folder-away")), "{}", path.display());
    }
}

#[test]
fn an_open_on_a_stopped_mount_never_holds_the_window() {
    if !reprisebus::testsession::alone_with_mounts() {
        return;
    }
    let tmp = tempfile::tempdir().expect("tempdir");
    let _stopped = reprisebus::testsession::StoppedMount::over(tmp.path());
    let mut np = Notepad::new(None);
    np.edit = MultiEdit::new("old");
    let mut ctx = test_ctx();
    np.open_within(tmp.path().join("a.txt"), None, Missing::Asks, Duration::from_millis(50));
    assert!(box_text(&np).is_some());
    np.event(MAIN, Event::Wake, &mut ctx);
    np.answer_box(Some(0));
    np.event(MAIN, letter("x"), &mut ctx);
    assert_eq!(np.edit.text(), "xold");
}

fn seen(stamp: Option<Stamp>) -> Option<crate::Seen> {
    stamp.map(|s| s.file)
}
