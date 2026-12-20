//! The delete prompt, the error box and the Open dialog.

use super::*;
use repriseapp::asks::Answer;
use repriseapp::filedlg::Driven;
use reprisefs::bincap::{ConfirmKind, DeleteMode, delete_prompt};
use reprisekit::controls::dlgtemplate::{self, Template};
use reprisekit::controls::filedlg::{DlgMode, Fields};
use reprisekit::controls::msgbox;

/// The Open dialog's Files of type rows: the pictures the viewer decodes, then everything.
/// Where Open and Save As start with no picture's folder and no last one.
pub(crate) fn pictures() -> PathBuf {
    reprisefs::places::dialog_start("PICTURES", "Pictures")
}

fn filters() -> Vec<String> {
    let globs: Vec<String> = repriseapp::decode::EXTS
        .iter()
        .map(|e| format!("*.{e}"))
        .collect();
    vec![
        tr!("filter-pictures", globs = globs.join(";")),
        tr!("filter-all"),
    ]
}

impl Viewer {
    /// Shows `text` in the error box.
    pub(crate) fn fail(&mut self, text: &str) {
        let icon = self.warn_icon.clone();
        self.error.show(&tr!("name"), text.into(), icon);
    }

    /// [`Viewer::fail`] over the dialog `parent`.
    pub(crate) fn fail_over(&mut self, parent: WinId, text: &str) {
        let icon = self.warn_icon.clone();
        self.error
            .show_over(parent, &tr!("name"), text.into(), icon);
    }

    /// Asks whether every screen in `screens` takes `path` as its background or only `screen`,
    /// the window's; Enter keeps every screen.
    pub(crate) fn ask_screens(
        &mut self,
        path: PathBuf,
        screen: String,
        screens: Vec<String>,
    ) -> Reply {
        let fields = msgbox::Fields {
            text: tr!("background-which-screens"),
            icon: self.question_icon.clone(),
            buttons: vec![
                tr!("background-all-screens"),
                tr!("background-this-screen"),
                reprisekit::kit_tr!("cancel"),
            ],
            default: 0,
            min_text_h: None,
            min_w: 0,
            max_w: 0,
        };
        let b = MsgBox::on_template(tr!("name"), Template::MessageBox, fields);
        self.questions
            .ask(b, save::Question::Background(path, screen, screens));
        Reply::redraw_all()
    }

    /// Delete, or Shift+Delete (`erase`): the drive and the Recycle Bin settings say whether it
    /// asks first and whether the file can be recycled, read on the worker.
    pub(crate) fn ask_delete(&mut self, erase: bool) -> Reply {
        let Some(path) = self.folder.current().map(Path::to_path_buf) else {
            return Reply::none();
        };
        if !self.delete.is_empty() || self.walk.is_some() {
            return Reply::none();
        }
        self.send(Job::Fate { path, erase });
        Reply::redraw_all()
    }

    /// The worker's answer to [`Viewer::ask_delete`]: the prompt, or the delete at once.
    pub(crate) fn fated(&mut self, path: PathBuf, mode: DeleteMode) -> bool {
        if self.folder.current() != Some(path.as_path())
            || self.delete.iter().any(|(_, (p, _))| *p == path)
        {
            return false;
        }
        if !mode.ask {
            self.send(Job::Delete {
                path,
                erase: mode.erases_all(),
            });
            return true;
        }
        let name = reprisefs::bincap::label(&path);
        let (title, text) =
            delete_prompt(ConfirmKind::File, &name, 1, mode.erases_all(), mode.no_bin);
        let buttons = vec![dlgtemplate::yes(), dlgtemplate::no()];
        let default = dlgtemplate::delete_default_index(&buttons, mode.erases_all());
        let fields = msgbox::Fields {
            text,
            icon: self.trash_icon.clone(),
            buttons,
            default,
            min_text_h: None,
            min_w: 0,
            max_w: 0,
        };
        let b = MsgBox::on_template(title, Template::MessageBox, fields);
        self.delete.ask(b, (path, mode.erases_all()));
        true
    }

    pub(crate) fn delete_event(&mut self, win: WinId, ev: Event) -> Reply {
        match self.delete.event(win, &ev, &self.dialog_text, &self.forms) {
            Answer::Closed((path, erase), picked) => {
                if picked == Some(0) {
                    self.send(Job::Delete { path, erase });
                }
                Reply::redraw_all()
            }
            Answer::Redraw => Reply::redraw(),
            Answer::None => Reply::none(),
        }
    }

    /// The file is in the Recycle Bin or gone: the next picture shows. A failure says why.
    pub(crate) fn deleted(&mut self, path: &Path, result: Result<(), String>) {
        match result {
            Ok(()) => {
                if self.folder.current() == Some(path) {
                    self.folder.remove_current();
                    self.load_current();
                } else {
                    self.folder.pictures.retain(|p| p != path);
                }
            }
            Err(e) => {
                log::warn!("delete {}: {e}", path.display());
                let name = reprisefs::bincap::label(path);
                self.fail(&tr!("delete-failed", name = name, error = e));
            }
        }
    }

    /// File > Open, on the shown picture's folder or where the last Open was confirmed.
    pub(crate) fn open_dialog(&mut self) {
        let fields = Fields {
            title: tr!("title-open"),
            accept_label: tr!("open-button"),
            mode: DlgMode::Open,
            multiple: false,
            filters: filters(),
        };
        let units = self.forms.text;
        let dir = self.folder.current().and_then(Path::parent);
        self.open = Some(self.host.open_at(dir, pictures, fields, units));
    }

    /// A typed folder opens in the dialog; a file shows, with its folder's pictures around it.
    pub(crate) fn open_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        let Some(dlg) = self.open.as_mut() else {
            return Reply::none();
        };
        match (self.host).drive(dlg, &ev, &self.dialog_text, &self.forms, ctx) {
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
