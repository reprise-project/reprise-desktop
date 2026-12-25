//! Replaces a file as root writes it: whole or not at all, in modes no umask changes.

use std::fs::{DirBuilder, File, OpenOptions, Permissions};
use std::io::{self, Write as _};
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};

pub fn make_dir(dir: &Path, mode: u32) -> io::Result<()> {
    if !dir.exists() {
        DirBuilder::new().recursive(true).mode(mode).create(dir)?;
        // The modes here and in `replace` are masked by the umask, which a caller may pass on.
        std::fs::set_permissions(dir, Permissions::from_mode(mode))?;
    }
    Ok(())
}

/// Writes `bytes` to `path.tmp` in `file_mode`, syncs it and renames it over `path`, then syncs
/// the directory, made in `dir_mode` when missing. A failure before the rename removes the tmp.
pub fn replace(path: &Path, bytes: &[u8], dir_mode: u32, file_mode: u32) -> io::Result<()> {
    stage(path, bytes, dir_mode, file_mode)?.commit()
}

/// A file written and synced beside the one it replaces; dropped before [`Staged::commit`], it
/// is removed.
pub struct Staged {
    /// None once renamed.
    tmp: Option<PathBuf>,
    path: PathBuf,
}

/// The first half of [`replace`]: `bytes` in `path.tmp`, which [`Staged::commit`] renames.
pub fn stage(path: &Path, bytes: &[u8], dir_mode: u32, file_mode: u32) -> io::Result<Staged> {
    let dir = path.parent().unwrap_or(Path::new("."));
    make_dir(dir, dir_mode)?;
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    // unlink does not follow a planted symlink, and O_EXCL | O_NOFOLLOW refuses one planted since.
    match std::fs::remove_file(&tmp) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .custom_flags(libc::O_NOFOLLOW)
        .mode(file_mode)
        .open(&tmp)?;
    let staged = Staged { tmp: Some(tmp.into()), path: path.to_path_buf() };
    file.set_permissions(Permissions::from_mode(file_mode))?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(staged)
}

impl Staged {
    pub fn commit(mut self) -> io::Result<()> {
        if let Some(tmp) = &self.tmp {
            std::fs::rename(tmp, &self.path)?;
        }
        self.tmp = None;
        let dir = self.path.parent().unwrap_or(Path::new("."));
        // Once renamed the file is in place, so the caller must not treat it as unwritten.
        if let Err(e) = File::open(dir).and_then(|d| d.sync_all()) {
            log::warn!("syncing {} after replacing {}: {e}", dir.display(), self.path.display());
        }
        Ok(())
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        if let Some(tmp) = &self.tmp {
            let _ = std::fs::remove_file(tmp);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_planted_tmp_symlink_is_replaced_and_its_target_kept() {
        let (dir, elsewhere) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o7777;
        let victim = elsewhere.path().join("victim");
        std::fs::write(&victim, "victim").unwrap();
        std::fs::set_permissions(&victim, Permissions::from_mode(0o644)).unwrap();
        let (path, tmp) = (dir.path().join("file"), dir.path().join("file.tmp"));
        std::os::unix::fs::symlink(&victim, &tmp).unwrap();
        replace(&path, b"new", 0o700, 0o600).unwrap();
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "victim");
        assert_eq!(mode(&victim), 0o644);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
        assert_eq!(mode(&path), 0o600);
        assert!(std::fs::symlink_metadata(&tmp).is_err());
    }

    #[test]
    fn a_failed_rename_leaves_no_tmp() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file");
        std::fs::create_dir(&path).unwrap();
        std::fs::write(path.join("keep"), "").unwrap();
        assert!(replace(&path, b"new", 0o700, 0o600).is_err());
        let left: Vec<_> =
            std::fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(left, ["file"]);
    }
}
