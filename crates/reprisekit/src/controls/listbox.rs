//! The single-selection list box with an icon per row, an optional dimmed detail, per-row check boxes and the
//! vertical scrollbar once the rows outgrow the box. A list given icons grows its 16 px icon column
//! with the text size ([`icon_px`]); its labels keep their 100% gap past the icon. A tall list
//! ([`ListBox::tall`]) sets a 32 px icon beside its label over its detail, and a row may carry a
//! peak meter at its right end. A row may span several rows ([`ListBox::spans`]): it draws a
//! picture as tall as the row in place of its icon, the label centred down the row beside it.
//! A row may be the heading of the rows under it ([`ListBox::headings`]).
//! Scrolling stays by whole rows; a box's `visible` counts rows of the list's one-row height.

use crate::access::{self, Tree, accesskit};
use crate::classic::widgets::{BarHit, ScrollHit, ScrollParts};
use crate::controls::metrics::ControlMetrics;
use crate::controls::peakmeter::{self, PeakMeter};
use crate::controls::scrollbar::RowScroll;
use crate::icon::ICON_SIZE;
use crate::look::Paint;
use crate::look::widgets::item::{self, Mark};
use crate::look::widgets::{draw_field_frame, draw_focus_ring, draw_list_check, draw_scrollbar};
use crate::pointer::Lit;
use crate::raster::{Canvas, Rect};
use crate::selection::{TypeAhead, scroll_into_view, step_index};
use crate::text::{Align, TextRenderer};
use accesskit::{Node, NodeId, Role};
use std::borrow::Borrow;

pub const ROW_H: i32 = 17;
const ICON_X: i32 = 3;
pub const TEXT_X: i32 = 22;
pub(crate) const DETAIL_GAP: i32 = 8;
const CHECK_Y: i32 = 2;
const CHECK_X: i32 = 6;
const CHECK_TEXT_X: i32 = 25;
/// A tall row's height and icon edge at 100% text.
pub const TALL_ROW_H: i32 = 36;
const TALL_ICON: i32 = 32;
/// A row's meter: its gap to the row's right end, to the row's top and foot, and to the text.
const METER_RIGHT: i32 = 4;
const METER_DY: i32 = 3;
const METER_GAP: i32 = 6;
/// A spanning row's picture: its inset from the row's top and foot, and the gap to its label.
const PICTURE_INSET: i32 = 2;
const PICTURE_GAP: i32 = 6;
/// Between a heading's label and its rule, and the rule and the list's edge.
pub(crate) const RULE_GAP: i32 = 6;

#[derive(Clone, Debug, PartialEq)]
pub struct ListBox {
    pub items: Vec<String>,
    pub selected: Option<usize>,
    pub top: usize,
    /// Parallel to `items`: rows drawn in `gray_text`, still selectable
    /// (a device that is switched off). A missing entry is not greyed.
    pub greyed: Vec<bool>,
    /// A greyed row is unavailable, not just dimmed: a reader hears it disabled (Clean Up's
    /// parts with nothing to remove).
    pub greyed_unavailable: bool,
    /// Parallel to `items`: a second, dimmed text after the label (the
    /// launcher's folder of a file row), cut to the row with an ellipsis.
    /// A missing or empty entry draws nothing.
    pub detail: Vec<String>,
    /// Parallel to `items`: the tip a row shows when the pointer rests on it, cut short or not
    /// (a picture's path). A missing or empty entry tips only a cut label, with its whole text.
    pub tips: Vec<String>,
    /// Parallel to `items`: each row's check box, before its icon.
    /// Empty for a list with no check boxes.
    pub checks: Vec<bool>,
    /// The letters typed on the list in a row, for type-ahead.
    pub typed: TypeAhead,
    /// The row under the pointer, lit by a look that boxes its items; a scroll clears it.
    pub hot: Option<usize>,
    /// Rows [`TALL_ROW_H`] high with a [`tall_icon_px`] icon, the detail on a line under the label.
    pub tall: bool,
    /// Parallel to `items`: a peak meter at the row's right end. Empty for a list with none; a
    /// `None` row draws none.
    pub meters: Vec<Option<PeakMeter>>,
    /// The detail draws as a column against the rows' right end, aligned right in the row's ink
    /// (a part's size), at most half the labels' room, and the labels end short of it.
    pub detail_right: bool,
    /// Each item is two file names with this mark between them: one too long for its row has both
    /// names cut in their middle and keeps the mark.
    pub names_mark: Option<&'static str>,
    /// Parallel to `items`: the bytes at each row's end that stay whole when it is cut to an
    /// ellipsis ([`TextRenderer::ellipsize_keeping`]). A missing entry is 0.
    pub keep: Vec<usize>,
    /// Parallel to `items`: how many rows high each row is. Empty for a list of one-row rows; a
    /// missing or 0 entry is 1. A row spanning more draws its icon as a [`picture_px`] picture.
    pub spans: Vec<usize>,
    /// Parallel to `items`: rows that head the rows under them, up to the next heading, drawn as
    /// a grey label and a rule. The pointer, the keys and type-ahead never pick one. A missing
    /// entry is a plain row.
    pub headings: Vec<bool>,
    /// A greyed list draws its rows in `gray_text` on the face with no selected or hot row and its
    /// scrollbar with grey arrows and no thumb, and takes no focus, pointer, keys or tips.
    pub enabled: bool,
}

impl Default for ListBox {
    fn default() -> ListBox {
        ListBox::new(Vec::new(), None)
    }
}

impl ListBox {
    pub fn new(items: Vec<String>, selected: Option<usize>) -> ListBox {
        ListBox {
            items,
            selected,
            top: 0,
            greyed: Vec::new(),
            greyed_unavailable: false,
            detail: Vec::new(),
            tips: Vec::new(),
            checks: Vec::new(),
            typed: TypeAhead::default(),
            hot: None,
            tall: false,
            meters: Vec::new(),
            detail_right: false,
            names_mark: None,
            keep: Vec::new(),
            spans: Vec::new(),
            headings: Vec::new(),
            enabled: true,
        }
    }

    /// Take `list`'s rows in place of these; a name being typed goes on.
    pub fn refill(&mut self, list: ListBox) {
        let typed = std::mem::take(&mut self.typed);
        *self = ListBox { typed, ..list };
    }

    pub fn toggle(&mut self, i: usize) -> bool {
        match self.checks.get_mut(i) {
            Some(c) => {
                *c = !*c;
                true
            }
            None => false,
        }
    }

    pub fn is_heading(&self, i: usize) -> bool {
        self.headings.get(i).copied().unwrap_or(false)
    }

    /// Select `i`, scrolling it into a box of `visible` rows. Returns
    /// whether the selection changed. A heading is not selected.
    pub fn select(&mut self, i: usize, visible: usize) -> bool {
        if i >= self.items.len() || self.is_heading(i) {
            return false;
        }
        let changed = self.selected != Some(i);
        self.selected = Some(i);
        self.show(i, visible);
        changed
    }

    /// The row that a move `down` or up to row `i` lands on: past a heading, or back from the
    /// list's end when only headings are left that way.
    fn past_headings(&self, i: usize, down: bool) -> Option<usize> {
        let below = (i..self.items.len()).find(|&k| !self.is_heading(k));
        let above = (0..=i).rev().find(|&k| !self.is_heading(k));
        match down {
            true => below.or(above),
            false => above.or(below),
        }
    }

    /// Select the row a move `down` or up to `i` lands on, with the heading over it in view when
    /// it comes in at the box's top.
    fn go(&mut self, i: usize, down: bool, visible: usize) -> bool {
        let Some(to) = self.past_headings(i, down) else {
            return false;
        };
        let changed = self.select(to, visible);
        if visible > 1 && self.top == to && to > 0 && self.is_heading(to - 1) {
            self.top = to - 1;
            self.hot = None;
        }
        changed
    }

    /// Move the selection by `delta` rows. With none, Up and Down land on the first row, where
    /// the focus mark sits.
    pub fn step(&mut self, delta: i64, visible: usize) -> bool {
        let Some(to) = step_index(self.selected, delta, self.items.len()) else {
            return false;
        };
        self.go(to, delta >= 0, visible)
    }

    /// Select the row type-ahead finds for `ch`: whether the selection changed, or None when `ch`
    /// is a first letter no row starts with. A later letter is part of a name even when it is a
    /// typo.
    pub fn jump(&mut self, ch: char, visible: usize) -> Option<bool> {
        let later = self.typed.under_way();
        let headings = &self.headings;
        let names = (self.items.iter().enumerate()).map(|(i, name)| match headings.get(i) {
            Some(true) => "",
            _ => name.as_str(),
        });
        match self.typed.find(names, self.selected, ch) {
            Some(row) => Some(self.select(row, visible)),
            None => later.then_some(false),
        }
    }

    /// Scroll row `i` into a box of `visible` rows without picking it. True when it moved.
    pub fn reveal(&mut self, i: usize, visible: usize) -> bool {
        let top = self.top;
        if i < self.items.len() {
            self.show(i, visible);
        }
        self.top != top
    }

    /// Page Down (`down`) or Page Up: the selection moves to the farthest row whose top lies at
    /// most a box of `visible` rows less one row from the selected row's, at least one row, and
    /// scrolls into view. With one-row rows that is a step of `visible - 1`.
    pub fn page(&mut self, down: bool, visible: usize) -> bool {
        let reach = visible.saturating_sub(1);
        let (Some(from), false) = (self.selected, self.spans.is_empty()) else {
            let d = reach as i64;
            return self.step(if down { d } else { -d }, visible);
        };
        let mut to = from;
        if down {
            while to + 1 < self.items.len() && self.slots(from, to + 1) <= reach {
                to += 1;
            }
            if to == from && from + 1 < self.items.len() {
                to += 1;
            }
        } else {
            while to > 0 && self.slots(to - 1, from) <= reach {
                to -= 1;
            }
            if to == from && from > 0 {
                to -= 1;
            }
        }
        self.go(to, down, visible)
    }

    fn show(&mut self, i: usize, visible: usize) {
        let top = self.top;
        if self.spans.is_empty() {
            scroll_into_view(&mut self.top, i, visible);
        } else if i < self.top {
            self.top = i;
        } else {
            while self.top < i && self.slots(self.top, i + 1) > visible.max(1) {
                self.top += 1;
            }
        }
        if self.top != top {
            self.hot = None;
        }
    }

    pub fn scroll(&mut self, rows: i32, visible: usize) -> bool {
        let top = self.at(visible).scrolled(rows);
        let moved = top != self.top;
        self.top = top;
        if moved {
            self.hot = None;
        }
        moved
    }

    /// Row `i`'s height in rows: its [`ListBox::spans`] entry, at least 1.
    pub fn span(&self, i: usize) -> usize {
        self.spans.get(i).copied().unwrap_or(1).max(1)
    }

    /// The height rows `from..to` take together, in rows.
    fn slots(&self, from: usize, to: usize) -> usize {
        match self.spans.is_empty() {
            true => to.saturating_sub(from),
            false => (from..to).map(|i| self.span(i)).sum(),
        }
    }

    /// How many rows from `top` a box `visible` rows high shows whole, at least one.
    pub fn rows_shown(&self, visible: usize) -> usize {
        if self.spans.is_empty() {
            return visible.max(1);
        }
        let (mut n, mut used) = (0, 0);
        while used + self.span(self.top + n) <= visible {
            used += self.span(self.top + n);
            n += 1;
        }
        n.max(1)
    }

    /// The lowest top row that still fills a box `visible` rows high: the last page's.
    fn last_top(&self, visible: usize) -> usize {
        let n = self.items.len();
        if self.spans.is_empty() {
            return n.saturating_sub(visible.max(1));
        }
        let (mut top, mut used) = (n, 0);
        while top > 0 && used + self.span(top - 1) <= visible {
            used += self.span(top - 1);
            top -= 1;
        }
        top.min(n.saturating_sub(1))
    }

    /// The scroll by whole rows: the bar's view is the last page's rows, so its end shows them.
    fn at(&self, visible: usize) -> RowScroll {
        let total = self.items.len();
        RowScroll {
            top: self.top,
            visible: match self.spans.is_empty() {
                true => visible,
                false => total - self.last_top(visible),
            },
            total,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub frame: Rect,
    pub inner: Rect,
    pub visible: usize,
    pub scrollbar: Option<Rect>,
    /// The look's shortest scrollbar thumb, which hit and drag lay the
    /// bar out with as `draw` does.
    pub thumb_min: i32,
    pub check: i32,
    /// How the check column grows with the text: the box and its offsets by
    /// [`TextUnits::len`](crate::theme::TextUnits::len).
    pub text: crate::theme::TextUnits,
    /// One row's height; a spanning row is a whole multiple of it.
    pub row_h: i32,
    /// The rows' icon edge: [`icon_px`].
    pub icon: i32,
}

/// The rows shown whole: the strip under the last one is empty.
fn shown(lb: &ListBox, lay: &Layout) -> Rect {
    let i = lay.inner;
    let rows = lb.slots(lb.top, lb.top + lb.rows_shown(lay.visible));
    Rect::new(i.x, i.y, i.width, rows.min(lay.visible) as i32 * lay.row_h)
}

/// Row `i`'s rect, logical px: above the box for a row scrolled off its top, under it for one
/// past its foot.
pub fn row_rect(lb: &ListBox, lay: &Layout, i: usize) -> Rect {
    let rows = match i >= lb.top {
        true => lb.slots(lb.top, i) as i32,
        false => -(lb.slots(i, lb.top) as i32),
    };
    let i_ = lay.inner;
    let h = lb.span(i) as i32 * lay.row_h;
    Rect::new(i_.x, i_.y + rows * lay.row_h, i_.width, h)
}

/// Whether row `i` is shown whole.
fn whole(lb: &ListBox, lay: &Layout, i: usize) -> bool {
    i >= lb.top && lb.slots(lb.top, i + 1) <= lay.visible
}

pub fn layout(lb: &ListBox, frame: Rect, cm: &ControlMetrics) -> Layout {
    let mut inner = frame.inset(2);
    let (row_h, icon) = match lb.tall {
        true => (cm.text.len(TALL_ROW_H), tall_icon_px(cm)),
        false => (cm.list_row, icon_px(cm)),
    };
    let visible = (inner.height / row_h).max(1) as usize;
    let scrollbar = (lb.slots(0, lb.items.len()) > visible).then(|| {
        let sb = Rect::new(inner.right() - cm.scroll, inner.y, cm.scroll, inner.height);
        inner.width -= cm.scroll;
        sb
    });
    Layout {
        frame,
        inner,
        visible,
        scrollbar,
        thumb_min: cm.thumb_min,
        check: cm.check,
        text: cm.text,
        row_h,
        icon,
    }
}

/// A row's icon edge (logical px): 16 px at 100% text, grown with the text and never smaller.
/// Hosts load the rows' icons at it.
pub fn icon_px(cm: &ControlMetrics) -> i32 {
    cm.text.icon(ICON_SIZE)
}

/// A tall list's icon edge: 32 px at 100% text, grown as [`icon_px`].
pub fn tall_icon_px(cm: &ControlMetrics) -> i32 {
    cm.text.icon(TALL_ICON)
}

/// The picture a row `span` rows high draws in place of its icon in a list of one-row rows
/// (not [`ListBox::tall`]), logical px (w, h): as tall as the row less an inset above and below,
/// and 16:9 wide. A host loads the picture to fit it, aspect kept; the row centres it.
pub fn picture_px(cm: &ControlMetrics, span: usize) -> (i32, i32) {
    picture_size(cm.list_row, cm.text, span)
}

fn picture_size(row_h: i32, text: crate::theme::TextUnits, span: usize) -> (i32, i32) {
    let h = span as i32 * row_h - 2 * text.len(PICTURE_INSET);
    (h * 16 / 9, h)
}

/// The height of a tall row's meter light at the text size of `cm`, logical px.
pub fn tall_meter_light(cm: &ControlMetrics) -> i32 {
    peakmeter::light(cm.text.len(TALL_ROW_H) - 2 * cm.text.len(METER_DY))
}

/// Row `i`'s meter rect, when the row is in view and carries one: [`peakmeter::WIDTH`] wide at
/// the row's right end.
pub fn meter_rect(lb: &ListBox, lay: &Layout, i: usize) -> Option<Rect> {
    lb.meters.get(i)?.as_ref()?;
    if !whole(lb, lay, i) {
        return None;
    }
    let row = row_rect(lb, lay, i);
    let x = lay.inner.right() - lay.text.len(METER_RIGHT) - peakmeter::WIDTH;
    let dy = lay.text.len(METER_DY);
    Some(Rect::new(
        x,
        row.y + dy,
        peakmeter::WIDTH,
        row.height - 2 * dy,
    ))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Row(usize),
    /// A part of the scrollbar, a thumb with its grab offset.
    Bar(BarHit),
    Check(usize),
}

/// Row `i`'s check box, when it is in view: the look's check box side
/// square, at the row's start.
pub fn check_box(lb: &ListBox, lay: &Layout, i: usize) -> Option<Rect> {
    if i >= lb.checks.len() || !whole(lb, lay, i) {
        return None;
    }
    let y = row_rect(lb, lay, i).y + check_dy(lay) + centred_dy(lb, lay, i);
    Some(Rect::new(
        lay.inner.x + lay.text.len(CHECK_X),
        y,
        lay.check,
        lay.check,
    ))
}

/// A check box's top from its row's: centred as at 100% however much the row and the box grew.
fn check_dy(lay: &Layout) -> i32 {
    CHECK_Y + (lay.row_h - ROW_H) / 2 - (lay.check - lay.text.within(lay.check)) / 2
}

/// How far a one-row part (check box, label) sits down row `i` to be centred in it: 0 for a row
/// one row high.
fn centred_dy(lb: &ListBox, lay: &Layout, i: usize) -> i32 {
    (lb.span(i) as i32 - 1) * lay.row_h / 2
}

pub fn scroll_parts(lb: &ListBox, lay: &Layout) -> Option<ScrollParts> {
    lay.scrollbar
        .map(|sb| lb.at(lay.visible).parts(sb, lay.thumb_min))
}

pub fn hit(lb: &ListBox, lay: &Layout, x: i32, y: i32) -> Option<Hit> {
    if let Some(sb) = lay.scrollbar.filter(|sb| sb.contains(x, y)) {
        return lb
            .at(lay.visible)
            .hit(sb, lay.thumb_min, x, y)
            .map(Hit::Bar);
    }
    if !lay.inner.contains(x, y) {
        return None;
    }
    let mut row = lb.top;
    let mut foot = lay.inner.y + lb.span(row) as i32 * lay.row_h;
    while y >= foot {
        row += 1;
        foot += lb.span(row) as i32 * lay.row_h;
    }
    if check_box(lb, lay, row).is_some_and(|b| b.contains(x, y)) {
        return Some(Hit::Check(row));
    }
    (row < lb.items.len() && !lb.is_heading(row)).then_some(Hit::Row(row))
}

impl Hit {
    pub fn bar(self) -> Option<BarHit> {
        match self {
            Hit::Bar(b) => Some(b),
            Hit::Row(_) | Hit::Check(_) => None,
        }
    }
}

/// The top row a thumb grabbed `grab` px below its own top scrolls to
/// when the pointer sits at `y`.
pub fn top_at(lb: &ListBox, lay: &Layout, y: i32, grab: i32) -> usize {
    lay.scrollbar.map_or(lb.top, |sb| {
        lb.at(lay.visible).top_at(sb, lay.thumb_min, y, grab)
    })
}

/// A row's icon x: after its check box in a checked list.
fn icon_x(lb: &ListBox, lay: &Layout) -> i32 {
    if lb.checks.is_empty() {
        ICON_X
    } else {
        lay.text.len(CHECK_TEXT_X)
    }
}

/// A row's label x: a list leaves room for icons only when it is given some, and only a list
/// given icons widens its icon column with the text.
pub fn text_x<I: Borrow<Canvas>>(lb: &ListBox, lay: &Layout, icons: &[Option<I>]) -> i32 {
    let grown = lay.icon - ICON_SIZE;
    match (lb.checks.is_empty(), icons.is_empty()) {
        (true, true) => ICON_X,
        (true, false) => TEXT_X + grown,
        (false, true) => lay.text.len(CHECK_TEXT_X),
        (false, false) => lay.text.len(CHECK_TEXT_X) + TEXT_X - ICON_X + grown,
    }
}

fn row_icon<I: Borrow<Canvas>>(icons: &[Option<I>], i: usize) -> Option<&Canvas> {
    icons.get(i)?.as_ref().map(Borrow::borrow)
}

/// Row `i`'s label x: [`text_x`], or past its picture in a spanning row.
fn row_text_x<I: Borrow<Canvas>>(lb: &ListBox, lay: &Layout, icons: &[Option<I>], i: usize) -> i32 {
    match lb.span(i) {
        1 => text_x(lb, lay, icons),
        n => icon_x(lb, lay) + picture_size(lay.row_h, lay.text, n).0 + PICTURE_GAP,
    }
}

/// The width a row's label is cut to at scale `s`, in device px: from its label x to 2 px
/// short of the rows' right edge, or of the meters' gap in a list with meters.
fn label_room<I: Borrow<Canvas>>(lb: &ListBox, lay: &Layout, icons: &[Option<I>], s: i32) -> i32 {
    let meter = match lb.meters.is_empty() {
        true => 0,
        false => lay.text.len(METER_RIGHT + METER_GAP) + peakmeter::WIDTH - 2,
    };
    (lay.inner.width - text_x(lb, lay, icons) - 2 - meter) * s
}

/// The width a row's label is cut to at scale `s` in device px, and a
/// [`ListBox::detail_right`] column's (0 for another list): its widest entry, at most half the
/// label's room, the label ending a gap short of it.
fn label_and_column<I: Borrow<Canvas>>(
    text: &TextRenderer,
    lb: &ListBox,
    lay: &Layout,
    icons: &[Option<I>],
    s: i32,
    px: u32,
) -> (i32, i32) {
    let room = label_room(lb, lay, icons, s);
    let widest = match lb.detail_right && !lb.tall {
        true => (lb.detail.iter()).map(|d| text.measure(d, false, px)).max(),
        false => None,
    };
    match widest.unwrap_or(0).min(room / 2) {
        column if column > 0 => ((room - column - DETAIL_GAP * s).max(0), column),
        _ => (room, 0),
    }
}

/// The rows [`draw`] shows (a partly shown last one included) whose labels it cuts to end in
/// "...": a host shows such a label whole in a tip. `px` and `s` are as [`draw`] takes them.
pub fn cut_rows<I: Borrow<Canvas>>(
    text: &TextRenderer,
    lb: &ListBox,
    lay: &Layout,
    icons: &[Option<I>],
    s: i32,
    px: u32,
) -> Vec<usize> {
    let room = label_and_column(text, lb, lay, icons, s, px).0;
    (lb.top..lb.items.len())
        .take_while(|&i| row_rect(lb, lay, i).y < lay.inner.bottom())
        .filter(|&i| !lb.is_heading(i))
        .filter(|&i| {
            text.cuts(
                &lb.items[i],
                row_room(lb, lay, icons, i, room, s),
                false,
                px,
            )
        })
        .collect()
}

/// Row `i`'s label room at scale `s`: the list's `room`, less a spanning row's wider picture.
fn row_room<I: Borrow<Canvas>>(
    lb: &ListBox,
    lay: &Layout,
    icons: &[Option<I>],
    i: usize,
    room: i32,
    s: i32,
) -> i32 {
    room - (row_text_x(lb, lay, icons, i) - text_x(lb, lay, icons)) * s
}

/// Heading row `i` in `row` (device px), clipped to `inner`: its label at the rows' icons, cut
/// to end in "...", then a rule to the list's edge.
#[expect(clippy::too_many_arguments)]
fn draw_heading_row(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    lb: &ListBox,
    i: usize,
    row: Rect,
    inner: Rect,
    px: u32,
) {
    let Paint { cs, s, .. } = *p;
    let x = row.x + ICON_X * s;
    let label = text.ellipsize(&lb.items[i], row.right() - 2 * s - x, false, px);
    let tw = text.pinned(label.lang).measure(&label.text, false, px);
    let tr = Rect::new(x, row.y, row.right() - x, row.height);
    text.pinned(label.lang).draw_clipped(
        c,
        tr,
        row.intersect(&inner),
        &label.text,
        false,
        cs.gray_text,
        Align::Left,
        px,
    );
    let (x0, x1) = (x + tw + RULE_GAP * s, row.right() - RULE_GAP * s);
    if x0 < x1 {
        let y = row.y + (row.height / s / 2 - 1) * s;
        c.with_clip(inner, |c| c.etched_hline_t(x0, x1, y, cs, s));
    }
}

/// Draw the box; `icons` is parallel to the items ([`icon_px`] at the scale, or None for
/// no icon), drawn after the check boxes in a checked list. A label too long for its row ends in
/// "...", and a partly visible last row is clipped.
#[expect(clippy::too_many_arguments)]
pub fn draw<I: Borrow<Canvas>>(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    lb: &ListBox,
    lay: &Layout,
    icons: &[Option<I>],
    bar: Lit<ScrollHit>,
    px: u32,
) {
    draw_focused(c, text, p, lb, lay, icons, bar, false, px);
}

/// [`draw`] for a list that may hold the keyboard: with `ring`, the row the keys move from (the
/// selected one, else the first) carries the focus mark.
#[expect(clippy::too_many_arguments)]
pub fn draw_focused<I: Borrow<Canvas>>(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    lb: &ListBox,
    lay: &Layout,
    icons: &[Option<I>],
    bar: Lit<ScrollHit>,
    ring: bool,
    px: u32,
) {
    let Paint { cs, s, .. } = *p;
    let first = || lb.past_headings(0, true).unwrap_or(0);
    let ringed = (ring && lb.enabled).then(|| lb.selected.unwrap_or_else(first));
    let frame = lay.frame.scaled(s);
    let fill = match lb.enabled {
        true => cs.window,
        false => cs.button_face,
    };
    c.fill_rect(frame, fill);
    draw_field_frame(c, p, frame, fill);
    if let Some(sb) = lay.scrollbar {
        let total = match lb.enabled {
            true => lb.items.len(),
            false => 0,
        };
        let view = lb.at(lay.visible).visible;
        draw_scrollbar(c, p, sb.scaled(s), lb.top, view, total, bar);
    }
    let inner = lay.inner.scaled(s);
    // A taller row (grown text) centres its check box and icon down the row.
    let icon_dy = match lb.tall {
        true => (lay.row_h - lay.icon) / 2 * s,
        false => (lay.row_h - lay.icon - 1) / 2 * s,
    };

    let slot = lay.icon * s;
    let (label_w, column) = label_and_column(text, lb, lay, icons, s, px);
    let mut y = inner.y;
    for i in lb.top..lb.items.len() {
        if y >= inner.bottom() {
            break;
        }
        let rh = lb.span(i) as i32 * lay.row_h * s;
        if lb.is_heading(i) {
            let row = Rect::new(inner.x, y, inner.width, rh);
            draw_heading_row(c, text, p, lb, i, row, inner, px);
            y += rh;
            continue;
        }
        // A spanning row's one-row parts: its check box, label and detail.
        let ly = y + centred_dy(lb, lay, i) * s;
        let row = Rect::new(inner.x, y, inner.width, rh).intersect(&inner);
        // A look that boxes its items boxes the selected and the hot row, 1 px in from
        // either side, under its icon and its text, which stay as they are.
        let mark = Mark {
            selected: lb.enabled && lb.selected == Some(i),
            hot: lb.enabled && lb.hot == Some(i),
            ring: ringed == Some(i),
            ..Mark::default()
        };
        let boxed = c.with_clip(inner, |c| {
            let r = Rect::new(inner.x + s, y, inner.width - 2 * s, rh);
            item::draw_item(c, p, r, mark)
        });
        if let Some(&checked) = lb.checks.get(i) {
            let b = Rect::new(
                inner.x + lay.text.len(CHECK_X) * s,
                ly + check_dy(lay) * s,
                lay.check * s,
                lay.check * s,
            );
            if b.bottom() <= inner.bottom() {
                draw_list_check(c, p, b, checked);
            }
        }
        let icon_x = inner.x + icon_x(lb, lay) * s;
        if let (Some(pic), n @ 2..) = (row_icon(icons, i), lb.span(i)) {
            let (pw, ph) = picture_size(lay.row_h, lay.text, n);
            let x = icon_x + (pw * s - pic.width as i32) / 2;
            let y = y + lay.text.len(PICTURE_INSET) * s + (ph * s - pic.height as i32) / 2;
            let clip = Rect::new(x, y, pic.width as i32, pic.height as i32).intersect(&inner);
            c.blit_over_clipped(x, y, pic, clip);
        } else if let Some(ic) = row_icon(icons, i) {
            let ic = &*crate::icon::on_ground(ic, fill, cs.window_text, s);
            // An icon smaller than the column (not yet loaded at the text size) sits centred in it.
            let icon_x = icon_x + ((slot - ic.width as i32) / 2).max(0);
            let iy = y + icon_dy + ((slot - ic.height as i32) / 2).max(0);
            let clip = Rect::new(icon_x, iy, ic.width as i32, ic.height as i32).intersect(&inner);
            c.blit_over_clipped(icon_x, iy, ic, clip);
        }
        let detail = lb.detail.get(i).filter(|d| !d.is_empty());
        // A tall row's label fills its top half and its detail the half under it.
        let line_h = match lb.tall && detail.is_some() {
            true => lay.row_h / 2 * s,
            false => lay.row_h * s,
        };
        let tx = inner.x + row_text_x(lb, lay, icons, i) * s;
        let label_w = row_room(lb, lay, icons, i, label_w, s);
        let item = lb.items[i].as_str();
        let label = match lb.names_mark.and_then(|m| Some((m, item.split_once(m)?))) {
            Some((mark, (a, b))) => text.ellipsize_names((a, mark, b), label_w, false, px),
            None => {
                let keep = lb.keep.get(i).copied().unwrap_or(0);
                text.ellipsize_keeping(item, keep, label_w, false, px)
            }
        };
        let tw = text.pinned(label.lang).measure(&label.text, false, px);
        let greyed = !lb.enabled || lb.greyed.get(i).copied().unwrap_or(false);
        let (fg, bg) = if mark.selected && !boxed {
            (cs.hilight_text, Some(cs.hilight))
        } else if greyed && !mark.selected {
            (cs.gray_text, None)
        } else {
            (cs.button_text, None)
        };
        let band = Rect::new(tx - 2 * s, ly, tw + 4 * s, line_h).intersect(&row);
        if let Some(bg) = bg {
            c.fill_rect(band, bg);
        }
        // A partly shown row keeps the baseline of a whole one; only the clip shrinks.
        let tr = Rect::new(tx, ly, (inner.right() - tx).max(0), line_h);
        text.pinned(label.lang)
            .draw_clipped(c, tr, row, &label.text, false, fg, Align::Left, px);
        if mark.ring && !boxed {
            draw_focus_ring(c, p, band, fg);
        }
        if let Some(d) = detail.filter(|_| column > 0) {
            let ink = match greyed && !mark.selected {
                true => cs.gray_text,
                false => cs.button_text,
            };
            let dr = Rect::new(inner.right() - 2 * s - column, ly, column, line_h);
            let shown = text.ellipsize(d, column, false, px);
            text.pinned(shown.lang).draw_clipped(
                c,
                dr,
                row,
                &shown.text,
                false,
                ink,
                Align::Right,
                px,
            );
        } else if let Some(d) = detail {
            let (dx, dy, dw) = match lb.tall {
                true => {
                    let room = label_room(lb, lay, icons, s);
                    (tx, ly + line_h, row_room(lb, lay, icons, i, room, s))
                }
                false => {
                    let dx = tx + tw + DETAIL_GAP * s;
                    (dx, ly, (inner.right() - dx - 2 * s).max(0))
                }
            };
            let shown = text.ellipsize(d, dw, false, px);
            let dr = Rect::new(dx, dy, dw, line_h);
            let ink = match boxed && mark.selected {
                true => item::dimmed_on_selection(p),
                false => cs.gray_text,
            };
            text.pinned(shown.lang).draw_clipped(
                c,
                dr,
                row,
                &shown.text,
                false,
                ink,
                Align::Left,
                px,
            );
        }
        if let (Some(Some(m)), Some(r)) = (lb.meters.get(i), meter_rect(lb, lay, i)) {
            c.with_clip(inner, |c| peakmeter::draw(c, p, m, &peakmeter::layout(r)));
        }
        y += rh;
    }
}

/// The list box's `access` part: a list with one option per item, the
/// selected one marked. The list's bounds are the rows shown whole, so a row
/// scrolled out lies outside them ([`access::row_bounds`]), where a reader can
/// ask to scroll it in. A heading is a group named by it around its rows. Returns
/// the node that has the focus when the list does: the selected row, else
/// the list.
pub fn access(
    lb: &ListBox,
    lay: &Layout,
    tree: &mut Tree,
    parent: NodeId,
    key: impl std::hash::Hash,
) -> NodeId {
    let mut n = access::node(Role::ListBox, shown(lb, lay));
    access::focusable(&mut n, lb.enabled);
    let id = tree.push(parent, key, n);
    let mut focus = id;
    // The rows of each heading so far, the heading's node first.
    let mut groups: Vec<Vec<NodeId>> = Vec::new();
    let mut top = Vec::new();
    for (i, item) in lb.items.iter().enumerate() {
        if lb.is_heading(i) {
            let mut g = access::node(Role::Group, row_rect(lb, lay, i));
            g.set_label(item.as_str());
            g.set_bounds(access::row_bounds(shown(lb, lay), row_rect(lb, lay, i)));
            let gid = tree.push(id, i, g);
            groups.push(vec![gid]);
            top.push(gid);
            continue;
        }
        let mut o = Node::new(Role::ListBoxOption);
        o.set_label(item.as_str());
        let described = |v: &Vec<String>| v.get(i).filter(|d| !d.is_empty()).cloned();
        if let Some(d) = described(&lb.detail).or_else(|| described(&lb.tips)) {
            o.set_description(d);
        }
        o.set_bounds(access::row_bounds(shown(lb, lay), row_rect(lb, lay, i)));
        o.set_selected(lb.selected == Some(i));
        if !lb.enabled || (lb.greyed_unavailable && lb.greyed.get(i).copied().unwrap_or(false)) {
            o.set_disabled();
        }
        if let Some(&checked) = lb.checks.get(i) {
            o.set_toggled(checked.into());
        }
        if !lb.headings.is_empty() {
            // Its place in the list, which ScrollIntoView scrolls to, counts the headings.
            o.set_row_index(i);
        }
        let oid = tree.push(id, i, o);
        match groups.last_mut() {
            Some(g) => g.push(oid),
            None => top.push(oid),
        }
        if let (Some(Some(m)), Some(r)) = (lb.meters.get(i), meter_rect(lb, lay, i)) {
            peakmeter::access(m, &peakmeter::layout(r), tree, oid);
        }
        if lb.selected == Some(i) {
            focus = oid;
        }
    }
    if !groups.is_empty() {
        for g in groups {
            span_group(tree, g[0], g[1..].to_vec());
        }
        if let Some(n) = tree.get_mut(id) {
            n.set_children(top);
        }
    }
    focus
}

/// Puts the rows `under` group `g`, which then spans them.
pub(crate) fn span_group(tree: &mut Tree, g: NodeId, under: Vec<NodeId>) {
    let span = (under.iter())
        .filter_map(|&id| tree.get(id)?.bounds())
        .fold(tree.get(g).and_then(|n| n.bounds()), |u, b| {
            Some(u.map_or(b, |u| u.union(b)))
        });
    if let Some(n) = tree.get_mut(g) {
        if let Some(b) = span {
            n.set_bounds(b);
        }
        n.set_children(under);
    }
}

/// A filter field over a list box, as the launcher and the clipboard
/// history draw them: `edit` in the sunken `field` as a text input, then
/// the list at `lay`, the field read as `names.0` and the list as `names.1`. Returns the
/// highlighted row's node, else the field's: the arrows move the highlight while the
/// text stays in the field, so a reader follows the row.
#[allow(clippy::too_many_arguments)]
pub fn access_filtered(
    edit: &crate::textedit::TextEdit,
    names: (&str, &str),
    field: Rect,
    lb: &ListBox,
    lay: Option<&Layout>,
    text: &TextRenderer,
    px: u32,
    tree: &mut Tree,
    parent: NodeId,
) -> NodeId {
    let inner_w = field.width - 2 * crate::classic::widgets::FIELD_PAD;
    let first = crate::classic::widgets::edit_first_visible(text, edit, inner_w, px, 0);
    let f = crate::classic::widgets::access_edit(
        edit, first, false, field, true, text, px, tree, parent, "field",
    );
    if let Some(n) = tree.get_mut(f) {
        n.set_label(names.0);
    }
    let Some(lay) = lay else {
        return f;
    };
    let row = access(lb, lay, tree, parent, "rows");
    if let Some(n) = tree.get_mut(Tree::id_of(parent, "rows")) {
        n.set_label(names.1);
    }
    match lb.selected {
        Some(_) => row,
        None => f,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::look::classic_paint;
    use crate::theme::{Color, FontConfig, Theme};

    const NO_ICONS: &[Option<Canvas>] = &[];

    fn names(n: usize) -> Vec<String> {
        (0..n).map(|i| format!("Item {i}")).collect()
    }

    #[test]
    fn a_reader_hears_a_rows_detail_else_its_tip_after_its_name() {
        use crate::access::{ROOT, Tree};
        let lb = ListBox {
            detail: vec!["Reprise".into(), String::new(), String::new()],
            tips: vec![String::new(), "/p/a/default.png".into()],
            ..ListBox::new(names(3), None)
        };
        let l = layout(&lb, Rect::new(0, 0, 200, 80), &ControlMetrics::CLASSIC);
        let mut tree = Tree::window("Background", (200, 80));
        access(&lb, &l, &mut tree, ROOT, "list");
        let read = |name: &str| {
            let row = tree.find(Role::ListBoxOption, name).expect("a row");
            tree.get(row).unwrap().description().map(str::to_string)
        };
        assert_eq!(read("Item 0").as_deref(), Some("Reprise"));
        assert_eq!(read("Item 1").as_deref(), Some("/p/a/default.png"));
        assert_eq!(read("Item 2"), None);
    }

    #[test]
    fn a_row_cut_short_shows_the_end_it_keeps() {
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let paint = classic_paint(&theme.colors, 1);
        let drawn = |login: &str, kept: bool| {
            let end = format!(" ({login})");
            let lb = ListBox {
                keep: vec![if kept { end.len() } else { 0 }],
                ..ListBox::new(vec![format!("{}{end}", "Jo Doe ".repeat(20))], None)
            };
            let l = layout(&lb, Rect::new(0, 0, 200, 40), &ControlMetrics::CLASSIC);
            let mut c = Canvas::new(200, 40);
            draw(&mut c, &text, &paint, &lb, &l, NO_ICONS, None, 11);
            c
        };
        assert!(drawn("jo", false) == drawn("al", false), "no end is kept");
        assert!(
            drawn("jo", true) != drawn("al", true),
            "the user name shows"
        );
    }

    #[test]
    fn a_greyed_row_stays_pickable_unless_its_list_makes_it_unavailable() {
        use crate::access::{ROOT, Tree};
        use accesskit::{Action, Toggled};
        let read = |unavailable: bool| {
            let lb = ListBox {
                greyed: vec![false, true],
                greyed_unavailable: unavailable,
                checks: vec![false, true],
                ..ListBox::new(names(2), Some(0))
            };
            let l = layout(&lb, Rect::new(0, 0, 200, 80), &ControlMetrics::CLASSIC);
            let mut tree = Tree::window("List", (200, 80));
            access(&lb, &l, &mut tree, ROOT, "list");
            let n = tree
                .get(tree.find(Role::ListBoxOption, "Item 1").unwrap())
                .unwrap();
            (
                n.is_disabled(),
                n.supports_action(Action::Click),
                n.toggled(),
            )
        };
        assert_eq!(read(false), (false, true, Some(Toggled::True)), "dimmed");
        assert_eq!(
            read(true),
            (true, false, Some(Toggled::True)),
            "unavailable"
        );
    }

    #[test]
    fn rows_are_17_px_and_the_bar_takes_the_right_16() {
        let lb = ListBox::new(names(20), Some(0));
        let l = layout(&lb, Rect::new(24, 257, 271, 113), &ControlMetrics::CLASSIC);
        assert_eq!(l.inner, Rect::new(26, 259, 251, 109));
        assert_eq!(l.visible, 6);
        assert_eq!(l.scrollbar, Some(Rect::new(277, 259, 16, 109)));
        assert_eq!(hit(&lb, &l, 100, 259 + 17 * 2 + 3), Some(Hit::Row(2)));
        assert_eq!(hit(&lb, &l, 285, 262), Some(Hit::Bar(BarHit::Back)));
        assert_eq!(hit(&lb, &l, 285, 360), Some(Hit::Bar(BarHit::Forward)));
        assert_eq!(hit(&lb, &l, 285, 280), Some(Hit::Bar(BarHit::Thumb(5))));
        assert_eq!(hit(&lb, &l, 285, 320), Some(Hit::Bar(BarHit::PageForward)));
        assert_eq!(top_at(&lb, &l, 280, 5), 0);
        assert_eq!(top_at(&lb, &l, 334, 5), 14);
        assert_eq!(top_at(&lb, &l, 999, 5), 14);
        let mut end = ListBox::new(names(20), Some(0));
        end.top = 14;
        assert_eq!(hit(&end, &l, 285, 280), Some(Hit::Bar(BarHit::PageBack)));
        let short = ListBox::new(names(3), None);
        assert!(
            layout(&short, Rect::new(0, 0, 100, 100), &ControlMetrics::CLASSIC)
                .scrollbar
                .is_none()
        );
    }

    #[test]
    fn selection_scrolls_into_view() {
        let mut lb = ListBox::new(names(20), Some(0));
        assert!(lb.step(1, 6));
        assert_eq!((lb.selected, lb.top), (Some(1), 0));
        assert!(lb.step(10, 6));
        assert_eq!((lb.selected, lb.top), (Some(11), 6));
        assert!(lb.step(-100, 6));
        assert_eq!((lb.selected, lb.top), (Some(0), 0));
        assert!(lb.scroll(3, 6));
        assert_eq!(lb.top, 3);
        assert!(!lb.scroll(100, 6) || lb.top == 14);
    }

    #[test]
    fn a_scroll_leaves_no_row_hot_until_the_pointer_moves() {
        let mut lb = ListBox::new(names(20), Some(0));
        lb.hot = Some(2);
        assert!(lb.scroll(3, 6));
        assert_eq!(lb.hot, None, "the row under the pointer moved away");
        lb.hot = Some(4);
        assert!(lb.step(10, 6));
        assert_eq!(lb.hot, None, "following the selection scrolled too");
        lb.hot = Some(8);
        assert!(lb.step(-1, 6));
        assert_eq!(lb.hot, Some(8), "a step inside the view keeps it");
    }

    /// `w` from "Other Programs:" skips the Write above it and scrolls
    /// Web Browser into view; a second `w`, typed apart, wraps round to Write.
    #[test]
    fn a_letter_jumps_to_the_next_row_starting_with_it() {
        let rows = [
            "Write",
            "Other Programs:",
            "Image Viewer",
            "Notepad",
            "Draw",
            "Web Browser",
        ];

        let mut lb = ListBox::new(rows.iter().map(|s| s.to_string()).collect(), Some(1));
        assert_eq!(lb.jump('w', 3), Some(true));
        assert_eq!((lb.selected, lb.top), (Some(5), 3), "scrolled into view");
        lb.typed = TypeAhead::default();
        assert_eq!(lb.jump('z', 3), None);
        lb.typed = TypeAhead::default();
        assert_eq!(lb.jump('w', 3), Some(true));
        assert_eq!(lb.selected, Some(0));
    }

    #[test]
    fn letters_typed_together_jump_by_their_prefix() {
        let rows = ["Date and Time", "Disk Usage", "Notepad", "Notes"];
        let mut lb = ListBox::new(rows.iter().map(|s| s.to_string()).collect(), Some(0));
        for c in "note".chars() {
            lb.jump(c, 4);
        }
        assert_eq!(lb.selected, Some(2));
        assert_eq!(lb.jump('s', 4), Some(true));
        assert_eq!(lb.selected, Some(3), "\"notes\"");
    }

    #[test]
    fn a_refill_takes_the_new_rows_and_goes_on_with_the_name_typed() {
        let list = |rows: &[&str]| ListBox::new(rows.iter().map(|s| s.to_string()).collect(), None);
        let mut lb = list(&["Dunes", "Lake"]);
        lb.jump('d', 4);
        let new = list(&["Desert", "Dunes", "Lake"]);
        lb.refill(new.clone());
        assert_eq!((&lb.items, lb.selected), (&new.items, None));
        lb.jump('u', 4);
        assert_eq!(lb.selected, Some(1), "\"du\"");
    }

    #[test]
    fn draws_the_selected_label_on_the_highlight() {
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let cs = &theme.colors;
        let lb = ListBox::new(vec!["(None)".into(), "Dunes".into()], Some(0));
        let frame = Rect::new(24, 257, 271, 113);
        let l = layout(&lb, frame, &ControlMetrics::CLASSIC);
        let mut c = Canvas::new(320, 400);
        draw(
            &mut c,
            &text,
            &classic_paint(cs, 1),
            &lb,
            &l,
            &[None::<Canvas>, None],
            None,
            11,
        );
        assert_eq!(c.get(24, 257), cs.button_shadow.argb());
        assert_eq!(c.get(26, 259), cs.window.argb());
        assert_eq!(
            c.get(46, 259),
            cs.hilight.argb(),
            "highlight from text x - 2"
        );
        assert_eq!(c.get(46, 275), cs.hilight.argb(), "17 rows tall");
        assert_eq!(c.get(46, 276), cs.window.argb());
        assert_eq!(c.get(45, 265), cs.window.argb());
    }

    #[test]
    fn a_partly_shown_last_row_shows_the_top_of_the_whole_row() {
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let cs = &theme.colors;
        let rows = ["Ridges (blue)", "Terraces (spring)", "Terraces (dusk)"];
        let mut lb = ListBox::new(rows.map(String::from).to_vec(), None);
        lb.detail = vec!["Reprise".into(); 3];
        let paint = classic_paint(cs, 1);
        let drawn = |height: i32| {
            let l = layout(&lb, Rect::new(0, 0, 200, height), &ControlMetrics::CLASSIC);
            let mut c = Canvas::new(200, 60);
            draw(&mut c, &text, &paint, &lb, &l, NO_ICONS, None, 11);
            (c, l.inner)
        };
        let (whole, _) = drawn(4 + 2 * 17);
        let (cut, inner) = drawn(4 + 17 + 9);
        let ink = |c: &Canvas| {
            (inner.x..inner.right())
                .flat_map(|x| (inner.y + 17..inner.bottom()).map(move |y| (x, y)))
                .filter(|&(x, y)| c.get(x, y) != cs.window.argb())
                .collect::<Vec<_>>()
        };
        assert!(
            !ink(&whole).is_empty(),
            "the second row has ink in its top 9 px"
        );
        assert_eq!(
            ink(&cut),
            ink(&whole),
            "the cut row shows the whole row's top 9 px"
        );
    }

    /// A row's check box takes the icon's place, 3 px in and 2 px down,
    /// and draws ticked or clear.
    #[test]
    fn checks_draw_flat_before_the_labels() {
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let cs = &theme.colors;
        let mut lb = ListBox::new(vec!["Volume Control".into(), "Firefox".into()], None);
        lb.checks = vec![true, false];
        let l = layout(&lb, Rect::new(0, 0, 150, 60), &ControlMetrics::CLASSIC);
        assert_eq!(check_box(&lb, &l, 0), Some(Rect::new(8, 4, 13, 13)));
        assert_eq!(check_box(&lb, &l, 1), Some(Rect::new(8, 21, 13, 13)));
        assert_eq!(hit(&lb, &l, 11, 25), Some(Hit::Check(1)));
        assert_eq!(hit(&lb, &l, 60, 25), Some(Hit::Row(1)));
        let mut c = Canvas::new(150, 60);
        draw(
            &mut c,
            &text,
            &classic_paint(cs, 1),
            &lb,
            &l,
            NO_ICONS,
            None,
            11,
        );
        let ink = cs.window_text.argb();
        for (x, y) in [(8, 4), (9, 5), (20, 16), (19, 15)] {
            assert_eq!(c.get(x, y), ink, "({x}, {y}): the 2 px frame");
        }
        assert_eq!(c.get(10, 6), cs.window.argb(), "white inside it");
        let ticked = |r: Rect| {
            (r.x + 3..r.right() - 3)
                .flat_map(|x| (r.y + 3..r.bottom() - 3).map(move |y| (x, y)))
                .filter(|&(x, y)| c.get(x, y) == ink)
                .count()
        };
        assert!(
            ticked(Rect::new(8, 4, 13, 13)) > 0,
            "the first row is ticked"
        );
        assert_eq!(ticked(Rect::new(8, 21, 13, 13)), 0, "the second is clear");
        let label = (0..150).find(|&x| (4..17).any(|y| c.get(x, y) == ink && x > 21));
        assert!(
            label.is_some_and(|x| x >= 2 + 25),
            "the label 25 px in: {label:?}"
        );
    }

    #[test]
    fn a_checked_list_given_icons_draws_each_after_its_box() {
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let cs = &theme.colors;
        let mut lb = ListBox::new(vec!["Pass".into(), "Notes".into()], None);
        lb.checks = vec![true, false];
        let l = layout(&lb, Rect::new(0, 0, 150, 60), &ControlMetrics::CLASSIC);
        let mut icon = Canvas::new(16, 16);
        icon.fill_rect(Rect::new(0, 0, 16, 16), Color::rgb(0, 128, 0));
        let mut c = Canvas::new(150, 60);
        let icons = [Some(icon), None];
        draw(
            &mut c,
            &text,
            &classic_paint(cs, 1),
            &lb,
            &l,
            &icons,
            None,
            11,
        );
        let green = Color::rgb(0, 128, 0).argb();
        assert_eq!(c.get(2 + 25, 2), green, "the icon 25 px in");
        assert_eq!(c.get(2 + 25 + 15, 17), green, "16 px square");
        assert_eq!(c.get(2 + 24, 8), cs.window.argb(), "clear of the box");
        assert_ne!(c.get(8, 4), green, "the box keeps its frame");
        let ink = cs.window_text.argb();
        let label =
            |y0: i32| (2 + 25 + 16..150).find(|&x| (y0..y0 + 13).any(|y| c.get(x, y) == ink));
        assert!(
            label(4).is_some_and(|x| x >= 2 + 25 + 19),
            "the label 19 px past the icon: {:?}",
            label(4)
        );
        assert!(
            label(21).is_some_and(|x| x >= 2 + 25 + 19),
            "a row without an icon keeps the label in line: {:?}",
            label(21)
        );
    }

    #[test]
    fn a_plain_list_sets_its_labels_at_the_edge_and_ends_a_long_one_in_dots() {
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let long = "MesloLGL Nerd Font Propo";
        let lb = ListBox::new(vec![long.into(), "Tahoma".into()], None);
        let l = layout(&lb, Rect::new(0, 0, 100, 40), &ControlMetrics::CLASSIC);
        assert_eq!(text_x(&lb, &l, NO_ICONS), ICON_X, "no room kept for icons");
        let mut c = Canvas::new(100, 40);
        let ((), cut) = crate::pins::shortened_text(|| {
            draw(
                &mut c,
                &text,
                &classic_paint(&theme.colors, 1),
                &lb,
                &l,
                NO_ICONS,
                None,
                11,
            )
        });
        let cut: Vec<_> = cut.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(cut, [long], "only the long label is shortened");
    }

    #[test]
    fn a_greyed_row_draws_its_label_in_gray_text() {
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let cs = &theme.colors;
        let mut lb = ListBox::new(vec!["Speaker".into(), "HDMI".into()], Some(0));
        lb.greyed = vec![false, true];
        let l = layout(&lb, Rect::new(0, 0, 120, 40), &ControlMetrics::CLASSIC);
        let mut c = Canvas::new(120, 40);
        draw(
            &mut c,
            &text,
            &classic_paint(cs, 1),
            &lb,
            &l,
            NO_ICONS,
            None,
            11,
        );
        let x = l.inner.x + text_x(&lb, &l, NO_ICONS);
        let row = |i: i32| Rect::new(x, l.inner.y + i * ROW_H, 60, ROW_H);
        let inks = |r: Rect, col: Color| {
            (r.y..r.bottom()).any(|y| (r.x..r.right()).any(|x| c.get(x, y) == col.argb()))
        };
        assert!(
            inks(row(1), cs.gray_text),
            "the greyed row inks in gray_text"
        );
        assert!(!inks(row(1), cs.button_text), "and not in button_text");
        assert!(
            inks(row(0), cs.hilight_text),
            "the selected row keeps the highlight"
        );
    }

    #[test]
    fn a_greyed_list_draws_grey_rows_on_the_face_with_no_selection_and_reads_disabled() {
        use crate::access::{ROOT, Tree};
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let cs = &theme.colors;
        let lb = ListBox {
            enabled: false,
            ..ListBox::new(vec!["Login".into(), "Logout".into()], Some(0))
        };
        let l = layout(&lb, Rect::new(0, 0, 120, 40), &ControlMetrics::CLASSIC);
        let mut c = Canvas::new(120, 40);
        draw(
            &mut c,
            &text,
            &classic_paint(cs, 1),
            &lb,
            &l,
            NO_ICONS,
            None,
            11,
        );
        let x = l.inner.x + text_x(&lb, &l, NO_ICONS);
        let row = |i: i32| Rect::new(x - 2, l.inner.y + i * ROW_H, 60, ROW_H);
        let inks = |r: Rect, col: Color| {
            (r.y..r.bottom()).any(|y| (r.x..r.right()).any(|x| c.get(x, y) == col.argb()))
        };
        assert_eq!(
            c.get(l.inner.x, l.inner.y),
            cs.button_face.argb(),
            "the face fills it"
        );
        for i in [0, 1] {
            assert!(inks(row(i), cs.gray_text), "row {i} inks in gray_text");
            assert!(!inks(row(i), cs.hilight), "row {i} shows no highlight");
            assert!(!inks(row(i), cs.button_text), "row {i} has no live text");
        }
        let mut tree = Tree::window("List", (120, 40));
        access(&lb, &l, &mut tree, ROOT, "list");
        let list = tree.nodes().find(|(_, n)| n.role() == Role::ListBox);
        assert!(list.unwrap().1.is_disabled(), "the list reads disabled");
        let login = tree
            .get(tree.find(Role::ListBoxOption, "Login").unwrap())
            .unwrap();
        assert!(login.is_disabled(), "and so does each row");
        assert!(!login.supports_action(accesskit::Action::Click));
    }

    #[test]
    fn a_greyed_list_that_overflows_draws_grey_arrows_and_no_thumb() {
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let cs = &theme.colors;
        let bar = |enabled: bool| {
            let lb = ListBox {
                enabled,
                ..ListBox::new(names(10), Some(0))
            };
            let l = layout(&lb, Rect::new(0, 0, 120, 60), &ControlMetrics::CLASSIC);
            let mut c = Canvas::new(120, 60);
            draw(
                &mut c,
                &text,
                &classic_paint(cs, 1),
                &lb,
                &l,
                NO_ICONS,
                None,
                11,
            );
            let sb = l.scrollbar.expect("ten rows overflow the list");
            // The up arrow's glyph, inside its button's edges.
            let up = Rect::new(sb.x + 3, sb.y + 3, sb.width - 6, sb.width - 6);
            let track = Rect::new(sb.x, sb.y + sb.width, sb.width, sb.height - 2 * sb.width);
            let inks = |r: Rect, col: Color| {
                (r.y..r.bottom()).any(|y| (r.x..r.right()).any(|x| c.get(x, y) == col.argb()))
            };
            (
                inks(up, cs.gray_text),
                inks(up, cs.button_text),
                inks(track, cs.button_dk_shadow),
            )
        };
        assert_eq!(
            bar(true),
            (false, true, true),
            "a live bar: black arrows and a thumb"
        );
        assert_eq!(
            bar(false),
            (true, false, false),
            "a greyed bar: gray_text arrows and no thumb"
        );
    }

    #[test]
    fn a_detail_draws_dimmed_after_the_label_and_off_the_highlight() {
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let cs = &theme.colors;
        let mut lb = ListBox::new(vec!["notes.txt".into()], Some(0));
        lb.detail = vec!["~/Documents".into()];
        let l = layout(&lb, Rect::new(0, 0, 300, 21), &ControlMetrics::CLASSIC);
        let mut c = Canvas::new(300, 21);
        draw(
            &mut c,
            &text,
            &classic_paint(cs, 1),
            &lb,
            &l,
            NO_ICONS,
            None,
            11,
        );
        let tw = text.measure("notes.txt", false, 11);
        let dx = l.inner.x + text_x(&lb, &l, NO_ICONS) + tw + DETAIL_GAP;
        let r = Rect::new(dx, l.inner.y, 80, ROW_H);
        let inks = |col: Color| {
            (r.y..r.bottom()).any(|y| (r.x..r.right()).any(|x| c.get(x, y) == col.argb()))
        };
        assert!(inks(cs.gray_text), "the detail inks in gray_text");
        assert!(!inks(cs.hilight), "the highlight stops at the label");
        assert_eq!(
            c.get(dx - 3, l.inner.y + 8),
            cs.window.argb(),
            "window between the highlight and the detail"
        );
    }

    #[test]
    fn dark_glass_lightens_the_detail_on_a_selected_box_focused_or_not() {
        use crate::interface::Interface;
        crate::pins::fonts();
        let mut lb = ListBox::new(vec!["Dummy Output".into(), "HDMI".into()], Some(0));
        lb.detail = vec!["Default Device".into(); 2];
        let mut got = Vec::new();
        for (mode, on_box) in [
            (crate::glass::Mode::Light, None),
            (
                crate::glass::Mode::Dark,
                Some(crate::glass::DARK_DIMMED_ON_SELECTION),
            ),
        ] {
            let g = crate::glass::Settings {
                mode,
                ..Default::default()
            };
            let base =
                crate::interfaces::theme_with(Interface::Glass, Default::default(), false, &g);
            let l = layout(&lb, Rect::new(0, 0, 300, 40), &base.controls());
            for (active, s) in [true, false].into_iter().flat_map(|a| [(a, 1), (a, 2)]) {
                let theme = base.scaled(s);
                let text = TextRenderer::load(&theme.fonts);
                let p = Paint {
                    active,
                    ..theme.paint()
                };
                let mut c = Canvas::new(300 * s as u32, 40 * s as u32);
                draw(
                    &mut c,
                    &text,
                    &p,
                    &lb,
                    &l,
                    NO_ICONS,
                    None,
                    theme.fonts.size_px,
                );
                let at = format!("{mode:?} active {active} scale {s}");
                got.push((at.clone(), crate::pins::fnv(&c)));
                let dx = l.inner.x + text_x(&lb, &l, NO_ICONS) + DETAIL_GAP;
                let detail = |i: usize| {
                    let x = dx * s + text.measure(&lb.items[i], false, theme.fonts.size_px);
                    let y = (l.inner.y + i as i32 * l.row_h) * s;
                    Rect::new(x, y, l.inner.right() * s - x, l.row_h * s)
                };
                let pixels = |r: Rect| {
                    (r.y..r.bottom()).flat_map(move |y| (r.x..r.right()).map(move |x| (x, y)))
                };
                let red = |(x, y)| (c.get(x, y) >> 16) & 0xFF;
                let grey = u32::from(p.cs.gray_text.r);
                let keeps_grey =
                    |r: Rect| pixels(r).any(|(x, y)| c.get(x, y) == p.cs.gray_text.argb());
                match on_box {
                    // Grey ink blended over a darker ground never comes out lighter than itself.
                    Some(ink) => {
                        let lightest = |r: Rect| pixels(r).map(red).max().unwrap_or(0);
                        assert!(
                            lightest(detail(0)) > (grey + u32::from(ink.r)) / 2,
                            "{at}: the selected row's detail is lighter than gray_text"
                        );
                        assert!(
                            lightest(detail(1)) <= grey,
                            "{at}: a row off the box keeps gray_text"
                        );
                    }
                    None => {
                        assert!(
                            keeps_grey(detail(0)),
                            "{at}: the selected row keeps gray_text"
                        );
                        assert!(
                            keeps_grey(detail(1)),
                            "{at}: a row off the box keeps gray_text"
                        );
                    }
                }
            }
        }
        crate::pins::check("controls/listbox_glass_detail_on_selection", &got);
    }

    /// A checked list with icons, its detail in a right column: the column's entries end on one
    /// edge 2 px short of the rows' end in the row's ink, a long label ends short of the column,
    /// and the list pins in each look at scale 1 and 2.
    #[test]
    fn a_right_detail_lines_up_at_the_rows_end_and_the_labels_stop_short_of_it() {
        use crate::interface::Interface;
        crate::pins::fonts();
        let lb = ListBox {
            checks: vec![true, false, false],
            greyed: vec![false, false, true],
            greyed_unavailable: true,
            detail: ["1.24 MB", "340 KB", "0 bytes"].map(String::from).to_vec(),
            detail_right: true,
            ..ListBox::new(
                [
                    "Recycle Bin",
                    "Thumbnails kept for every picture folder",
                    "Crash dumps",
                ]
                .map(String::from)
                .to_vec(),
                Some(1),
            )
        };
        let frame = Rect::new(0, 0, 240, 3 * ROW_H + 4);
        let mut got = Vec::new();
        for interface in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let base = crate::interfaces::theme_for(interface);
            let cm = base.controls();
            let lay = layout(&lb, frame, &cm);
            for s in [1, 2] {
                let theme = base.scaled(s);
                let text = TextRenderer::load(&theme.fonts);
                let px = theme.fonts.size_px;
                let icons: Vec<_> = (0..3)
                    .map(|_| Some(crate::art::standin::draw(&["folder"], lay.icon, s)))
                    .collect();
                let mut c = Canvas::new((frame.width * s) as u32, (frame.height * s) as u32);
                draw(&mut c, &text, &theme.paint(), &lb, &lay, &icons, None, px);
                let at = format!("{interface:?} scale {s}");
                assert_eq!(cut_rows(&text, &lb, &lay, &icons, s, px), [1], "{at}");
                if interface == Interface::Classic {
                    let cs = &theme.colors;
                    let row = |i: i32| {
                        (lay.inner.y + i * lay.row_h) * s..(lay.inner.y + (i + 1) * lay.row_h) * s
                    };
                    let right_ink = |i: i32, ink: Color| {
                        (0..c.width as i32)
                            .rev()
                            .find(|&x| row(i).any(|y| c.get(x, y) == ink.argb()))
                    };
                    let ends = [
                        right_ink(0, cs.button_text),
                        right_ink(1, cs.button_text),
                        right_ink(2, cs.gray_text),
                    ];
                    let edge = (lay.inner.right() - 2) * s;
                    for end in ends {
                        let end = end.unwrap_or_else(|| panic!("{at}: a detail in each row"));
                        assert!((edge - 2 * s..edge).contains(&end), "{at}: {end} by {edge}");
                    }
                    let column = (["1.24 MB", "340 KB", "0 bytes"].iter())
                        .map(|d| text.measure(d, false, px))
                        .max()
                        .unwrap();
                    let start = edge - column;
                    let label_end = (0..start)
                        .rev()
                        .find(|&x| row(1).any(|y| c.get(x, y) == cs.hilight.argb()));
                    assert!(
                        label_end.is_some_and(|x| x < start - DETAIL_GAP * s + 2 * s),
                        "{at}: the cut label's highlight ends a gap before the column"
                    );
                }
                got.push((at, crate::pins::fnv(&c)));
            }
        }
        crate::pins::check("controls/listbox_detail_right", &got);
    }

    #[test]
    fn a_right_detail_too_wide_for_a_narrow_list_keeps_to_the_rows_right_half() {
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let cs = &theme.colors;
        let lb = ListBox {
            detail: vec!["Counting the files in every folder...".into()],
            detail_right: true,
            ..ListBox::new(vec!["Recycle Bin".into()], None)
        };
        let lay = layout(&lb, Rect::new(0, 0, 120, 21), &ControlMetrics::CLASSIC);
        let mut c = Canvas::new(120, 21);
        draw(
            &mut c,
            &text,
            &classic_paint(cs, 1),
            &lb,
            &lay,
            NO_ICONS,
            None,
            11,
        );
        let tx = lay.inner.x + text_x(&lb, &lay, NO_ICONS);
        let half = tx + (lay.inner.right() - 2 - tx) / 2;
        let inked = |xs: std::ops::Range<i32>| {
            xs.into_iter().any(|x| {
                (lay.inner.y..lay.inner.y + ROW_H).any(|y| c.get(x, y) == cs.button_text.argb())
            })
        };
        assert!(inked(half..lay.inner.right()), "the detail, cut short");
        assert!(!inked(0..tx), "nothing left of the label");
        let (label, column) = label_and_column(&text, &lb, &lay, NO_ICONS, 1, 11);
        assert!(label >= 0 && column <= (lay.inner.right() - 2 - tx) / 2);
    }

    /// A tall list with meters in each look at scale 1 and 2: 36 px rows with a 32 px icon, the
    /// label in the top half and the detail in the bottom half, a meter at each row's right end
    /// that the label's room stops short of.
    #[test]
    fn tall_rows_set_the_detail_under_the_label_and_a_meter_at_the_end() {
        use crate::interface::Interface;
        crate::pins::fonts();
        let on = |level| {
            Some(PeakMeter {
                level,
                hold: None,
                enabled: true,
            })
        };
        let lb = ListBox {
            tall: true,
            detail: ["Default Device", "Ready", "Disabled"]
                .map(String::from)
                .to_vec(),
            greyed: vec![false, false, true],
            meters: vec![
                on(0.6),
                on(0.0),
                Some(PeakMeter {
                    level: 0.0,
                    hold: None,
                    enabled: false,
                }),
            ],
            ..ListBox::new(
                ["Speakers", "HDMI Output", "USB Headset"]
                    .map(String::from)
                    .to_vec(),
                Some(0),
            )
        };
        let frame = Rect::new(0, 0, 300, 3 * TALL_ROW_H + 4);
        let mut got = Vec::new();
        for interface in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let theme = crate::interfaces::theme_for(interface);
            let text = TextRenderer::load(&theme.fonts);
            let cm = theme.controls();
            let lay = layout(&lb, frame, &cm);
            assert_eq!((lay.row_h, lay.icon, lay.visible), (TALL_ROW_H, 32, 3));
            assert_eq!(
                meter_rect(&lb, &lay, 1),
                Some(Rect::new(
                    298 - 4 - peakmeter::WIDTH,
                    2 + TALL_ROW_H + 3,
                    9,
                    30
                )),
                "{interface:?}"
            );
            assert_eq!(tall_meter_light(&cm), 30 - 4, "inside the meter's frame");
            for s in [1, 2] {
                let icons: Vec<_> = (0..3)
                    .map(|_| Some(crate::art::standin::draw(&["audio-speakers"], 32, s)))
                    .collect();
                let drawn = |lb: &ListBox| {
                    let mut c = Canvas::with_scale(frame.width as u32, frame.height as u32, s);
                    draw(&mut c, &text, &theme.paint(), lb, &lay, &icons, None, 11);
                    c
                };
                let c = drawn(&lb);
                let bare = |f: fn(&mut ListBox)| {
                    let mut l = lb.clone();
                    f(&mut l);
                    drawn(&l)
                };
                let (no_label, no_detail) = (
                    bare(|l| l.items = vec![String::new(); 3]),
                    bare(|l| l.detail = vec![" ".into(); 3]),
                );
                let row = 1;
                // `Canvas::get` reads logical px.
                let top = 2 + row * TALL_ROW_H;
                let half = TALL_ROW_H / 2;
                let x0 = 2 + text_x(&lb, &lay, &icons);
                let inked = |other: &Canvas, y0: i32| {
                    (y0..y0 + half).any(|y| (x0..x0 + 60).any(|x| c.get(x, y) != other.get(x, y)))
                };
                let at = format!("{interface:?} scale {s}");
                assert!(inked(&no_label, top), "{at}: the label in the top half");
                assert!(!inked(&no_label, top + half), "{at}: no label below");
                assert!(
                    inked(&no_detail, top + half),
                    "{at}: the detail in the bottom half"
                );
                assert!(!inked(&no_detail, top), "{at}: no detail above");
                got.push((at, crate::pins::fnv(&c)));
            }
        }
        crate::pins::check("controls/listbox_tall", &got);
    }

    /// Draws a list with icons, plain and with check boxes, in each look at 100-200% text, scale 1
    /// and 2: the icon column grows with the text, each icon stands whole in its row where the
    /// layout puts it, the labels' ink stays clear of the icon and its gap, and no line's ink is
    /// cut. Hashes each list at 200%.
    #[test]
    fn icons_grow_with_the_text_and_labels_clear_them() {
        use crate::interface::Interface;
        crate::pins::fonts();
        const INK: u32 = 0xFF12_3456;
        let names = ["Notepad", "Paint", "Terminal"];
        let (mut sizes, mut cut, mut hashes) = (Vec::new(), Vec::new(), Vec::new());
        for interface in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for pct in [100, 125, 150, 175, 200] {
                let base = crate::interfaces::theme_for(interface).with_text_size(pct);
                let text = TextRenderer::load(&base.fonts);
                let cm = base.controls();
                sizes.push(icon_px(&cm));
                for checked in [false, true] {
                    let kind = if checked { "checked" } else { "plain" };
                    let mut lb = ListBox::new(names.map(String::from).to_vec(), Some(1));
                    lb.detail = vec![String::new(), "~/Pictures".into(), String::new()];
                    if checked {
                        lb.checks = vec![true, false, true];
                    }
                    let frame = Rect::new(0, 0, base.text.len(220), 3 * cm.list_row + 4);
                    let lay = layout(&lb, frame, &cm);
                    assert_eq!(lay.visible, 3);
                    let icon = lay.icon;
                    for s in [1, 2] {
                        let at = format!("{interface:?} {kind} at {pct}% scale {s}");
                        let theme = base.scaled(s);
                        let text = text.for_output(s);
                        let px = theme.fonts.size_px;
                        let mut ic = Canvas::new((icon * s) as u32, (icon * s) as u32);
                        ic.pixels.fill(INK);
                        let icons = vec![Some(ic); 3];
                        let drawn = |lb: &ListBox| {
                            let mut c =
                                Canvas::new((frame.width * s) as u32, (frame.height * s) as u32);
                            draw(&mut c, text, &theme.paint(), lb, &lay, &icons, None, px);
                            c
                        };
                        let (c, cuts) = crate::pins::clipped_ink(|| drawn(&lb));
                        cut.extend(
                            (cuts.into_iter())
                                .filter(|c| c.rows > 0 || c.cols > 0)
                                .map(|c| (interface, kind, pct, s, c.text)),
                        );
                        let mut unlabelled = lb.clone();
                        unlabelled.items = vec![String::new(); 3];
                        unlabelled.detail.clear();
                        let bare = drawn(&unlabelled);
                        let tx = (lay.inner.x + text_x(&lb, &lay, &icons)) * s;
                        let ix = (lay.inner.x + icon_x(&lb, &lay)) * s;
                        assert_eq!(
                            tx - (ix + icon * s),
                            3 * s,
                            "{at}: the label 3 px past the icon"
                        );
                        for k in 0..3 {
                            let row = Rect::new(
                                lay.inner.x * s,
                                (lay.inner.y + k * lay.row_h) * s,
                                lay.inner.width * s,
                                lay.row_h * s,
                            );
                            let inked: Vec<(i32, i32)> = (row.y..row.bottom())
                                .flat_map(|y| (row.x..row.right()).map(move |x| (x, y)))
                                .filter(|&(x, y)| c.get(x, y) == INK)
                                .collect();
                            assert_eq!(
                                inked.len(),
                                (icon * s * icon * s) as usize,
                                "{at} row {k}: the icon is whole and in its row"
                            );
                            let iy = row.y + (lay.row_h - icon - 1) / 2 * s;
                            assert_eq!(inked[0], (ix, iy), "{at} row {k}: the icon's corner");
                            let before = Rect::new(row.x, row.y, tx - 2 * s - row.x, row.height);
                            let label_ink = (before.y..before.bottom())
                                .flat_map(|y| (before.x..before.right()).map(move |x| (x, y)))
                                .filter(|&(x, y)| c.get(x, y) != bare.get(x, y))
                                .count();
                            assert_eq!(
                                label_ink, 0,
                                "{at} row {k}: the label's ink clears the icon"
                            );
                        }
                        if pct == 200 {
                            hashes
                                .push((format!("{interface:?} {kind} {s}"), crate::pins::fnv(&c)));
                        }
                    }
                }
            }
        }
        assert_eq!(cut, Vec::new(), "(look, list, text size, scale, line)");
        let at = |skip| {
            sizes
                .iter()
                .skip(skip)
                .step_by(5)
                .copied()
                .collect::<Vec<i32>>()
        };
        assert_eq!(at(0), vec![16; 3], "16 px at 100% in every look");
        assert_eq!(at(4), vec![32; 3], "32 px at 200%");
        crate::pins::check("controls/listbox_icons_200", &hashes);
    }

    /// Rows a, P (3 rows high), b, c, Q (3 high), d, e, f in a box six rows high.
    fn mixed() -> (ListBox, Layout) {
        let mut lb = ListBox::new(
            ["a", "P", "b", "c", "Q", "d", "e", "f"]
                .map(String::from)
                .to_vec(),
            Some(0),
        );
        lb.spans = vec![1, 3, 1, 1, 3, 1, 1, 1];
        let lay = layout(
            &lb,
            Rect::new(0, 0, 200, 6 * ROW_H + 4),
            &ControlMetrics::CLASSIC,
        );
        (lb, lay)
    }

    #[test]
    fn a_row_after_a_tall_one_starts_under_it_and_takes_the_pointer_there() {
        let (lb, lay) = mixed();
        assert_eq!(lay.visible, 6);
        assert!(lay.scrollbar.is_some(), "12 rows of height overflow 6");
        assert_eq!(
            row_rect(&lb, &lay, 1),
            Rect::new(2, 2 + ROW_H, 180, 3 * ROW_H)
        );
        assert_eq!(row_rect(&lb, &lay, 2).y, 2 + 4 * ROW_H);
        assert_eq!(hit(&lb, &lay, 50, 2 + 4 * ROW_H - 1), Some(Hit::Row(1)));
        assert_eq!(hit(&lb, &lay, 50, 2 + ROW_H), Some(Hit::Row(1)));
        assert_eq!(hit(&lb, &lay, 50, 2 + 4 * ROW_H), Some(Hit::Row(2)));
        assert_eq!(hit(&lb, &lay, 50, 2 + 5 * ROW_H + 3), Some(Hit::Row(3)));
        assert_eq!(lb.rows_shown(lay.visible), 4, "a, P, b, c");
    }

    #[test]
    fn page_down_moves_by_the_boxs_height_past_tall_rows() {
        let (mut lb, lay) = mixed();
        assert!(lb.page(true, lay.visible));
        assert_eq!(
            (lb.selected, lb.top),
            (Some(3), 0),
            "c's top is 5 rows below a's"
        );
        assert!(lb.page(true, lay.visible));
        assert_eq!(
            (lb.selected, lb.top),
            (Some(6), 3),
            "e, scrolled to show c through e"
        );
        assert!(lb.page(false, lay.visible));
        assert_eq!((lb.selected, lb.top), (Some(3), 3));
        lb.select(1, lay.visible);
        lb.spans[1] = 6;
        assert!(lb.page(true, lay.visible));
        assert_eq!(
            lb.selected,
            Some(2),
            "a row taller than the reach still moves one row"
        );
        let mut flat = ListBox::new(names(20), Some(0));
        flat.spans = vec![1; 20];
        let mut plain = ListBox::new(names(20), Some(0));
        for _ in 0..3 {
            flat.page(true, 6);
            plain.step(5, 6);
            assert_eq!((flat.selected, flat.top), (plain.selected, plain.top));
        }
    }

    #[test]
    fn a_tall_row_scrolls_whole_into_view_and_the_list_ends_on_a_full_last_page() {
        let (mut lb, lay) = mixed();
        assert!(lb.select(4, lay.visible));
        assert_eq!(lb.top, 2, "b, c and Q fill the box");
        let q = row_rect(&lb, &lay, 4);
        assert_eq!(q.bottom(), lay.inner.y + 5 * ROW_H);
        lb.select(1, lay.visible);
        assert_eq!(lb.top, 1);
        assert!(lb.scroll(100, lay.visible));
        assert_eq!(lb.top, 4, "Q, d, e and f are the last page");
        assert_eq!(top_at(&lb, &lay, 999, 0), 4);
        let mut tree = Tree::window("History", (200, 106));
        access(&lb, &lay, &mut tree, crate::access::ROOT, "list");
        let bounds = |name: &str| {
            let row = tree.find(Role::ListBoxOption, name).expect("a row");
            tree.get(row).unwrap().bounds().unwrap()
        };
        let q = bounds("Q");
        assert_eq!(
            (q.y0, q.y1),
            (2.0, 2.0 + 3.0 * ROW_H as f64),
            "Q's bounds are its row"
        );
        assert_eq!(bounds("d").y0, 2.0 + 3.0 * ROW_H as f64);
    }

    /// Draws a list of text rows and two pictures three rows high in each look at scale 1 and 2:
    /// each picture stands whole, centred in its cell inside its row, its label in the row's middle
    /// row past it, and the text rows keep their one-row place. Hashes each list.
    #[test]
    fn tall_rows_draw_their_picture_beside_a_label_centred_down_the_row() {
        use crate::interface::Interface;
        crate::pins::fonts();
        const INK: u32 = 0xFF12_3456;
        let mut lb = ListBox::new(
            [
                "notes.txt",
                "Image, 1600x1200",
                "hello world",
                "Image, 1920x1080",
            ]
            .map(String::from)
            .to_vec(),
            Some(1),
        );
        lb.spans = vec![1, 3, 1, 3];
        let mut got = Vec::new();
        for interface in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let base = crate::interfaces::theme_for(interface);
            let loaded = TextRenderer::load(&base.fonts);
            let cm = base.controls();
            let frame = Rect::new(0, 0, 300, 8 * cm.list_row + 4);
            let lay = layout(&lb, frame, &cm);
            assert!(lay.scrollbar.is_none());
            let (pw, ph) = picture_px(&cm, 3);
            assert_eq!((pw, ph), (83, 47), "{interface:?}");
            for s in [1, 2] {
                let at = format!("{interface:?} scale {s}");
                let theme = base.scaled(s);
                let text = loaded.for_output(s);
                let px = theme.fonts.size_px;
                let picture = |w: i32, h: i32| {
                    let mut c = Canvas::new((w * s) as u32, (h * s) as u32);
                    c.pixels.fill(INK);
                    Some(c)
                };
                let icons = vec![None, picture(62, 47), None, picture(83, 46)];
                let drawn = |lb: &ListBox| {
                    let mut c = Canvas::new((frame.width * s) as u32, (frame.height * s) as u32);
                    draw(&mut c, text, &theme.paint(), lb, &lay, &icons, None, px);
                    c
                };
                let c = drawn(&lb);
                let mut unlabelled = lb.clone();
                unlabelled.items = vec![String::new(); 4];
                let bare = drawn(&unlabelled);
                for (i, (w, h)) in [(1, (62, 47)), (3, (83, 46))] {
                    let row = row_rect(&lb, &lay, i).scaled(s);
                    let inked: Vec<(i32, i32)> = (row.y..row.bottom())
                        .flat_map(|y| (row.x..row.right()).map(move |x| (x, y)))
                        .filter(|&(x, y)| c.pixels[(y * frame.width * s + x) as usize] == INK)
                        .collect();
                    assert_eq!(inked.len(), (w * h * s * s) as usize, "{at} row {i}: whole");
                    let corner = (
                        row.x + 3 * s + (pw - w) * s / 2,
                        row.y + 2 * s + (ph - h) * s / 2,
                    );
                    assert_eq!(inked[0], corner, "{at} row {i}: centred in its cell");
                    let tx = row.x + (3 + pw + PICTURE_GAP) * s;
                    let label: Vec<i32> = (row.y..row.bottom())
                        .filter(|&y| {
                            (row.x..row.right()).any(|x| {
                                let k = (y * frame.width * s + x) as usize;
                                c.pixels[k] != bare.pixels[k] && {
                                    assert!(x >= tx - 2 * s, "{at} row {i}: label past it");
                                    true
                                }
                            })
                        })
                        .collect();
                    let middle = row.y + lay.row_h * s..row.y + 2 * lay.row_h * s;
                    assert!(
                        label.iter().all(|y| middle.contains(y)) && !label.is_empty(),
                        "{at} row {i}: the label in the row's middle row"
                    );
                }
                assert_eq!(row_rect(&lb, &lay, 2).y, lay.inner.y + 4 * lay.row_h);
                got.push((at, crate::pins::fnv(&c)));
            }
        }
        crate::pins::check("controls/listbox_spans", &got);
    }

    /// "(None)", then two headed groups of `n` rows each.
    fn grouped(n: usize) -> ListBox {
        let group = |head: &str| {
            std::iter::once(head.to_string()).chain((0..n).map(move |i| format!("Row {i}")))
        };
        let items: Vec<String> = std::iter::once("(None)".to_string())
            .chain(group("Reds"))
            .chain(group("Blues"))
            .collect();
        ListBox {
            headings: (0..items.len()).map(|i| i == 1 || i == n + 2).collect(),
            ..ListBox::new(items, Some(0))
        }
    }

    #[test]
    fn no_key_letter_or_click_picks_a_heading() {
        let mut lb = grouped(3);
        assert!(!lb.select(1, 4));
        let mut down = Vec::new();
        while lb.step(1, 4) {
            down.push(lb.selected.unwrap());
        }
        assert_eq!(down, [2, 3, 4, 6, 7, 8]);
        lb.step(-2, 4);
        assert_eq!(lb.selected, Some(6));
        lb.step(-1, 4);
        assert_eq!(lb.selected, Some(4));
        assert_eq!(lb.jump('b', 4), None, "Blues is a heading");
        lb.typed = TypeAhead::default();
        lb.jump('r', 4);
        assert_eq!(lb.selected, Some(6), "from the row after it, past Blues");

        let cm = ControlMetrics::CLASSIC;
        lb.top = 0;
        let lay = layout(&lb, Rect::new(0, 0, 120, 4 + 9 * ROW_H), &cm);
        let at = |i: usize| hit(&lb, &lay, 30, row_rect(&lb, &lay, i).y + 3);
        assert_eq!(at(1), None);
        assert_eq!(at(2), Some(Hit::Row(2)));
    }

    #[test]
    fn a_list_that_opens_with_a_heading_shows_it_when_the_keys_reach_its_first_row() {
        let mut lb = grouped(6);
        lb.items.remove(0);
        lb.headings.remove(0);
        lb.selected = None;
        lb.step(1, 4);
        assert_eq!(lb.selected, Some(1), "nothing picked: the first row");
        lb.step(i64::MAX / 2, 4);
        assert_eq!((lb.selected, lb.top), (Some(13), 10));
        lb.step(i64::MIN / 2, 4);
        assert_eq!(
            (lb.selected, lb.top),
            (Some(1), 0),
            "Home shows the heading"
        );
    }

    #[test]
    fn a_reader_hears_each_heading_as_a_group_around_its_rows() {
        let lb = grouped(2);
        let lay = layout(&lb, Rect::new(0, 0, 120, 60), &ControlMetrics::CLASSIC);
        let mut tree = Tree::new(Node::new(Role::Window));
        let focus = access(&lb, &lay, &mut tree, access::ROOT, "list");
        let list = Tree::id_of(access::ROOT, "list");
        let row = |i: usize| Tree::id_of(list, i);
        assert_eq!(focus, row(0));
        let children = |id| tree.get(id).unwrap().children().to_vec();
        assert_eq!(children(list), [row(0), row(1), row(4)]);
        assert_eq!(children(row(1)), [row(2), row(3)]);
        assert_eq!(children(row(4)), [row(5), row(6)]);
        let blues = tree.get(row(4)).unwrap();
        assert_eq!((blues.role(), blues.label()), (Role::Group, Some("Blues")));
        assert_eq!(tree.get(row(5)).unwrap().row_index(), Some(5));
    }

    #[test]
    fn a_heading_draws_a_grey_label_and_a_rule_in_each_look() {
        use crate::interface::Interface;
        let mut got = Vec::new();
        for interface in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for s in [1, 2] {
                let theme = crate::interfaces::theme_for(interface);
                let text = TextRenderer::load(&theme.fonts);
                let lb = grouped(2);
                let frame = Rect::new(0, 0, 140, 4 + 7 * 20);
                let lay = layout(&lb, frame, &theme.controls());
                let mut c = Canvas::with_scale(frame.width as u32, frame.height as u32, s);
                draw(&mut c, &text, &theme.paint(), &lb, &lay, NO_ICONS, None, 11);
                got.push((format!("{interface:?} {s}"), crate::pins::fnv(&c)));
            }
        }
        crate::pins::check("controls/listbox_headings", &got);
    }
}
