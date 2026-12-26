//! The notes under two check boxes on what they need installed, localsearch and
//! evolution-data-server, each read off the loop once its page first opens.

use crate::registry::{self, Page};
use crate::{SettingsApp, pages};
use repriseapp::listjob::landed;
use std::sync::mpsc::Receiver;

#[derive(Default)]
pub(crate) struct Installed {
    asked: bool,
    pub(crate) job: Option<Receiver<bool>>,
}

impl SettingsApp {
    pub(crate) fn ensure_installed(&mut self) {
        let open = registry::open(&self.sheet);
        if open == Page::Search && !std::mem::replace(&mut self.contents.asked, true) {
            self.contents.job = self.spawn_outside(|| {
                let conn = reprisebus::session();
                conn.is_ok_and(|c| reprisebus::wait(reprisebus::localsearch::installed(&c)))
            });
        }
        if open == Page::Taskbar && !std::mem::replace(&mut self.events.asked, true) {
            self.events.job = self.spawn_outside(|| {
                let conn = reprisebus::session();
                conn.is_ok_and(|c| reprisebus::wait(reprisebus::eds::installed(&c)))
            });
        }
    }

    /// True when a page changed.
    pub(crate) fn installed_done(&mut self) -> bool {
        let contents = landed(&mut self.contents.job, || false);
        if let Some(installed) = contents {
            pages::show_contents(&mut self.sheet.pages[Page::Search.index()], installed);
        }
        let events = landed(&mut self.events.job, || false);
        if let Some(installed) = events {
            pages::show_events(&mut self.sheet.pages[Page::Taskbar.index()], installed);
        }
        contents.is_some() || events.is_some()
    }
}
