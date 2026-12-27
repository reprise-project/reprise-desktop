//! Copies of the pictures `config.toml` names as the background, in a folder of the desktop's
//! state, so a background outlives the renaming, moving or deletion of its file.

use crate::ops::write_beside;
use std::borrow::Cow;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

/// The largest file copied, the most the desktop reads as a background.
const MAX_BYTES: u64 = 512 << 20;

fn copy_of(dir: &Path, picture: &Path) -> PathBuf {
    dir.join(format!("{:x}", md5::compute(picture.as_os_str().as_bytes())))
}

/// The file to read for the background `picture`: itself, or its copy in `dir` once no file is at
/// its path. Blocking.
pub fn standing<'a>(dir: &Path, picture: &'a Path) -> Cow<'a, Path> {
    let gone = !std::fs::metadata(picture).is_ok_and(|m| m.is_file());
    let copy = copy_of(dir, picture);
    match gone && copy.is_file() {
        true => Cow::Owned(copy),
        false => Cow::Borrowed(picture),
    }
}

/// Bring the copies in `dir` up to date with `pictures`; the copy of one that is gone stays. No
/// two calls of this and [`remove_others`] run at once. Blocking.
pub fn keep(dir: &Path, pictures: &[PathBuf]) {
    for picture in pictures {
        if let Err(e) = refresh(picture, &copy_of(dir, picture)) {
            log::info!("background {}: no copy kept: {e}", picture.display());
        }
    }
}

/// Whether file `name` is a copy ([`copy_of`]) or one half written ([`write_beside`]).
fn is_copy(name: &std::ffi::OsStr) -> bool {
    let hex = |s: &str, n| s.len() == n && s.bytes().all(|b| b"0123456789abcdef".contains(&b));
    let half = |s: &str| {
        let (copy, tag) = s.strip_prefix('.')?.strip_suffix(".tmp")?.split_once('.')?;
        Some(hex(copy, 32) && hex(tag, 16))
    };
    (name.to_str()).is_some_and(|s| hex(s, 32) || half(s) == Some(true))
}

/// Removes the copies in `dir` of all but `pictures`; other files stay. Blocking.
pub fn remove_others(dir: &Path, pictures: &[PathBuf]) {
    let copies: Vec<PathBuf> = pictures.iter().map(|p| copy_of(dir, p)).collect();
    for old in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if is_copy(&old.file_name())
            && !copies.contains(&old.path())
            && let Err(e) = std::fs::remove_file(old.path())
        {
            log::info!("old background {}: {e}", old.path().display());
        }
    }
}

/// Copy `picture` over `copy` unless the copy has its size and change time. One on an encrypted
/// drive has no copy, which could be read once the drive is locked.
fn refresh(picture: &Path, copy: &Path) -> io::Result<()> {
    let now = match std::fs::metadata(picture) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        m => m?,
    };
    if !now.is_file() || now.len() > MAX_BYTES {
        return Err(io::Error::other("not a file of a background's size"));
    }
    if !crate::thumbnails::may_keep(picture, &now, copy) {
        let _ = std::fs::remove_file(copy);
        return Err(io::Error::other("its drive is encrypted"));
    }
    let modified = now.modified()?;
    let same =
        |m: std::fs::Metadata| m.len() == now.len() && m.modified().is_ok_and(|t| t == modified);
    if std::fs::metadata(copy).is_ok_and(same) {
        return Ok(());
    }
    if let Some(dir) = copy.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let private = std::os::unix::fs::PermissionsExt::from_mode(0o600);
    write_beside(copy, Some(private), |file| {
        io::copy(&mut std::fs::File::open(picture)?, file)?;
        file.set_modified(modified)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisebus::testsession::TestDir as _;

    fn read(dir: &Path, picture: &Path) -> Option<Vec<u8>> {
        std::fs::read(standing(dir, picture)).ok()
    }

    fn copies(dir: &Path) -> usize {
        std::fs::read_dir(dir).unwrap().count()
    }

    #[test]
    fn a_background_shows_on_after_its_file_is_renamed_or_deleted() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join("state/backgrounds");
        let photo = home.path().join("beach.jpg");
        std::fs::write(&photo, b"beach").unwrap();
        keep(&dir, std::slice::from_ref(&photo));
        assert_eq!(standing(&dir, &photo), photo, "the file itself while it is there");
        std::fs::rename(&photo, home.path().join("2026 beach.jpg")).unwrap();
        assert_eq!(read(&dir, &photo).as_deref(), Some(&b"beach"[..]));
        keep(&dir, std::slice::from_ref(&photo));
        assert_eq!(
            read(&dir, &photo).as_deref(),
            Some(&b"beach"[..]),
            "the next log on keeps it too"
        );
        std::fs::create_dir(&photo).unwrap();
        assert_eq!(read(&dir, &photo).as_deref(), Some(&b"beach"[..]), "a folder took its name");
    }

    #[test]
    fn a_changed_picture_is_copied_again_and_one_no_longer_configured_goes() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join("backgrounds");
        let [a, b] = ["a.png", "b.png"].map(|n| home.path().join(n));
        std::fs::write(&a, b"one").unwrap();
        std::fs::write(&b, b"b").unwrap();
        keep(&dir, &[a.clone(), b.clone()]);
        std::fs::write(&a, b"longer").unwrap();
        keep(&dir, std::slice::from_ref(&a));
        assert_eq!(copies(&dir), 2);
        let (_, half) = crate::ops::create_temp_beside(&copy_of(&dir, &b), None).unwrap();
        let own = ["beach.jpg", ".hidden", "0123456789abcdef"].map(|n| dir.join(n));
        for f in &own {
            std::fs::write(f, b"mine").unwrap();
        }
        remove_others(&dir, std::slice::from_ref(&a));
        assert!(!half.exists(), "a copy half written");
        assert!(own.iter().all(|f| f.exists()), "files put there by hand");
        assert_eq!(copies(&dir), 1 + own.len());
        std::fs::remove_file(&a).unwrap();
        std::fs::remove_file(&b).unwrap();
        assert_eq!(read(&dir, &a).as_deref(), Some(&b"longer"[..]));
        assert_eq!(read(&dir, &b), None);
    }

    #[test]
    fn a_background_on_an_encrypted_drive_has_no_copy_and_loses_the_one_it_had() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join("backgrounds");
        // What comes out of an archive on an encrypted drive lies there and counts as on it.
        let vault = reprisexdg::runtime_dir().unwrap().join("reprise-archives/pictures");
        let photo = vault.file("beach.jpg", b"beach");
        dir.file(copy_of(&dir, &photo), b"beach");
        keep(&dir, std::slice::from_ref(&photo));
        assert_eq!(copies(&dir), 0);
    }

    #[test]
    fn a_folder_named_as_the_background_leaves_no_copy() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join("backgrounds");
        keep(&dir, &[home.path().to_path_buf()]);
        assert!(!dir.exists());
    }
}
