//! Edit fields: the focused edit, paste, and text dragged onto a field.

use std::borrow::Cow;
use std::cell::Cell;
use zeroize::Zeroize;

use crate::classic::widgets::{self, LINE_H};
use crate::controls::combo;
use crate::controls::multiedit;
use crate::text::TextRenderer;
use crate::textedit::{TextEdit, mask::BULLET};

use super::{Control, Event, Form, Hit, Part};

/// A form's focused edit control ([`Form::focused_edit`]): a one-line
/// field or a memo's lines.
#[derive(Clone, Copy, Debug)]
pub enum FocusedEdit<'a> {
    Line(&'a TextEdit),
    Lines(&'a multiedit::MultiEdit),
}

impl FocusedEdit<'_> {
    /// The selection as Copy and Cut hand it to the clipboard: `None`
    /// from a secret field, which never hands its text out.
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

/// Where a drop on a form landed ([`Form::land_drop`]): the field and the byte its drop caret
/// stood at.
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

    /// The focused field's or memo's pick, once it settles ([`TextEdit::settle_pick`]).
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
        self.paste_to = (self.focus)
            .filter(|_| self.focused_edit().is_some())
            .map(|i| (i, self.items[i].id));
    }

    /// A host's clipboard text for the edit its paste was asked in ([`Form::ask_paste`]),
    /// taken as [`TextEdit::paste`] takes it; nothing while the form no longer holds that field.
    /// The text is zeroized once used, since the field may be a password.
    pub fn paste(&mut self, mut text: String) -> Event {
        let field = (self.paste_to)
            .filter(|&(i, id)| self.items.get(i).is_some_and(|it| it.id == id))
            .map(|(i, _)| i);
        if let Some(i) = field.filter(|&i| matches!(self.items[i].control, Control::Combo(_))) {
            let ev = self.combo_paste(i, &text);
            text.zeroize();
            return ev;
        }
        let ev = match field.map(|i| (self.items[i].id, &mut self.items[i].control)) {
            Some((id, Control::Memo(m))) => {
                if m.edit.paste(&text) {
                    Event::Changed(id)
                } else {
                    Event::Redraw
                }
            }
            Some((id, Control::Edit { edit, .. })) => {
                if edit.paste(&text, &[]) {
                    Event::Changed(id)
                } else {
                    Event::Redraw
                }
            }
            Some((id, Control::UpDown(u))) if u.enabled => {
                if u.paste(&text) {
                    Event::Changed(id)
                } else {
                    Event::Redraw
                }
            }
            _ => Event::None,
        };
        text.zeroize();
        ev
    }

    /// A drag at (`x`, `y`): `true` with a drop caret there over an enabled, unmasked, writable
    /// field or editable combo; anywhere else the drop caret goes.
    pub fn drag_over(&mut self, x: i32, y: i32, text: &TextRenderer, px: u32) -> bool {
        self.drag_leave();
        let Some(Hit { item, part, .. }) = self.hit(x, y, text, px) else {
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

    /// The drag left or ended: `true` when a drop caret was showing.
    pub fn drag_leave(&mut self) -> bool {
        let Some(d) = self.field_drop.take() else {
            return false;
        };
        if let Some(Control::Combo(c)) = self.items.get_mut(d.item).map(|it| &mut it.control) {
            c.drag_leave();
        }
        true
    }

    /// The scroll offset one step on for the field under a resting drag
    /// ([`crate::textedit::drag_scroll`], a [`LINE_H`] band at each side), None when it stays.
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
        match self
            .field_drop
            .and_then(|d| self.items.get(d.item))
            .map(|it| &it.control)
        {
            Some(Control::Edit { first, .. }) => first.set(to),
            Some(Control::Combo(c)) => c.first.set(to),
            _ => return false,
        }
        true
    }

    /// A drag dropped `line` on the field under it: it goes in at the drop caret as
    /// [`TextEdit::drop_text`] puts it, and the field takes the focus. `Changed` with the field's
    /// id, or `None` when no field was taking the drag or nothing went in.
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

    /// A drag was dropped and ends: the field under its drop caret and the byte the caret stands
    /// at, for the drop's data to go in at when it arrives ([`Form::drop_landed`]). None when no
    /// field was taking the drag. The drop caret goes.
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

    /// Field `id` names one file: a file dropped on it takes the place of its text
    /// ([`Form::drop_file`]).
    pub fn names_a_file(&mut self, id: &'static str) {
        self.file_field = Some(id);
    }

    /// The drag rests on the field that [`Form::names_a_file`].
    pub fn drag_names_a_file(&self) -> bool {
        let on = self.field_drop.as_ref().map(|d| self.items[d.item].id);
        on.is_some() && on == self.file_field
    }

    /// The drop landed on the field that [`Form::names_a_file`].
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

    /// `line` into the field a drop landed on, at the byte it landed at or the text's end, as
    /// [`TextEdit::drop_text`] puts it; the field takes the focus. `Changed` with the field's id,
    /// or `None` when the field is gone, no longer takes text, or nothing went in.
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

/// A field's scroll offset, guarded: `first` is a draw-time cache, and
/// the value under it may have been replaced since the last frame set
/// it. An offset past the end, or inside a character, starts again at 0.
pub(crate) fn visible_from(edit: &TextEdit, first: &Cell<usize>) -> usize {
    let n = first.get();
    if n <= edit.text().len() && edit.text().is_char_boundary(n) {
        n
    } else {
        0
    }
}

/// What a field draws of `edit`: its bullets when masked ([`TextEdit::is_masked`]), else the
/// value.
pub(super) fn as_shown(edit: &TextEdit) -> Cow<'_, TextEdit> {
    if edit.is_masked() {
        Cow::Owned(edit.masked())
    } else {
        Cow::Borrowed(edit)
    }
}

pub(super) fn unmasked_index(edit: &TextEdit, at: usize) -> usize {
    edit.text()
        .char_indices()
        .nth(at / BULLET.len())
        .map_or(edit.text().len(), |(i, _)| i)
}
