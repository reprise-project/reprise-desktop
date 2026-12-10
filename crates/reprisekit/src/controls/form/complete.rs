//! An editable combo's line: typed text, and the path completion a host hangs on it
//! ([`Form::set_completion`]), whose list lies over the form and draws, hits and reads out with it.

use crate::access::{Tree, accesskit::NodeId};
use crate::controls::pathcomplete::{self, PathComplete};
use crate::look::Paint;
use crate::raster::Canvas;
use crate::text::TextRenderer;
use crate::textedit::{EditKey, TextEdit};

use super::{Control, Event, Form, Hit, Key, Part};

impl Form {
    /// Completes the path typed into editable combo `id` with `pc`.
    pub fn set_completion(&mut self, id: &'static str, pc: PathComplete) {
        self.completion = Some((id, Box::new(pc)));
    }

    /// The completion and the edit it completes, for the host's folder listings.
    pub fn completion_mut(&mut self) -> Option<(&mut PathComplete, &mut TextEdit)> {
        let (id, pc) = self.completion.as_mut()?;
        let it = self.items.iter_mut().find(|it| it.id == *id)?;
        match &mut it.control {
            Control::Combo(c) => Some((pc, c.edit.as_mut()?)),
            _ => None,
        }
    }

    /// Closes the completion's list until the next edit, so a listing that lands later opens
    /// nothing. True when a list showed.
    pub fn close_completion(&mut self) -> bool {
        let Some((_, pc)) = self.completion.as_mut() else {
            return false;
        };
        let showed = pc.is_open();
        pc.close();
        showed
    }

    /// The completed combo's index.
    fn completing(&self) -> Option<usize> {
        let (id, _) = self.completion.as_ref()?;
        self.index_of(id)
    }

    /// Typed text `s` into item `i` when it is an editable combo: its event, else `None`.
    pub(super) fn combo_typed(&mut self, i: usize, s: &str) -> Option<Event> {
        matches!(&self.items[i].control, Control::Combo(c) if c.edit.is_some())
            .then(|| self.combo_edit(i, EditKey::Insert(s.into())))
    }

    /// Editing key `k` into editable combo `i`, through its completion.
    pub(super) fn combo_edit(&mut self, i: usize, k: EditKey) -> Event {
        let id = self.items[i].id;
        let completes = self.completion.as_ref().is_some_and(|(c, _)| *c == id);
        let Control::Combo(c) = &mut self.items[i].control else {
            return Event::None;
        };
        let Some(e) = c.edit.as_mut() else {
            return Event::None;
        };
        let before = e.text.clone();
        match self.completion.as_mut() {
            Some((_, pc)) if completes => {
                pc.edit(e, k);
            }
            _ => {
                e.key(k);
            }
        }
        if e.text != before {
            Event::Changed(id)
        } else {
            Event::Redraw
        }
    }

    /// A paste into editable combo `i`, completed as typing is.
    pub(super) fn combo_paste(&mut self, i: usize, text: &str) -> Event {
        let id = self.items[i].id;
        let completes = self.completion.as_ref().is_some_and(|(c, _)| *c == id);
        let Control::Combo(c) = &mut self.items[i].control else {
            return Event::None;
        };
        let Some(e) = c.edit.as_mut() else {
            return Event::None;
        };
        match self.completion.as_mut() {
            Some((_, pc)) if completes => pc.paste(e, text),
            _ => {
                e.paste(text, &[]);
            }
        }
        Event::Changed(id)
    }

    /// `key` for the completion while its combo has the focus and its own list is closed: true
    /// when the completion took it.
    pub(super) fn completion_key(&mut self, key: &Key) -> bool {
        let Some(nav) = pathcomplete::nav_key(key) else {
            return false;
        };
        let Some(i) = self.completing().filter(|&i| self.focus == Some(i)) else {
            return false;
        };
        let (Some((_, pc)), Control::Combo(c)) =
            (self.completion.as_mut(), &mut self.items[i].control)
        else {
            return false;
        };
        match c.edit.as_mut() {
            Some(e) if c.open.is_none() => pc.nav(e, nav),
            _ => false,
        }
    }

    /// The completion's list and its place while it shows, inside the dialog's client when the
    /// form has a band ([`Form::band`]).
    fn completion_layout(&self) -> Option<(&PathComplete, pathcomplete::Layout)> {
        let i = self.completing()?;
        let (_, pc) = self.completion.as_ref()?;
        if !pc.is_open() {
            return None;
        }
        let room = self.band_client(1).map(|(r, _)| r);
        let field = self.at(&self.items[i]);
        Some((pc, pathcomplete::layout(pc, field, room, &self.controls())))
    }

    /// The completion's list at (`x`, `y`): a row, or `None` on its frame or scrollbar.
    pub(super) fn completion_hit(&self, x: i32, y: i32) -> Option<Hit> {
        let (pc, lay) = self.completion_layout()?;
        lay.list.contains(x, y).then(|| Hit {
            item: self.completing().unwrap_or(0),
            part: Part::Completion(pathcomplete::hit(pc, &lay, x, y)),
            x,
        })
    }

    /// A press on the completion's list: a row replaces the name being typed; the frame and the
    /// scrollbar close it.
    pub(super) fn take_completion(&mut self, row: Option<usize>) -> Event {
        let Some(i) = self.completing() else {
            return Event::None;
        };
        let (Some((_, pc)), Control::Combo(c)) =
            (self.completion.as_mut(), &mut self.items[i].control)
        else {
            return Event::None;
        };
        match (row, c.edit.as_mut()) {
            (Some(r), Some(e)) => pc.take(e, r),
            _ => pc.close(),
        }
        Event::Redraw
    }

    /// The wheel turned `rows` rows (down is positive): true when the completion's list has a
    /// scrollbar and scrolled, so nothing under it does.
    pub(super) fn wheel_completion(&mut self, rows: i32) -> bool {
        let Some(shown) = self.completion_layout().map(|(_, l)| l.rows) else {
            return false;
        };
        (self.completion.as_mut()).is_some_and(|(_, pc)| pc.wheel(shown, rows))
    }

    /// The completion's open list, over the items.
    pub(super) fn draw_completion(&self, c: &mut Canvas, text: &TextRenderer, p: &Paint, px: u32) {
        if let Some((pc, lay)) = self.completion_layout().filter(|(pc, _)| !pc.hosted) {
            pathcomplete::draw(pc, c, text, p, &lay, px);
        }
    }

    /// The completion's open list under combo item `i`'s node `combo`.
    pub(super) fn access_completion(&self, i: usize, tree: &mut Tree, combo: NodeId) {
        if self.completing() == Some(i)
            && let Some((pc, lay)) = self.completion_layout()
        {
            pathcomplete::access(pc, &lay, tree, combo);
        }
    }
}
