//! File work off the event loop: `spawn` runs the work on a thread and hands the
//! closure it returns back to the loop over a channel, where it runs with the state.

use smithay::reexports::calloop::channel::{self, Event, Sender};
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crate::compositor::State;
use reprisefs::deadline::Landing;
pub use reprisefs::deadline::{ACTION_DEADLINE, Gate};

pub type OnLoop = Box<dyn FnOnce(&mut State) + Send>;

type Work = Box<dyn FnOnce() -> OnLoop + Send>;

/// Whether a job waiting for a thread is still wanted ([`FsJobs::drop_unwanted`]).
pub type Wanted = Box<dyn Fn() -> bool + Send>;

/// Job threads running at once per pool. A job on a file system that never answers keeps its
/// thread; past this many, later jobs wait for a thread to come back instead of stranding more.
pub const MAX_THREADS: usize = 8;

/// Jobs waiting this long with no thread coming back are logged as a file system not answering.
const STALLED: Duration = Duration::from_secs(2);

/// How long a program start Explorer asked for waits for a thread before it is answered as timed
/// out and dropped.
pub const START_WAIT: Duration = Duration::from_secs(20);

// Explorer must hear the time-out before it gives up on the answer.
const _: () = assert!(START_WAIT.as_secs() < reprisebus::tray::LAUNCH_WAIT.as_secs());

/// The loop's end of the jobs' channel. No sender until `setup`, or when the
/// channel could not join the loop: `spawn` then runs the work inline.
#[derive(Default)]
pub struct FsJobs {
    tx: Option<Sender<OnLoop>>,
    /// Background file work: listings, rescans, icon reads.
    files: Pool,
    /// Actions asked for by hand, apart from `files` so neither starves the other.
    actions: Pool,
    /// Starts Explorer asked for and checks of a pin's program, which wait on the program's and its
    /// folder's mount.
    starts: Pool,
    /// Starts in a working folder ([`State::spawn_in_folder`]) and autostart's restarts, apart
    /// from `starts` so a folder on a mount that does not answer leaves Explorer's starts their
    /// threads.
    folder_starts: Pool,
    /// Reads of a drop's data, which wait on the dragging program for up to
    /// [`crate::dnddrop::READ_TIMEOUT`] or a staged drop's longer wait.
    drops: Pool,
    /// How long a drop on a field waits for a thread before it is refused; None for
    /// [`crate::dnddrop::READ_TIMEOUT`]. Tests shorten it.
    pub drop_wait: Option<Duration>,
    /// How long an action or a drop waits before it gives up; None for [`ACTION_DEADLINE`].
    /// Tests shorten it.
    pub deadline: Option<Duration>,
    /// [`START_WAIT`] when None. Tests shorten it.
    pub start_wait: Option<Duration>,
    /// Every thread fails to spawn, as when the process is out of threads.
    #[cfg(test)]
    pub refuse_threads: bool,
}

/// Threads of one kind of job, at most [`MAX_THREADS`] at once.
#[derive(Default)]
struct Pool {
    /// Job threads not yet finished, counted down by each thread as it ends.
    running: Arc<AtomicUsize>,
    /// Jobs waiting for a thread while [`MAX_THREADS`] are running.
    waiting: VecDeque<(Work, Option<Wanted>)>,
    /// When a waiting job last started, or the first began to wait; None while none wait.
    stalled_since: Option<Instant>,
    /// The stall was logged; cleared once the waiting jobs have started.
    warned: bool,
}

/// Join the jobs' channel to the loop. Runs once, after `State::new`.
pub fn setup(state: &mut State) {
    let (tx, rx) = channel::channel::<OnLoop>();
    let joined = state.handle.insert_source(rx, |ev, _, state| {
        if let Event::Msg(run) = ev {
            run_one(run, state);
            state.fsjobs.start_waiting(Instant::now());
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

/// `answer` run as of the turns when its job was `queued` ([`State::as_of`]).
fn as_of(queued: crate::activation::Queued, answer: OnLoop) -> OnLoop {
    Box::new(move |state: &mut State| state.as_of(queued, answer))
}

/// Run one finished job under a guard, so a panic leaves later jobs to run.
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

    /// Whether a start job would run at once.
    pub fn has_start_thread(&self) -> bool {
        self.starts.running.load(Ordering::Acquire) < MAX_THREADS
    }

    pub fn drop_wait(&self) -> Duration {
        self.drop_wait.unwrap_or(crate::dnddrop::READ_TIMEOUT)
    }

    /// Takes every action thread, as actions hung on a dead mount do: later actions wait.
    #[cfg(test)]
    pub fn hold_action_threads(&self) {
        self.actions.running.store(MAX_THREADS, Ordering::Release);
    }

    /// No start runs or waits.
    #[cfg(test)]
    pub fn starts_idle(&self) -> bool {
        self.starts.idle()
    }

    #[cfg(test)]
    pub fn starts_waiting(&self) -> usize {
        self.starts.waiting.len()
    }

    /// No start in a folder runs or waits.
    #[cfg(test)]
    pub fn folder_starts_idle(&self) -> bool {
        self.folder_starts.idle()
    }

    #[cfg(test)]
    pub fn folder_starts_waiting(&self) -> usize {
        self.folder_starts.waiting.len()
    }

    /// Drops the starts and drop reads waiting for a thread that are no longer wanted.
    pub fn drop_unwanted(&mut self) {
        for pool in [&mut self.starts, &mut self.folder_starts, &mut self.drops] {
            (pool.waiting).retain(|(_, wanted)| wanted.as_ref().is_none_or(|w| w()));
            if pool.waiting.is_empty() {
                pool.stalled_since = None;
            }
        }
    }

    /// Takes every start thread while `held`, as starts hung on a dead mount do; let go, the
    /// waiting starts run.
    #[cfg(test)]
    pub fn hold_start_threads(&mut self, held: bool) {
        self.hold(starts, held);
    }

    /// [`FsJobs::hold_start_threads`] for the starts in a folder.
    #[cfg(test)]
    pub fn hold_folder_start_threads(&mut self, held: bool) {
        self.hold(folder_starts, held);
    }

    /// [`FsJobs::hold_start_threads`] for the drop reads.
    #[cfg(test)]
    pub fn hold_drop_threads(&mut self, held: bool) {
        self.hold(drops, held);
    }

    #[cfg(test)]
    pub fn drops_waiting(&self) -> usize {
        self.drops.waiting.len()
    }

    /// No drop read runs or waits.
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

    /// The channel's sending end, for a worker of its own that hands results to the loop.
    pub fn sender(&self) -> Option<Sender<OnLoop>> {
        self.tx.clone()
    }

    /// Runs `work` on a thread of its own at once, past [`MAX_THREADS`]: for work no mount can
    /// hold. False only if the thread fails to spawn and the work is lost.
    fn spawn_now(&self, tx: Sender<OnLoop>, work: Work) -> bool {
        thread(tx, work, None)
    }

    /// Starts the waiting jobs still wanted on the threads that have come back.
    fn start_waiting(&mut self, now: Instant) {
        let Some(tx) = self.tx.clone() else {
            return;
        };
        self.files.start_waiting(&tx, "file jobs", now);
        self.actions.start_waiting(&tx, "file actions", now);
        self.starts.start_waiting(&tx, "program starts", now);
        self.folder_starts.start_waiting(&tx, "folder starts", now);
        self.drops.start_waiting(&tx, "drop reads", now);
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

impl Pool {
    #[cfg(test)]
    fn idle(&self) -> bool {
        self.running.load(Ordering::Acquire) == 0 && self.waiting.is_empty()
    }

    /// Runs `work` on a thread of its own, or queues it while [`MAX_THREADS`] are running.
    /// False only if the thread fails to spawn and the work is lost.
    fn spawn(&mut self, tx: Sender<OnLoop>, work: Work, now: Instant) -> bool {
        self.spawn_wanted(tx, work, None, now)
    }

    /// [`Pool::spawn`], a queued `work` waiting only while `wanted` says so.
    fn spawn_wanted(
        &mut self,
        tx: Sender<OnLoop>,
        work: Work,
        wanted: Option<Wanted>,
        now: Instant,
    ) -> bool {
        if self.running.load(Ordering::Acquire) >= MAX_THREADS {
            self.stalled_since.get_or_insert(now);
            self.waiting.push_back((work, wanted));
            return true;
        }
        self.running.fetch_add(1, Ordering::AcqRel);
        let spawned = thread(tx, work, Some(Arc::clone(&self.running)));
        if !spawned {
            self.running.fetch_sub(1, Ordering::AcqRel);
        }
        spawned
    }

    fn start_waiting(&mut self, tx: &Sender<OnLoop>, what: &str, now: Instant) {
        let mut started = false;
        while self.running.load(Ordering::Acquire) < MAX_THREADS {
            let Some((work, wanted)) = self.waiting.pop_front() else {
                break;
            };
            if wanted.is_some_and(|w| !w()) {
                continue;
            }
            self.spawn(tx.clone(), work, now);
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
    }

    /// Warns once jobs have waited [`STALLED`] with no thread coming back. Returns how long until
    /// the next check, or None when none wait or the stall was logged.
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

/// Runs `work` on a new thread and sends what it returns to the loop. `running`, counted up by
/// the caller, is counted down as the thread ends. False when the thread fails to spawn.
fn thread(tx: Sender<OnLoop>, work: Work, running: Option<Arc<AtomicUsize>>) -> bool {
    let spawned = std::thread::Builder::new()
        .name("fsjobs".into())
        .spawn(move || {
            let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work))
                .unwrap_or_else(|_| Box::new(|_| log::error!("fsjobs: a job panicked")));
            // Counted down before the send, so the loop finds the thread free when the
            // result arrives.
            if let Some(running) = running {
                running.fetch_sub(1, Ordering::AcqRel);
            }
            // The loop may have gone meanwhile; the result goes with it.
            let _ = tx.send(done);
        });
    if let Err(e) = &spawned {
        log::warn!("fsjobs: cannot spawn a thread ({e}); the work was dropped");
    }
    spawned.is_ok()
}

/// A read that has not landed in this long (a mount not answering) lets a newer [`Reads`] read
/// start.
pub const STUCK: Duration = Duration::from_secs(1);

/// Reads of one thing in flight at most, stuck ones included.
pub const MAX_READS: usize = 3;

/// Re-reads of one thing on file jobs, each carrying `T` (what it reads): one runs at a time,
/// unless the running ones have been stuck past [`STUCK`]; then a newer one may start, up to
/// [`MAX_READS`] in flight.
pub struct Reads<T = ()> {
    next: u64,
    /// Each read in flight, when it started and what it reads.
    running: Vec<(u64, Instant, T)>,
    /// The newest read that landed.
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
    /// A new read of `what`'s id, or None while one runs fresh or [`MAX_READS`] are in flight.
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

    /// How long until a refused [`Reads::start`] may succeed, None while [`MAX_READS`] are in
    /// flight.
    pub fn retry_in(&self, now: Instant) -> Option<Duration> {
        if self.running.len() >= MAX_READS {
            return None;
        }
        let Some(newest) = self.running.iter().map(|(_, t, _)| *t).max() else {
            return Some(Duration::ZERO);
        };
        Some(STUCK.saturating_sub(now.saturating_duration_since(newest)))
    }

    /// What each read in flight reads, and whether it is stuck at `now`.
    pub fn in_flight(&self, now: Instant) -> impl Iterator<Item = (bool, &T)> {
        (self.running.iter()).map(move |(_, t, w)| (now.saturating_duration_since(*t) >= STUCK, w))
    }

    /// What read `id` reads, while it is in flight.
    pub fn reading_mut(&mut self, id: u64) -> Option<&mut T> {
        (self.running.iter_mut()).find_map(|(i, _, w)| (*i == id).then_some(w))
    }

    /// Ends read `id`. False when a newer read landed first: its answer is stale.
    pub fn land(&mut self, id: u64) -> bool {
        self.running.retain(|(i, _, _)| *i != id);
        let current = id > self.landed;
        self.landed = self.landed.max(id);
        current
    }
}

/// What an action does to files, which decides what a give-up says and what a late answer does.
#[derive(Clone)]
pub struct Action {
    /// The error box's title.
    pub title: String,
    /// Some for an action that changes files: what refreshes the view when a change it had
    /// already started lands past the deadline.
    pub late: Option<fn(&mut State)>,
    /// What runs on the loop when the action gives up at its deadline, told whether the work had
    /// passed [`Gate::change`].
    pub gave_up: Option<fn(&mut State, bool)>,
}

impl Action {
    /// An action whose work only reads; a late answer is dropped.
    pub fn reads(title: impl Into<String>) -> Action {
        Action {
            title: title.into(),
            late: None,
            gave_up: None,
        }
    }

    /// An action whose work changes files after [`Gate::change`].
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

    /// The give-up's error text; `changing` when the work had passed [`Gate::change`].
    pub fn not_responding(&self, changing: bool) -> String {
        reprisefs::deadline::not_responding(self.late.is_some(), changing)
    }
}

/// `work` for an action's thread: skipped when the action gave up while it waited for a thread,
/// and its answer dropped (or `late` run in its place) when it lands past the deadline.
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
    /// Run `work` on a thread; what it returns runs on the loop afterwards, as of the turn count
    /// now ([`State::as_of`]). Without the channel it runs inline; returns false only if the
    /// thread fails to spawn and the work is lost.
    pub fn spawn_fs_job<W>(&mut self, work: W) -> bool
    where
        W: FnOnce() -> OnLoop + Send + 'static,
    {
        self.spawn_on(files, "file jobs", work, None)
    }

    /// [`State::spawn_fs_job`] for a start Explorer asked for, on at most [`MAX_THREADS`]
    /// threads of its own; one waiting for a thread waits while `wanted` says so
    /// ([`FsJobs::drop_unwanted`]).
    pub fn spawn_start_job<W>(&mut self, work: W, wanted: Wanted) -> bool
    where
        W: FnOnce() -> OnLoop + Send + 'static,
    {
        self.spawn_on(starts, "program starts", work, Some(wanted))
    }

    /// [`State::spawn_start_job`] for a start in a working folder or an autostart restart, on a
    /// pool of its own.
    pub fn spawn_folder_start_job<W>(&mut self, work: W, wanted: Wanted) -> bool
    where
        W: FnOnce() -> OnLoop + Send + 'static,
    {
        self.spawn_on(folder_starts, "folder starts", work, Some(wanted))
    }

    /// [`State::spawn_fs_job`] for reading a drop's data, on at most [`MAX_THREADS`] threads of
    /// its own; one waiting for a thread waits while `wanted` says so.
    pub fn spawn_drop_job<W>(&mut self, work: W, wanted: Option<Wanted>) -> bool
    where
        W: FnOnce() -> OnLoop + Send + 'static,
    {
        self.spawn_on(drops, "drop reads", work, wanted)
    }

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
        let queued = self.turns.queued();
        let work = move || as_of(queued, work());
        let Some(tx) = self.fsjobs.tx.clone() else {
            work()(self);
            return true;
        };
        #[cfg(test)]
        if self.fsjobs.refuse_threads {
            return false;
        }
        self.spawn_pooled(pool, what, tx, Box::new(work), wanted)
    }

    /// [`State::spawn_fs_job`] for an action asked for by hand: past [`ACTION_DEADLINE`] an error box
    /// says the location is not responding and the answer is dropped whenever it comes.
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
        #[cfg(test)]
        if self.fsjobs.refuse_threads {
            return false;
        }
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
        let spawned = self.spawn_pooled(actions, "file actions", tx, work, None);
        // The caller ends what it began when the spawn fails; a give-up would end it again.
        if !spawned && let Some(token) = armed {
            self.handle.remove(token);
        }
        spawned
    }

    /// Spawns `work` on the pool `pool` picks. When it is the first to wait, a timer checks that
    /// pool until its jobs start or the stall is logged.
    fn spawn_pooled(
        &mut self,
        pool: fn(&mut FsJobs) -> &mut Pool,
        what: &'static str,
        tx: Sender<OnLoop>,
        work: Work,
        wanted: Option<Wanted>,
    ) -> bool {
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

    /// [`State::spawn_fs_job`] for work that opens no file (painting art, bus calls) or only the
    /// one path a launch starts: it starts at once on a thread of its own, never waiting behind
    /// file jobs stuck on a mount.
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

    /// A named pipe in a scratch folder: opening it to read blocks until a writer opens it, as a
    /// call into a dead mount blocks.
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

    /// Jobs blocked on a file system that does not answer hold at most [`MAX_THREADS`] threads;
    /// later jobs wait instead of stranding more, and start once the blocked ones return.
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

        // A writer opening and closing the pipe answers each blocked read with an empty file.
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
        // A writer opening the pipe answers the blocked reads, so their threads end.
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
    /// Opens `hang` to write until `done`, which answers each read blocked on it.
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
