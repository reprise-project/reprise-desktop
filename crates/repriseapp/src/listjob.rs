//! A folder listing read on a thread, so a dead mount hangs the read and never the loop.

use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::Duration;

use crate::Waker;
use crate::pool::Pool;

/// How long a loop waits for a listing before it goes on showing the old one.
pub const WAIT: Duration = Duration::from_millis(300);

/// Threads with a read younger than [`STUCK`]; past this many, later reads wait.
pub const MAX_THREADS: usize = 8;

/// A read this old (a mount not answering) stops counting against [`MAX_THREADS`].
pub const STUCK: Duration = Duration::from_secs(1);

/// Stuck threads included; past it, later reads wait.
pub const MAX_ALL_THREADS: usize = 32;

/// A read running on a listing thread, or waiting for one.
pub struct Job<T>(Receiver<T>);

impl<T: Send + 'static> Job<T> {
    /// Runs `read` on a listing thread that fires `wake`, if given, once it answers. While no
    /// thread is free it waits for one: its [`Job::wait`] gives up as on a dead mount.
    pub fn spawn(wake: Option<&Waker>, read: impl FnOnce() -> T + Send + 'static) -> Job<T> {
        let (tx, rx) = channel();
        let wake = wake.cloned();
        POOL.run(Box::new(move || {
            if tx.send(read()).is_ok()
                && let Some(w) = wake
            {
                w.wake();
            }
        }));
        Job(rx)
    }

    /// For a thread of the caller's, which fires the waker itself once it sends.
    pub fn pair() -> (Sender<T>, Job<T>) {
        let (tx, rx) = channel();
        (tx, Job(rx))
    }

    pub fn wait(&self, wait: Duration) -> Option<T> {
        self.0.recv_timeout(wait).ok()
    }

    pub fn take(&self) -> Option<T> {
        self.0.try_recv().ok()
    }

    /// A read that will never answer (it panicked) gives `Disconnected`.
    pub fn try_take(&self) -> Result<T, TryRecvError> {
        self.0.try_recv()
    }
}
static POOL: Pool = Pool::new("listing", MAX_THREADS, MAX_ALL_THREADS, STUCK);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_late_answer_is_taken_after_the_wait_gives_up() {
        let (go, gate) = channel::<()>();
        let job = Job::spawn(None, move || {
            gate.recv().ok();
            7
        });
        assert_eq!(job.wait(Duration::from_millis(20)), None, "still reading");
        assert_eq!(job.take(), None);
        go.send(()).unwrap();
        assert_eq!(job.wait(Duration::from_secs(60)), Some(7));
    }
}
