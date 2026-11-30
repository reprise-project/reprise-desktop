//! Smart card PINs NetworkManager saved in a profile before the card took them
//! ([`crate::remember::unproven`]), noted until the agent has made them never saved or seen the
//! card take them. The notes live in `$XDG_STATE_HOME/reprise/netagent-pins`, one line per profile
//! setting: its uuid, the setting, the note's own tag and the PIN keys, never a PIN. An agent that
//! stopped, or whose change NetworkManager refused, makes them never saved at its next start.
//! Each session of the user shares the file: a try at a note holds the file's lock and acts only
//! while its line, tag included, is still there, and a newer note for the setting replaces it.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// The PIN keys of `setting` of the profile `uuid` waiting to be made never saved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pending {
    pub uuid: String,
    pub setting: String,
    /// Tells this note from a later one for the same setting; empty in an untagged line.
    pub tag: String,
    pub keys: Vec<String>,
}

impl Pending {
    /// A note with a fresh tag.
    pub fn new(uuid: &str, setting: &str, keys: Vec<String>) -> Pending {
        use std::hash::{BuildHasher, Hasher};
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let mut h = std::hash::RandomState::new().build_hasher();
        h.write_u32(std::process::id());
        h.write_u64(NEXT.fetch_add(1, Ordering::Relaxed));
        let since = std::time::SystemTime::UNIX_EPOCH
            .elapsed()
            .unwrap_or_default();
        h.write_u128(since.as_nanos());
        Pending {
            uuid: uuid.to_owned(),
            setting: setting.to_owned(),
            tag: format!("{:016x}", h.finish()),
            keys,
        }
    }

    fn same(&self, other: &Pending) -> bool {
        (&self.uuid, &self.setting, &self.tag) == (&other.uuid, &other.setting, &other.tag)
    }

    fn setting_of(&self, other: &Pending) -> bool {
        (&self.uuid, &self.setting) == (&other.uuid, &other.setting)
    }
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
        let mut words = l.split(' ').peekable();
        let (uuid, setting) = (words.next()?, words.next()?);
        let tag = match words.peek()?.strip_prefix('@') {
            Some(tag) => {
                words.next();
                name(tag).then_some(tag)?
            }
            None => "",
        };
        let keys: Vec<String> = words.map(str::to_owned).collect();
        let named = name(uuid) && name(setting) && !keys.is_empty();
        (named && keys.iter().all(|k| name(k))).then(|| Pending {
            uuid: uuid.to_owned(),
            setting: setting.to_owned(),
            tag: tag.to_owned(),
            keys,
        })
    };
    text.lines().filter_map(line).collect()
}

fn render(all: &[Pending]) -> String {
    let line = |p: &Pending| {
        let tag = match p.tag.as_str() {
            "" => String::new(),
            tag => format!(" @{tag}"),
        };
        format!("{} {}{tag} {}\n", p.uuid, p.setting, p.keys.join(" "))
    };
    all.iter().map(line).collect()
}

/// The notes file is far smaller: a line per profile setting.
const READ_MAX: u64 = 1 << 20;

/// The notes' lock, held while it is open: an flock on a 0600 `.lock` file beside `path`, whose
/// folder is made 0700 when missing. Taking it waits up to [`LOCK_WAIT`] for another holder, in
/// this process or another.
pub struct Held {
    _lock: std::fs::File,
}

/// How long taking the notes' lock waits, so a holder that keeps it can't stall the agent's start
/// or a card PIN's reply.
const LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(2);
/// How often that wait tries the lock again.
const LOCK_RETRY: std::time::Duration = std::time::Duration::from_millis(20);

fn lock(path: &Path) -> std::io::Result<Held> {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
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

/// The notes at `path`, read under its lock; a link or another kind of file there reads as none.
fn read_held(path: &Path, _held: &Held) -> std::io::Result<String> {
    match reprisefs::ops::read_regular_nofollow(path, READ_MAX) {
        Ok(bytes) => Ok(String::from_utf8_lossy(&bytes).into_owned()),
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::InvalidInput) => {
            Ok(String::new())
        }
        Err(e) => Err(e),
    }
}

/// Rewrites the notes at `path` with `change`, under its lock, as a 0600 file. A link at `path`
/// is replaced, never followed.
fn rewrite(path: &Path, change: impl FnOnce(&mut Vec<Pending>)) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;
    let held = lock(path)?;
    let text = read_held(path, &held)?;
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
    let dir = path.parent().ok_or(ErrorKind::InvalidInput)?;
    std::fs::File::open(dir)?.sync_all()
}

/// Notes `p` at `path`, in place of an earlier note for its uuid and setting; whether it was
/// written. A note that can't be written as a line is not noted.
pub fn note(path: &Path, p: &Pending) -> bool {
    if parse(&render(std::slice::from_ref(p))) != std::slice::from_ref(p) {
        log::warn!(
            "{} {}: not noted, a name NetworkManager never gives",
            p.uuid,
            p.setting
        );
        return false;
    }
    let out = rewrite(path, |all| {
        all.retain(|q| !q.setting_of(p));
        all.push(p.clone());
    });
    if let Err(e) = &out {
        log::warn!(
            "{}: cannot note the PINs waiting to be dropped: {e}",
            path.display()
        );
    }
    out.is_ok()
}

/// Drops the note `p` at `path`; a later note for its setting stays.
pub fn clear(path: &Path, p: &Pending) {
    if let Err(e) = rewrite(path, |all| all.retain(|q| !q.same(p))) {
        log::warn!(
            "{}: cannot drop a note of the PINs waiting: {e}",
            path.display()
        );
    }
}

/// The notes' lock at `path`, while note `p` is still there; None once it was dropped or
/// replaced, or the notes can't be read or locked within [`LOCK_WAIT`].
pub fn hold(path: &Path, p: &Pending) -> Option<Held> {
    let held = lock(path).and_then(|held| Ok((read_held(path, &held)?, held)));
    match held {
        Ok((text, held)) => parse(&text).iter().any(|q| q.same(p)).then_some(held),
        Err(e) => {
            log::warn!("{}: cannot read the PINs waiting: {e}", path.display());
            None
        }
    }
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
        let keys = keys.iter().map(|k| (*k).to_owned()).collect();
        Pending::new(uuid, "802-1x", keys)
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
        assert!(note(&path, &a));
        let b = pending("u-2", &["client-cert-password"]);
        note(&path, &b);
        let again = pending("u-1", &["private-key-password", "client-cert-password"]);
        note(&path, &again);
        assert_eq!(
            load(&path),
            [b.clone(), again.clone()],
            "u-1's second note replaced its first"
        );
        clear(&path, &a);
        assert_eq!(
            load(&path).len(),
            2,
            "clearing the first note leaves the second"
        );
        clear(&path, &b);
        clear(&path, &again);
        assert_eq!(load(&path), []);
    }

    #[test]
    fn a_note_is_held_only_while_it_is_the_settings_latest() {
        let path = scratch("hold");
        let first = pending("u-1", &["pin"]);
        note(&path, &first);
        assert!(hold(&path, &first).is_some());
        let later = pending("u-1", &["pin"]);
        assert_ne!(first.tag, later.tag, "each note has its own tag");
        note(&path, &later);
        assert!(hold(&path, &first).is_none(), "a later note replaced it");
        assert!(hold(&path, &later).is_some());
    }

    #[test]
    fn a_note_waits_for_the_lock_a_try_holds() {
        let path = scratch("lock");
        let first = pending("u-1", &["pin"]);
        note(&path, &first);
        let held = hold(&path, &first).unwrap();
        let (done, noted) = std::sync::mpsc::channel();
        let (at, later) = (path.clone(), pending("u-1", &["pin"]));
        std::thread::spawn(move || {
            note(&at, &later);
            let _ = done.send(());
        });
        let wait = std::time::Duration::from_millis(300);
        assert!(
            noted.recv_timeout(wait).is_err(),
            "the note waits for the try"
        );
        assert_eq!(load(&path), std::slice::from_ref(&first));
        drop(held);
        noted.recv_timeout(wait * 10).unwrap();
        assert!(hold(&path, &first).is_none());
    }

    #[test]
    fn a_lock_held_past_the_wait_fails_the_note_and_the_hold() {
        let path = scratch("stuck");
        let first = pending("u-1", &["pin"]);
        note(&path, &first);
        let _held = hold(&path, &first).unwrap();
        let start = std::time::Instant::now();
        assert!(!note(&path, &pending("u-1", &["pin"])));
        assert!(hold(&path, &first).is_none());
        assert!(
            start.elapsed() < LOCK_WAIT * 3,
            "each gives up after its wait"
        );
        assert_eq!(load(&path), [first]);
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
        let u2 = pending("u-2", &["pin"]);
        note(&path, &u2);
        let meta = std::fs::symlink_metadata(&path).unwrap();
        assert!(meta.is_file(), "the link at the notes is replaced");
        assert_eq!(meta.permissions().mode() & 0o777, 0o600);
        assert_eq!(load(&path), [u2]);
        assert_eq!(
            std::fs::read_to_string(&elsewhere).unwrap(),
            "u-9 802-1x pin\n",
            "the link's target is left alone"
        );
        let _ = std::fs::remove_file(&elsewhere);
    }

    #[test]
    fn a_line_that_isnt_a_note_is_skipped() {
        let read = parse(concat!(
            "u-1 802-1x pin\n",
            "u-2 802-1x\n",
            "u-3 802-1x ../key\n",
            "\n",
            "u-4 802-1x @0a1b a b\n",
            "u-5 802-1x @ pin\n",
            "u-6 802-1x @0a1b\n",
        ));
        let line = |uuid: &str, tag: &str, keys: &[&str]| Pending {
            uuid: uuid.into(),
            setting: "802-1x".into(),
            tag: tag.into(),
            keys: keys.iter().map(|k| (*k).to_owned()).collect(),
        };
        assert_eq!(
            read,
            [line("u-1", "", &["pin"]), line("u-4", "0a1b", &["a", "b"])]
        );
        assert_eq!(render(&read), "u-1 802-1x pin\nu-4 802-1x @0a1b a b\n");
        let path = scratch("names");
        assert!(!note(&path, &pending("u 5", &["pin"])));
        assert_eq!(load(&path), [], "a uuid with a space is never noted");
    }
}
