//! File search by name, for the launcher's file rows and the Glass Start
//! menu. External tools do the work: `plocate` when its database exists and
//! the folder is not one `updatedb` prunes, then `fd`, which walks the whole
//! folder. Both match each word of the text as a
//! substring of the file name, in any order, or, when the text holds `*` or
//! `?`, the whole text as a glob over the whole name ([`name_matches`]),
//! ignoring case and accents unless the [`Filter`] asks. A letter that may
//! carry accents makes the words regexes ([`pattern`]). fd takes them, its
//! walk costing what it did. plocate first answers the literal words from its
//! index; a [`Query::scan`] search then also scans its whole database with the
//! regexes for the accented names the index misses. With neither installed a search finds nothing. fd leaves out the network
//! mounts below the folder, which may not answer; a search from inside one
//! walks it.
//!
//! The database is as old as the last `updatedb`, so a plocate hit counts
//! only while its path still exists. It also misses whole trees below the
//! folder: `updatedb` skips its pruned paths and what it takes for a bind
//! mount, which a btrfs `/home` subvolume is. So `fd` adds what plocate did
//! not name, as far as the budget and the limit let it: plocate's hits fill at
//! most half of the limit before fd ran, and from a folder above home fd walks
//! home first, as system files alone can fill either share.
//!
//! A [`Filter`] narrows hits by a date range, size, kind, a phrase in the file,
//! hidden entries and the system's trees. Dates, sizes and kinds cost one `stat`
//! per hit, only when named; [`terms`] reads them from a search's text. A phrase ([`holds`]) reads only regular files, only
//! their first [`CONTENT_CAP`] bytes, and skips binaries (a NUL in the first
//! block).
//!
//! [`run`] blocks, so call it on a worker thread.

use reprisekit::names::{fold, fold_char, own_letter_parts};
use reprisekit::tr;
use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

const PLOCATE_DB: &str = "/var/lib/plocate/plocate.db";
const UPDATEDB_CONF: &str = "/etc/updatedb.conf";
/// Longest wait for output before the budget and cancel flag are rechecked.
const SLICE_MS: i32 = 20;
/// How much of a file a phrase search reads.
pub const CONTENT_CAP: u64 = 16 << 20;
const BLOCK: usize = 64 << 10;

pub mod terms;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Engine {
    Plocate(PathBuf),
    /// `fd`, or `fdfind` where the distribution renames it.
    Fd(PathBuf),
}

/// The kernel's and the runtime's trees, which a search from a folder above them never enters,
/// [`RUN_MEDIA`] aside. /run holds gvfs's mounts, which may not answer.
const PSEUDO_DIRS: [&str; 4] = ["/dev", "/proc", "/run", "/sys"];
/// Where udisks mounts removable drives: searched though /run is not.
const RUN_MEDIA: &str = "/run/media";
/// The folder in home where snaps keep each program's own data. It is not hidden, but a search and
/// a choice of who can open home's items ([`crate::rights::Picked`]) treat it as hidden.
pub(crate) const SNAP_DATA: &str = "snap";

/// Trees a [`Filter`] with `system` off leaves out.
pub const SYSTEM_DIRS: [&str; 14] = [
    "/bin", "/boot", "/dev", "/etc", "/lib", "/lib64", "/opt", "/proc", "/run", "/sbin", "/srv",
    "/sys", "/usr", "/var",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stamp {
    Modified,
    Created,
    Accessed,
}

/// What a hit must be beyond its name. The default is a plain name search.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Filter {
    /// The `Stamp` time lies in `from..=to` (epoch seconds); files lacking it are left out.
    pub time: Option<(Stamp, i64, i64)>,
    /// Size in `min..=max` bytes; folders are left out.
    pub size: Option<(u64, u64)>,
    pub kind: Option<terms::KindIs>,
    pub hidden: bool,
    /// Match the name and `content` case-sensitively.
    pub case_sensitive: bool,
    /// A phrase the file holds ([`holds`]); empty for any file. Folders never hold one.
    pub content: String,
    /// Off leaves out [`SYSTEM_DIRS`] unless the search starts inside one.
    pub system: bool,
}

impl Default for Filter {
    fn default() -> Filter {
        Filter {
            time: None,
            size: None,
            kind: None,
            hidden: false,
            case_sensitive: false,
            content: String::new(),
            system: true,
        }
    }
}

impl Filter {
    /// Whether an entry passes the dates and sizes; `times` are modified, created, accessed.
    pub fn admits(&self, is_dir: bool, size: u64, times: [Option<i64>; 3]) -> bool {
        if let Some((min, max)) = self.size
            && (is_dir || size < min || size > max)
        {
            return false;
        }
        if let Some((stamp, from, to)) = self.time {
            let t = match stamp {
                Stamp::Modified => times[0],
                Stamp::Created => times[1],
                Stamp::Accessed => times[2],
            };
            if !t.is_some_and(|t| (from..=to).contains(&t)) {
                return false;
            }
        }
        true
    }

    fn reads_meta(&self) -> bool {
        self.time.is_some() || self.size.is_some() || self.kind.is_some()
    }

    /// Whether the filter narrows beyond the name, so an empty name still searches.
    pub fn narrows(&self) -> bool {
        self.reads_meta() || !self.content.is_empty()
    }
}

/// What to look for and where.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Query {
    /// What the file name holds ([`name_matches`]); empty matches every name.
    pub text: String,
    pub root: PathBuf,
    /// Levels below `root` a hit may sit; `None` for any.
    pub depth: Option<usize>,
    pub limit: usize,
    pub budget: Duration,
    pub filter: Filter,
    /// The home folder, whose [`SNAP_DATA`] the search leaves out with the hidden entries.
    pub home: Option<PathBuf>,
    /// Whether plocate also scans its whole database for accented names ([`plocate_passes`]),
    /// a second or more on a large one.
    pub scan: bool,
}

impl Query {
    /// The launcher's search: home, six levels deep, 300 ms. `limit` leaves the ranking spare candidates.
    pub fn launcher(text: &str, home: &Path) -> Query {
        Query {
            text: text.to_string(),
            root: home.to_path_buf(),
            depth: Some(6),
            limit: 200,
            budget: Duration::from_millis(300),
            filter: Filter::default(),
            home: Some(home.to_path_buf()),
            scan: false,
        }
    }

    pub fn folder(text: &str, root: &Path) -> Query {
        Query {
            text: text.to_string(),
            root: root.to_path_buf(),
            depth: None,
            limit: 2000,
            budget: Duration::from_secs(10),
            filter: Filter::default(),
            home: std::env::var_os("HOME").map(PathBuf::from),
            scan: true,
        }
    }
}

pub use reprisekit::glob::name_matches;

fn is_glob(text: &str) -> bool {
    reprisekit::glob::is_name_glob(text)
}

/// `text` as a glob whose only wildcards are its `*` and `?`: the other characters globs give a
/// meaning (`[`, `]`, `{`, `}`, `\`) are escaped.
fn glob_of(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(c, '[' | ']' | '{' | '}' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// The chars [`word_regex`] spells out: every one past ASCII with a canonical or compatibility
/// decomposition lies below U+30000.
const FOLDED: std::ops::RangeInclusive<char> = '\u{80}'..='\u{2ffff}';

/// The chars of [`FOLDED`] by what [`fold`] gives for them.
struct Folds {
    /// For each char, the others folded to it alone ("２" and "₂" for "2").
    letters: rustc_hash::FxHashMap<char, String>,
    /// For each run of two or more chars, the chars folded to it ("ss" for ß and ẞ).
    runs: Vec<(Vec<char>, String)>,
}

fn folds() -> &'static Folds {
    static FOLDS: std::sync::OnceLock<Folds> = std::sync::OnceLock::new();
    FOLDS.get_or_init(|| {
        let mut letters = rustc_hash::FxHashMap::<char, String>::default();
        let mut runs = std::collections::BTreeMap::<Vec<char>, String>::new();
        let mut f = Vec::new();
        for c in FOLDED {
            f.clear();
            f.extend(fold_char(c));
            match f[..] {
                [base] if base != c => letters.entry(base).or_default().push(c),
                [_, _, ..] => runs.entry(f.clone()).or_default().push(c),
                _ => {}
            }
        }
        let runs = runs.into_iter().collect();
        Folds { letters, runs }
    })
}

/// The accents a letter of [`FOLDED`] decomposes into, as a regex. glibc refuses a range
/// of the other [`reprisekit::names::ACCENTS`] blocks in a bracket.
const DECOMPOSED_ACCENTS: &str = "[\u{300}-\u{36f}]*";

/// The characters plocate's and fd's regexes take literally only escaped.
const REGEX_META: &[u8] = b".[]\\()*+?{}|^$";

fn regex_escape(out: &mut Vec<u8>, bytes: &[u8]) {
    for &b in bytes {
        if REGEX_META.contains(&b) {
            out.push(b'\\');
        }
        out.push(b);
    }
}

/// A name search's text as fd and plocate take it. [`keep`] then checks each hit exactly.
enum Pattern {
    /// The whole text, a glob over the whole name.
    Glob(String),
    /// Each word, literally.
    Words(Vec<String>),
    /// Each word as a [`word_regex`].
    Regexes(Vec<String>),
}

/// Regexes when a case-blind search has a letter that may carry accents, else the literal words.
fn pattern(q: &Query) -> Pattern {
    if is_glob(&q.text) {
        return Pattern::Glob(glob_of(&q.text));
    }
    let words = q.text.split_whitespace();
    let plain = |w: &str| {
        let f = fold(w);
        let letters: Vec<char> = f.chars().collect();
        f == w.to_lowercase()
            && !(letters.iter())
                .any(|&c| folds().letters.contains_key(&c) || own_letter_parts(c).is_some())
            && (0..letters.len()).all(|i| runs_at(&letters, i).next().is_none())
    };
    match q.filter.case_sensitive || words.clone().all(plain) {
        true => Pattern::Words(words.map(str::to_string).collect()),
        false => Pattern::Regexes(words.map(word_regex).collect()),
    }
}

/// `word` [`fold`]ed, as a regex fd and plocate's POSIX extended syntax both read, matching
/// every name that folds to it ([`letter_regex`], [`spellings`]).
fn word_regex(word: &str) -> String {
    let word: Vec<char> = fold(word).chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < word.len() {
        let mut end = i + 1;
        let mut j = i;
        while j < end {
            end = (runs_at(&word, j).map(|(n, _)| j + n)).fold(end, usize::max);
            j += 1;
        }
        match &spellings(&word[i..end])[..] {
            [one] => out.push_str(one),
            ways => out.push_str(&format!("({})", ways.join("|"))),
        }
        i = end;
    }
    out
}

/// The most spellings [`spellings`] gives for one stretch of overlapping runs ("sss"). Past it
/// the spellings with a run near the stretch's start are dropped, so those names go unfound.
const MAX_SPELLINGS: usize = 16;

/// The regexes for each way to spell `word`: letter by letter first, then with each run that
/// fits as the one char folded to it (ß for "ss"). Past [`MAX_SPELLINGS`] the rest are dropped.
fn spellings(word: &[char]) -> Vec<String> {
    let mut from = vec![Vec::new(); word.len() + 1];
    from[word.len()] = vec![String::new()];
    for i in (0..word.len()).rev() {
        let letter = letter_regex(word[i]);
        let mut ways: Vec<String> = from[i + 1].iter().map(|r| format!("{letter}{r}")).collect();
        for (n, letters) in runs_at(word, i) {
            let run = format!("[{letters}]{DECOMPOSED_ACCENTS}");
            ways.extend(from[i + n].iter().map(|r| format!("{run}{r}")));
        }
        ways.truncate(MAX_SPELLINGS);
        from[i] = ways;
    }
    from.swap_remove(0)
}

/// The runs of [`Folds::runs`] `word` has at `i`: each run's length and the letters folded to it.
fn runs_at(word: &[char], i: usize) -> impl Iterator<Item = (usize, &'static str)> + '_ {
    (folds().runs.iter())
        .filter(move |(run, _)| word[i..].starts_with(run))
        .map(|(run, letters)| (run.len(), letters.as_str()))
}

/// A char of a [`word_regex`]: it or any char folded to it, then accents. A letter of its own
/// (й, ガ) also matches base then mark, each as any char folded to them (ｶﾞ).
fn letter_regex(c: char) -> String {
    let mut escaped = Vec::new();
    regex_escape(&mut escaped, c.encode_utf8(&mut [0; 4]).as_bytes());
    let escaped = String::from_utf8(escaped).expect("escaping adds only ASCII");
    let others = |c: char| folds().letters.get(&c).map_or("", String::as_str);
    if let Some((base, mark)) = own_letter_parts(c) {
        let (c_others, base_others, mark_others) = (others(c), others(base), others(mark));
        return format!(
            "([{c}{c_others}]|[{base}{base_others}][{mark}{mark_others}]){DECOMPOSED_ACCENTS}"
        );
    }
    let others = others(c);
    if others.is_empty() {
        return escaped;
    }
    // An ASCII mark (`^`, `]`, `\`, `-`) means something inside a bracket.
    if c.is_ascii() && !c.is_ascii_alphanumeric() {
        let all: Vec<String> = (std::iter::once(escaped))
            .chain(others.chars().map(String::from))
            .collect();
        return format!("({}){DECOMPOSED_ACCENTS}", all.join("|"));
    }
    format!("[{c}{others}]{DECOMPOSED_ACCENTS}")
}

pub(crate) fn which(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(name))
        .find(|p| {
            use std::os::unix::fs::PermissionsExt;
            std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
}

/// The folders a `PRUNEPATHS` line in `updatedb.conf` names; plocate knows nothing under them.
pub fn prune_paths(conf: &str) -> Vec<PathBuf> {
    conf.lines()
        .filter_map(|l| {
            let (key, value) = l.split_once('=')?;
            (key.trim() == "PRUNEPATHS").then_some(value)
        })
        .flat_map(|v| v.trim().trim_matches('"').split_whitespace())
        .map(PathBuf::from)
        .collect()
}

fn covered(root: &Path, pruned: &[PathBuf]) -> bool {
    !pruned.iter().any(|p| root.starts_with(p))
}

/// The tools to try for `root`, in order: plocate if its database may cover `root`, then fd.
pub fn detect(root: &Path) -> Vec<Engine> {
    let mut engines = Vec::new();
    if let Some(p) = which("plocate")
        && Path::new(PLOCATE_DB).exists()
    {
        let conf = std::fs::read_to_string(UPDATEDB_CONF).unwrap_or_default();
        if covered(root, &prune_paths(&conf)) {
            engines.push(Engine::Plocate(p));
        }
    }
    engines.extend(which("fd").or_else(|| which("fdfind")).map(Engine::Fd));
    engines
}

/// plocate's runs for `q` in order: the literal words through its index, then, for a
/// [`Query::scan`] search whose words are regexes, a scan of the whole database.
fn plocate_passes(bin: &Path, q: &Query) -> Vec<Vec<OsString>> {
    let mut passes = vec![plocate_argv(bin, q, false)];
    if q.scan && matches!(pattern(q), Pattern::Regexes(_)) {
        passes.push(plocate_argv(bin, q, true));
    }
    passes
}

/// plocate's arguments; `scan` takes [`pattern`]'s regexes, else the words go literally. plocate
/// matches folder and text against the whole path, so [`keep`] holds the text to the name and the
/// folder to its start.
fn plocate_argv(bin: &Path, q: &Query, scan: bool) -> Vec<OsString> {
    let mut folder = q.root.as_os_str().to_owned();
    if !folder.as_encoded_bytes().ends_with(b"/") {
        folder.push("/");
    }
    let mut v: Vec<OsString> = vec![bin.into(), "--null".into()];
    if !q.filter.case_sensitive {
        v.push("--ignore-case".into());
    }
    // plocate takes a path that matches every pattern.
    match (pattern(q), scan) {
        (Pattern::Regexes(words), true) => {
            let mut anchored = b"^".to_vec();
            regex_escape(&mut anchored, folder.as_bytes());
            v.extend(["--regex", "--"].map(OsString::from));
            v.push(OsString::from_vec(anchored));
            v.extend(words.into_iter().map(OsString::from));
        }
        // A glob must match the whole path; `keep` then checks it against the name alone.
        (Pattern::Glob(glob), _) => v.extend(["--".into(), folder, format!("*/{glob}").into()]),
        _ => {
            v.extend([OsString::from("--"), folder]);
            v.extend(q.text.split_whitespace().map(OsString::from));
        }
    }
    v
}

/// The mount table, which answers without waiting on any mount.
fn mounts() -> Vec<u8> {
    std::fs::read("/proc/self/mounts").unwrap_or_default()
}

/// fd's runs for `q` in order: from a root above home first home, then the rest.
fn fd_passes(bin: &Path, q: &Query, mounts: &[u8]) -> Vec<Vec<OsString>> {
    let Some((home, rel)) = home_below(q, mounts) else {
        return vec![fd_argv(bin, q, mounts)];
    };
    let in_home = Query {
        root: home,
        depth: (q.depth).map(|d| d.saturating_sub(rel.components().count())),
        ..q.clone()
    };
    let mut rest = fd_argv(bin, q, mounts);
    // Home's entries and not home, whose own name may match.
    let walked = format!("/{}/*", exclude_glob(&rel));
    rest.splice(1..1, ["--exclude".into(), walked.into()]);
    vec![fd_argv(bin, &in_home, mounts), rest]
}

/// The home folder and its path under `q.root` where that is above it. None for one reached through
/// a link, which a walk from the root does not take, and one on a network mount, which may not
/// answer.
fn home_below(q: &Query, mounts: &[u8]) -> Option<(PathBuf, PathBuf)> {
    let home = q.home.as_ref()?;
    let rel = home.strip_prefix(&q.root).ok()?;
    if rel.as_os_str().is_empty()
        || (network_below(&q.root, mounts).iter()).any(|m| rel.starts_with(m))
    {
        return None;
    }
    // From the top, so nothing is asked past a link.
    let above: Vec<&Path> = home.ancestors().take_while(|a| *a != q.root).collect();
    if above.iter().rev().any(|a| a.is_symlink()) {
        return None;
    }
    Some((home.clone(), rel.to_path_buf()))
}

/// fd's arguments; `mounts` is [`mounts`]'s table. Ignore files are not read, so a search inside a
/// git checkout still finds its ignored files.
fn fd_argv(bin: &Path, q: &Query, mounts: &[u8]) -> Vec<OsString> {
    let case = if q.filter.case_sensitive {
        "--case-sensitive"
    } else {
        "--ignore-case"
    };
    // A regex is fd's default, which every fd version reads without a flag.
    let (how, words) = match pattern(q) {
        Pattern::Glob(glob) => (Some("--glob"), vec![glob]),
        Pattern::Regexes(words) => (None, words),
        Pattern::Words(words) => (Some("--fixed-strings"), words),
    };
    let mut words = words.into_iter();
    let first = words.next().unwrap_or_default();
    let mut v: Vec<OsString> = vec![bin.into()];
    v.extend(how.map(OsString::from));
    v.extend([
        case.into(),
        "--color".into(),
        "never".into(),
        "--absolute-path".into(),
        "--print0".into(),
        "--no-ignore".into(),
    ]);
    if q.filter.hidden {
        v.push("--hidden".into());
    }
    if let Some(d) = q.depth {
        v.push("--max-depth".into());
        v.push(d.to_string().into());
    }
    let snaps = snap_data(q).and_then(|d| d.strip_prefix(&q.root).ok().map(Path::to_path_buf));
    for rel in fd_skips(&q.root, mounts).into_iter().chain(snaps) {
        v.push("--exclude".into());
        // fd anchors a leading `/` at the root it walks.
        v.push(format!("/{}", exclude_glob(&rel)).into());
    }
    // One argument each, so a word starting with `-` is no option.
    v.extend(words.map(|w| format!("--and={w}").into()));
    v.push("--".into());
    v.push(first.into());
    v.push(q.root.as_os_str().to_owned());
    v
}

/// Whether a path a tool printed belongs in the answer: the name holds the text, the
/// path is below the root within the depth, and hidden components and system
/// trees pass the filter. plocate matches whole paths, so this is needed.
pub fn keep(q: &Query, path: &Path) -> bool {
    let Ok(rel) = path.strip_prefix(&q.root) else {
        return false;
    };
    let named = (path.file_name())
        .is_some_and(|n| name_matches(&q.text, &n.to_string_lossy(), q.filter.case_sensitive));
    if !named {
        return false;
    }
    if !q.filter.system && in_system(path) && !in_system(&q.root) {
        return false;
    }
    if pseudo_below(&q.root).any(|d| path.starts_with(d)) && !path.starts_with(RUN_MEDIA) {
        return false;
    }
    if snap_data(q).is_some_and(|d| path.starts_with(d)) {
        return false;
    }
    let mut depth = 0;
    for c in rel.components() {
        depth += 1;
        if !q.filter.hidden && c.as_os_str().as_encoded_bytes().starts_with(b".") {
            return false;
        }
    }
    depth > 0 && q.depth.is_none_or(|d| depth <= d)
}

/// Whether a `.hidden` between `root` and `path` lists a step down, `path`'s name included. Lists are cached in `lists`.
fn listed_below(
    root: &Path,
    path: &Path,
    lists: &mut std::collections::HashMap<PathBuf, crate::hidden::Listed>,
) -> bool {
    let Ok(rel) = path.strip_prefix(root) else {
        return false;
    };
    let mut dir = root.to_path_buf();
    for c in rel.components() {
        let listed = lists
            .entry(dir.clone())
            .or_insert_with(|| crate::hidden::Listed::read(&dir));
        if listed.contains(c.as_os_str()) {
            return true;
        }
        dir.push(c);
    }
    false
}

/// The home folder's [`SNAP_DATA`] when hidden entries are left out and it lies strictly below
/// the root: a search from inside it still walks it.
fn snap_data(q: &Query) -> Option<PathBuf> {
    let dir = q.home.as_ref()?.join(SNAP_DATA);
    (!q.filter.hidden && dir.starts_with(&q.root) && dir != q.root).then_some(dir)
}

/// [`PSEUDO_DIRS`] strictly below `root`.
fn pseudo_below(root: &Path) -> impl Iterator<Item = &'static Path> {
    (PSEUDO_DIRS.iter())
        .map(Path::new)
        .filter(move |d| d.starts_with(root) && *d != root)
}

/// fd's exclude for `rel`, which fd takes as UTF-8: a byte that is not UTF-8 is a `?`, which
/// fd matches against one byte.
fn exclude_glob(rel: &Path) -> String {
    let mut out = String::new();
    for chunk in rel.as_os_str().as_bytes().utf8_chunks() {
        out.push_str(&glob_escape(chunk.valid()));
        out.extend(chunk.invalid().iter().map(|_| '?'));
    }
    out
}

/// `name` as a gitignore glob matching only itself; trailing spaces, which a gitignore line
/// drops, are escaped.
fn glob_escape(name: &str) -> String {
    let body = name.trim_end_matches(' ');
    let mut out = String::with_capacity(name.len() + 8);
    for c in body.chars() {
        if matches!(c, '*' | '?' | '[' | ']' | '{' | '}' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    for _ in body.len()..name.len() {
        out.push_str("\\ ");
    }
    out
}

/// The network mounts of `mounts` strictly below `root`, which may not answer, relative to it. A
/// root reached through a link also holds the mounts below the folder it resolves to.
fn network_below(root: &Path, mounts: &[u8]) -> Vec<PathBuf> {
    let real = std::fs::canonicalize(root).ok();
    let roots = [Some(root), real.as_deref()];
    (crate::places::network_mounts(mounts).into_iter())
        .filter_map(|m| {
            (roots.iter().flatten())
                .find_map(|r| m.strip_prefix(r).ok())
                .filter(|rel| !rel.as_os_str().is_empty())
                .map(Path::to_path_buf)
        })
        .collect()
}

/// The trees fd keeps out of a walk from `root`, relative to it: [`pseudo_below`], /run by its
/// children but [`RUN_MEDIA`], and [`network_below`]. /run is a tmpfs, so listing it never blocks.
fn fd_skips(root: &Path, mounts: &[u8]) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    for dir in pseudo_below(root) {
        match dir == Path::new("/run") {
            false => dirs.push(dir.to_path_buf()),
            true => dirs.extend(
                (std::fs::read_dir(dir).into_iter().flatten().flatten())
                    .map(|e| e.path())
                    .filter(|p| p != Path::new(RUN_MEDIA)),
            ),
        }
    }
    let mut skips: Vec<PathBuf> = (dirs.iter())
        .filter_map(|d| d.strip_prefix(root).ok().map(Path::to_path_buf))
        .chain(network_below(root, mounts))
        .collect();
    skips.sort();
    skips.dedup();
    skips
}

fn in_system(path: &Path) -> bool {
    SYSTEM_DIRS.iter().any(|d| path.starts_with(d))
}

/// Whether `path` passes the dates, sizes and kinds (links followed); unreadable entries fail.
fn keep_meta(f: &Filter, path: &Path) -> bool {
    if !f.reads_meta() {
        return true;
    }
    let Ok(m) = std::fs::metadata(path) else {
        return false;
    };
    let secs = |t: std::io::Result<_>| t.ok().map(crate::listing::unix_secs);
    f.admits(
        m.is_dir(),
        m.len(),
        [secs(m.modified()), secs(m.created()), secs(m.accessed())],
    ) && f.kind.as_ref().is_none_or(|k| k.admits(path, &m))
}

/// Whether `path` holds the filter's phrase (always, when none). Only regular
/// files are read; the open uses O_NONBLOCK and O_NOCTTY so a FIFO or
/// terminal cannot hang it.
fn keep_content(f: &Filter, path: &Path, cancel: &AtomicBool) -> bool {
    use std::os::unix::fs::OpenOptionsExt;
    if f.content.is_empty() {
        return true;
    }
    let Ok(file) = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
    else {
        return false;
    };
    if !file.metadata().is_ok_and(|m| m.is_file()) {
        return false;
    }
    holds(file.take(CONTENT_CAP), &f.content, f.case_sensitive, cancel)
}

/// Whether `reader` holds `phrase`, found across block boundaries. Case is
/// folded with Unicode lowercase unless `case_sensitive`; invalid UTF-8
/// matches no letter. A NUL in the first block marks a binary, which holds
/// nothing, as does a read cancelled mid-way.
pub fn holds(
    mut reader: impl Read,
    phrase: &str,
    case_sensitive: bool,
    cancel: &AtomicBool,
) -> bool {
    let fold = |s: &str| {
        if case_sensitive {
            s.to_string()
        } else {
            s.to_lowercase()
        }
    };
    let needle = fold(phrase);
    if needle.is_empty() {
        return true;
    }
    // `raw`: a character cut by the block end; `carry`: folded text a match could start in.
    let mut raw: Vec<u8> = Vec::new();
    let mut carry = String::new();
    let mut buf = vec![0u8; BLOCK];
    let mut first = true;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return false;
        }
        let n = match reader.read(&mut buf) {
            Ok(0) => return false,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return false,
        };
        if std::mem::take(&mut first) && buf[..n].contains(&0) {
            return false;
        }
        raw.extend_from_slice(&buf[..n]);
        let whole = match std::str::from_utf8(&raw) {
            Ok(_) => raw.len(),
            Err(e) if e.error_len().is_none() => e.valid_up_to(),
            Err(_) => raw.len(),
        };
        let rest = raw.split_off(whole);
        carry.push_str(&fold(&String::from_utf8_lossy(&raw)));
        raw = rest;
        if carry.contains(&needle) {
            return true;
        }
        // A later match starts in the last needle.len() - 1 bytes.
        let mut keep = carry.len().saturating_sub(needle.len() - 1);
        while !carry.is_char_boundary(keep) {
            keep -= 1;
        }
        carry.drain(..keep);
    }
}

/// Runs the search and returns the paths that pass [`keep`] and the filter,
/// in the tool's order, less those a `.hidden` lists unless the filter wants
/// hidden entries. Stops at `q.limit`, `q.budget` or `cancel`, killing the
/// tool. Each tool [`detect`] lists adds what those before it did not find.
/// Empty text with nothing to narrow it finds nothing.
pub fn run(q: &Query, cancel: &AtomicBool) -> Vec<PathBuf> {
    try_run(q, cancel).unwrap_or_default()
}

/// [`run`], or None when [`detect`] finds no tool that searches `q.root`.
pub fn try_run(q: &Query, cancel: &AtomicBool) -> Option<Vec<PathBuf>> {
    if q.text.trim().is_empty() && !q.filter.narrows() {
        return Some(Vec::new());
    }
    let engines = detect(&q.root);
    if engines.is_empty() {
        return None;
    }
    Some(run_engines(
        &engines,
        q,
        cancel,
        Arc::new(|_: &Path| true),
        &mounts(),
    ))
}

/// What the launcher and Explorer's Search say when [`try_run`] finds no tool.
pub fn no_tool() -> String {
    tr!("search-no-tool")
}

/// [`try_run`] over `engines` in order. Each runs on what is left of the budget and the limit and
/// adds what is not found yet. One that others follow fills at most half of the limit; the rest of
/// its hits take what the others leave. None answers from the network mounts of `mounts` below the
/// root.
fn run_engines(
    engines: &[Engine],
    q: &Query,
    cancel: &AtomicBool,
    admit: Admit,
    mounts: &[u8],
) -> Vec<PathBuf> {
    let started = Instant::now();
    let mut found = Vec::new();
    let mut spare = Vec::new();
    let mut seen = std::collections::HashSet::new();
    'engines: for (i, engine) in engines.iter().enumerate() {
        let (passes, stale) = match engine {
            Engine::Plocate(bin) => {
                let away = network_below(&q.root, mounts);
                let away: Vec<PathBuf> = away.into_iter().map(|rel| q.root.join(rel)).collect();
                (plocate_passes(bin, q), Some(away))
            }
            Engine::Fd(bin) => (fd_passes(bin, q, mounts), None),
        };
        for argv in passes {
            let budget = q.budget.saturating_sub(started.elapsed());
            if budget.is_zero() || cancel.load(Ordering::Relaxed) {
                break 'engines;
            }
            if found.len() >= q.limit {
                break;
            }
            let mut cmd = Command::new(&argv[0]);
            cmd.args(&argv[1..]);
            let part = Query {
                budget,
                limit: q.limit - found.len(),
                ..q.clone()
            };
            // A later pass repeats earlier hits; they must not count against its limit.
            let fresh: Admit = match seen.is_empty() {
                true => admit.clone(),
                false => {
                    let (had, admit) = (seen.clone(), admit.clone());
                    Arc::new(move |p: &Path| !had.contains(p) && admit(p))
                }
            };
            let hits = collect_where(cmd, &part, cancel, fresh, stale.clone());
            found.extend(hits.into_iter().filter(|p| seen.insert(p.clone())));
        }
        if i + 1 < engines.len() && found.len() > q.limit / 2 {
            spare = found.split_off(q.limit / 2);
            for path in &spare {
                seen.remove(path);
            }
        }
    }
    let hits = network_hits(q, &admit, mounts, cancel);
    found.extend(hits.chain(spare).filter(|p| seen.insert(p.clone())));
    found.truncate(q.limit);
    found
}

/// The network mounts below the root whose own names match, which the walks leave out with
/// everything under them. A filter that reads metadata or content would have to ask the mount,
/// so finds none of them. A mount inside another is under it too, and its `.hidden` lists would
/// be read off the outer mount outside the search's watchdog, so it is never a hit. Nothing
/// once `cancel` is set.
fn network_hits<'a>(
    q: &'a Query,
    admit: &'a Admit,
    mounts: &[u8],
    cancel: &'a AtomicBool,
) -> impl Iterator<Item = PathBuf> + 'a {
    let mut lists = std::collections::HashMap::new();
    let away = network_below(&q.root, mounts);
    let outer: Vec<PathBuf> = (away.iter())
        .filter(|m| !away.iter().any(|o| o != *m && m.starts_with(o)))
        .map(|rel| q.root.join(rel))
        .collect();
    outer.into_iter().filter(move |path| {
        !cancel.load(Ordering::Relaxed)
            && !q.filter.narrows()
            && keep(q, path)
            && (q.filter.hidden || !listed_below(&q.root, path, &mut lists))
            && admit(path)
    })
}

/// [`run`]'s reading half, for any command printing paths that each end in a NUL.
pub fn collect(cmd: Command, q: &Query, cancel: &AtomicBool) -> Vec<PathBuf> {
    collect_where(cmd, q, cancel, Arc::new(|_| true), None)
}

type Admit = Arc<dyn Fn(&Path) -> bool + Send + Sync>;

/// `stale`, for a tool answering from a database, drops paths under its folders (the network
/// mounts, unasked, as their files may not answer) and paths that no longer exist.
fn collect_where(
    cmd: Command,
    q: &Query,
    cancel: &AtomicBool,
    admit: Admit,
    stale: Option<Vec<PathBuf>>,
) -> Vec<PathBuf> {
    let (filter, root) = (q.filter.clone(), q.root.clone());
    let mut lists = std::collections::HashMap::new();
    collect_with(cmd, q, cancel, move |path, stop| {
        (stale.as_ref()).is_none_or(|away| {
            !away.iter().any(|m| path.starts_with(m)) && std::fs::symlink_metadata(path).is_ok()
        }) && (filter.hidden || !listed_below(&root, path, &mut lists))
            && keep_meta(&filter, path)
            && admit(path)
            && keep_content(&filter, path, stop)
    })
}

/// [`collect`] with `check` deciding each path [`keep`] passes. Checks run in
/// order on their own thread, so one blocked in the file system (a stalled
/// network mount) cannot hold the search: the budget and `cancel` still end it
/// with what passed. `check`'s flag goes up when the search is over; a check
/// still blocked then finishes alone and its answer is dropped.
fn collect_with(
    mut cmd: Command,
    q: &Query,
    cancel: &AtomicBool,
    mut check: impl FnMut(&Path, &AtomicBool) -> bool + Send + 'static,
) -> Vec<PathBuf> {
    let started = Instant::now();
    // Only a live search reaps and kills the tool; a dialog process that exits mid-search takes
    // fd with it. plocate is setgid, which drops the signal, and ends at its next write.
    crate::subprocess::die_with_thread(&mut cmd);
    let child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let mut child = match child {
        Ok(c) => c,
        Err(e) => {
            log::warn!("search: cannot start {:?}: {e}", cmd.get_program());
            return Vec::new();
        }
    };
    let Some(mut out) = child.stdout.take() else {
        return Vec::new();
    };
    let fd = out.as_raw_fd();
    let over = Arc::new(AtomicBool::new(false));
    let (to_check, checking) = mpsc::channel::<PathBuf>();
    let (verdict, verdicts) = mpsc::channel::<(PathBuf, bool)>();
    let stop = over.clone();
    let spawned = std::thread::Builder::new()
        .name("search-check".into())
        .spawn(move || {
            for path in checking {
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                let ok = check(&path, &stop);
                if verdict.send((path, ok)).is_err() {
                    return;
                }
            }
        });
    if let Err(e) = spawned {
        log::warn!("search: cannot start a thread: {e}");
        let _ = child.kill();
        let _ = child.wait();
        return Vec::new();
    }
    let mut found = Vec::new();
    let mut waiting = 0usize;
    // True once the limit is reached.
    let take = |found: &mut Vec<PathBuf>, waiting: &mut usize, (path, ok): (PathBuf, bool)| {
        *waiting -= 1;
        if ok {
            found.push(path);
        }
        found.len() >= q.limit
    };
    let mut open = true;
    let mut pending: Vec<u8> = Vec::new();
    let mut buf = [0u8; 8192];
    'read: loop {
        // Read the end conditions before draining, so a verdict sent before the
        // cancel or the budget's end is kept.
        let cancelled = cancel.load(Ordering::Acquire);
        let left = q.budget.saturating_sub(started.elapsed());
        while let Ok(v) = verdicts.try_recv() {
            if take(&mut found, &mut waiting, v) {
                break 'read;
            }
        }
        if cancelled || left.is_zero() {
            break;
        }
        if !open {
            if waiting == 0 {
                break;
            }
            match verdicts.recv_timeout(left.min(Duration::from_millis(SLICE_MS as u64))) {
                Ok(v) => {
                    if take(&mut found, &mut waiting, v) {
                        break;
                    }
                    continue;
                }
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        let mut pfd = libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        let wait = (left.as_millis() as i32).clamp(1, SLICE_MS);
        // SAFETY: `pfd` is one valid pollfd for the duration of the call.
        let ready = unsafe { libc::poll(&mut pfd, 1, wait) };
        if ready == 0 {
            continue;
        }
        if ready < 0 {
            if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            break;
        }
        let n = match out.read(&mut buf) {
            Ok(0) => {
                open = false;
                continue;
            }
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => {
                open = false;
                continue;
            }
        };
        pending.extend_from_slice(&buf[..n]);
        while let Some(end) = pending.iter().position(|&b| b == 0) {
            let path: Vec<u8> = pending.drain(..=end).collect();
            let path = PathBuf::from(OsStr::from_bytes(without_end_slash(&path[..end])));
            if keep(q, &path) && to_check.send(path).is_ok() {
                waiting += 1;
            }
        }
    }
    over.store(true, Ordering::Relaxed);
    abandon(child);
    found
}

/// `fd` ends a folder's path with a `/`, which would stay in the path's text.
fn without_end_slash(path: &[u8]) -> &[u8] {
    match path {
        [rest @ .., b'/'] if !rest.is_empty() => rest,
        _ => path,
    }
}

/// Kills `child` and reaps it on a thread of its own. A tool with a thread blocked on a stopped
/// network mount stays a zombie past SIGKILL until the mount answers, so waiting here would keep
/// the search's answer with it.
fn abandon(mut child: std::process::Child) {
    let _ = child.kill();
    if let Ok(Some(_)) = child.try_wait() {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("search-reap".into())
        .spawn(move || child.wait());
    if let Err(e) = spawned {
        log::warn!("search: cannot start a thread to reap the tool: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(root: &str, depth: Option<usize>) -> Query {
        Query {
            text: "note".into(),
            root: root.into(),
            depth,
            limit: 100,
            budget: Duration::from_secs(5),
            filter: Filter::default(),
            home: None,
            scan: true,
        }
    }

    fn sh(script: &str) -> Command {
        let mut c = Command::new("sh");
        c.args(["-c", script]);
        c
    }

    #[test]
    fn fd_walks_the_root_with_a_literal_case_blind_name_match() {
        let hangul = Query {
            text: "한국".into(),
            ..q("/home/u", Some(6))
        };
        let v = fd_argv(Path::new("/usr/bin/fd"), &hangul, b"");
        assert_eq!(
            v,
            [
                "/usr/bin/fd",
                "--fixed-strings",
                "--ignore-case",
                "--color",
                "never",
                "--absolute-path",
                "--print0",
                "--no-ignore",
                "--max-depth",
                "6",
                "--",
                "한국",
                "/home/u"
            ]
            .map(OsString::from)
        );
        let v = fd_argv(Path::new("fd"), &q("/", None), b"");
        assert!(!v.iter().any(|a| a == "--max-depth"), "no depth, no cap");
    }

    /// An executable `dir/name` running `body`. A child shell writes it: a write handle opened
    /// here would leak into a child a parallel test forks, failing the exec with ETXTBSY.
    fn tool(dir: &Path, name: &str, body: &str) -> PathBuf {
        let path = dir.join(name);
        let ok = Command::new("sh")
            .arg("-c")
            .arg(r#"printf '#!/bin/sh\n%s\n' "$1" > "$2" && chmod 755 "$2""#)
            .args([OsStr::new("sh"), OsStr::new(body), path.as_os_str()])
            .status()
            .is_ok_and(|s| s.success());
        assert!(ok, "the tool is written");
        path
    }

    #[test]
    fn fd_walks_the_whole_folder_after_plocate_answered() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path();
        let hit = root.join("note-indexed");
        std::fs::write(&hit, "x").unwrap();
        let args = root.join("args");
        let engines = [
            Engine::Plocate(tool(
                root,
                "plocate",
                &format!("printf '%s\\0' {}", hit.display()),
            )),
            Engine::Fd(tool(
                root,
                "fd",
                &format!("printf '%s\\n' \"$@\" > {}", args.display()),
            )),
        ];
        for query in [Query::folder("note", root), Query::launcher("note", root)] {
            // The launcher's own budget is short for a tool this test starts as a shell.
            let query = Query {
                budget: Duration::from_secs(5),
                ..query
            };
            let none = AtomicBool::new(false);
            let found = run_engines(&engines, &query, &none, Arc::new(|_| true), b"");
            assert_eq!(found, [hit.as_path()]);
            let asked = std::fs::read_to_string(&args).unwrap();
            let alone = fd_argv(Path::new("fd"), &query, b"");
            let alone: Vec<_> = alone[1..].iter().map(|a| a.to_str().unwrap()).collect();
            assert_eq!(asked.lines().collect::<Vec<_>>(), alone);
            std::fs::remove_file(&args).unwrap();
        }
    }

    #[test]
    fn a_search_from_the_root_never_enters_the_kernel_and_runtime_trees() {
        let excluded = |root: &str| -> Vec<String> {
            let v = fd_argv(Path::new("fd"), &q(root, None), b"");
            (v.windows(2).filter(|w| w[0] == "--exclude"))
                .map(|w| w[1].to_string_lossy().into_owned())
                .collect()
        };
        let all = excluded("/");
        for dir in ["/dev", "/proc", "/sys"] {
            assert!(all.iter().any(|e| e == dir), "{dir}");
        }
        let stick = Path::new("/run/media/u/STICK/note");
        assert!(
            !all.iter().any(|e| stick.starts_with(e)),
            "removable drives stay searchable: {all:?}"
        );
        if Path::new("/run/user").is_dir() {
            assert!(
                all.iter().any(|e| e == "/run/user"),
                "gvfs's mounts stay out"
            );
        }
        assert!(excluded("/home/u").is_empty());
        assert!(excluded("/run").is_empty(), "a search inside one walks it");
        assert!(excluded("/run/media/u").is_empty());
        let root = q("/", None);
        assert!(
            !keep(&root, Path::new("/proc/1/note")),
            "plocate's hits too"
        );
        assert!(keep(&root, Path::new("/home/u/proc/note")));
        assert!(keep(&root, stick));
        assert!(!keep(&root, Path::new("/run/user/1000/gvfs/x")));
        assert!(keep(
            &q("/run/media/u", None),
            Path::new("/run/media/u/note")
        ));
    }

    #[test]
    fn network_mounts_below_the_root_are_left_out_of_the_walk() {
        let mounts = b"\
/dev/sda2 / btrfs rw 0 0
/dev/sda2 /home btrfs rw 0 0
u@h:/ /home/u/nas fuse.sshfs rw 0 0
//box/s /home/u/a\\040[b] cifs rw 0 0
server:/x /mnt/nfs nfs4 rw 0 0
/dev/sdb1 /home/u/usb fuseblk rw 0 0
gocryptfs /home/u/vault fuse.gocryptfs rw 0 0
u@h:/ /home/u nfs rw 0 0
";
        let excluded = |root: &str| -> Vec<String> {
            let v = fd_argv(Path::new("fd"), &q(root, None), mounts);
            (v.windows(2).filter(|w| w[0] == "--exclude"))
                .map(|w| w[1].to_string_lossy().into_owned())
                .collect()
        };
        assert_eq!(excluded("/home/u"), ["/a \\[b\\]", "/nas"]);
        assert_eq!(
            excluded("/home/u/nas"),
            Vec::<String>::new(),
            "a search inside one walks it"
        );
        assert!(excluded("/").contains(&"/mnt/nfs".to_string()));
        assert!(excluded("/").contains(&"/home/u".to_string()));
    }

    #[test]
    fn a_network_mount_named_with_a_trailing_space_is_left_out_by_its_whole_name() {
        let mounts = b"u@h:/ /home/u/share\\040\\040 fuse.sshfs rw 0 0\n";
        let v = fd_argv(Path::new("fd"), &q("/home/u", None), mounts);
        let excluded: Vec<_> = (v.windows(2).filter(|w| w[0] == "--exclude"))
            .map(|w| w[1].to_string_lossy().into_owned())
            .collect();
        assert_eq!(excluded, ["/share\\ \\ "]);
    }

    #[test]
    fn a_network_mount_with_a_non_utf8_name_is_left_out_byte_for_byte() {
        let excluded = |mounts: &[u8]| -> Vec<String> {
            let v = fd_argv(Path::new("fd"), &q("/home/u", None), mounts);
            (v.windows(2).filter(|w| w[0] == "--exclude"))
                .map(|w| w[1].to_string_lossy().into_owned())
                .collect()
        };
        assert_eq!(
            excluded(b"u@h:/ /home/u/data/\xff/n[a]s fuse.sshfs rw 0 0\n"),
            ["/data/?/n\\[a\\]s"]
        );
        assert_eq!(
            excluded(b"u@h:/ /home/u/Caf\xe9 fuse.sshfs rw 0 0\n"),
            ["/Caf?"]
        );
    }

    #[test]
    fn a_network_mount_whose_name_matches_is_a_hit_unless_the_filter_reads_it() {
        let t = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(t.path()).unwrap();
        let local = root.join("note-local");
        std::fs::write(&local, "x").unwrap();
        let fd = Engine::Fd(tool(
            &root,
            "fd",
            &format!("printf '%s\\0' {}", local.display()),
        ));
        let mounts = format!(
            "u@h:/ {0}/Notes-nas fuse.sshfs rw 0 0\nu@h:/ {0}/other fuse.sshfs rw 0 0\n",
            root.display()
        );
        let run = |query: &Query| {
            run_engines(
                std::slice::from_ref(&fd),
                query,
                &AtomicBool::new(false),
                Arc::new(|_| true),
                mounts.as_bytes(),
            )
        };
        let query = q(&root.to_string_lossy(), None);
        assert_eq!(run(&query), [local.clone(), root.join("Notes-nas")]);
        let sized = Query {
            filter: Filter {
                size: Some((0, 10)),
                ..Filter::default()
            },
            ..query
        };
        assert_eq!(run(&sized), [local], "a size asks the mount");
    }

    #[test]
    fn a_network_mount_inside_another_is_no_hit_and_a_cancel_finds_none() {
        let t = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(t.path()).unwrap();
        let fd = Engine::Fd(tool(&root, "fd", "true"));
        let mounts = format!(
            "u@h:/ {0}/Notes-nas fuse.sshfs rw 0 0\nu@h:/b {0}/Notes-nas/notes-b fuse.sshfs rw 0 0\n",
            root.display()
        );
        let run = |cancel: bool| {
            run_engines(
                std::slice::from_ref(&fd),
                &q(&root.to_string_lossy(), None),
                &AtomicBool::new(cancel),
                Arc::new(|_| true),
                mounts.as_bytes(),
            )
        };
        assert_eq!(run(false), [root.join("Notes-nas")]);
        assert_eq!(run(true), Vec::<PathBuf>::new());
    }

    #[test]
    fn a_folder_opened_through_a_link_leaves_the_network_mounts_below_its_target_out() {
        let t = tempfile::tempdir().unwrap();
        let real = std::fs::canonicalize(t.path()).unwrap().join("real");
        std::fs::create_dir_all(real.join("nas")).unwrap();
        let link = t.path().join("home");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let mounts = format!("u@h:/ {}/nas fuse.sshfs rw 0 0\n", real.display());
        let v = fd_argv(
            Path::new("fd"),
            &q(&link.to_string_lossy(), None),
            mounts.as_bytes(),
        );
        let excluded: Vec<_> = (v.windows(2).filter(|w| w[0] == "--exclude"))
            .map(|w| w[1].to_string_lossy().into_owned())
            .collect();
        assert_eq!(excluded, ["/nas"]);
    }

    #[test]
    fn plocate_hits_inside_a_network_mount_below_the_root_are_dropped() {
        let t = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(t.path()).unwrap();
        std::fs::create_dir(root.join("nas")).unwrap();
        let (remote, local) = (root.join("nas/note-remote"), root.join("note-local"));
        std::fs::write(&remote, "x").unwrap();
        std::fs::write(&local, "x").unwrap();
        let body = format!(
            "printf '%s\\0%s\\0' {} {}",
            remote.display(),
            local.display()
        );
        let plocate = Engine::Plocate(tool(&root, "plocate", &body));
        let mounts = format!("u@h:/ {}/nas fuse.sshfs rw 0 0\n", root.display());
        let found = run_engines(
            &[plocate],
            &q(&root.to_string_lossy(), None),
            &AtomicBool::new(false),
            Arc::new(|_| true),
            mounts.as_bytes(),
        );
        assert_eq!(found, [local]);
    }

    #[test]
    fn a_plocate_hit_whose_file_is_gone_is_dropped() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path();
        std::fs::write(root.join("note-kept"), "x").unwrap();
        let body = format!(
            "printf '%s\\0%s\\0' {} {}",
            root.join("note-gone").display(),
            root.join("note-kept").display()
        );
        let plocate = Engine::Plocate(tool(root, "plocate", &body));
        let query = q(&root.to_string_lossy(), None);
        let found = run_engines(
            &[plocate],
            &query,
            &AtomicBool::new(false),
            Arc::new(|_| true),
            b"",
        );
        assert_eq!(found, [root.join("note-kept")]);
    }

    #[test]
    fn a_file_the_database_never_held_joins_plocate_hits_whatever_its_age() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path();
        let (indexed, old) = (root.join("note-indexed"), root.join("note-old"));
        std::fs::write(&indexed, "x").unwrap();
        std::fs::File::create(&old)
            .and_then(|f| f.set_modified(std::time::UNIX_EPOCH))
            .unwrap();
        // fd as it answers a time filter: the old file fails it.
        let fd = format!(
            r#"case " $* " in *" --changed-within "*) ;; *) printf '%s\0%s\0' {} {};; esac"#,
            old.display(),
            indexed.display(),
        );
        let plocate = format!("printf '%s\\0' {}", indexed.display());
        let engines = [
            Engine::Plocate(tool(root, "plocate", &plocate)),
            Engine::Fd(tool(root, "fd", &fd)),
        ];
        let query = q(&root.to_string_lossy(), None);
        let found = run_engines(
            &engines,
            &query,
            &AtomicBool::new(false),
            Arc::new(|_| true),
            b"",
        );
        assert_eq!(found, [indexed, old], "each once");
    }

    #[test]
    fn a_match_in_home_is_found_though_system_files_fill_the_limit() {
        let t = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(t.path()).unwrap();
        let (usr, home) = (root.join("usr"), root.join("home/u"));
        std::fs::create_dir_all(&usr).unwrap();
        std::fs::create_dir_all(&home).unwrap();
        for i in 0..20 {
            std::fs::write(usr.join(format!("note-{i:02}")), "x").unwrap();
        }
        let own = home.join("note-own");
        std::fs::write(&own, "x").unwrap();
        let system = format!("printf '%s\\0' {}/*", usr.display());
        // fd from the root answers with system files, from home with home's.
        let fd = format!(
            r#"for last; do :; done; case "$last" in {}) printf '%s\0' {};; *) {system};; esac"#,
            home.display(),
            own.display(),
        );
        let engines = [
            Engine::Plocate(tool(&root, "plocate", &system)),
            Engine::Fd(tool(&root, "fd", &fd)),
        ];
        let query = Query {
            limit: 10,
            home: Some(home),
            ..q(&root.to_string_lossy(), None)
        };
        let run = |engines: &[Engine]| {
            let cancel = AtomicBool::new(false);
            run_engines(engines, &query, &cancel, Arc::new(|_| true), b"")
        };
        let found = run(&engines);
        assert!(found.contains(&own), "{found:?}");
        assert_eq!(found.len(), 10);
        let silent = Engine::Fd(tool(&root, "none", "true"));
        let found = run(&[engines[0].clone(), silent]);
        assert_eq!(found.len(), 10, "fd's share goes back to plocate's hits");
        assert_eq!(run(&engines[..1]).len(), 10);
    }

    #[test]
    fn fd_from_above_home_walks_home_first_and_once() {
        let t = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(t.path()).unwrap();
        let home = root.join("home/u");
        std::fs::create_dir_all(&home).unwrap();
        std::os::unix::fs::symlink(&home, root.join("link")).unwrap();
        let passes = |home: &Path, mounts: &str| {
            let query = Query {
                home: Some(home.to_path_buf()),
                ..q(&root.to_string_lossy(), Some(6))
            };
            fd_passes(Path::new("fd"), &query, mounts.as_bytes())
        };
        let two = passes(&home, "");
        let roots: Vec<_> = two.iter().map(|v| v.last().unwrap().as_os_str()).collect();
        assert_eq!(roots, [home.as_os_str(), root.as_os_str()]);
        assert!(two[0].windows(2).any(|w| w == ["--max-depth", "4"]));
        assert_eq!(two[1][1..3], ["--exclude", "/home/u/*"]);
        assert_eq!(passes(&root.join("link"), "").len(), 1, "a linked home");
        let nas = format!("u@h:/ {}/home fuse.sshfs rw 0 0\n", root.display());
        assert_eq!(passes(&home, &nas).len(), 1, "a home on the network");
        assert_eq!(passes(&root, "").len(), 1, "a search of home itself");
    }

    #[test]
    fn a_name_with_a_line_break_is_one_hit() {
        let found = collect(
            sh("printf '/r/a note\\nb.txt\\0/r/note\\0'"),
            &q("/r", None),
            &AtomicBool::new(false),
        );
        assert_eq!(found, ["/r/a note\nb.txt", "/r/note"].map(PathBuf::from));
        let one = |argv: Vec<OsString>, flag: &str| argv.iter().any(|a| a == flag);
        let query = q("/r", None);
        assert!(one(fd_argv(Path::new("fd"), &query, b""), "--print0"));
        assert!(one(
            plocate_argv(Path::new("plocate"), &query, true),
            "--null"
        ));
    }

    #[test]
    fn plocate_asks_for_the_folder_and_the_text_in_one_path() {
        let digits = Query {
            text: "2024".into(),
            ..q("/home/u", None)
        };
        let v = plocate_argv(Path::new("/usr/bin/plocate"), &digits, false);
        assert_eq!(
            v,
            [
                "/usr/bin/plocate",
                "--null",
                "--ignore-case",
                "--",
                "/home/u/",
                "2024"
            ]
            .map(OsString::from)
        );
        let root = Query {
            root: "/".into(),
            ..digits
        };
        let v = plocate_argv(Path::new("plocate"), &root, false);
        assert_eq!(v[4], "/", "the root keeps its one slash");
    }

    #[test]
    fn a_glob_reaches_fd_and_plocate_with_only_its_wildcards_unescaped() {
        let glob = Query {
            text: "a[1]{x}\\*.t?t".into(),
            ..q("/home/u", None)
        };
        let fd = fd_argv(Path::new("fd"), &glob, b"");
        assert_eq!(fd[1], "--glob");
        assert_eq!(fd[fd.len() - 2], "a\\[1\\]\\{x\\}\\\\*.t?t");
        let plocate = plocate_argv(Path::new("plocate"), &glob, false);
        assert_eq!(plocate.last().unwrap(), "*/a\\[1\\]\\{x\\}\\\\*.t?t");
        assert!(keep(&glob, Path::new("/home/u/A[1]{x}\\b.txt")));
        assert!(!keep(&glob, Path::new("/home/u/a[1]{x}\\b.txt.bak")));
    }

    /// The name pattern fd and plocate get for `text`, and plocate's folder pattern.
    fn patterns(text: &str) -> (String, String, String) {
        let query = Query {
            text: text.into(),
            ..q("/home/u (1)", None)
        };
        let fd = fd_argv(Path::new("fd"), &query, b"");
        let plocate = plocate_argv(Path::new("plocate"), &query, true);
        assert!(
            !fd.iter().any(|a| a == "--fixed-strings"),
            "fd reads a regex"
        );
        assert_eq!(plocate[1..5], ["--null", "--ignore-case", "--regex", "--"]);
        let s = |a: &OsString| a.to_str().unwrap().to_string();
        (s(&fd[fd.len() - 2]), s(&plocate[6]), s(&plocate[5]))
    }

    #[test]
    fn a_decomposed_cyrillic_letter_is_found_by_either_spelling_and_not_by_its_base() {
        let regex = |re: &str, name: &str| regex::Regex::new(re).unwrap().is_match(name);
        let found = |text: &str, name: &str| {
            let query = Query {
                text: text.into(),
                ..q("/home/u (1)", None)
            };
            let path = Path::new("/home/u (1)").join(name);
            regex(&patterns(text).0, name) && keep(&query, &path)
        };
        for (letters, names) in [
            (["йод", "и\u{306}од"], ["йод.txt", "и\u{306}од.txt"]),
            (["ёж", "е\u{308}ж"], ["Ёж.txt", "Е\u{308}ж.txt"]),
        ] {
            for text in letters {
                for name in names {
                    assert!(found(text, name), "{text:?} finds {name:?}");
                }
            }
        }
        for name in ["йод.txt", "и\u{306}од.txt"] {
            assert!(!found("иод", name), "иод finds no {name:?}");
        }
    }

    #[test]
    fn kana_with_a_voicing_mark_is_found_written_half_width_or_whole() {
        let found = |text: &str, name: &str| {
            let query = Query {
                text: text.into(),
                ..q("/home/u", None)
            };
            let (fd, plocate, _) = patterns(text);
            let matches = |re: &str| regex::Regex::new(re).unwrap().is_match(name);
            matches(&fd) && matches(&plocate) && keep(&query, &Path::new("/home/u").join(name))
        };
        let names = [
            "ガイド.txt",
            "ｶﾞｲﾄﾞ.txt",
            "カ\u{3099}イト\u{3099}.txt",
            "ｶ\u{3099}ｲﾄ\u{3099}.txt",
        ];
        for text in ["ガイド", "ｶﾞｲﾄﾞ", "カ\u{3099}イト\u{3099}"] {
            for name in names {
                assert!(found(text, name), "{text:?} finds {name:?}");
            }
        }
        for text in ["パン", "ﾊﾟﾝ"] {
            for name in ["パン.txt", "ﾊﾟﾝ.txt"] {
                assert!(found(text, name), "{text:?} finds {name:?}");
            }
        }
        assert!(!found("カイド", "ｶﾞｲﾄﾞ.txt"));
        assert!(!found("ハン", "ﾊﾟﾝ.txt"));
    }

    #[test]
    fn a_name_search_finds_letters_folded_to_two_ligatures_and_fullwidth_letters() {
        let found = |text: &str, name: &str| {
            let query = Query {
                text: text.into(),
                ..q("/home/u", None)
            };
            let re = regex::Regex::new(&format!("(?i){}", patterns(text).0)).unwrap();
            re.is_match(name) && keep(&query, &Path::new("/home/u").join(name))
        };
        for (texts, names) in [
            (
                &["strasse", "Straße", "STRASSE"][..],
                &[
                    "Straße.txt",
                    "STRAẞE.txt",
                    "Strasse.txt",
                    "Hauptstraße 5.odt",
                ][..],
            ),
            (
                &["aeble", "æble"],
                &["Æbleskiver.txt", "aeble.txt", "Ǽble.txt"],
            ),
            (&["file", "ﬁle"], &["ﬁle.txt", "File.txt", "proﬁle.txt"]),
            (
                &["readme"],
                &["ＲＥＡＤＭＥ.txt", "ｒｅａｄｍｅ", "Readme.md"],
            ),
            (&["sss", "sß", "ßs"], &["sss", "sß", "ßs", "ẞS"]),
        ] {
            for text in texts {
                for name in names {
                    assert!(found(text, name), "{text:?} finds {name:?}");
                }
            }
        }
        assert!(!found("strase", "Straße.txt"));
        assert!(!found("ss", "s.txt"));
    }

    #[test]
    fn a_name_search_finds_digits_and_marks_written_as_their_compatibility_forms() {
        let matches = |text: &str, name: &str| {
            let re = regex::Regex::new(&format!("(?i){}", patterns(text).0)).unwrap();
            re.is_match(name)
        };
        for (text, name) in [
            ("CO₂", "CO₂ report.pdf"),
            ("co2", "CO₂ report.pdf"),
            ("２０２４", "２０２４年.txt"),
            ("2024", "２０２４年.txt"),
            ("Song™", "Song™.mp3"),
            ("songtm", "Song™.mp3"),
            ("a^b", "a＾b"),
            ("a^b", "a^b"),
            ("[x]", "［x］"),
            ("[x]", "[x]"),
            ("a\\b", "a＼b"),
            ("a\\b", "a\\b"),
            ("a-b", "a－b"),
            ("a-b", "a-b"),
        ] {
            assert!(matches(text, name), "{text:?} finds {name:?}");
        }
        assert!(!matches("a^b", "ab"));
        assert!(!matches("[x]", "x"));
        assert!(!matches("a-b", "a_b"));
    }

    #[test]
    fn a_name_search_finds_accented_names_from_bare_letters_unless_it_matches_case() {
        let matches = |re: &str, name: &str| regex::Regex::new(re).unwrap().is_match(name);
        let (fd, plocate, folder) = patterns("odegaard");
        assert_eq!(fd, plocate, "one pattern reads the same in both");
        assert_eq!(folder, "^/home/u \\(1\\)/");
        assert!(matches(&fd, "Letter to Mrs. Ödegaard number 2.txt"));
        assert!(matches(&fd, "o\u{308}degaard.txt"), "a decomposed name");
        assert!(matches(&fd, "odegaard.txt"));
        assert!(!matches(&fd, "odegard.txt"));
        let (fd, ..) = patterns("ödegärd(2).TXT");
        assert!(matches(&fd, "Ødegard(2).txt"));
        assert!(!matches(&fd, "odegard2.txt"), "brackets are literal");
        let accented = Query {
            text: "odegaard".into(),
            ..q("/home/u", None)
        };
        assert!(keep(&accented, Path::new("/home/u/Ödegaard.txt")));
        let mut query = Query {
            text: "Ödegaard".into(),
            ..q("/home/u", None)
        };
        query.filter.case_sensitive = true;
        let fd = fd_argv(Path::new("fd"), &query, b"");
        assert_eq!(fd[1], "--fixed-strings");
        assert_eq!(fd[fd.len() - 2], "Ödegaard");
        assert!(!keep(&query, Path::new("/home/u/odegaard.txt")));
    }

    #[test]
    fn each_word_of_a_search_reaches_the_tools_as_its_own_pattern() {
        let words = Query {
            text: " odegaard  2 ".into(),
            ..q("/home/u", None)
        };
        let fd = fd_argv(Path::new("fd"), &words, b"");
        let end = fd.len();
        assert_eq!(fd[end - 4], format!("--and={}", word_regex("2")).as_str());
        assert_eq!(fd[end - 2], word_regex("odegaard").as_str());
        let plocate = plocate_argv(Path::new("plocate"), &words, true);
        assert_eq!(
            plocate[6..],
            [word_regex("odegaard"), word_regex("2")].map(OsString::from)
        );
        let mut exact = Query {
            text: "Mrs 2".into(),
            ..q("/home/u", None)
        };
        exact.filter.case_sensitive = true;
        let fd = fd_argv(Path::new("fd"), &exact, b"");
        assert_eq!(fd[1], "--fixed-strings");
        assert_eq!(fd[fd.len() - 4..fd.len() - 1], ["--and=2", "--", "Mrs"]);
        let plocate = plocate_argv(Path::new("plocate"), &exact, false);
        assert_eq!(
            plocate[1..],
            ["--null", "--", "/home/u/", "Mrs", "2"].map(OsString::from)
        );
        let gaard = Query {
            text: "gaard 2".into(),
            ..q("/home/u", None)
        };
        assert!(keep(
            &gaard,
            Path::new("/home/u/Letter to Mrs. Ödegaard number 2.txt")
        ));
        assert!(keep(
            &gaard,
            Path::new("/home/u/Letter to Mrs. Ödegaard number 12.txt")
        ));
        assert!(!keep(
            &gaard,
            Path::new("/home/u/Letter to Mrs. Ödegaard number 3.txt")
        ));
        let blank = Query {
            text: "   ".into(),
            ..q("/home/u", None)
        };
        assert_eq!(try_run(&blank, &AtomicBool::new(false)), Some(Vec::new()));
    }

    #[test]
    fn a_launcher_search_asks_only_plocate_s_index_with_literal_words() {
        let launcher = Query::launcher("odegaard", Path::new("/home/u"));
        let passes = plocate_passes(Path::new("plocate"), &launcher);
        let literal = [
            "plocate",
            "--null",
            "--ignore-case",
            "--",
            "/home/u/",
            "odegaard",
        ];
        assert_eq!(passes, [literal.map(OsString::from).to_vec()]);
    }

    #[test]
    fn plocate_answers_from_its_index_first_then_a_scan_adds_accented_names() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path();
        let (plain, accented) = (root.join("odegaard 1"), root.join("Ödegaard 2"));
        std::fs::write(&plain, "x").unwrap();
        std::fs::write(&accented, "x").unwrap();
        let script = format!(
            r#"case " $* " in *" --regex "*) printf '%s\0%s\0' '{}' '{}';; *) printf '%s\0' '{}';; esac"#,
            accented.display(),
            plain.display(),
            plain.display()
        );
        let engines = [Engine::Plocate(tool(root, "plocate", &script))];
        let mut query = Query {
            text: "odegaard".into(),
            ..q(&root.to_string_lossy(), None)
        };
        let run = |query: &Query| {
            let cancel = AtomicBool::new(false);
            run_engines(&engines, query, &cancel, Arc::new(|_| true), b"")
        };
        assert_eq!(
            run(&query),
            [plain.clone(), accented],
            "the index's hits first, once"
        );
        query.scan = false;
        assert_eq!(run(&query), [plain], "without a scan, the index alone");
    }

    #[test]
    fn a_scan_s_repeats_of_index_hits_leave_its_limit_to_new_names() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path();
        let (plain, accented) = (root.join("odegaard 1"), root.join("Ödegaard 2"));
        std::fs::write(&plain, "x").unwrap();
        std::fs::write(&accented, "x").unwrap();
        let script = format!(
            r#"case " $* " in *" --regex "*) printf '%s\0%s\0' '{0}' '{1}';; *) printf '%s\0' '{0}';; esac"#,
            plain.display(),
            accented.display(),
        );
        let engines = [Engine::Plocate(tool(root, "plocate", &script))];
        let query = Query {
            text: "odegaard".into(),
            limit: 2,
            ..q(&root.to_string_lossy(), None)
        };
        let found = run_engines(
            &engines,
            &query,
            &AtomicBool::new(false),
            Arc::new(|_| true),
            b"",
        );
        assert_eq!(found, [plain, accented]);
    }

    #[test]
    fn a_path_under_a_listed_name_is_hidden() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path();
        std::fs::create_dir_all(root.join("a/secret")).unwrap();
        std::fs::write(root.join(".hidden"), "b\n").unwrap();
        std::fs::write(root.join("a/.hidden"), "secret\nnote\n").unwrap();
        let mut lists = std::collections::HashMap::new();
        let mut hid = |p: &str| listed_below(root, &root.join(p), &mut lists);
        assert!(hid("b"));
        assert!(hid("b/x.txt"));
        assert!(hid("a/secret/x.txt"));
        assert!(hid("a/note"));
        assert!(!hid("a/x.txt"));
        assert!(!hid("c/b"), "a list speaks for its own folder only");
        assert_eq!(lists.len(), 3, "each folder's list is read once");
    }

    #[test]
    fn a_listed_name_is_found_when_hidden_entries_are_asked_for() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path();
        std::fs::write(root.join(".hidden"), "note-a\n").unwrap();
        let mut query = q(&root.to_string_lossy(), None);
        let lines = format!(
            "printf '%s\\0%s\\0' {} {}",
            root.join("note-a").display(),
            root.join("note-b").display()
        );
        let found = collect(sh(&lines), &query, &AtomicBool::new(false));
        assert_eq!(found, [root.join("note-b")]);
        query.filter.hidden = true;
        let found = collect(sh(&lines), &query, &AtomicBool::new(false));
        assert_eq!(found, [root.join("note-a"), root.join("note-b")]);
    }

    #[test]
    fn keep_takes_paths_under_the_root_within_depth_and_not_hidden() {
        let query = q("/home/u", Some(2));
        assert!(keep(&query, Path::new("/home/u/notes.txt")));
        assert!(keep(&query, Path::new("/home/u/Docs/notes.txt")));
        assert!(!keep(&query, Path::new("/home/u/a/b/notes.txt")), "depth 3");
        assert!(
            !keep(&query, Path::new("/home/u/.cache/notes")),
            "hidden folder"
        );
        assert!(!keep(&query, Path::new("/home/u/.notes")), "hidden file");
        assert!(!keep(&query, Path::new("/home/user2/notes")), "a sibling");
        assert!(!keep(&query, Path::new("/home/u")), "the root itself");
        assert!(
            !keep(&query, Path::new("/home/u/notes/a.txt")),
            "only the folder holds the text"
        );
        assert!(
            keep(&query, Path::new("/home/u/NOTES")),
            "case does not matter"
        );
        assert!(keep(
            &q("/home/u/.local", None),
            Path::new("/home/u/.local/note")
        ));
    }

    #[test]
    fn snap_data_in_home_is_left_out_like_a_hidden_folder() {
        let home = Query {
            home: Some("/home/u".into()),
            ..q("/home/u", None)
        };
        let chromium = Path::new("/home/u/snap/chromium/common/chromium/notes");
        assert!(!keep(&home, chromium));
        assert!(keep(&home, Path::new("/home/u/Docs/snap/notes")));
        let fd = fd_argv(Path::new("fd"), &home, b"");
        assert!(fd.windows(2).any(|w| w == ["--exclude", "/snap"]));
        let from_root = Query {
            root: "/".into(),
            ..home.clone()
        };
        assert!(!keep(&from_root, chromium));
        let fd = fd_argv(Path::new("fd"), &from_root, b"");
        assert!(fd.windows(2).any(|w| w == ["--exclude", "/home/u/snap"]));
        let hidden = Query {
            filter: Filter {
                hidden: true,
                ..Filter::default()
            },
            ..home.clone()
        };
        assert!(keep(&hidden, chromium), "hidden entries asked for");
        for root in ["/home/u/snap", "/home/u/snap/chromium"] {
            let inside = Query {
                root: root.into(),
                ..home.clone()
            };
            assert!(keep(&inside, chromium), "a search from {root}");
            let fd = fd_argv(Path::new("fd"), &inside, b"");
            assert!(!fd.iter().any(|a| a == "--exclude"), "a search from {root}");
        }
    }

    #[test]
    fn prune_paths_reads_the_quoted_list() {
        let conf = "PRUNE_BIND_MOUNTS = \"yes\"\nPRUNEPATHS = \"/afs /media /mnt /tmp\"\n";
        let p = prune_paths(conf);
        assert_eq!(p, ["/afs", "/media", "/mnt", "/tmp"].map(PathBuf::from));
        assert!(!covered(Path::new("/media/usb"), &p));
        assert!(covered(Path::new("/home/u"), &p));
        assert!(
            covered(Path::new("/mediakit"), &p),
            "a prefix of a name is not its parent"
        );
    }

    #[test]
    fn collect_reads_paths_and_filters_them() {
        let found = collect(
            sh("printf '/home/u/notes\\0/etc/notes\\0/home/u/.x/notes\\0/home/u/b/note'"),
            &q("/home/u", None),
            &AtomicBool::new(false),
        );
        // The last path has no NUL.
        assert_eq!(found, [PathBuf::from("/home/u/notes")]);
    }

    #[test]
    fn collect_drops_the_slash_fd_ends_a_folder_with() {
        let found = collect(
            sh("printf '/home/u/notes/\\0/home/u/notes.txt\\0'"),
            &q("/home/u", None),
            &AtomicBool::new(false),
        );
        let text: Vec<_> = found.iter().map(|p| p.to_str().unwrap()).collect();
        assert_eq!(text, ["/home/u/notes", "/home/u/notes.txt"]);
    }

    #[test]
    fn collect_stops_at_the_limit() {
        let mut query = q("/r", None);
        query.limit = 2;
        let found = collect(
            sh("printf '/r/note-a\\0/r/note-b\\0/r/note-c\\0'; sleep 5"),
            &query,
            &AtomicBool::new(false),
        );
        assert_eq!(found, ["/r/note-a", "/r/note-b"].map(PathBuf::from));
    }

    #[test]
    fn collect_gives_up_at_the_budget_with_what_arrived() {
        let mut query = q("/r", None);
        query.budget = Duration::from_secs(2);
        let t = Instant::now();
        let found = collect(
            sh("printf '/r/note-a\\0'; sleep 30; printf '/r/note-b\\0'"),
            &query,
            &AtomicBool::new(false),
        );
        assert_eq!(found, [PathBuf::from("/r/note-a")]);
        assert!(
            t.elapsed() < Duration::from_secs(10),
            "the tool is killed, not waited for"
        );
    }

    #[test]
    fn abandoning_a_tool_returns_at_once_and_reaps_it_later() {
        let child = sh("sleep 30").spawn().unwrap();
        let pid = child.id();
        let t = Instant::now();
        abandon(child);
        assert!(t.elapsed() < Duration::from_millis(500), "returned at once");
        let gone = (0..200).any(|_| {
            std::thread::sleep(Duration::from_millis(10));
            !Path::new(&format!("/proc/{pid}")).exists()
        });
        assert!(gone, "the tool is reaped, leaving no zombie");
    }

    #[test]
    fn collect_returns_at_once_when_cancelled() {
        let t = Instant::now();
        let found = collect(sh("sleep 5"), &q("/r", None), &AtomicBool::new(true));
        assert!(found.is_empty());
        assert!(t.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn a_missing_tool_finds_nothing() {
        let found = collect(
            Command::new("/nonexistent/search-tool"),
            &q("/r", None),
            &AtomicBool::new(false),
        );
        assert!(found.is_empty());
    }

    #[test]
    fn the_filter_asks_fd_for_case_and_hidden_entries() {
        let mut query = q("/home/u", None);
        query.filter.case_sensitive = true;
        query.filter.hidden = true;
        let v = fd_argv(Path::new("fd"), &query, b"");
        assert!(v.iter().any(|a| a == "--case-sensitive"));
        assert!(!v.iter().any(|a| a == "--ignore-case"));
        assert!(v.iter().any(|a| a == "--hidden"));
        // Empty text drops the pattern, so the folder alone lists everything.
        query.text.clear();
        let v = plocate_argv(Path::new("plocate"), &query, false);
        assert_eq!(
            v,
            ["plocate", "--null", "--", "/home/u/"].map(OsString::from)
        );
    }

    #[test]
    fn keep_follows_the_filter() {
        let mut query = q("/home/u", None);
        query.filter.hidden = true;
        assert!(keep(&query, Path::new("/home/u/.cache/notes")));
        query.filter.case_sensitive = true;
        assert!(!keep(&query, Path::new("/home/u/NOTES")));
        assert!(keep(&query, Path::new("/home/u/notes")));

        let mut root = q("/", None);
        root.filter.system = false;
        assert!(!keep(&root, Path::new("/usr/share/notes")));
        assert!(keep(&root, Path::new("/home/u/notes")));
        let mut usr = q("/usr", None);
        usr.filter.system = false;
        assert!(keep(&usr, Path::new("/usr/share/notes")));
    }

    #[test]
    fn admits_reads_the_chosen_time_and_the_size() {
        let mut f = Filter {
            time: Some((Stamp::Created, 100, 200)),
            ..Filter::default()
        };
        assert!(f.admits(false, 0, [Some(500), Some(150), None]));
        assert!(!f.admits(false, 0, [Some(150), Some(500), None]));
        assert!(
            !f.admits(false, 0, [Some(150), None, None]),
            "no birth time"
        );
        f.time = None;
        f.size = Some((0, 100 * 1024 - 1));
        assert!(f.admits(false, 4096, [None; 3]));
        assert!(!f.admits(false, 100 * 1024, [None; 3]));
        assert!(!f.admits(true, 0, [None; 3]), "a folder has no size");
    }

    #[test]
    fn collect_keeps_the_files_that_hold_the_phrase() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let root = dir.path();
        std::fs::write(root.join("note-a"), "Meeting at NOON on Friday").expect("write");
        std::fs::write(root.join("note-b"), "nothing here").expect("write");
        std::fs::create_dir(root.join("note-noon")).expect("mkdir");
        let mut query = q(&root.to_string_lossy(), None);
        query.filter.content = "noon".into();
        let script = format!(
            "printf '%s\\0%s\\0%s\\0' {} {} {}",
            root.join("note-a").display(),
            root.join("note-b").display(),
            root.join("note-noon").display()
        );
        let found = collect(sh(&script), &query, &AtomicBool::new(false));
        assert_eq!(found, [root.join("note-a")]);
        query.filter.case_sensitive = true;
        let found = collect(sh(&script), &query, &AtomicBool::new(false));
        assert!(found.is_empty(), "NOON is not noon with its case");
    }

    #[test]
    fn holds_finds_a_phrase_across_blocks_and_in_any_case() {
        let no = AtomicBool::new(false);
        let mut text = vec![b'x'; BLOCK - 3];
        text.extend_from_slice("Grüße, world".as_bytes());
        assert!(
            holds(&text[..], "GRÜßE, W", false, &no),
            "across the block's end"
        );
        assert!(holds(&text[..], "Grüße", true, &no));
        assert!(!holds(&text[..], "grüße", true, &no));
        assert!(!holds(&text[..], "worlds", false, &no));
        let mut cut = vec![b'x'; BLOCK - 1];
        cut.extend_from_slice("é".as_bytes());
        assert!(holds(&cut[..], "xé", false, &no));
    }

    #[test]
    fn a_nul_in_the_first_block_marks_a_binary() {
        let no = AtomicBool::new(false);
        let mut bin = b"ELF\0".to_vec();
        bin.extend_from_slice(b" noon");
        assert!(!holds(&bin[..], "noon", false, &no));
        let mut late = vec![b'x'; BLOCK];
        late.extend_from_slice(b"\0 noon");
        assert!(holds(&late[..], "noon", false, &no));
    }

    #[test]
    fn a_phrase_past_the_cap_is_not_found() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let path = dir.path().join("big-note");
        let f = std::fs::File::create(&path).expect("create");
        f.set_len(CONTENT_CAP).expect("grow");
        drop(f);
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .expect("open");
        std::io::Write::write_all(&mut f, b"noon").expect("write");
        // The sparse start is NULs; make the first block text.
        std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .and_then(|mut f| std::io::Write::write_all(&mut f, &vec![b'x'; BLOCK]))
            .expect("write");
        let filter = Filter {
            content: "noon".into(),
            ..Filter::default()
        };
        assert!(!keep_content(&filter, &path, &AtomicBool::new(false)));
        let filter = Filter {
            content: "xxx".into(),
            ..filter
        };
        assert!(keep_content(&filter, &path, &AtomicBool::new(false)));
    }

    #[test]
    fn a_cancelled_phrase_search_stops_reading() {
        /// Blocks of `x` with the phrase in the third; cancels on the second read.
        struct Slow<'a> {
            reads: usize,
            cancel: &'a AtomicBool,
        }
        impl Read for Slow<'_> {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                self.reads += 1;
                if self.reads == 2 {
                    self.cancel.store(true, Ordering::Relaxed);
                }
                buf.fill(b'x');
                if self.reads == 3 {
                    buf[..4].copy_from_slice(b"noon");
                }
                Ok(buf.len())
            }
        }
        let cancel = AtomicBool::new(false);
        let mut slow = Slow {
            reads: 0,
            cancel: &cancel,
        };
        assert!(!holds(&mut slow, "noon", false, &cancel));
        assert_eq!(slow.reads, 2, "nothing is read after the cancel");

        let dir = tempfile::tempdir().expect("a temp dir");
        let root = dir.path();
        std::fs::write(root.join("note-a"), "noon").expect("write");
        let mut query = q(&root.to_string_lossy(), None);
        query.filter.content = "noon".into();
        let script = format!("printf '%s\\0' {}; sleep 5", root.join("note-a").display());
        let t = Instant::now();
        let found = collect(sh(&script), &query, &AtomicBool::new(true));
        assert!(found.is_empty());
        assert!(t.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn a_phrase_search_passes_over_a_fifo() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let root = dir.path().to_path_buf();
        crate::testfs::mkfifo(&root.join("note-pipe"));
        std::fs::write(root.join("note-a"), "noon").expect("write");
        let mut query = q(&root.to_string_lossy(), None);
        query.filter.content = "noon".into();
        let script = format!(
            "printf '%s\\0%s\\0' {} {}",
            root.join("note-pipe").display(),
            root.join("note-a").display()
        );
        let found =
            crate::testfs::within(move || collect(sh(&script), &query, &AtomicBool::new(false)));
        assert_eq!(found, [root.join("note-a")]);
    }

    #[test]
    fn a_cancel_ends_a_search_whose_check_blocks() {
        let cancel = Arc::new(AtomicBool::new(false));
        let (entered, blocked) = mpsc::channel();
        let (flag_tx, flag) = mpsc::channel();
        let check = move |path: &Path, stop: &AtomicBool| {
            if path.ends_with("note-b") {
                let _ = entered.send(());
                while !stop.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                let _ = flag_tx.send(());
            }
            true
        };
        let stopper = cancel.clone();
        std::thread::spawn(move || {
            let _ = blocked.recv();
            stopper.store(true, Ordering::Release);
        });
        let found = crate::testfs::within(move || {
            collect_with(
                sh("printf '/r/note-a\\0/r/note-b\\0/r/note-c\\0'; sleep 5"),
                &q("/r", None),
                &cancel,
                check,
            )
        });
        assert_eq!(found, [PathBuf::from("/r/note-a")]);
        flag.recv_timeout(Duration::from_secs(5))
            .expect("the blocked check is told the search is over");
    }

    #[test]
    fn a_phrase_narrows_an_empty_name() {
        let mut f = Filter::default();
        assert!(!f.narrows());
        f.content = "noon".into();
        assert!(f.narrows());
    }

    #[test]
    fn collect_drops_what_the_dates_leave_out() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let old = dir.path().join("note-old");
        let new = dir.path().join("note-new");
        std::fs::write(&old, "x").expect("write");
        std::fs::write(&new, "x").expect("write");
        let when = std::time::UNIX_EPOCH + Duration::from_secs(1_000_000);
        std::fs::File::options()
            .write(true)
            .open(&old)
            .and_then(|f| f.set_modified(when))
            .expect("set the time");
        let mut query = q(&dir.path().to_string_lossy(), None);
        query.filter.time = Some((Stamp::Modified, 2_000_000, i64::MAX));
        let script = format!("printf '%s\\0%s\\0' {} {}", old.display(), new.display());
        let found = collect(sh(&script), &query, &AtomicBool::new(false));
        assert_eq!(found, [new]);

        std::fs::File::options()
            .write(true)
            .open(&old)
            .and_then(|f| f.set_modified(std::time::UNIX_EPOCH - Duration::from_secs(1_000_000)))
            .expect("set the time");
        query.filter.time = Some((Stamp::Modified, -2_000_000, -500_000));
        let found = collect(sh(&script), &query, &AtomicBool::new(false));
        assert_eq!(found, [old], "a file dated before 1970");
    }
}
