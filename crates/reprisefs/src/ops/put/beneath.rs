//! A drive Recycle Bin folder's Restore merge ([`super::merge_restoring`]), walked by descriptor:
//! the bin folder from its trash's `files/`, the folder holding its name from the drive's top, and
//! each folder inside both through no link and on that drive. Every entry moves by
//! `renameat2(RENAME_NOREPLACE)` between open folders, so a folder swapped for a link during the
//! merge takes nothing off the drive.

use super::{Entry, MAX_DEPTH, Merging, declined, merge_entry, stopped_part, too_deep};
use crate::bindir::{BinDir, open_beneath};
use crate::ops::at::{c_name, open_dir, rename_free, stat_at, stat_fd};
use crate::ops::left::{LeftOut, Why};
use crate::ops::{PutError, entries_at, unlink_at};
use crate::replace::Seen;
use crate::trash::Bins;
use crate::undo::{Landed, MergeStep};
use std::collections::BTreeMap;
use std::ffi::{CStr, OsStr};
use std::io;
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

/// An open folder and the path it was opened as, which names it in the steps, logs and prompts.
#[derive(Clone, Copy)]
struct Dir<'a> {
    fd: BorrowedFd<'a>,
    path: &'a Path,
}

/// Merge the bin folder `src` of the drive trash at `root` into `dest` under the drive's `top`, as
/// [`super::merge_restoring`] does, each replaced file going to that trash. Fails before anything
/// moves when `dest` cannot be reached from `top` through folders alone on its drive, or the bin
/// folder cannot be opened.
pub(super) fn merge(
    (src, dest): (&Path, &Path),
    (root, top): (&Path, &Path),
    (files, bins): (&BTreeMap<PathBuf, Seen>, &Bins),
    stop: &AtomicBool,
    run: &mut Merging,
) -> Result<Opened, PutError> {
    let dest_fd = open_beneath(top, dest)?;
    let bin = BinDir::open(root)?;
    let files_fd = bin.files_fd()?;
    let name = c_name(src.file_name().unwrap_or_default())?;
    let src_fd = open_dir(files_fd, &name, false)?;
    let dev = stat_fd(dest_fd.as_fd())?.st_dev;
    let walk = Walk {
        root,
        bins,
        dev,
        files,
        stop,
    };
    let merged = walk.merge(
        (
            Dir {
                fd: src_fd.as_fd(),
                path: src,
            },
            (files_fd, &name),
        ),
        Dir {
            fd: dest_fd.as_fd(),
            path: dest,
        },
        Path::new(""),
        run,
    );
    Ok(merged)
}

/// The merge's own result, once both folders opened.
pub(super) type Opened = Result<LeftOut, PutError>;

/// What every folder of one merge shares.
struct Walk<'a> {
    root: &'a Path,
    bins: &'a Bins,
    dev: libc::dev_t,
    files: &'a BTreeMap<PathBuf, Seen>,
    stop: &'a AtomicBool,
}

impl Walk<'_> {
    /// [`super::merge_into`] of `src` (in the folder `src_at`, which removes it once empty) into
    /// `dest`, `rel` the path under the top.
    fn merge(
        &self,
        (src, src_at): (Dir, (BorrowedFd, &CStr)),
        dest: Dir,
        rel: &Path,
        run: &mut Merging,
    ) -> Result<LeftOut, PutError> {
        if rel.components().count() >= MAX_DEPTH {
            return Err(too_deep().into());
        }
        let mut names: Vec<_> = entries_at(src.fd)?.into_iter().map(|(n, _)| n).collect();
        names.sort();
        let os = |n: &std::ffi::CString| OsStr::from_bytes(n.as_bytes()).to_os_string();
        let rest = |from: usize| names[from..].iter().map(os);
        let (mut kept, mut left) = (false, LeftOut::default());
        for (i, entry) in names.iter().enumerate() {
            if let Err(e) = run.go_on(self.stop) {
                return stopped_part(run, self.stop, left, rest(i), e.into());
            }
            let name = PathBuf::from(os(entry));
            let (from, under) = (src.path.join(&name), rel.join(&name));
            let one = |run: &mut Merging| self.one(src, dest, entry, &under, run);
            let merged = merge_entry(run, self.stop, &from, &name, one);
            // One that lands steps as it is looked at there ([`landed_at`]).
            if matches!(&merged, Entry::Merged(_, true) | Entry::Skipped(_)) {
                crate::progress::step();
            }
            #[cfg(test)]
            crate::testfs::slow::crawl(&from);
            match merged {
                Entry::Merged(out, stays) => {
                    left.absorb(&name, out);
                    kept |= stays;
                }
                Entry::Skipped(why) => {
                    left.add(name, why);
                    kept = true;
                }
                Entry::Stopped(e) => return stopped_part(run, self.stop, left, rest(i), e),
                Entry::Declined(why) => {
                    left.add(name, why);
                    return stopped_part(run, self.stop, left, rest(i + 1), declined().into());
                }
            }
        }
        if !kept && let Err(e) = unlink_at(src_at.0, src_at.1, libc::AT_REMOVEDIR) {
            log::warn!(
                "reprisefs: merged {}, but cannot remove it: {e}",
                src.path.display()
            );
        }
        Ok(left)
    }

    /// Merge the entry `name` of `src` into `dest`: what it left out, and whether it stays in
    /// `src`.
    fn one(
        &self,
        src: Dir,
        dest: Dir,
        name: &CStr,
        under: &Path,
        run: &mut Merging,
    ) -> Result<(LeftOut, bool), PutError> {
        let is_dir = |st: &libc::stat| st.st_mode & libc::S_IFMT == libc::S_IFDIR;
        let to = dest.path.join(OsStr::from_bytes(name.to_bytes()));
        let meta = stat_at(src.fd, name)?;
        let there = match stat_at(dest.fd, name) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                move_in(src.fd, dest.fd, name, &to)?;
                let landed = landed_at(dest.fd, name, &to);
                let step = MergeStep::Came {
                    landed,
                    replaced: None,
                };
                run.restored.steps.push((under.to_path_buf(), step));
                return Ok((LeftOut::default(), false));
            }
            there => there?,
        };
        if is_dir(&meta) && is_dir(&there) {
            run.restored
                .modes
                .push((under.to_path_buf(), meta.st_mode & 0o7777));
            let inner_src = open_dir(src.fd, name, false)?;
            let inner_dest = open_dir(dest.fd, name, false)?;
            if stat_fd(inner_dest.as_fd())?.st_dev != self.dev {
                return Err(crate::ops::mounts::mount_root_error(&to).into());
            }
            let from = src.path.join(OsStr::from_bytes(name.to_bytes()));
            let left = self.merge(
                (
                    Dir {
                        fd: inner_src.as_fd(),
                        path: &from,
                    },
                    (src.fd, name),
                ),
                Dir {
                    fd: inner_dest.as_fd(),
                    path: &to,
                },
                under,
                run,
            )?;
            return Ok((left, stat_at(src.fd, name).is_ok()));
        }
        if is_dir(&meta) || is_dir(&there) {
            return Err(PutError::Occupied {
                folder: is_dir(&there),
            });
        }
        let seen = Seen::of_stat(&there);
        let answered = run.put_back.get(under).or(self.files.get(under));
        if !answered.is_some_and(|s| s.still_as(Some(seen))) {
            log::info!("reprisefs: merge keeps {}", to.display());
            return Ok((run.unreplaced(under, answered.is_some()), true));
        }
        let id = (there.st_dev, there.st_ino);
        let erases = run.gone.contains(under);
        let held = match erases {
            true => (self.bins).hold_beneath(self.root, (dest.fd, name), &to, id)?,
            false => (self.bins).trash_beneath(self.root, (dest.fd, name), &to, id)?,
        };
        #[cfg(test)]
        if let Some(then) = super::AFTER_BINNING.get() {
            then(&to, self.stop);
        }
        let steps = &mut run.restored.steps;
        match move_in(src.fd, dest.fd, name, &to) {
            Ok(()) if erases => {
                crate::trash::erase_held(&held);
                run.restored.gone = true;
                Ok((LeftOut::default(), false))
            }
            Ok(()) => {
                let step = MergeStep::Came {
                    landed: landed_at(dest.fd, name, &to),
                    replaced: Some(held),
                };
                steps.push((under.to_path_buf(), step));
                Ok((LeftOut::default(), false))
            }
            // Taken again since it went to the bin: what came in stays.
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                steps.push((under.to_path_buf(), MergeStep::Binned(held)));
                let mut left = LeftOut::default();
                left.add(PathBuf::new(), Why::Taken);
                Ok((left, true))
            }
            Err(e) => match crate::trash::put_back_beneath(&held, &e, dest.fd, name) {
                Ok(()) => {
                    let now = stat_at(dest.fd, name).ok().map(|st| Seen::of_stat(&st));
                    run.took_back(under.to_path_buf(), seen, now);
                    Err(e.into())
                }
                Err(stays) => {
                    steps.push((under.to_path_buf(), MergeStep::Binned(held)));
                    let mut left = LeftOut::default();
                    left.add(PathBuf::new(), Why::Failed(stays));
                    Ok((left, true))
                }
            },
        }
    }
}

/// `name` from the folder `from` into the folder `to`, under the same name and never over an item;
/// `path` names it in `to`. Both folders are on the merge's drive, so `EXDEV` means a drive mounted
/// on the way, as a bind mount of the same device.
fn move_in(from: BorrowedFd, to: BorrowedFd, name: &CStr, path: &Path) -> io::Result<()> {
    rename_free(from, name, to, name).map_err(|e| match e.raw_os_error() {
        Some(libc::EXDEV) => crate::ops::mounts::mount_root_error(path),
        _ => e,
    })
}

/// [`crate::undo::landed`] of `name` in `dir`, known as `path`, its id read through `dir`. None when
/// `path` no longer leads to it (a folder on the way swapped for a link), so nothing off the drive
/// is read.
fn landed_at(dir: BorrowedFd, name: &CStr, path: &Path) -> Option<Landed> {
    let st = stat_at(dir, name).ok()?;
    let id = (st.st_dev, st.st_ino);
    if crate::undo::file_id(path) != Some(id) {
        return None;
    }
    Some(Landed {
        id,
        contents: crate::undo::contents_at(dir, name, crate::undo::Walk::ToEnd).ok()?,
    })
}
