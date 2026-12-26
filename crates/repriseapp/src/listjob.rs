//! A folder listing read on a thread, so a dead mount hangs the read and never the loop.

use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::Duration;

use crate::Waker;
use crate::ctx::WakeOnDrop;
use crate::pool::Pool;

pub use reprisexdg::worker::StopOnDrop;

/// How long a loop waits for a listing before it goes on showing the old one.
pub const WAIT: Duration = Duration::from_millis(300);

/// How long a start waits for a system service or another program before its window opens without
/// the answer.
pub const OPEN_WAIT: Duration = Duration::from_millis(100);

/// Threads at once, those on a mount that does not answer included; past it, later reads wait.
pub const MOST: usize = 32;

/// A read running on a listing thread, or waiting for one.
pub struct Job<T>(Receiver<T>);

impl<T: Send + 'static> Job<T> {
    /// Runs `read` on a listing thread that fires `wake`, if given, once it ends. While no
    /// thread is free it waits for one: its [`Job::wait`] gives up as on a dead mount.
    pub fn spawn(wake: Option<&Waker>, read: impl FnOnce() -> T + Send + 'static) -> Job<T> {
        let (run, rx) = answering(wake, read);
        POOL.run(Box::new(run));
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
static POOL: Pool = Pool::new("listing", MOST);

/// Runs `work` on a thread of its own, for a bus call or another program. `wake` fires once it
/// ends; the receiver is `Disconnected` when it panicked or no thread started.
pub fn thread<T: Send + 'static>(
    name: &str,
    wake: Option<&Waker>,
    work: impl FnOnce() -> T + Send + 'static,
) -> Receiver<T> {
    let (run, rx) = answering(wake, work);
    reprisebus::thread::start(name, run);
    rx
}

/// What the [`thread`] in `slot` answered, or `lost` when it ended without an answer; empties the
/// slot. None while it runs.
pub fn landed<T>(slot: &mut Option<Receiver<T>>, lost: impl FnOnce() -> T) -> Option<T> {
    let answer = match slot.as_ref()?.try_recv() {
        Ok(answer) => answer,
        Err(TryRecvError::Empty) => return None,
        Err(TryRecvError::Disconnected) => lost(),
    };
    *slot = None;
    Some(answer)
}

fn answering<T: Send + 'static>(
    wake: Option<&Waker>,
    work: impl FnOnce() -> T + Send + 'static,
) -> (impl FnOnce() + Send + 'static, Receiver<T>) {
    let (tx, rx) = channel();
    let wake = wake.cloned().map(WakeOnDrop);
    let run = move || {
        // Dropped last: the answer is in, or the sender gone, before the loop looks.
        let _wake = wake;
        let tx = tx;
        let _ = tx.send(work());
    };
    (run, rx)
}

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
