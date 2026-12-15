//! The grouped list of the Open With chooser: headers with indented entries, 18 px rows. It
//! behaves as a listview: a header takes the selection like any row, and the highlight covers the
//! label only. A list given icons grows its 16 px icon column with the text ([`icon_px`]): a
//! header's label keeps its gap past the icon, and an entry's icon stays under its header's label.

use crate::classic::widgets::{BarHit, draw_focus_ring_screen};
use crate::controls::metrics::ControlMetrics;
use crate::controls::scrollbar::RowScroll;
use crate::look::Paint;
use crate::look::widgets::{draw_field_frame, draw_scrollbar};
use crate::raster::{Canvas, Rect};
use crate::selection::{TypeAhead, step_index};
use crate::text::{Align, TextRenderer};
use crate::theme::TextUnits;

pub const ROW_H: i32 = 18;
pub const ICON_PX: i32 = 16;
const GROUP_ICON_X: i32 = 5;
const GROUP_TEXT_X: i32 = 26;
const ITEM_ICON_X: i32 = 25;
const ITEM_TEXT_X: i32 = 45;
/// The highlight starts this far before the pen and runs this far past the label's advance.
const SEL_PAD: (i32, i32) = (2, 7);
/// Between a row's label and its detail, px at 100% text.
const DETAIL_GAP: i32 = 8;

/// A row: a group header, or an entry under the header above it carrying the host's `data`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row<T> {
    Group(String),
    Item { name: String, data: T },
}

impl<T> Row<T> {
    pub fn label(&self) -> &str {
        match self {
            Row::Group(label) => label,
            Row::Item { name, .. } => name,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupList<T> {
    pub rows: Vec<Row<T>>,
    /// The highlighted row: a header can hold it as well as an entry.
    pub selected: Option<usize>,
    /// First row in view.
    pub top: usize,
    /// Per row, how many px at 100% text at its right end the label stays clear of, for what the
    /// host draws there (the history's times and its groups' Clear buttons); empty for none. It
    /// grows with the text as the rows do.
    pub trail: Vec<i32>,
    /// Per row, grey text after its label, cut short of the trail; empty for none.
    pub detail: Vec<String>,
    /// The letters typed on the list in a row, for type-ahead.
    pub typed: TypeAhead,
}

impl<T> GroupList<T> {
    /// The rows with the first entry selected, if there is one.
    pub fn new(rows: Vec<Row<T>>) -> GroupList<T> {
        let selected = rows.iter().position(|r| matches!(r, Row::Item { .. }));
        GroupList {
            rows,
            selected,
            top: 0,
            trail: Vec::new(),
            detail: Vec::new(),
            typed: TypeAhead::default(),
        }
    }

    /// The selected entry's data; None on a header or with nothing selected.
    pub fn chosen(&self) -> Option<&T> {
        match self.selected.and_then(|i| self.rows.get(i)) {
            Some(Row::Item { data, .. }) => Some(data),
            _ => None,
        }
    }

    /// Select row `i` and scroll it into a list of `visible` rows, bringing a header just above it
    /// into view too.
    pub fn select(&mut self, i: usize, visible: usize) {
        if i >= self.rows.len() {
            return;
        }
        self.selected = Some(i);
        self.show(i, visible);
    }

    /// Scroll row `i` into a box of `visible` rows without picking it, for a reader's
    /// ScrollIntoView. True when it moved.
    pub fn reveal(&mut self, i: usize, visible: usize) -> bool {
        let top = self.top;
        if i < self.rows.len() {
            self.show(i, visible);
        }
        self.top != top
    }

    /// Scroll so row `i` shows, with the group heading right above it.
    fn show(&mut self, i: usize, visible: usize) {
        let above = if i > 0 && matches!(self.rows[i - 1], Row::Group(_)) {
            i - 1
        } else {
            i
        };
        if above < self.top {
            self.top = above;
        } else if i >= self.top + visible {
            self.top = i + 1 - visible;
        }
    }

    /// Up / Down / Home / End / PageUp / PageDown: move the highlight `delta` rows, clamped at the
    /// list's ends.
    pub fn step(&mut self, delta: i64, visible: usize) -> bool {
        let Some(next) = step_index(self.selected, delta, self.rows.len()) else {
            return false;
        };
        if self.selected == Some(next) {
            return false;
        }
        self.select(next, visible);
        true
    }

    /// A letter typed on the list: type-ahead over every row, the headers included ("o" lands on
    /// "Other Programs:").
    pub fn jump(&mut self, ch: char, visible: usize) -> bool {
        match self
            .typed
            .find(self.rows.iter().map(Row::label), self.selected, ch)
        {
            Some(k) if self.selected != Some(k) => {
                self.select(k, visible);
                true
            }
            _ => false,
        }
    }

    /// Scroll by whole rows. Returns whether the view moved.
    pub fn scroll(&mut self, rows: i32, visible: usize) -> bool {
        let top = self.at(visible).scrolled(rows);
        let moved = top != self.top;
        self.top = top;
        moved
    }

    fn at(&self, visible: usize) -> RowScroll {
        RowScroll {
            top: self.top,
            visible,
            total: self.rows.len(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub frame: Rect,
    /// Inside the sunken edge, less the scrollbar.
    pub inner: Rect,
    /// Rows fully in view; the strip under the last one stays empty.
    pub visible: usize,
    pub scrollbar: Option<Rect>,
    /// The look's shortest scrollbar thumb, which hit and drag lay the bar out with as `draw` does.
    pub thumb_min: i32,
    /// A row's height, grown with the text.
    pub row_h: i32,
    pub text: TextUnits,
}

/// A row's icon edge (logical px): 16 px at 100% text, grown with the text and never smaller.
/// Hosts load the rows' icons at it.
pub fn icon_px(u: TextUnits) -> i32 {
    u.icon(ICON_PX)
}

pub fn layout<T>(list: &GroupList<T>, frame: Rect, cm: &ControlMetrics) -> Layout {
    layout_rows(list, frame, cm, ROW_H)
}

/// [`layout`] with rows `row` px tall at 100% text, for a host that draws more than text on them.
pub fn layout_rows<T>(list: &GroupList<T>, frame: Rect, cm: &ControlMetrics, row: i32) -> Layout {
    let mut inner = frame.inset(2);
    let row_h = cm.text.len(row);
    let visible = (inner.height / row_h).max(1) as usize;
    let scrollbar = (list.rows.len() > visible).then(|| {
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
        row_h,
        text: cm.text,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Row(usize),
    Bar(BarHit),
}

/// Row `i`'s box while it is in view, in the layout's coordinates: the list's inside across, one
/// row tall.
pub fn row_rect<T>(list: &GroupList<T>, lay: &Layout, i: usize) -> Option<Rect> {
    let k = i
        .checked_sub(list.top)
        .filter(|&k| k < lay.visible && i < list.rows.len())?;
    let y = lay.inner.y + k as i32 * lay.row_h;
    Some(Rect::new(lay.inner.x, y, lay.inner.width, lay.row_h))
}

/// What a point lands on: a row in view, or a part of the scrollbar.
pub fn hit<T>(list: &GroupList<T>, lay: &Layout, x: i32, y: i32) -> Option<Hit> {
    if let Some(sb) = lay.scrollbar.filter(|sb| sb.contains(x, y)) {
        return list
            .at(lay.visible)
            .hit(sb, lay.thumb_min, x, y)
            .map(Hit::Bar);
    }
    if !lay.inner.contains(x, y) {
        return None;
    }
    let k = ((y - lay.inner.y) / lay.row_h) as usize;
    let row = list.top + k;
    (k < lay.visible && row < list.rows.len()).then_some(Hit::Row(row))
}

impl Hit {
    /// The part of the scrollbar this is on; `None` for a row.
    pub fn bar(self) -> Option<BarHit> {
        match self {
            Hit::Bar(b) => Some(b),
            Hit::Row(_) => None,
        }
    }
}

/// The top row a thumb grabbed `grab` px below its own top scrolls to when the pointer sits at `y`.
pub fn top_at<T>(list: &GroupList<T>, lay: &Layout, y: i32, grab: i32) -> usize {
    lay.scrollbar.map_or(list.top, |sb| {
        list.at(lay.visible).top_at(sb, lay.thumb_min, y, grab)
    })
}

/// Row `i`'s label box while it is in view, in the layout's coordinates: from its pen to short of
/// its trail.
pub fn label_rect<T>(
    list: &GroupList<T>,
    lay: &Layout,
    icons: &[Option<&Canvas>],
    i: usize,
) -> Option<Rect> {
    let row = row_rect(list, lay, i)?;
    let x = lay.frame.x + columns(&list.rows[i], icon_slot(lay, icons)).1;
    let trail = lay.text.len(list.trail.get(i).copied().unwrap_or(0));
    Some(Rect::new(
        x,
        row.y,
        (row.right() - trail - x).max(0),
        row.height,
    ))
}

/// Whether row `i`'s label and detail fit its [`label_rect`] whole at scale `s` and text size
/// `px`, so `draw` cuts neither short.
pub fn shows_whole<T>(
    list: &GroupList<T>,
    lay: &Layout,
    icons: &[Option<&Canvas>],
    text: &TextRenderer,
    i: usize,
    s: i32,
    px: u32,
) -> bool {
    let Some(r) = label_rect(list, lay, icons, i) else {
        return true;
    };
    let mut w = text.measure(list.rows[i].label(), false, px);
    if let Some(d) = list.detail.get(i).filter(|d| !d.is_empty()) {
        w += lay.text.len(DETAIL_GAP) * s + text.measure(d, false, px);
    }
    w <= r.width * s
}

/// The icon column's width: [`icon_px`] in a list given an icon.
fn icon_slot(lay: &Layout, icons: &[Option<&Canvas>]) -> i32 {
    match icons.iter().any(Option::is_some) {
        true => icon_px(lay.text),
        false => ICON_PX,
    }
}

/// A row's icon x and label x past an icon column `slot` wide, from the frame's left.
fn columns<T>(row: &Row<T>, slot: i32) -> (i32, i32) {
    let grown = slot - ICON_PX;
    match row {
        Row::Group(_) => (GROUP_ICON_X, GROUP_TEXT_X + grown),
        Row::Item { .. } => (ITEM_ICON_X + grown, ITEM_TEXT_X + 2 * grown),
    }
}

/// How the pick shows: whether the list has the focus, and the keyboard cues.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shown {
    /// Focus elsewhere or window inactive: the pick filled with the face colour, label in button
    /// text.
    Away,
    Focused,
    /// Focused with the keyboard cues: the pick ringed, else the first row.
    Cued,
}

/// Draw the list; `icons` is parallel to the rows ([`icon_px`] at the scale, or None for none).
#[allow(clippy::too_many_arguments)]
pub fn draw<T>(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    list: &GroupList<T>,
    lay: &Layout,
    icons: &[Option<&Canvas>],
    shown: Shown,
    px: u32,
) {
    let Paint { cs, s, .. } = *p;
    let frame = lay.frame.scaled(s);
    c.fill_rect(frame, cs.window);
    draw_field_frame(c, p, frame, cs.window);
    if let Some(sb) = lay.scrollbar {
        draw_scrollbar(
            c,
            p,
            sb.scaled(s),
            list.top,
            lay.visible,
            list.rows.len(),
            None,
        );
    }
    let inner = lay.inner.scaled(s);
    let rh = lay.row_h * s;
    let last = list.rows.len().min(list.top + lay.visible);
    let slot = icon_slot(lay, icons);
    // With nothing picked, a cued list rings the first row, where Up and Down land.
    let ringed = (shown == Shown::Cued && list.selected.is_none()).then_some(0);
    for (k, i) in (list.top..last).enumerate() {
        let y = inner.y + k as i32 * rh;
        let (icon_x, text_x) = columns(&list.rows[i], slot);
        if let Some(Some(ic)) = icons.get(i) {
            // An icon smaller than the column (not yet loaded at the text size) sits centred in it.
            let dx = ((slot * s - ic.width as i32) / 2).max(0);
            c.blit_over(
                frame.x + icon_x * s + dx,
                y + (rh - ic.height as i32) / 2,
                ic,
            );
        }
        let tx = frame.x + text_x * s;
        let trail = lay.text.len(list.trail.get(i).copied().unwrap_or(0)) * s;
        let tr = Rect::new(tx, y, (inner.right() - trail - tx).max(0), rh);
        let label = text.ellipsize(list.rows[i].label(), tr.width, false, px);
        let tw = text.pinned(label.lang).measure(&label.text, false, px);
        let hi = Rect::new(tx - SEL_PAD.0 * s, y, tw + SEL_PAD.1 * s, rh);
        let o = (-lay.inner.x, -lay.inner.y);
        let fg = if list.selected == Some(i) {
            if shown == Shown::Away {
                c.fill_rect(hi, cs.button_face);
                cs.button_text
            } else {
                c.fill_rect(hi, cs.hilight);
                if shown == Shown::Cued {
                    // Black where x + y counts even from the list's inside, the inverted highlight
                    // between.
                    draw_focus_ring_screen(c, hi, s, cs.hilight.inverted(), o);
                    draw_focus_ring_screen(c, hi, s, cs.button_text, (o.0 + 1, o.1));
                }
                cs.hilight_text
            }
        } else {
            if ringed == Some(i) {
                draw_focus_ring_screen(c, hi, s, cs.button_text, (o.0 + 1, o.1));
            }
            cs.button_text
        };
        text.pinned(label.lang)
            .draw(c, tr, &label.text, false, fg, Align::Left, px);
        if let Some(d) = list.detail.get(i).filter(|d| !d.is_empty()) {
            let dx = tx + tw + lay.text.len(DETAIL_GAP) * s;
            let dr = Rect::new(dx, y, (tr.right() - dx).max(0), rh);
            let shown = text.ellipsize(d, dr.width, false, px);
            text.pinned(shown.lang)
                .draw(c, dr, &shown.text, false, cs.gray_text, Align::Left, px);
        }
    }
}

/// The list's `access` part: a list box with an option per row, headers included (they take the
/// selection too), the selected one marked. The list's bounds are the rows shown whole, so a row
/// scrolled out lies outside them, where a reader can ask to scroll it in ([`GroupList::reveal`]).
/// The list is read as `name`. Returns the node focused when the list is: the selected row, else
/// the list.
pub fn access<T>(
    list: &GroupList<T>,
    lay: &Layout,
    name: &str,
    tree: &mut crate::access::Tree,
    parent: crate::access::accesskit::NodeId,
    key: impl std::hash::Hash,
) -> crate::access::accesskit::NodeId {
    use crate::access::{self, accesskit::Node, accesskit::Role};
    let shown = Rect::new(
        lay.inner.x,
        lay.inner.y,
        lay.inner.width,
        lay.visible as i32 * lay.row_h,
    );
    let mut n = access::node(Role::ListBox, shown);
    n.set_label(name);
    access::focusable(&mut n, true);
    let id = tree.push(parent, key, n);
    let mut focus = id;
    for (i, row) in list.rows.iter().enumerate() {
        let mut o = Node::new(Role::ListBoxOption);
        o.set_label(row.label());
        if let Some(d) = list.detail.get(i).filter(|d| !d.is_empty()) {
            o.set_description(d.as_str());
        }
        let y = lay.inner.y + (i as i32 - list.top as i32) * lay.row_h;
        let r = Rect::new(lay.inner.x, y, lay.inner.width, lay.row_h);
        o.set_bounds(access::row_bounds(shown, r));
        o.set_selected(list.selected == Some(i));
        let oid = tree.push(id, i, o);
        if list.selected == Some(i) {
            focus = oid;
        }
    }
    focus
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::look::classic_paint;
    use crate::theme::{FontConfig, Theme};

    #[test]
    fn the_selected_row_has_the_focus() {
        let l = list(3);
        let lay = layout(&l, Rect::new(0, 0, 200, 100), &ControlMetrics::CLASSIC);
        let mut t = crate::access::Tree::window("", (200, 100));
        let focus = access(&l, &lay, "List", &mut t, crate::access::ROOT, "list");
        let n = t.get(focus).unwrap();
        assert_eq!(n.is_selected(), Some(true));
        assert_eq!(n.label(), Some(l.rows[l.selected.unwrap()].label()));
    }

    fn list(n: usize) -> GroupList<usize> {
        let mut rows = vec![
            Row::Group("Recommended Programs:".into()),
            Row::Item {
                name: "Micro".into(),
                data: 1,
            },
            Row::Item {
                name: "Vim".into(),
                data: 2,
            },
            Row::Group("Other Programs:".into()),
        ];
        rows.extend((0..n).map(|i| Row::Item {
            name: format!("Program {i:02}"),
            data: 10 + i,
        }));
        GroupList::new(rows)
    }

    #[test]
    fn eleven_rows_fill_the_list_and_the_strip_under_them_is_no_row() {
        let frame = Rect::new(27, 102, 338, 210);
        let l = layout(&list(12), frame, &ControlMetrics::CLASSIC);
        assert_eq!(l.visible, 11);
        assert_eq!(l.scrollbar, Some(Rect::new(347, 104, 16, 206)));
        assert_eq!(l.inner, Rect::new(29, 104, 318, 206));
        assert_eq!(hit(&list(12), &l, 100, 104 + 3 * 18 + 5), Some(Hit::Row(3)));
        assert_eq!(hit(&list(12), &l, 100, 104 + 10 * 18), Some(Hit::Row(10)));
        assert_eq!(hit(&list(12), &l, 100, 104 + 11 * 18 + 2), None);
        assert_eq!(hit(&list(12), &l, 355, 106), Some(Hit::Bar(BarHit::Back)));
        assert!(
            layout(&list(3), frame, &ControlMetrics::CLASSIC)
                .scrollbar
                .is_none()
        );
        assert_eq!(hit(&list(3), &l, 100, 104 + 8 * 18), None, "past the rows");
    }

    #[test]
    fn the_highlight_walks_every_row_and_stays_in_view() {
        let mut g = list(12);
        assert_eq!(g.selected, Some(1));
        assert_eq!(g.chosen(), Some(&1));
        assert!(g.step(-1, 11));
        assert_eq!((g.selected, g.chosen()), (Some(0), None));
        assert!(!g.step(-1, 11));
        for _ in 0..20 {
            g.step(1, 11);
        }
        assert_eq!((g.selected, g.top), (Some(15), 5));
        assert!(!g.step(1, 11));
        g.select(4, 11);
        assert_eq!(g.top, 3, "the header above comes into view");
        assert!(g.jump('o', 11));
        assert_eq!(g.selected, Some(3));
        g.typed = TypeAhead::default();
        assert!(g.jump('p', 11));
        assert_eq!(g.selected, Some(4));
        g.typed = TypeAhead::default();
        assert!(!g.jump('z', 11));
        assert!(g.scroll(100, 11));
        assert_eq!(g.top, 5);
        assert!(!g.scroll(1, 11));
        let empty: GroupList<usize> = GroupList::new(Vec::new());
        assert_eq!(empty.selected, None);
        assert!(!empty.clone().step(1, 11));
    }

    #[test]
    fn a_page_step_moves_a_list_height_and_the_ends_clamp() {
        let mut g = list(12);
        assert!(g.step(11, 11));
        assert_eq!((g.selected, g.top), (Some(12), 2));
        assert!(g.step(11, 11));
        assert_eq!((g.selected, g.top), (Some(15), 5), "the last row");
        assert!(g.step(-11, 11));
        assert_eq!((g.selected, g.top), (Some(4), 3), "the header above shows");
        assert!(g.step(i64::MIN / 2, 11));
        assert_eq!((g.selected, g.top), (Some(0), 0), "the first row");
        assert!(g.step(i64::MAX / 2, 11));
        assert_eq!(g.selected, Some(15));
    }

    #[test]
    fn the_highlight_covers_the_label_the_full_row_tall() {
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let cs = &theme.colors;
        let px = theme.fonts.size_px;
        let g = list(2);
        let frame = Rect::new(0, 0, 200, 120);
        let l = layout(&g, frame, &ControlMetrics::CLASSIC);
        let mut c = Canvas::new(200, 120);
        draw(
            &mut c,
            &text,
            &classic_paint(cs, 1),
            &g,
            &l,
            &[],
            Shown::Focused,
            px,
        );
        let hi = cs.hilight.argb();
        let cols: Vec<i32> = (0..200)
            .filter(|&x| (0..120).any(|y| c.get(x, y) == hi))
            .collect();
        let rows: Vec<i32> = (0..120)
            .filter(|&y| (0..200).any(|x| c.get(x, y) == hi))
            .collect();
        let w = text.measure("Micro", false, px);
        assert_eq!((cols[0], *cols.last().unwrap()), (43, 43 + w + 7 - 1));
        assert_eq!((rows[0], *rows.last().unwrap()), (20, 37));
        assert_eq!(c.get(42, 28), cs.window.argb());
        assert_eq!(c.get(0, 50), cs.button_shadow.argb(), "the sunken edge");
    }

    #[test]
    fn a_detail_follows_its_label_in_grey_short_of_the_trail_and_outside_the_highlight() {
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let cs = &theme.colors;
        let px = theme.fonts.size_px;
        let mut g = list(2);
        g.detail = vec![String::new(), "terminal editor".into(), "x".repeat(200)];
        g.trail = vec![0, 0, 60];
        let l = layout(&g, Rect::new(0, 0, 300, 120), &ControlMetrics::CLASSIC);
        let mut c = Canvas::new(300, 120);
        draw(
            &mut c,
            &text,
            &classic_paint(cs, 1),
            &g,
            &l,
            &[],
            Shown::Focused,
            px,
        );
        let grey = cs.gray_text.argb();
        let grey_cols = |row: i32| -> Vec<i32> {
            let r = row_rect(&g, &l, row as usize).unwrap();
            (r.x..r.right())
                .filter(|&x| (r.y..r.bottom()).any(|y| c.get(x, y) == grey))
                .collect()
        };
        let micro = grey_cols(1);
        let w = text.measure("Micro", false, px);
        assert!(micro[0] > 43 + w + 7, "past the highlight: {micro:?}");
        let vim = grey_cols(2);
        let trail_x = l.inner.right() - 60;
        assert!(
            *vim.last().unwrap() < trail_x,
            "short of the trail: {vim:?}"
        );
        assert!(grey_cols(0).is_empty(), "no detail on a header");
        let mut t = crate::access::Tree::window("", (300, 120));
        access(&g, &l, "List", &mut t, crate::access::ROOT, "list");
        let described = t
            .nodes()
            .any(|(_, n)| n.description() == Some("terminal editor"));
        assert!(described, "a reader hears the detail");
    }

    fn shot(shown: Shown) -> (Canvas, Theme, i32) {
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let px = theme.fonts.size_px;
        let g = list(2);
        let l = layout(&g, Rect::new(0, 0, 200, 120), &ControlMetrics::CLASSIC);
        let mut c = Canvas::new(200, 120);
        draw(
            &mut c,
            &text,
            &classic_paint(&theme.colors, 1),
            &g,
            &l,
            &[],
            shown,
            px,
        );
        let w = text.measure("Micro", false, px);
        (c, theme, 43 + w + 7 - 1)
    }

    #[test]
    fn a_cued_focused_pick_is_ringed_on_its_highlight_edge() {
        let (c, theme, right) = shot(Shown::Cued);
        let cs = &theme.colors;
        let (black, inv) = (cs.button_text.argb(), cs.hilight.inverted().argb());
        assert_eq!(c.get(43, 20), inv, "top-left corner");
        assert_eq!(c.get(44, 20), black);
        assert_eq!(c.get(43, 21), black, "left edge");
        assert_eq!(c.get(43, 37), black, "bottom-left corner");
        let edge: Vec<u32> = (21..37).map(|y| c.get(right, y)).collect();
        assert!(
            edge.windows(2)
                .all(|w| w[0] != w[1] && [black, inv].contains(&w[0])),
            "the right edge alternates the two inks"
        );
        assert_eq!(c.get(44, 21), cs.hilight.argb(), "the highlight inside");
        let (plain, _, _) = shot(Shown::Focused);
        assert_eq!(plain.get(44, 20), cs.hilight.argb(), "no ring without cues");
    }

    #[test]
    fn a_cued_list_with_nothing_picked_rings_its_first_row_and_down_picks_it() {
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let px = theme.fonts.size_px;
        let mut g = list(2);
        g.selected = None;
        let l = layout(&g, Rect::new(0, 0, 200, 120), &ControlMetrics::CLASSIC);
        let shot = |g: &GroupList<usize>, shown| {
            let mut c = Canvas::new(200, 120);
            let p = classic_paint(&theme.colors, 1);
            draw(&mut c, &text, &p, g, &l, &[], shown, px);
            c
        };
        let (plain, cued) = (shot(&g, Shown::Focused), shot(&g, Shown::Cued));
        let first = row_rect(&g, &l, 0).unwrap();
        let moved = plain.differing_rect(&cued);
        assert!(!moved.is_empty(), "the first row is ringed");
        assert!(
            first.contains(moved.x, moved.y)
                && first.contains(moved.right() - 1, moved.bottom() - 1),
            "only the first row moves: {moved:?} in {first:?}"
        );
        assert!(g.step(1, l.visible));
        assert_eq!(g.selected, Some(0), "Down picks the ringed row");
    }

    #[test]
    fn a_pick_without_the_focus_is_face_filled() {
        let (c, theme, right) = shot(Shown::Away);
        let cs = &theme.colors;
        let row = |x0: i32, x1: i32, y0: i32, y1: i32, color: u32| {
            (x0..x1).any(|x| (y0..y1).any(|y| c.get(x, y) == color))
        };
        assert!(!row(0, 200, 0, 120, cs.hilight.argb()), "no highlight");
        assert_eq!(c.get(43, 20), cs.button_face.argb());
        assert_eq!(c.get(right, 37), cs.button_face.argb());
        assert!(row(45, right, 20, 38, cs.button_text.argb()), "black label");
        assert!(!row(45, right, 20, 38, cs.hilight_text.argb()));
    }

    /// Draws a list with icons in each look at 100-200% text, scale 1 and 2: the icon column
    /// grows with the text, each icon stands whole in its row where the columns put it, an
    /// entry's icon stays under its header's label, the labels keep their 100% gaps past the
    /// icon with no ink before them, and no line's ink is cut. A list given no icons keeps the
    /// 100% columns. Hashes each list at 200%.
    #[test]
    fn icons_grow_with_the_text_and_labels_clear_them() {
        use crate::interface::Interface;
        crate::pins::fonts();
        const INK: u32 = 0xFF12_3456;
        let (mut hashes, mut cut) = (Vec::new(), Vec::new());
        let l = list(2);
        for interface in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for pct in [100, 125, 150, 175, 200] {
                let base = crate::interfaces::theme_for(interface).with_text_size(pct);
                let cm = base.controls();
                let icon = icon_px(cm.text);
                assert_eq!(icon, cm.text.icon(16), "{interface:?} at {pct}%");
                let frame = Rect::new(0, 0, base.text.len(300), 6 * cm.text.len(ROW_H) + 4);
                let lay = layout(&l, frame, &cm);
                assert_eq!(lay.visible, 6);
                assert_eq!(
                    icon_slot(&lay, &vec![None; l.rows.len()]),
                    ICON_PX,
                    "{interface:?} at {pct}%: a list given no icons keeps the 100% columns"
                );
                for s in [1, 2] {
                    let at = format!("{interface:?} at {pct}% scale {s}");
                    let theme = base.scaled(s);
                    let text = TextRenderer::load(&base.fonts);
                    let text = text.for_output(s);
                    let px = theme.fonts.size_px;
                    let mut ic = Canvas::new((icon * s) as u32, (icon * s) as u32);
                    ic.pixels.fill(INK);
                    let icons = vec![Some(&ic); l.rows.len()];
                    let drawn = |l: &GroupList<usize>| {
                        let mut c =
                            Canvas::new((frame.width * s) as u32, (frame.height * s) as u32);
                        let p = theme.paint();
                        draw(&mut c, text, &p, l, &lay, &icons, Shown::Away, px);
                        c
                    };
                    let mut unpicked = l.clone();
                    unpicked.selected = None;
                    let (c, cuts) = crate::pins::clipped_ink(|| drawn(&unpicked));
                    cut.extend(
                        (cuts.into_iter())
                            .filter(|c| c.rows > 0 || c.cols > 0)
                            .map(|c| (at.clone(), c.text)),
                    );
                    let mut bare = unpicked.clone();
                    for r in &mut bare.rows {
                        match r {
                            Row::Group(label) | Row::Item { name: label, .. } => label.clear(),
                        }
                    }
                    let bare = drawn(&bare);
                    assert_eq!(icon_slot(&lay, &icons), icon, "{at}: the column");
                    let header_label = columns(&l.rows[0], icon).1;
                    for (k, row) in l.rows.iter().enumerate() {
                        let (ix, tx) = columns(row, icon);
                        let gap = match row {
                            Row::Group(_) => GROUP_TEXT_X - GROUP_ICON_X - ICON_PX,
                            Row::Item { .. } => {
                                assert_eq!(ix, header_label - 1, "{at} row {k}: under the header");
                                ITEM_TEXT_X - ITEM_ICON_X - ICON_PX
                            }
                        };
                        assert_eq!(tx - ix - icon, gap, "{at} row {k}: the label's gap");
                        let band = Rect::new(
                            lay.inner.x * s,
                            (lay.inner.y + k as i32 * lay.row_h) * s,
                            lay.inner.width * s,
                            lay.row_h * s,
                        );
                        let inked: Vec<(i32, i32)> = (band.y..band.bottom())
                            .flat_map(|y| (band.x..band.right()).map(move |x| (x, y)))
                            .filter(|&(x, y)| c.get(x, y) == INK)
                            .collect();
                        assert_eq!(
                            inked.len(),
                            (icon * s * icon * s) as usize,
                            "{at} row {k}: the icon is whole and in its row"
                        );
                        let iy = band.y + (band.height - icon * s) / 2;
                        assert_eq!(inked[0], (ix * s, iy), "{at} row {k}: the icon's corner");
                        let label_ink = (band.y..band.bottom())
                            .flat_map(|y| (band.x..tx * s).map(move |x| (x, y)))
                            .filter(|&(x, y)| c.get(x, y) != bare.get(x, y))
                            .count();
                        assert_eq!(
                            label_ink, 0,
                            "{at} row {k}: the label's ink clears the icon"
                        );
                    }
                    if pct == 200 {
                        hashes.push((at, crate::pins::fnv(&c)));
                    }
                }
            }
        }
        assert_eq!(cut, Vec::new(), "(list, line)");
        crate::pins::check("controls/grouplist_icons_200", &hashes);
    }
}
