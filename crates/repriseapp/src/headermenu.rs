//! A Details list's header menu, on a right click on a column title or divider: a ticked row per
//! column, Size Column to Fit, Size All Columns to Fit and More....

use reprisekit::controls::menu::MenuItem;
use reprisekit::tr;

/// A column's row: ticked when shown. A column the list can show or hide has its id in
/// `toggles`; one it cannot (the first, a fixed set's) has none and greys.
#[derive(Clone, Debug, PartialEq)]
pub struct HeaderRow<C> {
    pub title: String,
    pub shown: bool,
    pub toggles: Option<C>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeaderAct<C> {
    Toggle(C),
    /// Size Column to Fit on the shown column at this index.
    Fit(usize),
    FitAll,
    /// More...: the list's column picker.
    More,
}

/// The menu for a right click on shown column `col`: `rows`, then the sizing rows, then More...,
/// live with `more`. A row's act is None where it greys or is a separator.
pub fn header_menu<C: Copy>(
    rows: &[HeaderRow<C>],
    col: usize,
    more: bool,
) -> Vec<(MenuItem, Option<HeaderAct<C>>)> {
    let row = |label: String, act: HeaderAct<C>, live: bool| {
        (MenuItem::item(&label).enabled(live), live.then_some(act))
    };
    let mut m: Vec<_> = (rows.iter())
        .map(|r| {
            let item = MenuItem::entry(r.title.clone())
                .checked(r.shown)
                .enabled(r.toggles.is_some());
            (item, r.toggles.map(HeaderAct::Toggle))
        })
        .collect();
    m.push((MenuItem::Separator, None));
    m.push(row(
        tr!("menu-header-size-column-to-fit"),
        HeaderAct::Fit(col),
        true,
    ));
    m.push(row(
        tr!("menu-header-size-all-columns-to-fit"),
        HeaderAct::FitAll,
        true,
    ));
    m.push((MenuItem::Separator, None));
    m.push(row(tr!("menu-header-more"), HeaderAct::More, more));
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    fn label(item: &MenuItem) -> (String, bool, bool) {
        match item {
            MenuItem::Entry {
                label,
                enabled,
                checked,
                ..
            } => (label.clone(), *enabled, *checked),
            MenuItem::Separator => ("-".into(), false, false),
            _ => unreachable!("the header menu has no other rows"),
        }
    }

    #[test]
    fn the_header_menu_ticks_shown_columns_greys_fixed_ones_and_sizes_the_clicked_column() {
        let rows = [
            HeaderRow {
                title: "Name".into(),
                shown: true,
                toggles: None,
            },
            HeaderRow {
                title: "Size".into(),
                shown: false,
                toggles: Some(7),
            },
        ];
        let m = header_menu(&rows, 1, true);
        let shown: Vec<_> = m.iter().map(|(i, _)| label(i)).collect();
        assert_eq!(
            shown,
            [
                ("Name".into(), false, true),
                ("Size".into(), true, false),
                ("-".into(), false, false),
                ("Size Column to Fit".into(), true, false),
                ("Size All Columns to Fit".into(), true, false),
                ("-".into(), false, false),
                ("More...".into(), true, false),
            ]
        );
        let acts: Vec<_> = m.into_iter().map(|(_, a)| a).collect();
        assert_eq!(
            acts,
            [
                None,
                Some(HeaderAct::Toggle(7)),
                None,
                Some(HeaderAct::Fit(1)),
                Some(HeaderAct::FitAll),
                None,
                Some(HeaderAct::More),
            ]
        );
        let (more, act) = header_menu(&rows, 0, false).pop().unwrap();
        assert_eq!((label(&more).1, act), (false, None), "More... greys");
    }
}
