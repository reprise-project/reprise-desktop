//! The hidden name a copy is built under, `.reprise-<pid>-<start>.part`, and the sweep of parts
//! whose program is gone.
//!
//! A part is recorded in [`records`] from before it is made until it lands or goes: a file named
//! `<machine>-<pid>-<start>-<hash of its folder's device and inode and its name>` that holds its
//! device and inode, and on a drive without a journal its mount, from the moment the top entry
//! exists, before it is filled. A sweep removes only a part recorded on this machine, as the entry
//! and under the mount it is now: any other stays, its record goes, as does one still empty. Only a
//! folder's nightly copy goes by the name alone, a day later ([`clear_old`]).

use super::mounts::{mounted, out_since};
use crate::undo::FileId;
use reprisebus::mutex::lock;
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::ffi::{CStr, CString, OsStr, OsString};
use std::io::{Read, Write};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime};

const PREFIX: &str = ".reprise-";
const SUFFIX: &str = ".part";
/// Above the 10 ms to which FAT and exFAT keep the time a file was made.
const SAME_TIME: Duration = Duration::from_millis(20);

/// Whether `a` and `b` are when one entry was made, as each mount of its drive tells it.
pub(crate) fn made_at_once(a: SystemTime, b: SystemTime) -> bool {
    a.duration_since(b).unwrap_or_else(|e| e.duration()) < SAME_TIME
}

/// The folder of part records: `$XDG_STATE_HOME/reprise/parts`.
fn records() -> Option<PathBuf> {
    Some(reprisexdg::state_home()?.join("reprise/parts"))
}

/// This machine's id, else its host name.
fn machine() -> Option<&'static str> {
    static ID: OnceLock<Option<String>> = OnceLock::new();
    ID.get_or_init(|| {
        ["/etc/machine-id", "/proc/sys/kernel/hostname"].iter().find_map(|f| {
            let read = std::fs::read_to_string(f).ok()?;
            let id: String =
                (read.chars()).filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
            (!id.is_empty()).then_some(id)
        })
    })
    .as_deref()
}

/// The record of the part at `path` that `(pid, start)` makes on this machine, keyed by its folder's
/// device and inode, so any spelling of the folder finds it.
fn record_of(pid: u32, start: u64, path: &Path) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty());
    let folder = std::fs::metadata(dir.unwrap_or(Path::new("."))).ok()?;
    let key = format!("{} {}/", folder.dev(), folder.ino());
    let bytes = key.as_bytes().iter().chain(path.file_name()?.as_bytes());
    // FNV-1a, which a later build hashes the same.
    let hash = bytes
        .fold(0xcbf2_9ce4_8422_2325_u64, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
    Some(records()?.join(format!("{}-{pid}-{start}-{hash:016x}", machine()?)))
}

#[derive(Debug, PartialEq, Eq)]
enum Recorded {
    /// The part's top entry was not made yet.
    Making,
    /// The entry, and the mount it was made under ([`mounted`]).
    Made(FileId, Option<String>),
}

/// The record at `record`, None when there is none or it cannot be read.
fn read_record(record: &Path) -> Option<Recorded> {
    let file = super::open_regular_nofollow(record).ok()?;
    let mut text = String::new();
    file.take(128).read_to_string(&mut text).ok()?;
    if text.is_empty() {
        return Some(Recorded::Making);
    }
    let mut said = text.trim_end().splitn(3, ' ');
    let id = (said.next()?.parse().ok()?, said.next()?.parse().ok()?);
    Some(Recorded::Made(id, said.next().map(str::to_string)))
}

/// A part this process makes, recorded until it is dropped.
pub(crate) struct Part {
    path: PathBuf,
    /// Its folder, open, and its name there: `path` may lead through a descriptor that is closed by
    /// the time the drive answers again. The parts a put gives up in one folder share it.
    at: Option<(Arc<std::fs::File>, CString)>,
    /// `path` as the host names it.
    shown: PathBuf,
    id: Cell<Option<FileId>>,
    /// Keeps the entry's inode number its own ([`super::cut`]).
    held: Cell<Option<OwnedFd>>,
    record: Option<PathBuf>,
    /// The [`mounted`] of its folder when it was made.
    mount: Option<String>,
    /// Where in a folder of [`staging`] the entry was moved from, back to which [`Part::give_up`] moves it.
    staged: Cell<Option<PathBuf>>,
}

/// The resolved parts of this process that are folders of what a put takes on ([`staging`]).
static STAGES: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// Lets copies take what lies in the folder `part` by a rename ([`Dest::takes`]).
pub(super) fn staging(part: &Part) {
    let mut stages = lock(&STAGES);
    stages.retain(|s| s.exists());
    stages.extend(part.path.canonicalize());
}

/// Whether `path` lies in a folder of [`staging`].
fn staged(path: &Path) -> bool {
    let stages = lock(&STAGES);
    if stages.is_empty() {
        return false;
    }
    // A merge names a folder by its descriptor.
    let real = path.parent().and_then(|dir| dir.canonicalize().ok());
    real.is_some_and(|dir| stages.iter().any(|s| dir.starts_with(s)))
}

thread_local! {
    /// The parts this thread's put gave up that are still there ([`collect_left`]).
    static LEFT: RefCell<Option<Vec<Part>>> = const { RefCell::new(None) };
}

/// The parts on gvfs shares that ended puts left, for the next put into their folder ([`sweep`]): a
/// new connection numbers files anew, so no record finds them once this process lets go of them.
static KEPT: Mutex<Vec<Part>> = Mutex::new(Vec::new());

/// This thread, a put's, keeps the parts it gives up and cannot remove until [`settle_left`].
pub(crate) fn collect_left() {
    LEFT.set(Some(Vec::new()));
}

/// Has [`settle_left`] name the parts of this process that folder `dir` holds, as its drive is back
/// from a pull: one renamed just before can still have its old name on the disk.
pub(crate) fn note_left(dir: &Path) {
    let own = own_start().map(|start| (std::process::id(), start));
    let names = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.file_name());
    LEFT.with_borrow_mut(|left| {
        let Some(left) = left else { return };
        for path in names.filter(|n| own.is_some() && owner(n) == own).map(|n| dir.join(n)) {
            if left.iter().all(|part| part.shown != path) {
                left.push(Part::unplugged(path));
            }
        }
    });
}

/// Removes the file `path` that this thread's job made under the mount `was` ([`mounted`]). Once
/// its drive was unplugged it stays, for [`settle_left`] to name.
pub(crate) fn remove_made(path: &Path, was: Option<&str>) {
    let stays = match out_since(path.parent().unwrap_or(Path::new(".")), was) {
        true => {
            let part = Part::unplugged(path.to_path_buf());
            LEFT.with_borrow_mut(|left| left.as_mut().map(|left| left.push(part)))
                .ok_or_else(|| std::io::Error::other("its drive was unplugged"))
        }
        false => std::fs::remove_file(path),
    };
    if let Err(e) = stays {
        log::warn!("reprisefs: cannot remove {}: {e}", path.display());
    }
}

/// Tries the parts [`collect_left`] kept again, now that the put ends, and returns the paths of those
/// that stay. Once `stop` is set the rest counts as staying, untried.
pub(crate) fn settle_left(stop: &AtomicBool) -> Vec<PathBuf> {
    let mut left = LEFT.take().unwrap_or_default();
    left.retain(|part| {
        crate::progress::step();
        // On a stick a look is quick, and tells whether the disk has the part.
        stop.load(Ordering::Relaxed) && part.mount.is_none() || part.stays()
    });
    let paths = left.iter().map(|p| p.shown.clone()).collect();
    for part in left {
        part.keep();
    }
    paths
}

impl Part {
    /// Records `path`, under an [`own`] name, as a part this process is about to make. None when
    /// another part has that name: a file about to be replaced is linked beside the part that takes
    /// its place, and another job may be putting into the folder. A name the drive will not look at
    /// is still tried, for its own failure to be the one told.
    pub(super) fn making(path: PathBuf) -> Option<Part> {
        let record = own_start().and_then(|start| record_of(std::process::id(), start, &path));
        let recorded = record.as_deref().map(new_record);
        let answers = || match std::fs::symlink_metadata(&path) {
            Ok(_) => true,
            Err(e) => e.kind() == std::io::ErrorKind::NotFound,
        };
        if matches!(recorded, Some(Ok(false))) && answers() {
            return None;
        }
        if let (Some(r), Some(Err(e))) = (&record, &recorded) {
            log::warn!("reprisefs: cannot record {}: {e}", r.display());
        }
        Some(Part::at(path, record.filter(|_| matches!(recorded, Some(Ok(true))))))
    }

    /// An entry at `path` from before its drive was unplugged.
    fn unplugged(path: PathBuf) -> Part {
        let mut part = Part::at(path, None);
        part.mount = Some(String::new());
        part
    }

    fn at(path: PathBuf, record: Option<PathBuf>) -> Part {
        let at = super::erase::parent_and_name(&path).ok();
        let at = at.map(|(dir, name)| (Arc::new(dir), name));
        let folder = path.parent().unwrap_or(Path::new("."));
        // A merge's folder is a descriptor's path.
        let real = folder.starts_with("/proc/self/fd").then(|| std::fs::read_link(folder).ok());
        let real = real.flatten().unwrap_or_else(|| folder.to_path_buf());
        let mount = mounted(folder);
        // Nothing made on a drive that is out gets to it, and `real` may lead nowhere.
        let out = mount.is_some() && out_since(&real, mount.as_deref());
        Part {
            shown: real.join(path.file_name().unwrap_or_default()),
            mount: mount.filter(|_| !out),
            path,
            at: at.filter(|_| !out),
            id: Cell::new(None),
            held: Cell::new(None),
            record,
            staged: Cell::new(None),
        }
    }

    /// The part's top entry now exists, made by this process: its record names that entry. Later
    /// calls keep the first entry.
    pub(super) fn made(&self) {
        if let Ok(m) = std::fs::symlink_metadata(&self.path) {
            self.note((m.dev(), m.ino()));
        }
    }

    /// [`Part::made`] with the top entry's device and inode read from the entry open as `fd`.
    pub(super) fn made_as(&self, fd: BorrowedFd, id: FileId) {
        if self.id.get().is_none() {
            self.held.set(super::at::hold(fd).ok());
        }
        self.note(id);
    }

    fn note(&self, (dev, ino): FileId) {
        if self.id.get().is_some() {
            return;
        }
        self.id.set(Some((dev, ino)));
        if let Some(r) = &self.record {
            let mount = self.mount.as_deref().unwrap_or_default();
            let wrote = std::fs::OpenOptions::new()
                .write(true)
                .custom_flags(libc::O_NOFOLLOW)
                .open(r)
                .and_then(|mut f| f.write_all(format!("{dev} {ino} {mount}\n").as_bytes()));
            if let Err(e) = wrote {
                log::warn!("reprisefs: cannot record {}: {e}", r.display());
            }
        }
    }

    /// The device and inode the part had when made.
    pub(super) fn id(&self) -> Option<FileId> {
        self.id.get()
    }

    /// [`Part::give_up`] where making the part failed with `e`, which a drive may report after it made
    /// the entry.
    pub(super) fn unmade(self, e: &std::io::Error) {
        if self.id().is_some() || e.kind() != std::io::ErrorKind::AlreadyExists {
            self.give_up();
        }
    }

    /// Give up the part after a failure and remove its entry. One that stays, as its drive went away,
    /// waits for the end of this thread's put ([`collect_left`]) or keeps its record for a later
    /// sweep.
    pub(crate) fn give_up(mut self) {
        // A put tried again, or under another name, finds it there.
        if let Some(from) = self.staged.take()
            && crate::trash::rename_free(&self.path, &from).is_ok()
        {
            return;
        }
        if !self.stays() {
            return;
        }
        let alone = LEFT.with_borrow_mut(|left| {
            let Some(left) = left else {
                return Some(self);
            };
            let near = left.iter().find(|p| p.shown.parent() == self.shown.parent());
            if let (Some((dir, _)), Some((same, _))) =
                (&mut self.at, near.and_then(|p| p.at.as_ref()))
            {
                *dir = same.clone();
            }
            self.held.set(super::cut::spare(self.held.take()));
            left.push(self);
            None
        });
        if let Some(part) = alone {
            log::warn!(
                "reprisefs: {} is an unfinished copy that could not be removed",
                part.shown.display()
            );
            part.keep();
        }
    }

    /// Removes the entry this process made; whether it, or a drive that does not say, is still
    /// there. Without an id only the record, which one part has at a time, says the name is this one's.
    /// Another entry at the name counts as this one while no handle kept its number
    /// ([`super::cut::spare`]).
    fn stays(&self) -> bool {
        // FAT says of a drive that is out, or was, that the entry went, whatever the disk holds.
        let folder = self.shown.parent().unwrap_or(Path::new("."));
        if self.mount.is_some() && out_since(folder, self.mount.as_deref()) {
            return self.stays_by_path();
        }
        let Some((dir, name)) = &self.at else {
            return false;
        };
        if self.id().is_none() && self.record.is_none() {
            return false;
        }
        match super::cut::clear(dir.as_fd(), name, self.id()) {
            super::cut::Cleared::Gone => false,
            super::cut::Cleared::Stays(_) => self.stays_by_path(),
            super::cut::Cleared::Theirs => {
                let held = self.held.take();
                let numbered = held.is_some();
                self.held.set(held);
                self.id().is_some() && !numbered
            }
        }
    }

    /// [`Part::stays`] on a drive put back in, whose old mount `at` leads to. Its numbers may be
    /// others then, so only the time the entry was made tells it from another with its name.
    fn stays_by_path(&self) -> bool {
        use crate::places::{drive_away, drive_root};
        if drive_root(&self.shown).is_none() || drive_away(&self.shown).is_some() {
            return true;
        }
        let found = super::erase::parent_and_name(&self.shown).and_then(|(dir, name)| {
            let now = std::fs::symlink_metadata(super::at::path_in(dir.as_fd(), &name))?;
            Ok((dir, name, now))
        });
        let (dir, name, now) = match found {
            Ok(found) => found,
            Err(e) => return e.kind() != std::io::ErrorKind::NotFound,
        };
        // The pull may have cut its entry off from the space it names, which the drive then calls
        // free. What was written since can lie there, and a removal would free it.
        if super::put::unjournalled(&self.shown) {
            return true;
        }
        let Some((made, there)) = self.made_at().zip(now.created().ok()) else {
            return true;
        };
        // Never a folder, which may hold files that somebody put into it since: it takes no unlink.
        made_at_once(made, there) && super::unlink_at(dir.as_fd(), &name, 0).is_err()
    }

    /// When the entry held open was made, None without one or on a drive that does not say.
    fn made_at(&self) -> Option<SystemTime> {
        let held = std::fs::File::from(self.held.take()?);
        let made = held.metadata().and_then(|m| m.created()).ok();
        self.held.set(Some(held.into()));
        made
    }

    /// No sweep removes the entry from here on.
    pub(super) fn unswept(&mut self) {
        if let Some(r) = self.record.take() {
            let _ = std::fs::remove_file(r);
        }
    }

    /// Leaves the entry to a later put: its record stays past this process, and on a gvfs share the
    /// part too, in [`KEPT`].
    fn keep(mut self) {
        let share = |dir: &std::fs::File| super::fileio::on_gvfs(dir);
        if self.at.as_ref().is_some_and(|(dir, _)| share(dir)) {
            let mut kept = lock(&KEPT);
            kept.push(self);
        } else {
            self.record = None;
        }
    }
}

/// Removes what [`KEPT`] holds of `folder`, now that a put into it reached it.
fn clear_kept(folder: &Path) {
    let mut kept = lock(&KEPT);
    let here = kept.extract_if(.., |p| p.shown.parent() == Some(folder));
    let here: Vec<Part> = here.collect();
    drop(kept);
    for part in here {
        if part.stays() {
            part.keep();
        }
    }
}

/// Where a copy makes its top entry: a plain path, or a [`Part`] whose record names the entry once
/// it exists.
pub(crate) trait Dest {
    fn path(&self) -> &Path;
    /// The top entry now exists, open as `fd`, with the device and inode `id`.
    fn made_as(&self, _fd: BorrowedFd, _id: FileId) {}
    /// Moves `from` here when it lies in a folder of [`staging`]; false when a copy has to be made.
    fn takes(&self, _from: &Path) -> bool {
        false
    }
}

impl Dest for Path {
    fn path(&self) -> &Path {
        self
    }
}

impl Dest for PathBuf {
    fn path(&self) -> &Path {
        self
    }
}

impl Dest for Part {
    fn path(&self) -> &Path {
        &self.path
    }
    fn made_as(&self, fd: BorrowedFd, id: FileId) {
        Part::made_as(self, fd, id);
    }
    fn takes(&self, from: &Path) -> bool {
        let took = staged(from) && crate::trash::rename_free(from, &self.path).is_ok();
        if took {
            self.staged.set(Some(from.to_path_buf()));
            self.made();
        }
        took
    }
}

impl std::ops::Deref for Part {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.path
    }
}

impl AsRef<Path> for Part {
    fn as_ref(&self) -> &Path {
        &self.path
    }
}

impl Drop for Part {
    fn drop(&mut self) {
        if let Some(r) = &self.record {
            let _ = std::fs::remove_file(r);
        }
    }
}

/// Makes the empty record `record`. False when it is there: another part's, never taken over.
fn new_record(record: &Path) -> std::io::Result<bool> {
    use std::os::unix::fs::DirBuilderExt;
    if let Some(dir) = record.parent() {
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    }
    let made = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(record);
    match made {
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
        made => made.map(|_| true),
    }
}

/// The start time of `pid` in clock ticks since boot (`/proc/<pid>/stat` field 22), which tells a
/// reused pid from the one that made a part. `Err` when the process is gone or cannot be read.
fn start_of(pid: &str) -> std::io::Result<Option<u64>> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat"))?;
    // The command name may hold spaces and parentheses: fields count from its last `)`.
    let after = stat.rsplit_once(')').map_or("", |(_, rest)| rest);
    Ok(after.split_whitespace().nth(19).and_then(|s| s.parse().ok()))
}

/// This process's start time, None when `/proc` cannot tell it.
fn own_start() -> Option<u64> {
    static START: OnceLock<Option<u64>> = OnceLock::new();
    *START.get_or_init(|| start_of("self").ok().flatten())
}

/// The part name for this process. Without a start time it names no owner, and no sweep runs.
pub(crate) fn own() -> OsString {
    match own_start() {
        Some(start) => format!("{PREFIX}{}-{start}{SUFFIX}", std::process::id()).into(),
        None => ".reprise.part".into(),
    }
}

/// The pid and start time a part name (numbered too: `.reprise-1-2 (3).part`) holds.
fn owner(name: &OsStr) -> Option<(u32, u64)> {
    let stem = name.to_str()?.strip_prefix(PREFIX)?.strip_suffix(SUFFIX)?;
    let stem = stem.split_once(" (").map_or(stem, |(s, _)| s);
    let (pid, start) = stem.split_once('-')?;
    Some((pid.parse().ok()?, start.parse().ok()?))
}

pub(super) fn is_part(name: &CStr) -> bool {
    owner(OsStr::from_bytes(name.to_bytes())).is_some()
}

/// Whether the program that made a part may still be building it. A process `/proc` will not
/// show for another reason than being gone counts as alive.
fn alive(pid: u32, start: u64) -> bool {
    match start_of(&pid.to_string()) {
        Ok(now) => now.is_none_or(|now| now == start),
        Err(e) => e.kind() != std::io::ErrorKind::NotFound,
    }
}

/// Whether it removed a part a day old at `now` that this user's program left: [`sweep`] finds none
/// on a drive that got another number. On one without a journal it stays.
pub(super) fn clear_old(dir: BorrowedFd, name: &CStr, now: SystemTime) -> bool {
    const DAY: i64 = 86_400;
    let Some((pid, start)) = owner(OsStr::from_bytes(name.to_bytes())) else {
        return false;
    };
    let now = now.duration_since(SystemTime::UNIX_EPOCH);
    let now = now.map_or(0, |t| t.as_secs() as i64);
    let uid = super::fileio::euid();
    !alive(pid, start)
        && !super::put::unjournalled(&super::at::proc_path(dir))
        && super::at::stat_at(dir, name).is_ok_and(|st| {
            let file = st.st_mode & libc::S_IFMT == libc::S_IFREG;
            file && st.st_uid == uid && now - st.st_mtime.max(st.st_ctime) >= DAY
        })
        && super::unlink_at(dir, name, 0).is_ok()
}

/// Remove the parts in `dir` that a killed program left, once per folder per process. Only this
/// user's recorded parts go, through [`super::remove_built`]; records are not synced, so a power
/// loss can leave a part that stays.
pub(super) fn sweep(dir: &Path) {
    static SWEPT: Mutex<Option<HashSet<PathBuf>>> = Mutex::new(None);
    let swept = || lock(&SWEPT);
    LEFT.with_borrow_mut(|left| {
        if let Some(left) = left {
            left.retain(Part::stays);
        }
    });
    if own_start().is_none() {
        return;
    }
    // Resolved: a merge spells a folder through its descriptor, whose number another folder
    // takes later. One that will not resolve is swept without a record.
    let folder = match dir.starts_with("/proc/self/fd") {
        true => std::fs::canonicalize(dir).ok(),
        false => Some(dir.to_path_buf()),
    };
    if let Some(folder) = &folder {
        clear_kept(folder);
        if !(swept().get_or_insert_default()).insert(folder.clone()) {
            return;
        }
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let uid = super::fileio::euid();
    let here = mounted(dir);
    for entry in entries.flatten() {
        if !crate::progress::go_on() {
            if let (Some(folder), Some(all)) = (&folder, &mut *swept()) {
                all.remove(folder);
            }
            return;
        }
        #[cfg(test)]
        crate::testfs::slow::crawl(&entry.path());
        let Some((pid, start)) = owner(&entry.file_name()) else {
            continue;
        };
        let path = entry.path();
        if alive(pid, start) {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        let id = (meta.dev(), meta.ino());
        let Some(record) = record_of(pid, start, &path) else {
            continue;
        };
        let ours = match read_record(&record) {
            Some(Recorded::Made(made, mount)) if mount == here => made == id,
            Some(Recorded::Made(..) | Recorded::Making) => {
                let _ = std::fs::remove_file(&record);
                false
            }
            None => false,
        };
        if !ours || meta.uid() != uid {
            continue;
        }
        log::info!("reprisefs: removing {}, left by a copy that never finished", path.display());
        match super::remove_built(&path, Some(id)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                log::warn!("reprisefs: cannot remove {}: {e}", path.display());
            }
            _ => {
                let _ = std::fs::remove_file(&record);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisebus::testbus::until;
    use reprisebus::testsession::TestDir as _;
    use std::fs;

    #[test]
    fn a_part_name_tells_its_owner_numbered_or_not() {
        assert_eq!(owner(OsStr::new(".reprise-12-345.part")), Some((12, 345)));
        assert_eq!(owner(OsStr::new(".reprise-12-345 (2).part")), Some((12, 345)));
        assert_eq!(owner(OsStr::new(".reprise.part")), None);
        assert_eq!(owner(OsStr::new(".reprise-12.part")), None);
    }

    /// A pid no process holds.
    fn gone_pid() -> u32 {
        let mut done = std::process::Command::new("true").spawn().unwrap();
        let gone = done.id();
        done.wait().unwrap();
        gone
    }

    /// A folder part of `pid` and `start` in `dir`, holding `sub/keep.txt`.
    fn part_in(dir: &Path, pid: u32, start: u64) -> PathBuf {
        let part = dir.join(format!("{PREFIX}{pid}-{start}{SUFFIX}"));
        part.file("sub/keep.txt", "half");
        part
    }

    fn id_of(path: &Path) -> FileId {
        let m = std::fs::symlink_metadata(path).unwrap();
        (m.dev(), m.ino())
    }

    /// The record of `part` its owner on this machine would have made.
    fn record_path(part: &Path) -> PathBuf {
        let (pid, start) = owner(part.file_name().unwrap()).unwrap();
        record_of(pid, start, part).unwrap()
    }

    /// Record `part`, made whole.
    fn record(part: &Path) {
        let (dev, ino) = id_of(part);
        new_record(&record_path(part)).unwrap();
        std::fs::write(record_path(part), format!("{dev} {ino}\n")).unwrap();
    }
    /// Copy a folder into `usb`, which sweeps it.
    fn copy_into(t: &Path, usb: &Path) {
        let src = t.folder("Photos");
        src.file("a.jpg", "a");
        let landed =
            crate::ops::put_in(&src, "Photos", false, usb, crate::ops::DropOp::Copy, &[], &|_| {
                None
            });
        assert_eq!(landed.unwrap(), "Photos");
        assert_eq!(std::fs::read_to_string(usb.join("Photos/a.jpg")).unwrap(), "a");
    }

    #[test]
    fn a_folder_copy_removes_recorded_parts_left_by_a_gone_program_and_keeps_live_ones() {
        let t = tempfile::tempdir().unwrap();
        let usb = t.folder("usb");
        let mut live = std::process::Command::new("sleep").arg("60").spawn().unwrap();
        let live_start = start_of(&live.id().to_string()).unwrap().unwrap();
        let gone = gone_pid();
        let dead = part_in(&usb, gone, 1);
        let reused = usb.file(
            format!("{PREFIX}{}-{}{SUFFIX}", std::process::id(), own_start().unwrap() + 1),
            "half",
        );
        let running = part_in(&usb, live.id(), live_start);
        for part in [&dead, &reused, &running] {
            record(part);
        }
        let unmade = part_in(&usb, gone, 2);
        new_record(&record_path(&unmade)).unwrap();
        let records = [&dead, &unmade].map(|p| record_path(p));
        usb.file(".reprise.part", "no owner");

        let cancelled = std::sync::Arc::new(crate::progress::Meter::default());
        cancelled.cancel();
        crate::progress::metered(&cancelled, || sweep(&usb));
        assert!(dead.exists(), "a cancel ends the sweep");
        copy_into(t.path(), &usb);
        live.kill().unwrap();
        live.wait().unwrap();
        assert!(!dead.exists());
        assert!(
            unmade.join("sub/keep.txt").exists(),
            "an entry under a name whose record names no entry stays"
        );
        assert!(!records.iter().any(|r| r.exists()));
        assert!(!reused.exists(), "a reused pid's part is removed");
        assert!(running.exists());
        assert!(usb.join(".reprise.part").exists(), "a part with no owner is kept");
        assert!(!record_path(&usb.join(own())).exists());
        fs::remove_file(record_path(&running)).unwrap();
    }

    #[test]
    fn a_part_without_a_record_goes_by_its_name_a_day_later() {
        let t = tempfile::tempdir().expect("tempdir");
        let part = t.path().join(format!("{PREFIX}{}-7{SUFFIX}", gone_pid()));
        let own = t.path().join(own());
        for path in [&part, &own] {
            std::fs::write(path, "x").expect("write");
        }
        let dir = std::fs::File::open(t.path()).expect("open");
        let later = |hours: u64| {
            let now = SystemTime::now() + std::time::Duration::from_secs(hours * 3600);
            for path in [&part, &own] {
                let name = super::super::at::c_name(path.file_name().expect("a name"));
                clear_old(dir.as_fd(), &name.expect("no NUL"), now);
            }
            [part.exists(), own.exists()]
        };
        assert_eq!(later(23), [true, true], "another machine may write it");
        super::super::FS_TYPE.set(Some(libc::MSDOS_SUPER_MAGIC as u64));
        let without_a_journal = later(25);
        super::super::FS_TYPE.set(None);
        assert_eq!(without_a_journal, [true, true]);
        assert_eq!(later(25), [false, true], "a program that runs keeps its own");
    }

    #[test]
    fn the_sweep_keeps_a_part_not_recorded_on_this_machine_as_it_is_now() {
        let t = tempfile::tempdir().unwrap();
        let usb = t.folder("usb");
        let gone = gone_pid();
        let unrecorded = part_in(&usb, gone, 1);
        let elsewhere = part_in(&usb, gone, 2);
        let here = record_path(&elsewhere);
        let name = here.file_name().unwrap().to_str().unwrap();
        let there = here.with_file_name(name.replacen(machine().unwrap(), "elsewhere", 1));
        new_record(&there).unwrap();
        let replaced = part_in(&usb, gone, 3);
        record(&replaced);
        fs::rename(&replaced, t.path().join("was")).unwrap();
        part_in(&usb, gone, 3);

        copy_into(t.path(), &usb);
        assert!(unrecorded.join("sub/keep.txt").exists());
        assert!(elsewhere.join("sub/keep.txt").exists(), "a part another machine recorded stays");
        assert!(
            replaced.join("sub/keep.txt").exists(),
            "a folder renamed into a recorded part's name stays"
        );
        for r in [there, record_path(&replaced)] {
            fs::remove_file(r).unwrap();
        }
    }

    #[test]
    fn without_a_journal_the_sweep_takes_only_a_part_of_this_mount() {
        let t = tempfile::tempdir().unwrap();
        super::super::FS_TYPE.set(Some(libc::MSDOS_SUPER_MAGIC as u64));
        let now = mounted(t.path()).unwrap();
        let (number, boot) = now.split_once(' ').unwrap();
        let [other_mount, other_boot] = [format!("1 {boot}"), format!("{number} 1")];
        for (n, mount, goes) in
            [(1, &*now, true), (2, &other_mount, false), (3, &other_boot, false), (4, "", false)]
        {
            let usb = t.folder(format!("usb{n}"));
            let part = part_in(&usb, gone_pid(), 1);
            let ((dev, ino), record) = (id_of(&part), record_path(&part));
            new_record(&record).unwrap();
            std::fs::write(&record, format!("{dev} {ino} {mount}\n")).unwrap();
            sweep(&usb);
            assert_eq!((!part.exists(), record.exists()), (goes, false), "{mount}");
        }
        super::super::FS_TYPE.set(None);
    }

    #[test]
    fn the_part_sweep_does_not_follow_a_folder_swapped_for_a_link() {
        let t = tempfile::tempdir().unwrap();
        let outside = t.folder("outside");
        outside.file("keep.txt", "mine");
        let usb = t.folder("usb");
        let dead = part_in(&usb, gone_pid(), 1);
        record(&dead);
        let (sub, moved) = (dead.join("sub"), usb.join("moved"));
        let swapped = std::rc::Rc::new(Cell::new(false));
        let (to, mv, sw) = (outside.clone(), moved.clone(), swapped.clone());
        super::super::erase::LISTED.set(Some(Box::new(move |name| {
            if name == "sub" {
                fs::rename(&sub, &mv).unwrap();
                std::os::unix::fs::symlink(&to, &sub).unwrap();
                sw.set(true);
            }
        })));
        copy_into(t.path(), &usb);
        super::super::erase::LISTED.set(None);
        let _ = fs::remove_file(record_path(&dead));
        assert!(swapped.get(), "the sweep walks the part by descriptor");
        assert_eq!(fs::read_to_string(outside.join("keep.txt")).unwrap(), "mine");
        assert!(
            moved.is_dir() && !moved.join("keep.txt").exists(),
            "the walk empties the folder it opened, wherever it went"
        );
    }

    #[test]
    fn a_part_is_recorded_as_soon_as_its_top_entry_exists() {
        let t = tempfile::tempdir().unwrap();
        let part = Part::making(t.path().join(own())).unwrap();
        let record = part.record.clone().unwrap();
        let recorded = std::cell::RefCell::new(None);
        let src = t.file("a.txt", "a");
        crate::ops::copy_read(&src, crate::ops::Top::Follow, &Recording(&part, &recorded)).unwrap();
        assert_eq!(
            *recorded.borrow(),
            Some(Recorded::Made(id_of(&part), None)),
            "the record names the file before its data is copied"
        );
        drop(part);
        assert!(!record.exists());
    }

    #[test]
    fn a_part_passes_over_the_name_of_another_one_and_is_recorded_itself() {
        let t = tempfile::tempdir().unwrap();
        let make = || {
            let make = |p: &Part| std::fs::File::create_new(p).map(drop);
            super::super::put::make_part(t.path(), make).unwrap()
        };
        let recorded = |part: &Part| read_record(&record_path(part));
        let first = make();
        let beside = make();
        std::fs::rename(&first, t.path().join("landed.txt")).unwrap();
        let after = make();
        assert_eq!(first.file_name(), Some(&*own()));
        for part in [&beside, &after] {
            assert_ne!(part.file_name(), first.file_name());
            assert_eq!(recorded(part), Some(Recorded::Made(id_of(part), None)));
        }
        drop(first);
        assert_eq!(make().file_name(), Some(&*own()), "the name is free again");
    }

    /// A [`Part`] that reads its record back once the top entry is made.
    struct Recording<'a>(&'a Part, &'a std::cell::RefCell<Option<Recorded>>);

    impl Dest for Recording<'_> {
        fn path(&self) -> &Path {
            self.0
        }
        fn made_as(&self, fd: BorrowedFd, id: FileId) {
            self.0.made_as(fd, id);
            *self.1.borrow_mut() = read_record(self.0.record.as_ref().unwrap());
        }
    }

    #[test]
    fn a_part_has_one_record_however_its_folder_is_spelled() {
        let t = tempfile::tempdir().unwrap();
        let real = t.folder("Desktop");
        std::os::unix::fs::symlink(&real, t.path().join("link")).unwrap();
        let name = ".reprise-1-2.part";
        let spellings =
            [real.join(name), t.path().join("link").join(name), real.join("../Desktop").join(name)];
        let records = spellings.map(|p| record_of(1, 2, &p).unwrap());
        assert!(records.iter().all(|r| *r == records[0]), "{records:?}");
    }

    #[test]
    fn a_failed_part_keeps_its_record_only_while_its_entry_stays() {
        let t = tempfile::tempdir().unwrap();
        let part_in = |dir: &str| {
            fs::create_dir(t.path().join(dir)).unwrap();
            Part::making(t.path().join(dir).join(own())).unwrap()
        };
        let stays = part_in("stays");
        fs::create_dir(&*stays).unwrap();
        stays.made();
        let (kept, path) = (stays.record.clone().unwrap(), stays.to_path_buf());
        super::super::LOST.set(true);
        stays.give_up();
        super::super::LOST.set(false);
        assert!(path.exists() && kept.exists());
        fs::remove_file(&kept).unwrap();

        let made = part_in("made");
        fs::create_dir(&*made).unwrap();
        made.made();
        let (dropped, path) = (made.record.clone().unwrap(), made.to_path_buf());
        made.give_up();
        assert!(!path.exists() && !dropped.exists());

        let gone = part_in("gone");
        fs::create_dir(&*gone).unwrap();
        gone.made();
        fs::remove_dir(&*gone).unwrap();
        let dropped = gone.record.clone().unwrap();
        gone.give_up();
        assert!(!dropped.exists());

        let unmade = part_in("unmade");
        let dropped = unmade.record.clone().unwrap();
        unmade.give_up();
        assert!(!dropped.exists());
    }

    #[test]
    fn a_part_whose_making_failed_after_its_entry_was_there_is_removed_or_named() {
        use std::io::ErrorKind;
        let t = tempfile::tempdir().unwrap();
        let path = t.path().join(own());
        let half_made = |e: ErrorKind| {
            let part = Part::making(path.clone()).unwrap();
            std::fs::write(&path, "").unwrap();
            part.unmade(&e.into());
        };
        half_made(ErrorKind::NotConnected);
        assert!(!path.exists());
        half_made(ErrorKind::AlreadyExists);
        assert!(path.exists(), "another's entry stays");

        collect_left();
        super::super::LOST.set(true);
        half_made(ErrorKind::NotConnected);
        assert!(Part::making(path.clone()).is_none(), "the name is in use");
        assert_eq!(settle_left(&AtomicBool::new(false)), [path.as_path()], "named once");
        std::fs::remove_file(record_path(&path)).unwrap();
        collect_left();
        half_made(ErrorKind::NotConnected);
        super::super::LOST.set(false);
        assert!(settle_left(&AtomicBool::new(false)).is_empty(), "the drive is back");
        assert!(!path.exists());
    }

    #[test]
    fn a_part_numbered_anew_is_named_unless_its_handle_was_kept() {
        let t = tempfile::tempdir().unwrap();
        for held in [false, true] {
            let path = t.file(format!("{held}.part"), "half");
            let part = Part::making(path.clone()).unwrap();
            let file = std::fs::File::open(&path).unwrap();
            match held {
                true => {
                    let m = file.metadata().unwrap();
                    part.made_as(file.as_fd(), (m.dev(), m.ino()));
                }
                false => part.made(),
            }
            let anew = t.file("anew", "half");
            std::fs::rename(&anew, &path).unwrap();
            collect_left();
            part.give_up();
            let named = if held { vec![] } else { vec![path] };
            assert_eq!(settle_left(&AtomicBool::new(false)), named);
        }
    }

    #[test]
    fn a_part_on_a_drive_put_back_in_goes_by_its_path_but_no_folder_and_no_file_of_its_name() {
        if !reprisebus::testsession::alone_with_mounts() {
            return;
        }
        use crate::testfs::{PLUG_IN as back_in, sh as run};
        let stick = crate::testfs::stick();
        let path = stick.join(own());
        run("umount /run/media/u/STICK");
        let without_it = "mount -t tmpfs none /run/media/u/STICK";
        let theirs = path.join("theirs");
        let (journal, fat) = (None, Some(libc::MSDOS_SUPER_MAGIC as u64));
        for (folder, fs_type, then, named, stays) in [
            (false, journal, back_in.into(), false, None),
            (false, fat, back_in.into(), true, Some(&path)),
            (false, journal, "true".into(), true, None),
            (false, journal, without_it.into(), false, None),
            (
                false,
                journal,
                format!("{without_it}; echo mine >{}", path.display()),
                false,
                Some(&path),
            ),
            (
                true,
                journal,
                format!("{back_in}; echo mine >{}", theirs.display()),
                true,
                Some(&theirs),
            ),
        ] {
            super::super::FS_TYPE.set(fs_type);
            run(&format!("rm -rf /run/stick/.reprise*; {back_in}"));
            let _ = fs::remove_dir_all(records().unwrap());
            let part = Part::making(path.clone()).unwrap();
            match folder {
                true => fs::create_dir(&path).unwrap(),
                false => fs::write(&path, "half").unwrap(),
            }
            let made = fs::File::open(&path).unwrap();
            let m = made.metadata().unwrap();
            part.made_as(made.as_fd(), (m.dev(), m.ino()));
            // The old mount takes no removal, as one whose stick is out. FAT says that it does.
            match fs_type {
                Some(_) => crate::places::PULLED.set(Some(stick.clone())),
                None => run("mount -o remount,bind,ro /run/media/u/STICK"),
            }
            collect_left();
            part.give_up();
            crate::places::PULLED.set(None);
            let made = m.created().unwrap();
            until("a later file is told apart", || made.elapsed().unwrap() > 2 * SAME_TIME);
            run(&format!("umount -l /run/media/u/STICK; {then}"));
            let left = settle_left(&AtomicBool::new(false));
            let there = [&theirs, &path].into_iter().find(|p| p.exists());
            assert_eq!((!left.is_empty(), there), (named, stays), "{then}");
            if then != "true" {
                run("umount /run/media/u/STICK");
            }
        }
    }

    #[test]
    fn a_merge_names_no_part_it_made_once_its_drive_was_out() {
        if !reprisebus::testsession::alone_with_mounts() {
            return;
        }
        let folder = crate::testfs::stick().folder("merged");
        let held = fs::File::open(&folder).unwrap();
        let dir = super::super::at::proc_path(held.as_fd());
        let make = |name: &str| {
            let part = Part::making(dir.join(name)).unwrap();
            dir.file(name, "half");
            part.made();
            part
        };
        super::super::at::NAMELESS.set(Some(libc::ENOENT));
        assert!(mounted(&dir).is_some(), "ntfs-3g");
        super::super::at::NAMELESS.set(None);
        super::super::FS_TYPE.set(Some(libc::MSDOS_SUPER_MAGIC as u64));
        super::super::uses(&dir);
        collect_left();
        let cut = make("cut.part");
        crate::testfs::sh("umount -l /run/media/u/STICK");
        assert_eq!(super::super::unplugged(&dir).as_deref(), Some("STICK"));
        cut.give_up();
        make("later.part").give_up();
        assert_eq!(settle_left(&AtomicBool::new(false)), [folder.join("cut.part")]);
        super::super::FS_TYPE.set(None);
    }

    #[test]
    fn a_cancelled_put_names_the_parts_it_left_without_trying_them_again() {
        let t = tempfile::tempdir().unwrap();
        let paths: Vec<PathBuf> = (0..3).map(|n| t.path().join(format!("{n}.part"))).collect();
        collect_left();
        super::super::LOST.set(true);
        for path in &paths {
            let part = Part::making(path.clone()).unwrap();
            std::fs::write(path, "half").unwrap();
            part.made();
            part.give_up();
        }
        super::super::LOST.set(false);
        let meter = crate::progress::Meter::default();
        meter.cancel();
        assert_eq!(settle_left(&meter.cancel), paths);
        assert!(paths.iter().all(|p| p.exists()));
    }

    #[test]
    fn parts_left_on_a_lost_drive_share_their_folders_descriptor() {
        let t = tempfile::tempdir().unwrap();
        collect_left();
        super::super::LOST.set(true);
        for n in 0..200 {
            let part = Part::making(t.path().join(format!("{n}{SUFFIX}"))).unwrap();
            let made = std::fs::File::create(&*part).unwrap();
            let m = made.metadata().unwrap();
            part.made_as(made.as_fd(), (m.dev(), m.ino()));
            part.give_up();
        }
        let open = crate::ops::cut::open_below(t.path());
        super::super::LOST.set(false);
        assert!(settle_left(&AtomicBool::new(false)).is_empty());
        assert!(open < 200, "{open} descriptors for 200 parts");
    }

    #[test]
    fn the_next_put_into_a_share_removes_what_the_last_one_left_there() {
        let t = tempfile::tempdir().unwrap();
        let (share, other) = (t.path().join("share"), t.path().join("other"));
        let left = [&share, &other].map(|dir| {
            std::fs::create_dir(dir).unwrap();
            let part = Part::making(dir.join(own())).unwrap();
            std::fs::write(&*part, "half").unwrap();
            part.made();
            let path = part.to_path_buf();
            KEPT.lock().unwrap().push(part);
            path
        });
        copy_into(t.path(), &share);
        assert!(!left[0].exists(), "the folder copied into is cleared");
        assert!(left[1].exists(), "no other folder is touched");
        clear_kept(&other);
        assert!(!left[1].exists());
    }

    #[test]
    fn the_sweep_removes_folders_of_a_part_its_owner_cannot_enter_or_write() {
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().unwrap();
        let usb = t.folder("usb");
        let dead = part_in(&usb, gone_pid(), 1);
        dead.file("sub/closed/b.txt", "half");
        fs::set_permissions(dead.join("sub/closed"), fs::Permissions::from_mode(0o000)).unwrap();
        fs::set_permissions(dead.join("sub"), fs::Permissions::from_mode(0o500)).unwrap();
        record(&dead);

        copy_into(t.path(), &usb);
        assert!(fs::symlink_metadata(&dead).is_err());
    }
}
