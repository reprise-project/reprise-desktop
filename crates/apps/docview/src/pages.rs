//! The page area: the column of pages scrolled in an [`ImageView`], its zoom, the pictures it
//! asks the renderer for, and its drawing. The scroller's content is the column at the zoom in
//! device px, so the scroller itself always stands at one px per px.
//!
//! At a fractional output scale the column lays out at the output's own device px and draws in
//! the window's layer ([`Viewer::draw_layer_pages`]); the canvas draws only the scrollbars.

use std::cmp::Reverse;
use std::hash::{Hash, Hasher};
use std::ops::Range;

use super::*;
use reprisekit::access::{self, ROOT, accesskit};
use reprisekit::controls::imageview::{self, Layout};
use reprisekit::controls::pagecolumn::{self, Column, Spread};
use reprisekit::look::widgets::draw_workspace;
use reprisekit::theme::Color;
use view::{POINT, held, max_ratio, piece, step};

/// Logical px of ground between pages and round the column, past the pages' frame and shadow.
const SPACE: i32 = 8;
/// Round the page, full screen.
const BLACK: Color = Color::rgb(0, 0, 0);
/// Device px a wheel row scrolls, at output scale 1.
const WHEEL_STEP: i32 = 16;

/// The last layout: enough to find where a point of its column went after a zoom.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Laid {
    scale: f64,
    /// Device px per logical px.
    d: f64,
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
    pub(crate) turn: Turn,
    /// The one page shown, full screen.
    pub(crate) only: Option<usize>,
}

impl Frame {
    /// Page `i` in the window, device px.
    pub(crate) fn page(&self, i: usize) -> Rect {
        moved(self.col.rects[i], self.origin)
    }

    /// The pages any part of which is in view.
    pub(crate) fn shown(&self) -> Range<usize> {
        if let Some(i) = self.only {
            return i..i + 1;
        }
        let b = self.lay.device_view();
        pagecolumn::visible(&self.col, b.y - self.origin.1, b.height)
    }

    /// The part of the plane of page `i`, upright `size` points, in view, in its upright
    /// points: left, top, right, bottom.
    pub(crate) fn in_view(&self, i: usize, size: (f32, f32)) -> [f32; 4] {
        let (v, p) = (self.lay.device_view(), self.page(i));
        let at = |a: i32, o: i32| (f64::from(a - o) / self.scale) as f32;
        let shown = [
            at(v.x, p.x),
            at(v.y, p.y),
            at(v.right(), p.x),
            at(v.bottom(), p.y),
        ];
        self.turn.boxed_back(size, shown)
    }

    /// Box `b` (upright points) of page `i`, upright `size` points, in the window, device px,
    /// its edges rounded out.
    pub(crate) fn on_page(&self, i: usize, size: (f32, f32), b: [f32; 4]) -> Rect {
        on_page(self.page(i), self.scale, self.turn.boxed(size, b))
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

/// Hashes `boxes` with their length, so two lists run together hash apart.
fn hash_boxes(boxes: &[[f32; 4]], h: &mut impl Hasher) {
    boxes.len().hash(h);
    boxes.iter().for_each(|b| b.map(f32::to_bits).hash(h));
}

pub(crate) fn need(f: &Frame, i: usize, size: (f32, f32)) -> Option<[u32; 4]> {
    let r = f.page(i);
    let (pw, ph) = proto::page_px(size, f.scale as f32);
    let seen =
        (r.intersect(&f.lay.device_view())).intersect(&Rect::new(r.x, r.y, pw as i32, ph as i32));
    (!seen.is_empty()).then(|| {
        [
            (seen.x - r.x) as u32,
            (seen.y - r.y) as u32,
            seen.width as u32,
            seen.height as u32,
        ]
    })
}

/// Box `b` (points) of a page at `r` drawn `scale` device px per point, device px, its edges
/// rounded out.
fn on_page(r: Rect, scale: f64, b: [f32; 4]) -> Rect {
    let px = |v: f32, f: fn(f64) -> f64| f(f64::from(v) * scale) as i32;
    let (x0, y0) = (px(b[0], f64::floor), px(b[1], f64::floor));
    let (x1, y1) = (px(b[2], f64::ceil), px(b[3], f64::ceil));
    Rect::new(r.x + x0, r.y + y0, x1 - x0, y1 - y0)
}

pub(crate) fn moved(r: Rect, (dx, dy): (i32, i32)) -> Rect {
    Rect::new(r.x + dx, r.y + dy, r.width, r.height)
}

/// The pages at `scale` device px per point, `gap` and `margin` device px apart and round.
fn column(sizes: &[(f32, f32)], spread: Spread, scale: f64, gap: i32, margin: i32) -> Column {
    let pt = |px: i32| (f64::from(px) / scale) as f32;
    pagecolumn::pages(sizes, spread, scale, pt(gap), pt(margin))
}

/// Device px per point for `zoom` in `area` (logical) at `d` device px per logical px; a fitted
/// column that outgrows the view's height leaves room for the scrollbar, `bar` logical px.
fn scale_for(
    zoom: Zoom,
    spread: Spread,
    sizes: &[(f32, f32)],
    area: Rect,
    d: f64,
    (gap, margin): (i32, i32),
    bar: i32,
) -> f64 {
    let px = POINT * d;
    let tall: f64 = sizes.iter().map(|p| f64::from(p.1)).sum();
    let max = max_ratio(sizes, tall, d);
    let device = area.scaled_by(d);
    let (w, h) = (device.width, device.height);
    let spine = match spread {
        Spread::One => 0,
        Spread::Two => gap,
    };
    let fit = |w: i32| match zoom {
        Zoom::Page => {
            let room = (w - 2 * margin - spine, h - 2 * margin);
            pagecolumn::fit_page(sizes, spread, room, 0.0, 0.0)
        }
        _ => pagecolumn::fit_width(sizes, spread, w - 2 * margin - spine, 0.0, 0.0),
    };
    let ratio = match zoom {
        Zoom::Ratio(r) => r,
        Zoom::Width | Zoom::Page => {
            let mut scale = fit(w);
            if column(sizes, spread, scale, gap, margin).size.1 > h {
                scale = fit(w - imageview::device(bar, d));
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
    let Some(i) = pagecolumn::near(before, x, y).filter(|&i| i < after.rects.len()) else {
        return (x, y);
    };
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
    pub(crate) fn d(&self) -> f64 {
        self.fraction.unwrap_or(f64::from(self.scale))
    }

    fn chrome_s(&self) -> i32 {
        self.fraction
            .map_or(self.scale, |d| (d.round() as i32).max(1))
    }

    /// The page area laid out at the zoom, the scroller sized to the column. When the scale
    /// changed since the last layout, the page under the anchor stays where it was.
    pub(crate) fn frame(&mut self, ctx: &Ctx) -> Option<Frame> {
        if self.full {
            return self.full_frame(ctx);
        }
        let (sizes, turn) = self.doc.as_ref().map(|d| (&d.shown, d.turn))?;
        let area = self.page_area(ctx);
        let d = self.d();
        let cm = ctx.theme.controls();
        let paint = Paint {
            s: self.chrome_s(),
            ..ctx.theme.paint()
        };
        let reach = pagecolumn::reach(&paint);
        let space = imageview::device(SPACE, d);
        let gap = space + reach.top + reach.bottom;
        let margin = space + reach.left.max(reach.right).max(reach.top).max(reach.bottom);
        let spread = self.spread;
        let scale = scale_for(self.zoom, spread, sizes, area, d, (gap, margin), cm.scroll);
        let col = column(sizes, spread, scale, gap, margin);
        self.pages.size = (col.size.0.max(1) as u32, col.size.1.max(1) as u32);
        let lay = imageview::layout_at(&self.pages, area, self.scale, d, &cm);
        if let Some(old) = self.laid.filter(|o| o.scale != scale) {
            let before = column(sizes, spread, old.scale, old.gap, old.margin);
            let (b, nb) = (old.view, lay.device_view());
            // The anchor is in the old layout's device px; the window's grow by `d / old.d`.
            let k = d / old.d;
            let (at, now) = match self.anchor {
                Some(a) => (a, (imageview::device(a.0, k), imageview::device(a.1, k))),
                None => ((b.x + b.width / 2, b.y), (nb.x + nb.width / 2, nb.y)),
            };
            let o = origin_in(b, old.size, (self.pages.left, self.pages.top));
            let (x, y) = moved_point(&before, &col, (at.0 - o.0, at.1 - o.1));
            self.pages.left = x - (now.0 - nb.x);
            self.pages.top = y - (now.1 - nb.y);
        }
        self.anchor = None;
        self.pages.pan(0, 0, &lay);
        let origin = self.pages.origin(&lay);
        self.laid = Some(Laid {
            scale,
            d,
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
            turn,
            only: None,
        })
    }

    /// The zoom as a ratio to 100%, for the status bar.
    pub(crate) fn ratio(&mut self, ctx: &Ctx) -> Option<f64> {
        let f = self.frame(ctx)?;
        Some(f.scale / (POINT * self.d()))
    }

    /// Zoom to `zoom`, keeping the page under logical point `at` (the view's top middle when
    /// `None`) in place.
    pub(crate) fn set_zoom(&mut self, zoom: Zoom, at: Option<(i32, i32)>) {
        self.zoom = zoom;
        let d = self.d();
        self.anchor = at.map(|(x, y)| (imageview::device(x, d), imageview::device(y, d)));
    }

    /// One zoom step in (`up`) or out round logical point `at`.
    pub(crate) fn zoom_step(&mut self, up: bool, at: Option<(i32, i32)>, ctx: &Ctx) {
        let (Some(ratio), Some(max)) = (self.ratio(ctx), self.max_zoom()) else {
            return;
        };
        self.set_zoom(Zoom::Ratio(step(ratio, up, max)), at);
    }

    fn max_zoom(&self) -> Option<f64> {
        let sizes = &self.doc.as_ref()?.shown;
        let tall: f64 = sizes.iter().map(|p| f64::from(p.1)).sum();
        Some(max_ratio(sizes, tall, self.d()))
    }

    /// Whether a zoom step in and a step out would change the zoom. A fitted zoom reads its
    /// ratio from the last layout, so the main window's draw resyncs the menus after it.
    pub(crate) fn zoom_room(&self) -> (bool, bool) {
        let Some(max) = self.max_zoom() else {
            return (false, false);
        };
        let ratio = match (self.zoom, self.laid) {
            (Zoom::Ratio(r), _) => held(r, max),
            (_, Some(l)) => l.scale / (POINT * l.d),
            (_, None) => return (true, true),
        };
        const EPS: f64 = 1e-6;
        (
            step(ratio, true, max) > ratio + EPS,
            step(ratio, false, max) < ratio - EPS,
        )
    }

    /// View > Rotate Left or Right: every page a quarter turn further, the current page at the
    /// view's top. Pictures drawn at the old turn are dropped.
    pub(crate) fn rotate(&mut self, right: bool, ctx: &Ctx) {
        let Some(doc) = self.doc.as_mut() else {
            return;
        };
        doc.set_turn(match right {
            true => doc.turn.right(),
            false => doc.turn.left(),
        });
        self.cache.clear();
        self.relaid(ctx);
    }

    /// View > Two-Page View: two pages to a row, or one again, the current page at the view's
    /// top.
    pub(crate) fn toggle_spread(&mut self, ctx: &Ctx) {
        self.spread = match self.spread {
            Spread::One => Spread::Two,
            Spread::Two => Spread::One,
        };
        self.relaid(ctx);
    }

    /// The column laid out afresh, so nothing keeps its place from the old layout.
    fn relaid(&mut self, ctx: &Ctx) {
        self.laid = None;
        if let Some(b) = &mut self.back {
            b.place = None;
        }
        self.anchor = None;
        self.pages.left = 0;
        self.go_to(self.current, ctx);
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
        self.follow_head = false;
        self.set_current(i, ctx);
    }

    /// Names page `i` the current page: the field, the status bar and the thumbnails follow.
    fn set_current(&mut self, i: usize, ctx: &Ctx) {
        self.current = i;
        self.field.set(i32::try_from(i + 1).unwrap_or(i32::MAX));
        self.reveal_thumb(ctx);
    }

    /// The view scrolled: the page filling most of it is the current page, and a selection's
    /// end waiting on its page's text no longer pulls the view back to it.
    pub(crate) fn scrolled(&mut self, ctx: &Ctx) {
        self.follow_head = false;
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
        let moved = (self.pages).pan(0, imageview::device(rows * WHEEL_STEP, self.d()), &f.lay);
        if moved {
            self.scrolled(ctx);
        }
        moved
    }

    /// The page area, and the asks for what it lacks ([`Viewer::ask_pages`]). Ground and pages
    /// are drawn in device px; with a layer the canvas leaves the view clear for
    /// [`Viewer::draw_layer_pages`] and draws only the scrollbars.
    pub(crate) fn draw_pages(&mut self, c: &mut Canvas, ctx: &Ctx, wants: &mut Vec<Ask>) {
        self.layer_at = None;
        self.layer_key = None;
        let Some(f) = self.frame(ctx) else {
            let area = self.page_area(ctx);
            let cs = &ctx.theme.colors;
            let msg = self.blank_text();
            let px = ctx.theme.fonts.size_px;
            imageview::draw_message(c, &ctx.text, area, &msg, (cs.window, cs.window_text), px);
            return;
        };
        self.ask_pages(&f, wants);
        match self.fraction {
            Some(_) => {
                self.layer_at = Some(f.lay.view);
                self.layer_key = Some(self.column_key(&f));
                c.clear_rect(f.lay.view);
            }
            None => c.with_clip(f.lay.view, |c| self.draw_column(c, ctx, &f, (0, 0))),
        }
        if self.full {
            return;
        }
        let paint = Paint {
            s: 1,
            ..ctx.theme.paint()
        };
        imageview::draw_bars(c, &paint, &self.pages, &f.lay);
    }

    /// The window's layer: the ground and the pages at the output's own device px.
    pub(crate) fn draw_layer_pages(&mut self, c: &mut Canvas, ctx: &Ctx) {
        if self.layer_at.is_none() {
            return;
        }
        if let Some(f) = self.frame(ctx) {
            let b = f.lay.device_view();
            self.draw_column(c, ctx, &f, (b.x, b.y));
        }
    }

    /// What [`Viewer::draw_column`] draws for `f`, hashed: the document, where the column sits,
    /// its turn, and per page in view its rect, whether it failed, which picture of it shows
    /// where, its hits and its pick.
    fn column_key(&mut self, f: &Frame) -> u64 {
        let mut h = std::hash::DefaultHasher::new();
        let b = f.lay.device_view();
        (self.generation, f.origin, f.gap, f.scale.to_bits(), f.turn).hash(&mut h);
        (b.x, b.y, b.width, b.height, self.chrome_s(), self.full).hash(&mut h);
        self.find_hits(f.shown());
        for i in f.shown() {
            let page = i as u32;
            let r = f.page(i);
            (page, self.failed.contains(&page)).hash(&mut h);
            (r.x, r.y, r.width, r.height).hash(&mut h);
            (self.picture(f, i))
                .map(|(p, at)| (p.scale.to_bits(), p.rect, (at.x, at.y, at.width, at.height)))
                .hash(&mut h);
            hash_boxes(self.hit_boxes(page), &mut h);
            hash_boxes(&self.picked_boxes(page), &mut h);
        }
        h.finish()
    }

    /// The picture page `i` of `f` shows and its rect in the window, device px: the piece drawn
    /// at the zoom, else one at another zoom stretched over its place ([`view::Cache::stand_in`]).
    /// None when nothing of the page is in view or drawn yet.
    fn picture(&mut self, f: &Frame, i: usize) -> Option<(&view::Piece, Rect)> {
        let need = need(f, i, self.doc.as_ref()?.shown[i])?;
        let (r, sc, page) = (f.page(i), f.scale as f32, i as u32);
        if self.cache.find(page, sc, need).is_none() {
            let p = self.cache.stand_in(page, sc, need)?;
            let [x0, y0, x1, y1] = p.edges_at(sc).map(|v| v as i32);
            return Some((p, Rect::new(r.x + x0, r.y + y0, x1 - x0, y1 - y0)));
        }
        let p = self.cache.find(page, sc, need)?;
        let [x, y, w, h] = p.rect.map(|v| v as i32);
        Some((p, Rect::new(r.x + x, r.y + y, w, h)))
    }

    /// The asks for what the pages in view lack at the zoom, then for the top of the next page.
    fn ask_pages(&mut self, f: &Frame, wants: &mut Vec<Ask>) {
        let sizes = &self.doc.as_ref().expect("a document").shown;
        let sc = f.scale as f32;
        let b = f.lay.device_view();
        let view = (b.width as u32, b.height as u32);
        let shown = f.shown();
        let bytes = |r: [u32; 4]| u64::from(r[2]) * u64::from(r[3]) * 4;
        let area = |r: [u32; 4]| u64::from(r[2]) * u64::from(r[3]);
        // The pages in view share three quarters of the cache; the quarter left over holds the
        // sidebar's thumbnails. Each band gets its part in view and an equal share of the rest,
        // worked out from every page shown so a band keeps its size as another lands.
        let needs: Vec<(usize, [u32; 4])> = (shown.clone())
            .filter(|i| !self.failed.contains(&(*i as u32)))
            .filter_map(|i| Some((i, need(f, i, sizes[i])?)))
            .collect();
        let budget = view::CACHE_BYTES as u64 * 3 / 4;
        let spare = (budget / 4).saturating_sub(needs.iter().map(|(_, n)| area(*n)).sum());
        let share = spare / needs.len().max(1) as u64;
        let mut in_view = 0;
        for (i, need) in needs {
            if let Some(p) = self.cache.find(i as u32, sc, need) {
                in_view += bytes(p.rect);
                continue;
            }
            let rect = piece(sizes[i], f.scale, need, view, area(need) + share);
            in_view += bytes(rect);
            wants.push(Ask {
                page: i as u32,
                scale: sc,
                rect,
                turn: f.turn,
            });
        }
        let next = shown.end;
        if next < sizes.len() && !self.failed.contains(&(next as u32)) {
            let (pw, ph) = proto::page_px(sizes[next], sc);
            let need = [0, 0, pw, ph.min(b.height.max(1) as u32)];
            let rect = piece(sizes[next], f.scale, need, view, proto::MAX_AREA);
            // A next page that cannot sit in the cache beside the pages in view would evict them.
            if self.cache.find(next as u32, sc, need).is_none() && in_view + bytes(rect) <= budget {
                wants.push(Ask {
                    page: next as u32,
                    scale: sc,
                    rect,
                    turn: f.turn,
                });
            }
        }
    }

    /// The ground and the pages of `f`, its device px moved back by `shift`: (0, 0) on the
    /// canvas, the view's top-left in the layer. A page not yet drawn at the zoom shows its
    /// picture at another zoom stretched ([`view::Cache::stand_in`]).
    fn draw_column(&mut self, c: &mut Canvas, ctx: &Ctx, f: &Frame, (sx, sy): (i32, i32)) {
        let paint = Paint {
            s: self.chrome_s(),
            ..ctx.theme.paint()
        };
        let back = |r: Rect| Rect::new(r.x - sx, r.y - sy, r.width, r.height);
        let device_px = imageview::device(ctx.theme.fonts.size_px as i32, self.d()) as u32;
        let message = tr!("page-failed");
        if let Some(i) = f.only {
            c.in_device_px(|c| c.fill_rect(back(f.lay.device_view()), BLACK));
            let failed = self.failed.contains(&(i as u32));
            let msg = failed.then_some((&*ctx.text, message.as_str(), device_px));
            let picture = match failed {
                true => None,
                false => self.picture(f, i).map(|(p, at)| (&p.canvas, back(at))),
            };
            // A page still being drawn stays black, so dark slides do not flash white.
            if failed || picture.is_some() {
                pagecolumn::draw_sheet(c, &paint, back(f.page(i)), picture, msg);
            }
            return;
        }
        self.find_hits(f.shown());
        c.in_device_px(|c| draw_workspace(c, &paint, back(f.lay.device_view())));
        for i in f.shown() {
            let r = f.page(i);
            if self.failed.contains(&(i as u32)) {
                let msg = Some((&*ctx.text, message.as_str(), device_px));
                pagecolumn::draw_page(c, &paint, back(r), None, msg);
                continue;
            }
            let picture = self.picture(f, i).map(|(p, at)| (&p.canvas, back(at)));
            pagecolumn::draw_page(c, &paint, back(r), picture, None);
            let size = self.doc.as_ref().expect("a document").pages[i];
            let hits = self.hit_boxes(i as u32);
            if !hits.is_empty() {
                let boxes: Vec<Rect> = (hits.iter())
                    .map(|b| back(f.on_page(i, size, *b)))
                    .collect();
                pagecolumn::draw_hits(c, &paint, back(r), &boxes);
            }
            let picked = self.picked_boxes(i as u32);
            if !picked.is_empty() {
                let boxes: Vec<Rect> = picked
                    .iter()
                    .map(|b| back(f.on_page(i, size, *b)))
                    .collect();
                pagecolumn::draw_highlight(c, back(r), &boxes);
            }
        }
    }

    pub(crate) fn blank_text(&self) -> String {
        match &self.blank {
            Blank::Nothing => tr!("no-document"),
            Blank::Opening => String::new(),
            Blank::Locked => tr!("protected"),
            Blank::Failed(e) => e.clone(),
        }
    }

    /// The document as a node holding a node per page in view, each named by its number and
    /// holding its text once read ([`Viewer::access_text`]).
    pub(crate) fn access_pages(&mut self, tree: &mut Tree, ctx: &Ctx) -> accesskit::NodeId {
        let name = (self.path.as_deref())
            .and_then(Path::file_name)
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let Some(f) = self.frame(ctx) else {
            let area = self.page_area(ctx);
            let doc = pagecolumn::access(tree, ROOT, area, &name, &[], |_| String::new());
            let text = self.blank_text();
            if !text.is_empty() {
                let mut n = access::static_text(area, &text, true);
                n.set_live(accesskit::Live::Polite);
                tree.push(doc, "blank", n);
            }
            return doc;
        };
        let d = self.d();
        let logical = |r: Rect| {
            let (down, up) = (
                |v: i32| (f64::from(v) / d).floor() as i32,
                |v: i32| (f64::from(v) / d).ceil() as i32,
            );
            let (x, y) = (down(r.x), down(r.y));
            Rect::new(x, y, up(r.right()) - x, up(r.bottom()) - y)
        };
        let shown: Vec<(usize, Rect)> = (f.shown())
            .map(|i| (i, logical(f.page(i)).intersect(&f.lay.view)))
            .collect();
        let doc = pagecolumn::access(tree, ROOT, f.lay.view, &name, &shown, |i| {
            tr!("page-name", number = (i + 1).to_string())
        });
        self.access_text(tree, doc, &f, &shown);
        doc
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_zoom_keeps_the_same_place_on_the_same_page() {
        let sizes = [(100.0, 200.0), (100.0, 200.0)];
        let before = column(&sizes, Spread::One, 1.0, 10, 10);
        let after = column(&sizes, Spread::One, 2.0, 10, 10);
        let r = before.rects[1];
        let (x, y) = moved_point(&before, &after, (r.x + 50, r.y + 100));
        let to = after.rects[1];
        assert_eq!((x, y), (to.x + 100, to.y + 200), "the middle of page 2");
    }

    #[test]
    fn a_fitted_width_leaves_room_for_the_scrollbar_once_the_column_overflows() {
        let one = [(100.0, 50.0)];
        let area = Rect::new(0, 0, 220, 400);
        let wide = scale_for(Zoom::Width, Spread::One, &one, area, 1.0, (10, 10), 16);
        assert!(
            (wide - 2.0).abs() < 1e-9,
            "200 px of page across 220 less the margins"
        );
        let many = [(100.0, 50.0); 20];
        let narrow = scale_for(Zoom::Width, Spread::One, &many, area, 1.0, (10, 10), 16);
        assert!(
            (narrow - 1.84).abs() < 1e-9,
            "the scrollbar's 16 px taken off"
        );
    }
}
