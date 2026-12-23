//! Clearings of one Recycle Bin beside what other processes do there. The other process is this
//! test binary again, running [`the_other_process`].

use super::*;
use crate::bincap::DEAD;
use crate::bindir::{CLEARING, ClearingStep};
use crate::removal::{Removal, RemoveEvent, RemoveJob};
use crate::trash;
use std::process::{Child, Command, Stdio};

const STEPS: [ClearingStep; 5] = [
    ClearingStep::Taken,
    ClearingStep::Found,
    ClearingStep::Moved,
    ClearingStep::Unlisted,
    ClearingStep::Erasing,
];

/// The folder of the test that runs the other process, the file it deletes and the step of its
/// clearing where it stops.
const OTHER: [&str; 3] = [
    "REPRISE_TEST_BIN",
    "REPRISE_TEST_DELETES",
    "REPRISE_TEST_STOPS",
];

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

    /// The bin with `old` in it, a folder of three files at the bin's limit, whose Delete is in the
    /// history.
    fn full(dir: &Path) -> (Seen, Trashed) {
        let seen = Seen::new(dir);
        std::fs::create_dir(dir.join("old")).unwrap();
        for name in ["1", "2", "3"] {
            seen.file(&format!("old/{name}"), 3);
        }
        let old = seen.bins.trash_only(&dir.join("old"), None).unwrap();
        let text = std::fs::read_to_string(&old.info).unwrap();
        let (head, _) = text.split_once("DeletionDate=").unwrap();
        std::fs::write(
            &old.info,
            format!("{head}DeletionDate=2001-01-01T00:00:00\n"),
        )
        .unwrap();
        let old = trash::trashed(&old.files).unwrap();
        seen.history.push(Undoable::Trash(old.clone()));
        (seen, old)
    }

    /// A file of so many tenths of the bin's limit.
    fn file(&self, name: &str, tenths: u64) -> PathBuf {
        let path = self.dir.join(name);
        let file = File::create(&path).unwrap();
        file.set_len(self.limit * tenths / 10).unwrap();
        path
    }

    /// Deletes `name` as a window does.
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
            .map(|kids| {
                kids.map(|e| e.unwrap().file_name().into_string().unwrap())
                    .collect()
            })
            .unwrap_or_default();
        all.sort();
        all
    }

    /// The files left of what is aside.
    fn left_aside(&self) -> usize {
        let aside = self.dir.join("Trash/expunged");
        let folders = std::fs::read_dir(aside).into_iter().flatten().flatten();
        folders
            .flat_map(|e| std::fs::read_dir(e.path()))
            .flatten()
            .count()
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
        (self.history).put_back(undo, running, done, error.as_ref(), reversed);
        error
    }
}

/// The other process, killed when dropped.
struct Other {
    child: Child,
    dir: PathBuf,
}

impl Other {
    /// Deletes `name` in `dir`, and returns when its clearing stands at `step`.
    fn deletes(dir: &Path, name: &str, step: ClearingStep) -> Other {
        let test = "undo::store::clearings::the_other_process";
        let mut child = Command::new(std::env::current_exe().unwrap());
        child.args(["--exact", test, "--nocapture"]);
        child.env(OTHER[0], dir).env(OTHER[1], name);
        child.env(OTHER[2], format!("{step:?}"));
        let mut other = Other {
            child: child.stdout(Stdio::null()).spawn().unwrap(),
            dir: dir.into(),
        };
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

    /// Lets its clearing go on to the end.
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
fn a_delete_beside_a_clearing_erases_nothing_and_that_one_clears_for_it_too() {
    let t = tempfile::tempdir().unwrap();
    let (seen, _) = Seen::full(t.path());
    seen.file("one", 5);
    seen.file("two", 6);
    let other = Other::deletes(t.path(), "one", ClearingStep::Erasing);
    assert_eq!(seen.names("files"), ["one"]);
    let two = seen.delete("two");
    assert_eq!(seen.names("files"), ["one", "two"]);
    assert_eq!(seen.left_aside(), 2, "the other one erases that");
    other.goes_on();
    assert_eq!(seen.names("files"), ["two"], "the last Delete's item stays");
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
        let whole = matches!(step, ClearingStep::Taken | ClearingStep::Found);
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
        let left = seen.left_aside();
        trash::empty_in(&seen.bins.home).unwrap();
        assert!(seen.names("files").is_empty());
        assert_eq!(seen.left_aside(), left, "{step:?}: the other one's work");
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
        if matches!(step, ClearingStep::Taken | ClearingStep::Found) {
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
    assert!(Hold::Room.why().is_some());
    assert_eq!(seen.history.held_by_job(), None);
    other.goes_on();
    assert_eq!(seen.history.held(), None);
    let t = tempfile::tempdir().unwrap();
    let (seen, _) = Seen::full(t.path());
    seen.file("one", 5);
    let _other = Other::deletes(t.path(), "one", ClearingStep::Erasing);
    assert_eq!(seen.history.held(), None, "an erase keeps no one waiting");
}

/// As an undo of an older Reprise does, which knows nothing of `.putting`.
#[test]
fn a_clearing_takes_nothing_while_an_undo_holds_the_run_file_alone() {
    let t = tempfile::tempdir().unwrap();
    let (seen, _) = Seen::full(t.path());
    seen.file("one", 5);
    let run = hold(&beside(&t.path().join("reprise-undo"), ".run"), None).unwrap();
    seen.delete("one");
    assert_eq!(seen.names("files"), ["old", "one"]);
    drop(run);
    seen.history.make_all_room(&seen.bins, Filled::default());
    assert_eq!(seen.names("files"), ["old", "one"], "the history needs it");
    seen.file("two", 1);
    seen.delete("two");
    assert_eq!(seen.names("files"), ["one", "two"]);
}

/// Each look of a clearing waits for a while as long as another job is open.
#[test]
fn a_delete_of_many_files_outside_explorer_makes_their_room_once() {
    let t = tempfile::tempdir().unwrap();
    let (seen, _) = Seen::full(t.path());
    let job = seen.history.hold_bins();
    let start = Instant::now();
    let mut trashing = trash::Trashing::into(Some(seen.bins.clone()));
    for n in 0..30 {
        trashing
            .trash(&seen.file(&format!("{n}"), 0), None)
            .unwrap();
    }
    drop(trashing);
    assert!(start.elapsed() < PATIENCE * 15, "{:?}", start.elapsed());
    drop(job);
    assert!(seen.bins.home.join("files/old").exists());
    let mut trashing = trash::Trashing::into(Some(seen.bins.clone()));
    trashing.trash(&seen.file("last", 5), None).unwrap();
    assert!(seen.bins.home.join("files/old").exists());
    drop(trashing);
    assert!(!seen.bins.home.join("files/old").exists());
}

/// The first Delete's item is what its clearing was to keep.
#[test]
fn a_delete_that_ends_before_a_clearing_looks_at_the_bin_keeps_its_item() {
    let t = tempfile::tempdir().unwrap();
    let (seen, _) = Seen::full(t.path());
    seen.file("one", 5);
    seen.file("two", 6);
    let other = Other::deletes(t.path(), "one", ClearingStep::Taken);
    let two = seen.delete("two");
    assert_eq!(seen.names("files"), ["old", "one", "two"]);
    other.goes_on();
    assert_eq!(seen.names("files"), ["two"]);
    assert!(seen.undo().is_none());
    assert!(two.original.exists());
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
            seen.bins.trash_only(&folder.join("one"), None).unwrap();
            seen.history.make_all_room(&seen.bins, Filled::default());
        } else {
            seen.file("one", 5);
            seen.delete("one");
        }
        let beside = [folder.join("beside"), t.path().join("expunged/theirs")];
        let left = beside.map(|path| path.exists());
        assert_eq!(
            left, [true; 2],
            "on the stick: {on_stick}, killed: {killed}"
        );
        assert!(root.join("files/one").exists());
        assert!(!old.files.exists(), "the oldest goes");
    }
}

#[test]
fn the_list_of_the_bins_that_wait_reads_back_whatever_the_names_in_it() {
    let t = tempfile::tempdir().unwrap();
    let path = t.path().join("putting");
    let roots = [
        "/home/u/files/Trash",
        "/media/a\nb/.Trash/1000",
        "/media/files/.Trash-1000",
    ];
    for keep in [None, Some("files"), Some("a\nb"), Some("Trash")] {
        std::fs::write(&path, "neither\0\0").unwrap();
        let bins = roots.map(|root| (Path::new(root), keep.map(OsStr::new)));
        list_waiting(&path, bins);
        let file = (OpenOptions::new().read(true).write(true).open(&path)).unwrap();
        let all = bins.map(|(root, keep)| (root.to_path_buf(), keep.map(OsStr::to_os_string)));
        assert_eq!(waiting(&file).unwrap(), BTreeMap::from(all.clone()));
        assert_eq!(take_waiting(&file, &all[0].0).unwrap(), all[0].1);
        assert_eq!(waiting(&file).unwrap(), all[1..].iter().cloned().collect());
    }
}

#[test]
fn no_folder_is_cleared_but_the_home_trash_and_this_users_at_the_top_of_a_drive() {
    let t = tempfile::tempdir().unwrap();
    let bins = Bins::new(t.path().join("files/Trash"), vec![t.path().join("stick")]);
    let uid = bins.uid;
    let clears = |root: &str| {
        let root = t.path().join(root);
        std::fs::create_dir_all(root.join("expunged/in")).unwrap();
        let _ = Clearing::start(&bins, &root);
        !root.join("expunged/in").exists()
    };
    assert!(clears("files/Trash"));
    assert!(clears(&format!("stick/.Trash-{uid}")));
    for other in [
        ".",
        "files",
        "files/Trash/files",
        "stick",
        "stick/.Trash",
        &format!("stick/.Trash-{}", uid + 1),
        &format!("stick/in/.Trash-{uid}"),
        &format!("other/.Trash-{uid}"),
    ] {
        assert!(!clears(other), "{other}");
    }
    assert!(bins.is_root(&t.path().join(format!("stick/.Trash/{uid}"))));
}

#[test]
fn a_bin_whose_drive_stopped_answering_holds_up_no_other_bin() {
    let t = tempfile::tempdir().unwrap();
    let (mut seen, _) = Seen::full(t.path());
    std::fs::create_dir(t.path().join("stick")).unwrap();
    seen.bins.mounts = vec![t.path().join("stick")];
    let on_stick = seen.bins.trash_only(&seen.file("stick/x", 1), None);
    let on_stick = on_stick.unwrap().files;
    let dead = trash::bin_root(&on_stick).unwrap();
    // Its job is killed.
    seen.history.hold_bins().add([on_stick.clone()]);
    DEAD.lock().unwrap().insert(dead.into());
    seen.file("one", 5);
    seen.delete("one");
    assert_eq!(seen.names("files"), ["one"], "a Delete outside Explorer");
    let in_explorer = |name: &str, tenths: u64| {
        let mut filled = seen.history.hold_bins();
        let gone = seen.bins.trash_only(&seen.file(name, tenths), None);
        filled.deleted(&gone.unwrap().files);
        let (bins, history) = (seen.bins.clone(), seen.history.clone());
        std::thread::spawn(move || history.make_all_room(&bins, filled))
    };
    let until = |what: &str, done: &dyn Fn() -> bool| {
        let start = Instant::now();
        while !done() {
            assert!(start.elapsed() < Duration::from_secs(30), "{what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    let first = in_explorer("two", 6);
    until("the home trash is cut back", &|| {
        seen.names("files") == ["two"]
    });
    let second = in_explorer("three", 5);
    until("the next job ends", &|| second.is_finished());
    assert_eq!(seen.names("files"), ["three"]);
    assert!(!first.is_finished(), "it hangs on the drive");
    DEAD.lock().unwrap().remove(dead);
    first.join().unwrap();
    let putting = File::open(t.path().join("reprise-undo.putting")).unwrap();
    assert!(waiting(&putting).unwrap().is_empty());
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
            told.borrow_mut()
                .push((left, history.read(|s| s.entries.len())));
        }
    })));
    seen.delete("new");
    CLEARING.set(None);
    assert_eq!(*looks.borrow(), vec![(vec!["new".to_string()], 1); 3]);
}
