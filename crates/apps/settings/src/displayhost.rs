//! The Display page's host glue; the decisions are `displaypage`'s and `displayflow`'s.

use std::time::Instant;

use repriseapp::heads::{Head, HeadRequests, TrialEnd};
use repriseapp::keys::dialog_input;
use repriseapp::{Ctx, Event, Reply, WinId};

use crate::displayflow::{Effect, Flow};
use crate::displaypage::{self, Display};
use crate::homeread::HOME_WAIT;
use crate::monitordlg::{self, Outcome};
use crate::registry::{self, Page};
use crate::{SettingsApp, outputwrite};
use repriseapp::listjob::landed;
use reprisekit::tr;

pub const MONITOR_WIN: WinId = WinId::named("monitor");

fn no_answer() -> String {
    tr!("displayhost-the-desktop-did-not-answer-the")
}

/// Blocking.
#[cfg(not(test))]
fn send_primary(name: String) -> PrimarySent {
    match reprisebus::tray::set_primary(&name) {
        Ok(true) => Ok(name),
        Ok(false) => Err(tr!("displayhost-that-display-is-no-longer-shown")),
        Err(e) => {
            log::warn!("SetPrimary {name}: {e}");
            Err(no_answer())
        }
    }
}

/// The primary that is saved now, or the error box's text.
pub(crate) type PrimarySent = Result<String, String>;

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
    /// `repriseconf::displays::path()`; a scratch file in tests.
    pub layouts: std::path::PathBuf,
    /// The saved layouts' text as last read; empty for none.
    pub layouts_text: String,
    /// Counts the sheet's own sets of `model.layouts_saved`: a read asked before the last is stale.
    pub layouts_marks: u64,
    /// The `layouts_marks` of the read Use My Display Settings waits for.
    pub login_due: Option<u64>,
    pub flow: Flow,
    /// The flow starts once the event is back in `App::event`, which has the `Ctx`.
    pub pending: Option<Press>,
    /// Off the loop, once the page first opens.
    pub sensor_job: Option<std::sync::mpsc::Receiver<bool>>,
    /// Asked for with the profiles, and again when the monitors change.
    pub touch_job: Option<std::sync::mpsc::Receiver<Vec<String>>>,
    /// Off the loop since colord may be asked.
    pub profile_scan: Option<std::sync::mpsc::Receiver<ProfileScan>>,
    /// Off the loop since the compositor answers once it wrote the layout; Apply is greyed
    /// meanwhile.
    pub primary_job: Option<std::sync::mpsc::Receiver<PrimarySent>>,
    /// OK was pressed while `primary_job` ran: the sheet closes once it succeeds.
    pub quit_after_primary: bool,
    #[cfg(test)]
    pub sent_primary: Option<String>,
    /// Answers the job `start_primary` left pending.
    #[cfg(test)]
    pub primary_answer: Option<std::sync::mpsc::Sender<PrimarySent>>,
}

/// The names of the touchscreens udev found below `root`, each once.
fn touchscreens(root: &std::path::Path) -> Vec<String> {
    let Ok(dir) = std::fs::read_dir(root.join("sys/class/input")) else {
        return Vec::new();
    };
    let mut names: Vec<String> = dir
        .flatten()
        .map(|e| e.path())
        .filter(|at| reprisefs::sysinfo::udev_prop(root, 'c', at, "ID_INPUT_TOUCHSCREEN").is_some())
        .filter_map(|at| std::fs::read_to_string(at.join("device/name")).ok())
        // A name may end in a space, which its entry has to keep.
        .map(|name| name.trim_end_matches('\n').to_string())
        .collect();
    names.sort();
    names.dedup();
    names
}

/// Whether the file is there, and its text; empty when it does not read.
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
    /// From the saved layouts and config as last read.
    pub(crate) fn session_primary(&self, heads: &[Head]) -> Option<String> {
        outputwrite::session_primary(heads, &self.display.layouts_text, &self.config_text)
    }

    /// Keeps a held one while the saved layouts are behind config.toml
    /// ([`outputwrite::layouts_behind`]), until the compositor saves them again, which the layouts
    /// watch rereads.
    fn take_session_primary(&mut self) {
        if self.display.model.holds_primary()
            && outputwrite::layouts_behind(&self.display.layouts_text, &self.config_text)
        {
            return;
        }
        let primary = self.session_primary(self.display.model.connected());
        self.display.model.set_primary_saved(primary);
    }

    fn display_homes(&self, heads: &[Head]) -> Vec<(String, repriseconf::projection::Home)> {
        outputwrite::homes(heads, &self.display.layouts_text, &self.config_text)
    }

    /// Whether they were taken within the wait; a later read is taken on a wake.
    pub(crate) fn reread_layouts(&mut self) -> bool {
        let (path, marks) = (self.display.layouts.clone(), self.display.layouts_marks);
        let read = move || (marks, read_layouts(&path));
        let answer = self.ask_home("layouts", read, Self::layouts_read_late);
        answer.is_some_and(|read| self.layouts_read(read))
    }

    /// A waiting Use My Display Settings outlasts reads asked before it; the read it waits on, or a
    /// later one, runs it, unless the sheet's own Save or Forget made it stale.
    pub(crate) fn layouts_read_late(&mut self, read: (u64, (bool, String))) {
        let login_due = self.display.login_due.take_if(|due| read.0 >= *due).is_some();
        if self.layouts_read(read) {
            self.layouts_landed();
            if login_due {
                self.login_use_displays();
            }
        } else if login_due {
            log::info!("Use My Display Settings is dropped: the saved layouts changed");
        }
    }

    /// Takes the layouts in unless the sheet set whether they are saved since the read was asked.
    /// Returns whether it took them.
    pub(crate) fn layouts_read(&mut self, (marks, (saved, text)): (u64, (bool, String))) -> bool {
        if marks != self.display.layouts_marks {
            return false;
        }
        self.display.model.layouts_saved = saved;
        self.display.layouts_text = text;
        true
    }

    pub(crate) fn layouts_landed(&mut self) {
        self.take_session_primary();
        self.display.model.homes = self.display_homes(self.display.model.connected());
        displaypage::refresh(&mut self.sheet, &self.display.model, &self.want);
    }

    pub(crate) fn mark_layouts(&mut self, saved: bool) {
        self.display.model.layouts_saved = saved;
        self.display.layouts_marks += 1;
    }

    /// After an Import replaced displays.toml and config.toml.
    pub(crate) fn reread_display_files(&mut self) {
        self.saved_display_from_config();
        self.reread_layouts();
        self.layouts_landed();
    }

    pub(crate) fn heads_changed(&mut self, heads: Vec<Head>, req: &mut HeadRequests) -> Reply {
        self.reread_layouts();
        self.display.model.homes = self.display_homes(&heads);
        self.display.model.set_heads(heads);
        self.take_session_primary();
        displaypage::refresh(&mut self.sheet, &self.display.model, &self.want);
        self.fill_wallpapers();
        self.show_monitor();
        if self.display.model.sensor.is_some() {
            self.scan_touchscreens();
        }
        let effects = self.display.flow.heads_changed(&self.display.model, req);
        let mut r = self.display_effects(effects);
        self.sync_apply();
        r.redraw_all = true;
        r
    }

    fn scan_touchscreens(&mut self) {
        self.display.touch_job = self.spawn_outside(|| touchscreens("/".as_ref()));
    }

    /// True when the page changed.
    pub(crate) fn touchscreens_done(&mut self) -> bool {
        let Some(found) = landed(&mut self.display.touch_job, Default::default) else {
            return false;
        };
        self.display.model.touchscreens = found;
        displaypage::refresh(&mut self.sheet, &self.display.model, &self.want);
        true
    }

    pub(crate) fn scan_profiles(&mut self) {
        let saved = self.display.model.saved_profile_files();
        self.display.profile_scan = Some(self.spawn(move || {
            let found =
                reprisefs::icc::list(&reprisefs::icc::dirs(), &reprisebus::colord::profile_files());
            let gone =
                (saved.into_iter()).filter(|p| matches!(p.try_exists(), Ok(false))).collect();
            (found, gone)
        }));
    }

    pub(crate) fn profiles_done(&mut self) -> bool {
        let Some((found, gone)) = landed(&mut self.display.profile_scan, Default::default) else {
            return false;
        };
        self.display.model.set_profiles(found, gone);
        displaypage::refresh(&mut self.sheet, &self.display.model, &self.want);
        true
    }

    pub(crate) fn display_changed(&mut self) -> Reply {
        displaypage::refresh(&mut self.sheet, &self.display.model, &self.want);
        self.sync_apply();
        Reply::redraw()
    }

    /// Looks for a sensor and the colour profiles once the page opens.
    pub(crate) fn ensure_display(&mut self) {
        let d = &self.display;
        if registry::open(&self.sheet) == Page::Display
            && d.model.sensor.is_none()
            && d.sensor_job.is_none()
        {
            self.display.sensor_job = self.spawn_outside(|| {
                reprisebus::system()
                    .is_ok_and(|c| reprisebus::wait(reprisebus::sensorproxy::has_accelerometer(&c)))
            });
            if self.display.sensor_job.is_some() {
                self.scan_profiles();
                self.scan_touchscreens();
            }
        }
    }

    /// True when the page changed.
    pub(crate) fn sensor_done(&mut self) -> bool {
        let Some(found) = landed(&mut self.display.sensor_job, || false) else {
            return false;
        };
        self.display.model.sensor = Some(found);
        displaypage::refresh(&mut self.sheet, &self.display.model, &self.want);
        true
    }

    pub(crate) fn identify(&mut self) -> Reply {
        let names = self.display.model.connected_names();
        self.ask_desktop(move || reprisebus::tray::identify(&names))
    }

    /// The compositor places the next set of monitors from `[[outputs]]`. Past
    /// [`SettingsApp::home`]'s wait the page shows the layouts gone, and the file goes once home
    /// answers.
    pub(crate) fn forget_layouts(&mut self) {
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
                let why = reprisekit::ioerr::why_ended(&e);
                return self.fail(&tr!("displayhost-layouts-not-forgotten", why = why));
            }
            None => {
                log::warn!("{path}: home does not answer; the layouts go once it does");
                self.write_landing(format!("the removal of {path}"), removed);
            }
        }
        self.mark_layouts(false);
        self.display.layouts_text.clear();
        self.display.model.homes = self.display_homes(self.display.model.connected());
        self.display_changed();
    }

    pub(crate) fn start_display(&mut self, press: Press, req: &mut HeadRequests) -> Reply {
        let flow = &mut self.display.flow;
        let effects = match press {
            Press::Cancel => flow.cancel(req),
            Press::Ok | Press::Apply => {
                flow.apply(&self.display.model, req, press == Press::Ok, Instant::now())
            }
        };
        let r = self.display_effects(effects);
        self.sync_apply();
        r
    }

    pub(crate) fn heads_applied(&mut self, serial: u32, ok: bool, req: &mut HeadRequests) -> Reply {
        let effects =
            self.display.flow.applied(serial, ok, &mut self.display.model, req, Instant::now());
        if let Some(q) = self.display.flow.question.as_mut() {
            let icon = repriseapp::box_icon(repriseapp::QUESTION_ICON);
            q.dialog.form.set_picture(monitordlg::ICON, icon);
        }
        let mut r = self.display_effects(effects);
        displaypage::refresh(&mut self.sheet, &self.display.model, &self.want);
        self.sync_apply();
        r.redraw_all = true;
        r.tick = self.display.flow.question.is_some();
        r
    }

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
        let effects = self.display.flow.cancel(req);
        let mut r = self.display_effects(effects);
        r.redraw_all = true;
        r
    }

    /// Its close box, like Escape, is No: the old settings go back and the sheet stays open.
    pub(crate) fn monitor_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        let Some(q) = self.display.flow.question.as_mut() else {
            return Reply::none();
        };
        let ev = dialog_input(&mut q.dialog.form, &ev, ctx);
        let out = q.dialog.event(ev);
        match out {
            Outcome::None => Reply::none(),
            Outcome::Redraw => Reply::redraw(),
            Outcome::Keep | Outcome::Revert => {
                let effects = self.display.flow.answer(out == Outcome::Keep, &mut ctx.heads);
                let mut r = self.display_effects(effects);
                r.redraw_all = true;
                r
            }
        }
    }

    #[cfg(not(test))]
    fn start_primary(&mut self, name: String) {
        self.display.primary_job = Some(self.spawn(move || send_primary(name)));
    }

    /// Tests never reach the session's compositor; they answer through `primary_answer`.
    #[cfg(test)]
    fn start_primary(&mut self, name: String) {
        let (tx, rx) = std::sync::mpsc::channel();
        self.display.sent_primary = Some(name);
        self.display.primary_answer = Some(tx);
        self.display.primary_job = Some(rx);
    }

    /// Some(close) once done, close when OK waited for it.
    pub(crate) fn primary_done(&mut self) -> Option<bool> {
        let done = landed(&mut self.display.primary_job, || Err(no_answer()))?;
        let quit = std::mem::take(&mut self.display.quit_after_primary);
        let close = match done {
            Ok(name) => {
                self.display.model.set_primary_saved(Some(name));
                self.mark_layouts(true);
                displaypage::refresh(&mut self.sheet, &self.display.model, &self.want);
                quit
            }
            Err(why) => {
                self.fail(&why);
                false
            }
        };
        self.sync_apply();
        Some(close)
    }

    /// A `Quit` after an error box went up is dropped, so the box stays on screen over the open
    /// sheet.
    pub(crate) fn display_effects(&mut self, effects: Vec<Effect>) -> Reply {
        let mut r = Reply::none();
        let mut failed = false;
        let mut saves = Vec::new();
        let mut touch = Vec::new();
        for e in effects {
            match e {
                Effect::Save(name, keys) => {
                    saves.push((outputwrite::plug(self.display.model.connected(), &name), keys));
                }
                Effect::SavePrimary(name) => self.start_primary(name),
                Effect::SaveTouch(picks) => touch = picks,
                Effect::Fail(why) => {
                    self.fail(&why);
                    failed = true;
                }
                Effect::Quit => r.quit = true,
            }
        }
        // The compositor saves the layout once it has reloaded what was written.
        let mut saved = false;
        if !saves.is_empty() || !touch.is_empty() {
            match outputwrite::save(&self.path, &saves, &touch) {
                Ok(text) => {
                    self.display.model.set_outputs_saved(outputwrite::outputs_in(&text));
                    for ((_, name), _) in saves.iter().filter(|(_, k)| k.icc_profile.is_some()) {
                        self.display.model.profile_written(name);
                    }
                    self.display.model.set_touch_saved(outputwrite::touchscreens_in(&text));
                    if !touch.is_empty() {
                        self.display.model.touch_written();
                    }
                    saved = !saves.is_empty();
                }
                Err(why) => {
                    self.fail(&why);
                    failed = true;
                }
            }
        }
        r.quit &= !failed;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_touchscreens_are_the_devices_udev_tags_as_one() {
        let dir = tempfile::tempdir().unwrap();
        let write = |file: String, text: &str| {
            let at = dir.path().join(file);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, text).unwrap();
        };
        for (n, name, tag) in [
            (64, "ILITEK ILITEK-TP ", "ID_INPUT_TOUCHSCREEN"),
            (65, "ILITEK ILITEK-TP ", "ID_INPUT_TOUCHSCREEN"),
            (66, "AT Translated Set 2 keyboard", "ID_INPUT_KEYBOARD"),
        ] {
            write(format!("sys/class/input/event{n}/dev"), &format!("13:{n}\n"));
            write(format!("sys/class/input/event{n}/device/name"), &format!("{name}\n"));
            write(format!("run/udev/data/c13:{n}"), &format!("I:1\nE:ID_INPUT=1\nE:{tag}=1\n"));
        }
        assert_eq!(touchscreens(dir.path()), ["ILITEK ILITEK-TP "]);
    }
}
