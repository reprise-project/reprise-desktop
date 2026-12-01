//! View > Select Columns...: the Processes columns in a [`ColumnPick`], the shown ones first in
//! their order and the rest after them in table order. Image Name stays ticked and first, and the
//! list opens on it.

use reprisekit::controls::columnpick::{self, ColumnPick, Row};
use reprisekit::tr;

use crate::columns::{Column, SPECS};

pub use reprisekit::controls::columnpick::{CANCEL, DOWN, LIST, OK, UP};

pub const CLIENT: (i32, i32) = columnpick::client(false);

pub type Pick = ColumnPick<Column>;

/// `shown` ticked in its order, then the hidden columns in table order.
pub fn pick(shown: &[Column]) -> Pick {
    let rows = (shown.iter().copied())
        .chain(SPECS.iter().map(|s| s.col).filter(|c| !shown.contains(c)))
        .map(|c| Row {
            id: c,
            label: (crate::columns::spec(c).label)(),
            shown: shown.contains(&c),
            width: None,
        })
        .collect();
    ColumnPick::new(&tr!("intro"), rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shown_columns_come_first_in_their_order_then_the_rest_in_table_order() {
        let mut p = pick(&[Column::Name, Column::Memory, Column::Pid]);
        let rows = p.rows();
        assert_eq!(
            rows[..4],
            [
                (Column::Name, true, None),
                (Column::Memory, true, None),
                (Column::Pid, true, None),
                (Column::User, false, None)
            ]
        );
        assert_eq!(rows.len(), SPECS.len());
        assert_eq!(p.picked(), [Column::Name, Column::Memory, Column::Pid]);
    }
}
