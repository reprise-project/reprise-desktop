//! The combo box: a sunken field with a drop button and, while open, the list under it in the look's 1 px frame, with a scrollbar once the items outgrow `rows`.
//!
//! Two kinds: the plain one (`Combo::new`) shows the pick on a highlight in a label field, with rows the look's `combo_row` tall; the shell one (`Combo::with_items` with icons) has 16 px rows with an icon at an indent level and the highlight over the label only. With `edit` set the field is an icon and a [`TextEdit`] (the address bar, see [`addressbar`](crate::controls::addressbar)).
//!
//! An editable combo without icons is a command line over its history (Run): picking or stepping to an item puts its text in the field, selected, and the list opens on the item the field holds.

use crate::access::{self, Tree, accesskit};
use crate::classic::widgets::{
    BarHit, FIELD_PAD, LINE_H, ROW_H, RingInk, ScrollHit, access_edit, draw_focus_ring_screen,
    edit_first_visible,
};
use crate::controls::colorbutton::draw_swatch;
use crate::controls::hosted::{Anchor, Hosted, Spot};
use crate::controls::metrics::ControlMetrics;
use crate::controls::pathcomplete::PathComplete;
use crate::controls::scrollbar::RowScroll;
use crate::controls::scrollbar::ThumbDrag;
use crate::look::Paint;
use crate::look::widgets::{
    ComboLook, combo_list_ink, draw_combo_drop, draw_combo_frame, draw_disabled_label,
    draw_drop_list, draw_edit_text, draw_edit_text_dropping, draw_scrollbar,
};
use crate::pointer::Axis;
use crate::pointer::Interaction;
use crate::pointer::Lit;
use crate::pointer::Shape;
use crate::raster::{Canvas, Rect};
use crate::selection::scroll_into_view;
use crate::style::Part;
use crate::text::{Align, TextRenderer};
use crate::textedit::{Caret, TextEdit};
use crate::theme::{Color, TextUnits};
use accesskit::{Node, NodeId, Role};
use std::cell::Cell;

mod act;
mod complete;
pub use act::{Act, list_above, widen_within, widen_within_to};
pub use complete::{access_completion, completion_hit, completion_layout, draw_completion};

/// One row of the drop list: label, optional 16 px icon and indent level (levels under the root). A list with no icon anywhere is plain and ignores indents. A greyed row draws in `gray_text` and is never highlighted or picked: an open list whose keys rest on one (a greyed pick) only rings it in focus dots.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ListItem {
    pub text: String,
    pub icon: Option<Canvas>,
    pub indent: i32,
    pub greyed: bool,
    /// The last `keep` bytes of `text` stay whole when the row is cut to an ellipsis
    /// ([`TextRenderer::ellipsize_keeping`]).
    pub keep: usize,
    /// What the row stands for when that is not its text ([`ListItem::stands_for`]).
    pub value: Option<String>,
    /// A plain list draws a box of this colour before the label, as wide as the row is tall and
    /// 2 px shorter, and the closed field draws it while the row is picked.
    pub swatch: Option<Color>,
    /// Another name type-ahead finds the row by, besides its text.
    pub also: Option<String>,
}

impl ListItem {
    pub fn new(text: impl Into<String>) -> ListItem {
        ListItem::shell(text, None, 0)
    }

    pub fn shell(text: impl Into<String>, icon: Option<Canvas>, indent: i32) -> ListItem {
        ListItem {
            text: text.into(),
            icon,
            indent,
            greyed: false,
            keep: 0,
            value: None,
            swatch: None,
            also: None,
        }
    }

    pub fn with_swatch(self, swatch: Option<Color>) -> ListItem {
        ListItem { swatch, ..self }
    }

    /// The row's value: [`ListItem::value`], else its text.
    pub fn stands_for(&self) -> &str {
        self.value.as_deref().unwrap_or(&self.text)
    }
}

/// A row with an icon, at 100% text: it grows with the text and centres its 16 px icon.
pub const SHELL_ROW_H: i32 = 16;

/// One indent level, in px.
pub const INDENT_STEP: i32 = 10;

/// A shell row's icon sits this far inside the list's frame, past the
/// 1 px frame line.
const LIST_ICON_X: i32 = 3;
/// A plain open list's text this far past its 1 px frame line, grown with the text so it starts
/// under the closed field's.
const LIST_TEXT_X: i32 = 2;

/// The gap between a 16 px icon and the label after it, in the list and
/// in the field alike.
const ICON_GAP: i32 = 4;

/// A shell row's icon at text `u`, the size a host fetches [`ListItem::icon`] at: grown with
/// the row ([`TextUnits::icon_within`]).
pub fn row_icon_px(u: TextUnits) -> i32 {
    u.icon_within(16, u.len(SHELL_ROW_H) - SHELL_ROW_H)
}

/// The field's icon box at 100% text: the 16 px icon and a px above and below.
const FIELD_ICON_ROOM: i32 = 18;

/// The field's icon ([`Combo::icon`]) in a field `field_h` px tall at text `u`: grown with the
/// text as far as the field is taller than at 100% ([`TextUnits::icon_within`]).
pub fn field_icon_px(u: TextUnits, field_h: i32) -> i32 {
    u.icon_within(16, field_h - 4 - FIELD_ICON_ROOM)
}

fn shell(items: &[ListItem]) -> bool {
    items.iter().any(|i| i.icon.is_some())
}

/// A shell list's icon column: 16 px, or as wide as its widest icon drawn `device` px per px,
/// up to the `row_h` row it sits in.
fn icon_slot(items: &[ListItem], device: i32, row_h: i32) -> i32 {
    let widest = items
        .iter()
        .filter_map(|i| i.icon.as_ref())
        .map(|c| c.width as i32 / device.max(1))
        .max()
        .unwrap_or(0);
    widest.min(row_h).max(16)
}

/// Where a plain list's label starts past its row's left edge, logical px: after the swatch
/// column when any row has a swatch, which starts under the field's ([`FIELD_PAD`]).
fn plain_text_x(items: &[ListItem], row_h: i32, u: TextUnits) -> i32 {
    match items.iter().any(|i| i.swatch.is_some()) {
        true => FIELD_PAD - 1 + row_h + ICON_GAP,
        false => u.len(LIST_TEXT_X),
    }
}

/// The swatch the closed field shows: the picked row's, on a combo that is no edit.
fn field_swatch(combo: &Combo) -> Option<Color> {
    match combo.edit {
        Some(_) => None,
        None => combo.items.get(combo.selected).and_then(|i| i.swatch),
    }
}

fn items_row_h(items: &[ListItem], cm: &ControlMetrics) -> i32 {
    if shell(items) {
        cm.text.len(SHELL_ROW_H)
    } else {
        cm.combo_row
    }
}

/// The most rows a list that dropped whole grows to for a row [`Combo::select_or_add`] adds.
const MOST_ROWS: usize = 8;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Combo {
    pub items: Vec<ListItem>,
    pub selected: usize,
    pub open: Option<usize>,
    pub top: usize,
    /// The most rows the open list shows before it scrolls.
    pub rows: usize,
    pub enabled: bool,
    /// Set: the field is an edit the user types into, not a label showing
    /// the pick.
    pub edit: Option<TextEdit>,
    /// The edit's first visible byte, a draw-time cache `draw` keeps in
    /// step with the caret so the text scrolls only as far as it must.
    pub first: Cell<usize>,
    /// Drawn in the field before the text (the address bar's place).
    pub icon: Option<Canvas>,
    /// A drag of text resting on the editable field, at this logical x ([`Combo::drag_over`]).
    pub drop_x: Option<i32>,
    /// The open list's corner where a host showing it on a popup put it ([`list_rect`]).
    pub list_at: Option<(i32, i32)>,
    /// A host shows the open list on a popup: its owner's draw leaves it out.
    pub hosted: bool,
    /// The first row [`Combo::select_or_add`] added for a value the list lacked.
    pub added_at: Option<usize>,
    /// A value wider than the field ends in an ellipsis instead of widening it in a form's fit:
    /// for rows that are names from outside, of any length.
    pub elide: bool,
    /// A row was picked from the open list, the one already picked too, since
    /// [`Form::take_chosen`](crate::controls::form::Form::take_chosen) last read it.
    pub chosen: bool,
    /// The letters typed on the field or the open list in a row, for type-ahead.
    pub typed: crate::selection::TypeAhead,
    /// Completes the path typed into the editable field ([`Combo::edit_key`], [`completion_layout`]).
    pub complete: Option<Box<PathComplete>>,
}

impl Combo {
    pub fn new(items: &[&str], selected: usize, rows: usize) -> Combo {
        Combo::with_items(
            items.iter().map(|s| ListItem::new(*s)).collect(),
            selected,
            rows,
        )
    }

    pub fn with_items(items: Vec<ListItem>, selected: usize, rows: usize) -> Combo {
        Combo {
            items,
            selected,
            open: None,
            top: 0,
            rows: rows.max(1),
            enabled: true,
            edit: None,
            first: Cell::new(0),
            icon: None,
            drop_x: None,
            list_at: None,
            hosted: false,
            added_at: None,
            elide: false,
            chosen: false,
            typed: Default::default(),
            complete: None,
        }
    }

    /// Replace the rows with `rows`, `selected` picked, the open list `drop` rows at most; a
    /// greyed or eliding combo stays so.
    pub fn set_rows(&mut self, rows: &[String], selected: usize, drop: usize) {
        self.set_items(rows.iter().map(ListItem::new).collect(), selected, drop);
    }

    /// [`Combo::set_rows`] with whole rows.
    pub fn set_items(&mut self, items: Vec<ListItem>, selected: usize, drop: usize) {
        let (enabled, elide) = (self.enabled, self.elide);
        *self = Combo::with_items(items, selected, drop);
        self.enabled = enabled;
        self.elide = elide;
    }

    /// Takes `from`'s listed rows, without a row it added for a value, and its drop length. The
    /// pick, an open list's highlight and its first row stay on the rows standing for the same
    /// values; a pick the rows lack is added as [`Combo::select_value`] adds it.
    pub fn refill(&mut self, from: &Combo) {
        let value = |c: &Combo, i: usize| c.items.get(i).map(|it| it.stands_for().to_string());
        let (picked, lit, top) = (
            value(self, self.selected),
            self.open.and_then(|i| value(self, i)),
            value(self, self.top),
        );
        let listed = from.added_at.unwrap_or(from.items.len());
        self.items = from.items[..listed].to_vec();
        self.rows = from.rows;
        self.added_at = None;
        let find = |c: &Combo, v: Option<String>| {
            v.and_then(|v| c.items.iter().position(|it| it.stands_for() == v))
        };
        match picked {
            Some(p) => self.select_value(&p),
            None => self.selected = 0,
        }
        self.top = find(self, top).unwrap_or(0);
        self.top = self
            .top
            .min(self.items.len().saturating_sub(self.visible()));
        if self.open.is_some() {
            let at = find(self, lit).unwrap_or(self.selected);
            self.open = Some(at);
            self.keep_in_view(at);
        }
    }

    /// Selects the row showing `want`, adding it after the listed rows when they lack it. A row
    /// added for an earlier value goes first.
    pub fn select_text(&mut self, want: &str) {
        self.select_by(want, |i| i.text == want);
    }

    /// Selects the row standing for `want` ([`ListItem::stands_for`]), adding a row showing it
    /// as [`Combo::select_text`] does when none does.
    pub fn select_value(&mut self, want: &str) {
        self.select_by(want, |i| i.stands_for() == want);
    }

    /// Selects listed row `at`, or with `None` a row showing `shown` added after the listed rows
    /// as [`Combo::select_text`] adds one.
    pub fn select_or_add(&mut self, at: Option<usize>, shown: &str) {
        self.drop_added();
        self.selected = match at {
            Some(i) => i,
            None => {
                let n = self.items.len();
                // A list that dropped whole keeps doing so with the added row.
                if self.rows == n && n < MOST_ROWS {
                    self.rows += 1;
                }
                self.added_at = Some(n);
                self.items.push(ListItem::new(shown));
                n
            }
        };
    }

    fn select_by(&mut self, want: &str, is: impl Fn(&ListItem) -> bool) {
        self.drop_added();
        let at = self.items.iter().position(is);
        self.select_or_add(at, want);
    }

    fn drop_added(&mut self) {
        if let Some(n) = self.added_at.take() {
            self.items.truncate(n);
        }
    }

    fn matching(&self) -> Option<usize> {
        let text = &self.edit.as_ref()?.text();
        self.items.iter().position(|i| i.text == *text)
    }

    fn fill(&mut self, i: usize) {
        if let (Some(edit), Some(item)) = (self.edit.as_mut(), self.items.get(i)) {
            edit.set_selected(item.text.clone());
        }
    }

    pub fn value(&self) -> &str {
        self.items
            .get(self.selected)
            .map_or("", |i| i.text.as_str())
    }

    pub fn text(&self) -> &str {
        match &self.edit {
            Some(e) => e.text(),
            None => self.value(),
        }
    }

    /// Replace an editable combo's text, caret at the end; does nothing to a plain combo.
    pub fn set_text(&mut self, text: &str) {
        if self.edit.is_some() {
            self.edit = Some(TextEdit::new(text, false));
        }
    }

    /// The byte index nearest `x` px from the start of an editable
    /// combo's text as it was last drawn, scrolled by `first`.
    pub fn edit_index(&self, text: &TextRenderer, px: u32, x: i32) -> usize {
        let Some(edit) = &self.edit else {
            return 0;
        };
        let from = crate::controls::form::visible_from(edit, &self.first);
        crate::textedit::field_index_at(text, edit.text(), from, x, px)
    }

    pub fn row_h(&self, cm: &ControlMetrics) -> i32 {
        items_row_h(&self.items, cm)
    }

    fn visible(&self) -> usize {
        self.rows.min(self.items.len()).max(1)
    }

    fn keep_in_view(&mut self, i: usize) {
        let visible = self.visible();
        scroll_into_view(&mut self.top, i, visible);
    }

    pub fn toggle(&mut self) -> bool {
        if !self.enabled || self.items.is_empty() {
            return false;
        }
        if self.open.is_some() {
            self.open = None;
        } else {
            let at = self.matching().unwrap_or(self.selected);
            self.open = Some(at);
            self.list_at = None;
            self.top = at.saturating_sub(self.visible() - 1).min(at);
        }
        true
    }

    /// Places the just opened list for a host that shows it past its owner's edges, as a popup
    /// list goes: under `field`, or over it when its rows don't fit below inside `room`; with
    /// room for neither, on the roomier side with the rows that fit there, `most` rows at most.
    pub fn drop_within(&mut self, field: Rect, cm: &ControlMetrics, room: Rect, most: usize) {
        let Some(at) = self.open else {
            return;
        };
        let row_h = self.row_h(cm).max(1);
        let want = most.min(self.items.len()).max(1);
        let fit = |space: i32| (usize::try_from((space - 2) / row_h).unwrap_or(0)).min(want);
        let (below, above) = (fit(room.bottom() - field.bottom()), fit(field.y - room.y));
        let up = below < want && above > below;
        self.rows = if up { above } else { below }.max(1);
        let h = self.visible() as i32 * row_h + 2;
        self.list_at = Some((field.x, if up { field.y - h } else { field.bottom() }));
        self.top = at.saturating_sub(self.visible() - 1).min(at);
    }

    pub fn pick(&mut self, i: usize) -> bool {
        if self.items.get(i).is_some_and(|it| it.greyed) {
            return false;
        }
        let from_list = self.open.take().is_some();
        if i >= self.items.len() {
            return false;
        }
        self.chosen |= from_list;
        let was = self.edit.as_ref().map(|e| e.text().to_string());
        self.fill(i);
        let changed = i != self.selected || was != self.edit.as_ref().map(|e| e.text().to_string());
        self.selected = i;
        changed
    }

    /// Up / Down: with the list open move its highlight, else pick the neighbouring item, skipping greyed rows. An editable combo's field takes the item's text and steps from the item it holds (Down from other text goes to the first, Up does nothing). Returns whether the pick or field changed.
    pub fn step(&mut self, down: bool) -> bool {
        let n = self.items.len();
        if !self.enabled || n == 0 {
            return false;
        }
        if self.edit.is_some() {
            let next = match (self.open.or_else(|| self.matching()), down) {
                (None, true) => 0,
                (None, false) => return false,
                (Some(i), true) => (i + 1).min(n - 1),
                (Some(i), false) => i.saturating_sub(1),
            };
            if self.matching() == Some(next) && self.open.is_none_or(|o| o == next) {
                return false;
            }
            self.fill(next);
            if self.open.is_some() {
                self.open = Some(next);
                self.keep_in_view(next);
            }
            return true;
        }
        let cur = self.open.unwrap_or(self.selected);
        self.move_to(self.neighbour(down).unwrap_or(cur))
    }

    /// The item [`Combo::step`] goes to in a combo without a field.
    fn neighbour(&self, down: bool) -> Option<usize> {
        let cur = self.open.unwrap_or(self.selected);
        match down {
            true => (cur + 1..self.items.len()).find(|&i| !self.items[i].greyed),
            false => (0..cur).rev().find(|&i| !self.items[i].greyed),
        }
    }

    /// Whether [`Combo::step`] would move a combo without a field.
    pub fn can_step(&self, down: bool) -> bool {
        self.enabled && self.neighbour(down).is_some()
    }

    /// Move the open list's highlight to `i`, scrolled into view, or with the list closed pick `i`.
    /// True when the pick changed.
    fn move_to(&mut self, i: usize) -> bool {
        match self.open {
            Some(_) => {
                self.open = Some(i);
                self.keep_in_view(i);
                false
            }
            None => {
                let changed = i != self.selected;
                self.selected = i;
                changed
            }
        }
    }

    pub fn jump(&mut self, end: bool) -> bool {
        let n = self.items.len();
        if !self.enabled || n == 0 {
            return false;
        }
        let open = |&i: &usize| !self.items[i].greyed;
        let i = if end {
            (0..n).rev().find(open)
        } else {
            (0..n).find(open)
        };
        let Some(i) = i else {
            return false;
        };
        self.move_to(i)
    }

    pub fn hover(&mut self, i: usize) -> bool {
        let follows =
            self.open.is_some_and(|o| o != i) && self.items.get(i).is_some_and(|it| !it.greyed);
        if follows {
            self.open = Some(i);
        }
        follows
    }

    pub fn take(&mut self) -> bool {
        match self.open {
            Some(i) => self.pick(i),
            None => false,
        }
    }

    /// A reader asked to see row `i` of the open list: it scrolls in and the highlight stays.
    /// True when it moved.
    pub fn reveal(&mut self, i: usize) -> bool {
        let top = self.top;
        if self.open.is_some() && i < self.items.len() {
            self.keep_in_view(i);
        }
        self.top != top
    }

    pub fn scroll(&mut self, rows: i32) -> bool {
        let top = self.at().scrolled(rows);
        let moved = top != self.top;
        self.top = top;
        moved
    }

    fn at(&self) -> RowScroll {
        RowScroll {
            top: self.top,
            visible: self.visible(),
            total: self.items.len(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub field: Rect,
    pub drop: Rect,
    pub icon: Option<Rect>,
    pub highlight: Rect,
    pub text: Rect,
    /// The open list under the field, and its scrollbar when the items
    /// outgrow the rows.
    pub list: Rect,
    pub scrollbar: Option<Rect>,
    /// The look's shortest scrollbar thumb, which hit and drag lay the
    /// bar out with as `draw` does.
    pub thumb_min: i32,
    /// The open list's row height, which hit and access lay the rows out
    /// with as `draw_list` does.
    pub row_h: i32,
}

pub const COMBO_H: i32 = ROW_H;

/// How far into the field an editable combo without icons starts its
/// text: 3 px further in than a plain edit's `FIELD_PAD`.
pub const EDIT_TEXT_X: i32 = 6;

/// Where the open list goes under `field`: its rows plus a 1 px border above and below (a shadow falls outside).
pub fn list_rect(combo: &Combo, field: Rect, cm: &ControlMetrics) -> Rect {
    list_rect_rows(combo, field, combo.row_h(cm))
}

fn list_rect_rows(combo: &Combo, field: Rect, row_h: i32) -> Rect {
    let n = combo.visible() as i32;
    let (x, y) = combo.list_at.unwrap_or((field.x, field.bottom()));
    Rect::new(x, y, field.width, n * row_h + 2)
}

/// A combo's open list for a host that shows it on a popup: `field` is the combo's rect and
/// `cm` its sizes as its owner lays it out, `px` its text px. The owner draws at `s: 1`.
pub struct Popped<'a> {
    pub combo: &'a mut Combo,
    pub field: Rect,
    pub cm: ControlMetrics,
    pub px: u32,
}

/// Dismissing it closes the list.
impl Hosted for Popped<'_> {
    fn spots(&self) -> Vec<Spot> {
        if self.combo.open.is_none() {
            return Vec::new();
        }
        vec![Spot {
            rect: layout(self.combo, self.field, &self.cm).list,
            anchor: Anchor::Below(self.field),
        }]
    }

    fn place(&mut self, level: usize, origin: (i32, i32)) {
        if level == 0 {
            self.combo.list_at = Some(origin);
        }
    }

    fn shadow(&self, theme: &crate::theme::Theme) -> i32 {
        list_shadow(theme)
    }

    fn draw_level(
        &self,
        level: usize,
        c: &mut Canvas,
        by: (i32, i32),
        theme: &crate::theme::Theme,
        text: &TextRenderer,
    ) {
        if level != 0 || self.combo.open.is_none() {
            return;
        }
        let lay = layout(self.combo, self.field, &self.cm);
        let moved = |r: Rect| Rect::new(r.x + by.0, r.y + by.1, r.width, r.height);
        draw_list(
            c,
            text,
            &Paint {
                s: 1,
                ..theme.paint()
            },
            &self.combo.items,
            self.combo.open,
            self.combo.top,
            self.combo.rows,
            moved(lay.list),
            lay.scrollbar.map(moved),
            None,
            self.px,
        );
    }

    fn host(&mut self) {
        self.combo.hosted = true;
    }

    fn dismiss(&mut self) {
        self.combo.open = None;
    }
}

/// How far right and down of the open list its shadow reaches under `theme`'s look, logical px.
pub fn list_shadow(theme: &crate::theme::Theme) -> i32 {
    match theme
        .look
        .style()
        .and_then(|st| st.drop_list)
        .and_then(|d| d.shadow)
    {
        Some(_) => crate::style::DropShadow::N as i32,
        None => 0,
    }
}

pub fn layout(combo: &Combo, field: Rect, cm: &ControlMetrics) -> Layout {
    layout_rows(combo, field, cm, combo.row_h(cm))
}

/// [`layout`] with the open list's rows `row_h` tall; draw it with [`draw_list_rows`].
pub fn layout_rows(combo: &Combo, field: Rect, cm: &ControlMetrics, row_h: i32) -> Layout {
    let inner = field.inset(2);
    let drop = Rect::new(
        inner.right() - cm.combo_drop,
        inner.y,
        cm.combo_drop,
        inner.height,
    );
    // The place icon, or else the picked row's swatch as a list row draws it, sits 3 px inside
    // the frame, centred down the field's inner box.
    let icon = match (&combo.icon, field_swatch(combo)) {
        (Some(_), _) => {
            let side = field_icon_px(cm.text, field.height);
            Some(Rect::new(
                field.x + FIELD_PAD,
                inner.y + (inner.height - side) / 2,
                side,
                side,
            ))
        }
        (None, Some(_)) => Some(Rect::new(
            field.x + FIELD_PAD,
            inner.y + (inner.height - row_h + 2) / 2,
            row_h,
            row_h - 2,
        )),
        (None, None) => None,
    };
    let text_x = match (icon, combo.edit.is_some()) {
        (Some(i), _) => i.right() + ICON_GAP,
        (None, true) => field.x + EDIT_TEXT_X,
        (None, false) => inner.x + 2,
    };
    let highlight = Rect::new(
        inner.x + 1,
        inner.y + 1,
        drop.x - cm.combo_gap - inner.x - 1,
        inner.height - 2,
    );
    // The address bar's edit sits 1 px below the centre of the inner
    // box; a plain editable one starts `EDIT_TEXT_X` in and fills the
    // field's height less its 3 px pad.
    let text = match (icon, combo.edit.is_some()) {
        (None, true) => Rect::new(
            text_x,
            field.y + FIELD_PAD,
            (drop.x - 2 - text_x).max(0),
            (field.height - 2 * FIELD_PAD).max(0),
        ),
        _ => Rect::new(
            text_x,
            inner.y + combo.edit.is_some() as i32,
            (drop.x - 2 - text_x).max(0),
            inner.height,
        ),
    };
    let list = list_rect_rows(combo, field, row_h);
    let scrollbar = (combo.items.len() > combo.rows).then(|| {
        Rect::new(
            list.right() - 1 - cm.scroll,
            list.y + 1,
            cm.scroll,
            list.height - 2,
        )
    });
    Layout {
        field,
        drop,
        icon,
        highlight,
        text,
        list,
        scrollbar,
        thumb_min: cm.thumb_min,
        row_h,
    }
}

/// Widens `lay`'s open list past its field to the width its widest row's text takes at `px`,
/// to `right` at most; a row still wider ends in an ellipsis when drawn.
pub fn widen_list(combo: &Combo, lay: &mut Layout, text: &TextRenderer, px: u32, right: i32) {
    widen_to(lay, rows_need(combo, lay.row_h, text, px, 1), right);
}

/// The width in logical px the open list's rows, `row_h` tall, take for the widest row's text at
/// `px`, scrollbar aside. A canvas drawn at scale `s` passes `s` times the 1x px.
pub fn rows_need(combo: &Combo, row_h: i32, text: &TextRenderer, px: u32, s: i32) -> i32 {
    items_need(&combo.items, row_h, text, px, s)
}

/// [`rows_need`] for a list of `items`.
pub fn items_need(items: &[ListItem], row_h: i32, text: &TextRenderer, px: u32, s: i32) -> i32 {
    let s = s.max(1);
    let shell = shell(items);
    let slot = icon_slot(items, 1, row_h);
    items
        .iter()
        .map(|it| {
            let start = match shell {
                true => LIST_ICON_X + it.indent * INDENT_STEP + slot + ICON_GAP,
                false => plain_text_x(items, row_h, TextUnits::ONE),
            };
            1 + start + (text.measure(&it.text, false, px) + s - 1) / s + 3
        })
        .max()
        .unwrap_or(0)
}

/// [`widen_list`] to rows `need` px wide ([`rows_need`]).
fn widen_to(lay: &mut Layout, need: i32, right: i32) {
    let need = need + lay.scrollbar.map_or(0, |sb| sb.width);
    let width = need.min(right - lay.list.x).max(lay.list.width);
    let grow = width - lay.list.width;
    lay.list.width = width;
    if let Some(sb) = &mut lay.scrollbar {
        sb.x += grow;
    }
}

/// What a point lands on. The open list covers whatever is under it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Field,
    Drop,
    Row(usize),
    /// A part of the open list's scrollbar, a thumb with its grab offset.
    Bar(BarHit),
}

pub fn hit(combo: &Combo, lay: &Layout, x: i32, y: i32) -> Option<Hit> {
    if combo.open.is_some() && lay.list.contains(x, y) {
        if let Some(sb) = lay.scrollbar.filter(|sb| sb.contains(x, y)) {
            return combo.at().hit(sb, lay.thumb_min, x, y).map(Hit::Bar);
        }
        // The frame's bottom pixel sits under the last row in view: no
        // row, rather than the hidden one after it.
        let k = ((y - lay.list.y - 1) / lay.row_h).max(0) as usize;
        let row = combo.top + k;
        return (k < combo.visible() && row < combo.items.len()).then_some(Hit::Row(row));
    }
    if lay.drop.contains(x, y) {
        return Some(Hit::Drop);
    }
    lay.field.contains(x, y).then_some(Hit::Field)
}

pub fn top_at(combo: &Combo, lay: &Layout, y: i32, grab: i32) -> usize {
    lay.scrollbar.map_or(combo.top, |sb| {
        combo.at().top_at(sb, lay.thumb_min, y, grab)
    })
}

impl Hit {
    pub fn bar(self) -> Option<BarHit> {
        match self {
            Hit::Bar(b) => Some(b),
            Hit::Field | Hit::Drop | Hit::Row(_) => None,
        }
    }
}

impl Combo {
    /// The pointer over part `hit`: the I-beam on an enabled editable field.
    pub fn shape(&self, hit: Option<Hit>) -> Shape {
        match hit {
            Some(Hit::Field) if self.enabled && self.edit.is_some() => Shape::Text,
            _ => Shape::Default,
        }
    }

    /// A drag at (`x`, `y`): over an enabled editable field with its list closed the field shows
    /// a drop caret there and takes the drag (`true`); anywhere else the drop caret goes.
    pub fn drag_over(&mut self, lay: &Layout, x: i32, y: i32) -> bool {
        let takes = self.enabled
            && self.open.is_none()
            && self.edit.as_ref().is_some_and(|e| !e.is_secret())
            && hit(self, lay, x, y) == Some(Hit::Field);
        self.drop_x = takes.then_some(x);
        takes
    }

    /// The drag left or ended: `true` when a drop caret was showing.
    pub fn drag_leave(&mut self) -> bool {
        self.drop_x.take().is_some()
    }

    /// The scroll offset one step on for a drag resting on the field
    /// ([`crate::textedit::drag_scroll`], a [`LINE_H`] band at each side), None when it stays.
    pub fn drag_scroll(&self, lay: &Layout, text: &TextRenderer, px: u32) -> Option<usize> {
        let (x, edit) = (self.drop_x?, self.edit.as_ref()?);
        let from = crate::controls::form::visible_from(edit, &self.first);
        let w = lay.text.width;
        crate::textedit::drag_scroll(text, edit.text(), from, w, LINE_H, x - lay.text.x, px)
    }

    /// Take [`Combo::drag_scroll`]'s step, for a host's tick; `true` when the field moved.
    pub fn drag_tick(&mut self, lay: &Layout, text: &TextRenderer, px: u32) -> bool {
        let Some(to) = self.drag_scroll(lay, text, px) else {
            return false;
        };
        self.first.set(to);
        true
    }

    /// A drag dropped `line` on the field: it goes in at the drop caret as
    /// [`TextEdit::drop_text`] puts it. `false` when the field was not taking the drag or
    /// nothing went in.
    pub fn drop_text(
        &mut self,
        lay: &Layout,
        line: &crate::textedit::DropLine,
        text: &TextRenderer,
        px: u32,
    ) -> bool {
        let Some(x) = self.drop_x.take() else {
            return false;
        };
        let at = self.edit_index(text, px, x - lay.text.x);
        self.edit.as_mut().is_some_and(|e| e.drop_text(at, line))
    }

    /// A press on part `bar` of the open list's scrollbar: an arrow scrolls a row, the track a page; the thumb is grabbed into `thumb` for [`Combo::drag_bar`]. True when the list scrolled.
    pub fn press_bar(&mut self, bar: BarHit, thumb: &mut ThumbDrag) -> bool {
        match thumb.press(Axis::Vertical, bar).by(1, self.rows as i64) {
            0 => false,
            n => self.scroll(n as i32),
        }
    }

    pub fn drag_bar(&mut self, lay: &Layout, thumb: &ThumbDrag, y: i32) -> bool {
        let Some(grab) = thumb.grab(Axis::Vertical) else {
            return false;
        };
        let top = top_at(self, lay, y, grab);
        let moved = top != self.top;
        self.top = top;
        moved
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ComboLit {
    pub frame: Interaction,
    pub drop: Interaction,
}

impl ComboLit {
    pub const IDLE: ComboLit = ComboLit {
        frame: Interaction::Idle,
        drop: Interaction::Idle,
    };
}

/// The closed part: field, picked item and drop button. `focus` draws the picked item on the highlight (its place icon blended half); `cue` adds focus dots on the highlight's edge, hidden until the keyboard is used. Under a style with a [`Part::ComboList`] the list is one button: the picked item stays plain on it, `cue` rings it 3 px inside the button, and it draws held while the list is open. An editable combo draws its icon and edit instead. `lit` is what the pointer does to its frame and drop button. The open list is `draw_list`, drawn last by the caller.
#[allow(clippy::too_many_arguments)]
pub fn draw(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    combo: &Combo,
    lay: &Layout,
    focus: bool,
    cue: bool,
    caret: Caret,
    lit: ComboLit,
    px: u32,
) {
    let Paint { cs, s, .. } = *p;
    let field = lay.field.scaled(s);
    let editable = combo.edit.is_some();
    let fill = if combo.enabled {
        cs.window
    } else {
        cs.button_face
    };
    c.fill_rect(field, fill);
    let list_button = p
        .look
        .style()
        .is_some_and(|st| st.part(Part::ComboList).is_some());
    // A list that is one button draws it held while its list is open,
    // wherever the pointer is.
    let ptr = if list_button && !editable && combo.open.is_some() {
        Interaction::Pressed
    } else {
        lit.frame
    };
    let look = ComboLook {
        enabled: combo.enabled,
        focused: focus && editable,
        ptr,
        editable,
    };
    draw_combo_frame(c, p, field, lay.drop.scaled(s), fill, look);
    if let (Some(color), None, Some(r)) = (field_swatch(combo), &combo.icon, lay.icon) {
        let ink = if combo.enabled {
            cs.window_text
        } else {
            cs.gray_text
        };
        draw_swatch(c, r.scaled(s), color, ink, s);
    }
    if let (Some(icon), Some(r)) = (&combo.icon, lay.icon) {
        let r = r.scaled(s);
        // A smaller icon than the box (one fetched before the text grew) centres in it.
        let x = r.x + (r.width - icon.width as i32).max(0) / 2;
        let y = r.y + (r.height - icon.height as i32).max(0) / 2;
        let icon = &*crate::icon::on_ground(icon, cs.window, cs.window_text, s);
        if focus && combo.enabled && !editable && !list_button {
            let tinted = crate::controls::iconview::tint_selected(icon, cs.hilight);
            c.blit_over(x, y, &tinted);
        } else {
            c.blit_over(x, y, icon);
        }
    }
    let tr = lay.text.scaled(s);
    let keep = match combo.edit {
        Some(_) => 0,
        None => combo.items.get(combo.selected).map_or(0, |i| i.keep),
    };
    let value = fitted(text, combo.text(), keep, tr.width, px);
    if !combo.enabled {
        // Under a style's edit border the ring of what sits behind the
        // combo runs 3 px left of the drop button, inside the text rect's
        // last column, so the greyed value stops short of it.
        let ringed = p
            .look
            .style()
            .is_some_and(|st| st.part(crate::style::Part::EditBorder).is_some());
        let clip = if ringed {
            Rect::new(
                field.x,
                field.y,
                lay.drop.x * s - 3 * s - field.x,
                field.height,
            )
        } else {
            field
        };
        c.with_clip(clip, |c| {
            draw_disabled_label(
                c,
                text.pinned(value.lang),
                p,
                tr,
                &value.text,
                Align::Left,
                px,
                Some(crate::style::Part::EditBorder),
            )
        });
    } else if let Some(edit) = &combo.edit {
        // A drag resting on the field scrolls it (`drag_tick`), so the caret no longer pins the
        // view. A field without the focus shows its start.
        let from = crate::controls::form::visible_from(edit, &combo.first);
        let first = match combo.drop_x {
            Some(_) => from,
            None if focus => edit_first_visible(text, edit, tr.width, px, from),
            None => 0,
        };
        combo.first.set(first);
        match combo.drop_x {
            Some(x) => {
                let dx = x * s - tr.x;
                let at = crate::textedit::field_index_at(text, edit.text(), first, dx, px);
                draw_edit_text_dropping(c, text, edit, tr, px, p, caret, first, at);
            }
            None => draw_edit_text(c, text, edit, tr, px, p, caret, first),
        }
    } else if list_button {
        let ink = combo_list_ink(p, ptr);
        text.pinned(value.lang)
            .draw(c, tr, &value.text, false, ink, Align::Left, px);
        if focus && cue && combo.open.is_none() {
            // It starts where the highlight would (3 px in, or past an
            // icon a host draws over the field and moves the highlight
            // for), or a pixel right of the combo's own place icon.
            let left = lay
                .icon
                .map_or(lay.highlight.scaled(s).x, |r| r.scaled(s).right() + s);
            let drop = lay.drop.scaled(s);
            let ring = Rect::new(
                left,
                field.y + 3 * s,
                drop.x - 2 * s - left,
                field.height - 6 * s,
            );
            // Dots where x + y is odd counting from the list's top-left.
            let origin = (-field.x.div_euclid(s), -field.y.div_euclid(s));
            let white = crate::theme::Color::rgb(0xFF, 0xFF, 0xFF);
            draw_focus_ring_screen(c, ring, s, RingInk::Xor(white), origin);
        }
    } else if focus {
        // With a place icon the highlight covers the label alone: the
        // text's advance from its left edge, 13 px tall on the text's
        // row.
        let hl = match lay.icon {
            Some(_) => {
                let w = text.pinned(value.lang).measure(&value.text, false, px);
                let h = p.text.len(LINE_H) * s;
                Rect::new(tr.x, tr.y + (tr.height - h) / 2, w.min(tr.width), h)
            }
            None => lay.highlight.scaled(s),
        };
        c.fill_rect(hl, cs.hilight);
        text.pinned(value.lang)
            .draw(c, tr, &value.text, false, cs.hilight_text, Align::Left, px);
        if cue {
            // The field's ring alternates the inverted highlight with
            // ink; the second pass, its origin off by one, takes the
            // other parity.
            draw_focus_ring_screen(c, hl, s, cs.hilight.inverted(), (0, 0));
            draw_focus_ring_screen(c, hl, s, cs.button_text, (1, 0));
        }
    } else {
        text.pinned(value.lang)
            .draw(c, tr, &value.text, false, cs.button_text, Align::Left, px);
    }
    draw_combo_drop(c, p, lay.drop.scaled(s), combo.enabled, lit.drop, editable);
}

/// Whether [`draw`] cut a drop-down list's picked value to an ellipsis; `px` and `s` are what
/// `draw` got. An editable field scrolls instead.
pub fn value_cut(combo: &Combo, lay: &Layout, text: &TextRenderer, s: i32, px: u32) -> bool {
    combo.edit.is_none() && !fits(text, combo.text(), lay.text.scaled(s).width, px)
}

fn fits(text: &TextRenderer, s: &str, width: i32, px: u32) -> bool {
    text.ink_width(s, false, px) <= width
}

/// `s` whole while its ink fits `width`, else cut to an ellipsis keeping its last `keep` bytes.
fn fitted<'t>(
    text: &TextRenderer,
    s: &'t str,
    keep: usize,
    width: i32,
    px: u32,
) -> crate::text::Cut<'t> {
    if fits(text, s, width, px) {
        crate::text::Cut {
            text: s.into(),
            lang: text.lang_for(s),
        }
    } else {
        text.ellipsize_keeping(s, keep, width, false, px)
    }
}

/// Where a click at logical `x` puts an editable combo's caret (a byte index), counted from
/// the scroll `draw` left; `px` and `s` are what `draw` got.
pub fn index_at(
    combo: &Combo,
    lay: &Layout,
    text: &TextRenderer,
    px: u32,
    s: i32,
    x: i32,
) -> usize {
    let Some(edit) = &combo.edit else {
        return 0;
    };
    let tr = lay.text.scaled(s);
    let first = crate::controls::form::visible_from(edit, &combo.first);
    crate::textedit::field_index_at(text, edit.text(), first, x * s - tr.x, px)
}

/// The open list: the look's frame and shadow ([`crate::look::widgets::draw_drop_list`]), white rows from `top`, and `scrollbar` when given. A plain list highlights the whole row inside the frame, text 3 px in (grown with the text) on a 13 px line; a plain row's swatch sits before its text; a shell list (any item with an icon) draws 16 px rows with the icon at its indent, the label 4 px after it, and the highlight behind the label only.
#[allow(clippy::too_many_arguments)]
pub fn draw_list(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    items: &[ListItem],
    highlighted: Option<usize>,
    top: usize,
    rows: usize,
    list: Rect,
    scrollbar: Option<Rect>,
    bar: Lit<ScrollHit>,
    px: u32,
) {
    let row_h = items_row_h(items, &p.look.controls_at_100().grown(p.text));
    draw_list_rows(
        c,
        text,
        p,
        items,
        highlighted,
        top,
        rows,
        list,
        scrollbar,
        bar,
        px,
        row_h,
    );
}

/// [`draw_list`] with rows `row_h` tall, for a list laid out by [`layout_rows`].
#[allow(clippy::too_many_arguments)]
pub fn draw_list_rows(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    items: &[ListItem],
    highlighted: Option<usize>,
    top: usize,
    rows: usize,
    list: Rect,
    scrollbar: Option<Rect>,
    bar: Lit<ScrollHit>,
    px: u32,
    row_h: i32,
) {
    let Paint { cs, s, .. } = *p;
    let l = list.scaled(s);
    draw_drop_list(c, p, l);
    let mut inner = l.inset(s);
    if let Some(sb) = scrollbar {
        let sb = sb.scaled(s);
        inner.width -= sb.width;
        draw_scrollbar(c, p, sb, top, rows, items.len(), bar);
    }
    let shell = shell(items);
    let slot = icon_slot(items, s, row_h);
    let rh = row_h * s;
    for (row, i) in (top..items.len().min(top + rows)).enumerate() {
        let r = Rect::new(inner.x, inner.y + row as i32 * rh, inner.width, rh);
        let keyed = highlighted == Some(i);
        let lit = keyed && !items[i].greyed;
        let (bg, fg) = if lit {
            (cs.hilight, cs.hilight_text)
        } else if items[i].greyed {
            (cs.window, cs.gray_text)
        } else {
            (cs.window, cs.button_text)
        };
        if !shell {
            c.fill_rect(r, bg);
            // The text is set on a 13 px line (grown with the text) centred
            // in the row: the whole of a 13 px row, a row down a 15 px one.
            let line = p.text.len(LINE_H) * s;
            let ty = r.y + (r.height - line) / 2;
            if let Some(color) = items[i].swatch {
                let ink = if items[i].greyed {
                    cs.gray_text
                } else {
                    cs.window_text
                };
                let x = r.x + (FIELD_PAD - 1) * s;
                let swatch = Rect::new(x, r.y + s, rh, rh - 2 * s);
                draw_swatch(c, swatch, color, ink, s);
            }
            let inset = plain_text_x(items, row_h, p.text) * s;
            let tr = Rect::new(r.x + inset, ty, r.width - inset, line);
            let label = fitted(text, &items[i].text, items[i].keep, tr.width, px);
            let tr = text
                .pinned(label.lang)
                .ink_box(tr, &label.text, false, px, c.scale());
            text.pinned(label.lang)
                .draw(c, tr, &label.text, false, fg, Align::Left, px);
            if keyed && !lit {
                draw_focus_ring_screen(c, r, s, cs.window_text, (0, 0));
            }
            continue;
        }
        let ix = r.x + (LIST_ICON_X + items[i].indent * INDENT_STEP) * s;
        if let Some(icon) = &items[i].icon {
            let icon = &*crate::icon::on_ground(icon, cs.window, cs.window_text, s);
            let (mut dx, mut dy) = (0, (row_h - SHELL_ROW_H) / 2 * s);
            if slot > 16 {
                dx = (slot * s - icon.width as i32).max(0) / 2;
                dy = (rh - icon.height as i32).max(0) / 2;
            }
            if items[i].greyed {
                c.blit_over_faded(ix + dx, r.y + dy, icon, 1, 2);
            } else {
                c.blit_over(ix + dx, r.y + dy, icon);
            }
        }
        let tx = ix + (slot + ICON_GAP) * s;
        let label = fitted(
            text,
            &items[i].text,
            items[i].keep,
            inner.right() - s - tx,
            px,
        );
        let tw = text.pinned(label.lang).measure(&label.text, false, px);
        let hl = Rect::new(tx - s, r.y + s, tw + 2 * s, r.height - s).intersect(&inner);
        if lit {
            c.fill_rect(hl, bg);
            // On a shell row the focus rectangle alternates the inverted highlight with the highlight itself, not with ink.
            draw_focus_ring_screen(c, hl, s, cs.hilight.inverted(), (0, 0));
        } else if keyed {
            draw_focus_ring_screen(c, hl, s, cs.window_text, (0, 0));
        }
        let tr = Rect::new(tx, r.y + s, (inner.right() - tx).max(0), r.height);
        let tr = text
            .pinned(label.lang)
            .ink_box(tr, &label.text, false, px, c.scale());
        text.pinned(label.lang)
            .draw(c, tr, &label.text, false, fg, Align::Left, px);
    }
}

/// The combo's `access` part: a combo box valued by its picked row's text (an editable one by its text input) over its rows (the picked one selected, the highlighted one while open unless greyed), plus a text input for an editable combo. A row with a swatch, and the combo while it is picked, are described by the colour's hex. While open, the list's bounds are its rows in view and a row scrolled out lies outside them ([`Combo::reveal`]). Returns the focused node: the highlighted row while open, else the field of an editable combo, else the combo. `name` is the spoken name of the combo and of its text input.
#[expect(clippy::too_many_arguments)]
pub fn access(
    combo: &Combo,
    lay: &Layout,
    text: &TextRenderer,
    px: u32,
    tree: &mut Tree,
    parent: NodeId,
    key: impl std::hash::Hash,
    name: &str,
) -> NodeId {
    push_access(combo, lay, text, px, tree, parent, key, Some(name))
}

/// [`access`] for a combo a caption labels through `push_labelled_by`, which sets no name of its own (a form, the file dialog, the tray sheet, a dialog field).
pub fn access_unlabelled(
    combo: &Combo,
    lay: &Layout,
    text: &TextRenderer,
    px: u32,
    tree: &mut Tree,
    parent: NodeId,
    key: impl std::hash::Hash,
) -> NodeId {
    push_access(combo, lay, text, px, tree, parent, key, None)
}

#[expect(clippy::too_many_arguments)]
fn push_access(
    combo: &Combo,
    lay: &Layout,
    text: &TextRenderer,
    px: u32,
    tree: &mut Tree,
    parent: NodeId,
    key: impl std::hash::Hash,
    name: Option<&str>,
) -> NodeId {
    let role = if combo.edit.is_some() {
        Role::EditableComboBox
    } else {
        Role::ComboBox
    };
    let mut n = access::node(role, lay.field);
    if let Some(name) = name {
        n.set_label(name);
    }
    if combo.edit.is_none()
        && let Some(item) = combo.items.get(combo.selected)
    {
        n.set_value(item.text.as_str());
        if let Some(c) = item.swatch {
            n.set_description(c.hex());
        }
    }
    n.set_expanded(combo.open.is_some());
    n.set_has_popup(accesskit::HasPopup::Listbox);
    access::focusable(&mut n, combo.enabled);
    let id = tree.push(parent, key, n);
    let mut focus = id;
    if let Some(edit) = &combo.edit {
        let first = crate::controls::form::visible_from(edit, &combo.first);
        let field = Rect::new(
            lay.text.x - FIELD_PAD,
            lay.field.y,
            lay.text.width + 2 * FIELD_PAD,
            lay.field.height,
        );
        focus = access_edit(
            edit,
            first,
            false,
            field,
            combo.enabled,
            text,
            px,
            tree,
            id,
            "edit",
        );
        if let (Some(name), Some(n)) = (name, tree.get_mut(Tree::id_of(id, "edit"))) {
            n.set_label(name);
        }
    }
    let rh = lay.row_h;
    let rows = Rect::new(
        lay.list.x + 1,
        lay.list.y + 1,
        lay.list.width - 2,
        combo.visible() as i32 * rh,
    );
    let mut l = access::node(Role::ListBox, rows);
    l.set_size_of_set(combo.items.len());
    let list = tree.push(id, "list", l);
    let picked = combo.open.unwrap_or(combo.selected);
    for (i, item) in combo.items.iter().enumerate() {
        let mut o = Node::new(Role::ListBoxOption);
        o.set_label(item.text.as_str());
        o.set_position_in_set(i);
        if let Some(c) = item.swatch {
            o.set_description(c.hex());
        }
        if combo.open.is_some() {
            let y = rows.y + (i as i32 - combo.top as i32) * rh;
            let row = Rect::new(rows.x, y, rows.width, rh);
            o.set_bounds(access::row_bounds(rows, row));
        }
        // A closed editable combo's field holds its value, so its rows stay unselected: a
        // selection there would pull a reader's focus to the list whenever the items change.
        let selected = match combo.open {
            Some(_) => !item.greyed,
            None => combo.edit.is_none(),
        };
        o.set_selected(i == picked && selected);
        if item.greyed {
            o.set_disabled();
        }
        let oid = tree.push(list, i, o);
        if combo.open == Some(i) {
            focus = oid;
        }
    }
    focus
}

#[cfg(test)]
mod tests;
