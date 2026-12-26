//! Edit fields: the focused edit, paste, and text dragged onto a field.

use std::borrow::Cow;
use std::cell::Cell;

use crate::classic::widgets::{self, LINE_H};
use crate::controls::combo;
use crate::controls::multiedit;
use crate::raster::Rect;
use crate::text::TextRenderer;
use crate::textedit::{FieldPress, TextEdit, mask::BULLET};

use super::{Control, Event, Form, Hit, Part};

/// See [`Form::focused_edit`].
#[derive(Clone, Copy, Debug)]
pub enum FocusedEdit<'a> {
    Line(&'a TextEdit),
    Lines(&'a multiedit::MultiEdit),
}

impl FocusedEdit<'_> {
    /// For Copy and Cut. `None` from a secret field, which never hands its text out.
    pub fn copy_text(&self) -> Option<String> {
        match self {
            FocusedEdit::Line(e) if e.is_secret() => None,
            FocusedEdit::Line(e) => Some(e.selected_text().to_string()),
            FocusedEdit::Lines(e) => Some(e.copy_text()),
        }
    }
}

/// The edit field a drag rests on and where, in form px.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct FieldDrop {
    pub(super) item: usize,
    pub(super) x: i32,
    pub(super) y: i32,
}

/// The field a drop landed on ([`Form::land_drop`]), and the byte its drop caret stood at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FieldLanding {
    item: usize,
    id: &'static str,
    at: usize,
}

impl Form {
    /// The focused edit control, a field or a memo.
    pub fn focused_edit(&self) -> Option<FocusedEdit<'_>> {
        match &self.items.get(self.focus?)?.control {
            Control::Edit { edit, .. } => Some(FocusedEdit::Line(edit)),
            Control::Memo(m) => Some(FocusedEdit::Lines(&m.edit)),
            Control::UpDown(u) => u.edit().map(FocusedEdit::Line),
            Control::Combo(c) => c.edit.as_ref().map(FocusedEdit::Line),
            _ => None,
        }
    }

    /// See [`TextEdit::settle_pick`].
    pub fn settle_pick(&mut self) -> Option<String> {
        match &mut self.items.get_mut(self.focus?)?.control {
            Control::Edit { edit, .. } => edit.settle_pick(),
            Control::Memo(m) => m.edit.settle_pick(),
            Control::UpDown(u) => u.settle_pick(),
            Control::Combo(c) => c.edit.as_mut()?.settle_pick(),
            _ => None,
        }
    }

    /// Notes the focused edit as where the clipboard text asked for now goes ([`Form::paste`]),
    /// however late it lands. The paste key does this in [`Form::key`].
    pub fn ask_paste(&mut self) {
        self.paste_to =
            (self.focus).filter(|_| self.focused_edit().is_some()).map(|i| (i, self.items[i].id));
    }

    /// Puts clipboard text in the edit [`Form::ask_paste`] noted; nothing when the form no longer
    /// holds it.
    pub fn paste(&mut self, text: &str) -> Event {
        let field = (self.paste_to)
            .filter(|&(i, id)| self.items.get(i).is_some_and(|it| it.id == id))
            .map(|(i, _)| i);
        if let Some(i) = field.filter(|&i| matches!(self.items[i].control, Control::Combo(_))) {
            return self.combo_paste(i, text);
        }
        match field.map(|i| (self.items[i].id, &mut self.items[i].control)) {
            Some((id, Control::Memo(m))) => Event::changed(id, m.edit.paste(text)),
            Some((id, Control::Edit { edit, .. })) => Event::changed(id, edit.paste(text, &[])),
            Some((id, Control::UpDown(u))) if u.enabled => Event::changed(id, u.paste(text)),
            _ => Event::None,
        }
    }

    /// `true`, with a drop caret, over an enabled, unmasked, writable field or editable combo.
    pub fn drag_over(&mut self, x: i32, y: i32, text: &TextRenderer, px: u32) -> bool {
        self.drag_leave();
        let Some(Hit { item, part }) = self.hit(x, y, text, px) else {
            return false;
        };
        let cm = self.controls();
        let placed = self.at(&self.items[item]);
        let it = &mut self.items[item];
        let takes = match (part, &mut it.control) {
            (Part::Edit(_), Control::Edit { edit, .. }) => {
                !edit.is_secret() && !edit.is_read_only()
            }
            (Part::Combo(combo::Hit::Field) | Part::Edit(_), Control::Combo(c)) => {
                c.drag_over(&combo::layout(c, placed, &cm), x, y)
            }
            _ => false,
        };
        if takes {
            self.field_drop = Some(FieldDrop { item, x, y });
        }
        takes
    }

    /// `true` when a drop caret was showing.
    pub fn drag_leave(&mut self) -> bool {
        let Some(d) = self.field_drop.take() else {
            return false;
        };
        if let Some(Control::Combo(c)) = self.items.get_mut(d.item).map(|it| &mut it.control) {
            c.drag_leave();
        }
        true
    }

    /// The scroll offset one step on for the field under a resting drag, None when it stays.
    pub fn drag_scroll(&self, text: &TextRenderer, px: u32) -> Option<usize> {
        let d = self.field_drop?;
        let it = self.items.get(d.item)?;
        let text = text.dialog(self.font);
        let cm = self.controls();
        match &it.control {
            Control::Edit { edit, first, .. } => {
                let inner = self.at(it).inset(widgets::FIELD_PAD);
                crate::textedit::drag_scroll(
                    text,
                    edit.text(),
                    visible_from(edit, first),
                    inner.width,
                    self.units().len(LINE_H),
                    d.x - inner.x,
                    px,
                )
            }
            Control::Combo(c) => c.drag_scroll(&combo::layout(c, self.at(it), &cm), text, px),
            _ => None,
        }
    }

    /// Take [`Form::drag_scroll`]'s step, for a host's tick; `true` when the field moved.
    pub fn drag_tick(&mut self, text: &TextRenderer, px: u32) -> bool {
        let Some(to) = self.drag_scroll(text, px) else {
            return false;
        };
        match self.field_drop.and_then(|d| self.items.get(d.item)).map(|it| &it.control) {
            Some(Control::Edit { first, .. }) => first.set(to),
            Some(Control::Combo(c)) => c.first.set(to),
            _ => return false,
        }
        true
    }

    /// `line` goes in at the drop caret, and the field takes the focus. `None` when no field was
    /// taking the drag or nothing went in.
    pub fn drop_text(
        &mut self,
        line: &crate::textedit::DropLine,
        text: &TextRenderer,
        px: u32,
    ) -> Event {
        match self.land_drop(text, px) {
            Some(landed) => self.drop_landed(landed, line),
            None => Event::None,
        }
    }

    /// Ends the drag: where its data goes when it arrives ([`Form::drop_landed`]), None when no
    /// field was taking it.
    pub fn land_drop(&mut self, text: &TextRenderer, px: u32) -> Option<FieldLanding> {
        let d = self.field_drop?;
        let hit = self.hit(d.x, d.y, text, px).filter(|h| h.item == d.item);
        let cm = self.controls();
        let dialog = text.dialog(self.font);
        let placed = self.at(&self.items[d.item]);
        let it = &self.items[d.item];
        let at = match (hit.map(|h| h.part), &it.control) {
            (Some(Part::Edit(at)), Control::Edit { .. }) => Some(at),
            (_, Control::Combo(c)) => c.drop_x.map(|x| {
                let lay = combo::layout(c, placed, &cm);
                c.edit_index(dialog, px, x - lay.text.x)
            }),
            _ => None,
        };
        let (item, id) = (d.item, it.id);
        self.drag_leave();
        Some(FieldLanding { item, id, at: at? })
    }

    /// A file dropped on field `id` replaces its text ([`Form::drop_file`]).
    pub fn names_a_file(&mut self, id: &'static str) {
        self.file_field = Some(id);
    }

    /// The drag rests on the field that [`Form::names_a_file`].
    pub fn drag_names_a_file(&self) -> bool {
        let on = self.field_drop.as_ref().map(|d| self.items[d.item].id);
        on.is_some() && on == self.file_field
    }

    pub fn lands_on_file_field(&self, landed: FieldLanding) -> bool {
        self.file_field == Some(landed.id)
    }

    /// The path of a file dropped on the field that [`Form::names_a_file`], as one word in place
    /// of its text; None on any other field. A path with a control character changes nothing, as
    /// the field would keep only a part of it.
    pub fn drop_file(&mut self, landed: FieldLanding, path: &std::path::Path) -> Option<Event> {
        if !self.lands_on_file_field(landed) {
            return None;
        }
        if path.to_string_lossy().contains(char::is_control) {
            return Some(Event::None);
        }
        let line = crate::textedit::DropLine::Paths(crate::textedit::paths_line(&[path]));
        if let Some(it) = (self.items.get_mut(landed.item)).filter(|it| it.id == landed.id)
            && let Control::Edit { edit, .. } = &mut it.control
        {
            edit.set_selected("");
        }
        Some(self.drop_landed(landed, &line))
    }

    /// `line` goes in at the byte the drop landed at, or the text's end, and the field takes the
    /// focus. `None` when the field is gone, no longer takes text, or nothing went in.
    pub fn drop_landed(&mut self, landed: FieldLanding, line: &crate::textedit::DropLine) -> Event {
        let FieldLanding { item, id, at } = landed;
        let Some(it) = self.items.get_mut(item).filter(|it| it.id == id) else {
            return Event::None;
        };
        let took = match &mut it.control {
            Control::Edit { edit, enabled, .. } => {
                *enabled && !edit.is_secret() && !edit.is_read_only() && edit.drop_text(at, line)
            }
            Control::Combo(c) => {
                let open = c.enabled && c.open.is_none();
                let edit = c.edit.as_mut().filter(|e| open && !e.is_secret());
                edit.is_some_and(|e| e.drop_text(at, line))
            }
            _ => false,
        };
        if !took {
            return Event::None;
        }
        self.set_focus(Some(item));
        Event::Changed(id)
    }
}

/// `first`, or 0 when the value was replaced since the last draw and `first` is past its end or
/// inside a character.
pub(crate) fn visible_from(edit: &TextEdit, first: &Cell<usize>) -> usize {
    let n = first.get();
    if n <= edit.text().len() && edit.text().is_char_boundary(n) { n } else { 0 }
}

/// The byte at `x` over the text box `inner`, as the field was last drawn from `first`; while
/// `press` is held, the one its sweep runs to.
pub(crate) fn index_under(
    edit: &TextEdit,
    first: &Cell<usize>,
    press: &FieldPress,
    text: &TextRenderer,
    inner: Rect,
    px: u32,
    x: i32,
) -> usize {
    let from = visible_from(edit, first);
    let at = crate::textedit::field_index_at(text, edit.text(), from, x - inner.x, px);
    if press.holding() { crate::textedit::sweep_to(edit, inner, x, at) } else { at }
}

/// The byte a draw starts at so that the caret shows `width` px wide, kept in `first` for the next
/// hit.
pub(crate) fn scroll_to_caret(
    edit: &TextEdit,
    first: &Cell<usize>,
    text: &TextRenderer,
    width: i32,
    px: u32,
) -> usize {
    let from = visible_from(edit, first);
    first.set(crate::textedit::edit_first_visible(text, edit, width, px, from));
    first.get()
}

/// `edit`, or its bullets when masked.
pub(super) fn as_shown(edit: &TextEdit) -> Cow<'_, TextEdit> {
    if edit.is_masked() { Cow::Owned(edit.masked()) } else { Cow::Borrowed(edit) }
}

pub(super) fn unmasked_index(edit: &TextEdit, at: usize) -> usize {
    edit.text().char_indices().nth(at / BULLET.len()).map_or(edit.text().len(), |(i, _)| i)
}
