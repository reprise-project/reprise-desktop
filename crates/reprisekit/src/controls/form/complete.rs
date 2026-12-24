//! An editable combo's typed text and its path completion ([`Form::set_completion`]), whose list
//! lies over the form.

use crate::access::{Tree, accesskit::NodeId};
use crate::controls::combo::{self, Combo};
use crate::controls::pathcomplete::{self, PathComplete};
use crate::look::Paint;
use crate::raster::Canvas;
use crate::text::TextRenderer;
use crate::textedit::{EditKey, TextEdit};

use super::{Control, Event, Form, Hit, Key, Part};

impl Form {
    /// Completes the path typed into editable combo `id`.
    pub fn set_completion(&mut self, id: &'static str, pc: PathComplete) {
        if let Some(i) = self.index_of(id)
            && let Some(c) = self.combo_mut(i)
        {
            c.complete = Some(Box::new(pc));
        }
    }

    /// For the host's folder listings.
    pub fn completion_mut(&mut self) -> Option<(&mut PathComplete, &mut TextEdit)> {
        let i = self.completed()?;
        self.combo_mut(i)?.completion_mut()
    }

    /// Closed until the next edit, so a listing that lands later opens nothing. True when a list
    /// showed.
    pub fn close_completion(&mut self) -> bool {
        self.completed()
            .and_then(|i| self.combo_mut(i))
            .is_some_and(Combo::close_completion)
    }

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

    /// `None` when item `i` is no editable combo.
    pub(super) fn combo_typed(&mut self, i: usize, s: &str) -> Option<Event> {
        matches!(&self.items[i].control, Control::Combo(c) if c.edit.is_some())
            .then(|| self.combo_edit(i, EditKey::Insert(s.into())))
    }

    pub(super) fn combo_edit(&mut self, i: usize, k: EditKey) -> Event {
        let id = self.items[i].id;
        match self.combo_mut(i).and_then(|c| c.edit_key(k)) {
            Some(true) => Event::Changed(id),
            Some(false) => Event::Redraw,
            None => Event::None,
        }
    }

    pub(super) fn combo_paste(&mut self, i: usize, text: &str) -> Event {
        let id = self.items[i].id;
        if self.combo_mut(i).is_some_and(|c| c.paste(text)) {
            Event::Changed(id)
        } else {
            Event::None
        }
    }

    /// True when the completion took `key`, which it may while its combo's own list is closed.
    pub(super) fn completion_key(&mut self, key: &Key) -> bool {
        self.focus
            .and_then(|i| self.combo_mut(i))
            .is_some_and(|c| c.completion_key(key))
    }

    /// The completed combo and its list while it shows, kept inside the client of a form with a
    /// band.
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

    pub(super) fn completion_hit(&self, x: i32, y: i32) -> Option<Hit> {
        let (item, c, lay) = self.completion_layout()?;
        let row = combo::completion_hit(c, &lay, x, y)?;
        Some(Hit {
            item,
            part: Part::Completion(row),
            x,
        })
    }

    /// A row replaces the name being typed; the frame and the scrollbar close the list.
    pub(super) fn take_completion(&mut self, row: Option<usize>) -> Event {
        match self.completed().and_then(|i| self.combo_mut(i)) {
            Some(c) => {
                c.take_completion(row);
                Event::Redraw
            }
            None => Event::None,
        }
    }

    /// True when the list scrolled, so nothing under it does.
    pub(super) fn wheel_completion(&mut self, rows: i32) -> bool {
        let Some((i, _, lay)) = self.completion_layout() else {
            return false;
        };
        self.combo_mut(i)
            .is_some_and(|c| c.wheel_completion(lay.rows, rows))
    }

    /// Off the rows, a highlight the pointer put there goes out. True when the highlight moved.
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

    pub(super) fn draw_completion(&self, c: &mut Canvas, text: &TextRenderer, p: &Paint, px: u32) {
        if let Some((_, combo, lay)) = self.completion_layout() {
            combo::draw_completion(combo, c, text, p, &lay, px);
        }
    }

    pub(super) fn access_completion(&self, i: usize, tree: &mut Tree, combo: NodeId) {
        if let Some((j, c, lay)) = self.completion_layout()
            && j == i
        {
            combo::access_completion(c, &lay, tree, combo);
        }
    }
}
