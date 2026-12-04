//! The agent's small text files in its state folder, `$XDG_STATE_HOME/reprise`, which each session
//! of the user shares: read without a lock (a write replaces the whole file), changed under a lock
//! ([`StateFile::lock`]), and written as a 0600 file in a 0700 folder. The folder is opened once
//! ([`Folder::open`]) and every file is reached through that fd, never by path, so a link planted
//! or swapped in for the folder later is never followed.
//!
//! The folder and each file give one of three states ([`Found`]): known, read from this user's
//! own folder or regular file; empty, none there yet, so the agent makes it; unknown, anything
//! else: an I/O error, a link, a FIFO, a folder, or a file or folder another user owns. Nothing
//! unknown is read, replaced or removed, and the agent's caller fails closed on it.

use std::collections::HashSet;
use std::ffi::CString;
use std::io::{ErrorKind, Read, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Instant;

/// What a state folder or file gave (see the module header).
#[derive(Debug)]
pub enum Found<T> {
    Known(T),
    /// None was there: a folder the agent made, or a file's empty text.
    Empty(T),
    Unknown(std::io::Error),
}

impl<T> Found<T> {
    /// The value when known or empty, else the error.
    pub fn known(self) -> std::io::Result<T> {
        match self {
            Found::Known(t) | Found::Empty(t) => Ok(t),
            Found::Unknown(e) => Err(e),
        }
    }
}

/// The error for something at a state name that isn't this user's own folder or regular file.
fn not_mine(what: &str) -> std::io::Error {
    std::io::Error::new(
        ErrorKind::PermissionDenied,
        format!("{what} isn't this user's own"),
    )
}

/// The agent's state folder in `state_home`.
pub fn dir(state_home: &Path) -> PathBuf {
    state_home.join("reprise")
}

/// This computer's id, `/etc/machine-id`, which names its files in a home other computers share.
pub fn machine_id() -> Option<String> {
    let text = std::fs::read_to_string("/etc/machine-id").ok()?;
    let id = text.trim();
    (id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())).then(|| id.to_owned())
}

/// The files are far smaller: a line per profile.
const READ_MAX: u64 = 1 << 20;

/// How long taking a lock waits, so a holder that keeps it can't stall the agent's start or a
/// reply.
pub const LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(2);
/// How often that wait tries the lock again.
const LOCK_RETRY: std::time::Duration = std::time::Duration::from_millis(20);

/// The state folder, held open.
pub struct Folder {
    fd: OwnedFd,
    /// The files whose lock a thread of this process holds: on NFS an flock is a POSIX lock,
    /// which two opens in one process both get.
    held: Mutex<HashSet<String>>,
    freed: Condvar,
    #[cfg(test)]
    writes: std::sync::atomic::AtomicUsize,
}

impl Folder {
    /// The folder `dir`, made when missing, with group and other access taken off it, so no other
    /// user can rename, delete or plant a file in it. A link there, or a folder another user
    /// owns, is unknown.
    pub fn open(dir: &Path) -> Found<Arc<Folder>> {
        use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
        let opened = (|| {
            if let Some(parent) = dir.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let made = match std::fs::DirBuilder::new().mode(0o700).create(dir) {
                Ok(()) => true,
                Err(e) if e.kind() == ErrorKind::AlreadyExists => false,
                Err(e) => return Err(e),
            };
            let folder = std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
                .open(dir)?;
            let meta = folder.metadata()?;
            // SAFETY: geteuid has no preconditions and cannot fail.
            if meta.uid() != unsafe { libc::geteuid() } {
                return Err(not_mine("the state folder"));
            }
            let mode = meta.permissions().mode();
            if mode & 0o077 != 0 {
                folder.set_permissions(std::fs::Permissions::from_mode(mode & 0o7700))?;
            }
            let folder = Arc::new(Folder {
                fd: folder.into(),
                held: Mutex::default(),
                freed: Condvar::new(),
                #[cfg(test)]
                writes: Default::default(),
            });
            Ok((folder, made))
        })();
        match opened {
            Ok((folder, true)) => Found::Empty(folder),
            Ok((folder, false)) => Found::Known(folder),
            Err(e) => Found::Unknown(e),
        }
    }

    /// The file `name` in this folder.
    pub fn file(self: &Arc<Self>, name: &str) -> StateFile {
        StateFile {
            folder: self.clone(),
            name: name.to_owned(),
        }
    }

    /// Takes `name` for this thread, waiting until `until` for another thread of this process.
    fn take(self: &Arc<Self>, name: &str, until: Instant) -> std::io::Result<Taken> {
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        while held.contains(name) {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(ErrorKind::WouldBlock.into());
            }
            held = (self.freed.wait_timeout(held, left))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        held.insert(name.to_owned());
        Ok(Taken {
            folder: self.clone(),
            name: name.to_owned(),
        })
    }
}

/// A file's lock taken within this process ([`Folder::take`]).
struct Taken {
    folder: Arc<Folder>,
    name: String,
}

impl Drop for Taken {
    fn drop(&mut self) {
        let mut held = (self.folder.held.lock()).unwrap_or_else(PoisonError::into_inner);
        held.remove(&self.name);
        self.folder.freed.notify_all();
    }
}

/// The lock of a file, held while it is alive.
pub struct Held {
    // Declared first, so the flock goes before this process's hold.
    _lock: std::fs::File,
    _taken: Taken,
}

/// A file in the state folder.
#[derive(Clone)]
pub struct StateFile {
    folder: Arc<Folder>,
    name: String,
}

impl std::fmt::Display for StateFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.name)
    }
}

/// `name` opened in the folder `dir` with `flags`, never through a link.
fn open_at(
    dir: BorrowedFd,
    name: &str,
    flags: libc::c_int,
    mode: libc::c_uint,
) -> std::io::Result<std::fs::File> {
    let name = CString::new(name).map_err(|_| ErrorKind::InvalidInput)?;
    let flags = flags | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NOCTTY;
    loop {
        // SAFETY: `dir` is an open fd and `name` a NUL-terminated string that outlives the call.
        let fd = unsafe { libc::openat(dir.as_raw_fd(), name.as_ptr(), flags, mode) };
        if fd >= 0 {
            // SAFETY: openat returned a new fd that nothing else owns.
            return Ok(std::fs::File::from(unsafe { OwnedFd::from_raw_fd(fd) }));
        }
        let e = std::io::Error::last_os_error();
        if e.kind() != ErrorKind::Interrupted {
            return Err(e);
        }
    }
}

/// Whether `file` is a regular file of this user's.
fn mine(file: &std::fs::File) -> std::io::Result<bool> {
    use std::os::unix::fs::MetadataExt;
    let meta = file.metadata()?;
    // SAFETY: geteuid has no preconditions and cannot fail.
    Ok(meta.is_file() && meta.uid() == unsafe { libc::geteuid() })
}

/// Calls `f` until it isn't interrupted; an error from errno when it returns -1.
fn retried(mut f: impl FnMut() -> libc::c_int) -> std::io::Result<()> {
    loop {
        if f() == 0 {
            return Ok(());
        }
        let e = std::io::Error::last_os_error();
        if e.kind() != ErrorKind::Interrupted {
            return Err(e);
        }
    }
}

impl StateFile {
    fn dir(&self) -> BorrowedFd<'_> {
        self.folder.fd.as_fd()
    }

    /// Takes the file's lock, waiting up to [`LOCK_WAIT`] for another holder, in this process or
    /// another.
    pub fn lock(&self) -> std::io::Result<Held> {
        let until = Instant::now() + LOCK_WAIT;
        let taken = self.folder.take(&self.name, until)?;
        let lock = self.open_lock()?;
        loop {
            // SAFETY: a valid fd from the open file above; LOCK_NB fails at once while it is held.
            if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
                if !self.still_named(&self.lock_name(), &lock)? {
                    return Err(not_mine("the lock file, replaced while it was taken,"));
                }
                return Ok(Held {
                    _lock: lock,
                    _taken: taken,
                });
            }
            let e = std::io::Error::last_os_error();
            match e.kind() {
                ErrorKind::WouldBlock if Instant::now() < until => std::thread::sleep(LOCK_RETRY),
                ErrorKind::Interrupted => {}
                _ => return Err(e),
            }
        }
    }

    /// The lock file, `.{name}.lock`, made when missing; anything there but this user's regular
    /// file is unknown.
    fn open_lock(&self) -> std::io::Result<std::fs::File> {
        let flags = libc::O_WRONLY | libc::O_NONBLOCK | libc::O_CREAT;
        let lock = open_at(self.dir(), &self.lock_name(), flags, 0o600)?;
        match mine(&lock)? {
            true => Ok(lock),
            false => Err(not_mine("the lock file")),
        }
    }

    fn lock_name(&self) -> String {
        format!(".{}.lock", self.name)
    }

    /// Checks the lock file is this user's own ([`StateFile::open_lock`]), without taking it.
    pub fn check_lock(&self) -> std::io::Result<()> {
        self.open_lock().map(drop)
    }

    /// Whether `name` in the folder is still the file `held` (the same device and inode).
    fn still_named(&self, name: &str, held: &std::fs::File) -> std::io::Result<bool> {
        use std::os::unix::fs::MetadataExt;
        let c = CString::new(name).map_err(|_| ErrorKind::InvalidInput)?;
        let mut st = std::mem::MaybeUninit::<libc::stat>::uninit();
        let flags = libc::AT_SYMLINK_NOFOLLOW;
        // SAFETY: `c` is a NUL-terminated name relative to the open folder, and `st` has room
        // for the stat fstatat fills in.
        retried(|| unsafe {
            libc::fstatat(self.dir().as_raw_fd(), c.as_ptr(), st.as_mut_ptr(), flags)
        })?;
        // SAFETY: fstatat succeeded, so it filled `st`.
        let st = unsafe { st.assume_init() };
        let meta = held.metadata()?;
        Ok(st.st_dev == meta.dev() && st.st_ino == meta.ino())
    }

    /// Removes this file's temp files that a writer left over a minute ago (it stopped between
    /// creating one and renaming it), under the file's lock.
    pub fn sweep(&self) -> std::io::Result<()> {
        let _held = self.lock()?;
        let prefix = format!(".{}.", self.name);
        let listed = std::fs::read_dir(format!("/proc/self/fd/{}", self.dir().as_raw_fd()))?;
        for entry in listed {
            let entry = entry?;
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if !(name.starts_with(&prefix) && name.ends_with(".tmp")) {
                continue;
            }
            use std::os::unix::fs::MetadataExt;
            let meta = entry.metadata()?;
            // SAFETY: geteuid has no preconditions and cannot fail.
            let own = meta.is_file() && meta.uid() == unsafe { libc::geteuid() };
            let age = meta.modified()?.elapsed().unwrap_or_default();
            if own && age > std::time::Duration::from_secs(60) {
                let c = CString::new(name).map_err(|_| ErrorKind::InvalidInput)?;
                // SAFETY: `c` is a NUL-terminated name relative to the open folder.
                retried(|| unsafe { libc::unlinkat(self.dir().as_raw_fd(), c.as_ptr(), 0) })?;
            }
        }
        Ok(())
    }

    /// The file's text: known, empty when there is none, or unknown (see the module header).
    pub fn read(&self) -> Found<String> {
        let read = || {
            let flags = libc::O_RDONLY | libc::O_NONBLOCK;
            let file = match open_at(self.dir(), &self.name, flags, 0) {
                Ok(file) => file,
                Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
                Err(e) => return Err(e),
            };
            if !mine(&file)? {
                return Err(not_mine("the file"));
            }
            let meta = file.metadata()?;
            let mut bytes = Vec::new();
            // One byte past the cap tells a file that grew since the stat.
            file.take(READ_MAX + 1).read_to_end(&mut bytes)?;
            if meta.len() > READ_MAX || bytes.len() as u64 > READ_MAX {
                return Err(ErrorKind::FileTooLarge.into());
            }
            Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
        };
        match read() {
            Ok(Some(text)) => Found::Known(text),
            Ok(None) => Found::Empty(String::new()),
            Err(e) => Found::Unknown(e),
        }
    }

    /// Rewrites the file's text with `change`, under its lock. The new text goes into a fresh
    /// file that replaces the old one whole; a file that is unknown is left as it is.
    pub fn rewrite(&self, change: impl FnOnce(&str) -> String) -> std::io::Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let _held = self.lock()?;
        let text = self.read().known()?;
        let out = change(&text);
        if out == text {
            return Ok(());
        }
        #[cfg(test)]
        (self.folder.writes).fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let (mut f, tmp) = self.create_temp()?;
        let to = CString::new(self.name.as_str()).map_err(|_| ErrorKind::InvalidInput)?;
        let written = (|| {
            f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
            f.write_all(out.as_bytes())?;
            f.sync_all()?;
            let dir = self.dir().as_raw_fd();
            // SAFETY: both names are NUL-terminated strings relative to the open folder `dir`.
            retried(|| unsafe { libc::renameat(dir, tmp.as_ptr(), dir, to.as_ptr()) })
        })();
        if written.is_err() {
            // SAFETY: as above; a failed unlink leaves only a stray temp file.
            unsafe { libc::unlinkat(self.dir().as_raw_fd(), tmp.as_ptr(), 0) };
            return written;
        }
        // SAFETY: fsync of the open folder's fd.
        retried(|| unsafe { libc::fsync(self.dir().as_raw_fd()) })
    }

    /// How many rewrites changed a file in this folder.
    #[cfg(test)]
    pub fn writes(&self) -> usize {
        (self.folder.writes).load(std::sync::atomic::Ordering::Relaxed)
    }

    /// A new 0600 file beside this one, `.{name}.{random}.tmp`, and its name; `O_EXCL`, so a file
    /// or link planted at that name is never opened.
    fn create_temp(&self) -> std::io::Result<(std::fs::File, CString)> {
        use std::hash::{BuildHasher, Hasher};
        let mut tries = 0;
        loop {
            let mut h = std::hash::RandomState::new().build_hasher();
            h.write_u32(std::process::id());
            let name = format!(".{}.{:016x}.tmp", self.name, h.finish());
            let flags = libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL;
            match open_at(self.dir(), &name, flags, 0o600) {
                Ok(f) => return Ok((f, CString::new(name).map_err(|_| ErrorKind::InvalidInput)?)),
                Err(e) if e.kind() == ErrorKind::AlreadyExists && tries < 8 => tries += 1,
                Err(e) => return Err(e),
            }
        }
    }
}

/// A file named `name` in a fresh scratch folder named after `test`.
#[cfg(test)]
pub fn scratch(test: &str, name: &str) -> StateFile {
    let dir = std::env::temp_dir().join(format!("netagent-{}-{test}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    Folder::open(&dir).known().unwrap().file(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn fresh(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("netagent-state-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn mode(p: &Path) -> u32 {
        std::fs::metadata(p).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn opening_the_folder_takes_group_and_other_access_off_it() {
        let dir = fresh("mode");
        std::fs::create_dir(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o777)).unwrap();
        let marks = Folder::open(&dir).known().unwrap().file("marks");
        marks.rewrite(|_| "u-1\n".into()).unwrap();
        assert_eq!(mode(&dir), 0o700);
        assert_eq!(mode(&dir.join("marks")), 0o600);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_linked_state_folder_is_refused_and_left_alone() {
        let dir = fresh("link");
        let target = dir.join("elsewhere");
        std::fs::create_dir_all(&target).unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o777)).unwrap();
        let linked = dir.join("reprise");
        std::os::unix::fs::symlink(&target, &linked).unwrap();
        assert!(matches!(Folder::open(&linked), Found::Unknown(_)));
        assert_eq!(mode(&target), 0o777, "the link's target keeps its mode");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_folder_swapped_for_a_link_after_the_open_is_never_followed() {
        let dir = fresh("swap");
        let (state, elsewhere) = (dir.join("reprise"), dir.join("elsewhere"));
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::fs::write(elsewhere.join("marks"), "u-9\n").unwrap();
        let marks = Folder::open(&state).known().unwrap().file("marks");
        marks.rewrite(|_| "u-1\n".into()).unwrap();
        let moved = dir.join("moved");
        std::fs::rename(&state, &moved).unwrap();
        std::os::unix::fs::symlink(&elsewhere, &state).unwrap();
        assert_eq!(
            marks.read().known().unwrap(),
            "u-1\n",
            "read from the folder opened"
        );
        marks.rewrite(|t| format!("{t}u-2\n")).unwrap();
        assert_eq!(
            std::fs::read_to_string(moved.join("marks")).unwrap(),
            "u-1\nu-2\n"
        );
        assert_eq!(
            std::fs::read_to_string(elsewhere.join("marks")).unwrap(),
            "u-9\n"
        );
        let planted = std::fs::read_dir(&elsewhere).unwrap().count();
        assert_eq!(planted, 1, "no lock or temp file lands through the link");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Whether the tests run as root, which reads past modes and owners.
    fn root() -> bool {
        // SAFETY: geteuid has no preconditions and cannot fail.
        unsafe { libc::geteuid() == 0 }
    }

    #[test]
    fn a_link_a_fifo_or_an_unreadable_file_at_a_file_is_unknown_and_left_alone() {
        use std::os::unix::fs::PermissionsExt;
        let dir = fresh("filekinds");
        let marks = Folder::open(&dir).known().unwrap().file("marks");
        assert!(matches!(marks.read(), Found::Empty(_)), "none there yet");
        let elsewhere = dir.with_extension("elsewhere");
        std::fs::write(&elsewhere, "u-9\n").unwrap();
        std::os::unix::fs::symlink(&elsewhere, dir.join("marks")).unwrap();
        assert!(matches!(marks.read(), Found::Unknown(_)), "a link");
        assert!(marks.rewrite(|_| "u-1\n".into()).is_err());
        assert!(
            std::fs::symlink_metadata(dir.join("marks"))
                .unwrap()
                .is_symlink()
        );
        assert_eq!(std::fs::read_to_string(&elsewhere).unwrap(), "u-9\n");
        std::fs::remove_file(dir.join("marks")).unwrap();
        mkfifo(&dir.join("marks"));
        assert!(matches!(marks.read(), Found::Unknown(_)), "a FIFO");
        std::fs::remove_file(dir.join("marks")).unwrap();
        std::fs::write(dir.join("marks"), "u-1\n").unwrap();
        std::fs::set_permissions(dir.join("marks"), std::fs::Permissions::from_mode(0o000))
            .unwrap();
        if !root() {
            assert!(matches!(marks.read(), Found::Unknown(_)), "unreadable");
        }
        let _ = std::fs::remove_file(&elsewhere);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_state_home_that_cant_hold_the_folder_is_unknown() {
        let home = fresh("ioerror");
        std::fs::write(&home, "").unwrap();
        assert!(matches!(Folder::open(&dir(&home)), Found::Unknown(_)));
        let _ = std::fs::remove_file(&home);
    }

    #[test]
    fn a_file_another_user_owns_isnt_mine() {
        if root() {
            return;
        }
        assert!(!mine(&std::fs::File::open("/etc/passwd").unwrap()).unwrap());
    }

    #[test]
    fn a_fifo_or_a_folder_at_the_lock_fails_the_lock_at_once_and_stays() {
        let marks = scratch("lock-kinds", "marks");
        let dir = std::env::temp_dir().join(format!("netagent-{}-lock-kinds", std::process::id()));
        let lock = dir.join(".marks.lock");
        mkfifo(&lock);
        let start = Instant::now();
        assert!(marks.lock().is_err() && marks.check_lock().is_err());
        assert!(marks.rewrite(|_| "u-1\n".into()).is_err());
        assert!(start.elapsed() < LOCK_WAIT, "no wait for a reader");
        use std::os::unix::fs::FileTypeExt;
        assert!(
            std::fs::symlink_metadata(&lock)
                .unwrap()
                .file_type()
                .is_fifo()
        );
        std::fs::remove_file(&lock).unwrap();
        std::fs::create_dir(&lock).unwrap();
        assert!(marks.lock().is_err());
        assert!(lock.is_dir());
        assert!(
            matches!(marks.read(), Found::Empty(_)),
            "nothing was written"
        );
    }

    #[test]
    fn a_lock_file_replaced_under_its_name_is_no_longer_the_lock() {
        let marks = scratch("lock-swap", "marks");
        let dir = std::env::temp_dir().join(format!("netagent-{}-lock-swap", std::process::id()));
        let held = marks.open_lock().unwrap();
        assert!(marks.still_named(".marks.lock", &held).unwrap());
        std::fs::write(dir.join("other"), "").unwrap();
        std::fs::rename(dir.join("other"), dir.join(".marks.lock")).unwrap();
        assert!(!marks.still_named(".marks.lock", &held).unwrap());
    }

    fn mkfifo(at: &Path) {
        let c = CString::new(at.as_os_str().as_encoded_bytes()).unwrap();
        // SAFETY: a NUL-terminated path.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
    }

    /// The first half pins the folder's own hold, which keeps out a second lock of this process
    /// on NFS, where the flock alone would not.
    #[test]
    fn a_lock_waits_for_another_thread_of_this_process() {
        let marks = scratch("threads", "marks");
        let held = marks.lock().unwrap();
        let other = marks.clone();
        let refused = std::thread::spawn(move || {
            (other.folder.take("marks", Instant::now()).err()).map(|e| e.kind())
        });
        assert_eq!(refused.join().unwrap(), Some(ErrorKind::WouldBlock));
        let (tx, rx) = std::sync::mpsc::channel();
        let other = marks.clone();
        std::thread::spawn(move || tx.send(other.lock().is_ok()).unwrap());
        let wait = std::time::Duration::from_millis(100);
        assert!(rx.recv_timeout(wait).is_err(), "the second lock waits");
        drop(held);
        assert!(rx.recv().unwrap(), "taken once the first holder lets go");
    }

    #[test]
    fn a_temp_file_left_over_a_minute_ago_is_swept() {
        let marks = scratch("sweep", "marks");
        let dir = std::env::temp_dir().join(format!("netagent-{}-sweep", std::process::id()));
        let (old, new) = (dir.join(".marks.0a1b.tmp"), dir.join(".marks.2c3d.tmp"));
        let other = dir.join(".notes.0a1b.tmp");
        for p in [&old, &new, &other] {
            std::fs::write(p, "").unwrap();
        }
        let ago = std::time::SystemTime::now() - std::time::Duration::from_secs(120);
        for p in [&old, &other] {
            std::fs::File::options()
                .write(true)
                .open(p)
                .unwrap()
                .set_modified(ago)
                .unwrap();
        }
        marks.sweep().unwrap();
        assert!(!old.exists());
        assert!(new.exists(), "a write may still be making it");
        assert!(other.exists(), "another file's");
    }
}
