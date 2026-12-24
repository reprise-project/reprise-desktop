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

/// Each List column's widest name for a number of rows down a column, given where each run of
/// columns starts ([`run_starts`]).
type Widest<'a> = &'a dyn Fn(usize, &[usize]) -> Rc<[i32]>;

/// What List's columns are fitted to: [`Widest`], and each group title's width in bold.
#[derive(Clone, Copy)]
struct Fitted<'a> {
    widest: Widest<'a>,
    titles: &'a [i32],
}

/// Where List starts a new column: entry 0, then each group's first entry. Run `k` covers
/// `starts[k]` up to the next start; group `k` heads run `k + 1`.
fn run_starts(sv: &ShellView) -> Vec<usize> {
    let n = sv.entries.len();
    std::iter::once(0)
        .chain(sv.groups.iter().map(|g| g.first.min(n)))
        .collect()
}

/// Each run's entries as a range, `n` entries in all.
fn runs(starts: &[usize], n: usize) -> impl Iterator<Item = std::ops::Range<usize>> + '_ {
    let ends = starts.iter().skip(1).copied().chain([n]);
    starts.iter().zip(ends).map(|(&a, b)| a..b.max(a))
}

/// The widest of `widths` (the entries' name widths in order) in each column of `rows`, each run
/// of `starts` starting a new column.
fn column_widest(widths: &[i32], rows: usize, starts: &[usize]) -> Rc<[i32]> {
    (runs(starts, widths.len()))
        .flat_map(|run| widths[run].chunks(rows))
        .map(|col| col.iter().copied().max().unwrap_or(0))
        .collect()
}

/// List's flow in a body: where the rows go, the rows down a column there, each column's width,
/// and each run's first column (one more, closing the last).
struct ListFlow {
    area: Rect,
    rows: usize,
    widths: Vec<i32>,
    starts: Vec<usize>,
    first_cols: Vec<usize>,
}

/// List's flow in `body`: each group starts a column under the [`listview::GROUP_H`] heading band,
/// and a group's last column widens until its title fits (the module header has the widths).
fn list_flow(sv: &ShellView, body: Rect, u: TextUnits, fitted: Option<Fitted>) -> ListFlow {
    let head = match sv.groups.is_empty() {
        true => LIST_TOP,
        false => u.len(listview::GROUP_H),
    };
    let area = Rect::new(
        body.x,
        body.y + head,
        body.width,
        (body.height - head).max(0),
    );
    let rows = iconview::rows_per_column(list_cell(u), area);
    let starts = run_starts(sv);
    let mut first_cols = vec![0];
    for run in runs(&starts, sv.entries.len()) {
        first_cols.push(first_cols.last().unwrap() + run.len().div_ceil(rows));
    }
    let fixed = u.len(COL_W);
    let widths = match fitted {
        Some(Fitted { widest, titles }) => {
            let cap = (body.width / 2).max(fixed);
            let gap = u.len(LIST_COL_GAP);
            let lead = u.len(ICON_PX) + listview::NAME_GAP + gap;
            let mut widths: Vec<i32> = (widest(rows, &starts).iter())
                .map(|w| (lead + w).min(cap))
                .collect();
            for (g, title) in titles.iter().enumerate() {
                let cols = first_cols[g + 1]..first_cols[g + 2];
                let need = (listview::GROUP_TEXT_X + title + gap).min(cap);
                let have: i32 = widths[cols.clone()].iter().sum();
                if let Some(last) = cols.last() {
                    widths[last] += (need - have).max(0);
                }
            }
            widths
        }
        None => vec![fixed; *first_cols.last().unwrap()],
    };
    ListFlow {
        area,
        rows,
        widths,
        starts,
        first_cols,
    }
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
            let shown = text.ellipsize_name(&e.name, w, false, px);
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

/// What of entry `i` a press or a marquee band takes it by: its picture down to its name, and its
/// name; one rect around both in Tiles, the whole row in List and Details. Measured on demand, as
/// [`label_rect`] is.
pub(super) fn cell_parts(
    sv: &ShellView,
    lay: &Layout,
    i: usize,
    text: &TextRenderer,
    px: u32,
) -> [Rect; 2] {
    #[cfg(test)]
    PARTED.set(PARTED.get() + 1);
    let (Some(&cell), Some(e)) = (lay.cells.get(i), sv.entries.get(i)) else {
        return [Rect::default(); 2];
    };
    let u = lay.controls.text;
    match sv.mode {
        Mode::List | Mode::Details => [cell, Rect::default()],
        Mode::Icons => {
            iconview::hit_rects(text, &e.name, px, shellgrid::icons_cell(cell, u), u, cell)
        }
        Mode::Tiles => {
            let label = label_rect(sv, lay, i, text, px);
            [shellgrid::tile_icon(cell).join(&label), Rect::default()]
        }
        mode => {
            let label = label_rect(sv, lay, i, text, px);
            let f = shellgrid::thumb_frame(cell, mode.frame());
            [Rect::new(f.x, f.y, f.width, label.y - f.y), label]
        }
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
        mode if mode.frames() => {
            let lines = shellgrid::thumb_lines(text, &e.name, mode.frame(), px, u, 1);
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
    layout_titled(sv, r, cm, names, &[])
}

/// [`layout_with`] with each group title `titles` wide.
#[cfg(test)]
pub(crate) fn layout_titled(
    sv: &ShellView,
    r: Rect,
    cm: &ControlMetrics,
    names: &[i32],
    titles: &[i32],
) -> Layout {
    let widest = |rows, starts: &[usize]| column_widest(names, rows, starts);
    layout_in(
        sv,
        r,
        cm,
        Some(Fitted {
            widest: &widest,
            titles,
        }),
    )
}

/// `sv`'s layout in `r`, List's columns fitted to `fitted`. Measures nothing:
/// the other modes' cells are a fixed pitch at the text size, and label rects come from
/// `label_rect` on demand.
/// List: a sunken field (`FIELD_PAD` inset, matching the frame `draw` puts
/// round it) holding the columns, with a horizontal scrollbar along
/// the bottom once they overflow, never a vertical one; a group's header spans the top of its
/// columns, cut at `body`'s left edge so its title stays in view while any of them shows. The three icon modes flow `grid` in the same field and take a vertical scrollbar
/// once the content overruns it, never a horizontal one. Details delegates to
/// `listview::layout` and reports its rows as `cells`; `body` spans the header
/// and rows together, so a cell's `y` sits the header height below `body.y`.
fn layout_in(sv: &ShellView, r: Rect, cm: &ControlMetrics, fitted: Option<Fitted>) -> Layout {
    #[cfg(test)]
    LAYOUTS.set(LAYOUTS.get() + 1);
    let frame = r;
    match sv.mode {
        Mode::List => {
            let sunken = frame.inset(FIELD_PAD);
            let overflows = list_flow(sv, sunken, cm.text, fitted)
                .widths
                .iter()
                .sum::<i32>()
                > sunken.width;
            let (body, hscroll) = if overflows {
                let h = (sunken.height - cm.scroll).max(0);
                let bar = Rect::new(sunken.x, sunken.y + h, sunken.width, cm.scroll);
                (Rect::new(sunken.x, sunken.y, sunken.width, h), Some(bar))
            } else {
                (sunken, None)
            };
            // The bar's height comes off the rows, which can push entries into another column: the range is the columns `body` holds.
            let flow = list_flow(sv, body, cm.text, fitted);
            let content_w = flow.widths.iter().sum();
            let left = scrollbar::held(sv.left, body.width, content_w);
            let row_h = list_cell(cm.text).h;
            let mut col_x = Vec::with_capacity(flow.widths.len() + 1);
            let mut x = flow.area.x - left;
            for w in &flow.widths {
                col_x.push(x);
                x += w;
            }
            col_x.push(x);
            let mut cells = Vec::with_capacity(sv.entries.len());
            for (k, run) in runs(&flow.starts, sv.entries.len()).enumerate() {
                for (j, _) in run.enumerate() {
                    let (col, row) = (flow.first_cols[k] + j / flow.rows, j % flow.rows);
                    let y = flow.area.y + row as i32 * row_h;
                    cells.push(Rect::new(col_x[col], y, flow.widths[col], row_h));
                }
            }
            let header_h = flow.area.y - body.y;
            let headers = (1..flow.starts.len())
                .map(|k| {
                    let (a, b) = (flow.first_cols[k], flow.first_cols[k + 1]);
                    let x = col_x[a].max(body.x);
                    Rect::new(x, body.y, (col_x[b] - x).max(0), header_h)
                })
                .collect();
            Layout {
                frame,
                body,
                cells,
                headers,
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
            // One rect per entry: a row scrolled out of view keeps its place above or below the body.
            let (cells, headers) = lv.slot_rects(&lv_lay);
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
                headers,
                hscroll: lv_lay.hscroll,
                vscroll: lv_lay.scrollbar,
                content: (lv_lay.total_w, lv.content_h(lv_lay.text)),
                max_top: lv.max_top(&lv_lay),
                controls: *cm,
            }
        }
        Mode::LargeThumbnails | Mode::Thumbnails | Mode::Tiles | Mode::Icons => {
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
    /// Calls to [`cell_parts`] on this thread.
    pub(crate) static PARTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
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
    /// [`column_widest`] of `order` for the last two rows per column and run starts asked: a
    /// layout asks for the field's rows and, under a scrollbar, one fewer.
    widest: RefCell<Vec<(WidestKey, Rc<[i32]>)>>,
    /// [`Fit::titles`]' last answer: the group titles and their bold widths.
    titled: RefCell<Option<Titled>>,
}

/// The rows per column and run starts a [`Fit::widest`] answer was asked for.
type WidestKey = (usize, Vec<usize>);
/// Group titles and their widths in bold.
type Titled = (Vec<String>, Rc<[i32]>);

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

    fn widest(&self, rows: usize, starts: &[usize]) -> Rc<[i32]> {
        let mut held = self.widest.borrow_mut();
        if let Some((_, w)) = (held.iter()).find(|((r, st), _)| *r == rows && st == starts) {
            return Rc::clone(w);
        }
        let w = column_widest(&self.order, rows, starts);
        if held.len() == 2 {
            held.remove(0);
        }
        held.push(((rows, starts.to_vec()), Rc::clone(&w)));
        w
    }

    /// Each of `groups`' titles measured in bold under the face, or none before a face is set.
    fn titles(&self, groups: &[Group]) -> Rc<[i32]> {
        let (Some((_, px)), Some(Measurer(text))) = (&self.face, &self.measurer) else {
            return Rc::from([]);
        };
        let mut held = self.titled.borrow_mut();
        if let Some((titles, w)) = held.as_ref()
            && titles.iter().eq(groups.iter().map(|g| &g.title))
        {
            return Rc::clone(w);
        }
        let w: Rc<[i32]> = (groups.iter())
            .map(|g| text.measure(&g.title, true, *px))
            .collect();
        let titles = groups.iter().map(|g| g.title.clone()).collect();
        *held = Some((titles, Rc::clone(&w)));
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
        let widest = |rows, starts: &[usize]| fit.widest(rows, starts);
        let titles = match fitted {
            true => fit.titles(&sv.groups),
            false => Rc::from([]),
        };
        let fitted = fitted.then_some(Fitted {
            widest: &widest,
            titles: &titles,
        });
        let lay = Rc::new(layout_in(sv, r, cm, fitted));
        *slot = Some((LayoutKey::of(sv, r, cm, serial), Rc::clone(&lay)));
        lay
    }
}
