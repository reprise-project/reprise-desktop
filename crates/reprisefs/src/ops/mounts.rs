use super::left::{LeftOut, Why};
use crate::netshare::shown_path;
use crate::places::{away, drive_away, drive_mount, drive_root, not_connected};
use reprisebus::mutex::lock;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io;
use std::os::fd::{AsFd, AsRawFd};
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

/// `path`, or where the item is that it leads to through an open folder.
fn known(path: &Path) -> PathBuf {
    match path.starts_with("/proc/self/fd") {
        true => lexical_canonical(path),
        false => path.to_path_buf(),
    }
}

/// The error naming `path` as a mounted drive's root or a btrfs subvolume, which a move or merge
/// does not take.
pub(crate) fn mount_root_error(path: &Path) -> io::Error {
    let subvolume = is_mount_point(path) && !mounted_at(path);
    let path = shown_path(&known(path));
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
    let walked = crate::progress::current().is_some_and(|m| m.walked_clear(&known(root)));
    let dev_of: Option<DevOf> = (!walked).then_some(&dev_of);
    if let Some(inner) = mount_under(root, dev_of, &mount_points())? {
        let (root, at) = (shown_path(&known(root)), shown_path(&known(&inner)));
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
    crate::places::mount_by_id(&mountinfo, id?).map(|m| (m.dev, m.point()))
}

/// The mount that leads to `path` on a drive without a journal, as a text that no other mount ever
/// has: its number, and the start of the system's boot id. None on every other drive.
pub(crate) fn mounted(path: &Path) -> Option<String> {
    let fs = super::put::fs_type(path)?;
    if !super::put::no_journal(fs) && !super::unfit::fuse_block(path, fs) {
        return None;
    }
    let id = super::fileio::unique_mount_id(path)?;
    let boot = crate::archive::boot().ok()?;
    Some(format!("{id} {}", String::from_utf8_lossy(boot.get(..8)?)))
}

/// Whether the drive of `dir`, which had the mount `was` ([`mounted`]), is out or was since.
pub(crate) fn out_since(dir: &Path, was: Option<&str>) -> bool {
    mounted(dir).as_deref() != was || was.is_some() && drive_away(dir).is_some()
}

pub(crate) struct Used {
    /// Its first [`mounted`].
    first: String,
    ntfs: bool,
}

thread_local! {
    /// The drives without a journal of this thread's job, by where they are mounted.
    pub(crate) static USED: RefCell<BTreeMap<PathBuf, Used>> = const { RefCell::new(BTreeMap::new()) };
}

/// This thread's job uses the drive that `dir` is on, for [`unplugged`] and [`on_ntfs`].
pub(crate) fn uses(dir: &Path) {
    if let Some((first, (dev, at))) = mounted(dir).zip(file_system_of(dir)) {
        let new = || Used { first, ntfs: super::unfit::ntfs(dir, dev) };
        USED.with_borrow_mut(|used| _ = used.entry(at).or_insert_with(new));
    }
}

/// The name of the drive of `dir` once it was unplugged in this thread's job, which then deletes
/// nothing of before there: a file the pull cut off can share its space with a later one.
pub(crate) fn unplugged(dir: &Path) -> Option<String> {
    let at = used(dir, |at, drive| out_since(at, Some(&drive.first)))?;
    Some(crate::trash::drive_name(&at))
}

/// Whether the drive of `dir`, which may be out by now, is an NTFS one that this thread's job
/// [`uses`].
pub(crate) fn on_ntfs(dir: &Path) -> bool {
    used(dir, |_, drive| drive.ntfs).is_some()
}

/// Where the drive of `dir` that `which` holds for is, or was, mounted.
fn used(dir: &Path, which: impl Fn(&Path, &Used) -> bool) -> Option<PathBuf> {
    USED.with_borrow(|used| {
        let real = (!used.is_empty()).then(|| std::fs::canonicalize(dir))?;
        let real = real.unwrap_or_else(|_| dir.to_path_buf());
        // The path of an open folder loses its mount point once the mount is detached.
        let now = mounted(dir);
        let on =
            |at: &Path, drive: &Used| real.starts_with(at) || now.as_ref() == Some(&drive.first);
        used.iter().find(|(at, drive)| on(at, drive) && which(at, drive)).map(|(at, _)| at.clone())
    })
}

/// [`drive_away`], also where a drive that this thread's job used ([`uses`]) left only the folder
/// udisks mounted it on: put back in, it is mounted beside that.
pub(crate) fn drive_gone(dir: &Path) -> Option<io::Error> {
    drive_away(dir).or_else(|| {
        let bare = drive_mount(dir) && drive_root(dir).is_none();
        bare.then(|| unplugged(dir)).flatten().map(not_connected)
    })
}

/// Whether the drive of the open folder `dir`, known as `shown`, went away: a Retry in it fails
/// even once the drive is back, which is another mount.
pub(super) fn went(dir: impl AsFd, shown: &Path) -> bool {
    let held = format!("/proc/self/fd/{}", dir.as_fd().as_raw_fd());
    let [held, now] = [Path::new(&held), shown].map(super::fileio::unique_mount_id);
    drive_away(shown).is_some() || held.zip(now).is_some_and(|(held, now)| held != now)
}

/// Whether the open folder `dir` outlived its mount: the drive may come back without its changes.
pub(super) fn detached(dir: &Path) -> bool {
    let Ok((_, Some(id))) = mount_of(&dir.join(".")) else {
        return false;
    };
    let table = std::fs::read("/proc/self/mountinfo");
    table.is_ok_and(|table| crate::places::mount_by_id(&table, id).is_none())
}

/// The drive a put goes to, for its answers ([`crate::replace::Replacing::on_again`]).
pub(crate) struct Answered {
    dir: PathBuf,
    mount: Option<u64>,
    drive: Option<Drive>,
}

impl Answered {
    pub(crate) fn into(dir: &Path) -> Answered {
        let drive = Drive::of(dir).ok().filter(|drive| !drive.id.is_empty());
        Answered { dir: dir.to_path_buf(), mount: super::fileio::unique_mount_id(dir), drive }
    }

    /// Whether the drive was out since, and the same one is back at its place.
    pub(crate) fn is_back(&self) -> bool {
        super::fileio::unique_mount_id(&self.dir) != self.mount
            && self.drive.is_some()
            && Drive::of(&self.dir).ok() == self.drive
    }
}

/// What a move leaves of `src`, whose copy landed in `dir` and was `flushed` there, once a drive of
/// the two is [`unplugged`], or that of `dir` was before ([`super::parts::cut_off_on`]).
pub(crate) fn kept_original(src: &Path, dir: &Path, flushed: io::Result<()>) -> Option<LeftOut> {
    let mut drives = [Some(dir), src.parent()].into_iter().flatten();
    let pulled = drives.find_map(|at| Some((unplugged(at)?, at)));
    let suspect = pulled.or_else(|| Some((super::parts::cut_off_on(dir)?, dir)));
    let why = match (suspect, flushed) {
        (Some((drive, at)), _) => Why::Unplugged { drive, ntfs: on_ntfs(at) },
        (None, Ok(())) => return None,
        // A journal can take the landing back too.
        (None, Err(e)) => match std::fs::canonicalize(dir).ok().and_then(|dir| away(&dir)) {
            Some(drive) => Why::Unplugged { drive, ntfs: false },
            None => Why::Failed(reprisekit::ioerr::why(&e)),
        },
    };
    Some(LeftOut::whole(why))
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
    pub(super) fn holding(dir: &std::fs::File) -> io::Result<Drive> {
        let unknown = || io::Error::other("the mount table does not list it");
        let dot = format!("/proc/self/fd/{}/.", dir.as_raw_fd());
        let id = mount_of(Path::new(&dot))?.1.ok_or_else(unknown)?;
        let table = std::fs::read("/proc/self/mountinfo")?;
        let mount = crate::places::mount_by_id(&table, id).ok_or_else(unknown)?;
        let source = mount.source().to_string_lossy().into_owned();
        // A btrfs may be of several devices, and any of them the source.
        let id = match crate::usage::fs_info(dir) {
            Some(uuid) => uuid.iter().map(|b| format!("{b:02x}")).collect(),
            None if source.starts_with("/dev/") => crate::bincap::drive_key(&source, Path::new("")),
            None => source,
        };
        Ok(Drive { at: mount.point(), id })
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

#[derive(Clone)]
struct Table {
    info: Arc<[u8]>,
    points: Arc<[PathBuf]>,
}

/// `/proc/self/mountinfo` held open, and what was last read from it.
static HELD: Mutex<Option<(std::fs::File, Table)>> = Mutex::new(None);

/// Read again once the kernel flags a mount or unmount. The rename of a folder over a mount point
/// goes unflagged, so what needs that path as it is now reads the file itself.
fn held_table() -> Option<Table> {
    let mut held = lock(&HELD);
    if let Some((file, table)) = held.as_ref()
        && !table_changed(file)
    {
        return Some(table.clone());
    }
    let file = match held.take() {
        Some((file, _)) => file,
        None => std::fs::File::open("/proc/self/mountinfo").ok()?,
    };
    let info: Arc<[u8]> = read_from_start(&file).ok()?.into();
    let points = (info.split(|&b| b == b'\n'))
        .filter_map(|line| line.split(|&b| b == b' ').nth(4))
        .map(crate::places::mount_path)
        .collect();
    let table = Table { info, points };
    *held = Some((file, table.clone()));
    Some(table)
}

/// Every mount point; none when the table cannot be read.
pub fn mount_points() -> Arc<[PathBuf]> {
    held_table().map_or_else(|| Arc::from([]), |table| table.points)
}

/// None when the table cannot be read, which is not a table without mounts.
pub(super) fn mountinfo() -> Option<Arc<[u8]>> {
    Some(held_table()?.info)
}

/// Whether the mount table changed since the last poll of `file` (or its open). Each poll clears
/// the flag, so the read after it never misses a change: a later one flags the next poll.
fn table_changed(file: &std::fs::File) -> bool {
    !matches!(reprisebus::ready(file, libc::POLLPRI, Some(std::time::Duration::ZERO)), Ok(0))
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
