//! The profiles seen shared with another user ([`crate::model::Expected::shared`]), kept in
//! `$XDG_STATE_HOME/reprise/netagent-shared`, one uuid per line, so an agent that starts after a
//! change made such a profile the user's alone still keeps only typed values in its saves. Each
//! session of the user shares the file. A mark costs only "a key edited outside Network
//! Connections isn't kept", so a uuid goes only once NetworkManager no longer has its profile.

use std::path::{Path, PathBuf};

use crate::statefile;

/// Where the marks are kept; None without a state directory.
pub fn path() -> Option<PathBuf> {
    statefile::path("netagent-shared")
}

/// A uuid that can be written as a line.
fn writable(uuid: &str) -> bool {
    !uuid.is_empty()
        && uuid.len() <= crate::model::UUID_MAX
        && uuid
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn parse(text: &str) -> Vec<&str> {
    text.lines().filter(|l| writable(l)).collect()
}

/// Every mark at `path`; none when it can't be read. Lines that aren't a uuid are skipped.
pub fn load(path: &Path) -> Vec<String> {
    let text = statefile::read(path).unwrap_or_default();
    parse(&text).into_iter().map(str::to_owned).collect()
}

/// Marks `uuid` at `path`; whether it is there now.
pub fn add(path: &Path, uuid: &str) -> bool {
    if !writable(uuid) {
        log::warn!("{uuid:?}: the shared profile stays marked only until the agent stops");
        return false;
    }
    let out = statefile::rewrite(path, |text| {
        let mut all = parse(text);
        if !all.contains(&uuid) {
            all.push(uuid);
        }
        all.iter().map(|u| format!("{u}\n")).collect()
    });
    if let Err(e) = &out {
        log::warn!("{}: cannot mark a shared profile: {e}", path.display());
    }
    out.is_ok()
}

/// Drops the marks of `gone` at `path`.
pub fn remove(path: &Path, gone: &[String]) {
    let out = statefile::rewrite(path, |text| {
        let all = parse(text).into_iter();
        let kept = all.filter(|u| !gone.iter().any(|g| g == u));
        kept.map(|u| format!("{u}\n")).collect()
    });
    if let Err(e) = out {
        log::warn!(
            "{}: cannot drop the marks of removed profiles: {e}",
            path.display()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("netagent-shared-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join("netagent-shared")
    }

    #[test]
    fn a_mark_is_kept_once_and_dropped_only_for_the_profiles_gone() {
        let path = scratch("marks");
        assert!(add(&path, "u-1"));
        assert!(add(&path, "u-2"));
        assert!(add(&path, "u-1"));
        assert_eq!(load(&path), ["u-1", "u-2"]);
        remove(&path, &["u-1".into(), "u-9".into()]);
        assert_eq!(load(&path), ["u-2"]);
    }

    #[test]
    fn the_marks_are_the_users_alone_and_a_line_that_isnt_a_uuid_is_skipped() {
        use std::os::unix::fs::PermissionsExt;
        let path = scratch("private");
        assert!(!add(&path, "u 1"), "a uuid with a space is never written");
        assert!(add(&path, "u-1"));
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(path.parent().unwrap()), 0o700);
        assert_eq!(mode(&path), 0o600);
        std::fs::write(&path, "u-1\n../x\n\nu-2\n").unwrap();
        assert_eq!(load(&path), ["u-1", "u-2"]);
    }
}
