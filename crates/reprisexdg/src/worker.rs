//! Reads and writes of files under a home that may lie on a network mount that stopped answering.
//! A [`Worker`] runs them one at a time, in order, on a thread of its own, so a dead mount holds
//! that thread and never the caller's loop. The caller waits a deadline for an answer and goes on
//! with the last good value; while a job it gave up on has not finished, later asks return at once
//! and queue nothing but the latest [`Worker::ask_or_leave`] per key, so a dead mount costs one
//! thread, one wait and one job per key behind it.
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

/// How long a program waits on a file under home before it goes on with what it last read.
pub const WAIT: Duration = Duration::from_secs(1);

type Job = Box<dyn FnOnce() + Send>;

/// A thread running jobs in the order they came, started at the first.
pub struct Worker {
    name: &'static str,
    jobs: Mutex<Option<Sender<Job>>>,
    state: Arc<State>,
}

#[derive(Default)]
struct State {
    sent: AtomicU64,
    done: AtomicU64,
    /// The number of the last job a wait gave up on; the worker is stuck until `done` passes it.
    given_up: AtomicU64,
    /// The [`Worker::ask_or_leave`] jobs left behind a stuck job, one per key.
    next: Mutex<BTreeMap<String, Job>>,
    wake: Option<Box<dyn Fn() + Send + Sync>>,
}

/// A job's answer, once the worker gets to it.
pub struct Answer<T> {
    rx: Receiver<T>,
    seq: u64,
    state: Arc<State>,
}

impl Worker {
    pub fn new(name: &'static str) -> Worker {
        Worker::with_state(name, State::default())
    }

    /// A worker that calls `wake` on its thread after each job, for a loop to take a late answer.
    pub fn waking(name: &'static str, wake: impl Fn() + Send + Sync + 'static) -> Worker {
        let state = State {
            wake: Some(Box::new(wake)),
            ..State::default()
        };
        Worker::with_state(name, state)
    }

    fn with_state(name: &'static str, state: State) -> Worker {
        Worker {
            name,
            jobs: Mutex::new(None),
            state: Arc::new(state),
        }
    }

    /// Queues `job` behind the jobs before it.
    pub fn send<T: Send + 'static>(&self, job: impl FnOnce() -> T + Send + 'static) -> Answer<T> {
        let (tx, rx) = channel();
        let mut jobs = lock(&self.jobs);
        let seq = self.state.sent.fetch_add(1, Ordering::AcqRel) + 1;
        if jobs.is_none() {
            *jobs = self.spawn();
        }
        let (name, state) = (self.name, self.state.clone());
        let job: Job = Box::new(move || {
            let answer = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
            // Counted before the answer goes out, so whoever takes it finds the job done.
            state.done.fetch_add(1, Ordering::AcqRel);
            match answer {
                Ok(answer) => drop(tx.send(answer)),
                Err(_) => log::warn!("a {name} job panicked; its answer is dropped"),
            }
        });
        if !jobs.as_ref().is_some_and(|s| s.send(job).is_ok()) {
            // Counted as done, so a wait given up on after it can still end; the next send
            // starts a thread again.
            *jobs = None;
            self.state.done.fetch_add(1, Ordering::AcqRel);
            log::warn!("{} worker is not running; its job is dropped", self.name);
        }
        Answer {
            rx,
            seq,
            state: self.state.clone(),
        }
    }

    /// `job`'s answer if it comes within `wait`; None past it, and None at once, queuing nothing,
    /// while the worker is [`Worker::stuck`].
    pub fn ask<T: Send + 'static>(
        &self,
        wait: Duration,
        job: impl FnOnce() -> T + Send + 'static,
    ) -> Option<T> {
        if self.stuck() {
            return None;
        }
        self.send(job).wait(wait)
    }

    /// Queues `job`, a write that must happen, and waits up to `wait` for its answer; while the
    /// worker is [`Worker::stuck`] it waits for nothing and the answer is dropped.
    pub fn run<T: Send + 'static>(
        &self,
        wait: Duration,
        job: impl FnOnce() -> T + Send + 'static,
    ) -> Option<T> {
        let stuck = self.stuck();
        let answer = self.send(job);
        if stuck { None } else { answer.wait(wait) }
    }

    /// `job`'s answer if it comes within `wait`; past it None, and the worker hands the answer to
    /// `late` when the job ends. A job that panics answers neither. While the worker is
    /// [`Worker::stuck`] nothing waits, and the job takes `key`'s place behind the stuck one: a
    /// later ask_or_leave with that key replaces it, dropping it and its `late` unrun.
    pub fn ask_or_leave<T: Send + 'static>(
        &self,
        key: &str,
        wait: Duration,
        job: impl FnOnce() -> T + Send + 'static,
        late: impl FnOnce(T) + Send + 'static,
    ) -> Option<T> {
        const WAITING: u8 = 0;
        const ANSWERED: u8 = 1;
        const GAVE_UP: u8 = 2;
        if self.stuck() {
            self.leave_behind(key, Box::new(move || late(job())));
            return None;
        }
        let take = |turn: &AtomicU8, to: u8| {
            (turn.compare_exchange(WAITING, to, Ordering::AcqRel, Ordering::Acquire)).is_ok()
        };
        let turn = Arc::new(AtomicU8::new(WAITING));
        let job_turn = turn.clone();
        let answer = self.send(move || {
            let found = job();
            if take(&job_turn, ANSWERED) {
                return Some(found);
            }
            late(found);
            None
        });
        match answer.wait(wait) {
            Some(found) => found,
            None if take(&turn, GAVE_UP) => None,
            // The answer came in as the wait ran out.
            None => answer.recv().flatten(),
        }
    }

    /// Puts `job` in `key`'s place behind the stuck job, dropping the one there.
    fn leave_behind(&self, key: &str, job: Job) {
        let mut next = lock(&self.state.next);
        let queued = !next.is_empty();
        let replaced = next.insert(key.to_string(), job);
        drop(next);
        drop(replaced);
        if queued {
            // The job that takes every place is queued already.
            return;
        }
        let state = self.state.clone();
        let ran = Arc::new(AtomicBool::new(false));
        let taker_ran = ran.clone();
        let taker = self.send(move || {
            taker_ran.store(true, Ordering::Release);
            let next = std::mem::take(&mut *lock(&state.next));
            for job in next.into_values() {
                // One job's panic must not drop the other keys' jobs unrun.
                if std::panic::catch_unwind(std::panic::AssertUnwindSafe(job)).is_err() {
                    log::warn!("a job left behind a stuck one panicked; its answer is dropped");
                }
            }
        });
        if let Err(TryRecvError::Disconnected) = taker.try_take()
            && !ran.load(Ordering::Acquire)
        {
            // No thread runs it.
            let dropped = std::mem::take(&mut *lock(&self.state.next));
            drop(dropped);
        }
    }

    /// Whether every job sent, and every job left behind a stuck one, has finished.
    pub fn idle(&self) -> bool {
        self.state.done.load(Ordering::Acquire) >= self.state.sent.load(Ordering::Acquire)
    }

    /// Whether a job an [`Answer::wait`] gave up on has not finished.
    pub fn stuck(&self) -> bool {
        self.state.done.load(Ordering::Acquire) < self.state.given_up.load(Ordering::Acquire)
    }

    /// The thread's queue; None if no thread starts. [`Worker::send`] catches a job's panic; one
    /// while its answer is sent or dropped, or in a wake, leaves the thread going too.
    fn spawn(&self) -> Option<Sender<Job>> {
        let (tx, rx) = channel::<Job>();
        let (name, state) = (self.name, self.state.clone());
        let started = std::thread::Builder::new()
            .name(format!("{name}-worker"))
            .spawn(move || {
                for job in rx {
                    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(job)).is_err() {
                        log::warn!("a {name} job's answer panicked as it went out");
                    }
                    if let Some(wake) = &state.wake
                        && std::panic::catch_unwind(std::panic::AssertUnwindSafe(wake)).is_err()
                    {
                        log::warn!("a {name} worker's wake panicked");
                    }
                }
            });
        match started {
            Ok(_) => Some(tx),
            Err(e) => {
                log::warn!("no {name} worker: {e}");
                None
            }
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl<T> Answer<T> {
    /// The answer, if it comes within `wait`; past it the worker counts as stuck until this job
    /// finishes.
    pub fn wait(&self, wait: Duration) -> Option<T> {
        match self.rx.recv_timeout(wait) {
            Ok(answer) => Some(answer),
            Err(RecvTimeoutError::Timeout) => {
                self.state.given_up.fetch_max(self.seq, Ordering::AcqRel);
                None
            }
            Err(RecvTimeoutError::Disconnected) => None,
        }
    }

    /// Whether the job has finished, or was dropped unrun. Unlike [`Answer::take`] it can be
    /// asked again after the answer was taken.
    pub fn finished(&self) -> bool {
        self.state.done.load(Ordering::Acquire) >= self.seq
    }

    /// The answer, if it has come.
    pub fn take(&self) -> Option<T> {
        self.rx.try_recv().ok()
    }

    /// [`Answer::take`] that tells a job that will never answer (it panicked) by `Disconnected`.
    pub fn try_take(&self) -> Result<T, TryRecvError> {
        self.rx.try_recv()
    }

    /// The answer, however long it takes; None if the job panicked.
    pub fn recv(&self) -> Option<T> {
        self.rx.recv().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    const LONG: Duration = Duration::from_secs(30);

    #[test]
    fn an_ask_past_its_wait_is_dropped_and_later_asks_wait_for_nothing() {
        let w = Worker::new("test");
        let (go, gate) = channel::<()>();
        let ran = Arc::new(AtomicUsize::new(0));
        let r = ran.clone();
        let blocked = w.ask(Duration::from_millis(20), move || {
            gate.recv().ok();
            r.fetch_add(1, Ordering::AcqRel);
            1
        });
        assert_eq!(blocked, None);
        assert!(w.stuck());
        let r = ran.clone();
        let start = std::time::Instant::now();
        assert_eq!(w.ask(LONG, move || r.fetch_add(1, Ordering::AcqRel)), None);
        assert!(start.elapsed() < LONG / 2, "a stuck worker answers at once");

        go.send(()).unwrap();
        let until = std::time::Instant::now() + LONG;
        while w.stuck() {
            assert!(std::time::Instant::now() < until, "the job never finished");
            std::thread::yield_now();
        }
        assert_eq!(
            ran.load(Ordering::Acquire),
            1,
            "the skipped ask queued nothing"
        );
        assert_eq!(
            w.ask(LONG, || 2),
            Some(2),
            "the late answer is not handed on"
        );
    }

    #[test]
    fn an_answer_past_its_wait_goes_to_late_and_one_in_time_does_not() {
        let w = Worker::new("test");
        let (landed, late) = channel::<u32>();
        let l = landed.clone();
        assert_eq!(
            w.ask_or_leave("a", LONG, || 1, move |n| l.send(n).unwrap()),
            Some(1)
        );
        let (go, gate) = channel::<()>();
        let held = w.ask_or_leave(
            "a",
            Duration::from_millis(20),
            move || {
                gate.recv().ok();
                2
            },
            move |n| landed.send(n).unwrap(),
        );
        assert_eq!(held, None);
        assert!(w.stuck());
        let start = std::time::Instant::now();
        assert_eq!(w.ask_or_leave("a", LONG, || 3, |_| {}), None);
        assert!(
            start.elapsed() < LONG / 2,
            "a stuck worker is not waited on"
        );
        go.send(()).unwrap();
        assert_eq!(
            late.recv_timeout(LONG),
            Ok(2),
            "the late answer is handed on"
        );
        assert!(late.recv_timeout(Duration::from_millis(20)).is_err());
    }

    #[test]
    fn while_stuck_only_the_latest_ask_or_leave_waits_behind() {
        let w = Worker::new("test");
        let (go, gate) = channel::<()>();
        let held = w.ask_or_leave(
            "a",
            Duration::from_millis(20),
            move || gate.recv().ok(),
            |_| {},
        );
        assert_eq!(held, None);
        assert!(w.stuck());
        let (first_late, first) = channel::<u32>();
        let (second_late, second) = channel::<u32>();
        let ran = Arc::new(AtomicUsize::new(0));
        let r = ran.clone();
        let job = move |n| {
            let r = r.clone();
            move || {
                r.fetch_add(1, Ordering::AcqRel);
                n
            }
        };
        let late = |tx: Sender<u32>| move |n| tx.send(n).unwrap();
        assert_eq!(w.ask_or_leave("a", LONG, job(1), late(first_late)), None);
        assert_eq!(w.ask_or_leave("a", LONG, job(2), late(second_late)), None);
        assert_eq!(
            first.recv_timeout(LONG),
            Err(RecvTimeoutError::Disconnected),
            "the replaced job is dropped with its late"
        );
        go.send(()).unwrap();
        assert_eq!(second.recv_timeout(LONG), Ok(2), "the latest one runs");
        assert_eq!(ran.load(Ordering::Acquire), 1);
    }

    #[test]
    fn while_stuck_an_ask_or_leave_under_another_key_does_not_replace_one() {
        let w = Worker::new("test");
        let (go, gate) = channel::<()>();
        let held = w.ask_or_leave(
            "a",
            Duration::from_millis(20),
            move || gate.recv().ok(),
            |_| {},
        );
        assert_eq!(held, None);
        assert!(w.stuck());
        let (landed, late) = channel::<u32>();
        let to = |n: u32| {
            let landed = landed.clone();
            move |_: ()| landed.send(n).unwrap()
        };
        assert_eq!(w.ask_or_leave("theme", LONG, || (), to(1)), None);
        assert_eq!(w.ask_or_leave("prompt", LONG, || (), to(2)), None);
        go.send(()).unwrap();
        let mut got = [late.recv_timeout(LONG), late.recv_timeout(LONG)].map(Result::ok);
        got.sort();
        assert_eq!(got, [Some(1), Some(2)], "both keys' jobs run");
    }

    #[test]
    fn a_left_behind_job_that_panics_leaves_the_other_keys_jobs_running() {
        let w = Worker::new("test");
        let (go, gate) = channel::<()>();
        let held = w.ask_or_leave(
            "a",
            Duration::from_millis(20),
            move || gate.recv().ok(),
            |_| {},
        );
        assert_eq!(held, None);
        let panics = || -> u32 { panic!("a left-behind job that panics") };
        assert_eq!(w.ask_or_leave("a", LONG, panics, |_| {}), None);
        let (landed, late) = channel::<u32>();
        assert_eq!(
            w.ask_or_leave("b", LONG, || 2, move |n| landed.send(n).unwrap()),
            None
        );
        go.send(()).unwrap();
        assert_eq!(
            late.recv_timeout(LONG),
            Ok(2),
            "the job after the panic runs"
        );
    }

    #[test]
    fn a_job_that_panics_leaves_the_worker_running() {
        let w = Worker::new("test");
        let (go, gate) = channel::<()>();
        let panicked = w.send(move || -> u32 {
            gate.recv().ok();
            panic!("a job that panics");
        });
        assert_eq!(panicked.wait(Duration::from_millis(20)), None);
        assert!(w.stuck());
        go.send(()).unwrap();
        let until = std::time::Instant::now() + LONG;
        while w.stuck() {
            assert!(
                std::time::Instant::now() < until,
                "the panic left the worker stuck"
            );
            std::thread::yield_now();
        }
        assert_eq!(w.ask(LONG, || 2), Some(2), "the next job runs");
    }

    #[test]
    fn a_wake_that_panics_leaves_the_jobs_behind_it_running() {
        let wakes = AtomicUsize::new(0);
        let w = Worker::waking("test", move || {
            if wakes.fetch_add(1, Ordering::AcqRel) == 0 {
                panic!("a wake that panics");
            }
        });
        let (go, gate) = channel::<()>();
        let first = w.send(move || {
            gate.recv().ok();
        });
        let second = w.send(|| 2);
        assert_eq!(second.wait(Duration::from_millis(20)), None);
        go.send(()).unwrap();
        assert_eq!(first.wait(LONG), Some(()));
        assert_eq!(second.wait(LONG), Some(2), "the job behind the wake ran");
        let until = std::time::Instant::now() + LONG;
        while w.stuck() {
            assert!(std::time::Instant::now() < until, "the worker stayed stuck");
            std::thread::yield_now();
        }
    }

    #[test]
    fn jobs_run_in_order_and_a_write_runs_while_stuck() {
        let (woke, wakes) = channel::<()>();
        let woke = Mutex::new(woke);
        let w = Worker::waking("test", move || {
            let _ = woke.lock().unwrap().send(());
        });
        let (go, gate) = channel::<()>();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let s = seen.clone();
        let first = w.send(move || {
            gate.recv().ok();
            s.lock().unwrap().push(1);
        });
        assert_eq!(first.wait(Duration::from_millis(20)), None);
        assert!(w.stuck());
        let s = seen.clone();
        let start = std::time::Instant::now();
        assert_eq!(w.run(LONG, move || s.lock().unwrap().push(2)), None);
        assert!(
            start.elapsed() < LONG / 2,
            "a run on a stuck worker waits for nothing"
        );
        let s = seen.clone();
        let third = w.send(move || s.lock().unwrap().push(3));
        go.send(()).unwrap();
        assert_eq!(third.wait(LONG), Some(()));
        assert_eq!(first.take(), Some(()), "the late answer is there to take");
        assert_eq!(*seen.lock().unwrap(), [1, 2, 3]);
        assert!(!w.stuck());
        assert!(wakes.recv_timeout(LONG).is_ok(), "each job wakes the loop");
    }

    #[test]
    fn a_job_is_finished_and_the_worker_idle_once_its_answer_is_taken() {
        let w = Worker::new("test");
        let (go, gate) = channel::<()>();
        let held = w.send(move || gate.recv().ok());
        assert!(!held.finished() && !w.idle());
        go.send(()).unwrap();
        assert_eq!(held.wait(LONG), Some(Some(())));
        assert!(held.finished(), "still finished after its answer was taken");
        assert!(w.idle());
        for n in 0..100 {
            assert_eq!(w.ask(LONG, move || n), Some(n));
            assert!(w.idle(), "idle once answer {n} is taken");
        }
    }

    #[test]
    fn an_answer_that_panics_as_it_is_dropped_leaves_the_worker_running() {
        struct PanicsOnDrop;
        impl Drop for PanicsOnDrop {
            fn drop(&mut self) {
                panic!("an answer that panics as it is dropped");
            }
        }
        let w = Worker::new("test");
        let (go, gate) = channel::<()>();
        drop(w.send(move || {
            gate.recv().ok();
            PanicsOnDrop
        }));
        go.send(()).unwrap();
        assert_eq!(w.ask(LONG, || 2), Some(2), "the next job runs");
        assert!(w.idle());
    }

    #[test]
    fn a_worker_is_idle_once_the_jobs_left_behind_a_stuck_one_ran() {
        let w = Worker::new("test");
        assert!(w.idle());
        let (go, gate) = channel::<()>();
        let held = w.send(move || {
            let _ = gate.recv();
        });
        assert_eq!(held.wait(Duration::ZERO), None);
        let (ran, done) = channel::<()>();
        w.ask_or_leave(
            "k",
            LONG,
            || (),
            move |()| {
                let _ = ran.send(());
            },
        );
        assert!(!w.idle());
        go.send(()).unwrap();
        done.recv_timeout(LONG).unwrap();
        let until = std::time::Instant::now() + LONG;
        while !w.idle() {
            assert!(std::time::Instant::now() < until, "never idle");
            std::thread::yield_now();
        }
    }
}
