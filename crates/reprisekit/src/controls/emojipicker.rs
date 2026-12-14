//! The emoji picker: a flyout panel ([`crate::flyout`]) with a filter field on top, grey "Search"
//! while empty, a row of tabs, a sunken grid of emoji under them and the highlighted one's name at
//! the bottom. With the field empty the grid starts with the recently used ones, then the whole
//! catalog in Unicode order; typing keeps the emoji whose name or shortcode has a word starting with
//! each word typed, whole words first. Arrows and Page Up/Down move the highlight, Enter picks,
//! Escape closes. Pure: the host types the pick.
//!
//! The tabs are the recent picks and the catalog's groups, each with one emoji as its face. A tab
//! scrolls the grid to its group's first row and highlights its first emoji, clearing a typed
//! filter; the tab of the group at the grid's top row is lit. Tab moves the keyboard between the
//! field and the tab row, where Left and Right move between tabs and Down or Enter goes back.

use std::time::Instant;

use crate::access::{self, Tree, accesskit};
use crate::classic::widgets::{
    BarHit, FIELD_PAD, ROW_H as FIELD_H, ScrollParts, access_edit, bar_hit, edit_first_visible,
    scrollbar_parts,
};
use crate::controls::metrics::ControlMetrics;
use crate::controls::scrollbar::RowBar;
use crate::controls::searchfield;
use crate::emoji::{EmojiFont, Entry};
use crate::flyout;
use crate::look::widgets::{
    Interaction, draw_edit_field, draw_edit_text, draw_field_frame, draw_focus_ring,
    draw_scrollbar, toolbar,
};
use crate::raster::{Canvas, Rect};
use crate::selection::scroll_into_view;
use crate::text::{Align, TextRenderer};
use crate::textedit::{Caret, EditKey, Preedit, TextEdit};
use crate::theme::Theme;
use accesskit::{Node, NodeId, Role};

pub const COLS: usize = 10;
pub const ROWS: usize = 6;
pub const CELL: i32 = 30;
pub const GLYPH: i32 = 22;
const PAD: i32 = 4;
const NAME_H: i32 = 16;
/// The tab row: a tab a column wide per category, its face drawn [`TAB_GLYPH`] px square. The
/// tabs keep their size at any text size, as the cells do.
pub const TAB_H: i32 = 26;
const TAB_GLYPH: i32 = 18;
pub fn no_match() -> String {
    tr!("emojipicker-no-match")
}
pub const RECENT: usize = 2 * COLS;

#[derive(Clone, Debug, PartialEq)]
pub struct EmojiPicker {
    /// Private so the grid always matches it: every write goes through `key` or `paste`.
    edit: TextEdit,
    entries: Vec<Entry>,
    recent: usize,
    shown: Vec<usize>,
    pub selected: Option<usize>,
    pub top: usize,
    bar: RowBar,
    tabs: Vec<Tab>,
    /// The tab holding the keyboard focus, while the tab row has it.
    pub on_tab: Option<usize>,
    /// The tab last jumped to and the top row it left, lit until the grid scrolls.
    jumped: Option<(usize, usize)>,
}

/// What a tab jumps to: the recent picks or one of the catalog's groups.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    Recent,
    Group(emojis::Group),
}

impl Category {
    /// The emoji a tab shows for it.
    pub fn face(self) -> &'static str {
        use emojis::Group as G;
        match self {
            Category::Recent => "\u{1F558}",
            Category::Group(G::SmileysAndEmotion) => "\u{1F600}",
            Category::Group(G::PeopleAndBody) => "\u{1F44B}",
            Category::Group(G::AnimalsAndNature) => "\u{1F43B}",
            Category::Group(G::FoodAndDrink) => "\u{1F354}",
            Category::Group(G::TravelAndPlaces) => "\u{1F697}",
            Category::Group(G::Activities) => "\u{26BD}",
            Category::Group(G::Objects) => "\u{1F4A1}",
            Category::Group(G::Symbols) => "\u{1F523}",
            Category::Group(G::Flags) => "\u{1F3C1}",
        }
    }

    pub fn name(self) -> String {
        use emojis::Group as G;
        match self {
            Category::Recent => tr!("emojipicker-tab-recent"),
            Category::Group(G::SmileysAndEmotion) => tr!("emojipicker-tab-smileys"),
            Category::Group(G::PeopleAndBody) => tr!("emojipicker-tab-people"),
            Category::Group(G::AnimalsAndNature) => tr!("emojipicker-tab-animals"),
            Category::Group(G::FoodAndDrink) => tr!("emojipicker-tab-food"),
            Category::Group(G::TravelAndPlaces) => tr!("emojipicker-tab-travel"),
            Category::Group(G::Activities) => tr!("emojipicker-tab-activities"),
            Category::Group(G::Objects) => tr!("emojipicker-tab-objects"),
            Category::Group(G::Symbols) => tr!("emojipicker-tab-symbols"),
            Category::Group(G::Flags) => tr!("emojipicker-tab-flags"),
        }
    }
}

/// A tab: its category and the entry it starts at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tab {
    pub category: Category,
    pub first: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Key {
    Char(EditKey),
    Left,
    Right,
    Up,
    Down,
    PageUp,
    PageDown,
    Enter,
    Escape,
    Tab,
    BackTab,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    None,
    Pick(&'static str),
    Close,
}

impl EmojiPicker {
    /// The picker over `recent` (newest first) and `catalog`, the first cell highlighted.
    pub fn new(recent: Vec<Entry>, catalog: Vec<Entry>) -> EmojiPicker {
        let n = recent.len();
        let mut entries = recent;
        entries.extend(catalog);
        let recent_tab = (n > 0).then_some(Tab {
            category: Category::Recent,
            first: 0,
        });
        let groups: Vec<Tab> = (n..entries.len())
            .filter(|&i| i == n || entries[i].group != entries[i - 1].group)
            .map(|i| Tab {
                category: Category::Group(entries[i].group),
                first: i,
            })
            .collect();
        let mut m = EmojiPicker {
            edit: TextEdit::new("", false),
            entries,
            recent: n,
            shown: Vec::new(),
            selected: None,
            top: 0,
            bar: RowBar::default(),
            tabs: recent_tab.into_iter().chain(groups).collect(),
            on_tab: None,
            jumped: None,
        };
        m.edit.set_cue(searchfield::cue());
        m.refilter();
        m
    }

    pub fn edit(&self) -> &TextEdit {
        &self.edit
    }

    /// The search field's pick by Shift and the keys, once it settles ([`TextEdit::settle_pick`]).
    pub fn settle_pick(&mut self) -> Option<String> {
        self.edit.settle_pick()
    }

    pub fn shown(&self) -> impl Iterator<Item = &Entry> {
        self.shown.iter().map(|&i| &self.entries[i])
    }

    pub fn len(&self) -> usize {
        self.shown.len()
    }

    pub fn is_empty(&self) -> bool {
        self.shown.is_empty()
    }

    pub fn selected_entry(&self) -> Option<&Entry> {
        self.selected.map(|i| &self.entries[self.shown[i]])
    }

    pub fn tabs(&self) -> &[Tab] {
        &self.tabs
    }

    /// The tab last jumped to while the grid stays there, else the category of the grid's top-left
    /// emoji; none while a filter is typed.
    pub fn lit_tab(&self) -> Option<usize> {
        if !self.edit.text().is_empty() {
            return None;
        }
        match self.jumped {
            Some((tab, top)) if top == self.top => Some(tab),
            _ => (self.tabs.iter()).rposition(|t| t.first <= self.top * COLS),
        }
    }

    /// Scroll the grid to tab `i`'s first row and highlight its first emoji, the filter cleared.
    fn jump(&mut self, i: usize) {
        let Some(&tab) = self.tabs.get(i) else {
            return;
        };
        if !self.edit.text().is_empty() {
            self.edit.key(EditKey::SelectAll);
            self.edit.key(EditKey::Delete { word: false });
            self.refilter();
        }
        let max = self.rows().saturating_sub(ROWS);
        self.top = (tab.first / COLS).min(max);
        self.selected = Some(tab.first);
        self.jumped = Some((i, self.top));
    }

    /// A key while the tab row has the focus: Left and Right move between tabs and Home and End to
    /// the first and last, each jumping; Down, Enter and Space go back to the field, anything else
    /// goes back and is taken there.
    fn tab_key(&mut self, at: usize, k: Key) -> Option<Event> {
        if matches!(k, Key::Down | Key::Enter) || k == Key::Char(EditKey::Insert(" ".into())) {
            self.on_tab = None;
            return Some(Event::None);
        }
        let last = self.tabs.len().saturating_sub(1);
        let to = match k {
            Key::Left => at.saturating_sub(1),
            Key::Right => (at + 1).min(last),
            Key::Char(EditKey::Home { .. }) => 0,
            Key::Char(EditKey::End { .. }) => last,
            Key::Escape => return Some(Event::Close),
            _ => {
                self.on_tab = None;
                return None;
            }
        };
        self.on_tab = Some(to);
        self.jump(to);
        Some(Event::None)
    }

    fn rows(&self) -> usize {
        self.shown.len().div_ceil(COLS)
    }

    /// The field empty, every entry; else the catalog's matches, best first (see `score`). The highlight goes back to the first cell.
    fn refilter(&mut self) {
        let words: Vec<String> = self
            .edit
            .text()
            .split_whitespace()
            .map(str::to_lowercase)
            .collect();
        self.shown = if words.is_empty() {
            (0..self.entries.len()).collect()
        } else {
            let mut hits: Vec<(u32, usize)> = (self.recent..self.entries.len())
                .filter_map(|i| score(&words, &self.entries[i]).map(|s| (s, i)))
                .collect();
            hits.sort_by_key(|&(s, i)| (std::cmp::Reverse(s), i));
            hits.into_iter().map(|(_, i)| i).collect()
        };
        self.selected = (!self.shown.is_empty()).then_some(0);
        self.top = 0;
    }

    pub fn key(&mut self, k: Key) -> Event {
        let page = (COLS * ROWS) as i64;
        if let Key::Tab | Key::BackTab = k {
            // Two stops: the field with the grid, and the tab row at its lit tab.
            self.on_tab = match self.on_tab {
                Some(_) => None,
                None if self.tabs.is_empty() => None,
                None => Some(self.lit_tab().unwrap_or(0)),
            };
            return Event::None;
        }
        if let Some(at) = self.on_tab
            && let Some(e) = self.tab_key(at, k.clone())
        {
            return e;
        }
        match k {
            Key::Char(ek) => {
                let before = self.edit.text().to_string();
                self.edit.key(ek);
                if self.edit.text() != before {
                    self.refilter();
                }
                Event::None
            }
            Key::Left => self.step(-1),
            Key::Right => self.step(1),
            Key::Up => self.step(-(COLS as i64)),
            Key::Down => self.step(COLS as i64),
            Key::PageUp => self.step(-page),
            Key::PageDown => self.step(page),
            Key::Enter => self.pick(),
            Key::Escape => Event::Close,
            Key::Tab | Key::BackTab => Event::None,
        }
    }

    /// Move the highlight by `delta` cells, stopping at either end, and scroll it into view.
    fn step(&mut self, delta: i64) -> Event {
        if let Some(to) = crate::selection::step_index(self.selected, delta, self.shown.len()) {
            self.select(to);
        }
        Event::None
    }

    fn select(&mut self, i: usize) {
        self.selected = Some(i);
        scroll_into_view(&mut self.top, i / COLS, ROWS);
    }

    /// A reader asked to see cell `i`: its row scrolls in and the highlight stays. True when it
    /// moved.
    pub fn reveal(&mut self, i: usize) -> bool {
        let top = self.top;
        if i < self.shown.len() {
            scroll_into_view(&mut self.top, i / COLS, ROWS);
        }
        self.top != top
    }

    fn pick(&self) -> Event {
        self.selected_entry()
            .map_or(Event::Close, |e| Event::Pick(e.emoji))
    }

    pub fn scroll(&mut self, rows: i64) {
        let max = self.rows().saturating_sub(ROWS) as i64;
        self.top = (self.top as i64 + rows).clamp(0, max) as usize;
    }

    pub fn paste(&mut self, text: &str) {
        let line = text.lines().next().unwrap_or_default();
        if self.edit.paste(line, &[]) {
            self.refilter();
        }
    }

    /// A left press on `hit`: a cell picks it, the scroll arrows and track scroll, and the thumb
    /// or an arrow stays held for [`EmojiPicker::drag`] and [`EmojiPicker::tick`].
    pub fn click(&mut self, hit: Hit) -> Event {
        match hit {
            Hit::Cell(i) if i < self.shown.len() => {
                self.select(i);
                self.pick()
            }
            Hit::Bar(b) => {
                let rows = self.bar.press(b, ROWS as i64);
                self.scroll(rows);
                Event::None
            }
            Hit::Tab(i) => {
                self.jump(i);
                self.on_tab = self.on_tab.map(|_| i);
                Event::None
            }
            Hit::Field => {
                self.on_tab = None;
                Event::None
            }
            _ => Event::None,
        }
    }

    fn bar_parts(&self, lay: &Layout) -> ScrollParts {
        let (top, rows) = (self.top, self.rows());
        scrollbar_parts(lay.scrollbar, 1, top, ROWS, rows, false, lay.thumb_min)
    }

    /// The pointer at (`x`, `y`) with the bar held: the grid follows a held thumb wherever the
    /// pointer goes, and a held arrow repeats only while the pointer is on it. True when the grid
    /// moved.
    pub fn drag(&mut self, x: i32, y: i32, cm: &ControlMetrics) -> bool {
        let lay = layout(cm);
        let p = self.bar_parts(&lay);
        let on = lay
            .scrollbar
            .contains(x, y)
            .then(|| bar_hit(&p, x, y, false));
        self.bar.hover(on);
        match self.bar.drag(&p, y, ROWS, self.rows()) {
            Some(top) if top != self.top => {
                self.top = top;
                true
            }
            _ => false,
        }
    }

    /// Whether the thumb or an arrow is held: the host sends motion, ticks and the release.
    pub fn holding(&self) -> bool {
        self.bar.holding()
    }

    /// The pointer let go. True when the bar was held.
    pub fn release(&mut self) -> bool {
        self.bar.release()
    }

    /// A host tick at `now`: a held arrow steps once it repeats. True when the grid moved.
    pub fn tick(&mut self, now: Instant) -> bool {
        let (top, rows) = (self.top, self.bar.tick(now));
        self.scroll(rows);
        self.top != top
    }
}

/// How well `e` matches the (lower-case) query `words`, or None when a word matches nothing. Per
/// word, the best of: a whole word of the name (4), the start of one (3), a whole shortcode or a word of one (2), the start of one (1).
fn score(words: &[String], e: &Entry) -> Option<u32> {
    let name: Vec<String> = e
        .name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect();
    let codes: Vec<&str> = e
        .shortcodes
        .iter()
        .flat_map(|c| std::iter::once(*c).chain(c.split(['_', '-'])))
        .filter(|w| !w.is_empty())
        .collect();
    words.iter().try_fold(0, |total, q| {
        let q = q.as_str();
        let in_name = name.iter().map(|w| {
            if w == q {
                4
            } else if w.starts_with(q) {
                3
            } else {
                0
            }
        });
        let in_codes = codes.iter().map(|w| {
            if *w == q {
                2
            } else if w.starts_with(q) {
                1
            } else {
                0
            }
        });
        let best = in_name.chain(in_codes).max().unwrap_or(0);
        (best > 0).then_some(total + best)
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub field: Rect,
    /// The tab row, as wide as the cells.
    pub tabs: Rect,
    pub grid: Rect,
    pub cells: Rect,
    pub scrollbar: Rect,
    pub name: Rect,
    pub height: i32,
    /// The look's shortest scrollbar thumb.
    pub thumb_min: i32,
}

/// How far a flyout border wider than Classic's edge moves the contents in.
fn extra(cm: &ControlMetrics) -> i32 {
    cm.flyout_border - flyout::EDGE
}

/// The panel's width: the grid's columns beside the look's scrollbar, inside the grid's frame and the padding.
pub fn width(cm: &ControlMetrics) -> i32 {
    2 * (PAD + extra(cm)) + 4 + COLS as i32 * CELL + cm.scroll
}

pub fn layout(cm: &ControlMetrics) -> Layout {
    let w = width(cm);
    let pad = PAD + extra(cm);
    let field = Rect::new(pad, pad, w - 2 * pad, cm.text.len(FIELD_H));
    let tabs = Rect::new(pad + 2, field.bottom() + PAD, COLS as i32 * CELL, TAB_H);
    let grid = Rect::new(
        pad,
        tabs.bottom() + PAD,
        w - 2 * pad,
        ROWS as i32 * CELL + 4,
    );
    let inner = grid.inset(2);
    let cells = Rect::new(inner.x, inner.y, inner.width - cm.scroll, inner.height);
    let scrollbar = Rect::new(cells.right(), inner.y, cm.scroll, inner.height);
    let name = Rect::new(
        pad + 2,
        grid.bottom() + 2,
        w - 2 * pad - 4,
        cm.text.len(NAME_H),
    );
    Layout {
        field,
        tabs,
        grid,
        cells,
        scrollbar,
        name,
        height: name.bottom() + pad,
        thumb_min: cm.thumb_min,
    }
}

fn tab_rect(lay: &Layout, i: usize) -> Rect {
    Rect::new(lay.tabs.x + i as i32 * CELL, lay.tabs.y, CELL, TAB_H)
}

fn cell_rect(m: &EmojiPicker, lay: &Layout, i: usize) -> Option<Rect> {
    (i / COLS).checked_sub(m.top).filter(|&r| r < ROWS)?;
    Some(cell_place(m, lay, i))
}

/// Cell `i`'s place, above or below the grid when its row is scrolled out.
fn cell_place(m: &EmojiPicker, lay: &Layout, i: usize) -> Rect {
    let row = (i / COLS) as i32 - m.top as i32;
    Rect::new(
        lay.cells.x + (i % COLS) as i32 * CELL,
        lay.cells.y + row * CELL,
        CELL,
        CELL,
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Cell(usize),
    Bar(BarHit),
    Tab(usize),
    Field,
    Panel,
}

pub fn hit(m: &EmojiPicker, x: i32, y: i32, cm: &ControlMetrics) -> Hit {
    let lay = layout(cm);
    if lay.field.contains(x, y) {
        return Hit::Field;
    }
    if lay.scrollbar.contains(x, y) {
        return Hit::Bar(bar_hit(&m.bar_parts(&lay), x, y, false));
    }
    if lay.tabs.contains(x, y) {
        let i = ((x - lay.tabs.x) / CELL) as usize;
        return if i < m.tabs.len() {
            Hit::Tab(i)
        } else {
            Hit::Panel
        };
    }
    if !lay.cells.contains(x, y) {
        return Hit::Panel;
    }
    let col = ((x - lay.cells.x) / CELL) as usize;
    let row = ((y - lay.cells.y) / CELL) as usize + m.top;
    let i = row * COLS + col;
    if i < m.len() {
        Hit::Cell(i)
    } else {
        Hit::Panel
    }
}

/// Draw the panel at `theme.scale` as a flyout ([`crate::flyout`]); the canvas reaches the look's
/// shadow past the panel. `caret` is the blink's shown half, `preedit` what an input method composes in
/// the filter. Without `font` each emoji is drawn as text.
pub fn draw(
    theme: &Theme,
    text: &TextRenderer,
    font: Option<&EmojiFont>,
    m: &EmojiPicker,
    caret: bool,
    preedit: Option<&Preedit>,
) -> Canvas {
    let p = &theme.paint();
    let (cs, s) = (p.cs, p.s);
    let px = theme.fonts.size_px;
    let cm = theme.controls();
    let lay = layout(&cm);
    let mut c = Canvas::new((width(&cm) * s) as u32, (lay.height * s) as u32);
    c.set_preedit(preedit.cloned());
    let all = c.bounds();
    flyout::draw_panel(
        theme,
        &mut c,
        all,
        cs.button_face,
        flyout::Backdrop::Blurred,
    );
    let inner = draw_edit_field(
        &mut c,
        p,
        lay.field.scaled(s),
        cs.window,
        true,
        Interaction::Idle,
    );
    let first = edit_first_visible(text, &m.edit, inner.width, px, 0);
    draw_edit_text(
        &mut c,
        text,
        &m.edit,
        inner,
        px,
        p,
        Caret::new(m.on_tab.is_none(), caret),
        first,
    );
    draw_tabs(&mut c, p, text, font, m, &lay, theme.text.base_px(px));
    let grid = lay.grid.scaled(s);
    c.fill_rect(grid, cs.window);
    draw_field_frame(&mut c, p, grid, cs.window);
    draw_scrollbar(
        &mut c,
        p,
        lay.scrollbar.scaled(s),
        m.top,
        ROWS,
        m.rows(),
        None,
    );
    let glyph = GLYPH * s;
    for i in m.top * COLS..m.len().min((m.top + ROWS) * COLS) {
        let Some(cell) = cell_rect(m, &lay, i) else {
            continue;
        };
        let cell = cell.scaled(s);
        if m.selected == Some(i) {
            c.fill_rect(cell.inset(s), cs.hilight);
        }
        let e = &m.entries[m.shown[i]];
        let drawn = font.and_then(|f| f.render(e.emoji, glyph as u32, cs.window_text));
        match drawn {
            Some(sq) => {
                let (x, y) = (
                    cell.x + (cell.width - glyph) / 2,
                    cell.y + (cell.height - glyph) / 2,
                );
                c.blit_over(x, y, &sq);
            }
            None => {
                let ink = if m.selected == Some(i) {
                    cs.hilight_text
                } else {
                    cs.window_text
                };
                // The cells keep their size at any text size, so the stand-in glyph does too.
                let at_100 = theme.text.base_px(px);
                text.draw(&mut c, cell, e.emoji, false, ink, Align::Center, at_100);
            }
        }
    }
    let name = lay.name.scaled(s);
    match m.selected_entry() {
        Some(e) => {
            let label = title(e.name);
            let fitted = text.ellipsize(&label, name.width, false, px);
            text.pinned(fitted.lang).draw(
                &mut c,
                name,
                &fitted.text,
                false,
                cs.button_text,
                Align::Left,
                px,
            );
        }
        None if !m.edit.text().is_empty() => {
            let r = lay.cells.scaled(s);
            let r = Rect::new(r.x + 3 * s, r.y, r.width - 3 * s, cm.text.len(17) * s);
            text.draw(&mut c, r, &no_match(), false, cs.gray_text, Align::Left, px);
        }
        None => {}
    }
    flyout::shadowed(theme, c)
}

/// The tab row: the lit tab latched down as a toolbar button, each face centred, the focused tab
/// ringed.
fn draw_tabs(
    c: &mut Canvas,
    p: &crate::look::Paint,
    text: &TextRenderer,
    font: Option<&EmojiFont>,
    m: &EmojiPicker,
    lay: &Layout,
    stand_in_px: u32,
) {
    let (cs, s) = (p.cs, p.s);
    let lit = m.lit_tab();
    let glyph = TAB_GLYPH * s;
    for (i, tab) in m.tabs.iter().enumerate() {
        let r = tab_rect(lay, i).scaled(s);
        let state = toolbar::state(true, false, false, lit == Some(i));
        toolbar::draw_button(c, p, r, None, state);
        let shift = toolbar::content_shift(p, state);
        let face = tab.category.face();
        match font.and_then(|f| f.render(face, glyph as u32, cs.button_text)) {
            Some(sq) => {
                let x = r.x + (r.width - glyph) / 2 + shift;
                let y = r.y + (r.height - glyph) / 2 + shift;
                c.blit_over(x, y, &sq);
            }
            None => text.draw(
                c,
                r,
                face,
                false,
                cs.button_text,
                Align::Center,
                stand_in_px,
            ),
        }
        if m.on_tab == Some(i) {
            draw_focus_ring(c, p, r.inset(3 * s), cs.button_text);
        }
    }
}

fn title(name: &str) -> String {
    let mut ch = name.chars();
    ch.next()
        .map(|f| f.to_uppercase().chain(ch).collect())
        .unwrap_or_default()
}

/// The panel's `access` part, in panel coordinates: the filter field, the tab row named by
/// category, and a list of the named cells in view, the rows just past each edge and the
/// highlighted cell. A cell scrolled out lies outside the list ([`EmojiPicker::reveal`]) and
/// carries its place in the catalog. Returns the focused node: the focused tab, else the
/// highlighted cell, else the field.
pub fn access(
    m: &EmojiPicker,
    text: &TextRenderer,
    px: u32,
    tree: &mut Tree,
    parent: NodeId,
    cm: &ControlMetrics,
) -> NodeId {
    let lay = layout(cm);
    let inner_w = lay.field.width - 2 * FIELD_PAD;
    let first = edit_first_visible(text, &m.edit, inner_w, px, 0);
    let field = access_edit(
        &m.edit, first, false, lay.field, true, text, px, tree, parent, "field",
    );
    if let Some(n) = tree.get_mut(field) {
        n.set_label(tr!("emojipicker-search"));
    }
    let shown = Rect::new(
        lay.cells.x,
        lay.cells.y,
        COLS as i32 * CELL,
        ROWS as i32 * CELL,
    );
    let mut row = access::node(Role::TabList, lay.tabs);
    row.set_label(tr!("emojipicker-tabs"));
    row.set_size_of_set(m.tabs.len());
    let row = tree.push(parent, "tabs", row);
    let lit = m.lit_tab();
    let mut on_tab = None;
    for (i, tab) in m.tabs.iter().enumerate() {
        let mut t = access::node(Role::Tab, tab_rect(&lay, i));
        access::focusable(&mut t, true);
        t.set_label(tab.category.name());
        t.set_selected(lit == Some(i));
        t.set_position_in_set(i);
        let id = tree.push(row, ("tab", i), t);
        if m.on_tab == Some(i) {
            on_tab = Some(id);
        }
    }
    let mut n = access::node(Role::ListBox, shown);
    n.set_label(tr!("emojipicker-list"));
    access::focusable(&mut n, true);
    n.set_size_of_set(m.len());
    let list = tree.push(parent, "cells", n);
    let mut focus = field;
    let near = m.top.saturating_sub(1) * COLS..m.len().min((m.top + ROWS + 1) * COLS);
    let selected = m.selected.filter(|i| !near.contains(i));
    let mut cells: Vec<usize> = near.chain(selected).collect();
    cells.sort_unstable();
    for i in cells {
        let e = &m.entries[m.shown[i]];
        let mut o = Node::new(Role::ListBoxOption);
        o.set_label(title(e.name));
        o.set_position_in_set(i);
        o.set_bounds(access::row_bounds(shown, cell_place(m, &lay, i)));
        o.set_selected(m.selected == Some(i));
        let id = tree.push(list, i, o);
        if m.selected == Some(i) {
            focus = id;
        }
    }
    if m.is_empty() && !m.edit.text().is_empty() {
        let r = Rect::new(lay.cells.x, lay.cells.y, lay.cells.width, 17);
        tree.push(parent, "empty", access::label(r, &no_match(), false));
    }
    on_tab.unwrap_or(focus)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::emoji::catalog;
    use crate::theme::FontConfig;

    #[test]
    fn at_200_percent_text_the_field_and_name_rows_grow_the_cells_keep_and_the_panel_pins() {
        use crate::interface::Interface;
        crate::pins::fonts();
        let big = Theme::default().with_text_size(200).controls();
        let (lay, at_100) = (layout(&big), layout(&ControlMetrics::CLASSIC));
        assert_eq!(
            width(&big),
            width(&ControlMetrics::CLASSIC) + 16,
            "as wide but for the doubled scrollbar"
        );
        assert_eq!(
            (lay.field.height, lay.name.height),
            (2 * FIELD_H, 2 * NAME_H)
        );
        assert_eq!(
            (lay.cells.width, lay.cells.height),
            (at_100.cells.width, at_100.cells.height)
        );
        let mut got = Vec::new();
        for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for scale in [1, 2] {
                let theme = crate::interfaces::theme_for(look)
                    .with_text_size(200)
                    .scaled(scale);
                let text = TextRenderer::load(&theme.fonts);
                let mut m = EmojiPicker::new(Vec::new(), catalog(None));
                m.key(Key::Down);
                let c = draw(&theme, &text, None, &m, true, None);
                got.push((format!("{look:?}@{scale}"), crate::pins::fnv(&c)));
            }
        }
        crate::pins::check("emoji_picker_text_200", &got);
    }

    fn e(emoji: &str) -> Entry {
        Entry::get(emoji).unwrap()
    }

    fn typed(m: &mut EmojiPicker, s: &str) -> Event {
        m.key(Key::Char(EditKey::Insert(s.into())))
    }

    #[test]
    fn a_thumb_dragged_to_the_bars_end_shows_the_last_row_and_the_release_lets_go() {
        let cm = ControlMetrics::CLASSIC;
        let mut m = EmojiPicker::new(Vec::new(), catalog(None));
        let lay = layout(&cm);
        let thumb = m.bar_parts(&lay).thumb.unwrap();
        let (x, y) = (lay.scrollbar.x + 3, thumb.y + 2);
        let press = hit(&m, x, y, &cm);
        assert_eq!(press, Hit::Bar(BarHit::Thumb(2)));
        assert_eq!(m.click(press), Event::None);
        assert!(m.holding());
        assert!(
            m.drag(x + 200, lay.scrollbar.bottom() + 50, &cm),
            "off the bar it still steers"
        );
        assert_eq!(m.top, m.rows() - ROWS, "the last row shows");
        assert!(m.release());
        assert!(!m.drag(x, y, &cm), "released: the grid stays");
        assert_eq!(m.top, m.rows() - ROWS);
    }

    #[test]
    fn a_held_arrow_steps_on_the_hosts_ticks() {
        let cm = ControlMetrics::CLASSIC;
        let mut m = EmojiPicker::new(Vec::new(), catalog(None));
        let lay = layout(&cm);
        let down = hit(&m, lay.scrollbar.x + 3, lay.scrollbar.bottom() - 3, &cm);
        m.click(down);
        assert_eq!(m.top, 1);
        let t0 = Instant::now();
        assert!(!m.tick(t0));
        assert!(m.tick(t0 + crate::controls::scrollbar::REPEAT_AFTER));
        assert_eq!(m.top, 2);
        m.release();
        assert!(!m.holding());
    }

    fn shown(m: &EmojiPicker) -> Vec<&'static str> {
        m.shown().map(|e| e.emoji).collect()
    }

    #[test]
    fn recent_picks_come_first_and_enter_picks_the_highlight() {
        let mut m = EmojiPicker::new(vec![e("👍"), e("🎉")], catalog(None));
        assert_eq!(&shown(&m)[..3], ["👍", "🎉", "😀"]);
        assert_eq!(m.key(Key::Enter), Event::Pick("👍"));
        m.key(Key::Right);
        assert_eq!(m.key(Key::Enter), Event::Pick("🎉"));
        m.key(Key::Down);
        assert_eq!(m.selected, Some(1 + COLS));
        m.key(Key::Left);
        m.key(Key::Left);
        m.key(Key::Up);
        assert_eq!(m.selected, Some(0), "the ends hold");
        assert_eq!(m.key(Key::Escape), Event::Close);
    }

    #[test]
    fn typing_matches_word_starts_whole_words_first_without_the_recents() {
        let mut m = EmojiPicker::new(vec![e("😀")], catalog(None));
        typed(&mut m, "grin");
        let hits = shown(&m);
        assert_eq!(hits.iter().filter(|&&x| x == "😀").count(), 1);
        assert!(
            hits.contains(&"😁"),
            "beaming face with smiling eyes: :grin:"
        );
        typed(&mut m, " cat");
        assert_eq!(
            shown(&m),
            ["😺", "😸"],
            "grinning cat, then grinning cat with smiling eyes"
        );
        assert_eq!(m.key(Key::Enter), Event::Pick("😺"));
        let mut m = EmojiPicker::new(Vec::new(), catalog(None));
        typed(&mut m, "fire");
        let hits = shown(&m);
        let at = |x: &str| hits.iter().position(|&h| h == x).unwrap();
        assert!(at("🔥") < at("🎆"));
        let mut m = EmojiPicker::new(Vec::new(), catalog(None));
        typed(&mut m, "tada");
        assert_eq!(shown(&m)[0], "🎉");
        typed(&mut m, "zzzz");
        assert!(m.is_empty());
        assert_eq!(m.key(Key::Enter), Event::Close);
    }

    #[test]
    fn page_down_scrolls_and_the_highlight_stays_in_view() {
        let mut m = EmojiPicker::new(Vec::new(), catalog(None));
        m.key(Key::PageDown);
        assert_eq!(m.selected, Some(COLS * ROWS));
        assert_eq!(m.top, 1);
        m.key(Key::PageDown);
        assert_eq!(m.top, ROWS + 1);
        m.key(Key::PageUp);
        m.key(Key::PageUp);
        assert_eq!((m.selected, m.top), (Some(0), 0));
        m.scroll(-5);
        assert_eq!(m.top, 0);
        m.scroll(1_000_000);
        assert_eq!(m.top, m.rows() - ROWS);
    }

    #[test]
    fn cells_hit_by_row_and_column_and_a_click_picks() {
        let mut m = EmojiPicker::new(Vec::new(), catalog(None));
        let lay = layout(&ControlMetrics::CLASSIC);
        let (x0, y0) = (lay.cells.x, lay.cells.y);
        assert_eq!(
            hit(&m, x0 + 1, y0 + 1, &ControlMetrics::CLASSIC),
            Hit::Cell(0)
        );
        assert_eq!(
            hit(
                &m,
                x0 + CELL * 2 + 1,
                y0 + CELL + 1,
                &ControlMetrics::CLASSIC
            ),
            Hit::Cell(COLS + 2)
        );
        assert_eq!(
            hit(
                &m,
                lay.field.x + 5,
                lay.field.y + 5,
                &ControlMetrics::CLASSIC
            ),
            Hit::Field
        );
        assert_eq!(hit(&m, 1, 1, &ControlMetrics::CLASSIC), Hit::Panel);
        let down = hit(
            &m,
            lay.scrollbar.x + 3,
            lay.scrollbar.bottom() - 3,
            &ControlMetrics::CLASSIC,
        );
        assert_eq!(down, Hit::Bar(BarHit::Forward));
        m.click(down);
        assert_eq!(m.top, 1);
        assert_eq!(
            hit(&m, x0 + 1, y0 + 1, &ControlMetrics::CLASSIC),
            Hit::Cell(COLS)
        );
        let want = shown(&m)[COLS];
        assert_eq!(m.click(Hit::Cell(COLS)), Event::Pick(want));
        assert_eq!(m.click(Hit::Cell(100_000)), Event::None);
    }

    #[test]
    fn a_paste_filters_on_its_first_line() {
        let mut m = EmojiPicker::new(Vec::new(), catalog(None));
        m.paste("rocket\nmore");
        assert_eq!(m.edit().text(), "rocket");
        assert_eq!(shown(&m), ["🚀"]);
    }

    #[test]
    fn the_panel_is_328_by_265_with_ten_30_px_columns_beside_the_scrollbar() {
        let lay = layout(&ControlMetrics::CLASSIC);
        assert_eq!(width(&ControlMetrics::CLASSIC), 328);
        assert_eq!(lay.field, Rect::new(4, 4, 320, 21));
        assert_eq!(
            lay.tabs,
            Rect::new(6, 29, 300, 26),
            "a tab over each column"
        );
        assert_eq!(lay.grid, Rect::new(4, 59, 320, 184));
        assert_eq!(lay.cells, Rect::new(6, 61, 300, 180));
        assert_eq!(lay.scrollbar, Rect::new(306, 61, 16, 180));
        assert_eq!(lay.name, Rect::new(6, 245, 316, 16));
        assert_eq!(lay.height, 265);
        let m = EmojiPicker::new(Vec::new(), catalog(None));
        assert_eq!(
            cell_rect(&m, &lay, COLS + 1),
            Some(Rect::new(36, 91, 30, 30))
        );
        assert_eq!(cell_rect(&m, &lay, COLS * ROWS), None, "below the view");
    }

    #[test]
    fn the_panel_is_raised_with_the_first_cell_highlighted_and_named() {
        let theme = Theme::default();
        let cs = &theme.colors;
        let text = TextRenderer::load(&FontConfig::default());
        let font = EmojiFont::load();
        let m = EmojiPicker::new(Vec::new(), catalog(font.as_ref()));
        let c = draw(&theme, &text, font.as_ref(), &m, true, None);
        let lay = layout(&ControlMetrics::CLASSIC);
        assert_eq!(
            (c.width, c.height),
            (width(&ControlMetrics::CLASSIC) as u32, lay.height as u32)
        );
        assert_eq!(c.get(0, 0), cs.button_face.argb());
        assert_eq!(c.get(1, 1), cs.button_hilight.argb());
        assert_eq!(c.get(lay.grid.x, lay.grid.y), cs.button_shadow.argb());
        let (x0, y0) = (lay.cells.x, lay.cells.y);
        assert_eq!(c.get(x0 + 2, y0 + 2), cs.hilight.argb());
        assert_eq!(c.get(x0 + CELL + 2, y0 + 2), cs.window.argb());
        let named = (lay.name.x..lay.name.right())
            .any(|x| (lay.name.y..lay.name.bottom()).any(|y| c.get(x, y) != cs.button_face.argb()));
        assert!(named, "the highlighted emoji's name is drawn");
    }

    #[test]
    fn a_reader_scrolls_a_cell_in_and_the_highlight_stays() {
        use crate::access::{Published, ROOT};
        let text = TextRenderer::load(&FontConfig::default());
        let cm = ControlMetrics::CLASSIC;
        let mut m = EmojiPicker::new(Vec::new(), catalog(None));
        let cells = |m: &EmojiPicker| {
            let mut t = Tree::window("", (width(&cm), 300));
            let focus = access(m, &text, 11, &mut t, ROOT, &cm);
            let (_, n) = t.nodes().find(|(_, n)| n.role() == Role::ListBox).unwrap();
            let rows: Vec<_> = n.children().to_vec();
            (t, focus, rows)
        };
        let (t, _, rows) = cells(&m);
        let (_, field) = t
            .nodes()
            .find(|(_, n)| n.role() == Role::TextInput)
            .unwrap();
        assert_eq!(field.label(), Some("Search emoji"));
        assert!(
            t.find(Role::ListBox, "Emoji").is_some(),
            "the grid is named"
        );
        assert_eq!(
            rows.len(),
            (ROWS + 1) * COLS,
            "the rows in view and the next"
        );
        assert_eq!(
            crate::access::heard_place(&t, rows[0]),
            (Some(1), Some(m.len())),
            "a reader hears the first cell of all of them"
        );
        let (_, tabs) = t.nodes().find(|(_, n)| n.role() == Role::TabList).unwrap();
        assert_eq!(
            crate::access::heard_place(&t, tabs.children()[0]),
            (Some(1), Some(m.tabs.len())),
            "and the first tab of all the tabs"
        );
        let next = *rows.last().unwrap();
        let mut p = Published::default();
        p.update(t);
        let below = (ROWS + 1) * COLS - 1;
        assert_eq!(p.reveal(next).map(|r| r.row), Some(below));
        assert!(m.reveal(below));
        assert_eq!(m.top, 1, "its row is the last shown");
        assert_eq!(m.selected, Some(0), "the highlight stays");
        assert!(!m.reveal(below));

        let last = m.len() - 1;
        assert!(m.reveal(last));
        let (t, focus, rows) = cells(&m);
        assert_eq!(rows.len(), 1 + (ROWS + 1) * COLS - (COLS - 1 - last % COLS));
        assert_eq!(
            t.get(rows[0]).unwrap().position_in_set(),
            Some(0),
            "the highlighted cell stays listed"
        );
        assert_eq!(focus, rows[0], "and focused");
    }

    #[test]
    fn no_match_says_so_and_the_highlight_has_the_focus() {
        let text = TextRenderer::load(&FontConfig::default());
        let mut m = EmojiPicker::new(Vec::new(), catalog(None));
        let mut t = Tree::window("", (width(&ControlMetrics::CLASSIC), 300));
        let focus = access(
            &m,
            &text,
            11,
            &mut t,
            access::ROOT,
            &ControlMetrics::CLASSIC,
        );
        assert_eq!(t.get(focus).unwrap().label(), Some("Grinning face"));
        typed(&mut m, "zzzz");
        let mut t = Tree::window("", (width(&ControlMetrics::CLASSIC), 300));
        let focus = access(
            &m,
            &text,
            11,
            &mut t,
            access::ROOT,
            &ControlMetrics::CLASSIC,
        );
        assert_eq!(t.get(focus).unwrap().role(), Role::TextInput);
        assert!(t.nodes().any(|(_, n)| n.value() == Some(&no_match())));
        let theme = Theme::default();
        let c = draw(&theme, &text, None, &m, false, None);
        let grey = theme.colors.gray_text.argb();
        let lay = layout(&ControlMetrics::CLASSIC);
        let found = (lay.cells.x..lay.cells.x + 150)
            .any(|x| (lay.cells.y..lay.cells.y + 17).any(|y| c.get(x, y) == grey));
        assert!(found, "the empty grid's label draws in gray_text");
    }

    fn categories(m: &EmojiPicker) -> Vec<Category> {
        m.tabs().iter().map(|t| t.category).collect()
    }

    #[test]
    fn the_tabs_are_the_recent_picks_then_each_group_in_order() {
        use emojis::Group as G;
        let m = EmojiPicker::new(vec![e("👍")], catalog(None));
        assert_eq!(
            categories(&m),
            [
                Category::Recent,
                Category::Group(G::SmileysAndEmotion),
                Category::Group(G::PeopleAndBody),
                Category::Group(G::AnimalsAndNature),
                Category::Group(G::FoodAndDrink),
                Category::Group(G::TravelAndPlaces),
                Category::Group(G::Activities),
                Category::Group(G::Objects),
                Category::Group(G::Symbols),
                Category::Group(G::Flags),
            ]
        );
        assert_eq!(
            m.tabs()[1].first,
            1,
            "the catalog starts after the recent pick"
        );
        let m = EmojiPicker::new(Vec::new(), catalog(None));
        assert_eq!(
            categories(&m)[0],
            Category::Group(G::SmileysAndEmotion),
            "no recent picks, no tab"
        );
        assert_eq!(m.tabs().len(), 9);
        for t in m.tabs() {
            assert_eq!(Category::Group(m.entries[t.first].group), t.category);
        }
    }

    #[test]
    fn a_tab_scrolls_to_its_group_and_the_lit_tab_follows_the_scroll() {
        let cm = ControlMetrics::CLASSIC;
        let lay = layout(&cm);
        let mut m = EmojiPicker::new(vec![e("👍")], catalog(None));
        assert_eq!(m.lit_tab(), Some(0), "the recent picks at the top");
        let food = 4;
        let at = tab_rect(&lay, food);
        let press = hit(&m, at.x + 3, at.y + 3, &cm);
        assert_eq!(press, Hit::Tab(food));
        assert_eq!(m.click(press), Event::None);
        let first = m.tabs()[food].first;
        assert_eq!(m.top, first / COLS, "its first row at the top");
        assert_eq!(m.selected, Some(first));
        assert_eq!(
            m.selected_entry().unwrap().group,
            emojis::Group::FoodAndDrink
        );
        assert_eq!(m.lit_tab(), Some(food));
        m.scroll(-1);
        assert_eq!(m.lit_tab(), Some(food - 1), "the group above scrolls in");
        m.scroll(1_000_000);
        assert_eq!(m.lit_tab(), Some(m.tabs().len() - 1));
        let beyond = Rect::new(lay.tabs.right() - 1, lay.tabs.y + 3, 1, 1);
        let m = EmojiPicker::new(Vec::new(), catalog(None));
        assert_eq!(
            hit(&m, beyond.x, beyond.y, &cm),
            Hit::Panel,
            "past the nine tabs"
        );
    }

    #[test]
    fn a_tab_clears_the_filter_and_no_tab_is_lit_while_one_is_typed() {
        let mut m = EmojiPicker::new(Vec::new(), catalog(None));
        typed(&mut m, "cat");
        assert_eq!(m.lit_tab(), None);
        m.click(Hit::Tab(8));
        assert_eq!(m.edit().text(), "");
        assert_eq!(m.len(), m.entries.len(), "the whole catalog again");
        assert_eq!(m.selected_entry().unwrap().group, emojis::Group::Flags);
        assert_eq!(m.lit_tab(), Some(8));
        m.key(Key::Char(EditKey::Undo));
        assert_eq!(m.edit().text(), "cat", "Undo brings the filter back");
        assert_eq!(m.edit().cue(), searchfield::cue());
    }

    #[test]
    fn a_click_on_the_field_takes_the_focus_back_from_the_tab_row() {
        let mut m = EmojiPicker::new(Vec::new(), catalog(None));
        m.key(Key::Tab);
        assert_eq!(m.on_tab, Some(0));
        assert_eq!(m.click(Hit::Field), Event::None);
        assert_eq!(m.on_tab, None);
    }

    #[test]
    fn home_and_end_reach_the_end_tabs_and_space_goes_back_to_the_field() {
        let mut m = EmojiPicker::new(Vec::new(), catalog(None));
        m.key(Key::Tab);
        m.key(Key::Char(EditKey::End { select: false }));
        assert_eq!(m.on_tab, Some(m.tabs().len() - 1));
        assert_eq!(m.lit_tab(), m.on_tab, "the grid follows");
        m.key(Key::Char(EditKey::Home { select: false }));
        assert_eq!(m.on_tab, Some(0));
        m.key(Key::Char(EditKey::Insert(" ".into())));
        assert_eq!((m.on_tab, m.edit().text()), (None, ""));
    }

    #[test]
    fn tab_reaches_the_tab_row_where_the_arrows_move_between_tabs() {
        let mut m = EmojiPicker::new(vec![e("👍")], catalog(None));
        m.key(Key::Tab);
        assert_eq!(m.on_tab, Some(0), "at the lit tab");
        m.key(Key::Right);
        m.key(Key::Right);
        assert_eq!(m.on_tab, Some(2));
        assert_eq!(m.lit_tab(), Some(2), "the grid follows");
        assert_eq!(
            m.selected_entry().unwrap().group,
            emojis::Group::PeopleAndBody
        );
        m.key(Key::Left);
        m.key(Key::Left);
        m.key(Key::Left);
        assert_eq!(m.on_tab, Some(0), "the first tab holds");
        m.key(Key::Right);
        assert_eq!(m.key(Key::Down), Event::None);
        assert_eq!(m.on_tab, None, "Down goes back");
        let smileys = m.tabs()[1].first;
        assert_eq!(m.selected, Some(smileys));
        m.key(Key::Right);
        assert_eq!(
            m.selected,
            Some(smileys + 1),
            "the arrows move the highlight again"
        );
        m.key(Key::BackTab);
        assert_eq!(m.on_tab, Some(1));
        typed(&mut m, "dog");
        assert_eq!(
            (m.on_tab, m.edit().text()),
            (None, "dog"),
            "typing goes to the field"
        );
        m.key(Key::Tab);
        assert_eq!(m.on_tab, Some(0), "no tab lit while filtered: the first");
        assert_eq!(m.key(Key::Escape), Event::Close);
    }

    #[test]
    fn the_tabs_are_named_for_a_reader_and_the_focused_one_has_the_focus() {
        let text = TextRenderer::load(&FontConfig::default());
        let cm = ControlMetrics::CLASSIC;
        let mut m = EmojiPicker::new(vec![e("👍")], catalog(None));
        m.click(Hit::Tab(3));
        m.key(Key::Tab);
        let mut t = Tree::window("", (width(&cm), 300));
        let focus = access(&m, &text, 11, &mut t, access::ROOT, &cm);
        let (_, row) = t.nodes().find(|(_, n)| n.role() == Role::TabList).unwrap();
        assert_eq!(row.label(), Some("Categories"));
        let tabs: Vec<_> = row
            .children()
            .iter()
            .map(|&id| t.get(id).unwrap())
            .collect();
        let names: Vec<_> = tabs.iter().map(|n| n.label().unwrap_or_default()).collect();
        assert_eq!(
            &names[..4],
            [
                "Recently used",
                "Smileys and emotion",
                "People and body",
                "Animals and nature"
            ]
        );
        assert_eq!(names[9], "Flags");
        let lit: Vec<bool> = tabs.iter().map(|n| n.is_selected() == Some(true)).collect();
        assert_eq!(lit.iter().position(|&l| l), Some(3));
        assert_eq!(lit.iter().filter(|&&l| l).count(), 1);
        assert_eq!(focus, row.children()[3], "the focused tab");
        m.key(Key::Tab);
        let mut t = Tree::window("", (width(&cm), 300));
        let focus = access(&m, &text, 11, &mut t, access::ROOT, &cm);
        assert_eq!(
            t.get(focus).unwrap().role(),
            Role::ListBoxOption,
            "back in the grid"
        );
    }

    #[test]
    fn the_empty_field_shows_a_grey_search_cue() {
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let mut m = EmojiPicker::new(Vec::new(), catalog(None));
        assert_eq!(m.edit().cue(), "Search");
        let inside = layout(&ControlMetrics::CLASSIC).field.inset(2);
        let grey = theme.colors.gray_text.argb();
        let greyed = |c: &Canvas| {
            (inside.x..inside.right())
                .any(|x| (inside.y..inside.bottom()).any(|y| c.get(x, y) == grey))
        };
        assert!(greyed(&draw(&theme, &text, None, &m, false, None)));
        typed(&mut m, "s");
        assert!(
            !greyed(&draw(&theme, &text, None, &m, false, None)),
            "gone once typed"
        );
    }

    #[test]
    fn the_tab_row_pins_per_look_at_scale_1_and_2() {
        use crate::interface::Interface;
        crate::pins::fonts();
        let font = EmojiFont::load();
        let mut got = Vec::new();
        for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for scale in [1, 2] {
                let theme = crate::interfaces::theme_for(look).scaled(scale);
                let text = TextRenderer::load(&theme.fonts);
                let mut m = EmojiPicker::new(vec![e("👍")], catalog(font.as_ref()));
                m.click(Hit::Tab(2));
                m.key(Key::Tab);
                let c = draw(&theme, &text, font.as_ref(), &m, true, None);
                let lay = layout(&theme.controls());
                let tabs = Rect::new(0, lay.tabs.y - 1, width(&theme.controls()), TAB_H + 2);
                got.push((format!("{look:?}@{scale}"), crate::pins::fnv_in(&c, tabs)));
            }
        }
        crate::pins::check("emoji_picker_tabs", &got);
    }

    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_emojipicker_preview() {
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let font = EmojiFont::load();
        let mut m = EmojiPicker::new(vec![e("👍"), e("🎉"), e("❤️")], catalog(font.as_ref()));
        m.key(Key::Down);
        crate::raster::write_preview(
            &draw(&theme, &text, font.as_ref(), &m, true, None),
            "emojipicker-preview.png",
        );
        let t2 = theme.scaled(2);
        crate::raster::write_preview(
            &draw(&t2, &text, font.as_ref(), &m, true, None),
            "emojipicker-preview@2.png",
        );
    }
}
