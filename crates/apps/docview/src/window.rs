//! The main window's layout, drawing and accessible names.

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
            .layout(&ctx.text, ctx.theme.fonts.size_px, self.client(ctx), &ctx.theme.controls())
            .reaching(ctx.menu_within())
    }

    /// The client between the toolbar or the command bar and the status bar.
    pub(crate) fn middle(&self, ctx: &Ctx) -> Rect {
        let c = self.client(ctx);
        let top = (self.chrome(ctx).map(|ch| ch.bottom))
            .or_else(|| self.cmdbar_layout(ctx).map(|l| l.bar.bottom()))
            .unwrap_or(0);
        let bottom = match self.bars.status_bar && !self.full {
            true => statusbar::height(&ctx.theme.controls()),
            false => 0,
        };
        Rect::new(c.x, top, c.width, (c.height - top - bottom).max(0))
    }

    pub(crate) fn page_area(&self, ctx: &Ctx) -> Rect {
        let m = self.middle(ctx);
        let left = self.side_layout(ctx).map_or(m.x, |l| l.frame.right());
        Rect::new(left, m.y, (m.right() - left).max(0), m.height)
    }

    pub(crate) fn draw_main(&mut self, c: &mut Canvas, ctx: &Ctx) {
        self.scale = c.scale();
        self.cache.draws();
        let paint = ctx.theme.paint();
        if let Some(page) = self.resume.take() {
            self.go_to(page, ctx);
        }
        self.come_back(ctx);
        if let Some(page) = self.to_reveal.take() {
            self.reveal(page, ctx);
        }
        let pages = self.frame(ctx).map(|f| f.lay.view).unwrap_or_default();
        for r in self.client(ctx).around(&pages) {
            c.fill_rect(r, ctx.theme.colors.button_face);
        }
        let mut wants = Vec::new();
        self.draw_pages(c, ctx, &mut wants);
        self.draw_side(c, ctx, &mut wants);
        let (shown, in_view) = self.frame(ctx).map_or((0..0, Vec::new()), |f| {
            let shown = f.shown();
            let sizes = &self.doc.as_ref().expect("a document").pages;
            let in_view = shown.clone().map(|i| f.in_view(i, sizes[i])).collect();
            (shown, in_view)
        });
        self.shown = shown.start as u32..shown.end as u32;
        self.in_view = in_view;
        self.reader = ctx.reader;
        // Go to Page and a fitted zoom's room to step come from this layout; the bars below
        // draw them.
        self.fit_field(ctx);
        self.sync_menus();
        // A menu the compositor dismissed empties `command_menu` without an event here.
        self.tools.bar.more_held = self.command_menu.is_some();
        let jobs: Vec<Job> = (wants.into_iter().map(Job::Draw)).chain(self.text_jobs()).collect();
        self.want(jobs);
        let px = ctx.theme.fonts.size_px;
        if let Some((bar, r)) = self.status(ctx) {
            statusbar::draw(c, &ctx.text, &paint, &bar, r, px);
        }
        self.draw_toolbar(c, ctx, &paint);
        if self.menu_shown(ctx) {
            let lay = self.bar_layout(ctx);
            self.bar.draw(c, &ctx.text, &ctx.theme, &lay);
        }
        self.draw_tip(c, ctx);
    }

    /// Hands the renderer the pictures the draw lacked and the pages' text, most wanted first,
    /// when they changed.
    fn want(&mut self, mut jobs: Vec<Job>) {
        let mut seen = HashSet::new();
        jobs.retain(|j| {
            seen.insert(match *j {
                Job::Draw(a) => (a.page, Some((a.scale.to_bits(), a.rect))),
                Job::Text(page) => (page, None),
            })
        });
        if jobs == self.wants {
            return;
        }
        if let Some(w) = &self.worker {
            w.want(jobs.clone(), self.seen);
        }
        self.wants = jobs;
    }

    /// The file being opened, also while a document shows.
    pub(crate) fn opening_text(&self) -> Option<String> {
        let first = self.path.as_ref().filter(|_| self.blank == Blank::Opening);
        let name = self.opening.as_ref().or(first)?.file_name()?;
        Some(tr!("opening", name = name.to_string_lossy().into_owned()))
    }

    /// The status bar's texts: what runs, else the current page of the count, and the zoom.
    pub(crate) fn status_texts(&mut self, ctx: &Ctx) -> [String; 2] {
        let n = self.page_count();
        let runs = self.saving_text().or_else(|| self.opening_text()).or_else(|| self.text_job());
        let Some(ratio) = self.ratio(ctx) else {
            return [runs.unwrap_or_default(), String::new()];
        };
        let page = || {
            reprisekit::kit_tr!("printpreview-page", page = (self.current + 1).min(n), pages = n)
        };
        [runs.unwrap_or_else(page), tr!("zoom", percent = (ratio * 100.0).round().to_string())]
    }

    pub(crate) fn status(&mut self, ctx: &Ctx) -> Option<(StatusBar, Rect)> {
        if !self.bars.status_bar || self.full {
            return None;
        }
        let [page, zoom] = self.status_texts(ctx);
        let panel =
            |text: String, width: i32| Panel { text, width, pad: statusbar::TEXT_PAD, icon: None };
        let bar = StatusBar {
            panels: vec![panel(page, 0), panel(zoom, ZOOM_PANEL)],
            grip: !ctx.maximized,
            slider: None,
        };
        let h = statusbar::height(&ctx.theme.controls());
        Some((bar, Rect::new(0, ctx.size.1 - h, ctx.size.0, h)))
    }

    pub(crate) fn access_main(&mut self, tree: &mut Tree, ctx: &Ctx) {
        let menus = match self.menu_shown(ctx) {
            true => self.bar.access(&self.bar_layout(ctx), tree, ROOT),
            false => None,
        };
        let (command, field) = self.access_toolbar(tree, ctx);
        let side = self.access_side(tree, ctx);
        let pages = self.access_pages(tree, ctx);
        if let Some((bar, r)) = self.status(ctx) {
            statusbar::access(&bar, r, ctx.theme.text, tree, ROOT);
        }
        let popup = self.command_menu.as_ref().map(|p| p.access(tree, ROOT));
        let focus = match self.focus {
            Focus::Commands => command.unwrap_or(pages),
            Focus::Field => field.unwrap_or(pages),
            Focus::Side => side.unwrap_or(pages),
            Focus::Pages => pages,
        };
        tree.set_focus(popup.or(menus).unwrap_or(focus));
    }
}
