//! File > Save a Copy: the file's bytes as they were read, also of a document that a password
//! protects. The document shown stays. The windows take no input until the copy is written.

use super::*;
use repriseapp::asks::Answer;
use repriseapp::filedlg::taken;
use repriseapp::oneshot::MsgBox;
use repriseapp::saveas;
use reprisekit::controls::filedlg::{DlgMode, Fields};
use reprisekit::kit_tr;

pub(crate) struct Saving {
    job: saveas::Worker<()>,
    to: PathBuf,
}

impl Viewer {
    /// In the document's folder, or the one of the archive it came out of.
    pub(crate) fn save_copy_dialog(&mut self) {
        let Some(path) = &self.path else {
            return;
        };
        let fields = Fields {
            title: tr!("title-save-copy"),
            accept_label: reprisekit::kit_tr!("save"),
            mode: DlgMode::Save,
            multiple: false,
            filters: vec![tr!("filter-pdf")],
        };
        let units = repriseapp::start_forms().text;
        let dir = reprisefs::archivecopy::dialog_folder(path);
        let mut dlg = self.host.open_at(dir.as_deref(), dialogs::home, fields, units);
        dlg.set_file_name(&reprisefs::names::of(path));
        self.open = Some(dlg);
    }

    /// The dialog stays until the copy is written. A name without `.pdf` gets it, unless quoted.
    pub(crate) fn copy_picked(&mut self, mut path: PathBuf) -> Reply {
        let pdf = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"));
        if !pdf && !self.open.as_ref().is_some_and(FileDlg::name_quoted) {
            path.as_mut_os_string().push(".pdf");
        }
        if !taken(&path) {
            return self.save_copy(path);
        }
        let text = kit_tr!("already-exists", path = path.display().to_string());
        let icon = Some(repriseapp::box_icon(repriseapp::QUESTION_ICON));
        let b =
            MsgBox::ask(tr!("name"), text, icon).buttons(vec![kit_tr!("yes"), kit_tr!("no")], 1);
        self.replace.ask_over(OPEN, b, path);
        Reply::redraw_all()
    }

    pub(crate) fn replace_event(&mut self, win: WinId, ev: &Event, ctx: &Ctx) -> Reply {
        match self.replace.event(win, ev, &ctx.text, &ctx.forms()) {
            Answer::Closed(path, Some(0)) => self.save_copy(path),
            Answer::Closed(..) => Reply::redraw_all(),
            Answer::Redraw => Reply::redraw(),
            Answer::None => Reply::none(),
        }
    }

    fn save_copy(&mut self, to: PathBuf) -> Reply {
        let Some(doc) = &self.doc else {
            return Reply::redraw_all();
        };
        let (bytes, at) = (doc.bytes.clone(), to.clone());
        let write = move || {
            reprisefs::ops::write_document(&at, &bytes)
                .map_err(|e| reprisefs::ops::save_why(&at, &e))
        };
        match saveas::Worker::spawn("docview-copy", repriseapp::waker(), write) {
            Ok(job) => self.saving = Some(Saving { job, to }),
            Err(e) => self.copy_failed(&to, &reprisekit::ioerr::why(&e)),
        }
        Reply::redraw_all()
    }

    fn copy_failed(&mut self, to: &Path, why: &str) {
        log::warn!("save a copy: {why}");
        let icon = Some(repriseapp::box_icon(repriseapp::WARNING_ICON));
        let text = tr!("save-failed", name = reprisefs::names::of(to), error = why);
        self.error.show_over(OPEN, &tr!("name"), text, icon);
    }

    pub(crate) fn copy_woke(&mut self) -> Option<Reply> {
        let done = self.saving.as_ref()?.job.ended()?;
        let Saving { to, .. } = self.saving.take()?;
        match done {
            Ok(()) => self.open = None,
            Err(why) => self.copy_failed(&to, &why),
        }
        Some(Reply::redraw_all())
    }

    pub(crate) fn saving_text(&self) -> Option<String> {
        let to = &self.saving.as_ref()?.to;
        Some(tr!("saving", name = reprisefs::names::of(to)))
    }
}
