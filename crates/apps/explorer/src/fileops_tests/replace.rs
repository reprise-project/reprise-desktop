use super::*;

/// Two files and a folder pasted into `dest` where all three names are taken: the replace prompt comes up before anything is written.
/// A temp dir that also holds the Recycle Bin, one test at a time.
pub(super) struct OwnBin {
    _home: DataHome,
    _turn: std::sync::MutexGuard<'static, ()>,
    dir: tempfile::TempDir,
}

impl OwnBin {
    pub(super) fn new() -> OwnBin {
        let turn = crate::tests::TRASH_ENV.lock();
        let turn = turn.unwrap_or_else(std::sync::PoisonError::into_inner);
        let dir = tempfile::tempdir().expect("a temp dir");
        OwnBin {
            _home: DataHome::set(&dir.path().join("home")),
            _turn: turn,
            dir,
        }
    }

    /// The names the bin lists.
    fn names(&self) -> Vec<String> {
        let files = self.path().join("home/Trash/files");
        let mut names: Vec<_> = (std::fs::read_dir(files).into_iter().flatten())
            .map(|e| e.expect("read").file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }
}

impl std::ops::Deref for OwnBin {
    type Target = tempfile::TempDir;

    fn deref(&self) -> &tempfile::TempDir {
        &self.dir
    }
}

pub(super) fn paste_onto_taken_names(
    ctx: &mut repriseapp::Ctx,
) -> (OwnBin, std::path::PathBuf, Explorer) {
    let t = OwnBin::new();
    let (src, dest) = (t.path().join("src"), t.path().join("dest"));
    for d in [&src, &dest] {
        std::fs::create_dir_all(d.join("Reports")).expect("mkdir");
        std::fs::write(d.join("Reports/r.txt"), d.to_string_lossy().as_bytes()).expect("write");
    }
    for (name, body) in [("a.txt", "new a"), ("b.txt", "new b")] {
        std::fs::write(src.join(name), body).expect("write");
        std::fs::write(dest.join(name), "old").expect("write");
    }
    let mut ex = crate::tests::test_explorer(Place::Folder(dest.clone()), ctx);
    ex.run(Command::Paste, ctx);
    ex.pasted(
        FileClip {
            cut: false,
            paths: ["a.txt", "b.txt", "Reports"]
                .iter()
                .map(|n| src.join(n))
                .collect(),
        },
        ctx,
    );
    assert!(ex.put.is_none(), "nothing runs before the answer");
    (t, dest, ex)
}

/// A paste's clashes, a merged folder's files among them, are checked on a listing thread: on a
/// folder that does not answer (a dead mount) the prompt comes up on the wake after the check
/// lands, and a paste made meanwhile asks after it.
#[test]
fn a_paste_whose_clash_check_answers_late_asks_on_a_later_wake() {
    let mut ctx = test_ctx();
    let t = tempfile::tempdir().expect("a temp dir");
    let (src, dest) = (t.path().join("src"), t.path().join("dest"));
    for d in [&src, &dest] {
        std::fs::create_dir_all(d.join("Reports")).expect("mkdir");
        std::fs::write(d.join("Reports/r.txt"), "x").expect("write");
        std::fs::write(d.join("a.txt"), "x").expect("write");
    }
    let mut ex = crate::tests::test_explorer(Place::Folder(dest.clone()), &mut ctx);
    let gate = std::sync::Arc::new(std::sync::RwLock::new(()));
    let closed = gate.write().expect("lock");
    ex.held = Some(gate.clone());
    for name in ["Reports", "a.txt"] {
        ex.put_all(
            &[src.join(name)],
            &dest,
            &|_| Some(DropOp::Copy),
            false,
            &mut ctx,
        );
    }
    assert_eq!(asked(&ex), None, "no prompt before the check answers");
    assert!(ex.busy(), "a close waits for the check");
    drop(closed);
    ex.held = None;
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some());
    assert_eq!(
        asked(&ex),
        Some(("Confirm Folder Replace".to_string(), "Reports".to_string()))
    );
    ex.event(crate::DIALOG, key_event_alt('s'), &mut ctx);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.clashing.is_empty());
    assert_eq!(
        asked(&ex),
        Some(("Confirm File Replace".to_string(), "a.txt".to_string()))
    );
}

#[test]
fn a_paste_whose_clash_check_passes_the_deadline_gives_up_and_copies_nothing() {
    let mut ctx = test_ctx();
    let t = tempfile::tempdir().expect("a temp dir");
    let (src, dest) = (t.path().join("src"), t.path().join("dest"));
    for d in [&src, &dest] {
        std::fs::create_dir_all(d).expect("mkdir");
    }
    std::fs::write(src.join("a.txt"), "x").expect("write");
    let mut ex = crate::tests::test_explorer(Place::Folder(dest.clone()), &mut ctx);
    ex.action_deadline = std::time::Duration::from_millis(20);
    let gate = std::sync::Arc::new(std::sync::RwLock::new(()));
    let closed = gate.write().expect("lock");
    ex.held = Some(gate.clone());
    ex.put_all(
        &[src.join("a.txt")],
        &dest,
        &|_| Some(DropOp::Copy),
        false,
        &mut ctx,
    );
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.clashing.is_empty());
    match ex.dialog() {
        Some(Dialog::Message { title, text, .. }) => assert_eq!(
            (title.as_str(), &**text),
            (
                "Error Copying File or Folder",
                "The location is not responding."
            )
        ),
        _ => panic!("the give-up box is up"),
    }
    assert!(!ex.busy());
    drop(closed);
    ex.held = None;
    std::thread::sleep(std::time::Duration::from_millis(100));
    ex.wake(&mut ctx);
    assert!(
        !dest.join("a.txt").exists(),
        "the late check starts no copy"
    );
}

/// The replace prompt's size and date lines stat both files on a listing thread: on a file that
/// does not answer (a dead mount) the prompt comes up on the wake after the read lands, and a
/// paste made meanwhile asks after it.
#[test]
fn a_replace_prompt_whose_files_answer_late_comes_up_on_a_later_wake() {
    let mut ctx = test_ctx();
    let t = tempfile::tempdir().expect("a temp dir");
    let (src, dest) = (t.path().join("src"), t.path().join("dest"));
    for (d, text) in [(&src, "x"), (&dest, "old")] {
        std::fs::create_dir_all(d).expect("mkdir");
        std::fs::write(d.join("a.txt"), text).expect("write");
        std::fs::write(d.join("b.txt"), text).expect("write");
    }
    let mut ex = crate::tests::test_explorer(Place::Folder(dest.clone()), &mut ctx);
    let check = std::sync::Arc::new(std::sync::RwLock::new(()));
    let checking = check.write().expect("lock");
    ex.held = Some(check.clone());
    for name in ["a.txt", "b.txt"] {
        ex.put_all(
            &[src.join(name)],
            &dest,
            &|_| Some(DropOp::Copy),
            false,
            &mut ctx,
        );
    }
    let stat = std::sync::Arc::new(std::sync::RwLock::new(()));
    let statting = stat.write().expect("lock");
    ex.held = Some(stat.clone());
    drop(checking);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.clashing.is_empty());
    assert_eq!(asked(&ex), None, "no prompt before its files are read");
    assert!(ex.reading());
    drop(statting);
    ex.held = None;
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some());
    assert_eq!(
        asked(&ex),
        Some(("Confirm File Replace".to_string(), "a.txt".to_string()))
    );
    match ex.dialog() {
        Some(Dialog::Replace(r)) => match &r.fields.subject {
            replacebox::Subject::File { existing, incoming } => {
                assert_eq!(
                    (existing.size.as_str(), incoming.size.as_str()),
                    ("3 bytes", "1 byte")
                );
            }
            replacebox::Subject::Folder(_) => panic!("a file clash shows both files"),
        },
        _ => panic!("the replace prompt is up"),
    }
    ex.event(crate::DIALOG, key_event_alt('s'), &mut ctx);
    assert_eq!(
        asked(&ex),
        Some(("Confirm File Replace".to_string(), "b.txt".to_string()))
    );
}

/// A replace prompt whose files are still being read holds its place: a failure raised meanwhile
/// waits behind it instead of going up first.
#[test]
fn a_failure_raised_while_a_prompts_files_are_read_comes_up_after_the_prompt() {
    let mut ctx = test_ctx();
    let t = tempfile::tempdir().expect("a temp dir");
    let (src, dest) = (t.path().join("src"), t.path().join("dest"));
    for d in [&src, &dest] {
        std::fs::create_dir_all(d).expect("mkdir");
        std::fs::write(d.join("a.txt"), "x").expect("write");
    }
    let mut ex = crate::tests::test_explorer(Place::Folder(dest.clone()), &mut ctx);
    let check = std::sync::Arc::new(std::sync::RwLock::new(()));
    let checking = check.write().expect("lock");
    ex.held = Some(check.clone());
    ex.put_all(
        &[src.join("a.txt")],
        &dest,
        &|_| Some(DropOp::Copy),
        false,
        &mut ctx,
    );
    let stat = std::sync::Arc::new(std::sync::RwLock::new(()));
    let statting = stat.write().expect("lock");
    ex.held = Some(stat.clone());
    drop(checking);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.clashing.is_empty());
    assert!(ex.reading());

    let meter = std::sync::Arc::new(reprisefs::progress::Meter::default());
    let job = reprisefs::progress::Asked::new(meter);
    ex.ask_failed(job, "Error Copying File or Folder", "x".into(), &mut ctx);
    assert!(ex.dialog().is_none(), "the failure waits for the prompt");
    drop(statting);
    ex.held = None;
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some());
    assert_eq!(
        asked(&ex),
        Some(("Confirm File Replace".to_string(), "a.txt".to_string()))
    );
    ex.event(crate::DIALOG, key_event_alt('s'), &mut ctx);
    assert!(ex.holds_a_job(), "the failure is up after the prompt");
}

/// After Close the window is hidden, so a prompt could never be answered.
#[test]
fn a_paste_whose_clash_check_answers_after_close_keeps_the_clashes_puts_the_rest_and_quits() {
    let mut ctx = test_ctx();
    let t = tempfile::tempdir().expect("a temp dir");
    let (src, dest) = (t.path().join("src"), t.path().join("dest"));
    for d in [&src, &dest] {
        std::fs::create_dir_all(d).expect("mkdir");
    }
    std::fs::write(src.join("a.txt"), "new").expect("write");
    std::fs::write(dest.join("a.txt"), "old").expect("write");
    std::fs::write(src.join("b.txt"), "b").expect("write");
    let mut ex = crate::tests::test_explorer(Place::Folder(dest.clone()), &mut ctx);
    let gate = std::sync::Arc::new(std::sync::RwLock::new(()));
    let closed = gate.write().expect("lock");
    ex.held = Some(gate.clone());
    ex.put_all(
        &[src.join("a.txt"), src.join("b.txt")],
        &dest,
        &|_| Some(DropOp::Copy),
        false,
        &mut ctx,
    );
    assert!(!ex.run(Command::Close, &mut ctx).quit, "the check is out");
    drop(closed);
    ex.held = None;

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
    assert_eq!(asked(&ex), None, "no prompt on the hidden window");
    assert!(quit, "the closed window quits once the paste is done");
    assert_eq!(
        std::fs::read_to_string(dest.join("a.txt")).ok().as_deref(),
        Some("old")
    );
    assert!(
        dest.join("b.txt").exists(),
        "b.txt, which did not clash, is copied"
    );
}

/// Close lands while the first prompt's files are still being read and a second paste waits
/// behind it: neither prompt can be answered on the hidden window.
#[test]
fn a_paste_whose_prompt_is_still_reading_at_close_keeps_the_clashes_puts_the_rest_and_quits() {
    let mut ctx = test_ctx();
    let t = tempfile::tempdir().expect("a temp dir");
    let (src, dest) = (t.path().join("src"), t.path().join("dest"));
    for d in [&src, &dest] {
        std::fs::create_dir_all(d).expect("mkdir");
    }
    for name in ["a.txt", "b.txt"] {
        std::fs::write(src.join(name), "new").expect("write");
        std::fs::write(dest.join(name), "old").expect("write");
    }
    std::fs::write(src.join("c.txt"), "c").expect("write");
    let mut ex = crate::tests::test_explorer(Place::Folder(dest.clone()), &mut ctx);
    let check = std::sync::Arc::new(std::sync::RwLock::new(()));
    let checking = check.write().expect("lock");
    ex.held = Some(check.clone());
    for batch in [
        &[src.join("a.txt"), src.join("c.txt")][..],
        &[src.join("b.txt")],
    ] {
        ex.put_all(batch, &dest, &|_| Some(DropOp::Copy), false, &mut ctx);
    }
    let stat = std::sync::Arc::new(std::sync::RwLock::new(()));
    let statting = stat.write().expect("lock");
    ex.held = Some(stat.clone());
    drop(checking);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.clashing.is_empty());
    assert!(ex.reading() && ex.pastes_waiting() == 1);
    assert!(
        !ex.run(Command::Close, &mut ctx).quit,
        "the prompt's read is out"
    );
    drop(statting);
    ex.held = None;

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
    assert_eq!(asked(&ex), None, "no prompt on the hidden window");
    assert!(quit, "the closed window quits once the pastes are done");
    for name in ["a.txt", "b.txt"] {
        assert_eq!(
            std::fs::read_to_string(dest.join(name)).ok().as_deref(),
            Some("old"),
            "{name} is kept"
        );
    }
    assert!(
        dest.join("c.txt").exists(),
        "c.txt, which did not clash, is copied"
    );
}

/// The prompt whose files land after Close answers No and opens no box of its own, so a box a
/// later step of the same wake raises waits behind the paste waiting at Close, which still puts
/// what did not clash. The closed window quits once that box is answered.
#[test]
fn a_box_raised_after_a_prompts_read_lands_at_close_waits_behind_the_next_paste() {
    let mut ctx = test_ctx();
    let t = tempfile::tempdir().expect("a temp dir");
    let (src, dest) = (t.path().join("src"), t.path().join("dest"));
    for d in [&src, &dest] {
        std::fs::create_dir_all(d).expect("mkdir");
    }
    for name in ["a.txt", "b.txt"] {
        std::fs::write(src.join(name), "new").expect("write");
        std::fs::write(dest.join(name), "old").expect("write");
    }
    std::fs::write(src.join("d.txt"), "d").expect("write");
    let mut ex = crate::tests::test_explorer(Place::Folder(dest.clone()), &mut ctx);
    let check = std::sync::Arc::new(std::sync::RwLock::new(()));
    let checking = check.write().expect("lock");
    ex.held = Some(check.clone());
    for batch in [
        &[src.join("a.txt")][..],
        &[src.join("b.txt"), src.join("d.txt")],
    ] {
        ex.put_all(batch, &dest, &|_| Some(DropOp::Copy), false, &mut ctx);
    }
    let stat = std::sync::Arc::new(std::sync::RwLock::new(()));
    let statting = stat.write().expect("lock");
    ex.held = Some(stat.clone());
    drop(checking);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.clashing.is_empty());
    assert!(ex.reading() && ex.pastes_waiting() == 1);
    assert!(!ex.run(Command::Close, &mut ctx).quit);
    drop(statting);
    ex.held = None;

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while ex.take_asking(&mut ctx).is_none() {
        assert!(std::time::Instant::now() < deadline, "the files land");
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    ex.message_box("Explorer", "x", &mut ctx);
    ex.raise_waiting(Reply::none(), &mut ctx);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some() && !ex.busy());
    assert!(
        matches!(ex.dialog(), Some(Dialog::Message { text, .. }) if text == "x"),
        "the box comes up once the pastes are done"
    );
    ex.event(ex.dialog_win(), key_event_escape(), &mut ctx);
    assert!(
        ex.event(repriseapp::MAIN, repriseapp::Event::Wake, &mut ctx)
            .quit,
        "the closed window quits once its box is answered"
    );
    for name in ["a.txt", "b.txt"] {
        assert_eq!(
            std::fs::read_to_string(dest.join(name)).ok().as_deref(),
            Some("old"),
            "{name} is kept"
        );
    }
    assert!(
        dest.join("d.txt").exists(),
        "d.txt, which did not clash, is copied"
    );
}

/// Close from the taskbar, which the modal prompt does not block, while one paste's Replace
/// prompt is up and a second paste waits behind it.
#[test]
fn closing_with_the_replace_prompt_up_answers_no_puts_the_rest_and_quits() {
    let mut ctx = test_ctx();
    let t = tempfile::tempdir().expect("a temp dir");
    let (src, dest) = (t.path().join("src"), t.path().join("dest"));
    for d in [&src, &dest] {
        std::fs::create_dir_all(d).expect("mkdir");
    }
    for name in ["a.txt", "b.txt"] {
        std::fs::write(src.join(name), "new").expect("write");
        std::fs::write(dest.join(name), "old").expect("write");
    }
    std::fs::write(src.join("c.txt"), "c").expect("write");
    let mut ex = crate::tests::test_explorer(Place::Folder(dest.clone()), &mut ctx);
    for batch in [
        &[src.join("a.txt"), src.join("c.txt")][..],
        &[src.join("b.txt")],
    ] {
        ex.put_all(batch, &dest, &|_| Some(DropOp::Copy), false, &mut ctx);
    }
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| {
        ex.clashing.is_empty() && !ex.reading()
    });
    assert!(asked(&ex).is_some() && ex.pastes_waiting() == 1);
    assert!(
        !ex.run(Command::Close, &mut ctx).quit,
        "the window waits for the rest of the paste"
    );
    assert_eq!(asked(&ex), None, "no prompt on the hidden window");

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
    assert!(quit, "the closed window quits once the paste is done");
    for name in ["a.txt", "b.txt"] {
        assert_eq!(
            std::fs::read_to_string(dest.join(name)).ok().as_deref(),
            Some("old"),
            "{name} is kept"
        );
    }
    assert!(
        dest.join("c.txt").exists(),
        "c.txt, which did not clash, is copied"
    );
}

/// Yes replaces the first file, No keeps the second, and the folder prompt's Yes merges, asking
/// about the file inside it the merge would replace.
#[test]
fn the_replace_prompt_asks_per_clash_and_carries_out_each_answer() {
    let mut ctx = test_ctx();
    let (_t, dest, mut ex) = paste_onto_taken_names(&mut ctx);
    assert_eq!(
        asked(&ex),
        Some(("Confirm File Replace".to_string(), "a.txt".to_string()))
    );
    ex.dialog_event(key_event_alt('y'), &mut ctx);
    assert_eq!(
        asked(&ex),
        Some(("Confirm File Replace".to_string(), "b.txt".to_string()))
    );
    ex.dialog_event(key_event_alt('s'), &mut ctx);
    assert_eq!(
        asked(&ex),
        Some(("Confirm Folder Replace".to_string(), "Reports".to_string()))
    );
    ex.dialog_event(key_event_alt('y'), &mut ctx);
    assert_eq!(
        asked(&ex),
        Some(("Confirm File Replace".to_string(), "r.txt".to_string()))
    );
    assert!(
        matches!(ex.dialog(), Some(Dialog::Replace(r)) if r.fields.for_all.is_none()),
        "the last question has none to answer with it"
    );
    assert!(
        matches!(ex.dialog(), Some(Dialog::Replace(r)) if r.fields.folder.as_deref() == Some("Reports")),
        "a file inside a merge names the folder 'Reports'"
    );
    ex.dialog_event(key_event_alt('y'), &mut ctx);
    assert!(ex.dialog().is_none());
    ex.finish_puts(&mut ctx);

    let read = |n: &str| std::fs::read_to_string(dest.join(n)).expect("read");
    assert_eq!(read("a.txt"), "new a");
    assert_eq!(read("b.txt"), "old");
    assert!(
        read("Reports/r.txt").ends_with("src"),
        "the merge replaced r.txt"
    );
    assert!(!dest.join("a (2).txt").exists() && !dest.join("Copy of a.txt").exists());
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::Copy));
}

/// Writes `earlier.txt` in `dest` and puts an Undo Copy of it on the Undo list, as a copy made
/// before the paste would.
fn copied_earlier(dest: &std::path::Path, ex: &mut Explorer) -> std::path::PathBuf {
    use reprisefs::undo::{Undoable, landed};
    let earlier = dest.join("earlier.txt");
    std::fs::write(&earlier, "earlier").expect("write");
    ex.undos
        .push(Undoable::Copied(earlier.clone(), landed(&earlier)));
    ex.sync_undo();
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::Copy));
    earlier
}

/// One Undo of a paste that replaced a file and merged a folder brings back all it went over, and
/// the copy made before it can be undone after that.
#[test]
fn undo_of_a_paste_brings_back_the_files_it_replaced() {
    let mut ctx = test_ctx();
    let (t, dest, mut ex) = paste_onto_taken_names(&mut ctx);
    std::fs::write(t.path().join("src/Reports/mine.txt"), "mine").expect("write");
    let earlier = copied_earlier(&dest, &mut ex);
    for answer in ['y', 's', 'y', 'y'] {
        assert!(matches!(ex.dialog(), Some(Dialog::Replace(r)) if !r.fields.for_good));
        ex.dialog_event(key_event_alt(answer), &mut ctx);
    }
    ex.finish_puts(&mut ctx);
    let read = |n: &str| std::fs::read_to_string(dest.join(n)).expect("read");
    assert_eq!(read("a.txt"), "new a");
    assert!(dest.join("Reports/mine.txt").exists(), "the folder merged");
    assert_eq!(t.names(), ["a.txt", "r.txt"], "what they replaced");
    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(matches!(ex.dialog(), Some(Dialog::Confirm(_))), "asks");
    ex.dialog_event(key_event_alt('y'), &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.dialog().is_none(), "nothing stayed");
    assert_eq!(read("a.txt"), "old");
    assert!(read("Reports/r.txt").ends_with("dest"));
    assert!(!dest.join("Reports/mine.txt").exists());
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::Copy), "the earlier");
    assert!(earlier.exists());
}

/// Before each, an item that nothing needs fills four fifths of the bin (1% of the drive here).
#[test]
fn a_paste_and_its_redo_each_make_room_in_the_bin() {
    let mut ctx = test_ctx();
    let (t, dest, mut ex) = paste_onto_taken_names(&mut ctx);
    ex.undos = reprisefs::undo::SharedUndo::at(t.path().join("reprise-undo"));
    for _ in 0..4 {
        ex.dialog_event(key_event_alt('s'), &mut ctx);
    }
    ex.finish_puts(&mut ctx);
    t._home.recycle_bin("max_percent = 1\n");
    let fifth = reprisefs::bincap::drive_size(t.path()) / 500;
    let sized = |path: std::path::PathBuf, fifths: u64| {
        let file = std::fs::File::create(&path).expect("create");
        file.set_len(fifths * fifth).expect("a sparse file");
        path
    };
    let fill = || {
        let bins = reprisefs::trash::Bins::system().expect("a bin");
        bins.trash(&sized(t.path().join("0older"), 4))
            .expect("trashed");
    };
    sized(dest.join("a.txt"), 3);
    fill();
    let paths = vec![t.path().join("src/a.txt")];
    ex.run(Command::Paste, &mut ctx);
    ex.pasted(FileClip { cut: true, paths }, &mut ctx);
    ex.dialog_event(key_event_alt('y'), &mut ctx);
    ex.finish_puts(&mut ctx);
    assert_eq!(t.names(), ["a.txt"]);
    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert_eq!(t.names(), [""; 0], "it is back");
    fill();
    ex.run(Command::Redo, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert_eq!(t.names(), ["a.txt"]);
}

/// Where nothing goes to the Recycle Bin the box says that the file is gone for good, and Ctrl+Z
/// after it never reaches the copy before.
#[test]
fn a_paste_over_a_file_gone_for_good_says_so_and_leaves_nothing_earlier_to_undo() {
    let mut ctx = test_ctx();
    let (t, dest, mut ex) = paste_onto_taken_names(&mut ctx);
    for _ in 0..4 {
        ex.dialog_event(key_event_alt('s'), &mut ctx);
    }
    ex.finish_puts(&mut ctx);
    t._home.recycle_bin("remove_immediately = true\n");
    let earlier = copied_earlier(&dest, &mut ex);
    let paths = vec![t.path().join("src/a.txt")];
    ex.run(Command::Paste, &mut ctx);
    ex.pasted(FileClip { cut: false, paths }, &mut ctx);
    assert!(matches!(ex.dialog(), Some(Dialog::Replace(r)) if r.fields.for_good));
    ex.dialog_event(key_event_alt('y'), &mut ctx);
    ex.finish_puts(&mut ctx);
    let now = std::fs::read_to_string(dest.join("a.txt")).expect("read");
    assert_eq!(now, "new a");
    assert_eq!(t.names(), [""; 0]);
    assert_eq!((ex.undo, ex.redo), (None, None));
    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);
    assert!(ex.dialog().is_none(), "nothing is asked");
    assert!(earlier.exists(), "the earlier copy stays");
}

/// A put that failed after a file it replaced was gone for good leaves nothing earlier to undo, also
/// when it fails after its job gave up on it; one that failed before that keeps the Undo before it.
#[test]
fn a_failed_merge_with_a_file_gone_for_good_leaves_nothing_earlier_to_undo() {
    use reprisefs::jobs::{PutEvent, PutItem, PutJob};
    use reprisefs::ops::{Over, PutError};
    let gone = || {
        PutEvent::Did(Over {
            gone: true,
            ..Over::default()
        })
    };
    let failed = |merged: bool| PutEvent::Failed {
        index: 0,
        error: std::io::Error::from(std::io::ErrorKind::PermissionDenied).into(),
        merged,
        inside: false,
    };
    let undo_after = |events: Vec<PutEvent>| {
        let mut ctx = test_ctx();
        let t = tempfile::tempdir().expect("a temp dir");
        let dest = t.path().join("dest");
        std::fs::create_dir_all(dest.join("Reports")).expect("mkdir");
        std::fs::create_dir(t.path().join("Reports")).expect("mkdir");
        let mut ex = crate::tests::test_explorer(Place::Folder(dest.clone()), &mut ctx);
        copied_earlier(&dest, &mut ex);
        let pending = PendingPut {
            label: None,
            bins: None,
            items: vec![PutItem {
                src: t.path().join("Reports"),
                display_name: "Reports".into(),
                is_app: false,
                tell: None,
                op: DropOp::Copy,
                shortcut: Box::new(|_| None),
                replace: None,
                sub: None,
                with: None,
            }],
            folders: vec![true],
            dir: dest,
            select_landed: false,
            cut: None,
            zip: None,
            taken: Default::default(),
            same: Vec::new(),
            kind: Kind::Copy,
        };
        let ops = pending.ops();
        ex.start_put(pending, ops, &ctx);
        ex.put.as_mut().expect("the put").job = PutJob::replaying(1, events);
        ex.finish_puts(&mut ctx);
        assert!(ex.put.is_none(), "the put ended");
        ex.undo
    };
    assert_eq!(
        undo_after(vec![gone(), failed(true), PutEvent::Finished]),
        None
    );
    let gave_up = PutEvent::Failed {
        index: 0,
        error: PutError::NotResponding,
        merged: false,
        inside: false,
    };
    assert_eq!(
        undo_after(vec![gave_up, PutEvent::Finished, gone(), failed(true)]),
        None
    );
    assert_eq!(
        undo_after(vec![failed(false), PutEvent::Finished]),
        Some(reprisefs::undo::Label::Copy)
    );
}

/// No on a file inside a merged folder keeps that file; the rest of the folder still merges.
#[test]
fn no_on_a_file_inside_a_merge_keeps_it() {
    let mut ctx = test_ctx();
    let (t, dest, mut ex) = paste_onto_taken_names(&mut ctx);
    std::fs::write(t.path().join("src/Reports/mine.txt"), "mine").expect("write");
    ex.dialog_event(key_event_alt('s'), &mut ctx);
    ex.dialog_event(key_event_alt('s'), &mut ctx);
    ex.dialog_event(key_event_alt('y'), &mut ctx);
    assert_eq!(
        asked(&ex),
        Some(("Confirm File Replace".to_string(), "r.txt".to_string()))
    );
    ex.dialog_event(key_event_alt('s'), &mut ctx);
    assert!(ex.dialog().is_none());
    ex.finish_puts(&mut ctx);
    let read = |n: &str| std::fs::read_to_string(dest.join(n)).expect("read");
    assert!(read("Reports/r.txt").ends_with("dest"), "Skip kept r.txt");
    assert_eq!(read("Reports/mine.txt"), "mine", "the rest merged");
}

/// A file inside a merged folder offers Keep both, which puts the incoming file beside the one
/// there under a numbered name.
#[test]
fn keep_both_on_a_file_inside_a_merge_puts_it_beside_the_one_there() {
    let mut ctx = test_ctx();
    let (_t, dest, mut ex) = paste_onto_taken_names(&mut ctx);
    ex.dialog_event(key_event_alt('s'), &mut ctx);
    ex.dialog_event(key_event_alt('s'), &mut ctx);
    ex.dialog_event(key_event_alt('y'), &mut ctx);
    assert_eq!(
        asked(&ex),
        Some(("Confirm File Replace".to_string(), "r.txt".to_string()))
    );
    assert!(
        matches!(ex.dialog(), Some(Dialog::Replace(r)) if r.fields.keep_both),
        "a file inside a merge offers Keep both"
    );
    ex.dialog_event(key_event_alt('k'), &mut ctx);
    assert!(ex.dialog().is_none());
    ex.finish_puts(&mut ctx);
    let read = |n: &str| std::fs::read_to_string(dest.join(n)).expect("read");
    assert!(
        read("Reports/r.txt").ends_with("dest"),
        "the file there is kept"
    );
    assert!(
        read("Reports/r (2).txt").ends_with("src"),
        "the copy lands beside it"
    );
}

/// A folder's clash offers Keep both, which copies the folder beside the one there under a
/// numbered name and leaves that one as it was.
#[test]
fn keep_both_on_a_folder_copies_it_beside_the_one_there() {
    let mut ctx = test_ctx();
    let (_t, dest, mut ex) = paste_onto_taken_names(&mut ctx);
    ex.dialog_event(key_event_alt('s'), &mut ctx);
    ex.dialog_event(key_event_alt('s'), &mut ctx);
    assert_eq!(
        asked(&ex),
        Some(("Confirm Folder Replace".to_string(), "Reports".to_string()))
    );
    assert!(
        matches!(ex.dialog(), Some(Dialog::Replace(r)) if r.fields.keep_both),
        "a folder offers Keep both"
    );
    ex.dialog_event(key_event_alt('k'), &mut ctx);
    assert!(ex.dialog().is_none(), "nothing inside it is asked about");
    ex.finish_puts(&mut ctx);
    let read = |n: &str| std::fs::read_to_string(dest.join(n)).expect("read");
    assert!(
        read("Reports/r.txt").ends_with("dest"),
        "the folder there is kept"
    );
    assert!(
        read("Reports (2)/r.txt").ends_with("src"),
        "the copy lands beside it"
    );
}

/// Right moves the replace prompt's focus from Yes to Keep both and Enter presses it:
/// the copy lands as "a (2).txt" beside a.txt. The next question's focus is back on Yes.
#[test]
fn arrows_move_the_replace_prompt_s_focus_and_enter_presses_it() {
    let mut ctx = test_ctx();
    let (_t, dest, mut ex) = paste_onto_taken_names(&mut ctx);
    ex.dialog_event(right(), &mut ctx);
    assert_eq!(
        asked(&ex),
        Some(("Confirm File Replace".to_string(), "a.txt".to_string())),
        "the arrows leave a.txt's question up"
    );
    ex.dialog_event(enter(), &mut ctx);
    assert_eq!(
        asked(&ex),
        Some(("Confirm File Replace".to_string(), "b.txt".to_string())),
        "Enter on Keep both answers a.txt"
    );
    ex.dialog_event(enter(), &mut ctx);
    assert_eq!(
        asked(&ex),
        Some(("Confirm Folder Replace".to_string(), "Reports".to_string())),
        "Enter on Yes answers b.txt"
    );
    ex.dialog_event(key_event_alt('y'), &mut ctx);
    ex.dialog_event(key_event_alt('y'), &mut ctx);
    assert!(
        ex.dialog().is_none(),
        "the folder and r.txt inside it answered"
    );
    ex.finish_puts(&mut ctx);
    let read = |n: &str| std::fs::read_to_string(dest.join(n)).expect("read");
    assert_eq!(read("a.txt"), "old", "Keep both kept a.txt");
    assert_eq!(read("a (2).txt"), "new a", "Keep both copied beside it");
    assert_eq!(read("b.txt"), "new b", "Yes replaced b.txt");
}

fn ticked(ex: &Explorer) -> Option<bool> {
    match ex.dialog() {
        Some(Dialog::Replace(r)) => r.fields.for_all,
        _ => panic!("the replace prompt is up"),
    }
}

/// Whether the replace prompt says that an answer for all stands for the files in its folder.
fn files_answered(ex: &Explorer) -> bool {
    use reprisekit::controls::replacebox::{Inside, Subject};
    matches!(ex.dialog(), Some(Dialog::Replace(r))
        if r.fields.subject == Subject::Folder(Inside::Answered))
}

/// What the box about a folder says of its files is what the questions after its Yes do: `follow`
/// is how many of its two files are asked about.
#[test]
fn a_folders_box_says_which_of_its_files_are_asked_about() {
    use reprisefs::replace::{Answer, Asker, Clash, Found, KeepBoth, Same, Step};
    use reprisekit::controls::replacebox::Inside;
    let found = |clash, inside: &[&str]| {
        let inside = inside
            .iter()
            .map(|n| (PathBuf::from(n), Default::default()));
        Some(Found {
            clash,
            seen: Default::default(),
            inside: inside.collect(),
            folder: None,
        })
    };
    let batch = || {
        let folder = found(Clash::Folder, &["a.txt", "b.txt"]);
        Asker::new(vec![found(Clash::File, &[]), folder])
    };
    let gone = |files: &[(usize, Option<&str>)]| {
        let files = files
            .iter()
            .map(|(i, under)| (*i, under.map(PathBuf::from)));
        batch().losing(files.collect())
    };
    let b = (1, Some("b.txt"));
    let mut same = batch();
    let t = tempfile::tempdir().expect("a temp dir");
    let sides = ["in.txt", "there.txt"].map(|n| t.path().join(n));
    for side in &sides {
        std::fs::write(side, "one text").expect("write");
    }
    let alike = Same::of(&sides[0], &sides[1], &Default::default(), |_, read| read());
    let alike = alike.expect("the same bytes");
    let skip_a = |asker: &mut Asker| {
        asker.skip_same([((1, Some(PathBuf::from("a.txt"))), alike.clone())].into());
    };
    skip_a(&mut same);
    let (mut same_yes, mut same_no, mut same_gone) = (batch(), batch(), gone(&[b]));
    for asker in [&mut same_yes, &mut same_no, &mut same_gone] {
        skip_a(asker);
    }
    for (what, mut asker, all, says, follow) in [
        ("a Yes to one file", batch(), None, Inside::Asked, 2),
        ("same ones skipped", same, None, Inside::AskedUnlessSame, 1),
        (
            "a Yes for all",
            batch(),
            Some(Answer::Yes),
            Inside::Answered,
            0,
        ),
        (
            "a Skip for all",
            gone(&[b]),
            Some(Answer::No),
            Inside::Answered,
            0,
        ),
        (
            "a Yes for all that said nothing of b.txt",
            gone(&[b]),
            Some(Answer::Yes),
            Inside::AnsweredUnlessGone,
            1,
        ),
        (
            "a Yes for all to a file deleted for good",
            gone(&[(0, None), b]),
            Some(Answer::Yes),
            Inside::Answered,
            0,
        ),
        (
            "a Yes for all, same ones skipped",
            same_yes,
            Some(Answer::Yes),
            Inside::AnsweredUnlessSame,
            0,
        ),
        (
            "a Skip for all, same ones skipped",
            same_no,
            Some(Answer::No),
            Inside::Answered,
            0,
        ),
        (
            "a Yes for all that said nothing of b.txt, same ones skipped",
            same_gone,
            Some(Answer::Yes),
            Inside::AnsweredUnlessSameOrGone,
            1,
        ),
        (
            "Keep both for all, not taken inside a folder",
            batch().keeping(KeepBoth::Items),
            Some(Answer::KeepBoth),
            Inside::Asked,
            2,
        ),
    ] {
        match all {
            Some(a) => asker.answer_all(a),
            None => asker.answer(Answer::Yes),
        };
        assert_eq!(inside_of(&asker, false), says, "{what}");
        let mut asked = 0;
        let mut step = asker.answer(Answer::Yes);
        while let Step::Ask { .. } = step {
            asked += 1;
            step = asker.answer(Answer::Yes);
        }
        assert_eq!(asked, follow, "{what}");
    }
}

/// A click in the middle of item `id` of the box up.
fn click_box(ex: &mut Explorer, id: &str, ctx: &mut repriseapp::Ctx) {
    let r = ex.box_form(ctx.size).expect("the prompt's form");
    let r = r.item(id).expect("the item is there").rect;
    let at = (r.x + r.width / 2, r.y + r.height / 2);
    ex.dialog_event(pointer_press(at), ctx);
    ex.dialog_event(pointer_release(at), ctx);
}

/// With "Do this for all" ticked, the button pressed next answers every file of the paste, those
/// inside a merge among them, and no folder: each answer from the keyboard and from the pointer.
#[test]
fn do_this_for_all_gives_the_next_button_to_every_file_and_no_folder() {
    use reprisekit::controls::replacebox;
    let mut ctx = test_ctx();
    for (key, id, [a, a2, r, r2]) in [
        (
            'y',
            replacebox::YES,
            [Some("new a"), None, Some("src"), None],
        ),
        ('s', replacebox::NO, [Some("old"), None, Some("dest"), None]),
        (
            'k',
            replacebox::KEEP_BOTH,
            [Some("old"), Some("new a"), Some("dest"), Some("src")],
        ),
    ] {
        for pointer in [false, true] {
            let (_t, dest, mut ex) = paste_onto_taken_names(&mut ctx);
            assert_eq!(ticked(&ex), Some(false), "unticked at first");
            if pointer {
                for id in [replacebox::ALL, id] {
                    click_box(&mut ex, id, &mut ctx);
                }
            } else {
                ex.dialog_event(key_event_alt('a'), &mut ctx);
                assert_eq!(ticked(&ex), Some(true), "Alt+A ticks it");
                ex.dialog_event(key_event_alt(key), &mut ctx);
            }
            assert_eq!(
                asked(&ex),
                Some(("Confirm Folder Replace".to_string(), "Reports".to_string())),
                "{key}: the folder is asked about, b.txt is not"
            );
            assert_eq!(ticked(&ex), None, "{key}: no later folder");
            assert!(files_answered(&ex), "{key}: r.txt gets the answer given");
            ex.dialog_event(key_event_alt('y'), &mut ctx);
            assert!(ex.dialog().is_none(), "{key}: r.txt is a file");
            ex.finish_puts(&mut ctx);
            let read = |n: &str| {
                let text = std::fs::read_to_string(dest.join(n)).ok()?;
                Some(text.rsplit('/').next().unwrap_or_default().to_string())
            };
            let got = ["a.txt", "a (2).txt", "Reports/r.txt", "Reports/r (2).txt"].map(read);
            assert_eq!(got, [a, a2, r, r2].map(|t| t.map(str::to_string)), "{key}");
            assert_eq!(read("b.txt"), a.map(|t| t.replace("new a", "new b")));
        }
    }
}

/// The tick goes on and off with Space and stays through an arrow; a paste behind asks its own
/// question, unticked.
#[test]
fn do_this_for_all_ends_with_its_paste() {
    let mut ctx = test_ctx();
    let (_t, dest, mut ex) = paste_onto_taken_names(&mut ctx);
    let other = tempfile::tempdir().expect("a temp dir");
    for name in ["a.txt", "b.txt"] {
        std::fs::write(other.path().join(name), "other").expect("write");
    }
    ex.run(Command::Paste, &mut ctx);
    ex.pasted(
        FileClip {
            cut: false,
            paths: ["a.txt", "b.txt"].map(|n| other.path().join(n)).into(),
        },
        &mut ctx,
    );
    ex.event(ex.dialog_win(), key_event_alt('a'), &mut ctx);
    ex.event(ex.dialog_win(), super::box_keys::space(), &mut ctx);
    assert_eq!(ticked(&ex), Some(false), "Space takes the tick off");
    ex.event(ex.dialog_win(), super::box_keys::space(), &mut ctx);
    ex.event(ex.dialog_win(), right(), &mut ctx);
    assert_eq!(ticked(&ex), Some(true), "an arrow keeps the tick");
    ex.event(ex.dialog_win(), key_event_alt('y'), &mut ctx);
    ex.event(ex.dialog_win(), key_event_alt('s'), &mut ctx);
    assert_eq!(
        asked(&ex),
        Some(("Confirm File Replace".to_string(), "a.txt".to_string())),
        "the paste behind asks"
    );
    assert_eq!(ticked(&ex), Some(false));
    ex.event(ex.dialog_win(), key_event_escape(), &mut ctx);
    ex.finish_puts(&mut ctx);
    let read = |n: &str| std::fs::read_to_string(dest.join(n)).expect("read");
    assert_eq!(
        (read("a.txt"), read("b.txt")),
        ("new a".into(), "new b".into())
    );
}

/// The line about Cancel names what the paste does, and a single item has none.
#[test]
fn the_prompt_names_the_work_cancel_stops() {
    use reprisekit::controls::replacebox::Work;
    let mut ctx = test_ctx();
    let t = tempfile::tempdir().expect("a temp dir");
    let (src, dest) = (t.path().join("src"), t.path().join("dest"));
    for d in [&src, &dest] {
        std::fs::create_dir_all(d).expect("mkdir");
        std::fs::write(d.join("a.txt"), "x").expect("write");
    }
    std::fs::write(src.join("b.txt"), "x").expect("write");
    let mut ex = crate::tests::test_explorer(Place::Folder(dest.clone()), &mut ctx);
    let (a, b) = (src.join("a.txt"), src.join("b.txt"));
    let mixed = |p: &std::path::Path| match p.ends_with("a.txt") {
        true => Some(DropOp::Copy),
        false => Some(DropOp::Move),
    };
    let copy = |_: &std::path::Path| Some(DropOp::Copy);
    let cut = |_: &std::path::Path| Some(DropOp::Move);
    type Plan<'a> = &'a dyn Fn(&std::path::Path) -> Option<DropOp>;
    let cases: [(&[std::path::PathBuf], Plan, _); 4] = [
        (&[a.clone(), b.clone()], &copy, Some(Work::Copy)),
        (&[a.clone(), b.clone()], &cut, Some(Work::Move)),
        (&[a.clone(), b.clone()], &mixed, Some(Work::CopyMove)),
        (std::slice::from_ref(&a), &copy, None),
    ];
    for (paths, plan, want) in cases {
        ex.put_all(paths, &dest, plan, false, &mut ctx);
        match ex.dialog() {
            Some(Dialog::Replace(r)) => assert_eq!(r.fields.cancels, want),
            _ => panic!("the replace prompt is up"),
        }
        ex.dismiss_up(&mut ctx);
    }
    assert!(!dest.join("b.txt").exists() && b.exists());
}

#[test]
fn cancel_puts_nothing() {
    let mut ctx = test_ctx();
    let (t, dest, mut ex) = paste_onto_taken_names(&mut ctx);
    ex.dialog_event(key_event_alt('a'), &mut ctx);
    ex.dialog_event(key_event_alt('y'), &mut ctx);
    ex.dialog_event(key_event_escape(), &mut ctx);
    assert!(ex.dialog().is_none() && ex.put.is_none());
    assert_eq!(
        std::fs::read_to_string(dest.join("a.txt")).expect("read"),
        "old"
    );
    // It holds the bin the next one takes.
    drop(t);

    let (_t, dest, mut ex) = paste_onto_taken_names(&mut ctx);
    ex.dialog_event(key_event_alt('k'), &mut ctx);
    for _ in 0..3 {
        ex.dialog_event(right(), &mut ctx);
    }
    ex.dialog_event(enter(), &mut ctx);
    assert!(
        ex.dialog().is_none() && ex.put.is_none(),
        "Cancel puts nothing"
    );
    assert!(!dest.join("a (2).txt").exists(), "not even a's Keep both");
}

/// Keep both on a cut puts the file last in the batch: the batch's own "a (2).txt" keeps its
/// name and the moved a.txt lands as "a (3).txt".
#[test]
fn keep_both_on_a_cut_numbers_past_the_batch_s_own_names() {
    let mut ctx = test_ctx();
    let t = tempfile::tempdir().expect("a temp dir");
    let (src, dest) = (t.path().join("src"), t.path().join("dest"));
    for d in [&src, &dest] {
        std::fs::create_dir_all(d).expect("mkdir");
    }
    std::fs::write(src.join("a.txt"), "new a").expect("write");
    std::fs::write(src.join("a (2).txt"), "new a 2").expect("write");
    std::fs::write(dest.join("a.txt"), "old").expect("write");
    let mut ex = crate::tests::test_explorer(Place::Folder(dest.clone()), &mut ctx);
    ex.run(Command::Paste, &mut ctx);
    ex.pasted(
        FileClip {
            cut: true,
            paths: vec![src.join("a.txt"), src.join("a (2).txt")],
        },
        &mut ctx,
    );
    assert_eq!(
        asked(&ex),
        Some(("Confirm File Replace".to_string(), "a.txt".to_string()))
    );
    ex.dialog_event(key_event_alt('k'), &mut ctx);
    assert!(ex.dialog().is_none());
    ex.finish_puts(&mut ctx);
    let read = |n: &str| std::fs::read_to_string(dest.join(n)).expect("read");
    assert_eq!(read("a.txt"), "old");
    assert_eq!(read("a (2).txt"), "new a 2");
    assert_eq!(read("a (3).txt"), "new a");
    assert!(!src.join("a.txt").exists(), "a.txt moved");
}

/// An error box raised while a replace prompt is up waits for it, and a second batch's prompt comes
/// after the first's: neither is lost.
#[test]
fn a_box_or_a_second_prompt_waits_for_the_prompt_up() {
    let mut ctx = test_ctx();
    let (_t, dest, mut ex) = paste_onto_taken_names(&mut ctx);
    ex.message_box("Error Copying File or Folder", "Cannot copy x", &mut ctx);
    assert!(asked(&ex).is_some(), "the prompt stays up");

    let other = tempfile::tempdir().expect("a temp dir");
    std::fs::write(other.path().join("a.txt"), "other a").expect("write");
    ex.run(Command::Paste, &mut ctx);
    ex.pasted(
        FileClip {
            cut: false,
            paths: vec![other.path().join("a.txt")],
        },
        &mut ctx,
    );
    assert_eq!(
        asked(&ex),
        Some(("Confirm File Replace".to_string(), "a.txt".to_string())),
        "still the first batch's question"
    );
    ex.event(crate::DIALOG, key_event_escape(), &mut ctx);
    assert_eq!(
        asked(&ex),
        Some(("Confirm File Replace".to_string(), "a.txt".to_string())),
        "the second batch asks next"
    );
    assert!(matches!(ex.dialog(), Some(Dialog::Replace(r)) if r.fields.for_all.is_none()));
    ex.event(ex.dialog_win(), key_event_alt('y'), &mut ctx);
    match ex.dialog() {
        Some(Dialog::Message { text, .. }) => assert_eq!(text, "Cannot copy x"),
        _ => panic!("the waiting box comes last"),
    }
    ex.finish_puts(&mut ctx);
    assert_eq!(
        std::fs::read_to_string(dest.join("a.txt")).expect("read"),
        "other a"
    );
}

/// A Yes on a prompt whose file changed since it was asked numbers instead of replacing, says so in
/// a box, and records its undo.
#[test]
fn a_stale_yes_lands_numbered_with_its_undo() {
    let mut ctx = test_ctx();
    let (_t, dest, mut ex) = paste_onto_taken_names(&mut ctx);
    std::fs::remove_file(dest.join("a.txt")).expect("remove");
    std::fs::write(dest.join("a.txt"), "another batch's").expect("write");
    ex.dialog_event(key_event_alt('y'), &mut ctx);
    ex.dialog_event(key_event_alt('s'), &mut ctx);
    ex.dialog_event(key_event_alt('s'), &mut ctx);
    ex.finish_puts(&mut ctx);
    assert_eq!(
        std::fs::read_to_string(dest.join("a.txt")).expect("read"),
        "another batch's"
    );
    assert_eq!(
        std::fs::read_to_string(dest.join("a (2).txt")).expect("read"),
        "new a"
    );
    assert_eq!(
        ex.undo,
        Some(reprisefs::undo::Label::Copy),
        "the numbered copy can be undone"
    );
    match ex.dialog() {
        Some(Dialog::Message { title, text, .. }) => {
            assert_eq!(title, "Some Items Were Not Replaced");
            assert!(text.contains("dest/a.txt has changed since"), "{text}");
            assert!(text.contains("beside it as a (2).txt."), "{text}");
        }
        _ => panic!("a box names it"),
    }
}

/// A file inside a merge that changed after the prompt first asked is not replaced by its
/// Yes, and the box at the end names it.
#[test]
fn a_file_changed_after_the_prompt_asked_is_named_when_its_yes_is_too_late() {
    let mut ctx = test_ctx();
    let names = ["a.txt", "b.txt", "c.txt"];
    let (_t, [src, dest], mut ex) = merging_albums(&names, false, &mut ctx);
    std::fs::write(src.join("b.txt"), "two").expect("write");
    for key in ['a', 'l'] {
        ex.dialog_event(key_event_alt(key), &mut ctx);
    }
    std::fs::write(dest.join("b.txt"), "synced").expect("write");
    ex.dialog_event(key_event_alt('y'), &mut ctx);
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_none());
    ex.finish_puts(&mut ctx);
    assert_eq!(there(&dest), ["a.txt: new", "b.txt: synced", "c.txt: one"]);
    match ex.dialog() {
        Some(Dialog::Message { title, text, .. }) => {
            assert_eq!(title, "Some Items Were Not Copied");
            assert!(text.contains("Album/b.txt (the one there has"), "{text}");
            assert!(!text.contains("c.txt"), "{text}");
        }
        _ => panic!("a box names it"),
    }
}

/// A folder `src` pasted into `dest`, both holding `Album` with `names`, the first of them with
/// other bytes of the same number, `cut` or copied, up to the question about that file.
fn merging_albums(
    names: &[&str],
    cut: bool,
    ctx: &mut repriseapp::Ctx,
) -> (OwnBin, [std::path::PathBuf; 2], Explorer) {
    let t = OwnBin::new();
    let albums = ["src", "dest"].map(|d| t.path().join(d).join("Album"));
    for (d, first) in albums.iter().zip(["new", "old"]) {
        std::fs::create_dir_all(d).expect("mkdir");
        for (i, name) in names.iter().enumerate() {
            let body = if i == 0 { first } else { "one" };
            std::fs::write(d.join(name), body).expect("write");
        }
    }
    let dest = t.path().join("dest");
    let mut ex = crate::tests::test_explorer(Place::Folder(dest), ctx);
    ex.run(Command::Paste, ctx);
    let paths = [albums[0].clone()].into();
    ex.pasted(FileClip { cut, paths }, ctx);
    ex.dialog_event(key_event_alt('y'), ctx);
    assert_eq!(
        asked(&ex),
        Some(("Confirm File Replace".to_string(), names[0].to_string()))
    );
    (t, albums, ex)
}

fn skip_same(ex: &Explorer) -> Option<(bool, bool)> {
    match ex.dialog() {
        Some(Dialog::Replace(r)) => r.fields.skip_same.map(|s| (s.ticked, s.moves)),
        _ => panic!("the replace prompt is up"),
    }
}

fn there(dir: &std::path::Path) -> Vec<String> {
    let mut names: Vec<_> = (std::fs::read_dir(dir).expect("a folder"))
        .map(|e| {
            let e = e.expect("an entry");
            let body = std::fs::read_to_string(e.path()).expect("a file");
            format!("{}: {body}", e.file_name().to_string_lossy())
        })
        .collect();
    names.sort();
    names
}

/// With "Skip the other files that are the same" ticked, Keep both for all makes no double of a
/// file that is the same, from the keyboard and from the pointer, and no box follows.
#[test]
fn keep_both_for_all_makes_no_double_of_the_same_files() {
    use reprisekit::controls::replacebox;
    let mut ctx = test_ctx();
    for pointer in [false, true] {
        let names = ["a.txt", "b.txt", "c.txt"];
        let (_t, [_, dest], mut ex) = merging_albums(&names, false, &mut ctx);
        assert_eq!(skip_same(&ex), Some((false, false)), "unticked at first");
        if pointer {
            for id in [replacebox::ALL, replacebox::SAME, replacebox::KEEP_BOTH] {
                click_box(&mut ex, id, &mut ctx);
            }
        } else {
            for key in ['a', 'l', 'k'] {
                ex.dialog_event(key_event_alt(key), &mut ctx);
            }
        }
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_none());
        ex.finish_puts(&mut ctx);
        assert!(ex.dialog().is_none(), "a skipped same file is no failure");
        let kept = ["a (2).txt: new", "a.txt: old", "b.txt: one", "c.txt: one"];
        assert_eq!(there(&dest), kept);
    }
}

/// The answer given is for the file asked about alone: the later ones that differ are asked about,
/// without the check box, the same ones are not, and in a move those stay where they were. One that
/// changes before the last answer is named in a box at the end.
#[test]
fn the_same_files_are_skipped_and_the_others_asked_about() {
    let mut ctx = test_ctx();
    for changes in [false, true] {
        let names = ["a.txt", "b.txt", "c.txt", "d.txt"];
        let (_t, [src, dest], mut ex) = merging_albums(&names, true, &mut ctx);
        std::fs::write(src.join("c.txt"), "two").expect("write");
        assert_eq!(skip_same(&ex), Some((false, true)), "it moves");
        ex.dialog_event(key_event_alt('l'), &mut ctx);
        ex.dialog_event(key_event_alt('y'), &mut ctx);
        let next = Some(("Confirm File Replace".to_string(), "c.txt".to_string()));
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| asked(ex) == next);
        assert_eq!(skip_same(&ex), None, "they are skipped already");
        if changes {
            std::fs::write(src.join("d.txt"), "new").expect("write");
        }
        ex.dialog_event(key_event_alt('y'), &mut ctx);
        ex.finish_puts(&mut ctx);
        let d = if changes { "d.txt: new" } else { "d.txt: one" };
        assert_eq!(there(&src), ["b.txt: one", d], "they stay");
        assert_eq!(
            there(&dest),
            ["a.txt: new", "b.txt: one", "c.txt: two", "d.txt: one"]
        );
        match ex.dialog() {
            Some(Dialog::Message { title, text, .. }) if changes => {
                assert_eq!(title, "Some Files May Differ");
                assert!(text.contains("Album/d.txt was skipped"), "{text}");
                assert!(!text.contains("b.txt"), "{text}");
            }
            None if !changes => {}
            _ => panic!("another box, or none"),
        }
    }
}

/// While the later files are compared the prompt stays, saying how many are done: Yes and an Enter
/// typed ahead do nothing, Cancel puts nothing, and a comparison that ends carries out the answer
/// given.
#[test]
fn the_prompt_waits_for_the_comparison_and_cancel_ends_it() {
    let mut ctx = test_ctx();
    for cancel in [false, true] {
        let (_t, [_, dest], mut ex) = merging_albums(&["a.txt", "b.txt"], false, &mut ctx);
        let gate = std::sync::Arc::new(std::sync::RwLock::new(()));
        let reading = gate.write().expect("lock");
        ex.held = Some(gate.clone());
        ex.dialog_event(key_event_alt('l'), &mut ctx);
        ex.dialog_event(key_event_alt('k'), &mut ctx);
        let comparing = |ex: &Explorer| match ex.dialog() {
            Some(Dialog::Replace(r)) => r.fields.comparing,
            _ => None,
        };
        assert_eq!(comparing(&ex), Some((0, 1)));
        ex.dialog_event(key_event_alt('y'), &mut ctx);
        ex.dialog_event(enter(), &mut ctx);
        assert_eq!(comparing(&ex), Some((0, 1)), "only Cancel is live");
        if cancel {
            ex.dialog_event(key_event_escape(), &mut ctx);
            assert!(ex.dialog().is_none());
        }
        drop(reading);
        ex.held = None;
        crate::tests::wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_none());
        ex.finish_puts(&mut ctx);
        let kept: &[&str] = match cancel {
            true => &["a.txt: old", "b.txt: one"],
            false => &["a (2).txt: new", "a.txt: old", "b.txt: one"],
        };
        assert_eq!(there(&dest), kept);
    }
}

/// The question that comes up by itself once the later files are compared has the focus on Cancel:
/// an Enter typed before it is seen replaces nothing. A box raised by then waits behind it.
#[test]
fn the_question_after_the_comparison_has_the_focus_on_cancel() {
    let mut ctx = test_ctx();
    let names = ["a.txt", "b.txt", "c.txt"];
    let (_t, [src, dest], mut ex) = merging_albums(&names, false, &mut ctx);
    std::fs::write(src.join("c.txt"), "two").expect("write");
    let gate = std::sync::Arc::new(std::sync::RwLock::new(()));
    let reading = gate.write().expect("lock");
    ex.held = Some(gate.clone());
    ex.dialog_event(key_event_alt('l'), &mut ctx);
    ex.dialog_event(key_event_alt('y'), &mut ctx);
    drop(reading);
    ex.held = None;
    let next = Some(("Confirm File Replace".to_string(), "c.txt".to_string()));
    crate::tests::wake_until(&mut ex, &mut ctx, |ex| asked(ex) == next);
    ex.message_box("Error Copying File or Folder", "Cannot copy x", &mut ctx);
    assert_eq!(asked(&ex), next, "the box waits its turn");
    ex.dialog_event(enter(), &mut ctx);
    assert!(
        matches!(ex.dialog(), Some(Dialog::Message { text, .. }) if text == "Cannot copy x"),
        "the paste is cancelled"
    );
    ex.finish_puts(&mut ctx);
    assert_eq!(there(&dest), ["a.txt: old", "b.txt: one", "c.txt: one"]);
}

/// Skip for all leaves every later file out, so nothing is compared for it.
#[test]
fn skip_for_all_ends_the_prompt_without_a_comparison() {
    let mut ctx = test_ctx();
    let (_t, [_, dest], mut ex) = merging_albums(&["a.txt", "b.txt"], false, &mut ctx);
    let gate = std::sync::Arc::new(std::sync::RwLock::new(()));
    let _reading = gate.write().expect("lock");
    ex.held = Some(gate.clone());
    for key in ['a', 'l', 's'] {
        ex.dialog_event(key_event_alt(key), &mut ctx);
    }
    assert!(ex.dialog().is_none());
    ex.held = None;
    ex.finish_puts(&mut ctx);
    assert_eq!(there(&dest), ["a.txt: old", "b.txt: one"]);
}
