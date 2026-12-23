use crate::art::shield;
use crate::classic::widgets::{LINE_H, SHIELD_LEAD};
use crate::controls::combo;
use crate::controls::fit;
use crate::controls::iconlist;
use crate::controls::metrics::ControlMetrics;
use crate::controls::treeview;
use crate::controls::updown;
use crate::raster::{Canvas, Rect};
use crate::text::{Align, TextRenderer};
use crate::theme::TextUnits;

use super::item::Item;
use super::{CHECK, Control, Form, RADIO_ROW};

/// What an editable combo's field has room for, with the caret after it, whatever the controls
/// beside it ask for: its text scrolls, so its listed values do not count.
const EDITABLE_LEAST: &str = "000";

impl Form {
    /// Takes `cut` px at 100% off the height of item `id`, built `full` tall, and moves what is under
    /// it up with its edge; a smaller cut gives them back.
    pub(crate) fn cut_height(&mut self, id: &str, full: i32, cut: i32) {
        let Some((top, by)) = (self.item(id)).map(|it| (it.rect.y, cut - (full - it.rect.height)))
        else {
            return;
        };
        for it in &mut self.items {
            if it.id == id {
                it.rect.height -= by;
            } else if it.rect.y > top {
                it.rect.y -= by;
            }
        }
    }

    /// The rect item `it` is clipped to on the surface: the [`View`](super::View)'s, unless it is kept.
    pub(super) fn clip_of(&self, it: &Item) -> Option<Rect> {
        let v = self.view.filter(|v| !v.keep.contains(&it.id))?;
        let r = self.units().rect(v.rect);
        Some(Rect::new(
            r.x + self.origin.0,
            r.y + self.origin.1,
            r.width,
            r.height,
        ))
    }

    /// Where `it` draws and takes the pointer at the last draw's text size: its
    /// [`Form::flowed`] rect [`place`]d, then moved and widened for the text ([`Form::fit_text`]).
    pub(super) fn at(&self, it: &Item) -> Rect {
        let r = place(
            it,
            self.flowed(it),
            &self.controls(),
            self.units(),
            self.origin,
        );
        let fit = self.rendered.fit.borrow();
        // A copy of an item (a host's one-item form) is not one of `self.items` and keeps its rect.
        match self
            .items
            .iter()
            .position(|x| std::ptr::eq(x, it))
            .and_then(|i| fit.get(i))
        {
            Some(&(dx, dw)) => Rect {
                x: r.x + dx,
                width: r.width + dw,
                ..r
            },
            _ => r,
        }
    }

    /// Item `i`'s [`Form::flowed`] rect grown over the label drawn beside it, the item before it,
    /// unless the item starts so far right of its label that the [`View`](super::View) shows
    /// little of it beside the label's start.
    pub(crate) fn flowed_with_label(&self, i: usize) -> Rect {
        let r = self.flowed(&self.items[i]);
        let label = (i.checked_sub(1).map(|l| &self.items[l]))
            .filter(|l| matches!(&l.control, Control::Label { text, .. } if !text.is_empty()))
            .map(|l| self.flowed(l))
            .filter(|l| l.x < r.x && l.y < r.bottom() && r.y < l.bottom())
            .filter(|l| (self.view).is_none_or(|v| r.x - l.x <= v.rect.width * 3 / 4));
        label.map_or(r, |l| {
            let (x, y) = (l.x, l.y.min(r.y));
            Rect::new(x, y, r.right() - x, l.bottom().max(r.bottom()) - y)
        })
    }

    /// `it`'s 100% rect after the notes the last draw flowed ([`Form::lay_out_notes`]): such a
    /// note takes its lines' height, an item at or below its bottom moves by the change and an
    /// item around it grows or shrinks by as much. Items the [`View`](super::View) keeps stay.
    pub fn flowed(&self, it: &Item) -> Rect {
        let flow = self.rendered.flow.borrow();
        let mut r = it.rect;
        let Some(view) = self.view.filter(|_| !flow.is_empty()) else {
            return r;
        };
        if view.keep.contains(&it.id) {
            return r;
        }
        for &(k, grow) in flow.iter() {
            let Some(note) = self.items.get(k) else {
                continue;
            };
            let n = note.rect;
            if std::ptr::eq(note, it) {
                r.height += grow;
            } else if it.rect.y >= n.bottom() {
                r.y += grow;
            } else if it.rect.y <= n.y
                && it.rect.x <= n.x
                && it.rect.right() >= n.right()
                && it.rect.bottom() >= n.bottom()
            {
                r.height += grow;
            }
        }
        r
    }

    /// Note `it`'s line `k` as its top and bottom under the note's top, in px grown by `u`: at its
    /// own height ([`Item::tops`]), else [`LINE_H`] under the line before.
    pub fn note_line(&self, it: &Item, k: usize, u: TextUnits) -> (i32, i32) {
        let y0 = self.flowed(it).y;
        match it.tops.as_ref().and_then(|t| t.get(k)) {
            Some(&t) => (
                u.len(y0 + t) - u.len(y0),
                u.len(y0 + t + LINE_H) - u.len(y0),
            ),
            None => (u.len(k as i32 * LINE_H), u.len((k as i32 + 1) * LINE_H)),
        }
    }

    /// The 100% rect, where the form has it now, of the part of the focused control the
    /// keyboard rests on: a tree's selected row while it shows in the tree, else the control's
    /// [`Form::flowed`] rect. None with no control focused.
    pub fn focus_part(&self) -> Option<Rect> {
        let it = self.items.get(self.focus?)?;
        let row = self.shown_row(it).map(|r| self.units().covering(r));
        Some(row.unwrap_or_else(|| self.flowed(it)))
    }

    /// [`Form::focus_part`] in px at the last draw's text size: a tree's row as it draws, else
    /// the flowed rect grown.
    pub fn focus_part_px(&self) -> Option<Rect> {
        let it = self.items.get(self.focus?)?;
        Some((self.shown_row(it)).unwrap_or_else(|| self.units().rect(self.flowed(it))))
    }

    /// Tree `it`'s selected row in px, the origin taken off, while it shows in the tree.
    fn shown_row(&self, it: &Item) -> Option<Rect> {
        let Control::Tree(tv) = &it.control else {
            return None;
        };
        let lay = treeview::layout_without_text(tv, self.at(it), &self.controls());
        let k = (tv.selected_row(&tv.visible()))
            .and_then(|i| i.checked_sub(tv.top))
            .filter(|&k| k < lay.rows)?;
        let (b, (ox, oy)) = (lay.body, self.origin);
        let y = b.y + k as i32 * lay.row_h - oy;
        Some(Rect::new(b.x - ox, y, b.width, lay.row_h))
    }

    /// Scrolls the focused tree's rows so its selected row is the first shown
    /// ([`TreeView::lift`](treeview::TreeView::lift)). True when they moved.
    pub fn lift_focus_part(&mut self) -> bool {
        let Some(i) = self.focus else {
            return false;
        };
        let Control::Tree(tv) = &mut self.items[i].control else {
            return false;
        };
        (tv.selected_row(&tv.visible())).is_some_and(|row| tv.lift(row))
    }

    /// Lay the notes out at the last draw's text size, scale `s` and font size `px`: in a form
    /// with a [`View`](super::View), which scrolls through what it does not show, a note whose
    /// lines rewrap to more than its rect holds grows, and one that [`shrinks`](Item::shrinks)
    /// takes only the rows it draws ([`Form::flowed`]). An item built shorter than its
    /// [`least_height`](Item::least_height) grows to it, a note to the taller of the two.
    /// An item that draws below its grown rect at the text size records how far, for
    /// [`Form::ink_below`]. [`draw`](fn@super::draw) does this itself.
    pub fn lay_out_notes(&self, text: &TextRenderer, s: i32, px: u32) {
        self.rendered.flow.borrow_mut().clear();
        self.rendered.ink.borrow_mut().clear();
        if self.view.is_none() {
            return;
        }
        let text = text.dialog(self.font);
        let flow = self
            .items
            .iter()
            .enumerate()
            .filter_map(|(i, it)| {
                let note = match &it.control {
                    Control::Lines(lines) | Control::GreyedLines(lines) => {
                        let width = self.at(it).width * s;
                        let text = item_text(text, it);
                        let rows = shown_note(text, it, lines, width, px).len() as i32;
                        Some(rows * LINE_H - it.rect.height).filter(|&g| g > 0 || it.shrinks)
                    }
                    _ => None,
                };
                let least = it.least_h - it.rect.height;
                let grow = note.map_or(least, |g| g.max(least));
                (grow > 0 || (grow < 0 && note.is_some())).then_some((i, grow))
            })
            .collect();
        *self.rendered.flow.borrow_mut() = flow;
        let cm = self.controls();
        let ink = (self.items.iter().enumerate())
            .filter_map(|(i, it)| {
                let below = self.drawn_below(it, text, &cm, s, px);
                (below > 0).then_some((i, below))
            })
            .collect();
        *self.rendered.ink.borrow_mut() = ink;
    }

    /// How far below item `i`'s grown rect it drew at the last draw, in logical px: a label's line
    /// and ink, a check box's or radio's label ink and focus ring. 0 for an item that stays inside,
    /// and in a form without a [`View`](super::View).
    pub fn ink_below(&self, i: usize) -> i32 {
        let ink = self.rendered.ink.borrow();
        ink.iter()
            .find(|&&(k, _)| k == i)
            .map_or(0, |&(_, below)| below)
    }

    /// How many logical px below its grown rect item `it` draws through `text` at device size `px`
    /// at scale `s`: a label's line, its descent included, or its ink below the baseline where
    /// that reaches lower (none for an empty label), and a check box's or radio's lowest ink row,
    /// on the baseline [`draw`](fn@super::draw) lays it on, and focus ring.
    fn drawn_below(
        &self,
        it: &Item,
        text: &TextRenderer,
        cm: &ControlMetrics,
        s: i32,
        px: u32,
    ) -> i32 {
        let placed = self.at(it).scaled(s);
        let choice = |r: Rect, line: &str| {
            let (r, plain) = (r.scaled(s), crate::text::split_mnemonic(line).0);
            let text = text.lang_of(line);
            (text.baseline(r, false, px))
                .map_or(r.bottom(), |b| b + text.ink_below(&plain, false, px))
                .max(r.bottom())
        };
        let bottom = match &it.control {
            Control::Label { text: label, .. } if label.trim().is_empty() => return 0,
            Control::Label { text: label, .. } => {
                let text = item_text(text, it);
                let line = text.line_box(placed, false, px).bottom();
                (text.baseline(placed, false, px))
                    .map_or(line, |b| line.max(b + text.ink_below(label, false, px)))
            }
            Control::Radio { label, .. } => choice(radio_label_rect(self.at(it), cm, 0), label),
            Control::Check { label, .. } => {
                let n = label.split('\n').count();
                (label.split('\n').enumerate())
                    .map(|(k, line)| choice(check_label_rect(self.at(it), k, n, cm, 0), line))
                    .max()
                    .unwrap_or(placed.bottom())
            }
            _ => return 0,
        };
        (bottom - placed.bottom() + s - 1).max(0) / s
    }

    /// Per item, whether the [`View`](super::View) keeps it in place (empty without one), and
    /// the view's right edge as [`Form::clip_of`] places it.
    fn kept(&self) -> (Vec<bool>, Option<i32>) {
        let Some(v) = self.view else {
            return (Vec::new(), None);
        };
        let kept = self.items.iter().map(|it| v.keep.contains(&it.id));
        let right = self.units().rect(v.rect).right() + self.origin.0;
        (kept.collect(), Some(right))
    }

    /// The rects every item takes as built, before [`Form::fit_text`] moves them and notes
    /// flow, with what each holds for the fit: text drawn at `px` on a paint at scale `s`, in
    /// 1x px.
    fn fit_input(&self, text: &TextRenderer, px: u32, s: i32) -> (Vec<Rect>, Vec<fit::Kind>) {
        let (cm, u) = (self.controls(), self.units());
        // A glyph run drawn at `s` times the 1x size can ink wider than `s` times its 1x width:
        // the 1x need holds both.
        let ink_in = |text: &TextRenderer, plain: &str| {
            let one = text.ink_width(plain, false, px / s as u32);
            match s {
                1 => one,
                _ => one.max((text.ink_width(plain, false, px) + s - 1) / s),
            }
        };
        let ink = |plain: &str| ink_in(text, plain);
        let measure = |t: &str| ink(&crate::text::split_mnemonic(t).0);
        let measure_label =
            |it: &Item, t: &str| ink_in(item_text(text, it), &crate::text::split_mnemonic(t).0);
        // A first glyph that hooks left of the pen keeps its ink only in a rect that holds it.
        let lead = |it: &Item, t: &str| {
            let (text, plain) = (item_text(text, it), crate::text::split_mnemonic(t).0);
            let one = text.ink_before(&plain, false, px / s as u32);
            match s {
                1 => one,
                _ => one.max((text.ink_before(&plain, false, px) + s - 1) / s),
            }
        };
        self.items
            .iter()
            .map(|it| {
                let r = place(it, it.rect, &cm, u, self.origin);
                let kind = match &it.control {
                    Control::Label {
                        text,
                        align: Align::Left,
                        ..
                    } => fit::Kind::Text {
                        need: measure_label(it, text) + lead(it, text),
                    },
                    Control::Link { label, .. } => fit::Kind::Text {
                        need: ink(label) + i32::from(it.shield) * SHIELD_LEAD,
                    },
                    Control::Label {
                        text,
                        align: Align::Right,
                        ..
                    } => fit::Kind::TextRight {
                        need: measure_label(it, text),
                    },
                    Control::Combo(c) if c.edit.is_some() => {
                        let inset = r.width - combo::layout(c, r, &cm).text.width;
                        // An edit scrolls by its text's advances, which end past the ink.
                        let advance = |px| text.measure(EDITABLE_LEAST, false, px);
                        let digits = advance(px / s as u32).max((advance(px) + s - 1) / s);
                        fit::Kind::Stretch {
                            need: digits + 1 + inset,
                        }
                    }
                    Control::Combo(c) if c.elide => fit::Kind::Stretch { need: 0 },
                    Control::Combo(c) => {
                        let inset = r.width - combo::layout(c, r, &cm).text.width;
                        let widest = c.items.iter().map(|i| measure(&i.text)).max();
                        fit::Kind::Stretch {
                            need: widest.map_or(0, |w| w + inset),
                        }
                    }
                    Control::UpDown(ud) if ud.buddy => {
                        let edit = updown::layout_for(ud, r, &cm, u).edit;
                        let widest = [ud.min, ud.max].map(|v| measure(&v.to_string()));
                        fit::Kind::Stretch {
                            need: widest.into_iter().max().unwrap_or(0) + r.width - edit.width,
                        }
                    }
                    Control::Edit { .. }
                    | Control::HotKey(_)
                    | Control::ListBox { .. }
                    | Control::Tree(_)
                    | Control::TrackBar(_)
                    | Control::Memo(_) => fit::Kind::Stretch { need: 0 },
                    Control::Button { label, .. } if !it.nav_back => fit::Kind::Button {
                        need: measure(label)
                            + 2 * fit::BUTTON_PAD
                            + i32::from(it.shield) * SHIELD_LEAD,
                    },
                    Control::Group { .. } => fit::Kind::Group,
                    Control::GroupTitle(_)
                    | Control::Blank
                    | Control::Separator
                    | Control::Rule => fit::Kind::Apart,
                    _ => fit::Kind::Fixed,
                };
                (r, kind)
            })
            .unzip()
    }

    /// Lays the form out for the text `text` sets at `px` on a paint at scale `s`: a label or a
    /// combo's value wider than its rect, or a label nearer the next control than the gap, takes
    /// the room right of it, moving the column after it when there is too little ([`fit::fit`]). Run by `draw` after [`Form::drawn_with`] and
    /// before [`Form::lay_out_notes`], which rewraps the notes at the widths the fit leaves.
    pub(super) fn fit_text(&self, text: &TextRenderer, px: u32, s: i32) {
        let text = text.dialog(self.font);
        let (rects, kinds) = self.fit_input(text, px, s.max(1));
        let mut deltas = self.rendered.fit.borrow_mut();
        deltas.clear();
        let u = self.units();
        let (kept, view_right) = self.kept();
        let scroll = fit::Scroll {
            kept: &kept,
            view_right,
        };
        let out = fit::fit(&rects, &kinds, scroll, u.len(fit::GAP), u.len(fit::PAD));
        if out == rects {
            return;
        }
        deltas.extend(
            rects
                .iter()
                .zip(&out)
                .map(|(a, b)| (b.x - a.x, b.width - a.width)),
        );
    }

    /// Keeps the width each combo's open list takes at the text `text` sets at `px` on a paint at
    /// scale `s`, and `c`'s logical rect, for [`Form::combo_layout`]. Run by `draw`, closed combos
    /// too: a host asks for a hosted list's [`Spot`](crate::controls::hosted::Spot) as it opens,
    /// before the next draw. A combo whose rows, text and scale are unchanged keeps its width.
    pub(super) fn measure_lists(&self, c: &Canvas, text: &TextRenderer, px: u32, s: i32) {
        let text = text.dialog(self.font);
        let cm = self.controls();
        let mut need = self.rendered.list_need.borrow_mut();
        need.resize(self.items.len(), None);
        for (it, kept) in self.items.iter().zip(need.iter_mut()) {
            let Control::Combo(cb) = &it.control else {
                *kept = None;
                continue;
            };
            let row_h = cb.row_h(&cm);
            let key = list_key(cb, row_h, px, s);
            if kept.is_none_or(|(k, _)| k != key) {
                *kept = Some((key, combo::rows_need(cb, row_h, text, px, s)));
            }
        }
        let b = c.bounds();
        let s = s.max(1);
        self.rendered
            .bounds
            .set(Rect::new(0, 0, b.width / s, b.height / s));
    }

    /// Combo item `i`'s layout in `field`, its open list widened to its longest row as far as the
    /// last draw's canvas allows. Draw, hit, access and a hosted list all lay the list out here.
    pub(super) fn combo_layout(&self, i: usize, cb: &combo::Combo, field: Rect) -> combo::Layout {
        let mut lay = combo::layout(cb, field, &self.controls());
        let need = self
            .rendered
            .list_need
            .borrow()
            .get(i)
            .copied()
            .flatten()
            .map_or(0, |(_, need)| need);
        let mut bounds = self.rendered.bounds.get();
        if bounds.is_empty() {
            return lay;
        }
        // A hosted list widens inside the host's room, else from where the host put it.
        if cb.list_at.is_some() {
            match self.rendered.room.get() {
                Some(room) => bounds = room,
                None => bounds.x = lay.list.x,
            }
        }
        combo::widen_within_to(&mut lay, need, bounds);
        lay
    }

    /// The items whose text `text` at `px` does not fit once [`Form::fit_text`] and
    /// [`Form::lay_out_notes`] have laid them out at 1x, with how many px it runs over: a label
    /// or a combo's widest value wider than its rect, a label ending nearer the next control on
    /// its row than [`fit::GAP`], a check box's or radio's label running into the next control
    /// on its row or past its group box, and a note that wraps to more rows than it was built
    /// with, even where it flows and pushes the page down, or keeps a line wider than its rect.
    pub fn overflows(&self, text: &TextRenderer, px: u32) -> Vec<(&'static str, i32)> {
        self.fit_text(text, px, 1);
        self.lay_out_notes(text, 1, px);
        let text = text.dialog(self.font);
        let (cm, u) = (self.controls(), self.units());
        let measure =
            |t: &TextRenderer, s: &str| t.ink_width(&crate::text::split_mnemonic(s).0, false, px);
        let lead =
            |t: &TextRenderer, s: &str| t.ink_before(&crate::text::split_mnemonic(s).0, false, px);
        let room = self.choice_room(text, px);
        let (rects, kinds) = (&room.rects, &room.kinds);
        let gap = u.len(fit::GAP);
        let mut over = Vec::new();
        for (i, it) in self.items.iter().enumerate() {
            let r = rects[i];
            let by = match (&it.control, kinds[i]) {
                (Control::Label { text: label, .. }, fit::Kind::Text { .. }) => {
                    let t = item_text(text, it);
                    let need = measure(t, label) + lead(t, label);
                    let gap =
                        fit::next_x(rects, kinds, room.scroll(), i).map(|x| r.x + need + gap - x);
                    gap.map_or(need - r.width, |g| g.max(need - r.width))
                }
                (Control::Label { text: label, .. }, _) => {
                    measure(item_text(text, it), label) - r.width
                }
                (Control::Link { label, .. }, _) => {
                    text.ink_width(label, false, px) + i32::from(it.shield) * SHIELD_LEAD - r.width
                }
                (Control::Combo(_), fit::Kind::Stretch { need }) => need - r.width,
                (Control::Check { label, .. }, _) => {
                    let n = label.split('\n').count();
                    let text = text.lang_of(label);
                    let over = |(k, l): (usize, &str)| {
                        let lr = check_label_rect(r, k, n, &cm, measure(text, l));
                        lr.right() + lead(text, l) - room.edge(i, lr.x, self.clip_of(it))
                    };
                    label.split('\n').enumerate().map(over).max().unwrap_or(0)
                }
                (Control::Radio { label, .. }, _) => {
                    let lr = radio_label_rect(r, &cm, measure(text, label));
                    lr.right() + lead(text, label) - room.edge(i, lr.x, self.clip_of(it))
                }
                (Control::Lines(lines) | Control::GreyedLines(lines), _) => {
                    let text = item_text(text, it);
                    let shown = shown_note(text, it, lines, r.width, px);
                    let room = (it.rect.height / LINE_H) as usize;
                    let rows = u.len(shown.len().saturating_sub(room) as i32 * LINE_H);
                    let widest = shown.iter().map(|l| text.measure(l, false, px)).max();
                    rows.max(widest.unwrap_or(0) - r.width)
                }
                _ => 0,
            };
            if by > 0 {
                over.push((it.id, by));
            }
        }
        over
    }

    /// The laid-out rects a check box's or radio's label runs in, for text `text` at `px`
    /// ([`Form::fit_text`] has run).
    pub(super) fn choice_room(&self, text: &TextRenderer, px: u32) -> ChoiceRoom {
        let (_, kinds) = self.fit_input(text, px, 1);
        let wide = |it: &Item| match it.control {
            Control::Check { .. } => it.rect.width > CHECK,
            Control::Radio { .. } => it.rect.width > RADIO_ROW,
            _ => false,
        };
        let (kept, view_right) = self.kept();
        ChoiceRoom {
            rects: self.items.iter().map(|it| self.at(it)).collect(),
            wide: self.items.iter().map(wide).collect(),
            kinds,
            kept,
            view_right,
            pad: self.units().len(2),
        }
    }

    /// How the pointer and the reader measure check box and radio labels for `text` at logical
    /// `px`: at the last draw's scale, in a [`Form::choice_room`] made into `room` on first use.
    pub(super) fn choice_text<'a>(
        &self,
        text: &'a TextRenderer,
        px: u32,
        room: &'a std::cell::OnceCell<ChoiceRoom>,
    ) -> ChoiceText<'a> {
        let s = self.rendered.scale.get().max(1);
        let px = px * s as u32;
        ChoiceText {
            text,
            px,
            s,
            room: Some(room.get_or_init(|| self.choice_room(text, px))),
        }
    }

    /// The rect item `id` was last drawn in, on the surface: its rect grown with the text and
    /// moved to the form's origin and by its indent. For a host that draws over an item.
    pub fn rect(&self, id: &str) -> Option<Rect> {
        self.item(id).map(|it| self.at(it))
    }

    /// The lines note `id` draws in `width` px at `px` through `text`: a host laying out what sits
    /// under a note that rewraps asks this.
    pub fn note_rows(&self, id: &str, text: &TextRenderer, width: i32, px: u32) -> Option<usize> {
        let it = self.item(id)?;
        let (Control::Lines(lines) | Control::GreyedLines(lines)) = &it.control else {
            return None;
        };
        let text = item_text(text.dialog(self.font), it);
        Some(shown_note(text, it, lines, width, px).len())
    }

    /// The layout icon list `id` was last drawn with.
    pub(crate) fn icon_list_layout(&self, id: &str) -> Option<iconlist::Layout> {
        let it = self.item(id)?;
        let Control::IconList(l) = &it.control else {
            return None;
        };
        Some(icon_list_layout(
            l.flow,
            it.grows,
            self.at(it),
            &self.controls(),
        ))
    }
}

/// An icon list's layout in `r`, its cells grown with the text when its item [`Item::grows`].
pub(super) fn icon_list_layout(
    flow: iconlist::Flow,
    grows: bool,
    r: Rect,
    cm: &ControlMetrics,
) -> iconlist::Layout {
    let u = if grows { cm.text } else { TextUnits::ONE };
    iconlist::layout_grown(flow, r, cm, u)
}

/// Where `it` draws and takes the pointer, on the surface: its 100% `rect` grown by `u` and moved
/// to `origin`, then by its [`Indent`]. Pictures and controls with fixed art keep their size and
/// only move; a separator and a rule keep their thickness, and an icon list, whose rows of fixed
/// icons fill its height, keeps its height but for its grown scrollbar (a grid of fixed icons
/// keeps its size). Indents keep their px, but one past a check box steps past the box grown
/// with the text. A shielded link is at least as tall as its shield.
pub(super) fn place(
    it: &Item,
    rect: Rect,
    cm: &ControlMetrics,
    u: TextUnits,
    origin: (i32, i32),
) -> Rect {
    let r = match it.control {
        Control::Picture { frame, .. } if it.grows => {
            let f = 2 * frame;
            Rect {
                width: u.len(rect.width - f) + f,
                height: u.len(rect.height - f) + f,
                ..u.at(rect)
            }
        }
        Control::Picture { .. }
        | Control::Monitor(_)
        | Control::Spectrum
        | Control::Pie { .. }
        | Control::PieKey(_) => u.at(rect),
        Control::IconList(ref l) => match l.flow {
            iconlist::Flow::Grid { icon } if it.grows => Rect {
                width: iconlist::grid_grown(rect.width, icon, u),
                height: iconlist::grid_grown(rect.height, icon, u),
                ..u.rect(rect)
            },
            iconlist::Flow::Grid { .. } => u.at(rect),
            iconlist::Flow::Columns if it.grows => Rect {
                height: iconlist::grown_height(rect.height, u, cm.scroll_growth()),
                ..u.rect(rect)
            },
            iconlist::Flow::Columns => Rect {
                height: rect.height + cm.scroll_growth(),
                ..u.rect(rect)
            },
        },
        Control::Separator => Rect {
            height: rect.height,
            ..u.rect(rect)
        },
        Control::Rule if rect.width <= rect.height => Rect {
            width: rect.width,
            ..u.rect(rect)
        },
        Control::Rule => Rect {
            height: rect.height,
            ..u.rect(rect)
        },
        Control::Link { .. } if it.shield => {
            let r = u.rect(rect);
            Rect {
                height: r.height.max(shield::H),
                ..r
            }
        }
        _ => u.rect(rect),
    };
    let placed = it.placed(cm);
    Rect {
        x: r.x + placed.x - it.rect.x + origin.0,
        y: r.y + placed.y - it.rect.y + origin.1,
        width: r.width + placed.width - it.rect.width,
        ..r
    }
}

/// The lines a note draws in `width` device px at `px` through `text`, the note's
/// [`item_text`]: its own, or its text rewrapped to the width when a line is wider.
pub(super) fn note_lines<'a>(
    text: &TextRenderer,
    lines: &'a [String],
    width: i32,
    px: u32,
) -> std::borrow::Cow<'a, [String]> {
    if lines.iter().all(|l| text.measure(l, false, px) <= width) {
        lines.into()
    } else {
        let lines = crate::text::wrap(text, &lines.join(" "), width, px);
        lines.into_iter().map(|l| l.text.into_owned()).collect()
    }
}

/// The lines note `it`, holding `lines`, draws in `width` device px at `px`: [`note_lines`] of
/// its own text, or of its [`Item::short`] wording when its own needs more rows than its rect.
pub(super) fn shown_note<'a>(
    text: &TextRenderer,
    it: &'a Item,
    lines: &'a [String],
    width: i32,
    px: u32,
) -> std::borrow::Cow<'a, [String]> {
    let own = note_lines(text, lines, width, px);
    match &it.short {
        Some(short) if own.len() as i32 * LINE_H > it.rect.height => {
            note_lines(text, std::slice::from_ref(short), width, px)
        }
        _ => own,
    }
}

/// `text` measuring and drawing label or note `it`: in its [`Item::lang`] when set, else a label
/// in its own text's language and a note in its first kana's or Hangul's, every line alike.
pub(super) fn item_text<'r>(text: &'r TextRenderer, it: &Item) -> &'r TextRenderer {
    match (&it.control, it.lang) {
        (_, Some(lang)) => text.pinned(Some(lang)),
        (Control::Label { text: label, .. }, None) => text.lang_of(label),
        (Control::Lines(lines) | Control::GreyedLines(lines), None) => {
            text.pinned(lines.iter().find_map(|l| text.lang_for(l)))
        }
        _ => text,
    }
}

/// How far down its placed rect a check box's or radio's glyph sits beyond where it does at
/// 100%: half the row's growth, so the glyph stays centred on its label's line. A glyph grown
/// with the text ([`grown_dy`]) rises by half its own growth.
pub(super) fn glyph_dy(it: &Item, placed: Rect) -> i32 {
    (placed.height - it.rect.height) / 2
}

/// Half of what a glyph `side` px at `cm`'s text grew by past its 100% size.
fn grown_dy(side: i32, cm: &ControlMetrics) -> i32 {
    cm.glyph_growth(side) / 2
}

pub(super) fn check_box(r: Rect, cm: &ControlMetrics, dy: i32) -> Rect {
    let y = r.y + dy - grown_dy(cm.check, cm);
    Rect::new(r.x, y, cm.check, cm.check)
}

/// Line `line` of a check box label of `lines` lines (split at `\n`), `w` wide and as tall as
/// the item rect: the first `cm.check_label` right of the item rect's left edge, the rest one
/// text line apart under it at `cm.check_wrap`. A label of more than one line sits
/// `cm.check_wrap_dy` lower.
pub(super) fn check_label_rect(
    r: Rect,
    line: usize,
    lines: usize,
    cm: &ControlMetrics,
    w: i32,
) -> Rect {
    let dy = if lines > 1 { cm.check_wrap_dy } else { 0 };
    let x = if line == 0 {
        cm.check_label
    } else {
        cm.check_wrap
    };
    let y = r.y + dy + line as i32 * cm.text.len(LINE_H);
    Rect::new(r.x + x, y, w, r.height)
}

/// What check box label `label`'s lines cover, a line starting at x `from` `w(from, line)` wide.
pub(super) fn check_label_area(
    r: Rect,
    label: &str,
    cm: &ControlMetrics,
    w: impl Fn(i32, &str) -> i32,
) -> Rect {
    let n = label.split('\n').count();
    let line = |k: usize, l: &str| {
        let lr = check_label_rect(r, k, n, cm, 0);
        Rect::new(lr.x, lr.y, w(lr.x, l), lr.height)
    };
    let mut lines = label.split('\n').enumerate();
    let start = lines
        .next()
        .map_or(check_label_rect(r, 0, n, cm, 0), |(k, l)| line(k, l));
    lines.fold(start, |area, (k, l)| area.union(&line(k, l)))
}

/// A radio button's circle: `cm.radio` px square at its item rect's top,
/// `cm.radio_x` right of its left edge.
pub(super) fn radio_box(r: Rect, cm: &ControlMetrics, dy: i32) -> Rect {
    let y = r.y + dy - grown_dy(cm.radio, cm);
    Rect::new(r.x + cm.radio_x, y, cm.radio, cm.radio)
}

/// A radio button's label: `cm.radio_label` right of its item rect's left
/// edge, `w` wide, as tall as the item rect or the circle, whichever is
/// taller, so a 13 px circle's label sits on the same row as a check box's.
/// Grown text gets at least a grown line.
pub(super) fn radio_label_rect(r: Rect, cm: &ControlMetrics, w: i32) -> Rect {
    let line = if cm.text.is_one() {
        0
    } else {
        cm.text.len(LINE_H)
    };
    Rect::new(
        r.x + cm.radio_label,
        r.y,
        w,
        r.height.max(cm.radio).max(line),
    )
}

/// How check box and radio labels measure for the pointer, the reader and the label tip, as
/// drawing measures them: at device text size `px` on a scale `s` canvas, and cut where drawing
/// cuts them ([`ChoiceRoom::cut`]).
pub(super) struct ChoiceText<'a> {
    pub text: &'a TextRenderer,
    pub px: u32,
    pub s: i32,
    pub room: Option<&'a ChoiceRoom>,
}

impl ChoiceText<'_> {
    /// The logical px item `i`'s label line `line` starting at `from` covers: its text and 2 px
    /// past its end for the focus ring, up to where drawing cuts it.
    fn width(&self, i: usize, from: i32, line: &str) -> i32 {
        let s = self.s.max(1);
        let plain = crate::text::split_mnemonic(line).0;
        let w = (self.text.measure(&plain, false, self.px) + s - 1) / s + 2;
        let cut = self.room.and_then(|r| r.cut(i, from));
        cut.map_or(w, |c| w.min((c - from).max(0)))
    }
}

/// Check box `it`, item `i`, placed at `r`: its box and what its label lines cover
/// ([`ChoiceText::width`]). The pointer and a reader's node take [`choice_area`].
pub(super) fn check_parts(
    it: &Item,
    i: usize,
    r: Rect,
    label: &str,
    cm: &ControlMetrics,
    m: &ChoiceText,
) -> [Rect; 2] {
    [
        check_box(r, cm, glyph_dy(it, r)),
        check_label_area(r, label, cm, |from, l| m.width(i, from, l)),
    ]
}

/// Radio `it`, item `i`, placed at `r`: its circle and label, as [`check_parts`].
pub(super) fn radio_parts(
    it: &Item,
    i: usize,
    r: Rect,
    label: &str,
    cm: &ControlMetrics,
    m: &ChoiceText,
) -> [Rect; 2] {
    let lr = radio_label_rect(r, cm, 0);
    [
        radio_box(r, cm, glyph_dy(it, r)),
        Rect::new(lr.x, lr.y, m.width(i, lr.x, label), lr.height),
    ]
}

/// The smallest rect holding a check box's or radio's [`check_parts`] or [`radio_parts`]: the
/// mark, the label and the gap between them, nothing past the label's end.
pub(super) fn choice_area([mark, label]: [Rect; 2]) -> Rect {
    mark.join(&label)
}

/// The rects and fit kinds a check box's or radio's label is bounded by, as laid out.
pub(super) struct ChoiceRoom {
    rects: Vec<Rect>,
    /// Built wider than its box at 100%: a grown box-sized rect is no edge for its label.
    wide: Vec<bool>,
    kinds: Vec<fit::Kind>,
    /// Kept in place by the [`View`](super::View).
    kept: Vec<bool>,
    view_right: Option<i32>,
    /// Kept inside a group box's frame.
    pad: i32,
}

impl ChoiceRoom {
    fn scroll(&self) -> fit::Scroll<'_> {
        fit::Scroll {
            kept: &self.kept,
            view_right: self.view_right,
        }
    }

    /// Where item `i`'s label starting at `from` may run to for [`Form::overflows`]: where
    /// drawing cuts it ([`ChoiceRoom::cut`], the view `clip`), else the form's right edge.
    fn edge(&self, i: usize, from: i32, clip: Option<Rect>) -> i32 {
        let form = fit::limit(&self.rects, &self.kinds, self.scroll(), i, from, self.pad);
        let drawn = self.cut(i, from).into_iter().chain(clip.map(|v| v.right()));
        drawn.fold(form, i32::min)
    }

    /// Where item `i`'s label starting at `from` is cut: the next control on its row, its group
    /// box's frame, or the item's own right edge when it was built wider than the box.
    fn cut(&self, i: usize, from: i32) -> Option<i32> {
        let own = Some(self.rects[i].right()).filter(|&r| self.wide[i] && r > from);
        let stop = fit::stop(&self.rects, &self.kinds, self.scroll(), i, from, self.pad);
        stop.into_iter().chain(own).min()
    }
}

/// The device px item `i`'s check box or radio label starting at `from` (logical px) has before
/// [`ChoiceRoom::cut`] or the edge of the window or clip `clip`.
pub(super) fn choice_label_room(
    room: Option<&ChoiceRoom>,
    i: usize,
    from: i32,
    clip: Option<Rect>,
    c: &Canvas,
    s: i32,
) -> i32 {
    let shown = clip.map_or(c.bounds(), |v| v.scaled(s).intersect(&c.bounds()));
    let cut = room
        .and_then(|r| r.cut(i, from))
        .map_or(i32::MAX, |x| x * s);
    cut.min(shown.right()) - from * s
}

/// What [`combo::rows_need`] measures `cb`'s rows from.
fn list_key(cb: &combo::Combo, row_h: i32, px: u32, s: i32) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = rustc_hash::FxHasher::default();
    (row_h, px, s).hash(&mut h);
    for it in &cb.items {
        (&it.text, it.indent, it.icon.is_some(), it.swatch.is_some()).hash(&mut h);
    }
    h.finish()
}
