//! The Display page's host side in `SettingsApp`: heads, the OK/Apply/Cancel requests and the Monitor Settings
//! countdown. Glue only; the decisions are `displaypage`'s and `displayflow`'s.

use std::time::Instant;

use repriseapp::heads::{Head, HeadRequests, TrialEnd};
use repriseapp::keys::form_input;
use repriseapp::{Ctx, Event, Reply, WinId};
use reprisekit::raster::Canvas;

use crate::displayflow::{Effect, Flow};
use crate::displaypage::{self, Display};
use crate::homeread::HOME_WAIT;
use crate::monitordlg::{self, Outcome};
use crate::registry::{self, Page};
use crate::{SettingsApp, outputwrite, take};
use reprisekit::tr;

pub const MONITOR_WIN: WinId = WinId::named("monitor");

fn no_answer() -> String {
    tr!("displayhost-the-desktop-did-not-answer-the")
}

/// SetPrimary `name`; Err is the error box's text. Blocking.
#[cfg(not(test))]
fn send_primary(name: &str) -> Result<(), String> {
    match reprisebus::tray::set_primary(name) {
        Ok(true) => Ok(()),
        Ok(false) => Err(tr!("displayhost-that-display-is-no-longer-shown")),
        Err(e) => {
            log::warn!("SetPrimary {name}: {e}");
            Err(no_answer())
        }
    }
}

/// The display profiles found, and the saved ones whose file is gone.
type ProfileScan = (Vec<reprisefs::icc::Listed>, Vec<std::path::PathBuf>);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Ok,
    Apply,
    Cancel,
}

#[derive(Default)]
pub struct DisplayHost {
    pub model: Display,
    /// Every head the compositor lists, disabled ones too: the set a saved layout is kept for.
    pub connected: Vec<Head>,
    /// `repriseconf::displays::path()`; a scratch file in tests.
    pub layouts: std::path::PathBuf,
    /// The saved layouts' text as last read; empty for none.
    pub layouts_text: String,
    /// The times the sheet set `model.layouts_saved` itself: a read of the layouts asked before
    /// the last one is older than what the sheet knows.
    pub layouts_marks: u64,
    /// Use My Display Settings waits for the saved layouts' read asked at these
    /// `layouts_marks` to land.
    pub login_due: Option<u64>,
    pub flow: Flow,
    /// The button pressed; the flow starts once the event is back in
    /// `App::event`, which has the `Ctx`.
    pub pending: Option<Press>,
    pub icon: Option<Canvas>,
    /// The accelerometer read off the loop, once the page first opens.
    pub sensor_job: Option<std::sync::mpsc::Receiver<bool>>,
    /// The display profile listing, off the loop since colord may be asked.
    pub profile_scan: Option<std::sync::mpsc::Receiver<ProfileScan>>,
    /// The SetPrimary call, off the loop since the compositor answers once it wrote the layout.
    /// Apply stays greyed while it runs.
    pub primary_job: Option<std::sync::mpsc::Receiver<Result<(), String>>>,
    /// OK was pressed while `primary_job` ran: the sheet closes once it succeeds.
    pub quit_after_primary: bool,
    /// The last primary `start_primary` was asked for.
    #[cfg(test)]
    pub sent_primary: Option<String>,
    /// Answers the job `start_primary` left pending.
    #[cfg(test)]
    pub primary_answer: Option<std::sync::mpsc::Sender<Result<(), String>>>,
}

/// Whether the saved layouts file at `path` is there, and its text; empty when it does not read.
fn read_layouts(path: &std::path::Path) -> (bool, String) {
    match std::fs::read_to_string(path) {
        Ok(text) => (true, text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (false, String::new()),
        Err(e) => {
            log::warn!("{}: {e}", path.display());
            (true, String::new())
        }
    }
}

impl SettingsApp {
    /// The primary the session runs with `heads` connected, from the saved layouts and config
    /// as last read.
    pub(crate) fn session_primary(&self, heads: &[Head]) -> Option<String> {
        outputwrite::session_primary(heads, &self.display.layouts_text, &self.config_text)
    }

    /// The page takes the session's primary for the connected heads, unless it holds one and the
    /// saved layouts are behind config.toml ([`outputwrite::layouts_behind`]): it keeps that one
    /// until the compositor saves them again, which the layouts watch rereads.
    fn take_session_primary(&mut self) {
        if self.display.model.holds_primary()
            && outputwrite::layouts_behind(&self.display.layouts_text, &self.config_text)
        {
            return;
        }
        let primary = self.session_primary(&self.display.connected);
        self.display.model.set_primary_saved(primary);
    }

    /// Each of `heads`' home, from the saved layouts and config as last read.
    fn display_homes(&self, heads: &[Head]) -> Vec<(String, repriseconf::projection::Home)> {
        outputwrite::homes(heads, &self.display.layouts_text, &self.config_text)
    }

    /// Reads the saved layouts on [`SettingsApp::home`]; whether they were taken within the
    /// wait. A read past it is taken on a wake ([`SettingsApp::layouts_landed`]).
    pub(crate) fn reread_layouts(&mut self) -> bool {
        let (path, marks) = (self.display.layouts.clone(), self.display.layouts_marks);
        let read = move || (marks, read_layouts(&path));
        let answer = self.ask_home("layouts", |l| &l.layouts, read);
        answer.is_some_and(|read| self.layouts_read(read))
    }

    /// Takes in the saved layouts as [`SettingsApp::reread_layouts`] read them, unless the
    /// sheet set whether they are saved since it asked. Whether it took them.
    pub(crate) fn layouts_read(&mut self, (marks, (saved, text)): (u64, (bool, String))) -> bool {
        if marks != self.display.layouts_marks {
            return false;
        }
        self.display.model.layouts_saved = saved;
        self.display.layouts_text = text;
        true
    }

    /// The saved layouts landed past their wait: the primary and homes follow them.
    pub(crate) fn layouts_landed(&mut self) {
        self.take_session_primary();
        self.display.model.homes = self.display_homes(&self.display.connected);
        displaypage::refresh(&mut self.sheet, &self.display.model, &self.want);
    }

    /// The sheet knows whether layouts are saved: `saved`.
    pub(crate) fn mark_layouts(&mut self, saved: bool) {
        self.display.model.layouts_saved = saved;
        self.display.layouts_marks += 1;
    }

    /// Take the saved layouts, primary and profiles afresh from displays.toml and config.toml,
    /// after an Import replaced them.
    pub(crate) fn reread_display_files(&mut self) {
        self.saved_display_from_config();
        self.reread_layouts();
        self.layouts_landed();
    }

    pub(crate) fn heads_changed(&mut self, heads: Vec<Head>, req: &mut HeadRequests) -> Reply {
        self.reread_layouts();
        self.display.connected = heads.clone();
        self.take_session_primary();
        self.display.model.homes = self.display_homes(&heads);
        self.display.model.set_heads(heads);
        displaypage::refresh(&mut self.sheet, &self.display.model, &self.want);
        self.fill_wallpapers();
        self.want_preview();
        self.show_monitor();
        let effects = self.display.flow.heads_changed(&self.display.model, req);
        let mut r = self.display_effects(effects);
        self.sync_apply();
        r.redraw_all = true;
        r
    }

    /// List the display profiles on a thread, and look for the saved ones' files; `profiles_done`
    /// takes them in.
    pub(crate) fn scan_profiles(&mut self) {
        let saved = self.display.model.saved_profile_files();
        self.display.profile_scan = Some(self.spawn(move || {
            let found = reprisefs::icc::list(
                &reprisefs::icc::dirs(),
                &reprisebus::colord::profile_files(),
            );
            let gone = (saved.into_iter())
                .filter(|p| matches!(p.try_exists(), Ok(false)))
                .collect();
            (found, gone)
        }));
    }

    pub(crate) fn profiles_done(&mut self) -> bool {
        let Some(rx) = &self.display.profile_scan else {
            return false;
        };
        let (found, gone) = match crate::take(rx) {
            Ok(None) => return false,
            Ok(Some(scan)) => scan,
            Err(()) => Default::default(),
        };
        self.display.profile_scan = None;
        self.display.model.set_profiles(found, gone);
        displaypage::refresh(&mut self.sheet, &self.display.model, &self.want);
        true
    }

    pub(crate) fn display_changed(&mut self) -> Reply {
        displaypage::refresh(&mut self.sheet, &self.display.model, &self.want);
        self.sync_apply();
        Reply::redraw()
    }

    pub(crate) fn ensure_sensor(&mut self) {
        let d = &self.display;
        if registry::open(&self.sheet) == Page::Display
            && d.model.sensor.is_none()
            && d.sensor_job.is_none()
        {
            self.start_sensor();
        }
    }

    /// The accelerometer read finished: grey or offer Rotate automatically. True when the page
    /// changed.
    pub(crate) fn sensor_done(&mut self) -> bool {
        let Some(rx) = &self.display.sensor_job else {
            return false;
        };
        let found = match take(rx) {
            Ok(None) => return false,
            Ok(Some(f)) => f,
            Err(()) => false,
        };
        self.display.sensor_job = None;
        self.display.model.sensor = Some(found);
        displaypage::refresh(&mut self.sheet, &self.display.model, &self.want);
        true
    }

    #[cfg(not(test))]
    fn start_sensor(&mut self) {
        self.display.sensor_job = Some(self.spawn(|| {
            reprisebus::system()
                .is_ok_and(|c| reprisebus::wait(reprisebus::sensorproxy::has_accelerometer(&c)))
        }));
    }

    /// Tests feed `sensor_job` themselves, so nothing reaches the system bus.
    #[cfg(test)]
    fn start_sensor(&mut self) {}

    /// Identify: the compositor numbers the screens as the well does.
    /// Off the loop, since the call waits on the compositor.
    pub(crate) fn identify(&self) -> Reply {
        let names = self.display.model.connected_names();
        std::thread::spawn(move || {
            if let Err(e) = reprisebus::tray::identify(&names) {
                log::warn!("Identify: {e}");
            }
        });
        Reply::none()
    }

    /// Forget saved layouts: the compositor places the next set of monitors from `[[outputs]]`.
    /// Removes the saved layouts on [`SettingsApp::home`]; past its wait the page shows them gone,
    /// and the file goes once home answers.
    pub(crate) fn forget_layouts(&mut self) -> Reply {
        let path = self.display.layouts.clone();
        let home = self.home();
        let stuck = home.stuck();
        let removed = home.send(move || match std::fs::remove_file(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            removed => removed,
        });
        let path = self.display.layouts.display().to_string();
        match (!stuck).then(|| removed.wait(HOME_WAIT)).flatten() {
            Some(Ok(())) => {}
            Some(Err(e)) => {
                log::warn!("{path}: {e}");
                self.fail(&tr!("displayhost-layouts-not-forgotten"));
                return Reply::redraw();
            }
            None => {
                log::warn!("{path}: home does not answer; the layouts go once it does");
                self.write_landing(format!("the removal of {path}"), removed);
            }
        }
        self.mark_layouts(false);
        self.display.layouts_text.clear();
        self.display.model.homes = self.display_homes(&self.display.connected);
        self.display_changed()
    }

    pub(crate) fn start_display(&mut self, press: Press, req: &mut HeadRequests) -> Reply {
        let flow = &mut self.display.flow;
        let effects = match press {
            Press::Cancel => flow.cancel(req),
            Press::Ok | Press::Apply => flow.apply(
                &mut self.display.model,
                req,
                press == Press::Ok,
                Instant::now(),
            ),
        };
        let r = self.display_effects(effects);
        self.sync_apply();
        r
    }

    pub(crate) fn heads_applied(&mut self, serial: u32, ok: bool, req: &mut HeadRequests) -> Reply {
        let effects =
            self.display
                .flow
                .applied(serial, ok, &mut self.display.model, req, Instant::now());
        if let (Some(q), Some(icon)) = (self.display.flow.question.as_mut(), &self.display.icon) {
            q.dialog.form.set_picture(monitordlg::ICON, icon.clone());
        }
        displaypage::refresh(&mut self.sheet, &self.display.model, &self.want);
        self.sync_apply();
        let mut r = self.display_effects(effects);
        r.redraw_all = true;
        r.tick = self.display.flow.question.is_some();
        r
    }

    /// The trial ended: a kept one writes the keys Yes chose, one the compositor put back
    /// answers the question No.
    pub(crate) fn trial_ended(&mut self, end: TrialEnd) -> Reply {
        let effects = self.display.flow.trial_ended(end);
        let mut r = self.display_effects(effects);
        self.sync_apply();
        r.redraw_all = true;
        r
    }

    pub(crate) fn display_tick(&mut self, req: &mut HeadRequests) -> Reply {
        let before = self.display.flow.question.as_ref().map(|q| q.dialog.left);
        let effects = self.display.flow.tick(Instant::now(), req);
        let after = self.display.flow.question.as_ref().map(|q| q.dialog.left);
        let mut r = self.display_effects(effects);
        r.redraw_all = before != after;
        r.tick = after.is_some();
        r
    }

    pub(crate) fn display_close(&mut self, req: &mut HeadRequests) -> Reply {
        let effects = self.display.flow.close(req);
        let mut r = self.display_effects(effects);
        r.redraw_all = true;
        r
    }

    /// An event on the question's window. Its close box, like Escape,
    /// is No: the old settings go back and the sheet stays open.
    pub(crate) fn monitor_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        let Some(q) = self.display.flow.question.as_mut() else {
            return Reply::none();
        };
        let out = match ev {
            Event::CloseRequest => Outcome::Revert,
            ev => match form_input(&mut q.dialog.form, &ev, ctx) {
                Some(ev) => q.dialog.event(ev),
                None => return Reply::none(),
            },
        };
        match out {
            Outcome::None => Reply::none(),
            Outcome::Redraw => Reply::redraw(),
            Outcome::Keep | Outcome::Revert => {
                let effects = self
                    .display
                    .flow
                    .answer(out == Outcome::Keep, &mut ctx.heads);
                let mut r = self.display_effects(effects);
                r.redraw_all = true;
                r
            }
        }
    }

    /// Have the compositor make `name` the primary output, saved in the connected monitors'
    /// layout; `primary_done` takes the answer.
    #[cfg(not(test))]
    fn start_primary(&mut self, name: String) {
        self.display.primary_job = Some(self.spawn(move || send_primary(&name)));
    }

    /// Tests never reach the session's compositor; they answer through `primary_answer`.
    #[cfg(test)]
    fn start_primary(&mut self, name: String) {
        let (tx, rx) = std::sync::mpsc::channel();
        self.display.sent_primary = Some(name);
        self.display.primary_answer = Some(tx);
        self.display.primary_job = Some(rx);
    }

    /// The SetPrimary call ended: an error box for a failure, with the primary back to the one
    /// held before the pick, else the layouts read as saved.
    /// Some(close) once done, close when OK waited for it.
    pub(crate) fn primary_done(&mut self) -> Option<bool> {
        let done = match take(self.display.primary_job.as_ref()?) {
            Ok(None) => return None,
            Ok(Some(r)) => r,
            Err(()) => Err(no_answer()),
        };
        self.display.primary_job = None;
        let quit = std::mem::take(&mut self.display.quit_after_primary);
        let close = match done {
            Ok(()) => {
                self.mark_layouts(true);
                displaypage::refresh(&mut self.sheet, &self.display.model, &self.want);
                quit
            }
            Err(why) => {
                self.display.model.primary_unsaved();
                self.take_session_primary();
                displaypage::refresh(&mut self.sheet, &self.display.model, &self.want);
                self.fail(&why);
                false
            }
        };
        self.sync_apply();
        Some(close)
    }

    /// Carry out what the flow decided. A `Quit` after an error box went
    /// up (a `Fail`, or a `Save` that could not be written) is dropped,
    /// so the box stays on screen over the open sheet.
    pub(crate) fn display_effects(&mut self, effects: Vec<Effect>) -> Reply {
        let mut r = Reply::none();
        let mut failed = false;
        // The compositor saves the layout once it has reloaded what was written.
        let mut saved = false;
        for e in effects {
            match e {
                Effect::Save(name, keys) => {
                    if let Err(why) = outputwrite::save(&self.path, &name, &keys) {
                        self.fail(&why);
                        failed = true;
                    } else {
                        saved = true;
                    }
                }
                Effect::SavePrimary(name) => self.start_primary(name),
                Effect::Fail(why) => {
                    self.fail(&why);
                    failed = true;
                }
                Effect::Quit => r.quit = !failed,
            }
        }
        if r.quit && self.display.primary_job.is_some() {
            r.quit = false;
            self.display.quit_after_primary = true;
        }
        if saved && !self.display.model.layouts_saved {
            self.mark_layouts(true);
            displaypage::refresh(&mut self.sheet, &self.display.model, &self.want);
            r.redraw = true;
        }
        r
    }
}
