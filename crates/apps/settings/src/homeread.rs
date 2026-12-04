//! Settings' worker for the files under home, which may lie on a network mount that stopped
//! answering, and the reads it hands the loop late: config.toml, the autostart folders and the
//! Cursor page's pointers.

use crate::SettingsApp;
use crate::cursors::Pointers;
use reprisekit::raster::Canvas;
use std::sync::{Arc, Mutex, PoisonError};

/// How long the loop waits for a read under home before it goes on without it. Tests wait as
/// long as it takes.
pub(crate) const HOME_WAIT: std::time::Duration = if cfg!(test) {
    std::time::Duration::from_secs(60)
} else {
    repriseapp::listjob::WAIT
};

/// A read that missed its wait, once it lands.
type Late<T> = Arc<Mutex<Option<T>>>;

/// The reads [`SettingsApp::ask_home`] left to land on a wake.
#[derive(Default)]
pub(crate) struct LateReads {
    /// config.toml as read after [`LateReads::config_writes`] writes.
    pub(crate) config: Late<(u64, std::io::Result<String>)>,
    /// The sheet's own writes of config.toml so far: a late read from before the last one is
    /// older than what the sheet holds.
    pub(crate) config_writes: u64,
    pub(crate) entries: Late<Vec<reprisefs::autostart::Entry>>,
    pub(crate) pointers: Late<(Pointers, Vec<Option<Canvas>>)>,
}

fn take<T>(late: &Late<T>) -> Option<T> {
    late.lock().unwrap_or_else(PoisonError::into_inner).take()
}

impl SettingsApp {
    /// The worker that reads and writes files under home, waking the loop after each job once
    /// the loop runs.
    pub(crate) fn home(&mut self) -> &reprisexdg::worker::Worker {
        let wake = self.home_wake.clone();
        self.home.get_or_insert_with(|| {
            reprisexdg::worker::Worker::waking("settings-home", move || {
                if let Some(w) = wake.get() {
                    w.wake();
                }
            })
        })
    }

    /// `job`'s answer if it comes within [`HOME_WAIT`]; past it None, and the answer lands in
    /// `late` for [`SettingsApp::take_late_reads`]. An answer in time drops one that landed late
    /// before it. `key` names the read, one per `late`: while home is stuck a later ask with the
    /// same key replaces the one left behind.
    pub(crate) fn ask_home<T: Send + 'static>(
        &mut self,
        key: &'static str,
        late: impl FnOnce(&LateReads) -> &Late<T>,
        job: impl FnOnce() -> T + Send + 'static,
    ) -> Option<T> {
        let slot = late(&self.late).clone();
        let landing = slot.clone();
        let land = move |v| *landing.lock().unwrap_or_else(PoisonError::into_inner) = Some(v);
        let answer = self.home().ask_or_leave(key, HOME_WAIT, job, land);
        if answer.is_some() {
            take(&slot);
        }
        answer
    }

    /// On a wake: takes in the reads that landed late. Whether the sheet changed.
    pub(crate) fn take_late_reads(&mut self) -> bool {
        let mut changed = false;
        if let Some((writes, text)) = take(&self.late.config)
            && writes == self.late.config_writes
        {
            changed |= self.config_read(text);
        }
        if let Some(entries) = take(&self.late.entries) {
            self.scanned(entries);
            changed = true;
        }
        if let Some(pointers) = take(&self.late.pointers) {
            self.pointers = Some(pointers);
            self.preview_for = None;
            changed = true;
        }
        changed
    }
}
