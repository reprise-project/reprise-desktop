//! Delete and Rename inside a zip, and their Undo: what a rewrite leaves out, renames or puts
//! back, checked on the listing and central directory it reads. A Delete that Undo can take back
//! first copies what it takes out into a zip of its own in its history's folder
//! ([`crate::undo::SharedUndo::kept_dir`]), by one bsdtar child that includes those entries alone,
//! and runs only once that copy holds exactly them; Undo adds the
//! copy's entries back once nothing in the zip took their place, and removes it. The history entry
//! naming a copy owns it: the copy goes when the entry leaves the history or its Undo lands, and
//! nothing else removes it but a new session's [`crate::undo::SharedUndo::forget`]. A copy no
//! entry can own, as the history took no push or its Undo can never land ([`never_back`]), is set
//! beside the zip under a name of its own ([`set_out`]). The copies of one history take at most
//! [`COPIES_MOST`] together. A forget at a new session start may still remove a copy an Undo
//! took but has not yet locked, which only an Undo of the session before loses.

use super::{Entries, Listed, MOST_ROOT_BYTES, MOST_ROOTS, fingerprint, listed, plain};
use crate::archive::{self, Entry, Kind, Stored};
use crate::flock::Locked;
use reprisekit::tr;
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

/// The most bytes of files a Delete that Undo can take back copies out first.
pub const KEPT_MOST: u64 = 256 << 20;

/// What a Delete's copy file is named after: `.<KEPT_NAME>.<16 hex digits>.zip`.
const KEPT_NAME: &str = "deleted";

/// Whether `name` is a Delete's copy file's, as [`KeptFile::new`] names one.
pub(crate) fn is_copy_name(name: &std::ffi::OsStr) -> bool {
    (name.to_str())
        .and_then(|n| n.strip_prefix(&format!(".{KEPT_NAME}.")))
        .and_then(|n| n.strip_suffix(".zip"))
        .is_some_and(|tag| tag.len() == 16 && tag.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Why a Delete inside a zip cannot be undone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoUndo {
    /// More than [`MOST_ROOTS`] items, or [`MOST_ROOT_BYTES`] of their paths.
    Many,
    /// Files of more than [`KEPT_MOST`] bytes.
    Large,
    /// Its copy could not be made, for the reason given.
    Unkept(String),
}

impl NoUndo {
    /// The sentence leading a Delete's Confirm box.
    pub fn why(&self) -> String {
        let (why, reason) = match self {
            NoUndo::Many => ("many", ""),
            NoUndo::Large => ("large", ""),
            NoUndo::Unkept(reason) => ("copy", reason.as_str()),
        };
        tr!(
            "delete-zip-no-undo",
            why = why,
            reason = reason,
            most = MOST_ROOTS,
            size = crate::props::short_size_floor(KEPT_MOST)
        )
    }
}

/// Whether a Delete of `roots` from the zip listed as `entries` can be undone, as its job decides
/// on the listing it reads.
pub fn delete_undo(entries: &[Entry], roots: &[PathBuf]) -> Result<(), NoUndo> {
    let bytes: usize = roots.iter().map(|r| r.as_os_str().len()).sum();
    if roots.len() > MOST_ROOTS || bytes > MOST_ROOT_BYTES {
        return Err(NoUndo::Many);
    }
    let size = (entries.iter())
        .filter(|e| e.kind == Kind::File && roots.iter().any(|r| e.path.starts_with(r)))
        .map(|e| e.size)
        .fold(0u64, u64::saturating_add);
    match size > KEPT_MOST {
        true => Err(NoUndo::Large),
        false => Ok(()),
    }
}

/// What a Delete took out of a zip, for its Undo: the entries at or below `entries.roots`, as
/// their [`fingerprint`] says, kept in the zip `copy`. `zip` is the device and inode the Delete
/// left at the zip's path, and Undo's only target: a later write of that file known to the history
/// moves it on to the file the write left ([`crate::undo::UndoStack::explain`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Kept {
    pub entries: Entries,
    pub copy: PathBuf,
    pub zip: crate::undo::ZipFile,
}

/// What a rewrite does besides adding and keeping entries.
#[derive(Default)]
pub(super) struct Edit {
    /// What it leaves out, with everything below each.
    pub out: Vec<PathBuf>,
    /// The entries at or below `out`, by their paths in the zip.
    pub taking: HashSet<PathBuf>,
    /// A Delete's: the fingerprint of what it leaves out.
    pub taken: Option<Entries>,
    /// A Rename's: the entry's path, its new one, and each entry at or below it as
    /// [`relative`] reads it before.
    pub renaming: Option<(PathBuf, PathBuf, Vec<Relative>)>,
    /// An Undo of a Delete's: the copy whose entries go back, as listed, held under a shared lock
    /// so no [`crate::undo::SharedUndo::forget`] removes it meanwhile.
    pub back: Option<(PathBuf, Vec<Listed>, Locked)>,
}

impl Edit {
    /// `e` as the rewritten zip lists it.
    pub fn moved(&self, e: Listed) -> Listed {
        match &self.renaming {
            Some((from, to, _)) => match e.0.strip_prefix(from) {
                Ok(rest) if rest.as_os_str().is_empty() => (to.clone(), e.1, e.2),
                Ok(rest) => (to.join(rest), e.1, e.2),
                Err(_) => e,
            },
            None => e,
        }
    }

    /// The `-s` rules the stage reading the zip takes.
    pub fn rules(&self) -> Result<Vec<OsString>, String> {
        match &self.renaming {
            Some((from, to, _)) => rename_rules(from, to),
            None => Ok(Vec::new()),
        }
    }
}

/// `roots`, each a plain path in the zip, with any inside another left out, sorted.
fn top(roots: &[PathBuf]) -> Result<Vec<PathBuf>, String> {
    if roots.is_empty() || !roots.iter().all(|r| plain(r)) {
        return Err(tr!("archive-unread"));
    }
    let all: HashSet<&Path> = roots.iter().map(PathBuf::as_path).collect();
    let mut top: Vec<PathBuf> = (roots.iter())
        .filter(|r| !r.ancestors().skip(1).any(|a| all.contains(a)))
        .cloned()
        .collect();
    top.sort();
    top.dedup();
    Ok(top)
}

fn name_of(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

/// Refuses `roots` unless each is an entry, or a folder above one, of `held`, and none is or
/// holds an entry the listing leaves out.
fn present(
    roots: &[PathBuf],
    held: &HashMap<&Path, Kind>,
    left_out: &HashSet<PathBuf>,
) -> Result<(), String> {
    let linked: HashSet<&Path> = left_out.iter().flat_map(|p| p.ancestors()).collect();
    for root in roots {
        if !held.contains_key(root.as_path()) {
            return Err(tr!("archive-gone", name = name_of(root)));
        }
        if linked.contains(root.as_path()) {
            return Err(tr!("archive-entry-links", name = name_of(root)));
        }
    }
    Ok(())
}

/// A Delete of `roots` from `zip`, listed as `old` (`held` by path) and `left_out`: everything
/// at or below them by the listing and the central directory, fingerprinted for Undo when the
/// central directory reads.
pub(super) fn deleting(
    zip: &Path,
    roots: &[PathBuf],
    (old, held): (&[Entry], &HashMap<&Path, Kind>),
    left_out: &HashSet<PathBuf>,
) -> Result<Edit, String> {
    let roots = top(roots)?;
    present(&roots, held, left_out)?;
    let picked: HashSet<&Path> = roots.iter().map(PathBuf::as_path).collect();
    let mut taking: HashSet<PathBuf> = (old.iter())
        .filter(|e| e.path.ancestors().any(|a| picked.contains(a)))
        .map(|e| e.path.clone())
        .collect();
    let out = roots.clone();
    let taken = archive::zip_stored(zip).map(|stored| {
        let (under, digest) = fingerprint(&stored, &roots);
        taking.extend(under.iter().map(|p| p.to_path_buf()));
        Entries {
            count: under.len() as u64,
            digest,
            roots,
        }
    });
    Ok(Edit {
        out,
        taking,
        taken,
        ..Edit::default()
    })
}

/// An entry by its path below the root it was fingerprinted under, kind, CRC-32 and size.
pub(super) type Relative = (PathBuf, bool, u32, u64);

/// The entries of `held` at or below `root`, by their paths below it, sorted.
pub(super) fn relative(held: &[Stored], root: &Path) -> Vec<Relative> {
    let mut out: Vec<Relative> = (held.iter())
        .filter_map(|h| {
            let rest = h.path.strip_prefix(root).ok()?;
            Some((rest.to_path_buf(), h.folder, h.crc, h.size))
        })
        .collect();
    out.sort();
    out
}

/// A Rename of the entry `from` of `zip` to `to`, refused when `to` is taken or `from` is or
/// holds a link. With `now` (Undo's) it is refused unless the entries at `from` are what `now`
/// fingerprints.
pub(super) fn renaming(
    zip: &Path,
    (from, to, now): (&Path, &Path, Option<&Entries>),
    held: &HashMap<&Path, Kind>,
    left_out: &HashSet<PathBuf>,
) -> Result<Edit, String> {
    if !plain(from) || !plain(to) || from.parent() != to.parent() || from == to {
        return Err(tr!("archive-unread"));
    }
    let stored = archive::zip_stored(zip).ok_or_else(|| tr!("archive-unread"))?;
    if let Some(now) = now {
        let (under, digest) = fingerprint(&stored, &now.roots);
        if (under.len() as u64, digest) != (now.count, now.digest) || now.roots != [from] {
            return Err(tr!("archive-undo-renamed", name = name_of(from)));
        }
    }
    present(&[from.to_path_buf()], held, left_out)?;
    if held.contains_key(to) || left_out.contains(to) {
        return Err(tr!("archive-rename-taken", name = name_of(to)));
    }
    let before = relative(&stored, from);
    Ok(Edit {
        renaming: Some((from.to_path_buf(), to.to_path_buf(), before)),
        ..Edit::default()
    })
}

/// An Undo of the Delete that left `kept`, on the zip `zip` (by device and inode) listed as
/// `old`: refused when another file took the zip's place, when its copy no longer holds exactly
/// what the Delete took out, or when anything in the zip took the place of a root, at it, below
/// it, or as a file or link on the way to it.
pub(super) fn putting_back(
    (kept, zip): (&Kept, crate::undo::ZipFile),
    held: &HashMap<&Path, Kind>,
    left_out: &HashSet<PathBuf>,
    m: &crate::progress::Meter,
) -> Result<Edit, String> {
    use std::os::unix::fs::OpenOptionsExt;
    let roots = &kept.entries.roots;
    let first = roots.first().map(|r| name_of(r)).unwrap_or_default();
    if kept.zip != zip {
        return Err(tr!("archive-undo-other-zip", name = &*first));
    }
    let changed = || tr!("archive-undo-copy-changed", name = &*first);
    if !kept.copy.is_absolute() || !kept.copy.file_name().is_some_and(is_copy_name) {
        return Err(changed());
    }
    let lock = (std::fs::OpenOptions::new().read(true))
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(&kept.copy)
        .map_err(|_| changed())?;
    if !lock.metadata().is_ok_and(|m| m.is_file()) {
        return Err(changed());
    }
    let Ok(lock) = Locked::try_or_unheld(lock, libc::LOCK_SH) else {
        return Err(changed());
    };
    if !archive::zip_stored(&kept.copy).is_some_and(|s| holds(&s, &kept.entries)) {
        return Err(changed());
    }
    for root in roots {
        let taken = held.contains_key(root.as_path())
            || left_out.iter().any(|p| p.starts_with(root))
            || (root.ancestors().skip(1))
                .any(|a| held.get(a) == Some(&Kind::File) || left_out.contains(a));
        if taken {
            return Err(tr!("archive-undo-taken", name = name_of(root)));
        }
    }
    let mut out_of_copy = 0;
    let (listing, count) = archive::list_counting(&kept.copy, None, m, &mut |_| out_of_copy += 1)?;
    if out_of_copy > 0 || listing.len() as u64 != count || count != kept.entries.count {
        return Err(changed());
    }
    Ok(Edit {
        back: Some((
            kept.copy.clone(),
            listing.iter().map(listed).collect(),
            lock,
        )),
        ..Edit::default()
    })
}

/// Whether a zip whose central directory reads `stored` holds exactly the entries `taken`
/// fingerprints.
fn holds(stored: &[Stored], taken: &Entries) -> bool {
    let (under, digest) = fingerprint(stored, &taken.roots);
    under.len() == stored.len() && (under.len() as u64, digest) == (taken.count, taken.digest)
}

/// Whether no Undo of the Delete that left `kept` in `zip` can ever land: the zip is gone or
/// another file than the one the Delete left, or the copy no longer holds what it took out. A
/// zip missing with its folder, or from a folder now on another device (a drive unplugged or a
/// share unmounted), may come back.
pub(crate) fn never_back(zip: &Path, kept: &Kept) -> bool {
    use std::os::unix::fs::MetadataExt;
    let zip_gone = match std::fs::symlink_metadata(zip) {
        Ok(m) => !m.is_file() || kept.zip != crate::undo::ZipFile::of(&m),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (zip.parent())
            .and_then(|d| std::fs::metadata(d).ok())
            .is_some_and(|d| d.dev() == kept.zip.dev),
        Err(_) => false,
    };
    zip_gone || !archive::zip_stored(&kept.copy).is_some_and(|s| holds(&s, &kept.entries))
}

/// Moves a Delete's copy `copy` out of its history's folder into the folder of `zip`, under the
/// first free name numbered from `<zip's name> deleted items.zip`: its new path.
pub(crate) fn set_out(copy: &Path, zip: &Path) -> std::io::Result<PathBuf> {
    let dir = match zip.parent() {
        Some(d) if !d.as_os_str().is_empty() => d,
        _ => Path::new("."),
    };
    let mut name = zip.file_stem().unwrap_or_default().to_owned();
    name.push(" deleted items.zip");
    for free in crate::names::numbered(&name, crate::names::paren).take(1000) {
        let to = dir.join(free);
        if to.symlink_metadata().is_ok() {
            continue;
        }
        match crate::trash::move_to_free(copy, &to) {
            Ok(()) => return Ok(to),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(std::io::ErrorKind::AlreadyExists.into())
}

/// The most bytes the copies in one history's folder may take together; a Delete past it cannot
/// be undone.
pub const COPIES_MOST: u64 = 2 << 30;

/// The bytes the copies in `dir` take.
pub(super) fn copies_size(dir: &Path) -> u64 {
    let Ok(kids) = std::fs::read_dir(dir) else {
        return 0;
    };
    (kids.flatten())
        .filter(|k| is_copy_name(&k.file_name()))
        .filter_map(|k| k.metadata().ok())
        .map(|m| m.len())
        .fold(0u64, u64::saturating_add)
}

/// `name` as a basic regular expression matching itself: `\`, `.`, `[`, `*`, `^` and `$`
/// escaped.
fn regex(name: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(2 * name.len());
    for &b in name {
        if matches!(b, b'\\' | b'.' | b'[' | b'*' | b'^' | b'$') {
            out.push(b'\\');
        }
        out.push(b);
    }
    out
}

/// `name` as bsdtar's `-s` writes it in place of a match: `\` and `~` (the match) escaped.
fn replacement(name: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(2 * name.len());
    for &b in name {
        if matches!(b, b'\\' | b'~') {
            out.push(b'\\');
        }
        out.push(b);
    }
    out
}

/// The `-s` rule writing `with` in place of what `pattern` matches in an entry's name, leaving
/// link targets alone, between a delimiter that neither holds; None when every one does.
fn rule(pattern: &[u8], with: &[u8]) -> Option<OsString> {
    let free = |d: &u8| !pattern.contains(d) && !with.contains(d);
    let d = (b"|,#!%:;=@".iter().copied()).chain(1..b' ').find(free)?;
    let rule = [&[d], pattern, &[d], with, &[d], b"SH"].concat();
    Some(OsString::from_vec(rule))
}

/// `-s` and each rule, for bsdtar's argument list.
fn rules(rules: Option<Vec<OsString>>) -> Result<Vec<OsString>, String> {
    let rules = rules.ok_or_else(|| tr!("archive-unread"))?;
    Ok(rules
        .into_iter()
        .flat_map(|r| [OsString::from("-s"), r])
        .collect())
}

/// What a rule's pattern starts with: the `./` run libarchive leaves on a raw name and
/// [`archive::clean`] takes off, as the group `\1`.
const DOTS: &[u8] = b"^\\(\\(\\./\\)*\\)";

/// Rules renaming the entry `from` and everything below it to `to`, each name keeping its leading
/// `./` run. bsdtar tries each rule once, in order, on what is left of a name after the match
/// before, so a name the first rule matched whole is left empty for the second.
fn rename_rules(from: &Path, to: &Path) -> Result<Vec<OsString>, String> {
    rename_rules_for(from, to, drops_escapes())
}

/// [`rename_rules`] for a bsdtar that `drops` escapes ([`drops_escapes`]).
fn rename_rules_for(from: &Path, to: &Path, drops: bool) -> Result<Vec<OsString>, String> {
    let (from, to) = (from.as_os_str().as_bytes(), to.as_os_str().as_bytes());
    let whole = [DOTS, &regex(from)[..], b"$"].concat();
    let below = [DOTS, &regex(from)[..], b"/"].concat();
    let to = [b"\\1", &replacement(to)[..]].concat();
    let below_to = [&to[..], b"/"].concat();
    let (to, below_to) = (spelled(&to, drops), spelled(&below_to, drops));
    rules(
        [rule(&whole, &to), rule(&below, &below_to)]
            .into_iter()
            .collect(),
    )
}

/// The rule putting `under` in place of the folder `from` and the number below it that a name
/// starts with. `from` holds no character of a regular expression.
pub(super) fn put_under(from: &str, under: &Path) -> Result<Vec<OsString>, String> {
    let mut to = replacement(under.as_os_str().as_bytes());
    if !to.is_empty() {
        to.push(b'/');
    }
    let to = spelled(&to, to.contains(&b'\\') && drops_escapes());
    let from = format!("^{from}/[0-9]*/");
    rules(rule(from.as_bytes(), &to).map(|r| vec![r]))
}

/// The replacement `with` as a bsdtar that `drops` escapes reads it back: each `\` doubled.
fn spelled(with: &[u8], drops: bool) -> Vec<u8> {
    match drops {
        true => with
            .iter()
            .flat_map(|&b| [b].repeat(1 + usize::from(b == b'\\')))
            .collect(),
        false => with.to_vec(),
    }
}

/// Whether this bsdtar reads an `-s` replacement dropping the `\` of each escape, so `\1` or
/// `\~` lose their meaning (libarchive 3.8.10 alone): asked once, of a name it writes nowhere.
fn drops_escapes() -> bool {
    static DROPS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *DROPS.get_or_init(|| {
        let probe = || -> Option<bool> {
            let dir = archive::Scratch::new(&archive::Store::Cache).ok()?;
            std::fs::write(dir.path().join("x"), b"").ok()?;
            let out = std::process::Command::new("bsdtar")
                .args(["-c", "-n", "-v", "-f", "/dev/null", "-s", ",^x$,\\~,", "-C"])
                .arg(dir.path())
                .arg("x")
                .stdin(std::process::Stdio::null())
                .output()
                .ok()?;
            let err = String::from_utf8_lossy(&out.stderr);
            match err.lines().find_map(|l| l.strip_prefix("a "))? {
                "~" => Some(false),
                "x" => Some(true),
                _ => None,
            }
        };
        probe().unwrap_or(false)
    })
}

/// A Delete's copy until a history entry owns it: removed when dropped unless [`KeptFile::keep`]
/// was called, and held locked meanwhile so no [`crate::undo::SharedUndo::forget`] takes it.
#[derive(Debug)]
pub(crate) struct KeptFile {
    pub path: PathBuf,
    file: Option<Locked>,
}

impl KeptFile {
    /// A new, locked, empty copy file in `dir`, made private first.
    pub fn new(dir: &Path) -> std::io::Result<(KeptFile, std::fs::File)> {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        (std::fs::DirBuilder::new().recursive(true).mode(0o700)).create(dir)?;
        let mode = std::fs::Permissions::from_mode(0o600);
        let (file, path) = crate::ops::create_temp_ending(&dir.join(KEPT_NAME), Some(mode), "zip")?;
        let file = match Locked::try_or_unheld(file, libc::LOCK_EX) {
            Ok(file) => file,
            Err(e) => {
                let _ = std::fs::remove_file(&path);
                return Err(e);
            }
        };
        let out = file.try_clone();
        let kept = KeptFile {
            path,
            file: Some(file),
        };
        Ok((kept, out?))
    }

    /// Lets the copy stay, for the history entry that names it now.
    pub fn keep(mut self) {
        self.file = None;
    }
}

impl Drop for KeptFile {
    fn drop(&mut self) {
        if self.file.is_some()
            && let Err(e) = std::fs::remove_file(&self.path)
        {
            log::warn!("reprisefs: cannot remove {}: {e}", self.path.display());
        }
    }
}

/// The argument list of the child copying the entries at or below `roots` out of the zip on its
/// stdin into a zip on its stdout. A pattern bsdtar includes by starts at the entry's name, past
/// its leading `./` run, and takes what is below it too.
pub(super) fn keep_argv(roots: &[PathBuf]) -> Vec<OsString> {
    let os = |s: &str| OsString::from(s);
    let mut argv: Vec<OsString> = ["bsdtar", "-c", "-v", "-f", "/proc/self/fd/1", "--format"]
        .map(os)
        .into();
    argv.push(os("zip"));
    for root in roots {
        let below = archive::escaped(root.as_os_str().as_bytes());
        argv.extend([os("--include"), OsString::from_vec(below)]);
    }
    argv.push(os("@/proc/self/fd/0"));
    argv
}

/// Whether the copy `copy` holds exactly the entries `taken` fingerprints and the listing
/// `expected` names.
pub(super) fn kept_whole(
    copy: &Path,
    taken: &Entries,
    expected: &[Listed],
    m: &crate::progress::Meter,
) -> bool {
    let Some(stored) = archive::zip_stored(copy) else {
        return false;
    };
    let (under, digest) = fingerprint(&stored, &taken.roots);
    if under.len() != stored.len() || (under.len() as u64, digest) != (taken.count, taken.digest) {
        return false;
    }
    let Ok(listing) = archive::list_keyed(copy, None, m) else {
        return false;
    };
    let mut got: Vec<Listed> = listing.iter().map(listed).collect();
    let mut expected = expected.to_vec();
    got.sort();
    expected.sort();
    got == expected
}

/// Whether a Rename of `from` to `to` that read `before` there kept each entry's bytes, CRC and
/// size (`stored`, the rewritten zip's) and mode (`old` listed before, `got` after).
pub(super) fn renamed_whole(
    stored: &[Stored],
    (to, before): (&Path, &[Relative]),
    (from, old, got): (&Path, &[Entry], &[Entry]),
) -> bool {
    if relative(stored, to) != before {
        return false;
    }
    let modes: HashMap<PathBuf, u32> = (got.iter())
        .filter_map(|e| Some((e.path.strip_prefix(to).ok()?.to_path_buf(), e.mode)))
        .collect();
    (old.iter())
        .filter_map(|e| Some((e.path.strip_prefix(from).ok()?, e.mode)))
        .all(|(rest, mode)| modes.get(rest) == Some(&mode))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The replacement a bsdtar that drops escapes keeps of `with`: each `\` gone, the byte after
    /// it kept.
    fn read_dropping(with: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut bytes = with.iter();
        while let Some(&b) = bytes.next() {
            match b {
                b'\\' => out.extend(bytes.next()),
                b => out.push(b),
            }
        }
        out
    }

    /// `rule`'s pattern and replacement.
    fn parts(rule: &OsString) -> (Vec<u8>, Vec<u8>) {
        let bytes = rule.as_bytes();
        let d = bytes[0];
        let mut parts = bytes[1..].split(|&b| b == d);
        let pattern = parts.next().expect("a pattern").to_vec();
        (pattern, parts.next().expect("a replacement").to_vec())
    }

    #[test]
    fn a_rename_rule_reads_back_the_same_on_a_bsdtar_that_drops_escapes() {
        let (from, to) = (Path::new("d/x"), Path::new("d/a\\b~c"));
        let kept = rename_rules_for(from, to, false).expect("rules");
        let dropped = rename_rules_for(from, to, true).expect("rules");
        assert_eq!(kept.len(), dropped.len());
        for (k, d) in kept.iter().zip(&dropped) {
            if k == "-s" {
                assert_eq!(d, "-s");
                continue;
            }
            let ((kp, kr), (dp, dr)) = (parts(k), parts(d));
            assert_eq!(kp, dp, "the pattern is the same");
            assert_eq!(read_dropping(&dr), kr, "{d:?} reads back as {k:?}");
        }
        assert!(parts(&kept[1]).1.starts_with(b"\\1d/a\\\\b\\~c"));
    }
}
