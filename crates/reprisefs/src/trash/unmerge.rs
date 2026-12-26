//! The bin's side of an Undo that puts files back into a bin folder, as that of a Restore that merged
//! one does: the folder is listed again ([`list_again`]), then its entries move back into it.
//!
//! Everything in the bin is reached through no link, and what comes from a drive through none from
//! the drive's top.

use reprisekit::tr;
use std::ffi::{CStr, OsStr};
use std::io;
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::sync::atomic::AtomicBool;

use super::{Bins, Trashed, bin_root, folder_of, info_name, item_name, topdir_of};
use crate::bincap;
use crate::bindir::{self, BinDir, with_owner_write};
use crate::ops::LeftOut;
use crate::ops::at::{c_name, keep_open, open_at, proc_path, rename_free, stat_at, stat_fd};
use crate::undo::FileId;

/// Makes the bin folder `t` with `mode` unless it is still there as `t` lists it, and dates it now:
/// a clearing takes the oldest first. Fails while another item has its name.
pub(crate) fn list_again(t: &Trashed, mode: u32) -> io::Result<()> {
    let root = bin_root(&t.files)?;
    if drive_away(root, super::read_mount_table) {
        return Err(io::Error::new(io::ErrorKind::NotFound, tr!("undo-restore-drive-away")));
    }
    let stored = (topdir_of(root).and_then(|top| t.original.strip_prefix(top).ok()))
        .filter(|rel| !rel.as_os_str().is_empty())
        .unwrap_or(&t.original);
    let body = super::trashinfo(stored, super::now());
    let (bin, name) = (BinDir::open_made(root)?, item_name(&t.files)?);
    let there = std::fs::symlink_metadata(&t.files).is_ok_and(|m| m.is_dir());
    let _old = keep_open(&t.info);
    match there && super::check_listed(&t.files, Some(t)).is_ok() {
        true => bin.write_info(&info_name(name), &body)?,
        false => bin.make_entry(name, &body, mode).map_err(|e| match e.kind() {
            io::ErrorKind::AlreadyExists => io::Error::new(e.kind(), tr!("undo-restore-bin-taken")),
            _ => e,
        })?,
    }
    [&t.info, &t.files].into_iter().try_for_each(|made| crate::ops::sync_renamed(made, made))
}

impl Bins {
    /// The entry of a trash's `files/` that `path` lies in; None for one itself.
    pub(crate) fn entry_above<'a>(&self, path: &'a Path) -> Option<&'a Path> {
        path.ancestors().skip(1).find(|a| {
            let files = a.parent().filter(|dir| dir.ends_with("files"));
            (files.and_then(Path::parent))
                .is_some_and(|root| root == self.home || topdir_of(root).is_some())
        })
    }
}

/// Makes the folder `path` in the bin entry `files` with `mode` unless it is there.
pub(crate) fn folder_again(path: &Path, files: &Path, mode: u32) -> io::Result<()> {
    let rel = bindir::beneath(files, path).ok_or_else(bindir::outside)?;
    BinDir::open(bin_root(files)?)?.folder_in(item_name(files)?, &rel, mode).map(drop)
}

/// Over nothing, `at` while it is the item `id`; one of the two lies in the bin entry `files`.
/// Between the home bin and a drive it copies.
pub(crate) fn move_by_entry(
    (at, id): (&Path, FileId),
    (to, files): (&Path, &Path),
    stop: &AtomicBool,
) -> io::Result<LeftOut> {
    let root = bin_root(files)?;
    let bin = BinDir::open(root)?;
    let open = |path: &Path| {
        let (dir, name) = path.parent().zip(path.file_name()).ok_or_else(bindir::outside)?;
        let dir = match bindir::beneath(files, dir) {
            Some(rel) => bin.folder_in(item_name(files)?, &rel, 0o700)?,
            None => folder_of(root, dir)?,
        };
        Ok::<_, io::Error>((dir, c_name(name)?))
    };
    let ((from, name), (into, leaf)) = (open(at)?, open(to)?);
    // Held, so an item that takes the name meanwhile is told from it by its id.
    let held = open_at(from.as_fd(), &name, libc::O_PATH | libc::O_NOFOLLOW)?;
    let is_held = |st: libc::stat| {
        stat_fd(held.as_fd()).is_ok_and(|h| (h.st_dev, h.st_ino) == (st.st_dev, st.st_ino))
    };
    let st = stat_fd(held.as_fd())?;
    if (st.st_dev, st.st_ino) != id {
        return Err(bindir::changed());
    }
    #[cfg(test)]
    bindir::before_move();
    let in_bin = if to.starts_with(files) { &into } else { &from };
    with_owner_write(in_bin.as_fd(), || {
        match bin_rename((from.as_fd(), &name), (into.as_fd(), &leaf)) {
            Err(e) if e.raw_os_error() == Some(libc::EXDEV) => {
                if topdir_of(root).is_some() {
                    return Err(bindir::other_drive());
                }
                let to = proc_path(into.as_fd()).join(to.file_name().unwrap_or_default());
                return super::move_whole_until(at, &to, stop);
            }
            moved => moved?,
        }
        if !stat_at(into.as_fd(), &leaf).is_ok_and(is_held) {
            rename_free(into.as_fd(), &leaf, from.as_fd(), &name)?;
            return Err(bindir::changed());
        }
        crate::ops::sync_renamed(at, to).map(|()| LeftOut::default())
    })
    .inspect(|_| bincap::gone(files))
}

/// Whether `root` is a drive's trash and its drive is not mounted. Asks the mount table: a bind
/// mount's top has its parent's device, and an idle automount's top one of its own.
pub(super) fn drive_away(root: &Path, table: impl FnOnce() -> Vec<u8>) -> bool {
    topdir_of(root).is_some_and(|top| {
        // The table is read after the trash is reached, which brings an automount's drive up.
        std::fs::symlink_metadata(root).is_err() && super::nothing_mounted_at(&table(), top)
    })
}

/// Moves `h` to `leaf` in `folder`, over nothing, and drops its record.
pub(super) fn put_back(h: &Trashed, folder: BorrowedFd, leaf: &CStr) -> io::Result<()> {
    let bin = BinDir::open(bin_root(&h.files)?)?;
    let name = item_name(&h.files)?;
    bin_rename((bin.files_fd()?, &c_name(name)?), (folder, leaf))?;
    let to = proc_path(folder).join(OsStr::from_bytes(leaf.to_bytes()));
    super::restored_from_drive(&bin, h, &to)
}

/// [`rename_free`] that tests fail with [`super::CROSS_MOUNTS`].
fn bin_rename(from: (BorrowedFd, &CStr), to: (BorrowedFd, &CStr)) -> io::Result<()> {
    #[cfg(test)]
    if super::CROSS_MOUNTS.get() {
        return Err(io::Error::from_raw_os_error(libc::EXDEV));
    }
    rename_free(from.0, from.1, to.0, to.1)
}
