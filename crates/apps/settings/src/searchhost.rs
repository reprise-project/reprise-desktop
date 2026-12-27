//! The search field over the page list. A page opened from it focuses the control the query named.

use crate::SettingsApp;
use crate::registry::{self, Page};
use crate::wake;
use repriseapp::{Ctx, Reply};
use repriseconf::keybind;
use repriseconf::pages::{Entry, Heading, Hit, links};
use repriseconf::search::all_words;
use reprisekit::controls::listview::{self, Rows};
use reprisekit::controls::metrics::ControlMetrics;
use reprisekit::controls::pagelist::{Filter, Pick};
use std::sync::OnceLock;

/// Each page's hit in `Page::all()` order, none on the `absent` ones; `None` for a blank query. A
/// query no page holds can name a shortcut action, for Shortcuts, or a heading, for its pages.
pub(crate) fn find(query: &str, absent: &[Page]) -> Option<(Filter, Vec<Option<Hit>>)> {
    if query.trim().is_empty() {
        return None;
    }
    let mut hits: Vec<Option<Hit>> =
        Page::all().map(|p| p.find(query).filter(|_| !absent.contains(&p))).collect();
    if hits.iter().all(Option::is_none) {
        if names_an_action(query) {
            hits[Page::Shortcuts.index()] = Some(Hit::Keyword(None));
        } else {
            for p in Page::all().filter(|p| !absent.contains(p) && under_heading(*p, query)) {
                hits[p.index()] = Some(Hit::Keyword(None));
            }
        }
    }
    let filter = Filter {
        pages: hits.iter().map(Option::is_some).collect(),
        links: links().map(|p| p.find(query, &p.label()).is_some()).collect(),
    };
    Some((filter, hits))
}

fn under_heading(p: Page, query: &str) -> bool {
    Heading::of(Entry::Page(p)).is_some_and(|h| all_words(query, &[&h.label()]))
}

/// Matched as the row's text is ("brightness up", "mute"), so Enter can land on that row.
fn names_an_action(query: &str) -> bool {
    static NAMES: OnceLock<Vec<String>> = OnceLock::new();
    let names =
        NAMES.get_or_init(|| keybind::ACTION_NAMES.iter().map(|(_, _, name)| name()).collect());
    names.iter().any(|name| all_words(query, &[name]))
}

/// The first in `Page::all()` order among equals.
fn best(hits: &[Option<Hit>]) -> Option<usize> {
    let ranked = hits.iter().enumerate();
    let ranked = ranked.filter_map(|(i, hit)| Some((hit.as_ref()?.rank(), i)));
    ranked.min().map(|(_, i)| i)
}

/// The [`best`] page, or a `live` link whose hit ranks better.
fn best_row(query: &str, hits: &[Option<Hit>], live: impl Fn(usize) -> bool) -> Option<Pick> {
    let page = best(hits).and_then(|i| Some((hits[i]?.rank(), Pick::Page(i))));
    let link = links().enumerate().filter(|(k, _)| live(*k));
    let link = link.filter_map(|(k, p)| Some((p.find(query, &p.label())?.rank(), k)));
    let link = link.min().map(|(rank, k)| (rank, Pick::Link(k)));
    match (page, link) {
        (Some((p, _)), Some((l, pick))) if l < p => Some(pick),
        (None, Some((_, pick))) => Some(pick),
        (page, _) => page.map(|(_, pick)| pick),
    }
}

/// `None` while it hides nothing.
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
    /// Under the nav row this also opens the [`best`] page, or with no page found the one the
    /// search began on; the keyboard stays in the field. The same rows again leave the list where
    /// it is scrolled.
    pub(crate) fn search(&mut self, query: &str) -> Reply {
        let found = find(query, &self.absent);
        let filter = without(found.as_ref().map(|(f, _)| f.clone()), &self.absent);
        if let Some(list) = self.sheet.list_mut()
            && list.filter() != filter.as_ref()
        {
            list.set_filter(filter.as_ref());
            let first = found.as_ref().filter(|_| self.sheet.row_height() > 0);
            match first.map(|(_, hits)| best(hits)) {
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
        let live = |k: usize| matches!(self.links.rows.get(k), Some(Some(_)));
        let row = found.as_ref().and_then(|(_, hits)| best_row(query, hits, live));
        self.sheet.set_best_found(row);
        self.search_hits = found.map(|(_, hits)| hits).unwrap_or_default();
        Reply::redraw()
    }

    /// The control the query named takes the keyboard, on the Login Manager page where the login
    /// manager moved it; while it is missing or greyed the list keeps it. A query naming no control
    /// picks the first side list row holding every word of it ("volume": Volume up).
    pub(crate) fn search_opened(&mut self, cm: &ControlMetrics) {
        let Some(hit) = self.search_hits.get(self.sheet.tabs.open).copied().flatten() else {
            return;
        };
        let page = registry::open(&self.sheet);
        match hit.focus() {
            // The login manager may answer only after the page opened, and moves a pending request.
            Some(id) if wake::login_twin(page, id).is_some() => {
                self.open_page(page, Some(id));
            }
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
        let Some((list, rect)) = self.side_list() else {
            return;
        };
        let holds = |i: usize| {
            let cells: Vec<_> = (0..list.columns.len()).map(|c| list.rows.cell(i, c)).collect();
            let cells: Vec<&str> = cells.iter().map(|c| c.as_ref()).collect();
            all_words(&query, &cells)
        };
        let Some(row) = (0..list.rows.len()).find(|&i| holds(i)) else {
            return;
        };
        let lay = listview::layout(list, rect, cm);
        list.select(Some(row), &lay);
        self.focus_side_list();
        self.found_row_due = true;
        self.sync_apply();
    }

    /// Runs at a draw, once the opened page is laid out at the window's size. The page scrolls as
    /// little as it takes to show the picked row.
    pub(crate) fn show_found_row(&mut self, ctx: &Ctx) {
        if !std::mem::take(&mut self.found_row_due) {
            return;
        }
        let forms = ctx.forms();
        (self.sheet.open()).lay_out_notes(&ctx.text, 1, forms.fonts.size_px);
        let cm = forms.controls();
        let Some((list, rect)) = self.side_list() else {
            return;
        };
        let Some(row) = list.selection.picked() else {
            return;
        };
        let lay = listview::layout(list, rect, &cm);
        list.scroll(0, &lay);
        list.follow(&lay);
        let shown = list.row_rect(&lay, row);
        self.sheet.show(shown);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blank_query_filters_nothing() {
        assert!(find("", &[]).is_none());
        assert!(find("   ", &[]).is_none());
    }

    #[test]
    fn every_query_word_must_match_on_one_page() {
        let shown = |q: &str| -> Vec<Page> {
            let (f, _) = find(q, &[]).unwrap();
            Page::all().filter(|p| f.pages[p.index()]).collect()
        };
        assert!(shown("default browser").contains(&Page::DefaultPrograms));
        assert!(shown("mouse speed").contains(&Page::Mouse));
        assert_eq!(shown("browser wallpaper"), [], "the words sit on two pages");
        assert_eq!(
            find("do not disturb", &[]).unwrap().1[Page::Notifications.index()],
            Some(Hit::Keyword(None))
        );
        let (f, hits) = find("night", &[]).unwrap();
        assert_eq!((f.pages.len(), hits.len()), (Page::all().count(), Page::all().count()));
        assert_eq!(f.links.len(), links().count());
        assert_eq!(hits[Page::NightLight.index()], Some(Hit::Label));
        let link = |q: &str, id: &str| {
            let (f, _) = find(q, &[]).unwrap();
            f.links[links().position(|p| p.id == id).unwrap()]
        };
        assert!(link("wifi", "reprise-network.desktop"));
        assert!(link("bluetooth", "reprise-bluetooth.desktop"));
        assert!(!link("wifi", "reprise-bluetooth.desktop"));
    }

    #[test]
    fn a_setting_is_found_on_every_page_that_holds_or_points_at_it() {
        let shown = |q: &str| -> Vec<Page> {
            let (f, _) = find(q, &[]).unwrap();
            Page::all().filter(|p| f.pages[p.index()]).collect()
        };
        assert_eq!(shown("brightness"), [Page::Shortcuts]);
        assert_eq!(shown("text size"), [Page::FontsAndIcons, Page::Display, Page::TextKeys]);
        assert_eq!(shown("shutdown"), [Page::StartMenu, Page::Advanced]);
        let (f, _) = find("shutdown", &[]).unwrap();
        let power = links().position(|p| p.id == "reprise-power.desktop").unwrap();
        assert!(f.links[power], "Power Options");
        assert_eq!(shown("qzx"), []);
    }

    #[test]
    fn everyday_words_lead_to_the_right_row() {
        const POWER: Entry = Entry::Program("reprise-power.desktop");
        const DATETIME: Entry = Entry::Program("reprise-datetime.desktop");
        const UPDATES: Entry = Entry::Program("reprise-updates.desktop");
        let page = Entry::Page;
        for (q, row) in [
            ("turn off screen", POWER),
            ("turn off the monitor", POWER),
            ("screen timeout", page(Page::ScreenSaverLock)),
            ("timeout", page(Page::ScreenSaverLock)),
            ("auto lock", page(Page::ScreenSaverLock)),
            ("hidpi", page(Page::Display)),
            ("high dpi", page(Page::Display)),
            ("second monitor", page(Page::Display)),
            ("external monitor", page(Page::Display)),
            ("projector", page(Page::Display)),
            ("mirror", page(Page::Display)),
            ("second screen", page(Page::Display)),
            ("rotation", page(Page::Display)),
            ("make text bigger", page(Page::Display)),
            ("default apps", page(Page::DefaultPrograms)),
            ("default applications", page(Page::DefaultPrograms)),
            ("startup apps", page(Page::Startup)),
            ("sign in", page(Page::LoginManager)),
            ("logon", page(Page::LoginManager)),
            ("taskbar position", page(Page::Taskbar)),
            ("system tray", page(Page::Taskbar)),
            ("light mode", page(Page::Appearance)),
            ("night mode", page(Page::Appearance)),
            ("onyx", page(Page::Appearance)),
            ("left handed", page(Page::Mouse)),
            ("antialiasing", page(Page::FontsAndIcons)),
            ("accent", page(Page::Appearance)),
            ("input method", page(Page::Keyboard)),
            ("on-screen keyboard", page(Page::Keyboard)),
            ("output device", page(Page::Sound)),
            ("headset", page(Page::Sound)),
            ("24 hour", page(Page::RegionLanguage)),
            ("config.toml", page(Page::Advanced)),
            ("bigger", page(Page::Display)),
            ("caret", page(Page::MagnifierFilters)),
            ("ease of access", page(Page::TextKeys)),
            ("jxl", page(Page::ScreenCapture)),
            ("hevc", page(Page::ScreenCapture)),
            ("opus", page(Page::ScreenCapture)),
            ("screenshots", page(Page::ScreenCapture)),
            ("screen recording", page(Page::ScreenCapture)),
            ("record", page(Page::ScreenCapture)),
            ("record an area", page(Page::Shortcuts)),
            ("permission", page(Page::Privacy)),
            ("location", page(Page::Privacy)),
            ("uninstall", UPDATES),
            ("remove programs", UPDATES),
            ("set the clock", DATETIME),
            ("set the time", DATETIME),
            ("personalize", page(Page::Appearance)),
            ("hidden files", page(Page::Background)),
            ("single click", page(Page::Background)),
            ("folder options", page(Page::Background)),
            ("recycle bin", page(Page::Background)),
        ] {
            let found = best_row(q, &find(q, &[]).unwrap().1, |_| true).map(|pick| match pick {
                Pick::Page(i) => Entry::Page(Page::at(i).unwrap()),
                Pick::Link(k) => Entry::Program(links().nth(k).unwrap().id),
            });
            assert_eq!(found, Some(row), "{q}");
        }
    }

    #[test]
    fn enter_lands_on_the_row_whose_hit_ranks_best() {
        let row = |q: &str| best_row(q, &find(q, &[]).unwrap().1, |_| true);
        assert_eq!(row("mouse"), Some(Pick::Page(Page::Mouse.index())));
        let datetime = links().position(|p| p.id == "reprise-datetime.desktop").unwrap();
        assert_eq!(
            row("date"),
            Some(Pick::Link(datetime)),
            "the link's name ranks over a page's keyword"
        );
        assert_eq!(row("qzx"), None);
        let greyed = best_row("date", &find("date", &[]).unwrap().1, |_| false);
        assert_eq!(
            greyed,
            Some(Pick::Page(Page::RegionLanguage.index())),
            "a greyed link leaves Enter on the best page"
        );
    }

    #[test]
    fn a_shortcut_action_name_finds_the_shortcuts_page() {
        let hit = |q: &str| find(q, &[]).unwrap().1[Page::Shortcuts.index()];
        for q in ["brightness up", "volume up", "mute"] {
            assert_eq!(hit(q), Some(Hit::Keyword(None)), "{q}");
        }
        assert_eq!(hit("snap mute"), None, "the words sit in two actions");
        assert_eq!(hit("shortcut mute"), None, "no row holds both words");
        assert_eq!(
            hit("history"),
            None,
            "Clipboard history names an action, but Privacy finds the word"
        );

        let shown = |q: &str, absent: &[Page]| -> Vec<Page> {
            let (f, _) = find(q, absent).unwrap();
            Page::all().filter(|p| f.pages[p.index()]).collect()
        };
        let others = shown("touchpad", &[]);
        assert!(!others.is_empty() && !others.contains(&Page::Shortcuts));
        assert_eq!(
            shown("touchpad", &others),
            [Page::Shortcuts],
            "the pages this machine lacks leave the action to find"
        );
    }
}
