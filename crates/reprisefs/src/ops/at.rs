//! `*at()` calls relative to an open folder, for walks that must not follow a link.

use super::copy::Ident;
use super::unfit::fuse_block;
#[cfg(test)]
use crate::flock::tests::{Share, remembered, remembered_as};
use crate::replace::Seen;
use std::ffi::{CStr, CString, OsStr};
use std::fs::{File, Metadata};
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

#[cfg(test)]
thread_local! {
    /// Tests: the drive knows no `RENAME_NOREPLACE`, as NFS does not.
    pub(crate) static NO_NOREPLACE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Tests: what [`stat_fd`] fails with for a file whose name was unlinked.
    pub(crate) static NAMELESS: std::cell::Cell<Option<i32>> = const { std::cell::Cell::new(None) };
}

/// `renameat2(RENAME_NOREPLACE)`; without it a file is hard-linked then unlinked, or renamed over
/// an empty one ([`rename_over_own`]). A taken name is `EEXIST` either way.
pub(crate) fn rename_free(
    from_dir: BorrowedFd,
    from: &CStr,
    to_dir: BorrowedFd,
    to: &CStr,
) -> io::Result<()> {
    rename_into((from_dir, from), (to_dir, to), false)
}

/// [`rename_free`]. `own` says that no other program takes the name `to`: then nothing is linked,
/// as the unlink after it would remove what a program saved as `from` in between.
pub(crate) fn rename_into(
    (from_dir, from): (BorrowedFd, &CStr),
    (to_dir, to): (BorrowedFd, &CStr),
    own: bool,
) -> io::Result<()> {
    super::make_room(&proc_path(to_dir).join(OsStr::from_bytes(to.to_bytes())))?;
    let rename = |flags| {
        #[cfg(test)]
        if NO_NOREPLACE.get() && flags == libc::RENAME_NOREPLACE {
            return Err(io::Error::from_raw_os_error(libc::EINVAL));
        }
        #[cfg(test)]
        let flags = if super::unfit::on_share(to_dir) { 0 } else { flags };
        // SAFETY: both names are NUL-terminated and both folders are open.
        let rc = unsafe {
            libc::renameat2(
                from_dir.as_raw_fd(),
                from.as_ptr(),
                to_dir.as_raw_fd(),
                to.as_ptr(),
                flags,
            )
        };
        match rc {
            0 => Ok(()),
            _ => Err(io::Error::last_os_error()),
        }
    };
    rename_free_by(rename, (from_dir, from), (to_dir, to), own)
}

/// `rename` is `renameat2` with the flags given.
pub(crate) fn rename_free_by(
    rename: impl Fn(libc::c_uint) -> io::Result<()>,
    (from_dir, from): (BorrowedFd, &CStr),
    (to_dir, to): (BorrowedFd, &CStr),
    own: bool,
) -> io::Result<()> {
    let taken = || io::Error::from_raw_os_error(libc::EEXIST);
    // For the flag an SMB share looks at the name and then replaces what came there meanwhile.
    if super::unfit::on_share(to_dir) {
        if stat_fd(from_dir)?.st_dev != stat_fd(to_dir)?.st_dev {
            return Err(io::Error::from_raw_os_error(libc::EXDEV));
        }
        // No link and unlink: the server's own recycle bin keeps the old name, a program elsewhere
        // that has the file open refuses to let it go, and a read-only file ends up hidden.
        if stat_at(from_dir, from)?.st_mode & libc::S_IFMT != libc::S_IFDIR {
            return rename_over_own(rename, libc::RENAME_NOREPLACE, to_dir, to);
        }
    }
    match rename(libc::RENAME_NOREPLACE) {
        Err(e) if super::unsupported(&e) => {
            // Elsewhere the look tells nothing: sshfs numbers each name, and NFS remembers. It asks
            // the drive, so it comes before all that has to follow each other fast.
            let dir = proc_path(from_dir);
            let program = || super::put::fs_type(&dir).is_some_and(|fs| fuse_block(&dir, fs));
            let looks = !own && !super::parts::is_part(from) && program();
            // NFS links the file it remembers here, and unlinks the one that has the name by now.
            let was = (!own).then(|| stat_at_now(from_dir, from)).transpose()?;
            let was = was.filter(|was| !was.is_dir());
            // SAFETY: both names are NUL-terminated and both folders are open.
            let linked = was.is_some()
                && unsafe {
                    libc::linkat(
                        from_dir.as_raw_fd(),
                        from.as_ptr(),
                        to_dir.as_raw_fd(),
                        to.as_ptr(),
                        0,
                    )
                } == 0;
            let e = io::Error::last_os_error();
            #[cfg(test)]
            if linked && super::put::SOFT_LINK.get() {
                std::fs::remove_file(path_in(to_dir, to))?;
                std::os::unix::fs::symlink(path_in(from_dir, from), path_in(to_dir, to))?;
            }
            // mergerfs can make a symbolic link, which leads nowhere once `from` is gone.
            let same = |now: &Metadata| was.as_ref().is_some_and(|was| super::put::alike(was, now));
            let soft = |now: Metadata| now.is_symlink() && !same(&now);
            if linked && std::fs::symlink_metadata(path_in(to_dir, to)).is_ok_and(soft) {
                super::unlink_at(to_dir, to, 0)?;
            } else if linked {
                #[cfg(test)]
                crate::testfs::dead::at(
                    "linked",
                    &proc_path(to_dir).join(OsStr::from_bytes(to.to_bytes())),
                );
                let gone = match looks {
                    true => let_go((from_dir, from), (to_dir, to)),
                    false => super::unlink_at(from_dir, from, 0).map(|()| None),
                };
                let e = match gone {
                    Ok(None) => return Ok(()),
                    Ok(Some(other)) => return give_back(&other, from_dir, from),
                    Err(e) => e,
                };
                // The server may have done it, and only its answer got lost: the new name is all then.
                return match stat_at_now(from_dir, from) {
                    Err(gone) if gone.kind() == io::ErrorKind::NotFound => Ok(()),
                    Ok(_) => super::unlink_at(to_dir, to, 0).and(Err(e)),
                    Err(_) => Err(e),
                };
            }
            if !linked && was.is_some() && e.raw_os_error() == Some(libc::EEXIST) {
                return Err(taken());
            }
            match stat_at_now(to_dir, to) {
                Ok(_) => Err(taken()),
                Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
                Err(_) if was.is_some() => rename_over_own(rename, 0, to_dir, to),
                // A folder replaces at most an empty one, and nobody else takes a name of our own.
                Err(_) => rename(0),
            }
        }
        r => r,
    }
}

/// Takes the name `from` off the file that was linked to `to`. Another program can have saved one
/// there since, so what has the name goes to a hidden one first: returned if it is another file.
fn let_go(
    (dir, from): (BorrowedFd, &CStr),
    (to_dir, to): (BorrowedFd, &CStr),
) -> io::Result<Option<super::Part>> {
    let linked = open_at(to_dir, to, libc::O_PATH | libc::O_NOFOLLOW)?;
    let st = stat_fd(linked.as_fd())?;
    let id = (st.st_dev, st.st_ino);
    let aside = super::put::make_part(&proc_path(dir), |aside| {
        // First, so that no sweep takes another file for the one of this record.
        aside.made_as(linked.as_fd(), id);
        rename_into((dir, from), (dir, &c_name(aside.file_name().unwrap_or_default())?), true)
    })?;
    #[cfg(test)]
    crate::testfs::dead::at("aside", &path_in(dir, from));
    if id_now(cwd(), &c_path(&aside)?).is_ok_and(|now| now == id) {
        aside.give_up();
        return Ok(None);
    }
    Ok(Some(aside))
}

/// Gives another program's file its name `from` back, or the next free number of it.
fn give_back(hidden: &Path, dir: BorrowedFd, from: &CStr) -> io::Result<()> {
    super::rename_numbered(hidden, &path_in(dir, from)).map(drop).map_err(|e| {
        let why = reprisekit::ioerr::why(&e);
        io::Error::other(reprisekit::tr!(
            "move-other-hidden",
            name = from.to_string_lossy().as_ref(),
            hidden = hidden.file_name().unwrap_or_default().to_string_lossy().as_ref(),
            why = why.trim_end_matches('.'),
        ))
    })
}

/// `rename` of a file to `to`, with the flags `free` while nothing has the name: an empty file of
/// ours takes it first. A program that opens that one meanwhile can still lose what it writes.
fn rename_over_own(
    rename: impl Fn(libc::c_uint) -> io::Result<()>,
    free: libc::c_uint,
    dir: BorrowedFd,
    to: &CStr,
) -> io::Result<()> {
    let made = match create_at(dir, to, 0o600) {
        Err(e) if e.raw_os_error() == Some(libc::EEXIST) => return Err(e),
        // A full drive takes no new file, but still another name.
        Err(_) => return rename(free),
        Ok(made) => made,
    };
    // An SMB share told the number as it made the file; a look would ask it again.
    let told = (free != 0).then(|| stat_fd(made.as_fd())).transpose()?;
    drop(made);
    let path = proc_path(dir).join(OsStr::from_bytes(to.to_bytes()));
    #[cfg(test)]
    crate::testfs::dead::at("name held", &path);
    let empty = || super::stat_now(&path).map(|now| (now.len() == 0).then(|| now.ino()));
    let Some(own) = told.map_or_else(empty, |st| Ok(Some(st.st_ino)))? else {
        return Err(io::Error::from_raw_os_error(libc::EEXIST));
    };
    let done = rename(0);
    // After another error, such as a lost connection, the name may hold the file already. An SMB
    // share says that a file is busy while a program elsewhere has it open.
    let refused = |e: &io::Error| {
        use io::ErrorKind::{NotFound, PermissionDenied, ResourceBusy};
        cannot_replace(e) || matches!(e.kind(), NotFound | PermissionDenied | ResourceBusy)
    };
    if !done.as_ref().is_err_and(refused) || !empty().is_ok_and(|now| now == Some(own)) {
        return done;
    }
    if let Err(e) = super::unlink_at(dir, to, 0) {
        let left = super::stat_now(&path).ok().filter(|now| (now.len(), now.ino()) == (0, own));
        let left = left.zip(hold(dir).ok());
        OWN_LEFT.set(left.map(|(now, dir)| (dir, to.to_owned(), Seen::of_meta(&now))));
        return Err(e);
    }
    rename(free)
}

thread_local! {
    /// The empty file that [`rename_over_own`] could not remove again: its folder, name and look.
    static OWN_LEFT: std::cell::Cell<Option<(OwnedFd, CString, Seen)>> =
        const { std::cell::Cell::new(None) };
}

/// Removes the empty file that a refused rename left on this thread, while nobody changed it: a
/// Retry would take the name for another's.
pub(crate) fn remove_own_left() {
    let Some((dir, name, left)) = OWN_LEFT.take() else { return };
    let now = super::stat_now(&path_in(dir.as_fd(), &name)).map(|now| Seen::of_meta(&now));
    if now.is_ok_and(|now| left.renamed(now).is_some())
        && super::unlink_at(dir.as_fd(), &name, 0).is_err()
    {
        OWN_LEFT.set(Some((dir, name, left)));
    }
}

/// Whether a rename over a file failed with `e` as the drive replaces none.
pub(crate) fn cannot_replace(e: &io::Error) -> bool {
    use libc::{EEXIST, ENOSYS, EOPNOTSUPP, EPERM, EXDEV};
    matches!(e.raw_os_error(), Some(EEXIST | EPERM | EXDEV | ENOSYS | EOPNOTSUPP))
}

pub(crate) fn cwd() -> BorrowedFd<'static> {
    // SAFETY: AT_FDCWD is valid for the whole process as an *at() base.
    unsafe { BorrowedFd::borrow_raw(libc::AT_FDCWD) }
}

pub(crate) fn c_path(p: &Path) -> io::Result<CString> {
    Ok(CString::new(p.as_os_str().as_bytes())?)
}

/// `name` as one path step: a NUL or a `/` in it is refused.
pub(crate) fn c_name(name: &OsStr) -> io::Result<CString> {
    if name.as_bytes().contains(&b'/') {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(CString::new(name.as_bytes())?)
}

pub(crate) fn open_at(dir: BorrowedFd, name: &CStr, flags: libc::c_int) -> io::Result<OwnedFd> {
    open_mode_at(dir, name, flags, 0)
}

/// [`open_at`] with the `mode` of the file that `O_CREAT` or `O_TMPFILE` in `flags` makes.
pub(crate) fn open_mode_at(
    dir: BorrowedFd,
    name: &CStr,
    flags: libc::c_int,
    mode: libc::mode_t,
) -> io::Result<OwnedFd> {
    let flags = flags | libc::O_CLOEXEC;
    // SAFETY: `name` is NUL-terminated and `dir` is open (or AT_FDCWD).
    let fd = unsafe { libc::openat(dir.as_raw_fd(), name.as_ptr(), flags, mode as libc::c_uint) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `fd` was just opened and is owned by nothing else.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

/// `openat2(2)` of `path` from `dir` with `resolve` flags, retrying the `EAGAIN` the kernel
/// returns when a rename or mount races a `..` step under `RESOLVE_BENEATH`/`RESOLVE_IN_ROOT`.
pub(crate) fn open_resolved(
    dir: BorrowedFd,
    path: &CStr,
    flags: libc::c_int,
    resolve: u64,
) -> io::Result<OwnedFd> {
    // SAFETY: an all-zero `open_how` is a valid value of a plain C struct.
    let mut how: libc::open_how = unsafe { std::mem::zeroed() };
    how.flags = (flags | libc::O_CLOEXEC) as u64;
    how.resolve = resolve;
    retry_raced(|| {
        // SAFETY: `path` is NUL-terminated, `how` is an `open_how` of the size passed, and
        // `dir` is an open folder.
        let fd = unsafe {
            libc::syscall(
                libc::SYS_openat2,
                dir.as_raw_fd(),
                path.as_ptr(),
                &how,
                std::mem::size_of::<libc::open_how>(),
            )
        };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `fd` was just opened and is owned by nothing else.
        Ok(unsafe { OwnedFd::from_raw_fd(fd as i32) })
    })
}

pub(crate) const RACED_TRIES: usize = 16;

/// `call` again while it fails with `EAGAIN`, at most [`RACED_TRIES`] times in all.
pub(crate) fn retry_raced<T>(mut call: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let mut tries = 1;
    loop {
        match call() {
            Err(e) if e.raw_os_error() == Some(libc::EAGAIN) && tries < RACED_TRIES => tries += 1,
            r => return r,
        }
    }
}

/// A link at `name` fails with `ELOOP` unless `follow`.
pub(crate) fn open_dir(dir: BorrowedFd, name: &CStr, follow: bool) -> io::Result<OwnedFd> {
    let nofollow = if follow { 0 } else { libc::O_NOFOLLOW };
    open_at(dir, name, libc::O_RDONLY | libc::O_DIRECTORY | nofollow)
}

/// Open for writing; any entry already there, a link included, fails with `AlreadyExists`.
pub(crate) fn create_at(dir: BorrowedFd, name: &CStr, mode: libc::mode_t) -> io::Result<OwnedFd> {
    open_mode_at(dir, name, libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW, mode)
}

pub(crate) fn mkdir_at(dir: BorrowedFd, name: &CStr, mode: libc::mode_t) -> io::Result<()> {
    // SAFETY: `name` is NUL-terminated and `dir` is open.
    match unsafe { libc::mkdirat(dir.as_raw_fd(), name.as_ptr(), mode) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

pub(crate) fn symlink_at(target: &CStr, dir: BorrowedFd, name: &CStr) -> io::Result<()> {
    // SAFETY: both strings are NUL-terminated and `dir` is open.
    match unsafe { libc::symlinkat(target.as_ptr(), dir.as_raw_fd(), name.as_ptr()) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

pub(crate) fn read_link_at(dir: BorrowedFd, name: &CStr) -> io::Result<CString> {
    let mut buf = vec![0u8; libc::PATH_MAX as usize];
    // SAFETY: `name` is NUL-terminated, `dir` is open and `buf` is writable for its length.
    let n = unsafe {
        libc::readlinkat(dir.as_raw_fd(), name.as_ptr(), buf.as_mut_ptr().cast(), buf.len())
    };
    let n = usize::try_from(n).map_err(|_| io::Error::last_os_error())?;
    if n >= buf.len() {
        return Err(io::Error::from_raw_os_error(libc::ENAMETOOLONG));
    }
    buf.truncate(n);
    Ok(CString::new(buf)?)
}

/// The path that leads to what `fd` has open.
pub(crate) fn proc_path(fd: BorrowedFd) -> PathBuf {
    format!("/proc/self/fd/{}", fd.as_raw_fd()).into()
}

/// `dir`, or where the open folder is that it leads to as a [`proc_path`].
pub(crate) fn led_to(dir: &Path) -> PathBuf {
    let real = dir.starts_with("/proc/self/fd").then(|| std::fs::read_link(dir).ok());
    real.flatten().unwrap_or_else(|| dir.to_path_buf())
}

/// The path that leads to `name` in the folder open as `dir`.
pub(crate) fn path_in(dir: BorrowedFd, name: &CStr) -> PathBuf {
    proc_path(dir).join(OsStr::from_bytes(name.to_bytes()))
}

/// An `O_PATH` descriptor on the entry open as `fd`: it keeps the inode and asks the drive nothing.
pub(crate) fn hold(fd: BorrowedFd) -> io::Result<OwnedFd> {
    open_at(cwd(), &c_path(&proc_path(fd))?, libc::O_PATH)
}

/// Holds what `path` names, a link itself, while another file takes its name: FAT frees a replaced
/// file at its last close, the new name on the stick before its data. None if [`moved_aside`].
pub(crate) fn keep_open(path: &Path) -> Option<OwnedFd> {
    let old = open_at(cwd(), &c_path(path).ok()?, libc::O_PATH | libc::O_NOFOLLOW).ok()?;
    (!moved_aside(&old)).then_some(old)
}

/// Whether the drive of `held`, open here, first moves it aside when another file takes its name,
/// as an NFS client does: nothing has the name for that moment. Asks the server.
pub(crate) fn moved_aside(held: impl AsFd) -> bool {
    super::put::fs_type(&proc_path(held.as_fd())) == Some(libc::NFS_SUPER_MAGIC as u64)
}

/// The `statfs` type of the file system `file` is on.
pub(crate) fn fs_type(file: impl AsFd) -> io::Result<u64> {
    let file = file.as_fd();
    #[cfg(test)]
    if let Some(answer) = crate::flock::tests::type_on_share(file) {
        return answer;
    }
    type_at(&proc_path(file), || {
        let mut fs = std::mem::MaybeUninit::<libc::statfs>::uninit();
        // SAFETY: `file` is open and `fs` points at room for a statfs.
        if unsafe { libc::fstatfs(file.as_raw_fd(), fs.as_mut_ptr()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: fstatfs returned 0, so it filled `fs`.
        Ok(unsafe { fs.assume_init() }.f_type as u64)
    })
}

thread_local! {
    /// The SMB share that this thread met last: its [`super::fileio::unique_mount_id`] and type.
    static SHARE: std::cell::Cell<Option<(u64, u64)>> = const { std::cell::Cell::new(None) };
}

/// What `ask` tells of `path`. It is asked once for all of an SMB share, which sends each `statfs`
/// to its server.
pub(super) fn type_at(path: &Path, ask: impl FnOnce() -> io::Result<u64>) -> io::Result<u64> {
    let mount = || super::fileio::unique_mount_id(path);
    if let Some((share, fs)) = SHARE.get()
        && mount() == Some(share)
    {
        return Ok(fs);
    }
    let fs = ask()?;
    if super::unfit::SERVED.contains(&fs) {
        SHARE.set(mount().map(|share| (share, fs)));
    }
    Ok(fs)
}

/// Whether `moved`, looked at under its new name, is the item `held`, which was `id` before. It is
/// compared with what `held` is now, as an overlay copy-up gives a lower file a new id.
pub(crate) fn is_held(moved: &libc::stat, held: BorrowedFd, id: crate::undo::FileId) -> bool {
    let now = match stat_fd(held) {
        Ok(st) => (st.st_dev, st.st_ino),
        // libfuse finds a file by its name: ntfs-3g and libfuse 2 say ENOENT once [`rename_free`]
        // unlinked the one it was held under, libfuse 3 ESTALE.
        Err(e) if matches!(e.raw_os_error(), Some(libc::ENOENT | libc::ESTALE)) => id,
        Err(_) => return false,
    };
    (moved.st_dev, moved.st_ino) == now
}

pub(crate) fn stat_fd(fd: BorrowedFd) -> io::Result<libc::stat> {
    #[cfg(test)]
    if let Some(e) = NAMELESS.get()
        && std::fs::read_link(proc_path(fd))?.as_os_str().as_bytes().ends_with(b" (deleted)")
    {
        return Err(io::Error::from_raw_os_error(e));
    }
    // SAFETY: a zeroed `stat` is a valid out-buffer and `fd` is open.
    unsafe {
        let mut st: libc::stat = std::mem::zeroed();
        match libc::fstat(fd.as_raw_fd(), &mut st) {
            0 => Ok(st),
            _ => Err(io::Error::last_os_error()),
        }
    }
}

/// The device and inode of [`statx_now`].
pub(crate) fn id_now(dir: BorrowedFd, name: &CStr) -> io::Result<crate::undo::FileId> {
    let st = statx_now(dir, name)?;
    Ok((libc::makedev(st.stx_dev_major, st.stx_dev_minor), st.stx_ino))
}

/// The `statx` of `name` in `dir` (of `dir` when empty), no link followed, asked of the drive anew:
/// a FUSE drive's entries answer from the kernel's cache for a second after they went.
pub(super) fn statx_now(dir: BorrowedFd, name: &CStr) -> io::Result<libc::statx> {
    // SAFETY: an all-zero statx is a valid value for the call to fill.
    let mut st: libc::statx = unsafe { std::mem::zeroed() };
    let flags = libc::AT_EMPTY_PATH | libc::AT_SYMLINK_NOFOLLOW | libc::AT_STATX_FORCE_SYNC;
    // SAFETY: `dir` is open, `name` is NUL-terminated and `st` outlives the call.
    let r = unsafe {
        libc::statx(dir.as_raw_fd(), name.as_ptr(), flags, libc::STATX_BASIC_STATS, &mut st)
    };
    match r {
        0 => Ok(st),
        _ => Err(io::Error::last_os_error()),
    }
}

/// As [`super::stat_now`], the folder first: NFS looks the name up again once that changed.
pub(crate) fn stat_at_now(dir: BorrowedFd, name: &CStr) -> io::Result<Metadata> {
    #[cfg(test)]
    crate::testfs::dead::at("ask", &path_in(dir, name));
    #[cfg(test)]
    if let Some(Ok(old)) = remembered(&path_in(dir, name)) {
        return old.metadata();
    }
    super::fileio::ask_sshfs(dir, name)?;
    id_now(dir, c"")?;
    id_now(dir, name)?;
    std::fs::symlink_metadata(path_in(dir, name))
}

/// What the file at a name is to one who looks for the file that was there.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Is {
    Another,
    /// By its number, or number and birth. It may have been written since.
    Known,
    /// Its size and time are the same too, or do not matter.
    Unchanged,
}

impl Is {
    pub(crate) fn unchanged(is_it: bool) -> Is {
        if is_it { Is::Unchanged } else { Is::Another }
    }
}

/// What has `name` in `dir` now, None if that is another. An SMB `share` answers for a name from a
/// file that a program here has open under it, also once another is there. False for a folder.
pub(crate) fn still_there(
    dir: BorrowedFd,
    name: &CStr,
    share: bool,
    is_it: impl Fn(&Metadata) -> Is,
) -> io::Result<Option<Metadata>> {
    // No program here has the file open by its name in another case, which most servers ignore.
    let there = share.then(|| in_another_case(dir, name)).flatten();
    if there.as_ref().is_some_and(|there| is_it(there) != Is::Another) {
        return Ok(there);
    }
    let now = stat_at_now(dir, name)?;
    let is = is_it(&now);
    if is == Is::Another {
        return Ok(None);
    }
    // With `noserverino` a name keeps the number and the birth of the first file that had it. The
    // birth decides only on a file written since: a Samba that keeps none tells two for one file.
    let same = |there: &Metadata| {
        let born = || now.created().ok() == there.created().ok();
        Ident::of(&now).alike(&Ident::of(there)) && (is == Is::Unchanged || born())
    };
    let told = !share
        || now.nlink() != 0 && there.map_or_else(|| linked_as(dir, name, same), |st| same(&st));
    Ok(told.then_some(now))
}

/// [`still_there`] for the item `path`.
pub(crate) fn path_still_there(
    path: &Path,
    is_it: impl Fn(&Metadata) -> Is,
) -> io::Result<Option<Metadata>> {
    let (dir, name) = super::parent_and_name(path)?;
    // Asked for in another case, a folder has the kernel drop the server's numbers for the mount.
    let share = super::unfit::on_share(&dir) && !super::is_dir_at(dir.as_fd(), &name)?;
    still_there(dir.as_fd(), &name, share, is_it)
}

/// Whether a new hard link to `name` is the `same` file: the server makes it to the one that has
/// the name now. True where [`refuses_links`].
fn linked_as(dir: BorrowedFd, name: &CStr, same: impl Fn(&Metadata) -> bool) -> bool {
    match super::put::link_part(&path_in(dir, name), &proc_path(dir)) {
        Ok(link) => {
            let there = std::fs::symlink_metadata(&link);
            link.give_up();
            there.is_ok_and(|there| same(&there))
        }
        Err(e) => refuses_links(&e),
    }
}

/// Whether a hard link that failed with `e` tells nothing about a change of the file: the drive has
/// none or no room, or the file is another user's.
pub(super) fn refuses_links(e: &io::Error) -> bool {
    use libc::{EACCES, EDQUOT, ENOSPC, EOPNOTSUPP, EPERM, EROFS};
    matches!(e.raw_os_error(), Some(EPERM | EACCES | EROFS | EOPNOTSUPP | ENOSPC | EDQUOT))
}

/// None also for a file without any name left, which an earlier look can have left in memory.
fn in_another_case(dir: BorrowedFd, name: &CStr) -> Option<Metadata> {
    #[cfg(test)]
    assert!(!super::is_dir_at(dir, name).unwrap_or(false), "{name:?} is a folder");
    let mut other = name.to_bytes().to_vec();
    // The last letter: "readme" and "Readme" stand in one folder more often than "a.txt" and "a.txT".
    *other.iter_mut().rfind(|c| c.is_ascii_alphabetic())? ^= 0x20;
    let other = CString::new(other).ok()?;
    let held = open_at(dir, &other, libc::O_PATH | libc::O_NOFOLLOW);
    #[cfg(test)]
    let held = remembered_as(Share::Nocase, &path_in(dir, name)).map_or(held, |old| Ok(old.into()));
    let held = held.ok()?;
    // On a mount with `nocase` both names are one to the kernel, which then tells the open file.
    let named = std::fs::read_link(proc_path(held.as_fd())).ok()?;
    if named.file_name()?.as_bytes() != other.to_bytes() {
        return None;
    }
    #[cfg(test)]
    let held = remembered_as(Share::Looked, &path_in(dir, name)).map_or(held, OwnedFd::from);
    statx_now(held.as_fd(), c"").ok()?;
    File::from(held).metadata().ok().filter(|st| st.nlink() != 0)
}

pub(crate) fn stat_at(dir: BorrowedFd, name: &CStr) -> io::Result<libc::stat> {
    // SAFETY: a zeroed `stat` is a valid out-buffer; `name` is NUL-terminated.
    unsafe {
        let mut st: libc::stat = std::mem::zeroed();
        let flags = libc::AT_SYMLINK_NOFOLLOW;
        match libc::fstatat(dir.as_raw_fd(), name.as_ptr(), &mut st, flags) {
            0 => Ok(st),
            _ => Err(io::Error::last_os_error()),
        }
    }
}
