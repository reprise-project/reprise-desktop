//! The agent's small text files in `$XDG_STATE_HOME/reprise`, shared by the user's sessions: read
//! without a lock, as a write replaces the whole file, and changed under one ([`StateFile::lock`]).

use reprisefs::flock::{self, Locked};
use std::io::ErrorKind;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// Made when missing. Group and other access is taken off it, for the desktop's other files too.
pub fn dir(state_home: &Path) -> std::io::Result<PathBuf> {
    let dir = state_home.join("reprise");
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir)?;
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
    Ok(dir)
}

/// Names this computer's files in a home other computers share.
pub fn machine_id() -> Option<String> {
    let text = std::fs::read_to_string("/etc/machine-id").ok()?;
    let id = text.trim();
    (id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())).then(|| id.to_owned())
}

/// The files are far smaller: a line per profile.
const READ_MAX: u64 = 1 << 20;

/// So a holder that keeps the lock can't stall the agent's start or a reply.
pub const LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

#[derive(Clone)]
pub struct StateFile(pub PathBuf);

impl std::fmt::Display for StateFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.display().fmt(f)
    }
}

impl StateFile {
    /// Waits up to [`LOCK_WAIT`] for another holder, in this process or another.
    pub fn lock(&self) -> std::io::Result<Locked> {
        let name = self.0.file_name().unwrap_or_default().to_string_lossy();
        flock::hold(&self.0.with_file_name(format!(".{name}.lock")), Some(LOCK_WAIT))
    }

    /// Empty when there is none.
    pub fn read(&self) -> std::io::Result<String> {
        match reprisefs::ops::read_regular(&self.0, READ_MAX) {
            Ok(bytes) => Ok(String::from_utf8_lossy(&bytes).into_owned()),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(String::new()),
            Err(e) => Err(e),
        }
    }

    pub fn rewrite(&self, change: impl FnOnce(&str) -> String) -> std::io::Result<()> {
        let _held = self.lock()?;
        let text = self.read()?;
        let out = change(&text);
        if out == text {
            return Ok(());
        }
        reprisefs::ops::write_private(&self.0, out.as_bytes())
    }
}

#[cfg(test)]
pub fn scratch(test: &str, name: &str) -> StateFile {
    let dir = std::env::temp_dir().join(format!("netagent-{}-{test}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    StateFile(dir.join(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_folder_and_its_files_are_closed_to_other_users() {
        let home = scratch("mode", "home").0;
        let open = std::fs::Permissions::from_mode(0o777);
        std::fs::create_dir_all(home.join("reprise")).unwrap();
        std::fs::set_permissions(home.join("reprise"), open).unwrap();
        let marks = StateFile(dir(&home).unwrap().join("marks"));
        marks.rewrite(|_| "u-1\n".into()).unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(marks.0.parent().unwrap()), 0o700);
        assert_eq!(mode(&marks.0), 0o600);
        let _ = std::fs::remove_dir_all(home.parent().unwrap());
    }
}
