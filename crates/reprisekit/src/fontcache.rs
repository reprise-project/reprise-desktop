//! The system font scan kept in `$XDG_CACHE_HOME/reprise/fonts`, read instead of every font
//! file until a font directory, a fontconfig file or the environment naming them changes.
//!
//! Home can sit on a network mount that stopped answering, so everything read under it (the
//! cache, the fontconfig config, the stamp's folders and the fonts in its own font folders) is
//! read on a [`Worker`] for [`WAIT`]. Past it a program goes on with the fonts the system's own
//! fontconfig files name and writes no cache from them; the worker finishes the scan, writes the
//! cache and hands the program the fonts at its next lookup, so a home that is only slow costs
//! one wait.

use crate::mutex::lock;
use fontdb::{Database, FaceInfo, Family, Language, Source, Stretch, Style, Weight};
use reprisexdg::under_home;
use reprisexdg::worker::{WAIT, Worker};
use std::collections::{HashMap, HashSet};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, Weak};
use std::time::{Duration, Instant};

const MAGIC: &[u8; 4] = b"RPF1";

/// fontdb's font folders outside home, for a system config that names none.
const SYSTEM_DIRS: [&str; 2] = ["/usr/share/fonts", "/usr/local/share/fonts"];

/// The fonts worker: home's font scan and every font file read whole.
static READS: LazyLock<Worker> = LazyLock::new(|| Worker::new("fonts"));

/// The system fonts as `Database::load_system_fonts` finds them, through the cache, with the
/// stamp they were scanned at.
pub(crate) fn system_database() -> (Database, Stamp) {
    system_database_at(&Home::session(), true)
}

/// Where a scan reads home: the cache at `cache`, read by `read` on `reads` within `wait`.
struct Home<'a> {
    cache: Option<PathBuf>,
    reads: &'a Worker,
    wait: Duration,
    read: fn(Option<&Path>, String) -> HomeRead,
}

impl Home<'static> {
    fn session() -> Home<'static> {
        Home {
            cache: cache_path(),
            reads: &READS,
            wait: WAIT,
            read: read_home,
        }
    }
}

/// [`system_database`] read from `home`; past the wait a fallback that reads again once
/// ([`Stamp::renewed`]) when `retry`.
fn system_database_at(home: &Home, retry: bool) -> (Database, Stamp) {
    let late: Late = Arc::default();
    if home.reads.stuck() {
        return without_home(late, retry);
    }
    let (cache, env, read, landed) = (home.cache.clone(), env_key(), home.read, late.clone());
    let job_cache = cache.clone();
    let found = home.reads.ask_or_leave(
        "fonts",
        home.wait,
        move || read(job_cache.as_deref(), env),
        move |found| {
            let fonts = match found {
                HomeRead::Cached(db, stamp) => (db, stamp),
                HomeRead::Scan(scan) => {
                    let db = build(&scan.generic, &scan.roots);
                    if let Some(cache) = cache
                        && let Err(e) = write_cache(&cache, &encode(&scan.stamp, &db))
                    {
                        log::warn!("font cache {}: {e}", cache.display());
                    }
                    (db, scan.stamp)
                }
            };
            *lock(&landed) = Some(fonts);
            count_landing(&WAKE);
        },
    );
    let scan = match found {
        None => return without_home(late, retry),
        Some(HomeRead::Cached(db, stamp)) => return (db, stamp),
        Some(HomeRead::Scan(scan)) => scan,
    };
    let db = build(&scan.generic, &scan.roots);
    if let Some(path) = home.cache.clone() {
        let bytes = encode(&scan.stamp, &db);
        drop(home.reads.send(move || {
            if let Err(e) = write_cache(&path, &bytes) {
                log::warn!("font cache {}: {e}", path.display());
            }
        }));
    }
    (db, scan.stamp)
}

/// Font files read whole whose read ended past its wait, kept by path until an open takes them or
/// [`UnclaimedFonts`] drops them, each with the [`landed`] count its landing made.
#[derive(Default)]
struct LateFonts {
    read: HashMap<PathBuf, (u64, FontBytes)>,
    reading: HashSet<PathBuf>,
    /// Files whose read hung past the wait and then failed: the next open asks without waiting,
    /// so a mount that keeps hanging costs no block per hang. The file's next answer clears it.
    failed_late: HashSet<PathBuf>,
}

static LATE_FONTS: LazyLock<Mutex<LateFonts>> = LazyLock::new(Mutex::default);

/// Counts the reads that ended past their wait: home's font scan and font files read whole.
static LANDED: AtomicU64 = AtomicU64::new(0);

/// How many font reads have ended past their wait; a renderer loaded before a bump may
/// lack a face that opens now.
pub fn landed() -> u64 {
    LANDED.load(Ordering::Acquire)
}

type WakeSlot = Mutex<Option<Arc<dyn Fn() + Send + Sync>>>;

static WAKE: WakeSlot = Mutex::new(None);

/// Has `wake` called on the fonts worker after each landing, so a loop asleep in its poll loads
/// its fonts again at once. One per process: a later call replaces it.
pub fn wake_on_landing(wake: impl Fn() + Send + Sync + 'static) {
    *lock(&WAKE) = Some(Arc::new(wake));
}

fn count_landing(wake: &WakeSlot) {
    LANDED.fetch_add(1, Ordering::AcqRel);
    let wake = lock(wake).clone();
    if let Some(wake) = wake {
        wake();
    }
}

/// Counts a landing, as a read ending past its wait does.
#[cfg(test)]
pub(crate) fn land() {
    count_landing(&WAKE);
}

/// When a host drops the bytes of late reads no open took: a reload's redraw opens what it needs
/// of the bytes that landed by the reload, and the rest go once the next reload's redraw has run,
/// so a worker that opens a face the redraw did not (a fallback, emoji) still finds them.
#[derive(Debug, Default)]
pub struct UnclaimedFonts {
    reloaded: Option<u64>,
    /// The count of the reload before the last, whose unclaimed bytes go next.
    kept: Option<u64>,
}

impl UnclaimedFonts {
    /// The host loaded its fonts again at [`landed`] count `at`.
    pub fn reloaded(&mut self, at: u64) {
        self.reloaded = Some(at);
    }

    /// The host drew. Once every redraw its last reload asked for has run (none `put_off`), bytes
    /// that landed by the reload before it and no open took are dropped. Bytes no face holds any
    /// more are freed.
    pub fn drawn(&mut self, put_off: bool) {
        self.drawn_on(&LATE_FONTS, put_off);
        lock(&HELD).retain(|_, bytes| bytes.strong_count() > 0);
    }

    fn drawn_on(&mut self, late: &Mutex<LateFonts>, put_off: bool) {
        if put_off {
            return;
        }
        if let Some(at) = self.reloaded.take()
            && let Some(before) = self.kept.replace(at)
        {
            drop_unclaimed_on(late, before);
        }
    }
}

fn drop_unclaimed_on(late: &Mutex<LateFonts>, upto: u64) {
    lock(late).read.retain(|_, (at, _)| *at > upto);
}

/// Why [`read_font`] or [`map_font`] has no bytes.
#[derive(Debug, PartialEq)]
pub(crate) enum Unread {
    /// The read did not end within the wait; it goes on and bumps [`landed`] when it ends,
    /// unless it retries a file that failed late and fails within the wait of its own.
    Waiting,
    Failed,
}

type Shared = Arc<dyn AsRef<[u8]> + Send + Sync>;

/// A file outside home as its device, inode and modification time, so bytes held for a path
/// are not handed out once an upgrade put a new file there. A file under home has none: it is not
/// checked, as home may not answer.
type FileId = Option<(u64, u64, i64, i64)>;

type Held = Mutex<HashMap<(PathBuf, FileId), Weak<dyn AsRef<[u8]> + Send + Sync>>>;

/// A font file's bytes, read whole or mapped, shared by every face and shaper that holds them.
#[derive(Clone)]
pub(crate) struct FontBytes(Shared);

impl FontBytes {
    /// The bytes as harfrust takes them.
    pub(crate) fn shared(&self) -> Shared {
        Arc::clone(&self.0)
    }
}

impl From<Vec<u8>> for FontBytes {
    fn from(bytes: Vec<u8>) -> Self {
        Arc::<[u8]>::from(bytes).into()
    }
}

impl From<Arc<[u8]>> for FontBytes {
    fn from(bytes: Arc<[u8]>) -> Self {
        FontBytes(Arc::new(bytes))
    }
}

impl std::ops::Deref for FontBytes {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        (*self.0).as_ref()
    }
}

impl std::borrow::Borrow<[u8]> for FontBytes {
    fn borrow(&self) -> &[u8] {
        self
    }
}

impl PartialEq for FontBytes {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}

impl std::fmt::Debug for FontBytes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "FontBytes({} bytes)", self.len())
    }
}

/// The bytes of each font file a face or shaper on any thread holds, so faces of one file share
/// one copy.
static HELD: LazyLock<Held> = LazyLock::new(Mutex::default);

/// Largest font file read whole; a larger one is mapped ([`read_or_map`]).
const MAX_READ_BYTES: u64 = 128 << 20;

/// The bytes of the font file at `path`, read whole: those a face on any thread holds, else read
/// on the fonts worker within [`WAIT`], or left by a read that ended past it.
pub(crate) fn read_font(path: &Path) -> Result<FontBytes, Unread> {
    held_or_read(&HELD, path, file_id(path), |p| {
        read_unmapped_on(&READS, WAIT, &LATE_FONTS, &WAKE, p, |p| {
            read_or_map(p, MAX_READ_BYTES)
        })
    })
}

/// The bytes of the font file at `path`, which a package manager owns: those a face on any thread
/// holds, else the file mapped.
pub(crate) fn map_font(path: &Path) -> Result<FontBytes, Unread> {
    held_or_read(&HELD, path, file_id(path), |p| {
        match std::fs::File::open(p).and_then(|file| map_file(&file)) {
            Ok(bytes) => Ok(bytes),
            Err(e) => {
                log::warn!("font {}: {e}", p.display());
                Err(Unread::Failed)
            }
        }
    })
}

/// Whether a face holds the bytes of the font file at `path`.
#[cfg(test)]
pub(crate) fn held(path: &Path) -> bool {
    lock(&HELD)
        .iter()
        .any(|((p, _), bytes)| p == path && bytes.strong_count() > 0)
}

fn file_id(path: &Path) -> FileId {
    if under_home(path) {
        return None;
    }
    let m = std::fs::metadata(path).ok()?;
    Some((m.dev(), m.ino(), m.mtime(), m.mtime_nsec()))
}

fn map_file(file: &std::fs::File) -> std::io::Result<FontBytes> {
    // SAFETY: a file truncated in place faults on access (SIGBUS). Package managers replace font
    // files by a rename, which leaves this mapping on the old file, so only files under
    // package-managed folders are mapped ([`crate::text::font_bytes`]), and collections too large
    // to read whole ([`read_or_map`]).
    let map = unsafe { memmap2::Mmap::map(file) }?;
    Ok(FontBytes(Arc::new(map)))
}

/// The file at `path` read whole, or mapped when it is larger than `max`, as such a collection is
/// installed once rather than rewritten in place.
fn read_or_map(path: &Path, max: u64) -> std::io::Result<FontBytes> {
    use std::io::Read;
    let mut file = std::fs::File::open(path)?;
    if file.metadata()?.len() > max {
        return map_file(&file);
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(bytes.into())
}

/// The bytes of `path` as `id` in `held`, else `read`'s, which `held` keeps while anything holds
/// them.
fn held_or_read(
    held: &Held,
    path: &Path,
    id: FileId,
    read: impl FnOnce(&Path) -> Result<FontBytes, Unread>,
) -> Result<FontBytes, Unread> {
    let key = (path.to_path_buf(), id);
    let live = |held: &HashMap<_, Weak<_>>| held.get(&key).and_then(Weak::upgrade).map(FontBytes);
    if let Some(bytes) = live(&lock(held)) {
        return Ok(bytes);
    }
    let bytes = read(path)?;
    let mut held = lock(held);
    // A read that raced this one and is held already stays the path's bytes for its faces.
    if let Some(bytes) = live(&held) {
        return Ok(bytes);
    }
    held.retain(|_, bytes| bytes.strong_count() > 0);
    held.insert(key, Arc::downgrade(&bytes.0));
    Ok(bytes)
}

/// A read the caller stopped waiting for lands when it ends, a failure as well, so a mount that
/// comes back is read again. A retry of a file that failed late is asked without the wait, and its
/// failure lands only when the read itself ran at least `wait`: a mount that answers fast with an
/// error has nothing to retry, and asking it again on every landing would wake the loop for ever.
fn read_unmapped_on(
    reads: &Worker,
    wait: Duration,
    late: &'static Mutex<LateFonts>,
    wake: &'static WakeSlot,
    path: &Path,
    read: impl FnOnce(&Path) -> std::io::Result<FontBytes> + Send + 'static,
) -> Result<FontBytes, Unread> {
    let ask = {
        let mut fonts = lock(late);
        if let Some((_, bytes)) = fonts.read.remove(path) {
            return Ok(bytes);
        }
        if !fonts.reading.insert(path.to_path_buf()) {
            return Err(Unread::Waiting);
        }
        match fonts.failed_late.contains(path) {
            true => Duration::ZERO,
            false => wait,
        }
    };
    let retry = ask.is_zero();
    let (file, landed_at) = (path.to_path_buf(), path.to_path_buf());
    let answer = reads.ask_or_leave(
        &path.to_string_lossy(),
        ask,
        move || {
            let started = Instant::now();
            (read(&file), started.elapsed())
        },
        move |(read, took)| {
            let mut fonts = lock(late);
            fonts.reading.remove(&landed_at);
            let lands = match read {
                Ok(bytes) => {
                    fonts.failed_late.remove(&landed_at);
                    let at = landed().wrapping_add(1);
                    fonts.read.insert(landed_at, (at, bytes));
                    true
                }
                Err(e) if !retry || took >= wait => {
                    log::warn!("font {}: {e}", landed_at.display());
                    fonts.failed_late.insert(landed_at);
                    true
                }
                Err(e) => {
                    log::warn!("font {}: {e}", landed_at.display());
                    fonts.failed_late.remove(&landed_at);
                    false
                }
            };
            drop(fonts);
            if lands {
                count_landing(wake);
            }
        },
    );
    if answer.is_some() {
        let mut fonts = lock(late);
        fonts.reading.remove(path);
        fonts.failed_late.remove(path);
    }
    match answer.map(|(read, _)| read) {
        Some(Ok(bytes)) => Ok(bytes),
        Some(Err(e)) => {
            log::warn!("font {}: {e}", path.display());
            Err(Unread::Failed)
        }
        None => {
            log::warn!(
                "font {}: its read does not answer; it is passed over until it does",
                path.display()
            );
            Err(Unread::Waiting)
        }
    }
}

/// What [`read_home`] found under home.
enum HomeRead {
    Cached(Database, Stamp),
    Scan(Scan),
}

/// A scan's plan, as `Database::load_system_fonts` reads fontconfig, with the folders under home
/// already read.
struct Scan {
    generic: Vec<(String, String)>,
    roots: Vec<Root>,
    stamp: Stamp,
}

/// A font folder, in the config's order.
enum Root {
    System(PathBuf),
    /// A folder under home, with the faces read from it.
    Home(Vec<FaceInfo>),
}

/// The cache at `cache` when its stamp holds under `env`, else the plan of a scan.
fn read_home(cache: Option<&Path>, env: String) -> HomeRead {
    if let Some((db, stamp)) = cache.and_then(|p| load(p, &env)) {
        return HomeRead::Cached(db, stamp);
    }
    let config = fontconfig();
    let watched = watched(&config);
    // Stamped before the scan: a font installed meanwhile makes the next start scan again.
    let stamp = Stamp::new(env, &watched);
    let mut seen = HashSet::new();
    let roots = (watched.roots.into_iter())
        .filter(|r| seen.insert(std::fs::canonicalize(r).unwrap_or_else(|_| r.clone())))
        .map(|root| match under_home(&root) {
            false => Root::System(root),
            true => {
                let mut db = Database::new();
                db.load_fonts_dir(&root);
                Root::Home(db.faces().cloned().collect())
            }
        })
        .collect();
    HomeRead::Scan(Scan {
        generic: generic(&config.aliases),
        roots,
        stamp,
    })
}

/// Each generic family `aliases` names, lowercase, with the family it prefers.
fn generic(aliases: &[fontconfig_parser::Alias]) -> Vec<(String, String)> {
    (aliases.iter())
        .filter_map(|a| {
            let name = (a.prefer.first())
                .or_else(|| a.accept.first())
                .or_else(|| a.default.first())?;
            Some((a.alias.to_lowercase(), name.clone()))
        })
        .collect()
}

/// The database of `roots`, a face read twice kept once, with `generic`'s families set as
/// `load_system_fonts` sets them (the last alias of a family wins).
fn build(generic: &[(String, String)], roots: &[Root]) -> Database {
    let mut db = Database::new();
    for (family, name) in generic {
        match family.as_str() {
            "serif" => db.set_serif_family(name),
            "sans-serif" | "sans serif" => db.set_sans_serif_family(name),
            "monospace" => db.set_monospace_family(name),
            "cursive" => db.set_cursive_family(name),
            "fantasy" => db.set_fantasy_family(name),
            _ => {}
        }
    }
    let mut seen = HashSet::new();
    for root in roots {
        let read;
        let faces = match root {
            Root::System(dir) => {
                let mut one = Database::new();
                one.load_fonts_dir(dir);
                read = one.faces().cloned().collect::<Vec<_>>();
                &read
            }
            Root::Home(faces) => faces,
        };
        for face in faces {
            let file = match &face.source {
                Source::File(p) | Source::SharedFile(p, _) => Some(p.clone()),
                Source::Binary(_) => None,
            };
            if seen.insert((file, face.index)) {
                db.push_face_info(face.clone());
            }
        }
    }
    db
}

/// The fonts the fontconfig files outside home name, for a home that does not answer, with a
/// fallback stamp whose home read lands its fonts in `late`.
fn without_home(late: Late, retry: bool) -> (Database, Stamp) {
    log::warn!("font cache: home does not answer; its fonts are left out");
    let (generic, dirs) = system_fontconfig();
    let roots: Vec<Root> = match dirs.is_empty() {
        true => SYSTEM_DIRS.map(|d| Root::System(d.into())).into(),
        false => dirs.into_iter().map(Root::System).collect(),
    };
    (build(&generic, &roots), Stamp::fallback(late, retry))
}

/// The generic families and font folders of `$FONTCONFIG_FILE` or `/etc/fonts/fonts.conf`,
/// passing over every file, include and folder under home.
fn system_fontconfig() -> (Vec<(String, String)>, Vec<PathBuf>) {
    let file = (std::env::var_os("FONTCONFIG_FILE").map(PathBuf::from))
        .filter(|f| !under_home(f))
        .unwrap_or_else(|| "/etc/fonts/fonts.conf".into());
    let (mut aliases, mut dirs) = (Vec::new(), Vec::new());
    merge_system(&file, &mut aliases, &mut dirs, &mut HashSet::new());
    (generic(&aliases), dirs)
}

fn merge_system(
    file: &Path,
    aliases: &mut Vec<fontconfig_parser::Alias>,
    dirs: &mut Vec<PathBuf>,
    seen: &mut HashSet<PathBuf>,
) {
    use fontconfig_parser::ConfigPart;
    if under_home(file) || !seen.insert(file.to_path_buf()) {
        return;
    }
    if file.is_dir() {
        let Ok(entries) = std::fs::read_dir(file) else {
            return;
        };
        // fonts-conf(5): of a folder, fontconfig reads only `[0-9]*.conf`, in name order.
        let numbered = |f: &PathBuf| {
            (f.file_name().and_then(|n| n.to_str())).is_some_and(|n| {
                n.starts_with(|c: char| c.is_ascii_digit()) && n.ends_with(".conf")
            })
        };
        let mut files: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        files.sort();
        for f in files.iter().filter(|f| numbered(f) && f.is_file()) {
            merge_system(f, aliases, dirs, seen);
        }
        return;
    }
    let Some(parts) = (std::fs::read_to_string(file).ok())
        .and_then(|text| fontconfig_parser::parse_config_parts(&text).ok())
    else {
        return;
    };
    for part in parts {
        match part {
            ConfigPart::Alias(a) => aliases.push(a),
            ConfigPart::Dir(d) => {
                let dir = d.calculate_path(file);
                if !under_home(&dir) {
                    dirs.push(dir);
                }
            }
            ConfigPart::ResetDirs => dirs.clear(),
            ConfigPart::Include(i) => merge_system(&i.calculate_path(file), aliases, dirs, seen),
            _ => {}
        }
    }
}

fn cache_path() -> Option<PathBuf> {
    Some(reprisexdg::cache_home()?.join("reprise").join("fonts"))
}

/// The variables `load_system_fonts` reads to find its config.
fn env_key() -> String {
    ["FONTCONFIG_FILE", "XDG_CONFIG_HOME", "HOME"]
        .map(|k| std::env::var(k).unwrap_or_default())
        .join("\n")
}

/// The fontconfig config `load_system_fonts` reads, with the files it read.
fn fontconfig() -> fontconfig_parser::FontConfig {
    let mut config = fontconfig_parser::FontConfig::default();
    if let Some(file) = std::env::var_os("FONTCONFIG_FILE") {
        let _ = config.merge_config(Path::new(&file));
        return config;
    }
    if reprisexdg::config_home().is_none_or(|c| {
        config
            .merge_config(&c.join("fontconfig/fonts.conf"))
            .is_err()
    }) {
        let _ = config.merge_config(Path::new("/etc/fonts/local.conf"));
    }
    let _ = config.merge_config(Path::new("/etc/fonts/fonts.conf"));
    config
}

/// What a scan depends on: the font directories `config` names (fontdb's fixed list without
/// any), the config files it read, their directories and the conf.d directories.
fn watched(config: &fontconfig_parser::FontConfig) -> Watched {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let mut roots: Vec<PathBuf> = config
        .dirs
        .iter()
        .filter_map(|d| match d.path.strip_prefix("~") {
            Ok(rest) => Some(home.as_ref()?.join(rest)),
            Err(_) => Some(d.path.clone()),
        })
        .collect();
    if roots.is_empty() {
        roots = SYSTEM_DIRS.map(PathBuf::from).into();
        roots.extend(
            home.iter()
                .flat_map(|h| [h.join(".fonts"), h.join(".local/share/fonts")]),
        );
    }
    let mut files: Vec<PathBuf> = config.config_files.iter().cloned().collect();
    files.sort();
    let parents = files
        .iter()
        .filter_map(|f| f.parent().map(Path::to_path_buf));
    let mut others: Vec<PathBuf> = ["/etc/fonts", "/etc/fonts/conf.d"]
        .map(PathBuf::from)
        .into();
    others.extend(
        reprisexdg::config_home()
            .iter()
            .flat_map(|c| [c.join("fontconfig"), c.join("fontconfig/conf.d")]),
    );
    others.extend(parents);
    others.extend(files);
    Watched { roots, others }
}

struct Watched {
    /// Walked for every directory below.
    roots: Vec<PathBuf>,
    others: Vec<PathBuf>,
}

type Mtime = Option<(i64, i64)>;

fn mtime(path: &Path) -> Mtime {
    let m = std::fs::metadata(path).ok()?;
    Some((m.mtime(), m.mtime_nsec()))
}

/// The modification times a scan was made at; a missing path is stamped as missing.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Stamp {
    env: String,
    paths: Vec<(PathBuf, Mtime)>,
    /// Made by [`without_home`].
    fallback: Option<Fallback>,
}

/// Where a home read that ran past its wait leaves the fonts it found.
type Late = Arc<Mutex<Option<(Database, Stamp)>>>;

/// The home read a fallback gave up on.
#[derive(Clone)]
struct Fallback {
    late: Late,
    /// Whether a read that ended without fonts is tried once more.
    retry: bool,
}

impl PartialEq for Fallback {
    fn eq(&self, other: &Fallback) -> bool {
        Arc::ptr_eq(&self.late, &other.late) && self.retry == other.retry
    }
}

impl std::fmt::Debug for Fallback {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        (f.debug_struct("Fallback"))
            .field("retry", &self.retry)
            .finish_non_exhaustive()
    }
}

impl Stamp {
    fn new(env: String, watched: &Watched) -> Stamp {
        let mut seen = HashSet::new();
        let mut paths = Vec::new();
        for root in &watched.roots {
            if seen.insert(std::fs::canonicalize(root).unwrap_or_else(|_| root.clone())) {
                paths.push((root.clone(), mtime(root)));
                walk(root, &mut seen, &mut paths);
            }
        }
        for p in &watched.others {
            if seen.insert(p.clone()) {
                paths.push((p.clone(), mtime(p)));
            }
        }
        Stamp {
            env,
            paths,
            fallback: None,
        }
    }

    fn fallback(late: Late, retry: bool) -> Stamp {
        Stamp {
            env: String::new(),
            paths: Vec::new(),
            fallback: Some(Fallback { late, retry }),
        }
    }

    fn holds(&self, env: &str) -> bool {
        self.env == env && self.paths.iter().all(|(p, t)| mtime(p) == *t)
    }

    /// The fonts to take in place of those read at this stamp, None to keep them. Fonts that
    /// `missing` the family asked for are scanned again when a font folder, fontconfig file or the
    /// environment naming them changed. Fonts read without home's take what their home read
    /// found once it ends, or read again once when it found nothing.
    pub(crate) fn renewed(&self, missing: bool) -> Option<(Database, Stamp)> {
        self.renewed_at(missing, &Home::session())
    }

    fn renewed_at(&self, missing: bool, home: &Home) -> Option<(Database, Stamp)> {
        let Some(fallback) = &self.fallback else {
            let (stamp, env) = (self.clone(), env_key());
            let current = || (home.reads.ask(home.wait, move || stamp.holds(&env))).unwrap_or(true);
            return (missing && !current()).then(|| system_database_at(home, true));
        };
        // The read leaves its fonts in `late` before it ends.
        if let Some(late) = lock(&fallback.late).take() {
            return Some(late);
        }
        if home.reads.stuck() {
            return None;
        }
        fallback.retry.then(|| system_database_at(home, false))
    }
}

/// Every directory below `dir`, symlinked ones followed once each, as fontdb walks them.
fn walk(dir: &Path, seen: &mut HashSet<PathBuf>, out: &mut Vec<(PathBuf, Mtime)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let is_dir = match entry.file_type() {
            Ok(t) if t.is_symlink() => std::fs::metadata(&path).is_ok_and(|m| m.is_dir()),
            Ok(t) => t.is_dir(),
            Err(_) => false,
        };
        if !is_dir {
            continue;
        }
        let path = std::fs::canonicalize(&path).unwrap_or(path);
        if seen.insert(path.clone()) {
            out.push((path.clone(), mtime(&path)));
            walk(&path, seen, out);
        }
    }
}

const GENERIC: [Family<'static>; 5] = [
    Family::Serif,
    Family::SansSerif,
    Family::Cursive,
    Family::Fantasy,
    Family::Monospace,
];

/// The database `path` holds, with its stamp, when the stamp still holds under `env`.
fn load(path: &Path, env: &str) -> Option<(Database, Stamp)> {
    let bytes = std::fs::read(path).ok()?;
    let mut r = Reader(&bytes);
    if r.take(4)? != MAGIC {
        return None;
    }
    let env_was = r.str()?;
    let mut paths = Vec::new();
    for _ in 0..r.u32()? {
        let p = PathBuf::from(r.str()?);
        let t = match r.u8()? {
            0 => None,
            _ => Some((r.u64()? as i64, r.u64()? as i64)),
        };
        paths.push((p, t));
    }
    let stamp = Stamp {
        env: env_was,
        paths,
        fallback: None,
    };
    if !stamp.holds(env) {
        return None;
    }
    let mut db = Database::new();
    let generic: Vec<String> = GENERIC.iter().map(|_| r.str()).collect::<Option<_>>()?;
    db.set_serif_family(&generic[0]);
    db.set_sans_serif_family(&generic[1]);
    db.set_cursive_family(&generic[2]);
    db.set_fantasy_family(&generic[3]);
    db.set_monospace_family(&generic[4]);
    for _ in 0..r.u32()? {
        let source = Source::File(PathBuf::from(r.str()?));
        let index = r.u32()?;
        let families = (0..r.u32()?)
            .map(|_| Some((r.str()?, Language::English_UnitedStates)))
            .collect::<Option<_>>()?;
        let post_script_name = r.str()?;
        let style = match r.u8()? {
            0 => Style::Normal,
            1 => Style::Italic,
            _ => Style::Oblique,
        };
        let weight = Weight(r.u16()?);
        let stretch = stretch(r.u16()?)?;
        let monospaced = r.u8()? != 0;
        db.push_face_info(FaceInfo {
            id: fontdb::ID::dummy(),
            source,
            index,
            families,
            post_script_name,
            style,
            weight,
            stretch,
            monospaced,
        });
    }
    r.0.is_empty().then_some((db, stamp))
}

fn stretch(n: u16) -> Option<Stretch> {
    use Stretch::*;
    [
        UltraCondensed,
        ExtraCondensed,
        Condensed,
        SemiCondensed,
        Normal,
        SemiExpanded,
        Expanded,
        ExtraExpanded,
        UltraExpanded,
    ]
    .into_iter()
    .find(|s| s.to_number() == n)
}

/// Writes `db`'s file faces under `stamp`; family languages are not kept.
#[cfg(test)]
fn store(path: &Path, stamp: &Stamp, db: &Database) -> std::io::Result<()> {
    write_cache(path, &encode(stamp, db))
}

/// [`store`]'s bytes.
fn encode(stamp: &Stamp, db: &Database) -> Vec<u8> {
    let mut w = Vec::with_capacity(128 << 10);
    w.extend_from_slice(MAGIC);
    put_str(&mut w, &stamp.env);
    put_u32(&mut w, stamp.paths.len());
    for (p, t) in &stamp.paths {
        put_str(&mut w, &p.to_string_lossy());
        match t {
            None => w.push(0),
            Some((s, ns)) => {
                w.push(1);
                w.extend_from_slice(&(*s as u64).to_le_bytes());
                w.extend_from_slice(&(*ns as u64).to_le_bytes());
            }
        }
    }
    for f in &GENERIC {
        put_str(&mut w, db.family_name(f));
    }
    let faces: Vec<(&FaceInfo, &Path)> = db
        .faces()
        .filter_map(|f| match &f.source {
            Source::File(p) | Source::SharedFile(p, _) => Some((f, p.as_path())),
            Source::Binary(_) => None,
        })
        .collect();
    put_u32(&mut w, faces.len());
    for (f, p) in faces {
        put_str(&mut w, &p.to_string_lossy());
        put_u32(&mut w, f.index as usize);
        put_u32(&mut w, f.families.len());
        for (name, _) in &f.families {
            put_str(&mut w, name);
        }
        put_str(&mut w, &f.post_script_name);
        w.push(match f.style {
            Style::Normal => 0,
            Style::Italic => 1,
            Style::Oblique => 2,
        });
        w.extend_from_slice(&f.weight.0.to_le_bytes());
        w.extend_from_slice(&f.stretch.to_number().to_le_bytes());
        w.push(f.monospaced.into());
    }
    w
}

fn write_cache(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(".fonts-{}", std::process::id()));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

fn put_u32(w: &mut Vec<u8>, n: usize) {
    w.extend_from_slice(&(n as u32).to_le_bytes());
}

fn put_str(w: &mut Vec<u8>, s: &str) {
    put_u32(w, s.len());
    w.extend_from_slice(s.as_bytes());
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        let (head, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(head)
    }
    fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }
    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.take(2)?.try_into().ok()?))
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }
    fn str(&mut self) -> Option<String> {
        let n = self.u32()? as usize;
        String::from_utf8(self.take(n)?.to_vec()).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
    use std::sync::atomic::Ordering;

    const LONG: Duration = Duration::from_secs(30);

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("reprise-fontcache-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("fonts/sub")).unwrap();
        dir
    }

    fn face(path: &str, index: u32, families: &[&str], style: Style, weight: u16) -> FaceInfo {
        FaceInfo {
            id: fontdb::ID::dummy(),
            source: Source::File(path.into()),
            index,
            families: (families.iter())
                .map(|f| (f.to_string(), Language::English_UnitedStates))
                .collect(),
            post_script_name: format!("{}-{index}", families[0]),
            style,
            weight: Weight(weight),
            stretch: Stretch::SemiCondensed,
            monospaced: index == 1,
        }
    }

    type Row = (PathBuf, u32, Vec<String>, String, Style, u16, Stretch, bool);

    fn rows(db: &Database) -> Vec<Row> {
        db.faces()
            .map(|f| {
                let Source::File(p) = &f.source else {
                    panic!("faces load as files")
                };
                let names = f.families.iter().map(|(n, _)| n.clone()).collect();
                let ps = f.post_script_name.clone();
                (
                    p.clone(),
                    f.index,
                    names,
                    ps,
                    f.style,
                    f.weight.0,
                    f.stretch,
                    f.monospaced,
                )
            })
            .collect()
    }

    fn stored(dir: &Path) -> (PathBuf, Database) {
        let mut db = Database::new();
        db.push_face_info(face(
            "/srv/fonts/a.ttf",
            0,
            &["Alpha", "Alpha Text"],
            Style::Normal,
            400,
        ));
        db.push_face_info(face("/srv/fonts/b.ttc", 1, &["Beta"], Style::Oblique, 700));
        db.set_sans_serif_family("Alpha");
        let watched = Watched {
            roots: vec![dir.join("fonts"), dir.join("missing")],
            others: vec![dir.join("fonts.conf")],
        };
        let path = dir.join("cache/fonts");
        store(&path, &Stamp::new("env".into(), &watched), &db).unwrap();
        (path, db)
    }

    #[test]
    fn the_tests_scan_reads_and_keeps_nothing_of_the_users_own() {
        let session = crate::testsession::dir();
        assert!(
            cache_path().is_some_and(|p| p.starts_with(&session)),
            "the scan is kept under the test session's folder"
        );
        assert!(
            reprisexdg::config_home().is_some_and(|p| p.starts_with(&session)),
            "fontconfig reads its config under the test session's folder"
        );
    }

    /// Home read from `cache` on `reads`, waited on for `wait`.
    fn home(cache: Option<PathBuf>, reads: &Worker, wait: Duration) -> Home<'_> {
        Home {
            cache,
            reads,
            wait,
            read: read_home,
        }
    }

    #[test]
    fn a_cache_that_does_not_answer_is_passed_over_and_not_written() {
        let dir = scratch("dead");
        let fifo = dir.join("fonts.cache");
        let c = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
        // SAFETY: `c` is a NUL-terminated path that outlives the call.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        let reads = std::sync::Arc::new(Worker::new("test"));
        let (tx, rx) = std::sync::mpsc::channel();
        let (path, r) = (fifo.clone(), reads.clone());
        std::thread::spawn(move || {
            let short = home(Some(path), &r, Duration::from_millis(50));
            let (_, stamp) = system_database_at(&short, true);
            tx.send(stamp).unwrap();
        });
        let stamp = rx.recv_timeout(Duration::from_secs(30));
        let still_fifo = std::fs::symlink_metadata(&fifo).map(|m| m.file_type().is_fifo());
        let long = home(Some(fifo.clone()), &reads, LONG);
        let stuck_kept = stamp
            .as_ref()
            .ok()
            .map(|s| s.renewed_at(false, &long).is_none());
        // An open for writing lets the read blocked on the FIFO end.
        let _ = std::fs::OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&fifo);
        let stamp = stamp.expect("the scan went on without the cache");
        assert!(still_fifo.unwrap(), "no cache is written back");
        assert_eq!(
            stuck_kept,
            Some(true),
            "a check while home is stuck keeps the fonts"
        );
        assert!(stamp.fallback.is_some());
        until_answered(&reads);
        let landed = stamp.renewed_at(false, &long).map(|(_, s)| s);
        assert!(
            landed.is_some_and(|s| s.fallback.is_none()),
            "once the read ends, the fonts it found are taken"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn until_answered(reads: &Worker) {
        let until = std::time::Instant::now() + LONG;
        while reads.stuck() {
            assert!(std::time::Instant::now() < until, "the read never ended");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// A job on `reads` that holds it until the sender is used or dropped.
    fn hold(reads: &Worker) -> std::sync::mpsc::Sender<()> {
        let (go, gate) = std::sync::mpsc::channel::<()>();
        drop(reads.send(move || gate.recv().is_ok()));
        go
    }

    /// A file whose read blocks until a writer comes, as on a mount that stopped answering and
    /// then answers.
    fn fifo(path: &Path) {
        let c = std::ffi::CString::new(path.to_str().unwrap()).unwrap();
        // SAFETY: `c` is a NUL-terminated path that outlives the call.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
    }

    #[test]
    fn a_font_read_that_lands_past_its_wait_wakes_the_loop() {
        static LATE: LazyLock<Mutex<LateFonts>> = LazyLock::new(Mutex::default);
        static WAKE: WakeSlot = Mutex::new(None);
        let (woke, woken) = std::sync::mpsc::channel();
        *lock(&WAKE) = Some(Arc::new(move || {
            let _ = woke.send(());
        }));
        let dir = scratch("wake");
        let font = dir.join("fonts/a.ttf");
        fifo(&font);
        let reads = Worker::new("test");
        let first = read_unmapped_on(
            &reads,
            Duration::from_millis(50),
            &LATE,
            &WAKE,
            &font,
            fs_read,
        );
        assert_eq!(first, Err(Unread::Waiting));
        assert!(woken.try_recv().is_err(), "nothing landed yet");
        std::fs::write(&font, b"bytes").unwrap();
        assert_eq!(
            woken.recv_timeout(LONG),
            Ok(()),
            "the landing woke the loop"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The bytes that landed by a reload and no open took stay through its redraw, for a worker
    /// that opens a face the redraw did not, and go with the next reload's redraw.
    #[test]
    fn bytes_a_reload_left_unclaimed_go_after_the_next_reload_s_redraw() {
        static LATE: LazyLock<Mutex<LateFonts>> = LazyLock::new(Mutex::default);
        static WAKE: WakeSlot = Mutex::new(None);
        let dir = scratch("drop-after");
        let (kept, left) = (dir.join("fonts/kept.ttf"), dir.join("fonts/left.ttf"));
        let reads = Worker::new("test");
        let short = Duration::from_millis(50);
        let late = |font: &Path| {
            fifo(font);
            assert_eq!(
                read_unmapped_on(&reads, short, &LATE, &WAKE, font, fs_read),
                Err(Unread::Waiting)
            );
            std::fs::write(font, b"bytes").unwrap();
            until_answered(&reads);
            std::fs::remove_file(font).unwrap();
        };
        let held = |font: &Path| lock(&LATE).read.contains_key(font);
        let mut unclaimed = UnclaimedFonts::default();
        late(&left);
        unclaimed.reloaded(landed());
        late(&kept);
        unclaimed.drawn_on(&LATE, true);
        assert!(held(&left), "a redraw the reload asked for is put off");
        unclaimed.drawn_on(&LATE, false);
        unclaimed.drawn_on(&LATE, false);
        assert!(
            held(&left),
            "a worker's open after the redraw still finds them"
        );
        unclaimed.reloaded(landed());
        unclaimed.drawn_on(&LATE, false);
        assert!(
            !held(&left),
            "no open took them by the next reload's redraw"
        );
        let taken = read_unmapped_on(&reads, LONG, &LATE, &WAKE, &kept, fs_read);
        assert_eq!(
            taken.as_deref(),
            Ok(&b"bytes"[..]),
            "the bytes that landed since the first reload"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The font file is a FIFO (`fifo`).
    #[test]
    fn a_font_file_read_past_its_wait_is_taken_by_the_next_open_without_reading_it_again() {
        static LATE: LazyLock<Mutex<LateFonts>> = LazyLock::new(Mutex::default);
        static WAKE: WakeSlot = Mutex::new(None);
        let dir = scratch("home-font");
        let font = dir.join("fonts/a.ttf");
        fifo(&font);
        let reads = Worker::new("test");
        let short = Duration::from_millis(50);
        let started = std::time::Instant::now();
        let first = read_unmapped_on(&reads, short, &LATE, &WAKE, &font, fs_read);
        let again = read_unmapped_on(&reads, short, &LATE, &WAKE, &font, fs_read);
        assert!(started.elapsed() < LONG / 3, "it waits no longer");
        assert_eq!(first, Err(Unread::Waiting));
        assert_eq!(
            again,
            Err(Unread::Waiting),
            "a read on its way is not asked again"
        );
        let before = landed();
        std::fs::write(&font, b"bytes").unwrap();
        until_answered(&reads);
        assert!(landed() > before, "the read that ended is counted");
        std::fs::remove_file(&font).unwrap();
        let taken = read_unmapped_on(&reads, LONG, &LATE, &WAKE, &font, fs_read);
        assert_eq!(taken.as_deref(), Ok(&b"bytes"[..]), "the bytes that landed");
        let gone = read_unmapped_on(&reads, LONG, &LATE, &WAKE, &font, fs_read);
        assert_eq!(gone, Err(Unread::Failed), "taken once, then read again");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_font_another_thread_holds_is_opened_from_its_bytes_without_reading_home() {
        static HELD: LazyLock<Held> = LazyLock::new(Mutex::default);
        let path = Path::new("/fonts/a.ttf");
        let bytes = FontBytes::from(Arc::<[u8]>::from(&b"bytes"[..]));
        let read = held_or_read(&HELD, path, None, |_| Ok(bytes.clone()));
        assert_eq!(read.as_deref(), Ok(&b"bytes"[..]));
        let elsewhere = std::thread::spawn(|| {
            held_or_read(&HELD, Path::new("/fonts/a.ttf"), None, |_| {
                Err(Unread::Waiting)
            })
        });
        let shared = elsewhere.join().unwrap().expect("the held bytes");
        assert!(std::ptr::eq(&*shared, &*bytes), "one copy, home not read");
        drop((read, shared, bytes));
        let again = held_or_read(&HELD, path, None, |_| Err(Unread::Failed));
        assert_eq!(again, Err(Unread::Failed), "read once no face holds them");
    }

    #[test]
    fn a_font_file_past_the_read_cap_is_mapped_not_refused() {
        use std::io::{Seek, Write};
        let dir = scratch("read-cap");
        let path = dir.join("big.ttc");
        std::fs::write(&path, b"collection").unwrap();
        let read = read_or_map(&path, 64).expect("read whole");
        let mapped = read_or_map(&path, 4).expect("mapped past the cap");
        let mut file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.seek(std::io::SeekFrom::Start(0)).unwrap();
        file.write_all(b"C").unwrap();
        assert_eq!(&*read, b"collection", "a copy");
        assert_eq!(&*mapped, b"Collection", "the file itself");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_new_file_at_a_held_path_is_read_anew() {
        static HELD: LazyLock<Held> = LazyLock::new(Mutex::default);
        let path = Path::new("/fonts/c.ttf");
        let bytes = |b: &[u8]| Ok(FontBytes::from(Arc::<[u8]>::from(b)));
        let old = held_or_read(&HELD, path, Some((1, 2, 3, 0)), |_| bytes(b"old")).unwrap();
        let new = held_or_read(&HELD, path, Some((1, 9, 4, 0)), |_| bytes(b"new")).unwrap();
        assert_eq!((&*old, &*new), (&b"old"[..], &b"new"[..]));
        let again = held_or_read(&HELD, path, Some((1, 9, 4, 0)), |_| Err(Unread::Failed));
        assert!(
            std::ptr::eq(&*again.unwrap(), &*new),
            "the new file's bytes held"
        );
    }

    #[test]
    fn a_read_that_loses_a_race_hands_back_the_bytes_held_first() {
        static HELD: LazyLock<Held> = LazyLock::new(Mutex::default);
        let path = Path::new("/fonts/b.ttf");
        let bytes = |b: &[u8]| FontBytes::from(Arc::<[u8]>::from(b));
        let mut first = None;
        let second = held_or_read(&HELD, path, None, |p| {
            first = Some(held_or_read(&HELD, p, None, |_| Ok(bytes(b"old"))).unwrap());
            Ok(bytes(b"new"))
        })
        .unwrap();
        let first = first.expect("the racing read");
        assert!(
            std::ptr::eq(&*second, &*first),
            "both get the first read's bytes"
        );
    }

    fn fs_read(path: &Path) -> std::io::Result<FontBytes> {
        std::fs::read(path).map(FontBytes::from)
    }

    /// A read that blocks until `answer` is sent, then gives what was sent, as a mount that hangs
    /// and then answers.
    #[allow(clippy::type_complexity)]
    fn hanging() -> (
        std::sync::mpsc::Sender<std::io::Result<FontBytes>>,
        impl FnOnce(&Path) -> std::io::Result<FontBytes> + Send + 'static,
    ) {
        let (answer, answered) = std::sync::mpsc::channel();
        let read = move |_: &Path| answered.recv().unwrap_or_else(|_| not_connected());
        (answer, read)
    }

    fn not_connected() -> std::io::Result<FontBytes> {
        Err(std::io::ErrorKind::NotConnected.into())
    }

    #[test]
    fn a_font_read_that_hung_and_failed_is_asked_again_without_its_wait() {
        static LATE: LazyLock<Mutex<LateFonts>> = LazyLock::new(Mutex::default);
        static WAKE: WakeSlot = Mutex::new(None);
        let (woke, woken) = std::sync::mpsc::channel();
        *lock(&WAKE) = Some(Arc::new(move || {
            let _ = woke.send(());
        }));
        let font = Path::new("/srv/fonts/a.ttf");
        let reads = Worker::new("test");
        let wait = Duration::from_secs(1);

        let (answer, read) = hanging();
        let first = read_unmapped_on(&reads, wait, &LATE, &WAKE, font, read);
        assert_eq!(first, Err(Unread::Waiting));
        answer.send(not_connected()).unwrap();
        assert_eq!(
            woken.recv_timeout(LONG),
            Ok(()),
            "a read that hung and then failed lands, so a home that comes back is read"
        );

        let (answer, read) = hanging();
        let asked = Instant::now();
        let again = read_unmapped_on(&reads, wait, &LATE, &WAKE, font, read);
        assert!(asked.elapsed() < wait / 2, "it is asked without the wait");
        assert_eq!(again, Err(Unread::Waiting));
        answer.send(Ok(b"bytes".to_vec().into())).unwrap();
        assert_eq!(woken.recv_timeout(LONG), Ok(()), "the bytes land");
        let taken = read_unmapped_on(&reads, wait, &LATE, &WAKE, font, |_| not_connected());
        assert_eq!(taken.as_deref(), Ok(&b"bytes"[..]));
        assert!(
            !lock(&LATE).failed_late.contains(font),
            "an answer clears the file"
        );
    }

    #[test]
    fn a_font_read_queued_behind_a_hanging_one_lands_when_it_fails() {
        static LATE: LazyLock<Mutex<LateFonts>> = LazyLock::new(Mutex::default);
        static WAKE: WakeSlot = Mutex::new(None);
        let (woke, woken) = std::sync::mpsc::channel();
        *lock(&WAKE) = Some(Arc::new(move || {
            let _ = woke.send(());
        }));
        let font = Path::new("/srv/fonts/a.ttf");
        let reads = Worker::new("test");
        let go = hold(&reads);
        let asked = read_unmapped_on(
            &reads,
            Duration::from_millis(50),
            &LATE,
            &WAKE,
            font,
            |_| not_connected(),
        );
        assert_eq!(asked, Err(Unread::Waiting));
        drop(go);
        assert_eq!(
            woken.recv_timeout(LONG),
            Ok(()),
            "the caller was told to wait for it, so its failure lands"
        );
        assert!(
            lock(&LATE).failed_late.contains(font),
            "and the next open asks without the wait"
        );
    }

    #[test]
    fn a_font_read_that_fails_fast_past_a_late_failure_lands_nothing() {
        static LATE: LazyLock<Mutex<LateFonts>> = LazyLock::new(Mutex::default);
        static WAKE: WakeSlot = Mutex::new(None);
        let (woke, woken) = std::sync::mpsc::channel();
        *lock(&WAKE) = Some(Arc::new(move || {
            let _ = woke.send(());
        }));
        let font = Path::new("/srv/fonts/a.ttf");
        lock(&LATE).failed_late.insert(font.to_path_buf());
        let reads = Worker::new("test");
        let wait = Duration::from_secs(1);
        let dead = read_unmapped_on(&reads, wait, &LATE, &WAKE, font, |_| not_connected());
        assert!(dead.is_err());
        until_answered(&reads);
        assert!(
            woken.try_recv().is_err(),
            "a dead mount that answers at once wakes no loop"
        );
        assert!(!lock(&LATE).failed_late.contains(font));
        let next = read_unmapped_on(&reads, LONG, &LATE, &WAKE, font, fs_read);
        assert_eq!(
            next,
            Err(Unread::Failed),
            "the next open waits for it again"
        );
    }

    /// A home read that outlasts the wait still lands: the worker finishes the scan and writes the
    /// cache, so only the first start goes without home's fonts.
    #[test]
    fn a_scan_past_the_wait_is_finished_and_cached_by_the_worker() {
        let dir = scratch("slow");
        let cache = dir.join("cache/fonts");
        let reads = Worker::new("test");
        let go = hold(&reads);
        let short = home(Some(cache.clone()), &reads, Duration::from_millis(50));
        let (_, stamp) = system_database_at(&short, true);
        assert!(stamp.fallback.is_some(), "the wait ran out");
        drop(go);
        until_answered(&reads);
        let stored = load(&cache, &env_key()).map(|(_, s)| s);
        assert!(stored.is_some(), "the worker wrote the scan");
        let (_, again) = system_database_at(&home(Some(cache.clone()), &reads, LONG), true);
        assert_eq!(Some(again), stored, "the next start reads the cache");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A read that ran past its wait hands over what it found: the next lookup reads nothing, so a
    /// home slow at every read costs one wait.
    #[test]
    fn two_slow_home_reads_in_a_row_cost_one_wait() {
        let dir = scratch("slow-twice");
        let reads = Worker::new("test");
        let short = home(
            Some(dir.join("cache/fonts")),
            &reads,
            Duration::from_millis(50),
        );
        let go = hold(&reads);
        let (_, stamp) = system_database_at(&short, true);
        assert!(stamp.fallback.is_some(), "the first read ran past the wait");
        drop(go);
        until_answered(&reads);
        let go = hold(&reads);
        let started = std::time::Instant::now();
        let renewed = stamp.renewed_at(false, &short);
        let waited = started.elapsed();
        drop(go);
        let (_, landed) = renewed.expect("the late read's fonts are taken");
        assert!(landed.fallback.is_none(), "they are home's fonts");
        assert!(waited < short.wait, "no second read was waited on");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    static FAILED_READS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    fn failing_read(_: Option<&Path>, _: String) -> HomeRead {
        FAILED_READS.fetch_add(1, Ordering::AcqRel);
        panic!("the home read fails");
    }

    /// A home read that ends with nothing, as one that panics or never starts, is tried once
    /// more; after that the fallback stays, and later lookups read nothing.
    #[test]
    fn a_failing_home_read_is_tried_once_more_and_no_more() {
        let reads = Worker::new("test");
        let failing = Home {
            cache: None,
            reads: &reads,
            wait: LONG,
            read: failing_read,
        };
        let (_, first) = system_database_at(&failing, true);
        assert!(first.fallback.is_some());
        let (_, second) = (first.renewed_at(false, &failing)).expect("read once more");
        assert!(second.fallback.is_some());
        assert!(second.renewed_at(false, &failing).is_none());
        assert!(second.renewed_at(false, &failing).is_none());
        assert_eq!(FAILED_READS.load(Ordering::Acquire), 2, "two reads in all");
    }

    /// Fonts read without home's are read again once home answers, even when every family a
    /// renderer asks for is there: the compositor that fell back at login gets home's fonts.
    #[test]
    fn fonts_read_without_home_are_read_again_once_home_answers() {
        let reads = Worker::new("test");
        let stamp = Stamp::fallback(Late::default(), true);
        let renewed = stamp.renewed_at(false, &home(None, &reads, LONG));
        let (_, read) = renewed.expect("read again with no family missing");
        assert!(read.fallback.is_none());
    }

    #[test]
    fn the_fallback_keeps_the_system_configs_families_and_folders() {
        let dir = scratch("system-conf");
        let conf = dir.join("fonts.conf");
        let text = format!(
            "<fontconfig><dir>{}</dir><alias><family>sans-serif</family>\
             <prefer><family>Test Sans</family></prefer></alias></fontconfig>",
            dir.join("fonts").display()
        );
        std::fs::write(&conf, text).unwrap();
        let (mut aliases, mut dirs) = (Vec::new(), Vec::new());
        merge_system(&conf, &mut aliases, &mut dirs, &mut HashSet::new());
        assert_eq!(dirs, [dir.join("fonts")]);
        assert_eq!(
            generic(&aliases),
            [("sans-serif".to_string(), "Test Sans".to_string())]
        );
        let home = reprisexdg::config_home().expect("a test config home");
        let mut aliases = Vec::new();
        merge_system(
            &home.join("fontconfig/fonts.conf"),
            &mut aliases,
            &mut dirs,
            &mut HashSet::new(),
        );
        assert!(aliases.is_empty(), "a config under home is passed over");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_fallback_reads_only_numbered_conf_files_of_an_included_folder() {
        let dir = scratch("system-conf-d");
        let conf_d = dir.join("conf.d");
        std::fs::create_dir_all(&conf_d).unwrap();
        let conf = dir.join("fonts.conf");
        let text = format!(
            "<fontconfig><include>{}</include></fontconfig>",
            conf_d.display()
        );
        std::fs::write(&conf, text).unwrap();
        let dir_part = |name: &str| format!("<fontconfig><dir>/{name}</dir></fontconfig>");
        for name in [
            "10-a.conf",
            "local.conf",
            "20-b.conf.bak",
            "30-c.conf.dpkg-old",
        ] {
            std::fs::write(conf_d.join(name), dir_part(name)).unwrap();
        }
        std::fs::write(conf_d.join("README"), "not xml").unwrap();
        let (mut aliases, mut dirs) = (Vec::new(), Vec::new());
        merge_system(&conf, &mut aliases, &mut dirs, &mut HashSet::new());
        assert_eq!(dirs, [PathBuf::from("/10-a.conf")]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_face_in_two_folders_is_kept_once_in_the_folders_order() {
        let a = face("/srv/a.ttf", 0, &["Alpha"], Style::Normal, 400);
        let b = face("/srv/b.ttf", 0, &["Beta"], Style::Normal, 400);
        let roots = [
            Root::Home(vec![b.clone()]),
            Root::Home(vec![a.clone(), b.clone()]),
        ];
        let db = build(&[("monospace".into(), "Beta".into())], &roots);
        let names: Vec<&str> = db.faces().map(|f| f.families[0].0.as_str()).collect();
        assert_eq!(names, ["Beta", "Alpha"]);
        assert_eq!(db.family_name(&Family::Monospace), "Beta");
    }

    #[test]
    fn a_stored_scan_loads_back_face_for_face() {
        let dir = scratch("roundtrip");
        let (path, db) = stored(&dir);
        let (back, _) = load(&path, "env").expect("an unchanged stamp holds");
        assert_eq!(rows(&back), rows(&db));
        for f in &GENERIC {
            assert_eq!(back.family_name(f), db.family_name(f));
        }
        assert_eq!(back.family_name(&Family::SansSerif), "Alpha");
        let bytes = std::fs::read(&path).unwrap();
        std::fs::write(&path, &bytes[..bytes.len() - 1]).unwrap();
        assert!(load(&path, "env").is_none(), "a cut file is scanned again");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_cache_lapses_when_a_font_folder_or_config_changes() {
        let dir = scratch("lapse");
        type Change = (&'static str, fn(&Path));
        let changes: [Change; 5] = [
            ("a font added in a subfolder", |d| {
                std::fs::write(d.join("fonts/sub/c.ttf"), b"").unwrap()
            }),
            ("a new subfolder", |d| {
                std::fs::create_dir(d.join("fonts/new")).unwrap()
            }),
            ("a font folder that was missing", |d| {
                std::fs::create_dir(d.join("missing")).unwrap()
            }),
            ("a config file written", |d| {
                std::fs::write(d.join("fonts.conf"), b"<fontconfig/>").unwrap()
            }),
            ("a subfolder removed", |d| {
                std::fs::remove_dir(d.join("fonts/sub")).unwrap()
            }),
        ];
        for (what, change) in changes {
            let (path, _) = stored(&dir);
            assert!(load(&path, "env").is_some(), "holds before {what}");
            change(&dir);
            assert!(load(&path, "env").is_none(), "lapses after {what}");
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("fonts/sub")).unwrap();
        }
        let (path, _) = stored(&dir);
        assert!(
            load(&path, "other env").is_none(),
            "lapses under another environment"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
