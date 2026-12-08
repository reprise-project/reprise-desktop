use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The regular file at `path` (links followed), at most `max` bytes, else `FileTooLarge`; a FIFO
/// or device is never opened (`InvalidInput`). Small files from a user's folders read here.
pub fn read_regular(path: &Path, max: u64) -> io::Result<Vec<u8>> {
    read_opened(&open_regular(path)?, max)
}

/// [`read_regular`] for a file that must not be a link: one at `path` is refused, never followed.
pub fn read_regular_nofollow(path: &Path, max: u64) -> io::Result<Vec<u8>> {
    read_opened(&open_regular_nofollow(path)?, max)
}

/// [`open_regular`] of `path` itself, never through a link.
pub fn open_regular_nofollow(path: &Path) -> io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    let held = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_NOFOLLOW)
        .open(path)?;
    reopen_held(held.into())
}

/// The regular file at `path` (links followed) opened to read; a FIFO or device is never opened
/// (`InvalidInput`), so the open cannot wait for a writer.
pub fn open_regular(path: &Path) -> io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    let held = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH)
        .open(path)?;
    reopen_held(held.into())
}

/// [`read_regular`] for a file held `O_PATH`.
pub(crate) fn read_held(held: OwnedFd, max: u64) -> io::Result<Vec<u8>> {
    read_opened(&reopen_held(held)?, max)
}

/// A file held `O_PATH`, reopened to read through `/proc/self/fd` only once it is known to be a
/// regular file.
fn reopen_held(held: OwnedFd) -> io::Result<std::fs::File> {
    reopen_held_as(held, false)
}

fn reopen_held_as(held: OwnedFd, write: bool) -> io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    let held = std::fs::File::from(held);
    if !held.metadata()?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    std::fs::OpenOptions::new()
        .read(true)
        .write(write)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(format!("/proc/self/fd/{}", held.as_raw_fd()))
}

/// [`read_regular`] for a file opened elsewhere (by a directory fd, or
/// with `O_NOFOLLOW`), which the opener gave `O_NONBLOCK | O_NOCTTY`.
pub(crate) fn read_opened(file: &std::fs::File, max: u64) -> io::Result<Vec<u8>> {
    use std::io::Read;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    let too_large = || io::Error::new(io::ErrorKind::FileTooLarge, format!("over {max} bytes"));
    if meta.len() > max {
        return Err(too_large());
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    // One byte past `max` tells a file that grew since the stat.
    file.take(max + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max {
        return Err(too_large());
    }
    Ok(bytes)
}

/// Create the temp file for a write-then-rename save of `path`, beside it
/// as `.{name}.{random}.tmp`. `O_EXCL` means a file or symlink someone
/// planted at that name is never opened or followed; a clash retries under
/// a fresh name. `mode` is the replaced file's, set past the umask; `None`
/// creates it 0666 under the umask like any new file.
pub fn create_temp_beside(
    path: &Path,
    mode: Option<std::fs::Permissions>,
) -> io::Result<(std::fs::File, PathBuf)> {
    create_temp_ending(path, mode, "tmp")
}

/// `.{name}.{random}.{suffix}` beside `path`.
fn temp_name(path: &Path, suffix: &str) -> PathBuf {
    use std::hash::{BuildHasher, Hasher};
    let dir = match path.parent() {
        Some(d) if !d.as_os_str().is_empty() => d,
        _ => Path::new("."),
    };
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    // RandomState keys are OS-random per thread and step on every call.
    let tag = std::hash::RandomState::new().build_hasher().finish();
    dir.join(format!(".{name}.{tag:016x}.{suffix}"))
}

/// The new file of a write-then-rename save of `path`: unnamed (`O_TMPFILE`) in its folder, so a
/// process killed while it fills leaves nothing behind, and named by [`create_temp_beside`] where
/// the file system has no unnamed files. Its name, if it has one.
fn new_file_beside(
    path: &Path,
    mode: Option<std::fs::Permissions>,
) -> io::Result<(std::fs::File, Option<PathBuf>)> {
    use std::os::unix::fs::OpenOptionsExt;
    let dir = match path.parent() {
        Some(d) if !d.as_os_str().is_empty() => d,
        _ => Path::new("."),
    };
    let unnamed = std::fs::OpenOptions::new()
        .write(true)
        .mode(if mode.is_some() { 0o600 } else { 0o666 })
        .custom_flags(libc::O_TMPFILE)
        .open(dir);
    match unnamed {
        Ok(f) => {
            if let Some(m) = mode {
                f.set_permissions(m)?;
            }
            Ok((f, None))
        }
        Err(e)
            if matches!(
                e.raw_os_error(),
                Some(libc::EOPNOTSUPP | libc::EISDIR | libc::EINVAL)
            ) =>
        {
            create_temp_beside(path, mode).map(|(f, tmp)| (f, Some(tmp)))
        }
        Err(e) => Err(e),
    }
}

/// Gives unnamed file `f` a temp name beside `path`, for the rename over it.
fn link_beside(f: &std::fs::File, path: &Path) -> io::Result<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let from = std::ffi::CString::new(format!("/proc/self/fd/{}", f.as_raw_fd()))?;
    for _ in 0..16 {
        let tmp = temp_name(path, "tmp");
        let to = std::ffi::CString::new(tmp.as_os_str().as_bytes())?;
        // SAFETY: both paths are NUL-terminated.
        let rc = unsafe {
            libc::linkat(
                libc::AT_FDCWD,
                from.as_ptr(),
                libc::AT_FDCWD,
                to.as_ptr(),
                libc::AT_SYMLINK_FOLLOW,
            )
        };
        if rc == 0 {
            return Ok(tmp);
        }
        let e = io::Error::last_os_error();
        if e.kind() != io::ErrorKind::AlreadyExists {
            return Err(e);
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

/// [`create_temp_beside`] named `.{name}.{random}.{suffix}`.
pub(crate) fn create_temp_ending(
    path: &Path,
    mode: Option<std::fs::Permissions>,
    suffix: &str,
) -> io::Result<(std::fs::File, PathBuf)> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut tries = 0;
    loop {
        let tmp = temp_name(path, suffix);
        let opened = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(if mode.is_some() { 0o600 } else { 0o666 })
            .open(&tmp);
        match opened {
            Ok(f) => {
                if let Some(m) = mode
                    && let Err(e) = f.set_permissions(m)
                {
                    let _ = std::fs::remove_file(&tmp);
                    return Err(e);
                }
                return Ok((f, tmp));
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && tries < 16 => tries += 1,
            Err(e) => return Err(e),
        }
    }
}

/// Write `bytes` to `path` through a temp file beside it and a rename
/// over the target, so neither a reader nor a crash sees half a file.
/// A symlinked target (a dotfiles checkout), dangling or not, is followed and
/// the real file written, so the link survives; a link into a folder that is not there (an
/// unmounted share) is an error, no folder made past it. The new file keeps the old one's mode,
/// and is synced before the rename so a crash cannot leave it empty. The
/// directory is synced after it, so the rename itself survives a crash.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    replace(path, bytes, false)
}

/// Read `path` (absent is empty, and with `reset` so is one not UTF-8), hand its text to `edit` and
/// [`write_atomic`] a changed result, under an exclusive `flock` on a `.lock` file beside it (the
/// rename replaces the target's inode). `edit`'s error comes back as `Ok(Err)`, nothing written.
pub fn locked_edit<E>(
    path: &Path,
    reset: bool,
    edit: impl FnOnce(&str) -> Result<String, E>,
) -> io::Result<Result<String, E>> {
    locked_with(path, || edited(path, reset, edit))?
}

/// Runs `f` under the `flock` [`locked_edit`] takes for `path`, so no editor writes `path` meanwhile.
pub fn locked_with<T>(path: &Path, f: impl FnOnce() -> T) -> io::Result<T> {
    let dir = match path.parent() {
        Some(d) if !d.as_os_str().is_empty() => d.to_path_buf(),
        _ => PathBuf::from("."),
    };
    std::fs::create_dir_all(&dir)?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "out".into());
    let lock = std::fs::File::create(dir.join(format!(".{name}.lock")))?;
    // SAFETY: a valid fd from the open file above; LOCK_EX blocks until the other editor is done.
    if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let _lock = crate::flock::Locked::new(lock);
    Ok(f())
}

fn edited<E>(
    path: &Path,
    reset: bool,
    edit: impl FnOnce(&str) -> Result<String, E>,
) -> io::Result<Result<String, E>> {
    let mut stale = false;
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        Err(e) if reset && e.kind() == io::ErrorKind::InvalidData => {
            stale = true;
            String::new()
        }
        Err(e) => return Err(e),
    };
    let out = match edit(&text) {
        Ok(out) => out,
        Err(e) => return Ok(Err(e)),
    };
    if out != text || stale {
        write_atomic(path, out.as_bytes())?;
    }
    Ok(Ok(out))
}

/// [`write_atomic`] for a file only its owner may read: the new file is 0600 whatever the old
/// one's mode was.
pub fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    replace(path, bytes, true)
}

fn replace(path: &Path, bytes: &[u8], private: bool) -> io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;
    let linked = std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink());
    let path = real_path(path)?;
    let dir = match path.parent() {
        Some(d) if !d.as_os_str().is_empty() => d,
        _ => Path::new("."),
    };
    if !linked {
        std::fs::create_dir_all(dir)?;
    } else if !dir.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("the link leads into {}, which is not there", dir.display()),
        ));
    }
    let mode = match private {
        true => Some(std::fs::Permissions::from_mode(0o600)),
        false => std::fs::metadata(&path).ok().map(|m| m.permissions()),
    };
    let (mut f, tmp) = create_temp_beside(&path, mode)?;
    let written = (|| {
        f.write_all(bytes)?;
        f.sync_all()?;
        std::fs::rename(&tmp, &path)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
        return written;
    }
    std::fs::File::open(dir)?.sync_all()
}

/// Where a write to `path` lands: its canonical path, or for one that does not resolve yet the end
/// of its chain of symlinks, so a dangling link stays a link.
pub fn real_path(path: &Path) -> io::Result<PathBuf> {
    match std::fs::canonicalize(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let at = dangling_target(path)?;
            Ok(
                match (at.parent().map(std::fs::canonicalize), at.file_name()) {
                    (Some(Ok(dir)), Some(name)) => dir.join(name),
                    _ => at,
                },
            )
        }
        found => found,
    }
}

/// The end of `path`'s chain of symlinks, each relative one read from its link's folder.
fn dangling_target(path: &Path) -> io::Result<PathBuf> {
    let mut at = path.to_path_buf();
    for _ in 0..40 {
        match std::fs::read_link(&at) {
            Ok(to) => at = at.parent().unwrap_or(Path::new(".")).join(to),
            Err(_) => return Ok(at),
        }
    }
    Err(io::Error::from_raw_os_error(libc::ELOOP))
}

/// Whether `path` is a file this process may not write, which [`write_document`] refuses, so a
/// save over it goes through Save As.
pub fn is_read_only(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: `c` is NUL-terminated.
    let refused = path.is_file() && unsafe { libc::access(c.as_ptr(), libc::W_OK) } != 0;
    refused
        && matches!(
            io::Error::last_os_error().raw_os_error(),
            Some(libc::EACCES | libc::EPERM | libc::EROFS)
        )
}

/// Write `bytes` over a file a user edits so a crash or full disk never leaves it truncated:
/// a new file, unnamed until it is synced so a kill leaves none, then a rename and a directory
/// sync. Keeps mode, xattrs and group. A symlink's target is replaced and a dangling one's
/// created. A hard-linked file, another user's file and one whose group the process cannot give
/// a new file are written in place ([`write_in_place`]), since a rename would cut the link or hand
/// the file to this user or group.
pub fn write_document(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    write_document_with(path, |mut f| f.write_all(bytes))
}

/// [`write_document`] of what `fill` writes into the new file, which starts empty.
pub fn write_document_with(
    path: &Path,
    fill: impl FnOnce(&std::fs::File) -> io::Result<()>,
) -> io::Result<()> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let resolved;
    let mut path = path;
    let mut meta = std::fs::symlink_metadata(path).ok();
    if meta.as_ref().is_some_and(|m| m.file_type().is_symlink())
        && let Ok(real) = std::fs::canonicalize(path)
    {
        resolved = real;
        path = &resolved;
        meta = std::fs::symlink_metadata(path).ok();
    }
    if meta.as_ref().is_some_and(|m| m.file_type().is_symlink()) {
        let f = std::fs::File::create(path)?;
        fill(&f)?;
        return f.sync_all();
    }
    let file = meta.as_ref().is_some_and(|m| m.is_file());
    if file {
        std::fs::OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
            .open(path)?;
    }
    #[cfg(test)]
    if let Some(swap) = AFTER_STAT.get() {
        swap(path);
    }
    if meta
        .as_ref()
        .is_some_and(|m| m.is_file() && (m.nlink() > 1 || m.uid() != euid()))
    {
        return write_in_place(path, fill);
    }
    let (f, mut tmp) = match new_file_beside(path, meta.as_ref().map(|m| m.permissions())) {
        // A file the user may write in a folder they may not: no temp file can sit beside it.
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied && file => {
            return write_in_place(path, fill);
        }
        made => made?,
    };
    // A group the process is not a member of cannot be given to the new file.
    if let Some(m) = &meta
        && f.metadata()?.gid() != m.gid()
        && std::os::unix::fs::fchown(&f, None, Some(m.gid())).is_err()
    {
        drop(f);
        if let Some(t) = &tmp {
            let _ = std::fs::remove_file(t);
        }
        return write_in_place(path, fill);
    }
    let written = (|| {
        if meta.is_some() {
            copy_xattrs(path, &f);
        }
        fill(&f)?;
        f.sync_all()?;
        let named = match &tmp {
            Some(t) => t.clone(),
            None => tmp.insert(link_beside(&f, path)?).clone(),
        };
        std::fs::rename(&named, path)
    })();
    if written.is_err() {
        if let Some(t) = &tmp {
            let _ = std::fs::remove_file(t);
        }
        return written;
    }
    // The directory sync makes the rename durable; a file system that refuses it does not fail the save.
    if let Some(dir) = tmp.as_deref().and_then(Path::parent)
        && let Ok(d) = std::fs::File::open(dir)
    {
        let _ = d.sync_all();
    }
    Ok(())
}

/// The most of a file [`write_in_place`] holds in memory as its backup; a larger one in a folder
/// the user cannot write is refused (`FileTooLarge`).
const HELD_BACKUP_MAX: u64 = 256 << 20;

/// Rewrites the regular file at `path` in its own inode. A synced copy of the old bytes, 0600,
/// waits beside it until the new ones are synced, and a failed write puts them back; in a folder
/// the user cannot write the copy is held in memory, up to [`HELD_BACKUP_MAX`]. Both files are
/// opened once and used only through their descriptors: a link or FIFO at `path` is refused
/// without blocking, and no `O_CREAT` open of `path` is made, which a sticky folder refuses for
/// another user's file.
pub(crate) fn write_in_place(
    path: &Path,
    fill: impl FnOnce(&std::fs::File) -> io::Result<()>,
) -> io::Result<()> {
    use std::io::Seek;
    use std::os::unix::fs::OpenOptionsExt;
    let held = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_NOFOLLOW)
        .open(path)?;
    let f = reopen_held_as(held.into(), true)?;
    let backup = match backup_beside(path, &f) {
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
            (&f).rewind()?;
            Backup::Held(read_opened(&f, HELD_BACKUP_MAX)?)
        }
        made => made?,
    };
    let written = (|| {
        f.set_len(0)?;
        (&f).rewind()?;
        fill(&f)?;
        f.sync_all()
    })();
    if let Err(e) = written {
        match restore(&f, &backup) {
            Ok(()) => backup.discard(),
            Err(r) => match &backup {
                Backup::Beside(_, at) => log::error!(
                    "restore {} from {}: {r}; the old text stays there",
                    path.display(),
                    at.display()
                ),
                Backup::Held(_) => log::error!("restore {}: {r}", path.display()),
            },
        }
        return Err(e);
    }
    backup.discard();
    Ok(())
}

/// The old bytes [`write_in_place`] puts back after a failed write: a copy beside the file, read
/// back only through its descriptor, or held in memory.
enum Backup {
    Beside(std::fs::File, PathBuf),
    Held(Vec<u8>),
}

impl Backup {
    fn discard(&self) {
        if let Backup::Beside(_, at) = self {
            let _ = std::fs::remove_file(at);
        }
    }
}

/// A synced 0600 copy of `old`, the file at `path`, beside it, open to read.
fn backup_beside(path: &Path, mut old: &std::fs::File) -> io::Result<Backup> {
    use std::os::unix::fs::PermissionsExt;
    let (mut copy, at) = create_temp_beside(path, Some(std::fs::Permissions::from_mode(0o600)))?;
    let copied = std::io::copy(&mut old, &mut copy)
        .and_then(|_| copy.sync_all())
        .and_then(|()| std::fs::File::open(format!("/proc/self/fd/{}", copy.as_raw_fd())));
    match copied {
        Ok(back) => Ok(Backup::Beside(back, at)),
        Err(e) => {
            let _ = std::fs::remove_file(&at);
            Err(e)
        }
    }
}

fn restore(mut f: &std::fs::File, backup: &Backup) -> io::Result<()> {
    use std::io::{Seek, Write};
    f.set_len(0)?;
    f.rewind()?;
    match backup {
        Backup::Beside(back, _) => {
            let mut back = back;
            back.rewind()?;
            std::io::copy(&mut back, &mut f)?;
        }
        Backup::Held(bytes) => f.write_all(bytes)?,
    }
    f.sync_all()
}

/// Give the fresh copy `to` the xattrs (trust from `from_file`, its data's source), mode and times
/// of `from`; xattrs first, as the mode may drop the write bit. Only a file's mode must succeed,
/// unless the file system keeps none (`EOPNOTSUPP`: gvfs's FUSE folder of a phone).
pub(crate) fn copy_meta(
    from: &Path,
    from_meta: &std::fs::Metadata,
    to: &std::fs::File,
    from_file: Option<&std::fs::File>,
) -> io::Result<()> {
    copy_xattrs_as(from, to, from_drive(from, to), from_file);
    match set_mode(to, from_meta.permissions()) {
        Err(e) if !from_meta.is_dir() && e.raw_os_error() != Some(libc::EOPNOTSUPP) => {
            return Err(e);
        }
        _ => {}
    }
    let mut times = std::fs::FileTimes::new();
    if let Ok(t) = from_meta.accessed() {
        times = times.set_accessed(t);
    }
    if let Ok(t) = from_meta.modified() {
        times = times.set_modified(t);
    }
    let _ = to.set_times(times);
    Ok(())
}

fn set_mode(to: &std::fs::File, mode: std::fs::Permissions) -> io::Result<()> {
    #[cfg(test)]
    if let Some(errno) = MODE_FAILS.get() {
        return Err(io::Error::from_raw_os_error(errno));
    }
    to.set_permissions(mode)
}

#[cfg(test)]
thread_local! {
    /// Tests: the errno every [`copy_meta`] mode change on this thread fails with.
    pub(crate) static MODE_FAILS: std::cell::Cell<Option<i32>> = const { std::cell::Cell::new(None) };
    /// Tests: the uid [`write_document`] takes this thread to run as.
    pub(crate) static EUID: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
    /// Tests: what [`write_document_with`] runs on the path once it has looked at the file.
    pub(crate) static AFTER_STAT: std::cell::Cell<Option<fn(&Path)>> = const { std::cell::Cell::new(None) };
}

/// The uid that owns a file this process creates.
fn euid() -> u32 {
    #[cfg(test)]
    if let Some(uid) = EUID.get() {
        return uid;
    }
    // SAFETY: geteuid has no preconditions and cannot fail.
    unsafe { libc::geteuid() }
}

/// Copy `from`'s extended attributes (no link followed) onto `to`, best effort: never file
/// capabilities or the trust marker, and nothing off a drive.
pub fn copy_xattrs(from: &Path, to: &std::fs::File) {
    copy_xattrs_as(from, to, from_drive(from, to), None);
}

/// Whether `from` is on a drive and `to` is on another mount ([`off_a_drive`]), by mount id: a
/// btrfs file's device number is its subvolume's, which the mount table never lists. Without
/// mount ids (a kernel before 5.8), one device counts as one mount.
fn from_drive(from: &Path, to: &std::fs::File) -> bool {
    let (src, dst) = (path_mount_id(from), mount_id(to));
    if src.is_some() && src == dst {
        return false;
    }
    if src.is_none() && dst.is_none() {
        use std::os::unix::fs::MetadataExt;
        let dev = |m: io::Result<std::fs::Metadata>| m.map(|m| m.dev()).ok();
        let from_dev = dev(std::fs::symlink_metadata(from));
        if from_dev.is_some() && from_dev == dev(to.metadata()) {
            return false;
        }
    }
    off_a_drive(mounts_with_id(src).as_deref(), src, dst)
}

/// How long one read of the mount table answers [`from_drive`] for the mounts it lists.
pub(super) const MOUNTS_FRESH: Duration = Duration::from_secs(2);

pub(super) type HeldMounts = Mutex<Option<(Instant, Arc<[u8]>)>>;

static MOUNTS: HeldMounts = Mutex::new(None);

/// The mount table `held` keeps, read again with `read` once it is [`MOUNTS_FRESH`] old or
/// when it lists no mount of device `dev`.
pub(super) fn mounts_for(
    held: &HeldMounts,
    dev: u64,
    now: Instant,
    read: impl FnOnce() -> Option<Vec<u8>>,
) -> Option<Arc<[u8]>> {
    mounts_listing(
        held,
        |info| crate::places::mount_points(info, dev).next().is_some(),
        now,
        read,
    )
}

/// [`mounts_for`], read again when the table held fails `lists`.
fn mounts_listing(
    held: &HeldMounts,
    lists: impl FnOnce(&[u8]) -> bool,
    now: Instant,
    read: impl FnOnce() -> Option<Vec<u8>>,
) -> Option<Arc<[u8]>> {
    let mut held = held
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((at, info)) = held.as_ref()
        && now.saturating_duration_since(*at) < MOUNTS_FRESH
        && lists(info)
    {
        return Some(info.clone());
    }
    let info: Arc<[u8]> = read()?.into();
    *held = Some((now, info.clone()));
    Some(info)
}

/// The id of the mount `file` is on, as mountinfo's first field names it.
pub(super) fn mount_id(file: &std::fs::File) -> Option<u64> {
    statx_mount_id(file.as_raw_fd(), c"", libc::AT_EMPTY_PATH)
}

/// The id of the mount `path` is on, no link followed.
pub(super) fn path_mount_id(path: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    statx_mount_id(libc::AT_FDCWD, &path, libc::AT_SYMLINK_NOFOLLOW)
}

fn statx_mount_id(dir: libc::c_int, path: &std::ffi::CStr, flags: libc::c_int) -> Option<u64> {
    // SAFETY: an all-zero statx is a valid value for the call to fill.
    let mut st: libc::statx = unsafe { std::mem::zeroed() };
    // SAFETY: `dir` is open or AT_FDCWD for the call, `path` is NUL-terminated and `st` outlives
    // it.
    let rc = unsafe {
        libc::statx(
            dir,
            path.as_ptr(),
            flags | libc::AT_STATX_DONT_SYNC,
            libc::STATX_MNT_ID,
            &mut st,
        )
    };
    (rc == 0 && st.stx_mask & libc::STATX_MNT_ID != 0).then_some(st.stx_mnt_id)
}

/// The mount table [`MOUNTS`] holds, read again when it does not list mount `id`.
fn mounts_with_id(id: Option<u64>) -> Option<Arc<[u8]>> {
    let id = id?;
    let lists = |info: &[u8]| crate::places::mount_point_by_id(info, id).is_some();
    mounts_listing(&MOUNTS, lists, Instant::now(), || {
        std::fs::read("/proc/self/mountinfo").ok()
    })
}

/// Whether `file` is on a drive ([`crate::places::drive_mount_id`]).
pub(crate) fn on_a_drive(file: &std::fs::File) -> bool {
    let id = mount_id(file);
    crate::places::drive_mount_id(mounts_with_id(id).as_deref(), id)
}

/// Where device `dev` is mounted when it is gvfs's FUSE mount ([`crate::places::gvfs_root`]), by
/// the mount table [`MOUNTS`] holds.
pub(crate) fn gvfs_root(dev: u64) -> Option<PathBuf> {
    mounts_for(&MOUNTS, dev, Instant::now(), || {
        std::fs::read("/proc/self/mountinfo").ok()
    })
    .and_then(|info| crate::places::gvfs_root(&info, dev))
}

/// Whether a copy from mount `src` onto mount `dst` leaves a drive, per `mountinfo`
/// ([`crate::places::drive_mount_id`]). A source the table cannot place counts as a drive.
pub(super) fn off_a_drive(mountinfo: Option<&[u8]>, src: Option<u64>, dst: Option<u64>) -> bool {
    (src.is_none() || src != dst) && crate::places::drive_mount_id(mountinfo, src)
}

/// [`copy_xattrs`], carrying nothing when `from_drive`. With `from_file`, the open file `to` was
/// copied from, the trust marker is made anew for `to` ([`crate::apps::carry_trust`]).
pub(super) fn copy_xattrs_as(
    from: &Path,
    to: &std::fs::File,
    from_drive: bool,
    from_file: Option<&std::fs::File>,
) {
    if from_drive {
        return;
    }
    use std::os::fd::AsRawFd;
    use std::os::unix::ffi::OsStrExt;
    let Ok(src) = std::ffi::CString::new(from.as_os_str().as_bytes()) else {
        return;
    };
    // SAFETY: `src` is NUL-terminated and `buf` is writable for `len`.
    let Some(names) = read_sized(|buf, len| unsafe { libc::llistxattr(src.as_ptr(), buf, len) })
    else {
        return;
    };
    for name in names.split(|&b| b == 0).filter(|n| !n.is_empty()) {
        if name == b"security.capability" {
            continue;
        }
        let Ok(name) = std::ffi::CString::new(name) else {
            continue;
        };
        if name.as_c_str() == crate::apps::TRUST_XATTR {
            if let Some(file) = from_file {
                let _ = crate::apps::carry_trust(file, to);
            }
            continue;
        }
        // SAFETY: `src` and `name` are NUL-terminated and `buf` is writable
        // for `len`.
        let value = read_sized(|buf, len| unsafe {
            libc::lgetxattr(src.as_ptr(), name.as_ptr(), buf.cast(), len)
        });
        let Some(value) = value else { continue };
        // SAFETY: the fd is open, `name` is NUL-terminated and `value`
        // is readable for its length.
        unsafe {
            libc::fsetxattr(
                to.as_raw_fd(),
                name.as_ptr(),
                value.as_ptr().cast(),
                value.len(),
                0,
            )
        };
    }
}

/// Run a `*xattr` read that fills `buf` up to `len` and returns the byte
/// count: once with no buffer for the size, then into a buffer that size,
/// again if the value grew in between (`ERANGE`). `None` on any other error.
fn read_sized(mut read: impl FnMut(*mut libc::c_char, usize) -> isize) -> Option<Vec<u8>> {
    for _ in 0..4 {
        let size = usize::try_from(read(std::ptr::null_mut(), 0)).ok()?;
        let mut buf = vec![0u8; size];
        match usize::try_from(read(buf.as_mut_ptr().cast(), size)) {
            Ok(n) => {
                buf.truncate(n);
                return Some(buf);
            }
            Err(_) if io::Error::last_os_error().raw_os_error() == Some(libc::ERANGE) => {}
            Err(_) => return None,
        }
    }
    None
}
