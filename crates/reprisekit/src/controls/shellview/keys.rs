use super::details::with_details;
use super::scroll::ensure_visible;
use super::{Layout, Mode, ShellView};
use crate::controls::iconview::{self, IconMove};
use crate::selection::Mods;

/// Move the focus by `dir` (`iconview::move_selection`'s rule: the nearest
/// cell in a 90-degree cone), let `mods` decide the selection, then scroll it
/// into view; `true` when the focus or the selection moved. Details uses `details_step`.
/// A plain arrow on a focus whose box was not drawn yet, with nothing selected, selects it
/// instead of leaving an entry the user could not see had the focus.
pub fn step(sv: &mut ShellView, dir: IconMove, lay: &Layout, mods: Mods) -> bool {
    let arrow = !matches!(dir, IconMove::Home | IconMove::End);
    if arrow
        && !mods.shift
        && !mods.ctrl
        && !sv.focus_ring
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
    let next = iconview::move_selection(sv.selection.focus, &lay.cells, dir);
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

/// Details' arm of `step`: Up/Down move a row, Home/End jump to the ends, Left/Right do nothing.
fn details_step(sv: &mut ShellView, dir: IconMove, lay: &Layout, mods: Mods) -> bool {
    let row_step = match dir {
        IconMove::Up => -1,
        IconMove::Down => 1,
        IconMove::Home => i64::MIN / 2,
        IconMove::End => i64::MAX / 2,
        IconMove::Left | IconMove::Right => return false,
    };
    with_details(sv, lay, |lv, lv_lay| lv.step(row_step, lv_lay, mods))
}

/// Select the entry [`TypeAhead::find_in`](crate::selection::TypeAhead::find_in) picks for `ch`;
/// `true` when something matched.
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
