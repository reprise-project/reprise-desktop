//! Settings' nav row: the crumbs Control Panel ▸ the open page's heading ▸ the page (or the
//! program whose link the list's keys rest on), and what a crumb, a chevron's row, the recent
//! places drop or a typed address opens. The Control Panel crumb opens nothing, as Settings has
//! no overview page; typed, Control Panel opens the first page. A heading opens its first page, a
//! page opens in place and a program starts as its list row starts it. Typed text that names no
//! page, heading or program is searched for.

use crate::SettingsApp;
use crate::registry::{self, Entry, GROUPS, Heading, Page};
use repriseapp::ctxmenu::{Popup, Step};
use repriseapp::navrow::PlaceIcon;
use repriseapp::navrow::panel::{self, Target};
use repriseapp::{Ctx, KeyInput, Reply};
use reprisekit::controls::breadcrumb::Crumb;
use reprisekit::controls::menu::MenuItem;
use reprisekit::controls::propsheet::RowMenu;
use reprisekit::raster::Rect;

/// What a row of a menu the nav row opened does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Pick {
    /// A crumb's target ([`Target`] as text).
    Go(String),
    /// A step through the history ([`propsheet::PropSheet::history_step`]).
    Step(isize),
}

#[derive(Default)]
pub(crate) struct NavHost {
    /// A menu the row opened; it shows on popups of its own.
    pub menu: Option<Popup<Pick>>,
    /// The page or program the crumbs name.
    trail_for: Option<Entry>,
    /// The place's icon the address shows.
    icon: PlaceIcon,
    /// The menu the row asked for, opened once the event has a context.
    pub asked: Option<(RowMenu, Rect)>,
}

/// Whether the nav row shows under `theme`: where the frame's glass runs under the client.
pub(crate) fn glass(theme: &reprisekit::theme::Theme) -> bool {
    reprisekit::look::client_glass(theme, true).is_some()
}

fn heading_of(page: Page) -> Option<Heading> {
    Heading::of(Entry::Page(page))
}

/// The crumbs for `page`, and the text the address edits from.
pub(crate) fn crumbs(page: Page) -> (Vec<Crumb>, String) {
    let root = panel::root();
    let heading = heading_of(page).expect("every page is in GROUPS");
    let heading_label = heading.label();
    let label = page.label();
    let crumb = |label: &str, t: Target| Crumb {
        label: label.to_string(),
        target: t.text(),
    };
    let crumbs = vec![
        crumb(&root, Target::Settings),
        crumb(&heading_label, Target::Heading(heading)),
        crumb(&label, Target::Page(page)),
    ];
    let text = format!("{root}\\{heading_label}\\{label}");
    (crumbs, text)
}

impl SettingsApp {
    /// Fetches the address's icon at the crumbs' size: on the first event and before each draw,
    /// again once the text size or the scale moved it.
    pub(crate) fn prime_nav_icon(&mut self, ctx: &mut Ctx) {
        let u = ctx.form_units();
        if (self.nav.icon).follow(&["preferences-system"], u, &mut ctx.icons) {
            (self.sheet.row.crumbs).set_icon(self.nav.icon.icon().cloned());
        }
    }

    /// The crumbs follow the open page, or the program link the list's keys rest on; the Control
    /// Panel crumb opens nothing.
    pub(crate) fn sync_trail(&mut self) {
        let shown = registry::shown(&self.sheet);
        if self.nav.trail_for == Some(shown) || self.sheet.editing_address() {
            return;
        }
        let (mut crumbs, text) = match shown {
            Entry::Page(page) => crumbs(page),
            Entry::Program(id) => match panel::crumbs(id) {
                Some((crumbs, text, _)) => (crumbs, text),
                None => return,
            },
        };
        if let Some(root) = crumbs.first_mut() {
            root.target.clear();
        }
        self.nav.trail_for = Some(shown);
        let icon = self.nav.icon.icon().cloned();
        (self.sheet).set_trail(crumbs, &text, &panel::root(), icon);
    }

    /// The sheet turned through its history: as a page opened from the list does, except that a
    /// row part with the keyboard keeps it.
    pub(crate) fn page_turned(&mut self) -> Reply {
        let open = self.sheet.tabs.open;
        if self.search_hits.get(open).is_some_and(Option::is_none) {
            self.sheet.row.search.clear();
            self.search("");
        }
        if self.sheet.row_focus().is_none() {
            self.blur_side_lists();
            self.tab_opened();
        }
        Reply::redraw()
    }

    /// A crumb's target or the text typed into the address: a place, else a search.
    pub(crate) fn nav_go(&mut self, text: &str) -> Reply {
        self.nav_open(panel::row_place(text), text)
    }

    /// A chevron menu's row: a place or a program.
    fn nav_pick(&mut self, text: &str) -> Reply {
        self.nav_open(Target::parse(text), text)
    }

    fn nav_open(&mut self, target: Option<Target>, text: &str) -> Reply {
        let first = |pages: &mut dyn Iterator<Item = Page>| pages.next();
        match target {
            Some(Target::Settings) => match first(&mut Page::all()) {
                Some(p) => self.open_from_row(p),
                None => Reply::none(),
            },
            Some(Target::Heading(h)) => match h.first_page() {
                Some(p) => self.open_from_row(p),
                None => Reply::none(),
            },
            Some(Target::Page(p)) => self.open_from_row(p),
            Some(Target::Program(id)) => self.open_program(id, &[]),
            None => {
                self.sheet.focus_search();
                self.sheet.set_search(text);
                let query = self.sheet.row.search.text().to_owned();
                self.search(&query)
            }
        }
    }

    fn open_from_row(&mut self, page: Page) -> Reply {
        self.open_page(page, None);
        Reply::redraw()
    }

    /// The rows of the menu the row asked for.
    pub(crate) fn nav_rows(&self, m: RowMenu, ctx: &Ctx) -> Vec<(MenuItem, Option<Pick>)> {
        let open = registry::open(&self.sheet);
        let go = |label: &str, t: Target, here: bool, live: bool| {
            let item = MenuItem::entry(label).checked(here).enabled(live);
            (item, live.then(|| Pick::Go(t.text())))
        };
        match m {
            RowMenu::Recent => (self.sheet.recent().into_iter())
                .map(|(label, here, n)| (MenuItem::entry(label).checked(here), Some(Pick::Step(n))))
                .collect(),
            RowMenu::Chevron(0) => (GROUPS.iter())
                .map(|(h, _)| {
                    go(
                        &h.label(),
                        Target::Heading(*h),
                        Some(*h) == heading_of(open),
                        true,
                    )
                })
                .collect(),
            RowMenu::Chevron(1) => {
                let heading = heading_of(open);
                let Some((_, rows)) = GROUPS.iter().find(|(h, _)| Some(*h) == heading) else {
                    return Vec::new();
                };
                (rows.iter())
                    .map(|e| match e {
                        Entry::Page(p) => go(
                            &p.label(),
                            Target::Page(*p),
                            *p == open,
                            !self.absent.contains(p),
                        ),
                        Entry::Program(id) => {
                            let label = repriseconf::pages::program(id)
                                .map_or(String::new(), |p| p.label());
                            go(&label, Target::Program(id), false, true)
                        }
                    })
                    .collect()
            }
            RowMenu::Chevron(_) => Vec::new(),
            RowMenu::Folded => {
                let px = self.sheet.open().units().px(ctx.theme.fonts.size_px);
                (self.sheet.folded(&ctx.text, px).into_iter())
                    .map(|(label, t)| (MenuItem::entry(label), Some(Pick::Go(t))))
                    .collect()
            }
        }
    }

    pub(crate) fn open_nav_menu(&mut self, m: RowMenu, under: Rect, ctx: &Ctx) -> Reply {
        let rows = self.nav_rows(m, ctx);
        self.nav.menu = Popup::open(rows, under.x, under.bottom(), ctx, false);
        if self.nav.menu.is_none() {
            self.sheet.menu_closed();
        }
        Reply::redraw()
    }

    fn nav_step(&mut self, step: Step<Pick>) -> Reply {
        match step {
            Step::Chosen(pick) => {
                self.nav.menu = None;
                self.sheet.menu_closed();
                match pick {
                    Some(Pick::Go(t)) => self.nav_pick(&t),
                    Some(Pick::Step(n)) => {
                        let ev = self.sheet.history_step(n);
                        self.sheet_event(ev)
                    }
                    None => Reply::redraw(),
                }
            }
            Step::Closed => {
                self.nav.menu = None;
                self.sheet.menu_closed();
                Reply::redraw()
            }
            Step::Redraw => Reply::redraw(),
            Step::None => Reply::none(),
        }
    }

    /// A press while the row's menu is open: the menu takes it, one outside closing it.
    pub(crate) fn nav_menu_press(&mut self, x: i32, y: i32, ctx: &Ctx) -> Option<Reply> {
        let step = self.nav.menu.as_mut()?.press(x, y, ctx);
        Some(self.nav_step(step))
    }

    pub(crate) fn nav_menu_motion(&mut self, x: i32, y: i32, ctx: &Ctx) -> Option<Reply> {
        let lit = self.nav.menu.as_mut()?.motion(x, y, ctx);
        Some(if lit { Reply::redraw() } else { Reply::none() })
    }

    pub(crate) fn nav_menu_key(&mut self, k: &KeyInput, ctx: &Ctx) -> Option<Reply> {
        let step = self.nav.menu.as_mut()?.key(k, ctx);
        Some(self.nav_step(step))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pages_crumbs_run_control_panel_its_heading_and_the_page() {
        let (crumbs, text) = crumbs(Page::NightLight);
        let labels: Vec<&str> = crumbs.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(
            labels,
            ["Control Panel", "Display and Sound", "Night Light"]
        );
        assert_eq!(text, "Control Panel\\Display and Sound\\Night Light");
        let targets: Vec<Option<Target>> =
            crumbs.iter().map(|c| Target::parse(&c.target)).collect();
        assert_eq!(
            targets,
            [
                Some(Target::Settings),
                Some(Target::Heading(Heading::DisplaySound)),
                Some(Target::Page(Page::NightLight))
            ]
        );
    }
}
