//! The desktop spans the outputs in the layout. Each holds a grid of its own over its usable
//! area, in logical px, and draws its icons at its own scale. The rules:
//! - An icon's saved cell is a column and row on one output, named by its monitor id with its
//!   connector (`State::saved_monitors`) in `screens`, and found again tolerantly
//!   ([`crate::outputset::find_monitor`]). An icon with no output on record (one saved
//!   before the desktop spanned outputs, or never placed) stands on the primary output.
//! - An icon whose output is not in the layout (unplugged, swapped for another monitor, a lid
//!   shut) stands on the primary: in its saved column and row when that cell is free once the
//!   primary's own icons have theirs, else in the free cell nearest it, or flowing into the free
//!   cells when it has none or the primary's grid lacks it. Its saved cell and output stay as they
//!   were, so it goes back when that output returns. Arrange Icons By and Auto Arrange are the
//!   exception at the console: they move such icons onto the primary for good.
//! - Icons past the end of an output's grid flow on into the next output's free cells, unpinned.
//! - Layout, Arrange Icons By and Auto Arrange run on each output alone; arranging keeps each
//!   icon's output. A drop, a paste or a New item lands on the output under the pointer or the
//!   menu.
//! - The arrow keys pick the nearest icon in a 90-degree cone over the whole layout
//!   ([`crate::desktop::move_selection`]): Right from an output's last column reaches the nearest
//!   icon on the output to its right. Home, End and type-ahead read down the columns, left to
//!   right across the layout.
//! - A copy of another output (mirroring) holds no icons, nor does an output of the other side
//!   while a remote session holds the desktop. The remote primary goes by the console primary's
//!   monitor id, so its icons keep their cells there and an icon placed there keeps that id.

#[cfg(test)]
mod tests;

use smithay::output::Output;

use crate::{
    compositor::State,
    desktop,
    outputset::MonitorId,
    raster::{Rect, Target},
};

/// A desktop cell: a column and row of one output's grid. `None` is the primary output.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct DeskCell {
    pub screen: Option<MonitorId>,
    pub cell: (i32, i32),
}

impl From<(i32, i32)> for DeskCell {
    fn from(cell: (i32, i32)) -> DeskCell {
        DeskCell { screen: None, cell }
    }
}

/// An output the icons stand on.
#[derive(Clone, Debug)]
pub(crate) struct Desk {
    pub screen: MonitorId,
    pub output: Output,
    /// Its usable area, in layout px.
    pub area: Rect,
    pub scale: i32,
    /// The target its cells draw for; `scale` is `target.scale()`.
    pub target: Target,
}

/// The desk `screen` names among `desks` ([`crate::outputset::find_monitor`]), the primary (the
/// first) for `None` or an output that is gone; with it whether the desk is the one asked for.
pub(crate) fn desk_of(desks: &[Desk], screen: Option<&MonitorId>) -> Option<(usize, bool)> {
    let monitors = || desks.iter().map(|d| (&d.output, d.screen.0.as_str()));
    match screen.and_then(|s| crate::outputset::find_monitor(&s.0, monitors())) {
        Some(k) => Some((k, true)),
        None => (!desks.is_empty()).then_some((0, screen.is_none())),
    }
}

/// The usable area of the desk holding `cell`'s origin, in layout px from that origin: the room a
/// rename box stays in. None for a cell past the end of the last desk's grid.
pub(crate) fn rename_room(desks: &[Desk], cell: Rect) -> Option<Rect> {
    let area = desks.iter().find(|d| d.area.contains(cell.x, cell.y))?.area;
    Some(Rect::new(
        area.x - cell.x,
        area.y - cell.y,
        area.width,
        area.height,
    ))
}

/// Whether saved ids `a` and `b` name one output: the same desk among `desks`
/// ([`crate::outputset::find_monitor`]), so an id saved before ids carried the connector and one
/// saved after agree; for an output not in the layout, the same id.
pub(crate) fn same_screen(desks: &[Desk], a: &MonitorId, b: &MonitorId) -> bool {
    let monitors = || desks.iter().map(|d| (&d.output, d.screen.0.as_str()));
    let find = |s: &MonitorId| crate::outputset::find_monitor(&s.0, monitors());
    match (find(a), find(b)) {
        (Some(x), Some(y)) => x == y,
        (None, None) => a == b,
        _ => false,
    }
}

impl State {
    /// The outputs the icons stand on, the primary first, then the rest left to right and top to
    /// bottom. An output overlapping one listed before it holds none.
    pub(crate) fn desks(&self) -> Vec<Desk> {
        let remote = crate::console::remote_side(self);
        let primary = self.first_output();
        let monitors = self.saved_monitors();
        let console = (remote.then(|| self.console_primary()).flatten()).and_then(|c| {
            monitors
                .iter()
                .find(|(o, _)| *o == c)
                .map(|(_, id)| id.clone())
        });
        let mut desks: Vec<Desk> = (monitors.into_iter())
            .filter(|(o, _)| {
                crate::virtualout::is_remote(o) == remote && self.copy_source(o).is_none()
            })
            .map(|(o, id)| {
                let target = self.target_at(Some(&o));
                Desk {
                    area: self.usable_area(Some(&o)),
                    scale: target.scale(),
                    target,
                    screen: id,
                    output: o,
                }
            })
            .filter(|d| !d.area.is_empty())
            .collect();
        desks.sort_by_key(|d| (primary.as_ref() != Some(&d.output), d.area.x, d.area.y));
        let mut kept: Vec<Desk> = Vec::with_capacity(desks.len());
        for d in desks {
            if !kept.iter().any(|k| k.area.intersects(d.area)) {
                kept.push(d);
            }
        }
        if let (Some(id), Some(first)) = (console, kept.first_mut())
            && primary.as_ref() == Some(&first.output)
        {
            first.screen = id;
        }
        kept
    }

    /// The icon sizes in device px the desks draw at, one per scale, smallest first.
    pub(crate) fn desk_icon_sizes(&self) -> Vec<i32> {
        let mut pxs: Vec<i32> = (self.desks().iter())
            .map(|d| desktop::ICON_PX * d.scale)
            .collect();
        pxs.sort_unstable();
        pxs.dedup();
        pxs
    }

    /// The desk under (`x`, `y`), if any.
    pub(crate) fn desk_at(&self, x: i32, y: i32) -> Option<Desk> {
        self.desks().into_iter().find(|d| d.area.contains(x, y))
    }

    /// The cell under (`x`, `y`) on the desk there, else the primary's nearest cell; None with no
    /// desk.
    pub(crate) fn desk_cell_at(&self, x: i32, y: i32) -> Option<DeskCell> {
        let desks = self.desks();
        let desk = (desks.iter().find(|d| d.area.contains(x, y))).or(desks.first())?;
        Some(self.cell_on_desk(desk, x, y))
    }

    /// The cell of `desk`'s grid under (`x`, `y`), or the nearest one.
    pub(crate) fn cell_on_desk(&self, desk: &Desk, x: i32, y: i32) -> DeskCell {
        DeskCell {
            screen: Some(desk.screen.clone()),
            cell: desktop::cell_at(self.desktop_grid(), desk.area, x, y),
        }
    }
}
