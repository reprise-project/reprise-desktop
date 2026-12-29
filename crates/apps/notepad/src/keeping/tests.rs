use super::*;
use crate::document::recovered_in;
use crate::tests::test_ctx;
use reprisebus::testbus::held;
use reprisebus::testsession::TestDir as _;

/// What it does, for a failure, and how.
type Step<'a> = (&'a str, &'a dyn Fn(&mut Notepad));

fn keeper(dir: &Path) -> Notepad {
    let mut np = Notepad::new(None);
    np.rescue_dir = Some(dir.to_path_buf());
    np
}

fn paste(np: &mut Notepad, text: &str) {
    np.event(MAIN, Event::Pasted(text.into()), &mut test_ctx());
}

/// The loop at `now`, and again once the write that was due then ended.
fn at(np: &mut Notepad, now: Instant) {
    np.keep_text(now);
    np.home().send(|| ()).recv();
    np.keep_text(now);
}

fn kept(dir: &Path) -> Vec<String> {
    let read = |f: &PathBuf| std::fs::read_to_string(f).expect("read");
    recovered_in(dir).iter().map(read).collect()
}

/// What the next Notepad's boxes offer.
fn offered(dir: &Path) -> Vec<String> {
    let mut next = keeper(dir);
    next.offer_recovered();
    let file = |ask: &Ask| match ask {
        Ask::Recovered(claim, _) => std::fs::read_to_string(claim.path()).ok(),
        _ => None,
    };
    next.asks.iter().filter_map(|(_, ask)| file(ask)).collect()
}

#[test]
fn unsaved_text_is_in_its_recovery_file_once_it_rests_and_offered_after_a_kill() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("recovery");
    let mut np = keeper(&dir);
    let start = Instant::now();
    paste(&mut np, "one");
    at(&mut np, start + REST / 2);
    assert!(kept(&dir).is_empty());
    at(&mut np, start + REST * 2);
    assert_eq!(kept(&dir), ["one"]);
    assert!(offered(&dir).is_empty(), "this Notepad still runs");

    paste(&mut np, " two");
    at(&mut np, start + REST * 4);
    assert_eq!(kept(&dir), ["one two"]);
    assert!(offered(&dir).is_empty(), "this Notepad still runs");
    // SIGKILL runs nothing: only the claim goes, with the process.
    drop(np);
    assert_eq!(offered(&dir), ["one two"]);
}

#[test]
fn steady_typing_is_kept_every_half_minute_and_an_unchanged_text_is_not_written_again() {
    use std::os::unix::fs::MetadataExt;
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("recovery");
    let mut np = keeper(&dir);
    let start = Instant::now();
    for step in 0..=6u32 {
        np.edit.paste("x");
        // Never a rest: each change comes before the last one's is over.
        np.keep_text(start + REST * step - REST / 10 * step);
        assert!(np.keeping.writing.is_none(), "step {step}");
    }
    np.edit.paste("y");
    at(&mut np, start + LATEST + REST / 10);
    assert_eq!(kept(&dir), ["xxxxxxxy"]);

    let inode = |dir: &Path| recovered_in(dir)[0].metadata().expect("stat").ino();
    let wrote = inode(&dir);
    at(&mut np, start + LATEST * 10);
    assert_eq!(inode(&dir), wrote);
}

#[test]
fn the_recovery_file_goes_once_the_text_is_saved_undone_emptied_or_discarded() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("recovery");
    let file = tmp.path().join("a.txt");
    std::fs::write(&file, "old").expect("write");
    let undo = |np: &mut Notepad| {
        while np.edit.modified() {
            np.edit.edit_key(EditKey::Undo);
        }
    };
    let empty = |np: &mut Notepad| {
        np.edit.select_all();
        np.edit.edit_key(EditKey::Backspace { word: false });
    };
    let discard = |np: &mut Notepad| {
        np.confirm_then(PendingAction::New);
        let (_, ask) = np.asks.up().expect("Save changes");
        let Ask::SaveChanges(asked) = ask else {
            panic!("another box");
        };
        let asked = *asked;
        np.savechanges_answered(asked, Some(1));
    };
    let ends: [Step; 4] = [
        ("saved", &|np| assert!(np.save())),
        ("undone", &undo),
        ("emptied", &empty),
        ("discarded", &discard),
    ];
    for (how, end) in ends {
        for out in [false, true] {
            let mut np = keeper(&dir);
            np.open_file(file.clone(), None, opening::Missing::Asks);
            let start = Instant::now();
            paste(&mut np, "new ");
            at(&mut np, start + REST * 2);
            assert_eq!(kept(&dir).len(), 1, "{how}");
            let held = out.then(|| {
                let held = held(np.home());
                paste(&mut np, "newer ");
                np.keep_text(start + REST * 4);
                assert!(np.keeping.writing.is_some(), "{how}: a write is out");
                held
            });
            end(&mut np);
            np.keep_text(start + REST * 6);
            drop(held);
            np.home().send(|| ()).recv();
            np.keep_text(start + REST * 60);
            assert_eq!(kept(&dir), [""; 0], "{how}, a write out: {out}");
            std::fs::write(&file, "old").expect("write");
        }
    }
}

#[test]
fn a_recovered_text_worked_on_stays_in_the_file_it_came_from() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("recovery");
    let file = document::write_recovery(&dir, 1, "notes", &["old"], Format::default());
    let file = file.expect("write");
    let mut np = keeper(&dir);
    np.open_recovered(file.clone(), None);
    let start = Instant::now();
    at(&mut np, start + REST * 2);
    assert!(np.keeping.changed.is_none());
    paste(&mut np, "new ");
    at(&mut np, start + REST * 4);
    assert_eq!(recovered_in(&dir), [file]);
    assert_eq!(kept(&dir), ["new old"]);
}

#[test]
fn a_write_that_fails_raises_no_box_and_is_tried_again() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("recovery");
    std::fs::write(&dir, "no folder").expect("write");
    let mut np = keeper(&dir);
    let start = Instant::now();
    paste(&mut np, "text");
    at(&mut np, start + REST * 2);
    assert!(np.asks.is_empty());
    assert!(np.keeping.failed);
    std::fs::remove_file(&dir).expect("remove");
    at(&mut np, start + REST * 4);
    assert!(kept(&dir).is_empty(), "the next try waits");
    at(&mut np, start + REST * 2 + LATEST);
    assert_eq!(kept(&dir), ["text"]);
    assert!(!np.keeping.failed);
}

#[test]
fn a_large_text_is_written_less_often() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("recovery");
    let mut np = keeper(&dir);
    let start = Instant::now();
    paste(&mut np, &"x".repeat(LARGE));
    let first = start + REST * 2;
    at(&mut np, first);
    paste(&mut np, "y");
    at(&mut np, first + REST);
    at(&mut np, first + LATEST * 2);
    assert_eq!(kept(&dir)[0].len(), LARGE);
    at(&mut np, first + LARGE_APART);
    assert_eq!(kept(&dir)[0].len(), LARGE + 1);
}

#[test]
fn a_rescue_past_a_write_that_does_not_end_keeps_the_newest_text_in_a_file_of_its_own() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("recovery");
    let mut np = keeper(&dir);
    let start = Instant::now();
    paste(&mut np, "one");
    at(&mut np, start + REST * 2);
    let held = held(np.home());
    paste(&mut np, " two");
    np.keep_text(start + REST * 4);
    paste(&mut np, " three");
    np.rescue_within(Duration::from_secs(3));
    drop(held);
    np.home().send(|| ()).recv();
    let mut texts = kept(&dir);
    texts.sort();
    assert_eq!(texts, ["one two", "one two three"]);
}

#[test]
fn a_rescue_writes_over_the_file_the_text_is_kept_in() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("recovery");
    let mut np = keeper(&dir);
    let start = Instant::now();
    paste(&mut np, "one");
    np.keep_text(start + REST * 2);
    assert!(np.keeping.writing.is_some());
    paste(&mut np, " two");
    np.rescue();
    assert_eq!(kept(&dir), ["one two"]);
}

/// The text of the one recovery file in `dir`, opened by the next Notepad.
fn recovered(dir: &Path) -> Notepad {
    let mut next = keeper(dir);
    next.offer_recovered();
    next.answer_box(Some(0));
    assert!(next.asks.is_empty());
    next
}

#[test]
fn a_recovered_text_is_saved_to_its_file_as_the_file_was_written() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (dir, file) = (tmp.path().join("recovery"), tmp.path().join("caf\u{e9}.txt"));
    std::fs::write(&file, b"caf\xe9\r\ntea").expect("write");
    let mut np = Notepad::new(None);
    np.open_file(file.clone(), Some(document::Encoding::Cp1252), opening::Missing::Asks);
    np.rescue_dir = Some(dir.clone());
    let start = Instant::now();
    paste(&mut np, "my ");
    at(&mut np, start + REST * 2);
    drop(np);

    let mut next = recovered(&dir);
    assert_eq!(next.edit.lines(), ["my caf\u{e9}", "tea"]);
    assert_eq!(next.path.as_deref(), Some(file.as_path()));
    assert!(next.dirty());
    paste(&mut next, "own ");
    at(&mut next, Instant::now() + REST * 2);
    drop(next);

    let mut next = recovered(&dir);
    assert!(next.save(), "nobody else wrote the file");
    assert_eq!(std::fs::read(&file).expect("read"), b"own my caf\xe9\r\ntea");
    assert!(!next.dirty());
    assert!(kept(&dir).is_empty());
}

#[test]
fn windows_back_at_a_log_on_each_recover_the_text_of_their_own_file() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let _bin = reprisefs::trash::TempBin::at(tmp.path());
    let dir = tmp.path().join("recovery");
    let files = ["a", "b"].map(|name| tmp.file(name, name));
    let windows = [Some(files[0].clone()), None, Some(files[1].clone())];
    let started = |file: &Option<PathBuf>| {
        let mut np = Notepad::new(file.clone());
        np.rescue_dir = Some(dir.clone());
        np
    };
    for file in &windows {
        let mut np = started(file);
        paste(&mut np, "new ");
        np.rescue();
    }
    std::fs::write(&files[0], "since").expect("write");

    let mut back = windows.each_ref().map(|file| {
        let mut np = started(file);
        np.offer_own(file.as_deref());
        np
    });
    for ((np, file), text) in back.iter_mut().zip(&windows).zip(["new a", "new ", "new b"]) {
        assert_eq!(np.asks.len(), 1, "{file:?}");
        assert!(np.answer_box(Some(0)).spawn.is_empty(), "{file:?}");
        assert_eq!((np.edit.text().as_str(), &np.path), (text, file));
        assert!(np.dirty() && np.kept(), "{file:?}");
    }
    let [a, _, b] = &mut back;
    assert!(!a.save() && matches!(a.asks.up(), Some((_, Ask::Changed(_)))));
    assert_eq!(std::fs::read(&files[0]).expect("read"), b"since");
    assert!(b.save());
    assert_eq!(std::fs::read(&files[1]).expect("read"), b"new b");
    drop(back);

    let mut texts = [None, Some(1)].map(|answer| {
        let mut np = started(&windows[0]);
        np.offer_own(files[0].as_path().into());
        np.answer_box(answer);
        assert_eq!((np.edit.text().as_str(), np.dirty()), ("since", false), "{answer:?}");
        kept(&dir)
    });
    texts[0].sort();
    assert_eq!(texts, [vec!["new ", "new a"], vec!["new "]]);
    let binned = std::fs::read_to_string(tmp.path().join("Trash/files/a (recovered).txt"));
    assert_eq!(binned.expect("in the bin"), "new a");
}

#[test]
fn saving_a_recovered_text_over_a_file_written_since_asks_first() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let file = tmp.path().join("list.txt");
    for (before, since) in
        [(Some("milk"), Some("milk, eggs")), (None, Some("eggs")), (Some("milk"), None)]
    {
        let dir = tmp.path().join("recovery");
        let _ = std::fs::remove_file(&file);
        if let Some(text) = before {
            std::fs::write(&file, text).expect("write");
        }
        let mut np = Notepad::new(Some(file.clone()));
        if before.is_none() {
            np.answer_box(Some(0));
        }
        np.rescue_dir = Some(dir.clone());
        paste(&mut np, "bread, ");
        np.rescue();
        drop(np);
        match since {
            Some(text) => std::fs::write(&file, text).expect("write"),
            None => std::fs::remove_file(&file).expect("remove"),
        }

        let mut next = recovered(&dir);
        assert!(!next.save());
        assert!(matches!(next.asks.up(), Some((_, Ask::Changed(_)))));
        assert_eq!(std::fs::read_to_string(&file).ok().as_deref(), since);
        assert!(next.dirty());
        assert_eq!(kept(&dir).len(), 1, "kept until it is saved");
        next.answer_box(Some(0));
        let saved = std::fs::read_to_string(&file).expect("read");
        assert_eq!(saved, format!("bread, {}", before.unwrap_or_default()));
        assert!(kept(&dir).is_empty());
    }
}

#[test]
fn unsaved_text_of_a_file_on_an_encrypted_drive_stays_there_or_in_memory() {
    use reprisefs::recovery;
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("recovery");
    let runtime = reprisexdg::runtime_dir().expect("a test session");
    // What comes out of an archive on an encrypted drive lies in such a folder and counts as on it.
    let vault = runtime.join("reprise-archives/notepad-vault");
    vault.file("a.txt", "old");
    vault.file("damaged.txt", b"\xFF\xFEa\0\x00\xD8");
    let open = |np: &mut Notepad, name| {
        np.open_file(vault.join(name), None, opening::Missing::New);
    };
    let folder = || recovery::at(&recovered_in(&dir)[0]).parent().map(Path::to_path_buf);
    let ways: [Step; 5] = [
        ("opened", &|np| open(np, "a.txt")),
        ("not there yet", &|np| open(np, "b.txt")),
        ("damaged", &|np| {
            open(np, "damaged.txt");
            np.answer_box(Some(0));
        }),
        ("recovered from memory and saved there", &|np| {
            open(np, "a.txt");
            np.beside = Some(runtime.clone());
            assert!(np.save());
        }),
        ("saved there", &|np| {
            np.saveas_write(vault.join("c.txt"), None);
        }),
    ];
    for (how, go) in ways {
        let mut np = keeper(&dir);
        go(&mut np);
        paste(&mut np, "new ");
        at(&mut np, Instant::now() + REST * 2);
        assert_eq!(folder().as_ref(), Some(&vault), "{how}");
        assert!(!np.kept(), "{how}: a rename of the folder hides it");
        let text = np.edit.text();
        drop(np);

        let mut next = recovered(&dir);
        assert_eq!(next.edit.text(), text, "{how}");
        next.run_pending(PendingAction::New);
        next.forget_rescued();
        next.home().send(|| ()).recv();
        assert!(recovered_in(&dir).is_empty(), "{how}");
        paste(&mut next, "of no file");
        at(&mut next, Instant::now() + REST * 2);
        assert_eq!(folder().as_ref(), Some(&dir), "{how}");
        assert!(next.kept(), "{how}");
        next.forget_rescued();
        next.home().send(|| ()).recv();
    }

    // Another program that may write in the vault can write the mark too.
    let format = Format::default();
    for (path, own) in [(vault.join("a.txt"), true), (tmp.path().join("other.txt"), false)] {
        let origin = document::Origin { path, stamp: None, format };
        let at = Some(&*vault);
        let kept = document::keep_recovery(&dir, at, "a", "text", format, Some(&origin), None);
        let kept = kept.expect("write");
        assert_eq!(document::Origin::of(kept.path()).is_some(), own);
        recovery::remove(kept.path()).expect("remove");
    }

    let mut np = keeper(&dir);
    open(&mut np, "a.txt");
    paste(&mut np, "new ");
    np.rescue();
    drop(np);
    let mut np = recovered(&dir);
    std::fs::remove_dir_all(&vault).expect("lock the drive");
    std::fs::remove_file(&recovered_in(&dir)[0]).expect("remove");
    paste(&mut np, "newer ");
    at(&mut np, Instant::now() + REST * 2);
    assert_eq!(folder(), Some(runtime));
    assert!(np.rescued.is_some() && !np.kept(), "a log off ends it");
}

#[test]
fn a_damaged_texts_copy_has_no_file_to_save_over() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (dir, file) = (tmp.path().join("recovery"), tmp.path().join("a.txt"));
    std::fs::write(&file, b"\xFF\xFEa\0").expect("write");
    let mut np = Notepad::new(Some(file));
    np.rescue_dir = Some(dir.clone());
    paste(&mut np, "b");
    np.rescue();
    drop(np);
    let written = std::fs::File::options().append(true).open(&recovered_in(&dir)[0]);
    std::io::Write::write_all(&mut written.expect("open"), b"\x00\xD8").expect("damage");

    let mut next = keeper(&dir);
    next.offer_recovered();
    next.answer_box(Some(0));
    assert!(matches!(next.asks.up(), Some((_, Ask::Lossy(..)))));
    next.answer_box(Some(0));
    assert_eq!((next.edit.text().as_str(), &next.path), ("ba\u{FFFD}", &None));
    paste(&mut next, "c");
    at(&mut next, Instant::now() + REST * 2);
    drop(next);
    let again = recovered(&dir);
    assert_eq!((again.edit.text().as_str(), &again.path), ("cba\u{FFFD}", &None));
}

#[test]
fn save_as_of_a_recovered_text_on_its_own_name_asks_over_a_file_written_since() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let file = tmp.path().join("list.txt");
    for (since, asks) in [(Some("milk"), false), (Some("milk, eggs"), true), (None, false)] {
        let dir = tmp.path().join("recovery");
        std::fs::write(&file, "milk").expect("write");
        let mut np = Notepad::new(Some(file.clone()));
        np.rescue_dir = Some(dir.clone());
        paste(&mut np, "bread, ");
        np.rescue();
        drop(np);
        match since {
            Some(text) => std::fs::write(&file, text).expect("write"),
            None => std::fs::remove_file(&file).expect("remove"),
        }

        let mut next = recovered(&dir);
        next.saveas_dialog();
        next.saveas_driven(repriseapp::filedlg::Driven::Picked(file.clone()));
        if asks {
            assert!(matches!(next.asks.up(), Some((_, Ask::Overwrite(p, _))) if *p == file));
            assert_eq!(std::fs::read_to_string(&file).ok().as_deref(), since);
            assert_eq!(kept(&dir).len(), 1);
            next.answer_box(Some(0));
        }
        assert!(next.asks.is_empty());
        let saved = std::fs::read_to_string(&file).expect("read");
        assert_eq!(saved, "bread, milk");
        assert!(!next.dirty() && kept(&dir).is_empty());
    }
}
