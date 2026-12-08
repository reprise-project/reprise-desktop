//! A tray icon held by the left button. A release on it activates it, unless the pointer went
//! `desktop::DRAG_PX` along the row first: then the icon drags along the row, drawn dimmed, with
//! a line in the gap it drops into. The release on the row moves it there and keeps the new
//! [`super::place::Order`]; Escape, or a release off the row, leaves it where it was. Alt+Left
//! and Alt+Right move a focused icon by one cell ([`step`]).

use super::{Cell, MAX_ITEMS, Tray, cell_at, leading};
use crate::compositor::State;
use crate::desktop::DRAG_PX;
use crate::input::{BTN_LEFT, Interaction};
use crate::taskbarview::Bar;
use reprisekit::taskbar::{TaskbarHit, TrayDrag};
use reprisescene::TreeId;
use smithay::utils::{Logical, Point};
use std::ops::Range;

/// The left press on item `id`, in a cell of `bar`.
pub(super) fn press(state: &mut State, bar: TreeId, id: String) {
    let Some(tray) = state.tray.as_mut() else {
        return;
    };
    tray.held = Some(id);
    let p = state.pointer_location();
    state.interaction = Interaction::TrayPress {
        bar,
        p0: (p.x, p.y),
        dragging: false,
    };
}

/// The pointer moved while an icon is held: past the drag distance along the row the drag
/// starts, and the line follows the gap under the pointer.
pub fn moved(state: &mut State, bar: TreeId, p0: (f64, f64), dragging: bool) {
    let p = state.pointer_location();
    let Some(b) = state.bar(bar) else {
        return;
    };
    if !dragging && b.layout.quick_drag(p.x - p0.0, p.y - p0.1) < f64::from(DRAG_PX) {
        return;
    }
    state.interaction = Interaction::TrayPress {
        bar,
        p0,
        dragging: true,
    };
    if let Some(b) = state.bar(bar)
        && drawn(state, b) != b.tray_drag
    {
        state.redraw_taskbar(bar);
    }
}

/// What bar `b` draws of a drag: the held icon's cell and the gap under the pointer, while the
/// left button drags an icon of `b`'s row. Each draw takes it again, so the line and the dimmed
/// icon follow a row that changes under a still pointer.
pub fn drawn(state: &State, b: &Bar) -> Option<TrayDrag> {
    match state.interaction {
        Interaction::TrayPress {
            bar,
            dragging: true,
            ..
        } if bar == b.tree => drag_at(state, b, state.pointer_location()),
        _ => None,
    }
}

/// The left button let go: a drag drops the icon into the gap under the pointer, else the icon
/// activates if the pointer is still on it.
pub fn release(state: &mut State, bar: TreeId, dragging: bool) {
    let p = state.pointer_location();
    let gap = (state.bar(bar)).and_then(|b| drag_at(state, b, p)?.gap);
    let Some(id) = end(state, bar) else {
        return;
    };
    if !dragging {
        let Some(b) = state.bar(bar) else {
            return;
        };
        let cell =
            cell_of(state, b, &id).filter(|&c| state.bar_hit(b, p.x, p.y) == TaskbarHit::Tray(c));
        if let Some(cell) = cell {
            // The item's popup maps after the release: the auto-hidden bar waits for it from here.
            let output = b.output.clone();
            crate::autohideview::tray_pressed(state, &output);
            super::pointer::click(state, bar, cell, BTN_LEFT);
        }
        return;
    }
    if let Some((gap, b)) = gap.zip(state.bar(bar)) {
        let cells = item_cells(state, b);
        drop_at(state, &id, gap - cells.start);
    }
}

/// Escape, another button or the bar going away ends the press: nothing moves or activates.
pub fn cancel(state: &mut State, bar: TreeId) {
    end(state, bar);
}

/// Alt+Left (`by` -1) or Alt+Right (+1) on tray cell `cell` of `bar`, which has the keyboard:
/// an item's icon, with the icons sharing its key, moves past the next other icon. None if `cell`
/// shows no item; else the cell the icon is in, moved or at the end of the row.
pub fn step(state: &mut State, bar: TreeId, cell: usize, by: isize) -> Option<usize> {
    let Cell::Item(i) = cell_at(state, bar, cell) else {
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
    drop_at(state, &id, if to > i { to + 1 } else { to });
    cell_of(state, state.bar(bar)?, &id)
}

/// Ends the press on `bar`, taking its line down. The held item's id, if one was held.
fn end(state: &mut State, bar: TreeId) -> Option<String> {
    let id = state.tray.as_mut()?.held.take();
    if state.bar(bar).is_some_and(|b| b.tray_drag.is_some()) {
        state.redraw_taskbar(bar);
    }
    id
}

/// The cells of bar `b`'s tray that show items.
fn item_cells(state: &State, b: &Bar) -> Range<usize> {
    let start = b.layout.tray_hidden + leading(state);
    let shown = state.tray.as_ref().map_or(0, |t| t.shown().len());
    let laid = b.layout.tray.len();
    start..(start + shown).min(laid).max(start)
}

/// The cell of bar `b` showing item `id`.
fn cell_of(state: &State, b: &Bar, id: &str) -> Option<usize> {
    let cells = item_cells(state, b);
    let i = state
        .tray
        .as_ref()?
        .shown()
        .iter()
        .position(|t| t.id == id)?;
    Some(cells.start + i).filter(|c| cells.contains(c))
}

/// The held icon's cell, and the gap of the row the pointer at `p` is over; no gap next to the
/// held icon, where a drop moves nothing.
fn drag_at(state: &State, b: &Bar, p: Point<f64, Logical>) -> Option<TrayDrag> {
    let id = state.tray.as_ref()?.held.as_deref()?;
    let cell = cell_of(state, b, id)?;
    let (x, y) = state.bar_local(b, p.x, p.y);
    let gap =
        (b.layout.tray_gap(x, y, item_cells(state, b))).filter(|&g| g != cell && g != cell + 1);
    Some(TrayDrag { cell, gap })
}

/// Drops item `id` into gap `gap` of the shown items (0 before the first) and keeps the order.
fn drop_at(state: &mut State, id: &str, gap: usize) {
    let Some(tray) = state.tray.as_mut() else {
        return;
    };
    if !reorder(tray, id, gap) {
        return;
    }
    if let Some(read) = crate::state::Read::of(state.persisted.as_ref()) {
        crate::state::save_tray_order(read, &tray.order);
    }
    state.redraw_taskbars();
    crate::access::touch(state);
}

/// [`drop_at`] on the tray alone: true if the order changed.
pub(super) fn reorder(tray: &mut Tray, id: &str, gap: usize) -> bool {
    let shown = &tray.items[..tray.items.len().min(MAX_ITEMS)];
    let Some(from) = shown.iter().position(|i| i.id == id) else {
        return false;
    };
    if gap == from || gap == from + 1 || gap > shown.len() {
        return false;
    }
    let key = shown[from].key.clone();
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
