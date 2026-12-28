//! Reading and setting items by id, and carrying them over when the host rebuilds the form.

use crate::classic::widgets::CheckState;
use crate::raster::{Canvas, Rect};

use super::item::Item;
use super::{Control, Drag, Form};
use crate::controls::combo::Combo;
use crate::controls::listbox::{self, ListBox};
use crate::controls::updown::UpDown;
use crate::textedit::TextEdit;

impl Form {
    /// Takes over `old`'s hot or held item and a thumb's drag when the host rebuilds the page under
    /// the pointer. Items are matched by id; a part is dropped when its item is gone or of another
    /// kind. An edit sweep or a held tile needs [`Form::carry`], which keeps the control.
    pub fn carry_pointer(&mut self, old: &Form) {
        self.point = old.point;
        self.pointer = old.pointer.carry(|(i, light)| {
            let id = old.items.get(i)?.id;
            let j = self.index_of(id)?;
            light.offered_by(&self.items[j].control).then_some((j, light))
        });
        if self.drag.is_none() {
            self.carry_drag(old, false);
        }
    }

    /// [`Form::carry_pointer`] with the focus, where this form has a control of its id to take it.
    pub fn carry_place(&mut self, old: &Form) {
        if let Some(id) = old.focus.map(|i| old.items[i].id).filter(|id| self.can_focus(id)) {
            self.focus_id(id);
        }
        self.carry_pointer(old);
    }

    /// A drag that reads the control's own state (an edit's anchor, an arranged tile) needs
    /// `kept_control`: this form holds a clone of `old`'s control.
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

    /// Takes over what `old` holds when the host builds the same form again for a new text size or
    /// font. Items are matched by id; labels and notes keep their new text, which was measured for
    /// the new size.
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

    /// Takes the rows of `from`'s combos into the combos with the same ids; the focus, a caret and
    /// an open list stay as they are.
    pub fn refill_lists(&mut self, from: &Form) {
        for it in &mut self.items {
            if let Control::Combo(c) = &mut it.control
                && let Some(new) = from.combo(it.id)
            {
                c.refill(new);
            }
        }
    }

    /// Takes over the field `old`'s paste was asked in, matched by id.
    pub(crate) fn carry_paste(&mut self, old: &Form) {
        self.paste_to = old.paste_to.and_then(|(_, id)| Some((self.index_of(id)?, id)));
    }

    /// `to` is its place in Tab and reading order. The focus, the pointer's part, a paste's field
    /// and the last draw's caches follow their items; a drag and a pending double click end.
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

    /// Takes over the pointer and an armed form's wait for the prompt's next stage, whose controls
    /// and focus stay.
    pub fn carry_gate(&mut self, old: &Form) {
        self.carry_pointer(old);
        if old.arm.is_some() {
            self.arm = old.arm.clone();
        }
    }

    /// Moves each control to the rect of `template`'s item with the same id, moved by `offset`, so
    /// that a resized window keeps what the controls hold.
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

    pub fn control(&self, id: &str) -> Option<&Control> {
        self.item(id).map(|i| &i.control)
    }

    pub fn control_mut(&mut self, id: &str) -> Option<&mut Control> {
        self.item_mut(id).map(|i| &mut i.control)
    }

    pub fn list(&self, id: &str) -> Option<&ListBox> {
        match self.control(id) {
            Some(Control::ListBox { list, .. }) => Some(list),
            _ => None,
        }
    }

    pub fn list_mut(&mut self, id: &str) -> Option<&mut ListBox> {
        match self.control_mut(id) {
            Some(Control::ListBox { list, .. }) => Some(list),
            _ => None,
        }
    }

    pub fn edit(&self, id: &str) -> Option<&TextEdit> {
        match self.control(id) {
            Some(Control::Edit { edit, .. }) => Some(edit),
            _ => None,
        }
    }

    pub fn edit_mut(&mut self, id: &str) -> Option<&mut TextEdit> {
        match self.control_mut(id) {
            Some(Control::Edit { edit, .. }) => Some(edit),
            _ => None,
        }
    }

    pub fn combo(&self, id: &str) -> Option<&Combo> {
        match self.control(id) {
            Some(Control::Combo(c)) => Some(c),
            _ => None,
        }
    }

    pub fn combo_mut(&mut self, id: &str) -> Option<&mut Combo> {
        match self.control_mut(id) {
            Some(Control::Combo(c)) => Some(c),
            _ => None,
        }
    }

    pub fn spin(&self, id: &str) -> Option<&UpDown> {
        match self.control(id) {
            Some(Control::UpDown(u)) => Some(u),
            _ => None,
        }
    }

    pub fn spin_mut(&mut self, id: &str) -> Option<&mut UpDown> {
        match self.control_mut(id) {
            Some(Control::UpDown(u)) => Some(u),
            _ => None,
        }
    }

    pub fn label(&self, id: &str) -> Option<&str> {
        match self.control(id) {
            Some(Control::Label { text, .. }) => Some(text),
            _ => None,
        }
    }

    pub fn lines(&self, id: &str) -> Option<&[String]> {
        match self.control(id) {
            Some(Control::Lines(l)) => Some(l),
            _ => None,
        }
    }

    /// `None` also for a control that has no greyed state.
    pub fn enabled(&self, id: &str) -> Option<bool> {
        match self.control(id)? {
            Control::Label { enabled, .. }
            | Control::Check { enabled, .. }
            | Control::Radio { enabled, .. }
            | Control::Button { enabled, .. }
            | Control::Link { enabled, .. }
            | Control::Edit { enabled, .. }
            | Control::Group { enabled, .. } => Some(*enabled),
            Control::Combo(c) => Some(c.enabled),
            Control::UpDown(u) => Some(u.enabled),
            Control::Color(b) => Some(b.enabled),
            Control::TrackBar(t) => Some(t.enabled),
            Control::Calendar(cal) => Some(cal.enabled),
            Control::Time(tf) => Some(tf.enabled),
            Control::HotKey(h) => Some(h.enabled),
            Control::Memo(m) => Some(m.enabled),
            Control::ListBox { list, .. } => Some(list.enabled),
            Control::Arrange(a) => Some(a.enabled),
            _ => None,
        }
    }

    pub fn combo_selected(&self, id: &str) -> Option<usize> {
        self.combo(id).map(|c| c.selected)
    }

    pub fn track_pos(&self, id: &str) -> Option<usize> {
        match self.control(id) {
            Some(Control::TrackBar(t)) => Some(t.pos),
            _ => None,
        }
    }

    pub fn checked(&self, id: &str) -> Option<bool> {
        match self.control(id) {
            Some(Control::Check { checked, .. }) | Some(Control::Radio { checked, .. }) => {
                Some(*checked)
            }
            _ => None,
        }
    }

    /// "" when `id` is missing or not an edit.
    pub fn edit_text(&self, id: &str) -> &str {
        self.edit(id).map_or("", TextEdit::text)
    }

    /// Draws a secret edit's value while `on`. The scroll offset counts in what was drawn, so it
    /// starts again at the left.
    pub fn set_shown(&mut self, id: &str, on: bool) {
        if let Some(Control::Edit { edit, first, .. }) = self.control_mut(id) {
            edit.set_shown(on);
            first.set(0);
        }
    }

    /// A label's text, a note's one line, a group's title or a button's label.
    pub fn set_text(&mut self, id: &str, s: &str) {
        match self.control_mut(id) {
            Some(Control::Label { text, .. }) => *text = s.to_string(),
            Some(Control::Group { title, .. }) => *title = s.to_string(),
            Some(Control::Button { label, .. } | Control::Check { label, .. }) => {
                *label = s.to_string()
            }
            Some(Control::Lines(lines) | Control::GreyedLines(lines)) => *lines = vec![s.into()],
            _ => {}
        }
    }

    /// Has a reader hear [`Item::live`] label `id` once more, though its text stays the same.
    pub fn tell_anew(&mut self, id: &str) {
        if let Some(it) = self.item_mut(id) {
            it.told += 1;
        }
    }

    pub fn set_lines(&mut self, id: &str, s: &[String]) {
        if let Some(Control::Lines(lines) | Control::GreyedLines(lines)) = self.control_mut(id) {
            *lines = s.to_vec();
        }
    }

    /// `text` as one line the form wraps, with `short` as its [`Item::short`] wording.
    pub fn set_note(&mut self, id: &str, text: String, short: Option<String>) {
        self.set_lines(id, &[text]);
        if let Some(it) = self.item_mut(id) {
            it.short = short;
        }
    }

    pub fn set_picture(&mut self, id: &str, c: Canvas) {
        if let Some(Control::Picture { canvas, sharp, .. }) = self.control_mut(id) {
            *canvas = Some(c);
            *sharp = None;
        }
    }

    /// `twice` is the drawing at twice the size.
    pub fn set_sharp_picture(&mut self, id: &str, c: Canvas, twice: Canvas) {
        if let Some(Control::Picture { canvas, sharp, .. }) = self.control_mut(id) {
            *canvas = Some(c);
            *sharp = Some(twice);
        }
    }

    /// A three-state box leaves its indeterminate state.
    pub fn set_check(&mut self, id: &str, on: bool) {
        let at_stop = self.group_with_focused_stop(id);
        match self.control_mut(id) {
            Some(Control::Check { checked, mixed, .. }) => {
                *checked = on;
                if let Some(m) = mixed {
                    *m = false;
                }
            }
            // The host sets the group's other radios.
            Some(Control::Radio { checked, .. }) => *checked = on,
            _ => {}
        }
        self.focus_stop(at_stop);
    }

    /// A focus that was on the radio group's tab stop moves to the new one, so Space never picks a
    /// radio the host did not check; a focus the host put on another radio stays.
    fn focus_stop(&mut self, group: Option<&'static str>) {
        let stop = (0..self.items.len()).find(|&i| {
            matches!(self.items[i].control, Control::Radio { group: g, .. } if Some(g) == group)
                && self.tab_stop(i)
        });
        if stop.is_some() {
            self.set_focus(stop);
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
        match self.control(id) {
            Some(Control::Check { mixed: Some(true), .. }) => Some(CheckState::Mixed),
            Some(Control::Check { checked: true, .. }) => Some(CheckState::On),
            Some(Control::Check { .. }) => Some(CheckState::Off),
            _ => None,
        }
    }

    /// A two-state box reads `Mixed` as off.
    pub fn set_check_state(&mut self, id: &str, state: CheckState) {
        if let Some(Control::Check { checked, mixed, .. }) = self.control_mut(id) {
            *checked = state == CheckState::On;
            if let Some(m) = mixed {
                *m = state == CheckState::Mixed;
            }
        }
    }

    pub fn set_combo(&mut self, id: &str, selected: usize) {
        if let Some(c) = self.combo_mut(id) {
            c.selected = selected.min(c.items.len().saturating_sub(1));
        }
    }

    /// [`Combo::set_rows`](crate::controls::combo::Combo::set_rows) on combo `id`.
    pub fn set_combo_rows(&mut self, id: &str, rows: &[String], selected: usize, drop: usize) {
        if let Some(c) = self.combo_mut(id) {
            c.set_rows(rows, selected, drop);
        }
    }

    pub fn select_edit_text(&mut self, id: &str) {
        if let Some(edit) = self.edit_mut(id) {
            edit.select_all();
        }
    }

    /// Scrolls `row` to the top where the list runs that far.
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

    /// Scrolls `row` into view, as an arrow key would.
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

    /// The scroll stays, held to the last page, unless `pick` is another row than before: that one
    /// comes into view.
    pub fn refill_list(&mut self, id: &str, items: Vec<String>, pick: Option<usize>) {
        let Some(i) = self.index_of(id) else {
            return;
        };
        let rect = self.at(&self.items[i]);
        let cm = self.rendered.controls.get();
        if let Control::ListBox { list, .. } = &mut self.items[i].control {
            let visible = listbox::layout(list, rect, &cm).visible;
            list.items = items;
            list.scroll(0, visible);
            match pick.filter(|&row| row < list.items.len()) {
                Some(row) if list.selected != pick => {
                    list.select(row, visible);
                }
                pick => list.selected = pick,
            }
        }
    }

    /// From the text's start with nothing selected, as a read-only field shows it.
    pub fn show_edit_text(&mut self, id: &str, s: &str) {
        if let Some(Control::Edit { edit, first, .. }) = self.control_mut(id)
            && edit.text() != s
        {
            edit.set_selected(s);
            edit.set_selection(0, 0);
            first.set(0);
        }
    }

    /// Clamped to the last tick. The thumb turns hot or cold as it moved under the pointer or away.
    pub fn set_track(&mut self, id: &str, pos: usize) {
        let Some(i) = self.index_of(id) else {
            return;
        };
        if let Control::TrackBar(t) = &mut self.items[i].control {
            t.set(pos);
            self.rehit_thumb(i);
        }
    }

    /// [`Form::set_enabled`], but the focus of a control that greys goes to `field` where that can
    /// take it.
    pub fn set_enabled_or(&mut self, id: &str, on: bool, field: &str) {
        let focused = self.focus.is_some_and(|i| self.items[i].id == id);
        self.set_enabled(id, on);
        if focused && !on && self.can_focus(field) {
            self.focus_id(field);
        }
    }

    /// A control with no greyed state is left alone. Greying the focused control parks the focus,
    /// which the control takes back when it lights again unless another took it meanwhile.
    pub fn set_enabled(&mut self, id: &str, on: bool) {
        let at_stop = self.group_with_focused_stop(id).filter(|_| on);
        for it in self.items.iter_mut().filter(|i| i.id == id || i.of == Some(id)) {
            match &mut it.control {
                Control::Label { enabled, .. }
                | Control::Check { enabled, .. }
                | Control::Radio { enabled, .. }
                | Control::Button { enabled, .. }
                | Control::Link { enabled, .. }
                | Control::Edit { enabled, .. }
                | Control::Group { enabled, .. } => *enabled = on,
                Control::Combo(c) => c.enabled = on,
                Control::UpDown(u) => u.enabled = on,
                Control::Color(b) => b.enabled = on,
                Control::TrackBar(t) => t.enabled = on,
                Control::Calendar(cal) => cal.enabled = on,
                Control::Time(tf) => tf.enabled = on,
                Control::HotKey(h) => h.enabled = on,
                Control::Memo(m) => m.enabled = on,
                Control::ListBox { list, .. } => list.enabled = on,
                _ => {}
            }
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
        self.focus_stop(at_stop);
    }

    pub fn set_shield(&mut self, id: &str, on: bool) {
        if let Some(it) = self.item_mut(id) {
            it.shield = on;
        }
    }

    pub fn index_of(&self, id: &str) -> Option<usize> {
        self.items.iter().position(|i| i.id == id)
    }
}

/// A two-state box flips; a three-state one goes indeterminate, off, on.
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
