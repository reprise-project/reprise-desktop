//! The delete prompt, the error box and the Open dialog.

use super::*;
use crate::load::Source;
use repriseapp::asks::Answer;
use repriseapp::filedlg::Driven;
use reprisefs::bincap::{ConfirmKind, DeleteMode, delete_prompt};
use reprisefs::owners::Others;
use reprisekit::controls::dlgtemplate::{self, Template};
use reprisekit::controls::filedlg::{DlgMode, Fields};
use reprisekit::controls::msgbox;

/// Where Open and Save As start with no picture's folder and no last one.
pub(crate) fn pictures() -> PathBuf {
    reprisefs::places::dialog_start("PICTURES", "Pictures")
}

fn filters() -> Vec<String> {
    let globs: Vec<String> = (repriseapp::decode::EXTS.iter())
        .chain(&repriseapp::decode::HEIC_EXTS)
        .map(|e| format!("*.{e}"))
        .collect();
    vec![tr!("filter-pictures", globs = globs.join(";")), reprisekit::kit_tr!("filter-all-files")]
}

impl Viewer {
    pub(crate) fn fail(&mut self, text: &str) {
        let icon = Some(repriseapp::box_icon(repriseapp::WARNING_ICON));
        self.error.show(&tr!("name"), text.into(), icon);
    }

    /// In the status bar, or in a box while there is none.
    fn say(&mut self, text: String) {
        match self.slides.kept.status_bar && !self.full {
            true => self.note = Some(text),
            false => self.fail(&text),
        }
    }

    pub(crate) fn fail_over(&mut self, parent: WinId, text: &str) {
        let icon = Some(repriseapp::box_icon(repriseapp::WARNING_ICON));
        self.error.show_over(parent, &tr!("name"), text.into(), icon);
    }

    /// Enter keeps every screen.
    pub(crate) fn ask_screens(&mut self, path: PathBuf) -> Reply {
        let buttons = vec![
            tr!("background-all-screens"),
            tr!("background-this-screen"),
            reprisekit::kit_tr!("cancel"),
        ];
        let text = tr!("background-which-screens");
        self.ask_background(text, buttons, save::Question::Background(path))
    }

    /// Enter centers it.
    pub(crate) fn ask_small_background(&mut self, path: PathBuf, on: Screens) -> Reply {
        use repriseconf::wallpaper::{small_buttons, small_text};
        let question = save::Question::SmallBackground(path, on);
        self.ask_background(small_text(), small_buttons().to_vec(), question)
    }

    fn ask_background(
        &mut self,
        text: String,
        buttons: Vec<String>,
        question: save::Question,
    ) -> Reply {
        let icon = Some(repriseapp::box_icon(repriseapp::QUESTION_ICON));
        let fields = msgbox::Fields { text, icon, buttons, default: 0, ..Default::default() };
        let b = MsgBox::on_template(tr!("name"), Template::MessageBox, fields);
        self.questions.ask(b, question);
        Reply::redraw_all()
    }

    /// Shift+Delete erases. With the prompt off nothing else names the file, so it takes only the
    /// one on screen.
    pub(crate) fn ask_delete(&mut self, erase: bool) -> Reply {
        if !self.delete.is_empty() || self.walk.is_some() {
            return Reply::none();
        }
        let Some((path, seen)) = self.on_screen().map(|(p, s)| (p.to_path_buf(), s)) else {
            return self.too_early();
        };
        if self.deleting.contains(&path) {
            return Reply::none();
        }
        self.deleting.push(path.clone());
        self.send(Job::Fate { path, erase, seen });
        Reply::redraw_all()
    }

    /// The worker's answer to [`Viewer::ask_delete`]. A picture left meanwhile stays, as the
    /// question would stand over another one.
    pub(crate) fn fated(&mut self, path: PathBuf, mode: DeleteMode, others: &Others, seen: Source) {
        self.deleting.retain(|p| *p != path);
        if self.folder.current() != Some(path.as_path()) {
            self.say(tr!("delete-left", name = reprisefs::bincap::label(&path)));
            return;
        }
        if !mode.ask {
            return self.delete_now(path, mode.erases_all(), seen);
        }
        let name = reprisefs::bincap::label(&path);
        let (title, text) =
            delete_prompt(ConfirmKind::File, &name, 1, mode.erases_all(), mode.no_bin);
        let text = mode.lead(others.lead(ConfirmKind::File, text));
        let buttons = vec![dlgtemplate::yes(), dlgtemplate::no()];
        let default = dlgtemplate::delete_default_index(&buttons, mode.erases_all());
        let fields = msgbox::Fields {
            text,
            icon: Some(repriseapp::box_icon(&["user-trash-full"])),
            buttons,
            default,
            ..Default::default()
        };
        let b = MsgBox::on_template(title, Template::MessageBox, fields);
        self.delete.ask(b, (path, mode.erases_all(), seen));
    }

    fn delete_now(&mut self, path: PathBuf, erase: bool, seen: Source) {
        self.deleting.push(path.clone());
        self.send(Job::Delete { path, erase, seen });
    }

    pub(crate) fn delete_event(&mut self, win: WinId, ev: Event, ctx: &Ctx) -> Reply {
        match self.delete.event(win, &ev, &ctx.text, &ctx.forms()) {
            Answer::Closed((path, erase, seen), picked) => {
                if picked == Some(0) {
                    self.delete_now(path, erase, seen);
                }
                Reply::redraw_all()
            }
            Answer::Redraw => Reply::redraw(),
            Answer::None => Reply::none(),
        }
    }

    /// The file of a Delete is no longer the one the box showed, so nothing went.
    pub(crate) fn another(&mut self, path: &Path) {
        self.deleting.retain(|p| p != path);
        let shown = match self.folder.current() == Some(path) {
            false => "left",
            true if self.turn_unsaved() => "turned",
            true => {
                self.load_current();
                "again"
            }
        };
        let name = reprisefs::bincap::label(path);
        self.fail(&tr!("delete-changed", name = name, shown = shown));
    }

    pub(crate) fn deleted(&mut self, path: &Path, result: Result<(), String>) {
        self.deleting.retain(|p| p != path);
        match result {
            Ok(()) => {
                if self.folder.remove(path) {
                    self.load_current();
                }
            }
            Err(e) => {
                log::warn!("delete {}: {e}", path.display());
                let name = reprisefs::bincap::label(path);
                self.fail(&reprisefs::dialogops::delete_failed(&name, &e));
            }
        }
    }

    /// On the shown picture's folder, or where the last Open was confirmed.
    pub(crate) fn open_dialog(&mut self) {
        let fields = Fields {
            title: tr!("title-open"),
            accept_label: reprisekit::kit_tr!("open"),
            mode: DlgMode::Open,
            filters: filters(),
        };
        let units = repriseapp::start_forms().text;
        let dir = self.folder.current().and_then(Path::parent);
        self.open = Some(self.host.open_at(dir, pictures, fields, units));
    }

    /// A typed folder opens in the dialog; a file shows, with its folder's pictures around it.
    pub(crate) fn open_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        let Some(dlg) = self.open.as_mut() else {
            return Reply::none();
        };
        match (self.host).drive(dlg, &ev, ctx) {
            Driven::Reply(r) => *r,
            Driven::Picked(path) => {
                self.open = None;
                self.leave(save::Leave::Show(path))
            }
            Driven::Cancelled => {
                self.open = None;
                Reply::redraw_all()
            }
        }
    }
}
