//! File > Page Setup..., Print Preview... and Print...: the picture placed on the page as Page Setup's scaling
//! says, at the screen's resolution.

use super::*;
use repriseapp::print::{Doc, Step};

impl Paint {
    /// Open Print for a copy of the picture; the print thread shrinks it while the dialog looks
    /// for printers.
    pub(crate) fn open_print(&mut self, ctx: &Ctx) {
        self.commit_text();
        let (doc, title) = self.print_doc();
        self.printing.from_file(self.path.as_deref());
        self.printing.print(doc, &title, ctx);
    }

    pub(crate) fn open_preview(&mut self, ctx: &Ctx) {
        self.commit_text();
        let (doc, title) = self.print_doc();
        self.printing.from_file(self.path.as_deref());
        self.printing.preview(doc, &title, ctx);
    }

    /// The picture as shown, a floating selection laid on it, and its title.
    pub(crate) fn print_doc(&self) -> (Doc, String) {
        let img = self.doc.composite(self.doc.img.bounds());
        let (w, h) = (img.w.max(0) as u32, img.h.max(0) as u32);
        let picture = Canvas::from_pixels(w, h, img.on(crate::bitmap::WHITE));
        let doc = Doc::Picture {
            picture: std::sync::Arc::new(picture),
            turns: 0,
            dpi: repriseapp::print::SCREEN_DPI,
            jpeg: None,
        };
        let title = self
            .path
            .as_ref()
            .and_then(|p| p.file_name())
            .map_or_else(|| tr!("untitled"), |n| n.to_string_lossy().into_owned());
        (doc, title)
    }

    pub(crate) fn print_event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        match self.printing.event(win, &ev, ctx) {
            Step::Reply(r) => *r,
            Step::SetupChanged => Reply::redraw_all(),
        }
    }
}
