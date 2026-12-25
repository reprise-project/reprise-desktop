use crate::netshare::shown_path;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// Whether a folder is on another device than its parent: a mount point ([`mounted_at`]) or a btrfs
/// subvolume. A move off its device would empty it and then fail to remove the root itself.
pub fn mount_root(dev: u64, parent_dev: u64) -> bool {
    dev != parent_dev
}

/// Against the lexical parent. `/` is one; a symlink never is. A path that cannot be read is not:
/// the operation on it fails on its own.
pub fn is_mount_point(path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    if meta.is_symlink() {
        return false;
    }
    #[cfg(test)]
    if OWN_DEVICE.with_borrow(|p| p.as_deref() == Some(path)) {
        return true;
    }
    let parent = match path.parent() {
        None => return true,
        Some(p) if p.as_os_str().is_empty() => Path::new("."),
        Some(p) => p,
    };
    std::fs::metadata(parent).is_ok_and(|p| mount_root(meta.dev(), p.dev()))
}

#[cfg(test)]
thread_local! {
    /// Tests: a folder that has a device number of its own though nothing is mounted there, as a
    /// btrfs subvolume has.
    pub(crate) static OWN_DEVICE: std::cell::RefCell<Option<PathBuf>> =
        const { std::cell::RefCell::new(None) };
}

/// Whether a drive is mounted at `path`, a bind mount of its own drive too.
pub(crate) fn mounted_at(path: &Path) -> bool {
    let at = lexical_canonical(path);
    let id_of = |p: &Path| mount_of(p).ok()?.1;
    mounted_in(&at, &mount_points(), &id_of).unwrap_or_else(|| is_mount_point(path))
}

/// `id_of` gives a path's mount id; None where it gives none.
pub(super) fn mounted_in(
    at: &Path,
    mounts: &[PathBuf],
    id_of: &dyn Fn(&Path) -> Option<u64>,
) -> Option<bool> {
    if mounts.iter().any(|m| m == at) {
        return Some(true);
    }
    Some(id_of(at)? != id_of(at.parent()?)?)
}

/// The check every merge, trash and erase, and a move to another drive, makes before it touches the
/// source: a mount point (a bind mount on its own drive too) or a btrfs subvolume.
pub fn refuse_mount_point(path: &Path) -> io::Result<()> {
    if is_mount_point(path) || mount_points().contains(&lexical_canonical(path)) {
        return Err(mount_root_error(path));
    }
    Ok(())
}

/// The error naming `path` as a mounted drive's root or a btrfs subvolume, which a move or merge
/// does not take.
pub(crate) fn mount_root_error(path: &Path) -> io::Error {
    let subvolume = is_mount_point(path) && !mounted_at(path);
    let path = shown_path(path);
    let text = match subvolume {
        true => reprisekit::tr!("subvolume-root", path = path.as_str()),
        false => reprisekit::tr!("mount-root", path = path.as_str()),
    };
    io::Error::new(io::ErrorKind::ResourceBusy, text)
}

/// `Err` when a folder under `root` is a [`mount_root`] or in the mount table: the check before a
/// tree is removed, erased or trashed, which would empty the drive mounted there. Links are not
/// followed. Under a job whose totals walk already found no other device below `root`
/// ([`crate::progress::walk`]), only the table is read.
pub fn refuse_holding_mount(root: &Path) -> io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    let dev_of = |p: &Path| {
        let dev = std::fs::symlink_metadata(p)?.dev();
        #[cfg(test)]
        if OWN_DEVICE.with_borrow(|own| own.as_deref() == Some(p)) {
            return Ok(!dev);
        }
        Ok(dev)
    };
    let walked = crate::progress::current().is_some_and(|m| m.walked_clear(root));
    let dev_of: Option<DevOf> = (!walked).then_some(&dev_of);
    if let Some(inner) = mount_under(root, dev_of, &mount_points())? {
        let (root, at) = (shown_path(root), shown_path(&inner));
        let text = match mounted_at(&inner) {
            true => reprisekit::tr!("holds-mount", root = root, inner = at),
            false => reprisekit::tr!("holds-subvolume", root = root, inner = at),
        };
        return Err(io::Error::new(io::ErrorKind::ResourceBusy, text));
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

/// The device number, one for all the subvolumes of a btrfs, and the mount point `path` is reached
/// through. None where the kernel or the mount table does not say.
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
    pub fn of(path: &Path) -> io::Result<Drive> {
        Self::holding(&std::fs::File::open(path)?)
    }

    /// Opening `dir` mounted what an automount point stands for.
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

    /// No part of `path` may be a link; None when it is on another drive than this one.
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

/// The first of `mounts` at or under `root`, else the first folder under it on another device than
/// the folder holding it (`dev_of`; `None` skips that walk). A folder that cannot be listed is
/// skipped: the copy and the remove cannot reach into it either, and fail there on their own.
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

/// `/proc/self/mountinfo` held open, with its text and the mount points last read from it.
static HELD: Mutex<Option<(std::fs::File, Arc<[u8]>, Arc<[PathBuf]>)>> = Mutex::new(None);

/// Read again once the kernel flags a mount or unmount. The rename of a folder over a mount point
/// goes unflagged, so what needs that path as it is now reads the file itself.
fn held_table() -> Option<(Arc<[u8]>, Arc<[PathBuf]>)> {
    let mut held = HELD.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((file, info, points)) = held.as_ref()
        && !table_changed(file)
    {
        return Some((info.clone(), points.clone()));
    }
    let file = match held.take() {
        Some((file, ..)) => file,
        None => std::fs::File::open("/proc/self/mountinfo").ok()?,
    };
    let info: Arc<[u8]> = read_from_start(&file).ok()?.into();
    let points: Arc<[PathBuf]> = (info.split(|&b| b == b'\n'))
        .filter_map(|line| line.split(|&b| b == b' ').nth(4))
        .map(crate::places::mount_path)
        .collect();
    *held = Some((file, info.clone(), points.clone()));
    Some((info, points))
}

/// Every mount point; none when the table cannot be read.
pub fn mount_points() -> Arc<[PathBuf]> {
    held_table().map_or_else(|| Arc::from([]), |(_, points)| points)
}

/// None when the table cannot be read, which is not a table without mounts.
pub(super) fn mountinfo() -> Option<Arc<[u8]>> {
    Some(held_table()?.0)
}

/// Whether the mount table changed since the last poll of `file` (or its open). Each poll clears
/// the flag, so the read after it never misses a change: a later one flags the next poll.
fn table_changed(file: &std::fs::File) -> bool {
    use std::os::fd::AsRawFd;
    let mut fd = libc::pollfd { fd: file.as_raw_fd(), events: libc::POLLPRI, revents: 0 };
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
            let dir = if dir.as_os_str().is_empty() { Path::new(".") } else { dir };
            std::fs::canonicalize(dir).map_or_else(|_| path.to_path_buf(), |d| d.join(name))
        }
        _ => path.to_path_buf(),
    }
}
