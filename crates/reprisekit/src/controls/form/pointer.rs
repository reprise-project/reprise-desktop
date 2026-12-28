use crate::classic::widgets::{Arrow, Axis, ScrollHit};
use crate::controls::arrange;
use crate::controls::calendar;
use crate::controls::colorbutton;
use crate::controls::combo;
use crate::controls::hotkey;
use crate::controls::iconlist;
use crate::controls::listbox;
use crate::controls::multiedit;
use crate::controls::scrollbar::{Press, ThumbDrag};
use crate::controls::timefield;
use crate::controls::treeview;
use crate::controls::updown;
use crate::pointer::{Click, Interaction, Lit, Shape, WHEEL_ROWS};
use crate::text::TextRenderer;
use crate::trackbar;
use std::time::Instant;

use super::field::{as_shown, unmasked_index, visible_from};
use super::layout::{check_parts, choice_area, icon_list_layout, radio_parts};
use super::state::toggle_check;
use super::tip::LabelTip;
use super::{Control, Drag, Event, Form, Hit, Light, Part};

impl Form {
    pub(crate) fn styled(&self) -> bool {
        self.rendered.styled.get()
    }

    pub fn holding(&self) -> bool {
        self.pointer.holding()
    }

    pub fn held_item(&self) -> Option<usize> {
        self.pointer.held().map(|(i, _)| i)
    }

    pub fn lit(&self, i: usize, part: Light) -> Interaction {
        self.pointer.of((i, part))
    }

    pub(super) fn bar_lit(&self, i: usize) -> Lit<ScrollHit> {
        match self.pointer.lit() {
            Some(((j, Light::Bar(hit)), how)) if j == i => Some((hit, how)),
            _ => None,
        }
    }

    pub(super) fn spin_lit(&self, i: usize) -> Lit<Arrow> {
        match self.pointer.lit() {
            Some(((j, Light::Spin(a)), how)) if j == i => Some((a, how)),
            _ => None,
        }
    }

    /// The part a live control lights under the pointer.
    fn light(&self, hit: Option<Hit>) -> Option<(usize, Light)> {
        let h = hit?;
        let l = match (&self.items.get(h.item)?.control, h.part) {
            (
                Control::Button { enabled: true, .. }
                | Control::Link { enabled: true, .. }
                | Control::Check { enabled: true, .. }
                | Control::Radio { enabled: true, .. },
                Part::Body,
            ) => Light::Body,
            (Control::Edit { enabled: true, .. }, Part::Edit(_)) => Light::Body,
            (Control::Combo(c), Part::Edit(_)) if c.enabled => Light::Field,
            (Control::HotKey(h), Part::Body) if h.enabled => Light::Body,
            (Control::Memo(m), Part::Memo(_)) if m.enabled => Light::Body,
            (Control::Memo(m), Part::MemoBar { hit, span, .. }) if m.enabled => match span.axis() {
                Axis::Vertical => Light::Bar(hit.part()?),
                Axis::Horizontal => Light::Across(hit.part()?),
            },
            (Control::IconList(_), Part::IconList(iconlist::Hit::Bar(b))) => Light::Bar(b.part()?),
            (Control::IconList(_), Part::IconList(_)) => Light::Body,
            (Control::Arrange(a), Part::Tile { .. }) if a.enabled => Light::Body,
            (Control::Combo(c), Part::Combo(ch)) if c.enabled => match ch {
                combo::Hit::Field if c.edit.is_some() => Light::Field,
                combo::Hit::Drop | combo::Hit::Field => Light::Drop,
                combo::Hit::Bar(b) => Light::Bar(b.part()?),
                combo::Hit::Row(_) => return None,
            },
            (Control::ListBox { .. }, Part::List(lh)) => match lh {
                listbox::Hit::Bar(b) => Light::Bar(b.part()?),
                listbox::Hit::Row(_) | listbox::Hit::Check(_) => return None,
            },
            (Control::Tree(_), Part::Tree(treeview::Hit::VBar(b))) => Light::Bar(b.part()?),
            (Control::UpDown(u), Part::UpDown(uh)) if u.enabled => match uh {
                updown::Hit::Up => Light::Spin(Arrow::Up),
                updown::Hit::Down => Light::Spin(Arrow::Down),
                updown::Hit::Edit(_) => return None,
            },
            (Control::Time(tf), Part::Time(th)) if tf.enabled => match th {
                timefield::Hit::Up => Light::Spin(Arrow::Up),
                timefield::Hit::Down => Light::Spin(Arrow::Down),
                timefield::Hit::Part(_) => return None,
            },
            (Control::TrackBar(t), Part::TrackBar(trackbar::Hit::Thumb)) if t.enabled => {
                Light::Thumb
            }
            _ => return None,
        };
        Some((h.item, l))
    }

    /// What the last draw's look shows lit: every lit part under a style, only a held push button
    /// under Classic.
    fn light_shown(&self) -> Lit<(usize, Light)> {
        let ((i, part), how) = self.pointer.lit()?;
        let control = &self.items.get(i)?.control;
        if !self.rendered.styled.get() {
            let pushed = how == Interaction::Pressed && matches!(control, Control::Button { .. });
            return pushed.then_some(((i, part), how));
        }
        Some(((i, part), how))
    }

    /// A held part stays held until the release.
    pub fn leave(&mut self) -> Event {
        let before = self.light_shown();
        let hid = self.rest_tip(None);
        let lists = self.follow_lists(None);
        self.point = None;
        self.pointer.leave();
        match self.redraw_if(before) {
            Event::None if hid || lists => Event::Redraw,
            e => e,
        }
    }

    /// Moves the hot row of trees and list boxes, under a look that boxes its items. True when that
    /// changed what draws.
    fn follow_lists(&mut self, over: Option<(Hit, i32, i32)>) -> bool {
        let on = over
            .filter(|_| self.drag.is_none() && self.rendered.controls.get().item_box)
            .map(|(h, x, y)| (h.item, x, y));
        let tree_at = on.and_then(|(k, x, y)| {
            let it = self.items.get(k)?;
            let Control::Tree(tv) = &it.control else {
                return None;
            };
            Some((k, treeview::layout_without_text(tv, self.at(it), &self.controls()), x, y))
        });
        let mut changed = false;
        for (k, it) in self.items.iter_mut().enumerate() {
            match &mut it.control {
                Control::Tree(tv) => {
                    changed |= match tree_at.filter(|t| t.0 == k) {
                        Some((_, lay, x, y)) => tv.track(&lay, x, y),
                        None => tv.unhover(),
                    }
                }
                Control::ListBox { list, .. } => {
                    let hot = match over {
                        Some((h, _, _)) if on.is_some() && h.item == k => match h.part {
                            Part::List(listbox::Hit::Row(r) | listbox::Hit::Check(r)) => Some(r),
                            _ => None,
                        },
                        _ => None,
                    };
                    changed |= std::mem::replace(&mut list.hot, hot) != hot;
                }
                _ => {}
            }
        }
        changed
    }

    /// For a page going out of view, which will not see the release.
    pub fn cancel_pointer(&mut self) {
        self.pointer.clear();
        self.point = None;
        self.tip = LabelTip::default();
        // A held tile goes back where the press found it.
        if let Some(Drag::Arrange(i)) = self.drag.take()
            && let Some(Control::Arrange(a)) = self.items.get_mut(i).map(|it| &mut it.control)
        {
            a.cancel_held();
        }
    }

    /// Trackbar `i`'s thumb moved without the pointer: it turns hot or cold as it moved under the
    /// resting pointer or away.
    pub(super) fn rehit_thumb(&mut self, i: usize) {
        let Some((x, y)) = self.point else {
            return;
        };
        let Some(it) = self.items.get(i) else {
            return;
        };
        let Control::TrackBar(t) = &it.control else {
            return;
        };
        let r = self.at(it);
        let lay = self.track_layout(t, r);
        if !lay.bounds.contains(x, y) {
            return;
        }
        let on = t.enabled && lay.thumb.contains(x, y);
        self.pointer.motion(on.then_some((i, Light::Thumb)));
    }

    /// `Redraw` when what shows lit differs from `before`.
    fn redraw_if(&self, before: Lit<(usize, Light)>) -> Event {
        if self.light_shown() == before { Event::None } else { Event::Redraw }
    }

    pub fn hit(&self, x: i32, y: i32, text: &TextRenderer, px: u32) -> Option<Hit> {
        if let Some(h) = self.completion_hit(x, y).or_else(|| self.popup_hit(x, y)) {
            return Some(h);
        }
        self.sweep_hit(x, y, text, px).or_else(|| self.control_hit(x, y, text, px))
    }

    /// During a selection sweep a point above or below a line counts at its x. One past a box of
    /// lines counts at its nearest spot in the full rows; [`Form::tick`] scrolls the box.
    fn sweep_hit(&self, x: i32, y: i32, text: &TextRenderer, px: u32) -> Option<Hit> {
        let Some(Drag::Edit(i)) = self.drag else {
            return None;
        };
        let r = self.at(self.items.get(i)?);
        if let Control::Memo(memo) = &self.items[i].control {
            let text = text.dialog(self.font);
            let (m, lay, view) = self.memo_at_1x(memo, r, text, px);
            let (x, y) = multiedit::in_full_rows(&m, &lay, x, y);
            let at = multiedit::pos_at(text, &m, &memo.edit, &lay, view, x, y);
            return Some(Hit { item: i, part: Part::Memo(at) });
        }
        if r.contains(x, y) {
            return None;
        }
        if x < r.x || x >= r.right() {
            let edit = match &self.items[i].control {
                Control::Edit { edit, .. } if !edit.is_masked() => edit,
                Control::Combo(c) => c.edit.as_ref()?,
                _ => return None,
            };
            let at = text.end_byte(edit.text(), x < r.x);
            return Some(Hit { item: i, part: Part::Edit(at) });
        }
        self.control_hit(x, r.y + r.height / 2, text, px)
            .filter(|h| h.item == i)
            .filter(|h| matches!(h.part, Part::Edit(_) | Part::UpDown(updown::Hit::Edit(_))))
    }

    /// A host asks this before its own parts: the open list or popup lies over whatever it draws
    /// around the form.
    pub fn popup_hit(&self, x: i32, y: i32) -> Option<Hit> {
        if let Some(i) = self.open_combo() {
            let it = &self.items[i];
            match &it.control {
                Control::Combo(c) => {
                    let clipped = self.clip_of(it).is_some_and(|v| !v.contains(x, y));
                    let lay = self.combo_layout(i, c, self.at(it));
                    match combo::hit(c, &lay, x, y) {
                        Some(combo::Hit::Field | combo::Hit::Drop) if clipped => {}
                        Some(h) => {
                            return Some(Hit { item: i, part: Part::Combo(h) });
                        }
                        None => {}
                    }
                }
                Control::Color(b) => {
                    match colorbutton::hit_popup(self.at(it), b, self.units(), x, y) {
                        Some(colorbutton::PopupHit::Swatch(k)) => {
                            return Some(Hit { item: i, part: Part::Swatch(k) });
                        }
                        Some(colorbutton::PopupHit::Other) => {
                            return Some(Hit { item: i, part: Part::Other });
                        }
                        Some(colorbutton::PopupHit::Face) => {
                            return Some(Hit { item: i, part: Part::Popup });
                        }
                        None => {}
                    }
                }
                _ => {}
            }
        }
        None
    }

    fn control_hit(&self, x: i32, y: i32, text: &TextRenderer, px: u32) -> Option<Hit> {
        let cm_all = self.rendered.controls.get();
        let text = text.dialog(self.font);
        let room = std::cell::OnceCell::new();
        let choice = || self.choice_text(text, px, &room);
        for (i, it) in self.items.iter().enumerate().rev() {
            if self.clip_of(it).is_some_and(|v| !v.contains(x, y)) {
                continue;
            }
            let part = match &it.control {
                Control::Combo(c) => {
                    let lay = self.combo_layout(i, c, self.at(it));
                    match combo::hit(c, &lay, x, y) {
                        // An editable combo's field puts the caret at the boundary under the
                        // pointer, as an edit field does.
                        Some(combo::Hit::Field) if c.edit.is_some() && c.enabled => {
                            Part::Edit(c.edit_index(text, px, x - lay.text.x))
                        }
                        Some(h) => Part::Combo(h),
                        None => continue,
                    }
                }
                Control::ListBox { list, .. } => {
                    let lay = listbox::layout(list, self.at(it), &self.rendered.controls.get());
                    match listbox::hit(list, &lay, x, y) {
                        Some(h) if list.enabled => Part::List(h),
                        Some(_) => Part::Body,
                        None if self.at(it).contains(x, y) => Part::Body,
                        None => continue,
                    }
                }
                Control::Tree(tv) => {
                    if !self.at(it).contains(x, y) {
                        continue;
                    }
                    let lay = treeview::layout_without_text(
                        tv,
                        self.at(it),
                        &self.rendered.controls.get(),
                    );
                    Part::Tree(tv.hit(&lay, x, y))
                }
                Control::Calendar(cal) => {
                    let lay = calendar::layout(self.at(it), &self.rendered.controls.get());
                    match calendar::hit(cal, &lay, x, y) {
                        Some(h) => Part::Calendar(h),
                        None => continue,
                    }
                }
                Control::Time(tf) => {
                    let cm = self.rendered.controls.get();
                    match timefield::hit(tf, &timefield::layout(self.at(it), &cm), x, y, text, px) {
                        Some(h) => Part::Time(h),
                        None => continue,
                    }
                }
                Control::Clock(_) => continue,
                Control::HotKey(_) => {
                    if !hotkey::hit(hotkey::layout(self.at(it)), x, y) {
                        continue;
                    }
                    Part::Body
                }
                Control::UpDown(u) => {
                    let lay = updown::layout_for(
                        u,
                        self.at(it),
                        &self.rendered.controls.get(),
                        self.units(),
                    );
                    match updown::hit(u, &lay, x, y, text, px) {
                        Some(h) => Part::UpDown(h),
                        None => continue,
                    }
                }
                Control::TrackBar(t) => {
                    let lay = self.track_layout(t, self.at(it));
                    match trackbar::hit(&lay, x, y) {
                        Some(h) => Part::TrackBar(h),
                        None => continue,
                    }
                }
                Control::Check { label, .. } => {
                    let cm = self.rendered.controls.get();
                    let parts = check_parts(it, i, self.at(it), label, &cm, &choice());
                    if choice_area(parts).contains(x, y) {
                        Part::Body
                    } else {
                        continue;
                    }
                }
                Control::Radio { label, .. } => {
                    let cm = self.rendered.controls.get();
                    let parts = radio_parts(it, i, self.at(it), label, &cm, &choice());
                    if choice_area(parts).contains(x, y) {
                        Part::Body
                    } else {
                        continue;
                    }
                }
                Control::IconList(l) => {
                    let lay = icon_list_layout(l.flow, it.grows, self.at(it), &cm_all);
                    match l.hit(&lay, &cm_all, x, y) {
                        Some(h) => Part::IconList(h),
                        None if lay.frame.contains(x, y) => Part::Body,
                        None => continue,
                    }
                }
                Control::Arrange(a) => {
                    let lay = arrange::layout(self.at(it), a);
                    match a.hit(&lay, x, y) {
                        Some(tile) => Part::Tile { tile, at: (x, y) },
                        None if lay.frame.contains(x, y) => Part::Body,
                        None => continue,
                    }
                }
                Control::Memo(memo) => {
                    let r = self.at(it);
                    if !r.contains(x, y) {
                        continue;
                    }
                    let text = text.dialog(self.font);
                    let (m, lay, view) = self.memo_at_1x(memo, r, text, px);
                    let bar = multiedit::bar_hit(text, &m, &memo.edit, &lay, view, x, y).and_then(
                        |(bar, h)| {
                            let span = multiedit::bar_span(text, &m, &memo.edit, &lay, view, bar)?;
                            Some((bar, h, span))
                        },
                    );
                    match bar {
                        Some((bar, hit, span)) => {
                            let to = view.press_bar(text, &m, &memo.edit, &lay, bar, hit);
                            Part::MemoBar { to: self.memo_view_device(memo, to), hit, span }
                        }
                        None => {
                            let at = multiedit::pos_at(text, &m, &memo.edit, &lay, view, x, y);
                            Part::Memo(at)
                        }
                    }
                }
                Control::Edit { edit, first, enabled } => {
                    if !self.at(it).contains(x, y) {
                        continue;
                    }
                    if !*enabled {
                        // `click` rejects a greyed field, so there is nothing to measure.
                        Part::Body
                    } else {
                        // The pen starts FIELD_PAD inside the frame at the field's scroll offset.
                        let shown = as_shown(edit);
                        let inner_x = self.at(it).x + crate::classic::widgets::FIELD_PAD;
                        let from = visible_from(&shown, first);
                        let dx = (x - inner_x).max(0);
                        let at = crate::textedit::field_index_at(text, shown.text(), from, dx, px);
                        // Through the bullets and back, so `click` places the caret in the value.
                        Part::Edit(if edit.is_masked() { unmasked_index(edit, at) } else { at })
                    }
                }
                Control::Label { .. }
                | Control::Lines(_)
                | Control::GreyedLines(_)
                | Control::Group { .. }
                | Control::Separator
                | Control::Rule
                | Control::Progress { .. }
                | Control::Blank => continue,
                _ => {
                    if self.at(it).contains(x, y) {
                        Part::Body
                    } else {
                        continue;
                    }
                }
            };
            return Some(Hit { item: i, part });
        }
        None
    }

    /// The live text field that `hit` lies in, by item index.
    fn field_at(&mut self, hit: Option<Hit>) -> Option<(usize, Field<'_>)> {
        let Hit { item, part } = hit?;
        let field = match (&mut self.items.get_mut(item)?.control, part) {
            (Control::Edit { edit, enabled: true, .. }, Part::Edit(at)) => Field::Line(edit, at),
            (Control::Combo(c), Part::Edit(at)) if c.enabled => Field::Line(c.edit.as_mut()?, at),
            (Control::UpDown(u), Part::UpDown(updown::Hit::Edit(at))) if u.enabled => {
                Field::Number(u, at)
            }
            (Control::Memo(m), Part::Memo(at)) if m.enabled => Field::Lines(&mut m.edit, at),
            _ => return None,
        };
        Some((item, field))
    }

    /// Ahead of the host's edit menu: a live field under the press takes the focus, its caret
    /// moving there unless the press is inside its selection.
    pub fn right_press(&mut self, hit: Option<Hit>) -> Event {
        let Some((item, _)) = self.field_at(hit) else {
            return Event::None;
        };
        self.close_popups();
        self.close_completion();
        self.set_focus(Some(item));
        match self.field_at(hit) {
            Some((_, Field::Line(edit, at))) => _ = edit.press_for_menu(at),
            Some((_, Field::Number(u, at))) => u.press_for_menu(at),
            Some((_, Field::Lines(edit, at))) => edit.press_for_menu(at),
            None => {}
        }
        Event::Redraw
    }

    /// A writable field or memo under the press takes the focus and the caret, and the host pastes
    /// the primary selection there ([`Form::paste`]). False anywhere else.
    pub fn middle_press(&mut self, hit: Option<Hit>) -> bool {
        let hit = hit.filter(|&h| !self.off_popup(Some(h)));
        let Some((item, field)) = self.field_at(hit) else {
            return false;
        };
        let read_only = match field {
            Field::Line(edit, _) => edit.is_read_only(),
            Field::Number(..) => false,
            Field::Lines(edit, _) => edit.is_read_only(),
        };
        if read_only {
            return false;
        }
        self.drag = None;
        self.clicks.reset();
        // Focus first: a number field getting the focus selects all of its text.
        self.set_focus(Some(item));
        match self.field_at(hit) {
            Some((_, Field::Line(edit, at))) => edit.press_middle(at),
            Some((_, Field::Number(u, at))) => u.press_middle(at),
            Some((_, Field::Lines(edit, at))) => edit.press_middle(at),
            None => false,
        };
        self.close_completion();
        self.ask_paste();
        true
    }

    /// The I-beam holds through a sweep started in an edit.
    pub fn shape(&self, over: Option<Hit>) -> Shape {
        if let Some(Drag::Edit(_)) = self.drag {
            return Shape::Text;
        }
        let Some(h) = over.filter(|&h| !self.off_popup(Some(h))) else {
            return Shape::Default;
        };
        let Some(it) = self.items.get(h.item) else {
            return Shape::Default;
        };
        match (&it.control, h.part) {
            (Control::Edit { enabled: true, .. }, Part::Edit(_)) => Shape::Text,
            (Control::Combo(c), Part::Edit(_)) => c.shape(Some(combo::Hit::Field)),
            (Control::Memo(m), Part::Memo(_)) if m.enabled => Shape::Text,
            (Control::Combo(c), Part::Combo(ch)) => c.shape(Some(ch)),
            (Control::Link { enabled: true, .. }, Part::Body) => Shape::Hand,
            _ => Shape::Default,
        }
    }

    /// A combo's list or a colour popup is open and `hit` is off that control: a press only closes
    /// it, and the pointer lights nothing.
    fn off_popup(&self, hit: Option<Hit>) -> bool {
        self.open_combo().is_some_and(|open| hit.is_none_or(|h| h.item != open))
    }

    /// A left press on `hit`, for a host that pairs no clicks itself: only a field's text takes a
    /// double click ([`Form::double_click`]). `extend` is Shift, as in [`Form::shift_click`].
    pub fn press(&mut self, hit: Option<Hit>, at: Click, extend: bool) -> Event {
        let field = match self.popup_open() {
            true => None,
            false => self.field_at(hit).map(|(item, _)| item),
        };
        let double = match field {
            Some(item) => self.clicks.press(item, at),
            None => {
                self.clicks.reset();
                false
            }
        };
        if double { self.double_click(hit) } else { self.holding_tip(|f| f.click_now(hit, extend)) }
    }

    /// With a combo's list or a colour popup open, a press off that control only closes it.
    pub fn click(&mut self, hit: Option<Hit>) -> Event {
        self.holding_tip(|f| f.click_now(hit, false))
    }

    /// [`Form::click`] with Shift held: a field's selection extends to the press.
    pub fn shift_click(&mut self, hit: Option<Hit>) -> Event {
        self.holding_tip(|f| f.click_now(hit, true))
    }

    fn click_now(&mut self, hit: Option<Hit>, extend: bool) -> Event {
        if let Some(Hit { part: Part::Completion(on), .. }) = hit {
            return self.press_completion(on);
        }
        // A press anywhere else closes the completion's list, then goes on.
        let closed = self.close_completion();
        let ev = self.press_now(hit, extend);
        if closed && ev == Event::None { Event::Redraw } else { ev }
    }

    fn press_now(&mut self, hit: Option<Hit>, extend: bool) -> Event {
        if self.off_popup(hit) {
            self.pointer.press(None, false);
            self.close_popups();
            return Event::Redraw;
        }
        let lit = self.light(hit);
        self.pointer.press(lit, lit.is_some_and(|(_, l)| l.sticky()));
        let Some(h) = hit else {
            return Event::None;
        };
        let i = h.item;
        let id = self.items[i].id;
        let rect = self.at(&self.items[i]);
        if self.items[i].focusable() {
            self.set_focus(Some(i));
        }
        let grows = self.items[i].grows;
        match (&mut self.items[i].control, h.part) {
            (
                Control::Button { enabled, .. }
                | Control::Link { enabled, .. }
                | Control::Check { enabled, .. }
                | Control::Radio { enabled, .. },
                Part::Body,
            ) => {
                if *enabled {
                    // These act on the release and draw pressed until then.
                    Event::Redraw
                } else {
                    Event::None
                }
            }
            (Control::IconList(l), Part::IconList(h)) => {
                let lay = icon_list_layout(l.flow, grows, rect, &self.rendered.controls.get());
                let picked = matches!(h, iconlist::Hit::Cell(_));
                let mut thumb = ThumbDrag::default();
                let moved = l.press(h, &lay, &mut thumb);
                self.grab_bar(i, thumb);
                if moved && picked { Event::Changed(self.items[i].id) } else { Event::Redraw }
            }
            (Control::Arrange(a), Part::Tile { tile, at }) if a.enabled => {
                let lay = arrange::layout(rect, a);
                a.press(&lay, tile, at.0, at.1);
                self.drag = Some(Drag::Arrange(i));
                Event::Redraw
            }
            (Control::Memo(memo), Part::Memo(at)) => {
                if !memo.enabled {
                    return Event::None;
                }
                memo.edit.place(at, extend);
                self.drag = Some(Drag::Edit(i));
                Event::Redraw
            }
            (Control::Memo(memo), Part::MemoBar { to, hit, span }) => {
                if !memo.enabled {
                    return Event::None;
                }
                let moved = memo.view.get() != to;
                memo.view.set(to);
                let mut thumb = ThumbDrag::default();
                thumb.press(span.axis(), hit);
                if thumb.holding() || thumb.ticking() {
                    self.drag = Some(Drag::Memo { item: i, thumb, span });
                }
                if moved { Event::Redraw } else { Event::None }
            }
            (Control::Edit { edit, enabled, .. }, Part::Edit(at)) => {
                if !*enabled {
                    return Event::None;
                }
                edit.place(at, extend);
                self.drag = Some(Drag::Edit(i));
                Event::Redraw
            }
            (Control::Combo(c), Part::Edit(at)) => {
                c.open = None;
                if let Some(e) = c.edit.as_mut().filter(|_| c.enabled) {
                    e.place(at, extend);
                    self.drag = Some(Drag::Edit(i));
                }
                Event::Redraw
            }
            (Control::Combo(c), Part::Combo(ch)) => match ch {
                combo::Hit::Drop | combo::Hit::Field => {
                    c.toggle();
                    Event::Redraw
                }
                combo::Hit::Row(r) => Event::changed(id, c.pick(r)),
                combo::Hit::Bar(bar) => {
                    let mut thumb = ThumbDrag::default();
                    c.press_bar(bar, &mut thumb);
                    self.grab_bar(i, thumb);
                    Event::Redraw
                }
            },
            (Control::ListBox { list, .. }, Part::List(lh)) => {
                let visible = listbox::layout(list, rect, &self.rendered.controls.get()).visible;
                match lh {
                    listbox::Hit::Row(r) => Event::changed(id, list.select(r, visible)),
                    listbox::Hit::Check(r) => {
                        list.select(r, visible);
                        list.toggle(r);
                        Event::Changed(id)
                    }
                    listbox::Hit::Bar(bar) => {
                        let mut thumb = ThumbDrag::default();
                        let by = thumb.press(Axis::Vertical, bar).by(1, visible as i64);
                        list.scroll(by as i32, visible);
                        self.grab_bar(i, thumb);
                        Event::Redraw
                    }
                }
            }
            (Control::ListBox { list, .. }, _) if !list.enabled => Event::None,
            (Control::ListBox { .. }, _) => Event::Redraw,
            (Control::Tree(tv), Part::Tree(th)) => {
                let lay = treeview::layout_without_text(tv, rect, &self.rendered.controls.get());
                match th {
                    treeview::Hit::Row(r) => Event::changed(id, tv.select(r, &lay)),
                    treeview::Hit::Expander(r) => Event::changed(id, tv.toggle(r, &lay).picked),
                    treeview::Hit::VBar(bar) => {
                        let mut thumb = ThumbDrag::default();
                        let by = thumb.press(Axis::Vertical, bar).by(1, lay.rows as i64);
                        if by != 0 {
                            tv.scroll(by, &lay);
                        }
                        self.grab_bar(i, thumb);
                        Event::Redraw
                    }
                    // A form's tree has no horizontal bar (`treeview::layout_without_text`).
                    treeview::Hit::HBar(_) | treeview::Hit::Nothing => Event::Redraw,
                }
            }
            (Control::Tree(_), _) => Event::Redraw,
            (Control::Calendar(cal), Part::Calendar(calendar::Hit::Day(d))) => {
                if !cal.enabled {
                    return Event::None;
                }
                Event::changed(id, cal.pick(d))
            }
            (Control::Calendar(_), Part::Calendar(_)) => Event::Redraw,
            (Control::Time(tf), Part::Time(th)) => {
                if !tf.enabled {
                    return Event::None;
                }
                match th {
                    timefield::Hit::Part(k) => {
                        tf.select(k);
                        Event::Redraw
                    }
                    timefield::Hit::Up => Event::changed(id, tf.step(1)),
                    timefield::Hit::Down => Event::changed(id, tf.step(-1)),
                }
            }
            (Control::UpDown(u), Part::UpDown(uh)) => {
                if !u.enabled {
                    return Event::None;
                }
                let changed = match uh {
                    updown::Hit::Up => u.step(1),
                    updown::Hit::Down => u.step(-1),
                    updown::Hit::Edit(at) => {
                        u.place(at, extend);
                        self.drag = Some(Drag::Edit(i));
                        false
                    }
                };
                if changed { Event::Changed(id) } else { Event::Redraw }
            }
            (Control::TrackBar(t), Part::TrackBar(th)) => {
                let changed = match th {
                    trackbar::Hit::Thumb => {
                        self.drag = Some(Drag::TrackBar(i));
                        false
                    }
                    trackbar::Hit::Left => t.step(-1),
                    trackbar::Hit::Right => t.step(1),
                };
                if changed { Event::Changed(id) } else { Event::Redraw }
            }
            (Control::Color(b), Part::Body) => {
                if b.toggle() {
                    Event::Redraw
                } else {
                    Event::None
                }
            }
            (Control::Color(b), Part::Swatch(k)) => Event::changed(id, b.pick(k)),
            (Control::Color(b), Part::Other) => {
                b.open = false;
                Event::Pressed(id)
            }
            (Control::Color(_), Part::Popup) => Event::None,
            (Control::HotKey(h), Part::Body) if h.enabled => Event::Redraw,
            _ => Event::None,
        }
    }

    /// `over` is what the pointer is over at (`x`, `y`).
    pub fn motion(&mut self, x: i32, y: i32, over: Option<Hit>) -> Event {
        let hid = self.rest_tip(self.label_at(x, y));
        match self.move_pointer(x, y, over) {
            Event::None if hid => Event::Redraw,
            e => e,
        }
    }

    fn move_pointer(&mut self, x: i32, y: i32, over: Option<Hit>) -> Event {
        self.point = Some((x, y));
        let before = self.light_shown();
        let lit = if self.off_popup(over) { None } else { self.light(over) };
        self.pointer.motion(lit);
        let lit = self.redraw_if(before);
        let lit = match self.follow_lists(over.map(|h| (h, x, y))) {
            true if lit == Event::None => Event::Redraw,
            _ => lit,
        };
        if let Some(Hit { item, part: Part::Combo(combo::Hit::Row(r)) }) = over
            && self.drag.is_none()
            && let Some(Control::Combo(c)) = self.items.get_mut(item).map(|it| &mut it.control)
            && c.hover(r)
        {
            return Event::Redraw;
        }
        if self.drag.is_none() && self.hover_completion(over) {
            return Event::Redraw;
        }
        let Some(drag) = self.drag else {
            return lit;
        };
        let i = drag.item();
        if let (Control::Memo(memo), Drag::Memo { thumb, span, .. }) =
            (&self.items[i].control, drag)
        {
            let Some(to) = span.drag(self.memo_view_1x(memo), &thumb, (x, y)) else {
                return lit;
            };
            let to = self.memo_view_device(memo, to);
            if to == memo.view.get() {
                return lit;
            }
            memo.view.set(to);
            return Event::Redraw;
        }
        let rect = self.at(&self.items[i]);
        let id = self.items[i].id;
        let grows = self.items[i].grows;
        let grow = self.units().small();
        let combo_lay = match &self.items[i].control {
            Control::Combo(c) => Some(self.combo_layout(i, c, rect)),
            _ => None,
        };
        match (&mut self.items[i].control, drag) {
            (Control::Memo(memo), Drag::Edit(_)) => {
                if let Some(Hit { item, part: Part::Memo(at) }) = over
                    && item == i
                    && memo.edit.place(at, true)
                {
                    return Event::Redraw;
                }
            }
            (control, Drag::Edit(_)) => {
                let Some(edit) = line_edit_mut(control) else {
                    return lit;
                };
                // [`Form::hit`] follows a sweep outside the field, so its index arrives in `over`;
                // past the edge of a number or of a masked text it does not.
                let to = match over {
                    Some(h) if h.item == i => match h.part {
                        Part::Edit(at) | Part::UpDown(updown::Hit::Edit(at)) => at,
                        _ => return lit,
                    },
                    _ if x < rect.x => 0,
                    _ => edit.text().len(),
                };
                if edit.place(to, true) {
                    return Event::Redraw;
                }
            }
            (Control::TrackBar(t), Drag::TrackBar(_)) => {
                let lay = trackbar::layout(t, rect.x, rect.y, rect.width, grow);
                if t.set(trackbar::position_at(&lay, x)) {
                    return Event::Changed(id);
                }
            }
            (Control::Arrange(a), Drag::Arrange(_)) => {
                if a.drag(x, y) {
                    return Event::Redraw;
                }
            }
            (Control::ListBox { list, .. }, Drag::Bar { thumb, .. }) => {
                let Some(grab) = thumb.grab(Axis::Vertical) else {
                    return lit;
                };
                let lay = listbox::layout(list, rect, &self.rendered.controls.get());
                let top = listbox::top_at(list, &lay, y, grab);
                if top != list.top {
                    list.top = top;
                    return Event::Redraw;
                }
            }
            (Control::Combo(c), Drag::Bar { thumb, .. }) => {
                if combo_lay.is_some_and(|lay| c.drag_bar(&lay, &thumb, y)) {
                    return Event::Redraw;
                }
            }
            (Control::Tree(tv), Drag::Bar { thumb, .. }) => {
                let Some(grab) = thumb.grab(Axis::Vertical) else {
                    return lit;
                };
                let lay = treeview::layout_without_text(tv, rect, &self.rendered.controls.get());
                let top = tv.top_at(&lay, y, grab);
                if top != tv.top {
                    tv.top = top;
                    return Event::Redraw;
                }
            }
            (Control::IconList(l), Drag::Bar { thumb, .. }) => {
                let cm = self.rendered.controls.get();
                let lay = icon_list_layout(l.flow, grows, rect, &cm);
                if l.drag_bar(&lay, &cm, &thumb, x) {
                    return Event::Redraw;
                }
            }
            _ => {}
        }
        lit
    }

    /// On a list box row the default button acts; in an edit field the word under the pointer is
    /// selected, in a number field the whole number. Anywhere else it is a plain press.
    pub fn double_click(&mut self, hit: Option<Hit>) -> Event {
        if let Some((item, _)) = self.field_at(hit) {
            self.set_focus(Some(item));
            match self.field_at(hit) {
                Some((_, Field::Line(edit, at))) => edit.select_word_at(at),
                Some((_, Field::Number(u, _))) => u.select_number(),
                Some((_, Field::Lines(edit, at))) => edit.select_word_at(at),
                None => {}
            }
            self.drag = None;
            return Event::Redraw;
        }
        if let Some(Hit { item, part: Part::List(listbox::Hit::Row(_)) }) = hit
            && matches!(self.items[item].control, Control::ListBox { .. })
        {
            self.click(hit);
            return Event::Default;
        }
        self.click(hit)
    }

    /// The wheel turned `rows` rows (down positive) over `hit`. An open combo's list scrolls
    /// wherever the pointer is; an unfocused closed combo ignores the wheel. A part of a notch
    /// over a combo or icon list that can still go that way is taken ([`Event::Redraw`]), so the
    /// page around the form does not scroll by it.
    pub fn wheel(&mut self, hit: Option<Hit>, rows: i32) -> Event {
        if self.wheel_completion(rows) {
            return Event::Redraw;
        }
        if let Some(i) = self.open_combo()
            && let Control::Combo(c) = &mut self.items[i].control
        {
            return if c.scroll(rows) { Event::Redraw } else { Event::None };
        }
        let Some(h) = hit else {
            return Event::None;
        };
        let i = h.item;
        let cm = self.rendered.controls.get();
        let rect = self.at(&self.items[i]);
        let grows = self.items[i].grows;
        let focused = self.focus() == Some(i);
        let moved = match &mut self.items[i].control {
            Control::Combo(c) if !focused || c.edit.is_some() => false,
            Control::Combo(c) => {
                let notches = self.wheel.notches(i, rows);
                if notches == 0 && c.can_step(rows > 0) {
                    return Event::Redraw;
                }
                let mut changed = false;
                for _ in 0..notches.abs() {
                    changed |= c.step(notches > 0);
                }
                return if changed { Event::Changed(self.items[i].id) } else { Event::None };
            }
            Control::ListBox { list, .. } if list.enabled => {
                let visible = listbox::layout(list, rect, &cm).visible;
                list.scroll(rows, visible)
            }
            Control::Tree(tv) => {
                let lay = treeview::layout_without_text(tv, rect, &cm);
                tv.scroll(rows as i64, &lay)
            }
            Control::IconList(l) => {
                let lay = icon_list_layout(l.flow, grows, rect, &cm);
                let notches = i64::from(self.wheel.notches(i, rows));
                l.scroll(notches, &lay) || (notches == 0 && l.can_scroll(rows > 0, &lay))
            }
            Control::Memo(memo) if memo.enabled => {
                let mut view = memo.view.get();
                let moved = memo.lay.get().is_some_and(|lay| view.scroll_lines(rows as i64, &lay));
                memo.view.set(view);
                moved
            }
            _ => false,
        };
        if !moved {
            return Event::None;
        }
        self.follow_row();
        Event::Redraw
    }

    /// A reader's Focus at (`x`, `y`): nothing is pressed, flipped or picked.
    pub fn focus_at(&mut self, x: i32, y: i32, text: &TextRenderer, px: u32) -> Event {
        let Some(i) = self.hit(x, y, text, px).map(|h| h.item) else {
            return Event::None;
        };
        if !self.items[i].focusable() || self.focus == Some(i) {
            return Event::None;
        }
        self.close_popups();
        self.set_focus(Some(i));
        Event::Redraw
    }

    /// A reader put the caret at byte `caret` of the field at (`x`, `y`), selecting from byte
    /// `anchor`: the field takes the keyboard.
    pub fn select_at(
        &mut self,
        (x, y): (i32, i32),
        (anchor, caret): (usize, usize),
        text: &TextRenderer,
        px: u32,
    ) -> Event {
        let moved = self.focus_at(x, y, text, px);
        let at = self.hit(x, y, text, px).map(|h| h.item);
        let Some(i) = at.filter(|_| self.focus == at) else {
            return moved;
        };
        let key = crate::textedit::EditKey::Select { anchor, caret };
        let edit = match &mut self.items[i].control {
            Control::Edit { edit, .. } => Some(edit),
            Control::Combo(c) => c.edit.as_mut(),
            Control::Memo(m) => {
                m.edit.edit_key(key);
                return Event::Redraw;
            }
            _ => None,
        };
        let Some(edit) = edit else {
            return moved;
        };
        edit.key(key);
        Event::Redraw
    }

    /// A reader asked to see row `row` of the list at (`x`, `y`): it scrolls in, nothing is picked.
    pub fn reveal(&mut self, x: i32, y: i32, row: usize, text: &TextRenderer, px: u32) -> Event {
        let Some(i) = self.hit(x, y, text, px).map(|h| h.item) else {
            return Event::None;
        };
        let cm = self.rendered.controls.get();
        let rect = self.at(&self.items[i]);
        let grows = self.items[i].grows;
        let moved = match &mut self.items[i].control {
            Control::ListBox { list, .. } => {
                let visible = listbox::layout(list, rect, &cm).visible;
                list.reveal(row, visible)
            }
            Control::Tree(tv) => {
                let lay = treeview::layout_without_text(tv, rect, &cm);
                tv.reveal(row, &lay)
            }
            Control::Combo(c) => c.reveal(row),
            Control::IconList(l) => l.reveal(row, &icon_list_layout(l.flow, grows, rect, &cm)),
            _ => false,
        };
        if moved { Event::Redraw } else { Event::None }
    }

    fn grab_bar(&mut self, i: usize, thumb: ThumbDrag) {
        if thumb.holding() || thumb.ticking() {
            self.drag = Some(Drag::Bar { item: i, thumb });
        }
    }

    /// Whether the arrow of a list or a memo is held, or a memo's sweep rests outside it: the host
    /// sends [`Form::tick`] until the release.
    pub fn ticking(&self) -> bool {
        match self.drag {
            Some(Drag::Bar { thumb, .. } | Drag::Memo { thumb, .. }) => thumb.ticking(),
            _ => self.sweep_past().is_some(),
        }
    }

    /// The memo whose sweep rests outside it, and where.
    fn sweep_past(&self) -> Option<(usize, (i32, i32))> {
        let (Some(Drag::Edit(i)), Some((x, y))) = (self.drag, self.point) else {
            return None;
        };
        let it = &self.items[i];
        let past = matches!(it.control, Control::Memo(_)) && !self.at(it).contains(x, y);
        past.then_some((i, (x, y)))
    }

    /// A host tick at `now`: a held arrow scrolls its control once it repeats, and a sweep outside
    /// a memo goes on by a step.
    pub fn tick(&mut self, now: Instant, text: &TextRenderer, px: u32) -> Event {
        if let Some((i, (x, y))) = self.sweep_past()
            && let Control::Memo(memo) = &self.items[i].control
        {
            let dialog = text.dialog(self.font);
            let (m, lay, view) = self.memo_at_1x(memo, self.at(&self.items[i]), dialog, px);
            let at = multiedit::in_full_rows(&m, &lay, x, y);
            let to = multiedit::drag_scroll(dialog, &m, &memo.edit, &lay, view, at.0, at.1);
            if let Some(to) = to {
                memo.view.set(self.memo_view_device(memo, to));
            }
            let over = self.hit(x, y, text, px);
            let ev = self.motion(x, y, over);
            return if to.is_some() { Event::Redraw } else { ev };
        }
        let lit = self.pointer.lit().and_then(|((_, l), how)| match l {
            Light::Bar(part) => Some(((Axis::Vertical, part), how)),
            Light::Across(part) => Some(((Axis::Horizontal, part), how)),
            _ => None,
        });
        let (item, thumb, span) = match &mut self.drag {
            Some(Drag::Bar { item, thumb }) => (*item, thumb, None),
            Some(Drag::Memo { item, thumb, span }) => (*item, thumb, Some(*span)),
            _ => return Event::None,
        };
        let Some((_, hit)) = thumb.tick(now, lit) else {
            return Event::None;
        };
        let line = match (&self.items[item].control, span) {
            (Control::Memo(memo), Some(span)) => {
                let to = span.step(self.memo_view_1x(memo), Press::of(hit));
                let to = self.memo_view_device(memo, to);
                let moved = memo.view.replace(to) != to;
                return if moved { Event::Redraw } else { Event::None };
            }
            // It steps a column, which the wheel takes a notch for.
            (Control::IconList(_), _) => WHEEL_ROWS,
            // On a closed list the wheel picks.
            (Control::Combo(c), _) if c.open.is_none() => {
                self.drag = None;
                return Event::None;
            }
            _ => 1,
        };
        let by = Press::of(hit).by(line.into(), 0) as i32;
        self.wheel(Some(Hit { item, part: Part::Body }), by)
    }

    /// A held push button, check box or radio acts only when released over it; everything else
    /// acted on the press.
    pub fn release(&mut self) -> Event {
        if let Some(Drag::Arrange(i)) = self.drag.take()
            && let Some(it) = self.items.get_mut(i)
            && let Control::Arrange(a) = &mut it.control
            && a.drop_held()
        {
            self.pointer.release();
            return Event::Changed(it.id);
        }
        let before = self.light_shown();
        let held = self.holds_button();
        match self.pointer.release() {
            Some((i, Light::Body)) if held => self.act(i),
            _ if held => Event::Redraw,
            _ => self.redraw_if(before),
        }
    }

    /// [`Form::release`] at (`x`, `y`): what the pointer rests on may have changed since it last
    /// moved, as the wheel scrolls the form.
    pub fn release_at(&mut self, x: i32, y: i32, text: &TextRenderer, px: u32) -> Event {
        if self.holds_button() {
            let over = self.hit(x, y, text, px);
            self.motion(x, y, over);
        }
        self.release()
    }

    /// Whether the pointer holds a control that acts on the release.
    pub(crate) fn holds_button(&self) -> bool {
        let held = self.held_item().and_then(|i| self.items.get(i));
        matches!(
            held.map(|it| &it.control),
            Some(
                Control::Button { .. }
                    | Control::Link { .. }
                    | Control::Check { .. }
                    | Control::Radio { .. }
            )
        )
    }

    /// A greyed control does nothing.
    fn act(&mut self, i: usize) -> Event {
        let id = self.items[i].id;
        if self.default_button() == Some(i) && self.retype_submit() {
            return Event::Redraw;
        }
        match &mut self.items[i].control {
            Control::Button { enabled: true, .. } | Control::Link { enabled: true, .. } => {
                Event::Pressed(id)
            }
            Control::Check { checked, enabled: true, mixed, .. } => {
                toggle_check(checked, mixed);
                Event::Changed(id)
            }
            Control::Radio { enabled: true, .. } => {
                // Picking the checked radio again changes nothing, as with the keys.
                Event::changed(id, self.pick_radio(i))
            }
            _ => Event::Redraw,
        }
    }
}

/// A field of a form that a press lands in, with the place in its text.
enum Field<'a> {
    Line(&'a mut crate::textedit::TextEdit, usize),
    Number(&'a mut updown::UpDown, usize),
    Lines(&'a mut multiedit::MultiEdit, multiedit::Pos),
}

pub(super) fn line_edit_mut(control: &mut Control) -> Option<&mut crate::textedit::TextEdit> {
    match control {
        Control::Edit { edit, .. } => Some(edit),
        Control::Combo(c) => c.edit.as_mut(),
        Control::UpDown(u) => u.open_edit_mut(),
        _ => None,
    }
}
