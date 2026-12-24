//! The nav row's pointer and keys, its history walk and its crumbs (see the module doc).

use crate::controls::addressbar;
use crate::controls::breadcrumb::{self, Crumb};
use crate::controls::form;
use crate::controls::hosted::Hosted;
use crate::controls::navrow::{self, Hit};
use crate::controls::pagelist::Pick;
use crate::pointer::Shape;
use crate::raster::{Canvas, Rect};
use crate::text::TextRenderer;
use crate::textedit::keysym;

use super::{Event, PasteTo, PropSheet};

/// Alt with this letter edits the address, unless the page holds it.
pub(super) const ADDRESS_KEY: char = 'd';

/// A menu the row asks the host to open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowMenu {
    /// The pages behind and ahead ([`PropSheet::recent`]).
    Recent,
    /// The chevron after crumb `i`.
    Chevron(usize),
    /// «: the crumbs folded into it ([`PropSheet::folded`]).
    Folded,
}

/// What an [`Event::Row`] asks of the host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowAsk {
    /// Back, Forward or the recent places drop opened another page; the focus stays.
    Turned,
    /// A crumb's target, or the text typed into the address.
    Go(String),
    /// A menu under this box; [`PropSheet::menu_closed`] once it is gone.
    Menu(RowMenu, Rect),
}

/// The pointer, for [`PropSheet::row_pointer`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowPointer {
    /// With whether Shift extends a field's selection to it.
    Press(i32, i32, bool),
    Release(i32, i32),
    Motion(i32, i32),
    Leave,
}

impl PropSheet {
    /// The crumbs the row shows, the text the address edits from, the place the search cue
    /// names and the place's icon. The address leaves edit mode. The last crumb is the open page,
    /// a [`leaf`](crate::controls::breadcrumb::Breadcrumb::leaf).
    pub fn set_trail(&mut self, crumbs: Vec<Crumb>, text: &str, cue: &str, icon: Option<Canvas>) {
        self.row.crumbs.set_place(crumbs, icon, text);
        self.row.crumbs.leaf = true;
        self.row.search.set_cue(cue);
    }

    /// The search field holds `text`, as if typed; the host runs the search.
    pub fn set_search(&mut self, text: &str) {
        self.row.search.clear();
        self.row.search.edit.paste(text, &[]);
    }

    /// What the last [`Event::Row`] asked.
    pub fn take_row(&mut self) -> Option<RowAsk> {
        self.asked.take()
    }

    fn ask(&mut self, a: RowAsk) -> Event {
        self.asked = Some(a);
        Event::Row
    }

    /// The menu the row asked for closed.
    pub fn menu_closed(&mut self) {
        self.row.menu_closed();
    }

    /// The address edits: the keyboard leaves the page, the list and the search field for it.
    pub fn editing_address(&self) -> bool {
        self.row.crumbs.editing()
    }

    /// The part of the nav row with the keyboard: the address while it edits, else the search
    /// field while it has the keyboard.
    pub fn row_focus(&self) -> Option<navrow::Focus> {
        match () {
            _ if self.editing_address() => Some(navrow::Focus::Address),
            _ if self.search_focused => Some(navrow::Focus::Search),
            _ => None,
        }
    }

    /// Walk `n` pages through the history, back while negative ([`super::History::step`]):
    /// [`RowAsk::Turned`] when another page opened, the host leaving the focus where it was.
    pub fn history_step(&mut self, n: isize) -> Event {
        if !self.has_row() {
            return Event::None;
        }
        let Some(k) = self.history.step(n) else {
            return Event::None;
        };
        self.found = None;
        self.turn_to(k);
        self.sync_history();
        self.ask(RowAsk::Turned)
    }

    /// The recent places drop's rows: each page's name, whether it is the open one, and the
    /// [`PropSheet::history_step`] that reaches it.
    pub fn recent(&self) -> Vec<(String, bool, isize)> {
        (self.history.rows().into_iter())
            .filter_map(|(p, n)| Some((self.tabs.labels.get(p)?.clone(), n == 0, n)))
            .collect()
    }

    /// The crumbs « holds, nearest first, each with its target.
    pub fn folded(&self, text: &TextRenderer, px: u32) -> Vec<(String, String)> {
        let n = self.crumbs_layout(text, px).map_or(0, |bl| bl.folded);
        (self.row.crumbs.crumbs[..n].iter().rev())
            .map(|c| (c.label.clone(), c.target.clone()))
            .collect()
    }

    /// Back and Forward follow the history.
    pub(super) fn sync_history(&mut self) {
        self.row.buttons.can_back = self.history.can_back();
        self.row.buttons.can_forward = self.history.can_forward();
    }

    /// The history saw the open page open; a sheet without the row keeps none.
    pub(super) fn visited(&mut self) {
        self.found = None;
        if self.has_row() {
            self.history.visit(self.tabs.open);
            self.sync_history();
        }
    }

    /// Open page `i` a search found, the keyboard left where it is and no control on the page
    /// focused. The page the search started on goes into the history once; each page a later
    /// match opens takes the place of the one before, so Back returns to where the search began.
    /// A match on the page already open changes nothing.
    pub fn open_found(&mut self, i: usize) {
        if i == self.tabs.open {
            return;
        }
        match self.found {
            None => {
                let from = self.tabs.open;
                self.set_open(i);
                self.found = Some(from);
            }
            Some(from) => {
                self.turn_to(i);
                self.history.replace(i);
                if i == from {
                    self.found = None;
                }
                self.sync_history();
            }
        }
        self.open_mut().set_focus(None);
    }

    /// The row that matches the query best, or `None`: Enter in the search field lands on it
    /// while it shows, else on the first row shown.
    pub fn set_best_found(&mut self, pick: Option<Pick>) {
        self.best_found = pick;
    }

    /// The query emptied: the next page a search opens goes into the history again.
    pub fn search_ended(&mut self) {
        self.found = None;
    }

    /// The query matches no page: the page the search began on opens again, taking the history's
    /// place of the pages it opened.
    pub fn leave_found(&mut self) {
        if let Some(from) = self.found {
            self.open_found(from);
        }
    }

    /// Start the history over at the open page, for a host that opened its first page.
    pub fn forget_history(&mut self) {
        self.history.forget(self.tabs.open);
        self.sync_history();
    }

    fn crumbs_layout(&self, text: &TextRenderer, px: u32) -> Option<breadcrumb::Layout> {
        let lay = self.row_layout()?;
        Some((self.row).crumbs_layout(&lay, text, px, &self.open().controls()))
    }

    pub(super) fn address_field(&self) -> Option<&addressbar::AddressBar> {
        self.editing_address().then_some(&self.row.crumbs.edit)
    }

    /// A middle press at (`x`, `y`) on the search field, or on the address while it edits: the
    /// field takes the keyboard and the caret moves there for the primary selection's text,
    /// which [`PropSheet::paste`] puts in. False anywhere else.
    pub fn row_middle_press(&mut self, x: i32, y: i32, text: &TextRenderer, px: u32) -> bool {
        let Some(lay) = self.row_layout() else {
            return false;
        };
        let cm = self.open().controls();
        let field = self.address_field();
        let Some(hit) = navrow::hit(&self.row, &lay, field, text, px, &cm, x, y) else {
            return false;
        };
        let row = &mut self.row;
        let to = navrow::press_middle(
            &mut row.search,
            &mut row.crumbs.edit,
            hit,
            x,
            &lay,
            text,
            px,
            &cm,
        );
        self.paste_to = Some(match to {
            Some(navrow::Focus::Address) => PasteTo::Address,
            Some(navrow::Focus::Search) => {
                self.take_search();
                PasteTo::Search
            }
            None => return false,
        });
        true
    }

    /// The address takes the keyboard in edit mode, from the page, the list and the field.
    pub(super) fn edit_address(&mut self) {
        self.tabs.focused = false;
        self.search_focused = false;
        self.open_mut().dismiss();
        self.open_mut().set_focus(None);
        self.row.crumbs.start_edit();
    }

    /// The address takes the keyboard again on `typed`, selected
    /// ([`breadcrumb::Breadcrumb::retype`]): the host answered it with a box.
    pub fn retype(&mut self, typed: &str) {
        self.edit_address();
        self.row.crumbs.retype(typed);
    }

    /// The address lets go of the keyboard: edit mode ends. True when it had it.
    pub(super) fn leave_address(&mut self) -> bool {
        self.row.crumbs.focus_lost()
    }

    fn go(&mut self, target: String) -> Event {
        self.ask(RowAsk::Go(target))
    }

    /// The pointer on the row while it is on: a press on it and the release that ends a hold
    /// there come back as the row's event; anything else `None`, with whether a part of the row
    /// relit. A press off the row ends the address's edit mode.
    pub fn row_pointer(
        &mut self,
        p: RowPointer,
        text: &TextRenderer,
        px: u32,
    ) -> (Option<Event>, bool) {
        let Some(lay) = self.row_layout() else {
            return (None, false);
        };
        let cm = self.open().controls();
        match p {
            RowPointer::Motion(x, y) => {
                let editing = self.editing_address();
                (None, self.row.hover(&lay, editing, text, px, &cm, x, y))
            }
            RowPointer::Leave => (None, self.row.leave()),
            RowPointer::Release(x, y) => match self.row.release(&lay, text, px, &cm, x, y) {
                Some(ev) => (Some(self.row_event(ev, &lay, text, px)), false),
                None => (None, false),
            },
            RowPointer::Press(x, y, extend) => {
                let field = self.address_field();
                let Some(hit) = navrow::hit(&self.row, &lay, field, text, px, &cm, x, y) else {
                    return (None, self.leave_address());
                };
                if let Hit::Field(h) = hit {
                    let edit = &mut self.row.crumbs.edit;
                    let al = addressbar::field_layout(edit, lay.address, &cm);
                    let ev = match edit.click(h, x, extend, &al, text, px, 1) {
                        addressbar::Event::Navigate(t) => {
                            self.leave_address();
                            self.go(t)
                        }
                        addressbar::Event::None => Event::None,
                        _ => Event::Redraw,
                    };
                    return (Some(ev), false);
                }
                let ev = self.row.press(hit, x, extend, &lay, text, px, &cm);
                match ev {
                    navrow::Event::EditAddress => self.edit_address(),
                    navrow::Event::SearchFocus => {
                        self.leave_address();
                        self.take_search();
                    }
                    _ => _ = self.leave_address(),
                }
                (Some(self.row_event(ev, &lay, text, px)), false)
            }
        }
    }

    fn row_event(
        &mut self,
        ev: navrow::Event,
        lay: &navrow::Layout,
        text: &TextRenderer,
        px: u32,
    ) -> Event {
        match ev {
            navrow::Event::None => Event::None,
            navrow::Event::Redraw
            | navrow::Event::EditAddress
            | navrow::Event::SearchFocus
            | navrow::Event::SplitterReleased
            | navrow::Event::SplitterReset => Event::Redraw,
            navrow::Event::Back => self.history_step(-1),
            navrow::Event::Forward => self.history_step(1),
            navrow::Event::Recent(r) => self.ask(RowAsk::Menu(RowMenu::Recent, r)),
            navrow::Event::SearchCleared => Event::Search,
            navrow::Event::Crumb(ev) => match ev {
                breadcrumb::Event::Go(t) => self.go(t),
                breadcrumb::Event::OpenChevron(i) => {
                    let bl = (self.row).crumbs_layout(lay, text, px, &self.open().controls());
                    let seg = bl.segments.iter().find(|s| s.crumb == i);
                    let under = seg.map_or(bl.overflow, |s| s.chevron);
                    self.ask(RowAsk::Menu(RowMenu::Chevron(i), under))
                }
                breadcrumb::Event::OpenOverflow => {
                    let bl = (self.row).crumbs_layout(lay, text, px, &self.open().controls());
                    self.ask(RowAsk::Menu(RowMenu::Folded, bl.overflow))
                }
                breadcrumb::Event::None => Event::None,
                _ => Event::Redraw,
            },
        }
    }

    /// The pointer's shape over the row; `None` off it.
    pub fn row_shape(&self, x: i32, y: i32, text: &TextRenderer, px: u32) -> Option<Shape> {
        let lay = self.row_layout()?;
        let cm = self.open().controls();
        navrow::shape(&self.row, &lay, self.address_field(), text, px, &cm, x, y)
    }

    /// The row's keys anywhere in the window, while it is on, ahead of [`PropSheet::key`]: `None`
    /// for a key it leaves to the sheet. F4 on a control that drops a list and Alt+D where the
    /// page has an access key D stay the page's.
    pub fn row_key(&mut self, sym: u32, ctrl: bool, alt: bool, shift: bool) -> Option<Event> {
        // A list dropped on the page takes its keys first.
        if !self.has_row() || shift || self.open().popup_open() {
            return None;
        }
        let letter = (sym < 0x80).then(|| (sym as u8 as char).to_ascii_lowercase());
        Some(match sym {
            keysym::LEFT | keysym::KP_LEFT if alt && !ctrl => self.history_step(-1),
            keysym::RIGHT | keysym::KP_RIGHT if alt && !ctrl => self.history_step(1),
            keysym::UP | keysym::KP_UP if alt && !ctrl => {
                let crumbs = &self.row.crumbs.crumbs;
                match crumbs.len().checked_sub(2).and_then(|i| crumbs.get(i)) {
                    Some(c) => {
                        let t = c.target.clone();
                        self.go(t)
                    }
                    None => Event::None,
                }
            }
            keysym::F4 if !alt && !ctrl && !self.page_drops() && !self.editing_address() => {
                self.edit_address();
                Event::Redraw
            }
            _ if alt && !ctrl && letter == Some(ADDRESS_KEY) && !self.page_takes(ADDRESS_KEY) => {
                self.edit_address();
                Event::Redraw
            }
            _ if ctrl && !alt && matches!(letter, Some('e' | 'f')) => {
                self.leave_address();
                self.focus_search()
            }
            _ => return None,
        })
    }

    /// The open page's focused control drops a list on F4.
    fn page_drops(&self) -> bool {
        let page = self.open();
        let focused = page.focus().map(|i| &page.items[i].control);
        matches!(
            focused,
            Some(form::Control::Combo(_) | form::Control::Color(_))
        )
    }

    /// A control on the open page has `ch` for its access key, which it keeps.
    fn page_takes(&self, ch: char) -> bool {
        self.open().items.iter().any(|it| it.mnemonic() == Some(ch))
    }

    /// A key while the address edits: Enter goes, Esc returns to the crumbs and hands the
    /// keyboard to the page's first stop (the list without one), Tab and Shift+Tab leave for the
    /// search field and the page's last stop. A resting link keeps the page cleared, so its kept
    /// buttons stand in for the page's stops.
    pub(super) fn address_key(&mut self, key: form::Key) -> Event {
        let escape = key == form::Key::Escape;
        let crumbs = &mut self.row.crumbs;
        let ev = match key {
            form::Key::Tab { back } => {
                self.leave_address();
                match back {
                    true => _ = self.enter_page(true),
                    false => self.tab_to_search(),
                }
                return Event::Redraw;
            }
            form::Key::Edit(k) => crumbs.key(k),
            k => match crumbs.list_key(&k) {
                Some(ev) => ev,
                None => return Event::None,
            },
        };
        if escape && !self.editing_address() && !self.enter_page(false) {
            self.tabs.focused = true;
        }
        match ev {
            breadcrumb::Event::Go(t) => self.go(t),
            breadcrumb::Event::None => Event::None,
            _ => Event::Redraw,
        }
    }
}
