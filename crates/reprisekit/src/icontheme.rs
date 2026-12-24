//! freedesktop icon theme lookup, read through each theme's current `icon-theme.cache`.

mod cache;
mod decode;
mod extra;
mod index;
mod listing;
mod own;
#[cfg(test)]
mod tests;

pub use cache::{IconCache, bare_name, grown_icon, load_icon, reads_home};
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

/// Carries the icon theme name from the compositor; clients without it load `hicolor`.
pub const ENV: &str = "REPRISE_ICONS";

const WARM_THREADS: usize = 4;

const EXTENSIONS: [&str; 3] = ["png", "svg", "xpm"];
const EXTENSION_FLAGS: [u16; 3] = [themecache::PNG, themecache::SVG, themecache::XPM];

/// Reads the roots under home, which may sit on a network mount that stopped answering.
static HOME_READS: LazyLock<Worker> = LazyLock::new(|| Worker::new("icon theme"));

/// Reads of home that went on past their wait, per theme name and roots, so every load of that
/// theme shares one and takes the whole theme once it lands.
static HOME_PENDING: LazyLock<Mutex<HashMap<String, Weak<HomeRead>>>> =
    LazyLock::new(Mutex::default);

pub struct IconTheme {
    /// In lookup order: configured, its inherits, `hicolor`, then Adwaita and breeze when
    /// installed.
    pub chain: Vec<String>,
    pub dirs: Vec<DirEntry>,
    /// Range into `dirs` per theme in `chain`: the exact-then-closest pass runs one theme at a
    /// time.
    groups: Vec<std::ops::Range<usize>>,
    /// How many of `dirs` come before Adwaita's and breeze's: a stand-in there beats the name in
    /// those.
    own: usize,
    /// The `dirs` of the configured theme and its inherits, `hicolor` aside unless configured
    /// ([`IconTheme::rank`]).
    mine: Vec<std::ops::Range<usize>>,
    roots: Vec<PathBuf>,
    /// Each theme's directory under each root that has it; `dir_home` maps `dirs` to them.
    homes: Vec<Home>,
    dir_home: Vec<usize>,
    /// What each entry of `dirs`, then `roots`, holds, so a miss costs a hash probe and no stat.
    /// `extra` directories are not cached.
    listings: Vec<OnceLock<Listing>>,
    /// The `dirs` indices a lookup visits per (size, scale), groups in chain order.
    orders: Mutex<HashMap<(i32, i32), DirOrder>>,
    /// Set when the roots under home did not answer in time.
    without_home: Option<WithoutHome>,
}

impl std::fmt::Debug for IconTheme {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        (f.debug_struct("IconTheme"))
            .field("chain", &self.chain)
            .finish_non_exhaustive()
    }
}

/// `roots` are all the roots asked for, `read` the read of them that went on.
struct WithoutHome {
    roots: Vec<PathBuf>,
    read: Arc<HomeRead>,
}

/// The theme a read past its wait found, once it ends.
#[derive(Default)]
struct HomeRead {
    landed: Mutex<Landed>,
}

#[derive(Default)]
struct Landed {
    ended: bool,
    found: bool,
    theme: Option<IconTheme>,
    /// [`HomeReadWait::on_end`]'s tokens.
    on_end: Vec<Box<dyn Send>>,
}

/// Ends its [`HomeRead`] when dropped: also when the job panicked, never ran or was replaced.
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

/// See [`IconTheme::home_read`].
pub struct HomeReadWait(Arc<HomeRead>);

impl HomeReadWait {
    /// Drops `token` when the read ends, or now if it has.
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

struct Home {
    path: PathBuf,
    state: OnceLock<HomeState>,
}

enum HomeState {
    /// Not a directory when first visited.
    Missing,
    /// No usable `icon-theme.cache`. Holds the entries of the directories above each size
    /// directory, so one that doesn't exist costs no probe.
    Listed(Mutex<HashMap<PathBuf, HashSet<OsString>>>),
    /// With which ancestors of a size directory are unchanged since the cache was written.
    Cached(ThemeCache, Mutex<HashMap<PathBuf, bool>>),
    /// Every size directory listed on its own.
    #[cfg(test)]
    Direct,
}

enum Listing {
    Names(HashSet<OsString>),
    /// By its index in the home's cache, which it has not changed since.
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

    /// Listed, or from the cache when that still describes `dir`.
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

    /// Empty without a probe when a directory above `dir` lacks the next step.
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

    /// None when `dir` changed after `cache` was written. A directory the cache doesn't name had no
    /// icons then: its ancestors are unchanged too.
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

/// Names Reprise's programs wear that common themes lack, and what those carry instead, in order.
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

    /// Loads `name`, its inherits (depth first), then `hicolor`, Adwaita and breeze. Directories
    /// merge across roots, so a user override still sees the system copy's. Roots under home are
    /// read on a worker for [`WAIT`]; past it the theme does without them until
    /// [`IconTheme::reload`].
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

    /// Reads the roots `away` from home; `read` brings the whole theme later.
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
        // So that standard names (`system-run`, ...) resolve with a bare `hicolor`.
        for fallback in ["hicolor", "Adwaita", "breeze"] {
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

    /// Appends `name` and its `Inherits` chain, depth first, skipping known themes.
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
            // A theme's directories count in every root, with or without an `index.theme` there.
            let mut subdirs: Vec<DirEntry> = Vec::new();
            let mut seen: HashSet<PathBuf> = HashSet::new();
            // Leaving out a root without the theme keeps lookups and size orders from walking it.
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

    /// The theme read afresh. Hosts call it when a [`IconTheme::watch_dirs`] entry changes and when
    /// [`IconTheme::home_read`] ends; a theme read without home's then takes what that read found.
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

    /// The read of home that went on, for a theme read without it. Hosts wait for it off their
    /// loop, then [`IconTheme::reload`].
    pub fn home_read(&self) -> Option<HomeReadWait> {
        (self.without_home.as_ref()).map(|w| HomeReadWait(w.read.clone()))
    }

    /// Reads every cache and directory now, on a few threads, so later lookups touch the file
    /// system only for the icon files. Hosts run it on a thread right after `load`.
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

    /// Takes directories through `next` until none is left.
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

    /// The directories lookups depend on: the roots, made or not, each theme's directory and each size
    /// directory, or the closest one above a size directory not made yet.
    pub fn watch_dirs(&self) -> Vec<PathBuf> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        let homes = self.homes.iter().map(|h| h.path.as_path());
        let sizes = (self.dirs.iter().zip(&self.dir_home))
            .filter_map(|(d, &h)| closest_made(&d.path, &self.homes[h].path));
        let roots = self.roots.iter().map(PathBuf::as_path);
        // By bytes: every path is a root or joined onto one, so equal paths are equal bytes.
        for dir in roots.chain(homes).chain(sizes) {
            if seen.insert(dir.as_os_str()) {
                out.push(dir.to_path_buf());
            }
        }
        out
    }

    /// The theme GTK programs are told to draw with. `hicolor` counts as missing, as it lacks most
    /// of the names they ask for: Adwaita or breeze then, when installed.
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

    /// The spec's `FindIconHelper` with fallback. `extra` directories come before the chain, each
    /// as an [`ExtraTree`].
    pub fn lookup_with_extra(
        &self,
        name: &str,
        size: i32,
        scale: i32,
        extra: &[PathBuf],
    ) -> Option<PathBuf> {
        self.find_with_extra(name, size, scale, extra, Some)
    }

    /// The first of `name`'s files, best first, that `take` turns into a value. A name the
    /// configured theme's chain lacks tries its [`STAND_INS`] there before Adwaita and breeze.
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

    /// [`IconTheme::find_with_extra`], where a value `glyph` accepts gives way to a later one of
    /// its theme (or extra folder) that it rejects.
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

    /// `names`, alternatives for one icon, in the order to try them: those the configured theme or
    /// its inherits carry, then the rest, so a fallback theme's first name never beats the
    /// configured theme's second.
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
        // A glyph, and the `groups` range of its theme.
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

    fn group_of(&self, i: usize) -> std::ops::Range<usize> {
        (self.groups.iter().find(|g| g.contains(&i)).cloned()).unwrap_or(i..i + 1)
    }

    /// A themed icon, even a size mismatch, beats an inherited exact one. After the exact sizes
    /// comes the closest, but a bigger icon beats a smaller one, as upscaled bitmaps blur.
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

    /// `dir` is entry `i` of `dirs`, then `roots`.
    fn listing(&self, i: usize, dir: &Path) -> &Listing {
        self.listings[i].get_or_init(|| match self.dir_home.get(i) {
            Some(&h) => self.homes[h].listing(dir),
            None => Listing::Names(list_files(dir)),
        })
    }

    /// Those of `files` (`name` with each of [`EXTENSIONS`]) directly in `dir`.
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

/// The closest directory at or above `dir`, strictly inside `home`.
fn closest_made<'a>(dir: &'a Path, home: &Path) -> Option<&'a Path> {
    use std::os::unix::ffi::OsStrExt;
    let (d, h) = (dir.as_os_str().as_bytes(), home.as_os_str().as_bytes());
    // `walk` joins plain names onto `home`, so cutting at each '/' steps up without parsing
    // components.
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

/// Empty if unreadable. Symlinks are not followed (a theme is thousands of links); `decode` refuses
/// non-regular files.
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

/// Empty if unreadable.
fn list_entries(dir: &Path) -> HashSet<OsString> {
    list_at_most(dir, usize::MAX)
}

/// Empty if unreadable.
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
