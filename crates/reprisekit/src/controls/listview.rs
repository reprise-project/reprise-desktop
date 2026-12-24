//! The list view in Details mode (Explorer's right pane): a header of column buttons over 17 px rows
//! (16 px icon plus cells), scrollbars when rows or columns outgrow the box, inside a 2 px sunken edge.
//! The host owns the rows and the icons.
//!
//! - Header strip: the look's height (17 in Classic); title ink 6 px in (`HEADER_TEXT_X`).
//! - Sort arrow: 9 px past the title's advance. A right-aligned title moves left to make room, the
//!   arrow stopping `ControlMetrics::header_arrow_end` short of the column's end (7 px Classic, 2 px
//!   Blue). With `header_arrow_over` the arrow is centred over the column and the title stays put.
//!   Classic draws a solid `button_shadow` triangle, 7x4, apex up, 6 rows under the header's top.
//! - Horizontal scrollbar: `ControlMetrics::scroll` thick, flush under the body.
//! - In-place rename box: 146x17 for a 126 px name, 1 px `window_frame` border on `window`; the border
//!   sits 3 px left of the name's origin and the text 2 px right of it ([`ListView::edit_rect`]).
//! - A look that boxes its items (`look::widgets::item`) boxes a selected, hot ([`ListView::hot`]) or
//!   focused row from the first column to the body's right edge and one row past its foot, shared with
//!   the next row's box; text stays black. The lead row draws darker with focus; without it
//!   ([`ListView::inactive`]) the selection greys.
//! - Classic fills a selection with `hilight`, or with the face colour while the list lacks the
//!   keyboard; a drop target stays lit.

use crate::access::{self, Tree, accesskit};
use crate::classic::widgets::{
    Axis, BarHit, ScrollHit, ScrollParts, axis_lit, bar_hit, draw_focus_ring, edit_first_visible,
    scrollbar_parts, scrollbar_pos_at,
};
use crate::controls::metrics::ControlMetrics;
use crate::controls::scrollbar::{self, ThumbDrag};
use crate::controls::shellview::note;
use crate::look::Paint;
use crate::look::widgets::header as header_widgets;
use crate::look::widgets::item::{self, Mark};
use crate::look::widgets::{
    draw_checkbox, draw_checkbox_disabled, draw_edit_text, draw_field_frame, draw_hscrollbar,
    draw_scrollbar, draw_share_bar,
};
use crate::pointer::{Click, DoubleClick, Interaction, Lit, Pointer, Shape};
use crate::raster::{Canvas, Rect, ReportedTip};
use crate::selection::{Mods, Selection, TypeAhead, step_index};
use crate::text::{Align, Cut, TextRenderer};
use crate::textedit::{Caret, TextEdit, TextSpot};
use crate::theme::{Color, ColorScheme, TextUnits};
use accesskit::{Node, NodeId, Role};
use std::borrow::{Borrow, Cow};

/// The header strip's height in Classic; a look sets `ControlMetrics::list_header`.
pub const HEADER_H: i32 = 17;
pub const ROW_H: i32 = 17;
/// A group header's slot: the rule 18 px down, the group's first row 31 px down.
pub const GROUP_H: i32 = 31;
/// The band the title is centred in, the rule on its last row.
const GROUP_TITLE_H: i32 = 19;
pub const ICON_PX: i32 = 16;
/// The name column: icon 2 px in, text [`NAME_GAP`] after it; other columns' text and the header
/// text 6 px in.
pub(crate) const ICON_X: i32 = 2;
/// From an icon's edge to its name's text; a selected name's highlight starts at the edge.
pub(crate) const NAME_GAP: i32 = 2;
const NAME_X: i32 = ICON_X + ICON_PX + NAME_GAP;

/// The name's x in its row past an icon column `slot` px wide.
fn name_x(slot: i32) -> i32 {
    NAME_X - ICON_PX + slot
}
/// A tree row's indent per level; grows with the text.
const TREE_INDENT: i32 = 16;
/// The expander cell a tree row keeps before its icon, [`ICON_X`] past the indent; grows with the
/// text.
const EXPANDER_W: i32 = 16;
const CELL_X: i32 = 6;
/// A bar cell ([`Rows::bar`]) leaves this much of the row above and below it.
const BAR_INSET: i32 = 3;
const HEADER_TEXT_X: i32 = 6;
/// A check column's box: the look's check box side (13 px), 8 px from the frame edge, 3 px below the
/// row top; it replaces the icon and the first cell's text starts 7 px after it. The box and both
/// gaps grow by [`TextUnits::small`](crate::theme::TextUnits::small).
const CHECK_X: i32 = 8;
const CHECK_Y: i32 = 3;
const CHECK_TEXT_GAP: i32 = 7;

/// How far either side of a column's right edge the pointer grabs the divider.
pub const DIVIDER_GRAB: i32 = 4;
/// The narrowest a drag may leave a column, so an edge stays to grab.
pub const MIN_COL_W: i32 = 20;

/// How far the sorted column's body tint moves the window colour toward the window text, in 255ths
/// (white becomes 247 grey). Off by default: only Explorer's Details view tints.
const SORT_TINT: u8 = 8;

const ARROW_GAP: i32 = 9;

pub(crate) const EDIT_BACK: i32 = 3;
pub(crate) const EDIT_PAD_L: i32 = 5;
pub(crate) const EDIT_PAD_R: i32 = 15;
pub(crate) const EDIT_H: i32 = ROW_H;
/// How far the editable area sits inside the border on the top, bottom and right.
pub(crate) const EDIT_INSET: i32 = 2;

/// A group header's title inset from the body's left edge; bold, `window_text`.
pub(crate) const GROUP_TEXT_X: i32 = 14;
/// Px the title sits below a centred line in its band.
const GROUP_TEXT_DY: i32 = 1;
/// The group rule's left colour outside High Contrast; fades linearly to the window colour over
/// `GROUP_LINE_W` px.
const GROUP_LINE: Color = Color::rgb(166, 202, 240);
const GROUP_LINE_W: i32 = 300;
pub const GROUP_RULE_Y: i32 = GROUP_TITLE_H - 1;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Column {
    pub title: String,
    /// 100% px: the layout grows it by the text size.
    pub width: i32,
    pub right: bool,
    /// A live reading the header shows after the title (the machine's total), read as the
    /// header's description; a reader names the column and its cells by the title alone.
    pub figure: Option<String>,
}

impl Column {
    pub fn new(title: &str, width: i32) -> Column {
        Column {
            title: title.into(),
            width,
            right: false,
            figure: None,
        }
    }

    /// What the header shows: the title, with its figure after it.
    pub fn header_text(&self) -> std::borrow::Cow<'_, str> {
        match &self.figure {
            Some(f) => tr!(
                "listview-header-figure",
                title = self.title.as_str(),
                figure = f.as_str()
            )
            .into(),
            None => self.title.as_str().into(),
        }
    }
}

/// One row: its icon (16 px, already sized) and a cell per column.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub icon: Option<std::rc::Rc<Canvas>>,
    pub cells: Vec<String>,
}

/// What the view reads of its rows. A host with its own rows implements this over a borrow instead of
/// copying icons and cells into `Row`s per call.
pub trait Rows {
    fn len(&self) -> usize;
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
    fn icon(&self, row: usize) -> Option<&Canvas>;
    fn cell(&self, row: usize, col: usize) -> Cow<'_, str>;
    /// What a screen reader reads for cell `col` of row `row`: the drawn text unless a figure needs
    /// its unit spoken.
    fn spoken(&self, row: usize, col: usize) -> Cow<'_, str> {
        self.cell(row, col)
    }
    /// The icon column's width at text size `u`; rows that hand grown icons ([`Rows::icon_in`])
    /// grow it, the rest keep [`ICON_PX`].
    fn icon_slot(&self, u: TextUnits) -> i32 {
        let _ = u;
        ICON_PX
    }
    /// Row `row`'s icon for an icon column `slot` px wide at scale `s`, centred in it when the
    /// slot is wider.
    fn icon_in(&self, row: usize, slot: i32, s: i32) -> Option<&Canvas> {
        let _ = (slot, s);
        self.icon(row)
    }
    /// The first column holds file names, cut in their middle
    /// ([`TextRenderer::ellipsize_name`]) so their ends show.
    fn file_names(&self) -> bool {
        false
    }
    /// The last bytes of cell `col` of row `row` that stay whole when it is cut, the "..." going
    /// before them ([`TextRenderer::ellipsize_keeping`]); 0 (the default) cuts it at its end.
    fn keep(&self, row: usize, col: usize) -> usize {
        let _ = (row, col);
        0
    }
    /// A share from 0 to 1 that cell `col` of row `row` shows as a bar in place of its text.
    fn bar(&self, row: usize, col: usize) -> Option<f64> {
        let _ = (row, col);
        None
    }
    /// Row `row` is shown but can't be picked: grey text, a greyed check box that doesn't toggle.
    fn greyed(&self, row: usize) -> bool {
        let _ = row;
        false
    }
    /// Row `row`'s place in a tree; None for every row of a flat list (the default).
    fn branch(&self, row: usize) -> Option<Branch> {
        let _ = row;
        None
    }
    /// Row `row` stands for a link whose target is gone.
    fn broken(&self, _row: usize) -> bool {
        false
    }
    /// Row `row`'s icon is drawn at half strength: a file cut to the clipboard or hidden.
    fn faded(&self, row: usize) -> bool {
        let _ = row;
        false
    }
}

/// A row's place in a tree drawn down the first column.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Branch {
    pub depth: usize,
    /// Some(open) for a row with children, None for a leaf.
    pub open: Option<bool>,
}

impl Branch {
    /// The expander cell's left edge from the column's and its width, at text size `u`.
    fn expander(self, u: TextUnits) -> (i32, i32) {
        (
            ICON_X + self.depth as i32 * u.len(TREE_INDENT),
            u.len(EXPANDER_W),
        )
    }

    /// Px the row's icon and name sit right of a flat row's.
    fn shift(self, u: TextUnits) -> i32 {
        let (x, w) = self.expander(u);
        x + w - ICON_X
    }
}

fn tree_shift(b: Option<Branch>, u: TextUnits) -> i32 {
    b.map_or(0, |b| b.shift(u))
}

/// What Left or Right does on a tree row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TreeStep {
    Toggle(usize),
    Select(usize),
}

impl Rows for Vec<Row> {
    fn len(&self) -> usize {
        Vec::len(self)
    }
    fn icon(&self, row: usize) -> Option<&Canvas> {
        self.get(row).and_then(|r| r.icon.as_deref())
    }
    fn cell(&self, row: usize, col: usize) -> Cow<'_, str> {
        Cow::Borrowed(
            self.get(row)
                .and_then(|r| r.cells.get(col))
                .map_or("", String::as_str),
        )
    }
}

/// A row's icon edge (logical px) in a list whose icons grow with the text ([`IconRows`],
/// [`TreeRows`]): 16 px at 100% text, grown with the text and never smaller. Hosts load the rows'
/// icons at it.
pub fn icon_px(u: TextUnits) -> i32 {
    u.icon(ICON_PX)
}

/// `Row`s whose icon column grows with the text ([`icon_px`]) once they hold an icon, and is
/// left out while none does; a plain `Vec<Row>` keeps [`ICON_PX`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IconRows {
    pub rows: Vec<Row>,
    /// How many last bytes of each row's name stay whole ([`Rows::keep`]); a row past its end keeps
    /// none.
    pub kept: Vec<usize>,
}

impl From<Vec<Row>> for IconRows {
    fn from(rows: Vec<Row>) -> IconRows {
        IconRows {
            rows,
            kept: Vec::new(),
        }
    }
}

impl std::ops::Deref for IconRows {
    type Target = Vec<Row>;
    fn deref(&self) -> &Vec<Row> {
        &self.rows
    }
}

impl std::ops::DerefMut for IconRows {
    fn deref_mut(&mut self) -> &mut Vec<Row> {
        &mut self.rows
    }
}

impl FromIterator<Row> for IconRows {
    fn from_iter<I: IntoIterator<Item = Row>>(rows: I) -> IconRows {
        rows.into_iter().collect::<Vec<_>>().into()
    }
}

impl Rows for IconRows {
    fn len(&self) -> usize {
        self.rows.len()
    }
    fn icon(&self, row: usize) -> Option<&Canvas> {
        Rows::icon(&self.rows, row)
    }
    fn cell(&self, row: usize, col: usize) -> Cow<'_, str> {
        self.rows.cell(row, col)
    }
    fn keep(&self, row: usize, col: usize) -> usize {
        match col {
            0 => self.kept.get(row).copied().unwrap_or(0),
            _ => 0,
        }
    }
    fn icon_slot(&self, u: TextUnits) -> i32 {
        match self.rows.iter().any(|r| r.icon.is_some()) {
            true => icon_px(u),
            false => 0,
        }
    }
}

/// Rows that form a tree: each row with its branch. The icon column grows with the text
/// ([`icon_px`]) and stays while no row has an icon, so the names line up either way.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TreeRows(pub Vec<(Row, Branch)>);

impl std::ops::Deref for TreeRows {
    type Target = Vec<(Row, Branch)>;
    fn deref(&self) -> &Vec<(Row, Branch)> {
        &self.0
    }
}

impl std::ops::DerefMut for TreeRows {
    fn deref_mut(&mut self) -> &mut Vec<(Row, Branch)> {
        &mut self.0
    }
}

impl FromIterator<(Row, Branch)> for TreeRows {
    fn from_iter<I: IntoIterator<Item = (Row, Branch)>>(rows: I) -> TreeRows {
        TreeRows(rows.into_iter().collect())
    }
}

impl Rows for TreeRows {
    fn len(&self) -> usize {
        self.0.len()
    }
    fn icon(&self, row: usize) -> Option<&Canvas> {
        self.0.get(row).and_then(|(r, _)| r.icon.as_deref())
    }
    fn cell(&self, row: usize, col: usize) -> Cow<'_, str> {
        Cow::Borrowed(
            (self.0.get(row))
                .and_then(|(r, _)| r.cells.get(col))
                .map_or("", String::as_str),
        )
    }
    fn icon_slot(&self, u: TextUnits) -> i32 {
        icon_px(u)
    }
    fn branch(&self, row: usize) -> Option<Branch> {
        self.0.get(row).map(|&(_, b)| b)
    }
}

/// A run of rows under a heading. The header takes a [`GROUP_H`] slot before `first`; a list's groups
/// are sorted by `first`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Group {
    pub title: String,
    pub first: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Slot {
    Header(usize),
    Row(usize),
}

/// The view's state. `C`, `S` and `G` hold the columns, selection and groups: owned by default,
/// borrowed by a host that only lays out, hit-tests or draws through a transient view (resizing
/// and selecting need owned).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListView<R: Rows = Vec<Row>, C = Vec<Column>, S = Selection, G = Vec<Group>> {
    pub columns: C,
    pub rows: R,
    pub selection: S,
    pub top: usize,
    /// Px the columns are scrolled left; read through [`ListView::left_in`], which clamps it.
    pub left: i32,
    /// The sorted column and whether ascending; it gets the arrow.
    pub sort: Option<(usize, bool)>,
    /// Whether the sorted column's body cells sit on the window colour tinted by [`SORT_TINT`].
    pub sort_tint: bool,
    /// Whether the dotted focus rectangle shows (once the keyboard has been used).
    pub focus_ring: bool,
    pub edit: Option<(usize, TextEdit)>,
    /// The row a drag hovers: highlighted like a selected one, never focused.
    pub drop_row: Option<usize>,
    /// A selected row's highlight and focus rectangle run from its name across every column,
    /// rather than round the name alone; a look that boxes its items boxes the row either way.
    pub full_row: bool,
    /// A check box per row; `None` for a plain list.
    pub checks: Option<Vec<bool>>,
    /// The row whose check box the pointer holds: pressed while over it, toggles on release over it.
    pub held_check: Pointer<usize>,
    /// The groups, sorted by `first`; empty for an ungrouped list.
    pub groups: G,
    /// The 2 px sunken border. On by default; Network Connections' list is borderless.
    pub frame: bool,
    /// The scrollbar part the pointer rests on or holds; the host tracks it, `draw` lights it.
    pub bars: Pointer<(Axis, ScrollHit)>,
    /// The header column the pointer rests on or holds (see [`Hit::column`]); the host tracks it.
    pub header: Pointer<usize>,
    /// The row under the pointer ([`ListView::hover`]), lit by a look that boxes its items.
    pub hot: Option<usize>,
    /// The list lacks the focus: the selection greys.
    pub inactive: bool,
    /// The last left press on a row, for [`ListView::activated`].
    pub clicks: DoubleClick<usize>,
    /// The vertical bar's thumb while [`ListView::pointer`] holds it.
    pub thumb: ThumbDrag,
    /// The letters typed on the list in a row, for [`ListView::jump`].
    pub typed: TypeAhead,
    /// The first cells start with a dot, as file types do, which a name typed may leave out.
    pub dotted: bool,
    /// The line the list shows while it has no rows, as a shell view's note
    /// ([`shellview::no_match`](crate::controls::shellview::no_match) for a search that found
    /// nothing).
    pub note: Option<String>,
    /// A column title dragged sideways moves its column; the host applies
    /// [`ListView::drop_header`]'s move.
    pub reorder: bool,
    /// The host sorts on a title click, so the header offers a reader Click.
    pub sorts: bool,
    /// The column title held for a move.
    pub moving: Option<ColumnMove>,
    /// The sorted column and the px [`ListView::fit_titles`] widened it by for its arrow, given
    /// back when the sort moves on.
    pub arrow_room: Option<(usize, i32)>,
    /// The column whose right divider [`ListView::pointer`] drags: its index, the press's x and
    /// its 100% width at the press.
    pub resizing: Option<(usize, i32, i32)>,
    /// The cut cell the pointer rests on ([`ListView::rest_at`]): [`draw`] offers its whole text
    /// as a tip.
    pub tip: Option<CellTip>,
    /// Cut cells tip their whole text; off for a host that tips its rows itself.
    pub cell_tips: bool,
}

/// What the pointer lights in a list: kept from [`ListView::lights`] before an event, for
/// [`ListView::relit`] after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lights {
    pub(crate) hot: Option<usize>,
    pub(crate) header: Lit<usize>,
    pub(crate) bars: Lit<(Axis, ScrollHit)>,
    /// The row and column of the cell whose tip the list offers.
    pub(crate) tip: Option<(usize, usize)>,
}

/// A cell whose column cuts its text short, and where the pointer came to rest on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellTip {
    pub row: usize,
    pub col: usize,
    pub at: (i32, i32),
}

/// A column title held for a move: `live` once the pointer has gone past [`MOVE_PX`], `gap` the
/// edge it drops at ([`ListView::move_gap`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColumnMove {
    pub from: usize,
    pub press_x: i32,
    pub x: i32,
    pub live: bool,
    pub gap: Option<usize>,
}

/// How far a held column title travels sideways before it moves rather than clicks.
pub const MOVE_PX: i32 = 4;

/// Where column `i` sits once column `from` has moved to `to`.
pub fn moved_index(i: usize, from: usize, to: usize) -> usize {
    if i == from {
        to
    } else if from < to && (from + 1..=to).contains(&i) {
        i - 1
    } else if to < from && (to..from).contains(&i) {
        i + 1
    } else {
        i
    }
}

impl<R: Rows + Default> Default for ListView<R> {
    fn default() -> ListView<R> {
        ListView {
            columns: Vec::new(),
            rows: R::default(),
            selection: Selection::default(),
            top: 0,
            left: 0,
            sort: None,
            sort_tint: false,
            focus_ring: false,
            edit: None,
            drop_row: None,
            full_row: false,
            checks: None,
            held_check: Pointer::new(),
            groups: Vec::new(),
            frame: true,
            bars: Pointer::new(),
            header: Pointer::new(),
            hot: None,
            inactive: false,
            clicks: DoubleClick::default(),
            thumb: ThumbDrag::default(),
            typed: TypeAhead::default(),
            dotted: false,
            note: None,
            reorder: false,
            sorts: false,
            moving: None,
            arrow_room: None,
            resizing: None,
            tip: None,
            cell_tips: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Header(usize),
    Divider(usize),
    Row(usize),
    Background,
    Check(usize),
    /// The vertical bar: a page is `rows`; `top_at` maps a thumb grab and pointer y to the row.
    VBar(BarHit),
    /// The horizontal bar: a page is `body.width` px; `left_at` maps a thumb grab and pointer x to the offset.
    HBar(BarHit),
    Nothing,
}

impl Hit {
    pub fn shape(self) -> Shape {
        match self {
            Hit::Divider(_) => Shape::ColResize,
            _ => Shape::Default,
        }
    }

    /// The header column this lands on ([`ListView::header`]): a title, not the divider beside it.
    pub fn column(self) -> Option<usize> {
        match self {
            Hit::Header(i) => Some(i),
            _ => None,
        }
    }

    pub fn bar(self) -> Option<(Axis, ScrollHit)> {
        match self {
            Hit::VBar(b) => Some((Axis::Vertical, b.part()?)),
            Hit::HBar(b) => Some((Axis::Horizontal, b.part()?)),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub frame: Rect,
    pub header: Rect,
    pub body: Rect,
    pub rows: usize,
    pub scrollbar: Option<Rect>,
    pub hscroll: Option<Rect>,
    pub total_w: i32,
    /// The look's shortest scrollbar thumb.
    pub thumb_min: i32,
    /// The look's check box side.
    pub check: i32,
    /// How the rows and group headers grow with the text ([`ControlMetrics::text`]).
    pub text: TextUnits,
}

impl Layout {
    /// A row's height at the text size.
    pub fn row_h(&self) -> i32 {
        self.text.len(ROW_H)
    }

    /// A group header's slot at the text size.
    pub fn group_h(&self) -> i32 {
        self.text.len(GROUP_H)
    }

    /// `col`'s width at the text size.
    pub fn col_w(&self, col: &Column) -> i32 {
        self.text.len(col.width)
    }
}

pub fn layout<R: Rows, C: AsRef<[Column]>, S: Borrow<Selection>, G: AsRef<[Group]>>(
    lv: &ListView<R, C, S, G>,
    r: Rect,
    cm: &ControlMetrics,
) -> Layout {
    let inner = if lv.frame { r.inset(2) } else { r };
    let header = Rect::new(inner.x, inner.y, inner.width, cm.list_header);
    let (full_w, full_h) = (inner.width, inner.height - cm.list_header);
    let u = cm.text;
    let total_w: i32 = lv.columns.as_ref().iter().map(|c| u.len(c.width)).sum();
    let content_h = lv.content_h(u);
    // Reserving one bar can make the other necessary and neither is given back: two rounds converge.
    let (mut vbar, mut hbar) = (false, false);
    for _ in 0..2 {
        let w = full_w - if vbar { cm.scroll } else { 0 };
        let h = full_h - if hbar { cm.scroll } else { 0 };
        hbar |= total_w > w;
        vbar |= content_h > h.max(u.len(ROW_H));
    }
    let body = Rect::new(
        inner.x,
        header.bottom(),
        full_w - if vbar { cm.scroll } else { 0 },
        full_h - if hbar { cm.scroll } else { 0 },
    );
    let rows = lv.visible(lv.top.min(lv.max_top_in(body.height, u)), body.height, u);
    Layout {
        frame: r,
        header,
        body,
        rows,
        scrollbar: vbar.then(|| Rect::new(body.right(), body.y, cm.scroll, body.height)),
        hscroll: hbar.then(|| Rect::new(body.x, body.bottom(), body.width, cm.scroll)),
        total_w,
        thumb_min: cm.thumb_min,
        check: cm.check,
        text: u,
    }
}

/// The bars `vertical` and `horizontal` whose parts light otherwise in `now` than in `was`.
pub(crate) fn relit_bars(
    was: Lit<(Axis, ScrollHit)>,
    now: Lit<(Axis, ScrollHit)>,
    vertical: Option<Rect>,
    horizontal: Option<Rect>,
) -> impl Iterator<Item = Rect> {
    let relit = move |axis| axis_lit(was, axis) != axis_lit(now, axis);
    let v = vertical.filter(|_| relit(Axis::Vertical));
    v.into_iter()
        .chain(horizontal.filter(|_| relit(Axis::Horizontal)))
}

/// A row's check box, centred down a row taller than 17 px.
fn check_box(lay: &Layout, at: i32) -> Rect {
    let grew = lay.check - lay.text.within(lay.check);
    Rect::new(
        lay.frame.x + lay.text.len(CHECK_X),
        lay.body.y + at + CHECK_Y + (lay.row_h() - ROW_H) / 2 - grew / 2,
        lay.check,
        lay.check,
    )
}

/// How tall a slot is at the text size `u`: [`GROUP_H`] for a header, [`ROW_H`] for a row.
fn slot_h(slot: Slot, u: TextUnits) -> i32 {
    u.len(match slot {
        Slot::Header(_) => GROUP_H,
        Slot::Row(_) => ROW_H,
    })
}

impl<R: Rows, C: AsRef<[Column]>, S: Borrow<Selection>, G: AsRef<[Group]>> ListView<R, C, S, G> {
    /// The rows' and group headers' height at the text size `u`, px.
    pub fn content_h(&self, u: TextUnits) -> i32 {
        if self.groups.as_ref().is_empty() {
            self.rows.len() as i32 * u.len(ROW_H)
        } else {
            self.slots_from(0).map(|sl| slot_h(sl, u)).sum()
        }
    }

    /// The slots from row `from` to the last, in drawing order; a group's header precedes its first row.
    fn slots_from(&self, from: usize) -> impl Iterator<Item = Slot> + '_ {
        let mut g = self.groups.as_ref().partition_point(|g| g.first < from);
        (from..self.rows.len()).flat_map(move |i| {
            let head = self
                .groups
                .as_ref()
                .get(g)
                .is_some_and(|x| x.first == i)
                .then_some(Slot::Header(g));
            while self.groups.as_ref().get(g).is_some_and(|x| x.first <= i) {
                g += 1;
            }
            head.into_iter().chain(std::iter::once(Slot::Row(i)))
        })
    }

    /// The same slots with their y offset (px) from the first one's top.
    fn slots_at(&self, from: usize, u: TextUnits) -> impl Iterator<Item = (Slot, i32)> + '_ {
        let mut y = 0;
        self.slots_from(from).map(move |s| {
            let at = y;
            y += slot_h(s, u);
            (s, at)
        })
    }

    /// How many slot positions `height` px hold from row `from`: the slots, then empty [`ROW_H`] positions
    /// once they run out.
    fn visible(&self, from: usize, height: i32, u: TextUnits) -> usize {
        let mut slots = self.slots_from(from);
        let (mut y, mut n) = (0, 0);
        loop {
            let h = slot_h(slots.next().unwrap_or(Slot::Row(0)), u);
            if y + h > height {
                return n.max(1);
            }
            y += h;
            n += 1;
        }
    }

    /// How many slots the list lays out: its rows plus one per group header.
    pub fn slots(&self) -> usize {
        self.rows.len()
            + self
                .groups
                .as_ref()
                .iter()
                .filter(|g| g.first < self.rows.len())
                .count()
    }

    /// How many slots lie above the first row drawn in `lay`: rows plus headers of groups starting
    /// before it. The vertical bar counts slots.
    pub fn top_slot(&self, lay: &Layout) -> usize {
        let top = self.top_in(lay);
        top + self
            .groups
            .as_ref()
            .iter()
            .filter(|g| g.first < top)
            .count()
    }

    /// Where `row` sits in the body (px, negative above its top). A group starting at `top` heads
    /// the body, so rows above it don't count its header.
    fn slot_y(&self, row: usize, lay: &Layout) -> i32 {
        let (row_h, group_h, groups) = (lay.row_h(), lay.group_h(), self.groups.as_ref());
        let row_at =
            |r: usize| r as i32 * row_h + groups.partition_point(|g| g.first <= r) as i32 * group_h;
        let top = self.top_in(lay);
        let top_at =
            top as i32 * row_h + groups.partition_point(|g| g.first < top) as i32 * group_h;
        row_at(row) - top_at
    }

    /// Every row's [`row_rect`](Self::row_rect) and every group header's rect across the body, in
    /// one pass.
    pub fn slot_rects(&self, lay: &Layout) -> (Vec<Rect>, Vec<Rect>) {
        let top = self.top_in(lay);
        let (mut rows, mut heads) = (Vec::with_capacity(self.rows.len()), Vec::new());
        let (mut base, mut head) = (0, None);
        for (slot, y) in self.slots_at(0, lay.text) {
            match slot {
                Slot::Header(_) => {
                    heads.push(y);
                    head = Some(y);
                }
                Slot::Row(i) => {
                    if i == top {
                        base = head.unwrap_or(y);
                    }
                    head = None;
                    rows.push(y);
                }
            }
        }
        let place = |ys: Vec<i32>, h: i32| -> Vec<Rect> {
            (ys.into_iter())
                .map(|y| Rect::new(lay.body.x, lay.body.y + y - base, lay.body.width, h))
                .collect()
        };
        (place(rows, lay.row_h()), place(heads, lay.group_h()))
    }

    /// The largest `top` that still fills the body.
    pub(crate) fn max_top(&self, lay: &Layout) -> usize {
        self.max_top_in(lay.body.height, lay.text)
    }

    /// The largest `top` that still fills a body `height` px tall.
    fn max_top_in(&self, height: i32, u: TextUnits) -> usize {
        if self.groups.as_ref().is_empty() {
            return self.rows.len().saturating_sub(self.visible(0, height, u));
        }
        (0..self.rows.len())
            .rev()
            .take_while(|&r| {
                let h: i32 = self.slots_from(r).map(|sl| slot_h(sl, u)).sum();
                h <= height
            })
            .last()
            .unwrap_or(self.rows.len().saturating_sub(1))
    }

    pub fn follow(&mut self, lay: &Layout) {
        if let Some(i) = self.selection.borrow().focus {
            self.show(i, lay);
        }
    }

    /// Scroll row `i` into view without picking it, for a reader's ScrollIntoView, and a branch
    /// row's expander in sideways, where a reader's Expand or Collapse clicks. True when it moved.
    pub fn reveal(&mut self, i: usize, lay: &Layout) -> bool {
        let (top, left) = (self.top_in(lay), self.left_in(lay));
        if i < self.rows.len() {
            self.show(i, lay);
        }
        if let Some((from, to)) = self.expander_span(i, lay) {
            let want = left.min(from).max(to - lay.body.width);
            self.left = scrollbar::held(want, lay.body.width, lay.total_w);
            self.columns_moved(left);
        }
        self.top_in(lay) != top || self.left_in(lay) != left
    }

    fn show(&mut self, i: usize, lay: &Layout) {
        let top = self.top_in(lay);
        if i < top {
            self.top = i;
            self.rows_moved();
            return;
        }
        // Walk up from the focused row adding each row and its header until one no longer fits; the row
        // below it is the new top. The focused row always shows.
        let mut g = self.groups.as_ref().partition_point(|g| g.first <= i);
        let (mut t, mut used) = (i, 0);
        loop {
            let head = g > 0 && self.groups.as_ref()[g - 1].first == t;
            while g > 0 && self.groups.as_ref()[g - 1].first >= t {
                g -= 1;
            }
            let need = lay.row_h() + if head { lay.group_h() } else { 0 };
            if t < i && used + need > lay.body.height {
                t += 1;
                break;
            }
            used += need;
            if t == top {
                break;
            }
            t -= 1;
        }
        if t != top {
            self.rows_moved();
        }
        self.top = t;
    }

    /// The rows moved under the pointer: none is hot until it moves again.
    fn rows_moved(&mut self) {
        self.hot = None;
        self.tip = None;
    }

    /// The pointer moved to (`x`, `y`): the row under it turns hot. True when a boxing look's drawing changed.
    pub fn hover(&mut self, lay: &Layout, x: i32, y: i32) -> bool {
        let hot = match self.hit(lay, x, y) {
            Hit::Row(i) => Some(i),
            _ => None,
        };
        std::mem::replace(&mut self.hot, hot) != hot
    }

    /// The pointer left the rows: none is hot. True when one was.
    pub fn unhover(&mut self) -> bool {
        self.hot.take().is_some()
    }

    pub fn lights(&self) -> Lights {
        Lights {
            hot: self.hot,
            header: self.header.lit(),
            bars: self.bars.lit(),
            tip: self.tip.map(|t| (t.row, t.col)),
        }
    }

    /// The rects, logical px, that draw otherwise since the list was lit as `was`: the rows,
    /// titles and bars the pointer left and those it entered. All else about the list, its scroll
    /// too, has to be as it was then.
    pub fn relit(&self, lay: &Layout, was: Lights) -> Vec<Rect> {
        let now = self.lights();
        let mut rects = Vec::new();
        let tips = |l: Lights| l.tip.map(|(row, _)| row);
        let rows = [
            (was.hot != now.hot).then_some([was.hot, now.hot]),
            // A tip draws nothing here, but the draw of its row is what offers it.
            (was.tip != now.tip).then_some([tips(was), tips(now)]),
        ];
        for row in rows.into_iter().flatten().flatten().flatten() {
            let r = self.row_rect(lay, row);
            // An item's box ends on the first px of the next row.
            let boxed = Rect::new(r.x, r.y, r.width, r.height + 1);
            rects.push(boxed.intersect(&lay.body));
        }
        if was.header != now.header {
            let mut x = lay.header.x - self.left_in(lay);
            for (i, col) in self.columns.as_ref().iter().enumerate() {
                let w = lay.col_w(col);
                if [was.header, now.header].iter().flatten().any(|l| l.0 == i) {
                    let title = Rect::new(x, lay.header.y, w, lay.header.height);
                    rects.push(title.intersect(&lay.header));
                }
                x += w;
            }
        }
        rects.extend(relit_bars(was.bars, now.bars, lay.scrollbar, lay.hscroll));
        rects.retain(|r| !r.is_empty());
        rects
    }

    /// The pointer moved to (`x`, `y`): a cell there that its column cuts short offers its whole
    /// text as a tip from the next [`draw`]. True when the offered cell changed.
    pub fn rest_at(&mut self, lay: &Layout, x: i32, y: i32, text: &TextRenderer, px: u32) -> bool {
        let on = match self.cell_tips {
            true => self.cut_cell_at(lay, x, y, text, px),
            false => None,
        };
        let was = self.tip.map(|t| (t.row, t.col));
        if on == was {
            return false;
        }
        self.tip = on.map(|(row, col)| CellTip {
            row,
            col,
            at: (x, y),
        });
        true
    }

    /// The whole text of the cell at (`x`, `y`) when its column cuts it short as [`draw`] shows it.
    pub fn cell_tip(
        &self,
        lay: &Layout,
        x: i32,
        y: i32,
        text: &TextRenderer,
        px: u32,
    ) -> Option<String> {
        let (row, col) = self.cut_cell_at(lay, x, y, text, px)?;
        Some(self.rows.cell(row, col).into_owned())
    }

    /// The row and column of the text cell at (`x`, `y`), if its column cuts it short.
    fn cut_cell_at(
        &self,
        lay: &Layout,
        x: i32,
        y: i32,
        text: &TextRenderer,
        px: u32,
    ) -> Option<(usize, usize)> {
        let Hit::Row(row) = self.hit(lay, x, y) else {
            return None;
        };
        let mut right = lay.body.x - self.left_in(lay);
        let cols = self.columns.as_ref();
        let col = cols.iter().position(|c| {
            right += lay.col_w(c);
            x < right
        })?;
        let cut = match col {
            0 => {
                !matches!(&self.edit, Some((e, _)) if *e == row)
                    && self.name_cut(lay, row, text, px)
            }
            _ if self.rows.bar(row, col).is_some() => false,
            _ => {
                let cell = self.rows.cell(row, col);
                let room = lay.col_w(&cols[col]) - 2 * CELL_X;
                self.cut_cell(&cell, (row, col), room.max(0), text, px).text != cell
            }
        };
        cut.then_some((row, col))
    }

    /// What (`x`, `y`) lands on. A divider wins over the header buttons it borders, inside the header strip only.
    pub fn hit(&self, lay: &Layout, x: i32, y: i32) -> Hit {
        if lay.header.contains(x, y) {
            let mut cx = lay.header.x - self.left_in(lay);
            for (i, col) in self.columns.as_ref().iter().enumerate() {
                let edge = cx + lay.col_w(col);
                if (x - edge).abs() <= DIVIDER_GRAB {
                    return Hit::Divider(i);
                }
                if x < edge {
                    return Hit::Header(i);
                }
                cx = edge;
            }
            return Hit::Nothing;
        }
        if let Some(sb) = lay.scrollbar.filter(|sb| sb.contains(x, y)) {
            let p = scrollbar_parts(
                sb,
                1,
                self.top_slot(lay),
                lay.rows,
                self.slots(),
                false,
                lay.thumb_min,
            );
            return Hit::VBar(bar_hit(&p, x, y, false));
        }
        if let Some(hb) = lay.hscroll.filter(|hb| hb.contains(x, y)) {
            return Hit::HBar(bar_hit(&self.hparts(lay, hb), x, y, true));
        }
        if lay.body.contains(x, y) {
            let dy = y - lay.body.y;
            for (slot, at) in self.slots_at(self.top_in(lay), lay.text).take(lay.rows) {
                if dy >= at + slot_h(slot, lay.text) {
                    continue;
                }
                let Slot::Row(i) = slot else {
                    return Hit::Background;
                };
                if self.checks.is_some() && check_box(lay, at).contains(x, y) {
                    return Hit::Check(i);
                }
                return Hit::Row(i);
            }
            return Hit::Background;
        }
        Hit::Nothing
    }

    /// Row `row`'s branch as drawn: a list with check boxes draws no tree.
    fn tree(&self, row: usize) -> Option<Branch> {
        self.rows.branch(row).filter(|_| self.checks.is_none())
    }

    /// The row whose expander (x, y) lands on, if any.
    pub fn expander_at(&self, lay: &Layout, x: i32, y: i32) -> Option<usize> {
        let Hit::Row(i) = self.hit(lay, x, y) else {
            return None;
        };
        let (from, to) = self.expander_span(i, lay)?;
        let dx = x - (lay.body.x - self.left_in(lay));
        (dx >= from && dx < to).then_some(i)
    }

    /// The columns right of the first column's left edge row `row`'s expander takes, cut at that
    /// column's right edge; None for a leaf, or when the column is too narrow to show any of it.
    fn expander_span(&self, row: usize, lay: &Layout) -> Option<(i32, i32)> {
        let (ex, ew) = self
            .tree(row)
            .filter(|b| b.open.is_some())?
            .expander(lay.text);
        let cw = self.columns.as_ref().first().map_or(0, |c| lay.col_w(c));
        let to = (ex + ew).min(cw);
        (to > ex).then_some((ex, to))
    }

    /// Right (`open` true) or Left on `row`: Right opens a closed branch, else goes to its first
    /// child; Left closes an open branch, else goes to the parent (the nearest row above with a
    /// smaller depth). None when nothing applies.
    pub fn tree_step(&self, row: usize, open: bool) -> Option<TreeStep> {
        let b = self.tree(row)?;
        match (open, b.open) {
            (true, Some(false)) | (false, Some(true)) => Some(TreeStep::Toggle(row)),
            (true, Some(true)) => self
                .tree(row + 1)
                .filter(|c| c.depth > b.depth)
                .map(|_| TreeStep::Select(row + 1)),
            (true, None) => None,
            (false, _) => (0..row)
                .rev()
                .find(|&r| self.tree(r).is_some_and(|p| p.depth < b.depth))
                .map(TreeStep::Select),
        }
    }

    /// Row `row`'s name as `draw` shows it, at 1x: the ink cut by the Name column, 2 px of highlight
    /// either side, never past the column's right edge.
    pub fn name_rect(&self, lay: &Layout, row: usize, text: &TextRenderer, px: u32) -> Rect {
        let y = lay.body.y + self.slot_y(row, lay);
        let (tx, room) = self.name_room(lay, row);
        let name = self.rows.cell(row, 0);
        let shown = self.cut_name(&name, row, room.max(0), text, px);
        let right =
            (tx + text.pinned(shown.lang).measure(&shown.text, false, px) + 2).min(tx + room + 2);
        Rect::new(tx - 2, y, (right - tx + 2).max(0), lay.row_h())
    }

    /// Whether the Name column cuts row `row`'s name short.
    pub fn name_cut(&self, lay: &Layout, row: usize, text: &TextRenderer, px: u32) -> bool {
        let name = self.rows.cell(row, 0);
        self.cut_name(&name, row, self.name_room(lay, row).1.max(0), text, px)
            .text
            != name
    }

    /// Row `row`'s first-column `name` fitted to `room` as `draw` shows it.
    fn cut_name<'t>(
        &self,
        name: &'t str,
        row: usize,
        room: i32,
        text: &TextRenderer,
        px: u32,
    ) -> Cut<'t> {
        match self.rows.file_names() {
            true => text.ellipsize_name(name, room, false, px),
            false => self.cut_cell(name, (row, 0), room, text, px),
        }
    }

    /// Cell `col` of row `row`, no file name, fitted to `room` as `draw` shows it.
    fn cut_cell<'t>(
        &self,
        cell: &'t str,
        (row, col): (usize, usize),
        room: i32,
        text: &TextRenderer,
        px: u32,
    ) -> Cut<'t> {
        text.ellipsize_keeping(cell, self.rows.keep(row, col), room, false, px)
    }

    /// Row `row`'s name's left edge and the px the Name column leaves it, at 1x.
    fn name_room(&self, lay: &Layout, row: usize) -> (i32, i32) {
        let cx = lay.body.x - self.left_in(lay);
        let cw = self.columns.as_ref().first().map_or(0, |c| lay.col_w(c));
        let tx = match &self.checks {
            Some(_) => check_box(lay, 0).right() + lay.text.len(CHECK_TEXT_GAP),
            None => {
                cx + name_x(self.rows.icon_slot(lay.text)) + tree_shift(self.tree(row), lay.text)
            }
        };
        (tx, cx + cw - tx - 2)
    }

    /// The rename box over `row`'s name cell, border included, sized to its text.
    pub fn edit_rect(&self, lay: &Layout, row: usize, text: &TextRenderer, px: u32) -> Rect {
        let shown = match &self.edit {
            Some((i, ed)) if *i == row => ed.text(),
            _ => &self.rows.cell(row, 0),
        };
        let y = lay.body.y + self.slot_y(row, lay);
        let tx = lay.body.x - self.left_in(lay)
            + name_x(self.rows.icon_slot(lay.text))
            + tree_shift(self.tree(row), lay.text);
        let w = text.measure(shown, false, px);
        Rect::new(tx - EDIT_BACK, y, w + EDIT_PAD_L + EDIT_PAD_R, lay.row_h())
    }

    /// [`ListView::edit_rect`] grown as [`rename_box`] grows it: the box a press lands in.
    pub fn edit_box(&self, lay: &Layout, row: usize, text: &TextRenderer, px: u32) -> Rect {
        let r = self.edit_rect(lay, row, text, px);
        match &self.edit {
            Some((i, ed)) if *i == row => rename_box(text, ed.text(), r, px, 1, 1).0,
            _ => r,
        }
    }

    /// The byte of the rename text under `(x, y)` while `row`'s box is open and holds the point.
    pub fn edit_index_at(
        &self,
        lay: &Layout,
        row: usize,
        (x, y): (i32, i32),
        text: &TextRenderer,
        px: u32,
    ) -> Option<usize> {
        let (_, ed) = self.edit.as_ref().filter(|(i, _)| *i == row)?;
        let r = self.edit_box(lay, row, text, px);
        r.contains(x, y)
            .then(|| crate::textedit::index_at(text, ed.text(), x - r.x - EDIT_PAD_L, px))
    }

    /// The top row a thumb grabbed `grab` px below its top scrolls to when the pointer is at `y`, at
    /// most `max_top`. The bar counts slots, so a header's slot stands for its group's first row.
    pub fn top_at(&self, lay: &Layout, y: i32, grab: i32) -> usize {
        let Some(sb) = lay.scrollbar else {
            return self.top_in(lay);
        };
        let p = scrollbar_parts(
            sb,
            1,
            self.top_slot(lay),
            lay.rows,
            self.slots(),
            false,
            lay.thumb_min,
        );
        let slot = scrollbar_pos_at(&p, y - grab, lay.rows, self.slots(), false);
        let row = match self.slots_from(0).nth(slot) {
            Some(Slot::Header(g)) => self.groups.as_ref()[g].first,
            Some(Slot::Row(i)) => i,
            None => self.rows.len(),
        };
        row.min(self.max_top(lay))
    }

    pub fn scroll(&mut self, by: i64, lay: &Layout) -> bool {
        let (from, max) = (self.top_in(lay), self.max_top(lay));
        let top = (from as i64 + by).clamp(0, max as i64) as usize;
        let changed = top != from;
        self.top = top;
        if changed {
            self.rows_moved();
        }
        changed
    }

    pub fn hscroll(&mut self, by: i32, lay: &Layout) -> bool {
        let from = self.left_in(lay);
        self.left = scrollbar::held(from + by, lay.body.width, lay.total_w);
        self.columns_moved(from)
    }

    /// `left` may have moved from `from`: the columns slid under the pointer and the cut cell
    /// it rested on is gone. True when it moved.
    fn columns_moved(&mut self, from: i32) -> bool {
        let moved = self.left != from;
        if moved {
            self.tip = None;
        }
        moved
    }

    /// Holds `top` at or above row `last`, for a host whose rows shrank under it.
    pub fn clamp_top(&mut self, last: usize) {
        if self.top > last {
            self.top = last;
            self.rows_moved();
        }
    }

    /// `top` held to the last row that still fills the body, so a list that grew after a scroll
    /// draws from an earlier row rather than leaving rows above out of reach.
    pub fn top_in(&self, lay: &Layout) -> usize {
        self.top.min(self.max_top(lay))
    }

    /// `left` held to what overflows the body, so after a narrowing the last column's end stays at the body's.
    pub fn left_in(&self, lay: &Layout) -> i32 {
        scrollbar::held(self.left, lay.body.width, lay.total_w)
    }

    fn hparts(&self, lay: &Layout, hb: Rect) -> ScrollParts {
        scrollbar::hparts(
            hb,
            self.left_in(lay),
            lay.body.width,
            lay.total_w,
            lay.thumb_min,
        )
    }

    /// The offset a horizontal thumb grabbed `grab` px right of its left edge scrolls to at pointer `x`.
    pub fn left_at(&self, lay: &Layout, x: i32, grab: i32) -> i32 {
        match lay.hscroll {
            Some(hb) => {
                let p = self.hparts(lay, hb);
                scrollbar::left_at(&p, x, grab, lay.body.width, lay.total_w)
            }
            None => self.left_in(lay),
        }
    }

    /// Row `row` across the body, at its place under the current scroll.
    pub fn row_rect(&self, lay: &Layout, row: usize) -> Rect {
        let y = lay.body.y + self.slot_y(row, lay);
        Rect::new(lay.body.x, y, lay.body.width, lay.row_h())
    }

    /// Row `row`'s check box in control space: [`CHECK_X`] from the frame edge, [`CHECK_Y`] below the row top.
    pub fn check_rect(&self, lay: &Layout, row: usize) -> Rect {
        check_box(lay, self.slot_y(row, lay))
    }

    /// Flip row `row`'s check state; `false` with no check column, a greyed row or `row` out of
    /// range.
    pub fn toggle(&mut self, row: usize) -> bool {
        if self.rows.greyed(row) {
            return false;
        }
        let Some(checks) = self.checks.as_mut() else {
            return false;
        };
        let Some(c) = checks.get_mut(row) else {
            return false;
        };
        *c = !*c;
        true
    }

    /// A left press `at` on `hit`: the row it activates (Enter's twin) when it is the second press on that row within
    /// the double-click time and distance. Every left press goes through it, so one elsewhere breaks the pair.
    pub fn activated(&mut self, hit: Hit, at: Click) -> Option<usize> {
        match hit {
            Hit::Row(i) => self.clicks.press(i, at).then_some(i),
            _ => {
                self.clicks.reset();
                None
            }
        }
    }

    /// A press on `hit`: a row's check box is held, drawn pressed, until the release ([`ListView::release_check`]).
    /// True when what draws changed.
    pub fn press_check(&mut self, hit: Hit) -> bool {
        self.held_check.press(Self::check_of(hit), false)
    }

    /// The pointer moved over `hit` with a box held: pressed only while over it. True when what draws changed.
    pub fn motion_check(&mut self, hit: Hit) -> bool {
        self.held_check.holding() && self.held_check.motion(Self::check_of(hit))
    }

    /// The pointer let go over `hit`: the held box toggles if the release lands on it. Returns the toggled row.
    pub fn release_check(&mut self, hit: Hit) -> Option<usize> {
        self.motion_check(hit);
        let row = self.held_check.release();
        self.held_check.clear();
        row.filter(|&i| self.toggle(i))
    }

    fn check_of(hit: Hit) -> Option<usize> {
        match hit {
            Hit::Check(i) => Some(i),
            _ => None,
        }
    }
}

impl<R: Rows, C: AsRef<[Column]>, S: Borrow<Selection>, G: AsRef<[Group]>> ListView<R, C, S, G> {
    /// Holds column `i` (never the first) for a move; the host still presses
    /// [`ListView::header`] for the click.
    pub fn press_header(&mut self, i: usize, x: i32) {
        let movable = self.reorder && i > 0 && i < self.columns.as_ref().len();
        self.moving = movable.then_some(ColumnMove {
            from: i,
            press_x: x,
            x,
            live: false,
            gap: None,
        });
    }

    /// Past [`MOVE_PX`] the held title follows the pointer and loses its click. True when what
    /// draws changed.
    pub fn drag_header(&mut self, lay: &Layout, x: i32) -> bool {
        let Some(mut m) = self.moving else {
            return false;
        };
        let before = m;
        m.x = x;
        if !m.live && (x - m.press_x).abs() > MOVE_PX {
            m.live = true;
            self.header.clear();
        }
        m.gap = self.gap_for(lay, m);
        self.moving = Some(m);
        m.live && m != before
    }

    /// The column edge, `1..=n`, a held title drops at; `None` before it goes live or where the
    /// drop leaves it in place.
    pub fn move_gap(&self, lay: &Layout) -> Option<usize> {
        self.gap_for(lay, self.moving?)
    }

    fn gap_for(&self, lay: &Layout, m: ColumnMove) -> Option<usize> {
        if !m.live || lay.header.width <= 0 {
            return None;
        }
        let x = m.x.clamp(lay.header.x, lay.header.right() - 1);
        let mut edge = lay.header.x - self.left_in(lay);
        let mut best = (i32::MAX, 0);
        for (k, col) in self.columns.as_ref().iter().enumerate() {
            edge += lay.col_w(col);
            if (x - edge).abs() < best.0 {
                best = ((x - edge).abs(), k + 1);
            }
        }
        let gap = best.1;
        (gap != m.from && gap != m.from + 1).then_some(gap)
    }

    /// Ends a move: `(from, to)`, `to` the column's new index, for the host to apply.
    pub fn drop_header(&mut self) -> Option<(usize, usize)> {
        let m = self.moving.take()?;
        let gap = m.gap.filter(|_| m.live)?;
        Some((m.from, if gap > m.from { gap - 1 } else { gap }))
    }

    /// Drops a held title where it was, its click too. True when one was held.
    pub fn cancel_move(&mut self) -> bool {
        let held = self.moving.take().is_some();
        if held {
            self.header.clear();
        }
        held
    }
}

impl<R: Rows> ListView<R> {
    pub fn select(&mut self, i: Option<usize>, lay: &Layout) {
        self.selection.set_only(i.filter(|&i| i < self.rows.len()));
        self.follow(lay);
    }

    /// A letter typed on the list: selects the row [`TypeAhead::find_in`] picks by its first cell.
    /// True when the selection moved.
    pub fn jump(&mut self, ch: char, lay: &Layout) -> bool {
        let names = (0..self.rows.len()).map(|i| self.rows.cell(i, 0));
        let found = match self.dotted {
            true => self.typed.find_dotted_in(names, &self.selection, ch),
            false => self.typed.find_in(names, &self.selection, ch),
        };
        let Some(i) = found else {
            return false;
        };
        let before = self.selection.clone();
        self.focus_ring = true;
        self.select(Some(i), lay);
        self.selection != before
    }

    /// Set column `i` to `width` 100% px, held to [`MIN_COL_W`].
    pub fn resize_column(&mut self, i: usize, width: i32) {
        if let Some(col) = self.columns.get_mut(i) {
            col.width = width.max(MIN_COL_W);
        }
        self.arrow_room = self.arrow_room.filter(|&(j, _)| j != i);
    }

    /// Move column `from` to index `to`, the sort following its column ([`moved_index`]).
    pub fn move_column(&mut self, from: usize, to: usize) {
        let n = self.columns.len();
        if from >= n || to >= n {
            return;
        }
        let col = self.columns.remove(from);
        self.columns.insert(to, col);
        self.sort = self.sort.map(|(i, asc)| (moved_index(i, from, to), asc));
        self.arrow_room = (self.arrow_room).map(|(i, r)| (moved_index(i, from, to), r));
    }

    /// Give column `i` what the other columns, grown by `u`, leave of `width` px: the longest
    /// 100% width that still fits, so the columns fill `width` without overflowing it.
    pub fn fill_column(&mut self, i: usize, width: i32, u: TextUnits) {
        let others: i32 = (self.columns.iter().enumerate())
            .filter(|&(k, _)| k != i)
            .map(|(_, c)| u.len(c.width))
            .sum();
        self.resize_column(i, u.within(width - others));
    }

    /// Widens each column to the width its title takes in `text` at `px` in `p`'s header items,
    /// the sorted one's with its arrow, so a wider face keeps whole titles; a column the sort
    /// left gives its arrow room back ([`ListView::arrow_room`]). Columns grown by `u`; a host
    /// calls it before [`Self::fill_column`].
    pub fn fit_titles(&mut self, text: &TextRenderer, p: &Paint, px: u32, u: TextUnits) {
        let sorted = self.sort.map(|(i, _)| i);
        let mut room = 0;
        match self.arrow_room.take() {
            Some((j, r)) if sorted == Some(j) => room = r,
            Some((j, r)) => {
                if let Some(col) = self.columns.get_mut(j) {
                    col.width -= r;
                }
            }
            None => {}
        }
        for (i, col) in self.columns.iter_mut().enumerate() {
            col.width = col
                .width
                .max(title_width(&col.header_text(), text, p, px, u));
            if sorted == Some(i) {
                let with = col.width.max(sorted_title_width(col, text, p, px, u));
                room += with - col.width;
                col.width = with;
            }
        }
        self.arrow_room = sorted.filter(|_| room > 0).map(|i| (i, room));
    }

    /// Size Column to Fit on column `i` ([`fit_width`]). True when its width changed.
    pub fn fit_column(
        &mut self,
        i: usize,
        text: &TextRenderer,
        p: &Paint,
        px: u32,
        u: TextUnits,
    ) -> bool {
        let sorted = self.sort.is_some_and(|(s, _)| s == i);
        let Some(col) = self.columns.get(i) else {
            return false;
        };
        let width = fit_width(&self.rows, i, col, sorted, text, p, px, u);
        let col = &mut self.columns[i];
        std::mem::replace(&mut col.width, width) != width
    }

    /// Widens column `i` of a list without check boxes to its widest cell in `text` at `px`, up
    /// to `max` 100% px, so its rows show whole where the list has the room. Columns grown by
    /// `u`; a host calls it before [`Self::fill_column`] fills another column.
    pub fn fit_cells(&mut self, i: usize, text: &TextRenderer, px: u32, u: TextUnits, max: i32) {
        let need = cells_width(&self.rows, i, text, px, u);
        if let Some(col) = self.columns.get_mut(i) {
            col.width = col.width.max(need.min(max));
        }
    }

    /// [`Self::fill_column`] to what a list laid out in `rect` keeps beside its vertical bar,
    /// so a list that scrolls grows no horizontal bar.
    pub fn fill_beside_bar(&mut self, i: usize, rect: Rect, cm: &ControlMetrics) {
        let inner = if self.frame { rect.inset(2) } else { rect };
        self.fill_column(i, inner.width - cm.scroll, cm.text);
    }

    /// Move the focus by `step` rows (Home/End with a big step) and let `mods` decide the selection; shows the focus ring.
    /// With nothing selected, a plain Up or Down selects a focus the list placed.
    pub fn step(&mut self, step: i64, lay: &Layout, mods: Mods) -> bool {
        let sel = &self.selection;
        let plain = !mods.shift && !mods.ctrl;
        let stay = plain && step.abs() == 1 && sel.placed && sel.set.is_empty();
        let placed = sel.focus.filter(|&f| stay && f < self.rows.len());
        let Some(to) = placed.or_else(|| step_index(sel.focus, step, self.rows.len())) else {
            return false;
        };
        let before = (self.selection.clone(), self.focus_ring);
        self.selection.move_focus(to, mods);
        self.focus_ring = true;
        self.follow(lay);
        (self.selection.clone(), self.focus_ring) != before
    }
}

/// The 100% width that shows a header's unsorted `title` whole in `text` at `px` in `p`'s
/// header items, columns grown by `u`.
pub fn title_width(title: &str, text: &TextRenderer, p: &Paint, px: u32, u: TextUnits) -> i32 {
    let probe = Rect::new(0, 0, 1000, HEADER_H);
    let p1 = Paint { s: 1, ..*p };
    let item = header_widgets::item_title_rect(&p1, probe, Interaction::Idle, false);
    let inset = probe.width - item.width + 2 * HEADER_TEXT_X;
    u.design(text.measure(title, false, px) + inset)
}

/// [`title_width`] for `col`'s title while its column is sorted, with room for the arrow where
/// it sits beside the title.
pub fn sorted_title_width(
    col: &Column,
    text: &TextRenderer,
    p: &Paint,
    px: u32,
    u: TextUnits,
) -> i32 {
    let probe = Rect::new(0, 0, 1000, HEADER_H);
    let p1 = Paint { s: 1, ..*p };
    let item = header_widgets::item_title_rect(&p1, probe, Interaction::Idle, true);
    let beside = !p.look.controls_at_100().header_arrow_over;
    let (room, _) = title_room(&p1, col, item, beside);
    u.design(text.measure(&col.header_text(), false, px) + probe.width - room.width)
}

/// The 100% width that shows `cell` whole in any column but the first, in `text` at `px`,
/// columns grown by `u`.
pub fn cell_width(cell: &str, text: &TextRenderer, px: u32, u: TextUnits) -> i32 {
    u.design(text.measure(cell, false, px) + 2 * CELL_X)
}

/// The 100% width that shows every cell of column `i` of `rows` (a list without check boxes)
/// whole in `text` at `px`, columns grown by `u`.
pub fn cells_width<R: Rows>(rows: &R, i: usize, text: &TextRenderer, px: u32, u: TextUnits) -> i32 {
    let inset = if i == 0 {
        name_x(rows.icon_slot(u)) + 2
    } else {
        2 * CELL_X
    };
    let widest = (0..rows.len())
        .map(|row| {
            let shift = if i == 0 {
                tree_shift(rows.branch(row), u)
            } else {
                0
            };
            text.measure(&rows.cell(row, i), false, px) + shift
        })
        .max()
        .unwrap_or(0);
    u.design(widest + inset)
}

/// The 100% width that shows column `i`'s title `col` (with the arrow while `sorted`) and every
/// cell of `rows` whole, at least [`MIN_COL_W`], narrower or wider than it was: Size Column to Fit.
#[allow(clippy::too_many_arguments)]
pub fn fit_width<R: Rows>(
    rows: &R,
    i: usize,
    col: &Column,
    sorted: bool,
    text: &TextRenderer,
    p: &Paint,
    px: u32,
    u: TextUnits,
) -> i32 {
    let title = if sorted {
        sorted_title_width(col, text, p, px, u)
    } else {
        title_width(&col.header_text(), text, p, px, u)
    };
    cells_width(rows, i, text, px, u).max(title).max(MIN_COL_W)
}

/// The header strip, clipped to itself so a scrolled column does not spill over the frame; a
/// moving title draws pressed in place, with its ghost and drop mark.
fn draw_header<R: Rows, C: AsRef<[Column]>, S: Borrow<Selection>, G: AsRef<[Group]>>(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    lv: &ListView<R, C, S, G>,
    lay: &Layout,
    header: Rect,
    px: u32,
) {
    let s = p.s;
    let left = lv.left_in(lay);
    header_widgets::draw_strip(c, p, header);
    let live = lv.moving.filter(|m| m.live);
    let mut held = None;
    let mut edges = Vec::with_capacity(lv.columns.as_ref().len() + 1);
    let mut cx = header.x - left * s;
    for (ci, col) in lv.columns.as_ref().iter().enumerate() {
        edges.push(cx);
        let r = Rect::new(cx, header.y, lay.col_w(col) * s, header.height);
        cx += lay.col_w(col) * s;
        let lifted = live.is_some_and(|m| m.from == ci);
        if lifted {
            held = Some((ci, col, r));
        }
        if r.right() <= header.x || r.x >= header.right() {
            continue;
        }
        let ptr = if lifted {
            Interaction::Pressed
        } else {
            lv.header.of(ci)
        };
        draw_title(c, text, p, lv, (ci, col), r, ptr, px);
    }
    edges.push(cx);
    let Some(m) = live else {
        return;
    };
    if let Some((ci, col, r)) = held {
        let mut ghost = c.scratch(r.width as u32, r.height as u32);
        let at = Rect::new(0, 0, r.width, r.height);
        header_widgets::draw_strip(&mut ghost, p, at);
        draw_title(
            &mut ghost,
            text,
            p,
            lv,
            (ci, col),
            at,
            Interaction::Idle,
            px,
        );
        let dx = (m.x - m.press_x) * s;
        let strip = Rect::new(header.x - dx, header.y, header.width, header.height);
        let level = header_widgets::ghost_level(p);
        let at = (r.x * c.scale(), r.y * c.scale());
        c.mix_shifted_at(&ghost, r.intersect(&strip), (dx, 0), level, at);
    }
    if let Some(&x) = m.gap.and_then(|g| edges.get(g)) {
        header_widgets::draw_move_mark(c, p, x, header);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_title<R: Rows, C: AsRef<[Column]>, S: Borrow<Selection>, G: AsRef<[Group]>>(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    lv: &ListView<R, C, S, G>,
    (ci, col): (usize, &Column),
    r: Rect,
    ptr: Interaction,
    px: u32,
) {
    let Paint { s, .. } = *p;
    let arrow_w = header_widgets::sort_arrow_width(p);
    let arrow_over = p.look.controls_at_100().header_arrow_over;
    let sorted = lv.sort.filter(|&(i, _)| i == ci);
    let t = header_widgets::draw_item(c, p, r, ptr, sorted.is_some());
    // An arrow over the column centres there and leaves the title where it is unsorted.
    if let Some((_, asc)) = sorted.filter(|_| arrow_over) {
        let ax = r.x + (r.width / s - arrow_w + 1) / 2 * s;
        header_widgets::draw_sort_arrow(c, p, ax, r, asc, ptr);
    }
    let sorted = sorted.filter(|_| !arrow_over);
    let (tr, right_arrow) = title_room(p, col, t, sorted.is_some());
    let align = if col.right { Align::Right } else { Align::Left };
    let header = col.header_text();
    let shown = text.ellipsize(&header, tr.width, false, px);
    text.pinned(shown.lang).draw(
        c,
        tr,
        &shown.text,
        false,
        header_widgets::title_ink(p, ptr),
        align,
        px,
    );
    if let Some((_, asc)) = sorted {
        let ax = right_arrow.unwrap_or_else(|| {
            tr.x + text.pinned(shown.lang).measure(&shown.text, false, px) + ARROW_GAP * s
        });
        header_widgets::draw_sort_arrow(c, p, ax, r, asc, ptr);
    }
}

/// Where `col`'s title goes in its item's title rect `t`, and the x of a right-aligned sorted
/// column's arrow. `sorted` is set when the arrow sits beside the title rather than over it.
fn title_room(p: &Paint, col: &Column, t: Rect, sorted: bool) -> (Rect, Option<i32>) {
    let s = p.s;
    let arrow_w = header_widgets::sort_arrow_width(p);
    let arrow_end = p.look.controls_at_100().header_arrow_end;
    // A right-aligned sorted column's arrow stops `header_arrow_end` short of the end and its title
    // ends the arrow gap before it; a left-aligned title keeps its place and the arrow follows.
    let right_arrow = (sorted && col.right).then(|| t.right() - (arrow_end + arrow_w) * s);
    let tr_right = match right_arrow {
        Some(ax) => ax - ARROW_GAP * s,
        None if sorted => t.right() - (HEADER_TEXT_X + ARROW_GAP + arrow_w) * s,
        None => t.right() - HEADER_TEXT_X * s,
    };
    let tx = t.x + HEADER_TEXT_X * s;
    (
        Rect::new(tx, t.y, (tr_right - tx).max(0), t.height),
        right_arrow,
    )
}

/// The columns whose header title runs past its room, by index and px over, so a host's audit
/// test catches a title the header would ellipsize.
pub fn header_overflows<R: Rows, C: AsRef<[Column]>, S: Borrow<Selection>, G: AsRef<[Group]>>(
    lv: &ListView<R, C, S, G>,
    lay: &Layout,
    text: &TextRenderer,
    p: &Paint,
    px: u32,
) -> Vec<(usize, i32)> {
    let arrow_over = p.look.controls_at_100().header_arrow_over;
    lv.columns
        .as_ref()
        .iter()
        .enumerate()
        .filter_map(|(ci, col)| {
            let r = Rect::new(0, 0, lay.col_w(col) * p.s, lay.header.height * p.s);
            let sorted = lv.sort.is_some_and(|(i, _)| i == ci);
            let t = header_widgets::item_title_rect(p, r, lv.header.of(ci), sorted);
            let (tr, _) = title_room(p, col, t, sorted && !arrow_over);
            let by = text.measure(&col.header_text(), false, px) - tr.width;
            (by > 0).then_some((ci, by))
        })
        .collect()
}

/// The rows, clipped to their box.
fn draw_rows<R: Rows, C: AsRef<[Column]>, S: Borrow<Selection>, G: AsRef<[Group]>>(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    lv: &ListView<R, C, S, G>,
    lay: &Layout,
    body: Rect,
    px: u32,
) {
    let Paint { cs, s, .. } = *p;
    c.fill_rect(body, cs.window);
    if let Some((sorted, _)) = lv.sort.filter(|_| lv.sort_tint) {
        let mut cx = body.x - lv.left_in(lay) * s;
        for (ci, col) in lv.columns.as_ref().iter().enumerate() {
            if ci == sorted {
                let tint = cs.window.toward(cs.window_text, SORT_TINT);
                c.fill_rect(Rect::new(cx, body.y, lay.col_w(col) * s, body.height), tint);
                break;
            }
            cx += lay.col_w(col) * s;
        }
    }
    let row_h = lay.row_h() * s;
    let icon_w = lv.rows.icon_slot(lay.text);
    for (slot, at) in lv.slots_at(lv.top_in(lay), lay.text).take(lay.rows) {
        let y = body.y + at * s;
        let i = match slot {
            Slot::Header(g) => {
                let r = Rect::new(body.x, y, body.width, lay.group_h() * s);
                if !c.reaches_rows(r, row_h) {
                    continue;
                }
                let title = &lv.groups.as_ref()[g].title;
                draw_list_heading(c, text, p, r, title, lay.text, px);
                continue;
            }
            Slot::Row(i) => i,
        };
        // A row's ink may run into the rows beside it. The row with the tip always draws: that
        // offers it.
        let r = Rect::new(body.x, y, body.width, row_h);
        if !c.reaches_rows(r, row_h) && lv.tip.is_none_or(|t| t.row != i) {
            continue;
        }
        let editing = matches!(&lv.edit, Some((e, _)) if *e == i);
        let sel = lv.selection.borrow();
        let selected = sel.is(i) || lv.drop_row == Some(i);
        let ring = lv.focus_ring && sel.focus == Some(i) && lv.drop_row != Some(i);
        let unfocused = lv.inactive && lv.drop_row != Some(i);
        let mut cx = body.x - lv.left_in(lay) * s;
        let row_end = cx
            + (lv.columns.as_ref().iter())
                .map(|col| lay.col_w(col) * s)
                .sum::<i32>();
        let boxed = item::draw_item(
            c,
            p,
            Rect::new(cx, y, body.right() - cx, row_h + s),
            Mark {
                selected,
                hot: lv.hot == Some(i) || lv.drop_row == Some(i),
                lead: sel.focus == Some(i),
                dim: lv.inactive,
                ring,
            },
        );
        for (ci, col) in lv.columns.as_ref().iter().enumerate() {
            let cell = lv.rows.cell(i, ci);
            let cw = lay.col_w(col) * s;
            let (tx, tw) = if ci == 0 {
                if let Some(checks) = &lv.checks {
                    let cr = check_box(lay, at).scaled(s);
                    let checked = checks.get(i).copied().unwrap_or(false);
                    if lv.rows.greyed(i) {
                        draw_checkbox_disabled(c, p, cr, checked);
                    } else {
                        draw_checkbox(c, p, cr, checked, lv.held_check.of(i));
                    }
                    let tx = cr.right() + lay.text.len(CHECK_TEXT_GAP) * s;
                    (tx, cx + cw - tx - 2 * s)
                } else {
                    let branch = lv.tree(i);
                    if let Some((b, open)) = branch.and_then(|b| Some((b, b.open?))) {
                        draw_expander(c, p, b, open, (cx, y + row_h / 2), lay.text);
                    }
                    let shift = tree_shift(branch, lay.text);
                    if let Some(ic) = lv.rows.icon_in(i, icon_w, s) {
                        let mut worn;
                        let ic = match (lv.rows.faded(i), lv.rows.broken(i)) {
                            (faded, broken) if faded || broken => {
                                worn = ic.clone();
                                if broken {
                                    crate::art::brokenmark::put_on(&mut worn);
                                }
                                if faded {
                                    worn.fade(1, 2);
                                }
                                crate::icon::on_ground_once(&worn, cs.window, cs.window_text, s)
                            }
                            _ => crate::icon::on_ground(ic, cs.window, cs.window_text, s),
                        };
                        let dx = match icon_w > ICON_PX {
                            true => (icon_w * s - ic.width as i32).max(0) / 2,
                            false => 0,
                        };
                        let ix = cx + (ICON_X + shift) * s + dx;
                        c.blit_over(ix, y + (row_h - ic.height as i32) / 2, &ic);
                    }
                    let name_x = name_x(icon_w) + shift;
                    (cx + name_x * s, cw - name_x * s - 2 * s)
                }
            } else {
                (cx + CELL_X * s, cw - 2 * CELL_X * s)
            };
            cx += cw;
            if ci == 0 && editing {
                continue;
            }
            if ci > 0
                && let Some(share) = lv.rows.bar(i, ci)
            {
                // draw_share_bar takes logical px.
                let bar = Rect::new(
                    tx / s,
                    y / s + BAR_INSET,
                    tw.max(0) / s,
                    lay.row_h() - 2 * BAR_INSET,
                );
                draw_share_bar(c, p, bar, share.clamp(0.0, 1.0), true);
                continue;
            }
            let tr = Rect::new(tx, y, tw.max(0), row_h);
            let shown = match ci {
                0 => lv.cut_name(&cell, i, tr.width, text, px),
                _ => lv.cut_cell(&cell, (i, ci), tr.width, text, px),
            };
            if let Some(tip) = lv.tip.filter(|t| (t.row, t.col) == (i, ci))
                && shown.text != cell
            {
                c.offer_tip(ReportedTip {
                    text: cell.to_string(),
                    at: tip.at,
                });
            }
            let align = if col.right { Align::Right } else { Align::Left };
            if ci == 0 && (selected || ring) && !boxed {
                let end = match lv.full_row {
                    true => row_end,
                    false => tx + text.pinned(shown.lang).measure(&shown.text, false, px) + 2 * s,
                };
                let hl = Rect::new(tx - 2 * s, y, end - tx + 2 * s, row_h).intersect(&body);
                let ink = if selected {
                    let (fill, ink) = sel_colors(cs, unfocused);
                    c.fill_rect(hl, fill);
                    ink
                } else {
                    cs.button_text
                };
                text.pinned(shown.lang)
                    .draw(c, tr, &shown.text, false, ink, align, px);
                if ring {
                    draw_focus_ring(c, hl, s, ink);
                }
            } else {
                let ink = match (lv.rows.greyed(i), boxed && selected) {
                    _ if lv.full_row && selected && !boxed && !editing => {
                        sel_colors(cs, unfocused).1
                    }
                    (true, true) => item::dimmed_on_selection(p),
                    (true, false) => cs.gray_text,
                    (false, _) => cs.button_text,
                };
                text.pinned(shown.lang)
                    .draw(c, tr, &shown.text, false, ink, align, px);
            }
        }
    }
    if let Some((i, ed)) = &lv.edit {
        let b = lv.edit_rect(lay, *i, text, px).scaled(s);
        let caret = Caret::new(p.active, c.caret_on());
        draw_rename_box(c, text, p, ed, b, px, caret);
    }
}

/// A Classic selection's fill and ink: the face colour while the list lacks the keyboard, unless
/// the face is the window colour (High Contrast), where the face would hide the selection.
pub(crate) fn sel_colors(cs: &ColorScheme, unfocused: bool) -> (Color, Color) {
    match unfocused && cs.button_face != cs.window {
        true => (cs.button_face, cs.button_text),
        false => (cs.hilight, cs.hilight_text),
    }
}

/// Branch `b`'s expander in its cell, the cell's column starting at device x `col` and its row's
/// middle at device y `mid`: the look's own when it has one, else the Classic box.
fn draw_expander(
    c: &mut Canvas,
    p: &Paint,
    b: Branch,
    open: bool,
    (col, mid): (i32, i32),
    u: TextUnits,
) {
    let (s, k) = (p.s, u.small());
    let (ex, ew) = b.expander(u);
    // A look's expander and Classic's box both centre a px left of a 16 px cell's middle.
    let at = (col + (ex + ew / 2 - k) * s, mid);
    item::draw_expander_or_box(c, p, at, open, s * k);
}

/// A group header's rule `y` px down the header: `from` at the left edge fading linearly to `to`
/// over `width` px.
pub(crate) struct GroupRule {
    pub from: Color,
    pub to: Color,
    pub width: i32,
    pub y: i32,
}

/// A list's group rule: from [`GROUP_LINE`], or under a High Contrast scheme the window text.
pub(crate) fn list_rule(cs: &ColorScheme) -> GroupRule {
    let from = if crate::schemes::is_high_contrast(cs) {
        cs.window_text
    } else {
        GROUP_LINE
    };
    GroupRule {
        from,
        to: cs.window,
        width: GROUP_LINE_W,
        y: GROUP_RULE_Y,
    }
}

/// A list's group heading in the already-scaled `r`: the look's pane heading without a triangle
/// (a list's groups never fold), else the bold title over [`list_rule`].
pub(crate) fn draw_list_heading(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    r: Rect,
    title: &str,
    u: TextUnits,
    px: u32,
) {
    let s = p.s;
    let title_h = u.len(GROUP_TITLE_H);
    let title_box = (GROUP_TEXT_DY * s, title_h * s);
    match p.look.style().and_then(|st| st.panes) {
        Some(panes) => crate::controls::shellgrid::draw_heading(
            c, text, p, &panes, r, title, title_box, false, px,
        ),
        None => {
            let rule = GroupRule {
                y: title_h - 1,
                ..list_rule(p.cs)
            };
            draw_group_header(c, text, p.cs.window_text, r, title, title_box, &rule, px, s);
        }
    }
}

/// A group header in the already-scaled `r`: bold title in `ink` [`GROUP_TEXT_X`] in from the
/// left edge in `title_box` (top offset, height), then `rule` its `y` down. Shared with the shell
/// view's icon modes.
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_group_header(
    c: &mut Canvas,
    text: &TextRenderer,
    ink: Color,
    r: Rect,
    title: &str,
    title_box: (i32, i32),
    rule: &GroupRule,
    px: u32,
    s: i32,
) {
    let tr = Rect::new(
        r.x + GROUP_TEXT_X * s,
        r.y + title_box.0,
        (r.width - GROUP_TEXT_X * s).max(0),
        title_box.1,
    );
    let shown = text.ellipsize(title, tr.width, true, px);
    text.pinned(shown.lang)
        .draw(c, tr, &shown.text, true, ink, Align::Left, px);
    let ly = r.y + rule.y * s;
    let span = rule.width.max(1);
    // Not `Canvas::hgradient`: that spreads the ramp over the rect and rounds; this runs at a fixed rate and truncates.
    for d in (0..rule.width).take_while(|d| d * s < r.width) {
        let mix = |a: u8, b: u8| (a as i32 + (b as i32 - a as i32) * d / span) as u8;
        let (f, t) = (rule.from, rule.to);
        let ink = Color::rgb(mix(f.r, t.r), mix(f.g, t.g), mix(f.b, t.b));
        c.fill_rect(Rect::new(r.x + d * s, ly, s, s), ink);
    }
}

/// The rename box over `b` (at scale `s`, on a canvas at scale `dev`) for `name`, and its text
/// area `EDIT_PAD_L` in and `EDIT_INSET` down: both grow evenly, the baseline kept, until an
/// accented capital's mark ([`TextRenderer::tall_ink_above`]) stays inside the border.
pub fn rename_box(
    text: &TextRenderer,
    name: &str,
    b: Rect,
    px: u32,
    s: i32,
    dev: i32,
) -> (Rect, Rect) {
    let inner = Rect::new(
        b.x + EDIT_PAD_L * s,
        b.y + EDIT_INSET * s,
        (b.width - (EDIT_PAD_L + EDIT_INSET) * s).max(0),
        b.height - 2 * EDIT_INSET * s,
    );
    let dev = dev.max(1);
    let above = text.tall_ink_above(inner, name, false, px, dev);
    let inset = (EDIT_INSET - 1) * s * dev;
    let grow = |r: Rect, rows: i32| {
        let g = (rows.max(0) + dev - 1) / dev;
        Rect::new(r.x, r.y - g, r.width, r.height + 2 * g)
    };
    (grow(b, above - inset), grow(inner, above))
}

/// The in-place rename box in the already-scaled `b`, grown as [`rename_box`] grows it: white
/// with a 1 px `window_frame` border, its text scrolled so the caret shows, drawn as `caret` says.
/// `shellview` uses it for every mode but Icons, the menus for a row renamed in place.
pub(crate) fn draw_rename_box(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    ed: &TextEdit,
    b: Rect,
    px: u32,
    caret: Caret,
) {
    let Paint { cs, s, .. } = *p;
    // `b` is as wide as the text, and `rename_box` grows it as tall.
    let home = Rect { width: 0, ..b };
    let (b, inner) = rename_box(text, ed.text(), b, px, s, c.scale());
    c.fill_rect(b, cs.window);
    c.ring_t(b, cs.window_frame, cs.window_frame, s);
    let first = edit_first_visible(text, ed, inner.width, px, 0);
    draw_edit_text(c, text, ed, inner, px, p, caret, first);
    // The field is the whole box: a press on its frame is a press in the field.
    if let Some(spot) = c.take_spot() {
        c.report_spot(TextSpot {
            field: b,
            home,
            ..spot
        });
    }
}

pub fn draw<R: Rows, C: AsRef<[Column]>, S: Borrow<Selection>, G: AsRef<[Group]>>(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    lv: &ListView<R, C, S, G>,
    lay: &Layout,
    bars: Lit<(Axis, ScrollHit)>,
    px: u32,
) {
    let Paint { cs, s, .. } = *p;
    let frame = lay.frame.scaled(s);
    c.fill_rect(frame, cs.button_face);
    if lv.frame {
        draw_field_frame(c, p, frame, cs.window);
    }
    let (header, body) = (lay.header.scaled(s), lay.body.scaled(s));
    let left = lv.left_in(lay);
    if c.reaches(header) {
        c.with_clip(header, |c| draw_header(c, text, p, lv, lay, header, px));
    }
    c.with_clip(body, |c| draw_rows(c, text, p, lv, lay, body, px));
    if let Some(msg) = lv.shown_note() {
        let line = note::line_in(lay.body, msg, text, px / s.max(1) as u32, lay.text);
        c.with_clip(body, |c| note::draw_line(c, text, p, line, msg, px));
    }
    if let Some(sb) = lay.scrollbar {
        draw_scrollbar(
            c,
            p,
            sb.scaled(s),
            lv.top_slot(lay),
            lay.rows,
            lv.slots(),
            axis_lit(bars, Axis::Vertical),
        );
    }
    if let Some(hb) = lay.hscroll {
        draw_hscrollbar(
            c,
            p,
            hb.scaled(s),
            left as usize,
            lay.body.width.max(0) as usize,
            lay.total_w.max(0) as usize,
            axis_lit(bars, Axis::Horizontal),
        );
    }
}

/// A Details list with two rows selected, Name sorted ascending, a rename box, more rows than fit and
/// wide columns: drawn by `examples/gallery.rs` and the preview test.
pub fn sample() -> ListView {
    let rows = [
        ("My Music", "", "File Folder"),
        ("My Pictures", "", "File Folder"),
        ("notes.txt", "1 KB", "Text Document"),
        ("report.odt", "28 KB", "OpenDocument Text"),
        ("setup.exe", "412 KB", "Application"),
        ("todo.txt", "1 KB", "Text Document"),
        ("reprise.log", "94 KB", "Text Document"),
    ];
    let mut lv = ListView {
        columns: vec![
            Column::new("Name", 160),
            Column {
                title: "Size".into(),
                width: 70,
                right: true,
                figure: None,
            },
            Column::new("Type", 150),
            Column::new("Date Modified", 120),
        ],
        rows: rows
            .iter()
            .map(|(n, s, k)| Row {
                icon: None,
                cells: vec![
                    (*n).into(),
                    (*s).into(),
                    (*k).into(),
                    "14/09/2026 21:40".into(),
                ],
            })
            .collect(),
        sort: Some((0, true)),
        focus_ring: true,
        ..Default::default()
    };
    lv.selection.set_only(Some(0));
    lv.selection.click(
        1,
        Mods {
            ctrl: true,
            shift: false,
        },
    );
    lv.edit = Some((3, TextEdit::new("report.odt", true)));
    lv
}

/// A tree down the Name column: an open branch holding an open branch with two leaves and a
/// leaf, then a closed branch; a leaf selected, CPU and Memory right-aligned. Drawn by
/// `examples/gallery.rs` and the tree pins.
pub fn tree_sample() -> ListView<TreeRows> {
    let rows = [
        ("Terminal", 0, Some(true), "4", "38,212 K"),
        ("bash", 1, Some(true), "0", "5,120 K"),
        ("top", 2, None, "3", "4,096 K"),
        ("less", 2, None, "0", "2,944 K"),
        ("ssh-agent", 1, None, "0", "1,860 K"),
        ("Files", 0, Some(false), "1", "61,404 K"),
    ];
    let mut lv = ListView {
        columns: vec![
            Column::new("Name", 160),
            Column {
                right: true,
                ..Column::new("CPU", 40)
            },
            Column {
                right: true,
                ..Column::new("Memory", 90)
            },
        ],
        rows: (rows.iter())
            .map(|&(name, depth, open, cpu, mem)| {
                let cells = [name, cpu, mem].map(String::from).to_vec();
                (Row { icon: None, cells }, Branch { depth, open })
            })
            .collect(),
        ..Default::default()
    };
    lv.selection.set_only(Some(2));
    lv
}

impl<R: Rows, C: AsRef<[Column]>, S: Borrow<Selection>, G: AsRef<[Group]>> ListView<R, C, S, G> {
    fn shown_note(&self) -> Option<&str> {
        self.note.as_deref().filter(|_| self.rows.is_empty())
    }

    /// The list view's `access` part: one option per row in view and for the focused row, named by
    /// its first column, described by the others and placed in the set by its index. Selected rows
    /// are marked, check rows carry their check. A tree's branch row whose first column shows its
    /// expander offers Expand or Collapse, carried out as a click there, and holds the expander as
    /// a clickable disclosure triangle named after the row. The list's
    /// bounds are the body, so a row scrolled out lies outside them, where a reader can ask to
    /// scroll it in. Returns the focused row's node when the list has the focus, else the list.
    /// `name` is the list's spoken name.
    pub fn access(
        &self,
        lay: &Layout,
        tree: &mut Tree,
        parent: NodeId,
        key: impl std::hash::Hash,
        name: &str,
    ) -> NodeId {
        self.access_rows(lay, None, tree, parent, key, name)
    }

    /// [`ListView::access`] for a list whose rows rename in place: an open name edit is a text
    /// input under its row, and it takes the focus.
    #[expect(clippy::too_many_arguments)]
    pub fn access_editing(
        &self,
        lay: &Layout,
        text: &TextRenderer,
        px: u32,
        tree: &mut Tree,
        parent: NodeId,
        key: impl std::hash::Hash,
        name: &str,
    ) -> NodeId {
        self.access_rows(lay, Some((text, px)), tree, parent, key, name)
    }

    /// The header's `access` part: a group of column headers in column order, the sorted one
    /// with its direction.
    pub fn access_header(
        &self,
        lay: &Layout,
        tree: &mut Tree,
        parent: NodeId,
        key: impl std::hash::Hash,
    ) -> NodeId {
        let id = tree.push(parent, key, access::node(Role::Group, lay.header));
        let mut x = lay.header.x - self.left_in(lay);
        let cols = self.columns.as_ref();
        for (i, col) in cols.iter().enumerate() {
            let r = Rect::new(x, lay.header.y, lay.col_w(col), lay.header.height);
            x += lay.col_w(col);
            let shown = r.intersect(&lay.header);
            let mut n = Node::new(Role::ColumnHeader);
            n.set_label(col.title.as_str());
            if let Some(f) = &col.figure {
                n.set_description(f.as_str());
            }
            if shown.width > 0 {
                n.set_bounds(access::bounds(shown));
                if self.sorts {
                    n.add_action(accesskit::Action::Click);
                }
            }
            if let Some((_, asc)) = self.sort.filter(|&(k, _)| k == i) {
                n.set_sort_direction(if asc {
                    accesskit::SortDirection::Ascending
                } else {
                    accesskit::SortDirection::Descending
                });
            }
            // Keyed by title so a moved column keeps its node.
            let twin = cols[..i].iter().filter(|c| c.title == col.title).count();
            tree.push(id, (col.title.as_str(), twin), n);
        }
        id
    }

    fn access_rows(
        &self,
        lay: &Layout,
        edit_text: Option<(&TextRenderer, u32)>,
        tree: &mut Tree,
        parent: NodeId,
        key: impl std::hash::Hash,
        name: &str,
    ) -> NodeId {
        self.access_header(lay, tree, parent, (&key, "header"));
        let mut n = access::node(Role::ListBox, lay.body);
        n.set_label(name);
        n.set_multiselectable();
        access::focusable(&mut n, true);
        let row_h = f64::from(lay.row_h());
        let top = self.top_in(lay);
        n.set_scroll_y(top as f64 * row_h);
        n.set_scroll_y_min(0.0);
        n.set_scroll_y_max(self.max_top(lay) as f64 * row_h);
        let count = self.rows.len();
        n.set_size_of_set(count);
        let id = tree.push(parent, key, n);
        if let Some(msg) = self.shown_note() {
            let line = note::band(lay.body, lay.text);
            tree.push(id, "note", access::static_text(line, msg, true));
        }
        let sel = self.selection.borrow();
        let cols = self.columns.as_ref();
        let mut focus = id;
        let shown = top.min(count)..(top + lay.rows + 1).min(count);
        let off = sel.focus.filter(|f| *f < count && !shown.contains(f));
        let before = off.filter(|f| *f < shown.start);
        let after = off.filter(|f| *f >= shown.end);
        for i in before.into_iter().chain(shown).chain(after) {
            let mut o = Node::new(Role::ListBoxOption);
            o.set_label(self.rows.cell(i, 0).into_owned());
            let rest: Vec<String> = cols
                .iter()
                .enumerate()
                .skip(1)
                .filter_map(|(k, c)| {
                    let v = self.rows.spoken(i, k);
                    (!v.is_empty()).then(|| format!("{}: {v}", c.title))
                })
                .collect();
            if !rest.is_empty() {
                o.set_description(rest.join(", "));
            }
            o.set_selected(sel.is(i));
            o.set_position_in_set(i);
            if let Some(on) = self.checks.as_ref().and_then(|c| c.get(i)) {
                o.set_toggled((*on).into());
            }
            if self.rows.greyed(i) {
                o.set_disabled();
            }
            let row = self.row_rect(lay, i);
            let y = row.y;
            let open = self.tree(i).and_then(|b| {
                o.set_level(b.depth + 1);
                b.open
            });
            if let Some(open) = open {
                o.set_expanded(open);
            }
            let expander = self
                .expander_span(i, lay)
                .zip(open)
                .map(|((from, to), open)| {
                    o.add_action(match open {
                        true => accesskit::Action::Collapse,
                        false => accesskit::Action::Expand,
                    });
                    let cx = lay.body.x - self.left_in(lay);
                    let cell = Rect::new(cx + from, y, to - from, lay.row_h());
                    access::expander(
                        &self.rows.cell(i, 0),
                        open,
                        access::row_bounds(lay.body, cell),
                    )
                });
            o.set_bounds(access::row_bounds(lay.body, row));
            let oid = tree.push(id, i, o);
            if let Some(t) = expander {
                tree.push(oid, "expander", t);
            }
            if sel.focus == Some(i) {
                focus = oid;
            }
            if let (Some((text, px)), Some((k, ed))) = (edit_text, &self.edit)
                && *k == i
            {
                let r = self.edit_box(lay, i, text, px);
                focus = crate::classic::widgets::access_edit(
                    ed, 0, false, r, true, text, px, tree, oid, "rename",
                );
            }
        }
        focus
    }
}

mod input;
pub use input::{Input, NUDGE, Took};

#[cfg(test)]
mod tests;
