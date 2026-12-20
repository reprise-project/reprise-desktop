//! A property sheet's tab strip: closed tabs are 18 px tall from the
//! strip's top plus 2, from 2 px in, each as wide as its label plus 13; the
//! open one grows 2 px up and 2 px out each side and runs into the page.
//!
//! Tabs that do not fit between 2 px in from each side of the page wrap onto
//! rows 18 px apart. Rows hold near-equal tab counts (first rows take the
//! spare ones) and share out the width, the first tabs taking the odd pixels.
//! The open tab's row sits next to the page, the others follow above, so the
//! page starts 18 px lower per extra row.
//!
//! While the strip holds focus and the cues are out, a dotted ring (a dot
//! wherever x + y is odd from its top-left) runs 3 px inside the open tab's
//! left, top and right edges, 16 rows tall. Each look inks it its own way
//! ([`crate::look::widgets::draw_tab_focus`]).
//!
//! A [`Mode::Document`] strip holds one row of equal tabs with close boxes, a
//! trailing + with a menu part, and reorders by dragging ([`doc_layout`]).

use crate::access::{self, Tree, accesskit};
use crate::classic::widgets::Arrow;
use crate::look::Paint;
use crate::look::widgets::{
    DocTab, draw_doc_adder, draw_doc_arrow, draw_doc_tab, draw_page, draw_tab, draw_tab_focus,
    glass_tabs,
};
use crate::pointer::Interaction;
use crate::raster::{Canvas, Rect};
use crate::style::{Part, State};
use crate::text::TextRenderer;
use crate::theme::TextUnits;
use accesskit::{NodeId, Role};
use std::cell::Cell;

pub const TAB_H: i32 = 18;
pub const ROW_H: i32 = 18;
const PAD: i32 = 13;

/// A document tab's narrowest and widest slot.
pub const DOC_MIN: i32 = 60;
pub const DOC_MAX: i32 = 180;
/// The page edge under a document strip's tabs, which the open tab runs into.
pub const DOC_LIP: i32 = 2;
const CLOSE: i32 = 13;
/// A document tab's icon at 100% text.
pub const DOC_ICON: i32 = 16;
const ADD_W: i32 = 22;
const MENU_W: i32 = 14;
/// A document strip's scroll arrow button, square.
const ARROW: i32 = 16;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// A property sheet's tabs, wrapping into rows.
    #[default]
    Sheet,
    /// One row of closable tabs and a new-tab button.
    Document,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdderPart {
    Add,
    Menu,
}

/// A document strip's scroll arrow: towards the first tab, or the last.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArrowPart {
    Back,
    Forward,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DocHit {
    Tab(usize),
    Close(usize),
    Add,
    Menu,
    /// A scroll arrow: towards the first tab, or the last.
    Back,
    Forward,
    Empty,
}

/// A tab held by the pointer: `grab` px right of the tab's left edge, the pointer now at `x`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Drag {
    pub tab: usize,
    pub grab: i32,
    pub x: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabStrip {
    pub labels: Vec<String>,
    /// A document tab's icon before its label, by index; a tab past the end wears none.
    pub icons: Vec<Option<Canvas>>,
    pub open: usize,
    pub hot: Option<usize>,
    /// Holds the keyboard focus: Left/Right turn tabs, the open tab wears the ring.
    pub focused: bool,
    pub mode: Mode,
    pub hot_close: Option<usize>,
    pub hot_adder: Option<AdderPart>,
    pub hot_arrow: Option<ArrowPart>,
    /// The close box, adder part or scroll arrow a left press holds down ([`TabStrip::press`]);
    /// it draws pressed while the pointer is on it.
    pub held: Option<DocHit>,
    pub dragging: Option<Drag>,
    /// A document strip's new-tab button has its menu part.
    pub adder_menu: bool,
    /// The first tab a document strip shows. The arrows move it; [`doc_layout`] moves it only as
    /// far as the open tab needs to show whole, and keeps the result.
    first: Cell<usize>,
    /// The open tab, tab count and strip width [`TabStrip::first`] was last fitted to: while they
    /// hold, the arrows may leave the open tab off the strip.
    fitted: Cell<Option<(usize, usize, i32)>>,
}

impl TabStrip {
    pub fn new(labels: &[&str], open: usize) -> TabStrip {
        TabStrip::with_mode(
            labels.iter().map(|s| s.to_string()).collect(),
            open,
            Mode::Sheet,
        )
    }

    pub fn document(labels: Vec<String>, open: usize) -> TabStrip {
        TabStrip::with_mode(labels, open, Mode::Document)
    }

    fn with_mode(labels: Vec<String>, open: usize, mode: Mode) -> TabStrip {
        TabStrip {
            open: open.min(labels.len().saturating_sub(1)),
            labels,
            icons: Vec::new(),
            hot: None,
            focused: false,
            mode,
            hot_close: None,
            hot_adder: None,
            hot_arrow: None,
            held: None,
            dragging: None,
            adder_menu: true,
            first: Cell::new(0),
            fitted: Cell::new(None),
        }
    }

    /// Move tab `from` to index `to`; the open tab stays open wherever it lands.
    pub fn move_tab(&mut self, from: usize, to: usize) {
        let n = self.labels.len();
        if from >= n || to >= n || from == to {
            return;
        }
        let label = self.labels.remove(from);
        self.labels.insert(to, label);
        if !self.icons.is_empty() {
            self.icons.resize(n, None);
            let icon = self.icons.remove(from);
            self.icons.insert(to, icon);
        }
        self.open = if self.open == from {
            to
        } else if from < self.open && self.open <= to {
            self.open - 1
        } else if to <= self.open && self.open < from {
            self.open + 1
        } else {
            self.open
        };
        self.hot = None;
        self.hot_close = None;
    }

    /// Light what `hit` points at: a closed tab, a close box (and its tab), an adder part or a
    /// scroll arrow. True when anything lit changed.
    pub fn doc_hover(&mut self, hit: DocHit) -> bool {
        let (tab, close, adder, arrow) = match hit {
            DocHit::Tab(i) => (Some(i), None, None, None),
            DocHit::Close(i) => (Some(i), Some(i), None, None),
            DocHit::Add => (None, None, Some(AdderPart::Add), None),
            DocHit::Menu => (None, None, Some(AdderPart::Menu), None),
            DocHit::Back => (None, None, None, Some(ArrowPart::Back)),
            DocHit::Forward => (None, None, None, Some(ArrowPart::Forward)),
            DocHit::Empty => (None, None, None, None),
        };
        let tab = tab.filter(|&i| i != self.open);
        let lit = (tab, close, adder, arrow);
        let changed = lit != (self.hot, self.hot_close, self.hot_adder, self.hot_arrow);
        (self.hot, self.hot_close, self.hot_adder, self.hot_arrow) = lit;
        changed
    }

    /// A left press on `part`: it lights and holds until the host's release clears
    /// [`TabStrip::held`].
    pub fn press(&mut self, part: DocHit) {
        self.doc_hover(part);
        self.held = Some(part);
    }

    /// A left press on the back or `forward` scroll arrow: it holds ([`TabStrip::press`]) and the
    /// strip scrolls one tab ([`TabStrip::scroll_tabs`]).
    pub fn press_arrow(&mut self, l: &DocLayout, forward: bool) {
        self.press(if forward {
            DocHit::Forward
        } else {
            DocHit::Back
        });
        self.scroll_tabs(l, forward);
    }

    /// How `part` draws: pressed while held with the pointer on it, hot under the pointer alone.
    fn part_ptr(&self, part: DocHit) -> Interaction {
        let hot = match part {
            DocHit::Close(i) => self.hot_close == Some(i),
            DocHit::Add => self.hot_adder == Some(AdderPart::Add),
            DocHit::Menu => self.hot_adder == Some(AdderPart::Menu),
            DocHit::Back => self.hot_arrow == Some(ArrowPart::Back),
            DocHit::Forward => self.hot_arrow == Some(ArrowPart::Forward),
            DocHit::Tab(_) | DocHit::Empty => false,
        };
        match (hot, self.held == Some(part)) {
            (true, true) => Interaction::Pressed,
            (true, false) => Interaction::Hot,
            _ => Interaction::Idle,
        }
    }

    /// The dragged tab's pointer is at `x`: it passes every neighbour whose middle its middle
    /// passed. True when the order changed; lay the strip out again before the next call.
    pub fn drag_to(&mut self, l: &DocLayout, x: i32) -> bool {
        let Some(mut d) = self.dragging else {
            return false;
        };
        d.x = x;
        let w = l.tabs.get(d.tab).map_or(0, |r| r.width);
        let mid = x - d.grab + w / 2;
        let to = l
            .tabs
            .iter()
            .enumerate()
            .filter(|&(i, r)| i != d.tab && r.x + r.width / 2 < mid)
            .count();
        let moved = to != d.tab;
        if moved {
            self.move_tab(d.tab, to);
            d.tab = to;
        }
        self.dragging = Some(d);
        moved
    }

    /// A scroll arrow pressed: the strip shows from one tab nearer the first, or the last. True
    /// when it moved.
    pub fn scroll_tabs(&mut self, l: &DocLayout, forward: bool) -> bool {
        let Some([(_, back), (_, on)]) = l.arrows else {
            return false;
        };
        let first = match forward {
            true if on => l.first + 1,
            false if back => l.first - 1,
            _ => return false,
        };
        self.first.set(first);
        true
    }

    /// Scroll so tab `i` shows whole, for a reader's reveal; `lay` lays the strip out as it is
    /// drawn. True when the strip moved.
    pub fn reveal(&mut self, i: usize, lay: impl Fn(&TabStrip) -> DocLayout) -> bool {
        let from = lay(self).first;
        if i < from {
            self.first.set(i);
            return true;
        }
        loop {
            let l = lay(self);
            let lift = if i == self.open { 2 } else { 0 };
            let whole =
                (l.tabs.get(i)).is_some_and(|r| !r.is_empty() && r.right() - lift <= l.add.x);
            if whole || !self.scroll_tabs(&l, true) {
                return l.first != from;
            }
        }
    }

    /// The pointer is over tab `over`; only a closed tab lights. True when the lit tab changed.
    pub fn hover(&mut self, over: Option<usize>) -> bool {
        let hot = over.filter(|&i| i != self.open);
        let changed = hot != self.hot;
        self.hot = hot;
        changed
    }

    /// Ctrl+Tab / Ctrl+Shift+Tab: the next tab round, or the previous.
    pub fn cycle(&mut self, backwards: bool) -> bool {
        let n = self.labels.len();
        if n < 2 {
            return false;
        }
        self.open = if backwards {
            (self.open + n - 1) % n
        } else {
            (self.open + 1) % n
        };
        true
    }

    /// Left / Right with the strip focused: the neighbouring tab, stopping at the ends.
    pub fn step(&mut self, right: bool) -> bool {
        let next = if right {
            (self.open + 1).min(self.labels.len().saturating_sub(1))
        } else {
            self.open.saturating_sub(1)
        };
        let changed = next != self.open;
        self.open = next;
        changed
    }
}

/// The labels' widths grouped into rows (ranges of tabs) for a strip `width` wide.
fn rows(widths: &[i32], width: i32) -> Vec<std::ops::Range<usize>> {
    let room = width - 4;
    let n = widths.len();
    let mut greedy = Vec::new();
    let (mut start, mut used) = (0, 0);
    for (i, &w) in widths.iter().enumerate() {
        if i > start && used + w > room {
            greedy.push(start..i);
            (start, used) = (i, 0);
        }
        used += w;
    }
    greedy.push(start..n);
    let count = greedy.len();
    if count < 2 {
        return greedy;
    }
    let (per, spare) = (n / count, n % count);
    let mut even = Vec::with_capacity(count);
    let mut start = 0;
    for r in 0..count {
        let len = per + usize::from(r < spare);
        even.push(start..start + len);
        start += len;
    }
    if even
        .iter()
        .all(|row| widths[row.clone()].iter().sum::<i32>() <= room)
    {
        even
    } else {
        greedy
    }
}

/// How many rows of tabs `strip` takes in a page `width` wide. The page
/// under a strip at `y` starts at `y + 20 + ROW_H * (rows - 1)`.
pub fn row_count(text: &TextRenderer, px: u32, strip: &TabStrip, width: i32) -> usize {
    let widths: Vec<i32> = strip
        .labels
        .iter()
        .map(|l| text.measure(l, false, px) + PAD)
        .collect();
    rows(&widths, width).len()
}

/// The tabs' rects, parallel to the labels: closed ones as laid out, the open
/// one grown. `x`, `y` is the strip's top-left, `width` the page's; tabs and
/// rows are as tall as `u` grows 18 px.
pub fn layout(
    text: &TextRenderer,
    px: u32,
    strip: &TabStrip,
    x: i32,
    y: i32,
    width: i32,
    u: TextUnits,
) -> Vec<Rect> {
    let widths: Vec<i32> = strip
        .labels
        .iter()
        .map(|l| text.measure(l, false, px) + PAD)
        .collect();
    place(&widths, strip.open, x, y, width, u.len(TAB_H))
}

/// [`layout`] for tabs already measured: `widths` include the 13 px pad; tabs and rows are
/// `tab_h` tall.
fn place(widths: &[i32], open: usize, x: i32, y: i32, width: i32, tab_h: i32) -> Vec<Rect> {
    let rows = rows(widths, width);
    let count = rows.len();
    let open_row = rows.iter().position(|r| r.contains(&open)).unwrap_or(0);
    let mut out = vec![Rect::new(0, 0, 0, 0); widths.len()];
    for (r, row) in rows.iter().enumerate() {
        let up = (r + count - open_row) % count;
        let top = y + tab_h * (count - 1 - up) as i32;
        let (fill, odd) = if count > 1 {
            let left = width - 4 - widths[row.clone()].iter().sum::<i32>();
            let k = row.len() as i32;
            (left / k, left % k)
        } else {
            (0, 0)
        };
        let mut tx = x + 2;
        for i in row.clone() {
            let mut w = widths[i] + fill;
            if ((i - row.start) as i32) < odd {
                w += 1;
            }
            out[i] = if i == open {
                Rect::new(tx - 2, top, w + 4, tab_h + 2)
            } else {
                Rect::new(tx, top + 2, w, tab_h)
            };
            tx += w;
        }
    }
    out
}

pub fn hit(tabs: &[Rect], x: i32, y: i32) -> Option<usize> {
    tabs.iter().position(|r| r.contains(x, y))
}

/// The focus ring round the open tab laid out at `open`.
pub fn focus_ring(open: Rect) -> Rect {
    Rect::new(open.x + 3, open.y + 3, open.width - 6, open.height - 4)
}

/// Draw the strip over `page`: closed tabs first, then the open one, with its
/// focus ring while focused and `cues` are out.
#[expect(clippy::too_many_arguments)]
pub fn draw(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    strip: &TabStrip,
    tabs: &[Rect],
    page: Rect,
    cues: bool,
    px: u32,
) {
    let s = p.s;
    // Top rows first, so each row's tabs cover the bottoms of the row above.
    let mut order: Vec<usize> = (0..tabs.len().min(strip.labels.len())).collect();
    order.sort_by_key(|&i| tabs[i].y);
    for i in order {
        let (r, label) = (&tabs[i], &strip.labels[i]);
        if i != strip.open {
            let hot = strip.hot == Some(i);
            draw_tab(
                c,
                text,
                p,
                r.scaled(s),
                label,
                false,
                hot,
                true,
                page.scaled(s),
                px,
            );
        }
    }
    if let (Some(r), Some(label)) = (tabs.get(strip.open), strip.labels.get(strip.open)) {
        draw_tab(
            c,
            text,
            p,
            r.scaled(s),
            label,
            true,
            false,
            true,
            page.scaled(s),
            px,
        );
        if strip.focused && cues {
            draw_tab_focus(c, p, focus_ring(*r).scaled(s));
        }
    }
}

/// The strip's `access` part: a tab list at the [`layout`] rects, the open one selected.
pub fn access(
    strip: &TabStrip,
    tabs: &[Rect],
    tree: &mut Tree,
    parent: NodeId,
    key: impl std::hash::Hash,
) -> Vec<NodeId> {
    let all = tabs.iter().fold(None, |u: Option<Rect>, r| {
        Some(u.map_or(*r, |u| u.union(r)))
    });
    let list = tree.push(
        parent,
        key,
        access::node(Role::TabList, all.unwrap_or_default()),
    );
    strip
        .labels
        .iter()
        .zip(tabs)
        .enumerate()
        .map(|(i, (label, r))| {
            let mut n = access::titled(Role::Tab, *r, label);
            n.set_selected(i == strip.open);
            tree.push(list, i, n)
        })
        .collect()
}

/// A document strip laid out: tab rects parallel to the labels (the open one grown), their close
/// boxes and the new-tab button's two parts. Tabs from `add.x` on are cut off.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocLayout {
    pub area: Rect,
    pub tabs: Vec<Rect>,
    pub closes: Vec<Rect>,
    pub add: Rect,
    pub menu: Rect,
    /// The first tab shown; those before it have empty rects.
    pub first: usize,
    /// While not every tab fits: the back and forward scroll arrows at the strip's end, each with
    /// whether it can move.
    pub arrows: Option<[(Rect, bool); 2]>,
    /// The close cross, + and arrow's multiple of their 100% size.
    pub glyph: i32,
}

/// How tall a document strip is: its tabs as tall as `u` grows 18 px, the open one 2 px more,
/// and the [`DOC_LIP`] under them.
pub fn doc_height(u: TextUnits) -> i32 {
    u.len(TAB_H) + 2 + DOC_LIP
}

/// Lay a document strip out on one row across `area`: equal tabs between [`DOC_MIN`] and
/// [`DOC_MAX`]. The strip shows from its kept first tab (leading tabs get empty rects): after the
/// open tab, the tab count or the width changed, moved just far enough to show the open tab whole,
/// and never so far that room is left after the last tab.
pub fn doc_layout(
    _text: &TextRenderer,
    _px: u32,
    strip: &TabStrip,
    area: Rect,
    u: TextUnits,
) -> DocLayout {
    let tab_h = u.len(TAB_H);
    let (min, max) = (u.len(DOC_MIN), u.len(DOC_MAX));
    let (close, add_w) = (u.len(CLOSE), u.len(ADD_W));
    let menu_w = if strip.adder_menu { u.len(MENU_W) } else { 0 };
    let adder_w = add_w + menu_w;
    // The open tab grows 2 px past its slot on the right.
    let room = area.width - 4 - 2 - adder_w;
    let n = strip.labels.len() as i32;
    let (w, odd) = match n {
        0 => (0, 0),
        _ if room / n >= max => (max, 0),
        _ if room / n < min => (min, 0),
        _ => (room / n, room % n),
    };
    let top = area.y + 2;
    let width = |i: i32| w + i32::from(i < odd);
    let arrow = u.len(ARROW);
    let arrows_w = if (0..n).map(width).sum::<i32>() > room {
        2 * arrow
    } else {
        0
    };
    let limit = area.right() - 2 - adder_w - arrows_w;
    let fits = |from: i32, to: i32| area.x + 2 + (from..to).map(width).sum::<i32>() + 2 <= limit;
    let open = (strip.open as i32).min(n - 1);
    let last_first = (0..n).find(|&f| fits(f, n)).unwrap_or(n - 1).max(0);
    let mut first = strip.first.get() as i32;
    let key = (strip.open, strip.labels.len(), area.width);
    if strip.fitted.get() != Some(key) {
        if open < first {
            first = open;
        } else if !fits(first, open + 1) {
            first = (first..open).find(|&f| fits(f, open + 1)).unwrap_or(open);
        }
        strip.fitted.set(Some(key));
    }
    let first = first.min(last_first).max(0);
    strip.first.set(first as usize);
    let mut x = area.x + 2;
    let mut tabs = vec![Rect::new(0, 0, 0, 0); first as usize];
    let mut closes = tabs.clone();
    tabs.reserve(n as usize);
    for i in first..n {
        let w = width(i);
        let slot = Rect::new(x, top, w, tab_h);
        let lift = if i as usize == strip.open { 2 } else { 0 };
        tabs.push(if lift > 0 {
            Rect::new(x - 2, area.y, w + 4, tab_h + 2)
        } else {
            slot
        });
        closes.push(Rect::new(
            slot.right() - 3 - close,
            slot.y + 1 + (tab_h - 1 - close) / 2 - lift,
            close,
            close,
        ));
        x += w;
    }
    let ax = x.min(limit);
    let arrows = (arrows_w > 0).then(|| {
        let r = |i: i32| {
            Rect::new(
                limit + adder_w + i * arrow,
                top + (tab_h - arrow) / 2,
                arrow,
                arrow,
            )
        };
        [(r(0), first > 0), (r(1), first < last_first)]
    });
    DocLayout {
        area,
        tabs,
        closes,
        add: Rect::new(ax, top, add_w, tab_h),
        menu: Rect::new(ax + add_w, top, menu_w, tab_h),
        first: first.max(0) as usize,
        arrows,
        glyph: u.small(),
    }
}

/// What the point `x`, `y` is over: a scroll arrow, the new-tab button's parts, then a close box,
/// then a tab (the taller open one where it overlaps a neighbour).
pub fn doc_hit(l: &DocLayout, x: i32, y: i32) -> DocHit {
    if let Some([(back, _), (on, _)]) = l.arrows {
        if back.contains(x, y) {
            return DocHit::Back;
        }
        if on.contains(x, y) {
            return DocHit::Forward;
        }
    }
    if l.add.contains(x, y) {
        return DocHit::Add;
    }
    if l.menu.contains(x, y) {
        return DocHit::Menu;
    }
    if x >= l.add.x {
        return DocHit::Empty;
    }
    if let Some(i) = l.closes.iter().position(|r| r.contains(x, y)) {
        return DocHit::Close(i);
    }
    l.tabs
        .iter()
        .enumerate()
        .filter(|(_, r)| r.contains(x, y))
        .max_by_key(|(_, r)| r.height)
        .map_or(DocHit::Empty, |(i, _)| DocHit::Tab(i))
}

/// Draw a document strip laid out as `l`, a dragged tab last and following the pointer. With
/// `on_glass` a look with glass tabs draws them and no lip; off it a look with its own
/// [`Part::DocStrip`] lays that under the tabs.
pub fn doc_draw(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    strip: &TabStrip,
    l: &DocLayout,
    on_glass: bool,
    px: u32,
) {
    let s = p.s;
    let glass = glass_tabs(p, on_glass);
    let lip_y = l.area.y + l.area.height - DOC_LIP;
    let lip = Rect::new(l.area.x, lip_y, l.area.width, DOC_LIP);
    let ground = p
        .look
        .style()
        .filter(|st| st.part(Part::DocStrip).is_some());
    // The open tab runs down to `meet`: the whole lip, or only a DocStrip's line, leaving its
    // page row whole.
    let meet = match ground {
        _ if glass => lip,
        Some(st) => {
            st.draw(c, l.area.scaled(s), Part::DocStrip, State::Normal, s);
            Rect::new(lip.x, lip.y, lip.width, 1)
        }
        None => {
            let page = Rect::new(lip.x, lip.y, lip.width, 4 * TAB_H).scaled(s);
            c.with_clip(lip.scaled(s), |c| draw_page(c, p, page));
            lip
        }
    };
    let row = Rect::new(l.area.x, l.area.y, l.add.x - l.area.x, l.area.height).scaled(s);
    let dragged = strip.dragging.map(|d| d.tab).filter(|&i| i < l.tabs.len());
    let tab = |c: &mut Canvas, i: usize, dx: i32| {
        let close = strip.part_ptr(DocHit::Close(i));
        let shift = |r: Rect| Rect::new(r.x + dx, r.y, r.width, r.height).scaled(s);
        let t = DocTab {
            r: shift(l.tabs[i]),
            label: &strip.labels[i],
            icon: strip.icons.get(i).and_then(Option::as_ref),
            open: i == strip.open,
            hot: strip.hot == Some(i),
            close: shift(l.closes[i]),
            close_ptr: close,
            glyph: l.glyph,
        };
        c.with_clip(row, |c| {
            draw_doc_tab(c, text, p, &t, meet.scaled(s), glass, px)
        });
    };
    for i in (0..l.tabs.len().min(strip.labels.len()))
        .filter(|&i| i != strip.open && Some(i) != dragged && !l.tabs[i].is_empty())
    {
        tab(c, i, 0);
    }
    draw_doc_adder(
        c,
        text,
        p,
        l.add.scaled(s),
        l.menu.scaled(s),
        strip.part_ptr(DocHit::Add),
        strip.part_ptr(DocHit::Menu),
        l.glyph,
        glass,
        px,
    );
    if let Some([(back, b), (on, f)]) = l.arrows {
        let arrow = |c: &mut Canvas, r: Rect, arrow, which, enabled| {
            let ptr = strip.part_ptr(which);
            draw_doc_arrow(c, p, r.scaled(s), arrow, enabled, ptr, l.glyph, glass);
        };
        arrow(c, back, Arrow::Left, DocHit::Back, b);
        arrow(c, on, Arrow::Right, DocHit::Forward, f);
    }
    if strip.open < l.tabs.len().min(strip.labels.len())
        && Some(strip.open) != dragged
        && !l.tabs[strip.open].is_empty()
    {
        tab(c, strip.open, 0);
    }
    if let (Some(i), Some(d)) = (dragged, strip.dragging) {
        let r = l.tabs[i];
        let x = (d.x - d.grab).clamp(l.area.x, (l.add.x - r.width).max(l.area.x));
        tab(c, i, x - r.x);
    }
}

/// The document strip's `access` part: a tab list holding a tab per label (the open one
/// selected), each with its close button, then the new-tab button, its menu button and, while
/// not every tab fits, the two scroll arrows. A tab cut short is boxed where it shows; one
/// scrolled off is an empty box at the strip's end it left by. A close button out of sight has
/// no box.
/// While the strip scrolls, the tab list publishes its first tab as `scroll_x`, so a reader's
/// action on a tab scrolled off reveals it ([`TabStrip::reveal`]) before it lands.
pub fn doc_access(
    strip: &TabStrip,
    l: &DocLayout,
    tree: &mut Tree,
    parent: NodeId,
    key: impl std::hash::Hash,
) -> Vec<NodeId> {
    let mut list = access::node(Role::TabList, l.area);
    if l.arrows.is_some() {
        list.set_scroll_x(l.first as f64);
    }
    let list = tree.push(parent, key, list);
    let row = Rect::new(l.area.x, l.area.y, l.add.x - l.area.x, l.area.height);
    let tabs = strip
        .labels
        .iter()
        .zip(l.tabs.iter().zip(&l.closes))
        .enumerate()
        .map(|(i, (label, (r, close)))| {
            let shown = r.intersect(&row);
            let r = match (shown.is_empty(), i < l.first) {
                (false, _) => shown,
                (true, true) => Rect::new(l.area.x, l.area.y, 0, 0),
                (true, false) => Rect::new(l.area.right(), l.area.y, 0, 0),
            };
            let mut n = access::titled(Role::Tab, r, label);
            n.set_selected(i == strip.open);
            let id = tree.push(list, i, n);
            let close_shown = close.intersect(&row);
            let mut close = access::named(Role::Button, close_shown, &tr!("tabstrip-close-tab"));
            if shown.is_empty() || close_shown.is_empty() {
                close.clear_bounds();
            }
            tree.push(id, "close", close);
            id
        })
        .collect();
    tree.push(
        list,
        "add",
        access::named(Role::Button, l.add, &tr!("tabstrip-new-tab")),
    );
    if !l.menu.is_empty() {
        tree.push(
            list,
            "menu",
            access::named(Role::Button, l.menu, &tr!("tabstrip-new-tab-menu")),
        );
    }
    if let Some([(back, b), (on, f)]) = l.arrows {
        for (key, r, can, name) in [
            ("back", back, b, tr!("tabstrip-scroll-back")),
            ("forward", on, f, tr!("tabstrip-scroll-forward")),
        ] {
            tree.push(list, key, access::button(r, &name, can, false));
        }
    }
    tabs
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interface::Interface;
    use crate::interfaces;
    use crate::look::classic_paint;
    use crate::testink::dark_box;
    use crate::text::Align;
    use crate::theme::{Color, FontConfig, Theme};

    #[test]
    fn tabs_abut_and_the_open_one_grows() {
        let text = TextRenderer::load(&FontConfig::default());
        let px = Theme::default().fonts.size_px;
        let strip = TabStrip::new(&["Themes", "Desktop", "Screen Saver"], 0);
        let tabs = layout(&text, px, &strip, 9, 29, 386, TextUnits::ONE);
        let w0 = text.measure("Themes", false, px) + 13;
        assert_eq!(tabs[0], Rect::new(9, 29, w0 + 4, 20));
        assert_eq!(tabs[1].x, 11 + w0);
        assert_eq!((tabs[1].y, tabs[1].height), (31, 18));
        assert_eq!(tabs[2].x, tabs[1].right());
        assert_eq!(hit(&tabs, tabs[1].x + 3, 40), Some(1));
        let mut s2 = strip.clone();
        assert!(s2.cycle(true));
        assert_eq!(s2.open, 2, "wraps to the last tab");
        assert!(!s2.step(true));
        assert!(s2.step(false) && s2.open == 1);
        assert!(s2.cycle(false) && s2.open == 2);
        assert!(s2.cycle(false) && s2.open == 0);
    }

    /// Seven tabs on a 401 px page: four on the open tab's row, three above,
    /// both spread to 2 px in from each side, the odd pixel to each row's first tab.
    const SEVEN: [i32; 7] = [50, 89, 59, 62, 87, 103, 50];

    #[test]
    fn tabs_that_overflow_wrap_into_rows_spread_to_the_width() {
        assert_eq!(
            place(&SEVEN, 0, 8, 0, 401, TAB_H),
            vec![
                Rect::new(8, 18, 89, 20),
                Rect::new(95, 20, 123, 18),
                Rect::new(218, 20, 93, 18),
                Rect::new(311, 20, 96, 18),
                Rect::new(10, 2, 140, 18),
                Rect::new(150, 2, 155, 18),
                Rect::new(305, 2, 102, 18),
            ]
        );
    }

    #[test]
    fn the_open_tabs_row_moves_next_to_the_page() {
        assert_eq!(
            place(&SEVEN, 4, 8, 0, 401, TAB_H),
            vec![
                Rect::new(10, 2, 85, 18),
                Rect::new(95, 2, 123, 18),
                Rect::new(218, 2, 93, 18),
                Rect::new(311, 2, 96, 18),
                Rect::new(8, 18, 144, 20),
                Rect::new(150, 20, 155, 18),
                Rect::new(305, 20, 102, 18),
            ]
        );
    }

    /// Where the rows meet: the upper row runs 2 px under the open tab's top,
    /// the lower row's closed tabs cover it from 20 px down.
    #[test]
    fn the_lower_row_is_drawn_over_the_upper() {
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let cs = &theme.colors;
        let strip = TabStrip::new(&[""; 7], 0);
        let tabs = place(&SEVEN, 0, 8, 0, 401, TAB_H);
        let page = Rect::new(8, 38, 401, 60);
        let mut c = Canvas::new(420, 100);
        c.fill_rect(c.bounds(), cs.button_face);
        crate::look::widgets::draw_page(&mut c, &classic_paint(cs, 1), page);
        draw(
            &mut c,
            &text,
            &classic_paint(cs, 1),
            &strip,
            &tabs,
            page,
            false,
            11,
        );
        assert_eq!(c.get(10, 18), cs.button_hilight.argb());
        assert_eq!(c.get(148, 18), cs.button_shadow.argb());
        assert_eq!(c.get(149, 18), cs.button_dk_shadow.argb());
        assert_eq!(c.get(97, 20), cs.button_hilight.argb());
        assert_eq!(c.get(149, 20), cs.button_hilight.argb());
        assert_eq!(c.get(97, 38), cs.button_hilight.argb());
        assert_eq!(c.get(50, 38), cs.button_face.argb());
    }

    #[test]
    fn row_count_follows_the_page_width() {
        let text = TextRenderer::load(&FontConfig::default());
        let strip = TabStrip::new(&["Themes", "Desktop", "Screen Saver"], 0);
        assert_eq!(row_count(&text, 11, &strip, 386), 1);
        assert_eq!(row_count(&text, 11, &strip, 60), 3);
    }

    #[test]
    fn rows_even_out_unless_a_row_would_overflow() {
        // Six fit, but four and three fit too and are closer to even.
        assert_eq!(rows(&[58, 80, 66, 50, 48, 66, 65], 386), vec![0..4, 4..7]);
        // Three and two would put 210 px on a 200 px row.
        assert_eq!(rows(&[100, 100, 10, 10, 100], 204), vec![0..2, 2..5]);
        assert_eq!(rows(&[50, 50], 204), vec![0..2]);
        assert_eq!(rows(&[], 204), vec![0..0]);
    }

    #[test]
    fn draws_the_open_tab_over_the_page_edge() {
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let cs = &theme.colors;
        let strip = TabStrip::new(&["Themes", "Desktop"], 1);
        let tabs = layout(&text, 11, &strip, 9, 29, 386, TextUnits::ONE);
        let page = Rect::new(9, 49, 386, 100);
        let mut c = Canvas::new(404, 160);
        c.fill_rect(c.bounds(), cs.button_face);
        crate::look::widgets::draw_page(&mut c, &classic_paint(cs, 1), page);
        draw(
            &mut c,
            &text,
            &classic_paint(cs, 1),
            &strip,
            &tabs,
            page,
            false,
            11,
        );
        let open = tabs[1];
        assert_eq!(c.get(open.x + 5, 49), cs.button_face.argb());
        assert_eq!(c.get(tabs[0].x + 5, 49), cs.button_hilight.argb());
        assert_eq!(
            c.get(open.right() - 2, open.y + 1),
            cs.button_dk_shadow.argb()
        );
        assert_eq!(c.get(open.right() - 1, open.y + 1), cs.button_face.argb());
        assert_eq!(c.get(open.x, open.y + 5), cs.button_hilight.argb());
    }

    /// In Classic both labels' baselines are 13 rows down; the closed one is 2 rows below the open one's.
    #[test]
    fn closed_and_open_labels_sit_13_rows_under_their_tops() {
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let cs = &theme.colors;
        let strip = TabStrip::new(&["Volume", "Sounds", "Audio"], 0);
        let tabs = layout(&text, 11, &strip, 9, 29, 386, TextUnits::ONE);
        let page = Rect::new(9, 49, 386, 100);
        let mut c = Canvas::new(404, 160);
        c.fill_rect(c.bounds(), cs.button_face);
        crate::look::widgets::draw_page(&mut c, &classic_paint(cs, 1), page);
        draw(
            &mut c,
            &text,
            &classic_paint(cs, 1),
            &strip,
            &tabs,
            page,
            false,
            11,
        );
        let baseline = |r: Rect| {
            (r.y..r.bottom())
                .filter(|&y| (r.x + 3..r.right() - 3).any(|x| c.get(x, y) == cs.button_text.argb()))
                .max()
        };
        for (i, r) in tabs.iter().enumerate() {
            assert_eq!(baseline(*r), Some(r.y + 13), "tab {i}");
        }
        assert_eq!(tabs[1].y, tabs[0].y + 2);
    }

    /// A two-tab strip over its page in look `i` at scale `s`, first tab open; returns the open tab's rect.
    fn strip_in(i: Interface, s: i32, focused: bool, cues: bool) -> (Canvas, Rect) {
        let one = interfaces::theme_for(i);
        let mut strip = TabStrip::new(&["Themes", "Desktop"], 0);
        strip.focused = focused;
        let tabs = layout(
            &TextRenderer::load(&one.fonts),
            one.fonts.size_px,
            &strip,
            9,
            9,
            200,
            TextUnits::ONE,
        );
        let theme = one.scaled(s);
        let text = TextRenderer::load(&theme.fonts);
        let px = theme.fonts.size_px;
        let page = Rect::new(9, 29, 200, 60);
        let p = theme.paint();
        let mut c = Canvas::new((220 * s) as u32, (100 * s) as u32);
        c.fill_rect(c.bounds(), p.cs.button_face);
        crate::look::widgets::draw_page(&mut c, &p, page.scaled(s));
        draw(&mut c, &text, &p, &strip, &tabs, page, cues, px);
        (c, tabs[0])
    }

    fn diff(a: &Canvas, b: &Canvas) -> Vec<(i32, i32)> {
        let (w, h) = (a.width as i32, a.height as i32);
        (0..h)
            .flat_map(|y| (0..w).map(move |x| (x, y)))
            .filter(|&(x, y)| a.get(x, y) != b.get(x, y))
            .collect()
    }

    fn dots(ring: Rect) -> Vec<(i32, i32)> {
        let (w, h) = (ring.width, ring.height);
        let mut out: Vec<(i32, i32)> = (0..h)
            .flat_map(|y| (0..w).map(move |x| (x, y)))
            .filter(|&(x, y)| (x == 0 || y == 0 || x == w - 1 || y == h - 1) && (x + y) % 2 == 1)
            .map(|(x, y)| (ring.x + x, ring.y + y))
            .collect();
        out.sort_by_key(|&(x, y)| (y, x));
        out
    }

    #[test]
    fn a_focused_strip_rings_its_open_tab_in_every_look() {
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let (plain, open) = strip_in(i, 1, false, true);
            let (lit, _) = strip_in(i, 1, true, true);
            let ring = focus_ring(open);
            assert_eq!(
                (ring.x - open.x, ring.y - open.y, ring.right(), ring.height),
                (3, 3, open.right() - 3, 16),
                "{i:?}: 3 px in from the open tab's sides and top, 16 rows"
            );
            assert_eq!(diff(&plain, &lit), dots(ring), "{i:?}: the ring's dots");
            assert!(
                diff(&plain, &strip_in(i, 1, true, false).0).is_empty(),
                "{i:?}: no ring without the cues"
            );
            let face = interfaces::theme_for(i).colors.button_face.argb() & 0xFF_FFFF;
            for (x, y) in dots(ring) {
                let want = if i == Interface::Classic {
                    0xFF00_0000
                } else {
                    plain.get(x, y) ^ face
                };
                assert_eq!(lit.get(x, y), want, "{i:?}: the dot at ({x}, {y})");
            }
        }
    }

    /// Classic's dots are black; Glass's are the white tab body XORed with
    /// its F0F0F0 face.
    #[test]
    fn the_ring_is_black_in_classic_and_dark_grey_on_a_glass_tab() {
        let (lit, open) = strip_in(Interface::Classic, 1, true, true);
        assert_eq!(lit.get(open.x + 4, open.y + 3), 0xFF00_0000);
        assert_eq!(lit.get(open.x + 3, open.y + 4), 0xFF00_0000);
        let (plain, _) = strip_in(Interface::Classic, 1, false, true);
        assert_eq!(
            lit.get(open.x + 3, open.y + 3),
            plain.get(open.x + 3, open.y + 3)
        );
        let (lit, open) = strip_in(Interface::Glass, 1, true, true);
        assert_eq!(lit.get(open.x + 4, open.y + 3), 0xFF10_1110);
    }

    #[test]
    fn the_ring_at_paint_scale_2_is_its_scale_1_ring_doubled() {
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let one = diff(
                &strip_in(i, 1, false, true).0,
                &strip_in(i, 1, true, true).0,
            );
            let two = diff(
                &strip_in(i, 2, false, true).0,
                &strip_in(i, 2, true, true).0,
            );
            let mut doubled: Vec<(i32, i32)> = one
                .iter()
                .flat_map(|&(x, y)| {
                    [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(dx, dy)| (2 * x + dx, 2 * y + dy))
                })
                .collect();
            doubled.sort_by_key(|&(x, y)| (y, x));
            assert_eq!(two, doubled, "{i:?}: every dot doubles");
        }
    }

    fn doc_text() -> (TextRenderer, u32) {
        let theme = Theme::default();
        (TextRenderer::load(&theme.fonts), theme.fonts.size_px)
    }

    fn labels(n: usize) -> Vec<String> {
        (0..n).map(|i| format!("tab {i}")).collect()
    }

    #[test]
    fn doc_single_row() {
        let (text, px) = doc_text();
        let strip = TabStrip::document(labels(30), 4);
        let area = Rect::new(10, 5, 400, 22);
        let l = doc_layout(&text, px, &strip, area, TextUnits::ONE);
        assert_eq!(l.tabs.len(), 30);
        for (i, r) in l.tabs.iter().enumerate() {
            let slot_y = if i == 4 { area.y } else { area.y + 2 };
            assert_eq!(r.y, slot_y, "tab {i} stays on the one row");
            let slot_w = if i == 4 { r.width - 4 } else { r.width };
            assert!(
                slot_w >= DOC_MIN,
                "tab {i} is {slot_w} px, under the minimum"
            );
        }
        let adder = l.add.union(&l.menu);
        assert!(
            adder.x >= area.x && adder.right() <= area.right(),
            "the adder {adder:?} stays inside {area:?}"
        );
        assert_eq!(adder.y, area.y + 2, "the adder sits on the row");
    }

    #[test]
    fn doc_tabs_share_width() {
        let (text, px) = doc_text();
        let strip = TabStrip::document(
            vec![
                "~/projects".into(),
                "htop".into(),
                "a much longer title".into(),
            ],
            0,
        );
        let wide = doc_layout(&text, px, &strip, Rect::new(0, 0, 600, 22), TextUnits::ONE);
        let narrow = doc_layout(&text, px, &strip, Rect::new(0, 0, 300, 22), TextUnits::ONE);
        let slot = |l: &DocLayout, i: usize| {
            if i == 0 {
                l.tabs[i].width - 4
            } else {
                l.tabs[i].width
            }
        };
        for l in [&wide, &narrow] {
            let ws: Vec<i32> = (0..3).map(|i| slot(l, i)).collect();
            let (lo, hi) = (*ws.iter().min().unwrap(), *ws.iter().max().unwrap());
            assert!(hi - lo <= 1, "widths {ws:?} within 1 px of each other");
            assert!(hi <= DOC_MAX, "widths {ws:?} capped at {DOC_MAX}");
        }
        assert_eq!(
            slot(&wide, 1),
            DOC_MAX,
            "600 px holds three tabs at the maximum"
        );
        assert!(slot(&narrow, 1) < DOC_MAX, "300 px shares its room out");
        assert_eq!(
            wide.add.x,
            wide.tabs[2].right(),
            "the adder follows the last tab"
        );
    }

    #[test]
    fn move_tab_keeps_open() {
        let mut strip = TabStrip::document(labels(5), 1);
        strip.move_tab(1, 3);
        assert_eq!(strip.open, 3);
        assert_eq!(strip.labels, ["tab 0", "tab 2", "tab 3", "tab 1", "tab 4"]);
        strip.move_tab(4, 0);
        assert_eq!(
            strip.open, 4,
            "the open tab moves right as one lands before it"
        );
        strip.move_tab(0, 4);
        assert_eq!(strip.open, 3, "and back left as one leaves from before it");
        assert_eq!(strip.labels[strip.open], "tab 1");
    }

    #[test]
    fn doc_hit_close_before_tab() {
        let (text, px) = doc_text();
        let strip = TabStrip::document(labels(4), 0);
        let l = doc_layout(&text, px, &strip, Rect::new(0, 0, 600, 22), TextUnits::ONE);
        let b = l.closes[2];
        assert!(
            l.tabs[2].contains(b.x, b.y),
            "the close box lies on its tab"
        );
        assert_eq!(doc_hit(&l, b.x + 6, b.y + 6), DocHit::Close(2));
        assert_eq!(
            doc_hit(&l, l.tabs[2].x + 4, l.tabs[2].y + 8),
            DocHit::Tab(2)
        );
        assert_eq!(doc_hit(&l, l.add.x + 4, l.add.y + 8), DocHit::Add);
        assert_eq!(doc_hit(&l, l.menu.x + 4, l.menu.y + 8), DocHit::Menu);
        assert_eq!(doc_hit(&l, l.menu.right(), 10), DocHit::Empty);
        assert_eq!(doc_hit(&l, l.tabs[1].x + 4, 21), DocHit::Empty, "the lip");
    }

    #[test]
    fn doc_open_tab_always_visible() {
        let (text, px) = doc_text();
        let area = Rect::new(0, 0, 400, 22);
        let mut strip = TabStrip::document(labels(30), 29);
        let l = doc_layout(&text, px, &strip, area, TextUnits::ONE);
        let open = l.tabs[29];
        assert!(
            open.x >= area.x && open.right() - 2 <= l.add.x,
            "the open tab's slot in {open:?} lies left of the adder at {}",
            l.add.x
        );
        assert_eq!(doc_hit(&l, open.x + 6, open.y + 8), DocHit::Tab(29));
        assert!(
            l.tabs[0].is_empty() && l.closes[0].is_empty(),
            "the leading tabs scroll off"
        );
        assert!(!l.tabs[28].is_empty(), "the tab before the open one shows");
        strip.open = 0;
        let first = doc_layout(&text, px, &strip, area, TextUnits::ONE);
        assert_eq!(
            first.tabs[0],
            Rect::new(0, 0, DOC_MIN + 4, 20),
            "open = 0 lays out from the left"
        );
        assert_eq!(first.tabs[1].x, 2 + DOC_MIN);
    }

    #[test]
    fn tabs_that_fit_all_show_whichever_is_open() {
        let (text, px) = doc_text();
        for width in 300..=720 {
            let area = Rect::new(0, 0, width, 22);
            for n in 1..=8 {
                let mut strip = TabStrip::document(labels(n), 0);
                let fit = doc_layout(&text, px, &strip, area, TextUnits::ONE);
                if fit.arrows.is_some() {
                    continue;
                }
                for open in 0..n {
                    strip.open = open;
                    let l = doc_layout(&text, px, &strip, area, TextUnits::ONE);
                    assert_eq!(l.first, 0, "{n} tabs in {width} px, tab {open} open");
                    let open_r = l.tabs[open];
                    assert!(open_r.right() - 2 <= l.add.x, "{n} in {width}: {open_r:?}");
                }
            }
        }
        let strip = TabStrip::document(labels(7), 6);
        let l = doc_layout(&text, px, &strip, Rect::new(0, 0, 664, 22), TextUnits::ONE);
        assert!(l.tabs.iter().all(|r| !r.is_empty()), "{:?}", l.tabs);
        assert_eq!(l.arrows, None);
    }

    #[test]
    fn tabs_that_do_not_fit_get_scroll_arrows_at_the_strip_s_end() {
        let (text, px) = doc_text();
        let area = Rect::new(0, 0, 664, 22);
        let mut strip = TabStrip::document(labels(12), 0);
        let l = doc_layout(&text, px, &strip, area, TextUnits::ONE);
        let [(back, b), (on, f)] = l.arrows.expect("12 tabs overflow 664 px");
        assert_eq!((back.width, back.height), (ARROW, ARROW));
        assert_eq!(on.right(), area.right() - 2, "the arrows end the strip");
        assert_eq!(on.x, back.right());
        assert!(
            l.menu.right() <= back.x,
            "the adder stays left of the arrows"
        );
        assert!(!b && f, "only forward moves from the first tab");
        assert_eq!(doc_hit(&l, back.x + 4, back.y + 4), DocHit::Back);
        assert_eq!(doc_hit(&l, on.x + 4, on.y + 4), DocHit::Forward);
        assert!(!strip.scroll_tabs(&l, false), "back cannot move");
        let mut l = l;
        while strip.scroll_tabs(&l, true) {
            l = doc_layout(&text, px, &strip, area, TextUnits::ONE);
        }
        assert!(
            l.first > 0 && l.tabs[0].is_empty(),
            "the arrows may scroll the open tab off"
        );
        assert!(
            l.tabs[11].right() <= l.add.x,
            "forward stops once the last tab shows"
        );
        assert_eq!(l.arrows.map(|a| (a[0].1, a[1].1)), Some((true, false)));
        strip.open = 1;
        let off = doc_layout(&text, px, &strip, area, TextUnits::ONE);
        assert_eq!(off.first, 1, "a tab opened left of the strip leads it");
    }

    /// `strip` in `area` with its arrows pressed forward until it shows from `first` or the end.
    fn scrolled(text: &TextRenderer, px: u32, strip: &mut TabStrip, area: Rect, first: usize) {
        let mut l = doc_layout(text, px, strip, area, TextUnits::ONE);
        while l.first < first && strip.scroll_tabs(&l, true) {
            l = doc_layout(text, px, strip, area, TextUnits::ONE);
        }
    }

    #[test]
    fn a_tab_opened_by_key_after_scrolling_brings_the_strip_back_to_it() {
        let (text, px) = doc_text();
        let area = Rect::new(0, 0, 664, 22);
        let lay = |s: &TabStrip| doc_layout(&text, px, s, area, TextUnits::ONE);
        let mut strip = TabStrip::document(labels(20), 0);
        scrolled(&text, px, &mut strip, area, 5);
        assert_eq!(lay(&strip).first, 5);
        assert!(strip.cycle(false));
        assert_eq!(lay(&strip).first, 1, "Ctrl+Tab to tab 1 shows it first");
        assert!(strip.cycle(true));
        let l = lay(&strip);
        assert_eq!(l.first, 0, "Ctrl+Shift+Tab back to tab 0 shows it");
        assert!(!l.tabs[0].is_empty());
    }

    #[test]
    fn opening_a_tab_in_view_keeps_the_strip_and_one_cut_short_moves_it_just_enough() {
        let (text, px) = doc_text();
        let area = Rect::new(0, 0, 664, 22);
        let lay = |s: &TabStrip| doc_layout(&text, px, s, area, TextUnits::ONE);
        let mut strip = TabStrip::document(labels(20), 0);
        scrolled(&text, px, &mut strip, area, 5);
        strip.open = 7;
        assert_eq!(lay(&strip).first, 5, "tab 7 shows from 5");
        let l = lay(&strip);
        let cut = (5..20).find(|&i| l.tabs[i].right() + 2 > l.add.x).unwrap();
        strip.open = cut;
        let l = lay(&strip);
        assert_eq!(l.first, 6, "tab {cut} shows whole one tab on");
        assert!(l.tabs[cut].right() - 2 <= l.add.x, "{:?}", l.tabs[cut]);
    }

    #[test]
    fn a_tab_dragged_while_scrolled_leaves_the_strip_where_it_is() {
        let (text, px) = doc_text();
        let area = Rect::new(0, 0, 664, 22);
        let lay = |s: &TabStrip| doc_layout(&text, px, s, area, TextUnits::ONE);
        let mut strip = TabStrip::document(labels(20), 0);
        scrolled(&text, px, &mut strip, area, 5);
        strip.open = 7;
        let l = lay(&strip);
        let r = l.tabs[7];
        strip.dragging = Some(Drag {
            tab: 7,
            grab: 5,
            x: r.x + 5,
        });
        assert!(strip.drag_to(&l, r.x + 5 - DOC_MIN - 4));
        assert_eq!(strip.open, 6);
        assert_eq!(lay(&strip).first, 5);
    }

    #[test]
    fn an_open_tab_scrolled_off_draws_nothing() {
        let (text, px) = doc_text();
        let area = Rect::new(0, 0, 300, doc_height(TextUnits::ONE));
        let mut strip = TabStrip::document(vec![String::new(); 6], 0);
        scrolled(&text, px, &mut strip, area, 2);
        let l = doc_layout(&text, px, &strip, area, TextUnits::ONE);
        assert!(l.first > 0 && l.tabs[0].is_empty());
        let theme = Theme::default();
        let draw = |s: &TabStrip| {
            let p = theme.paint();
            let mut c = Canvas::new(300, area.height as u32);
            c.fill_rect(c.bounds(), p.cs.button_face);
            doc_draw(&mut c, &text, &p, s, &l, false, px);
            c
        };
        let unopened = TabStrip {
            open: 6,
            ..strip.clone()
        };
        assert!(diff(&draw(&strip), &draw(&unopened)).is_empty());
    }

    #[test]
    fn the_scroll_arrows_are_buttons_a_reader_can_press() {
        let (text, px) = doc_text();
        let area = Rect::new(0, 0, 664, 22);
        let strip = TabStrip::document(labels(12), 0);
        let l = doc_layout(&text, px, &strip, area, TextUnits::ONE);
        let mut tree = Tree::new(access::node(Role::Window, area));
        doc_access(&strip, &l, &mut tree, access::ROOT, "tabs");
        let arrow = |name: &str| {
            let id = tree.find(Role::Button, name).expect(name);
            tree.get(id).unwrap().clone()
        };
        let forward = arrow(&tr!("tabstrip-scroll-forward"));
        assert!(forward.supports_action(accesskit::Action::Click));
        let back = arrow(&tr!("tabstrip-scroll-back"));
        assert!(back.is_disabled(), "back cannot move from the first tab");
    }

    #[test]
    fn a_tab_out_of_sight_has_no_box_over_the_buttons_and_a_readers_click_reveals_it() {
        use crate::access::{Act, Published, Request, Route};
        let (text, px) = doc_text();
        let area = Rect::new(0, 0, 640, doc_height(TextUnits::ONE));
        let mut strip = TabStrip::document(labels(12), 0);
        let lay = |s: &TabStrip| doc_layout(&text, px, s, area, TextUnits::ONE);
        let publish = |s: &TabStrip| {
            let l = lay(s);
            let mut tree = Tree::new(access::node(Role::Window, area));
            let tabs = doc_access(s, &l, &mut tree, access::ROOT, "tabs");
            let boxes: Vec<_> = (tabs.iter())
                .map(|&t| {
                    let tab = tree.get(t).unwrap();
                    let close = tree.get(tab.children()[0]).unwrap();
                    (tab.bounds().unwrap(), close.bounds())
                })
                .collect();
            let mut p = Published::default();
            p.update(tree);
            (l, tabs, boxes, p)
        };
        let click = |p: &Published, node| {
            p.route(Request {
                node,
                act: Act::Click,
            })
        };

        let (l, tabs, boxes, p) = publish(&strip);
        let row_end = f64::from(l.add.x);
        let cut = (l.tabs.iter()).position(|r| r.x < l.add.x && r.right() > l.add.x);
        let cut = cut.expect("a tab cut short by the adder");
        let hidden = cut + 1;
        assert!(
            l.tabs[hidden].x >= l.add.x,
            "tab {hidden} lies past the adder"
        );
        for (i, (b, close)) in boxes.iter().enumerate() {
            match i <= cut {
                true => assert!(
                    b.x1 <= row_end && b.area() > 0.0,
                    "tab {i} boxed where it shows"
                ),
                false => {
                    assert_eq!(b.area(), 0.0, "tab {i} has no box");
                    assert_eq!(b.x0, f64::from(area.right()), "tab {i} sits at the end");
                    assert_eq!(*close, None, "tab {i}'s close button has no box");
                }
            }
        }
        let Route::Act(t) = click(&p, tabs[cut]) else {
            panic!("the cut tab is clicked where it shows");
        };
        let at = (t.at.0 as i32, t.at.1 as i32);
        assert_eq!(doc_hit(&l, at.0, at.1), DocHit::Tab(cut));

        let Route::Reveal { reveal, then: true } = click(&p, tabs[hidden]) else {
            panic!("a click on a tab out of sight reveals it first");
        };
        assert_eq!(reveal.row, hidden);
        assert!(strip.reveal(reveal.row, lay));
        let (l, tabs, _, p) = publish(&strip);
        let Route::Act(t) = click(&p, tabs[hidden]) else {
            panic!("the revealed tab is clicked");
        };
        assert_eq!(
            doc_hit(&l, t.at.0 as i32, t.at.1 as i32),
            DocHit::Tab(hidden)
        );

        assert!(l.first > 0, "tab 0 is off the start");
        let Route::Reveal { reveal, .. } = click(&p, tabs[0]) else {
            panic!("a tab off the start reveals too");
        };
        assert_eq!(reveal.row, 0);
        assert!(strip.reveal(0, lay));
        assert_eq!(lay(&strip).first, 0);
    }

    #[test]
    fn tabs_past_the_adder_are_cut_and_never_hit() {
        let (text, px) = doc_text();
        let strip = TabStrip::document(labels(30), 0);
        let l = doc_layout(&text, px, &strip, Rect::new(0, 0, 400, 22), TextUnits::ONE);
        let last = l.tabs[29];
        assert!(last.x >= l.add.x, "the last tab runs past the adder");
        assert_eq!(doc_hit(&l, l.add.x + 2, l.add.y + 8), DocHit::Add);
        assert_eq!(doc_hit(&l, last.x + 4, last.y + 8), DocHit::Empty);
    }

    #[test]
    fn a_dragged_tab_moves_past_a_neighbours_middle() {
        let (text, px) = doc_text();
        let mut strip = TabStrip::document(labels(4), 1);
        let l = doc_layout(&text, px, &strip, Rect::new(0, 0, 600, 22), TextUnits::ONE);
        let grab = 10;
        strip.dragging = Some(Drag {
            tab: 1,
            grab,
            x: l.tabs[1].x + grab,
        });
        let mid2 = l.tabs[2].x + l.tabs[2].width / 2;
        let w = l.tabs[1].width;
        assert!(
            !strip.drag_to(&l, mid2 - w / 2 - 2 + grab),
            "short of tab 2's middle"
        );
        assert_eq!(strip.labels[1], "tab 1");
        assert!(
            strip.drag_to(&l, mid2 - w / 2 + 2 + grab),
            "past tab 2's middle"
        );
        assert_eq!(strip.labels, ["tab 0", "tab 2", "tab 1", "tab 3"]);
        assert_eq!((strip.open, strip.dragging.map(|d| d.tab)), (2, Some(2)));
    }

    #[test]
    fn hovering_lights_one_part_at_a_time() {
        let mut strip = TabStrip::document(labels(3), 0);
        assert!(strip.doc_hover(DocHit::Close(1)));
        assert_eq!(
            (strip.hot, strip.hot_close, strip.hot_adder),
            (Some(1), Some(1), None)
        );
        assert!(strip.doc_hover(DocHit::Menu));
        assert_eq!(
            (strip.hot, strip.hot_close, strip.hot_adder),
            (None, None, Some(AdderPart::Menu))
        );
        assert!(!strip.doc_hover(DocHit::Menu));
        assert!(strip.doc_hover(DocHit::Tab(0)));
        assert_eq!(
            (strip.hot, strip.hot_close, strip.hot_adder),
            (None, None, None),
            "the open tab never lights"
        );
    }

    #[test]
    fn a_sheet_strip_is_a_sheet() {
        let s = TabStrip::new(&["a", "b"], 0);
        assert_eq!(s.mode, Mode::Sheet);
        assert_eq!(TabStrip::document(labels(2), 1).mode, Mode::Document);
    }

    #[test]
    fn a_tab_is_read_with_the_ampersand_it_shows() {
        let strip = TabStrip::new(&["Date & Time", "Time Zone"], 0);
        let mut tree = Tree::new(access::node(Role::Window, Rect::new(0, 0, 400, 40)));
        let tabs = [Rect::new(0, 0, 75, 20), Rect::new(75, 0, 62, 20)];
        access(&strip, &tabs, &mut tree, access::ROOT, "tabs");
        assert!(tree.find(Role::Tab, "Date & Time").is_some());
        let (text, px) = doc_text();
        let strip = TabStrip::document(vec!["R&D notes".into()], 0);
        let l = doc_layout(&text, px, &strip, Rect::new(0, 0, 600, 22), TextUnits::ONE);
        let mut tree = Tree::new(access::node(Role::Window, Rect::new(0, 0, 600, 22)));
        doc_access(&strip, &l, &mut tree, access::ROOT, "tabs");
        assert!(tree.find(Role::Tab, "R&D notes").is_some());
    }

    #[test]
    fn doc_access_names_tabs_their_close_boxes_and_the_adder() {
        let (text, px) = doc_text();
        let strip = TabStrip::document(labels(2), 1);
        let l = doc_layout(&text, px, &strip, Rect::new(0, 0, 600, 22), TextUnits::ONE);
        let mut tree = Tree::new(access::node(Role::Window, Rect::new(0, 0, 600, 22)));
        let tabs = doc_access(&strip, &l, &mut tree, access::ROOT, "tabs");
        assert_eq!(tabs.len(), 2);
        let node = |id| tree.nodes().find(|(n, _)| *n == id).unwrap().1.clone();
        assert_eq!(node(tabs[1]).role(), Role::Tab);
        assert_eq!(node(tabs[1]).is_selected(), Some(true));
        assert_eq!(
            node(tabs[1]).children().len(),
            1,
            "a close button under each tab"
        );
        let buttons = tree
            .nodes()
            .filter(|(_, n)| n.role() == Role::Button)
            .count();
        assert_eq!(buttons, 4, "two close boxes, + and the menu part");
    }

    #[test]
    fn a_plain_adder_has_no_menu_part_and_gives_its_room_to_the_tabs() {
        let (text, px) = doc_text();
        let area = Rect::new(0, 0, 400, doc_height(TextUnits::ONE));
        let split = TabStrip::document(vec![String::new(); 3], 0);
        let plain = TabStrip {
            adder_menu: false,
            ..split.clone()
        };
        let ls = doc_layout(&text, px, &split, area, TextUnits::ONE);
        let lp = doc_layout(&text, px, &plain, area, TextUnits::ONE);
        assert!(lp.menu.is_empty());
        assert_eq!(lp.add.width, ls.add.width);
        assert!(
            lp.tabs[1].width > ls.tabs[1].width,
            "the tabs share the menu's room"
        );
        let y = lp.add.y + 5;
        assert_eq!(doc_hit(&lp, lp.add.right() + 2, y), DocHit::Empty);
        assert_eq!(doc_hit(&lp, lp.add.x + 2, y), DocHit::Add);
        let mut tree = Tree::new(access::node(Role::Window, area));
        doc_access(&plain, &lp, &mut tree, access::ROOT, "tabs");
        let buttons = tree
            .nodes()
            .filter(|(_, n)| n.role() == Role::Button)
            .count();
        assert_eq!(buttons, 4, "three close boxes and +");
    }

    /// One strip per state, labels empty so the hashes hold on any font.
    fn doc_scenes() -> Vec<(&'static str, TabStrip)> {
        let base = TabStrip::document(vec![String::new(); 3], 0);
        let with = |f: &dyn Fn(&mut TabStrip)| {
            let mut s = base.clone();
            f(&mut s);
            s
        };
        vec![
            ("open and closed", base.clone()),
            ("hot", with(&|s| s.hot = Some(1))),
            (
                "hot close",
                with(&|s| {
                    s.hot = Some(2);
                    s.hot_close = Some(2);
                }),
            ),
            (
                "held close",
                with(&|s| {
                    s.hot_close = Some(0);
                    s.held = Some(DocHit::Close(0));
                }),
            ),
            ("adder hot", with(&|s| s.hot_adder = Some(AdderPart::Add))),
            (
                "adder held",
                with(&|s| {
                    s.hot_adder = Some(AdderPart::Menu);
                    s.held = Some(DocHit::Menu);
                }),
            ),
            (
                "dragged",
                with(&|s| {
                    s.dragging = Some(Drag {
                        tab: 0,
                        grab: 5,
                        x: 70,
                    })
                }),
            ),
            ("plain adder", with(&|s| s.adder_menu = false)),
            ("icons", with(&|s| s.icons = vec![Some(scene_icon(1)); 3])),
            (
                "plain adder hot",
                with(&|s| {
                    s.adder_menu = false;
                    s.hot_adder = Some(AdderPart::Add);
                }),
            ),
            ("scrolled", {
                let s = TabStrip::document(vec![String::new(); 6], 3);
                s.first.set(1);
                s
            }),
            ("open scrolled off", {
                let s = TabStrip::document(vec![String::new(); 6], 0);
                s.first.set(2);
                s.fitted.set(Some((0, 6, 300)));
                s
            }),
            ("back arrow hot", {
                let mut s = TabStrip::document(vec![String::new(); 6], 3);
                s.first.set(1);
                s.hot_arrow = Some(ArrowPart::Back);
                s
            }),
            ("forward arrow held", {
                let mut s = TabStrip::document(vec![String::new(); 6], 3);
                s.first.set(1);
                (s.hot_arrow, s.held) = (Some(ArrowPart::Forward), Some(DocHit::Forward));
                s
            }),
        ]
    }

    /// A back arrow alone in `theme` at scale `s`, 16 px square at (2, 2) on a clear canvas.
    fn arrow_in(theme: &Theme, s: i32, enabled: bool, ptr: Interaction, glass: bool) -> Canvas {
        let theme = theme.scaled(s);
        let mut c = Canvas::new((20 * s) as u32, (20 * s) as u32);
        let r = Rect::new(2, 2, 16, 16).scaled(s);
        draw_doc_arrow(
            &mut c,
            &theme.paint(),
            r,
            Arrow::Left,
            enabled,
            ptr,
            1,
            glass,
        );
        c
    }

    #[test]
    fn styled_doc_arrows_draw_four_states_and_never_classic_s_button() {
        let states = [
            (true, Interaction::Idle),
            (true, Interaction::Hot),
            (true, Interaction::Pressed),
            (false, Interaction::Hot),
        ];
        let classic = arrow_in(&Theme::default(), 1, true, Interaction::Idle, false);
        for (name, theme, on_glass) in doc_looks().into_iter().skip(1) {
            for s in [1, 2] {
                let what = format!("{name} at {s}");
                let drawn = states.map(|(e, ptr)| arrow_in(&theme, s, e, ptr, on_glass));
                for i in 0..drawn.len() {
                    for j in i + 1..drawn.len() {
                        assert!(drawn[i] != drawn[j], "{what}: states {i} and {j} differ");
                    }
                }
                if s == 1 {
                    assert!(drawn[0] != classic, "{what}: not Classic's grey button");
                }
                if on_glass {
                    let beside = |c: &Canvas| c.get(4 * s, 10 * s) >> 24;
                    let (rest, hot) = (beside(&drawn[0]), beside(&drawn[1]));
                    assert!(
                        rest < 0x40,
                        "{what}: the glass shows beside a resting glyph"
                    );
                    assert!(
                        hot > rest,
                        "{what}: a hot arrow lays its wash over the glass"
                    );
                }
                if on_glass && s == 2 {
                    let soft = (0..20 * s)
                        .flat_map(|y| (0..20 * s).map(move |x| (x, y)))
                        .any(|(x, y)| (1..0xFF).contains(&(drawn[0].get(x, y) >> 24)));
                    assert!(soft, "{what}: the arrow's edges are smoothed at scale 2");
                }
            }
        }
    }

    #[test]
    fn hovering_and_pressing_a_scroll_arrow_lights_it() {
        let (text, px) = doc_text();
        let mut strip = TabStrip::document(labels(12), 0);
        let area = Rect::new(0, 0, 300, doc_height(TextUnits::ONE));
        let l = doc_layout(&text, px, &strip, area, TextUnits::ONE);
        let [(_, back), (on, _)] = l.arrows.expect("12 tabs overflow");
        assert!(!back, "the strip starts at the first tab");
        let at = |r: Rect| (r.x + 3, r.y + 3);
        let (fx, fy) = at(on);
        assert!(strip.doc_hover(doc_hit(&l, fx, fy)));
        assert_eq!(
            (strip.hot_arrow, strip.held),
            (Some(ArrowPart::Forward), None)
        );
        strip.press_arrow(&l, true);
        assert_eq!(strip.part_ptr(DocHit::Forward), Interaction::Pressed);
        let l = doc_layout(&text, px, &strip, area, TextUnits::ONE);
        assert_eq!(l.first, 1, "the press scrolls one tab");
        assert!(strip.doc_hover(DocHit::Empty));
        assert_eq!(strip.hot_arrow, None);
    }

    #[test]
    fn only_the_held_part_draws_pressed() {
        let mut strip = TabStrip::document(labels(3), 0);
        strip.press(DocHit::Forward);
        strip.doc_hover(DocHit::Close(1));
        assert_eq!(strip.part_ptr(DocHit::Close(1)), Interaction::Hot);
        strip.doc_hover(DocHit::Add);
        assert_eq!(strip.part_ptr(DocHit::Add), Interaction::Hot);
        assert_eq!(strip.part_ptr(DocHit::Forward), Interaction::Idle);
        strip.doc_hover(DocHit::Forward);
        assert_eq!(
            strip.part_ptr(DocHit::Forward),
            Interaction::Pressed,
            "back on the held arrow"
        );
    }

    /// A 16 px icon at scale `s`: a red square inset 2 px, its top-left quarter blue.
    fn scene_icon(s: i32) -> Canvas {
        let mut icon = Canvas::new((DOC_ICON * s) as u32, (DOC_ICON * s) as u32);
        icon.fill_rect(Rect::new(2, 2, 12, 12).scaled(s), Color::rgb(0xC0, 0, 0));
        icon.fill_rect(Rect::new(2, 2, 6, 6).scaled(s), Color::rgb(0, 0, 0xC0));
        icon
    }

    /// `strip` drawn in `theme` at scale `s`, a scene's icons redrawn at `s`.
    fn doc_strip_in(theme: &Theme, strip: &TabStrip, s: i32, on_glass: bool) -> Canvas {
        let mut strip = strip.clone();
        for icon in strip.icons.iter_mut().flatten() {
            *icon = scene_icon(s);
        }
        let strip = &strip;
        let one = TextRenderer::load(&theme.fonts);
        let area = Rect::new(2, 2, 300, doc_height(TextUnits::ONE));
        let l = doc_layout(&one, theme.fonts.size_px, strip, area, TextUnits::ONE);
        let theme = theme.scaled(s);
        let text = TextRenderer::load(&theme.fonts);
        let p = theme.paint();
        let mut c = Canvas::new((304 * s) as u32, ((area.bottom() + 2) * s) as u32);
        if !on_glass {
            c.fill_rect(c.bounds(), p.cs.button_face);
        }
        doc_draw(&mut c, &text, &p, strip, &l, on_glass, theme.fonts.size_px);
        c
    }

    use crate::pins::fnv;

    fn doc_looks() -> Vec<(String, Theme, bool)> {
        let mut looks = vec![("Classic".to_string(), Theme::default(), false)];
        for v in crate::blue::Variant::ALL {
            looks.push((format!("Blue {v:?}"), interfaces::blue_theme(v), false));
        }
        for mode in [crate::glass::Mode::Light, crate::glass::Mode::Dark] {
            let g = crate::glass::Settings {
                mode,
                ..Default::default()
            };
            let t = interfaces::theme_with(Interface::Glass, Default::default(), false, &g);
            looks.push((format!("Glass {mode:?} on glass"), t.clone(), true));
            looks.push((format!("Glass {mode:?} on face"), t, false));
            looks.push((format!("Onyx {mode:?} on face"), onyx(mode), false));
        }
        looks
    }

    fn onyx(mode: crate::glass::Mode) -> Theme {
        let g = crate::glass::Settings {
            mode,
            style: crate::glass::Style::Onyx,
            ..Default::default()
        };
        interfaces::theme_with(Interface::Glass, Default::default(), false, &g)
    }

    #[test]
    fn doc_tab_pins_at_scale_1_and_2() {
        let mut got = Vec::new();
        for (name, theme, on_glass) in doc_looks() {
            for (state, strip) in doc_scenes() {
                for s in [1, 2] {
                    let h = fnv(&doc_strip_in(&theme, &strip, s, on_glass));
                    got.push((format!("{name} {state} {s}"), h));
                }
            }
        }
        crate::pins::check("doc_tabs", &got);
    }

    #[test]
    fn a_doc_tabs_icon_sits_before_its_label_and_the_label_follows_it() {
        crate::pins::fonts();
        let red = Color::rgb(0xC0, 0, 0).argb();
        for (name, theme, on_glass) in doc_looks() {
            for s in [1, 2] {
                let mut strip = TabStrip::document(vec!["tab".into(); 2], 0);
                let plain = doc_strip_in(&theme, &strip, s, on_glass);
                strip.icons = vec![None, Some(scene_icon(1))];
                let c = doc_strip_in(&theme, &strip, s, on_glass);
                let one = TextRenderer::load(&theme.fonts);
                let area = Rect::new(2, 2, 300, doc_height(TextUnits::ONE));
                let l = doc_layout(&one, theme.fonts.size_px, &strip, area, TextUnits::ONE);
                let (open, closed) = (l.tabs[0].scaled(s), l.tabs[1].scaled(s));
                let what = format!("{name} at {s}");
                let reds = |r: Rect| {
                    (r.x..r.right())
                        .flat_map(|x| (r.y..r.bottom()).map(move |y| (x, y)))
                        .filter(|&(x, y)| c.get(x, y) == red)
                        .count()
                };
                assert_eq!(reds(open), 0, "{what}: the open tab wears no icon");
                assert_eq!(
                    reds(closed),
                    108 * (s * s) as usize,
                    "{what}: the icon whole"
                );
                let first_red = (closed.x..closed.right())
                    .find(|&x| (closed.y..closed.bottom()).any(|y| c.get(x, y) == red))
                    .unwrap();
                assert_eq!(first_red, closed.x + 8 * s, "{what}: the icon's left edge");
                let changed =
                    |x: i32| (closed.y..closed.bottom()).any(|y| c.get(x, y) != plain.get(x, y));
                let last = (closed.x..closed.right())
                    .rev()
                    .find(|&x| changed(x))
                    .unwrap();
                let scaled = theme.scaled(s);
                let text = TextRenderer::load(&scaled.fonts);
                let w = text.measure("tab", false, scaled.fonts.size_px);
                let label_end = closed.x + (6 + DOC_ICON + 4) * s + w;
                assert!(
                    last >= label_end - 2 * s,
                    "{what}: the label moves past the icon"
                );
            }
        }
    }

    fn glass_label_looks() -> Vec<(String, Theme)> {
        let mut looks = Vec::new();
        for mode in crate::glass::Mode::ALL {
            let g = crate::glass::Settings {
                mode,
                ..Default::default()
            };
            let glass = interfaces::theme_with(Interface::Glass, Default::default(), false, &g);
            looks.push((format!("Glass {mode:?}"), glass));
            looks.push((format!("Onyx {mode:?}"), onyx(mode)));
        }
        looks
    }

    #[test]
    fn labelled_glass_tab_pins_at_scale_1_and_2() {
        crate::pins::fonts();
        let strip = TabStrip::document(vec!["user@host:~".into(); 2], 0);
        let mut got = Vec::new();
        for (name, theme) in glass_label_looks() {
            for s in [1, 2] {
                let h = fnv(&doc_strip_in(&theme, &strip, s, true));
                got.push((format!("{name} {s}"), h));
            }
        }
        crate::pins::check("doc_tab_labels", &got);
    }

    /// `strip` drawn in `theme` at scale 1 on a canvas of `scale` device pixels per pixel.
    fn doc_strip_on_canvas(theme: &Theme, strip: &TabStrip, scale: i32) -> Canvas {
        let text = TextRenderer::load(&theme.fonts);
        let area = Rect::new(2, 2, 300, doc_height(TextUnits::ONE));
        let l = doc_layout(&text, theme.fonts.size_px, strip, area, TextUnits::ONE);
        let mut c = Canvas::with_scale(304, (area.bottom() + 2) as u32, scale);
        doc_draw(
            &mut c,
            &text,
            &theme.paint(),
            strip,
            &l,
            true,
            theme.fonts.size_px,
        );
        c
    }

    #[test]
    fn labelled_glass_tab_pins_on_a_scale_2_canvas() {
        crate::pins::fonts();
        let strip = TabStrip::document(vec!["user@host:~".into(); 2], 0);
        let got: Vec<_> = glass_label_looks()
            .into_iter()
            .map(|(name, theme)| (name, fnv(&doc_strip_on_canvas(&theme, &strip, 2))))
            .collect();
        crate::pins::check("doc_tab_labels_canvas_2", &got);
    }

    /// On a scale 2 canvas a closed glass tab's label rasterises per device pixel, and the glow
    /// around its close cross and the new-tab glyph is laid per device pixel.
    #[test]
    fn a_closed_glass_tabs_ink_is_drawn_per_device_pixel_on_a_scale_2_canvas() {
        crate::pins::fonts();
        let labelled = TabStrip::document(vec!["user@host:~".into(); 2], 0);
        let bare = TabStrip::document(vec![String::new(); 2], 0);
        for (name, theme) in glass_label_looks() {
            let c = doc_strip_on_canvas(&theme, &labelled, 2);
            let under = doc_strip_on_canvas(&theme, &bare, 2);
            let text = TextRenderer::load(&theme.fonts);
            let area = Rect::new(2, 2, 300, doc_height(TextUnits::ONE));
            let l = doc_layout(&text, theme.fonts.size_px, &labelled, area, TextUnits::ONE);
            let dw = c.device_size().0 as usize;
            let block = |c: &Canvas, x: i32, y: i32| {
                let at =
                    |dx: i32, dy: i32| c.pixels[(2 * y + dy) as usize * dw + (2 * x + dx) as usize];
                [at(0, 0), at(1, 0), at(0, 1), at(1, 1)]
            };
            let split = |b: [u32; 4]| b[0] != b[1] || b[2] != b[3];
            let fine = |r: Rect, over: &Canvas| {
                (r.x..r.right())
                    .flat_map(|x| (r.y..r.bottom()).map(move |y| (x, y)))
                    .filter(|&(x, y)| split(block(&c, x, y)) && !split(block(over, x, y)))
                    .count()
            };
            let (tab, close) = (l.tabs[1], l.closes[1]);
            let label = Rect::new(tab.x, tab.y, close.x - tab.x, tab.height);
            let b = c.bounds();
            let clear = Canvas::with_scale(b.width as u32, b.height as u32, 2);
            assert!(
                fine(label, &under) > 0,
                "{name}: the label rasterises per device pixel"
            );
            assert!(
                fine(close, &clear) > 0,
                "{name}: the glow around the close cross is laid per device pixel"
            );
            let well = Rect::new(l.add.x + 2, l.add.y + 3, l.add.width - 4, l.add.height - 5);
            assert!(
                fine(well, &clear) > 0,
                "{name}: the glow around the new-tab glyph is laid per device pixel"
            );
        }
    }

    /// The glow layer under a closed glass tab's label keeps the glyphs' anti-aliased edges:
    /// only the pixels the glyphs cover whole are solid ink.
    #[test]
    fn a_closed_glass_tabs_label_is_solid_only_where_its_glyphs_cover_whole() {
        crate::pins::fonts();
        let label = "user@host:~";
        let strip = TabStrip::document(vec![label.into(); 2], 0);
        for (name, theme) in glass_label_looks() {
            for s in [1, 2] {
                let c = doc_strip_in(&theme, &strip, s, true);
                let one = TextRenderer::load(&theme.fonts);
                let area = Rect::new(2, 2, 300, doc_height(TextUnits::ONE));
                let l = doc_layout(&one, theme.fonts.size_px, &strip, area, TextUnits::ONE);
                let scaled = theme.scaled(s);
                let ink = crate::look::ink_on_glass(&scaled).expect("Glass inks over glass");
                let (tab, close) = (l.tabs[1].scaled(s), l.closes[1].scaled(s));
                let solid = (tab.x..close.x)
                    .flat_map(|x| (tab.y..tab.bottom()).map(move |y| (x, y)))
                    .filter(|&(x, y)| c.get(x, y) == ink.argb())
                    .count();
                let text = TextRenderer::load(&scaled.fonts);
                let mut bare = Canvas::new(tab.width as u32, tab.height as u32);
                let room = Rect::new(0, 0, tab.width, tab.height);
                let px = scaled.fonts.size_px;
                text.draw(&mut bare, room, label, false, ink, Align::Left, px);
                let whole = bare.pixels.iter().filter(|&&p| p >> 24 == 0xFF).count();
                assert!(whole > 0, "{name} at {s}: the label inks");
                assert_eq!(solid, whole, "{name} at {s}: solid ink pixels in the label");
            }
        }
    }

    #[test]
    fn every_doc_state_draws_differently() {
        for (name, theme, on_glass) in doc_looks() {
            for s in [1, 2] {
                let drawn: Vec<(&str, Canvas)> = doc_scenes()
                    .into_iter()
                    .map(|(state, strip)| (state, doc_strip_in(&theme, &strip, s, on_glass)))
                    .collect();
                for (i, (a, ca)) in drawn.iter().enumerate() {
                    for (b, cb) in &drawn[i + 1..] {
                        // Classic lights neither a tab nor a scroll arrow.
                        let arrows = ["scrolled", "back arrow hot", "forward arrow held"];
                        let classic_hot = name == "Classic"
                            && ((*a, *b) == ("open and closed", "hot")
                                || (arrows.contains(a) && arrows.contains(b)));
                        if !classic_hot {
                            assert!(ca != cb, "{name} at {s}: {a} and {b} draw alike");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_glass_or_onyx_strips_open_tab_breaks_its_line_and_leaves_the_page_row_whole() {
        let off_glass = doc_looks().into_iter().filter(|(name, _, on_glass)| {
            !on_glass && name != "Classic" && !name.starts_with("Blue")
        });
        for (name, theme, _) in off_glass {
            for s in [1, 2] {
                let strip = TabStrip::document(vec![String::new(); 2], 0);
                let c = doc_strip_in(&theme, &strip, s, false);
                let text = TextRenderer::load(&theme.fonts);
                let area = Rect::new(2, 2, 300, doc_height(TextUnits::ONE));
                let l = doc_layout(&text, theme.fonts.size_px, &strip, area, TextUnits::ONE);
                let (line, page) = ((area.bottom() - 2) * s, (area.bottom() - 1) * s);
                let at = |x: i32, y: i32| c.get(x * s, y);
                let (open, closed) = (l.tabs[0], l.tabs[1]);
                let lip_line = at(closed.x + 5, line);
                let white = at(closed.x + 5, page);
                let what = format!("{name} at {s}");
                assert_ne!(lip_line, white, "{what}: the line and the page row differ");
                assert_eq!(
                    at(open.x + 8, line),
                    white,
                    "{what}: the open tab breaks the line"
                );
                for x in [open.x, open.right() - 1] {
                    assert_eq!(
                        at(x, line),
                        lip_line,
                        "{what}: its sides join the line at {x}"
                    );
                    assert_eq!(
                        at(x, page),
                        white,
                        "{what}: the page row is whole under {x}"
                    );
                }
            }
        }
    }

    #[test]
    fn sheet_and_document_strips_lay_the_same_tab_body() {
        let theme = Theme::default();
        let strip = TabStrip::document(vec![String::new(); 2], 0);
        let c = doc_strip_in(&theme, &strip, 1, false);
        let cs = &theme.colors;
        let (text, px) = doc_text();
        let l = doc_layout(&text, px, &strip, Rect::new(2, 2, 300, 22), TextUnits::ONE);
        let open = l.tabs[0];
        assert_eq!(
            c.get(open.x, open.y + 5),
            cs.button_hilight.argb(),
            "the open tab's left edge"
        );
        assert_eq!(
            c.get(open.x + 5, open.bottom()),
            cs.button_face.argb(),
            "the open tab runs into the lip"
        );
        assert_eq!(
            c.get(l.tabs[1].x + 5, open.bottom()),
            cs.button_hilight.argb(),
            "the lip's top line under a closed tab"
        );
    }

    #[test]
    fn at_200_percent_the_close_cross_plus_and_arrow_grow_with_the_tabs() {
        let looks = [
            ("Classic", Theme::default()),
            ("Blue", interfaces::blue_theme(crate::blue::Variant::ALL[0])),
            ("Glass", theme_for_glass(crate::glass::Style::Glass)),
            ("Onyx", theme_for_glass(crate::glass::Style::Onyx)),
        ];
        let strip = TabStrip::document(vec![String::new(); 2], 0);
        for (name, theme) in looks {
            let text = TextRenderer::load(&theme.fonts);
            let p = theme.paint();
            let marks = |u: TextUnits| {
                let area = Rect::new(2, 2, 600, doc_height(u));
                let l = doc_layout(&text, theme.fonts.size_px, &strip, area, u);
                let mut c = Canvas::new(604, (area.bottom() + 2) as u32);
                c.fill_rect(c.bounds(), p.cs.button_face);
                doc_draw(&mut c, &text, &p, &strip, &l, false, theme.fonts.size_px);
                let ink = |r: Rect| {
                    dark_box(&c, r.inset(3)).unwrap_or_else(|| panic!("{name}: no glyph inked"))
                };
                (l.closes[1], ink(l.closes[1]), ink(l.add), ink(l.menu))
            };
            let (close1, cross1, plus1, arrow1) = marks(TextUnits::ONE);
            let (close2, cross2, plus2, arrow2) = marks(TextUnits::new(22, 11));
            assert_eq!(
                (close2.width, close2.height),
                (2 * close1.width, 2 * close1.height),
                "{name}: the close box doubles"
            );
            for (what, one, two) in [
                ("cross", cross1, cross2),
                ("plus", plus1, plus2),
                ("arrow", arrow1, arrow2),
            ] {
                assert!(
                    two.width >= 2 * one.width - 2 && two.height >= 2 * one.height - 2,
                    "{name}: the {what} at 200% is {two:?}, twice its 100% {one:?}"
                );
            }
        }
    }

    fn theme_for_glass(style: crate::glass::Style) -> Theme {
        let g = crate::glass::Settings {
            style,
            ..Default::default()
        };
        interfaces::theme_with(Interface::Glass, Default::default(), false, &g)
    }
}
