//! What tells a document program that another program changed its file since it was opened or
//! saved: the file's [`Stamp`] then, held against the file as it is now
//! ([`reprisefs::ops::stat_there`]).

use reprisebus::mutex::lock;
use std::fs::Metadata;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// What a save checks its file against ([`Stamp::holds`]).
#[derive(Clone, Copy, Debug)]
pub struct Stamp {
    pub file: Seen,
    /// The bytes the document was read from or written as.
    pub bytes: Option<Held>,
}

/// A file's bytes, told by their number and hash. A drive's `stat` may give another length.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Held {
    pub len: u64,
    pub hash: u64,
}

/// A file as a `stat` tells it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Seen {
    pub mtime: i64,
    pub mtime_nsec: i64,
    pub len: u64,
    pub ino: u64,
    /// The file that really has the name ([`reprisefs::ops::listed_other`]): the rest is of the one
    /// that hides it. None where none does.
    pub listed: Option<u64>,
}

impl Stamp {
    /// The file `path` names, through a symlink, whose own times stay put when its target is
    /// rewritten. `None` when there is no file.
    pub fn of(path: &Path) -> Option<Stamp> {
        Some(Seen::of(&std::fs::metadata(path).ok()?).into())
    }

    /// This stamp of a file whose bytes are `bytes`. It has to be taken before they are read, or
    /// before the file written as them has its name: a change after it then leaves other times, and
    /// [`Stamp::holds`] compares the bytes.
    pub fn holding(self, bytes: &[u8]) -> Stamp {
        let held = Held { len: bytes.len() as u64, hash: hash(bytes) };
        Stamp { bytes: Some(held), ..self }
    }

    /// Whether `now`, the file at `path`, is the one stamped. A share may number and date its files
    /// anew, so the same bytes count too, but not those of a file that hides another.
    pub fn holds(&self, path: &Path, now: Seen) -> bool {
        self.file == now
            || now.listed.is_none()
                && self.bytes.is_some_and(|b| {
                    (now.len == self.file.len || now.len == b.len)
                        && reprisefs::ops::read_regular(path, now.len.max(b.len))
                            .is_ok_and(|now| hash(&now) == b.hash)
                })
    }
}

/// The file as it was seen, whatever it holds.
impl From<Seen> for Stamp {
    fn from(file: Seen) -> Stamp {
        Stamp { file, bytes: None }
    }
}

/// The last file that the saves of a window wrote, which a later save takes as unchanged too: the
/// window may have stopped waiting for the write, or a drive went once the new file had its name.
#[derive(Clone, Default)]
pub struct Wrote(Arc<Mutex<Option<(PathBuf, Stamp)>>>);

impl Wrote {
    /// [`reprisefs::ops::write_document`]. The stamp of the file written.
    pub fn write(
        &self,
        path: &Path,
        there: Option<&Metadata>,
        listed: Option<u64>,
        bytes: &[u8],
    ) -> std::io::Result<Option<Stamp>> {
        let written = reprisefs::ops::write_document(path, there, listed, bytes);
        let seen = written.as_ref().map_or(there, Option::as_ref);
        let stamp = seen.map(|m| Stamp::from(Seen::of(m)).holding(bytes));
        if let Some(stamp) = stamp {
            *lock(&self.0) = Some((path.to_path_buf(), stamp));
        }
        written.map(|_| stamp)
    }

    /// [`Stamp::holds`] of that file.
    pub fn holds(&self, path: &Path, now: Seen) -> bool {
        let wrote = lock(&self.0).clone();
        wrote.is_some_and(|(at, stamp)| at == path && stamp.holds(path, now))
    }

    /// Once the window read the file anew: what a save wrote before is a change like any other.
    pub fn forget(&self) {
        *lock(&self.0) = None;
    }
}

impl Seen {
    pub fn of(m: &Metadata) -> Seen {
        use std::os::unix::fs::MetadataExt;
        Seen {
            mtime: m.mtime(),
            mtime_nsec: m.mtime_nsec(),
            len: m.len(),
            ino: m.ino(),
            listed: None,
        }
    }

    /// The file at `path`, which [`reprisefs::ops::stat_there`] tells as `there`. Asks the drive.
    pub fn there(path: &Path, there: &Metadata) -> Seen {
        Seen { listed: reprisefs::ops::listed_other(path, there), ..Seen::of(there) }
    }
}

fn hash(bytes: &[u8]) -> u64 {
    use std::hash::Hasher;
    let mut h = std::hash::DefaultHasher::new();
    h.write(bytes);
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, SystemTime};

    fn now(path: &Path) -> Seen {
        Seen::of(&reprisefs::ops::stat_there(path).unwrap().unwrap())
    }

    fn holds(stamp: Stamp, path: &Path) -> bool {
        stamp.holds(path, now(path))
    }

    /// Rewrites `path` as another program does at `secs`.
    fn rewrite(path: &Path, bytes: &[u8], secs: u64) {
        std::fs::write(path, bytes).unwrap();
        let f = std::fs::File::options().write(true).open(path).unwrap();
        f.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(secs)).unwrap();
    }

    #[test]
    fn a_file_rewritten_between_its_stat_and_its_bytes_is_told_from_them() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.txt");
        let written = reprisefs::ops::write_document(&path, None, None, b"ours").unwrap();
        rewrite(&path, b"hers", 1);
        let stamp = Stamp::from(Seen::of(&written.unwrap())).holding(b"ours");
        assert!(!holds(stamp, &path), "her write came right after ours");

        let before = Stamp::of(&path).unwrap();
        rewrite(&path, b"his!", 2);
        assert!(!holds(before.holding(b"hers"), &path));
        assert!(holds(before.holding(b"his!"), &path), "read after his write");

        // Only listed: the bytes read are of the file that hides it.
        let hidden = Seen { listed: Some(7), ..now(&path) };
        assert!(!before.holding(b"his!").holds(&path, hidden));
        assert!(Stamp::from(hidden).holds(&path, hidden), "the one asked about");
    }

    #[test]
    fn a_write_that_failed_with_its_drive_is_told_by_the_bytes_it_may_have_left() {
        use reprisebus::testsession::TestDir as _;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.file("a.txt", b"old");
        let there = reprisefs::ops::stat_there(&path).unwrap();
        std::fs::remove_dir_all(dir.path()).unwrap();
        let wrote = Wrote::default();
        wrote.write(&path, there.as_ref(), None, b"new").unwrap_err();
        std::fs::create_dir(dir.path()).unwrap();
        for (left, ours) in [(b"new", true), (b"her", false), (b"new", true)] {
            rewrite(&path, left, 1);
            assert_eq!(wrote.holds(&path, now(&path)), ours);
        }
        wrote.forget();
        assert!(!wrote.holds(&path, now(&path)));
    }

    #[test]
    fn a_save_on_another_computer_is_seen_while_this_one_remembers_the_old_file() {
        use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
        if !reprisebus::testsession::alone_with_mounts() {
            return;
        }
        let t = tempfile::tempdir().unwrap();
        let (share, link) = (t.path().join("share"), t.path().join("link.txt"));
        std::fs::create_dir(&share).unwrap();
        std::os::unix::fs::symlink("share/a.txt", &link).unwrap();
        let len = std::sync::Arc::new(AtomicU64::new(3));
        let _share = reprisebus::testsession::StoppedMount::remembered(&share, len.clone());
        for path in [share.join("a.txt"), link] {
            let before = Stamp::of(&path).unwrap();
            assert!(holds(before, &path), "{}", path.display());
            len.fetch_add(1, Relaxed);
            assert_eq!(Stamp::of(&path).unwrap().file, before.file, "from memory");
            assert!(!holds(before, &path), "{}", path.display());
        }
    }

    #[test]
    fn a_file_whose_stat_gives_another_length_than_it_holds_is_unchanged() {
        // procfs says 0 bytes.
        let path = Path::new("/proc/version");
        let bytes = std::fs::read(path).unwrap();
        let now = now(path);
        assert_eq!(now.len, 0);
        let stamp = Stamp::from(now).holding(&bytes);
        assert!(stamp.holds(path, now));
        let later = Seen { mtime: now.mtime + 1, ..now };
        assert!(stamp.holds(path, later), "the same bytes at another time");
        assert!(!Stamp::from(now).holding(b"other").holds(path, later));
    }
}
