//! The main window: the menu bar, the toolbar, the sidebar and the page area side by side, and
//! the status bar, drawn and named.

use super::*;
use reprisekit::access::ROOT;
use reprisekit::controls::menubar;
use reprisekit::controls::statusbar::{self, Panel, StatusBar};

/// The status bar's zoom panel, logical px.
const ZOOM_PANEL: i32 = 70;

impl Viewer {
    pub(crate) fn client(&self, ctx: &Ctx) -> Rect {
        Rect::new(0, 0, ctx.size.0, ctx.size.1)
    }

    pub(crate) fn bar_layout(&self, ctx: &Ctx) -> menubar::Layout {
        self.bar
            .layout(
                &ctx.text,
                ctx.theme.fonts.size_px,
                self.client(ctx),
                &ctx.theme.controls(),
            )
            .reaching(ctx.menu_within())
    }

    /// The client between the toolbar and the status bar.
    pub(crate) fn middle(&self, ctx: &Ctx) -> Rect {
        let c = self.client(ctx);
        let top = self.chrome(ctx).bottom;
        let bottom = match self.status_bar {
            true => statusbar::height(&ctx.theme.controls()),
            false => 0,
        };
        Rect::new(c.x, top, c.width, (c.height - top - bottom).max(0))
    }

    /// The page area: the middle right of the sidebar.
    pub(crate) fn page_area(&self, ctx: &Ctx) -> Rect {
        let m = self.middle(ctx);
        let left = self.side_layout(ctx).map_or(m.x, |l| l.frame.right());
        Rect::new(left, m.y, (m.right() - left).max(0), m.height)
    }

    pub(crate) fn draw_main(&mut self, c: &mut Canvas, ctx: &Ctx) {
        self.scale = c.scale().max(1);
        let paint = Paint {
            s: 1,
            ..ctx.theme.paint()
        };
        c.fill_rect(self.client(ctx), ctx.theme.colors.button_face);
        let mut wants = Vec::new();
        self.draw_pages(c, ctx, &mut wants);
        self.draw_side(c, ctx, &mut wants);
        self.want(wants);
        let px = ctx.theme.fonts.size_px;
        if let Some((bar, r)) = self.status(ctx) {
            statusbar::draw(c, &ctx.text, &paint, &bar, r, px);
        }
        self.draw_toolbar(c, ctx, &paint);
        let lay = self.bar_layout(ctx);
        self.bar.draw(c, &ctx.text, &ctx.theme, &lay);
        self.draw_tip(c, ctx);
    }

    /// Hands the renderer the pictures the draw lacked, most wanted first, when they changed;
    /// none while another file opens, whose renderer would draw them.
    fn want(&mut self, mut asks: Vec<Ask>) {
        if self.opening.is_some() {
            return;
        }
        let mut seen = Vec::with_capacity(asks.len());
        asks.retain(|a| {
            let new = !seen.contains(a);
            seen.push(*a);
            new
        });
        let wants: Vec<Want<Ask>> = asks.into_iter().map(|ask| Want { key: ask, ask }).collect();
        if wants == self.wants {
            return;
        }
        if let Some(w) = &self.worker {
            w.want(wants.clone(), self.seen);
        }
        self.wants = wants;
    }

    /// The status bar's texts: the current page of the count, and the zoom.
    pub(crate) fn status_texts(&mut self, ctx: &Ctx) -> [String; 2] {
        let n = self.page_count();
        let Some(ratio) = self.ratio(ctx) else {
            return [String::new(), String::new()];
        };
        [
            tr!(
                "status-page",
                page = (self.current + 1).min(n).to_string(),
                count = n.to_string()
            ),
            tr!("zoom", percent = (ratio * 100.0).round().to_string()),
        ]
    }

    pub(crate) fn status(&mut self, ctx: &Ctx) -> Option<(StatusBar, Rect)> {
        if !self.status_bar {
            return None;
        }
        let [page, zoom] = self.status_texts(ctx);
        let panel = |text: String, width: i32| Panel {
            text,
            width,
            pad: statusbar::TEXT_PAD,
            icon: None,
        };
        let bar = StatusBar {
            panels: vec![panel(page, 0), panel(zoom, ZOOM_PANEL)],
            grip: !ctx.maximized,
        };
        let h = statusbar::height(&ctx.theme.controls());
        Some((bar, Rect::new(0, ctx.size.1 - h, ctx.size.0, h)))
    }

    pub(crate) fn access_main(&mut self, tree: &mut Tree, ctx: &Ctx) {
        let menus = self.bar.access(&self.bar_layout(ctx), tree, ROOT);
        let field = self.access_toolbar(tree, ctx);
        let side = self.access_side(tree, ctx);
        let pages = self.access_pages(tree, ctx);
        if let Some((bar, r)) = self.status(ctx) {
            statusbar::access(&bar, r, ctx.theme.text, tree, ROOT);
        }
        let focus = match self.focus {
            Focus::Field => field,
            Focus::Side => side.unwrap_or(pages),
            Focus::Pages => pages,
        };
        tree.set_focus(menus.unwrap_or(focus));
    }
}
