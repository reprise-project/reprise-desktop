//! What tells a document program that another program changed its file since it was opened or
//! saved: the file's [`Stamp`] then, held against the file as it is [now](Seen::now).

use std::path::Path;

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

    /// Whether the file at `path`, there as `now`, is still the one stamped. A share numbers its files
    /// anew on a new connection and may round their times otherwise, so a file of the same size is
    /// read again, and only other bytes count as a change.
    pub fn holds(&self, path: &Path, now: Seen) -> bool {
        self.file == now
            || self.bytes.is_some_and(|b| {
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

impl Seen {
    pub fn of(m: &std::fs::Metadata) -> Seen {
        use std::os::unix::fs::MetadataExt;
        Seen { mtime: m.mtime(), mtime_nsec: m.mtime_nsec(), len: m.len(), ino: m.ino() }
    }

    /// The file at `path` as its server tells it now, None when it was removed. No answer, which on
    /// some shares looks like a removed file, is an error.
    pub fn now(path: &Path) -> std::io::Result<Option<Seen>> {
        if let Ok(m) = reprisefs::ops::stat_target_now(path) {
            return Ok(Some(Seen::of(&m)));
        }
        if let Some(silent) = reprisefs::netshare::silent(path) {
            return Err(silent);
        }
        // The share answers, perhaps only again.
        match reprisefs::ops::stat_target_now(path) {
            Ok(m) => Ok(Some(Seen::of(&m))),
            Err(e) => match e.kind() {
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory => Ok(None),
                _ => Err(e),
            },
        }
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

    fn holds(stamp: Stamp, path: &Path) -> bool {
        stamp.holds(path, Seen::now(path).unwrap().unwrap())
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
        let written = reprisefs::ops::write_document_stat(&path, b"ours").unwrap();
        rewrite(&path, b"hers", 1);
        let stamp = Stamp::from(Seen::of(&written.unwrap())).holding(b"ours");
        assert!(!holds(stamp, &path), "her write came right after ours");

        let before = Stamp::of(&path).unwrap();
        rewrite(&path, b"his!", 2);
        assert!(!holds(before.holding(b"hers"), &path));
        assert!(holds(before.holding(b"his!"), &path), "read after his write");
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
        let now = Seen::now(path).unwrap().unwrap();
        assert_eq!(now.len, 0);
        let stamp = Stamp::from(now).holding(&bytes);
        assert!(stamp.holds(path, now));
        let later = Seen { mtime: now.mtime + 1, ..now };
        assert!(stamp.holds(path, later), "the same bytes at another time");
        assert!(!Stamp::from(now).holding(b"other").holds(path, later));
    }
}
