//! Folders and `.desktop` files an applications directory reaches through a link or a mount
//! point, which may lie on a mount that stops answering or answers slowly. The walking thread
//! never reads through one: each walk lists the folder, its subfolders and their `.desktop` texts
//! (or reads a linked `.desktop` file) on a thread of its own and waits up to [`WAIT`]. A link or
//! mount point below it gets a thread of its own from that listing, so it holds neither: the
//! listing waits for it only while it has no answer yet, up to [`BELOW_FIRST`] and [`BELOW_WAIT`]
//! in all, and runs at most [`BELOW_THREADS`] such threads at once. Past the wait, and at once
//! while an earlier listing of the link is out, the walk takes the link's last answer, so a link
//! holds at most one thread. No watch goes below a link, as adding one through a mount that
//! stopped answering blocks: each folder is listed again every [`POLL`] instead, less often while
//! its answer stays the same. A linked file is not: the watch on its own folder tells of the link
//! coming, going or pointing elsewhere. An answer no walk took that differs from the last calls
//! the [`when_linked_folder_answers`] hooks so the host scans again; one that came before any hook
//! calls the first hook added.
use reprisebus::mutex::lock;
use reprisexdg::worker::WAIT;
use std::any::Any;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// How often a folder below a link is listed again.
const POLL: Duration = Duration::from_secs(10);
/// Unchanged answers in a row past which [`poll`] lists a folder least often: every [`POLL`] times
/// two to this power.
const QUIET_MAX: u32 = 2;
/// How long a listing waits for the first answer of a link below it.
const BELOW_FIRST: Duration = Duration::from_millis(250);
/// How long a listing waits on the links below it in all.
const BELOW_WAIT: Duration = Duration::from_secs(1);
/// Threads a listing runs at once for the links below it.
const BELOW_THREADS: usize = 8;

type Hook = Arc<dyn Fn(&Path) + Send + Sync>;
/// Runs listing number `n` of a folder on the calling thread, then [`ended`].
type Relist = Arc<dyn Fn(u64) + Send + Sync>;
/// A link and where it points, so a link pointed elsewhere starts afresh.
type Key = (PathBuf, Option<PathBuf>);

#[derive(Default)]
struct Held {
    /// The number of the listing out; no other starts until it ends.
    out: Option<u64>,
    /// No walk reaches it any more: dropped once the listing out ends.
    unreached: bool,
    /// The number of the listing a walk waits on.
    waited: Option<u64>,
    /// A walk took `last` while the listing out was in another walk's wait.
    owed: bool,
    /// The last answer, a `T` of [`list`].
    last: Option<Box<dyn Any + Send>>,
    /// The number of the listing that gave `last`.
    last_of: u64,
    /// The last wait ran out; logged once until an answer comes within the wait.
    slow: bool,
    /// The last walk's listing, for [`poll`].
    relist: Option<Relist>,
    /// Listed again by [`poll`]: a folder below a link.
    polled: bool,
    /// Answers in a row that were the same as the one before, up to [`QUIET_MAX`].
    quiet: u32,
    /// [`poll`]s to skip before the next listing.
    skip: u32,
}

static HELD: Mutex<BTreeMap<Key, Held>> = Mutex::new(BTreeMap::new());
/// Whether the thread that polls runs; read and set under [`HELD`]'s lock, so a folder listed as
/// the thread ends starts another.
static POLLING: AtomicBool = AtomicBool::new(false);
/// The number of the last listing started, of any link, so a link dropped and listed again never
/// takes a number still out.
static STARTED: AtomicU64 = AtomicU64::new(0);
/// What the listing this thread runs may still spend on the links below it.
struct Below {
    /// Wait left, from [`BELOW_WAIT`].
    left: Duration,
    /// Threads it started that run still.
    running: Arc<AtomicUsize>,
}

thread_local! {
    /// Set while this thread runs a listing, whose links below are listed on threads of their own.
    static BELOW: RefCell<Option<Below>> = const { RefCell::new(None) };
}
/// Notified as a listing ends.
static ENDED: Condvar = Condvar::new();
static HOOKS: Mutex<Hooks> = Mutex::new(Hooks {
    hooks: Vec::new(),
    unheard: None,
});

#[derive(Default)]
struct Hooks {
    hooks: Vec<Hook>,
    /// A folder answered with what no walk took while there was no hook to call.
    unheard: Option<PathBuf>,
}

impl Hooks {
    /// The hooks to call for an answer of `path` no walk took; with none, the first added is owed it.
    fn answered(&mut self, path: &Path) -> Vec<Hook> {
        if self.hooks.is_empty() {
            self.unheard = Some(path.to_path_buf());
        }
        self.hooks.clone()
    }

    /// Adds `hook`; the folder it is owed a call for, if any.
    fn add(&mut self, hook: Hook) -> Option<PathBuf> {
        self.hooks.push(hook);
        self.unheard.take()
    }
}

/// Calls `hook` with the folder, on another thread, each time a linked folder answers with what
/// no walk took, and once for such an answer that came before any hook.
/// The folders below links are listed again every [`POLL`] from then on, while there are any.
pub fn when_linked_folder_answers(hook: impl Fn(&Path) + Send + Sync + 'static) {
    let hook: Hook = Arc::new(hook);
    if let Some(path) = lock(&HOOKS).add(hook.clone()) {
        let spawned = std::thread::Builder::new()
            .name("linked-apps".into())
            .spawn(move || hook(&path));
        if let Err(e) = spawned {
            log::warn!("apps: no thread to call a new hook: {e}");
        }
    }
    poll_while_any(&lock(&HELD));
}

/// `job`, the listing of link `path`, if it answers within [`WAIT`]; else, and at once while an
/// earlier listing of `path` is out, its last answer. Called from another link's listing, it
/// waits only for a first answer, within that listing's [`Below`]; the hooks tell of a later one.
/// The link's own folder is read on the calling thread.
pub(super) fn list<T>(path: &Path, job: impl Fn() -> T + Send + Sync + 'static) -> Option<T>
where
    T: Clone + PartialEq + Send + 'static,
{
    list_with(path, true, job)
}

/// [`list`] for a `.desktop` file that is a link, never listed again by [`poll`].
pub(super) fn read_file<T>(path: &Path, job: impl Fn() -> T + Send + Sync + 'static) -> Option<T>
where
    T: Clone + PartialEq + Send + 'static,
{
    list_with(path, false, job)
}

fn list_with<T>(path: &Path, polled: bool, job: impl Fn() -> T + Send + Sync + 'static) -> Option<T>
where
    T: Clone + PartialEq + Send + 'static,
{
    let key: Key = (path.to_path_buf(), std::fs::read_link(path).ok());
    let running = BELOW.with_borrow(|b| b.as_ref().map(|b| b.running.clone()));
    let full = || (running.as_ref()).is_some_and(|r| r.load(Ordering::SeqCst) >= BELOW_THREADS);
    let mut held = lock(&HELD);
    held.retain(|(p, to), _| p != path || *to == key.1);
    let entry = held.entry(key.clone()).or_default();
    entry.polled = polled;
    entry.unreached = false;
    if polled {
        poll_while_any(&held);
    }
    let entry = held.get_mut(&key)?;
    if entry.out.is_some() {
        entry.owed = true;
        return last(entry);
    }
    let listed = key.clone();
    entry.relist = Some(Arc::new(move |n| {
        let found = below_links(|| std::panic::catch_unwind(std::panic::AssertUnwindSafe(&job)));
        if found.is_err() {
            log::warn!("apps: listing {} panicked", listed.0.display());
        }
        ended(&listed, n, found.ok());
    }));
    if full() {
        held = wait_ended(held, below_left(), |_| full());
    }
    let entry = held.get_mut(&key)?;
    if entry.out.is_some() {
        entry.owed = true;
        return last(entry);
    }
    if full() {
        return last(entry);
    }
    let Some(n) = start(&key, entry) else {
        return last(entry);
    };
    let wait = match running {
        None => WAIT,
        Some(_) if entry.last.is_some() => Duration::ZERO,
        Some(_) => BELOW_FIRST.min(below_left()),
    };
    if wait.is_zero() {
        return last(entry);
    }
    entry.waited = Some(n);
    let ours = |h: &mut BTreeMap<Key, Held>| h.get(&key).is_some_and(|e| e.out == Some(n));
    let mut held = wait_ended(held, wait, ours);
    let entry = held.get_mut(&key)?;
    if entry.waited == Some(n) {
        entry.waited = None;
    }
    if entry.out == Some(n) {
        if !std::mem::replace(&mut entry.slow, true) {
            log::warn!(
                "apps: {} did not answer within {wait:?}; walks take its last listing until it does",
                path.display()
            );
        }
    } else if entry.last_of >= n && std::mem::take(&mut entry.slow) {
        log::info!("apps: {} answers within {wait:?} again", path.display());
    }
    last(entry)
}

/// Runs `job` as a listing, whose links below spend a [`Below`] of their own.
fn below_links<T>(job: impl FnOnce() -> T) -> T {
    BELOW.set(Some(Below {
        left: BELOW_WAIT,
        running: Arc::new(AtomicUsize::new(0)),
    }));
    let found = job();
    BELOW.set(None);
    found
}

/// The wait the listing this thread runs has left for the links below it.
fn below_left() -> Duration {
    BELOW.with_borrow(|b| b.as_ref().map_or(Duration::ZERO, |b| b.left))
}

/// Waits on [`ENDED`] while `busy`, up to `wait`, spending it from this thread's [`Below`].
fn wait_ended<'a>(
    held: MutexGuard<'a, BTreeMap<Key, Held>>,
    wait: Duration,
    busy: impl FnMut(&mut BTreeMap<Key, Held>) -> bool,
) -> MutexGuard<'a, BTreeMap<Key, Held>> {
    let started = Instant::now();
    let held = (ENDED.wait_timeout_while(held, wait, busy))
        .unwrap_or_else(|e| e.into_inner())
        .0;
    BELOW.with_borrow_mut(|b| {
        if let Some(b) = b {
            b.left = b.left.saturating_sub(started.elapsed());
        }
    });
    held
}

/// Whether a walk listed `path` through [`list`] or [`read_file`], and whether [`poll`] lists it
/// again; None if not listed.
#[cfg(test)]
pub(super) fn listed(path: &Path) -> Option<bool> {
    (lock(&HELD).iter()).find_map(|((p, _), h)| (p == path).then_some(h.polled))
}

/// Drops what links below `dir` left that a walk of `dir` no longer reached at `reached`; one
/// with a listing out goes once it ends, so a link never has two listings out.
pub(super) fn keep_reached(dir: &Path, reached: &[PathBuf]) {
    lock(&HELD).retain(|(p, _), entry| {
        if !p.starts_with(dir) || reached.contains(p) {
            return true;
        }
        entry.unreached = true;
        entry.out.is_some()
    });
}

fn last<T: Clone + 'static>(held: &Held) -> Option<T> {
    held.last.as_ref()?.downcast_ref::<T>().cloned()
}

/// Starts the next listing of `key` on a thread; its number, None without a thread.
fn start(key: &Key, entry: &mut Held) -> Option<u64> {
    let relist = entry.relist.clone()?;
    let n = STARTED.fetch_add(1, Ordering::Relaxed) + 1;
    let running = BELOW.with_borrow(|b| b.as_ref().map(|b| b.running.clone()));
    let counted = running.clone();
    if let Some(r) = &running {
        r.fetch_add(1, Ordering::SeqCst);
    }
    let spawned = std::thread::Builder::new()
        .name("linked-apps".into())
        .spawn(move || {
            relist(n);
            if let Some(r) = counted {
                // Under the lock, so a listing waiting for a free thread sees it.
                let held = lock(&HELD);
                r.fetch_sub(1, Ordering::SeqCst);
                drop(held);
                ENDED.notify_all();
            }
        });
    if let Err(e) = spawned {
        log::warn!("apps: no thread to list {}: {e}", key.0.display());
        if let Some(r) = running {
            r.fetch_sub(1, Ordering::SeqCst);
        }
        return None;
    }
    entry.out = Some(n);
    Some(n)
}

/// Listing `n` of `key` ended with `found`, None if it panicked.
fn ended<T: PartialEq + Send + 'static>(key: &Key, n: u64, found: Option<T>) {
    let mut held = lock(&HELD);
    let mut missed = false;
    // Gone when the link points elsewhere now.
    if let Some(entry) = held.get_mut(key) {
        if entry.out == Some(n) {
            entry.out = None;
        }
        if let Some(found) = found {
            let before = (entry.last.as_ref()).and_then(|l| l.downcast_ref::<T>());
            let changed = before != Some(&found);
            if changed {
                (entry.quiet, entry.skip) = (0, 0);
            } else {
                entry.quiet = (entry.quiet + 1).min(QUIET_MAX);
            }
            let owed = std::mem::take(&mut entry.owed);
            missed = changed && (owed || entry.waited != Some(n));
            entry.last = Some(Box::new(found));
            entry.last_of = n;
        }
        if entry.unreached && entry.out.is_none() {
            held.remove(key);
            missed = false;
        }
    }
    drop(held);
    ENDED.notify_all();
    if missed {
        log::info!("apps: {} answered", key.0.display());
        let hooks = lock(&HOOKS).answered(&key.0);
        for hook in hooks {
            hook(&key.0);
        }
    }
}

/// Lists again each folder `listed` picks with no listing out, skipping more polls the longer its
/// answer stays the same.
fn poll(held: &mut BTreeMap<Key, Held>, listed: impl Fn(&Path) -> bool) {
    for (key, entry) in held.iter_mut().filter(|(key, _)| listed(&key.0)) {
        if !entry.polled || entry.out.is_some() {
            continue;
        }
        if entry.skip > 0 {
            entry.skip -= 1;
        } else if start(key, entry).is_some() {
            entry.skip = (1 << entry.quiet) - 1;
        }
    }
}

/// Starts the thread that polls `held` every [`POLL`] if a hook hears of an answer and none runs;
/// it ends once no folder is polled.
fn poll_while_any(held: &BTreeMap<Key, Held>) {
    // Tests call poll themselves.
    if cfg!(test) || !starts(held, !lock(&HOOKS).hooks.is_empty(), &POLLING) {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("linked-apps-poll".into())
        .spawn(|| {
            loop {
                std::thread::sleep(POLL);
                let mut held = lock(&HELD);
                if ends(&held, &POLLING) {
                    return;
                }
                poll(&mut held, |_| true);
            }
        });
    if let Err(e) = spawned {
        POLLING.store(false, Ordering::SeqCst);
        log::warn!("apps: linked folders are not listed again: {e}");
    }
}

/// Whether a poll thread is to start for `held`, marking it as running in `polling`.
fn starts(held: &BTreeMap<Key, Held>, hooked: bool, polling: &AtomicBool) -> bool {
    hooked && held.values().any(|h| h.polled) && !polling.swap(true, Ordering::SeqCst)
}

/// Whether the poll thread is to end, as nothing in `held` is polled, marking it as gone.
fn ends(held: &BTreeMap<Key, Held>, polling: &AtomicBool) -> bool {
    let none = !held.values().any(|h| h.polled);
    if none {
        polling.store(false, Ordering::SeqCst);
    }
    none
}

/// Waits for the listing of link `path` out to end.
#[cfg(test)]
pub(super) fn settled(path: &Path) {
    use std::time::Instant;
    let end = Instant::now() + Duration::from_secs(5);
    while (lock(&HELD).iter()).any(|((p, _), h)| p == path && h.out.is_some()) {
        assert!(Instant::now() < end, "{} answers", path.display());
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
    use std::time::Instant;

    fn poll_where(listed: impl Fn(&Path) -> bool) {
        poll(&mut lock(&HELD), listed);
    }

    /// Counts the hooks' calls for `path`.
    fn hooked(path: &'static Path) -> Arc<AtomicUsize> {
        let calls = Arc::new(AtomicUsize::new(0));
        let counted = calls.clone();
        when_linked_folder_answers(move |p| {
            if p == path {
                counted.fetch_add(1, Ordering::SeqCst);
            }
        });
        calls
    }

    /// Waits for `n` calls on `hooks`, which run just after the listing ends; then the count.
    fn calls(hooks: &AtomicUsize, n: usize) -> usize {
        let end = Instant::now() + Duration::from_secs(5);
        while hooks.load(Ordering::SeqCst) < n && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
        }
        hooks.load(Ordering::SeqCst)
    }

    fn past_the_wait<T>(found: T) -> T {
        std::thread::sleep(WAIT + Duration::from_millis(300));
        found
    }

    #[test]
    fn the_poll_thread_runs_only_while_a_folder_is_polled_and_a_hook_hears() {
        let entry = |path: &str, polled| {
            let held = Held {
                polled,
                ..Held::default()
            };
            ((PathBuf::from(path), None), held)
        };
        let polling = AtomicBool::new(false);
        let mut held = BTreeMap::new();
        assert!(!starts(&held, true, &polling), "no link");
        held.extend([entry("/a.desktop", false)]);
        assert!(!starts(&held, true, &polling), "a linked file");
        held.extend([entry("/folder", true)]);
        assert!(!starts(&held, false, &polling), "nobody hears");
        assert!(starts(&held, true, &polling));
        assert!(!starts(&held, true, &polling), "one thread");
        assert!(!ends(&held, &polling));
        held.retain(|_, h| !h.polled);
        assert!(ends(&held, &polling), "the folder is gone");
        held.extend([entry("/folder", true)]);
        assert!(starts(&held, true, &polling), "another one starts it again");
    }

    #[test]
    fn a_held_folder_is_skipped_until_it_answers_then_the_hooks_run() {
        static OPEN: AtomicBool = AtomicBool::new(false);
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        let path = Path::new("/reprise-test/linked-held");
        let hooks = hooked(path);
        let held = || {
            CALLS.fetch_add(1, Ordering::SeqCst);
            while !OPEN.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(10));
            }
            7
        };

        let started = Instant::now();
        assert_eq!(list(path, held), None);
        assert!(
            started.elapsed() >= WAIT,
            "the first listing waits {WAIT:?}"
        );
        let again = Instant::now();
        assert_eq!(list(path, held), None);
        assert!(
            again.elapsed() < WAIT / 2,
            "a held folder is skipped at once"
        );
        assert_eq!(
            CALLS.load(Ordering::SeqCst),
            1,
            "a held folder is listed once"
        );

        OPEN.store(true, Ordering::SeqCst);
        settled(path);
        assert_eq!(calls(&hooks, 1), 1, "the hooks run once it answers");
        assert_eq!(list(path, held), Some(7));
    }

    #[test]
    fn a_folder_answering_past_the_wait_every_time_gives_one_rescan_and_stays_listed() {
        let path = Path::new("/reprise-test/linked-slow");
        let hooks = hooked(path);
        assert_eq!(
            list(path, || past_the_wait(9)),
            None,
            "the first walk goes on without it"
        );
        settled(path);
        assert_eq!(calls(&hooks, 1), 1, "its first answer rescans");
        for _ in 0..2 {
            assert_eq!(
                list(path, || past_the_wait(9)),
                Some(9),
                "a later walk takes the last answer"
            );
            settled(path);
        }
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(
            hooks.load(Ordering::SeqCst),
            1,
            "the same answer rescans no more"
        );
    }

    #[test]
    fn a_folder_switching_between_fast_and_slow_keeps_its_answer() {
        let path = Path::new("/reprise-test/linked-switching");
        let hooks = hooked(path);
        assert_eq!(list(path, || 4), Some(4));
        assert_eq!(list(path, || past_the_wait(4)), Some(4));
        settled(path);
        assert_eq!(list(path, || 4), Some(4));
        assert_eq!(
            hooks.load(Ordering::SeqCst),
            0,
            "an unchanged answer rescans nothing"
        );
    }

    #[test]
    fn a_walk_during_another_walks_wait_lists_nothing_and_is_owed_a_rescan() {
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        let path = Path::new("/reprise-test/linked-raced");
        let hooks = hooked(path);
        let job = || {
            CALLS.fetch_add(1, Ordering::SeqCst);
            std::thread::sleep(WAIT / 2);
            5
        };
        let first = std::thread::spawn(move || list(path, job));
        while !(lock(&HELD).iter()).any(|((p, _), h)| p == path && h.out.is_some()) {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(list(path, job), None, "the second walk does not wait");
        assert_eq!(first.join().expect("the first walk"), Some(5));
        assert_eq!(CALLS.load(Ordering::SeqCst), 1, "one listing at a time");
        assert_eq!(calls(&hooks, 1), 1, "the walk that went without it rescans");
    }

    #[test]
    fn a_folder_changed_between_walks_is_listed_again_and_runs_the_hooks() {
        static SHOWN: AtomicU32 = AtomicU32::new(1);
        let path = Path::new("/reprise-test/linked-polled");
        let hooks = hooked(path);
        let job = || SHOWN.load(Ordering::SeqCst);
        assert_eq!(list(path, job), Some(1));
        poll_where(|p| p == path);
        settled(path);
        SHOWN.store(2, Ordering::SeqCst);
        poll_where(|p| p == path);
        settled(path);
        assert_eq!(calls(&hooks, 1), 1, "only the change rescans");
        assert_eq!(list(path, job), Some(2));
    }

    #[test]
    fn a_folder_answering_the_same_is_polled_less_often_until_it_changes() {
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        static SHOWN: AtomicU32 = AtomicU32::new(1);
        let path = Path::new("/reprise-test/linked-quiet");
        let job = || {
            CALLS.fetch_add(1, Ordering::SeqCst);
            SHOWN.load(Ordering::SeqCst)
        };
        let polls = |n: usize| -> Vec<usize> {
            (0..n)
                .map(|_| {
                    poll_where(|p| p == path);
                    settled(path);
                    CALLS.load(Ordering::SeqCst)
                })
                .collect()
        };
        assert_eq!(list(path, job), Some(1));
        assert_eq!(
            polls(8),
            [2, 3, 3, 4, 4, 4, 4, 5],
            "every poll, then every second, then every fourth"
        );
        SHOWN.store(2, Ordering::SeqCst);
        assert_eq!(list(path, job), Some(2), "a walk lists it at once");
        assert_eq!(polls(2), [7, 8], "a change starts the polls over");
    }

    #[test]
    fn a_linked_file_is_not_listed_again_by_the_poll() {
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        let path = Path::new("/reprise-test/linked-file");
        let job = || CALLS.fetch_add(1, Ordering::SeqCst);
        assert_eq!(read_file(path, job), Some(0));
        poll_where(|p| p == path);
        settled(path);
        assert_eq!(CALLS.load(Ordering::SeqCst), 1, "the poll skips it");
        assert_eq!(read_file(path, job), Some(1), "a walk reads it again");
    }

    #[test]
    fn a_link_pointed_elsewhere_is_listed_afresh() {
        let base = tempfile::tempdir().unwrap();
        let link = base.path().join("remote");
        std::os::unix::fs::symlink(base.path().join("hung"), &link).unwrap();
        let hung = || -> u32 {
            loop {
                std::thread::sleep(Duration::from_secs(60));
            }
        };
        assert_eq!(list(&link, hung), None);
        std::fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink(base.path().join("other"), &link).unwrap();
        assert_eq!(list(&link, || 3), Some(3), "the new target is listed");
        assert_eq!(
            (lock(&HELD).keys()).filter(|(p, _)| *p == link).count(),
            1,
            "the old target's answer is dropped"
        );
    }

    #[test]
    fn a_link_no_walk_reaches_keeps_its_one_listing_out_until_it_ends() {
        static OPEN: AtomicBool = AtomicBool::new(false);
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        let dir = Path::new("/reprise-test/linked-unreached");
        let path = dir.join("inner");
        let job = || {
            CALLS.fetch_add(1, Ordering::SeqCst);
            while !OPEN.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(10));
            }
            3
        };
        assert_eq!(list(&path, job), None);
        keep_reached(dir, &[]);
        assert_eq!(listed(&path), Some(true), "kept while its listing is out");
        assert_eq!(list(&path, job), None, "taken up again with no new listing");
        keep_reached(dir, &[]);
        assert_eq!(CALLS.load(Ordering::SeqCst), 1, "one listing at a time");

        OPEN.store(true, Ordering::SeqCst);
        let end = Instant::now() + Duration::from_secs(5);
        while listed(&path).is_some() {
            assert!(Instant::now() < end, "dropped once its listing ends");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn a_link_below_another_waits_a_slice_for_its_first_answer_then_takes_its_last_at_once() {
        let (outer, inner) = (
            Path::new("/reprise-test/linked-outer"),
            Path::new("/reprise-test/linked-outer/inner"),
        );
        let hooks = hooked(inner);
        let job = move || {
            let started = Instant::now();
            let found = list(inner, || past_the_wait(5));
            (found, started.elapsed())
        };
        let (found, waited) = list(outer, job).expect("the outer listing");
        assert_eq!(found, None);
        assert!(
            (BELOW_FIRST..WAIT).contains(&waited),
            "waits {BELOW_FIRST:?} for a first answer, waited {waited:?}"
        );
        settled(inner);
        assert_eq!(calls(&hooks, 1), 1, "its answer rescans");
        let (found, waited) = list(outer, job).expect("the outer listing");
        assert_eq!(found, Some(5));
        assert!(waited < BELOW_FIRST, "takes its last answer at once");
    }

    #[test]
    fn a_link_below_another_answering_at_once_is_in_the_first_listing() {
        let (outer, inner) = (
            Path::new("/reprise-test/linked-healthy"),
            Path::new("/reprise-test/linked-healthy/inner"),
        );
        assert_eq!(list(outer, move || list(inner, || 6)), Some(Some(6)));
    }

    #[test]
    fn a_listing_runs_at_most_eight_threads_below_it_and_waits_a_second_in_all() {
        static OPEN: AtomicBool = AtomicBool::new(false);
        let hung = || {
            while !OPEN.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(10));
            }
            1
        };
        let dir = Path::new("/reprise-test/linked-many");
        let started = Instant::now();
        let found = below_links(|| {
            (0..20)
                .filter_map(|i| read_file(&dir.join(i.to_string()), hung))
                .count()
        });
        let waited = started.elapsed();
        let out = (lock(&HELD).iter())
            .filter(|((p, _), h)| p.starts_with(dir) && h.out.is_some())
            .count();
        OPEN.store(true, Ordering::SeqCst);
        assert_eq!(found, 0);
        assert_eq!(out, BELOW_THREADS, "threads started");
        assert!(
            (BELOW_WAIT..BELOW_WAIT * 2).contains(&waited),
            "waits {BELOW_WAIT:?} in all, waited {waited:?}"
        );
    }

    #[test]
    fn an_answer_before_any_hook_calls_the_first_hook_added_once() {
        let mut hooks = Hooks::default();
        let folder = Path::new("/reprise-test/linked-unheard");
        assert!(hooks.answered(folder).is_empty());
        let hook: Hook = Arc::new(|_| {});
        assert_eq!(hooks.add(hook.clone()).as_deref(), Some(folder));
        assert_eq!(hooks.add(hook), None, "the second hook is owed nothing");
        assert_eq!(hooks.answered(folder).len(), 2);
        assert_eq!(hooks.unheard, None, "an answer with hooks is heard");
    }

    #[test]
    fn a_link_no_walk_reaches_is_forgotten() {
        let dir = Path::new("/reprise-test/linked-forgotten");
        let (kept, gone) = (dir.join("kept"), dir.join("gone"));
        assert_eq!(list(&kept, || 1), Some(1));
        assert_eq!(list(&gone, || 2), Some(2));
        keep_reached(dir, std::slice::from_ref(&kept));
        let held = lock(&HELD);
        assert!(held.keys().any(|(p, _)| *p == kept));
        assert!(!held.keys().any(|(p, _)| *p == gone));
    }
}
