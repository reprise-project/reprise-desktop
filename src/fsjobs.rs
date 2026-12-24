//! File work off the event loop: a job runs on a thread and returns a closure that runs on the
//! loop.

use smithay::reexports::calloop::channel::{self, Event, Sender};
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::compositor::State;
use crate::mutex::lock;
use reprisefs::deadline::Landing;
pub use reprisefs::deadline::{ACTION_DEADLINE, Gate};

pub type OnLoop = Box<dyn FnOnce(&mut State) + Send>;

type Work = Box<dyn FnOnce() -> OnLoop + Send>;

type Waiting = (Work, Option<Wanted>);

/// For a job waiting for a thread; see [`FsJobs::drop_unwanted`].
pub type Wanted = Box<dyn Fn() -> bool + Send>;

/// Per pool. A job on a file system that never answers keeps its thread; past this many, later jobs
/// wait instead of stranding more.
pub const MAX_THREADS: usize = 8;

/// Jobs waiting this long are logged as a file system not answering.
const STALLED: Duration = Duration::from_secs(2);

/// Until the next try at work the system gave no thread for.
const RETRY: Duration = Duration::from_secs(1);

/// How long a start Explorer asked for waits for a thread before it is answered as timed out.
pub const START_WAIT: Duration = Duration::from_secs(20);

// Explorer must hear the time-out before it gives up on the answer.
const _: () = assert!(START_WAIT.as_secs() < reprisebus::tray::LAUNCH_WAIT.as_secs());

/// Without a sender (before `setup`, or when the channel could not join the loop) work runs inline.
#[derive(Default)]
pub struct FsJobs {
    tx: Option<Sender<OnLoop>>,
    /// Listings, rescans, icon reads.
    files: Pool,
    /// Asked for by hand; apart from `files` so neither starves the other.
    actions: Pool,
    /// Starts Explorer asked for and checks of a pin's program.
    starts: Pool,
    /// Starts in a working folder and autostart's restarts, apart from `starts` so a dead mount
    /// leaves Explorer's starts their threads.
    folder_starts: Pool,
    /// Reads of a drop's data, which wait on the dragging program.
    drops: Pool,
    /// Adds of folder watches: every recent file may lie in a folder of one dead mount.
    watches: Pool,
    /// A timer to try the waiting work again is armed.
    retrying: bool,
    /// None for [`crate::dnddrop::READ_TIMEOUT`]; tests shorten it.
    pub drop_wait: Option<Duration>,
    /// None for [`ACTION_DEADLINE`]; tests shorten it.
    pub deadline: Option<Duration>,
    /// None for [`START_WAIT`]; tests shorten it.
    pub start_wait: Option<Duration>,
    #[cfg(test)]
    pub refuse_threads: bool,
}

#[derive(Default)]
struct Pool {
    running: Arc<AtomicUsize>,
    waiting: VecDeque<Waiting>,
    /// When a waiting job last started, or the first began to wait.
    stalled_since: Option<Instant>,
    warned: bool,
}

/// Runs once, after `State::new`.
pub fn setup(state: &mut State) {
    let (tx, rx) = channel::channel::<OnLoop>();
    let joined = state.handle.insert_source(rx, |ev, _, state| {
        if let Event::Msg(run) = ev {
            run_one(run, state);
            state.start_waiting_jobs();
        }
    });
    match joined {
        Ok(_) => state.fsjobs.tx = Some(tx),
        Err(e) => log::warn!(
            "fsjobs: no channel ({}); file work runs on the loop",
            e.error
        ),
    }
}

/// With the turns as they were when the job was `queued`.
fn as_of(queued: crate::activation::Queued, answer: OnLoop) -> OnLoop {
    Box::new(move |state: &mut State| state.as_of(queued, answer))
}

/// Guarded, so a panic leaves later jobs to run.
fn run_one(run: OnLoop, state: &mut State) {
    let ran = crate::crash::guarded(|| run(state));
    if ran.is_err() {
        log::error!("fsjobs: a job panicked");
    }
}

impl FsJobs {
    pub fn deadline(&self) -> Duration {
        self.deadline.unwrap_or(ACTION_DEADLINE)
    }

    pub fn start_wait(&self) -> Duration {
        self.start_wait.unwrap_or(START_WAIT)
    }

    pub fn has_start_thread(&self) -> bool {
        self.starts.running.load(Ordering::Acquire) < MAX_THREADS
    }

    pub fn drop_wait(&self) -> Duration {
        self.drop_wait.unwrap_or(crate::dnddrop::READ_TIMEOUT)
    }

    /// As actions hung on a dead mount do.
    #[cfg(test)]
    pub fn hold_action_threads(&self) {
        self.actions.running.store(MAX_THREADS, Ordering::Release);
    }

    #[cfg(test)]
    pub fn starts_idle(&self) -> bool {
        self.starts.idle()
    }

    #[cfg(test)]
    pub fn starts_waiting(&self) -> usize {
        self.starts.waiting.len()
    }

    #[cfg(test)]
    pub fn folder_starts_idle(&self) -> bool {
        self.folder_starts.idle()
    }

    #[cfg(test)]
    pub fn folder_starts_waiting(&self) -> usize {
        self.folder_starts.waiting.len()
    }

    pub fn drop_unwanted(&mut self) {
        for pool in [&mut self.starts, &mut self.folder_starts, &mut self.drops] {
            (pool.waiting).retain(|(_, wanted)| wanted.as_ref().is_none_or(|w| w()));
            if pool.waiting.is_empty() {
                pool.stalled_since = None;
            }
        }
    }

    /// As starts hung on a dead mount do; let go, the waiting ones run.
    #[cfg(test)]
    pub fn hold_start_threads(&mut self, held: bool) {
        self.hold(starts, held);
    }

    #[cfg(test)]
    pub fn hold_folder_start_threads(&mut self, held: bool) {
        self.hold(folder_starts, held);
    }

    #[cfg(test)]
    pub fn hold_drop_threads(&mut self, held: bool) {
        self.hold(drops, held);
    }

    #[cfg(test)]
    pub fn drops_waiting(&self) -> usize {
        self.drops.waiting.len()
    }

    #[cfg(test)]
    pub fn drops_idle(&self) -> bool {
        self.drops.idle()
    }

    #[cfg(test)]
    fn hold(&mut self, pool: fn(&mut FsJobs) -> &mut Pool, held: bool) {
        let running = if held { MAX_THREADS } else { 0 };
        pool(self).running.store(running, Ordering::Release);
        if !held {
            self.start_waiting(Instant::now());
        }
    }

    /// For a worker of its own that hands results to the loop.
    pub fn sender(&self) -> Option<Sender<OnLoop>> {
        self.tx.clone()
    }

    /// Past [`MAX_THREADS`], for work no mount can hold. False when the work is lost.
    fn spawn_now(&self, tx: Sender<OnLoop>, work: Work) -> bool {
        thread(tx, work, None).is_ok()
    }

    /// False when the system gave no thread; the work waits on.
    fn start_waiting(&mut self, now: Instant) -> bool {
        let Some(tx) = self.tx.clone() else {
            return true;
        };
        #[cfg(test)]
        if self.refuse_threads {
            return false;
        }
        [
            (&mut self.files, "file jobs"),
            (&mut self.actions, "file actions"),
            (&mut self.starts, "program starts"),
            (&mut self.folder_starts, "folder starts"),
            (&mut self.drops, "drop reads"),
            (&mut self.watches, "folder watches"),
        ]
        .into_iter()
        .fold(true, |all, (pool, what)| {
            pool.start_waiting(&tx, what, now) && all
        })
    }
}

fn files(jobs: &mut FsJobs) -> &mut Pool {
    &mut jobs.files
}

fn actions(jobs: &mut FsJobs) -> &mut Pool {
    &mut jobs.actions
}

fn starts(jobs: &mut FsJobs) -> &mut Pool {
    &mut jobs.starts
}

fn folder_starts(jobs: &mut FsJobs) -> &mut Pool {
    &mut jobs.folder_starts
}

fn drops(jobs: &mut FsJobs) -> &mut Pool {
    &mut jobs.drops
}

fn watches(jobs: &mut FsJobs) -> &mut Pool {
    &mut jobs.watches
}

impl Pool {
    #[cfg(test)]
    fn idle(&self) -> bool {
        self.running.load(Ordering::Acquire) == 0 && self.waiting.is_empty()
    }

    #[cfg(test)]
    fn spawn(&mut self, tx: Sender<OnLoop>, work: Work, now: Instant) -> bool {
        self.spawn_wanted(tx, work, None, now).is_ok()
    }

    /// Behind the work that waits already. A queued `work` waits only while `wanted` says so. Both
    /// come back when the system gives no thread.
    fn spawn_wanted(
        &mut self,
        tx: Sender<OnLoop>,
        work: Work,
        wanted: Option<Wanted>,
        now: Instant,
    ) -> Result<(), Waiting> {
        if self.running.load(Ordering::Acquire) >= MAX_THREADS || !self.waiting.is_empty() {
            self.stalled_since.get_or_insert(now);
            self.waiting.push_back((work, wanted));
            return Ok(());
        }
        self.run(tx, (work, wanted))
    }

    fn run(&self, tx: Sender<OnLoop>, (work, wanted): Waiting) -> Result<(), Waiting> {
        self.running.fetch_add(1, Ordering::AcqRel);
        thread(tx, work, Some(Arc::clone(&self.running))).map_err(|work| {
            self.running.fetch_sub(1, Ordering::AcqRel);
            (work, wanted)
        })
    }

    fn start_waiting(&mut self, tx: &Sender<OnLoop>, what: &str, now: Instant) -> bool {
        let mut started = false;
        let mut refused = false;
        while self.running.load(Ordering::Acquire) < MAX_THREADS {
            let Some((work, wanted)) = self.waiting.pop_front() else {
                break;
            };
            if wanted.as_ref().is_some_and(|w| !w()) {
                continue;
            }
            if let Err(back) = self.run(tx.clone(), (work, wanted)) {
                self.waiting.push_front(back);
                refused = true;
                break;
            }
            started = true;
        }
        if self.waiting.is_empty() {
            self.stalled_since = None;
            if self.warned {
                log::info!("fsjobs: the waiting {what} have started");
                self.warned = false;
            }
        } else if started {
            self.stalled_since = Some(now);
        }
        !refused
    }

    /// Returns how long until the next check, None when none wait or the stall was logged.
    fn check(&mut self, now: Instant, what: &str) -> Option<Duration> {
        let since = self.stalled_since?;
        if self.warned {
            return None;
        }
        let waited = now.saturating_duration_since(since);
        if waited < STALLED {
            return Some(STALLED - waited);
        }
        log::warn!(
            "fsjobs: {what} have waited {STALLED:?} for one of {MAX_THREADS} threads (a file \
             system not answering?)"
        );
        self.warned = true;
        None
    }
}

/// The caller counts `running` up; the thread counts it down. The work comes back when the thread
/// fails to spawn.
fn thread(tx: Sender<OnLoop>, work: Work, running: Option<Arc<AtomicUsize>>) -> Result<(), Work> {
    // Outside the closure, which a failed spawn drops.
    let kept = Arc::new(Mutex::new(Some(work)));
    let taken = Arc::clone(&kept);
    let spawned = std::thread::Builder::new()
        .name("fsjobs".into())
        .spawn(move || {
            let Some(work) = lock(&taken).take() else {
                return;
            };
            let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work))
                .unwrap_or_else(|_| Box::new(|_| log::error!("fsjobs: a job panicked")));
            // Before the send, so the loop finds the thread free when the result arrives.
            if let Some(running) = running {
                running.fetch_sub(1, Ordering::AcqRel);
            }
            let _ = tx.send(done);
        });
    let Err(e) = spawned else {
        return Ok(());
    };
    log::warn!("fsjobs: cannot spawn a thread: {e}");
    match lock(&kept).take() {
        Some(work) => Err(work),
        None => Ok(()),
    }
}

/// After this a newer read may start.
pub const STUCK: Duration = Duration::from_secs(1);

/// Stuck ones included.
pub const MAX_READS: usize = 3;

/// Re-reads of one thing, each carrying what it reads (`T`): one at a time, or up to [`MAX_READS`]
/// while the running ones are stuck past [`STUCK`].
pub struct Reads<T = ()> {
    next: u64,
    /// Id, start and what it reads.
    running: Vec<(u64, Instant, T)>,
    landed: u64,
}

impl<T> Default for Reads<T> {
    fn default() -> Self {
        Reads {
            next: 0,
            running: Vec::new(),
            landed: 0,
        }
    }
}

impl<T> Reads<T> {
    /// The new read's id, or None while one runs fresh or [`MAX_READS`] are in flight.
    pub fn start(&mut self, now: Instant, what: T) -> Option<u64> {
        let fresh =
            (self.running.iter()).any(|(_, t, _)| now.saturating_duration_since(*t) < STUCK);
        if fresh || self.running.len() >= MAX_READS {
            return None;
        }
        self.next += 1;
        self.running.push((self.next, now, what));
        Some(self.next)
    }

    /// None while [`MAX_READS`] are in flight.
    pub fn retry_in(&self, now: Instant) -> Option<Duration> {
        if self.running.len() >= MAX_READS {
            return None;
        }
        let Some(newest) = self.running.iter().map(|(_, t, _)| *t).max() else {
            return Some(Duration::ZERO);
        };
        Some(STUCK.saturating_sub(now.saturating_duration_since(newest)))
    }

    /// With each, whether it is stuck.
    pub fn in_flight(&self, now: Instant) -> impl Iterator<Item = (bool, &T)> {
        (self.running.iter()).map(move |(_, t, w)| (now.saturating_duration_since(*t) >= STUCK, w))
    }

    pub fn reading_mut(&mut self, id: u64) -> Option<&mut T> {
        (self.running.iter_mut()).find_map(|(i, _, w)| (*i == id).then_some(w))
    }

    /// False when a newer read landed first: the answer is stale.
    pub fn land(&mut self, id: u64) -> bool {
        self.running.retain(|(i, _, _)| *i != id);
        let current = id > self.landed;
        self.landed = self.landed.max(id);
        current
    }
}

#[derive(Clone)]
pub struct Action {
    /// The error box's.
    pub title: String,
    /// For an action that changes files: refreshes the view when a change already started lands
    /// past the deadline.
    pub late: Option<fn(&mut State)>,
    /// Told whether the work had passed [`Gate::change`].
    pub gave_up: Option<fn(&mut State, bool)>,
}

impl Action {
    /// A late answer is dropped.
    pub fn reads(title: impl Into<String>) -> Action {
        Action {
            title: title.into(),
            late: None,
            gave_up: None,
        }
    }

    /// Its work changes files only after [`Gate::change`].
    pub fn changes(title: impl Into<String>, late: fn(&mut State)) -> Action {
        Action {
            title: title.into(),
            late: Some(late),
            gave_up: None,
        }
    }

    pub fn on_give_up(self, gave_up: fn(&mut State, bool)) -> Action {
        Action {
            gave_up: Some(gave_up),
            ..self
        }
    }

    /// `changing`: the work had passed [`Gate::change`].
    pub fn not_responding(&self, changing: bool) -> String {
        reprisefs::deadline::not_responding(self.late.is_some(), changing)
    }
}

/// Skips `work` when the action gave up while it waited; past the deadline drops the answer, or
/// runs `late` in its place.
fn gated<W>(gate: Gate, late: Option<fn(&mut State)>, work: W) -> Work
where
    W: FnOnce(&Gate) -> OnLoop + Send + 'static,
{
    Box::new(move || {
        if gate.given_up() {
            return Box::new(|_| {});
        }
        let done = work(&gate);
        match (gate.land(), late) {
            (Landing::Landed, _) => done,
            (Landing::Refresh, Some(late)) => {
                log::info!("fsjobs: a file action landed past its deadline; refreshing");
                Box::new(late)
            }
            _ => {
                log::info!("fsjobs: a file action answered past its deadline; dropped");
                Box::new(|_| {})
            }
        }
    })
}

impl State {
    /// The answer runs on the loop as of the turn count now. Work the system gives no thread for
    /// waits for one.
    pub fn spawn_fs_job<W>(&mut self, work: W)
    where
        W: FnOnce() -> OnLoop + Send + 'static,
    {
        self.spawn_kept(files, "file jobs", work);
    }

    /// For a start Explorer asked for; it waits for a thread only while `wanted` says so.
    pub fn spawn_start_job<W>(&mut self, work: W, wanted: Wanted) -> bool
    where
        W: FnOnce() -> OnLoop + Send + 'static,
    {
        self.spawn_on(starts, "program starts", work, Some(wanted))
    }

    /// For a start in a working folder or an autostart restart.
    pub fn spawn_folder_start_job<W>(&mut self, work: W, wanted: Wanted) -> bool
    where
        W: FnOnce() -> OnLoop + Send + 'static,
    {
        self.spawn_on(folder_starts, "folder starts", work, Some(wanted))
    }

    /// For adding a folder watch.
    pub fn spawn_watch_job<W>(&mut self, work: W)
    where
        W: FnOnce() -> OnLoop + Send + 'static,
    {
        self.spawn_kept(watches, "folder watches", work);
    }

    /// For reading a drop's data.
    pub fn spawn_drop_job<W>(&mut self, work: W, wanted: Option<Wanted>) -> bool
    where
        W: FnOnce() -> OnLoop + Send + 'static,
    {
        self.spawn_on(drops, "drop reads", work, wanted)
    }

    /// False when the system gives no thread and the work is dropped.
    fn spawn_on<W>(
        &mut self,
        pool: fn(&mut FsJobs) -> &mut Pool,
        what: &'static str,
        work: W,
        wanted: Option<Wanted>,
    ) -> bool
    where
        W: FnOnce() -> OnLoop + Send + 'static,
    {
        self.spawn_or_back(pool, what, work, wanted).is_ok()
    }

    fn spawn_kept<W>(&mut self, pool: fn(&mut FsJobs) -> &mut Pool, what: &'static str, work: W)
    where
        W: FnOnce() -> OnLoop + Send + 'static,
    {
        if let Err(back) = self.spawn_or_back(pool, what, work, None) {
            pool(&mut self.fsjobs).waiting.push_back(back);
            self.retry_jobs();
        }
    }

    fn spawn_or_back<W>(
        &mut self,
        pool: fn(&mut FsJobs) -> &mut Pool,
        what: &'static str,
        work: W,
        wanted: Option<Wanted>,
    ) -> Result<(), Waiting>
    where
        W: FnOnce() -> OnLoop + Send + 'static,
    {
        let queued = self.turns.queued();
        let work = move || as_of(queued, work());
        let Some(tx) = self.fsjobs.tx.clone() else {
            work()(self);
            return Ok(());
        };
        self.spawn_pooled(pool, what, tx, Box::new(work), wanted)
    }

    fn start_waiting_jobs(&mut self) {
        if !self.fsjobs.start_waiting(Instant::now()) {
            self.retry_jobs();
        }
    }

    fn retry_jobs(&mut self) {
        if std::mem::replace(&mut self.fsjobs.retrying, true) {
            return;
        }
        let armed = self
            .handle
            .insert_source(Timer::from_duration(RETRY), |_, _, state| {
                state.fsjobs.retrying = false;
                state.start_waiting_jobs();
                TimeoutAction::Drop
            });
        if let Err(e) = armed {
            self.fsjobs.retrying = false;
            log::warn!("fsjobs: no timer to try again: {}", e.error);
        }
    }

    /// For an action asked for by hand: past [`ACTION_DEADLINE`] an error box says the location is
    /// not responding and the answer is dropped.
    pub fn spawn_fs_action<W>(&mut self, action: Action, work: W) -> bool
    where
        W: FnOnce(&Gate) -> OnLoop + Send + 'static,
    {
        let queued = self.turns.queued();
        let work = move |gate: &Gate| as_of(queued, work(gate));
        let Some(tx) = self.fsjobs.tx.clone() else {
            work(&Gate::default())(self);
            return true;
        };
        let gate = Gate::default();
        let deadline = self.fsjobs.deadline();
        let timer = Timer::from_duration(deadline);
        let watch = gate.clone();
        let timed = action.clone();
        let armed = self.handle.insert_source(timer, move |_, _, state| {
            if let Some(changing) = watch.give_up() {
                log::warn!("fsjobs: {} gave up after {deadline:?}", timed.title);
                let text = timed.not_responding(changing);
                state.open_dialog(crate::dialog::Dialog::error(&timed.title, text));
                if let Some(gave_up) = timed.gave_up {
                    gave_up(state, changing);
                }
            }
            TimeoutAction::Drop
        });
        let armed = match armed {
            Ok(token) => Some(token),
            Err(e) => {
                log::warn!("fsjobs: no deadline for {}: {}", action.title, e.error);
                None
            }
        };
        let work = gated(gate, action.late, work);
        let spawned = (self.spawn_pooled(actions, "file actions", tx, work, None)).is_ok();
        // The caller ends what it began when the spawn fails; a give-up would do it again.
        if !spawned && let Some(token) = armed {
            self.handle.remove(token);
        }
        spawned
    }

    /// The first job to wait starts a timer that checks the pool until its jobs start or the stall
    /// is logged.
    fn spawn_pooled(
        &mut self,
        pool: fn(&mut FsJobs) -> &mut Pool,
        what: &'static str,
        tx: Sender<OnLoop>,
        work: Work,
        wanted: Option<Wanted>,
    ) -> Result<(), Waiting> {
        #[cfg(test)]
        if self.fsjobs.refuse_threads {
            return Err((work, wanted));
        }
        let waited = pool(&mut self.fsjobs).stalled_since.is_some();
        let spawned = pool(&mut self.fsjobs).spawn_wanted(tx, work, wanted, Instant::now());
        if waited || pool(&mut self.fsjobs).stalled_since.is_none() {
            return spawned;
        }
        let watch =
            self.handle.insert_source(
                Timer::from_duration(STALLED),
                move |_, _, state| match pool(&mut state.fsjobs).check(Instant::now(), what) {
                    Some(left) => TimeoutAction::ToDuration(left),
                    None => TimeoutAction::Drop,
                },
            );
        if let Err(e) = watch {
            log::warn!("fsjobs: no stall check for {what}: {}", e.error);
        }
        spawned
    }

    /// For work no mount can hold up (painting art, bus calls, the one path a launch starts): it
    /// never waits behind stuck file jobs.
    pub fn spawn_job<W>(&mut self, work: W) -> bool
    where
        W: FnOnce() -> OnLoop + Send + 'static,
    {
        let queued = self.turns.queued();
        let work = move || as_of(queued, work());
        let Some(tx) = self.fsjobs.tx.clone() else {
            // On a thread a panic would end only the job.
            match crate::crash::guarded(work) {
                Ok(done) => run_one(done, self),
                Err(_) => log::error!("fsjobs: a job panicked"),
            }
            return true;
        };
        #[cfg(test)]
        if self.fsjobs.refuse_threads {
            return false;
        }
        self.fsjobs.spawn_now(tx, Box::new(work))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisebus::testbus::until;
    use std::sync::atomic::AtomicBool;

    /// Opening it to read blocks until a writer opens it, as a call into a dead mount blocks.
    fn fifo(name: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("reprise-fsjobs-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("hang");
        let c = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
        // SAFETY: `c` is a valid NUL-terminated path for the call's duration.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        path
    }

    #[test]
    fn a_job_run_on_the_loop_for_want_of_the_channel_may_panic() {
        let mut h = crate::harness::Harness::new();
        assert!(h.state.fsjobs.tx.is_none());
        assert!(h.state.spawn_job(|| panic!("a bug")));
        let ran = Arc::new(AtomicBool::new(false));
        let set = Arc::clone(&ran);
        h.state
            .spawn_job(move || Box::new(move |_: &mut State| set.store(true, Ordering::Release)));
        assert!(ran.load(Ordering::Acquire));
    }

    #[test]
    fn a_job_answer_that_panics_leaves_later_launches_stamped_at_the_current_count() {
        let mut h = crate::harness::Harness::new();
        h.state
            .spawn_job(|| Box::new(|_: &mut State| panic!("a bug")));
        h.state.turns.input_to(None);
        assert_eq!(h.state.new_launch().turns, h.state.turns.count());
    }

    #[test]
    fn work_the_system_gave_no_thread_runs_in_the_order_it_was_asked_for() {
        let mut h = crate::harness::Harness::new();
        setup(&mut h.state);
        // One thread is left, so the jobs run one after the other.
        (h.state.fsjobs.files.running).store(MAX_THREADS - 1, Ordering::Release);
        let ran = Arc::new(Mutex::new(Vec::new()));
        for (job, refused) in [("add", true), ("clear", true), ("add again", false)] {
            h.state.fsjobs.refuse_threads = refused;
            let ran = Arc::clone(&ran);
            h.state.spawn_fs_job(move || {
                lock(&ran).push(job);
                Box::new(|_| {})
            });
        }
        h.until("all three", |_| lock(&ran).len() == 3);
        assert_eq!(*lock(&ran), ["add", "clear", "add again"]);
    }

    #[test]
    fn hung_jobs_hold_at_most_max_threads_and_later_ones_wait() {
        use std::os::unix::fs::OpenOptionsExt;
        let hang = fifo("cap");
        let (tx, _rx) = channel::channel::<OnLoop>();
        let mut jobs = FsJobs {
            tx: Some(tx.clone()),
            ..Default::default()
        };
        for _ in 0..MAX_THREADS + 3 {
            let path = hang.clone();
            let work: Work = Box::new(move || {
                let _ = std::fs::read(&path);
                Box::new(|_| {})
            });
            assert!(jobs.files.spawn(tx.clone(), work, Instant::now()));
        }
        let running = Arc::clone(&jobs.files.running);
        until("the threads to start", || {
            running.load(Ordering::Acquire) == MAX_THREADS
        });
        assert_eq!(jobs.files.waiting.len(), 3, "jobs past the cap wait");
        assert_eq!(
            jobs.files.check(Instant::now() + STALLED, "file jobs"),
            None
        );
        assert!(jobs.files.warned);
        jobs.start_waiting(Instant::now());
        assert_eq!(jobs.files.waiting.len(), 3, "no thread came back");

        // Opening and closing the pipe answers each blocked read with an empty file.
        let stop = Arc::new(AtomicBool::new(false));
        let (feed, halt) = (hang.clone(), Arc::clone(&stop));
        let writer = std::thread::spawn(move || {
            while !halt.load(Ordering::Acquire) {
                let _ = std::fs::OpenOptions::new()
                    .write(true)
                    .custom_flags(libc::O_NONBLOCK)
                    .open(&feed);
                std::thread::sleep(Duration::from_millis(2));
            }
        });
        let end = Instant::now() + Duration::from_secs(5);
        while !(jobs.files.waiting.is_empty() && running.load(Ordering::Acquire) == 0) {
            assert!(Instant::now() < end, "timed out waiting for the jobs");
            jobs.start_waiting(Instant::now());
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!jobs.files.warned, "the wait is over");
        stop.store(true, Ordering::Release);
        writer.join().unwrap();
        let _ = std::fs::remove_dir_all(hang.parent().unwrap());
    }

    #[test]
    fn jobs_waiting_past_the_cap_warn_only_once_no_thread_has_come_back_for_stalled() {
        let (tx, _rx) = channel::channel::<OnLoop>();
        let mut jobs = FsJobs {
            tx: Some(tx.clone()),
            ..Default::default()
        };
        let running = Arc::clone(&jobs.files.running);
        running.store(MAX_THREADS, Ordering::Release);
        let t0 = Instant::now();
        let release = Arc::new(AtomicBool::new(false));
        let quick = || -> Work {
            let release = Arc::clone(&release);
            Box::new(move || {
                while !release.load(Ordering::Acquire) {
                    std::thread::sleep(Duration::from_millis(2));
                }
                Box::new(|_| {})
            })
        };
        for _ in 0..2 {
            assert!(jobs.files.spawn(tx.clone(), quick(), t0));
        }
        assert_eq!(jobs.files.waiting.len(), 2);
        assert!(!jobs.files.warned, "a burst past the cap is not a stall");
        let second = Duration::from_secs(1);
        assert_eq!(
            jobs.files.check(t0 + second, "file jobs"),
            Some(STALLED - second)
        );

        running.fetch_sub(1, Ordering::AcqRel);
        jobs.files.start_waiting(&tx, "file jobs", t0 + second);
        assert_eq!(jobs.files.waiting.len(), 1);
        assert_eq!(
            jobs.files.check(t0 + STALLED, "file jobs"),
            Some(second),
            "a thread coming back restarts the wait"
        );
        assert!(!jobs.files.warned);
        assert_eq!(jobs.files.check(t0 + second + STALLED, "file jobs"), None);
        assert!(jobs.files.warned, "no thread came back for {STALLED:?}");

        release.store(true, Ordering::Release);
        until("the started job to end", || {
            running.load(Ordering::Acquire) == MAX_THREADS - 1
        });
        jobs.files.start_waiting(&tx, "file jobs", t0 + STALLED * 2);
        assert!(jobs.files.waiting.is_empty());
        assert!(!jobs.files.warned, "the waiting jobs have started");
        assert_eq!(jobs.files.check(t0 + STALLED * 9, "file jobs"), None);
        until("the last job to end", || {
            running.load(Ordering::Acquire) == MAX_THREADS - 1
        });
        assert!(!jobs.files.warned);
    }

    #[test]
    fn work_that_opens_no_file_starts_while_file_jobs_are_stuck() {
        use std::os::unix::fs::OpenOptionsExt;
        let hang = fifo("now");
        let (tx, _rx) = channel::channel::<OnLoop>();
        let mut jobs = FsJobs {
            tx: Some(tx.clone()),
            ..Default::default()
        };
        for _ in 0..MAX_THREADS + 1 {
            let path = hang.clone();
            let work: Work = Box::new(move || {
                let _ = std::fs::read(&path);
                Box::new(|_| {})
            });
            assert!(jobs.files.spawn(tx.clone(), work, Instant::now()));
        }
        let running = Arc::clone(&jobs.files.running);
        until("the threads to start", || {
            running.load(Ordering::Acquire) == MAX_THREADS
        });
        let painted = Arc::new(AtomicBool::new(false));
        let done = Arc::clone(&painted);
        let paint: Work = Box::new(move || {
            done.store(true, Ordering::Release);
            Box::new(|_| {})
        });
        assert!(jobs.spawn_now(tx.clone(), paint));
        until("the work to run", || painted.load(Ordering::Acquire));
        assert_eq!(jobs.files.waiting.len(), 1, "only the file job waits");
        // Answers the blocked reads, so their threads end.
        while running.load(Ordering::Acquire) > 0 {
            let _ = std::fs::OpenOptions::new()
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&hang);
            std::thread::sleep(Duration::from_millis(2));
        }
        let _ = std::fs::remove_dir_all(hang.parent().unwrap());
    }

    #[test]
    fn a_stuck_read_lets_a_newer_one_start_up_to_max_reads() {
        let t0 = Instant::now();
        let mut r = Reads::default();
        let a = r.start(t0, ()).unwrap();
        assert_eq!(
            r.start(t0 + STUCK / 2, ()),
            None,
            "the first read runs fresh"
        );
        assert_eq!(r.retry_in(t0 + STUCK / 2), Some(STUCK / 2));
        let b = r.start(t0 + STUCK, ()).expect("the first read is stuck");
        assert_eq!(r.start(t0 + STUCK, ()), None, "the second read runs fresh");
        let c = r.start(t0 + STUCK * 2, ()).unwrap();
        assert_eq!(
            r.start(t0 + STUCK * 9, ()),
            None,
            "{MAX_READS} reads in flight"
        );
        assert_eq!(r.retry_in(t0 + STUCK * 9), None);
        assert!(r.land(b), "the newest landing read is current");
        assert!(
            !r.land(a),
            "an older read landing after a newer one is stale"
        );
        assert!(r.start(t0 + STUCK * 9, ()).is_some(), "a slot came back");
        assert!(r.land(c));
    }
    /// Each open answers a read blocked on it.
    fn answer(hang: &std::path::Path, mut done: impl FnMut() -> bool) {
        use std::os::unix::fs::OpenOptionsExt;
        let end = Instant::now() + Duration::from_secs(5);
        while !done() {
            assert!(Instant::now() < end, "timed out answering the reads");
            let _ = std::fs::OpenOptions::new()
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(hang);
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn an_action_answered_past_its_deadline_changes_nothing() {
        let hang = fifo("late");
        let made = hang.with_file_name("New Folder");
        let (tx, _rx) = channel::channel::<OnLoop>();
        let mut jobs = FsJobs {
            tx: Some(tx.clone()),
            ..Default::default()
        };
        let gate = Gate::default();
        let entered = Arc::new(AtomicBool::new(false));
        let (path, dir, inside) = (hang.clone(), made.clone(), Arc::clone(&entered));
        let work = gated(gate.clone(), Some(|_| {}), move |gate: &Gate| -> OnLoop {
            inside.store(true, Ordering::Release);
            let _ = std::fs::read(&path);
            if gate.change(dir.parent().unwrap()) {
                std::fs::create_dir(&dir).unwrap();
            }
            Box::new(|_| {})
        });
        assert!(jobs.actions.spawn(tx, work, Instant::now()));
        let running = Arc::clone(&jobs.actions.running);
        until("the action to start", || entered.load(Ordering::Acquire));
        assert_eq!(gate.give_up(), Some(false), "no change had started");
        answer(&hang, || running.load(Ordering::Acquire) == 0);
        assert!(!made.exists(), "the folder is not made after the give-up");
        let _ = std::fs::remove_dir_all(hang.parent().unwrap());
    }

    #[test]
    fn actions_start_while_file_jobs_are_stuck_and_wait_only_for_actions() {
        let hang = fifo("pools");
        let (tx, _rx) = channel::channel::<OnLoop>();
        let mut jobs = FsJobs {
            tx: Some(tx.clone()),
            ..Default::default()
        };
        let stuck = |path: std::path::PathBuf| -> Work {
            Box::new(move || {
                let _ = std::fs::read(&path);
                Box::new(|_| {})
            })
        };
        for _ in 0..MAX_THREADS {
            assert!(
                jobs.files
                    .spawn(tx.clone(), stuck(hang.clone()), Instant::now())
            );
        }
        let files = Arc::clone(&jobs.files.running);
        until("the file jobs to start", || {
            files.load(Ordering::Acquire) == MAX_THREADS
        });
        let ran = Arc::new(AtomicBool::new(false));
        let done = Arc::clone(&ran);
        let action = gated(Gate::default(), None, move |_: &Gate| -> OnLoop {
            done.store(true, Ordering::Release);
            Box::new(|_| {})
        });
        assert!(jobs.actions.spawn(tx.clone(), action, Instant::now()));
        until("the action to run", || ran.load(Ordering::Acquire));
        let actions = Arc::clone(&jobs.actions.running);
        until("the action to end", || actions.load(Ordering::Acquire) == 0);

        for _ in 0..MAX_THREADS + 1 {
            let work = gated(Gate::default(), None, {
                let path = hang.clone();
                move |_: &Gate| -> OnLoop {
                    let _ = std::fs::read(&path);
                    Box::new(|_| {})
                }
            });
            assert!(jobs.actions.spawn(tx.clone(), work, Instant::now()));
        }
        assert_eq!(jobs.actions.waiting.len(), 1, "a ninth stuck action waits");
        answer(&hang, || {
            jobs.start_waiting(Instant::now());
            jobs.actions.waiting.is_empty()
                && actions.load(Ordering::Acquire) == 0
                && files.load(Ordering::Acquire) == 0
        });
        let _ = std::fs::remove_dir_all(hang.parent().unwrap());
    }
}
