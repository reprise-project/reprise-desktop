use crate::registry::Page;
use crate::{
    ADD_ITEM_WIN, CHOOSER_WIN, COLOR_WIN, FONT_WIN, LAYOUT_WIN, PROMPTS_WIN, RENAME_WIN, RULE_WIN,
    SAVER_WIN, SHORTCUT_WIN, SettingsApp, displayhost, pages, registry,
};
use repriseapp::oneshot;
use repriseapp::{Ctx, WinId};
use reprisekit::access::{ROOT, Tree};
use reprisekit::controls::listview;
use reprisekit::controls::propsheet;
use reprisekit::look::Paint;
use reprisekit::raster::Canvas;
use reprisekit::text::TextRenderer;
use reprisekit::theme::Theme;

impl SettingsApp {
    pub(crate) fn fit_columns(&mut self, forms: &Theme, text: &TextRenderer) {
        let (px, u) = (forms.fonts.size_px, forms.text);
        let a = self.area();
        let shortcuts = self.sheet.on_page(pages::shortcuts(a));
        let types = self.types_rect();
        let permissions = self.sheet.on_page(pages::permissions(a));
        let list = self.sheet.on_page(pages::list(a));
        let half = u.within(shortcuts.width / 2);
        (self.shortcuts).fit_cells(0, text, px, u, half);
        let third = u.within(permissions.width / 3);
        (self.permissions).fit_cells(2, text, px, u, third);
        for (lv, fills, r) in [
            (&mut self.shortcuts, 1, shortcuts),
            (&mut self.types, 2, types),
            (&mut self.permissions, 0, permissions),
            (&mut self.list, 1, list),
        ] {
            pages::fit_list(lv, fills, r, forms, text);
        }
    }

    pub(crate) fn paint(&mut self, win: WinId, c: &mut Canvas, ctx: &Ctx) {
        let forms = ctx.forms();
        let form_px = forms.fonts.size_px;
        // A frame of moving parts alone leaves the lists as the last whole one fitted them.
        if !c.clipped() {
            self.fit_columns(&forms, &ctx.text);
        }
        match win {
            _ if self.error.owns(win) => self.error.draw(c, &forms, &ctx.text),
            _ if self.asking.owns(win) => self.asking.draw(c, &forms, &ctx.text),
            COLOR_WIN => {
                if let Some((d, ..)) = &self.color_dlg {
                    d.draw(c, &ctx.text, &forms.paint(), form_px);
                }
            }
            FONT_WIN => {
                if let Some(d) = &self.font_dlg {
                    d.draw(c, &ctx.text, &forms.paint(), form_px, ctx);
                }
            }
            SHORTCUT_WIN | ADD_ITEM_WIN | RENAME_WIN | SAVER_WIN | RULE_WIN | PROMPTS_WIN => {
                repriseapp::draw_form_of(self, win, c, ctx)
            }
            LAYOUT_WIN => {
                if let Some(d) = &self.add_layout {
                    oneshot::draw_form(c, &d.form, ctx);
                }
            }
            displayhost::MONITOR_WIN => {
                if let Some(q) = &self.display.flow.question {
                    oneshot::draw_form(c, &q.dialog.form, ctx);
                }
            }
            CHOOSER_WIN => {
                self.fit_chooser(ctx);
                if let Some(ch) = &self.chooser {
                    let lay = ch.ow.layout(&ctx.text, form_px, (0, 0), &forms.controls());
                    let rows: Vec<_> = ch.row_icons.iter().map(Option::as_ref).collect();
                    let (paint, cues) = (forms.paint(), ch.input.cues());
                    ch.ow.draw(c, &ctx.text, &paint, &lay, ch.icon.as_ref(), &rows, cues, form_px);
                }
            }
            _ => self.paint_sheet(c, ctx, &forms),
        }
    }

    fn paint_sheet(&mut self, c: &mut Canvas, ctx: &Ctx, forms: &Theme) {
        let (cs, form_px) = (&ctx.theme.colors, forms.fonts.size_px);
        if self.sheet.tabs.open == Page::Cursor.index() {
            self.refresh_preview((cs.window, cs.window_text), c.scale());
        }
        if self.sheet.tabs.open == Page::WindowBehavior.index() {
            let page = &mut self.sheet.pages[Page::WindowBehavior.index()];
            pages::show_snap_preview(page, forms, &self.want.snap_layouts, c.scale());
        }
        self.sync_trail();
        c.fill_rect(c.bounds(), cs.button_face);
        propsheet::draw(c, &ctx.text, &Paint { s: 1, ..forms.paint() }, &self.sheet, form_px);
        let open = self.sheet.tabs.open;
        let cleared = self.sheet.resting_link().is_some();
        if !cleared {
            let page = self.sheet.page_clip(&ctx.text, form_px);
            c.with_clip(page.unwrap_or(c.bounds()), |c| {
                if open == Page::Startup.index() {
                    let r = self.sheet.on_page(pages::list(self.area()));
                    pages::draw_list(c, &ctx.text, forms, &self.list, r, form_px, 1);
                }
                if open == Page::Shortcuts.index() {
                    let r = self.sheet.on_page(pages::shortcuts(self.area()));
                    pages::draw_list(c, &ctx.text, forms, &self.shortcuts, r, form_px, 1);
                }
                if open == Page::DefaultPrograms.index() {
                    let r = self.types_rect();
                    pages::draw_list(c, &ctx.text, forms, &self.types, r, form_px, 1);
                }
                if open == Page::Privacy.index() {
                    let r = self.sheet.on_page(pages::permissions(self.area()));
                    pages::draw_list(c, &ctx.text, forms, &self.permissions, r, form_px, 1);
                }
            });
        }
        if (open == Page::DefaultPrograms.index() && !cleared) || self.sheet.editing_address() {
            // A combo dropped over the list covers it.
            let p = Paint { s: 1, ..forms.paint() };
            propsheet::draw_popups(c, &ctx.text, &p, &self.sheet, form_px);
        }
    }

    pub(crate) fn describe(&mut self, win: WinId, tree: &mut Tree, ctx: &Ctx) {
        let forms = ctx.forms();
        self.fit_columns(&forms, &ctx.text);

        let px = forms.fonts.size_px;
        match win {
            _ if self.error.owns(win) => self.error.access(tree, &ctx.text, &forms),
            _ if self.asking.owns(win) => self.asking.access(tree, &ctx.text, &forms),
            COLOR_WIN => {
                if let Some((d, ..)) = &self.color_dlg {
                    d.access(tree, &ctx.text, px);
                }
            }
            SHORTCUT_WIN | ADD_ITEM_WIN | RENAME_WIN | SAVER_WIN | RULE_WIN | PROMPTS_WIN => {
                repriseapp::access_form_of(self, win, tree, ctx)
            }
            LAYOUT_WIN => {
                if let Some(d) = &self.add_layout {
                    oneshot::access_form(&d.form, tree, &ctx.text, px);
                }
            }
            FONT_WIN => {
                if let Some(d) = &self.font_dlg {
                    d.access(tree, &ctx.text, px);
                }
            }
            displayhost::MONITOR_WIN => {
                if let Some(q) = &self.display.flow.question {
                    oneshot::access_form(&q.dialog.form, tree, &ctx.text, px);
                }
            }
            CHOOSER_WIN => {
                self.fit_chooser(ctx);
                if let Some(ch) = &self.chooser {
                    let lay = ch.ow.layout(&ctx.text, px, (0, 0), &forms.controls());
                    ch.ow.access(tree, &lay);
                }
            }
            _ => {
                let (panel, mut focus) = self.sheet.access(tree, ROOT, &ctx.text, px);
                let name = self.side_list_name();
                let held = self.side_held == Some(registry::open(&self.sheet));
                if let Some((list, rect)) = self.side_list_shown() {
                    let lay = listview::layout(list, rect, &forms.controls());
                    let up = tree.group_holding(panel, rect);
                    let row = list.access(
                        &lay,
                        tree,
                        up,
                        "side list",
                        name.as_deref().unwrap_or_default(),
                    );
                    if held {
                        focus = Some(row);
                    }
                }
                if let Some(menu) = &self.nav.menu {
                    focus = Some(menu.access(tree, ROOT));
                }
                if let Some(f) = focus {
                    tree.set_focus(f);
                }
            }
        }
    }
}
