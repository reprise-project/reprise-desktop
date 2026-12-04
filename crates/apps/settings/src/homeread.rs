//! Settings' worker for the files under home, which may lie on a network mount that stopped
//! answering, and the reads it hands the loop late: config.toml, the theme folders, the autostart
//! folders, the Cursor page's pointers, the proxy file, the Quick Launch folder and the programs'
//! desktop entries.

use crate::SettingsApp;
use crate::cursors::Pointers;
use crate::linkhost::Links;
use crate::registry::{Page, ThemeRow};
use crate::{quickpage, winstate};
use repriseapp::Waker;
use reprisekit::raster::Canvas;
use reprisexdg::worker::Worker;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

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
    pub(crate) themes: Late<Themes>,
    /// The picture the compositor's state file says its slideshow shows.
    pub(crate) slide: Late<Option<std::path::PathBuf>>,
    /// displays.toml: whether it is there and its text, read after `DisplayHost::layouts_marks`
    /// marks.
    pub(crate) layouts: Late<(u64, (bool, String))>,
    /// The sheet's state file and the compositor's slideshow picture, read at start.
    pub(crate) state: Late<(winstate::Saved, Option<std::path::PathBuf>)>,
    /// The proxy file's variables.
    pub(crate) proxy: Late<Vec<(String, String)>>,
    /// The Quick Launch folder's buttons, and the file whose button to pick.
    pub(crate) quick: Late<(Option<String>, Vec<quickpage::Launcher>)>,
    pub(crate) links: Late<Links>,
    /// The names of the programs the sheet binds, by app id.
    pub(crate) app_names: Late<HashMap<String, String>>,
}

/// What the sheet changed in its state file before the start's read of it landed.
#[derive(Default)]
pub(crate) struct StateEdits {
    /// The custom-colour slots edited.
    pub(crate) colors: [bool; reprisekit::controls::colordlg::CUSTOM],
    /// A slideshow folder was kept.
    pub(crate) slideshow: bool,
}

/// The installed themes the Fonts and Icons, Cursor and Sound pages offer, from folders under
/// home among others, and whether a Qt tool is on `PATH`.
#[derive(Default)]
pub(crate) struct Themes {
    pub(crate) icons: Vec<ThemeRow>,
    pub(crate) gtk: Vec<String>,
    pub(crate) qt_tools: bool,
    pub(crate) cursors: Vec<String>,
    pub(crate) sounds: Vec<String>,
}

impl Themes {
    pub(crate) fn read() -> Themes {
        Themes {
            icons: crate::icon_themes(),
            gtk: crate::gtk_themes(),
            qt_tools: crate::qt_tools(),
            cursors: crate::cursors::themes(),
            sounds: repriseaudio::sounds::themes(&repriseaudio::sounds::sound_dirs()),
        }
    }
}

/// A worker for the files under home that wakes the loop through `wake` after each job, once
/// the loop set it.
pub(crate) fn worker(wake: &Arc<OnceLock<Waker>>) -> Worker {
    let wake = wake.clone();
    Worker::waking("settings-home", move || {
        if let Some(w) = wake.get() {
            w.wake();
        }
    })
}

/// [`SettingsApp::ask_home`] on `home`, the answer past [`HOME_WAIT`] landing in `slot`.
pub(crate) fn ask<T: Send + 'static>(
    home: &Worker,
    key: &'static str,
    slot: &Late<T>,
    job: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    let landing = slot.clone();
    let land = move |v| *landing.lock().unwrap_or_else(PoisonError::into_inner) = Some(v);
    let answer = home.ask_or_leave(key, HOME_WAIT, job, land);
    if answer.is_some() {
        take(slot);
    }
    answer
}

fn take<T>(late: &Late<T>) -> Option<T> {
    late.lock().unwrap_or_else(PoisonError::into_inner).take()
}

impl SettingsApp {
    /// The sheet's state file at `state` and the compositor's slideshow picture in `compositor`.
    /// Past [`HOME_WAIT`] the sheet opens at its default size on its first page, and the file
    /// lands through [`SettingsApp::state_read`].
    pub(crate) fn read_state(
        &mut self,
        state: std::path::PathBuf,
        compositor: std::path::PathBuf,
    ) -> (winstate::Saved, Option<std::path::PathBuf>) {
        let read = move || {
            let slide_now = repriseconf::slideshow_picture(&compositor);
            (winstate::read_all(&state), slide_now)
        };
        let slot = self.late.state.clone();
        if let Some(kept) = ask(self.home(), "state", &slot, read) {
            return kept;
        }
        log::warn!("the state files do not answer; the sheet opens at its default size");
        self.state_unread = Some(StateEdits::default());
        // Taken as kept, so the sheet writes the state file only once the page moves.
        let first = winstate::Saved {
            page: Page::all().next(),
            ..Default::default()
        };
        (first, None)
    }

    /// The state file's read landed past the start's wait: its custom colours, with the slots
    /// edited since written onto them, and its slideshow folder unless one was kept since.
    pub(crate) fn state_read(&mut self, saved: winstate::Saved) {
        let Some(edits) = self.state_unread.take() else {
            return;
        };
        let mut colors = saved.custom_colors;
        for (i, _) in edits.colors.iter().enumerate().filter(|(_, e)| **e) {
            colors[i] = self.custom_colors[i];
        }
        self.custom_colors = colors;
        if let Some((d, ..)) = &mut self.color_dlg {
            d.dlg.custom = colors;
        }
        if edits.colors.contains(&true)
            && let Some(path) = &self.state_path
        {
            winstate::save_custom_colors(path, &colors);
        }
        if !edits.slideshow {
            self.last_slideshow = saved.slideshow;
        }
    }

    /// The worker that reads and writes files under home, waking the loop after each job once
    /// the loop runs.
    pub(crate) fn home(&mut self) -> &Worker {
        let wake = self.home_wake.clone();
        self.home.get_or_insert_with(|| worker(&wake))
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
        ask(self.home(), key, &slot, job)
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
        if let Some((saved, _)) = take(&self.late.state) {
            self.state_read(saved);
            changed = true;
        }
        if let Some(themes) = take(&self.late.themes) {
            self.themes_read(&themes);
            changed = true;
        }
        if let Some(read) = take(&self.late.layouts) {
            // A waiting Use My Display Settings outlasts reads asked before it; the read it waits
            // on, or a later one, runs it, unless the sheet's own Save or Forget made it stale.
            let login_due = (self.display.login_due).filter(|&due| read.0 >= due);
            if login_due.is_some() {
                self.display.login_due = None;
            }
            if self.layouts_read(read) {
                self.layouts_landed();
                if login_due.is_some() {
                    self.login_use_displays();
                }
                changed = true;
            } else if login_due.is_some() {
                log::info!("Use My Display Settings is dropped: the saved layouts changed");
            }
        }
        if let Some(now) = take(&self.late.slide) {
            changed |= self.slide_read(now);
        }
        if let Some(pointers) = take(&self.late.pointers) {
            self.pointers = Some(pointers);
            self.preview_for = None;
            changed = true;
        }
        if let Some(vars) = take(&self.late.proxy) {
            self.proxy_read(vars);
            changed = true;
        }
        if let Some((file, quick)) = take(&self.late.quick) {
            self.quick_listed(file.as_deref(), quick);
            changed = true;
        }
        if let Some(links) = take(&self.late.links) {
            self.links = links;
            self.show_links();
            changed = true;
        }
        if let Some(names) = take(&self.late.app_names) {
            self.app_names = names;
            self.fill_shortcuts();
            changed = true;
        }
        changed
    }

    /// Fills the theme lists of the pages offering installed themes from `themes`, in place, so
    /// the focus, a caret, an open list and the page's scroll stay, with the values the sheet
    /// holds.
    pub(crate) fn themes_read(&mut self, themes: &Themes) {
        let a = self.area();
        let pages = [
            (
                Page::FontsAndIcons,
                crate::pages::fonts_and_icons(a, &themes.icons, &themes.gtk, themes.qt_tools),
            ),
            (Page::Cursor, crate::pages::cursor(a, &themes.cursors)),
            (Page::Sound, crate::pages::sound(a, &themes.sounds)),
        ];
        for (p, page) in pages {
            let shown = &mut self.sheet.pages[p.index()];
            shown.refill_lists(&page);
            crate::pages::write_form(shown, &self.want);
        }
        crate::pages::follow(&mut self.sheet, &self.want);
        // The Sound page's Audio Devices... greys without a shown entry.
        self.show_links();
        self.preview_for = None;
    }
}
