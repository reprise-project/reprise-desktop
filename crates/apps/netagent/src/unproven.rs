//! Smart card PINs NetworkManager saved in a profile before the card took them
//! ([`crate::remember::unproven`]), noted until the agent has made them never saved or seen the
//! card take them. The notes live in `$XDG_STATE_HOME/reprise/netagent-pins`, one line per profile
//! setting: its uuid, the setting and the PIN keys, never a PIN. An agent that stopped, or whose
//! change NetworkManager refused, makes them never saved at its next start.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// The PIN keys of `setting` of the profile `uuid` waiting to be made never saved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pending {
    pub uuid: String,
    pub setting: String,
    pub keys: Vec<String>,
}

/// Where the notes are kept; None without a state directory.
pub fn path() -> Option<PathBuf> {
    Some(
        reprisexdg::state_home()?
            .join("reprise")
            .join("netagent-pins"),
    )
}

/// A uuid, setting or key name as NetworkManager writes them.
fn name(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn parse(text: &str) -> Vec<Pending> {
    let line = |l: &str| {
        let mut words = l.split(' ');
        let (uuid, setting) = (words.next()?, words.next()?);
        let keys: Vec<String> = words.map(str::to_owned).collect();
        let named = name(uuid) && name(setting) && !keys.is_empty();
        (named && keys.iter().all(|k| name(k))).then(|| Pending {
            uuid: uuid.to_owned(),
            setting: setting.to_owned(),
            keys,
        })
    };
    text.lines().filter_map(line).collect()
}

fn render(all: &[Pending]) -> String {
    let line = |p: &Pending| format!("{} {} {}\n", p.uuid, p.setting, p.keys.join(" "));
    all.iter().map(line).collect()
}

/// The notes file is far smaller: a line per profile setting.
const READ_MAX: u64 = 1 << 20;

/// Rewrites the notes at `path` with `change`, under an flock on a `.lock` file beside it, as a
/// 0600 file in a folder made 0700. A link at `path` is replaced, never followed.
fn rewrite(path: &Path, change: impl FnOnce(&mut Vec<Pending>)) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(ErrorKind::InvalidInput.into());
    };
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    let mut lock_name = std::ffi::OsString::from(".");
    lock_name.push(name);
    lock_name.push(".lock");
    let lock = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(dir.join(lock_name))?;
    // SAFETY: a valid fd from the open file above; LOCK_EX blocks until the other editor is done.
    if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    let text = match reprisefs::ops::read_regular_nofollow(path, READ_MAX) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        // A link or another kind of file there is replaced by the rename.
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::InvalidInput) => {
            String::new()
        }
        Err(e) => return Err(e),
    };
    let mut all = parse(&text);
    change(&mut all);
    let out = render(&all);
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
    std::fs::File::open(dir)?.sync_all()
}

/// [`rewrite`], logging a failure.
fn edit(path: &Path, change: impl FnOnce(&mut Vec<Pending>)) {
    if let Err(e) = rewrite(path, change) {
        log::warn!(
            "{}: cannot note the PINs waiting to be dropped: {e}",
            path.display()
        );
    }
}

/// Notes `p` at `path`, in place of an earlier note for its uuid and setting. A note that can't
/// be written as a line is not noted.
pub fn note(path: &Path, p: &Pending) {
    if parse(&render(std::slice::from_ref(p))) != std::slice::from_ref(p) {
        log::warn!(
            "{} {}: not noted, a name NetworkManager never gives",
            p.uuid,
            p.setting
        );
        return;
    }
    edit(path, |all| {
        all.retain(|q| (&q.uuid, &q.setting) != (&p.uuid, &p.setting));
        all.push(p.clone());
    });
}

/// Drops the note for `setting` of the profile `uuid` at `path`.
pub fn clear(path: &Path, uuid: &str, setting: &str) {
    edit(path, |all| {
        all.retain(|q| (q.uuid.as_str(), q.setting.as_str()) != (uuid, setting))
    });
}

/// Every note at `path`, never read through a link; none when it can't be read. Lines that don't
/// read as a note are skipped.
pub fn load(path: &Path) -> Vec<Pending> {
    reprisefs::ops::read_regular_nofollow(path, READ_MAX)
        .map(|bytes| parse(&String::from_utf8_lossy(&bytes)))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pending(uuid: &str, keys: &[&str]) -> Pending {
        Pending {
            uuid: uuid.to_owned(),
            setting: "802-1x".to_owned(),
            keys: keys.iter().map(|k| (*k).to_owned()).collect(),
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("netagent-pins-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join("netagent-pins")
    }

    #[test]
    fn a_note_is_read_back_replaced_per_setting_and_cleared() {
        let path = scratch("notes");
        let a = pending("u-1", &["private-key-password"]);
        note(&path, &a);
        note(&path, &pending("u-2", &["client-cert-password"]));
        let again = pending("u-1", &["private-key-password", "client-cert-password"]);
        note(&path, &again);
        assert_eq!(
            load(&path),
            [pending("u-2", &["client-cert-password"]), again],
            "u-1's second note replaced its first"
        );
        clear(&path, "u-2", "802-1x");
        clear(&path, "u-1", "802-1x");
        assert_eq!(load(&path), []);
    }

    #[test]
    fn the_notes_are_the_users_alone_and_a_link_there_is_replaced() {
        use std::os::unix::fs::PermissionsExt;
        let path = scratch("private");
        let dir = path.parent().unwrap();
        let elsewhere = dir.with_extension("elsewhere");
        std::fs::write(&elsewhere, "u-9 802-1x pin\n").unwrap();
        std::fs::create_dir_all(dir).unwrap();
        std::os::unix::fs::symlink(&elsewhere, &path).unwrap();
        assert_eq!(load(&path), [], "a note is never read through a link");
        let _ = std::fs::remove_dir_all(dir);
        note(&path, &pending("u-1", &["pin"]));
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(dir), 0o700, "the folder made for the notes");
        assert_eq!(mode(&path), 0o600);
        std::os::unix::fs::symlink(&elsewhere, dir.join("link")).unwrap();
        std::fs::rename(dir.join("link"), &path).unwrap();
        note(&path, &pending("u-2", &["pin"]));
        let meta = std::fs::symlink_metadata(&path).unwrap();
        assert!(meta.is_file(), "the link at the notes is replaced");
        assert_eq!(meta.permissions().mode() & 0o777, 0o600);
        assert_eq!(load(&path), [pending("u-2", &["pin"])]);
        assert_eq!(
            std::fs::read_to_string(&elsewhere).unwrap(),
            "u-9 802-1x pin\n",
            "the link's target is left alone"
        );
        let _ = std::fs::remove_file(&elsewhere);
    }

    #[test]
    fn a_line_that_isnt_a_note_is_skipped() {
        let read = parse("u-1 802-1x pin\nu-2 802-1x\nu-3 802-1x ../key\n\nu-4 802-1x a b\n");
        assert_eq!(
            read,
            [pending("u-1", &["pin"]), pending("u-4", &["a", "b"])]
        );
        let path = scratch("names");
        note(&path, &pending("u 5", &["pin"]));
        assert_eq!(load(&path), [], "a uuid with a space is never noted");
    }
}
