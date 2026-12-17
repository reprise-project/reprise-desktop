//! freedesktop icon theme lookup: `index.theme` parsing, the inherits chain and the size-matching
//! rules from the Icon Theme Specification, read through each theme's current `icon-theme.cache`.

mod cache;
mod decode;
mod extra;
mod index;
mod listing;
mod own;
#[cfg(test)]
mod tests;

pub use cache::{IconCache, bare_name, grown_icon, load_icon};
pub(crate) use decode::png_rgba;
pub use decode::{
    MAX_ICON_BYTES, MAX_ICON_DIMENSION, SvgDecoder, SvgDrawn, canvas_from_rgba, decode,
    decode_bytes, decode_bytes_at, decode_file, is_icon_file, png_to_canvas,
    png_to_canvas_resampled, set_svg_decoder,
};
pub use extra::{EXTRA_MAX_ENTRIES, EXTRA_MAX_FILES, EXTRA_MAX_FOLDERS, ExtraTree};
pub use index::{DirEntry, DirKind};
pub use listing::{LISTING_PX, ListingIcons, ListingSizes};
pub use own::GLASS_PRINTER as GLASS_PRINTER_ICON;
pub use own::MAGNIFIER as MAGNIFIER_ICON;
pub use own::RUN as RUN_ICON;
pub use own::SHOW_DESKTOP as SHOW_DESKTOP_ICON;

use crate::mutex::lock;
use crate::themecache::{self, ThemeCache};
use index::parse_index;
use reprisexdg::worker::{WAIT, Worker};
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex, OnceLock, Weak};
use std::time::Duration;

/// Env var carrying the icon theme name from the compositor; clients without it load `hicolor`.
pub const ENV: &str = "REPRISE_ICONS";

/// Most threads [`IconTheme::warm`] reads directories on.
const WARM_THREADS: usize = 4;

const EXTENSIONS: [&str; 3] = ["png", "svg", "xpm"];
const EXTENSION_FLAGS: [u16; 3] = [themecache::PNG, themecache::SVG, themecache::XPM];

/// Reads the roots under home, which may sit on a network mount that stopped answering.
static HOME_READS: LazyLock<Worker> = LazyLock::new(|| Worker::new("icon theme"));

/// The read of home that went on past its wait, per theme name and roots: while the worker is
/// stuck, every load of that theme shares it, so each takes the whole theme once it lands.
static HOME_PENDING: LazyLock<Mutex<HashMap<String, Weak<HomeRead>>>> =
    LazyLock::new(Mutex::default);

pub struct IconTheme {
    /// Theme names in lookup order: configured, its inherits, `hicolor`, then breeze and
    /// Adwaita when installed.
    pub chain: Vec<String>,
    pub dirs: Vec<DirEntry>,
    /// Range into `dirs` per theme in `chain`, so the exact-then-closest pass runs one theme at
    /// a time.
    groups: Vec<std::ops::Range<usize>>,
    /// How many of `dirs` belong to the configured theme, its inherits and `hicolor`: a stand-in
    /// there beats the name in breeze or Adwaita.
    own: usize,
    /// The `dirs` of the configured theme and its inherits, `hicolor` aside unless configured:
    /// [`IconTheme::rank`] puts the names they carry first.
    mine: Vec<std::ops::Range<usize>>,
    roots: Vec<PathBuf>,
    /// Each theme's directory under each root that has it, and the one each entry of `dirs` is in.
    homes: Vec<Home>,
    dir_home: Vec<usize>,
    /// What each entry of `dirs`, then `roots`, holds, read on first visit so a miss costs a
    /// hash probe instead of a stat. `extra` directories are not cached.
    listings: Vec<OnceLock<Listing>>,
    /// The `dirs` indices `find_with_extra` visits per (size, scale), groups in chain order.
    orders: Mutex<HashMap<(i32, i32), DirOrder>>,
    /// Set when the roots under home did not answer in time and this theme was read without them.
    without_home: Option<WithoutHome>,
}

impl std::fmt::Debug for IconTheme {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        (f.debug_struct("IconTheme"))
            .field("chain", &self.chain)
            .finish_non_exhaustive()
    }
}

/// The roots a theme read without home's was asked for, and the read of them all that went on.
struct WithoutHome {
    roots: Vec<PathBuf>,
    read: Arc<HomeRead>,
}

/// The whole theme a read past its wait found, once it ends.
#[derive(Default)]
struct HomeRead {
    landed: Mutex<Landed>,
}

#[derive(Default)]
struct Landed {
    ended: bool,
    found: bool,
    theme: Option<IconTheme>,
    /// What [`HomeReadWait::on_end`] holds until the read ends.
    on_end: Vec<Box<dyn Send>>,
}

/// Ends its [`HomeRead`] when dropped: after the read lands, or when its job panicked, never ran
/// or was replaced by a later one.
struct Ends(Arc<HomeRead>);

impl Drop for Ends {
    fn drop(&mut self) {
        let on_end = {
            let mut landed = lock(&self.0.landed);
            landed.ended = true;
            std::mem::take(&mut landed.on_end)
        };
        drop(on_end);
    }
}

/// The read of a theme's roots under home that went on past its wait; see
/// [`IconTheme::home_read`].
pub struct HomeReadWait(Arc<HomeRead>);

impl HomeReadWait {
    /// Drops `token` when the read ends, or now if it has: a host hands it the stop of the wait
    /// it ends.
    pub fn on_end(&self, token: impl Send + 'static) {
        let mut landed = lock(&self.0.landed);
        if !landed.ended {
            landed.on_end.push(Box::new(token));
        }
    }

    /// Whether the read ended with a theme.
    pub fn found(&self) -> bool {
        lock(&self.0.landed).found
    }
}

type DirOrder = Arc<[usize]>;

/// One theme's directory under one root.
struct Home {
    path: PathBuf,
    state: OnceLock<HomeState>,
}

enum HomeState {
    /// Not a directory when first visited: none of its size directories exist.
    Missing,
    /// No usable `icon-theme.cache`: size directories are listed, after the entries of each
    /// directory above them, so one that doesn't exist costs no probe.
    Listed(Mutex<HashMap<PathBuf, HashSet<OsString>>>),
    /// Answered from the cache, with which ancestors of a size directory are unchanged since
    /// the cache was written.
    Cached(ThemeCache, Mutex<HashMap<PathBuf, bool>>),
    /// Every size directory listed on its own.
    #[cfg(test)]
    Direct,
}

enum Listing {
    Names(HashSet<OsString>),
    /// A directory unchanged since its home's cache was written, by its index there.
    Cached(u16),
}

impl Home {
    fn state(&self) -> &HomeState {
        self.state.get_or_init(|| {
            if !self.path.is_dir() {
                HomeState::Missing
            } else if let Some(cache) = ThemeCache::open(&self.path) {
                HomeState::Cached(cache, Mutex::new(HashMap::new()))
            } else {
                HomeState::Listed(Mutex::new(HashMap::new()))
            }
        })
    }

    /// What size directory `dir` holds: listed, or from the cache when the cache still
    /// describes it.
    fn listing(&self, dir: &Path) -> Listing {
        match self.state() {
            HomeState::Missing => Listing::Names(HashSet::new()),
            HomeState::Listed(entries) => self.listed(entries, dir),
            HomeState::Cached(cache, unchanged) => self
                .cached(cache, unchanged, dir)
                .unwrap_or_else(|| Listing::Names(list_files(dir))),
            #[cfg(test)]
            HomeState::Direct => Listing::Names(list_files(dir)),
        }
    }

    /// `dir` listed, or empty without a probe when a directory above it lacks the next step;
    /// `entries` keeps each of those directories' entry names.
    fn listed(&self, entries: &Mutex<HashMap<PathBuf, HashSet<OsString>>>, dir: &Path) -> Listing {
        let rel = dir.strip_prefix(&self.path).unwrap_or(dir);
        if !rel
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
        {
            return Listing::Names(list_files(dir));
        }
        let mut entries = lock(entries);
        let mut parent = PathBuf::new();
        for part in rel.iter() {
            let names = entries
                .entry(parent.clone())
                .or_insert_with(|| list_entries(&self.path.join(&parent)));
            if !names.contains(part) {
                return Listing::Names(HashSet::new());
            }
            parent.push(part);
        }
        drop(entries);
        Listing::Names(list_files(dir))
    }

    /// None when `dir` changed after `cache` was written. A directory the cache doesn't name
    /// had no icons then, if it existed: its ancestors are unchanged too.
    fn cached(
        &self,
        cache: &ThemeCache,
        unchanged: &Mutex<HashMap<PathBuf, bool>>,
        dir: &Path,
    ) -> Option<Listing> {
        let Ok(meta) = std::fs::metadata(dir) else {
            return Some(Listing::Names(HashSet::new()));
        };
        if !meta.is_dir() {
            return Some(Listing::Names(HashSet::new()));
        }
        if meta.modified().ok()? > cache.mtime {
            return None;
        }
        let rel = dir.strip_prefix(&self.path).ok()?;
        if let Some(i) = cache.dir(rel.to_str()?) {
            return Some(Listing::Cached(i));
        }
        let mut unchanged = lock(unchanged);
        for parent in rel
            .ancestors()
            .skip(1)
            .filter(|p| !p.as_os_str().is_empty())
        {
            let fresh = *unchanged.entry(parent.to_path_buf()).or_insert_with(|| {
                std::fs::metadata(self.path.join(parent))
                    .and_then(|m| m.modified())
                    .is_ok_and(|t| t <= cache.mtime)
            });
            if !fresh {
                return None;
            }
        }
        Some(Listing::Names(HashSet::new()))
    }
}

/// Names Reprise's programs wear that common themes lack, each with the names those themes carry
/// for it instead, tried in order.
pub const STAND_INS: &[(&str, &[&str])] = &[
    (
        "preferences-system-power-management",
        &[
            "gnome-power-manager",
            "xfce4-power-manager-settings",
            "battery",
        ],
    ),
    (
        "preferences-system-time",
        &[
            "time-admin",
            "preferences-system-date-and-time",
            "x-office-calendar",
        ],
    ),
    ("utilities-system-monitor", &["system-run"]),
    (
        "polkit-gnome-authorization",
        &["dialog-password", "system-lock-screen"],
    ),
    // Breeze's applications-graphics is a bare disc, so a paint program's palette comes first.
    ("reprise-paint", &["kolourpaint", "applications-graphics"]),
];

impl IconTheme {
    /// `$XDG_DATA_HOME/icons`, `~/.icons`, each `$XDG_DATA_DIRS/icons`, then `/usr/share/pixmaps`.
    pub fn default_roots() -> Vec<PathBuf> {
        let mut roots = Vec::new();
        let home = std::env::var_os("HOME").map(PathBuf::from);
        if let Some(d) = reprisexdg::data_home() {
            roots.push(d.join("icons"));
        }
        if let Some(h) = home {
            roots.push(h.join(".icons"));
        }
        roots.extend(reprisexdg::data_dirs().iter().map(|d| d.join("icons")));
        roots.push(PathBuf::from("/usr/share/pixmaps"));
        roots
    }

    /// Load `name`, its inherits (depth first, de-duplicated), then `hicolor`, breeze and
    /// Adwaita. Directories merge across roots, so a user override still sees the system copy's
    /// dirs. Roots under home are read on a worker for [`WAIT`]; past it the theme is read from
    /// the other roots, and [`IconTheme::reload`] takes the whole theme once the read ends.
    pub fn load(name: &str, roots: &[PathBuf]) -> IconTheme {
        IconTheme::load_at(name, roots, &HOME_READS, WAIT, reprisexdg::under_home)
    }

    fn load_at(
        name: &str,
        roots: &[PathBuf],
        reads: &Worker,
        wait: Duration,
        under_home: fn(&Path) -> bool,
    ) -> IconTheme {
        let away: Vec<PathBuf> = (roots.iter().filter(|r| !under_home(r)).cloned()).collect();
        if away.len() == roots.len() {
            return IconTheme::read(name, roots);
        }
        let key = format!("{name} {roots:?}");
        let out = lock(&HOME_PENDING).get(&key).and_then(Weak::upgrade);
        let out = out.filter(|r| reads.stuck() && !lock(&r.landed).ended);
        if let Some(read) = out {
            return IconTheme::read_without_home(name, roots, &away, read);
        }
        let read = Arc::new(HomeRead::default());
        let ends = Ends(read.clone());
        let (theme, all) = (name.to_string(), roots.to_vec());
        let late = move |whole| {
            let mut landed = lock(&ends.0.landed);
            (landed.theme, landed.found) = (Some(whole), true);
            drop(landed);
            drop(ends);
        };
        if let Some(whole) =
            reads.ask_or_leave(&key, wait, move || IconTheme::read(&theme, &all), late)
        {
            return whole;
        }
        // A read that ended already panicked or never ran, which the worker logged.
        if !lock(&read.landed).ended {
            log::warn!("icon theme {name}: home does not answer; its icons are left out");
        }
        let mut pending = lock(&HOME_PENDING);
        pending.retain(|_, r| r.strong_count() > 0);
        pending.insert(key, Arc::downgrade(&read));
        drop(pending);
        IconTheme::read_without_home(name, roots, &away, read)
    }

    /// `name` read from the roots `away` from home, taking the whole theme from `read`.
    fn read_without_home(
        name: &str,
        roots: &[PathBuf],
        away: &[PathBuf],
        read: Arc<HomeRead>,
    ) -> IconTheme {
        let mut theme = IconTheme::read(name, away);
        theme.without_home = Some(WithoutHome {
            roots: roots.to_vec(),
            read,
        });
        theme
    }

    fn read(name: &str, roots: &[PathBuf]) -> IconTheme {
        let mut theme = IconTheme {
            chain: Vec::new(),
            dirs: Vec::new(),
            groups: Vec::new(),
            own: 0,
            mine: Vec::new(),
            roots: roots.to_vec(),
            homes: Vec::new(),
            dir_home: Vec::new(),
            listings: Vec::new(),
            orders: Mutex::default(),
            without_home: None,
        };
        theme.walk(name);
        theme.mine = (theme.chain.iter().zip(&theme.groups))
            .enumerate()
            .filter(|(k, (t, _))| *k == 0 || t.as_str() != "hicolor")
            .map(|(_, (_, g))| g.clone())
            .collect();
        // Fallbacks beyond `hicolor` so standard names (`system-run`, ...) resolve with a bare
        // `hicolor`; only added when a root has their index, with their parents.
        for fallback in ["hicolor", "breeze", "Adwaita"] {
            let installed = roots
                .iter()
                .any(|r| r.join(fallback).join("index.theme").is_file());
            if fallback == "hicolor" || installed {
                theme.walk(fallback);
            }
            if fallback == "hicolor" {
                theme.own = theme.dirs.len();
            }
        }
        theme.listings = (0..theme.dirs.len() + roots.len())
            .map(|_| OnceLock::new())
            .collect();
        theme
    }

    /// Append `name` and its `Inherits` chain (depth first, skipping known themes) to
    /// `chain`/`dirs`/`groups`, with a home per theme and root that has it.
    fn walk(&mut self, name: &str) {
        let IconTheme {
            chain,
            dirs,
            groups,
            roots,
            homes,
            dir_home,
            ..
        } = self;
        let mut pending: Vec<String> = vec![name.to_string()];
        while let Some(theme) = pending.pop() {
            if chain.contains(&theme) {
                continue;
            }
            chain.push(theme.clone());
            let start = dirs.len();
            let mut inherits_all: Vec<String> = Vec::new();
            // Every subdirectory any root's index names: a theme's directories count in every
            // root, with or without an `index.theme` there.
            let mut subdirs: Vec<DirEntry> = Vec::new();
            let mut seen: HashSet<PathBuf> = HashSet::new();
            // A root without the theme holds none of its directories: leaving it out keeps
            // lookups and size orders from walking them.
            let bases: Vec<PathBuf> = roots
                .iter()
                .map(|root| root.join(&theme))
                .filter(|base| base.is_dir())
                .collect();
            for base in &bases {
                let (inherits, d) = parse_index(base);
                for e in d {
                    if seen.insert(e.path.clone()) {
                        subdirs.push(e);
                    }
                }
                inherits_all.extend(inherits);
            }
            for base in bases {
                dirs.extend(subdirs.iter().map(|e| DirEntry {
                    path: base.join(&e.path),
                    size: e.size,
                    scale: e.scale,
                    kind: e.kind,
                    min: e.min,
                    max: e.max,
                    threshold: e.threshold,
                }));
                dir_home.resize(dirs.len(), homes.len());
                homes.push(Home {
                    path: base,
                    state: OnceLock::new(),
                });
            }
            groups.push(start..dirs.len());
            // Reversed so the first `Inherits` entry pops first.
            for parent in inherits_all.into_iter().rev() {
                if !chain.contains(&parent) {
                    pending.push(parent);
                }
            }
        }
    }

    /// The same theme read afresh: what an install or removal since this one read its
    /// directories changed shows. Hosts call it when a [`IconTheme::watch_dirs`] entry changes,
    /// and when [`IconTheme::home_read`] ends. A theme read without home's takes the whole theme
    /// that read found, else reads every root again.
    pub fn reload(&self) -> IconTheme {
        match &self.without_home {
            Some(w) => {
                // Taken first: a load locks the read again when it shares it.
                let landed = lock(&w.read.landed).theme.take();
                landed.unwrap_or_else(|| IconTheme::load(&self.chain[0], &w.roots))
            }
            None => IconTheme::load(&self.chain[0], &self.roots),
        }
    }

    /// For a theme read without the roots under home, the read of them that went on. Hosts wait
    /// for it on the thread watching the theme, and [`IconTheme::reload`] once it found a theme.
    pub fn home_read(&self) -> Option<HomeReadWait> {
        (self.without_home.as_ref()).map(|w| HomeReadWait(w.read.clone()))
    }

    /// Reads every cache and checks or lists every directory now, so later lookups touch the
    /// file system only for the icon files. Hosts run it on a thread right after `load`; it
    /// spreads the directories over a few threads, so fewer are left for the first lookups on
    /// the caller's loop to read.
    pub fn warm(&self) {
        let next = AtomicUsize::new(0);
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
        std::thread::scope(|s| {
            for _ in 1..threads.min(WARM_THREADS) {
                s.spawn(|| self.warm_from(&next));
            }
            self.warm_from(&next);
        });
    }

    /// Reads the directories `warm` hands out through `next` until none is left.
    fn warm_from(&self, next: &AtomicUsize) {
        loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            let dir = match self.dirs.get(i) {
                Some(d) => &d.path,
                None => match self.roots.get(i - self.dirs.len()) {
                    Some(root) => root,
                    None => return,
                },
            };
            self.listing(i, dir);
        }
    }

    /// The directories whose entries lookups depend on: the roots, made or not, each theme's
    /// directory, each size directory, or the closest one above a size directory not made yet.
    pub fn watch_dirs(&self) -> Vec<PathBuf> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        let homes = self.homes.iter().map(|h| h.path.as_path());
        let sizes = (self.dirs.iter().zip(&self.dir_home))
            .filter_map(|(d, &h)| closest_made(&d.path, &self.homes[h].path));
        let roots = self.roots.iter().map(PathBuf::as_path);
        // By bytes: every path here is a root or joined onto one, so equal paths are equal bytes.
        for dir in roots.chain(homes).chain(sizes) {
            if seen.insert(dir.as_os_str()) {
                out.push(dir.to_path_buf());
            }
        }
        out
    }

    /// The theme GTK programs are told to draw with: the configured one when installed,
    /// else Adwaita or breeze when installed, else the configured name. `hicolor` counts as
    /// missing: it lacks most of the names those programs ask for.
    pub fn toolkit_theme(&self) -> &str {
        let installed = |name: &str| {
            let k = self.chain.iter().position(|t| t == name);
            k.is_some_and(|k| !self.groups[k].is_empty())
        };
        let configured = self.chain[0].as_str();
        if configured != "hicolor" && installed(configured) {
            return configured;
        }
        (["Adwaita", "breeze"].into_iter())
            .find(|t| installed(t))
            .unwrap_or(configured)
    }

    pub fn lookup(&self, name: &str, size: i32, scale: i32) -> Option<PathBuf> {
        self.lookup_with_extra(name, size, scale, &[])
    }

    /// `FindIconHelper` plus fallback from the spec. `extra` directories are searched before
    /// the chain, each as an [`ExtraTree`].
    pub fn lookup_with_extra(
        &self,
        name: &str,
        size: i32,
        scale: i32,
        extra: &[PathBuf],
    ) -> Option<PathBuf> {
        self.find_with_extra(name, size, scale, extra, Some)
    }

    /// The first of `name`'s files, best first, that `take` turns into a value: the one
    /// [`IconTheme::lookup_with_extra`] picks, then the next-best sizes and the later themes.
    /// A name the configured theme's chain lacks tries its [`STAND_INS`] there before breeze
    /// and Adwaita.
    pub fn find_with_extra<T>(
        &self,
        name: &str,
        size: i32,
        scale: i32,
        extra: &[PathBuf],
        take: impl FnMut(PathBuf) -> Option<T>,
    ) -> Option<T> {
        self.find_colour_first(name, size, scale, extra, take, |_| false)
    }

    /// [`IconTheme::find_with_extra`], where a value `glyph` accepts gives way to a later file of
    /// its theme (or extra folder) that it rejects, and stands when there is none.
    pub fn find_colour_first<T>(
        &self,
        name: &str,
        size: i32,
        scale: i32,
        extra: &[PathBuf],
        mut take: impl FnMut(PathBuf) -> Option<T>,
        glyph: impl Fn(&T) -> bool,
    ) -> Option<T> {
        let stand_ins = (STAND_INS.iter().find(|(n, _)| *n == name)).map_or(&[][..], |(_, s)| s);
        let names = || std::iter::once(name).chain(stand_ins.iter().copied());
        names()
            .find_map(|n| self.find_named(n, size, scale, extra, true, &mut take, &glyph))
            .or_else(|| {
                names().find_map(|n| self.find_named(n, size, scale, &[], false, &mut take, &glyph))
            })
    }

    /// `names`, alternatives for one icon, in the order to try them: those the configured theme
    /// or its inherits carry (a name or its [`STAND_INS`], at any size) first, then the rest,
    /// each in list order. So a fallback theme's first name never beats the configured theme's
    /// second; `hicolor`, breeze and Adwaita come last.
    pub fn rank<'a>(&self, names: &[&'a str]) -> Vec<&'a str> {
        let (mut mine, rest): (Vec<&str>, Vec<&str>) =
            names.iter().copied().partition(|n| self.mine_carries(n));
        mine.extend(rest);
        mine
    }

    fn mine_carries(&self, name: &str) -> bool {
        let stand_ins = (STAND_INS.iter().find(|(n, _)| *n == name)).map_or(&[][..], |(_, s)| s);
        std::iter::once(name)
            .chain(stand_ins.iter().copied())
            .any(|n| {
                let files = EXTENSIONS.map(|ext| OsString::from(format!("{n}.{ext}")));
                (self.mine.iter().flat_map(Clone::clone)).any(|i| {
                    !self
                        .files_listed(i, &self.dirs[i].path, n, &files)
                        .is_empty()
                })
            })
    }

    #[expect(clippy::too_many_arguments)]
    fn find_named<T>(
        &self,
        name: &str,
        size: i32,
        scale: i32,
        extra: &[PathBuf],
        own: bool,
        take: &mut impl FnMut(PathBuf) -> Option<T>,
        glyph: &impl Fn(&T) -> bool,
    ) -> Option<T> {
        for dir in extra {
            let mut tree = ExtraTree::new(dir, list_at_most);
            let mut held = None;
            for p in tree.files(name, size * scale) {
                match take(p) {
                    Some(t) if glyph(&t) => {
                        held.get_or_insert(t);
                    }
                    Some(t) => return Some(t),
                    None => {}
                }
            }
            if held.is_some() {
                return held;
            }
        }
        let files = EXTENSIONS.map(|ext| OsString::from(format!("{name}.{ext}")));
        // A glyph and the `groups` range of the theme it came from.
        let mut held: Option<(std::ops::Range<usize>, T)> = None;
        for &i in self.order(size, scale).iter() {
            if (i < self.own) != own {
                continue;
            }
            if held.as_ref().is_some_and(|(group, _)| !group.contains(&i)) {
                break;
            }
            for p in self.files_listed(i, &self.dirs[i].path, name, &files) {
                match take(p) {
                    Some(t) if glyph(&t) => {
                        if held.is_none() {
                            held = Some((self.group_of(i), t));
                        }
                    }
                    Some(t) => return Some(t),
                    None => {}
                }
            }
        }
        if let Some((_, t)) = held {
            return Some(t);
        }
        if own {
            return None;
        }
        // Fallback: a bare file directly in a root.
        for (i, root) in self.roots.iter().enumerate() {
            for p in self.files_listed(self.dirs.len() + i, root, name, &files) {
                if let Some(t) = take(p) {
                    return Some(t);
                }
            }
        }
        None
    }

    /// The `groups` range holding `dirs` entry `i`.
    fn group_of(&self, i: usize) -> std::ops::Range<usize> {
        (self.groups.iter().find(|g| g.contains(&i)).cloned()).unwrap_or(i..i + 1)
    }

    /// One theme at a time in chain order: a themed icon, even a size mismatch, beats an
    /// inherited exact one. After the exact sizes comes the closest, but a bigger icon
    /// scaled down beats a smaller one scaled up: upscaled bitmaps blur.
    fn order(&self, size: i32, scale: i32) -> DirOrder {
        let mut orders = lock(&self.orders);
        let order = orders.entry((size, scale)).or_insert_with(|| {
            let mut all = Vec::with_capacity(self.dirs.len());
            for group in &self.groups {
                let (order, mut rest): (Vec<usize>, Vec<usize>) = group
                    .clone()
                    .partition(|&i| self.dirs[i].matches(size, scale));
                rest.sort_by_key(|&i| {
                    let d = &self.dirs[i];
                    (d.upscales(size, scale), d.distance(size, scale))
                });
                all.extend(order);
                all.extend(rest);
            }
            all.into()
        });
        Arc::clone(order)
    }

    /// What `dir`, entry `i` of `dirs` then `roots`, holds, read on first use.
    fn listing(&self, i: usize, dir: &Path) -> &Listing {
        self.listings[i].get_or_init(|| match self.dir_home.get(i) {
            Some(&h) => self.homes[h].listing(dir),
            None => Listing::Names(list_files(dir)),
        })
    }

    /// Those of `files`, `name` with each of [`EXTENSIONS`], directly in `dir`, through
    /// `listings[i]`, read on first use.
    fn files_listed(&self, i: usize, dir: &Path, name: &str, files: &[OsString]) -> Vec<PathBuf> {
        match self.listing(i, dir) {
            Listing::Names(names) => files
                .iter()
                .filter(|f| names.contains(*f))
                .map(|f| dir.join(f))
                .collect(),
            Listing::Cached(d) => {
                let HomeState::Cached(cache, _) = self.homes[self.dir_home[i]].state() else {
                    unreachable!("a cached listing comes from a cached home");
                };
                let flags = cache.flags(name, *d);
                files
                    .iter()
                    .zip(EXTENSION_FLAGS)
                    .filter(|&(_, f)| flags & f != 0)
                    .map(|(file, _)| dir.join(file))
                    .collect()
            }
        }
    }
}

/// `dir` or its closest ancestor that is a directory, strictly inside `home`.
fn closest_made<'a>(dir: &'a Path, home: &Path) -> Option<&'a Path> {
    use std::os::unix::ffi::OsStrExt;
    let (d, h) = (dir.as_os_str().as_bytes(), home.as_os_str().as_bytes());
    // `walk` joins plain names onto `home`: step up by cutting at each '/', no component parsing.
    let rel = d.strip_prefix(h).and_then(|r| r.strip_prefix(b"/"));
    let plain = rel.is_some_and(|r| {
        !h.ends_with(b"/")
            && r.split(|&b| b == b'/')
                .all(|c| !matches!(c, b"" | b"." | b".."))
    });
    if !plain {
        return dir
            .ancestors()
            .take_while(|p| p.starts_with(home) && *p != home)
            .find(|p| p.is_dir());
    }
    let mut end = d.len();
    loop {
        let p = Path::new(std::ffi::OsStr::from_bytes(&d[..end]));
        if p.is_dir() {
            return Some(p);
        }
        end = h.len() + 1 + d[h.len() + 1..end].iter().rposition(|&b| b == b'/')?;
    }
}

/// File names directly in `dir` other than directories; empty if unreadable. Symlinks are not
/// followed (a theme is thousands of links); `decode` refuses non-regular files.
fn list_files(dir: &Path) -> HashSet<OsString> {
    std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(Result::ok)
                .filter(|e| !e.file_type().is_ok_and(|t| t.is_dir()))
                .map(|e| e.file_name())
                .collect()
        })
        .unwrap_or_default()
}

/// Every entry name directly in `dir`; empty if unreadable.
fn list_entries(dir: &Path) -> HashSet<OsString> {
    list_at_most(dir, usize::MAX)
}

/// At most `max` of the entry names in `dir`; empty when it can't be read.
pub fn list_at_most(dir: &Path, max: usize) -> HashSet<OsString> {
    std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(Result::ok)
                .map(|e| e.file_name())
                .take(max)
                .collect()
        })
        .unwrap_or_default()
}
