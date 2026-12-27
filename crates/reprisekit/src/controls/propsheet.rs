//! A property sheet: one [`Form`] per page under a [`TabStrip`], or beside a list of pages
//! ([`PropSheet::with_list`]), over a row of OK, Cancel and Apply. The sheet adds the buttons to
//! every page, so a host builds only a page's own controls, in client coordinates at 100% text.
//! Once a host places the client ([`PropSheet::place`]), pages, layout and hits are in that
//! surface's coordinates.
//!
//! In a list sheet the keys also rest on a live link row, which opens nothing: Enter or a press
//! sends [`Event::Link`]. Escape cancels only while Apply is greyed, so it never drops edits.
//!
//! A client smaller than the sheet was built for ([`PropSheet::fit`]) keeps the buttons in its
//! corner and scrolls the page's controls, as does a page whose notes grew ([`Form::flowed`]). One
//! scrollbar takes its width from the page, so it can bring in the other.

use crate::classic::widgets::{BUTTON_H, BUTTON_W, BarHit};
use crate::controls::form::{self, CANCEL, Control, Form, Item, OK};
use crate::controls::navrow::{self, NavRow};
use crate::controls::pagelist::{self, PageList, Pick};
use crate::controls::scrollview::ScrollView;
use crate::controls::tabstrip::TabStrip;
use crate::history::History;
use crate::raster::Rect;
use crate::text::DialogFont;

mod access_tree;
mod draw;
mod input;
mod layout;
mod nav;
mod row;
pub use draw::{draw, draw_popups};
pub use nav::{StripKey, find_key, page_step};
pub use row::{RowAsk, RowMenu, RowPointer};

/// How many pages behind the open one Back reaches.
const RECENT: usize = 16;

pub const APPLY: &str = "apply";
/// On the pages a host gives it ([`PropSheet::set_restore`]); comes back as `Pressed(RESTORE)`.
pub const RESTORE: &str = "restore_defaults";
/// The least width; [`PropSheet::fit_list`] widens it for a longer label.
pub const RESTORE_W: i32 = 96;
/// Each side of the label, at 100%.
const RESTORE_PAD: i32 = 4;

const STRIP: (i32, i32) = (6, 8);
const MARGIN: i32 = 6;
/// The page's top with one row of tabs; each further row adds `tabstrip::ROW_H`.
const PAGE_TOP: i32 = 28;
const PAGE_BOTTOM: i32 = 36;
const BUTTON_BOTTOM: i32 = 7;
const BUTTON_GAP: i32 = 6;
/// The page's bevel, which the scrollbar and the scrolled controls keep inside.
const PAGE_EDGE: i32 = 2;
const SEARCH_H: i32 = 20;
const SEARCH_GAP: i32 = 4;
const BUTTON_IDS: &[&str] = &[OK, CANCEL, APPLY, RESTORE];

/// Each set fills the slots from the right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Buttons {
    OkCancelApply,
    OkCancel,
    Close,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Nav {
    Tabs,
    List(PageList),
}

#[derive(Clone, Debug)]
pub struct PropSheet {
    pub tabs: TabStrip,
    pub pages: Vec<Form>,
    pub size: (i32, i32),
    /// [`Layout`] has an empty rect for a slot the set leaves out.
    pub buttons: Buttons,
    /// Where the sheet starts on the surface, under the nav row.
    origin: (i32, i32),
    page_dy: i32,
    /// The dialog font the whole sheet is set in: its first page's.
    pub font: DialogFont,
    pub nav: Nav,
    /// The page list's width at 100%, in list mode ([`PropSheet::fit_list`]).
    list_w: i32,
    /// The narrowest [`PropSheet::fit_list`] leaves the list ([`PropSheet::with_list_width`]).
    list_min: i32,
    /// Restore Defaults' width at 100% ([`PropSheet::fit_list`]).
    restore_w: i32,
    /// At 100%; each way's `short` is how much smaller than `size` the client is.
    scroll: ScrollView,
    /// Extra width for the page's scrollbar, at 100% ([`PropSheet::fit_bar_room`]).
    bar_room: i32,
    /// The nav row; its search field is the one over the page list, in the row or in the pane.
    pub row: NavRow,
    /// The row's height on the surface, 0 while it is off ([`PropSheet::set_row`]).
    row_h: i32,
    /// The client's top-left on the surface, where the row starts; `origin` is `row_h` below it.
    outer: (i32, i32),
    pub history: History<usize, { RECENT + 1 }>,
    /// What the last [`Event::Row`] asks, until [`PropSheet::take_row`].
    asked: Option<RowAsk>,
    /// The page that was open before a search turned the sheet ([`PropSheet::open_found`]).
    found: Option<usize>,
    /// The row the host ranks first for the query ([`PropSheet::set_best_found`]).
    best_found: Option<Pick>,
    /// The field has the keyboard: neither the list (`tabs.focused`) nor the page does.
    pub search_focused: bool,
    /// The link last opened, until the next key: the hint then says its program opened.
    opened_link: Option<usize>,
    /// Where the last paste key was pressed ([`PropSheet::paste`]).
    paste_to: Option<PasteTo>,
    /// Edits wait while Apply is greyed (a write still out): Escape leaves a list sheet open.
    pub unapplied: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PasteTo {
    Address,
    Search,
    Page(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    None,
    Redraw,
    Page(usize, form::Event),
    Ok,
    Cancel,
    Apply,
    /// Link `k` of the page list was pressed, or Enter was pressed with the list resting on it.
    Link(usize),
    /// The search field's text changed; it is the row's ([`NavRow::search`]).
    Search,
    /// The nav row asks something of the host: [`PropSheet::take_row`] holds what.
    Row,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Tab(usize),
    /// The byte a press puts the caret at.
    Search(usize),
    /// A link row of the page list, greyed or not.
    Link(usize),
    ListBar(BarHit),
    List,
    PageBar(BarHit),
    PageHBar(BarHit),
    /// The nav row, which [`PropSheet::row_pointer`] takes.
    Row,
    Control(form::Hit),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub strip: (i32, i32),
    pub page: Rect,
    pub tabs: Vec<Rect>,
    /// The search field, in list mode while the nav row is off.
    pub search: Option<Rect>,
    pub row: Option<navrow::Layout>,
    pub list: Option<pagelist::Layout>,
    pub title: Rect,
    pub ok: Rect,
    pub cancel: Rect,
    pub apply: Rect,
    /// The page's scrollbar, while the page scrolls ([`PropSheet::fit`]).
    pub bar: Option<Rect>,
    pub hbar: Option<Rect>,
}

fn shift(page: &mut Form, dx: i32, dy: i32) {
    for item in &mut page.items {
        item.rect.x += dx;
        item.rect.y += dy;
    }
}

fn is_button(it: &Item) -> bool {
    BUTTON_IDS.contains(&it.id)
}

/// What stays while the list rests on a link: not the hidden page's Restore Defaults.
fn kept_cleared(it: &Item) -> bool {
    is_button(it) && it.id != RESTORE
}

impl PropSheet {
    /// Apply starts greyed. Panics unless there is one page per label.
    pub fn new(labels: &[impl AsRef<str>], pages: Vec<Form>, size: (i32, i32)) -> PropSheet {
        PropSheet::with_buttons(labels, pages, size, Buttons::OkCancelApply)
    }

    pub fn with_buttons(
        labels: &[impl AsRef<str>],
        pages: Vec<Form>,
        size: (i32, i32),
        buttons: Buttons,
    ) -> PropSheet {
        let labels: Vec<&str> = labels.iter().map(AsRef::as_ref).collect();
        PropSheet::build(&labels, pages, size, buttons, Nav::Tabs)
    }

    fn build(
        labels: &[&str],
        pages: Vec<Form>,
        size: (i32, i32),
        buttons: Buttons,
        nav: Nav,
    ) -> PropSheet {
        assert_eq!(labels.len(), pages.len(), "one page per tab");
        let mut sheet = PropSheet {
            tabs: TabStrip::new(labels, 0),
            pages: Vec::new(),
            size,
            buttons,
            origin: (0, 0),
            page_dy: 0,
            font: pages.first().map(|p| p.font).unwrap_or_default(),
            nav,
            list_w: pagelist::WIDTH,
            list_min: pagelist::WIDTH,
            restore_w: RESTORE_W,
            scroll: ScrollView::default(),
            bar_room: 0,
            row: NavRow::default(),
            row_h: 0,
            outer: (0, 0),
            history: History::new(0),
            asked: None,
            found: None,
            best_found: None,
            search_focused: false,
            opened_link: None,
            paste_to: None,
            unapplied: false,
        };
        sheet.pages = pages.into_iter().map(|p| sheet.dress(p, false)).collect();
        sheet
    }

    /// `pages` are one per [`pagelist::Item::Page`], built for a `client` sized sheet; the sheet is
    /// [`pagelist::ADVANCE`] wider. Labels carry no `&` access key. Panics unless there is one page
    /// per page row.
    pub fn with_list(
        groups: &[(&str, &[pagelist::Item<'_>])],
        pages: Vec<Form>,
        client: (i32, i32),
    ) -> PropSheet {
        let labels: Vec<&str> = groups
            .iter()
            .flat_map(|(_, items)| items.iter())
            .filter_map(|it| match it {
                pagelist::Item::Page(l) => Some(*l),
                pagelist::Item::Link { .. } => None,
            })
            .collect();
        let size = (client.0 + pagelist::ADVANCE, client.1);
        let nav = Nav::List(PageList::new(groups));
        PropSheet::build(&labels, pages, size, Buttons::OkCancelApply, nav)
    }

    /// This list sheet with its page list `w` wide at 100%, and never narrower.
    pub fn with_list_width(mut self, w: i32) -> PropSheet {
        self.list_min = w;
        self.set_list_width(w);
        self
    }

    pub fn list_mut(&mut self) -> Option<&mut PageList> {
        match &mut self.nav {
            Nav::List(list) => Some(list),
            Nav::Tabs => None,
        }
    }

    pub fn is_list(&self) -> bool {
        matches!(self.nav, Nav::List(_))
    }

    /// The page list and the margin after it; 0 in tabs mode.
    pub fn list_advance(&self) -> i32 {
        if self.is_list() { self.list_w + pagelist::ADVANCE - pagelist::WIDTH } else { 0 }
    }

    /// How far the pages' rects have moved from where they were built, at 100%.
    pub fn page_offset(&self) -> (i32, i32) {
        (self.list_advance() - self.scroll.across.top, self.page_dy - self.scroll.down.top)
    }

    /// The client size at 100%: [`PropSheet::size`] less what [`PropSheet::fit`] cut.
    pub fn shown(&self) -> (i32, i32) {
        (self.size.0 - self.scroll.across.short, self.size.1 - self.scroll.down.short)
    }

    /// OK's, Cancel's and Apply's at 100%: a shorter set fills the rightmost slots and leaves the
    /// others empty. All are narrower where they leave Restore Defaults no room.
    fn button_rects(&self) -> (Rect, Rect, Rect) {
        let (w, h) = self.shown();
        let mut bw = BUTTON_W;
        if self.pages.iter().any(|p| p.item(RESTORE).is_some()) {
            bw = bw.min((w - 2 * MARGIN - self.restore_w) / 3 - BUTTON_GAP);
        }
        let y = h - BUTTON_BOTTOM - BUTTON_H;
        let at = |k: i32| Rect::new(w - MARGIN - bw - k * (bw + BUTTON_GAP), y, bw, BUTTON_H);
        let none = Rect::new(0, 0, 0, 0);
        match self.buttons {
            Buttons::OkCancelApply => (at(2), at(1), at(0)),
            Buttons::OkCancel => (at(1), at(0), none),
            Buttons::Close => (at(0), none, none),
        }
    }

    fn dress(&self, mut page: Form, apply: bool) -> Form {
        page.font = self.font;
        page.origin = self.origin;
        page.view = Some(self.view());
        page.sections = self.is_list();
        let (dx, dy) = self.page_offset();
        shift(&mut page, dx, dy);
        let (ok, cancel, apply_r) = self.button_rects();
        let row = match self.buttons {
            Buttons::OkCancelApply => vec![
                Item::button(OK, ok, &tr!("ok"), true, true),
                Item::button(CANCEL, cancel, &tr!("cancel"), true, false),
                Item::button(APPLY, apply_r, &tr!("apply"), apply, false),
            ],
            Buttons::OkCancel => vec![
                Item::button(OK, ok, &tr!("ok"), true, true),
                Item::button(CANCEL, cancel, &tr!("cancel"), true, false),
            ],
            Buttons::Close => vec![Item::button(OK, ok, &tr!("close"), true, true)],
        };
        page.items.extend(row);
        // A page with no controls of its own starts on OK.
        if page.focus().is_none() && !page.parked() {
            page.focus_id(OK);
        }
        page
    }

    /// Built in client coordinates. The buttons' state, a pending paste, the pointer and the focus
    /// carry over, but not to OK where the old page had no control of its own to focus.
    pub fn set_page(&mut self, i: usize, page: Form) {
        let Some(old) = self.pages.get(i) else {
            return;
        };
        let lit = |id| old.enabled(id) == Some(true);
        let (apply, restore) = (lit(APPLY), old.item(RESTORE).map(|_| lit(RESTORE)));
        let shield = old.item(APPLY).is_some_and(|it| it.shield);
        let mut page = self.dress(page, apply);
        shield_apply(&mut page, shield);
        page.carry_paste(old);
        let old = std::mem::replace(&mut self.pages[i], page);
        if let Some(on) = restore {
            self.set_restore(i, true);
            self.pages[i].set_enabled(RESTORE, on);
        }
        let own = (old.items.iter().take_while(|it| ![RESTORE, OK].contains(&it.id)))
            .any(|it| old.can_focus(it.id));
        match own || old.focus().is_none_or(|f| old.items[f].id != OK) {
            true => self.pages[i].carry_place(&old),
            false => self.pages[i].carry_pointer(&old),
        }
        if self.off_page() && i == self.tabs.open {
            self.pages[i].set_focus(None);
        }
    }

    pub fn set_pages(&mut self, pages: Vec<Form>) {
        assert_eq!(pages.len(), self.pages.len(), "one page per tab");
        for (i, page) in pages.into_iter().enumerate() {
            self.set_page(i, page);
        }
    }

    pub fn open(&self) -> &Form {
        &self.pages[self.tabs.open]
    }

    pub fn open_mut(&mut self) -> &mut Form {
        &mut self.pages[self.tabs.open]
    }

    /// Give page `i` Restore Defaults, or take it away. Each call checks again whether its access
    /// key is free ([`restore_label`]).
    pub fn set_restore(&mut self, i: usize, shown: bool) {
        let at = self.restore_rect();
        let row = self.has_row();
        let Some(page) = self.pages.get_mut(i) else {
            return;
        };
        let have = page.items.iter().position(|it| it.id == RESTORE);
        // Inserting or removing moves the row's indices: the focus is put back by id.
        let focused = page.focus().map(|f| page.items[f].id);
        match (have, shown) {
            (None, true) => {
                let ok = page.items.iter().position(|it| it.id == OK);
                let button = Item::button(RESTORE, at, &restore_label(page, row), true, false);
                page.items.insert(ok.unwrap_or(page.items.len()), button);
            }
            (Some(k), true) => {
                let label = restore_label(page, row);
                if let Control::Button { label: l, .. } = &mut page.items[k].control {
                    *l = label;
                }
                return;
            }
            (Some(k), false) => {
                page.items.remove(k);
            }
            (None, false) => return,
        }
        match focused {
            Some(RESTORE) if !shown => page.focus_id(OK),
            Some(id) => page.focus_id(id),
            None => {}
        }
        self.place_buttons();
    }

    /// Under the page's left edge, or further left when OK comes closer than a gap.
    fn restore_rect(&self) -> Rect {
        let (ok, ..) = self.button_rects();
        let x = (MARGIN + self.list_advance()).min(ok.x - BUTTON_GAP - self.restore_w);
        Rect::new(x, ok.y, self.restore_w, BUTTON_H)
    }

    fn place_buttons(&mut self) {
        let ((ok, cancel, apply), restore) = (self.button_rects(), self.restore_rect());
        for page in &mut self.pages {
            for (id, r) in [(OK, ok), (CANCEL, cancel), (APPLY, apply), (RESTORE, restore)] {
                if let Some(it) = page.item_mut(id) {
                    it.rect = r;
                }
            }
        }
    }

    pub fn apply_lit(&self) -> bool {
        self.open().enabled(APPLY) == Some(true)
    }

    /// On every page, as they share one button row. The focus moves from a greyed Apply to OK.
    pub fn set_apply_enabled(&mut self, on: bool) {
        for page in &mut self.pages {
            if let Some(Item { control: Control::Button { enabled, .. }, shield, .. }) =
                page.item_mut(APPLY)
            {
                *enabled = on;
                let shield = *shield;
                shield_apply(page, shield);
            }
            if !on && page.focus().is_some_and(|f| page.items[f].id == APPLY) {
                page.focus_id(OK);
            }
        }
    }
}

/// The administrator shield on Apply, and on OK while Apply is lit: else OK only closes.
pub fn shield_apply(page: &mut Form, on: bool) {
    page.set_shield(APPLY, on);
    page.set_shield(OK, on && page.enabled(APPLY) == Some(true));
}

/// Keyed while no control on `page`, nor the nav row's Alt+D, holds its letter.
fn restore_label(page: &Form, row: bool) -> String {
    let keyed = tr!("restore-defaults");
    let taken = |k| {
        (row && k == row::ADDRESS_KEY)
            || (page.items.iter()).any(|it| it.id != RESTORE && it.access_letter() == Some(k))
    };
    match crate::text::access_key(&keyed) {
        Some(k) if taken(k) => crate::text::escape_mnemonic(&crate::text::split_mnemonic(&keyed).0),
        _ => keyed,
    }
}

/// A status window with Close alone. Close carries the [`OK`] id, so Enter, Escape and the button
/// come back as [`Event::Ok`] or [`Event::Cancel`], treated alike. Panics unless there is one page
/// per label.
pub fn close_only(labels: &[&str], pages: Vec<Form>, size: (i32, i32)) -> PropSheet {
    PropSheet::with_buttons(labels, pages, size, Buttons::Close)
}

#[cfg(test)]
mod tests;
