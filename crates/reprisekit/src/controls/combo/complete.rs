//! An editable combo's path completion ([`Combo::complete`]). The glue lives on [`PathComplete`]
//! and its free fns, which the file dialog's File name field shares.

use super::Combo;
use crate::access::{Tree, accesskit::NodeId};
use crate::controls::form::Key;
use crate::controls::metrics::ControlMetrics;
use crate::controls::pathcomplete::{self, PathComplete};
use crate::look::Paint;
use crate::raster::{Canvas, Rect};
use crate::text::TextRenderer;
use crate::textedit::{EditKey, TextEdit};

impl Combo {
    /// For the host's folder listings.
    pub fn completion_mut(&mut self) -> Option<(&mut PathComplete, &mut TextEdit)> {
        Some((self.complete.as_deref_mut()?, self.edit.as_mut()?))
    }

    pub fn completing(&self) -> bool {
        self.complete.as_ref().is_some_and(|pc| pc.is_open())
    }

    /// Editing key `k` into the field, through the completion when there is one: whether the
    /// text changed, `None` when the field is no edit.
    pub fn edit_key(&mut self, k: EditKey) -> Option<bool> {
        let e = self.edit.as_mut()?;
        let before = e.text().to_string();
        match self.complete.as_mut() {
            Some(pc) => {
                pc.edit(e, k);
            }
            None => {
                e.key(k);
            }
        }
        Some(e.text() != before)
    }

    /// Completed as typing is. False when the field is no edit.
    pub fn paste(&mut self, text: &str) -> bool {
        let Some(e) = self.edit.as_mut() else {
            return false;
        };
        match self.complete.as_mut() {
            Some(pc) => pc.paste(e, text),
            None => {
                e.paste(text, &[]);
            }
        }
        true
    }

    /// `key` for the completion while the combo's own list is closed: true when it took it.
    pub fn completion_key(&mut self, key: &Key) -> bool {
        match (self.open, self.complete.as_mut(), self.edit.as_mut()) {
            (None, Some(pc), Some(e)) => pc.nav_key(e, key),
            _ => false,
        }
    }

    /// A row replaces the name being typed; `None`, the frame or the scrollbar, closes the list.
    pub fn take_completion(&mut self, row: Option<usize>) {
        match (self.complete.as_mut(), self.edit.as_mut()) {
            (Some(pc), Some(e)) => pc.take_or_close(e, row),
            (Some(pc), None) => pc.close(),
            _ => {}
        }
    }

    /// `None` off the rows. Whether the highlight moved ([`PathComplete::hover`]).
    pub fn hover_completion(&mut self, row: Option<usize>) -> bool {
        self.complete.as_mut().is_some_and(|pc| pc.hover(row))
    }

    /// `rows` is how many of the list's rows show. True when the list scrolled
    /// ([`PathComplete::wheel`]).
    pub fn wheel_completion(&mut self, rows: usize, lines: i32) -> bool {
        self.complete
            .as_mut()
            .is_some_and(|pc| pc.wheel(rows, lines))
    }

    /// Closed until the next edit, so a listing that lands later opens nothing. True when a list
    /// showed.
    pub fn close_completion(&mut self) -> bool {
        let Some(pc) = self.complete.as_mut() else {
            return false;
        };
        let showed = pc.is_open();
        pc.close();
        showed
    }
}

/// None while it does not show ([`pathcomplete::layout`]).
pub fn completion_layout(
    c: &Combo,
    field: Rect,
    room: Option<Rect>,
    cm: &ControlMetrics,
) -> Option<pathcomplete::Layout> {
    pathcomplete::open_layout(c.complete.as_deref()?, field, room, cm)
}

/// `Some` on the list: its row, or `None` on its frame or scrollbar.
pub fn completion_hit(
    c: &Combo,
    lay: &pathcomplete::Layout,
    x: i32,
    y: i32,
) -> Option<Option<usize>> {
    pathcomplete::list_hit(c.complete.as_deref()?, lay, x, y)
}

/// Leaves the list out when a host shows it on a popup.
pub fn draw_completion(
    c: &Combo,
    canvas: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    lay: &pathcomplete::Layout,
    px: u32,
) {
    if let Some(pc) = c.complete.as_deref() {
        pathcomplete::draw_owned(pc, canvas, text, p, lay, px);
    }
}

/// Under the combo's node `combo`.
pub fn access_completion(c: &Combo, lay: &pathcomplete::Layout, tree: &mut Tree, combo: NodeId) {
    if let Some(pc) = c.complete.as_deref() {
        pathcomplete::access(pc, lay, tree, combo);
    }
}
