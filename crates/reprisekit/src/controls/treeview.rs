//! The tree view: rows of an expander, an icon and a label, with scrollbars when the rows or labels
//! outgrow the box. The host builds the nodes and expands them (lazily, for a file system) when
//! asked. [`Style`] picks the lines, the expander columns, the edge and the indents.
//!
//! The shell's trees ([`TreeView::tracks`]) underline the label under the pointer, and but for
//! `Style::Nav` a click on a row opens it as it selects it, closing the branch the old selection
//! was in ([`TreeView::click_row`]).
//!
//! A tree given icons grows its icon column with the text ([`icon_px`]): each level indents half
//! the growth further and its expander moves along, so it stays under its parent's icon. Expanders
//! grow by the whole multiple the text grows by.
//!
//! A look that boxes its items (`look::widgets::item`) boxes the row across the body instead of the
//! label's band, lights the row under the pointer ([`TreeView::track`]) and draws no lines. Its
//! expanders show only while the pointer is in the tree or the tree has focus; `Style::Nav`'s fade
//! in and out ([`TreeView::show_expanders`]).

use crate::access::{self, accesskit};
use crate::anim::HoverFade;
use crate::classic::widgets::{self, Axis, ScrollHit, axis_lit};
use crate::classic::widgets::{BarHit, ScrollParts, bar_hit};
use crate::controls::listview;
use crate::controls::metrics::ControlMetrics;
use crate::controls::scrollbar::{self, Press, RowScroll, ThumbDrag};
use crate::look::Paint;
use crate::look::widgets::item::{self, Mark};
use crate::look::widgets::{draw_field_frame, draw_focus_ring, draw_hscrollbar, draw_scrollbar};
use crate::pointer::Lit;
use crate::pointer::Pointer;
use crate::raster::{Canvas, Rect};
use crate::selection::{TypeAhead, scroll_into_view, step_index};
use crate::text::{Align, FaceStamp, TextRenderer};
use crate::textedit::TextEdit;
use crate::theme::{Color, TextUnits};
use accesskit::{NodeId, Role};
use std::cell::RefCell;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// The expander boxes land at row.y + 4, which `(ROW_H - BOX) / 2` gives at 17.
pub const ROW_H: i32 = 17;
pub const INDENT: i32 = 19;
pub const ICON_PX: i32 = 16;
/// The expander box's size and its left edge in the level's indent.
const BOX: i32 = 9;
const BOX_X: i32 = 4;
const LABEL_GAP: i32 = 2;
/// From the icon column's right edge to the label.
const EXPLORER_LABEL_GAP: i32 = 5;
const ROOT_ICON_X: i32 = 4;
const PICKER_ROOT_ICON_X: i32 = 3;
const PLAIN_ROW_H: i32 = 18;
const PLAIN_ICON_X: i32 = 3;
const PLAIN_LABEL_GAP: i32 = 5;
/// An expander's middle sits `NAV_EXPANDER_BACK` left of its icon.
const NAV_ROW_H: i32 = 21;
const NAV_ROOT_ICON_X: i32 = 20;
const NAV_INDENT: i32 = 10;
const NAV_EXPANDER_BACK: i32 = 9;
/// The expander cell's left edge and width round its middle ([`item::draw_expander`]'s cell).
const EXPANDER_CELL: (i32, i32) = (7, 16);
/// How long `Style::Nav`'s expanders take to fade, and the redraw pitch while they do.
pub const EXPANDER_FADE_IN_MS: u32 = 200;
pub const EXPANDER_FADE_OUT_MS: u32 = 1100;
const FADE_FRAME: Duration = Duration::from_millis(16);
/// How far the band runs left of a label and right of its text.
const BAND_BEFORE: i32 = 2;
const BAND_AFTER: i32 = 5;
/// Slack kept right of the longest label before the horizontal scrollbar appears.
const ROW_PAD: i32 = 2;
/// The rename box's left border, left of the label's text origin.
const EDIT_BACK: i32 = 5;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Style {
    /// Dotted connector lines, every level (roots included) with its own expander column.
    #[default]
    Classic,
    /// No lines, no box on a root, roots' icons 4 px in, no edge: the Explorer bar frames it.
    Explorer,
    /// A document outline in the Explorer bar: `Explorer`'s a level further in, so a root has an
    /// expander too.
    Outline,
    /// The Move/Copy picker's tree: `Explorer`'s, roots' icons 3 px in.
    Picker,
    /// The share dialog's tree of screens and windows: no boxes or lines.
    Plain,
    /// The navigation pane: groups as roots a blank row apart, each with an expander left of its
    /// icon, no edge.
    Nav,
}

impl Style {
    fn flat(self) -> bool {
        matches!(self, Style::Explorer | Style::Outline | Style::Nav)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Node {
    pub label: String,
    pub icon: Option<Canvas>,
    pub open_icon: Option<Canvas>,
    /// A folder: unexpanded with empty `children` it shows a + and asks the host to fill it.
    pub has_children: bool,
    pub expanded: bool,
    pub children: Vec<Node>,
    /// The host's handle, to match a row back to what it stands for.
    pub id: u64,
    /// Inert: its label greys and it never lights under the pointer.
    pub greyed: bool,
}

impl Node {
    pub fn new(label: &str, has_children: bool) -> Node {
        Node { label: label.into(), has_children, ..Default::default() }
    }

    pub fn shown_icon(&self) -> Option<&Canvas> {
        match (self.expanded, &self.open_icon) {
            (true, Some(ic)) => Some(ic),
            _ => self.icon.as_ref(),
        }
    }
}

pub type Path = Vec<usize>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VisibleRow {
    pub path: Path,
    pub depth: usize,
    pub last: bool,
}

impl VisibleRow {
    /// `Style::Nav`'s blank row between two roots, never hit or picked.
    pub fn is_gap(&self) -> bool {
        self.path.is_empty()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Toggled {
    /// The node opened with no children loaded: the host fills it.
    pub fill: Option<Path>,
    /// The node closed over the selection, which moved up to it.
    pub picked: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TreeView {
    /// Tracked by the host and lit by `draw`.
    pub bars: Pointer<(Axis, ScrollHit)>,
    pub roots: Vec<Node>,
    pub selected: Option<Path>,
    pub top: usize,
    /// Logical px; read through [`TreeView::left_in`], which holds it to the rows.
    pub left: i32,
    pub focus_ring: bool,
    /// The visible row a drag hovers.
    pub drop_hilight: Option<usize>,
    /// A visible row, underlined in a tree that tracks the pointer ([`TreeView::hover`]).
    pub hot: Option<usize>,
    pub over: Over,
    /// The tree lacks focus: the selection shows in the face colour, no ring.
    pub inactive: bool,
    pub style: Style,
    pub expanders: ExpanderFade,
    /// The node being renamed in place. The host opens it ([`TreeView::begin_edit`]), feeds it keys
    /// and takes it back to commit or drop.
    pub edit: Option<(Path, TextEdit)>,
    pub typed: TypeAhead,
    /// What [`TreeView::follow`] last scrolled to: it scrolls sideways again only once the
    /// selection moves.
    followed: Option<Path>,
    /// As last built; `visible` checks them against `roots` in one walk without allocating and
    /// rebuilds only on a difference.
    rows: RefCell<Option<Rc<Vec<VisibleRow>>>>,
    /// As last measured, keyed on a hash of its inputs, so an unchanged tree is not re-measured per
    /// pointer motion.
    content_w: RefCell<Option<(FaceStamp, u64, i32)>>,
}

/// Driven by the host's clock.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ExpanderFade {
    fade: HoverFade,
    level: f32,
}

// The level is a clamped fraction, never NaN.
impl Eq for ExpanderFade {}

impl ExpanderFade {
    /// 0 hidden to 1 fully shown.
    pub fn level(&self) -> f32 {
        self.level
    }
}

/// For a look that boxes its items.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Over {
    pub inside: bool,
    pub row: Option<usize>,
    pub expander: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Expander(usize),
    Row(usize),
    /// A page is `rows`; `top_at` turns a thumb's grab and a pointer y into the row to scroll to.
    VBar(BarHit),
    /// A page is `body.width` px; `left_at` is its `top_at`.
    HBar(BarHit),
    Nothing,
}

impl Hit {
    pub fn bar(self) -> Option<(Axis, ScrollHit)> {
        match self {
            Hit::VBar(b) => Some((Axis::Vertical, b.part()?)),
            Hit::HBar(b) => Some((Axis::Horizontal, b.part()?)),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub frame: Rect,
    pub body: Rect,
    pub rows: usize,
    pub scrollbar: Option<Rect>,
    pub hscroll: Option<Rect>,
    /// The widest visible row, indent and icon included.
    pub content_w: i32,
    /// The look's shortest thumb, so hit and drag lay the bar out as `draw` does.
    pub thumb_min: i32,
    /// Grown with the text ([`TreeView::row_h`]).
    pub row_h: i32,
    /// [`icon_px`] in a tree given icons, else [`ICON_PX`].
    pub icon: i32,
    /// A `Style::Outline` tree with no icons: each label starts where its icon would.
    pub bare: bool,
    /// An expander's multiple of its 100% size ([`TextUnits::small`]).
    pub expander: i32,
    /// The look boxes a row across the body ([`ControlMetrics::item_box`]).
    pub boxed: bool,
}

/// Logical px, never under 16. Hosts load the nodes' icons at it.
pub fn icon_px(u: TextUnits) -> i32 {
    u.icon(ICON_PX)
}

/// Per level, with an icon column `icon` wide.
fn indent(icon: i32) -> i32 {
    INDENT + (icon - ICON_PX) / 2
}

/// Under the middle of the parent's icon, the box `k` times its 100% size.
fn box_x(icon: i32, k: i32) -> i32 {
    BOX_X + (icon - ICON_PX) / 2 - (k - 1) * (BOX / 2)
}

impl TreeView {
    pub fn new(roots: Vec<Node>, style: Style) -> TreeView {
        TreeView { roots, style, ..Default::default() }
    }

    pub fn node(&self, path: &[usize]) -> Option<&Node> {
        let (first, rest) = path.split_first()?;
        let mut n = self.roots.get(*first)?;
        for &i in rest {
            n = n.children.get(i)?;
        }
        Some(n)
    }

    pub fn node_mut(&mut self, path: &[usize]) -> Option<&mut Node> {
        let (first, rest) = path.split_first()?;
        let mut n = self.roots.get_mut(*first)?;
        for &i in rest {
            n = n.children.get_mut(i)?;
        }
        Some(n)
    }

    /// Where the node with the host's handle `id` is.
    pub fn path_to(&self, id: u64) -> Option<Path> {
        fn walk(nodes: &[Node], id: u64, path: &mut Path) -> bool {
            nodes.iter().enumerate().any(|(i, n)| {
                path.push(i);
                let found = n.id == id || walk(&n.children, id, path);
                if !found {
                    path.pop();
                }
                found
            })
        }
        let mut path = Path::new();
        walk(&self.roots, id, &mut path).then_some(path)
    }

    /// Depth first, with `Style::Nav`'s gap rows. Built once per tree shape: a deep Folders pane is
    /// thousands of rows.
    pub fn visible(&self) -> Rc<Vec<VisibleRow>> {
        /// Whether `rows[*k..]` starts with what `walk` builds for `nodes`; moves `*k` past them.
        fn same(
            nodes: &[Node],
            parent: &[usize],
            gaps: bool,
            rows: &[VisibleRow],
            k: &mut usize,
        ) -> bool {
            let n = nodes.len();
            for (i, node) in nodes.iter().enumerate() {
                if gaps && i > 0 {
                    if !rows.get(*k).is_some_and(VisibleRow::is_gap) {
                        return false;
                    }
                    *k += 1;
                }
                let Some(row) = rows.get(*k) else {
                    return false;
                };
                if row.path.split_last() != Some((&i, parent))
                    || row.depth != parent.len()
                    || row.last != (i + 1 == n)
                {
                    return false;
                }
                *k += 1;
                if node.expanded && !same(&node.children, &row.path, false, rows, k) {
                    return false;
                }
            }
            true
        }
        fn walk(
            nodes: &[Node],
            path: &mut Path,
            depth: usize,
            gaps: bool,
            out: &mut Vec<VisibleRow>,
        ) {
            let n = nodes.len();
            for (i, node) in nodes.iter().enumerate() {
                if gaps && i > 0 {
                    out.push(VisibleRow { path: Vec::new(), depth: 0, last: false });
                }
                path.push(i);
                out.push(VisibleRow { path: path.clone(), depth, last: i + 1 == n });
                if node.expanded {
                    walk(&node.children, path, depth + 1, false, out);
                }
                path.pop();
            }
        }
        let gaps = self.style == Style::Nav;
        let mut cached = self.rows.borrow_mut();
        if let Some(rows) = cached.as_ref() {
            let mut k = 0;
            if same(&self.roots, &[], gaps, rows, &mut k) && k == rows.len() {
                return rows.clone();
            }
        }
        let mut out = Vec::new();
        walk(&self.roots, &mut Vec::new(), 0, gaps, &mut out);
        let rows = Rc::new(out);
        *cached = Some(rows.clone());
        rows
    }

    /// Not a gap or a greyed row.
    pub fn pickable(&self, i: usize) -> bool {
        self.pickable_in(&self.visible(), i)
    }

    fn pickable_in(&self, rows: &[VisibleRow], i: usize) -> bool {
        rows.get(i).and_then(|r| self.node(&r.path)).is_some_and(|n| !n.greyed)
    }

    pub fn selected_row(&self, rows: &[VisibleRow]) -> Option<usize> {
        let sel = self.selected.as_ref()?;
        rows.iter().position(|r| &r.path == sel)
    }

    /// Scrolls the selected row into view. Once per new selection it also scrolls sideways when the
    /// row's icon or the start of its label is out of view: the row then starts at the body's left
    /// edge.
    pub fn follow(&mut self, lay: &Layout) {
        let rows = self.visible();
        let mut top = self.top;
        if let Some(i) = self.selected_row(&rows) {
            scroll_into_view(&mut top, i, lay.rows);
            if lay.content_w > 0 && self.followed != self.selected {
                self.followed.clone_from(&self.selected);
                let depth = rows[i].depth;
                let from = self.expander(lay, &rows, i).map_or_else(
                    || self.icon_x(depth, lay.icon),
                    |e| e.x - lay.body.x + self.left_in(lay),
                );
                let to = self.label_x(depth, lay.icon, lay.bare) + lay.icon;
                let left = self.left_in(lay);
                if from < left || to > left + lay.body.width {
                    self.left = scrollbar::held(from, lay.body.width, lay.content_w);
                }
            }
        }
        self.set_top(top.min(self.max_top(lay)));
    }

    /// Picks nothing; its expander, where a reader's Expand or Collapse clicks, scrolls in sideways
    /// too. True when the view moved.
    pub fn reveal(&mut self, i: usize, lay: &Layout) -> bool {
        if i >= self.visible().len() {
            return false;
        }
        let moved = self.show_row(i, lay);
        let left = self.left_in(lay);
        // A layout built without text knows no width to scroll through: `left` stays as it is.
        let Some(e) = self.expander(lay, &self.visible(), i).filter(|_| lay.content_w > 0) else {
            return moved;
        };
        let from = e.x - lay.body.x + left;
        let want = left.min(from).max(from + e.width - lay.body.width);
        self.left = scrollbar::held(want, lay.body.width, lay.content_w);
        moved || self.left_in(lay) != left
    }

    /// Keeps a top past the end ([`lift`](Self::lift)) that still shows row `i`.
    fn show_row(&mut self, i: usize, lay: &Layout) -> bool {
        let mut top = self.top;
        scroll_into_view(&mut top, i, lay.rows);
        self.set_top(top.min(self.max_top(lay).max(i)))
    }

    /// Shows visible row `i` first, picking nothing, past the last row's place if need be: blank
    /// shows under the list until a key pulls it back. A click on a shown row leaves it there and a
    /// scroll moves it only up. True when it moved.
    pub fn lift(&mut self, i: usize) -> bool {
        i < self.visible().len() && self.set_top(i)
    }

    /// A hot row moves away from the pointer, so none is hot until it moves. True when the view
    /// moved.
    fn set_top(&mut self, top: usize) -> bool {
        let moved = top != self.top;
        if moved {
            self.top = top;
            self.rows_moved();
        }
        moved
    }

    fn max_top(&self, lay: &Layout) -> usize {
        self.visible().len().saturating_sub(lay.rows)
    }

    /// After rows went away the view ends at the last row.
    pub fn clamp_top(&mut self, lay: &Layout) {
        self.set_top(self.top.min(self.max_top(lay)));
    }

    pub fn hit(&self, lay: &Layout, x: i32, y: i32) -> Hit {
        if let Some(sb) = lay.scrollbar.filter(|sb| sb.contains(x, y)) {
            let p = self.at(lay).parts(sb, lay.thumb_min);
            return Hit::VBar(bar_hit(&p, x, y, false));
        }
        if let Some(hb) = lay.hscroll.filter(|hb| hb.contains(x, y)) {
            let p = self.hparts(lay, hb);
            return Hit::HBar(bar_hit(&p, x, y, true));
        }
        if !lay.body.contains(x, y) {
            return Hit::Nothing;
        }
        let rows = self.visible();
        let Some(i) = self.row_at(lay, &rows, y) else {
            return Hit::Nothing;
        };
        let ix = lay.body.x - self.left_in(lay) + self.icon_x(rows[i].depth, lay.icon);
        if self.expander(lay, &rows, i).is_some_and(|e| e.contains(x, y)) {
            return Hit::Expander(i);
        }
        // A boxing look's row box spans the body 1 px in from either side, as `draw` lays it.
        let boxed = lay.boxed && x > lay.body.x && x < lay.body.right() - 1;
        if x >= ix || boxed {
            return Hit::Row(i);
        }
        Hit::Nothing
    }

    /// `None` on a gap and on the strip under the last whole row, where nothing is drawn.
    fn row_at(&self, lay: &Layout, rows: &[VisibleRow], y: i32) -> Option<usize> {
        let k = ((y - lay.body.y) / lay.row_h) as usize;
        let i = self.top + k;
        (k < lay.rows && rows.get(i).is_some_and(|r| !r.is_gap())).then_some(i)
    }

    /// As tall as the row; None for a leaf or a row its style draws no box for.
    fn expander(&self, lay: &Layout, rows: &[VisibleRow], i: usize) -> Option<Rect> {
        let row = rows.get(i).filter(|r| !r.is_gap())?;
        if !self.has_box(row.depth) || !self.node(&row.path)?.has_children {
            return None;
        }
        let row_y = lay.body.y + (i as i32 - self.top as i32) * lay.row_h;
        let ix = lay.body.x - self.left_in(lay) + self.icon_x(row.depth, lay.icon);
        let k = lay.expander;
        Some(match self.style {
            Style::Nav => {
                let (back, w) = EXPANDER_CELL;
                Rect::new(ix - (NAV_EXPANDER_BACK + back) * k, row_y, w * k, lay.row_h)
            }
            _ => Rect::new(ix - indent(lay.icon) + box_x(lay.icon, k), row_y, k * BOX, lay.row_h),
        })
    }

    /// Grown by `cm.text`.
    pub fn row_h(&self, cm: &ControlMetrics) -> i32 {
        cm.text.len(match self.style {
            Style::Plain => PLAIN_ROW_H,
            Style::Nav => NAV_ROW_H,
            _ => ROW_H,
        })
    }

    /// From the body's left edge. `Classic` keeps an expander column left of the roots. `Nav`'s
    /// root icon moves right as much as the icon grows, so its grown expander keeps its room.
    fn icon_x(&self, depth: usize, icon: i32) -> i32 {
        let indent = indent(icon);
        match self.style {
            Style::Classic => (depth as i32 + 1) * indent,
            Style::Explorer => ROOT_ICON_X + depth as i32 * indent,
            Style::Outline => ROOT_ICON_X + (depth as i32 + 1) * indent,
            Style::Picker => PICKER_ROOT_ICON_X + depth as i32 * indent,
            Style::Plain => PLAIN_ICON_X + depth as i32 * indent,
            Style::Nav => {
                let grow = icon - ICON_PX;
                NAV_ROOT_ICON_X + grow + depth as i32 * (NAV_INDENT + grow / 2)
            }
        }
    }

    /// Below centring in the row, so capitals start 5 px below the top in 17 and 18 px rows alike.
    fn label_dy(&self) -> i32 {
        match self.style {
            Style::Plain | Style::Nav => 0,
            _ => 1,
        }
    }

    fn label_x(&self, depth: usize, icon: i32, bare: bool) -> i32 {
        if bare {
            return self.icon_x(depth, icon);
        }
        let gap = match self.style {
            Style::Classic => LABEL_GAP,
            Style::Explorer | Style::Outline | Style::Picker | Style::Nav => EXPLORER_LABEL_GAP,
            Style::Plain => PLAIN_LABEL_GAP,
        };
        self.icon_x(depth, icon) + icon + gap
    }

    fn icon_slot(&self, u: TextUnits) -> i32 {
        let rows = self.visible();
        let given = (rows.iter()).any(|r| self.node(&r.path).is_some_and(|n| n.icon.is_some()));
        if given { icon_px(u) } else { ICON_PX }
    }

    /// See [`Layout::bare`]. Collapsed nodes count too, so expanding one never moves the labels.
    fn bare(&self) -> bool {
        fn any_icon(nodes: &[Node]) -> bool {
            (nodes.iter()).any(|n| n.icon.is_some() || any_icon(&n.children))
        }
        self.style == Style::Outline && !any_icon(&self.roots)
    }

    fn has_box(&self, depth: usize) -> bool {
        match self.style {
            Style::Classic | Style::Outline | Style::Nav => true,
            Style::Explorer | Style::Picker => depth > 0,
            Style::Plain => false,
        }
    }

    /// As the shell's trees do: hot labels, and but for `Nav` a click that opens the row
    /// ([`TreeView::click_row`]).
    pub fn tracks(&self) -> bool {
        matches!(self.style, Style::Explorer | Style::Outline | Style::Picker | Style::Nav)
    }

    /// Fades `Style::Nav`'s expanders in while `shown`, out after. Gives the time to redraw at
    /// while they fade.
    pub fn show_expanders(&mut self, shown: bool, now: Instant) -> Option<Instant> {
        let f = &mut self.expanders.fade;
        f.set(shown, now, EXPANDER_FADE_IN_MS, EXPANDER_FADE_OUT_MS);
        self.tick_expanders(now)
    }

    /// The time to redraw at while the fade runs, `None` once settled.
    pub fn tick_expanders(&mut self, now: Instant) -> Option<Instant> {
        let f = &mut self.expanders;
        f.level = f.fade.level(now);
        (!f.fade.settled(now)).then(|| now + FADE_FRAME)
    }

    /// The row whose icon or label is at (`x`, `y`) turns hot, unless greyed; under a look that
    /// boxes its items the tree tracks the pointer ([`TreeView::track`]). True when drawing
    /// changed.
    pub fn hover(&mut self, lay: &Layout, text: &TextRenderer, px: u32, x: i32, y: i32) -> bool {
        let tracked = lay.boxed && self.track(lay, x, y);
        let hot = match self.hit(lay, x, y) {
            Hit::Row(i) if self.tracks() => {
                let rows = self.visible();
                let label = self.node(&rows[i].path).map_or("", |n| n.label.as_str());
                let end = lay.body.x - self.left_in(lay)
                    + self.label_x(rows[i].depth, lay.icon, lay.bare)
                    + text.measure(label, false, px);
                (x < end && self.pickable_in(&rows, i)).then_some(i)
            }
            _ => None,
        };
        (std::mem::replace(&mut self.hot, hot) != hot) | tracked
    }

    /// For a boxing look, which lights [`TreeView::over`]. True when that changed.
    pub fn track(&mut self, lay: &Layout, x: i32, y: i32) -> bool {
        let rows = self.visible();
        let row = lay.body.contains(x, y).then(|| self.row_at(lay, &rows, y)).flatten();
        let over = Over {
            inside: lay.frame.contains(x, y),
            row,
            expander: matches!(self.hit(lay, x, y), Hit::Expander(_)),
        };
        std::mem::replace(&mut self.over, over) != over
    }

    /// True when a row was hot or the pointer was over the tree.
    pub fn unhover(&mut self) -> bool {
        let over = std::mem::take(&mut self.over) != Over::default();
        self.hot.take().is_some() | over
    }

    /// No row is under the pointer until it moves again.
    fn rows_moved(&mut self) {
        self.hot = None;
        self.over.row = None;
        self.over.expander = false;
    }

    /// Selects visible row `i`, and in a tree that tracks the pointer (but `Nav`) opens it too,
    /// closing the old selection and its ancestors up to one the new row sits under. Returns the
    /// path to fill when the row opened with no children loaded.
    pub fn click_row(&mut self, i: usize, lay: &Layout) -> Option<Path> {
        let rows = self.visible();
        if !self.pickable_in(&rows, i) {
            return None;
        }
        let new = rows[i].path.clone();
        let old = self.selected.clone();
        let tracks = self.tracks() && self.style != Style::Nav;
        if tracks && let Some(old) = old.filter(|o| !new.starts_with(o)) {
            for depth in (1..=old.len()).rev() {
                let up = &old[..depth];
                if new.starts_with(up) {
                    break;
                }
                if let Some(n) = self.node_mut(up) {
                    n.expanded = false;
                }
            }
        }
        self.selected = Some(new.clone());
        if tracks {
            self.rows_moved();
        }
        let fill = match self.node_mut(&new) {
            Some(n) if tracks && n.has_children && !n.expanded => {
                n.expanded = true;
                n.children.is_empty().then(|| new.clone())
            }
            _ => None,
        };
        self.follow(lay);
        fill
    }

    /// Closing a node over the selection moves the selection up to it.
    pub fn toggle(&mut self, i: usize, lay: &Layout) -> Toggled {
        let rows = self.visible();
        let Some(path) = rows.get(i).map(|r| r.path.clone()) else {
            return Toggled::default();
        };
        let Some(node) = self.node_mut(&path).filter(|n| n.has_children) else {
            return Toggled::default();
        };
        node.expanded = !node.expanded;
        let opened = node.expanded;
        let fill = (opened && node.children.is_empty()).then(|| path.clone());
        let picked = !opened
            && self.selected.as_ref().is_some_and(|s| s.len() > path.len() && s.starts_with(&path));
        self.rows_moved();
        if picked {
            self.selected = Some(path);
            self.follow(lay);
        } else {
            self.clamp_top(lay);
        }
        Toggled { fill, picked }
    }

    pub fn select(&mut self, i: usize, lay: &Layout) -> bool {
        let rows = self.visible();
        if !self.pickable_in(&rows, i) {
            return false;
        }
        let row = &rows[i];
        let changed = self.selected.as_ref() != Some(&row.path);
        self.selected = Some(row.path.clone());
        self.show_row(i, lay);
        changed
    }

    /// With the whole label selected.
    pub fn begin_edit(&mut self, path: Path) {
        let Some(n) = self.node(&path) else {
            return;
        };
        let ed = TextEdit::new(&n.label, true);
        self.edit = Some((path, ed));
    }

    /// Border included, sized to its text; `None` without one or while its row is scrolled out of
    /// the body.
    pub fn edit_rect(&self, lay: &Layout, text: &TextRenderer, px: u32) -> Option<Rect> {
        let (path, ed) = self.edit.as_ref()?;
        let rows = self.visible();
        let i = rows.iter().position(|r| &r.path == path)?;
        if !(self.top..self.top + lay.rows).contains(&i) {
            return None;
        }
        let row_h = lay.row_h;
        let x = lay.body.x - self.left_in(lay) + self.label_x(rows[i].depth, lay.icon, lay.bare)
            - EDIT_BACK;
        let w = listview::EDIT_PAD_L + text.measure(ed.text(), false, px) + listview::EDIT_PAD_R;
        Some(Rect::new(x, lay.body.y + (i - self.top) as i32 * row_h, w, row_h))
    }

    /// The rename box cut to the body: a long name runs under the scrollbar, which keeps its
    /// presses.
    pub fn edit_bounds(&self, lay: &Layout, text: &TextRenderer, px: u32) -> Option<Rect> {
        let r = self.edit_rect(lay, text, px)?;
        let right = r.right().min(lay.body.right());
        Some(Rect::new(r.x, r.y, (right - r.x).max(0), r.height))
    }

    /// The byte of the rename text at `(x, y)`; `None` unless the rename box is open and holds the
    /// point.
    pub fn edit_index_at(
        &self,
        lay: &Layout,
        (x, y): (i32, i32),
        text: &TextRenderer,
        px: u32,
    ) -> Option<usize> {
        let (_, ed) = self.edit.as_ref()?;
        let r = self.edit_bounds(lay, text, px).filter(|r| r.contains(x, y))?;
        Some(crate::textedit::index_at(text, ed.text(), x - r.x - listview::EDIT_PAD_L, px))
    }

    /// Home / End pass a big step. Turns the focus ring on.
    pub fn step(&mut self, step: i64, lay: &Layout) -> bool {
        let rows = self.visible();
        let Some(to) = step_index(self.selected_row(&rows), step, rows.len()) else {
            return false;
        };
        // Gap and greyed rows are never picked: step on past them, or back from the end.
        let pick = |&i: &usize| self.pickable_in(&rows, i);
        let to = match step < 0 {
            true => (0..=to).rev().find(pick).or_else(|| (to..rows.len()).find(pick)),
            false => (to..rows.len()).find(pick).or_else(|| (0..to).rev().find(pick)),
        };
        let Some(to) = to else {
            return false;
        };
        self.key_to(to, &rows, lay)
    }

    /// Type-ahead: whether the selection changed, or None when `ch` is a first letter no row starts
    /// with.
    pub fn jump(&mut self, ch: char, lay: &Layout) -> Option<bool> {
        let later = self.typed.under_way();
        let rows = self.visible();
        let mut typed = std::mem::take(&mut self.typed);
        let names = rows.iter().map(|r| match self.node(&r.path) {
            Some(n) if !n.greyed => n.label.as_str(),
            _ => "",
        });
        let found = typed.find(names, self.selected_row(&rows), ch);
        self.typed = typed;
        match found {
            Some(i) => Some(self.key_to(i, &rows, lay)),
            None => later.then_some(false),
        }
    }

    /// For a key: turns the focus ring on and scrolls to the row.
    fn key_to(&mut self, i: usize, rows: &[VisibleRow], lay: &Layout) -> bool {
        let changed = self.selected.as_ref() != Some(&rows[i].path) || !self.focus_ring;
        self.selected = Some(rows[i].path.clone());
        self.focus_ring = true;
        self.follow(lay);
        changed
    }

    /// Steps into the first child when already open. Returns the path to fill when it expanded
    /// empty.
    pub fn expand_selected(&mut self, lay: &Layout) -> Option<Path> {
        let rows = self.visible();
        let i = self.selected_row(&rows)?;
        let node = self.node(&rows[i].path)?;
        if node.has_children && !node.expanded {
            return self.toggle(i, lay).fill;
        }
        if node.expanded && !node.children.is_empty() {
            self.step(1, lay);
        }
        None
    }

    pub fn collapse_selected(&mut self, lay: &Layout) -> bool {
        let Some(path) = self.selected.clone() else {
            return false;
        };
        let Some(node) = self.node_mut(&path) else {
            return false;
        };
        if node.expanded {
            node.expanded = false;
            self.follow(lay);
            return true;
        }
        if path.len() > 1 {
            self.selected = Some(path[..path.len() - 1].to_vec());
            self.follow(lay);
            return true;
        }
        false
    }

    pub fn scroll(&mut self, by: i64, lay: &Layout) -> bool {
        let max = self.max_top(lay).max(self.top) as i64;
        let top = (self.top as i64 + by).clamp(0, max) as usize;
        self.set_top(top)
    }

    /// A step of the bar along `axis`. True when it scrolled.
    pub fn bar_by(&mut self, axis: Axis, by: Press, lay: &Layout) -> bool {
        let page = lay.body.width.into();
        match axis {
            Axis::Vertical => self.scroll(by.by(1, lay.rows as i64), lay),
            Axis::Horizontal => self.hscroll(by.by(listview::NUDGE.into(), page) as i32, lay),
        }
    }

    /// The held thumb follows the pointer to (`x`, `y`). True when it scrolled.
    pub fn drag_bar(&mut self, held: &ThumbDrag, (x, y): (i32, i32), lay: &Layout) -> bool {
        if let Some(grab) = held.grab(Axis::Vertical) {
            let top = self.top_at(lay, y, grab);
            return self.set_top(top);
        }
        let Some(grab) = held.grab(Axis::Horizontal) else {
            return false;
        };
        let left = self.left_at(lay, x, grab);
        std::mem::replace(&mut self.left, left) != left
    }

    /// The way a drag of files at `at` scrolls the tree by resting near its top or bottom.
    pub fn drop_edge(&self, lay: &Layout, at: (i32, i32), u: TextUnits) -> Option<i32> {
        super::shellview::drop_edge_of(lay.body, at, false, u)
    }

    /// `by` is in logical px, clamped to what overflows the body.
    pub fn hscroll(&mut self, by: i32, lay: &Layout) -> bool {
        let from = self.left_in(lay);
        self.left = scrollbar::held(from + by, lay.body.width, lay.content_w);
        self.left != from
    }

    /// `left` held to what overflows the body, since a collapsing branch or a widening pane can
    /// leave it past the end.
    pub fn left_in(&self, lay: &Layout) -> i32 {
        scrollbar::held(self.left, lay.body.width, lay.content_w)
    }

    fn at(&self, lay: &Layout) -> RowScroll {
        RowScroll { top: self.top, visible: lay.rows, total: self.visible().len() }
    }

    fn hparts(&self, lay: &Layout, hb: Rect) -> ScrollParts {
        scrollbar::hparts(hb, self.left_in(lay), lay.body.width, lay.content_w, lay.thumb_min)
    }

    /// For a thumb grabbed `grab` px below its own top, the pointer at `y`.
    pub fn top_at(&self, lay: &Layout, y: i32, grab: i32) -> usize {
        lay.scrollbar.map_or(self.top, |sb| self.at(lay).top_at(sb, lay.thumb_min, y, grab))
    }

    /// For a horizontal thumb grabbed `grab` px right of its left edge, the pointer at `x`.
    pub fn left_at(&self, lay: &Layout, x: i32, grab: i32) -> i32 {
        match lay.hscroll {
            Some(hb) => {
                let p = self.hparts(lay, hb);
                scrollbar::left_at(&p, x, grab, lay.body.width, lay.content_w)
            }
            None => self.left_in(lay),
        }
    }
}

fn row_width(
    tv: &TreeView,
    row: &VisibleRow,
    icon: (i32, bool),
    text: &TextRenderer,
    px: u32,
) -> i32 {
    let label = tv.node(&row.path).map(|n| n.label.as_str()).unwrap_or("");
    tv.label_x(row.depth, icon.0, icon.1) + text.measure(label, false, px) + ROW_PAD
}

pub fn layout(tv: &TreeView, text: &TextRenderer, px: u32, r: Rect, cm: &ControlMetrics) -> Layout {
    let visible = tv.visible();
    let icon = (tv.icon_slot(cm.text), tv.bare());
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (px, tv.style, icon).hash(&mut h);
    for row in visible.iter() {
        row.depth.hash(&mut h);
        tv.node(&row.path).map(|n| n.label.as_str()).hash(&mut h);
    }
    let key = h.finish();
    let face = text.face_stamp();
    let mut held = tv.content_w.borrow_mut();
    let content_w = match &*held {
        Some((f, at, w)) if *f == face && *at == key => *w,
        _ => {
            let w = visible.iter().map(|row| row_width(tv, row, icon, text, px)).max().unwrap_or(0);
            *held = Some((face, key, w));
            w
        }
    };
    layout_with(tv, r, content_w, cm)
}

/// For a host with no `TextRenderer` (a tree on a `form::Form`): rows are taken to fit, so no
/// horizontal scrollbar.
pub fn layout_without_text(tv: &TreeView, r: Rect, cm: &ControlMetrics) -> Layout {
    layout_with(tv, r, 0, cm)
}

fn layout_with(tv: &TreeView, r: Rect, content_w: i32, cm: &ControlMetrics) -> Layout {
    let inner = if tv.style.flat() { r } else { r.inset(2) };
    let visible = tv.visible();
    let row_h = tv.row_h(cm);
    // Reserving one bar can make the other necessary and neither is given back, so two rounds reach
    // the fixed point.
    let (mut vbar, mut hbar) = (false, false);
    for _ in 0..2 {
        let w = inner.width - if vbar { cm.scroll } else { 0 };
        let h = inner.height - if hbar { cm.scroll } else { 0 };
        hbar |= content_w > w;
        vbar |= visible.len() > (h / row_h).max(1) as usize;
    }
    let body = Rect::new(
        inner.x,
        inner.y,
        inner.width - if vbar { cm.scroll } else { 0 },
        inner.height - if hbar { cm.scroll } else { 0 },
    );
    Layout {
        frame: r,
        body,
        rows: (body.height / row_h).max(1) as usize,
        scrollbar: vbar.then(|| Rect::new(body.right(), body.y, cm.scroll, body.height)),
        hscroll: hbar.then(|| Rect::new(body.x, body.bottom(), body.width, cm.scroll)),
        content_w,
        thumb_min: cm.thumb_min,
        row_h,
        icon: tv.icon_slot(cm.text),
        bare: tv.bare(),
        expander: cm.text.small(),
        boxed: cm.item_box,
    }
}

/// Every other `s`-px cell of `r`, on a grid all lines share.
fn dotted(c: &mut Canvas, r: Rect, s: i32, ink: Color) {
    for y in (r.y..r.bottom()).step_by(s as usize) {
        for x in (r.x..r.right()).step_by(s as usize) {
            if ((x / s) + (y / s)) % 2 == 0 {
                c.fill_rect(Rect::new(x, y, s, s), ink);
            }
        }
    }
}

pub fn draw(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    tv: &TreeView,
    lay: &Layout,
    bars: Lit<(Axis, ScrollHit)>,
    px: u32,
) {
    draw_focused(c, text, p, tv, lay, bars, tv.focus_ring, px);
}

/// With `ring`, the row the keys move from (the selected one, else the first that can be picked)
/// carries the focus mark.
#[expect(clippy::too_many_arguments)]
pub fn draw_focused(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    tv: &TreeView,
    lay: &Layout,
    bars: Lit<(Axis, ScrollHit)>,
    ring: bool,
    px: u32,
) {
    let Paint { cs, s, .. } = *p;
    let g = s * lay.expander;
    let frame = lay.frame.scaled(s);
    if tv.style.flat() {
        c.fill_rect(frame, cs.window);
    } else {
        c.fill_rect(frame, cs.button_face);
        draw_field_frame(c, p, frame, cs.window);
    }
    let body = lay.body.scaled(s);
    let rows = tv.visible();
    let ringed = match &tv.selected {
        _ if !ring || tv.inactive => None,
        Some(_) => tv.selected_row(&rows),
        None => (0..rows.len()).find(|&i| tv.pickable_in(&rows, i)),
    };
    // A canvas of its own clips a `left` past 0 instead of drawing over the frame or scrollbar.
    let mut bc = c.scratch(body.width.max(0) as u32, body.height.max(0) as u32);
    bc.clip_as_part(c, body);
    let all = Rect::new(0, 0, body.width, body.height);
    bc.fill_rect(all, cs.window);
    let row_h = lay.row_h * s;
    let left = tv.left_in(lay) * s;
    let line = crate::schemes::line(cs);
    // The depths with siblings below the shown rows, for lines that run past a row; seeded from the
    // top row's ancestors so a scrolled tree keeps them.
    let mut open_levels: Vec<bool> = Vec::new();
    if let Some(row) = rows.get(tv.top) {
        for d in 0..row.depth {
            let siblings = match d {
                0 => tv.roots.len(),
                _ => tv.node(&row.path[..d]).map_or(0, |n| n.children.len()),
            };
            open_levels.push(row.path[d] + 1 < siblings);
        }
    }
    // `Nav`'s expanders, laid over the rows at their fade's level.
    let level = match c.reduces_motion() {
        true => f32::from(u8::from(tv.expanders.fade.lit())),
        false => tv.expanders.level(),
    };
    let mut fading = (tv.style == Style::Nav && level > 0.0)
        .then(|| bc.scratch(body.width.max(0) as u32, body.height.max(0) as u32));
    for k in 0..lay.rows {
        let i = tv.top + k;
        let Some(row) = rows.get(i) else {
            break;
        };
        let y = k as i32 * row_h;
        let mid = y + row_h / 2;
        let ix = -left + tv.icon_x(row.depth, lay.icon) * s;
        let Some(node) = tv.node(&row.path) else {
            continue;
        };
        open_levels.resize(row.depth + 1, false);
        open_levels[row.depth] = !row.last;
        let cx = match tv.style {
            Style::Nav => ix - NAV_EXPANDER_BACK * g,
            _ => ix - (indent(lay.icon) - box_x(lay.icon, lay.expander)) * s + (BOX / 2) * g,
        };
        let selected = tv.selected.as_ref() == Some(&row.path);
        let drop = tv.drop_hilight == Some(i);
        // A boxing look draws no lines and shows expanders only while the pointer is in the tree or
        // it has focus.
        let boxed = item::draw_item(
            &mut bc,
            p,
            Rect::new(s, y, all.width - 2 * s, row_h),
            Mark {
                selected: selected || drop,
                hot: (tv.over.row == Some(i) && !node.greyed) || drop,
                dim: tv.inactive && !drop,
                ring: ringed == Some(i) && !drop,
                ..Mark::default()
            },
        );
        if boxed {
            let hot = tv.over.row == Some(i) && tv.over.expander;
            let opens = node.has_children && tv.has_box(row.depth);
            if let Some(layer) = fading.as_mut().filter(|_| opens) {
                item::draw_expander(layer, p, (cx, mid), node.expanded, hot);
            } else if opens
                && tv.style != Style::Nav
                && (tv.over.inside || (!tv.inactive && p.active))
            {
                item::draw_expander(&mut bc, p, (cx, mid), node.expanded, hot);
            }
        } else if tv.style == Style::Classic {
            // Down through the ancestors that continue, down to this level's box, then across to
            // the icon.
            for (d, cont) in open_levels.iter().enumerate().take(row.depth) {
                if *cont {
                    let lx = -left
                        + (tv.icon_x(d, lay.icon) - indent(lay.icon)
                            + box_x(lay.icon, lay.expander)
                            + lay.expander * (BOX / 2))
                            * s;
                    dotted(&mut bc, Rect::new(lx, y, s, row_h), s, line);
                }
            }
            let top = if i == 0 && row.depth == 0 { mid } else { y };
            let bottom = if row.last { mid } else { y + row_h };
            dotted(&mut bc, Rect::new(cx, top, s, bottom - top), s, line);
            dotted(&mut bc, Rect::new(cx, mid, ix - cx, s), s, line);
        }
        if node.has_children && tv.has_box(row.depth) && !boxed {
            widgets::draw_tree_box(&mut bc, cs, (cx, mid), g, node.expanded);
        }
        if let Some(ic) = node.shown_icon() {
            let ic = &*crate::icon::on_ground(ic, cs.window, cs.window_text, s);
            // An icon smaller than the column (not yet loaded at the text size) sits centred in it.
            let dx = ((lay.icon * s - ic.width as i32) / 2).max(0);
            bc.blit_over(ix + dx, y + (row_h - ic.height as i32) / 2, ic);
        }
        if tv.edit.as_ref().is_some_and(|(p, _)| p == &row.path) {
            continue;
        }
        let tx = -left + tv.label_x(row.depth, lay.icon, lay.bare) * s;
        let room = (all.right() - tx - 2 * s).max(0);
        // A tree that scrolls sideways shows a long label whole and clips it at the edge.
        let (shown, tw) = match lay.hscroll {
            Some(_) => {
                let shown = text.ellipsize(&node.label, i32::MAX / 4, false, px);
                let w = text.measure(&shown, false, px);
                (shown, w.max(room))
            }
            None => (text.ellipsize(&node.label, room, false, px), room),
        };
        let tr = Rect::new(tx, y + tv.label_dy() * s, tw, row_h);
        if boxed {
            let ink = match (node.greyed, selected || drop) {
                (true, true) => item::dimmed_on_selection(p),
                (true, false) => cs.gray_text,
                (false, _) => cs.button_text,
            };
            text.draw(&mut bc, tr, &shown, false, ink, Align::Left, px);
            continue;
        }
        // In the label's own ink, `hot_light` off the band, a px below the baseline.
        let hot = tv.tracks() && tv.hot == Some(i);
        let underline = |bc: &mut Canvas, ink: Color| {
            if let Some(base) = text.baseline(tr, false, px) {
                let w = text.measure(&shown, false, px);
                let ul = Rect::new(tx, base + s, w, s).intersect(&all);
                bc.fill_rect(ul, ink);
            }
        };
        let band = || {
            let w = text.measure(&shown, false, px);
            let w = w + (BAND_BEFORE + BAND_AFTER) * s;
            Rect::new(tx - BAND_BEFORE * s, y, w, row_h).intersect(&all)
        };
        // The drop target wins over the ring on a row that is both.
        let ringed = ringed == Some(i) && !drop;
        if selected || drop {
            // An unfocused pick takes the list view's inactive colours, no ring; a drop target
            // never dims.
            let unfocused = tv.inactive && selected && !drop;
            let (fill, ink) = crate::controls::listview::sel_colors(cs, unfocused);
            let hl = band();
            bc.fill_rect(hl, fill);
            text.draw(&mut bc, tr, &shown, false, ink, Align::Left, px);
            if hot {
                underline(&mut bc, ink);
            }
            if ringed {
                draw_focus_ring(&mut bc, p, hl, cs.hilight_text);
            }
        } else if hot {
            text.draw(&mut bc, tr, &shown, false, cs.hot_light, Align::Left, px);
            underline(&mut bc, cs.hot_light);
        } else {
            let ink = match node.greyed {
                true => cs.gray_text,
                false => cs.button_text,
            };
            text.draw(&mut bc, tr, &shown, false, ink, Align::Left, px);
        }
        if ringed && !selected {
            draw_focus_ring(&mut bc, p, band(), cs.button_text);
        }
    }
    if let Some(layer) = fading {
        bc.blit_over_faded(0, 0, &layer, (level * 255.0).round() as u32, 255);
    }
    if let (Some(b), Some((_, ed))) = (tv.edit_rect(lay, text, px), &tv.edit) {
        let b = Rect::new(b.x - lay.body.x, b.y - lay.body.y, b.width, b.height).scaled(s);
        let caret = crate::textedit::Caret::new(p.active, c.caret_on());
        listview::draw_fitted_rename_box(&mut bc, text, p, ed, b, px, caret);
    }
    c.blit_canvas(body.x, body.y, &bc);
    if let Some(sb) = lay.scrollbar {
        let lit = axis_lit(bars, Axis::Vertical);
        draw_scrollbar(c, p, sb.scaled(s), tv.top, lay.rows, rows.len(), lit);
    }
    c.report_across(lay.hscroll);
    if let Some(hb) = lay.hscroll {
        draw_hscrollbar(
            c,
            p,
            hb.scaled(s),
            tv.left_in(lay) as usize,
            lay.body.width.max(0) as usize,
            lay.content_w.max(0) as usize,
            axis_lit(bars, Axis::Horizontal),
        );
    }
}

/// A row with an expander box offers Expand or Collapse and holds the box as a clickable disclosure
/// triangle named after the row. The tree holds the rows in view and the selected row, each under
/// its ancestors; rows scrolled out of view lie above or below the frame. Returns the node with the
/// focus when the tree has it: the rename box while open, the selected row, else the tree.
#[expect(clippy::too_many_arguments)]
pub fn access(
    tv: &TreeView,
    lay: &Layout,
    text: &TextRenderer,
    px: u32,
    tree: &mut access::Tree,
    parent: NodeId,
    key: impl Hash,
    name: &str,
) -> NodeId {
    push_access(tv, lay, text, px, tree, parent, key, Some(name))
}

/// For a tree in a form, which names it by its caption or
/// [`Item::named`](super::form::Item::named).
pub(crate) fn access_unlabelled(
    tv: &TreeView,
    lay: &Layout,
    text: &TextRenderer,
    px: u32,
    tree: &mut access::Tree,
    parent: NodeId,
    key: impl Hash,
) -> NodeId {
    push_access(tv, lay, text, px, tree, parent, key, None)
}

#[expect(clippy::too_many_arguments)]
fn push_access(
    tv: &TreeView,
    lay: &Layout,
    text: &TextRenderer,
    px: u32,
    tree: &mut access::Tree,
    parent: NodeId,
    key: impl Hash,
    name: Option<&str>,
) -> NodeId {
    let rows = tv.visible();
    let count = rows.len();
    let rh = lay.row_h;
    let mut n = access::node(Role::Tree, lay.frame);
    if let Some(name) = name {
        n.set_label(name);
    }
    access::focusable(&mut n, true);
    n.set_scroll_y(f64::from(rh) * tv.top as f64);
    n.set_scroll_y_min(0.0);
    n.set_scroll_y_max(f64::from(rh) * tv.max_top(lay).max(tv.top) as f64);
    n.set_size_of_set(tv.roots.len());
    let id = tree.push(parent, key, n);
    let mut focus = id;
    let shown = tv.top.min(count)..(tv.top + lay.rows + 1).min(count);
    let mut picked: Vec<usize> = shown.clone().collect();
    for i in [Some(shown.start), tv.selected_row(&rows)].into_iter().flatten() {
        picked.extend(ancestors(&rows, i));
        picked.push(i);
    }
    picked.retain(|&i| i < count);
    picked.sort_unstable();
    picked.dedup();
    // The node of each depth's last row: a row hangs under the one at the depth above.
    let mut at_depth: Vec<NodeId> = Vec::new();
    for i in picked {
        // A row that is not drawn lies past the frame, so a reader's press scrolls it in first.
        let place = |r: Rect| match i < tv.top + lay.rows {
            true => access::row_bounds(lay.body, r),
            false => access::bounds(Rect { y: lay.frame.bottom(), ..r }),
        };
        let row = &rows[i];
        let Some(node) = tv.node(&row.path) else {
            continue;
        };
        let mut item = accesskit::Node::new(Role::TreeItem);
        item.set_label(node.label.as_str());
        item.set_level(row.depth + 1);
        if node.has_children {
            item.set_expanded(node.expanded);
        }
        if node.expanded && !node.children.is_empty() {
            item.set_size_of_set(node.children.len());
        }
        let expander = tv.expander(lay, &rows, i).map(|e| {
            item.add_action(match node.expanded {
                true => accesskit::Action::Collapse,
                false => accesskit::Action::Expand,
            });
            access::expander(&node.label, node.expanded, place(e))
        });
        let selected = tv.selected.as_ref() == Some(&row.path);
        item.set_selected(selected);
        if node.greyed {
            item.set_disabled();
        }
        item.set_position_in_set(row.path[row.path.len() - 1]);
        item.set_row_index(i);
        let y = lay.body.y + (i as i32 - tv.top as i32) * rh;
        let x = lay.body.x - tv.left_in(lay) + tv.label_x(row.depth, lay.icon, lay.bare);
        let r = Rect::new(x, y, (lay.body.right() - x).max(0), rh);
        item.set_bounds(place(r));
        let up = row.depth.checked_sub(1).and_then(|d| at_depth.get(d)).copied().unwrap_or(id);
        let item_id = tree.push(up, &row.path, item);
        if let Some(t) = expander {
            tree.push(item_id, "expander", t);
        }
        at_depth.truncate(row.depth);
        at_depth.push(item_id);
        if selected {
            focus = item_id;
        }
        if let Some((p, ed)) = &tv.edit
            && p == &row.path
            && let Some(r) = tv.edit_bounds(lay, text, px)
        {
            focus = widgets::access_edit(ed, 0, r, true, text, px, tree, item_id, "rename");
        }
    }
    focus
}

/// The nearest row above `i` at each shallower depth.
fn ancestors(rows: &[VisibleRow], i: usize) -> Vec<usize> {
    let mut out = Vec::new();
    let mut depth = rows.get(i).map_or(0, |r| r.depth);
    for j in (0..i).rev() {
        if depth == 0 {
            break;
        }
        if rows[j].depth < depth {
            depth = rows[j].depth;
            out.push(j);
        }
    }
    out
}

#[cfg(test)]
mod nav_tests;
#[cfg(test)]
mod tests;
