//! The main window's edit box: its font, layout, status bar, drawing and access tree.

use super::*;

pub(crate) const EDIT_PX: u32 = 13;
/// The status bar's fixed panels at 100% text: the caret's line and column (its least width,
/// see [`fit_panel_w`]), the line ends ("CRLF"), the encoding (its least width) and the zoom
/// ("500%" clear of the grip).
const POSITION_PANEL_W: i32 = 140;
const LINE_END_PANEL_W: i32 = 56;
const ENCODING_PANEL_W: i32 = 130;
/// The encoding's place among [`Notepad::status`]'s panels.
pub(crate) const ENCODING_PANEL: usize = 3;
const ZOOM_PANEL_W: i32 = 76;

/// What picks the part of the text the text area shows: how many rows fit, how wide it is and the
/// width they wrap at.
pub(crate) type Shape = (usize, i32, Option<i32>);

/// A field at 100% text that holds `widest`, at least `least` wide.
fn fit_panel_w(ctx: &Ctx, widest: &str, least: i32) -> i32 {
    let (px, u) = (ctx.theme.fonts.size_px, ctx.theme.text);
    let fit = statusbar::fit_width(&ctx.text, widest, px, statusbar::TEXT_PAD, u);
    fit.max(least)
}

/// The text box's font, set in its italic face for an italic pick.
pub(crate) struct EditFont {
    text: TextRenderer,
    italic: bool,
}

impl EditFont {
    pub(crate) fn get(&self) -> &TextRenderer {
        match self.italic {
            true => self.text.italic(),
            false => &self.text,
        }
    }
}

/// The font `s` names; with no family named, the fixed-pitch face plain text is set in.
pub(crate) fn edit_font(s: &Settings) -> EditFont {
    use reprisekit::theme::FontConfig;
    let text = match s.font.is_empty() {
        true => TextRenderer::monospace(EDIT_PX),
        false => TextRenderer::load(&FontConfig {
            family: vec![s.font.clone()],
            size_px: EDIT_PX,
            antialias: true,
            ..FontConfig::default()
        }),
    };
    EditFont {
        text,
        italic: s.italic,
    }
}

/// The family a font with no family named is set in: the first of
/// [`reprisekit::text::MONOSPACE`] installed.
pub(crate) fn default_family(families: &[String]) -> Option<&str> {
    reprisekit::text::MONOSPACE
        .into_iter()
        .find(|f| families.iter().any(|g| g == f))
}

/// Time/Date's stamp: the time as the LC_TIME locale writes it (12- or 24-hour), then its
/// short date.
pub(crate) fn local_stamp(secs: i64) -> String {
    use reprisefs::locale;
    let tm = locale::localtime(secs);
    format!("{} {}", locale::short_time(&tm), locale::short_date(&tm))
}

/// What the main window shows: kept over an event, so the answer can name what differs after it
/// ([`Notepad::name_changed`]).
#[derive(PartialEq)]
pub(crate) struct MainShown {
    edit: multiedit::Shown,
    status: Option<(StatusBar, Rect)>,
    /// The menu title the pointer lights.
    title: Option<usize>,
    /// A menu or the menu bar has the keys.
    menu: bool,
    underline: bool,
    drop: Option<multiedit::Pos>,
}

impl Notepad {
    /// Notes that `ctx` is aimed at `win`, and the main window's size when it is the main one.
    pub(crate) fn aim(&mut self, win: WinId, ctx: &Ctx) {
        self.aimed = win;
        if win == MAIN {
            self.main_size = Some(ctx.size);
        }
    }

    /// The main window's client area, also while `ctx` is aimed at a dialog.
    fn client(&self, ctx: &Ctx) -> Rect {
        let (w, h) = match self.main_size {
            Some(size) if self.aimed != MAIN => size,
            _ => ctx.size,
        };
        Rect::new(0, 0, w, h)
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

    /// The status bar reserves no space of its own, so the edit gives up its height here, under
    /// a `menu_h` menu bar.
    pub(crate) fn edit_height(&self, h: i32, menu_h: i32, bar_h: i32) -> i32 {
        let bar = if self.status_bar { bar_h } else { 0 };
        h - menu_h - bar
    }

    pub(crate) fn edit_rect(&self, ctx: &Ctx) -> Rect {
        let c = self.client(ctx);
        let cm = ctx.theme.controls();
        let menu_h = menubar::bar_h(&cm);
        Rect::new(
            c.x,
            c.y + menu_h,
            c.width,
            self.edit_height(c.height, menu_h, statusbar::height(&cm)),
        )
    }

    pub(crate) fn bar_text(&self) -> String {
        let line = self
            .edit
            .lines()
            .get(self.edit.caret().line)
            .map(String::as_str)
            .unwrap_or("");
        // Col counts characters, not bytes and not tab stops.
        tr!(
            "status-position",
            line = (self.file_line() + 1).to_string(),
            column = (self.file_col_before()
                + multiedit::char_col(line, self.edit.caret().col) as u64)
                .to_string(),
        )
    }

    pub(crate) fn edit_layout(&self, ctx: &Ctx) -> multiedit::Layout {
        multiedit::layout(
            self.mono.get(),
            &self.metrics,
            &self.edit,
            self.edit_rect(ctx),
            1,
        )
    }

    pub(crate) fn scroll_to_caret(&mut self, ctx: &Ctx) {
        let lay = self.edit_layout(ctx);
        self.view
            .follow(self.mono.get(), &self.metrics, &self.edit, &lay, 1);
    }

    /// After the text area's rows or width change (the status bar, a resize, the text size),
    /// scrolls the caret's row back into view if it was in view before, and the text's end back to
    /// the end of an area that has room for more. Main window only: `ctx` must hold its size.
    pub(crate) fn hold_caret(&mut self, ctx: &Ctx) {
        let lay = self.edit_layout(ctx);
        let shape = (lay.rows, lay.inner.width, lay.wrap);
        let caret = self.edit.caret();
        let row = (self.edit).row_of(self.mono.get(), &self.metrics, lay.wrap, caret);
        if let Some((was, shown)) = self.caret_seen
            && was != shape
        {
            if shown && row < self.view.top {
                self.view.top = row;
            } else if shown && row >= self.view.top + lay.rows {
                self.view.top = row + 1 - lay.rows;
            }
            self.view.scroll_lines(0, &lay);
            let (mono, m, edit) = (self.mono.get(), &self.metrics, &self.edit);
            if lay.hscroll.is_none() {
                self.view.left = 0;
            } else if self.view.scroll_across(0, mono, m, edit, &lay) && shown {
                self.view.follow(mono, m, edit, &lay, 1);
            }
        }
        let shown = (self.view.top..self.view.top + lay.rows).contains(&row);
        self.caret_seen = Some((shape, shown));
    }

    pub(crate) fn edit_key(&mut self, key: MultiKey, ctx: &Ctx) {
        self.edit.key(key, self.mono.get(), &self.metrics);
        self.scroll_to_caret(ctx);
    }

    pub(crate) fn insert_time_date(&mut self, ctx: &Ctx) {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let stamp = local_stamp(now);
        self.edit.paste(&stamp);
        self.scroll_to_caret(ctx);
    }

    /// Scrolls the text `by` rows; past either end of a page of a file shown a page at a time
    /// the next page in that direction shows from its near end.
    pub(crate) fn scroll(&mut self, by: i64, ctx: &Ctx) -> bool {
        let lay = self.edit_layout(ctx);
        if self.view.scroll_lines(by, &lay) {
            return true;
        }
        let Some((page, count)) = self.paged.as_ref().map(|p| (p.page, p.count())) else {
            return false;
        };
        let turned = match by.signum() {
            1 if page + 1 < count => self.turn_to(page + 1, paged::At::Top),
            -1 if page > 0 => self.turn_to(page - 1, paged::At::Bottom),
            _ => false,
        };
        if turned {
            self.scroll_to_caret(ctx);
        }
        turned
    }

    /// The scrollbars' corner while it holds the window's size grip: no status bar holds one
    /// and the window is not maximized.
    pub(crate) fn corner_grip(&self, el: &multiedit::Layout, ctx: &Ctx) -> Option<Rect> {
        el.corner().filter(|_| !ctx.maximized && !self.status_bar)
    }

    pub(crate) fn draw_main(&self, c: &mut Canvas, ctx: &Ctx) {
        let cs = &ctx.theme.colors;
        let paint = Paint {
            s: 1,
            ..ctx.theme.paint()
        };
        let el = self.edit_layout(ctx);
        for r in self.client(ctx).around(&el.frame) {
            c.fill_rect(r, cs.button_face);
        }
        multiedit::draw(
            c,
            self.mono.get(),
            &paint,
            &self.metrics,
            &self.edit,
            self.view,
            &el,
            // Find's window keeps the selection shown without a caret.
            reprisekit::textedit::Caret::new(self.edit_focused(), self.focused && ctx.caret_on),
            self.drop_point(ctx),
        );
        if let Some(corner) = self.corner_grip(&el, ctx) {
            draw_scroll_corner(c, &paint, corner, true);
        }
        if let Some((bar, r)) = self.status(ctx) {
            statusbar::draw(c, &ctx.text, &paint, &bar, r, ctx.theme.fonts.size_px);
        }
        let lay = self.bar_layout(ctx);
        self.bar.draw(c, &ctx.text, &ctx.theme, &lay);
        if let Some(menu) = &self.context {
            menu.draw(c, &ctx.theme, &ctx.text, ctx.theme.access_keys);
        }
    }

    pub(crate) fn main_shown(&self, ctx: &Ctx) -> MainShown {
        let el = self.edit_layout(ctx);
        let caret = reprisekit::textedit::Caret::new(self.edit_focused(), ctx.caret_on);
        let text = self.mono.get();
        MainShown {
            edit: multiedit::shown(text, &self.metrics, &self.edit, self.view, &el, caret, 1),
            status: self.status(ctx),
            title: self.bar.hot,
            menu: self.bar.open.or(self.bar.active).is_some() || self.context.is_some(),
            underline: self.bar.underline,
            drop: self.drop_point(ctx),
        }
    }

    /// Has `reply` name what the main window shows otherwise since `was`, in place of the whole
    /// window, when that is only text, its scrollbars and the status bar's panels, or say that
    /// nothing does.
    pub(crate) fn name_changed(&self, reply: &mut Reply, was: &MainShown, ctx: &Ctx) {
        if reply.redraw_all {
            return;
        }
        let now = self.main_shown(ctx);
        if !reply.redraw {
            reply.unchanged = now == *was && !now.menu;
            return;
        }
        let outside = |s: &MainShown| (s.title, s.underline, s.drop);
        if was.menu || now.menu || outside(was) != outside(&now) {
            return;
        }
        let status = match (&was.status, &now.status) {
            (None, None) => Vec::new(),
            (Some((a, ar)), Some((b, br))) if ar == br => {
                match statusbar::changed(a, b, *br, ctx.theme.text) {
                    Some(rects) => rects,
                    None => return,
                }
            }
            _ => return,
        };
        let mut rects = now.edit.changed(&was.edit, self.mono.get());
        rects.extend(status);
        if !rects.is_empty() {
            reply.redraw = false;
            reply.changed.extend(rects);
        }
    }

    pub(crate) fn status(&self, ctx: &Ctx) -> Option<(StatusBar, Rect)> {
        if !self.status_bar {
            return None;
        }
        let panel = |text: String, width: i32| Panel {
            text,
            width,
            pad: statusbar::TEXT_PAD,
            icon: None,
        };
        let encoding = shown_encoding(ENCODINGS[self.format.encoding_row()].0);
        let encoding_w = fit_panel_w(ctx, &encoding, ENCODING_PANEL_W);
        let widest = tr!("status-position", line = "99999999", column = "9999999");
        let bar = StatusBar {
            panels: vec![
                Panel {
                    text: (self.paged.as_ref())
                        .map(|p| {
                            tr!(
                                "status-page",
                                page = (p.page + 1).to_string(),
                                pages = p.count().to_string()
                            )
                        })
                        .unwrap_or_default(),
                    width: 0,
                    pad: statusbar::TEXT_PAD,
                    icon: None,
                },
                panel(self.bar_text(), fit_panel_w(ctx, &widest, POSITION_PANEL_W)),
                panel(
                    tr!("status-line-end", end = self.format.line_end.key()),
                    LINE_END_PANEL_W,
                ),
                panel(encoding, encoding_w),
                panel(tr!("status-zoom", percent = self.zoom), ZOOM_PANEL_W),
            ],
            grip: !ctx.maximized,
            slider: None,
        };
        let h = statusbar::height(&ctx.theme.controls());
        let r = Rect::new(0, ctx.size.1 - h, ctx.size.0, h);
        Some((bar, r))
    }

    pub(crate) fn access_main(&self, tree: &mut Tree, ctx: &Ctx) {
        let menus = self.bar.access(&self.bar_layout(ctx), tree, ROOT);
        let el = self.edit_layout(ctx);
        let edit = multiedit::access(
            &self.edit,
            self.view,
            &el,
            &self.metrics,
            self.mono.get(),
            tree,
            ROOT,
            "edit",
        );
        if let Some(n) = tree.get_mut(edit) {
            n.set_label(tr!("edit-name"));
        }
        if let Some((bar, r)) = self.status(ctx) {
            let status = statusbar::access(&bar, r, ctx.theme.text, tree, ROOT);
            if self.path.is_some() {
                statusbar::access_menu_panel(&bar, r, ctx.theme.text, tree, status, ENCODING_PANEL);
            }
        }
        let context = self.context.as_ref().map(|menu| menu.access(tree, ROOT));
        tree.set_focus(context.or(menus).unwrap_or(edit));
    }
}
