mod beneath;
mod newer;

pub use newer::{CopyNote, copy_newer};

use super::copy::{Declined, Ident, Top, copy_read, in_tree, of_entry, open_entry, same_entry};
use super::left::{LeftOut, Stayed, Why};
use super::links::{self, Elsewhere, Link};
use super::parts::Part;
use super::{
    DropOp, MAX_DEPTH, can_write, copy_dir_until, copy_new, inside, refuse_holding_mount,
    refuse_mount_point, resolved, unique_path,
};
use crate::progress::{Cause, Decision, shown_as};
use crate::replace::{Replacing, Seen};
use crate::trash::Bins;
use crate::trash::{Placed, Trashed};
use crate::undo::{FileId, MergeStep, Undoable};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{CStr, CString, OsStr, OsString};
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;

/// What a put went over, for its Undo.
#[derive(Debug, Default)]
pub struct Over {
    /// What the put did, in order, that the landed item alone does not tell: the file it went over,
    /// sent to the bin, or each step of a merge.
    pub steps: Vec<Undoable>,
    /// A folder merged, so `steps` tell all of it.
    pub merge: bool,
    /// A file it went over is gone for good, as its question said: the put cannot be undone, and
    /// nothing from before it.
    pub gone: bool,
    /// The file it sent to the bin and took back, as it is since, once the new one failed: a Retry
    /// puts the new one over it as its Yes did.
    pub back: Option<Box<Seen>>,
    /// The bin refused the file it was to replace last.
    pub refused: bool,
    /// The files it was to replace that are beside their own names, as other files hold those: each
    /// by its path, with the name it got.
    pub kept: Vec<(PathBuf, OsString)>,
}

impl Over {
    /// Whether it changed anything a history has to know of.
    pub fn did(&self) -> bool {
        self.gone || !self.steps.is_empty()
    }

    /// Notes that `src` landed at `to`, both as shown, `at` the path it is read through.
    fn landed(&mut self, (src, moving): (&Path, bool), to: &Path, at: &Path, left: &LeftOut) {
        let copied = (!moving || left.stayed == Stayed::Whole).then(|| crate::undo::landed(at));
        self.steps.push(Undoable::landed(
            (src, moving),
            to.to_path_buf(),
            false,
            crate::undo::file_id(at),
            copied.flatten(),
            left.stayed,
            None,
        ));
    }
}

/// How a put replaces a file.
pub(super) struct Replace<'a> {
    /// The file there: the path it is reached through, the one it is known by, and its id.
    pub dest: &'a Path,
    pub shown: &'a Path,
    pub expect: FileId,
    /// What its question showed: once edited it stays, and the new one goes beside it.
    pub asked: Option<Seen>,
    /// Its question said it is gone for good.
    pub gone: bool,
    /// A copy goes over it only when its source is still as it was when it was read ([`settled`]).
    pub settled: bool,
    /// Where it goes otherwise.
    pub bins: Option<&'a Bins>,
    /// The mode whose rights of the group and others a copy over it keeps to.
    pub most: Option<u32>,
}

/// The folder of the path, held open, and the name in it.
fn held_at(path: &Path) -> io::Result<(std::os::fd::OwnedFd, CString)> {
    use super::at::{c_name, c_path, cwd, open_at};
    let dir = c_path(path.parent().unwrap_or(Path::new(".")))?;
    let dir = open_at(cwd(), &dir, libc::O_PATH | libc::O_DIRECTORY)?;
    Ok((dir, c_name(path.file_name().unwrap_or_default())?))
}

/// Keeps the copy `part` to the rights of the group and others in `mode` ([`Replace::most`]).
fn narrow_part(part: &Path, mode: u32) -> io::Result<()> {
    use super::at::{c_path, cwd, open_at};
    let held = open_at(cwd(), &c_path(part)?, libc::O_PATH | libc::O_NOFOLLOW)?;
    newer::narrow(&held.into(), mode)
}

impl Replace<'_> {
    /// The bin the file goes to and the path it records, with the file's own name and not the new
    /// one's, looked up before anything moves.
    fn bin(&self) -> io::Result<(PathBuf, PathBuf)> {
        let bins = self.bins.ok_or_else(crate::trash::NoTrash::error)?;
        let (dir, name) = held_at(self.dest)?;
        let (root, from) = bins.place_for((dir.as_fd(), &name), self.shown)?;
        Ok((root, from.with_file_name(crate::trash::own_name(self.dest))))
    }

    fn step(&self, old: Trashed) -> Undoable {
        let at = self.shown.to_path_buf();
        Undoable::Binned { old, at }
    }

    /// Sends the file, whose name another has by now, from `now` to its `bin`, or removes it for
    /// good as its question said, and notes that in `over`. One that will not go for good stays
    /// there with a warning.
    fn away(
        &self,
        now: &Path,
        bin: Option<&(PathBuf, PathBuf)>,
        over: &mut Over,
    ) -> io::Result<()> {
        if self.gone {
            if let Err(e) = std::fs::remove_file(now) {
                log::warn!(
                    "reprisefs: replaced {}, but the old file stays at {}: {e}",
                    self.dest.display(),
                    now.display()
                );
            }
            over.gone = true;
            return Ok(());
        }
        let bin_it = || -> io::Result<Trashed> {
            #[cfg(test)]
            if let Some(then) = AFTER_SWAP.get() {
                then(self.shown, now)?;
            }
            let (bins, (root, from)) =
                (self.bins.zip(bin)).ok_or_else(crate::trash::NoTrash::error)?;
            let (dir, name) = held_at(now)?;
            (bins.trash_beneath(root, (dir.as_fd(), &name), from, self.expect))
                .map_err(crate::trash::off_drive)
        };
        let old = bin_it().inspect_err(|_| over.refused = true)?;
        over.steps.push(self.step(old));
        Ok(())
    }

    /// For a file system that can neither swap two files nor hold one by a second name: sends the
    /// file to its bin, while it is still the one asked about, then has `new` take the name, with
    /// nothing between the two renames. When another file held the name, or takes it in between,
    /// `new` lands beside that. A failure or a stop in between puts the old one back; one that
    /// cannot go back stays in the bin, which the error says, with its step in `over`.
    fn binned(
        &self,
        new: &Path,
        (root, from): &(PathBuf, PathBuf),
        stop: &AtomicBool,
        over: &mut Over,
    ) -> Result<(Swap, LeftOut), PutError> {
        let (dir, name) = held_at(self.dest)?;
        let beside = || {
            let dir = self.dest.parent().unwrap_or(Path::new("."));
            let name = self.dest.file_name().unwrap_or_default();
            nothing_left(Swap::Numbered(move_numbered(new, dir, name, None, stop)?.0))
        };
        let bins = self.bins.ok_or_else(crate::trash::NoTrash::error)?;
        let mut back = false;
        let put = |old: &Trashed| {
            #[cfg(test)]
            if let Some(then) = AFTER_BINNING.get() {
                then(self.shown, stop);
            }
            let Err(e) = go_on(stop).and_then(|()| crate::trash::rename_free(new, self.dest))
            else {
                return Ok(true);
            };
            if held(&e, self.dest) {
                return Ok(false);
            }
            match crate::trash::put_back_beneath(old, &e, dir.as_fd(), &name) {
                Ok(()) => {
                    back = true;
                    Err(e)
                }
                Err(stays) => Err(io::Error::new(e.kind(), stays)),
            }
        };
        let (old, landed) =
            match bins.trash_then(root, (dir.as_fd(), &name), from, self.expect, put) {
                Ok(done) => done,
                Err(_) if id_at(self.dest) != Some(self.expect) => return beside(),
                Err(e) => return Err(refused(crate::trash::off_drive(e)).into()),
            };
        if back {
            over.back = Seen::of(self.dest).map(Box::new);
        } else {
            over.steps.push(self.step(old));
        }
        match landed? {
            true => nothing_left(Swap::Replaced),
            false => beside(),
        }
    }

    /// Has `new` take the file's name ([`swap_in`]) and the file go where its question said
    /// ([`Replace::away`]).
    fn swapped(
        &self,
        new: &Path,
        moved: bool,
        stop: &AtomicBool,
        over: &mut Over,
    ) -> Result<(Swap, LeftOut), PutError> {
        let there = || id_at(self.dest) == Some(self.expect);
        // A copy to a slow drive leaves time for a save into the file.
        if there() && self.asked.is_some_and(|seen| !seen.unedited(self.dest)) {
            let dir = self.dest.parent().unwrap_or(Path::new("."));
            let name = self.dest.file_name().unwrap_or_default();
            let (name, left) = move_numbered(new, dir, name, None, stop)?;
            return Ok((Swap::Numbered(name), left));
        }
        let bin = match self.gone {
            true => None,
            false => match self.bin() {
                Err(e) if there() => return Err(refused(e).into()),
                bin => bin.ok(),
            },
        };
        let (steps, kept) = (over.steps.len(), over.kept.len());
        let done = swap_in(new, self, bin.as_ref(), moved, stop, over);
        if let Ok((Swap::Displaced(name), _)) = &done {
            over.kept.push((self.shown.to_path_buf(), name.clone()));
        }
        let by_bin = std::mem::take(&mut over.refused);
        if done.is_err() && !self.gone && over.steps.len() == steps && there() {
            over.back = Seen::of(self.dest).map(Box::new);
            if by_bin {
                return done.map_err(|e| match e {
                    PutError::Io(e) => refused(e).into(),
                    e => e,
                });
            }
        }
        if by_bin && over.kept.len() > kept {
            return done.map_err(|e| match e {
                PutError::Io(e) => refused_as(e, "beside").into(),
                e => e,
            });
        }
        done
    }
}

/// `e`, by which the bin refused a file that still has its name, saying so. What is wrong with the
/// whole drive keeps its own words.
fn refused(e: io::Error) -> io::Error {
    refused_as(e, "there")
}

/// [`refused`], the file being `there` still or `beside` the one that has its name.
fn refused_as(e: io::Error, now: &str) -> io::Error {
    if Cause::of(&e) != Cause::Item {
        return e;
    }
    let why = reprisekit::ioerr::why(&e);
    let text = reprisekit::tr!("replace-bin-refused", now = now, why = why);
    of_entry(e.kind(), text)
}

/// [`refused`] while the entry `name` of `dir` is still the file `id` the bin was to take.
pub(crate) fn refused_there(
    e: io::Error,
    (dir, name): (std::os::fd::BorrowedFd, &std::ffi::CStr),
    id: FileId,
) -> io::Error {
    match super::at::stat_at(dir, name).is_ok_and(|st| Seen::of_stat(&st).id() == id) {
        true => refused(e),
        false => e,
    }
}

/// Why [`put_in`] failed. `Display` is the sentence a host puts after
/// "Cannot move x: " in its error box ([`DropOp::failure`]).
#[derive(Debug)]
pub enum PutError {
    /// The destination folder is `src` or lies under it.
    Subfolder,
    /// A replacement that cannot go ahead: the folder being replaced
    /// holds the source, or a merge would put a file onto a folder (or
    /// a folder onto a file) somewhere in the tree. `folder`: a folder holds the name.
    Occupied {
        folder: bool,
    },
    /// A move into the folder that already holds `src`.
    SameFolder,
    /// A replacement of a file by itself: the same file under another
    /// link, or a link to the file it would replace.
    SameFile,
    /// The job made no headway for [`crate::deadline::ACTION_DEADLINE`]: a call on a drive that
    /// stopped answering.
    NotResponding,
    Io(io::Error),
}

impl std::fmt::Display for PutError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            PutError::Subfolder => {
                f.write_str("The destination folder is a subfolder of the source folder.")
            }
            PutError::Occupied { folder } => {
                let kind = if *folder { "folder" } else { "file" };
                f.write_str(&reprisekit::tr!("put-occupied", kind = kind))
            }
            PutError::SameFolder => {
                f.write_str("The source and destination file names are the same.")
            }
            PutError::SameFile => f.write_str("The source and destination are the same file."),
            PutError::NotResponding => f.write_str("The location is not responding."),
            PutError::Io(e) => f.write_str(&reprisekit::ioerr::why(e)),
        }
    }
}

impl std::error::Error for PutError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            PutError::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<io::Error> for PutError {
    fn from(e: io::Error) -> Self {
        PutError::Io(e)
    }
}

impl PutError {
    /// [`super::copy::met_in_tree`] of an io error.
    pub(crate) fn met_in_tree(&self) -> Option<(&Path, String)> {
        match self {
            PutError::Io(e) => super::copy::met_in_tree(e),
            _ => None,
        }
    }

    /// [`in_tree`] of an io error; the other kinds name no entry.
    pub(crate) fn in_tree(self, under: &Path) -> Self {
        match self {
            PutError::Io(e) => PutError::Io(in_tree(under, e)),
            other => other,
        }
    }
}

/// Whether `src` and `dir` sit on the same file system, which is what
/// decides a plain left drop: a move inside a drive, a copy between
/// drives. Anything unreadable answers "the same", the within-a-drive
/// default.
pub fn same_device(src: &Path, dir: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let of = |p: &Path| std::fs::metadata(p).ok().map(|m| m.dev());
    match (src.parent().and_then(of), of(dir)) {
        (Some(a), Some(b)) => a == b,
        _ => true,
    }
}

/// Whether `src` sits directly in `dir`, through links and `..` alike:
/// a put there is a copy beside itself, or a move that changes nothing.
pub fn same_folder(src: &Path, dir: &Path) -> bool {
    src.parent().is_some_and(|p| resolved(p) == resolved(dir))
}

/// Whether `a` and `b` are one file, through symbolic and hard links alike; false when either is
/// unreadable.
pub fn same_file(a: &Path, b: &Path) -> bool {
    a == b
        || match (std::fs::metadata(a), std::fs::metadata(b)) {
            (Ok(a), Ok(b)) => same_inode(&a, &b),
            _ => false,
        }
}

/// Whether two looks at the file system name the same file.
fn same_inode(a: &std::fs::Metadata, b: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    (a.dev(), a.ino()) == (b.dev(), b.ino())
}

/// Whether `dest` exists and is the same kind as `src` (both folders, or
/// both not, a link being none): only then can one replace the other.
fn same_kind(src: &Path, dest: &Path) -> bool {
    match (
        std::fs::symlink_metadata(src),
        std::fs::symlink_metadata(dest),
    ) {
        (Ok(a), Ok(b)) => a.is_dir() == b.is_dir(),
        _ => false,
    }
}

/// Run `put` at `dir/name`, then at "name (2)" and on (a `folder` numbers its whole name), and
/// return the name it took. A name is passed over only when `put` fails with `AlreadyExists` and
/// something (a dangling link too) is at that name ([`crate::trash::name_taken`]): an
/// `AlreadyExists` with the name free came from inside what `put` built, and would come again
/// under every name.
fn at_free_name(
    dir: &Path,
    name: &OsStr,
    folder: bool,
    mut put: impl FnMut(&Path) -> io::Result<()>,
) -> io::Result<OsString> {
    use crate::names::{numbered, numbered_folder, paren};
    let mut last = None;
    let candidates: Box<dyn Iterator<Item = OsString>> = match folder {
        true => Box::new(numbered_folder(name, paren)),
        false => Box::new(numbered(name, paren)),
    };
    for candidate in candidates.take(1000) {
        let path = dir.join(&candidate);
        match put(&path) {
            Ok(()) => return Ok(candidate),
            Err(e) if held(&e, &path) => last = Some(e),
            Err(e) => return Err(e),
        }
    }
    Err(last.expect("the loop ran"))
}

/// Whether a put at `path` failed with `e` as something holds that name.
fn held(e: &io::Error, path: &Path) -> bool {
    e.kind() == io::ErrorKind::AlreadyExists && crate::trash::name_taken(path).unwrap_or(false)
}

/// Move `src` into `dir` under `name`, or the first free numbering of it
/// when the name is taken. Each candidate is tried by the move itself, so
/// a name taken meanwhile (by another job, or by a dangling link) is
/// passed over rather than retried ([`at_free_name`]). Returns the name it took, and what a move
/// to another drive left at `src`; that move is stopped by `stop`
/// ([`crate::trash::move_whole_until`]). `link` is what link `src` says once moved, when that is not
/// its text now ([`crate::trash::move_link_until`]).
fn move_numbered(
    src: &Path,
    dir: &Path,
    name: &OsStr,
    link: Option<&Path>,
    stop: &AtomicBool,
) -> Result<(OsString, LeftOut), PutError> {
    let mut left = LeftOut::default();
    let folder = std::fs::symlink_metadata(src).is_ok_and(|m| m.is_dir());
    let name = at_free_name(dir, name, folder, |to| {
        go_on(stop)?;
        left = match link {
            Some(says) => crate::trash::move_link_until(src, to, says, stop)?,
            None => crate::trash::move_whole_until(src, to, stop)?,
        };
        Ok(())
    })?;
    Ok((name, left))
}

/// Copy `src` (a file, a folder with everything in it, or a link saying `link` once copied) into `dir`
/// under `name`, or the first free numbering of it, each candidate tried
/// by the copy itself as [`move_numbered`] tries it, built under a part name
/// ([`land_part`]). Returns the path, and what a folder copy left out.
fn copy_numbered(
    src: &Path,
    dir: &Path,
    name: &OsStr,
    link: Option<&Link>,
    stop: &AtomicBool,
) -> io::Result<(PathBuf, LeftOut)> {
    let meta = std::fs::symlink_metadata(src)?;
    let (is_dir, top) = (meta.is_dir(), Top::is(&meta));
    let mut left = LeftOut::default();
    let name = at_free_name(dir, name, is_dir, |dest| {
        go_on(stop)?;
        match link {
            Some(link) => {
                let make = |part: &Part| links::make(&link.says, part);
                land_part(dest, make, |_| Ok(()), stop)?
            }
            None if is_dir => left = copy_dir_until(src, top, dest, stop)?,
            None => land_part(dest, |part| copy_new(src, top, part), |_| Ok(()), stop)?,
        }
        Ok(())
    })?;
    Ok((dir.join(name), left))
}

/// `renameat2(a, b, flags)`.
pub(crate) fn rename2(a: &Path, b: &Path, flags: libc::c_uint) -> io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let (Ok(a), Ok(b)) = (
        std::ffi::CString::new(a.as_os_str().as_bytes()),
        std::ffi::CString::new(b.as_os_str().as_bytes()),
    ) else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "path holds a NUL",
        ));
    };
    // SAFETY: both are valid NUL-terminated paths; AT_FDCWD resolves them
    // against the working directory, as `rename` would.
    let rc = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            a.as_ptr(),
            libc::AT_FDCWD,
            b.as_ptr(),
            flags,
        )
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Whether an error says the file system has no `renameat2` flags.
pub(crate) fn unsupported(e: &io::Error) -> bool {
    matches!(e.raw_os_error(), Some(libc::EINVAL | libc::ENOSYS))
}

/// The device and inode at `path`, its link taken as a link.
fn id_at(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    #[cfg(test)]
    if LOOKS_FAIL.get() {
        return None;
    }
    std::fs::symlink_metadata(path)
        .ok()
        .map(|m| (m.dev(), m.ino()))
}

/// How putting a file over another ended.
pub(super) enum Swap {
    /// It took the other file's place.
    Replaced,
    /// What held the name was no longer the file it was meant to replace
    /// (another job put its own there): it landed under this numbered
    /// name beside it instead.
    Numbered(OsString),
    /// The same, found only after the swap (or the job stopped during it), and the swap back
    /// failed: it holds the name, and the file that held it was moved aside to this name (or kept
    /// under the temporary one, which is logged). Nothing was removed.
    Displaced(OsString),
    /// A move landed, and another client removed it or saved over it since: the move is reported,
    /// with nothing to undo.
    Overtaken,
}

#[cfg(test)]
thread_local! {
    /// Tests: make the swap back fail, as a full disk or a vanished
    /// folder would.
    pub(super) static FAIL_SWAP_BACK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Tests: make this many tries of [`keep_aside`] fail, as a server that dropped the call would.
    pub(super) static FAIL_KEEP_ASIDE: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
    /// Tests: make the rename of the replaced file back to its name in [`put_back`] fail.
    pub(super) static FAIL_PUT_BACK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Tests: make the look at `dest` in [`put_back`], once it is not the file placed, fail with
    /// `EIO`.
    pub(super) static FAIL_LOOK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Tests: the file system type [`fs_type`] gives in place of `statfs`'s.
    pub(crate) static FS_TYPE: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
    /// Tests: the birth time [`swap_in`] reads before its plain rename is another file's, as when a
    /// file made anew took the freed inode number of the one put.
    pub(super) static REBORN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Tests: a file system without `RENAME_EXCHANGE` (NFS, sshfs, CIFS).
    pub(crate) static NO_EXCHANGE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Tests: a file system without hard links (FAT, gvfs).
    pub(super) static NO_LINK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Tests: how the plain rename in [`swap_in`] answers ([`plain_rename`]).
    pub(super) static PLAIN_RENAME: std::cell::Cell<PlainRename> = const { std::cell::Cell::new(PlainRename::Answers) };
    /// Tests: every look at a path in [`id_at`] and [`went_through`] fails, as on a mount that stopped
    /// answering.
    static LOOKS_FAIL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Tests: how a plain rename answers.
#[cfg(test)]
#[derive(Clone, Copy)]
pub(super) enum PlainRename {
    Answers,
    /// It fails with `EIO` and leaves both names as they were.
    Refused,
    /// It goes through but answers `EIO`, as a server whose answer was lost does.
    AnswerLost,
    /// [`PlainRename::AnswerLost`], and the mount stays down for the looks after it.
    MountDown,
}

/// `rename(new, dest)`, the plain rename of [`swap_in`].
fn plain_rename(new: &Path, dest: &Path) -> io::Result<()> {
    #[cfg(test)]
    match PLAIN_RENAME.get() {
        PlainRename::Answers => {}
        PlainRename::Refused => return Err(io::Error::from_raw_os_error(libc::EIO)),
        lost => {
            std::fs::rename(new, dest)?;
            LOOKS_FAIL.set(matches!(lost, PlainRename::MountDown));
            return Err(io::Error::from_raw_os_error(libc::EIO));
        }
    }
    std::fs::rename(new, dest)
}

/// Whether a plain rename of `new` (`placed`) to `dest` that answered with an error went through
/// all the same (an NFS retransmit, an sshfs server that ran it): `dest` holds it and `new` is free.
fn went_through(placed: Option<Placed>, new: &Path, dest: &Path) -> bool {
    #[cfg(test)]
    if LOOKS_FAIL.get() {
        return false;
    }
    placed.is_some_and(|p| p.at(dest)) && crate::trash::name_taken(new).is_ok_and(|t| !t)
}

/// Swap `new` and `dest` back after a swap found the wrong file.
fn swap_back(new: &Path, dest: &Path) -> io::Result<()> {
    #[cfg(test)]
    if FAIL_SWAP_BACK.with(|f| f.get()) {
        return Err(io::Error::other("the swap back was made to fail"));
    }
    rename2(new, dest, libc::RENAME_EXCHANGE)
}

/// Rename `new`, a file a swap left in the wrong place, to the first free numbering of `name` in
/// `dir`, trying twice, and return that name. A rename within one drive, it takes no stop flag: a
/// job that gave up must not leave the file under a part name the next copy sweeps.
fn keep_aside(new: &Path, dir: &Path, name: &OsStr) -> Option<OsString> {
    let put = || {
        #[cfg(test)]
        if FAIL_KEEP_ASIDE.get() > 0 {
            FAIL_KEEP_ASIDE.set(FAIL_KEEP_ASIDE.get() - 1);
            return Err(io::Error::other("the try was made to fail"));
        }
        at_free_name(dir, name, false, |to| crate::trash::rename_free(new, to))
    };
    match put().or_else(|_| put()) {
        Ok(aside) => {
            log::warn!(
                "reprisefs: the file at {} is kept as {}",
                new.display(),
                dir.join(&aside).display()
            );
            Some(aside)
        }
        Err(e) => {
            log::warn!(
                "reprisefs: the file at {} cannot be renamed and stays there: {e}",
                new.display()
            );
            None
        }
    }
}

/// Put `new` (a file or link in `dest`'s folder, or with `moved` a moved source on
/// its drive) over `dest`, but only while `dest` is still the file
/// `expect` names (device and inode). The two are swapped in one
/// `RENAME_EXCHANGE`; if what came back is not `expect`, they are
/// swapped back and `new` lands numbered instead, so a file another job
/// put there meanwhile is never lost. The replaced file then goes to its `bin`, or for good
/// ([`Replace::away`]); a bin that refuses it is a reason to swap back like a stop.
///
/// Once the first swap has happened, nothing here removes either file:
/// a failed swap back leaves `new` holding the name and moves the other
/// job's file aside ([`Swap::Displaced`]).
///
/// `stop` set while the swap was out (the job gave up on it as not responding and said nothing
/// changed) swaps back, so `dest` holds what it held, and fails with `Interrupted`. A swap back
/// that brings another writer's file into `new` (one saved over `dest` while the swap was out)
/// keeps that file under a numbered name beside `dest` ([`keep_aside`]). A swap back that fails
/// removes nothing: the replaced file goes back to `dest` if that name is free (failing as
/// above), else beside it ([`Swap::Displaced`]), and the job reports its own file landed after all.
///
/// A file system without `RENAME_EXCHANGE` checks `dest` just before a
/// plain rename: a file landing in the moment between the two is the one
/// window left. The replaced file keeps a hard link beside it until the rename returns, so a stop
/// meanwhile can put it back ([`put_back`]), and that link goes to the bin. Without hard links too,
/// one for the bin goes there first ([`Replace::binned`]). A move whose folder would not let go of
/// the replaced file ([`would_stick`]) takes the same way.
fn swap_in(
    new: &Path,
    there: &Replace,
    bin: Option<&(PathBuf, PathBuf)>,
    moved: bool,
    stop: &AtomicBool,
    over: &mut Over,
) -> Result<(Swap, LeftOut), PutError> {
    let (dest, expect) = (there.dest, there.expect);
    let dir = dest.parent().unwrap_or(Path::new("."));
    let name = dest.file_name().unwrap_or_default();
    go_on(stop)?;
    let own = id_at(new);
    #[cfg(test)]
    let swapped = match NO_EXCHANGE.with(|f| f.get()) {
        _ if moved && crate::trash::CROSS_MOUNTS.get() => {
            Err(io::Error::from_raw_os_error(libc::EXDEV))
        }
        true => Err(io::Error::from_raw_os_error(libc::EINVAL)),
        false => exchange(new, dest, moved),
    };
    #[cfg(not(test))]
    let swapped = exchange(new, dest, moved);
    #[cfg(test)]
    crate::testfs::dead::at("exchange", dest);
    match swapped {
        Ok(()) if id_at(new) == Some(expect) => {
            if let Err(stopped) = go_on(stop).and_then(|()| there.away(new, bin, over)) {
                match swap_back(new, dest) {
                    Ok(()) if own.is_some() && id_at(new) == own => return Err(stopped.into()),
                    Ok(()) => {
                        keep_aside(new, dir, name);
                        return Err(stopped.into());
                    }
                    Err(e) => {
                        log::warn!(
                            "reprisefs: {} cannot be swapped back ({stopped}): {e}",
                            dest.display()
                        );
                        if crate::trash::rename_free(new, dest).is_ok() {
                            return Err(stopped.into());
                        }
                        return nothing_left(Swap::Displaced(
                            keep_aside(new, dir, name)
                                .unwrap_or_else(|| new.file_name().unwrap_or_default().to_owned()),
                        ));
                    }
                }
            }
            nothing_left(Swap::Replaced)
        }
        Ok(()) => match swap_back(new, dest) {
            Ok(()) => nothing_left(Swap::Numbered(move_numbered(new, dir, name, None, stop)?.0)),
            Err(e) => {
                // `new` now holds another job's file, and ours holds the
                // name: keep both.
                log::warn!(
                    "reprisefs: {} changed before it was replaced and cannot be swapped back \
                     ({e}); moving it aside",
                    dest.display()
                );
                nothing_left(Swap::Displaced(
                    keep_aside(new, dir, name)
                        .unwrap_or_else(|| new.file_name().unwrap_or_default().to_owned()),
                ))
            }
        },
        Err(e) if e.kind() == io::ErrorKind::NotFound && std::fs::symlink_metadata(new).is_ok() => {
            nothing_left(Swap::Numbered(move_numbered(new, dir, name, None, stop)?.0))
        }
        Err(e) if unsupported(&e) => {
            if id_at(dest) != Some(expect) {
                return nothing_left(Swap::Numbered(move_numbered(new, dir, name, None, stop)?.0));
            }
            go_on(stop)?;
            let placed = Placed::of(new);
            let born = born_at(new);
            #[cfg(test)]
            let born = match REBORN.get() {
                true => Some(std::time::UNIX_EPOCH),
                false => born,
            };
            let mut aside = link_aside(dest, dir);
            match (&mut aside, bin) {
                (None, Some(bin)) => return there.binned(new, bin, stop, over),
                // From here on it may be all that holds the old file.
                (Some(aside), Some(_)) => aside.unswept(),
                _ => {}
            }
            let renamed = go_on(stop).and_then(|()| match plain_rename(new, dest) {
                Err(_) if went_through(placed, new, dest) => Ok(()),
                renamed => renamed,
            });
            #[cfg(test)]
            crate::testfs::dead::at("rename", dest);
            let unlink = |aside: &Path| {
                if let Err(e) = std::fs::remove_file(aside) {
                    log::warn!(
                        "reprisefs: the file {} replaced stays at {}: {e}",
                        dest.display(),
                        aside.display()
                    );
                }
            };
            if let Err(e) = renamed {
                match &aside {
                    Some(aside) if id_at(dest) == Some(expect) => unlink(aside),
                    // It may have gone through after all: the original keeps a visible name.
                    Some(aside) => {
                        let kept = keep_beside(aside, dest);
                        over.kept.push((there.shown.to_path_buf(), kept));
                    }
                    None => {}
                }
                return Err(e.into());
            }
            let gone = match &aside {
                Some(aside) => go_on(stop).and_then(|()| there.away(aside, bin, over)),
                None => {
                    over.gone = true;
                    go_on(stop)
                }
            };
            match (gone, aside) {
                (Err(stopped), Some(aside)) => {
                    let put = (placed, born);
                    put_back(new, (there, over), &aside, put, moved, stopped)
                }
                (Err(_), None) => {
                    log::warn!(
                        "reprisefs: replaced {} after its job stopped, and cannot put it back",
                        dest.display()
                    );
                    nothing_left(Swap::Replaced)
                }
                (Ok(()), _) => nothing_left(Swap::Replaced),
            }
        }
        Err(e) => Err(e.into()),
    }
}

/// Swaps `new` and `dest`, unless a `moved` file's folder would keep the other one.
fn exchange(new: &Path, dest: &Path, moved: bool) -> io::Result<()> {
    match moved && would_stick(new, dest) {
        true => Err(io::Error::from_raw_os_error(libc::EINVAL)),
        false => rename2(new, dest, libc::RENAME_EXCHANGE),
    }
}

/// Whether the file at `dest` could not leave the folder of `new` again: that has the sticky bit,
/// and neither of the two is this user's.
fn would_stick(new: &Path, dest: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let (Some(Ok(dir)), Ok(old)) = (
        new.parent().map(std::fs::metadata),
        std::fs::symlink_metadata(dest),
    ) else {
        return false;
    };
    // SAFETY: geteuid has no failure mode.
    let me = unsafe { libc::geteuid() };
    dir.mode() & libc::S_ISVTX != 0 && ![dir.uid(), old.uid()].contains(&me)
}

/// A hard link to `dest` under a part name in `dir`, keeping the file a plain rename is about to
/// replace; None where the file system has no hard links.
fn link_aside(dest: &Path, dir: &Path) -> Option<Part> {
    #[cfg(test)]
    if NO_LINK.with(|f| f.get()) {
        return None;
    }
    make_part(dir, |p| std::fs::hard_link(dest, p))
        .inspect_err(|e| log::info!("reprisefs: {} cannot be linked: {e}", dest.display()))
        .ok()
}

/// Undo a plain rename of `new` (`placed`, as it was before) over `dest` that returned with the job
/// stopped: the replaced file, kept as `aside`, takes back `dest`, and a `moved` source first takes
/// back its own name through a link. Another writer's save at `dest` since stays: a copy or a
/// move to another drive stops, and a move on one drive is reported [`Swap::Overtaken`]. The landed
/// file, written in place since, stays and the put is reported landed ([`still_placed`], `born` its
/// birth time). A look at `dest` that fails removes nothing: a copy or a move to another drive
/// stops, its file perhaps left at `dest`, and a `moved` source already linked back keeps that link
/// and is reported as staying ([`Why::LinkedBack`]). A moved file another client removed from
/// `dest` before the link back leaves its source empty: the replaced file takes back `dest`, and
/// the move is reported [`Swap::Overtaken`]. Nothing here removes the replaced file: one that does
/// not take back `dest` is kept under a numbered name beside it, which `over` tells.
fn put_back(
    new: &Path,
    (there, over): (&Replace, &mut Over),
    aside: &Path,
    (placed, born): (Option<Placed>, Option<SystemTime>),
    moved: bool,
    stopped: io::Error,
) -> Result<(Swap, LeftOut), PutError> {
    let dest = there.dest;
    let unlink = |p: &Path| {
        if let Err(e) = std::fs::remove_file(p) {
            log::warn!("reprisefs: {} stays: {e}", p.display());
        }
    };
    let ours = || placed.is_some_and(|p| p.at(dest));
    let original = id_at(aside);
    // The moved file holds `new` again through a link back.
    let linked = std::cell::Cell::new(false);
    let keep = || {
        let left = match linked.get() {
            true => LeftOut::whole(Why::LinkedBack),
            false => LeftOut::default(),
        };
        Ok((Swap::Displaced(keep_beside(aside, dest)), left))
    };
    let over = std::cell::RefCell::new(over);
    // `keep` leaves this to its `Swap::Displaced`.
    let beside = || {
        let kept = keep_beside(aside, dest);
        log::warn!(
            "reprisefs: the file {} held before its job stopped is kept as {}",
            dest.display(),
            kept.to_string_lossy()
        );
        (over.borrow_mut().kept).push((there.shown.to_path_buf(), kept));
    };
    // After `ours` said no: `dest` ours after all keeps everything. A failed look keeps everything
    // too, and a copy or a move to another drive stops. Else the put back ends; their save wins (a
    // copy, or a move to another drive, stops); or, with `dest` gone before the link back, the move
    // landed and another client removed it. With `dest` gone and taken again before the original
    // takes it back, the original goes beside it, and a copy or a moved file linked back stops.
    // A move overtaken by another client is reported with nothing to undo: Undo would act on
    // whatever file holds `dest` now.
    let not_ours = |stopped: io::Error| -> Result<(Swap, LeftOut), PutError> {
        #[cfg(test)]
        let look = match FAIL_LOOK.get() {
            true => Err(io::Error::from_raw_os_error(libc::EIO)),
            false => std::fs::symlink_metadata(dest),
        };
        #[cfg(not(test))]
        let look = std::fs::symlink_metadata(dest);
        match look {
            Ok(_) if ours() => return keep(),
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                #[cfg(test)]
                crate::testfs::dead::at("take back", dest);
                return match crate::trash::rename_free(aside, dest) {
                    Ok(()) if moved && !linked.get() => nothing_left(Swap::Overtaken),
                    Ok(()) => Err(stopped.into()),
                    // Another file took `dest` since, and the source holds what was put.
                    Err(_) if linked.get() || !moved => {
                        beside();
                        Err(stopped.into())
                    }
                    Err(_) => {
                        beside();
                        nothing_left(Swap::Overtaken)
                    }
                };
            }
            // `dest` may hold another writer's save, so the source stays.
            Err(e) if !moved => {
                log::warn!(
                    "reprisefs: {} cannot be looked at after its job stopped: {e}",
                    dest.display()
                );
                beside();
                return Err(stopped.into());
            }
            Err(_) => return keep(),
        }
        if original.is_some() && id_at(dest) == original {
            return Err(stopped.into());
        }
        // The link back holds the save that won, or else the moved file (sshfs gives the link its
        // own node id, so `Placed` cannot tell).
        if linked.get() && id_at(new).is_some() && id_at(new) == id_at(dest) {
            unlink(new);
        } else if linked.get() && std::fs::symlink_metadata(new).is_ok() {
            // sshfs may give `dest` a new node id: what looks like the moved file still is.
            if looks_alike(new, dest) {
                return keep();
            }
            beside();
            return Err(stopped.into());
        }
        let written = still_placed(placed, born, dest);
        match written {
            true => log::warn!(
                "reprisefs: replaced {} after its job stopped, and it was written since",
                dest.display()
            ),
            false => log::warn!(
                "reprisefs: replaced {} after its job stopped, and another file holds that name \
                 since",
                dest.display()
            ),
        }
        beside();
        // A copy, or a move to another drive, still has its source, which a landing would remove
        // while another writer's save holds `dest`.
        match (written, moved) {
            (true, _) => nothing_left(Swap::Replaced),
            (false, true) => nothing_left(Swap::Overtaken),
            (false, false) => Err(stopped.into()),
        }
    };
    if !ours() {
        return not_ours(stopped);
    }
    if moved {
        #[cfg(test)]
        crate::testfs::dead::at("link back", dest);
        // A save over `dest` between the check above and this link puts their file at `new`.
        if let Err(e) = std::fs::hard_link(dest, new) {
            if !ours() {
                return not_ours(stopped);
            }
            log::warn!(
                "reprisefs: replaced {} after its job stopped, and cannot link it back to its \
                 source: {e}",
                dest.display()
            );
            return keep();
        }
        linked.set(true);
        if !ours() {
            return not_ours(stopped);
        }
    }
    // A save over `dest` from here until the rename returns is replaced by the original.
    #[cfg(test)]
    crate::testfs::dead::at("put back", dest);
    #[cfg(test)]
    let back = match FAIL_PUT_BACK.get() {
        true => Err(io::Error::other("the rename back was made to fail")),
        false => std::fs::rename(aside, dest),
    };
    #[cfg(not(test))]
    let back = std::fs::rename(aside, dest);
    match back {
        Ok(()) => Err(stopped.into()),
        Err(e) => {
            log::warn!(
                "reprisefs: {} cannot take its name back after its job stopped: {e}",
                dest.display()
            );
            if !ours() {
                return not_ours(stopped);
            }
            keep()
        }
    }
}

/// A [`Swap`] that left nothing at the source.
fn nothing_left(swap: Swap) -> Result<(Swap, LeftOut), PutError> {
    Ok((swap, LeftOut::default()))
}

/// Whether `a` and `b` (links taken as links) are of one kind, size and modification time.
fn looks_alike(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (std::fs::symlink_metadata(a), std::fs::symlink_metadata(b)) {
        (Ok(a), Ok(b)) => {
            a.file_type() == b.file_type()
                && a.size() == b.size()
                && (a.mtime(), a.mtime_nsec()) == (b.mtime(), b.mtime_nsec())
        }
        _ => false,
    }
}

/// Whether `dest` is still the file `placed`, though perhaps written in place since: its device
/// and inode, on a file system whose inodes follow files ([`inodes_follow_files`]), and its birth
/// time `born` where the file system keeps one. Where it keeps none, a file made anew at `dest`
/// that took the freed inode number of the one put passes too.
fn still_placed(placed: Option<Placed>, born: Option<SystemTime>, dest: &Path) -> bool {
    placed
        .and_then(Placed::id)
        .is_some_and(|id| id_at(dest) == Some(id))
        && born.is_none_or(|b| born_at(dest) == Some(b))
        && dest.parent().is_some_and(inodes_follow_files)
}

/// When the entry at `path`, a link taken as a link, was made; None where its file system keeps no
/// birth time.
fn born_at(path: &Path) -> Option<SystemTime> {
    std::fs::symlink_metadata(path)
        .and_then(|m| m.created())
        .ok()
}

/// Whether the file system holding `dir` keeps an inode number with its file, so a save over a
/// name gives that name a new one. Only file systems a put back reaches (hard links, no
/// `RENAME_EXCHANGE`) are listed. FUSE (sshfs), CIFS without `serverino`, and a file system
/// `statfs` cannot read may keep a name's number across another client's save.
fn inodes_follow_files(dir: &Path) -> bool {
    const FOLLOW: [u64; 4] = [
        0x6969,      // NFS
        0x0102_1997, // 9p
        0x7366_746e, // ntfs3
        0xef53,      // ext2, ext3 and ext4
    ];
    fs_type(dir).is_some_and(|t| FOLLOW.contains(&t))
}

/// The `statfs` type of the file system holding `dir`.
pub(super) fn fs_type(dir: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    #[cfg(test)]
    if let Some(t) = FS_TYPE.get() {
        return Some(t);
    }
    let c = std::ffi::CString::new(dir.as_os_str().as_bytes()).ok()?;
    let mut fs = std::mem::MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: `c` is NUL-terminated and `fs` points at room for a statfs.
    if unsafe { libc::statfs(c.as_ptr(), fs.as_mut_ptr()) } != 0 {
        return None;
    }
    // SAFETY: statfs returned 0, so it filled `fs`.
    Some(unsafe { fs.assume_init() }.f_type as u64)
}

/// Give `aside`, the part name keeping the file a plain rename replaced at `dest`, a numbered name
/// beside `dest`, and return that name. The part name alone is swept by the next copy into the
/// folder; it stays only when both the link and the rename fail, which is logged.
fn keep_beside(aside: &Path, dest: &Path) -> OsString {
    let dir = dest.parent().unwrap_or(Path::new("."));
    let name = dest.file_name().unwrap_or_default();
    let kept = match at_free_name(dir, name, false, |to| std::fs::hard_link(aside, to)) {
        Ok(kept) => {
            if let Err(e) = std::fs::remove_file(aside) {
                log::warn!("reprisefs: {} stays: {e}", aside.display());
            }
            Some(kept)
        }
        Err(_) => keep_aside(aside, dir, name),
    };
    kept.unwrap_or_else(|| {
        log::error!(
            "reprisefs: the file {} replaced is only at {}",
            dest.display(),
            aside.display()
        );
        aside.file_name().unwrap_or_default().to_owned()
    })
}

/// Flush `path` to the disk, and everything under it when it is a folder
/// (links are not followed): the step before a move to another drive
/// removes the original.
fn sync_tree(path: &Path) -> io::Result<()> {
    let meta = std::fs::symlink_metadata(path)?;
    if meta.is_dir() {
        for entry in std::fs::read_dir(path)? {
            sync_tree(&entry?.path())?;
        }
    }
    if meta.is_dir() || meta.is_file() {
        match std::fs::File::open(path) {
            Ok(f) => sync_file(&f)?,
            // A file this process can write but not read back (mode 0200)
            // is flushed with its folder instead.
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

#[cfg(test)]
thread_local! {
    /// Tests: run by the next flush, such as a job's watch giving up on a flush that stalls.
    pub(crate) static IN_FLUSH: std::cell::Cell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::Cell::new(None) };
    /// Tests: how many files and file systems [`sync_landed`] flushed on this thread.
    pub(crate) static FLUSHES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Flush `path` and `dir`, the folder holding it. A folder on a drive is flushed with one `syncfs`
/// ([`crate::jobs::flushes_at_end`]), anything else file by file. `dir` is opened before `path` is
/// written: `syncfs` reports only the errors met since its descriptor was opened.
/// Under a job it runs outside the job's watch: a slow disk takes as long as it takes.
pub(crate) fn sync_landed(path: &Path, dir: &std::fs::File) -> io::Result<()> {
    #[cfg(test)]
    if let Some(hook) = IN_FLUSH.take() {
        hook();
    }
    crate::progress::flushing(|| {
        if std::fs::symlink_metadata(path)?.is_dir() && crate::jobs::flushes_at_end(dir) {
            #[cfg(test)]
            FLUSHES.set(FLUSHES.get() + 1);
            crate::progress::sync_fs(dir)?;
        } else {
            sync_tree(path)?;
        }
        sync_file(dir)
    })
}

fn sync_file(f: &std::fs::File) -> io::Result<()> {
    #[cfg(test)]
    FLUSHES.set(FLUSHES.get() + 1);
    f.sync_all()
}

/// Refuse a move to another drive whose original cannot be removed once
/// it is copied: the folder holding it must be writable, which a read-only drive's never is.
pub(super) fn refuse_stuck_original(src: &Path) -> Result<(), PutError> {
    let parent = src.parent().unwrap_or(Path::new("."));
    if can_write(parent) {
        return Ok(());
    }
    Err(PutError::Io(io::Error::new(
        io::ErrorKind::PermissionDenied,
        reprisekit::tr!("move-stuck-original"),
    )))
}

/// Refuse a move that is about to copy `src` because its rename crossed file systems or mounts
/// (`EXDEV`, also between two mounts of one file system), when the original could not be removed
/// after the copy ([`refuse_stuck_original`], [`refuse_read_only_folders`]).
pub(crate) fn refuse_stuck_move(src: &Path, stop: &AtomicBool) -> io::Result<()> {
    refuse_stuck_original(src)
        .and_then(|()| refuse_read_only_folders(src, stop))
        .map_err(|e| match e {
            PutError::Io(e) => e,
            other => io::Error::other(other),
        })
}

/// Refuse a move to another drive of folder `src` when a folder in it, or `src` itself, could be
/// copied but not emptied after: one it may read but not write that holds an entry. A folder it
/// cannot read is passed over, as the copy asks about it ([`crate::progress::entry_failed`]) and
/// leaves it. Each folder is a step of this thread's job ([`crate::progress::step`]), and `stop`
/// ends the walk.
pub(super) fn refuse_read_only_folders(src: &Path, stop: &AtomicBool) -> Result<(), PutError> {
    fn walk(dir: &Path, under: &Path, depth: usize, stop: &AtomicBool) -> Result<(), PutError> {
        go_on(stop)?;
        crate::progress::step();
        if depth >= MAX_DEPTH || !can_list(dir) {
            return Ok(());
        }
        if !can_write(dir) && holds_any(dir) {
            return Err(read_only().in_tree(under));
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            return Ok(());
        };
        for entry in entries.flatten() {
            if entry.file_type().is_ok_and(|k| k.is_dir()) {
                walk(
                    &entry.path(),
                    &under.join(entry.file_name()),
                    depth + 1,
                    stop,
                )?;
            }
        }
        Ok(())
    }
    match std::fs::symlink_metadata(src) {
        Ok(m) if m.is_dir() => walk(src, Path::new(""), 0, stop),
        _ => Ok(()),
    }
}

/// Whether `dir` holds an entry, which only a writable folder lets go of. An empty read-only folder
/// is removed from its parent.
fn holds_any(dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok_and(|mut d| d.next().is_some())
}

/// Whether this process may list `dir` and open what is in it.
fn can_list(dir: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(dir.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: `c` is a NUL-terminated path that outlives the call.
    unsafe {
        libc::faccessat(
            libc::AT_FDCWD,
            c.as_ptr(),
            libc::R_OK | libc::X_OK,
            libc::AT_EACCESS,
        ) == 0
    }
}

/// The refusal of a move to another drive at a read-only folder that holds something.
fn read_only() -> PutError {
    let text = reprisekit::tr!("move-read-only-folder");
    PutError::Io(of_entry(io::ErrorKind::PermissionDenied, text))
}

/// A fresh private folder in `dir`, from which a put into `dir` moves what it copies
/// ([`super::parts::staging`]).
pub(crate) fn make_stage(dir: &Path) -> io::Result<Part> {
    use std::os::unix::fs::DirBuilderExt;
    make_part(dir, |part| {
        std::fs::DirBuilder::new().mode(0o700).create(part)
    })
    .inspect(super::parts::staging)
}

/// Make the temporary file beside the one being replaced with `make`,
/// under a short hidden name naming this process (the file's name with more
/// around it could run past the file system's limit), numbered past one
/// already there, whether a file or a dangling link, and past the name of another part of this
/// process ([`Part::making`]). Parts a program that is gone left in `dir` are removed first
/// ([`super::parts::sweep`]), and each name is recorded before `make` tries it. `make` calls
/// [`super::parts::Dest::made`] once the top entry exists, before it fills it; one that makes the
/// entry in one step need not.
pub(super) fn make_part(dir: &Path, make: impl Fn(&Part) -> io::Result<()>) -> io::Result<Part> {
    super::parts::sweep(dir);
    let mut last = io::Error::from(io::ErrorKind::AlreadyExists);
    let own = super::parts::own();
    for name in crate::names::numbered(&own, crate::names::paren).take(1000) {
        let path = dir.join(name);
        // Another job's old file can wait here without a record: a failed `make` must not take it
        // for its own.
        if path.symlink_metadata().is_ok() {
            continue;
        }
        let Some(part) = Part::making(path.clone()) else {
            continue;
        };
        let Err(e) = make(&part) else {
            part.made();
            return Ok(part);
        };
        part.unmade(&e);
        if !held(&e, &path) {
            return Err(e);
        }
        last = e;
    }
    Err(last)
}

/// Make `to` under a hidden part name beside it ([`make_part`] with `make`), run `ready` on the
/// part, then rename it to `to` unless that is taken by then (`AlreadyExists`, also checked before
/// `make` by [`crate::trash::name_taken`], whose failure leaves it to the rename). A failure
/// removes the part and nothing else, so what another job put at `to` meanwhile stays.
///
/// `stop` set before the rename removes the part; set while it was out, what landed goes only while
/// `to` still holds it and every entry in it is as it landed ([`landed_print`]), else it stays and
/// the job reports it landed after all.
pub(crate) fn land_part(
    to: &Path,
    make: impl Fn(&Part) -> io::Result<()>,
    ready: impl FnOnce(&Path) -> io::Result<()>,
    stop: &AtomicBool,
) -> io::Result<()> {
    if crate::trash::name_taken(to).unwrap_or(false) {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            reprisekit::tr!("name-taken", path = to.display().to_string()),
        ));
    }
    let part = make_part(to.parent().unwrap_or(Path::new(".")), make)?;
    let gadget = Placed::gadget_at(&part);
    let mut placed = None;
    let landed = ready(&part).and_then(|()| go_on(stop)).and_then(|()| {
        placed = landed_print(&part, gadget);
        go_on(stop)?;
        #[cfg(test)]
        crate::testfs::dead::stall(to);
        if let Some(id) = part.id() {
            let (dir, name) = super::erase::parent_and_name(&part)?;
            super::copy::still_at(std::os::fd::AsFd::as_fd(&dir), &name, id)?;
        }
        crate::trash::rename_free(&part, to)
    });
    if let Err(e) = landed {
        part.give_up();
        return Err(e);
    }
    let Err(stopped) = go_on(stop) else {
        return Ok(());
    };
    let Some(placed) = placed else {
        log::warn!(
            "reprisefs: {} landed after its job stopped and stays: what landed could not be read",
            to.display()
        );
        return Ok(());
    };
    match landed_print(to, gadget) {
        Some(now) if now == placed => {}
        Some(_) => {
            log::warn!(
                "reprisefs: {} landed after its job stopped, and that name holds another entry \
                 since",
                to.display()
            );
            return Ok(());
        }
        None => {
            log::warn!(
                "reprisefs: {} landed after its job stopped and stays: it could not be read again",
                to.display()
            );
            return Ok(());
        }
    }
    // Not seen, so erased: an entry another writer puts at or inside `to` from the check until the
    // erase, and an in-place edit that keeps a file's size within one time step (any on a phone).
    match super::erase::erase_tree(to, None) {
        Ok(()) => Err(stopped),
        Err(e) => {
            log::warn!(
                "reprisefs: {} landed after its job stopped and stays: {e}",
                to.display()
            );
            Ok(())
        }
    }
}

/// A fingerprint of the entry at `root` and everything under it (links not followed): each entry's
/// path under `root` and [`Placed`], and each folder's entry count, which sees an add a folder time
/// misses within one time step (a second on sshfs, two on FAT). Each part is hashed alone and the
/// hashes summed, so listing order does not count and a listing is read as it streams: a folder's
/// files are not held, only the paths of its subfolders until they are visited. `gadget` is
/// [`Placed::gadget_at`] of `root`. None when a look fails or the tree runs past [`MAX_DEPTH`],
/// which keeps the tree.
pub(super) fn landed_print(root: &Path, gadget: bool) -> Option<u64> {
    let meta = std::fs::symlink_metadata(root).ok()?;
    crate::progress::step();
    let mut print = print_part(&(
        0u8,
        std::ffi::OsStr::new(""),
        Placed::of_meta(&meta, gadget),
    ));
    // The folders still to list, by their paths under `root`.
    let mut todo = match meta.is_dir() {
        true => vec![PathBuf::new()],
        false => Vec::new(),
    };
    while let Some(rel) = todo.pop() {
        if rel.components().count() >= MAX_DEPTH {
            return None;
        }
        let mut count = 0usize;
        for entry in std::fs::read_dir(under_root(root, &rel)).ok()? {
            let entry = entry.ok()?;
            // A `DirEntry`'s metadata is an `lstat`.
            let meta = entry.metadata().ok()?;
            crate::progress::step();
            let at = rel.join(entry.file_name());
            // `Path`'s own hash skips its separators.
            let part = (0u8, at.as_os_str(), Placed::of_meta(&meta, gadget));
            print = print.wrapping_add(print_part(&part));
            count += 1;
            if meta.is_dir() {
                todo.push(at);
            }
        }
        print = print.wrapping_add(print_part(&(1u8, rel.as_os_str(), count)));
    }
    Some(print)
}

/// One part of [`landed_print`], hashed alone.
fn print_part(part: &impl std::hash::Hash) -> u64 {
    use std::hash::{BuildHasher, BuildHasherDefault};
    BuildHasherDefault::<std::hash::DefaultHasher>::default().hash_one(part)
}

/// `root` joined with `rel`, `root` itself for an empty `rel` (`join` would add a slash, which
/// follows a link).
fn under_root(root: &Path, rel: &Path) -> PathBuf {
    match rel.as_os_str().is_empty() {
        true => root.to_path_buf(),
        false => root.join(rel),
    }
}

/// The cancelled copy's error.
/// Checked right before a put changes anything: a job that gave up on a stuck look has said nothing
/// changed, so the look returning late moves and makes nothing.
pub(crate) fn go_on(stop: &AtomicBool) -> io::Result<()> {
    match stop.load(Ordering::Relaxed) {
        true => Err(io::Error::new(
            io::ErrorKind::Interrupted,
            reprisekit::tr!("copy-cancelled"),
        )),
        false => Ok(()),
    }
}

/// Whether putting `src` (whose own metadata is `from`) over `dest`
/// would remove the very file it is: `dest` is `src` under another link,
/// or `src` is a link that reaches `dest` ([`links::leads_through`]), or
/// `dest` is a link on the way to `src` ([`links::lies_through`]).
fn is_itself(src: &Path, from: &std::fs::Metadata, dest: &std::fs::Metadata) -> bool {
    same_inode(from, dest)
        || (from.is_symlink() && links::leads_through(src, id_of(dest)))
        || (dest.is_symlink() && links::lies_through(src, id_of(dest)))
}

/// Put `src` where `dest` already is, replacing it: the step behind a
/// Yes on the replace prompt. A file or a link takes the place of
/// the file or link at `dest` in one rename, so `dest` is never missing (but for a moment on a file
/// system without swaps and hard links, [`Replace::binned`]):
/// a copy is written beside it under a short hidden name first. A folder
/// merges into the folder at `dest`, entry by entry; a moved folder is
/// removed once it is empty, and one still holding an entry the merge
/// kept is reported as [`Stayed::Part`].
///
/// Refused before anything changes:
/// - `dest` is `src` itself, another link to the same file, one that link
///   `src` goes through, or a link `src` was reached through, anywhere in
///   the tree ([`PutError::SameFile`]).
/// - `dest` holds `src`, or a merge would put a file onto a folder or a
///   folder onto a file (or a link) anywhere in the tree
///   ([`PutError::Occupied`]).
/// - a folder under `src` that cannot be read, a merge deeper than
///   [`MAX_DEPTH`], or a move to another drive of a tree holding a FIFO
///   or a socket, which the move could not carry.
/// - a move to another drive whose original could not be removed after
///   the copy: its folder, or a folder under a merged one, is read-only.
/// - a mount point as a move's source, or a moved folder holding one.
///
/// A file lands only over `expect` (device and inode), the file the
/// prompt asked about; anything else there by then stays, and the file
/// lands numbered beside it ([`swap_in`]). A merge puts a file over one
/// inside only as `files` lists it ([`Replacing::files`]), and beside one as `beside` lists it.
/// A merge that fails after part of it merged tells so ([`Unlanded::merged`]).
/// `link` is what link `src` says once there. Returns how the put ended, what it left out, and
/// what a merge landed elsewhere.
fn replace_into(
    src: &Path,
    dest: &Path,
    link: Option<&Link>,
    moving: bool,
    (over, bins): (&Replacing, Option<&Bins>),
    stop: &AtomicBool,
    did: &mut Over,
) -> Result<(Swap, LeftOut, Elsewhere), Unlanded> {
    let files = &over.files;
    let from = std::fs::symlink_metadata(src)?;
    let to = std::fs::symlink_metadata(dest)?;
    if is_itself(src, &from, &to) {
        return Err(PutError::SameFile.into());
    }
    let real = || links::folder_of(src).join(src.file_name().unwrap_or_default());
    if to.is_dir() && real().starts_with(resolved(dest)) {
        return Err(PutError::Occupied { folder: true }.into());
    }
    if moving {
        refuse_mount_point(src)?;
    }
    go_on(stop)?;
    match (from.is_dir(), to.is_dir()) {
        (true, true) => {
            if moving {
                refuse_holding_mount(src)?;
            }
            let crossing = moving && super::mounts::crosses_mounts(src, dest)?;
            if crossing {
                refuse_stuck_original(src)?;
            }
            preflight_merge(src, Some(dest), moving, crossing, stop, 0)?;
            let run = &mut Merging {
                beside: over.beside.clone(),
                skipped: Some(over.skipped.clone()),
                put: Some((bins.cloned(), over.gone.clone())),
                ..Merging::default()
            };
            let id = id_of(&from);
            let ids = (id, id_of(&to));
            let top = (files, Path::new(""));
            let merged = merge_into((src, dest), ids, moving, top, stop, run);
            *did = std::mem::take(&mut run.over);
            did.merge = true;
            let mut left = merged.map_err(|error| Unlanded {
                error,
                merged: run.merged,
                over: Over::default(),
            })?;
            if moving && crate::undo::file_id(src) == Some(id) {
                left.stayed = Stayed::Part(id);
            }
            Ok((Swap::Replaced, left, std::mem::take(&mut run.elsewhere)))
        }
        (false, false) => {
            let there = Replace {
                dest,
                shown: dest,
                expect: over.seen.now(dest).unwrap_or(over.seen).id(),
                asked: Some(over.seen),
                gone: over.gone.contains(Path::new("")),
                settled: false,
                bins,
                most: None,
            };
            let (swap, left) = replace_file(src, &there, &from, link, moving, stop, did)?;
            Ok((swap, left, Elsewhere::new()))
        }
        (_, folder) => Err(PutError::Occupied { folder }.into()),
    }
}

/// Whether a merge copies or moves this kind of entry. A copy skips what
/// is neither a file, a folder nor a link (a FIFO, a socket), as
/// [`copy_dir_all`](super::copy_dir_all) does; a move renames it like anything else.
fn merges(kind: std::fs::FileType, moving: bool) -> bool {
    moving || kind.is_dir() || kind.is_file() || kind.is_symlink()
}

/// Walk the merge of `src` into `dest` (None past where `dest` has
/// nothing) without changing anything, refusing it whole when:
/// - an entry meets one of the other kind (a file or a link onto a
///   folder, a folder onto a file or a link): [`PutError::Occupied`].
/// - an entry would replace itself: [`PutError::SameFile`].
/// - a folder cannot be read, or the tree runs past [`MAX_DEPTH`].
/// - `crossing` (a move to another drive, which copies) meets a FIFO or
///   a socket, which the copy cannot carry, or a read-only folder, whose
///   entries could not be removed after the copy.
/// - `stop` is set, which ends the walk at the next entry.
///
/// An io error inside `src` names its entry by its path under `src` ([`in_tree`]).
pub(super) fn preflight_merge(
    src: &Path,
    dest: Option<&Path>,
    moving: bool,
    crossing: bool,
    stop: &AtomicBool,
    depth: usize,
) -> Result<(), PutError> {
    if depth >= MAX_DEPTH {
        return Err(too_deep().into());
    }
    if crossing && !can_write(src) && holds_any(src) {
        return Err(read_only());
    }
    for entry in std::fs::read_dir(src)? {
        go_on(stop)?;
        crate::progress::step();
        let entry = entry?;
        let from = entry.path();
        #[cfg(test)]
        crate::testfs::slow::crawl(&from);
        let named = |e: PutError| e.in_tree(Path::new(&entry.file_name()));
        let meta = std::fs::symlink_metadata(&from).map_err(|e| named(e.into()))?;
        let kind = meta.file_type();
        let plain = kind.is_dir() || kind.is_file() || kind.is_symlink();
        if crossing && !plain {
            let text = reprisekit::tr!("special-other-drive");
            return Err(named(of_entry(io::ErrorKind::InvalidInput, text).into()));
        }
        if !merges(kind, moving) {
            continue;
        }
        let there = dest.map(|d| d.join(entry.file_name()));
        let there_meta = there
            .as_deref()
            .and_then(|t| std::fs::symlink_metadata(t).ok());
        match (&there_meta, kind.is_dir()) {
            (Some(t), true) if t.is_dir() => {
                preflight_merge(&from, there.as_deref(), moving, crossing, stop, depth + 1)
                    .map_err(named)?
            }
            (Some(t), false) if !t.is_dir() => {
                if is_itself(&from, &meta, t) {
                    return Err(PutError::SameFile);
                }
            }
            (Some(t), _) => return Err(PutError::Occupied { folder: t.is_dir() }),
            (None, true) => {
                preflight_merge(&from, None, moving, crossing, stop, depth + 1).map_err(named)?
            }
            (None, false) => {}
        }
    }
    Ok(())
}

fn too_deep() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        reprisekit::tr!("folder-too-deep", depth = MAX_DEPTH),
    )
}

/// The files a merge of folder `src` into folder `dest` would put over a file, by path under
/// `src`, each as it is now: what the prompt asks about after the folder's Yes. A tree it cannot
/// read is cut short there, as the merge refuses it anyway ([`preflight_merge`]), and one whose
/// [`Look`](crate::progress::Look) was given up where it is.
pub(crate) fn merge_clashes(src: &Path, dest: &Path, moving: bool) -> Vec<(PathBuf, Seen)> {
    fn walk(src: &Path, dest: &Path, rel: &Path, moving: bool, out: &mut Vec<(PathBuf, Seen)>) {
        if rel.components().count() >= MAX_DEPTH {
            return;
        }
        let Ok(rd) = std::fs::read_dir(src) else {
            return;
        };
        let go_on = |_: &_| crate::progress::go_on();
        let mut entries: Vec<_> = rd.flatten().take_while(go_on).collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries.into_iter().take_while(go_on) {
            #[cfg(test)]
            crate::testfs::slow::crawl(&entry.path());
            let Ok(meta) = std::fs::symlink_metadata(entry.path()) else {
                continue;
            };
            let kind = meta.file_type();
            if !merges(kind, moving) {
                continue;
            }
            let (to, rel) = (dest.join(entry.file_name()), rel.join(entry.file_name()));
            let Ok(there) = std::fs::symlink_metadata(&to) else {
                continue;
            };
            match (kind.is_dir(), there.is_dir()) {
                (true, true) => walk(&entry.path(), &to, &rel, moving, out),
                (false, false) => out.extend(Seen::of(&to).map(|seen| (rel, seen))),
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    walk(src, dest, Path::new(""), moving, &mut out);
    out
}

/// Merge the entries of folder `src` into folder `dest`, `at` (`files`, the path under the top)
/// telling which files inside are put over the file of the same name. Links are merged as links.
/// A file not in `files`, or changed since the prompt, stays, and the one coming in stays where it
/// was, named as left out unless it was answered No ([`Merging::unreplaced`]); a moved folder
/// holding one is left behind. Returns what a copy left out, or a move to
/// another drive left where it was, by path under `src`. A stop or a Cancel once part has merged,
/// at any depth, keeps that part and returns the entries not merged as left out ([`stopped_part`]).
///
/// Both folders, and each pair of folders inside them the merge enters, are held open, and every
/// entry is reached through them ([`Folder::at`]): a folder renamed or replaced by a link while the
/// merge runs neither feeds it nor receives entries. `ids` are the two folders as the caller's
/// checks found them; a folder that is another one by the time it is opened fails the merge.
fn merge_into(
    (src, dest): (&Path, &Path),
    ids: (FileId, FileId),
    moving: bool,
    at: (&BTreeMap<PathBuf, Seen>, &Path),
    stop: &AtomicBool,
    run: &mut Merging,
) -> Result<LeftOut, PutError> {
    use super::at::{c_path, cwd, open_at};
    let source = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW;
    let src_fd = super::copy::open_source(src, source)?;
    let dest_fd = open_at(cwd(), &c_path(dest)?, DEST_FOLDER | libc::O_NOFOLLOW)?;
    let (src_fd, dest_fd) = (std::fs::File::from(src_fd), std::fs::File::from(dest_fd));
    same_entry(&src_fd, ids.0)?;
    same_entry(&dest_fd, ids.1)?;
    // Where a move removes the emptied source from; without it the source stays.
    let parent = match (moving, src.parent(), src.file_name()) {
        (true, Some(parent), Some(entry)) => {
            let parent = super::copy::open_source(parent, libc::O_PATH | libc::O_DIRECTORY);
            parent.ok().zip(super::at::c_name(entry).ok())
        }
        _ => None,
    };
    let from = Folder {
        fd: src_fd.as_fd(),
        shown: src,
    };
    let into = Folder {
        fd: dest_fd.as_fd(),
        shown: dest,
    };
    let gone = parent
        .as_ref()
        .map(|(dir, entry)| (dir.as_fd(), entry.as_c_str(), ids.0));
    merge_held((from, gone), into, moving, at, stop, run)
}

/// A merged source folder: the folder holding it, its name there, and its id.
type Gone<'a> = (BorrowedFd<'a>, &'a CStr, FileId);

/// Remove the emptied folder `gone` while its name still holds it.
fn remove_gone((dir, entry, id): Gone) -> io::Result<()> {
    let st = super::at::stat_at(dir, entry)?;
    if (st.st_dev, st.st_ino) != id {
        return Err(io::Error::other("another item holds its name"));
    }
    super::unlink_at(dir, entry, libc::AT_REMOVEDIR)
}

/// How a merge opens a destination folder, which it never lists: one it may write but not read
/// still takes entries.
const DEST_FOLDER: libc::c_int = libc::O_PATH | libc::O_DIRECTORY;

/// A folder a merge holds open, and its path, which names it in logs and prompts.
#[derive(Clone, Copy)]
struct Folder<'a> {
    fd: BorrowedFd<'a>,
    shown: &'a Path,
}

impl Folder<'_> {
    /// `name` in this folder as a path through the open descriptor (`/proc/self/fd/N/name`), for
    /// the path-based steps a merge shares with other puts: it keeps naming an entry of this folder
    /// once the folder's own path leads elsewhere.
    fn at(&self, name: &OsStr) -> PathBuf {
        let fd = self.fd.as_raw_fd().to_string();
        Path::new("/proc/self/fd").join(fd).join(name)
    }
}

fn id_of(meta: &std::fs::Metadata) -> FileId {
    use std::os::unix::fs::MetadataExt;
    (meta.dev(), meta.ino())
}

/// `e` from a step that put an entry at `to`, a [`Folder::at`] path, with `to` itself found taken
/// told by `shown`, the entry's own path, for the prompt. A taken name deeper in a copied tree
/// keeps its own text.
fn taken_at<'a>(to: &Path, shown: &'a Path) -> impl Fn(io::Error) -> io::Error + 'a {
    let told = reprisekit::tr!("name-taken", path = to.display().to_string());
    move |e| match e.kind() {
        io::ErrorKind::AlreadyExists if e.get_ref().is_none() || e.to_string() == told => {
            io::Error::new(
                io::ErrorKind::AlreadyExists,
                reprisekit::tr!("name-taken", path = shown.display().to_string()),
            )
        }
        _ => e,
    }
}

/// [`merge_into`] of the open folder `src`, removed once empty as `gone`, into `dest`.
fn merge_held(
    (src, gone): (Folder, Option<Gone>),
    dest: Folder,
    moving: bool,
    at: (&BTreeMap<PathBuf, Seen>, &Path),
    stop: &AtomicBool,
    run: &mut Merging,
) -> Result<LeftOut, PutError> {
    let (files, rel) = at;
    if rel.components().count() >= MAX_DEPTH {
        return Err(too_deep().into());
    }
    let mut kept = false;
    let mut left = LeftOut::default();
    let mut names: Vec<_> = (super::entries_at(src.fd)?)
        .into_iter()
        .map(|(n, _)| n)
        .collect();
    names.sort();
    let os = |n: &CString| OsStr::from_bytes(n.as_bytes()).to_os_string();
    let rest = |from: usize| names[from..].iter().map(os);
    for (i, entry) in names.iter().enumerate() {
        if let Err(e) = run.go_on(stop) {
            return stopped_part(run, stop, left, rest(i), e.into());
        }
        crate::progress::step();
        let name = PathBuf::from(os(entry));
        let (from, to) = (src.at(name.as_os_str()), dest.at(name.as_os_str()));
        let (shown_from, shown_to) = (src.shown.join(&name), dest.shown.join(&name));
        let under = rel.join(&name);
        #[cfg(test)]
        crate::testfs::slow::crawl(&shown_from);
        #[cfg(test)]
        if let Some(mut hook) = super::copy::BEFORE_ENTRY.take() {
            hook(&shown_to);
            super::copy::BEFORE_ENTRY.set(Some(hook));
        }
        // What merging the entry left out, and whether it stays at `from`.
        let one = |run: &mut Merging| -> Result<(LeftOut, bool), PutError> {
            let mut left = LeftOut::default();
            let meta = std::fs::symlink_metadata(&from)?;
            let kind = meta.file_type();
            if !merges(kind, moving) {
                run.elsewhere.insert(under.clone(), None);
                left.add(PathBuf::new(), Why::Special);
                return Ok((left, false));
            }
            let mut kept = false;
            match std::fs::symlink_metadata(&to) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    let taken = taken_at(&to, &shown_to);
                    if moving {
                        let moved = || crate::trash::move_whole_until(&from, &to, stop);
                        left = shown_as(&from, &shown_from, moved).map_err(taken)?;
                        kept = !left.is_empty();
                        if run.bin.is_some() {
                            let landed = crate::undo::landed(&to);
                            let step = MergeStep::Came {
                                landed,
                                replaced: None,
                            };
                            run.restored.steps.push((under.clone(), step));
                        }
                        run.came(&shown_from, true, (&shown_to, &to), &left);
                    } else if kind.is_dir() {
                        let copied = || copy_dir_until(&from, Top::is(&meta), &to, stop);
                        left = shown_as(&from, &shown_from, copied).map_err(taken)?;
                    } else if kind.is_symlink() {
                        let target = links::read(&from)?;
                        links::make(&target, &to).map_err(taken)?;
                    } else {
                        let top = Top::is(&meta);
                        let copy = |part: &Part| copy_new(&from, top, part);
                        land_part(&to, copy, |_| Ok(()), stop).map_err(taken)?;
                    }
                    if !moving {
                        run.came(&shown_from, false, (&shown_to, &to), &left);
                    }
                }
                Err(e) => return Err(e.into()),
                Ok(there) if kind.is_dir() && there.is_dir() => {
                    if run.bin.is_some() {
                        let mode = meta.permissions().mode() & 0o7777;
                        run.restored.modes.push((under.clone(), mode));
                    }
                    let inner_src = open_entry(src.fd, entry, libc::O_DIRECTORY, id_of(&meta))?;
                    let inner_dest = open_entry(dest.fd, entry, DEST_FOLDER, id_of(&there))?;
                    let inner = Folder {
                        fd: inner_src.as_fd(),
                        shown: &shown_from,
                    };
                    let into = Folder {
                        fd: inner_dest.as_fd(),
                        shown: &shown_to,
                    };
                    let gone = Some((src.fd, entry.as_c_str(), id_of(&meta)));
                    left = merge_held((inner, gone), into, moving, (files, &under), stop, run)?;
                    kept = moving && std::fs::symlink_metadata(&from).is_ok();
                }
                Ok(there) if !kind.is_dir() && !there.is_dir() && run.beside.contains(&under) => {
                    let land = |to: &Path| -> io::Result<LeftOut> {
                        go_on(stop)?;
                        if moving {
                            return crate::trash::move_whole_until(&from, to, stop);
                        }
                        if kind.is_symlink() {
                            links::make(&links::read(&from)?, to)?;
                        } else {
                            let copy = |part: &Part| copy_new(&from, Top::is(&meta), part);
                            land_part(to, copy, |_| Ok(()), stop)?;
                        }
                        Ok(LeftOut::default())
                    };
                    let landed =
                        at_free_name(&dest.at(OsStr::new("")), name.as_os_str(), false, |to| {
                            left = land(to)?;
                            Ok(())
                        })?;
                    log::info!(
                        "reprisefs: merge keeps {} with {} beside it",
                        shown_to.display(),
                        landed.to_string_lossy()
                    );
                    let at = (dest.shown.join(&landed), dest.at(&landed));
                    run.came(&shown_from, moving, (&at.0, &at.1), &left);
                    run.elsewhere.insert(under.clone(), Some(landed));
                    kept = !left.is_empty();
                }
                Ok(there) if !kind.is_dir() && !there.is_dir() => {
                    let answered = run.put_back.get(&under).or(files.get(&under)).copied();
                    let Some(seen) = answered.and_then(|seen| seen.now(&to)) else {
                        log::info!("reprisefs: merge keeps {}", shown_to.display());
                        run.elsewhere.insert(under.clone(), None);
                        return Ok((run.unreplaced(&under, answered.is_some()), true));
                    };
                    // Deleted for good only once the one coming in has landed.
                    let erases = run.gone.contains(&under);
                    if let Some(bins) = run.bin.as_ref().filter(|_| !erases) {
                        // From the held folder, the bin keeping its own path as where it came
                        // from; the id check fails it once another file holds the name.
                        let (at, id) = ((dest.fd, entry.as_c_str()), seen.id());
                        let held = (bins.trash_held(at, &shown_to, id))
                            .map_err(|e| refused_there(e, at, id))?;
                        #[cfg(test)]
                        if let Some(then) = AFTER_BINNING.get() {
                            then(&shown_to, stop);
                        }
                        let restored = &mut run.restored;
                        return match crate::trash::move_to_free_until(&from, &to, stop) {
                            Ok(moved) => {
                                let kept = !moved.is_empty();
                                let landed = crate::undo::landed(&to);
                                let step = MergeStep::Came {
                                    landed,
                                    replaced: Some(held),
                                };
                                restored.steps.push((under.clone(), step));
                                Ok((moved, kept))
                            }
                            // Taken again since it went to the bin: what came in stays.
                            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                                restored
                                    .steps
                                    .push((under.clone(), MergeStep::Binned(held)));
                                left.add(PathBuf::new(), Why::Taken);
                                Ok((left, true))
                            }
                            // Told here: a Cancel ends the merge as having landed.
                            Err(e) => {
                                match crate::trash::put_back_beneath(&held, &e, dest.fd, entry) {
                                    Ok(()) => {
                                        let now = super::at::stat_at(dest.fd, entry).ok();
                                        let now = now.map(|st| Seen::of_stat(&st));
                                        run.took_back(under.clone(), seen, now);
                                        Err(e.into())
                                    }
                                    Err(stays) => {
                                        restored
                                            .steps
                                            .push((under.clone(), MergeStep::Binned(held)));
                                        left.add(PathBuf::new(), Why::Failed(stays));
                                        Ok((left, true))
                                    }
                                }
                            }
                        };
                    }
                    let (bins, gone) = match &run.put {
                        Some((bins, gone)) => (bins.clone(), gone.contains(&under)),
                        None => (None, erases),
                    };
                    let there = Replace {
                        dest: &to,
                        shown: &shown_to,
                        expect: seen.id(),
                        asked: Some(seen),
                        gone,
                        settled: false,
                        bins: bins.as_ref(),
                        most: None,
                    };
                    let put = replace_file(&from, &there, &meta, None, moving, stop, &mut run.over);
                    if let Some(now) = run.over.back.take() {
                        run.took_back(under.clone(), seen, Some(*now));
                    }
                    // The file a failed put sent to the bin and could not put back.
                    run.merged |= put.is_err() && !run.over.steps.is_empty();
                    let (swap, moved) = put?;
                    if let Swap::Numbered(name) | Swap::Displaced(name) = &swap {
                        log::info!(
                            "reprisefs: {} changed during the merge; {} is beside it",
                            shown_to.display(),
                            name.to_string_lossy()
                        );
                    }
                    let landed = match &swap {
                        Swap::Overtaken => None,
                        Swap::Numbered(name) => Some(name.as_os_str()),
                        Swap::Replaced | Swap::Displaced(_) => Some(name.as_os_str()),
                    };
                    if let Some(landed) = landed {
                        let at = (dest.shown.join(landed), dest.at(landed));
                        run.came(&shown_from, moving, (&at.0, &at.1), &moved);
                    }
                    if let Swap::Numbered(name) = swap {
                        run.elsewhere.insert(under.clone(), Some(name));
                    }
                    kept = !moved.is_empty();
                    left = moved;
                }
                // The preflight found none; one that appeared since stops here.
                Ok(t) => return Err(PutError::Occupied { folder: t.is_dir() }),
            }
            Ok((left, kept))
        };
        match merge_entry(run, stop, &shown_from, &name, one) {
            Entry::Merged(out, stays) => {
                left.absorb(&name, out);
                kept |= stays;
            }
            Entry::Skipped(why) => {
                run.elsewhere.insert(under, None);
                left.add(name, why);
                kept = true;
            }
            Entry::Stopped(e) => return stopped_part(run, stop, left, rest(i), e),
            Entry::Declined(why) => {
                left.add(name, why);
                return stopped_part(run, stop, left, rest(i + 1), declined().into());
            }
        }
    }
    // Everything not kept is in `dest` by now; a folder that will not go (a
    // file appeared in it meanwhile) is left behind rather than failing a
    // merge that happened.
    if moving && !kept {
        let mode = src.fd.try_clone_to_owned().and_then(|fd| {
            let meta = std::fs::File::from(fd).metadata()?;
            Ok(meta.permissions().mode() & 0o7777)
        });
        let removed = match gone {
            Some(gone) => remove_gone(gone).map_err(|e| reprisekit::ioerr::why(&e)),
            None => Err("its folder could not be held".to_string()),
        };
        match removed {
            Ok(()) if run.put.is_some() => {
                let step = Undoable::Emptied(src.shown.to_path_buf(), mode.unwrap_or(0o700));
                run.over.steps.push(step);
            }
            Ok(()) => {}
            Err(why) => log::warn!(
                "reprisefs: merged {}, but cannot remove it: {why}",
                src.shown.display()
            ),
        }
    }
    Ok(left)
}

/// How far a merge got, across its nested folders.
#[derive(Default)]
struct Merging {
    /// An entry merged, at any depth.
    merged: bool,
    /// The host answered Cancel about an entry that failed ([`crate::progress::entry_failed`]).
    declined: bool,
    /// Where a file the merge puts another over goes first; None overwrites it.
    bin: Option<crate::trash::Bins>,
    /// With `bin`, the files inside that are deleted for good instead ([`Replacing::gone`]).
    gone: BTreeSet<PathBuf>,
    /// With `bin`, what the merge did, for its Undo.
    restored: Restored,
    /// Files sent to the bin and taken back after the one coming in failed, as they are
    /// now, by path under the top: a Retry puts the file over them as their Yes did.
    put_back: BTreeMap<PathBuf, Seen>,
    /// Files inside answered Keep both, by path under the top ([`Replacing::beside`]).
    beside: BTreeSet<PathBuf>,
    /// Files inside answered No, by path under the top ([`Replacing::skipped`]); None for a merge
    /// no prompt asked about.
    skipped: Option<BTreeSet<PathBuf>>,
    elsewhere: Elsewhere,
    /// For a put, the bins and the files inside that are gone for good once replaced
    /// ([`Replacing::gone`]).
    put: Option<(Option<Bins>, BTreeSet<PathBuf>)>,
    /// With `put`, what the merge did, for its Undo.
    over: Over,
}

/// What a Restore's merge did, for its Undo ([`crate::undo::Undoable::Merged`]): what it did at
/// each path under the folder, in order, and the mode of the bin folder and of each folder in it
/// the merge went into.
#[derive(Debug, Default)]
pub(crate) struct Restored {
    pub steps: Vec<(PathBuf, MergeStep)>,
    pub mode: u32,
    pub modes: Vec<(PathBuf, u32)>,
    /// It deleted a file for good, so it cannot be undone.
    pub gone: bool,
    /// [`Over::kept`].
    pub kept: Vec<(PathBuf, OsString)>,
}

/// Merge the Recycle Bin's folder `src` into the folder `dest` holding its original name, as a
/// Replace merge moves, except that each file `over.files` lists goes to `bins` before the one coming
/// in takes its name. Refuses before anything moves (`Occupied` when a file inside meets a folder,
/// or a folder a file); the inner result is the merge's, with what it did ([`Restored`]). From a
/// drive's trash (`drive`, the trash's root and the drive's top) the merge stays on that drive,
/// walked by descriptor ([`beneath`]).
pub(crate) fn merge_restoring(
    (src, dest): (&Path, &Path),
    over: &Replacing,
    bins: &crate::trash::Bins,
    drive: Option<(&Path, &Path)>,
    stop: &AtomicBool,
) -> Result<(Result<LeftOut, PutError>, Restored), PutError> {
    let (to, bin) = (
        std::fs::symlink_metadata(dest)?,
        std::fs::symlink_metadata(src)?,
    );
    if !to.is_dir() || is_itself(src, &bin, &to) {
        return Err(PutError::Occupied {
            folder: to.is_dir(),
        });
    }
    refuse_mount_point(src)?;
    refuse_holding_mount(src)?;
    let crossing = super::mounts::crosses_mounts(src, dest)?;
    if crossing {
        if drive.is_some() {
            return Err(crate::bindir::other_drive().into());
        }
        refuse_stuck_original(src)?;
    }
    preflight_merge(src, Some(dest), true, crossing, stop, 0)?;
    let mut run = Merging {
        bin: Some(bins.clone()),
        gone: over.gone.clone(),
        skipped: Some(over.skipped.clone()),
        ..Merging::default()
    };
    let files = &over.files;
    run.restored.mode = bin.permissions().mode() & 0o7777;
    let merged = match drive {
        Some(drive) => beneath::merge((src, dest), drive, (files, bins), stop, &mut run)?,
        None => {
            let (ids, top) = ((id_of(&bin), id_of(&to)), (files, Path::new("")));
            merge_into((src, dest), ids, true, top, stop, &mut run)
        }
    };
    run.restored.gone |= run.over.gone;
    run.restored.kept = std::mem::take(&mut run.over.kept);
    Ok((merged, run.restored))
}

/// A bin's file put over one that is deleted for good ([`put_restored`]).
pub(crate) struct Restoring {
    /// Its name there; None when another program's file has the name since, so nothing is to undo.
    pub landed: Result<(Option<OsString>, LeftOut), PutError>,
    pub over: Over,
}

/// Deletes the file `seen` at `dest`, known as `shown`, for good once `src` has its name.
pub(crate) fn put_restored(
    src: &Path,
    (dest, shown): (&Path, &Path),
    seen: Seen,
    stop: &AtomicBool,
) -> Restoring {
    let there = Replace {
        dest,
        shown,
        expect: seen.id(),
        asked: Some(seen),
        gone: true,
        settled: false,
        bins: None,
        most: None,
    };
    let mut over = Over::default();
    let put = refuse_mount_point(src)
        .and_then(|()| std::fs::symlink_metadata(src))
        .map_err(PutError::from)
        .and_then(|meta| replace_file(src, &there, &meta, None, true, stop, &mut over));
    let landed = put.map(|(swap, left)| match swap {
        Swap::Numbered(name) => (Some(name), left),
        Swap::Replaced | Swap::Displaced(_) => (dest.file_name().map(OsStr::to_owned), left),
        Swap::Overtaken => (None, left),
    });
    Restoring { landed, over }
}

#[cfg(test)]
type AfterBinning = Option<fn(&Path, &AtomicBool)>;
#[cfg(test)]
type AfterSwap = Option<fn(&Path, &Path) -> io::Result<()>>;

#[cfg(test)]
thread_local! {
    /// Tests: what runs right after a restore, or its merge, or a put without swaps and links, sent
    /// the file at this path to the bin, given the stop flag.
    pub(crate) static AFTER_BINNING: std::cell::Cell<AfterBinning> =
        const { std::cell::Cell::new(None) };
    /// Tests: what runs once a new file has the name of this first path, and the old one is at the
    /// second and not in the bin yet; it may fail as the bin would.
    pub(crate) static AFTER_SWAP: std::cell::Cell<AfterSwap> = const { std::cell::Cell::new(None) };
}

impl Merging {
    /// [`go_on`], also failing once the host declined an entry.
    fn go_on(&self, stop: &AtomicBool) -> io::Result<()> {
        match self.declined {
            true => Err(declined()),
            false => go_on(stop),
        }
    }

    /// Notes for a put's Undo that `src` landed at `to`, as shown and as read
    /// ([`Over::landed`]).
    fn came(&mut self, src: &Path, moving: bool, (to, at): (&Path, &Path), left: &LeftOut) {
        if self.put.is_some() {
            self.over.landed((src, moving), to, at, left);
        }
    }

    fn halted(&self, stop: &AtomicBool) -> bool {
        self.go_on(stop).is_err()
    }

    /// What a merge left out by not putting its file `under` over the one there, `answered` Yes or
    /// not: nothing to tell of one answered No.
    fn unreplaced(&self, under: &Path, answered: bool) -> LeftOut {
        let mut left = LeftOut::default();
        let asked = self.skipped.as_ref();
        let why = match answered {
            true => Some(Why::Kept),
            false => (asked.is_some_and(|no| !no.contains(under))).then_some(Why::Taken),
        };
        if let Some(why) = why {
            left.add(PathBuf::new(), why);
        }
        left
    }

    /// Note the file at `under`, answered as `seen`, taken back from the bin as `now`; a file
    /// other than the one the Yes saw keeps no answer.
    fn took_back(&mut self, under: PathBuf, seen: Seen, now: Option<Seen>) {
        match now.and_then(|now| seen.renamed(now)) {
            Some(now) => self.put_back.insert(under, now),
            None => self.put_back.remove(&under),
        };
    }
}

/// How one entry of a merge ended ([`merge_entry`]).
enum Entry {
    /// What merging it left out, and whether it stays in the source folder.
    Merged(LeftOut, bool),
    Skipped(Why),
    /// The merge stops at it with this error.
    Stopped(PutError),
    /// The host answered Cancel about it, which failed for this reason.
    Declined(Why),
}

/// Run `one` for the entry `name` (at `from`) of a merge until it lands, asking about each failure
/// as a folder copy asks about one ([`crate::progress::entry_failed`]).
fn merge_entry(
    run: &mut Merging,
    stop: &AtomicBool,
    from: &Path,
    name: &Path,
    mut one: impl FnMut(&mut Merging) -> Result<(LeftOut, bool), PutError>,
) -> Entry {
    loop {
        let e = match one(run) {
            Ok((out, stays)) => {
                run.merged = true;
                return Entry::Merged(out, stays);
            }
            Err(PutError::Io(e)) if e.kind() != io::ErrorKind::Interrupted => e,
            Err(e) => {
                // A Cancel about an entry of a folder this entry copies.
                run.declined |= matches!(&e, PutError::Io(e) if Declined::of(e));
                return Entry::Stopped(e.in_tree(name));
            }
        };
        if run.merged && stop.load(Ordering::Relaxed) {
            return Entry::Stopped(PutError::Io(in_tree(name, e)));
        }
        match crate::progress::entry_failed(from, e) {
            Err(e) => return Entry::Stopped(PutError::Io(in_tree(name, e))),
            Ok((Decision::Retry, _)) => {}
            Ok((Decision::Skip, why)) => return Entry::Skipped(why),
            Ok((Decision::Abort | Decision::Pending, why)) => {
                run.declined = true;
                return Entry::Declined(why);
            }
        }
    }
}

fn declined() -> io::Error {
    io::Error::new(io::ErrorKind::Interrupted, Declined)
}

/// The end of a merge that failed with `e`, `rest` the entries of a folder not yet merged (after a
/// Cancel about an entry, the ones past it, which `left` names with its error). Stopped or declined
/// once anything merged, that stays and the rest is named in `left` ([`Why::Stopped`]), so the job
/// reports the merge as landed. Otherwise it fails with `e`.
fn stopped_part(
    run: &Merging,
    stop: &AtomicBool,
    mut left: LeftOut,
    rest: impl IntoIterator<Item = OsString>,
    e: PutError,
) -> Result<LeftOut, PutError> {
    if !run.merged || !run.halted(stop) {
        return Err(e);
    }
    for name in rest {
        left.add(PathBuf::from(name), Why::Stopped);
    }
    Ok(left)
}

/// Put the entries of folder `from` back into folder `into`, the folder a move to another drive
/// left holding what it did not move: the Undo of that move. They merge as a Replace merge moves,
/// a folder into the folder of its name, but no file goes over another: one whose name `into`
/// holds stays in `from`, which then stays too. Returns what stayed ([`Unmerged`]), also when an
/// error stopped the merge after part of it went back. Refused before anything moves where a merge
/// would put a file onto a folder or the reverse, or an entry could not be removed from `from`
/// after its copy ([`preflight_merge`]).
pub(crate) fn merge_back(from: &Path, into: &Path, stop: &AtomicBool) -> io::Result<Unmerged> {
    let as_io = |e: PutError| match e {
        PutError::Io(e) => e,
        other => io::Error::other(other),
    };
    let ids = (
        id_of(&std::fs::symlink_metadata(from)?),
        id_of(&std::fs::symlink_metadata(into)?),
    );
    let crossing = super::mounts::crosses_mounts(from, into)?;
    if crossing {
        refuse_stuck_original(from).map_err(as_io)?;
    }
    preflight_merge(from, Some(into), true, crossing, stop, 0).map_err(as_io)?;
    let before = Unmerged::of(from, into, &LeftOut::default()).entries;
    let run = &mut Merging::default();
    let top = (&BTreeMap::new(), Path::new(""));
    let merged = merge_into((from, into), ids, true, top, stop, run);
    #[cfg(test)]
    crate::testfs::dead::at("merged back", from);
    let e = match merged {
        Ok(left) => {
            let unmerged = Unmerged::of(from, into, &left);
            match run.go_on(stop) {
                Err(e) if !unmerged.is_empty() => e,
                _ => return Ok(unmerged),
            }
        }
        Err(e) => as_io(e),
    };
    // A cancel, also one after part went back, keeps the Undo to run again; another error after
    // part went back reports that part.
    let after = Unmerged::of(from, into, &LeftOut::default());
    if e.kind() == io::ErrorKind::Interrupted || after.entries >= before {
        return Err(e);
    }
    Ok(Unmerged {
        stopped: Some(reprisekit::ioerr::why(&e)),
        ..after
    })
}

/// What a [`merge_back`] left in the folder it merged from: the first [`LeftOut::NAMED`] files,
/// links and emptied folders by their paths under it (empty for the folder itself, when it holds
/// nothing), each with the [`Why`] the merge gave it, else None for a name the other folder holds,
/// else [`Why::Skipped`], which names it alone; and how many more. Empty when the folder went.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Unmerged {
    pub named: Vec<(PathBuf, Option<Why>)>,
    pub more: usize,
    /// The error that stopped the merge part way.
    pub stopped: Option<String>,
    /// How many entries the folder holds, at any depth.
    entries: usize,
}

impl Unmerged {
    /// What is in `from`, each entry under one `left` names given that reason. `left` names only
    /// its first entries, so one past them is told by whether `into` holds its name.
    pub(super) fn of(from: &Path, into: &Path, left: &LeftOut) -> Unmerged {
        let mut out = Unmerged::default();
        if std::fs::symlink_metadata(from).is_err() {
            return out;
        }
        let why = |path: &Path| {
            let named = (left.named.iter())
                .find(|l| !l.path.as_os_str().is_empty() && path.starts_with(&l.path));
            match named {
                Some(l) => Some(l.why.clone()),
                None if std::fs::symlink_metadata(into.join(path)).is_ok() => None,
                None => Some(Why::Skipped),
            }
        };
        let mut add = |path: PathBuf| match out.named.len() < LeftOut::NAMED {
            true => out.named.push((path.clone(), why(&path))),
            false => out.more += 1,
        };
        let mut count = 0;
        let mut dirs = vec![PathBuf::new()];
        while let Some(rel) = dirs.pop() {
            let Ok(entries) = std::fs::read_dir(from.join(&rel)) else {
                add(rel);
                continue;
            };
            let mut empty = true;
            for entry in entries.flatten() {
                crate::progress::step();
                #[cfg(test)]
                crate::testfs::slow::crawl(&entry.path());
                empty = false;
                count += 1;
                let under = rel.join(entry.file_name());
                let deeper = under.components().count() < MAX_DEPTH;
                match entry.file_type().is_ok_and(|k| k.is_dir()) && deeper {
                    true => dirs.push(under),
                    false => add(under),
                }
            }
            if empty {
                add(rel);
            }
        }
        out.named.sort_by(|a, b| a.0.cmp(&b.0));
        out.entries = count;
        out
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.named.is_empty() && self.more == 0 && self.stopped.is_none()
    }
}

/// Put file (or link) `src`, whose metadata is `from`, over the file or
/// link `there`, as long as that is still the one asked about: the old one goes to the bin or for
/// good ([`Replace::swapped`]), which `over` notes. A
/// link is written as a link, saying `link` or else what it says now. A file
/// that is `dest` itself (another link to it, or a link that reaches it) is
/// refused, since the replacement would remove it.
/// A move to another drive is refused before the copy when the original could not be removed after
/// it ([`refuse_stuck_original`]), and flushes the copy to the disk before it removes the original
/// ([`remove_moved`]), returning what stayed. `stop` set by the time the
/// copy is written (and flushed) removes the copy and changes nothing.
pub(super) fn replace_file(
    src: &Path,
    there: &Replace,
    from: &std::fs::Metadata,
    link: Option<&Link>,
    moving: bool,
    stop: &AtomicBool,
    over: &mut Over,
) -> Result<(Swap, LeftOut), PutError> {
    let dest = there.dest;
    if is_itself(src, from, &std::fs::symlink_metadata(dest)?) {
        return Err(PutError::SameFile);
    }
    let rewritten = link.is_some_and(Link::rewritten);
    if moving && rewritten {
        refuse_stuck_original(src)?;
    } else if moving {
        match there.swapped(src, true, stop, over) {
            // Also between two mounts of one drive, which share a device number.
            Err(PutError::Io(e)) if e.raw_os_error() == Some(libc::EXDEV) => {
                refuse_stuck_original(src)?;
            }
            done => return done,
        }
    }
    let dir = dest.parent().unwrap_or(Path::new("."));
    let held = moving.then(|| std::fs::File::open(dir)).transpose()?;
    let read = std::cell::Cell::new(None);
    let part = if from.file_type().is_symlink() {
        let says = match link {
            Some(link) => link.says.clone(),
            None => links::read(src)?,
        };
        read.set(Some(Ident::of(from)));
        make_part(dir, |p| links::make(&says, p))?
    } else {
        make_part(dir, |p| {
            read.set(Some(copy_read(src, Top::is(from), p)?));
            Ok(())
        })?
    };
    let landed = match (&held, from.file_type().is_symlink()) {
        (Some(held), _) => sync_landed(&part, held),
        // The swap unlinks the file it replaces, so the copy's data is on the disk first. A copy
        // its owner cannot read back (mode 0044) is left to writeback, as in `sync_tree`.
        (None, false) => crate::progress::flushing(|| {
            match std::fs::File::open(&part).and_then(|f| f.sync_data()) {
                Err(e) if e.kind() == io::ErrorKind::PermissionDenied => Ok(()),
                synced => synced,
            }
        }),
        (None, true) => Ok(()),
    };
    let landed = landed.and_then(|()| match there.most {
        Some(mode) => narrow_part(&part, mode),
        None => Ok(()),
    });
    let landed = landed.and_then(|()| match there.settled {
        true => settled(src, read.get()),
        false => Ok(()),
    });
    if let Err(e) = landed.and_then(|()| go_on(stop)) {
        part.give_up();
        return Err(e.into());
    }
    let swap = match there.swapped(&part, false, stop, over) {
        Ok((swap, _)) => swap,
        Err(e) => {
            // A swap back can bring another writer's file to `part`: only our own copy goes.
            part.give_up();
            return Err(e);
        }
    };
    let Some(held) = held else {
        return Ok((swap, LeftOut::default()));
    };
    // The new name is on the disk before the original goes.
    let left = match held.sync_all() {
        Ok(()) => remove_moved(src, read.get()),
        Err(e) => kept_whole(src, e),
    };
    Ok((swap, left))
}

/// Fails unless the file or link `src` is still as a copy `read` it, so that no copy is part old and
/// part new.
fn settled(src: &Path, read: Option<Ident>) -> io::Result<()> {
    let now = Ident::of(&std::fs::symlink_metadata(src)?);
    match read.is_some_and(|read| read.matches(&now)) {
        true => Ok(()),
        false => Err(of_entry(
            io::ErrorKind::Other,
            reprisekit::tr!("copy-entry-changed"),
        )),
    }
}

/// Remove `src`, the file or link a move copied, once the copy is on the disk.
/// One no longer as the copy read it (`read`) stays whole, and so does one
/// that will not go; one already gone counts as moved. Returns what stayed.
pub(crate) fn remove_moved(src: &Path, read: Option<Ident>) -> LeftOut {
    if let Some(read) = read {
        match std::fs::symlink_metadata(src) {
            Ok(now) if !read.matches(&Ident::of(&now)) => {
                log::warn!(
                    "reprisefs: moved {}, but it changed since and stays",
                    src.display()
                );
                return LeftOut::whole(Why::Changed);
            }
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => return LeftOut::default(),
            Err(e) => return kept_whole(src, e),
        }
    }
    match std::fs::remove_file(src) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => kept_whole(src, e),
        _ => LeftOut::default(),
    }
}

/// A move to another drive whose copy landed but whose original `src` stays for `e`.
fn kept_whole(src: &Path, e: io::Error) -> LeftOut {
    log::warn!(
        "reprisefs: moved {}, but the original stays: {e}",
        src.display()
    );
    LeftOut::whole(Why::Stuck(reprisekit::ioerr::why(&e)))
}

/// Whether putting `src` in `dir` would land it inside its own tree, which [`put_in`] refuses
/// ([`PutError::Subfolder`]) and a retry never changes.
pub fn into_own_tree(src: &Path, dir: &Path, op: DropOp, is_app: bool) -> bool {
    op != DropOp::Shortcut && inside(src, dir, !is_app)
}

/// Copy, move or make a shortcut to `src` inside `dir`, named past `existing`
/// and past what `dir` holds: a copy or move onto a taken name lands numbered, "x
/// (2)". [`put_in_with`] with `replace` puts it over the taken name instead, once
/// the user said so ([`crate::replace`]). `is_app` marks a program's .desktop
/// file, which is always copied, read once and written as a launcher
/// ([`crate::apps::write_launcher`]). `shortcut` builds the launcher text for a
/// `Shortcut` drop from the display name; None refuses the drop. The launcher is
/// written 0755 and trusted ([`crate::apps::write_launcher`]). Returns the file
/// name of what landed, byte for byte (a name that is not UTF-8 is kept).
///
/// Refused before anything is written:
/// - a copy or a move into `src`'s own tree ([`PutError::Subfolder`]):
///   the destination would sit inside what is being copied. A shortcut
///   is not refused: a launcher pointing at its own folder is harmless.
/// - a move into the folder that already holds `src`
///   ([`PutError::SameFolder`]): it would change nothing.
/// - a copy of anything but a file, a folder or a link (a FIFO, a socket, a
///   device), as an `InvalidInput` [`PutError::Io`].
///
/// A link lands as a link ([`super::links`]).
pub fn put_in(
    src: &Path,
    display_name: &str,
    is_app: bool,
    dir: &Path,
    op: DropOp,
    existing: &[String],
    shortcut: &dyn Fn(&str) -> Option<String>,
) -> Result<OsString, PutError> {
    put_in_with(src, display_name, is_app, dir, op, existing, shortcut, None)
}

/// [`put_in`], and with `replace` a copy or move onto a taken name goes over it:
/// a file takes the other file's place, a folder merges into the other, its files
/// replacing same-named ones ([`replace_into`]). `replace` is what the prompt saw
/// at that name ([`Seen`]): anything else there by now is not replaced, nor is a
/// file by a folder of the same name or the reverse; the put is numbered past it. What it goes over
/// is gone for good.
#[allow(clippy::too_many_arguments)]
pub fn put_in_with(
    src: &Path,
    display_name: &str,
    is_app: bool,
    dir: &Path,
    op: DropOp,
    existing: &[String],
    shortcut: &dyn Fn(&str) -> Option<String>,
    replace: Option<&Replacing>,
) -> Result<OsString, PutError> {
    let never = AtomicBool::new(false);
    put_in_until(
        src,
        display_name,
        is_app,
        None,
        dir,
        op,
        existing,
        shortcut,
        replace.map(Replacing::for_good).as_ref(),
        None,
        None,
        &never,
    )
    .map(|l| l.name)
    .map_err(|u| u.error)
}

/// Program file `src` written into `dir` as a launcher ([`crate::apps::write_launcher`]) under
/// its file name, numbered past a taken one, its names tagged with `tell` when given
/// ([`crate::apps::with_tell`]). Returns the file name it landed under.
pub fn put_program_in(src: &Path, dir: &Path, tell: Option<&str>) -> Result<OsString, PutError> {
    let file_name = (src.file_name())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no file name"))?;
    Ok(write_program(src, dir, file_name, tell)?)
}

fn write_program(
    src: &Path,
    dir: &Path,
    file_name: &OsStr,
    tell: Option<&str>,
) -> io::Result<OsString> {
    let text = crate::apps::read_desktop_file(src)?;
    let text = match tell {
        Some(tell) => crate::apps::with_tell(&text, tell),
        None => text,
    };
    at_free_name(dir, file_name, false, |dest| {
        crate::apps::write_launcher(dest, &text)
    })
}

/// Where [`put_in_until`] put an item.
#[derive(Debug)]
pub(crate) struct Landing {
    /// The file name it landed under, byte for byte.
    pub name: OsString,
    /// It took the place of what held that name, rather than landing
    /// beside it.
    pub replaced: bool,
    /// A move another client removed or saved over since it landed ([`Swap::Overtaken`]): there is
    /// nothing to undo.
    pub overtaken: bool,
    /// A move whose old folder's `.hidden` listed it: the line went
    /// with the move ([`crate::hidden::carry`]).
    pub unlisted: bool,
    /// What a copy left out, or a move left where it was.
    pub left: LeftOut,
    /// What a moved link said before the move gave it a new text ([`Link::rewritten`]).
    pub relinked: Option<PathBuf>,
    pub elsewhere: Elsewhere,
    pub over: Over,
}

impl Landing {
    fn new((name, replaced): (OsString, bool)) -> Landing {
        Landing {
            name,
            replaced,
            overtaken: false,
            unlisted: false,
            left: LeftOut::default(),
            relinked: None,
            elsewhere: Elsewhere::new(),
            over: Over::default(),
        }
    }

    fn leaving(self, left: LeftOut) -> Landing {
        Landing { left, ..self }
    }

    /// Takes the name of moved `src` off its old folder's list, unless entries skipped on the move
    /// keep the original there. The new folder's list gains nothing.
    fn unlist(&mut self, src: &Path, dir: &Path) {
        let gone = std::fs::symlink_metadata(src).is_err();
        match gone.then(|| crate::hidden::carry(src, &dir.join(&self.name))) {
            None => {}
            Some(Ok(unlisted)) => self.unlisted = unlisted,
            Some(Err(e)) => log::warn!(
                "reprisefs: moved {}, but not its .hidden line: {e}",
                src.display()
            ),
        }
    }
}

/// Why [`put_in_until`] put nothing, or not all of an item.
#[derive(Debug)]
pub(crate) struct Unlanded {
    pub error: PutError,
    /// A folder merge had merged part of the item before `error`; that part stays.
    pub merged: bool,
    /// What it did all the same: that part, or a file it sent to the bin that could not go back.
    pub over: Over,
}

impl From<PutError> for Unlanded {
    fn from(error: PutError) -> Unlanded {
        Unlanded {
            error,
            merged: false,
            over: Over::default(),
        }
    }
}

impl From<io::Error> for Unlanded {
    fn from(e: io::Error) -> Unlanded {
        PutError::Io(e).into()
    }
}

/// Moves the file `src` into another folder `dir` as `name`, numbered past what holds it.
pub(crate) fn move_as(
    src: &Path,
    dir: &Path,
    name: &OsStr,
    stop: &AtomicBool,
) -> Result<Landing, Unlanded> {
    if same_folder(src, dir) {
        return Err(PutError::SameFolder.into());
    }
    let (name, left) = move_numbered(src, dir, name, None, stop)?;
    let mut landed = Landing::new((name, false)).leaving(left);
    landed.unlist(src, dir);
    Ok(landed)
}

/// Moves the file `src` into another folder `dir` as `name`; None when something holds that name.
pub(crate) fn move_if_free(
    src: &Path,
    dir: &Path,
    name: &OsStr,
    stop: &AtomicBool,
) -> Result<Option<Landing>, Unlanded> {
    if same_folder(src, dir) {
        return Err(PutError::SameFolder.into());
    }
    go_on(stop)?;
    let to = dir.join(name);
    let left = match crate::trash::move_whole_until(src, &to, stop) {
        Ok(left) => left,
        Err(e) if held(&e, &to) => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let mut landed = Landing::new((name.to_owned(), false)).leaving(left);
    landed.unlist(src, dir);
    Ok(Some(landed))
}

/// [`put_in_with`], with a folder copy stopped by `stop` as
/// [`copy_dir_until`] stops it, and a program's launcher tagged with `tell`
/// ([`crate::apps::with_tell`]). `with` is where the target of link `src` landed, from `dir`, when
/// it went along ([`links::Turn::target`]). A file `replace` goes over goes to `bins`, but for those
/// it calls gone for good ([`Replacing::gone`]).
#[allow(clippy::too_many_arguments)]
pub(crate) fn put_in_until(
    src: &Path,
    display_name: &str,
    is_app: bool,
    tell: Option<&str>,
    dir: &Path,
    op: DropOp,
    existing: &[String],
    shortcut: &dyn Fn(&str) -> Option<String>,
    replace: Option<&Replacing>,
    bins: Option<&Bins>,
    with: Option<&Path>,
    stop: &AtomicBool,
) -> Result<Landing, Unlanded> {
    let mut did = Over::default();
    let put = put_over(
        src,
        display_name,
        is_app,
        tell,
        dir,
        op,
        existing,
        shortcut,
        (replace, bins, &mut did),
        with,
        stop,
    );
    match put {
        Ok(landing) => Ok(Landing {
            over: did,
            ..landing
        }),
        Err(unlanded) => Err(Unlanded {
            over: did,
            ..unlanded
        }),
    }
}

/// [`put_in_until`], noting in `did` what it went over.
#[allow(clippy::too_many_arguments)]
fn put_over(
    src: &Path,
    display_name: &str,
    is_app: bool,
    tell: Option<&str>,
    dir: &Path,
    op: DropOp,
    existing: &[String],
    shortcut: &dyn Fn(&str) -> Option<String>,
    (replace, bins, did): (Option<&Replacing>, Option<&Bins>, &mut Over),
    with: Option<&Path>,
    stop: &AtomicBool,
) -> Result<Landing, Unlanded> {
    // Only what the prompt saw, and only by its own kind.
    let over = |dest: &Path| replace.filter(|r| r.seen.still(dest) && same_kind(src, dest));
    let landing = |swap: Swap, name: OsString| match swap {
        Swap::Replaced => Landing::new((name, true)),
        Swap::Overtaken => Landing {
            overtaken: true,
            ..Landing::new((name, false))
        },
        Swap::Numbered(other) => {
            log::info!(
                "reprisefs: {} changed after the prompt; {} landed as {} instead",
                dir.join(&name).display(),
                src.display(),
                other.to_string_lossy()
            );
            Landing::new((other, false))
        }
        Swap::Displaced(aside) => {
            log::info!(
                "reprisefs: {} changed after the prompt; it was moved aside to {}",
                dir.join(&name).display(),
                aside.to_string_lossy()
            );
            Landing::new((name, false))
        }
    };
    let file_name = src
        .file_name()
        .map(OsStr::to_owned)
        .unwrap_or_else(|| display_name.into());
    let same_dir = same_folder(src, dir);
    if into_own_tree(src, dir, op, is_app) {
        return Err(PutError::Subfolder.into());
    }
    if let Some(asked) = replace.and_then(|r| r.folder.as_ref())
        && *asked != resolved(dir)
    {
        return Err(io::Error::other(reprisekit::tr!("put-link-changed")).into());
    }
    match op {
        DropOp::Move if !is_app && same_dir => Err(PutError::SameFolder.into()),
        DropOp::Move if !is_app => {
            let dest = dir.join(&file_name);
            let link = Link::of(src, dir, with)?.filter(Link::rewritten);
            let mut landed = if let Some(r) = over(&dest) {
                let (swap, left, elsewhere) =
                    replace_into(src, &dest, link.as_ref(), true, (r, bins), stop, did)?;
                Landing {
                    elsewhere,
                    ..landing(swap, file_name).leaving(left)
                }
            } else {
                // Never `fs::rename` straight over the destination: that
                // would delete whatever shares the name without a word. A
                // taken name is numbered past instead.
                go_on(stop)?;
                let says = link.as_ref().map(|l| l.says.as_path());
                let (name, left) = move_numbered(src, dir, &file_name, says, stop)?;
                Landing::new((name, false)).leaving(left)
            };
            landed.unlist(src, dir);
            landed.relinked = link.map(|l| l.was);
            Ok(landed)
        }
        DropOp::Move | DropOp::Copy => {
            let name = if is_app || !same_dir {
                file_name
            } else {
                crate::names::copy_name(&file_name.to_string_lossy(), existing).into()
            };
            // Told to replace, a copy takes the place of what holds its
            // name. Otherwise, and for a program's launcher or a copy
            // into its own folder, a taken name is numbered past.
            if !is_app
                && !same_dir
                && let Some(r) = over(&dir.join(&name))
            {
                let dest = dir.join(&name);
                let link = Link::of(src, dir, with)?;
                let (swap, left, elsewhere) =
                    replace_into(src, &dest, link.as_ref(), false, (r, bins), stop, did)?;
                return Ok(Landing {
                    elsewhere,
                    ..landing(swap, name).leaving(left)
                });
            }
            if is_app {
                go_on(stop)?;
                let name = write_program(src, dir, &name, tell)?;
                return Ok(Landing::new((name, false)));
            }
            let link = Link::of(src, dir, with)?;
            let (dest, left) = copy_numbered(src, dir, &name, link.as_ref(), stop)?;
            Ok(
                Landing::new((dest.file_name().map(OsStr::to_owned).unwrap_or(name), false))
                    .leaving(left),
            )
        }
        DropOp::Shortcut => {
            let name = crate::names::shortcut_name(display_name, existing);
            let text = shortcut(&name).ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    reprisekit::tr!("shortcut-unwritable-name"),
                )
            })?;
            go_on(stop)?;
            let dest = unique_path(dir, format!("{name}.desktop"));
            crate::apps::write_launcher(&dest, &text)?;
            Ok(Landing::new((
                dest.file_name().map(OsStr::to_owned).unwrap_or(name.into()),
                false,
            )))
        }
    }
}
