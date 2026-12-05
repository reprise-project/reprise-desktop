//! View > Select Columns...: the open page's columns, Processes or Applications, in a
//! [`ColumnPick`], the shown ones first in their order and the rest after them in table order.
//! Image Name (Name) stays ticked and first, and the list opens on it.

use reprisekit::controls::columnpick::{self, ColumnPick, Row};
use reprisekit::tr;

use crate::apptree::Col as TreeCol;
use crate::columns::{Column, SPECS};

pub use reprisekit::controls::columnpick::{CANCEL, DOWN, LIST, OK, UP};

pub const CLIENT: (i32, i32) = columnpick::client(false);

/// A row of either page's list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickCol {
    Proc(Column),
    App(TreeCol),
}

impl PickCol {
    pub fn proc(self) -> Option<Column> {
        match self {
            PickCol::Proc(c) => Some(c),
            PickCol::App(_) => None,
        }
    }

    pub fn app(self) -> Option<TreeCol> {
        match self {
            PickCol::App(c) => Some(c),
            PickCol::Proc(_) => None,
        }
    }
}

pub type Pick = ColumnPick<PickCol>;

/// The Processes columns: `shown` ticked in its order, then the hidden columns in table order.
pub fn pick(shown: &[Column]) -> Pick {
    let all = SPECS.iter().map(|s| s.col);
    rows(shown, all, PickCol::Proc, |c| {
        (crate::columns::spec(c).label)()
    })
}

/// The Applications columns, as [`pick`] lists the Processes ones.
pub fn pick_apps(shown: &[TreeCol]) -> Pick {
    rows(shown, TreeCol::ALL.into_iter(), PickCol::App, |c| match c {
        TreeCol::Name => tr!("col-program-name"),
        TreeCol::Pid => tr!("pick-pid"),
        TreeCol::Cpu => tr!("pick-cpu"),
        TreeCol::Memory => tr!("pick-memory"),
        TreeCol::Swap => tr!("col-swap"),
        TreeCol::Disk => tr!("pick-disk"),
        TreeCol::Gpu => tr!("pick-gpu"),
        TreeCol::GpuMemory => tr!("pick-gpu-memory"),
        TreeCol::CommandLine => tr!("pick-cmdline"),
    })
}

fn rows<T: Copy + PartialEq>(
    shown: &[T],
    all: impl Iterator<Item = T>,
    id: fn(T) -> PickCol,
    label: impl Fn(T) -> String,
) -> Pick {
    let rows = (shown.iter().copied())
        .chain(all.filter(|c| !shown.contains(c)))
        .map(|c| Row {
            id: id(c),
            label: label(c),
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
                (PickCol::Proc(Column::Name), true, None),
                (PickCol::Proc(Column::Memory), true, None),
                (PickCol::Proc(Column::Pid), true, None),
                (PickCol::Proc(Column::User), false, None)
            ]
        );
        assert_eq!(rows.len(), SPECS.len());
        assert_eq!(
            p.picked()
                .into_iter()
                .filter_map(PickCol::proc)
                .collect::<Vec<_>>(),
            [Column::Name, Column::Memory, Column::Pid]
        );
    }
}
