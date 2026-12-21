//! A property sheet: a [`TabStrip`] over one [`Form`] per tab, with the OK /
//! Cancel / Apply row along the bottom. The sheet appends the three buttons to
//! every page, so a host builds only a page's own controls.
//!
//! For a client area of 398x424: the strip's top-left is (6, 8), the page runs
//! from (6, 28) to 6 px off each side and 36 px off the bottom, and the 75x23
//! buttons sit with their bottoms 7 px above the client's, 6 px apart, the last
//! 6 px from the right edge. Every sheet uses the same margins at its own size.
//!
//! [`PropSheet::with_list`] picks the page from a list ([`pagelist`]) instead.
//! For pages built for a 398x424 client the sheet is 544x424: the list's frame
//! runs from (6, 8), 140 px wide, down to the page's bottom; pages sit 146 px
//! right of where they were built; the open page's name is drawn in bold where
//! the tabs would be. The list is a tab stop like the strip. Up, Down, Home and
//! End on it open pages, and a page opened any way scrolls its row into view
//! ([`PropSheet::reveal_open`]). The keys also rest on a live link row, which
//! opens nothing: its name heads a page cleared to OK, Cancel and Apply
//! ([`PropSheet::resting_link`]). Enter on it, or a press on it, comes back as [`Event::Link`].
//! Tab from it walks those buttons alone and back to the list, and the row stays picked while the
//! buttons, the search field or the address hold the keyboard.
//! A search field over the list is the tab stop before it: Ctrl+F ([`find_key`]) and typing on the
//! list reach it, Escape in it empties it, Enter opens the row the host ranks best
//! ([`PropSheet::set_best_found`]) or else the first row it leaves.
//! Escape cancels a list-mode sheet only while Apply is greyed; with edits pending it does nothing.
//! Under a look with page inks a list-mode sheet is a settings page ([`crate::look::widgets::page`]):
//! the search field and the list stand in a side pane, the open page's name is its heading, the
//! page has no frame and its group boxes draw as sections.
//! Ctrl+Tab, Ctrl+Page Down and their reverses step pages in either mode
//! ([`page_step`]).
//!
//! A list sheet whose host turns the nav row on ([`PropSheet::set_row`], under a look whose frame's
//! glass runs under the client) lays [`navrow`] across the client's top and the rest under it:
//! the row's search field is the sheet's, so the pane holds the list alone. Back and Forward walk
//! the pages opened this session ([`History`]); the host names the crumbs
//! ([`PropSheet::set_trail`]) and answers what [`Event::Row`] asks. The row's keys
//! ([`PropSheet::row_key`]): Alt+Left and Alt+Right go back and forward, Alt+Up to the crumb
//! before the last, Alt+D and F4 edit the address (Enter goes, Esc returns to the crumbs), Ctrl+E
//! and Ctrl+F take the search field. Tab runs address, search, list, page, buttons.
//!
//! Tabs that wrap onto more rows push the page down 18 px a row; a host calls
//! [`PropSheet::fit_tabs`] to grow the sheet by as much.
//!
//! A client smaller than the sheet was built for ([`PropSheet::fit`]) keeps the buttons in its
//! bottom-right corner and scrolls the page's controls under the look's scrollbars, down the
//! page's right edge and along its bottom. A page whose notes rewrapped onto more lines
//! ([`Form::flowed`]) scrolls through what they pushed past its end the same way. A bar takes
//! its width from the page, so a control under it brings in the other bar.
//!
//! Pages are built in the client's coordinates (outer minus the 3 px frame and
//! 21 px caption) for 100% text. A host that draws the sheet inside a frame of
//! its own places the client with [`PropSheet::place`]; from then on the pages,
//! [`PropSheet::layout`] and [`PropSheet::hit`] are in that surface's coordinates.
//! The sheet grows with the text size it was last drawn at
//! ([`PropSheet::drawn_with`]) as its pages do: [`PropSheet::client`] is its size.
//!
//! The buttons are items on each page's [`Form`], so they get its Tab order and
//! access keys: Tab runs off the page's last control onto OK, Cancel and a live
//! Apply, then onto the tab strip and back into the page
//! ([`PropSheet::strip_key`]). Alt+A presses Apply.

use crate::classic::widgets::{BUTTON_H, BUTTON_W, BarHit};
use crate::controls::form::{self, Control, Form, Item};
use crate::controls::navrow::{self, NavRow};
use crate::controls::pagelist::{self, PageList, Pick};
use crate::controls::scrollview::ScrollView;
use crate::controls::tabstrip::TabStrip;
use crate::raster::Rect;
use crate::text::DialogFont;

mod access_tree;
mod draw;
mod history;
mod input;
mod layout;
mod nav;
mod row;
pub use draw::{draw, draw_popups};
pub use history::History;
pub use nav::{StripKey, find_key, page_step};
pub use row::{RowAsk, RowMenu, RowPointer};

pub const OK: &str = "ok";
pub const CANCEL: &str = "cancel";
pub const APPLY: &str = "apply";
/// Restore Defaults at the button row's left end, on the pages a host gives it
/// ([`PropSheet::set_restore`]); pressing it comes back as the page's `Pressed(RESTORE)`.
pub const RESTORE: &str = "restore_defaults";
/// Restore Defaults' least width, wider than the row's other buttons for its label; a label
/// that needs more room widens it ([`PropSheet::fit_list`]).
pub const RESTORE_W: i32 = 96;
/// The room Restore Defaults keeps each side of its label, at 100%.
const RESTORE_PAD: i32 = 4;

const STRIP: (i32, i32) = (6, 8);
const MARGIN: i32 = 6;
/// The page's top with one row of tabs; each further row adds `tabstrip::ROW_H`.
const PAGE_TOP: i32 = 28;
const PAGE_BOTTOM: i32 = 36;
const BUTTON_BOTTOM: i32 = 7;
const BUTTON_PITCH: i32 = BUTTON_W + 6;
/// The page's bevel, which the scrollbar and the scrolled controls keep inside.
const PAGE_EDGE: i32 = 2;
/// The search field's height in list mode; the list starts `SEARCH_GAP` under it.
const SEARCH_H: i32 = 20;
const SEARCH_GAP: i32 = 4;
const BUTTON_IDS: &[&str] = &[OK, CANCEL, APPLY, RESTORE];

/// Which buttons the sheet's row holds. Each set fills the slots from the right,
/// so OK / Cancel sit where Cancel and Apply would.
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
    /// The buttons on every page; [`Layout`] reports an empty rect for a slot the
    /// set leaves out.
    pub buttons: Buttons,
    /// The client's top-left on the surface the sheet is drawn on.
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
    /// The page's scroll in a client smaller than the sheet ([`PropSheet::fit`]), at 100%: each
    /// way's `short` is how much smaller than `size` the client is.
    scroll: ScrollView,
    /// How much wider than built the sheet is for its page's scrollbar, at 100%
    /// ([`PropSheet::fit_bar_room`]).
    bar_room: i32,
    /// The nav row; its search field is the one over the page list, in the row or in the pane.
    pub row: NavRow,
    /// The row's height on the surface, 0 while it is off ([`PropSheet::set_row`]).
    row_h: i32,
    /// The client's top-left on the surface, where the row starts; `origin` is `row_h` below it.
    outer: (i32, i32),
    /// The pages opened this session, which Back and Forward walk.
    pub history: History,
    /// What the last [`Event::Row`] asks, until [`PropSheet::take_row`].
    asked: Option<RowAsk>,
    /// The page open when a search first turned the sheet, while the page it shows is one the
    /// search opened ([`PropSheet::open_found`]).
    found: Option<usize>,
    /// The row the host ranks first for the query ([`PropSheet::set_best_found`]).
    best_found: Option<Pick>,
    /// The field has the keyboard: neither the list (`tabs.focused`) nor the page does.
    pub search_focused: bool,
    /// The link a press or Enter opened, until the next key: the hint then says its program
    /// opened instead of asking for Enter.
    opened_link: Option<usize>,
    /// Where the last paste key was pressed ([`PropSheet::paste`]).
    paste_to: Option<PasteTo>,
    /// Edits wait for Apply even while it is greyed (a write still out): Escape then leaves a
    /// list-mode sheet open as a lit Apply does.
    pub unapplied: bool,
}

/// The search field, or the page whose edit a paste was asked in.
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
    /// The search field, with the byte a press there puts the caret at.
    Search(usize),
    /// A link row of the page list, greyed or not.
    Link(usize),
    ListBar(BarHit),
    List,
    /// The page's scrollbar, while the page scrolls ([`PropSheet::fit`]).
    PageBar(BarHit),
    /// The page's sideways scrollbar, along its bottom.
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
    /// The nav row, while it is on.
    pub row: Option<navrow::Layout>,
    pub list: Option<pagelist::Layout>,
    pub title: Rect,
    pub ok: Rect,
    pub cancel: Rect,
    pub apply: Rect,
    /// The page's scrollbar, while the page scrolls ([`PropSheet::fit`]).
    pub bar: Option<Rect>,
    /// The page's sideways scrollbar, while the page scrolls sideways.
    pub hbar: Option<Rect>,
}

fn buttons(size: (i32, i32)) -> (Rect, Rect, Rect) {
    let (w, h) = size;
    let y = h - BUTTON_BOTTOM - BUTTON_H;
    let x = w - MARGIN - BUTTON_W;
    let at = |k: i32| Rect::new(x - k * BUTTON_PITCH, y, BUTTON_W, BUTTON_H);
    (at(2), at(1), at(0))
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

/// What a page cleared under a resting link keeps: OK, Cancel and Apply, not the hidden page's
/// Restore Defaults.
fn kept_cleared(it: &Item) -> bool {
    is_button(it) && it.id != RESTORE
}

impl PropSheet {
    /// A sheet of `pages`, one per label, at client `size`. Each page gains the
    /// sheet's buttons; Apply starts greyed. Panics unless there is one page per
    /// label.
    pub fn new(labels: &[impl AsRef<str>], pages: Vec<Form>, size: (i32, i32)) -> PropSheet {
        PropSheet::with_buttons(labels, pages, size, Buttons::OkCancelApply)
    }

    pub fn with_buttons(
        labels: &[impl AsRef<str>],
        pages: Vec<Form>,
        size: (i32, i32),
        buttons: Buttons,
    ) -> PropSheet {
        assert_eq!(labels.len(), pages.len(), "one page per tab");
        let mut sheet = PropSheet {
            tabs: TabStrip::new(&labels.iter().map(AsRef::as_ref).collect::<Vec<_>>(), 0),
            pages: Vec::new(),
            size,
            buttons,
            origin: (0, 0),
            page_dy: 0,
            font: pages.first().map(|p| p.font).unwrap_or_default(),
            nav: Nav::Tabs,
            list_w: pagelist::WIDTH,
            list_min: pagelist::WIDTH,
            restore_w: RESTORE_W,
            scroll: ScrollView::default(),
            bar_room: 0,
            row: NavRow::default(),
            row_h: 0,
            outer: (0, 0),
            history: History::default(),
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

    /// A sheet whose pages are picked from a list down its left side ([`pagelist`]):
    /// `groups` are the headings, each with its rows, and `pages` one per
    /// [`pagelist::Item::Page`] in that order, built for a `client` sized sheet. The
    /// sheet is [`pagelist::ADVANCE`] wider until [`PropSheet::fit_list`] widens the list.
    /// Labels carry no `&` access key. Panics unless there is one page per page row.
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
        assert_eq!(labels.len(), pages.len(), "one page per tab");
        let mut sheet = PropSheet {
            tabs: TabStrip::new(&labels, 0),
            pages: Vec::new(),
            size: (client.0 + pagelist::ADVANCE, client.1),
            buttons: Buttons::OkCancelApply,
            origin: (0, 0),
            page_dy: 0,
            font: pages.first().map(|p| p.font).unwrap_or_default(),
            nav: Nav::List(PageList::new(groups)),
            list_w: pagelist::WIDTH,
            list_min: pagelist::WIDTH,
            restore_w: RESTORE_W,
            scroll: ScrollView::default(),
            bar_room: 0,
            row: NavRow::default(),
            row_h: 0,
            outer: (0, 0),
            history: History::default(),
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

    /// This list sheet with its page list `w` wide at 100%, and never narrower.
    pub fn with_list_width(mut self, w: i32) -> PropSheet {
        self.list_min = w;
        self.set_list_width(w);
        self
    }

    /// The page list, in list mode.
    pub fn list_mut(&mut self) -> Option<&mut PageList> {
        match &mut self.nav {
            Nav::List(list) => Some(list),
            Nav::Tabs => None,
        }
    }

    /// Whether the pages are picked from a list ([`PropSheet::with_list`]).
    pub fn is_list(&self) -> bool {
        matches!(self.nav, Nav::List(_))
    }

    /// The page's left edge from where it starts in tabs mode: the page list and the margin
    /// after it, in list mode.
    pub fn list_advance(&self) -> i32 {
        if self.is_list() {
            self.list_w + pagelist::ADVANCE - pagelist::WIDTH
        } else {
            0
        }
    }

    /// How far every page's rects have moved from where they were built, at 100%: the list's
    /// advance, the rows of tabs and the page's scroll. The origin is the pages' [`Form::origin`].
    pub fn page_offset(&self) -> (i32, i32) {
        (
            self.list_advance() - self.scroll.across.top,
            self.page_dy - self.scroll.down.top,
        )
    }

    /// The client size at 100%: [`PropSheet::size`] less what [`PropSheet::fit`] cut.
    pub fn shown(&self) -> (i32, i32) {
        (
            self.size.0 - self.scroll.across.short,
            self.size.1 - self.scroll.down.short,
        )
    }

    fn dress(&self, mut page: Form, apply: bool) -> Form {
        page.font = self.font;
        page.origin = self.origin;
        page.view = Some(self.view());
        page.sections = self.is_list();
        let (dx, dy) = self.page_offset();
        shift(&mut page, dx, dy);
        let at = |r: Rect| r;
        let (ok, cancel, apply_r) = buttons(self.shown());
        let row = match self.buttons {
            Buttons::OkCancelApply => vec![
                Item::button(OK, at(ok), &tr!("ok"), true, true),
                Item::button(CANCEL, at(cancel), &tr!("cancel"), true, false),
                Item::button(APPLY, at(apply_r), &tr!("apply"), apply, false),
            ],
            Buttons::OkCancel => vec![
                Item::button(OK, at(cancel), &tr!("ok"), true, true),
                Item::button(CANCEL, at(apply_r), &tr!("cancel"), true, false),
            ],
            Buttons::Close => vec![Item::button(OK, at(apply_r), &tr!("close"), true, true)],
        };
        page.items.extend(row);
        // A page with no controls of its own starts on OK.
        if page.focus().is_none() && !page.parked() {
            page.focus_id(OK);
        }
        page
    }

    /// Replace page `i` with `page`, built in client coordinates: it gains the sheet's buttons,
    /// Apply lit and shielded as it stood on the page it replaces, and the field a paste was asked
    /// in there. The focus is `page`'s own, none while the strip or the search field holds the
    /// keyboard.
    pub fn set_page(&mut self, i: usize, page: Form) {
        let Some(old) = self.pages.get(i) else {
            return;
        };
        let lit = |id| {
            matches!(
                old.item(id).map(|it| &it.control),
                Some(Control::Button { enabled: true, .. })
            )
        };
        let (apply, restore) = (lit(APPLY), old.item(RESTORE).map(|_| lit(RESTORE)));
        let shield = old.item(APPLY).is_some_and(|it| it.shield);
        let mut page = self.dress(page, apply);
        page.set_shield(APPLY, shield);
        page.carry_paste(old);
        self.pages[i] = page;
        if let Some(on) = restore {
            self.set_restore(i, true);
            self.pages[i].set_enabled(RESTORE, on);
        }
        if (self.tabs.focused || self.search_focused) && i == self.tabs.open {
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

    /// Give page `i` Restore Defaults at the button row's left end, under the page's left edge,
    /// or take it away. It comes before OK in the tab order and stays put while the page scrolls.
    /// It holds its access key only while the letter is free on the page ([`restore_label`]),
    /// checked again on every call.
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
    }

    fn restore_rect(&self) -> Rect {
        let (ok, ..) = buttons(self.shown());
        Rect::new(self.restore_x(ok.x), ok.y, self.restore_w, BUTTON_H)
    }

    /// Restore Defaults' x with OK at `ok_x`: under the page's left edge, or as far left as
    /// the margin when OK comes closer than a button gap.
    fn restore_x(&self, ok_x: i32) -> i32 {
        let gap = BUTTON_PITCH - BUTTON_W;
        (MARGIN + self.list_advance())
            .min(ok_x - gap - self.restore_w)
            .max(MARGIN)
    }

    /// Whether Apply is lit on the open page.
    pub fn apply_lit(&self) -> bool {
        matches!(
            self.open().item(APPLY).map(|it| &it.control),
            Some(Control::Button { enabled: true, .. })
        )
    }

    /// Grey or ungrey Apply on every page (the sheet shares one button row). A page whose focus
    /// was on Apply as it greys moves it to OK.
    pub fn set_apply_enabled(&mut self, on: bool) {
        for page in &mut self.pages {
            if let Some(Item {
                control: Control::Button { enabled, .. },
                ..
            }) = page.item_mut(APPLY)
            {
                *enabled = on;
            }
            if !on && page.focus().is_some_and(|f| page.items[f].id == APPLY) {
                page.focus_id(OK);
            }
        }
    }
}

/// Restore Defaults' label on `page`, keyed while no other control there holds its letter, nor
/// the nav row (`row`) its Alt+D. Where the letter is taken it has no key, so no other key moves.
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

/// A status window: a sheet whose only button is Close, in the rightmost slot,
/// flush with the page's right edge. It carries the [`OK`] id, so Enter, Escape
/// and the button come back as [`Event::Ok`] or [`Event::Cancel`], treated alike.
/// Panics unless there is one page per label.
pub fn close_only(labels: &[&str], pages: Vec<Form>, size: (i32, i32)) -> PropSheet {
    PropSheet::with_buttons(labels, pages, size, Buttons::Close)
}

#[cfg(test)]
mod tests;
