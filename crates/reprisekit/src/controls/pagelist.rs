//! The list a property sheet picks its page from in list mode: headings, pages and links in a
//! sunken box, numbered down the list. The open page is the sheet's [`TabStrip`]'s.

use crate::access::{self, Tree, accesskit};
use crate::classic::widgets::{BarHit, ScrollParts, bar_hit, scrollbar_parts};
use crate::controls::form;
use crate::controls::metrics::ControlMetrics;
use crate::controls::scrollbar::{ArrowRepeat, ThumbDrag, held};
use crate::controls::tabstrip::TabStrip;
use crate::look::Paint;
use crate::look::widgets::item::{self, Mark};
use crate::look::widgets::page;
use crate::look::widgets::{draw_field_frame, draw_focus_ring, draw_scrollbar, group_label_ink};
use crate::pointer::{Axis, Interaction, Pointer, ScrollHit};
use crate::raster::{Canvas, Rect};
use crate::text::{Align, Cut, TextRenderer};
use accesskit::{NodeId, Role};
use std::time::Instant;

/// The narrowest list; a sheet widens it for wider text ([`fit_width`]).
pub const WIDTH: i32 = 140;
/// The narrowest list's left edge to the page's: the list, then the sheet's 6 px
/// margin.
pub const ADVANCE: i32 = WIDTH + 6;
/// The sunken frame, inside which the rows and the scrollbar lie.
const FRAME: i32 = 2;
pub const ROW_H: i32 = 17;
const HEADING_X: i32 = 4;
/// A page or link row's text, in from the row's left edge.
pub const PAGE_X: i32 = 14;
const HEADING_GAP: i32 = 4;
const HIGHLIGHT_PAD: i32 = 2;

/// A row under a heading, as a host lists it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item<'a> {
    Page(&'a str),
    /// `label` is the row's text and `name` what a screen reader reads; the list adds "..."
    /// to both.
    Link {
        label: &'a str,
        name: &'a str,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    Heading(String),
    Page(usize),
    Link(usize),
}

/// A row the pointer or the keys land on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    Page(usize),
    Link(usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub label: String,
    pub name: String,
    pub enabled: bool,
}

/// Which rows a list shows: one flag per page and per link, in their numbering.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filter {
    pub pages: Vec<bool>,
    pub links: Vec<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageList {
    pub rows: Vec<Row>,
    pub links: Vec<Link>,
    filter: Option<Filter>,
    /// The link row the keyboard rests on, held while Tab walks the buttons and the search field.
    pub cursor: Option<usize>,
    /// How far the rows are scrolled up, in px; read through the layout,
    /// which holds it to the rows' range.
    pub top: i32,
    pub drag: ThumbDrag,
    pub bars: Pointer<ScrollHit>,
    repeat: ArrowRepeat,
    /// The page or link under the pointer, which a look with page inks underlines.
    pub hot: Option<Pick>,
}

impl PageList {
    /// `groups` are the headings in order, each with its rows; pages and
    /// links are each numbered from 0 down the whole list.
    pub fn new(groups: &[(&str, &[Item<'_>])]) -> PageList {
        let mut rows = Vec::new();
        let mut links = Vec::new();
        let mut page = 0;
        for (heading, items) in groups {
            rows.push(Row::Heading((*heading).to_string()));
            for item in items.iter() {
                match item {
                    Item::Page(_) => {
                        rows.push(Row::Page(page));
                        page += 1;
                    }
                    Item::Link { label, name } => {
                        rows.push(Row::Link(links.len()));
                        links.push(Link {
                            label: (*label).to_string(),
                            name: (*name).to_string(),
                            enabled: true,
                        });
                    }
                }
            }
        }
        PageList {
            rows,
            links,
            filter: None,
            cursor: None,
            top: 0,
            drag: ThumbDrag::default(),
            bars: Pointer::new(),
            repeat: ArrowRepeat::default(),
            hot: None,
        }
    }

    /// The pointer is over `pick` (None: off every row). True when the lit row changed.
    pub fn hover(&mut self, pick: Option<Pick>) -> bool {
        std::mem::replace(&mut self.hot, pick) != pick
    }

    /// Scroll by `dy` px, held to the rows' range. True when the rows
    /// moved.
    pub fn scroll(&mut self, dy: i32, lay: &Layout) -> bool {
        self.scroll_to(lay.top + dy, lay)
    }

    /// Scroll so `top` px of the rows are above the inside, held to the
    /// rows' range. True when the rows moved.
    pub fn scroll_to(&mut self, top: i32, lay: &Layout) -> bool {
        let to = held(top, lay.inner.height, lay.total);
        let moved = to != lay.top;
        self.top = to;
        moved
    }

    /// Scroll `pick`'s row fully into view, as little as it takes; a
    /// heading's first row brings its heading fully into view with it. True when the rows moved.
    pub fn reveal(&mut self, pick: Pick, lay: &Layout) -> bool {
        let Some(i) = self.rows.iter().position(|r| pick_of(r) == Some(pick)) else {
            return false;
        };
        if !self.shown(i) {
            return false;
        }
        let (r, inner) = (lay.rows[i], lay.inner);
        let above = (0..i).rev().find(|&h| self.shown(h));
        let first = match above.map(|h| (h, &self.rows[h])) {
            Some((h, Row::Heading(_))) => lay.rows[h].y,
            _ => r.y,
        };
        let top = if first < inner.y {
            lay.top - (inner.y - first)
        } else if r.bottom() > inner.bottom() {
            lay.top + (r.bottom() - inner.bottom())
        } else {
            lay.top
        };
        self.scroll_to(top, lay)
    }

    /// A press on part `hit` of the scrollbar: an arrow scrolls a row and
    /// starts to repeat, the track the inside's height, the thumb is
    /// grabbed. The part draws pressed. True when the rows moved.
    pub fn bar_press(&mut self, hit: BarHit, lay: &Layout) -> bool {
        self.bars.press(hit.part(), matches!(hit, BarHit::Thumb(_)));
        self.repeat.press(hit);
        let by = self.drag.press(Axis::Vertical, hit);
        let dy = by.by(lay.row_h as i64, lay.inner.height as i64) as i32;
        self.scroll(dy, lay)
    }

    /// The pointer moved onto `hit` of the scrollbar (`None`: off it): the
    /// part under it lights, a held one draws pressed only while the
    /// pointer is on it (the thumb wherever it goes). True when what
    /// draws changed.
    pub fn bar_hover(&mut self, hit: Option<BarHit>) -> bool {
        self.bars.motion(hit.and_then(BarHit::part))
    }

    pub fn bar_leave(&mut self) -> bool {
        self.bars.leave()
    }

    /// The pointer let go: the thumb and the arrow are released, and the
    /// part under the pointer turns lit. True when what draws changed.
    pub fn bar_release(&mut self) -> bool {
        self.drag.release();
        self.repeat.release();
        let before = self.bars.lit();
        self.bars.release();
        self.bars.lit() != before
    }

    pub fn repeating(&self) -> bool {
        self.repeat.held()
    }

    /// A host tick at `now` with an arrow held: the first sets when it
    /// repeats; from then the arrow steps a row every [`REPEAT_EVERY`](crate::controls::scrollbar::REPEAT_EVERY)
    /// while the pointer is on it. True when the rows moved.
    pub fn bar_tick(&mut self, now: Instant, lay: &Layout) -> bool {
        if !self.repeat.due(now) {
            return false;
        }
        let dy = match self.bars.lit() {
            Some((ScrollHit::Back, Interaction::Pressed)) => -lay.row_h,
            Some((ScrollHit::Forward, Interaction::Pressed)) => lay.row_h,
            _ => return false,
        };
        self.scroll(dy, lay)
    }

    /// The pointer at (`x`, `y`) while the thumb is held: the rows follow
    /// it. `None` unless the thumb is held, else whether they moved.
    pub fn bar_drag(&mut self, x: i32, y: i32, lay: &Layout) -> Option<bool> {
        let parts = bar_parts(lay)?;
        let (visible, total) = (lay.inner.height as usize, lay.total as usize);
        let top = self
            .drag
            .pos(Axis::Vertical, &parts, (x, y), visible, total)?;
        Some(self.scroll_to(top as i32, lay))
    }

    pub fn page_count(&self) -> usize {
        self.rows
            .iter()
            .filter(|r| matches!(r, Row::Page(_)))
            .count()
    }

    /// Grey or ungrey link `i`; greying the cursor's link lets go of it.
    pub fn set_link_enabled(&mut self, i: usize, on: bool) {
        let Some(link) = self.links.get_mut(i) else {
            return;
        };
        link.enabled = on;
        if !on && self.cursor == Some(i) {
            self.cursor = None;
        }
    }

    /// The row that draws selected: the cursor's link, else page `open`.
    pub fn current(&self, open: usize) -> Pick {
        self.cursor.map_or(Pick::Page(open), Pick::Link)
    }

    /// Where a key on the focused list lands: Up and Down the next shown page or live link (itself
    /// at an end; last or first from a hidden row), Home and End the ends; else `None`.
    pub fn target(&self, open: usize, key: &form::Key) -> Option<Pick> {
        let live: Vec<Pick> = self.picks().filter(|p| self.live(*p)).collect();
        let at = live.iter().position(|p| *p == self.current(open));
        match (key, at) {
            (form::Key::Up, Some(i)) => Some(live[i.saturating_sub(1)]),
            (form::Key::Down, Some(i)) => Some(live[(i + 1).min(live.len() - 1)]),
            (form::Key::Down | form::Key::Home, _) => live.first().copied(),
            (form::Key::Up | form::Key::End, _) => live.last().copied(),
            _ => None,
        }
    }

    /// The `n`th shown page or link down the list, as a reader counts the items.
    pub fn item(&self, n: usize) -> Option<Pick> {
        self.picks().nth(n)
    }

    /// Every page row, and a link row while it is enabled.
    pub(crate) fn live(&self, pick: Pick) -> bool {
        match pick {
            Pick::Page(_) => true,
            Pick::Link(k) => self.links.get(k).is_some_and(|l| l.enabled),
        }
    }

    /// The shown pages and links, down the list.
    fn picks(&self) -> impl Iterator<Item = Pick> + '_ {
        (0..self.rows.len())
            .filter(|&i| self.shown(i))
            .filter_map(|i| pick_of(&self.rows[i]))
    }

    /// Show only the rows `filter` flags (all for `None`), scrolled to the top, dropping a cursor
    /// whose link hides. Panics unless there is one flag per page and per link.
    pub fn set_filter(&mut self, filter: Option<&Filter>) {
        if let Some(f) = filter {
            assert!(
                f.pages.len() == self.page_count() && f.links.len() == self.links.len(),
                "one flag per row"
            );
        }
        self.filter = filter.cloned();
        self.top = 0;
        if let Some(k) = self.cursor
            && !self.shows(Pick::Link(k))
        {
            self.cursor = None;
        }
    }

    /// Whether row `row` shows: a page or link its flag keeps, a heading with a shown row
    /// under it.
    pub fn shown(&self, row: usize) -> bool {
        match self.rows.get(row) {
            None => false,
            Some(Row::Heading(_)) => self.rows[row + 1..]
                .iter()
                .map_while(pick_of)
                .any(|p| self.shows(p)),
            Some(r) => pick_of(r).is_some_and(|p| self.shows(p)),
        }
    }

    /// Whether `pick`'s row shows under the filter.
    pub fn shows(&self, pick: Pick) -> bool {
        let Some(f) = &self.filter else {
            return true;
        };
        match pick {
            Pick::Page(k) => f.pages[k],
            Pick::Link(k) => f.links[k],
        }
    }

    pub fn filter(&self) -> Option<&Filter> {
        self.filter.as_ref()
    }

    /// Whether a filter hides every row, so the list says nothing matched.
    pub fn shows_none(&self) -> bool {
        self.filter.is_some() && !self.picks().any(|p| self.shows(p))
    }

    /// The shown page after page `open` (before it when `back`), wrapping round the list, as
    /// Ctrl+Tab steps; `None` when no other page shows.
    pub fn cycle(&self, open: usize, back: bool) -> Option<usize> {
        let n = self.page_count();
        (1..n)
            .map(|d| {
                if back {
                    (open + n - d) % n
                } else {
                    (open + d) % n
                }
            })
            .find(|&k| self.shows(Pick::Page(k)))
    }
}

fn pick_of(row: &Row) -> Option<Pick> {
    match row {
        Row::Heading(_) => None,
        Row::Page(k) => Some(Pick::Page(*k)),
        Row::Link(k) => Some(Pick::Link(*k)),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub frame: Rect,
    pub inner: Rect,
    /// One rect per row, as wide as the inside, moved up by `top`: rows
    /// scrolled out reach past the inside.
    pub rows: Vec<Rect>,
    /// Along the inside's right edge, the look's scrollbar width, when
    /// the rows overflow the inside.
    pub scrollbar: Option<Rect>,
    pub total: i32,
    pub top: i32,
    pub thumb_min: i32,
    /// A row's height: the look's list row ([`ControlMetrics::list_row`]).
    pub row_h: i32,
}

pub fn layout(list: &PageList, frame: Rect, cm: &ControlMetrics) -> Layout {
    let mut inner = frame.inset(FRAME);
    let mut y = 0;
    let mut tops = Vec::with_capacity(list.rows.len());
    for (i, row) in list.rows.iter().enumerate() {
        if !list.shown(i) {
            tops.push((y, 0));
            continue;
        }
        if y > 0 && matches!(row, Row::Heading(_)) {
            y += HEADING_GAP;
        }
        tops.push((y, cm.list_row));
        y += cm.list_row;
    }
    let total = y;
    let scrollbar = (total > inner.height).then(|| {
        inner.width -= cm.scroll;
        Rect::new(inner.right(), inner.y, cm.scroll, inner.height)
    });
    let top = held(list.top, inner.height, total);
    let rows = tops
        .into_iter()
        .map(|(t, h)| Rect::new(inner.x, inner.y + t - top, inner.width, h))
        .collect();
    Layout {
        frame,
        inner,
        rows,
        scrollbar,
        total,
        top,
        thumb_min: cm.thumb_min,
        row_h: cm.list_row,
    }
}

pub fn bar_parts(lay: &Layout) -> Option<ScrollParts> {
    let sb = lay.scrollbar?;
    let (visible, total) = (lay.inner.height as usize, lay.total as usize);
    Some(scrollbar_parts(
        sb,
        1,
        lay.top as usize,
        visible,
        total,
        false,
        lay.thumb_min,
    ))
}

pub fn hit_bar(lay: &Layout, x: i32, y: i32) -> Option<BarHit> {
    if !lay.scrollbar?.contains(x, y) {
        return None;
    }
    Some(bar_hit(&bar_parts(lay)?, x, y, false))
}

/// The shown page or link whose row is under (`x`, `y`): `None` on a heading,
/// in a gap, off the rows or on a row scrolled out of the inside.
pub fn hit(list: &PageList, lay: &Layout, x: i32, y: i32) -> Option<Pick> {
    if !lay.inner.contains(x, y) {
        return None;
    }
    let i = (0..lay.rows.len()).find(|&i| list.shown(i) && lay.rows[i].contains(x, y))?;
    pick_of(list.rows.get(i)?)
}

/// Draw the list, `strip` naming the pages and the open one, and its
/// scrollbar when the rows overflow. Rows are clipped to the inside.
#[expect(clippy::too_many_arguments)]
pub fn draw(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    list: &PageList,
    strip: &TabStrip,
    lay: &Layout,
    cues: bool,
    px: u32,
) {
    let Paint { cs, s, .. } = *p;
    let inks = page::inks(p);
    let frame = lay.frame.scaled(s);
    if inks.is_none() {
        c.fill_rect(frame, cs.window);
        draw_field_frame(c, p, frame, cs.window);
    }
    if let Some(sb) = lay.scrollbar {
        let (visible, total) = (lay.inner.height as usize, lay.total as usize);
        let top = lay.top as usize;
        draw_scrollbar(c, p, sb.scaled(s), top, visible, total, list.bars.lit());
    }
    let inner = lay.inner.scaled(s);
    let current = list.current(strip.open);
    c.with_clip(inner, |c| {
        for (i, (row, r)) in list.rows.iter().zip(&lay.rows).enumerate() {
            let r = r.scaled(s);
            if !list.shown(i) || r.intersect(&inner).is_empty() {
                continue;
            }
            if let Row::Heading(h) = row {
                let tr = Rect::new(r.x + HEADING_X * s, r.y, r.width - HEADING_X * s, r.height);
                match inks {
                    Some(inks) => {
                        let ink = page::pane_label_ink(&inks);
                        text.draw(c, tr, h, false, ink, Align::Left, px)
                    }
                    None => text.draw(c, tr, h, true, group_label_ink(p), Align::Left, px),
                }
                continue;
            }
            let Some((label, enabled)) = row_text(list, strip, row) else {
                continue;
            };
            let selected = pick_of(row) == Some(current);
            let row = Shown {
                label: &label,
                enabled,
                selected,
                hot: list.hot.is_some() && pick_of(row) == list.hot,
            };
            draw_item_row(c, text, p, row, r, &inner, strip.focused, cues, px);
        }
        if list.shows_none() {
            // A greyed row's ink, so the note reads as the list's own dimmed text in every look.
            let ink = inks.map_or(cs.gray_text, |k| {
                page::link_ink(&k, true, false, false, cs.gray_text)
            });
            for (r, line) in no_match_lines(text, lay, s, px) {
                (text.pinned(line.lang)).draw(
                    c,
                    r.scaled(s),
                    &line.text,
                    false,
                    ink,
                    Align::Left,
                    px,
                );
            }
        }
    });
}

/// The note an empty filtered list shows in place of its rows, a line per row from the top,
/// wrapped to the inside's width; rects at 1x.
fn no_match_lines(text: &TextRenderer, lay: &Layout, s: i32, px: u32) -> Vec<(Rect, Cut<'static>)> {
    let inner = lay.inner;
    let w = inner.width - 2 * HEADING_X;
    let lines = crate::text::wrap(text, &tr!("pagelist-no-match"), w * s, px);
    (lines.into_iter().enumerate())
        .map(|(n, line)| {
            let y = inner.y + n as i32 * lay.row_h;
            (Rect::new(inner.x + HEADING_X, y, w, lay.row_h), line)
        })
        .collect()
}

/// The narrowest list, in px at 1x, whose rows hold their text beside the scrollbar for `text`
/// at `px`, drawn at scale 1 or 2. The selected row's highlight may clip at the scrollbar.
pub fn fit_width(
    list: &PageList,
    strip: &TabStrip,
    text: &TextRenderer,
    px: u32,
    cm: &ControlMetrics,
) -> i32 {
    let wide = |s: &str, bold: bool| {
        [1, 2]
            .map(|k: u32| (text.measure(s, bold, k * px) + k as i32 - 1) / k as i32)
            .into_iter()
            .max()
            .unwrap_or(0)
    };
    let rows = list.rows.iter().filter_map(|row| match row {
        Row::Heading(h) => Some(HEADING_X + wide(h, true)),
        _ => row_text(list, strip, row).map(|(l, _)| PAGE_X + wide(&l, false)),
    });
    rows.max().unwrap_or(0) + 2 * FRAME + cm.scroll
}

/// A page or link row's text and whether it is live; `None` for a heading.
fn row_text(list: &PageList, strip: &TabStrip, row: &Row) -> Option<(String, bool)> {
    match row {
        Row::Heading(_) => None,
        Row::Page(k) => Some((strip.labels.get(*k)?.clone(), true)),
        Row::Link(k) => list
            .links
            .get(*k)
            .map(|l| (format!("{}...", l.label), l.enabled)),
    }
}

/// A page or link row as drawn: its text, whether it is live, open and under the pointer.
struct Shown<'a> {
    label: &'a str,
    enabled: bool,
    selected: bool,
    hot: bool,
}

/// A page or link row. Under a look with page inks the rows are task links: the open page stands
/// in the look's item box, darker while the list has the keyboard (on a deep pane it wears a
/// bullet, ringed while the list has the keyboard), and the others underline under the pointer.
#[expect(clippy::too_many_arguments)]
fn draw_item_row(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    row: Shown,
    r: Rect,
    inner: &Rect,
    focused: bool,
    cues: bool,
    px: u32,
) {
    let Paint { cs, s, .. } = *p;
    let Shown {
        label,
        enabled,
        selected,
        hot,
    } = row;
    let tx = r.x + PAGE_X * s;
    let tr = Rect::new(tx, r.y, r.right() - tx, r.height);
    if let Some(inks) = page::inks(p) {
        let hot = hot && enabled && !selected;
        let ink = page::link_ink(&inks, true, enabled, hot, cs.gray_text);
        if selected && inks.pane_text.is_some() {
            page::draw_bullet(c, s, Rect::new(r.x, r.y, PAGE_X * s, r.height), ink);
            page::draw_link(c, text, s, tr, label, ink, false, px);
            if focused && cues {
                let w = text.measure(label, false, px);
                let ring = Rect::new(tx - s, r.y, w + 2 * s, r.height).intersect(inner);
                draw_focus_ring(c, p, ring, ink);
            }
            return;
        }
        let mark = Mark {
            selected: true,
            lead: focused,
            ..Mark::default()
        };
        let row = Rect::new(r.x + s, r.y, r.width - 2 * s, r.height);
        // A look that boxes no items marks the selected page with the highlight below.
        if !selected || item::draw_item(c, p, row, mark) {
            page::draw_link(c, text, s, tr, label, ink, hot, px);
            return;
        }
    }
    if !selected {
        let ink = if enabled {
            cs.button_text
        } else {
            cs.gray_text
        };
        text.draw(c, tr, label, false, ink, Align::Left, px);
        return;
    }
    // A look that boxes its items boxes the selected row 1 px in, darker while the list has the
    // focus; the text stays as it is.
    let mark = Mark {
        selected: true,
        lead: focused,
        ..Mark::default()
    };
    let row = Rect::new(r.x + s, r.y, r.width - 2 * s, r.height);
    if item::draw_item(c, p, row, mark) {
        text.draw(c, tr, label, false, cs.button_text, Align::Left, px);
        return;
    }
    let tw = text.measure(label, false, px);
    let pad = HIGHLIGHT_PAD * s;
    let hl = Rect::new(tx - pad, r.y, tw + 2 * pad, r.height).intersect(inner);
    c.fill_rect(hl, cs.hilight);
    text.draw(c, tr, label, false, cs.hilight_text, Align::Left, px);
    if focused && cues {
        draw_focus_ring(c, p, hl, cs.hilight_text);
    }
}

/// The list's items, by page and by link number; `None` for a hidden row.
pub struct Nodes {
    pub pages: Vec<Option<NodeId>>,
    pub links: Vec<Option<NodeId>>,
}

/// The list's `access` part: shown headings as headings, pages and links as list items, the
/// current one selected. An item keeps its whole row, so a reader can scroll one in from outside.
pub fn access(
    list: &PageList,
    strip: &TabStrip,
    lay: &Layout,
    tree: &mut Tree,
    parent: NodeId,
    key: impl std::hash::Hash,
) -> Nodes {
    let mut list_node = access::node(Role::List, lay.inner);
    list_node.set_label(tr!("pagelist-pages"));
    list_node.set_size_of_set(list.picks().count());
    let id = tree.push(parent, key, list_node);
    let current = list.current(strip.open);
    let mut nodes = Nodes {
        pages: vec![None; list.page_count()],
        links: vec![None; list.links.len()],
    };
    let mut place_in_set = 0;
    for (i, (row, r)) in list.rows.iter().zip(&lay.rows).enumerate() {
        if !list.shown(i) {
            continue;
        }
        let shown = r.intersect(&lay.inner);
        let place = |n: &mut accesskit::Node| {
            if shown.is_empty() {
                n.clear_bounds();
            } else {
                n.set_bounds(access::bounds(shown));
            }
        };
        match row {
            Row::Heading(h) => {
                let mut n = access::heading(*r, h);
                place(&mut n);
                tree.push(id, i, n);
            }
            Row::Page(_) | Row::Link(_) => {
                let (mut label, enabled) = row_text(list, strip, row).unwrap_or_default();
                if let Row::Link(k) = row
                    && let Some(l) = list.links.get(*k)
                {
                    label = format!("{}...", l.name);
                }
                let mut n = access::node(Role::ListItem, *r);
                n.set_bounds(access::row_bounds(lay.inner, *r));
                n.set_label(label);
                n.set_selected(pick_of(row) == Some(current));
                n.set_position_in_set(place_in_set);
                place_in_set += 1;
                access::focusable(&mut n, enabled);
                let node = Some(tree.push(id, i, n));
                let slot = match row {
                    Row::Link(k) => nodes.links.get_mut(*k),
                    Row::Page(k) => nodes.pages.get_mut(*k),
                    Row::Heading(_) => None,
                };
                if let Some(slot) = slot {
                    *slot = node;
                }
            }
        }
    }
    // A polite live region under a steady id: a reader speaks the note when the list empties,
    // not again on each keystroke that keeps it empty.
    if list.shows_none() {
        let mut n = access::static_text(lay.inner, &tr!("pagelist-no-match"), true);
        n.set_live(accesskit::Live::Polite);
        tree.push(id, "no-match", n);
    }
    nodes
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::access::ROOT;
    use crate::controls::scrollbar::{REPEAT_AFTER, REPEAT_EVERY};
    use crate::interface::Interface;
    use crate::interfaces::theme_for;
    use crate::theme::{Color, FontConfig, Theme};
    use std::time::Duration;

    const GROUPS: &[(&str, &[Item])] = &[
        ("Look", &[Item::Page("Night Light"), Item::Page("Effects")]),
        ("Input", &[Item::Page("Mouse")]),
    ];
    const FRAME: Rect = Rect::new(6, 8, 140, 120);

    fn page_nodes(n: Nodes) -> Vec<NodeId> {
        n.pages
            .into_iter()
            .map(|p| p.expect("every page has a node"))
            .collect()
    }

    fn strip(open: usize, focused: bool) -> TabStrip {
        let mut t = TabStrip::new(&["Night Light", "Effects", "Mouse"], open);
        t.focused = focused;
        t
    }

    #[test]
    fn headings_sit_over_their_pages_with_a_gap_before_each_after_the_first() {
        let list = PageList::new(GROUPS);
        assert_eq!(
            list.rows,
            vec![
                Row::Heading("Look".into()),
                Row::Page(0),
                Row::Page(1),
                Row::Heading("Input".into()),
                Row::Page(2),
            ]
        );
        assert_eq!(list.page_count(), 3);
        let lay = layout(&list, FRAME, &ControlMetrics::CLASSIC);
        assert_eq!(lay.inner, Rect::new(8, 10, 136, 116));
        assert_eq!(
            lay.rows,
            vec![
                Rect::new(8, 10, 136, 17),
                Rect::new(8, 27, 136, 17),
                Rect::new(8, 44, 136, 17),
                Rect::new(8, 65, 136, 17),
                Rect::new(8, 82, 136, 17),
            ]
        );
        assert_eq!(hit(&list, &lay, 30, 50), Some(Pick::Page(1)));
        assert_eq!(hit(&list, &lay, 30, 90), Some(Pick::Page(2)));
        assert_eq!(hit(&list, &lay, 30, 15), None, "a heading is no page");
        assert_eq!(hit(&list, &lay, 30, 62), None, "the gap before a heading");
        assert_eq!(hit(&list, &lay, 30, 110), None, "under the last row");
        assert_eq!(hit(&list, &lay, 150, 50), None, "right of the list");
    }

    /// In each look: the look's list frame round a window-coloured inside,
    /// the heading in the look's group label ink, a closed page's name in
    /// button text, and the open page's name on the scheme's highlight
    /// from 2 px before its text to 2 px past it, 17 rows tall.
    #[test]
    fn the_open_page_draws_on_the_highlight_in_classic_and_blue() {
        let text = TextRenderer::load(&FontConfig::default());
        let list = PageList::new(GROUPS);
        let lay = layout(&list, FRAME, &ControlMetrics::CLASSIC);
        for i in [Interface::Classic, Interface::Blue] {
            let theme = theme_for(i);
            let (p, cs, px) = (theme.paint(), &theme.colors, theme.fonts.size_px);
            let mut c = Canvas::new(160, 140);
            c.fill_rect(c.bounds(), cs.button_face);
            let mut bare = c.clone();
            draw(&mut c, &text, &p, &list, &strip(1, false), &lay, false, px);
            bare.fill_rect(FRAME, cs.window);
            draw_field_frame(&mut bare, &p, FRAME, cs.window);
            for y in FRAME.y..FRAME.bottom() {
                for x in FRAME.x..FRAME.right() {
                    if !lay.inner.contains(x, y) {
                        assert_eq!(
                            c.get(x, y),
                            bare.get(x, y),
                            "{i:?}: ({x}, {y}) is the frame"
                        );
                    }
                }
            }
            let tw = text.measure("Effects", false, px);
            assert_eq!(
                c.get(20, 46),
                cs.hilight.argb(),
                "{i:?}: the highlight's left column"
            );
            assert_eq!(
                c.get(23 + tw, 60),
                cs.hilight.argb(),
                "{i:?}: its bottom-right pixel"
            );
            assert_eq!(c.get(19, 46), cs.window.argb(), "{i:?}: window left of it");
            assert_eq!(
                c.get(24 + tw, 46),
                cs.window.argb(),
                "{i:?}: window right of it"
            );
            assert_eq!(c.get(20, 61), cs.window.argb(), "{i:?}: 17 rows tall");
            assert_eq!(
                c.get(21, 30),
                cs.window.argb(),
                "{i:?}: a closed page has none"
            );
            let inks = |r: Rect, col: Color| {
                (r.y..r.bottom()).any(|y| (r.x..r.right()).any(|x| c.get(x, y) == col.argb()))
            };
            assert!(
                inks(Rect::new(12, 10, 60, 17), group_label_ink(&p)),
                "{i:?}: the heading"
            );
            assert!(
                inks(Rect::new(22, 27, 60, 17), cs.button_text),
                "{i:?}: a closed page"
            );
            assert!(
                inks(Rect::new(22, 44, tw, 17), cs.hilight_text),
                "{i:?}: the open page"
            );
        }
    }

    /// The dotted ring runs round the highlight only while the list has
    /// the focus and the keyboard cues are out.
    /// Under Glass the open page's row stands in the selected item box,
    /// 1 px in from the list's sides, darker while the list has the
    /// focus, its name staying black.
    #[test]
    fn a_glass_open_page_stands_in_the_item_box_on_the_pane() {
        let text = TextRenderer::load(&FontConfig::default());
        let list = PageList::new(GROUPS);
        let lay = layout(&list, FRAME, &ControlMetrics::CLASSIC);
        let theme = theme_for(Interface::Glass);
        let (p, cs, px) = (theme.paint(), &theme.colors, theme.fonts.size_px);
        let row = list
            .rows
            .iter()
            .zip(&lay.rows)
            .find_map(|(r, at)| matches!(r, Row::Page(1)).then_some(*at))
            .expect("page 1 has a row");
        for (focused, outline) in [(false, 0xFF81_A5DC), (true, 0xFF7A_9BCD)] {
            let mut c = Canvas::new(160, 140);
            c.fill_rect(c.bounds(), cs.button_face);
            draw(
                &mut c,
                &text,
                &p,
                &list,
                &strip(1, focused),
                &lay,
                false,
                px,
            );
            let x = row.x + 40;
            assert_eq!(c.get(x, row.y), outline, "focused {focused}: the outline");
            assert_eq!(
                c.get(lay.inner.x, row.y + 8),
                cs.button_face.argb(),
                "the ground shows 1 px in"
            );
            let task = page::inks(&p).unwrap().task.argb();
            let named =
                (row.y..row.bottom()).any(|y| (row.x..row.right()).any(|x| c.get(x, y) == task));
            assert!(named, "focused {focused}: the name in the task ink");
        }
    }

    #[test]
    fn under_glass_high_contrast_the_open_page_fills_with_the_highlight() {
        use crate::glass::contrast::Contrast;
        let text = TextRenderer::load(&FontConfig::default());
        let list = PageList::new(GROUPS);
        let lay = layout(&list, FRAME, &ControlMetrics::CLASSIC);
        let row = list
            .rows
            .iter()
            .zip(&lay.rows)
            .find_map(|(r, at)| matches!(r, Row::Page(1)).then_some(*at))
            .expect("page 1 has a row");
        for c in Contrast::ALL {
            let glass = crate::glass::Settings {
                contrast: Some(c),
                ..Default::default()
            };
            let theme =
                crate::interfaces::theme_with(Interface::Glass, Default::default(), false, &glass);
            let (p, cs, px) = (theme.paint(), &theme.colors, theme.fonts.size_px);
            let mut canvas = Canvas::new(160, 140);
            canvas.fill_rect(canvas.bounds(), cs.button_face);
            draw(
                &mut canvas,
                &text,
                &p,
                &list,
                &strip(1, false),
                &lay,
                false,
                px,
            );
            let lit = (row.y..row.bottom())
                .any(|y| (row.x..row.right()).any(|x| canvas.get(x, y) == cs.hilight.argb()));
            assert!(lit, "{}: the open page is the highlight", c.name());
        }
    }

    #[test]
    fn the_focused_list_rings_the_open_page() {
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let (p, cs, px) = (theme.paint(), &theme.colors, theme.fonts.size_px);
        let list = PageList::new(GROUPS);
        let lay = layout(&list, FRAME, &ControlMetrics::CLASSIC);
        for (focused, cues, ringed) in [
            (true, true, true),
            (true, false, false),
            (false, true, false),
        ] {
            let mut c = Canvas::new(160, 140);
            c.fill_rect(c.bounds(), cs.button_face);
            draw(&mut c, &text, &p, &list, &strip(1, focused), &lay, cues, px);
            let dots = (44..61)
                .filter(|&y| c.get(20, y) == cs.hilight_text.argb())
                .count();
            assert_eq!(dots > 0, ringed, "focused {focused}, cues {cues}");
        }
    }

    /// A list of the rows in order: headings, then pages as
    /// list items named by their labels, the open one selected.
    #[test]
    fn the_list_is_a_list_of_pages_under_headings() {
        let list = PageList::new(GROUPS);
        let lay = layout(&list, FRAME, &ControlMetrics::CLASSIC);
        let mut tree = Tree::window("T", (160, 140));
        let items = page_nodes(access(
            &list,
            &strip(1, false),
            &lay,
            &mut tree,
            ROOT,
            "pages",
        ));
        assert_eq!(items.len(), 3);
        let effects = tree.find(Role::ListItem, "Effects").unwrap();
        assert_eq!(items[1], effects);
        assert_eq!(tree.get(effects).unwrap().is_selected(), Some(true));
        assert_eq!(tree.get(items[0]).unwrap().is_selected(), Some(false));
        let (node, _) = tree.nodes().find(|(_, n)| n.role() == Role::List).unwrap();
        let kids = tree.get(node).unwrap().children().to_vec();
        assert_eq!(kids.len(), 5, "two headings and three pages, in order");
        let heading = tree.get(kids[3]).unwrap();
        assert_eq!(
            (heading.role(), heading.label()),
            (Role::Heading, Some("Input"))
        );
        assert_eq!(kids[4], items[2]);
        assert_eq!(tree.get(node).unwrap().label(), Some("Pages"));
        let sets: Vec<_> = items
            .iter()
            .map(|&i| crate::access::heard_place(&tree, i))
            .collect();
        assert_eq!(
            sets,
            vec![(Some(1), Some(3)), (Some(2), Some(3)), (Some(3), Some(3))]
        );
    }

    #[test]
    fn a_heading_reads_its_ampersand_as_drawn() {
        let list = PageList::new(&[("Display & Sound", &[Item::Page("Mouse")])]);
        let lay = layout(&list, FRAME, &ControlMetrics::CLASSIC);
        let mut tree = Tree::window("T", (160, 140));
        let strip = TabStrip::new(&["Mouse"], 0);
        access(&list, &strip, &lay, &mut tree, ROOT, "pages");
        let heading = tree.nodes().find(|(_, n)| n.role() == Role::Heading);
        assert_eq!(heading.unwrap().1.label(), Some("Display & Sound"));
    }

    const SHORT: Rect = Rect::new(6, 8, 140, 60);

    #[test]
    fn rows_that_overflow_scroll_under_a_scrollbar() {
        let mut list = PageList::new(GROUPS);
        let cm = ControlMetrics::CLASSIC;
        let lay = layout(&list, SHORT, &cm);
        assert_eq!(lay.total, 89, "five rows and one heading gap");
        assert_eq!(lay.scrollbar, Some(Rect::new(128, 10, 16, 56)));
        assert_eq!(lay.inner, Rect::new(8, 10, 120, 56), "less the bar");
        assert_eq!(lay.rows[4], Rect::new(8, 82, 120, 17));
        assert_eq!(hit(&list, &lay, 30, 82), None, "page 2 is out of view");
        assert_eq!(hit(&list, &lay, 135, 30), None, "the bar is no row");
        assert_eq!(hit_bar(&lay, 135, 12), Some(BarHit::Back));
        assert_eq!(hit_bar(&lay, 135, 60), Some(BarHit::Forward));
        assert_eq!(hit_bar(&lay, 30, 12), None);

        assert!(list.reveal(Pick::Page(2), &lay));
        assert_eq!(list.top, 33);
        let lay = layout(&list, SHORT, &cm);
        assert_eq!(lay.rows[4], Rect::new(8, 49, 120, 17));
        assert_eq!(hit(&list, &lay, 30, 60), Some(Pick::Page(2)));
        assert!(!list.reveal(Pick::Page(2), &lay), "already in view");
        assert!(!list.reveal(Pick::Page(1), &lay), "page 1 is in view too");
        assert!(list.reveal(Pick::Page(0), &lay));
        assert_eq!(list.top, 0);
        // A page below another one comes to the inside's top alone: in
        // 36 px of inside, page 1's row (34 px down the rows) 11 px up.
        let tiny = Rect::new(6, 8, 140, 40);
        list.top = 45;
        let lay = layout(&list, tiny, &cm);
        assert_eq!(lay.rows[2].y, -1);
        assert!(list.reveal(Pick::Page(1), &lay));
        assert_eq!(list.top, 34);
        list.top = 17;

        let lay = layout(&list, SHORT, &cm);
        assert!(list.scroll(-100, &lay));
        assert_eq!(list.top, 0);
        let lay = layout(&list, SHORT, &cm);
        assert!(!list.scroll(-17, &lay), "at the top already");
        assert!(list.bar_press(BarHit::Forward, &lay));
        assert_eq!(list.top, 17, "an arrow steps a row");
        let lay = layout(&list, SHORT, &cm);
        assert!(list.bar_press(BarHit::PageForward, &lay));
        assert_eq!(list.top, 33, "the track a page, held to the end");

        let mut tall = PageList::new(GROUPS);
        let lay = layout(&tall, FRAME, &cm);
        assert_eq!(lay.scrollbar, None);
        assert!(!tall.scroll(17, &lay));
        assert!(!tall.reveal(Pick::Page(2), &lay));
    }

    #[test]
    fn the_thumb_drags_the_rows() {
        let mut list = PageList::new(GROUPS);
        let lay = layout(&list, SHORT, &ControlMetrics::CLASSIC);
        let parts = bar_parts(&lay).expect("a bar");
        let thumb = parts.thumb.expect("a thumb");
        assert_eq!(thumb, Rect::new(128, 26, 16, 15));
        let grab = hit_bar(&lay, 135, thumb.y + 3).unwrap();
        assert_eq!(grab, BarHit::Thumb(3));
        assert!(!list.bar_press(grab, &lay), "the press moves nothing");
        assert_eq!(list.bar_drag(135, thumb.y + 3 + 100, &lay), Some(true));
        assert_eq!(list.top, 33, "dragged past the end");
        list.drag.release();
        assert_eq!(list.bar_drag(135, thumb.y, &lay), None, "let go");
    }

    #[test]
    fn the_bar_lights_the_part_under_the_pointer_and_presses_the_held_one() {
        let mut list = PageList::new(GROUPS);
        let lay = layout(&list, SHORT, &ControlMetrics::CLASSIC);
        assert!(list.bar_hover(Some(BarHit::Forward)));
        assert_eq!(
            list.bars.lit(),
            Some((ScrollHit::Forward, Interaction::Hot))
        );
        list.bar_press(BarHit::Forward, &lay);
        assert_eq!(
            list.bars.lit(),
            Some((ScrollHit::Forward, Interaction::Pressed))
        );
        assert!(list.bar_hover(None), "dragged off: at rest");
        assert_eq!(list.bars.lit(), None);
        assert!(list.bar_hover(Some(BarHit::Forward)), "back on: pressed");
        assert!(list.bar_release());
        assert_eq!(
            list.bars.lit(),
            Some((ScrollHit::Forward, Interaction::Hot))
        );
        assert!(list.bar_leave());
        assert_eq!(list.bars.lit(), None);
        let thumb = bar_parts(&lay).unwrap().thumb.unwrap();
        list.bar_press(BarHit::Thumb(thumb.y + 3), &lay);
        list.bar_hover(None);
        assert_eq!(
            list.bars.lit(),
            Some((ScrollHit::Thumb, Interaction::Pressed))
        );
    }

    #[test]
    fn a_held_arrow_repeats_after_a_pause_while_the_pointer_is_on_it() {
        let cm = ControlMetrics::CLASSIC;
        let mut list = PageList::new(GROUPS);
        let lay = layout(&list, SHORT, &cm);
        let t0 = Instant::now();
        assert!(list.bar_press(BarHit::Forward, &lay));
        assert_eq!(list.top, 17, "the press steps once");
        assert!(list.repeating());
        let lay = layout(&list, SHORT, &cm);
        assert!(!list.bar_tick(t0, &lay), "the first tick sets the pause");
        assert!(!list.bar_tick(t0 + REPEAT_AFTER - Duration::from_millis(1), &lay));
        assert!(list.bar_tick(t0 + REPEAT_AFTER, &lay), "then it steps");
        assert_eq!(list.top, 33, "a row, held to the end");
        let lay = layout(&list, SHORT, &cm);
        let t1 = t0 + REPEAT_AFTER;
        list.bar_release();
        assert!(!list.repeating(), "the release stops it");
        assert!(!list.bar_tick(t1 + REPEAT_EVERY, &lay));

        list.bar_press(BarHit::Back, &lay);
        assert_eq!(list.top, 16);
        let lay = layout(&list, SHORT, &cm);
        list.bar_tick(t0, &lay);
        list.bar_hover(None);
        assert!(!list.bar_tick(t0 + REPEAT_AFTER, &lay), "off the arrow");
        assert_eq!(list.top, 16);
        list.bar_hover(Some(BarHit::Back));
        assert!(list.bar_tick(t0 + REPEAT_AFTER + REPEAT_EVERY, &lay));
        assert_eq!(list.top, 0, "back on it, it steps again");

        let lay = layout(&list, SHORT, &cm);
        list.bar_release();
        list.bar_press(BarHit::PageForward, &lay);
        assert!(!list.repeating());
    }

    /// In Blue the list hands its lit part to the look's scrollbar: the
    /// held down arrow draws exactly as `look::widgets::draw_scrollbar`
    /// draws it pressed, which differs from its rest.
    #[test]
    fn the_lit_part_draws_in_the_looks_scrollbar() {
        let text = TextRenderer::load(&FontConfig::default());
        let theme = theme_for(Interface::Blue);
        let (p, px) = (theme.paint(), theme.fonts.size_px);
        let mut list = PageList::new(GROUPS);
        let cm = theme.look.controls_at_100();
        let lay = layout(&list, SHORT, &cm);
        list.bar_press(BarHit::Forward, &lay);
        let lay = layout(&list, SHORT, &cm);
        let sb = lay.scrollbar.unwrap();
        let draw_list = |list: &PageList| {
            let mut c = Canvas::new(160, 80);
            draw(&mut c, &text, &p, list, &strip(0, false), &lay, false, px);
            c
        };
        let bar = |lit| {
            let mut c = Canvas::new(160, 80);
            let (top, total) = (lay.top as usize, lay.total as usize);
            draw_scrollbar(&mut c, &p, sb, top, lay.inner.height as usize, total, lit);
            c
        };
        let pressed = bar(Some((ScrollHit::Forward, Interaction::Pressed)));
        let rest = bar(None);
        let got = draw_list(&list);
        let pixels = |c: &Canvas| -> Vec<u32> {
            (sb.y..sb.bottom())
                .flat_map(|y| (sb.x..sb.right()).map(move |x| (x, y)))
                .map(|(x, y)| c.get(x, y))
                .collect()
        };
        assert_eq!(pixels(&got), pixels(&pressed), "the pressed arrow");
        assert_ne!(pixels(&got), pixels(&rest), "pressed is not at rest");
        list.bar_release();
        list.bar_leave();
        assert_eq!(pixels(&draw_list(&list)), pixels(&rest), "let go and left");
    }

    /// The overflowing list in Classic: the look's scrollbar for 56 of
    /// 89 px fills the strip right of the rows, the frame stays the
    /// frame, and a row scrolled half out draws only its part inside.
    #[test]
    fn an_overflowing_list_draws_its_scrollbar_and_clips_its_rows() {
        let text = TextRenderer::load(&FontConfig::default());
        let theme = theme_for(Interface::Classic);
        let (p, cs, px) = (theme.paint(), &theme.colors, theme.fonts.size_px);
        let mut list = PageList::new(GROUPS);
        list.top = 8;
        let lay = layout(&list, SHORT, &ControlMetrics::CLASSIC);
        let mut c = Canvas::new(160, 80);
        c.fill_rect(c.bounds(), cs.button_face);
        let mut bare = c.clone();
        draw(&mut c, &text, &p, &list, &strip(0, false), &lay, false, px);
        bare.fill_rect(SHORT, cs.window);
        draw_field_frame(&mut bare, &p, SHORT, cs.window);
        let sb = lay.scrollbar.unwrap();
        crate::classic::widgets::draw_scrollbar(&mut bare, &p, sb, 8, 56, 89);
        for y in SHORT.y..SHORT.bottom() {
            for x in SHORT.x..SHORT.right() {
                if !lay.inner.contains(x, y) {
                    assert_eq!(c.get(x, y), bare.get(x, y), "({x}, {y})");
                }
            }
        }
        // "Night Light" (page 0) is 9 px under the inside's top: its
        // highlight starts there, and nothing of the heading's 8 px left
        // above it spills onto the frame (checked above).
        assert_eq!(lay.rows[1].y, 19);
        assert_eq!(c.get(20, 19), cs.hilight.argb(), "the open page's row");
        assert_eq!(c.get(20, 18), cs.window.argb(), "above it, the heading");
    }

    /// A heading scrolled out of the list has no bounds; a page keeps its whole row, and one cut
    /// by the list's edge is revealed by its page number.
    #[test]
    fn a_page_scrolled_out_keeps_its_row_and_is_revealed_by_its_number() {
        let mut list = PageList::new(GROUPS);
        list.top = 25;
        let lay = layout(&list, SHORT, &ControlMetrics::CLASSIC);
        let mut tree = Tree::window("T", (160, 140));
        let items = page_nodes(access(
            &list,
            &strip(0, false),
            &lay,
            &mut tree,
            ROOT,
            "pages",
        ));
        let bounds = |t: &Tree, id| t.get(id).unwrap().bounds();
        assert_eq!(
            bounds(&tree, items[0]),
            Some(access::bounds(Rect::new(8, 2, 120, 17))),
            "the cut first page's whole row"
        );
        assert_eq!(
            bounds(&tree, items[1]),
            Some(access::bounds(Rect::new(8, 19, 120, 17)))
        );
        let (node, _) = tree.nodes().find(|(_, n)| n.role() == Role::List).unwrap();
        let heading = tree.get(node).unwrap().children()[0];
        assert_eq!(
            bounds(&tree, heading),
            None,
            "the first heading is out of view"
        );
        let first = items[0];
        let mut p = crate::access::Published::default();
        p.update(tree);
        assert_eq!(p.reveal(items[1]), None);
        assert_eq!(p.reveal(first).map(|r| r.row), Some(0));
        assert!(list.reveal(Pick::Page(0), &lay));
        assert_eq!(list.top, 0, "the page comes in with its heading");
        let mut tree = Tree::window("T", (160, 140));
        let items = page_nodes(access(
            &list,
            &strip(0, false),
            &lay,
            &mut tree,
            ROOT,
            "pages",
        ));
        assert_eq!(
            tree.get(items[2]).unwrap().position_in_set(),
            Some(2),
            "out of view or not, every page is listed"
        );
    }

    const LINK_GROUPS: &[(&str, &[Item])] = &[
        ("Look", &[Item::Page("Night Light"), Item::Page("Effects")]),
        (
            "Devices",
            &[
                Item::Link {
                    label: "Bluetooth",
                    name: "Bluetooth Devices",
                },
                Item::Page("Mouse"),
                Item::Link {
                    label: "Printers",
                    name: "Printers",
                },
            ],
        ),
    ];
    const LINK_FRAME: Rect = Rect::new(6, 8, 140, 140);

    #[test]
    fn links_number_down_the_list_like_pages() {
        let list = PageList::new(LINK_GROUPS);
        assert_eq!(
            list.rows,
            vec![
                Row::Heading("Look".into()),
                Row::Page(0),
                Row::Page(1),
                Row::Heading("Devices".into()),
                Row::Link(0),
                Row::Page(2),
                Row::Link(1),
            ]
        );
        assert_eq!(list.page_count(), 3);
        assert_eq!(
            list.links,
            vec![
                Link {
                    label: "Bluetooth".into(),
                    name: "Bluetooth Devices".into(),
                    enabled: true
                },
                Link {
                    label: "Printers".into(),
                    name: "Printers".into(),
                    enabled: true
                },
            ]
        );
        let lay = layout(&list, LINK_FRAME, &ControlMetrics::CLASSIC);
        assert_eq!(lay.rows[4], Rect::new(8, 82, 136, 17));
        assert_eq!(lay.scrollbar, None, "123 px of rows in 136");
        assert_eq!(hit(&list, &lay, 30, 90), Some(Pick::Link(0)));
        assert_eq!(hit(&list, &lay, 30, 100), Some(Pick::Page(2)));
        assert_eq!(hit(&list, &lay, 30, 70), None, "the Devices heading");
        assert_eq!(list.item(2), Some(Pick::Link(0)));
        assert_eq!(list.item(5), None);
    }

    #[test]
    fn the_keys_step_over_pages_and_live_links() {
        use form::Key;
        let mut list = PageList::new(LINK_GROUPS);
        list.set_link_enabled(1, false);
        assert_eq!(
            list.target(1, &Key::Down),
            Some(Pick::Link(0)),
            "onto a link"
        );
        list.cursor = Some(0);
        assert_eq!(list.current(1), Pick::Link(0));
        assert_eq!(list.target(1, &Key::Down), Some(Pick::Page(2)));
        assert_eq!(list.target(1, &Key::Up), Some(Pick::Page(1)));
        list.cursor = None;
        assert_eq!(
            list.target(2, &Key::Down),
            Some(Pick::Page(2)),
            "a greyed link is skipped"
        );
        assert_eq!(list.target(2, &Key::Home), Some(Pick::Page(0)));
        assert_eq!(list.target(0, &Key::End), Some(Pick::Page(2)));
        assert_eq!(
            list.target(0, &Key::Up),
            Some(Pick::Page(0)),
            "stops at the first"
        );
        assert_eq!(list.target(1, &Key::Left), None);
        list.set_link_enabled(1, true);
        assert_eq!(list.target(0, &Key::End), Some(Pick::Link(1)));
        list.cursor = Some(1);
        list.set_link_enabled(1, false);
        assert_eq!(list.cursor, None, "greying the cursor's link lets go of it");
    }

    use crate::pins::fnv;

    /// Rest: page 1 open, list unfocused, Printers greyed. Cursor: the list focused with its
    /// cursor on Bluetooth, cues out.
    #[test]
    fn a_link_row_draws_its_label_and_dots_in_every_look() {
        let mut got = Vec::new();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for s in [1, 2] {
                let theme = theme_for(i).scaled(s);
                let text = TextRenderer::load(&theme.fonts);
                let (p, cs, px) = (theme.paint(), &theme.colors, theme.fonts.size_px);
                let cm = p.look.controls_at_100().grown(p.text);
                let mut list = PageList::new(LINK_GROUPS);
                list.set_link_enabled(1, false);
                let lay = layout(&list, LINK_FRAME, &cm);
                for state in ["rest", "cursor"] {
                    let focused = state == "cursor";
                    list.cursor = focused.then_some(0);
                    let mut c = Canvas::new(160 * s as u32, 160 * s as u32);
                    c.fill_rect(c.bounds(), cs.button_face);
                    let strip = strip(1, focused);
                    draw(&mut c, &text, &p, &list, &strip, &lay, false, px);
                    got.push((format!("{i:?} {s} {state}"), fnv(&c)));
                    if s != 1 {
                        continue;
                    }
                    let inks = |r: Rect, col: Color| {
                        (r.y..r.bottom())
                            .any(|y| (r.x..r.right()).any(|x| crate::pins::inks(c.get(x, y), col)))
                    };
                    let (r2, r4, r6) = (lay.rows[2], lay.rows[4], lay.rows[6]);
                    if !focused {
                        let tx = r4.x + PAGE_X;
                        let (bare, dots) = (
                            text.measure("Bluetooth", false, px),
                            text.measure("Bluetooth...", false, px),
                        );
                        let after = Rect::new(tx + bare, r4.y, dots - bare, r4.height);
                        let live = page::inks(&p).map_or(cs.button_text, |k| k.task);
                        assert!(inks(after, live), "{i:?}: the dots");
                        assert!(inks(r6, cs.gray_text), "{i:?}: Printers greys");
                        assert!(!inks(r6, live), "{i:?}: in grey only");
                    } else if i == Interface::Glass {
                        assert_eq!(c.get(r4.x + 40, r4.y), 0xFF7A_9BCD, "the link's box");
                        assert_ne!(c.get(r2.x + 40, r2.y), 0xFF7A_9BCD, "Effects bare");
                    } else {
                        assert_eq!(c.get(r4.x + 12, r4.y + 2), cs.hilight.argb(), "{i:?}");
                        assert_eq!(
                            c.get(r2.x + 12, r2.y + 2),
                            cs.window.argb(),
                            "{i:?}: Effects plain"
                        );
                    }
                }
            }
        }
        crate::pins::check("controls/page_list_links", &got);
    }

    /// Onyx's deep pane: the open page wears a bullet and no box, the labels and links read in
    /// the pane's inks; then the list focused with cues, which rings the open page.
    #[test]
    fn a_deep_pane_bullets_the_open_page_in_its_own_inks() {
        let g = crate::glass::Settings {
            style: crate::glass::Style::Onyx,
            ..Default::default()
        };
        let mut got = Vec::new();
        for mode in crate::glass::Mode::ALL {
            let g = crate::glass::Settings { mode, ..g };
            for s in [1, 2] {
                let base =
                    crate::interfaces::theme_with(Interface::Glass, Default::default(), false, &g);
                let theme = base.scaled(s);
                let text = TextRenderer::load(&theme.fonts);
                let (p, px) = (theme.paint(), theme.fonts.size_px);
                let inks = page::inks(&p).expect("Onyx has page inks");
                let pane = inks.pane_text.expect("Onyx's pane has inks of its own");
                let cm = p.look.controls_at_100().grown(p.text);
                let mut list = PageList::new(LINK_GROUPS);
                list.set_link_enabled(1, false);
                let lay = layout(&list, LINK_FRAME, &cm);
                for (state, focused) in [("rest", false), ("focused", true)] {
                    let mut c = Canvas::new(160 * s as u32, 160 * s as u32);
                    c.fill_rect(c.bounds(), inks.pane[0]);
                    draw(
                        &mut c,
                        &text,
                        &p,
                        &list,
                        &strip(1, focused),
                        &lay,
                        focused,
                        px,
                    );
                    got.push((format!("{mode:?} {s} {state}"), fnv(&c)));
                    if s != 1 || focused {
                        continue;
                    }
                    let has = |r: Rect, col: Color| {
                        (r.y..r.bottom())
                            .any(|y| (r.x..r.right()).any(|x| crate::pins::inks(c.get(x, y), col)))
                    };
                    let (r0, r2, r6) = (lay.rows[0], lay.rows[2], lay.rows[6]);
                    let dot = (r2.x + PAGE_X / 2, r2.y + r2.height / 2);
                    assert_eq!(
                        c.get(dot.0, dot.1),
                        inks.task.argb(),
                        "{mode:?}: the bullet"
                    );
                    assert_eq!(
                        c.get(r2.x + 40, r2.y),
                        inks.pane[0].argb(),
                        "{mode:?}: no box"
                    );
                    assert!(
                        has(r0, pane.label),
                        "{mode:?}: the heading in the pane's label ink"
                    );
                    assert!(
                        has(r6, pane.greyed),
                        "{mode:?}: Printers greys in the pane's grey"
                    );
                }
            }
        }
        let theme = crate::interfaces::theme_with(Interface::Glass, Default::default(), false, &g);
        let text = TextRenderer::load(&theme.fonts);
        let (p, px) = (theme.paint(), theme.fonts.size_px);
        let cm = p.look.controls_at_100().grown(p.text);
        let list = PageList::new(LINK_GROUPS);
        let lay = layout(&list, LINK_FRAME, &cm);
        let mut c = Canvas::with_scale(160, 160, 2);
        c.fill_rect(c.bounds(), Color::rgb(0, 0, 0));
        draw(&mut c, &text, &p, &list, &strip(1, false), &lay, false, px);
        let r2 = lay.rows[2];
        let y = 2 * (r2.y + r2.height / 2);
        let at = |x: i32| c.pixels[(y * 320 + x) as usize];
        let lit = (0..2 * (r2.x + PAGE_X))
            .filter(|&x| at(x) >> 8 & 0xFF > 0x80)
            .count();
        assert!(
            lit >= 8,
            "a scale 2 canvas draws the bullet 10 px wide, {lit} lit"
        );
        crate::pins::check("controls/page_list_onyx", &got);
    }

    #[test]
    fn the_list_reads_a_link_as_an_item_named_by_its_name_with_its_dots() {
        let mut list = PageList::new(LINK_GROUPS);
        list.set_link_enabled(1, false);
        let lay = layout(&list, LINK_FRAME, &ControlMetrics::CLASSIC);
        let strip = TabStrip::new(&["Night Light", "Effects", "Mouse"], 1);
        let mut tree = Tree::window("T", (160, 160));
        let nodes = access(&list, &strip, &lay, &mut tree, ROOT, "pages");
        assert_eq!((nodes.pages.len(), nodes.links.len()), (3, 2));
        let bt = tree.find(Role::ListItem, "Bluetooth Devices...").unwrap();
        assert!(
            tree.find(Role::ListItem, "Bluetooth...").is_none(),
            "the name, not the row's text"
        );
        assert_eq!(nodes.links[0], Some(bt));
        assert_eq!(crate::access::heard_place(&tree, bt), (Some(3), Some(5)));
        assert!(tree.get(nodes.links[1].unwrap()).unwrap().is_disabled());
        list.cursor = Some(0);
        let mut tree = Tree::window("T", (160, 160));
        let nodes = access(&list, &strip, &lay, &mut tree, ROOT, "pages");
        assert_eq!(
            tree.get(nodes.links[0].unwrap()).unwrap().is_selected(),
            Some(true)
        );
        assert_eq!(
            tree.get(nodes.pages[1].unwrap()).unwrap().is_selected(),
            Some(false)
        );
    }

    fn only(pages: [bool; 3], links: [bool; 2]) -> Filter {
        Filter {
            pages: pages.to_vec(),
            links: links.to_vec(),
        }
    }

    #[test]
    fn a_filter_hides_rows_and_the_headings_left_empty() {
        let mut list = PageList::new(LINK_GROUPS);
        list.set_filter(Some(&only([false, true, false], [true, false])));
        let shown: Vec<usize> = (0..list.rows.len()).filter(|&i| list.shown(i)).collect();
        assert_eq!(shown, [0, 2, 3, 4]);
        let lay = layout(&list, LINK_FRAME, &ControlMetrics::CLASSIC);
        let ys: Vec<i32> = shown.iter().map(|&i| lay.rows[i].y).collect();
        assert_eq!(
            ys,
            [10, 27, 48, 65],
            "shown rows close up, a gap before the second heading"
        );
        assert_eq!(lay.total, 72);
        assert_eq!(lay.rows[1].height, 0, "a hidden row has no height");
        assert_eq!(hit(&list, &lay, 30, 30), Some(Pick::Page(1)));
        assert_eq!(hit(&list, &lay, 30, 70), Some(Pick::Link(0)));
        assert_eq!(list.item(1), Some(Pick::Link(0)));
        list.set_filter(Some(&only([false, false, true], [false, false])));
        let lay = layout(&list, LINK_FRAME, &ControlMetrics::CLASSIC);
        assert_eq!(
            (lay.rows[3].y, lay.rows[5].y),
            (10, 27),
            "no gap over the first shown heading"
        );
        list.set_filter(None);
        assert!((0..list.rows.len()).all(|i| list.shown(i)));
    }

    #[test]
    fn the_keys_step_over_hidden_rows() {
        use form::Key;
        let mut list = PageList::new(LINK_GROUPS);
        list.set_filter(Some(&only([false, true, false], [true, false])));
        assert_eq!(
            list.target(0, &Key::Down),
            Some(Pick::Page(1)),
            "from a hidden open page"
        );
        assert_eq!(list.target(1, &Key::Down), Some(Pick::Link(0)));
        assert_eq!(list.target(0, &Key::Home), Some(Pick::Page(1)));
        assert_eq!(list.target(0, &Key::End), Some(Pick::Link(0)));
        list.set_filter(Some(&only([false; 3], [false; 2])));
        assert_eq!(list.target(0, &Key::Down), None, "nothing to step to");
        assert_eq!(list.item(0), None);
    }

    #[test]
    fn a_new_filter_scrolls_to_the_top_and_drops_a_hidden_cursor() {
        let mut list = PageList::new(LINK_GROUPS);
        list.top = 33;
        list.cursor = Some(1);
        list.set_filter(Some(&only([true; 3], [true, false])));
        assert_eq!((list.top, list.cursor), (0, None));
        list.cursor = Some(0);
        list.set_filter(Some(&only([true; 3], [true, false])));
        assert_eq!(list.cursor, Some(0), "a shown link keeps it");
    }

    #[test]
    fn cycle_steps_round_the_shown_pages() {
        let mut list = PageList::new(LINK_GROUPS);
        assert_eq!(
            (list.cycle(2, false), list.cycle(0, true)),
            (Some(0), Some(2))
        );
        list.set_filter(Some(&only([true, false, true], [true; 2])));
        assert_eq!(
            (list.cycle(0, false), list.cycle(0, true)),
            (Some(2), Some(2))
        );
        assert_eq!(list.cycle(1, false), Some(2), "from a hidden open page");
        list.set_filter(Some(&only([true, false, false], [true; 2])));
        assert_eq!(list.cycle(0, false), None, "no other page shows");
        assert_eq!(list.filter(), Some(&only([true, false, false], [true; 2])));
    }

    #[test]
    #[should_panic(expected = "one flag per row")]
    fn a_filter_with_the_wrong_count_is_refused() {
        let mut f = only([true; 3], [true; 2]);
        f.pages.pop();
        PageList::new(LINK_GROUPS).set_filter(Some(&f));
    }

    #[test]
    fn a_filter_hiding_every_row_says_nothing_matches() {
        let mut got = Vec::new();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for s in [1, 2] {
                let theme = theme_for(i).scaled(s);
                let text = TextRenderer::load(&theme.fonts);
                let (p, cs, px) = (theme.paint(), &theme.colors, theme.fonts.size_px);
                let cm = p.look.controls_at_100().grown(p.text);
                let mut list = PageList::new(LINK_GROUPS);
                list.set_filter(Some(&only([false; 3], [false; 2])));
                assert!(list.shows_none());
                let lay = layout(&list, LINK_FRAME, &cm);
                assert_eq!((lay.total, lay.scrollbar), (0, None));
                let mut c = Canvas::new(160 * s as u32, 160 * s as u32);
                c.fill_rect(c.bounds(), cs.button_face);
                let strip = TabStrip::new(&["Night Light", "Effects", "Mouse"], 1);
                draw(&mut c, &text, &p, &list, &strip, &lay, false, px);
                got.push((format!("{i:?} {s}"), fnv(&c)));
                if (i, s) != (Interface::Classic, 1) {
                    continue;
                }
                let lines = no_match_lines(&text, &lay, 1, px);
                assert!(!lines.is_empty());
                assert!(
                    lines
                        .iter()
                        .all(|(r, l)| text.pinned(l.lang).measure(&l.text, false, px) <= r.width)
                );
                let first = lines[0].0;
                assert!(
                    (first.y..first.bottom())
                        .any(|y| (first.x..first.right())
                            .any(|x| c.get(x, y) == cs.gray_text.argb())),
                    "the note in grey from the top"
                );
                let mut tree = Tree::window("T", (160, 160));
                let nodes = access(&list, &strip, &lay, &mut tree, ROOT, "pages");
                assert!(nodes.pages.iter().chain(&nodes.links).all(Option::is_none));
                let note = tree
                    .nodes()
                    .find(|(_, n)| n.value() == Some("No items match your search."))
                    .map(|(_, n)| (n.role(), n.live()));
                assert_eq!(
                    note,
                    Some((Role::Label, Some(accesskit::Live::Polite))),
                    "a reader is told the note as it appears"
                );
                assert!(
                    !list.reveal(Pick::Page(1), &lay),
                    "a hidden page is not revealed"
                );
            }
        }
        crate::pins::check("controls/page_list_no_match", &got);
        let mut list = PageList::new(LINK_GROUPS);
        assert!(!list.shows_none(), "no filter");
        list.set_filter(Some(&only([false, true, false], [false; 2])));
        assert!(!list.shows_none());
    }
}
