use reprisekit::tr;

use repriseconf::search::word_starts;
use reprisefs::apps::{AppEntry, DesktopId, EntryFile};
use reprisefs::places::UserDirs;
use reprisekit::startpanel::{ResultGroup, ResultRow, SMALL_ICON, Spot};
use std::collections::HashMap;

use crate::compositor::State;
use crate::raster::Canvas;
use crate::search::{
    Found, Picked, SearchOwner, calc_icon, calc_row, found_settings, rank_programs, settings_first,
    with_terms,
};

use super::lists::{app_icon, unread};

const SEARCH_ROWS: usize = 8;
const SEARCH_SETTINGS: usize = 4;

/// The shown entries `query` word-starts, at most `max`: those it finds by name first, then those
/// it finds by a keyword or their desktop file id ([`with_terms`]).
pub(super) fn panel_matches(
    query: &str,
    apps: &[AppEntry],
    files: &HashMap<DesktopId, EntryFile>,
    max: usize,
) -> Vec<usize> {
    let by_names = rank_programs(query, apps, |i| apps[i].search_names())
        .into_iter()
        .filter(|&i| apps[i].search_names().any(|n| word_starts(query, n)));
    with_terms(by_names, std::iter::empty(), query, apps, files, max)
}

fn with_mime<R>(
    desktop: Option<&crate::desktopview::DesktopView>,
    f: impl FnOnce(&reprisefs::apps::MimeDb) -> R,
) -> R {
    match desktop {
        Some(d) => f(&d.mime),
        None => f(&reprisefs::apps::MimeDb::empty()),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ResultKind {
    Calc,
    Programs,
    Settings,
    /// Found section `.0` of the search ([`crate::search::FileSearch::sections`]).
    Found(usize),
}

/// The search's groups and what each holds: the answer, programs, settings (above the programs
/// with `settings_first`), then each found section under its heading, every group but the answer
/// counted. A setting is (name, detail), the detail [`crate::search::Setting::detail`]'s or empty.
/// A found row's detail is its folder ([`UserDirs::shown`]) or its search provider's description.
pub(super) fn result_groups<'a>(
    calc: Option<&str>,
    apps: &[String],
    settings: &[(String, String)],
    settings_first: bool,
    found: impl Iterator<Item = (&'a str, &'a [Found])>,
    dirs: &UserDirs,
) -> (Vec<ResultGroup>, Vec<ResultKind>) {
    let mut groups = Vec::new();
    let mut kinds = Vec::new();
    let mut group = |kind, title: String, rows: Vec<ResultRow>| {
        if !rows.is_empty() {
            groups.push(ResultGroup { title, rows });
            kinds.push(kind);
        }
    };
    let named = |names: &[String]| -> Vec<ResultRow> {
        (names.iter())
            .map(|name| ResultRow {
                name: name.clone(),
                ..ResultRow::default()
            })
            .collect()
    };
    let calc: Vec<String> = calc.map(str::to_string).into_iter().collect();
    group(
        ResultKind::Calc,
        tr!("start-search-calculator"),
        named(&calc),
    );
    let apps = &apps[..apps.len().min(SEARCH_ROWS)];
    let programs = (
        ResultKind::Programs,
        tr!("start-search-programs", count = apps.len().to_string()),
        named(apps),
    );
    let settings = (
        ResultKind::Settings,
        tr!("start-search-settings", count = settings.len().to_string()),
        (settings.iter())
            .map(|(name, detail)| ResultRow {
                name: name.clone(),
                icon: None,
                detail: detail.clone(),
            })
            .collect(),
    );
    let (first, second) = match settings_first {
        true => (settings, programs),
        false => (programs, settings),
    };
    for (kind, title, rows) in [first, second] {
        group(kind, title, rows);
    }
    for (s, (heading, rows)) in found.enumerate() {
        let rows = &rows[..rows.len().min(SEARCH_ROWS)];
        let rows: Vec<ResultRow> = (rows.iter())
            .map(|f| ResultRow {
                name: f.name(),
                icon: None,
                detail: f.detail(dirs),
            })
            .collect();
        group(
            ResultKind::Found(s),
            tr!(
                "start-search-found",
                heading = heading,
                count = rows.len().to_string()
            ),
            rows,
        );
    }
    (groups, kinds)
}

/// A listing's groups, each with its kind.
type Listing<'a> = (&'a [ResultKind], &'a [ResultGroup]);

/// Where row `i` of group `g` of `old` is in `new`: in the group of its kind, the row with its name
/// and detail; of rows that read the same, the one as many down.
fn result_now(old: Listing, new: Listing, g: usize, i: usize) -> Option<(usize, usize)> {
    let (kind, rows) = (old.0.get(g)?, &old.1.get(g)?.rows);
    let row = rows.get(i)?;
    let same = |r: &ResultRow| r.name == row.name && r.detail == row.detail;
    let nth = rows[..i].iter().filter(|r| same(r)).count();
    let to = new.0.iter().position(|k| k == kind)?;
    let rows = new.1.get(to)?.rows.iter().enumerate();
    let (i, _) = rows.filter(|(_, r)| same(r)).nth(nth)?;
    Some((to, i))
}

impl State {
    pub(super) fn start_panel_query_changed(&mut self) {
        let Some(v) = self.start_panel.as_ref() else {
            return;
        };
        let query = v.model.query().to_string();
        self.file_query_changed(SearchOwner::StartPanel, &query, SEARCH_ROWS);
        let live = crate::loginlink::desk_offers(self);
        let State {
            start_panel,
            app_index,
            app_files,
            ..
        } = self;
        if let Some(v) = start_panel.as_mut() {
            // Entries sharing a name all show here, told apart by their second line.
            v.result_apps = panel_matches(&query, app_index, app_files, SEARCH_ROWS);
            v.result_settings =
                found_settings(&query, app_index, &v.result_apps, SEARCH_SETTINGS, live);
            v.settings_first =
                settings_first(&query, app_index, &v.result_apps, &v.result_settings);
            v.answer = calc_row(&query);
        }
        self.start_panel_show_results();
    }

    pub(crate) fn start_panel_found(&mut self) {
        self.start_panel_show_results();
        self.redraw_start_panel();
    }

    pub(super) fn start_panel_show_results(&mut self) {
        crate::tooltip::hover_start_panel(self, None);
        let Some(scale) = self.start_panel_scale() else {
            return;
        };
        let State {
            start_panel,
            app_index,
            icons,
            desktop,
            recent,
            ..
        } = self;
        let Some(v) = start_panel.as_mut() else {
            return;
        };
        let px = v.model.icon_px(SMALL_ICON, scale);
        let names = reprisefs::apps::shown_names(app_index, &v.result_apps);
        let query = v.model.query();
        let settings: Vec<(String, String)> = (v.result_settings.iter())
            .map(|s| {
                let detail = s.detail(query, app_index).unwrap_or_default();
                (s.name(app_index), detail.to_string())
            })
            .collect();
        let calc = v.answer.as_ref().map(|(row, _)| row.clone());
        let sections: Vec<_> = v.search.sections().collect();
        let headings: Vec<_> = sections
            .iter()
            .map(|(source, _)| source.heading())
            .collect();
        let found = (headings.iter())
            .zip(&sections)
            .map(|(heading, (_, rows))| (&**heading, *rows));
        let (mut groups, kinds) = result_groups(
            calc.as_deref(),
            &names,
            &settings,
            v.settings_first,
            found,
            recent.user_dirs(),
        );
        let old_kinds = std::mem::replace(&mut v.result_kinds, kinds);
        let mut icon_rows: Vec<Option<Canvas>> = Vec::new();
        if calc.is_some() {
            icon_rows.push(calc_icon(icons, px));
        }
        let app_icons: Vec<Option<Canvas>> = (v.result_apps.iter())
            .map(|&i| app_icon(icons, &app_index[i], px))
            .collect();
        let setting_icons: Vec<Option<Canvas>> = (v.result_settings.iter())
            .map(|s| s.icon(app_index).and_then(|n| unread(icons, &n, px)))
            .collect();
        let (first, second) = match v.settings_first {
            true => (setting_icons, app_icons),
            false => (app_icons, setting_icons),
        };
        icon_rows.extend(first.into_iter().chain(second));
        with_mime(desktop.as_ref(), |mime| {
            for (source, rows) in v.search.sections() {
                let rows = &rows[..rows.len().min(SEARCH_ROWS)];
                icon_rows.extend(
                    rows.iter()
                        .map(|f| v.search.icon(source, f, mime, icons, px)),
                );
            }
        });
        let rows = groups.iter_mut().flat_map(|g| g.rows.iter_mut());
        for (row, icon) in rows.zip(icon_rows) {
            row.icon = icon;
        }
        for (group, kind) in groups.iter_mut().zip(&v.result_kinds) {
            let ResultKind::Found(s) = *kind else {
                continue;
            };
            for (r, row) in group.rows.iter_mut().enumerate() {
                if let Some(f) = v.search.found(s, r) {
                    row.name = v.search.name(f);
                }
            }
        }
        let old = (&*old_kinds, &*v.model.results);
        let moved = match v.model.walked() {
            Some(Spot::Result(g, i)) => result_now(old, (&v.result_kinds, &groups), g, i),
            _ => None,
        };
        v.model.relist_results(groups, |_, _| moved);
    }

    /// Row `row` of found section `section`, as Enter on it would.
    pub(crate) fn start_panel_open_found(&mut self, section: usize, row: usize) {
        let Some(v) = self.start_panel.as_ref() else {
            return;
        };
        let found = ResultKind::Found(section);
        if let Some(g) = v.result_kinds.iter().position(|k| *k == found) {
            self.start_panel_run_result(g, row);
        }
    }

    pub(super) fn start_panel_run_result(&mut self, g: usize, r: usize) {
        let Some(v) = self.start_panel.as_mut() else {
            return;
        };
        if let Some(&ResultKind::Found(s)) = v.result_kinds.get(g)
            && !v.search.open_now(s, r)
        {
            return;
        }
        let v = &*v;
        let picked = match v.result_kinds.get(g) {
            Some(ResultKind::Calc) => v.answer.clone().map(|(_, a)| Picked::Copy(a)),
            Some(ResultKind::Programs) => (v.result_apps.get(r))
                .and_then(|&a| self.app_index.get(a))
                .map(|e| Picked::App(Box::new(e.clone()))),
            Some(ResultKind::Settings) => v.result_settings.get(r).copied().map(Picked::Setting),
            Some(&ResultKind::Found(s)) => v.search.picked(s, r),
            None => None,
        };
        let query = v.model.query().to_string();
        self.close_start_panel();
        if let Some(picked) = picked {
            self.run_search_pick(picked, &query);
        }
    }
}
