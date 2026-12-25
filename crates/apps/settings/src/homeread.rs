//! Settings' worker for the files under home, which may lie on a network mount that stopped
//! answering: the reads that land late and the writes past their wait, each taken in as it lands. A
//! close waits for the writes for up to its own wait.

use crate::SettingsApp;
use crate::registry::{Page, ThemeRow};
use crate::winstate;
use repriseapp::Waker;
use repriseaudio::sounds::EventSounds;
use reprisebus::mutex::lock;
use reprisexdg::worker::{Answer, Worker};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::mpsc::TryRecvError;
use std::sync::{Arc, Mutex, OnceLock};

/// How long the loop waits for a read under home. Tests wait as long as it takes.
pub(crate) const HOME_WAIT: std::time::Duration =
    if cfg!(test) { std::time::Duration::from_secs(60) } else { repriseapp::listjob::WAIT };

/// Not at all, as the Startup list is there without its marks. Tests see it with them.
pub(crate) const GONE_WAIT: std::time::Duration =
    if cfg!(test) { std::time::Duration::from_secs(60) } else { std::time::Duration::ZERO };

/// Takes a read that missed its wait into the sheet.
type Landing = Box<dyn FnOnce(&mut SettingsApp) + Send>;

/// The newest of each key, in the order they landed.
type Landed = Arc<Mutex<VecDeque<(&'static str, Landing)>>>;

/// The reads [`ask`] left to land on a wake.
#[derive(Default)]
pub(crate) struct LateReads {
    pub(crate) landed: Landed,
    /// The write jobs sent to home so far, which stamp each config.toml read.
    pub(crate) writes_sent: u64,
    /// The last write job taken in: a config.toml read stamped before it is older than the sheet.
    pub(crate) written: u64,
}

/// Writes on home the loop did not wait for, until they land.
#[derive(Default)]
pub(crate) struct HomeWrites {
    out: Vec<Out>,
    /// Keys set while its write was out go in the next one, so one write at a time queues behind a
    /// home that does not answer.
    state_due: winstate::Edits,
}

struct Out {
    /// For the log.
    what: String,
    then: Then,
    answer: Answer<std::io::Result<()>>,
}

pub(crate) enum Then {
    Log,
    /// Logs a failure; the keys set meanwhile go out next.
    State,
    /// [`SettingsApp::startup_added`] for the file Startup's Add... added.
    StartupAdded(PathBuf),
    ReaderLogon,
}

impl HomeWrites {
    /// Not landed or not sent.
    pub(crate) fn pending(&self) -> bool {
        !self.out.is_empty() || !self.state_due.is_empty()
    }

    /// For the log.
    pub(crate) fn pending_names(&self) -> String {
        let mut names: Vec<String> = self.out.iter().map(|o| o.what.clone()).collect();
        if !self.state_due.is_empty() {
            names.push(state_names(&self.state_due));
        }
        names.join("; ")
    }

    fn state_out(&self) -> bool {
        self.out.iter().any(|o| matches!(o.then, Then::State))
    }

    pub(crate) fn reader_logon_out(&self) -> usize {
        (self.out.iter()).filter(|o| matches!(o.then, Then::ReaderLogon)).count()
    }

    /// One that a close past its wait says it drops.
    pub(crate) fn asked_out(&self) -> bool {
        (self.out.iter()).any(|o| matches!(o.then, Then::StartupAdded(_) | Then::ReaderLogon))
    }
}

fn log_failed(what: &str, written: std::io::Result<()>) {
    if let Err(e) = written {
        log::warn!("{what} not written: {e}");
    }
}

fn state_names(edits: &winstate::Edits) -> String {
    format!("the state file's {}", edits.keys())
}

/// What the sheet changed in its state file before the start's read of it landed.
#[derive(Default)]
pub(crate) struct StateEdits {
    pub(crate) colors: [bool; reprisekit::controls::colordlg::CUSTOM],
    pub(crate) slideshow: bool,
}

/// What the pages offer from the theme folders, and whether a Qt tool and squeekboard are on
/// `PATH`.
#[derive(Default)]
pub(crate) struct Themes {
    pub(crate) icons: Vec<ThemeRow>,
    pub(crate) gtk: Vec<String>,
    pub(crate) qt_tools: bool,
    pub(crate) squeekboard: bool,
    pub(crate) cursors: Vec<String>,
    pub(crate) sounds: Vec<String>,
    pub(crate) sound_events: HashMap<String, EventSounds>,
}

impl Themes {
    pub(crate) fn read() -> Themes {
        Themes {
            icons: crate::icon_themes_in(&reprisekit::icontheme::IconTheme::default_roots()),
            gtk: crate::gtk_themes(),
            qt_tools: crate::qt_tools(),
            squeekboard: reprisefs::autostart::find_program(crate::autostart::OSK).is_some(),
            cursors: crate::cursors::themes(),
            ..Themes::sounds_in(&repriseaudio::sounds::sound_dirs())
        }
    }

    pub(crate) fn sounds_in(dirs: &[std::path::PathBuf]) -> Themes {
        let sounds = repriseaudio::sounds::themes(dirs);
        let sound_events = (sounds.iter())
            .map(|t| (t.clone(), repriseaudio::sounds::event_sounds(dirs, t)))
            .collect();
        Themes { sounds, sound_events, ..Themes::default() }
    }
}

/// Wakes the loop through `wake` after each job, once the loop set it.
pub(crate) fn worker(wake: &Arc<OnceLock<Waker>>) -> Worker {
    waking("settings-home", wake)
}

fn waking(name: &'static str, wake: &Arc<OnceLock<Waker>>) -> Worker {
    let wake = wake.clone();
    Worker::waking(name, move || {
        if let Some(w) = wake.get() {
            w.wake();
        }
    })
}

/// Past `wait` None, and [`SettingsApp::take_late_reads`] hands the answer to `land`; one in time
/// drops one that landed late before it.
pub(crate) fn ask<T: Send + 'static>(
    worker: &Worker,
    key: &'static str,
    wait: std::time::Duration,
    landed: &Landed,
    job: impl FnOnce() -> T + Send + 'static,
    land: fn(&mut SettingsApp, T),
) -> Option<T> {
    let late = landed.clone();
    let leave = move |v| {
        let mut landed = lock(&late);
        landed.retain(|(k, _)| *k != key);
        landed.push_back((key, Box::new(move |a| land(a, v))));
    };
    let answer = worker.ask_or_leave(key, wait, job, leave);
    if answer.is_some() {
        lock(landed).retain(|(k, _)| *k != key);
    }
    answer
}

impl SettingsApp {
    /// And the compositor's slideshow picture. Past [`HOME_WAIT`] the sheet opens at its default
    /// size on its first page, and the file lands through [`SettingsApp::state_read`].
    pub(crate) fn read_state(
        &mut self,
        state: std::path::PathBuf,
        compositor: std::path::PathBuf,
    ) -> (winstate::Saved, Option<std::path::PathBuf>) {
        let read = move || {
            let slide_now = repriseconf::slideshow_picture(&compositor);
            (winstate::read_all(&state), slide_now)
        };
        let land = |a: &mut SettingsApp, (saved, _)| a.state_read(saved);
        if let Some(kept) = self.ask_home("state", read, land) {
            return kept;
        }
        log::warn!("the state files do not answer; the sheet opens at its default size");
        self.state_unread = Some(StateEdits::default());
        // Taken as kept, so the sheet writes the state file only once the page moves.
        let first = winstate::Saved { page: Page::all().next(), ..Default::default() };
        (first, None)
    }

    /// After the start's wait: the slots edited since stay, as does a slideshow folder kept since.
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
        if edits.colors.contains(&true) {
            self.keep_state(|e| e.custom_colors(&colors));
        }
        if !edits.slideshow {
            self.last_slideshow = saved.slideshow;
        }
    }

    /// Without waiting. While a write is out the keys wait for it and go in the next one.
    pub(crate) fn keep_state(&mut self, edit: impl FnOnce(&mut winstate::Edits)) {
        edit(&mut self.writes.state_due);
        self.write_state();
    }

    fn write_state(&mut self) {
        if self.writes.state_out() || self.writes.state_due.is_empty() {
            return;
        }
        let edits = std::mem::take(&mut self.writes.state_due);
        let Some(path) = self.state_path.clone() else {
            return;
        };
        let what = state_names(&edits);
        let answer = self.home().send(move || winstate::write(&path, &edits));
        let then = Then::State;
        self.writes.out.push(Out { what, then, answer });
    }

    /// For a write that missed its wait; `what` names it for the log.
    pub(crate) fn write_landing(&mut self, what: String, answer: Answer<std::io::Result<()>>) {
        let then = Then::Log;
        self.writes.out.push(Out { what, then, answer });
    }

    /// The result if it lands within [`HOME_WAIT`]; past it, or at once while home is stuck, None,
    /// and [`SettingsApp::take_writes`] hands it to `then` once it lands. `what` names it for the
    /// log.
    pub(crate) fn write_on_home(
        &mut self,
        what: String,
        then: Then,
        job: impl FnOnce() -> std::io::Result<()> + Send + 'static,
    ) -> Option<std::io::Result<()>> {
        let home = self.home();
        let stuck = home.stuck();
        let answer = home.send(job);
        if let Some(written) = (!stuck).then(|| answer.wait(HOME_WAIT)).flatten() {
            return Some(written);
        }
        self.writes.out.push(Out { what, then, answer });
        None
    }

    /// A job that panicked lands failed.
    fn landed_writes(&mut self) -> Vec<(Out, std::io::Result<()>)> {
        let mut landed = Vec::new();
        let mut i = 0;
        while let Some(o) = self.writes.out.get(i) {
            let written = match o.answer.try_take() {
                Err(TryRecvError::Empty) => {
                    i += 1;
                    continue;
                }
                Ok(written) => written,
                Err(TryRecvError::Disconnected) => Err(std::io::Error::other("its job panicked")),
            };
            landed.push((self.writes.out.remove(i), written));
        }
        landed
    }

    /// On a wake: takes in the writes that landed, each as its [`Then`] says, and sends the state
    /// file's next write. Whether one landed.
    pub(crate) fn take_writes(&mut self) -> bool {
        let landed = self.landed_writes();
        let any = !landed.is_empty();
        for (o, written) in landed {
            match o.then {
                Then::StartupAdded(path) => self.startup_added(&path, written),
                Then::ReaderLogon => self.reader_logon_set(written),
                Then::Log | Then::State => log_failed(&o.what, written),
            }
        }
        if any && !self.writes_late() && !self.writes.asked_out() {
            self.late_told = false;
        }
        self.write_state();
        any
    }

    /// For a quit with no loop left to wake: waits until `by`, and only logs what fails or is
    /// dropped.
    pub(crate) fn flush_writes(&mut self, by: std::time::Instant) {
        loop {
            for (o, written) in self.landed_writes() {
                log_failed(&o.what, written);
            }
            self.write_state();
            let Some(o) = self.writes.out.first() else {
                break;
            };
            let left = by.saturating_duration_since(std::time::Instant::now());
            match o.answer.wait(left) {
                Some(written) => log_failed(&self.writes.out.remove(0).what, written),
                // A job that panicked, or landed as the wait ran out, is taken above.
                None if o.answer.finished() => {}
                // Past `by` the rest are dropped.
                None => break,
            }
        }
        if self.writes.pending() {
            log::error!(
                "settings: quit with writes home did not answer: {}",
                self.writes.pending_names()
            );
        }
    }

    /// Wakes the loop after each job once the loop runs.
    pub(crate) fn home(&mut self) -> &Worker {
        let wake = self.home_wake.clone();
        self.home.get_or_insert_with(|| worker(&wake))
    }

    /// No write and no close waits on it.
    pub(crate) fn programs(&mut self) -> &Worker {
        let wake = self.home_wake.clone();
        (self.programs).get_or_insert_with(|| waking("settings-programs", &wake))
    }

    /// [`ask`] on [`SettingsApp::home`] for [`HOME_WAIT`]. While home is stuck a later ask with the
    /// same `key` replaces the one left behind.
    pub(crate) fn ask_home<T: Send + 'static>(
        &mut self,
        key: &'static str,
        job: impl FnOnce() -> T + Send + 'static,
        land: fn(&mut SettingsApp, T),
    ) -> Option<T> {
        let landed = self.late.landed.clone();
        ask(self.home(), key, HOME_WAIT, &landed, job, land)
    }

    /// On a wake. Whether one landed.
    pub(crate) fn take_late_reads(&mut self) -> bool {
        let mut any = false;
        loop {
            // One at a time, as a landing's own read in time drops an older one still waiting here.
            let next = lock(&self.late.landed).pop_front();
            let Some((_, land)) = next else {
                return any;
            };
            land(self);
            any = true;
        }
    }

    /// In place, so the focus, a caret, an open list and the page's scroll stay.
    pub(crate) fn themes_read(&mut self, themes: &Themes) {
        self.osk_installed = themes.squeekboard;
        self.show_osk_note();
        let a = self.area();
        let pages = [
            (
                Page::FontsAndIcons,
                crate::pages::fonts_and_icons(
                    a,
                    &themes.icons,
                    &themes.gtk,
                    themes.qt_tools,
                    self.smooth_w,
                ),
            ),
            (Page::Cursor, crate::pages::cursor(a, &themes.cursors)),
            (Page::Sound, crate::pages::sound(a, &themes.sounds)),
        ];
        for (p, page) in pages {
            let shown = &mut self.sheet.pages[p.index()];
            shown.refill_lists(&page);
            if p == Page::Sound {
                crate::pages::show_sound_themes(shown, !themes.sounds.is_empty());
            }
            crate::pages::write_form(shown, &self.want);
        }
        crate::pages::follow(&mut self.sheet, &self.want);
        self.sound_events = themes.sound_events.clone();
        self.show_sound_events();
        // The Sound page's Audio Devices... greys without a shown entry.
        self.show_links();
        self.preview_for = None;
    }
}
