//! An editable combo's path completion ([`Combo::complete`]): typed and pasted text goes through
//! it, the arrows step its list while the combo's own list is closed, and its list lies under the
//! field, drawn, hit and read out with the combo's owner. The glue itself lives on
//! [`PathComplete`] and its free fns, which the file dialog's File name field shares.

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
    /// The completion and the edit it completes, for the host's folder listings.
    pub fn completion_mut(&mut self) -> Option<(&mut PathComplete, &mut TextEdit)> {
        Some((self.complete.as_deref_mut()?, self.edit.as_mut()?))
    }

    /// Whether the completion's list shows.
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

    /// `text` pasted into the field, completed as typing is. False when the field is no edit.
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

    /// A press on the completion's list: a row replaces the name being typed; the frame and the
    /// scrollbar (`None`) close it.
    pub fn take_completion(&mut self, row: Option<usize>) {
        match (self.complete.as_mut(), self.edit.as_mut()) {
            (Some(pc), Some(e)) => pc.take_or_close(e, row),
            (Some(pc), None) => pc.close(),
            _ => {}
        }
    }

    /// The pointer over the completion's row `Some(i)` or off its rows
    /// ([`PathComplete::hover`]): whether the highlight moved.
    pub fn hover_completion(&mut self, row: Option<usize>) -> bool {
        self.complete.as_mut().is_some_and(|pc| pc.hover(row))
    }

    /// The wheel turned `lines` rows while `rows` of the completion's list show
    /// ([`PathComplete::wheel`]): true when the list scrolled.
    pub fn wheel_completion(&mut self, rows: usize, lines: i32) -> bool {
        self.complete
            .as_mut()
            .is_some_and(|pc| pc.wheel(rows, lines))
    }

    /// Closes the completion's list until the next edit, so a listing that lands later opens
    /// nothing. True when a list showed.
    pub fn close_completion(&mut self) -> bool {
        let Some(pc) = self.complete.as_mut() else {
            return false;
        };
        let showed = pc.is_open();
        pc.close();
        showed
    }
}

/// The completion's list for the field at `field` while it shows ([`pathcomplete::layout`]).
pub fn completion_layout(
    c: &Combo,
    field: Rect,
    room: Option<Rect>,
    cm: &ControlMetrics,
) -> Option<pathcomplete::Layout> {
    pathcomplete::open_layout(c.complete.as_deref()?, field, room, cm)
}

/// The completion's list at (`x`, `y`): `Some` on the list, holding its row, or `None` on its
/// frame or scrollbar.
pub fn completion_hit(
    c: &Combo,
    lay: &pathcomplete::Layout,
    x: i32,
    y: i32,
) -> Option<Option<usize>> {
    pathcomplete::list_hit(c.complete.as_deref()?, lay, x, y)
}

/// The completion's open list, unless a host shows it on a popup.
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

/// The completion's open list under the combo's node `combo`.
pub fn access_completion(c: &Combo, lay: &pathcomplete::Layout, tree: &mut Tree, combo: NodeId) {
    if let Some(pc) = c.complete.as_deref() {
        pathcomplete::access(pc, lay, tree, combo);
    }
}
