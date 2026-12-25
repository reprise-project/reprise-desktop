//! A bounded number of threads for work that a dead mount can hang; later work queues.

use reprisebus::mutex::lock;
use std::collections::VecDeque;
use std::sync::Mutex;

pub(crate) type Task = Box<dyn FnOnce() + Send>;

pub(crate) struct Pool {
    name: &'static str,
    /// Threads at once.
    most: usize,
    state: Mutex<PoolState>,
}

struct PoolState {
    running: usize,
    waiting: VecDeque<Task>,
    /// Cleared once nothing waits.
    warned: bool,
}

impl Pool {
    pub(crate) const fn new(name: &'static str, most: usize) -> Pool {
        Pool {
            name,
            most,
            state: Mutex::new(PoolState { running: 0, waiting: VecDeque::new(), warned: false }),
        }
    }

    pub(crate) fn run(&'static self, task: Task) {
        lock(&self.state).waiting.push_back(task);
        self.kick();
    }

    /// Retries a task that a failed spawn left queued.
    pub(crate) fn kick(&'static self) {
        let mut st = lock(&self.state);
        for _ in 0..st.waiting.len() {
            if st.running == self.most {
                break;
            }
            st.running += 1;
            if let Err(e) = spawn(self.name.into(), move || self.work()) {
                st.running -= 1;
                log::warn!("cannot spawn a {} thread ({e})", self.name);
                return;
            }
        }
        if st.running == self.most && !st.waiting.is_empty() && !st.warned {
            log::warn!(
                "{} threads have not finished (a mount not answering?); later ones wait for one",
                self.name
            );
            st.warned = true;
        }
    }

    fn work(&'static self) {
        /// Gives the place back if a task panics.
        struct Leave<'a>(&'a Pool);
        impl Drop for Leave<'_> {
            fn drop(&mut self) {
                if std::thread::panicking() {
                    lock(&self.0.state).running -= 1;
                }
            }
        }
        let _leave = Leave(self);
        loop {
            let mut st = lock(&self.state);
            let Some(task) = st.waiting.pop_front() else {
                st.running -= 1;
                st.warned = false;
                return;
            };
            drop(st);
            task();
        }
    }
}

#[cfg(test)]
thread_local! {
    pub(crate) static FAIL_SPAWNS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn spawn(name: String, f: impl FnOnce() + Send + 'static) -> std::io::Result<()> {
    #[cfg(test)]
    if FAIL_SPAWNS.get() {
        return Err(std::io::ErrorKind::WouldBlock.into());
    }
    std::thread::Builder::new().name(name).spawn(f).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisebus::testbus::until;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc::channel;
    use std::time::Duration;

    #[test]
    fn at_most_the_pools_threads_run_and_later_tasks_wait() {
        let pool: &Pool = Box::leak(Box::new(Pool::new("test", 3)));
        let gate = Arc::new(std::sync::RwLock::new(()));
        let closed = gate.write().unwrap();
        let (running, peak) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let (done, finished) = channel();
        for i in 0..5 {
            let (gate, done) = (gate.clone(), done.clone());
            let (running, peak) = (running.clone(), peak.clone());
            pool.run(Box::new(move || {
                let now = running.fetch_add(1, Ordering::SeqCst) + 1;
                peak.fetch_max(now, Ordering::SeqCst);
                drop(gate.read());
                running.fetch_sub(1, Ordering::SeqCst);
                done.send(i).ok();
            }));
        }
        until("the first three never started", || lock(&pool.state).waiting.len() == 2);
        assert!(lock(&pool.state).warned);
        assert!(finished.recv_timeout(Duration::from_millis(50)).is_err());
        drop(closed);
        let mut got: Vec<i32> =
            (0..5).map(|_| finished.recv_timeout(Duration::from_secs(60)).unwrap()).collect();
        got.sort();
        assert_eq!(got, [0, 1, 2, 3, 4]);
        assert_eq!(peak.load(Ordering::SeqCst), 3, "never more than 3 at once");
        until("threads never came back", || lock(&pool.state).running == 0);
        let st = lock(&pool.state);
        assert!(st.waiting.is_empty());
        assert!(!st.warned);
    }
}
