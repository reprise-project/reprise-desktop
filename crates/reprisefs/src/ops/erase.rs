use super::at::{Is, open_at, open_dir, path_in, proc_path, stat_at, stat_fd, still_there};
use super::copy::{Ident, Made, in_tree};
use super::left::{LeftOut, Stayed, Why};
use super::put::fs_type;
use super::unfit::{fuse_block, renumbers};
use super::{
    cut_off_stays, may_be_cut_off, refuse_cut_off, refuse_holding_mount, refuse_mount_point,
};
use crate::progress::Meter;
use crate::props::FUSE;
use crate::undo::{FileId, ItemId};
use std::ffi::{CStr, CString};
use std::fs::Metadata;
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, IntoRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// A folder goes with everything under it. A mount point, or a folder holding one, is refused
/// before anything goes, as is what [`refuse_cut_off`] keeps.
pub fn erase(path: &Path) -> io::Result<()> {
    refuse_cut_off(path)?;
    erase_tree(path, None, |_| Is::Unchanged)
}

/// Erases `path` while it is the item `asked`, whose question told of [`super::drives_cut_off`]; a
/// cancel stops with `Interrupted`, and a folder swapped for a link is not followed.
pub(crate) fn erase_asked(
    path: &Path,
    asked: Option<Marked>,
    meter: Option<&Meter>,
) -> io::Result<()> {
    // A pause can last until another program saved over the name, so the look comes after it.
    if let Some(m) = meter {
        m.hold()?;
    }
    let is = |now: &Metadata| asked.map_or(Is::Another, |asked| asked.is(now, path));
    super::parts::erase_warned(path, || erase_tree(path, meter, is))
}

/// An item as a question about erasing it saw it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Marked {
    id: ItemId,
    /// ext4 gives the number of an item just deleted to the next one made.
    born: Option<SystemTime>,
    dir: bool,
    /// Its size and time.
    written: (u64, Option<SystemTime>),
}

impl Marked {
    pub fn at(path: &Path) -> Option<Marked> {
        std::fs::symlink_metadata(path).ok().map(|m| Marked::of(&m))
    }

    pub(crate) fn of(m: &Metadata) -> Marked {
        let written = (m.len(), m.modified().ok());
        Marked { id: ItemId::of(m), born: m.created().ok(), dir: m.is_dir(), written }
    }

    fn is(&self, now: &Metadata, path: &Path) -> Is {
        let now_is = Marked::of(now);
        // exFAT gives a folder another birth with each item renamed into it.
        let same_birth = self.born == now_is.born || self.dir && renumbers(path);
        // sshfs numbers names and tells no births. A folder's time changes with what is put into it.
        let told = || self.born.is_some() || self.dir || !numbers_names(path);
        match self.id.still(&now_is.id, path) {
            true if self.written == now_is.written => Is::Unchanged,
            true if self.dir == now_is.dir && same_birth && told() => Is::Known,
            _ => Is::Another,
        }
    }
}

/// Whether a file that takes the name `path` over may get the number of the one before it, as on
/// what a FUSE program mounts from no device.
fn numbers_names(path: &Path) -> bool {
    let program =
        |dir: &Path| fs_type(dir).is_none_or(|fs| fs == FUSE as u64 && !fuse_block(dir, fs));
    path.parent().is_none_or(program)
}

/// Refuses `path`, which holds `now`, unless that is `asked`, what a question about it saw there.
pub(crate) fn still_asked(path: &Path, asked: Option<Marked>, now: &Metadata) -> io::Result<()> {
    match asked.is_some_and(|asked| asked.is(now, path) != Is::Another) {
        true => Ok(()),
        false => Err(replaced()),
    }
}

fn replaced() -> io::Error {
    io::Error::other(reprisekit::tr!("delete-item-replaced"))
}

/// Removes from folder `path`, the original of a move, only what a copy of it made: an entry
/// skipped, added since the listing or no longer as the copy read it stays, and so do the folders
/// holding it. One it cannot remove stays too, and the walk goes on. Returns the entries changed or
/// stuck, and what of `path` stayed: [`Stayed::Whole`] when it is no longer the folder the copy
/// listed. A walk that stops part way names `path` itself as stuck too. An error is a refusal
/// before the walk.
pub(crate) fn erase_made(path: &Path, made: &Made) -> io::Result<LeftOut> {
    refuse_mount_point(path)?;
    if may_be_cut_off(path) {
        return Err(cut_off_stays());
    }
    let meta = match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(LeftOut::default()),
        meta => meta?,
    };
    if !made.id().still(&Ident::of(&meta), path) {
        return Ok(LeftOut::whole(Why::Changed));
    }
    refuse_holding_mount(path)?;
    let (parent, name) = parent_and_name(path)?;
    let mut failed = Failures::default();
    let id = made.id().file_id();
    match remove_tree_at(parent.as_fd(), &name, None, Some(&mut failed), Some(made), Tree::Theirs) {
        Ok(false) => Ok(failed.left),
        Ok(true) => Ok(LeftOut { stayed: Stayed::Part(id), ..failed.left }),
        Err(e) => {
            log::warn!(
                "reprisefs: erasing the original {} stopped part way, and what is left stays: {e}",
                path.display()
            );
            let mut left = LeftOut::default();
            left.add(PathBuf::new(), Why::Stuck(reprisekit::ioerr::why(&e)));
            left.absorb(Path::new(""), failed.left);
            if crate::undo::file_id(path) == Some(id) {
                left.stayed = Stayed::Part(id);
            }
            Ok(left)
        }
    }
}

/// What [`erase_at`] could not remove: how many entries, and the first one's error. `left`
/// names them, with what [`erase_made`] kept as changed.
#[derive(Debug, Default)]
pub(crate) struct Failures {
    pub count: usize,
    pub first: Option<io::Error>,
    pub left: LeftOut,
}

impl Failures {
    pub(crate) fn add(&mut self, e: io::Error) {
        self.count += 1;
        self.first.get_or_insert(e);
    }

    /// `e`, met at `path` under the folder removed.
    fn add_at(&mut self, path: PathBuf, e: io::Error) {
        self.left.add(path.clone(), Why::Stuck(reprisekit::ioerr::why(&e)));
        self.add(in_tree(&path, e));
    }
}

/// Erases `name`, which no one is to see again, as far as it goes: folders its owner cannot write
/// are opened up first, and mounted drives stay. The error is the first of what stays.
pub(crate) fn erase_wholly_at(dir: BorrowedFd, name: &CStr) -> io::Result<()> {
    let mut failed = Failures::default();
    let done = match is_dir_at(dir, name) {
        Ok(true) => {
            let tree = Tree::Built(None);
            remove_tree_at(dir, name, None, Some(&mut failed), None, tree).map(drop)
        }
        Ok(false) => unlink_at(dir, name, 0),
        Err(e) => Err(e),
    };
    match done {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        done => done.and(failed.first.map_or(Ok(()), Err)),
    }
}

/// `path` names it for the mount checks. With `failed` it goes on past what it cannot remove: the
/// error is then `name` itself failing, or what stops the walk, as a folder replaced meanwhile.
pub(crate) fn erase_at(
    dir: BorrowedFd,
    name: &CStr,
    path: &Path,
    meter: Option<&Meter>,
    failed: Option<&mut Failures>,
) -> io::Result<()> {
    refuse_mount_point(path)?;
    if !is_dir_at(dir, name)? {
        unlink_at(dir, name, 0)?;
        if let Some(m) = meter {
            m.removed();
        }
        return Ok(());
    }
    refuse_holding_mount(path)?;
    remove_tree_at(dir, name, meter, failed, None, Tree::Theirs).map(drop)
}

/// Whether `name` in the folder open as `dir` is a folder, not a link to one.
pub(crate) fn is_dir_at(dir: BorrowedFd, name: &CStr) -> io::Result<bool> {
    Ok(stat_at(dir, name)?.st_mode & libc::S_IFMT == libc::S_IFDIR)
}

pub(crate) fn unlink_at(dir: BorrowedFd, name: &CStr, flags: libc::c_int) -> io::Result<()> {
    // SAFETY: `name` is NUL-terminated and outlives the call; `dir` is an open folder.
    if unsafe { libc::unlinkat(dir.as_raw_fd(), name.as_ptr(), flags) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Removes an empty folder. On NTFS the names beside it can be out of reach until its own folder is
/// flushed.
pub(crate) fn remove_dir(path: &Path) -> io::Result<()> {
    std::fs::remove_dir(path)?;
    super::sync_each(&[path.parent().unwrap_or(path).to_path_buf()])
}

/// Counted on `meter` (an item, a pause and cancel between two) or only stepping this thread's job.
/// Refused unless `is_it` takes what the path holds right before it goes.
fn erase_tree(
    path: &Path,
    meter: Option<&Meter>,
    is_it: impl Fn(&Metadata) -> Is,
) -> io::Result<()> {
    refuse_mount_point(path)?;
    let meta = super::at::path_still_there(path, is_it)?.ok_or_else(replaced)?;
    if !meta.is_dir() {
        std::fs::remove_file(path)?;
        if let Some(m) = meter {
            m.removed();
        }
        return Ok(());
    }
    refuse_holding_mount(path)?;
    let (parent, name) = parent_and_name(path)?;
    remove_tree_at(parent.as_fd(), &name, meter, None, None, Tree::Theirs).map(drop)
}

/// `path` is a tree a copy built ([`Tree::Built`] with `id`), a lone file or link too.
pub(crate) fn remove_built(path: &Path, id: Option<FileId>) -> io::Result<()> {
    let (parent, name) = parent_and_name(path)?;
    let st = stat_at(parent.as_fd(), &name)?;
    if st.st_mode & libc::S_IFMT == libc::S_IFDIR {
        return remove_tree_at(parent.as_fd(), &name, None, None, None, Tree::Built(id)).map(drop);
    }
    if id.is_some_and(|id| id != (st.st_dev, st.st_ino)) {
        return Err(io::Error::other(reprisekit::tr!("erase-folder-replaced")));
    }
    unlink_at(parent.as_fd(), &name, 0)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Tree {
    /// The user's: a folder its owner cannot write stops the walk, or with `failed` stays.
    Theirs,
    /// One a copy built, or one no one is to see again: each folder its owner cannot list, enter or
    /// write is opened up first, and with an id the top goes only while it is still that folder.
    Built(Option<FileId>),
}

/// The folder holding `path`, held `O_PATH` as a base for `*at` calls, and `path`'s name in it.
/// `O_PATH` needs only search permission, so a folder its owner can write but not list serves.
pub(crate) fn parent_and_name(path: &Path) -> io::Result<(std::fs::File, CString)> {
    use std::os::unix::ffi::OsStrExt;
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "no folder to erase"));
    };
    let parent = if parent.as_os_str().is_empty() { Path::new(".") } else { parent };
    let parent =
        open_at(super::at::cwd(), &super::at::c_path(parent)?, libc::O_PATH | libc::O_DIRECTORY)?;
    Ok((parent.into(), CString::new(name.as_bytes())?))
}

/// The folders [`remove_tree_at`] keeps open on its way down; one above them is closed and
/// opened again as the `..` of the folder below it when the walk climbs back to it.
pub(crate) const OPEN_LEVELS: usize = 64;

struct Level<'m> {
    name: CString,
    fd: Option<OwnedFd>,
    ino: u64,
    left: Vec<(CString, bool)>,
    /// Something under it stayed, so it stays too.
    kept: bool,
    /// What a copy made of its entries, when only that goes.
    made: Option<&'m Made>,
    /// With `made`: it is no longer the folder the copy listed (None), or these entries the copy
    /// made are another kind now. Each stays.
    changed: Option<Vec<CString>>,
}

/// Children first, without following a link or entering another file system. Iterative, so depth
/// costs no stack. An entry that fails is named by its path under `name` ([`in_tree`]) and stops
/// the walk, or with `failed` joins it ([`settle`]). With `made`, only the entries it holds go
/// ([`erase_made`]). Returns whether `name` stayed.
pub(super) fn remove_tree_at(
    parent: BorrowedFd,
    name: &CStr,
    meter: Option<&Meter>,
    mut failed: Option<&mut Failures>,
    made: Option<&Made>,
    tree: Tree,
) -> io::Result<bool> {
    let keep_going = failed.is_some();
    let dev = Mount::of(parent)?;
    let share = made.is_some() && super::unfit::on_share(parent);
    let mut stack = vec![level(parent, name, dev, made, tree)?];
    // The id names the top only.
    let tree = match tree {
        Tree::Built(_) => Tree::Built(None),
        Tree::Theirs => Tree::Theirs,
    };
    note_changed(&mut stack, &mut failed);
    loop {
        let top = stack.len() - 1;
        match stack[top].left.pop() {
            Some((child, is_dir)) => {
                match meter {
                    Some(m) => m.hold()?,
                    None => crate::progress::step(),
                }
                let entry = stack[top].made.and_then(|m| m.get(os(&child)));
                let made = entry.and_then(|e| e.folder());
                // No spare room at a level left behind: a tree can be very deep.
                if stack[top].left.is_empty() {
                    stack[top].left = Vec::new();
                }
                let at = reopen(&mut stack, None, dev).map_err(|e| stopped(e, keep_going))?;
                let half = entry.is_some() && may_be_cut_off(&path_in(at, &child));
                let stays = if half {
                    settle(&mut failed, under(&stack, &child), cut_off_stays())?
                } else if is_dir {
                    match level(at, &child, dev, made, tree) {
                        Ok(next) => {
                            stack.push(next);
                            if let Some(far) = stack.len().checked_sub(OPEN_LEVELS + 1) {
                                stack[far].fd = None;
                            }
                            note_changed(&mut stack, &mut failed);
                            false
                        }
                        Err(e) => settle(&mut failed, under(&stack, &child), e)?,
                    }
                } else if entry.is_some_and(|e| {
                    // No share renumbers, and asking for its type costs a call for each file.
                    let still = |now: &Metadata| match (e.id(), Ident::of(now)) {
                        (made, now) if share => made.matches(&now),
                        (made, now) => made.still(&now, &path_in(at, &child)),
                    };
                    changed(still_there(at, &child, share, |now| Is::unchanged(still(now))))
                }) {
                    if let Some(f) = failed.as_deref_mut() {
                        f.left.add(under(&stack, &child), Why::Changed);
                    }
                    true
                } else {
                    match unlink_at(at, &child, 0) {
                        Ok(()) => {
                            if let Some(m) = meter {
                                m.removed();
                            }
                            false
                        }
                        Err(e) => settle(&mut failed, under(&stack, &child), e)?,
                    }
                };
                stack[top].kept |= stays;
            }
            None => {
                let done = stack.pop().expect("a level is left");
                let up = match stack.is_empty() {
                    true => parent,
                    false => reopen(&mut stack, done.fd.as_ref(), dev)
                        .map_err(|e| stopped(e, keep_going))?,
                };
                // Some file servers refuse to remove a folder that is still open.
                drop(done.fd);
                let stays = done.kept
                    || match unlink_at(up, &done.name, libc::AT_REMOVEDIR) {
                        Ok(()) => false,
                        Err(e) => settle(&mut failed, under(&stack, &done.name), e)?,
                    };
                match stack.last_mut() {
                    Some(above) => above.kept |= stays,
                    None => return Ok(stays),
                }
            }
        }
    }
}

/// Names in `failed`'s `left` what the newest of `levels` found changed ([`Level::changed`]).
fn note_changed(levels: &mut [Level<'_>], failed: &mut Option<&mut Failures>) {
    let (Some(f), Some((last, above))) = (failed.as_deref_mut(), levels.split_last_mut()) else {
        return;
    };
    match last.changed.take() {
        None => f.left.add(under(above, &last.name), Why::Changed),
        Some(names) => {
            for n in names {
                let path = under(above, &last.name).join(os(&n));
                f.left.add(path, Why::Changed);
            }
        }
    }
}

/// Without `failed` the walk stops with `e`; with it the entry is counted and stays (true), unless
/// it is already gone.
fn settle(failed: &mut Option<&mut Failures>, path: PathBuf, e: io::Error) -> io::Result<bool> {
    let Some(failures) = failed else {
        return Err(in_tree(&path, e));
    };
    if e.kind() == io::ErrorKind::NotFound {
        return Ok(false);
    }
    failures.add_at(path, e);
    Ok(true)
}

/// A walk that goes on past failures never stops as NotFound, which reads as the entry already
/// gone.
fn stopped(e: io::Error, keep_going: bool) -> io::Error {
    match keep_going && e.kind() == io::ErrorKind::NotFound {
        true => io::Error::other(e),
        false => e,
    }
}

/// The path of `name`, in the last of `levels`, under the first; empty for the first itself.
fn under(levels: &[Level<'_>], name: &CStr) -> PathBuf {
    use std::os::unix::ffi::OsStrExt;
    let Some((_, below)) = levels.split_first() else {
        return PathBuf::new();
    };
    let part = |n: &CStr| Path::new(std::ffi::OsStr::from_bytes(n.to_bytes())).to_path_buf();
    below.iter().map(|l| part(&l.name)).chain([part(name)]).collect()
}

/// The mount an item lies on: its device, and the mount's id where statx gives one, which also
/// tells apart a bind mount of the same file system.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Mount {
    dev: libc::dev_t,
    id: Option<u64>,
}

impl Mount {
    pub(crate) fn of(fd: BorrowedFd) -> io::Result<Mount> {
        Ok(Mount::with(fd, &stat_fd(fd)?))
    }

    pub(crate) fn with(fd: BorrowedFd, st: &libc::stat) -> Mount {
        Mount { dev: st.st_dev, id: super::fileio::mount_id(fd) }
    }
}

/// Open folder `name` in `at` and list it; one on another mount than `dev` is refused. With
/// `made`, the listing keeps only the entries a copy made as the kind they are now, and the folder
/// stays when that drops any, or whole when it is no longer the folder the copy listed.
fn level<'m>(
    at: BorrowedFd,
    name: &CStr,
    dev: Mount,
    made: Option<&'m Made>,
    tree: Tree,
) -> io::Result<Level<'m>> {
    let fd = match tree {
        Tree::Theirs => open_dir(at, name, false)?,
        Tree::Built(id) => open_built(at, name, dev, id)?,
    };
    let st = stat_fd(fd.as_fd())?;
    if Mount::with(fd.as_fd(), &st) != dev {
        return Err(other_mount());
    }
    let mut left = entries_at(fd.as_fd())?;
    #[cfg(test)]
    LISTED.with_borrow(|f| f.as_ref().map(|f| f(os(name))));
    let listed = left.len();
    let mut kept = false;
    let mut changed = Some(Vec::new());
    if let Some(made) = made {
        if !made.id().still(&Ident::of_stat(&st), &proc_path(at).join(os(name))) {
            left.clear();
            kept = true;
            changed = None;
        }
        left.retain(|(n, is_dir)| match made.get(os(n)) {
            Some(e) if e.folder().is_some() == *is_dir => true,
            Some(_) => {
                changed.get_or_insert_default().push(n.clone());
                false
            }
            None => false,
        });
    }
    Ok(Level {
        name: name.to_owned(),
        kept: kept || left.len() < listed,
        left,
        ino: st.st_ino,
        fd: Some(fd),
        made,
        changed,
    })
}

fn other_mount() -> io::Error {
    io::Error::new(io::ErrorKind::ResourceBusy, reprisekit::tr!("erase-holds-mount"))
}

/// [`open_dir`] of folder `name` in `at` for [`Tree::Built`], first giving its owner read, write
/// and search on it where it lacks one, through a descriptor held on the folder, never by name.
/// One on another mount than `dev`, or not `id`, is refused untouched.
fn open_built(at: BorrowedFd, name: &CStr, dev: Mount, id: Option<FileId>) -> io::Result<OwnedFd> {
    use std::os::unix::fs::PermissionsExt;
    let held = open_at(at, name, libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW)?;
    let st = stat_fd(held.as_fd())?;
    if Mount::with(held.as_fd(), &st) != dev {
        return Err(other_mount());
    }
    if id.is_some_and(|id| id != (st.st_dev, st.st_ino)) {
        return Err(io::Error::other(reprisekit::tr!("erase-folder-replaced")));
    }
    if st.st_mode & 0o700 != 0o700 {
        // fchmod refuses an O_PATH descriptor; its /proc link resolves to the folder it holds.
        let mode = std::fs::Permissions::from_mode((st.st_mode & 0o7777) | 0o700);
        std::fs::set_permissions(format!("/proc/self/fd/{}", held.as_raw_fd()), mode)?;
    }
    open_at(held.as_fd(), c".", libc::O_RDONLY | libc::O_DIRECTORY)
}

/// True also after a look that failed, so nothing unverified is removed, unless the entry is gone.
fn changed(still: io::Result<Option<Metadata>>) -> bool {
    still.map_or_else(|e| e.kind() != io::ErrorKind::NotFound, |still| still.is_none())
}

fn os(name: &CStr) -> &std::ffi::OsStr {
    use std::os::unix::ffi::OsStrExt;
    std::ffi::OsStr::from_bytes(name.to_bytes())
}

#[cfg(test)]
type Listed = Option<Box<dyn Fn(&std::ffi::OsStr)>>;

#[cfg(test)]
thread_local! {
    /// Tests: how many [`reopen`] calls on this thread pass before one fails, stopping the walk.
    pub(super) static REOPENS_BEFORE_FAIL: std::cell::Cell<Option<usize>> =
        const { std::cell::Cell::new(None) };
    /// Tests: how many closed folders [`reopen`] opened again on this thread.
    static REOPENED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Tests: run with each folder's name once a removal on this thread has listed it.
    pub(crate) static LISTED: std::cell::RefCell<Listed> =
        const { std::cell::RefCell::new(None) };
    /// Tests: the inode of a folder whose listing on this thread breaks off after one name.
    pub(crate) static BREAKS_OFF: std::cell::Cell<Option<libc::ino_t>> =
        const { std::cell::Cell::new(None) };
}

/// The open folder of `stack`'s last level. One closed on the way down is opened again as the `..`
/// of `below`, and fails when that is no longer the folder it listed.
fn reopen<'a>(
    stack: &'a mut [Level<'_>],
    below: Option<&OwnedFd>,
    dev: Mount,
) -> io::Result<BorrowedFd<'a>> {
    let replaced = || io::Error::other(reprisekit::tr!("erase-folder-replaced"));
    #[cfg(test)]
    if let Some(n) = REOPENS_BEFORE_FAIL.get() {
        REOPENS_BEFORE_FAIL.set(n.checked_sub(1));
        if n == 0 {
            return Err(replaced());
        }
    }
    let (last, above) = stack.split_last_mut().expect("a level is left");
    if last.fd.is_none() {
        #[cfg(test)]
        REOPENED.set(REOPENED.get() + 1);
        let named = |e| in_tree(&under(above, &last.name), e);
        let below = below.ok_or_else(replaced)?;
        let fd = open_dir(below.as_fd(), c"..", false).map_err(named)?;
        let st = stat_fd(fd.as_fd()).map_err(named)?;
        if Mount::with(fd.as_fd(), &st) != dev || st.st_ino != last.ino {
            return Err(replaced());
        }
        last.fd = Some(fd);
    }
    Ok(last.fd.as_ref().expect("opened above").as_fd())
}

/// The names of an open folder with their `d_type`, `.` and `..` left out. A listing that breaks off
/// ends with its error.
struct Entries(*mut libc::DIR);

impl Entries {
    /// Lists the folder open as `dir`, on a descriptor of its own that a program started meanwhile
    /// does not inherit.
    fn new(dir: BorrowedFd) -> io::Result<Entries> {
        let copy = dir.try_clone_to_owned()?;
        // SAFETY: `copy` is an open folder descriptor; the stream owns it once `fdopendir` succeeds.
        let stream = unsafe { libc::fdopendir(copy.as_raw_fd()) };
        if stream.is_null() {
            return Err(io::Error::last_os_error());
        }
        let _ = copy.into_raw_fd();
        // The copy shares `dir`'s offset, which an earlier listing left at the end.
        // SAFETY: `stream` is open.
        unsafe { libc::rewinddir(stream) };
        Ok(Entries(stream))
    }
}

impl Iterator for Entries {
    type Item = io::Result<(CString, u8)>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            // SAFETY: errno is this thread's.
            unsafe { *libc::__errno_location() = 0 };
            // SAFETY: `self.0` is an open stream this value alone holds.
            let ent = unsafe { libc::readdir(self.0) };
            if ent.is_null() {
                // Null is the end and an error alike; errno tells them apart.
                let e = io::Error::last_os_error();
                return (e.raw_os_error() != Some(0)).then_some(Err(e));
            }
            // SAFETY: `readdir` returned a valid entry whose `d_name` is NUL-terminated and stays
            // until the next `readdir`; it is copied out before that.
            let (name, kind) = unsafe { (CStr::from_ptr((*ent).d_name.as_ptr()), (*ent).d_type) };
            if name != c"." && name != c".." {
                return Some(Ok((name.to_owned(), kind)));
            }
        }
    }
}

impl Drop for Entries {
    fn drop(&mut self) {
        // SAFETY: `self.0` is an open stream this value alone holds.
        unsafe { libc::closedir(self.0) };
    }
}

/// The names in the folder open as `dir`, each with whether it is a folder (not a link to one). A
/// listing that breaks off fails whole.
pub(crate) fn entries_at(dir: BorrowedFd) -> io::Result<Vec<(CString, bool)>> {
    let entries = Entries::new(dir)?;
    #[cfg(test)]
    let entries = {
        let breaks = BREAKS_OFF.get() == Some(stat_fd(dir)?.st_ino);
        let error = breaks.then(|| Err(io::Error::from_raw_os_error(libc::EIO)));
        entries.take(if breaks { 1 } else { usize::MAX }).chain(error)
    };
    whole(dir, entries)
}

/// [`entries_at`] of `dir` from its `entries`, the first error among them failing it.
fn whole(
    dir: BorrowedFd,
    entries: impl Iterator<Item = io::Result<(CString, u8)>>,
) -> io::Result<Vec<(CString, bool)>> {
    entries
        .map(|entry| {
            let (name, kind) = entry?;
            let is_dir = match kind {
                libc::DT_UNKNOWN => is_dir_at(dir, &name).unwrap_or(false),
                kind => kind == libc::DT_DIR,
            };
            Ok((name, is_dir))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisebus::testsession::TestDir as _;

    #[test]
    fn an_entry_whose_stat_fails_counts_as_changed_unless_it_is_gone() {
        let failed = |errno| changed(Err(io::Error::from_raw_os_error(errno)));
        assert!(failed(libc::EIO) && failed(libc::ESTALE));
        assert!(!failed(libc::ENOENT));
    }

    /// `top` in `dir` with folders named `d` nested `depth` deep in it, past what a path can name.
    fn nested(dir: &Path, depth: usize) -> PathBuf {
        let top = dir.join("top");
        std::fs::create_dir(&top).unwrap();
        let mut at = OwnedFd::from(std::fs::File::open(&top).unwrap());
        for _ in 0..depth {
            crate::ops::at::mkdir_at(at.as_fd(), c"d", 0o700).unwrap();
            at = open_dir(at.as_fd(), c"d", false).unwrap();
        }
        top
    }

    #[test]
    fn a_deep_removal_opens_each_folder_again_at_most_once() {
        const DEPTH: usize = OPEN_LEVELS * 40;
        let t = tempfile::tempdir().unwrap();
        let top = nested(t.path(), DEPTH);
        REOPENED.set(0);
        remove_built(&top, None).unwrap();
        assert!(!top.exists());
        assert!(REOPENED.get() <= DEPTH, "{} reopens", REOPENED.get());
        assert!(REOPENED.get() >= DEPTH - OPEN_LEVELS, "folders were closed");
    }

    #[test]
    fn a_removal_stops_when_a_folder_it_climbs_out_of_was_moved_elsewhere() {
        const MOVED: usize = 10;
        let t = tempfile::tempdir().unwrap();
        let depth = OPEN_LEVELS + MOVED + 5;
        let top = nested(t.path(), depth);
        let elsewhere = t.path().join("elsewhere");
        std::fs::create_dir_all(elsewhere.join("d")).unwrap();
        let from = top.join(["d"; MOVED].join("/"));
        let (to, listed) = (elsewhere.join("moved"), std::cell::Cell::new(0));
        LISTED.set(Some(Box::new(move |_| {
            listed.set(listed.get() + 1);
            if listed.get() == depth + 1 {
                std::fs::rename(&from, &to).unwrap();
            }
        })));
        let removed = remove_built(&top, None);
        LISTED.set(None);
        assert!(removed.is_err());
        assert!(elsewhere.join("d").exists() && elsewhere.join("moved").exists());
        assert!(top.join(["d"; MOVED - 1].join("/")).exists());
    }

    #[test]
    fn a_listing_that_breaks_off_is_an_error_and_not_a_short_list() {
        let t = tempfile::tempdir().unwrap();
        let dir = std::fs::File::open(t.path()).unwrap();
        let entry = |name: &CStr| Ok((name.to_owned(), libc::DT_REG));
        let broken = [entry(c"a"), Err(io::Error::from_raw_os_error(libc::ESTALE)), entry(c"b")];
        let e = whole(dir.as_fd(), broken.into_iter()).unwrap_err();
        assert_eq!(e.raw_os_error(), Some(libc::ESTALE));
        let list = whole(dir.as_fd(), [entry(c"a"), entry(c"b")].into_iter()).unwrap();
        assert_eq!(list, [(c"a".to_owned(), false), (c"b".to_owned(), false)]);
    }

    #[test]
    fn a_listing_holds_no_descriptor_a_started_program_inherits() {
        let t = tempfile::tempdir().unwrap();
        let dir = std::fs::File::open(t.path()).unwrap();
        let entries = Entries::new(dir.as_fd()).unwrap();
        // SAFETY: the stream is open as long as `entries`, and its descriptor with it.
        let flags = unsafe { libc::fcntl(libc::dirfd(entries.0), libc::F_GETFD) };
        assert!(flags >= 0 && flags & libc::FD_CLOEXEC != 0);
    }

    #[test]
    fn an_item_made_on_the_number_that_a_deleted_one_freed_is_another() {
        let t = tempfile::tempdir().unwrap();
        // What /proc holds has no birth.
        let [version, sys] = ["/proc/version", "/proc/sys"].map(PathBuf::from);
        let [fuse, f2fs] = [FUSE, libc::F2FS_SUPER_MAGIC].map(|fs| Some(fs as u64));
        for (path, fs, edited) in [
            (t.file("a.txt", "a"), None, Is::Known),
            (t.folder("out"), None, Is::Known),
            (version.clone(), fuse, Is::Another),
            (version, f2fs, Is::Known),
            (sys, fuse, Is::Known),
        ] {
            crate::ops::FS_TYPE.set(fs);
            let now = std::fs::symlink_metadata(&path).unwrap();
            let asked = Marked::of(&now);
            let earlier = |at: Option<SystemTime>| Some(at? - std::time::Duration::from_secs(1));
            let (born, written) =
                (earlier(asked.born), (asked.written.0, earlier(asked.written.1)));
            let is = |marked: Marked| marked.is(&now, &path);
            let row = format!("{} {fs:?}", path.display());
            assert!(is(asked) == Is::Unchanged, "{row}");
            assert!(is(Marked { written, ..asked }) == edited, "{row}");
            assert!(is(Marked { dir: !asked.dir, written, ..asked }) == Is::Another, "{row}");
            if born.is_some() {
                assert!(is(Marked { born, written, ..asked }) == Is::Another, "{row}");
                assert!(
                    is(Marked { born, ..asked }) == Is::Unchanged,
                    "a share that keeps no births"
                );
            }
        }
    }
}
