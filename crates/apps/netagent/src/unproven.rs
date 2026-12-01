//! Smart card PINs NetworkManager saved in a profile before the card took them
//! ([`crate::remember::unproven`]), noted until the agent has made them never saved or seen the
//! card take them. The notes live in `$XDG_STATE_HOME/reprise/netagent-pins`, one line per profile
//! setting: its uuid, the setting, the note's own tag, the activation the PIN answered with the
//! NetworkManager run it belongs to, and the PIN keys, never a PIN. An agent that stopped, or
//! whose change NetworkManager refused, makes them never saved at its next start, unless that
//! activation is up as the profile's in the same run.
//! Each session of the user shares the file: a try at a note holds the file's lock and acts only
//! while its line, tag included, is still there, and a newer note for the setting replaces it.

use std::path::{Path, PathBuf};

use crate::statefile::{self, Held};

/// The PIN keys of `setting` of the profile `uuid` waiting to be made never saved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pending {
    pub uuid: String,
    pub setting: String,
    /// Tells this note from a later one for the same setting; empty in an untagged line.
    pub tag: String,
    /// The activation the PIN answered; none in a line without one.
    pub proof: Option<Proof>,
    pub keys: Vec<String>,
}

/// An active connection, as a path of NetworkManager's `run`: its paths repeat after a restart of
/// NetworkManager or of the computer, so they name an activation only in the run that gave them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proof {
    /// The boot id, NetworkManager's unique bus name, pid and start time, joined by commas.
    pub run: String,
    pub active: String,
}

impl Proof {
    fn valid(&self) -> bool {
        let run = self.run.len() <= 128
            && !self.run.is_empty()
            && (self.run.bytes()).all(|b| b.is_ascii_alphanumeric() || b"-,:._".contains(&b));
        let p = &self.active;
        let path = p.len() <= 128
            && p.starts_with('/')
            && (p.bytes()).all(|b| b.is_ascii_alphanumeric() || b == b'/' || b == b'_');
        run && path
    }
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
            proof: None,
            keys,
        }
    }

    /// This note, naming the activation `proof` the PIN answered; one that can't be written as
    /// words is left out.
    pub fn proven_by(mut self, proof: Proof) -> Pending {
        self.proof = proof.valid().then_some(proof);
        self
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
    statefile::path("netagent-pins")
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
        let proof = match words.peek()?.strip_prefix('^') {
            Some(run) => {
                words.next();
                let mut actives = Vec::new();
                while let Some(a) = words.peek().and_then(|w| w.strip_prefix('+')) {
                    actives.push(a.to_owned());
                    words.next();
                }
                // A proof that isn't one activation proves nothing, and the note stays.
                match &actives[..] {
                    [active] => Some(Proof {
                        run: run.to_owned(),
                        active: active.clone(),
                    })
                    .filter(Proof::valid),
                    _ => None,
                }
            }
            None => None,
        };
        let keys: Vec<String> = words.map(str::to_owned).collect();
        let named = name(uuid) && name(setting) && !keys.is_empty();
        (named && keys.iter().all(|k| name(k))).then(|| Pending {
            uuid: uuid.to_owned(),
            setting: setting.to_owned(),
            tag: tag.to_owned(),
            proof,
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
        let proof = match &p.proof {
            Some(Proof { run, active }) => format!(" ^{run} +{active}"),
            None => String::new(),
        };
        format!(
            "{} {}{tag}{proof} {}\n",
            p.uuid,
            p.setting,
            p.keys.join(" ")
        )
    };
    all.iter().map(line).collect()
}

/// Rewrites the notes at `path` with `change` ([`statefile::rewrite`]).
fn rewrite(path: &Path, change: impl FnOnce(&mut Vec<Pending>)) -> std::io::Result<()> {
    statefile::rewrite(path, |text| {
        let mut all = parse(text);
        change(&mut all);
        render(&all)
    })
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

/// Why a try at a note doesn't go on now ([`hold`]).
#[derive(Debug, PartialEq, Eq)]
pub enum Unheld {
    /// The note was dropped, or a later one replaced it: no try at it is due.
    Superseded,
    /// The notes couldn't be read or locked within [`statefile::LOCK_WAIT`]: this try is skipped.
    Busy,
}

/// The notes' lock at `path`, while note `p` is still there.
pub fn hold(path: &Path, p: &Pending) -> Result<Held, Unheld> {
    let held = statefile::lock(path).and_then(|held| Ok((statefile::read(path)?, held)));
    match held {
        Ok((text, held)) => match parse(&text).iter().any(|q| q.same(p)) {
            true => Ok(held),
            false => Err(Unheld::Superseded),
        },
        Err(e) => {
            log::warn!("{}: cannot read the PINs waiting: {e}", path.display());
            Err(Unheld::Busy)
        }
    }
}

/// Every note at `path`, never read through a link; none when it can't be read. Lines that don't
/// read as a note are skipped.
pub fn load(path: &Path) -> Vec<Pending> {
    statefile::read(path)
        .map(|text| parse(&text))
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
        assert!(hold(&path, &first).is_ok());
        let later = pending("u-1", &["pin"]);
        assert_ne!(first.tag, later.tag, "each note has its own tag");
        note(&path, &later);
        assert_eq!(
            hold(&path, &first).err(),
            Some(Unheld::Superseded),
            "a later note replaced it"
        );
        assert!(hold(&path, &later).is_ok());
    }

    #[test]
    fn a_note_waits_for_the_lock_a_try_holds() {
        let path = scratch("lock");
        let first = pending("u-1", &["pin"]);
        note(&path, &first);
        let held = hold(&path, &first).ok().unwrap();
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
        assert_eq!(hold(&path, &first).err(), Some(Unheld::Superseded));
    }

    #[test]
    fn a_lock_held_past_the_wait_fails_the_note_and_the_hold() {
        let path = scratch("stuck");
        let first = pending("u-1", &["pin"]);
        note(&path, &first);
        let _held = hold(&path, &first).ok().unwrap();
        let start = std::time::Instant::now();
        assert!(!note(&path, &pending("u-1", &["pin"])));
        assert_eq!(hold(&path, &first).err(), Some(Unheld::Busy));
        assert!(
            start.elapsed() < statefile::LOCK_WAIT * 3,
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
    fn a_note_names_the_activation_its_pin_answered_and_a_bad_proof_leaves_the_note_unproven() {
        let proof = Proof {
            run: "0d3f-77aa,:1.5,812,4410".into(),
            active: "/org/freedesktop/NetworkManager/ActiveConnection/3".into(),
        };
        let p = pending("u-1", &["pin"]).proven_by(proof.clone());
        assert_eq!(p.proof.as_ref(), Some(&proof));
        let line = render(std::slice::from_ref(&p));
        assert_eq!(
            line,
            format!(
                "u-1 802-1x @{} ^0d3f-77aa,:1.5,812,4410 +/org/freedesktop/NetworkManager/ActiveConnection/3 pin\n",
                p.tag
            )
        );
        assert_eq!(parse(&line), [p]);
        let read = parse(concat!(
            "u-2 802-1x @0a1b pin\n",
            "u-3 802-1x pin\n",
            "u-4 802-1x ^r +/a/../b pin\n",
            "u-5 802-1x ^r +/a/1 +/a/2 pin\n",
            "u-6 802-1x ^r pin\n",
        ));
        let found: Vec<_> = read.iter().map(|q| (&*q.uuid, q.proof.is_none())).collect();
        assert_eq!(
            found,
            [
                ("u-2", true),
                ("u-3", true),
                ("u-4", true),
                ("u-5", true),
                ("u-6", true)
            ],
            "a path that isn't one activation's leaves its note without a proof"
        );
        let none = Proof {
            run: "r".into(),
            active: String::new(),
        };
        assert_eq!(pending("u-1", &["pin"]).proven_by(none).proof, None);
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
            proof: None,
            keys: keys.iter().map(|k| (*k).to_owned()).collect(),
        };
        assert_eq!(
            read,
            [line("u-1", "", &["pin"]), line("u-4", "0a1b", &["a", "b"])]
        );
        assert_eq!(render(&read), "u-1 802-1x pin\nu-4 802-1x @0a1b a b\n");
        let path = scratch("names");
        assert!(!note(&path, &pending("u 5", &["pin"])));
        assert!(
            !note(&path, &pending("u-1", &["^x"])),
            "a key that reads as a run"
        );
        assert_eq!(load(&path), [], "a uuid with a space is never noted");
    }
}
