//! Folders and `.desktop` files an applications directory reaches through a link or a mount point,
//! which may stop answering. The walking thread never reads through one: each is listed on a thread
//! of its own, with all that is below it, and waited for up to [`WAIT`]. Past the wait, and at once
//! while an earlier listing of the link is out, the walk takes the link's last answer.
//!
//! No watch goes below a link, as adding one through a mount that stopped answering blocks: the
//! folder is listed again every [`POLL`] instead. A linked file needs no poll: the watch on its own
//! folder tells of the link. An answer no walk took that differs from the last calls the
//! [`when_linked_folder_answers`] hooks, so the host scans again.
use reprisebus::mutex::lock;
use reprisexdg::worker::WAIT;
use std::any::Any;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, Once};
use std::time::Duration;

const POLL: Duration = Duration::from_secs(30);

type Hook = Arc<dyn Fn(&Path) + Send + Sync>;
/// A link and where it points, so a link pointed elsewhere starts afresh.
type Key = (PathBuf, Option<PathBuf>);

#[derive(Default)]
struct Held {
    /// A listing is out; no other starts until it ends.
    out: bool,
    /// Every walk that wants the listing out waits on it.
    waited: bool,
    /// The last answer, a `T` of [`list`].
    last: Option<Box<dyn Any + Send>>,
    /// Runs a listing, for [`poll`]; None for a linked file.
    relist: Option<Arc<dyn Fn() + Send + Sync>>,
}

static HELD: Mutex<BTreeMap<Key, Held>> = Mutex::new(BTreeMap::new());
static ENDED: Condvar = Condvar::new();
static HOOKS: Mutex<Hooks> = Mutex::new(Hooks { hooks: Vec::new(), unheard: None });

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

/// Calls `hook` on another thread each time a linked folder answers with what no walk took, and
/// once for such an answer that came before any hook. Starts the polling.
pub fn when_linked_folder_answers(hook: impl Fn(&Path) + Send + Sync + 'static) {
    static POLLING: Once = Once::new();
    let hook: Hook = Arc::new(hook);
    if let Some(path) = lock(&HOOKS).add(hook.clone()) {
        reprisebus::thread::start("linked-apps", move || hook(&path));
    }
    // Tests call poll themselves.
    if !cfg!(test) {
        POLLING.call_once(|| _ = reprisebus::thread::start("linked-apps-poll", poll_on));
    }
}

/// `job`, the listing of link `path`, if it answers within [`WAIT`], else its last answer. The
/// link's own folder is read on the calling thread. `polled`: [`poll`] lists it again.
pub(super) fn list<T>(
    path: &Path,
    polled: bool,
    job: impl Fn() -> T + Send + Sync + 'static,
) -> Option<T>
where
    T: Clone + PartialEq + Send + 'static,
{
    let key: Key = (path.to_path_buf(), std::fs::read_link(path).ok());
    let mut held = lock(&HELD);
    held.retain(|(p, to), _| p != path || *to == key.1);
    let entry = held.entry(key.clone()).or_default();
    if entry.out {
        entry.waited = false;
        return last(entry);
    }
    let listed = key.clone();
    let run: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
        let found = std::panic::catch_unwind(std::panic::AssertUnwindSafe(&job));
        if found.is_err() {
            log::warn!("apps: listing {} panicked", listed.0.display());
        }
        ended(&listed, found.ok());
    });
    entry.relist = polled.then(|| run.clone());
    if !reprisebus::thread::start("linked-apps", move || run()) {
        return last(entry);
    }
    (entry.out, entry.waited) = (true, true);
    let out = |h: &mut BTreeMap<Key, Held>| h.get(&key).is_some_and(|e| e.out);
    let mut held = (ENDED.wait_timeout_while(held, WAIT, out)).unwrap_or_else(|e| e.into_inner()).0;
    let entry = held.get_mut(&key)?;
    if entry.out {
        entry.waited = false;
        log::warn!(
            "apps: {} did not answer within {WAIT:?}; walks take its last listing until it does",
            path.display()
        );
    }
    last(entry)
}

/// Whether [`poll`] lists `path` again; None if no walk listed it.
#[cfg(test)]
pub(super) fn listed(path: &Path) -> Option<bool> {
    (lock(&HELD).iter()).find_map(|((p, _), h)| (p == path).then_some(h.relist.is_some()))
}

/// Drops what links below `dir` left that a walk of `dir` no longer reached at `reached`.
pub(super) fn keep_reached(dir: &Path, reached: &[PathBuf]) {
    lock(&HELD).retain(|(p, _), _| !p.starts_with(dir) || reached.contains(p));
}

fn last<T: Clone + 'static>(held: &Held) -> Option<T> {
    held.last.as_ref()?.downcast_ref::<T>().cloned()
}

/// A listing of `key` ended with `found`, None if it panicked.
fn ended<T: PartialEq + Send + 'static>(key: &Key, found: Option<T>) {
    let mut held = lock(&HELD);
    let mut missed = false;
    // Gone when the link points elsewhere now or no walk reaches it.
    if let Some(entry) = held.get_mut(key) {
        entry.out = false;
        if let Some(found) = found {
            let before = (entry.last.as_ref()).and_then(|l| l.downcast_ref::<T>());
            missed = !entry.waited && before != Some(&found);
            entry.last = Some(Box::new(found));
        }
    }
    drop(held);
    ENDED.notify_all();
    if missed {
        let hooks = lock(&HOOKS).answered(&key.0);
        for hook in hooks {
            hook(&key.0);
        }
    }
}

fn poll(listed: impl Fn(&Path) -> bool) {
    for (_, entry) in lock(&HELD).iter_mut().filter(|(key, h)| !h.out && listed(&key.0)) {
        if let Some(run) = entry.relist.clone() {
            entry.waited = false;
            entry.out = reprisebus::thread::start("linked-apps", move || run());
        }
    }
}

/// Sleeps while no folder is there to list.
fn poll_on() {
    loop {
        drop(ENDED.wait_while(lock(&HELD), |h| h.values().all(|e| e.relist.is_none())));
        std::thread::sleep(POLL);
        poll(|_| true);
    }
}

#[cfg(test)]
pub(super) fn settled(path: &Path) {
    reprisebus::testbus::until("the listing ends", || {
        !lock(&HELD).iter().any(|((p, _), h)| p == path && h.out)
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisebus::testbus::CEILING;
    use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
    use std::time::Instant;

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
        let end = Instant::now() + CEILING;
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
        assert_eq!(list(path, true, held), None);
        assert!(started.elapsed() >= WAIT, "the first listing waits {WAIT:?}");
        let again = Instant::now();
        assert_eq!(list(path, true, held), None);
        assert!(again.elapsed() < WAIT);
        assert_eq!(CALLS.load(Ordering::SeqCst), 1, "a held folder is listed once");

        OPEN.store(true, Ordering::SeqCst);
        settled(path);
        assert_eq!(calls(&hooks, 1), 1, "the hooks run once it answers");
        assert_eq!(list(path, true, held), Some(7));
    }

    #[test]
    fn a_folder_answering_past_the_wait_every_time_gives_one_rescan_and_stays_listed() {
        let path = Path::new("/reprise-test/linked-slow");
        let hooks = hooked(path);
        assert_eq!(
            list(path, true, || past_the_wait(9)),
            None,
            "the first walk goes on without it"
        );
        settled(path);
        assert_eq!(calls(&hooks, 1), 1, "its first answer rescans");
        for _ in 0..2 {
            assert_eq!(
                list(path, true, || past_the_wait(9)),
                Some(9),
                "a later walk takes the last answer"
            );
            settled(path);
        }
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(hooks.load(Ordering::SeqCst), 1, "the same answer rescans no more");
    }

    #[test]
    fn a_folder_switching_between_fast_and_slow_keeps_its_answer() {
        let path = Path::new("/reprise-test/linked-switching");
        let hooks = hooked(path);
        assert_eq!(list(path, true, || 4), Some(4));
        assert_eq!(list(path, true, || past_the_wait(4)), Some(4));
        settled(path);
        assert_eq!(list(path, true, || 4), Some(4));
        assert_eq!(hooks.load(Ordering::SeqCst), 0, "an unchanged answer rescans nothing");
    }

    #[test]
    fn a_walk_during_another_walks_wait_lists_nothing_and_is_owed_a_rescan() {
        static OPEN: AtomicBool = AtomicBool::new(false);
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        let path = Path::new("/reprise-test/linked-raced");
        let hooks = hooked(path);
        let job = || {
            CALLS.fetch_add(1, Ordering::SeqCst);
            while !OPEN.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(10));
            }
            5
        };
        let first = std::thread::spawn(move || list(path, true, job));
        while !(lock(&HELD).iter()).any(|((p, _), h)| p == path && h.out) {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(list(path, true, job), None, "the second walk does not wait");
        OPEN.store(true, Ordering::SeqCst);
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
        assert_eq!(list(path, true, job), Some(1));
        poll(|p| p == path);
        settled(path);
        SHOWN.store(2, Ordering::SeqCst);
        poll(|p| p == path);
        settled(path);
        assert_eq!(calls(&hooks, 1), 1, "only the change rescans");
        assert_eq!(list(path, true, job), Some(2));
    }

    #[test]
    fn a_linked_file_is_not_listed_again_by_the_poll() {
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        let path = Path::new("/reprise-test/linked-file");
        let job = || CALLS.fetch_add(1, Ordering::SeqCst);
        assert_eq!(list(path, false, job), Some(0));
        poll(|p| p == path);
        settled(path);
        assert_eq!(CALLS.load(Ordering::SeqCst), 1, "the poll skips it");
        assert_eq!(list(path, false, job), Some(1), "a walk reads it again");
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
        assert_eq!(list(&link, true, hung), None);
        std::fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink(base.path().join("other"), &link).unwrap();
        assert_eq!(list(&link, true, || 3), Some(3), "the new target is listed");
        assert_eq!(
            (lock(&HELD).keys()).filter(|(p, _)| *p == link).count(),
            1,
            "the old target's answer is dropped"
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
        assert_eq!(list(&kept, true, || 1), Some(1));
        assert_eq!(list(&gone, true, || 2), Some(2));
        keep_reached(dir, std::slice::from_ref(&kept));
        let held = lock(&HELD);
        assert!(held.keys().any(|(p, _)| *p == kept));
        assert!(!held.keys().any(|(p, _)| *p == gone));
    }
}
