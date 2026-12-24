//! `flock(2)` locks that let go before their file closes: a child forked meanwhile shares the open
//! file till its exec, which `scope::hold` can put off for seconds, so a close alone keeps the lock
//! that long.

use std::fs::File;
use std::io;
use std::os::fd::AsRawFd;

#[derive(Debug)]
pub(crate) struct Locked(File);

impl Locked {
    /// `file`, which this process holds a `flock` on.
    pub(crate) fn new(file: File) -> Locked {
        Locked(file)
    }

    /// `how` is `LOCK_SH` or `LOCK_EX`. Never waits: `WouldBlock` while another holder keeps it.
    pub(crate) fn try_new(file: File, how: libc::c_int) -> io::Result<Locked> {
        flock_now(&file, how).map(|()| Locked(file))
    }

    /// [`Locked::try_new`], but held by nothing where the file system refuses every lock, as a
    /// share without a lock manager does.
    pub(crate) fn try_or_unheld(file: File, how: libc::c_int) -> io::Result<Locked> {
        match flock_now(&file, how) {
            Err(e) if refuses_locks(&e) => log::warn!("reprisefs: a file goes unheld: {e}"),
            r => r?,
        }
        Ok(Locked(file))
    }

    /// A refused one leaves the file unlocked, as flock(2) lets go of the old lock first.
    pub(crate) fn try_exclusive(&self) -> bool {
        flock_now(&self.0, libc::LOCK_EX).is_ok()
    }
}

impl std::ops::Deref for Locked {
    type Target = File;

    fn deref(&self) -> &File {
        &self.0
    }
}

impl Drop for Locked {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// NFS answers an exclusive lock on a file not open for writing with EBADF.
pub(crate) fn refuses_locks(e: &io::Error) -> bool {
    /// The kernel's own ENOTSUPP, which a share of another share lets through.
    const NOT_SUPPORTED: i32 = 524;
    let errno = e.raw_os_error();
    matches!(
        errno,
        Some(libc::ENOLCK | libc::EOPNOTSUPP | libc::EBADF | NOT_SUPPORTED)
    )
}

fn flock_now(file: &File, how: libc::c_int) -> io::Result<()> {
    #[cfg(test)]
    if let Some(errno) = tests::refused(file, how) {
        return Err(io::Error::from_raw_os_error(errno));
    }
    loop {
        // SAFETY: flock on a file descriptor `file` keeps open.
        if unsafe { libc::flock(file.as_raw_fd(), how | libc::LOCK_NB) } == 0 {
            return Ok(());
        }
        let e = io::Error::last_os_error();
        if e.kind() != io::ErrorKind::Interrupted {
            return Err(e);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;

    /// None as the error refuses only what NFS does.
    static REFUSED: Mutex<Vec<(PathBuf, Option<i32>)>> = Mutex::new(Vec::new());

    pub(super) fn refused(file: &File, how: libc::c_int) -> Option<i32> {
        let refused = REFUSED.lock().unwrap();
        let path = (!refused.is_empty())
            .then(|| std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd())))?
            .ok()?;
        let (_, errno) = refused.iter().find(|(dir, _)| path.parent() == Some(dir))?;
        // SAFETY: fcntl on a file descriptor `file` keeps open.
        let flags = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETFL) };
        let reads = flags & libc::O_ACCMODE == libc::O_RDONLY;
        errno.or_else(|| (how == libc::LOCK_EX && reads).then_some(libc::EBADF))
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
