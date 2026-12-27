//! The Backup page's Export... and Import..., and the question box that confirms a step (these,
//! Restore Defaults, what a page removes at once and turning Remote Desktop off under a connected
//! client) before it writes.

use crate::backup::{self, Bundle, Roots};
use crate::filepick::Pick;
use crate::registry::Page;
use crate::{ADD_WIN, SettingsApp, pages};
use repriseapp::asks::Answer;
use repriseapp::listjob::landed;
use repriseapp::oneshot::MsgBox;
use repriseapp::{Ctx, Event, MAIN, Reply, WinId};
use reprisefs::netshare::shown_path;
use reprisekit::controls::msgbox::Message;
use reprisekit::tr;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// How long the loop waits for the picked file before the page says that it is at work. A test
/// that needs the answer waits for it.
const PICKED_WAIT: Duration =
    if cfg!(test) { Duration::from_secs(2) } else { repriseapp::listjob::WAIT };

/// What came of a step on the picked file, run off the loop: a share may not answer.
pub(crate) enum Picked {
    /// Nothing is written yet.
    Exists(PathBuf),
    Exported(PathBuf),
    Read(PathBuf, Bundle),
    Failed(String),
}

fn export_step(path: PathBuf, replace: bool) -> Picked {
    let there = match reprisefs::ops::stat_there(&path) {
        Ok(Some(_)) if !replace => return Picked::Exists(path),
        Ok(there) => there,
        Err(e) => return Picked::Failed(backup::cannot_write(&path, &e)),
    };
    match backup::export_to(&path, Some(there.as_ref()), &Roots::current()) {
        Ok(true) => Picked::Exported(path),
        Ok(false) => Picked::Exists(path),
        Err(why) => Picked::Failed(why),
    }
}

/// What the first button of a question box goes on to do.
pub(crate) enum Then {
    Export(PathBuf),
    Import(PathBuf, Bundle),
    RestoreDefaults(Page),
    NewCertificate,
    /// Untick the Startup entry with this id.
    StopAutostart(String),
    /// Delete the file of the Startup entry with this id.
    RemoveStartup(String),
    /// Delete the Quick Launch button with this file name.
    RemoveQuick(String),
    ForgetLayouts,
    RemoteOff,
}

pub(crate) fn import_question(file: &Path, bundle: &Bundle, roots: &Roots) -> Message {
    let name =
        file.file_name().map_or_else(|| file.display().to_string(), |n| n.to_string_lossy().into());
    let (replaces, removes) = (bundle.replaces(), bundle.removes());
    let lines = |head: &str, list: &[&backup::Entry]| {
        let rows: Vec<String> = (list.iter()).map(|e| format!("    {}", (e.what)())).collect();
        match rows.is_empty() {
            true => format!("{head}\n").into(),
            false => Message::list(&rows, 0).within(|rows| format!("{head}\n{rows}\n")),
        }
    };
    let mut parts = Message::default();
    if !replaces.is_empty() || removes.is_empty() {
        parts = parts.and(lines(&tr!("backuphost-it-replaces"), &replaces));
    }
    if !removes.is_empty() {
        parts = parts.and(lines(&tr!("backuphost-it-removes"), &removes));
    }
    let kept = roots.before_import().display().to_string();
    parts.within(|lists| tr!("backuphost-import-question", name = name, lists = lists, kept = kept))
}

impl SettingsApp {
    /// The box comes up once the questions before it are answered.
    pub(crate) fn ask(&mut self, said: Message, then: Then) {
        self.question(said, [reprisekit::kit_tr!("ok"), reprisekit::kit_tr!("cancel")], 0, then);
    }

    /// Asks whether to remove the Startup entry `id`, called `name`: Remove and Cancel, which is
    /// the default.
    pub(crate) fn ask_remove_startup(&mut self, id: String, name: &str) {
        let said = tr!("backuphost-remove-startup-question", name = name);
        self.ask_cancel(said, tr!("backuphost-remove"), Then::RemoveStartup(id));
    }

    /// [`SettingsApp::ask`] for what Cancel on the sheet does not bring back: `yes` and Cancel,
    /// which is the default.
    pub(crate) fn ask_cancel(&mut self, said: String, yes: String, then: Then) {
        self.question(said.into(), [yes, reprisekit::kit_tr!("cancel")], 1, then);
    }

    /// The first of `buttons` goes on to `then`.
    fn question(&mut self, said: Message, buttons: [String; 2], default: usize, then: Then) {
        let icon = Some(repriseapp::box_icon(repriseapp::QUESTION_ICON));
        let msg =
            MsgBox::ask(tr!("lib-reprise-settings"), said, icon).buttons(buttons.into(), default);
        let over = if self.add.is_some() { ADD_WIN } else { MAIN };
        self.asking.ask_over(over, msg, then);
    }

    pub(crate) fn ask_event(&mut self, win: WinId, ev: Event, ctx: &Ctx) -> Reply {
        match self.asking.event(win, &ev, &ctx.text, &ctx.forms()) {
            Answer::Closed(then, button) => {
                if button == Some(0) {
                    self.carry_out(then);
                }
                Reply::redraw_all()
            }
            Answer::Redraw => Reply::redraw(),
            Answer::None => Reply::none(),
        }
    }

    fn carry_out(&mut self, then: Then) {
        match then {
            Then::Export(path) => self.export(path, true),
            Then::Import(path, bundle) => self.import(&path, &bundle),
            Then::RestoreDefaults(p) => self.restore_defaults(p),
            Then::NewCertificate => self.remote_act(crate::remotehost::Act::NewCertificate),
            Then::StopAutostart(id) => {
                let row = self.entries.iter().position(|e| e.id == id);
                let checks = self.list.checks.as_mut();
                if let Some(c) = checks.zip(row).and_then(|(c, row)| c.get_mut(row)) {
                    *c = false;
                }
                self.sync_apply();
            }
            Then::RemoveStartup(id) => self.remove_startup(&id),
            Then::RemoveQuick(file) => self.remove_quick(&file),
            Then::ForgetLayouts => self.forget_layouts(),
            Then::RemoteOff => self.remote_act(crate::remotehost::Act::Allow(false)),
        }
    }

    pub(crate) fn backup_picked(&mut self, pick: Pick, path: PathBuf) {
        match pick {
            Pick::Export => self.export(path, false),
            Pick::Import => {
                let running = tr!("backuphost-reading", path = shown_path(&path));
                self.backup_step(&running, move || match backup::read(&path) {
                    Ok(bundle) => Picked::Read(path, bundle),
                    Err(why) => Picked::Failed(why),
                });
            }
            _ => {}
        }
    }

    fn export(&mut self, path: PathBuf, replace: bool) {
        let running = tr!("backuphost-exporting", path = shown_path(&path));
        self.backup_step(&running, move || export_step(path, replace));
    }

    /// One at a time, so a share that does not answer holds one thread. Past [`PICKED_WAIT`] the
    /// page shows `running`, and [`SettingsApp::backup_done`] takes the answer.
    pub(crate) fn backup_step(
        &mut self,
        running: &str,
        step: impl FnOnce() -> Picked + Send + 'static,
    ) {
        if self.backup_job.is_some() {
            return;
        }
        let job = self.spawn(step);
        match job.recv_timeout(PICKED_WAIT) {
            Ok(done) => self.backup_landed(done),
            Err(_) => {
                self.backup_job = Some(job);
                // It covers the page, and its Cancel would not stop the write.
                self.close_export();
                self.backup_running(true, running);
            }
        }
    }

    /// Whether one landed.
    pub(crate) fn backup_done(&mut self) -> bool {
        let lost = || Picked::Failed(tr!("backup-ended-early"));
        let Some(done) = landed(&mut self.backup_job, lost) else {
            return false;
        };
        self.backup_running(false, "");
        self.backup_landed(done);
        true
    }

    fn close_export(&mut self) {
        if self.add_for == Pick::Export {
            self.add = None;
        }
    }

    fn backup_landed(&mut self, done: Picked) {
        match done {
            // The window closed while the file did not answer.
            Picked::Exists(_) | Picked::Read(..) if self.closing => {}
            Picked::Exists(path) => {
                let text = reprisefs::dialogops::taken_text(&path);
                let buttons = [reprisekit::kit_tr!("yes"), reprisekit::kit_tr!("no")];
                self.question(text.into(), buttons, 1, Then::Export(path));
            }
            Picked::Exported(path) => {
                self.close_export();
                self.backup_status(&tr!("backuphost-exported", path = shown_path(&path)));
            }
            Picked::Read(path, bundle) => {
                let text = import_question(&path, &bundle, &Roots::current());
                self.ask(text, Then::Import(path, bundle));
            }
            Picked::Failed(why) => {
                self.stay_open();
                self.fail(&why);
            }
        }
    }

    fn backup_running(&mut self, on: bool, text: &str) {
        let page = &mut self.sheet.pages[Page::Backup.index()];
        for id in [pages::BACKUP_EXPORT, pages::BACKUP_IMPORT] {
            page.set_enabled(id, !on);
        }
        page.set_text(pages::BACKUP_STATUS, text);
    }

    fn import(&mut self, path: &Path, bundle: &Bundle) {
        match backup::import(bundle, &Roots::current()) {
            Ok(_) => {
                self.backup_status(&tr!("backuphost-imported", path = shown_path(path)));
                self.config_changed();
                self.reread_display_files();
                self.scan_profiles();
                self.quick_reload(None);
            }
            Err(why) => self.fail(&why),
        }
    }

    fn backup_status(&mut self, text: &str) {
        self.sheet.pages[Page::Backup.index()].set_text(pages::BACKUP_STATUS, text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn import_asks_with_what_it_replaces_and_where_the_old_files_go() {
        let roots = Roots {
            config: "/home/u/.config/reprise".into(),
            state: "/home/u/.local/state/reprise".into(),
        };
        let text = "[reprise_settings]\nversion = 1\n[files]\n\
                    \"config/config.toml\" = \"\"\n\"state/displays.toml\" = \"\"\n";
        let bundle = Bundle::parse(text).unwrap();
        assert_eq!(
            import_question(Path::new("/home/u/s.toml"), &bundle, &roots),
            "Import s.toml? It replaces:\n    Settings and keyboard shortcuts (config.toml)\n    \
             Display arrangements\nThe current files are kept in \
             /home/u/.config/reprise/reprise-settings-before-import.toml."
        );
        let undo = "absent = [\"state/displays.toml\"]\n[reprise_settings]\nversion = 1\n[files]\n";
        let bundle = Bundle::parse(undo).unwrap();
        assert_eq!(
            import_question(Path::new("/home/u/s.toml"), &bundle, &roots),
            "Import s.toml? It removes:\n    Display arrangements\nThe current files are kept in \
             /home/u/.config/reprise/reprise-settings-before-import.toml."
        );
    }
}
