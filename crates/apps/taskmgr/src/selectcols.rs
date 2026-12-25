//! The columns View > Select Columns... and the header menu list for the open page: the shown ones
//! first in their order, the rest in table order. The first column stays ticked and first.

use repriseapp::headermenu::HeaderRow;
use reprisekit::controls::columnpick::{ColumnPick, Row};
use reprisekit::tr;

use crate::Page;
use crate::columns::Cols;

pub use reprisekit::controls::columnpick::{DOWN, LIST, UP};

/// Each row's id is its place in the page's table ([`Cols::SPECS`]).
pub type Pick = ColumnPick<usize>;

fn list_key(page: Page) -> &'static str {
    match page {
        Page::Applications => "applications",
        Page::Services => "services",
        Page::Networking => "networking",
        _ => "processes",
    }
}

pub fn title(page: Page) -> String {
    tr!("select-columns-title", list = list_key(page))
}

/// In table order; empty on a page whose columns are fixed.
fn labels(page: Page) -> Vec<String> {
    fn of<C: Cols>() -> Vec<String> {
        C::SPECS.iter().map(|s| (s.label)()).collect()
    }
    match page {
        Page::Applications => of::<crate::apptree::Col>(),
        Page::Processes => of::<crate::columns::Column>(),
        Page::Services => of::<crate::svcpage::SvcCol>(),
        Page::Networking => of::<crate::netpage::Col>(),
        Page::Performance | Page::Users => Vec::new(),
    }
}

fn rows(page: Page, shown: &[usize]) -> Vec<Row<usize>> {
    let labels = labels(page);
    (shown.iter().copied())
        .chain((0..labels.len()).filter(|i| !shown.contains(i)))
        .map(|i| Row { id: i, label: labels[i].clone(), shown: shown.contains(&i), width: None })
        .collect()
}

pub fn pick(page: Page, shown: &[usize]) -> Pick {
    ColumnPick::new(&tr!("intro"), rows(page, shown))
}

/// The first column greys.
pub fn header_rows(page: Page, shown: &[usize]) -> Vec<HeaderRow<usize>> {
    (rows(page, shown).into_iter().enumerate())
        .map(|(i, r)| HeaderRow {
            title: r.label,
            shown: r.shown,
            toggles: (i > 0).then_some(r.id),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::columns::Column;

    #[test]
    fn the_shown_columns_come_first_in_their_order_then_the_rest_in_table_order() {
        let mut p = pick(Page::Processes, &[0, 4, 1]);
        let rows = p.rows();
        assert_eq!(
            rows[..4],
            [(0, true, None), (4, true, None), (1, true, None), (2, false, None)]
        );
        assert_eq!(rows.len(), Column::SPECS.len());
        assert_eq!(p.picked(), [0, 4, 1]);
    }
}
