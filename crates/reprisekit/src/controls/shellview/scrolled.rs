//! What a scroll changes in the picture of a view: the cells that stay in it move, and the rest of
//! it draws anew.

use super::access::cells_area;
use super::{Layout, Lights, Mode, ShellView};
use crate::controls::listview;
use crate::controls::shellgrid;
use crate::raster::{Rect, Scrolled};

/// Where a view is scrolled to and how it is lit: [`ShellView::place`] before an event,
/// [`ShellView::scrolled`] after it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    mode: Mode,
    /// What the cells scroll in.
    area: Rect,
    bars: [Option<Rect>; 2],
    content: (i32, i32),
    /// The first entry's cell, which every scroll moves but Details' sideways one.
    first: Rect,
    left: i32,
    lights: Lights,
}

impl ShellView {
    pub fn place(&self, lay: &Layout) -> Place {
        let mut area = cells_area(self, lay);
        if let Some(bar) = lay.vscroll {
            area.width = area.width.min(bar.x - area.x);
        }
        Place {
            mode: self.mode,
            area,
            bars: [lay.vscroll, lay.hscroll],
            content: lay.content,
            first: lay.cells.first().copied().unwrap_or_default(),
            left: match self.mode {
                Mode::Details => self.left,
                _ => 0,
            },
            lights: self.lights(),
        }
    }

    /// What moved since the picture given at `was`, and the rects, logical px, that draw anew.
    /// `None` when all of it does. Only the scroll and the lights may have changed since.
    pub fn scrolled(&self, lay: &Layout, was: &Place) -> Option<(Scrolled, Vec<Rect>)> {
        let now = self.place(lay);
        let overlaid = self.edit.is_some()
            || self.marquee.is_some()
            || self.moving.is_some()
            || self.note.is_some()
            || self.drop_target.is_some();
        let stands = Place {
            first: was.first,
            lights: was.lights,
            ..now
        };
        let (dx, dy) = (now.first.x - was.first.x, now.first.y - was.first.y);
        if overlaid || stands != *was || (dx == 0) == (dy == 0) {
            return None;
        }
        let across = dx != 0;
        let along = |r: Rect| match across {
            true => (r.x, r.right()),
            false => (r.y, r.bottom()),
        };
        let area = now.area;
        let part = |from: i32, to: i32| match across {
            true => Rect::new(from, area.y, to - from, area.height),
            false => Rect::new(area.x, from, area.width, to - from),
        };
        let u = lay.controls.text;
        // How far ink runs past a cell into the next one.
        let slack = u.len(match self.mode {
            Mode::List | Mode::Details => listview::ROW_H,
            _ => shellgrid::DRAWS_PAST,
        });
        // List keeps a heading at the edge while its columns pass.
        let sticky = lay.headers.first().filter(|_| self.mode == Mode::List);
        // The px between `low` and `high` show cells that stood whole in the area and still do: one
        // that is cut draws its box to the edge, and Details leaves out a row that does not fit.
        let (start, end) = along(area);
        let (first, last) = (start + (dx + dy).max(0), end + (dx + dy).min(0));
        let (mut low, mut high) = (first, last);
        let headings = lay.headers.iter().filter(|_| sticky.is_none());
        for (from, to) in lay.cells.iter().chain(headings).map(|r| along(*r)) {
            if from < first {
                low = low.max(to + slack);
            }
            if to > last {
                high = high.min(from - slack);
            }
        }
        if (high - low) * 3 < end - start {
            return None;
        }
        let mut rects = vec![part(start, low), part(high, end)];
        rects.extend(sticky.map(|h| Rect::new(area.x, h.y, area.width, h.height)));
        rects.extend(now.bars[usize::from(across)]);
        // The ring's dots go by their place on the canvas.
        let ringed = self.selection.focus.filter(|_| self.focus_ring);
        rects.extend(ringed.and_then(|i| Some(lay.cells.get(i)?.intersect(&area))));
        rects.extend(self.relit(lay, was.lights));
        rects.retain(|r| !r.is_empty());
        Some((Scrolled { area, dx, dy }, rects))
    }
}
