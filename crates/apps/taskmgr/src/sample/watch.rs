//! The threads that read the processes whose details sheets are open, one per process, so a read
//! stuck on a process's memory lock or on a stopped mount holds up only that process's sheet,
//! never the sampler or the other sheets. Each sample asks every thread for a reading and waits
//! for the answers up to [`WAIT`]; a thread still on an earlier read is not waited for.
//!
//! A thread whose process is no longer watched ends once its read returns. One stuck for good
//! stays, so at most [`MAX_THREADS`] threads live at once, stuck ones included: a process past
//! that is read once one ends, and a process watched again while its old thread is stuck waits
//! for that thread rather than starting another.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, SyncSender, TrySendError, channel, sync_channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::Key;
use crate::details::read::Reading;

/// How long a sample waits for the readings it asked for.
pub const WAIT: Duration = Duration::from_millis(200);
/// The most reading threads alive at once.
pub const MAX_THREADS: usize = 16;

/// What a sample hands each thread with its ask.
#[derive(Clone, Copy, Debug, Default)]
pub struct Tick {
    /// Seconds since boot.
    pub uptime: u64,
}

/// Reads one process; None once it has ended.
pub type Read = Arc<dyn Fn(Key, Tick) -> Option<Reading> + Send + Sync>;

struct Thread {
    /// None once its process is no longer watched.
    ask: Option<SyncSender<Tick>>,
    handle: JoinHandle<()>,
}

pub struct Watcher {
    read: Read,
    threads: HashMap<Key, Thread>,
    watched: Vec<Key>,
    out: Sender<(Key, Option<Reading>)>,
    got: Receiver<(Key, Option<Reading>)>,
}

impl Watcher {
    pub fn new(read: Read) -> Watcher {
        let (out, got) = channel();
        Watcher {
            read,
            threads: HashMap::new(),
            watched: Vec::new(),
            out,
            got,
        }
    }

    /// Asks the threads of `keys` for a reading, starting those missing; the keys asked, which
    /// [`Self::collect`] waits for.
    pub fn ask(&mut self, keys: &[Key], tick: Tick) -> Vec<Key> {
        self.threads.retain(|_, t| !t.handle.is_finished());
        for (key, t) in &mut self.threads {
            if !keys.contains(key) {
                t.ask = None;
            }
        }
        self.watched = keys.to_vec();
        let mut asked = Vec::new();
        for &key in keys {
            if !self.threads.contains_key(&key) && self.threads.len() < MAX_THREADS {
                let t = self.spawn(key);
                self.threads.insert(key, t);
            }
            let Some(ask) = self.threads.get(&key).and_then(|t| t.ask.as_ref()) else {
                continue;
            };
            match ask.try_send(tick) {
                Ok(()) => asked.push(key),
                Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => {}
            }
        }
        asked
    }

    fn spawn(&self, key: Key) -> Thread {
        let (ask, asks) = sync_channel::<Tick>(1);
        let read = Arc::clone(&self.read);
        let out = self.out.clone();
        let handle = std::thread::spawn(move || {
            for tick in asks {
                if out.send((key, read(key, tick))).is_err() {
                    return;
                }
            }
        });
        Thread {
            ask: Some(ask),
            handle,
        }
    }

    /// The readings in by `until` of the processes still watched, the newest per process: those
    /// `asked`, waited for until then, and any that came late since the last call.
    pub fn collect(&mut self, asked: &[Key], until: Instant) -> HashMap<Key, Option<Reading>> {
        let mut waiting = asked.to_vec();
        let mut got = HashMap::new();
        loop {
            let next = match self.got.try_recv() {
                Ok(r) => Some(r),
                Err(_) if waiting.is_empty() => None,
                Err(_) => (self.got)
                    .recv_timeout(until.saturating_duration_since(Instant::now()))
                    .ok(),
            };
            let Some((key, r)) = next else { break };
            waiting.retain(|k| *k != key);
            got.insert(key, r);
        }
        got.retain(|k, _| self.watched.contains(k));
        got
    }

    /// The reading threads alive, stuck ones included.
    #[cfg(test)]
    pub fn threads(&mut self) -> usize {
        self.threads.retain(|_, t| !t.handle.is_finished());
        self.threads.len()
    }
}
