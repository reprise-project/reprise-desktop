use super::at::{
    create_at, cwd, mkdir_at, open_at, open_dir, open_mode_at, read_link_at, rename_free,
    stat_at_now,
};
use super::mounts::mountinfo;
use crate::flock::Locked;
use crate::netshare::shown_path;
use crate::replace::Seen;
use std::fs::File;
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::path::{Path, PathBuf};

/// The regular file at `path` ([`open_regular`]), at most `max` bytes, else `FileTooLarge`; a FIFO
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
    open_regular_nofollow_as(path, false)
}

/// [`open_regular_nofollow`], for writing too with `write`.
pub(crate) fn open_regular_nofollow_as(path: &Path, write: bool) -> io::Result<std::fs::File> {
    let path = super::at::c_path(path)?;
    open_held(|| open_at(cwd(), &path, libc::O_PATH | libc::O_NOFOLLOW), write)
}

/// The regular file at `path` (links followed, except below the document portal's root:
/// [`crate::dropdata::open_unlinked_below`]) opened to read; a FIFO or device is never opened
/// (`InvalidInput`), so the open cannot wait for a writer.
pub fn open_regular(path: &Path) -> io::Result<std::fs::File> {
    open_held(|| super::copy::open_source(path, libc::O_PATH), false)
}

/// The file that `hold` finds, found anew after ESTALE, once: a share says that for a file that was
/// replaced on its server, and the kernel asks again only where it opens a name.
fn open_held(hold: impl Fn() -> io::Result<OwnedFd>, write: bool) -> io::Result<std::fs::File> {
    match reopen_held_as(hold()?, write) {
        Err(e) if e.raw_os_error() == Some(libc::ESTALE) => reopen_held_as(hold()?, write),
        opened => opened,
    }
}

/// [`open_regular`] and the file's `stat`, or that of what had the name before when it does not
/// open. The server is asked for both: a network drive remembers a `stat`, sshfs for 20 s.
pub fn open_regular_stat(path: &Path) -> (io::Result<std::fs::File>, Option<std::fs::Metadata>) {
    let _ = sync_name(path, 0);
    let named = std::fs::metadata(path).or_else(|_| std::fs::symlink_metadata(path));
    match open_regular(path) {
        // sshfs asks its server for a file's stat when it opens it.
        Ok(file) => {
            let _ = sync_stat(file.as_raw_fd(), Path::new(""), 0);
            let stat = file.metadata().ok();
            (Ok(file), stat)
        }
        Err(e) => (Err(e), named.ok()),
    }
}

/// `path`'s own `stat` as its server tells it now; no answer is an error. An SMB share tells the
/// old file while a program here has that open to read.
pub(crate) fn stat_now(path: &Path) -> io::Result<std::fs::Metadata> {
    #[cfg(test)]
    crate::testfs::dead::at("ask", path);
    ask_sshfs(cwd(), &super::at::c_path(path)?)?;
    sync_name(path, libc::AT_SYMLINK_NOFOLLOW)?;
    #[cfg(test)]
    if let Some(Ok(old)) = crate::flock::tests::remembered(path) {
        return old.metadata();
    }
    std::fs::symlink_metadata(path)
}

#[cfg(test)]
thread_local! {
    /// Tests: every drive is an sshfs mount.
    pub(crate) static SSHFS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Has sshfs get a new `stat` of the file `name` in `dir`: it tells one of the last 20 s to each
/// question, but asks its server when a file is opened, and forgets one that it may not open.
pub(super) fn ask_sshfs(dir: BorrowedFd, name: &std::ffi::CStr) -> io::Result<()> {
    let Some(st) = statx(dir.as_raw_fd(), name, libc::AT_SYMLINK_NOFOLLOW, MOUNT) else {
        return Ok(());
    };
    // SFTP has no birth time. The mount table is read only for a file without one.
    let maybe = u32::from(st.stx_mode) & libc::S_IFMT == libc::S_IFREG
        && st.stx_mask & libc::STATX_BTIME == 0;
    let info = maybe.then(mountinfo).flatten().unwrap_or_default();
    let mount = crate::places::mount_by_id(&info, st.stx_mnt_id);
    let sshfs = mount.is_some_and(|m| m.fs == b"fuse.sshfs");
    #[cfg(test)]
    let sshfs = sshfs || SSHFS.get();
    if !sshfs {
        return Ok(());
    }
    #[cfg(test)]
    {
        use std::os::unix::ffi::OsStrExt;
        let name = std::ffi::OsStr::from_bytes(name.to_bytes());
        crate::testfs::dead::at("open", &super::at::proc_path(dir).join(name));
    }
    match open_at(dir, name, libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK) {
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => Ok(()),
        opened => opened.map(drop),
    }
}

/// The file that `path` names on its server now, opened to read, never through a link, and its
/// `stat`. An SMB share still opens the old one while a program here has that open to read.
pub(crate) fn open_now(path: &Path) -> io::Result<(std::fs::File, std::fs::Metadata)> {
    use std::os::unix::fs::OpenOptionsExt;
    #[cfg(test)]
    if let Some(old) = crate::flock::tests::remembered(path) {
        let old = old?;
        let stat = old.metadata()?;
        return Ok((old, stat));
    }
    let _ = sync_name(path, libc::AT_SYMLINK_NOFOLLOW);
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(path)?;
    // sshfs asks its server for a file's stat when it opens it.
    let _ = sync_stat(file.as_raw_fd(), Path::new(""), 0);
    let stat = file.metadata()?;
    Ok((file, stat))
}

/// What a save to `path` would replace, through links, as its server tells it now; None for
/// nothing. No answer, which on some shares looks like a removed file, is an error.
pub fn stat_there(path: &Path) -> io::Result<Option<std::fs::Metadata>> {
    let ask = || {
        let own = stat_now(path)?;
        match own.is_symlink() {
            true => stat_now(&std::fs::canonicalize(path)?),
            false => Ok(own),
        }
    };
    if let Ok(there) = ask() {
        return Ok(Some(there));
    }
    if let Some(silent) = crate::netshare::silent(path) {
        return Err(silent);
    }
    // The share answers, perhaps only again.
    match ask() {
        Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => {
            Ok(None)
        }
        there => there.map(Some),
    }
}

/// What the folder of `path` lists it with: an SMB share asks its server for that also while the
/// file is open here. A server ignores case, so a name in another case counts if none is equal.
pub(crate) fn listed_ino(path: &Path) -> io::Result<Option<u64>> {
    use std::os::unix::fs::DirEntryExt;
    #[cfg(test)]
    if let Some(ino) = crate::flock::tests::listed(path) {
        return Ok(Some(ino));
    }
    let name = path.file_name().unwrap_or_default();
    let lower = |name: &std::ffi::OsStr| name.to_string_lossy().to_lowercase();
    let mut in_other_case = None;
    for kid in std::fs::read_dir(folder_of(path))? {
        let kid = kid?;
        if kid.file_name() == name {
            return Ok(Some(kid.ino()));
        }
        if lower(&kid.file_name()) == lower(name) {
            in_other_case = Some(kid.ino());
        }
    }
    Ok(in_other_case)
}

/// [`listed_ino`] of a file told as `ino`, asked anew where they differ: a file swapped on the
/// server itself is listed with its old number until something in the folder changes from here.
pub(crate) fn listed_now(path: &Path, ino: u64) -> io::Result<Option<u64>> {
    match listed_ino(path)? {
        Some(listed) if listed != ino => {
            list_anew(path)?;
            listed_ino(path)
        }
        listed => Ok(listed),
    }
}

/// Makes and removes a file beside `path`, so that a share reads its folder from the server.
pub(crate) fn list_anew(path: &Path) -> io::Result<()> {
    let (_, made) = create_temp_beside(path, None)?;
    if let Err(e) = std::fs::remove_file(&made) {
        log::warn!("reprisefs: cannot remove {}: {e}", made.display());
    }
    Ok(())
}

/// The number that an SMB share lists `path` with, through links, where `there`, its `stat`, is of
/// another file: the share tells an old one for the name while a program here has it open to read.
pub fn listed_other(path: &Path, there: &std::fs::Metadata) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;
    let path = std::fs::canonicalize(path).ok()?;
    let (dir, _) = super::parent_and_name(&path).ok()?;
    // A folder that takes no new file tells only what it has listed.
    let listed = || listed_now(&path, there.ino()).or_else(|_| listed_ino(&path)).ok();
    let listed = super::unfit::on_share(dir).then(listed)??;
    listed.filter(|&listed| listed != there.ino())
}

/// The bytes of the file that [`stat_there`] told as `there`; None when [`listed_other`] tells
/// another, whether or not it reads: an SMB share may refuse to open the old one with EINVAL.
pub fn read_there(
    path: &Path,
    there: Option<&std::fs::Metadata>,
    max: u64,
) -> io::Result<Option<Vec<u8>>> {
    let read = open_regular_stat(path).0.and_then(|file| read_opened(&file, max));
    match there.is_some_and(|there| listed_other(path, there).is_some()) {
        true => Ok(None),
        false => read.map(Some),
    }
}

/// [`sync_stat`] of `path` and of its folder, as NFS looks a name up again once it knows that the
/// folder changed.
fn sync_name(path: &Path, flags: libc::c_int) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        sync_stat(libc::AT_FDCWD, dir, 0)?;
    }
    sync_stat(libc::AT_FDCWD, path, flags)
}

/// Has the kernel ask the server for the `stat` of `path` below `dir`, which the next `stat` tells.
fn sync_stat(dir: std::os::fd::RawFd, path: &Path, flags: libc::c_int) -> io::Result<()> {
    let path = super::at::c_path(path)?;
    let flags = flags | libc::AT_EMPTY_PATH | libc::AT_STATX_FORCE_SYNC;
    let mut st = std::mem::MaybeUninit::<libc::statx>::uninit();
    // SAFETY: `path` is NUL-terminated and `st` has room for the answer, which nothing reads.
    let done =
        unsafe { libc::statx(dir, path.as_ptr(), flags, libc::STATX_BASIC_STATS, st.as_mut_ptr()) };
    match done {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// [`read_regular`] for a file held `O_PATH`.
pub(crate) fn read_held(held: OwnedFd, max: u64) -> io::Result<Vec<u8>> {
    read_opened(&reopen_held_as(held, false)?, max)
}

/// A file held `O_PATH`, reopened through `/proc/self/fd` only once it is known to be a regular
/// file.
fn reopen_held_as(held: OwnedFd, write: bool) -> io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    let held = std::fs::File::from(held);
    if !held.metadata()?.is_file() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a regular file"));
    }
    #[cfg(test)]
    crate::flock::tests::reopened(&held)?;
    std::fs::OpenOptions::new()
        .read(true)
        .write(write)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(format!("/proc/self/fd/{}", held.as_raw_fd()))
}

/// [`read_regular`] for a file opened elsewhere (by a directory fd, or
/// with `O_NOFOLLOW`), which the opener gave `O_NONBLOCK | O_NOCTTY`.
pub fn read_opened(file: &std::fs::File, max: u64) -> io::Result<Vec<u8>> {
    use std::io::Read;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a regular file"));
    }
    let too_large = || io::Error::new(io::ErrorKind::FileTooLarge, format!("over {max} bytes"));
    if meta.len() > max {
        return Err(too_large());
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    // One byte past `max` tells a file that grew since the stat.
    file.take(max.saturating_add(1)).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max {
        return Err(too_large());
    }
    Ok(bytes)
}

/// Ends the name of a [`create_temp_beside`] file.
pub(super) const TEMP_SUFFIX: &str = "tmp";

/// Create the temp file for a write-then-rename save of `path`, beside it as
/// `.{name}.{random}.tmp`. `O_EXCL` means a file or symlink someone planted at that name is never
/// opened or followed; a clash retries under a fresh name. `mode` is the replaced file's, set past
/// the umask; `None` creates it 0666 under the umask like any new file.
pub fn create_temp_beside(
    path: &Path,
    mode: Option<std::fs::Permissions>,
) -> io::Result<(std::fs::File, PathBuf)> {
    create_temp_ending(path, mode, TEMP_SUFFIX)
}

/// `.{name}.{random}.{suffix}` beside `path`, `name` cut to its [`temp_part`].
fn temp_name(path: &Path, suffix: &str) -> PathBuf {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let name = temp_part(&name, suffix);
    folder_of(path).join(format!(".{name}.{:016x}.{suffix}", temp_tag()))
}

fn folder_of(path: &Path) -> &Path {
    match path.parent() {
        Some(d) if !d.as_os_str().is_empty() => d,
        _ => Path::new("."),
    }
}

/// The start of file name `name` that its [`create_temp_ending`] temp names with `suffix` hold:
/// all of it unless the temp name would pass `NAME_MAX`.
pub(crate) fn temp_part<'a>(name: &'a str, suffix: &str) -> &'a str {
    let room = crate::names::NAME_MAX - ".".len() - ".0123456789abcdef.".len() - suffix.len();
    crate::names::cut_str(name, room)
}

/// The name whose [`create_temp_ending`] temp file with `suffix` is called `name`, cut as
/// [`temp_part`] cuts it.
pub(super) fn temp_of<'a>(name: &'a str, suffix: &str) -> Option<&'a str> {
    let inner = name.strip_prefix('.')?.strip_suffix(suffix)?.strip_suffix('.')?;
    let (of, tag) = inner.rsplit_once('.')?;
    let tagged = tag.len() == 16 && tag.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    (tagged && !of.is_empty()).then_some(of)
}

/// A temp file that a job which died left, held locked.
pub(crate) struct LeftTemp {
    /// Its [`temp_of`].
    pub(crate) of: String,
    pub(crate) path: PathBuf,
    pub(crate) file: Locked,
}

impl LeftTemp {
    /// Whether `path` still names it.
    pub(crate) fn is_there(&self) -> bool {
        use std::os::unix::fs::MetadataExt;
        let id = |m: std::fs::Metadata| (m.dev(), m.ino());
        let there = std::fs::symlink_metadata(&self.path).map(id);
        there.is_ok_and(|there| self.file.metadata().map(id).is_ok_and(|own| own == there))
    }
}

/// This user's [`create_temp_ending`] temp files with `suffix` in `dir`, of the names that `wants`
/// takes, that no job holds locked and nothing wrote to for `stale`. Follows no link.
pub(crate) fn left_temps(
    dir: &Path,
    suffix: &str,
    wants: impl Fn(&str) -> bool,
    stale: std::time::Duration,
) -> impl Iterator<Item = LeftTemp> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let kids = std::fs::read_dir(dir).into_iter().flatten().flatten();
    kids.filter_map(move |kid| {
        let name = kid.file_name();
        let of = temp_of(name.to_str()?, suffix).filter(|of| wants(of))?.to_string();
        let path = kid.path();
        std::fs::symlink_metadata(&path).ok().filter(|m| m.is_file())?;
        // NFS gives an exclusive lock only on a file open for writing.
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
            .open(&path)
            .ok()?;
        let meta = file.metadata().ok()?;
        let idle = meta.modified().ok()?.elapsed().ok()?;
        if !meta.is_file() || meta.uid() != euid() || idle < stale {
            return None;
        }
        let file = Locked::try_new(file, libc::LOCK_EX).ok()?;
        Some(LeftTemp { of, path, file })
    })
}

fn temp_tag() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    // RandomState keys are OS-random per thread and step on every call.
    std::hash::RandomState::new().build_hasher().finish()
}

/// [`create_temp_beside`] named `.{name}.{random}.{suffix}`.
pub(crate) fn create_temp_ending(
    path: &Path,
    mode: Option<std::fs::Permissions>,
    suffix: &str,
) -> io::Result<(std::fs::File, PathBuf)> {
    create_temp_named(std::iter::repeat_with(|| temp_name(path, suffix)).take(17), mode)
}

/// At the first of `names` that nothing has, as [`create_temp_beside`] does.
pub(super) fn create_temp_named(
    names: impl Iterator<Item = PathBuf>,
    mode: Option<std::fs::Permissions>,
) -> io::Result<(std::fs::File, PathBuf)> {
    use std::os::unix::fs::OpenOptionsExt;
    for tmp in names {
        let opened = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(if mode.is_some() { 0o600 } else { 0o666 })
            .open(&tmp);
        match opened {
            Ok(f) => {
                if let Some(m) = mode
                    && let Err(e) = take_mode(&f, m)
                {
                    let _ = std::fs::remove_file(&tmp);
                    return Err(e);
                }
                return Ok((f, tmp));
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

/// Write `bytes` to `path` through a temp file beside it and a rename over the target, so neither a
/// reader nor a crash sees half a file. A symlinked target (a dotfiles checkout), dangling or not,
/// is followed and the real file written, so the link survives; a link into a folder that is not
/// there (an unmounted share) is an error, no folder made past it. The new file keeps the old one's
/// mode, and is synced before the rename so a crash cannot leave it empty. The directory is synced
/// after it, so the rename itself survives a crash.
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
    let dir = folder_of(path);
    std::fs::create_dir_all(dir)?;
    let name =
        path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "out".into());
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
        clear_stale_temps(path);
        write_atomic(path, out.as_bytes())?;
    }
    Ok(Ok(out))
}

/// A younger temp file may be another writer's mid-write, as not every writer takes the lock.
const STALE_TEMP: std::time::Duration = std::time::Duration::from_secs(60 * 60);

/// Removes this user's temp files of [`write_atomic`] to `path` older than [`STALE_TEMP`], which a
/// writer that was killed left.
pub(crate) fn clear_stale_temps(path: &Path) {
    use std::os::unix::fs::MetadataExt;
    let Ok(real) = real_path(path) else {
        return;
    };
    let Some(name) = real.file_name() else {
        return;
    };
    let prefix = format!(".{}.", name.to_string_lossy());
    let Ok(entries) = std::fs::read_dir(folder_of(&real)) else {
        return;
    };
    let uid = rustix::process::geteuid().as_raw();
    for entry in entries.flatten() {
        let ours = (entry.file_name().to_str())
            .and_then(|n| n.strip_prefix(&prefix)?.strip_suffix(".tmp"))
            .is_some_and(|tag| tag.len() == 16 && tag.bytes().all(|b| b.is_ascii_hexdigit()));
        let stale = |m: std::fs::Metadata| {
            let age = m.modified().ok().and_then(|t| t.elapsed().ok());
            m.is_file() && m.uid() == uid && age.is_some_and(|age| age > STALE_TEMP)
        };
        if ours && entry.metadata().is_ok_and(stale) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// [`write_atomic`] for a file only its owner may read: the new file is 0600 whatever the old
/// one's mode was.
pub fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    replace(path, bytes, true)
}

fn bad_copy(path: &Path, n: usize) -> PathBuf {
    let mut copy = path.as_os_str().to_owned();
    copy.push(match n {
        1 => ".bad".to_owned(),
        n => format!(".bad-{n}"),
    });
    copy.into()
}

/// Deletes the copies that [`keep_bad`] made of `path`.
pub fn delete_bad(path: &Path) -> io::Result<()> {
    for n in 1.. {
        match std::fs::remove_file(bad_copy(path, n)) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => break,
            deleted => deleted?,
        }
    }
    Ok(())
}

/// Copies the file at `path` to `PATH.bad`, before a write over what did not read.
/// An older copy stays, and the next is `PATH.bad-2`.
pub fn keep_bad(path: &Path) -> io::Result<PathBuf> {
    let bytes = std::fs::read(path)?;
    let mut n = 1;
    loop {
        let copy = bad_copy(path, n);
        match std::fs::read(&copy) {
            Ok(kept) if kept == bytes => return Ok(copy),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                write_private(&copy, &bytes)?;
                return Ok(copy);
            }
            Ok(_) => n += 1,
            // Only a copy that is there is passed over: on a drive that is gone each name fails.
            Err(_) => {
                std::fs::symlink_metadata(&copy)?;
                n += 1;
            }
        }
    }
}

fn replace(path: &Path, bytes: &[u8], private: bool) -> io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;
    let linked = std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink());
    let path = real_path(path)?;
    let dir = folder_of(&path);
    if !linked {
        std::fs::create_dir_all(dir)?;
    } else if !dir.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("the link leads into {}, which is not there", shown_path(dir)),
        ));
    }
    let mode = match private {
        true => Some(std::fs::Permissions::from_mode(0o600)),
        false => std::fs::metadata(&path).ok().map(|m| m.permissions()),
    };
    write_beside(&path, mode, |f| f.write_all(bytes))
}

/// The synced file that `fill` writes and keeps no handle of, renamed over `path` itself, so a link
/// there goes.
pub fn write_beside(
    path: &Path,
    mode: Option<std::fs::Permissions>,
    fill: impl FnOnce(&mut std::fs::File) -> io::Result<()>,
) -> io::Result<()> {
    write_beside_then(path, mode, fill, |f, tmp| super::close_written(f, tmp, false).map(drop))
}

/// [`write_beside`] of a file that `fill` keeps open, which fails on a drive that would have to be
/// asked for it closed.
pub(crate) fn write_beside_open(
    path: &Path,
    mode: Option<std::fs::Permissions>,
    fill: impl FnOnce(&mut std::fs::File) -> io::Result<()>,
) -> io::Result<()> {
    write_beside_then(path, mode, fill, |f, _| super::program::stays_open(&f))
}

fn write_beside_then(
    path: &Path,
    mode: Option<std::fs::Permissions>,
    fill: impl FnOnce(&mut std::fs::File) -> io::Result<()>,
    then: impl FnOnce(std::fs::File, &Path) -> io::Result<()>,
) -> io::Result<()> {
    let (mut f, tmp) = create_temp_beside(path, mode)?;
    let _old = super::at::keep_open(path);
    fill(&mut f)
        .and_then(|()| super::sync_written(&f))
        .and_then(|()| then(f, &tmp))
        .and_then(|()| std::fs::rename(&tmp, path))
        .inspect_err(|_| drop(std::fs::remove_file(&tmp)))?;
    // The new file has its name, so an error here would tell the caller that the old one stands.
    let flushed = super::sync_renamed(path, path)
        .and_then(|()| std::fs::File::open(folder_of(path))?.sync_all());
    if let Err(e) = flushed {
        log::warn!("flush the folder of {}: {e}", path.display());
    }
    Ok(())
}

/// Where a write to `path` lands: its canonical path, or for one that does not resolve yet the end
/// of its chain of symlinks, so a dangling link stays a link.
pub fn real_path(path: &Path) -> io::Result<PathBuf> {
    match std::fs::canonicalize(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let at = dangling_target(path)?;
            Ok(match (at.parent().map(std::fs::canonicalize), at.file_name()) {
                (Some(Ok(dir)), Some(name)) => dir.join(name),
                _ => at,
            })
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
    write_refused(path).is_some()
}

/// Why [`is_read_only`]: `ReadOnlyFilesystem` for the drive the file is on, else `PermissionDenied`.
pub fn write_refused(path: &Path) -> Option<io::ErrorKind> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    // SAFETY: `c` is NUL-terminated.
    if !path.is_file() || unsafe { libc::access(c.as_ptr(), libc::W_OK) } == 0 {
        return None;
    }
    match io::Error::last_os_error().raw_os_error()? {
        libc::EROFS => Some(io::ErrorKind::ReadOnlyFilesystem),
        libc::EACCES | libc::EPERM => Some(io::ErrorKind::PermissionDenied),
        _ => None,
    }
}

/// Writes `bytes` over `there` ([`stat_there`]), whose mode, xattrs, group and links stay;
/// `WouldBlock` once something else has the name. The new file's `stat`, if the drive gives one.
pub fn write_document(
    path: &Path,
    there: Option<&std::fs::Metadata>,
    listed: Option<u64>,
    bytes: &[u8],
) -> io::Result<Option<std::fs::Metadata>> {
    use std::io::Write;
    save_to(path, false, Some(there), listed, |mut f| f.write_all(bytes))
}

/// [`write_document`], making the folders `path` lacks during the same walk, so no folder is made
/// through a link it refuses. Without `there` it replaces whatever has the name.
pub fn write_document_making_folders(
    path: &Path,
    there: Option<Option<&std::fs::Metadata>>,
    bytes: &[u8],
) -> io::Result<()> {
    use std::io::Write;
    save_to(path, true, there, None, |mut f| f.write_all(bytes)).map(drop)
}

/// [`write_document`] of what `fill` writes into the new file, which starts empty.
pub fn write_document_with(
    path: &Path,
    there: Option<&std::fs::Metadata>,
    fill: impl FnOnce(&std::fs::File) -> io::Result<()>,
) -> io::Result<()> {
    save_to(path, false, Some(there), None, fill).map(drop)
}

fn save_to(
    path: &Path,
    make_folders: bool,
    there: Option<Option<&std::fs::Metadata>>,
    listed: Option<u64>,
    fill: impl FnOnce(&std::fs::File) -> io::Result<()>,
) -> io::Result<Option<std::fs::Metadata>> {
    let saved = Spot::of(path, make_folders).and_then(|spot| {
        let there = there.map(|there| there.map(Seen::of_meta));
        let noted = super::parts::Noted::on(&super::at::proc_path(spot.dir.as_fd()));
        let saved = save(Spot { there, listed, ..spot }, fill);
        if let Some(noted) = noted {
            // A save flushes its own file, and need not wait for a copy to the same drive.
            noted.end(saved.is_ok());
        }
        saved
    });
    saved.map_err(|e| save_error(path, e))
}

/// Why writing `to` failed, to end "Cannot save photo.png: ...", in the folder as picked or where a
/// link leads. Asks the drive, so never on a window's loop.
pub fn save_why(to: &Path, e: &io::Error) -> String {
    let link = std::fs::symlink_metadata(to).is_ok_and(|m| m.file_type().is_symlink());
    let refused = e.get_ref().and_then(|i| i.downcast_ref::<LinkRefused>());
    let target = (link && refused.is_none())
        .then(|| std::fs::canonicalize(to).ok())
        .flatten()
        .unwrap_or_else(|| to.to_path_buf());
    let at = refused.map_or(target.as_path(), |r| r.link.as_path());
    let folder = at.parent().unwrap_or(Path::new("/"));
    let name = crate::bincap::label(to);
    let read_only = is_read_only(&target).then_some(name.as_str());
    reprisekit::ioerr::write_why(e, &shown_path(folder), read_only)
}

/// The drive went away between two steps of a save, which leaves no whole text under the file's own
/// name.
#[derive(Debug)]
struct LeftUnder {
    /// Which text `temp` holds whole: "new", "old" or, with no such file, "none".
    text: &'static str,
    temp: String,
    /// Words ending without a full stop.
    why: String,
}

impl std::fmt::Display for LeftUnder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (why, file) = (self.why.as_str(), self.temp.as_str());
        f.write_str(&reprisekit::tr!("save-left-under", why = why, text = self.text, file = file))
    }
}

impl std::error::Error for LeftUnder {}

/// Whether a save that failed with `e` left the file damaged or under another name. Any other
/// failure leaves it as it was.
pub fn damaged(e: &io::Error) -> bool {
    e.get_ref().is_some_and(|inner| inner.is::<LeftUnder>())
}

/// [`crate::places::drive_away`], [`crate::netshare::met`] and [`super::unfit::met`] of a save's
/// error; [`LeftUnder`] already says it.
pub(super) fn save_error(path: &Path, e: io::Error) -> io::Error {
    match (path.file_name(), path.parent()) {
        _ if damaged(&e) => e,
        (Some(name), Some(dir)) => crate::places::drive_away(dir)
            .unwrap_or_else(|| crate::netshare::met(path, super::unfit::met(e, name, dir))),
        _ => crate::netshare::met(path, e),
    }
}

/// The new file's `stat` is of its open file before that has the name: a program that writes there
/// right after leaves other times.
fn save(
    mut spot: Spot,
    fill: impl FnOnce(&std::fs::File) -> io::Result<()>,
) -> io::Result<Option<std::fs::Metadata>> {
    use std::os::unix::fs::MetadataExt;
    let meta = spot.meta.as_ref();
    if spot.linked && meta.is_none() {
        #[cfg(test)]
        if let Some(swap) = AFTER_STAT.get() {
            swap(&spot.shown);
        }
        let f = create_at(spot.dir.as_fd(), &spot.name, 0o666).map_err(taken)?;
        let f = File::from(f);
        fill(&f)?;
        super::sync_written(&f)?;
        let stat = f.metadata().ok();
        super::close_written(f, &super::at::path_in(spot.dir.as_fd(), &spot.name), false)?;
        return Ok(stat);
    }
    let file = meta.is_some_and(|m| m.is_file());
    if file {
        spot.open(libc::O_WRONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)?;
    }
    #[cfg(test)]
    if let Some(swap) = AFTER_STAT.get() {
        swap(&spot.shown);
    }
    // A rename would cut the link or hand the file over.
    if meta.is_some_and(|m| m.is_file() && (m.nlink() > 1 || m.uid() != euid())) {
        return write_in_place_at(&spot, fill);
    }
    let (f, mut tmp) = match spot.new_file(meta.map(|m| m.permissions())) {
        // A file the user may write in a folder they may not, so no temp file can sit beside it, or
        // a drive that will not give the new file the old one's mode.
        Err(e) if file && (e.kind() == io::ErrorKind::PermissionDenied || keeps_no_modes(&e)) => {
            return write_in_place_at(&spot, fill);
        }
        made => made?,
    };
    // A group the process is not a member of cannot be given to the new file.
    if let Some(m) = meta
        && f.metadata()?.gid() != m.gid()
        && std::os::unix::fs::fchown(&f, None, Some(m.gid())).is_err()
    {
        drop(f);
        if let Some(t) = &tmp {
            spot.unlink(t);
        }
        return write_in_place_at(&spot, fill);
    }
    let written = (|| {
        if meta.is_some() {
            spot.copy_xattrs(&f);
        }
        fill(&f)?;
        super::sync_written(&f)?;
        let named = match &tmp {
            Some(t) => t.clone(),
            None => tmp.insert(spot.link(&f)?).clone(),
        };
        Ok((named, f.metadata().ok()))
    })();
    let written = written.and_then(|(named, stat)| {
        super::close_written(f, &super::at::path_in(spot.dir.as_fd(), &named), false)?;
        Ok((named, stat))
    });
    let (named, mut stat) = match written {
        Ok(written) => written,
        Err(e) => {
            if let Some(t) = &tmp {
                spot.unlink(t);
            }
            return Err(e);
        }
    };
    let renamed = match spot.there {
        Some(None) => {
            let dir = spot.dir.as_fd();
            rename_free(dir, &named, dir, &spot.name).map_err(taken)
        }
        _ => {
            // Asks the server, so before the last look.
            if spot.held.as_ref().is_some_and(super::at::moved_aside) {
                spot.held = None;
            }
            if let Err(e) = spot.unchanged() {
                spot.unlink(&named);
                return Err(e);
            }
            spot.rename_over(&named)
        }
    };
    if let Err(e) = renamed {
        match spot.replace_after(&named, e)? {
            Replaced::Renamed => {}
            Replaced::InPlace(rewritten) => stat = rewritten,
        }
    }
    let saved = super::at::path_in(spot.dir.as_fd(), &spot.name);
    super::sync_renamed(&saved, &saved)?;
    // The directory sync makes the rename durable; a file system that refuses it does not fail the save.
    if let Ok(d) = open_dir(spot.dir.as_fd(), c".", false) {
        let _ = crate::progress::sync_file(&d.into());
    }
    Ok(stat)
}

/// The error of a save whose name another file took.
fn taken(e: io::Error) -> io::Error {
    match e.kind() {
        io::ErrorKind::AlreadyExists => io::Error::from_raw_os_error(libc::EAGAIN),
        _ => e,
    }
}

/// Renames the whole new file `tmp`, beside the file `path`, over it as a save does: a drive that
/// can't rename over a file gets the old one rewritten in place, and one that lost the old file, or
/// left it half written, on the way keeps the new one, under its own name if need be
/// ([`LeftUnder`]). `tmp` is gone else.
pub(crate) fn rename_over(tmp: &Path, path: &Path) -> io::Result<()> {
    let mut spot = Spot::of(path, false)?;
    let tmp = super::at::c_name(tmp.file_name().unwrap_or_default())?;
    match spot.rename_over(&tmp) {
        Err(e) => (spot.replace_after(&tmp, e).map(drop)).map_err(|e| save_error(path, e)),
        done => done,
    }
}

/// How [`Spot::replace_after`] got the new text to its name.
enum Replaced {
    Renamed,
    /// In the old file, whose `stat` is this now.
    InPlace(Option<std::fs::Metadata>),
}

/// Where a document save lands: its folder, held open so every write goes there, and the name in
/// it. Nothing after [`Spot::of`] resolves a path again.
struct Spot {
    /// `O_PATH`.
    dir: std::fs::File,
    name: std::ffi::CString,
    /// The path the walk took, for logs and test hooks.
    shown: PathBuf,
    /// What is at `name`, never a link, held `O_PATH` as the walk found it. None too during the
    /// rename where it would be [`moved_aside`](super::at::moved_aside).
    held: Option<std::fs::File>,
    meta: Option<std::fs::Metadata>,
    /// Whether a link at the end of the path led here.
    linked: bool,
    /// All that the save may replace, inner None for nothing. None is whatever has the name.
    there: Option<Option<Seen>>,
    /// The number of the file that `there` hides ([`listed_other`]), which the save replaces then.
    listed: Option<u64>,
}

/// One name of a path [`Spot::of`] walks.
enum Step {
    Root,
    Up,
    Name(std::ffi::CString),
}

impl Step {
    fn all(path: &Path) -> io::Result<Vec<Step>> {
        use std::os::unix::ffi::OsStrExt;
        use std::path::Component;
        let mut steps = Vec::new();
        for c in path.components() {
            steps.push(match c {
                Component::RootDir => Step::Root,
                Component::ParentDir => Step::Up,
                Component::Normal(n) => Step::Name(std::ffi::CString::new(n.as_bytes())?),
                Component::CurDir | Component::Prefix(_) => continue,
            });
        }
        Ok(steps)
    }
}

impl Spot {
    /// Walks `path` a name at a time with `O_NOFOLLOW`, following each link met, folders' too, only
    /// when [`may_follow`] lets it (else `PermissionDenied`), and at most 40 of them. With
    /// `make_folders` a missing folder is made in the folder the walk holds. Below the document
    /// portal's root it follows no link and makes no folder ([`Spot::in_document`]); a path that
    /// reaches there through `..` is refused.
    fn of(path: &Path, make_folders: bool) -> io::Result<Spot> {
        use std::os::unix::ffi::OsStrExt;
        let root = crate::dropdata::document_root();
        if path.starts_with(&root) {
            return Spot::in_document(&root, path);
        }
        if path.components().any(|c| c == std::path::Component::ParentDir)
            && super::lexical(path).starts_with(&root)
        {
            return Err(io::Error::from(io::ErrorKind::PermissionDenied));
        }
        let folder = libc::O_PATH | libc::O_DIRECTORY;
        let start = if path.has_root() { c"/" } else { c"." };
        let mut dir = File::from(open_at(cwd(), start, folder)?);
        let mut shown = PathBuf::new();
        let mut todo = std::collections::VecDeque::from(Step::all(path)?);
        let (mut links, mut linked) = (0, false);
        while let Some(step) = todo.pop_front() {
            let last = todo.is_empty();
            let name = match step {
                Step::Root => {
                    dir = open_at(cwd(), c"/", folder)?.into();
                    shown = PathBuf::from("/");
                    continue;
                }
                Step::Up => {
                    dir = open_at(dir.as_fd(), c"..", folder)?.into();
                    shown.push("..");
                    continue;
                }
                Step::Name(name) => name,
            };
            let here = shown.join(std::ffi::OsStr::from_bytes(name.as_bytes()));
            if !last {
                // O_DIRECTORY gives ENOTDIR for a link, and mounts an automounted folder.
                let sub = || open_at(dir.as_fd(), &name, folder | libc::O_NOFOLLOW);
                let mut opened = sub();
                if make_folders
                    && opened.as_ref().is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
                {
                    match mkdir_at(dir.as_fd(), &name, 0o777) {
                        // Another program may have made it meanwhile.
                        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
                        _ => opened = sub(),
                    }
                }
                match opened {
                    Ok(sub) => {
                        (dir, shown) = (sub.into(), here);
                        continue;
                    }
                    Err(e) if e.raw_os_error() != Some(libc::ENOTDIR) => return Err(e),
                    Err(_) => {}
                }
            }
            let at = match open_at(dir.as_fd(), &name, libc::O_PATH | libc::O_NOFOLLOW) {
                Err(e) if last && e.kind() == io::ErrorKind::NotFound => {
                    return Ok(Spot {
                        dir,
                        name,
                        shown: here,
                        held: None,
                        meta: None,
                        linked,
                        there: None,
                        listed: None,
                    });
                }
                opened => File::from(opened?),
            };
            let meta = at.metadata()?;
            if !meta.file_type().is_symlink() {
                if !last {
                    return Err(io::Error::from_raw_os_error(libc::ENOTDIR));
                }
                return Ok(Spot {
                    dir,
                    name,
                    shown: here,
                    held: Some(at),
                    meta: Some(meta),
                    linked,
                    there: None,
                    listed: None,
                });
            }
            if !may_follow(&dir.metadata()?, &meta) {
                let refused = LinkRefused { link: here };
                return Err(io::Error::new(io::ErrorKind::PermissionDenied, refused));
            }
            links += 1;
            if links > 40 {
                return Err(io::Error::from_raw_os_error(libc::ELOOP));
            }
            #[cfg(test)]
            if let Some(swap) = AFTER_LINK.get() {
                swap(&here);
            }
            // An empty name is the `O_PATH` descriptor's own link.
            let to = read_link_at(at.as_fd(), c"")?;
            linked |= last;
            for step in
                Step::all(Path::new(std::ffi::OsStr::from_bytes(to.as_bytes())))?.into_iter().rev()
            {
                todo.push_front(step);
            }
        }
        Err(io::Error::from_raw_os_error(libc::EISDIR))
    }

    /// [`Spot::of`] for `path` below `root`, the document portal's: its folder opens beneath `root`
    /// through no link ([`crate::dropdata::open_unlinked_below`]), a missing folder is an error and
    /// a link at the last name is refused (`ELOOP`).
    fn in_document(root: &Path, path: &Path) -> io::Result<Spot> {
        use std::os::unix::ffi::OsStrExt;
        let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
            return Err(io::Error::from_raw_os_error(libc::EISDIR));
        };
        let dir = std::fs::File::from(crate::dropdata::open_unlinked_below(
            root,
            parent,
            libc::O_PATH | libc::O_DIRECTORY,
        )?);
        let name = std::ffi::CString::new(name.as_bytes())?;
        let (held, meta) = match open_at(dir.as_fd(), &name, libc::O_PATH | libc::O_NOFOLLOW) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => (None, None),
            opened => {
                let at = File::from(opened?);
                let meta = at.metadata()?;
                if meta.file_type().is_symlink() {
                    return Err(io::Error::from_raw_os_error(libc::ELOOP));
                }
                (Some(at), Some(meta))
            }
        };
        let shown = path.to_path_buf();
        Ok(Spot { dir, name, shown, held, meta, linked: false, there: None, listed: None })
    }

    /// `name` opened with `flags`, never through a link at it when they hold `O_NOFOLLOW`.
    fn open(&self, flags: libc::c_int) -> io::Result<File> {
        open_at(self.dir.as_fd(), &self.name, flags).map(File::from)
    }

    /// The new file of a write-then-rename save: unnamed (`O_TMPFILE`) where the file system has
    /// them, else named. `mode` is the replaced file's, set past the umask.
    fn new_file(
        &self,
        mode: Option<std::fs::Permissions>,
    ) -> io::Result<(std::fs::File, Option<std::ffi::CString>)> {
        let first = if mode.is_some() { 0o600 } else { 0o666 };
        // An SMB share makes a hidden file of it, which the server's recycle bin keeps as a link.
        let unnamed = match super::unfit::on_share(&self.dir) {
            true => Err(io::Error::from_raw_os_error(libc::EOPNOTSUPP)),
            false => open_mode_at(self.dir.as_fd(), c".", libc::O_WRONLY | libc::O_TMPFILE, first),
        };
        match unnamed {
            Ok(f) => {
                let f = File::from(f);
                if let Some(m) = mode {
                    take_mode(&f, m)?;
                }
                Ok((f, None))
            }
            Err(e)
                if matches!(
                    e.raw_os_error(),
                    Some(libc::EOPNOTSUPP | libc::EISDIR | libc::EINVAL)
                ) =>
            {
                let (f, tmp) = self.create_temp(first)?;
                if let Some(m) = mode
                    && let Err(e) = take_mode(&f, m)
                {
                    drop(f);
                    self.unlink(&tmp);
                    return Err(e);
                }
                Ok((f, Some(tmp)))
            }
            Err(e) => Err(e),
        }
    }

    /// `.{name}.{random}.tmp` made beside `name` with `O_EXCL`, retried under a fresh name on a clash.
    fn create_temp(&self, mode: libc::mode_t) -> io::Result<(std::fs::File, std::ffi::CString)> {
        for _ in 0..16 {
            let tmp = self.temp_name();
            match create_at(self.dir.as_fd(), &tmp, mode) {
                Ok(f) => return Ok((f.into(), tmp)),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
            }
        }
        Err(io::ErrorKind::AlreadyExists.into())
    }

    /// `.{name}.{random}.tmp`, `name` [`cut`](crate::names::cut) to stay within `NAME_MAX`.
    fn temp_name(&self) -> std::ffi::CString {
        let tag = format!(".{:016x}.tmp", temp_tag());
        let name = crate::names::cut(self.name.as_bytes(), crate::names::NAME_MAX - 1 - tag.len());
        let mut b = vec![b'.'];
        b.extend_from_slice(name);
        b.extend_from_slice(tag.as_bytes());
        std::ffi::CString::new(b).expect("a name and hex hold no NUL")
    }

    /// Gives unnamed file `f` a temp name beside `name`, for the rename over it.
    fn link(&self, f: &std::fs::File) -> io::Result<std::ffi::CString> {
        let from = std::ffi::CString::new(format!("/proc/self/fd/{}", f.as_raw_fd()))?;
        for _ in 0..16 {
            let tmp = self.temp_name();
            // SAFETY: both names are NUL-terminated and `self.dir` is open.
            let rc = unsafe {
                libc::linkat(
                    libc::AT_FDCWD,
                    from.as_ptr(),
                    self.dir.as_raw_fd(),
                    tmp.as_ptr(),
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

    /// Asks the server whether `name` still holds what the save may replace, else `WouldBlock`.
    fn unchanged(&self) -> io::Result<()> {
        let Some(there) = self.there else {
            return Ok(());
        };
        let now = match stat_at_now(self.dir.as_fd(), &self.name) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            now => Some(Seen::of_meta(&now?)),
        };
        let same = match self.listed {
            // The share tells either file for the name, by turns.
            Some(listed) => listed_ino(&self.shown)? == Some(listed),
            None => there.map_or(now.is_none(), |there| there.unedited(now)),
        };
        match same {
            true => Ok(()),
            false => Err(io::Error::from_raw_os_error(libc::EAGAIN)),
        }
    }

    fn rename_over(&self, tmp: &std::ffi::CStr) -> io::Result<()> {
        #[cfg(test)]
        if let Some((&(errno, old_goes), later)) = RENAME_FAILS.get().split_first() {
            RENAME_FAILS.set(later);
            if old_goes {
                self.unlink(&self.name);
            }
            return Err(io::Error::from_raw_os_error(errno));
        }
        let dir = self.dir.as_raw_fd();
        // SAFETY: both names are NUL-terminated and `dir` is open.
        match unsafe { libc::renameat(dir, tmp.as_ptr(), dir, self.name.as_ptr()) } {
            0 => Ok(()),
            _ => Err(io::Error::last_os_error()),
        }
    }

    /// The save once renaming `tmp`, the whole new text, over the old file failed with `e`. On a
    /// drive that cannot rename over a file the old one is rewritten in place, and `tmp` stays when
    /// that leaves it half written. A drive may replace by removing the old file first
    /// (libsmbclient does) and fail between the two: `tmp` then takes the free name, or stays. An
    /// error names a `tmp` that stays, as it may be the only copy there.
    fn replace_after(&mut self, tmp: &std::ffi::CStr, e: io::Error) -> io::Result<Replaced> {
        use std::os::unix::fs::MetadataExt;
        let Some(old) = &self.meta else {
            self.unlink(tmp);
            return Err(e);
        };
        if self.held.is_none() {
            self.held = self.open(libc::O_PATH | libc::O_NOFOLLOW).ok();
        }
        match super::at::id_now(self.dir.as_fd(), &self.name) {
            Ok(now) if now == (old.dev(), old.ino()) => {
                let done = match super::at::cannot_replace(&e) && old.is_file() {
                    true => {
                        let flags = libc::O_RDONLY | libc::O_NOFOLLOW;
                        let new = open_at(self.dir.as_fd(), tmp, flags).map(File::from);
                        new.map_err(Unwritten::from).and_then(|mut new| {
                            rewrite_at(self, |mut f| std::io::copy(&mut new, &mut f).map(drop))
                        })
                    }
                    false => Err(e.into()),
                };
                match done {
                    Err(Unwritten { why, torn: Some(_) }) => Err(self.left_under("new", tmp, why)),
                    done => {
                        self.unlink(tmp);
                        done.map(Replaced::InPlace).map_err(|e| e.why)
                    }
                }
            }
            Ok(_) => {
                self.unlink(tmp);
                Err(e)
            }
            Err(_) => match self.rename_over(tmp) {
                Ok(()) => Ok(Replaced::Renamed),
                Err(_) => Err(self.left_under("new", tmp, e)),
            },
        }
    }

    /// The error of a save that failed with `e`, `text` and `tmp` as in [`LeftUnder`].
    fn left_under(&self, text: &'static str, tmp: &std::ffi::CStr, e: io::Error) -> io::Error {
        let temp = tmp.to_string_lossy().into_owned();
        log::error!("save {}: {e}; {text} text left whole: {temp}", self.shown.display());
        let why = reprisekit::ioerr::why(&crate::netshare::met(&self.shown, e));
        io::Error::new(io::ErrorKind::NotConnected, LeftUnder { text, temp, why })
    }

    fn unlink(&self, leaf: &std::ffi::CStr) {
        let _ = super::unlink_at(self.dir.as_fd(), leaf, 0);
    }

    /// [`copy_xattrs`] from the regular file at `name` onto `to`, which sits in the same folder.
    fn copy_xattrs(&self, to: &std::fs::File) {
        let Ok(held) = self.open(libc::O_PATH | libc::O_NOFOLLOW) else {
            return;
        };
        if held.metadata().is_ok_and(|m| m.is_file())
            && let Ok(src) = std::ffi::CString::new(format!("/proc/self/fd/{}", held.as_raw_fd()))
        {
            copy_xattrs_from(XattrSource::Path(&src, true), to, None);
        }
    }
}

/// A link the save would not follow ([`may_follow`]), as a `PermissionDenied` worded as `EACCES`.
#[derive(Debug)]
pub(super) struct LinkRefused {
    /// The link, on the path the walk took to it.
    pub(super) link: PathBuf,
}

impl std::fmt::Display for LinkRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        io::Error::from_raw_os_error(libc::EACCES).fmt(f)
    }
}

impl std::error::Error for LinkRefused {}

/// Whether a link in `folder` may be followed: always where only its owner may write, else when
/// the link is the saver's, the folder owner's or root's. A sticky folder counts as shared.
fn may_follow(folder: &std::fs::Metadata, link: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    let shared = folder.mode() & (libc::S_ISVTX | libc::S_IWGRP | libc::S_IWOTH) != 0;
    let owner = link_uid(link);
    !shared || owner == 0 || owner == euid() || owner == folder_uid(folder)
}

fn folder_uid(folder: &std::fs::Metadata) -> u32 {
    #[cfg(test)]
    if let Some(uid) = FOLDER_UID.get() {
        return uid;
    }
    std::os::unix::fs::MetadataExt::uid(folder)
}

fn link_uid(link: &std::fs::Metadata) -> u32 {
    #[cfg(test)]
    if let Some(uid) = LINK_UID.get() {
        return uid;
    }
    std::os::unix::fs::MetadataExt::uid(link)
}

/// The most of a file [`write_in_place_at`] holds in memory as its backup; a larger one in a
/// folder the user cannot write is refused (`FileTooLarge`).
const HELD_BACKUP_MAX: u64 = 256 << 20;

/// [`write_in_place_at`] of the file at `path`.
#[cfg(test)]
pub(crate) fn write_in_place(
    path: &Path,
    fill: impl FnOnce(&std::fs::File) -> io::Result<()>,
) -> io::Result<()> {
    write_in_place_at(&Spot::of(path, false)?, fill).map(drop)
}

/// [`rewrite_at`] for a save with no other copy of the new text.
fn write_in_place_at(
    spot: &Spot,
    fill: impl FnOnce(&std::fs::File) -> io::Result<()>,
) -> io::Result<Option<std::fs::Metadata>> {
    rewrite_at(spot, fill).map_err(|e| match e.torn {
        Some(Backup::Beside(_, at)) => spot.left_under("old", &at, e.why),
        Some(Backup::Held(_)) => spot.left_under("none", c"", e.why),
        None => e.why,
    })
}

/// Why [`rewrite_at`] failed.
struct Unwritten {
    why: io::Error,
    /// The old bytes, when they could not be put back either: the file may hold a part of the new.
    torn: Option<Backup>,
}

impl From<io::Error> for Unwritten {
    fn from(why: io::Error) -> Unwritten {
        Unwritten { why, torn: None }
    }
}

/// Rewrites the file the walk found at `spot` in its own inode, a synced 0600 copy of the old bytes
/// beside it (in memory up to [`HELD_BACKUP_MAX`] where none fits) restored on a failed write.
/// The rewritten file's `stat`.
fn rewrite_at(
    spot: &Spot,
    fill: impl FnOnce(&std::fs::File) -> io::Result<()>,
) -> Result<Option<std::fs::Metadata>, Unwritten> {
    use std::io::Seek;
    use std::os::unix::fs::MetadataExt;
    let Some(held) = &spot.held else {
        return Err(io::Error::from(io::ErrorKind::NotFound).into());
    };
    let f = reopen_held_as(held.try_clone()?.into(), true)?;
    let (was, now) = (f.metadata()?, spot.open(libc::O_PATH | libc::O_NOFOLLOW)?.metadata()?);
    // Another file at the name since the walk: the save may be tried again. The held file keeps
    // its inode number from being reused meanwhile.
    if (was.dev(), was.ino()) != (now.dev(), now.ino()) {
        return Err(io::Error::from_raw_os_error(libc::EAGAIN).into());
    }
    let backup = match backup_beside(spot, &f) {
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
            (&f).rewind()?;
            Backup::Held(read_opened(&f, HELD_BACKUP_MAX)?)
        }
        made => made?,
    };
    if let Err(e) = spot.unchanged() {
        backup.discard(spot);
        return Err(e.into());
    }
    if let Err(why) = refill(&f, fill) {
        let restored = restore(&f, &backup);
        match (&restored, &backup) {
            (Ok(()), _) => backup.discard(spot),
            (Err(r), Backup::Beside(_, at)) => log::error!(
                "restore {} from {}: {r}; the old text stays there",
                spot.shown.display(),
                at.to_string_lossy()
            ),
            (Err(r), Backup::Held(_)) => log::error!("restore {}: {r}", spot.shown.display()),
        }
        return Err(Unwritten { why, torn: restored.is_err().then_some(backup) });
    }
    let stat = f.metadata().ok();
    backup.discard(spot);
    Ok(stat)
}

/// The old bytes [`write_in_place_at`] puts back after a failed write: a copy beside the file,
/// read back only through its descriptor, or held in memory.
enum Backup {
    Beside(std::fs::File, std::ffi::CString),
    Held(Vec<u8>),
}

impl Backup {
    fn discard(&self, spot: &Spot) {
        if let Backup::Beside(_, at) = self {
            spot.unlink(at);
        }
    }
}

/// A synced 0600 copy of `old`, the file at `spot`, beside it, open to read.
fn backup_beside(spot: &Spot, mut old: &std::fs::File) -> io::Result<Backup> {
    let (mut copy, at) = spot.create_temp(0o600)?;
    let copied = std::io::copy(&mut old, &mut copy)
        .and_then(|_| super::sync_written(&copy))
        .and_then(|()| std::fs::File::open(format!("/proc/self/fd/{}", copy.as_raw_fd())));
    match copied {
        Ok(back) => Ok(Backup::Beside(back, at)),
        Err(e) => {
            spot.unlink(&at);
            Err(e)
        }
    }
}

fn restore(f: &std::fs::File, backup: &Backup) -> io::Result<()> {
    use std::io::{Seek, Write};
    refill(f, |mut f| match backup {
        Backup::Beside(back, _) => {
            let mut back = back;
            back.rewind()?;
            std::io::copy(&mut back, &mut f).map(drop)
        }
        Backup::Held(bytes) => f.write_all(bytes),
    })
}

/// Empties `f` and writes it anew with `fill`, synced.
fn refill(
    mut f: &std::fs::File,
    fill: impl FnOnce(&std::fs::File) -> io::Result<()>,
) -> io::Result<()> {
    use std::io::Seek;
    f.set_len(0)?;
    #[cfg(test)]
    if REFILL_FAILS.get() {
        return Err(io::Error::from_raw_os_error(libc::EIO));
    }
    f.rewind()?;
    fill(f)?;
    super::sync_written(f)
}

fn on_a_disc(file: &std::fs::File) -> bool {
    const UDF_SUPER_MAGIC: u64 = 0x1501_3346;
    let discs = [libc::ISOFS_SUPER_MAGIC as u64, UDF_SUPER_MAGIC];
    super::at::fs_type(file).is_ok_and(|fs| discs.contains(&fs))
}

/// Give the fresh copy `to` the xattrs (with `trust`, the trust marker made anew), mode and times
/// of the open file or folder `from`; xattrs first, as the mode may drop the write bit. Only a
/// file's mode must succeed, unless the file system keeps none (`EOPNOTSUPP`: gvfs's FUSE folder
/// of a phone). A file's set-user-ID and set-group-ID bits stay behind, as the copy belongs to
/// whoever copies. A copy off a phone, camera or SMB share (`gadget`, the umask from
/// [`gadget_umask`]) gets a new file's or folder's mode under that umask, and no time gvfs gives as 0.
/// A drive or server that refuses the times is noted for this thread's put ([`take_undated`]); one
/// that keeps none, as a phone, is not.
pub(crate) fn copy_meta(
    from: &std::fs::File,
    from_meta: &std::fs::Metadata,
    to: &std::fs::File,
    trust: bool,
    gadget: Option<u32>,
) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    if !leaves_drive(mount_id(from), to) {
        copy_xattrs_from(XattrSource::Open(from.as_fd()), to, trust.then_some(from));
    }
    let mut mode = from_meta.permissions();
    if let Some(umask) = gadget {
        let new = if from_meta.is_dir() { 0o777 } else { 0o666 };
        mode.set_mode(new & !umask);
    } else if !from_meta.is_dir() {
        mode.set_mode(mode.mode() & 0o1777);
    }
    // Archive copies in memory ([`crate::archive::seal`]) and discs are closed to every write; this
    // copy is not, or its owner could not even delete it.
    let own = if from_meta.is_dir() { 0o700 } else { 0o600 };
    if mode.mode() & own != own && (crate::archive::sealed_source(from) || on_a_disc(from)) {
        mode.set_mode(mode.mode() | own);
    }
    match set_mode(to, mode) {
        Err(e) if !from_meta.is_dir() && !keeps_no_modes(&e) => {
            return Err(e);
        }
        _ => {}
    }
    let known = |t: io::Result<std::time::SystemTime>| {
        t.ok().filter(|&t| gadget.is_none() || t != std::time::UNIX_EPOCH)
    };
    let mut times = std::fs::FileTimes::new();
    if let Some(t) = known(from_meta.accessed()) {
        times = times.set_accessed(t);
    }
    if let Some(t) = known(from_meta.modified()) {
        times = times.set_modified(t);
    }
    if set_times(to, times).is_err_and(|e| e.kind() == io::ErrorKind::PermissionDenied) {
        UNDATED.set(true);
    }
    Ok(())
}

thread_local! {
    /// A copy on this thread was refused the times of what it copied.
    static UNDATED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether [`copy_meta`] was refused the times of a copy on this thread since the last call.
pub(crate) fn take_undated() -> bool {
    UNDATED.take()
}

fn set_times(to: &std::fs::File, times: std::fs::FileTimes) -> io::Result<()> {
    #[cfg(test)]
    if let Some(errno) = TIMES_FAIL.get() {
        return Err(io::Error::from_raw_os_error(errno));
    }
    to.set_times(times)
}

/// The gvfs backends that give a file no mode: a phone (`mtp`), a camera (`gphoto2`), an iPhone or
/// iPad (`afc`) and an SMB share. SFTP gives the server's.
const MODELESS: &[&str] = &["mtp", "gphoto2", "afc", "smb-share"];

/// The umask a copy of `path` off a drive without modes ([`on_a_gadget`]) makes its modes under, read
/// once for the whole copy; None for a source elsewhere.
pub(crate) fn gadget_umask(path: &Path) -> Option<u32> {
    on_a_gadget(path).then(umask)
}

/// Whether `path`, or what a link on the way leads to (`~/Phone`), is on a phone, camera or SMB share
/// in gvfs's FUSE folder ([`MODELESS`]). Their backends give no modes, so gvfs makes owner-only ones
/// from what the device allows, and a folder they give no date reads as dated 0.
pub(crate) fn on_a_gadget(path: &Path) -> bool {
    #[cfg(test)]
    if GADGET.get() {
        return true;
    }
    modeless_in(path, gvfs_root)
}

/// [`on_a_gadget`] by `root_of`, the root of the gvfs FUSE mount a path is on.
pub(super) fn modeless_in(path: &Path, root_of: impl FnOnce(&Path) -> Option<PathBuf>) -> bool {
    let real = std::fs::canonicalize(path);
    let path = real.as_deref().unwrap_or(path);
    path.iter().any(|n| share_of(n, MODELESS))
        && root_of(path).is_some_and(|root| share_below(path, &root, MODELESS))
}

/// Whether `dir` is inside a phone's or camera's folder of gvfs's FUSE mount at `root`, named
/// `mtp:host=...` or `gphoto2:host=...`.
pub(crate) fn gadget_folder(dir: &Path, root: &Path) -> bool {
    share_below(dir, root, crate::portable::SCHEMES)
}

/// Whether `dir` is inside a folder of the mount at `root` named for one of `schemes`.
fn share_below(dir: &Path, root: &Path, schemes: &[&str]) -> bool {
    (dir.strip_prefix(root).ok())
        .and_then(|d| d.iter().next())
        .is_some_and(|n| share_of(n, schemes))
}

fn share_of(name: &std::ffi::OsStr, schemes: &[&str]) -> bool {
    (name.to_str())
        .and_then(|s| s.split_once(':'))
        .is_some_and(|(scheme, _)| schemes.contains(&scheme))
}

/// The process's umask, read from /proc so no thread sees it changed; 077 when unreadable.
pub fn umask() -> u32 {
    std::fs::read_to_string("/proc/self/status").ok().and_then(|s| umask_in(&s)).unwrap_or(0o077)
}

/// The `Umask:` line of /proc/<pid>/status text.
pub(super) fn umask_in(status: &str) -> Option<u32> {
    let v = status.lines().find_map(|l| l.strip_prefix("Umask:"))?;
    u32::from_str_radix(v.trim(), 8).ok()
}

/// Whether a failed mode change says the file system keeps no modes, as gvfs's FUSE folder of an SMB
/// share or a phone does.
fn keeps_no_modes(e: &io::Error) -> bool {
    matches!(e.raw_os_error(), Some(libc::EOPNOTSUPP | libc::ENOSYS))
}

/// Gives a new file `f` `mode`, that of the file it replaces or is made from. A file system that
/// keeps no modes leaves it as made, unless that lets the group or others do what `mode` does not.
pub(crate) fn take_mode(f: &std::fs::File, mode: std::fs::Permissions) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let wanted = mode.mode();
    match set_mode(f, mode) {
        Err(e) if keeps_no_modes(&e) => {
            match f.metadata()?.permissions().mode() & 0o077 & !wanted {
                0 => Ok(()),
                _ => Err(e),
            }
        }
        set => set,
    }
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
    /// Tests: the errno every mode change of a copy or a save on this thread fails with.
    pub(crate) static MODE_FAILS: std::cell::Cell<Option<i32>> = const { std::cell::Cell::new(None) };
    /// Tests: the errno every change of a copy's times on this thread fails with.
    pub(crate) static TIMES_FAIL: std::cell::Cell<Option<i32>> = const { std::cell::Cell::new(None) };
    /// Tests: the errno each next rename of a save over its file fails with, and whether the file is
    /// removed first.
    pub(crate) static RENAME_FAILS: std::cell::Cell<&'static [(i32, bool)]> =
        const { std::cell::Cell::new(&[]) };
    /// Tests: whether every write in place on this thread, a restore too, fails once the file is empty.
    pub(crate) static REFILL_FAILS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Tests: whether [`on_a_gadget`] takes every path on this thread to be on a phone or camera
    /// ([`OnAGadget`]).
    static GADGET: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Tests: the uid [`write_document`] takes this thread to run as.
    pub(crate) static EUID: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
    /// Tests: what [`write_document_with`] runs on the path once it has looked at the file.
    pub(crate) static AFTER_STAT: std::cell::Cell<Option<fn(&Path)>> = const { std::cell::Cell::new(None) };
    /// Tests: the uid [`Spot::of`] takes every link's folder to belong to.
    pub(crate) static FOLDER_UID: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
    /// Tests: the uid [`Spot::of`] takes every link to belong to.
    pub(crate) static LINK_UID: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
    /// Tests: what [`Spot::of`] runs on a link once it has let it be followed.
    pub(crate) static AFTER_LINK: std::cell::Cell<Option<fn(&Path)>> = const { std::cell::Cell::new(None) };
}

/// Tests: [`on_a_gadget`] takes every path on this thread to be on a phone or camera until this
/// drops, a failed assertion included.
#[cfg(test)]
pub(crate) struct OnAGadget;

#[cfg(test)]
impl OnAGadget {
    pub(crate) fn new() -> OnAGadget {
        GADGET.set(true);
        OnAGadget
    }
}

#[cfg(test)]
impl Drop for OnAGadget {
    fn drop(&mut self) {
        GADGET.set(false);
    }
}

/// The uid that owns a file this process creates.
pub(super) fn euid() -> u32 {
    #[cfg(test)]
    if let Some(uid) = EUID.get() {
        return uid;
    }
    rustix::process::geteuid().as_raw()
}

/// Copy `from`'s extended attributes (no link followed) onto `to`, best effort: never file
/// capabilities or the trust marker, and nothing off a drive.
pub fn copy_xattrs(from: &Path, to: &std::fs::File) {
    copy_xattrs_as(from, to, leaves_drive(path_mount_id(from), to), None);
}

/// Whether mount `src` is a drive's and `to` is on another mount ([`off_a_drive`]). By mount id: a
/// btrfs file's device number is its subvolume's, which the mount table never lists.
fn leaves_drive(src: Option<u64>, to: &std::fs::File) -> bool {
    let dst = mount_id(to);
    // Asked for each file: a copy within one mount reads no mount table.
    (src.is_none() || src != dst) && off_a_drive(mountinfo().as_deref(), src, dst)
}

/// The id of the mount `file` is on, as mountinfo's first field names it.
pub(super) fn mount_id(file: impl AsFd) -> Option<u64> {
    statx_mount_id(file.as_fd().as_raw_fd(), c"", libc::AT_EMPTY_PATH)
}

/// The id of the mount `path` is on, no link followed.
pub(super) fn path_mount_id(path: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    statx_mount_id(libc::AT_FDCWD, &path, libc::AT_SYMLINK_NOFOLLOW)
}

/// The mount `path` is on, or its target's when it is a link and `follow`.
pub(crate) fn mount_of(path: &Path, follow: bool) -> Option<crate::thumbnails::MountOf> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let flags = match follow {
        true => 0,
        false => libc::AT_SYMLINK_NOFOLLOW,
    };
    let st = statx(libc::AT_FDCWD, &path, flags, MOUNT)?;
    Some(crate::thumbnails::MountOf {
        id: (st.stx_mask & libc::STATX_MNT_ID != 0).then_some(st.stx_mnt_id)?,
        encrypted: st.stx_attributes & libc::STATX_ATTR_ENCRYPTED as u64 != 0,
    })
}

fn statx_mount_id(dir: libc::c_int, path: &std::ffi::CStr, flags: libc::c_int) -> Option<u64> {
    let st = statx(dir, path, flags, MOUNT)?;
    (st.stx_mask & libc::STATX_MNT_ID != 0).then_some(st.stx_mnt_id)
}

/// The number of the mount that `path` leads to, which no later mount gets until the system starts
/// again.
pub(super) fn unique_mount_id(path: &Path) -> Option<u64> {
    let path = super::at::c_path(path).ok()?;
    let st = statx(libc::AT_FDCWD, &path, 0, libc::STATX_MNT_ID_UNIQUE)?;
    (st.stx_mask & libc::STATX_MNT_ID_UNIQUE != 0).then_some(st.stx_mnt_id)
}

const MOUNT: libc::c_uint = libc::STATX_MNT_ID | libc::STATX_BTIME;

fn statx(
    dir: libc::c_int,
    path: &std::ffi::CStr,
    flags: libc::c_int,
    mask: libc::c_uint,
) -> Option<libc::statx> {
    // SAFETY: an all-zero statx is a valid value for the call to fill.
    let mut st: libc::statx = unsafe { std::mem::zeroed() };
    // SAFETY: `dir` is open or AT_FDCWD for the call, `path` is NUL-terminated and `st` outlives
    // it.
    let rc = unsafe {
        let flags = flags | libc::AT_STATX_DONT_SYNC;
        libc::statx(dir, path.as_ptr(), flags, mask, &mut st)
    };
    (rc == 0).then_some(st)
}

/// Whether `file` is on a drive ([`crate::places::drive_mount_id`]).
pub(crate) fn on_a_drive(file: &std::fs::File) -> bool {
    crate::places::drive_mount_id(mountinfo().as_deref(), mount_id(file))
}

/// Whether the open `file` is in gvfs's FUSE folder, asking its drive nothing.
pub(super) fn on_gvfs(file: &std::fs::File) -> bool {
    mount_id(file).is_some_and(|id| gvfs_mount(id).is_some())
}

/// Where the gvfs FUSE mount holding folder `dir` is mounted, by `dir`'s mount id.
pub(crate) fn gvfs_root(dir: &Path) -> Option<PathBuf> {
    gvfs_mount(path_mount_id(dir)?)
}

/// [`crate::places::gvfs_root`] by the mount table as it is now.
fn gvfs_mount(id: u64) -> Option<PathBuf> {
    crate::places::gvfs_root(&mountinfo()?, id)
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
    use std::os::unix::ffi::OsStrExt;
    let Ok(src) = std::ffi::CString::new(from.as_os_str().as_bytes()) else {
        return;
    };
    copy_xattrs_from(XattrSource::Path(&src, false), to, from_file);
}

/// Where [`copy_xattrs_from`] reads: the file at a path, through a link at it when `follow`, or
/// an open file.
enum XattrSource<'a> {
    Path(&'a std::ffi::CStr, bool),
    Open(std::os::fd::BorrowedFd<'a>),
}

impl XattrSource<'_> {
    fn list(&self, buf: *mut libc::c_char, len: usize) -> isize {
        // SAFETY: the path is NUL-terminated or the fd open, and `buf` is writable for `len`.
        unsafe {
            match *self {
                XattrSource::Path(p, true) => libc::listxattr(p.as_ptr(), buf, len),
                XattrSource::Path(p, false) => libc::llistxattr(p.as_ptr(), buf, len),
                XattrSource::Open(fd) => libc::flistxattr(fd.as_raw_fd(), buf, len),
            }
        }
    }

    fn get(&self, name: &std::ffi::CStr, buf: *mut libc::c_void, len: usize) -> isize {
        let name = name.as_ptr();
        // SAFETY: the path and `name` are NUL-terminated or the fd open, and `buf` is writable
        // for `len`.
        unsafe {
            match *self {
                XattrSource::Path(p, true) => libc::getxattr(p.as_ptr(), name, buf, len),
                XattrSource::Path(p, false) => libc::lgetxattr(p.as_ptr(), name, buf, len),
                XattrSource::Open(fd) => libc::fgetxattr(fd.as_raw_fd(), name, buf, len),
            }
        }
    }
}

/// [`copy_xattrs_as`] from `src`.
fn copy_xattrs_from(src: XattrSource, to: &std::fs::File, from_file: Option<&std::fs::File>) {
    use std::os::fd::AsRawFd;
    let Some(names) = read_sized(|buf, len| src.list(buf, len)) else {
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
        let value = read_sized(|buf, len| src.get(&name, buf.cast(), len));
        let Some(value) = value else { continue };
        let default_acl = name.as_c_str() == c"system.posix_acl_default";
        let value = match default_acl {
            true => crate::rights::for_a_copy(value, umask()),
            false => Some(value),
        };
        let Some(value) = value else { continue };
        // SAFETY: the fd is open, `name` is NUL-terminated and `value` is readable for its length.
        unsafe {
            libc::fsetxattr(to.as_raw_fd(), name.as_ptr(), value.as_ptr().cast(), value.len(), 0)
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
