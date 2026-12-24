use crate::netshare::shown_path;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// Whether a directory on device `dev`, inside a directory on
/// `parent_dev`, is the root of another file system: a mount point, or a
/// btrfs subvolume. A move off its device copies it, empties it, then
/// fails to remove the root itself, so none may be a move's source.
pub fn mount_root(dev: u64, parent_dev: u64) -> bool {
    dev != parent_dev
}

/// [`mount_root`] for `path` against its lexical parent. `/` is one; a
/// symlink never is (it lives in its parent's file system). A path that
/// cannot be read is not: the operation on it fails on its own.
pub fn is_mount_point(path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    if meta.is_symlink() {
        return false;
    }
    let parent = match path.parent() {
        None => return true,
        Some(p) if p.as_os_str().is_empty() => Path::new("."),
        Some(p) => p,
    };
    std::fs::metadata(parent).is_ok_and(|p| mount_root(meta.dev(), p.dev()))
}

/// `Err` when `path` [is a mount point](is_mount_point) or is one in the mount table (a bind
/// mount on its own drive): the check every move, trash and erase makes before it touches the
/// source.
pub fn refuse_mount_point(path: &Path) -> io::Result<()> {
    if is_mount_point(path) || mount_points().contains(&lexical_canonical(path)) {
        return Err(mount_root_error(path));
    }
    Ok(())
}

/// The error naming `path` as a mounted drive's root, which a move or merge does not take.
pub(crate) fn mount_root_error(path: &Path) -> io::Error {
    let path = shown_path(path);
    io::Error::new(
        io::ErrorKind::ResourceBusy,
        reprisekit::tr!("mount-root", path = path.as_str()),
    )
}

/// `Err` when a folder anywhere under `root` is a [`mount_root`] or a mount point in the mount
/// table: the check before a tree is copied then removed, erased or trashed, since each would
/// empty the drive mounted there. Links are not followed. A file or a link as `root` holds
/// nothing. Under a job whose totals walk already found no other device below `root`
/// ([`crate::progress::walk`]), only the table is read.
pub fn refuse_holding_mount(root: &Path) -> io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    let dev_of = |p: &Path| std::fs::symlink_metadata(p).map(|m| m.dev());
    let walked = crate::progress::current().is_some_and(|m| m.walked_clear(root));
    let dev_of: Option<DevOf> = (!walked).then_some(&dev_of);
    if let Some(inner) = mount_under(root, dev_of, &mount_points())? {
        return Err(io::Error::new(
            io::ErrorKind::ResourceBusy,
            reprisekit::tr!(
                "holds-mount",
                root = shown_path(root),
                inner = shown_path(&inner)
            ),
        ));
    }
    Ok(())
}

/// Whether a rename from `a` to `b` (links not followed) crosses mounts, so a move copies: their
/// drives differ, or they are two mounts of one drive (a bind mount), which share a device.
pub(crate) fn crosses_mounts(a: &Path, b: &Path) -> io::Result<bool> {
    #[cfg(test)]
    if crate::trash::CROSS_MOUNTS.get() {
        return Ok(true);
    }
    let (a, b) = (mount_of(a)?, mount_of(b)?);
    Ok(a.0 != b.0 || a.1.zip(b.1).is_some_and(|(a, b)| a != b))
}

/// The device of `path`, a link taken as a link and an automount point not mounted, and its mount
/// id where the kernel gives one.
fn mount_of(path: &Path) -> io::Result<(u64, Option<u64>)> {
    let c = std::ffi::CString::new(path.as_os_str().as_encoded_bytes())?;
    let mut stx = std::mem::MaybeUninit::<libc::statx>::zeroed();
    // SAFETY: `c` is a NUL-terminated path that outlives the call and `stx` a writable statx
    // buffer.
    let r = unsafe {
        libc::statx(
            libc::AT_FDCWD,
            c.as_ptr(),
            libc::AT_SYMLINK_NOFOLLOW | libc::AT_NO_AUTOMOUNT,
            libc::STATX_BASIC_STATS | libc::STATX_MNT_ID,
            stx.as_mut_ptr(),
        )
    };
    if r != 0 {
        let e = io::Error::last_os_error();
        // A sandbox may refuse statx; the device alone still tells two drives apart.
        return match e.raw_os_error() {
            Some(libc::ENOSYS | libc::EPERM) => {
                use std::os::unix::fs::MetadataExt;
                Ok((std::fs::symlink_metadata(path)?.dev(), None))
            }
            _ => Err(e),
        };
    }
    // SAFETY: statx filled `stx`.
    let stx = unsafe { stx.assume_init() };
    let dev = libc::makedev(stx.stx_dev_major, stx.stx_dev_minor);
    let id = (stx.stx_mask & libc::STATX_MNT_ID != 0).then_some(stx.stx_mnt_id);
    Ok((dev, id))
}

/// The device number of the file system holding `path`, one for all the subvolumes of a btrfs, and
/// where the mount `path` is reached through sits. None where the kernel or the mount table does
/// not say.
pub fn file_system_of(path: &Path) -> Option<(u64, PathBuf)> {
    let (_, id) = mount_of(&std::fs::canonicalize(path).ok()?).ok()?;
    let mountinfo = std::fs::read("/proc/self/mountinfo").ok()?;
    crate::places::mount_by_id(&mountinfo, id?)
}

/// The drive or share a folder is on, told from another one that is mounted at the same place later.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Drive {
    /// Where it is mounted.
    pub at: PathBuf,
    /// A drive's UUID, a share's address; empty for a drive without a UUID.
    pub id: String,
}

impl Drive {
    /// The drive the folder `path` is on.
    pub fn of(path: &Path) -> io::Result<Drive> {
        Self::holding(&std::fs::File::open(path)?)
    }

    /// The drive of the open folder `dir`. Opening it mounted what an automount point stands for.
    fn holding(dir: &std::fs::File) -> io::Result<Drive> {
        use std::os::fd::AsRawFd;
        let unknown = || io::Error::other("the mount table does not list it");
        let dot = format!("/proc/self/fd/{}/.", dir.as_raw_fd());
        let id = mount_of(Path::new(&dot))?.1.ok_or_else(unknown)?;
        let table = std::fs::read("/proc/self/mountinfo")?;
        let (_, at) = crate::places::mount_by_id(&table, id).ok_or_else(unknown)?;
        let source = crate::places::mount_source_by_id(&table, id).ok_or_else(unknown)?;
        // A btrfs may be of several devices, and any of them the source.
        let id = match crate::usage::fs_info(dir) {
            Some(uuid) => uuid.iter().map(|b| format!("{b:02x}")).collect(),
            None if source.starts_with("/dev/") => crate::bincap::drive_key(&source, Path::new("")),
            None => source,
        };
        Ok(Drive { at, id })
    }

    /// Opens the folder `path`, no part of which may be a link; None when it is on another drive
    /// than this one.
    pub fn open(&self, path: &Path) -> io::Result<Option<std::fs::File>> {
        let dir = super::at::open_resolved(
            super::at::cwd(),
            &super::at::c_path(path)?,
            libc::O_RDONLY | libc::O_DIRECTORY,
            libc::RESOLVE_NO_SYMLINKS,
        )?;
        let dir = std::fs::File::from(dir);
        Ok((Self::holding(&dir)? == *self).then_some(dir))
    }
}

/// The device of a path, not followed through a link.
pub(super) type DevOf<'a> = &'a dyn Fn(&Path) -> io::Result<u64>;

/// The first entry of `mounts` that is `root` or lies under it, else the first folder under
/// `root` whose device, per `dev_of`, differs from the folder holding it (`None` skips that
/// walk). A folder below `root` that cannot be listed or looked at is skipped: the copy and the
/// remove cannot reach into it either, and fail there on their own.
pub(super) fn mount_under(
    root: &Path,
    dev_of: Option<DevOf>,
    mounts: &[PathBuf],
) -> io::Result<Option<PathBuf>> {
    if !std::fs::symlink_metadata(root)?.is_dir() {
        return Ok(None);
    }
    let canon = lexical_canonical(root);
    if let Some(m) = mounts.iter().find(|m| m.starts_with(&canon)) {
        return Ok(Some(m.clone()));
    }
    let Some(dev_of) = dev_of else {
        return Ok(None);
    };
    let mut dirs = vec![(root.to_path_buf(), dev_of(root)?)];
    while let Some((dir, dev)) = dirs.pop() {
        crate::progress::step();
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            // `DirEntry::file_type` does not follow a link.
            if !entry.file_type().is_ok_and(|k| k.is_dir()) {
                continue;
            }
            let path = entry.path();
            let Ok(sub) = dev_of(&path) else {
                continue;
            };
            if mount_root(sub, dev) {
                return Ok(Some(path));
            }
            dirs.push((path, sub));
        }
    }
    Ok(None)
}

#[cfg(test)]
thread_local! {
    pub(super) static TABLE_READS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// `/proc/self/mounts` held open with the mount points last read from it.
static HELD: Mutex<Option<(std::fs::File, Arc<[PathBuf]>)>> = Mutex::new(None);

/// Every mount point in `/proc/self/mounts`; none when it cannot be read. The table is read again
/// only once the kernel flags a mount or unmount on the file held open, so it is never stale.
pub(crate) fn mount_points() -> Arc<[PathBuf]> {
    let mut held = HELD
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((file, points)) = held.as_ref()
        && !table_changed(file)
    {
        return points.clone();
    }
    let file = match held.take() {
        Some((file, _)) => Ok(file),
        None => std::fs::File::open("/proc/self/mounts"),
    };
    let Ok(file) = file else {
        return Arc::from([]);
    };
    let Ok(bytes) = read_from_start(&file) else {
        return Arc::from([]);
    };
    let points: Arc<[PathBuf]> = crate::places::mount_table(&bytes)
        .into_iter()
        .map(|(p, _)| p)
        .collect();
    *held = Some((file, points.clone()));
    points
}

/// Whether the mount table changed since the last poll of `file` (or its open). Each poll clears
/// the flag, so the read after it never misses a change: a later one flags the next poll.
fn table_changed(file: &std::fs::File) -> bool {
    use std::os::fd::AsRawFd;
    let mut fd = libc::pollfd {
        fd: file.as_raw_fd(),
        events: libc::POLLPRI,
        revents: 0,
    };
    // SAFETY: `fd` is one valid pollfd and `file` stays open for the call.
    unsafe { libc::poll(&mut fd, 1, 0) != 0 }
}

fn read_from_start(mut file: &std::fs::File) -> io::Result<Vec<u8>> {
    use std::io::{Read, Seek};
    #[cfg(test)]
    TABLE_READS.set(TABLE_READS.get() + 1);
    file.seek(io::SeekFrom::Start(0))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// `path` with its folder resolved, as the mount table spells it; the last component is kept as
/// it is, so a link is never followed. `path` itself when the folder cannot be resolved.
fn lexical_canonical(path: &Path) -> PathBuf {
    match (path.parent(), path.file_name()) {
        (Some(dir), Some(name)) => {
            let dir = if dir.as_os_str().is_empty() {
                Path::new(".")
            } else {
                dir
            };
            std::fs::canonicalize(dir).map_or_else(|_| path.to_path_buf(), |d| d.join(name))
        }
        _ => path.to_path_buf(),
    }
}
