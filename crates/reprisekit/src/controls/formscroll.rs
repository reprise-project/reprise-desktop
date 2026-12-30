//! A fixed form in a client smaller than it. Its layout gives up what it can; past that its `keep`
//! items (the buttons) keep to the client's bottom-right corner and the rest scrolls in a
//! [`ScrollView`] above them. A kept round Back button stays where it was laid. Its `head` items (a
//! prompt saying who asks) show whenever it is fitted, with the focused control under them as far
//! as the view holds both. A [`FormScroll::whole_box`] keeps nothing: its buttons scroll in below
//! its text, by a view at most for each key, and a key presses none but the default before it has
//! shown for a while.

use std::time::Instant;

use crate::access::{Tree, accesskit::NodeId};
use crate::classic::widgets::LINE_H;
use crate::controls::form::{CONSENT_ARM, Control, Form, Item, View};
use crate::controls::metrics::ControlMetrics;
use crate::controls::navbuttons;
use crate::controls::scrollview::{self, Frame, HANG, Moved, ScrollView};
use crate::look::Paint;
use crate::raster::{Canvas, Rect};
use crate::text::TextRenderer;
use crate::theme::TextUnits;

/// At 100%, above the buttons' row.
const BAND_GAP: i32 = 7;

/// Lays a form out for a client at 100% text from the rects it was built with, as it runs again on
/// a laid form. Gives up what it can and returns the size the form then takes.
pub type Lay = fn(&mut Form, (i32, i32)) -> (i32, i32);

#[derive(Clone, Debug)]
pub struct FormScroll {
    keep: &'static [&'static str],
    head: &'static [&'static str],
    /// See [`FormScroll::notes`].
    notes: (&'static str, &'static [&'static str]),
    lay: Lay,
    /// Where the view starts down the client, and how far above the kept items' row it ends,
    /// at 100%; `orb_top` stands for `top` while Back is the round Back button.
    top: i32,
    orb_top: Option<i32>,
    gap: i32,
    /// How far the kept items moved from where `lay` put them, at 100%.
    pinned: (i32, i32),
    /// In px at the form's text size.
    client: (i32, i32),
    /// What the form was last fitted at; the `bool` is whether its look had the round Back button.
    fitted: Option<(TextUnits, ControlMetrics, bool)>,
    /// A press moved the focus: its release scrolls it into view.
    reveal_on_release: bool,
    /// When a [`FormScroll::whole_box`] last scrolled.
    moved_at: Option<Instant>,
    scroll: ScrollView,
}

/// The items' rects already tell how far a form is scrolled, and a [`Lay`] does not compare.
impl PartialEq for FormScroll {
    fn eq(&self, _: &FormScroll) -> bool {
        true
    }
}

impl FormScroll {
    pub fn new(keep: &'static [&'static str], lay: Lay) -> FormScroll {
        FormScroll {
            keep,
            head: &[],
            notes: ("", &[]),
            lay,
            top: 0,
            orb_top: None,
            gap: BAND_GAP,
            pinned: (0, 0),
            client: (0, 0),
            fitted: None,
            reveal_on_release: false,
            moved_at: None,
            scroll: ScrollView::default(),
        }
    }

    /// For a box read whole before it is answered, its buttons on its [`Form::band`]: all of it
    /// scrolls, from its top.
    pub fn whole_box() -> FormScroll {
        let lay: Lay = |form, _| form.band.map_or((0, 0), |b| (b.right(), b.bottom()));
        FormScroll::new(&[], lay)
    }

    pub fn scrolls_buttons(&self) -> bool {
        self.keep.is_empty()
    }

    /// Items whose top the scroll never leaves above the view's when fitting.
    pub fn head(mut self, head: &'static [&'static str]) -> FormScroll {
        self.head = head;
        self
    }

    /// The labels `notes` show with the control `of` while it has the focus, since no key reaches a
    /// label. Only kept items may come after them.
    pub fn notes(mut self, of: &'static str, notes: &'static [&'static str]) -> FormScroll {
        self.notes = (of, notes);
        self
    }

    /// At 100%: the view starts `top` down the client, under a header the host draws, and ends
    /// `gap` above the kept items' row.
    pub fn inset(mut self, top: i32, gap: i32) -> FormScroll {
        (self.top, self.gap) = (top, gap);
        self
    }

    /// The view's `top` with the round Back button, whose look draws a taller header.
    pub fn orb_inset(mut self, top: i32) -> FormScroll {
        self.orb_top = Some(top);
        self
    }

    fn top(&self, form: &Form) -> i32 {
        match self.orb_top {
            Some(top) if form.items.iter().any(|it| it.nav_back) => top,
            _ => self.top,
        }
    }

    /// Lays `form` out for `client` px at its last draw's text size and look, its notes wrapped as
    /// `text` draws them at `px`. The scroll stays where it was as far as it still goes, then shows
    /// the focused control below the head items.
    pub fn fit(&mut self, form: &mut Form, client: (i32, i32), text: &TextRenderer, px: u32) {
        let (left, top) = self.scroll.offset();
        self.moved(form, (-left, -top));
        self.scroll.across.top = 0;
        self.scroll.down.top = 0;
        self.client = client;
        self.fitted = Some((form.units(), form.controls(), form.back_orbs()));
        self.reveal_on_release = false;
        let u = form.units();
        let room = (u.within(client.0), u.within(client.1));
        self.lay_in(form, room, 0, false);
        self.flow(form, text, px);
        let f = self.frame(form);
        let over = (f.reach.1 - f.inside.bottom()).max(0);
        if over > 0 {
            self.lay_in(form, room, over, false);
            self.flow(form, text, px);
        }
        if self.frame(form).bars().0 {
            self.lay_in(form, (room.0 - self.bar_len(form), room.1), over, true);
            self.flow(form, text, px);
        }
        let f = self.frame(form);
        let rect = match f.bars() {
            (false, false) => Rect::new(0, 0, room.0, room.1),
            _ => f.clip(),
        };
        form.view = Some(View { rect, keep: self.keep });
        let by = (self.scroll.scroll_across(&f, left), self.scroll.scroll_to(&f, top));
        self.moved(form, by);
        if self.scrolls_buttons() {
            return;
        }
        self.reveal_under_head(form);
        if !self.part_shows(form) && form.lift_focus_part() {
            self.reveal_under_head(form);
        }
    }

    /// What `form` takes where nothing cuts it, in px at its text size.
    pub(crate) fn whole(&self, form: &mut Form) -> (i32, i32) {
        form.units().size((self.lay)(form, (i32::from(i16::MAX), i32::from(i16::MAX))))
    }

    /// [`FormScroll::reveal_focus`], then back until the head items' top-left shows.
    fn reveal_under_head(&mut self, form: &mut Form) {
        self.reveal_focus(form);
        let head = (form.items.iter())
            .filter(|it| self.head.contains(&it.id))
            .map(|it| form.flowed(it))
            .map(|r| (r.x, r.y))
            .reduce(|a, b| (a.0.min(b.0), a.1.min(b.1)));
        let Some((x, y)) = head else {
            return;
        };
        let f = self.frame(form);
        let (c, (left, top)) = (f.clip(), self.scroll.offset());
        let by = (
            self.scroll.scroll_across(&f, left.min(left + x - c.x)),
            self.scroll.scroll_to(&f, top.min(top + y - c.y)),
        );
        self.moved(form, by);
    }

    /// What the focused control draws below its rect, in a view that scrolls.
    fn hang(&self, form: &Form) -> i32 {
        let labelled = (form.focus()).is_some_and(|i| {
            matches!(form.items[i].control, Control::Check { .. } | Control::Radio { .. })
        });
        if labelled && self.scrolls(form) { HANG } else { 0 }
    }

    /// Whole, with [`FormScroll::hang`] under it.
    fn part_shows(&self, form: &Form) -> bool {
        let clip = self.clip(form);
        let (u, (ox, oy)) = (form.units(), form.origin);
        let hang = u.len(self.hang(form));
        let part = (form.focus_part_px()).map(|r| Rect { height: r.height + hang, ..r });
        (part.into_iter().chain(self.focus_notes(form).map(|r| u.rect(r))))
            .map(|r| Rect { x: r.x + ox, y: r.y + oy, ..r })
            .all(|r| clip.intersect(&r) == r)
    }

    fn focus_notes<'a>(&self, form: &'a Form) -> impl Iterator<Item = Rect> + use<'a> {
        let (of, notes) = self.notes;
        let focused = form.focus().is_some_and(|i| form.items[i].id == of);
        let says =
            |it: &&Item| matches!(&it.control, Control::Label { text, .. } if !text.is_empty());
        (form.items.iter())
            .filter(move |it| focused && notes.contains(&it.id))
            .filter(says)
            .map(|it| form.flowed(it))
    }

    /// [`Form::focus_part`] grown down over its notes and [`FormScroll::hang`].
    fn focus_part(&self, form: &Form) -> Option<Rect> {
        let part = form.focus_part()?;
        let bottom = self.focus_notes(form).map(|r| r.bottom()).max();
        let height = bottom.map_or(0, |b| b - part.y).max(part.height + self.hang(form));
        Some(Rect { height, ..part })
    }

    /// Lays the form out in `room` less the height `over` that its notes grow by, then moves the
    /// kept items to the client's corner; `beside` a bar they still reach its right edge.
    fn lay_in(&mut self, form: &mut Form, room: (i32, i32), over: i32, beside: bool) {
        self.move_kept(form, (-self.pinned.0, -self.pinned.1));
        let size = (self.lay)(form, (room.0, room.1 - over));
        if self.scrolls_buttons() {
            return;
        }
        let client = form.units().within(self.client.0);
        let dx = match beside {
            true => client - size.0,
            false => (client - size.0).min(0),
        };
        self.pinned = (dx, (room.1 - size.1).min(over));
        self.move_kept(form, self.pinned);
    }

    /// Rewraps the notes, under a view so that they grow.
    fn flow(&self, form: &mut Form, text: &TextRenderer, px: u32) {
        form.view = Some(View { rect: self.frame(form).inside, keep: self.keep });
        form.lay_out_notes(text, 1, px);
    }

    /// Never before the first fit.
    pub fn scrolls(&self, form: &Form) -> bool {
        self.client != (0, 0) && self.frame(form).bars() != (false, false)
    }

    /// In px; (0, 0) before the first fit.
    pub fn client(&self) -> (i32, i32) {
        self.client
    }

    pub fn fitted(&self) -> bool {
        self.fitted.is_some()
    }

    /// Whether the form was last fitted to `client` px at `p`'s text size and look.
    pub fn fitted_for(&self, client: (i32, i32), p: &Paint) -> bool {
        let controls = p.look.controls_at_100().grown(p.text);
        let orbs = navbuttons::draws_back_orb(p.look);
        self.client == client && self.fitted == Some((p.text, controls, orbs))
    }

    /// Across and up, at 100%.
    pub fn offset(&self) -> (i32, i32) {
        self.scroll.offset()
    }

    /// Puts the view back at an [`FormScroll::offset`], held to its range. True when the form
    /// moved.
    pub fn scroll_to(&mut self, form: &mut Form, (left, top): (i32, i32)) -> bool {
        let f = self.frame(form);
        let by = (self.scroll.scroll_across(&f, left), self.scroll.scroll_to(&f, top));
        self.moved(form, by)
    }

    /// At 100%: the client between its inset and the buttons' row, over the scrolled controls.
    fn frame(&self, form: &Form) -> Frame {
        let u = form.units();
        let room = (u.within(self.client.0), u.within(self.client.1));
        let kept = (form.items.iter()).filter(|it| self.pinned_item(it));
        let bottom = (kept.map(|it| it.rect.y).min()).map_or(room.1, |y| y - self.gap);
        let (kept_band, scrolled_band) = match self.scrolls_buttons() {
            true => (None, form.band),
            false => (form.band, None),
        };
        let bottom = kept_band.map_or(bottom, |b| b.y.min(bottom));
        let view_top = self.top(form);
        let bottom = bottom.max(view_top);
        let (left, top) = self.scroll.offset();
        let reach = (form.items.iter())
            .filter(|it| !self.keep.contains(&it.id))
            .map(|it| form.flowed(it))
            .chain(scrolled_band)
            .fold((0, 0), |(right, low), r| {
                (right.max(r.right() + left), low.max(r.bottom() + top))
            });
        let frame = Frame {
            inside: Rect::new(0, view_top, room.0, bottom - view_top),
            reach,
            bar: self.bar_len(form),
            edge: 0,
        };
        // The band ends below what hangs under a button.
        if scrolled_band.is_some() { frame } else { frame.hanging(false) }
    }

    /// What a bar takes of the client at 100%. A form that grows to all the px it leaves fits.
    fn bar_len(&self, form: &Form) -> i32 {
        let (u, w) = (form.units(), self.client.0);
        u.within(w) - u.within(w - form.controls().scroll)
    }

    /// On the form's surface, in px at its text size.
    fn layout(&self, form: &Form) -> scrollview::Layout {
        let f = self.frame(form);
        let (u, (ox, oy)) = (form.units(), form.origin);
        let (top, bottom) = (u.len(f.inside.y), u.len(f.inside.bottom()));
        let inside = Rect::new(ox, oy + top, self.client.0, bottom - top);
        scrollview::layout(&f, inside, form.controls().scroll)
    }

    /// How much wider the window has to be for the bar down the form, in px at its text size.
    pub fn bar_room(&self, form: &Form) -> i32 {
        self.bar(form).map_or(0, |r| r.width)
    }

    /// In px at the form's text size, while the form scrolls down.
    pub fn bar(&self, form: &Form) -> Option<Rect> {
        self.layout(form).bar
    }

    /// While the form scrolls across.
    pub fn hbar(&self, form: &Form) -> Option<Rect> {
        self.layout(form).hbar
    }

    /// Where the scrolled controls show in px at the form's text size.
    pub fn clip(&self, form: &Form) -> Rect {
        self.layout(form).clip
    }

    pub fn draw(&self, c: &mut Canvas, p: &Paint, form: &Form) {
        if self.scrolls(form) {
            (self.scroll).draw(c, p, &self.frame(form), &self.layout(form));
        }
    }

    /// The scrolled controls go in a scroll view node while the form scrolls. Returns the focused
    /// node.
    pub fn access(
        &self,
        form: &Form,
        tree: &mut Tree,
        parent: NodeId,
        text: &TextRenderer,
        px: u32,
    ) -> Option<NodeId> {
        self.access_view(form, tree, parent, text, px).0
    }

    /// [`FormScroll::access`], also returning the scroll view node, for content a host draws in the
    /// view.
    pub fn access_view(
        &self,
        form: &Form,
        tree: &mut Tree,
        parent: NodeId,
        text: &TextRenderer,
        px: u32,
    ) -> (Option<NodeId>, Option<NodeId>) {
        let view = self.scrolls(form).then(|| {
            let (f, lay) = (self.frame(form), self.layout(form));
            self.scroll.access(&f, &lay, tree, parent, "form")
        });
        let focus = form.access_in(tree, parent, view, text, px);
        if let Some(view) = view {
            self.read_kept_first(form, tree, parent, view);
        }
        (focus, view)
    }

    /// True when a bar took the press.
    pub fn press(&mut self, form: &mut Form, x: i32, y: i32) -> bool {
        let f = self.frame(form);
        let thumb_min = form.controls().thumb_min;
        let Some(hit) = self.scroll.hit(&f, &self.layout(form), thumb_min, x, y) else {
            return false;
        };
        let by = self.scroll.press(&f, hit);
        self.moved(form, by);
        true
    }

    /// Drags a held thumb, else lights the bars. True when the form or a bar changed.
    pub fn motion(&mut self, form: &mut Form, x: i32, y: i32) -> bool {
        let (f, lay) = (self.frame(form), self.layout(form));
        let thumb_min = form.controls().thumb_min;
        if let Some(by) = self.scroll.drag(&f, &lay, thumb_min, x, y) {
            return self.moved(form, by);
        }
        let hit = self.scroll.hit(&f, &lay, thumb_min, x, y);
        self.scroll.motion(hit)
    }

    /// True when a thumb was held or a bar's look changed.
    pub fn release(&mut self) -> bool {
        self.scroll.release()
    }

    pub fn leave(&mut self) -> bool {
        self.scroll.leave()
    }

    pub fn holding(&self) -> bool {
        self.scroll.holding()
    }

    /// An arrow is held: the host calls [`FormScroll::tick`] until the release.
    pub fn ticking(&self) -> bool {
        self.scroll.ticking()
    }

    /// A held arrow steps once it repeats. True when the form moved.
    pub fn tick(&mut self, form: &mut Form, now: Instant) -> bool {
        let by = self.scroll.tick(&self.frame(form), now);
        self.moved(form, by)
    }

    /// `rows` down is positive, for a wheel the form's own controls did not take.
    pub fn wheel(&mut self, form: &mut Form, rows: i32) -> bool {
        let by = self.scroll.wheel(&self.frame(form), rows);
        self.moved(form, by)
    }

    /// Scrolls the focused control's part into view, as little as it takes. A host calls it after a
    /// key that moved the focus or the part. True when the form moved.
    pub fn reveal_focus(&mut self, form: &mut Form) -> bool {
        let scrolled = |i: usize| !self.keep.contains(&form.items[i].id);
        if !(form.focus()).is_some_and(|i| scrolled(i) && self.scrolls(form)) {
            return false;
        }
        let (_, top) = self.scroll.offset();
        // A tree row's 100% rect rounds out from where it draws, and the rounding moves with the
        // scroll: the second reveal takes the px the first left.
        let mut moved = false;
        for _ in 0..2 {
            if self.part_shows(form) {
                break;
            }
            let Some(r) = self.focus_part(form) else {
                break;
            };
            let by = self.scroll.reveal(&self.frame(form), r);
            moved |= self.moved(form, by);
        }
        if self.scrolls_buttons() {
            let down = (self.scroll.offset().1).min(top + self.page(form));
            self.scroll_to(form, (self.scroll.offset().0, down));
        }
        moved
    }

    /// How far one key scrolls at most, at 100%: each row shows whole before it leaves the view.
    fn page(&self, form: &Form) -> i32 {
        (self.frame(form).span().0 - LINE_H).max(LINE_H)
    }

    /// Page Down, or Page Up with `back`. True when the form moved.
    pub(crate) fn turn_page(&mut self, form: &mut Form, back: bool) -> bool {
        let ((left, top), page) = (self.scroll.offset(), self.page(form));
        self.scroll_to(form, (left, if back { top - page } else { top + page }))
    }

    /// Whether a key may press the focused button: one that scrolls shows whole, in a view that
    /// stood still for [`CONSENT_ARM`].
    pub(crate) fn lets_press(&self, form: &Form) -> bool {
        let rested = self.moved_at.is_none_or(|t| t.elapsed() >= CONSENT_ARM);
        !(self.scrolls_buttons() && self.scrolls(form)) || (rested && self.part_shows(form))
    }

    /// A left press that `moved` the focus shows it on the release, so a held button never moves
    /// from under the pointer.
    pub fn pressed(&mut self, moved: bool) {
        self.reveal_on_release = moved;
    }

    /// Shows what [`FormScroll::pressed`] put off. True when the form moved.
    pub fn released(&mut self, form: &mut Form) -> bool {
        std::mem::take(&mut self.reveal_on_release) && self.reveal_focus(form)
    }

    /// For a reader's ScrollIntoView: `r` is on the form's surface, in px at its text size. True
    /// when the form moved.
    pub fn show(&mut self, form: &mut Form, r: Rect) -> bool {
        if !self.scrolls(form) {
            return false;
        }
        let (ox, oy) = form.origin;
        let r = form.units().covering(Rect { x: r.x - ox, y: r.y - oy, ..r });
        let by = self.scroll.reveal(&self.frame(form), r);
        self.moved(form, by)
    }

    /// Moves the scrolled controls by what the view's offsets moved.
    fn moved(&mut self, form: &mut Form, (dx, dy): Moved) -> bool {
        if (dx, dy) != (0, 0) && self.scrolls_buttons() {
            self.moved_at = Some(Instant::now());
        }
        for it in (form.items.iter_mut()).filter(|it| !self.keep.contains(&it.id)) {
            it.rect.x -= dx;
            it.rect.y -= dy;
        }
        if let Some(b) = form.band.as_mut().filter(|_| self.scrolls_buttons()) {
            (b.x, b.y) = (b.x - dx, b.y - dy);
        }
        (dx, dy) != (0, 0)
    }

    /// Moves the nodes of kept items that come first in Tab order (a round Back button) to just
    /// before `view`, so a reader meets them in that order.
    fn read_kept_first(&self, form: &Form, tree: &mut Tree, parent: NodeId, view: NodeId) {
        let first = (form.items.iter()).position(|it| !self.keep.contains(&it.id));
        let ahead: Vec<NodeId> = (form.items.iter())
            .take(first.unwrap_or(0))
            .map(|it| Tree::id_of(parent, it.id))
            .collect();
        let Some(kids) = tree.get(parent).map(|n| n.children().to_vec()) else {
            return;
        };
        let Some(at) = kids.iter().position(|&c| c == view) else {
            return;
        };
        let (lifted, rest): (Vec<_>, Vec<_>) =
            (kids[at..].iter()).partition(|&&c| ahead.contains(&c));
        if lifted.is_empty() {
            return;
        }
        let order: Vec<_> = (kids[..at].iter().chain(&lifted).chain(&rest).copied()).collect();
        if let Some(n) = tree.get_mut(parent) {
            n.set_children(order);
        }
    }

    /// The round Back button stays where it was laid.
    fn pinned_item(&self, it: &Item) -> bool {
        self.keep.contains(&it.id) && !it.nav_back
    }

    fn move_kept(&self, form: &mut Form, (dx, dy): (i32, i32)) {
        for it in (form.items.iter_mut()).filter(|it| self.pinned_item(it)) {
            match it.control {
                Control::Button { .. } => it.rect.x += dx,
                // Its rect is the box alone, not the label.
                Control::Check { .. } | Control::Radio { .. } => {}
                _ => it.rect.width += dx,
            }
            it.rect.y += dy;
        }
        if let Some(b) = &mut form.band {
            b.width += dx;
            b.y += dy;
        }
    }
}

#[cfg(test)]
mod tests;
