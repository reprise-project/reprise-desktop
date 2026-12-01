//! The agent's small text files under `$XDG_STATE_HOME/reprise`, which each session of the user
//! shares: read without a lock (a write replaces the whole file), changed under an flock on a 0600
//! `.lock` file beside it, and written as a 0600 file in a 0700 folder.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// `name` in the agent's state folder; None without a state directory.
pub fn path(name: &str) -> Option<PathBuf> {
    Some(reprisexdg::state_home()?.join("reprise").join(name))
}

/// The files are far smaller: a line per profile.
const READ_MAX: u64 = 1 << 20;

/// The lock of a file, held while it is open.
pub struct Held {
    _lock: std::fs::File,
}

/// How long taking a lock waits, so a holder that keeps it can't stall the agent's start or a
/// reply.
pub const LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(2);
/// How often that wait tries the lock again.
const LOCK_RETRY: std::time::Duration = std::time::Duration::from_millis(20);

/// Makes the folder of `path` when it is missing, and takes group and other access off it, so
/// no other user can rename, delete or plant a file in it. A link there, or a folder another
/// user owns, is refused.
pub fn keep_private(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
    let dir = path.parent().ok_or(ErrorKind::InvalidInput)?;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    let folder = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(dir)?;
    let meta = folder.metadata()?;
    // SAFETY: geteuid has no preconditions and cannot fail.
    if meta.uid() != unsafe { libc::geteuid() } {
        return Err(std::io::Error::new(
            ErrorKind::PermissionDenied,
            "the state folder belongs to another user",
        ));
    }
    let mode = meta.permissions().mode();
    if mode & 0o077 != 0 {
        folder.set_permissions(std::fs::Permissions::from_mode(mode & 0o7700))?;
    }
    Ok(())
}

/// Takes the lock of `path`, waiting up to [`LOCK_WAIT`] for another holder, in this process or
/// another; makes the folder private first ([`keep_private`]).
pub fn lock(path: &Path) -> std::io::Result<Held> {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(ErrorKind::InvalidInput.into());
    };
    keep_private(path)?;
    let mut lock_name = std::ffi::OsString::from(".");
    lock_name.push(name);
    lock_name.push(".lock");
    let lock = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(dir.join(lock_name))?;
    let until = std::time::Instant::now() + LOCK_WAIT;
    loop {
        // SAFETY: a valid fd from the open file above; LOCK_NB fails at once while it is held.
        if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
            return Ok(Held { _lock: lock });
        }
        let e = std::io::Error::last_os_error();
        match e.kind() {
            ErrorKind::WouldBlock if std::time::Instant::now() < until => {
                std::thread::sleep(LOCK_RETRY)
            }
            ErrorKind::Interrupted => {}
            _ => return Err(e),
        }
    }
}

/// The text at `path`, never read through a link; a link or another kind of file there, or none,
/// reads as empty.
pub fn read(path: &Path) -> std::io::Result<String> {
    match reprisefs::ops::read_regular_nofollow(path, READ_MAX) {
        Ok(bytes) => Ok(String::from_utf8_lossy(&bytes).into_owned()),
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::InvalidInput) => {
            Ok(String::new())
        }
        Err(e) => Err(e),
    }
}

/// Rewrites the text at `path` with `change`, under its lock. A link at `path` is replaced,
/// never followed.
pub fn rewrite(path: &Path, change: impl FnOnce(&str) -> String) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;
    let _held = lock(path)?;
    let text = read(path)?;
    let out = change(&text);
    if out == text {
        return Ok(());
    }
    let private = std::fs::Permissions::from_mode(0o600);
    let (mut f, tmp) = reprisefs::ops::create_temp_beside(path, Some(private))?;
    let written = (|| {
        f.write_all(out.as_bytes())?;
        f.sync_all()?;
        std::fs::rename(&tmp, path)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
        return written;
    }
    let dir = path.parent().ok_or(ErrorKind::InvalidInput)?;
    std::fs::File::open(dir)?.sync_all()
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn a_write_takes_group_and_other_access_off_the_folder() {
        let dir = std::env::temp_dir().join(format!("netagent-state-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o777)).unwrap();
        super::rewrite(&dir.join("marks"), |_| "u-1\n".into()).unwrap();
        let mode = std::fs::metadata(&dir).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_linked_state_folder_is_refused_and_left_alone() {
        let dir = std::env::temp_dir().join(format!("netagent-state-link-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let target = dir.join("elsewhere");
        std::fs::create_dir_all(&target).unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o777)).unwrap();
        let linked = dir.join("reprise");
        std::os::unix::fs::symlink(&target, &linked).unwrap();
        assert!(super::keep_private(&linked.join("marks")).is_err());
        assert!(super::rewrite(&linked.join("marks"), |_| "u-1\n".into()).is_err());
        let mode = std::fs::metadata(&target).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o777, "the link's target keeps its mode");
        assert!(!target.join("marks").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
