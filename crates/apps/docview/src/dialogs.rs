//! The error box, the Open dialog, and File > Page Setup, Print Preview and Print.

use super::*;
use repriseapp::filedlg::Driven;
use repriseapp::print::Step;
use reprisekit::controls::filedlg::{DlgMode, Fields};

impl Viewer {
    /// Shows `text` in the error box.
    pub(crate) fn fail(&mut self, text: &str) {
        let icon = self.warn_icon.clone();
        self.error.show(&tr!("name"), text.into(), icon);
    }

    /// File > Open, on the shown document's folder or where the last Open was confirmed.
    pub(crate) fn open_dialog(&mut self) {
        let fields = Fields {
            title: tr!("title-open"),
            accept_label: tr!("open-button"),
            mode: DlgMode::Open,
            multiple: false,
            filters: vec![tr!("filter-pdf"), tr!("filter-all")],
        };
        let units = self.forms.text;
        let dir = self.path.as_deref().and_then(Path::parent);
        let home = || std::env::var_os("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from);
        self.open = Some(self.host.open_at(dir, home, fields, units));
    }

    /// A typed folder opens in the dialog; a file opens in place of the document shown.
    pub(crate) fn open_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        let Some(dlg) = self.open.as_mut() else {
            return Reply::none();
        };
        match (self.host).drive(dlg, &ev, &self.dialog_text, &self.forms, ctx) {
            Driven::Reply(r) => *r,
            Driven::Picked(path) => {
                self.open = None;
                self.open_picked(path)
            }
            Driven::Cancelled => {
                self.open = None;
                Reply::redraw_all()
            }
        }
    }

    /// Opens `path`, picked in the Open dialog or dropped on the window, in place of the
    /// document shown; a failure shows in the error box.
    pub(crate) fn open_picked(&mut self, path: PathBuf) -> Reply {
        self.show(path);
        self.from_dialog = true;
        Reply::redraw_all()
    }

    pub(crate) fn open_print(&mut self, ctx: &Ctx) {
        if let Some((doc, title)) = self.print_doc() {
            self.printing.from_file(self.path.as_deref());
            self.printing.print(doc, &title, ctx);
        }
    }

    pub(crate) fn open_preview(&mut self, ctx: &Ctx) {
        if let Some((doc, title)) = self.print_doc() {
            self.printing.from_file(self.path.as_deref());
            let page = u32::try_from(self.current).unwrap_or(u32::MAX);
            self.printing.preview_at(doc, &title, page, ctx);
        }
    }

    /// The document's pages, each drawn for the sheet by a renderer of the drawing thread's own.
    pub(crate) fn print_doc(&self) -> Option<(repriseapp::print::Doc, String)> {
        let doc = self.doc.as_ref()?;
        let pages = print::doc(
            Program::this(),
            DEADLINES,
            doc.bytes.clone(),
            doc.password.clone(),
            doc.pages.clone(),
        );
        let title = (self.path.as_deref())
            .and_then(Path::file_name)
            .map_or_else(|| tr!("name"), |n| n.to_string_lossy().into_owned());
        Some((pages, title))
    }

    pub(crate) fn print_event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        match self.printing.event(win, &ev, ctx) {
            Step::Reply(r) => *r,
            Step::SetupChanged => Reply::redraw_all(),
        }
    }
}
