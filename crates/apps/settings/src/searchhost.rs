//! The search field over the page list: a query shows the pages and link rows it matches and, under
//! the nav row, opens the first page found; Enter or a press on a found row focuses the control the
//! query named.

use crate::SettingsApp;
use crate::registry::Page;
use repriseapp::Reply;
use repriseconf::pages::{Hit, links};
use repriseconf::search::all_words;
use reprisekit::controls::listview::{self, Rows};
use reprisekit::controls::metrics::ControlMetrics;
use reprisekit::controls::pagelist::Filter;

/// The list's filter for `query` and each page's hit, in `Page::all()` order; `None` for a
/// blank query.
pub(crate) fn find(query: &str) -> Option<(Filter, Vec<Option<Hit>>)> {
    if query.trim().is_empty() {
        return None;
    }
    let hits: Vec<Option<Hit>> = Page::all().map(|p| p.find(query)).collect();
    let filter = Filter {
        pages: hits.iter().map(Option::is_some).collect(),
        links: links()
            .map(|p| p.find(query, &p.label()).is_some())
            .collect(),
    };
    Some((filter, hits))
}

/// `filter` with `absent` hidden as well; `None` while it hides nothing.
fn without(filter: Option<Filter>, absent: &[Page]) -> Option<Filter> {
    if absent.is_empty() {
        return filter;
    }
    let mut f = filter.unwrap_or_else(|| Filter {
        pages: vec![true; Page::all().count()],
        links: vec![true; links().count()],
    });
    for p in absent {
        f.pages[p.index()] = false;
    }
    Some(f)
}

impl SettingsApp {
    /// Filter the page list by `query`, leaving out the pages this machine lacks. New rows bring
    /// the open page's row into view, and under the nav row first open the first page found, the
    /// keyboard staying in the field, or with no page found the page the search began on; the
    /// same rows again leave the list where it is scrolled.
    pub(crate) fn search(&mut self, query: &str) -> Reply {
        let found = find(query);
        let filter = without(found.as_ref().map(|(f, _)| f.clone()), &self.absent);
        if let Some(list) = self.sheet.list_mut()
            && list.filter() != filter.as_ref()
        {
            list.set_filter(filter.as_ref());
            let first = found.as_ref().and(filter.as_ref());
            let first = first.filter(|_| self.sheet.row_height() > 0);
            match first.map(|f| f.pages.iter().position(|&shown| shown)) {
                Some(Some(i)) => {
                    self.blur_side_lists();
                    self.sheet.open_found(i);
                }
                Some(None) => self.sheet.leave_found(),
                None => {}
            }
            self.sheet.reveal_open();
        }
        if found.is_none() {
            self.sheet.search_ended();
        }
        self.search_hits = found.map(|(_, hits)| hits).unwrap_or_default();
        Reply::redraw()
    }

    /// Call after Enter in the field or a press on a found row opened a page: the control the
    /// query named takes the keyboard, unless it is missing or greyed and the list keeps it. A
    /// query naming no control picks the first row of the page's side list whose text holds
    /// every word of it ("volume" the Volume up shortcut), and the side list takes the keyboard.
    pub(crate) fn search_opened(&mut self, cm: &ControlMetrics) {
        let Some(hit) = self
            .search_hits
            .get(self.sheet.tabs.open)
            .copied()
            .flatten()
        else {
            return;
        };
        match hit.focus() {
            Some(id) => {
                if self.sheet.focus_control(id) {
                    self.blur_side_lists();
                }
            }
            None => self.pick_found_row(cm),
        }
    }

    fn pick_found_row(&mut self, cm: &ControlMetrics) {
        let query = self.sheet.row.search.text().to_owned();
        let Some((list, rect, _)) = self.side_list() else {
            return;
        };
        let holds = |i: usize| {
            let cells: Vec<_> = (0..list.columns.len())
                .map(|c| list.rows.cell(i, c))
                .collect();
            let cells: Vec<&str> = cells.iter().map(|c| c.as_ref()).collect();
            all_words(&query, &cells)
        };
        let Some(row) = (0..list.rows.len()).find(|&i| holds(i)) else {
            return;
        };
        let lay = listview::layout(list, rect, cm);
        list.select(Some(row), &lay);
        self.focus_side_list(true);
        self.sync_apply();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blank_query_filters_nothing() {
        assert!(find("").is_none());
        assert!(find("   ").is_none());
    }

    #[test]
    fn every_query_word_must_match_on_one_page() {
        let shown = |q: &str| -> Vec<Page> {
            let (f, _) = find(q).unwrap();
            Page::all().filter(|p| f.pages[p.index()]).collect()
        };
        assert!(shown("default browser").contains(&Page::DefaultPrograms));
        assert!(shown("mouse speed").contains(&Page::Mouse));
        assert_eq!(shown("browser wallpaper"), [], "the words sit on two pages");
        assert_eq!(
            find("do not disturb").unwrap().1[Page::Notifications.index()],
            Some(Hit::Keyword(None))
        );
        let (f, hits) = find("night").unwrap();
        assert_eq!(
            (f.pages.len(), hits.len()),
            (Page::all().count(), Page::all().count())
        );
        assert_eq!(f.links.len(), links().count());
        assert_eq!(hits[Page::NightLight.index()], Some(Hit::Label));
        let link = |q: &str, id: &str| {
            let (f, _) = find(q).unwrap();
            f.links[links().position(|p| p.id == id).unwrap()]
        };
        assert!(link("wifi", "reprise-network.desktop"));
        assert!(link("bluetooth", "reprise-bluetooth.desktop"));
        assert!(!link("wifi", "reprise-bluetooth.desktop"));
    }

    #[test]
    fn a_setting_is_found_on_every_page_that_holds_or_points_at_it() {
        let shown = |q: &str| -> Vec<Page> {
            let (f, _) = find(q).unwrap();
            Page::all().filter(|p| f.pages[p.index()]).collect()
        };
        assert_eq!(shown("brightness"), [Page::Shortcuts]);
        assert_eq!(
            shown("text size"),
            [Page::FontsAndIcons, Page::Display, Page::TextKeys]
        );
        assert_eq!(shown("shutdown"), [Page::StartMenu, Page::Advanced]);
        let (f, _) = find("shutdown").unwrap();
        let power = links()
            .position(|p| p.id == "reprise-power.desktop")
            .unwrap();
        assert!(f.links[power], "Power Options");
        assert_eq!(shown("qzx"), []);
    }
}
