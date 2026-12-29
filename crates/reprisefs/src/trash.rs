//! The freedesktop trash: `$XDG_DATA_HOME/Trash` and per-drive `$topdir/.Trash/$uid` or
//! `.Trash-$uid` ([`Bins`]). Per-drive rules and caps are [`crate::bincap`]'s.

use reprisebus::mutex::lock;
use reprisekit::tr;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::ffi::OsString;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use crate::bincap::{self, Fate, Policy, Rule};
use crate::bindir::{self, BinDir};
use crate::locale;
use crate::ops::{
    Held, LeftOut, Stayed, Target, Why, build_dir, refuse_holding_mount, refuse_mount_point,
};
use crate::places;
use crate::progress::Meter;
use crate::replace::Replacing;
use crate::undo::{About, Filled, SharedUndo, Undoable};

mod unmerge;
pub use crate::bindir::Arrival;
pub(crate) use unmerge::{folder_again, list_again, move_by_entry};

/// The key of [`Trashed::folder`]. Not in a group of its own: some programs take each line after
/// the first for a key with its value.
const FOLDER_KEY: &str = "X-Reprise-Folder";

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(into = "crate::undo::format::Listed", try_from = "crate::undo::format::Listed")]
pub struct Trashed {
    pub original: PathBuf,
    /// The name the bin shows it under: `original`'s, which a numbered `files/` entry stands for.
    pub name: String,
    pub files: PathBuf,
    pub info: PathBuf,
    pub deleted: Option<i64>,
    /// Where the folder of `original` was when Reprise deleted it from there, its links resolved.
    /// None on a drive, whose bin follows no link, and in the record of another program.
    pub folder: Option<PathBuf>,
}

/// Where a record says that its item was: [`Trashed::original`] and [`Trashed::folder`].
pub(crate) struct Origin {
    pub path: PathBuf,
    pub folder: Option<PathBuf>,
}

/// Moves `path` into the trash at `root` as [`Bins::trash`] does, whatever its size and the rule of
/// that trash. A drive's root is there already.
pub fn trash_in(root: &Path, path: &Path) -> io::Result<Trashed> {
    let path = match topdir_of(root) {
        Some(_) => real(path)?,
        None => std::path::absolute(path)?,
    };
    let id = crate::undo::file_id(&path).ok_or(io::ErrorKind::NotFound)?;
    trash_at(root, (&path, &path), id, None)
}

/// Whether `path` sits on the same file system as the trash at `root`, so trashing it is a rename.
/// Anything else has no Recycle Bin and is deleted for good: moving it would copy it whole into the
/// home trash. `root` need not exist yet; its nearest existing ancestor stands in, with links
/// followed. A `path` that cannot be looked at counts as recyclable, so trashing it reports the
/// real error.
pub fn recyclable_in(root: &Path, path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Ok(item) = std::fs::symlink_metadata(path) else {
        return true;
    };
    root.ancestors()
        .find_map(|a| std::fs::metadata(a).ok())
        .is_some_and(|bin| bin.dev() == item.dev())
}

pub fn recyclable(path: &Path) -> bool {
    Bins::system().is_some_and(|b| b.recyclable(path))
}

/// [`Bins::trash`] into the session's trashes.
pub fn trash(path: &Path) -> io::Result<Trashed> {
    Trashing::begin().trash(path, None)
}

/// A Delete of files into the session's trashes. Dropped, it is one step of the undo history and
/// makes their room.
pub struct Trashing {
    bins: Option<Bins>,
    filled: Option<Filled>,
    trashed: Vec<Undoable>,
    /// [`crate::undo::About::places`] of `trashed`.
    places: Vec<Target>,
}

impl Trashing {
    pub fn begin() -> Trashing {
        Trashing::into(Bins::system())
    }

    pub(crate) fn into(bins: Option<Bins>) -> Trashing {
        Trashing { bins, filled: None, trashed: Vec::new(), places: Vec::new() }
    }

    /// [`Bins::trash`] of `path`, but for the room.
    pub fn trash(&mut self, path: &Path, known: Option<bincap::Measured>) -> io::Result<Trashed> {
        let bins = self.bins.as_ref().ok_or_else(no_trash)?;
        let filled = (self.filled).get_or_insert_with(|| bins.history.hold_bins());
        let from = Target::of(path.parent().unwrap_or(path));
        let trashed = bins.trash_only(path, known)?;
        filled.deleted(&trashed.files);
        if !self.places.contains(&from) {
            self.places.push(from);
        }
        self.trashed.push(Undoable::trashed(trashed.clone()));
        Ok(trashed)
    }
}

impl Drop for Trashing {
    fn drop(&mut self) {
        if let (Some(bins), Some(filled)) = (&self.bins, self.filled.take()) {
            let about = About { label: None, places: std::mem::take(&mut self.places) };
            if let Some(entry) = about.entry(std::mem::take(&mut self.trashed)) {
                bins.history.push(entry);
            }
            bins.history.make_room(bins, filled);
        }
    }
}

/// Why nothing could go to the Recycle Bin: the session has none ([`Bins::system`] found no home
/// trash). Its text ends a sentence.
pub(crate) fn no_trash() -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, tr!("no-trash"))
}

/// Every trash a session uses: the home trash, and the one each other mounted drive keeps at its
/// top. A path goes to the home trash when it is on the home trash's drive, else to its own drive's
/// `$topdir/.Trash/$uid` (when `.Trash` is a real folder with the sticky bit) or
/// `$topdir/.Trash-$uid`. A drive where neither can be made (read only, a FAT drive mounted for
/// another user), one [`Bins::roots`] never lists (a network share, gvfs's FUSE mount) and one that
/// reports no size have no Recycle Bin.
#[derive(Clone, Debug)]
pub struct Bins {
    pub home: PathBuf,
    pub mounts: Vec<PathBuf>,
    pub unlisted: HashSet<PathBuf>,
    /// Automount points whose drive is not mounted yet: unlisted, but a Delete there still looks
    /// for the drive's own trash, which mounts it.
    pub automounts: HashSet<PathBuf>,
    pub devices: HashMap<PathBuf, String>,
    pub policy: Policy,
    /// Why config.toml's settings cannot be read, a sentence; `policy` is then the default.
    pub unread: Option<String>,
    pub uid: u32,
    /// The session's, which knows whether a job in any window needs the bins as they are
    /// ([`SharedUndo::make_room`]).
    pub(crate) history: SharedUndo,
}

static MOUNT_TABLE: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);

/// Make [`Bins::system`] read the mount table at `table` (`None`: the
/// real one again). For tests in other crates that point the home trash
/// at a temp dir: `/dev/null` keeps the real drives' trashes out.
#[doc(hidden)]
pub fn set_mount_table(table: Option<PathBuf>) {
    *lock(&MOUNT_TABLE) = table;
}

static HOME_TRASH: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);

/// Make [`Bins::system`] keep its home trash at `root` (`None`: under
/// `$XDG_DATA_HOME` again), for tests that cannot change the environment.
#[doc(hidden)]
pub fn set_home_trash(root: Option<PathBuf>) {
    *lock(&HOME_TRASH) = root;
}

/// For tests in other crates: the process-wide Recycle Bin at `<dir>/Trash`, the real drives'
/// trashes and config file out of reach, one test at a time until dropped.
#[doc(hidden)]
pub struct TempBin {
    _held: std::sync::MutexGuard<'static, ()>,
}

impl TempBin {
    pub fn at(dir: &Path) -> TempBin {
        static BIN: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let held = lock(&BIN);
        set_home_trash(Some(dir.join("Trash")));
        set_mount_table(Some("/dev/null".into()));
        crate::configfile::set_path(Some(dir.join("config.toml")));
        TempBin { _held: held }
    }
}

impl Drop for TempBin {
    fn drop(&mut self) {
        set_home_trash(None);
        set_mount_table(None);
        crate::configfile::set_path(None);
    }
}

pub(crate) fn read_mount_table() -> Vec<u8> {
    let file = lock(&MOUNT_TABLE).clone().unwrap_or_else(|| PathBuf::from("/proc/self/mounts"));
    std::fs::read(file).unwrap_or_default()
}

/// The device and file system mounted on top at `point` in the mount table `table`: its last line
/// there, as an automount's drive is mounted over its autofs line.
fn on_top(table: &[u8], point: &Path) -> Option<(String, String)> {
    let table = places::mount_table(table);
    table.into_iter().rev().find(|(m, ..)| m == point).map(|(_, device, fs)| (device, fs))
}

/// Whether the mount table `table` holds no drive at `point`: no line there, or only an idle
/// automount's autofs line.
pub(crate) fn nothing_mounted_at(table: &[u8], point: &Path) -> bool {
    on_top(table, point).is_none_or(|(_, fs)| fs == "autofs")
}

impl Bins {
    pub fn system() -> Option<Bins> {
        let table = read_mount_table();
        let home = lock(&HOME_TRASH).clone();
        // A test's bin is not the session's.
        let history = (home.is_none()).then(SharedUndo::session);
        let mut bins = Bins::from_table(home.or_else(places::trash_root)?, &table);
        (bins.policy, bins.unread) = crate::bincap::current();
        bins.history = history.unwrap_or_default();
        Some(bins)
    }

    pub fn from_table(home: PathBuf, table: &[u8]) -> Bins {
        let table = places::mount_table(table);
        let mut bins = Bins::new(home, table.iter().map(|(m, ..)| m.clone()).collect());
        // A later line is mounted over an earlier one at the same point (an automount's autofs
        // line, then the drive it brought up), so the last line decides.
        let on_top: HashMap<PathBuf, (String, String)> =
            table.into_iter().map(|(m, device, fs)| (m, (device, fs))).collect();
        for (m, (device, fs)) in on_top {
            if fs == "autofs" {
                bins.automounts.insert(m.clone());
            }
            if places::unlisted_mount(&device, &fs) {
                bins.unlisted.insert(m.clone());
            }
            bins.devices.insert(m, device);
        }
        bins
    }

    pub fn new(home: PathBuf, mounts: Vec<PathBuf>) -> Bins {
        Bins {
            home,
            mounts,
            unlisted: HashSet::new(),
            automounts: HashSet::new(),
            devices: HashMap::new(),
            policy: Policy::default(),
            unread: None,
            uid: rustix::process::getuid().as_raw(),
            history: SharedUndo::default(),
        }
    }

    fn topdir(&self, path: &Path) -> Option<&Path> {
        self.mounts
            .iter()
            .filter(|m| path.starts_with(m))
            .max_by_key(|m| m.as_os_str().len())
            .map(PathBuf::as_path)
    }

    /// The trash deleting `path` uses, made first when `make`: the home trash for a path on its
    /// drive, else the drive's own. `None` when that drive has none and none can be made. Without
    /// `make` nothing on disk changes: a trash that would be made counts when its folder is
    /// writable.
    pub fn bin_for(&self, path: &Path, make: bool) -> Option<PathBuf> {
        self.bin_at(&real(path).ok()?, make)
    }

    /// [`Bins::bin_for`] of `real`, a path whose folder's links are resolved ([`real`]).
    fn bin_at(&self, real: &Path, make: bool) -> Option<PathBuf> {
        // By the folder holding it: a mount point itself is an entry on the drive below.
        let top = self.topdir(real.parent().unwrap_or(real));
        if top == self.home_top() {
            return Some(self.home.clone());
        }
        let top = top?;
        if self.unlisted.contains(top) && !self.automounts.contains(top) {
            return None;
        }
        if places::statvfs_totals(top).is_some_and(|(total, _)| total == 0) {
            return None;
        }
        // Resolving the path brought an automount up; what it mounted decides, as it will
        // for the delete job.
        if self.automounts.contains(top)
            && on_top(&read_mount_table(), top)
                .is_some_and(|(device, fs)| places::unlisted_mount(&device, &fs))
        {
            return None;
        }
        self.drive_bin(top, make)
    }

    /// The trash a file in the folder `dir` goes to when another is put over it
    /// ([`Bins::trash_held`]), with its limit; None when none can.
    pub(crate) fn room_in(&self, dir: &Path) -> Option<(PathBuf, u64)> {
        if within_bin(dir) {
            return None;
        }
        // A link is on its own drive, not on that of the folder it leads to.
        let dir = dir.canonicalize().ok()?;
        let root = self.bin_at(&dir.join("-"), false)?;
        let rule = self.rule_for(&root);
        let cap = self.cap(&root);
        (!rule.remove_immediately && recyclable_in(&root, &dir)).then_some((root, cap))
    }

    /// The largest file of `dir` that a bin takes when bin item `files` is restored over it.
    pub(crate) fn room_beside(&self, files: &Path, dir: &Path) -> Option<u64> {
        let root = bin_root(files).ok()?;
        match topdir_of(root) {
            // What a drive's item replaces goes to the bin it left.
            Some(_) => (!self.rule_for(root).remove_immediately).then(|| self.cap(root)),
            None => self.room_in(dir).map(|(_, cap)| cap),
        }
    }

    pub fn home_top(&self) -> Option<&Path> {
        let home = self.home.ancestors().find_map(|a| a.canonicalize().ok())?;
        self.topdir(&home)
    }

    pub fn drive_key(&self, top: &Path) -> String {
        if Some(top) == self.home_top() {
            return bincap::HOME.into();
        }
        let device = self.devices.get(top).map_or("", String::as_str);
        bincap::drive_key(device, top)
    }

    fn rule_for(&self, root: &Path) -> Rule {
        if root == self.home {
            return self.policy.rule(bincap::HOME);
        }
        match topdir_of(root) {
            Some(top) => self.policy.rule(&self.drive_key(top)),
            None => self.policy.global,
        }
    }

    fn cap(&self, root: &Path) -> u64 {
        self.limit(root).unwrap_or(0)
    }

    /// What the trash at `root` may hold; None when the size of its drive cannot be read.
    pub(crate) fn limit(&self, root: &Path) -> Option<u64> {
        // The person may have allowed more than the defaults do.
        if self.unread.is_some() {
            return Some(u64::MAX);
        }
        match bincap::drive_size(root) {
            0 => None,
            size => Some(self.rule_for(root).cap(size)),
        }
    }

    pub fn fate(&self, path: &Path) -> Fate {
        if within_bin(path) {
            return Fate::InBin;
        }
        if crate::ops::may_be_cut_off(path) {
            return Fate::RemoveImmediately;
        }
        if !self.recyclable(path) {
            return Fate::NoBin;
        }
        match self.bin_for(path, false) {
            Some(root) if self.rule_for(&root).remove_immediately => Fate::RemoveImmediately,
            _ => Fate::Recycle,
        }
    }

    /// [`Bins::unread`] for the question of a delete that goes by the settings, until one told it.
    pub(crate) fn untold(&self, items: &[(Fate, Option<crate::ops::Marked>)]) -> Option<String> {
        let recycles = || items.iter().any(|(fate, _)| *fate == Fate::Recycle);
        (self.unread.clone()).filter(|_| recycles() && !bincap::unread_told())
    }

    /// `path`'s size against the cap of the trash it would go to; `None`
    /// when it would not be recycled or cannot be looked at.
    pub fn measure(&self, path: &Path) -> Option<bincap::Measured> {
        if self.fate(path) != Fate::Recycle {
            return None;
        }
        let root = self.bin_for(path, false)?;
        bincap::Measured::of(path, self.cap(&root)).ok()
    }

    fn drive_bin(&self, top: &Path, make: bool) -> Option<PathBuf> {
        let shared = top.join(".Trash");
        if sticky_dir(&shared) {
            let own = shared.join(self.uid.to_string());
            if own_dir(&own, self.uid) && sound(&own, self.uid) && (make || writable(&own)) {
                return Some(own);
            }
            if std::fs::symlink_metadata(&own).is_err()
                && if make { create_bin(&own).is_ok() } else { writable(&shared) }
            {
                return Some(own);
            }
        }
        let own = top.join(format!(".Trash-{}", self.uid));
        if own_dir(&own, self.uid) {
            return (sound(&own, self.uid) && (make || writable(&own))).then_some(own);
        }
        if std::fs::symlink_metadata(&own).is_ok() {
            return None;
        }
        if make { create_bin(&own).ok().map(|()| own) } else { writable(top).then_some(own) }
    }

    /// Whether deleting `path` can move it into a trash: its drive has one or can make one, and the
    /// move is a rename. A `path` that cannot be looked at counts as recyclable, so trashing it
    /// reports the real error.
    pub fn recyclable(&self, path: &Path) -> bool {
        if std::fs::symlink_metadata(path).is_err() {
            return true;
        }
        self.bin_for(path, false).is_some_and(|root| recyclable_in(&root, path))
    }

    /// Makes room for it past the cap, oldest first ([`SharedUndo::make_room`]); a refusal erases
    /// nothing. The size in `known` counts while it still holds.
    pub fn trash(&self, path: &Path, known: Option<bincap::Measured>) -> io::Result<Trashed> {
        let mut filled = self.history.hold_bins();
        let t = self.trash_only(path, known)?;
        filled.deleted(&t.files);
        self.history.make_room(self, filled);
        Ok(t)
    }

    /// The trash that takes the item `path`, reached as `at` ([`Bins::bin_for`]), and the path it
    /// records: off the home drive the real one, as a record there is relative to the top.
    pub(crate) fn record_of(
        &self,
        (path, at): (&Path, &Path),
        make: bool,
    ) -> io::Result<(PathBuf, PathBuf)> {
        let root = self.bin_for(at, make).ok_or_else(no_bin)?;
        let path = match root == self.home {
            true => std::path::absolute(path)?,
            false => real(at)?,
        };
        Ok((root, path))
    }

    /// [`Bins::trash`] erasing nothing to make room: the bin may be over its limit until
    /// [`SharedUndo::make_room`] or the next delete.
    pub(crate) fn trash_only(
        &self,
        path: &Path,
        known: Option<bincap::Measured>,
    ) -> io::Result<Trashed> {
        self.trash_listed((path, path), known, None)
    }

    /// [`Bins::trash_only`] of the item `path`, reached as `at`. One that came out of a trash goes
    /// back as `was` ([`listed_as`]), dated now where the next clean-up would erase it for its age.
    pub(crate) fn trash_listed(
        &self,
        (path, at): (&Path, &Path),
        known: Option<bincap::Measured>,
        was: Option<&Trashed>,
    ) -> io::Result<Trashed> {
        use std::os::unix::fs::MetadataExt;
        // Trashed again, an item would lose its record and the place it came from.
        if within_bin(at) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, tr!("trash-in-bin")));
        }
        // The bin would free its space later, under what was written since.
        if crate::ops::may_be_cut_off(path) {
            return Err(crate::ops::cut_off_stays());
        }
        // Taken before the walk, so the item that moves is the one measured, and before the bin is
        // looked for, so that one that is gone is told as gone.
        let id = std::fs::symlink_metadata(at).map(|m| (m.dev(), m.ino()))?;
        let folder = path.parent().unwrap_or(path);
        let (root, record) =
            self.record_of((path, at), true).map_err(|e| crate::ops::full_in(e, folder))?;
        // The record of a drive's bin has the links resolved that the item is reached through.
        let (path, at) = (&*record, if at == path { &*record } else { at });
        self.refuse_immediate(&root)?;
        // An item on another drive is refused before any walk or move.
        if !recyclable_in(&root, at) {
            refuse_holding_mount(at)?;
            return Err(no_bin());
        }
        let cap = self.cap(&root);
        let size = match known.and_then(|m| m.still(at)) {
            Some(size) => size,
            None => bincap::item_size(at, cap)?,
        };
        if size > cap {
            return Err(io::Error::new(io::ErrorKind::FileTooLarge, tr!("trash-too-big")));
        }
        #[cfg(test)]
        if let Some(then) = PICKED.get() {
            then(&root);
        }
        // Moved before any purge, so a refused move leaves every item in the trash. A move
        // within the drive takes no space: the trash is over its cap only until the purge.
        let before = bincap::used(&root);
        let days = self.policy.older_than_days;
        let kept = |d: &i64| !crate::binage::expired(*d, now(), days);
        let was = was.map(|w| Trashed { deleted: w.deleted.filter(kept), ..w.clone() });
        let t = trash_at(&root, (path, at), id, was.as_ref())
            .map_err(|e| crate::ops::full_in(e, folder))?;
        bincap::took(&root, &t, size, before);
        Ok(t)
    }

    /// Follows no link and erases nothing in the trash at `root`. Another item than `id` that took
    /// the name since stays, and fails as [`bindir::changed`].
    pub(crate) fn trash_beneath(
        &self,
        root: &Path,
        item: (std::os::fd::BorrowedFd, &std::ffi::CStr),
        origin: &Origin,
        id: (u64, u64),
    ) -> io::Result<Trashed> {
        let (t, ()) = self.trash_then(root, item, origin, id, |_| ())?;
        Ok(t)
    }

    /// [`Bins::trash_beneath`], with `then` run straight after the move, before the bin's sizes are
    /// counted; it may put the item back.
    pub(crate) fn trash_then<R>(
        &self,
        root: &Path,
        item: (std::os::fd::BorrowedFd, &std::ffi::CStr),
        origin: &Origin,
        id: (u64, u64),
        then: impl FnOnce(&Trashed) -> R,
    ) -> io::Result<(Trashed, R)> {
        self.refuse_immediate(root)?;
        self.hold_then(root, item, origin, id, then)
    }

    fn refuse_immediate(&self, root: &Path) -> io::Result<()> {
        match self.rule_for(root).remove_immediately {
            true => {
                Err(io::Error::new(io::ErrorKind::Unsupported, tr!("trash-removes-immediately")))
            }
            false => Ok(()),
        }
    }

    /// Sends the file a restored item replaces to the trash at `drive`, or as [`Bins::trash_held`]
    /// does. One to delete for good (`gone`) waits there for [`erase_held`], whatever its rule.
    pub(crate) fn make_way(
        &self,
        drive: Option<&Path>,
        item: (std::os::fd::BorrowedFd, &std::ffi::CStr),
        path: &Path,
        id: (u64, u64),
        gone: bool,
    ) -> io::Result<Trashed> {
        let origin = Origin { path: path.to_path_buf(), folder: None };
        let held = match drive {
            Some(root) if gone => self.hold_then(root, item, &origin, id, |_| ()).map(|(t, ())| t),
            Some(root) => self.trash_beneath(root, item, &origin, id),
            None => self.trash_held(item, path, id),
        };
        held.map_err(|e| crate::ops::refused_there(e, item, id))
    }

    fn hold_then<R>(
        &self,
        root: &Path,
        item: (std::os::fd::BorrowedFd, &std::ffi::CStr),
        origin: &Origin,
        id: (u64, u64),
        then: impl FnOnce(&Trashed) -> R,
    ) -> io::Result<(Trashed, R)> {
        let before = bincap::used(root);
        let t = take_into(root, item, (origin, now()), id)?;
        let done = then(&t);
        if std::fs::symlink_metadata(&t.files).is_ok() {
            let size = bincap::item_size(&t.files, u64::MAX).unwrap_or(0);
            bincap::took(root, &t, size, before);
        }
        Ok((t, done))
    }

    /// [`Bins::trash_beneath`] into the trash [`Bins::bin_for`] picks for `dir`, refusing an item
    /// bigger than its cap: a restore sends a file it replaces there from the folder it holds. The
    /// home trash records `path`; a drive trash records where `dir` is now.
    pub(crate) fn trash_held(
        &self,
        item: (std::os::fd::BorrowedFd, &std::ffi::CStr),
        path: &Path,
        id: (u64, u64),
    ) -> io::Result<Trashed> {
        let (root, origin) = self.place_for(item, path, false)?;
        self.trash_beneath(&root, item, &origin, id).map_err(off_drive)
    }

    /// The trash, made if need be, for the file `name` in the open folder `dir`, and what to record
    /// there. `any_size` passes over the trash's limit.
    pub(crate) fn place_for(
        &self,
        (dir, name): (std::os::fd::BorrowedFd, &std::ffi::CStr),
        path: &Path,
        any_size: bool,
    ) -> io::Result<(PathBuf, Origin)> {
        let real = held_path((dir, name))?;
        let root = self.bin_at(&real, true).ok_or_else(no_bin)?;
        self.refuse_immediate(&root)?;
        let size = crate::ops::at::stat_at(dir, name)?.st_size;
        if !any_size && u64::try_from(size).unwrap_or(0) > self.cap(&root) {
            return Err(io::Error::new(io::ErrorKind::FileTooLarge, tr!("trash-too-big")));
        }
        let folder = real.parent().map(Path::to_path_buf);
        let path = match root == self.home {
            true => {
                create_dir(&root)?;
                std::path::absolute(path)?
            }
            false => real,
        };
        Ok((root, Origin { path, folder }))
    }

    /// [`Bins::trash_held`] of a file or a folder, recorded as deleted from `from`, where Restore
    /// puts it. A drive's trash refuses it when `from` is not on that drive.
    pub(crate) fn trash_as(
        &self,
        (dir, name): (std::os::fd::BorrowedFd, &std::ffi::CStr),
        from: &Path,
        id: (u64, u64),
    ) -> io::Result<Trashed> {
        let real_item = held_path((dir, name))?;
        refuse_holding_mount(&real_item)?;
        let root = self.bin_at(&real_item, true).ok_or_else(no_bin)?;
        let cap = self.cap(&root);
        if bincap::item_size(&real_item, cap)? > cap {
            return Err(io::Error::new(io::ErrorKind::FileTooLarge, tr!("trash-too-big")));
        }
        let real = real(from)?;
        let folder = real.parent().map(Path::to_path_buf);
        let path = match root == self.home {
            true => {
                create_dir(&root)?;
                std::path::absolute(from)?
            }
            false => real,
        };
        self.trash_beneath(&root, (dir, name), &Origin { path, folder }, id).map_err(off_drive)
    }

    pub fn roots(&self) -> Vec<PathBuf> {
        let mut seen: HashSet<(u64, u64)> = self.home_key().into_iter().collect();
        let mut out = vec![self.home.clone()];
        for top in self.mounts.iter().filter(|m| !self.unlisted.contains(*m)) {
            let found = self.top_roots(top).into_iter();
            out.extend(found.filter(|(_, key)| seen.insert(*key)).map(|(r, _)| r));
        }
        out
    }

    /// The trashes of drive `top` that [`Bins::roots`] lists, the home trash left out. Looks
    /// inside `top` only.
    pub fn drive_roots(&self, top: &Path) -> Vec<PathBuf> {
        let home = self.home_key();
        (self.top_roots(top).into_iter())
            .filter(|(_, key)| Some(*key) != home)
            .map(|(r, _)| r)
            .collect()
    }

    fn home_key(&self) -> Option<(u64, u64)> {
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata(&self.home).ok().map(|m| (m.dev(), m.ino()))
    }

    /// The user's trash folders at `top`, each with its device and inode.
    fn top_roots(&self, top: &Path) -> Vec<(PathBuf, (u64, u64))> {
        use std::os::unix::fs::MetadataExt;
        let shared = top.join(".Trash");
        let found = [
            sticky_dir(&shared).then(|| shared.join(self.uid.to_string())),
            Some(top.join(format!(".Trash-{}", self.uid))),
        ];
        let mut out: Vec<(PathBuf, (u64, u64))> = Vec::new();
        for root in found.into_iter().flatten() {
            let Ok(m) = std::fs::symlink_metadata(&root) else {
                continue;
            };
            let key = (m.dev(), m.ino());
            if m.is_dir() && m.uid() == self.uid && !out.iter().any(|(_, k)| *k == key) {
                out.push((root, key));
            }
        }
        out
    }

    pub fn files_dirs(&self) -> Vec<PathBuf> {
        (self.roots().iter()).filter_map(|r| self.files_of(r)).collect()
    }

    /// The files folder of the trash at `root`; a link to one counts in the home trash alone.
    pub(crate) fn files_of(&self, root: &Path) -> Option<PathBuf> {
        let files = root.join("files");
        let meta = match root == self.home {
            true => files.metadata(),
            false => files.symlink_metadata(),
        };
        meta.is_ok_and(|m| m.is_dir()).then_some(files)
    }

    /// What the trashes of [`Bins::roots`] hold now, for a question about erasing it. A drive that
    /// does not answer in time, and a trash that cannot be read, is left out, so that what it holds
    /// stays ([`Counted::left_out`]).
    pub fn counted(&self) -> Counted {
        let bins = self.clone();
        self.counted_with(|_| COUNT_WITHIN, move |top| bins.count_drive(top))
    }

    fn counted_with(
        &self,
        within: impl Fn(&Path) -> Duration,
        read: impl Fn(&Path) -> Vec<ReadBin> + Clone + Send + 'static,
    ) -> Counted {
        // Asked before the home trash is read, which may take a while too.
        let drives = crate::binage::ask_drives(self, within, read);
        let mut counted = Counted::default();
        counted.add(CountedBin::read(&self.home), || tr!("bin-of-home"));
        let mut seen: HashSet<(u64, u64)> = self.home_key().into_iter().collect();
        for (top, found) in drives {
            let silent = || vec![(Err(io::ErrorKind::TimedOut.into()), None)];
            for (bin, key) in found.unwrap_or_else(silent) {
                if key.is_none_or(|key| seen.insert(key)) {
                    counted.add(bin, || drive_name(&top));
                }
            }
        }
        // Lists each folder in them, so not within the drives' time.
        let roots = Vec::from_iter(counted.bins.iter().map(|bin| bin.root.clone()));
        counted.cut_off = crate::ops::drives_cut_off(&roots);
        counted
    }

    /// The trashes at `top` as [`CountedBin::read`] finds them, each with its device and inode.
    fn count_drive(&self, top: &Path) -> Vec<ReadBin> {
        (self.top_roots(top).into_iter())
            .map(|(root, key)| (CountedBin::read(&root), Some(key)))
            .collect()
    }
}

/// A trash as [`CountedBin::read`] found it, with the device and inode that tell it from the same
/// one under another mount; None for a drive that did not answer.
type ReadBin = (io::Result<CountedBin>, Option<(u64, u64)>);

/// The drive mounted at `top` as a text names it.
pub(crate) fn drive_name(top: &Path) -> String {
    let name = top.file_name().unwrap_or(top.as_os_str());
    name.to_string_lossy().into_owned()
}

/// How long [`Bins::counted`] waits for a drive: under [`crate::deadline::ACTION_DEADLINE`], past
/// which the question is given up.
const COUNT_WITHIN: Duration = Duration::from_secs(10);

/// What the trashes held when a question counted it, which is all that its Yes erases.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Counted {
    bins: Vec<Arc<CountedBin>>,
    /// The names of the drives whose trash could not be read.
    left_out: Vec<String>,
    /// [`crate::ops::drives_cut_off`] of the trashes.
    cut_off: BTreeSet<String>,
}

/// One trash of a [`Counted`].
#[derive(Debug, PartialEq, Eq)]
pub struct CountedBin {
    root: PathBuf,
    items: Vec<(OsString, Arrival)>,
    /// Records without an item, by their own names. No list shows them.
    lone: Vec<(OsString, Arrival)>,
    /// How many of `items` a list leaves out unless it shows hidden files.
    hidden: usize,
}

impl Counted {
    /// Adds a trash, or `name`, the drive's, when it could not be read.
    fn add(&mut self, bin: io::Result<CountedBin>, name: impl FnOnce() -> String) {
        match bin {
            Ok(bin) => self.bins.push(Arc::new(bin)),
            Err(_) => {
                let name = name();
                if !self.left_out.contains(&name) {
                    self.left_out.push(name);
                }
            }
        }
    }

    /// Says which drives' trashes could not be read, so that their items stay; None when all were.
    pub fn left_out(&self) -> Option<String> {
        let (count, drives) = (self.left_out.len(), self.left_out.join(", "));
        (count > 0).then(|| tr!("bin-left-out", count = count, drives = drives))
    }

    /// [`bincap::cut_off_text`] of the trashes.
    pub fn cut_off(&self) -> Option<String> {
        bincap::cut_off_text(&self.cut_off)
    }

    /// The `question` of Empty Recycle Bin, led by [`Counted::cut_off`], by what it leaves out and
    /// by how many of the items it counts are hidden, unless hidden files are `shown`.
    pub fn lead(&self, question: String, shown: bool) -> String {
        let hidden = self.hidden();
        let hidden = (hidden > 0 && !shown).then(|| tr!("delete-hidden-in-bin", hidden = hidden));
        bincap::led([hidden, self.left_out(), self.cut_off()], question)
    }

    pub fn count(&self) -> usize {
        self.bins.iter().map(|bin| bin.items.len()).sum()
    }

    fn hidden(&self) -> usize {
        self.bins.iter().map(|bin| bin.hidden).sum()
    }

    /// The one item it lists, by its `files/` path.
    pub fn only(&self) -> Option<PathBuf> {
        let mut paths = (self.bins.iter())
            .flat_map(|bin| (bin.items.iter()).map(|(name, _)| bin.root.join("files").join(name)));
        paths.next().filter(|_| paths.next().is_none())
    }

    pub fn bins(&self) -> &[Arc<CountedBin>] {
        &self.bins
    }

    /// Empties each trash as [`empty`] does, returning how many items went. One that fails does
    /// not stop the rest; the error is the first failure.
    pub fn erase(&self) -> io::Result<usize> {
        let mut count = 0;
        let mut first = None;
        for bin in &self.bins {
            let Emptied { went, failed } = empty(bin, None);
            count += went.len();
            if let Some(e) = failed {
                first.get_or_insert(e);
            }
        }
        first.map_or(Ok(count), Err)
    }
}

impl CountedBin {
    /// The trash at `root` now; one that is gone holds nothing. An item that cannot be told from a
    /// later one is left out.
    fn read(root: &Path) -> io::Result<CountedBin> {
        let mut counted =
            CountedBin { root: root.to_path_buf(), items: Vec::new(), lone: Vec::new(), hidden: 0 };
        let bin = match BinDir::open(root) {
            Ok(bin) => bin,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(counted),
            Err(e) => {
                log::warn!("trash: cannot count {}: {e}", root.display());
                return Err(e);
            }
        };
        let told = |name: &std::ffi::OsStr, now: io::Result<Arrival>| match now {
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            now => {
                now.inspect_err(|e| log::warn!("trash: cannot count {}: {e}", name.display())).ok()
            }
        };
        let files = bin.files()?;
        let held: HashSet<&std::ffi::OsStr> = files.iter().map(OsString::as_os_str).collect();
        for record in bin.infos() {
            if !item_of(&record).is_some_and(|name| held.contains(name))
                && let Some(now) = told(&record, bin.record_arrival(&record))
            {
                counted.lone.push((record, now));
            }
        }
        for name in files {
            if let Some(now) = told(&name, bin.arrival(&name)) {
                counted.items.push((name, now));
            }
        }
        let listed = crate::hidden::Listed::read(&root.join("files"));
        let hidden = |(name, _): &&(OsString, Arrival)| listed.hides(name);
        counted.hidden = counted.items.iter().filter(hidden).count();
        Ok(counted)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
}

impl Arrival {
    /// The item at `files`, an entry of a trash's `files/`, for a question about erasing it. None
    /// when it is not the one `listed` records ([`check_listed`]).
    pub fn of(files: &Path, listed: Option<&Trashed>) -> Option<Arrival> {
        let bin = BinDir::open(bin_root(files).ok()?).ok()?;
        let now = bin.arrival(item_name(files).ok()?).ok()?;
        check_listed(files, listed).is_ok().then_some(now)
    }
}

/// Moves the item `path`, reached as `at`, into the trash at `root` while it is `id`
/// ([`take_into`]), making the home trash if need be. On a drive no link leads to either's folder.
fn trash_at(
    root: &Path,
    (path, at): (&Path, &Path),
    id: (u64, u64),
    was: Option<&Trashed>,
) -> io::Result<Trashed> {
    use std::os::fd::AsFd;
    refuse_holding_mount(at)?;
    refuse_mount_point(at)?;
    let (Some(dir), Some(name)) = (at.parent(), at.file_name()) else {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "path has no file name"));
    };
    let dir = folder_of(root, dir)?;
    let name = crate::ops::at::c_name(name)?;
    // Only the home trash: a drive that went away must not get folders at its mount point.
    if topdir_of(root).is_none() {
        create_dir(root)?;
    }
    let (path, when) = listed_as(root, path, was);
    let folder = match was {
        Some(was) => was.folder.clone(),
        None => bindir::kernel_name(dir.as_fd()),
    };
    let origin = Origin { path: path.to_path_buf(), folder };
    let t = take_into(root, (dir.as_fd(), &name), (&origin, when), id).map_err(off_drive)?;
    crate::ops::sync_renamed(at, &t.files)?;
    Ok(t)
}

/// Where the trash at `root` lists `path` as deleted from, and when: as in `was`, its record in a
/// trash before, unless that place is off the drive.
pub(crate) fn listed_as<'a>(
    root: &Path,
    path: &'a Path,
    was: Option<&'a Trashed>,
) -> (&'a Path, i64) {
    let on_drive = |t: &&Trashed| {
        topdir_of(root).is_none_or(|top| bindir::beneath(top, &t.original).is_some())
    };
    match was.filter(on_drive) {
        Some(was) => (&was.original, was.deleted.unwrap_or_else(now)),
        None => (path, now()),
    }
}

/// Opens the folder `dir` of an item that goes into the trash at `root` or comes back out of it,
/// for a drive's trash from the drive's top through no link. `dir` may be an open one's path.
fn folder_of(root: &Path, dir: &Path) -> io::Result<std::os::fd::OwnedFd> {
    use crate::ops::at::{c_path, cwd, open_at};
    match topdir_of(root) {
        Some(top) => bindir::open_beneath(top, &crate::ops::at::led_to(dir)),
        None => open_at(cwd(), &c_path(dir)?, libc::O_PATH | libc::O_DIRECTORY),
    }
}

fn no_bin() -> io::Error {
    io::Error::new(io::ErrorKind::CrossesDevices, tr!("trash-no-bin"))
}

/// `e`, or [`no_bin`] when it says the trash is on another drive.
pub(crate) fn off_drive(e: io::Error) -> io::Error {
    match e.raw_os_error() {
        Some(libc::EXDEV) => no_bin(),
        _ => e,
    }
}

/// Where `name` in the open folder `dir` is now.
fn held_path((dir, name): (std::os::fd::BorrowedFd, &std::ffi::CStr)) -> io::Result<PathBuf> {
    let dir = bindir::kernel_name(dir).ok_or_else(bindir::changed)?;
    Ok(dir.join(std::ffi::OsStr::from_bytes(name.to_bytes())))
}

/// Moves `name` in the open folder `dir` into the trash at `root`, listed as deleted from `origin`
/// `when`, while it is the item `id`. A drive `root` that is not this user's own takes nothing.
fn take_into(
    root: &Path,
    (dir, name): (std::os::fd::BorrowedFd, &std::ffi::CStr),
    (Origin { path, folder }, when): (&Origin, i64),
    id: (u64, u64),
) -> io::Result<Trashed> {
    let (stored, folder) = match topdir_of(root) {
        Some(top) => (path.strip_prefix(top).map_err(|_| bindir::outside())?, None),
        None => (&**path, folder.clone()),
    };
    let label = path.file_name().ok_or_else(not_in_bin)?.to_string_lossy();
    let bin = BinDir::open_made(root)?;
    let record = trashinfo(stored, when, folder.as_deref());
    let stem = bin.take(root, (dir, name), id, candidates(&label), &record)?;
    Ok(Trashed {
        original: path.to_path_buf(),
        name: label.into_owned(),
        files: root.join("files").join(&stem),
        info: root.join("info").join(info_name(stem.as_ref())),
        deleted: Some(when),
        folder,
    })
}

/// `path` made absolute with its folder's links resolved and its own name kept: where it really is,
/// without following a link that `path` itself is.
pub(crate) fn real(path: &Path) -> io::Result<PathBuf> {
    let path = std::path::absolute(path)?;
    match (path.parent(), path.file_name()) {
        (Some(dir), Some(name)) => {
            Ok(dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf()).join(name))
        }
        _ => Ok(path),
    }
}

fn sticky_dir(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir() && m.permissions().mode() & 0o1000 != 0)
}

fn own_dir(p: &Path, uid: u32) -> bool {
    use std::os::unix::fs::MetadataExt;
    std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir() && m.uid() == uid)
}

/// Whether the drive trash at `root` has its `files` and `info` as real folders of `uid`'s, or
/// not yet at all: one that leads elsewhere takes nothing.
fn sound(root: &Path, uid: u32) -> bool {
    ["files", "info"].into_iter().all(|sub| {
        own_dir(&root.join(sub), uid) || {
            std::fs::symlink_metadata(root.join(sub))
                .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
        }
    })
}

fn writable(p: &Path) -> bool {
    let Ok(c) = std::ffi::CString::new(p.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: `c` is a valid NUL-terminated path.
    unsafe { libc::access(c.as_ptr(), libc::W_OK | libc::X_OK) == 0 }
}

fn create_bin(root: &Path) -> io::Result<()> {
    std::fs::DirBuilder::new().mode(0o700).create(root)
}

/// The drive top a trash at `root` records paths against: the folder holding `.Trash-$uid`, or the
/// one holding `.Trash/$uid`. `None` for any other trash: the home trash records absolute paths.
pub(crate) fn topdir_of(root: &Path) -> Option<&Path> {
    let parent = root.parent()?;
    if root.file_name()?.as_bytes().starts_with(b".Trash-") {
        Some(parent)
    } else if parent.file_name().is_some_and(|n| n == ".Trash") {
        parent.parent()
    } else {
        None
    }
}

/// Move `t` back to its original path. Fails with `AlreadyExists` if
/// something is there already. Returns what a move from another drive left in the bin
/// ([`copy_then_remove`]); the info file goes once nothing is left, so a remainder stays listed.
/// A drive's item goes back only into its folder opened from the drive's top, through no link,
/// and is never copied: one whose folder lies on another drive now fails with `CrossesDevices`.
pub fn restore(t: &Trashed) -> io::Result<LeftOut> {
    restore_to(t, &t.original)
}

/// [`restore`] of `t` to its original path, reached as `to`.
pub(crate) fn restore_to(t: &Trashed, to: &Path) -> io::Result<LeftOut> {
    let root = bin_root(&t.files)?;
    if topdir_of(root).is_some() {
        use std::os::fd::AsFd;
        let (Some(dir), Some(name)) = (to.parent(), to.file_name()) else {
            return Err(bindir::outside());
        };
        let at = folder_of(root, dir)?;
        return match unmerge::put_back(t, at.as_fd(), &crate::ops::at::c_name(name)?) {
            Ok(()) => Ok(LeftOut::default()),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Err(taken_error(&t.original)),
            Err(e) if e.raw_os_error() == Some(libc::EXDEV) => Err(bindir::other_drive()),
            Err(e) => Err(e),
        };
    }
    let left =
        move_to_free_until(&t.files, to, &AtomicBool::new(false)).map_err(|e| match e.kind() {
            io::ErrorKind::AlreadyExists => taken_error(&t.original),
            _ => e,
        })?;
    forget_restored(t);
    Ok(left)
}

/// The trashed item at `files` with no word on where it came from, under its name in the bin: for a
/// record that is missing or unreadable.
pub(crate) fn unrecorded(files: &Path) -> io::Result<Trashed> {
    Ok(Trashed {
        original: item_name(files)?.into(),
        name: item_name(files)?.to_string_lossy().into_owned(),
        files: files.to_path_buf(),
        info: info_path(files)?,
        deleted: None,
        folder: None,
    })
}

/// Drop `t`'s info file once its `files/` entry is gone.
pub(crate) fn forget_restored(t: &Trashed) {
    if std::fs::symlink_metadata(&t.files).is_err() {
        let _ = std::fs::remove_file(&t.info).and_then(|()| sync_records(t));
        bincap::gone(&t.files);
    }
}

/// Flushes the folder that the record of `t` was removed from: on NTFS the records beside it can be
/// out of reach until then.
fn sync_records(t: &Trashed) -> io::Result<()> {
    crate::ops::sync_each(&[t.info.parent().unwrap_or(&t.info).to_path_buf()])
}

/// The trashed item at `files`, an entry of a trash's `files/`, with the original path and deletion
/// date its `info/NAME.trashinfo` records. Fails with `NotFound` when there is no info file, and
/// `InvalidData` when it names no absolute path, or for a drive's trash a path off that drive.
pub fn trashed(files: &Path) -> io::Result<Trashed> {
    let info = info_path(files)?;
    let root = bin_root(files)?;
    let body = BinDir::open(root)
        .and_then(|bin| bin.read_info(info.file_name().unwrap_or_default()))
        .map_err(|e| match e.kind() {
            io::ErrorKind::NotFound => {
                io::Error::new(io::ErrorKind::NotFound, tr!("restore-no-record"))
            }
            _ => e,
        })?;
    // A relative record is against the drive's top, or for the home trash the folder holding it.
    let top = topdir_of(root);
    let original = original_path(&body, top.or(root.parent())).ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidData, tr!("restore-record-unreadable"))
    })?;
    if let Some(top) = top
        && bindir::beneath(top, &original).is_none()
    {
        return Err(bindir::outside());
    }
    let name = shown_name(&original, files);
    let folder = info_path_value(&body, FOLDER_KEY);
    let folder = folder.filter(|dir| top.is_none() && dir.is_absolute());
    let (files, deleted) = (files.to_path_buf(), deletion_date(&body));
    Ok(Trashed { original, name, files, info, deleted, folder })
}

/// What the trash at `root` holds, by where each item came from.
pub(crate) fn by_origin(root: &Path) -> HashMap<PathBuf, Vec<Trashed>> {
    let names = BinDir::open(root).and_then(|bin| bin.files()).unwrap_or_default();
    let mut all: HashMap<_, Vec<_>> = HashMap::new();
    for t in names.iter().filter_map(|n| trashed(&root.join("files").join(n)).ok()) {
        all.entry(t.original.clone()).or_default().push(t);
    }
    all
}

/// `original`'s file name, or for a record of no name (`/`) the entry's own in `files/`.
fn shown_name(original: &Path, files: &Path) -> String {
    original
        .file_name()
        .or(files.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn info_value<'a>(body: &'a str, key: &str) -> Option<&'a str> {
    let mut in_group = false;
    for line in body.lines() {
        let line = line.trim_end();
        if line.starts_with('[') {
            in_group = line == "[Trash Info]";
        } else if in_group && let Some(v) = line.strip_prefix(key).and_then(|r| r.strip_prefix('='))
        {
            return Some(v);
        }
    }
    None
}

fn info_path_value(body: &str, key: &str) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    Some(std::ffi::OsString::from_vec(percent_decode(info_value(body, key)?)).into())
}

/// The `Path=` key of a `.trashinfo` body, a relative one below `base`, the folder the trash sits
/// in. None when it is missing, has a `..` in it or is relative with no `base`.
pub fn original_path(body: &str, base: Option<&Path>) -> Option<PathBuf> {
    let path = info_path_value(body, "Path")?;
    let climbs = path.components().any(|c| matches!(c, std::path::Component::ParentDir));
    if climbs || path.as_os_str().is_empty() {
        return None;
    }
    match path.is_absolute() {
        true => Some(path),
        false => base.map(|b| b.join(path)),
    }
}

/// The `DeletionDate=` key of a `.trashinfo` body's `[Trash Info]` group, `YYYY-MM-DDThh:mm:ss` in
/// local time, as epoch seconds. `None` when it is missing or not in that form.
pub fn deletion_date(body: &str) -> Option<i64> {
    let v = info_value(body, "DeletionDate")?.as_bytes();
    let shaped = v.len() == 19
        && v.iter().enumerate().all(|(i, &b)| match i {
            4 | 7 => b == b'-',
            10 => b == b'T',
            13 | 16 => b == b':',
            _ => b.is_ascii_digit(),
        });
    if !shaped {
        return None;
    }
    let num = |from: usize, to: usize| {
        v[from..to].iter().fold(0i32, |n, &d| n * 10 + i32::from(d - b'0'))
    };
    let (mo, d, h, mi, s) = (num(5, 7), num(8, 10), num(11, 13), num(14, 16), num(17, 19));
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || s > 60 {
        return None;
    }
    let when = locale::mktime(num(0, 4), mo, d, h, mi, s);
    (when != -1).then_some(when)
}

/// Check that the item at `files` (an entry of a trash's `files/`) is still the one `expected`
/// records, as it was listed: the same original path and deletion date, or, for `None`, still no
/// readable record. An action picked on a listing so never lands on an item that has taken the name
/// since. Fails with `Other` on a mismatch.
pub fn check_listed(files: &Path, expected: Option<&Trashed>) -> io::Result<()> {
    if trashed(files).ok().as_ref() == expected {
        Ok(())
    } else {
        Err(io::Error::other(tr!("restore-changed-since-listed")))
    }
}

/// Whether `path` is named as an entry of a trash's `files/`: the home trash's ([`set_home_trash`]
/// in tests) as configured or canonicalized, or a drive's `.Trash-$uid/files` or
/// `.Trash/$uid/files`.
pub fn names_bin_entry(path: &Path) -> bool {
    let Some(root) = (path.parent()).filter(|d| d.ends_with("files")).and_then(Path::parent) else {
        return false;
    };
    let uid = rustix::process::getuid().as_raw().to_string();
    let home = lock(&HOME_TRASH).clone().or_else(places::trash_root);
    let name = root.file_name();
    home.as_deref() == Some(root)
        || name == Some(format!(".Trash-{uid}").as_ref())
        || name == Some(uid.as_ref()) && root.parent().is_some_and(|p| p.ends_with(".Trash"))
        || home.is_some_and(|h| h.canonicalize().is_ok_and(|h| h == root))
}

/// Whether `dir`, as given or canonicalized, lies inside a trash: its `files/`, `info/` or
/// `expunged/`, or a folder in a trashed one.
pub fn within_bin(dir: &Path) -> bool {
    let trash_folder = |a: &Path| {
        ["files", "info", "expunged"].iter().any(|f| a.ends_with(f))
            && a.parent().is_some_and(|root| names_bin_entry(&root.join("files/x")))
    };
    let inside = |d: &Path| d.ancestors().any(|a| names_bin_entry(a) || trash_folder(a));
    inside(dir) || dir.canonicalize().is_ok_and(|c| inside(&c))
}

/// The top of the drive whose trash holds entry `files`, which goes back only onto that drive;
/// None for the home trash's.
pub fn entry_drive(files: &Path) -> Option<&Path> {
    bin_root(files).ok().and_then(topdir_of)
}

/// The `info/NAME.trashinfo` record of `files`, an entry of a trash's `files/`.
pub(crate) fn info_path(files: &Path) -> io::Result<PathBuf> {
    let (name, root) = (item_name(files)?, bin_root(files)?);
    Ok(root.join("info").join(info_name(name)))
}

fn item_name(files: &Path) -> io::Result<&std::ffi::OsStr> {
    files.file_name().ok_or_else(not_in_bin)
}

/// The trash holding `files`, an entry of its `files/`.
pub(crate) fn bin_root(files: &Path) -> io::Result<&Path> {
    files.parent().and_then(Path::parent).ok_or_else(not_in_bin)
}

fn not_in_bin() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, tr!("restore-not-in-bin"))
}

pub(crate) fn info_name(name: &std::ffi::OsStr) -> std::ffi::OsString {
    let mut info = name.to_os_string();
    info.push(".trashinfo");
    info
}

/// The item that the record named `record` stands for.
pub(crate) fn item_of(record: &std::ffi::OsStr) -> Option<&std::ffi::OsStr> {
    let name = record.as_bytes().strip_suffix(b".trashinfo")?;
    Some(std::ffi::OsStr::from_bytes(name))
}

/// The trash at `root`; None when it is gone. An error when its drive is not connected: what it
/// holds is still there.
fn open_bin(root: &Path) -> io::Result<Option<BinDir>> {
    match BinDir::open(root) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            if !unmerge::drive_away(root, read_mount_table) {
                return Ok(None);
            }
            let drive = drive_name(topdir_of(root).unwrap_or(root));
            Err(io::Error::new(io::ErrorKind::NotFound, tr!("bin-drive-away", drive = drive)))
        }
        bin => bin.map(Some),
    }
}

/// Delete `files`, an item of a trash, for good through [`BinDir`] while it still is `counted`,
/// each file counted on `meter` when given. One that went meanwhile is no error, one whose drive
/// is not connected is; another with its name stays and fails with `Other`. The bin lists
/// `files/`, so a record left behind is only logged.
pub(crate) fn erase_counted(
    files: &Path,
    counted: Option<&Arrival>,
    meter: Option<&Meter>,
) -> io::Result<()> {
    let (name, root) = (item_name(files)?, bin_root(files)?);
    if let Some(m) = meter {
        m.hold()?;
    }
    let Some(bin) = open_bin(root)? else {
        return Ok(());
    };
    let erase = || erase_arrival(&bin, files, counted, meter);
    match crate::ops::erase_warned(files, erase)? {
        Went::Gone => return Ok(()),
        Went::Other => return Err(io::Error::other(tr!("restore-changed-since-listed"))),
        Went::Erased => {}
    }
    if let Some(counted) = counted
        && let Err(e) = forget_record(&bin, &info_name(name), counted)
    {
        log::warn!("trash: left the record of {} behind: {e}", files.display());
    }
    bincap::gone(files);
    Ok(())
}

/// Removes the record `info/RECORD` while it is the one of `counted`, whose item is gone. Another
/// delete may have the name by now.
pub(crate) fn forget_record(
    bin: &BinDir,
    record: &std::ffi::OsStr,
    counted: &Arrival,
) -> io::Result<()> {
    if bin.record_arrival(record).ok().as_ref() != Some(counted) {
        return Ok(());
    }
    match bin.unlink_info(record) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        done => done,
    }
}

/// Tests: [`erase_counted`] of the item that `expected` records.
#[cfg(test)]
pub(crate) fn erase_trashed(files: &Path, expected: Option<&Trashed>) -> io::Result<()> {
    erase_counted(files, Arrival::of(files, expected).as_ref(), None)
}

enum Went {
    Erased,
    /// It had gone, its record with it or on its way: another item may have the name by now.
    Gone,
    /// Another item has the name.
    Other,
}

/// Erases `files`, an entry of `bin`, in place while it is `counted`; its record stays. Nothing
/// waits between the look and the erase.
fn erase_arrival(
    bin: &BinDir,
    files: &Path,
    counted: Option<&Arrival>,
    meter: Option<&Meter>,
) -> io::Result<Went> {
    let name = item_name(files)?;
    let now = match bin.arrival(name) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Went::Gone),
        now => now?,
    };
    if Some(&now) != counted {
        return Ok(match bin.stat(name) {
            Some(_) => Went::Other,
            None => Went::Gone,
        });
    }
    match bin.erase(name, files, meter) {
        Err(e) if e.kind() == io::ErrorKind::NotFound && bin.stat(name).is_none() => Ok(Went::Gone),
        done => done.map(|()| Went::Erased),
    }
}

/// `path` as an entry of a trash's `files/`, its folder canonicalized so a trash reached through
/// a link counts too; None for a path outside one.
pub fn bin_entry(path: &Path) -> Option<PathBuf> {
    if names_bin_entry(path) {
        return Some(path.to_path_buf());
    }
    let real = path.parent()?.canonicalize().ok()?.join(path.file_name()?);
    names_bin_entry(&real).then_some(real)
}

/// Erase `path` for good while it is the item `asked`, an entry of a trash's `files/`
/// ([`bin_entry`]) with its record. Each file counts on `meter` when given.
pub(crate) fn erase_with_record(
    path: &Path,
    asked: Option<crate::ops::Marked>,
    meter: Option<&Meter>,
) -> io::Result<()> {
    let Some(files) = bin_entry(path) else {
        return crate::ops::erase_asked(path, asked, meter);
    };
    if let Ok(now) = std::fs::symlink_metadata(&files) {
        crate::ops::still_asked(&files, asked, &now)?;
    }
    let now = Arrival::of(&files, trashed(&files).ok().as_ref());
    erase_counted(&files, now.as_ref(), meter)
}

/// A link on the way to the folder of a bin item.
#[derive(Debug)]
pub struct Detour {
    pub link: PathBuf,
    pub leads: PathBuf,
    /// Where the item's folder is through it.
    pub folder: PathBuf,
}

impl Detour {
    /// By the last link on the way to `dir`; None too for one that leads nowhere.
    fn to(dir: &Path) -> Option<Detour> {
        let link = dir.ancestors().find(|a| a.is_symlink())?;
        let leads = link.canonicalize().ok()?;
        let below = dir.strip_prefix(link).unwrap_or(Path::new("")).components();
        let folder = leads.components().chain(below).collect();
        Some(Detour { link: link.to_path_buf(), leads, folder })
    }
}

/// What a Restore of `t` asks about first: the link on its way back, when the record does not say
/// where its folder was. Who can change one at the home folder or above can replace all of that.
pub fn detour(t: &Trashed) -> Option<Detour> {
    let unsure = t.folder.is_none() && entry_drive(&t.files).is_none();
    let to = Detour::to(t.original.parent().filter(|_| unsure)?);
    to.filter(|d| !crate::places::holds_home(&d.link))
}

/// The folder of `t`, open, its missing end made; None on a drive. It follows a link only to where
/// that led at the delete, to `agreed` ([`Detour::folder`]) or where [`detour`] asks nothing.
pub(crate) fn way_back(t: &Trashed, agreed: Option<&Path>) -> io::Result<Option<Held>> {
    if entry_drive(&t.files).is_some() {
        return Ok(None);
    }
    let dir = t.original.parent().unwrap_or(&t.original);
    let real = match Detour::to(dir) {
        Some(d) if t.folder.is_none() && crate::places::holds_home(&d.link) => d.folder,
        Some(d) if ![t.folder.as_deref(), agreed].contains(&Some(&d.folder)) => {
            return Err(bindir::no_folder());
        }
        Some(d) => d.folder,
        None => dir.to_path_buf(),
    };
    Held::made(real, dir.to_path_buf()).map(Some)
}

/// Moves `t` back into `held` ([`way_back`]), a taken name numbered. Returns where it landed and
/// what stayed in the bin.
pub(crate) fn restore_free(t: &Trashed, held: Option<&Held>) -> io::Result<(PathBuf, LeftOut)> {
    let (Some(dir), Some(name)) = (t.original.parent(), t.original.file_name()) else {
        return Err(io::Error::new(io::ErrorKind::InvalidData, tr!("restore-no-original")));
    };
    let root = bin_root(&t.files)?;
    if let Some(top) = topdir_of(root) {
        let bin = BinDir::open(root)?;
        let to = bindir::restore_beneath(&bin, &t.files, top, dir, name)?;
        restored_from_drive(&bin, t, &to)?;
        return Ok((to, LeftOut::default()));
    }
    let held = held.ok_or_else(bindir::outside)?;
    land_numbered(t, (&held.path(), dir), name)
}

/// Move home trash item `t` to `name` in the folder at `into`, numbering a taken name, and return
/// where it landed, under `shown`, and what stayed in the bin.
fn land_numbered(
    t: &Trashed,
    (into, shown): (&Path, &Path),
    name: &std::ffi::OsStr,
) -> io::Result<(PathBuf, LeftOut)> {
    let never = AtomicBool::new(false);
    let folder = std::fs::symlink_metadata(&t.files).is_ok_and(|m| m.is_dir());
    for candidate in crate::names::numbered_as(name, folder) {
        match move_to_free_until(&t.files, &into.join(&candidate), &never) {
            Ok(left) => {
                forget_restored(t);
                return Ok((shown.join(candidate), left));
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    unreachable!("numbered never ends")
}

/// What [`restore_over`] did.
#[derive(Debug, Default)]
pub struct RestoredOver {
    /// Where the item landed, and what stayed in the bin, as [`restore_free`] returns them.
    pub to: PathBuf,
    pub left: LeftOut,
    /// The file that held the name, now in the bin; None when it is deleted for good.
    pub replaced: Option<Trashed>,
    /// It merged into the folder holding its name, which `to` names.
    pub merge: bool,
    /// What a merge did, for its Undo ([`crate::ops::Over::steps`]).
    pub merged: Vec<Undoable>,
    /// It deleted a file for good: it has no Undo, and the history keeps nothing from before it.
    pub unrecorded: bool,
    /// [`crate::ops::Over::kept`].
    pub kept: Vec<(PathBuf, OsString)>,
}

/// Move `t` back over what holds its original name, only while that is still what the prompt saw
/// (`over`): a file there goes to the bin first; a folder takes `t`'s entries, each file
/// `over.files` lists going to the bin before the one coming in takes its name, and a file not
/// listed staying in the bin inside `t`. Anything changed since the prompt is not replaced, nor is
/// a folder whose merge would put a file onto a folder: `t` comes back numbered beside it
/// ([`restore_free`]). What goes to the bin erases nothing there ([`Bins::trash_held`]).
pub(crate) fn restore_over(
    t: &Trashed,
    held: Option<&Held>,
    over: &Replacing,
    bins: &Bins,
    stop: &AtomicBool,
) -> io::Result<RestoredOver> {
    let landed =
        |(to, left): (PathBuf, LeftOut)| RestoredOver { to, left, ..RestoredOver::default() };
    let freely = |t: &Trashed| restore_free(t, held).map(landed);
    let (Some(dir), Some(name)) = (t.original.parent(), t.original.file_name()) else {
        return Err(bindir::outside());
    };
    let dest = held.map_or_else(|| t.original.clone(), |held| held.path().join(name));
    let Some(seen) = over.seen.now(&dest) else {
        log::info!("trash: {} changed after the prompt; restoring beside it", t.original.display());
        return freely(t);
    };
    use std::os::fd::AsFd;
    use std::os::unix::fs::MetadataExt;
    let root = bin_root(&t.files)?;
    let is_dir = |p: &Path| std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir());
    if is_dir(&t.files) && is_dir(&dest) {
        let drive = topdir_of(root).map(|top| (root, top));
        let io = crate::ops::PutError::into_io;
        let paths = (t.files.as_path(), dest.as_path(), t.original.as_path());
        // A paste out of the bin has `t` go elsewhere than its record says.
        let listed = trashed(&t.files).unwrap_or_else(|_| t.clone());
        let mode = std::fs::symlink_metadata(&t.files)?.mode() & 0o7777;
        let (merged, mut did) = match crate::ops::merge_restoring(paths, over, bins, drive, stop) {
            Err(e) if e.is_occupied() => return freely(t),
            refused => refused.map_err(io)?,
        };
        // The merge took entries out of `t` and left its record as it was.
        bincap::gone(&t.files);
        forget_restored(t);
        let left = match merged {
            Ok(left) => left,
            Err(e) if !did.did() => return Err(io(e)),
            // Failed after part of it went: that part keeps its Undo.
            Err(e) => {
                let mut left = LeftOut::default();
                left.add(PathBuf::new(), Why::Failed(io(e).to_string()));
                left
            }
        };
        // The Undo makes the folder itself again as it was listed.
        did.steps.pop_if(|s| matches!(s, Undoable::Emptied(p, _) if *p == t.files));
        if !did.steps.is_empty() {
            did.steps.push(Undoable::FromBin(listed, mode));
        }
        return Ok(RestoredOver {
            to: t.original.clone(),
            left,
            merge: true,
            merged: did.steps,
            unrecorded: did.gone,
            kept: did.kept,
            ..RestoredOver::default()
        });
    }
    // The file goes from its folder, held open (on a drive opened from the drive's top through no
    // link), and the item comes back into that same folder.
    let entry = crate::ops::at::c_name(name)?;
    let id = seen.id();
    let drive = topdir_of(root);
    let at = match held.filter(|_| drive.is_none()) {
        Some(held) => held.as_fd().try_clone_to_owned()?,
        None => folder_of(root, dir)?,
    };
    let holder = (at.as_fd(), entry.as_c_str());
    // Its question said that no bin takes the file. Any other that a bin refuses stays.
    let gone = over.gone.contains(Path::new(""));
    if gone && drive.is_none() {
        return restore_replacing(t, (at.as_fd(), dir), seen, stop);
    }
    let held = bins.make_way(drive.map(|_| root), holder, &t.original, id, gone)?;
    #[cfg(test)]
    if let Some(then) = crate::ops::AFTER_BINNING.get() {
        then(&t.original, stop);
    }
    let back = crate::ops::sync_renamed(&dest, &held.files).and_then(|()| match drive {
        Some(_) => restore_free_in(t, at.as_fd()),
        None => {
            use std::os::fd::AsRawFd;
            let into = Path::new("/proc/self/fd").join(at.as_raw_fd().to_string());
            land_numbered(t, (&into, &bindir::held_name(at.as_fd(), dir)), name)
        }
    });
    match back.map(landed) {
        Ok(back) if gone => {
            erase_held(&held);
            Ok(RestoredOver { unrecorded: true, ..back })
        }
        Ok(back) => Ok(RestoredOver { replaced: Some(held), ..back }),
        Err(e) => {
            let back = put_back_beneath(&held, &e, at.as_fd(), &entry);
            Err(match back {
                Ok(()) => e,
                Err(stays) => io::Error::new(e.kind(), stays),
            })
        }
    }
}

/// [`restore_over`] of home trash item `t` in the folder `at`, known as `dir`, deleting the file
/// `seen` there for good.
fn restore_replacing(
    t: &Trashed,
    (at, dir): (std::os::fd::BorrowedFd, &Path),
    seen: crate::replace::Seen,
    stop: &AtomicBool,
) -> io::Result<RestoredOver> {
    use std::os::fd::AsRawFd;
    let name = t.original.file_name().ok_or_else(bindir::outside)?;
    let into = Path::new("/proc/self/fd").join(at.as_raw_fd().to_string());
    let dest = into.join(name);
    let put = crate::ops::put_restored(&t.files, (&dest, &t.original), seen, stop);
    let gone = put.over.gone;
    let (landed, left) = match put.landed {
        Ok(landed) => landed,
        Err(e) if gone => {
            let mut left = LeftOut::default();
            left.add(PathBuf::new(), Why::Failed(e.to_string()));
            (name.to_owned(), left)
        }
        Err(e) => return Err(e.into_io()),
    };
    forget_restored(t);
    Ok(RestoredOver {
        to: bindir::held_name(at, dir).join(landed),
        left,
        unrecorded: gone,
        kept: put.over.kept,
        ..RestoredOver::default()
    })
}

/// Erases `held` ([`Bins::make_way`]) from its trash. One that will not go stays listed there.
pub(crate) fn erase_held(held: &Trashed) {
    let now = Arrival::of(&held.files, Some(held));
    let erased = crate::ops::refuse_cut_off(&held.files)
        .and_then(|()| erase_counted(&held.files, now.as_ref(), None));
    if let Err(e) = erased {
        log::warn!(
            "trash: {} was replaced, but the old file stays in the bin: {e}",
            held.original.display()
        );
    }
}

/// [`restore_free`] of drive trash item `t` into the open folder `at`, its original folder.
fn restore_free_in(t: &Trashed, at: std::os::fd::BorrowedFd) -> io::Result<(PathBuf, LeftOut)> {
    let (Some(dir), Some(name)) = (t.original.parent(), t.original.file_name()) else {
        return Err(bindir::outside());
    };
    let bin = BinDir::open(bin_root(&t.files)?)?;
    let to = bindir::restore_into(&bin, &t.files, at, dir, name)?;
    restored_from_drive(&bin, t, &to)?;
    Ok((to, LeftOut::default()))
}

/// Drops the record of drive trash item `t`, which landed at `to`.
fn restored_from_drive(bin: &BinDir, t: &Trashed, to: &Path) -> io::Result<()> {
    crate::ops::sync_renamed(&t.files, to)?;
    if let Err(e) = bin.unlink_info(&info_name(item_name(&t.files)?)) {
        log::warn!("left the record of {} behind: {e}", t.files.display());
    }
    sync_records(t)?;
    bincap::gone(&t.files);
    Ok(())
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Put `held`, sent to the bin for a restore that then failed with `failed`, back to `name` in the
/// open folder `dir`, never through a link; when it stays in the bin, the error text saying so.
pub(crate) fn put_back_beneath(
    held: &Trashed,
    failed: &io::Error,
    dir: std::os::fd::BorrowedFd,
    name: &std::ffi::CStr,
) -> Result<(), String> {
    let again = match unmerge::put_back(held, dir, name) {
        Ok(()) => return Ok(()),
        Err(e) => reprisekit::ioerr::why(&e),
    };
    log::warn!(
        "trash: {} stays in the bin after a failed restore over it: {again}",
        held.original.display()
    );
    let why = reprisekit::ioerr::why(failed);
    Err(tr!("restore-held-stays", why = why.as_str(), name = held.name.as_str()))
}

/// Tests: [`empty`] of all that the trash at `root` holds, returning how many items went.
#[cfg(test)]
pub(crate) fn empty_in(root: &Path) -> io::Result<usize> {
    let Emptied { went, failed } = empty(&CountedBin::read(root)?, None);
    failed.map_or(Ok(went.len()), Err)
}

/// What [`empty`] did with one trash.
#[derive(Debug, Default)]
pub struct Emptied {
    /// The `files/` paths of the counted items that are gone, also when others failed.
    pub went: Vec<PathBuf>,
    /// The first failure, or [`io::ErrorKind::Interrupted`] for a cancel.
    pub failed: Option<io::Error>,
}

/// Delete what `counted` lists through [`BinDir`], each item while it still is that arrival, and
/// what a clearing did not erase to the end. An item that came since stays with its record. A
/// failed item keeps its record and the rest carry on; the first failure is named by its path in
/// the bin. Each file counts on `meter` when given; a cancel stops at once.
pub(crate) fn empty(counted: &CountedBin, meter: Option<&Meter>) -> Emptied {
    let root = counted.root();
    let mut went = Vec::new();
    let bin = match open_bin(root) {
        Ok(Some(bin)) => bin,
        Ok(None) => return Emptied::default(),
        // Nothing of a drive that is away was asked about.
        Err(e) if e.kind() == io::ErrorKind::NotFound && counted.items.is_empty() => {
            return Emptied::default();
        }
        Err(e) => {
            let failed = Some(e);
            return Emptied { went, failed };
        }
    };
    // Records that may name nothing any more.
    let mut records = Vec::new();
    let mut failed = 0;
    let mut first: Option<io::Error> = None;
    let mut fail = |e: io::Error| {
        failed += 1;
        first.get_or_insert(e);
    };
    for (name, arrival) in &counted.items {
        let path = root.join("files").join(name);
        let erased = (|| {
            if let Some(m) = meter {
                m.set_current(&listed_name(&bin, root, name));
                m.hold()?;
            }
            crate::ops::erase_warned(&path, || erase_arrival(&bin, &path, Some(arrival), meter))
                .map_err(|e| crate::ops::in_tree(Path::new(&listed_name(&bin, root, name)), e))
        })();
        match erased {
            Ok(Went::Other) => continue,
            Ok(Went::Gone) => records.push((info_name(name), arrival)),
            Ok(Went::Erased) => {
                if let Err(e) = forget_record(&bin, &info_name(name), arrival) {
                    fail(e);
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {
                let failed = Some(e);
                return Emptied { went, failed };
            }
            Err(e) => {
                fail(e);
                continue;
            }
        }
        went.push(path);
    }
    records.extend((counted.lone.iter()).map(|(record, arrival)| (record.clone(), arrival)));
    if let Ok(left) = bin.files() {
        let left: HashSet<OsString> = left.into_iter().collect();
        for (record, arrival) in records {
            if !item_of(&record).is_some_and(|name| left.contains(name))
                && let Err(e) = forget_record(&bin, &record, arrival)
            {
                fail(e);
            }
        }
    }
    for aside in bin.left_aside() {
        if let Err(e) = bin.erase_aside(&aside) {
            fail(crate::ops::in_tree(Path::new(&aside), e));
        }
    }
    if let Err(e) = bin.clear_strays() {
        log::warn!("trash: left a link or the size cache in {}: {e}", root.display());
    }
    let failed = first.map(|e| {
        let why = reprisekit::ioerr::why(&e);
        let text = tr!("empty-bin-not-deleted", failed = failed, error = why);
        io::Error::new(e.kind(), text)
    });
    Emptied { went, failed }
}

/// The name entry `name` of the trash at `root` shows under ([`Trashed::name`]), read from its
/// record; `name` itself when the record is missing or unreadable.
fn listed_name(bin: &BinDir, root: &Path, name: &std::ffi::OsStr) -> std::ffi::OsString {
    (bin.read_info(&info_name(name)).ok())
        .and_then(|body| original_path(&body, Some(root)))
        .and_then(|p| p.file_name().map(std::ffi::OsStr::to_os_string))
        .unwrap_or_else(|| name.to_os_string())
}

/// `folder` is [`Trashed::folder`].
pub fn trashinfo(original: &Path, when: i64, folder: Option<&Path>) -> String {
    let date = locale::strftime(&locale::localtime(when), c"%Y-%m-%dT%H:%M:%S");
    let folder = folder.map(|dir| format!("{FOLDER_KEY}={}\n", percent_encode(dir)));
    let path = percent_encode(original);
    format!("[Trash Info]\nPath={path}\nDeletionDate={date}\n{}", folder.unwrap_or_default())
}

pub fn percent_encode(path: &Path) -> String {
    let mut out = String::new();
    for &byte in path.as_os_str().as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                out.push(byte as char);
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// Undo URL percent-encoding into the raw bytes, which need not be
/// UTF-8; bad sequences are kept literally.
pub fn percent_decode(s: &str) -> Vec<u8> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = |b: u8| (b as char).to_digit(16);
            if let (Some(hi), Some(lo)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push((hi * 16 + lo) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

/// [`stems`] as text.
fn candidates(name: &str) -> impl Iterator<Item = String> {
    stems(std::ffi::OsStr::new(name)).map(|c| c.to_string_lossy().into_owned())
}

/// The freedesktop-style names to try for `name`, in order: `x.txt`, then `x.2.txt`, `x.3.txt`...
/// (no extension: `x`, `x.2`, `x.3`...), each cut so its [`info_name`] fits `NAME_MAX`.
pub(crate) fn stems(name: &std::ffi::OsStr) -> impl Iterator<Item = std::ffi::OsString> {
    let max = crate::names::NAME_MAX - ".trashinfo".len();
    crate::names::numbered_within(name, |n| format!(".{n}"), max)
}

fn create_dir(dir: &Path) -> io::Result<()> {
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)
}

/// The copy lands whole or not at all. Then what it read goes from `from`; the [`LeftOut`] has
/// what stayed. A link says `says` at `to`, or else what it says now.
fn copy_then_remove(
    from: &Path,
    to: &Path,
    says: Option<&Path>,
    stop: &AtomicBool,
    stuck: Stuck,
) -> io::Result<LeftOut> {
    refuse_mount_point(from)?;
    let meta = std::fs::symlink_metadata(from)?;
    let (kind, top) = (meta.file_type(), crate::ops::Top::is(&meta));
    if kind.is_dir() {
        refuse_holding_mount(from)?;
    }
    if stuck == Stuck::Refuse {
        crate::ops::refuse_stuck_move(from, stop)?;
    }
    let link = kind
        .is_symlink()
        .then(|| says.map_or_else(|| crate::ops::links::read(from), |s| Ok(s.to_path_buf())))
        .transpose()?;
    let made = std::cell::RefCell::new(None);
    let read = std::cell::Cell::new(None);
    let make = |part: &crate::ops::Part| match &link {
        Some(target) => {
            read.set(Some(crate::ops::Ident::of(&meta)));
            crate::ops::links::make(target, part)
        }
        None if kind.is_dir() => {
            *made.borrow_mut() = Some(build_dir(from, top, part, stop)?);
            Ok(())
        }
        None => {
            read.set(Some(crate::ops::copy_read(from, top, part)?));
            Ok(())
        }
    };
    let dir = std::fs::File::open(to.parent().unwrap_or(Path::new(".")))?;
    crate::ops::land_part(to, make, |part| crate::ops::sync_landed(part, &dir, stop), stop)?;
    let stuck = |e: io::Error| {
        log::warn!(
            "reprisefs: moved {} to {}, but the original stays: {e}",
            from.display(),
            to.display()
        );
        Why::Stuck(reprisekit::ioerr::why(&e))
    };
    if crate::ops::go_on(stop).is_err() {
        return Ok(LeftOut::whole(Why::Stopped));
    }
    // The new name is on the disk before the original goes.
    let flushed = crate::ops::sync_renamed(to, to)
        .and_then(|()| crate::progress::flushing(|| crate::progress::sync_file(&dir)));
    if let Err(e) = flushed {
        return Ok(LeftOut::whole(stuck(e)));
    }
    let kept = crate::ops::kept_original(from, to.parent().unwrap_or(Path::new(".")));
    if let Some(mut kept) = kept {
        let skipped = made.into_inner().map(|made| made.into_left());
        kept.absorb(Path::new(""), skipped.unwrap_or_default());
        return Ok(kept);
    }
    if let Some(made) = made.into_inner() {
        let id = made.id().file_id();
        let left = crate::ops::erase_made(from, &made).unwrap_or_else(|e| {
            let mut left = LeftOut::whole(stuck(e));
            left.stayed = match crate::undo::file_id(from) {
                Some(now) if now == id => Stayed::Part(id),
                _ => Stayed::Nothing,
            };
            left
        });
        let mut out = made.into_left();
        out.stayed = left.stayed;
        out.absorb(Path::new(""), left);
        return Ok(out);
    }
    Ok(crate::ops::remove_moved(from, read.get(), None))
}

/// Never onto a taken name, which is `AlreadyExists`. A move to another drive copies, and fails
/// naming what it left at `from` ([`LeftOut::text`]).
pub fn move_to_free(from: &Path, to: &Path) -> io::Result<()> {
    let left = move_to_free_until(from, to, &AtomicBool::new(false));
    crate::ops::end_builds();
    let left = left?;
    match left.is_empty() {
        true => Ok(()),
        false => {
            let name = from.file_name().unwrap_or_default().to_string_lossy();
            Err(io::Error::other(left.text(&name, true).text))
        }
    }
}

/// [`move_to_free`], whose copy to another file system is stopped by `stop` as [`copy_then_remove`]
/// stops it. Returns what a copy to another drive left at `from` ([`copy_then_remove`]).
pub(crate) fn move_to_free_until(from: &Path, to: &Path, stop: &AtomicBool) -> io::Result<LeftOut> {
    move_free(from, to, Some(stop), Stuck::Leave)
}

/// [`move_to_free_until`] refusing before the copy an original it could not remove after it, for a
/// put or its Undo; a restore from the bin keeps what will not go listed there instead.
pub(crate) fn move_whole_until(from: &Path, to: &Path, stop: &AtomicBool) -> io::Result<LeftOut> {
    move_free(from, to, Some(stop), Stuck::Refuse)
}

/// [`move_whole_until`] of link `from`, which says `says` once at `to`: a new link lands there
/// before the old one goes.
pub(crate) fn move_link_until(
    from: &Path,
    to: &Path,
    says: &Path,
    stop: &AtomicBool,
) -> io::Result<LeftOut> {
    crate::ops::go_on(stop)?;
    copy_then_remove(from, to, Some(says), stop, Stuck::Refuse)
}

/// [`move_to_free`] that refuses to cross file systems (`CrossesDevices`).
pub(crate) fn rename_free(from: &Path, to: &Path) -> io::Result<()> {
    move_free(from, to, None, Stuck::Leave).map(drop)
}

/// What a move that copies does about an original it could not remove after the copy.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stuck {
    Refuse,
    Leave,
}

#[cfg(test)]
thread_local! {
    /// Tests: a move's rename fails as crossing mounts (`EXDEV`), as between two mounts of one
    /// drive, so it copies.
    pub(crate) static CROSS_MOUNTS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Tests: runs with the trash a Delete picked, after the item is measured and before
    /// anything in the trash is opened.
    pub(crate) static PICKED: std::cell::Cell<Option<fn(&Path)>> =
        const { std::cell::Cell::new(None) };
}

/// [`move_to_free`], stopped by the flag in `copy`. Without it a move onto another file system
/// fails with `CrossesDevices`, and the caller flushes the rename.
fn move_free(
    from: &Path,
    to: &Path,
    copy: Option<&AtomicBool>,
    stuck: Stuck,
) -> io::Result<LeftOut> {
    if crate::ops::mounted_at(from) {
        return Err(crate::ops::mount_root_error(from));
    }
    if let Some(stop) = copy {
        crate::ops::go_on(stop)?;
    }
    let placed = copy.and_then(|_| Placed::of(from));
    if same_file_other_case(from, to) {
        return rename_case(from, to).and_then(|()| unless_stopped(from, to, copy, placed));
    }
    if let Some((old, new)) = on_gadget(from, to) {
        // gvfs lets two entries of a phone's folder share a name, so this check is the only refusal.
        if gadget_name_taken(&old, &new)? {
            return Err(taken_error(to));
        }
        if let Some(renamed) = gadget_rename(&old, &new) {
            return renamed.and_then(|()| unless_stopped(from, to, copy, placed));
        }
    }
    #[cfg(test)]
    if let Some(stop) = copy
        && CROSS_MOUNTS.get()
        && std::fs::symlink_metadata(to).is_err()
    {
        return copy_then_remove(from, to, None, stop, stuck);
    }
    use std::os::fd::AsFd;
    let (from_dir, from_name) = crate::ops::parent_and_name(from)?;
    let (to_dir, to_name) = crate::ops::parent_and_name(to)?;
    match crate::ops::at::rename_free(from_dir.as_fd(), &from_name, to_dir.as_fd(), &to_name) {
        Ok(()) => {
            #[cfg(test)]
            crate::testfs::dead::at("rename", to);
            unless_stopped(from, to, copy, placed)
        }
        Err(e) => match e.raw_os_error() {
            Some(libc::EEXIST) => Err(taken_error(to)),
            // The kernel says so before it looks at `to`.
            Some(libc::EXDEV) if std::fs::symlink_metadata(to).is_ok() => Err(taken_error(to)),
            Some(libc::EXDEV) => match copy {
                Some(stop) => copy_then_remove(from, to, None, stop, stuck),
                None => Err(io::Error::new(io::ErrorKind::CrossesDevices, tr!("move-other-drive"))),
            },
            _ => Err(e),
        },
    }
}

/// Flushes a rename of `from` to `to`. One that returned with `stop` set goes back while `to` holds
/// what it `placed`, failing `Interrupted`; else it stays, and the job reports it landed after all.
fn unless_stopped(
    from: &Path,
    to: &Path,
    stop: Option<&AtomicBool>,
    placed: Option<Placed>,
) -> io::Result<LeftOut> {
    let Some(stop) = stop else {
        return Ok(LeftOut::default());
    };
    let Err(stopped) = crate::ops::go_on(stop) else {
        return crate::ops::sync_renamed(from, to).map(|()| LeftOut::default());
    };
    if !placed.is_some_and(|p| p.at(to)) {
        log::warn!(
            "reprisefs: {} moved to {} after its job stopped, and that name holds another entry since",
            from.display(),
            to.display()
        );
        return Ok(LeftOut::default());
    }
    // A save at `to` from the check until this rename returns moves back with it.
    match rename_free(to, from) {
        Ok(()) => crate::ops::sync_renamed(to, from).and(Err(stopped)),
        Err(e) => {
            log::warn!(
                "reprisefs: {} moved to {} after its job stopped, and stays: {e}",
                from.display(),
                to.display()
            );
            Ok(LeftOut::default())
        }
    }
}

/// `from` and `to` with their folder resolved, when they name entries of one folder on a phone or
/// camera gvfs mounted, where a rename goes through gvfs ([`gadget_rename`]): its FUSE folder
/// renames a file there by copying it whole through the device, and refuses a folder (`EXDEV`).
fn on_gadget(from: &Path, to: &Path) -> Option<(PathBuf, PathBuf)> {
    #[cfg(test)]
    if GADGET_RENAME.get().is_some() {
        return Some((from.to_path_buf(), to.to_path_buf()));
    }
    let dir = from.parent().filter(|d| Some(*d) == to.parent())?;
    let (old, new) = (from.file_name()?, to.file_name()?);
    let dir = std::fs::canonicalize(dir).ok()?;
    let root = crate::ops::gvfs_root(&dir)?;
    crate::ops::gadget_folder(&dir, &root).then(|| (dir.join(old), dir.join(new)))
}

/// Whether `to` is taken on a phone, whose folder may fold case: by any entry of the folder's
/// listing under that name in any case, except `from` itself. Only the listing counts: gvfs's FUSE
/// mount answers a lookup of a name renamed away a moment ago (by `gio rename`, which it does not
/// see) for about a second. A listing that fails (a slow phone) fails.
fn gadget_name_taken(from: &Path, to: &Path) -> io::Result<bool> {
    match from.file_name() {
        Some(own) => listed_in_any_case(to, Some(own)),
        None => Ok(false),
    }
}

/// How a batch putting several names into `dir` tells each taken ([`name_taken`]): in a phone's or
/// camera's folder by its listing, read once; elsewhere by a lookup per name.
pub(crate) struct Names {
    gadget: Option<io::Result<std::collections::HashSet<String>>>,
    /// The folder's names, read once for a large batch: a lookup each takes too long on a slow share.
    /// None where a lookup tells more or costs less ([`listed_plain`]).
    listed: Option<std::collections::HashSet<String>>,
}

/// The size of a batch past which [`Names`] lists the folder: one or two items never wait for the
/// listing of a folder of many thousands.
const LISTS_PAST: usize = 64;

/// How many entries for each name of a batch [`Names`] lists before it looks each name up instead.
const LISTED_PER_NAME: usize = 32;

impl Names {
    pub(crate) fn of(dir: &Path) -> Names {
        Names::of_batch(dir, 1)
    }

    /// [`Names::of`] for a batch of `count` names.
    pub(crate) fn of_batch(dir: &Path, count: usize) -> Names {
        let probe = dir.join("probe");
        let gadget = on_gadget(&probe, &probe).map(|(_, at)| listed(at.parent().unwrap_or(dir)));
        let lists = gadget.is_none() && count > LISTS_PAST;
        Names {
            gadget,
            listed: (lists.then(|| listed_plain(dir, count * LISTED_PER_NAME))).flatten(),
        }
    }

    pub(crate) fn taken(&self, path: &Path) -> io::Result<bool> {
        let name = || path.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
        let plain = || path.file_name().is_some_and(|n| n.is_ascii());
        match &self.gadget {
            // The listing answers for ASCII names alone: an accented letter has two spellings.
            None => Ok(match &self.listed {
                Some(listed) if plain() && !listed.contains(&name()) => false,
                _ => std::fs::symlink_metadata(path).is_ok(),
            }),
            Some(Ok(names)) => Ok(names.contains(&name())),
            Some(Err(e)) => Err(io::Error::new(e.kind(), e.to_string())),
        }
    }
}

/// The names `dir` lists, in lower case.
fn listed(dir: &Path) -> io::Result<std::collections::HashSet<String>> {
    let mut names = std::collections::HashSet::new();
    for entry in std::fs::read_dir(dir)? {
        let name = entry?.file_name();
        #[cfg(test)]
        if UNLISTED.with_borrow(|u| u.as_deref() == Some(name.as_os_str())) {
            continue;
        }
        names.insert(name.to_string_lossy().to_lowercase());
    }
    Ok(names)
}

/// The names `dir` lists, in lower case; None when it lists more than `most`, cannot be read, or lists
/// one a drive may take for a plain ASCII name ([`folds_to_ascii`]), which only a lookup tells.
fn listed_plain(dir: &Path, most: usize) -> Option<std::collections::HashSet<String>> {
    let mut names = std::collections::HashSet::new();
    for entry in std::fs::read_dir(dir).ok()? {
        let name = entry.ok()?.file_name().into_string().ok()?;
        if names.len() == most || name.chars().any(folds_to_ascii) {
            return None;
        }
        names.insert(name.to_lowercase());
    }
    Some(names)
}

/// Whether a drive that ignores case may take `c`, no ASCII letter, for ASCII ones, as it takes
/// the long s for `s`, the sharp s for `ss` and the fi ligature for `fi`.
fn folds_to_ascii(c: char) -> bool {
    let folded = |c: char| c.is_ascii() || c.to_uppercase().any(|u| u.is_ascii());
    !c.is_ascii() && c.to_lowercase().any(folded)
}

/// Whether `to`'s folder lists an entry under its name in any case, other than `own`.
fn listed_in_any_case(to: &Path, own: Option<&std::ffi::OsStr>) -> io::Result<bool> {
    let (Some(dir), Some(name)) = (to.parent(), to.file_name()) else {
        return Ok(false);
    };
    let name = name.to_string_lossy().to_lowercase();
    for entry in std::fs::read_dir(dir)? {
        let other = entry?.file_name();
        #[cfg(test)]
        if UNLISTED.with_borrow(|u| u.as_deref() == Some(other.as_os_str())) {
            continue;
        }
        if Some(other.as_os_str()) != own && other.to_string_lossy().to_lowercase() == name {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The name the folder of `path` lists the file there under: a drive that ignores case finds the file
/// by its name in any case.
pub(crate) fn own_name(path: &Path) -> std::ffi::OsString {
    use std::os::unix::fs::MetadataExt;
    let asked = path.file_name().unwrap_or_default();
    let id = |name: &std::ffi::OsStr| {
        let m = std::fs::symlink_metadata(path.with_file_name(name)).ok()?;
        Some((m.dev(), m.ino()))
    };
    let text = asked.to_string_lossy();
    let lower = text.to_lowercase();
    let other = match text == lower {
        true => text.to_uppercase(),
        false => lower.clone(),
    };
    let it = id(asked);
    // Listing the folder is for a drive that finds the file in another case too.
    if it.is_none() || other == text || id(other.as_ref()) != it {
        return asked.to_owned();
    }
    let mut own = None;
    let dir = path.parent().map(std::fs::read_dir);
    for entry in dir.into_iter().flatten().flatten().flatten() {
        let name = entry.file_name();
        #[cfg(test)]
        if UNLISTED.with_borrow(|u| u.as_deref() == Some(name.as_os_str())) {
            continue;
        }
        if name == asked {
            return name;
        }
        if name.to_string_lossy().to_lowercase() == lower && id(&name) == it {
            own = Some(name);
        }
    }
    own.unwrap_or_else(|| asked.to_owned())
}

/// Renames `from` to `to` in one folder of a phone through gio ([`crate::netshare::rename_in_place`]);
/// None without gio. gio killed at its deadline counts as done when gvfs made the rename meanwhile.
fn gadget_rename(from: &Path, to: &Path) -> Option<io::Result<()>> {
    let rename = crate::netshare::rename_in_place;
    #[cfg(test)]
    let rename = GADGET_RENAME.get().unwrap_or(rename);
    Some(match rename(from, to)? {
        Err(e) if e.kind() == io::ErrorKind::TimedOut && landed(from, to) => Ok(()),
        r => r,
    })
}

/// Whether gio's rename of `from` to `to` happened, by the folder's listing ([`gadget_name_taken`]
/// says why not by a lookup).
fn landed(from: &Path, to: &Path) -> bool {
    let listed = |p: &Path| match (p.parent(), p.file_name()) {
        (Some(dir), Some(name)) => {
            std::fs::read_dir(dir).map(|d| d.flatten().any(|e| e.file_name() == name)).ok()
        }
        _ => None,
    };
    listed(to) == Some(true) && listed(from) == Some(false)
}

/// What a rename put at a name, to tell it from another writer's save there since. sshfs keeps the
/// inode of a name saved over, so a file's size and time count; gvfs gives an entry renamed on a
/// phone a new inode, so there only kind and size do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Placed {
    id: Option<(u64, u64)>,
    kind: u32,
    size: Option<u64>,
    mtime: Option<(i64, i64)>,
}

impl Placed {
    /// The entry at `path`, a link taken as a link; None when the name is free.
    pub(crate) fn of(path: &Path) -> Option<Placed> {
        let m = std::fs::symlink_metadata(path).ok()?;
        Some(Placed::from(&m, on_gadget(path, path).is_some()))
    }

    fn from(m: &std::fs::Metadata, gadget: bool) -> Placed {
        use std::os::unix::fs::MetadataExt;
        let file = !m.is_dir();
        Placed {
            id: (!gadget).then(|| (m.dev(), m.ino())),
            kind: m.mode() & libc::S_IFMT,
            size: file.then(|| m.size()),
            mtime: (file && !gadget).then(|| (m.mtime(), m.mtime_nsec())),
        }
    }

    /// Its device and inode; None in a phone's or camera's folder.
    pub(crate) fn id(self) -> Option<(u64, u64)> {
        self.id
    }

    /// Whether `path` still holds it.
    pub(crate) fn at(self, path: &Path) -> bool {
        std::fs::symlink_metadata(path).is_ok_and(|m| Placed::from(&m, self.id.is_none()) == self)
    }
}

/// Whether something holds `path`'s name: in a phone's or camera's folder by the folder's listing
/// ([`gadget_name_taken`]), elsewhere by a lookup (a dangling link counts).
pub(crate) fn name_taken(path: &Path) -> io::Result<bool> {
    match on_gadget(path, path) {
        Some((_, at)) => listed_in_any_case(&at, None),
        None => Ok(std::fs::symlink_metadata(path).is_ok()),
    }
}

pub(crate) fn taken_error(path: &Path) -> io::Error {
    let said = tr!("name-taken", path = crate::netshare::shown_path(path));
    io::Error::new(io::ErrorKind::AlreadyExists, said)
}

#[cfg(test)]
pub(crate) type Rename = fn(&Path, &Path) -> Option<io::Result<()>>;

#[cfg(test)]
thread_local! {
    /// Tests: the stand-in for gio that makes every rename on this thread one on a phone.
    pub(crate) static GADGET_RENAME: std::cell::Cell<Option<Rename>> = const { std::cell::Cell::new(None) };
    /// Tests: a name a phone's folder no longer lists, which a lookup still answers for a moment.
    pub(crate) static UNLISTED: std::cell::RefCell<Option<std::ffi::OsString>> =
        const { std::cell::RefCell::new(None) };
}

/// Whether `to` is `from`'s own directory entry under a name that differs
/// only in case: same folder, same inode. Two hard links with such names
/// match too; `rename_case` then finds `to` taken and refuses.
fn same_file_other_case(from: &Path, to: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let (Some(a), Some(b)) =
        (from.file_name().and_then(|n| n.to_str()), to.file_name().and_then(|n| n.to_str()))
    else {
        return false;
    };
    if a == b || a.to_lowercase() != b.to_lowercase() || from.parent() != to.parent() {
        return false;
    }
    match (std::fs::symlink_metadata(from), std::fs::symlink_metadata(to)) {
        (Ok(f), Ok(t)) => (f.dev(), f.ino()) == (t.dev(), t.ino()),
        _ => false,
    }
}

/// Renames `from` to `to`, which differs only in case, through a free number after its name: a
/// direct rename would be one onto itself. The caller flushes the two as one.
fn rename_case(from: &Path, to: &Path) -> io::Result<()> {
    let dir = from.parent().unwrap_or(Path::new("."));
    let via = crate::ops::unique_path(dir, from.file_name().unwrap_or_default());
    rename_free(from, &via)?;
    rename_free(&via, to).inspect_err(|_| {
        let _ = rename_free(&via, from);
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::at::{c_name, c_path, cwd, open_dir};
    use crate::testfs::dead;
    use reprisebus::testsession::TestDir as _;
    use std::fs;
    use std::os::fd::AsFd;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    #[test]
    fn only_a_folder_inside_a_phone_or_camera_share_is_a_gadget_folder() {
        let root = Path::new("/run/user/1000/gvfs");
        for (dir, gadget) in [
            ("/run/user/1000/gvfs/mtp:host=Pixel/Internal shared storage", true),
            ("/run/user/1000/gvfs/mtp:host=Pixel", true),
            ("/run/user/1000/gvfs/gphoto2:host=Cam/DCIM", true),
            ("/run/user/1000/gvfs/smb-share:server=nas,share=media", false),
            ("/run/user/1000/gvfs", false),
            ("/home/u/mtp:host=Pixel", false),
        ] {
            assert_eq!(crate::ops::gadget_folder(Path::new(dir), root), gadget, "{dir}");
        }
    }

    #[test]
    fn move_to_free_refuses_a_dangling_symlink_in_the_way() {
        let t = tempfile::tempdir().unwrap();
        let (from, to) = (t.path().join("a.txt"), t.path().join("b.txt"));
        fs::write(&from, "a").unwrap();
        std::os::unix::fs::symlink(t.path().join("gone"), &to).unwrap();
        let e = move_to_free(&from, &to).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::AlreadyExists);
        assert!(fs::symlink_metadata(&to).unwrap().file_type().is_symlink());
        assert_eq!(fs::read_to_string(&from).unwrap(), "a");
    }

    #[test]
    fn rename_case_moves_the_file_to_the_new_case() {
        let t = tempfile::tempdir().unwrap();
        let (from, to) = (t.path().join("notes.txt"), t.path().join("Notes.txt"));
        fs::write(&from, "n").unwrap();
        std::thread::scope(|s| {
            let via = t.path().join("notes (2).txt");
            dead::hold("rename", &via);
            let renamed = s.spawn(|| rename_case(&from, &to));
            let shown = std::panic::catch_unwind(|| dead::reached_soon("rename", &via));
            dead::let_go("rename", &via);
            shown.expect("no hidden name in between");
            renamed.join().unwrap().unwrap();
        });
        assert!(!from.exists());
        assert_eq!(fs::read_to_string(&to).unwrap(), "n");
        let left: Vec<_> = fs::read_dir(t.path()).unwrap().collect();
        assert_eq!(left.len(), 1, "only Notes.txt is left");
    }

    #[test]
    fn a_phone_rename_refuses_a_name_taken_in_any_case_before_gio_and_falls_back_without_gio() {
        let t = tempfile::tempdir().unwrap();
        let at = |n: &str| t.path().join(n);
        fs::write(at("a.jpg"), "a").unwrap();
        fs::write(at("b.jpg"), "b").unwrap();
        GADGET_RENAME.set(Some(|_: &Path, _: &Path| panic!("gio ran on a taken name")));
        for taken in ["b.jpg", "B.jpg"] {
            let e = move_to_free(&at("a.jpg"), &at(taken)).unwrap_err();
            assert_eq!(e.kind(), io::ErrorKind::AlreadyExists, "{taken}");
        }
        GADGET_RENAME.set(Some(|_: &Path, _: &Path| None));
        move_to_free(&at("a.jpg"), &at("A.jpg")).unwrap();
        GADGET_RENAME.set(None);
        assert_eq!(fs::read_to_string(at("A.jpg")).unwrap(), "a");
        assert_eq!(fs::read_to_string(at("b.jpg")).unwrap(), "b");
        assert!(!at("a.jpg").exists());
    }

    #[test]
    fn a_phone_rename_gio_gave_up_on_counts_only_once_the_new_name_replaced_the_old() {
        let t = tempfile::tempdir().unwrap();
        let at = |n: &str| t.path().join(n);
        fs::write(at("a.jpg"), "a").unwrap();
        GADGET_RENAME.set(Some(|from: &Path, to: &Path| {
            fs::rename(from, to).unwrap();
            Some(Err(io::ErrorKind::TimedOut.into()))
        }));
        move_to_free(&at("a.jpg"), &at("c.jpg")).unwrap();
        GADGET_RENAME.set(Some(|_: &Path, _: &Path| Some(Err(io::ErrorKind::TimedOut.into()))));
        let e = move_to_free(&at("c.jpg"), &at("d.jpg")).unwrap_err();
        GADGET_RENAME.set(None);
        assert_eq!(e.kind(), io::ErrorKind::TimedOut);
        assert_eq!(fs::read_to_string(at("c.jpg")).unwrap(), "a");
        assert!(!at("d.jpg").exists());
    }

    #[test]
    fn a_phone_folder_that_fails_to_list_before_a_copy_leaves_the_check_to_the_rename() {
        let t = tempfile::tempdir().unwrap();
        let unlisted = |mode| fs::set_permissions(t.path(), fs::Permissions::from_mode(mode));
        unlisted(0o300).unwrap();
        GADGET_RENAME.set(Some(|_: &Path, _: &Path| None));
        let landed = crate::ops::land_part(
            &t.path().join("a.jpg"),
            |part| fs::write(part, "a"),
            |_| unlisted(0o700),
            &AtomicBool::new(false),
        );
        GADGET_RENAME.set(None);
        unlisted(0o700).unwrap();
        landed.unwrap();
        assert_eq!(fs::read_to_string(t.path().join("a.jpg")).unwrap(), "a");
    }

    #[test]
    fn a_name_in_a_phone_folder_is_taken_by_the_listing_in_any_case() {
        let t = tempfile::tempdir().unwrap();
        let at = |n: &str| t.path().join(n);
        fs::write(at("a.jpg"), "a").unwrap();
        GADGET_RENAME.set(Some(|_: &Path, _: &Path| None));
        let taken = ["a.jpg", "A.JPG", "b.jpg"].map(|n| name_taken(&at(n)).unwrap());
        GADGET_RENAME.set(None);
        assert_eq!(taken, [true, true, false]);
        assert!(!name_taken(&at("A.JPG")).unwrap(), "elsewhere a lookup decides");
    }

    #[test]
    fn a_hard_link_under_another_case_is_a_taken_name() {
        let t = tempfile::tempdir().unwrap();
        let (from, to) = (t.path().join("a.txt"), t.path().join("A.txt"));
        fs::write(&from, "a").unwrap();
        fs::hard_link(&from, &to).unwrap();
        assert!(same_file_other_case(&from, &to));
        let e = move_to_free(&from, &to).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::AlreadyExists);
        assert!(from.exists() && to.exists());
        let left: Vec<_> = fs::read_dir(t.path()).unwrap().collect();
        assert_eq!(left.len(), 2, "no rename leftover");
    }

    fn root() -> (tempfile::TempDir, PathBuf) {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("Trash");
        (t, root)
    }

    fn drives() -> (tempfile::TempDir, Bins, PathBuf) {
        let t = tempfile::tempdir().unwrap();
        let home = t.path().join("home/.local/share/Trash");
        let drive = t.folder("media/STICK");
        let bins = Bins::new(home, vec![t.path().to_path_buf(), drive.clone()]);
        (t, bins, drive)
    }

    fn uid() -> u32 {
        rustix::process::getuid().as_raw()
    }

    #[test]
    fn a_file_on_another_drive_goes_to_that_drives_own_trash() {
        let (_t, bins, drive) = drives();
        let src = drive.file("docs/x.txt", "x");
        assert!(bins.recyclable(&src));

        let put = bins.trash(&src, None).unwrap();

        let root = drive.join(format!(".Trash-{}", uid()));
        assert_eq!(put.files, root.join("files/x.txt"));
        let mode = fs::metadata(&root).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700, "the drive trash is private");
        let info = fs::read_to_string(&put.info).unwrap();
        assert_eq!(info.lines().nth(1), Some("Path=docs/x.txt"), "relative");
        assert!(!bins.home.exists());

        let found = trashed(&put.files).unwrap();
        assert_eq!(found.original, src);
        restore_free(&found).unwrap();
        assert_eq!(fs::read_to_string(&src).unwrap(), "x");
    }

    #[test]
    fn an_item_in_a_trash_is_never_trashed_again() {
        let (_t, bins, drive) = drives();
        fs::create_dir_all(drive.join("docs/inner")).unwrap();
        let put = bins.trash(&drive.join("docs"), None).unwrap();
        let record = fs::read_to_string(&put.info).unwrap();
        for item in [put.files.clone(), put.files.join("inner")] {
            let refused = bins.trash(&item, None).unwrap_err();
            assert_eq!(refused.kind(), io::ErrorKind::InvalidInput, "{item:?}");
            assert_eq!(refused.to_string(), "it is in the Recycle Bin already");
        }
        assert!(put.files.join("inner").is_dir());
        assert_eq!(fs::read_to_string(&put.info).unwrap(), record);
        assert_eq!(names(put.info.parent().unwrap()).len(), 1);
    }

    #[test]
    fn a_drive_trash_swapped_for_a_link_refuses_the_delete() {
        let (_t, bins, drive) = drives();
        let src = drive.file("x.txt", "x");
        let away = drive.join("away");
        fs::create_dir_all(away.join("files")).unwrap();
        fs::create_dir_all(away.join("info")).unwrap();
        PICKED.set(Some(|root| {
            fs::rename(root, root.with_file_name("aside")).unwrap();
            std::os::unix::fs::symlink(root.with_file_name("away"), root).unwrap();
        }));

        let refused = bins.trash(&src, None);
        PICKED.set(None);

        assert!(refused.is_err(), "{refused:?}");
        assert_eq!(read(&src), "x");
        assert!(names(&away.join("files")).is_empty());
        assert!(names(&away.join("info")).is_empty());
    }

    #[test]
    fn a_drive_delete_refuses_a_folder_swapped_for_a_link_after_measuring() {
        let (_t, bins, drive) = drives();
        for dir in ["proj", "private"] {
            fs::create_dir(drive.join(dir)).unwrap();
            fs::write(drive.join(dir).join("x.txt"), dir).unwrap();
        }
        PICKED.set(Some(|root| {
            let drive = root.parent().unwrap();
            fs::rename(drive.join("proj"), drive.join("aside")).unwrap();
            std::os::unix::fs::symlink(drive.join("private"), drive.join("proj")).unwrap();
        }));

        let refused = bins.trash(&drive.join("proj/x.txt"), None);
        PICKED.set(None);

        assert!(refused.is_err(), "{refused:?}");
        assert_eq!(read(&drive.join("aside/x.txt")), "proj");
        assert_eq!(read(&drive.join("private/x.txt")), "private");
    }

    #[test]
    fn undo_of_a_drive_delete_refuses_a_parent_swapped_for_a_link() {
        let (t, bins, drive) = drives();
        let work = drive.folder("Work");
        work.file("a.txt", "a");
        let put = bins.trash(&work.join("a.txt"), None).unwrap();
        let outside = t.folder("outside");
        fs::rename(&work, drive.join("Moved")).unwrap();
        std::os::unix::fs::symlink(&outside, &work).unwrap();

        let mut out = crate::undo::Reversed::default();
        let undone = crate::undo::Undoable::trashed(put.clone()).reverse(
            Some(&bins),
            &[],
            false,
            crate::undo::Since::Restored,
            &mut out,
        );

        assert!(undone.is_err(), "{undone:?}");
        assert!(names(&outside).is_empty());
        assert_eq!(read(&put.files), "a");
        assert!(put.info.exists());
    }

    #[test]
    fn undo_and_redo_of_a_delete_touch_nothing_where_a_link_in_place_of_its_folder_leads() {
        for (base, linked) in ["home", "media/STICK"].map(|b| [(b, false), (b, true)]).concat() {
            let (t, mut bins, _) = drives();
            bins.history = SharedUndo::at(t.path().join("history"));
            let (real, link) = (t.folder(base), t.path().join("link"));
            std::os::unix::fs::symlink(&real, &link).unwrap();
            let work = if linked { link } else { real }.folder("Work");
            let at = work.file("a.txt", "a");
            Trashing::into(Some(bins.clone())).trash(&at, None).unwrap();
            let away = t.folder("away");
            for back in [true, false] {
                let turn = (&bins.history, !back);
                crate::undo::tests::turned_past_a_link(turn, &bins, (&work, &away));
                assert_eq!(at.exists(), back, "{base}, linked {linked}");
            }
        }
    }

    #[test]
    fn undo_of_a_drive_delete_needs_only_search_permission_above_the_folder() {
        let (_t, bins, drive) = drives();
        let shared = drive.join("shared");
        let mine = shared.folder("me");
        let src = mine.file("a.txt", "a");
        fs::set_permissions(&shared, fs::Permissions::from_mode(0o311)).unwrap();
        let put = bins.trash(&src, None).unwrap();

        let undone = restore(&put);
        fs::set_permissions(&shared, fs::Permissions::from_mode(0o755)).unwrap();

        undone.unwrap();
        assert_eq!(read(&src), "a");
        assert!(!put.info.exists());
    }

    #[test]
    fn undo_of_a_drive_delete_copies_nothing_across_mounts() {
        let (_t, bins, drive) = drives();
        let src = drive.file("a.txt", "a");
        let put = bins.trash(&src, None).unwrap();

        CROSS_MOUNTS.set(true);
        let undone = restore(&put);
        CROSS_MOUNTS.set(false);

        assert_eq!(undone.map(drop).unwrap_err().kind(), io::ErrorKind::CrossesDevices);
        assert!(!src.exists());
        assert_eq!(read(&put.files), "a");
    }

    #[test]
    fn a_bin_entry_is_named_by_its_trash_files_folder() {
        let u = uid();
        let tmp = tempfile::tempdir().unwrap();
        let _bin = TempBin::at(tmp.path());
        let home = tmp.path().join("Trash");
        assert!(names_bin_entry(&home.join("files/a.txt")));
        assert!(!names_bin_entry(&home.join("info/a.txt.trashinfo")));
        assert!(!names_bin_entry(&home.join("files")));
        let drive = PathBuf::from("/run/media/u/USB");
        assert!(names_bin_entry(&drive.join(format!(".Trash-{u}/files/a"))));
        assert!(names_bin_entry(&drive.join(format!(".Trash/{u}/files/a"))));
        assert!(!names_bin_entry(&drive.join(format!(".Trash-{}/files/a", u + 1))));
        assert!(!names_bin_entry(Path::new("/home/u/files/a.txt")));
    }

    #[test]
    fn a_folder_within_a_trash_is_any_below_its_files_or_info() {
        let u = uid();
        let tmp = tempfile::tempdir().unwrap();
        let _bin = TempBin::at(tmp.path());
        let home = tmp.path().join("Trash");
        for inside in ["files", "info", "files/a", "files/a/b/c"] {
            assert!(within_bin(&home.join(inside)), "{inside} is in the trash");
        }
        let drive = PathBuf::from("/run/media/u/USB");
        assert!(within_bin(&drive.join(format!(".Trash-{u}/info"))));
        assert!(within_bin(&drive.join(format!(".Trash/{u}/files/a/b"))));
        assert!(!within_bin(&home), "the trash's own folder holds no items");
        assert!(!within_bin(&drive));
        assert!(!within_bin(Path::new("/home/u/files/a")));
    }

    #[test]
    fn a_trash_folder_reached_by_another_path_is_within_it() {
        let tmp = tempfile::tempdir().unwrap();
        let real = tmp.path().join("real");
        std::os::unix::fs::symlink(&real, tmp.path().join("alias")).unwrap();
        let _bin = TempBin::at(&tmp.path().join("alias"));
        let trash = real.join("Trash");
        for dir in ["Trash/files", "Trash/expunged/a", "Documents"] {
            fs::create_dir_all(real.join(dir)).unwrap();
        }
        let link = tmp.path().join("binlink");
        std::os::unix::fs::symlink(trash.join("files"), &link).unwrap();
        assert!(within_bin(&trash.join("files")), "the trash's real path");
        assert!(within_bin(&link), "a symlink to files/");
        assert!(within_bin(&trash.join("../Trash/files")));
        assert!(within_bin(&trash.join("expunged")));
        assert!(within_bin(&trash.join("expunged/a")));
        assert!(!within_bin(&real.join("Documents")));
        assert!(!within_bin(&real));
    }

    #[test]
    fn a_file_on_the_home_drive_goes_to_the_home_trash() {
        let (t, bins, _drive) = drives();
        let src = t.path().join("home/x.txt");
        fs::create_dir_all(src.parent().unwrap()).unwrap();
        fs::write(&src, "x").unwrap();

        let put = bins.trash(&src, None).unwrap();

        assert_eq!(put.files, bins.home.join("files/x.txt"));
        let info = fs::read_to_string(&put.info).unwrap();
        assert_eq!(info.lines().nth(1).unwrap(), format!("Path={}", percent_encode(&src)));
    }

    #[test]
    fn a_sticky_shared_trash_takes_a_folder_per_user() {
        let (_t, bins, drive) = drives();
        let shared = drive.folder(".Trash");
        fs::set_permissions(&shared, fs::Permissions::from_mode(0o1777)).unwrap();
        let src = drive.file("x.txt", "x");

        let put = bins.trash(&src, None).unwrap();

        assert_eq!(put.files, shared.join(format!("{}/files/x.txt", uid())));
        assert_eq!(fs::read_to_string(&put.info).unwrap().lines().nth(1), Some("Path=x.txt"));
        assert_eq!(trashed(&put.files).unwrap().original, src);
    }

    #[test]
    fn a_shared_trash_without_the_sticky_bit_or_as_a_link_is_passed_over() {
        let (t, bins, drive) = drives();
        fs::create_dir(drive.join(".Trash")).unwrap();
        fs::set_permissions(drive.join(".Trash"), fs::Permissions::from_mode(0o777)).unwrap();
        let src = drive.file("x.txt", "x");
        let own = drive.join(format!(".Trash-{}", uid()));
        assert_eq!(bins.trash(&src, None).unwrap().files, own.join("files/x.txt"));

        let (_u, bins2, drive2) = drives();
        let elsewhere = t.folder("sticky");
        fs::set_permissions(&elsewhere, fs::Permissions::from_mode(0o1777)).unwrap();
        std::os::unix::fs::symlink(&elsewhere, drive2.join(".Trash")).unwrap();
        drive2.file("y.txt", "y");
        let put = bins2.trash(&drive2.join("y.txt"), None).unwrap();
        assert!(put.files.starts_with(drive2.join(format!(".Trash-{}", uid()))));
        assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0);
    }

    #[test]
    fn a_linked_drive_trash_is_not_used() {
        // Such a link is somebody else's doing and may lead anywhere.
        let (t, bins, drive) = drives();
        fs::create_dir(t.path().join("away")).unwrap();
        let own = drive.join(format!(".Trash-{}", uid()));
        std::os::unix::fs::symlink(t.path().join("away"), &own).unwrap();
        let src = drive.file("x.txt", "x");

        assert!(!bins.recyclable(&src));
        let e = bins.trash(&src, None).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::CrossesDevices);
        assert!(src.exists());
        assert_eq!(fs::read_dir(t.path().join("away")).unwrap().count(), 0);
    }

    #[test]
    fn a_drive_that_cannot_hold_a_trash_has_no_recycle_bin() {
        let (_t, bins, drive) = drives();
        let src = drive.file("x.txt", "x");
        fs::set_permissions(&drive, fs::Permissions::from_mode(0o555)).unwrap();

        let recyclable = bins.recyclable(&src);
        let e = bins.trash(&src, None).map(drop);

        fs::set_permissions(&drive, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(!recyclable);
        assert_eq!(e.unwrap_err().kind(), io::ErrorKind::CrossesDevices);
        assert!(src.exists());
        assert_eq!(fs::read_dir(&drive).unwrap().count(), 1, "nothing made");
    }

    #[test]
    fn a_network_share_has_no_recycle_bin_and_trashing_on_it_makes_nothing() {
        let (_t, mut bins, drive) = drives();
        let src = drive.file("x.txt", "x");
        bins.unlisted.insert(drive.clone());

        assert_eq!(bins.fate(&src), Fate::NoBin);
        assert_eq!(bins.measure(&src), None);
        let e = bins.trash(&src, None).map(drop);
        assert_eq!(e.unwrap_err().kind(), io::ErrorKind::CrossesDevices);
        assert!(src.exists());
        assert_eq!(fs::read_dir(&drive).unwrap().count(), 1, "nothing made");
        fs::remove_file(&src).unwrap();
        let e = bins.trash(&src, None).map(drop);
        assert_eq!(e.unwrap_err().kind(), io::ErrorKind::NotFound, "not for want of a bin");
    }

    #[test]
    fn erasing_an_entry_through_a_link_to_its_trash_takes_its_record_too() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join(format!(".Trash-{}", uid()));
        t.file("x.txt", "x");
        create_bin(&root).unwrap();
        trash_in(&root, &t.path().join("x.txt")).unwrap();
        let link = t.path().join("link");
        std::os::unix::fs::symlink(&root, &link).unwrap();

        let entry = link.join("files/x.txt");
        assert!(erase_with_record(&entry, crate::ops::Marked::at(&link), None).is_err());
        assert!(entry.exists(), "another item than the one asked about");
        erase_with_record(&entry, crate::ops::Marked::at(&entry), None).unwrap();

        assert!(!root.join("files/x.txt").exists());
        assert!(!root.join("info/x.txt.trashinfo").exists());
    }

    #[test]
    fn an_item_inside_a_trash_is_already_in_its_bin() {
        let t = tempfile::tempdir().unwrap();
        let item = t.path().join(format!(".Trash-{}/files/x.txt", uid()));
        fs::create_dir_all(item.parent().unwrap()).unwrap();
        fs::write(&item, "x").unwrap();
        let table = format!("/dev/a {} ext4 rw 0 0\n", t.path().display());
        let bins = Bins::from_table(t.path().join("home/Trash"), table.as_bytes());

        assert_eq!(bins.fate(&item), Fate::InBin);
    }

    #[test]
    fn an_automounted_drive_is_judged_by_the_mount_on_top_of_its_autofs_line() {
        let t = tempfile::tempdir().unwrap();
        let drive = t.folder("data");
        let src = drive.file("x.txt", "x");
        let (root, data) = (t.path().display(), drive.display());
        let table = format!(
            "/dev/a {root} ext4 rw 0 0\nsystemd-1 {data} autofs rw 0 0\n/dev/b {data} ext4 rw 0 0\n"
        );
        let bins = Bins::from_table(t.path().join("home/Trash"), table.as_bytes());
        assert_eq!(bins.fate(&src), Fate::Recycle);
        bins.trash(&src, None).unwrap();
        let own = drive.join(format!(".Trash-{}", uid()));
        assert!(bins.roots().contains(&own));

        let idle = format!("/dev/a {root} ext4 rw 0 0\nsystemd-1 {data} autofs rw 0 0\n");
        let bins = Bins::from_table(t.path().join("home/Trash"), idle.as_bytes());
        fs::write(&src, "x").unwrap();
        assert_eq!(bins.fate(&src), Fate::Recycle, "a Delete brings the drive up");
        assert!(!bins.roots().contains(&own), "listing leaves an idle automount alone");
    }

    #[test]
    fn an_automount_is_judged_by_what_it_brings_up() {
        let t = tempfile::tempdir().unwrap();
        let _bin = TempBin::at(t.path());
        let drive = t.folder("share");
        let src = drive.file("x.txt", "x");
        let (root, share) = (t.path().display(), drive.display());
        let idle = format!("/dev/a {root} ext4 rw 0 0\nsystemd-1 {share} autofs rw 0 0\n");
        let bins = Bins::from_table(t.path().join("home/Trash"), idle.as_bytes());
        let now = t.file("mounts", format!("{idle}/dev/b {share} ext4 rw 0 0\n"));
        set_mount_table(Some(now.clone()));
        assert_eq!(bins.fate(&src), Fate::Recycle, "a local drive keeps its bin");
        fs::write(&now, format!("{idle}srv:/x {share} nfs4 rw 0 0\n")).unwrap();
        assert_eq!(bins.fate(&src), Fate::NoBin, "a network share has none");
    }

    #[test]
    fn a_home_on_a_network_share_keeps_its_recycle_bin() {
        let (t, mut bins, drive) = drives();
        let src = t.path().join("home/x.txt");
        fs::create_dir_all(src.parent().unwrap()).unwrap();
        fs::write(&src, "x").unwrap();
        bins.unlisted.insert(t.path().to_path_buf());
        bins.unlisted.insert(drive);

        assert_eq!(bins.fate(&src), Fate::Recycle);
        let put = bins.trash(&src, None).unwrap();
        assert!(put.files.starts_with(&bins.home));
    }

    #[test]
    fn mixed_items_on_a_local_drive_and_a_share_are_told_apart() {
        let (t, mut bins, drive) = drives();
        let local = t.path().join("home/x.txt");
        fs::create_dir_all(local.parent().unwrap()).unwrap();
        fs::write(&local, "x").unwrap();
        let remote = drive.file("y.txt", "y");
        bins.unlisted.insert(drive);

        let fates = [bins.fate(&local), bins.fate(&remote)];
        assert_eq!(fates, [Fate::Recycle, Fate::NoBin]);
        let mode = bincap::delete_mode(true, &fates.map(|fate| (fate, None)), false);
        let erases = mode.plans.iter().map(bincap::Plan::erases);
        assert!(erases.eq([false, true]));
        assert!(mode.ask);
        assert_eq!(mode.no_bin, bincap::BinLack::Some { lacking: 1, in_bin: 0, kept: 1 });
    }

    #[test]
    fn asking_whether_a_drive_has_a_recycle_bin_makes_nothing() {
        let (_t, bins, drive) = drives();
        let src = drive.file("x.txt", "x");
        assert!(bins.recyclable(&src));
        assert_eq!(fs::read_dir(&drive).unwrap().count(), 1);
        // The mount point itself is an entry on the drive below it.
        assert_eq!(bins.bin_for(&drive, false), Some(bins.home.clone()));
    }

    #[test]
    fn roots_list_the_home_trash_then_each_drives_and_empty_clears_them_all() {
        let (t, mut bins, drive) = drives();
        let a = t.path().join("home/a.txt");
        fs::create_dir_all(a.parent().unwrap()).unwrap();
        fs::write(&a, "a").unwrap();
        let b = drive.file("b.txt", "b");
        bins.trash(&a, None).unwrap();
        bins.trash(&b, None).unwrap();
        let own = drive.join(format!(".Trash-{}", uid()));

        assert_eq!(bins.roots(), [bins.home.clone(), own.clone()]);
        assert_eq!(bins.drive_roots(&drive), std::slice::from_ref(&own));
        assert_eq!(bins.files_dirs(), [bins.home.join("files"), own.join("files")]);
        bins.mounts.push(drive.clone());
        assert_eq!(bins.roots().len(), 2);
        let ejected = Bins::new(bins.home.clone(), vec![t.path().to_path_buf()]);
        assert_eq!(ejected.roots(), [bins.home.clone()]);
        bins.unlisted.insert(drive.clone());
        assert_eq!(bins.roots(), [bins.home.clone()]);
        bins.unlisted.clear();

        assert_eq!(bins.counted().erase().unwrap(), 2);
        assert_eq!(fs::read_dir(own.join("files")).unwrap().count(), 0);
        assert_eq!(fs::read_dir(bins.home.join("files")).unwrap().count(), 0);
    }

    #[test]
    fn from_table_reads_the_mounts_and_leaves_kernel_and_network_ones_unlisted() {
        let table = b"proc /proc proc rw 0 0\n/dev/sdb1 /run/media/u/My\\040Stick vfat rw 0 0\n\
            srv:/x /mnt/nfs nfs4 rw 0 0\nhttps://dav.example.org/ /mnt/dav fuse rw 0 0\n\
            /dev/sda2 / ext4 rw 0 0\n";
        let bins = Bins::from_table(PathBuf::from("/h/Trash"), table);
        assert_eq!(
            bins.mounts,
            [
                PathBuf::from("/proc"),
                PathBuf::from("/run/media/u/My Stick"),
                PathBuf::from("/mnt/nfs"),
                PathBuf::from("/mnt/dav"),
                PathBuf::from("/"),
            ]
        );
        let mut unlisted: Vec<_> = bins.unlisted.iter().cloned().collect();
        unlisted.sort();
        assert_eq!(unlisted, ["/mnt/dav", "/mnt/nfs", "/proc"].map(PathBuf::from));
        let stick = Path::new("/run/media/u/My Stick");
        assert_eq!(bins.devices[stick], "/dev/sdb1");
        assert_eq!(bins.drive_key(stick), "/run/media/u/My Stick");
    }

    #[test]
    fn trash_in_moves_the_file_and_writes_info() {
        let (t, root) = root();
        let src = t.file("x.txt", "hi");

        let trashed = trash_in(&root, &src).unwrap();

        assert!(!src.exists());
        assert_eq!(fs::read_to_string(&trashed.files).unwrap(), "hi");
        assert_eq!(trashed.files, root.join("files/x.txt"));
        assert_eq!(trashed.info, root.join("info/x.txt.trashinfo"));

        let info = fs::read_to_string(&trashed.info).unwrap();
        assert!(info.starts_with("[Trash Info]\n"));
        let path_line = info.lines().nth(1).unwrap();
        assert_eq!(path_line, format!("Path={}", percent_encode(&src)));
        let date_line = info.lines().nth(2).unwrap();
        let date = date_line.strip_prefix("DeletionDate=").unwrap();
        let re_ok = date.len() == 19
            && date.as_bytes()[4] == b'-'
            && date.as_bytes()[7] == b'-'
            && date.as_bytes()[10] == b'T'
            && date.as_bytes()[13] == b':'
            && date.as_bytes()[16] == b':'
            && date
                .bytes()
                .enumerate()
                .all(|(i, b)| matches!(i, 4 | 7 | 10 | 13 | 16) || b.is_ascii_digit());
        assert!(re_ok, "DeletionDate {date:?} doesn't match YYYY-MM-DDThh:mm:ss");
    }

    #[test]
    fn trash_in_creates_the_trash_and_its_parents_private() {
        let (t, _) = root();
        let root = t.path().join("share/Trash");
        let src = t.file("x.txt", "1");

        trash_in(&root, &src).unwrap();

        for dir in ["share", "share/Trash", "share/Trash/files", "share/Trash/info"] {
            let mode = fs::metadata(t.path().join(dir)).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o700, "{dir} is 0700");
        }
    }

    #[test]
    fn trash_in_refuses_a_path_on_another_drive_and_leaves_it() {
        let (t, root) = root();
        assert!(recyclable_in(&root, &t.file("x.txt", "1")), "the root need not exist yet");
        // procfs is never the temp dir's file system.
        let other = Path::new("/proc/version");
        assert!(!recyclable_in(&root, other));

        let bins = Bins::new(root.clone(), Vec::new());
        let e = bins.trash(other, None).expect_err("another drive is refused");

        assert_eq!(e.kind(), io::ErrorKind::CrossesDevices);
        assert!(other.exists());
        assert!(!root.join("files").exists());
    }

    #[test]
    fn move_to_free_refuses_a_mount_point_as_its_source() {
        let t = tempfile::tempdir().unwrap();
        let to = t.path().join("root");

        let e = move_to_free(Path::new("/"), &to).unwrap_err();

        assert_eq!(e.kind(), io::ErrorKind::ResourceBusy);
        assert!(e.to_string().contains("mounted drive"), "{e}");
        assert!(!to.exists());
    }

    #[test]
    fn trash_in_numbers_a_same_named_file_freedesktop_style() {
        for (name, numbered) in [("x.txt", "x.2.txt"), ("x", "x.2")] {
            let (t, root) = root();
            let [a, b] = ["a", "b"].map(|dir| t.file(format!("{dir}/{name}"), dir));

            let first = trash_in(&root, &a).unwrap();
            let second = trash_in(&root, &b).unwrap();

            assert_eq!(first.files, root.join("files").join(name));
            assert_eq!(second.files, root.join("files").join(numbered));
            assert_eq!(second.info, root.join(format!("info/{numbered}.trashinfo")));
            assert!(second.info.exists() && first.info.exists());
            assert_eq!(second.name, name, "the name it had");
            assert_eq!(trashed(&second.files).unwrap().name, name, "the name it had");
        }
    }

    #[test]
    fn trash_in_skips_a_name_claimed_only_by_an_orphaned_info_file() {
        let (t, root) = root();
        let src = t.file("x.txt", "1");
        root.file("info/x.txt.trashinfo", "orphan, no files/x.txt");

        let trashed = trash_in(&root, &src).unwrap();

        assert_eq!(trashed.files, root.join("files/x.2.txt"));
        assert_eq!(trashed.info, root.join("info/x.2.txt.trashinfo"));
    }

    #[test]
    fn trash_in_skips_a_name_held_only_in_files_and_keeps_it() {
        // `files/x.txt` is a dangling link: a check that follows links sees the name as free.
        let (t, root) = root();
        let src = t.file("x.txt", "mine");
        fs::create_dir_all(root.join("files")).unwrap();
        let held = root.join("files/x.txt");
        std::os::unix::fs::symlink("/nonexistent/target", &held).unwrap();

        let trashed = trash_in(&root, &src).unwrap();

        assert_eq!(trashed.files, root.join("files/x.2.txt"));
        assert_eq!(trashed.info, root.join("info/x.2.txt.trashinfo"));
        assert_eq!(fs::read_to_string(&trashed.files).unwrap(), "mine");
        assert_eq!(fs::read_link(&held).unwrap(), Path::new("/nonexistent/target"));
        assert!(
            !root.join("info/x.txt.trashinfo").exists(),
            "the refused claim leaves no info file"
        );
    }

    #[test]
    fn an_item_with_a_255_byte_name_goes_to_the_bin_and_comes_back_under_it() {
        let (t, root) = root();
        let (_d, bins, drive) = drives();
        for name in ["a".repeat(251) + ".txt", "日".repeat(83) + ".txt"] {
            for (dir, bin) in [(t.path(), Some(&root)), (drive.as_path(), None)] {
                let mut put = Vec::new();
                for body in ["one", "two"] {
                    let src = dir.join(&name);
                    fs::write(&src, body).unwrap();
                    let trashed = match bin {
                        Some(root) => trash_in(root, &src),
                        None => bins.trash(&src, None),
                    };
                    let trashed = trashed.unwrap_or_else(|e| panic!("{} bytes: {e}", name.len()));
                    let info = trashed.info.file_name().unwrap().to_str().unwrap();
                    assert!(info.len() <= 255, "{} bytes", info.len());
                    put.push(trashed);
                }
                assert_ne!(put[0].files, put[1].files);
                restore(&put[1]).unwrap();
                assert_eq!(fs::read_to_string(dir.join(&name)).unwrap(), "two");
                fs::remove_file(dir.join(&name)).unwrap();
                restore(&trashed(&put[0].files).unwrap()).unwrap();
                assert_eq!(fs::read_to_string(dir.join(&name)).unwrap(), "one");
                fs::remove_file(dir.join(&name)).unwrap();
            }
        }
    }

    #[test]
    fn restore_fails_when_the_original_path_is_taken() {
        let (t, root) = root();
        let src = t.file("gvfs/smb-share:server=nas,share=public/x.txt", "hi");
        let trashed = trash_in(&root, &src).unwrap();
        fs::write(&src, "new file landed here").unwrap();

        let err = restore(&trashed).unwrap_err();

        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(err.to_string(), "public on nas/x.txt already exists");
        assert!(trashed.files.exists());
    }

    #[test]
    fn trashed_reads_the_original_path_and_the_date_from_the_info_file() {
        let (t, root) = root();
        let src = t.file("a b/ü.txt", "1");
        let put = trash_in(&root, &src).unwrap();
        assert_eq!(put.original, src);
        assert!(put.deleted.is_some());

        assert_eq!(trashed(&put.files).unwrap(), put);
    }

    #[test]
    fn trashed_without_an_info_file_is_not_found() {
        let (_t, root) = root();
        root.file("files/stray.txt", "1");

        let e = trashed(&root.join("files/stray.txt")).err().unwrap();

        assert_eq!(e.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn original_path_reads_the_path_in_the_trash_info_group() {
        let body = "[Trash Info]\nDeletionDate=2026-09-15T12:34:56\nPath=/a%20b/%C3%BC.txt\n";
        assert_eq!(original_path(body, None), Some(PathBuf::from("/a b/ü.txt")));
        assert_eq!(original_path("[Other]\nPath=/x.txt\n", None), None);
        assert_eq!(original_path("[Trash Info]\nDeletionDate=x\n", None), None);
        let rel = "[Trash Info]\nPath=docs/x%20y.txt\n";
        assert_eq!(original_path(rel, None), None, "relative needs a base");
        assert_eq!(
            original_path(rel, Some(Path::new("/run/media/u/STICK"))),
            Some(PathBuf::from("/run/media/u/STICK/docs/x y.txt"))
        );
        for climb in ["../etc/passwd", "/home/u/gone/../../etc/passwd"] {
            let climb = format!("[Trash Info]\nPath={climb}\n");
            assert_eq!(original_path(&climb, Some(Path::new("/m"))), None);
        }
    }

    #[test]
    fn deletion_date_reads_local_time_in_the_trash_info_group() {
        let body = "[Trash Info]\nPath=/x.txt\nDeletionDate=2026-09-14T15:43:39\n";
        assert_eq!(deletion_date(body), Some(locale::mktime(2026, 9, 14, 15, 43, 39)));
        for bad in [
            "[Trash Info]\nDeletionDate=2026-09-14 15:43:39\n",
            "[Trash Info]\nDeletionDate=2026-13-14T15:43:39\n",
            "[Trash Info]\nDeletionDate=2026-09-14T15:43\n",
            "[Other]\nDeletionDate=2026-09-14T15:43:39\n",
            "[Trash Info]\nPath=/x.txt\n",
        ] {
            assert_eq!(deletion_date(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn erase_trashed_removes_the_data_and_its_info_file_only() {
        let (t, root) = root();
        let (a, b) = (t.path().join("a"), t.path().join("b.txt"));
        a.file("in.txt", "1");
        fs::write(&b, "2").unwrap();
        let (put_a, put_b) = (trash_in(&root, &a).unwrap(), trash_in(&root, &b).unwrap());

        erase_trashed(&put_a.files, Some(&put_a)).unwrap();

        assert!(fs::symlink_metadata(&put_a.files).is_err());
        assert!(!put_a.info.exists());
        assert!(put_b.files.exists() && put_b.info.exists());
        fs::remove_file(&put_b.info).unwrap();
        erase_trashed(&put_b.files, None).unwrap();
        assert!(!put_b.files.exists());
    }

    #[test]
    fn erase_trashed_refuses_an_item_that_is_not_the_one_listed() {
        let (t, root) = root();
        let src = t.file("x.txt", "old");
        let listed = trash_in(&root, &src).unwrap();
        fs::write(&listed.info, trashinfo(&t.path().join("elsewhere/x.txt"), 1_700_000_000, None))
            .unwrap();

        let e = erase_trashed(&listed.files, Some(&listed)).unwrap_err();

        assert_eq!(e.kind(), io::ErrorKind::Other);
        assert!(listed.files.exists() && listed.info.exists());
        assert!(check_listed(&listed.files, None).is_err(), "it has a record");
    }

    #[test]
    fn erase_trashed_counts_an_item_gone_when_only_its_info_file_stays() {
        let (t, root) = root();
        let src = t.file("x.txt", "x");
        let listed = trash_in(&root, &src).unwrap();
        let info_dir = root.join("info");
        fs::set_permissions(&info_dir, fs::Permissions::from_mode(0o555)).unwrap();

        let erased = erase_trashed(&listed.files, Some(&listed));

        fs::set_permissions(&info_dir, fs::Permissions::from_mode(0o755)).unwrap();
        erased.unwrap();
        assert!(!listed.files.exists());
        assert!(listed.info.exists());
    }

    #[test]
    fn restore_free_makes_a_parent_folder_that_has_gone() {
        let (t, root) = root();
        let src = t.path().join("gone/deeper/x.txt");
        fs::create_dir_all(src.parent().unwrap()).unwrap();
        fs::write(&src, "hi").unwrap();
        let put = trash_in(&root, &src).unwrap();
        fs::remove_dir_all(t.path().join("gone")).unwrap();

        let landed = restore_free(&put).unwrap().0;

        assert_eq!(landed, src);
        assert_eq!(fs::read_to_string(&src).unwrap(), "hi");
    }

    #[test]
    fn restore_free_comes_back_numbered_beside_a_taken_name() {
        for (inside, name, second, third) in [
            ("", "x.txt", "x (2).txt", "x (3).txt"),
            ("in", "photos.2024", "photos.2024 (2)", "photos.2024 (3)"),
        ] {
            let (t, bins, drive) = drives();
            for dir in [t.path().join("home"), drive] {
                let at = |name: &str| match inside {
                    "" => dir.join(name),
                    inside => dir.join(name).join(inside),
                };
                let write = |name: &str, text: &str| {
                    fs::create_dir_all(at(name).parent().unwrap()).unwrap();
                    fs::write(at(name), text).unwrap();
                };
                write(name, "old");
                let put = bins.trash(&dir.join(name), None).unwrap();
                write(name, "new");
                write(second, "also taken");

                let landed = restore_free(&put).unwrap().0;

                assert_eq!(landed, dir.join(third));
                assert_eq!(fs::read_to_string(at(third)).unwrap(), "old");
                assert_eq!(fs::read_to_string(at(name)).unwrap(), "new");
                assert!(!put.info.exists());
            }
        }
    }

    /// `path` deleted to the bin at `root` and a new `body` put in its place, with what a
    /// Yes on the prompt about the clash carries.
    fn trashed_under_a_new_file(root: &Path, path: &Path, body: &str) -> (Trashed, Replacing) {
        let put = trash_in(root, path).unwrap();
        fs::write(path, body).unwrap();
        let over = Replacing {
            seen: crate::replace::Seen::of(path).unwrap(),
            files: Default::default(),
            ..Default::default()
        };
        (put, over)
    }

    #[test]
    fn restore_over_sends_the_file_holding_the_name_to_the_bin_first() {
        let (t, root) = root();
        let bins = Bins::new(root.clone(), Vec::new());
        let src = t.file("x.txt", "old");
        let (put, mut over) = trashed_under_a_new_file(&root, &src, "new");
        over.seen = over.seen.renumbered();

        let back = restore_over(&put, &over, &bins, &AtomicBool::new(false)).unwrap();

        assert_eq!(back.to, src);
        assert_eq!(fs::read_to_string(&src).unwrap(), "old");
        let held = back.replaced.expect("the file holding the name went to the bin");
        assert_eq!(held.original, src);
        assert_eq!(fs::read_to_string(&held.files).unwrap(), "new");
        assert!(!put.info.exists() && !put.files.exists());
        assert!(!t.path().join("x (2).txt").exists());
    }

    #[test]
    fn a_drive_restore_over_a_file_lands_in_the_folder_the_file_left() {
        // Another folder took that folder's name in between.
        let (_t, bins, drive) = drives();
        let work = drive.folder("Work");
        let src = work.file("x.txt", "old");
        let put = bins.trash(&src, None).unwrap();
        fs::write(&src, "new").unwrap();
        let over = Replacing {
            seen: crate::replace::Seen::of(&src).unwrap(),
            files: Default::default(),
            ..Default::default()
        };

        crate::ops::AFTER_BINNING.set(Some(|to, _| {
            let work = to.parent().unwrap();
            fs::rename(work, work.with_file_name("Moved")).unwrap();
            fs::create_dir(work).unwrap();
        }));
        let back = restore_over(&put, &over, &bins, &AtomicBool::new(false));
        crate::ops::AFTER_BINNING.set(None);

        let back = back.unwrap();
        assert_eq!(read(&drive.join("Moved/x.txt")), "old");
        assert!(names(&work).is_empty(), "nothing came into the new folder");
        assert_eq!(back.to, drive.join("Moved/x.txt"), "named where it landed");
        assert_eq!(read(&back.replaced.unwrap().files), "new");
    }

    #[test]
    fn a_drive_restore_over_a_file_sends_it_to_that_drives_bin_through_no_link() {
        let (t, bins, drive) = drives();
        let work = drive.folder("Work");
        let src = work.file("x.txt", "old");
        let put = bins.trash(&src, None).unwrap();
        fs::write(&src, "new").unwrap();
        let over = Replacing {
            seen: crate::replace::Seen::of(&src).unwrap(),
            files: Default::default(),
            ..Default::default()
        };

        let (_, folder, merging) = binned_folder_under_a_new_one(&bins, &work);

        // The folder holding the name swapped for a link off the drive since the prompt.
        let home = t.path().join("home/Work");
        fs::create_dir_all(home.parent().unwrap()).unwrap();
        fs::rename(&work, &home).unwrap();
        std::os::unix::fs::symlink(&home, &work).unwrap();
        let refused = restore_over(&put, &over, &bins, &AtomicBool::new(false));
        assert!(refused.is_err(), "{:?}", refused.map(|b| b.to));
        restore_over(&folder, &merging, &bins, &AtomicBool::new(false)).unwrap_err();
        assert_eq!(read(&home.join("x.txt")), "new");
        assert_eq!(
            (names(&home.join("D")).len(), read(&home.join("D/r.txt"))),
            (1, "new r".into())
        );
        assert!(!bins.home.exists());
        assert!(put.files.exists() && put.info.exists());
        assert_eq!(names(&folder.files), ["a.txt", "r.txt"]);

        fs::remove_file(&work).unwrap();
        fs::rename(&home, &work).unwrap();
        let back = restore_over(&put, &over, &bins, &AtomicBool::new(false)).unwrap();
        assert_eq!(read(&src), "old");
        let held = back.replaced.expect("the file holding the name went to the bin");
        assert!(held.files.starts_with(&drive), "{}", held.files.display());
        assert_eq!(read(&held.files), "new");
    }

    #[test]
    fn a_file_another_item_replaced_since_the_look_is_not_binned() {
        let (_t, bins, drive) = drives();
        let src = drive.file("x.txt", "theirs");
        let other = (0, 0);
        let root = drive.folder(format!(".Trash-{}", uid()));

        let dir = open_dir(cwd(), &c_path(&drive).unwrap(), true).unwrap();
        let name = c_name(std::ffi::OsStr::new("x.txt")).unwrap();
        let held = bins.trash_held((dir.as_fd(), &name), &src, other).unwrap_err();
        let beneath = bins.trash_beneath(&root, (dir.as_fd(), &name), &origin(&src), other);

        assert_eq!(
            held.to_string(),
            "the item holding its name changed as it went to the Recycle Bin"
        );
        assert_eq!(beneath.unwrap_err().to_string(), held.to_string());
        assert_eq!(read(&src), "theirs");
        assert!(names(&root.join("files")).is_empty());
        assert!(names(&root.join("info")).is_empty());
    }

    #[test]
    fn an_item_swapped_in_as_the_held_one_goes_to_the_bin_comes_back() {
        // The swap comes after the check and before the move.
        let (_t, bins, drive) = drives();
        let src = drive.join("x.txt");
        let aside = drive.join("aside.txt");
        let root = drive.folder(format!(".Trash-{}", uid()));
        let swapping = |src: &Path, aside: &Path| {
            let (src, aside) = (src.to_path_buf(), aside.to_path_buf());
            let swap = move || {
                // Not a rename, which the held file would follow.
                fs::hard_link(&src, &aside).unwrap();
                fs::remove_file(&src).unwrap();
                fs::write(&src, "theirs").unwrap();
            };
            crate::bindir::BEFORE_MOVE.set(Some(Box::new(swap)));
        };
        let dir = open_dir(cwd(), &c_path(&drive).unwrap(), true).unwrap();
        let name = c_name(std::ffi::OsStr::new("x.txt")).unwrap();
        let home = Bins::new(drive.join("Trash"), Vec::new());
        type Bin<'a> = &'a dyn Fn((u64, u64)) -> io::Result<Trashed>;
        let tries: [(&Path, Bin); 3] = [
            (&root, &|id| bins.trash_held((dir.as_fd(), &name), &src, id)),
            (&root, &|id| bins.trash_beneath(&root, (dir.as_fd(), &name), &origin(&src), id)),
            (&home.home, &|_| home.trash_only(&src, None)),
        ];

        for (i, (root, binned)) in tries.iter().enumerate() {
            for by_name in [false, true] {
                fs::write(&src, "mine").unwrap();
                let id = crate::undo::file_id(&src).unwrap();
                swapping(&src, &aside);
                let bin = || match by_name {
                    true => crate::testfs::by_name(libc::ENOENT, || binned(id)),
                    false => binned(id),
                };
                let refused = bin();
                crate::bindir::BEFORE_MOVE.set(None);

                assert_eq!(
                    refused.map(|t| t.files).unwrap_err().to_string(),
                    "the item holding its name changed as it went to the Recycle Bin",
                    "try {i} {by_name}"
                );
                assert_eq!(read(&src), "theirs", "try {i}: the swapped-in item is back");
                assert_eq!(read(&aside), "mine", "try {i} {by_name}");
                assert!(names(&root.join("files")).is_empty(), "try {i} {by_name}");
                assert!(names(&root.join("info")).is_empty(), "try {i} {by_name}");

                fs::rename(&aside, &src).unwrap();
                let t = bin().unwrap();
                assert_eq!(read(&t.files), "mine", "try {i} {by_name}");
                fs::remove_file(&t.files).unwrap();
                fs::remove_file(&t.info).unwrap();
            }
        }
    }

    #[test]
    fn restore_over_a_file_changed_since_the_prompt_comes_back_beside_it() {
        let (t, root) = root();
        let bins = Bins::new(root.clone(), Vec::new());
        let src = t.file("x.txt", "old");
        let (put, over) = trashed_under_a_new_file(&root, &src, "new");
        fs::write(&src, "saved again since").unwrap();

        let back = restore_over(&put, &over, &bins, &AtomicBool::new(false)).unwrap();

        assert_eq!(back.to, t.path().join("x (2).txt"));
        assert!(back.replaced.is_none());
        assert_eq!(fs::read_to_string(&src).unwrap(), "saved again since");
        assert_eq!(fs::read_to_string(&back.to).unwrap(), "old");
        assert_eq!(fs::read_dir(root.join("files")).unwrap().count(), 0);
    }

    #[test]
    fn restore_over_a_folder_merges_sending_each_replaced_file_to_the_bin() {
        // A file not answered Yes stays in the bin inside the folder.
        let (t, root) = root();
        let bins = Bins::new(root.clone(), Vec::new());
        let dir = t.folder("D");
        for (n, body) in [("a.txt", "old a"), ("b.txt", "old b"), ("c.txt", "c")] {
            fs::write(dir.join(n), body).unwrap();
        }
        let put = trash_in(&root, &dir).unwrap();
        fs::create_dir(&dir).unwrap();
        for (n, body) in [("a.txt", "new a"), ("b.txt", "new b")] {
            fs::write(dir.join(n), body).unwrap();
        }
        let inside = crate::ops::merge_clashes(&put.files, &dir, true);
        let over = Replacing {
            seen: crate::replace::Seen::of(&dir).unwrap(),
            files: inside.into_iter().filter(|(p, _)| p == Path::new("a.txt")).collect(),
            ..Default::default()
        };

        let back = restore_over(&put, &over, &bins, &AtomicBool::new(false)).unwrap();

        assert_eq!((back.to.as_path(), back.replaced), (dir.as_path(), None));
        let read = |p: &Path| fs::read_to_string(p).unwrap();
        assert_eq!(read(&dir.join("a.txt")), "old a");
        assert_eq!(read(&dir.join("b.txt")), "new b");
        assert_eq!(read(&dir.join("c.txt")), "c");
        assert_eq!(read(&put.files.join("b.txt")), "old b");
        assert!(put.info.exists(), "the folder holding it stays listed");
        let binned: Vec<String> = fs::read_dir(root.join("files"))
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| *p != put.files)
            .map(|p| read(&p))
            .collect();
        assert_eq!(binned, ["new a"]);
    }

    /// `D` in the bin holding `a.txt` (1000 bytes, which merges first) and `r.txt`, a new `D` at its
    /// name holding a new `r.txt`, and the Yes on that file.
    fn binned_folder_under_a_new_one(bins: &Bins, home: &Path) -> (PathBuf, Trashed, Replacing) {
        let dir = home.folder("D");
        dir.file("a.txt", "a".repeat(1000));
        dir.file("r.txt", "old r");
        let put = bins.trash(&dir, None).unwrap();
        dir.file("r.txt", "new r");
        let over = Replacing {
            seen: crate::replace::Seen::of(&dir).unwrap(),
            files: crate::ops::merge_clashes(&put.files, &dir, true).into_iter().collect(),
            ..Default::default()
        };
        (dir, put, over)
    }

    #[test]
    fn a_restore_over_a_file_no_bin_takes_deletes_it_only_when_told() {
        for (on_drive, crossing) in [(false, false), (false, true), (true, false)] {
            let (t, bins, drive) = drives();
            let at = match on_drive {
                true => drive,
                false => t.path().join("home/Work"),
            };
            let src = at.file("x.txt", "old");
            let put = bins.trash(&src, None).unwrap();
            fs::write(&src, "new").unwrap();
            let mut over =
                Replacing { seen: crate::replace::Seen::of(&src).unwrap(), ..Default::default() };
            let (dir, folder, mut merging) = binned_folder_under_a_new_one(&bins, &at);
            let mut strict = bins.clone();
            strict.policy.global.remove_immediately = true;
            let restore = |t: &Trashed, over: &Replacing| {
                CROSS_MOUNTS.set(crossing);
                let back = restore_over(t, over, &strict, &AtomicBool::new(false));
                CROSS_MOUNTS.set(false);
                back
            };

            restore(&put, &over).unwrap_err();
            assert_eq!(read(&src), "new", "on the drive {on_drive}");
            let back = restore(&folder, &merging);
            assert!(back.is_err() || !back.unwrap().left.is_empty());
            assert_eq!(read(&dir.join("r.txt")), "new r");
            assert_eq!(read(&put.files), "old");
            assert_eq!(read(&folder.files.join("r.txt")), "old r");

            over.gone.insert(PathBuf::new());
            let back = restore(&put, &over).unwrap();
            assert_eq!((back.to.as_path(), back.replaced), (src.as_path(), None));
            assert!(back.unrecorded && back.left.is_empty());
            assert_eq!(read(&src), "old");
            merging.gone.insert("r.txt".into());
            let back = restore(&folder, &merging).unwrap();
            assert!(back.merge && back.unrecorded && back.left.is_empty());
            assert_eq!(read(&dir.join("r.txt")), "old r");
            let root = bin_root(&put.files).unwrap();
            for kept in ["files", "info"] {
                assert!(names(&root.join(kept)).is_empty(), "{kept}");
            }
        }
    }

    #[test]
    fn a_restore_merge_steps_at_each_entry_it_reads() {
        // From the home bin and from a drive's: half of the files stay, as `D` holds their names.
        let (t, root) = root();
        let (_d, drive_bins, drive) = drives();
        let home = Bins::new(root, Vec::new());
        for (bins, at) in [(&home, t.path()), (&drive_bins, drive.as_path())] {
            let dir = at.join("D");
            let fill = |n: usize| {
                fs::create_dir(&dir).unwrap();
                for i in 0..n {
                    dir.file(format!("{i:02}"), "x");
                }
            };
            fill(20);
            let put = bins.trash(&dir, None).unwrap();
            fill(10);
            let over =
                Replacing { seen: crate::replace::Seen::of(&dir).unwrap(), ..Default::default() };
            crate::testfs::slow::set(&put.files, std::time::Duration::ZERO);
            let back = crate::progress::metered(&Default::default(), || {
                restore_over(&put, &over, bins, &AtomicBool::new(false))
            });
            let stirs = crate::testfs::slow::clear(&put.files);
            assert!(back.is_ok(), "{:?}", back.err());
            assert_eq!(names(&put.files).len(), 10, "the files not asked about");
            assert_eq!(stirs.len(), 40, "the check and the merge");
            assert!(crate::testfs::slow::each_stirred(&stirs), "{stirs:?}");
        }
    }

    fn stop_after_binning(_: &Path, stop: &AtomicBool) {
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }

    #[test]
    fn a_restore_merge_stopped_after_binning_a_file_puts_that_file_back() {
        let (t, bins, _drive, _cap) = capped();
        let (dir, put, over) = binned_folder_under_a_new_one(&bins, &t.path().join("home"));

        let back = without_swaps(stop_after_binning, || {
            restore_over(&put, &over, &bins, &AtomicBool::new(false))
        });

        assert!(!back.unwrap().left.is_empty(), "r.txt stays in the bin");
        assert_eq!(fs::read_to_string(dir.join("r.txt")).unwrap(), "new r");
        assert_eq!(fs::read_to_string(put.files.join("r.txt")).unwrap(), "old r");
        assert!(dir.join("a.txt").exists());
        assert_eq!(fs::read_dir(bins.home.join("files")).unwrap().count(), 1);
        assert_eq!(
            bincap::used(&bins.home),
            bincap::item_size(&put.files, u64::MAX).unwrap(),
            "the bin counts only what stayed of the folder"
        );
    }

    #[test]
    fn a_stopped_restore_merge_puts_a_binned_file_back_into_its_folder_not_a_link_at_its_name() {
        let (t, bins, _drive, _cap) = capped();
        let home = t.path().join("home");
        let dir = home.join("D");
        dir.file("sub/r.txt", "old r");
        let put = bins.trash(&dir, None).unwrap();
        dir.file("sub/r.txt", "new r");
        let over = Replacing {
            seen: crate::replace::Seen::of(&dir).unwrap(),
            files: crate::ops::merge_clashes(&put.files, &dir, true).into_iter().collect(),
            ..Default::default()
        };

        let swap = |to: &Path, stop: &AtomicBool| {
            stop_after_binning(to, stop);
            let sub = to.parent().unwrap();
            let home = sub.parent().unwrap().parent().unwrap();
            fs::create_dir(home.join("elsewhere")).unwrap();
            fs::rename(sub, home.join("away")).unwrap();
            std::os::unix::fs::symlink(home.join("elsewhere"), sub).unwrap();
        };
        let _ = without_swaps(swap, || restore_over(&put, &over, &bins, &AtomicBool::new(false)));

        assert!(!home.join("elsewhere/r.txt").exists(), "nothing is put in the link's target");
        assert_eq!(fs::read_to_string(home.join("away/r.txt")).unwrap(), "new r");
    }

    #[test]
    fn a_restore_merge_bins_a_replaced_file_from_its_folder_not_a_link_at_its_name() {
        let (t, bins, _drive, _cap) = capped();
        let home = t.path().join("home");
        let dir = home.join("D");
        dir.file("sub/r.txt", "old r");
        let put = bins.trash(&dir, None).unwrap();
        dir.file("sub/r.txt", "new r");
        let theirs = home.join("elsewhere/r.txt");
        fs::create_dir(home.join("elsewhere")).unwrap();
        fs::write(&theirs, "their r").unwrap();
        let ctime = |p: &Path| fs::symlink_metadata(p).map(|m| (m.ctime(), m.ctime_nsec()));
        let untouched = ctime(&theirs).unwrap();
        let over = Replacing {
            seen: crate::replace::Seen::of(&dir).unwrap(),
            files: crate::ops::merge_clashes(&put.files, &dir, true).into_iter().collect(),
            ..Default::default()
        };

        let (sub, at) = (dir.join("sub"), home.clone());
        crate::bindir::BEFORE_MOVE.set(Some(Box::new(move || {
            // Longer than the clock's tick, so a rename of `theirs` would change its ctime.
            std::thread::sleep(std::time::Duration::from_millis(10));
            fs::rename(&sub, at.join("away")).unwrap();
            std::os::unix::fs::symlink(at.join("elsewhere"), &sub).unwrap();
        })));
        let back = restore_over(&put, &over, &bins, &AtomicBool::new(false));
        crate::bindir::BEFORE_MOVE.set(None);

        assert_eq!(read(&theirs), "their r");
        assert_eq!(ctime(&theirs).unwrap(), untouched, "their r.txt never moved");
        assert_eq!(read(&home.join("away/r.txt")), "old r");
        assert!(back.unwrap().left.is_empty());
        let binned: Vec<String> = (fs::read_dir(bins.home.join("files")).unwrap().flatten())
            .map(|e| e.path())
            .filter(|p| p.is_file())
            .map(|p| read(&p))
            .collect();
        assert_eq!(binned, ["new r"]);
    }

    #[test]
    fn a_restore_over_a_file_bins_it_from_its_folder_not_a_link_at_its_name() {
        let (t, bins, _drive, _cap) = capped();
        let home = t.path().join("home");
        let work = home.folder("Work");
        let src = work.file("x.txt", "old");
        let put = bins.trash(&src, None).unwrap();
        fs::write(&src, "new").unwrap();
        let theirs = home.join("elsewhere/x.txt");
        fs::create_dir(home.join("elsewhere")).unwrap();
        fs::write(&theirs, "theirs").unwrap();
        let ctime = |p: &Path| fs::symlink_metadata(p).map(|m| (m.ctime(), m.ctime_nsec()));
        let untouched = ctime(&theirs).unwrap();
        let over = Replacing {
            seen: crate::replace::Seen::of(&src).unwrap(),
            files: Default::default(),
            ..Default::default()
        };

        let (dir, at) = (work.clone(), home.clone());
        crate::bindir::BEFORE_MOVE.set(Some(Box::new(move || {
            // Longer than the clock's tick, so a rename of `theirs` would change its ctime.
            std::thread::sleep(std::time::Duration::from_millis(10));
            fs::rename(&dir, at.join("away")).unwrap();
            std::os::unix::fs::symlink(at.join("elsewhere"), &dir).unwrap();
        })));
        let back = restore_over(&put, &over, &bins, &AtomicBool::new(false));
        crate::bindir::BEFORE_MOVE.set(None);

        assert_eq!(read(&theirs), "theirs");
        assert_eq!(ctime(&theirs).unwrap(), untouched, "their x.txt never moved");
        assert_eq!(read(&home.join("away/x.txt")), "old");
        let back = back.unwrap();
        assert_eq!(back.to, home.join("away/x.txt"));
        assert!(back.left.is_empty());
        assert_eq!(read(&back.replaced.unwrap().files), "new");
        assert!(!put.files.exists() && !put.info.exists());
    }

    #[test]
    fn a_file_binned_from_a_held_folder_on_a_drive_is_recorded_where_that_folder_is() {
        use crate::ops::at::open_at;
        let (_t, bins, drive) = drives();
        let sub = drive.folder("D/sub");
        fs::create_dir(drive.join("elsewhere")).unwrap();
        let src = sub.file("r.txt", "r");
        let id = crate::undo::file_id(&src).unwrap();
        let held =
            open_at(cwd(), &c_path(&sub).unwrap(), libc::O_PATH | libc::O_DIRECTORY).unwrap();
        fs::rename(&sub, drive.join("away")).unwrap();
        std::os::unix::fs::symlink(drive.join("elsewhere"), &sub).unwrap();

        let name = c_name(std::ffi::OsStr::new("r.txt")).unwrap();
        let binned = bins.trash_held((held.as_fd(), &name), &src, id).unwrap();

        assert!(binned.files.starts_with(&drive), "{}", binned.files.display());
        assert_eq!(read(&binned.files), "r");
        let recorded = trashed(&binned.files).unwrap().original;
        assert_eq!(recorded, drive.join("away/r.txt"));
    }

    #[test]
    fn a_restore_merge_leaving_part_in_the_bin_counts_only_that_part() {
        let (t, bins, _drive, _cap) = capped();
        let (_, put, mut over) = binned_folder_under_a_new_one(&bins, &t.path().join("home"));
        over.files.clear();

        restore_over(&put, &over, &bins, &AtomicBool::new(false)).unwrap();

        assert!(put.files.join("r.txt").exists());
        assert_eq!(bincap::used(&bins.home), bincap::item_size(&put.files, u64::MAX).unwrap());
    }

    #[test]
    fn a_restore_whose_bin_refuses_the_file_in_the_way_says_that_it_is_still_there() {
        for (file, on_drive) in [("x.txt", false), ("D/x.txt", false), ("D/x.txt", true)] {
            let (t, mut bins, drive, cap) = capped();
            let home = if on_drive { drive } else { t.path().join("home") };
            let top = home.join(Path::new(file).iter().next().unwrap());
            sparse(&home.join(file), 1);
            let put = bins.trash(&top, None).unwrap();
            sparse(&home.join(file), cap + 1);
            bins.policy.global.remove_immediately = on_drive;
            let why = match on_drive {
                true => "its drive removes files immediately when deleted",
                false => "it is too big for the Recycle Bin",
            };
            let over = Replacing {
                seen: crate::replace::Seen::of(&top).unwrap(),
                files: crate::ops::merge_clashes(&put.files, &top, true).into_iter().collect(),
                ..Default::default()
            };
            let refused = restore_over(&put, &over, &bins, &AtomicBool::new(false)).unwrap_err();
            assert_eq!(
                refused.to_string().rsplit("x.txt: ").next().unwrap(),
                format!(
                    "the existing file could not go to the Recycle Bin and is still there: {why}"
                ),
                "{file}"
            );
            assert_eq!(fs::metadata(home.join(file)).unwrap().len(), cap + 1);
            assert!(put.files.exists() && put.info.exists(), "{file}: it stays");
        }
    }

    #[test]
    fn a_restore_merge_into_a_full_bin_erases_nothing() {
        // The next Delete makes the room.
        let (t, bins, _drive, cap) = capped();
        let home = t.path().join("home");
        sparse(&home.join("old"), cap * 2 / 5);
        let old = bins.trash(&home.join("old"), None).unwrap();
        let dir = home.join("D");
        for name in ["a", "b"] {
            sparse(&dir.join(name), 1);
        }
        let put = bins.trash(&dir, None).unwrap();
        for name in ["a", "b"] {
            sparse(&dir.join(name), cap * 2 / 5);
        }
        let over = Replacing {
            seen: crate::replace::Seen::of(&dir).unwrap(),
            files: crate::ops::merge_clashes(&put.files, &dir, true).into_iter().collect(),
            ..Default::default()
        };

        restore_over(&put, &over, &bins, &AtomicBool::new(false)).unwrap();

        assert!(old.files.exists() && old.info.exists());
        let binned = fs::read_dir(bins.home.join("files")).unwrap().count();
        assert_eq!(binned, 3, "old and both replaced files");
        assert!(bincap::used(&bins.home) > cap);
        sparse(&home.join("next"), 1);
        bins.trash(&home.join("next"), None).unwrap();
        assert!(bincap::used(&bins.home) <= cap);
    }

    fn restore_over(
        t: &Trashed,
        over: &Replacing,
        bins: &Bins,
        stop: &AtomicBool,
    ) -> io::Result<RestoredOver> {
        super::restore_over(t, way_back(t, None)?.as_ref(), over, bins, stop)
    }

    fn origin(path: &Path) -> Origin {
        Origin { path: path.to_path_buf(), folder: None }
    }

    fn restore_free(t: &Trashed) -> io::Result<(PathBuf, LeftOut)> {
        super::restore_free(t, way_back(t, None)?.as_ref())
    }

    /// `D` holding `old` sent to the bin, a new `D` holding `new`, and the Restore of the first onto
    /// it with Yes on each file of `yes`.
    fn restore_merge(
        bins: &Bins,
        home: &Path,
        old: &[(&str, &str)],
        new: &[(&str, &str)],
        yes: &[&str],
    ) -> (PathBuf, Trashed, RestoredOver) {
        let dir = home.join("D");
        let write = |files: &[(&str, &str)]| {
            for (name, body) in files {
                fs::create_dir_all(dir.join(name).parent().unwrap()).unwrap();
                fs::write(dir.join(name), body).unwrap();
            }
        };
        write(old);
        let put = dated(&bins.trash(&dir, None).unwrap(), "2020-01-02T03:04:05");
        fs::create_dir(&dir).unwrap();
        write(new);
        let over = Replacing {
            seen: crate::replace::Seen::of(&dir).unwrap(),
            files: crate::ops::merge_clashes(&put.files, &dir, true)
                .into_iter()
                .filter(|(p, _)| yes.iter().any(|y| p == Path::new(y)))
                .collect(),
            ..Default::default()
        };
        let back = restore_over(&put, &over, bins, &AtomicBool::new(false)).unwrap();
        (dir, put, back)
    }

    /// Deleted at `date`, or never when that is no date.
    fn dated(put: &Trashed, date: &str) -> Trashed {
        let body = fs::read_to_string(&put.info).unwrap();
        let was = body.lines().find(|line| line.starts_with("DeletionDate=")).unwrap();
        fs::write(&put.info, body.replace(was, &format!("DeletionDate={date}"))).unwrap();
        trashed(&put.files).unwrap()
    }

    /// Listed again as `put`, but deleted now.
    fn assert_binned_today(put: &Trashed) {
        let again = trashed(&put.files).unwrap();
        assert!(again.deleted.is_some_and(|at| at > now() - 60), "{again:?}");
        assert_eq!(Trashed { deleted: put.deleted, ..again }, *put);
    }

    fn as_removal_records(back: RestoredOver) -> Undoable {
        let places = vec![Target::of(back.to.parent().unwrap())];
        Undoable::Batch(About { label: Some(crate::undo::Label::Restore), places }, back.merged)
    }

    /// The merge's Undo as the history runs it: its failure and what it did besides.
    fn undo_merge(back: RestoredOver, bins: &Bins) -> (Option<io::Error>, crate::undo::Reversed) {
        undo_recorded(as_removal_records(back), bins)
    }

    fn undo_recorded(merge: Undoable, bins: &Bins) -> (Option<io::Error>, crate::undo::Reversed) {
        let mut u = crate::undo::UndoStack::default();
        u.push(merge);
        assert_eq!(u.label(), Some(crate::undo::Label::Restore));
        let (_, error, reversed) = u.take().unwrap().reverse(Some(bins), false);
        (error, reversed)
    }

    fn read(p: &Path) -> String {
        fs::read_to_string(p).unwrap()
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = (fs::read_dir(dir).unwrap().flatten())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    /// What the files beside `put` in its bin say.
    fn files_beside(put: &Trashed) -> Vec<String> {
        let files = fs::read_dir(put.files.parent().unwrap()).unwrap().flatten();
        files.map(|e| e.path()).filter(|p| p.is_file()).map(|p| read(&p)).collect()
    }

    fn mode(p: &Path) -> u32 {
        fs::symlink_metadata(p).unwrap().permissions().mode() & 0o7777
    }

    /// What the box of an Undo names, a line each.
    fn told(reversed: &crate::undo::Reversed) -> Vec<String> {
        let (_, text) = reversed.unmerged_box(None).expect("a box");
        text.lines().skip(2).map(|l| l.trim_start_matches(['\u{2022}', ' ']).to_owned()).collect()
    }

    /// A restore as on a drive that can neither swap two files nor hold one by a second name, with
    /// `then` run once a replaced file is in the bin and nothing has its name.
    fn without_swaps<T>(then: fn(&Path, &AtomicBool), restore: impl FnOnce() -> T) -> T {
        crate::ops::NO_EXCHANGE.set(true);
        crate::ops::NO_LINK.set(true);
        crate::ops::AFTER_BINNING.set(Some(then));
        let back = restore();
        crate::ops::AFTER_BINNING.set(None);
        crate::ops::NO_LINK.set(false);
        crate::ops::NO_EXCHANGE.set(false);
        back
    }

    #[test]
    fn undoing_a_whole_restore_merge_makes_the_bin_folder_again_and_puts_the_replaced_file_back() {
        let (t, root) = root();
        let bins = Bins::new(root.clone(), Vec::new());
        let old = [("a.txt", "a"), ("r.txt", "old r"), ("sub/s.txt", "s")];
        let (dir, put, back) =
            restore_merge(&bins, t.path(), &old, &[("r.txt", "new r")], &["r.txt"]);
        assert!(!put.files.exists() && !put.info.exists());

        let mut undone = None;
        let synced = crate::testfs::synced(0x7366_746e, &root, || {
            undone = Some(undo_merge(back, &bins));
        });

        let (error, reversed) = undone.unwrap();
        // Its record before the folder, and both before what goes back into it.
        assert_eq!(synced[..6], ["info/D.trashinfo", "info", "", "files/D", "files", ""]);
        let dropped = synced.windows(2).any(|w| w == ["files", "info"]);
        assert!(dropped, "the record of the file that had replaced one: {synced:?}");
        assert!(error.is_none() && reversed.passed.is_empty(), "{error:?} {reversed:?}");
        assert_eq!(names(&dir), ["r.txt"]);
        assert_eq!(read(&dir.join("r.txt")), "new r");
        assert_binned_today(&put);
        assert_eq!(read(&put.files.join("r.txt")), "old r");
        assert_eq!(read(&put.files.join("sub/s.txt")), "s");
        assert_eq!(names(&root.join("files")), ["D"]);
        assert_eq!(names(&root.join("info")), ["D.trashinfo"], "no temp file left");
    }

    #[test]
    fn undoing_a_whole_restore_merge_makes_its_folders_again_with_the_modes_they_had() {
        let (t, root) = root();
        let bins = Bins::new(root.clone(), Vec::new());
        let dir = t.path().join("D");
        for name in ["private/f.txt", "open/o.txt"] {
            fs::create_dir_all(dir.join(name).parent().unwrap()).unwrap();
            fs::write(dir.join(name), "x").unwrap();
        }
        let set = |p: &Path, m| fs::set_permissions(p, fs::Permissions::from_mode(m)).unwrap();
        set(&dir.join("private"), 0o700);
        set(&dir.join("open"), 0o751);
        set(&dir, 0o750);
        let put = bins.trash(&dir, None).unwrap();
        for name in ["private", "open"] {
            fs::create_dir_all(dir.join(name)).unwrap();
        }
        let over = Replacing {
            seen: crate::replace::Seen::of(&dir).unwrap(),
            files: Default::default(),
            ..Default::default()
        };
        let back = restore_over(&put, &over, &bins, &AtomicBool::new(false)).unwrap();
        assert!(!put.files.exists(), "the merge emptied the bin folder");

        let (error, reversed) = undo_merge(back, &bins);

        assert!(error.is_none() && reversed.passed.is_empty(), "{error:?} {reversed:?}");
        assert_eq!(mode(&put.files), 0o750);
        assert_eq!(mode(&put.files.join("private")), 0o700);
        assert_eq!(mode(&put.files.join("open")), 0o751);
        assert_eq!(read(&put.files.join("private/f.txt")), "x");
    }

    #[test]
    fn undoing_a_whole_restore_merge_on_a_drive_lists_the_folder_as_it_was() {
        // A drive's trash records the path from the drive's top; the folder made again does too.
        let undone = || {
            let (_t, bins, drive) = drives();
            let old = [("a.txt", "a"), ("r.txt", "old r")];
            let (dir, put, back) =
                restore_merge(&bins, &drive, &old, &[("r.txt", "new r")], &["r.txt"]);
            assert!(topdir_of(bin_root(&put.files).unwrap()).is_some(), "in the drive's trash");

            let (error, reversed) = undo_merge(back, &bins);

            assert!(error.is_none() && reversed.passed.is_empty(), "{error:?} {reversed:?}");
            assert_eq!(read(&dir.join("r.txt")), "new r");
            assert_binned_today(&put);
            assert!(read(&put.info).contains("Path=D\n"), "{}", read(&put.info));
            assert_eq!(names(&put.files), ["a.txt", "r.txt"]);
        };
        undone();
        crate::testfs::by_name(libc::ENOENT, undone);
    }

    #[test]
    fn a_file_saved_under_a_name_that_goes_to_the_bin_at_that_moment_is_kept() {
        for undo in [false, true] {
            let (_t, bins, drive) = drives();
            let bin = drive.folder(format!(".Trash-{}", uid()));
            let no_record = bin.file("files/x.txt", "no record");
            let (src, to, go): (_, _, Box<dyn FnOnce()>) = if undo {
                let (old, new) = ([("x.txt", "mine")], [("x.txt", "new")]);
                let (dir, put, back) = restore_merge(&bins, &drive, &old, &new, &["x.txt"]);
                let undo = move || drop(undo_merge(back, &bins));
                (dir.join("x.txt"), put.files.join("x.txt"), Box::new(undo))
            } else {
                let src = drive.file("x.txt", "mine");
                let delete = move || drop(bins.trash(&src, None));
                (drive.join("x.txt"), bin.join("files/x.2.txt"), Box::new(delete))
            };
            let aside = src.with_file_name("aside.txt");
            let (at, away) = (src.clone(), aside.clone());
            let save = dead::during("ask", &to, move || {
                fs::rename(&at, away).unwrap();
                fs::write(at, "theirs").unwrap();
            });
            crate::testfs::by_name(libc::ENOENT, go);
            save.join().unwrap();

            assert_eq!([read(&src), read(&aside)], ["theirs", "mine"], "{undo}");
            assert!(!to.exists(), "{undo}");
            assert_eq!(read(&no_record), "no record", "{undo}");
        }
    }

    #[test]
    fn undoing_a_restore_merge_on_fat_knows_its_files_by_another_inode_number() {
        let (_t, bins, drive) = drives();
        let (dir, put, mut back) = restore_merge(&bins, &drive, &[("a.txt", "a")], &[], &[]);
        for u in &mut back.merged {
            if let Undoable::Move { id: Some(id), .. } = u {
                id.file.1 ^= 1 << 40;
            }
        }
        crate::ops::FS_TYPE.set(Some(0x4d44));
        let (error, reversed) = undo_merge(back, &bins);
        crate::ops::FS_TYPE.set(None);
        assert!(error.is_none() && reversed.passed.is_empty(), "{error:?} {reversed:?}");
        assert_eq!((names(&dir), names(&put.files)), (vec![], vec!["a.txt".into()]));
    }

    #[test]
    fn a_drive_restore_merge_stays_in_its_folder_when_a_link_takes_its_name() {
        let (t, bins, drive) = drives();
        let elsewhere = t.folder("media/elsewhere");
        crate::ops::AFTER_SWAP.set(Some(|to, _| {
            let dir = to.parent().unwrap();
            fs::rename(dir, dir.with_file_name("D.real")).unwrap();
            let elsewhere = to.ancestors().nth(3).unwrap().join("elsewhere");
            std::os::unix::fs::symlink(elsewhere, dir)
        }));
        let old = [("r.txt", "old r"), ("z.txt", "z")];
        let (_, put, back) = restore_merge(&bins, &drive, &old, &[("r.txt", "new r")], &["r.txt"]);
        crate::ops::AFTER_SWAP.set(None);

        assert!(back.left.is_empty(), "{:?}", back.left);
        assert_eq!(names(&elsewhere), Vec::<String>::new());
        let real = drive.join("D.real");
        assert_eq!(names(&real), ["r.txt", "z.txt"]);
        assert_eq!(read(&real.join("r.txt")), "old r");
        assert!(!put.files.exists());
    }

    #[test]
    fn undoing_a_restore_merge_that_skipped_a_file_puts_the_rest_in_the_folder_still_in_the_bin() {
        let (t, root) = root();
        let bins = Bins::new(root.clone(), Vec::new());
        let old = [("a.txt", "a"), ("r.txt", "old r")];
        let (dir, put, back) = restore_merge(&bins, t.path(), &old, &[("r.txt", "new r")], &[]);
        assert_eq!(read(&put.files.join("r.txt")), "old r");

        let mut undone = None;
        crate::testfs::open_till_flushed(&put.info, || undone = Some(undo_merge(back, &bins)));

        let (error, reversed) = undone.unwrap();
        assert!(error.is_none() && reversed.passed.is_empty(), "{error:?} {reversed:?}");
        assert_eq!(names(&dir), ["r.txt"]);
        assert_eq!(names(&put.files), ["a.txt", "r.txt"]);
        assert_eq!(names(&root.join("files")), ["D"]);
        assert_binned_today(&put);
    }

    #[test]
    fn an_undo_of_a_restore_merge_stopped_half_way_goes_on_with_the_next() {
        for (record, replaces) in [
            ("2020-01-02T03:04:05", true),
            ("2020-01-02T03:04:05", false),
            ("no date", true),
            ("no record", true),
        ] {
            let (t, root) = root();
            let bins = Bins::new(root.clone(), Vec::new());
            let (dir, put, mut over) = binned_folder_under_a_new_one(&bins, t.path());
            let mut put = dated(&put, record);
            if record == "no record" {
                fs::remove_file(&put.info).unwrap();
                put.deleted = None;
            }
            if !replaces {
                over.files.clear();
            }
            let back = restore_over(&put, &over, &bins, &AtomicBool::new(false)).unwrap();
            let mut u = crate::undo::UndoStack::default();
            u.push(as_removal_records(back));

            let undo = u.take().unwrap();
            let done = if replaces { 3 } else { 1 };
            for step in undo.run(false).iter().take(done) {
                step.reverse(Some(&bins), &mut Default::default()).unwrap();
            }
            assert_eq!(names(&dir), ["a.txt", "r.txt"]);
            u.push(undo.left(done, None, Vec::new()).unwrap());

            let next = u.undo_in(Some(&bins), false);
            assert!(matches!(next, Some(Ok(()))), "{record}: {next:?}");
            assert_eq!(names(&dir), ["r.txt"]);
            assert_eq!(read(&dir.join("r.txt")), "new r");
            assert_eq!(names(&put.files), ["a.txt", "r.txt"]);
        }
    }

    #[test]
    fn a_drive_restore_merge_replaces_a_file_larger_than_the_drives_bin_may_get() {
        let (_t, bins, drive, cap) = capped();
        let (dir, put, mut over) = binned_folder_under_a_new_one(&bins, &drive);
        sparse(&dir.join("r.txt"), cap + 1);
        over.files = crate::ops::merge_clashes(&put.files, &dir, true).into_iter().collect();

        let back = restore_over(&put, &over, &bins, &AtomicBool::new(false)).unwrap();

        assert!(back.left.is_empty() && !back.unrecorded, "{:?}", back.left);
        assert_eq!(read(&dir.join("r.txt")), "old r");
    }

    #[test]
    fn undoing_a_restore_merge_takes_its_hidden_list_back_with_every_line() {
        let (t, root) = root();
        let bins = Bins::new(root.clone(), Vec::new());
        let old = [(".hidden", "r.txt\nx.txt\n"), ("r.txt", "old r"), ("x.txt", "x")];
        for new in [&[("r.txt", "new r")][..], &[("r.txt", "new r"), (".hidden", "r.txt\n")]] {
            let (dir, put, back) = restore_merge(&bins, t.path(), &old, new, &["r.txt", ".hidden"]);

            let (error, reversed) = undo_merge(back, &bins);

            assert!(error.is_none() && reversed.passed.is_empty(), "{error:?} {reversed:?}");
            assert_eq!(names(&put.files), [".hidden", "r.txt", "x.txt"]);
            assert_eq!(read(&put.files.join(".hidden")), "r.txt\nx.txt\n");
            let kept = dir.join(".hidden");
            assert_eq!(
                kept.exists().then(|| read(&kept)),
                (new.len() > 1).then(|| "r.txt\n".into())
            );
            bins.counted().erase().unwrap();
            fs::remove_dir_all(&dir).unwrap();
        }
    }

    #[test]
    fn undoing_a_stopped_restore_merge_takes_back_only_what_merged() {
        let (t, bins, _drive, _cap) = capped();
        let (dir, put, over) = binned_folder_under_a_new_one(&bins, &t.path().join("home"));
        let back = without_swaps(stop_after_binning, || {
            restore_over(&put, &over, &bins, &AtomicBool::new(false)).unwrap()
        });
        let steps = back.merged.as_slice();
        assert!(
            matches!(steps, [Undoable::Move { to, .. }, Undoable::FromBin(..)] if to.ends_with("a.txt")),
            "{steps:?}"
        );

        let (error, reversed) = undo_merge(back, &bins);

        assert!(error.is_none() && reversed.passed.is_empty(), "{error:?} {reversed:?}");
        assert_eq!(names(&dir), ["r.txt"]);
        assert_eq!(read(&dir.join("r.txt")), "new r");
        assert_eq!(names(&put.files), ["a.txt", "r.txt"]);
        assert_eq!(names(&bins.home.join("files")), ["D"]);
    }

    #[test]
    fn undoing_a_restore_merge_never_puts_a_replaced_file_over_one_that_took_its_name() {
        // The merge failed on `r.txt` after it sent the file there to the bin.
        let (t, bins, _drive, _cap) = capped();
        let (dir, put, over) = binned_folder_under_a_new_one(&bins, &t.path().join("home"));
        let taken = |to: &Path, stop: &AtomicBool| {
            stop_after_binning(to, stop);
            fs::write(to, "taken again").unwrap();
        };
        let back = without_swaps(taken, || {
            restore_over(&put, &over, &bins, &AtomicBool::new(false)).unwrap()
        });

        let (error, reversed) = undo_merge(back, &bins);

        assert!(error.is_none(), "{error:?}");
        assert_eq!(
            told(&reversed),
            ["D/r.txt stays in the Recycle Bin: an item of that name is there now"]
        );
        assert_eq!(read(&dir.join("r.txt")), "taken again");
        assert_eq!(names(&put.files), ["a.txt", "r.txt"]);
        assert_eq!(files_beside(&put), ["new r"], "it stays in the bin");
    }

    #[test]
    fn undoing_a_restore_merge_bins_an_edited_file_with_its_change_and_names_one_gone_since() {
        let (t, root) = root();
        let bins = Bins::new(root.clone(), Vec::new());
        let old = [("a.txt", "a"), ("b.txt", "b"), ("r.txt", "old r")];
        let (dir, put, back) =
            restore_merge(&bins, t.path(), &old, &[("r.txt", "new r")], &["r.txt"]);
        dir.file("r.txt", "old r, edited");
        fs::rename(dir.join("a.txt"), dir.join("moved.txt")).unwrap();

        let (error, reversed) = undo_merge(back, &bins);

        assert!(error.is_none(), "{error:?}");
        assert_eq!(told(&reversed), ["D/a.txt: 'a.txt' was moved or deleted since"]);
        assert_eq!(names(&dir), ["moved.txt", "r.txt"]);
        assert_eq!(read(&dir.join("r.txt")), "new r");
        assert_eq!(names(&put.files), ["b.txt", "r.txt"]);
        assert_eq!(read(&put.files.join("r.txt")), "old r, edited");
    }

    #[test]
    fn undoing_a_restore_merge_whose_replaced_files_left_the_bin_keeps_the_files_that_replaced_them()
     {
        // One was erased from the bin, the other restored from it by hand under a numbered name.
        let (t, root) = root();
        let bins = Bins::new(root.clone(), Vec::new());
        let old = [("a.txt", "old a"), ("b.txt", "old b"), ("c.txt", "c")];
        let new = [("a.txt", "new a"), ("b.txt", "new b")];
        let (dir, put, back) = restore_merge(&bins, t.path(), &old, &new, &["a.txt", "b.txt"]);
        let held = |name: &str| {
            back.merged.iter().find_map(|u| match u {
                Undoable::Binned { old, at, .. } if at.ends_with(name) => Some(old.clone()),
                _ => None,
            })
        };
        let (a, b) = (held("a.txt").unwrap(), held("b.txt").unwrap());
        erase_trashed(&a.files, Some(&a)).unwrap();
        let (b_back, _) = restore_free(&b).unwrap();

        let (error, reversed) = undo_merge(back, &bins);

        assert!(error.is_none(), "{error:?}");
        let line = |name| format!("{name}: the file it replaced is no longer in the Recycle Bin");
        assert_eq!(told(&reversed), ["D/b.txt", "D/a.txt"].map(line));
        assert_eq!(names(&dir), ["a.txt", "b (2).txt", "b.txt"]);
        assert_eq!(read(&dir.join("a.txt")), "old a");
        assert_eq!(read(&dir.join("b.txt")), "old b");
        assert_eq!(read(&b_back), "new b");
        assert_eq!(names(&put.files), ["c.txt"]);
    }

    #[test]
    fn undoing_a_restore_merge_moves_nothing_through_a_subfolder_swapped_for_a_link_meanwhile() {
        let (t, bins, drive) = drives();
        for at in [drive, t.path().to_path_buf()] {
            let notes = at.folder("notes");
            notes.file("x.txt", "mine");
            let (old, new) = ([("sub/x.txt", "old x")], [("sub/x.txt", "new x")]);
            let (dir, put, back) = restore_merge(&bins, &at, &old, &new, &["sub/x.txt"]);
            let (sub, real) = (dir.join("sub"), dir.join("real"));
            crate::bindir::BEFORE_MOVE.set(Some(Box::new(move || {
                fs::rename(&sub, &real).unwrap();
                std::os::unix::fs::symlink(&notes, &sub).unwrap();
            })));
            let (error, _) = undo_merge(back, &bins);
            crate::bindir::BEFORE_MOVE.set(None);

            assert!(error.is_none(), "{error:?}");
            assert_eq!(names(&at.join("notes")), ["x.txt"]);
            assert_eq!(read(&at.join("notes/x.txt")), "mine");
            assert!(names(&dir.join("real")).is_empty());
            assert_eq!(read(&put.files.join("sub/x.txt")), "old x");
            assert_eq!(files_beside(&put), ["new x"]);
        }
    }

    #[test]
    fn undoing_a_home_restore_merge_moves_nothing_out_of_a_folder_linked_in_its_place() {
        let (t, root) = root();
        let bins = Bins::new(root.clone(), Vec::new());
        let old = [("a.txt", "a"), ("r.txt", "old r")];
        let (dir, put, back) =
            restore_merge(&bins, t.path(), &old, &[("r.txt", "new r")], &["r.txt"]);
        let other = t.path().join("Other");
        fs::rename(&dir, t.path().join("D.real")).unwrap();
        fs::create_dir(&other).unwrap();
        for name in ["a.txt", "r.txt"] {
            fs::write(other.join(name), "mine").unwrap();
        }
        std::os::unix::fs::symlink(&other, &dir).unwrap();

        let (error, reversed) = undo_merge(back, &bins);

        assert!(error.is_none(), "{error:?}");
        assert_eq!(told(&reversed).len(), 2);
        assert_eq!(names(&other), ["a.txt", "r.txt"]);
        assert!(names(&other).iter().all(|name| read(&other.join(name)) == "mine"));
        assert!(names(&put.files).is_empty());
        assert_eq!(files_beside(&put), ["new r"]);
    }

    #[test]
    fn undoing_a_restore_merge_never_moves_into_a_link_in_the_bin_folder() {
        let (t, root) = root();
        let bins = Bins::new(root.clone(), Vec::new());
        let old = [("sub/d.txt", "d"), ("sub/e.txt", "old e")];
        let (dir, put, back) = restore_merge(&bins, t.path(), &old, &[("sub/e.txt", "new e")], &[]);
        let elsewhere = t.folder("elsewhere");
        fs::remove_file(put.files.join("sub/e.txt")).unwrap();
        fs::remove_dir(put.files.join("sub")).unwrap();
        std::os::unix::fs::symlink(&elsewhere, put.files.join("sub")).unwrap();

        let (error, reversed) = undo_merge(back, &bins);

        assert!(error.is_none(), "{error:?}");
        assert_eq!(reversed.passed.len(), 1, "{:?}", reversed.passed);
        assert_eq!(read(&dir.join("sub/d.txt")), "d");
        assert!(names(&elsewhere).is_empty());
    }

    #[test]
    fn an_undo_of_a_restore_merge_waits_while_another_item_has_its_folders_name_in_the_bin() {
        for deleted in [true, false] {
            let (t, root) = root();
            let bins = Bins::new(root.clone(), Vec::new());
            let (dir, put, back) = restore_merge(&bins, t.path(), &[("a.txt", "a")], &[], &[]);
            let other = t.folder("other/D");
            other.file("o.txt", "o");
            match deleted {
                true => {
                    let theirs = bins.trash(&other, None).unwrap();
                    assert_eq!(theirs.files, put.files);
                }
                false => std::os::unix::fs::symlink(other.join("o.txt"), &put.info).unwrap(),
            }
            let mut u = crate::undo::UndoStack::default();
            u.push(as_removal_records(back));

            let first = u.undo_in(Some(&bins), false).unwrap().unwrap_err();

            assert_eq!(
                first.to_string(),
                "another item has the restored folder's name in the Recycle Bin now"
            );
            assert_eq!(names(&dir), ["a.txt"]);
            match deleted {
                true => {
                    assert_eq!(names(&put.files), ["o.txt"]);
                    restore(&trashed(&put.files).unwrap()).unwrap();
                }
                false => fs::remove_file(&put.info).unwrap(),
            }
            assert_eq!(read(&other.join("o.txt")), "o");
            assert!(matches!(u.undo_in(Some(&bins), false), Some(Ok(()))));
            assert_binned_today(&put);
            assert_eq!(names(&put.files), ["a.txt"]);
        }
    }

    #[test]
    fn undoing_a_restore_merge_across_drives_copies_only_with_the_home_bin() {
        let (t, root) = root();
        let (_d, drive_bins, drive) = drives();
        let home = Bins::new(root, Vec::new());
        for (bins, at, copies) in [(&home, t.path(), true), (&drive_bins, &*drive, false)] {
            let old = [("a.txt", "a"), ("r.txt", "old r")];
            let (dir, put, back) = restore_merge(bins, at, &old, &[("r.txt", "new r")], &["r.txt"]);
            CROSS_MOUNTS.set(true);
            let (error, reversed) = undo_merge(back, bins);
            CROSS_MOUNTS.set(false);

            assert!(error.is_none(), "{error:?}");
            if copies {
                assert!(reversed.passed.is_empty(), "{reversed:?}");
                assert_eq!(
                    (names(&dir), read(&dir.join("r.txt"))),
                    (vec!["r.txt".into()], "new r".into())
                );
                assert_eq!(read(&put.files.join("r.txt")), "old r");
                assert_eq!(read(&put.files.join("a.txt")), "a");
                continue;
            }
            let line = |name| format!("{name}: its original folder is on another drive");
            assert_eq!(told(&reversed), ["D/r.txt", "D/a.txt"].map(line));
            assert_eq!((names(&dir).len(), read(&dir.join("r.txt"))), (2, "old r".into()));
            assert_eq!(files_beside(&put), ["new r"]);
        }
    }

    #[test]
    fn an_undo_of_a_restore_merge_that_fails_for_now_can_be_tried_again() {
        // The folder of the bin's records is read-only for now.
        let (t, root) = root();
        let bins = Bins::new(root.clone(), Vec::new());
        let (_, put, back) = restore_merge(&bins, t.path(), &[("a.txt", "a")], &[], &[]);
        let mut u = crate::undo::UndoStack::default();
        u.push(as_removal_records(back));
        let info = root.join("info");
        fs::set_permissions(&info, fs::Permissions::from_mode(0o500)).unwrap();

        let first = u.undo_in(Some(&bins), false);
        fs::set_permissions(&info, fs::Permissions::from_mode(0o700)).unwrap();

        assert!(matches!(first, Some(Err(_))), "{first:?}");
        assert_eq!(u.label(), Some(crate::undo::Label::Restore));
        assert!(matches!(u.undo_in(Some(&bins), false), Some(Ok(()))));
        assert_eq!(names(&put.files), ["a.txt"]);
        assert_eq!(u.label(), None);
    }

    #[test]
    fn undoing_a_restore_merge_clears_the_redo_list() {
        let (t, root) = root();
        let bins = Bins::new(root.clone(), Vec::new());
        let (_, _, back) = restore_merge(&bins, t.path(), &[("a.txt", "a")], &[], &[]);
        let copy = t.file("copy.txt", "c");
        let mut u = crate::undo::UndoStack::default();
        u.push(as_removal_records(back));
        u.push(crate::undo::Undoable::Landed(
            copy.clone(),
            crate::undo::landed(&copy),
            crate::undo::Label::Copy,
        ));
        assert!(matches!(u.undo_in(Some(&bins), false), Some(Ok(()))));
        assert!(u.redo_head().is_some(), "the copy's Redo");

        assert!(matches!(u.undo_in(Some(&bins), false), Some(Ok(()))));

        assert!(u.redo_head().is_none());
    }

    #[test]
    fn undoing_a_restore_merge_moves_back_an_item_swapped_in_after_its_checks() {
        let (t, root) = root();
        let bins = Bins::new(root.clone(), Vec::new());
        let (dir, put, back) = restore_merge(&bins, t.path(), &[("a.txt", "a")], &[], &[]);
        let (at, aside) = (dir.join("a.txt"), t.path().join("aside.txt"));
        crate::bindir::BEFORE_MOVE.set(Some(Box::new(move || {
            fs::rename(&at, &aside).unwrap();
            fs::write(&at, "swapped").unwrap();
        })));
        let (error, reversed) = undo_merge(back, &bins);
        crate::bindir::BEFORE_MOVE.set(None);

        assert!(error.is_none(), "{error:?}");
        assert_eq!(told(&reversed).len(), 1);
        assert_eq!(read(&dir.join("a.txt")), "swapped");
        assert_eq!(read(&t.path().join("aside.txt")), "a");
        assert!(names(&put.files).is_empty());
    }

    #[test]
    fn an_undo_of_a_restore_merge_whose_replaced_file_cannot_go_back_for_now_takes_the_entry_out_again()
     {
        // `files` is read-only once the entry went in.
        let (t, root) = root();
        let bins = Bins::new(root.clone(), Vec::new());
        let old = [("a.txt", "a"), ("r.txt", "old r"), ("s.txt", "old s")];
        let new = [("r.txt", "new r"), ("s.txt", "new s")];
        let (dir, put, back) = restore_merge(&bins, t.path(), &old, &new, &["r.txt"]);
        assert!(put.files.exists(), "s.txt keeps the folder in the bin");
        let mut u = crate::undo::UndoStack::default();
        u.push(as_removal_records(back));
        let files = root.join("files");
        fs::set_permissions(&files, fs::Permissions::from_mode(0o500)).unwrap();

        let first = u.undo_in(Some(&bins), false);
        fs::set_permissions(&files, fs::Permissions::from_mode(0o700)).unwrap();

        assert!(matches!(first, Some(Ok(()))), "the box names it: {first:?}");
        assert_eq!(read(&dir.join("r.txt")), "old r", "the entry is back in D");
        assert_eq!(names(&put.files), ["a.txt", "s.txt"]);
        assert_eq!(u.label(), Some(crate::undo::Label::Restore));

        erase_trashed(&put.files, trashed(&put.files).ok().as_ref()).unwrap();
        let other = t.folder("other/D");
        let other = bins.trash(&other, None).unwrap();
        assert_eq!(other.files, put.files);
        assert!(matches!(u.undo_in(Some(&bins), false), Some(Err(_))));
        assert!(names(&other.files).is_empty(), "nothing goes into another item");
        erase_trashed(&other.files, Some(&other)).unwrap();

        assert!(matches!(u.undo_in(Some(&bins), false), Some(Ok(()))));
        assert_eq!(names(&dir), ["r.txt", "s.txt"]);
        assert_eq!(read(&dir.join("r.txt")), "new r");
        assert_eq!(names(&put.files), ["r.txt"]);
        assert_eq!(read(&put.files.join("r.txt")), "old r");
        assert_eq!(names(&files), ["D"]);
    }

    #[test]
    fn undoing_a_drive_restore_merge_follows_no_link_above_its_folder() {
        // The link leads to a folder on the same drive that holds the same names.
        let (_t, bins, drive) = drives();
        let work = drive.join("Work");
        let old = [("a.txt", "a"), ("r.txt", "old r")];
        let (_, put, back) = restore_merge(&bins, &work, &old, &[("r.txt", "new r")], &["r.txt"]);
        let merge = as_removal_records(back);
        let other = drive.join("Other");
        fs::rename(&work, &other).unwrap();
        std::os::unix::fs::symlink(&other, &work).unwrap();

        let (error, reversed) = undo_recorded(merge, &bins);

        assert!(error.is_none(), "{error:?}");
        let line = |name| format!("D/{name}: {}", tr!("undo-link-changed", name = name));
        assert_eq!(told(&reversed), ["r.txt", "a.txt"].map(line));
        assert_eq!(names(&other.join("D")), ["a.txt", "r.txt"]);
        assert_eq!(read(&other.join("D/r.txt")), "old r");
        assert!(names(&put.files).is_empty());
    }

    #[test]
    fn a_drive_restore_merge_moves_nothing_into_a_folder_bound_inside_it() {
        if !reprisebus::testsession::alone_with_mounts() {
            return;
        }
        for over_a_file in [false, true] {
            let (_t, bins, drive) = drives();
            let (dir, other) = (drive.join("D"), drive.join("Other"));
            dir.file("sub/a.txt", "a");
            let put = bins.trash(&dir, None).unwrap();
            fs::create_dir_all(dir.join("sub")).unwrap();
            fs::create_dir(&other).unwrap();
            if over_a_file {
                other.file("a.txt", "theirs");
            }
            crate::testfs::bind(&other, &dir.join("sub"));
            let over = Replacing {
                seen: crate::replace::Seen::of(&dir).unwrap(),
                files: crate::ops::merge_clashes(&put.files, &dir, true).into_iter().collect(),
                ..Default::default()
            };

            let back = restore_over(&put, &over, &bins, &AtomicBool::new(false));

            assert_eq!(back.unwrap_err().kind(), io::ErrorKind::ResourceBusy);
            assert_eq!(names(&other).len(), usize::from(over_a_file));
            assert!(!over_a_file || read(&other.join("a.txt")) == "theirs");
            assert_eq!(read(&put.files.join("sub/a.txt")), "a");
        }
    }

    #[test]
    fn an_undo_of_a_restore_merge_while_its_drive_is_away_stays_to_try_again() {
        // The drive's top goes as an unmount takes it, and comes back.
        let (t, bins, drive) = drives();
        let old = [("a.txt", "a"), ("r.txt", "old r")];
        let (dir, put, back) =
            restore_merge(&bins, &drive, &old, &[("r.txt", "new r")], &["r.txt"]);
        let mut u = crate::undo::UndoStack::default();
        u.push(as_removal_records(back));
        let away = t.path().join("media/away");
        fs::rename(&drive, &away).unwrap();

        let first = u.undo_in(Some(&bins), false);
        fs::rename(&away, &drive).unwrap();

        assert_eq!(
            first.unwrap().unwrap_err().to_string(),
            "the drive the restored folder is on is not connected"
        );
        assert_eq!(u.label(), Some(crate::undo::Label::Restore));
        assert!(matches!(u.undo_in(Some(&bins), false), Some(Ok(()))));
        assert_eq!(read(&dir.join("r.txt")), "new r");
        assert_eq!(names(&put.files), ["a.txt", "r.txt"]);
    }

    #[test]
    fn a_drive_is_away_by_the_mount_table_at_its_top() {
        // A bind mount's top shares its parent's device; an idle automount's top has autofs's.
        let t = tempfile::tempdir().unwrap();
        let top = t.folder("drive");
        let root = top.join(".Trash-1000");
        let line = |fs: &str| format!("/dev/sdb1 {} {fs} rw 0 0\n", top.display());
        let away = |table: &str| super::unmerge::drive_away(&root, || table.as_bytes().to_vec());

        assert!(away(""), "no line at its top");
        assert!(away(&line("autofs")), "an idle automount");
        assert!(!away(&line("ext4")), "a bind mount, its trash deleted");
        let up = format!("{}{}", line("autofs"), line("vfat"));
        assert!(!away(&up), "an automount that brought its drive up");
        fs::create_dir(&root).unwrap();
        assert!(!away(""), "a trash still reached");
    }

    #[test]
    fn a_retry_after_a_restore_merge_took_a_file_back_replaces_it() {
        // The way back from the bin moves the ctime of the replaced file.
        for on_drive in [false, true] {
            let (t, bins, drive) = drives();
            let dir = match on_drive {
                true => drive.join("D"),
                false => t.path().join("D"),
            };
            dir.file("sub/r.txt", "old r");
            let put = bins.trash(&dir, None).unwrap();
            dir.file("sub/r.txt", "new r");
            let over = Replacing {
                seen: crate::replace::Seen::of(&dir).unwrap(),
                files: crate::ops::merge_clashes(&put.files, &dir, true).into_iter().collect(),
                ..Default::default()
            };
            let sub = put.files.join("sub");
            fs::set_permissions(&sub, fs::Permissions::from_mode(0o555)).unwrap();
            let asked = std::rc::Rc::new(std::cell::Cell::new(0));
            let ask: crate::progress::EntryAsk = Box::new({
                let asked = asked.clone();
                move |_, _| {
                    asked.set(asked.get() + 1);
                    fs::set_permissions(&sub, fs::Permissions::from_mode(0o755)).unwrap();
                    (crate::progress::Decision::Retry, Why::Skipped)
                }
            });

            let back = crate::progress::asking_entries(Some(ask), || {
                restore_over(&put, &over, &bins, &AtomicBool::new(false))
            })
            .unwrap();

            assert_eq!(asked.get(), 1, "on_drive {on_drive}");
            assert!(back.left.is_empty(), "on_drive {on_drive}: {:?}", back.left);
            assert_eq!(read(&dir.join("sub/r.txt")), "old r", "on_drive {on_drive}");
            assert!(!put.files.exists(), "on_drive {on_drive}");
        }
    }

    #[test]
    fn undoing_a_restore_merge_moves_back_into_a_bin_folder_made_read_only_since() {
        // The bin folder kept a skipped file, and was made read-only after the Restore.
        let (t, root) = root();
        let bins = Bins::new(root.clone(), Vec::new());
        let old = [("a.txt", "a"), ("s.txt", "old s")];
        let (dir, put, back) = restore_merge(&bins, t.path(), &old, &[("s.txt", "new s")], &[]);
        let set = |m| fs::set_permissions(&put.files, fs::Permissions::from_mode(m)).unwrap();
        set(0o555);

        let (error, reversed) = undo_merge(back, &bins);
        let left = mode(&put.files);
        set(0o755);

        assert!(error.is_none() && reversed.passed.is_empty(), "{error:?} {reversed:?}");
        assert_eq!(left, 0o555);
        assert_eq!(names(&put.files), ["a.txt", "s.txt"]);
        assert_eq!(names(&dir), ["s.txt"]);
    }

    #[test]
    fn an_undo_of_a_restore_merge_makes_no_recycle_bin_that_is_gone() {
        let (t, root) = root();
        let bins = Bins::new(root.clone(), Vec::new());
        let (dir, _, back) = restore_merge(&bins, t.path(), &[("a.txt", "a")], &[], &[]);
        fs::rename(&root, t.path().join("Trash.old")).unwrap();

        let (error, _) = undo_merge(back, &bins);

        assert_eq!(error.expect("it fails").kind(), io::ErrorKind::NotFound);
        assert_eq!(names(&dir), ["a.txt"]);
        assert!(!root.exists());
    }

    #[test]
    fn undoing_a_restore_merge_makes_folders_again_inside_a_read_only_one() {
        // The folder left the bin since: it is made again read-only, its subfolders in it.
        let (t, root) = root();
        let bins = Bins::new(root.clone(), Vec::new());
        let dir = t.path().join("D");
        for name in ["sub/x.txt", "sub2/z.txt"] {
            fs::create_dir_all(dir.join(name).parent().unwrap()).unwrap();
            fs::write(dir.join(name), "x").unwrap();
        }
        let set = |p: &Path, m| fs::set_permissions(p, fs::Permissions::from_mode(m)).unwrap();
        let put = bins.trash(&dir, None).unwrap();
        set(&put.files, 0o555);
        for name in ["sub", "sub2"] {
            fs::create_dir_all(dir.join(name)).unwrap();
        }
        let over = Replacing {
            seen: crate::replace::Seen::of(&dir).unwrap(),
            files: Default::default(),
            ..Default::default()
        };
        let back = restore_over(&put, &over, &bins, &AtomicBool::new(false)).unwrap();
        assert_eq!(names(&dir.join("sub")), ["x.txt"]);
        set(&put.files, 0o755);
        fs::remove_dir_all(&put.files).unwrap();
        fs::remove_file(&put.info).unwrap();

        let (error, reversed) = undo_merge(back, &bins);
        let modes = [&put.files, &put.files.join("sub")].map(|p| mode(p));
        set(&put.files, 0o755);

        assert!(error.is_none() && reversed.passed.is_empty(), "{error:?} {reversed:?}");
        assert_eq!(modes, [0o555, 0o700]);
        assert_eq!(names(&put.files), ["sub", "sub2"]);
        assert_eq!(read(&put.files.join("sub/x.txt")), "x");
        assert_eq!(read(&put.files.join("sub2/z.txt")), "x");
        assert!(names(&dir.join("sub")).is_empty() && names(&dir.join("sub2")).is_empty());
    }

    #[test]
    fn undoing_a_restore_merge_goes_back_into_its_folder_listed_without_a_date() {
        // A tool that writes no deletion date listed the folder; the merge left part of it there.
        let (t, root) = root();
        let bins = Bins::new(root.clone(), Vec::new());
        let dir = t.folder("D");
        dir.file("a.txt", "a");
        dir.file("s.txt", "old s");
        let put = dated(&bins.trash(&dir, None).unwrap(), "no date");
        assert_eq!(put.deleted, None);
        dir.file("s.txt", "new s");
        let over = Replacing {
            seen: crate::replace::Seen::of(&dir).unwrap(),
            files: Default::default(),
            ..Default::default()
        };
        let back = restore_over(&put, &over, &bins, &AtomicBool::new(false)).unwrap();
        assert_eq!(names(&put.files), ["s.txt"]);

        let (error, reversed) = undo_merge(back, &bins);

        assert!(error.is_none() && reversed.passed.is_empty(), "{error:?} {reversed:?}");
        assert_eq!(names(&root.join("files")), ["D"]);
        assert_eq!(names(&put.files), ["a.txt", "s.txt"]);
        assert_binned_today(&put);
    }

    #[test]
    fn restore_over_a_folder_with_a_file_meeting_a_folder_comes_back_numbered() {
        let (t, root) = root();
        let bins = Bins::new(root.clone(), Vec::new());
        let dir = t.folder("D");
        dir.file("x", "a file");
        let put = trash_in(&root, &dir).unwrap();
        fs::create_dir_all(dir.join("x")).unwrap();
        let over = Replacing {
            seen: crate::replace::Seen::of(&dir).unwrap(),
            files: Default::default(),
            ..Default::default()
        };

        let back = restore_over(&put, &over, &bins, &AtomicBool::new(false)).unwrap();

        assert_eq!(back.to, t.path().join("D (2)"));
        assert_eq!(fs::read_to_string(back.to.join("x")).unwrap(), "a file");
        assert!(dir.join("x").is_dir());
        assert!(!put.files.exists() && !put.info.exists());
    }

    #[test]
    fn a_failed_restore_over_puts_the_file_holding_the_name_back() {
        let (t, bins, _drive, cap) = capped();
        let item = |name: &str| {
            let p = t.path().join("home").join(name);
            sparse(&p, cap * 2 / 5);
            p
        };
        let old = bins.trash(&item("old"), None).unwrap();
        let x = item("x");
        let put = bins.trash(&x, None).unwrap();
        sparse(&x, cap * 4 / 5);
        let over = Replacing {
            seen: crate::replace::Seen::of(&x).unwrap(),
            files: Default::default(),
            ..Default::default()
        };
        fs::remove_file(&put.files).unwrap();

        let back = restore_over(&put, &over, &bins, &AtomicBool::new(false));

        assert!(back.is_err());
        assert_eq!(fs::metadata(&x).unwrap().len(), cap * 4 / 5);
        let mut binned: Vec<_> =
            fs::read_dir(bins.home.join("files")).unwrap().flatten().map(|e| e.path()).collect();
        binned.sort();
        assert_eq!(binned, [old.files]);
    }

    #[test]
    fn empty_in_keeps_going_past_a_failure_and_pairs_each_info_file() {
        let (t, root) = root();
        let locked = t.path().join("locked");
        locked.file("sub/f.txt", "1");
        for name in ["a.txt", "z.txt"] {
            fs::write(t.path().join(name), "1").unwrap();
            trash_in(&root, &t.path().join(name)).unwrap();
        }
        let locked = trash_in(&root, &locked).unwrap().files.join("sub");
        root.file("info/ghost.trashinfo", "[Trash Info]\n");
        root.file("directorysizes", "4096 0 locked\n");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o500)).unwrap();

        let e = empty_in(&root).unwrap_err();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();

        assert_eq!(e.kind(), io::ErrorKind::PermissionDenied);
        assert!(e.to_string().starts_with("1 item could not be deleted"), "{e}");
        let left = |dir: &str| -> Vec<String> {
            let mut v: Vec<_> = fs::read_dir(root.join(dir))
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            v.sort();
            v
        };
        assert_eq!(left("files"), ["locked"]);
        assert_eq!(left("info"), ["locked.trashinfo"]);
        assert!(!root.join("directorysizes").exists());
    }

    #[test]
    fn a_count_of_several_bins_erases_those_items_and_no_bin_that_came_later() {
        let t = tempfile::tempdir().unwrap();
        let mounts = ["one", "two"].map(|n| t.path().join(n));
        let bins = Bins::new(t.path().join("Trash"), mounts.to_vec());
        let bin = |top: &Path| top.join(format!(".Trash-{}", uid()));
        let delete = |dir: &Path, name: &str| {
            fs::create_dir_all(dir).unwrap();
            fs::write(dir.join(name), name).unwrap();
        };
        delete(t.path(), "home");
        trash_in(&bins.home, &t.path().join("home")).unwrap();
        delete(&mounts[0], "first");
        create_bin(&bin(&mounts[0])).unwrap();
        trash_in(&bin(&mounts[0]), &mounts[0].join("first")).unwrap();
        let counted = bins.counted();
        assert_eq!((counted.count(), counted.only()), (2, None));

        delete(&mounts[0], "late");
        trash_in(&bin(&mounts[0]), &mounts[0].join("late")).unwrap();
        delete(&mounts[1], "plugged in");
        create_bin(&bin(&mounts[1])).unwrap();
        trash_in(&bin(&mounts[1]), &mounts[1].join("plugged in")).unwrap();
        fs::remove_dir_all(&bins.home).unwrap();
        counted.erase().expect("a bin that went is no error");

        assert_eq!(names(&bin(&mounts[0]).join("files")), ["late"]);
        assert_eq!(names(&bin(&mounts[0]).join("info")), ["late.trashinfo"]);
        assert_eq!(names(&bin(&mounts[1]).join("files")), ["plugged in"]);
    }

    #[test]
    fn a_drive_that_went_fails_the_erase_of_what_it_holds() {
        // What a pulled stick held is still in its bin, so its Undo has to stay too.
        let (t, bins, drive) = drives();
        let x = drive.file("x.txt", "x");
        let put = bins.trash(&x, None).unwrap();
        let picked = Arrival::of(&put.files, Some(&put));
        assert!(picked.is_some());
        let full = CountedBin::read(bin_root(&put.files).unwrap()).unwrap();
        let nothing = CountedBin {
            items: Vec::new(),
            root: full.root.clone(),
            ..CountedBin::read(t.path()).unwrap()
        };
        let away = t.path().join("away");
        fs::rename(&drive, &away).unwrap();

        let picked = erase_counted(&put.files, picked.as_ref(), None);
        let emptied = empty(&full, None);

        for failed in [picked.err(), emptied.failed] {
            let text = failed.expect("an error").to_string();
            assert!(text.contains("STICK is not connected"), "{text}");
        }
        assert!(emptied.went.is_empty());
        assert!(empty(&nothing, None).failed.is_none(), "it held nothing");
        fs::rename(&away, &drive).unwrap();
        assert!(put.files.exists());
        fs::remove_dir_all(full.root()).unwrap();
        fs::create_dir(full.root()).unwrap();
        assert!(empty(&full, None).failed.is_none(), "its bin was cleared");
    }

    #[test]
    fn a_count_leaves_out_a_drive_that_does_not_answer_and_an_empty_leaves_what_it_holds() {
        let t = tempfile::tempdir().unwrap();
        let mounts = ["SILENT", "LIVE"].map(|n| t.path().join(n));
        let bins = Bins::new(t.path().join("Trash"), mounts.to_vec());
        let own = mounts.each_ref().map(|m| m.join(format!(".Trash-{}", uid())));
        for (root, dir) in [(&bins.home, t.path()), (&own[0], &mounts[0]), (&own[1], &mounts[1])] {
            fs::create_dir_all(dir).unwrap();
            create_bin(root).unwrap();
            dir.file("x", "x");
            trash_in(root, &dir.join("x")).unwrap();
        }
        let within = |top: &Path| match top.ends_with("SILENT") {
            true => Duration::from_millis(200),
            false => Duration::from_secs(30),
        };
        let (_hold, wait) = std::sync::mpsc::channel::<()>();
        let wait = Arc::new(std::sync::Mutex::new(wait));
        let drives = bins.clone();
        let counted = bins.counted_with(within, move |top| {
            if top.ends_with("SILENT") {
                let _ = lock(&wait).recv_timeout(Duration::from_secs(20));
            }
            drives.count_drive(top)
        });

        let steps = crate::progress::Steps::default();
        crate::ops::FS_TYPE.set(Some(libc::MSDOS_SUPER_MAGIC as u64));
        let half = Path::new("deep").join(crate::ops::own_part());
        own[1].join("files").file(&half, "");
        let warned = steps.over(|| bins.counted()).cut_off();
        crate::ops::FS_TYPE.set(None);
        fs::remove_dir_all(own[1].join("files/deep")).unwrap();
        assert!(warned.is_some() && steps.taken() > 3);

        assert_eq!(counted.count(), 2);
        assert_eq!(
            counted.lead("Empty it?".into(), false),
            "The Recycle Bin of SILENT could not be read, so its items stay. Empty it?"
        );
        assert_eq!(counted.erase().unwrap(), 2);
        assert_eq!(names(&own[0].join("files")), ["x"]);
        assert!(names(&own[1].join("files")).is_empty());
    }

    #[test]
    fn a_count_names_each_bin_that_cannot_be_opened_once() {
        let t = tempfile::tempdir().unwrap();
        let mounts = ["ONE", "TWO"].map(|n| t.path().join(n));
        let bins = Bins::new(t.path().join("Trash"), mounts.to_vec());
        let own = mounts.each_ref().map(|m| m.join(format!(".Trash-{}", uid())));
        let shut = |root: &Path, mode| {
            fs::set_permissions(root, fs::Permissions::from_mode(mode)).unwrap();
        };
        for root in [&bins.home, &own[0], &own[1]] {
            fs::create_dir_all(root).unwrap();
        }
        assert_eq!(bins.counted().left_out(), None);
        shut(&own[0], 0);
        let one = bins.counted().left_out();
        shut(&own[1], 0);
        shut(&bins.home, 0);
        let all = bins.counted().left_out();
        for root in [&bins.home, &own[0], &own[1]] {
            shut(root, 0o700);
        }

        assert_eq!(
            one.as_deref(),
            Some("The Recycle Bin of ONE could not be read, so its items stay.")
        );
        assert_eq!(
            all.as_deref(),
            Some(
                "The Recycle Bins of your home folder, ONE, TWO could not be read, so their items stay."
            )
        );
    }

    #[test]
    fn an_empty_that_fails_or_is_cancelled_tells_what_went() {
        let (t, root) = root();
        for name in ["a", "b", "c"] {
            let dir = t.path().join(name);
            fs::create_dir(&dir).unwrap();
            (0..2000).for_each(|i| fs::write(dir.join(i.to_string()), "").unwrap());
            trash_in(&root, &dir).unwrap();
        }
        let files = |n: &str| root.join("files").join(n);
        let told = |counted: &CountedBin, went: &[PathBuf]| {
            for (name, _) in &counted.items {
                let path = root.join("files").join(name);
                assert_eq!(went.contains(&path), !path.exists(), "{}", path.display());
            }
        };
        let counted = CountedBin::read(&root).unwrap();
        let first = files(counted.items[0].0.to_str().unwrap());
        let meter = Meter::default();
        std::thread::scope(|s| {
            s.spawn(|| {
                while first.exists() {
                    std::thread::yield_now();
                }
                meter.cancel();
            });
            let cancelled = empty(&counted, Some(&meter));
            assert!(cancelled.went.contains(&first));
            told(&counted, &cancelled.went);
        });

        fs::create_dir_all(files("stuck/shut/f")).unwrap();
        fs::write(files("z"), "").unwrap();
        let shut = |mode| {
            let to = fs::Permissions::from_mode(mode);
            fs::set_permissions(files("stuck/shut"), to).unwrap();
        };
        shut(0o500);
        let counted = CountedBin::read(&root).unwrap();
        let failed = empty(&counted, None);
        shut(0o700);
        assert!(failed.failed.is_some());
        assert!(failed.went.contains(&files("z")));
        assert!(!failed.went.contains(&files("stuck")));
        told(&counted, &failed.went);
    }

    #[test]
    fn an_item_whose_record_a_full_drive_hides_as_lost_is_not_binned() {
        let t = tempfile::tempdir().unwrap();
        let bins = Bins::new(t.path().join("Trash"), Vec::new());
        let file = t.file("a.txt", "a");
        let binned = crate::testfs::hiding(crate::progress::Hidden::Error, 0, || {
            bins.trash_only(&file, None).map(drop)
        });
        assert_eq!(binned.unwrap_err().kind(), io::ErrorKind::StorageFull);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "a");
        assert_eq!(std::fs::read_dir(t.path().join("Trash/info")).unwrap().count(), 0);
    }

    #[test]
    fn a_bin_whose_items_cannot_be_listed_keeps_its_records() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("Trash");
        for name in ["a.txt", "b.txt"] {
            let file = t.path().join(name);
            fs::write(&file, "x").unwrap();
            trash_in(&root, &file).unwrap();
        }
        root.file("info/lone.trashinfo", "[Trash Info]\n");
        let counted = CountedBin::read(&root).unwrap();
        assert_eq!(counted.lone.len(), 1);
        // The lone record's item is back, which only a listing tells.
        root.file("files/lone", "x");
        let counted = CountedBin { items: Vec::new(), ..counted };
        let files = fs::metadata(root.join("files")).unwrap().ino();
        crate::ops::BREAKS_OFF.set(Some(files));
        let read = CountedBin::read(&root);
        empty(&counted, None);
        crate::ops::BREAKS_OFF.set(None);
        assert!(read.is_err(), "a bin that cannot be listed is not counted");
        assert_eq!(fs::read_dir(root.join("info")).unwrap().count(), 3);
    }

    #[test]
    fn an_empty_takes_an_old_record_without_an_item_and_leaves_that_of_a_delete_on_its_way() {
        // A delete makes the record first, then moves its item in.
        let (t, root) = root();
        for name in ["a", "lost"] {
            fs::write(t.path().join(name), "x").unwrap();
            trash_in(&root, &t.path().join(name)).unwrap();
        }
        fs::remove_file(root.join("files/lost")).unwrap();
        let record = |name: &str| root.join("info").join(format!("{name}.trashinfo"));
        fs::write(record("early"), "").unwrap();
        let counted = CountedBin::read(&root).unwrap();
        assert_eq!(counted.items.len(), 1);

        root.file("files/early", "its item landed");
        fs::write(record("late"), "").unwrap();
        let gone = empty(&counted, None).went;

        assert_eq!(gone, [root.join("files/a")]);
        assert_eq!(names(&root.join("files")), ["early"]);
        assert_eq!(names(&root.join("info")), ["early.trashinfo", "late.trashinfo"]);
    }

    #[test]
    fn an_empty_leaves_the_same_file_deleted_again_and_one_that_took_an_unrecorded_items_name() {
        // The new item may have the old one's inode number and even its date to the second.
        let (t, root) = root();
        let a = t.file("a", "x");
        let first = trash_in(&root, &a).unwrap();
        let hour_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        (fs::File::open(&first.info).unwrap().set_modified(hour_ago)).unwrap();
        let long = "n".repeat(250);
        for name in ["bare", "gone", &long] {
            fs::write(root.join("files").join(name), "x").unwrap();
        }
        let counted = CountedBin::read(&root).unwrap();
        assert_eq!(counted.items.len(), 4);

        restore_free(&first).unwrap();
        trash_in(&root, &a).unwrap();
        t.file("other", "y");
        fs::rename(t.path().join("other"), root.join("files/bare")).unwrap();
        let mut gone = empty(&counted, None).went;

        gone.sort();
        assert_eq!(gone, ["gone", &long].map(|n| root.join("files").join(n)));
        assert_eq!(names(&root.join("files")), ["a", "bare"]);
        assert_eq!(names(&root.join("info")), ["a.trashinfo"]);
    }

    #[test]
    fn a_failed_empty_names_a_numbered_item_by_its_original_name() {
        let (t, root) = root();
        for from in ["one", "two"] {
            let d = t.path().join(from).join("d");
            d.file("sub/f.txt", "1");
            trash_in(&root, &d).unwrap();
        }
        let locked = root.join("files/d.2/sub");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o500)).unwrap();

        let e = empty_in(&root).unwrap_err();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();

        assert_eq!(e.to_string(), "1 item could not be deleted: d/sub/f.txt: Access is denied");
    }

    #[test]
    fn trashinfo_formats_path_and_date() {
        let when = locale::mktime(2026, 9, 15, 12, 34, 56);
        let text = trashinfo(Path::new("/a b/ü/A-Za-z0-9._~.txt"), when, Some(Path::new("/c=\n")));
        assert_eq!(
            text,
            "[Trash Info]\nPath=/a%20b/%C3%BC/A-Za-z0-9._~.txt\nDeletionDate=2026-09-15T12:34:56\n\
             X-Reprise-Folder=/c%3D%0A\n"
        );
    }

    #[test]
    fn percent_decode_keeps_bad_escapes_literally() {
        assert_eq!(percent_decode("x%2Fy%zz%4"), b"x/y%zz%4");
    }

    // EXDEV needs two file systems, so these tests call the cross-device fallback directly.

    #[test]
    fn copy_then_remove_keeps_an_existing_destination_folder() {
        let t = tempfile::tempdir().unwrap();
        let from = t.folder("from");
        from.file("mine.txt", "mine");
        let to = t.folder("to");
        to.file("theirs.txt", "theirs");

        let e =
            copy_then_remove(&from, &to, None, &AtomicBool::new(false), Stuck::Leave).unwrap_err();

        assert_eq!(e.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read_to_string(to.join("theirs.txt")).unwrap(), "theirs");
        assert_eq!(std::fs::read_to_string(from.join("mine.txt")).unwrap(), "mine");
    }

    #[test]
    fn a_move_across_devices_keeps_the_mtime() {
        let shm = tempfile::tempdir_in("/dev/shm").unwrap();
        let t = tempfile::tempdir().unwrap();
        let from = shm.file("photo.jpg", "jpeg");
        let then = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        std::fs::File::open(&from)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(then))
            .unwrap();
        let to = t.path().join("photo.jpg");
        let dev = |p: &Path| std::fs::metadata(p).unwrap().dev();

        if dev(shm.path()) == dev(t.path()) {
            eprintln!("/dev/shm and the temp dir share a device: calling copy_then_remove");
            copy_then_remove(&from, &to, None, &AtomicBool::new(false), Stuck::Leave).unwrap();
        } else {
            move_to_free(&from, &to).unwrap();
        }

        assert!(!from.exists());
        assert_eq!(std::fs::metadata(&to).unwrap().modified().unwrap(), then);
    }

    #[test]
    fn copy_then_remove_moves_a_symlink_as_a_link() {
        let t = tempfile::tempdir().unwrap();
        let target = t.folder("target");
        target.file("keep.txt", "x");
        let link = t.path().join("link");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let to = t.path().join("moved");
        copy_then_remove(&link, &to, None, &AtomicBool::new(false), Stuck::Leave).unwrap();
        assert!(!link.exists() && std::fs::symlink_metadata(&link).is_err());
        assert!(std::fs::symlink_metadata(&to).unwrap().file_type().is_symlink());
        assert_eq!(std::fs::read_link(&to).unwrap(), target);
        assert!(target.join("keep.txt").exists());
        let f = t.file("f.txt", "hi");
        copy_then_remove(&f, &t.path().join("g.txt"), None, &AtomicBool::new(false), Stuck::Leave)
            .unwrap();
        assert!(!f.exists());
        assert_eq!(std::fs::read_to_string(t.path().join("g.txt")).unwrap(), "hi");
        copy_then_remove(
            &target,
            &t.path().join("dir"),
            None,
            &AtomicBool::new(false),
            Stuck::Leave,
        )
        .unwrap();
        assert!(!target.exists());
        assert!(t.path().join("dir/keep.txt").exists());
    }

    #[test]
    fn copy_then_remove_stopped_during_the_flush_keeps_the_original() {
        let t = tempfile::tempdir().unwrap();
        let (file, folder, link) = (t.path().join("a"), t.path().join("b"), t.path().join("c"));
        std::fs::write(&file, "a").unwrap();
        folder.file("inner.txt", "b");
        std::os::unix::fs::symlink(&file, &link).unwrap();
        for from in [&file, &folder, &link] {
            let stop = std::sync::Arc::new(AtomicBool::new(false));
            let flag = stop.clone();
            crate::ops::IN_FLUSH.set(Some(Box::new(move || {
                flag.store(true, std::sync::atomic::Ordering::Relaxed)
            })));
            let to = t.path().join("moved");
            crate::ops::FLUSHES.set(0);
            let e = copy_then_remove(from, &to, None, &stop, Stuck::Leave).unwrap_err();
            assert_eq!(e.kind(), io::ErrorKind::Interrupted);
            assert_eq!(crate::ops::FLUSHES.get(), 0, "no flush after the stop");
            assert!(std::fs::symlink_metadata(from).is_ok(), "{} stays", from.display());
            assert!(
                std::fs::symlink_metadata(&to).is_err(),
                "no copy of {} is left",
                from.display()
            );
        }
        assert_eq!(std::fs::read_to_string(folder.join("inner.txt")).unwrap(), "b");
    }

    #[test]
    fn a_folder_move_flushes_a_drive_once_and_waits_on_a_disk_file_by_file() {
        let t = tempfile::tempdir().unwrap();
        let from = t.path().join("proj");
        for d in 0..4 {
            std::fs::create_dir_all(from.join(format!("d{d}"))).unwrap();
            for f in 0..25 {
                from.file(format!("d{d}/f{f}.txt"), "x");
            }
        }
        let flushes = |onto_a_drive: bool, disk: &str| {
            let (from, disk) = (t.path().join("proj"), t.path().join(disk));
            let to = disk.join("proj");
            std::fs::create_dir(&disk).unwrap();
            crate::jobs::ONTO_A_DRIVE.set(Some(onto_a_drive));
            crate::ops::FLUSHES.set(0);
            crate::testfs::slow::set(&disk, std::time::Duration::ZERO);
            let left = crate::progress::metered(&Default::default(), || {
                copy_then_remove(&from, &to, None, &AtomicBool::new(false), Stuck::Leave)
            });
            let stirs = crate::testfs::slow::clear(&disk);
            assert_eq!(stirs.len(), if onto_a_drive { 0 } else { 100 + 4 + 1 });
            assert!(crate::testfs::slow::each_stirred(&stirs), "a wait for each");
            crate::jobs::ONTO_A_DRIVE.set(None);
            assert_eq!(left.unwrap(), crate::ops::LeftOut::default());
            assert_eq!(std::fs::read_to_string(to.join("d3/f24.txt")).unwrap(), "x");
            std::fs::rename(&to, &from).unwrap();
            crate::ops::FLUSHES.get()
        };
        assert_eq!(flushes(true, "usb"), 1, "the whole tree at once");
        assert_eq!(flushes(false, "disk"), 100 + 4 + 1, "each file and folder");
    }

    #[test]
    fn a_folder_move_to_a_drive_that_cannot_flush_keeps_the_original() {
        let t = tempfile::tempdir().unwrap();
        let (from, to) = (t.path().join("proj"), t.path().join("usb"));
        from.file("a.txt", "a");
        crate::jobs::ONTO_A_DRIVE.set(Some(true));
        crate::progress::FLUSH_FAULT.set(Some(crate::progress::FlushFault::Eio));
        let moved = copy_then_remove(&from, &to, None, &AtomicBool::new(false), Stuck::Leave);
        crate::progress::FLUSH_FAULT.set(None);
        crate::jobs::ONTO_A_DRIVE.set(None);
        assert_eq!(moved.unwrap_err().raw_os_error(), Some(libc::EIO));
        assert_eq!(std::fs::read_to_string(from.join("a.txt")).unwrap(), "a");
        assert!(!to.exists());
    }

    #[test]
    fn each_item_renamed_without_a_journal_is_on_the_disk_before_the_next_one() {
        type Way = fn(&Path, Bins) -> bool;
        // The folders of a bin made just now go first.
        let binned = &[
            "Trash/files",
            "Trash/info",
            "Trash/info/a.txt.trashinfo",
            "Trash/info",
            "Trash/files/a.txt",
            "Trash/files",
            "Trash",
            "",
            "in",
        ];
        // Undoes a move of `at` from the path below its top, with the bins that hold that.
        fn undone(at: &Path, from: &str, bins: &Bins) -> bool {
            let from = at.ancestors().nth(2).unwrap().join(from);
            fs::create_dir_all(from.parent().unwrap()).unwrap();
            let (to, id) = (at.to_path_buf(), None);
            let step = Undoable::Move { from, to, listed: false, id, left: None, link: None };
            crate::undo::Step::alone(step).reverse(Some(bins), &mut Default::default()).is_ok()
        }
        let ways: [(&str, Way, &[&str]); 7] = [
            (
                "rename",
                |at, _| crate::hidden::rename(at, &at.with_file_name("new")).is_ok(),
                &["in/new", "in", ""],
            ),
            (
                "rename of a name on the list of hidden ones",
                |at, _| {
                    fs::write(at.with_file_name(".hidden"), "a.txt\n").unwrap();
                    crate::hidden::rename(at, &at.with_file_name("new")).is_ok()
                },
                &["in/new", "in", "", "in/.hidden", "in", ""],
            ),
            (
                "move of three",
                |at, _| {
                    ["b.txt", "c.txt"]
                        .iter()
                        .for_each(|n| fs::write(at.with_file_name(n), n).unwrap());
                    let to = at.ancestors().nth(2).unwrap().join("to");
                    fs::create_dir_all(&to).unwrap();
                    ["a.txt", "b.txt", "c.txt"].iter().all(|n| {
                        let (src, op) = (at.with_file_name(n), crate::ops::DropOp::Move);
                        crate::ops::put_in(&src, n, false, &to, op, &[], &|_| None).is_ok()
                    })
                },
                &[
                    "to/a.txt", "to", "", "in", "to/b.txt", "to", "", "in", "to/c.txt", "to", "",
                    "in",
                ],
            ),
            (
                "Undo of a move",
                |at, bins| undone(at, "was/a.txt", &bins),
                &["was/a.txt", "was", "", "in"],
            ),
            (
                "Undo of a move out of a folder in the bin",
                |at, bins| undone(at, "Trash/files/D/a.txt", &bins),
                &["Trash/files/D/a.txt", "Trash/files/D", "Trash/files", "Trash", "", "in"],
            ),
            ("delete", |at, bins| bins.trash(at, None).is_ok(), binned),
            (
                "delete of several",
                |at, bins| Trashing::into(Some(bins)).trash(at, None).is_ok(),
                binned,
            ),
        ];
        for (way, run, order) in ways {
            for (fs, passes) in
                [(0x4d44, false), (0x2011_bab0, false), (0x7366_746e, false), (0xef53, true)]
            {
                let t = tempfile::tempdir().unwrap();
                std::fs::create_dir(t.path().join("in")).unwrap();
                let at = t.path().join("in/a.txt");
                let bins = || Bins::new(t.path().join("Trash"), Vec::new());
                std::fs::write(&at, "a").unwrap();
                let done = crate::testfs::unflushable(fs, || run(&at, bins()));
                assert_eq!((done, at.exists()), (passes, false), "{way} {fs:x}");
                for made in ["Trash", "to", "was", "in"] {
                    std::fs::remove_dir_all(t.path().join(made)).ok();
                }
                std::fs::create_dir(t.path().join("in")).unwrap();
                std::fs::write(&at, "a").unwrap();
                let synced = crate::testfs::synced(fs, t.path(), || assert!(run(&at, bins())));
                assert_eq!(synced, if passes { &[] } else { order }, "{way} {fs:x}");
            }
        }
    }

    #[test]
    fn a_folder_that_grows_on_exfat_is_on_the_disk_before_the_item_leaves_its_old_one() {
        for (fs, first) in [(0x2011_bab0, 2), (0x4d44, 0)] {
            // Any new name makes a folder there grow.
            let t = tempfile::tempdir_in("/dev/shm").unwrap();
            let p = |n: &str| t.path().join(n);
            for dir in ["to", "Trash/files", "Trash/info"] {
                fs::create_dir_all(p(dir)).unwrap();
            }
            ["a.txt", "b.txt"].iter().for_each(|n| fs::write(p(n), n).unwrap());
            crate::ops::GROWS.set(true);
            let moved = crate::testfs::synced(fs, t.path(), || {
                move_to_free(&p("a.txt"), &p("to/a.txt")).unwrap();
            });
            let binned = crate::testfs::synced(fs, t.path(), || {
                trash_in(&p("Trash"), &p("b.txt")).unwrap();
            });
            crate::ops::GROWS.set(false);
            assert_eq!(moved, ["", "to", "to/a.txt", "to", ""][2 - first..], "{fs:x}");
            // Past the two flushes of the record.
            let files = ["Trash", "Trash/files", "Trash/files/b.txt", "Trash/files", "Trash", ""];
            assert_eq!(binned[2..], files[2 - first..], "{fs:x}");
        }
    }

    #[test]
    fn two_jobs_that_move_files_into_one_exfat_folder_do_not_fail_each_other() {
        let t = tempfile::tempdir_in("/dev/shm").unwrap();
        let (from, to) = (t.path().join("from"), t.path().join("to"));
        fs::create_dir(&from).unwrap();
        fs::create_dir(&to).unwrap();
        std::thread::scope(|s| {
            for job in ["a", "b"] {
                let (from, to) = (&from, &to);
                s.spawn(move || {
                    crate::ops::FS_TYPE.set(Some(0x2011_bab0));
                    for name in (0..500).map(|i| format!("{job}{i}")) {
                        fs::write(from.join(&name), "").unwrap();
                        move_to_free(&from.join(&name), &to.join(&name)).unwrap();
                    }
                });
            }
        });
        assert_eq!(names(&to).len(), 1000);
    }

    #[test]
    fn a_rename_that_its_stop_takes_back_is_flushed_at_its_old_place() {
        use std::sync::atomic::Ordering;
        let t = tempfile::tempdir().unwrap();
        let (top, to) = (t.path().to_path_buf(), t.path().join("b.txt"));
        top.file("a.txt", "a");
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        dead::hold("rename", &to);
        let (at, stopped) = (to.clone(), stop.clone());
        let moving = std::thread::spawn(move || {
            crate::testfs::synced(0x2011_bab0, &top, || {
                let e = move_whole_until(&top.join("a.txt"), &at, &stopped).unwrap_err();
                assert_eq!(e.kind(), io::ErrorKind::Interrupted);
            })
        });
        dead::reached_soon("rename", &to);
        stop.store(true, Ordering::Relaxed);
        dead::let_go("rename", &to);
        assert_eq!(moving.join().unwrap(), ["a.txt", ""]);
    }

    #[test]
    fn a_link_and_a_file_nobody_may_read_are_renamed_on_ntfs() {
        let t = tempfile::tempdir().unwrap();
        let (link, shut) = (t.path().join("link"), t.path().join("shut"));
        std::os::unix::fs::symlink("gone", &link).unwrap();
        std::fs::write(&shut, "a").unwrap();
        std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o200)).unwrap();
        for at in [link, shut] {
            crate::ops::FS_TYPE.set(Some(0x7366_746e));
            let renamed = crate::hidden::rename(&at, &at.with_extension("new"));
            crate::ops::FS_TYPE.set(None);
            assert!(renamed.is_ok(), "{at:?}: {renamed:?}");
        }
    }

    #[test]
    fn an_item_restored_without_a_journal_is_on_the_disk_before_its_record_goes() {
        type Way = fn(&Trashed) -> bool;
        let ways: [(&str, Way); 2] =
            [("in place", |t| restore(t).is_ok()), ("numbered", |t| restore_free(t).is_ok())];
        for (way, run) in ways {
            for (fs, passes) in
                [(0x4d44, false), (0x2011_bab0, false), (0x7366_746e, false), (0xef53, true)]
            {
                let (_t, bins, drive) = drives();
                let binned = || {
                    drive.file("a.txt", "a");
                    bins.trash(&drive.join("a.txt"), None).unwrap()
                };
                let item = binned();
                assert_eq!(crate::testfs::unflushable(fs, || run(&item)), passes, "{way} {fs:x}");
                assert_eq!(item.info.exists(), !passes, "{way} {fs:x}: the record");
                let item = binned();
                let synced = crate::testfs::synced(fs, &drive, || assert!(run(&item)));
                let bin = format!(".Trash-{}", uid());
                let order =
                    ["a.txt".into(), "".into(), format!("{bin}/files"), format!("{bin}/info")];
                assert_eq!(synced, if passes { &[][..] } else { &order }, "{way} {fs:x}");
            }
        }
    }

    #[test]
    fn a_file_that_a_restore_replaces_on_fat_is_on_the_disk_in_the_bin_before_the_item_is_back() {
        let (t, bins, drive) = drives();
        let at = drive.file("a.txt", "old");
        let item = bins.trash(&at, None).unwrap();
        std::fs::write(&at, "new").unwrap();
        let seen = crate::replace::Seen::of(&at).unwrap();
        let over = Replacing { seen, ..Default::default() };
        let mut held = None;
        let synced = crate::testfs::synced(0x4d44, t.path(), || {
            held = restore_over(&item, &over, &bins, &AtomicBool::new(false)).unwrap().replaced;
        });
        let below = |p: &Path| p.strip_prefix(t.path()).unwrap().display().to_string();
        let up = |p: &Path| -> Vec<String> {
            p.ancestors().take_while(|at| at.starts_with(t.path())).map(below).collect()
        };
        let held = held.unwrap();
        let record = [&held.info, held.info.parent().unwrap()].map(below).to_vec();
        let left = [&held.files, &held.info].map(|p| below(p.parent().unwrap())).to_vec();
        assert_eq!(synced, [record, up(&held.files), up(&at), left].concat());
    }

    #[test]
    fn what_cannot_be_flushed_under_its_new_name_stays_where_it_was() {
        use crate::undo::{Reversed, Step, Undoable};
        // Takes the item at the first path to the second: where it was, and whether it left there.
        type Way = fn(&Path, &Path) -> (PathBuf, bool);
        let moved: Way = |from, to| {
            let left = move_whole_until(from, to, &AtomicBool::new(false)).unwrap();
            (from.to_path_buf(), left.is_empty())
        };
        let undone: Way = |at, back| {
            let (from, to) = (back.to_path_buf(), at.to_path_buf());
            let step = Undoable::Move { from, to, listed: false, id: None, left: None, link: None };
            let mut out = Reversed::default();
            Step::alone(step).reverse(None, &mut out).unwrap();
            (at.to_path_buf(), out.unmerged.is_empty())
        };
        let restored: Way = |from, to| {
            let fault = crate::progress::FLUSH_FAULT.take();
            let mut item = trash_in(&from.with_file_name("Trash"), from).unwrap();
            crate::progress::FLUSH_FAULT.set(fault);
            item.original = to.to_path_buf();
            let left = restore(&item).unwrap();
            (item.files, left.is_empty())
        };
        for (way, run) in [("move", moved), ("Undo", undone), ("restore", restored)] {
            for (fs, goes) in [(0x4d44, false), (0x2011_bab0, false), (0xef53, true)] {
                for name in ["a.txt", "dir"] {
                    let t = tempfile::tempdir().unwrap();
                    t.file("a.txt", "a");
                    std::fs::create_dir(t.path().join("dir")).unwrap();
                    let to = t.path().join("to");
                    CROSS_MOUNTS.set(true);
                    let (was, whole) =
                        crate::testfs::unflushable(fs, || run(&t.path().join(name), &to));
                    CROSS_MOUNTS.set(false);
                    assert!(to.exists(), "{way} {name} {fs:x}: the flush comes after the rename");
                    assert_eq!((whole, !was.exists()), (goes, goes), "{way} {name} {fs:x}");
                }
            }
        }
    }

    #[test]
    fn a_folder_move_to_a_drive_flushes_through_the_folder_opened_before_the_copy() {
        let t = tempfile::tempdir().unwrap();
        let (from, drive) = (t.path().join("proj"), t.path().join("drive"));
        std::fs::create_dir(&from).unwrap();
        std::fs::create_dir(&drive).unwrap();
        from.file("a.txt", "a");
        // Once the copy has started the folder cannot be opened, so the flush works only through a
        // descriptor opened before it.
        let shut = drive.clone();
        crate::ops::BEFORE_READ.set(Some(Box::new(move |_: &Path| {
            std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o300)).unwrap();
        })));
        crate::jobs::ONTO_A_DRIVE.set(Some(true));
        let moved = copy_then_remove(
            &from,
            &drive.join("usb"),
            None,
            &AtomicBool::new(false),
            Stuck::Leave,
        );
        crate::jobs::ONTO_A_DRIVE.set(None);
        crate::ops::BEFORE_READ.take();
        std::fs::set_permissions(&drive, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(moved.unwrap(), crate::ops::LeftOut::default());
        assert_eq!(std::fs::read_to_string(drive.join("usb/a.txt")).unwrap(), "a");
        assert!(!from.exists());
    }

    /// What a drive does before it tells what another computer saved: nothing on this computer, a
    /// question on a share, an open on sshfs.
    const TELLS: [Option<&str>; 3] = [None, Some("ask"), Some("open")];

    /// Moves `from` to `to` by a copy while `file` is saved to: during the flush of the copy, or on
    /// another computer, which a share `tells` then.
    fn moved_while_saved(
        tells: Option<&'static str>,
        (from, to): (&Path, &Path),
        file: &Path,
    ) -> LeftOut {
        let path = file.to_path_buf();
        let save = move || fs::write(&path, "newer and longer").unwrap();
        let mut other = None;
        match tells {
            Some(step) => other = Some(dead::during(step, file, save)),
            None => crate::ops::IN_FLUSH.set(Some(Box::new(save))),
        }
        crate::ops::SSHFS.set(tells == Some("open"));
        let left = copy_then_remove(from, to, None, &AtomicBool::new(false), Stuck::Leave);
        crate::ops::SSHFS.set(false);
        other.into_iter().for_each(|o| o.join().expect("the server is asked"));
        left.unwrap()
    }

    #[test]
    fn a_file_changed_while_it_was_moved_stays_and_the_move_says_so() {
        for tells in TELLS {
            let t = tempfile::tempdir().unwrap();
            let (from, to) = (t.file("report.txt", "draft"), t.path().join("moved.txt"));
            let left = moved_while_saved(tells, (&from, &to), &from);
            assert_eq!(left, LeftOut::whole(Why::Changed));
            assert_eq!(std::fs::read_to_string(&from).unwrap(), "newer and longer");
            assert_eq!(std::fs::read_to_string(&to).unwrap(), "draft");
        }
    }

    #[test]
    fn a_file_replaced_on_an_smb_share_while_it_is_open_here_stays() {
        use crate::flock::tests::{Share, on_share};
        // The server ignores case; the old file keeps a name, as a backup; the share takes links.
        for (share, ignores_case, kept, links) in [
            (Share::Numbered, true, true, false),
            (Share::Unnumbered, true, true, false),
            (Share::Looked, true, false, false),
            (Share::Numbered, false, false, false),
            (Share::Numbered, false, true, true),
            (Share::Nocase, false, true, true),
        ] {
            for (folder, replaced) in [(false, true), (true, true), (false, false), (true, false)] {
                let (t, here) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
                let dir = t.folder("proj");
                let file = dir.file("notes.txt", "old");
                on_share(t.path(), share);
                on_share(&dir, share);
                let viewer = fs::File::open(&file).unwrap();
                let (new, at) = (t.file("new", "newer"), file.clone());
                crate::ops::IN_FLUSH.set(Some(Box::new(move || {
                    if replaced && kept {
                        fs::hard_link(&at, at.with_file_name("notes.txt~")).unwrap();
                    }
                    if replaced {
                        fs::rename(&new, &at).unwrap();
                    }
                    let other = at.with_file_name("notes.txT");
                    if ignores_case && share == Share::Unnumbered {
                        fs::copy(&at, &other).unwrap();
                        let saved = fs::metadata(&at).unwrap().modified().unwrap();
                        fs::File::open(&other).unwrap().set_modified(saved).unwrap();
                    } else if ignores_case {
                        fs::hard_link(&at, other).unwrap();
                    }
                })));
                crate::ops::NO_LINK.set(!links);
                let (from, to) = (if folder { &dir } else { &file }, here.path().join("moved"));
                let left = copy_then_remove(from, &to, None, &AtomicBool::new(false), Stuck::Leave);
                crate::ops::NO_LINK.set(false);
                drop(viewer);
                let case = format!("{share:?} {ignores_case} {kept} {folder} {replaced}");
                let there = fs::read_to_string(&file).ok();
                assert_eq!(there.as_deref(), replaced.then_some("newer"), "{case}");
                let left = left.unwrap();
                let told = match folder {
                    true => left.named.iter().any(|l| l.why == Why::Changed),
                    false => left == LeftOut::whole(Why::Changed),
                };
                assert_eq!(told, replaced, "{case}");
                let parts = |dir| fs::read_dir(dir).into_iter().flatten().flatten();
                let part = parts(&dir).find(|e| e.file_name().as_bytes().starts_with(b".reprise"));
                assert!(part.is_none(), "{case}: {part:?}");
            }
        }
    }

    #[test]
    fn a_move_off_fat_takes_an_original_the_kernel_read_in_again_meanwhile() {
        for (fs, goes) in [(0x4d44, true), (0xef53, false)] {
            for name in ["a.txt", "dir"] {
                let t = tempfile::tempdir().unwrap();
                let (from, dir) = (t.path().join(name), t.path().join("dir"));
                dir.file("in.txt", "in");
                t.file("a.txt", "a");
                let was = t.path().join("was");
                crate::ops::IN_FLUSH.set(Some(Box::new(move || {
                    crate::testfs::renumber(&dir.with_file_name("a.txt"));
                    crate::testfs::renumber(&dir.join("in.txt"));
                    std::fs::rename(&dir, &was).unwrap();
                    std::fs::create_dir(&dir).unwrap();
                    std::fs::rename(was.join("in.txt"), dir.join("in.txt")).unwrap();
                })));
                crate::ops::FS_TYPE.set(Some(fs));
                let to = t.path().join("to");
                let left =
                    copy_then_remove(&from, &to, None, &AtomicBool::new(false), Stuck::Leave);
                crate::ops::FS_TYPE.set(None);
                assert_eq!(left.unwrap().is_empty(), goes, "{name} {fs:x}");
                assert_eq!(!from.exists(), goes, "{name} {fs:x}");
            }
        }
    }

    #[test]
    fn a_restore_from_another_drive_that_leaves_part_keeps_it_listed_and_names_it() {
        let shm = tempfile::tempdir_in("/dev/shm").unwrap();
        let t = tempfile::tempdir().unwrap();
        let dev = |p: &Path| fs::metadata(p).unwrap().dev();
        if dev(shm.path()) == dev(t.path()) {
            eprintln!("/dev/shm and the temp dir share a device: nothing to cross");
            return;
        }
        let src = shm.folder("proj");
        src.file("notes.txt", "old");
        src.file("other.txt", "x");
        let mut item = trash_in(&shm.path().join("Trash"), &src).unwrap();
        item.original = t.path().join("proj");
        let path = item.files.join("notes.txt");
        crate::ops::IN_FLUSH.set(Some(Box::new(move || {
            fs::write(&path, "newer and longer").unwrap();
        })));
        let left = restore(&item).unwrap();
        assert_eq!(
            (left.named.iter()).map(|l| (l.path.clone(), l.why.clone())).collect::<Vec<_>>(),
            [(PathBuf::from("notes.txt"), Why::Changed)]
        );
        assert!(item.info.exists());
        assert_eq!(fs::read_to_string(item.files.join("notes.txt")).unwrap(), "newer and longer");
        assert!(!item.files.join("other.txt").exists());
        assert_eq!(fs::read_to_string(t.path().join("proj/other.txt")).unwrap(), "x");
    }

    #[test]
    fn a_restore_that_copies_a_folder_holding_a_read_only_folder_is_not_refused() {
        let t = tempfile::tempdir().unwrap();
        let src = t.path().join("proj");
        src.file("locked/a.txt", "a");
        src.file("b.txt", "b");
        let item = trash_in(&t.path().join("Trash"), &src).unwrap();
        let locked = item.files.join("locked");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o555)).unwrap();
        CROSS_MOUNTS.set(true);
        let restored = restore(&item);
        CROSS_MOUNTS.set(false);
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        let left = restored.expect("a restore that copies is not refused");
        assert!(!left.is_empty(), "what will not go is named");
        assert_eq!(fs::read_to_string(src.join("locked/a.txt")).unwrap(), "a");
        assert_eq!(fs::read_to_string(src.join("b.txt")).unwrap(), "b");
        assert!(item.info.exists(), "the remainder stays listed");
    }

    #[test]
    fn a_file_deleted_while_it_was_moved_counts_as_moved() {
        let t = tempfile::tempdir().unwrap();
        let (from, to) = (t.path().join("a.txt"), t.path().join("b.txt"));
        std::fs::write(&from, "a").unwrap();
        let path = from.clone();
        crate::ops::IN_FLUSH.set(Some(Box::new(move || std::fs::remove_file(&path).unwrap())));
        let left =
            copy_then_remove(&from, &to, None, &AtomicBool::new(false), Stuck::Leave).unwrap();
        assert_eq!(left, LeftOut::default());
        assert_eq!(std::fs::read_to_string(&to).unwrap(), "a");
    }

    #[test]
    fn a_folder_whose_file_changed_while_it_was_moved_keeps_it_and_names_it() {
        use crate::ops::Stayed;
        for tells in TELLS {
            let t = tempfile::tempdir().unwrap();
            let (from, to) = (t.path().join("proj"), t.path().join("moved"));
            let notes = from.file("notes.txt", "old");
            from.file("other.txt", "x");
            let id = crate::undo::file_id(&from).unwrap();
            let left = moved_while_saved(tells, (&from, &to), &notes);
            assert_eq!(left.stayed, Stayed::Part(id));
            assert_eq!(
                (left.named.iter()).map(|l| (l.path.clone(), l.why.clone())).collect::<Vec<_>>(),
                [(PathBuf::from("notes.txt"), Why::Changed)]
            );
            assert!(!from.join("other.txt").exists());
            assert_eq!(std::fs::read_to_string(&notes).unwrap(), "newer and longer");
            assert_eq!(std::fs::read_to_string(to.join("notes.txt")).unwrap(), "old");
        }
    }

    #[test]
    fn a_move_stopped_during_the_flush_keeps_a_file_another_job_put_in_the_destination() {
        let t = tempfile::tempdir().unwrap();
        let from = t.folder("Photos");
        from.file("a.jpg", "a");
        let notes = t.file("notes.txt", "theirs");
        let to = t.path().join("usb/Photos");
        std::fs::create_dir(to.parent().unwrap()).unwrap();
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let (flag, at, notes_from) = (stop.clone(), to.clone(), notes.clone());
        crate::ops::IN_FLUSH.set(Some(Box::new(move || {
            let _ = std::fs::create_dir(&at);
            std::fs::rename(&notes_from, at.join("notes.txt")).unwrap();
            flag.store(true, std::sync::atomic::Ordering::Relaxed);
        })));
        let e = copy_then_remove(&from, &to, None, &stop, Stuck::Leave).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::Interrupted);
        assert_eq!(std::fs::read_to_string(to.join("notes.txt")).unwrap(), "theirs");
        assert!(!to.join("a.jpg").exists(), "the stopped copy is not in Photos");
        assert_eq!(std::fs::read_to_string(from.join("a.jpg")).unwrap(), "a");
        let left: Vec<_> = std::fs::read_dir(to.parent().unwrap()).unwrap().collect();
        assert_eq!(left.len(), 1, "only Photos is in usb, no part");
    }

    fn capped() -> (tempfile::TempDir, Bins, PathBuf, u64) {
        let (t, mut bins, drive) = drives();
        bins.policy.global.max_percent = 1;
        let cap = bins.policy.global.cap(bincap::drive_size(&bins.home));
        (t, bins, drive, cap)
    }

    fn sparse(path: &Path, len: u64) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::File::create(path).unwrap().set_len(len).unwrap();
    }

    #[test]
    fn an_item_bigger_than_the_whole_cap_is_refused_and_left() {
        let (t, bins, _drive, cap) = capped();
        let big = t.path().join("home/big.iso");
        sparse(&big, cap + 1);
        let fits = t.path().join("home/fits.iso");
        sparse(&fits, cap);

        assert!(bins.measure(&big).unwrap().too_big());
        assert!(!bins.measure(&fits).unwrap().too_big());
        let e = bins.trash(&big, None).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::FileTooLarge);
        assert!(big.exists());
        assert!(!bins.home.join("files").exists());
        bins.trash(&fits, None).unwrap();
    }

    #[test]
    fn settings_that_cannot_be_read_erase_nothing_to_make_room() {
        // What this program read before another one allowed the bin more.
        let tenth = "[recycle_bin]\nmax_percent = 10\n";
        for (now, erases) in [
            (tenth, true),
            ("[recycle_bin\nmax_percent = 50\n", false),
            ("[recycle_bin]\nmax_percent = \"50\"\n", false),
            ("", false),
        ] {
            let t = tempfile::tempdir().unwrap();
            let _bin = TempBin::at(t.path());
            let config = t.file("config.toml", tenth);
            assert!(Bins::system().unwrap().unread.is_none());
            fs::write(&config, now).unwrap();
            let bins = Bins::system().unwrap();
            let size = bincap::drive_size(t.path()) / 100 * 6;
            let file = |name: &str| {
                let path = t.path().join(name);
                sparse(&path, size);
                path
            };
            let held = trash_in(&bins.home, &file("old")).unwrap();

            let put = bins.trash(&file("new"), None).unwrap();

            assert_eq!(held.files.exists(), !erases, "{now}");
            assert!(put.files.exists());
        }
    }

    #[test]
    fn trashing_past_the_cap_erases_the_oldest_items_first() {
        let (t, bins, _drive, cap) = capped();
        let item = |name: &str| {
            let p = t.path().join("home").join(name);
            sparse(&p, cap * 2 / 5);
            bins.trash(&p, None).unwrap()
        };
        let (a, b) = (item("a"), item("b"));
        for (put, date) in [(&a, "2026-02-01T00:00:00"), (&b, "2026-01-01T00:00:00")] {
            let body = format!("[Trash Info]\nPath=/x\nDeletionDate={date}\n");
            fs::write(&put.info, body).unwrap();
        }
        let c = item("c");

        assert!(!b.files.exists() && !b.info.exists());
        assert!(a.files.exists() && c.files.exists());
        assert_eq!(bincap::used(&bins.home), 2 * (cap * 2 / 5));
    }

    #[test]
    fn a_refused_trash_past_the_cap_erases_nothing() {
        let (t, bins, _drive, cap) = capped();
        let old = t.path().join("home/old");
        sparse(&old, cap * 3 / 5);
        let old = bins.trash(&old, None).unwrap();
        let shut = t.path().join("home/shut");
        sparse(&shut.join("new"), cap * 3 / 5);
        fs::set_permissions(&shut, fs::Permissions::from_mode(0o555)).unwrap();

        let r = bins.trash(&shut.join("new"), None);
        fs::set_permissions(&shut, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(r.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
        assert!(old.files.exists() && old.info.exists());
        assert!(shut.join("new").exists());
    }

    #[test]
    fn trashing_reuses_the_measure_while_the_folder_is_unchanged() {
        let (t, bins, _drive) = drives();
        let dir = t.path().join("home/Photos");
        dir.file("2026/a.jpg", [0u8; 300]);
        let measured = bins.measure(&dir).unwrap();
        assert_eq!(measured.size, 300);
        // Deeper than the folder's own entries: the stamp does not see it.
        dir.file("2026/b.jpg", [0u8; 200]);
        bins.trash(&dir, Some(measured)).unwrap();
        assert_eq!(bincap::used(&bins.home), 300, "the measured size is kept");
    }

    #[test]
    fn a_folder_that_gains_an_entry_after_its_measure_is_measured_again() {
        let (t, bins, _drive, cap) = capped();
        let dir = t.path().join("home/Downloads");
        sparse(&dir.join("part.bin"), cap / 2);
        let measured = bins.measure(&dir).unwrap();
        assert!(!measured.too_big());
        std::thread::sleep(std::time::Duration::from_millis(50));
        sparse(&dir.join("more.bin"), cap);

        let e = bins.trash(&dir, Some(measured)).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::FileTooLarge);
        assert!(dir.exists());
    }

    #[test]
    fn a_trashed_folder_gets_its_line_in_directorysizes() {
        let (t, bins, _drive) = drives();
        let dir = t.path().join("home/Photos");
        dir.file("2026/a.jpg", [0u8; 300]);
        dir.file("b.jpg", [0u8; 200]);
        bins.trash(&dir, None).unwrap();
        let sizes = fs::read_to_string(bins.home.join("directorysizes")).unwrap();
        let fields: Vec<&str> = sizes.trim_end().split(' ').collect();
        assert_eq!((fields[0], fields[2]), ("500", "Photos"), "{sizes}");
        assert_eq!(bincap::used(&bins.home), 500);

        let list = || fs::metadata(bins.home.join("directorysizes")).unwrap().ino();
        let one = list();
        dir.file("c.jpg", [0u8; 7]);
        bins.trash(&dir, None).unwrap();
        assert_eq!(list(), one, "a long list is not written again for each folder");
        assert_eq!(bincap::used(&bins.home), 507);
        let cached = || bincap::cached_sizes(&bins.home).into_values().sum::<u64>();
        assert_eq!(cached(), 507);

        let mut cut = fs::read(bins.home.join("directorysizes")).unwrap();
        cut.extend(b"73");
        bins.home.file("directorysizes", cut);
        dir.file("d.jpg", [0u8; 5]);
        bins.trash(&dir, None).unwrap();
        assert_eq!(cached(), 512, "a line cut short on a full drive stays apart");
    }

    #[test]
    fn a_folder_restored_or_erased_loses_its_line_in_directorysizes_at_the_next_count() {
        let (t, bins, _drive) = drives();
        let sizes = || fs::read_to_string(bins.home.join("directorysizes")).unwrap();
        let (a, b) = (t.path().join("home/A"), t.path().join("home/B"));
        for d in [&a, &b] {
            d.file("f", [0u8; 100]);
        }
        let ta = bins.trash(&a, None).unwrap();
        let tb = bins.trash(&b, None).unwrap();
        assert_eq!(sizes().lines().count(), 2, "{}", sizes());
        restore_free(&ta).unwrap();
        assert_eq!(sizes().lines().count(), 2, "a long list is not written again for each");
        assert_eq!(bincap::used(&bins.home), 100);
        assert!(sizes().ends_with(" B\n") && sizes().lines().count() == 1, "{}", sizes());
        erase_trashed(&tb.files, Some(&tb)).unwrap();
        assert_eq!(bincap::used(&bins.home), 0);
        assert_eq!(sizes(), "");
    }

    #[test]
    fn a_drive_set_to_remove_immediately_keeps_nothing_in_its_bin() {
        let (t, mut bins, drive) = drives();
        bins.policy.independent = true;
        let key = bins.drive_key(&drive);
        assert_eq!(key, drive.to_string_lossy(), "no device: the mount point");
        assert_eq!(bins.drive_key(t.path()), bincap::HOME);
        bins.policy.drives.insert(key, Rule { remove_immediately: true, max_percent: 10 });
        let on_drive = drive.file("x.txt", "x");
        let at_home = t.path().join("home/y.txt");
        sparse(&at_home, 1);

        assert_eq!(bins.fate(&on_drive), Fate::RemoveImmediately);
        assert_eq!(bins.fate(&at_home), Fate::Recycle);
        assert_eq!(bins.measure(&on_drive), None);
        let e = bins.trash(&on_drive, None).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::Unsupported);
        assert!(on_drive.exists());
        bins.trash(&at_home, None).unwrap();

        bins.policy.independent = false;
        bins.policy.global.remove_immediately = true;
        assert_eq!(bins.fate(&at_home), Fate::RemoveImmediately);
    }
}
