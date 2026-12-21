//! File > Page Setup..., Print Preview... and Print...: the picture shown, turned as it shows, placed on the page
//! as Page Setup's scaling says at the resolution its file states. A JPEG goes into the job as its
//! file is, when the file still holds the picture shown.

use super::*;
use crate::save::{Rewrite, Why, fingerprint};
use repriseapp::print::{Doc, JpegFile, Step};
use std::sync::Arc;

impl Viewer {
    /// Open Print for the picture shown; its first frame for an animation.
    pub(crate) fn open_print(&mut self, ctx: &Ctx) {
        if let Some((doc, title)) = self.print_doc() {
            self.printing.from_file(self.folder.current());
            self.printing.print(doc, &title, ctx);
        }
    }

    pub(crate) fn open_preview(&mut self, ctx: &Ctx) {
        if let Some((doc, title)) = self.print_doc() {
            self.printing.from_file(self.folder.current());
            self.printing.preview(doc, &title, ctx);
        }
    }

    fn print_doc(&self) -> Option<(Doc, String)> {
        let p = self.picture.as_ref()?;
        let (frame, _) = p.frames.first()?;
        let doc = Doc::Picture {
            picture: frame.clone(),
            turns: self.view.turns,
            dpi: p.dpi.unwrap_or(repriseapp::print::SCREEN_DPI),
            jpeg: self.print_jpeg(p),
        };
        let title = self
            .folder
            .current()
            .and_then(|p| p.file_name())
            .map_or_else(|| tr!("name"), |n| n.to_string_lossy().into_owned());
        Some((doc, title))
    }

    /// The open file, which a job holds as it is when it is a JPEG that has not changed since
    /// `p` was read from it.
    fn print_jpeg(&self, p: &Picture) -> Option<JpegFile> {
        if p.animated_file || p.rewrite == Rewrite::ScreenOnly(Why::Type) {
            return None;
        }
        let read = p.fingerprint;
        Some(JpegFile {
            path: self.folder.current()?.to_path_buf(),
            same: Arc::new(move |bytes| fingerprint(bytes) == read),
        })
    }

    pub(crate) fn print_event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        match self.printing.event(win, &ev, ctx) {
            Step::Reply(r) => *r,
            Step::SetupChanged => Reply::redraw_all(),
        }
    }
}
