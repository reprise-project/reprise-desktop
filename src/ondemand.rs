//! A bus watcher's thread that runs only while its setting asks for it.

use async_channel::{Receiver, Sender, unbounded};

type Start<M> = Box<dyn Fn(Receiver<M>) -> std::io::Result<()>>;

/// The thread runs the future given to [`OnDemand::new`], which ends once its receiver closes.
/// The default never starts one, for a host that is no session.
pub struct OnDemand<M> {
    start: Option<Start<M>>,
    /// Open while the thread runs.
    messages: Option<Sender<M>>,
}

impl<M> Default for OnDemand<M> {
    fn default() -> OnDemand<M> {
        OnDemand {
            start: None,
            messages: None,
        }
    }
}

impl<M: Send + 'static> OnDemand<M> {
    /// Nothing starts before [`OnDemand::want`].
    pub fn new<F: Future<Output = ()>>(
        thread: &'static str,
        run: impl Fn(Receiver<M>) -> F + Clone + Send + 'static,
    ) -> OnDemand<M> {
        let start = move |messages| {
            let run = run.clone();
            std::thread::Builder::new()
                .name(thread.into())
                .spawn(move || zbus::block_on(run(messages)))
                .map(drop)
                .inspect_err(|e| log::warn!("no {thread} thread: {e}"))
        };
        OnDemand {
            start: Some(Box::new(start)),
            messages: None,
        }
    }

    /// Start the thread when `on` and none runs; close its receiver when not.
    pub fn want(&mut self, on: bool) {
        if !on {
            self.messages = None;
        } else if !self.running()
            && let Some(start) = &self.start
        {
            let (tx, rx) = unbounded();
            self.messages = start(rx).ok().map(|()| tx);
        }
    }

    /// To the running thread; dropped when none runs.
    pub fn send(&self, m: M) {
        if let Some(tx) = &self.messages {
            let _ = tx.try_send(m);
        }
    }

    pub fn running(&self) -> bool {
        self.messages.as_ref().is_some_and(|tx| !tx.is_closed())
    }
}

#[cfg(test)]
impl<M: Send + 'static> OnDemand<M> {
    /// One that hands each start's receiver to the test instead of a thread.
    pub fn recorded() -> (OnDemand<M>, std::sync::mpsc::Receiver<Receiver<M>>) {
        let (starts, started) = std::sync::mpsc::channel();
        let start = move |messages| {
            let _ = starts.send(messages);
            Ok(())
        };
        let watcher = OnDemand {
            start: Some(Box::new(start)),
            messages: None,
        };
        (watcher, started)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn a_thread_runs_only_while_wanted() {
        let (log, seen) = std::sync::mpsc::channel();
        let mut w = OnDemand::<u32>::new("test", move |messages| {
            let log = log.clone();
            async move {
                while let Ok(m) = messages.recv().await {
                    let _ = log.send(Some(m));
                }
                let _ = log.send(None);
            }
        });
        let next = || seen.recv_timeout(Duration::from_secs(30)).unwrap();
        w.send(1);
        w.want(false);
        assert!(!w.running());
        for n in [2, 3] {
            w.want(true);
            w.want(true);
            w.send(n);
            assert_eq!(next(), Some(n), "one thread, the message before it dropped");
            w.want(false);
            assert_eq!(next(), None, "turned off, the thread ends");
            assert!(!w.running());
        }
        assert!(seen.try_recv().is_err());
    }

    #[test]
    fn a_thread_that_gave_up_starts_again_when_next_wanted() {
        let (mut w, starts) = OnDemand::<()>::recorded();
        w.want(true);
        drop(starts.try_recv().unwrap());
        assert!(!w.running());
        w.want(true);
        assert!(starts.try_recv().is_ok());
    }

    #[test]
    fn the_default_starts_nothing() {
        let mut w = OnDemand::<()>::default();
        w.want(true);
        assert!(!w.running());
    }
}
