//! The Magnifier and Filters page's screen reader check boxes. Both act at once; whether Orca runs
//! is polled every [`POLL`] while the page shows.

use crate::homeread::Then;
use crate::registry::Page;
use crate::{SettingsApp, autostart, magnifierpage};
use repriseapp::listjob::landed;
use reprisefs::screenreader::{self, Stopped};
use reprisekit::{ioerr, tr};
use std::time::Duration;

const POLL: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Reader {
    pub(crate) installed: bool,
    pub(crate) running: bool,
}

/// The state afterwards, and what to tell when the switch failed.
pub(crate) struct Reading {
    pub(crate) reader: Reader,
    pub(crate) failed: Option<String>,
}

fn read() -> Reader {
    Reader { installed: screenreader::installed(), running: !screenreader::running().is_empty() }
}

/// Start the reader in its app scope, or end every copy, then read back once that had a [`POLL`]
/// to show.
fn switch(on: bool) -> Reading {
    let failed = if on {
        let argv = [screenreader::PROGRAM.into()];
        let started = repriseapp::spawn_in(&argv, None, Some(&screenreader::APP));
        std::thread::sleep(POLL);
        started.err().map(|e| tr!("readerhost-not-started", why = ioerr::start_why(&e)))
    } else {
        (screenreader::stop(POLL) == Stopped::StillRuns).then(|| tr!("readerhost-not-stopped"))
    };
    Reading { reader: read(), failed }
}

impl SettingsApp {
    pub(crate) fn ensure_reader(&mut self) {
        if self.reader_job.is_none() {
            self.read_reader(Duration::ZERO);
        }
    }

    fn read_reader(&mut self, delay: Duration) {
        if self.polls(Page::MagnifierFilters) {
            self.reader_job = self.spawn_outside(move || {
                std::thread::sleep(delay);
                Reading { reader: read(), failed: None }
            });
        }
    }

    /// True when the page changed.
    pub(crate) fn reader_done(&mut self) -> bool {
        let lost = || Reading { reader: self.reader, failed: None };
        let Some(done) = landed(&mut self.reader_job, lost) else {
            return false;
        };
        self.reader_switching = false;
        if let Some(why) = &done.failed {
            self.fail(why);
        }
        self.reader = done.reader;
        let changed = self.show_reader();
        self.read_reader(POLL);
        changed
    }

    /// A poll under way is dropped, since it may have read the state from before; a click while a
    /// switch runs is undone.
    pub(crate) fn reader_toggled(&mut self) {
        if self.reader_switching {
            self.show_reader();
            return;
        }
        let page = &self.sheet.pages[Page::MagnifierFilters.index()];
        let on = page.checked(magnifierpage::READER) == Some(true);
        self.reader.running = on;
        self.reader_switching = true;
        self.reader_job = self.spawn_outside(move || switch(on));
    }

    /// Hides or shows the reader's autostart entry; [`SettingsApp::reader_logon_set`] takes the
    /// write when it lands.
    pub(crate) fn reader_logon_toggled(&mut self) {
        let page = &self.sheet.pages[Page::MagnifierFilters.index()];
        let on = page.checked(magnifierpage::READER_LOGON) == Some(true);
        let dir = self.user_autostart();
        let home = self.autostart_home.clone();
        let desktops = self.desktops.clone();
        let config_dirs = self.autostart_config_dirs.clone();
        let units = self.session_units.clone();
        // Scanned in the job: a click queued behind a write still out acts on what that wrote.
        let set = move || {
            let entries = crate::apply::startup_entries(&config_dirs, &home, &units);
            autostart::set_reader_at_logon(&dir, &entries, on, &desktops, &config_dirs)
        };
        self.reader_logon_due = Some(on);
        let what = "the screen reader's autostart entry".to_string();
        if let Some(set) = self.write_on_home(what, Then::ReaderLogon, set) {
            self.reader_logon_set(set);
        }
    }

    /// Once no other write is out, the list is read again and the page shows it.
    pub(crate) fn reader_logon_set(&mut self, set: std::io::Result<()>) {
        if let Err(e) = set {
            log::warn!("screen reader autostart: {e}");
            // A close held for the write shows the sheet again, under its box.
            self.stay_open();
            let name = tr!("magnifierpage-screen-reader");
            let why = ioerr::why_ended(&e);
            let folder = self.user_autostart().display().to_string();
            self.fail(&tr!(
                "apply-the-autostart-entry-could-not-be",
                name = name,
                folder = folder,
                why = why
            ));
        }
        if self.writes.reader_logon_out() > 0 {
            return;
        }
        self.reader_logon_due = None;
        self.rescan();
        self.show_reader();
    }

    /// A choice still being written stands in for the autostart entries. True when the page
    /// changed.
    pub(crate) fn show_reader(&mut self) -> bool {
        let at_logon = (self.reader_logon_due)
            .unwrap_or_else(|| autostart::reader_at_logon(&self.entries, &self.desktops));
        magnifierpage::show_reader(
            &mut self.sheet.pages[Page::MagnifierFilters.index()],
            self.reader.installed,
            self.reader.running,
            at_logon,
        )
    }
}
