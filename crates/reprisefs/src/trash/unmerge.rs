//! The Undo of a Restore that merged a bin folder into the folder holding its name, one entry at
//! a time ([`crate::undo::Undoable::Merged`]).
//!
//! Nothing moves until every check holds: the entry under the folder is the one that landed there,
//! reached through no link from the folder's parent (from the drive's top for a drive's trash); the
//! file it replaced is still listed in the bin as it went there; the bin opens as a trash. The
//! entry then goes into the bin folder (made again under its record with the modes the merge saw,
//! or numbered beside an unrelated item), and the replaced file into its place, both by
//! `renameat2(RENAME_NOREPLACE)` between open folders. A replaced file that cannot follow takes the
//! entry back out again, so a step ends as it was before the Restore or as after it. A check that
//! fails for good leaves the step where it is and says why ([`Stays`]); any other failure is an
//! error, and the step stays on the history to try again, as it does while the drive of a drive's
//! trash is not mounted. A bin folder made read-only since takes the entry with owner write for the
//! moment it moves.

use reprisekit::tr;
use std::ffi::{CStr, CString, OsStr, OsString};
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use super::{Trashed, bin_root, deletion_date, info_name, item_name, original_path, topdir_of};
use crate::bincap;
use crate::bindir::{BinDir, open_beneath, with_owner_write};
use crate::ops::at::{c_name, c_path, cwd, open_dir, rename_free, stat_at};
use crate::undo::{Changed, MergeStep, MergedFrom, Since, Undoable, Walk};

#[cfg(test)]
thread_local! {
    /// Tests: runs with the merge's folder once a step's checks held, before anything moves.
    pub(crate) static CHECKED: std::cell::Cell<Option<fn(&Path)>> =
        const { std::cell::Cell::new(None) };
    /// Tests: the entry's move into the bin fails as crossing drives (`EXDEV`).
    pub(crate) static ENTRY_CROSSES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The most entries one Restore's merge records for its Undo. Past it the merge records none, so
/// that one merge never pushes older entries out of the history's size cap.
pub const MERGE_UNDO_MAX: usize = 1024;

/// The Undo steps of `t`'s merge, which did `did`, sharing one [`MergedFrom`]; `None` past
/// [`MERGE_UNDO_MAX`].
pub(super) fn steps(t: &Trashed, did: crate::ops::Restored) -> Option<Vec<Undoable>> {
    if did.steps.len() > MERGE_UNDO_MAX {
        log::warn!(
            "trash: the restore of {} merged {} entries, more than {MERGE_UNDO_MAX}: it cannot be undone",
            t.original.display(),
            did.steps.len()
        );
        return None;
    }
    let mut bin = t.clone();
    let undated = bin.deleted.is_none();
    // Every step lists a folder it makes again with the same record.
    bin.deleted.get_or_insert_with(super::now);
    let modes = (did.modes.into_iter())
        .filter(|(dir, _)| (did.steps.iter()).any(|(rel, _)| rel != dir && rel.starts_with(dir)))
        .collect();
    let from = Arc::new(MergedFrom {
        bin,
        undated,
        mode: did.mode,
        modes,
    });
    let steps = (did.steps.into_iter())
        .map(|(rel, step)| Undoable::Merged {
            from: from.clone(),
            rel,
            step,
        })
        .collect();
    Some(steps)
}

/// Why an Undo of a merge left an entry where it found it for good.
#[derive(Debug)]
pub(crate) enum Stays {
    /// It changed since it landed, or could not be read then ([`Changed`]).
    Changed(io::Error),
    Gone,
    /// A folder on the way to it was moved or deleted since.
    FolderGone,
    /// The folder named, on the way to it, is a link or a file now.
    NotAFolder(String),
    /// The file it replaced is no longer in the Recycle Bin.
    HeldGone,
    /// An item holds the name the replaced file goes back to.
    Taken,
    /// An item holds its name in the folder in the Recycle Bin.
    BinTaken,
    OtherDrive,
    /// The Recycle Bin is gone, or on a drive no longer this user's.
    BinGone,
    /// A move back failed and so did taking the entry out again: both stay in the bin.
    Failed,
}

impl std::fmt::Display for Stays {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&match self {
            Stays::Changed(e) => e.to_string(),
            Stays::Gone => tr!("undo-restore-why-gone"),
            Stays::FolderGone => tr!("undo-restore-why-folder-gone"),
            Stays::NotAFolder(name) => tr!("undo-not-a-folder", name = name.as_str()),
            Stays::HeldGone => tr!("undo-restore-why-held-gone"),
            Stays::Taken => tr!("undo-restore-why-taken"),
            Stays::BinTaken => tr!("undo-restore-why-bin-taken"),
            Stays::OtherDrive => tr!("undo-restore-why-other-drive"),
            Stays::BinGone => tr!("undo-restore-why-bin-gone"),
            Stays::Failed => tr!("undo-restore-why-failed"),
        })
    }
}

/// How the Undo of one merged entry ended.
#[derive(Debug)]
pub(crate) enum Unmerged {
    /// The entry is back in the bin folder and the file it replaced in its place.
    Back,
    /// Nothing moved; `held` when the file it replaced stays in the bin too.
    Stays { why: Stays, held: bool },
    /// The entry is back in the bin folder, but the file it replaced stays there as well.
    HeldStays(Stays),
}

/// Reverse the step `step` of the merge `from` at `rel` under its folder (see the module). An
/// error leaves everything as it found it.
pub(crate) fn unmerge(
    from: &MergedFrom,
    rel: &Path,
    step: &MergeStep,
    since: Since,
) -> io::Result<Unmerged> {
    let mut parts = (rel.components())
        .map(|c| match c {
            Component::Normal(n) => c_name(n),
            _ => Err(io::ErrorKind::InvalidInput.into()),
        })
        .collect::<io::Result<Vec<_>>>()?;
    let leaf = parts.pop().ok_or(io::ErrorKind::InvalidInput)?;
    let root = bin_root(&from.bin.files)?;
    if drive_away(root, super::read_mount_table) {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            tr!("undo-restore-drive-away"),
        ));
    }
    let at = from.bin.original.join(rel);
    let held = step.held();
    if let Some(h) = held
        && !still_binned(h)?
    {
        return stays(Stays::HeldGone, false);
    }
    let held_stays = held.is_some();
    let folder = match open_folder(&from.bin.original, topdir_of(root), &parts)? {
        Ok(fd) => fd,
        Err(why) => return stays(why, held_stays),
    };
    let landed = match step {
        MergeStep::Binned(h) => {
            return match put_back(h, folder.as_fd(), &leaf)? {
                Ok(()) => Ok(Unmerged::Back),
                Err(why) => stays(why, true),
            };
        }
        MergeStep::Came { landed: None, .. } => {
            return stays(Stays::Changed(Changed::error(&at, since, true)), held_stays);
        }
        MergeStep::Came {
            landed: Some(l), ..
        } => *l,
    };
    match stat_at(folder.as_fd(), &leaf) {
        Ok(st) if (st.st_dev, st.st_ino) == landed.id => {}
        Ok(_) => {
            return stays(
                Stays::Changed(Changed::error(&at, since, false)),
                held_stays,
            );
        }
        Err(e) if e.raw_os_error() == Some(libc::ENOENT) => return stays(Stays::Gone, held_stays),
        Err(e) => return Err(e),
    }
    let now = match crate::undo::contents_at(folder.as_fd(), &leaf, Walk::UntilCancel) {
        Err(e) if e.kind() == io::ErrorKind::Interrupted => return Err(e),
        now => now.ok(),
    };
    if now != Some(landed.contents) {
        return stays(
            Stays::Changed(Changed::error(&at, since, false)),
            held_stays,
        );
    }
    #[cfg(test)]
    if let Some(then) = CHECKED.get() {
        then(&from.bin.original);
    }

    let bin = match open_bin(root)? {
        Ok(bin) => bin,
        Err(why) => return stays(why, held_stays),
    };
    let Some((name, made)) = bin_folder(&bin, root, from)? else {
        return stays(Stays::BinTaken, held_stays);
    };
    let mut dirs = Vec::new();
    let into = match bin.folder_in(&name, &parts, |i| from.mode_of(&prefix(rel, i)), &mut dirs) {
        Ok(fd) => fd,
        Err(e) => {
            undo_made(&bin, &name, made, &dirs);
            return match e.raw_os_error() {
                Some(libc::ELOOP | libc::ENOTDIR) => stays(Stays::BinTaken, held_stays),
                _ => Err(e),
            };
        }
    };
    let undo_made = || undo_made(&bin, &name, made, &dirs);
    let out = || {
        with_owner_write(into.as_fd(), || {
            rename(into.as_fd(), &leaf, folder.as_fd(), &leaf)
        })
    };
    let moved = with_owner_write(into.as_fd(), || {
        move_in(folder.as_fd(), &leaf, into.as_fd(), &leaf)
    });
    if let Err(e) = moved {
        undo_made();
        return match e.raw_os_error() {
            Some(libc::EEXIST) => stays(Stays::BinTaken, held_stays),
            Some(libc::EXDEV) => stays(Stays::OtherDrive, held_stays),
            _ => Err(e),
        };
    }
    // An item swapped in between the check and the rename goes back out.
    if !stat_at(into.as_fd(), &leaf).is_ok_and(|st| (st.st_dev, st.st_ino) == landed.id) {
        if let Err(e) = out() {
            log::warn!(
                "trash: an item that took {} stays in the bin: {e}",
                at.display()
            );
        }
        undo_made();
        return stays(
            Stays::Changed(Changed::error(&at, since, false)),
            held_stays,
        );
    }
    bincap::gone(&root.join("files").join(&name));
    let Some(h) = held else {
        return Ok(Unmerged::Back);
    };
    let why = match put_back(h, folder.as_fd(), &leaf) {
        Ok(Ok(())) => return Ok(Unmerged::Back),
        Ok(Err(why)) => Ok(why),
        Err(e) => Err(e),
    };
    // The replaced file stays in the bin, so the entry takes its place again.
    match out() {
        Ok(()) => {
            undo_made();
            bincap::gone(&root.join("files").join(&name));
            match why? {
                Stays::HeldGone => stays(Stays::HeldGone, false),
                why => stays(why, true),
            }
        }
        Err(e) => {
            log::warn!(
                "trash: {} went back to the bin, and so did the file it replaced: {e}",
                at.display()
            );
            Ok(Unmerged::HeldStays(why.unwrap_or(Stays::Failed)))
        }
    }
}

fn stays(why: Stays, held: bool) -> io::Result<Unmerged> {
    Ok(Unmerged::Stays { why, held })
}

/// Whether `root` is a drive's trash whose drive is not mounted now: the trash cannot be reached,
/// and the mount table `table` returns holds no drive at its top (no line, or an idle automount's
/// autofs). By the table, since a bind mount's top has its parent's device and an autofs point has
/// a device of its own.
pub(super) fn drive_away(root: &Path, table: impl FnOnce() -> Vec<u8>) -> bool {
    topdir_of(root).is_some_and(|top| {
        // The table is read after the trash is reached, which brings an automount's drive up.
        std::fs::symlink_metadata(root).is_err()
            && super::fs_on_top_in(&table(), top).is_none_or(|fs| fs == "autofs")
    })
}

/// The trash at `root` with its `files` and `info` ([`BinDir::open_made`]); [`Stays::BinGone`]
/// when the trash is gone, a link or a file, or not this user's.
fn open_bin(root: &Path) -> io::Result<Result<BinDir, Stays>> {
    match BinDir::open_made(root) {
        Ok(bin) if bin.whole() => Ok(Ok(bin)),
        Ok(_) => Ok(Err(Stays::BinGone)),
        Err(e) => match (e.raw_os_error(), e.kind()) {
            (Some(libc::ENOENT | libc::ENOTDIR | libc::ELOOP), _) => Ok(Err(Stays::BinGone)),
            // A drive's trash refused as not this user's, or a link or a file.
            (None, io::ErrorKind::PermissionDenied) => Ok(Err(Stays::BinGone)),
            _ => Err(e),
        },
    }
}

/// `rel`'s first `i + 1` folders.
fn prefix(rel: &Path, i: usize) -> PathBuf {
    rel.components().take(i + 1).collect()
}

/// Whether `h` is still in the bin, listed as it went there.
fn still_binned(h: &Trashed) -> io::Result<bool> {
    if std::fs::symlink_metadata(&h.files).is_err() {
        return Ok(false);
    }
    match super::trashed(&h.files) {
        Ok(now) => Ok((&now.original, now.deleted) == (&h.original, h.deleted)),
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::InvalidData
            ) =>
        {
            Ok(false)
        }
        Err(e) => Err(e),
    }
}

/// The folder `parts` under the folder `dir`, through no link from `dir`'s parent, which is reached
/// as any path is, or from the drive's `top` through no link on a drive's trash; why not, when it
/// is gone or a link or a file now.
fn open_folder(
    dir: &Path,
    top: Option<&Path>,
    parts: &[CString],
) -> io::Result<Result<OwnedFd, Stays>> {
    let (Some(parent), Some(name)) = (dir.parent(), dir.file_name()) else {
        return Err(io::ErrorKind::InvalidInput.into());
    };
    let opened = match top {
        Some(top) => open_beneath(top, parent),
        None => open_dir(cwd(), &c_path(parent)?, true),
    };
    let mut at = match opened {
        Ok(fd) => fd,
        Err(e) => {
            return match (e.raw_os_error(), e.kind()) {
                (Some(libc::ENOENT), _) => Ok(Err(Stays::FolderGone)),
                // `open_beneath` refuses a link or a file on the way as InvalidData.
                (Some(libc::ELOOP | libc::ENOTDIR), _) | (None, io::ErrorKind::InvalidData) => {
                    Ok(Err(Stays::NotAFolder(bincap::label(parent))))
                }
                // A drive mounted over a folder on the way hides the folder for good.
                (None, io::ErrorKind::CrossesDevices) => Ok(Err(Stays::FolderGone)),
                _ => Err(e),
            };
        }
    };
    let mut path = parent.to_path_buf();
    for part in std::iter::once(c_name(name)?).chain(parts.iter().cloned()) {
        path.push(OsStr::from_bytes(part.as_bytes()));
        at = match open_dir(at.as_fd(), &part, false) {
            Ok(fd) => fd,
            Err(e) => {
                return match e.raw_os_error() {
                    Some(libc::ENOENT) => Ok(Err(Stays::FolderGone)),
                    Some(libc::ELOOP | libc::ENOTDIR) => {
                        Ok(Err(Stays::NotAFolder(bincap::label(&path))))
                    }
                    _ => Err(e),
                };
            }
        };
    }
    Ok(Ok(at))
}

/// The bin folder's entry in `bin` at `root`, and whether this made it: the one listed by its
/// record, its folder made again when the record lost it, or a new one under the first free name
/// listed as it was, with its mode. None when the record is ours but its name holds no folder.
fn bin_folder(
    bin: &BinDir,
    root: &Path,
    from: &MergedFrom,
) -> io::Result<Option<(OsString, bool)>> {
    let b = &from.bin;
    let top = topdir_of(root);
    let stored = (top.and_then(|top| b.original.strip_prefix(top).ok()))
        .filter(|rel| !rel.as_os_str().is_empty())
        .unwrap_or(&b.original);
    let body = super::trashinfo(stored, b.deleted.unwrap_or_else(super::now));
    let ours = |text: &str| {
        let date = deletion_date(text);
        let dated = b.deleted.is_some() && date == b.deleted;
        text == body
            || ((dated || (from.undated && date.is_none()))
                && original_path(text, top.or(root.parent())).as_ref() == Some(&b.original))
    };
    let stem = item_name(&b.files)?;
    for name in super::stems(stem) {
        let made = match bin.read_info(&info_name(&name)) {
            Ok(text) if ours(&text) => match bin.stat(&name) {
                Some(st) if st.st_mode & libc::S_IFMT == libc::S_IFDIR => false,
                Some(_) => return Ok(None),
                // The record of a folder made again lost it to a crash: make it now.
                None => match bin.make_folder(&name, from.mode) {
                    Ok(()) => true,
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                    Err(e) => return Err(e),
                },
            },
            Ok(_) => continue,
            Err(e) if e.raw_os_error() == Some(libc::ELOOP) => continue,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                if bin.stat(&name).is_some() {
                    continue;
                }
                match bin.make_entry(&name, &body, from.mode) {
                    Ok(()) => true,
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                    Err(e) => return Err(e),
                }
            }
            Err(e) => return Err(e),
        };
        return Ok(Some((name, made)));
    }
    unreachable!("numbered never ends")
}

/// Remove the folders made for a step that did not move, then the bin folder when it made that.
fn undo_made(bin: &BinDir, name: &OsStr, made: bool, dirs: &[(OwnedFd, CString)]) {
    for (parent, part) in dirs.iter().rev() {
        let _ = crate::bindir::with_owner_write(parent.as_fd(), || {
            crate::ops::unlink_at(parent.as_fd(), part, libc::AT_REMOVEDIR)
        });
    }
    if made {
        let _ = bin.drop_entry(name);
    }
}

/// Move `h` from its bin to `leaf` in `folder`, then drop its record; why not, when it cannot go
/// for good.
pub(super) fn put_back(
    h: &Trashed,
    folder: BorrowedFd,
    leaf: &CStr,
) -> io::Result<Result<(), Stays>> {
    let bin = BinDir::open(bin_root(&h.files)?)?;
    let name = item_name(&h.files)?;
    match put_rename(bin.files_fd()?, &c_name(name)?, folder, leaf) {
        Ok(()) => {}
        Err(e) => {
            return match e.raw_os_error() {
                Some(libc::EEXIST) => Ok(Err(Stays::Taken)),
                Some(libc::EXDEV) => Ok(Err(Stays::OtherDrive)),
                Some(libc::ENOENT) => Ok(Err(Stays::HeldGone)),
                _ => Err(e),
            };
        }
    }
    if let Err(e) = bin.unlink_info(&info_name(name)) {
        log::warn!(
            "trash: left the record of {} behind: {e}",
            h.files.display()
        );
    }
    bincap::gone(&h.files);
    Ok(Ok(()))
}

fn rename(from_dir: BorrowedFd, from: &CStr, to_dir: BorrowedFd, to: &CStr) -> io::Result<()> {
    rename_free(from_dir, from, to_dir, to)
}

/// [`rename`] of the entry into the bin, which tests make cross drives with [`ENTRY_CROSSES`].
fn move_in(
    from_dir: BorrowedFd,
    from: &CString,
    to_dir: BorrowedFd,
    to: &CString,
) -> io::Result<()> {
    #[cfg(test)]
    if ENTRY_CROSSES.get() {
        return Err(io::Error::from_raw_os_error(libc::EXDEV));
    }
    rename(from_dir, from, to_dir, to)
}

/// [`rename`] of a file out of the bin, which tests make cross drives with
/// [`super::CROSS_MOUNTS`].
fn put_rename(from_dir: BorrowedFd, from: &CStr, to_dir: BorrowedFd, to: &CStr) -> io::Result<()> {
    #[cfg(test)]
    if super::CROSS_MOUNTS.get() {
        return Err(io::Error::from_raw_os_error(libc::EXDEV));
    }
    rename(from_dir, from, to_dir, to)
}
