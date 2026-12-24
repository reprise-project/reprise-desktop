//! Fitting the sheet to its size, the page's scroll and where the parts go.

use crate::classic::widgets::BarHit;
use crate::controls::form::{self, Form, Item};
use crate::controls::metrics::ControlMetrics;
use crate::controls::navrow;
use crate::controls::pagelist;
use crate::controls::scrollview::{self, Frame, Hit, Moved};
use crate::controls::tabstrip;
use crate::look::Paint;
use crate::raster::Rect;
use crate::text::TextRenderer;
use crate::theme::TextUnits;

use super::{
    BUTTON_IDS, Buttons, Layout, MARGIN, Nav, OK, PAGE_BOTTOM, PAGE_EDGE, PAGE_TOP, PropSheet,
    RESTORE, RESTORE_PAD, RESTORE_W, SEARCH_GAP, SEARCH_H, STRIP, buttons, is_button, shift,
};

/// The row's search field at 100% text: "Search Control Panel" whole.
const ROW_SEARCH_W: i32 = 170;

impl PropSheet {
    /// Puts the client's top-left at `origin` on the surface, every control with it. Idempotent.
    pub fn place(&mut self, origin: (i32, i32)) {
        self.outer = origin;
        let origin = (origin.0, origin.1 + self.row_h);
        for page in &mut self.pages {
            page.origin = origin;
        }
        self.origin = origin;
    }

    /// The client's top-left on the surface, lower by the nav row while it is on.
    pub fn origin(&self) -> (i32, i32) {
        self.origin
    }

    /// Lays the nav row across the client's top (list mode only) and the sheet under it, or takes
    /// it away. `cm` is at the text size. Idempotent; true when the sheet moved.
    pub fn set_row(&mut self, on: bool, cm: &ControlMetrics) -> bool {
        let h = match on && self.is_list() {
            true => navrow::height(cm),
            false => 0,
        };
        if h == 0 {
            // A host may carry the row over from another sheet: an address left editing would
            // take the keys of a sheet that no longer shows it.
            self.leave_address();
        }
        if h == self.row_h {
            return false;
        }
        self.row_h = h;
        for i in 0..self.pages.len() {
            if self.pages[i].item(RESTORE).is_some() {
                self.set_restore(i, true);
            }
        }
        if h > 0 {
            // A page opened while the row was off joins the history as the row comes back.
            self.history.visit(self.tabs.open);
            self.sync_history();
        }
        self.place(self.outer);
        true
    }

    /// The nav row's height on the surface; 0 while it is off.
    pub fn row_height(&self) -> i32 {
        self.row_h
    }

    pub(super) fn has_row(&self) -> bool {
        self.row_h > 0
    }

    pub(super) fn row_layout(&self) -> Option<navrow::Layout> {
        if !self.has_row() {
            return None;
        }
        let w = self.units().len(self.shown().0);
        let row = Rect::new(self.outer.0, self.outer.1, w, self.row_h);
        Some(navrow::Layout {
            splitter: None,
            ..navrow::split_layout(row, ROW_SEARCH_W, &self.open().controls())
        })
    }

    /// Lays the sheet out for `p`'s look and text size. [`draw`] does it itself; a host that sizes
    /// its window from [`PropSheet::client`] before the first draw calls this first.
    pub fn drawn_with(&self, p: &Paint) {
        for page in &self.pages {
            page.drawn_with(p);
        }
    }

    /// The text size the sheet was last drawn at.
    pub(super) fn units(&self) -> TextUnits {
        self.open().units()
    }

    /// [`PropSheet::shown`] grown to the text size last drawn at, and the nav row over it.
    pub fn client(&self) -> (i32, i32) {
        let (w, h) = self.units().size(self.shown());
        (w, h + self.row_h)
    }

    /// Shows the sheet in a client of `size` at 100%, scrolling the page when that is smaller than
    /// [`PropSheet::size`]. Idempotent; true when anything moved.
    pub fn fit(&mut self, size: (i32, i32)) -> bool {
        let short = ((self.size.0 - size.0).max(0), (self.size.1 - size.1).max(0));
        let cut = (self.scroll.across.short, self.scroll.down.short);
        let (dx, dy) = (short.0 - cut.0, short.1 - cut.1);
        if (dx, dy) != (0, 0) {
            self.scroll.across.short = short.0;
            self.scroll.down.short = short.1;
            self.move_buttons(-dx, -dy);
        }
        let (left, top) = self.scroll.offset();
        let moved = self.scroll_to(top) | self.scroll_across(left);
        moved || (dx, dy) != (0, 0)
    }

    /// Widens the sheet by its page's scrollbar while a client `h` tall at 100% cuts it short, so
    /// the page scrolls down only. True when the width changed.
    pub fn fit_bar_room(&mut self, h: i32) -> bool {
        let want = if h < self.size.1 {
            self.page_bar_len()
        } else {
            0
        };
        let dx = want - self.bar_room;
        if dx == 0 {
            return false;
        }
        self.bar_room = want;
        self.resize((self.size.0 + dx, self.size.1));
        true
    }

    fn fit_restore(&mut self, text: &TextRenderer, px: u32) {
        let label = crate::text::split_mnemonic(&tr!("restore-defaults")).0;
        let need = text.dialog(self.font).measure(&label, false, px) + 2 * RESTORE_PAD;
        let w = self.units().design(need).max(RESTORE_W);
        if w == self.restore_w {
            return;
        }
        self.restore_w = w;
        let at = self.restore_rect();
        for page in &mut self.pages {
            if let Some(it) = page.items.iter_mut().find(|it| it.id == RESTORE) {
                it.rect = at;
            }
        }
    }

    pub fn bar_room(&self) -> i32 {
        self.bar_room
    }

    /// Widens the page list until every row's text, set at `px`, fits beside its scrollbar at scale
    /// 1 and 2, and Restore Defaults to its label. Run after [`PropSheet::drawn_with`], which gives
    /// the look's scrollbar. True when the list's width changed.
    pub fn fit_list(&mut self, text: &TextRenderer, px: u32) -> bool {
        self.fit_restore(text, px);
        let Nav::List(list) = &self.nav else {
            return false;
        };
        let cm = self.open().controls();
        let need = pagelist::fit_width(list, &self.tabs, text.dialog(self.font), px, &cm);
        let u = self.units();
        let mut w = u.design(need).max(self.list_min);
        while u.rect(Rect::new(MARGIN, 0, w, 0)).width < need {
            w += 1;
        }
        self.set_list_width(w)
    }

    /// Make the page list `w` wide at 100%, the sheet and its pages with it. True when it changed.
    pub(super) fn set_list_width(&mut self, w: i32) -> bool {
        let dx = w - self.list_w;
        if dx == 0 {
            return false;
        }
        self.list_w = w;
        self.size.0 += dx;
        for page in &mut self.pages {
            shift(page, dx, 0);
        }
        self.sync_view();
        true
    }

    /// The 100% rects that show through the page: inside its bevel and off its scrollbars.
    pub(super) fn view(&self) -> form::View {
        form::View {
            rect: self.view_frame().clip(),
            keep: BUTTON_IDS,
        }
    }

    /// At 100%. A bar measures the page with its bevel, hence `edge`.
    pub(super) fn view_frame(&self) -> Frame {
        let (right, bottom) = self.inside_end();
        let top = self.page_top() + PAGE_EDGE;
        let x = MARGIN + self.list_advance() + PAGE_EDGE;
        Frame {
            inside: Rect::new(x, top, right - x, bottom - top),
            reach: self.reach(),
            bar: self.page_bar_len(),
            edge: 2 * PAGE_EDGE,
        }
    }

    /// The page's view laid out under `page`, the page's rect on the surface.
    pub(super) fn page_view(&self, page: Rect) -> scrollview::Layout {
        let w = self.open().controls().scroll;
        scrollview::layout(&self.view_frame(), page.inset(PAGE_EDGE), w)
    }

    /// Where the inside of the page's bevel ends right and down now, at 100%.
    fn inside_end(&self) -> (i32, i32) {
        let (w, h) = self.shown();
        (w - MARGIN - PAGE_EDGE, h - PAGE_BOTTOM - PAGE_EDGE)
    }

    /// At 100% for the look and text size of the last draw, as the layout reserves it.
    pub fn page_bar_len(&self) -> i32 {
        self.pages
            .get(self.tabs.open)
            .map_or(0, |p| p.units().design(p.controls().scroll))
    }

    /// How far right and down the open page's controls reach unscrolled, at 100%, held to the page
    /// as built plus what rewrapped notes pushed down ([`Form::flowed`]). An item reaches as far
    /// down as it draws ([`Form::ink_below`]), less `slack`, the room the page's bevel leaves by
    /// staying 100% wide.
    fn reach(&self) -> (i32, i32) {
        let Some(page) = self.pages.get(self.tabs.open) else {
            return (0, 0);
        };
        let u = page.units();
        let slack = u.len(PAGE_EDGE) - PAGE_EDGE;
        let (right, bottom) = page
            .items
            .iter()
            .enumerate()
            .filter(|(_, it)| !is_button(it))
            .map(|(i, it)| {
                let r = page.flowed(it);
                let ink = u.design((page.ink_below(i) - slack).max(0));
                Rect::new(r.x, r.y, r.width, r.height + ink)
            })
            .fold((0, 0), |(right, bottom), r| {
                (
                    right.max(r.right() + self.scroll.across.top),
                    bottom.max(r.bottom() + self.scroll.down.top),
                )
            });
        let (w, h) = self.size;
        (
            right.min(w - MARGIN - PAGE_EDGE),
            bottom.min(h - PAGE_BOTTOM - PAGE_EDGE + self.flowed_down()),
        )
    }

    /// The one down the page's right edge, then the one along its bottom.
    fn bars(&self) -> (bool, bool) {
        self.view_frame().bars()
    }

    fn page_top(&self) -> i32 {
        PAGE_TOP + self.page_dy
    }

    /// How much of the page shows and how tall its controls reach, at 100%.
    #[cfg(test)]
    pub(super) fn page_span(&self) -> (i32, i32) {
        self.view_frame().span()
    }

    /// How far the page scrolls sideways at 100%.
    #[cfg(test)]
    pub(super) fn hrange(&self) -> i32 {
        self.view_frame().range().0
    }

    /// How far rewrapped notes pushed the open page's controls down ([`Form::flowed`]), at 100%.
    fn flowed_down(&self) -> i32 {
        let Some(page) = self.pages.get(self.tabs.open) else {
            return 0;
        };
        let bottom = |r: fn(&Form, &Item) -> Rect| {
            page.items
                .iter()
                .filter(|it| !is_button(it))
                .map(|it| r(page, it).bottom())
                .max()
                .unwrap_or(0)
        };
        (bottom(Form::flowed) - bottom(|_, it| it.rect)).max(0)
    }

    /// `top` in 100% px, held to the page's range. True when the controls moved.
    pub(super) fn scroll_to(&mut self, top: i32) -> bool {
        let dy = self.scroll.scroll_to(&self.view_frame(), top);
        self.moved((0, dy))
    }

    /// `left` in 100% px, held to the page's range. True when the controls moved.
    pub(super) fn scroll_across(&mut self, left: i32) -> bool {
        let dx = self.scroll.scroll_across(&self.view_frame(), left);
        self.moved((dx, 0))
    }

    /// The page's controls follow the view's offsets moving `by`. True when they moved.
    pub(super) fn moved(&mut self, (dx, dy): Moved) -> bool {
        self.shift_controls(-dx, -dy);
        (dx, dy) != (0, 0)
    }

    fn shift_controls(&mut self, dx: i32, dy: i32) {
        for page in &mut self.pages {
            for it in page.items.iter_mut().filter(|it| !is_button(it)) {
                it.rect.x += dx;
                it.rect.y += dy;
            }
        }
        self.sync_view();
    }

    fn sync_view(&mut self) {
        let view = Some(self.view());
        for page in &mut self.pages {
            page.view = view;
        }
    }

    /// Scrolls the focused control and the label beside it into view, the label first where both do
    /// not fit ([`Form::flowed_with_label`]). True when the controls moved. A host that routes the
    /// page's keys itself calls it after each.
    pub fn reveal_focus(&mut self) -> bool {
        if self.tabs.focused || !self.scrolls() {
            return false;
        }
        let page = self.open();
        let Some(r) = page
            .focus()
            .filter(|&i| !is_button(&page.items[i]))
            .map(|i| page.flowed_with_label(i))
        else {
            return false;
        };
        let by = self.scroll.reveal(&self.view_frame(), r);
        self.moved(by)
    }

    /// A reader's ScrollIntoView of `r`, px on the surface. True when the controls moved.
    pub fn show(&mut self, r: Rect) -> bool {
        if !self.scrolls() {
            return false;
        }
        let page = self.open();
        let (ox, oy) = page.origin;
        let r = page
            .units()
            .covering(Rect::new(r.x - ox, r.y - oy, r.width, r.height));
        let by = self.scroll.reveal(&self.view_frame(), r);
        self.moved(by)
    }

    pub(super) fn scrolls(&self) -> bool {
        self.bars() != (false, false)
    }

    /// Restore Defaults keeps under the page's left edge ([`PropSheet::restore_x`]).
    fn move_buttons(&mut self, dx: i32, dy: i32) {
        for k in 0..self.pages.len() {
            let row = self.pages[k].items.iter_mut();
            for it in row.filter(|it| is_button(it) && it.id != RESTORE) {
                it.rect.x += dx;
                it.rect.y += dy;
            }
            let x = self.pages[k].item(OK).map(|ok| self.restore_x(ok.rect.x));
            if let (Some(x), Some(it)) = (x, self.pages[k].item_mut(RESTORE)) {
                it.rect.x = x;
                it.rect.y += dy;
            }
        }
    }

    fn tab_rows(&self, text: &TextRenderer, px: u32) -> i32 {
        if self.is_list() {
            return 1;
        }
        let text = text.dialog(self.font);
        let u = self.units();
        let width = u.len(self.shown().0 - MARGIN) - u.len(MARGIN);
        tabstrip::row_count(text, px, &self.tabs, width) as i32
    }

    /// How far below their one-row place the pages sit for the rows of tabs, at 100%.
    fn rows_below(&self, text: &TextRenderer, px: u32) -> i32 {
        tabstrip::ROW_H * (self.tab_rows(text, px) - 1)
    }

    /// Makes room for tabs that wrap onto more rows: the sheet grows and every control moves down.
    /// Call it with the renderer the sheet is drawn with, before sizing the window from
    /// [`PropSheet::size`] and again after each [`PropSheet::fit`]. Idempotent. Returns how far the
    /// controls moved.
    pub fn fit_tabs(&mut self, text: &TextRenderer, px: u32) -> i32 {
        let dy = self.rows_below(text, px) - self.page_dy;
        if dy != 0 {
            let cut = (self.scroll.across.short, self.scroll.down.short) != (0, 0);
            let client = self.shown();
            self.size.1 += dy;
            self.page_dy += dy;
            for page in &mut self.pages {
                shift(page, 0, dy);
            }
            self.sync_view();
            if cut {
                self.fit(client);
            }
        }
        dy
    }

    /// Makes the client `size`, as a resizable window does. The pages' own controls stay; a host
    /// lays them out ([`Form::take_layout`]).
    pub fn resize(&mut self, size: (i32, i32)) {
        let (dx, dy) = (size.0 - self.size.0, size.1 - self.size.1);
        if (dx, dy) == (0, 0) {
            return;
        }
        self.size = size;
        self.move_buttons(dx, dy);
        self.sync_view();
    }

    /// The page under `rows` rows of tabs, on the surface: the open tab's row runs into it.
    fn page(&self, rows: i32) -> Rect {
        let u = self.units();
        let (w, h) = self.size;
        let (ox, oy) = self.origin;
        let top = if self.is_list() {
            oy + u.len(PAGE_TOP)
        } else {
            self.strip().1 + PAGE_TOP - STRIP.1 - tabstrip::TAB_H + u.len(tabstrip::TAB_H) * rows
        };
        let x = ox + u.len(MARGIN + self.list_advance());
        let bottom = oy + u.len(h - self.scroll.down.short - PAGE_BOTTOM);
        let right = ox + u.len(w - self.scroll.across.short - MARGIN);
        Rect::new(x, top, right - x, bottom - top)
    }

    fn strip(&self) -> (i32, i32) {
        let u = self.units();
        (
            self.origin.0 + u.len(STRIP.0),
            self.origin.1 + u.len(STRIP.1),
        )
    }

    /// The part of [`PropSheet::layout`] that needs no text: the strip's top-left and the page.
    pub fn frame(&self) -> ((i32, i32), Rect) {
        (self.strip(), self.page(1))
    }

    pub fn layout(&self, text: &TextRenderer, px: u32) -> Layout {
        let page = self.page(self.tab_rows(text, px));
        let u = self.units();
        let (ox, oy) = self.origin;
        let at = |r: Rect| {
            let r = u.rect(r);
            Rect::new(r.x + ox, r.y + oy, r.width, r.height)
        };
        let (ok, cancel, apply) = buttons(self.shown());
        // A shorter set fills the rightmost slots; `draw` and `hit` never reach the empty rects.
        let none = Rect::new(0, 0, 0, 0);
        let (ok, cancel, apply) = match self.buttons {
            Buttons::OkCancelApply => (at(ok), at(cancel), at(apply)),
            Buttons::OkCancel => (at(cancel), at(apply), none),
            Buttons::Close => (at(apply), none, none),
        };
        let strip = self.strip();
        let (tabs, search, list, title) = match &self.nav {
            Nav::Tabs => (
                tabstrip::layout(
                    text.dialog(self.font),
                    px,
                    &self.tabs,
                    strip.0,
                    strip.1,
                    page.width,
                    u,
                ),
                None,
                None,
                none,
            ),
            Nav::List(_) => {
                let (top, bottom) = (u.len(STRIP.1 + 2), u.len(STRIP.1 + 2 + pagelist::ROW_H));
                let title = Rect::new(page.x, oy + top, page.width, bottom - top);
                let search = at(Rect::new(MARGIN, STRIP.1, self.list_w, SEARCH_H));
                let search = (!self.has_row()).then_some(search);
                (Vec::new(), search, self.list_layout(), title)
            }
        };
        let (bar, hbar) = self.bars_in(page);
        Layout {
            strip,
            page,
            tabs,
            search,
            row: self.row_layout(),
            list,
            title,
            ok,
            cancel,
            apply,
            bar,
            hbar,
        }
    }

    /// The one down the page's right edge, then the one along its bottom.
    fn bars_in(&self, page: Rect) -> (Option<Rect>, Option<Rect>) {
        let lay = self.page_view(page);
        (lay.bar, lay.hbar)
    }

    /// `across` is the sideways scrollbar.
    pub(super) fn page_bar_press(&mut self, hit: BarHit, across: bool) {
        let hit = if across {
            Hit::Across(hit)
        } else {
            Hit::Down(hit)
        };
        let by = self.scroll.press(&self.view_frame(), hit);
        self.moved(by);
    }

    /// `None` unless a thumb is held, else whether the page moved.
    pub(super) fn page_bar_drag(&mut self, x: i32, y: i32) -> Option<bool> {
        let lay = self.page_view(self.page(self.page_dy / tabstrip::ROW_H + 1));
        let thumb_min = self.open().controls().thumb_min;
        let by = self
            .scroll
            .drag(&self.view_frame(), &lay, thumb_min, x, y)?;
        Some(self.moved(by))
    }

    #[cfg(test)]
    pub(super) fn bar_parts(&self, bar: Rect) -> crate::classic::widgets::ScrollParts {
        let thumb_min = self.open().controls().thumb_min;
        self.scroll.bar_parts(&self.view_frame(), bar, thumb_min)
    }

    /// What a host's own controls on the page clip to; `None` while the page shows whole.
    pub fn page_clip(&self, text: &TextRenderer, px: u32) -> Option<Rect> {
        if !self.scrolls() {
            return None;
        }
        Some(self.page_view(self.layout(text, px).page).clip)
    }

    /// Where a control a host draws on the page goes: `r`, in the coordinates the page was built
    /// in, on the surface.
    pub fn on_page(&self, r: Rect) -> Rect {
        let (dx, dy) = self.page_offset();
        let page = self.open();
        let r = page
            .units()
            .rect(Rect::new(r.x + dx, r.y + dy, r.width, r.height));
        Rect::new(r.x + page.origin.0, r.y + page.origin.1, r.width, r.height)
    }

    /// Whether the pointer reaches a control a host draws on the page.
    pub fn reaches_page(&self, x: i32, y: i32, text: &TextRenderer, px: u32) -> bool {
        self.page_clip(text, px).is_none_or(|r| r.contains(x, y))
    }

    /// Its scrollbar has the width of the look the open page was last drawn in.
    pub(super) fn list_layout(&self) -> Option<pagelist::Layout> {
        let Nav::List(rows) = &self.nav else {
            return None;
        };
        let (ox, oy) = self.origin;
        let top = match self.has_row() {
            true => STRIP.1,
            false => STRIP.1 + SEARCH_H + SEARCH_GAP,
        };
        let h = self.shown().1 - top - PAGE_BOTTOM;
        let r = self.units().rect(Rect::new(MARGIN, top, self.list_w, h));
        let frame = Rect::new(r.x + ox, r.y + oy, r.width, r.height);
        Some(pagelist::layout(rows, frame, &self.open().controls()))
    }
}
