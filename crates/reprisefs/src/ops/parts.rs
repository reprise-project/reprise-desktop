//! The hidden name a copy is built under, `.reprise-<pid>-<start>.part`, and the sweep of parts
//! whose program is gone.
//!
//! A part is recorded in [`records`] from before it is made until it lands or goes: a file named
//! `<machine>-<pid>-<start>-<hash of its folder's device and inode and its name>` that holds its
//! device and inode, and on a drive without a journal its mount, from the moment the top entry
//! exists, before it is filled. A sweep removes only a part recorded on this machine, as the entry
//! and under the mount it is now: any other stays, its record goes, as does one still empty. Only a
//! folder's nightly copy goes by the name alone, a day later ([`clear_old`]).
//! A file that was replaced and waits under a part's name has a note beside them ([`Outgoing`]),
//! as has each job that builds on a drive without a journal, which a pull leaves suspect as a whole
//! ([`Noted`]).

use super::mounts::{Drive, mounted, out_since};
use crate::undo::FileId;
use reprisebus::mutex::lock;
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::ffi::{CStr, CString, OsStr, OsString};
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime};

const PREFIX: &str = ".reprise-";
const SUFFIX: &str = ".part";
/// Ends the name of an [`Outgoing`] note, which is else that of its part's record.
const OLD: &str = "old";
/// Ends the name of a [`Noted`] note.
const JOB: &str = "job";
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
    named_by(pid, start, &[key.as_bytes(), path.file_name()?.as_bytes()].concat())
}

/// The name in [`records`] of what `(pid, start)` tells by `key`.
fn named_by(pid: u32, start: u64, key: &[u8]) -> Option<PathBuf> {
    // FNV-1a, which a later build hashes the same.
    let hash = key
        .iter()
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
    /// The drives without a journal that this thread's job builds on, one entry for each mount.
    static BUILDS: RefCell<Vec<Noted>> = const { RefCell::new(Vec::new()) };
}

/// The parts on gvfs shares that ended puts left, for the next put into their folder ([`sweep`]): a
/// new connection numbers files anew, so no record finds them once this process lets go of them.
static KEPT: Mutex<Vec<Part>> = Mutex::new(Vec::new());

/// A drive without a journal, looked at while it is in.
struct Unjournalled {
    /// Where it is mounted.
    at: PathBuf,
    mount: String,
    /// Empty for a drive without a UUID.
    id: String,
    /// Of the folder looked at: a flush through it fails with each error met since it was opened.
    dir: std::fs::File,
}

impl Unjournalled {
    /// None on a drive with a journal.
    fn of(dir: &Path) -> Option<io::Result<Unjournalled>> {
        let mount = mounted(dir)?;
        Some(crate::jobs::open_for_flush(dir).and_then(|dir| {
            let Drive { at, id } = Drive::holding(&dir)?;
            #[cfg(test)]
            let id = crate::testfs::own_drive(&dir, id);
            Ok(Unjournalled { at, mount, id, dir })
        }))
    }

    /// The notes about this drive, each with its mount and whether its program still runs.
    fn notes(&self) -> io::Result<Vec<(PathBuf, bool, bool)>> {
        let notes = match records().map(std::fs::read_dir) {
            Some(Err(e)) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            notes => notes.into_iter().flatten().flatten().collect::<io::Result<Vec<_>>>()?,
        };
        let read = |note: PathBuf| {
            let says = std::fs::read_link(&note).ok()?;
            let mut says = says.to_str()?.splitn(3, '/');
            let (by, mount) = (numbers(says.next()?), says.next()?);
            let runs = by.is_some_and(|(pid, start)| alive(pid, start));
            (says.next()? == self.id).then_some((note, mount == self.mount, runs))
        };
        let notes = notes.into_iter().map(|note| note.path());
        Ok(notes.filter(|n| n.extension().is_some_and(|e| e == JOB)).filter_map(read).collect())
    }

    /// Removes `notes` when the drive holds all that was written, as `flushed` or a flush says, and
    /// was in all along. Else it stays suspect.
    fn settle(&self, notes: &[PathBuf], flushed: bool) -> bool {
        // A flush of a drive that an error made read-only writes nothing and tells nothing.
        let whole = (flushed
            || crate::progress::flushing(|| crate::progress::sync_fs(&self.dir)).is_ok())
            && !out_since(&self.at, Some(&self.mount))
            && !crate::props::Mount::of(&self.at).read_only;
        match whole {
            true => notes.iter().for_each(|note| drop(std::fs::remove_file(note))),
            false => self.distrust(notes),
        }
        whole
    }

    /// Leaves a note that no flush takes away, in place of `notes`.
    fn distrust(&self, notes: &[PathBuf]) {
        let note = named_by(0, 0, self.id.as_bytes()).map(|note| note.with_extension(JOB));
        match write_note(note, format!("-/-/{}", self.id)) {
            Err(e) if e.kind() != io::ErrorKind::AlreadyExists => {
                log::warn!("reprisefs: cannot note an unfinished copy: {e}");
            }
            _ => notes.iter().for_each(|note| drop(std::fs::remove_file(note))),
        }
    }
}

fn write_note(note: Option<PathBuf>, says: String) -> io::Result<PathBuf> {
    let note = note.ok_or_else(no_records)?;
    make_records()?;
    // A link has its text from the moment it is there, unlike a file.
    std::os::unix::fs::symlink(says, &note)?;
    Ok(note)
}

/// The note `<pid>-<start>/<mount>/<drive>` of a job, there from before its first item on a drive
/// without a journal until a flush under that mount works. One that stays makes the drive suspect.
pub(super) struct Noted {
    drive: Unjournalled,
    note: PathBuf,
    /// The [`crate::progress::failed_flushes`] of before the job.
    failed: usize,
}

impl Noted {
    /// None on a drive with a journal, and on a read-only one, where the job makes nothing.
    pub(super) fn on(dir: &Path) -> Option<Noted> {
        static JOBS: AtomicU64 = AtomicU64::new(0);
        if mounted(dir).is_none() || crate::props::Mount::of(dir).read_only {
            return None;
        }
        let noted = Unjournalled::of(dir)?.and_then(|drive| {
            let job = JOBS.fetch_add(1, Ordering::Relaxed).to_ne_bytes();
            let (pid, start) = (std::process::id(), own_start().unwrap_or(0));
            let note = named_by(pid, start, &job).map(|note| note.with_extension(JOB));
            // A full disk takes it: ext4 keeps a link of up to 59 bytes in its inode.
            let note = write_note(note, format!("{pid}-{start}/{}/{}", drive.mount, drive.id))?;
            Ok(Noted { drive, note, failed: crate::progress::failed_flushes() })
        });
        noted.inspect_err(|e| log::warn!("reprisefs: cannot note a copy: {e}")).ok()
    }

    fn failed(&self) -> bool {
        crate::progress::failed_since(self.failed, &self.drive.dir)
    }

    /// The job is over. `flushed` tells that its own flushes wrote all it did.
    pub(super) fn end(self, flushed: bool) {
        match self.failed() {
            true => self.drive.distrust(&[self.note]),
            false => _ = self.drive.settle(&[self.note], flushed),
        }
    }
}

/// This thread's job is about to build an item in the folder `dir`; [`end_builds`] comes after it.
pub(crate) fn builds_in(dir: &Path) {
    let Some(mount) = mounted(dir) else { return };
    BUILDS.with_borrow_mut(|builds| {
        if builds.iter().all(|on| on.drive.mount != mount) {
            builds.extend(Noted::on(dir));
        }
    });
}

/// This thread's job is over, also one that was cancelled: waits for the drives it built on.
pub(crate) fn end_builds() {
    crate::progress::join_flush();
    BUILDS.take().into_iter().for_each(|on| on.end(false));
}

/// Tests: the note of a job on the drive of `dir` whose program was killed.
#[cfg(test)]
pub(crate) fn killed_job(dir: &Path) -> PathBuf {
    let Noted { drive, note, .. } = Noted::on(dir).expect("a drive without a journal");
    std::fs::remove_file(&note).unwrap();
    std::os::unix::fs::symlink(format!("{}-1/{}/{}", u32::MAX, drive.mount, drive.id), &note)
        .unwrap();
    note
}

/// Whether the part at `path` is there under the mount `here` ([`mounted`]) and was made under
/// another. Without a record it was, as the sweep drops an old one and another computer has none.
fn cut_off(path: &Path, here: &str) -> bool {
    let Some((pid, start)) = path.file_name().and_then(owner) else {
        return false;
    };
    // Read before the look at the part, which takes its record along when it lands.
    let made_here = match record_of(pid, start, path).and_then(|r| read_record(&r)) {
        Some(Recorded::Made(_, mount)) => mount.as_deref() == Some(here),
        Some(Recorded::Making) => true,
        None => false,
    };
    !made_here
        && path.parent().and_then(mounted).as_deref() == Some(here)
        && std::fs::symlink_metadata(path).is_ok()
}

/// The name of the drive of `dir` while it is suspect: what was written since a job there did not
/// end can share its space, and goes with it.
pub(crate) fn cut_off_on(dir: &Path) -> Option<String> {
    let suspect = Unjournalled::of(dir)?.and_then(|drive| {
        // This job's own items are lost too once a flush failed, whatever the next one says.
        crate::progress::join_flush();
        BUILDS.with_borrow(|builds| {
            builds.iter().filter(|on| on.failed()).for_each(|on| on.drive.distrust(&[]));
        });
        let notes = drive.notes()?;
        let over: Vec<_> = notes.iter().filter(|(_, _, runs)| !runs).map(|n| n.0.clone()).collect();
        // Nothing was pulled since a job of this mount, so a flush makes up for the one it missed.
        Ok(notes.iter().any(|(_, here, _)| !here)
            || !over.is_empty() && !drive.settle(&over, false))
    });
    if !suspect.unwrap_or(true) {
        return None;
    }
    note_left(dir);
    Some(drive_of(dir))
}

/// Runs `erase` on `path`, whose question told of [`drives_cut_off`]. Its Yes says that the drive
/// was in all along, so once an unfinished copy went, no earlier job leaves it suspect.
pub(crate) fn erase_warned<T>(path: &Path, erase: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
    let drive = path.parent().filter(|_| holds_cut_off(path)).and_then(Unjournalled::of);
    let erased = erase()?;
    if let Some(Ok(drive)) = drive {
        let notes = drive.notes().unwrap_or_default().into_iter();
        notes
            .filter(|(_, here, runs)| !(*here && *runs))
            .for_each(|n| _ = std::fs::remove_file(n.0));
    }
    Ok(erased)
}

/// The name of the drive that holds `path`.
fn drive_of(path: &Path) -> String {
    let at = super::mounts::file_system_of(path).map_or(path.to_path_buf(), |(_, at)| at);
    crate::trash::drive_name(&at)
}

/// Whether `path` is, or lies in, a half item that can be [`cut_off`], also one of a zip.
pub(crate) fn may_be_cut_off(path: &Path) -> bool {
    path.iter().any(half) && super::put::unjournalled(path)
}

/// Whether [`may_be_cut_off`] holds for `path` or for anything in it; true for a look cut short.
pub(crate) fn holds_cut_off(path: &Path) -> bool {
    let mut found = path.iter().any(half);
    let mut folders = Vec::from_iter(crate::props::is_real_dir(path).then(|| path.to_path_buf()));
    // Last, as a server is asked for each `statfs`.
    if !found && folders.is_empty() || !super::put::unjournalled(path) {
        return false;
    }
    while let Some(dir) = folders.pop().filter(|_| !found) {
        found = !crate::progress::go_on();
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            found |= half(&entry.file_name());
            folders.extend(entry.file_type().is_ok_and(|t| t.is_dir()).then(|| entry.path()));
        }
    }
    found
}

/// The names of the drives of those of `paths` that [`holds_cut_off`] is true of.
pub(crate) fn drives_cut_off(paths: &[PathBuf]) -> BTreeSet<String> {
    paths.iter().filter(|path| holds_cut_off(path)).map(|path| drive_of(path)).collect()
}

/// Refuses to erase what [`holds_cut_off`], as only a Delete that warned first may: the space it
/// names can hold what was written since.
pub(crate) fn refuse_cut_off(path: &Path) -> io::Result<()> {
    match holds_cut_off(path) {
        true => Err(cut_off_stays()),
        false => Ok(()),
    }
}

/// Why a copy leaves out the entry `name` of `dir`: once back on the formatted drive, it would be
/// taken for one cut off there.
pub(super) fn left_out(name: &OsStr, dir: &Path) -> Option<super::Why> {
    (half(name) && super::put::unjournalled(dir))
        .then(|| super::Why::Failed(cut_off_stays().to_string()))
}

pub(crate) fn cut_off_stays() -> io::Error {
    io::Error::other(reprisekit::tr!("cut-off-stays"))
}

/// Whether `name` is one that a put, an Extract Here, a zip or a save is built under.
fn half(name: &OsStr) -> bool {
    use crate::{compress, extract::STAGING, zipwrite};
    owner(name).is_some()
        || name.to_str().is_some_and(|name| {
            let built = [compress::TEMP_SUFFIX, zipwrite::TEMP_SUFFIX, super::fileio::TEMP_SUFFIX];
            name.starts_with('.') && name.ends_with(STAGING)
                || built.iter().any(|suffix| super::fileio::temp_of(name, suffix).is_some())
        })
}

/// Has [`settle_left`] name the part `path`, from before its drive was unplugged.
fn name_left(path: PathBuf) {
    LEFT.with_borrow_mut(|left| {
        if let Some(left) = left
            && left.iter().all(|part| part.shown != path)
        {
            left.push(Part::unplugged(path));
        }
    });
}

/// This thread, a put's, keeps the parts it gives up and cannot remove until [`settle_left`].
pub(crate) fn collect_left() {
    LEFT.set(Some(Vec::new()));
}

/// Has [`settle_left`] name the parts in `dir` from before its drive was unplugged. The disk can
/// still have the old name of one renamed just before.
pub(crate) fn note_left(dir: &Path) {
    let Some((here, dir)) = mounted(dir).zip(std::fs::canonicalize(dir).ok()) else { return };
    let paths = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path());
    paths.filter(|path| cut_off(path, &here)).for_each(name_left);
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
        let real = super::at::led_to(folder);
        let mount = mounted(folder);
        // Nothing made on a drive that is out gets to it, and `real` may lead nowhere.
        let out = mount.is_some() && out_since(&real, mount.as_deref());
        Part {
            shown: real.join(path.file_name().unwrap_or_default()),
            path,
            at: at.filter(|_| !out),
            id: Cell::new(None),
            held: Cell::new(None),
            record,
            mount: mount.filter(|_| !out),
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
    /// [`Dest::path`] as the host names it.
    fn shown(&self) -> &Path {
        self.path()
    }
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
    fn shown(&self) -> &Path {
        &self.shown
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

fn no_records() -> io::Error {
    io::Error::other("there is no state folder")
}

/// Makes the folder [`records`].
fn make_records() -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    let dir = records().ok_or_else(no_records)?;
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)
}

/// Makes the empty record `record`. False when it is there: another part's, never taken over.
fn new_record(record: &Path) -> std::io::Result<bool> {
    make_records()?;
    let made = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(record);
    match made {
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
        made => made.map(|_| true),
    }
}

/// The note of a replaced file that waits at the part name `at`, as another took its own. If it
/// still waits when this is dropped, or its program was killed, it is [`finish_replaced`]'s.
pub(super) struct Outgoing {
    note: PathBuf,
    /// The inode number of its folder. That of the drive can be another after a restart.
    within: u64,
    ino: u64,
    /// False when its question said that it is gone for good.
    bin: bool,
    /// The [`mounted`] of its folder.
    mount: Option<String>,
    at: PathBuf,
    /// Where the bin puts it back, in the folder of `at`.
    from: PathBuf,
}

/// The name of `note` once `(pid, start)` has it. The hash, which tells it from others, stays.
fn passed_to(note: &Path, pid: u32, start: u64) -> Option<PathBuf> {
    let (_, hash) = note.file_name()?.to_str()?.rsplit_once('-')?;
    Some(note.with_file_name(format!("{}-{pid}-{start}-{hash}", machine()?)))
}

/// The inode number of the folder `dir`.
fn number_of(dir: &Path) -> Option<u64> {
    std::fs::metadata(dir).ok().map(|m| m.ino())
}

impl Outgoing {
    /// Notes that file `ino`, known as `from`, goes to the `bin` or for good once it has the name
    /// of `part`. None where that cannot be noted.
    pub(super) fn note(part: &Part, ino: u64, from: &Path, bin: bool) -> Option<Outgoing> {
        let (at, mount, from) = (&part.path, &part.mount, std::path::absolute(from).ok()?);
        let within = number_of(at.parent()?)?;
        let on = mount.as_deref().unwrap_or("-");
        let mut says = OsString::from(format!("{within}/{ino}/{bin}/{on}/"));
        says.extend([at.file_name()?, from.as_os_str()]);
        let note = named_by(std::process::id(), own_start()?, says.as_bytes())?.with_extension(OLD);
        // A link is on the disk with its text no later than the swap after it, unlike a file.
        if let Err(e) = std::os::unix::fs::symlink(says, &note) {
            log::warn!("reprisefs: cannot record {}: {e}", note.display());
            return None;
        }
        #[cfg(test)]
        crate::testfs::dead::at("noted", at);
        Some(Outgoing { note, within, ino, bin, mount: mount.clone(), at: at.clone(), from })
    }

    /// Takes over `note` when its program is gone and its file is on a drive of this computer, or
    /// in `folder`: `named` by its path, else by the numbers alone, as after a new name.
    fn take(note: &Path, folder: Option<&Path>, named: bool) -> Option<Outgoing> {
        let says = std::fs::read_link(note).ok()?;
        let mut says = says.iter();
        let mut number = || says.next()?.to_str()?.parse().ok();
        let (within, ino) = (number()?, number()?);
        // A damaged word erases nothing.
        let bin = says.next()? != "false";
        let mount = says.next()?.to_str().filter(|m| *m != "-").map(str::to_string);
        let (part, from) = (says.next()?, Path::new("/").join(says.as_path()));
        let mut by = note.file_stem()?.to_str()?.rsplitn(4, '-').skip(1);
        let (start, pid) = (by.next()?.parse().ok()?, by.next()?.parse().ok()?);
        let was = from.parent()?;
        let at = folder.unwrap_or(was).join(part);
        // The drive of another folder may not answer, so its path is only compared.
        let asked = match folder {
            None => !named && on_own_drive(&from),
            Some(dir) if number_of(dir) != Some(within) || (was == dir) != named => false,
            Some(_) => named || std::fs::symlink_metadata(&at).is_ok_and(|m| m.ino() == ino),
        };
        if !asked || by.next() != machine() || alive(pid, start) {
            return None;
        }
        // Whoever renames it first goes on. Where `rename_free` links and unlinks, two could.
        let own = passed_to(note, std::process::id(), own_start()?)?;
        std::fs::rename(note, &own).ok()?;
        let from = at.with_file_name(from.file_name()?);
        Some(Outgoing { note: own, within, ino, bin, mount, at, from })
    }

    /// Whether the folder of `at` has the number it had.
    fn fits(&self) -> bool {
        self.at.parent().and_then(number_of) == Some(self.within)
    }

    /// The file while it waits, an error while its drive is away. Without a journal it waits only
    /// until that drive goes.
    fn waits(&self) -> io::Result<Option<FileId>> {
        let now = match std::fs::symlink_metadata(&self.at) {
            Err(e) if e.kind() == io::ErrorKind::NotFound && self.fits() => return Ok(None),
            now => now?,
        };
        let same = (now.ino(), now.uid()) == (self.ino, super::fileio::euid())
            && self.at.parent().and_then(mounted) == self.mount;
        Ok(same.then(|| (now.dev(), now.ino())))
    }

    /// Sends the file where its question said.
    fn finish(&self) -> io::Result<()> {
        // Open before the look at its mount, so that it is on that one.
        let (dir, name) = super::erase::parent_and_name(&self.at)?;
        let id = self.waits()?.ok_or_else(|| io::Error::other("it does not wait there"))?;
        // Then this is a second link to it, from before another took its name.
        let twice = std::fs::symlink_metadata(&self.from).is_ok_and(|m| (m.dev(), m.ino()) == id);
        if self.bin && !twice {
            let bins = crate::trash::Bins::system().ok_or_else(crate::trash::no_trash)?;
            return bins.trash_as((dir.as_fd(), &name), &self.from, id).map(drop);
        }
        if !twice && !self.fits() {
            return Err(io::Error::other("its folder is another one"));
        }
        match super::cut::clear(dir.as_fd(), &name, Some(id)) {
            super::cut::Cleared::Stays(e) => Err(e),
            _ => Ok(()),
        }
    }
}

impl Drop for Outgoing {
    fn drop(&mut self) {
        #[cfg(test)]
        crate::testfs::dead::at("ended", &self.from);
        let _ = match (self.waits(), passed_to(&self.note, 0, 0)) {
            // No process has the number 0, so that this one can take it again too.
            (Ok(Some(_)) | Err(_), Some(free)) => crate::trash::rename_free(&self.note, &free),
            _ => std::fs::remove_file(&self.note),
        };
    }
}

/// Whether `path` lies on no share and no automount point, by the mount table alone.
fn on_own_drive(path: &Path) -> bool {
    let table = crate::places::mount_table(&crate::trash::read_mount_table());
    let on = table.iter().filter(|(at, ..)| path.starts_with(at));
    let on = on.max_by_key(|(at, ..)| at.components().count());
    on.is_none_or(|(_, device, fs)| !crate::places::unlisted_mount(device, fs))
}

/// Ends what programs that are gone left waiting ([`Outgoing`]) in `folder`, or on all drives of
/// this computer.
pub(crate) fn finish_replaced(folder: Option<&Path>) {
    let notes = records().and_then(|dir| std::fs::read_dir(dir).ok());
    let notes = notes.into_iter().flatten().flatten().map(|note| note.path());
    let notes: Vec<_> = notes.filter(|n| n.extension().is_some_and(|e| e == OLD)).collect();
    // Another drive can have the same numbers, so what has the path of `folder` ends first.
    for named in [true, false] {
        for note in &notes {
            let Some(left) = Outgoing::take(note, folder, named) else { continue };
            if let Err(e) = left.finish() {
                let (at, from) = (left.at.display(), left.from.display());
                log::warn!("reprisefs: {at}, which was replaced at {from}, is left alone: {e}");
            }
        }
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

static START: OnceLock<Option<u64>> = OnceLock::new();

/// This process's start time, None when `/proc` cannot tell it.
fn own_start() -> Option<u64> {
    *START.get_or_init(|| start_of("self").ok().flatten())
}

/// The part name for this process. Without a start time it names no owner, and no sweep runs.
pub(crate) fn own() -> OsString {
    match own_start() {
        Some(start) => format!("{PREFIX}{}-{start}{SUFFIX}", std::process::id()).into(),
        None => ".reprise.part".into(),
    }
}

/// The pid and start time a part name holds, one numbered here (`.reprise-1-2 (3).part`) or by a
/// bin (`.reprise-1-2.3.part`) too.
fn owner(name: &OsStr) -> Option<(u32, u64)> {
    let stem = name.to_str()?.strip_prefix(PREFIX)?.strip_suffix(SUFFIX)?;
    numbers(stem.split([' ', '.']).next()?)
}

/// The pid and start time in `<pid>-<start>`.
fn numbers(by: &str) -> Option<(u32, u64)> {
    let (pid, start) = by.split_once('-')?;
    Some((pid.parse().ok()?, start.parse().ok()?))
}

pub(super) fn is_part(name: &CStr) -> bool {
    owner(OsStr::from_bytes(name.to_bytes())).is_some()
}

/// Whether `name` is that of a part whose program still runs: a file that is being written, not one
/// that a crash left.
pub fn is_written_now(name: &str) -> bool {
    owner(OsStr::new(name)).is_some_and(|(pid, start)| alive(pid, start))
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

/// Removes this user's recorded parts in `dir` that a killed program left, once per folder, mount
/// and process. Records are not synced: after a power loss a part can stay.
pub(super) fn sweep(dir: &Path) {
    static SWEPT: Mutex<BTreeSet<(PathBuf, Option<u64>)>> = Mutex::new(BTreeSet::new());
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
    let seen = folder.clone().map(|folder| (folder, super::fileio::unique_mount_id(dir)));
    if let Some(folder) = &folder {
        // At every put: this program can have swept the folder before another was killed.
        finish_replaced(Some(folder));
        clear_kept(folder);
    }
    if let Some(seen) = &seen
        && !lock(&SWEPT).insert(seen.clone())
    {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let uid = super::fileio::euid();
    let here = mounted(dir);
    for entry in entries.flatten() {
        if !crate::progress::go_on() {
            if let Some(seen) = &seen {
                lock(&SWEPT).remove(seen);
            }
            return;
        }
        #[cfg(test)]
        crate::testfs::slow::crawl(&entry.path());
        let Some((pid, start)) = owner(&entry.file_name()) else {
            continue;
        };
        let path = entry.path();
        // The job of one that runs has its own note.
        if alive(pid, start) {
            continue;
        }
        if let (Some(folder), Some(here)) = (&folder, &here)
            && cut_off(&folder.join(entry.file_name()), here)
            && let Some(Ok(drive)) = Unjournalled::of(folder)
        {
            drive.distrust(&[]);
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
    use crate::extract::{ArchiveEvent, ArchiveJob};
    use crate::ops::DropOp;
    use crate::progress::{FLUSH_FAULT, FlushFault};
    use crate::trash::TempBin;
    use reprisebus::testbus::until;
    use reprisebus::testsession::TestDir as _;
    use std::fs;

    #[test]
    fn a_part_name_tells_its_owner_numbered_or_not() {
        assert_eq!(owner(OsStr::new(".reprise-12-345.part")), Some((12, 345)));
        assert_eq!(owner(OsStr::new(".reprise-12-345 (2).part")), Some((12, 345)));
        assert_eq!(owner(OsStr::new(".reprise-12-345.2.part")), Some((12, 345)));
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

    /// Puts `src/a.txt` in `dir` over `dest/a.txt`, if that is there, which goes to the `bin` or
    /// for good; whether it did.
    fn put_over(dir: &Path, op: DropOp, bin: bool) -> bool {
        let (src, dest) = (dir.join("src/a.txt"), dir.join("dest"));
        let over = crate::replace::Seen::of(&dest.join("a.txt")).map(|seen| {
            let over = crate::replace::Replacing { seen, ..Default::default() };
            if bin { over } else { over.for_good() }
        });
        let (bins, stop) = (crate::trash::Bins::system(), AtomicBool::new(false));
        let (over, bins) = (over.as_ref(), bins.as_ref());
        let dest = &super::super::Target::of(&dest).open().unwrap();
        let put = super::super::put_in_until;
        put(&src, "a.txt", false, None, dest, op, &[], &|_| None, over, bins, None, &stop).is_ok()
    }

    /// Runs `f` on a `drive` that lacks swaps (`link`), links (`no link`) or both (`bare`), or has
    /// symbolic ones, on one of ntfs-3g, FAT or exFAT, or among the files of another person.
    fn on_drive<T>(drive: &str, f: impl FnOnce() -> T) -> T {
        use super::super::{EUID, FS_TYPE, NO_EXCHANGE, put::NO_LINK, put::SOFT_LINK};
        EUID.set((drive == "another's").then_some(u32::MAX));
        SOFT_LINK.set(drive == "soft link");
        NO_EXCHANGE.set(["link", "bare", "exFAT"].contains(&drive));
        NO_LINK.set(["no link", "bare", "FAT", "exFAT"].contains(&drive));
        let done = match drive {
            "ntfs-3g" => crate::testfs::by_name(libc::ENOENT, f),
            _ => {
                let fats = [("FAT", 0x4d44), ("exFAT", 0x2011_bab0)];
                FS_TYPE.set(fats.into_iter().find_map(|(name, fs)| (name == drive).then_some(fs)));
                f()
            }
        };
        FS_TYPE.set(None);
        NO_EXCHANGE.set(false);
        NO_LINK.set(false);
        SOFT_LINK.set(false);
        EUID.set(None);
        done
    }

    /// Kills a process at `step` of [`put_over`] in `t`. Forks: only for a test that runs alone.
    fn killed(t: &Path, step: &'static str, drive: &str, op: DropOp, bin: bool) {
        fn die() {
            // SAFETY: both calls end this process and nothing else.
            unsafe { libc::kill(libc::getpid(), libc::SIGKILL) };
        }
        // SAFETY: no other thread runs that could hold a lock which the child takes.
        let child = unsafe { libc::fork() };
        if child == 0 {
            // SAFETY: no other thread runs yet. The parent may have read its own time into it.
            unsafe { (&raw const START).cast_mut().write(OnceLock::new()) };
            let (dest, own) = (t.join("dest"), own().into_string().unwrap());
            let (step, name) = match step {
                "noted" => (step, own),
                "aside noted" => ("noted", own.replace(SUFFIX, " (2).part")),
                _ => (step, "a.txt".into()),
            };
            crate::testfs::dead::during(step, &dest.join(name), die);
            super::super::AFTER_BINNING.set((step == "binned").then_some(|_, _| die()));
            on_drive(drive, || put_over(t, op, bin));
            // SAFETY: the call ends this process and nothing else.
            unsafe { libc::_exit(0) };
        }
        let mut status = 0;
        // SAFETY: `child` is this process's own, not yet reaped.
        assert_eq!(unsafe { libc::waitpid(child, &mut status, 0) }, child);
        assert!(libc::WIFSIGNALED(status), "{step} {drive} {op:?} {bin}: never got there");
    }

    #[test]
    fn a_drive_stays_suspect_until_all_that_a_job_built_there_is_known_to_be_on_it() {
        use crate::jobs::{PutEvent, PutItem, PutJob};
        use crate::ops::Why;
        use crate::replace::{Replacing, Seen};
        use crate::testfs::{job_notes as jobs, replug, sh};
        if !reprisebus::testsession::alone_with_mounts() {
            return;
        }
        sh("mount -t tmpfs none /mnt; touch /mnt/null /mnt/with; mkdir -p /mnt/disk/by-uuid; \
            mount --bind /dev/null /mnt/null; ln -s ../../with /mnt/disk/by-uuid/11AA-22BB; \
            mount --move /mnt /dev");
        let stick = crate::testfs::stick_from("/dev/with");
        // As on a stick, the new file of a save has a name from the start.
        crate::flock::tests::on_share(&stick, crate::flock::tests::Share::Numbered);
        let t = tempfile::tempdir().unwrap();
        t.file("Letters/a.txt", "a");
        // What the task cannot copy, and tells.
        let _socket = std::os::unix::net::UnixListener::bind(t.path().join("Letters/b")).unwrap();
        let link = t.path().join("Videos");
        std::os::unix::fs::symlink(&stick, &link).unwrap();
        let fat = libc::MSDOS_SUPER_MAGIC as u64;
        let go = AtomicBool::new(false);
        let land = |dir: &Path| {
            let make = |part: &Part| fs::write(part, "half");
            let _ = fs::remove_file(dir.join("a.txt"));
            super::super::land_part(&dir.join("a.txt"), make, |_| Ok(()), &go).unwrap();
        };
        let killed = || {
            land(&stick);
            end_builds();
            killed_job(&stick);
        };
        let failed = |how: &dyn Fn()| {
            let make = |part: &Part| {
                fs::write(part, "half")?;
                how();
                Err(io::Error::other("a bad stick"))
            };
            super::super::land_part(&stick.join("a.txt"), make, |_| Ok(()), &go).unwrap_err();
        };
        let saved = |how: &dyn Fn(), goes: bool| {
            let fill = |_: &fs::File| {
                how();
                if goes { Ok(()) } else { Err(io::Error::other("no drive")) }
            };
            let save = super::super::write_document_with(&stick.join("doc.txt"), None, fill);
            assert_eq!(save.is_ok(), goes);
        };
        let task = |how: &dyn Fn()| {
            let into = fs::File::open(&stick).unwrap();
            let (from, name) = (t.path().join("Letters"), OsStr::new("Letters"));
            let _ = super::super::copy_newer(&from, (&into, &stick), name, &mut |_, _| how());
            assert!(BUILDS.take().is_empty());
        };
        let unfinished = || {
            let part = stick.file(".reprise-1-1.part", "half");
            let asked = crate::ops::Marked::at(&part);
            crate::ops::erase_asked(&part, asked, None).unwrap();
        };
        let ended = |job: &dyn Fn()| {
            job();
            assert!(jobs().is_empty());
        };
        let rows: [(&str, &(dyn Fn() + Sync), bool); 33] = [
            ("done", &|| land(&stick), false),
            ("an error", &|| failed(&|| {}), false),
            ("Cancel", &|| failed(&|| go.store(true, Ordering::Relaxed)), false),
            ("Cancel once it was pulled", &|| failed(&|| replug()), true),
            (
                "a failed flush",
                &|| crate::testfs::unflushable(fat, || (land(&stick), end_builds()).1),
                true,
            ),
            (
                "a failed flush before the next item",
                &|| {
                    land(&stick);
                    FLUSH_FAULT.set(Some(FlushFault::After(0)));
                    let dir = fs::File::open(&stick).unwrap();
                    crate::progress::sync_file(&dir).unwrap_err();
                    assert!(cut_off_on(&stick).is_some(), "of the same job");
                },
                true,
            ),
            (
                "a failed flush in the background",
                &|| {
                    land(&stick);
                    let m = Arc::<crate::progress::Meter>::default();
                    let file = fs::File::create(stick.join("b"));
                    FLUSH_FAULT.set(Some(FlushFault::After(0)));
                    m.wrote_file(&file.unwrap(), 8 << 20, false);
                    FLUSH_FAULT.set(None);
                    crate::progress::metered(&m, end_builds);
                },
                true,
            ),
            ("a pull before the flush", &|| (land(&stick), replug()).1, true),
            ("pulled through a link", &|| (land(&link), replug()).1, true),
            (
                "read-only after an error",
                &|| {
                    land(&stick);
                    sh(&format!("mount -o remount,bind,ro {}", stick.display()));
                    end_builds();
                    sh(&format!("mount -o remount,bind,rw {}", stick.display()));
                },
                true,
            ),
            (
                "read-only from the start",
                &|| {
                    sh(&format!("mount -o remount,bind,ro {}", stick.display()));
                    let make = |part: &Part| fs::write(part, "half");
                    let to = stick.join("a.txt");
                    super::super::land_part(&to, make, |_| Ok(()), &go).unwrap_err();
                    end_builds();
                    sh(&format!("mount -o remount,bind,rw {}", stick.display()));
                },
                false,
            ),
            (
                "a stage for later",
                &|| {
                    ended(&|| {
                        drop(super::super::make_stage(&crate::ops::Target::of(&stick)).unwrap())
                    })
                },
                false,
            ),
            (
                "a new folder for photos",
                &|| {
                    let photos = crate::ops::Target::of(&stick).open_for(Some("2026-12"));
                    assert!(photos.unwrap().1.is_some());
                    replug();
                },
                true,
            ),
            (
                "100 folders",
                &|| {
                    (0..100).for_each(|n| land(&stick.folder(format!("{n}"))));
                    let [note] = &jobs()[..] else { panic!("{:?}", jobs()) };
                    // The UUID of an NTFS drive is 7 bytes longer than this one.
                    let long = fs::read_link(note).unwrap().as_os_str().len() + 7;
                    assert!(long < 60, "ext4 on a full disk takes no link of {long} bytes");
                    replug();
                },
                true,
            ),
            ("killed", &killed, false),
            ("killed, then pulled", &|| (killed(), replug()).1, true),
            (
                "killed, then a failed flush",
                &|| {
                    killed();
                    crate::testfs::unflushable(fat, || assert!(cut_off_on(&stick).is_some()));
                },
                true,
            ),
            (
                "beside a job that runs",
                &|| {
                    land(&stick);
                    assert!(!crate::testfs::keeps_a_later_original(&stick, Some(fat)));
                    assert_eq!(jobs().len(), 1);
                    replug();
                    assert!(crate::testfs::keeps_a_later_original(&stick, Some(fat)));
                },
                true,
            ),
            ("a save", &|| saved(&|| {}, true), false),
            (
                "a new name on ntfs-3g",
                &|| {
                    let doc = t.file("doc.txt", "a");
                    let rename = || crate::trash::rename_free(&doc, &doc.with_extension("md"));
                    ended(&|| crate::testfs::by_name(libc::ENOENT, rename).unwrap());
                },
                false,
            ),
            (
                "a file from Bluetooth",
                &|| {
                    let (from, to) = (t.file("photo", "a"), stick.join("photo"));
                    ended(&|| crate::trash::move_to_free(&from, &to).unwrap());
                },
                false,
            ),
            ("a save that fails", &|| saved(&|| {}, false), false),
            ("a save that is pulled", &|| saved(&|| replug(), false), true),
            ("a task", &|| task(&|| {}), false),
            ("a task that is pulled", &|| task(&|| replug()), true),
            (
                "a task that is pulled after it replaced a file",
                &|| {
                    let old = stick.file("Letters/a.txt", "old");
                    let old = fs::File::options().write(true).open(old).unwrap();
                    old.set_modified(SystemTime::UNIX_EPOCH).unwrap();
                    task(&|| replug());
                },
                true,
            ),
            (
                "formatted",
                &|| {
                    land(&stick);
                    replug();
                    end_builds();
                    sh("mv /dev/disk/by-uuid/11AA-22BB /dev/disk/by-uuid/33CC-44DD");
                },
                false,
            ),
            (
                "a drive without a UUID",
                &|| {
                    sh("rm /dev/disk/by-uuid/*");
                    land(&stick);
                    replug();
                },
                true,
            ),
            (
                "another job's note is there",
                &|| {
                    land(&stick);
                    replug();
                    end_builds();
                    land(&stick);
                },
                true,
            ),
            (
                "Yes to another file",
                &|| {
                    land(&stick);
                    replug();
                    end_builds();
                    let file = stick.join("a.txt");
                    crate::ops::erase_asked(&file, crate::ops::Marked::at(&file), None).unwrap();
                },
                true,
            ),
            (
                "Yes",
                &|| {
                    land(&stick);
                    replug();
                    end_builds();
                    unfinished();
                },
                false,
            ),
            (
                "Yes after a failed flush, then ejected",
                &|| {
                    land(&stick);
                    FLUSH_FAULT.set(Some(FlushFault::After(0)));
                    end_builds();
                    unfinished();
                    replug();
                },
                false,
            ),
            (
                "Yes to Empty Recycle Bin",
                &|| {
                    land(&stick);
                    replug();
                    end_builds();
                    let bin = stick.join(format!(".Trash-{}", super::super::fileio::euid()));
                    bin.file("files/docs/.reprise-1-1.part", "half");
                    sh(&format!("chmod 700 {}", bin.display()));
                    assert_eq!(crate::trash::empty_in(&bin).unwrap(), 1);
                },
                false,
            ),
        ];
        let suspect = |job: &(dyn Fn() + Sync)| {
            sh("rm -rf /run/stick/* /run/stick/.[!.]*");
            crate::testfs::forget_jobs();
            go.store(false, Ordering::Relaxed);
            let job = || {
                crate::ops::FS_TYPE.set(Some(fat));
                job();
                crate::ops::FS_TYPE.set(Some(fat));
                end_builds();
            };
            std::thread::scope(|s| s.spawn(job).join().unwrap());
            crate::testfs::keeps_a_later_original(&stick, Some(fat))
        };
        for (row, job, stays) in rows {
            assert_eq!(suspect(job), stays, "{row}");
            assert_eq!(!jobs().is_empty(), stays || row == "formatted", "{row}");
        }
        let put = |op: DropOp, name: &str| {
            // Large enough to be flushed as it is written.
            let large = vec![1; crate::progress::WINDOW as usize + 1];
            t.file(if name == "folder" { "folder/new" } else { name }, large);
            let old = (name == "over").then(|| Seen::of(&stick.file("over", "old")).unwrap());
            let replace = old.map(|seen| Replacing { seen, ..Default::default() }.for_good());
            let item = PutItem { replace, ..PutItem::new(t.path().join(name), name, op) };
            let mut job = PutJob::start(vec![item], stick.clone(), || {});
            until("the job settles", || job.settled());
            for ev in job.poll() {
                let PutEvent::Landed { left, .. } = ev else { continue };
                let kept = Why::Unplugged { drive: "STICK".into(), ntfs: false };
                assert!(left.named.iter().all(|l| l.why == kept), "{name}: {left:?}");
            }
        };
        let archive = |mut job: ArchiveJob| {
            until("the archive", || matches!(job.poll().last(), Some(ArchiveEvent::Finished)));
        };
        let zip = || {
            let (paths, zip) = (vec![t.path().join("Letters/a.txt")], stick.join("a.zip"));
            archive(ArchiveJob::compress(crate::compress::Compress { paths, zip }, || {}));
        };
        let rename = || {
            fs::copy(t.path().join("a.zip"), stick.join("a.zip")).unwrap();
            let (zip, from) = (stick.join("a.zip"), "Letters/a.txt".into());
            archive(ArchiveJob::rename_in_zip(zip, from, "b.txt".into(), || {}));
        };
        let extract = || {
            let (src, to) = (t.path().join("a.tar"), Some(stick.clone()));
            let items = vec![crate::extract::Archive { src, here: true, to }.target()];
            archive(ArchiveJob::extract(items, Default::default(), || {}));
        };
        let at = t.path().display();
        sh(&format!("cd {at}; for to in tar zip; do bsdtar -caf a.$to Letters/a.txt; done"));
        // Each flush of a job fails in turn, and the one after it says Ok.
        let save = || _ = super::super::write_document_with(&stick.join("a"), None, |_| Ok(()));
        let stage = || drop(super::super::make_stage(&crate::ops::Target::of(&stick)));
        let paste = || {
            let (binned, into) = (t.file("binned", "a"), Some(crate::ops::Target::of(&stick)));
            let fault = FLUSH_FAULT.replace(None);
            let binned = crate::trash::trash_in(&t.path().join("Trash"), &binned).unwrap();
            FLUSH_FAULT.set(fault);
            let (files, record) = (binned.files.clone(), Some(binned));
            let item =
                crate::removal::Removal::Restore { files, record, over: None, into, agreed: None };
            let mut job = crate::removal::RemoveJob::start(vec![item], None, || {});
            until("the item is back", || (job.poll(), job.is_finished()).1);
        };
        let entries = || {
            let from = (t.path().join("a.tar"), Default::default());
            let to = crate::archive::Scratch::beside(&crate::ops::Target::of(&stick)).unwrap();
            let picked = vec!["Letters".into()];
            archive(crate::archive::copy_job(from, picked, (to, None), None, || {}));
        };
        let kinds: [(&str, &(dyn Fn() + Sync), u32); 12] = [
            ("a copy", &|| put(DropOp::Copy, "new"), 4),
            ("a move", &|| put(DropOp::Move, "new"), 11),
            ("a move of a folder", &|| put(DropOp::Move, "folder"), 11),
            ("a move over a file", &|| put(DropOp::Move, "over"), 16),
            ("a save", &save, 7),
            ("a task", &|| task(&|| {}), 2),
            ("a zip", &zip, 2),
            ("a name in a zip", &rename, 8),
            ("Extract Here", &extract, 2),
            ("a stage", &stage, 1),
            ("entries of an archive", &entries, 2),
            ("a paste out of the bin", &paste, 7),
        ];
        for (row, job, flushes) in kinds {
            for n in 0..=flushes {
                let fails = || {
                    FLUSH_FAULT.set(Some(FlushFault::After(n)));
                    job();
                    FLUSH_FAULT.set(None);
                };
                assert_eq!(suspect(&fails), n < flushes, "{row}, flush {n}");
            }
        }
    }

    /// The files in `src`, `dest` and the bin of `t`, and the text of each [`Outgoing`] note.
    fn left_in(t: &Path) -> Vec<String> {
        let list = |d: PathBuf| fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path());
        let files = ["src", "dest", "Trash/files"].into_iter().flat_map(|d| list(t.join(d)));
        let mut out: Vec<_> = files
            .filter(|path| path.is_file())
            .filter_map(|path| {
                let from = crate::trash::trashed(&path).map(|t| t.original);
                let at = from.as_ref().unwrap_or(&path).strip_prefix(t).unwrap();
                let bin = if from.is_ok() { "bin " } else { "" };
                // One that lives moves its files between the list and this read.
                let text = fs::read_to_string(&path).ok()?;
                Some(format!("{bin}{}: {text}", at.display()))
            })
            .collect();
        let notes = list(records().unwrap()).filter(|n| n.extension().is_some_and(|e| e == OLD));
        let notes = notes.filter_map(|note| fs::read_link(note).ok());
        out.extend(notes.map(|says| says.display().to_string()));
        out.sort();
        out
    }

    /// What the source and the destination hold once a killed put is cleaned up.
    type End = (&'static str, &'static str);
    const BEFORE: End = ("new", "old");
    const BOTH: End = ("new", "new");
    const EMPTIED: End = ("new", "");
    const MOVED: End = ("", "new");

    /// The steps at which a put on `drive` is killed, each with its end.
    fn steps(drive: &str, op: DropOp, bin: bool) -> &'static [(&'static str, End)] {
        match (drive, op, bin) {
            ("another's", DropOp::Copy, _) => &[],
            ("soft link", ..) => &[("noted", BEFORE)],
            ("swap", ..) | ("no link", DropOp::Copy, _) | ("FAT", DropOp::Copy, false) => {
                &[("noted", BEFORE), ("exchange", BOTH), ("ended", BOTH)]
            }
            ("link" | "ntfs-3g", ..) => {
                &[("exchange", BEFORE), ("aside noted", BEFORE), ("rename", BOTH), ("ended", BOTH)]
            }
            ("bare", DropOp::Copy, false) => &[("exchange", BEFORE), ("rename", BOTH)],
            ("bare" | "no link" | "another's", _, false) => {
                &[("exchange", BEFORE), ("rename", MOVED)]
            }
            _ => &[("exchange", BEFORE), ("binned", EMPTIED)],
        }
    }

    #[test]
    fn a_killed_replacement_never_happened_or_its_old_file_goes_where_its_question_said() {
        if !reprisebus::testsession::alone(|_| ()) {
            return;
        }
        let bad = ["bare", "no link", "soft link", "another's", "FAT", "exFAT"];
        for drive in ["swap", "link", "ntfs-3g"].into_iter().chain(bad) {
            for (op, bin) in
                [true, false].map(|bin| [(DropOp::Copy, bin), (DropOp::Move, bin)]).concat()
            {
                for &(step, end) in steps(drive, op, bin) {
                    kill_and_end((drive, step, end), (op, bin), "a put");
                    if end == BOTH {
                        kill_and_end((drive, step, end), (op, bin), "a start");
                    }
                    if op == DropOp::Move && end != MOVED {
                        kill_and_end((drive, step, end), (op, bin), "a second try");
                    }
                }
            }
        }
    }

    fn kill_and_end(
        (drive, step, end): (&str, &'static str, End),
        (op, bin): (DropOp, bool),
        then: &str,
    ) {
        let row = format!("{drive} {op:?} bin {bin}, {step}, {then}");
        let t = tempfile::tempdir().unwrap();
        let (_bin, t) = (TempBin::at(t.path()), t.path());
        let _ = fs::remove_dir_all(records().unwrap());
        t.file("src/a.txt", "new");
        t.file("dest/a.txt", "old");
        let put = || {
            copy_into(t, &t.join("dest"));
            fs::remove_dir_all(t.join("dest/Photos")).unwrap();
        };
        if (then, end) == ("a second try", BOTH) {
            put();
        }
        killed(t, step, drive, op, bin);
        assert_eq!(fs::read_to_string(t.join("src/a.txt")).unwrap_or_default(), end.0, "{row}");
        let (src, dest) = on_drive(drive, || match then {
            "a put" => {
                put();
                end
            }
            "a start" => {
                // A bin that refuses it for now.
                crate::trash::set_home_trash(Some("/dev/null/Trash".into()));
                finish_replaced(None);
                crate::trash::set_home_trash(Some(t.join("Trash")));
                finish_replaced(None);
                end
            }
            _ => {
                assert_eq!(put_over(t, op, bin), end != BOTH, "{row}");
                put();
                if end == BOTH { BOTH } else { MOVED }
            }
        });
        let old = if bin && dest != "old" { "old" } else { "" };
        let ends = [("bin dest", old), ("dest", dest), ("src", src)];
        let ends = ends.into_iter().filter(|(_, text)| !text.is_empty());
        let ends: Vec<_> = ends.map(|(at, text)| format!("{at}/a.txt: {text}")).collect();
        assert_eq!(left_in(t), ends, "{row}");
    }

    #[test]
    fn a_replaced_file_whose_drive_was_out_ends_once_it_is_back_but_not_without_a_journal() {
        if !reprisebus::testsession::alone_with_mounts() {
            return;
        }
        let out = || crate::testfs::sh("umount -l /run/media/u/STICK");
        let (stick, other) = (crate::testfs::stick(), tempfile::tempdir().unwrap());
        let _bin = TempBin::at(&stick);
        let watched = OnceLock::new();
        for (drive, step, bin, lives) in [
            ("FAT", "exchange", false, false),
            ("ntfs-3g", "rename", false, false),
            ("ntfs-3g", "rename", true, false),
            ("swap", "exchange", false, false),
            ("swap", "exchange", true, false),
            ("swap", "exchange", false, true),
            ("swap", "exchange", true, true),
            ("link", "rename", true, true),
        ] {
            crate::testfs::sh("rm -rf /run/stick/* /run/stick/.reprise*");
            stick.file("src/a.txt", "new");
            let at = stick.file("dest/a.txt", "old");
            if lives {
                let out = crate::testfs::dead::during(step, &at, out);
                on_drive(drive, || put_over(&stick, DropOp::Copy, bin));
                out.join().unwrap();
            } else {
                killed(&stick, step, drive, DropOp::Copy, bin);
                out();
            }
            let silent = reprisebus::testsession::StoppedMount::over(&stick);
            let dir = other.path().to_path_buf();
            crate::testfs::within(move || sweep(&dir));
            drop(silent);
            finish_replaced(None);
            if lives {
                watched.get_or_init(|| crate::archive::sweep_at_unmounts(|| ()));
            }
            crate::testfs::sh(crate::testfs::PLUG_IN);
            if !lives {
                on_drive(drive, || finish_replaced(None));
            }
            let now = || {
                let is_hidden = |f: &String| f.contains(PREFIX);
                let (hidden, seen): (Vec<_>, _) = left_in(&stick).into_iter().partition(is_hidden);
                (hidden.len(), seen)
            };
            let mut seen = vec!["dest/a.txt: new".to_string(), "src/a.txt: new".into()];
            let ended = lives || drive == "swap";
            if bin && ended {
                seen.insert(0, "bin dest/a.txt: old".into());
            }
            let ends = (usize::from(!ended), seen);
            if lives {
                until("the drive's file ends", || now() == ends);
            }
            assert_eq!(now(), ends, "{drive} bin {bin}, the program lives {lives}");
        }
    }

    #[test]
    fn a_file_waits_only_as_the_one_that_a_gone_program_of_this_computer_noted() {
        if !reprisebus::testsession::alone(|_| ()) {
            return;
        }
        for (since, bin, goes) in [
            ("nothing", false, true),
            ("another folder", false, false),
            ("another folder", true, true),
            ("another number", false, false),
            ("another number", true, false),
            ("another owner", true, false),
            ("another name of the folder", false, true),
            ("another name of the folder", true, true),
            ("another computer", true, false),
            ("an automount", true, false),
            ("a damaged word", true, true),
            ("a put elsewhere", true, false),
            ("its program runs", true, false),
        ] {
            let t = tempfile::tempdir().unwrap();
            let _bin = TempBin::at(t.path());
            let at = t.file("dest/a.txt", "new");
            let mut part = t.file("dest/.reprise-1-2.part", "old");
            // A drive gives a removed file's number again, so an earlier row's note could fit.
            let _ = fs::remove_dir_all(records().unwrap());
            fs::create_dir_all(records().unwrap()).unwrap();
            let named = Part::at(part.clone(), None);
            let noted = Outgoing::note(&named, id_of(&part).1, &at, bin).unwrap();
            let note = passed_to(&noted.note, 0, 0).unwrap();
            let _runs = (since == "its program runs").then_some(noted);
            match since {
                "another folder" => {
                    fs::rename(at.parent().unwrap(), t.path().join("was")).unwrap();
                    t.folder("dest");
                    fs::rename(t.path().join("was/.reprise-1-2.part"), &part).unwrap();
                }
                "another number" => crate::testfs::renumber(&part),
                "another owner" => super::super::EUID.set(Some(u32::MAX)),
                "another name of the folder" => {
                    fs::rename(at.parent().unwrap(), t.path().join("was")).unwrap();
                    part = t.path().join("was/.reprise-1-2.part");
                }
                "another computer" => {
                    fs::rename(&note, note.with_file_name("elsewhere-0-0-1.old")).unwrap();
                }
                "a damaged word" => {
                    let says = fs::read_link(&note).unwrap();
                    let says = says.to_str().unwrap().replacen("/true/", "/tr/", 1);
                    fs::remove_file(&note).unwrap();
                    std::os::unix::fs::symlink(says, &note).unwrap();
                }
                "an automount" => {
                    let table = format!("systemd-1 {} autofs rw 0 0\n", t.path().display());
                    crate::trash::set_mount_table(Some(t.file("table", table)));
                }
                _ => {}
            }
            let mut folder = "dest";
            match since {
                "a put elsewhere" => sweep(&t.folder("other")),
                "another name of the folder" => {
                    folder = "was";
                    sweep(&t.path().join(folder));
                }
                _ => finish_replaced(None),
            }
            super::super::EUID.set(None);
            assert_eq!(!part.exists(), goes, "{since}, bin {bin}");
            let binned = left_in(t.path()).contains(&format!("bin {folder}/a.txt: old"));
            assert_eq!(binned, goes && bin, "{since}, bin {bin}");
        }
    }

    #[test]
    fn a_note_leads_to_the_file_of_its_own_drive_whatever_number_the_drives_have() {
        if !reprisebus::testsession::alone_with_mounts() {
            return;
        }
        let t = tempfile::tempdir().unwrap();
        let drives = ["one", "two"].map(|name| t.folder(name));
        // A second mount over the first is the same drive with another number.
        let plug_in = || {
            drives.each_ref().map(|drive| {
                crate::testfs::mount_tmpfs(drive);
                drive.file("dest/a.txt", "new");
                drive.file("dest/.reprise-1-2.part", "old")
            })
        };
        let parts = plug_in();
        assert_eq!(id_of(&parts[0]).1, id_of(&parts[1]).1);
        fs::create_dir_all(records().unwrap()).unwrap();
        for (part, bin) in parts.iter().zip([false, true]) {
            let (named, at) = (Part::at(part.clone(), None), part.with_file_name("a.txt"));
            drop(Outgoing::note(&named, id_of(part).1, &at, bin).unwrap());
        }
        plug_in();
        let _bin = TempBin::at(&drives[1]);
        sweep(&drives[1].join("dest"));
        assert!(parts[0].exists());
        finish_replaced(None);
        let ends = [&["dest/a.txt: new"][..], &["bin dest/a.txt: old", "dest/a.txt: new"]];
        assert_eq!(drives.map(|drive| left_in(&drive)), ends);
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
