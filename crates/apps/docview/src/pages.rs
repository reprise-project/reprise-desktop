//! The page area: the column of pages scrolled in an [`ImageView`], its zoom, the pictures it
//! asks the renderer for, and its drawing. The scroller's content is the column at the zoom in
//! device px, so the scroller itself always stands at one px per px.

use std::cmp::Reverse;
use std::ops::Range;

use super::*;
use reprisekit::access::ROOT;
use reprisekit::controls::imageview::{self, Layout};
use reprisekit::controls::pagecolumn::{self, Column};
use reprisekit::look::widgets::draw_workspace;
use view::{POINT, held, max_ratio, piece, step};

/// Logical px of ground between pages and round the column, past the pages' frame and shadow.
const SPACE: i32 = 8;
/// Device px a wheel row scrolls, at output scale 1.
const WHEEL_STEP: i32 = 16;

/// The last layout: enough to find where a point of its column went after a zoom.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Laid {
    scale: f64,
    gap: i32,
    margin: i32,
    /// The view in the window and the column's size, device px.
    view: Rect,
    size: (i32, i32),
}

/// The page area laid out for one draw or event.
pub(crate) struct Frame {
    pub(crate) lay: Layout,
    pub(crate) col: Column,
    /// Device px per point.
    pub(crate) scale: f64,
    /// The column's top-left in the window, device px.
    pub(crate) origin: (i32, i32),
    /// Device px between two pages.
    pub(crate) gap: i32,
}

impl Frame {
    /// Page `i` in the window, device px.
    pub(crate) fn page(&self, i: usize) -> Rect {
        moved(self.col.rects[i], self.origin)
    }

    /// The pages any part of which is in view.
    pub(crate) fn shown(&self) -> Range<usize> {
        let b = self.lay.device_view();
        pagecolumn::visible(&self.col, b.y - self.origin.1, b.height)
    }

    /// The page in view taking the most rows, the upper one of a tie.
    fn most_shown(&self) -> Option<usize> {
        let b = self.lay.device_view();
        let (top, bottom) = (b.y - self.origin.1, b.bottom() - self.origin.1);
        self.shown().max_by_key(|&i| {
            let r = self.col.rects[i];
            (r.bottom().min(bottom) - r.y.max(top), Reverse(i))
        })
    }
}

pub(crate) fn moved(r: Rect, (dx, dy): (i32, i32)) -> Rect {
    Rect::new(r.x + dx, r.y + dy, r.width, r.height)
}

/// The pages at `scale` device px per point, `gap` and `margin` device px apart and round.
fn column(sizes: &[(f32, f32)], scale: f64, gap: i32, margin: i32) -> Column {
    let pt = |px: i32| (f64::from(px) / scale) as f32;
    pagecolumn::pages(sizes, scale, pt(gap), pt(margin))
}

/// Device px per point for `zoom` in `area` (logical) at output scale `s`; a fitted column
/// that outgrows the view's height leaves room for the scrollbar, `bar` logical px.
fn scale_for(
    zoom: Zoom,
    sizes: &[(f32, f32)],
    area: Rect,
    s: i32,
    (gap, margin): (i32, i32),
    bar: i32,
) -> f64 {
    let px = POINT * f64::from(s);
    let tall: f64 = sizes.iter().map(|p| f64::from(p.1)).sum();
    let max = max_ratio(sizes, tall, s);
    let (w, h) = (area.width * s, area.height * s);
    let fit = |w: i32| match zoom {
        Zoom::Page => pagecolumn::fit_page(sizes, (w - 2 * margin, h - 2 * margin), 0.0),
        _ => pagecolumn::fit_width(sizes, w - 2 * margin, 0.0),
    };
    let ratio = match zoom {
        Zoom::Ratio(r) => r,
        Zoom::Width | Zoom::Page => {
            let mut scale = fit(w);
            if column(sizes, scale, gap, margin).size.1 > h {
                scale = fit(w - bar * s);
            }
            scale / px
        }
    };
    held(ratio, max) * px
}

/// The top-left of content `size` in `view` scrolled by `(left, top)`: centred on an axis it
/// fits, as [`ImageView::origin`] places it.
fn origin_in(view: Rect, size: (i32, i32), (left, top): (i32, i32)) -> (i32, i32) {
    let at = |start: i32, room: i32, len: i32, pan: i32| match len <= room {
        true => start + (room - len) / 2,
        false => start - pan.clamp(0, len - room),
    };
    (
        at(view.x, view.width, size.0, left),
        at(view.y, view.height, size.1, top),
    )
}

/// Where column point `(x, y)` of `before` lies in `after`: the same place on the same page.
fn moved_point(before: &Column, after: &Column, (x, y): (i32, i32)) -> (i32, i32) {
    let n = before.rects.len().min(after.rects.len());
    if n == 0 {
        return (x, y);
    }
    let i = before.rects[..n]
        .partition_point(|r| r.bottom() <= y)
        .min(n - 1);
    let (r, to) = (before.rects[i], after.rects[i]);
    let along = |v: i32, a: i32, len: i32, b: i32, blen: i32| {
        b + (f64::from(v - a) * f64::from(blen) / f64::from(len.max(1))).round() as i32
    };
    (
        along(x, r.x, r.width, to.x, to.width),
        along(y, r.y, r.height, to.y, to.height),
    )
}

impl Viewer {
    /// The page area laid out at the zoom, the scroller sized to the column. When the scale
    /// changed since the last layout, the page under the anchor stays where it was.
    pub(crate) fn frame(&mut self, ctx: &Ctx) -> Option<Frame> {
        let sizes = &self.doc.as_ref()?.pages;
        let area = self.page_area(ctx);
        let s = self.scale;
        let cm = ctx.theme.controls();
        let paint = Paint {
            s,
            ..ctx.theme.paint()
        };
        let reach = pagecolumn::reach(&paint);
        let gap = SPACE * s + reach.top + reach.bottom;
        let margin = SPACE * s + reach.left.max(reach.right).max(reach.top).max(reach.bottom);
        let scale = scale_for(self.zoom, sizes, area, s, (gap, margin), cm.scroll);
        let col = column(sizes, scale, gap, margin);
        self.pages.size = (col.size.0.max(1) as u32, col.size.1.max(1) as u32);
        let lay = imageview::layout(&self.pages, area, s, &cm);
        if let Some(old) = self.laid.filter(|o| o.scale != scale) {
            let before = column(sizes, old.scale, old.gap, old.margin);
            let b = old.view;
            let at = self.anchor.unwrap_or((b.x + b.width / 2, b.y));
            let o = origin_in(b, old.size, (self.pages.left, self.pages.top));
            let (x, y) = moved_point(&before, &col, (at.0 - o.0, at.1 - o.1));
            let nb = lay.device_view();
            self.pages.left = x - (at.0 - nb.x);
            self.pages.top = y - (at.1 - nb.y);
        }
        self.anchor = None;
        self.pages.pan(0, 0, &lay);
        let origin = self.pages.origin(&lay);
        self.laid = Some(Laid {
            scale,
            gap,
            margin,
            view: lay.device_view(),
            size: col.size,
        });
        Some(Frame {
            lay,
            col,
            scale,
            origin,
            gap,
        })
    }

    /// The zoom as a ratio to 100%, for the status bar.
    pub(crate) fn ratio(&mut self, ctx: &Ctx) -> Option<f64> {
        let f = self.frame(ctx)?;
        Some(f.scale / (POINT * f64::from(self.scale)))
    }

    /// Zoom to `zoom`, keeping the page under logical point `at` (the view's top middle when
    /// `None`) in place.
    pub(crate) fn set_zoom(&mut self, zoom: Zoom, at: Option<(i32, i32)>) {
        self.zoom = zoom;
        self.anchor = at.map(|(x, y)| (x * self.scale, y * self.scale));
    }

    /// One zoom step in (`up`) or out round logical point `at`.
    pub(crate) fn zoom_step(&mut self, up: bool, at: Option<(i32, i32)>, ctx: &Ctx) {
        let Some(ratio) = self.ratio(ctx) else {
            return;
        };
        let sizes = &self.doc.as_ref().expect("a document").pages;
        let tall: f64 = sizes.iter().map(|p| f64::from(p.1)).sum();
        let max = max_ratio(sizes, tall, self.scale);
        self.set_zoom(Zoom::Ratio(step(ratio, up, max)), at);
    }

    /// Scrolls so page `i` (held to the document) starts at the view's top.
    pub(crate) fn go_to(&mut self, i: usize, ctx: &Ctx) {
        let n = self.page_count();
        if n == 0 {
            return;
        }
        let i = i.min(n - 1);
        if let Some(f) = self.frame(ctx) {
            self.pages.top = f.col.rects[i].y - f.gap / 2;
            self.pages.pan(0, 0, &f.lay);
        }
        self.set_current(i, ctx);
    }

    /// Names page `i` the current page: the field, the status bar and the thumbnails follow.
    fn set_current(&mut self, i: usize, ctx: &Ctx) {
        self.current = i;
        self.field.set(i32::try_from(i + 1).unwrap_or(i32::MAX));
        self.reveal_thumb(ctx);
    }

    /// The view scrolled: the page filling most of it is the current page.
    pub(crate) fn scrolled(&mut self, ctx: &Ctx) {
        if let Some(i) = self.frame(ctx).and_then(|f| f.most_shown())
            && i != self.current
        {
            self.set_current(i, ctx);
        }
    }

    /// The wheel's `rows` scroll the pages. True when they moved.
    pub(crate) fn wheel_pages(&mut self, rows: i32, ctx: &Ctx) -> bool {
        let Some(f) = self.frame(ctx) else {
            return false;
        };
        let moved = self.pages.pan(0, rows * WHEEL_STEP * self.scale, &f.lay);
        if moved {
            self.scrolled(ctx);
        }
        moved
    }

    /// The page area, and the asks for what it lacks: the visible pages' parts in view, then the
    /// top of the next page. A page not yet drawn at the zoom shows its picture at another
    /// zoom stretched ([`view::Cache::stand_in`]). Ground and pages are drawn in device px.
    pub(crate) fn draw_pages(&mut self, c: &mut Canvas, ctx: &Ctx, wants: &mut Vec<Ask>) {
        let area = self.page_area(ctx);
        let paint = Paint {
            s: self.scale,
            ..ctx.theme.paint()
        };
        let px = ctx.theme.fonts.size_px;
        let Some(f) = self.frame(ctx) else {
            let cs = &ctx.theme.colors;
            let msg = self.blank_text();
            imageview::draw_message(c, &ctx.text, area, &msg, (cs.window, cs.window_text), px);
            return;
        };
        let b = f.lay.device_view();
        c.in_device_px(|c| draw_workspace(c, &paint, b));
        let sizes = &self.doc.as_ref().expect("a document").pages;
        let message = tr!("page-failed");
        let device_px = px * self.scale as u32;
        let sc = f.scale as f32;
        let shown = f.shown();
        c.with_clip(f.lay.view, |c| {
            for i in shown.clone() {
                let r = f.page(i);
                if self.failed.contains(&(i as u32)) {
                    let msg = Some((&*ctx.text, message.as_str(), device_px));
                    pagecolumn::draw_page(c, &paint, r, None, msg);
                    continue;
                }
                let (pw, ph) = proto::page_px(sizes[i], sc);
                let seen = r
                    .intersect(&b)
                    .intersect(&Rect::new(r.x, r.y, pw as i32, ph as i32));
                if seen.is_empty() {
                    pagecolumn::draw_page(c, &paint, r, None, None);
                    continue;
                }
                let need = [
                    (seen.x - r.x) as u32,
                    (seen.y - r.y) as u32,
                    seen.width as u32,
                    seen.height as u32,
                ];
                match self.cache.find(i as u32, sc, need) {
                    Some(p) => {
                        let [x, y, w, h] = p.rect.map(|v| v as i32);
                        let at = Rect::new(r.x + x, r.y + y, w, h);
                        pagecolumn::draw_page(c, &paint, r, Some((&p.canvas, at)), None);
                    }
                    None => {
                        let stand_in = self.cache.stand_in(i as u32, sc, need).map(|p| {
                            let [x0, y0, x1, y1] = p.edges_at(sc).map(|v| v as i32);
                            let at = Rect::new(r.x + x0, r.y + y0, x1 - x0, y1 - y0);
                            (&p.canvas, at)
                        });
                        pagecolumn::draw_page(c, &paint, r, stand_in, None);
                        let view = (b.width as u32, b.height as u32);
                        wants.push(Ask {
                            page: i as u32,
                            scale: sc,
                            rect: piece(sizes[i], f.scale, need, view),
                        });
                    }
                }
            }
        });
        let next = shown.end;
        if next < sizes.len() && !self.failed.contains(&(next as u32)) {
            let (pw, ph) = proto::page_px(sizes[next], sc);
            let need = [0, 0, pw, ph.min(b.height.max(1) as u32)];
            if self.cache.find(next as u32, sc, need).is_none() {
                let view = (b.width as u32, b.height as u32);
                wants.push(Ask {
                    page: next as u32,
                    scale: sc,
                    rect: piece(sizes[next], f.scale, need, view),
                });
            }
        }
        imageview::draw_bars(c, &Paint { s: 1, ..paint }, &self.pages, &f.lay);
    }

    pub(crate) fn blank_text(&self) -> String {
        match &self.blank {
            Blank::Nothing => tr!("no-document"),
            Blank::Opening => String::new(),
            Blank::Failed(e) => e.clone(),
        }
    }

    /// The document as a node holding a node per page in view, each named by its number.
    pub(crate) fn access_pages(
        &mut self,
        tree: &mut Tree,
        ctx: &Ctx,
    ) -> reprisekit::access::accesskit::NodeId {
        let name = (self.path.as_deref())
            .and_then(Path::file_name)
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let Some(f) = self.frame(ctx) else {
            let area = self.page_area(ctx);
            return pagecolumn::access(tree, ROOT, area, &name, &[], |_| String::new());
        };
        let s = self.scale;
        let logical = |r: Rect| {
            let (x, y) = (r.x.div_euclid(s), r.y.div_euclid(s));
            Rect::new(
                x,
                y,
                (r.right() + s - 1) / s - x,
                (r.bottom() + s - 1) / s - y,
            )
        };
        let shown: Vec<(usize, Rect)> = (f.shown())
            .map(|i| (i, logical(f.page(i)).intersect(&f.lay.view)))
            .collect();
        pagecolumn::access(tree, ROOT, f.lay.view, &name, &shown, |i| {
            tr!("page-name", number = (i + 1).to_string())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_zoom_keeps_the_same_place_on_the_same_page() {
        let sizes = [(100.0, 200.0), (100.0, 200.0)];
        let before = column(&sizes, 1.0, 10, 10);
        let after = column(&sizes, 2.0, 10, 10);
        let r = before.rects[1];
        let (x, y) = moved_point(&before, &after, (r.x + 50, r.y + 100));
        let to = after.rects[1];
        assert_eq!((x, y), (to.x + 100, to.y + 200), "the middle of page 2");
    }

    #[test]
    fn a_fitted_width_leaves_room_for_the_scrollbar_once_the_column_overflows() {
        let one = [(100.0, 50.0)];
        let area = Rect::new(0, 0, 220, 400);
        let wide = scale_for(Zoom::Width, &one, area, 1, (10, 10), 16);
        assert!(
            (wide - 2.0).abs() < 1e-9,
            "200 px of page across 220 less the margins"
        );
        let many = [(100.0, 50.0); 20];
        let narrow = scale_for(Zoom::Width, &many, area, 1, (10, 10), 16);
        assert!(
            (narrow - 1.84).abs() < 1e-9,
            "the scrollbar's 16 px taken off"
        );
    }
}
