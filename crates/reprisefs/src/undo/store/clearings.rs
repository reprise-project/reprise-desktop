//! Clearings of one bin beside another process, which is this test binary running
//! [`the_other_process`].

use super::*;
use crate::bindir::{CLEARING, ClearingStep};
use crate::removal::{Removal, RemoveEvent, RemoveJob};
use crate::trash;
use crate::trash::Trashed;
use std::process::{Child, Command, Stdio};

const STEPS: [ClearingStep; 5] = [
    ClearingStep::Listed,
    ClearingStep::Found,
    ClearingStep::Moved,
    ClearingStep::Unlisted,
    ClearingStep::Erasing,
];

/// The test's folder, the file the other process deletes, and the step its clearing stops at.
const OTHER: [&str; 3] = ["REPRISE_TEST_BIN", "REPRISE_TEST_DELETES", "REPRISE_TEST_STOPS"];

/// What one process sees of the bin in `dir`.
struct Seen {
    dir: PathBuf,
    bins: Bins,
    history: SharedUndo,
    limit: u64,
}

impl Seen {
    fn new(dir: &Path) -> Seen {
        let mut bins = Bins::new(dir.join("Trash"), Vec::new());
        bins.policy.global.max_percent = 1;
        let history = SharedUndo::at(dir.join("reprise-undo"));
        bins.history = history.clone();
        Seen {
            dir: dir.into(),
            limit: (bins.policy.global).cap(crate::bincap::drive_size(dir)),
            bins,
            history,
        }
    }

    /// The bin at its limit with `old`, a folder of three files whose Delete is in the history.
    fn full(dir: &Path) -> (Seen, Trashed) {
        let seen = Seen::new(dir);
        std::fs::create_dir(dir.join("old")).unwrap();
        for name in ["1", "2", "3"] {
            seen.file(&format!("old/{name}"), 3);
        }
        let old = seen.bins.trash_only(&dir.join("old"), None).unwrap();
        let text = std::fs::read_to_string(&old.info).unwrap();
        let (head, _) = text.split_once("DeletionDate=").unwrap();
        std::fs::write(&old.info, format!("{head}DeletionDate=2001-01-01T00:00:00\n")).unwrap();
        let old = trash::trashed(&old.files).unwrap();
        seen.history.push(Undoable::Trash(old.clone()));
        (seen, old)
    }

    /// In tenths of the bin's limit.
    fn file(&self, name: &str, tenths: u64) -> PathBuf {
        let path = self.dir.join(name);
        let file = File::create(&path).unwrap();
        file.set_len(self.limit * tenths / 10).unwrap();
        path
    }

    /// As a window does.
    fn delete(&self, name: &str) -> Trashed {
        let mut filled = self.history.hold_bins();
        let gone = self.bins.trash_only(&self.dir.join(name), None).unwrap();
        filled.deleted(&gone.files);
        self.history.push(Undoable::Trash(gone.clone()));
        self.history.make_room(&self.bins, filled);
        gone
    }

    fn names(&self, of: &str) -> Vec<String> {
        let mut all: Vec<_> = (std::fs::read_dir(self.dir.join("Trash").join(of)))
            .map(|kids| kids.map(|e| e.unwrap().file_name().into_string().unwrap()).collect())
            .unwrap_or_default();
        all.sort();
        all
    }

    /// Whether the job of `item` alone fails.
    fn refuses(&self, item: Removal) -> bool {
        let mut job = RemoveJob::start(vec![item], Some(self.bins.clone()), || {});
        let mut events = Vec::new();
        while !job.is_finished() {
            events.extend(job.poll());
            std::thread::sleep(Duration::from_millis(1));
        }
        matches!(events[0], RemoveEvent::Failed { .. })
    }

    fn undo(&self) -> Option<io::Error> {
        let (undo, running) = self.history.take().unwrap();
        let (done, error, reversed) = undo.reverse(Some(&self.bins), false);
        (self.history).put_back(undo, running, done, error.as_ref(), reversed).unwrap();
        error
    }
}

/// Killed on drop.
struct Other {
    child: Child,
    dir: PathBuf,
}

impl Other {
    /// Returns when the clearing of its Delete stands at `step`.
    fn deletes(dir: &Path, name: &str, step: ClearingStep) -> Other {
        let test = "undo::store::clearings::the_other_process";
        let mut child = Command::new(std::env::current_exe().unwrap());
        child.args(["--exact", test, "--nocapture"]);
        child.env(OTHER[0], dir).env(OTHER[1], name);
        child.env(OTHER[2], format!("{step:?}"));
        let mut other =
            Other { child: child.stdout(Stdio::null()).spawn().unwrap(), dir: dir.into() };
        other.wait_for("stands");
        other
    }

    fn wait_for(&mut self, mark: &str) {
        let start = Instant::now();
        while !self.dir.join(mark).exists() {
            let ended = self.child.try_wait().unwrap();
            assert!(ended.is_none(), "the other process ended: {ended:?}");
            assert!(start.elapsed() < Duration::from_secs(30), "no {mark}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn goes_on(mut self) {
        std::fs::write(self.dir.join("go"), "").unwrap();
        assert!(self.child.wait().unwrap().success());
        std::fs::remove_file(self.dir.join("go")).unwrap();
        std::fs::remove_file(self.dir.join("stands")).unwrap();
    }
}

impl Drop for Other {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn the_other_process() {
    let [Some(dir), Some(name), Some(stops)] = OTHER.map(std::env::var_os) else {
        return;
    };
    let seen = Seen::new(Path::new(&dir));
    let at = seen.dir.clone();
    CLEARING.set(Some(Box::new(move |step| {
        if stops != *format!("{step:?}") || at.join("stands").exists() {
            return;
        }
        if step == ClearingStep::Erasing {
            for aside in std::fs::read_dir(at.join("Trash/expunged")).unwrap() {
                let _ = std::fs::remove_file(aside.unwrap().path().join("1"));
            }
        }
        std::fs::write(at.join("stands"), "").unwrap();
        while !at.join("go").exists() {
            std::thread::sleep(Duration::from_millis(5));
        }
    })));
    seen.delete(name.to_str().unwrap());
}

#[test]
fn a_delete_beside_a_clearing_clears_too_and_keeps_its_own_item() {
    let t = tempfile::tempdir().unwrap();
    let (seen, _) = Seen::full(t.path());
    seen.file("one", 5);
    seen.file("two", 6);
    let other = Other::deletes(t.path(), "one", ClearingStep::Erasing);
    assert_eq!(seen.names("files"), ["one"]);
    let two = seen.delete("two");
    assert_eq!(seen.names("files"), ["two"], "the last Delete's item stays");
    other.goes_on();
    assert_eq!(seen.names("files"), ["two"]);
    assert_eq!(seen.names("info"), ["two.trashinfo"]);
    assert!(seen.names("expunged").is_empty());
    assert!(seen.undo().is_none(), "the last Delete is on top");
    assert!(two.original.exists() && seen.history.head().is_none());
}

#[test]
fn an_item_on_its_way_out_of_the_bin_is_whole_or_gone_for_everyone_else() {
    for step in STEPS {
        let t = tempfile::tempdir().unwrap();
        let (seen, old) = Seen::full(t.path());
        seen.file("one", 5);
        let folder = t.path().join("folder");
        std::fs::create_dir(&folder).unwrap();
        let other = Other::deletes(t.path(), "one", step);
        let whole = matches!(step, ClearingStep::Listed | ClearingStep::Found);
        assert_eq!(old.files.exists(), whole, "{step:?}");
        if whole {
            continue;
        }
        let restore = |record: Option<Trashed>, into: Option<&PathBuf>| Removal::Restore {
            files: old.files.clone(),
            record,
            over: None,
            into: into.cloned(),
        };
        let listed = Some(old.clone());
        assert!(seen.refuses(restore(listed.clone(), None)), "{step:?}");
        for record in [listed, None] {
            assert!(seen.refuses(restore(record, Some(&folder))), "{step:?}");
        }
        assert!(!old.original.exists() && !folder.join("old").exists());
        trash::empty_in(&seen.bins.home).unwrap();
        assert!(seen.names("files").is_empty());
        other.goes_on();
        for of in ["files", "info", "expunged"] {
            assert!(seen.names(of).is_empty(), "{step:?}: {of}");
        }
    }
}

#[test]
fn a_clearing_killed_at_any_step_leaves_no_part_of_an_item_and_the_next_one_ends_it() {
    for step in STEPS {
        let t = tempfile::tempdir().unwrap();
        let (seen, old) = Seen::full(t.path());
        seen.file("one", 5);
        seen.file("two", 6);
        drop(Other::deletes(t.path(), "one", step));
        if matches!(step, ClearingStep::Listed | ClearingStep::Found) {
            assert_eq!(std::fs::read_dir(&old.files).unwrap().count(), 3);
            assert_eq!(trash::trashed(&old.files).unwrap(), old);
        } else {
            assert_eq!(seen.names("files"), ["one"], "{step:?}");
            let listed: Vec<_> = (seen.names("info").into_iter())
                .filter(|record| trash::trashed(&old.files).is_err() || record != "old.trashinfo")
                .collect();
            assert_eq!(listed, ["one.trashinfo"], "{step:?}");
        }
        seen.delete("two");
        assert_eq!(seen.names("files"), ["two"], "{step:?}");
        assert!(seen.names("expunged").is_empty(), "{step:?}");
        assert_eq!(trash::empty_in(&seen.bins.home).unwrap(), 1);
        assert!(seen.names("info").is_empty(), "{step:?}");
    }
}

/// The name in the bin is free again as soon as its item is aside.
#[test]
fn a_delete_of_a_file_whose_namesake_is_being_erased_keeps_its_undo() {
    let t = tempfile::tempdir().unwrap();
    let (seen, old) = Seen::full(t.path());
    seen.file("one", 5);
    let other = Other::deletes(t.path(), "one", ClearingStep::Erasing);
    seen.file("old", 1);
    let new = seen.delete("old");
    assert_eq!(new.files, old.files);
    other.goes_on();
    assert_eq!(seen.names("files"), ["old", "one"]);
    assert!(seen.undo().is_none());
    assert!(new.original.is_file(), "the last action is the one undone");
}

#[test]
fn an_undo_that_a_clearing_keeps_waiting_says_so() {
    let t = tempfile::tempdir().unwrap();
    let (seen, _) = Seen::full(t.path());
    seen.file("one", 5);
    let other = Other::deletes(t.path(), "one", ClearingStep::Moved);
    assert!(seen.history.take().is_none());
    assert_eq!(seen.history.held(), Some(Hold::Room));
    assert_eq!(seen.history.held_by_job(), None);
    other.goes_on();
    assert_eq!(seen.history.held(), None);
    let t = tempfile::tempdir().unwrap();
    let (seen, _) = Seen::full(t.path());
    seen.file("one", 5);
    let _other = Other::deletes(t.path(), "one", ClearingStep::Erasing);
    assert_eq!(seen.history.held(), None, "an erase keeps no one waiting");
}

/// As an older Reprise's undo does, which knows no `.putting`.
#[test]
fn a_clearing_takes_nothing_while_an_undo_holds_the_run_file_alone() {
    let t = tempfile::tempdir().unwrap();
    let (seen, _) = Seen::full(t.path());
    seen.file("one", 5);
    let run = hold(&beside(&t.path().join("reprise-undo"), ".run"), None).unwrap();
    seen.delete("one");
    assert_eq!(seen.names("files"), ["old", "one"]);
    drop(run);
    seen.file("two", 1);
    seen.delete("two");
    assert_eq!(seen.names("files"), ["one", "two"]);
}

#[test]
fn a_delete_outside_explorer_makes_its_room_once_and_is_the_next_undo() {
    let t = tempfile::tempdir().unwrap();
    let (seen, _) = Seen::full(t.path());
    let mut trashing = trash::Trashing::into(Some(seen.bins.clone()));
    trashing.trash(&seen.file("last", 5), None).unwrap();
    assert!(seen.bins.home.join("files/old").exists());
    drop(trashing);
    assert!(!seen.bins.home.join("files/old").exists());
    assert!(seen.undo().is_none());
    assert!(t.path().join("last").exists());
}

#[test]
fn a_clearing_erases_nothing_after_someone_else_changed_the_bin() {
    let t = tempfile::tempdir().unwrap();
    let (seen, old) = Seen::full(t.path());
    seen.file("one", 5);
    let other = Other::deletes(t.path(), "one", ClearingStep::Listed);
    assert!(seen.undo().is_none());
    assert_eq!(seen.names("files"), ["old"]);
    other.goes_on();
    assert_eq!(seen.names("files"), ["old"]);
    assert!(seen.undo().is_none());
    assert!(old.original.exists());

    // A Delete at home and on a stick, and a put onto the stick while the home trash is erased.
    let t = tempfile::tempdir().unwrap();
    let (mut seen, old) = Seen::full(t.path());
    std::fs::create_dir(t.path().join("stick")).unwrap();
    seen.bins.mounts = vec![t.path().join("stick")];
    let mut delete = seen.history.hold_bins();
    for name in ["one", "stick/two"] {
        let gone = seen.bins.trash_only(&seen.file(name, 6), None).unwrap();
        delete.deleted(&gone.files);
        seen.history.push(Undoable::Trash(gone));
    }
    let put = std::rc::Rc::new(std::cell::OnceCell::new());
    let (at, window, told) = (seen.file("stick/x", 6), Seen::new(t.path()), put.clone());
    let bins = seen.bins.clone();
    CLEARING.set(Some(Box::new(move |step| {
        if step == ClearingStep::Erasing && told.get().is_none() {
            let mut put = window.history.hold_bins();
            let replaced = bins.trash_only(&at, None).unwrap();
            put.add([replaced.files.clone()]);
            window.history.push(Undoable::Trash(replaced.clone()));
            window.history.make_room(&bins, put);
            told.set(replaced).unwrap();
        }
    })));
    seen.history.make_room(&seen.bins, delete);
    CLEARING.set(None);
    assert!(!old.files.exists());
    assert!(put.get().expect("the put ran").files.exists());
}

#[test]
fn nothing_beside_a_bin_is_erased_when_the_folder_that_holds_the_bin_is_named_files() {
    for (on_stick, killed) in [(false, false), (false, true), (true, false), (true, true)] {
        let t = tempfile::tempdir().unwrap();
        let folder = t.path().join("files");
        std::fs::create_dir_all(t.path().join("expunged")).unwrap();
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(t.path().join("expunged/theirs"), "x").unwrap();
        let mut seen = Seen::new(&folder);
        let mut root = seen.bins.home.clone();
        if on_stick {
            seen.bins = Bins {
                home: t.path().join("home/Trash"),
                mounts: vec![folder.clone()],
                ..seen.bins
            };
            root = folder.join(format!(".Trash-{}", seen.bins.uid));
        }
        seen.file("beside", 20);
        let old = seen.bins.trash_only(&seen.file("old", 9), None).unwrap();
        assert_eq!(old.files, root.join("files/old"));
        if killed {
            let mut filled = seen.history.hold_bins();
            filled.add([old.files.clone()]);
            drop(filled);
            seen.file("one", 5);
            let one = seen.bins.trash_only(&folder.join("one"), None).unwrap();
            let mut put = seen.history.hold_bins();
            put.add([one.files]);
            seen.history.make_room(&seen.bins, put);
        } else {
            seen.file("one", 5);
            seen.delete("one");
        }
        let beside = [folder.join("beside"), t.path().join("expunged/theirs")];
        let left = beside.map(|path| path.exists());
        assert_eq!(left, [true; 2], "on the stick: {on_stick}, killed: {killed}");
        assert!(root.join("files/one").exists());
        assert!(!old.files.exists(), "the oldest goes");
    }
}

/// Each rewrite of a long history takes its time, with the bins held.
#[test]
fn the_items_that_one_look_takes_leave_the_history_together_before_the_first_is_erased() {
    let t = tempfile::tempdir().unwrap();
    let (seen, _) = Seen::full(t.path());
    for name in ["b", "c"] {
        let gone = seen.bins.trash_only(&seen.file(name, 5), None).unwrap();
        seen.history.push(Undoable::Trash(gone));
    }
    seen.file("new", 9);
    let looks = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let (at, history, told) = (t.path().to_path_buf(), seen.history.clone(), looks.clone());
    CLEARING.set(Some(Box::new(move |step| {
        if step == ClearingStep::Erasing {
            let left = Seen::new(&at).names("files");
            told.borrow_mut().push((left, history.read(|s| s.entries.len())));
        }
    })));
    seen.delete("new");
    CLEARING.set(None);
    assert_eq!(*looks.borrow(), vec![(vec!["new".to_string()], 1); 3]);
}
