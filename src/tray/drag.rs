//! A tray icon held by the left button, from the bar's row, the run a tray arrow opened, or the
//! hidden icons' flyout. A release on it activates it, unless the pointer went `desktop::DRAG_PX`
//! first (along the row from the bar, any way from the flyout): then the icon drags, drawn dimmed
//! on its bar, with a line in the row's gap it drops into. The release on the row moves it there
//! and keeps the new [`super::place::Order`]; a hidden icon dropped there shows from then on. A
//! shown icon released on the ^ cell, the tray arrow or the open run hides from then on, as a Hide
//! picked in Customize does. Escape, or a release anywhere else, leaves it where it was. Alt+Left
//! and Alt+Right move a focused icon by one cell ([`step`]).

use super::{Cell, MAX_ITEMS, Tray, cell_at, row_of};
use crate::compositor::State;
use crate::desktop::DRAG_PX;
use crate::input::{BTN_LEFT, Interaction};
use crate::taskbarview::Bar;
use reprisekit::controls::traycustomize::Behaviour;
use reprisekit::taskbar::{TaskbarHit, TrayDrag};
use reprisescene::TreeId;
use smithay::utils::{Logical, Point};
use std::ops::Range;

/// The item a left press holds, where it was pressed, and whether it was hidden then: a drop
/// shows or hides what the press took, even if the item's status changes during the drag.
pub struct Held {
    id: String,
    from: Source,
    hidden: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// A cell of the bar: the row, or the run a tray arrow opened.
    Bar,
    Flyout,
}

/// What a release does with the held item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Drop {
    /// Into the row before tray cell `gap`.
    Gap(usize),
    Hide,
}

/// The left press on item `id`, in a cell of `bar` or of the flyout over it.
pub fn press(state: &mut State, bar: TreeId, id: String, from: Source) {
    let Some(tray) = state.tray.as_mut() else {
        return;
    };
    let hidden = !tray.shown().iter().any(|i| i.id == id);
    tray.held = Some(Held { id, from, hidden });
    let p = state.pointer_location();
    state.interaction = Interaction::TrayPress {
        bar,
        p0: (p.x, p.y),
        dragging: false,
    };
}

/// The pointer moved while an icon is held: past the drag distance the drag starts, and the line
/// follows the gap under the pointer.
pub fn moved(state: &mut State, bar: TreeId, p0: (f64, f64), dragging: bool) {
    let p = state.pointer_location();
    let Some(b) = state.bar(bar) else {
        return;
    };
    let (dx, dy) = (p.x - p0.0, p.y - p0.1);
    let far = match state.tray.as_ref().and_then(|t| t.held.as_ref()) {
        Some(Held {
            from: Source::Flyout,
            ..
        }) => dx.abs().max(dy.abs()),
        _ => b.layout.quick_drag(dx, dy),
    };
    if !dragging && far < f64::from(DRAG_PX) {
        return;
    }
    state.interaction = Interaction::TrayPress {
        bar,
        p0,
        dragging: true,
    };
    if let Some(b) = state.bar(bar)
        && (drawn(state, b) != b.tray_drag || hides(state, b) != b.tray_drop_hides)
    {
        state.redraw_taskbar(bar);
    }
}

/// What bar `b` draws of a drag: the held icon's cell and the gap under the pointer, while the
/// left button drags an icon over `b`. Each draw takes it again, so the line and the dimmed icon
/// follow a row that changes under a still pointer.
pub fn drawn(state: &State, b: &Bar) -> Option<TrayDrag> {
    let p = dragging_over(state, b)?;
    let id = &state.tray.as_ref()?.held.as_ref()?.id;
    let gap = match target(state, b, p) {
        Some(Drop::Gap(g)) => Some(g),
        _ => None,
    };
    Some(TrayDrag {
        cell: cell_of(state, b, id),
        gap,
    })
}

/// Whether a release now would hide the icon dragged over bar `b`: its ^ cell or arrow draws held.
pub fn hides(state: &State, b: &Bar) -> bool {
    dragging_over(state, b).is_some_and(|p| target(state, b, p) == Some(Drop::Hide))
}

/// The pointer, while the left button drags an icon over bar `b`.
fn dragging_over(state: &State, b: &Bar) -> Option<Point<f64, Logical>> {
    match state.interaction {
        Interaction::TrayPress {
            bar,
            dragging: true,
            ..
        } if bar == b.tree => Some(state.pointer_location()),
        _ => None,
    }
}

/// The left button let go: a drag drops the icon where the pointer is, else the icon activates if
/// the pointer is still on it.
pub fn release(state: &mut State, bar: TreeId, dragging: bool) {
    let p = state.pointer_location();
    let to = state.bar(bar).and_then(|b| target(state, b, p));
    let Some(held) = end(state, bar) else {
        return;
    };
    if !dragging {
        activate(state, bar, held, p);
        return;
    }
    match to {
        Some(Drop::Gap(gap)) => {
            let Some(gap) = state.bar(bar).map(|b| shown_gap(state, b, gap)) else {
                return;
            };
            drop_at(state, &held.id, gap, held.hidden);
        }
        Some(Drop::Hide) => {
            pick(state, &held.id, Behaviour::Hide);
        }
        None => {}
    }
}

/// A release that did not drag: the item activates if the pointer is still on its cell.
fn activate(state: &mut State, bar: TreeId, held: Held, p: Point<f64, Logical>) {
    if held.from == Source::Flyout {
        crate::trayflyout::release(state, &held.id);
        return;
    }
    let Some(b) = state.bar(bar) else {
        return;
    };
    let cell =
        cell_of(state, b, &held.id).filter(|&c| state.bar_hit(b, p.x, p.y) == TaskbarHit::Tray(c));
    if let Some(cell) = cell {
        // The item's popup maps after the release: the auto-hidden bar waits for it from here.
        let output = b.output.clone();
        crate::autohideview::tray_pressed(state, &output);
        super::pointer::click(state, bar, cell, BTN_LEFT);
    }
}

/// Escape, another button or the bar going away ends the press: nothing moves or activates.
pub fn cancel(state: &mut State, bar: TreeId) {
    end(state, bar);
}

/// Alt+Left (`by` -1) or Alt+Right (+1) on tray cell `cell` of `bar`, which has the keyboard:
/// an item's icon, with the icons sharing its key, moves past the next other icon. None if `cell`
/// shows no item; else the cell the icon is in, moved or at the end of the row, or `cell` once it
/// folded for want of room.
pub fn step(state: &mut State, bar: TreeId, cell: usize, by: isize) -> Option<usize> {
    let Some(Cell::Item(i)) = cell_at(state, bar, cell) else {
        return None;
    };
    let shown = state.tray.as_ref()?.shown();
    let key = &shown.get(i)?.key;
    let mut to = i;
    loop {
        match to.checked_add_signed(by).filter(|&k| k < shown.len()) {
            Some(k) if shown[k].key == *key => to = k,
            Some(k) => break to = k,
            None => return Some(cell),
        }
    }
    let id = shown[i].id.clone();
    drop_at(state, &id, if to > i { to + 1 } else { to }, false);
    cell_of(state, state.bar(bar)?, &id).or(Some(cell))
}

/// Ends the press on `bar`, taking its line down. The held item, if one was held.
fn end(state: &mut State, bar: TreeId) -> Option<Held> {
    let held = state.tray.as_mut()?.held.take();
    if (state.bar(bar)).is_some_and(|b| b.tray_drag.is_some() || b.tray_drop_hides) {
        state.redraw_taskbar(bar);
    }
    held
}

/// The cells of bar `b`'s tray that show items.
fn item_cells(state: &State, b: &Bar) -> Range<usize> {
    let Range { start, end } = row_of(state, &b.layout).item_cells();
    start..end.min(b.layout.tray.len()).max(start)
}

/// The gap of the shown items, folded ones too, that gap `gap` of bar `b`'s tray cells is.
fn shown_gap(state: &State, b: &Bar, gap: usize) -> usize {
    let row = row_of(state, &b.layout);
    let before = gap.checked_sub(1).and_then(|c| row.at(c));
    match (row.at(gap), before) {
        (Some(Cell::Item(i)), _) => i,
        (_, Some(Cell::Item(i))) => i + 1,
        _ => state.tray.as_ref().map_or(0, |t| t.shown().len()),
    }
}

/// The cell of bar `b` showing item `id`, in the row or the open run.
fn cell_of(state: &State, b: &Bar, id: &str) -> Option<usize> {
    let tray = state.tray.as_ref()?;
    let row = row_of(state, &b.layout);
    (0..b.layout.tray.len()).find(|&c| tray.item_at(&row, c).is_some_and(|i| i.id == id))
}

/// What a release at `p` over bar `b` does with the held item. With overflow on, a shown item hides
/// on the ^ cell, the tray arrow or a cell of the open run; any item drops into a gap of the row,
/// except the gaps either side of a shown item's own cell, where a drop moves nothing.
fn target(state: &State, b: &Bar, p: Point<f64, Logical>) -> Option<Drop> {
    let tray = state.tray.as_ref()?;
    let held = tray.held.as_ref()?;
    tray.item(&held.id)?;
    let on_hidden = match state.bar_hit(b, p.x, p.y) {
        TaskbarHit::Chevron => true,
        TaskbarHit::Tray(c) => c < b.layout.tray_hidden,
        _ => false,
    };
    if on_hidden {
        let hides = !held.hidden && super::overflow_enabled(&state.config);
        return hides.then_some(Drop::Hide);
    }
    let cells = item_cells(state, b);
    let (x, y) = state.bar_local(b, p.x, p.y);
    if cells.is_empty() {
        // No icon on the row: anywhere in the well drops before the built-in cells.
        return b
            .layout
            .notification
            .contains(x, y)
            .then_some(Drop::Gap(cells.start));
    }
    let own = cell_of(state, b, &held.id).filter(|c| cells.contains(c));
    let gap = b.layout.tray_gap(x, y, cells)?;
    (own.is_none_or(|c| gap != c && gap != c + 1)).then_some(Drop::Gap(gap))
}

/// Whether bar `b` offers its ^ cell or tray arrow for the drag alone (`TaskbarCounts::hide_offer`):
/// a shown icon of its row is dragged with overflow on, so a drop there can hide it even while
/// nothing is hidden yet.
pub fn offers_hide(state: &State, b: &Bar) -> bool {
    let held = state.tray.as_ref().and_then(|t| t.held.as_ref());
    super::overflow_enabled(&state.config)
        && dragging_over(state, b).is_some()
        && held.is_some_and(|h| !h.hidden)
}

/// Drops item `id` into gap `gap` of the shown items (0 before the first) and keeps the order. An
/// item that was `hidden` shows from then on.
fn drop_at(state: &mut State, id: &str, gap: usize, hidden: bool) {
    let Some(tray) = state.tray.as_mut() else {
        return;
    };
    if reorder(tray, id, gap)
        && let Some(read) = crate::state::Read::of(state.persisted.as_ref())
    {
        crate::state::save_tray_order(read, &tray.order);
    }
    if hidden {
        pick(state, id, Behaviour::Show);
    } else {
        state.redraw_taskbars();
        crate::access::touch(state);
    }
}

/// Item `id`'s program takes Customize choice `b`.
fn pick(state: &mut State, id: &str, b: Behaviour) {
    let Some(key) = (state.tray.as_ref()).and_then(|t| Some(t.item(id)?.key.clone())) else {
        return;
    };
    super::customize::pick(state, key, b);
}

/// [`drop_at`]'s move on the tray alone: item `id`, on the row or not, goes between the shown
/// items either side of gap `gap`. True if the order changed.
pub(super) fn reorder(tray: &mut Tray, id: &str, gap: usize) -> bool {
    let shown = &tray.items[..tray.items.len().min(MAX_ITEMS)];
    let from = shown.iter().position(|i| i.id == id);
    if from.is_some_and(|f| gap == f || gap == f + 1) || gap > shown.len() {
        return false;
    }
    let Some(key) = tray.item(id).map(|i| i.key.clone()) else {
        return false;
    };
    // Items of one program share its key and stay together: the neighbours are other keys.
    let other = |i: &&super::TrayItem| i.key != key;
    let before = shown[gap..].iter().find(other).map(|i| i.key.as_str());
    let after = shown[..gap]
        .iter()
        .rev()
        .find(other)
        .map(|i| i.key.as_str());
    if before.is_none() && after.is_none() {
        return false;
    }
    if !tray.order.move_key(&key, before, after) {
        return false;
    }
    tray.order.sort(&mut tray.items);
    tray.order.sort(&mut tray.hidden);
    true
}

#[cfg(test)]
mod tests;
