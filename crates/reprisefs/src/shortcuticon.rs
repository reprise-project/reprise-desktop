//! A person's own picture as the icon of a shortcut or a Start menu entry: a small PNG in the data
//! folder, drawn by Reprise from the file picked, which `Icon=` names. One picture is one file,
//! however many launchers wear it. A copy of a launcher may be anywhere, so a picture once worn is
//! never deleted.

use std::io;
use std::path::{Path, PathBuf};

use crate::launcher::{self, Key};

const FOLDER: &str = "reprise/shortcut-icons";
/// The side of the square a picture is drawn in, at most.
pub const SIDE: u32 = 256;

/// A picture for a launcher, on disk once [`write_keys`] put it there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    icon: String,
    png: Vec<u8>,
}

impl Picture {
    /// None without a data folder that `Icon=` can name.
    pub fn new(png: Vec<u8>) -> Option<Picture> {
        Picture::under(reprisexdg::data_home()?, png)
    }

    fn under(data: PathBuf, png: Vec<u8>) -> Option<Picture> {
        let name = format!("{:x}.png", md5::compute(&png));
        let icon = data.join(FOLDER).join(name).into_os_string();
        Some(Picture {
            icon: icon.into_string().ok()?,
            png,
        })
    }

    /// The path `Icon=` names it by.
    pub fn icon(&self) -> &str {
        &self.icon
    }

    /// Whether it was put here now: false for one that is there already.
    fn put(&self) -> io::Result<bool> {
        let file = Path::new(&self.icon);
        if file.exists() {
            return Ok(false);
        }
        std::fs::create_dir_all(file.parent().unwrap_or(file))?;
        crate::ops::write_atomic(file, &self.png).map(|()| true)
    }
}

/// [`launcher::write_keys`] with the picture `picked` that `edits` names as the icon. A launcher
/// that cannot be written leaves no picture behind.
pub fn write_keys(
    path: &Path,
    edits: &[(Key, String)],
    picked: Option<&Picture>,
) -> io::Result<()> {
    let new = picked.map(Picture::put).transpose()?.unwrap_or(false);
    launcher::write_keys(path, edits).inspect_err(|_| {
        if let Some(p) = picked.filter(|_| new)
            && let Err(e) = std::fs::remove_file(p.icon())
        {
            log::warn!("{}: {e}", p.icon());
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const APP: &str = "[Desktop Entry]\nType=Application\nName=Tool\nExec=tool\nIcon=tool\n";

    fn wear(launcher: &Path, picture: &Picture) -> io::Result<()> {
        let edits = [(Key::Icon, picture.icon().to_string())];
        write_keys(launcher, &edits, Some(picture))
    }

    #[test]
    fn a_picture_another_launcher_may_wear_outlives_a_new_choice() {
        let dir = tempfile::tempdir().unwrap();
        let tool = dir.path().join("tool.desktop");
        std::fs::write(&tool, APP).unwrap();
        let picture = |png: &[u8]| Picture::under(dir.path().into(), png.to_vec()).unwrap();
        let (one, two) = (picture(b"one"), picture(b"two"));
        wear(&tool, &one).unwrap();
        let icon = |file: &Path| launcher::Launcher::read(file).unwrap().icon;
        assert_eq!(icon(&tool).as_deref(), Some(one.icon()));
        assert_eq!(std::fs::read(one.icon()).unwrap(), b"one");
        std::fs::create_dir(dir.path().join("Documents")).unwrap();
        let copy = dir.path().join("Documents/tool.desktop");
        std::fs::copy(&tool, &copy).unwrap();
        wear(&tool, &two).unwrap();
        assert_eq!(icon(&tool).as_deref(), Some(two.icon()));
        assert!(Path::new(one.icon()).exists(), "the copy wears it");
    }

    #[test]
    fn a_launcher_that_cannot_be_written_leaves_no_new_picture_and_keeps_an_old_one() {
        let dir = tempfile::tempdir().unwrap();
        let tool = dir.path().join("tool.desktop");
        std::fs::write(&tool, APP).unwrap();
        let gone = dir.path().join("gone.desktop");
        let p = Picture::under(dir.path().into(), b"one".to_vec()).unwrap();
        assert!(wear(&gone, &p).is_err());
        assert!(!Path::new(p.icon()).exists());
        wear(&tool, &p).unwrap();
        assert!(wear(&gone, &p).is_err());
        assert!(Path::new(p.icon()).exists(), "tool wears it");
    }
}
