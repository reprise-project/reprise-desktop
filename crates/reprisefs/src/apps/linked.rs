//! Folders and `.desktop` files an applications directory reaches through a link, which may lie on
//! a mount that stops answering or answers slowly. The walking thread never reads through a link:
//! each walk lists the folder, its subfolders and their `.desktop` texts (or reads a linked
//! `.desktop` file) on a thread of its own and waits up to [`WAIT`]. Past it, and at once while an
//! earlier listing of the link is out, the walk takes the link's last answer, so a link holds at
//! most one thread. No watch goes below a link, as adding one through a mount that stopped
//! answering blocks: each folder is listed again every [`POLL`] instead. A linked file is not: the
//! watch on its own folder tells of the link coming, going or pointing elsewhere. An answer no walk
//! took that differs from the last calls the [`when_linked_folder_answers`] hooks so the host scans
//! again.
use reprisebus::mutex::lock;
use reprisexdg::worker::WAIT;
use std::any::Any;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

/// How often a folder below a link is listed again.
const POLL: Duration = Duration::from_secs(10);

type Hook = Arc<dyn Fn(&Path) + Send + Sync>;
/// Runs listing number `n` of a folder on the calling thread, then [`ended`].
type Relist = Arc<dyn Fn(u64) + Send + Sync>;
/// A link and where it points, so a link pointed elsewhere starts afresh.
type Key = (PathBuf, Option<PathBuf>);

#[derive(Default)]
struct Held {
    /// The number of the listing out; no other starts until it ends.
    out: Option<u64>,
    /// The number of the last listing started.
    listings: u64,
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
    /// Listed again every [`POLL`]: a folder below a link.
    polled: bool,
}

static HELD: Mutex<BTreeMap<Key, Held>> = Mutex::new(BTreeMap::new());
/// Notified as a listing ends.
static ENDED: Condvar = Condvar::new();
static HOOKS: Mutex<Vec<Hook>> = Mutex::new(Vec::new());

/// Calls `hook` with the folder, on another thread, each time a linked folder answers with what
/// no walk took.
pub fn when_linked_folder_answers(hook: impl Fn(&Path) + Send + Sync + 'static) {
    lock(&HOOKS).push(Arc::new(hook));
}

/// `job`, the listing of link `path`, if it answers within [`WAIT`]; else, and at once while an
/// earlier listing of `path` is out, its last answer. The link's own folder is read here, so it
/// must not lie below another link.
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
    let mut held = lock(&HELD);
    held.retain(|(p, to), _| p != path || *to == key.1);
    let entry = held.entry(key.clone()).or_default();
    entry.polled = polled;
    if entry.out.is_some() {
        entry.owed = true;
        return last(entry);
    }
    let listed = key.clone();
    entry.relist = Some(Arc::new(move |n| {
        let found = std::panic::catch_unwind(std::panic::AssertUnwindSafe(&job));
        if found.is_err() {
            log::warn!("apps: listing {} panicked", listed.0.display());
        }
        ended(&listed, n, found.ok());
    }));
    let Some(n) = start(&key, entry) else {
        return last(entry);
    };
    entry.waited = Some(n);
    if polled {
        poll_from_now();
    }
    let ours = |h: &mut BTreeMap<Key, Held>| h.get(&key).is_some_and(|e| e.out == Some(n));
    let mut held = (ENDED.wait_timeout_while(held, WAIT, ours))
        .unwrap_or_else(|e| e.into_inner())
        .0;
    let entry = held.get_mut(&key)?;
    if entry.waited == Some(n) {
        entry.waited = None;
    }
    if entry.out == Some(n) {
        if !std::mem::replace(&mut entry.slow, true) {
            log::warn!(
                "apps: {} did not answer within {WAIT:?}; walks take its last listing until it does",
                path.display()
            );
        }
    } else if entry.last_of >= n && std::mem::take(&mut entry.slow) {
        log::info!("apps: {} answers within {WAIT:?} again", path.display());
    }
    last(entry)
}

/// Whether a walk listed `path` through [`list`] or [`read_file`], and whether [`poll`] lists it
/// again; None if not listed.
#[cfg(test)]
pub(super) fn listed(path: &Path) -> Option<bool> {
    (lock(&HELD).iter()).find_map(|((p, _), h)| (p == path).then_some(h.polled))
}

/// Drops what links below `dir` left that a walk of `dir` no longer reached at `reached`.
pub(super) fn keep_reached(dir: &Path, reached: &[PathBuf]) {
    lock(&HELD).retain(|(p, _), _| !p.starts_with(dir) || reached.contains(p));
}

fn last<T: Clone + 'static>(held: &Held) -> Option<T> {
    held.last.as_ref()?.downcast_ref::<T>().cloned()
}

/// Starts the next listing of `key` on a thread; its number, None without a thread.
fn start(key: &Key, entry: &mut Held) -> Option<u64> {
    let relist = entry.relist.clone()?;
    let n = entry.listings + 1;
    let spawned = std::thread::Builder::new()
        .name("linked-apps".into())
        .spawn(move || relist(n));
    if let Err(e) = spawned {
        log::warn!("apps: no thread to list {}: {e}", key.0.display());
        return None;
    }
    entry.listings = n;
    entry.out = Some(n);
    Some(n)
}

/// Listing `n` of `key` ended with `found`, None if it panicked.
fn ended<T: PartialEq + Send + 'static>(key: &Key, n: u64, found: Option<T>) {
    let mut held = lock(&HELD);
    let mut missed = false;
    // Gone when no walk reaches the link any more.
    if let Some(entry) = held.get_mut(key) {
        if entry.out == Some(n) {
            entry.out = None;
        }
        if let Some(found) = found {
            let before = (entry.last.as_ref()).and_then(|l| l.downcast_ref::<T>());
            let changed = before != Some(&found);
            let owed = std::mem::take(&mut entry.owed);
            missed = changed && (owed || entry.waited != Some(n));
            entry.last = Some(Box::new(found));
            entry.last_of = n;
        }
    }
    drop(held);
    ENDED.notify_all();
    if missed {
        log::info!("apps: {} answered", key.0.display());
        let hooks = lock(&HOOKS).clone();
        for hook in hooks {
            hook(&key.0);
        }
    }
}

/// Lists again each folder with no listing out.
fn poll() {
    let mut held = lock(&HELD);
    for (key, entry) in held.iter_mut() {
        if entry.polled && entry.out.is_none() {
            start(key, entry);
        }
    }
}

/// Starts the thread that runs [`poll`] every [`POLL`], once.
fn poll_from_now() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    if cfg!(test) {
        // Tests call poll themselves.
        return;
    }
    STARTED.call_once(|| {
        let spawned = std::thread::Builder::new()
            .name("linked-apps-poll".into())
            .spawn(|| {
                loop {
                    std::thread::sleep(POLL);
                    poll();
                }
            });
        if let Err(e) = spawned {
            log::warn!("apps: linked folders are not listed again: {e}");
        }
    });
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
        poll();
        settled(path);
        SHOWN.store(2, Ordering::SeqCst);
        poll();
        settled(path);
        assert_eq!(calls(&hooks, 1), 1, "only the change rescans");
        assert_eq!(list(path, job), Some(2));
    }

    #[test]
    fn a_linked_file_is_not_listed_again_by_the_poll() {
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        let path = Path::new("/reprise-test/linked-file");
        let job = || CALLS.fetch_add(1, Ordering::SeqCst);
        assert_eq!(read_file(path, job), Some(0));
        poll();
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
