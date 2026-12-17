//! The Magnifier and Filters page's screen reader check boxes. Whether Orca is installed and running
//! is read off the loop while the page shows, again every [`POLL`]; both boxes act at once.

use crate::homeread::Then;
use crate::registry::{self, Page};
use crate::{SettingsApp, autostart, magnifierpage, take};
use reprisefs::screenreader;
use reprisekit::tr;
use std::time::Duration;

const POLL: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Reader {
    pub(crate) installed: bool,
    pub(crate) running: bool,
}

/// A read or a switch off the loop: the state afterwards, and what to tell when the switch failed.
pub(crate) struct Reading {
    pub(crate) reader: Reader,
    pub(crate) failed: Option<String>,
}

fn read() -> Reader {
    Reader {
        installed: screenreader::installed(),
        running: !screenreader::running().is_empty(),
    }
}

/// Start the reader in its app scope, or ask every copy to quit, then read back after a [`POLL`].
fn switch(on: bool) -> Reading {
    let failed = if on {
        let argv = [screenreader::PROGRAM.into()];
        repriseapp::spawn_in(&argv, None, Some(&screenreader::APP))
            .err()
            .map(|e| tr!("readerhost-not-started", why = e.to_string()))
    } else {
        screenreader::stop(&screenreader::running());
        None
    };
    std::thread::sleep(POLL);
    Reading {
        reader: read(),
        failed,
    }
}

impl SettingsApp {
    /// Read the reader off the loop when the page opens; [`SettingsApp::reader_done`] goes on
    /// polling while it stays open.
    pub(crate) fn ensure_reader(&mut self) {
        if registry::open(&self.sheet) == Page::MagnifierFilters && self.reader_job.is_none() {
            self.start_reader(|| Reading {
                reader: read(),
                failed: None,
            });
        }
    }

    /// A read or a switch finished: show it, and poll again while the page is open. True when the
    /// page changed.
    pub(crate) fn reader_done(&mut self) -> bool {
        let Some(rx) = &self.reader_job else {
            return false;
        };
        let done = match take(rx) {
            Ok(None) => return false,
            Ok(Some(r)) => r,
            Err(()) => Reading {
                reader: self.reader,
                failed: None,
            },
        };
        self.reader_job = None;
        self.reader_switching = false;
        if let Some(why) = &done.failed {
            self.fail(why);
        }
        self.reader = done.reader;
        let changed = self.show_reader();
        if registry::open(&self.sheet) == Page::MagnifierFilters {
            self.start_reader(|| {
                std::thread::sleep(POLL);
                Reading {
                    reader: read(),
                    failed: None,
                }
            });
        }
        changed
    }

    /// Use the screen reader moved. A poll under way is dropped, since it may have read the
    /// state from before; a click while a switch runs is undone, since that switch's read is due.
    pub(crate) fn reader_toggled(&mut self) {
        if self.reader_switching {
            self.show_reader();
            return;
        }
        let page = &self.sheet.pages[Page::MagnifierFilters.index()];
        let on = page.checked(magnifierpage::READER) == Some(true);
        self.reader.running = on;
        self.reader_switching = true;
        self.start_reader(move || switch(on));
    }

    /// Start the screen reader when I log on moved: hide or show its autostart entry on home,
    /// a write a close holds past its wait, [`SettingsApp::reader_logon_set`] when it lands.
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

    /// A write of the reader's autostart entry landed: a failure says so. Once no other is out,
    /// the list is read again and the page shows it.
    pub(crate) fn reader_logon_set(&mut self, set: std::io::Result<()>) {
        if let Err(e) = set {
            log::warn!("screen reader autostart: {e}");
            // A close held for the write shows the sheet again, under its box.
            self.closing = false;
            self.close_by = None;
            self.fail(&tr!("readerhost-the-autostart-entry-could-not-be"));
        }
        if self.writes.reader_logon_out() > 0 {
            return;
        }
        self.reader_logon_due = None;
        self.rescan();
        self.show_reader();
    }

    /// Put the reader as last read, and its autostart entries or the choice still being written,
    /// on the page. True when the page changed.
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

    #[cfg(not(test))]
    fn start_reader(&mut self, job: impl FnOnce() -> Reading + Send + 'static) {
        self.reader_job = Some(self.spawn(job));
    }

    /// Tests feed `reader_job` themselves, so nothing walks `/proc` or starts a reader.
    #[cfg(test)]
    fn start_reader(&mut self, _: impl FnOnce() -> Reading + Send + 'static) {}
}
