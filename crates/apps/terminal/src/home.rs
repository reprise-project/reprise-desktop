//! The files Terminal keeps under home, which may lie on a network mount that stopped answering:
//! the settings file and the window's state file are read and written on a worker of their own.
//! The loop waits [`WAIT`] at most; a settings read past it is taken on the wake it lands on.

use crate::settings::{self, Settings, State};
use reprisexdg::worker::Worker;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, SystemTime};

/// How long the loop waits on a file under home before it goes on without it. Tests wait as long
/// as it takes.
pub(crate) const WAIT: Duration = if cfg!(test) {
    Duration::from_secs(60)
} else {
    reprisexdg::worker::WAIT
};

/// A look at the settings file: its mtime, and its settings when that is not the mtime last
/// loaded (none for a missing file).
pub(crate) struct Read {
    pub(crate) mtime: Option<SystemTime>,
    pub(crate) settings: Option<Result<Settings, String>>,
    /// [`Home::writes`] when it was asked.
    writes: u64,
}

pub(crate) struct Home {
    worker: Worker,
    wake: Arc<OnceLock<repriseapp::Waker>>,
    late: Arc<Mutex<Option<Read>>>,
    /// Terminal's own writes of the settings file so far: a late read asked before the last one
    /// is older than the settings in force.
    writes: u64,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn mtime(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

impl Home {
    pub(crate) fn new() -> Home {
        let wake: Arc<OnceLock<repriseapp::Waker>> = Arc::default();
        let waker = wake.clone();
        Home {
            worker: Worker::waking("terminal-home", move || {
                if let Some(w) = waker.get() {
                    w.wake();
                }
            }),
            wake,
            late: Arc::default(),
            writes: 0,
        }
    }

    /// Lets the worker wake the loop, and wakes it for a read that landed before the loop ran.
    pub(crate) fn start(&self, waker: &repriseapp::Waker) {
        let _ = self.wake.set(waker.clone());
        if lock(&self.late).is_some() {
            waker.wake();
        }
    }

    /// The settings file at `path`, read if its mtime is not `loaded`. Past [`WAIT`] None, and
    /// the read lands for [`Home::take_late`].
    pub(crate) fn read_settings(&self, path: &Path, loaded: Option<SystemTime>) -> Option<Read> {
        let (path, writes) = (path.to_path_buf(), self.writes);
        let late = self.late.clone();
        let read = move || {
            let mtime = mtime(&path);
            let settings = (mtime.is_some() && mtime != loaded).then(|| settings::try_load(&path));
            Read {
                mtime,
                settings,
                writes,
            }
        };
        let land = move |r| *lock(&late) = Some(r);
        let answer = self.worker.ask_or_leave("settings", WAIT, read, land);
        if answer.is_some() {
            // A read that landed from an earlier ask is older than this answer.
            lock(&self.late).take();
        }
        answer
    }

    /// The settings read that landed past its wait, unless Terminal wrote the file since it was
    /// asked.
    pub(crate) fn take_late(&self) -> Option<Read> {
        lock(&self.late).take().filter(|r| r.writes == self.writes)
    }

    /// Writes `s` to `path`; the file's mtime once written, None when that took past [`WAIT`].
    pub(crate) fn write_settings(&mut self, path: PathBuf, s: Settings) -> Option<SystemTime> {
        self.writes += 1;
        let write = move || {
            if let Err(e) = settings::try_load(&path) {
                log::warn!(
                    "{}: replacing a file that did not load ({e})",
                    path.display()
                );
            }
            if let Err(e) = settings::save(&path, &s) {
                log::warn!("{}: {e}", path.display());
            }
            mtime(&path)
        };
        let written = self.worker.run(WAIT, write);
        if written.is_none() {
            log::warn!("home does not answer; the settings are written once it does");
        }
        written.flatten()
    }

    /// The window's state kept at `path`; None past [`WAIT`].
    pub(crate) fn state(&self, path: &Path) -> Option<State> {
        let path = path.to_path_buf();
        let kept = self.worker.ask(WAIT, move || State::load(&path));
        if kept.is_none() {
            log::warn!("home does not answer; the window opens at its default size");
        }
        kept
    }

    /// Keeps `state` at `path`, waiting [`WAIT`] at most.
    pub(crate) fn save_state(&self, path: &Path, state: State) {
        let path = path.to_path_buf();
        self.worker.run(WAIT, move || state.save(&path));
    }

    /// Whether every job asked of home, read or write, has been done.
    pub(crate) fn idle(&self) -> bool {
        self.worker.idle()
    }

    /// Holds the worker on a job it gave up on, as a home that stopped answering; the returned
    /// sender lets it go.
    #[cfg(test)]
    pub(crate) fn stop(&self) -> std::sync::mpsc::Sender<()> {
        let (go, gate) = std::sync::mpsc::channel::<()>();
        let held = self.worker.send(move || {
            let _ = gate.recv();
        });
        assert_eq!(held.wait(Duration::ZERO), None);
        go
    }
}
