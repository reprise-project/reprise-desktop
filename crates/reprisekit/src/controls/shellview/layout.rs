use super::details::{details_in, details_listview};
use super::{
    COL_W, Group, ICON_PX, LIST_COL_GAP, LIST_TOP, Layout, Mode, NamesRound, ShellView, list_cell,
};
use crate::classic::widgets::FIELD_PAD;
use crate::controls::iconview;
use crate::controls::listview;
use crate::controls::metrics::ControlMetrics;
use crate::controls::scrollbar;
use crate::controls::shellgrid;
use crate::raster::Rect;
use crate::text::{FaceStamp, TextRenderer};
use crate::theme::TextUnits;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// Each List column's widest name for a number of rows down a column.
type Widest<'a> = &'a dyn Fn(usize) -> Rc<[i32]>;

/// The widest of `widths` (the entries' name widths in order) in each column of `rows`.
fn column_widest(widths: &[i32], rows: usize) -> Rc<[i32]> {
    (widths.chunks(rows))
        .map(|col| col.iter().copied().max().unwrap_or(0))
        .collect()
}

/// List's rows in `body`: the area under its top margin, the rows down a column there, and each
/// column's width. A column is as wide as its widest name past the icon, plus [`LIST_COL_GAP`],
/// held to half of `body` (never under [`COL_W`]); with no `widest` each column takes [`COL_W`].
fn list_flow(
    sv: &ShellView,
    body: Rect,
    u: TextUnits,
    widest: Option<Widest>,
) -> (Rect, usize, Vec<i32>) {
    let area = Rect::new(
        body.x,
        body.y + LIST_TOP,
        body.width,
        (body.height - LIST_TOP).max(0),
    );
    let rows = iconview::rows_per_column(list_cell(u), area);
    let n = sv.entries.len();
    let fixed = u.len(COL_W);
    let widths = match widest {
        Some(widest) => {
            let cap = (body.width / 2).max(fixed);
            let lead = u.len(ICON_PX) + listview::NAME_GAP + u.len(LIST_COL_GAP);
            (widest(rows).iter()).map(|w| (lead + w).min(cap)).collect()
        }
        None => vec![fixed; n.div_ceil(rows)],
    };
    (area, rows, widths)
}

/// Entry `i`'s label rect, for the rename box and click tests against the
/// label rather than the cell. Each mode's is what `draw` fills with the
/// highlight: the name's ink padded as that mode pads it. Measured on demand:
/// measuring every label per layout made a pointer move O(folder).
pub fn label_rect(sv: &ShellView, lay: &Layout, i: usize, text: &TextRenderer, px: u32) -> Rect {
    if matches!(sv.mode, Mode::Details) {
        let (lv, lv_lay) = details_in(sv, lay);
        return lv.edit_rect(&lv_lay, i, text, px);
    }
    let (Some(&cell), Some(e)) = (lay.cells.get(i), sv.entries.get(i)) else {
        return Rect::new(0, 0, 0, 0);
    };
    match sv.mode {
        Mode::List => {
            let x = lay.controls.text.len(ICON_PX) + listview::NAME_GAP;
            let w = (cell.width - x).max(0);
            let shown = text.ellipsize(&e.name, w, false, px);
            Rect::new(
                cell.x + x,
                cell.y,
                text.pinned(shown.lang)
                    .measure(&shown.text, false, px)
                    .min(w),
                cell.height,
            )
        }
        mode => shellgrid::label_of(mode, cell, e, text, px, lay.controls.text, 1),
    }
}

/// Whether entry `i`'s name is drawn cut short: ellipsized, or past an icon label's two lines.
pub fn name_cut(sv: &ShellView, lay: &Layout, i: usize, text: &TextRenderer, px: u32) -> bool {
    if matches!(sv.mode, Mode::Details) {
        let (lv, lv_lay) = details_in(sv, lay);
        return lv.name_cut(&lv_lay, i, text, px);
    }
    let (Some(&cell), Some(e)) = (lay.cells.get(i), sv.entries.get(i)) else {
        return false;
    };
    let u = lay.controls.text;
    let w = match sv.mode {
        Mode::Icons => {
            let cell = shellgrid::icons_cell(cell, u);
            let label = iconview::label_layout(text, &e.name, px, 1, cell, u);
            let lines: Vec<String> = label.lines.into_iter().map(|l| l.text).collect();
            return iconview::label_cut(&e.name, &lines);
        }
        Mode::Thumbnails => {
            let lines = shellgrid::thumb_lines(text, &e.name, px, u, 1);
            return iconview::label_cut(&e.name, &lines);
        }
        Mode::List => (cell.width - u.len(ICON_PX) - listview::NAME_GAP).max(0),
        _ => shellgrid::label_room(Mode::Tiles, cell.width, u),
    };
    text.ellipsize(&e.name, w, false, px) != e.name.as_str()
}

/// `sv`'s layout in `r` with List's names unmeasured, every column [`COL_W`] wide; a host's
/// [`LayoutCache`] fits them to the names.
pub fn layout(sv: &ShellView, r: Rect, cm: &ControlMetrics) -> Layout {
    layout_in(sv, r, cm, None)
}

/// [`layout`] with List's columns fitted to `names`, the entries' name widths in order.
#[cfg(test)]
pub(crate) fn layout_with(sv: &ShellView, r: Rect, cm: &ControlMetrics, names: &[i32]) -> Layout {
    layout_in(sv, r, cm, Some(&|rows| column_widest(names, rows)))
}

/// `sv`'s layout in `r`, List's columns fitted to `widest`. Measures nothing:
/// the other modes' cells are a fixed pitch at the text size, and label rects come from
/// `label_rect` on demand.
/// List: a sunken field (`FIELD_PAD` inset, matching the frame `draw` puts
/// round it) holding the columns, with a horizontal scrollbar along
/// the bottom once they overflow, never a vertical one. The three icon
/// modes flow `grid` in the same field and take a vertical scrollbar once the
/// content overruns it, never a horizontal one. Details delegates to
/// `listview::layout` and reports its rows as `cells`; `body` spans the header
/// and rows together, so a cell's `y` sits the header height below `body.y`.
fn layout_in(sv: &ShellView, r: Rect, cm: &ControlMetrics, widest: Option<Widest>) -> Layout {
    #[cfg(test)]
    LAYOUTS.set(LAYOUTS.get() + 1);
    let frame = r;
    match sv.mode {
        Mode::List => {
            let sunken = frame.inset(FIELD_PAD);
            let (_, _, widths) = list_flow(sv, sunken, cm.text, widest);
            let overflows = widths.iter().sum::<i32>() > sunken.width;
            let (body, hscroll) = if overflows {
                let h = (sunken.height - cm.scroll).max(0);
                let bar = Rect::new(sunken.x, sunken.y + h, sunken.width, cm.scroll);
                (Rect::new(sunken.x, sunken.y, sunken.width, h), Some(bar))
            } else {
                (sunken, None)
            };
            // The bar's height comes off the rows, which can push entries into another column: the range is the columns `body` holds.
            let (area, rows, widths) = list_flow(sv, body, cm.text, widest);
            let content_w = widths.iter().sum();
            let left = scrollbar::held(sv.left, body.width, content_w);
            let row_h = list_cell(cm.text).h;
            let mut col_x = Vec::with_capacity(widths.len());
            let mut x = area.x - left;
            for w in &widths {
                col_x.push(x);
                x += w;
            }
            let cells: Vec<Rect> = (0..sv.entries.len())
                .map(|i| {
                    let (col, row) = (i / rows, i % rows);
                    Rect::new(col_x[col], area.y + row as i32 * row_h, widths[col], row_h)
                })
                .collect();
            Layout {
                frame,
                body,
                cells,
                headers: Vec::new(),
                hscroll,
                vscroll: None,
                content: (content_w, body.height),
                max_top: 0,
                controls: *cm,
            }
        }
        Mode::Details => {
            let lv = details_listview(sv);
            let lv_lay = listview::layout(&lv, frame, cm);
            let top = lv.top_in(&lv_lay);
            // One rect per entry: a row scrolled out of view keeps its place above or below the body.
            let row_h = lv_lay.row_h();
            let cells: Vec<Rect> = (0..sv.entries.len())
                .map(|i| {
                    Rect::new(
                        lv_lay.body.x,
                        lv_lay.body.y + (i as i64 - top as i64) as i32 * row_h,
                        lv_lay.body.width,
                        row_h,
                    )
                })
                .collect();
            let body = Rect::new(
                lv_lay.header.x,
                lv_lay.header.y,
                lv_lay.header.width,
                lv_lay.header.height + lv_lay.body.height,
            );
            Layout {
                frame,
                body,
                cells,
                headers: Vec::new(),
                hscroll: lv_lay.hscroll,
                vscroll: lv_lay.scrollbar,
                content: (lv_lay.total_w, sv.entries.len() as i32 * row_h),
                max_top: lv.max_top(&lv_lay),
                controls: *cm,
            }
        }
        Mode::Thumbnails | Mode::Tiles | Mode::Icons => {
            let sunken = frame.inset(FIELD_PAD);
            let grid = shellgrid::Grid::of(sv.mode, cm.text);
            let cell = grid.cell;
            // Reserving the bar narrows the body, which can need one more row: two
            // rounds reach the fixed point, as `listview::layout` does.
            let mut vbar = false;
            let mut body = sunken;
            let mut content_h = 0;
            for _ in 0..2 {
                body = Rect::new(
                    sunken.x,
                    sunken.y,
                    sunken.width - if vbar { cm.scroll } else { 0 },
                    sunken.height,
                );
                let h = shellgrid::grid_height(&grid, body, sv.entries.len(), &sv.groups);
                content_h = h;
                vbar |= h > body.height;
            }
            let max_top = (content_h - body.height).max(0) as usize;
            let top = sv.top.min(max_top);
            let (cells, headers) =
                shellgrid::grid(&grid, body, sv.entries.len(), &sv.groups, top as i32);
            Layout {
                frame,
                body,
                cells,
                headers,
                hscroll: None,
                vscroll: vbar.then(|| Rect::new(body.right(), body.y, cm.scroll, body.height)),
                content: ((body.width / cell.0).max(1) * cell.0, content_h),
                max_top,
                controls: *cm,
            }
        }
    }
}

#[cfg(test)]
thread_local! {
    /// Calls to [`layout`] on this thread.
    pub(crate) static LAYOUTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
thread_local! {
    /// Names [`LayoutCache::measure`] measured on this thread.
    pub(crate) static MEASURED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The last `layout` a host asked for, handed out again while nothing it
/// reads has changed, so layout on every pointer motion and paint builds the cells once per change.
/// It fits List's columns to its names under the face [`LayoutCache::measure`] last gave it.
#[derive(Clone, Debug, Default)]
pub struct LayoutCache {
    last: RefCell<Option<(LayoutKey, Rc<Layout>)>>,
    fit: RefCell<Fit>,
}

/// List's measured names: each name's width under one face and text size, and the entries'
/// widths in order for the [`NamesRound`] they were last lined up with.
#[derive(Clone, Debug, Default)]
struct Fit {
    face: Option<(FaceStamp, u32)>,
    /// `face`'s renderer, so a `get` without one still measures a name it has not seen.
    measurer: Option<Measurer>,
    known: HashMap<String, i32>,
    round: Option<NamesRound>,
    order: Vec<i32>,
    /// Moves on with `order`, for the layout key.
    serial: u64,
    /// [`column_widest`] of `order` for the last two rows per column asked: a layout asks for
    /// the field's rows and, under a scrollbar, one fewer.
    widest: RefCell<Vec<(usize, Rc<[i32]>)>>,
}

#[derive(Clone)]
struct Measurer(Rc<TextRenderer>);

impl std::fmt::Debug for Measurer {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("Measurer")
    }
}

impl Fit {
    fn lines_up(&self, sv: &ShellView) -> bool {
        self.round == Some(sv.names) && self.order.len() == sv.entries.len()
    }

    /// Lines `order` up with `sv`'s names, measuring only those not in `known`; nothing before a
    /// face is set or while `sv`'s [`NamesRound`] holds.
    fn line_up(&mut self, sv: &ShellView) {
        let (Some((_, px)), Some(Measurer(text))) = (&self.face, &self.measurer) else {
            return;
        };
        if self.lines_up(sv) {
            debug_assert!(
                self.holds(sv),
                "entries changed without ShellView::names_changed"
            );
            return;
        }
        let mut known = HashMap::with_capacity(sv.entries.len());
        let order = (sv.entries.iter())
            .map(|e| {
                let w = self.known.get(&e.name).copied().unwrap_or_else(|| {
                    #[cfg(test)]
                    MEASURED.set(MEASURED.get() + 1);
                    text.measure(&e.name, false, *px)
                });
                known.insert(e.name.clone(), w);
                w
            })
            .collect();
        self.known = known;
        self.order = order;
        self.round = Some(sv.names);
        self.serial += 1;
        self.widest.get_mut().clear();
    }

    /// Whether `order` still holds the widths of the names `sv` shows, in its order.
    fn holds(&self, sv: &ShellView) -> bool {
        (sv.entries.iter().zip(&self.order)).all(|(e, w)| self.known.get(&e.name) == Some(w))
    }

    fn widest(&self, rows: usize) -> Rc<[i32]> {
        let mut held = self.widest.borrow_mut();
        if let Some((_, w)) = held.iter().find(|(r, _)| *r == rows) {
            return Rc::clone(w);
        }
        let w = column_widest(&self.order, rows);
        if held.len() == 2 {
            held.remove(0);
        }
        held.push((rows, Rc::clone(&w)));
        w
    }
}

/// Everything `layout` reads: rect, the look's sizes, mode, entry count, both scroll offsets, groups, Details columns and List's name widths.
#[derive(Clone, Debug)]
struct LayoutKey {
    r: Rect,
    cm: ControlMetrics,
    mode: Mode,
    len: usize,
    top: usize,
    left: i32,
    groups: Vec<Group>,
    columns: Vec<listview::Column>,
    fit: u64,
}

impl LayoutKey {
    fn of(sv: &ShellView, r: Rect, cm: &ControlMetrics, fit: u64) -> Self {
        LayoutKey {
            r,
            cm: *cm,
            mode: sv.mode,
            len: sv.entries.len(),
            top: sv.top,
            left: sv.left,
            groups: sv.groups.clone(),
            columns: sv.columns.clone(),
            fit,
        }
    }

    fn matches(&self, sv: &ShellView, r: Rect, cm: &ControlMetrics, fit: u64) -> bool {
        self.r == r
            && self.cm == *cm
            && self.mode == sv.mode
            && self.len == sv.entries.len()
            && self.top == sv.top
            && self.left == sv.left
            && self.groups == sv.groups
            && self.columns == sv.columns
            && self.fit == fit
    }
}

impl LayoutCache {
    /// Takes `text`'s face at `px` for List's names, measuring each once per face and size.
    /// A host calls it before each [`LayoutCache::get`] it has a renderer for.
    pub fn measure(&self, sv: &ShellView, text: &TextRenderer, px: u32) {
        if sv.mode != Mode::List {
            return;
        }
        let mut fit = self.fit.borrow_mut();
        let face = Some((text.face_stamp(), px));
        if fit.face != face {
            *fit = Fit {
                face,
                measurer: Some(Measurer(Rc::new(text.shared_copy()))),
                serial: fit.serial,
                ..Fit::default()
            };
        }
        fit.line_up(sv);
    }

    /// The offset `sv` was last shown at: `sv.top` held to the layout last handed out, or
    /// `sv.top` when that layout was for another mode or listing.
    pub fn shown_top(&self, sv: &ShellView) -> usize {
        match self.last.borrow().as_ref() {
            Some((key, lay)) if key.mode == sv.mode && key.len == sv.entries.len() => {
                super::top_in(sv, lay)
            }
            _ => sv.top,
        }
    }

    /// `sv`'s layout in `r`, List's columns fitted to the face the last
    /// [`LayoutCache::measure`] gave, or [`COL_W`] wide before any.
    pub fn get(&self, sv: &ShellView, r: Rect, cm: &ControlMetrics) -> Rc<Layout> {
        if sv.mode == Mode::List {
            self.fit.borrow_mut().line_up(sv);
        }
        let fit = self.fit.borrow();
        let fitted = sv.mode == Mode::List && fit.lines_up(sv);
        let serial = if fitted { fit.serial } else { 0 };
        let mut slot = self.last.borrow_mut();
        if let Some((key, lay)) = slot.as_ref()
            && key.matches(sv, r, cm, serial)
        {
            return Rc::clone(lay);
        }
        let widest = |rows| fit.widest(rows);
        let lay = Rc::new(layout_in(sv, r, cm, fitted.then_some(&widest as Widest)));
        *slot = Some((LayoutKey::of(sv, r, cm, serial), Rc::clone(&lay)));
        lay
    }
}
