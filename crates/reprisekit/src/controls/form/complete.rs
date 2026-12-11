//! An editable combo's line: typed text, and the path completion a host hangs on it
//! ([`Form::set_completion`]), whose list lies over the form and draws, hits and reads out with it.
//! The glue lives on [`Combo`] (`combo/complete.rs`) and [`PathComplete`].

use crate::access::{Tree, accesskit::NodeId};
use crate::controls::combo::{self, Combo};
use crate::controls::pathcomplete::{self, PathComplete};
use crate::look::Paint;
use crate::raster::Canvas;
use crate::text::TextRenderer;
use crate::textedit::{EditKey, TextEdit};

use super::{Control, Event, Form, Hit, Key, Part};

impl Form {
    /// Completes the path typed into editable combo `id` with `pc`.
    pub fn set_completion(&mut self, id: &'static str, pc: PathComplete) {
        if let Some(i) = self.index_of(id)
            && let Some(c) = self.combo_mut(i)
        {
            c.complete = Some(Box::new(pc));
        }
    }

    /// The completion and the edit it completes, for the host's folder listings.
    pub fn completion_mut(&mut self) -> Option<(&mut PathComplete, &mut TextEdit)> {
        let i = self.completed()?;
        self.combo_mut(i)?.completion_mut()
    }

    /// Closes the completion's list until the next edit, so a listing that lands later opens
    /// nothing. True when a list showed.
    pub fn close_completion(&mut self) -> bool {
        self.completed()
            .and_then(|i| self.combo_mut(i))
            .is_some_and(Combo::close_completion)
    }

    /// The completed combo's index.
    fn completed(&self) -> Option<usize> {
        (self.items.iter())
            .position(|it| matches!(&it.control, Control::Combo(c) if c.complete.is_some()))
    }

    fn combo_mut(&mut self, i: usize) -> Option<&mut Combo> {
        match &mut self.items[i].control {
            Control::Combo(c) => Some(c),
            _ => None,
        }
    }

    /// Typed text `s` into item `i` when it is an editable combo: its event, else `None`.
    pub(super) fn combo_typed(&mut self, i: usize, s: &str) -> Option<Event> {
        matches!(&self.items[i].control, Control::Combo(c) if c.edit.is_some())
            .then(|| self.combo_edit(i, EditKey::Insert(s.into())))
    }

    /// Editing key `k` into editable combo `i`, through its completion.
    pub(super) fn combo_edit(&mut self, i: usize, k: EditKey) -> Event {
        let id = self.items[i].id;
        match self.combo_mut(i).and_then(|c| c.edit_key(k)) {
            Some(true) => Event::Changed(id),
            Some(false) => Event::Redraw,
            None => Event::None,
        }
    }

    /// A paste into editable combo `i`, completed as typing is.
    pub(super) fn combo_paste(&mut self, i: usize, text: &str) -> Event {
        let id = self.items[i].id;
        if self.combo_mut(i).is_some_and(|c| c.paste(text)) {
            Event::Changed(id)
        } else {
            Event::None
        }
    }

    /// `key` for the completion while its combo has the focus and its own list is closed: true
    /// when the completion took it.
    pub(super) fn completion_key(&mut self, key: &Key) -> bool {
        self.focus
            .and_then(|i| self.combo_mut(i))
            .is_some_and(|c| c.completion_key(key))
    }

    /// The completed combo, its index and its list's place while the list shows, inside the
    /// dialog's client when the form has a band ([`Form::band`]).
    fn completion_layout(&self) -> Option<(usize, &Combo, pathcomplete::Layout)> {
        let i = self.completed()?;
        let Control::Combo(c) = &self.items[i].control else {
            return None;
        };
        let room = self.band_client(1).map(|(r, _)| r);
        let field = self.at(&self.items[i]);
        let lay = combo::completion_layout(c, field, room, &self.controls())?;
        Some((i, c, lay))
    }

    /// The completion's list at (`x`, `y`): a row, or `None` on its frame or scrollbar.
    pub(super) fn completion_hit(&self, x: i32, y: i32) -> Option<Hit> {
        let (item, c, lay) = self.completion_layout()?;
        let row = combo::completion_hit(c, &lay, x, y)?;
        Some(Hit {
            item,
            part: Part::Completion(row),
            x,
        })
    }

    /// A press on the completion's list: a row replaces the name being typed; the frame and the
    /// scrollbar close it.
    pub(super) fn take_completion(&mut self, row: Option<usize>) -> Event {
        match self.completed().and_then(|i| self.combo_mut(i)) {
            Some(c) => {
                c.take_completion(row);
                Event::Redraw
            }
            None => Event::None,
        }
    }

    /// The wheel turned `rows` rows (down is positive): true when the completion's list has a
    /// scrollbar and scrolled, so nothing under it does.
    pub(super) fn wheel_completion(&mut self, rows: i32) -> bool {
        let Some((i, _, lay)) = self.completion_layout() else {
            return false;
        };
        self.combo_mut(i)
            .is_some_and(|c| c.wheel_completion(lay.rows, rows))
    }

    /// The pointer over `over`: the completion's row under it lights, and off its rows a
    /// highlight the pointer put there goes out. True when the highlight moved.
    pub(super) fn hover_completion(&mut self, over: Option<Hit>) -> bool {
        let row = match over {
            Some(Hit {
                part: Part::Completion(row),
                ..
            }) => row,
            _ => None,
        };
        self.completed()
            .and_then(|i| self.combo_mut(i))
            .is_some_and(|c| c.hover_completion(row))
    }

    /// The completion's open list, over the items.
    pub(super) fn draw_completion(&self, c: &mut Canvas, text: &TextRenderer, p: &Paint, px: u32) {
        if let Some((_, combo, lay)) = self.completion_layout() {
            combo::draw_completion(combo, c, text, p, &lay, px);
        }
    }

    /// The completion's open list under combo item `i`'s node `combo`.
    pub(super) fn access_completion(&self, i: usize, tree: &mut Tree, combo: NodeId) {
        if let Some((j, c, lay)) = self.completion_layout()
            && j == i
        {
            combo::access_completion(c, &lay, tree, combo);
        }
    }
}
