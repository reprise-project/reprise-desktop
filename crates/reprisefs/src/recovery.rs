//! Recovery files: unsaved work a program's `emergency` leaves in its folder under
//! `$XDG_STATE_HOME/reprise`, named `recovery-<pid>-<stem>.<ext>`, for its next start to offer.

use std::path::{Path, PathBuf};

const PREFIX: &str = "recovery-";

/// `$XDG_STATE_HOME/reprise/<program>`.
pub fn dir(program: &str) -> Option<PathBuf> {
    Some(reprisexdg::state_home()?.join("reprise").join(program))
}

/// Writes `bytes` to `recovery-<pid>-<stem>.<ext>` in `dir`, made 0700 if missing, `stem` cut so
/// the name fits `NAME_MAX`.
pub fn write(
    dir: &Path,
    pid: u32,
    stem: &str,
    ext: &str,
    bytes: &[u8],
) -> std::io::Result<PathBuf> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    let around = format!("{PREFIX}{pid}-.{ext}").len();
    let room = crate::names::NAME_MAX.saturating_sub(around);
    let stem = crate::names::cut_str(stem, room);
    let path = dir.join(format!("{PREFIX}{pid}-{stem}.{ext}"));
    // A name left beside a Recycle Bin copy shares its inode, which a write in place would change.
    if std::fs::symlink_metadata(&path).is_ok_and(|m| std::os::unix::fs::MetadataExt::nlink(&m) > 1)
    {
        drop_strays(dir, &path);
        std::fs::remove_file(&path)?;
    }
    crate::ops::write_document(&path, bytes)?;
    Ok(path)
}

/// The stem a recovery file was written under: `notes` for `recovery-42-notes.txt`.
pub fn stem(path: &Path) -> Option<&str> {
    let rest = path.file_name()?.to_str()?.strip_prefix(PREFIX)?;
    let (pid, rest) = rest.split_once('-')?;
    if pid.is_empty() || !pid.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(rest.rsplit_once('.').map_or(rest, |(stem, _)| stem))
}

/// The recovery files in `dir` ending in `.<ext>`, by name. A link a crash left beside one
/// mid-decline ([`trash_named`]) is removed.
pub fn found(dir: &Path, ext: &str) -> Vec<PathBuf> {
    let found = listed(dir, ext);
    for file in &found {
        drop_strays(dir, file);
    }
    found
}

/// The recovery files in `dir` ending in `.<ext>` that no other running instance holds, by name,
/// each claimed ([`claim`]); a link a crash left beside one mid-decline is removed.
pub fn claim_found(dir: &Path, ext: &str) -> Vec<Claim> {
    let claims: Vec<Claim> = listed(dir, ext).iter().filter_map(|f| claim(f)).collect();
    for c in &claims {
        drop_strays(dir, &c.path);
    }
    claims
}

fn listed(dir: &Path, ext: &str) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let suffix = format!(".{ext}");
    let mut found: Vec<PathBuf> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(PREFIX) && n.ends_with(&suffix))
        })
        .collect();
    found.sort();
    found
}

/// A recovery file one instance offers or holds open: an exclusive `flock` on it, let go when
/// the last clone drops or the process ends, however it ends. Claims are equal by path.
#[derive(Clone, Debug)]
pub struct Claim {
    path: PathBuf,
    _lock: Option<std::sync::Arc<crate::flock::Locked>>,
}

impl Claim {
    /// A claim on `file` that holds no lock, for a file this instance was handed by name.
    pub fn unlocked(file: &Path) -> Claim {
        Claim {
            path: file.to_path_buf(),
            _lock: None,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl PartialEq for Claim {
    fn eq(&self, other: &Claim) -> bool {
        self.path == other.path
    }
}

impl Eq for Claim {}

/// Claims recovery file `file`, never through a link; None while another claim holds it or once
/// it is gone. A file that takes no lock (a filesystem without `flock`) is claimed unlocked, so
/// it is still offered.
pub fn claim(file: &Path) -> Option<Claim> {
    use std::os::unix::fs::MetadataExt;
    let open = crate::ops::open_regular_nofollow(file).ok()?;
    let lock = match crate::flock::Locked::try_new(open, libc::LOCK_EX) {
        Ok(lock) => lock,
        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return None,
        Err(e) => {
            log::info!("{} is offered unclaimed: {e}", file.display());
            return Some(Claim::unlocked(file));
        }
    };
    // A holder can bin the file and let go between the open and the lock: then the lock is on
    // an inode the name no longer holds.
    let held = lock.metadata().ok()?;
    let named = file.symlink_metadata().ok()?;
    ((held.dev(), held.ino()) == (named.dev(), named.ino())).then(|| Claim {
        path: file.to_path_buf(),
        _lock: Some(std::sync::Arc::new(lock)),
    })
}

/// Removes the names in `dir` other than recovery files that are hard links to `file`: only
/// [`trash_named`] makes those in a program's private folder. Links are never followed. Without
/// a [`Claim`], a second instance starting mid-decline can remove the link first; that decline
/// then fails and the file is offered again.
fn drop_strays(dir: &Path, file: &Path) {
    use std::os::unix::fs::MetadataExt;
    let Ok(meta) = file.symlink_metadata() else {
        return;
    };
    if meta.nlink() < 2 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let recovery = e
            .file_name()
            .to_str()
            .is_some_and(|n| n.starts_with(PREFIX));
        let linked = (e.metadata().ok())
            .is_some_and(|m| m.is_file() && (m.dev(), m.ino()) == (meta.dev(), meta.ino()));
        if !recovery && linked {
            let path = e.path();
            if let Err(err) = std::fs::remove_file(&path) {
                log::warn!("{} stays: {err}", path.display());
            }
        }
    }
}

/// When the work in `file` was kept, `2026-11-26 14.05` in local time: what tells one Untitled
/// recovery file from another.
pub fn kept_at(file: &Path) -> String {
    let kept = (file.symlink_metadata().and_then(|m| m.modified()).ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs() as i64);
    crate::locale::strftime(&crate::locale::localtime(kept), c"%Y-%m-%d %H.%M")
}

/// The name a declined recovery file takes in the Recycle Bin before its program's "(recovered)":
/// its document's, and for one named `untitled` that word and when its work was kept
/// ([`kept_at`]).
pub fn binned_name(file: &Path, untitled: &str) -> String {
    match stem(file) {
        Some(stem) if stem != untitled => stem.to_string(),
        _ => format!("{untitled} {}", kept_at(file)),
    }
}

/// Sends a declined recovery file to the Recycle Bin as `name` with its extension, or deletes it
/// on a drive set to remove files immediately; one already gone counts as declined. One that can
/// go neither way stays under its recovery name, for the next start to offer again, and the error
/// says why. One the bin took but whose recovery name could not be removed stays too, sharing the
/// binned file's inode, and counts as recycled.
pub fn recycle(file: &Path, name: &str) -> std::io::Result<()> {
    let binned = || {
        let bins = crate::trash::Bins::system().ok_or_else(crate::trash::NoTrash::error)?;
        match bins.fate(file) {
            crate::bincap::Fate::RemoveImmediately => std::fs::remove_file(file),
            _ => trash_named(&bins, file, name),
        }
    };
    binned()
        .or_else(|e| gone(file, e))
        .inspect_err(|e| log::warn!("{} is kept: {e}", file.display()))
}

/// A file another instance took meanwhile is as declined as one binned.
fn gone(file: &Path, e: std::io::Error) -> std::io::Result<()> {
    match file.symlink_metadata() {
        Err(m) if m.kind() == std::io::ErrorKind::NotFound => {
            log::info!("{} went before its decline", file.display());
            Ok(())
        }
        _ => Err(e),
    }
}

/// Trashed through a hard link named `name` beside it, so the Recycle Bin shows that name; the
/// recovery name goes only once the bin holds the file, so a refused trash or a crash between
/// the two leaves it to be offered again. A link a crash left from an earlier try is replaced.
fn trash_named(bins: &crate::trash::Bins, file: &Path, name: &str) -> std::io::Result<()> {
    let named = match file.extension() {
        Some(ext) => file.with_file_name(format!("{name}.{}", ext.to_string_lossy())),
        None => file.with_file_name(name),
    };
    if named != file && same_file(file, &named) {
        std::fs::remove_file(&named)?;
    }
    if std::fs::hard_link(file, &named).is_err() {
        return bins.trash(file).map(drop);
    }
    match bins.trash(&named) {
        Ok(_) => {
            if let Err(e) = std::fs::remove_file(file) {
                log::warn!(
                    "{} is in the Recycle Bin but stays here: {e}",
                    file.display()
                );
            }
            Ok(())
        }
        Err(e) => {
            let _ = std::fs::remove_file(&named);
            Err(e)
        }
    }
}

fn same_file(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (a.symlink_metadata(), b.symlink_metadata()) {
        (Ok(a), Ok(b)) => (a.dev(), a.ino()) == (b.dev(), b.ino()),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_written_is_found_by_its_extension_in_a_private_folder() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("reprise").join("paint");
        let kept = write(&dir, 42, "Untitled", "png", b"picture").unwrap();
        assert_eq!(kept, dir.join("recovery-42-Untitled.png"));
        std::fs::write(dir.join("recovery-43-notes.txt"), "text").unwrap();
        std::fs::write(dir.join("Untitled.png"), "not a recovery file").unwrap();
        assert_eq!(found(&dir, "png"), [kept]);
        let mode = std::fs::metadata(&dir).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }

    #[test]
    fn a_long_stem_is_cut_so_the_recovery_file_name_fits_255_bytes() {
        let tmp = tempfile::tempdir().unwrap();
        for long in ["a".repeat(250), "日".repeat(83)] {
            let kept = write(tmp.path(), 4_194_304, &long, "txt", b"text")
                .unwrap_or_else(|e| panic!("{} bytes: {e}", long.len()));
            let name = kept.file_name().unwrap().to_str().unwrap();
            assert!(name.len() <= 255, "{} bytes", name.len());
            let cut = stem(&kept).expect("a recovery file");
            assert!(!cut.is_empty() && long.starts_with(cut), "{cut}");
            assert_eq!(std::fs::read(&kept).unwrap(), b"text");
        }
    }

    #[test]
    fn a_link_left_by_a_crash_mid_decline_is_replaced_and_the_file_binned_under_its_name() {
        let tmp = tempfile::tempdir().unwrap();
        let _bin = crate::trash::TempBin::at(tmp.path());
        let file = write(&tmp.path().join("paint"), 42, "cat", "png", b"picture").unwrap();
        let stray = file.with_file_name("cat (recovered).png");
        std::fs::hard_link(&file, &stray).unwrap();
        recycle(&file, "cat (recovered)").unwrap();
        assert!(!file.exists());
        assert!(!stray.exists(), "the stray link went to the bin");
        let binned = tmp.path().join("Trash/files/cat (recovered).png");
        assert_eq!(std::fs::read(binned).unwrap(), b"picture");
    }

    #[test]
    fn a_rewrite_of_a_name_left_beside_a_binned_copy_leaves_the_copy_alone() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("paint");
        let file = write(&dir, 42, "cat", "png", b"picture").unwrap();
        let binned = tmp.path().join("binned.png");
        std::fs::hard_link(&file, &binned).unwrap();
        write(&dir, 42, "cat", "png", b"newer").unwrap();
        assert_eq!(std::fs::read(&binned).unwrap(), b"picture");
        assert_eq!(std::fs::read(&file).unwrap(), b"newer");
    }

    #[test]
    fn a_link_left_by_a_crash_mid_decline_goes_when_the_files_are_found_or_rewritten() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("paint");
        let file = write(&dir, 42, "cat", "png", b"picture").unwrap();
        let stray = dir.join("cat (recovered).png");
        let other = dir.join("dog (recovered).png");
        std::fs::hard_link(&file, &stray).unwrap();
        std::fs::write(&other, b"other").unwrap();
        assert_eq!(found(&dir, "png"), std::slice::from_ref(&file));
        assert!(!stray.exists(), "found removes the stray link");
        assert_eq!(std::fs::read(&file).unwrap(), b"picture");
        assert_eq!(
            std::fs::read(&other).unwrap(),
            b"other",
            "an unlinked file stays"
        );

        std::fs::hard_link(&file, &stray).unwrap();
        write(&dir, 42, "cat", "png", b"newer").unwrap();
        assert!(!stray.exists(), "a rewrite removes the stray link");
        assert_eq!(std::fs::read(&file).unwrap(), b"newer");
    }

    #[test]
    fn a_claimed_file_is_found_by_no_second_claim_until_the_first_drops() {
        let tmp = tempfile::tempdir().unwrap();
        let file = write(tmp.path(), 42, "cat", "png", b"picture").unwrap();
        let first = claim_found(tmp.path(), "png");
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].path(), file);
        assert!(claim_found(tmp.path(), "png").is_empty());
        assert!(claim(&file).is_none());
        drop(first);
        assert_eq!(claim_found(tmp.path(), "png").len(), 1);
    }

    #[test]
    fn a_claim_whose_process_ended_is_taken_over() {
        struct Killed(std::process::Child);
        impl Drop for Killed {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let tmp = tempfile::tempdir().unwrap();
        let file = write(tmp.path(), 42, "cat", "png", b"picture").unwrap();
        let lock = std::fs::File::open(&file).unwrap();
        lock.try_lock().unwrap();
        // The command, and with it this process's copy of the file, drops with the statement.
        let holder = Killed(
            std::process::Command::new("sleep")
                .arg("600")
                .stdin(lock)
                .spawn()
                .unwrap(),
        );
        assert!(claim(&file).is_none(), "the holder's process still runs");
        drop(holder);
        // A test forked meanwhile can share the holder's file for a few milliseconds.
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while claim(&file).is_none() {
            assert!(
                std::time::Instant::now() < until,
                "the claim was never free"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    #[test]
    fn a_file_gone_before_its_decline_counts_as_declined() {
        let tmp = tempfile::tempdir().unwrap();
        let _bin = crate::trash::TempBin::at(tmp.path());
        let file = write(&tmp.path().join("paint"), 42, "cat", "png", b"picture").unwrap();
        std::fs::remove_file(&file).unwrap();
        assert!(recycle(&file, "cat (recovered)").is_ok());
        assert!(claim(&file).is_none());
    }

    #[test]
    fn a_file_of_the_same_name_beside_it_is_not_taken_for_a_stray_link() {
        let tmp = tempfile::tempdir().unwrap();
        let _bin = crate::trash::TempBin::at(tmp.path());
        let file = write(&tmp.path().join("paint"), 42, "cat", "png", b"picture").unwrap();
        let other = file.with_file_name("cat (recovered).png");
        std::fs::write(&other, b"other").unwrap();
        recycle(&file, "cat (recovered)").unwrap();
        assert_eq!(std::fs::read(&other).unwrap(), b"other");
    }

    #[test]
    fn a_declined_file_goes_to_the_recycle_bin_under_its_name() {
        let tmp = tempfile::tempdir().unwrap();
        let _bin = crate::trash::TempBin::at(tmp.path());
        let file = write(&tmp.path().join("paint"), 42, "cat", "png", b"picture").unwrap();
        recycle(&file, "cat (recovered)").unwrap();
        assert!(!file.exists());
        let binned = tmp.path().join("Trash/files/cat (recovered).png");
        assert_eq!(std::fs::read(binned).unwrap(), b"picture");
    }

    #[test]
    fn a_declined_file_the_bin_refuses_stays_under_its_recovery_name() {
        let tmp = tempfile::tempdir().unwrap();
        let _bin = crate::trash::TempBin::at(tmp.path());
        std::fs::write(tmp.path().join("Trash"), "a file where the bin would be").unwrap();
        let dir = tmp.path().join("paint");
        let file = write(&dir, 42, "cat", "png", b"picture").unwrap();
        assert!(recycle(&file, "cat (recovered)").is_err());
        let left: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        assert_eq!(
            left,
            std::slice::from_ref(&file),
            "nothing but the recovery file"
        );
        assert_eq!(std::fs::read(&file).unwrap(), b"picture");
    }

    #[test]
    fn an_untitled_file_is_binned_with_the_time_it_was_kept() {
        let tmp = tempfile::tempdir().unwrap();
        let file = write(tmp.path(), 42, "Untitled", "png", b"picture").unwrap();
        let named = write(tmp.path(), 43, "cat", "png", b"picture").unwrap();
        assert_eq!(
            binned_name(&file, "Untitled"),
            format!("Untitled {}", kept_at(&file))
        );
        assert_eq!(kept_at(&file).len(), "2026-11-26 14.05".len());
        assert_eq!(binned_name(&named, "Untitled"), "cat");
    }

    #[test]
    fn a_recovery_file_gives_back_its_stem() {
        let stem =
            |name: &str| stem(Path::new("/state/notepad").join(name).as_path()).map(String::from);
        assert_eq!(
            stem("recovery-42-my-notes.v2.txt").as_deref(),
            Some("my-notes.v2")
        );
        assert_eq!(
            stem("recovery-42-Untitled.png").as_deref(),
            Some("Untitled")
        );
        assert_eq!(stem("recovery-x-notes.txt"), None);
        assert_eq!(stem("notes.txt"), None);
    }
}
