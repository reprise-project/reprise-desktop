use reprisekit::tr;
use std::path::Path;

use repriseconf::search::word_starts;
use reprisefs::apps::{AppEntry, DesktopId, EntryFile};
use reprisekit::startpanel::{ResultGroup, ResultRow, SMALL_ICON};
use std::collections::HashMap;

use crate::compositor::State;
use crate::raster::Canvas;
use crate::search::{Found, Picked, SearchOwner, calc_icon, calc_row, rank_settings};

use super::lists::{app_icon, unread};

const SEARCH_ROWS: usize = 8;
const SEARCH_SETTINGS: usize = 4;

/// The entries among `kept` that `query` word-starts, at most `max`: those it finds by name
/// first, then those it finds by a keyword or their desktop file id ([`terms`]).
pub(super) fn panel_matches(
    query: &str,
    apps: &[AppEntry],
    files: &HashMap<DesktopId, EntryFile>,
    kept: &[bool],
    max: usize,
) -> Vec<usize> {
    let by_names = reprisekit::fuzzy::rank_any(query, apps.iter().map(AppEntry::search_names))
        .into_iter()
        .filter(|&i| apps[i].search_names().any(|n| word_starts(query, n)));
    let with_id = query.trim().chars().count() >= ID_MIN_QUERY;
    let terms = |i: usize| terms(&apps[i], files.get(&apps[i].id), with_id);
    let by_terms = reprisekit::fuzzy::rank_any(query, (0..apps.len()).map(terms))
        .into_iter()
        .filter(|&i| terms(i).any(|n| word_starts(query, n)));
    let mut found: Vec<usize> = Vec::new();
    for i in by_names.chain(by_terms).filter(|&i| kept[i]) {
        if found.len() == max {
            break;
        }
        if !found.contains(&i) {
            found.push(i);
        }
    }
    found
}

/// A query shorter than this finds no program by its desktop file id.
const ID_MIN_QUERY: usize = 3;

/// What else Start search finds `a` by besides its names: its keywords, then (`with_id`) its
/// desktop file id as [`id_words`] gives it.
fn terms<'a>(
    a: &'a AppEntry,
    file: Option<&'a EntryFile>,
    with_id: bool,
) -> impl Iterator<Item = &'a str> {
    let keywords = file
        .into_iter()
        .flat_map(|f| f.keywords.iter().map(String::as_str));
    keywords.chain(with_id.then(|| id_words(&a.id)))
}

/// Code forges whose reverse-DNS ids name the host, then the user (`io.github.user.App`).
const FORGES: [&str; 4] = ["github", "gitlab", "codeberg", "sourceforge"];

/// The part of `id` a search matches: the stem without Reprise's `reprise-` prefix, and for a
/// reverse-DNS id (three segments or more) without the parts many ids share: the first segment
/// (`org.`, `com.`), and on a forge its host and user too. A stem of one or two segments
/// (`python3.12`) stays whole.
fn id_words(id: &DesktopId) -> &str {
    let stem = id.stem();
    let stem = stem.strip_prefix("reprise-").unwrap_or(stem);
    let parts: Vec<&str> = stem.split('.').collect();
    if parts.len() < 3 {
        return stem;
    }
    let skip = if FORGES.contains(&parts[1].to_lowercase().as_str()) && parts.len() > 3 {
        3
    } else {
        1
    };
    let at: usize = parts[..skip].iter().map(|p| p.len() + 1).sum();
    &stem[at..]
}

/// The second line of each of `found`'s rows: an entry sharing its name with another found one
/// shows its `GenericName` or `Comment` ([`EntryFile::subtitle`]), or its desktop file id when it
/// has neither or another such entry shows the same line; the rest show none.
pub(super) fn told_apart(
    found: &[usize],
    apps: &[AppEntry],
    files: &HashMap<DesktopId, EntryFile>,
) -> Vec<String> {
    let shared = |i: usize| {
        found
            .iter()
            .any(|&j| j != i && apps[j].name == apps[i].name)
    };
    let subtitle = |i: usize| files.get(&apps[i].id)?.subtitle.as_deref();
    (found.iter())
        .map(|&i| {
            if !shared(i) {
                return String::new();
            }
            let twin =
                |j: usize| j != i && apps[j].name == apps[i].name && subtitle(j) == subtitle(i);
            match subtitle(i) {
                Some(line) if !found.iter().any(|&j| twin(j)) => line.to_owned(),
                _ => apps[i].id.stem().to_owned(),
            }
        })
        .collect()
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

/// The search's groups and what each holds: the answer, programs, settings, then each found
/// section under its heading, every group but the answer counted. A setting is (name, detail),
/// the detail [`crate::search::Setting::detail`]'s or empty. A found row's detail is its folder
/// (`~` for `home`) or its search provider's description.
pub(super) fn result_groups<'a>(
    calc: Option<&str>,
    apps: &[String],
    settings: &[(String, String)],
    found: impl Iterator<Item = (&'a str, &'a [Found])>,
    home: Option<&Path>,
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
    group(
        ResultKind::Programs,
        tr!("start-search-programs", count = apps.len().to_string()),
        named(apps),
    );
    group(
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
    for (s, (heading, rows)) in found.enumerate() {
        let rows = &rows[..rows.len().min(SEARCH_ROWS)];
        let rows: Vec<ResultRow> = (rows.iter())
            .map(|f| ResultRow {
                name: f.name(),
                icon: None,
                detail: f.detail(home),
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

impl State {
    pub(super) fn start_panel_query_changed(&mut self) {
        let Some(v) = self.start_panel.as_ref() else {
            return;
        };
        let query = v.model.query().to_string();
        self.file_query_changed(SearchOwner::StartPanel, &query, SEARCH_ROWS);
        let State {
            start_panel,
            app_index,
            app_files,
            ..
        } = self;
        if let Some(v) = start_panel.as_mut() {
            // Entries sharing a name all show here, told apart by their second line.
            let shown: Vec<bool> = app_index.iter().map(|a| a.shown).collect();
            v.result_apps = panel_matches(&query, app_index, app_files, &shown, SEARCH_ROWS);
            v.result_settings = rank_settings(&query, app_index, &v.result_apps, SEARCH_SETTINGS);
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
            app_files,
            icons,
            desktop,
            ..
        } = self;
        let Some(v) = start_panel.as_mut() else {
            return;
        };
        let px = v.model.icon_px(SMALL_ICON, scale);
        let names: Vec<String> = v
            .result_apps
            .iter()
            .map(|&i| app_index[i].name.clone())
            .collect();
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
        let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
        let (mut groups, kinds) =
            result_groups(calc.as_deref(), &names, &settings, found, home.as_deref());
        if let Some(k) = kinds.iter().position(|&k| k == ResultKind::Programs) {
            let lines = told_apart(&v.result_apps, app_index, app_files);
            for (row, line) in groups[k].rows.iter_mut().zip(lines) {
                row.detail = line;
            }
        }
        v.result_kinds = kinds;
        let mut icon_rows: Vec<Option<Canvas>> = Vec::new();
        if calc.is_some() {
            icon_rows.push(calc_icon(icons, px));
        }
        icon_rows.extend(
            v.result_apps
                .iter()
                .map(|&i| app_icon(icons, &app_index[i], px)),
        );
        icon_rows.extend(
            v.result_settings
                .iter()
                .map(|s| s.icon(app_index).and_then(|n| unread(icons, &n, px))),
        );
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
        v.model.set_results(groups);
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
