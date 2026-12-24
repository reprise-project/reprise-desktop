//! Drags, drops and pastes onto the File name field.

use super::{FileDlg, Focus, Hit, NamePaste};
use crate::classic::widgets::LINE_H;
use crate::raster::Rect;
use crate::text::TextRenderer;

/// Where a drop on a file dialog landed ([`FileDlg::land_drop`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameLanding {
    /// The navigation pane, which pins the folders dropped.
    Pane,
    /// The file list, which goes to the folder of what is dropped.
    List,
    /// File name, at this byte of its text.
    Name(usize),
}

impl FileDlg {
    /// A drag at (`x`, `y`) in `r`: over File name the field shows a drop caret there and takes
    /// the drag (`true`), and the navigation pane takes it to pin what it drops
    /// ([`FileDlg::drops_on_pane`]); anywhere else the drop caret goes.
    pub fn drag_over(&mut self, text: &TextRenderer, px: u32, r: Rect, x: i32, y: i32) -> bool {
        let hit = self.hit(text, px, r, x, y);
        self.chrome.list_drop = false;
        self.chrome.pane_drop = !self.views_open && matches!(hit, Some(Hit::NavPane(_)));
        if self.chrome.pane_drop {
            self.name_drop = None;
            return true;
        }
        if self.views_open || hit != Some(Hit::FileName) {
            self.name_drop = None;
            return false;
        }
        let first = match self.name_drop {
            Some((_, first)) => first,
            None => self.name_first(),
        };
        self.name_drop = Some((x, first));
        true
    }

    /// [`FileDlg::drag_over`] for a drag of files, which the file list takes as well.
    pub fn drag_files_over(
        &mut self,
        text: &TextRenderer,
        px: u32,
        r: Rect,
        x: i32,
        y: i32,
    ) -> bool {
        if self.drag_over(text, px, r, x, y) {
            return true;
        }
        let hit = self.hit(text, px, r, x, y);
        self.chrome.list_drop = !self.views_open && matches!(hit, Some(Hit::Shell(_)));
        self.chrome.list_drop
    }

    /// The drag left or ended: `true` when a drop caret was showing.
    pub fn drag_leave(&mut self) -> bool {
        (self.chrome.pane_drop, self.chrome.list_drop) = (false, false);
        self.name_drop.take().is_some()
    }

    /// The drag rests on the navigation pane: the folders it drops are pinned, by the host.
    pub fn drops_on_pane(&self) -> bool {
        self.chrome.pane_drop
    }

    /// The byte of File name at `x` px in from its text's left, when it shows from byte `first`.
    pub(super) fn name_index_at(
        &self,
        text: &TextRenderer,
        px: u32,
        first: usize,
        x: i32,
    ) -> usize {
        crate::textedit::field_index_at(text, self.filename.text(), first, x, px)
    }

    /// The byte of File name, as last drawn in `r`, at `x`.
    pub(super) fn name_at(&self, text: &TextRenderer, px: u32, r: Rect, x: i32) -> usize {
        let inner = self.name_inner(text, px, r);
        self.name_index_at(text, px, self.name_first(), x - inner.x)
    }

    /// The first byte shown one step on for a drag resting at File name's edge
    /// ([`crate::textedit::drag_scroll`]), None when it stays.
    pub fn drag_scroll(&self, text: &TextRenderer, px: u32, r: Rect) -> Option<usize> {
        let (x, first) = self.name_drop?;
        let inner = self.name_inner(text, px, r);
        let s = &self.filename.text();
        crate::textedit::drag_scroll(text, s, first, inner.width, LINE_H, x - inner.x, px)
    }

    /// Take [`FileDlg::drag_scroll`]'s step, for a host's tick; `true` when the field moved.
    pub fn drag_tick(&mut self, text: &TextRenderer, px: u32, r: Rect) -> bool {
        let Some(to) = self.drag_scroll(text, px, r) else {
            return false;
        };
        if let Some((_, first)) = &mut self.name_drop {
            *first = to;
        }
        true
    }

    /// Notes the field the paste key was pressed in, [`FileDlg::focused_edit`], as where the
    /// clipboard text it asks for goes.
    pub fn ask_paste(&mut self) {
        self.paste_to = match self.focus {
            _ if self.shell.edit.is_some() => Some(NamePaste::Rename(self.renames)),
            Focus::FileName => Some(NamePaste::FileName),
            Focus::Address if self.chrome.nav.crumbs.editing() => Some(NamePaste::Address),
            Focus::Search => Some(NamePaste::Search),
            _ => None,
        };
    }

    /// The clipboard's text into the field its paste key was pressed in ([`FileDlg::ask_paste`]):
    /// that rename box while it is still open (no `/`), File name, or the address or search
    /// while it keeps the focus, its first line as [`TextEdit::paste`] takes it; Save's Files of
    /// type follows a pasted File name. `true` when the field changed.
    pub fn paste(&mut self, text: &str) -> bool {
        match self.paste_to {
            Some(NamePaste::Rename(n)) if n == self.renames => {
                (self.shell.edit.as_mut()).is_some_and(|(_, ed)| ed.paste(text, &['/']))
            }
            Some(NamePaste::FileName) if self.filename.paste(text, &[]) => {
                self.typed = self.filename.text().to_string();
                self.name_edited();
                true
            }
            Some(NamePaste::Address) if self.focus == Focus::Address => {
                let edit = self.chrome.nav.crumbs.edit.combo.edit.as_mut();
                edit.is_some_and(|ed| ed.paste(text, &[]))
            }
            Some(NamePaste::Search) if self.focus == Focus::Search => {
                if !self.chrome.nav.search.edit.paste(text, &[]) {
                    return false;
                }
                self.searched();
                true
            }
            _ => false,
        }
    }

    /// A drag was dropped in `r` and ends: what takes it when its data arrives, None when
    /// nothing was taking it. The drop caret goes.
    pub fn land_drop(&mut self, text: &TextRenderer, px: u32, r: Rect) -> Option<NameLanding> {
        let landed = if self.chrome.pane_drop {
            Some(NameLanding::Pane)
        } else if self.chrome.list_drop {
            Some(NameLanding::List)
        } else if let Some((x, first)) = self.name_drop {
            let inner = self.name_inner(text, px, r);
            let first = first.min(self.filename.text().len());
            Some(NameLanding::Name(self.name_index_at(
                text,
                px,
                first,
                x - inner.x,
            )))
        } else {
            None
        };
        self.drag_leave();
        landed
    }

    /// `line` into File name at byte `at`, or its end, as [`TextEdit::drop_text`] puts it; Save's
    /// Files of type follows, and the field takes the focus. `false` when nothing went in.
    pub fn drop_text_at(&mut self, at: usize, line: &crate::textedit::DropLine) -> bool {
        if !self.filename.drop_text(at, line) {
            return false;
        }
        self.typed = self.filename.text().to_string();
        self.name_edited();
        self.focus = Focus::FileName;
        true
    }

    /// File name's text replaced by dropped files' `names`, selected: as the field takes a
    /// selection of several (quoted) where the dialog picks several, else the first.
    pub fn set_dropped_names(&mut self, names: &[String]) -> bool {
        let text = match names {
            [] => return false,
            [_, _, ..] if self.multi() => names
                .iter()
                .map(|n| format!("\"{n}\""))
                .collect::<Vec<_>>()
                .join(" "),
            [first, ..] if !first.contains('/') => {
                self.set_file_name(first);
                self.focus = Focus::FileName;
                return true;
            }
            [first, ..] => first.clone(),
        };
        self.type_file_name(&text);
        self.focus = Focus::FileName;
        true
    }
}
