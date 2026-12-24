use crate::compositor::State;
use crate::dialog::Outcome;

impl State {
    pub(crate) fn apply_dialog(&mut self, outcome: Outcome) {
        match outcome {
            Outcome::Nothing => {}
            Outcome::Redraw => self.redraw_top_dialog(),
            Outcome::Close => self.close_dialog(),
            Outcome::Spawn(cmd) => {
                self.close_dialog();
                self.spawn_activated(&cmd);
            }
            Outcome::StandBy(cmd) => {
                self.close_dialog();
                crate::sessionend::sleep(self, crate::sessionend::Act::StandBy, cmd);
            }
            Outcome::Hibernate(cmd) => {
                self.close_dialog();
                crate::sessionend::sleep(self, crate::sessionend::Act::Hibernate, cmd);
            }
            Outcome::EndSession(goal, cmd) => {
                self.close_dialog();
                crate::sessionend::begin(self, goal, Some(cmd), crate::lockview::Origin::Desktop);
            }
            Outcome::EndSessionUpdates { goal, cmd, updates } => {
                self.close_dialog();
                crate::sessionend::begin_updates(self, goal, cmd, updates);
            }
            Outcome::SessionEnd(choice) => crate::sessionend::answer(self, choice),
            Outcome::Location { desktop_id, answer } => {
                crate::location::answer(self, &desktop_id, answer)
            }
            Outcome::GreeterPower(a) => {
                self.close_dialog();
                crate::greeterview::power(self, a);
            }
            Outcome::RestartInto { keys } => crate::restartinto::open_menu(self, keys),
            Outcome::PowerAnyway(again) => {
                // The box goes with an answer, so it brings no program back.
                let returning = std::mem::take(&mut self.session.returning);
                self.close_dialog();
                self.session.returning = returning;
                crate::sessionend::anyway(self, again);
            }
            Outcome::SwitchUser => {
                self.close_dialog();
                crate::loginlink::switch_user(self, crate::lockview::Origin::Desktop);
            }
            Outcome::Disconnect => {
                self.close_dialog();
                if crate::console::disconnect_offered(self) {
                    crate::console::disconnect(self);
                }
            }
            Outcome::Notice(d) => self.open_dialog_over(*d),
            Outcome::Run(cmd) => {
                if let Some(from) = self.dialogs.views.last().map(|v| v.id) {
                    self.run_line_activated(&cmd, from);
                }
            }
            Outcome::RenameDesktop(n, name) => {
                self.close_dialog();
                self.rename_desktop(n, name);
            }
            Outcome::Act(a) => {
                self.close_dialog();
                self.run_action(&a, 0);
            }
            Outcome::BrowseRun => self.browse_run(),
            Outcome::HideSystemIcon(name) => {
                self.close_dialog();
                self.hide_system_icons(&[name]);
            }
            Outcome::DeleteStartRow(edit) => {
                self.close_dialog();
                self.save_start_edit(edit);
            }
            Outcome::DeleteIcons { hide, files } => {
                self.close_dialog();
                self.hide_system_icons(&hide);
                self.trash_files(files);
            }
            Outcome::EndProgram(proc) => {
                self.close_dialog();
                self.end_program(proc);
            }
            Outcome::Script {
                path,
                run,
                program,
                how,
            } => {
                self.close_dialog();
                match run {
                    Some(open) => self.run_program(&path, program, open, how),
                    None => self.spawn_argv_activated(&reprisefs::program::notepad_argv(&path)),
                }
            }
            Outcome::OpenRunnable {
                path,
                with,
                recent,
                how,
            } => {
                self.close_dialog();
                let with = with.and_then(|id| self.app_index.iter().find(|a| a.id == id).cloned());
                self.open_document(&path, with, how, recent);
            }
            Outcome::OpenIn { open, allow, how } => {
                self.close_dialog();
                match allow {
                    Some(shown) => self.allow_and_open_in(open, shown),
                    None => self.open_in_image(open, how),
                }
            }
            Outcome::AllowRun { path, open, shown } => {
                self.close_dialog();
                self.allow_and_run(path, open, shown);
            }
            Outcome::Launcher { path, allow } => {
                self.close_dialog();
                match allow {
                    Some(ask) => self.allow_shown(path, *ask),
                    None => self.spawn_argv_activated(&reprisefs::program::notepad_argv(&path)),
                }
            }
            Outcome::RenameFile { path, name } => {
                self.close_dialog();
                self.rename_desktop_file(&path, name);
            }
            Outcome::RetypeName { path, typed } => {
                self.close_dialog();
                self.retype_name(&path, &typed);
            }
            Outcome::MountImage(path) => {
                self.close_dialog();
                self.mount_image(&path);
            }
            Outcome::RemoveFromStart(path) => {
                self.close_dialog();
                self.remove_from_start(path);
            }
            Outcome::RemovePin(pin) => {
                self.close_dialog();
                match pin {
                    crate::dialog::Pin::Button(file) => self.quick_remove(&file),
                    crate::dialog::Pin::Icon(path) | crate::dialog::Pin::Entry(path) => {
                        self.recycle_icon(path)
                    }
                    crate::dialog::Pin::Leftovers(left) => self.recycle_leftovers(left),
                }
            }
            Outcome::UndoErase(entry) => {
                self.close_dialog();
                self.undo_icons_erasing(entry);
            }
            Outcome::TurnOn(aid) => {
                self.close_dialog();
                self.set_aid(aid, true);
                self.aid_switched(aid, true);
            }
            Outcome::HighContrast(on) => {
                self.close_dialog();
                self.set_high_contrast(on);
            }
            Outcome::TrayChoices(c) => {
                self.close_dialog();
                crate::tray::apply_choices(self, c);
            }
            Outcome::TraySystemIcons => {
                let customize = self.dialogs.views.last().map(|v| v.id);
                crate::tray::system_icons(self, customize);
            }
        }
    }
}
