//! The folder watch: inotify on the folder a view shows, so a file written by something else
//! appears without an F5.
//!
//! The thread owns the `Inotify`; the view keeps the [`Watches`] handle, so the watch moves with
//! the view while the thread sits in its read. The thread ends, freeing its inotify instance, once
//! the [`Watch`] drops. Adding a folder walks its path, which blocks on a dead mount, so
//! [`Watch::watch`] hands the add to the host as an [`Adder`] to run off its loop, and
//! [`Watch::watch_all_later`] as an [`AllAdder`].

use inotify::{EventMask, Inotify, WatchDescriptor, WatchMask, Watches};
use reprisebus::mutex::lock;
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long the thread waits after the first event, so a burst of writes costs one refresh.
const COALESCE: Duration = Duration::from_millis(100);

/// The shortest time between two wakes: a folder that never settles re-lists at this pace.
const MIN_GAP: Duration = Duration::from_secs(1);

/// The most names [`Renames`] follows at once; past it, it leads nowhere until taken.
const RENAMES_MAX: usize = 16_384;

/// How long to wait before waking for an event, given the time since the last wake (`None` before
/// the first).
pub fn settle(since_wake: Option<Duration>) -> Duration {
    settle_with(since_wake, COALESCE, MIN_GAP)
}

/// [`settle`] with a wait of its own after the first event and a shortest time of its own between
/// two wakes.
pub fn settle_with(since_wake: Option<Duration>, first: Duration, gap: Duration) -> Duration {
    since_wake.map_or(first, |t| first.max(gap.saturating_sub(t)))
}

/// What counts as a change to the folder: something arriving, leaving, being renamed either way,
/// changing stamp or attributes, or finishing a write. Not MODIFY: a long download fires it per
/// write.
fn mask() -> WatchMask {
    WatchMask::CREATE
        | WatchMask::DELETE
        | WatchMask::MOVED_FROM
        | WatchMask::MOVED_TO
        | WatchMask::ATTRIB
        | WatchMask::CLOSE_WRITE
}

/// What the thread, the view and its adders share: the watches in place, those that count only
/// events naming one entry (with that entry), and the folder [`Watch::watch`] shows.
#[derive(Default)]
struct Shared {
    /// Bumped by every [`Watch::clear`]: an [`Adder`] of an earlier one adds nothing more.
    generation: u64,
    wds: Vec<WatchDescriptor>,
    /// Watches an adder made after its generation ended. Removed at the next clear and not
    /// before, since the kernel hands out one descriptor per folder and the current generation
    /// may have added the same folder.
    stale: Vec<WatchDescriptor>,
    only: Vec<(WatchDescriptor, OsString)>,
    shown: Option<Shown>,
    #[cfg(test)]
    fence: Fence,
}

/// A watch tests use to learn the thread has dealt with every event before it ([`Watch::sync`]).
#[cfg(test)]
#[derive(Default)]
struct Fence {
    wd: Option<WatchDescriptor>,
    read: bool,
    passed: bool,
}

/// The shown folder's watch and one on every folder above it, which name the folder on the path
/// when it is renamed or moved and report their own move.
struct Shown {
    dir: PathBuf,
    /// `levels[k]` watches `dir.ancestors().nth(k)`; `None` where the folder could not be watched.
    levels: Vec<Option<WatchDescriptor>>,
    /// The cookie and level of a MOVED_FROM naming the folder on the path, to pair with its
    /// MOVED_TO.
    leaving: Option<(u32, usize)>,
    /// Set once the folder or one above it left: the folder's new path when the move landed in a
    /// watched level, else its old path. Kept after [`Watch::take_gone`]: a rename's MOVE_SELF
    /// can be read after its MOVED_TO was taken, and must not report the old path then.
    gone: Option<PathBuf>,
    renames: Renames,
    /// [`Watch::take_gone`] has handed `gone` out.
    told: bool,
    /// The [`Adder`] has run to its end.
    added: bool,
}

impl Shown {
    /// Take in an event on `levels[k]`; true when it counts as a change.
    fn note(&mut self, k: usize, e: &inotify::Event<&std::ffi::OsStr>) -> bool {
        if e.mask
            .intersects(EventMask::MOVE_SELF | EventMask::DELETE_SELF)
        {
            self.gone.get_or_insert_with(|| self.dir.clone());
            return true;
        }
        if k == 0 {
            self.renames.note(e);
            return true;
        }
        let path: Vec<&Path> = self.dir.ancestors().collect();
        if e.mask.contains(EventMask::MOVED_FROM) && e.name == path[k - 1].file_name() {
            self.leaving = Some((e.cookie, k));
        } else if e.mask.contains(EventMask::MOVED_TO)
            && let Some((cookie, from)) = self.leaving
            && cookie == e.cookie
            && k >= from
            && let Some(name) = e.name
        {
            let mut to = path[k].join(name);
            if let Ok(rest) = self.dir.strip_prefix(path[from - 1])
                && !rest.as_os_str().is_empty()
            {
                to.push(rest);
            }
            self.gone.get_or_insert(to);
        }
        false
    }
}

/// Where the entries of the shown folder went, by the name each had when this began. A name whose
/// entry was deleted, moved out or replaced leads nowhere, so a name never leads to another file.
#[derive(Default)]
struct Renames {
    now: HashMap<OsString, Option<OsString>>,
    /// The first names that lead to each name of `now`.
    leading: HashMap<OsString, Vec<OsString>>,
    /// The cookie of the last MOVED_FROM, to pair with its MOVED_TO, and the first names of the
    /// entry that left.
    leaving: Option<(u32, Vec<OsString>)>,
    /// Events were missed, or came for more than [`RENAMES_MAX`] names.
    lost_track: bool,
}

impl Renames {
    fn note(&mut self, e: &inotify::Event<&OsStr>) {
        let Some(name) = e.name.filter(|_| !self.lost_track) else {
            return;
        };
        if e.mask.contains(EventMask::MOVED_FROM) {
            let first = self.end(name);
            self.leaving = Some((e.cookie, first));
        } else if e.mask.contains(EventMask::MOVED_TO) {
            self.end(name);
            if let Some((_, first)) = self.leaving.take_if(|(cookie, _)| *cookie == e.cookie) {
                for n in &first {
                    self.now.insert(n.clone(), Some(name.to_os_string()));
                }
                self.leading.insert(name.to_os_string(), first);
            }
        } else if e.mask.intersects(EventMask::CREATE | EventMask::DELETE) {
            self.end(name);
        }
        if self.now.len() > RENAMES_MAX {
            self.lose_track();
        }
    }

    /// The entry at `name`, if any, is there no more: its first names, which lead nowhere now.
    fn end(&mut self, name: &OsStr) -> Vec<OsString> {
        let mut first = self.leading.remove(name).unwrap_or_default();
        for n in &first {
            self.now.insert(n.clone(), None);
        }
        if !self.now.contains_key(name) {
            self.now.insert(name.to_os_string(), None);
            first.push(name.to_os_string());
        }
        first
    }

    fn lose_track(&mut self) {
        *self = Renames {
            lost_track: true,
            ..Renames::default()
        };
    }

    /// `now`, which starts over; `None` once track was lost. An entry whose rename is half read
    /// waits for the rest.
    fn take(&mut self) -> Option<HashMap<OsString, Option<OsString>>> {
        let old = std::mem::take(self);
        if old.lost_track {
            return None;
        }
        let mut now = old.now;
        for n in old.leaving.iter().flat_map(|(_, first)| first) {
            now.remove(n);
            self.now.insert(n.clone(), None);
        }
        self.leaving = old.leaving;
        Some(now)
    }
}

impl Shared {
    /// Take in one event; true when it counts as a change.
    fn note(&mut self, e: &inotify::Event<&std::ffi::OsStr>) -> bool {
        // IGNORED is the kernel's answer to our own `remove` in [`Watch::clear`] (it comes
        // whatever the mask says). Taking it for a change would refresh, which re-watches,
        // which reports IGNORED again: a busy loop.
        if e.mask.contains(EventMask::IGNORED) {
            return false;
        }
        if e.mask.contains(EventMask::Q_OVERFLOW) {
            if let Some(s) = self.shown.as_mut() {
                s.renames.lose_track();
            }
            return true;
        }
        #[cfg(test)]
        if self.fence.wd.as_ref() == Some(&e.wd) {
            self.fence.read = true;
            return false;
        }
        if let Some(s) = self.shown.as_mut()
            && let Some(k) = s.levels.iter().position(|w| w.as_ref() == Some(&e.wd))
        {
            return s.note(k, e);
        }
        // A watched folder moved or deleted names no entry; its watcher re-arms on the path.
        if e.mask
            .intersects(EventMask::MOVE_SELF | EventMask::DELETE_SELF)
        {
            return self.wds.contains(&e.wd);
        }
        let mut named = self.only.iter().filter(|(wd, _)| *wd == e.wd).peekable();
        match named.peek() {
            Some(_) => named.any(|(_, name)| e.name == Some(name.as_os_str())),
            None => self.wds.contains(&e.wd),
        }
    }
}

pub struct Watch {
    watches: Watches,
    shared: Arc<Mutex<Shared>>,
    changed: Arc<AtomicBool>,
    wake: Wake,
}

/// What the watch thread calls once a change has settled: the host wakes its loop.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

impl Watch {
    /// The inotify instance and the thread that reads it; `wake` runs on that thread.
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> io::Result<Watch> {
        let wake: Wake = Arc::new(wake);
        let mut inotify = Inotify::init()?;
        let watches = inotify.watches();
        let changed = Arc::new(AtomicBool::new(false));
        let flag = Arc::downgrade(&changed);
        let shared: Arc<Mutex<Shared>> = Arc::default();
        let seen = shared.clone();
        let waker = wake.clone();
        std::thread::Builder::new()
            .name("watch".to_string())
            .spawn(move || {
                let mut buf = [0u8; 4096];
                let mut last_wake: Option<Instant> = None;
                let note = |events: inotify::Events| {
                    let mut seen = lock(&seen);
                    events.fold(false, |any, e| seen.note(&e) | any)
                };
                loop {
                    #[cfg(test)]
                    {
                        let mut seen = lock(&seen);
                        let fence = &mut seen.fence;
                        fence.passed |= std::mem::take(&mut fence.read);
                    }
                    match inotify.read_events_blocking(&mut buf) {
                        Ok(events) => {
                            if flag.strong_count() == 0 {
                                return;
                            }
                            if !note(events) {
                                continue;
                            }
                        }
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                        Err(e) => {
                            log::warn!("folder watch stopped: {e}");
                            return;
                        }
                    }
                    std::thread::sleep(settle(last_wake.map(|t| t.elapsed())));
                    // The rest of the burst is one change; the fd is non-blocking. A view that lists
                    // the folder again drops what is still queued.
                    let until = Instant::now() + COALESCE;
                    while let Ok(events) = inotify.read_events(&mut buf) {
                        note(events);
                        if Instant::now() >= until {
                            break;
                        }
                    }
                    let Some(flag) = flag.upgrade() else {
                        return;
                    };
                    flag.store(true, Ordering::SeqCst);
                    waker();
                    last_wake = Some(Instant::now());
                }
            })?;
        Ok(Watch {
            watches,
            shared,
            changed,
            wake,
        })
    }

    fn shared(&self) -> std::sync::MutexGuard<'_, Shared> {
        lock(&self.shared)
    }

    /// Watch `dir` instead of whatever was being watched, once the returned [`Adder`] runs, and
    /// notice it or a folder above it leaving ([`Watch::take_gone`]); a `dir` already gone (the
    /// view deleted it itself) is gone at once, on a wake of its own. Each level up costs one
    /// inotify watch.
    pub fn watch(&mut self, dir: &Path) -> Adder {
        self.clear();
        let mut shared = self.shared();
        shared.shown = Some(Shown {
            dir: dir.to_path_buf(),
            levels: Vec::new(),
            leaving: None,
            gone: None,
            renames: Renames::default(),
            told: false,
            added: false,
        });
        Adder {
            watches: self.watches.clone(),
            shared: self.shared.clone(),
            generation: shared.generation,
            dir: dir.to_path_buf(),
            wake: self.wake.clone(),
            #[cfg(test)]
            after_first_add: None,
        }
    }

    /// Watch every one of `dirs` (the Recycle Bin's folders, one per drive, and the folders above
    /// the home trash) instead of what was being watched. A folder paired with a name counts
    /// only events naming that entry, and its own move or deletion. A folder that cannot be
    /// watched is logged and left unwatched; F5 still refreshes it.
    pub fn watch_all(&mut self, dirs: &[(PathBuf, Option<OsString>)]) {
        self.watch_all_later().run(dirs);
    }

    /// [`Watch::watch_all`] for folders the returned [`AllAdder`] is given off the host's loop.
    pub fn watch_all_later(&mut self) -> AllAdder {
        self.clear();
        AllAdder {
            watches: self.watches.clone(),
            shared: self.shared.clone(),
            generation: self.shared().generation,
            changed: Arc::downgrade(&self.changed),
            wake: self.wake.clone(),
        }
    }

    /// Stop watching anything.
    pub fn clear(&mut self) {
        let mut shared = self.shared();
        let generation = shared.generation + 1;
        let old = std::mem::replace(
            &mut *shared,
            Shared {
                generation,
                ..Shared::default()
            },
        );
        drop(shared);
        for wd in old.wds.into_iter().chain(old.stale) {
            let _ = self.watches.remove(wd);
        }
    }

    /// Whether the folder changed since the last call.
    pub fn take_changed(&mut self) -> bool {
        self.changed.swap(false, Ordering::SeqCst)
    }

    /// Once the folder [`Watch::watch`] shows, or one above it, was deleted or moved away: the
    /// folder's new path when the move stayed within the watched levels, else its old one. Given
    /// once per [`Watch::watch`].
    pub fn take_gone(&mut self) -> Option<PathBuf> {
        let mut shared = self.shared();
        let shown = shared.shown.as_mut()?;
        let gone = shown.gone.clone().filter(|_| !shown.told);
        shown.told |= gone.is_some();
        gone
    }

    /// Where the entries of the folder [`Watch::watch`] shows went since the last call: each path
    /// whose entry was renamed within it with the new one, or with `None` when that entry is gone,
    /// whatever holds the name now. `None` when events were missed.
    pub fn take_renames(&mut self) -> Option<HashMap<PathBuf, Option<PathBuf>>> {
        let mut shared = self.shared();
        let Some(shown) = shared.shown.as_mut() else {
            return Some(HashMap::new());
        };
        let now = shown.renames.take()?;
        let at = |name: OsString| shown.dir.join(name);
        Some((now.into_iter().map(|(from, to)| (at(from), to.map(at)))).collect())
    }

    /// Whether the [`Adder`] of the last [`Watch::watch`] has run to its end, for tests in other
    /// crates to change the folder only once it is watched.
    #[doc(hidden)]
    pub fn added(&self) -> bool {
        self.shared().shown.as_ref().is_some_and(|s| s.added)
    }

    #[cfg(test)]
    fn flag(&self) -> Arc<AtomicBool> {
        self.changed.clone()
    }

    /// Returns once the thread has finished with every event queued before the call, its settle
    /// and flag included: events on one fd arrive in order, so it waits for a fence event's round.
    #[cfg(test)]
    fn sync(&mut self) {
        fence(&self.watches, &self.shared);
    }
}

/// [`Watch::sync`] on the thread's watches and state.
#[cfg(test)]
fn fence(watches: &Watches, shared: &Mutex<Shared>) {
    let mut watches = watches.clone();
    let dir = tempfile::tempdir().expect("tempdir");
    let wd = (watches.add(dir.path(), WatchMask::CREATE)).expect("fence watch");
    lock(shared).fence = Fence {
        wd: Some(wd.clone()),
        ..Fence::default()
    };
    std::fs::write(dir.path().join("fence"), "").expect("fence");
    let until = Instant::now() + Duration::from_secs(30);
    while !lock(shared).fence.passed {
        assert!(
            Instant::now() < until,
            "the watch thread never passed the fence"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    lock(shared).fence = Fence::default();
    let _ = watches.remove(wd);
}

/// The inotify adds one [`Watch::watch`] asked for, to run on a thread that may block for as long
/// as the folder's file system does. A later watch or clear makes it add nothing more.
#[must_use = "the folder is watched once the adder runs"]
pub struct Adder {
    watches: Watches,
    shared: Arc<Mutex<Shared>>,
    generation: u64,
    dir: PathBuf,
    wake: Wake,
    /// Runs between the folder's own add and its taking its place among the watches.
    #[cfg(test)]
    after_first_add: Option<Box<dyn FnOnce() + Send>>,
}

impl Adder {
    /// Watches the folder, then every folder above it. A folder gone before its descriptor was kept
    /// (the thread could not claim its events) is gone.
    pub fn run(mut self) {
        let gone = self.add_levels() && !self.dir.is_dir();
        let mut shared = lock(&self.shared);
        if !self.current(&shared) {
            return;
        }
        let Some(shown) = shared.shown.as_mut() else {
            return;
        };
        shown.added = true;
        if gone && shown.gone.is_none() {
            shown.gone = Some(self.dir.clone());
            drop(shared);
            (self.wake)();
        }
    }

    /// Whether the folder itself was watched.
    fn add_levels(&mut self) -> bool {
        let dir = self.dir.clone();
        for (k, up) in dir.ancestors().enumerate() {
            let mask = if k == 0 {
                mask() | WatchMask::MOVE_SELF | WatchMask::DELETE_SELF
            } else {
                WatchMask::MOVED_FROM
                    | WatchMask::MOVED_TO
                    | WatchMask::MOVE_SELF
                    | WatchMask::DELETE_SELF
            };
            if !self.current(&lock(&self.shared)) {
                return false;
            }
            // MASK_ADD: a stale adder's late add of a folder this generation watches widens its
            // mask instead of replacing it.
            let added = self.watches.add(up, mask | WatchMask::MASK_ADD);
            #[cfg(test)]
            if let Some(between) = self.after_first_add.take() {
                between();
            }
            let mut shared = lock(&self.shared);
            if !self.current(&shared) {
                if let Ok(wd) = added {
                    shared.stale.push(wd);
                }
                return false;
            }
            let Some(shown) = shared.shown.as_mut() else {
                return false;
            };
            match added {
                Ok(wd) => {
                    shown.levels.push(Some(wd.clone()));
                    shared.wds.push(wd);
                }
                Err(e) if k == 0 => {
                    log::info!("cannot watch {}: {e}", up.display());
                    if e.kind() == io::ErrorKind::NotFound {
                        shown.gone = Some(dir.clone());
                        drop(shared);
                        (self.wake)();
                    }
                    return false;
                }
                Err(e) => {
                    log::debug!("cannot watch {}: {e}", up.display());
                    shown.levels.push(None);
                }
            }
        }
        true
    }

    fn current(&self, shared: &Shared) -> bool {
        shared.generation == self.generation
    }
}

/// [`Watch::watch_all_later`]'s adds, for the host to run off its loop.
pub struct AllAdder {
    watches: Watches,
    shared: Arc<Mutex<Shared>>,
    generation: u64,
    changed: std::sync::Weak<AtomicBool>,
    wake: Wake,
}

impl AllAdder {
    /// Watches each of `dirs`, as [`Watch::watch_all`] does, while no later watch or clear began.
    pub fn run(mut self, dirs: &[(PathBuf, Option<OsString>)]) {
        self.add(dirs);
    }

    /// [`AllAdder::run`], then one change and a wake once the adds are in, so a write made while
    /// they were out is read too.
    pub fn run_then_wake(mut self, dirs: &[(PathBuf, Option<OsString>)]) {
        self.add(dirs);
        if lock(&self.shared).generation != self.generation {
            return;
        }
        if let Some(flag) = self.changed.upgrade() {
            flag.store(true, Ordering::SeqCst);
            (self.wake)();
        }
    }

    fn add(&mut self, dirs: &[(PathBuf, Option<OsString>)]) {
        for (dir, name) in dirs {
            if lock(&self.shared).generation != self.generation {
                return;
            }
            let added = self.watches.add(
                dir,
                mask() | WatchMask::MOVE_SELF | WatchMask::DELETE_SELF | WatchMask::MASK_ADD,
            );
            let mut shared = lock(&self.shared);
            match added {
                Ok(wd) if shared.generation != self.generation => {
                    shared.stale.push(wd);
                    return;
                }
                Ok(wd) => {
                    shared.wds.push(wd.clone());
                    if let Some(name) = name {
                        shared.only.push((wd, name.clone()));
                    }
                }
                Err(e) => log::info!("cannot watch {}: {e}", dir.display()),
            }
        }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        // The thread holds a Weak of the flag. Taking a watch off queues IN_IGNORED, which wakes it
        // to find the flag gone.
        self.changed = Arc::default();
        if let Ok(wd) = self.watches.add("/", WatchMask::DELETE_SELF) {
            let _ = self.watches.remove(wd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The thread's half of the coalescing: however many events it sees, it sets one flag, and the
    /// view takes it exactly once.
    #[test]
    fn the_changed_flag_is_set_once_and_taken_once() {
        let mut watch = Watch::new(|| {}).expect("inotify");
        assert!(!watch.take_changed());
        let flag = watch.flag();
        flag.store(true, Ordering::SeqCst);
        flag.store(true, Ordering::SeqCst);
        assert!(watch.take_changed());
        assert!(!watch.take_changed());
    }

    #[test]
    fn a_change_soon_after_a_wake_waits_out_the_gap() {
        assert_eq!(settle(None), COALESCE);
        assert_eq!(settle(Some(MIN_GAP * 2)), COALESCE);
        assert_eq!(settle(Some(COALESCE)), MIN_GAP - COALESCE);
        assert_eq!(settle(Some(MIN_GAP - COALESCE / 2)), COALESCE);
    }

    /// Re-watching (what every listing does) removes the old descriptor, and the kernel reports
    /// that removal as an event on the fd.
    #[test]
    fn rewatching_a_folder_is_not_a_change() {
        let mut watch = Watch::new(|| {}).expect("inotify");
        let dir = tempfile::tempdir().expect("tempdir");
        watch.watch(dir.path()).run();
        watch.watch(dir.path()).run();
        watch.clear();
        watch.watch(dir.path()).run();
        watch.sync();
        assert!(
            !watch.take_changed(),
            "our own rm_watch was taken for a change"
        );

        std::fs::write(dir.path().join("new.txt"), "x").expect("write");
        watch.sync();
        assert!(watch.take_changed());
    }

    /// A file being written to is not a change until it closes: a download's every write would
    /// otherwise re-list the folder.
    #[test]
    fn writes_to_an_open_file_wait_for_its_close() {
        use std::io::Write;
        let mut watch = Watch::new(|| {}).expect("inotify");
        let dir = tempfile::tempdir().expect("tempdir");
        watch.watch(dir.path()).run();
        let mut f = std::fs::File::create(dir.path().join("big.bin")).expect("create");
        watch.sync();
        assert!(watch.take_changed(), "the file arriving is a change");
        for _ in 0..3 {
            f.write_all(&[0; 4096]).expect("write");
        }
        watch.sync();
        assert!(!watch.take_changed(), "its writes are not");
        drop(f);
        assert!(changes_soon(&mut watch), "its close is");
    }

    /// Whether the folder changes within a deadline past `scope::hold`'s limit: on a kernel without
    /// `close_range` a child forked meanwhile shares an open file till its exec.
    fn changes_soon(watch: &mut Watch) -> bool {
        let until = Instant::now() + Duration::from_secs(10);
        loop {
            watch.sync();
            if watch.take_changed() {
                return true;
            }
            if Instant::now() >= until {
                return false;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// A folder watched for one entry wakes for that entry only.
    #[test]
    fn a_named_watch_counts_only_its_entry() {
        let mut watch = Watch::new(|| {}).expect("inotify");
        let dir = tempfile::tempdir().expect("tempdir");
        watch.watch_all(&[(dir.path().to_path_buf(), Some("Trash".into()))]);
        std::fs::write(dir.path().join("recently-used.xbel"), "x").expect("write");
        watch.sync();
        assert!(!watch.take_changed(), "another entry is not a change");

        std::fs::create_dir(dir.path().join("Trash")).expect("mkdir");
        watch.sync();
        assert!(watch.take_changed(), "the named entry is");
    }

    #[test]
    fn a_folder_watched_for_one_entry_counts_its_own_move_and_deletion() {
        let mut watch = Watch::new(|| {}).expect("inotify");
        let top = tempfile::tempdir().expect("tempdir");
        let dir = top.path().join("gtk-3.0");
        std::fs::create_dir(&dir).expect("mkdir");
        watch.watch_all(&[(dir.clone(), Some("bookmarks".into()))]);
        std::fs::rename(&dir, top.path().join("old")).expect("mv");
        watch.sync();
        assert!(watch.take_changed(), "moved");

        std::fs::create_dir(&dir).expect("mkdir");
        watch.watch_all(&[(dir.clone(), Some("bookmarks".into()))]);
        std::fs::remove_dir(&dir).expect("rmdir");
        watch.sync();
        assert!(watch.take_changed(), "deleted");
    }

    #[test]
    fn a_folder_watched_for_two_entries_counts_both() {
        let mut watch = Watch::new(|| {}).expect("inotify");
        let dir = tempfile::tempdir().expect("tempdir");
        let d = dir.path().to_path_buf();
        watch.watch_all(&[(d.clone(), Some("a".into())), (d, Some("b".into()))]);
        for (name, counts) in [("c", false), ("a", true), ("b", true)] {
            std::fs::write(dir.path().join(name), "x").expect("write");
            watch.sync();
            assert_eq!(watch.take_changed(), counts, "{name}");
        }
    }

    /// Whether an inotify instance open in this process watches `dir`, read from its fdinfo.
    fn watched(dir: &Path) -> bool {
        use std::os::unix::fs::MetadataExt;
        let meta = std::fs::metadata(dir).expect("stat");
        // fdinfo prints the kernel's dev_t: major in the bits above 20.
        let sdev = (u64::from(libc::major(meta.dev())) << 20) | u64::from(libc::minor(meta.dev()));
        let entry = format!(" ino:{:x} sdev:{sdev:x} ", meta.ino());
        std::fs::read_dir("/proc/self/fdinfo")
            .expect("fdinfo")
            .flatten()
            .any(|fd| std::fs::read_to_string(fd.path()).is_ok_and(|s| s.contains(&entry)))
    }

    /// Each view's watch is an inotify instance, and a user gets max_user_instances of them. The
    /// thread closes the instance after the drop, so the test waits for it.
    #[test]
    fn a_dropped_watch_frees_its_inotify_instance() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut watch = Watch::new(|| {}).expect("inotify");
        watch.watch(dir.path()).run();
        assert!(watched(dir.path()), "the watch holds an instance");
        drop(watch);
        let until = Instant::now() + Duration::from_secs(30);
        while watched(dir.path()) {
            assert!(
                Instant::now() < until,
                "the dropped watch's instance is still open"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// The view moved on before the add ran, as when the folder sits on a mount that stopped
    /// answering: the add watches nothing, and the folder shown now stays watched.
    #[test]
    fn an_add_the_view_moved_on_from_watches_nothing() {
        let mut watch = Watch::new(|| {}).expect("inotify");
        let (left, shown) = (
            tempfile::tempdir().expect("tempdir"),
            tempfile::tempdir().expect("tempdir"),
        );
        let late = watch.watch(left.path());
        watch.watch(shown.path()).run();
        late.run();
        assert!(!watched(left.path()), "the folder left is not watched");
        std::fs::write(left.path().join("a.txt"), "x").expect("write");
        watch.sync();
        assert!(!watch.take_changed(), "the folder left is not a change");
        std::fs::write(shown.path().join("b.txt"), "x").expect("write");
        watch.sync();
        assert!(watch.take_changed(), "the folder shown is");

        let late = watch.watch(left.path());
        watch.clear();
        late.run();
        assert!(!watched(left.path()), "nor after a clear");
    }

    #[test]
    fn a_bin_add_the_view_moved_on_from_watches_nothing() {
        let mut watch = Watch::new(|| {}).expect("inotify");
        let (bin, shown) = (
            tempfile::tempdir().expect("tempdir"),
            tempfile::tempdir().expect("tempdir"),
        );
        let late = watch.watch_all_later();
        watch.watch(shown.path()).run();
        late.run(&[(bin.path().to_path_buf(), None)]);
        assert!(!watched(bin.path()), "the bin left is not watched");
        std::fs::write(bin.path().join("a.txt"), "x").expect("write");
        watch.sync();
        assert!(!watch.take_changed(), "the bin left is not a change");

        watch
            .watch_all_later()
            .run(&[(bin.path().to_path_buf(), None)]);
        std::fs::write(bin.path().join("b.txt"), "x").expect("write");
        watch.sync();
        assert!(watch.take_changed(), "the bin shown is");
    }

    #[test]
    fn a_folder_that_is_not_there_is_logged_not_fatal() {
        let mut watch = Watch::new(|| {}).expect("inotify");
        watch.watch(Path::new("/definitely/not/a/folder")).run();
        assert!(watch.shared().wds.is_empty());
        let dir = tempfile::tempdir().expect("tempdir");
        watch.watch(dir.path()).run();
        assert_eq!(
            watch.shared().wds.len(),
            dir.path().ancestors().count(),
            "the folder and every folder above it"
        );
        watch.clear();
        assert!(watch.shared().wds.is_empty());
    }

    #[test]
    fn a_folder_renamed_in_place_is_gone_to_its_new_name() {
        let mut watch = Watch::new(|| {}).expect("inotify");
        let top = tempfile::tempdir().expect("tempdir");
        let (old, new) = (top.path().join("old"), top.path().join("new"));
        std::fs::create_dir(&old).expect("mkdir");
        watch.watch(&old).run();
        std::fs::write(top.path().join("other.txt"), "x").expect("write");
        std::fs::rename(top.path().join("other.txt"), top.path().join("moved.txt")).expect("mv");
        watch.sync();
        assert_eq!(
            watch.take_gone(),
            None,
            "another entry moving in the parent"
        );
        assert!(
            !watch.take_changed(),
            "the parent's events are not a change"
        );

        std::fs::rename(&old, &new).expect("rename");
        watch.sync();
        assert_eq!(watch.take_gone(), Some(new));
        assert_eq!(watch.take_gone(), None, "taken once");
    }

    /// The thread can read a rename's MOVED_FROM and MOVED_TO in one read and its MOVE_SELF in the
    /// next, with the view taking the new path in between.
    #[test]
    fn a_rename_read_in_two_parts_is_gone_to_its_new_name_once() {
        let mut watch = Watch::new(|| {}).expect("inotify");
        let top = tempfile::tempdir().expect("tempdir");
        let old = top.path().join("old");
        std::fs::create_dir(&old).expect("mkdir");
        watch.watch(&old).run();
        let levels = (watch.shared().shown.as_ref().expect("shown").levels).clone();
        let note = |watch: &Watch, k: usize, mask: EventMask, name: Option<&'static str>| {
            watch.shared().note(&inotify::Event {
                wd: levels[k].clone().expect("watched"),
                mask,
                cookie: 7,
                name: name.map(std::ffi::OsStr::new),
            });
        };
        note(
            &watch,
            1,
            EventMask::MOVED_FROM | EventMask::ISDIR,
            Some("old"),
        );
        note(
            &watch,
            1,
            EventMask::MOVED_TO | EventMask::ISDIR,
            Some("new"),
        );
        assert_eq!(watch.take_gone(), Some(top.path().join("new")));
        note(&watch, 0, EventMask::MOVE_SELF, None);
        assert_eq!(watch.take_gone(), None, "the rename's own MOVE_SELF");
    }

    /// Files `names` in `top/shown`, watched.
    fn shown_with(names: &[&str]) -> (tempfile::TempDir, PathBuf, Watch) {
        let top = tempfile::tempdir().expect("tempdir");
        let shown = top.path().join("shown");
        std::fs::create_dir(&shown).expect("mkdir");
        for name in names {
            std::fs::write(shown.join(name), name).expect("write");
        }
        let mut watch = Watch::new(|| {}).expect("inotify");
        watch.watch(&shown).run();
        (top, shown, watch)
    }

    fn mv(dir: &Path, from: &str, to: &str) {
        std::fs::rename(dir.join(from), dir.join(to)).expect("mv");
    }

    #[test]
    fn an_entry_renamed_in_the_shown_folder_leads_to_its_last_name() {
        let (_top, dir, mut watch) = shown_with(&["film.part", "a", "c"]);
        mv(&dir, "film.part", "film");
        mv(&dir, "a", "b");
        mv(&dir, "c", "d");
        mv(&dir, "b", "c");
        watch.sync();
        let now = watch.take_renames().expect("every event");
        let to = |name: &str| now[&dir.join(name)].clone();
        assert_eq!(to("film.part"), Some(dir.join("film")));
        assert_eq!(to("a"), Some(dir.join("c")));
        assert_eq!(to("c"), Some(dir.join("d")));
        assert_eq!(watch.take_renames(), Some(HashMap::new()), "taken once");
    }

    #[test]
    fn a_name_another_file_took_leads_nowhere() {
        let names = ["deleted", "out", "over", "new", "gone late"];
        let (top, dir, mut watch) = shown_with(&names);
        std::fs::remove_file(dir.join("deleted")).expect("rm");
        std::fs::rename(dir.join("out"), top.path().join("out")).expect("mv");
        for name in ["deleted", "out"] {
            std::fs::write(dir.join(name), "another").expect("write");
            mv(&dir, name, &format!("{name} 2"));
        }
        mv(&dir, "new", "over");
        mv(&dir, "over", "over 2");
        mv(&dir, "gone late", "late 2");
        std::fs::remove_file(dir.join("late 2")).expect("rm");
        std::fs::write(dir.join("late 2"), "another").expect("write");
        watch.sync();
        let now = watch.take_renames().expect("every event");
        for name in ["deleted", "out", "over", "gone late"] {
            assert_eq!(now[&dir.join(name)], None, "{name}");
        }
        assert_eq!(now[&dir.join("new")], Some(dir.join("over 2")));
    }

    /// More events than one read of the queue holds.
    #[test]
    fn a_bulk_rename_is_read_whole() {
        let names: Vec<String> = (0..300).map(|i| format!("picture {i}.part")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let (_top, dir, mut watch) = shown_with(&names);
        for name in &names {
            mv(&dir, name, name.trim_end_matches(".part"));
        }
        let until = Instant::now() + Duration::from_secs(30);
        while !watch.take_changed() {
            assert!(Instant::now() < until, "the watch wakes");
            std::thread::sleep(Duration::from_millis(1));
        }
        let now = watch.take_renames().expect("every event");
        for name in names {
            let to = dir.join(name.trim_end_matches(".part"));
            assert_eq!(now[&dir.join(name)], Some(to));
        }
    }

    #[test]
    fn a_folder_with_too_many_changes_to_follow_leads_nowhere_until_taken() {
        let mut r = Renames::default();
        let watches = Inotify::init().expect("inotify").watches();
        let wd = watches
            .clone()
            .add("/", WatchMask::DELETE_SELF)
            .expect("wd");
        let mut note = |mask, cookie, name: &str| {
            let name = Some(OsStr::new(name));
            r.note(&inotify::Event {
                wd: wd.clone(),
                mask,
                cookie,
                name,
            });
        };
        note(EventMask::MOVED_FROM, 1, "a");
        note(EventMask::MOVED_TO, 1, "b");
        for i in 0..RENAMES_MAX {
            note(EventMask::CREATE, 0, &i.to_string());
        }
        note(EventMask::MOVED_FROM, 2, "c");
        note(EventMask::MOVED_TO, 2, "d");
        assert_eq!(r.take(), None);
        assert_eq!(r.take(), Some(HashMap::new()));
    }

    #[test]
    fn a_folder_moved_elsewhere_or_deleted_is_gone_from_its_old_path() {
        let mut watch = Watch::new(|| {}).expect("inotify");
        let top = tempfile::tempdir().expect("tempdir");
        let shown = top.path().join("a").join("shown");
        std::fs::create_dir_all(&shown).expect("mkdir");
        std::fs::create_dir(top.path().join("b")).expect("mkdir");
        watch.watch(&shown).run();
        std::fs::rename(&shown, top.path().join("b").join("shown")).expect("mv");
        watch.sync();
        assert_eq!(
            watch.take_gone(),
            Some(shown.clone()),
            "moved to another folder"
        );

        std::fs::create_dir(&shown).expect("mkdir");
        watch.watch(&shown).run();
        std::fs::remove_dir(&shown).expect("rmdir");
        watch.sync();
        assert_eq!(watch.take_gone(), Some(shown), "deleted");
    }

    #[test]
    fn a_folder_deleted_before_its_watch_is_kept_is_gone() {
        let mut watch = Watch::new(|| {}).expect("inotify");
        let top = tempfile::tempdir().expect("tempdir");
        let shown = top.path().join("shown");
        std::fs::create_dir(&shown).expect("mkdir");
        let mut add = watch.watch(&shown);
        let (doomed, watches, shared) =
            (shown.clone(), watch.watches.clone(), watch.shared.clone());
        add.after_first_add = Some(Box::new(move || {
            std::fs::remove_dir(&doomed).expect("rmdir");
            fence(&watches, &shared);
        }));
        add.run();
        assert!(watch.added());
        assert_eq!(watch.take_gone(), Some(shown));
    }

    #[test]
    fn a_folder_already_gone_when_watched_is_gone_at_once() {
        let mut watch = Watch::new(|| {}).expect("inotify");
        let top = tempfile::tempdir().expect("tempdir");
        let shown = top.path().join("shown");
        watch.watch(&shown).run();
        assert_eq!(watch.take_gone(), Some(shown));
        assert_eq!(watch.take_gone(), None, "taken once");
    }

    /// `top/a/b/shown`, watched at `shown`.
    fn deep() -> (tempfile::TempDir, Watch, PathBuf) {
        let top = tempfile::tempdir().expect("tempdir");
        let shown = top.path().join("a").join("b").join("shown");
        std::fs::create_dir_all(&shown).expect("mkdir");
        let mut watch = Watch::new(|| {}).expect("inotify");
        watch.watch(&shown).run();
        (top, watch, shown)
    }

    #[test]
    fn a_folder_above_renamed_in_place_is_followed_to_the_new_path() {
        let (top, mut watch, _) = deep();
        let a = top.path().join("a");
        std::fs::create_dir(a.join("c")).expect("mkdir");
        std::fs::rename(a.join("c"), a.join("d")).expect("mv");
        watch.sync();
        assert_eq!(watch.take_gone(), None, "a sibling renamed");
        assert!(!watch.take_changed(), "events above are not a change");

        std::fs::rename(&a, top.path().join("z")).expect("rename");
        watch.sync();
        assert_eq!(
            watch.take_gone(),
            Some(top.path().join("z").join("b").join("shown"))
        );
    }

    #[test]
    fn a_folder_above_moved_up_the_path_is_followed() {
        let (top, mut watch, _) = deep();
        std::fs::rename(top.path().join("a").join("b"), top.path().join("b2")).expect("mv");
        watch.sync();
        assert_eq!(watch.take_gone(), Some(top.path().join("b2").join("shown")));
    }

    #[test]
    fn a_folder_above_moved_off_the_path_or_deleted_is_gone_from_the_old_path() {
        let (top, mut watch, shown) = deep();
        let away = tempfile::tempdir().expect("tempdir");
        std::fs::rename(top.path().join("a"), away.path().join("a")).expect("mv");
        watch.sync();
        assert_eq!(watch.take_gone(), Some(shown.clone()), "moved elsewhere");

        std::fs::create_dir_all(&shown).expect("mkdir");
        watch.watch(&shown).run();
        std::fs::remove_dir_all(top.path().join("a")).expect("rm");
        watch.sync();
        assert_eq!(watch.take_gone(), Some(shown), "deleted");
    }
}
