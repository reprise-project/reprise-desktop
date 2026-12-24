//! The settings and state files, read and written on a worker, since home may lie on a network
//! mount that stopped answering. The loop waits [`WAIT`] at most.

use crate::settings::{self, Change, Loaded, Settings, State, Unread};
use crate::sshhosts;
use reprisekit::ioerr;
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
    /// None for a file that cannot be read too: the next read tries it again, as what makes it
    /// readable may leave its mtime alone.
    pub(crate) mtime: Option<SystemTime>,
    pub(crate) settings: Option<Result<Loaded, Unread>>,
    /// [`Home::writes`] when it was asked.
    writes: u64,
}

pub(crate) enum Write {
    /// The settings the file now holds, and its mtime.
    Done(Settings, Option<SystemTime>),
    /// [`Home::failed`] has the change back.
    Failed,
    /// Past [`WAIT`].
    Late,
}

pub(crate) struct Home {
    worker: Worker,
    wake: Arc<OnceLock<repriseapp::Waker>>,
    late: Arc<Mutex<Option<Read>>>,
    failed: Arc<Mutex<Vec<(Change, String)>>>,
    /// Terminal's own writes so far: a read asked before the last one is older than the settings in
    /// force.
    writes: u64,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// None when the file is missing or cannot be looked at.
pub(crate) fn mtime(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// Keeps a file that did not read whole, or loses a value the sheet did not show, beside the new
/// one; without that copy nothing is written.
fn written(
    path: &Path,
    change: &Change,
    live: Settings,
) -> Result<(Settings, Option<SystemTime>), String> {
    let (settings, keep) = match settings::try_load(path) {
        Ok(None) => (live, false),
        Ok(Some(l)) => (
            change.onto(&l.over(&live)),
            !l.dropped.is_empty() || change.hides(&l.settings),
        ),
        Err(Unread::Line(_)) => (live, true),
        Err(Unread::File(why)) => return Err(why),
    };
    let kept = match keep {
        true => repriseconf::keep_bad(path).map(drop),
        false => Ok(()),
    };
    kept.and_then(|()| settings::save(path, &settings))
        .map_err(|e| ioerr::why(&e))?;
    Ok((settings, mtime(path)))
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
            failed: Arc::default(),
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
            let settings = match mtime.is_some() && mtime == loaded {
                true => Ok(None),
                false => settings::try_load(&path),
            };
            Read {
                mtime: mtime.filter(|_| !matches!(settings, Err(Unread::File(_)))),
                settings: settings.transpose(),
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

    /// Writes `change` onto the settings the file holds by then, or `live` when it holds none.
    pub(crate) fn write_settings(
        &mut self,
        path: PathBuf,
        change: Change,
        live: Settings,
    ) -> Write {
        self.writes += 1;
        let failed = self.failed.clone();
        let write = move || {
            // Another Terminal may write its change at the same moment.
            let written = reprisefs::ops::locked_with(&path, || written(&path, &change, live))
                .unwrap_or_else(|e| Err(ioerr::why(&e)));
            let refused = |why| {
                log::warn!("{}: not written: {why}", path.display());
                lock(&failed).push((change, why));
            };
            written.map_err(refused).ok()
        };
        match self.worker.run(WAIT, write) {
            Some(Some((settings, mtime))) => Write::Done(settings, mtime),
            Some(None) => Write::Failed,
            None => {
                log::warn!("home does not answer; the settings are written once it does");
                Write::Late
            }
        }
    }

    /// The changes that were not written, late ones too, and why.
    pub(crate) fn failed(&self) -> Vec<(Change, String)> {
        std::mem::take(&mut *lock(&self.failed))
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
