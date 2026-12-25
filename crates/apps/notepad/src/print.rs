//! Page Setup, Print Preview and Print: the text in the document's font, wrapped between the
//! margins.

use super::*;
use repriseapp::print::{Doc, Step, TextFont};

impl Notepad {
    pub(crate) fn open_print(&mut self, ctx: &Ctx) {
        let (doc, title) = self.print_doc();
        self.printing.from_file(self.path.as_deref());
        self.printing.print(doc, &title, ctx);
    }

    pub(crate) fn open_preview(&mut self, ctx: &Ctx) {
        let (doc, title) = self.print_doc();
        self.printing.from_file(self.path.as_deref());
        self.printing.preview(doc, &title, ctx);
    }

    /// The text as it prints and the file name its header and footer show.
    fn print_doc(&self) -> (Doc, String) {
        let s = &self.settings;
        let doc = Doc::Text {
            font: TextFont { family: s.font.clone(), bold: s.bold, italic: s.italic, pt: s.size },
            lines: self.edit.lines().to_vec(),
        };
        (doc, self.doc_name())
    }

    pub(crate) fn print_event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        match self.printing.event(win, &ev, ctx) {
            Step::Reply(r) => *r,
            Step::SetupChanged => {
                self.settings.page = Some(self.printing.setup.clone());
                self.save_settings();
                Reply::redraw_all()
            }
        }
    }
}
