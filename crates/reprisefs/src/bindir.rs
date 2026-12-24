//! A trash's folders reached by descriptor, no link followed: every listing, erase and purge in
//! a Recycle Bin goes through [`BinDir`], a drive item's Restore through [`restore_beneath`], and a
//! drive folder's Restore merge into the folder [`open_beneath`] opens.

use crate::flock::Locked;
use crate::ops::Mount;
use crate::ops::at::{c_name, c_path, cwd, open_at, open_dir, rename_free, stat_at, stat_fd};
use crate::progress::Meter;
use std::ffi::{CStr, OsStr, OsString};
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

/// The most of a `.trashinfo` read: a record is a path and a date.
const INFO_MAX: u64 = 64 * 1024;

const EXFAT_SUPER_MAGIC: libc::__fsword_t = 0x2011_BAB0;

/// The most of a `directorysizes` read: a line per trashed folder.
const SIZES_MAX: u64 = 1024 * 1024;

/// Where file managers keep what they are erasing out of a trash.
const EXPUNGED: &CStr = c"expunged";

/// Which delete brought an entry of a trash's `files/` there. Every delete writes a record of its
/// own before its item takes the name, and nothing writes to one later, so another record stands
/// for another delete, of the same file too. The record's inode does not count: ext4 gives a freed
/// one to the next file, and FAT numbers a file anew once the kernel forgot it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrival {
    Recorded {
        dev: libc::dev_t,
        written: (libc::time_t, libc::c_long),
        len: libc::off_t,
    },
    /// An item without a record is told by itself. One written to meanwhile reads as another.
    Bare(crate::bincap::Id),
}

/// One of a trash's `files/` and `info/`.
enum Sub {
    Missing,
    Dir(OwnedFd),
    /// A link, a file, or on a drive a folder of another user's: never entered.
    Stray,
}

/// The folder `name` of the trash open as `root`, through no link; [`Sub::Stray`] also for one of
/// another owner or on another mount than the trash.
fn own_sub(root: BorrowedFd, name: &CStr) -> io::Result<Sub> {
    let sub = match open_dir(root, name, false) {
        Err(e) if e.raw_os_error() == Some(libc::ENOENT) => return Ok(Sub::Missing),
        Err(e) if matches!(e.raw_os_error(), Some(libc::ELOOP | libc::ENOTDIR)) => {
            return Ok(Sub::Stray);
        }
        sub => sub?,
    };
    let (of, st) = (stat_fd(root)?, stat_fd(sub.as_fd())?);
    let own = st.st_uid == of.st_uid && Mount::with(sub.as_fd(), &st) == Mount::with(root, &of);
    Ok(if own { Sub::Dir(sub) } else { Sub::Stray })
}

/// A trash opened from its drive's top, or the home trash by its path, links and all. A drive
/// trash opens only as a real `.Trash-$uid` of this user's or `$uid` in a real sticky `.Trash`.
pub(crate) struct BinDir {
    root: OwnedFd,
    files: Sub,
    info: Sub,
}

impl BinDir {
    /// Fails with `NotFound` when there is no trash at `root`.
    pub(crate) fn open(root: &Path) -> io::Result<BinDir> {
        // SAFETY: getuid has no failure mode.
        let uid = unsafe { libc::getuid() };
        let drive = crate::trash::topdir_of(root);
        let root_fd = match drive {
            Some(top) => open_drive_root(top, root, uid)?,
            None => open_dir(cwd(), &c_path(root)?, true)?,
        };
        let sub = |name: &CStr| match open_dir(root_fd.as_fd(), name, drive.is_none()) {
            Ok(fd) if drive.is_none() || stat_fd(fd.as_fd())?.st_uid == uid => Ok(Sub::Dir(fd)),
            Ok(_) => Ok(Sub::Stray),
            Err(e) if e.raw_os_error() == Some(libc::ENOENT) => Ok(Sub::Missing),
            Err(e) if matches!(e.raw_os_error(), Some(libc::ELOOP | libc::ENOTDIR)) => {
                Ok(Sub::Stray)
            }
            Err(e) => Err(e),
        };
        Ok(BinDir {
            files: sub(c"files")?,
            info: sub(c"info")?,
            root: root_fd,
        })
    }

    /// The names in `files/`. An error is no empty folder: a record is orphaned only by a whole list.
    pub(crate) fn files(&self) -> io::Result<Vec<OsString>> {
        names(&self.files)
    }

    pub(crate) fn infos(&self) -> Vec<OsString> {
        names(&self.info).unwrap_or_default()
    }

    /// `files/NAME`'s `lstat`.
    pub(crate) fn stat(&self, name: &OsStr) -> Option<libc::stat> {
        let Sub::Dir(fd) = &self.files else {
            return None;
        };
        stat_at(fd.as_fd(), &c_name(name).ok()?).ok()
    }

    /// Which arrival `files/NAME` is now; `NotFound` when it is gone.
    pub(crate) fn arrival(&self, name: &OsStr) -> io::Result<Arrival> {
        match self.record_arrival(&crate::trash::info_name(name)) {
            // A name too long for a record has none.
            Err(e) if matches!(e.raw_os_error(), Some(libc::ENOENT | libc::ENAMETOOLONG)) => {
                let st = stat_at(self.files_fd()?, &c_name(name)?)?;
                Ok(Arrival::Bare(crate::bincap::id(&st)))
            }
            recorded => recorded,
        }
    }

    /// The arrival that the record `info/RECORD` stands for.
    pub(crate) fn record_arrival(&self, record: &OsStr) -> io::Result<Arrival> {
        let Sub::Dir(fd) = &self.info else {
            return Err(io::Error::from_raw_os_error(libc::ENOENT));
        };
        let st = stat_at(fd.as_fd(), &c_name(record)?)?;
        Ok(Arrival::Recorded {
            dev: st.st_dev,
            written: (st.st_mtime, st.st_mtime_nsec),
            len: st.st_size,
        })
    }

    /// Erase `files/NAME` as [`crate::ops::erase_at`] does; `path` names it for the mount checks.
    pub(crate) fn erase(&self, name: &OsStr, path: &Path, meter: Option<&Meter>) -> io::Result<()> {
        let Sub::Dir(fd) = &self.files else {
            return Err(io::ErrorKind::NotFound.into());
        };
        crate::ops::erase_at(fd.as_fd(), &c_name(name)?, path, meter)
    }

    /// Remove `info/NAME`, a file or a link, never a folder.
    pub(crate) fn unlink_info(&self, name: &OsStr) -> io::Result<()> {
        let Sub::Dir(fd) = &self.info else {
            return Err(io::ErrorKind::NotFound.into());
        };
        crate::ops::unlink_at(fd.as_fd(), &c_name(name)?, 0)
    }

    /// Keeps every other clearing of this trash off, in any process, until dropped; `WouldBlock`
    /// while one runs.
    pub(crate) fn clear_alone(&self) -> io::Result<Locked> {
        let root = open_dir(self.root.as_fd(), c".", false)?;
        Locked::try_new(root.into(), libc::LOCK_EX)
    }

    /// Takes `files/NAME` out of the bin before its erase, while it is the item `is` knows: into
    /// `expunged/`, then its record goes. No list, Restore, Undo or Empty looks in that folder, so
    /// they find the item whole or not at all. Its name there, for [`BinDir::erase_aside`].
    pub(crate) fn set_aside(
        &self,
        name: &OsStr,
        is: impl FnOnce(&libc::stat) -> bool,
    ) -> io::Result<OsString> {
        let (from, files) = (c_name(name)?, self.files_fd()?);
        make_dir(self.root.as_fd(), EXPUNGED, 0o700)?;
        let expunged = self.expunged()?;
        // Held, so an item that takes the name meanwhile is told from it by its id.
        let held = open_at(files, &from, libc::O_PATH | libc::O_NOFOLLOW)?;
        if !is(&stat_fd(held.as_fd())?) {
            return Err(changed());
        }
        #[cfg(test)]
        clearing_at(ClearingStep::Found);
        let to = expunged.as_fd();
        let (aside, at) = loop {
            let aside = aside_name(name);
            let at = c_name(&aside)?;
            match rename_free(files, &from, to, &at) {
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                moved => break moved.map(|()| (aside, at))?,
            }
        };
        let id = |st: libc::stat| (st.st_dev, st.st_ino);
        if stat_at(to, &at).ok().map(id) != stat_fd(held.as_fd()).ok().map(id) {
            rename_free(to, &at, files, &from)?;
            return Err(changed());
        }
        #[cfg(test)]
        clearing_at(ClearingStep::Moved);
        // Left behind, it names nothing: no list shows it, and an Empty takes it.
        if let Err(e) = self.unlink_info(&crate::trash::info_name(name))
            && e.kind() != io::ErrorKind::NotFound
        {
            log::warn!("trash: left the record of {} behind: {e}", name.display());
        }
        #[cfg(test)]
        clearing_at(ClearingStep::Unlisted);
        Ok(aside)
    }

    /// Erases what is `aside` as far as it goes ([`crate::ops::erase_wholly_at`]).
    pub(crate) fn erase_aside(&self, aside: &OsStr) -> io::Result<()> {
        #[cfg(test)]
        clearing_at(ClearingStep::Erasing);
        crate::ops::erase_wholly_at(self.expunged()?.as_fd(), &c_name(aside)?)
    }

    /// Erases everything that is still aside; what stays, with why. For the one that
    /// [`BinDir::clear_alone`] lets.
    pub(crate) fn erase_left_aside(&self) -> Vec<(OsString, io::Error)> {
        let left = (self.expunged()).map_or_else(
            |_| Vec::new(),
            |fd| names(&Sub::Dir(fd)).unwrap_or_default(),
        );
        (left.into_iter())
            .filter_map(|aside| self.erase_aside(&aside).err().map(|e| (aside, e)))
            .collect()
    }

    fn expunged(&self) -> io::Result<OwnedFd> {
        match own_sub(self.root.as_fd(), EXPUNGED)? {
            Sub::Dir(fd) => Ok(fd),
            Sub::Missing => Err(io::ErrorKind::NotFound.into()),
            Sub::Stray => Err(io::Error::other(
                "the trash's expunged is a link, a file, a mount or another user's folder",
            )),
        }
    }

    /// `info/NAME`'s text, a regular file only.
    pub(crate) fn read_info(&self, name: &OsStr) -> io::Result<String> {
        let Sub::Dir(fd) = &self.info else {
            return Err(io::ErrorKind::NotFound.into());
        };
        #[cfg(test)]
        INFO_READS.set(INFO_READS.get() + 1);
        let flags = libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY;
        let file = std::fs::File::from(open_at(fd.as_fd(), &c_name(name)?, flags)?);
        let bytes = crate::ops::read_opened(&file, INFO_MAX)?;
        String::from_utf8(bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
    }

    /// Unlink a `files`, `info` or `expunged` that is a link or a file, and the `directorysizes`
    /// cache. A stray folder of another user's stays.
    pub(crate) fn clear_strays(&self) -> io::Result<()> {
        let expunged = own_sub(self.root.as_fd(), EXPUNGED).unwrap_or(Sub::Missing);
        let subs = [
            (c"files", &self.files),
            (c"info", &self.info),
            (EXPUNGED, &expunged),
        ];
        for (name, sub) in subs {
            if matches!(sub, Sub::Stray) {
                match crate::ops::unlink_at(self.root.as_fd(), name, 0) {
                    Err(e) if e.raw_os_error() == Some(libc::EISDIR) => {
                        log::warn!("trash: left a {name:?} folder that is not this user's");
                    }
                    r => r?,
                }
            }
        }
        match crate::ops::unlink_at(self.root.as_fd(), c"directorysizes", 0) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            r => r,
        }
    }

    /// The `directorysizes` cache's bytes, a regular file only; `None` when it is missing, a
    /// link, too big or unreadable.
    pub(crate) fn read_sizes(&self) -> Option<Vec<u8>> {
        let flags = libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY;
        let fd = open_at(self.root.as_fd(), c"directorysizes", flags).ok()?;
        crate::ops::read_opened(&std::fs::File::from(fd), SIZES_MAX).ok()
    }

    /// Replace `directorysizes` with `bytes` through a fresh temp file and a rename, which
    /// replaces a link there and never writes through it.
    pub(crate) fn write_sizes(&self, bytes: &[u8]) -> io::Result<()> {
        let tmp = write_temp(self.root.as_fd(), "directorysizes", bytes)?;
        let written = rename_over(self.root.as_fd(), &tmp, c"directorysizes");
        if written.is_err() {
            let _ = crate::ops::unlink_at(self.root.as_fd(), &tmp, 0);
        }
        written
    }

    /// [`BinDir::open`], making a missing `files` or `info` (0700) on the opened root; the root
    /// itself is never made.
    pub(crate) fn open_made(root: &Path) -> io::Result<BinDir> {
        let bin = BinDir::open(root)?;
        let mut made = false;
        for (name, sub) in [(c"files", &bin.files), (c"info", &bin.info)] {
            if matches!(sub, Sub::Missing) {
                made |= make_dir(bin.root.as_fd(), name, 0o700)?;
            }
        }
        match made {
            true => BinDir::open(root),
            false => Ok(bin),
        }
    }

    /// Make the folder `files/NAME` (with `mode`) listed by `body` as `info/NAME.trashinfo`, the
    /// record whole before it takes its name. `AlreadyExists` when either name is taken.
    pub(crate) fn make_entry(&self, name: &OsStr, body: &str, mode: u32) -> io::Result<()> {
        let (Sub::Dir(files), Sub::Dir(info)) = (&self.files, &self.info) else {
            return Err(io::ErrorKind::NotFound.into());
        };
        let (entry, record) = (c_name(name)?, c_name(&crate::trash::info_name(name))?);
        let tmp = write_temp(info.as_fd(), "trashinfo", body.as_bytes())?;
        if let Err(e) = rename_free(info.as_fd(), &tmp, info.as_fd(), &record) {
            let _ = crate::ops::unlink_at(info.as_fd(), &tmp, 0);
            return Err(e);
        }
        match make_dir(files.as_fd(), &entry, mode) {
            Ok(true) => Ok(()),
            Ok(false) => {
                let _ = crate::ops::unlink_at(info.as_fd(), &record, 0);
                Err(io::ErrorKind::AlreadyExists.into())
            }
            Err(e) => {
                let _ = crate::ops::unlink_at(info.as_fd(), &record, 0);
                Err(e)
            }
        }
    }

    /// Make the folder `files/NAME` (with `mode`) for a record that lost it; `AlreadyExists` when
    /// the name is taken.
    pub(crate) fn make_folder(&self, name: &OsStr, mode: u32) -> io::Result<()> {
        match make_dir(self.files_fd()?, &c_name(name)?, mode)? {
            true => Ok(()),
            false => Err(io::ErrorKind::AlreadyExists.into()),
        }
    }

    /// Remove the folder `files/NAME` while empty, and its record.
    pub(crate) fn drop_entry(&self, name: &OsStr) -> io::Result<()> {
        crate::ops::unlink_at(self.files_fd()?, &c_name(name)?, libc::AT_REMOVEDIR)?;
        self.unlink_info(&crate::trash::info_name(name))
    }

    /// Move `name` from the open folder `dir` into `files/` under the first of `stems` free there,
    /// its record `body` claimed first with `O_EXCL` as [`crate::trash::trash_in`] claims one; the
    /// stem it took. An item other than `id` (device and inode), which took the name since the
    /// caller looked, stays or goes back under its name and fails as [`changed`].
    pub(crate) fn take(
        &self,
        (dir, name): (BorrowedFd, &CStr),
        id: (u64, u64),
        stems: impl Iterator<Item = String>,
        body: &str,
    ) -> io::Result<String> {
        let (Sub::Dir(files), Sub::Dir(info)) = (&self.files, &self.info) else {
            return Err(io::ErrorKind::NotFound.into());
        };
        // The moved entry is compared with this held item, not with `id`: an overlay copy-up can
        // give a lower file a new id, which the held item shares; an item swapped in still differs.
        let held = open_at(dir, name, libc::O_PATH | libc::O_NOFOLLOW)?;
        let held_id = || stat_fd(held.as_fd()).map(|st| (st.st_dev, st.st_ino));
        if held_id()? != id {
            return Err(changed());
        }
        #[cfg(test)]
        before_move();
        for stem in stems {
            let record = c_name(&crate::trash::info_name(OsStr::new(&stem)))?;
            let claim = match create_new(info.as_fd(), &record) {
                Ok(fd) => fd,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            };
            let to = c_name(OsStr::new(&stem))?;
            let moved = write_record(claim.into(), body)
                .and_then(|()| rename_free(dir, name, files.as_fd(), &to));
            match moved {
                Ok(())
                    if stat_at(files.as_fd(), &to)
                        .is_ok_and(|st| held_id().ok() == Some((st.st_dev, st.st_ino))) =>
                {
                    return Ok(stem);
                }
                Ok(()) => {
                    if let Err(e) = rename_free(files.as_fd(), &to, dir, name) {
                        // Listed by its record, it can be restored from the bin.
                        log::warn!(
                            "trash: an item that took a name being binned stays in the bin: {e}"
                        );
                        return Err(changed());
                    }
                    let _ = crate::ops::unlink_at(info.as_fd(), &record, 0);
                    return Err(changed());
                }
                Err(e) => {
                    let _ = crate::ops::unlink_at(info.as_fd(), &record, 0);
                    if e.kind() != io::ErrorKind::AlreadyExists {
                        return Err(e);
                    }
                }
            }
        }
        unreachable!("stems never end")
    }

    /// The folder `parts` under `files/NAME`, opened through no link, each missing one made with
    /// the mode `mode` gives its index and noted in `made` with its parent. A folder without owner
    /// write takes one for the moment it holds a folder made in it ([`with_owner_write`]).
    pub(crate) fn folder_in(
        &self,
        name: &OsStr,
        parts: &[std::ffi::CString],
        mode: impl Fn(usize) -> u32,
        made: &mut Vec<(OwnedFd, std::ffi::CString)>,
    ) -> io::Result<OwnedFd> {
        let mut at = open_dir(self.files_fd()?, &c_name(name)?, false)?;
        for (i, part) in parts.iter().enumerate() {
            if with_owner_write(at.as_fd(), || make_dir(at.as_fd(), part, mode(i)))? {
                made.push((at.try_clone()?, part.clone()));
            }
            at = open_dir(at.as_fd(), part, false)?;
        }
        Ok(at)
    }

    /// Whether `files` and `info` are both this user's folders.
    pub(crate) fn whole(&self) -> bool {
        matches!((&self.files, &self.info), (Sub::Dir(_), Sub::Dir(_)))
    }

    pub(crate) fn files_fd(&self) -> io::Result<BorrowedFd<'_>> {
        match &self.files {
            Sub::Dir(fd) => Ok(fd.as_fd()),
            _ => Err(io::ErrorKind::NotFound.into()),
        }
    }
}

/// Move drive trash item `files` back to `dir/name` under `top`, never through a link, numbered
/// beside a taken name; `InvalidData` when `dir` is outside `top`. A failure undoes its folders.
pub(crate) fn restore_beneath(
    bin: &BinDir,
    files: &Path,
    top: &Path,
    dir: &Path,
    name: &OsStr,
) -> io::Result<PathBuf> {
    let rel = beneath(top, dir).ok_or_else(outside)?;
    let mut made = Vec::new();
    let landed = (|| {
        let at = open_steps(&c_path(top)?, &rel, Some(&mut made))?;
        restore_into(bin, files, at.as_fd(), &top.join(&rel), name)
    })();
    if landed.is_err() {
        for (parent, part) in made.iter().rev() {
            let _ = crate::ops::unlink_at(parent.as_fd(), part, libc::AT_REMOVEDIR);
        }
    }
    landed
}

/// Move drive trash item `files` to `name` in the open folder `at`, known as `dir`, numbered
/// beside a taken name; where it landed, by the folder's path now when it moved since.
pub(crate) fn restore_into(
    bin: &BinDir,
    files: &Path,
    at: BorrowedFd,
    dir: &Path,
    name: &OsStr,
) -> io::Result<PathBuf> {
    let from = c_name(files.file_name().ok_or_else(outside)?)?;
    let src = bin.files_fd()?;
    for candidate in crate::names::numbered(name, crate::names::paren) {
        let to = c_name(&candidate)?;
        match rename_free(src, &from, at, &to) {
            Ok(()) => return Ok(held_name(at, dir).join(candidate)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) if e.raw_os_error() == Some(libc::EXDEV) => return Err(other_drive()),
            Err(e) => return Err(e),
        }
    }
    unreachable!("numbered never ends")
}

/// The folder held as `at`, opened as `dir`: `dir` while that is still the folder, else the
/// kernel's name for it, as it moved since, when that names the folder.
pub(crate) fn held_name(at: BorrowedFd, dir: &Path) -> PathBuf {
    let held = stat_fd(at).ok().map(|s| (s.st_dev, s.st_ino));
    let id = |p: &Path| std::fs::metadata(p).ok().map(|m| (m.dev(), m.ino()));
    if held.is_none() || id(dir) == held {
        return dir.to_path_buf();
    }
    kernel_name(at).unwrap_or_else(|| dir.to_path_buf())
}

/// The kernel's name for the folder held as `at`, when that name still leads to it.
pub(crate) fn kernel_name(at: BorrowedFd) -> Option<PathBuf> {
    let held = stat_fd(at).ok().map(|s| (s.st_dev, s.st_ino))?;
    let here = std::fs::read_link(format!("/proc/self/fd/{}", at.as_raw_fd())).ok()?;
    let id = std::fs::metadata(&here).ok().map(|m| (m.dev(), m.ino()));
    (here.is_absolute() && id == Some(held)).then_some(here)
}

/// The folder `path` under the drive's `top`, opened from `top` one step at a time through no
/// link, file or other file system; `InvalidData` when `path` is outside `top`.
pub(crate) fn open_beneath(top: &Path, path: &Path) -> io::Result<OwnedFd> {
    let rel = beneath(top, path).ok_or_else(outside)?;
    open_steps(&c_path(top)?, &rel, None)
}

/// Open `rel` under `top` one step at a time, refusing a link, a file or another file system on
/// the way. With `made`, a missing folder is made and noted there with its parent.
fn open_steps(
    top: &CStr,
    rel: &Path,
    mut made: Option<&mut Vec<(OwnedFd, std::ffi::CString)>>,
) -> io::Result<OwnedFd> {
    // O_PATH: each step is only a dirfd, so a folder on the way needs search permission alone.
    let mut at = open_at(cwd(), top, libc::O_PATH | libc::O_DIRECTORY)?;
    let dev = stat_fd(at.as_fd())?.st_dev;
    for part in rel.components() {
        let part = c_name(part.as_os_str())?;
        if let Some(made) = made.as_deref_mut() {
            // SAFETY: `part` is NUL-terminated; mkdirat takes the umask like any new folder.
            let new = unsafe { libc::mkdirat(at.as_raw_fd(), part.as_ptr(), 0o777) } == 0;
            if !new {
                let e = io::Error::last_os_error();
                if e.raw_os_error() != Some(libc::EEXIST) {
                    return Err(e);
                }
            }
            if new {
                made.push((at.try_clone()?, part.clone()));
            }
        }
        let step = libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW;
        at = open_at(at.as_fd(), &part, step).map_err(|e| match e.raw_os_error() {
            Some(libc::ELOOP | libc::ENOTDIR) => io::Error::new(
                io::ErrorKind::InvalidData,
                reprisekit::tr!("restore-folder-not-a-folder"),
            ),
            _ => e,
        })?;
        if stat_fd(at.as_fd())?.st_dev != dev {
            return Err(other_drive());
        }
    }
    Ok(at)
}

#[cfg(test)]
thread_local! {
    /// Tests: what runs once the item going to the bin is held and checked, before it moves.
    pub(crate) static BEFORE_MOVE: std::cell::RefCell<Option<Box<dyn Fn()>>> =
        const { std::cell::RefCell::new(None) };
    /// Tests: what runs at each step of a clearing on this thread.
    pub(crate) static CLEARING: std::cell::RefCell<OnClearing> =
        const { std::cell::RefCell::new(None) };
    /// Tests: how many records [`write_record`] handed to the drive on this thread.
    pub(crate) static RECORDS_HANDED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Tests: how many records [`BinDir::read_info`] read on this thread.
    pub(crate) static INFO_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
type OnClearing = Option<Box<dyn Fn(ClearingStep)>>;

/// What a clearing did last to an item ([`CLEARING`]).
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ClearingStep {
    /// Its bin is off the list of those that wait, and no item was looked at.
    Taken,
    /// It is to go, and still whole in the bin.
    Found,
    /// It is aside, its record not gone yet.
    Moved,
    /// Its record is gone too.
    Unlisted,
    /// Its erase begins.
    Erasing,
}

#[cfg(test)]
pub(crate) fn clearing_at(step: ClearingStep) {
    CLEARING.with_borrow(|then| {
        if let Some(then) = then {
            then(step);
        }
    });
}

#[cfg(test)]
pub(crate) fn before_move() {
    BEFORE_MOVE.with_borrow(|then| {
        if let Some(then) = then {
            then();
        }
    });
}

/// What [`BinDir::take`] fails with when another item took the name it was sending to the bin.
pub(crate) fn changed() -> io::Error {
    io::Error::other(reprisekit::tr!("bin-holder-changed"))
}

pub(crate) fn other_drive() -> io::Error {
    io::Error::new(
        io::ErrorKind::CrossesDevices,
        reprisekit::tr!("restore-folder-other-drive"),
    )
}

/// `path` relative to `top` when it lies under it, named by plain steps only (no `.`, `..` or
/// root).
pub(crate) fn beneath(top: &Path, path: &Path) -> Option<PathBuf> {
    let rel = path.strip_prefix(top).ok()?;
    rel.components()
        .all(|c| matches!(c, Component::Normal(_)))
        .then(|| rel.to_path_buf())
}

pub(crate) fn outside() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        reprisekit::tr!("restore-record-outside-drive"),
    )
}

fn open_drive_root(top: &Path, root: &Path, uid: u32) -> io::Result<OwnedFd> {
    let refused = |why: String| io::Error::new(io::ErrorKind::PermissionDenied, why);
    let top_fd = open_dir(cwd(), &c_path(top)?, true)?;
    let name = c_name(root.file_name().unwrap_or_default())?;
    let own = if root.parent() == Some(top) {
        open_dir(top_fd.as_fd(), &name, false)
    } else {
        let shared = open_dir(top_fd.as_fd(), c".Trash", false).map_err(not_a_bin)?;
        if stat_fd(shared.as_fd())?.st_mode & libc::S_ISVTX == 0 {
            return Err(refused(reprisekit::tr!("drive-bin-not-sticky")));
        }
        open_dir(shared.as_fd(), &name, false)
    }
    .map_err(not_a_bin)?;
    if stat_fd(own.as_fd())?.st_uid != uid {
        return Err(refused(reprisekit::tr!("drive-bin-not-yours")));
    }
    Ok(own)
}

/// Run `f` with owner write and search added to the folder `dir` when it lacks them, its mode set
/// back after: a read-only folder in a trash gets a folder made in it or removed again.
pub(crate) fn with_owner_write<T>(
    dir: BorrowedFd,
    f: impl FnOnce() -> io::Result<T>,
) -> io::Result<T> {
    let mode = stat_fd(dir)?.st_mode & 0o7777;
    if mode & 0o300 == 0o300 {
        return f();
    }
    fchmod(dir, mode | 0o300)?;
    let done = f();
    if let Err(e) = fchmod(dir, mode) {
        log::warn!("trash: left a folder of the bin writable: {e}");
    }
    done
}

fn fchmod(fd: BorrowedFd, mode: u32) -> io::Result<()> {
    // SAFETY: `fd` is an open descriptor.
    match unsafe { libc::fchmod(fd.as_raw_fd(), mode & 0o7777) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// Make folder `name` in `dir` with exactly `mode`, past the umask and never wider than 0700 before;
/// false when the name is taken.
fn make_dir(dir: BorrowedFd, name: &CStr, mode: u32) -> io::Result<bool> {
    // SAFETY: `name` is NUL-terminated and `dir` is an open folder.
    if unsafe { libc::mkdirat(dir.as_raw_fd(), name.as_ptr(), 0o700) } != 0 {
        let e = io::Error::last_os_error();
        return match e.raw_os_error() {
            Some(libc::EEXIST) => Ok(false),
            _ => Err(e),
        };
    }
    let set = open_dir(dir, name, false).and_then(|fd| fchmod(fd.as_fd(), mode));
    if let Err(e) = set {
        let _ = crate::ops::unlink_at(dir, name, libc::AT_REMOVEDIR);
        return Err(e);
    }
    Ok(true)
}

/// Writes `body` to a new record before its item moves. The text is handed to the drive at once: a
/// file system that gives a file its place only when it writes it back (ext4, btrfs) could else keep
/// the later move and an empty record when the drive goes away. A sync of each record would take
/// fifty times as long. FAT and exFAT write a file's size on their own, later still after this call,
/// so there the record goes when the file is closed (the `flush` mount option) or with the rest.
pub(crate) fn write_record(mut record: std::fs::File, body: &str) -> io::Result<()> {
    use std::io::Write;
    record.write_all(body.as_bytes())?;
    // SAFETY: a `statfs` of zeros is a valid value for `fstatfs` to write to.
    let mut fs: libc::statfs = unsafe { std::mem::zeroed() };
    // SAFETY: `record` is open and `fs` is a live local.
    let known = unsafe { libc::fstatfs(record.as_raw_fd(), &mut fs) } == 0;
    if known && !matches!(fs.f_type, libc::MSDOS_SUPER_MAGIC | EXFAT_SUPER_MAGIC) {
        #[cfg(test)]
        RECORDS_HANDED.set(RECORDS_HANDED.get() + 1);
        // SAFETY: `record` is open; the call takes no memory. A file system without it writes the
        // record back in its own time.
        unsafe { libc::sync_file_range(record.as_raw_fd(), 0, 0, libc::SYNC_FILE_RANGE_WRITE) };
    }
    Ok(())
}

/// A new name for `files/NAME` in `expunged/`, no longer than its record's.
fn aside_name(name: &OsStr) -> OsString {
    use std::hash::{BuildHasher, Hasher};
    let tag = std::hash::RandomState::new().build_hasher().finish() as u32;
    let mut aside = match name.len() < 246 {
        true => name.to_os_string(),
        false => OsString::new(),
    };
    aside.push(format!(".{tag:08x}"));
    aside
}

/// A fresh `.STEM.TAG.tmp` in `dir` holding `bytes`, never written through a link; its name.
fn write_temp(dir: BorrowedFd, stem: &str, bytes: &[u8]) -> io::Result<std::ffi::CString> {
    use std::hash::{BuildHasher, Hasher};
    use std::io::Write;
    let (tmp, fd) = loop {
        let tag = std::hash::RandomState::new().build_hasher().finish();
        let tmp = std::ffi::CString::new(format!(".{stem}.{tag:016x}.tmp"))?;
        match create_new(dir, &tmp) {
            Ok(fd) => break (tmp, fd),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    };
    if let Err(e) = std::fs::File::from(fd).write_all(bytes) {
        let _ = crate::ops::unlink_at(dir, &tmp, 0);
        return Err(e);
    }
    Ok(tmp)
}

/// A new file `name` (0600) in `dir`, opened to write; `AlreadyExists` when the name is taken.
fn create_new(dir: BorrowedFd, name: &CStr) -> io::Result<OwnedFd> {
    let flags = libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    // SAFETY: `name` is NUL-terminated and `dir` is an open folder.
    let fd = unsafe { libc::openat(dir.as_raw_fd(), name.as_ptr(), flags, 0o600) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `fd` was just opened and is owned by nothing else.
    Ok(unsafe { <OwnedFd as std::os::fd::FromRawFd>::from_raw_fd(fd) })
}

fn rename_over(dir: BorrowedFd, from: &CStr, to: &CStr) -> io::Result<()> {
    // SAFETY: both names are NUL-terminated and `dir` is an open folder.
    match unsafe { libc::renameat(dir.as_raw_fd(), from.as_ptr(), dir.as_raw_fd(), to.as_ptr()) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

fn not_a_bin(e: io::Error) -> io::Error {
    match e.raw_os_error() {
        Some(libc::ELOOP | libc::ENOTDIR) => io::Error::new(
            io::ErrorKind::PermissionDenied,
            reprisekit::tr!("drive-bin-not-a-folder"),
        ),
        _ => e,
    }
}

fn names(sub: &Sub) -> io::Result<Vec<OsString>> {
    let Sub::Dir(fd) = sub else {
        return Ok(Vec::new());
    };
    let entries = crate::ops::entries_at(fd.as_fd())
        .inspect_err(|e| log::warn!("trash: could not list a folder of the Recycle Bin: {e}"))?;
    let name = |(n, _): (std::ffi::CString, bool)| OsString::from_vec(n.into_bytes());
    Ok(entries.into_iter().map(name).collect())
}

#[cfg(test)]
mod tests;
