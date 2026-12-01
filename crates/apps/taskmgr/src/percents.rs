//! List rows whose percent columns, drawn as two digits ("07"), read with their unit ("7%").

use std::borrow::Cow;
use std::ops::{Deref, DerefMut};

use reprisekit::controls::listview::{Branch, Rows};
use reprisekit::raster::Canvas;
use reprisekit::theme::TextUnits;
use reprisekit::tr;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Percents<R> {
    pub rows: R,
    /// The columns drawn as two-digit percents.
    pub cols: Vec<usize>,
}

impl<R> Deref for Percents<R> {
    type Target = R;
    fn deref(&self) -> &R {
        &self.rows
    }
}

impl<R> DerefMut for Percents<R> {
    fn deref_mut(&mut self) -> &mut R {
        &mut self.rows
    }
}

impl<R: Rows> Rows for Percents<R> {
    fn len(&self) -> usize {
        self.rows.len()
    }
    fn icon(&self, row: usize) -> Option<&Canvas> {
        self.rows.icon(row)
    }
    fn cell(&self, row: usize, col: usize) -> Cow<'_, str> {
        self.rows.cell(row, col)
    }
    fn spoken(&self, row: usize, col: usize) -> Cow<'_, str> {
        let cell = self.rows.spoken(row, col);
        match cell.parse::<u64>() {
            Ok(n) if self.cols.contains(&col) => Cow::Owned(tr!("cell-percent", n = n)),
            _ => cell,
        }
    }
    fn icon_slot(&self, u: TextUnits) -> i32 {
        self.rows.icon_slot(u)
    }
    fn icon_in(&self, row: usize, slot: i32, s: i32) -> Option<&Canvas> {
        self.rows.icon_in(row, slot, s)
    }
    fn bar(&self, row: usize, col: usize) -> Option<f64> {
        self.rows.bar(row, col)
    }
    fn greyed(&self, row: usize) -> bool {
        self.rows.greyed(row)
    }
    fn branch(&self, row: usize) -> Option<Branch> {
        self.rows.branch(row)
    }
}
