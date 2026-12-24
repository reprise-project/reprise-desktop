//! Where Sticky Notes keeps its notes, for the program and for the login, which starts it only when
//! there is one.

use std::io;
use std::path::{Path, PathBuf};

/// `$XDG_DATA_HOME/reprise/notes`.
pub fn dir() -> Option<PathBuf> {
    Some(reprisexdg::data_home()?.join("reprise").join("notes"))
}

/// Whether `file` is a note's text, `<id>.txt`.
pub fn is_text(file: &Path) -> bool {
    file.extension().is_some_and(|e| e == "txt")
}

/// Whether `dir` holds a note; none when there is no `dir`.
pub fn any(dir: &Path) -> io::Result<bool> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    };
    for e in entries {
        if is_text(&e?.path()) {
            return Ok(true);
        }
    }
    Ok(false)
}
