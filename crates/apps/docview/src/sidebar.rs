//! The sidebar left of the pages: the page thumbnails or the document's outline.

use super::*;
use pages::moved;
use repriseapp::KeyInput;
use repriseapp::detailslist::typed_char;
use reprisekit::access::ROOT;
use reprisekit::access::accesskit::NodeId;
use reprisekit::classic::widgets::BarHit;
use reprisekit::controls::explorerbar::{self, Layout as BarLayout};
use reprisekit::controls::imageview::{self, Layout, WHEEL_STEP};
use reprisekit::controls::pagecolumn::{self, Column, SELECTION_PAD};
use reprisekit::controls::scrollbar::{PageScroll, Press};
use reprisekit::controls::treeview::{self, Node};
use reprisekit::pointer::Axis;
use std::time::Instant;

/// The thumbnails' box side, logical px.
const THUMB: i32 = 96;
/// Logical px between two thumbnails, past their frame, shadow and highlight.
const THUMB_GAP: i32 = 8;

/// The outline's entries as a collapsed tree, each node's id its entry's index; an entry
/// without a page greys.
pub(crate) fn outline_tree(entries: &[Entry]) -> TreeView {
    let mut roots: Vec<Node> = Vec::new();
    let mut path: Vec<usize> = Vec::new();
    for (i, e) in entries.iter().enumerate() {
        path.truncate(usize::from(e.depth).min(path.len()));
        let mut node = Node::new(&e.title, false);
        node.id = i as u64;
        node.greyed = e.page.is_none();
        let siblings = children_at(&mut roots, &path);
        siblings.push(node);
        path.push(siblings.len() - 1);
    }
    TreeView::new(roots, Style::Outline)
}

/// The children of the node at `path`, which can expand from now on.
fn children_at<'a>(roots: &'a mut Vec<Node>, path: &[usize]) -> &'a mut Vec<Node> {
    let mut level = roots;
    for &i in path {
        let n = &mut level[i];
        n.has_children = true;
        level = &mut n.children;
    }
    level
}

/// The thumbnails laid out for one draw or event, device px.
pub(crate) struct Thumbs {
    pub(crate) lay: Layout,
    pub(crate) col: Column,
    pub(crate) origin: (i32, i32),
    /// A label's rows under its picture.
    label: i32,
}

impl Thumbs {
    /// The thumbnails any part of which, label and highlight included, is in view.
    fn shown(&self) -> std::ops::Range<usize> {
        let b = self.lay.device_view();
        let reach = self.label + SELECTION_PAD * self.lay.s;
        pagecolumn::visible(&self.col, b.y - self.origin.1 - reach, b.height + 2 * reach)
    }
}

fn side_most(width: i32) -> i32 {
    (width / 2).max(explorerbar::MIN_W)
}

impl Viewer {
    /// `None` while closed. At most half the window, so a narrow window keeps room for the pages.
    pub(crate) fn side_layout(&self, ctx: &Ctx) -> Option<BarLayout> {
        self.side.filter(|_| self.doc.is_some() && !self.full)?;
        let r = self.middle(ctx);
        let w = self.side_bar.width.min(side_most(self.client(ctx).width));
        let w = (w + explorerbar::SPLITTER_W).min(r.width);
        let frame = Rect::new(r.x, r.y, w, r.height);
        Some(explorerbar::layout(&self.side_bar, frame, &ctx.theme.controls()))
    }

    pub(crate) fn toggle_side(&mut self, side: Side, ctx: &Ctx) {
        if self.side == Some(side) {
            self.side = None;
            self.focus = Focus::Pages;
            return;
        }
        self.side = Some(side);
        self.last_side = side;
        self.side_bar.title = match side {
            Side::Thumbnails => tr!("side-thumbnails"),
            Side::Bookmarks => tr!("side-bookmarks"),
        };
        self.reveal_thumb(ctx);
    }

    pub(crate) fn thumbs_frame(&mut self, ctx: &Ctx) -> Option<Thumbs> {
        if self.side != Some(Side::Thumbnails) {
            return None;
        }
        let body = self.side_layout(ctx)?.body;
        let sizes = &self.doc.as_ref()?.shown;
        let s = self.scale;
        let cm = ctx.theme.controls();
        let reach = pagecolumn::reach(&Paint { s, ..ctx.theme.paint() });
        let label = pagecolumn::label_height(ctx.theme.fonts.size_px * s as u32, s);
        let gap = THUMB_GAP * s + reach.top + reach.bottom + SELECTION_PAD * s;
        let lay = |w: i32| pagecolumn::thumbs(sizes, w * s, THUMB * s, label, gap);
        let mut col = lay(body.width);
        if col.size.1 > body.height * s {
            col = lay(body.width - cm.scroll);
        }
        // As tall as the view at least, so a short column starts at the top, not centred.
        let tall = col.size.1.max(body.height * s).max(1);
        self.thumbs.size = (col.size.0.max(1) as u32, tall as u32);
        let lay = imageview::layout(&self.thumbs, body, s, &cm);
        self.thumbs.pan(0, 0, &lay);
        let origin = self.thumbs.origin(&lay);
        Some(Thumbs { lay, col, origin, label })
    }

    pub(crate) fn reveal_thumb(&mut self, ctx: &Ctx) {
        let Some(t) = self.thumbs_frame(ctx) else {
            return;
        };
        let Some(r) = t.col.rects.get(self.current) else {
            return;
        };
        let pad = SELECTION_PAD * t.lay.s;
        let b = t.lay.device_view();
        let view = (self.thumbs.top, self.thumbs.top + b.height);
        let span = (r.y - pad, r.bottom() + t.label + pad);
        self.thumbs.top += PageScroll::reveal(view, span);
        self.thumbs.pan(0, 0, &t.lay);
    }

    pub(crate) fn outline_layout(&self, ctx: &Ctx) -> Option<treeview::Layout> {
        if self.side != Some(Side::Bookmarks) {
            return None;
        }
        let body = self.side_layout(ctx)?.body;
        let px = ctx.theme.fonts.size_px;
        Some(treeview::layout(&self.outline, &ctx.text, px, body, &ctx.theme.controls()))
    }

    /// Adds an ask to `wants` for each thumbnail in view that is not drawn yet.
    pub(crate) fn draw_side(&mut self, c: &mut Canvas, ctx: &Ctx, wants: &mut Vec<Ask>) {
        let Some(bl) = self.side_layout(ctx) else {
            return;
        };
        let px = ctx.theme.fonts.size_px;
        let flat = ctx.theme.paint();
        explorerbar::draw(c, &ctx.text, &flat, &self.side_bar, &bl, px);
        if let Some(tl) = self.outline_layout(ctx) {
            let lit = self.outline.bars.lit();
            treeview::draw(c, &ctx.text, &flat, &self.outline, &tl, lit, px);
            c.report_across(tl.hscroll);
            return;
        }
        let Some(t) = self.thumbs_frame(ctx) else {
            return;
        };
        let s = self.scale;
        let paint = Paint { s, ..ctx.theme.paint() };
        c.fill_rect(t.lay.view, ctx.theme.colors.window);
        let doc = self.doc.as_ref().expect("a document");
        let (sizes, turn) = (&doc.shown, doc.turn);
        let device_px = px * s as u32;
        let side = THUMB * s;
        let focused = self.focus == Focus::Side;
        c.with_clip(t.lay.view, |c| {
            for i in t.shown() {
                let r = moved(t.col.rects[i], t.origin);
                let scale = side as f32 / sizes[i].0.max(sizes[i].1).max(1.0);
                let (w, h) = proto::page_px(sizes[i], scale);
                let need = [0, 0, w, h];
                let picture = self.cache.find(i as u32, scale, need);
                if picture.is_none() && !self.failed.contains(&drawing(i, scale)) {
                    wants.push(Ask { page: i as u32, scale, rect: need, turn });
                }
                let picture = picture.map(|p| (&p.canvas, Rect::new(r.x, r.y, w as i32, h as i32)));
                let current = i == self.current;
                let label = (i + 1).to_string();
                pagecolumn::draw_thumb(
                    c,
                    &paint,
                    &ctx.text,
                    device_px,
                    r,
                    &label,
                    current,
                    current && focused,
                    picture,
                );
            }
        });
        imageview::draw_bars(c, &flat, &self.thumbs, &t.lay);
        c.report_across(t.lay.hscroll);
    }

    /// `None` when the press is not on the sidebar.
    pub(crate) fn side_press(&mut self, x: i32, y: i32, ctx: &Ctx) -> Option<Reply> {
        let bl = self.side_layout(ctx)?;
        match explorerbar::hit(&bl, x, y) {
            explorerbar::Hit::Nothing => return None,
            explorerbar::Hit::Close => {
                self.side = None;
                self.focus = Focus::Pages;
            }
            explorerbar::Hit::Splitter => self.side_drag = Some((x, bl.header.width)),
            explorerbar::Hit::Body => {
                self.focus = Focus::Side;
                if let Some(tl) = self.outline_layout(ctx) {
                    self.outline_press(x, y, &tl, ctx);
                } else if let Some(t) = self.thumbs_frame(ctx)
                    && !self.thumbs.press(x, y, &t.lay)
                    && self.thumbs.bar_at(&t.lay, x, y).is_none()
                {
                    let s = self.scale;
                    let slop = t.label + SELECTION_PAD * s;
                    let at = (x * s - t.origin.0, y * s - t.origin.1);
                    if let Some(i) = pagecolumn::at(&t.col, at.0, at.1, slop) {
                        self.thumbs.release();
                        self.go_to(i, ctx);
                    }
                }
            }
        }
        Some(Reply::redraw())
    }

    fn outline_press(&mut self, x: i32, y: i32, tl: &treeview::Layout, ctx: &Ctx) {
        match self.outline.hit(tl, x, y) {
            treeview::Hit::Expander(i) => {
                self.outline.toggle(i, tl);
            }
            treeview::Hit::Row(i) => {
                self.outline.click_row(i, tl);
                self.go_to_entry(ctx);
            }
            treeview::Hit::VBar(bar) => self.outline_bar(Axis::Vertical, bar, tl),
            treeview::Hit::HBar(bar) => self.outline_bar(Axis::Horizontal, bar, tl),
            treeview::Hit::Nothing => {}
        }
    }

    fn outline_bar(&mut self, axis: Axis, bar: BarHit, tl: &treeview::Layout) {
        let by = self.outline_thumb.press(axis, bar);
        if self.outline_thumb.ticking() {
            self.outline.bars.press_bar(bar.part().map(|p| (axis, p)));
        }
        self.outline_by(axis, by, tl);
    }

    fn outline_by(&mut self, axis: Axis, by: Press, tl: &treeview::Layout) -> bool {
        let page = i64::from(tl.body.width);
        match axis {
            Axis::Vertical => self.outline.scroll(by.by(1, tl.rows as i64), tl),
            Axis::Horizontal => self.outline.hscroll(by.by(16, page) as i32, tl),
        }
    }

    /// While an arrow of its bars is held. True when something moved.
    pub(crate) fn side_tick(&mut self, now: Instant, ctx: &Ctx) -> bool {
        if let Some(tl) = self.outline_layout(ctx) {
            let step = self.outline_thumb.tick(now, self.outline.bars.lit());
            return step.is_some_and(|(axis, hit)| self.outline_by(axis, Press::of(hit), &tl));
        }
        self.thumbs_frame(ctx).is_some_and(|t| self.thumbs.tick(now, &t.lay))
    }

    fn go_to_entry(&mut self, ctx: &Ctx) {
        let page = (self.outline.selected.as_deref())
            .and_then(|p| self.outline.node(p))
            .and_then(|n| self.doc.as_ref()?.outline.get(n.id as usize)?.page);
        if let Some(p) = page {
            self.go_to(p as usize, ctx);
        }
    }

    /// True when something moved.
    pub(crate) fn side_motion(&mut self, x: i32, y: i32, ctx: &Ctx) -> bool {
        if let Some((x0, w0)) = self.side_drag {
            let w = (w0 + x - x0).clamp(explorerbar::MIN_W, side_most(self.client(ctx).width));
            return std::mem::replace(&mut self.side_bar.width, w) != w;
        }
        if let Some(tl) = self.outline_layout(ctx) {
            if self.outline_thumb.ticking() {
                let over = self.outline.hit(&tl, x, y).bar();
                return self.outline.bars.motion(over);
            }
            if let Some(grab) = self.outline_thumb.grab(Axis::Vertical) {
                let top = self.outline.top_at(&tl, y, grab);
                return std::mem::replace(&mut self.outline.top, top) != top;
            }
            if let Some(grab) = self.outline_thumb.grab(Axis::Horizontal) {
                let left = self.outline.left_at(&tl, x, grab);
                return std::mem::replace(&mut self.outline.left, left) != left;
            }
            return false;
        }
        match self.thumbs_frame(ctx) {
            Some(t) => self.thumbs.motion(x, y, &t.lay),
            None => false,
        }
    }

    /// True when it held something.
    pub(crate) fn side_release(&mut self) -> bool {
        let held = self.side_drag.take().is_some()
            | self.outline_thumb.release()
            | self.outline.bars.release_bar();
        self.thumbs.release() | held
    }

    /// `None` when the pointer is not over its body.
    pub(crate) fn side_wheel(
        &mut self,
        (x, y): (i32, i32),
        (cols, rows): (i32, i32),
        ctx: &Ctx,
    ) -> Option<bool> {
        let bl = self.side_layout(ctx)?;
        if !bl.body.contains(x, y) {
            return None;
        }
        if let Some(tl) = self.outline_layout(ctx) {
            let across = self.outline.hscroll(cols * WHEEL_STEP, &tl);
            return Some(self.outline.scroll(i64::from(rows), &tl) | across);
        }
        let t = self.thumbs_frame(ctx)?;
        let by = |n: i32| n * WHEEL_STEP * self.scale;
        Some(self.thumbs.pan(by(cols), by(rows), &t.lay))
    }

    /// `None` for a key it leaves to the window.
    pub(crate) fn side_key(&mut self, k: &KeyInput, ctx: &Ctx) -> Option<Reply> {
        use reprisekit::textedit::keysym;
        if let Some(tl) = self.outline_layout(ctx) {
            // Before the keys: a space goes on with a name being typed.
            let typed = typed_char(k, &self.outline.typed);
            if typed.and_then(|c| self.outline.jump(c, &tl)).is_some() {
                return Some(Reply::redraw());
            }
            let rows = tl.rows as i64;
            match k.sym {
                keysym::UP | keysym::KP_UP => self.outline.step(-1, &tl),
                keysym::DOWN | keysym::KP_DOWN => self.outline.step(1, &tl),
                keysym::PAGE_UP | keysym::KP_PAGE_UP => self.outline.step(-rows, &tl),
                keysym::PAGE_DOWN | keysym::KP_PAGE_DOWN => self.outline.step(rows, &tl),
                keysym::HOME | keysym::KP_HOME => self.outline.step(i64::MIN / 2, &tl),
                keysym::END | keysym::KP_END => self.outline.step(i64::MAX / 2, &tl),
                keysym::RIGHT | keysym::KP_RIGHT => self.outline.expand_selected(&tl).is_some(),
                keysym::LEFT | keysym::KP_LEFT => self.outline.collapse_selected(&tl),
                keysym::RETURN | keysym::KP_ENTER | keysym::SPACE => {
                    self.go_to_entry(ctx);
                    true
                }
                _ => return None,
            };
            return Some(Reply::redraw());
        }
        self.side?;
        match k.sym {
            keysym::UP | keysym::KP_UP => self.go_to(self.current.saturating_sub(1), ctx),
            keysym::DOWN | keysym::KP_DOWN => self.go_to(self.current + 1, ctx),
            _ => return None,
        }
        Some(Reply::redraw())
    }

    /// Returns the node with the focus when the sidebar has it.
    pub(crate) fn access_side(&mut self, tree: &mut Tree, ctx: &Ctx) -> Option<NodeId> {
        let bl = self.side_layout(ctx)?;
        let pane = explorerbar::access(&self.side_bar, &bl, tree, ROOT);
        if let Some(tl) = self.outline_layout(ctx) {
            let px = ctx.theme.fonts.size_px;
            return Some(treeview::access(
                &self.outline,
                &tl,
                &ctx.text,
                px,
                tree,
                pane,
                "outline",
                &tr!("side-bookmarks"),
            ));
        }
        let t = self.thumbs_frame(ctx)?;
        let s = self.scale;
        let logical = |r: Rect| Rect::new(r.x / s, r.y / s, r.width / s, r.height / s);
        let shown: Vec<(usize, Rect)> = (t.shown())
            .map(|i| (i, logical(moved(t.col.rects[i], t.origin)).intersect(&t.lay.view)))
            .collect();
        let title = self.side_bar.title.clone();
        Some(pagecolumn::access(tree, pane, t.lay.view, &title, &shown, |i| {
            tr!("page-name", number = (i + 1).to_string())
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(depth: u8, title: &str, page: Option<u32>) -> Entry {
        Entry { depth, title: title.into(), page }
    }

    #[test]
    fn the_outline_nests_by_depth_and_a_jump_past_a_level_lands_one_deeper() {
        let tv = outline_tree(&[
            entry(0, "One", Some(0)),
            entry(1, "One.a", Some(1)),
            entry(3, "One.a.i", None),
            entry(0, "Two", Some(4)),
        ]);
        let one = tv.node(&[0]).unwrap();
        assert!(one.has_children && !one.expanded);
        assert_eq!(tv.node(&[0, 0]).unwrap().label, "One.a");
        let deep = tv.node(&[0, 0, 0]).unwrap();
        assert_eq!((deep.label.as_str(), deep.id, deep.greyed), ("One.a.i", 2, true));
        let two = tv.node(&[1]).unwrap();
        assert_eq!((two.id, two.has_children), (3, false));
    }
}
