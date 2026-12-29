//! Drives that a FUSE program keeps, such as an open Cryptomator vault. Some of these programs
//! answer OK to every write and close, whatever became of the bytes.

use super::at::proc_path;
use super::fileio::mount_id;
use super::mounts::mountinfo;
use crate::places::Mount;
#[cfg(test)]
use crate::progress::{FLUSH_FAULT, FlushFault, Hidden};
use std::fs::File;
use std::io::{self, Read};
use std::os::fd::{AsFd, IntoRawFd};
use std::path::Path;
use std::time::Duration;

/// These tell at the write or the close what they could not write, as gvfs does.
const TELL: [&[u8]; 5] =
    [b"fuse.sshfs", b"fuse.gocryptfs", b"fuse.mergerfs", b"fuse.bindfs", b"fuse.s3fs"];

/// How often [`let_go`] looks, at least a millisecond apart.
const LOOKS: u32 = if cfg!(test) { 10 } else { 5000 };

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
    if let Some(FlushFault::ByHandle { hidden, left }) = FLUSH_FAULT.get() {
        if hidden == Hidden::Middle {
            FLUSH_FAULT.set(Some(FlushFault::ByHandle { hidden, left: 5 << 30 }));
        }
        return Some(left);
    }
    let (total, free) = crate::places::statvfs_totals(&proc_path(file.as_fd()))?;
    (total > 0).then_some(free)
}

/// Whether a FUSE program keeps the drive of `file` and that is about full: a reason to look for
/// what was cut there, no proof.
pub(crate) fn is_full(file: impl AsFd) -> bool {
    // A write that does not fit gives the blocks back that it got: some can be left.
    kept_by(|m| m.is_program(), &file) && room(file).is_some_and(|left| left < 1 << 20)
}

/// `e`, or that the drive of `file` is full where a FUSE program says EIO for that.
pub(crate) fn full_or(e: io::Error, file: impl AsFd) -> io::Error {
    match e.raw_os_error() {
        Some(libc::EIO) if is_full(file) => io::Error::from_raw_os_error(libc::ENOSPC),
        _ => e,
    }
}

/// [`full_or`] for the folder `dir`.
pub(crate) fn full_in(e: io::Error, dir: &Path) -> io::Error {
    if e.raw_os_error() != Some(libc::EIO) {
        return e;
    }
    match File::open(dir) {
        Ok(dir) => full_or(e, dir),
        Err(_) => e,
    }
}

/// An fsync by the handle that wrote `file`: Cryptomator tells no other what it could not write.
pub(crate) fn sync_written(file: &File) -> io::Result<()> {
    let synced = crate::progress::flushing(|| crate::progress::sync_file(file));
    #[cfg(test)]
    let synced = match FLUSH_FAULT.get() {
        Some(FlushFault::ByHandle { hidden: Hidden::Error, .. }) => {
            Err(io::Error::from_raw_os_error(libc::EIO))
        }
        _ => synced,
    };
    synced.map_err(|e| full_or(e, file))
}

/// Closes the new `file` at `path`, after its [`sync_written`], where the drive [`hides`]. `tight`:
/// that was about full as the file was made.
pub(crate) fn close_written<F: AsFd>(file: F, path: &Path, tight: bool) -> io::Result<Option<F>> {
    if !hides(&file) {
        return Ok(Some(file));
    }
    // Cryptomator tells nobody that its disk took only a part of 32 KiB. The size shows most cuts.
    let suspect = tight || is_full(&file);
    let size = super::at::stat_fd(file.as_fd())?.st_size as u64;
    drop(file);
    if !suspect && let_go(path)?.is_none_or(|told| told == size) {
        return Ok(None);
    }
    match read_back(path) {
        Ok(read) if read == size => Ok(None),
        Err(e) if e.raw_os_error() != Some(libc::EIO) => Err(e),
        _ => Err(io::Error::from_raw_os_error(libc::ENOSPC)),
    }
}

/// Fails where the new `file`, which stays open, would have to be closed and read back.
pub(super) fn stays_open(file: &File) -> io::Result<()> {
    match hides(file) && is_full(file) {
        true => Err(not_sure()),
        false => Ok(()),
    }
}

fn not_sure() -> io::Error {
    super::of_entry(io::ErrorKind::Other, reprisekit::tr!("copy-not-sure"))
}

/// The size of the closed file at `path`; None while another program has it open. Until it lets go
/// Cryptomator answers from memory, with now as the time of the last access.
fn let_go(path: &Path) -> io::Result<Option<u64>> {
    #[cfg(test)]
    let hidden = match FLUSH_FAULT.get() {
        Some(FlushFault::ByHandle { hidden, .. }) => hidden,
        _ => Hidden::Nothing,
    };
    #[cfg(test)]
    if hidden == Hidden::Cut {
        let file = File::options().write(true).open(path)?;
        file.set_len(file.metadata()?.len() / 2)?;
    }
    let name = super::at::c_path(path)?;
    let mut last = None;
    for look in 0..LOOKS {
        let now = super::at::statx_now(super::at::cwd(), &name)?;
        let accessed = Some((now.stx_atime.tv_sec, now.stx_atime.tv_nsec));
        #[cfg(test)]
        let accessed = if hidden == Hidden::Open { Some((0, look)) } else { accessed };
        if std::mem::replace(&mut last, accessed) == accessed {
            return Ok(Some(now.stx_size));
        }
        if look > 0 {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    Ok(None)
}

/// The bytes that the closed file at `path` gives, read to its end once its drive has [`let_go`].
pub(crate) fn read_back(path: &Path) -> io::Result<u64> {
    if let_go(path)?.is_none() {
        return Err(not_sure());
    }
    #[cfg(test)]
    if let Some(FlushFault::ByHandle { hidden: Hidden::Middle, .. }) = FLUSH_FAULT.get() {
        return Err(io::Error::from_raw_os_error(libc::EIO));
    }
    let mut file = super::open_regular_nofollow(path)?;
    let (mut bytes, mut buf) = (0, vec![0; 1 << 18]);
    loop {
        match file.read(&mut buf).map_err(|e| full_or(e, &file))? {
            0 => return Ok(bytes),
            read => bytes += read as u64,
        }
        if !crate::progress::go_on() {
            return Err(io::ErrorKind::Interrupted.into());
        }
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
            ("fuse.mergerfs", false),
            ("fuse.bindfs", false),
            ("fuse.s3fs", false),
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
