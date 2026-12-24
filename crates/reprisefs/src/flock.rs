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
        match flock_now(&file, how) {
            true => Ok(Locked(file)),
            false => Err(io::Error::last_os_error()),
        }
    }

    /// A refused one leaves the file unlocked, as flock(2) lets go of the old lock first.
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

fn flock_now(file: &File, how: libc::c_int) -> bool {
    // SAFETY: flock on a file descriptor `file` keeps open.
    unsafe { libc::flock(file.as_raw_fd(), how | libc::LOCK_NB) == 0 }
}
