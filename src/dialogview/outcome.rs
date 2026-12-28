use crate::compositor::State;
use crate::dialog::Outcome;

impl Outcome {
    /// What it starts works on the open box, and closes it itself or not at all.
    fn keeps_box(&self) -> bool {
        matches!(
            self,
            Outcome::Nothing
                | Outcome::Redraw
                | Outcome::ToggleUpdates
                | Outcome::SessionEnd(_)
                | Outcome::Location { .. }
                | Outcome::RestartInto { .. }
                | Outcome::Notice(_)
                | Outcome::ForgetLine(_)
                | Outcome::Run(_)
                | Outcome::BrowseRun
                | Outcome::TraySystemIcons
        )
    }
}

impl State {
    pub(crate) fn apply_dialog(&mut self, outcome: Outcome) {
        if !outcome.keeps_box() {
            self.close_dialog();
        }
        match outcome {
            Outcome::Nothing | Outcome::Close | Outcome::ToggleUpdates => {}
            Outcome::Redraw => self.redraw_top_dialog(),
            Outcome::Spawn(cmd) => self.spawn_command_activated(&cmd),
            Outcome::StandBy(cmd) => {
                crate::sessionend::sleep(self, crate::sessionend::Act::StandBy, cmd)
            }
            Outcome::Hibernate(cmd) => {
                crate::sessionend::sleep(self, crate::sessionend::Act::Hibernate, cmd)
            }
            Outcome::EndSession(goal, cmd) => {
                crate::sessionend::begin(self, goal, Some(cmd), crate::lockview::Origin::Desktop)
            }
            Outcome::EndSessionUpdates { goal, cmd, updates } => {
                crate::sessionend::begin_updates(self, goal, cmd, updates)
            }
            Outcome::SessionEnd(choice) => crate::sessionend::answer(self, choice),
            Outcome::Location { desktop_id, answer } => {
                crate::location::answer(self, &desktop_id, answer)
            }
            Outcome::GreeterPower(a) => crate::greeterview::power(self, a),
            Outcome::RestartInto { keys } => crate::restartinto::open_menu(self, keys),
            Outcome::SwitchUser => {
                crate::loginlink::switch_user(self, crate::lockview::Origin::Desktop)
            }
            Outcome::Disconnect => {
                if crate::console::disconnect_offered(self) {
                    crate::console::disconnect(self);
                }
            }
            Outcome::Notice(d) => self.open_dialog_over(*d),
            Outcome::ForgetLine(line) => {
                let mut history = std::mem::take(&mut self.dialogs.run_history);
                history.retain(|l| *l != line);
                self.keep_run_history(history);
                self.redraw_top_dialog();
            }
            Outcome::Run(cmd) => {
                if let Some(from) = self.dialogs.views.last().map(|v| v.id) {
                    self.run_line_activated(&cmd, from);
                }
            }
            Outcome::RenameDesktop(n, name) => self.rename_desktop(n, name),
            Outcome::Act(a) => self.run_action(&a, 0),
            Outcome::BrowseRun => self.browse_run(),
            Outcome::HideSystemIcon(name) => self.hide_system_icons(&[name]),
            Outcome::DeleteStartRow(edit) => self.save_start_edit(edit),
            Outcome::DeleteIcons { hide, files } => {
                self.hide_system_icons(&hide);
                self.trash_files(files);
            }
            Outcome::EndProgram(proc) => self.end_program(proc),
            Outcome::Script { path, run, program, how } => match run {
                Some(open) => self.run_program(&path, program, open, how),
                None => self.spawn_argv_activated(&reprisefs::program::notepad_argv(&path)),
            },
            Outcome::OpenRunnable { path, with, recent, how } => {
                let with = with.and_then(|id| self.app_index.iter().find(|a| a.id == id).cloned());
                self.open_document(&path, with, how, recent);
            }
            Outcome::OpenIn { open, allow, how } => match allow {
                Some(shown) => self.allow_and_open_in(open, shown),
                None => self.open_in_image(open, how),
            },
            Outcome::AllowRun { path, open, shown } => self.allow_and_run(path, open, shown),
            Outcome::Launcher { path, allow } => match allow {
                Some(ask) => self.allow_shown(path, *ask),
                None => self.spawn_argv_activated(&reprisefs::program::notepad_argv(&path)),
            },
            Outcome::RenameFile { path, name } => self.rename_desktop_file(&path, name),
            Outcome::RetypeName { path, typed } => self.retype_name(&path, &typed),
            Outcome::OpenIcons { icons, open, run } => self.open_icons(&icons, open, run.as_ref()),
            Outcome::MountImage(path) => self.mount_image(&path),
            Outcome::SetBackground { path, centered } => self.set_background(path, Some(centered)),
            Outcome::RemoveFromStart(path) => self.remove_from_start(path),
            Outcome::RemovePin(pin) => match pin {
                crate::dialog::Pin::Button(file) => self.quick_remove(&file),
                crate::dialog::Pin::Icon(path) | crate::dialog::Pin::Entry(path) => {
                    self.recycle_icon(path)
                }
                crate::dialog::Pin::Leftovers(left) => self.recycle_leftovers(left),
            },
            Outcome::TurnOn(aid) => {
                self.set_aid(aid, true);
                self.aid_switched(aid, true);
            }
            Outcome::HighContrast(on) => self.set_high_contrast(on),
            Outcome::EaseOfAccess { high_contrast, reader } => {
                crate::greeterview::set_aids(self, high_contrast, reader)
            }
            Outcome::TrayChoices(c) => crate::tray::apply_choices(self, c),
            Outcome::TraySystemIcons => {
                let customize = self.dialogs.views.last().map(|v| v.id);
                crate::tray::system_icons(self, customize);
            }
        }
    }
}
