//! Drives that a FUSE program keeps, such as an open Cryptomator vault. Some of these programs
//! answer OK to every write and close, whatever became of the bytes.

use super::at::proc_path;
use super::fileio::mount_id;
use super::mounts::mountinfo;
use crate::places::Mount;
#[cfg(test)]
use crate::progress::{FLUSH_FAULT, FlushFault};
use std::fs::File;
use std::io;
use std::os::fd::{AsFd, IntoRawFd};

/// These tell at the write or the close what they could not write, as gvfs does.
const TELL: [&[u8]; 2] = [b"fuse.sshfs", b"fuse.gocryptfs"];

/// Whether a FUSE program `such` keeps the drive of the open `file`, asking it nothing. One that no
/// mount table places counts.
fn kept_by(such: fn(&Mount) -> bool, file: impl AsFd) -> bool {
    #[cfg(test)]
    if let Some(t) = super::put::FS_TYPE.get() {
        return t == crate::props::FUSE as u64;
    }
    let (Some(info), Some(id)) = (mountinfo(), mount_id(file)) else {
        return true;
    };
    crate::places::mount_by_id(&info, id).is_none_or(|m| such(&m))
}

/// Whether what the drive of `file` could not write may be told only to an fsync by the handle that
/// wrote.
pub(super) fn hides(file: impl AsFd) -> bool {
    kept_by(silent, file)
}

fn silent(m: &Mount) -> bool {
    m.is_program() && !m.is_gvfs() && !TELL.contains(&m.fs)
}

/// The bytes free on the drive of `file`; None where it does not tell its size.
fn room(file: impl AsFd) -> Option<u64> {
    #[cfg(test)]
    if let Some(FlushFault::ByHandle { left, .. }) = FLUSH_FAULT.get() {
        return Some(left);
    }
    let (total, free) = crate::places::statvfs_totals(&proc_path(file.as_fd()))?;
    (total > 0).then_some(free)
}

/// Whether a FUSE program keeps the drive of `file` and that is full, so that what another process
/// wrote there and closed may be cut.
pub(crate) fn is_full(file: impl AsFd) -> bool {
    // A full drive can have some blocks left that no write gets.
    kept_by(|m| m.is_program(), &file) && room(file).is_some_and(|left| left < 1 << 20)
}

/// `e`, or that the drive of `file` is full where a FUSE program says EIO for that.
pub(crate) fn full_or(e: io::Error, file: impl AsFd) -> io::Error {
    match e.raw_os_error() {
        Some(libc::EIO) if is_full(file) => io::Error::from_raw_os_error(libc::ENOSPC),
        _ => e,
    }
}

/// An fsync by the handle that wrote `file`: Cryptomator tells no other what it could not write,
/// and nobody when a full drive cut the last 32 KiB.
pub(crate) fn sync_written(file: &File) -> io::Result<()> {
    let synced = crate::progress::flushing(|| file.sync_all());
    #[cfg(test)]
    let synced = match FLUSH_FAULT.get() {
        Some(FlushFault::ByHandle { told: true, .. }) => {
            Err(io::Error::from_raw_os_error(libc::EIO))
        }
        _ => synced,
    };
    match synced {
        Ok(()) if hides(file) && room(file) == Some(0) => {
            Err(io::Error::from_raw_os_error(libc::ENOSPC))
        }
        Ok(()) => Ok(()),
        Err(e) => Err(full_or(e, file)),
    }
}

/// [`written_on`] the drive of `file`.
pub(crate) fn written(file: &File) -> io::Result<()> {
    written_on(hides(file), file)
}

/// An error of the writes to `file`, by the handle that wrote: sshfs and NFS tell one of the server
/// only at the close, a drive that [`hides`] it only to an fsync. A file opened anew hears nothing.
pub(super) fn written_on(hides: bool, file: &File) -> io::Result<()> {
    #[cfg(test)]
    if let Some(FlushFault::AtClose) = FLUSH_FAULT.get() {
        return Err(io::Error::from_raw_os_error(libc::EIO));
    }
    if hides {
        sync_written(file)?;
    }
    let second = file.try_clone()?.into_raw_fd();
    // SAFETY: `second` is owned here and closed once.
    match unsafe { libc::close(second) } {
        0 => Ok(()),
        _ => Err(full_or(io::Error::last_os_error(), file)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_fuse_program_that_tells_at_no_write_and_no_close_is_asked_by_an_fsync() {
        for (fs, want) in [
            ("fuse", true),
            ("fuse.rclone", true),
            ("fuse.sshfs", false),
            ("fuse.gvfsd-fuse", false),
            ("fuse.gocryptfs", false),
            ("fuseblk", false),
            ("btrfs", false),
            ("nfs4", false),
        ] {
            let line = format!("36 35 0:40 / /mnt rw,relatime shared:1 - {fs} source rw");
            let mount = crate::places::mountinfo(line.as_bytes()).next().unwrap();
            assert_eq!(silent(&mount), want, "{fs}");
        }
    }
}
