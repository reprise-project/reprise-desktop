//! What the launcher and the Glass Start menu's search box share. A text change cancels the search
//! in flight and takes a new generation from one process-wide counter, so a late answer for older
//! text, or for a closed box, is dropped.

use reprisekit::calc;
use reprisekit::i18n::Separators;
use reprisekit::names::fold;
use reprisekit::tr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use reprisebus::searchprovider::Meta;
use repriseconf::pages::{Hit, PROGRAMS, Page};
use repriseconf::search::word_starts;
use reprisefs::apps::{AppEntry, DesktopId, EntryFile};
use reprisefs::places::UserDirs;
use reprisekit::powerpanel::Choice;
use smithay::reexports::calloop::{LoopHandle, RegistrationToken};
use std::collections::HashMap;

use crate::compositor::State;
use crate::config::{Action, MenuEntry, MenuTarget};
use crate::desktop::Target;
use crate::dialog::Dialog;
use crate::startmenu::StartRow;

pub mod providers;
pub use providers::Provider;

const DEBOUNCE: Duration = Duration::from_millis(150);
const MIN_CHARS: usize = 2;

static GENERATIONS: AtomicU64 = AtomicU64::new(0);

fn next_generation() -> u64 {
    GENERATIONS.fetch_add(1, Ordering::Relaxed) + 1
}

/// Best first: names `query` starts a word of, then keywords and ids ([`with_terms`]), then names
/// that only hold its letters in order. A NoDisplay entry is left out.
pub fn rank_apps(
    query: &str,
    apps: &[AppEntry],
    files: &HashMap<DesktopId, EntryFile>,
    max: usize,
) -> Vec<usize> {
    let by_names = rank_programs(query, apps, |i| apps[i].search_names());
    let (by_starts, loose): (Vec<usize>, Vec<usize>) = (by_names.into_iter())
        .partition(|&i| apps[i].search_names().any(|n| word_starts(query, n)));
    with_terms(by_starts.into_iter(), loose.into_iter(), query, apps, files, max)
}

/// Whether every one of `programs` was found only by letters scattered over a name.
pub fn only_loose(
    query: &str,
    apps: &[AppEntry],
    files: &HashMap<DesktopId, EntryFile>,
    programs: &[usize],
) -> bool {
    let with_id = query.trim().chars().count() >= ID_MIN_QUERY;
    !programs.iter().any(|&i| {
        (apps[i].search_names()).any(|n| reprisekit::fuzzy::from_word_start(query, n))
            || terms(&apps[i], files.get(&apps[i].id), with_id).any(|n| word_starts(query, n))
    })
}

/// Of equally good matches an entry named just `query` leads, then Reprise's own, then the shorter
/// name.
pub(crate) fn rank_programs<'a, N: Iterator<Item = &'a str>>(
    query: &str,
    apps: &[AppEntry],
    names: impl Fn(usize) -> N,
) -> Vec<usize> {
    let mut found = reprisekit::fuzzy::rank_any(query, (0..apps.len()).map(&names));
    let typed = fold(query.trim());
    found.sort_by_cached_key(|&i| {
        let tier = names(i).filter_map(|n| reprisekit::fuzzy::tier(query, n));
        let named = apps[i].search_names().any(|n| fold(n) == typed);
        (std::cmp::Reverse(tier.max()), !named, !reprisefs::apps::is_own(&apps[i]))
    });
    found
}

/// `by_names`, then what `query` finds by [`terms`], then `after`, each once. Of entries sharing a
/// name the one the menus list first leads, so Enter starts it.
pub(crate) fn with_terms(
    by_names: impl Iterator<Item = usize>,
    after: impl Iterator<Item = usize>,
    query: &str,
    apps: &[AppEntry],
    files: &HashMap<DesktopId, EntryFile>,
    max: usize,
) -> Vec<usize> {
    let with_id = query.trim().chars().count() >= ID_MIN_QUERY;
    let terms = |i: usize| terms(&apps[i], files.get(&apps[i].id), with_id);
    let by_terms = rank_programs(query, apps, terms)
        .into_iter()
        .filter(|&i| terms(i).any(|n| word_starts(query, n)));
    // [`rank_settings`] lists it.
    let elsewhere = uninstall_asked(query, apps);
    let mut seen = vec![false; apps.len()];
    let found = (by_names.chain(by_terms).chain(after))
        .filter(|&i| Some(i) != elsewhere)
        .filter(|&i| apps[i].shown && !std::mem::replace(&mut seen[i], true))
        .collect();
    // Before the cap, so a pair across it keeps the menus' first.
    let mut found = listed_first(found, apps);
    found.truncate(max);
    found
}

/// Moves each entry the menus list first before the others of its name.
fn listed_first(found: Vec<usize>, apps: &[AppEntry]) -> Vec<usize> {
    let listed = reprisefs::apps::one_per_name(apps);
    let leads: HashMap<&str, usize> =
        (found.iter()).filter(|&&j| listed[j]).map(|&j| (apps[j].name.as_str(), j)).collect();
    let mut placed = vec![false; apps.len()];
    let mut ordered = Vec::with_capacity(found.len());
    for i in found {
        let lead = leads.get(apps[i].name.as_str()).copied();
        for k in lead.into_iter().chain([i]) {
            if !std::mem::replace(&mut placed[k], true) {
                ordered.push(k);
            }
        }
    }
    ordered
}

const ID_MIN_QUERY: usize = 3;

/// What finds `a` besides its names.
fn terms<'a>(
    a: &'a AppEntry,
    file: Option<&'a EntryFile>,
    with_id: bool,
) -> impl Iterator<Item = &'a str> {
    let words = file
        .into_iter()
        .flat_map(|f| f.generic_names.iter().chain(&f.keywords).map(String::as_str));
    (words.chain(job_words(a))).chain((with_id && !a.is_added()).then(|| id_words(&a.id)))
}

/// Code forges whose reverse-DNS ids name the host, then the user (`io.github.user.App`).
const FORGES: [&str; 4] = ["github", "gitlab", "codeberg", "sourceforge"];

/// The part of `id` a search matches. A reverse-DNS id (three segments or more) goes without the
/// parts many ids share: the first segment, and on a forge its host and user too.
fn id_words(id: &DesktopId) -> &str {
    let stem = id.stem();
    let stem = stem.strip_prefix("reprise-").unwrap_or(stem);
    let parts: Vec<&str> = stem.split('.').collect();
    if parts.len() < 3 {
        return stem;
    }
    let skip =
        if FORGES.contains(&parts[1].to_lowercase().as_str()) && parts.len() > 3 { 3 } else { 1 };
    let at: usize = parts[..skip].iter().map(|p| p.len() + 1).sum();
    &stem[at..]
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowName {
    pub title: String,
    pub app: String,
}

/// Whether the query is the whole name, then its [`reprisekit::fuzzy::tier`].
pub type Tier = (bool, u32);

pub fn name_tier(query: &str, name: &str) -> Option<Tier> {
    let query = query.trim();
    Some((fold(query) == fold(name), reprisekit::fuzzy::tier(query, name)?))
}

/// Best first, by the better tier of title and program; ties keep `wins`' order.
pub fn rank_windows(query: &str, wins: &[WindowName], max: usize) -> Vec<(usize, Tier)> {
    let tier = |n: &str| name_tier(query, n);
    let mut hits: Vec<(usize, Tier)> = (wins.iter().enumerate())
        .filter_map(|(i, w)| Some((i, tier(&w.title).max(tier(&w.app))?)))
        .collect();
    hits.sort_by_key(|&(_, t)| std::cmp::Reverse(t));
    hits.truncate(max);
    hits
}

/// A window that matches as well as the best program goes first, so Enter goes back to a program
/// already open.
pub fn windows_first(best_window: Option<Tier>, best_app: Option<Tier>) -> bool {
    match (best_window, best_app) {
        (Some(w), Some(a)) => w >= a,
        (w, _) => w.is_some(),
    }
}

/// Settings lead when `query` is their first row's whole name and no program's, or names that row
/// (a keyword does not) and starts no word of a program's name; always when it only uninstalls.
pub fn settings_first(
    query: &str,
    apps: &[AppEntry],
    programs: &[usize],
    settings: &[Setting],
) -> bool {
    let Some(first) = settings.first() else {
        return false;
    };
    let mut names = programs.iter().flat_map(|&i| apps[i].search_names());
    if first.whole_name(query, apps).is_some() {
        return !names.any(|n| name_tier(query, n).is_some_and(|(whole, _)| whole));
    }
    let named = match *first {
        Setting::App(i) if apps[i].id == UNINSTALL && is_uninstall(query) => return true,
        Setting::App(i) if apps[i].id == UNINSTALL => true,
        Setting::Act(_) | Setting::Bin | Setting::Place { .. } => true,
        Setting::Page(p) => p.find(query) == Some(Hit::Label),
        Setting::App(i) => repriseconf::pages::program(apps[i].id.as_str())
            .is_some_and(|p| p.find(query, &apps[i].name) == Some(Hit::Label)),
        Setting::Control(..) => false,
    };
    named && !names.any(|n| word_starts(query, n))
}

/// The `Categories` a program has all of, and the words for it.
type Job = (&'static [&'static str], fn() -> String);

/// Everyday words for a kind of program: "movie" finds a video player though no entry says so.
const JOBS: [Job; 5] = [
    (&["Game"], || tr!("start-search-words-game")),
    (&["Email"], || tr!("start-search-words-email")),
    (&["Player", "Video"], || tr!("start-search-words-video")),
    (&["Player", "Audio"], || tr!("start-search-words-audio")),
    (&["WordProcessor"], || tr!("start-search-words-writing")),
];

fn job_words(a: &AppEntry) -> impl Iterator<Item = &str> {
    static WORDS: OnceLock<Vec<Vec<String>>> = OnceLock::new();
    let words = WORDS.get_or_init(|| {
        let split = |(_, words): &Job| repriseconf::pages::split_keywords(&words());
        JOBS.iter().map(split).collect()
    });
    (JOBS.iter().zip(words))
        .filter(|((kind, _), _)| kind.iter().all(|c| a.in_category(c)))
        .flat_map(|(_, words)| words.iter().map(String::as_str))
}

const SETTINGS_MIN_CHARS: usize = 2;
pub(crate) const SETTINGS_PROGRAM: &str = "reprise-settings";
pub const CALC_ICONS: [&str; 2] = ["accessories-calculator", "applications-accessories"];
pub const PAGE_ICON: &str = "preferences-system";

pub fn calc_icon(
    icons: &mut crate::icontheme::IconCache,
    px: i32,
) -> Option<crate::raster::Canvas> {
    crate::icon::unread_first(icons, CALC_ICONS, px).map(Arc::unwrap_or_clone)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Setting {
    Page(Page),
    /// By the id `--focus` takes.
    Control(Page, &'static str),
    App(usize),
    Act(Act),
    Bin,
    /// From [`State::searched_places`].
    Place {
        label: String,
        icon: Option<String>,
        action: Action,
    },
}

/// Start's Shut down options, found only by a whole label or phrase.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Restart,
    ShutDown,
    LogOff,
    Lock,
    SwitchUser,
    Sleep,
    Hibernate,
}

impl Act {
    const ALL: [Act; 7] = [
        Act::Restart,
        Act::ShutDown,
        Act::LogOff,
        Act::Lock,
        Act::SwitchUser,
        Act::Sleep,
        Act::Hibernate,
    ];

    fn label(self) -> String {
        let label = match self {
            Act::Restart => tr!("start-restart"),
            Act::ShutDown => tr!("start-shut-down"),
            Act::LogOff => tr!("start-log-off"),
            Act::Lock => tr!("start-lock"),
            Act::SwitchUser => tr!("start-switch-user"),
            Act::Sleep => tr!("start-sleep"),
            Act::Hibernate => tr!("start-hibernate"),
        };
        reprisekit::text::split_mnemonic(&label).0
    }

    fn icon(self) -> &'static str {
        match self {
            Act::Restart | Act::ShutDown => "system-shutdown",
            Act::LogOff => "system-log-out",
            Act::Lock => "system-lock-screen",
            Act::SwitchUser => "system-users",
            Act::Sleep => "system-suspend",
            Act::Hibernate => "system-hibernate",
        }
    }

    /// Whole phrases only: some of these act on Enter at once.
    fn asked(self, query: &str) -> bool {
        let phrases = match self {
            Act::Restart => tr!("start-search-words-restart"),
            Act::ShutDown => tr!("start-search-words-shut-down"),
            Act::LogOff => tr!("start-search-words-log-off"),
            Act::Lock => tr!("start-search-words-lock"),
            Act::SwitchUser => tr!("start-search-words-switch-user"),
            Act::Sleep => tr!("start-search-words-sleep"),
            Act::Hibernate => tr!("start-search-words-hibernate"),
        };
        let typed = plain_words(query);
        fold(&self.label()) == typed
            || (repriseconf::pages::split_keywords(&phrases).iter()).any(|p| fold(p) == typed)
    }
}

impl Setting {
    pub fn name(&self, apps: &[AppEntry]) -> String {
        match self {
            Setting::Page(p) | Setting::Control(p, _) => p.label().to_string(),
            Setting::App(i) => apps[*i].name.clone(),
            Setting::Act(a) => a.label(),
            Setting::Bin => tr!("desk-recycle-bin"),
            Setting::Place { label, .. } => label.clone(),
        }
    }

    /// None unless `query` is the whole name, less the "..." of a row that opens a box.
    pub fn whole_name(&self, query: &str, apps: &[AppEntry]) -> Option<Tier> {
        name_tier(query, self.name(apps).trim_end_matches("...")).filter(|(whole, _)| *whole)
    }

    pub fn icon(&self, apps: &[AppEntry]) -> Option<String> {
        match self {
            Setting::Page(_) | Setting::Control(..) => Some(PAGE_ICON.to_string()),
            Setting::App(i) => apps[*i].icon.clone(),
            Setting::Act(a) => Some(a.icon().to_string()),
            Setting::Bin => Some("user-trash".to_string()),
            Setting::Place { icon, .. } => icon.clone(),
        }
    }

    /// For the row's grey detail: what `query` matched beyond the name.
    pub fn detail(&self, query: &str, apps: &[AppEntry]) -> Option<String> {
        let found = match *self {
            Setting::Page(p) => p.keyword_for(query),
            Setting::Control(p, id) => p.control_label(id),
            Setting::App(i) if apps[i].id == UNINSTALL => {
                return Some(tr!("start-search-uninstall-detail"));
            }
            Setting::App(i) => {
                repriseconf::pages::program(apps[i].id.as_str())?.keyword_for(query, &apps[i].name)
            }
            Setting::Act(_) | Setting::Bin | Setting::Place { .. } => None,
        };
        found.map(String::from)
    }
}

/// For the start of a word: "uni" asks for something else.
const UNINSTALL_MIN_CHARS: usize = 4;
/// The entry that opens the list of what can be uninstalled.
const UNINSTALL: &str = "reprise-uninstall.desktop";
const ROW_MIN_CHARS: usize = 3;
const UPDATES: &str = "reprise-updates.desktop";

/// What people type for [`UNINSTALL`], folded.
fn uninstall_words() -> Vec<String> {
    let words = repriseconf::pages::split_keywords(&tr!("start-search-words-uninstall"));
    words.iter().map(|w| fold(w)).collect()
}

/// A query starts one of the entry's words, or begins with one before more words; a word for the
/// list counts only whole, as "install" asks for something else.
fn asks_uninstall(query: &str) -> bool {
    let q = plain_words(query);
    let begins = |w: &str| (q.strip_prefix(w)).is_some_and(|r| r.is_empty() || r.starts_with(' '));
    let list = tr!("start-search-words-installed");
    let long = q.chars().count() >= UNINSTALL_MIN_CHARS;
    uninstall_words().iter().any(|w| begins(w) || long && w.starts_with(&q))
        || (repriseconf::pages::split_keywords(&list).iter()).any(|w| begins(&fold(w)))
}

/// [`UNINSTALL`]'s place in `apps` when `query` asks for it.
fn uninstall_asked(query: &str, apps: &[AppEntry]) -> Option<usize> {
    asks_uninstall(query).then(|| apps.iter().position(|a| a.id == UNINSTALL))?
}

/// Whether `query` asks to uninstall and nothing more, one program or several.
fn is_uninstall(query: &str) -> bool {
    uninstall_words().contains(&plain_words(query))
}

/// None unless `entry` is [`UNINSTALL`] and `query` names a program after a word for it.
fn uninstall_argv(query: &str, entry: &AppEntry) -> Option<[String; 4]> {
    if entry.id != UNINSTALL || word_starts(query, &entry.name) {
        return None;
    }
    let q = plain_words(query);
    let name = uninstall_words().iter().find_map(|w| q.strip_prefix(w)?.strip_prefix(' '))?;
    Some(["reprise-updates", "--uninstall", "--find", name].map(String::from))
}

fn plain_words(query: &str) -> String {
    fold(&query.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// The Recycle Bin and `places`, which are no programs.
fn asked_rows(query: &str, places: Vec<Setting>) -> impl Iterator<Item = Setting> {
    let long = query.trim().chars().count() >= ROW_MIN_CHARS;
    let bin = word_starts(query, &tr!("start-search-words-recycle-bin"));
    std::iter::once(Setting::Bin).chain(places).filter(move |s| {
        let found = (bin && *s == Setting::Bin) || word_starts(query, &s.name(&[]));
        (long && found) || s.whole_name(query, &[]).is_some()
    })
}

pub fn found_settings(
    query: &str,
    apps: &[AppEntry],
    programs: &[usize],
    max: usize,
    offered: &[Act],
    places: Vec<Setting>,
) -> Vec<Setting> {
    let mut found: Vec<Setting> = (offered.iter().copied().filter(|a| a.asked(query)))
        .map(Setting::Act)
        .chain(asked_rows(query, places))
        .chain(rank_settings(query, apps, programs, max))
        .collect();
    found.sort_by_cached_key(|s| s.whole_name(query, apps).is_none());
    found.truncate(max);
    found
}

/// What is not installed, or already in `programs`, is left out.
pub fn rank_settings(
    query: &str,
    apps: &[AppEntry],
    programs: &[usize],
    max: usize,
) -> Vec<Setting> {
    if query.trim().chars().count() < SETTINGS_MIN_CHARS {
        return Vec::new();
    }
    let uninstall = uninstall_asked(query, apps);
    let pages = Page::all().filter(|&p| page_installed(p)).filter_map(|p| {
        let hit = p.find(query)?;
        Some((hit, hit.focus().map_or(Setting::Page(p), |id| Setting::Control(p, id))))
    });
    let installed = PROGRAMS.iter().filter_map(|p| {
        let i = apps.iter().position(|a| a.id == p.id)?;
        // The list of what can be uninstalled is the same program.
        if programs.contains(&i) || (uninstall.is_some() && p.id == UPDATES) {
            return None;
        }
        Some((p.find(query, &apps[i].name)?, Setting::App(i)))
    });
    let mut found: Vec<(Hit, Setting)> = pages.chain(installed).collect();
    found.sort_by_key(|&(hit, _)| hit.rank());
    (uninstall.map(Setting::App).into_iter())
        .chain(found.into_iter().map(|(_, s)| s))
        .take(max)
        .collect()
}

/// Under test the Login Manager is never installed, whatever the host has.
fn page_installed(p: Page) -> bool {
    match cfg!(test) {
        true => p != Page::LoginManager,
        false => p.installed(),
    }
}

/// `focus` is a control id.
fn page_argv(page: Page, focus: Option<&str>) -> Vec<String> {
    let mut argv = vec![SETTINGS_PROGRAM, "--page", page.name()];
    argv.extend(focus.iter().flat_map(|&id| ["--focus", id]));
    argv.into_iter().map(String::from).collect()
}

/// The answer row's text and what Enter copies (`= 14` and `14`, `5 km = 3.10686 mi` and
/// `3.10686`), in the locale's separators.
pub fn calc_row(query: &str) -> Option<(String, String)> {
    calc_row_in(query, reprisekit::i18n::separators())
}

/// A month or day as people name files (`2026-12`, `2026-12-23`), which also reads as a sum.
fn is_date(query: &str) -> bool {
    let number = |p: &str, digits: usize, of: std::ops::RangeInclusive<u32>| {
        let plain = p.len() == digits && p.bytes().all(|b| b.is_ascii_digit());
        plain && p.parse().is_ok_and(|n| of.contains(&n))
    };
    let month = |y: &str, m: &str| number(y, 4, 1900..=2099) && number(m, 2, 1..=12);
    match *query.trim().split('-').collect::<Vec<_>>() {
        [y, m] => month(y, m),
        [y, m, d] => month(y, m) && number(d, 2, 1..=31),
        _ => false,
    }
}

fn calc_row_in(query: &str, seps: &Separators) -> Option<(String, String)> {
    if is_date(query) {
        return None;
    }
    let query = calc::ungrouped(query, seps)?;
    let (row, copy) = match calc::answer(&query) {
        Some(answer) => (format!("= {answer}"), answer),
        None => reprisekit::units::answer(&query)?,
    };
    Some((calc::with_decimal(&row, seps), calc::with_decimal(&copy, seps)))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchOwner {
    Launcher,
    StartPanel,
}

/// In the order the sections show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// Names under the home folder.
    Names,
    /// Text and metadata in localsearch's index.
    Contents,
    Provider(Arc<Provider>),
}

impl Source {
    pub fn heading(&self) -> std::borrow::Cow<'_, str> {
        match self {
            Source::Names => tr!("start-search-files").into(),
            Source::Contents => tr!("start-search-contents").into(),
            Source::Provider(p) => (&p.name[..]).into(),
        }
    }

    fn rows(&self, max: usize) -> usize {
        match self {
            Source::Names => max,
            Source::Contents => max.min(CONTENTS_ROWS),
            Source::Provider(_) => max.min(PROVIDER_ROWS),
        }
    }

    /// Names take no `*` or `?`: no fuzzy rank keeps a name for a pattern.
    fn searches(&self, query: &str, files: bool) -> bool {
        let pattern = matches!(self, Source::Names) && reprisekit::glob::is_name_glob(query);
        query.chars().count() >= MIN_CHARS
            && (files || matches!(self, Source::Provider(_)))
            && !pattern
    }

    /// Best first. Blocks: runs on a file job.
    fn find(
        &self,
        query: &str,
        home: &Path,
        max: usize,
        cancel: &AtomicBool,
    ) -> Result<Vec<PathBuf>, reprisefs::search::Unsearchable> {
        Ok(match self {
            Source::Names => {
                let q = reprisefs::search::Query::launcher(query, home);
                let paths = reprisefs::search::try_run(&q, cancel)?.paths;
                (reprisekit::fuzzy::rank_paths(query, &paths).into_iter())
                    .take(max)
                    .map(|i| paths[i].clone())
                    .collect()
            }
            Source::Contents => contents(query, max, cancel),
            Source::Provider(_) => Vec::new(),
        })
    }

    /// The rows found for older text that stay up until `query`'s own answer lands.
    fn kept(&self, query: &str, found: &[Found]) -> Vec<Found> {
        match self {
            Source::Names => (found.iter())
                .filter(|f| {
                    f.path().and_then(Path::file_name).is_some_and(|n| {
                        reprisekit::fuzzy::score_words(query, &n.to_string_lossy()).is_some()
                    })
                })
                .cloned()
                .collect(),
            Source::Contents | Source::Provider(_) => found.to_vec(),
        }
    }
}

const CONTENTS_ROWS: usize = 5;
const PROVIDER_ROWS: usize = 3;
/// For the indexer's whole answer.
const CONTENTS_TIMEOUT: Duration = Duration::from_secs(3);

/// Empty when localsearch is not installed.
fn contents(query: &str, max: usize, cancel: &AtomicBool) -> Vec<PathBuf> {
    let found = reprisebus::session().map_err(|e| e.to_string()).and_then(|conn| {
        reprisebus::localsearch::search(&conn, query, max, CONTENTS_TIMEOUT, cancel)
    });
    match found {
        Ok(urls) => urls.iter().filter_map(|u| reprisefs::dropdata::file_uri_path(u)).collect(),
        Err(e) => {
            log::debug!("content search: {e}");
            Vec::new()
        }
    }
}

/// A note picks nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Found {
    Path(PathBuf),
    Note(String),
    Result(Meta),
}

impl Found {
    pub fn path(&self) -> Option<&Path> {
        match self {
            Found::Path(p) => Some(p),
            Found::Result(_) | Found::Note(_) => None,
        }
    }

    /// A row shows [`FileSearch::name`] instead.
    pub(crate) fn name(&self) -> String {
        match self {
            Found::Path(p) => {
                (p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
            }
            Found::Result(m) => m.name.clone(),
            Found::Note(text) => text.clone(),
        }
    }

    pub fn detail(&self, dirs: &UserDirs) -> String {
        match self {
            Found::Path(p) => p.parent().map(|d| dirs.shown(d)).unwrap_or_default(),
            Found::Result(m) => m.description.clone(),
            Found::Note(_) => String::new(),
        }
    }
}

fn paths(found: Vec<PathBuf>) -> Vec<Found> {
    found.into_iter().map(Found::Path).collect()
}

/// `shown` is the source's last answer without the paths an earlier section shows.
#[derive(Debug)]
struct Section {
    source: Source,
    found: Vec<Found>,
    shown: Vec<Found>,
    /// Whether the rows answer the text in the box, not older text.
    fresh: bool,
}

/// See [`FileSearch::open_now`].
struct Waiting {
    section: usize,
    row: usize,
    name: String,
}

#[derive(Default)]
pub struct FileSearch {
    sections: Vec<Section>,
    /// As the search's job read them: the loop never asks the file system, which may not answer for
    /// a found file.
    facts: std::collections::HashMap<PathBuf, crate::desktop::FileFacts>,
    generation: u64,
    cancel: Option<Arc<AtomicBool>>,
    /// Dropped to stop the providers' search in flight.
    asking: Option<async_channel::Sender<()>>,
    waiting: Option<Waiting>,
    timer: Option<RegistrationToken>,
}

/// Taken before its panel closes.
pub enum Picked {
    Copy(String),
    App(Box<AppEntry>),
    Setting(Setting),
    File(crate::desktop::FileFacts),
    Result(Arc<Provider>, Meta),
    Window(crate::window::WindowId),
}

impl State {
    /// Call it once the panel has closed.
    pub(crate) fn run_search_pick(&mut self, picked: Picked, query: &str) {
        match picked {
            Picked::Copy(answer) => self.clip_copy(&answer),
            Picked::App(entry) => self.launch_app(&entry),
            Picked::Setting(s) => self.open_setting(s, query),
            Picked::File(facts) => self.open_found(&facts),
            Picked::Result(p, m) => self.open_provider(&p, providers::Open::Result(m), query),
            Picked::Window(w) => self.bring_up(w),
        }
    }
}

impl FileSearch {
    pub fn new(contents: bool, providers: Vec<Arc<Provider>>) -> Self {
        let sources = std::iter::once(Source::Names)
            .chain(contents.then_some(Source::Contents))
            .chain(providers.into_iter().map(Source::Provider));
        Self {
            sections: sources
                .map(|source| Section {
                    source,
                    found: Vec::new(),
                    shown: Vec::new(),
                    fresh: false,
                })
                .collect(),
            generation: next_generation(),
            ..Self::default()
        }
    }

    /// A section may be empty.
    pub fn sections(&self) -> impl Iterator<Item = (&Source, &[Found])> {
        (self.sections.iter()).map(|s| (&s.source, s.shown.as_slice()))
    }

    pub fn found(&self, section: usize, row: usize) -> Option<&Found> {
        self.sections.get(section)?.shown.get(row)
    }

    /// None when the row is no file.
    pub fn path(&self, section: usize, row: usize) -> Option<&Path> {
        self.found(section, row)?.path()
    }

    pub fn picked(&self, section: usize, row: usize) -> Option<Picked> {
        match self.result(section, row) {
            Some((p, m)) => Some(Picked::Result(p.clone(), m.clone())),
            None => (self.path(section, row)).map(|p| Picked::File(self.facts_of(p))),
        }
    }

    /// None when the row is no program's result.
    pub fn result(&self, section: usize, row: usize) -> Option<(&Arc<Provider>, &Meta)> {
        let s = self.sections.get(section)?;
        match (&s.source, s.shown.get(row)?) {
            (Source::Provider(p), Found::Result(m)) => Some((p, m)),
            _ => None,
        }
    }

    pub fn is_dir(&self, p: &Path) -> bool {
        self.facts.get(p).is_some_and(|f| f.is_dir)
    }

    /// A plain file when the search did not read it.
    pub fn facts_of(&self, p: &Path) -> crate::desktop::FileFacts {
        (self.facts.get(p).cloned()).unwrap_or_else(|| crate::desktop::FileFacts::plain(p))
    }

    /// `found` is best first.
    pub(crate) fn set(&mut self, section: usize, found: Vec<Found>) {
        let Some(s) = self.sections.get_mut(section) else {
            return;
        };
        s.found = found;
        let mut seen = std::collections::HashSet::new();
        for s in &mut self.sections {
            s.shown = (s.found.iter())
                .filter(|f| f.path().is_none_or(|p| seen.insert(p.to_path_buf())))
                .cloned()
                .collect();
        }
        let sections = &self.sections;
        self.facts.retain(|p, _| {
            (sections.iter()).any(|s| s.found.iter().any(|f| f.path() == Some(p.as_path())))
        });
    }

    /// Whether the row opens now. A note never does, so its pick leaves the panel up. A program's
    /// result kept from older text waits for [`Self::landed`]: its id is for other terms.
    pub fn open_now(&mut self, section: usize, row: usize) -> bool {
        let Some(s) = self.sections.get(section) else {
            return true;
        };
        if let Some(Found::Note(_)) = s.shown.get(row) {
            return false;
        }
        let stale = matches!(s.source, Source::Provider(_)) && !s.fresh;
        if let (true, Some(Found::Result(m))) = (stale, s.shown.get(row)) {
            let name = m.name.clone();
            self.waiting = Some(Waiting { section, row, name });
            return false;
        }
        true
    }

    fn keep(&mut self, section: usize, kept: Vec<Found>) {
        self.set(section, kept);
        if let Some(s) = self.sections.get_mut(section) {
            s.fresh = false;
        }
    }

    /// The section's answer for the text in the box. Returns the row of a pick that waited for it
    /// and still finds the result picked.
    pub(crate) fn landed(&mut self, section: usize, found: Vec<Found>) -> Option<usize> {
        self.set(section, found);
        if let Some(s) = self.sections.get_mut(section) {
            s.fresh = true;
        }
        let w = self.waiting.take_if(|w| w.section == section)?;
        let same = matches!(self.found(section, w.row), Some(Found::Result(m)) if m.name == w.name);
        same.then_some(w.row)
    }

    fn bump(&mut self) -> u64 {
        self.waiting = None;
        self.generation = next_generation();
        if let Some(c) = self.cancel.take() {
            c.store(true, Ordering::Relaxed);
        }
        self.asking = None;
        self.generation
    }

    fn asked(&self, query: &str, files: bool) -> Vec<(usize, Source)> {
        (self.sections.iter().enumerate())
            .filter(|(_, s)| s.source.searches(query, files))
            .map(|(i, s)| (i, s.source.clone()))
            .collect()
    }

    fn accepts(&self, generation: u64) -> bool {
        generation == self.generation
    }

    pub fn stop(&mut self, handle: &LoopHandle<State>) {
        if let Some(c) = &self.cancel {
            c.store(true, Ordering::Relaxed);
        }
        self.asking = None;
        if let Some(t) = self.timer.take() {
            handle.remove(t);
        }
    }
}

fn file_icon_name(
    p: &Path,
    is_dir: bool,
    mime: &reprisefs::apps::MimeDb,
    icons: &crate::icontheme::IconCache,
) -> String {
    if is_dir {
        return "folder".to_string();
    }
    let m = p.file_name().and_then(|n| mime.mime_of_name(&n.to_string_lossy()));
    if m.as_deref() == Some(reprisefs::appimage::MIME) {
        return "application-x-executable".to_string();
    }
    reprisefs::icons::pick_icon(m.as_deref(), &|n| icons.has_unread(n))
}

/// An AppImage's own icon once it is in the Start menu, else its type's.
pub(crate) fn file_row_icon(
    p: &Path,
    is_dir: bool,
    mime: &reprisefs::apps::MimeDb,
    icons: &mut crate::icontheme::IconCache,
    px: i32,
) -> Option<crate::raster::Canvas> {
    let own = entry_icon(p, is_dir);
    let kind = file_icon_name(p, is_dir, mime, icons);
    let names = own.as_deref().into_iter().chain([&*kind]);
    crate::icon::unread_first(icons, names, px).map(std::sync::Arc::unwrap_or_clone)
}

/// The file may not be there.
fn entry_icon(p: &Path, is_dir: bool) -> Option<String> {
    let image = !is_dir && reprisefs::appimage::has_ending(p);
    let icon = image.then(|| reprisefs::appimage::entry_icon(p)).flatten()?;
    icon.into_os_string().into_string().ok()
}

impl FileSearch {
    /// A shortcut goes without its `.desktop`, but one still to be allowed to launch keeps it.
    pub(crate) fn name(&self, f: &Found) -> String {
        let name = f.name();
        let shortcut = (f.path().and_then(|p| self.facts.get(p)))
            .is_some_and(|f| matches!(f.target, Target::Launch(_) | Target::Uri(_)));
        let short = shortcut.then(|| DesktopId::from_file_name(&name)).flatten();
        short.map_or(name, |id| id.stem().to_string())
    }

    pub(crate) fn icon(
        &self,
        source: &Source,
        f: &Found,
        mime: &reprisefs::apps::MimeDb,
        icons: &mut crate::icontheme::IconCache,
        px: i32,
    ) -> Option<crate::raster::Canvas> {
        match (f, source) {
            (Found::Path(p), _) => file_row_icon(p, self.is_dir(p), mime, icons, px),
            (Found::Result(m), Source::Provider(p)) => p.result_icon(m, icons, px),
            (Found::Result(_), _) | (Found::Note(_), _) => None,
        }
    }
}

impl State {
    fn open_waited(&mut self, o: SearchOwner, section: usize, row: usize) {
        match o {
            SearchOwner::Launcher => self.launcher_open_found(section, row),
            SearchOwner::StartPanel => self.start_panel_open_found(section, row),
        }
    }

    fn open_setting(&mut self, s: Setting, query: &str) {
        match s {
            Setting::Page(p) => self.spawn_argv_activated(&page_argv(p, None)),
            Setting::Control(p, id) => self.spawn_argv_activated(&page_argv(p, Some(id))),
            Setting::App(i) => {
                let Some(entry) = self.app_index.get(i).cloned() else {
                    return;
                };
                match uninstall_argv(query, &entry) {
                    Some(argv) => self.spawn_app_activated(&argv, &entry.id.app_id(), None),
                    None => self.launch_app(&entry),
                }
            }
            Setting::Act(a) => self.run_act(a),
            Setting::Bin => self.spawn_argv_activated(&["reprise-explorer", "Recycle Bin"]),
            Setting::Place { action, .. } => self.run_action(&action, 0),
        }
    }

    /// As the Shut down options offer them.
    pub fn offered_acts(&self) -> Vec<Act> {
        let sleeps = !crate::console::disconnect_offered(self);
        let standby = !self.config.power.standby.trim().is_empty();
        (Act::ALL.into_iter())
            .filter(|a| match a {
                Act::SwitchUser => crate::loginlink::desk_offers(self),
                Act::Sleep => sleeps && standby,
                Act::Hibernate => sleeps && self.hibernate_offered(),
                _ => true,
            })
            .collect()
    }

    /// The rows of Glass Start's right column, less one that is a program of the same name.
    pub fn searched_places(&self) -> Vec<Setting> {
        let program = |label: &str, cmd: &str| {
            (self.app_index.iter()).any(|a| a.shown && a.name == label && a.exec_line == cmd)
        };
        let user = crate::lock::shown_name();
        let (dirs, shown) = (self.recent.document_dirs(), &self.config.startmenu_places);
        let mut found = Vec::new();
        // Without Recent Items, which opens no window.
        for row in crate::startmenu::places(false, &dirs, shown) {
            let MenuEntry::Item { label, icon, target: MenuTarget::Action(action), .. } = row
            else {
                continue;
            };
            if !matches!(&action, Action::Spawn(cmd) if program(&label, cmd)) {
                let label = crate::startmenu::expand_label(&label, &user);
                found.push(Setting::Place { label, icon, action });
            }
        }
        found
    }

    /// What closes the programs opens its box with that choice picked, so a word typed into the
    /// search ends no session without a second Enter.
    fn run_act(&mut self, a: Act) {
        let (d, choice) = match a {
            Act::Lock => return self.start_row(StartRow::Lock),
            Act::SwitchUser => return self.start_row(StartRow::SwitchUser),
            Act::Sleep => return self.start_row(StartRow::Sleep),
            Act::Hibernate => return self.start_row(StartRow::Hibernate),
            Act::LogOff => {
                let leave = crate::console::leave_offered(self);
                (Dialog::log_off(leave), Choice::LogOff)
            }
            Act::ShutDown => (self.turn_off_dialog(), Choice::TurnOff),
            Act::Restart => (self.turn_off_dialog(), Choice::Restart),
        };
        self.open_dialog(d.picking(choice));
    }

    pub fn new_search(&self) -> FileSearch {
        let c = &self.config;
        FileSearch::new(
            c.launcher_contents,
            providers::enabled(
                &self.search_providers,
                &self.app_index,
                &c.launcher_providers,
                &c.launcher_providers_off,
                c.launcher_contents,
            ),
        )
    }

    pub fn file_search_mut(&mut self, o: SearchOwner) -> Option<&mut FileSearch> {
        match o {
            SearchOwner::Launcher => self.launcher.as_mut().map(|v| &mut v.search),
            SearchOwner::StartPanel => self.start_panel.as_mut().map(|v| &mut v.search),
        }
    }

    /// Keeps the rows that still fit the new text ([`Source::kept`]) until the next answers land.
    pub fn file_query_changed(&mut self, o: SearchOwner, query: &str, max: usize) {
        let files = self.config.launcher_files;
        let Some(f) = self.file_search_mut(o) else {
            return;
        };
        f.bump();
        let mut searching = false;
        for i in 0..f.sections.len() {
            let s = &f.sections[i];
            let kept = match s.source.searches(query, files) {
                true => s.source.kept(query, &s.found),
                false => Vec::new(),
            };
            searching |= s.source.searches(query, files);
            f.keep(i, kept);
        }
        if let Some(t) = f.timer.take() {
            self.handle.remove(t);
        }
        if !searching {
            return;
        }
        let query = query.to_string();
        let token = crate::timers::once(&self.handle, DEBOUNCE, move |state| {
            if let Some(f) = state.file_search_mut(o) {
                f.timer = None;
            }
            state.file_search_fire(o, &query, max);
        });
        if let Some(f) = self.file_search_mut(o) {
            f.timer = Some(token);
        }
    }

    /// Files on file jobs, the providers together on a thread of their own; each section lands on
    /// its own.
    fn file_search_fire(&mut self, o: SearchOwner, query: &str, max: usize) {
        let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
            return;
        };
        let files = self.config.launcher_files;
        let sender = self.fsjobs.sender();
        let Some(f) = self.file_search_mut(o) else {
            return;
        };
        if let Some(c) = f.cancel.take() {
            c.store(true, Ordering::Relaxed);
        }
        let cancel = Arc::new(AtomicBool::new(false));
        f.cancel = Some(cancel.clone());
        let generation = f.generation;
        let sources = f.asked(query, files);
        let software =
            (sources.iter()).any(|(_, s)| matches!(s, Source::Provider(p) if p.offers_software()));
        let installed = match software {
            true => providers::Installed::of(&self.app_index),
            false => providers::Installed::default(),
        };
        let mut asked = Vec::new();
        for (section, source) in sources {
            let max = source.rows(max);
            if let Source::Provider(p) = source {
                asked.push((section, p, max));
                continue;
            }
            let (query, home, cancel) = (query.to_string(), home.clone(), cancel.clone());
            self.spawn_fs_job(move || {
                if cancel.load(Ordering::Relaxed) {
                    return Box::new(|_| {});
                }
                let best = source.find(&query, &home, max, &cancel);
                let facts = (best.iter().flatten())
                    .map(|p| (p.clone(), crate::desktop::file_facts(p)))
                    .collect();
                let found = match best {
                    Ok(best) => paths(best),
                    Err(why) => vec![Found::Note(why.says())],
                };
                Box::new(move |state: &mut State| {
                    state.files_found(o, generation, section, found, facts)
                })
            });
        }
        if let (false, Some(sender)) = (asked.is_empty(), sender) {
            let asking = providers::ask(asked, query, installed, sender, move |section, found| {
                Box::new(move |state: &mut State| {
                    state.files_found(o, generation, section, found, Default::default())
                })
            });
            if let Some(f) = self.file_search_mut(o) {
                f.asking = asking;
            }
        }
    }

    fn files_found(
        &mut self,
        o: SearchOwner,
        generation: u64,
        section: usize,
        found: Vec<Found>,
        facts: std::collections::HashMap<PathBuf, crate::desktop::FileFacts>,
    ) {
        let Some(f) = self.file_search_mut(o) else {
            return;
        };
        if !f.accepts(generation) {
            return;
        }
        f.facts.extend(facts);
        let waited = f.landed(section, found);
        match o {
            SearchOwner::Launcher => {
                self.show_launcher_found();
                self.redraw_launcher();
            }
            SearchOwner::StartPanel => self.start_panel_found(),
        }
        if let Some(row) = waited {
            self.open_waited(o, section, row);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn win(title: &str, app: &str) -> WindowName {
        WindowName { title: title.into(), app: app.into() }
    }

    #[test]
    fn a_window_matches_by_title_or_program_name_best_first() {
        let wins = [
            win("notes.txt - Text Editor", "Text Editor"),
            win("Reprise - Mozilla Firefox", "Firefox"),
            win("Terminal", "Terminal"),
        ];
        let found: Vec<usize> = rank_windows("fire", &wins, 5).iter().map(|h| h.0).collect();
        assert_eq!(found, [1], "the program's name finds Firefox");
        let found: Vec<usize> = rank_windows("notes", &wins, 5).iter().map(|h| h.0).collect();
        assert_eq!(found, [0], "the title finds the editor");
        let found: Vec<usize> = rank_windows("te", &wins, 5).iter().map(|h| h.0).collect();
        assert_eq!(found, [0, 2], "equal matches in the given order");
        assert_eq!(rank_windows("te", &wins, 1).len(), 1);
        assert!(rank_windows("", &wins, 5).is_empty());
        assert!(rank_windows("zzz", &wins, 5).is_empty());
    }

    #[test]
    fn windows_go_first_when_they_match_at_least_as_well_as_the_best_program() {
        let wins = [win("Reprise - Mozilla Firefox", "Firefox")];
        let w = rank_windows("fire", &wins, 5).first().map(|h| h.1);
        let app = name_tier("fire", "Firefox");
        assert!(windows_first(w, app), "an open Firefox beats starting one");
        let w = rank_windows("ff", &wins, 5).first().map(|h| h.1);
        let app = name_tier("ff", "FF Tool");
        assert!(!windows_first(w, app), "a better program match leads");
        assert!(windows_first(app, None));
        assert!(!windows_first(None, app));
        assert!(!windows_first(None, None));
    }

    #[test]
    fn a_programs_whole_name_starts_it_before_a_web_page_that_mentions_it() {
        let page = win("OpenSCAD - The 3D CAD Modeller - Chromium", "Chromium");
        let open = win("cube.scad", "OpenSCAD");
        let app = name_tier("openscad", "OpenSCAD");
        let best = |wins: &[WindowName]| rank_windows("openscad", wins, 5)[0];
        assert!(!windows_first(Some(best(std::slice::from_ref(&page)).1), app));
        let (first, tier) = best(&[page, open]);
        assert_eq!(first, 1, "its own window before the page");
        assert!(windows_first(Some(tier), app));
    }

    #[test]
    fn a_star_or_question_mark_searches_no_file_names() {
        assert!(Source::Names.searches("notes", true));
        assert!(!Source::Names.searches("*.txt", true));
        assert!(!Source::Names.searches("note?", true));
        assert!(Source::Contents.searches("*.txt", true));
    }

    #[test]
    fn a_found_shortcut_loses_its_ending_only_when_it_opens_as_one() {
        let dir = crate::harness::scratch();
        let entry = "[Desktop Entry]\nType=Application\nName=Letter\nExec=xdg-open /x/a.txt\n";
        let own = dir.join("Shortcut to Letter.txt.desktop");
        reprisefs::apps::write_launcher(&own, entry).expect("write");
        let strange = dir.join("Report.pdf.desktop");
        std::fs::write(&strange, entry).expect("write");
        let mut f = FileSearch::new(false, Vec::new());
        for p in [&own, &strange] {
            f.facts.insert(p.clone(), crate::desktop::file_facts(p));
        }
        assert_eq!(f.name(&Found::Path(own)), "Shortcut to Letter.txt");
        assert_eq!(f.name(&Found::Path(strange)), "Report.pdf.desktop");
    }

    #[test]
    fn a_found_rows_icon_asks_no_stat() {
        let theme = reprisekit::icontheme::IconTheme::load("test", &[]);
        let icons = reprisekit::icontheme::IconCache::new(theme);
        let mime = reprisefs::apps::MimeDb::empty();
        let gone = Path::new("/nonexistent/reprise-found/Reports");
        assert_eq!(file_icon_name(gone, true, &mime, &icons), "folder");
        assert_eq!(file_icon_name(gone, false, &mime, &icons), "text-x-generic");
        let mime = reprisefs::apps::MimeDb::parse(["60:application/vnd.appimage:*.AppImage\n"]);
        let image = Path::new("/nonexistent/reprise-found/cad.AppImage");
        assert_eq!(
            file_icon_name(image, false, &mime, &icons),
            "application-x-executable",
            "one not in the Start menu"
        );
    }

    #[test]
    fn an_appimages_row_wears_its_start_menu_entrys_icon() {
        use crate::raster::Canvas;
        let theme = reprisekit::icontheme::IconTheme::load("test", &[]);
        let mut icons = reprisekit::icontheme::IconCache::new(theme);
        let mime = reprisefs::apps::MimeDb::empty();
        let image = crate::harness::scratch().join("cad-row.AppImage");
        let own = reprisefs::appimage::entry_icon(&image).expect("a data home");
        let row = |icons: &mut _| file_row_icon(&image, false, &mime, icons, 16);
        let mut plain = Canvas::new(16, 16);
        plain.pixels.fill(0xff00_00ff);
        icons.put_files(vec![(own.to_str().unwrap().into(), 16, Some(plain.clone()))]);
        assert_eq!(row(&mut icons).map(|c| c.pixels), Some(plain.pixels));
        icons.put_files(vec![(own.to_str().unwrap().into(), 16, None)]);
        let generic = crate::icon::unread(&mut icons, "application-x-executable", 16);
        assert_eq!(
            row(&mut icons).map(|c| c.pixels),
            generic.map(|c| c.pixels.clone()),
            "one not in the Start menu"
        );
    }

    fn app(name: &str, shown: bool) -> AppEntry {
        AppEntry {
            shown,
            ..crate::harness::app(&format!("{name}.desktop"), name, &name.to_lowercase())
        }
    }

    #[test]
    fn rank_apps_drops_hidden_entries_keeps_each_of_a_shared_name_and_caps() {
        let none = HashMap::new();
        let apps = [app("Notepad", true), app("Notes hidden", false), app("Nautilus", true)];
        assert_eq!(rank_apps("n", &apps, &none, 1).len(), 1);
        assert!(!rank_apps("notes", &apps, &none, 8).contains(&1));
        let twice = [app("Notepad", true), app("Notepad", true)];
        assert_eq!(rank_apps("note", &twice, &none, 8), [0, 1]);
    }

    #[test]
    fn rank_apps_finds_a_translated_entry_by_its_plain_name_too() {
        let apps = [AppEntry { plain_name: Some("Calculator".into()), ..app("Rechner", true) }];
        let none = HashMap::new();
        assert_eq!(rank_apps("calc", &apps, &none, 8), [0]);
        assert_eq!(rank_apps("rech", &apps, &none, 8), [0]);
    }

    #[test]
    fn rank_apps_finds_a_keyword_or_the_desktop_file_id_after_word_start_names_before_loose_ones() {
        let apps = [
            installed("org.gnome.Calculator.desktop", "Calculator"),
            installed("reprise-calc.desktop", "Calculator"),
            app("Grammar Helper", true),
            app("Mahjongg", true),
        ];
        let file = |keywords: &[&str]| EntryFile {
            path: "/x.desktop".into(),
            keywords: keywords.iter().map(|k| k.to_string()).collect(),
            ..Default::default()
        };
        let files = HashMap::from([
            (apps[0].id.clone(), file(&["math", "arithmetic"])),
            (apps[1].id.clone(), file(&[])),
        ]);
        assert_eq!(rank_apps("arith", &apps, &files, 8), [0]);
        assert_eq!(rank_apps("gnome", &apps, &files, 8), [0]);
        assert_eq!(rank_apps("gma", &apps, &files, 8), [2], "fuzzy names only");
        assert_eq!(
            rank_apps("ma", &apps, &files, 8),
            [3, 0, 2],
            "a name it starts a word of, a keyword, then a name holding its letters"
        );
    }

    #[test]
    fn programs_are_loose_when_none_holds_the_query_from_the_start_of_a_word() {
        let apps = [app("Import from Another Desktop", true), app("Todoist", true)];
        let none = HashMap::new();
        let loose = |query: &str, apps: &[AppEntry]| {
            let programs = rank_apps(query, apps, &none, 8);
            (programs.len(), only_loose(query, apps, &none, &programs))
        };
        assert_eq!(loose("todo", &apps[..1]), (1, true));
        assert_eq!(loose("todo", &apps), (2, false));
        assert_eq!(loose("desk", &apps), (1, false));
        for (query, name) in [
            ("ff", "Firefox"),
            ("tm", "Task Manager"),
            ("vsc", "Visual Studio Code"),
            ("gimp", "GNU Image Manipulation Program"),
        ] {
            assert_eq!(loose(query, &[app(name, true)]), (1, false), "{query}");
        }
    }

    #[test]
    fn rank_apps_finds_a_generic_name() {
        let apps = [app("Notepad", true), app("Task Manager", true)];
        let file = |generic: &str| EntryFile {
            path: "/x.desktop".into(),
            generic_names: vec![generic.to_string()],
            ..Default::default()
        };
        let files = HashMap::from([
            (apps[0].id.clone(), file("Text Editor")),
            (apps[1].id.clone(), file("System Monitor")),
        ]);
        assert_eq!(rank_apps("text editor", &apps, &files, 8), [0]);
        assert_eq!(rank_apps("system mon", &apps, &files, 8), [1]);
    }

    #[test]
    fn reprise_programs_are_found_by_what_they_are() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("data/apps");
        let (apps, files) = reprisefs::apps::scan_files(&[dir]);
        let first = |query: &str| {
            let found = rank_apps(query, &apps, &files, 8);
            found.first().map(|&i| apps[i].id.stem().to_owned())
        };
        assert_eq!(first("files").as_deref(), Some("reprise-explorer"));
        assert_eq!(first("file manager").as_deref(), Some("reprise-explorer"));
        assert_eq!(first("text editor").as_deref(), Some("reprise-notepad"));
        assert_eq!(first("system monitor").as_deref(), Some("reprise-taskmgr"));
        assert_eq!(first("write").as_deref(), Some("reprise-notepad"));
        assert_eq!(first("letter").as_deref(), Some("reprise-notepad"));
    }

    #[test]
    fn a_program_is_found_by_the_everyday_words_for_its_kind() {
        let of = |name: &str, categories: &[&str]| AppEntry {
            categories: categories.iter().map(|c| c.to_string()).collect(),
            ..app(name, true)
        };
        let apps = [
            of("Mines", &["GNOME", "Game", "LogicGame"]),
            of("Thunderbird", &["Network", "Email"]),
            of("mpv", &["AudioVideo", "Audio", "Video", "Player"]),
            of("Kdenlive", &["AudioVideo", "Video"]),
            of("Writer", &["Office", "WordProcessor"]),
        ];
        let found = |query: &str| -> Vec<&str> {
            let ranked = rank_apps(query, &apps, &HashMap::new(), 8);
            ranked.into_iter().map(|i| &*apps[i].name).collect()
        };
        assert_eq!(found("game"), ["Mines"]);
        assert_eq!(found("email"), ["Thunderbird"]);
        assert_eq!(found("movie"), ["mpv"], "an editor plays none");
        assert_eq!(found("music"), ["mpv"]);
        assert_eq!(found("letter"), ["Writer"]);
        assert!(rank_settings("letter", &[], &[], 8).is_empty());
        let email = rank_settings("email", &[], &[], 8);
        assert_eq!(email.first(), Some(&Setting::Page(Page::DefaultPrograms)));
    }

    #[test]
    fn a_session_action_is_found_by_its_whole_words_only() {
        let first =
            |q: &str| found_settings(q, &[], &[], 8, &Act::ALL, Vec::new()).first().cloned();
        for (q, act) in [
            ("restart", Act::Restart),
            (" Restart  Computer", Act::Restart),
            ("reboot", Act::Restart),
            ("shut down", Act::ShutDown),
            ("Turn off", Act::ShutDown),
            ("log off", Act::LogOff),
            ("Log out", Act::LogOff),
            ("lock", Act::Lock),
            ("switch user", Act::SwitchUser),
            ("sleep", Act::Sleep),
            ("Stand by", Act::Sleep),
            ("hibernate", Act::Hibernate),
        ] {
            assert_eq!(first(q), Some(Setting::Act(act)), "{q}");
            assert!(settings_first(q, &[], &[], &[Setting::Act(act)]), "{q}");
        }
        for q in ["restar", "re", "shut", "turn", "loc", "log", "sle", "restart notes"] {
            assert!(!matches!(first(q), Some(Setting::Act(_))), "{q}");
        }
        assert!(found_settings("switch user", &[], &[], 8, &[Act::Lock], Vec::new()).is_empty());
        assert_eq!(Setting::Act(Act::LogOff).name(&[]), "Log off");
    }

    #[test]
    fn sleep_and_hibernate_are_found_where_the_shut_down_options_offer_them() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let rests = |s: &mut State| {
            let acts = s.offered_acts();
            [Act::Sleep, Act::Hibernate].map(|a| acts.contains(&a))
        };
        assert_eq!(rests(&mut h.state), [true, true]);
        h.state.config.power.standby = " ".into();
        h.state.no_hibernation = true;
        assert_eq!(rests(&mut h.state), [false, false]);
        let (mut h, _portal, _lock) = crate::console::tests::in_lock_mode();
        let remote = h.from(crate::inputproto::InputSource::Remote, rests);
        assert_eq!(remote, [false, false], "a remote viewer puts no computer to sleep");
    }

    #[test]
    fn a_word_that_ends_the_session_opens_its_box_with_the_choice_picked() {
        use crate::dialog::Outcome;
        use reprisekit::controls::endsession::Goal;
        use reprisekit::controls::form::Key;
        for look in ["classic", "blue", "glass"] {
            let config = format!("[appearance]\ninterface = \"{look}\"\n");
            let mut h = crate::harness::Harness::with_toml(&config);
            h.output("TEST-1", 1024, 768);
            let power = h.state.config.power.clone();
            for (act, does) in [
                (Act::Restart, Outcome::EndSession(Goal::Restart, power.reboot)),
                (Act::ShutDown, Outcome::EndSession(Goal::TurnOff, power.poweroff)),
                (Act::LogOff, Outcome::Act(crate::config::Action::Exit)),
            ] {
                (h.state).run_search_pick(Picked::Setting(Setting::Act(act)), "");
                let [view] = &mut h.state.dialogs.views[..] else {
                    panic!("{look} {act:?}: one box");
                };
                assert_eq!(view.dialog.clone().key(Key::Escape), Outcome::Close);
                assert_eq!(view.dialog.key(Key::Enter), does, "{look} {act:?}");
                h.state.apply_dialog(Outcome::Close);
            }
        }
    }

    fn place(label: &str) -> Setting {
        Setting::Place { label: label.into(), icon: None, action: Action::Run }
    }

    #[test]
    fn the_recycle_bin_and_starts_places_are_found_by_name_the_whole_one_first() {
        let places =
            ["Ann Music", "Music", "Computer", "Run...", "Help and Support", "\u{6587}\u{6863}"];
        let places = places.map(place);
        let first =
            |q: &str| found_settings(q, &[], &[], 8, &Act::ALL, places.to_vec()).first().cloned();
        for (row, found, not) in [
            (Setting::Bin, &["recycle", "Recycle Bin", "trash", "bin"][..], ["tr", "binary"]),
            (place("Help and Support"), &["help", "Help and Support", "support"], ["he", "helper"]),
            (place("Music"), &["music", " Music "], ["mu", "mus"]),
            (place("Computer"), &["computer", "comp"], ["co", "computers"]),
            (place("Run..."), &["run", "RUN"], ["ru", "runner"]),
            (place("\u{6587}\u{6863}"), &["\u{6587}\u{6863}"], ["\u{6587}", "\u{6863}"]),
        ] {
            for q in found {
                assert_eq!(first(q), Some(row.clone()), "{q}");
                assert!(settings_first(q, &[], &[], std::slice::from_ref(&row)), "{q}");
            }
            for q in not {
                assert_ne!(first(q), Some(row.clone()), "{q}");
            }
        }
    }

    #[test]
    fn a_whole_name_goes_above_a_program_that_only_starts_with_it() {
        let apps = [app("Music Player", true), app("Music", true), app("Runner", true)];
        let first = |q: &str, row: &str, programs: &[usize]| {
            settings_first(q, &apps, programs, &[place(row)])
        };
        assert!(first("music", "Music", &[0]) && first("run", "Run...", &[2]));
        assert!(!first("musi", "Music", &[0]));
        assert!(!first("music", "Music", &[0, 1]), "a program of that name");
    }

    #[test]
    fn of_equally_good_matches_reprises_own_programs_lead() {
        let apps = [
            installed("qt5ct.desktop", "Qt5 Settings"),
            installed("qt6ct.desktop", "Qt6 Settings"),
            installed("reprise-settings.desktop", "Reprise Settings"),
            installed("org.example.Reset.desktop", "Reset Tings"),
        ];
        let none = HashMap::new();
        assert_eq!(rank_apps("settings", &apps, &none, 8)[..3], [2, 0, 1]);
        assert_eq!(
            rank_apps("qt5 settings", &apps, &none, 8)[0],
            0,
            "a better match by another program still leads"
        );
    }

    #[test]
    fn a_program_named_just_what_was_typed_leads_reprises_own() {
        let apps = [
            installed("reprise-notes.desktop", "Notes Board"),
            installed("org.gnome.Notes.desktop", "Notes"),
            installed("org.example.Notebook.desktop", "Note"),
        ];
        let none = HashMap::new();
        assert!(reprisefs::apps::is_own(&apps[0]));
        assert_eq!(rank_apps("notes", &apps, &none, 8), [1, 0]);
        assert_eq!(rank_apps("not", &apps, &none, 8), [0, 2, 1]);
    }

    #[test]
    fn of_programs_found_by_an_equal_keyword_reprises_own_lead() {
        let apps = [app("Vim", true), installed("reprise-notepad.desktop", "Notepad")];
        let file = |keyword: &str| EntryFile {
            path: "/x.desktop".into(),
            keywords: vec![keyword.to_string()],
            ..Default::default()
        };
        let files = HashMap::from([
            (apps[0].id.clone(), file("Text")),
            (apps[1].id.clone(), file("Text Editor")),
        ]);
        assert_eq!(rank_apps("text", &apps, &files, 8), [1, 0]);
    }

    #[test]
    fn a_cap_between_two_of_a_name_keeps_the_one_the_menus_list() {
        let apps = [
            app("Calc", true),
            installed("org.gnome.Calculator.desktop", "Calculator"),
            installed("reprise-calc.desktop", "Calculator"),
        ];
        let none = HashMap::new();
        assert_eq!(rank_apps("calc", &apps, &none, 3), [0, 2, 1]);
        assert_eq!(rank_apps("calc", &apps, &none, 2), [0, 2]);
    }

    fn installed(id: &str, name: &str) -> AppEntry {
        AppEntry { id: id.parse().unwrap(), ..app(name, true) }
    }

    fn as_pages(found: Vec<Setting>) -> Vec<Setting> {
        found
            .into_iter()
            .map(|s| match s {
                Setting::Control(p, _) => Setting::Page(p),
                s => s,
            })
            .collect()
    }

    #[test]
    fn a_query_to_uninstall_lists_its_row_above_a_program_found_by_keyword() {
        let apps = [
            installed("org.gnome.Software.desktop", "Software"),
            installed("putty.desktop", "Uninstall PuTTY"),
            installed("remmina.desktop", "Remmina"),
            installed(UNINSTALL, "Uninstall a Program"),
        ];
        let first = |q: &str, programs: &[usize]| {
            settings_first(q, &apps, programs, &rank_settings(q, &apps, programs, 8))
        };
        for q in ["uninstall", "Remove program", "remove  programs"] {
            assert!(first(q, &[0, 1]), "{q}");
        }
        assert!(first("uninstall gimp", &[0]) && first("unins", &[0]));
        assert!(!first("uninstall putty", &[1]) && !first("remm", &[2]));
    }

    #[test]
    fn settings_are_found_by_name_then_by_keyword() {
        let apps = [installed("reprise-power.desktop", "Power Options")];
        let rank = |q: &str| as_pages(rank_settings(q, &apps, &[], 8));
        assert_eq!(
            rank("mouse")[..3],
            [Page::Mouse, Page::Cursor, Page::Touchpad].map(Setting::Page),
            "Mouse and Mouse Pointer by name, then Touchpad by a keyword, each once"
        );
        assert_eq!(
            rank("power"),
            [Setting::App(0), Setting::Page(Page::StartMenu)],
            "Power Options by name, then the Start menu's power button"
        );
        let dis = rank("dis");
        assert_eq!(dis[0], Setting::Page(Page::Display));
        assert!(
            dis.contains(&Setting::Page(Page::NightLight)),
            "the start of Night Light's keyword \"display\""
        );
        assert!(rank("w").is_empty(), "one character finds nothing");
    }

    #[test]
    fn a_query_asking_how_to_uninstall_finds_the_uninstall_row_first() {
        let apps = [
            installed("reprise-updates.desktop", "Software Updates"),
            installed(UNINSTALL, "Uninstall a Program"),
        ];
        let rank = |q: &str| rank_settings(q, &apps, &[], 8);
        let programs = |q: &str| rank_apps(q, &apps, &HashMap::new(), 8);
        for q in [
            "uninstall",
            "Uninstall a program",
            "Uninstall firefox",
            "remove",
            "remove  program",
            "Add or Remove",
            "unin",
            "programs",
            "Installed",
            "installed programs",
        ] {
            assert_eq!(rank(q).first(), Some(&Setting::App(1)), "{q}");
            assert!(!programs(q).contains(&1), "{q}: listed once");
        }
        for q in ["uni", "removal", "program", "install", "startup programs"] {
            assert!(!rank(q).contains(&Setting::App(1)), "{q}");
        }
        assert_eq!(programs("uni"), [1]);
        assert_eq!(rank("uninstall"), [Setting::App(1)]);
        assert_eq!(rank("firmware"), [Setting::App(0)]);
        let list = |q: &str| uninstall_argv(q, &apps[1]);
        for (q, name) in [("Uninstall  Firefox", "firefox"), ("remove programs k3b", "k3b")] {
            assert_eq!(list(q).unwrap(), ["reprise-updates", "--uninstall", "--find", name]);
        }
        for q in ["uninstall", "Uninstall a Program", "installed programs", "unin"] {
            assert_eq!(list(q), None, "{q}");
        }
        let detail = Setting::App(1).detail("uninstall", &apps);
        assert_eq!(detail.unwrap(), "Lists what is installed");
    }

    #[test]
    fn a_program_named_after_uninstall_goes_to_the_list_with_the_start() {
        crate::spawn::record();
        let mut h = crate::harness::Harness::new();
        let entry =
            AppEntry { exec_line: "plain-start".into(), ..installed(UNINSTALL, "Uninstall") };
        h.state.app_index = [entry].into();
        for q in ["programs", "uninstall k3b"] {
            h.state.run_search_pick(Picked::Setting(Setting::App(0)), q);
        }
        assert_eq!(crate::spawn::recorded(), ["plain-start", "reprise-updates"]);
    }

    #[test]
    fn a_control_label_finds_its_page_after_names_and_keywords() {
        let rank = |q: &str| rank_settings(q, &[], &[], 8);
        // Read back from the page's own hit.
        let tier = |q: &str, s: &Setting| match s {
            Setting::Page(p) | Setting::Control(p, _) => {
                p.find(q).unwrap_or_else(|| panic!("{p:?} is listed for {q:?}")).rank()
            }
            Setting::App(_) => panic!("no programs installed"),
            s => panic!("{q:?} does not ask for {s:?}"),
        };
        assert!(rank("repeat delay").contains(&Setting::Control(Page::Keyboard, "repeat_delay")));
        for q in ["keyboard", "hours", "dis"] {
            let tiers: Vec<u8> = rank(q).iter().map(|s| tier(q, s)).collect();
            assert!(tiers.is_sorted(), "{q}: {tiers:?}");
        }
        assert_eq!(rank("keyboard").first(), Some(&Setting::Page(Page::Keyboard)));
        assert_eq!(
            rank("hours")[..2],
            [
                Setting::Control(Page::Notifications, "quiet_hours"),
                Setting::Control(Page::Appearance, "dark_from")
            ],
            "the keyword's control before an earlier page's control label"
        );
    }

    #[test]
    fn the_page_holding_the_control_a_keyword_names_ranks_before_pages_that_only_mention_it() {
        let rank = rank_settings("text size", &[], &[], 8);
        assert!(
            matches!(rank[0], Setting::Control(Page::TextKeys, _)),
            "Text and Keys first: {rank:?}"
        );
        assert!(rank.contains(&Setting::Page(Page::FontsAndIcons)));
    }

    #[test]
    fn a_settings_row_names_the_keyword_or_control_it_was_found_by() {
        let first = |q: &str| {
            let s = rank_settings(q, &[], &[], 8).swap_remove(0);
            let detail = s.detail(q, &[]);
            (s, detail.unwrap_or_default())
        };
        assert_eq!(first("disk"), (Setting::Page(Page::Advanced), "low disk space".into()));
        assert_eq!(
            first("quiet hours"),
            (
                Setting::Control(Page::Notifications, "quiet_hours"),
                "Hold notifications during quiet hours".into()
            ),
            "the control the page opens on"
        );
    }

    #[test]
    fn a_control_row_opens_its_page_focused() {
        assert_eq!(
            page_argv(Page::Keyboard, Some("repeat_delay")),
            ["reprise-settings", "--page", "keyboard", "--focus", "repeat_delay"]
        );
        assert_eq!(
            page_argv(Page::NightLight, None),
            ["reprise-settings", "--page", "night-light"]
        );
    }

    #[test]
    fn a_settings_program_listed_or_missing_is_left_out() {
        let apps = [installed("reprise-network.desktop", "Network Connections")];
        let no_app = |found: Vec<Setting>| !found.iter().any(|s| matches!(s, Setting::App(_)));
        assert!(no_app(rank_settings("network", &apps, &[0], 8)));
        assert!(no_app(rank_settings("bluetooth", &apps, &[], 8)));
        assert_eq!(rank_settings("sc", &apps, &[], 1).len(), 1, "capped");
    }

    #[test]
    fn a_sum_gets_an_answer_row_and_a_plain_number_none() {
        assert_eq!(calc_row("2+3*4"), Some(("= 14".into(), "14".into())));
        assert_eq!(calc_row("42"), None);
        assert_eq!(calc_row("notes"), None);
        for date in ["2026-12", "2026-12-23"] {
            assert_eq!(calc_row(date), None, "{date} names a file");
        }
        for (sum, answer) in [
            ("2026 - 12", "2014"),
            ("2026-13", "2013"),
            ("2026-1", "2025"),
            ("2000-10-500", "1490"),
        ] {
            assert_eq!(calc_row(sum).map(|r| r.1).as_deref(), Some(answer));
        }
        assert_eq!(calc_row("5 km in mi"), Some(("5 km = 3.10686 mi".into(), "3.10686".into())));
    }

    #[test]
    fn a_comma_decimal_locale_reads_writes_and_copies_its_comma() {
        let seps = Separators::new(".", ",");
        let row = |q| calc_row_in(q, &seps);
        assert_eq!(row("1,5+1"), Some(("= 2,5".into(), "2,5".into())));
        assert_eq!(row("2.5*2"), Some(("= 5".into(), "5".into())), "a point too");
        assert_eq!(
            row("1.000+0,5"),
            Some(("= 1000,5".into(), "1000,5".into())),
            "a group separator before three digits"
        );
        assert_eq!(row("2,5 km in m"), Some(("2,5 km = 2500 m".into(), "2500".into())));
        assert_eq!(row("1,5"), None);
    }

    #[test]
    fn a_stale_answer_is_dropped() {
        let mut f = FileSearch::new(true, Vec::new());
        let g = f.bump();
        let now = f.bump();
        assert!(!f.accepts(g));
        assert!(f.accepts(now));
    }

    #[test]
    fn an_answer_for_a_closed_search_box_fits_no_later_one() {
        let mut first = FileSearch::new(true, Vec::new());
        let stale = first.bump();
        let mut second = FileSearch::new(true, Vec::new());
        assert!(!second.accepts(stale));
        second.bump();
        assert!(!second.accepts(stale), "after the second's own bump too");
    }

    fn found(ps: &[&str]) -> Vec<Found> {
        ps.iter().map(|p| Found::Path(p.into())).collect()
    }

    fn calc() -> Arc<Provider> {
        Arc::new(Provider {
            addr: reprisebus::searchprovider::Address {
                bus_name: "org.example.Calc".into(),
                path: "/".into(),
            },
            name: "Calculator".into(),
            icon: None,
            app: reprisefs::apps::DesktopId::from_file_name("org.example.Calc.desktop").unwrap(),
        })
    }

    fn result(id: &str) -> Found {
        named(id, &format!("{id} = 5"))
    }

    fn named(id: &str, name: &str) -> Found {
        Found::Result(Meta {
            id: id.into(),
            name: name.into(),
            description: String::new(),
            gicon: None,
            clipboard_text: None,
        })
    }

    #[test]
    fn a_file_found_by_name_is_left_out_of_the_contents_whichever_lands_first() {
        let mut f = FileSearch::new(true, Vec::new());
        f.set(1, found(&["/h/a.txt", "/h/b.pdf"]));
        let shown = |f: &FileSearch| -> Vec<(Source, Vec<Found>)> {
            f.sections().map(|(s, p)| (s.clone(), p.to_vec())).collect()
        };
        assert_eq!(
            shown(&f),
            [(Source::Names, vec![]), (Source::Contents, found(&["/h/a.txt", "/h/b.pdf"]))]
        );
        f.set(0, found(&["/h/b.pdf", "/h/c.md"]));
        assert_eq!(
            shown(&f),
            [
                (Source::Names, found(&["/h/b.pdf", "/h/c.md"])),
                (Source::Contents, found(&["/h/a.txt"]))
            ]
        );
        assert_eq!(f.path(1, 0), Some(Path::new("/h/a.txt")));
        assert_eq!(f.path(1, 1), None);
        f.set(0, Vec::new());
        assert_eq!(f.path(1, 1), Some(Path::new("/h/b.pdf")), "back once names drop it");
    }

    #[test]
    fn the_note_of_a_refused_search_reads_as_a_row_that_picks_nothing() {
        let mut f = FileSearch::new(false, Vec::new());
        let says = reprisefs::search::Unsearchable::NoIndex.says();
        f.set(0, vec![Found::Note(says.clone())]);
        let rows: Vec<String> = f.sections().flat_map(|(_, r)| r.iter().map(Found::name)).collect();
        assert_eq!(rows, [says]);
        assert!(f.picked(0, 0).is_none());
        assert!(f.path(0, 0).is_none());
        assert!(!f.open_now(0, 0), "a pick on it leaves the panel up");
        assert!(Source::Names.kept("notes", &f.sections[0].found).is_empty(), "new text drops it");
    }

    #[test]
    fn each_provider_gets_a_section_after_the_files_with_its_results() {
        let p = calc();
        let mut f = FileSearch::new(true, vec![p.clone()]);
        let heads: Vec<String> = f.sections().map(|(s, _)| s.heading().into_owned()).collect();
        assert_eq!(heads, ["Files", "Contents", "Calculator"]);
        f.set(2, vec![result("a"), result("b")]);
        let (provider, meta) = f.result(2, 1).expect("a program's result");
        assert_eq!((provider, meta.id.as_str()), (&p, "b"));
        assert_eq!(f.path(2, 0), None);
        assert_eq!(f.result(0, 0), None);
    }

    #[test]
    fn content_search_off_has_no_contents_section_and_asks_only_names_and_programs() {
        let off = FileSearch::new(false, vec![calc()]);
        let heads: Vec<String> = off.sections().map(|(s, _)| s.heading().into_owned()).collect();
        assert_eq!(heads, ["Files", "Calculator"]);
        let asked: Vec<Source> =
            (off.asked("quarterly", true).into_iter()).map(|(_, s)| s).collect();
        assert_eq!(asked, [Source::Names, Source::Provider(calc())]);
        let on = FileSearch::new(true, vec![calc()]);
        let asked: Vec<Source> =
            (on.asked("quarterly", true).into_iter()).map(|(_, s)| s).collect();
        assert_eq!(asked, [Source::Names, Source::Contents, Source::Provider(calc())]);
    }

    #[test]
    fn new_text_keeps_the_names_that_still_match_and_every_content_and_program_row() {
        let rows = found(&["/h/notes.txt", "/h/budget.ods"]);
        assert_eq!(Source::Names.kept("note", &rows), found(&["/h/notes.txt"]));
        assert_eq!(Source::Names.kept("txt not", &rows), found(&["/h/notes.txt"]));
        assert_eq!(Source::Contents.kept("note", &rows), rows);
        let results = vec![result("a")];
        assert_eq!(Source::Provider(calc()).kept("x", &results), results);
    }

    #[test]
    fn a_program_result_picked_from_rows_kept_from_older_text_opens_from_the_new_answer() {
        let mut f = FileSearch::new(false, vec![calc()]);
        assert_eq!(f.landed(1, vec![result("2+3")]), None);
        assert!(f.open_now(1, 0), "the rows answer the text");
        f.keep(1, vec![result("2+3")]);
        assert!(f.open_now(0, 0), "a file is no program result");
        assert!(!f.open_now(1, 0), "kept from older text");
        assert_eq!(f.landed(1, vec![named("2+34", "2+3 = 5")]), Some(0));
        assert_eq!(f.result(1, 0).unwrap().1.id, "2+34");

        f.keep(1, vec![named("a", "budget.ods"), named("b", "notes.txt")]);
        assert!(!f.open_now(1, 0));
        assert_eq!(
            f.landed(1, vec![named("c", "notes.txt"), named("d", "budget.ods")]),
            None,
            "row 0 of the answer is another result than the one picked"
        );

        f.keep(1, vec![result("2+4")]);
        assert!(!f.open_now(1, 0));
        f.bump();
        assert_eq!(f.landed(1, vec![result("2+45")]), None, "newer text drops the pick");
        f.keep(1, vec![result("2+45")]);
        assert!(!f.open_now(1, 0));
        assert_eq!(f.landed(1, Vec::new()), None);
    }

    #[test]
    fn programs_are_asked_from_two_characters_even_with_file_search_off() {
        let p = Source::Provider(calc());
        assert!(!p.searches("a", true));
        assert!(p.searches("ab", false));
        assert!(!Source::Names.searches("a", true));
        assert!(Source::Names.searches("ab", true));
        assert!(!Source::Contents.searches("ab", false));
    }
}
