//! The folder watch: inotify on the folder a view shows, so a file written by something else
//! appears without an F5.
//!
//! The thread owns the `Inotify`; the view keeps the [`Watches`] handle, so the watch moves with
//! the view while the thread sits in its read. The thread ends, freeing its inotify instance, once
//! the [`Watch`] drops. Adding a folder walks its path, which blocks on a dead mount, so
//! [`Watch::watch`] hands the add to the host as an [`Adder`] to run off its loop, and
//! [`Watch::watch_all_later`] as an [`AllAdder`].
//!
//! inotify tells nothing of what another computer does in a share's folder, so there
//! [`Adder::run_then_ask`] goes on to ask the server.

use crate::listing::statx;
use crate::places::{Mount, mount_by_id};
use inotify::{EventMask, Inotify, WatchDescriptor, WatchMask, Watches};
use reprisebus::mutex::lock;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long the thread waits after the first event, so a burst of writes costs one refresh.
const COALESCE: Duration = Duration::from_millis(100);

/// The shortest time between two wakes: a folder that never settles re-lists at this pace.
const MIN_GAP: Duration = Duration::from_secs(1);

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

/// The pause before a server is asked again for the time of the folder shown.
const ASK_EVERY: Duration = Duration::from_secs(5);

/// sshfs tells and lists what it knew for up to 20 s: asked sooner, it could tell a new time and
/// then list the folder as it was.
const ASK_SSHFS: Duration = Duration::from_secs(21);

/// The pause after a question that took `asked` or a listing that took `read`: a server spends
/// little of its time on them, and one that was slow once is asked again within a minute.
fn pause(every: Duration, asked: Duration, read: Duration) -> Duration {
    every.max((asked * 20).max(read * 4).min(Duration::from_secs(60)))
}

/// The folders or the archive that a listing is about to read, with their times, for
/// [`Adder::since`]: a program that sets back the time of what it wrote moves the change time.
#[derive(Clone, Debug, Default)]
pub struct Seen(Vec<(PathBuf, Option<Times>)>);

/// In seconds and nanoseconds.
type Times = [(i64, u32); 2];

impl Seen {
    /// May block for as long as the folders' file systems do.
    pub fn of(dirs: impl IntoIterator<Item = PathBuf>) -> Seen {
        Seen(dirs.into_iter().map(|dir| (dir.clone(), folder_times(&dir))).collect())
    }

    /// A folder that did not answer before counts once it does.
    fn changed(&self) -> bool {
        self.0.iter().any(|(dir, was)| {
            let now = folder_times(dir);
            now.is_some() && now != *was
        })
    }
}

/// Its server is asked, as the kernel remembers a time, for an NFS share a minute.
fn folder_times(dir: &Path) -> Option<Times> {
    let mask = libc::STATX_MTIME | libc::STATX_CTIME;
    let ask = |at: &Path| statx(at, libc::AT_STATX_FORCE_SYNC, mask);
    // The `.` has an automount point mounted, and an archive has none.
    let said = ask(&dir.join(".")).or_else(|| ask(dir))?;
    Some([said.stx_mtime, said.stx_ctime].map(|t| (t.tv_sec, t.tv_nsec)))
}

/// How often the server of `dir`, which is on `mount`, is asked. None on a drive of this computer,
/// on a phone, which gvfs mounts too, and on a share that the kernel mounts by SMB.
fn ask_every(mount: &Mount, dir: &Path) -> Option<Duration> {
    let share = match mount.is_gvfs() {
        true => crate::netshare::address_of(dir).is_some(),
        // Kernel SMB lists from memory for as long as somebody asks, F5 included.
        false => mount.is_network() && !matches!(mount.fs, b"cifs" | b"smb3"),
    };
    let sshfs = mount.fs == b"fuse.sshfs";
    share.then_some(if sshfs { ASK_SSHFS } else { ASK_EVERY })
}

/// Hands `note` what is queued by now, which makes one change with the event before it: `inotify`
/// does not block. Within [`COALESCE`], as a folder may fill the queue as fast as it is read.
pub(crate) fn rest_of_burst(
    inotify: &mut Inotify,
    buf: &mut [u8],
    mut note: impl FnMut(inotify::Events),
) {
    let until = Instant::now() + COALESCE;
    while let Ok(events) = inotify.read_events(buf) {
        note(events);
        if Instant::now() >= until {
            break;
        }
    }
}

/// Watches the entries that `find` names, which runs off the caller's thread, then sets the change
/// once and wakes, so a write made before is read too. None when inotify or its thread fails.
pub fn follow(
    find: impl FnOnce() -> Vec<(PathBuf, Option<OsString>)> + Send + 'static,
    wake: impl Fn() + Send + Sync + 'static,
) -> Option<Watch> {
    let mut w = Watch::new(wake).map_err(|e| log::warn!("no file is watched: {e}")).ok()?;
    let add = w.watch_all_later();
    reprisebus::thread::start("watch-adds", move || add.run_then_wake(&find())).then_some(w)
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
    last_wake: Option<Instant>,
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
    /// [`Watch::take_gone`] has handed `gone` out.
    told: bool,
    /// The [`Adder`] has run to its end.
    added: bool,
}

impl Shown {
    /// Take in an event on `levels[k]`; true when it counts as a change.
    fn note(&mut self, k: usize, e: &inotify::Event<&std::ffi::OsStr>) -> bool {
        if e.mask.intersects(EventMask::MOVE_SELF | EventMask::DELETE_SELF) {
            self.gone.get_or_insert_with(|| self.dir.clone());
            return true;
        }
        if k == 0 {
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

impl Shared {
    fn settle(&self) -> Duration {
        settle(self.last_wake.map(|t| t.elapsed()))
    }

    /// Take in one event; true when it counts as a change.
    fn note(&mut self, e: &inotify::Event<&std::ffi::OsStr>) -> bool {
        // IGNORED is the kernel's answer to our own `remove` in [`Watch::clear`] (it comes
        // whatever the mask says). Taking it for a change would refresh, which re-watches,
        // which reports IGNORED again: a busy loop.
        if e.mask.contains(EventMask::IGNORED) {
            return false;
        }
        if e.mask.contains(EventMask::Q_OVERFLOW) {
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
        if e.mask.intersects(EventMask::MOVE_SELF | EventMask::DELETE_SELF) {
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
    hidden: bool,
    /// Tells [`Adder::keep_asking`] each [`Watch::hide`], and by its end that the view moved on.
    asker: Option<Sender<bool>>,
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
        std::thread::Builder::new().name("watch".to_string()).spawn(move || {
            let mut buf = [0u8; 4096];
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
                let rest = lock(&seen).settle();
                std::thread::sleep(rest);
                rest_of_burst(&mut inotify, &mut buf, |events| _ = note(events));
                let Some(flag) = flag.upgrade() else {
                    return;
                };
                lock(&seen).last_wake = Some(Instant::now());
                flag.store(true, Ordering::SeqCst);
                waker();
            }
        })?;
        Ok(Watch { watches, shared, changed, wake, hidden: false, asker: None })
    }

    /// Watch `dir` instead of whatever was being watched, once the returned [`Adder`] runs, and
    /// notice it or a folder above it leaving ([`Watch::take_gone`]); a `dir` already gone (the
    /// view deleted it itself) is gone at once, on a wake of its own. Each level up costs one
    /// inotify watch.
    pub fn watch(&mut self, dir: &Path) -> Adder {
        self.clear();
        let (asker, hidden) = channel();
        _ = asker.send(self.hidden);
        self.asker = Some(asker);
        let mut shared = lock(&self.shared);
        shared.shown = Some(Shown {
            dir: dir.to_path_buf(),
            levels: Vec::new(),
            leaving: None,
            gone: None,
            told: false,
            added: false,
        });
        Adder {
            watches: self.watches.clone(),
            shared: self.shared.clone(),
            generation: shared.generation,
            dir: dir.to_path_buf(),
            seen: Seen::default(),
            changed: Arc::downgrade(&self.changed),
            hidden,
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
            generation: lock(&self.shared).generation,
            seen: Seen::default(),
            changed: Arc::downgrade(&self.changed),
            wake: self.wake.clone(),
            mask: mask() | WatchMask::MOVE_SELF | WatchMask::DELETE_SELF,
        }
    }

    /// [`Watch::watch_all_later`] for files read whole: one written or put in place counts, one
    /// that leaves its name does not.
    pub fn watch_written_later(&mut self) -> AllAdder {
        let mask = WatchMask::CLOSE_WRITE | WatchMask::MOVED_TO;
        AllAdder { mask, ..self.watch_all_later() }
    }

    /// Stop watching anything.
    pub fn clear(&mut self) {
        self.asker = None;
        let mut shared = lock(&self.shared);
        let (generation, last_wake) = (shared.generation + 1, shared.last_wake);
        let next = Shared { generation, last_wake, ..Shared::default() };
        let old = std::mem::replace(&mut *shared, next);
        drop(shared);
        for wd in old.wds.into_iter().chain(old.stale) {
            let _ = self.watches.remove(wd);
        }
    }

    /// Whether nobody can see the folder: its server is asked nothing until somebody can again,
    /// then at once when a question is due.
    pub fn hide(&mut self, hidden: bool) {
        self.hidden = hidden;
        if let Some(asker) = &self.asker {
            _ = asker.send(hidden);
        }
    }

    /// Whether the folder changed since the last call.
    pub fn take_changed(&mut self) -> bool {
        self.changed.swap(false, Ordering::SeqCst)
    }

    /// [`Self::take_changed`], left for the next call, for tests in other crates.
    #[doc(hidden)]
    pub fn changed(&self) -> bool {
        self.changed.load(Ordering::SeqCst)
    }

    /// Once the folder [`Watch::watch`] shows, or one above it, was deleted or moved away: the
    /// folder's new path when the move stayed within the watched levels, else its old one. Given
    /// once per [`Watch::watch`].
    pub fn take_gone(&mut self) -> Option<PathBuf> {
        let mut shared = lock(&self.shared);
        let shown = shared.shown.as_mut()?;
        let gone = shown.gone.clone().filter(|_| !shown.told);
        shown.told |= gone.is_some();
        gone
    }

    /// Whether the [`Adder`] of the last [`Watch::watch`] has run to its end, or an [`AllAdder`]
    /// added a folder, for tests in other crates to change one only once it is watched.
    #[doc(hidden)]
    pub fn added(&self) -> bool {
        let shared = lock(&self.shared);
        shared.shown.as_ref().map_or(!shared.wds.is_empty(), |s| s.added)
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
    lock(shared).fence = Fence { wd: Some(wd.clone()), ..Fence::default() };
    std::fs::write(dir.path().join("fence"), "").expect("write");
    reprisebus::testbus::until("the watch thread passes the fence", || lock(shared).fence.passed);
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
    seen: Seen,
    changed: std::sync::Weak<AtomicBool>,
    hidden: Receiver<bool>,
    wake: Wake,
    /// Runs between the folder's own add and its taking its place among the watches.
    #[cfg(test)]
    after_first_add: Option<Box<dyn FnOnce() + Send>>,
}

impl Adder {
    /// A folder changed since `seen` was taken counts as a change once it is watched.
    pub fn since(self, seen: Seen) -> Adder {
        Adder { seen, ..self }
    }

    /// Watches the folder, then every folder above it. A folder gone before its descriptor was kept
    /// (the thread could not claim its events) is gone.
    pub fn run(mut self) {
        self.add();
    }

    /// [`Adder::run`], then on a share reports a change at each new time that the server tells, and
    /// once anyway where `again` is true. The listing took `read`. With no `again` it asks nothing.
    pub fn run_then_ask(mut self, read: Duration, again: Option<bool>) {
        let info = std::fs::read("/proc/self/mountinfo").unwrap_or_default();
        let mount = crate::ops::mount_of(&self.dir, true).and_then(|m| mount_by_id(&info, m.id));
        let every = mount.and_then(|m| ask_every(&m, &self.dir));
        let Some(every) = every else {
            return self.add();
        };
        // A change that came before the watch waits for the pause, as a later one does.
        let seen = std::mem::take(&mut self.seen);
        self.add();
        let Some(again) = again else {
            return;
        };
        self.seen = seen;
        if again {
            self.seen.0.iter_mut().for_each(|(_, was)| *was = None);
        }
        self.keep_asking(every, read);
    }

    /// Ends with the first change: the listing that this brings starts the next one, after a pause.
    fn keep_asking(self, every: Duration, read: Duration) {
        let mut hidden = false;
        let mut due = Instant::now() + pause(every, Duration::ZERO, read);
        loop {
            let left = due.saturating_duration_since(Instant::now());
            match self.hidden.recv_timeout(if hidden { Duration::MAX } else { left }) {
                Ok(now) => {
                    hidden = now;
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) => {}
            }
            let begun = Instant::now();
            let changed = self.seen.changed();
            due = Instant::now() + pause(every, begun.elapsed(), Duration::ZERO);
            if changed {
                break;
            }
        }
        report(&self.shared, self.generation, &self.changed, &self.wake);
    }

    fn add(&mut self) {
        let watched = self.add_levels();
        let gone = watched && !self.dir.is_dir();
        let missed = watched && !gone && self.seen.changed();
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
        } else if missed {
            drop(shared);
            report(&self.shared, self.generation, &self.changed, &self.wake);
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

/// Sets the change and wakes at the pace of the watch's thread, while no later watch or clear
/// began.
fn report(
    shared: &Mutex<Shared>,
    generation: u64,
    changed: &std::sync::Weak<AtomicBool>,
    wake: &Wake,
) {
    let rest = lock(shared).settle();
    std::thread::sleep(rest);
    let mut shared = lock(shared);
    if shared.generation == generation
        && let Some(changed) = changed.upgrade()
    {
        shared.last_wake = Some(Instant::now());
        drop(shared);
        changed.store(true, Ordering::SeqCst);
        wake();
    }
}

/// [`Watch::watch_all_later`]'s adds, for the host to run off its loop.
pub struct AllAdder {
    watches: Watches,
    shared: Arc<Mutex<Shared>>,
    generation: u64,
    seen: Seen,
    changed: std::sync::Weak<AtomicBool>,
    wake: Wake,
    mask: WatchMask,
}

impl AllAdder {
    pub fn since(self, seen: Seen) -> AllAdder {
        AllAdder { seen, ..self }
    }

    /// Watches each of `dirs`, as [`Watch::watch_all`] does, while no later watch or clear began.
    pub fn run(mut self, dirs: &[(PathBuf, Option<OsString>)]) {
        self.add(dirs);
        if self.seen.changed() {
            report(&self.shared, self.generation, &self.changed, &self.wake);
        }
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
            let added = self.watches.add(dir, self.mask | WatchMask::MASK_ADD);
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
    use reprisebus::testbus::until;
    use reprisebus::testsession::TestDir as _;

    #[test]
    fn a_change_soon_after_a_wake_waits_out_the_gap() {
        assert_eq!(settle(None), COALESCE);
        assert_eq!(settle(Some(MIN_GAP * 2)), COALESCE);
        assert_eq!(settle(Some(COALESCE)), MIN_GAP - COALESCE);
        assert_eq!(settle(Some(MIN_GAP - COALESCE / 2)), COALESCE);
    }

    #[test]
    fn rewatching_a_folder_is_not_a_change() {
        // The kernel reports the removal of the old descriptor as an event on the fd.
        let mut watch = Watch::new(|| {}).expect("inotify");
        let dir = tempfile::tempdir().expect("tempdir");
        watch.watch(dir.path()).run();
        watch.watch(dir.path()).run();
        watch.clear();
        watch.watch(dir.path()).run();
        watch.sync();
        assert!(!watch.take_changed(), "our own rm_watch was taken for a change");

        dir.file("new.txt", "x");
        watch.sync();
        assert!(watch.take_changed());
    }

    #[test]
    fn writes_to_an_open_file_wait_for_its_close() {
        // A download's every write would otherwise re-list the folder.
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
        assert!(!watch.take_changed());
        drop(f);
        changes_soon(&mut watch);
    }

    #[test]
    fn a_change_between_a_listing_and_its_watch_is_told_at_the_pace_of_the_others() {
        let dir = tempfile::tempdir().expect("tempdir");
        let kept = dir.file("kept", "x");
        // Or both changes could carry the time of one clock tick.
        std::fs::File::open(dir.path())
            .and_then(|d| d.set_modified(std::time::UNIX_EPOCH))
            .unwrap();
        let seen = || Seen::of([dir.path().to_path_buf()]);
        let mut watch = Watch::new(|| {}).expect("inotify");
        watch.watch(dir.path()).since(seen()).run();
        watch.watch_all_later().since(seen()).run(&[]);
        assert!(!watch.take_changed());

        let since = seen();
        std::fs::rename(&kept, dir.path().join("renamed")).expect("rename");
        let begun = Instant::now();
        watch.watch(dir.path()).since(since.clone()).run();
        assert!(watch.take_changed());
        watch.watch_all_later().since(since).run(&[]);
        assert!(watch.take_changed());
        assert!(begun.elapsed() >= MIN_GAP, "{:?}", begun.elapsed());

        let archive = dir.file("a.zip", "x");
        std::fs::File::open(&archive).and_then(|f| f.set_modified(std::time::UNIX_EPOCH)).unwrap();
        let since = Seen::of([archive.clone()]);
        for (name, counts) in [("beside", false), ("a.zip", true)] {
            dir.file(name, "new");
            watch.watch_all_later().since(since.clone()).run(&[]);
            assert_eq!(watch.take_changed(), counts, "{name}");
        }
    }

    /// Whether the folder changes within a deadline past `scope::hold`'s limit: on a kernel without
    /// `close_range` a child forked meanwhile shares an open file till its exec.
    fn changes_soon(watch: &mut Watch) {
        until("a change", || {
            watch.sync();
            watch.take_changed()
        });
    }

    #[test]
    fn a_file_watched_for_what_is_written_counts_a_new_one_and_not_its_leaving() {
        let mut watch = Watch::new(|| {}).expect("inotify");
        let dir = tempfile::tempdir().expect("tempdir");
        let [zip, new] = ["pack.zip", "new"].map(|n| dir.path().join(n));
        std::fs::write(&zip, "old").expect("write");
        watch.watch_written_later().run(&[(dir.path().to_path_buf(), Some("pack.zip".into()))]);
        std::fs::remove_file(&zip).expect("remove");
        watch.sync();
        assert!(!watch.take_changed());

        std::fs::write(&new, "new").expect("write");
        std::fs::rename(&new, &zip).expect("rename");
        changes_soon(&mut watch);
    }

    #[test]
    fn a_folder_watched_for_one_entry_counts_its_own_move_and_deletion() {
        let mut watch = Watch::new(|| {}).expect("inotify");
        let top = tempfile::tempdir().expect("tempdir");
        let dir = top.folder("gtk-3.0");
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

    #[test]
    fn only_the_server_of_a_share_is_asked() {
        let info = b"36 1 8:2 / / rw - ext4 /dev/sda2 rw\n\
            40 36 8:17 / /media rw - fuseblk /dev/sdb1 rw\n\
            50 36 0:60 / /exports rw - nfs4 nas:/exports rw\n\
            51 36 0:61 / /nas rw - cifs //nas/public rw\n\
            52 36 0:62 / /home/ann/nas rw - fuse.sshfs ann@nas:/ rw\n\
            60 36 0:70 / /run/user/1000/gvfs rw - fuse.gvfsd-fuse gvfsd-fuse rw\n";
        for (id, dir, every) in [
            (36, "/home", None),
            (40, "/media", None),
            (50, "/exports", Some(ASK_EVERY)),
            (51, "/nas/Letters", None),
            (52, "/home/ann/nas", Some(ASK_SSHFS)),
            (60, "/run/user/1000/gvfs/smb-share:server=nas,share=public/a", Some(ASK_EVERY)),
            (60, "/run/user/1000/gvfs/mtp:host=Phone/DCIM", None),
        ] {
            let mount = mount_by_id(info, id).unwrap();
            assert_eq!(ask_every(&mount, Path::new(dir)), every, "{dir}");
        }
    }

    #[test]
    fn a_pause_is_as_long_as_the_server_is_slow_and_a_minute_at_most() {
        for (asked, read, rest) in [(0, 0, 5), (0, 1, 5), (1, 0, 20), (8, 0, 60), (0, 10, 40)] {
            let [asked, read, rest] = [asked, read, rest].map(Duration::from_secs);
            assert_eq!(pause(ASK_EVERY, asked, read), rest, "{asked:?} {read:?}");
        }
    }

    #[test]
    fn a_server_is_asked_only_for_a_folder_that_can_be_seen_and_told_of_only_when_it_changed() {
        use reprisebus::testsession::{StoppedMount, alone_with_mounts};
        use std::sync::atomic::{AtomicU64, AtomicUsize};
        const EVERY: Duration = Duration::from_millis(20);
        if !alone_with_mounts() {
            return;
        }
        let share = tempfile::tempdir().unwrap();
        let time = Arc::new(AtomicU64::new(1));
        let _server = StoppedMount::remembered(share.path(), time.clone());
        let window = || {
            let wakes = Arc::new(AtomicUsize::new(0));
            let woken = wakes.clone();
            (Watch::new(move || _ = woken.fetch_add(1, Ordering::SeqCst)).unwrap(), wakes)
        };
        let ((mut seen, wakes), (mut hidden, _), (mut slow, _)) = (window(), window(), window());
        // The thread gives the number of its questions once the view moved on.
        let list = |watch: &mut Watch, read: Duration, known: Seen| {
            let add = watch.watch(share.path()).since(known);
            std::thread::spawn(move || {
                add.keep_asking(EVERY, read);
                crate::listing::tests::STATX_CALLS.take().len() as u128
            })
        };
        let known = || Seen::of([share.path().to_path_buf()]);

        let begun = Instant::now();
        let quiet = list(&mut seen, Duration::ZERO, known());
        let read = Duration::from_millis(125);
        let told = list(&mut slow, read, Seen(vec![(share.path().to_path_buf(), None)]));
        until("the first time is told", || slow.take_changed());
        assert!(begun.elapsed() >= read * 4);
        assert_eq!(told.join().unwrap(), 1);
        hidden.hide(true);
        let add = hidden.watch(share.path()).since(Seen(vec![(share.path().to_path_buf(), None)]));
        let first = std::thread::spawn(move || {
            add.run_then_ask(Duration::ZERO, Some(false));
            crate::listing::tests::STATX_CALLS.take().len()
        });
        until("the folder is watched", || hidden.added());
        hidden.clear();
        assert_eq!(first.join().unwrap(), 0, "a change before the watch waits too");
        list(&mut hidden, Duration::ZERO, known());
        let next = list(&mut seen, Duration::ZERO, known());
        let asked = quiet.join().unwrap();
        let most = begun.elapsed().as_millis() / EVERY.as_millis();
        assert!((2..=most).contains(&asked), "{asked} questions of {most}");
        assert_eq!(wakes.load(Ordering::SeqCst), 0);

        time.store(2, Ordering::SeqCst);
        until("the new time is told", || seen.take_changed());
        next.join().unwrap();
        assert!(!hidden.changed());
        hidden.hide(false);
        until("the new time is told", || hidden.take_changed());
        assert_eq!(wakes.load(Ordering::SeqCst), 1);
        let last = list(&mut seen, Duration::ZERO, known());
        seen.clear();
        last.join().unwrap();
    }

    #[test]
    fn a_dropped_watch_frees_its_inotify_instance() {
        // The thread closes the instance after the drop, so the test waits for it.
        let dir = tempfile::tempdir().expect("tempdir");
        let mut watch = Watch::new(|| {}).expect("inotify");
        watch.watch(dir.path()).run();
        assert!(watched(dir.path()), "the watch holds an instance");
        drop(watch);
        until("the dropped watch's instance closes", || !watched(dir.path()));
    }

    #[test]
    fn an_add_the_view_moved_on_from_watches_nothing() {
        // As when the folder sits on a mount that stopped answering.
        let mut watch = Watch::new(|| {}).expect("inotify");
        let (left, shown) =
            (tempfile::tempdir().expect("tempdir"), tempfile::tempdir().expect("tempdir"));
        let late = watch.watch(left.path());
        watch.watch(shown.path()).run();
        late.run();
        assert!(!watched(left.path()));
        left.file("a.txt", "x");
        watch.sync();
        assert!(!watch.take_changed());
        shown.file("b.txt", "x");
        watch.sync();
        assert!(watch.take_changed());

        let late = watch.watch(left.path());
        watch.clear();
        late.run();
        assert!(!watched(left.path()), "nor after a clear");
    }

    #[test]
    fn a_bin_add_the_view_moved_on_from_watches_nothing() {
        let mut watch = Watch::new(|| {}).expect("inotify");
        let (bin, shown) =
            (tempfile::tempdir().expect("tempdir"), tempfile::tempdir().expect("tempdir"));
        let late = watch.watch_all_later();
        watch.watch(shown.path()).run();
        late.run(&[(bin.path().to_path_buf(), None)]);
        assert!(!watched(bin.path()));
        bin.file("a.txt", "x");
        watch.sync();
        assert!(!watch.take_changed());

        watch.watch_all_later().run(&[(bin.path().to_path_buf(), None)]);
        bin.file("b.txt", "x");
        watch.sync();
        assert!(watch.take_changed());
    }

    #[test]
    fn a_folder_that_is_not_there_is_logged_not_fatal() {
        let mut watch = Watch::new(|| {}).expect("inotify");
        watch.watch(Path::new("/definitely/not/a/folder")).run();
        assert!(lock(&watch.shared).wds.is_empty());
        let dir = tempfile::tempdir().expect("tempdir");
        watch.watch(dir.path()).run();
        assert_eq!(lock(&watch.shared).wds.len(), dir.path().ancestors().count());
        watch.clear();
        assert!(lock(&watch.shared).wds.is_empty());
    }

    #[test]
    fn a_folder_renamed_in_place_is_gone_to_its_new_name() {
        let mut watch = Watch::new(|| {}).expect("inotify");
        let top = tempfile::tempdir().expect("tempdir");
        let (old, new) = (top.path().join("old"), top.path().join("new"));
        std::fs::create_dir(&old).expect("mkdir");
        watch.watch(&old).run();
        top.file("other.txt", "x");
        std::fs::rename(top.path().join("other.txt"), top.path().join("moved.txt")).expect("mv");
        watch.sync();
        assert_eq!(watch.take_gone(), None, "another entry moving in the parent");
        assert!(!watch.take_changed(), "the parent's events are not a change");

        std::fs::rename(&old, &new).expect("rename");
        watch.sync();
        assert_eq!(watch.take_gone(), Some(new));
        assert_eq!(watch.take_gone(), None, "taken once");
    }

    #[test]
    fn a_rename_read_in_two_parts_is_gone_to_its_new_name_once() {
        // MOVE_SELF comes in the read after MOVED_FROM and MOVED_TO; the view has the path by then.
        let mut watch = Watch::new(|| {}).expect("inotify");
        let top = tempfile::tempdir().expect("tempdir");
        let old = top.folder("old");
        watch.watch(&old).run();
        let levels = (lock(&watch.shared).shown.as_ref().expect("shown").levels).clone();
        let note = |watch: &Watch, k: usize, mask: EventMask, name: Option<&'static str>| {
            lock(&watch.shared).note(&inotify::Event {
                wd: levels[k].clone().expect("watched"),
                mask,
                cookie: 7,
                name: name.map(std::ffi::OsStr::new),
            });
        };
        note(&watch, 1, EventMask::MOVED_FROM | EventMask::ISDIR, Some("old"));
        note(&watch, 1, EventMask::MOVED_TO | EventMask::ISDIR, Some("new"));
        assert_eq!(watch.take_gone(), Some(top.path().join("new")));
        note(&watch, 0, EventMask::MOVE_SELF, None);
        assert_eq!(watch.take_gone(), None, "the rename's own MOVE_SELF");
    }

    /// Files `names` in `top/shown`, watched.
    fn shown_with(names: &[&str]) -> (tempfile::TempDir, PathBuf, Watch) {
        let top = tempfile::tempdir().expect("tempdir");
        let shown = top.folder("shown");
        for name in names {
            std::fs::write(shown.join(name), name).expect("write");
        }
        let mut watch = Watch::new(|| {}).expect("inotify");
        watch.watch(&shown).run();
        (top, shown, watch)
    }

    #[test]
    fn a_bulk_rename_is_read_whole() {
        // More events than one read of the queue holds.
        let names: Vec<String> = (0..300).map(|i| format!("picture {i}.part")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let (_top, dir, mut watch) = shown_with(&names);
        for name in &names {
            let to = dir.join(name.trim_end_matches(".part"));
            std::fs::rename(dir.join(name), to).expect("mv");
        }
        until("the watch wakes", || watch.take_changed());
        watch.sync();
        assert!(!watch.take_changed(), "one wake for all of it");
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
        assert_eq!(watch.take_gone(), Some(shown.clone()), "moved to another folder");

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
        let shown = top.folder("shown");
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
        assert_eq!(watch.take_gone(), Some(top.path().join("z").join("b").join("shown")));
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
