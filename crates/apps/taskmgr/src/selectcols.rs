//! View > Select Columns... and the header menu: the open page's columns, Applications,
//! Processes, Services or Networking, the shown ones first in their order and the rest after
//! them in table order. The first column (Name, Image Name, Process) stays ticked and first, and
//! the list opens on it.

use repriseapp::headermenu::HeaderRow;
use reprisekit::controls::columnpick::{self, ColumnPick, Row};
use reprisekit::tr;

use crate::Page;
use crate::apptree::Col as TreeCol;
use crate::columns::{Column, SPECS};
use crate::netpage::Col as NetCol;
use crate::svcpage::SvcCol;

pub use reprisekit::controls::columnpick::{CANCEL, DOWN, LIST, OK, UP};

pub const CLIENT: (i32, i32) = columnpick::client(false);

/// A column of any page's list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickCol {
    Proc(Column),
    App(TreeCol),
    Svc(SvcCol),
    Net(NetCol),
}

impl PickCol {
    pub fn proc(self) -> Option<Column> {
        match self {
            PickCol::Proc(c) => Some(c),
            _ => None,
        }
    }

    pub fn app(self) -> Option<TreeCol> {
        match self {
            PickCol::App(c) => Some(c),
            _ => None,
        }
    }

    pub fn svc(self) -> Option<SvcCol> {
        match self {
            PickCol::Svc(c) => Some(c),
            _ => None,
        }
    }

    pub fn net(self) -> Option<NetCol> {
        match self {
            PickCol::Net(c) => Some(c),
            _ => None,
        }
    }

    fn label(self) -> String {
        match self {
            PickCol::Proc(c) => (crate::columns::spec(c).label)(),
            PickCol::App(c) => match c {
                TreeCol::Name => tr!("col-program-name"),
                TreeCol::Pid => tr!("pick-pid"),
                TreeCol::Cpu => tr!("pick-cpu"),
                TreeCol::Memory => tr!("pick-memory"),
                TreeCol::Swap => tr!("col-swap"),
                TreeCol::Disk => tr!("pick-disk"),
                TreeCol::Gpu => tr!("pick-gpu"),
                TreeCol::GpuMemory => tr!("pick-gpu-memory"),
                TreeCol::Connections => tr!("pick-connections"),
                TreeCol::TcpIn => tr!("pick-tcp-in"),
                TreeCol::TcpOut => tr!("pick-tcp-out"),
                TreeCol::CommandLine => tr!("pick-cmdline"),
            },
            PickCol::Svc(c) => c.title(),
            PickCol::Net(c) => c.title(),
        }
    }
}

pub type Pick = ColumnPick<PickCol>;

/// The selector naming `page`'s list in Select Columns' title and intro.
fn list_key(page: Page) -> &'static str {
    match page {
        Page::Applications => "applications",
        Page::Services => "services",
        Page::Networking => "networking",
        _ => "processes",
    }
}

/// Select Columns' title for `page`'s list.
pub fn title(page: Page) -> String {
    tr!("select-columns-title", list = list_key(page))
}

/// Every column of `page`'s list in table order; none on a page whose columns are fixed.
fn table(page: Page) -> Vec<PickCol> {
    match page {
        Page::Applications => TreeCol::ALL.into_iter().map(PickCol::App).collect(),
        Page::Processes => SPECS.iter().map(|s| PickCol::Proc(s.col)).collect(),
        Page::Services => SvcCol::ALL.into_iter().map(PickCol::Svc).collect(),
        Page::Networking => NetCol::ALL.into_iter().map(PickCol::Net).collect(),
        Page::Performance | Page::Users => Vec::new(),
    }
}

/// `page`'s columns: `shown` ticked in its order, then the hidden ones in table order.
fn rows(page: Page, shown: &[PickCol]) -> Vec<Row<PickCol>> {
    (shown.iter().copied())
        .chain(table(page).into_iter().filter(|c| !shown.contains(c)))
        .map(|c| Row {
            id: c,
            label: c.label(),
            shown: shown.contains(&c),
            width: None,
        })
        .collect()
}

/// Select Columns for `page`'s list, which shows `shown`.
pub fn pick(page: Page, shown: &[PickCol]) -> Pick {
    let intro = tr!("intro", list = list_key(page));
    ColumnPick::new(&intro, rows(page, shown))
}

/// The header menu's column rows for `page`'s list, as Select Columns lists them; the first
/// column greys.
pub fn header_rows(page: Page, shown: &[PickCol]) -> Vec<HeaderRow<PickCol>> {
    (rows(page, shown).into_iter().enumerate())
        .map(|(i, r)| HeaderRow {
            title: r.label,
            shown: r.shown,
            toggles: (i > 0).then_some(r.id),
        })
        .collect()
}

/// `picked` in its order, each column once, `first` first whether picked or not.
pub fn first_then<T: Copy + PartialEq>(first: T, picked: impl IntoIterator<Item = T>) -> Vec<T> {
    let mut shown = vec![first];
    for c in picked {
        if !shown.contains(&c) {
            shown.push(c);
        }
    }
    shown
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shown_columns_come_first_in_their_order_then_the_rest_in_table_order() {
        let shown = [Column::Name, Column::Memory, Column::Pid].map(PickCol::Proc);
        let mut p = pick(Page::Processes, &shown);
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
