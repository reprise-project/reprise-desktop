//! What Reprise wrote into a scratch folder, and what goes from one nothing holds.
//!
//! Reprise erases a file only on a positive mark that it wrote the file and nobody changed it.
//! Without that mark the file goes to the Recycle Bin a day after its last change, or stays.
//! There are two marks:
//! - [`UNFINISHED`] on a folder no program was told of yet, which is erased whole;
//! - the record beside a finished folder, naming each copy as it was written. A copy that still
//!   matches is erased; a changed one, and any file the record does not name, is the person's.
//!
//! A folder with neither (one put back from the Recycle Bin, or left by an older version) holds
//! only the person's files.

use crate::archivecopy::{cstring, get_xattr, remove_xattr, set_xattr};
use std::collections::HashMap;
use std::ffi::{CStr, OsStr, OsString};
use std::fs::Metadata;
use std::io;
use std::os::fd::AsFd;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// The xattr on a scratch folder from when it is made until its copies are recorded, holding the
/// boot it was set in: after a power cut the disk may hold a later edit and still this mark.
const UNFINISHED: &CStr = c"user.reprise.unfinished";

/// What the record of a scratch folder adds to the folder's name, beside it.
const SUFFIX: &str = ".wrote";

/// What a record starts with.
const MAGIC: &[u8] = b"reprise copies 1\0";

/// A file's inode, size, and the seconds and nanoseconds of its mtime and ctime. No program can
/// set a ctime, so an edit that keeps the size and the date still shows.
type Stamp = [i64; 6];

/// The copies in a scratch folder as they were written, by path in it; None for a folder.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Wrote(HashMap<PathBuf, Option<Stamp>>);

fn stamp(m: &Metadata) -> Option<Stamp> {
    let [ino, size] = [m.ino(), m.size()].map(|n| n as i64);
    let dates = [m.mtime(), m.mtime_nsec(), m.ctime(), m.ctime_nsec()];
    m.is_file()
        .then_some([ino, size, dates[0], dates[1], dates[2], dates[3]])
}

fn record_of(dir: &Path) -> PathBuf {
    let mut path = dir.as_os_str().to_owned();
    path.push(SUFFIX);
    path.into()
}

fn boot() -> io::Result<Vec<u8>> {
    std::fs::read("/proc/sys/kernel/random/boot_id")
}

/// Marks the empty scratch folder `dir`, which only this program knows of. On a file system that
/// takes no mark nothing in it is erased later.
pub(super) fn begin(dir: &Path) {
    let marked = boot().and_then(|boot| set_xattr(&cstring(dir)?, UNFINISHED, &boot));
    if let Err(e) = marked {
        log::warn!("archive: {} takes no mark: {e}", dir.display());
    }
}

/// Whether no program was told of the scratch folder `dir` yet, so all in it is Reprise's.
pub(super) fn unfinished(dir: &Path) -> bool {
    let mark = cstring(dir).ok().and_then(|d| get_xattr(&d, UNFINISHED));
    mark.is_some_and(|m| boot().is_ok_and(|b| m.as_os_str().as_bytes() == b))
}

/// Records all that the unfinished scratch folder `dir` holds and takes its mark off, before any
/// program is told of it; fails when the mark stays, as the folder must not be handed out then. A
/// finished folder keeps the record it has.
pub(super) fn finish(dir: &Path) -> io::Result<()> {
    if !unfinished(dir) {
        return Ok(());
    }
    let mut wrote = Wrote::default();
    let noted = (wrote.add(dir, Path::new("")))
        .and_then(|()| std::fs::write(record_of(dir), wrote.bytes()));
    if let Err(e) = noted {
        log::warn!("archive: no record of the copies in {}: {e}", dir.display());
        let _ = std::fs::remove_file(record_of(dir));
    }
    remove_xattr(&cstring(dir)?, UNFINISHED)
}

/// Whether the finished scratch folder `dir` has its record.
pub(super) fn recorded(dir: &Path) -> bool {
    Wrote::of(dir).is_some()
}

impl Wrote {
    fn add(&mut self, dir: &Path, under: &Path) -> io::Result<()> {
        for e in std::fs::read_dir(dir)? {
            let e = e?;
            let (m, path) = (e.metadata()?, under.join(e.file_name()));
            if m.is_dir() {
                self.add(&e.path(), &path)?;
            }
            self.0.insert(path, stamp(&m));
        }
        Ok(())
    }

    /// [`MAGIC`], then each path as its stamp's numbers and the path, or `folder path`, ended by
    /// a NUL.
    fn bytes(&self) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        for (path, stamp) in &self.0 {
            match stamp {
                Some(stamp) => {
                    (stamp.iter()).for_each(|n| out.extend_from_slice(format!("{n} ").as_bytes()));
                }
                None => out.extend_from_slice(b"folder "),
            }
            out.extend_from_slice(path.as_os_str().as_bytes());
            out.push(0);
        }
        out
    }

    /// The record of the scratch folder `dir`; None when it has none.
    fn of(dir: &Path) -> Option<Wrote> {
        let bytes = std::fs::read(record_of(dir)).ok()?;
        let lines = bytes.strip_prefix(MAGIC)?.split_inclusive(|&b| b == 0);
        let parsed = lines.filter_map(|l| parse(l.strip_suffix(&[0])?));
        Some(Wrote(parsed.collect()))
    }
}

fn parse(line: &[u8]) -> Option<(PathBuf, Option<Stamp>)> {
    let path = |p: &[u8]| PathBuf::from(OsString::from_vec(p.to_vec()));
    if let Some(folder) = line.strip_prefix(b"folder ") {
        return Some((path(folder), None));
    }
    let mut parts = line.splitn(7, |&b| b == b' ');
    let mut stamp = Stamp::default();
    for n in &mut stamp {
        *n = std::str::from_utf8(parts.next()?).ok()?.parse().ok()?;
    }
    Some((path(parts.next()?), Some(stamp)))
}

/// Empties the finished scratch folder `dir`, which nothing holds: erases the copies that still
/// match its record, moves what else last changed before `before` to the Recycle Bin, and removes
/// the folder once it is empty. What stays is handed over ([`super::Scratch::hand_over`]).
pub(super) fn settle(dir: &Path, before: SystemTime) {
    let wrote = Wrote::of(dir).unwrap_or_default();
    clear(dir, Path::new(""), &wrote, before);
    if std::fs::remove_dir(dir).is_ok() {
        let _ = std::fs::remove_file(record_of(dir));
    } else if let Err(e) =
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(super::HANDED_OVER))
    {
        log::debug!("archive: cannot hand over {}: {e}", dir.display());
    }
}

fn clear(dir: &Path, under: &Path, wrote: &Wrote, before: SystemTime) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let Ok(m) = e.metadata() else {
            continue;
        };
        let (path, inner) = (e.path(), under.join(e.file_name()));
        match wrote.0.get(&inner) {
            Some(Some(s)) if stamp(&m) == Some(*s) => {
                let _ = std::fs::remove_file(&path);
            }
            Some(None) if m.is_dir() => {
                clear(&path, &inner, wrote, before);
                let _ = std::fs::remove_dir(&path);
            }
            _ if newest(&path, &m).is_ok_and(|t| t < before) => {
                if let Err(e) = bin(dir, &e.file_name(), &m) {
                    log::warn!("archive: {} stays: {e}", path.display());
                }
            }
            _ => {}
        }
    }
}

/// When the item `m` at `path` last changed: the latest mtime or ctime of all in it.
fn newest(path: &Path, m: &Metadata) -> io::Result<SystemTime> {
    let changed = Duration::new(m.ctime().try_into().unwrap_or(0), m.ctime_nsec() as u32);
    let mut last = m.modified()?.max(SystemTime::UNIX_EPOCH + changed);
    if m.is_dir() {
        for e in std::fs::read_dir(path)? {
            let e = e?;
            last = last.max(newest(&e.path(), &e.metadata()?)?);
        }
    }
    Ok(last)
}

/// Moves the item `m` named `name` in `dir` to the Recycle Bin, erasing nothing there to make
/// room. It is recorded as deleted from Documents, where the person finds it after a Restore and
/// no sweep meets it.
fn bin(dir: &Path, name: &OsStr, m: &Metadata) -> io::Result<()> {
    let documents = crate::places::user_dir("DOCUMENTS", "Documents")
        .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
    let free = crate::names::first_free(name, |n| documents.join(n).symlink_metadata().is_ok());
    let bins = crate::trash::Bins::system().ok_or_else(crate::trash::NoTrash::error)?;
    let held = super::open_dir(dir).ok_or_else(io::Error::last_os_error)?;
    let item = (held.as_fd(), &*crate::ops::at::c_name(name)?);
    bins.trash_as(item, &documents.join(free), (m.dev(), m.ino()))?;
    Ok(())
}

/// Removes the records in `base` whose scratch folders are gone.
pub(super) fn drop_stray(base: &Path) {
    for e in std::fs::read_dir(base).into_iter().flatten().flatten() {
        let name = e.file_name();
        if let Some(folder) = name.as_bytes().strip_suffix(SUFFIX.as_bytes()) {
            let folder = base.join(OsStr::from_bytes(folder));
            if !folder.exists() && recorded(&folder) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::{
        HELD_PREFIX, Locked, Scratch, make_base, make_scratch, open_dir, sweep_at,
    };
    use crate::trash::{TempBin, restore, trashed};
    use std::fs;

    const HOUR: u64 = 3600;
    const DAY: u64 = 24 * HOUR;

    /// What marks the scratch folder has.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Mark {
        /// Still being filled when its program ended.
        Unfinished,
        /// Unfinished, by the mark of an earlier boot.
        EarlierBoot,
        Recorded,
        /// Neither: put back from the Recycle Bin, or left by an older version.
        Neither,
    }

    /// What the scratch folder holds.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Holds {
        /// A read-only copy as Reprise wrote it.
        Copy,
        /// The copy with other text, by a program that kept its size, date and mode.
        Edited,
        /// Another file of the copy's text, size, date and mode, renamed over it.
        Replaced,
        /// A copy with more text.
        Longer,
        /// A file a program saved there itself.
        SavedThere,
        /// A folder a program made there, a file in it.
        FolderMade,
    }

    #[derive(Debug, PartialEq)]
    enum Fate {
        Erased,
        Binned,
        Stays,
    }
    use Fate::*;

    fn read_only(path: &Path, text: &str) {
        fs::write(path, text).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o400)).unwrap();
    }

    fn settled_clock() {
        // Older kernels stamp a ctime from a clock that steps every few ms.
        std::thread::sleep(Duration::from_millis(10));
    }

    /// Makes `at` in the finished scratch folder `dir` what `holds` says, `mark` left on it.
    fn fill(dir: &Path, at: &Path, holds: Holds, mark: Mark) {
        let path = dir.join(at);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        if !matches!(holds, Holds::SavedThere | Holds::FolderMade) {
            read_only(&path, "copy");
        }
        match mark {
            Mark::Unfinished => {}
            Mark::EarlierBoot => set_xattr(&cstring(dir).unwrap(), UNFINISHED, b"other").unwrap(),
            Mark::Recorded => finish(dir).unwrap(),
            Mark::Neither => remove_xattr(&cstring(dir).unwrap(), UNFINISHED).unwrap(),
        }
        settled_clock();
        let date = |p: &Path| fs::metadata(p).and_then(|m| m.modified());
        match holds {
            Holds::Copy => {}
            Holds::Edited => {
                let was = date(&path).unwrap();
                fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
                fs::write(&path, "mine").unwrap();
                let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
                file.set_modified(was).unwrap();
                fs::set_permissions(&path, fs::Permissions::from_mode(0o400)).unwrap();
            }
            Holds::Replaced => {
                let other = path.with_extension("tmp");
                fs::write(&other, "copy").unwrap();
                let file = fs::OpenOptions::new().write(true).open(&other).unwrap();
                file.set_modified(date(&path).unwrap()).unwrap();
                fs::set_permissions(&other, fs::Permissions::from_mode(0o400)).unwrap();
                fs::rename(&other, &path).unwrap();
            }
            Holds::Longer => {
                fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
                fs::write(&path, "copy and mine").unwrap();
            }
            Holds::SavedThere => fs::write(&path, "mine").unwrap(),
            Holds::FolderMade => {
                fs::create_dir(&path).unwrap();
                fs::write(path.join("in.txt"), "mine").unwrap();
            }
        }
    }

    /// Where the text of the item `at` lies, and the text.
    fn text(root: &Path, at: &Path) -> Option<String> {
        let path = root.join(at);
        let file = if path.is_dir() {
            path.join("in.txt")
        } else {
            path
        };
        fs::read_to_string(file).ok()
    }

    /// What became of the item `at` of the scratch folder `dir`, its text checked against `was`.
    fn fate(t: &Path, dir: &Path, at: &Path, was: &str) -> Fate {
        let bin = t.join("Trash/files");
        let name = Path::new(at.file_name().unwrap());
        let found = [(dir, at, Stays), (&bin, at, Binned), (&bin, name, Binned)];
        let there = (found.into_iter()).find_map(|(d, at, f)| Some((text(d, at)?, f)));
        let Some((now, fate)) = there else {
            return Erased;
        };
        assert_eq!(now, was, "the text is whole");
        fate
    }

    fn later(secs: u64) -> SystemTime {
        SystemTime::now() + Duration::from_secs(secs)
    }

    /// Waits until the last holder's thread is through with `dir`.
    fn let_go(dir: &Path) {
        let end = std::time::Instant::now() + Duration::from_secs(10);
        let gone = PathBuf::from(format!("{}.gone", dir.display()));
        let held =
            |d: &Path| open_dir(d).is_some_and(|d| Locked::try_new(d, libc::LOCK_EX).is_err());
        while held(dir) || gone.exists() {
            assert!(
                std::time::Instant::now() < end,
                "{} is let go",
                dir.display()
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The rule as a table: the folder's mark, what it holds, then what becomes of that once
    /// nothing holds the folder any more, and two days later.
    #[test]
    fn only_a_mark_that_reprise_wrote_a_file_and_nobody_changed_it_lets_it_be_erased() {
        #[rustfmt::skip]
        let table = [
            (Mark::Unfinished,  Holds::Copy,       Erased, Erased),
            (Mark::Recorded,    Holds::Copy,       Erased, Erased),
            (Mark::Recorded,    Holds::Edited,     Stays,  Binned),
            (Mark::Recorded,    Holds::Replaced,   Stays,  Binned),
            (Mark::Recorded,    Holds::Longer,     Stays,  Binned),
            (Mark::Recorded,    Holds::SavedThere, Stays,  Binned),
            (Mark::Recorded,    Holds::FolderMade, Stays,  Binned),
            (Mark::EarlierBoot, Holds::Copy,       Stays,  Binned),
            (Mark::EarlierBoot, Holds::SavedThere, Stays,  Binned),
            (Mark::Neither,     Holds::Copy,       Stays,  Binned),
            (Mark::Neither,     Holds::SavedThere, Stays,  Binned),
            (Mark::Neither,     Holds::FolderMade, Stays,  Binned),
        ];
        for (mark, holds, let_go_of, two_days_on) in table {
            for at in ["a.txt", "docs/a.txt"].map(Path::new) {
                // A folder for a file opened in a program has no holder to let go of it.
                for (prefix, how) in [
                    ("", "opened, an hour on"),
                    (HELD_PREFIX, "held, its holder dead"),
                    (HELD_PREFIX, "held, let go of"),
                ] {
                    let row = format!("{mark:?} {holds:?} at {} ({how})", at.display());
                    let t = tempfile::tempdir().unwrap();
                    let _bin = TempBin::at(t.path());
                    let base = t.path().join("archives");
                    make_base(&base).unwrap();
                    let (dir, holder) = if how.ends_with("let go of") {
                        let held = Scratch::new_in(&base).unwrap();
                        (held.path().to_path_buf(), Some(held))
                    } else {
                        (
                            make_scratch(&base, &format!("{prefix}XXXXXX")).unwrap(),
                            None,
                        )
                    };
                    fill(&dir, at, holds, mark);
                    let was = match holds {
                        Holds::Copy | Holds::Replaced => "copy",
                        Holds::Longer => "copy and mine",
                        _ => "mine",
                    };
                    match holder {
                        Some(held) => {
                            drop(held);
                            let_go(&dir);
                        }
                        None => sweep_at(&base, DAY, later(HOUR)).unwrap(),
                    }
                    let first = if prefix.is_empty() {
                        &Stays
                    } else {
                        &let_go_of
                    };
                    assert_eq!(&fate(t.path(), &dir, at, was), first, "{row}");
                    sweep_at(&base, DAY, later(2 * DAY)).unwrap();
                    assert_eq!(
                        fate(t.path(), &dir, at, was),
                        two_days_on,
                        "{row}, two days on"
                    );
                    let left = fs::read_dir(&base).unwrap().count();
                    assert_eq!(left, 0, "{row}: the folder and its record go");
                }
            }
        }
    }

    #[test]
    fn a_binned_file_comes_back_to_documents_and_one_put_back_in_a_scratch_folder_is_never_erased()
    {
        let documents = crate::places::user_dir("DOCUMENTS", "Documents").unwrap();
        for prefix in ["", HELD_PREFIX] {
            let t = tempfile::tempdir().unwrap();
            let _bin = TempBin::at(t.path());
            let base = t.path().join("archives");
            make_base(&base).unwrap();
            let dir = make_scratch(&base, &format!("{prefix}XXXXXX")).unwrap();
            let name = "saved by the archive sweep test.txt";
            fill(&dir, Path::new(name), Holds::Edited, Mark::Recorded);
            let record = fs::read(record_of(&dir)).unwrap();
            sweep_at(&base, DAY, later(2 * DAY)).unwrap();
            assert!(!dir.exists());
            let binned = t.path().join("Trash/files").join(name);
            let mut item = trashed(&binned).unwrap();
            assert_eq!(item.original, documents.join(name));

            // As a Restore of an item binned from the folder itself does, the record of the folder
            // that went still there.
            item.original = dir.join(name);
            fs::create_dir(&dir).unwrap();
            restore(&item).unwrap();
            fs::write(record_of(&dir), record).unwrap();
            sweep_at(&base, DAY, later(HOUR)).unwrap();
            let back = fs::read_to_string(dir.join(name));
            assert_eq!(back.unwrap(), "mine", "it stays its day");
            sweep_at(&base, DAY, later(2 * DAY)).unwrap();
            let again = fs::read_to_string(&binned);
            assert_eq!(again.unwrap(), "mine", "and goes to the bin again");
        }
    }

    #[test]
    fn a_folder_a_program_made_is_as_old_as_the_newest_change_in_it() {
        let t = tempfile::tempdir().unwrap();
        let _bin = TempBin::at(t.path());
        let dir = t.path().join("copy-a");
        fs::create_dir_all(dir.join("project/deep")).unwrap();
        fs::write(dir.join("project/deep/a.txt"), "old").unwrap();
        settled_clock();
        let between = SystemTime::now();
        settled_clock();
        fs::write(dir.join("project/deep/a.txt"), "mine").unwrap();
        settle(&dir, between);
        let kept = fs::read_to_string(dir.join("project/deep/a.txt"));
        assert_eq!(kept.unwrap(), "mine");
        settle(&dir, later(1));
        let binned = t.path().join("Trash/files/project/deep/a.txt");
        assert_eq!(fs::read_to_string(binned).unwrap(), "mine");
        assert!(!dir.exists());
    }

    #[test]
    fn what_the_bin_refuses_stays() {
        let t = tempfile::tempdir().unwrap();
        let _bin = TempBin::at(t.path());
        // A file where the trash folder would be made.
        fs::write(t.path().join("Trash"), "").unwrap();
        let base = t.path().join("archives");
        make_base(&base).unwrap();
        let dir = make_scratch(&base, "XXXXXX").unwrap();
        fill(&dir, Path::new("a.txt"), Holds::Edited, Mark::Recorded);
        for days in [2, 4] {
            sweep_at(&base, DAY, later(days * DAY)).unwrap();
            let kept = fs::read_to_string(dir.join("a.txt"));
            assert_eq!(kept.unwrap(), "mine");
        }
        assert!(record_of(&dir).exists(), "the record stays with the folder");
    }

    #[test]
    fn a_finished_folder_is_not_recorded_again() {
        let t = tempfile::tempdir().unwrap();
        let dir = make_scratch(t.path(), "XXXXXX").unwrap();
        fs::write(dir.join("a.txt"), "copy").unwrap();
        finish(&dir).unwrap();
        settled_clock();
        fs::write(dir.join("a.txt"), "mine").unwrap();
        let record = Wrote::of(&dir);
        finish(&dir).unwrap();
        assert_eq!(Wrote::of(&dir), record, "an edit is not taken for a copy");
    }

    #[test]
    fn a_record_reads_back_whole() {
        let t = tempfile::tempdir().unwrap();
        let dir = make_scratch(t.path(), "XXXXXX").unwrap();
        fs::create_dir_all(dir.join("folder a/b")).unwrap();
        for name in ["folder a/line\nbreak 1 2 3 4 5 6 7", "folder ", " 7"] {
            fs::write(dir.join(name), name).unwrap();
        }
        finish(&dir).unwrap();
        let mut wrote = Wrote::default();
        wrote.add(&dir, Path::new("")).unwrap();
        assert_eq!(wrote.0.len(), 5);
        assert_eq!(Wrote::of(&dir), Some(wrote));
    }
}
