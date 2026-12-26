use super::details::with_details;
use super::scroll::ensure_visible;
use super::{Layout, Mode, ShellView};
use crate::controls::iconview;
use crate::gridstep::Step;
use crate::pointer::Axis;
use crate::raster::Rect;
use crate::selection::Mods;

/// Moves the focus by `dir`, lets `mods` decide the selection and scrolls it into view; true when
/// the focus or the selection moved. In Thumbnails Left and Right are the previous and next item,
/// across row ends. With nothing selected, a plain arrow selects a focus not yet drawn or placed by
/// the list.
pub fn step(sv: &mut ShellView, dir: Step, lay: &Layout, mods: Mods) -> bool {
    let arrow = matches!(dir, Step::Up | Step::Down | Step::Left | Step::Right);
    if arrow
        && !mods.shift
        && !mods.ctrl
        && (!sv.focus_ring || sv.selection.placed)
        && sv.selection.set.is_empty()
        && let Some(focus) = sv.selection.focus
    {
        sv.selection.move_focus(focus, Mods::default());
        sv.focus_ring = true;
        ensure_visible(sv, focus, lay);
        return true;
    }
    if matches!(sv.mode, Mode::Details) {
        return details_step(sv, dir, lay, mods);
    }
    let focus = sv.selection.focus;
    let next = match dir {
        Step::PageUp | Step::PageDown => {
            let (page, axis) = match sv.mode {
                Mode::List => (lay.body.width, Axis::Horizontal),
                _ => (lay.body.height, Axis::Vertical),
            };
            iconview::move_page(focus, &lay.cells, dir == Step::PageDown, page, axis)
        }
        Step::Left | Step::Right if sv.mode == Mode::List => {
            list_across(focus, &lay.cells, dir == Step::Right)
        }
        Step::Left if sv.mode.frames() && focus.is_some() => focus.map(|i| i.saturating_sub(1)),
        Step::Right if sv.mode.frames() && focus.is_some() => {
            focus.map(|i| (i + 1).min(lay.cells.len().saturating_sub(1)))
        }
        _ => iconview::move_selection(focus, &lay.cells, dir),
    };
    // An arrow that finds no cell past an unselected focus selects the focus, as Details does.
    let stays = next == sv.selection.focus && next.is_some_and(|i| !sv.selection.is(i));
    if next == sv.selection.focus && !stays {
        return false;
    }
    let Some(to) = next else { return false };
    sv.selection.move_focus(to, mods);
    sv.focus_ring = true;
    ensure_visible(sv, to, lay);
    true
}

/// The next column's nearest row, as a short last column of a group can end above the focus.
fn list_across(focus: Option<usize>, cells: &[Rect], right: bool) -> Option<usize> {
    let from = focus.and_then(|i| cells.get(i));
    let ahead = |c: &Rect, f: &Rect| if right { c.x > f.x } else { c.x < f.x };
    if from.is_some_and(|f| !cells.iter().any(|c| ahead(c, f))) {
        return focus;
    }
    iconview::move_page(focus, cells, right, 0, Axis::Horizontal)
}

fn details_step(sv: &mut ShellView, dir: Step, lay: &Layout, mods: Mods) -> bool {
    if matches!(dir, Step::Left | Step::Right) {
        return false;
    }
    with_details(sv, lay, |lv, lv_lay| {
        let page = lv_lay.rows.max(1) as i64;
        let row_step = match dir {
            Step::Up => -1,
            Step::Down => 1,
            Step::PageUp => -page,
            Step::PageDown => page,
            Step::First => i64::MIN / 2,
            Step::Last => i64::MAX / 2,
            Step::Left | Step::Right => return false,
        };
        lv.step(row_step, lv_lay, mods)
    })
}

/// True when something matched.
pub fn type_ahead(sv: &mut ShellView, ch: char) -> bool {
    let names = sv.entries.iter().map(|e| e.name.as_str());
    match sv.typed.find_in(names, &sv.selection, ch) {
        Some(i) => {
            sv.selection.set_only(Some(i));
            true
        }
        None => false,
    }
}
