//! Inotify on a folder tree's open nodes: names each folder that gained or lost a subfolder, or a
//! file the caller's test takes, or went away.
//!
//! Adding a folder walks its path, which blocks on a dead mount, so [`SubfolderWatch::set`] hands
//! the adds to the host as a [`SubfolderAdder`] to run off its loop.

use crate::folderwatch::{rest_of_burst, settle};
use inotify::{EventMask, Inotify, WatchDescriptor, WatchMask, Watches};
use reprisebus::mutex::lock;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::ffi::OsStr;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, Weak};
use std::time::Instant;

fn mask() -> WatchMask {
    WatchMask::CREATE
        | WatchMask::DELETE
        | WatchMask::MOVED_FROM
        | WatchMask::MOVED_TO
        | WatchMask::MOVE_SELF
        | WatchMask::DELETE_SELF
        | WatchMask::ONLYDIR
}

#[derive(Default)]
struct Shared {
    wanted: HashSet<PathBuf>,
    /// Two paths onto one folder (a bind mount) share a descriptor.
    wds: HashMap<WatchDescriptor, Vec<PathBuf>>,
    changed: BTreeSet<PathBuf>,
}

impl Shared {
    /// True when it changed a folder. `files`: which files count.
    fn note(&mut self, e: &inotify::Event<&OsStr>, files: &dyn Fn(&OsStr) -> bool) -> bool {
        if e.mask.contains(EventMask::Q_OVERFLOW) {
            let all: Vec<PathBuf> = self.wds.values().flatten().cloned().collect();
            self.changed.extend(all);
            return true;
        }
        let unmounted = e.mask.contains(EventMask::UNMOUNT);
        let gone = unmounted || (e.mask).intersects(EventMask::MOVE_SELF | EventMask::DELETE_SELF);
        let entry = e.mask.intersects(
            EventMask::CREATE | EventMask::DELETE | EventMask::MOVED_FROM | EventMask::MOVED_TO,
        );
        if e.mask.contains(EventMask::IGNORED) || gone {
            // The kernel dropped the watch, or it now follows a moved folder elsewhere. The next
            // set adds the paths again.
            let Some(paths) = self.wds.remove(&e.wd) else {
                return false;
            };
            for p in &paths {
                self.wanted.remove(p);
            }
            if !gone {
                return false;
            }
            if unmounted {
                // The folder above tells a mount point from a plain folder, and hears nothing.
                self.changed.extend(paths.iter().filter_map(|p| Some(p.parent()?.to_path_buf())));
            }
            self.changed.extend(paths);
            return true;
        }
        match self.wds.get(&e.wd) {
            Some(paths)
                if entry && (e.mask.contains(EventMask::ISDIR) || e.name.is_some_and(files)) =>
            {
                self.changed.extend(paths.iter().cloned());
                true
            }
            _ => false,
        }
    }
}

pub struct SubfolderWatch {
    watches: Watches,
    shared: Arc<Mutex<Shared>>,
    /// The thread holds a `Weak` of it, and ends once it is gone.
    alive: Arc<()>,
}

impl SubfolderWatch {
    /// `wake` runs on the watch's own thread once a change settles. A file counts when `files`
    /// takes its name.
    pub fn new(
        files: impl Fn(&OsStr) -> bool + Send + 'static,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> io::Result<SubfolderWatch> {
        let mut inotify = Inotify::init()?;
        let watches = inotify.watches();
        let shared: Arc<Mutex<Shared>> = Arc::default();
        let alive = Arc::new(());
        let seen = shared.clone();
        let weak: Weak<()> = Arc::downgrade(&alive);
        let mut drop_watches = watches.clone();
        std::thread::Builder::new().name("subfolder-watch".to_string()).spawn(move || {
            let mut buf = [0u8; 4096];
            let mut last_wake: Option<Instant> = None;
            let mut note = |events: inotify::Events| {
                let mut seen = lock(&seen);
                let mut any = false;
                for e in events {
                    if e.mask.contains(EventMask::MOVE_SELF) {
                        let _ = drop_watches.remove(e.wd.clone());
                    }
                    any |= seen.note(&e, &files);
                }
                any
            };
            loop {
                match inotify.read_events_blocking(&mut buf) {
                    Ok(events) => {
                        if weak.strong_count() == 0 {
                            return;
                        }
                        if !note(events) {
                            continue;
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(e) => {
                        log::warn!("subfolder watch stopped: {e}");
                        return;
                    }
                }
                std::thread::sleep(settle(last_wake.map(|t| t.elapsed())));
                rest_of_burst(&mut inotify, &mut buf, |events| _ = note(events));
                if weak.strong_count() == 0 {
                    return;
                }
                wake();
                last_wake = Some(Instant::now());
            }
        })?;
        Ok(SubfolderWatch { watches, shared, alive })
    }

    /// Watch `dirs` and nothing else: a folder left out stops counting at once, and the returned
    /// [`SubfolderAdder`] adds the new ones. Each folder costs one inotify watch.
    pub fn set(&mut self, dirs: &[PathBuf]) -> SubfolderAdder {
        let mut shared = lock(&self.shared);
        let wanted: HashSet<PathBuf> = dirs.iter().cloned().collect();
        let mut dropped = Vec::new();
        shared.wds.retain(|wd, paths| {
            paths.retain(|p| wanted.contains(p));
            let keep = !paths.is_empty();
            if !keep {
                dropped.push(wd.clone());
            }
            keep
        });
        let new: Vec<PathBuf> =
            (dirs.iter()).filter(|d| !shared.wanted.contains(*d)).cloned().collect();
        let Shared { wanted: was, changed, .. } = &mut *shared;
        changed.retain(|p| wanted.contains(p));
        *was = wanted;
        drop(shared);
        for wd in dropped {
            let _ = self.watches.remove(wd);
        }
        SubfolderAdder { watches: self.watches.clone(), shared: self.shared.clone(), dirs: new }
    }

    /// Since the last call; also folders that went away.
    pub fn take_changed(&mut self) -> Vec<PathBuf> {
        let mut shared = lock(&self.shared);
        std::mem::take(&mut shared.changed).into_iter().collect()
    }

    /// Whether `dir` is watched, for tests in other crates to change it only once it is.
    #[doc(hidden)]
    pub fn watching(&self, dir: &std::path::Path) -> bool {
        lock(&self.shared).wds.values().flatten().any(|p| p == dir)
    }
}

impl Drop for SubfolderWatch {
    fn drop(&mut self) {
        // Taking a watch off queues IN_IGNORED, which wakes the thread to find `alive` gone. Out
        // of watches, a watch on `/` cannot be added, so the folders' own are taken off.
        self.alive = Arc::new(());
        let wds: Vec<WatchDescriptor> = lock(&self.shared).wds.drain().map(|(wd, _)| wd).collect();
        let mut woke = false;
        for wd in wds {
            woke |= self.watches.remove(wd).is_ok();
        }
        if !woke && let Ok(wd) = self.watches.add("/", WatchMask::DELETE_SELF) {
            let _ = self.watches.remove(wd);
        }
    }
}

/// So that running out is warned of once.
static OUT_OF_WATCHES: AtomicBool = AtomicBool::new(false);

/// Run it on a thread that may block for as long as a folder's file system does. It skips a folder
/// that a later set left out.
#[must_use = "the folders are watched once the adder runs"]
pub struct SubfolderAdder {
    watches: Watches,
    shared: Arc<Mutex<Shared>>,
    dirs: Vec<PathBuf>,
}

impl SubfolderAdder {
    /// Then no thread is needed.
    pub fn is_empty(&self) -> bool {
        self.dirs.is_empty()
    }

    pub fn run(mut self) {
        for dir in std::mem::take(&mut self.dirs) {
            if !lock(&self.shared).wanted.contains(&dir) {
                continue;
            }
            let wd = match self.watches.add(&dir, mask()) {
                Ok(wd) => wd,
                Err(e) => {
                    if e.raw_os_error() == Some(libc::ENOSPC) && !OUT_OF_WATCHES.swap(true, Relaxed)
                    {
                        log::warn!("out of inotify watches (fs.inotify.max_user_watches)");
                    } else {
                        log::debug!("cannot watch {}: {e}", dir.display());
                    }
                    // The next set tries it again.
                    lock(&self.shared).wanted.remove(&dir);
                    continue;
                }
            };
            let mut shared = lock(&self.shared);
            let wanted = shared.wanted.contains(&dir);
            let paths = shared.wds.entry(wd.clone()).or_default();
            if wanted && !paths.contains(&dir) {
                paths.push(dir);
            } else if paths.is_empty() {
                shared.wds.remove(&wd);
                drop(shared);
                let _ = self.watches.remove(wd);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisebus::testsession::TestDir as _;
    use std::path::Path;
    use std::time::Duration;

    fn watch(dirs: &[&Path]) -> SubfolderWatch {
        let mut w = SubfolderWatch::new(|n| n.as_encoded_bytes().ends_with(b".zip"), || {})
            .expect("inotify");
        let dirs: Vec<PathBuf> = dirs.iter().map(|d| d.to_path_buf()).collect();
        w.set(&dirs).run();
        w
    }

    /// The folders changed within a deadline, or none.
    fn changed_soon(w: &mut SubfolderWatch) -> Vec<PathBuf> {
        let mut changed = Vec::new();
        reprisebus::testbus::until("a change", || {
            changed = w.take_changed();
            !changed.is_empty()
        });
        changed
    }

    /// Over two settles.
    fn quiet(w: &mut SubfolderWatch) -> bool {
        std::thread::sleep(Duration::from_millis(300));
        w.take_changed().is_empty()
    }

    #[test]
    fn a_subfolder_made_or_removed_names_its_folder() {
        let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let mut w = watch(&[a.path(), b.path()]);
        std::fs::create_dir(b.path().join("x")).unwrap();
        assert_eq!(changed_soon(&mut w), vec![b.path().to_path_buf()]);
        std::fs::rename(b.path().join("x"), a.path().join("x")).unwrap();
        let mut both = vec![a.path().to_path_buf(), b.path().to_path_buf()];
        both.sort();
        let mut got = changed_soon(&mut w);
        if got.len() < 2 {
            got.extend(changed_soon(&mut w));
        }
        got.sort();
        assert_eq!(got, both, "the move names the folder it left and the one it came to");
    }

    #[test]
    fn a_burst_of_new_subfolders_is_one_change() {
        let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (tx, woken) = std::sync::mpsc::channel();
        // Holds the thread in its first wake while the burst comes.
        let gate = Arc::new(Mutex::new(()));
        let held = lock(&gate);
        let wake = {
            let gate = gate.clone();
            move || {
                let _ = tx.send(());
                drop(lock(&gate));
            }
        };
        let mut w = SubfolderWatch::new(|_| false, wake).expect("inotify");
        w.set(&[a.path().to_path_buf(), b.path().to_path_buf()]).run();
        std::fs::create_dir(a.path().join("first")).unwrap();
        woken.recv_timeout(Duration::from_secs(60)).expect("a wake");
        for i in 0..2000 {
            std::fs::create_dir(a.path().join(format!("a new subfolder {i}"))).unwrap();
        }
        std::fs::create_dir(b.path().join("last")).unwrap();
        drop(held);
        let mut wakes = 0;
        while !w.take_changed().iter().any(|p| p == b.path()) {
            woken.recv_timeout(Duration::from_secs(60)).expect("a wake");
            wakes += 1;
        }
        assert!(wakes <= 2, "{wakes} wakes");
    }

    #[test]
    fn a_file_made_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let mut w = watch(&[dir.path()]);
        std::fs::write(dir.path().join("f"), "1").unwrap();
        assert!(quiet(&mut w), "a file is no subfolder");
    }

    #[test]
    fn a_file_the_test_takes_made_renamed_or_removed_names_its_folder() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let mut w = watch(&[d]);
        std::fs::write(d.join("a.zip"), "zip").unwrap();
        assert_eq!(changed_soon(&mut w), vec![d.to_path_buf()], "made");
        std::fs::rename(d.join("a.zip"), d.join("a.txt")).unwrap();
        assert_eq!(changed_soon(&mut w), vec![d.to_path_buf()], "renamed away");
        std::fs::rename(d.join("a.txt"), d.join("b.zip")).unwrap();
        assert_eq!(changed_soon(&mut w), vec![d.to_path_buf()], "renamed to");
        std::fs::remove_file(d.join("b.zip")).unwrap();
        assert_eq!(changed_soon(&mut w), vec![d.to_path_buf()], "removed");
    }

    #[test]
    fn a_folder_left_out_of_the_set_is_no_longer_watched() {
        let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let mut w = watch(&[a.path(), b.path()]);
        w.set(&[b.path().to_path_buf()]).run();
        assert!(!w.watching(a.path()));
        std::fs::create_dir(a.path().join("x")).unwrap();
        assert!(quiet(&mut w), "a is left out");
        std::fs::create_dir(b.path().join("x")).unwrap();
        assert_eq!(changed_soon(&mut w), vec![b.path().to_path_buf()]);
    }

    #[test]
    fn a_watched_folder_deleted_names_itself_and_is_added_again_by_a_later_set() {
        let top = tempfile::tempdir().unwrap();
        let sub = top.path().join("sub");
        std::fs::create_dir(&sub).unwrap();
        let mut w = watch(&[sub.as_path()]);
        std::fs::remove_dir(&sub).unwrap();
        assert_eq!(changed_soon(&mut w), vec![sub.clone()]);
        std::fs::create_dir(&sub).unwrap();
        w.set(std::slice::from_ref(&sub)).run();
        assert!(w.watching(&sub), "the same set adds the new folder");
        std::fs::create_dir(sub.join("x")).unwrap();
        assert_eq!(changed_soon(&mut w), vec![sub]);
    }

    #[test]
    fn an_unmounted_folder_names_itself_and_the_folder_above() {
        if !reprisebus::testsession::alone_with_mounts() {
            return;
        }
        let top = tempfile::tempdir().unwrap();
        let share = top.folder("share");
        crate::testfs::mount_tmpfs(&share);
        share.folder("sub");
        let mut w = watch(&[share.as_path()]);
        crate::testfs::unmount(&share);
        assert_eq!(changed_soon(&mut w), [top.path().to_path_buf(), share]);
    }

    #[test]
    fn an_add_a_later_set_left_out_watches_nothing() {
        // As when the folder sits on a mount that stopped answering.
        let dir = tempfile::tempdir().unwrap();
        let mut w = SubfolderWatch::new(|_| false, || {}).expect("inotify");
        let late = w.set(&[dir.path().to_path_buf()]);
        w.set(&[]).run();
        late.run();
        assert!(!w.watching(dir.path()));
    }
}
