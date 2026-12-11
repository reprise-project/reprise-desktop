//! The hidden name a copy is built under, `.reprise-<pid>-<start>.part`, and the sweep of parts
//! whose program is gone.
//!
//! A part is recorded in [`records`] from before it is made until it lands or goes: a file named
//! `<machine>-<pid>-<start>-<hash of its folder's device and inode and its name>` that holds its
//! device and inode from the moment the top entry exists, before it is filled. A sweep removes
//! only a part recorded on this machine, as the entry it is now, so an entry merely named like a
//! part, one renamed into a part's name, and a part another machine sharing the folder is building
//! all stay. A record still empty names no entry: its part, if any, stays and the record goes.

use crate::undo::FileId;
use std::cell::Cell;
use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::io::{Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

const PREFIX: &str = ".reprise-";
const SUFFIX: &str = ".part";

/// The folder of part records: `$XDG_STATE_HOME/reprise/parts`.
fn records() -> Option<PathBuf> {
    #[cfg(test)]
    {
        static DIR: OnceLock<PathBuf> = OnceLock::new();
        Some(DIR.get_or_init(test_records).clone())
    }
    #[cfg(not(test))]
    {
        Some(reprisexdg::state_home()?.join("reprise/parts"))
    }
}

/// Tests: the records folder in the temp dir, which must be this user's alone.
#[cfg(test)]
fn test_records() -> PathBuf {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    // SAFETY: geteuid has no preconditions.
    let uid = unsafe { libc::geteuid() };
    let dir = std::env::temp_dir().join(format!("reprise-test-parts-{uid}"));
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)
        .unwrap();
    let m = std::fs::symlink_metadata(&dir).unwrap();
    assert!(
        m.is_dir() && m.uid() == uid && m.permissions().mode() & 0o077 == 0,
        "{} is a folder only this user can reach",
        dir.display()
    );
    dir
}

/// This machine's id, else its host name.
fn machine() -> Option<&'static str> {
    static ID: OnceLock<Option<String>> = OnceLock::new();
    ID.get_or_init(|| {
        ["/etc/machine-id", "/proc/sys/kernel/hostname"]
            .iter()
            .find_map(|f| {
                let read = std::fs::read_to_string(f).ok()?;
                let id: String = (read.chars())
                    .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
                    .collect();
                (!id.is_empty()).then_some(id)
            })
    })
    .as_deref()
}

/// The record of the part at `path` that `(pid, start)` makes on this machine, keyed by its folder's
/// device and inode, so any spelling of the folder finds it.
fn record_of(pid: u32, start: u64, path: &Path) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty());
    let folder = std::fs::metadata(dir.unwrap_or(Path::new("."))).ok()?;
    let key = format!("{} {}/", folder.dev(), folder.ino());
    let bytes = key.as_bytes().iter().chain(path.file_name()?.as_bytes());
    // FNV-1a, which a later build hashes the same.
    let hash = bytes.fold(0xcbf2_9ce4_8422_2325_u64, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    Some(records()?.join(format!("{}-{pid}-{start}-{hash:016x}", machine()?)))
}

/// What a record holds.
#[derive(Debug, PartialEq, Eq)]
enum Recorded {
    /// The part's top entry was not made yet.
    Making,
    Made(FileId),
}

/// The record at `record`, None when there is none or it cannot be read.
fn read_record(record: &Path) -> Option<Recorded> {
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(record)
        .ok()?;
    let mut text = String::new();
    file.take(64).read_to_string(&mut text).ok()?;
    if text.is_empty() {
        return Some(Recorded::Making);
    }
    let (dev, ino) = text.trim_end().split_once(' ')?;
    Some(Recorded::Made((dev.parse().ok()?, ino.parse().ok()?)))
}

/// A part this process makes, recorded until it is dropped.
pub(crate) struct Part {
    path: PathBuf,
    id: Cell<Option<FileId>>,
    record: Option<PathBuf>,
}

impl Part {
    /// Record `path`, under an [`own`] name, as a part this process is about to make.
    pub(super) fn making(path: PathBuf) -> Part {
        let record = own_start()
            .and_then(|start| record_of(std::process::id(), start, &path))
            .filter(|r| match new_record(r) {
                Ok(()) => true,
                Err(e) => {
                    log::warn!("reprisefs: cannot record {}: {e}", r.display());
                    false
                }
            });
        Part {
            path,
            id: Cell::new(None),
            record,
        }
    }

    /// The part's top entry now exists, made by this process: its record names that entry. Later
    /// calls keep the first entry.
    pub(super) fn made(&self) {
        if let Ok(m) = std::fs::symlink_metadata(&self.path) {
            self.made_as((m.dev(), m.ino()));
        }
    }

    /// [`Part::made`] with the top entry's device and inode read from the entry held open.
    pub(super) fn made_as(&self, (dev, ino): FileId) {
        if self.id.get().is_some() {
            return;
        }
        self.id.set(Some((dev, ino)));
        if let Some(r) = &self.record {
            let wrote = std::fs::OpenOptions::new()
                .write(true)
                .custom_flags(libc::O_NOFOLLOW)
                .open(r)
                .and_then(|mut f| f.write_all(format!("{dev} {ino}\n").as_bytes()));
            if let Err(e) = wrote {
                log::warn!("reprisefs: cannot record {}: {e}", r.display());
            }
        }
    }

    /// The device and inode the part had when made.
    pub(super) fn id(&self) -> Option<FileId> {
        self.id.get()
    }

    /// Give up the part after a failure and its cleanup: the record stays past this process while
    /// the entry it names is still there, so a later sweep removes it.
    pub(super) fn give_up(mut self) {
        let meta = std::fs::symlink_metadata(&self.path).ok();
        if self.id().is_some() && meta.map(|m| (m.dev(), m.ino())) == self.id() {
            self.record = None;
        }
    }
}

/// Where a copy makes its top entry: a plain path, or a [`Part`] whose record names the entry once
/// it exists.
pub(crate) trait Dest {
    fn path(&self) -> &Path;
    /// The top entry now exists, as the device and inode `id` read from it held open.
    fn made_as(&self, _id: FileId) {}
}

impl Dest for Path {
    fn path(&self) -> &Path {
        self
    }
}

impl Dest for PathBuf {
    fn path(&self) -> &Path {
        self
    }
}

impl Dest for Part {
    fn path(&self) -> &Path {
        &self.path
    }
    fn made_as(&self, id: FileId) {
        Part::made_as(self, id);
    }
}

impl std::ops::Deref for Part {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.path
    }
}

impl AsRef<Path> for Part {
    fn as_ref(&self) -> &Path {
        &self.path
    }
}

impl Drop for Part {
    fn drop(&mut self) {
        if let Some(r) = &self.record {
            let _ = std::fs::remove_file(r);
        }
    }
}

/// Make the empty record `record`. One already there is another part's, never taken over.
fn new_record(record: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    if let Some(dir) = record.parent() {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
    }
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(record)
        .map(drop)
}

/// The start time of `pid` in clock ticks since boot (`/proc/<pid>/stat` field 22), which tells a
/// reused pid from the one that made a part. `Err` when the process is gone or cannot be read.
fn start_of(pid: &str) -> std::io::Result<Option<u64>> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat"))?;
    // The command name may hold spaces and parentheses: fields count from its last `)`.
    let after = stat.rsplit_once(')').map_or("", |(_, rest)| rest);
    Ok(after
        .split_whitespace()
        .nth(19)
        .and_then(|s| s.parse().ok()))
}

/// This process's start time, None when `/proc` cannot tell it.
fn own_start() -> Option<u64> {
    static START: OnceLock<Option<u64>> = OnceLock::new();
    *START.get_or_init(|| start_of("self").ok().flatten())
}

/// The part name for this process. Without a start time it names no owner, and no sweep runs.
pub(super) fn own() -> OsString {
    match own_start() {
        Some(start) => format!("{PREFIX}{}-{start}{SUFFIX}", std::process::id()).into(),
        None => ".reprise.part".into(),
    }
}

/// The pid and start time a part name (numbered too: `.reprise-1-2 (3).part`) holds.
fn owner(name: &OsStr) -> Option<(u32, u64)> {
    let stem = name.to_str()?.strip_prefix(PREFIX)?.strip_suffix(SUFFIX)?;
    let stem = stem.split_once(" (").map_or(stem, |(s, _)| s);
    let (pid, start) = stem.split_once('-')?;
    Some((pid.parse().ok()?, start.parse().ok()?))
}

/// Whether the program that made a part may still be building it. A process `/proc` will not
/// show for another reason than being gone counts as alive.
fn alive(pid: u32, start: u64) -> bool {
    match start_of(&pid.to_string()) {
        Ok(now) => now.is_none_or(|now| now == start),
        Err(e) => e.kind() != std::io::ErrorKind::NotFound,
    }
}

/// Remove the parts in `dir` that a killed program left, once per folder per process. Only this
/// user's recorded parts go, through [`super::remove_built`]; records are not synced, so a power
/// loss can leave a part that stays.
pub(super) fn sweep(dir: &Path) {
    static SWEPT: Mutex<Option<HashSet<PathBuf>>> = Mutex::new(None);
    if own_start().is_none() {
        return;
    }
    // Resolved: a merge spells a folder through its descriptor, whose number another folder
    // takes later. One that will not resolve is swept without a record.
    let folder = match dir.starts_with("/proc/self/fd") {
        true => std::fs::canonicalize(dir).ok(),
        false => Some(dir.to_path_buf()),
    };
    if let Some(folder) = folder {
        let first = SWEPT
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get_or_insert_default()
            .insert(folder);
        if !first {
            return;
        }
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    // SAFETY: geteuid has no preconditions.
    let uid = unsafe { libc::geteuid() };
    for entry in entries.flatten() {
        let Some((pid, start)) = owner(&entry.file_name()) else {
            continue;
        };
        let path = entry.path();
        if alive(pid, start) {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        let id = (meta.dev(), meta.ino());
        let Some(record) = record_of(pid, start, &path) else {
            continue;
        };
        let ours = match read_record(&record) {
            Some(Recorded::Made(made)) => made == id,
            Some(Recorded::Making) => {
                let _ = std::fs::remove_file(&record);
                false
            }
            None => false,
        };
        if !ours || meta.uid() != uid {
            continue;
        }
        log::info!(
            "reprisefs: removing {}, left by a copy that never finished",
            path.display()
        );
        match super::remove_built(&path, Some(id)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                log::warn!("reprisefs: cannot remove {}: {e}", path.display());
            }
            _ => {
                let _ = std::fs::remove_file(&record);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_part_name_tells_its_owner_numbered_or_not() {
        assert_eq!(owner(OsStr::new(".reprise-12-345.part")), Some((12, 345)));
        assert_eq!(
            owner(OsStr::new(".reprise-12-345 (2).part")),
            Some((12, 345))
        );
        assert_eq!(owner(OsStr::new(".reprise.part")), None);
        assert_eq!(owner(OsStr::new(".reprise-12.part")), None);
    }

    /// A pid no process holds.
    fn gone_pid() -> u32 {
        let mut done = std::process::Command::new("true").spawn().unwrap();
        let gone = done.id();
        done.wait().unwrap();
        gone
    }

    /// A folder part of `pid` and `start` in `dir`, holding `sub/keep.txt`.
    fn part_in(dir: &Path, pid: u32, start: u64) -> PathBuf {
        let part = dir.join(format!("{PREFIX}{pid}-{start}{SUFFIX}"));
        std::fs::create_dir_all(part.join("sub")).unwrap();
        std::fs::write(part.join("sub/keep.txt"), "half").unwrap();
        part
    }

    fn id_of(path: &Path) -> FileId {
        let m = std::fs::symlink_metadata(path).unwrap();
        (m.dev(), m.ino())
    }

    /// The record of `part` its owner on this machine would have made.
    fn record_path(part: &Path) -> PathBuf {
        let (pid, start) = owner(part.file_name().unwrap()).unwrap();
        record_of(pid, start, part).unwrap()
    }

    /// Record `part`, made whole.
    fn record(part: &Path) {
        let (dev, ino) = id_of(part);
        new_record(&record_path(part)).unwrap();
        std::fs::write(record_path(part), format!("{dev} {ino}\n")).unwrap();
    }
    /// Copy a folder into `usb`, which sweeps it.
    fn copy_into(t: &Path, usb: &Path) {
        let src = t.join("Photos");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("a.jpg"), "a").unwrap();
        let landed = crate::ops::put_in(
            &src,
            "Photos",
            false,
            usb,
            crate::ops::DropOp::Copy,
            &[],
            &|_| None,
        );
        assert_eq!(landed.unwrap(), "Photos");
        assert_eq!(
            std::fs::read_to_string(usb.join("Photos/a.jpg")).unwrap(),
            "a"
        );
    }

    #[test]
    fn a_folder_copy_removes_recorded_parts_left_by_a_gone_program_and_keeps_live_ones() {
        use std::fs;
        let t = tempfile::tempdir().unwrap();
        let usb = t.path().join("usb");
        fs::create_dir(&usb).unwrap();
        let mut live = std::process::Command::new("sleep")
            .arg("60")
            .spawn()
            .unwrap();
        let live_start = start_of(&live.id().to_string()).unwrap().unwrap();
        let gone = gone_pid();
        let dead = part_in(&usb, gone, 1);
        let reused = usb.join(format!(
            "{PREFIX}{}-{}{SUFFIX}",
            std::process::id(),
            own_start().unwrap() + 1
        ));
        fs::write(&reused, "half").unwrap();
        let running = part_in(&usb, live.id(), live_start);
        for part in [&dead, &reused, &running] {
            record(part);
        }
        let unmade = part_in(&usb, gone, 2);
        new_record(&record_path(&unmade)).unwrap();
        let records = [&dead, &unmade].map(|p| record_path(p));
        fs::write(usb.join(".reprise.part"), "no owner").unwrap();

        copy_into(t.path(), &usb);
        live.kill().unwrap();
        live.wait().unwrap();
        assert!(!dead.exists(), "a dead pid's part is removed");
        assert!(
            unmade.join("sub/keep.txt").exists(),
            "an entry under a name whose record names no entry stays"
        );
        assert!(
            !records.iter().any(|r| r.exists()),
            "the records of a dead pid go"
        );
        assert!(!reused.exists(), "a reused pid's part is removed");
        assert!(running.exists(), "a live program's part is kept");
        assert!(
            usb.join(".reprise.part").exists(),
            "a part with no owner is kept"
        );
        assert!(
            !record_path(&usb.join(own())).exists(),
            "the copy's own part is no longer recorded"
        );
        fs::remove_file(record_path(&running)).unwrap();
    }

    #[test]
    fn the_sweep_keeps_a_part_not_recorded_on_this_machine_as_it_is_now() {
        use std::fs;
        let t = tempfile::tempdir().unwrap();
        let usb = t.path().join("usb");
        fs::create_dir(&usb).unwrap();
        let gone = gone_pid();
        let unrecorded = part_in(&usb, gone, 1);
        let elsewhere = part_in(&usb, gone, 2);
        let here = record_path(&elsewhere);
        let name = here.file_name().unwrap().to_str().unwrap();
        let there = here.with_file_name(name.replacen(machine().unwrap(), "elsewhere", 1));
        new_record(&there).unwrap();
        let replaced = part_in(&usb, gone, 3);
        record(&replaced);
        fs::rename(&replaced, t.path().join("was")).unwrap();
        part_in(&usb, gone, 3);

        copy_into(t.path(), &usb);
        assert!(
            unrecorded.join("sub/keep.txt").exists(),
            "an unrecorded part stays"
        );
        assert!(
            elsewhere.join("sub/keep.txt").exists(),
            "a part another machine recorded stays"
        );
        assert!(
            replaced.join("sub/keep.txt").exists(),
            "a folder renamed into a recorded part's name stays"
        );
        for r in [there, record_path(&replaced)] {
            fs::remove_file(r).unwrap();
        }
    }

    #[test]
    fn the_part_sweep_does_not_follow_a_folder_swapped_for_a_link() {
        use std::fs;
        let t = tempfile::tempdir().unwrap();
        let outside = t.path().join("outside");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("keep.txt"), "mine").unwrap();
        let usb = t.path().join("usb");
        fs::create_dir(&usb).unwrap();
        let dead = part_in(&usb, gone_pid(), 1);
        record(&dead);
        let (sub, moved) = (dead.join("sub"), usb.join("moved"));
        let swapped = std::rc::Rc::new(Cell::new(false));
        let (to, mv, sw) = (outside.clone(), moved.clone(), swapped.clone());
        super::super::erase::LISTED.set(Some(Box::new(move |name| {
            if name == "sub" {
                fs::rename(&sub, &mv).unwrap();
                std::os::unix::fs::symlink(&to, &sub).unwrap();
                sw.set(true);
            }
        })));
        copy_into(t.path(), &usb);
        super::super::erase::LISTED.set(None);
        let _ = fs::remove_file(record_path(&dead));
        assert!(swapped.get(), "the sweep walks the part by descriptor");
        assert_eq!(
            fs::read_to_string(outside.join("keep.txt")).unwrap(),
            "mine",
            "the file the link leads to stays"
        );
        assert!(
            moved.is_dir() && !moved.join("keep.txt").exists(),
            "the walk empties the folder it opened, wherever it went"
        );
    }

    #[test]
    fn a_part_is_recorded_as_soon_as_its_top_entry_exists() {
        use std::fs;
        let t = tempfile::tempdir().unwrap();
        let part = Part::making(t.path().join(own()));
        let record = part.record.clone().unwrap();
        let recorded = std::cell::RefCell::new(None);
        let src = t.path().join("a.txt");
        fs::write(&src, "a").unwrap();
        crate::ops::copy_read(&src, crate::ops::Top::Follow, &Recording(&part, &recorded)).unwrap();
        assert_eq!(
            *recorded.borrow(),
            Some(Recorded::Made(id_of(&part))),
            "the record names the file before its data is copied"
        );
        drop(part);
        assert!(!record.exists(), "a dropped part's record goes");
    }

    /// A [`Part`] that reads its record back once the top entry is made.
    struct Recording<'a>(&'a Part, &'a std::cell::RefCell<Option<Recorded>>);

    impl Dest for Recording<'_> {
        fn path(&self) -> &Path {
            self.0
        }
        fn made_as(&self, id: FileId) {
            self.0.made_as(id);
            *self.1.borrow_mut() = read_record(self.0.record.as_ref().unwrap());
        }
    }

    #[test]
    fn a_part_has_one_record_however_its_folder_is_spelled() {
        let t = tempfile::tempdir().unwrap();
        let real = t.path().join("Desktop");
        std::fs::create_dir(&real).unwrap();
        std::os::unix::fs::symlink(&real, t.path().join("link")).unwrap();
        let name = ".reprise-1-2.part";
        let spellings = [
            real.join(name),
            t.path().join("link").join(name),
            real.join("../Desktop").join(name),
        ];
        let records = spellings.map(|p| record_of(1, 2, &p).unwrap());
        assert!(records.iter().all(|r| *r == records[0]), "{records:?}");
    }

    #[test]
    fn a_failed_part_keeps_its_record_only_while_its_entry_stays() {
        use std::fs;
        let t = tempfile::tempdir().unwrap();
        let part_in = |dir: &str| {
            fs::create_dir(t.path().join(dir)).unwrap();
            Part::making(t.path().join(dir).join(own()))
        };
        let stays = part_in("stays");
        fs::create_dir(&*stays).unwrap();
        stays.made();
        let kept = stays.record.clone().unwrap();
        stays.give_up();
        assert!(kept.exists(), "the record of a part still there stays");
        fs::remove_file(&kept).unwrap();

        let gone = part_in("gone");
        fs::create_dir(&*gone).unwrap();
        gone.made();
        fs::remove_dir(&*gone).unwrap();
        let dropped = gone.record.clone().unwrap();
        gone.give_up();
        assert!(!dropped.exists(), "the record of a part already gone goes");

        let unmade = part_in("unmade");
        let dropped = unmade.record.clone().unwrap();
        unmade.give_up();
        assert!(!dropped.exists(), "the record of a part never made goes");
    }

    #[test]
    fn the_sweep_removes_folders_of_a_part_its_owner_cannot_enter_or_write() {
        use std::fs;
        use std::os::unix::fs::PermissionsExt;
        // SAFETY: geteuid has no preconditions.
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        let t = tempfile::tempdir().unwrap();
        let usb = t.path().join("usb");
        fs::create_dir(&usb).unwrap();
        let dead = part_in(&usb, gone_pid(), 1);
        fs::create_dir(dead.join("sub/closed")).unwrap();
        fs::write(dead.join("sub/closed/b.txt"), "half").unwrap();
        fs::set_permissions(dead.join("sub/closed"), fs::Permissions::from_mode(0o000)).unwrap();
        fs::set_permissions(dead.join("sub"), fs::Permissions::from_mode(0o500)).unwrap();
        record(&dead);

        copy_into(t.path(), &usb);
        assert!(
            fs::symlink_metadata(&dead).is_err(),
            "the whole part is removed"
        );
    }
}
