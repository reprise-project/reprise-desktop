//! What the launcher and the Glass Start menu's search box share: the calculator
//! row, fuzzy app ranking, settings rows and the debounced search for files and programs'
//! results, one section per [`Source`]. Every text change cancels the search in flight and
//! takes a new generation from one process-wide counter, so a late answer for older text, or
//! for a closed box, is dropped.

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
use reprisekit::controls::launcher::FoundRow;
use reprisekit::powerpanel::Choice;
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::reexports::calloop::{LoopHandle, RegistrationToken};
use std::collections::HashMap;

use crate::compositor::State;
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

/// The shown entries `query` finds, best first, at most `max`: those it word-starts a name of,
/// then those it finds by a keyword or their desktop file id ([`with_terms`]), then the rest whose
/// names hold its letters in order. Entries sharing a name all show; a NoDisplay entry opens files
/// but is not offered to launch.
pub fn rank_apps(
    query: &str,
    apps: &[AppEntry],
    files: &HashMap<DesktopId, EntryFile>,
    max: usize,
) -> Vec<usize> {
    let by_names = rank_programs(query, apps, |i| apps[i].search_names());
    let (by_starts, loose): (Vec<usize>, Vec<usize>) = (by_names.into_iter())
        .partition(|&i| apps[i].search_names().any(|n| word_starts(query, n)));
    with_terms(
        by_starts.into_iter(),
        loose.into_iter(),
        query,
        apps,
        files,
        max,
    )
}

/// Whether [`rank_apps`] found every one of `programs` only by letters scattered over a name, from
/// no word's start on ([`reprisekit::fuzzy::from_word_start`]).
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

/// The entries `query` finds by one of their `names`, best first. Of equally good matches
/// ([`reprisekit::fuzzy::tier`]) an entry named just `query` leads, then Reprise's own, then the
/// shorter name.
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
        (
            std::cmp::Reverse(tier.max()),
            !named,
            !reprisefs::apps::is_own(&apps[i]),
        )
    });
    found
}

/// The shown entries of `by_names`, then those `query` word-starts a keyword or the desktop file
/// id of ([`terms`]), then those of `after`, each once, at most `max`. Of entries sharing a name,
/// the one the menus list first ([`reprisefs::apps::one_per_name`]) leads, so Enter starts it.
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
    let mut seen = vec![false; apps.len()];
    let found = (by_names.chain(by_terms).chain(after))
        .filter(|&i| apps[i].shown && !std::mem::replace(&mut seen[i], true))
        .collect();
    // Reordered before the cap, so a pair across it keeps the menus' first.
    let mut found = listed_first(found, apps);
    found.truncate(max);
    found
}

/// `found` with each entry the menus list first moved before the others of its name.
fn listed_first(found: Vec<usize>, apps: &[AppEntry]) -> Vec<usize> {
    let listed = reprisefs::apps::one_per_name(apps);
    let leads: HashMap<&str, usize> = (found.iter())
        .filter(|&&j| listed[j])
        .map(|&j| (apps[j].name.as_str(), j))
        .collect();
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

/// A query shorter than this finds no program by its desktop file id.
const ID_MIN_QUERY: usize = 3;

/// What else a search finds `a` by besides its names: its generic names and keywords, the words for
/// its kind ([`JOBS`]), then (`with_id`) its desktop file id as [`id_words`] gives it.
fn terms<'a>(
    a: &'a AppEntry,
    file: Option<&'a EntryFile>,
    with_id: bool,
) -> impl Iterator<Item = &'a str> {
    let words = file.into_iter().flat_map(|f| {
        f.generic_names
            .iter()
            .chain(&f.keywords)
            .map(String::as_str)
    });
    (words.chain(job_words(a))).chain((with_id && !a.is_added()).then(|| id_words(&a.id)))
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

/// An open window as the launcher finds it: its title and its program's name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowName {
    pub title: String,
    pub app: String,
}

/// How well a query finds a name: whether it is the whole name, then its
/// [`reprisekit::fuzzy::tier`].
pub type Tier = (bool, u32);

pub fn name_tier(query: &str, name: &str) -> Option<Tier> {
    let tier = reprisekit::fuzzy::tier(query, name)?;
    Some((fold(query.trim()) == fold(name), tier))
}

/// The windows `query` finds, best first, at most `max`, each with its tier
/// ([`name_tier`]): the better of its title's and its program's.
/// Ties keep `wins`' order.
pub fn rank_windows(query: &str, wins: &[WindowName], max: usize) -> Vec<(usize, Tier)> {
    let tier = |n: &str| name_tier(query, n);
    let mut hits: Vec<(usize, Tier)> = (wins.iter().enumerate())
        .filter_map(|(i, w)| Some((i, tier(&w.title).max(tier(&w.app))?)))
        .collect();
    hits.sort_by_key(|&(_, t)| std::cmp::Reverse(t));
    hits.truncate(max);
    hits
}

/// Whether the window rows go above the program rows: the best window matches at
/// least as well as the best program, so Enter goes back to a program already open. A program's
/// whole name starts it before another window that only mentions it, as a web page does.
pub fn windows_first(best_window: Option<Tier>, best_app: Option<Tier>) -> bool {
    match (best_window, best_app) {
        (Some(w), Some(a)) => w >= a,
        (w, _) => w.is_some(),
    }
}

/// Whether the settings rows go above the program rows: the first of `settings` is an [`Act`], the
/// Recycle Bin or found by its own name, and `query` finds none of `programs` by name, only by a
/// keyword, generic name or id. A query that asks to uninstall and nothing more finds
/// [`Setting::Uninstall`] above all programs.
pub fn settings_first(
    query: &str,
    apps: &[AppEntry],
    programs: &[usize],
    settings: &[Setting],
) -> bool {
    let named = match settings.first() {
        Some(Setting::Uninstall) if is_uninstall(query) => return true,
        Some(Setting::Uninstall) => true,
        Some(Setting::Act(_) | Setting::Bin) => true,
        Some(Setting::Page(p)) => p.find(query) == Some(Hit::Label),
        Some(&Setting::App(i)) => repriseconf::pages::program(apps[i].id.as_str())
            .is_some_and(|p| p.find(query, &apps[i].name) == Some(Hit::Label)),
        _ => false,
    };
    named && !(programs.iter()).any(|&i| apps[i].search_names().any(|n| word_starts(query, n)))
}

/// The `Categories` a program has all of, and the words for it.
type Job = (&'static [&'static str], fn() -> String);

/// Everyday words for what a kind of program is for, by the `Categories` that make it one: "movie"
/// finds a video player though no entry says so.
const JOBS: [Job; 5] = [
    (&["Game"], || tr!("start-search-words-game")),
    (&["Email"], || tr!("start-search-words-email")),
    (&["Player", "Video"], || tr!("start-search-words-video")),
    (&["Player", "Audio"], || tr!("start-search-words-audio")),
    (&["WordProcessor"], || tr!("start-search-words-writing")),
];

/// The words of [`JOBS`] that fit `a`.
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

/// The calculator row's icon at `px`: the first of [`CALC_ICONS`] that draws
/// ([`crate::icon::unread_first`]).
pub fn calc_icon(
    icons: &mut crate::icontheme::IconCache,
    px: i32,
) -> Option<crate::raster::Canvas> {
    crate::icon::unread_first(icons, CALC_ICONS, px).map(Arc::unwrap_or_clone)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setting {
    Page(Page),
    /// A control on the page, by the id `--focus` takes.
    Control(Page, &'static str),
    App(usize),
    /// The list of what can be uninstalled, for a query that asks ([`asks_uninstall`]).
    Uninstall,
    Act(Act),
    /// The Recycle Bin, which is no program entry.
    Bin,
}

/// What Start's Shut down options do, offered to a query that is all of what people type for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Restart,
    ShutDown,
    LogOff,
    Lock,
    SwitchUser,
}

impl Act {
    const ALL: [Act; 5] = [
        Act::Restart,
        Act::ShutDown,
        Act::LogOff,
        Act::Lock,
        Act::SwitchUser,
    ];

    fn label(self) -> String {
        let label = match self {
            Act::Restart => tr!("start-restart"),
            Act::ShutDown => tr!("start-shut-down"),
            Act::LogOff => tr!("start-log-off"),
            Act::Lock => tr!("start-lock"),
            Act::SwitchUser => tr!("start-switch-user"),
        };
        reprisekit::text::split_mnemonic(&label).0
    }

    fn icon(self) -> &'static str {
        match self {
            Act::Restart | Act::ShutDown => "system-shutdown",
            Act::LogOff => "system-log-out",
            Act::Lock => "system-lock-screen",
            Act::SwitchUser => "system-users",
        }
    }

    /// Whether `query` is its label or one of its phrases, whole: Lock and Switch User act on Enter
    /// at once, so the start of a word finds nothing.
    fn asked(self, query: &str) -> bool {
        let phrases = match self {
            Act::Restart => tr!("start-search-words-restart"),
            Act::ShutDown => tr!("start-search-words-shut-down"),
            Act::LogOff => tr!("start-search-words-log-off"),
            Act::Lock => tr!("start-search-words-lock"),
            Act::SwitchUser => tr!("start-search-words-switch-user"),
        };
        let typed = fold(&query.split_whitespace().collect::<Vec<_>>().join(" "));
        fold(&self.label()) == typed
            || (repriseconf::pages::split_keywords(&phrases).iter()).any(|p| fold(p) == typed)
    }
}

impl Setting {
    pub fn name(self, apps: &[AppEntry]) -> String {
        match self {
            Setting::Page(p) | Setting::Control(p, _) => p.label().to_string(),
            Setting::App(i) => apps[i].name.clone(),
            Setting::Uninstall => tr!("start-search-uninstall"),
            Setting::Act(a) => a.label(),
            Setting::Bin => tr!("desk-recycle-bin"),
        }
    }

    pub fn icon(self, apps: &[AppEntry]) -> Option<String> {
        match self {
            Setting::Page(_) | Setting::Control(..) => Some(PAGE_ICON.to_string()),
            Setting::App(i) => apps[i].icon.clone(),
            Setting::Uninstall => Some(UNINSTALL_ICON.to_string()),
            Setting::Act(a) => Some(a.icon().to_string()),
            Setting::Bin => Some("user-trash".to_string()),
        }
    }

    /// What `query` found it by beyond its name, for the row's grey detail: the label of the
    /// control it focuses, else the keyword; for [`Setting::Uninstall`], what it opens.
    pub fn detail(self, query: &str, apps: &[AppEntry]) -> Option<String> {
        let found = match self {
            Setting::Page(p) => p.keyword_for(query),
            Setting::Control(p, id) => p.control_label(id),
            Setting::App(i) => {
                repriseconf::pages::program(apps[i].id.as_str())?.keyword_for(query, &apps[i].name)
            }
            Setting::Act(_) | Setting::Bin => None,
            Setting::Uninstall => return Some(tr!("start-search-uninstall-detail")),
        };
        found.map(String::from)
    }
}

/// What a query asking how to uninstall a program starts, or begins with before more words.
const UNINSTALL_WORDS: [&str; 4] = [
    "uninstall",
    "remove programs",
    "delete programs",
    "add or remove programs",
];
const UNINSTALL_MIN_CHARS: usize = 4;
/// What a query for the list of programs is, or begins with before more words. Only whole: "install"
/// asks for something else.
const LIST_WORDS: [&str; 2] = ["programs", "installed"];
const UNINSTALL_ARGV: [&str; 2] = ["reprise-updates", "--uninstall"];
const BIN_MIN_CHARS: usize = 3;
const UPDATES: &str = "reprise-updates.desktop";
const UNINSTALL_ICON: &str = "system-software-install";

/// Whether `query` asks how to uninstall a program or what is installed: from
/// [`UNINSTALL_MIN_CHARS`], it starts one of [`UNINSTALL_WORDS`], or it begins with one of them or of
/// [`LIST_WORDS`], in any case and spacing.
fn asks_uninstall(query: &str) -> bool {
    let q = plain_words(query);
    let begins = |w: &str| (q.strip_prefix(w)).is_some_and(|r| r.is_empty() || r.starts_with(' '));
    q.chars().count() >= UNINSTALL_MIN_CHARS
        && (UNINSTALL_WORDS
            .iter()
            .any(|w| w.starts_with(&q) || begins(w))
            || LIST_WORDS.iter().any(|w| begins(w)))
}

/// Whether `query` is one of [`UNINSTALL_WORDS`], of one program or of several.
fn is_uninstall(query: &str) -> bool {
    let q = plain_words(query);
    (UNINSTALL_WORDS.iter()).any(|w| q == *w || w.strip_suffix('s') == Some(&q))
}

/// `query` in lower case with one space between its words.
fn plain_words(query: &str) -> String {
    let words: Vec<_> = query.split_whitespace().collect();
    words.join(" ").to_lowercase()
}

/// Whether `query` starts a word of the Recycle Bin's name or of what else people call it.
fn asks_bin(query: &str) -> bool {
    let words = tr!("start-search-words-recycle-bin");
    query.trim().chars().count() >= BIN_MIN_CHARS
        && [tr!("desk-recycle-bin"), words]
            .iter()
            .any(|w| word_starts(query, w))
}

/// The rows of the Settings group, at most `max`: the [`Act`]s `query` asks for, Switch User only
/// when `switch_user`, the Recycle Bin, then what [`rank_settings`] finds.
pub fn found_settings(
    query: &str,
    apps: &[AppEntry],
    programs: &[usize],
    max: usize,
    switch_user: bool,
) -> Vec<Setting> {
    (Act::ALL.into_iter())
        .filter(|a| a.asked(query) && (switch_user || *a != Act::SwitchUser))
        .map(Setting::Act)
        .chain(asks_bin(query).then_some(Setting::Bin))
        .chain(rank_settings(query, apps, programs, max))
        .take(max)
        .collect()
}

/// The settings pages and programs `query` finds, at most `max`: [`Setting::Uninstall`] when it
/// asks, then the rest in [`Hit::rank`] order. What is not installed, and
/// programs already in `programs`, is left out.
pub fn rank_settings(
    query: &str,
    apps: &[AppEntry],
    programs: &[usize],
    max: usize,
) -> Vec<Setting> {
    if query.trim().chars().count() < SETTINGS_MIN_CHARS {
        return Vec::new();
    }
    let uninstall = asks_uninstall(query).then_some(Setting::Uninstall);
    let pages = Page::all().filter(|&p| page_installed(p)).filter_map(|p| {
        let hit = p.find(query)?;
        Some((
            hit,
            hit.focus()
                .map_or(Setting::Page(p), |id| Setting::Control(p, id)),
        ))
    });
    let installed = PROGRAMS.iter().filter_map(|p| {
        let i = apps.iter().position(|a| a.id == p.id)?;
        // The Uninstall row opens the same program.
        if programs.contains(&i) || (uninstall.is_some() && p.id == UPDATES) {
            return None;
        }
        Some((p.find(query, &apps[i].name)?, Setting::App(i)))
    });
    let mut found: Vec<(Hit, Setting)> = pages.chain(installed).collect();
    found.sort_by_key(|&(hit, _)| hit.rank());
    (uninstall.into_iter())
        .chain(found.into_iter().map(|(_, s)| s))
        .take(max)
        .collect()
}

/// [`Page::installed`]; under test the Login Manager is never installed, whatever the host has.
fn page_installed(p: Page) -> bool {
    match cfg!(test) {
        true => p != Page::LoginManager,
        false => p.installed(),
    }
}

/// The command that opens Settings on `page`, with `focus` (a control id) focused.
fn page_argv(page: Page, focus: Option<&str>) -> Vec<String> {
    let slug = page.slug();
    let mut argv = vec![SETTINGS_PROGRAM, "--page", &slug];
    argv.extend(focus.iter().flat_map(|&id| ["--focus", id]));
    argv.into_iter().map(String::from).collect()
}

/// The answer row's text and what Enter copies: a sum (`= 14`, `14`) or a unit conversion
/// (`5 km = 3.10686 mi`, `3.10686`), numbers in both written with the locale's separators.
pub fn calc_row(query: &str) -> Option<(String, String)> {
    calc_row_in(query, reprisekit::i18n::separators())
}

/// Whether `query` is a month or a day as people name files (`2026-12`, `2026-12-23`), which also
/// reads as a sum.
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
    Some((
        calc::with_decimal(&row, seps),
        calc::with_decimal(&copy, seps),
    ))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchOwner {
    Launcher,
    StartPanel,
}

/// Where a section of found rows comes from, in the order the sections show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// Names under the home folder ([`reprisefs::search`]).
    Names,
    /// Text and metadata in localsearch's index ([`reprisebus::localsearch`]), when installed and
    /// `[launcher] contents` is on.
    Contents,
    /// A program's search provider ([`reprisebus::searchprovider`]).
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

    /// Whether it searches for `query`: from [`MIN_CHARS`], files only while `files` is on, and
    /// names only for text without `*` or `?`, a pattern no fuzzy rank keeps a name for.
    fn searches(&self, query: &str, files: bool) -> bool {
        let pattern = matches!(self, Source::Names) && reprisekit::glob::is_name_glob(query);
        query.chars().count() >= MIN_CHARS
            && (files || matches!(self, Source::Provider(_)))
            && !pattern
    }

    /// The paths it finds for `query` under `home`, best first, at most `max`; None when no tool
    /// searches names there. Blocks: runs on a file job.
    fn find(
        &self,
        query: &str,
        home: &Path,
        max: usize,
        cancel: &AtomicBool,
    ) -> Option<Vec<PathBuf>> {
        Some(match self {
            Source::Names => {
                let q = reprisefs::search::Query::launcher(query, home);
                let paths = reprisefs::search::try_run(&q, cancel)?;
                (reprisekit::fuzzy::rank_paths(query, &paths).into_iter())
                    .take(max)
                    .map(|i| paths[i].clone())
                    .collect()
            }
            Source::Contents => contents(query, max, cancel),
            Source::Provider(_) => Vec::new(),
        })
    }

    /// The rows `found` for older text that stay up for `query` until its own answer lands: names
    /// that still match it, every content row and program result.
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
/// How long a content search waits for the indexer's whole answer.
const CONTENTS_TIMEOUT: Duration = Duration::from_secs(3);

/// The local files localsearch finds holding `query`'s words; none when it is not installed.
fn contents(query: &str, max: usize, cancel: &AtomicBool) -> Vec<PathBuf> {
    let found = reprisebus::session()
        .map_err(|e| e.to_string())
        .and_then(|conn| {
            reprisebus::localsearch::search(&conn, query, max, CONTENTS_TIMEOUT, cancel)
        });
    match found {
        Ok(urls) => urls.iter().filter_map(|u| file_path(u)).collect(),
        Err(e) => {
            log::debug!("content search: {e}");
            Vec::new()
        }
    }
}

/// The local path a `file://` URL names.
fn file_path(url: &str) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    let rest = url.strip_prefix("file://")?;
    let path = std::ffi::OsString::from_vec(reprisefs::trash::percent_decode(rest));
    let path = PathBuf::from(path);
    path.is_absolute().then_some(path)
}

/// A found row: a file, a result a program's search provider found, or a note that picks
/// nothing (the Files section's [`reprisefs::search::no_tool`]).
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

    /// What it is called: the file's name, the result's. A row shows [`FileSearch::name`].
    pub(crate) fn name(&self) -> String {
        match self {
            Found::Path(p) => (p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            Found::Result(m) => m.name.clone(),
            Found::Note(text) => text.clone(),
        }
    }

    /// What its row says after the name: a file's folder ([`UserDirs::shown`]), a result's
    /// description.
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

/// A section: its source, the source's last answer, and what the section shows of it: the paths
/// an earlier section shows left out.
#[derive(Debug)]
struct Section {
    source: Source,
    found: Vec<Found>,
    shown: Vec<Found>,
    /// The rows answer the text in the box, rather than being kept from older text.
    fresh: bool,
}

/// A pick on a program's row kept from older text ([`FileSearch::open_now`]).
struct Waiting {
    section: usize,
    row: usize,
    name: String,
}

/// One search box's found rows: each [`Source`]'s section, and what each found path is.
#[derive(Default)]
pub struct FileSearch {
    sections: Vec<Section>,
    /// What each found path is, as the search's job read it: rows, menus and opening ask this
    /// rather than the file system, which may not answer for a found file.
    facts: std::collections::HashMap<PathBuf, crate::desktop::FileFacts>,
    generation: u64,
    cancel: Option<Arc<AtomicBool>>,
    /// Dropped to stop the providers' search in flight ([`providers::ask`]).
    asking: Option<async_channel::Sender<()>>,
    /// A program result picked while its section showed rows kept from older text: it opens from
    /// that section's answer for the text now in the box when the same row still has its name.
    waiting: Option<Waiting>,
    timer: Option<RegistrationToken>,
}

/// A search row as picked, taken before its panel closes; [`State::run_search_pick`] runs it.
pub enum Picked {
    Copy(String),
    App(Box<AppEntry>),
    Setting(Setting),
    File(crate::desktop::FileFacts),
    Result(Arc<Provider>, Meta),
    Window(crate::window::WindowId),
}

impl State {
    /// Runs `picked`, found for `query`, once its panel has closed.
    pub(crate) fn run_search_pick(&mut self, picked: Picked, query: &str) {
        match picked {
            Picked::Copy(answer) => self.clip_copy(&answer),
            Picked::App(entry) => self.launch_app(&entry),
            Picked::Setting(s) => self.open_setting(s),
            Picked::File(facts) => self.open_found(&facts),
            Picked::Result(p, m) => self.open_provider(&p, providers::Open::Result(m), query),
            Picked::Window(w) => self.bring_up(w),
        }
    }
}

impl FileSearch {
    /// Files by name, by contents when `contents` is on, then each of `providers`.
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

    /// Each section's source and the rows it shows, in order; a section may be empty.
    pub fn sections(&self) -> impl Iterator<Item = (&Source, &[Found])> {
        (self.sections.iter()).map(|s| (&s.source, s.shown.as_slice()))
    }

    /// Row `row` of section `section`.
    pub fn found(&self, section: usize, row: usize) -> Option<&Found> {
        self.sections.get(section)?.shown.get(row)
    }

    /// Row `row` of section `section`, when it is a file.
    pub fn path(&self, section: usize, row: usize) -> Option<&Path> {
        self.found(section, row)?.path()
    }

    /// Row `row` of section `section` as picked: a program's result or a file.
    pub fn picked(&self, section: usize, row: usize) -> Option<Picked> {
        match self.result(section, row) {
            Some((p, m)) => Some(Picked::Result(p.clone(), m.clone())),
            None => (self.path(section, row)).map(|p| Picked::File(self.facts_of(p))),
        }
    }

    /// Row `row` of section `section`, when it is a program's result, with its provider.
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

    /// What found path `p` is; a plain file when the search did not read it.
    pub fn facts_of(&self, p: &Path) -> crate::desktop::FileFacts {
        (self.facts.get(p).cloned()).unwrap_or_else(|| crate::desktop::FileFacts::plain(p))
    }

    /// Section `section`'s answer: `found`, best first.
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

    /// Whether row `row` of section `section` opens now. A note never does, so its pick leaves
    /// the panel up. A program's result kept from older text waits: its id is for other terms,
    /// so the pick opens on the answer to the text in the box ([`FileSearch::landed`]).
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

    /// Section `section`'s rows kept from older text ([`Source::kept`]).
    fn keep(&mut self, section: usize, kept: Vec<Found>) {
        self.set(section, kept);
        if let Some(s) = self.sections.get_mut(section) {
            s.fresh = false;
        }
    }

    /// Section `section`'s answer for the text in the box, and the row of a pick that waited for
    /// it, which opens now when it still holds the result picked.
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

    /// The sections a search for `query` asks, with their sources.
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

/// The folder file searches look in: `$HOME`; in tests the test process's own, so no test
/// finds the user's files.
fn search_root() -> Option<PathBuf> {
    #[cfg(test)]
    return Some(crate::harness::scratch());
    #[cfg(not(test))]
    std::env::var_os("HOME").map(PathBuf::from)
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
    let m = p
        .file_name()
        .and_then(|n| mime.mime_of_name(&n.to_string_lossy()));
    if m.as_deref() == Some(reprisefs::appimage::MIME) {
        return "application-x-executable".to_string();
    }
    reprisefs::icons::pick_icon(m.as_deref(), p, &|n| icons.has_unread(n))
}

/// The icon a file row shows for `p` at `px`: an AppImage's own once it is in the Start menu, else
/// its type's ([`crate::icon::unread_first`]).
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

/// The icon file of the AppImage `p`'s Start menu entry, which may not be there.
fn entry_icon(p: &Path, is_dir: bool) -> Option<String> {
    let image = !is_dir && reprisefs::appimage::has_ending(p);
    let icon = image
        .then(|| reprisefs::appimage::entry_icon(p))
        .flatten()?;
    icon.into_os_string().into_string().ok()
}

impl FileSearch {
    /// What row `f` is called: a shortcut goes without its `.desktop`, but one still to be allowed
    /// to launch keeps it.
    pub(crate) fn name(&self, f: &Found) -> String {
        let name = f.name();
        let shortcut = (f.path().and_then(|p| self.facts.get(p)))
            .is_some_and(|f| matches!(f.target, Target::Launch(_) | Target::Uri(_)));
        let short = shortcut.then(|| DesktopId::from_file_name(&name)).flatten();
        short.map_or(name, |id| id.stem().to_string())
    }

    /// Row `f` of `source`'s section as the launcher shows it, its icon at `px`.
    pub(crate) fn row(
        &self,
        source: &Source,
        f: &Found,
        dirs: &UserDirs,
        mime: &reprisefs::apps::MimeDb,
        icons: &mut crate::icontheme::IconCache,
        px: i32,
    ) -> FoundRow {
        FoundRow {
            name: self.name(f),
            detail: f.detail(dirs),
            icon: self.icon(source, f, mime, icons, px),
        }
    }

    /// Row `f`'s icon at `px`: a file's type, a result's own or its program's.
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
    /// A program result picked from rows kept from older text opens now its answer is in.
    fn open_waited(&mut self, o: SearchOwner, section: usize, row: usize) {
        match o {
            SearchOwner::Launcher => self.launcher_open_found(section, row),
            SearchOwner::StartPanel => self.start_panel_open_found(section, row),
        }
    }

    pub fn open_setting(&mut self, s: Setting) {
        match s {
            Setting::Page(p) => self.spawn_argv_activated(&page_argv(p, None)),
            Setting::Control(p, id) => self.spawn_argv_activated(&page_argv(p, Some(id))),
            Setting::App(i) => {
                if let Some(entry) = self.app_index.get(i).cloned() {
                    self.launch_app(&entry);
                }
            }
            Setting::Uninstall => self.spawn_argv_activated(&UNINSTALL_ARGV.map(String::from)),
            Setting::Act(a) => self.run_act(a),
            Setting::Bin => self.spawn_argv_activated(&["reprise-explorer", "Recycle Bin"]),
        }
    }

    /// Runs `a`. What closes the programs opens its box with that choice picked, so a word typed
    /// into the search ends no session without a second Enter.
    fn run_act(&mut self, a: Act) {
        let (d, choice) = match a {
            Act::Lock => return self.start_row(StartRow::Lock),
            Act::SwitchUser => return self.start_row(StartRow::SwitchUser),
            Act::LogOff => {
                let leave = crate::console::leave_offered(self);
                (Dialog::log_off(leave), Choice::LogOff)
            }
            Act::ShutDown => (self.turn_off_dialog(), Choice::TurnOff),
            Act::Restart => (self.turn_off_dialog(), Choice::Restart),
        };
        self.open_dialog(d.picking(choice));
    }

    /// A new search box's sections ([`FileSearch::new`]) with the sources turned on.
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

    /// The text changed: stop the search in flight, keep each section's rows that still fit the
    /// new text ([`Source::kept`]) and arm the timer for the next search. A section that does not
    /// search for the text ([`Source::searches`]) empties.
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
        let token =
            self.handle
                .insert_source(Timer::from_duration(DEBOUNCE), move |_, _, state| {
                    if let Some(f) = state.file_search_mut(o) {
                        f.timer = None;
                    }
                    state.file_search_fire(o, &query, max);
                    TimeoutAction::Drop
                });
        match token {
            Ok(t) => {
                if let Some(f) = self.file_search_mut(o) {
                    f.timer = Some(t);
                }
            }
            Err(e) => log::warn!("file search: no timer: {}", e.error),
        }
    }

    /// Starts every section's search for `query`: files on file jobs, the providers together on a
    /// thread of their own ([`providers::ask`]); each section lands on its own.
    fn file_search_fire(&mut self, o: SearchOwner, query: &str, max: usize) {
        let Some(home) = search_root() else {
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
                    Some(best) => paths(best),
                    None => vec![Found::Note(reprisefs::search::no_tool())],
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

    /// A found row's icon comes from what the search's job found, with no stat: a path that does
    /// not exist wears the folder icon when it was found as a folder.
    fn win(title: &str, app: &str) -> WindowName {
        WindowName {
            title: title.into(),
            app: app.into(),
        }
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
        let found: Vec<usize> = rank_windows("notes", &wins, 5)
            .iter()
            .map(|h| h.0)
            .collect();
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
        assert!(!windows_first(
            Some(best(std::slice::from_ref(&page)).1),
            app
        ));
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
        icons.put_files(vec![(
            own.to_str().unwrap().into(),
            16,
            Some(plain.clone()),
        )]);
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
            plain_name: None,
            name: name.into(),
            exec_line: name.to_lowercase(),
            terminal: false,
            id: format!("{name}.desktop").parse().unwrap(),
            icon: None,
            startup_wm_class: None,
            categories: Vec::new(),
            mime_types: Vec::new(),
            shown,
            path: None,
            actions: Vec::new(),
            dbus_activatable: false,
            origin: None,
            added_from: None,
        }
    }

    #[test]
    fn rank_apps_drops_hidden_entries_keeps_each_of_a_shared_name_and_caps() {
        let none = HashMap::new();
        let apps = [
            app("Notepad", true),
            app("Notes hidden", false),
            app("Nautilus", true),
        ];
        assert_eq!(rank_apps("n", &apps, &none, 1).len(), 1);
        assert!(!rank_apps("notes", &apps, &none, 8).contains(&1));
        let twice = [app("Notepad", true), app("Notepad", true)];
        assert_eq!(rank_apps("note", &twice, &none, 8), [0, 1]);
    }

    #[test]
    fn rank_apps_finds_a_translated_entry_by_its_plain_name_too() {
        let apps = [AppEntry {
            plain_name: Some("Calculator".into()),
            ..app("Rechner", true)
        }];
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
            subtitle: None,
            comment: String::new(),
            keywords: keywords.iter().map(|k| k.to_string()).collect(),
            generic_names: Vec::new(),
            linked: false,
            covers: false,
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
        let apps = [
            app("Import from Another Desktop", true),
            app("Todoist", true),
        ];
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
            subtitle: None,
            comment: String::new(),
            keywords: Vec::new(),
            generic_names: vec![generic.to_string()],
            linked: false,
            covers: false,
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
        assert!(
            rank_settings("letter", &[], &[], 8).is_empty(),
            "no settings page"
        );
        let email = rank_settings("email", &[], &[], 8);
        assert_eq!(
            email.first(),
            Some(&Setting::Page(Page::DefaultPrograms)),
            "where no program is one"
        );
    }

    #[test]
    fn a_session_action_is_found_by_its_whole_words_only() {
        let first = |q: &str| found_settings(q, &[], &[], 8, true).first().copied();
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
        ] {
            assert_eq!(first(q), Some(Setting::Act(act)), "{q}");
            assert!(settings_first(q, &[], &[], &[Setting::Act(act)]), "{q}");
        }
        for q in [
            "restar",
            "re",
            "shut",
            "turn",
            "loc",
            "log",
            "restart notes",
        ] {
            assert!(!matches!(first(q), Some(Setting::Act(_))), "{q}");
        }
        let alone = found_settings("switch user", &[], &[], 8, false);
        assert!(!alone.contains(&Setting::Act(Act::SwitchUser)));
        assert_eq!(Setting::Act(Act::LogOff).name(&[]), "Log off");
    }

    #[test]
    fn a_word_that_ends_the_session_opens_its_box_with_the_choice_picked() {
        use crate::dialog::Outcome;
        use reprisekit::controls::endsession::Goal;
        use reprisekit::controls::form::Key;
        for look in ["classic", "blue", "glass"] {
            let config = format!("[appearance]\ninterface = \"{look}\"\n");
            let mut h = crate::harness::Harness::with_config(
                crate::config::Config::parse(&config).unwrap(),
            );
            h.output("TEST-1", 1024, 768);
            let power = h.state.config.power.clone();
            for (act, does) in [
                (
                    Act::Restart,
                    Outcome::EndSession(Goal::Restart, power.reboot),
                ),
                (
                    Act::ShutDown,
                    Outcome::EndSession(Goal::TurnOff, power.poweroff),
                ),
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

    #[test]
    fn the_recycle_bin_is_found_by_its_name_and_what_others_call_it() {
        let first = |q: &str| found_settings(q, &[], &[], 8, true).first().copied();
        for q in ["recycle", "Recycle Bin", "trash", "bin"] {
            assert_eq!(first(q), Some(Setting::Bin), "{q}");
        }
        for q in ["tr", "binary", "rec yes"] {
            assert_ne!(first(q), Some(Setting::Bin), "{q}");
        }
    }

    #[test]
    fn of_found_entries_sharing_a_name_the_one_the_menus_list_leads() {
        let apps = [
            installed("org.gnome.Calculator.desktop", "Calculator"),
            installed("reprise-calc.desktop", "Calculator"),
            installed("org.kde.kcalc.desktop", "Calculator"),
            app("Notepad", true),
        ];
        let none = HashMap::new();
        assert_eq!(rank_apps("calc", &apps, &none, 8), [1, 0, 2]);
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
        let apps = [
            app("Vim", true),
            installed("reprise-notepad.desktop", "Notepad"),
        ];
        let file = |keyword: &str| EntryFile {
            path: "/x.desktop".into(),
            subtitle: None,
            comment: String::new(),
            keywords: vec![keyword.to_string()],
            generic_names: Vec::new(),
            linked: false,
            covers: false,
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
        AppEntry {
            id: id.parse().unwrap(),
            ..app(name, true)
        }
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
        let apps = [
            installed("reprise-network.desktop", "Network Connections"),
            installed("reprise-power.desktop", "Power Options"),
            installed("reprise-printers.desktop", "Printers"),
            installed("reprise-updates.desktop", "Software Updates"),
        ];
        let rank = |q: &str| as_pages(rank_settings(q, &apps, &[], 8));
        assert_eq!(rank("wifi"), [Setting::App(0)]);
        assert_eq!(rank("Wi-Fi"), [Setting::App(0)]);
        assert_eq!(
            rank("mouse"),
            [
                Setting::Page(Page::Mouse),
                Setting::Page(Page::Cursor),
                Setting::Page(Page::Touchpad),
                Setting::Page(Page::Shortcuts),
                Setting::Page(Page::PointerAlerts)
            ],
            "Mouse and Mouse Pointer by name, then Touchpad by the external mouse control its keyword \
             names, Shortcuts by its mouse bindings and Pointer and Alerts by MouseKeys"
        );
        assert_eq!(rank("touchpad"), [Setting::Page(Page::Touchpad)]);
        assert_eq!(
            rank("cursor"),
            [
                Setting::Page(Page::Cursor),
                Setting::Page(Page::MagnifierFilters)
            ],
            "Mouse Pointer by its cursor theme, then Magnifier and Filters by its text cursor check"
        );
        assert_eq!(
            rank("power"),
            [Setting::App(1), Setting::Page(Page::StartMenu)],
            "Power Options by name, then the Start menu's power button"
        );
        let dis = rank("dis");
        assert_eq!(dis[0], Setting::Page(Page::Display), "Display by name");
        assert!(
            dis.contains(&Setting::Page(Page::NightLight))
                && dis.contains(&Setting::Page(Page::Notifications)),
            "a word's start, not its middle: Night Light's \"display\", \"do not disturb\""
        );
        assert_eq!(
            rank("sleep"),
            [Setting::App(1), Setting::Page(Page::ScreenSaverLock)],
            "a Power Options word, then the lock-on-sleep check"
        );
        assert_eq!(rank("lid"), [Setting::App(1)]);
        assert_eq!(rank("transparency"), [Setting::Page(Page::Appearance)]);
        assert_eq!(rank("dpi"), [Setting::Page(Page::Display)]);
        assert_eq!(
            rank("lock screen"),
            [
                Setting::Page(Page::ScreenSaverLock),
                Setting::Page(Page::Effects),
                Setting::Page(Page::Keyboard),
                Setting::Page(Page::RemoteDesktop)
            ],
            "Effects by its Animate the lock screen box, Remote Desktop by its wait before locking \
             on a screen change"
        );
        assert_eq!(rank("hot corner"), [Setting::Page(Page::Switcher)]);
        assert_eq!(rank("notifications"), [Setting::Page(Page::Notifications)]);
        assert_eq!(rank("quiet hours"), [Setting::Page(Page::Notifications)]);
        assert_eq!(rank("clipboard"), [Setting::Page(Page::Privacy)]);
        assert_eq!(rank("print queue"), [Setting::App(2)]);
        assert_eq!(rank("firmware"), [Setting::App(3)]);
        assert_eq!(rank("grayscale"), [Setting::Page(Page::MagnifierFilters)]);
        assert_eq!(
            rank("colour blind"),
            [Setting::Page(Page::MagnifierFilters)]
        );
        assert_eq!(rank("magnifier"), [Setting::Page(Page::MagnifierFilters)]);
        assert!(rank("w").is_empty(), "one character finds nothing");
        assert!(rank("notepad").is_empty());
    }

    #[test]
    fn a_query_asking_how_to_uninstall_finds_the_uninstall_row_first() {
        let rank = |q: &str| rank_settings(q, &[], &[], 8);
        for q in [
            "uninstall",
            "Uninstall firefox",
            "remove",
            "remove  program",
            "Add or Remove",
            "unin",
            "programs",
            "Installed",
            "installed programs",
        ] {
            assert_eq!(rank(q).first(), Some(&Setting::Uninstall), "{q}");
        }
        for q in ["uni", "removal", "program", "install", "startup programs"] {
            assert!(!rank(q).contains(&Setting::Uninstall), "{q}");
        }
        let updates = [installed("reprise-updates.desktop", "Software Updates")];
        let rank = |q: &str| rank_settings(q, &updates, &[], 8);
        assert_eq!(rank("uninstall"), [Setting::Uninstall]);
        assert_eq!(rank("firmware"), [Setting::App(0)]);
        let detail = Setting::Uninstall.detail("uninstall", &[]);
        assert_eq!(detail.unwrap(), "Lists what is installed");
    }

    #[test]
    fn the_page_is_found_by_rdp_and_remmina() {
        let rank = |q: &str| as_pages(rank_settings(q, &[], &[], 8));
        for q in ["rdp", "remmina", "desktop sharing"] {
            assert_eq!(rank(q), [Setting::Page(Page::RemoteDesktop)], "{q}");
        }
        assert_eq!(
            rank("remote"),
            [
                Setting::Page(Page::RemoteDesktop),
                Setting::Page(Page::Privacy)
            ],
            "remote: the Remote Desktop page, then Privacy's remote control grants"
        );
    }

    #[test]
    fn a_control_label_finds_its_page_after_names_and_keywords() {
        let rank = |q: &str| rank_settings(q, &[], &[], 8);
        // The tier a page's row ranks in, read back from the page's own hit.
        let tier = |q: &str, s: &Setting| match s {
            Setting::Page(p) | Setting::Control(p, _) => p
                .find(q)
                .unwrap_or_else(|| panic!("{p:?} is listed for {q:?}"))
                .rank(),
            Setting::App(_) => panic!("no programs installed"),
            s => panic!("{q:?} does not ask for {s:?}"),
        };
        assert!(rank("repeat delay").contains(&Setting::Control(Page::Keyboard, "repeat_delay")));
        for q in ["keyboard", "hours", "dis"] {
            let tiers: Vec<u8> = rank(q).iter().map(|s| tier(q, s)).collect();
            assert!(tiers.is_sorted(), "{q}: {tiers:?}");
        }
        assert_eq!(
            rank("keyboard").first(),
            Some(&Setting::Page(Page::Keyboard))
        );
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
    fn a_keyword_naming_one_control_opens_it_focused_in_the_keyword_tier() {
        let first = |q: &str| rank_settings(q, &[], &[], 8).first().copied();
        for (q, page, id) in [
            ("history", Page::Privacy, "clipboard_history"),
            ("quiet hours", Page::Notifications, "quiet_hours"),
            ("3d", Page::Switcher, "switcher_flip"),
            ("default browser", Page::DefaultPrograms, "dp_browser"),
        ] {
            assert_eq!(first(q), Some(Setting::Control(page, id)), "{q}");
        }
        assert_eq!(
            first("mouse speed"),
            Some(Setting::Page(Page::Mouse)),
            "three speeds: the page opens unfocused"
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
        let apps = [installed("reprise-network.desktop", "Network Connections")];
        let first = |q: &str| {
            let s = rank_settings(q, &apps, &[], 8)[0];
            let detail = s.detail(q, &apps);
            (s, detail.unwrap_or_default())
        };
        assert_eq!(
            first("disk"),
            (Setting::Page(Page::Advanced), "low disk space".into())
        );
        assert_eq!(
            first("keyboard"),
            (Setting::Page(Page::Keyboard), "".into())
        );
        assert_eq!(
            first("quiet hours"),
            (
                Setting::Control(Page::Notifications, "quiet_hours"),
                "Hold notifications during quiet hours".into()
            ),
            "the control the page opens on"
        );
        assert_eq!(first("wifi"), (Setting::App(0), "wifi".into()));
    }

    #[test]
    fn a_control_row_opens_its_page_focused() {
        assert_eq!(
            page_argv(Page::Keyboard, Some("repeat_delay")),
            [
                "reprise-settings",
                "--page",
                "keyboard",
                "--focus",
                "repeat_delay"
            ]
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
        assert_eq!(
            calc_row("5 km in mi"),
            Some(("5 km = 3.10686 mi".into(), "3.10686".into()))
        );
    }

    #[test]
    fn a_comma_decimal_locale_reads_writes_and_copies_its_comma() {
        let seps = Separators {
            group: ".".into(),
            decimal: ",".into(),
        };
        let row = |q| calc_row_in(q, &seps);
        assert_eq!(row("1,5+1"), Some(("= 2,5".into(), "2,5".into())));
        assert_eq!(
            row("2.5*2"),
            Some(("= 5".into(), "5".into())),
            "a point too"
        );
        assert_eq!(
            row("1.000+0,5"),
            Some(("= 1000,5".into(), "1000,5".into())),
            "a group separator before three digits"
        );
        assert_eq!(
            row("2,5 km in m"),
            Some(("2,5 km = 2500 m".into(), "2500".into()))
        );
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
            [
                (Source::Names, vec![]),
                (Source::Contents, found(&["/h/a.txt", "/h/b.pdf"]))
            ]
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
        assert_eq!(
            f.path(1, 1),
            Some(Path::new("/h/b.pdf")),
            "back once names drop it"
        );
    }

    #[test]
    fn the_no_tool_note_reads_as_a_row_that_picks_nothing() {
        let mut f = FileSearch::new(false, Vec::new());
        f.set(0, vec![Found::Note(reprisefs::search::no_tool())]);
        let rows: Vec<String> = f
            .sections()
            .flat_map(|(_, r)| r.iter().map(Found::name))
            .collect();
        assert_eq!(rows, ["File search needs plocate or fd."]);
        assert!(f.picked(0, 0).is_none());
        assert!(f.path(0, 0).is_none());
        assert!(!f.open_now(0, 0), "a pick on it leaves the panel up");
        assert!(
            Source::Names.kept("notes", &f.sections[0].found).is_empty(),
            "new text drops it"
        );
    }

    #[test]
    fn each_provider_gets_a_section_after_the_files_with_its_results() {
        let p = calc();
        let mut f = FileSearch::new(true, vec![p.clone()]);
        let heads: Vec<String> = f
            .sections()
            .map(|(s, _)| s.heading().into_owned())
            .collect();
        assert_eq!(heads, ["Files", "Contents", "Calculator"]);
        f.set(2, vec![result("a"), result("b")]);
        let (provider, meta) = f.result(2, 1).expect("a program's result");
        assert_eq!((provider, meta.id.as_str()), (&p, "b"));
        assert_eq!(f.path(2, 0), None, "a result is no file");
        assert_eq!(f.result(0, 0), None);
    }

    #[test]
    fn content_search_off_has_no_contents_section_and_asks_only_names_and_programs() {
        let off = FileSearch::new(false, vec![calc()]);
        let heads: Vec<String> = off
            .sections()
            .map(|(s, _)| s.heading().into_owned())
            .collect();
        assert_eq!(heads, ["Files", "Calculator"]);
        let asked: Vec<Source> = (off.asked("quarterly", true).into_iter())
            .map(|(_, s)| s)
            .collect();
        assert_eq!(asked, [Source::Names, Source::Provider(calc())]);
        let on = FileSearch::new(true, vec![calc()]);
        let asked: Vec<Source> = (on.asked("quarterly", true).into_iter())
            .map(|(_, s)| s)
            .collect();
        assert_eq!(
            asked,
            [Source::Names, Source::Contents, Source::Provider(calc())]
        );
    }

    #[test]
    fn new_text_keeps_the_names_that_still_match_and_every_content_and_program_row() {
        let rows = found(&["/h/notes.txt", "/h/budget.ods"]);
        assert_eq!(Source::Names.kept("note", &rows), found(&["/h/notes.txt"]));
        assert_eq!(
            Source::Names.kept("txt not", &rows),
            found(&["/h/notes.txt"])
        );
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
        assert_eq!(
            f.landed(1, vec![named("2+34", "2+3 = 5")]),
            Some(0),
            "the row still holds the result picked"
        );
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
        assert_eq!(
            f.landed(1, vec![result("2+45")]),
            None,
            "newer text drops the pick"
        );
        f.keep(1, vec![result("2+45")]);
        assert!(!f.open_now(1, 0));
        assert_eq!(
            f.landed(1, Vec::new()),
            None,
            "no row to open in the answer"
        );
    }

    #[test]
    fn contents_show_at_most_five_rows_and_a_program_three() {
        assert_eq!(Source::Names.rows(8), 8);
        assert_eq!(Source::Contents.rows(8), 5);
        assert_eq!(Source::Contents.rows(3), 3);
        assert_eq!(Source::Provider(calc()).rows(8), 3);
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

    #[test]
    fn a_found_url_names_a_local_path() {
        assert_eq!(
            file_path("file:///home/u/Q3%20report.pdf"),
            Some(PathBuf::from("/home/u/Q3 report.pdf"))
        );
        assert_eq!(file_path("https://example.com/a"), None);
        assert_eq!(file_path("file://host/a"), None);
    }
}
