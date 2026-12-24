//! The shell layout's nav row and command bar under the pointer: Back, Forward and the recent
//! places, the breadcrumb address (the Address field's edit while it holds the keyboard), the
//! splitter that sizes the search field, the search field with its clear button, and the
//! command bar's commands. Every branch ends in a [`Command`] and [`Explorer::run`], or in
//! the Address field's own events.

use crate::commands::{Command, Menu};
use crate::window::{self, Popup};
use crate::{Explorer, Focus};
use repriseapp::{Ctx, Reply};
use reprisekit::controls::addressbar;
use reprisekit::controls::breadcrumb;
use reprisekit::controls::commandbar;
use reprisekit::controls::menu::MenuItem;
use reprisekit::controls::{navbuttons, navrow, searchfield, toolbar};
use reprisekit::pointer::Shape;

/// A chrome button whose tip names it: on the Standard Buttons toolbar, the nav row or the
/// command bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChromeTip {
    Tool(usize),
    Nav(navbuttons::Hit),
    Crumbs(breadcrumb::Hit),
    Command(commandbar::Hit),
}

impl Explorer {
    /// The nav row's state for a new place: Back and Forward, the crumbs and the search cue.
    pub(crate) fn sync_nav_place(&mut self, text: &str, icon: Option<reprisekit::raster::Canvas>) {
        let (crumbs, places) =
            crate::chrome::crumbs_for(&self.place, &self.drives, &self.shares.shares);
        self.navrow.crumbs.set_place(crumbs, icon, text);
        self.crumb_places = places;
        self.search_crumb = None;
        self.navrow.search.set_cue(&self.title_of(&self.place));
        self.navrow.buttons.can_back = self.can_back();
        self.navrow.buttons.can_forward = self.history.can_forward();
    }

    /// While a search runs or shows results the crumbs are one segment naming it
    /// ([`crate::chrome::search_crumb`]) behind the magnifier, and the folder's crumbs come back
    /// after it; true when they changed.
    pub(crate) fn sync_search_crumb(&mut self) -> bool {
        let want = self.search.asked().map(|a| &a.place);
        if want == self.search_crumb.as_ref() {
            return false;
        }
        let want = want.cloned();
        // The search's caption takes no drop.
        (self.navrow.crumbs.crumbs, self.crumb_places) = match &want {
            Some(p) => (
                vec![crate::chrome::search_crumb(p, &self.shares.shares)],
                Vec::new(),
            ),
            None => crate::chrome::crumbs_for(&self.place, &self.drives, &self.shares.shares),
        };
        self.navrow.crumbs.searching = want.is_some();
        self.search_crumb = want;
        (
            self.navrow.crumbs.hot,
            self.navrow.crumbs.pressed,
            self.navrow.crumbs.open_menu,
        ) = (None, None, None);
        true
    }

    /// The chrome button at `(x, y)` that has a tip.
    pub(crate) fn chrome_tip_at(
        &self,
        x: i32,
        y: i32,
        lay: &window::Layout,
        ctx: &Ctx,
    ) -> Option<ChromeTip> {
        let (px, cm) = (ctx.theme.fonts.size_px, ctx.theme.controls());
        if let Some(r) = lay.toolbar.filter(|r| r.contains(x, y)) {
            let rects = crate::window::toolbar_fit(self, r, ctx).rects;
            // A greyed button names itself too, so `toolbar::hit`, which skips it, does not serve.
            let i = rects.iter().position(|r| r.contains(x, y))?;
            return toolbar::name(&self.toolbar, i, &[]).map(|_| ChromeTip::Tool(i));
        }
        let sl = self.shell_layout(ctx)?;
        if sl.command.contains(x, y) {
            let l = self.cmdbar_layout(sl.command, ctx);
            let h = commandbar::hit(&self.cmdbar, &l, x, y)?;
            return commandbar::tip(&self.cmdbar, h).map(|_| ChromeTip::Command(h));
        }
        let field = (self.focus == Focus::Address).then_some(&self.address);
        match navrow::hit(&self.navrow, &sl.navrow(), field, &ctx.text, px, &cm, x, y)? {
            navrow::Hit::Buttons(h) => Some(ChromeTip::Nav(h)),
            navrow::Hit::Crumbs(h) => breadcrumb::name(h).map(|_| ChromeTip::Crumbs(h)),
            _ => None,
        }
    }

    /// The tip of the chrome button `on`; Back and Forward name the place they go to.
    pub(crate) fn chrome_tip(&self, on: ChromeTip) -> Option<String> {
        match on {
            ChromeTip::Tool(i) => toolbar::name(&self.toolbar, i, &[]),
            ChromeTip::Nav(h) => {
                let to = match h {
                    navbuttons::Hit::Back => self.back_rows().into_iter().next().map(|(t, _)| t),
                    navbuttons::Hit::Forward => {
                        (self.history.forward_list().first()).map(|p| self.title_of(p))
                    }
                    navbuttons::Hit::Recent => None,
                };
                Some(navbuttons::tip(h, to.as_deref()))
            }
            ChromeTip::Crumbs(h) => breadcrumb::name(h),
            ChromeTip::Command(h) => commandbar::tip(&self.cmdbar, h),
        }
    }

    /// A left press at `time` on the nav row or the command bar, with Shift held or not; `None`
    /// off them.
    pub(crate) fn nav_row_press(
        &mut self,
        x: i32,
        y: i32,
        time: u32,
        shift: bool,
        ctx: &mut Ctx,
    ) -> Option<Reply> {
        let sl = self.shell_layout(ctx)?;
        if sl.command.contains(x, y) {
            let l = self.cmdbar_layout(sl.command, ctx);
            return Some(match commandbar::hit(&self.cmdbar, &l, x, y) {
                Some(hit) => self.command_bar_press(hit, sl.command, false, ctx),
                None => Reply::none(),
            });
        }
        let (px, cm, row) = (ctx.theme.fonts.size_px, ctx.theme.controls(), sl.navrow());
        let field = (self.focus == Focus::Address).then_some(&self.address);
        let hit = navrow::hit(&self.navrow, &row, field, &ctx.text, px, &cm, x, y)?;
        if let navrow::Hit::Field(h) = hit {
            let al = addressbar::field_layout(&self.address, sl.address, &cm);
            let ev = self.address.click(h, x, shift, &al, &ctx.text, px, 1);
            return Some(self.address_event(ev, ctx));
        }
        if hit == navrow::Hit::Splitter {
            let at = ctx.theme.metrics.click(x, y, time);
            if self.navrow.press_splitter(&row, at) == navrow::Event::SplitterReset
                && self.settings.search_width != searchfield::NAV_WIDTH
            {
                self.settings.search_width = searchfield::NAV_WIDTH;
                self.settings_dirty = true;
            }
            return Some(Reply::redraw());
        }
        if let navrow::Hit::Buttons(_) = hit {
            self.navrow.buttons.can_back = self.can_back();
            self.navrow.buttons.can_forward = self.history.can_forward();
        }
        let ev = (self.navrow).press(hit, x, shift, &row, &ctx.text, px, &cm);
        Some(match ev {
            navrow::Event::Recent(under) => self.open_recent(under, ctx),
            navrow::Event::SearchFocus => {
                self.focus = Focus::Search;
                Reply::redraw()
            }
            navrow::Event::EditAddress => self.run(Command::AddressFocus, ctx),
            navrow::Event::Crumb(ev) => {
                let bl = self.navrow.crumbs_layout(&row, &ctx.text, px, &cm);
                self.crumb_event(ev, &bl, ctx)
            }
            navrow::Event::None => Reply::none(),
            _ => Reply::redraw(),
        })
    }

    /// The button came up: Back or Forward fire over the one they went down on, a crumb over
    /// its own segment, the clear button over itself. `None` when the nav row held nothing.
    pub(crate) fn nav_row_release(&mut self, x: i32, y: i32, ctx: &mut Ctx) -> Option<Reply> {
        let sl = self.shell_layout(ctx)?;
        let (px, cm, row) = (ctx.theme.fonts.size_px, ctx.theme.controls(), sl.navrow());
        Some(match self.navrow.release(&row, &ctx.text, px, &cm, x, y)? {
            navrow::Event::Back => self.run(Command::Back, ctx),
            navrow::Event::Forward => self.run(Command::Forward, ctx),
            navrow::Event::SearchCleared => self.cancel_search(ctx).unwrap_or_else(Reply::redraw),
            // The search's one segment searches again.
            navrow::Event::Crumb(breadcrumb::Event::Go(_)) if self.search_crumb.is_some() => {
                self.run(Command::Refresh, ctx)
            }
            navrow::Event::Crumb(ev) => {
                let bl = self.navrow.crumbs_layout(&row, &ctx.text, px, &cm);
                self.crumb_event(ev, &bl, ctx)
            }
            _ => Reply::redraw(),
        })
    }

    /// The pointer moved over the window: the nav row's parts light under it. True when one
    /// changed.
    pub(crate) fn nav_row_hover(&mut self, x: i32, y: i32, ctx: &Ctx) -> bool {
        let Some(sl) = self.shell_layout(ctx) else {
            return false;
        };
        let (px, cm, row) = (ctx.theme.fonts.size_px, ctx.theme.controls(), sl.navrow());
        let editing = self.focus == Focus::Address;
        let mut lit = (self.navrow).hover(&row, editing, &ctx.text, px, &cm, x, y);
        let l = self.cmdbar_layout(sl.command, ctx);
        let hot = commandbar::hit(&self.cmdbar, &l, x, y);
        lit |= std::mem::replace(&mut self.cmdbar.hot, hot) != hot;
        lit
    }

    /// The held splitter follows the pointer to `x`, the search field taking the width it
    /// leaves, at most what the state file keeps; `None` while it is not held.
    pub(crate) fn nav_splitter_drag(&mut self, x: i32, ctx: &Ctx) -> Option<Reply> {
        let row = self.shell_layout(ctx)?.navrow();
        let width = self.navrow.splitter_drag(&row, x, &ctx.theme.controls())?;
        let width = width.min(crate::settings::MAX_PANE_W);
        if width == self.settings.search_width {
            return Some(Reply::none());
        }
        self.settings.search_width = width;
        self.settings_dirty = true;
        Some(Reply::redraw())
    }

    /// A left press at (`x`, `y`) anywhere but the splitter: its double click starts over.
    pub(crate) fn nav_press_elsewhere(&mut self, x: i32, y: i32, ctx: &Ctx) {
        let on = self
            .shell_layout(ctx)
            .is_some_and(|sl| sl.splitter.contains(x, y));
        if !on {
            self.navrow.press_elsewhere();
        }
    }

    /// The pointer left the window.
    pub(crate) fn nav_row_leave(&mut self) {
        self.navrow.leave();
        self.cmdbar.hot = None;
    }

    /// The pointer's shape over the nav row; `None` off it.
    pub(crate) fn nav_row_shape(&self, x: i32, y: i32, ctx: &Ctx) -> Option<Shape> {
        let sl = self.shell_layout(ctx)?;
        let (px, cm) = (ctx.theme.fonts.size_px, ctx.theme.controls());
        let field = (self.focus == Focus::Address).then_some(&self.address);
        let row = sl.navrow();
        navrow::shape(&self.navrow, &row, field, &ctx.text, px, &cm, x, y)
    }

    fn crumb_event(
        &mut self,
        ev: breadcrumb::Event,
        bl: &breadcrumb::Layout,
        ctx: &mut Ctx,
    ) -> Reply {
        match ev {
            breadcrumb::Event::Go(text) => self.run(Command::Navigate(text), ctx),
            breadcrumb::Event::Refresh => self.run(Command::Refresh, ctx),
            breadcrumb::Event::Pick(i) => self.address_event(addressbar::Event::Pick(i), ctx),
            breadcrumb::Event::OpenChevron(i) => {
                let seg = bl.segments.iter().find(|s| s.crumb == i);
                let r = seg.map_or(bl.overflow, |s| s.chevron);
                self.open_crumb_menu(i, (r.x, r.bottom()), ctx)
            }
            breadcrumb::Event::OpenOverflow => self.open_folded_crumbs(bl, ctx),
            breadcrumb::Event::OpenHistory => self.run(Command::AddressDrop, ctx),
            breadcrumb::Event::None => Reply::none(),
            breadcrumb::Event::Redraw => Reply::redraw(),
        }
    }

    /// The crumbs folded into «, nearest first, each going to its place.
    fn open_folded_crumbs(&mut self, bl: &breadcrumb::Layout, ctx: &mut Ctx) -> Reply {
        let at = (bl.overflow.x, bl.overflow.bottom());
        let Some(popup) = self.folded_crumbs_menu(bl.folded, at, ctx) else {
            return Reply::redraw();
        };
        self.popup = Some(popup);
        Reply::redraw()
    }

    /// The recent places under the drop: those ahead farthest first, this one marked, then
    /// those behind, nearest first.
    fn open_recent(&mut self, under: reprisekit::raster::Rect, ctx: &Ctx) -> Reply {
        let mut m = Menu::default();
        let ahead = self.history.forward_list();
        for (n, p) in ahead.iter().enumerate().rev() {
            m.row(MenuItem::entry(self.title_of(p)), Command::GoForward(n + 1));
        }
        let here = MenuItem::entry(self.title_of(&self.place))
            .checked(true)
            .radio(true);
        m.row(here, Command::Nothing);
        for (title, cmd) in self.back_rows() {
            m.row(MenuItem::entry(title), cmd);
        }
        self.popup = Some(Popup::new((under.x, under.bottom()), m, ctx, false));
        Reply::redraw()
    }
}
