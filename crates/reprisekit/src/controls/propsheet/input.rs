use crate::classic::widgets::LINE_H;
use crate::controls::form;
use crate::controls::hosted::Hosted;
use crate::controls::pagelist::{self, PageList, Pick};
use crate::controls::scrollview;
use crate::controls::{searchfield, tabstrip};
use crate::keycap::shown_chord;
use crate::pointer::{Click, Shape};
use crate::raster::Rect;
use crate::text::TextRenderer;
use crate::textedit::EditKey;

use super::nav::{StripKey, nav_click, nav_key, page_clicked};
use super::{APPLY, CANCEL, Event, Hit, Nav, OK, PasteTo, PropSheet};

impl PropSheet {
    /// Opening a page through the sheet does this itself. True when the rows moved.
    pub fn reveal_open(&mut self) -> bool {
        let open = self.tabs.open;
        self.on_list(|list, lay| list.reveal(Pick::Page(open), lay))
    }

    /// Open page `i` from the host, which keeps the focus; the history takes the page.
    pub fn set_open(&mut self, i: usize) {
        self.turn_to(i);
        self.visited();
    }

    /// [`PropSheet::set_open`] without the history.
    pub(super) fn turn_to(&mut self, i: usize) {
        if i != self.tabs.open {
            self.open_mut().cancel_pointer();
            self.tabs.open = i;
            self.scroll_to(0);
            self.scroll_across(0);
        }
        self.drop_cursor();
        self.reveal_open();
    }

    /// Takes the keyboard from the whole sheet, for a host part beside the page.
    pub fn blur(&mut self) {
        self.open_mut().set_focus(None);
        self.tabs.focused = false;
        self.search_focused = false;
        self.drop_cursor();
        self.leave_address();
    }

    /// Gives the page list the keyboard, as Shift+Tab off the page's first stop does. A list that
    /// shows no row passes it on to the search field.
    pub fn focus_list(&mut self) {
        if self.list_shows_nothing() {
            self.tab_to_search();
            return;
        }
        self.open_mut().set_focus(None);
        self.search_focused = false;
        self.leave_address();
        self.tabs.focused = true;
        self.rest_on_shown();
    }

    /// Whether the tabs, the page list, the search or the address has the keyboard.
    pub(super) fn off_page(&self) -> bool {
        self.tabs.focused || self.row_focus().is_some()
    }

    fn hand_to_page(&mut self) {
        self.tabs.focused = false;
        self.search_focused = false;
        self.leave_address();
    }

    /// False, changing nothing, when no live control on the open page has the id.
    pub fn focus_control(&mut self, id: &str) -> bool {
        if !self.open().can_focus(id) {
            return false;
        }
        self.hand_to_page();
        self.open_mut().focus_id(id);
        self.settle_cursor();
        self.reveal_focus();
        true
    }

    /// The link the page list's keyboard rests on; the page is then cleared to its kept buttons.
    pub fn resting_link(&self) -> Option<usize> {
        match &self.nav {
            Nav::List(list) => list.cursor,
            Nav::Tabs => None,
        }
    }

    /// The line under a resting link's heading, saying Enter starts its program or that it started:
    /// its rect, and its text wrapped at the canvas scale `s`.
    pub(super) fn link_hint(
        &self,
        text: &TextRenderer,
        title: Rect,
        s: i32,
        px: u32,
    ) -> (Rect, Vec<String>) {
        let u = self.units();
        let (dx, line_h) = (u.len(super::draw::HEADING_IN), u.len(LINE_H));
        let w = title.width - 2 * dx;
        let hint = match self.opened_link.is_some() && self.opened_link == self.resting_link() {
            true => tr!("propsheet-link-opened"),
            false => tr!("propsheet-link-hint", enter = shown_chord("Enter")),
        };
        let lines = crate::text::wrap(text, &hint, w * s, px);
        let r = Rect::new(title.x + dx, title.bottom() + line_h, w, line_h * lines.len() as i32);
        (r, lines)
    }

    pub(super) fn drop_cursor(&mut self) -> bool {
        match &mut self.nav {
            Nav::List(list) => list.cursor.take().is_some(),
            Nav::Tabs => false,
        }
    }

    /// The cursor holds only while the keyboard is on the list, a field or the kept buttons.
    fn settle_cursor(&mut self) {
        let page = self.open();
        let on_button =
            (page.focus()).is_some_and(|i| page.items.get(i).is_some_and(super::kept_cleared));
        if !(self.off_page() || on_button) {
            self.drop_cursor();
        }
    }

    /// On the first stop (`last`: the last one). False when there is none.
    pub(super) fn enter_page(&mut self, last: bool) -> bool {
        match self.resting_link() {
            Some(_) => {
                self.open_mut().set_focus(None);
                self.open_mut().tab_among(last, super::kept_cleared)
            }
            None => self.open_mut().focus_edge(last),
        }
    }

    fn settle_search(&mut self) {
        if self.tabs.focused || self.open().focus().is_some() {
            self.search_focused = false;
            self.leave_address();
        }
    }

    pub(super) fn take_search(&mut self) {
        self.leave_address();
        self.tabs.focused = false;
        self.open_mut().dismiss();
        self.open_mut().set_focus(None);
        self.search_focused = true;
    }

    /// The search field takes the keyboard in the Tab cycle, selecting what it holds.
    pub(super) fn tab_to_search(&mut self) {
        self.take_search();
        self.row.search.focus();
    }

    /// The address's or the search field's while it has the keyboard, else the open page's.
    pub fn focused_edit(&self) -> Option<form::FocusedEdit<'_>> {
        if let Some(edit) = self.address_field().and_then(|ab| ab.combo.edit.as_ref()) {
            return Some(form::FocusedEdit::Line(edit));
        }
        if self.search_focused {
            return Some(form::FocusedEdit::Line(&self.row.search.edit));
        }
        self.open().focused_edit()
    }

    /// Open tab `i` from the host, as a click does. True when another page opened.
    pub fn open_tab(&mut self, i: usize) -> bool {
        i != self.tabs.open && self.tab_click(i) == StripKey::Turned
    }

    /// The strip's part of a key (see `nav_key`), for a host that routes the page's keys itself.
    pub fn strip_key(&mut self, key: &form::Key, ctrl_tab: Option<bool>) -> StripKey {
        let tab = match key {
            form::Key::Tab { back } if ctrl_tab.is_none() && self.is_list() => Some(*back),
            _ => None,
        };
        // Tab runs search field, list, page; a list that shows no row is no stop.
        match tab {
            Some(true) if self.search_focused && self.has_row() => {
                self.search_focused = false;
                self.edit_address();
                return StripKey::Moved;
            }
            Some(back) if self.search_focused => {
                if back {
                    if !self.enter_page(true) {
                        return StripKey::None;
                    }
                    self.search_focused = false;
                    return StripKey::Moved;
                }
                if self.list_shows_nothing() {
                    if !self.enter_page(false) {
                        return StripKey::None;
                    }
                    self.search_focused = false;
                    return StripKey::Moved;
                }
                self.search_focused = false;
                self.tabs.focused = true;
                return self.rest_on_shown().unwrap_or(StripKey::Moved);
            }
            Some(true) if self.tabs.focused => {
                self.tab_to_search();
                return StripKey::Moved;
            }
            _ => {}
        }
        let was = self.tabs.focused;
        let list = match &mut self.nav {
            Nav::List(list) => Some(list),
            Nav::Tabs => None,
        };
        let r = nav_key(&mut self.tabs, &mut self.pages, key, ctrl_tab, list);
        if tab == Some(true) && !was && self.tabs.focused && self.list_shows_nothing() {
            self.tab_to_search();
            return StripKey::Moved;
        }
        if tab == Some(false) && !was && self.tabs.focused {
            if self.has_row() {
                self.edit_address();
                return StripKey::Moved;
            }
            self.tab_to_search();
        }
        let r = self.after_nav(r);
        if !was
            && self.tabs.focused
            && let Some(r) = self.rest_on_shown()
        {
            return r;
        }
        r
    }

    /// With the open page's row filtered out, lands on the first shown row; `None` when it stays.
    fn rest_on_shown(&mut self) -> Option<StripKey> {
        let Nav::List(list) = &self.nav else {
            return None;
        };
        if list.cursor.is_some() || list.shows(Pick::Page(self.tabs.open)) {
            return None;
        }
        let pick = self.first_shown()?;
        Some(self.land(pick))
    }

    pub fn list_shows_nothing(&self) -> bool {
        matches!(&self.nav, Nav::List(list) if list.shows_none())
    }

    fn first_shown(&self) -> Option<Pick> {
        match &self.nav {
            Nav::List(list) => list.target(self.tabs.open, &form::Key::Home),
            Nav::Tabs => None,
        }
    }

    /// Where Enter in the search field lands.
    fn best_shown(&self) -> Option<Pick> {
        let best = self.best_found;
        match &self.nav {
            Nav::List(list) if best.is_some_and(|b| list.shows(b) && list.live(b)) => best,
            _ => self.first_shown(),
        }
    }

    fn land(&mut self, pick: Pick) -> StripKey {
        match pick {
            Pick::Page(k) => self.tab_click(k),
            Pick::Link(k) => {
                if let Nav::List(list) = &mut self.nav {
                    list.cursor = Some(k);
                }
                self.tabs.focused = true;
                self.open_mut().set_focus(None);
                self.after_nav(StripKey::Moved)
            }
        }
    }

    /// Ctrl+F ([`super::find_key`]); only a list sheet has the field.
    pub fn focus_search(&mut self) -> Event {
        if !self.is_list() {
            return Event::None;
        }
        self.tab_to_search();
        Event::Redraw
    }

    pub fn tab_click(&mut self, i: usize) -> StripKey {
        let list = self.is_list();
        let r = nav_click(&mut self.tabs, &mut self.pages, i, list);
        self.after_nav(r)
    }

    fn after_nav(&mut self, r: StripKey) -> StripKey {
        self.settle_search();
        self.settle_cursor();
        match (r, self.resting_link()) {
            (StripKey::Turned, _) => {
                self.visited();
                self.drop_cursor();
                self.reveal_open();
                self.scroll_to(0);
                self.scroll_across(0);
            }
            (StripKey::Moved, Some(k)) => {
                self.on_list(|list, lay| list.reveal(Pick::Link(k), lay));
            }
            _ => {}
        }
        r
    }

    pub fn page_clicked(&mut self) {
        let i = self.tabs.open;
        page_clicked(&mut self.tabs, &self.pages[i]);
        self.settle_search();
        self.settle_cursor();
    }

    /// The strip's keys ([`PropSheet::strip_key`]) first, the open page's after. `ctrl_tab` is
    /// `Some(back)` for Ctrl+Tab and Ctrl+Shift+Tab, `key` then ignored. Escape never cancels a
    /// list sheet whose Apply is lit or that is [`unapplied`](PropSheet::unapplied), so no edit is
    /// lost.
    pub fn key(&mut self, key: form::Key, ctrl_tab: Option<bool>) -> Event {
        self.opened_link = None;
        let escape = ctrl_tab.is_none() && key == form::Key::Escape;
        match self.routed_key(key, ctrl_tab) {
            Event::Cancel if escape && self.is_list() && (self.apply_lit() || self.unapplied) => {
                Event::None
            }
            ev => ev,
        }
    }

    fn routed_key(&mut self, key: form::Key, ctrl_tab: Option<bool>) -> Event {
        if ctrl_tab.is_none() && key == form::Key::Edit(EditKey::Paste) {
            self.ask_paste();
        }
        if ctrl_tab.is_none() && self.editing_address() {
            return self.address_key(key);
        }
        if ctrl_tab.is_none()
            && self.is_list()
            && let Some(ev) = self.field_key(&key)
        {
            return ev;
        }
        if let (true, None, form::Key::Edit(k)) = (self.search_focused, ctrl_tab, &key) {
            return self.search_key(k.clone());
        }
        if let (true, None, form::Key::DocEdge { end, select }) =
            (self.search_focused, ctrl_tab, &key)
        {
            let select = *select;
            return self.search_key(if *end {
                EditKey::End { select }
            } else {
                EditKey::Home { select }
            });
        }
        let key = match key {
            form::Key::Enter if ctrl_tab.is_none() && self.enter_goes_in() => {
                form::Key::Tab { back: false }
            }
            key => key,
        };
        if key == form::Key::Enter
            && ctrl_tab.is_none()
            && self.tabs.focused
            && let Some(k) = self.resting_link()
        {
            self.opened_link = Some(k);
            return Event::Link(k);
        }
        match self.strip_key(&key, ctrl_tab) {
            StripKey::Pass => {}
            StripKey::None => return Event::None,
            StripKey::Moved | StripKey::Turned => {
                self.reveal_focus();
                return Event::Redraw;
            }
        }
        let resting = self.resting_link().is_some();
        let i = self.tabs.open;
        let ev = self.pages[i].key(key);
        // A key the page takes brings it back from under a resting link before its event goes out.
        if ev != form::Event::None {
            self.drop_cursor();
        }
        // An access key that focused a control moves the keyboard off the strip, as a press does.
        self.page_clicked();
        let shown = resting && self.resting_link().is_none();
        match self.event(i, ev) {
            Event::None if self.reveal_focus() || shown => Event::Redraw,
            ev => {
                self.reveal_focus();
                ev
            }
        }
    }

    /// Whether Enter on the page list goes into the open page, as Tab does, while a search's
    /// results show. Elsewhere Enter presses OK.
    pub fn enter_goes_in(&self) -> bool {
        let Nav::List(list) = &self.nav else {
            return false;
        };
        self.tabs.focused
            && list.cursor.is_none()
            && !self.row.search.text().trim().is_empty()
            && list.filter().is_some()
            && list.shows(Pick::Page(self.tabs.open))
    }

    /// The search field's keys in list mode; `None` passes the key on.
    fn field_key(&mut self, key: &form::Key) -> Option<Event> {
        match key {
            form::Key::Edit(k @ (EditKey::Insert(_) | EditKey::Backspace { .. }))
                if self.tabs.focused && !matches!(k, EditKey::Insert(s) if s == " ") =>
            {
                self.take_search();
                let end = self.row.search.text().len();
                self.row.search.edit.place(end, false);
                Some(self.search_key(k.clone()))
            }
            form::Key::Escape if self.search_focused && !self.row.search.text().is_empty() => {
                self.row.search.clear();
                Some(Event::Search)
            }
            // With the field empty Escape hands the keyboard to the page.
            form::Key::Escape if self.search_focused && self.has_row() => {
                self.search_focused = false;
                self.enter_page(false);
                Some(Event::Redraw)
            }
            form::Key::Enter if self.search_focused => Some(match self.best_shown() {
                _ if self.row.search.text().is_empty() => Event::None,
                Some(Pick::Link(k)) => Event::Link(k),
                Some(page) => self.land_key(page),
                None => Event::None,
            }),
            form::Key::Down if self.search_focused => {
                Some(self.first_shown().map_or(Event::None, |pick| self.land_key(pick)))
            }
            _ => None,
        }
    }

    fn land_key(&mut self, pick: Pick) -> Event {
        self.land(pick);
        self.reveal_focus();
        Event::Redraw
    }

    fn search_key(&mut self, k: EditKey) -> Event {
        let was = self.row.search.text().to_owned();
        self.row.search.key(k);
        if self.row.search.text() != was { Event::Search } else { Event::Redraw }
    }

    /// [`Form::shove`] on the open page; `None` while the page is without the keyboard.
    pub fn shove(&mut self, dir: crate::controls::arrange::Dir) -> Option<Event> {
        if self.off_page() {
            return None;
        }
        let i = self.tabs.open;
        let ev = self.pages.get_mut(i)?.shove(dir)?;
        Some(self.event(i, ev))
    }

    /// Notes where the clipboard text goes, as the focus may move before it arrives.
    fn ask_paste(&mut self) {
        let open = self.tabs.open;
        self.paste_to = Some(if self.editing_address() {
            PasteTo::Address
        } else if self.search_focused {
            PasteTo::Search
        } else {
            self.pages[open].ask_paste();
            PasteTo::Page(open)
        });
    }

    /// Goes to the field its paste key or middle press was in, wherever the focus is by then;
    /// dropped when the address edit has ended.
    pub fn paste(&mut self, text: &str) -> Event {
        match self.paste_to {
            Some(PasteTo::Search) if self.row.search.edit.paste(text, &[]) => Event::Search,
            Some(PasteTo::Address) if self.editing_address() => {
                let edit = self.row.crumbs.edit.combo.edit.as_mut();
                match edit.is_some_and(|e| e.paste(text, &[])) {
                    true => Event::Redraw,
                    false => Event::None,
                }
            }
            Some(PasteTo::Page(i)) if i < self.pages.len() => {
                let ev = self.pages[i].paste(text);
                self.event(i, ev)
            }
            _ => Event::None,
        }
    }

    /// What a drop on a field of the open page changed ([`Form::drop_text`]), as the sheet's.
    pub fn dropped(&self, ev: form::Event) -> Event {
        self.event(self.tabs.open, ev)
    }

    pub fn hit(&self, x: i32, y: i32, text: &TextRenderer, px: u32) -> Option<Hit> {
        if let Some(h) = self.open().popup_hit(x, y) {
            return Some(Hit::Control(h));
        }
        let l = self.layout(text, px);
        if l.row.is_some_and(|r| r.row.contains(x, y)) {
            return Some(Hit::Row);
        }
        let swept = self.row.search.press.holding();
        if let Some(field) = l.search.filter(|f| swept || f.contains(x, y)) {
            let font = text.dialog(self.font);
            let inner = searchfield::inner(field, 1);
            return Some(Hit::Search(self.row.search.caret_at(inner, x, font, px)));
        }
        if let (Nav::List(list), Some(lay)) = (&self.nav, &l.list)
            && lay.frame.contains(x, y)
        {
            if let Some(b) = pagelist::hit_bar(lay, x, y) {
                return Some(Hit::ListBar(b));
            }
            return Some(match pagelist::hit(list, lay, x, y) {
                Some(Pick::Page(k)) => Hit::Tab(k),
                Some(Pick::Link(k)) => Hit::Link(k),
                None => Hit::List,
            });
        }
        if let Some(i) = tabstrip::hit(&l.tabs, x, y) {
            return Some(Hit::Tab(i));
        }
        if self.resting_link().is_some() {
            let page = self.open();
            return (page.hit(x, y, text, px))
                .filter(|h| page.items.get(h.item).is_some_and(super::kept_cleared))
                .map(Hit::Control);
        }
        let thumb_min = self.open().controls().thumb_min;
        let view = self.page_view(l.page);
        match self.scroll.hit(&self.view_frame(), &view, thumb_min, x, y) {
            Some(scrollview::Hit::Down(b)) => return Some(Hit::PageBar(b)),
            Some(scrollview::Hit::Across(b)) => return Some(Hit::PageHBar(b)),
            None => {}
        }
        self.open().hit(x, y, text, px).map(Hit::Control)
    }

    /// A reader moved the keyboard to the control at (`x`, `y`) ([`Form::focus_at`]).
    pub fn focus_at(&mut self, x: i32, y: i32, text: &TextRenderer, px: u32) -> Event {
        let Some(Hit::Control(h)) = self.hit(x, y, text, px) else {
            return Event::None;
        };
        let moved = self.open_mut().focus_at(x, y, text, px) != form::Event::None;
        if self.open().focus() != Some(h.item) || !(moved || self.off_page()) {
            return Event::None;
        }
        self.hand_to_page();
        self.settle_cursor();
        self.reveal_focus();
        Event::Redraw
    }

    /// See [`Form::select_at`].
    pub fn select_at(
        &mut self,
        at: (i32, i32),
        range: (usize, usize),
        text: &TextRenderer,
        px: u32,
    ) -> Event {
        let moved = self.focus_at(at.0, at.1, text, px);
        let Some(Hit::Control(_)) = self.hit(at.0, at.1, text, px) else {
            return moved;
        };
        match self.open_mut().select_at(at, range, text, px) {
            form::Event::None => moved,
            _ => Event::Redraw,
        }
    }

    /// A reader asked to see row `row` of the list at (`x`, `y`): it scrolls in, nothing is picked.
    pub fn reveal(&mut self, x: i32, y: i32, row: usize, text: &TextRenderer, px: u32) -> Event {
        let moved = match self.hit(x, y, text, px) {
            Some(Hit::Tab(_) | Hit::Link(_) | Hit::List) => {
                self.on_list(|list, lay| list.item(row).is_some_and(|pick| list.reveal(pick, lay)))
            }
            Some(Hit::Control(_)) => {
                self.open_mut().reveal(x, y, row, text, px) != form::Event::None
            }
            _ => false,
        };
        if moved { Event::Redraw } else { Event::None }
    }

    /// [`Form::right_press`] on the open page.
    pub fn right_press(&mut self, hit: Option<Hit>) -> Event {
        let i = self.tabs.open;
        let ev = self.pages[i].right_press(control(hit));
        self.page_clicked();
        self.event(i, ev)
    }

    /// True when a field there takes the primary selection's text, through [`PropSheet::paste`].
    pub fn middle_press(&mut self, hit: Option<Hit>) -> bool {
        if let Some(Hit::Search(at)) = self.past_popup(hit) {
            self.take_search();
            let took = self.row.search.edit.press_middle(at);
            if took {
                self.paste_to = Some(PasteTo::Search);
            }
            return took;
        }
        let i = self.tabs.open;
        if !self.pages[i].middle_press(control(hit)) {
            return false;
        }
        self.page_clicked();
        self.paste_to = Some(PasteTo::Page(i));
        true
    }

    /// The focused field's pick once it settles ([`Form::settle_pick`](form::Form::settle_pick)).
    pub fn settle_pick(&mut self) -> Option<String> {
        if self.editing_address() {
            let edit = self.row.crumbs.edit.combo.edit.as_mut();
            return edit.and_then(crate::textedit::TextEdit::settle_pick);
        }
        if self.search_focused {
            return self.row.search.edit.settle_pick();
        }
        self.open_mut().settle_pick()
    }

    /// None on the sheet's own parts while a dropped list or colour popup is open on the page.
    fn past_popup(&self, hit: Option<Hit>) -> Option<Hit> {
        match hit {
            Some(Hit::Control(_)) => hit,
            _ if self.open().popup_open() => None,
            _ => hit,
        }
    }

    /// A press off a dropped list or colour popup only closes it.
    pub fn click(&mut self, hit: Option<Hit>) -> Event {
        let hit = self.past_popup(hit);
        match hit {
            Some(Hit::Tab(i)) => {
                let dropped = self.drop_cursor();
                return match self.tab_click(i) {
                    StripKey::None | StripKey::Pass if !dropped => Event::None,
                    _ => Event::Redraw,
                };
            }
            Some(Hit::Link(k)) => return self.link_click(k),
            Some(Hit::Search(i)) => {
                self.take_search();
                self.row.search.edit.place(i, false);
                return Event::Redraw;
            }
            Some(Hit::Row) => return Event::None,
            Some(Hit::ListBar(b)) => {
                self.on_list(|list, lay| list.bar_press(b, lay));
                return Event::Redraw;
            }
            Some(Hit::PageBar(b)) => {
                self.page_bar_press(b, false);
                return Event::Redraw;
            }
            Some(Hit::PageHBar(b)) => {
                self.page_bar_press(b, true);
                return Event::Redraw;
            }
            Some(Hit::List) => return Event::None,
            _ => {}
        }
        let i = self.tabs.open;
        let ev = self.pages[i].click(control(hit));
        self.page_clicked();
        self.event(i, ev)
    }

    /// Pairs presses on a field's text into double clicks ([`Form::press`](form::Form::press)).
    /// `extend` (Shift held) extends a field's selection to the press, the search field's too.
    pub fn press(&mut self, hit: Option<Hit>, at: Click, extend: bool) -> Event {
        if let Some(Hit::Search(i)) = self.past_popup(hit) {
            self.take_search();
            let search = &mut self.row.search;
            search.press.press(&mut search.edit, i, at, extend);
            return Event::Redraw;
        }
        let Some(Hit::Control(h)) = hit else {
            return self.click(hit);
        };
        let i = self.tabs.open;
        let ev = self.pages[i].press(Some(h), at, extend);
        self.page_clicked();
        self.event(i, ev)
    }

    fn link_click(&mut self, k: usize) -> Event {
        let Nav::List(list) = &self.nav else {
            return Event::None;
        };
        if !list.links.get(k).is_some_and(|l| l.enabled) {
            return Event::None;
        }
        self.land(Pick::Link(k));
        self.opened_link = Some(k);
        Event::Link(k)
    }

    pub fn shape(&self, hit: Option<Hit>) -> Shape {
        match self.past_popup(hit) {
            Some(Hit::Control(h)) => self.open().shape(Some(h)),
            None => self.open().shape(None),
            Some(Hit::Search(_)) => Shape::Text,
            Some(Hit::Row) => Shape::Default,
            Some(Hit::Link(k)) => match &self.nav {
                Nav::List(list) if list.links.get(k).is_some_and(|l| l.enabled) => Shape::Hand,
                _ => Shape::Default,
            },
            _ => Shape::Default,
        }
    }

    /// While the page's dropped list or colour popup is open only that lights.
    pub fn motion(&mut self, x: i32, y: i32, hit: Option<Hit>) -> Event {
        let hit = self.past_popup(hit);
        if let (true, Some(Hit::Search(at))) = (self.row.search.press.holding(), hit) {
            let search = &mut self.row.search;
            return match search.press.motion(&mut search.edit, at) {
                true => Event::Redraw,
                false => Event::None,
            };
        }
        let bar = match hit {
            Some(Hit::ListBar(b)) => Some(b),
            _ => None,
        };
        let page_bar = match hit {
            Some(Hit::PageBar(b)) => Some(scrollview::Hit::Down(b)),
            Some(Hit::PageHBar(b)) => Some(scrollview::Hit::Across(b)),
            _ => None,
        };
        let lit = self.on_list(|list, _| list.bar.hover(bar)) | self.scroll.motion(page_bar);
        if let Some(moved) = self.page_bar_drag(x, y) {
            return if moved || lit { Event::Redraw } else { Event::None };
        }
        if let Some(moved) = self.on_list(|list, lay| list.bar_drag(x, y, lay)) {
            return if moved || lit { Event::Redraw } else { Event::None };
        }
        let i = self.tabs.open;
        let tab = match hit {
            Some(Hit::Tab(t)) if !self.pages[i].holding() && !self.is_list() => Some(t),
            _ => None,
        };
        let row = match hit {
            _ if self.pages[i].holding() => None,
            Some(Hit::Tab(t)) => Some(Pick::Page(t)),
            Some(Hit::Link(k)) => Some(Pick::Link(k)),
            _ => None,
        };
        let row_lit = self.on_list(|list, _| list.hover(row)) && self.pages[i].styled();
        let lit = (self.tabs.hover(tab) && self.pages[i].styled()) || row_lit || lit;
        let ev = self.pages[i].motion(x, y, control(hit));
        match self.event(i, ev) {
            Event::None if lit => Event::Redraw,
            ev => ev,
        }
    }

    /// A row per row over the page list, else the open page's ([`Form::wheel`]).
    pub fn wheel(&mut self, hit: Option<Hit>, rows: i32) -> Event {
        if let Some(Hit::Search(_) | Hit::Row) = hit {
            return Event::None;
        }
        if self.is_list()
            && matches!(hit, Some(Hit::Tab(_) | Hit::Link(_) | Hit::List | Hit::ListBar(_)))
        {
            let moved = self.on_list(|list, lay| list.scroll(rows * lay.row_h, lay));
            return if moved { Event::Redraw } else { Event::None };
        }
        if self.resting_link().is_some() {
            return Event::None;
        }
        match hit {
            Some(Hit::PageBar(_)) => return self.wheel_page(rows),
            Some(Hit::PageHBar(_)) => return self.wheel_across(rows),
            _ => {}
        }
        let i = self.tabs.open;
        match self.pages[i].wheel(control(hit), rows) {
            form::Event::None if !matches!(hit, Some(Hit::Tab(_))) => self.wheel_page(rows),
            ev => self.event(i, ev),
        }
    }

    /// A line a row: down, or sideways on a page that scrolls only that way. A host that routes the
    /// wheel to the page itself calls it when the page took none.
    pub fn wheel_page(&mut self, rows: i32) -> Event {
        let by = self.scroll.wheel(&self.view_frame(), rows);
        if self.moved(by) { Event::Redraw } else { Event::None }
    }

    fn wheel_across(&mut self, rows: i32) -> Event {
        let by = self.scroll.wheel_across(&self.view_frame(), rows);
        if self.moved(by) { Event::Redraw } else { Event::None }
    }

    pub fn leave(&mut self) -> Event {
        self.row.end_sweep();
        let bar = self.on_list(|list, _| list.bar.leave()) | self.scroll.leave();
        let i = self.tabs.open;
        let row = self.on_list(|list, _| list.hover(None)) && self.pages[i].styled();
        let lit = (self.tabs.hover(None) && self.pages[i].styled()) || bar || row;
        let ev = self.pages[i].leave();
        match self.event(i, ev) {
            Event::None if lit => Event::Redraw,
            ev => ev,
        }
    }

    pub fn release(&mut self) -> Event {
        self.row.end_sweep();
        let bar = match &mut self.nav {
            Nav::List(list) => list.bar.release(),
            Nav::Tabs => false,
        };
        let bar = self.release_bars() || bar;
        let i = self.tabs.open;
        let ev = self.pages[i].release();
        match self.event(i, ev) {
            Event::None if bar => Event::Redraw,
            ev => ev,
        }
    }

    /// [`Form::release_at`].
    pub fn release_at(&mut self, x: i32, y: i32, text: &TextRenderer, px: u32) -> Event {
        if self.open().holds_button() {
            let hit = self.hit(x, y, text, px);
            self.motion(x, y, hit);
        }
        self.release()
    }

    /// For a host whose window will not see the release.
    pub fn cancel_pointer(&mut self) {
        self.row.end_sweep();
        if let Nav::List(list) = &mut self.nav {
            list.bar.release();
        }
        self.release_bars();
        self.open_mut().cancel_pointer();
    }

    /// [`PropSheet::release`] does this; a host that routes the page's release itself calls it
    /// first. True when one was held or its look changed.
    pub fn release_bars(&mut self) -> bool {
        self.scroll.release()
    }

    /// While true the host sends [`PropSheet::tick`].
    pub fn ticking(&self) -> bool {
        self.scroll.ticking()
            || self.open().ticking()
            || matches!(&self.nav, Nav::List(list) if list.bar.ticking())
    }

    /// [`Form::tick`] for the sheet: its own held arrows step too, while the pointer is on them.
    pub fn tick(&mut self, now: std::time::Instant, text: &TextRenderer, px: u32) -> Event {
        let by = self.scroll.tick(&self.view_frame(), now);
        let page = self.moved(by) | (self.open_mut().tick(now, text, px) == form::Event::Redraw);
        if self.on_list(|list, lay| list.bar_tick(now, lay)) || page {
            Event::Redraw
        } else {
            Event::None
        }
    }

    fn on_list<T: Default>(&mut self, f: impl FnOnce(&mut PageList, &pagelist::Layout) -> T) -> T {
        let Some(lay) = self.list_layout() else {
            return T::default();
        };
        match &mut self.nav {
            Nav::List(list) => f(list, &lay),
            Nav::Tabs => T::default(),
        }
    }

    fn event(&self, page: usize, ev: form::Event) -> Event {
        match ev {
            form::Event::Pressed(OK) | form::Event::Default => Event::Ok,
            form::Event::Pressed(CANCEL) | form::Event::Cancel => Event::Cancel,
            form::Event::Pressed(APPLY) => Event::Apply,
            form::Event::None => Event::None,
            form::Event::Redraw => Event::Redraw,
            ev => Event::Page(page, ev),
        }
    }
}

pub(super) fn control(hit: Option<Hit>) -> Option<form::Hit> {
    match hit {
        Some(Hit::Control(h)) => Some(h),
        _ => None,
    }
}
