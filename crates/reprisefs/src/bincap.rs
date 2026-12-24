//! `[recycle_bin]` in `config.toml`: per-drive trash or remove-immediately, and the size cap.

use crate::bindir::BinDir;
use crate::flock::Locked;
use crate::ops::{refuse_holding_mount, refuse_mount_point};
use crate::trash::Bins;
use reprisebus::mutex::lock;
use reprisekit::tr;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::ffi::{OsStr, OsString};
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use toml_edit::{DocumentMut, Item, Table, TableLike, value};

pub const DEFAULT_PERCENT: u8 = 10;

pub const HOME: &str = "home";

pub const MAX_DAYS: u16 = 3650;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rule {
    pub remove_immediately: bool,
    pub max_percent: u8,
}

impl Default for Rule {
    fn default() -> Rule {
        Rule {
            remove_immediately: false,
            max_percent: DEFAULT_PERCENT,
        }
    }
}

impl Rule {
    pub fn cap(self, size: u64) -> u64 {
        (u128::from(size) * u128::from(self.max_percent.min(100)) / 100) as u64
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Policy {
    pub confirm: bool,
    /// Each drive follows its entry in `drives`, or `global` where it has none.
    pub independent: bool,
    pub global: Rule,
    /// By [`drive_key`], [`HOME`] for the home trash's drive. Kept while `independent` is off, so
    /// turning it on again brings them back.
    pub drives: BTreeMap<String, Rule>,
    /// Items deleted longer ago are erased ([`crate::binage`]); 0 keeps them.
    pub older_than_days: u16,
}

impl Default for Policy {
    fn default() -> Policy {
        Policy {
            confirm: true,
            independent: false,
            global: Rule::default(),
            drives: BTreeMap::new(),
            older_than_days: 0,
        }
    }
}

impl Policy {
    pub fn rule(&self, key: &str) -> Rule {
        match self.independent {
            true => self.drives.get(key).copied().unwrap_or(self.global),
            false => self.global,
        }
    }

    /// The settings a delete goes by: the defaults while config.toml's cannot be read, beside the
    /// sentence that says why.
    pub(crate) fn current() -> (Policy, Option<String>) {
        match Policy::read(&crate::configfile::path()) {
            Ok(p) => (p, None),
            Err(why) => {
                log::warn!("recycle bin: the settings can't be read: {why}");
                let unread = tr!("bin-settings-unread", why = why.as_str());
                (Policy::default(), Some(unread))
            }
        }
    }

    /// config.toml is there and empty: it holds nobody's settings to write over.
    pub fn file_is_blank() -> bool {
        std::fs::read_to_string(crate::configfile::path()).is_ok_and(|t| t.trim().is_empty())
    }

    fn read(path: &Path) -> Result<Policy, String> {
        let leads_nowhere = |p: &Path| p.is_symlink() && !p.exists();
        match std::fs::read_to_string(path) {
            // What a full drive or a crashed editor leaves of a file.
            Ok(text) if text.trim().is_empty() => Err(tr!("bin-settings-empty")),
            Ok(text) => Policy::parse(&text),
            Err(e)
                if e.kind() == io::ErrorKind::NotFound && !path.ancestors().any(leads_nowhere) =>
            {
                Ok(Policy::default())
            }
            Err(e) => Err(reprisekit::ioerr::why(&e)),
        }
    }

    /// `Err`, why, also for a value of the wrong kind: its default could erase what the person
    /// meant to keep.
    pub fn parse(text: &str) -> Result<Policy, String> {
        let doc = text.parse::<DocumentMut>().map_err(|e| {
            let before = e.span().and_then(|at| text.get(..at.start));
            let line = before.map_or(1, |b| b.matches('\n').count() + 1);
            tr!("bin-settings-bad-line", line = line)
        })?;
        let mut p = Policy::default();
        let Some(t) = doc.get("recycle_bin") else {
            return Ok(p);
        };
        let t = table("recycle_bin", t)?;
        p.confirm = typed(t, "confirm", Item::as_bool)?.unwrap_or(p.confirm);
        p.independent = typed(t, "independent", Item::as_bool)?.unwrap_or(p.independent);
        p.older_than_days = typed(t, "older_than_days", Item::as_integer)?
            .map_or(0, |v| v.clamp(0, MAX_DAYS.into()) as u16);
        p.global = rule_in(t, p.global)?;
        if let Some(drives) = t.get("drives") {
            for (key, d) in table("drives", drives)?.iter() {
                let rule = rule_in(table(key, d)?, p.global)?;
                p.drives.insert(key.to_string(), rule);
            }
        }
        Ok(p)
    }

    pub fn write(&self, text: &str) -> Result<String, String> {
        let mut doc = text.parse::<DocumentMut>().map_err(|e| e.to_string())?;
        let t = doc
            .entry("recycle_bin")
            .or_insert_with(toml_edit::table)
            .as_table_mut()
            .ok_or("recycle_bin is not a table")?;
        let set_rule = |t: &mut Table, r: Rule| {
            t["remove_immediately"] = value(r.remove_immediately);
            t["max_percent"] = value(i64::from(r.max_percent));
        };
        t["confirm"] = value(self.confirm);
        t["independent"] = value(self.independent);
        t["older_than_days"] = value(i64::from(self.older_than_days));
        set_rule(t, self.global);
        if self.drives.is_empty() {
            t.remove("drives");
        } else {
            let mut drives = Table::new();
            drives.set_implicit(true);
            for (key, r) in &self.drives {
                let mut d = Table::new();
                set_rule(&mut d, *r);
                drives.insert(key, Item::Table(d));
            }
            t.insert("drives", Item::Table(drives));
        }
        Ok(doc.to_string())
    }
}

/// Characters of a key a sentence shows. A drive's is a mount point or whatever the file says.
const KEY_MAX: usize = 60;

fn bad_value(key: &str) -> String {
    let key = crate::names::shown_line(key, KEY_MAX);
    tr!("bin-settings-bad-value", key = key.as_str())
}

fn table<'a>(key: &str, item: &'a Item) -> Result<&'a dyn TableLike, String> {
    item.as_table_like().ok_or_else(|| bad_value(key))
}

fn typed<T>(
    t: &dyn TableLike,
    key: &str,
    read: impl Fn(&Item) -> Option<T>,
) -> Result<Option<T>, String> {
    (t.get(key).map(|v| read(v).ok_or_else(|| bad_value(key)))).transpose()
}

fn rule_in(t: &dyn TableLike, base: Rule) -> Result<Rule, String> {
    Ok(Rule {
        remove_immediately: typed(t, "remove_immediately", Item::as_bool)?
            .unwrap_or(base.remove_immediately),
        max_percent: typed(t, "max_percent", Item::as_integer)?
            .map_or(base.max_percent, |v| v.clamp(0, 100) as u8),
    })
}

/// The config files that a delete's question said cannot be read.
static TOLD: std::sync::Mutex<BTreeSet<PathBuf>> = std::sync::Mutex::new(BTreeSet::new());

pub(crate) fn unread_told() -> bool {
    lock(&TOLD).contains(&crate::configfile::path())
}

pub fn drive_key(device: &str, top: &Path) -> String {
    uuid_in(Path::new("/dev/disk/by-uuid"), device)
        .unwrap_or_else(|| top.to_string_lossy().into_owned())
}

fn uuid_in(dir: &Path, device: &str) -> Option<String> {
    if !device.starts_with('/') {
        return None;
    }
    let dev = std::fs::canonicalize(device).ok()?;
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .find(|e| std::fs::canonicalize(e.path()).is_ok_and(|p| p == dev))
        .map(|e| e.file_name().to_string_lossy().into_owned())
}

/// A folder's is the sum over everything in it, links not followed and other drives mounted inside
/// left out. Counting stops once it passes `limit`, so asking only whether something fits never
/// walks all of a huge folder. What can't be read below `path` counts as nothing.
pub fn item_size(path: &Path, limit: u64) -> io::Result<u64> {
    use std::os::unix::fs::MetadataExt;
    let top = std::fs::symlink_metadata(path)?;
    if !top.is_dir() {
        return Ok(top.len());
    }
    let mut total = 0u64;
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in rd.flatten() {
            crate::progress::step();
            let Ok(m) = e.metadata() else {
                continue;
            };
            if m.dev() != top.dev() {
                continue;
            }
            if m.is_dir() {
                stack.push(e.path());
            } else {
                total = total.saturating_add(m.len());
                if total > limit {
                    return Ok(total);
                }
            }
        }
    }
    Ok(total)
}

/// An item's inode and change time. A folder's change time moves when an entry is added, removed or
/// renamed directly in it, not when something deeper changes.
type ItemStamp = (u64, u64, i64, i64);

fn item_stamp(path: &Path) -> Option<ItemStamp> {
    use std::os::unix::fs::MetadataExt;
    let m = std::fs::symlink_metadata(path).ok()?;
    Some((m.dev(), m.ino(), m.ctime(), m.ctime_nsec()))
}

/// An item's size against its bin's cap, measured before a Delete asks about items too big for the
/// bin ([`crate::trash::Bins::measure`]). Trashing reuses it while the item's stamp holds and the
/// count was complete, so a big folder is walked once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Measured {
    /// Bytes counted; past `cap` the count stopped early.
    pub size: u64,
    pub cap: u64,
    stamp: Option<ItemStamp>,
}

impl Measured {
    pub(crate) fn of(path: &Path, cap: u64) -> io::Result<Measured> {
        let stamp = item_stamp(path);
        let size = item_size(path, cap)?;
        Ok(Measured { size, cap, stamp })
    }

    /// A size with nothing to check it against: trashing measures again.
    pub fn unstamped(size: u64, cap: u64) -> Measured {
        Measured {
            size,
            cap,
            stamp: None,
        }
    }

    pub fn too_big(&self) -> bool {
        self.size > self.cap
    }

    /// The size, while it is complete and `path` has not changed since.
    pub(crate) fn still(&self, path: &Path) -> Option<u64> {
        (!self.too_big() && self.stamp.is_some() && item_stamp(path) == self.stamp)
            .then_some(self.size)
    }
}

/// What a Delete does to one item: erase it, or trash it with the size
/// measured for it, if any.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plan {
    Erase,
    Trash(Option<Measured>),
}

#[cfg(test)]
thread_local! {
    /// Tests: whether [`drive_size`] on this thread can read no drive.
    pub(crate) static SIZE_UNREAD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The bytes the drive of the trash at `root` holds; 0 when that cannot be read.
pub fn drive_size(root: &Path) -> u64 {
    #[cfg(test)]
    if SIZE_UNREAD.get() {
        return 0;
    }
    root.ancestors()
        .find(|a| a.exists())
        .and_then(crate::places::statvfs_totals)
        .map_or(0, |(total, _)| total)
}

type DirSizes = BTreeMap<Vec<u8>, (u64, i64)>;

fn read_dir_sizes(bin: &BinDir) -> DirSizes {
    let text = bin.read_sizes().unwrap_or_default();
    text.split(|&b| b == b'\n')
        .filter_map(|line| {
            let mut f = line.splitn(3, |&b| b == b' ');
            let size = std::str::from_utf8(f.next()?).ok()?.parse().ok()?;
            let mtime = std::str::from_utf8(f.next()?).ok()?.parse().ok()?;
            let name = crate::trash::percent_decode(std::str::from_utf8(f.next()?).ok()?);
            Some((name, (size, mtime)))
        })
        .collect()
}

fn write_dir_sizes(bin: &BinDir, root: &Path, sizes: &DirSizes) {
    let mut text = String::new();
    for (name, (size, mtime)) in sizes {
        let name = crate::trash::percent_encode(Path::new(OsStr::from_bytes(name)));
        text.push_str(&format!("{size} {mtime} {name}\n"));
    }
    if let Err(e) = bin.write_sizes(text.as_bytes()) {
        log::warn!(
            "trash: could not write {}/directorysizes: {e}",
            root.display()
        );
    }
}

fn info_mtime(root: &Path, name: &OsStr) -> i64 {
    use std::os::unix::fs::MetadataExt;
    let mut info = name.to_os_string();
    info.push(".trashinfo");
    std::fs::metadata(root.join("info").join(info)).map_or(0, |m| m.mtime())
}

/// Device, inode and change time, so a name another program reused reads as a different item.
pub(crate) type Id = (libc::dev_t, libc::ino_t, libc::time_t, libc::c_long);

pub(crate) fn id(st: &libc::stat) -> Id {
    (st.st_dev, st.st_ino, st.st_ctime, st.st_ctime_nsec)
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Held {
    name: OsString,
    id: Id,
    size: u64,
}

fn held(root: &Path) -> Vec<Held> {
    let mut out = Vec::new();
    let Ok(bin) = BinDir::open(root) else {
        return out;
    };
    let Ok(files) = bin.files() else {
        return out;
    };
    let cached = read_dir_sizes(&bin);
    let mut kept = DirSizes::new();
    for name in files {
        crate::progress::step();
        #[cfg(test)]
        crate::testfs::slow::crawl(&root.join("files").join(&name));
        let Some(st) = bin.stat(&name) else {
            continue;
        };
        let size = if st.st_mode & libc::S_IFMT == libc::S_IFDIR {
            let mtime = info_mtime(root, &name);
            let key = name.as_bytes().to_vec();
            let size = match cached.get(&key) {
                Some(&(size, t)) if t == mtime => size,
                _ => item_size(&root.join("files").join(&name), u64::MAX).unwrap_or(0),
            };
            kept.insert(key, (size, mtime));
            size
        } else {
            st.st_size as u64
        };
        out.push(Held {
            name,
            id: id(&st),
            size,
        });
    }
    if kept != cached {
        write_dir_sizes(&bin, root, &kept);
    }
    out
}

/// By `files/` name, from `directorysizes` lines still current. Nothing is walked or written.
pub fn cached_sizes(root: &Path) -> HashMap<OsString, u64> {
    let Ok(bin) = BinDir::open(root) else {
        return HashMap::new();
    };
    (read_dir_sizes(&bin).into_iter())
        .map(|(name, kept)| (OsString::from_vec(name), kept))
        .filter(|(name, (_, mtime))| info_mtime(root, name) == *mtime)
        .map(|(name, (size, _))| (name, size))
        .collect()
}

/// An item with its deletion date, or [`UNDATED`].
type Dated = (i64, Held);

/// An item whose record is missing or unreadable is the last to go: an Undo that met it told the
/// person to take it out of the bin by hand.
const UNDATED: i64 = i64::MAX;

fn oldest_first((a, x): &Dated, (b, y): &Dated) -> std::cmp::Ordering {
    a.cmp(b).then_with(|| x.name.cmp(&y.name))
}

/// Every item in the trash at `root`, oldest first, each record read once.
fn dated(bin: &BinDir, root: &Path) -> VecDeque<Dated> {
    let mut items: Vec<Dated> = held(root)
        .into_iter()
        .map(|h| {
            let when = (bin.read_info(&crate::trash::info_name(&h.name)).ok())
                .and_then(|body| crate::trash::deletion_date(&body))
                .unwrap_or(UNDATED);
            (when, h)
        })
        .collect();
    items.sort_by(oldest_first);
    items.into()
}

type Stamp = (u64, u64, i64, i64);

fn stamp(root: &Path) -> Option<Stamp> {
    use std::os::unix::fs::MetadataExt;
    let m = std::fs::metadata(root.join("files")).ok()?;
    Some((m.dev(), m.ino(), m.mtime(), m.mtime_nsec()))
}

/// What a trash's `files/` held as of `stamp`; `dated` is filled by a purge while a [`Batch`] is
/// held and kept until the last one drops, so a run of purges reads each record once.
struct Kept {
    stamp: Stamp,
    total: u64,
    dated: Option<VecDeque<Dated>>,
}

static TOTALS: std::sync::Mutex<Option<HashMap<PathBuf, Kept>>> = std::sync::Mutex::new(None);

/// Live [`Batch`]es; read and lowered only under the `TOTALS` lock, so no list is kept after
/// the last batch's drop frees them.
static BATCHES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Held by a run of items into the bins: purges keep their list until the last batch drops.
pub(crate) struct Batch(());

pub(crate) fn batch() -> Batch {
    BATCHES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    Batch(())
}

impl Drop for Batch {
    fn drop(&mut self) {
        let mut totals = lock(&TOTALS);
        if BATCHES.fetch_sub(1, std::sync::atomic::Ordering::Relaxed) == 1 {
            for kept in totals.get_or_insert_default().values_mut() {
                kept.dated = None;
            }
        }
    }
}

/// A trash's total before an item moves in, for [`took`].
pub(crate) struct Before {
    stamp: Option<Stamp>,
    total: u64,
}

pub fn used(root: &Path) -> u64 {
    before(root).total
}

/// [`used`], with the `files/` stamp the total is for.
pub(crate) fn before(root: &Path) -> Before {
    let Some(now) = stamp(root) else {
        return Before {
            stamp: None,
            total: 0,
        };
    };
    let mut totals = lock(&TOTALS);
    if let Some(kept) = totals.get_or_insert_default().get(root)
        && kept.stamp == now
    {
        return Before {
            stamp: Some(now),
            total: kept.total,
        };
    }
    drop(totals);
    let total = held(root).iter().map(|h| h.size).sum();
    Before {
        stamp: remember(root, total, None),
        total,
    }
}

/// Holds the lock every [`used`] takes until the guard drops.
#[cfg(test)]
pub(crate) fn stall_totals() -> impl Drop {
    lock(&TOTALS)
}

/// Keeps `total` and `dated` for `root`'s `files/` as it is now, and returns its stamp.
fn remember(root: &Path, total: u64, dated: Option<VecDeque<Dated>>) -> Option<Stamp> {
    let now = stamp(root)?;
    let kept = Kept {
        stamp: now,
        total,
        dated,
    };
    lock(&TOTALS)
        .get_or_insert_default()
        .insert(root.to_path_buf(), kept);
    Some(now)
}

/// The dated list is kept only when nothing else changed `files/` since `before`.
pub(crate) fn took(root: &Path, t: &crate::trash::Trashed, size: u64, before: Before) {
    let name = t.files.file_name();
    let bin = BinDir::open(root).ok();
    let st = bin
        .as_ref()
        .zip(name)
        .and_then(|(bin, name)| bin.stat(name));
    if let (Some(bin), Some(name), Some(st)) = (&bin, name, &st)
        && st.st_mode & libc::S_IFMT == libc::S_IFDIR
    {
        let mut sizes = read_dir_sizes(bin);
        sizes.insert(name.as_bytes().to_vec(), (size, info_mtime(root, name)));
        write_dir_sizes(bin, root, &sizes);
    }
    let kept = lock(&TOTALS).get_or_insert_default().remove(root);
    let dated = match (kept, name, st) {
        (
            Some(Kept {
                stamp,
                dated: Some(mut dated),
                ..
            }),
            Some(name),
            Some(st),
        ) if Some(stamp) == before.stamp => {
            let item = (
                t.deleted.unwrap_or(UNDATED),
                Held {
                    name: name.to_os_string(),
                    id: id(&st),
                    size,
                },
            );
            let at = dated.partition_point(|d| oldest_first(d, &item).is_lt());
            dated.insert(at, item);
            Some(dated)
        }
        _ => None,
    };
    remember(root, before.total.saturating_add(size), dated);
}

/// Drops the `directorysizes` line of `files`, an entry of a trash's `files/` that left it or lost
/// part of what it held, and the trash's cached total, so the next count walks it again.
pub(crate) fn gone(files: &Path) {
    let (Some(name), Some(root)) = (files.file_name(), files.parent().and_then(Path::parent))
    else {
        return;
    };
    lock(&TOTALS).get_or_insert_default().remove(root);
    let Ok(bin) = BinDir::open(root) else {
        return;
    };
    let mut sizes = read_dir_sizes(&bin);
    if sizes.remove(name.as_bytes()).is_some() {
        write_dir_sizes(&bin, root, &sizes);
    }
}

/// On a drive that stopped answering the clearing thread hangs, and no other is to join it.
static CLEARED: std::sync::Mutex<BTreeSet<PathBuf>> = std::sync::Mutex::new(BTreeSet::new());

/// A trash's place in [`CLEARED`] until dropped.
struct OnlyHere(PathBuf);

impl OnlyHere {
    fn begin(root: &Path) -> io::Result<OnlyHere> {
        match lock(&CLEARED).insert(root.into()) {
            true => Ok(OnlyHere(root.into())),
            false => Err(io::ErrorKind::WouldBlock.into()),
        }
    }
}

impl Drop for OnlyHere {
    fn drop(&mut self) {
        lock(&CLEARED).remove(&self.0);
    }
}

/// The only clearing of a trash, over all processes ([`BinDir::clear_alone`]).
pub(crate) struct Clearing {
    root: PathBuf,
    bin: BinDir,
    _alone: Locked,
    _here: OnlyHere,
}

impl Clearing {
    /// Erases what others left aside ([`BinDir::set_aside`]) first.
    /// `WouldBlock` while another runs.
    pub(crate) fn start(bins: &Bins, root: &Path) -> io::Result<Clearing> {
        if !bins.is_root(root) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{} is no trash of this session", root.display()),
            ));
        }
        let here = OnlyHere::begin(root)?;
        #[cfg(test)]
        while lock(&DEAD).contains(root) {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let bin = BinDir::open(root)?;
        let alone = bin.clear_alone()?;
        for (name, e) in bin.erase_left_aside() {
            let (name, root) = (name.display(), root.display());
            log::warn!("trash: could not erase all of {name}, out of {root}: {e}");
        }
        Ok(Clearing {
            root: root.to_path_buf(),
            bin,
            _alone: alone,
            _here: here,
        })
    }

    /// Erases the oldest items but `keep` until the trash holds at most `cap`; returns their
    /// `files/` paths. Each `look` takes some out ([`Room::take`]), then they are erased; it ends
    /// when `look` returns false or an erase fails.
    pub(crate) fn make_room(
        &self,
        cap: u64,
        keep: &OsStr,
        mut look: impl FnMut(&mut Room) -> bool,
    ) -> Vec<PathBuf> {
        let (root, bin) = (self.root.as_path(), &self.bin);
        let mut purged = Vec::new();
        if used(root) <= cap {
            return purged;
        }
        let seen = stamp(root);
        let kept = lock(&TOTALS).get_or_insert_default().remove(root);
        let (items, relisted) = match kept {
            Some(Kept {
                stamp,
                dated: Some(items),
                ..
            }) if Some(stamp) == seen => (items, false),
            _ => (dated(bin, root), true),
        };
        let mut room = Room {
            root,
            bin,
            cap,
            keep,
            used: items.iter().map(|(_, h)| h.size).sum(),
            items,
            at: 0,
            seen,
            whole: true,
            relisted,
            aside: Vec::new(),
        };
        let mut goes_on = true;
        while goes_on {
            goes_on = look(&mut room);
            for (files, aside) in room.aside.drain(..) {
                match bin.erase_aside(&aside) {
                    Ok(()) => log::info!("trash: made room by erasing {}", files.display()),
                    Err(e) => {
                        log::warn!("trash: could not erase all of {}: {e}", files.display());
                        goes_on = false;
                    }
                }
                purged.push(files);
            }
        }
        if !purged.is_empty() {
            let mut sizes = read_dir_sizes(bin);
            let lines = sizes.len();
            for name in purged.iter().filter_map(|files| files.file_name()) {
                sizes.remove(name.as_bytes());
            }
            if sizes.len() != lines {
                write_dir_sizes(bin, root, &sizes);
            }
        }
        // The list is kept only while it names every entry of `files/` as of the stamp; an entry
        // made in TOTALS while the purge ran means `files/` changed alongside it.
        let now = stamp(root);
        let whole = room.whole && now == room.seen;
        let mut totals = lock(&TOTALS);
        let batched = BATCHES.load(std::sync::atomic::Ordering::Relaxed) > 0;
        let totals = totals.get_or_insert_default();
        if totals.remove(root).is_none()
            && whole
            && let Some(now) = now
        {
            let kept = Kept {
                stamp: now,
                total: room.used,
                dated: batched.then_some(room.items),
            };
            totals.insert(root.to_path_buf(), kept);
        }
        purged
    }
}

/// Tests: the trashes whose drive does not answer.
#[cfg(test)]
pub(crate) static DEAD: std::sync::Mutex<BTreeSet<PathBuf>> =
    std::sync::Mutex::new(BTreeSet::new());

/// What a clearing has still to take out of a trash ([`Clearing::make_room`]).
pub(crate) struct Room<'a> {
    root: &'a Path,
    bin: &'a BinDir,
    cap: u64,
    keep: &'a OsStr,
    /// Oldest first, and the first of them that may go.
    items: VecDeque<Dated>,
    at: usize,
    used: u64,
    /// `files/`'s stamp after the list was taken or the last item went; a stamp that moves
    /// otherwise means another change, and the list is not kept.
    seen: Option<Stamp>,
    whole: bool,
    /// The list is this clearing's own, not one kept from before.
    relisted: bool,
    /// What went, by its `files/` path, with its name in `expunged/`, and is not erased yet.
    aside: Vec<(PathBuf, OsString)>,
}

impl Room<'_> {
    /// The `files/` path of the oldest item that may go; None once the trash is within its limit.
    pub(crate) fn oldest(&mut self) -> Option<PathBuf> {
        while self.used > self.cap {
            let (_, h) = self.items.get(self.at)?;
            if h.name == self.keep {
                self.at += 1;
                continue;
            }
            // `files/` can change without its stamp moving, within one timestamp tick: a name that
            // is now another file lists the trash again.
            if self.bin.stat(&h.name).map(|st| id(&st)) == Some(h.id) {
                return Some(self.root.join("files").join(&h.name));
            }
            if self.relisted {
                self.whole = false;
                return None;
            }
            self.seen = stamp(self.root);
            self.whole = true;
            self.items = dated(self.bin, self.root);
            self.used = self.items.iter().map(|(_, h)| h.size).sum();
            self.relisted = true;
            self.at = 0;
        }
        None
    }

    /// Takes [`Room::oldest`] out of the bin; false when it stays, for a mount in it or an error.
    pub(crate) fn take(&mut self) -> bool {
        let Some((_, h)) = self.items.get(self.at) else {
            return false;
        };
        let files = self.root.join("files").join(&h.name);
        self.whole &= stamp(self.root) == self.seen;
        let aside = refuse_mount_point(&files)
            .and_then(|()| refuse_holding_mount(&files))
            .and_then(|()| self.bin.set_aside(&h.name, |st| id(st) == h.id));
        self.seen = stamp(self.root);
        match aside {
            Ok(aside) => {
                self.used -= h.size;
                self.items.remove(self.at);
                self.aside.push((files, aside));
                true
            }
            Err(e) => {
                log::warn!("trash: {} stays in the bin: {e}", files.display());
                false
            }
        }
    }
}

pub fn too_big_text(name: &str) -> String {
    tr!("too-big-text", name = name)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TooBigStep<'a> {
    Ask(&'a Path),
    /// Each item kept in the batch, with what happens to it. An item answered No is left out, and
    /// stays where it is.
    Done(Vec<(PathBuf, Plan)>),
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Yes,
    YesToAll,
    No,
    /// Stop: nothing is deleted.
    Cancel,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TooBig {
    paths: Vec<PathBuf>,
    plans: Vec<Plan>,
    answers: Vec<Option<bool>>,
    cancelled: bool,
}

impl TooBig {
    /// A trashed item too big for its bin is asked about.
    pub fn new(paths: Vec<PathBuf>, plans: Vec<Plan>) -> TooBig {
        let answers = vec![None; paths.len()];
        TooBig {
            paths,
            plans,
            answers,
            cancelled: false,
        }
    }

    pub fn many(&self) -> bool {
        self.paths.len() > 1
    }

    fn big(&self, i: usize) -> bool {
        matches!(self.plans[i], Plan::Trash(Some(m)) if m.too_big())
    }

    fn next(&self) -> Option<usize> {
        (0..self.paths.len()).find(|&i| self.big(i) && self.answers[i].is_none())
    }

    pub fn step(&self) -> TooBigStep<'_> {
        if self.cancelled {
            return TooBigStep::Cancelled;
        }
        if let Some(i) = self.next() {
            return TooBigStep::Ask(&self.paths[i]);
        }
        TooBigStep::Done(
            self.paths
                .iter()
                .enumerate()
                .filter_map(|(i, p)| match (self.big(i), self.answers[i]) {
                    (false, _) => Some((p.clone(), self.plans[i])),
                    (true, Some(true)) => Some((p.clone(), Plan::Erase)),
                    (true, _) => None,
                })
                .collect(),
        )
    }

    pub fn answer(&mut self, a: Answer) {
        let Some(i) = self.next().filter(|_| !self.cancelled) else {
            return;
        };
        match a {
            Answer::Cancel => self.cancelled = true,
            Answer::No => self.answers[i] = Some(false),
            Answer::Yes => self.answers[i] = Some(true),
            Answer::YesToAll => {
                for j in i..self.paths.len() {
                    if self.big(j) {
                        self.answers[j] = Some(true);
                    }
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fate {
    Recycle,
    NoBin,
    RemoveImmediately,
    /// Already inside a Recycle Bin, browsed as a plain folder: Delete erases it.
    InBin,
}

/// What a Delete's box says ahead of its question about the items it erases.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinLack {
    /// Nothing: every item is recycled, or every one is erased as asked or as its drive is set.
    None,
    /// `kept` items are recycled and the rest erased: `lacking` for want of a Recycle Bin, `in_bin`
    /// as already in one.
    Some {
        lacking: usize,
        in_bin: usize,
        kept: usize,
    },
    /// Every item is erased, and at least one has no Recycle Bin.
    All,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeleteMode {
    /// Per item, in the order of the fates: erased rather than sent to its Recycle Bin.
    pub erase: Vec<bool>,
    pub ask: bool,
    pub no_bin: BinLack,
    /// [`crate::trash::Bins::unread`], for the question to tell ([`DeleteMode::lead`]).
    pub unread: Option<String>,
}

impl DeleteMode {
    /// `text`, the question put to the person, led by why the settings could not be read.
    pub fn lead(&self, text: String) -> String {
        let Some(unread) = &self.unread else {
            return text;
        };
        lock(&TOLD).insert(crate::configfile::path());
        tr!(
            "delete-prompt-lead",
            lead = unread.as_str(),
            question = text.as_str()
        )
    }

    pub fn erases_all(&self) -> bool {
        self.erase.iter().all(|e| *e)
    }

    pub fn erases(&self) -> bool {
        self.erase.iter().any(|e| *e)
    }
}

/// Shift+Delete (`shift`) erases, asking unless the prompt (`confirm`) is off. Delete recycles each
/// item that can be and erases the rest; it asks unless the prompt is off, and always when an item
/// has no Recycle Bin or is already in one.
pub fn delete_mode(confirm: bool, fates: &[Fate], shift: bool) -> DeleteMode {
    if shift {
        return DeleteMode {
            erase: vec![true; fates.len()],
            ask: confirm,
            no_bin: BinLack::None,
            unread: None,
        };
    }
    let erase: Vec<bool> = fates.iter().map(|f| *f != Fate::Recycle).collect();
    let kept = erase.iter().filter(|e| !**e).count();
    let lacking = fates.contains(&Fate::NoBin);
    let in_bin = fates.contains(&Fate::InBin);
    let no_bin = match kept {
        k if k == fates.len() => BinLack::None,
        0 if lacking => BinLack::All,
        0 => BinLack::None,
        kept => {
            let in_bin = fates.iter().filter(|f| **f == Fate::InBin).count();
            BinLack::Some {
                lacking: fates.len() - kept - in_bin,
                in_bin,
                kept,
            }
        }
    };
    DeleteMode {
        erase,
        ask: confirm || lacking || in_bin,
        no_bin,
        unread: None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfirmKind {
    File,
    Folder,
    Multiple,
}

impl ConfirmKind {
    pub fn of(count: usize, is_dir: bool) -> ConfirmKind {
        match (count, is_dir) {
            (1, true) => ConfirmKind::Folder,
            (1, false) => ConfirmKind::File,
            _ => ConfirmKind::Multiple,
        }
    }
}

#[derive(Clone, Copy)]
enum Wording {
    Recycle,
    /// Removes, saying no more: some items go to a Recycle Bin, or Undo may bring them back.
    Remove,
    /// Removes for good, and says "permanently".
    ForGood,
}

fn delete_title(kind: ConfirmKind) -> String {
    match kind {
        ConfirmKind::File => tr!("delete-file-title"),
        ConfirmKind::Folder => tr!("delete-folder-title"),
        ConfirmKind::Multiple => tr!("delete-multiple-title"),
    }
}

fn delete_question(kind: ConfirmKind, name: &str, count: usize, wording: Wording) -> String {
    match (kind, wording) {
        (ConfirmKind::File, Wording::Recycle) => tr!("delete-file-recycle", name = name),
        (ConfirmKind::File, Wording::Remove) => tr!("delete-file-erase", name = name),
        (ConfirmKind::File, Wording::ForGood) => tr!("delete-file-erase-for-good", name = name),
        (ConfirmKind::Folder, Wording::Recycle) => tr!("delete-folder-recycle", name = name),
        (ConfirmKind::Folder, Wording::Remove) => tr!("delete-folder-erase", name = name),
        (ConfirmKind::Folder, Wording::ForGood) => {
            tr!("delete-folder-erase-for-good", name = name)
        }
        (ConfirmKind::Multiple, Wording::Recycle) => {
            tr!("delete-multiple-recycle", count = count)
        }
        (ConfirmKind::Multiple, Wording::Remove) => tr!("delete-multiple-erase", count = count),
        (ConfirmKind::Multiple, Wording::ForGood) => {
            tr!("delete-multiple-erase-for-good", count = count)
        }
    }
}

/// The caption and question; `name` is the lone item's. `erase` removes rather than recycles;
/// unless some items still go to a Recycle Bin the question says "permanently". `no_bin` leads with
/// which items are erased and why.
pub fn delete_prompt(
    kind: ConfirmKind,
    name: &str,
    count: usize,
    erase: bool,
    no_bin: BinLack,
) -> (String, String) {
    let wording = match (erase, no_bin) {
        (_, BinLack::All) => Wording::ForGood,
        (false, _) => Wording::Recycle,
        (true, BinLack::Some { .. }) => Wording::Remove,
        (true, BinLack::None) => Wording::ForGood,
    };
    let (title, question) = (
        delete_title(kind),
        delete_question(kind, name, count, wording),
    );
    let lead = match (no_bin, kind) {
        (BinLack::None, _) => return (title, question),
        (
            BinLack::Some {
                lacking,
                in_bin,
                kept,
            },
            _,
        ) => {
            let lacking = (lacking > 0).then(|| tr!("delete-no-bin-some", erased = lacking));
            let in_bin = (in_bin > 0).then(|| tr!("delete-in-bin-some", erased = in_bin));
            let kept = tr!("delete-kept-some", kept = kept);
            (lacking.into_iter().chain(in_bin))
                .rev()
                .fold(kept, |then, first| {
                    tr!(
                        "delete-lead-join",
                        first = first.as_str(),
                        then = then.as_str()
                    )
                })
        }
        (BinLack::All, ConfirmKind::File | ConfirmKind::Folder) => tr!("delete-no-bin-one"),
        (BinLack::All, ConfirmKind::Multiple) => tr!("delete-no-bin-all"),
    };
    (
        title,
        tr!(
            "delete-prompt-lead",
            lead = lead.as_str(),
            question = question.as_str()
        ),
    )
}

/// The caption and question; `name` is the lone item's. A plain removal, which Undo takes back, led
/// by why Undo cannot when it cannot ([`crate::zipwrite::delete_undo`]).
pub fn zip_delete_prompt(
    kind: ConfirmKind,
    name: &str,
    count: usize,
    no_undo: Option<&crate::zipwrite::NoUndo>,
) -> (String, String) {
    let (title, question) = (
        delete_title(kind),
        delete_question(kind, name, count, Wording::Remove),
    );
    let Some(no_undo) = no_undo else {
        return (title, question);
    };
    let lead = no_undo.why();
    (
        title,
        tr!(
            "delete-prompt-lead",
            lead = lead.as_str(),
            question = question.as_str()
        ),
    )
}

pub fn label(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn a_rule_caps_its_share_of_the_drive() {
        let r = |max_percent| Rule {
            remove_immediately: false,
            max_percent,
        };
        assert_eq!(r(10).cap(1_000_000), 100_000);
        assert_eq!(r(1).cap(64 << 20), 671_088);
        assert_eq!(r(0).cap(1 << 40), 0);
        assert_eq!(r(100).cap(u64::MAX), u64::MAX, "no overflow");
        assert_eq!(r(250).cap(1000), 1000, "past 100% is the whole drive");
    }

    #[test]
    fn the_config_round_trips_and_keeps_the_rest_of_the_file() {
        let text = "# mine\n[appearance]\ninterface = \"glass\"\n";
        let mut p = Policy {
            confirm: false,
            independent: true,
            ..Policy::default()
        };
        p.global.max_percent = 7;
        p.drives.insert(HOME.into(), Rule::default());
        p.drives.insert(
            "5A1F-33C2".into(),
            Rule {
                remove_immediately: true,
                max_percent: 1,
            },
        );
        let out = p.write(text).unwrap();
        assert!(out.starts_with(text), "{out}");
        assert!(out.contains("[recycle_bin.drives.home]"), "{out}");
        assert!(out.contains("[recycle_bin.drives.5A1F-33C2]"), "{out}");
        assert_eq!(Policy::parse(&out).as_ref(), Ok(&p));
        assert_eq!(p.write(&out).unwrap(), out);
        p.drives.clear();
        let out = p.write(&out).unwrap();
        assert!(!out.contains("drives"), "{out}");
        assert_eq!(Policy::parse(&out), Ok(p));
    }

    #[test]
    fn a_missing_key_keeps_its_default_and_a_wrong_value_is_refused() {
        let read = |t: &str| Policy::parse(t).unwrap();
        assert_eq!(read(""), Policy::default());
        let p = read(
            "[recycle_bin]\nmax_percent = 400\n\
             [recycle_bin.drives.home]\nremove_immediately = true\n",
        );
        assert!(p.confirm);
        assert_eq!(p.global.max_percent, 100);
        assert_eq!(p.older_than_days, 0, "off unless set");
        let days = |t: &str| read(&format!("[recycle_bin]\nolder_than_days = {t}\n"));
        assert_eq!(days("30").older_than_days, 30);
        assert_eq!(days("-4").older_than_days, 0);
        assert_eq!(days("99999").older_than_days, MAX_DAYS);
        assert_eq!(read(&days("30").write("").unwrap()), days("30"));
        assert_eq!(
            p.drives[HOME],
            Rule {
                remove_immediately: true,
                max_percent: 100,
            },
            "a drive's missing key is the global one"
        );
        for (text, why) in [
            ("a = 1\nnot toml [", "line 2 is not valid"),
            ("recycle_bin = 3", "the value of recycle_bin is not valid"),
            (
                "[recycle_bin]\nconfirm = 3",
                "the value of confirm is not valid",
            ),
            (
                "[recycle_bin]\nmax_percent = \"50\"",
                "the value of max_percent is not valid",
            ),
            (
                "[recycle_bin]\nolder_than_days = 1.5",
                "the value of older_than_days is not valid",
            ),
            (
                "[recycle_bin.drives]\nhome = 3",
                "the value of home is not valid",
            ),
        ] {
            assert_eq!(Policy::parse(text), Err(why.to_string()), "{text}");
        }
    }

    #[test]
    fn settings_that_cannot_be_read_give_way_to_the_defaults_whatever_was_read_before() {
        let t = tempfile::tempdir().unwrap();
        let _bin = crate::trash::TempBin::at(t.path());
        let config = t.path().join("config.toml");
        let harsh = "[recycle_bin]\nremove_immediately = true\nconfirm = false\n";
        let unread = |why: &str| {
            let unread = format!(
                "The Recycle Bin settings in config.toml cannot be read: {why}. Until they can be \
                 read, Delete always asks, and nothing in the Recycle Bin is erased to make room."
            );
            (Policy::default(), Some(unread))
        };
        assert_eq!(Policy::current(), (Policy::default(), None), "no file");
        for (text, why) in [
            ("[recycle_bin\n", "line 1 is not valid"),
            ("", "the file is empty"),
            (" \n\n", "the file is empty"),
        ] {
            fs::write(&config, harsh).unwrap();
            assert_eq!(Policy::current(), (Policy::parse(harsh).unwrap(), None));
            fs::write(&config, text).unwrap();
            assert_eq!(Policy::current(), unread(why), "{text:?}");
        }
        fs::remove_file(&config).unwrap();
        fs::create_dir(&config).unwrap();
        assert!(Policy::current().1.is_some(), "a folder");
        fs::remove_dir(&config).unwrap();
        std::os::unix::fs::symlink(t.path().join("unplugged"), &config).unwrap();
        assert!(Policy::current().1.is_some(), "a link that leads nowhere");
    }

    #[test]
    fn a_set_config_path_is_the_one_load_reads() {
        use crate::configfile::{path, set_path};
        let t = tempfile::tempdir().unwrap();
        let _bin = crate::trash::TempBin::at(t.path());
        let file = t.path().join("set.toml");
        fs::write(&file, "[recycle_bin]\nconfirm = false\n").unwrap();
        set_path(Some(file.clone()));
        let (named, set) = (path(), Policy::current().0);
        set_path(Some(t.path().join("missing.toml")));
        let missing = Policy::current().0;
        set_path(None);
        assert_eq!(named, file);
        assert!(!set.confirm, "the set file's [recycle_bin]");
        assert_eq!(missing, Policy::default(), "a missing file: the defaults");
        assert_ne!(path(), file, "None: the real path again");
    }

    #[test]
    fn drives_follow_their_own_rule_only_when_independent() {
        let mut p = Policy::default();
        let own = Rule {
            remove_immediately: true,
            max_percent: 3,
        };
        p.drives.insert("stick".into(), own);
        assert_eq!(p.rule("stick"), Rule::default());
        p.independent = true;
        assert_eq!(p.rule("stick"), own);
        assert_eq!(p.rule("other"), p.global, "no entry: the global rule");
    }

    #[test]
    fn a_drive_is_keyed_by_its_uuid_link_else_its_mount_point() {
        let t = tempfile::tempdir().unwrap();
        let dev = t.path().join("sdb1");
        fs::write(&dev, "").unwrap();
        let links = t.path().join("by-uuid");
        fs::create_dir(&links).unwrap();
        std::os::unix::fs::symlink("../sdb1", links.join("5A1F-33C2")).unwrap();
        assert_eq!(
            uuid_in(&links, dev.to_str().unwrap()).as_deref(),
            Some("5A1F-33C2")
        );
        assert_eq!(uuid_in(&links, "tmpfs"), None);
        assert_eq!(
            drive_key("tmpfs", Path::new("/run/media/u/STICK")),
            "/run/media/u/STICK"
        );
    }

    #[test]
    fn item_size_sums_a_folder_and_stops_past_the_limit() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path().join("d");
        fs::create_dir_all(d.join("sub")).unwrap();
        fs::write(d.join("a"), [0u8; 100]).unwrap();
        fs::write(d.join("sub/b"), [0u8; 50]).unwrap();
        std::os::unix::fs::symlink("/usr", d.join("link")).unwrap();
        let link = fs::symlink_metadata(d.join("link")).unwrap().len();
        assert_eq!(item_size(&d, u64::MAX).unwrap(), 150 + link);
        assert!(item_size(&d, 10).unwrap() > 10);
        assert_eq!(item_size(&d.join("a"), 0).unwrap(), 100);
        assert!(item_size(&d.join("gone"), 0).is_err());
    }

    fn put(root: &Path, name: &str, size: usize, date: &str, dir: bool) {
        fs::create_dir_all(root.join("files")).unwrap();
        fs::create_dir_all(root.join("info")).unwrap();
        let files = root.join("files").join(name);
        if dir {
            fs::create_dir(&files).unwrap();
            fs::write(files.join("inner"), vec![0u8; size]).unwrap();
        } else {
            fs::write(&files, vec![0u8; size]).unwrap();
        }
        fs::write(
            root.join(format!("info/{name}.trashinfo")),
            format!("[Trash Info]\nPath=/x/{name}\nDeletionDate={date}\n"),
        )
        .unwrap();
    }

    #[test]
    fn used_counts_files_and_keeps_folder_sizes_in_directorysizes() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("Trash");
        put(&root, "a.txt", 10, "2026-01-01T00:00:00", false);
        put(&root, "My Dir", 20, "2026-01-02T00:00:00", true);
        assert_eq!(used(&root), 30);
        let sizes = fs::read_to_string(root.join("directorysizes")).unwrap();
        let line = sizes.lines().next().unwrap();
        assert!(line.starts_with("20 "), "{sizes}");
        assert!(line.ends_with(" My%20Dir"), "{sizes}");
        assert_eq!(sizes.lines().count(), 1, "files have no line");

        let mtime = info_mtime(&root, OsStr::new("My Dir"));
        fs::write(
            root.join("directorysizes"),
            format!("999 {mtime} My%20Dir\n7 1 Gone\n"),
        )
        .unwrap();
        // Forget this trash's total only: tests running alongside keep
        // theirs in the same map.
        TOTALS.lock().unwrap().get_or_insert_default().remove(&root);
        assert_eq!(used(&root), 1009);
        assert_eq!(
            fs::read_to_string(root.join("directorysizes")).unwrap(),
            format!("999 {mtime} My%20Dir\n"),
            "a folder no longer in the trash loses its line"
        );
    }

    #[test]
    fn used_keeps_its_total_until_files_changes() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("Trash");
        put(&root, "a", 10, "2026-01-01T00:00:00", false);
        assert_eq!(used(&root), 10);
        // Growing a file in place leaves files/ as it was: the kept total.
        fs::write(root.join("files/a"), [0u8; 40]).unwrap();
        assert_eq!(used(&root), 10);
        put(&root, "b", 5, "2026-01-01T00:00:00", false);
        assert_eq!(used(&root), 45);
        assert_eq!(used(&t.path().join("none")), 0);
    }

    #[test]
    fn make_room_erases_the_oldest_items_but_the_new_one_until_it_fits() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("Trash");
        put(&root, "newest", 30, "2026-03-01T00:00:00", false);
        put(&root, "oldest", 30, "2026-01-01T00:00:00", true);
        put(&root, "middle", 30, "2026-02-01T00:00:00", false);
        put(&root, "undated", 1, "garbage", false);
        put(&root, "new", 40, "2025-12-01T00:00:00", false);

        // 131 held, cap 71: 60 gone, the undated one and the new one kept.
        let purged = make_room(&root, 71, OsStr::new("new"), |_| true);
        assert_eq!(
            purged,
            [root.join("files/oldest"), root.join("files/middle")]
        );
        for name in ["oldest", "middle"] {
            assert!(!root.join("files").join(name).exists());
            assert!(!root.join(format!("info/{name}.trashinfo")).exists());
        }
        assert!(
            !fs::read_to_string(root.join("directorysizes"))
                .unwrap()
                .contains("oldest"),
            "the erased folder loses its line"
        );
        for name in ["undated", "newest", "new"] {
            assert!(root.join("files").join(name).exists());
        }
        assert_eq!(used(&root), 71);

        assert!(make_room(&root, 71, OsStr::new("new"), |_| true).is_empty());
    }

    #[test]
    fn make_room_lists_again_when_a_kept_name_is_another_item() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("Trash");
        put(&root, "a", 30, "2026-01-01T00:00:00", false);
        put(&root, "b", 30, "2026-02-01T00:00:00", false);
        put(&root, "c", 30, "2026-03-01T00:00:00", false);
        let _batch = batch();
        assert_eq!(
            make_room(&root, 60, OsStr::new(""), |_| true),
            [root.join("files/a")]
        );

        // Another program puts a newer item in place of b within the same timestamp tick.
        fs::write(root.join("files/b.new"), [0u8; 30]).unwrap();
        fs::rename(root.join("files/b.new"), root.join("files/b")).unwrap();
        fs::write(
            root.join("info/b.trashinfo"),
            "[Trash Info]\nPath=/x/b\nDeletionDate=2026-04-01T00:00:00\n",
        )
        .unwrap();
        let now = stamp(&root).unwrap();
        let mut totals = TOTALS.lock().unwrap();
        let kept = totals.get_or_insert_default().get_mut(&root).unwrap();
        assert!(kept.dated.is_some(), "the purge kept its list");
        kept.stamp = now;
        drop(totals);

        assert_eq!(
            make_room(&root, 30, OsStr::new(""), |_| true),
            [root.join("files/c")]
        );
        assert!(root.join("files/b").exists(), "the newer b is kept");
        assert_eq!(used(&root), 30);
    }

    fn make_room(
        root: &Path,
        cap: u64,
        keep: &OsStr,
        mut may_go: impl FnMut(&Path) -> bool,
    ) -> Vec<PathBuf> {
        let clearing = Clearing::start(&Bins::new(root.into(), Vec::new()), root).unwrap();
        clearing.make_room(cap, keep, |room| {
            room.oldest().is_some_and(|files| may_go(&files)) && room.take()
        })
    }

    /// Two items of 40 bytes, `a` the older, in a trash that may hold 30.
    fn two_items() -> (tempfile::TempDir, PathBuf) {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("Trash");
        put(&root, "a", 40, "2026-01-01T00:00:00", false);
        put(&root, "b", 40, "2026-01-02T00:00:00", true);
        (t, root)
    }

    fn kids(dir: PathBuf) -> Vec<String> {
        let mut all: Vec<_> = (std::fs::read_dir(dir).unwrap())
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        all.sort();
        all
    }

    #[test]
    fn a_job_that_starts_while_room_is_made_keeps_every_later_item_with_its_record() {
        let (_t, root) = two_items();
        let mut asked = 0;
        let purged = make_room(&root, 30, OsStr::new(""), |_| {
            asked += 1;
            asked == 1
        });
        assert_eq!(purged, [root.join("files/a")]);
        assert_eq!(kids(root.join("files")), ["b"]);
        assert_eq!(kids(root.join("info")), ["b.trashinfo"]);
    }

    #[test]
    fn what_a_killed_purge_left_goes_with_the_next_one_and_with_an_empty() {
        for empty in [false, true] {
            let (_t, root) = two_items();
            let bin = BinDir::open(&root).unwrap();
            bin.set_aside(OsStr::new("b"), |_| true).unwrap();
            assert_eq!(kids(root.join("files")), ["a"]);
            assert_eq!(kids(root.join("info")), ["a.trashinfo"]);
            assert_eq!(kids(root.join("expunged")).len(), 1);
            if empty {
                assert_eq!(crate::trash::empty_in(&root).unwrap(), 1);
                assert!(kids(root.join("files")).is_empty());
            } else {
                make_room(&root, 1 << 20, OsStr::new(""), |_| false);
                let left = kids(root.join("files"));
                assert_eq!(left, ["a"], "a trash within its limit too");
            }
            assert!(kids(root.join("expunged")).is_empty());
        }
    }

    #[test]
    fn a_home_trash_whose_files_lie_on_another_drive_keeps_its_items_whole() {
        let (t, far) = crate::testfs::two_drives();
        let root = t.path().join("Trash");
        fs::create_dir(&root).unwrap();
        std::os::unix::fs::symlink(far.path(), root.join("files")).unwrap();
        put(&root, "a", 40, "2026-01-01T00:00:00", true);
        put(&root, "b", 40, "2026-01-02T00:00:00", true);
        let purged = make_room(&root, 60, OsStr::new(""), |_| true);
        assert!(purged.is_empty(), "nothing moves from there to expunged/");
        assert_eq!(kids(root.join("files")), ["a", "b"]);
        assert_eq!(kids(root.join("info")), ["a.trashinfo", "b.trashinfo"]);
    }

    #[test]
    fn an_item_that_took_the_name_of_an_erased_one_stays() {
        let (_t, root) = two_items();
        let bin = BinDir::open(&root).unwrap();
        bin.set_aside(OsStr::new("a"), |_| true).unwrap();
        put(&root, "a", 5, "2026-01-03T00:00:00", false);
        make_room(&root, 1 << 20, OsStr::new(""), |_| false);
        assert_eq!(kids(root.join("files")), ["a", "b"]);
        assert_eq!(kids(root.join("info")), ["a.trashinfo", "b.trashinfo"]);
        let other = bin.set_aside(OsStr::new("a"), |_| false);
        assert!(other.is_err(), "not the item that was listed");
        assert_eq!(kids(root.join("files")), ["a", "b"]);
    }

    #[test]
    fn a_purge_goes_into_folders_without_write_permission_and_an_empty_names_what_stays() {
        use std::os::unix::fs::PermissionsExt;
        let (_t, root) = two_items();
        let locked = |of: &Path| fs::set_permissions(of, PermissionsExt::from_mode(0o555)).unwrap();
        fs::create_dir(root.join("files/b/in")).unwrap();
        fs::write(root.join("files/b/in/x"), "x").unwrap();
        locked(&root.join("files/b/in"));
        let bin = BinDir::open(&root).unwrap();
        let aside = bin.set_aside(OsStr::new("b"), |_| true).unwrap();
        // Another program that takes the permission away again.
        let inner = root.join("expunged").join(aside).join("in");
        crate::ops::LISTED.set(Some(Box::new(move |name| {
            if name == "in" {
                locked(&inner);
            }
        })));
        let said = crate::trash::empty_in(&root).unwrap_err().to_string();
        crate::ops::LISTED.set(None);
        assert!(said.contains("/in/x"), "{said}");
        assert!(kids(root.join("files")).is_empty());
        assert_eq!(crate::trash::empty_in(&root).unwrap(), 0);
        assert!(kids(root.join("expunged")).is_empty());
    }

    #[test]
    fn an_empty_counts_an_item_that_a_purge_took_meanwhile_as_gone() {
        let (_t, root) = two_items();
        let (from, to) = (root.join("files/b"), root.join("b"));
        crate::ops::LISTED.set(Some(Box::new(move |_| fs::rename(&from, &to).unwrap())));
        let emptied = crate::trash::empty_in(&root);
        crate::ops::LISTED.set(None);
        assert_eq!(emptied.unwrap(), 2);
        assert!(kids(root.join("info")).is_empty());
    }

    #[test]
    fn too_big_asks_in_order_and_yes_to_all_answers_the_rest() {
        let p = |s: &str| PathBuf::from(s);
        let paths = vec![p("a"), p("big1"), p("b"), p("big2"), p("big3")];
        let fits = Some(Measured::unstamped(1, 2));
        let big = Some(Measured::unstamped(3, 2));
        let measured: Vec<Plan> = [fits, big, None, big, big].map(Plan::Trash).to_vec();
        let mut q = TooBig::new(paths.clone(), measured.clone());
        assert!(q.many());
        assert_eq!(q.step(), TooBigStep::Ask(Path::new("big1")));
        q.answer(Answer::No);
        assert_eq!(q.step(), TooBigStep::Ask(Path::new("big2")));
        q.answer(Answer::YesToAll);
        assert_eq!(
            q.step(),
            TooBigStep::Done(vec![
                (p("a"), Plan::Trash(fits)),
                (p("b"), Plan::Trash(None)),
                (p("big2"), Plan::Erase),
                (p("big3"), Plan::Erase),
            ])
        );

        let mut q = TooBig::new(paths.clone(), measured.clone());
        q.answer(Answer::Yes);
        q.answer(Answer::Cancel);
        assert_eq!(q.step(), TooBigStep::Cancelled);
        q.answer(Answer::Yes);
        assert_eq!(q.step(), TooBigStep::Cancelled);

        let mut one = TooBig::new(vec![p("big")], vec![Plan::Trash(big)]);
        assert!(!one.many());
        one.answer(Answer::Yes);
        assert_eq!(one.step(), TooBigStep::Done(vec![(p("big"), Plan::Erase)]));
    }

    #[test]
    fn a_delete_prompt_over_1234_items_prints_no_digit_group() {
        let (_, text) = delete_prompt(ConfirmKind::Multiple, "", 1234, true, BinLack::None);
        assert_eq!(
            text,
            "Are you sure you want to permanently delete these 1234 items?"
        );
    }

    #[test]
    fn the_delete_prompts_read_as_expected() {
        use ConfirmKind::*;
        let p = |kind, name, count, erase, no_bin| delete_prompt(kind, name, count, erase, no_bin);
        let some = |lacking, in_bin, kept| BinLack::Some {
            lacking,
            in_bin,
            kept,
        };
        let same = |(title, text): (String, String), want: (&str, &str)| {
            assert_eq!((title.as_str(), text.as_str()), want);
        };
        same(
            p(File, "notes.txt", 1, false, BinLack::None),
            (
                "Confirm File Delete",
                "Are you sure you want to send 'notes.txt' to the Recycle Bin?",
            ),
        );
        same(
            p(File, "notes.txt", 1, true, BinLack::None),
            (
                "Confirm File Delete",
                "Are you sure you want to permanently delete 'notes.txt'?",
            ),
        );
        same(
            p(Folder, "Reports", 1, false, BinLack::None),
            (
                "Confirm Folder Delete",
                "Are you sure you want to remove the folder 'Reports' and move all its contents \
                 to the Recycle Bin?",
            ),
        );
        same(
            p(Folder, "Reports", 1, true, BinLack::None),
            (
                "Confirm Folder Delete",
                "Are you sure you want to permanently remove the folder 'Reports' and all its \
                 contents?",
            ),
        );
        same(
            p(Multiple, "", 4, false, BinLack::None),
            (
                "Confirm Multiple File Delete",
                "Are you sure you want to send these 4 items to the Recycle Bin?",
            ),
        );
        same(
            p(Multiple, "", 4, true, BinLack::None),
            (
                "Confirm Multiple File Delete",
                "Are you sure you want to permanently delete these 4 items?",
            ),
        );
        same(
            p(File, "d.txt", 1, true, BinLack::All),
            (
                "Confirm File Delete",
                "This drive has no Recycle Bin. Are you sure you want to permanently delete \
                 'd.txt'?",
            ),
        );
        same(
            p(Folder, "Reports", 1, true, BinLack::All),
            (
                "Confirm Folder Delete",
                "This drive has no Recycle Bin. Are you sure you want to permanently remove \
                 the folder 'Reports' and all its contents?",
            ),
        );
        same(
            p(Multiple, "", 3, true, BinLack::All),
            (
                "Confirm Multiple File Delete",
                "None of these items can go to the Recycle Bin. Are you sure you want to \
                 permanently delete these 3 items?",
            ),
        );
        same(
            p(Multiple, "", 3, true, some(1, 0, 2)),
            (
                "Confirm Multiple File Delete",
                "1 of these items cannot go to the Recycle Bin and will be deleted permanently. \
                 The other 2 go to the Recycle Bin. Are you sure you want to delete these 3 \
                 items?",
            ),
        );
        same(
            p(Multiple, "", 2, true, some(0, 1, 1)),
            (
                "Confirm Multiple File Delete",
                "1 of these items is already in the Recycle Bin and will be deleted permanently. \
                 The other one goes to the Recycle Bin. Are you sure you want to delete these 2 \
                 items?",
            ),
        );
        same(
            p(Multiple, "", 4, true, some(1, 1, 2)),
            (
                "Confirm Multiple File Delete",
                "1 of these items cannot go to the Recycle Bin and will be deleted permanently. \
                 1 of these items is already in the Recycle Bin and will be deleted permanently. \
                 The other 2 go to the Recycle Bin. Are you sure you want to delete these 4 \
                 items?",
            ),
        );
        same(
            p(Multiple, "", 1235, true, some(1234, 0, 1)),
            (
                "Confirm Multiple File Delete",
                "1234 of these items cannot go to the Recycle Bin and will be deleted \
                 permanently. The other one goes to the Recycle Bin. Are you sure you want to \
                 delete these 1235 items?",
            ),
        );
    }

    #[test]
    fn one_entry_is_a_file_or_a_folder_and_more_are_multiple() {
        assert_eq!(ConfirmKind::of(1, false), ConfirmKind::File);
        assert_eq!(ConfirmKind::of(1, true), ConfirmKind::Folder);
        assert_eq!(ConfirmKind::of(3, true), ConfirmKind::Multiple);
        assert_eq!(ConfirmKind::of(0, false), ConfirmKind::Multiple);
    }

    #[test]
    fn delete_mode_erases_only_what_cannot_be_recycled_and_asks_as_set() {
        use Fate::*;
        let m = |erase: &[bool], ask, no_bin| DeleteMode {
            erase: erase.to_vec(),
            ask,
            no_bin,
            unread: None,
        };
        assert_eq!(
            delete_mode(true, &[Recycle], false),
            m(&[false], true, BinLack::None)
        );
        assert_eq!(
            delete_mode(false, &[Recycle], false),
            m(&[false], false, BinLack::None)
        );
        assert_eq!(
            delete_mode(false, &[RemoveImmediately], false),
            m(&[true], false, BinLack::None),
            "a drive set to remove immediately erases without the lead"
        );
        let some = |lacking, in_bin, kept| BinLack::Some {
            lacking,
            in_bin,
            kept,
        };
        assert_eq!(
            delete_mode(false, &[Recycle, RemoveImmediately], false),
            m(&[false, true], false, some(1, 0, 1)),
        );
        assert_eq!(
            delete_mode(false, &[Recycle, NoBin, Recycle], false),
            m(&[false, true, false], true, some(1, 0, 2)),
            "an erase the settings did not choose asks even with the prompt off"
        );
        assert_eq!(
            delete_mode(false, &[Recycle, Recycle, InBin, NoBin], false),
            m(&[false, false, true, true], true, some(1, 1, 2)),
            "an item already in a bin is counted apart from one that cannot go to one"
        );
        assert_eq!(
            delete_mode(false, &[Recycle, InBin], false),
            m(&[false, true], true, some(0, 1, 1)),
        );
        assert_eq!(
            delete_mode(false, &[NoBin, RemoveImmediately], false),
            m(&[true, true], true, BinLack::All)
        );
        assert_eq!(
            delete_mode(false, &[InBin], false),
            m(&[true], true, BinLack::None),
            "an item already in a bin is erased with a plain question, even with the prompt off"
        );
        assert_eq!(
            delete_mode(true, &[Recycle], true),
            m(&[true], true, BinLack::None)
        );
        assert_eq!(
            delete_mode(false, &[NoBin, Recycle], true),
            m(&[true, true], false, BinLack::None)
        );
    }

    #[test]
    fn too_big_never_asks_about_an_item_planned_for_erasing() {
        let p = |s: &str| PathBuf::from(s);
        let big = Some(Measured::unstamped(3, 2));
        let plans = vec![Plan::Trash(None), Plan::Erase, Plan::Trash(big)];
        let mut q = TooBig::new(vec![p("a"), p("remote"), p("big")], plans);
        assert_eq!(q.step(), TooBigStep::Ask(Path::new("big")));
        q.answer(Answer::No);
        assert_eq!(
            q.step(),
            TooBigStep::Done(vec![
                (p("a"), Plan::Trash(None)),
                (p("remote"), Plan::Erase),
            ])
        );
    }
}
