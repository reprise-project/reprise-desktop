//! `flock(2)` locks that let go before their file closes. A child forked meanwhile shares the open
//! file till its exec, which `scope::hold` can put off for seconds on a kernel without
//! `close_range`, so a close alone keeps the lock that long; an unlock through any copy of the
//! open file lets go for all of them.

use std::fs::File;
use std::io;
use std::os::fd::AsRawFd;

/// `file` under a `flock` this process took on it, unlocked when dropped.
#[derive(Debug)]
pub(crate) struct Locked(File);

impl Locked {
    /// `file`, which this process holds a `flock` on.
    pub(crate) fn new(file: File) -> Locked {
        Locked(file)
    }

    /// `file` under `how` (`LOCK_SH` or `LOCK_EX`) without waiting; the flock's error
    /// (`WouldBlock` while another holder keeps it) otherwise.
    pub(crate) fn try_new(file: File, how: libc::c_int) -> io::Result<Locked> {
        match flock_now(&file, how) {
            true => Ok(Locked(file)),
            false => Err(io::Error::last_os_error()),
        }
    }

    /// Turns the lock exclusive without waiting: whether it was granted. A refused one leaves the
    /// file unlocked, as flock(2) lets go of the old lock first.
    pub(crate) fn try_exclusive(&self) -> bool {
        flock_now(&self.0, libc::LOCK_EX)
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

/// Takes `how` (`LOCK_SH` or `LOCK_EX`) on `file` without waiting: whether it was granted.
fn flock_now(file: &File, how: libc::c_int) -> bool {
    // SAFETY: flock on a file descriptor `file` keeps open.
    unsafe { libc::flock(file.as_raw_fd(), how | libc::LOCK_NB) == 0 }
}
