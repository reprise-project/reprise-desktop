//! Where a scratch folder goes: under the cache folder, or, for what comes out of an archive on an
//! encrypted drive, into the runtime folder, which is memory and ends with the session. A changed
//! copy would end with it too, so a folder there is closed to saves ([`super::seal`]) before a
//! program is told of it, and one that keeps to that asks where to save instead. The whole session
//! needs the runtime folder, so half of it stays free ([`room`]).

use crate::archivecopy::{cstring, get_xattr, set_xattr};
use crate::extract::Limits;
use crate::flock::Locked;
use crate::places::mount_by_id;
use reprisekit::tr;
use std::ffi::CStr;
use std::fs::File;
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Component, Path, PathBuf};

/// The xattr on a scratch folder in the runtime folder: the mount its archive is on
/// ([`mount_key`]), or [`NO_MOUNT`].
const LOCKABLE: &CStr = c"user.reprise.lockable";

const NO_MOUNT: &[u8] = b"-";

/// Where the scratch folder for what an archive holds goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Store {
    /// `$XDG_CACHE_HOME/reprise/archives`.
    Cache,
    /// `$XDG_RUNTIME_DIR/reprise-archives`, for an archive on the encrypted mount given
    /// ([`mount_key`]), when it is known.
    Memory(Option<Vec<u8>>),
}

impl Store {
    /// Where what the archive `file` holds may go. It asks `file`'s own mount, which may not
    /// answer.
    pub fn of(file: &Path) -> Store {
        let Some(cache) = cache_base() else {
            return Store::Cache;
        };
        let kept = std::fs::metadata(file)
            .is_ok_and(|meta| crate::thumbnails::may_keep(file, &meta, &cache));
        match kept {
            true => Store::Cache,
            false => Store::Memory(mount_key_of(file)),
        }
    }

    /// The folder its scratch folders are in.
    pub(super) fn base(&self) -> io::Result<PathBuf> {
        match self {
            Store::Cache => cache_base().ok_or_else(|| io::Error::other(tr!("archive-no-cache"))),
            Store::Memory(_) => {
                memory_base().ok_or_else(|| io::Error::other(tr!("archive-no-runtime")))
            }
        }
    }

    /// Notes on the fresh scratch folder `dir` that it is in memory. A folder that takes no note
    /// would be handled as one in the cache folder, so it fails then.
    pub(super) fn note(&self, dir: &Path) -> io::Result<()> {
        let Store::Memory(mount) = self else {
            return Ok(());
        };
        let mount = mount.as_deref().unwrap_or(NO_MOUNT);
        set_xattr(&cstring(dir)?, LOCKABLE, mount)
    }
}

fn cache_base() -> Option<PathBuf> {
    Some(reprisexdg::cache_home()?.join("reprise/archives"))
}

pub(super) fn memory_base() -> Option<PathBuf> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from)?;
    runtime
        .is_absolute()
        .then(|| runtime.join("reprise-archives"))
}

/// The folders scratch folders are in.
pub(super) fn bases() -> impl Iterator<Item = PathBuf> {
    cache_base().into_iter().chain(memory_base())
}

/// The scratch folder in the runtime folder that `path` lies in.
fn memory_folder(path: &Path) -> Option<PathBuf> {
    let base = memory_base()?;
    match path.strip_prefix(&base).ok()?.components().next()? {
        Component::Normal(name) => Some(base.join(name)),
        _ => None,
    }
}

/// Whether `path` is what came out of an archive on an encrypted drive.
pub(crate) fn off_locked_drive(path: &Path) -> bool {
    memory_folder(path).is_some()
}

/// Whether the scratch folder `dir` is one in memory.
pub(super) fn in_memory(dir: &Path) -> bool {
    noted(dir).is_some()
}

/// Whether the open `file` is in the runtime folder's scratch folders, so its write permissions may
/// be off only for [`super::seal`].
pub(crate) fn sealed_source(file: &File) -> bool {
    let at = std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()));
    let base = memory_base().and_then(|base| base.canonicalize().ok());
    at.is_ok_and(|at| base.is_some_and(|base| at.starts_with(base)))
}

fn noted(dir: &Path) -> Option<Vec<u8>> {
    let note = get_xattr(&cstring(dir).ok()?, LOCKABLE)?;
    Some(note.into_os_string().into_vec())
}

/// The mount `file` is on; for one out of another archive, the mount that archive is on.
fn mount_key_of(file: &Path) -> Option<Vec<u8>> {
    if let Some(dir) = memory_folder(file) {
        return noted(&dir).filter(|n| n != NO_MOUNT);
    }
    let on = crate::ops::mount_of(file, true)?;
    mount_key(&mounts()?, on.id)
}

pub(super) fn mounts() -> Option<Vec<u8>> {
    std::fs::read("/proc/self/mountinfo").ok()
}

/// The mount with id `id` in the mount table `info`: its id, which a later mount may get again,
/// its device's number and its folder.
fn mount_key(info: &[u8], id: u64) -> Option<Vec<u8>> {
    let (device, at) = mount_by_id(info, id)?;
    let mut key = format!("{id} {device} ").into_bytes();
    key.extend_from_slice(at.as_os_str().as_bytes());
    Some(key)
}

/// Whether the mount that the archive of the scratch folder `dir` was on is not in the mount table
/// `info` any more: its drive was locked or taken out.
pub(super) fn drive_went(dir: &Path, info: &[u8]) -> bool {
    let Some(note) = noted(dir).filter(|n| n != NO_MOUNT) else {
        return false;
    };
    let id = note.split(|&b| b == b' ').next();
    let id = id.and_then(|id| std::str::from_utf8(id).ok()?.parse().ok());
    id.is_some_and(|id| mount_key(info, id).as_ref() != Some(&note))
}

/// [`drive_went`] by the mount table as it is now.
pub(super) fn drive_is_gone(dir: &Path) -> bool {
    in_memory(dir) && mounts().is_some_and(|info| drive_went(dir, &info))
}

/// Whether `base` still holds a scratch folder whose drive went.
pub(super) fn left_behind(base: &Path) -> bool {
    let Some(info) = mounts() else {
        return false;
    };
    let mut held = std::fs::read_dir(base).into_iter().flatten().flatten();
    held.any(|e| drive_went(&e.path(), &info))
}

/// How long until [`at_each_unmount`] looks again at what a sweep left, in milliseconds: twice as
/// long each time, up to the second.
const AGAIN_MS: (libc::c_int, libc::c_int) = (60_000, 30 * 60_000);

/// Runs `sweep` now and at each change of the mount table, and again after [`AGAIN_MS`] while it
/// says it left something. Returns only when the table cannot be watched.
pub(super) fn at_each_unmount(mut sweep: impl FnMut() -> bool) -> io::Result<()> {
    // Opened before the first sweep, so no change after that is missed.
    let table = File::open("/proc/self/mountinfo")?;
    let mut again = AGAIN_MS.0;
    loop {
        let wait = if sweep() { again } else { -1 };
        let mut polled = libc::pollfd {
            fd: table.as_raw_fd(),
            events: libc::POLLPRI,
            revents: 0,
        };
        // SAFETY: `polled` is one writable pollfd whose descriptor `table` keeps open.
        match unsafe { libc::poll(&mut polled, 1, wait) } {
            0 => again = again.saturating_mul(2).min(AGAIN_MS.1),
            1.. => again = AGAIN_MS.0,
            _ => {
                let e = io::Error::last_os_error();
                if e.kind() != io::ErrorKind::Interrupted {
                    return Err(e);
                }
            }
        }
    }
}

/// How much may be written into the scratch folder `into`.
pub(super) fn limits(into: &Path) -> Limits {
    let most = Limits::of(into);
    match in_memory(into) {
        true => Limits {
            bytes: room(into).map_or(most.bytes / 2, |(room, _)| room),
            entries: most.entries / 2,
        },
        false => most,
    }
}

/// How many bytes the tmpfs that `dir` is on takes until half of it is full, whoever filled it, and
/// how many that half is; None on another file system.
pub(super) fn room(dir: &Path) -> Option<(u64, u64)> {
    #[cfg(test)]
    if let Some(room) = tests::small_tmpfs(dir) {
        return Some(room);
    }
    const TMPFS: u64 = 0x0102_1994;
    let on = super::open_dir(dir)?;
    crate::ops::at::fs_type(&on).filter(|&kind| kind == TMPFS)?;
    let (total, free) = crate::places::statvfs_totals(dir)?;
    Some((free.saturating_sub(total / 2), total / 2))
}

/// The bytes that may be written into the scratch folder `into`. In memory the oldest copies nobody
/// needs go first where `need` does not fit, but not `archive`, the one being read.
pub(crate) fn make_room(into: &Path, need: u64, archive: &Path) -> u64 {
    let left = || limits(into).bytes;
    if in_memory(into)
        && room(into).is_some_and(|(_, most)| need <= most)
        && let Some(base) = into.parent()
    {
        evict(base, archive, || left() >= need);
    }
    left()
}

/// Erases what [`super::wrote::settle`] may of the oldest folders in `base` until `enough`. The
/// program of one younger than [`super::ORPHAN_SECS`] may not have opened its copy yet: it stays.
fn evict(base: &Path, spared: &Path, enough: impl Fn() -> bool) {
    if enough() {
        return;
    }
    let old = |e: std::fs::DirEntry| {
        let made = e.metadata().ok().filter(|m| m.is_dir())?.modified().ok()?;
        let age = made.elapsed().ok()?.as_secs();
        (age > super::ORPHAN_SECS).then(|| (made, e.path()))
    };
    let folders = std::fs::read_dir(base).into_iter().flatten().flatten();
    let mut folders: Vec<_> = folders.filter_map(old).collect();
    folders.retain(|(_, dir)| !spared.starts_with(dir));
    folders.sort();
    for (_, dir) in folders {
        if enough() {
            return;
        }
        let lock = super::open_dir(&dir).and_then(|d| Locked::try_new(d, libc::LOCK_EX).ok());
        if lock.is_some() && !super::wrote::unfinished(&dir) {
            let now = std::time::Instant::now();
            super::wrote::settle(&dir, std::time::SystemTime::UNIX_EPOCH, now);
        }
    }
}

/// Why `size` bytes do not go into the scratch folder `into`, which takes `most`.
pub(super) fn no_room(into: &Path, size: u64, most: u64) -> String {
    let size = crate::props::short_size(size);
    match in_memory(into) {
        true => tr!(
            "archive-no-room-in-memory",
            size = size,
            most = crate::props::short_size_floor(most)
        ),
        false => tr!("archive-no-room", size = size),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::{Scratch, make_scratch, rewriting, seal, sweep_scratch, wrote};
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    const DAY: u64 = 24 * 3600;

    /// The store of an archive on a drive that is there: the one `at` is on.
    fn there(at: &Path) -> Store {
        let on = crate::ops::mount_of(at, true).unwrap();
        Store::Memory(Some(mount_key(&mounts().unwrap(), on.id).unwrap()))
    }

    /// The store of an archive on a drive that went.
    fn went() -> Store {
        Store::Memory(Some(b"1 0 /run/media/u/VAULT".to_vec()))
    }

    /// A sealed scratch folder of `store` in `base` with the read-only copy `a.txt`.
    fn opened(base: &Path, store: &Store) -> PathBuf {
        super::super::make_base(base).unwrap();
        let dir = make_scratch(base, "XXXXXX", store).unwrap();
        fs::write(dir.join("a.txt"), "copy").unwrap();
        fs::set_permissions(dir.join("a.txt"), fs::Permissions::from_mode(0o400)).unwrap();
        // The copy took two minutes.
        let begun = std::time::SystemTime::now() - std::time::Duration::from_secs(120);
        File::open(&dir).unwrap().set_modified(begun).unwrap();
        wrote::finish(&dir).unwrap();
        seal(&dir);
        dir
    }

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o7777
    }

    thread_local! {
        /// The scratch base that stands for a tmpfs, and the bytes half of that is.
        static TMPFS: std::cell::RefCell<Option<(PathBuf, u64)>> =
            const { std::cell::RefCell::new(None) };
    }

    /// [`room`] of the folder `dir` in [`TMPFS`]'s base.
    pub(super) fn small_tmpfs(dir: &Path) -> Option<(u64, u64)> {
        fn size(dir: &Path) -> u64 {
            let held = fs::read_dir(dir).unwrap().flatten();
            let each = held.map(|e| match e.metadata().unwrap() {
                m if m.is_dir() => size(&e.path()),
                m => m.len(),
            });
            each.sum()
        }
        TMPFS.with_borrow(|on| {
            let (base, half) = on.as_ref().filter(|(base, _)| dir.starts_with(base))?;
            let copies = fs::read_dir(base).unwrap().flatten().map(|e| e.path());
            let used: u64 = copies.filter(|p| p.is_dir()).map(|p| size(&p)).sum();
            Some((half.saturating_sub(used), *half))
        })
    }

    #[test]
    fn a_drive_went_when_its_mount_is_not_the_one_in_the_table() {
        const INFO: &[u8] = b"\
22 1 8:1 / / rw - ext4 /dev/sda1 rw\n\
24 22 0:51 / /run/media/u/MY\\040VAULT rw - btrfs /dev/mapper/luks-1 rw\n";
        let t = tempfile::tempdir().unwrap();
        let key = mount_key(INFO, 24).unwrap();
        Store::Memory(Some(key)).note(t.path()).unwrap();
        assert!(in_memory(t.path()));
        assert!(!drive_went(t.path(), INFO));
        let table = |info: &[u8]| drive_went(t.path(), info);
        assert!(table(b"22 1 8:1 / / rw - ext4 /dev/sda1 rw\n"), "unmounted");
        assert!(
            table(b"24 22 0:52 / /run/media/u/STICK rw - vfat /dev/sdb1 rw\n"),
            "its id is another mount's"
        );
        Store::Memory(None).note(t.path()).unwrap();
        assert!(in_memory(t.path()) && !table(b""), "a mount not known");
    }

    #[test]
    fn a_program_cannot_save_over_or_beside_a_copy_in_memory() {
        if !crate::testfs::modes_bind() {
            return;
        }
        let t = tempfile::tempdir().unwrap();
        let dir = opened(&t.path().join("archives"), &there(t.path()));
        let copy = dir.join("a.txt");
        let denied = |r: io::Result<()>| r.unwrap_err().kind() == io::ErrorKind::PermissionDenied;
        assert!(denied(fs::write(&copy, "mine")), "over it");
        assert!(denied(fs::write(dir.join("b.txt"), "mine")), "beside it");
        let mine = t.path().join("mine");
        fs::write(&mine, "mine").unwrap();
        assert!(denied(fs::rename(&mine, &copy)), "a file moved over it");
        assert_eq!(fs::read_to_string(&copy).unwrap(), "copy");
    }

    #[test]
    fn a_copy_goes_with_its_drive_unless_a_program_has_it_open_or_changed_it() {
        let t = tempfile::tempdir().unwrap();
        let _bin = crate::trash::TempBin::at(t.path());
        let base = t.path().join("archives");
        let stays = opened(&base, &there(t.path()));
        let goes = opened(&base, &went());
        let reads = opened(&base, &went());
        let changed = opened(&base, &went());
        let open = fs::File::open(reads.join("a.txt")).unwrap();
        let copy = changed.join("a.txt");
        fs::set_permissions(&copy, fs::Permissions::from_mode(0o600)).unwrap();
        fs::write(&copy, "mine").unwrap();
        sweep_scratch(&base, DAY).unwrap();
        assert!(stays.join("a.txt").exists(), "its drive is there");
        assert!(!goes.exists());
        assert!(reads.join("a.txt").exists(), "it is open");
        assert_eq!(mode(&reads) & 0o222, 0, "closed to saves again");
        assert_eq!(fs::read_to_string(&copy).unwrap(), "mine");
        drop(open);
        let two_days_on = std::time::SystemTime::now() + std::time::Duration::from_secs(2 * DAY);
        super::super::sweep_at(&base, DAY, two_days_on).unwrap();
        assert!(!reads.exists(), "it goes once it is closed");
        assert_eq!(fs::read_to_string(&copy).unwrap(), "mine", "not binned");
    }

    #[test]
    fn copies_handed_over_take_no_saves_and_go_with_the_last_hold_once_their_drive_went() {
        let t = tempfile::tempdir().unwrap();
        let _bin = crate::trash::TempBin::at(t.path());
        let base = t.path().join("archives");
        for (store, stays) in [(there(t.path()), true), (went(), false)] {
            let held = Scratch::new_in(&base, &store).unwrap();
            let dir = held.path().to_path_buf();
            let copy = dir.join("docs/a.txt");
            fs::create_dir(dir.join("docs")).unwrap();
            fs::write(&copy, "copy").unwrap();
            wrote::finish(&dir).unwrap();
            seal(&dir);
            let paste = Scratch::hold_in(&base, &copy).unwrap();
            held.hand_over();
            for path in [&copy, &dir.join("docs"), &dir] {
                assert_eq!(mode(path) & 0o222, 0, "{}", path.display());
            }
            drop(paste);
            crate::archive::wait_erased(std::time::Duration::from_secs(10));
            assert_eq!(copy.exists(), stays);
        }
    }

    #[test]
    fn a_copy_takes_no_save_while_a_sweep_waits_to_erase_it() {
        if !crate::testfs::modes_bind() {
            return;
        }
        let t = tempfile::tempdir().unwrap();
        let _bin = crate::trash::TempBin::at(t.path());
        let base = t.path().join("archives");
        let dir = opened(&base, &went());
        wrote::while_leased(
            |_, copy| {
                let saved = copy.ancestors().nth(3).unwrap().join("saved");
                fs::write(&saved, "mine").unwrap();
                let e = fs::rename(saved, copy).unwrap_err();
                assert_eq!(e.kind(), io::ErrorKind::PermissionDenied);
            },
            || sweep_scratch(&base, DAY).unwrap(),
        );
        assert!(!dir.exists());
    }

    #[test]
    fn a_new_copy_in_memory_takes_the_place_of_the_oldest_ones_nobody_needs() {
        const HALF: u64 = 12;
        let t = tempfile::tempdir().unwrap();
        let _bin = crate::trash::TempBin::at(t.path());
        let base = t.path().join("archives");
        // Each holds four bytes.
        let [older, old, open, held, young, read] =
            [(); 6].map(|()| opened(&base, &there(t.path())));
        let age = |dir: &Path, mins: u64| {
            let then = std::time::SystemTime::now() - std::time::Duration::from_secs(mins * 60);
            File::open(dir).unwrap().set_modified(then).unwrap();
        };
        for (dir, mins) in [
            (&older, 50),
            (&old, 40),
            (&open, 60),
            (&held, 60),
            (&read, 70),
        ] {
            age(dir, mins);
        }
        let _reads = File::open(open.join("a.txt")).unwrap();
        let _held = Locked::try_new(File::open(&held).unwrap(), libc::LOCK_SH).unwrap();
        let there_now = || [&older, &old, &open, &held, &young, &read].map(|d| d.exists());
        let into = make_scratch(&base, "XXXXXX", &there(t.path())).unwrap();
        TMPFS.set(Some((base.clone(), HALF)));
        let make_room = |need| super::make_room(&into, need, &read.join("a.txt"));
        assert_eq!(make_room(HALF + 1), 0);
        assert_eq!(there_now(), [true; 6], "nothing goes for what never fits");
        TMPFS.set(Some((base.clone(), 6 * 4)));
        assert_eq!(make_room(4), 4);
        assert_eq!(there_now(), [false, true, true, true, true, true]);
        assert_eq!(make_room(4), 4, "it has room already");
        assert_eq!(there_now(), [false, true, true, true, true, true]);
        assert_eq!(make_room(20), 8);
        assert_eq!(there_now(), [false, false, true, true, true, true]);
        TMPFS.set(None);
    }

    #[test]
    fn a_copy_stops_once_another_took_the_room_it_was_given() {
        let t = tempfile::tempdir().unwrap();
        let base = t.path().join("archives");
        fs::write(t.path().join("a.txt"), "copy").unwrap();
        let made = std::process::Command::new("bsdtar")
            .current_dir(t.path())
            .args(["-a", "-cf", "t.zip", "a.txt"])
            .status();
        assert!(made.unwrap().success());
        let zip = t.path().join("t.zip");
        let entries = crate::archive::list(&zip, &Default::default()).unwrap();
        super::super::make_base(&base).unwrap();
        let into = make_scratch(&base, "XXXXXX", &there(t.path())).unwrap();
        let to = into.join("a.txt");
        let copy = |half| {
            TMPFS.set(Some((base.clone(), half)));
            let files = [(&entries[0], to.clone())];
            let m = Default::default();
            crate::archive::write_entries((&zip, None), &into, &files, |_| 0o600, &m, |_| {})
        };
        let why = copy(3).unwrap_err();
        assert!(
            why.contains("held in memory") && why.contains("Copy To Folder"),
            "{why}"
        );
        assert!(!to.exists());
        copy(4).unwrap();
        TMPFS.set(None);
    }

    #[test]
    fn a_copy_goes_as_its_drive_is_unmounted_with_no_window_open() {
        const CHILD: &str = "REPRISE_TEST_UNMOUNT";
        if std::env::var_os(CHILD).is_none() {
            let name =
                "archive::store::tests::a_copy_goes_as_its_drive_is_unmounted_with_no_window_open";
            return crate::testfs::in_own_namespace(name, CHILD);
        }
        let t = tempfile::tempdir().unwrap();
        let _bin = crate::trash::TempBin::at(t.path());
        let (base, drive) = (t.path().join("archives"), t.path().join("drive"));
        fs::create_dir(&drive).unwrap();
        let run = |args: &[&str]| {
            let mut run = std::process::Command::new(args[0]);
            let done = run.args(&args[1..]).arg(&drive).status();
            assert!(done.unwrap().success(), "{args:?}");
        };
        run(&["mount", "-t", "tmpfs", "none"]);
        let dir = opened(&base, &there(&drive));
        let (swept, sweeps) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            at_each_unmount(|| {
                sweep_scratch(&base, DAY).unwrap();
                swept.send(()).unwrap();
                left_behind(&base)
            })
        });
        let wait = std::time::Duration::from_secs(10);
        sweeps.recv_timeout(wait).unwrap();
        assert!(dir.join("a.txt").exists(), "its drive is there");
        run(&["umount"]);
        while dir.exists() {
            sweeps.recv_timeout(wait).expect("a sweep at the unmount");
        }
    }

    #[test]
    fn a_copy_written_again_after_a_save_into_its_zip_still_goes_with_its_drive() {
        let t = tempfile::tempdir().unwrap();
        let _bin = crate::trash::TempBin::at(t.path());
        let base = t.path().join("archives");
        let dir = opened(&base, &went());
        let copy = dir.join("a.txt");
        rewriting(&copy, || {
            fs::write(dir.join("new"), "saved")?;
            fs::rename(dir.join("new"), &copy)
        })
        .unwrap();
        assert_eq!(fs::read_to_string(&copy).unwrap(), "saved");
        assert_eq!(mode(&dir), 0o500);
        sweep_scratch(&base, DAY).unwrap();
        assert!(!dir.exists());
    }
}
