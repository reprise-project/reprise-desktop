//! The settings and state files, read and written on a worker, since home may lie on a network
//! mount that stopped answering. The loop waits [`WAIT`] at most.

use crate::settings::{self, Settings, State};
use crate::sshhosts;
use reprisexdg::worker::Worker;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, SystemTime};

pub(crate) const WAIT: Duration = if cfg!(test) {
    Duration::from_secs(60)
} else {
    reprisexdg::worker::WAIT
};

/// The settings are None when the mtime is the one last loaded or the file is missing.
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
    /// Terminal's own writes so far: a read asked before the last one is older than the settings in
    /// force.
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

    /// Also wakes the loop for a read that landed before it ran.
    pub(crate) fn start(&self, waker: &repriseapp::Waker) {
        let _ = self.wake.set(waker.clone());
        if lock(&self.late).is_some() {
            waker.wake();
        }
    }

    /// None past [`WAIT`]; the read then lands for [`Home::take_late`].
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

    /// None when Terminal wrote the file since the read was asked.
    pub(crate) fn take_late(&self) -> Option<Read> {
        lock(&self.late).take().filter(|r| r.writes == self.writes)
    }

    /// The file's mtime once written, None past [`WAIT`].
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

    /// None past [`WAIT`].
    pub(crate) fn state(&self, path: &Path) -> Option<State> {
        let path = path.to_path_buf();
        let kept = self.worker.ask(WAIT, move || State::load(&path));
        if kept.is_none() {
            log::warn!("home does not answer; the window opens at its default size");
        }
        kept
    }

    /// Waits [`WAIT`] at most.
    pub(crate) fn save_state(&self, path: &Path, state: State) {
        let path = path.to_path_buf();
        self.worker.run(WAIT, move || state.save(&path));
    }

    /// The hosts of the `config` in `dir`, none past [`WAIT`].
    pub(crate) fn ssh_hosts(&self, dir: PathBuf) -> Vec<String> {
        let hosts = self.worker.ask(WAIT, move || sshhosts::read(&dir));
        hosts.unwrap_or_else(|| {
            log::warn!("home does not answer; the New Tab menu lists no ssh hosts");
            Vec::new()
        })
    }

    /// True past [`WAIT`] too: a shell that then does not start leaves the login shell.
    pub(crate) fn has_program(&self, name: &str) -> bool {
        let name = name.to_owned();
        let found = move || reprisefs::autostart::find_program(&name).is_some();
        self.worker.ask(WAIT, found).unwrap_or(true)
    }

    pub(crate) fn idle(&self) -> bool {
        self.worker.idle()
    }

    /// Holds the worker as a home that stopped answering, until the sender is dropped or used.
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
