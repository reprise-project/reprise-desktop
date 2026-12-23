//! Reading and setting items by id, and carrying them over when the host rebuilds the form.

use crate::classic::widgets::CheckState;
use crate::fontfallback::Lang;
use crate::raster::{Canvas, Rect};

use super::item::Item;
use super::{Control, Drag, Form};
use crate::controls::listbox;

impl Form {
    /// Take over `old`'s hot or held item and a thumb's drag when the host rebuilds this page under
    /// the pointer. Items are re-matched by id; the part is dropped when the id is gone or the item
    /// no longer offers that light, the drag when the id is gone or the control is of another kind.
    /// An edit sweep or a held tile is carried only by [`Form::carry`], which keeps the control.
    pub fn carry_pointer(&mut self, old: &Form) {
        self.point = old.point;
        self.pointer = old.pointer.carry(|(i, light)| {
            let id = old.items.get(i)?.id;
            let j = self.index_of(id)?;
            light
                .offered_by(&self.items[j].control)
                .then_some((j, light))
        });
        self.carry_drag(old, false);
    }

    /// Take over `old`'s drag, matched by id. A drag that reads the control's own state (an edit's
    /// anchor, an arranged tile) needs `kept_control`: this form holds a clone of `old`'s control.
    fn carry_drag(&mut self, old: &Form, kept_control: bool) {
        self.drag = old.drag.and_then(|drag| {
            if !kept_control && matches!(drag, Drag::Edit(_) | Drag::Arrange(_)) {
                return None;
            }
            let was = old.items.get(drag.item())?;
            let j = self.index_of(was.id)?;
            let now = &self.items[j];
            let same_kind =
                std::mem::discriminant(&was.control) == std::mem::discriminant(&now.control);
            // A scrollbar thumb's grab was laid out against the item's rect at the press.
            let laid_out = matches!(drag, Drag::Bar { .. } | Drag::Memo { .. });
            (same_kind && (!laid_out || was.rect == now.rect)).then(|| drag.with_item(j))
        });
    }

    /// Take over what `old`'s controls hold, its focus, its pointer, the field a paste was asked
    /// in and an armed form's wait when the host builds the same form again for a new text size
    /// or font. Items are matched by id; labels and notes keep their new text, which was measured
    /// for the new size.
    pub fn carry(&mut self, old: &Form) {
        for it in &mut self.items {
            if matches!(
                it.control,
                Control::Label { .. } | Control::Lines(_) | Control::GreyedLines(_)
            ) {
                continue;
            }
            if let Some(o) = old.item(it.id)
                && std::mem::discriminant(&o.control) == std::mem::discriminant(&it.control)
            {
                it.control = o.control.clone();
            }
        }
        let focus = old.focus.and_then(|i| self.index_of(old.items.get(i)?.id));
        self.set_focus(focus);
        self.parked = old.parked.filter(|_| focus.is_none());
        self.carry_pointer(old);
        self.carry_drag(old, true);
        self.carry_paste(old);
        if old.arm.is_some() {
            self.arm = old.arm.clone();
        }
    }

    /// Take the rows of `from`'s combos into this form's combos with the same ids
    /// ([`Combo::refill`](crate::controls::combo::Combo::refill)), when the host built the form
    /// again only for new lists: the focus, a caret, an open list and the rest stay as they are.
    pub fn refill_lists(&mut self, from: &Form) {
        for it in &mut self.items {
            if let Control::Combo(c) = &mut it.control
                && let Some(Control::Combo(new)) = from.item(it.id).map(|i| &i.control)
            {
                c.refill(new);
            }
        }
    }

    /// Take over the field `old`'s paste was asked in ([`Form::ask_paste`]), matched by id; none
    /// when this form has no item with that id.
    pub(crate) fn carry_paste(&mut self, old: &Form) {
        self.paste_to = old
            .paste_to
            .and_then(|(_, id)| Some((self.index_of(id)?, id)));
    }

    /// Moves item `id` to index `to`, its place in Tab and reading order. The focus, the pointer's
    /// part, a paste's field, the label tip and the last draw's per-item caches stay on their
    /// items; a drag and a pending double click end.
    pub fn move_item(&mut self, id: &str, to: usize) {
        let Some(from) = self.index_of(id) else {
            return;
        };
        let to = to.min(self.items.len() - 1);
        if from == to {
            return;
        }
        let item = self.items.remove(from);
        self.items.insert(to, item);
        let moved = |i: usize| match i {
            _ if i == from => to,
            _ if from < i && i <= to => i - 1,
            _ if to <= i && i < from => i + 1,
            _ => i,
        };
        self.focus = self.focus.map(moved);
        self.pointer = self.pointer.carry(|(i, light)| Some((moved(i), light)));
        self.paste_to = self.paste_to.map(|(i, id)| (moved(i), id));
        self.tip.move_item(moved);
        self.rendered.move_item(from, to, moved);
        self.drag = None;
        self.field_drop = None;
        self.clicks = Default::default();
    }

    /// Take over `old`'s pointer and an armed form's wait when the host builds the prompt's next
    /// stage: the controls and the focus stay as this form has them.
    pub fn carry_gate(&mut self, old: &Form) {
        self.carry_pointer(old);
        if old.arm.is_some() {
            self.arm = old.arm.clone();
        }
    }

    /// Move each control to the rect of `template`'s item with the same id, moved by `offset`, and
    /// give it that item's [`least_height`](Item::least_height); a control without one stays.
    /// Lets a resized window rebuild the page and keep what the controls hold.
    pub fn take_layout(&mut self, template: &Form, offset: (i32, i32)) {
        for it in &mut self.items {
            if let Some(t) = template.items.iter().find(|t| t.id == it.id) {
                it.rect = Rect::new(
                    t.rect.x + offset.0,
                    t.rect.y + offset.1,
                    t.rect.width,
                    t.rect.height,
                );
                it.least_h = t.least_h;
            }
        }
    }

    pub fn item(&self, id: &str) -> Option<&Item> {
        self.items.iter().find(|i| i.id == id)
    }

    pub fn item_mut(&mut self, id: &str) -> Option<&mut Item> {
        self.items.iter_mut().find(|i| i.id == id)
    }

    pub fn combo_selected(&self, id: &str) -> Option<usize> {
        match self.item(id).map(|i| &i.control) {
            Some(Control::Combo(c)) => Some(c.selected),
            _ => None,
        }
    }

    pub fn track_pos(&self, id: &str) -> Option<usize> {
        match self.item(id).map(|i| &i.control) {
            Some(Control::TrackBar(t)) => Some(t.pos),
            _ => None,
        }
    }

    pub fn checked(&self, id: &str) -> Option<bool> {
        match self.item(id).map(|i| &i.control) {
            Some(Control::Check { checked, .. }) | Some(Control::Radio { checked, .. }) => {
                Some(*checked)
            }
            _ => None,
        }
    }

    /// The text in edit `id`, or "" when `id` is missing or not an edit.
    pub fn edit_text(&self, id: &str) -> &str {
        match self.item(id).map(|i| &i.control) {
            Some(Control::Edit { edit, .. }) => edit.text(),
            _ => "",
        }
    }

    /// Draw secret edit `id`'s value while `on` ([`crate::textedit::TextEdit::set_shown`]). The
    /// scroll offset counts in what was drawn, so it starts again at the left.
    pub fn set_shown(&mut self, id: &str, on: bool) {
        if let Some(Control::Edit { edit, first, .. }) = self.item_mut(id).map(|i| &mut i.control) {
            edit.set_shown(on);
            first.set(0);
        }
    }

    /// Put `s` in label `id`, or make it note `id`'s one line, group `id`'s title or button
    /// `id`'s label.
    pub fn set_text(&mut self, id: &str, s: &str) {
        match self.item_mut(id).map(|i| &mut i.control) {
            Some(Control::Label { text, .. }) => *text = s.to_string(),
            Some(Control::Group { title, .. }) => *title = s.to_string(),
            Some(Control::Button { label, .. } | Control::Check { label, .. }) => {
                *label = s.to_string()
            }
            Some(Control::Lines(lines) | Control::GreyedLines(lines)) => *lines = vec![s.into()],
            _ => {}
        }
    }

    pub fn set_lines(&mut self, id: &str, s: &[String]) {
        if let Some(Control::Lines(lines) | Control::GreyedLines(lines)) =
            self.item_mut(id).map(|i| &mut i.control)
        {
            *lines = s.to_vec();
        }
    }

    /// Sets note `id` to `text` as one line the form wraps, with `short` as its shorter wording
    /// ([`Item::short`]).
    pub fn set_note(&mut self, id: &str, text: String, short: Option<String>) {
        self.set_lines(id, &[text]);
        if let Some(it) = self.item_mut(id) {
            it.short = short;
        }
    }

    /// [`Form::set_lines`] with lines cut from a text in `lang` ([`Item::lang`]).
    pub fn set_lines_in(&mut self, id: &str, s: &[String], lang: Option<Lang>) {
        self.set_lines(id, s);
        if let Some(it) = self.item_mut(id) {
            it.lang = lang;
        }
    }

    pub fn set_picture(&mut self, id: &str, c: Canvas) {
        if let Some(Control::Picture { canvas, sharp, .. }) =
            self.item_mut(id).map(|i| &mut i.control)
        {
            *canvas = Some(c);
            *sharp = None;
        }
    }

    /// [`Form::set_picture`] with its drawing at twice the size ([`Control::Picture`]).
    pub fn set_sharp_picture(&mut self, id: &str, c: Canvas, twice: Canvas) {
        if let Some(Control::Picture { canvas, sharp, .. }) =
            self.item_mut(id).map(|i| &mut i.control)
        {
            *canvas = Some(c);
            *sharp = Some(twice);
        }
    }

    /// Check or clear check box or radio `id`; a three-state box leaves
    /// its indeterminate state. A focus on the radio group's tab stop moves to
    /// the group's new tab stop, so Space never picks a radio the host did not
    /// check; a focus the host put on another radio of the group stays.
    pub fn set_check(&mut self, id: &str, on: bool) {
        let at_stop = self.group_with_focused_stop(id);
        match self.item_mut(id).map(|i| &mut i.control) {
            Some(Control::Check { checked, mixed, .. }) => {
                *checked = on;
                if let Some(m) = mixed {
                    *m = false;
                }
            }
            // A radio's own dot only: the host sets its group's others.
            Some(Control::Radio { checked, .. }) => *checked = on,
            _ => {}
        }
        if let Some(group) = at_stop {
            let stop = (0..self.items.len()).find(|&i| {
                matches!(self.items[i].control, Control::Radio { group: g, .. } if g == group)
                    && self.tab_stop(i)
            });
            if stop.is_some() {
                self.set_focus(stop);
            }
        }
    }

    /// Radio `id`'s group, when the focus is on that group's tab stop.
    fn group_with_focused_stop(&self, id: &str) -> Option<&'static str> {
        let Control::Radio { group, .. } = self.item(id)?.control else {
            return None;
        };
        let at = self.focus?;
        let in_group =
            matches!(self.items[at].control, Control::Radio { group: g, .. } if g == group);
        (in_group && self.tab_stop(at)).then_some(group)
    }

    pub fn check_state(&self, id: &str) -> Option<CheckState> {
        match self.item(id).map(|i| &i.control) {
            Some(Control::Check {
                mixed: Some(true), ..
            }) => Some(CheckState::Mixed),
            Some(Control::Check { checked: true, .. }) => Some(CheckState::On),
            Some(Control::Check { .. }) => Some(CheckState::Off),
            _ => None,
        }
    }

    /// Put check box `id` in `state`. A two-state box reads `Mixed` as
    /// off.
    pub fn set_check_state(&mut self, id: &str, state: CheckState) {
        if let Some(Control::Check { checked, mixed, .. }) =
            self.item_mut(id).map(|i| &mut i.control)
        {
            *checked = state == CheckState::On;
            if let Some(m) = mixed {
                *m = state == CheckState::Mixed;
            }
        }
    }

    pub fn set_combo(&mut self, id: &str, selected: usize) {
        if let Some(Control::Combo(c)) = self.item_mut(id).map(|i| &mut i.control) {
            c.selected = selected.min(c.items.len().saturating_sub(1));
        }
    }

    /// [`Combo::set_rows`](crate::controls::combo::Combo::set_rows) on combo `id`.
    pub fn set_combo_rows(&mut self, id: &str, rows: &[String], selected: usize, drop: usize) {
        if let Some(Control::Combo(c)) = self.item_mut(id).map(|i| &mut i.control) {
            c.set_rows(rows, selected, drop);
        }
    }

    /// Select all of edit `id`'s text, so typing replaces it and End or an arrow keeps it.
    pub fn select_edit_text(&mut self, id: &str) {
        if let Some(Control::Edit { edit, .. }) = self.item_mut(id).map(|i| &mut i.control) {
            edit.select_all();
        }
    }

    /// Pick row `row` of list `id`, `None` for none, scrolled to the top row where the list
    /// runs that far.
    pub fn select_list(&mut self, id: &str, row: Option<usize>) {
        let Some(i) = self.index_of(id) else {
            return;
        };
        let rect = self.at(&self.items[i]);
        let cm = self.rendered.controls.get();
        if let Control::ListBox { list, .. } = &mut self.items[i].control {
            match row.filter(|&r| r < list.items.len()) {
                Some(r) => {
                    let visible = listbox::layout(list, rect, &cm).visible;
                    list.selected = Some(r);
                    list.top = r.min(list.items.len().saturating_sub(visible));
                }
                None => list.selected = None,
            }
        }
    }

    /// Pick row `row` of list `id` and scroll it into view, as an arrow key would.
    pub fn select_list_row(&mut self, id: &str, row: usize) {
        let Some(i) = self.index_of(id) else {
            return;
        };
        let rect = self.at(&self.items[i]);
        let cm = self.rendered.controls.get();
        if let Control::ListBox { list, .. } = &mut self.items[i].control {
            let visible = listbox::layout(list, rect, &cm).visible;
            list.select(row, visible);
        }
    }

    /// Show `s` in edit `id` from its start with nothing selected, as a read-only field does.
    pub fn show_edit_text(&mut self, id: &str, s: &str) {
        if let Some(Control::Edit { edit, first, .. }) = self.item_mut(id).map(|i| &mut i.control)
            && edit.text() != s
        {
            edit.set_selected(s);
            edit.set_selection(0, 0);
            first.set(0);
        }
    }

    /// Move trackbar `id` to `pos`, clamped to its last tick. Its thumb
    /// turns hot or cold when it moved to or from under the pointer, or
    /// was greyed or enabled under it.
    pub fn set_track(&mut self, id: &str, pos: usize) {
        let Some(i) = self.index_of(id) else {
            return;
        };
        if let Control::TrackBar(t) = &mut self.items[i].control {
            t.set(pos);
            self.rehit_thumb(i);
        }
    }

    /// Enable or grey control `id`; a control with no greyed state (a
    /// group, a picture, a paragraph) is left alone. Greying the focused
    /// control parks the focus on none, and the control takes it back when it
    /// lights again while no other took it meanwhile.
    pub fn set_enabled(&mut self, id: &str, on: bool) {
        match self.item_mut(id).map(|i| &mut i.control) {
            Some(Control::Label { enabled, .. })
            | Some(Control::Check { enabled, .. })
            | Some(Control::Radio { enabled, .. })
            | Some(Control::Button { enabled, .. })
            | Some(Control::Link { enabled, .. })
            | Some(Control::Edit { enabled, .. })
            | Some(Control::Group { enabled, .. }) => *enabled = on,
            Some(Control::Combo(c)) => c.enabled = on,
            Some(Control::UpDown(u)) => u.enabled = on,
            Some(Control::Color(b)) => b.enabled = on,
            Some(Control::TrackBar(t)) => t.enabled = on,
            Some(Control::Calendar(cal)) => cal.enabled = on,
            Some(Control::Time(tf)) => tf.enabled = on,
            Some(Control::HotKey(h)) => h.enabled = on,
            Some(Control::Memo(m)) => m.enabled = on,
            Some(Control::ListBox { list, .. }) => list.enabled = on,
            _ => {}
        }
        let Some(i) = self.index_of(id) else {
            return;
        };
        if !on && self.focus == Some(i) && !self.items[i].focusable() {
            self.set_focus(None);
            self.parked = Some(self.items[i].id);
        } else if on && self.focus.is_none() && self.parked == Some(self.items[i].id) {
            self.set_focus(Some(i));
        }
    }

    /// Give push button or link `id` the administrator shield before its label, or take it away.
    pub fn set_shield(&mut self, id: &str, on: bool) {
        if let Some(it) = self.item_mut(id) {
            it.shield = on;
        }
    }

    pub fn index_of(&self, id: &str) -> Option<usize> {
        self.items.iter().position(|i| i.id == id)
    }
}

/// A click, Space or access key on a check box: a two-state box flips, a
/// three-state one takes the next of indeterminate, off, on.
pub(super) fn toggle_check(checked: &mut bool, mixed: &mut Option<bool>) {
    let state = match (*mixed, *checked) {
        (Some(true), _) => CheckState::Mixed,
        (_, true) => CheckState::On,
        (_, false) => CheckState::Off,
    };
    let next = state.cycled(mixed.is_some());
    *checked = next == CheckState::On;
    if let Some(m) = mixed {
        *m = next == CheckState::Mixed;
    }
}
