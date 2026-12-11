//! GNOME's per-file metadata (`gio set FILE metadata::KEY VALUE`), read from gvfsd-metadata's
//! database in `$XDG_DATA_HOME/gvfs-metadata`: one tree file per mount, plus the journal of writes
//! not yet folded into it. Files under `$HOME` live in the `home` tree, files on a drive udev
//! names in its `uuid-...` or `label-...` tree, the rest in `root`. Numbers in both files are
//! big-endian. Writes go through gvfsd-metadata on the session bus, which owns the files.
//! Lookups run on a [`Worker`] for [`WAIT`], since the database lies under home; past it a
//! lookup finds nothing, and its folder is handed to the [`Changes`] once the read lands.

use crate::places::mount_points;
use reprisebus::mutex::lock;
use reprisexdg::worker::{WAIT, Worker};
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

const TREE_MAGIC: &[u8] = b"\xda\x1ameta";
const JOURNAL_MAGIC: &[u8] = b"\xda\x1ajour";
/// Header: magic, major, minor, rotated, random_tag, root, attributes, time_t_base (u64).
const TREE_HEADER: usize = 32;
/// Header: magic, major, minor, random_tag, file_size, num_entries.
const JOURNAL_HEADER: usize = 20;
/// The key of a data entry whose value is a string list.
const KEY_IS_LIST: u32 = 1 << 31;
const FILE_MAX: u64 = 64 * 1024 * 1024;
/// How long a read of the database answers lookups, so a listing reads it once.
const FRESH: Duration = Duration::from_secs(1);

/// Folder `dir`'s icon and picture, from one lookup. The icon is as Nautilus sets it:
/// `metadata::custom-icon` (a `file://` URI) as a path, else `metadata::custom-icon-name` as a
/// theme icon name. The picture is [`PICTURE_KEY`]'s URI as a path.
pub fn look(dir: &Path) -> (Option<String>, Option<PathBuf>) {
    let at = dir.to_path_buf();
    asked(dir, move || with_places(|p| look_in(&at, p))).unwrap_or_default()
}

pub(crate) const ICON_KEYS: [&str; 2] = ["custom-icon", "custom-icon-name"];

/// The key of a folder's picture (`metadata::reprise-folder-picture`), a `file://` URI as
/// custom-icon is; [`crate::meta::folder_picture`] reads it where the folder's `.directory` has none.
pub const PICTURE_KEY: &str = "reprise-folder-picture";

/// Clears `keys` of `dir` through gvfsd-metadata. Nothing is asked of the bus when none is set.
pub fn unset(dir: &Path, keys: &[&'static str]) -> zbus::Result<()> {
    let (at, asked_keys) = (dir.to_path_buf(), keys.to_vec());
    let found = looked_up(dir, move || {
        with_places(|p| set_keys_in(&at, &asked_keys, p)).flatten()
    });
    let Some(found) = found else {
        return Err(zbus::Error::Failure(
            "the gvfs metadata database did not answer".into(),
        ));
    };
    let Some((tree, path, set)) = found else {
        return Ok(());
    };
    // An unset is a byte 0, as GIO sends `gio set -t unset`; both paths are NUL-terminated.
    let data: HashMap<&str, zbus::Variant> = (set.into_iter())
        .map(|k| (k, zbus::Variant::U8(0)))
        .collect();
    let mut tree_bytes = tree.as_os_str().as_bytes().to_vec();
    tree_bytes.push(0);
    let mut path_bytes = path;
    path_bytes.push(0);
    reprisebus::wait(reprisebus::session()?.call_method(
        Some(METADATA),
        METADATA_PATH,
        Some(METADATA),
        "Set",
        &(tree_bytes, path_bytes, data),
    ))?;
    forget(&tree);
    Ok(())
}

static READS: LazyLock<Worker> = LazyLock::new(|| Worker::new("gvfs metadata"));

/// Folders whose lookup missed its wait, handed to the [`Changes`] once a read lands.
static MISSED: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

/// The most folders [`MISSED`] holds: one browsing a big tree through the outage drops the rest.
const MISSED_MAX: usize = 1024;

/// `look`, a lookup of `dir`, on [`READS`]; None past [`WAIT`].
fn asked<T: Send + 'static>(
    dir: &Path,
    look: impl FnOnce() -> Option<T> + Send + 'static,
) -> Option<T> {
    looked_up(dir, look).flatten()
}

/// [`asked`] that tells a lookup past [`WAIT`] (None) from one that found nothing.
fn looked_up<T: Send + 'static>(
    dir: &Path,
    look: impl FnOnce() -> Option<T> + Send + 'static,
) -> Option<Option<T>> {
    // Noted before the ask, so a read that lands as the wait runs out still hands `dir` back.
    let noted = {
        let mut missed = lock(&MISSED);
        missed.len() < MISSED_MAX && missed.insert(dir.to_path_buf())
    };
    // One place behind a stuck read: any lookup's hand-off returns every missed folder.
    let found = READS.ask_or_leave("lookup", WAIT, look, |_| flush_missed());
    if found.is_some() && noted {
        lock(&MISSED).remove(dir);
    }
    found
}

/// Hands the folders in [`MISSED`] to the [`Changes`].
fn flush_missed() {
    let files = std::mem::take(&mut *lock(&MISSED));
    changed(files);
}

/// Hands `files` to every live [`Changes`].
fn changed(files: BTreeSet<PathBuf>) {
    if files.is_empty() {
        return;
    }
    let live: Vec<Arc<Listener>> = (lock(&LISTENERS))
        .iter()
        .filter_map(std::sync::Weak::upgrade)
        .collect();
    for l in live {
        lock(&l.changed).extend(files.iter().cloned());
        (l.wake)();
    }
}

const METADATA: &str = "org.gtk.vfs.Metadata";
const METADATA_PATH: &str = "/org/gtk/vfs/metadata";

fn db_dir() -> Option<PathBuf> {
    Some(reprisexdg::data_home()?.join("gvfs-metadata"))
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

/// The tree name of device `dev`, for a drive udev names, and its mount points; see
/// [`drive_tree`].
type DriveTree<'a> = &'a dyn Fn(u64) -> Option<(String, Vec<PathBuf>)>;

/// What [`tree_of`] files a path by: the database folder and whether it is there, home's
/// canonical folder and device, and each device's drive tree, asked of `drive` once.
struct Places<'d> {
    db_dir: PathBuf,
    has_db: bool,
    home: Option<(PathBuf, u64)>,
    drive: DriveTree<'d>,
    drives: HashMap<u64, Option<(String, Vec<PathBuf>)>>,
}

impl<'d> Places<'d> {
    /// `home` is the home tree's folder.
    fn new(db_dir: PathBuf, home: Option<&Path>, drive: DriveTree<'d>) -> Places<'d> {
        let home = (home.and_then(|h| std::fs::canonicalize(h).ok())).and_then(|h| {
            let dev = std::fs::metadata(&h).ok()?.dev();
            Some((h, dev))
        });
        Places {
            has_db: db_dir.is_dir(),
            db_dir,
            home,
            drive,
            drives: HashMap::new(),
        }
    }
}

thread_local! {
    /// The [`READS`] thread's [`Places`], made again once [`FRESH`] has passed.
    static PLACES: RefCell<Option<(Instant, Places<'static>)>> = const { RefCell::new(None) };
}

/// `f` with the [`Places`] of the database under the data home; None without a data home.
fn with_places<T>(f: impl FnOnce(&mut Places<'static>) -> T) -> Option<T> {
    let db_dir = db_dir()?;
    let home = home();
    Some(
        PLACES.with_borrow_mut(|cached| places_in(cached, db_dir, home.as_deref(), &drive_tree, f)),
    )
}

/// `f` with `cached`'s [`Places`], made again once [`FRESH`] has passed or `db_dir` moved. A
/// missing database is looked for again on every call, so one made within the second is read.
fn places_in<'d, T>(
    cached: &mut Option<(Instant, Places<'d>)>,
    db_dir: PathBuf,
    home: Option<&Path>,
    drive: DriveTree<'d>,
    f: impl FnOnce(&mut Places<'d>) -> T,
) -> T {
    match cached {
        Some((at, p)) if at.elapsed() < FRESH && p.db_dir == db_dir => {
            p.has_db = p.has_db || p.db_dir.is_dir();
        }
        _ => *cached = Some((Instant::now(), Places::new(db_dir, home, drive))),
    }
    let (_, places) = cached.as_mut().expect("set above");
    f(places)
}

/// [`look`] of `dir` in the database `places` files it in.
fn look_in(dir: &Path, places: &mut Places) -> (Option<String>, Option<PathBuf>) {
    let mut found = || {
        let (tree, path) = tree_of(dir, places)?;
        let db = load(&tree)?;
        let db = Db::parse(&db.0, db.1.as_deref())?;
        let icon = match db.lookup(&path, ICON_KEYS[0]) {
            Some(uri) => file_path(&uri),
            None => (db.lookup(&path, ICON_KEYS[1])).filter(|n| !n.is_empty()),
        };
        let picture = db.lookup(&path, PICTURE_KEY);
        Some((
            icon,
            picture.as_deref().and_then(file_path).map(PathBuf::from),
        ))
    };
    found().unwrap_or_default()
}

/// The tree and path of `dir` in the database `places` files it in, and which of `keys` it sets;
/// `None` when it sets none.
fn set_keys_in<'k>(
    dir: &Path,
    keys: &[&'k str],
    places: &mut Places,
) -> Option<(PathBuf, Vec<u8>, Vec<&'k str>)> {
    let (tree, path) = tree_of(dir, places)?;
    let db = load(&tree)?;
    let db = Db::parse(&db.0, db.1.as_deref())?;
    let set: Vec<&str> = (keys.iter().copied())
        .filter(|k| db.lookup(&path, k).is_some())
        .collect();
    (!set.is_empty()).then_some((tree, path, set))
}

/// A process-wide ear for gvfsd-metadata's changes: [`Changes::take`] gives the files whose
/// metadata changed since the last take. The first one starts a thread on the session bus that
/// lives as long as the process; dropping a `Changes` stops its calls.
pub struct Changes(Arc<Listener>);

struct Listener {
    changed: Mutex<BTreeSet<PathBuf>>,
    wake: Box<dyn Fn() + Send + Sync>,
}

static LISTENERS: Mutex<Vec<std::sync::Weak<Listener>>> = Mutex::new(Vec::new());

impl Changes {
    /// `wake` runs on the bus thread, so it only wakes the host's loop.
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Changes {
        static STARTED: std::sync::Once = std::sync::Once::new();
        let l = Arc::new(Listener {
            changed: Mutex::default(),
            wake: Box::new(wake),
        });
        let mut all = lock(&LISTENERS);
        all.retain(|w| w.strong_count() > 0);
        all.push(Arc::downgrade(&l));
        drop(all);
        STARTED.call_once(|| {
            let spawned = std::thread::Builder::new()
                .name("gvfs-metadata".into())
                .spawn(|| {
                    if let Err(e) = listen() {
                        log::info!("gvfs metadata changes: {e}");
                    }
                });
            if let Err(e) = spawned {
                log::warn!("gvfs metadata changes: {e}");
            }
        });
        Changes(l)
    }

    pub fn take(&self) -> BTreeSet<PathBuf> {
        std::mem::take(&mut lock(&self.0.changed))
    }
}

/// Hands each `AttributeChanged` gvfsd-metadata sends to the [`Changes`].
fn listen() -> zbus::Result<()> {
    let conn = reprisebus::session()?;
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface(METADATA)
        .member("AttributeChanged")
        .build()?;
    let signals = reprisebus::wait(zbus::MessageStream::for_match_rule(rule, &conn, None))?;
    for m in reprisebus::blocking_iter(signals) {
        let Ok((tree, path)) = m?.body().deserialize::<(String, String)>() else {
            continue;
        };
        let tree = PathBuf::from(tree);
        forget(&tree);
        let Some(file) = file_of(&tree, &path, home().as_deref(), &drive_mount) else {
            continue;
        };
        changed(BTreeSet::from([file]));
    }
    Ok(())
}

/// The file `path` names in tree file `tree`; `mount` finds the mount point of a drive tree
/// (`uuid-...`, `label-...`).
fn file_of(
    tree: &Path,
    path: &str,
    home: Option<&Path>,
    mount: &dyn Fn(&str) -> Option<PathBuf>,
) -> Option<PathBuf> {
    let rel = path.trim_start_matches('/');
    match tree.file_name()?.to_str()? {
        "home" => Some(home?.join(rel)),
        "root" => Some(Path::new("/").join(rel)),
        name => Some(mount(name)?.join(rel)),
    }
}

/// The path a `file://` URI names, when it is UTF-8.
fn file_path(uri: &str) -> Option<String> {
    let rest = uri.strip_prefix("file://")?;
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    let bytes = crate::trash::percent_decode(rest);
    String::from_utf8(bytes).ok().filter(|p| p.starts_with('/'))
}

/// The tree in `places`' database holding `file`, and `file`'s path in it; None without a
/// database. The home tree holds only files on home's own file system: one mounted under it keeps
/// its own tree, as gvfsd-metadata files it. A drive udev names has its tree, by its mount point,
/// once gvfsd-metadata made one; everything else is in `root` by its full path.
fn tree_of(file: &Path, places: &mut Places) -> Option<(PathBuf, Vec<u8>)> {
    if !places.has_db {
        return None;
    }
    let file = std::fs::canonicalize(file).ok()?;
    let file_dev = std::fs::metadata(&file).ok()?.dev();
    let rooted = |rel: &Path| {
        let mut path = b"/".to_vec();
        path.extend_from_slice(rel.as_os_str().as_bytes());
        path
    };
    if let Some((h, dev)) = &places.home
        && *dev == file_dev
        && let Ok(rel) = file.strip_prefix(h)
    {
        return Some((places.db_dir.join("home"), rooted(rel)));
    }
    let drive = places.drive;
    let named = (places.drives.entry(file_dev)).or_insert_with(|| drive(file_dev));
    if let Some((name, mounts)) = named
        && let Some(mount) = mount_point(mounts, &file)
        && let Ok(rel) = file.strip_prefix(mount)
        && places.db_dir.join(&*name).is_file()
    {
        return Some((places.db_dir.join(name), rooted(rel)));
    }
    Some((
        places.db_dir.join("root"),
        file.as_os_str().as_bytes().to_vec(),
    ))
}

/// The tree gvfsd-metadata files device `dev`'s files in, `uuid-` or `label-` and the name udev
/// gives the file system in `/dev/disk`, and the device's mount points. None for a device udev
/// does not know (a btrfs subvolume, tmpfs, FUSE).
fn drive_tree(dev: u64) -> Option<(String, Vec<PathBuf>)> {
    if libc::major(dev) == 0 {
        return None;
    }
    let name = disk_name(Path::new("/dev/disk/by-uuid"), dev)
        .map(|n| format!("uuid-{n}"))
        .or_else(|| {
            disk_name(Path::new("/dev/disk/by-label"), dev).map(|n| format!("label-{n}"))
        })?;
    let mountinfo = std::fs::read("/proc/self/mountinfo").ok()?;
    Some((name, mount_points(&mountinfo, dev).collect()))
}

/// The mount point of drive tree `name` ([`drive_tree`]).
fn drive_mount(name: &str) -> Option<PathBuf> {
    let link = match name.split_once('-')? {
        ("uuid", n) => Path::new("/dev/disk/by-uuid").join(n),
        ("label", n) => Path::new("/dev/disk/by-label").join(n),
        _ => return None,
    };
    let dev = std::fs::metadata(link).ok()?.rdev();
    let mountinfo = std::fs::read("/proc/self/mountinfo").ok()?;
    mount_points(&mountinfo, dev).min_by_key(|m| m.as_os_str().len())
}

/// The entry of udev's `/dev/disk/by-*` folder `dir` naming block device `dev`.
fn disk_name(dir: &Path, dev: u64) -> Option<String> {
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .find(|e| std::fs::metadata(e.path()).is_ok_and(|m| m.rdev() == dev))?
        .file_name()
        .into_string()
        .ok()
}

/// The longest of a device's mount points `mounts` that `file` is under.
fn mount_point<'m>(mounts: &'m [PathBuf], file: &Path) -> Option<&'m Path> {
    (mounts.iter())
        .filter(|m| file.starts_with(m))
        .max_by_key(|m| m.as_os_str().len())
        .map(PathBuf::as_path)
}

type Loaded = Arc<(Vec<u8>, Option<Vec<u8>>)>;
type Cache = HashMap<PathBuf, (Instant, Option<Loaded>)>;

static CACHE: Mutex<Option<Cache>> = Mutex::new(None);

/// Drops tree `tree`'s read, so the next lookup reads it again.
fn forget(tree: &Path) {
    if let Some(cache) = lock(&CACHE).as_mut() {
        cache.remove(tree);
    }
}

/// Tree file `tree` and its journal, read again once [`FRESH`] has passed.
fn load(tree: &Path) -> Option<Loaded> {
    let mut cache = lock(&CACHE);
    let cache = cache.get_or_insert_with(HashMap::new);
    if let Some((at, db)) = cache.get(tree)
        && at.elapsed() < FRESH
    {
        return db.clone();
    }
    let db = read(tree).map(Arc::new);
    cache.insert(tree.to_path_buf(), (Instant::now(), db.clone()));
    db
}

fn read(tree: &Path) -> Option<(Vec<u8>, Option<Vec<u8>>)> {
    let bytes = crate::ops::read_regular(tree, FILE_MAX).ok()?;
    let tag = u32_at(&bytes, 12)?;
    let mut name = tree.file_name()?.to_os_string();
    name.push(format!("-{tag:08x}.log"));
    let journal = crate::ops::read_regular(&tree.with_file_name(name), FILE_MAX).ok();
    Some((bytes, journal))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    let s = b.get(at..at.checked_add(4)?)?;
    Some(u32::from_be_bytes(s.try_into().ok()?))
}

fn cstr_at(b: &[u8], at: usize) -> Option<&[u8]> {
    let s = b.get(at..)?;
    Some(&s[..s.iter().position(|&c| c == 0)?])
}

/// One journal write, newest last.
#[derive(Debug, PartialEq)]
enum Op<'a> {
    Set {
        path: &'a [u8],
        key: &'a [u8],
        value: Option<&'a [u8]>,
    },
    Unset {
        path: &'a [u8],
        key: &'a [u8],
    },
    Copy {
        path: &'a [u8],
        from: &'a [u8],
    },
    Remove {
        path: &'a [u8],
    },
}

struct Db<'a> {
    tree: &'a [u8],
    journal: Vec<Op<'a>>,
}

impl<'a> Db<'a> {
    /// None when `tree` is no version 1 tree file. A journal of another tree, or its entries past
    /// the first torn one, are left out.
    fn parse(tree: &'a [u8], journal: Option<&'a [u8]>) -> Option<Db<'a>> {
        (tree.len() >= TREE_HEADER && tree.starts_with(TREE_MAGIC) && tree[6] == 1).then_some(())?;
        let tag = u32_at(tree, 12)?;
        let journal = journal
            .filter(|j| j.starts_with(JOURNAL_MAGIC) && j.get(6) == Some(&1))
            .filter(|j| u32_at(j, 8) == Some(tag))
            .map(ops)
            .unwrap_or_default();
        Some(Db { tree, journal })
    }

    /// `path`'s string value of `key`: the journal's newest word on it, else the tree's. A
    /// journal copy onto `path` or a folder above it sends the lookup to the copy's source.
    fn lookup(&self, path: &[u8], key: &str) -> Option<String> {
        let key = key.as_bytes();
        let mut path = path.to_vec();
        for op in self.journal.iter().rev() {
            match *op {
                Op::Set {
                    path: p,
                    key: k,
                    value,
                } if p == path && k == key => {
                    return value.and_then(|v| String::from_utf8(v.to_vec()).ok());
                }
                Op::Unset { path: p, key: k } if p == path && k == key => return None,
                Op::Remove { path: p } if under(&path, p).is_some() => return None,
                Op::Copy { path: p, from } => {
                    if let Some(rest) = under(&path, p) {
                        let mut moved = from.to_vec();
                        moved.extend_from_slice(rest);
                        path = moved;
                    }
                }
                _ => {}
            }
        }
        self.tree_lookup(&path, key)
    }

    fn tree_lookup(&self, path: &[u8], key: &[u8]) -> Option<String> {
        let t = self.tree;
        let mut ent = u32_at(t, 16)? as usize;
        for name in path.split(|&c| c == b'/').filter(|n| !n.is_empty()) {
            let dir = u32_at(t, ent + 4)? as usize;
            if dir == 0 {
                return None;
            }
            let n = u32_at(t, dir)? as usize;
            ent = (0..n.min(t.len() / 16))
                .map(|i| dir + 4 + i * 16)
                .find(|&e| u32_at(t, e).and_then(|s| cstr_at(t, s as usize)) == Some(name))?;
        }
        let data = u32_at(t, ent + 8)? as usize;
        if data == 0 {
            return None;
        }
        let attrs = u32_at(t, 20)? as usize;
        let index = (0..u32_at(t, attrs)?.min(t.len() as u32 / 4)).find(|&i| {
            u32_at(t, attrs + 4 + i as usize * 4).and_then(|s| cstr_at(t, s as usize)) == Some(key)
        })?;
        let n = u32_at(t, data)? as usize;
        let value = (0..n.min(t.len() / 8))
            .map(|i| data + 4 + i * 8)
            .find(|&e| u32_at(t, e).is_some_and(|k| k & !KEY_IS_LIST == index))?;
        if u32_at(t, value)? & KEY_IS_LIST != 0 {
            return None;
        }
        let s = cstr_at(t, u32_at(t, value + 4)? as usize)?;
        String::from_utf8(s.to_vec()).ok()
    }
}

/// What follows `dir` in `path` when `path` is `dir` or inside it.
fn under<'p>(path: &'p [u8], dir: &[u8]) -> Option<&'p [u8]> {
    let rest = path.strip_prefix(dir.strip_suffix(b"/").unwrap_or(dir))?;
    (rest.is_empty() || rest.starts_with(b"/")).then_some(rest)
}

/// A journal's entries, each `size, crc32, mtime (u64), type (u8), path\0, ...\0, pad to 4, size`.
fn ops(j: &[u8]) -> Vec<Op<'_>> {
    let count = u32_at(j, 16).unwrap_or(0);
    let mut out = Vec::new();
    let mut at = JOURNAL_HEADER;
    for _ in 0..count {
        let Some(size) = u32_at(j, at).map(|s| s as usize).filter(|&s| s >= 24) else {
            break;
        };
        let Some(entry) = j
            .get(at..at + size)
            .filter(|e| u32_at(e, size - 4) == Some(size as u32))
        else {
            break;
        };
        let body = &entry[17..size - 4];
        let mut strings = body.split(|&c| c == 0);
        let path = strings.next().unwrap_or_default();
        let op = match entry[16] {
            0 => strings.next().map(|key| Op::Set {
                path,
                key,
                value: strings.next(),
            }),
            1 => strings.next().map(|key| Op::Set {
                path,
                key,
                value: None,
            }),
            2 => strings.next().map(|key| Op::Unset { path, key }),
            3 => strings.next().map(|from| Op::Copy { path, from }),
            4 => Some(Op::Remove { path }),
            _ => None,
        };
        out.extend(op);
        at += size;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        let s: String = s.split_whitespace().collect();
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    /// A home tree gvfsd-metadata 1.62 wrote after `gio set` on `~/gvfs-probe/a`
    /// (custom-icon), `~/gvfs-probe` (emblems, a list) and `~/Desktop/calc.desktop` (trusted).
    fn tree() -> Vec<u8> {
        hex(
            "da1a6d657461010000000000256f33610000004c00000020000000006acf
             f4de00000003000000300000003c00000044637573746f6d2d69636f6e00
             656d626c656d730074727573746564000000005c00000060000000dc0000
             00002f000000000000020000008f00000098000000e00000000000000084
             000000bc000000e40006b64e677666732d70726f6265004465736b746f70
             000000000001000000ac000000d4000001000000000163616c632e646573
             6b746f700000000000000001000000d0000000d8000001140006b64e6100
             0000000000000000000000000000000000000000000180000001000000f0
             00000002000000fe000000fc6200610000000001000000020000010c7472
             75650000000000000001000000000000012066696c653a2f2f2f7573722f
             73686172652f7069786d6170732f78253230792e706e6700",
        )
    }

    /// A journal for `tree()`: its first two entries as gvfsd-metadata wrote them for `gio set`
    /// of custom-icon and custom-icon-name on `~/gvfs-probe/a`.
    fn journal(more: &[(u8, &[&str])]) -> Vec<u8> {
        let mut j = hex("da1a6a6f75720100 256f3361 00008000 00000000
            00000054 48a37ef0 000000006ad6ab2c 00 2f677666732d70726f62652f6100
            637573746f6d2d69636f6e00
            66696c653a2f2f2f7573722f73686172652f7069786d6170732f78253230792e706e6700 00 00000054
            00000044 7203b301 000000006ad6ab2c 00 2f677666732d70726f62652f6100
            637573746f6d2d69636f6e2d6e616d6500 666f6c6465722d6d7573696300 000000 00000044");
        for (op, strings) in more {
            let start = j.len();
            j.extend_from_slice(&[0; 16]);
            j.push(*op);
            for s in *strings {
                j.extend_from_slice(s.as_bytes());
                j.push(0);
            }
            while !(j.len() - start).is_multiple_of(4) {
                j.push(0);
            }
            let size = (j.len() - start + 4) as u32;
            j[start..start + 4].copy_from_slice(&size.to_be_bytes());
            j.extend_from_slice(&size.to_be_bytes());
        }
        let n = (2 + more.len()) as u32;
        j[16..20].copy_from_slice(&n.to_be_bytes());
        j
    }

    #[test]
    fn the_tree_answers_a_folders_string_keys() {
        let t = tree();
        let db = Db::parse(&t, None).expect("a tree");
        assert_eq!(
            db.lookup(b"/gvfs-probe/a", "custom-icon").as_deref(),
            Some("file:///usr/share/pixmaps/x%20y.png")
        );
        assert_eq!(
            db.lookup(b"/Desktop/calc.desktop", "trusted").as_deref(),
            Some("true")
        );
        assert_eq!(db.lookup(b"/gvfs-probe/a", "custom-icon-name"), None);
        assert_eq!(
            db.lookup(b"/gvfs-probe", "emblems"),
            None,
            "a list is no string"
        );
        assert_eq!(db.lookup(b"/gvfs-probe", "custom-icon"), None);
        assert_eq!(db.lookup(b"/nowhere/a", "custom-icon"), None);
    }

    #[test]
    fn the_journal_reads_as_gvfsd_metadata_wrote_it() {
        let j = journal(&[]);
        assert_eq!(
            ops(&j),
            [
                Op::Set {
                    path: b"/gvfs-probe/a",
                    key: b"custom-icon",
                    value: Some(b"file:///usr/share/pixmaps/x%20y.png")
                },
                Op::Set {
                    path: b"/gvfs-probe/a",
                    key: b"custom-icon-name",
                    value: Some(b"folder-music")
                },
            ]
        );
    }

    #[test]
    fn the_newest_journal_entry_wins_over_the_tree() {
        let t = tree();
        let j = journal(&[(0, &["/gvfs-probe/a", "custom-icon", "file:///srv/new.png"])]);
        let db = Db::parse(&t, Some(&j)).expect("a tree");
        assert_eq!(
            db.lookup(b"/gvfs-probe/a", "custom-icon").as_deref(),
            Some("file:///srv/new.png")
        );
        assert_eq!(
            db.lookup(b"/gvfs-probe/a", "custom-icon-name").as_deref(),
            Some("folder-music")
        );

        let j = journal(&[(2, &["/gvfs-probe/a", "custom-icon"])]);
        let db = Db::parse(&t, Some(&j)).expect("a tree");
        assert_eq!(db.lookup(b"/gvfs-probe/a", "custom-icon"), None, "unset");
        assert_eq!(
            db.lookup(b"/gvfs-probe/a", "custom-icon-name").as_deref(),
            Some("folder-music")
        );
    }

    #[test]
    fn a_removed_or_moved_folder_takes_its_keys_along() {
        let t = tree();
        let j = journal(&[(4, &["/gvfs-probe"])]);
        let db = Db::parse(&t, Some(&j)).expect("a tree");
        assert_eq!(
            db.lookup(b"/gvfs-probe/a", "custom-icon"),
            None,
            "removed with its parent"
        );

        let j = journal(&[(3, &["/moved", "/gvfs-probe"]), (4, &["/gvfs-probe"])]);
        let db = Db::parse(&t, Some(&j)).expect("a tree");
        assert_eq!(
            db.lookup(b"/moved/a", "custom-icon").as_deref(),
            Some("file:///usr/share/pixmaps/x%20y.png")
        );
        assert_eq!(db.lookup(b"/gvfs-probe/a", "custom-icon"), None);
        assert_eq!(db.lookup(b"/moved-not/a", "custom-icon"), None);
    }

    #[test]
    fn another_trees_journal_or_a_torn_entry_is_left_out() {
        let t = tree();
        let mut j = journal(&[]);
        j[8..12].copy_from_slice(&[0, 0, 0, 1]);
        let db = Db::parse(&t, Some(&j)).expect("a tree");
        assert_eq!(
            db.lookup(b"/gvfs-probe/a", "custom-icon-name"),
            None,
            "another tag"
        );

        let mut j = journal(&[(0, &["/gvfs-probe/a", "custom-icon-name", "folder-red"])]);
        let end = j.len();
        j[end - 1] ^= 1;
        let db = Db::parse(&t, Some(&j)).expect("a tree");
        assert_eq!(
            db.lookup(b"/gvfs-probe/a", "custom-icon-name").as_deref(),
            Some("folder-music")
        );

        assert!(Db::parse(b"not a tree", None).is_none());
        assert!(
            Db::parse(&t[..40], None).is_some_and(|db| db.lookup(b"/gvfs-probe/a", "x").is_none())
        );
    }

    #[test]
    fn a_folder_under_home_reads_the_home_tree_and_its_journal() {
        let home = tempfile::tempdir().expect("a temp dir");
        let db = tempfile::tempdir().expect("a temp dir");
        std::fs::create_dir_all(home.path().join("gvfs-probe/a")).expect("mkdir");
        std::fs::write(db.path().join("home"), tree()).expect("tree");
        let dir = home.path().join("gvfs-probe/a");
        assert_eq!(
            icon_in(&dir, db.path(), Some(home.path()), &no_drive).as_deref(),
            Some("/usr/share/pixmaps/x y.png")
        );

        let other = tempfile::tempdir().expect("a temp dir");
        std::fs::create_dir_all(other.path().join("gvfs-probe/a")).expect("mkdir");
        let j = journal(&[(2, &["/gvfs-probe/a", "custom-icon"])]);
        std::fs::write(other.path().join("home"), tree()).expect("tree");
        std::fs::write(other.path().join("home-256f3361.log"), j).expect("journal");
        assert_eq!(
            icon_in(&dir, other.path(), Some(home.path()), &no_drive).as_deref(),
            Some("folder-music"),
            "the journal unset the file and set the name"
        );
        assert_eq!(
            icon_in(&dir, other.path(), None, &no_drive),
            None,
            "not on the root tree"
        );
    }

    #[test]
    fn a_folders_picture_reads_and_unsets_through_the_journal() {
        let home = tempfile::tempdir().expect("a temp dir");
        let db = tempfile::tempdir().expect("a temp dir");
        let dir = home.path().join("gvfs-probe/a");
        std::fs::create_dir_all(&dir).expect("mkdir");
        std::fs::write(db.path().join("home"), tree()).expect("tree");
        let log = db.path().join("home-256f3361.log");
        let set = journal(&[(
            0,
            &["/gvfs-probe/a", PICTURE_KEY, "file:///srv/cover%20art.png"],
        )]);
        std::fs::write(&log, set).expect("journal");
        let places = || Places::new(db.path().to_path_buf(), Some(home.path()), &no_drive);
        let picture = || look_in(&dir, &mut places()).1;
        assert_eq!(picture(), Some(PathBuf::from("/srv/cover art.png")));
        let keys = [ICON_KEYS[0], ICON_KEYS[1], PICTURE_KEY];
        let (_, path, set) = set_keys_in(&dir, &keys, &mut places()).expect("keys to unset");
        assert_eq!(path, b"/gvfs-probe/a".to_vec());
        assert_eq!(set, keys);

        forget(&db.path().join("home"));
        let cleared = journal(&[
            (0, &["/gvfs-probe/a", PICTURE_KEY, "file:///srv/a.png"]),
            (2, &["/gvfs-probe/a", PICTURE_KEY]),
        ]);
        std::fs::write(&log, cleared).expect("journal");
        assert_eq!(picture(), None, "the newest entry unset it");
        assert_eq!(
            set_keys_in(&dir, &[PICTURE_KEY], &mut places()),
            None,
            "nothing to unset asks nothing of the bus"
        );
    }

    fn no_drive(_: u64) -> Option<(String, Vec<PathBuf>)> {
        None
    }

    /// [`look`]'s icon of `dir` in the database in `db`.
    fn icon_in(dir: &Path, db: &Path, home: Option<&Path>, drive: DriveTree) -> Option<String> {
        look_in(dir, &mut Places::new(db.to_path_buf(), home, drive)).0
    }

    #[test]
    fn a_file_system_mounted_under_home_is_not_in_the_home_tree() {
        let t = tempfile::tempdir().expect("a temp dir");
        let db = t.path();
        let mut places = Places::new(db.to_path_buf(), Some(Path::new("/proc")), &no_drive);
        let (tree, path) =
            tree_of(Path::new("/proc"), &mut places).expect("home itself is in the home tree");
        assert_eq!((tree, path), (db.join("home"), b"/".to_vec()));
        let mut places = Places::new(db.to_path_buf(), Some(Path::new("/")), &no_drive);
        let (tree, path) = tree_of(Path::new("/proc/self"), &mut places).expect("a tree");
        assert_eq!(
            tree,
            db.join("root"),
            "/proc is its own file system under a home of /"
        );
        assert!(path.starts_with(b"/proc/"), "by its full path");
    }

    #[test]
    fn a_folder_on_a_named_drive_reads_its_tree_by_the_mount_point() {
        let drive = tempfile::tempdir().expect("a temp dir");
        let db = tempfile::tempdir().expect("a temp dir");
        std::fs::create_dir_all(drive.path().join("gvfs-probe/a")).expect("mkdir");
        let top = std::fs::canonicalize(drive.path()).expect("canonical");
        let named = |_: u64| Some(("uuid-0EE3-8076".to_string(), vec![top.clone()]));
        let dir = drive.path().join("gvfs-probe/a");
        assert_eq!(
            icon_in(&dir, db.path(), None, &named),
            None,
            "no tree for the drive yet: the root tree, which has none"
        );
        std::fs::write(db.path().join("uuid-0EE3-8076"), tree()).expect("tree");
        assert_eq!(
            icon_in(&dir, db.path(), None, &named).as_deref(),
            Some("/usr/share/pixmaps/x y.png")
        );
    }

    #[test]
    fn one_hundred_folders_resolve_the_drive_once() {
        let drive = tempfile::tempdir().expect("a temp dir");
        let db = tempfile::tempdir().expect("a temp dir");
        std::fs::write(db.path().join("uuid-0EE3-8076"), tree()).expect("tree");
        let top = std::fs::canonicalize(drive.path()).expect("canonical");
        let asked = std::cell::Cell::new(0);
        let named = |_: u64| {
            asked.set(asked.get() + 1);
            Some(("uuid-0EE3-8076".to_string(), vec![top.clone()]))
        };
        let mut cached = None;
        for i in 0..100 {
            let dir = drive.path().join(format!("f{i}"));
            std::fs::create_dir(&dir).expect("mkdir");
            let found = places_in(&mut cached, db.path().to_path_buf(), None, &named, |p| {
                look_in(&dir, p)
            });
            assert_eq!(found, (None, None));
        }
        let gone = db.path().join("gone");
        let found = places_in(&mut None, gone, None, &named, |p| look_in(drive.path(), p));
        assert_eq!(found, (None, None));
        assert_eq!(
            asked.get(),
            1,
            "one drive lookup for the device, none without a database"
        );
    }

    #[test]
    fn a_database_made_within_the_second_is_read() {
        let drive = tempfile::tempdir().expect("a temp dir");
        let data = tempfile::tempdir().expect("a temp dir");
        let db = data.path().join("gvfs-metadata");
        std::fs::create_dir_all(drive.path().join("gvfs-probe/a")).expect("mkdir");
        let top = std::fs::canonicalize(drive.path()).expect("canonical");
        let named = |_: u64| Some(("uuid-0EE3-8076".to_string(), vec![top.clone()]));
        let dir = drive.path().join("gvfs-probe/a");
        let mut cached = None;
        let mut icon = || places_in(&mut cached, db.clone(), None, &named, |p| look_in(&dir, p)).0;
        assert_eq!(icon(), None, "no database yet");
        std::fs::create_dir(&db).expect("mkdir");
        std::fs::write(db.join("uuid-0EE3-8076"), tree()).expect("tree");
        assert_eq!(icon().as_deref(), Some("/usr/share/pixmaps/x y.png"));
    }

    #[test]
    fn a_drives_mount_point_is_the_longest_of_its_device_the_file_is_under() {
        let info = b"39 1 0:33 /@ / rw shared:1 - btrfs /dev/sda3 rw\n\
            90 39 7:0 / /mnt/my\\040stick rw shared:2 - ext4 /dev/loop0 rw\n\
            91 90 7:0 /sub /mnt/my\\040stick/sub rw shared:3 - ext4 /dev/loop0 rw\n\
            92 39 7:1 / /mnt/card rw shared:4 - vfat /dev/loop1 rw\n";
        let stick = libc::makedev(7, 0);
        let mounts: Vec<PathBuf> = mount_points(info, stick).collect();
        assert_eq!(
            mount_point(&mounts, Path::new("/mnt/my stick/a")),
            Some(Path::new("/mnt/my stick"))
        );
        assert_eq!(
            mount_point(&mounts, Path::new("/mnt/my stick/sub/b")),
            Some(Path::new("/mnt/my stick/sub"))
        );
        assert_eq!(mount_point(&mounts, Path::new("/mnt/card/a")), None);
        assert_eq!(
            mount_points(info, stick).min_by_key(|m| m.as_os_str().len()),
            Some(PathBuf::from("/mnt/my stick")),
            "a changed drive tree names its top mount"
        );
    }

    #[test]
    fn a_changed_tree_path_names_the_file_on_its_mount() {
        let home = Path::new("/home/u");
        let mount = |n: &str| (n == "uuid-0EE3-8076").then(|| PathBuf::from("/run/media/u/CARD"));
        let at = |tree: &str, path: &str| {
            file_of(&Path::new("/db").join(tree), path, Some(home), &mount)
        };
        assert_eq!(at("home", "/gvhome"), Some(PathBuf::from("/home/u/gvhome")));
        assert_eq!(at("root", "/srv/gvf"), Some(PathBuf::from("/srv/gvf")));
        assert_eq!(
            at("uuid-0EE3-8076", "/fold"),
            Some(PathBuf::from("/run/media/u/CARD/fold"))
        );
        assert_eq!(at("uuid-gone", "/fold"), None, "a drive no longer mounted");
    }

    #[test]
    fn a_custom_icon_uri_names_a_local_path() {
        assert_eq!(
            file_path("file:///usr/share/x%20y.png").as_deref(),
            Some("/usr/share/x y.png")
        );
        assert_eq!(
            file_path("file://localhost/srv/a.png").as_deref(),
            Some("/srv/a.png")
        );
        assert_eq!(file_path("https://example.org/a.png"), None);
        assert_eq!(file_path("file:///%ff.png"), None, "not UTF-8");
    }

    #[test]
    fn a_lookup_finds_nothing_while_the_database_does_not_answer_and_its_folder_comes_back() {
        const INSIDE: &str = "REPRISE_GVFSMETA_HOME_TEST";
        if std::env::var_os(INSIDE).is_none() {
            crate::testfs::in_own_namespace(
                "gvfsmeta::tests::\
                 a_lookup_finds_nothing_while_the_database_does_not_answer_and_its_folder_comes_back",
                INSIDE,
            );
            return;
        }
        let t = tempfile::tempdir().unwrap();
        // SAFETY: the child runs this one test, and no other thread reads the environment.
        unsafe { std::env::set_var("XDG_DATA_HOME", t.path().join("data")) };
        let db = db_dir().expect("a data home");
        std::fs::create_dir_all(&db).unwrap();
        let Some(stopped) = crate::testfs::StoppedMount::over(&db) else {
            return;
        };
        let (woken, wakes) = std::sync::mpsc::channel();
        let changes = Changes::new(move || {
            let _ = woken.send(());
        });
        let folder = t.path().to_path_buf();
        let asked = folder.clone();
        assert_eq!(crate::testfs::within(move || look(&asked)), (None, None));
        assert!(changes.take().is_empty(), "nothing landed yet");
        drop(stopped);
        let until = Instant::now() + Duration::from_secs(10);
        while !changes.take().contains(&folder) {
            let left = until.saturating_duration_since(Instant::now());
            assert!(
                wakes.recv_timeout(left).is_ok(),
                "the folder is handed back"
            );
        }
    }
}
