//! The toolbar under the menu bar: the sidebar button, Previous and Next with the page number
//! field after them, the zoom buttons and the rotate buttons. Each button but the sidebar's
//! runs a menu row, greys with it and names it in its tip and to a screen reader. Buttons a
//! narrow window has no room for fold into a » menu of their rows at the strip's right end.
//! Where the look draws a command bar ([`crate::cmdbar`]) there is no toolbar and the page
//! field sits in the command bar.

use super::*;
use menu::{row, title};
use repriseapp::menutools::{self, rebar_of};
use reprisekit::access::ROOT;
use reprisekit::access::accesskit::NodeId;
use reprisekit::art::cmdglyph::{self, CmdGlyph};
use reprisekit::art::viewsicon;
use reprisekit::controls::menubar;
use reprisekit::controls::rebar;
use reprisekit::controls::toolbar::{self, Item};
use reprisekit::controls::updown;
use reprisekit::text::Align;

pub(crate) use repriseapp::menutools::Tools;

/// What a button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Row(usize, usize),
    /// Opens the sidebar where it was last, or closes it.
    Sidebar,
}

/// A button's picture: the first of these icon names the theme has, or Reprise's own glyph.
#[derive(Clone, Copy, Debug)]
enum Pic {
    Theme(&'static [&'static str]),
    Own(CmdGlyph),
}

/// A button: its id, what it does, and its picture.
type Button = (&'static str, Action, Pic);

/// The buttons left to right; `None` is a separator.
const BUTTONS: [Option<Button>; 13] = [
    Some((
        "sidebar",
        Action::Sidebar,
        Pic::Theme(&["sidebar-show", "view-sidebar", "view-list"]),
    )),
    None,
    Some((
        "previous",
        Action::Row(title::VIEW, row::PREVIOUS),
        Pic::Own(CmdGlyph::PageUp),
    )),
    Some((
        "next",
        Action::Row(title::VIEW, row::NEXT),
        Pic::Own(CmdGlyph::PageDown),
    )),
    None,
    Some((
        "zoomin",
        Action::Row(title::VIEW, row::ZOOM_IN),
        Pic::Own(CmdGlyph::ZoomIn),
    )),
    Some((
        "zoomout",
        Action::Row(title::VIEW, row::ZOOM_OUT),
        Pic::Own(CmdGlyph::ZoomOut),
    )),
    Some((
        "fitpage",
        Action::Row(title::VIEW, row::FIT_PAGE),
        Pic::Own(CmdGlyph::FitPage),
    )),
    Some((
        "fitwidth",
        Action::Row(title::VIEW, row::FIT_WIDTH),
        Pic::Own(CmdGlyph::FitWidth),
    )),
    Some((
        "actual",
        Action::Row(title::VIEW, row::ACTUAL),
        Pic::Own(CmdGlyph::ActualSize),
    )),
    None,
    Some((
        "rotateleft",
        Action::Row(title::VIEW, row::ROTATE_LEFT),
        Pic::Own(CmdGlyph::RotateLeft),
    )),
    Some((
        "rotateright",
        Action::Row(title::VIEW, row::ROTATE_RIGHT),
        Pic::Own(CmdGlyph::RotateRight),
    )),
];

/// The button the page field follows.
const FIELD_AFTER: usize = 3;
const SIDEBAR: usize = 0;
/// Logical px round the page field and its label.
const FIELD_PAD: i32 = 6;
/// The page count the "of N" label keeps room for with or without a document, so the buttons
/// after it stay put until a document runs past it.
const COUNT_ROOM: &str = "999";

pub(crate) struct Chrome {
    pub(crate) rebar: Rect,
    pub(crate) band: Rect,
    /// The buttons shown, left to right, and the » the rest fold into.
    pub(crate) fit: toolbar::Fit,
    /// The page field, and the "of N" label right of it; none when the » has taken their room.
    pub(crate) field: Option<(updown::Layout, Rect)>,
    pub(crate) etch_y: i32,
    /// The first row under the chrome.
    pub(crate) bottom: i32,
}

impl Viewer {
    /// The buttons with their pictures, greyed as their rows are.
    pub(crate) fn build_toolbar(&mut self, ctx: &mut Ctx) {
        let px = toolbar::big_icon(ctx.theme.text);
        self.tools.bar.items = BUTTONS
            .iter()
            .map(|b| match b {
                Some((id, action, pic)) => Item::Button {
                    id,
                    icon: match pic {
                        Pic::Own(g) => Some(cmdglyph::canvas(*g, px, self.scale)),
                        Pic::Theme(icons) => (ctx.icons.rank(icons).into_iter())
                            .find_map(|n| ctx.icons.get(n, px))
                            .or_else(|| {
                                let sidebar = *action == Action::Sidebar;
                                sidebar.then(|| viewsicon::draw24_grown(px, self.scale))
                            }),
                    },
                    label: None,
                    enabled: self.action_live(*action),
                },
                None => Item::Separator,
            })
            .collect();
        self.sync_toolbar();
    }

    fn action_live(&self, a: Action) -> bool {
        match a {
            Action::Row(t, r) => self.row_live(t, r),
            Action::Sidebar => self.doc.is_some(),
        }
    }

    /// Grey the buttons whose rows are greyed, hold the sidebar's down while it is open, and
    /// grey and empty the page field without a document.
    pub(crate) fn sync_toolbar(&mut self) {
        let live: Vec<bool> = BUTTONS
            .iter()
            .map(|b| b.is_some_and(|(_, a, _)| self.action_live(a)))
            .collect();
        for (item, on) in self.tools.bar.items.iter_mut().zip(live) {
            if let Item::Button { enabled, .. } = item {
                *enabled = on;
            }
        }
        let open = self.side.is_some() && self.doc.is_some();
        self.tools.bar.latched = open.then_some(SIDEBAR);
        self.field.enabled = self.doc.is_some();
        self.field.blank = self.doc.is_none();
    }

    /// The "of N" text right of the page field, none without a document.
    pub(crate) fn count_text(&self) -> String {
        match self.doc {
            Some(_) => tr!("page-count", count = self.page_count().max(1).to_string()),
            None => String::new(),
        }
    }

    /// The toolbar's place under the menu bar, the page field among its buttons; none where the
    /// command bar stands in for it.
    pub(crate) fn chrome(&self, ctx: &Ctx) -> Option<Chrome> {
        if self.full || repriseapp::cmdbar::shown(&ctx.theme) {
            return None;
        }
        let cm = ctx.theme.controls();
        let rb = rebar_of(&cm);
        let top = menubar::bar_h(&cm);
        let r = Rect::new(0, top, ctx.size.0, rebar::height(&rb, &cm.rebar));
        let band = rebar::layout(&rb, r, &cm.rebar)[0];
        let px = ctx.theme.fonts.size_px;
        let mut buttons = toolbar::layout(&self.tools.bar, &ctx.text, px, band, &cm);
        let x = buttons.get(FIELD_AFTER).map_or(band.x, |b| b.right()) + FIELD_PAD;
        let (field, count) = self.place_field(x, band, ctx);
        let shift = count.right() + FIELD_PAD - x + FIELD_PAD;
        for b in buttons.iter_mut().skip(FIELD_AFTER + 1) {
            b.x += shift;
        }
        let fit = toolbar::Fit::new(&self.tools.bar, buttons, band);
        let cut = (fit.more).is_some_and(|m| fit.rects.len() <= FIELD_AFTER || count.right() > m.x);
        Some(Chrome {
            rebar: r,
            band,
            fit,
            field: (!cut).then_some((field, count)),
            etch_y: r.bottom(),
            bottom: r.bottom() + cm.rebar.closing,
        })
    }

    /// The page field from `x` on and its "of N" label after it, both centred down `band`.
    fn place_field(&self, x: i32, band: Rect, ctx: &Ctx) -> (updown::Layout, Rect) {
        let cm = ctx.theme.controls();
        let px = ctx.theme.fonts.size_px;
        let size = cm.text.len(updown::HEIGHT);
        let fy = band.y + (band.height - size) / 2;
        let field = updown::layout_for(
            &self.field,
            Rect::new(x, fy, cm.text.len(updown::WIDTH), size),
            &cm,
            cm.text,
        );
        let room = tr!("page-count", count = COUNT_ROOM);
        let count_w = (ctx.text.measure(&self.count_text(), false, px))
            .max(ctx.text.measure(&room, false, px));
        let count = Rect::new(
            field.field.right() + FIELD_PAD,
            band.y,
            count_w,
            band.height,
        );
        (field, count)
    }

    /// The width the command bar leaves for the page field and its label, with a pad each side.
    pub(crate) fn field_room(&self, ctx: &Ctx) -> i32 {
        let (_, count) = self.place_field(FIELD_PAD, Rect::default(), ctx);
        count.right() + FIELD_PAD
    }

    /// The page field and its "of N" label: in the toolbar, or in the command bar's room.
    pub(crate) fn page_field(&self, ctx: &Ctx) -> Option<(updown::Layout, Rect)> {
        if let Some(ch) = self.chrome(ctx) {
            return ch.field;
        }
        let room = self.cmdbar_layout(ctx)?.room?;
        Some(self.place_field(room.x + FIELD_PAD, room, ctx))
    }

    pub(crate) fn draw_toolbar(&self, c: &mut Canvas, ctx: &Ctx, paint: &Paint) {
        if let Some(ch) = self.chrome(ctx) {
            let (bar, px, band) = (&self.tools.bar, ctx.theme.fonts.size_px, ch.band);
            rebar::draw(c, paint, &rebar_of(&ctx.theme.controls()), ch.rebar);
            toolbar::draw_fit(
                c,
                &ctx.text,
                paint,
                bar,
                band,
                &ch.fit,
                bar.more_held,
                None,
                px,
            );
            rebar::draw_closing_line(c, paint, 0, ctx.size.0, ch.etch_y);
        }
        let commands = self.cmdbar_layout(ctx);
        if let Some(l) = &commands {
            self.commands.draw(c, &ctx.text, &ctx.theme, l);
        }
        let Some((field, count)) = self.page_field(ctx) else {
            return;
        };
        let px = ctx.theme.fonts.size_px;
        let caret = self.focus == Focus::Field;
        updown::draw(c, &ctx.text, paint, &self.field, &field, caret, None, px);
        let live = self.doc.is_some();
        let ink = match (commands.is_some(), live) {
            (true, _) => reprisekit::controls::commandbar::ink(paint, live),
            (false, true) => paint.cs.button_text,
            (false, false) => paint.cs.gray_text,
        };
        ctx.text
            .draw(c, count, &self.count_text(), false, ink, Align::Left, px);
    }

    /// Button `i`'s name and key: its row's, or the sidebar's.
    fn button_name(&self, i: usize) -> Option<(String, Option<String>)> {
        let (_, action, _) = BUTTONS.get(i).copied().flatten()?;
        match action {
            Action::Sidebar => Some((tr!("button-sidebar"), None)),
            Action::Row(t, r) => match &self.bar.menus[t][r] {
                MenuItem::Entry {
                    label, shortcut, ..
                } => Some((label.clone(), shortcut.clone())),
                _ => None,
            },
        }
    }

    fn tip_text(&self, i: usize) -> Option<String> {
        let (name, key) = self.button_name(i)?;
        Some(menutools::tip_text(&name, key.as_deref()))
    }

    pub(crate) fn draw_tip(&self, c: &mut Canvas, ctx: &Ctx) {
        (self.tools).draw_tip(c, ctx, self.client(ctx), |i| self.tip_text(i));
    }

    /// The toolbar's buttons, or the command bar, and the page field; returns the bar's focused
    /// command and the field's node.
    pub(crate) fn access_toolbar(
        &self,
        tree: &mut Tree,
        ctx: &Ctx,
    ) -> (Option<NodeId>, Option<NodeId>) {
        let (parent, command) = match (self.chrome(ctx), self.cmdbar_layout(ctx)) {
            (Some(ch), _) => {
                let names: Vec<String> = (0..BUTTONS.len())
                    .map(|i| self.button_name(i).map(|(n, _)| n).unwrap_or_default())
                    .collect();
                let bar = toolbar::access_fit(
                    &self.tools.bar,
                    ch.rebar,
                    &ch.fit,
                    &names,
                    tree,
                    ROOT,
                    "toolbar",
                );
                (bar, None)
            }
            (None, Some(l)) => (ROOT, self.commands.access(&l, tree, ROOT)),
            (None, None) => (ROOT, None),
        };
        let px = ctx.theme.fonts.size_px;
        let field = (self.page_field(ctx)).map(|(f, _)| {
            let id = updown::access(&self.field, &f, &ctx.text, px, tree, parent, "page");
            if let Some(n) = tree.get_mut(id) {
                n.set_label(tr!("page-field"));
            }
            id
        });
        (command, field)
    }

    /// The pointer moved to `(x, y)`: the hot button and the tip's rest follow it. Whether the
    /// toolbar changed and whether a tip waits on ticks.
    pub(crate) fn toolbar_motion(&mut self, x: i32, y: i32, ctx: &Ctx) -> (bool, bool) {
        let on = (self.chrome(ctx)).and_then(|ch| ch.fit.hit(&self.tools.bar, x, y));
        self.tools.motion_folded(on, (x, y))
    }

    /// The » menu's rows: those of the buttons `fit` folded, greyed and checked as the menu
    /// bar's.
    pub(crate) fn more_rows(&self, fit: &toolbar::Fit) -> Vec<(MenuItem, Option<(usize, usize)>)> {
        (fit.folded(&self.tools.bar))
            .filter_map(|i| match BUTTONS[i]?.1 {
                Action::Row(t, r) => Some(self.bar.row(t, r)),
                Action::Sidebar => Some(self.bar.row(title::VIEW, row::THUMBNAILS)),
            })
            .collect()
    }

    /// The » menu under `more`, of [`Viewer::more_rows`].
    fn open_more(&mut self, more: Rect, fit: &toolbar::Fit, ctx: &Ctx) -> Reply {
        let rows = self.more_rows(fit);
        self.command_menu = Popup::open(rows, more.x, more.bottom(), ctx, false);
        Reply::redraw()
    }

    /// A left press on the toolbar or the page field: a button held until its release, or the
    /// field, whose selection `shift` extends. `None` when the press is on neither.
    pub(crate) fn toolbar_press(
        &mut self,
        x: i32,
        y: i32,
        shift: bool,
        ctx: &Ctx,
    ) -> Option<Reply> {
        let ch = (self.chrome(ctx)).filter(|ch| y >= ch.rebar.y && y < ch.bottom);
        let up = ch.is_some() && self.hide_tip();
        if self.field.enabled
            && let Some((field, _)) = self.page_field(ctx)
        {
            let px = ctx.theme.fonts.size_px;
            match updown::hit(&self.field, &field, x, y, &ctx.text, px) {
                Some(updown::Hit::Up) => return Some(self.field_step(1, ctx)),
                Some(updown::Hit::Down) => return Some(self.field_step(-1, ctx)),
                Some(updown::Hit::Edit(at)) => {
                    self.focus = Focus::Field;
                    self.field.place(at, shift);
                    return Some(Reply::redraw());
                }
                None => {}
            }
        }
        let ch = ch?;
        match ch.fit.hit(&self.tools.bar, x, y) {
            Some(toolbar::Hit::More) => Some(self.open_more(ch.fit.more?, &ch.fit, ctx)),
            hit => Some(self.tools.press(hit.and_then(toolbar::Hit::item), up)),
        }
    }

    /// The left button let go: a held button acts when the pointer is still on it.
    pub(crate) fn toolbar_release(&mut self, x: i32, y: i32, ctx: &Ctx) -> Option<Reply> {
        let held = self.tools.release()?;
        let on =
            (self.chrome(ctx)).and_then(|ch| toolbar::hit(&self.tools.bar, &ch.fit.rects, x, y));
        let action = BUTTONS.get(held).copied().flatten().map(|(_, a, _)| a);
        Some(match (on == Some(held), action) {
            (true, Some(Action::Row(t, r))) => Reply {
                redraw: true,
                ..self.command(t, r, ctx)
            },
            (true, Some(Action::Sidebar)) => {
                let side = self.side.unwrap_or(self.last_side);
                self.toggle_side(side, ctx);
                Reply::redraw()
            }
            _ => Reply::redraw(),
        })
    }

    /// The page field's arrows: the next or the previous page, at once.
    fn field_step(&mut self, delta: i32, ctx: &Ctx) -> Reply {
        self.field.step(delta);
        let page = self.field.value().max(1) as usize - 1;
        self.go_to(page, ctx);
        Reply::redraw()
    }

    /// Follows the layout's room for the page field: a field the window narrowed away drops its
    /// edit and hands the keyboard to the pages.
    pub(crate) fn fit_field(&mut self, ctx: &Ctx) {
        self.field_shown = self.page_field(ctx).is_some();
        if !self.field_shown && self.focus == Focus::Field {
            self.drop_field();
        }
    }

    /// The field lets go of the keyboard and puts the current page back.
    fn drop_field(&mut self) {
        self.field.leave();
        self.field
            .set(i32::try_from(self.current + 1).unwrap_or(i32::MAX));
        self.focus = Focus::Pages;
    }

    /// View > Go to Page: the field takes the keyboard with its number selected.
    pub(crate) fn focus_field(&mut self) {
        self.focus = Focus::Field;
        self.field.enter();
    }

    /// A key while the page field has the keyboard: digits edit it, Home and End (with Ctrl or
    /// not) move its caret, Enter goes to the page, Escape puts the current page back, Up and
    /// Down step, Ctrl+A and Ctrl+C select and copy its digits. `None` for a key it leaves to
    /// the window.
    pub(crate) fn field_key(&mut self, k: &repriseapp::KeyInput, ctx: &Ctx) -> Option<Reply> {
        use reprisekit::textedit::{EditKey, keysym};
        match k.sym {
            keysym::RETURN | keysym::KP_ENTER => {
                let page = self.field.value().max(1) as usize - 1;
                self.field.leave();
                self.focus = Focus::Pages;
                self.go_to(page, ctx);
                return Some(Reply::redraw());
            }
            keysym::ESCAPE => {
                self.drop_field();
                return Some(Reply::redraw());
            }
            keysym::UP | keysym::KP_UP => return Some(self.field_step(1, ctx)),
            keysym::DOWN | keysym::KP_DOWN => return Some(self.field_step(-1, ctx)),
            _ => {}
        }
        let caret = matches!(
            k.sym,
            keysym::HOME | keysym::KP_HOME | keysym::END | keysym::KP_END
        );
        let edit = k.edit.as_ref()?;
        if let EditKey::SelectAll | EditKey::Copy = edit {
            let copy = (*edit == EditKey::Copy)
                .then(|| self.field.edit().map(|e| e.selected_text().to_string()))
                .flatten()
                .filter(|t| !t.is_empty());
            self.field.key(edit);
            return Some(Reply {
                copy,
                ..Reply::redraw()
            });
        }
        if (k.mods.ctrl && !caret) || k.mods.alt {
            return None;
        }
        self.field.key(edit).map(|_| Reply::redraw())
    }

    /// The pointer left the window or the window lost focus: no hot button and no tip.
    pub(crate) fn toolbar_leave(&mut self) -> bool {
        self.tools.leave()
    }

    /// Drops the tip and its rest; `true` when it was up.
    pub(crate) fn hide_tip(&mut self) -> bool {
        self.tools.hide_tip()
    }

    /// A tick while the pointer rests on a button: the tip comes up once the rest is long enough.
    pub(crate) fn toolbar_tick(&mut self) -> Reply {
        self.tools.tick()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_toolbar_has_zoom_in_before_zoom_out() {
        let ids: Vec<&str> = super::BUTTONS.iter().flatten().map(|b| b.0).collect();
        assert_eq!(
            ids,
            [
                "sidebar",
                "previous",
                "next",
                "zoomin",
                "zoomout",
                "fitpage",
                "fitwidth",
                "actual",
                "rotateleft",
                "rotateright"
            ]
        );
    }
}
