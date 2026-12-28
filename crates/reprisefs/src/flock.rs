//! `flock(2)` locks that let go before their file closes: a child forked meanwhile shares the open
//! file till its exec, which `scope::hold` can put off for seconds, so a close alone keeps the lock
//! that long. On an SMB share they hold one byte of the file ([`SHARE_BYTE`]).

use std::fs::{File, OpenOptions};
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::time::{Duration, Instant};

#[derive(Debug)]
pub struct Locked {
    file: File,
    how: How,
}

/// What a lock holds: the whole file by flock(2), or [`SHARE_BYTE`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum How {
    Whole,
    /// Gone at the server as soon as this process closes any copy of the descriptor.
    Byte,
}

/// Past the end of any file: an SMB share keeps every other descriptor, a child's copy too, from
/// the bytes that a lock covers, and flock(2) covers all of them there.
const SHARE_BYTE: i64 = 1 << 62;

impl How {
    fn of(file: &File) -> How {
        // A folder there is locked on this computer alone, and takes no lock on bytes.
        match crate::ops::unfit::on_share(file) && !file.metadata().is_ok_and(|m| m.is_dir()) {
            true => How::Byte,
            false => How::Whole,
        }
    }
}

impl Locked {
    /// `file`, which this process holds a `flock` on.
    pub(crate) fn new(file: File) -> Locked {
        Locked { file, how: How::Whole }
    }

    /// `op` is `LOCK_SH` or `LOCK_EX`. Never waits: `WouldBlock` while another holder keeps it.
    pub(crate) fn try_new(file: File, op: libc::c_int) -> io::Result<Locked> {
        let how = How::of(&file);
        lock_now(&file, op, how).map(|()| Locked { file, how })
    }

    /// [`Locked::try_new`], but held by nothing where the file system refuses every lock. An error
    /// gives the file back, to try again without a copy of it.
    pub(crate) fn try_or_unheld(file: File, op: libc::c_int) -> Result<Locked, (File, io::Error)> {
        let how = How::of(&file);
        match lock_now(&file, op, how) {
            Err(e) if refuses_locks(&e) => log::warn!("reprisefs: a file goes unheld: {e}"),
            Err(e) => return Err((file, e)),
            Ok(()) => {}
        }
        Ok(Locked { file, how })
    }

    /// A refused one leaves the file unlocked, as flock(2) lets go of the old lock first.
    pub(crate) fn try_exclusive(&self) -> bool {
        lock_now(&self.file, libc::LOCK_EX, self.how).is_ok()
    }
}

impl std::ops::Deref for Locked {
    type Target = File;

    fn deref(&self) -> &File {
        &self.file
    }
}

impl AsFd for Locked {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.file.as_fd()
    }
}

impl Drop for Locked {
    fn drop(&mut self) {
        let _ = lock_now(&self.file, libc::LOCK_UN, self.how);
    }
}

/// Takes an exclusive `flock` on `path` (made 0600 when missing), waiting up to `patience`; then
/// `WouldBlock`.
pub fn hold(path: &Path, patience: Option<Duration>) -> io::Result<Locked> {
    hold_with(path, patience, File::try_lock)
}

/// [`hold`] with a shared `flock`.
pub(crate) fn hold_shared(path: &Path, patience: Option<Duration>) -> io::Result<Locked> {
    hold_with(path, patience, File::try_lock_shared)
}

fn hold_with(
    path: &Path,
    patience: Option<Duration>,
    try_lock: fn(&File) -> Result<(), std::fs::TryLockError>,
) -> io::Result<Locked> {
    let f = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(path)?;
    let deadline = Instant::now() + patience.unwrap_or_default();
    loop {
        match try_lock(&f) {
            Ok(()) => return Ok(Locked::new(f)),
            Err(std::fs::TryLockError::Error(e)) => return Err(e),
            Err(std::fs::TryLockError::WouldBlock) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(1))
            }
            Err(std::fs::TryLockError::WouldBlock) => return Err(io::ErrorKind::WouldBlock.into()),
        }
    }
}

/// NFS answers an exclusive lock on a file not open for writing with EBADF.
pub(crate) fn refuses_locks(e: &io::Error) -> bool {
    /// The kernel's own ENOTSUPP, which a share of another share lets through.
    const NOT_SUPPORTED: i32 = 524;
    let errno = e.raw_os_error();
    matches!(errno, Some(libc::ENOLCK | libc::EOPNOTSUPP | libc::EBADF | NOT_SUPPORTED))
}

fn lock_now(file: &File, op: libc::c_int, how: How) -> io::Result<()> {
    loop {
        match try_op(file, op, how) {
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            // A server's word for a byte that another holds.
            Err(e) if how == How::Byte && e.raw_os_error() == Some(libc::EACCES) => {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            done => return done,
        }
    }
}

fn try_op(file: &File, op: libc::c_int, how: How) -> io::Result<()> {
    #[cfg(test)]
    if let Some(errno) = tests::refused(file, op, how) {
        return Err(io::Error::from_raw_os_error(errno));
    }
    let done = match how {
        // SAFETY: flock on a file descriptor `file` keeps open.
        How::Whole => unsafe { libc::flock(file.as_raw_fd(), op | libc::LOCK_NB) },
        // SAFETY: fcntl on a file descriptor `file` keeps open, and it only reads the flock.
        How::Byte => unsafe { libc::fcntl(file.as_raw_fd(), libc::F_OFD_SETLK, &share_byte(op)) },
    };
    match done {
        0 => {}
        _ => return Err(io::Error::last_os_error()),
    }
    #[cfg(test)]
    if how == How::Byte && op != libc::LOCK_UN && tests::copied(file) {
        return try_op(file, libc::LOCK_UN, how);
    }
    Ok(())
}

fn share_byte(op: libc::c_int) -> libc::flock {
    // SAFETY: an all-zero flock is a valid value.
    let mut byte: libc::flock = unsafe { std::mem::zeroed() };
    byte.l_type = match op {
        libc::LOCK_SH => libc::F_RDLCK,
        libc::LOCK_EX => libc::F_WRLCK,
        _ => libc::F_UNLCK,
    } as libc::c_short;
    byte.l_whence = libc::SEEK_SET as libc::c_short;
    (byte.l_start, byte.l_len) = (SHARE_BYTE, 1);
    byte
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::os::fd::AsFd;
    use std::path::PathBuf;
    use std::sync::Mutex;

    /// None as the error refuses only what NFS does.
    static REFUSED: Mutex<Vec<(PathBuf, Option<i32>)>> = Mutex::new(Vec::new());

    /// What a folder acts as: an SMB share, by how it is mounted, or `Silent`.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) enum Share {
        Numbered,
        /// With `nocase`: the kernel takes names that differ only in case for one.
        Nocase,
        /// The kernel has the old file in memory under its name in another case too.
        Looked,
        /// With `noserverino`: a listing numbers an open file as this computer remembers it.
        Unnumbered,
        /// An SFTP server that does not tell the type of its file system, mounted by sshfs or gvfs,
        /// which number no file in a listing.
        Silent,
        /// Lists each file with this number while its folder's times are at the epoch: an SMB share
        /// after a swap on the server itself, until something in the folder changes from here.
        Stale(u64),
        /// No share: a CD, DVD or .iso.
        Disc,
    }

    /// The folders that act as on a share.
    static SHARES: Mutex<Vec<(PathBuf, Share)>> = Mutex::new(Vec::new());

    pub(crate) fn share_of(path: &Path) -> Option<Share> {
        let dir = path.parent()?.canonicalize().ok()?;
        SHARES.lock().unwrap().iter().find(|(d, _)| *d == dir).map(|(_, share)| *share)
    }

    /// Has the folder `dir` act as on `share` from here on.
    pub(crate) fn on_share(dir: &Path, share: Share) {
        assert_eq!(dir, dir.canonicalize().unwrap());
        SHARES.lock().unwrap().push((dir.to_path_buf(), share));
    }

    pub(crate) fn path_of(file: impl AsFd) -> Option<PathBuf> {
        std::fs::read_link(crate::ops::at::proc_path(file.as_fd())).ok()
    }

    /// Whether a copy of the descriptor of `file`, which is locked, is open here: the lock stops no
    /// copy. Its close would have an SMB server let the lock go, so the lock counts as none.
    pub(super) fn copied(file: &File) -> bool {
        let path = path_of(file);
        let fds = std::fs::read_dir("/proc/self/fd").unwrap().flatten().map(|fd| fd.path());
        let mut others = fds.filter(|fd| std::fs::read_link(fd).ok() == path).filter_map(|fd| {
            let fd = fd.file_name()?.to_str()?.parse().ok()?;
            (fd != file.as_raw_fd()).then_some(fd)
        });
        others.any(|fd: i32| {
            let mut byte = share_byte(libc::LOCK_EX);
            // SAFETY: fcntl fails on a descriptor closed meanwhile, and `byte` is its to write.
            let asked = unsafe { libc::fcntl(fd, libc::F_OFD_GETLK, &mut byte) };
            asked == 0 && i32::from(byte.l_type) == libc::F_UNLCK
        })
    }

    /// The descriptors of this process that have `path` open only to write, and the others.
    pub(crate) fn opened(path: &Path) -> (Vec<PathBuf>, Vec<PathBuf>) {
        let fds = std::fs::read_dir("/proc/self/fd").unwrap().flatten().map(|fd| fd.path());
        let writes_only = |fd: &PathBuf| {
            let info = fd.to_str().unwrap().replace("/fd/", "/fdinfo/");
            let info = std::fs::read_to_string(info).unwrap_or_default();
            let flags = info.lines().find_map(|l| l.strip_prefix("flags:")).unwrap_or("0").trim();
            i32::from_str_radix(flags, 8).unwrap() & libc::O_ACCMODE == libc::O_WRONLY
        };
        fds.filter(|fd| std::fs::read_link(fd).is_ok_and(|to| to == path)).partition(writes_only)
    }

    /// An open of `path` on an SMB share after another computer put a new file there: the old one
    /// while this process has it open to read, else EINVAL while an unnumbered one is open at all.
    pub(crate) fn remembered(path: &Path) -> Option<io::Result<File>> {
        let share = share_of(path).filter(|&share| share != Share::Silent)?;
        let real = path.parent()?.canonicalize().ok()?.join(path.file_name()?);
        let gone = PathBuf::from(format!("{} (deleted)", real.display()));
        let (writing, reading) = opened(&gone);
        if let Some(old) = reading.iter().find_map(|fd| File::open(fd).ok()) {
            return Some(Ok(old));
        }
        let refused = share == Share::Unnumbered && !writing.is_empty();
        refused.then(|| Err(io::Error::from_raw_os_error(libc::EINVAL)))
    }

    /// [`remembered`] where `path` is on that kind of `share`.
    pub(crate) fn remembered_as(share: Share, path: &Path) -> Option<File> {
        (share_of(path) == Some(share)).then(|| remembered(path))??.ok()
    }

    /// The open of a file held `O_PATH` on a share: ESTALE once another has its name.
    pub(crate) fn reopened(held: &File) -> io::Result<()> {
        use std::os::unix::fs::MetadataExt;
        let Some(path) = path_of(held).filter(|path| share_of(path).is_some()) else {
            return Ok(());
        };
        crate::testfs::dead::at("reopen", &path);
        match held.metadata()?.nlink() {
            0 => Err(io::Error::from_raw_os_error(libc::ESTALE)),
            _ => Ok(()),
        }
    }

    /// The number that the folder of `path` lists it with where a share tells another one than its own.
    pub(crate) fn listed(path: &Path) -> Option<u64> {
        use std::os::unix::fs::MetadataExt;
        match share_of(path)? {
            Share::Numbered | Share::Nocase | Share::Looked | Share::Disc => None,
            Share::Unnumbered => Some(remembered(path)?.ok()?.metadata().ok()?.ino()),
            Share::Silent => Some(0xffff_ffff),
            Share::Stale(old) => (path.parent()?.metadata().ok()?.mtime() == 0).then_some(old),
        }
    }

    /// The answer of `fstatfs` where `file`, or the folder itself, is on a share, else None.
    pub(crate) fn type_on_share(file: impl AsFd) -> Option<io::Result<u64>> {
        let path = path_of(file)?;
        let errno = match share_of(&path).or_else(|| share_of(&path.join("entry")))? {
            Share::Silent => libc::EOPNOTSUPP,
            Share::Disc => return Some(Ok(libc::ISOFS_SUPER_MAGIC as u64)),
            _ if path.exists() => return Some(Ok(crate::ops::unfit::SERVED[0])),
            _ => libc::ENOENT,
        };
        Some(Err(io::Error::from_raw_os_error(errno)))
    }

    pub(super) fn refused(file: &File, op: libc::c_int, how: How) -> Option<i32> {
        let answer = type_on_share(file).and_then(Result::err);
        if how == How::Whole && answer.is_some_and(|e| e.kind() == io::ErrorKind::NotFound) {
            return Some(libc::EACCES);
        }
        let refused = REFUSED.lock().unwrap();
        let path = (!refused.is_empty()).then(|| path_of(file))??;
        let (_, errno) = refused.iter().find(|(dir, _)| path.parent() == Some(dir))?;
        // SAFETY: fcntl on a file descriptor `file` keeps open.
        let flags = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETFL) };
        let reads = flags & libc::O_ACCMODE == libc::O_RDONLY;
        errno.or_else(|| (op == libc::LOCK_EX && reads).then_some(libc::EBADF))
    }

    /// Has every lock on a file of the folder `dir` refused with `errno` while the guard lives, or
    /// without one an exclusive lock on a file not open for writing, as NFS does.
    pub(crate) fn refuse(dir: &Path, errno: Option<i32>) -> impl Drop + use<> {
        struct Refuses(PathBuf);
        impl Drop for Refuses {
            fn drop(&mut self) {
                REFUSED.lock().unwrap().retain(|(d, _)| *d != self.0);
            }
        }
        let dir = dir.canonicalize().unwrap();
        REFUSED.lock().unwrap().push((dir.clone(), errno));
        Refuses(dir)
    }
}
