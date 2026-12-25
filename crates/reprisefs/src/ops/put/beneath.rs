//! A drive Recycle Bin folder's Restore merge ([`super::merge_restoring`]) stays on that drive: the
//! bin folder opens from its trash's `files/`, the folder holding its name from the drive's top, and
//! every entry moves by `renameat2(RENAME_NOREPLACE)` between open folders, so a folder swapped for a
//! link during the merge takes nothing off the drive.

use super::{Drive, Folder, Merging};
use crate::bindir::{BinDir, open_beneath};
use crate::ops::PutError;
use crate::ops::at::{c_name, open_dir, rename_free, stat_fd};
use crate::ops::left::LeftOut;
use crate::replace::Seen;
use std::collections::BTreeMap;
use std::ffi::CStr;
use std::io;
use std::os::fd::{AsFd, BorrowedFd};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

/// Merge the bin folder `src` of the drive trash at `root` into `dest` under the drive's `top`, as
/// [`super::merge_restoring`] does. Fails before anything moves when `dest` cannot be reached from
/// `top` through folders alone on its drive, or the bin folder cannot be opened.
pub(super) fn merge(
    (src, dest): (&Path, &Path),
    (root, top): (&Path, &Path),
    files: &BTreeMap<PathBuf, Seen>,
    stop: &AtomicBool,
    run: &mut Merging,
) -> Result<Opened, PutError> {
    let dest_fd = open_beneath(top, dest)?;
    let bin = BinDir::open(root)?;
    let files_fd = bin.files_fd()?;
    let name = c_name(src.file_name().unwrap_or_default())?;
    let src_fd = open_dir(files_fd, &name, false)?;
    let id = stat_fd(src_fd.as_fd())?;
    run.drive = Some(Drive { root: root.to_path_buf(), dev: stat_fd(dest_fd.as_fd())?.st_dev });
    let from = Folder { fd: src_fd.as_fd(), shown: src };
    let into = Folder { fd: dest_fd.as_fd(), shown: dest };
    let gone = Some((files_fd, name.as_c_str(), (id.st_dev, id.st_ino)));
    Ok(super::merge_held((from, gone), into, true, (files, Path::new("")), stop, run))
}

/// The merge's own result, once both folders opened.
pub(super) type Opened = Result<LeftOut, PutError>;

/// `name` from the folder `from` into the folder `to`, under the same name and never over an item;
/// `path` names it in `to`. Both folders are on the merge's drive, so `EXDEV` means a drive mounted
/// on the way, as a bind mount of the same device.
pub(super) fn move_in(
    from: BorrowedFd,
    to: BorrowedFd,
    name: &CStr,
    path: &Path,
) -> io::Result<LeftOut> {
    rename_free(from, name, to, name).map(|()| LeftOut::default()).map_err(|e| {
        match e.raw_os_error() {
            Some(libc::EXDEV) => crate::ops::mounts::mount_root_error(path),
            _ => e,
        }
    })
}
