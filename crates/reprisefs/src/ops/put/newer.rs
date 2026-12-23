//! A copy of a folder brought up to date ([`copy_newer`]): a walk over both folders held open, as a
//! merge's, that copies what is missing or older there and leaves the rest. Each file goes as in any
//! put, into a part beside its name that then takes the name.

use super::{
    Folder, MAX_DEPTH, Over, PutError, Replace, Swap, fs_type, id_of, land_part, links, merges,
    replace_file, settled, taken_at, too_deep,
};
use crate::ops::at::{c_name, mkdir_at, open_at, open_resolved, stat_at, stat_fd};
use crate::ops::copy::{Ident, Top, copy_read, of_entry, open_entry, own_made};
use crate::ops::{entries_at, fileio, foreign, parts, unfit};
use crate::undo::FileId;
use reprisekit::{ioerr, tr};
use std::cell::Cell;
use std::collections::HashSet;
use std::ffi::{CStr, CString, OsStr, OsString};
use std::fs::{File, Metadata, Permissions};
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::SystemTime;

/// What [`copy_newer`] did not copy as it is.
#[derive(Debug, PartialEq, Eq)]
pub enum CopyNote {
    /// It could not be copied, for this reason.
    Failed(String),
    /// The one there is newer, and stays.
    Newer,
    /// A link, for a drive that holds none.
    Link,
    /// A socket or a device, which holds nothing to copy.
    Special,
    /// It was gone before it was copied.
    Gone,
    /// Another program changed the one there meanwhile: both are there, one under this name.
    Beside(OsString),
}

/// Copies what the folder `from` holds into the folder `name` in `into` (`shown` its path), made when
/// it is not there: what is missing, and what is older there. Nothing there is deleted. No link there
/// is followed and no other drive mounted there entered, so all of it lands below `into`, on its
/// drive. `tell` gets each entry of `from` that was not copied as it is, by its path, as the walk
/// meets it. Returns how many files and links were copied, and whether the drive took them all.
pub fn copy_newer(
    from: &Path,
    (into, shown): (&File, &Path),
    name: &OsStr,
    tell: &mut dyn FnMut(&Path, CopyNote),
) -> (u64, io::Result<()>) {
    let into = Folder {
        fd: into.as_fd(),
        shown,
    };
    let mut walk = Walk {
        into: None,
        gadget: fileio::gadget_umask(from),
        stop: AtomicBool::new(false),
        copied: 0,
        tell,
    };
    let done = (|| {
        let flags = libc::O_RDONLY | libc::O_DIRECTORY;
        let src = File::from(crate::ops::open_source(from, flags)?);
        let st = stat_fd(into.fd)?;
        walk.into = Some((st.st_dev, st.st_ino));
        walk.folder((&src, from), into, &c_name(name)?, 0)
            .map_err(|e| foreign::shut(unfit::met(e, name, shown), shown))?;
        // SAFETY: the descriptor is open.
        match unsafe { libc::syncfs(into.fd.as_raw_fd()) } {
            0 => Ok(()),
            _ => Err(io::Error::last_os_error()),
        }
    })();
    (walk.copied, done)
}

/// What one run shares.
struct Walk<'a> {
    /// The folder the copy goes into, which is never copied itself.
    into: Option<FileId>,
    gadget: Option<u32>,
    stop: AtomicBool,
    copied: u64,
    tell: &'a mut dyn FnMut(&Path, CopyNote),
}

/// The mode of a folder until all of it is there: private, and by the sticky bit the next run tells
/// one that a stop left from one a person made private.
const UNFINISHED: u32 = 0o1700;

/// The names in a source folder, and those its copy held before this run.
type Names<'a> = (&'a [CString], &'a HashSet<CString>);

impl Walk<'_> {
    /// Brings the folder `name` in `to` up to date with the open folder `src`.
    fn folder(
        &mut self,
        (src, shown): (&File, &Path),
        to: Folder,
        name: &CStr,
        depth: usize,
    ) -> io::Result<()> {
        if depth >= MAX_DEPTH {
            return Err(too_deep());
        }
        let meta = src.metadata()?;
        if Some(id_of(&meta)) == self.into {
            return Err(of_entry(io::ErrorKind::Other, tr!("copy-into-itself")));
        }
        let made = match mkdir_at(to.fd, name, UNFINISHED) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => false,
            made => made.map(|()| true)?,
        };
        let shown_there = to.shown.join(OsStr::from_bytes(name.to_bytes()));
        let dst = open_there(to.fd, name).map_err(|e| foreign::shut(e, &shown_there))?;
        if made {
            own_made(&stat_fd(to.fd)?, &stat_fd(dst.as_fd())?)?;
        }
        // The next run puts things in it, whatever the source's mode.
        let mode = 0o700 | self.rights(&meta);
        let unfinished = made || dst.metadata()?.mode() & 0o7777 == UNFINISHED;
        if !unfinished {
            narrow(&dst, mode)?;
        }
        let mut names: Vec<_> = (entries_at(src.as_fd())?.into_iter())
            .map(|(name, _)| name)
            .collect();
        names.sort();
        let mut there: HashSet<_> = (entries_at(dst.as_fd())?.into_iter())
            .map(|(name, _)| name)
            .collect();
        there.retain(|name| !parts::clear_old(dst.as_fd(), name, SystemTime::now()));
        let from = Folder {
            fd: src.as_fd(),
            shown,
        };
        let into = Folder {
            fd: dst.as_fd(),
            shown: &shown_there,
        };
        for name in &names {
            self.entry(from, into, name, (&names, &there), depth);
        }
        if unfinished {
            fileio::copy_meta(src, &meta, &dst, false, self.gadget)?;
            if meta.mode() & 0o700 != 0o700 {
                let _ = dst.set_permissions(Permissions::from_mode(mode));
            }
        }
        Ok(())
    }

    /// The mode a copy of what `meta` is of gets.
    fn rights(&self, meta: &Metadata) -> u32 {
        match self.gadget {
            Some(umask) if meta.is_dir() => 0o777 & !umask,
            Some(umask) => 0o666 & !umask,
            None => meta.mode() & 0o7777,
        }
    }

    /// Brings the entry `name` of `to` up to date with that of `from`, and tells what it left. One
    /// that changes while it is copied gets a second try.
    fn entry(&mut self, from: Folder, to: Folder, name: &CStr, names: Names, depth: usize) {
        let os = OsStr::from_bytes(name.to_bytes());
        let path = from.shown.join(os);
        let found = || stat_at(from.fd, name).map(|st| Ident::of_stat(&st));
        let mut again = false;
        let note = loop {
            let before = found();
            let e = match self.put(from, to, name, names, depth) {
                Ok(note) => break note,
                Err(e) => e,
            };
            match (before, found()) {
                (_, Err(gone)) if gone.kind() == io::ErrorKind::NotFound => {
                    break Some(CopyNote::Gone);
                }
                (Ok(was), Ok(now)) if !again && !was.matches(&now) => again = true,
                _ => {
                    let e = foreign::shut(unfit::met(e, os, to.shown), to.shown);
                    let e = foreign::unread(e, &path);
                    break Some(CopyNote::Failed(ioerr::why(&e)));
                }
            }
        };
        if let Some(note) = note {
            (self.tell)(&path, note);
        }
    }

    fn put(
        &mut self,
        from: Folder,
        to: Folder,
        name: &CStr,
        names: Names,
        depth: usize,
    ) -> io::Result<Option<CopyNote>> {
        let os = OsStr::from_bytes(name.to_bytes());
        let (src, dest) = (from.at(os), to.at(os));
        let (shown_from, shown) = (from.shown.join(os), to.shown.join(os));
        #[cfg(test)]
        if let Some(mut hook) = crate::ops::copy::BEFORE_ENTRY.take() {
            hook(&shown);
            crate::ops::copy::BEFORE_ENTRY.set(Some(hook));
        }
        let meta = std::fs::symlink_metadata(&src)?;
        let kind = meta.file_type();
        if !merges(kind, false) {
            return Ok(Some(CopyNote::Special));
        }
        // Held until the end: FAT numbers a file anew once nothing holds it.
        let held = match open_at(to.fd, name, libc::O_PATH | libc::O_NOFOLLOW) {
            Ok(there) => Some(File::from(there)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e),
        };
        let there = (held.as_ref()).map(File::metadata).transpose()?;
        if let Some(there) = &there
            && of_another(to.fd, name, id_of(there), names)
        {
            let twin = tr!("copy-twin-name");
            return Err(of_entry(io::ErrorKind::InvalidFilename, twin));
        }
        if kind.is_dir() {
            let src = open_entry(from.fd, name, libc::O_DIRECTORY, id_of(&meta))?;
            self.folder((&src, &shown_from), to, name, depth + 1)?;
            return Ok(None);
        }
        let Some(there) = there else {
            let taken = taken_at(&dest, &shown);
            if kind.is_symlink() {
                match links::make(&links::read(&src)?, &dest) {
                    Err(e) if e.kind() == io::ErrorKind::Unsupported => {
                        return Ok(Some(CopyNote::Link));
                    }
                    made => made.map_err(taken)?,
                }
            } else {
                let read = Cell::new(None);
                let copy = |part: &super::Part| {
                    read.set(Some(copy_read(&src, Top::is(&meta), part)?));
                    Ok(())
                };
                let whole = |_: &Path| settled(&src, read.get());
                land_part(&dest, copy, whole, &self.stop).map_err(taken)?;
            }
            self.copied += 1;
            return Ok(None);
        };
        if there.file_type() != kind {
            return Err(in_the_way());
        }
        let age = match kind.is_symlink() {
            true if links::read(&src)? == links::read(&dest)? => Age::Same,
            // Its own time, as no copy of a link takes the link's.
            true if there.modified()? > meta.modified()? => Age::Newer,
            true => Age::Older,
            false => age(&meta, &there, &dest),
        };
        match age {
            Age::Same => {
                // Its source may have been made private since.
                if let Some(held) = held.as_ref().filter(|_| kind.is_file()) {
                    narrow(held, self.rights(&meta))?;
                }
                return Ok(None);
            }
            Age::Newer => return Ok(Some(CopyNote::Newer)),
            Age::Older => {}
        }
        let there = Replace {
            dest: &dest,
            shown: &shown,
            expect: id_of(&there),
            gone: true,
            settled: true,
            bins: None,
            most: (kind.is_file() && there.is_file()).then(|| there.mode()),
        };
        let over = &mut Over::default();
        let put = replace_file(&src, &there, &meta, None, false, &self.stop, over);
        let (swap, _) = put.map_err(|e| match e {
            PutError::Io(e) => e,
            e => of_entry(io::ErrorKind::Other, e.to_string()),
        })?;
        self.copied += 1;
        Ok(match swap {
            Swap::Numbered(name) | Swap::Displaced(name) => Some(CopyNote::Beside(name)),
            Swap::Replaced | Swap::Overtaken => None,
        })
    }
}

/// Takes from the group and others of `copy` what `mode` does not give them. A drive that keeps no
/// modes leaves it as it is.
pub(super) fn narrow(copy: &File, mode: u32) -> io::Result<()> {
    let has = copy.metadata()?.mode() & 0o7777;
    let more = has & 0o077 & !mode;
    if more != 0 {
        // Through /proc, as fchmod takes no O_PATH descriptor.
        let copy = format!("/proc/self/fd/{}", copy.as_raw_fd());
        let _ = std::fs::set_permissions(copy, Permissions::from_mode(has & !more));
    }
    Ok(())
}

/// Opens the folder `name` in `to` through no link and onto no other drive.
fn open_there(to: BorrowedFd, name: &CStr) -> io::Result<File> {
    let resolve = libc::RESOLVE_BENEATH | libc::RESOLVE_NO_SYMLINKS | libc::RESOLVE_NO_XDEV;
    match open_resolved(to, name, libc::O_RDONLY | libc::O_DIRECTORY, resolve) {
        Ok(fd) => Ok(File::from(fd)),
        Err(e) => Err(match e.raw_os_error() {
            Some(libc::ELOOP | libc::ENOTDIR) => in_the_way(),
            Some(libc::EXDEV) => of_entry(e.kind(), tr!("copy-mounted-there")),
            _ => e,
        }),
    }
}

fn in_the_way() -> io::Error {
    of_entry(io::ErrorKind::AlreadyExists, tr!("copy-in-the-way"))
}

/// Whether what `name` finds in `to`, the entry `id`, is the copy of another of the `names`: a drive
/// may read two names as one (`Makefile` and `makefile` on FAT). Of two that find an entry with a
/// third spelling, the first has it.
fn of_another(to: BorrowedFd, name: &CStr, id: FileId, (names, there): Names) -> bool {
    if there.contains(name) {
        return false;
    }
    (names.iter())
        .filter(|&other| (other.as_c_str() < name) || there.contains(other))
        .filter(|&other| other.as_c_str() != name)
        .any(|other| stat_at(to, other).is_ok_and(|st| (st.st_dev, st.st_ino) == id))
}

/// How old a file's copy is, against the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Age {
    Older,
    Same,
    Newer,
}

/// The steps file times are kept in, in nanoseconds: FAT's, that of sshfs and ext3, exFAT's, UDF's and
/// NTFS's.
const STEPS: [i128; 5] = [2_000_000_000, 1_000_000_000, 10_000_000, 1_000, 100];

/// The `statfs` types of FAT and exFAT.
const FAT: [u64; 2] = [0x4d44, 0x2011_bab0];

/// 1980 in UTC. FAT and exFAT date nothing before it, FAT by the clock of a time zone.
const FIRST_DATE: i64 = 315_532_800;

/// Whether a drive that keeps no date before 1980 may have given `at` for an earlier one.
fn first_date(at: &Metadata) -> bool {
    let quarter_hours = at.mtime() % 900 == 0 && at.mtime_nsec() == 0;
    quarter_hours && (at.mtime() - FIRST_DATE).abs() <= 14 * 3600
}

/// The [`Age`] of `there`, a copy at `dest` of the file `new` is of. A copy has the file's time, cut
/// to a step of its drive's, or the first one the drive can hold. One with that time and another
/// size was cut off by a power loss, and so was an empty one of any time: FAT writes a new name
/// first, with no size and the time of the write.
fn age(new: &Metadata, there: &Metadata, dest: &Path) -> Age {
    if there.len() == 0 && new.len() > 0 {
        return Age::Older;
    }
    let time = |m: &Metadata| i128::from(m.mtime()) * 1_000_000_000 + i128::from(m.mtime_nsec());
    let (new_at, at) = (time(new), time(there));
    let cut = |step: &i128| new_at.div_euclid(*step) * step;
    let too_early =
        || new_at < at && first_date(there) && fs_type(dest).is_some_and(|t| FAT.contains(&t));
    if new_at == at || STEPS.iter().any(|step| cut(step) == at) || too_early() {
        return match new.len() == there.len() {
            true => Age::Same,
            false => Age::Older,
        };
    }
    match new_at < at {
        true => Age::Newer,
        false => Age::Older,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::copy::{BEFORE_ENTRY, BEFORE_READ};
    use crate::ops::links::NO_LINKS;
    use std::fs;
    use std::os::unix::fs::symlink;
    use std::path::PathBuf;
    use std::time::Duration;

    /// A folder `Letters` to copy, and the `disk` it goes to.
    struct Case {
        t: tempfile::TempDir,
        from: PathBuf,
        to: PathBuf,
    }

    impl Case {
        fn new() -> Case {
            let t = tempfile::tempdir().expect("a temp dir");
            let (from, disk) = (t.path().join("Letters"), t.path().join("disk"));
            fs::create_dir(&from).unwrap();
            fs::create_dir(&disk).unwrap();
            let to = disk.join("Letters");
            Case { t, from, to }
        }

        /// One run: how many went, and by name what did not.
        fn run(&self) -> (u64, Vec<(String, CopyNote)>) {
            let disk = self.to.parent().unwrap();
            let into = File::open(disk).unwrap();
            let mut notes = Vec::new();
            let (copied, done) = copy_newer(
                &self.from,
                (&into, disk),
                OsStr::new("Letters"),
                &mut |path, note| {
                    let name = path.strip_prefix(&self.from).unwrap();
                    notes.push((name.display().to_string(), note));
                },
            );
            done.expect("a whole run");
            (copied, notes)
        }
    }

    /// Writes `text` to `path`, dated `days` ago.
    fn put(path: &Path, text: &str, days: u64) {
        fs::write(path, text).unwrap();
        let f = File::options().write(true).open(path).unwrap();
        let day = Duration::from_secs(86_400);
        f.set_modified(SystemTime::now() - day * days as u32)
            .unwrap();
    }

    fn text(path: PathBuf) -> String {
        fs::read_to_string(path).unwrap()
    }

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().mode() & 0o7777
    }

    fn chmod(path: &Path, mode: u32) {
        fs::set_permissions(path, Permissions::from_mode(mode)).unwrap();
    }

    fn failed(name: &str, why: &str) -> (String, CopyNote) {
        (name.into(), CopyNote::Failed(why.into()))
    }

    #[test]
    fn a_link_there_is_never_followed() {
        let c = Case::new();
        let own = c.t.path().join("Projects");
        fs::create_dir(&own).unwrap();
        put(&own.join("a.txt"), "original", 9);
        symlink(&own, c.from.join("Current")).unwrap();
        symlink(own.join("a.txt"), c.from.join("plan")).unwrap();
        assert_eq!(c.run(), (2, vec![]));
        for link in ["Current", "plan"] {
            fs::remove_file(c.from.join(link)).unwrap();
        }
        fs::create_dir(c.from.join("Current")).unwrap();
        put(&c.from.join("Current/a.txt"), "copy", 1);
        put(&c.from.join("plan"), "copy", 1);
        let why = "Something else has this name there";
        let notes = vec![failed("Current", why), failed("plan", why)];
        assert_eq!(c.run(), (0, notes));
        assert_eq!(text(own.join("a.txt")), "original");
        assert_eq!(fs::read_dir(&own).unwrap().count(), 1);
        // The folder itself, too.
        fs::rename(&c.to, c.t.path().join("aside")).unwrap();
        symlink(&own, &c.to).unwrap();
        let into = File::open(c.to.parent().unwrap()).unwrap();
        let shown = (&into, Path::new("disk"));
        let (copied, done) = copy_newer(&c.from, shown, OsStr::new("Letters"), &mut |_, _| ());
        assert_eq!((copied, ioerr::why(&done.unwrap_err())), (0, why.into()));
        assert_eq!(fs::read_dir(&own).unwrap().count(), 1);
    }

    #[test]
    fn a_folder_is_as_private_there_as_its_source_and_takes_the_next_run() {
        let c = Case::new();
        for (name, at) in [("Private", 0o700), ("Shut", 0o555), ("Shared", 0o755)] {
            fs::create_dir(c.from.join(name)).unwrap();
            put(&c.from.join(name).join("a.txt"), "one", 1);
            chmod(&c.from.join(name), at);
        }
        assert_eq!(c.run(), (3, vec![]));
        let there = |name: &str| mode(&c.to.join(name));
        assert_eq!(
            [there("Private"), there("Shut"), there("Shared")],
            [0o700, 0o755, 0o755]
        );
        chmod(&c.from.join("Shut"), 0o755);
        put(&c.from.join("Shut/b.txt"), "two", 1);
        chmod(&c.from.join("Shared"), 0o700);
        chmod(&c.from.join("Private"), 0o755);
        assert_eq!(c.run(), (1, vec![]));
        assert_eq!(there("Shared"), 0o700, "made private since");
        assert_eq!(there("Private"), 0o700, "never opened to more");
    }

    #[test]
    fn a_folder_is_private_until_all_of_it_is_there() {
        let c = Case::new();
        chmod(&c.from, 0o755);
        put(&c.from.join("a.txt"), "one", 1);
        BEFORE_ENTRY.set(Some(Box::new(|to: &Path| {
            assert_eq!(mode(to.parent().unwrap()) & 0o777, 0o700);
        })));
        assert_eq!(c.run(), (1, vec![]));
        assert!(BEFORE_ENTRY.take().is_some(), "looked");
        assert_eq!(mode(&c.to), 0o755);
    }

    #[test]
    fn a_folder_a_stop_left_private_is_finished_by_the_next_run() {
        let c = Case::new();
        chmod(&c.from, 0o755);
        put(&c.from.join("a.txt"), "one", 1);
        put(&c.from.join("b.txt"), "two", 1);
        BEFORE_ENTRY.set(Some(Box::new(|to: &Path| {
            assert!(!to.ends_with("b.txt"), "stops here");
        })));
        let run = std::panic::AssertUnwindSafe(|| c.run());
        assert!(std::panic::catch_unwind(run).is_err(), "stopped");
        assert_eq!(mode(&c.to) & 0o777, 0o700);
        assert_eq!(c.run(), (1, vec![]));
        assert_eq!(mode(&c.to), 0o755);
        chmod(&c.to, 0o700);
        assert_eq!(c.run(), (0, vec![]));
        assert_eq!(mode(&c.to), 0o700, "a person made it private");
    }

    #[test]
    fn a_file_made_private_since_is_private_there_too_and_never_opened_to_more() {
        let c = Case::new();
        for (name, at) in [("a.txt", 0o644), ("own.txt", 0o600), ("run.sh", 0o755)] {
            put(&c.from.join(name), "one", 1);
            chmod(&c.from.join(name), at);
        }
        assert_eq!(c.run(), (3, vec![]));
        chmod(&c.from.join("a.txt"), 0o600);
        chmod(&c.from.join("own.txt"), 0o644);
        chmod(&c.from.join("run.sh"), 0o640);
        assert_eq!(c.run(), (0, vec![]));
        let there = |name: &str| mode(&c.to.join(name));
        assert_eq!(
            [there("a.txt"), there("own.txt"), there("run.sh")],
            [0o600, 0o600, 0o740]
        );
        for name in ["own.txt", "run.sh"] {
            put(&c.from.join(name), "two", 0);
            chmod(&c.from.join(name), 0o755);
        }
        assert_eq!(c.run(), (2, vec![]));
        assert_eq!(fs::read(c.to.join("own.txt")).unwrap(), b"two");
        assert_eq!([there("own.txt"), there("run.sh")], [0o700, 0o740]);
    }

    #[test]
    fn a_folder_that_takes_nothing_is_the_one_named() {
        let c = Case::new();
        put(&c.from.join("a.txt"), "one", 1);
        let disk = c.to.parent().unwrap();
        let why = |dir: &Path| format!("You cannot put anything in {}.", dir.display());
        let run = || {
            let into = File::open(disk).unwrap();
            let name = OsStr::new("Letters");
            copy_newer(&c.from, (&into, disk), name, &mut |_, _| ())
        };
        chmod(disk, 0o555);
        if crate::ops::can_write(disk) {
            return;
        }
        let (copied, done) = run();
        chmod(disk, 0o755);
        assert_eq!((copied, ioerr::why(&done.unwrap_err())), (0, why(disk)));
        fs::create_dir(&c.to).unwrap();
        chmod(&c.to, 0o555);
        assert_eq!(c.run(), (0, vec![failed("a.txt", &why(&c.to))]));
        chmod(&c.to, 0);
        let (_, done) = run();
        chmod(&c.to, 0o755);
        assert_eq!(ioerr::why(&done.unwrap_err()), why(&c.to));
    }

    #[test]
    fn a_date_before_the_drives_first_one_makes_no_file_newer() {
        let c = Case::new();
        let dated = |path: &Path, text: &str, at: i64| {
            fs::write(path, text).unwrap();
            let day = Duration::from_secs(at.unsigned_abs());
            let at = match at < 0 {
                true => SystemTime::UNIX_EPOCH - day,
                false => SystemTime::UNIX_EPOCH + day,
            };
            let f = File::options().write(true).open(path).unwrap();
            f.set_modified(at).unwrap();
        };
        let (own, there) = (c.from.join("a.txt"), c.to.join("a.txt"));
        fs::create_dir(&c.to).unwrap();
        dated(&own, "one", -300_000_000);
        let run = |fs, text: &str, at| {
            dated(&there, text, at);
            crate::ops::put::FS_TYPE.set(Some(fs));
            let ran = c.run();
            crate::ops::put::FS_TYPE.set(None);
            ran
        };
        let newer = || (0, vec![("a.txt".to_string(), CopyNote::Newer)]);
        for zone in [0, -7200, 19_800] {
            assert_eq!(run(FAT[0], "one", FIRST_DATE + zone), (0, vec![]));
        }
        assert_eq!(run(FAT[0], "on", FIRST_DATE), (1, vec![]), "cut off");
        assert_eq!(run(FAT[0], "two", FIRST_DATE + 60), newer(), "saved there");
        assert_eq!(run(0xef53, "on", FIRST_DATE), newer(), "ext4 holds 1960");
    }

    #[test]
    fn an_older_file_is_replaced_whole_and_its_other_names_keep_it() {
        let c = Case::new();
        put(&c.from.join("a.txt"), "one", 5);
        assert_eq!(c.run(), (1, vec![]));
        let snapshot = c.t.path().join("snapshot.txt");
        fs::hard_link(c.to.join("a.txt"), &snapshot).unwrap();
        put(&c.from.join("a.txt"), "two", 2);
        assert_eq!(c.run(), (1, vec![]));
        assert_eq!(text(c.to.join("a.txt")), "two");
        assert_eq!(text(snapshot), "one");
        assert_eq!(fs::read_dir(&c.to).unwrap().count(), 1, "no part stays");
    }

    #[test]
    fn an_empty_file_there_is_a_copy_cut_off_whatever_its_time() {
        let case = Case::new();
        fs::write(case.from.join("a.txt"), "text").unwrap();
        fs::write(case.from.join("empty.txt"), "").unwrap();
        assert_eq!(case.run().0, 2);
        let late = std::time::SystemTime::now() + Duration::from_secs(3600);
        for name in ["a.txt", "empty.txt"] {
            let there = File::create(case.to.join(name)).unwrap();
            there.set_modified(late).unwrap();
        }
        let (went, notes) = case.run();
        assert_eq!(went, 1);
        assert_eq!(notes, [("empty.txt".to_string(), CopyNote::Newer)]);
        assert_eq!(fs::read(case.to.join("a.txt")).unwrap(), b"text");
    }

    #[test]
    fn a_file_that_cannot_be_read_leaves_the_one_there() {
        let c = Case::new();
        put(&c.from.join("a.txt"), "one", 5);
        assert_eq!(c.run(), (1, vec![]));
        put(&c.from.join("a.txt"), "two", 2);
        chmod(&c.from.join("a.txt"), 0);
        if File::open(c.from.join("a.txt")).is_ok() {
            return;
        }
        assert_eq!(c.run(), (0, vec![failed("a.txt", "Access is denied")]));
        assert_eq!(text(c.to.join("a.txt")), "one");
        assert_eq!(fs::read_dir(&c.to).unwrap().count(), 1);
    }

    #[test]
    fn names_a_drive_reads_as_one_are_never_put_over_each_other() {
        let c = Case::new();
        put(&c.from.join("Makefile"), "first", 5);
        put(&c.from.join("makefile"), "second", 1);
        // Either name finds the one file, listed by the name it was made with.
        let as_one = || {
            BEFORE_ENTRY.set(Some(Box::new(|to: &Path| {
                if to.ends_with("makefile") {
                    fs::hard_link(to.with_file_name("Makefile"), to).unwrap();
                }
            })));
        };
        let twin = "Its folder already holds a name this drive reads as the same.";
        for copied in [1, 0] {
            as_one();
            assert_eq!(c.run(), (copied, vec![failed("makefile", twin)]));
            BEFORE_ENTRY.take();
            assert_eq!(text(c.to.join("Makefile")), "first");
            fs::remove_file(c.to.join("makefile")).unwrap();
        }
        // With one of them gone, the other is its new name.
        fs::remove_file(c.from.join("Makefile")).unwrap();
        as_one();
        assert_eq!(c.run(), (1, vec![]));
        BEFORE_ENTRY.take();
        assert_eq!(text(c.to.join("makefile")), "second");
    }

    #[test]
    fn a_drive_without_links_gets_the_rest() {
        let c = Case::new();
        put(&c.from.join("a.txt"), "one", 5);
        symlink("a.txt", c.from.join("link")).unwrap();
        NO_LINKS.set(true);
        let ran = c.run();
        NO_LINKS.set(false);
        assert_eq!(ran, (1, vec![("link".into(), CopyNote::Link)]));
    }

    #[test]
    fn a_link_made_anew_is_replaced_and_a_newer_one_there_stays() {
        let c = Case::new();
        let link = |to: &str, at: &Path| {
            let _ = fs::remove_file(at);
            symlink(to, at).unwrap();
        };
        let (own, there) = (c.from.join("link"), c.to.join("link"));
        let says = |at: &Path| fs::read_link(at).unwrap();
        link("a", &own);
        assert_eq!(c.run(), (1, vec![]));
        // Past the step a clock ticks in.
        std::thread::sleep(Duration::from_millis(20));
        link("b", &own);
        assert_eq!(c.run(), (1, vec![]));
        assert_eq!(says(&there), Path::new("b"));
        std::thread::sleep(Duration::from_millis(20));
        link("c", &there);
        assert_eq!(c.run(), (0, vec![("link".into(), CopyNote::Newer)]));
        assert_eq!(says(&there), Path::new("c"));
    }

    #[test]
    fn a_file_that_goes_is_noted_and_one_saved_anew_is_read_again() {
        let c = Case::new();
        put(&c.from.join("gone.txt"), "one", 1);
        put(&c.from.join("saved.txt"), "old", 5);
        let mut saved = false;
        BEFORE_READ.set(Some(Box::new(move |from: &Path| {
            if from.ends_with("gone.txt") {
                fs::remove_file(from).unwrap();
            } else if !std::mem::replace(&mut saved, true) {
                let new = from.with_file_name("new");
                put(&new, "new", 1);
                fs::rename(new, from).unwrap();
            }
        })));
        let ran = c.run();
        BEFORE_READ.take();
        assert_eq!(ran, (1, vec![("gone.txt".into(), CopyNote::Gone)]));
        assert_eq!(text(c.to.join("saved.txt")), "new");
    }

    #[test]
    fn a_file_written_to_while_it_is_read_is_no_copy() {
        let c = Case::new();
        let own = c.from.join("a.txt");
        put(&own, "one", 5);
        let read = Ident::of(&fs::metadata(&own).unwrap());
        assert!(settled(&own, Some(read)).is_ok());
        put(&own, "two", 1);
        let e = settled(&own, Some(read)).unwrap_err();
        assert_eq!(ioerr::why(&e), tr!("copy-entry-changed"));
    }

    #[test]
    fn the_folder_the_copy_goes_into_is_not_copied() {
        let c = Case::new();
        put(&c.from.join("a.txt"), "one", 1);
        // As through a bind mount, which no path tells.
        let into = File::open(&c.from).unwrap();
        let shown = (&into, Path::new("/mnt"));
        let (copied, done) = copy_newer(&c.from, shown, OsStr::new("L"), &mut |_, _| ());
        assert_eq!(copied, 0);
        assert_eq!(ioerr::why(&done.unwrap_err()), tr!("copy-into-itself"));
        assert!(!c.from.join("L").exists());
    }
}
