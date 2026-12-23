//! A fixed form in a client smaller than it: its layout gives up what it can for the client, and
//! past that its `keep` items (the buttons) keep to the client's bottom-right corner, a kept round
//! Back button where it was laid, while the rest scrolls in a [`ScrollView`] over the client
//! above the buttons' row, or under a header the host draws ([`FormScroll::inset`]). Its notes
//! rewrap to the width they get and grow, the view scrolling through what they push down. Its `head` items
//! (a prompt saying who asks) show whenever it is fitted, and the focused control's part shows
//! under them as far as the view holds both. The form is drawn at its origin (0, 0).

use std::time::Instant;

use crate::access::{Tree, accesskit::NodeId};
use crate::controls::form::{Control, Form, Item, View};
use crate::controls::metrics::ControlMetrics;
use crate::controls::navbuttons;
use crate::controls::scrollview::{self, Frame, Moved, ScrollView};
use crate::look::Paint;
use crate::raster::{Canvas, Rect};
use crate::text::TextRenderer;
use crate::theme::TextUnits;

/// The gap at 100% between the scrolled part's bottom and the buttons' row.
const BAND_GAP: i32 = 7;

/// Lays a form out for a client of this size at 100% text from the rects it was built with,
/// giving up what it can, and returns the size the form then takes, its kept items placed for it.
pub type Lay = fn(&mut Form, (i32, i32)) -> (i32, i32);

#[derive(Clone, Debug)]
pub struct FormScroll {
    keep: &'static [&'static str],
    head: &'static [&'static str],
    /// A control and the labels that show with it ([`FormScroll::notes`]).
    notes: (&'static str, &'static [&'static str]),
    lay: Lay,
    /// Where the view starts down the client, and how far above the kept items' row it ends,
    /// at 100%; `orb_top` stands for `top` while Back is the round Back button.
    top: i32,
    orb_top: Option<i32>,
    gap: i32,
    /// How far the kept items moved from where `lay` put them, at 100%.
    pinned: (i32, i32),
    /// The client in px at the form's text size.
    client: (i32, i32),
    /// The text size and control sizes the form was last fitted at, and whether its look had the
    /// round Back button.
    fitted: Option<(TextUnits, ControlMetrics, bool)>,
    /// A press moved the keyboard's focus part: its release scrolls the part into view.
    reveal_on_release: bool,
    scroll: ScrollView,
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
            scroll: ScrollView::default(),
        }
    }

    /// The items fitting shows whole above the focused control's part: the scroll never leaves
    /// their top above the view's.
    pub fn head(mut self, head: &'static [&'static str]) -> FormScroll {
        self.head = head;
        self
    }

    /// The labels `notes` show with the control `of` while it has the focus, those that say
    /// anything: no key reaches a label, and none may come after them but the kept items.
    pub fn notes(mut self, of: &'static str, notes: &'static [&'static str]) -> FormScroll {
        self.notes = (of, notes);
        self
    }

    /// The view starts `top` down the client, under a header the host draws, and ends `gap`
    /// above the kept items' row, at 100%, rather than at the client's top and a band's gap
    /// above the row.
    pub fn inset(mut self, top: i32, gap: i32) -> FormScroll {
        (self.top, self.gap) = (top, gap);
        self
    }

    /// With the round Back button the view starts `top` down the client instead, under the
    /// taller header that look draws.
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

    /// Lays `form` out for `client` px at its last draw's text size and look, its notes wrapped
    /// as `text` draws them at `px`: `lay`, again beside the bar if the form still scrolls down,
    /// the kept items in the client's bottom-right corner. The scroll stays where it was as far
    /// as it still goes, then shows the focused control's part ([`Form::focus_part`]) below the
    /// head items; a tree's selected row comes up to its first row when that makes room.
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
        self.lay_in(form, room, false);
        self.flow(form, text, px);
        if self.frame(form).bars().0 {
            let bar = u.design(form.controls().scroll);
            self.lay_in(form, (room.0 - bar, room.1), true);
            self.flow(form, text, px);
        }
        let f = self.frame(form);
        let rect = match f.bars() {
            (false, false) => Rect::new(0, 0, room.0, room.1),
            _ => f.clip(),
        };
        form.view = Some(View {
            rect,
            keep: self.keep,
        });
        let by = (
            self.scroll.scroll_across(&f, left),
            self.scroll.scroll_to(&f, top),
        );
        self.moved(form, by);
        self.reveal_under_head(form);
        if !self.part_shows(form) && form.lift_focus_part() {
            self.reveal_under_head(form);
        }
    }

    /// [`FormScroll::reveal_focus`], then back as far as it takes for the head items' top-left
    /// to show.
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

    /// Whether the focused control's part shows whole in the view, with what it draws past it.
    fn part_shows(&self, form: &Form) -> bool {
        let clip = self.clip(form);
        let below = form.focus().map_or(0, |i| form.ink_below(i));
        let part = (form.focus_part_px()).map(|r| Rect {
            height: r.height + below,
            ..r
        });
        let u = form.units();
        let mut parts = (part.into_iter()).chain(self.focus_notes(form).map(|r| u.rect(r)));
        parts.all(|r| clip.intersect(&r) == r)
    }

    /// The rects of the labels that show with the focused control.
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

    /// [`Form::focus_part`] grown down over what the focused control draws past it and its notes.
    fn focus_part(&self, form: &Form) -> Option<Rect> {
        let part = self.drawn(form, form.focus()?, form.focus_part()?);
        let bottom = self.focus_notes(form).map(|r| r.bottom()).max();
        let height = bottom.map_or(part.height, |b| part.height.max(b - part.y));
        Some(Rect { height, ..part })
    }

    /// Lays the form out in `room` with the kept items as `lay` puts them, then moves those to
    /// the client's corner: up by what the form is short of, left by what it is narrow of, and
    /// `beside` a bar out to the client's right edge.
    fn lay_in(&mut self, form: &mut Form, room: (i32, i32), beside: bool) {
        self.move_kept(form, (-self.pinned.0, -self.pinned.1));
        let size = (self.lay)(form, room);
        let client = form.units().within(self.client.0);
        let dx = match beside {
            true => client - size.0,
            false => (client - size.0).min(0),
        };
        self.pinned = (dx, (room.1 - size.1).min(0));
        self.move_kept(form, self.pinned);
    }

    /// Rewraps the form's notes for the room laid out, under a view so they grow, and notes
    /// how far each item draws past its rect ([`Form::ink_below`]).
    fn flow(&self, form: &mut Form, text: &TextRenderer, px: u32) {
        form.view = Some(View {
            rect: self.frame(form).inside,
            keep: self.keep,
        });
        form.lay_out_notes(text, 1, px);
    }

    /// Item `i`'s 100% rect `r` grown down over what it draws past it.
    fn drawn(&self, form: &Form, i: usize, r: Rect) -> Rect {
        let below = form.ink_below(i);
        if below == 0 {
            return r;
        }
        let u = form.units();
        let bottom = u.design(u.len(r.bottom()) + below).max(r.bottom());
        Rect::new(r.x, r.y, r.width, bottom - r.y)
    }

    /// Whether the form scrolls in the client it was last fitted to; never before the first fit.
    pub fn scrolls(&self, form: &Form) -> bool {
        self.client != (0, 0) && self.frame(form).bars() != (false, false)
    }

    /// The client in px the form was last fitted to, (0, 0) before the first fit.
    pub fn client(&self) -> (i32, i32) {
        self.client
    }

    /// Whether the form was ever fitted.
    pub fn fitted(&self) -> bool {
        self.fitted.is_some()
    }

    /// Whether the form was last fitted to `client` px at `p`'s text size and look.
    pub fn fitted_for(&self, client: (i32, i32), p: &Paint) -> bool {
        let controls = p.look.controls_at_100().grown(p.text);
        let orbs = navbuttons::draws_back_orb(p.look);
        self.client == client && self.fitted == Some((p.text, controls, orbs))
    }

    /// How far the form is scrolled across and up, at 100%.
    pub fn offset(&self) -> (i32, i32) {
        self.scroll.offset()
    }

    /// Scrolls the form `to` an [`FormScroll::offset`], held to its range: a host puts the view
    /// back where it was after a fit for the same client. True when the form moved.
    pub fn scroll_to(&mut self, form: &mut Form, (left, top): (i32, i32)) -> bool {
        let f = self.frame(form);
        let by = (
            self.scroll.scroll_across(&f, left),
            self.scroll.scroll_to(&f, top),
        );
        self.moved(form, by)
    }

    /// The view's frame at 100%: the client between its inset and the buttons' row, over the
    /// form's controls but the kept ones as far as they draw, notes grown.
    fn frame(&self, form: &Form) -> Frame {
        let u = form.units();
        let room = (u.within(self.client.0), u.within(self.client.1));
        let kept = (form.items.iter()).filter(|it| self.pinned_item(it));
        let bottom = (kept.map(|it| it.rect.y).min()).map_or(room.1, |y| y - self.gap);
        let view_top = self.top(form);
        let bottom = bottom.max(view_top);
        let (left, top) = self.scroll.offset();
        let reach = (form.items.iter().enumerate())
            .filter(|(_, it)| !self.keep.contains(&it.id))
            .map(|(i, it)| self.drawn(form, i, form.flowed(it)))
            .fold((0, 0), |(right, low), r| {
                (right.max(r.right() + left), low.max(r.bottom() + top))
            });
        Frame {
            inside: Rect::new(0, view_top, room.0, bottom - view_top),
            reach,
            bar: u.design(form.controls().scroll),
            edge: 0,
        }
    }

    /// The view laid out in px at the form's text size.
    fn layout(&self, form: &Form) -> scrollview::Layout {
        let f = self.frame(form);
        let u = form.units();
        let (top, bottom) = (u.len(f.inside.y), u.len(f.inside.bottom()));
        let inside = Rect::new(0, top, self.client.0, bottom - top);
        scrollview::layout(&f, inside, form.controls().scroll)
    }

    /// The bar down the view in px at the form's text size, while the form scrolls down.
    pub fn bar(&self, form: &Form) -> Option<Rect> {
        self.layout(form).bar
    }

    /// The bar along the view's bottom, while the form scrolls across.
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

    /// The form's `access` part under `parent`, its scrolled controls in the view's scroll view
    /// node while it scrolls. Returns the node that has the focus.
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

    /// [`FormScroll::access`], also returning the scroll view node while the form scrolls: a
    /// host hangs content it draws in the view under it.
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

    /// A left press at (`x`, `y`) px: on a bar an arrow scrolls a line, the track a view and
    /// the thumb is grabbed. True when a bar took it.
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

    /// The pointer moved to (`x`, `y`): a held thumb drags the form, else the bars light the
    /// part under it. True when the form or a bar changed.
    pub fn motion(&mut self, form: &mut Form, x: i32, y: i32) -> bool {
        let (f, lay) = (self.frame(form), self.layout(form));
        let thumb_min = form.controls().thumb_min;
        if let Some(by) = self.scroll.drag(&f, &lay, thumb_min, x, y) {
            return self.moved(form, by);
        }
        let hit = self.scroll.hit(&f, &lay, thumb_min, x, y);
        self.scroll.motion(hit)
    }

    /// The left button let go: true when a thumb was held or a bar's look changed.
    pub fn release(&mut self) -> bool {
        self.scroll.release()
    }

    pub fn leave(&mut self) -> bool {
        self.scroll.leave()
    }

    /// Whether a bar holds the pointer: its thumb or an arrow is pressed.
    pub fn holding(&self) -> bool {
        self.scroll.holding()
    }

    /// Whether an arrow is held: the host ticks [`FormScroll::tick`] until the release.
    pub fn ticking(&self) -> bool {
        self.scroll.ticking()
    }

    /// A host tick at `now`: a held arrow steps once it repeats. True when the form moved.
    pub fn tick(&mut self, form: &mut Form, now: Instant) -> bool {
        let by = self.scroll.tick(&self.frame(form), now);
        self.moved(form, by)
    }

    /// The wheel turned `rows` rows (down positive) where the form's own controls took none.
    pub fn wheel(&mut self, form: &mut Form, rows: i32) -> bool {
        let by = self.scroll.wheel(&self.frame(form), rows);
        self.moved(form, by)
    }

    /// Scrolls the form so the focused control's part shows whole, as little as it takes, and
    /// not at all while it shows whole. A host calls it after a key that moved the focus or the
    /// part. True when the form moved.
    pub fn reveal_focus(&mut self, form: &mut Form) -> bool {
        let scrolled = |i: usize| !self.keep.contains(&form.items[i].id);
        if !(form.focus()).is_some_and(|i| scrolled(i) && self.scrolls(form)) {
            return false;
        }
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
        moved
    }

    /// A left press that `moved` the focused control or its part shows the part on its release,
    /// so a held button never moves from under the pointer.
    pub fn pressed(&mut self, moved: bool) {
        self.reveal_on_release = moved;
    }

    /// The left button let go after [`FormScroll::pressed`]: the part the press focused scrolls
    /// into view ([`FormScroll::reveal_focus`]). True when the form moved.
    pub fn released(&mut self, form: &mut Form) -> bool {
        std::mem::take(&mut self.reveal_on_release) && self.reveal_focus(form)
    }

    /// Scrolls the form as little as it takes for `r`, px at the form's text size, to show
    /// whole: a reader's ScrollIntoView on a control the view hides. True when the form moved.
    pub fn show(&mut self, form: &mut Form, r: Rect) -> bool {
        if !self.scrolls(form) {
            return false;
        }
        let r = form.units().covering(r);
        let by = self.scroll.reveal(&self.frame(form), r);
        self.moved(form, by)
    }

    /// The scrolled controls follow the view's offsets moving `by`. True when they moved.
    fn moved(&self, form: &mut Form, (dx, dy): Moved) -> bool {
        for it in (form.items.iter_mut()).filter(|it| !self.keep.contains(&it.id)) {
            it.rect.x -= dx;
            it.rect.y -= dy;
        }
        (dx, dy) != (0, 0)
    }

    /// Moves the nodes of the kept items before the first scrolled one in Tab order (a round
    /// Back button) from after `view` to just before it, so a reader meets them in Tab order.
    fn read_kept_first(&self, form: &Form, tree: &mut Tree, parent: NodeId, view: NodeId) {
        let first = (form.items.iter()).position(|it| !self.keep.contains(&it.id));
        let ahead: Vec<NodeId> = (form.items.iter().enumerate())
            .take(first.unwrap_or(0))
            .map(|(i, it)| Tree::id_of(parent, (it.id, i)))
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

    /// A kept item but a round Back button, which stays where it was laid.
    fn pinned_item(&self, it: &Item) -> bool {
        self.keep.contains(&it.id) && !it.nav_back
    }

    fn move_kept(&self, form: &mut Form, (dx, dy): (i32, i32)) {
        for it in (form.items.iter_mut()).filter(|it| self.pinned_item(it)) {
            it.rect.x += dx;
            it.rect.y += dy;
        }
    }
}

#[cfg(test)]
mod tests;
