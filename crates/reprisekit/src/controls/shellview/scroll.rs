use super::details::{details_in, with_details};
use super::{Layout, Mode, ShellView};
use crate::classic::widgets::{ScrollParts, scrollbar_parts, scrollbar_pos_at};
use crate::controls::listview;
use crate::controls::scrollbar::{self, PageScroll, Press};
use crate::controls::shellgrid;
use crate::pointer::{Axis, COLUMN_PX, WHEEL_ROWS};
use crate::raster::Rect;

/// Scrolls the focused cell into view, for a host to call after a pick made without a `Layout`,
/// as [`type_ahead`](super::type_ahead)'s.
pub fn follow(sv: &mut ShellView, lay: &Layout) {
    if let Some(i) = sv.selection.focus {
        ensure_visible(sv, i, lay);
    }
}

/// `sv.top` held to [`Layout::max_top`], as the view may have grown since the scroll.
pub fn top_in(sv: &ShellView, lay: &Layout) -> usize {
    sv.top.min(lay.max_top)
}

/// Does nothing when cell `i` is already inside `lay.body`.
pub fn ensure_visible(sv: &mut ShellView, i: usize, lay: &Layout) {
    let Some(&cell) = lay.cells.get(i) else {
        return;
    };
    let body = lay.body;
    sv.top = top_in(sv, lay);
    match sv.mode {
        Mode::List => {
            let by = PageScroll::reveal((body.x, body.right()), (cell.x, cell.right()));
            sv.left = (list_left(sv, lay) + by).max(0);
        }
        Mode::Details => {
            with_details(sv, lay, |lv, lv_lay| lv.reveal(i, lv_lay));
        }
        _ => {
            let by = PageScroll::reveal((body.y, body.bottom()), (cell.y, cell.bottom()));
            sv.top = sv.top.saturating_add_signed(by as isize);
            // The margin or the group's heading above the first row comes along.
            if by < 0 && cell.y == lay.cells[0].y {
                sv.top = 0;
            }
        }
    }
}

/// [`ensure_visible`], and Details sideways back to its name column.
pub fn show_name(sv: &mut ShellView, i: usize, lay: &Layout) {
    ensure_visible(sv, i, lay);
    if sv.mode == Mode::Details {
        sv.left = 0;
    }
}

/// Scroll cell `i` into view without picking it, for a reader's ScrollIntoView. True when it moved.
pub fn reveal(sv: &mut ShellView, i: usize, lay: &Layout) -> bool {
    let was = (top_in(sv, lay), list_left(sv, lay));
    ensure_visible(sv, i, lay);
    (sv.top, list_left(sv, lay)) != was
}

/// Scroll `by` steps: rows in Details, a cell's height per step in the icon
/// modes, and in List column edges sideways, as the bar's arrows step. `true` when the offset
/// moved.
pub fn scroll(sv: &mut ShellView, by: i32, lay: &Layout) -> bool {
    match sv.mode {
        Mode::List => list_step(sv, by, lay),
        Mode::Details => with_details(sv, lay, |lv, lv_lay| lv.scroll(by as i64, lv_lay)),
        _ => {
            let pitch = shellgrid::Grid::of(sv.mode, lay.controls.text).cell.1;
            icons_by(sv, i64::from(by) * i64::from(pitch), lay)
        }
    }
}

/// Moves an icon mode's rows by `px`, held to what overflows. True when they moved.
fn icons_by(sv: &mut ShellView, px: i64, lay: &Layout) -> bool {
    let from = top_in(sv, lay);
    sv.top = (from as i64 + px).clamp(0, lay.max_top as i64) as usize;
    sv.top != from
}

/// The wheel turned by `rows`, [`WHEEL_ROWS`] a notch: a notch moves the icon modes by one row of
/// cells and List by one column, its rows short of a notch kept for the next turn; Details takes
/// rows as [`scroll`] does.
pub fn wheel(sv: &mut ShellView, rows: i32, lay: &Layout) -> bool {
    match sv.mode {
        Mode::List => {
            let notches = sv.wheel.notches(rows);
            list_step(sv, notches, lay)
        }
        Mode::Details => scroll(sv, rows, lay),
        _ => {
            let pitch = shellgrid::Grid::of(sv.mode, lay.controls.text).cell.1;
            icons_by(sv, i64::from(rows) * i64::from(pitch) / i64::from(WHEEL_ROWS), lay)
        }
    }
}

/// Scroll `cols` columns sideways (right positive): List's columns as [`wheel`] steps them,
/// Details' [`COLUMN_PX`] a column; the icon modes never scroll sideways.
pub fn scroll_across(sv: &mut ShellView, cols: i32, lay: &Layout) -> bool {
    match sv.mode {
        Mode::List => {
            let notches = sv.wheel_across.notches(cols);
            list_step(sv, notches, lay)
        }
        _ => hscroll(sv, cols.saturating_mul(COLUMN_PX), lay),
    }
}

/// Scroll by a page of rows, as a click on the vertical track does; `true` when the offset moved.
pub fn page(sv: &mut ShellView, by: i32, lay: &Layout) -> bool {
    match sv.mode {
        Mode::Details => {
            let rows = details_in(sv, lay).1.rows.max(1) as i32;
            scroll(sv, by * rows, lay)
        }
        Mode::List => false,
        _ => {
            let pitch = shellgrid::Grid::of(sv.mode, lay.controls.text).cell.1.max(1);
            scroll(sv, by * (lay.body.height / pitch).max(1), lay)
        }
    }
}

/// A step of the bar along `axis`. True when the offset moved.
pub fn bar_by(sv: &mut ShellView, axis: Axis, by: Press, lay: &Layout) -> bool {
    match (axis, by) {
        (Axis::Vertical, Press::Lines(n)) => scroll(sv, n as i32, lay),
        (Axis::Vertical, Press::Pages(n)) => page(sv, n as i32, lay),
        (Axis::Horizontal, Press::Lines(n)) => hstep(sv, n as i32, lay),
        (Axis::Horizontal, Press::Pages(n)) => hpage(sv, n as i32, lay),
        (_, Press::Grab | Press::Nothing) => false,
    }
}

pub(super) fn list_hparts(sv: &ShellView, lay: &Layout, hb: Rect) -> ScrollParts {
    scrollbar_parts(
        hb,
        1,
        list_left(sv, lay) as usize,
        lay.body.width.max(0) as usize,
        lay.content.0.max(0) as usize,
        true,
        lay.controls.thumb_min,
    )
}

/// `sv.left` held to what overflows the body, as the view may have widened since the scroll.
pub(super) fn list_left(sv: &ShellView, lay: &Layout) -> i32 {
    scrollbar::held(sv.left, lay.body.width, lay.content.0)
}

/// `by` px, held to what overflows. The icon modes never scroll sideways.
pub fn hscroll(sv: &mut ShellView, by: i32, lay: &Layout) -> bool {
    match sv.mode {
        Mode::List => {
            let from = list_left(sv, lay);
            sv.left = scrollbar::held(from + by, lay.body.width, lay.content.0);
            sv.left != from
        }
        Mode::Details => with_details(sv, lay, |lv, lv_lay| lv.hscroll(by, lv_lay)),
        _ => false,
    }
}

/// One step sideways, as the bar's arrow takes it: to List's next column edge, or a nudge.
pub fn hstep(sv: &mut ShellView, dir: i32, lay: &Layout) -> bool {
    match sv.mode {
        Mode::List => list_step(sv, dir.signum(), lay),
        _ => hscroll(sv, dir.signum() * listview::NUDGE, lay),
    }
}

/// `cols` column edges, right positive: the columns' left edges and the content's end.
fn list_step(sv: &mut ShellView, cols: i32, lay: &Layout) -> bool {
    let (from, first) = (list_left(sv, lay), lay.cells.first().map_or(0, |c| c.x));
    let mut edges: Vec<i32> = lay.cells.iter().map(|c| c.x - first).collect();
    edges.dedup();
    edges.push(lay.content.0);
    let mut to = from;
    for _ in 0..cols.unsigned_abs() {
        let next = match cols > 0 {
            true => edges.iter().copied().find(|&e| e > to),
            false => edges.iter().rev().copied().find(|&e| e < to),
        };
        to = next.unwrap_or(to);
    }
    hscroll(sv, to - from, lay)
}

pub fn hpage(sv: &mut ShellView, by: i32, lay: &Layout) -> bool {
    hscroll(sv, by * lay.body.width, lay)
}

/// The horizontal thumb, grabbed `grab` px right of its left edge, dragged to pointer `x`.
pub fn drag_hthumb(sv: &mut ShellView, x: i32, grab: i32, lay: &Layout) -> bool {
    match sv.mode {
        Mode::List => {
            let Some(hb) = lay.hscroll else {
                return false;
            };
            let p = list_hparts(sv, lay, hb);
            let visible = lay.body.width.max(0) as usize;
            let total = lay.content.0.max(0) as usize;
            let left = scrollbar_pos_at(&p, x - grab, visible, total, true) as i32;
            let changed = left != sv.left;
            sv.left = left;
            changed
        }
        Mode::Details => with_details(sv, lay, |lv, lv_lay| {
            let left = lv.left_at(lv_lay, x, grab);
            let changed = left != lv.left;
            lv.left = left;
            changed
        }),
        _ => false,
    }
}

pub(super) fn icon_vparts(sv: &ShellView, lay: &Layout, vb: Rect) -> ScrollParts {
    scrollbar_parts(
        vb,
        1,
        top_in(sv, lay),
        lay.body.height.max(0) as usize,
        lay.content.1.max(0) as usize,
        false,
        lay.controls.thumb_min,
    )
}

/// The vertical thumb, grabbed `grab` px below its top, dragged to pointer `y`.
pub fn drag_thumb(sv: &mut ShellView, y: i32, grab: i32, lay: &Layout) -> bool {
    match sv.mode {
        Mode::List => false,
        Mode::Details => with_details(sv, lay, |lv, lv_lay| {
            let top = lv.top_at(lv_lay, y, grab);
            let changed = top != lv.top_in(lv_lay);
            lv.top = top;
            changed
        }),
        _ => {
            let Some(vb) = lay.vscroll else {
                return false;
            };
            let p = icon_vparts(sv, lay, vb);
            let visible = lay.body.height.max(0) as usize;
            let top = scrollbar_pos_at(&p, y - grab, visible, lay.content.1.max(0) as usize, false);
            let changed = top != top_in(sv, lay);
            sv.top = top;
            changed
        }
    }
}
