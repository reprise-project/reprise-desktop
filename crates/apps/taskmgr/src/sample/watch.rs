//! The threads that read the processes whose details sheets are open, one per process, so a read
//! stuck on a process's memory lock or on a stopped mount holds up only that process's sheet.
//!
//! A thread whose process is no longer watched ends once its read returns. One stuck for good stays
//! and counts towards [`MAX_THREADS`]; its process, watched again, waits for it rather than
//! starting another.
//!
//! The machine's socket list is read on these threads too, once per sample by the first that needs
//! it.

use std::collections::HashMap;
use std::io;
use std::sync::mpsc::{Receiver, Sender, SyncSender, TrySendError, channel, sync_channel};
use std::sync::{Arc, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::Key;
use crate::details::read::Reading;
use crate::sockets::Socket;

pub const WAIT: Duration = Duration::from_millis(200);
pub const MAX_THREADS: usize = 16;

#[derive(Clone, Debug, Default)]
pub struct Tick {
    /// Seconds since boot.
    pub uptime: u64,
    /// The sample's socket list, for a sheet showing its Files and network tab.
    pub sockets: Option<Arc<Sockets>>,
    pub memory: bool,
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
        Sockets { list, listed: OnceLock::new() }
    }

    /// A call made while another thread lists the sockets waits for that list.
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

    pub fn all(&self) -> &[Socket] {
        &self.listed().all
    }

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
        Watcher { read, threads: HashMap::new(), watched: Vec::new(), out, got }
    }

    /// Starts the missing threads; returns the keys asked, which [`Self::collect`] waits for.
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

    /// None where the system refuses a thread, so the next sample tries again.
    fn spawn(&self, key: Key) -> Option<Thread> {
        let (ask, asks) = sync_channel::<Tick>(1);
        let read = Arc::clone(&self.read);
        let out = self.out.clone();
        let handle = (std::thread::Builder::new().name("details".into()))
            .spawn(move || {
                for tick in asks {
                    if out.send((key, read(key, tick))).is_err() {
                        return;
                    }
                }
            })
            .inspect_err(|e| log::warn!("no thread to read process {}: {e}", key.0))
            .ok()?;
        Some(Thread { ask: Some(ask), handle })
    }

    /// The newest reading per process still watched: those `asked`, waited for until `until`, and
    /// any that came late since the last call.
    pub fn collect(&mut self, asked: &[Key], until: Instant) -> HashMap<Key, Option<Reading>> {
        let mut waiting = asked.to_vec();
        let mut got = HashMap::new();
        loop {
            let next = match self.got.try_recv() {
                Ok(r) => Some(r),
                Err(_) if waiting.is_empty() => None,
                Err(_) => {
                    (self.got).recv_timeout(until.saturating_duration_since(Instant::now())).ok()
                }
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
