//! Unsaved work a program keeps ([`keep`]) under `$XDG_STATE_HOME/reprise`, named
//! `recovery-<number>-<stem>.<ext>`, for its next start to offer. Work that could be read there
//! once its encrypted drive is locked lies [`beside`] its document, and a link here leads to it.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

const PREFIX: &str = "recovery-";
/// The xattr that holds what [`keep`] was given as `origin`.
const ORIGIN: &str = "user.reprise.recovery";
/// The xattr of work in memory: its file in the folder [`keep`] was given as `beside`.
const DRIVE: &str = "user.reprise.recovery.drive";
/// How long the temp file of a write no process finished stays: far longer than any write takes.
const TEMP_LEFT: std::time::Duration = std::time::Duration::from_secs(60 * 60);

pub fn dir(program: &str) -> Option<PathBuf> {
    Some(reprisexdg::state_home()?.join("reprise").join(program))
}

/// The folder of `file`, or of its archive, when the state folder may keep nothing of it. The job
/// that reads or writes `file` asks: its drive may not answer later.
pub fn beside(file: &Path) -> Option<PathBuf> {
    let real = |p: &Path| crate::ops::real_path(p).unwrap_or_else(|_| p.to_path_buf());
    let file = real(&std::path::absolute(file).ok()?);
    // A file that is not there yet will be as its folder is.
    let there = if file.exists() { &*file } else { file.parent()? };
    if !private(there) {
        return None;
    }
    let held = crate::archivecopy::origin(&file).map_or(file, |archive| real(&archive));
    held.parent().map(Path::to_path_buf)
}

/// Whether the state folder may keep nothing of what is at `path`. False once its drive went, also
/// for the folder on plain storage that may be left there.
pub fn private(path: &Path) -> bool {
    let state = reprisexdg::state_home().unwrap_or_default();
    (std::fs::metadata(path)).is_ok_and(|meta| !crate::thumbnails::may_keep(path, &meta, &state))
}

/// Writes over the file `held` claims, or a new one that is claimed before it has its name, so no
/// other instance is offered it. `origin` names the document; a drive without xattrs loses it.
pub fn keep(
    dir: &Path,
    beside: Option<&Path>,
    stem: &str,
    ext: &str,
    bytes: &[u8],
    origin: Option<&[u8]>,
    held: Option<&Claim>,
) -> std::io::Result<Claim> {
    use std::io::Write;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    // A pid comes again after a restart, and the file kept under it may still be there.
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let number = format!("{}{:019}", std::process::id(), now.unwrap_or_default().as_nanos());
    let path = named(dir, &number, stem, ext);
    let drive = (held.and_then(Claim::on_drive))
        .or_else(|| beside.map(|folder| folder.join(hidden(&path))));
    let mut lock = None;
    let mut put = |at: &Path| {
        // Others may write in a document's folder: what they put in the file's place is replaced,
        // never written through.
        let private = std::fs::Permissions::from_mode(0o600);
        crate::ops::write_beside_open(at, Some(private), |f| {
            let locked = f.try_clone();
            lock = locked.and_then(|f| crate::flock::Locked::try_new(f, libc::LOCK_EX)).ok();
            if let Some(origin) = origin {
                note(f, ORIGIN, origin);
            }
            if let Some(drive) = drive.as_ref().filter(|_| in_memory(at)) {
                note(f, DRIVE, drive.as_os_str().as_bytes());
            }
            f.write_all(bytes)
        })
    };
    // Never made anew where it was: a drive that went leaves plain storage at its place.
    let held = held.filter(|c| c.at.exists() && (c.lock.is_some() || claim(&c.path).is_some()));
    // Work in memory goes to its drive again once that is there.
    let back = held.zip(beside).filter(|(c, folder)| in_memory(&c.at) && private(folder));
    let over = match back {
        Some((memory, folder)) => memory.left_on_drive(folder),
        None => held.cloned(),
    };
    let wrote = over.map(|over| put(&over.at).map(|()| over));
    let kept = match (wrote, beside) {
        (Some(Ok(over)), _) => over,
        (Some(Err(e)), None) => return Err(e),
        (None, None) => put(&path).map(|()| Claim { at: path.clone(), path, lock: None })?,
        (_, Some(folder)) => {
            let at = put_apart(&path, folder, bytes.len() as u64, put)?;
            Claim { path, at, lock: None }
        }
    };
    // Only here, with the work synced in its other place.
    if let Some((memory, _)) = back
        && let Err(e) = remove(&memory.path)
    {
        log::warn!("{} stays: {e}", memory.path.display());
    }
    Ok(Claim { lock: lock.map(std::sync::Arc::new), ..kept })
}

/// Where `put` wrote a hidden file that `path` is a link to: in `folder`, or in memory while that
/// is on plain storage or refuses the file.
fn put_apart(
    path: &Path,
    folder: &Path,
    size: u64,
    mut put: impl FnMut(&Path) -> std::io::Result<()>,
) -> std::io::Result<PathBuf> {
    let memory = reprisexdg::runtime_dir()
        .filter(|dir| crate::archive::room(dir).is_none_or(|(room, _)| size <= room));
    let mut failed = std::io::ErrorKind::StorageFull.into();
    for folder in private(folder).then(|| folder.to_path_buf()).into_iter().chain(memory) {
        let at = folder.join(hidden(path));
        std::os::unix::fs::symlink(&at, path)?;
        match put(&at) {
            Ok(()) => {
                // Without its link the work is offered to nobody after a power cut.
                let _ = std::fs::File::open(path.parent().unwrap_or(path)).map(|d| d.sync_all());
                return Ok(at);
            }
            Err(e) => failed = e,
        }
        for left in [&*at, path] {
            let _ = std::fs::remove_file(left);
        }
    }
    Err(failed)
}

/// Where the work of recovery file `file` is: there, or where the link that [`keep`] made leads. A
/// link of another make is never followed.
pub fn at(file: &Path) -> PathBuf {
    let own = |to: &PathBuf| to.file_name() == Some(&hidden(file));
    std::fs::read_link(file).ok().filter(own).unwrap_or_else(|| file.to_path_buf())
}

fn in_memory(at: &Path) -> bool {
    reprisexdg::runtime_dir().is_some_and(|memory| at.parent() == Some(&*memory))
}

fn hidden(file: &Path) -> OsString {
    let mut name = OsString::from(".");
    name.push(file.file_name().unwrap_or_default());
    name
}

fn note(f: &std::fs::File, name: &str, value: &[u8]) {
    use std::os::fd::AsRawFd;
    let name = std::ffi::CString::new(name).expect("no NUL in it");
    // SAFETY: the fd is open, `name` is NUL-terminated and `value` is valid for its length.
    let set = unsafe {
        libc::fsetxattr(f.as_raw_fd(), name.as_ptr(), value.as_ptr().cast(), value.len(), 0)
    };
    if set != 0 {
        let e = std::io::Error::last_os_error();
        log::info!("a recovery file does not say what it belongs to: {e}");
    }
}

/// What [`keep`] was told of the document the work in recovery file `file` belongs to, or what
/// others who may write in that document's folder say ([`may_be_of`]).
pub fn origin(file: &Path) -> Option<Vec<u8>> {
    crate::meta::get_bytes(file, ORIGIN).ok().flatten()
}

/// Whether the work in recovery file `file` may be that of `document`: work in a document's folder
/// only of one whose work goes there. Asks the document's drive.
pub fn may_be_of(file: &Path, document: &Path) -> bool {
    let at = at(file);
    at == file || in_memory(&at) || beside(document).as_deref() == at.parent()
}

fn named(dir: &Path, number: &str, stem: &str, ext: &str) -> PathBuf {
    let around = format!(".{PREFIX}{number}-.{ext}").len();
    let room = crate::names::NAME_MAX.saturating_sub(around);
    let stem = crate::names::cut_str(stem, room);
    dir.join(format!("{PREFIX}{number}-{stem}.{ext}"))
}

/// The stem a recovery file was written under: `notes` for `recovery-42-notes.txt`, empty for work
/// of no file, as the next start may name that in another language.
pub fn stem(path: &Path) -> Option<&str> {
    let rest = path.file_name()?.to_str()?.strip_prefix(PREFIX)?;
    let (pid, rest) = rest.split_once('-')?;
    if pid.is_empty() || !pid.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(rest.rsplit_once('.').map_or(rest, |(stem, _)| stem))
}

/// The recovery files in `dir` by name, less those another running instance holds, each claimed
/// ([`claim`]).
pub fn claim_found(dir: &Path, ext: &str) -> Vec<Claim> {
    found(dir, ext).iter().filter_map(|f| claim(f)).collect()
}

/// Removes from `dir` the temp files that nothing wrote to for [`TEMP_LEFT`], and the links to work
/// in memory that ended with its session.
fn drop_left(dir: &Path) {
    let start = format!(".{PREFIX}");
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let temp =
            e.file_name().to_str().is_some_and(|n| n.starts_with(&start) && n.ends_with(".tmp"));
        let left = || {
            let written = e.metadata().and_then(|m| m.modified()).ok()?;
            Some(written.elapsed().ok()? > TEMP_LEFT)
        };
        let ended = || {
            let at = at(&e.path());
            in_memory(&at) && !at.exists()
        };
        if (temp && left() == Some(true) || ended())
            && let Err(err) = std::fs::remove_file(e.path())
        {
            log::warn!("{} stays: {err}", e.path().display());
        }
    }
}

/// The recovery files in `dir` by name, those that another instance holds too.
pub fn found(dir: &Path, ext: &str) -> Vec<PathBuf> {
    drop_left(dir);
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let suffix = format!(".{ext}");
    let mut found: Vec<PathBuf> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file() || t.is_symlink()))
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
    at: PathBuf,
    lock: Option<std::sync::Arc<crate::flock::Locked>>,
}

impl Claim {
    /// A claim on `file` that holds no lock, for a file this instance was handed by name.
    pub fn unlocked(file: &Path) -> Claim {
        Claim { path: file.to_path_buf(), at: at(file), lock: None }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// What [`beside`] said of the document the work belongs to, for its next [`keep`].
    pub fn beside(&self) -> Option<PathBuf> {
        self.on_drive()?.parent().map(Path::to_path_buf)
    }

    /// The file beside the document: that of the work or, for work in memory, the one it was in
    /// before or would have been in.
    fn on_drive(&self) -> Option<PathBuf> {
        use std::os::unix::ffi::OsStringExt;
        let noted = in_memory(&self.at).then(|| crate::meta::get_bytes(&self.at, DRIVE).ok());
        let noted = noted.flatten().flatten().map(|at| OsString::from_vec(at).into());
        noted.or_else(|| (self.at != self.path).then(|| self.at.clone()))
    }

    /// The older file that the drive with `folder` still has of this work in memory, unless
    /// another instance took it.
    fn left_on_drive(&self, folder: &Path) -> Option<Claim> {
        let at = self.on_drive()?;
        let link = at.file_name()?.to_str()?.strip_prefix('.')?;
        claim(&self.path.with_file_name(link)).filter(|c| c.at.parent() == Some(folder))
    }

    /// Whether the next session finds the work for sure: memory ends with this one, and a renamed
    /// folder or another mount point hides what is beside its document.
    pub fn lasts(&self) -> bool {
        self.at == self.path && self.path.exists()
    }
}

impl PartialEq for Claim {
    fn eq(&self, other: &Claim) -> bool {
        self.path == other.path
    }
}

impl Eq for Claim {}

/// Removes recovery file `file` for good: a power cut soon after does not bring it back.
pub fn remove(file: &Path) -> std::io::Result<()> {
    let at = at(file);
    if at != file {
        remove(&at)?;
    }
    std::fs::remove_file(file)?;
    std::fs::File::open(file.parent().unwrap_or(file))?.sync_all()
}

/// None while another claim holds it, once it is gone or while its drive is locked. On a filesystem
/// without `flock` it is claimed unlocked, so it is still offered.
pub fn claim(file: &Path) -> Option<Claim> {
    use std::os::unix::fs::MetadataExt;
    // On a network mount an exclusive lock asks for a file open for writing.
    let at = at(file);
    let open = crate::ops::open_regular_nofollow_as(&at, true)
        .or_else(|_| crate::ops::open_regular_nofollow(&at))
        .ok()?;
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
    let named = at.symlink_metadata().ok()?;
    ((held.dev(), held.ino()) == (named.dev(), named.ino())).then(|| Claim {
        path: file.to_path_buf(),
        at,
        lock: Some(std::sync::Arc::new(lock)),
    })
}

/// When the work was kept, `2026-11-26 14.05` in local time, to tell one Untitled from another.
pub fn kept_at(file: &Path) -> String {
    let kept = (file.metadata().and_then(|m| m.modified()).ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs() as i64);
    crate::locale::strftime(&crate::locale::localtime(kept), c"%Y-%m-%d %H.%M")
}

/// Its name in the Recycle Bin before the program's "(recovered)": its document's, or `untitled`
/// and when its work was kept ([`kept_at`]).
pub fn binned_name(file: &Path, untitled: &str) -> String {
    match stem(file) {
        Some(stem) if !stem.is_empty() => stem.to_string(),
        _ => format!("{untitled} {}", kept_at(file)),
    }
}

/// Sends a declined file to the Recycle Bin as `name`, making no room there; in memory, and on a
/// drive set to remove files immediately, it is deleted. One already gone counts as declined.
pub fn recycle(file: &Path, name: &str) -> std::io::Result<()> {
    use std::os::fd::AsFd;
    use std::os::unix::fs::MetadataExt;
    let at = at(file);
    let binned = || {
        let bins = crate::trash::Bins::system().ok_or_else(crate::trash::no_trash)?;
        if in_memory(&at) || bins.fate(&at) == crate::bincap::Fate::RemoveImmediately {
            return std::fs::remove_file(&at);
        }
        let ext = file.extension().unwrap_or_default().to_string_lossy();
        let (dir, item) = crate::ops::parent_and_name(&at)?;
        let m = at.symlink_metadata()?;
        let shown = at.with_file_name(format!("{name}.{ext}"));
        bins.trash_as((dir.as_fd(), &item), &shown, (m.dev(), m.ino())).map(drop)
    };
    binned()
        .or_else(|e| gone(&at, e))
        .and_then(|()| if at == file { Ok(()) } else { std::fs::remove_file(file) })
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

#[cfg(test)]
mod tests {
    use super::*;
    use reprisebus::testsession::TestDir as _;
    use std::os::unix::fs::PermissionsExt;

    fn kept(dir: &Path, beside: Option<&Path>, bytes: &[u8], held: Option<&Claim>) -> Claim {
        keep(dir, beside, "notes", "txt", bytes, None, held).unwrap()
    }

    #[test]
    fn recovery_files_are_found_by_their_extension() {
        let tmp = tempfile::tempdir().unwrap();
        let picture = tmp.file("recovery-42-Untitled.png", b"picture");
        tmp.file("recovery-43-notes.txt", b"text");
        tmp.file("Untitled.png", b"not a recovery file");
        assert_eq!(claim_found(tmp.path(), "png"), [Claim::unlocked(&picture)]);
    }

    #[test]
    fn a_long_stem_is_cut_so_the_recovery_file_name_fits_255_bytes() {
        let tmp = tempfile::tempdir().unwrap();
        let vault = vault("long");
        for long in ["a".repeat(250), "日".repeat(83)] {
            let kept = keep(tmp.path(), Some(&vault), &long, "txt", b"text", None, None);
            let kept = kept.unwrap_or_else(|e| panic!("{} bytes: {e}", long.len()));
            assert_eq!(kept.at.parent(), Some(&*vault), "{} bytes", long.len());
            let cut = stem(kept.path()).expect("a recovery file");
            assert!(!cut.is_empty() && long.starts_with(cut), "{cut}");
            assert_eq!(std::fs::read(kept.path()).unwrap(), b"text");
        }
    }

    /// A folder that counts as one on an encrypted drive: what comes out of an archive on one lies
    /// in such folders.
    fn vault(name: &str) -> PathBuf {
        reprisexdg::runtime_dir().unwrap().folder("reprise-archives").folder(name)
    }

    fn files_in(dir: &Path) -> usize {
        std::fs::read_dir(dir).unwrap().filter(|e| e.as_ref().unwrap().path().is_file()).count()
    }

    #[test]
    fn the_folder_of_a_document_on_an_encrypted_drive_gets_its_recovery_file() {
        let tmp = tempfile::tempdir().unwrap();
        let own = vault("own");
        let (plain, there) = (tmp.file("notes.txt", "text"), own.file("notes.txt", "text"));
        let link = tmp.path().join("link.txt");
        std::os::unix::fs::symlink(&there, &link).unwrap();
        let copy = vault("copies").file("notes.txt", "text");
        crate::archivecopy::set_origin(&copy, &tmp.path().join("a.zip"), Path::new("notes.txt"))
            .unwrap();
        for (document, folder) in [
            (&plain, None),
            (&there, Some(&*own)),
            (&own.join("not there yet.txt"), Some(&*own)),
            (&link, Some(&*own)),
            (&copy, Some(tmp.path())),
        ] {
            assert_eq!(beside(document).as_deref(), folder, "{}", document.display());
        }
    }

    #[test]
    fn work_beside_its_document_is_offered_removed_and_declined_through_its_link() {
        let tmp = tempfile::tempdir().unwrap();
        let _bin = crate::trash::TempBin::at(tmp.path());
        let (dir, vault) = (tmp.path().join("state"), vault("offered"));
        let first = kept(&dir, Some(&vault), b"one", None);
        assert!(claim_found(&dir, "txt").is_empty(), "its writer still runs");
        assert_eq!(first.beside().as_ref(), Some(&vault));
        let again = kept(&dir, Some(&vault), b"two", Some(&first));
        assert_eq!((&again, files_in(&vault)), (&first, 1));
        assert!(again.path().is_symlink() && !again.lasts());
        let mode = std::fs::metadata(again.path()).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        // Another program with this folder puts a link there.
        let other = tmp.file("other.txt", "other");
        std::fs::remove_file(&again.at).unwrap();
        std::os::unix::fs::symlink(&other, &again.at).unwrap();
        let again = kept(&dir, Some(&vault), b"two", Some(&again));
        assert_eq!(std::fs::read(&other).unwrap(), b"other");
        assert!(!again.at.is_symlink());
        // A file that takes no write any more, as on a full drive.
        std::fs::remove_file(&again.at).unwrap();
        std::fs::create_dir(&again.at).unwrap();
        let other = kept(&dir, Some(&vault), b"two", Some(&again));
        std::fs::remove_dir(&again.at).unwrap();
        std::fs::remove_file(again.path()).unwrap();
        drop((first, again, other));
        let offered = claim_found(&dir, "txt");
        assert_eq!(std::fs::read(offered[0].path()).unwrap(), b"two");
        remove(offered[0].path()).unwrap();
        assert_eq!((files_in(&vault), files_in(&dir)), (0, 0));

        let declined = kept(&dir, Some(&vault), b"three", None);
        recycle(declined.path(), "notes (recovered)").unwrap();
        assert!(!declined.path().is_symlink() && files_in(&vault) == 0);
        let binned = tmp.path().join("Trash/files/notes (recovered).txt");
        assert_eq!(std::fs::read(binned).unwrap(), b"three");
    }

    #[test]
    fn work_goes_to_memory_when_its_drive_is_locked_and_never_to_the_folder_left_there() {
        let tmp = tempfile::tempdir().unwrap();
        let (dir, vault) = (tmp.path().join("state"), vault("locked"));
        // The folder a drive was mounted on, on plain storage.
        let mount_point = tmp.path().join("mount");
        let was_there = mount_point.file(".recovery-42-notes.txt", b"old");
        let link = tmp.path().join("recovery-42-notes.txt");
        std::os::unix::fs::symlink(&was_there, &link).unwrap();
        let before = claim(&link).unwrap();
        std::fs::remove_file(&was_there).unwrap();
        let elsewhere = kept(tmp.path(), Some(&mount_point), b"old", Some(&before));
        let elsewhere = kept(tmp.path(), Some(&mount_point), b"text", Some(&elsewhere));

        let on_drive = kept(&dir, Some(&vault), b"old", None);
        std::fs::remove_dir_all(&vault).unwrap();
        let later = kept(&dir, Some(&vault), b"text", Some(&on_drive));

        for claim in [elsewhere, later] {
            assert_eq!(claim.at.parent(), reprisexdg::runtime_dir().as_deref());
            assert!(!claim.lasts());
            assert_eq!(std::fs::read(claim.path()).unwrap(), b"text");
            // Its session ends.
            std::fs::remove_file(&claim.at).unwrap();
        }
        assert!(files_in(&mount_point) == 0 && !vault.exists());
        assert!(claim_found(&dir, "txt").is_empty());
        let links = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path());
        assert_eq!(links.collect::<Vec<_>>(), [on_drive.path()], "for when the drive is back");
    }

    #[test]
    fn work_in_memory_goes_to_its_drive_again_and_leaves_memory_only_then() {
        let tmp = tempfile::tempdir().unwrap();
        let (dir, vault) = (tmp.path().join("state"), vault("back"));
        let away = vault.with_file_name("back-away");
        let mode =
            |dir: &Path, mode| std::fs::set_permissions(dir, PermissionsExt::from_mode(mode));
        let same = |held: Claim| held;
        let restarted = |held| {
            drop(held);
            claim_found(&dir, "txt").pop().unwrap()
        };
        let unlocked = |held: Claim| Claim::unlocked(held.path());
        let holders: [(&str, &dyn Fn(Claim) -> Claim); 3] =
            [("the same", &same), ("restarted", &restarted), ("unlocked", &unlocked)];
        for ((who, holder), older) in holders.into_iter().flat_map(|h| [(h, true), (h, false)]) {
            let row = format!("{who}, an older file on the drive: {older}");
            let before = older.then(|| kept(&dir, Some(&vault), b"old", None));
            std::fs::rename(&vault, &away).unwrap();
            let first = kept(&dir, Some(&vault), b"new", before.as_ref());
            drop(before);
            let again = kept(&dir, Some(&vault), b"newer", Some(&first));
            assert_eq!(again, first, "{row}");
            let gone = holder(again);
            assert_eq!(gone.beside().as_ref(), Some(&vault), "{row}");
            std::fs::rename(&away, &vault).unwrap();

            if !older {
                // Neither place takes the new file.
                mode(&dir, 0o500).unwrap();
                let work = keep(&dir, Some(&vault), "notes", "txt", b"lost", None, Some(&gone));
                mode(&dir, 0o700).unwrap();
                assert!(work.is_err(), "{row}");
                assert_eq!(std::fs::read(gone.path()).unwrap(), b"newer", "{row}");
            }
            mode(&vault, 0o500).unwrap();
            let refused = kept(&dir, Some(&vault), b"newer still", Some(&gone));
            mode(&vault, 0o700).unwrap();
            assert!(in_memory(&refused.at), "{row}");
            assert_eq!(std::fs::read(refused.path()).unwrap(), b"newer still", "{row}");

            let in_memory = [gone.at.clone(), refused.at.clone()];
            let back = kept(&dir, Some(&vault), b"newest", Some(&holder(refused)));
            assert_eq!(std::fs::read(back.path()).unwrap(), b"newest", "{row}");
            assert_eq!((back.at.parent(), files_in(&vault)), (Some(&*vault), 1), "{row}");
            assert!(!in_memory.iter().any(|at| at.exists()), "{row}");
            assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "{row}");
            remove(back.path()).unwrap();
        }
    }

    #[test]
    fn a_claimed_file_is_found_by_no_second_claim_until_the_first_drops() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.file("recovery-42-cat.png", b"picture");
        let first = claim_found(tmp.path(), "png");
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].path(), file);
        assert!(claim_found(tmp.path(), "png").is_empty());
        assert!(claim(&file).is_none());
        drop(first);
        assert_eq!(claim_found(tmp.path(), "png").len(), 1);
    }

    #[test]
    fn a_kept_file_is_offered_to_no_other_instance_until_its_claim_drops() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("notepad");
        let first = kept(&dir, None, b"one", None);
        assert!(claim_found(&dir, "txt").is_empty());
        let again = kept(&dir, None, b"two", Some(&first));
        assert_eq!(again, first, "the same file is written over");
        drop(first);
        assert!(claim_found(&dir, "txt").is_empty(), "the new file is held");
        assert_eq!(stem(again.path()), Some("notes"));
        assert_eq!(std::fs::read(again.path()).unwrap(), b"two");
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(&dir), mode(again.path())), (0o700, 0o600));
        drop(again);
        assert_eq!(claim_found(&dir, "txt").len(), 1);
    }

    #[test]
    fn a_kept_file_says_what_it_belongs_to_as_of_its_last_write() {
        let tmp = tempfile::tempdir().unwrap();
        let write = |origin, held| keep(tmp.path(), None, "a", "txt", b"a", origin, held).unwrap();
        let kept = write(Some(b"/\xFF one".as_slice()), None);
        assert_eq!(origin(kept.path()).as_deref(), Some(b"/\xFF one".as_slice()));
        let kept = write(Some(b"two".as_slice()), Some(&kept));
        assert_eq!(origin(kept.path()).as_deref(), Some(b"two".as_slice()));
        let kept = write(None, Some(&kept));
        assert_eq!(origin(kept.path()), None);
    }

    #[test]
    fn work_is_kept_open_so_its_drive_is_not_asked_for_it_closed() {
        use crate::progress::Hidden;
        let t = tempfile::tempdir().unwrap();
        let keep = |hidden, left| {
            crate::testfs::hiding(hidden, left, || {
                super::keep(t.path(), None, "a", "txt", b"work", None, None)
            })
        };
        assert!(keep(Hidden::Nothing, 40 << 10).is_err(), "not sure on a drive about full");
        assert_eq!(std::fs::read_dir(t.path()).unwrap().count(), 0);
        // The look at a closed file is what would find the cut.
        let kept = keep(Hidden::Cut, 5 << 30).unwrap();
        assert_eq!(std::fs::read(kept.path()).unwrap(), b"work");
    }

    #[test]
    fn a_file_kept_under_the_same_pid_before_a_restart_or_held_by_another_is_not_written_over() {
        let tmp = tempfile::tempdir().unwrap();
        let name = format!("recovery-{}-notes.txt", std::process::id());
        let old = tmp.file(&name, b"old");
        let others = claim(&old).unwrap();
        for held in [None, Some(Claim::unlocked(&old))] {
            let kept = kept(tmp.path(), None, b"new", held.as_ref());
            assert_ne!(kept.path(), old);
            assert_eq!(std::fs::read(&old).unwrap(), b"old");
        }
        drop(others);
        let mine = Claim::unlocked(&old);
        let kept = kept(tmp.path(), None, b"new", Some(&mine));
        assert_eq!(kept.path(), old, "a file nobody holds is its reader's");
    }

    #[test]
    fn the_temp_file_of_a_write_cut_short_goes_after_an_hour() {
        let tmp = tempfile::tempdir().unwrap();
        let temp = |name: &str, age: u64| {
            let path = tmp.path().join(name);
            let f = std::fs::File::create(&path).unwrap();
            let when = std::time::SystemTime::now() - std::time::Duration::from_secs(age);
            f.set_modified(when).unwrap();
            path
        };
        let left = temp(".recovery-42-notes.txt.0123456789abcdef.tmp", 2 * 60 * 60);
        let new = temp(".recovery-43-notes.txt.0123456789abcdef.tmp", 60);
        let other = temp("notes.tmp", 2 * 60 * 60);
        assert!(claim_found(tmp.path(), "txt").is_empty());
        assert!(!left.exists());
        assert!(new.exists() && other.exists());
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
        let file = tmp.file("recovery-42-cat.png", b"picture");
        let lock = std::fs::File::open(&file).unwrap();
        lock.try_lock().unwrap();
        // The command, and with it this process's copy of the file, drops with the statement.
        let holder =
            Killed(std::process::Command::new("sleep").arg("600").stdin(lock).spawn().unwrap());
        assert!(claim(&file).is_none(), "the holder's process still runs");
        drop(holder);
        // A test forked meanwhile can share the holder's file for a few milliseconds.
        reprisebus::testbus::until("the claim is free", || claim(&file).is_some());
    }

    #[test]
    fn a_file_gone_before_its_decline_counts_as_declined() {
        let tmp = tempfile::tempdir().unwrap();
        let _bin = crate::trash::TempBin::at(tmp.path());
        let file = tmp.path().join("paint").file("recovery-42-cat.png", b"picture");
        std::fs::remove_file(&file).unwrap();
        assert!(recycle(&file, "cat (recovered)").is_ok());
        assert!(claim(&file).is_none());
    }

    #[test]
    fn a_declined_file_goes_to_the_recycle_bin_under_its_name() {
        let tmp = tempfile::tempdir().unwrap();
        let _bin = crate::trash::TempBin::at(tmp.path());
        let file = tmp.path().join("paint").file("recovery-42-cat.png", b"picture");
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
        let file = dir.file("recovery-42-cat.png", b"picture");
        assert!(recycle(&file, "cat (recovered)").is_err());
        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).collect();
        assert_eq!(left, std::slice::from_ref(&file));
        assert_eq!(std::fs::read(&file).unwrap(), b"picture");
    }

    #[test]
    fn an_untitled_file_is_binned_with_the_time_it_was_kept() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.file("recovery-42-.png", b"picture");
        let named = tmp.file("recovery-43-cat.png", b"picture");
        assert_eq!(binned_name(&file, "Untitled"), format!("Untitled {}", kept_at(&file)));
        assert_eq!(kept_at(&file).len(), "2026-11-26 14.05".len());
        assert_eq!(binned_name(&named, "Untitled"), "cat");
    }

    #[test]
    fn a_recovery_file_gives_back_its_stem() {
        let stem =
            |name: &str| stem(Path::new("/state/notepad").join(name).as_path()).map(String::from);
        assert_eq!(stem("recovery-42-my-notes.v2.txt").as_deref(), Some("my-notes.v2"));
        assert_eq!(stem("recovery-42-.png").as_deref(), Some(""));
        assert_eq!(stem("recovery-x-notes.txt"), None);
        assert_eq!(stem("notes.txt"), None);
    }
}
