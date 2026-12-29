//! What Reprise wrote into a scratch folder, and what goes from one nothing holds.
//!
//! Reprise erases a file only on a positive mark that it wrote the file and nobody changed it.
//! Without that mark the file goes to the Recycle Bin a day after its last change, or stays.
//! There are two marks:
//! - [`UNFINISHED`] on a folder no program was told of yet, which is erased whole;
//! - the record beside a finished folder, naming each copy as it was written. A copy that still
//!   matches is erased once no program has it open ([`erase`]); one that is open, a changed one,
//!   and any file the record does not name, is the person's.
//!
//! A folder with neither (one put back from the Recycle Bin, or left by an older version) holds
//! only the person's files.

use crate::archivecopy::{get_xattr, remove_xattr, set_xattr};
use crate::ops::at;
use crate::ops::at::c_path;
use std::collections::HashMap;
use std::ffi::{CStr, OsStr, OsString};
use std::fs::{File, Metadata};
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

/// The xattr on a scratch folder from when it is made until its copies are recorded, holding the
/// boot it was set in: after a power cut the disk may hold a later edit and still this mark.
const UNFINISHED: &CStr = c"user.reprise.unfinished";

/// What the record of a scratch folder adds to the folder's name, beside it.
const SUFFIX: &str = ".wrote";

/// `fcntl`'s command that picks the signal a file's lease or async input sends, which libc lacks
/// for glibc.
const F_SETSIG: libc::c_int = 10;

/// What [`erase`] names a copy while it looks at it again: this and the copy's inode.
const ASIDE: &str = ".reprise-";

/// What a record starts with.
const MAGIC: &[u8] = b"reprise copies 1\0";

/// A file's inode, size, and the seconds and nanoseconds of its mtime and ctime. No program can
/// set a ctime, so an edit that keeps the size and the date still shows.
type Stamp = [i64; 6];

/// The copies in a scratch folder as they were written, by path in it; None for a folder.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Wrote(HashMap<PathBuf, Option<Stamp>>);

fn stamp(m: &Metadata) -> Option<Stamp> {
    let [ino, size] = [m.ino(), m.size()].map(|n| n as i64);
    let dates = [m.mtime(), m.mtime_nsec(), m.ctime(), m.ctime_nsec()];
    m.is_file().then_some([ino, size, dates[0], dates[1], dates[2], dates[3]])
}

pub(super) fn record_of(dir: &Path) -> PathBuf {
    let mut path = dir.as_os_str().to_owned();
    path.push(SUFFIX);
    path.into()
}

pub(crate) fn boot() -> io::Result<Vec<u8>> {
    std::fs::read("/proc/sys/kernel/random/boot_id")
}

/// Marks the empty scratch folder `dir`, which only this program knows of. On a file system that
/// takes no mark nothing in it is erased later.
pub(super) fn begin(dir: &Path) {
    let marked = boot().and_then(|boot| set_xattr(&c_path(dir)?, UNFINISHED, &boot));
    if let Err(e) = marked {
        log::warn!("archive: {} takes no mark: {e}", dir.display());
    }
}

/// Whether no program was told of the scratch folder `dir` yet, so all in it is Reprise's.
pub(super) fn unfinished(dir: &Path) -> io::Result<bool> {
    match get_xattr(&c_path(dir)?, UNFINISHED) {
        Ok(mark) => Ok(mark.as_os_str().as_bytes() == boot()?),
        Err(e) if matches!(e.raw_os_error(), Some(libc::ENODATA | libc::EOPNOTSUPP)) => Ok(false),
        Err(e) => Err(e),
    }
}

/// Records what the unfinished scratch folder `dir` holds and takes its mark off; a finished one
/// keeps its record. On an error the mark may still be there: the folder must not be handed out.
pub(super) fn finish(dir: &Path) -> io::Result<()> {
    if !unfinished(dir)? {
        return Ok(());
    }
    // Its age starts now, however long the copies took: a program still has to open them.
    let touched = File::open(dir).and_then(|d| d.set_modified(SystemTime::now()));
    if let Err(e) = touched {
        log::debug!("archive: {} keeps its date: {e}", dir.display());
    }
    let mut wrote = Wrote::default();
    let noted = (wrote.add(dir, Path::new("")))
        .and_then(|()| std::fs::write(record_of(dir), wrote.bytes()));
    if let Err(e) = noted {
        log::warn!("archive: no record of the copies in {}: {e}", dir.display());
        let _ = std::fs::remove_file(record_of(dir));
    }
    remove_xattr(&c_path(dir)?, UNFINISHED)
}

/// Whether the finished scratch folder `dir` has its record.
pub(super) fn recorded(dir: &Path) -> bool {
    Wrote::of(dir).is_some()
}

impl Wrote {
    fn add(&mut self, dir: &Path, under: &Path) -> io::Result<()> {
        for e in std::fs::read_dir(dir)? {
            let e = e?;
            let (m, path) = (e.metadata()?, under.join(e.file_name()));
            if m.is_dir() {
                self.add(&e.path(), &path)?;
            }
            self.0.insert(path, stamp(&m));
        }
        Ok(())
    }

    /// [`MAGIC`], then each path as its stamp's numbers and the path, or `folder path`, ended by
    /// a NUL.
    fn bytes(&self) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        for (path, stamp) in &self.0 {
            match stamp {
                Some(stamp) => {
                    (stamp.iter()).for_each(|n| out.extend_from_slice(format!("{n} ").as_bytes()));
                }
                None => out.extend_from_slice(b"folder "),
            }
            out.extend_from_slice(path.as_os_str().as_bytes());
            out.push(0);
        }
        out
    }

    /// The record of the scratch folder `dir`; None when it has none.
    fn of(dir: &Path) -> Option<Wrote> {
        let bytes = std::fs::read(record_of(dir)).ok()?;
        let lines = bytes.strip_prefix(MAGIC)?.split_inclusive(|&b| b == 0);
        let parsed = lines.filter_map(|l| parse(l.strip_suffix(&[0])?));
        Some(Wrote(parsed.collect()))
    }

    /// The name and stamp of the copy in the folder `under` that an [`erase`] named `name`.
    fn aside(&self, under: &Path, name: &OsStr) -> Option<(&OsStr, &Stamp)> {
        let ino: u64 = name.to_str()?.strip_prefix(ASIDE)?.parse().ok()?;
        (self.0.iter()).find_map(|(path, stamp)| {
            let stamp = stamp.as_ref().filter(|s| s[0] as u64 == ino)?;
            (path.parent() == Some(under)).then_some((path.file_name()?, stamp))
        })
    }
}

fn parse(line: &[u8]) -> Option<(PathBuf, Option<Stamp>)> {
    let path = |p: &[u8]| PathBuf::from(OsString::from_vec(p.to_vec()));
    if let Some(folder) = line.strip_prefix(b"folder ") {
        return Some((path(folder), None));
    }
    let mut parts = line.splitn(7, |&b| b == b' ');
    let mut stamp = Stamp::default();
    for n in &mut stamp {
        *n = std::str::from_utf8(parts.next()?).ok()?.parse().ok()?;
    }
    Some((path(parts.next()?), Some(stamp)))
}

/// Takes the write permissions off the finished scratch folder `dir`, the folders in it and the
/// copies that still match its record, which then names them as they are.
pub(super) fn seal(dir: &Path) {
    let mut wrote = Wrote::of(dir).unwrap_or_default();
    let mut changed = false;
    for (path, was) in &mut wrote.0 {
        let path = dir.join(path);
        let Ok(m) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if m.is_dir() != was.is_none() || stamp(&m) != *was || !shut(&path, &m) {
            continue;
        }
        // Only the ctime may differ now: with anything else changed too, a program wrote the copy.
        let now = std::fs::symlink_metadata(&path).ok();
        if let Some(now) = now.and_then(|m| stamp(&m))
            && was.is_some_and(|was| was[..4] == now[..4])
        {
            *was = Some(now);
            changed = true;
        }
    }
    if changed && let Err(e) = std::fs::write(record_of(dir), wrote.bytes()) {
        log::warn!("archive: no record of the copies in {}: {e}", dir.display());
    }
    if let Ok(m) = std::fs::symlink_metadata(dir) {
        shut(dir, &m);
    }
}

/// Takes the write permissions off the item `m` at `path`: whether it had any.
fn shut(path: &Path, m: &Metadata) -> bool {
    let mode = m.mode() & 0o7777;
    let shut = std::fs::Permissions::from_mode(mode & !0o222);
    mode & 0o222 != 0 && std::fs::set_permissions(path, shut).is_ok()
}

/// Runs `act` with the folder `dir` open to its owner again where [`seal`] closed it. Nothing in
/// `act` may wait: a program's save by a rename lands in the folder meanwhile.
fn unsealed<T>(dir: &Path, act: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
    let was = std::fs::symlink_metadata(dir)?.permissions();
    if was.mode() & 0o700 == 0o700 {
        return act();
    }
    let open = std::fs::Permissions::from_mode(was.mode() & 0o7777 | 0o700);
    std::fs::set_permissions(dir, open)?;
    let done = act();
    std::fs::set_permissions(dir, was)?;
    done
}

/// `write` replaces `copy` and gives the new file's `stat` from before it had the name. The record
/// takes it as Reprise's own unless a program changed or replaced it since.
pub(crate) fn rewriting(
    copy: &Path,
    write: impl FnOnce() -> io::Result<Option<Metadata>>,
) -> io::Result<()> {
    let dir = copy.parent().ok_or(io::ErrorKind::NotFound)?;
    let name = copy.file_name().ok_or(io::ErrorKind::NotFound)?;
    let ours = unsealed(dir, write)?.as_ref().and_then(stamp);
    let now = stamp(&std::fs::symlink_metadata(copy)?);
    // The rename to its name changed the ctime.
    if !ours.zip(now).is_some_and(|(ours, now)| ours[..4] == now[..4]) {
        return Ok(());
    }
    let mut wrote = Wrote::of(dir).unwrap_or_default();
    wrote.0.insert(name.into(), now);
    std::fs::write(record_of(dir), wrote.bytes())
}

/// How long a sweep, or the last holder's [`settle`], waits in all for copies that are open: a
/// program this one is starting holds the files open here until it runs, and an indexer only looks.
pub(super) const CLOSING: Duration = Duration::from_millis(100);

/// Erases what this module's rule allows of the finished folder `dir`, which nothing holds, waiting
/// until `until` for open copies. The rest is binned if it last changed before `before`, or stays.
pub(super) fn settle(dir: &Path, before: SystemTime, until: Instant) {
    // Copies there whose program died before it closed them are closed now.
    super::seal(dir);
    // The bin of the runtime folder's file system would go with the session too.
    let before = match super::store::in_memory(dir) {
        true => SystemTime::UNIX_EPOCH,
        false => before,
    };
    let wrote = Wrote::of(dir).unwrap_or_default();
    clear(dir, Path::new(""), &wrote, (before, until));
    if std::fs::remove_dir(dir).is_ok() {
        let _ = std::fs::remove_file(record_of(dir));
    } else if let Err(e) = std::fs::set_permissions(dir, super::handed_mode(dir)) {
        log::debug!("archive: cannot hand over {}: {e}", dir.display());
    }
}

fn clear(dir: &Path, under: &Path, wrote: &Wrote, (before, until): (SystemTime, Instant)) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let Ok(mut m) = e.metadata() else {
            continue;
        };
        let name = e.file_name();
        let (path, inner) = (e.path(), under.join(&name));
        let recorded = wrote.0.get(&inner);
        if recorded.is_none()
            && let Some(copy) = wrote.aside(under, &name)
        {
            if let Err(why) = resume(dir, &name, copy, until) {
                log::debug!("archive: {} is not erased: {why}", path.display());
            }
            continue;
        }
        match recorded {
            Some(Some(s)) if stamp(&m) == Some(*s) => {
                let Err(why) = erase(dir, &name, s, until) else {
                    continue;
                };
                log::debug!("archive: {} is not erased: {why}", path.display());
                // Whatever has the name by now, with its own dates.
                let Ok(now) = e.metadata() else {
                    continue;
                };
                m = now;
            }
            Some(None) if m.is_dir() => {
                clear(&path, &inner, wrote, (before, until));
                let _ = unsealed(dir, || std::fs::remove_dir(&path));
                continue;
            }
            _ => {}
        }
        if newest(&path, &m).is_ok_and(|t| t < before)
            && let Err(e) = bin(dir, &name, &m)
        {
            log::warn!("archive: {} stays: {e}", path.display());
        }
    }
}

/// Tests: runs in [`erase`] with the leased copy and its path, before the copy moves.
#[cfg(test)]
pub(super) type Meanwhile = fn(&File, &Path);

#[cfg(test)]
thread_local! {
    static LEASED: std::cell::Cell<Option<Meanwhile>> = const { std::cell::Cell::new(None) };
    /// Tests: the error every write lease is refused with.
    static REFUSED: std::cell::Cell<Option<i32>> = const { std::cell::Cell::new(None) };
}

/// Tests: runs `act` with `meanwhile` as what happens while a copy is leased.
#[cfg(test)]
pub(super) fn while_leased(meanwhile: Meanwhile, act: impl FnOnce()) {
    LEASED.set(Some(meanwhile));
    act();
    LEASED.set(None);
}

/// Erases the copy `name` in `dir`, recorded as `wrote`, while no program has it open
/// ([`Closed`]); fails and leaves it there otherwise.
///
/// Until it is gone a program can still save another file over the name, or wait to open this one.
/// So the copy first moves to a name nobody knows ([`ASIDE`]) and is looked at again there: one
/// that is another file, or waited for, moves back. Only an open that had found the file before
/// the move and comes to it after that look still gets a file without a name.
fn erase(dir: &Path, name: &OsStr, wrote: &Stamp, until: Instant) -> io::Result<()> {
    let held = super::open_dir(dir).ok_or_else(io::Error::last_os_error)?;
    let (dir_fd, c_name) = (held.as_fd(), at::c_name(name)?);
    let copy = Closed::of(open(dir_fd, &c_name)?, until)?;
    if stamp(&copy.file.metadata()?) != Some(*wrote) {
        return Err(io::Error::other("it changed"));
    }
    #[cfg(test)]
    if let Some(leased) = LEASED.get() {
        leased(&copy.file, &dir.join(name));
    }
    let aside = at::c_name(OsStr::new(&format!("{ASIDE}{}", wrote[0] as u64)))?;
    unsealed(dir, || {
        at::rename_free(dir_fd, &c_name, dir_fd, &aside)?;
        unlink_aside(dir_fd, &aside, name, &copy)
    })
}

/// Ends the [`erase`] of the copy `name`, recorded as `wrote`, that was cut off with the file it
/// had moved still named `aside`: erases the copy, and moves any other file there, a changed copy
/// or an open one back. The ctime is not compared, as the move changed it.
fn resume(
    dir: &Path,
    aside: &OsStr,
    (name, wrote): (&OsStr, &Stamp),
    until: Instant,
) -> io::Result<()> {
    let held = super::open_dir(dir).ok_or_else(io::Error::last_os_error)?;
    let (dir_fd, aside) = (held.as_fd(), at::c_name(aside)?);
    let copy = open(dir_fd, &aside).and_then(|f| Closed::of(f, until));
    let whole = |c: &Closed| {
        let now = c.file.metadata().ok().and_then(|m| stamp(&m));
        now.is_some_and(|s| s[..4] == wrote[..4])
    };
    unsealed(dir, || match copy {
        Ok(copy) if whole(&copy) => unlink_aside(dir_fd, &aside, name, &copy),
        _ => put_back(dir_fd, &aside, name),
    })
}

/// Unlinks `aside` while it is `copy` and no program asked for that meanwhile, else moves it back
/// to `name` and fails.
fn unlink_aside(dir: BorrowedFd, aside: &CStr, name: &OsStr, copy: &Closed) -> io::Result<()> {
    let ours = copy.file.metadata()?;
    let same =
        at::stat_at(dir, aside).is_ok_and(|s| (s.st_dev, s.st_ino) == (ours.dev(), ours.ino()));
    if same && copy.still() && crate::ops::unlink_at(dir, aside, 0).is_ok() {
        return Ok(());
    }
    put_back(dir, aside, name)?;
    Err(io::Error::other("a program wants it"))
}

/// Moves `aside` back to `name`, or to a free name like it when a program took that meanwhile.
fn put_back(dir: BorrowedFd, aside: &CStr, name: &OsStr) -> io::Result<()> {
    let taken = |n: &OsStr| at::c_name(n).is_ok_and(|n| at::stat_at(dir, &n).is_ok());
    let free = crate::names::first_free(name, taken);
    at::rename_free(dir, aside, dir, &at::c_name(&free)?)
}

/// Opens the copy `name` in `dir` to ask for a lease on it.
fn open(dir: BorrowedFd, name: &CStr) -> io::Result<File> {
    // O_NONBLOCK: a lease another program has on it fails the open instead of holding it up.
    let flags = libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK;
    Ok(at::open_at(dir, name, flags)?.into())
}

/// A file that no other program has open, by a write lease on it, which holds up every open of it
/// until this drops. Where the file system has no leases it is any file, open or not.
struct Closed {
    file: File,
    leased: bool,
}

impl Closed {
    /// Waits until `until` while `file` is open elsewhere, and fails when it still is. A map of
    /// the file counts as open, but not on overlayfs, where it is a map of a file below.
    fn of(file: File, until: Instant) -> io::Result<Closed> {
        // An open that waits for the lease signals this process: SIGIO would end it, SIGURG does
        // nothing.
        fcntl(&file, F_SETSIG, libc::SIGURG)?;
        let mut closed = Closed { file, leased: true };
        loop {
            match closed.lease() {
                Ok(()) => return Ok(closed),
                Err(e) if no_leases(&e, at::fs_type(&closed.file).ok()) => {
                    closed.leased = false;
                    return Ok(closed);
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock && Instant::now() < until => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(e) => return Err(e),
            }
        }
    }

    /// Whether the file stayed closed since the lease was granted. The kernel takes a lease back
    /// from a holder that stalls, and grants it anew once the open that waited is over, so asking
    /// again is not enough. With an open waiting it is refused when asked for again.
    fn still(&self) -> bool {
        !self.leased
            || (fcntl(&self.file, libc::F_GETLEASE, 0).is_ok_and(|held| held == libc::F_WRLCK)
                && self.lease().is_ok())
    }

    fn lease(&self) -> io::Result<()> {
        #[cfg(test)]
        if let Some(errno) = REFUSED.get() {
            return Err(io::Error::from_raw_os_error(errno));
        }
        fcntl(&self.file, libc::F_SETLEASE, libc::F_WRLCK).map(drop)
    }
}

impl Drop for Closed {
    fn drop(&mut self) {
        // A child forked meanwhile has the file open too, and would keep the lease until it runs.
        let _ = fcntl(&self.file, libc::F_SETLEASE, libc::F_UNLCK);
    }
}

/// Whether the error `e` of a lease on a file system of type `kind` says that it has none, rather
/// than that the file is open. NFS 4 gives a write lease only with its server's write delegation,
/// which a file opened to read never has, and says `EAGAIN` then.
fn no_leases(e: &io::Error, kind: Option<u64>) -> bool {
    const NFS: u64 = 0x6969;
    e.raw_os_error() == Some(libc::EINVAL)
        || (e.kind() == io::ErrorKind::WouldBlock && kind == Some(NFS))
}

/// `fcntl(2)` with a command that takes an int or nothing.
fn fcntl(file: &File, cmd: libc::c_int, arg: libc::c_int) -> io::Result<libc::c_int> {
    // SAFETY: `file` is open, and `cmd` takes no pointer.
    match unsafe { libc::fcntl(file.as_raw_fd(), cmd, arg) } {
        -1 => Err(io::Error::last_os_error()),
        got => Ok(got),
    }
}

/// When the item `m` at `path` last changed: the latest mtime or ctime of all in it.
fn newest(path: &Path, m: &Metadata) -> io::Result<SystemTime> {
    let changed = Duration::new(m.ctime().try_into().unwrap_or(0), m.ctime_nsec() as u32);
    let mut last = m.modified()?.max(SystemTime::UNIX_EPOCH + changed);
    if m.is_dir() {
        for e in std::fs::read_dir(path)? {
            let e = e?;
            last = last.max(newest(&e.path(), &e.metadata()?)?);
        }
    }
    Ok(last)
}

/// Moves the item `m` named `name` in `dir` to the Recycle Bin, erasing nothing there to make
/// room. It is recorded as deleted from Documents, where the person finds it after a Restore and
/// no sweep meets it.
fn bin(dir: &Path, name: &OsStr, m: &Metadata) -> io::Result<()> {
    let documents = crate::places::user_dir("DOCUMENTS", "Documents")
        .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
    let free = crate::names::first_free(name, |n| documents.join(n).symlink_metadata().is_ok());
    let bins = crate::trash::Bins::system().ok_or_else(crate::trash::no_trash)?;
    let held = super::open_dir(dir).ok_or_else(io::Error::last_os_error)?;
    let item = (held.as_fd(), &*at::c_name(name)?);
    bins.trash_as(item, &documents.join(free), (m.dev(), m.ino()))?;
    Ok(())
}

/// Removes the records in `base` whose scratch folders are gone.
pub(super) fn drop_stray(base: &Path) {
    for e in std::fs::read_dir(base).into_iter().flatten().flatten() {
        let name = e.file_name();
        if let Some(folder) = name.as_bytes().strip_suffix(SUFFIX.as_bytes()) {
            let folder = base.join(OsStr::from_bytes(folder));
            if !folder.exists() && recorded(&folder) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::{
        HELD_PREFIX, Locked, Scratch, Store, make_base, make_scratch, open_dir, sweep_at,
    };
    use crate::trash::{TempBin, restore, trashed};
    use reprisebus::testbus::until;
    use reprisebus::testsession::TestDir as _;
    use std::fs;

    const HOUR: u64 = 3600;
    const DAY: u64 = 24 * HOUR;

    /// What marks the scratch folder has.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Mark {
        /// Still being filled when its program ended.
        Unfinished,
        /// Unfinished, by the mark of an earlier boot.
        EarlierBoot,
        Recorded,
        /// Recorded, the last byte of the record lost.
        CutRecord,
        /// Recorded, the record zeros, as a power cut can leave it.
        ZeroedRecord,
        /// Neither: put back from the Recycle Bin, or left by an older version.
        Neither,
    }

    /// What the scratch folder holds.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Holds {
        /// A read-only copy as Reprise wrote it.
        Copy,
        /// A copy as Reprise wrote it that a program has open for reading.
        Read,
        /// A writable copy as Reprise wrote it that a program has open for writing.
        Open,
        /// The same, mapped by a program that closed its descriptor.
        Mapped,
        /// The copy with other text, by a program that kept its size, date and mode.
        Edited,
        /// Another file of the copy's text, size, date and mode, renamed over it.
        Replaced,
        /// A copy with more text.
        Longer,
        /// A file a program saved there itself.
        SavedThere,
        /// A folder a program made there, a file in it.
        FolderMade,
    }

    /// A program that still has a copy.
    enum Program {
        Opens(File),
        Maps(*mut libc::c_void),
    }

    impl Program {
        fn of(holds: Holds, path: &Path) -> Option<Program> {
            let write = || File::options().read(true).write(true).open(path).unwrap();
            match holds {
                Holds::Read => Some(Program::Opens(File::open(path).unwrap())),
                Holds::Open => Some(Program::Opens(write())),
                Holds::Mapped => {
                    let (file, prot) = (write(), libc::PROT_READ | libc::PROT_WRITE);
                    let (fd, shared) = (file.as_raw_fd(), libc::MAP_SHARED);
                    // SAFETY: a fresh map of an open file, at an address the kernel picks.
                    let at = unsafe { libc::mmap(std::ptr::null_mut(), 4, prot, shared, fd, 0) };
                    assert_ne!(at, libc::MAP_FAILED);
                    Some(Program::Maps(at))
                }
                _ => None,
            }
        }

        /// Writes "mine" over "copy" unless it only reads; whether it did.
        fn saves(&mut self) -> bool {
            match self {
                Program::Opens(file) => io::Write::write_all(file, b"mine").is_ok(),
                Program::Maps(at) => {
                    // SAFETY: the map is 4 bytes long, writable, and the file still that long.
                    unsafe { at.cast::<[u8; 4]>().write(*b"mine") };
                    true
                }
            }
        }
    }

    impl Drop for Program {
        fn drop(&mut self) {
            if let Program::Maps(at) = self {
                // SAFETY: the map made in `of`, which nothing uses any more.
                unsafe { libc::munmap(*at, 4) };
            }
        }
    }

    #[derive(Debug, PartialEq)]
    enum Fate {
        Erased,
        Binned,
        Stays,
    }
    use Fate::*;

    fn read_only(path: &Path, text: &str) {
        fs::write(path, text).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o400)).unwrap();
    }

    fn settled_clock() {
        // Older kernels stamp a ctime from a clock that steps every few ms.
        std::thread::sleep(Duration::from_millis(10));
    }

    /// Makes `at` in the finished scratch folder `dir` what `holds` says, `mark` left on it; the
    /// program that still has it.
    fn fill(dir: &Path, at: &Path, holds: Holds, mark: Mark) -> Option<Program> {
        let path = dir.join(at);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        match holds {
            Holds::SavedThere | Holds::FolderMade => {}
            Holds::Open | Holds::Mapped => fs::write(&path, "copy").unwrap(),
            _ => read_only(&path, "copy"),
        }
        match mark {
            Mark::Unfinished => {}
            Mark::CutRecord | Mark::ZeroedRecord => {
                finish(dir).unwrap();
                let mut record = fs::read(record_of(dir)).unwrap();
                match mark {
                    Mark::CutRecord => record.truncate(record.len() - 1),
                    _ => record.fill(0),
                }
                fs::write(record_of(dir), record).unwrap();
            }
            Mark::EarlierBoot => set_xattr(&c_path(dir).unwrap(), UNFINISHED, b"other").unwrap(),
            Mark::Recorded => finish(dir).unwrap(),
            Mark::Neither => remove_xattr(&c_path(dir).unwrap(), UNFINISHED).unwrap(),
        }
        settled_clock();
        let date = |p: &Path| fs::metadata(p).and_then(|m| m.modified());
        match holds {
            Holds::Copy | Holds::Read | Holds::Open | Holds::Mapped => {}
            Holds::Edited => {
                let was = date(&path).unwrap();
                fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
                fs::write(&path, "mine").unwrap();
                let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
                file.set_modified(was).unwrap();
                fs::set_permissions(&path, fs::Permissions::from_mode(0o400)).unwrap();
            }
            Holds::Replaced => {
                let other = path.with_extension("tmp");
                fs::write(&other, "copy").unwrap();
                let file = fs::OpenOptions::new().write(true).open(&other).unwrap();
                file.set_modified(date(&path).unwrap()).unwrap();
                fs::set_permissions(&other, fs::Permissions::from_mode(0o400)).unwrap();
                fs::rename(&other, &path).unwrap();
            }
            Holds::Longer => {
                fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
                fs::write(&path, "copy and mine").unwrap();
            }
            Holds::SavedThere => fs::write(&path, "mine").unwrap(),
            Holds::FolderMade => {
                path.file("in.txt", "mine");
            }
        }
        Program::of(holds, &path)
    }

    /// Where the text of the item `at` lies, and the text.
    fn text(root: &Path, at: &Path) -> Option<String> {
        let path = root.join(at);
        let file = if path.is_dir() { path.join("in.txt") } else { path };
        fs::read_to_string(file).ok()
    }

    /// What became of the item `at` of the scratch folder `dir`, its text checked against `was`.
    fn fate(t: &Path, dir: &Path, at: &Path, was: &str) -> Fate {
        let bin = t.join("Trash/files");
        let name = Path::new(at.file_name().unwrap());
        let found = [(dir, at, Stays), (&bin, at, Binned), (&bin, name, Binned)];
        let there = (found.into_iter()).find_map(|(d, at, f)| Some((text(d, at)?, f)));
        let Some((now, fate)) = there else {
            return Erased;
        };
        assert_eq!(now, was, "the text is whole");
        fate
    }

    fn later(secs: u64) -> SystemTime {
        SystemTime::now() + Duration::from_secs(secs)
    }

    /// Waits until the last holder's thread is through with `dir`.
    fn let_go(dir: &Path) {
        let gone = PathBuf::from(format!("{}.gone", dir.display()));
        let held =
            |d: &Path| open_dir(d).is_some_and(|d| Locked::try_new(d, libc::LOCK_EX).is_err());
        until(&format!("{} is let go", dir.display()), || !held(dir) && !gone.exists());
    }

    #[test]
    fn only_a_mark_that_reprise_wrote_a_file_and_nobody_changed_it_lets_it_be_erased() {
        // A row: the mark, what the folder holds, what is left once unheld, and two days later.
        #[rustfmt::skip]
        let table = [
            (Mark::Unfinished,   Holds::Copy,       Erased, Erased),
            (Mark::Unfinished,   Holds::SavedThere, Erased, Erased),
            (Mark::Recorded,     Holds::Copy,       Erased, Erased),
            (Mark::Recorded,     Holds::Read,       Stays,  Binned),
            (Mark::Recorded,     Holds::Open,       Stays,  Binned),
            (Mark::Recorded,     Holds::Mapped,     Stays,  Binned),
            (Mark::Recorded,     Holds::Edited,     Stays,  Binned),
            (Mark::Recorded,     Holds::Replaced,   Stays,  Binned),
            (Mark::Recorded,     Holds::Longer,     Stays,  Binned),
            (Mark::Recorded,     Holds::SavedThere, Stays,  Binned),
            (Mark::Recorded,     Holds::FolderMade, Stays,  Binned),
            (Mark::CutRecord,    Holds::Copy,       Stays,  Binned),
            (Mark::CutRecord,    Holds::SavedThere, Stays,  Binned),
            (Mark::ZeroedRecord, Holds::Copy,       Stays,  Binned),
            (Mark::ZeroedRecord, Holds::SavedThere, Stays,  Binned),
            (Mark::EarlierBoot,  Holds::Copy,       Stays,  Binned),
            (Mark::EarlierBoot,  Holds::SavedThere, Stays,  Binned),
            (Mark::Neither,      Holds::Copy,       Stays,  Binned),
            (Mark::Neither,      Holds::SavedThere, Stays,  Binned),
            (Mark::Neither,      Holds::FolderMade, Stays,  Binned),
        ];
        let tmp = File::open(std::env::temp_dir()).unwrap();
        let overlay = at::fs_type(&tmp).ok() == Some(0x794c_7630);
        for (mark, holds, let_go_of, two_days_on) in table {
            if overlay && holds == Holds::Mapped {
                // Past libtest's capture, so a passing run's log shows it.
                let _ = io::Write::write_all(
                    &mut io::stderr(),
                    b"skipped: a map does not keep a file open on overlayfs\n",
                );
                continue;
            }
            for at in ["a.txt", "docs/a.txt"].map(Path::new) {
                // A folder for a file opened in a program has no holder to let go of it.
                for (prefix, how) in [
                    ("", "opened, an hour on"),
                    (HELD_PREFIX, "held, its holder dead"),
                    (HELD_PREFIX, "held, let go of"),
                ] {
                    let row = format!("{mark:?} {holds:?} at {} ({how})", at.display());
                    let t = tempfile::tempdir().unwrap();
                    let _bin = TempBin::at(t.path());
                    let base = t.path().join("archives");
                    make_base(&base).unwrap();
                    let (dir, holder) = if how.ends_with("let go of") {
                        let held = Scratch::new_in(&base, &Store::Cache).unwrap();
                        (held.path().to_path_buf(), Some(held))
                    } else {
                        (
                            make_scratch(&base, &format!("{prefix}XXXXXX"), &Store::Cache).unwrap(),
                            None,
                        )
                    };
                    let program = fill(&dir, at, holds, mark);
                    let was = match holds {
                        Holds::Longer => "copy and mine",
                        Holds::Edited | Holds::SavedThere | Holds::FolderMade => "mine",
                        _ => "copy",
                    };
                    match holder {
                        Some(held) => {
                            drop(held);
                            let_go(&dir);
                        }
                        None => sweep_at(&base, DAY, later(HOUR)).unwrap(),
                    }
                    let first = if prefix.is_empty() { &Stays } else { &let_go_of };
                    assert_eq!(&fate(t.path(), &dir, at, was), first, "{row}");
                    sweep_at(&base, DAY, later(2 * DAY)).unwrap();
                    assert_eq!(fate(t.path(), &dir, at, was), two_days_on, "{row}, two days on");
                    if let Some(mut program) = program {
                        assert_eq!(program.saves(), holds != Holds::Read, "{row}");
                        let says = if holds == Holds::Read { "copy" } else { "mine" };
                        let now = fate(t.path(), &dir, at, says);
                        assert_eq!(now, two_days_on, "{row}, saved after that");
                    }
                    let left = fs::read_dir(&base).unwrap().count();
                    assert_eq!(left, 0, "{row}: the folder and its record go");
                }
            }
        }
    }

    #[test]
    fn a_copy_that_reprise_writes_again_is_erased_unless_a_program_wrote_there_meanwhile() {
        type Meanwhile = fn(&Path);
        let table: [(&str, Meanwhile, &str, Fate); 3] = [
            ("nothing", |_| {}, "again", Erased),
            (
                "a program wrote to it",
                |copy| {
                    fs::set_permissions(copy, fs::Permissions::from_mode(0o600)).unwrap();
                    fs::write(copy, "mine!").unwrap();
                },
                "mine!",
                Binned,
            ),
            (
                "a program saved another file there",
                |copy| {
                    let other = copy.with_file_name("other");
                    fs::write(&other, "mine!").unwrap();
                    fs::rename(other, copy).unwrap();
                },
                "mine!",
                Binned,
            ),
        ];
        for (since, meanwhile, says, two_days_on) in table {
            let t = tempfile::tempdir().unwrap();
            let _bin = TempBin::at(t.path());
            let base = t.path().join("archives");
            make_base(&base).unwrap();
            let dir = make_scratch(&base, "XXXXXX", &Store::Cache).unwrap();
            let at = Path::new("a.txt");
            fill(&dir, at, Holds::Copy, Mark::Recorded);
            let copy = dir.join(at);
            rewriting(&copy, || {
                let new = dir.file("new", "again");
                let stat = fs::metadata(&new)?;
                settled_clock();
                fs::rename(new, &copy)?;
                meanwhile(&copy);
                Ok(Some(stat))
            })
            .unwrap();
            sweep_at(&base, DAY, later(HOUR)).unwrap();
            assert_eq!(fate(t.path(), &dir, at, says), Stays, "{since}");
            sweep_at(&base, DAY, later(2 * DAY)).unwrap();
            assert_eq!(fate(t.path(), &dir, at, says), two_days_on, "{since}, two days on");
        }
    }

    /// A writable recorded copy `a.txt` in a new folder, emptied with `meanwhile` run while the
    /// copy is leased, of what was older than that; the folder.
    fn settled_while(t: &Path, meanwhile: Meanwhile) -> PathBuf {
        let dir = make_scratch(t, "XXXXXX", &Store::Cache).unwrap();
        dir.file("a.txt", "copy");
        finish(&dir).unwrap();
        settled_clock();
        let before = SystemTime::now();
        settled_clock();
        while_leased(meanwhile, || settle(&dir, before, Instant::now() + CLOSING));
        let names: Vec<_> =
            (fs::read_dir(&dir).unwrap().flatten()).map(|e| e.file_name()).collect();
        assert_eq!(names, ["a.txt"], "under its own name");
        assert!(!t.join("Trash").exists(), "nor is it binned");
        dir
    }

    #[test]
    fn a_file_saved_over_a_copy_while_that_is_erased_stays() {
        let t = tempfile::tempdir().unwrap();
        let _bin = TempBin::at(t.path());
        let dir = settled_while(t.path(), |_, copy| {
            let saved = copy.with_extension("tmp");
            fs::write(&saved, "mine").unwrap();
            fs::rename(saved, copy).unwrap();
        });
        assert_eq!(fs::read_to_string(dir.join("a.txt")).unwrap(), "mine");
    }

    #[test]
    fn a_copy_that_a_program_begins_to_open_while_it_is_erased_stays() {
        thread_local! {
            static OPENER: std::cell::Cell<Option<std::thread::JoinHandle<()>>> =
                const { std::cell::Cell::new(None) };
        }
        let t = tempfile::tempdir().unwrap();
        let _bin = TempBin::at(t.path());
        let dir = settled_while(t.path(), |leased, copy| {
            let copy = copy.to_path_buf();
            OPENER.set(Some(std::thread::spawn(move || {
                fs::write(copy, "mine").unwrap();
            })));
            until("the open waits for the lease", || {
                fcntl(leased, libc::F_SETLEASE, libc::F_WRLCK).is_err()
            });
        });
        OPENER.take().unwrap().join().unwrap();
        assert_eq!(fs::read_to_string(dir.join("a.txt")).unwrap(), "mine");
    }

    #[test]
    fn an_erase_cut_off_after_its_move_is_ended_or_undone_by_the_next_sweep() {
        type Since = fn(&Path) -> Option<File>;
        type Left = &'static [(&'static str, &'static str)];
        let write = |aside: &Path| {
            fs::write(aside, "mine").unwrap();
            None
        };
        let table: [(&str, Since, Left); 5] = [
            ("nothing", |_| None, &[]),
            ("the copy was changed", write, &[("a.txt", "mine")]),
            (
                "it was another file that was moved",
                |aside| {
                    let other = aside.with_file_name("other");
                    fs::write(&other, "copy").unwrap();
                    fs::rename(other, aside).unwrap();
                    None
                },
                &[("a.txt", "copy")],
            ),
            (
                "a program opened the copy",
                |aside| Some(File::open(aside).unwrap()),
                &[("a.txt", "copy")],
            ),
            (
                "the copy was changed and another file saved as it",
                |aside| {
                    fs::write(aside, "mine").unwrap();
                    fs::write(aside.with_file_name("a.txt"), "saved").unwrap();
                    None
                },
                &[("a (2).txt", "mine"), ("a.txt", "saved")],
            ),
        ];
        for (since, happens, left) in table {
            let t = tempfile::tempdir().unwrap();
            let _bin = TempBin::at(t.path());
            let base = t.path().join("archives");
            make_base(&base).unwrap();
            let dir = make_scratch(&base, &format!("{HELD_PREFIX}XXXXXX"), &Store::Cache).unwrap();
            let docs = dir.folder("docs");
            docs.file("a.txt", "copy");
            finish(&dir).unwrap();
            settled_clock();
            let ino = fs::metadata(docs.join("a.txt")).unwrap().ino();
            let aside = docs.join(format!("{ASIDE}{ino}"));
            fs::rename(docs.join("a.txt"), &aside).unwrap();
            let program = happens(&aside);
            sweep_at(&base, DAY, later(HOUR)).unwrap();
            drop(program);
            let mut found: Vec<_> = (fs::read_dir(&docs).into_iter().flatten().flatten())
                .map(|e| (e.file_name(), fs::read_to_string(e.path()).unwrap()))
                .collect();
            found.sort();
            let left: Vec<_> = (left.iter())
                .map(|(name, text)| (OsString::from(name), text.to_string()))
                .collect();
            assert_eq!(found, left, "{since}");
            assert_eq!(dir.exists(), !left.is_empty(), "{since}: the folder");
            assert!(!t.path().join("Trash").exists(), "{since}: nothing is binned");
        }
    }

    #[test]
    fn a_copy_is_erased_where_there_are_no_leases_and_stays_where_one_is_refused() {
        for (errno, let_go_of, two_days_on) in [
            (libc::EINVAL, Erased, Erased),
            (libc::EAGAIN, Stays, Binned),
            (libc::EACCES, Stays, Binned),
        ] {
            let t = tempfile::tempdir().unwrap();
            let _bin = TempBin::at(t.path());
            let base = t.path().join("archives");
            make_base(&base).unwrap();
            let dir = make_scratch(&base, &format!("{HELD_PREFIX}XXXXXX"), &Store::Cache).unwrap();
            let at = Path::new("a.txt");
            fill(&dir, at, Holds::Copy, Mark::Recorded);
            REFUSED.set(Some(errno));
            sweep_at(&base, DAY, later(HOUR)).unwrap();
            assert_eq!(fate(t.path(), &dir, at, "copy"), let_go_of, "{errno}");
            sweep_at(&base, DAY, later(2 * DAY)).unwrap();
            assert_eq!(fate(t.path(), &dir, at, "copy"), two_days_on, "{errno}");
            REFUSED.set(None);
        }
        let again = io::Error::from_raw_os_error(libc::EAGAIN);
        assert!(no_leases(&again, Some(0x6969)), "NFS says it of any file");
        assert!(!no_leases(&again, Some(0x9123_683e)), "btrfs of an open one");
    }

    #[test]
    fn a_lease_waits_for_a_file_about_to_be_closed_and_ends_with_its_holder() {
        let t = tempfile::tempdir().unwrap();
        let path = t.file("a.txt", "copy");
        let open = || File::open(&path).unwrap();
        let held = open();
        assert!(Closed::of(open(), Instant::now()).is_err(), "it is open");
        let closing = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            drop(held);
        });
        let ours = open();
        // As a child forked meanwhile has it.
        let _child = ours.try_clone().unwrap();
        let closed = Closed::of(ours, Instant::now() + reprisebus::testbus::CEILING).unwrap();
        closing.join().unwrap();
        let write = || {
            let mut how = File::options();
            std::os::unix::fs::OpenOptionsExt::custom_flags(&mut how, libc::O_NONBLOCK);
            how.write(true).open(&path)
        };
        assert!(write().is_err(), "an open waits for the lease");
        drop(closed);
        write().expect("the lease ends");
    }

    #[test]
    fn a_lease_taken_back_meanwhile_does_not_count_even_when_it_would_be_granted_again() {
        let t = tempfile::tempdir().unwrap();
        let path = t.file("a.txt", "copy");
        let closed = Closed::of(File::open(&path).unwrap(), Instant::now()).unwrap();
        assert!(closed.still());
        // As the kernel does to a holder that stalls longer than lease-break-time.
        fcntl(&closed.file, libc::F_SETLEASE, libc::F_UNLCK).unwrap();
        assert!(!closed.still());
    }

    #[test]
    fn a_binned_file_comes_back_to_documents_and_one_put_back_in_a_scratch_folder_is_never_erased()
    {
        let documents = crate::places::user_dir("DOCUMENTS", "Documents").unwrap();
        for prefix in ["", HELD_PREFIX] {
            let t = tempfile::tempdir().unwrap();
            let _bin = TempBin::at(t.path());
            let base = t.path().join("archives");
            make_base(&base).unwrap();
            let dir = make_scratch(&base, &format!("{prefix}XXXXXX"), &Store::Cache).unwrap();
            let name = "saved by the archive sweep test.txt";
            fill(&dir, Path::new(name), Holds::Edited, Mark::Recorded);
            let record = fs::read(record_of(&dir)).unwrap();
            sweep_at(&base, DAY, later(2 * DAY)).unwrap();
            assert!(!dir.exists());
            let binned = t.path().join("Trash/files").join(name);
            let mut item = trashed(&binned).unwrap();
            assert_eq!(item.original, documents.join(name));
            let folder =
                crate::trash::real(&item.original).unwrap().parent().map(Path::to_path_buf);
            assert_eq!(item.folder, folder);

            // As a Restore of an item binned from the folder itself does, the record of the folder
            // that went still there.
            item.original = dir.join(name);
            fs::create_dir(&dir).unwrap();
            restore(&item).unwrap();
            fs::write(record_of(&dir), record).unwrap();
            sweep_at(&base, DAY, later(HOUR)).unwrap();
            let back = fs::read_to_string(dir.join(name));
            assert_eq!(back.unwrap(), "mine", "it stays its day");
            sweep_at(&base, DAY, later(2 * DAY)).unwrap();
            let again = fs::read_to_string(&binned);
            assert_eq!(again.unwrap(), "mine", "and goes to the bin again");
        }
    }

    #[test]
    fn a_folder_a_program_made_is_as_old_as_the_newest_change_in_it() {
        let t = tempfile::tempdir().unwrap();
        let _bin = TempBin::at(t.path());
        let dir = t.path().join("copy-a");
        dir.file("project/deep/a.txt", "old");
        settled_clock();
        let between = SystemTime::now();
        settled_clock();
        dir.file("project/deep/a.txt", "mine");
        settle(&dir, between, Instant::now());
        let kept = fs::read_to_string(dir.join("project/deep/a.txt"));
        assert_eq!(kept.unwrap(), "mine");
        settle(&dir, later(1), Instant::now());
        let binned = t.path().join("Trash/files/project/deep/a.txt");
        assert_eq!(fs::read_to_string(binned).unwrap(), "mine");
        assert!(!dir.exists());
    }

    #[test]
    fn what_the_bin_refuses_stays() {
        let t = tempfile::tempdir().unwrap();
        let _bin = TempBin::at(t.path());
        // A file where the trash folder would be made.
        t.file("Trash", "");
        let base = t.path().join("archives");
        make_base(&base).unwrap();
        let dir = make_scratch(&base, "XXXXXX", &Store::Cache).unwrap();
        fill(&dir, Path::new("a.txt"), Holds::Edited, Mark::Recorded);
        for days in [2, 4] {
            sweep_at(&base, DAY, later(days * DAY)).unwrap();
            let kept = fs::read_to_string(dir.join("a.txt"));
            assert_eq!(kept.unwrap(), "mine");
        }
        assert!(record_of(&dir).exists());
    }

    #[test]
    fn a_finished_folder_is_not_recorded_again() {
        let t = tempfile::tempdir().unwrap();
        let dir = make_scratch(t.path(), "XXXXXX", &Store::Cache).unwrap();
        dir.file("a.txt", "copy");
        finish(&dir).unwrap();
        settled_clock();
        dir.file("a.txt", "mine");
        let record = Wrote::of(&dir);
        finish(&dir).unwrap();
        assert_eq!(Wrote::of(&dir), record, "an edit is not taken for a copy");
    }

    #[test]
    fn a_folder_whose_mark_cannot_be_read_is_not_told_finished() {
        let t = tempfile::tempdir().unwrap();
        let dir = make_scratch(t.path(), "XXXXXX", &Store::Cache).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o300)).unwrap();
        assert!(finish(&dir).is_err());
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(unfinished(&dir).unwrap(), "a sweep would erase an edit there");
    }

    #[test]
    fn a_record_reads_back_whole() {
        let t = tempfile::tempdir().unwrap();
        let dir = make_scratch(t.path(), "XXXXXX", &Store::Cache).unwrap();
        fs::create_dir_all(dir.join("folder a/b")).unwrap();
        for name in ["folder a/line\nbreak 1 2 3 4 5 6 7", "folder ", " 7"] {
            fs::write(dir.join(name), name).unwrap();
        }
        finish(&dir).unwrap();
        let mut wrote = Wrote::default();
        wrote.add(&dir, Path::new("")).unwrap();
        assert_eq!(wrote.0.len(), 5);
        assert_eq!(Wrote::of(&dir), Some(wrote));
    }
}
