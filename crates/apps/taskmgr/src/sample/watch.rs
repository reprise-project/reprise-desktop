//! The threads that read the processes whose details sheets are open, one per process, so a read
//! stuck on a process's memory lock or on a stopped mount holds up only that process's sheet,
//! never the sampler or the other sheets. Each sample asks every thread for a reading and waits
//! for the answers up to [`WAIT`]; a thread still on an earlier read is not waited for.
//!
//! A thread whose process is no longer watched ends once its read returns. One stuck for good
//! stays, so at most [`MAX_THREADS`] threads live at once, stuck ones included: a process past
//! that is read once one ends, and a process watched again while its old thread is stuck waits
//! for that thread rather than starting another.
//!
//! The machine's socket list, which a sheet's Files and network tab names sockets from, is read
//! on these threads too: once per sample by the first that needs it, for every sheet asking and
//! for the sampler's own socket reading.

use std::collections::HashMap;
use std::io;
use std::sync::mpsc::{Receiver, Sender, SyncSender, TrySendError, channel, sync_channel};
use std::sync::{Arc, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::Key;
use crate::details::read::Reading;
use crate::sockets::Socket;

/// How long a sample waits for the readings it asked for.
pub const WAIT: Duration = Duration::from_millis(200);
/// The most reading threads alive at once.
pub const MAX_THREADS: usize = 16;

/// What a sample hands each thread with its ask.
#[derive(Clone, Debug, Default)]
pub struct Tick {
    /// Seconds since boot.
    pub uptime: u64,
    /// The sample's socket list, for a sheet showing its Files and network tab.
    pub sockets: Option<Arc<Sockets>>,
    /// The details helper, while one runs, for the fields `/proc` denies.
    pub helper: Option<Arc<crate::elevated::Link>>,
}

/// One sample's sockets, listed when first asked for.
#[derive(Debug)]
pub struct Sockets {
    list: fn() -> io::Result<Vec<Socket>>,
    listed: OnceLock<Listed>,
}

#[derive(Debug)]
struct Listed {
    all: Vec<Socket>,
    /// Each socket a file holds by its inode, as its index in `all`.
    by_inode: HashMap<u64, usize>,
}

impl Sockets {
    pub fn new(list: fn() -> io::Result<Vec<Socket>>) -> Sockets {
        Sockets {
            list,
            listed: OnceLock::new(),
        }
    }

    /// The first call lists the sockets, and a call made while another thread lists them waits
    /// for that list.
    fn listed(&self) -> &Listed {
        self.listed.get_or_init(|| {
            let all = (self.list)().unwrap_or_else(|e| {
                log::debug!("no socket list: {e}");
                Vec::new()
            });
            let by_inode = (all.iter().enumerate())
                .filter(|(_, s)| s.inode != 0)
                .map(|(i, s)| (s.inode, i))
                .collect();
            Listed { all, by_inode }
        })
    }

    /// Every listed socket.
    pub fn all(&self) -> &[Socket] {
        &self.listed().all
    }

    /// The listed socket with inode `inode`.
    pub fn get(&self, inode: u64) -> Option<&Socket> {
        let l = self.listed();
        l.by_inode.get(&inode).map(|&i| &l.all[i])
    }
}

/// Reads one process; None once it has ended.
pub type Read = Arc<dyn Fn(Key, Tick) -> Option<Reading> + Send + Sync>;

struct Thread {
    /// None once its process is no longer watched.
    ask: Option<SyncSender<Tick>>,
    handle: JoinHandle<()>,
}

/// Starts a reading thread.
type Start = fn(Box<dyn FnOnce() + Send>) -> io::Result<JoinHandle<()>>;

fn start_thread(f: Box<dyn FnOnce() + Send>) -> io::Result<JoinHandle<()>> {
    std::thread::Builder::new().name("details".into()).spawn(f)
}

pub struct Watcher {
    read: Read,
    threads: HashMap<Key, Thread>,
    watched: Vec<Key>,
    out: Sender<(Key, Option<Reading>)>,
    got: Receiver<(Key, Option<Reading>)>,
    start: Start,
    /// The system refused the last thread asked for; it is warned of once until one starts.
    refused: bool,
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
            start: start_thread,
            refused: false,
        }
    }

    /// Asks the threads of the processes in `asks` for a reading, each with its tick, starting
    /// those missing; the keys asked, which [`Self::collect`] waits for.
    pub fn ask(&mut self, asks: Vec<(Key, Tick)>) -> Vec<Key> {
        self.threads.retain(|_, t| !t.handle.is_finished());
        self.watched = asks.iter().map(|(k, _)| *k).collect();
        for (key, t) in &mut self.threads {
            if !self.watched.contains(key) {
                t.ask = None;
            }
        }
        let mut asked = Vec::new();
        for (key, tick) in asks {
            if !self.threads.contains_key(&key)
                && self.threads.len() < MAX_THREADS
                && let Some(t) = self.spawn(key)
            {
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

    /// `key`'s thread; None where the system refuses one, so the next sample tries again.
    fn spawn(&mut self, key: Key) -> Option<Thread> {
        let (ask, asks) = sync_channel::<Tick>(1);
        let read = Arc::clone(&self.read);
        let out = self.out.clone();
        let spawned = (self.start)(Box::new(move || {
            for tick in asks {
                if out.send((key, read(key, tick))).is_err() {
                    return;
                }
            }
        }));
        match spawned {
            Ok(handle) => {
                self.refused = false;
                Some(Thread {
                    ask: Some(ask),
                    handle,
                })
            }
            Err(e) if std::mem::replace(&mut self.refused, true) => {
                log::debug!("no thread to read process {}: {e}", key.0);
                None
            }
            Err(e) => {
                log::warn!("no thread to read process {}: {e}", key.0);
                None
            }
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

    #[test]
    fn a_refused_thread_is_tried_again_each_sample_and_warned_of_once_until_one_starts() {
        static TRIED: AtomicUsize = AtomicUsize::new(0);
        let mut w = Watcher::new(Arc::new(|_, _| Some(Reading::default())));
        w.start = |_| {
            TRIED.fetch_add(1, SeqCst);
            Err(io::ErrorKind::WouldBlock.into())
        };
        let asks = || vec![((10, 5), Tick::default()), ((11, 6), Tick::default())];
        assert_eq!(w.ask(asks()), [], "nothing asked without a thread");
        assert!(w.refused);
        assert_eq!(w.ask(asks()), []);
        assert_eq!(TRIED.load(SeqCst), 4, "each key, each sample");
        w.start = start_thread;
        let asked = w.ask(asks());
        assert_eq!(asked.len(), 2);
        assert!(
            !w.refused,
            "a thread started, so the next refusal warns again"
        );
        assert_eq!(w.collect(&asked, Instant::now() + WAIT).len(), 2);
    }
}
