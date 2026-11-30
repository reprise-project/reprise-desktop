//! The Remote Desktop passwords as NT hashes, in a root-only file of `user uid HEX MIN` lines,
//! MIN the minimum length in force when the password was set.

use std::io;
use std::path::Path;

use zeroize::Zeroizing;

use crate::atomic;
use crate::daemon::StoredPassword;

pub const STORE: &str = "/var/lib/reprise-login/remote-passwords";
/// The minimum of a line that has no MIN, written before the store kept one.
const UNRECORDED_MIN: usize = 8;

/// The passwords in `path`; none when it is missing, an error when it can't be read. A
/// malformed line is skipped and logged by its number only, as it may hold a typed password.
pub fn load(path: &Path) -> io::Result<Vec<StoredPassword>> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => Zeroizing::new(text),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut all = Vec::new();
    for (n, line) in text.lines().enumerate() {
        if line.is_empty() {
            continue;
        }
        match parse(line) {
            Some(p) => all.push(p),
            None => log::warn!("{}: line {} is malformed; skipped", path.display(), n + 1),
        }
    }
    Ok(all)
}

fn parse(line: &str) -> Option<StoredPassword> {
    let mut fields = line.split(' ');
    let (user, uid, hash) = (fields.next()?, fields.next()?, fields.next()?);
    let min_len = match fields.next() {
        None => UNRECORDED_MIN,
        Some(min) => min.parse().ok()?,
    };
    let hex = |b: u8| b.is_ascii_digit() || (b'A'..=b'F').contains(&b);
    if fields.next().is_some() || user.is_empty() || hash.len() != 32 || !hash.bytes().all(hex) {
        return None;
    }
    Some(StoredPassword {
        user: user.into(),
        uid: uid.parse().ok()?,
        nt_hash: Zeroizing::new(hash.into()),
        min_len,
    })
}

/// Replaces `path` with `all`, the file 0600; a missing directory is made 0700.
pub fn save(path: &Path, all: &[StoredPassword]) -> io::Result<()> {
    // Sized for a 10-digit uid up front: a reallocation would free an unzeroed copy of the hashes.
    let len = all
        .iter()
        .map(|p| p.user.len() + 2 + 10 + p.nt_hash.len() + 1 + 20 + 1)
        .sum();
    let mut text = Zeroizing::new(String::with_capacity(len));
    for p in all {
        text.push_str(&format!("{} {} ", p.user, p.uid));
        text.push_str(&p.nt_hash);
        text.push_str(&format!(" {}\n", p.min_len));
    }
    atomic::replace(path, text.as_bytes(), 0o700, 0o600)
}

/// The entries of `all` but those whose name `uid_of` finds on another uid; one it misses or
/// fails for is kept, and the daemon drops it once the account stays missing.
pub fn current(
    all: Vec<StoredPassword>,
    uid_of: impl Fn(&str) -> io::Result<Option<u32>>,
) -> Vec<StoredPassword> {
    let keep = |p: &StoredPassword| match uid_of(&p.user) {
        Ok(None) => true,
        Ok(uid) if uid == Some(p.uid) => true,
        Ok(_) => {
            log::info!(
                "dropping {}'s Remote Desktop password: uid {} is no longer theirs",
                p.user,
                p.uid
            );
            false
        }
        Err(e) => {
            log::warn!(
                "looking up {}: {e}; keeping their Remote Desktop password",
                p.user
            );
            true
        }
    };
    all.into_iter().filter(keep).collect()
}

#[cfg(test)]
mod tests {
    use std::fs::Permissions;
    use std::os::unix::fs::PermissionsExt;

    use repriselogin::account::{MIN_REMOTE_PASSWORD, nt_hash};

    use super::*;

    fn stored(user: &str, uid: u32, password: &str) -> StoredPassword {
        StoredPassword {
            user: user.into(),
            uid,
            nt_hash: nt_hash(password),
            min_len: MIN_REMOTE_PASSWORD,
        }
    }

    fn mode(path: &Path) -> u32 {
        std::fs::metadata(path).unwrap().permissions().mode() & 0o7777
    }

    #[test]
    fn the_store_round_trips_and_is_owner_only() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("reprise-login");
        let path = dir.join("remote-passwords");
        let all = vec![
            stored("anna", 1001, "anna-remote"),
            stored("bert", 1002, "b"),
        ];
        save(&path, &all).unwrap();
        assert_eq!(load(&path).unwrap(), all);
        assert_eq!(mode(&dir), 0o700, "the directory");
        assert_eq!(mode(&path), 0o600, "the file");
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            format!(
                "anna 1001 {} 12\nbert 1002 {} 12\n",
                *nt_hash("anna-remote"),
                *nt_hash("b")
            )
        );
        save(&path, &all[1..]).unwrap();
        assert_eq!(load(&path).unwrap(), all[1..]);
        let names: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["remote-passwords"]);
    }

    #[test]
    fn a_malformed_line_is_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("remote-passwords");
        let hash = nt_hash("password");
        let lower = hash.to_lowercase();
        let short = &hash[..31];
        std::fs::write(
            &path,
            format!(
                "anna 1001 {} 12\n\
                 bert 1002\n\
                 carl x {}\n\
                 dora 1004 {lower}\n\
                 emil 1005 {short}\n\
                 fred 1006 {} extra\n\
                 \n\
                 gina 1007 {} 12\n\
                 hans 1008 {} x\n",
                *hash, *hash, *hash, *hash, *hash
            ),
        )
        .unwrap();
        assert_eq!(
            load(&path).unwrap(),
            vec![
                stored("anna", 1001, "password"),
                stored("gina", 1007, "password")
            ]
        );
    }

    #[test]
    fn a_line_without_a_minimum_was_set_under_eight_characters() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("remote-passwords");
        std::fs::write(&path, format!("anna 1001 {}\n", *nt_hash("password"))).unwrap();
        assert_eq!(
            load(&path).unwrap(),
            vec![StoredPassword {
                min_len: 8,
                ..stored("anna", 1001, "password")
            }]
        );
    }

    #[test]
    fn a_missing_store_is_empty_and_an_unreadable_one_an_error() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(load(&dir.path().join("missing")).unwrap(), vec![]);
        let path = dir.path().join("remote-passwords");
        let mut text = format!("anna 1001 {}\n", *nt_hash("password")).into_bytes();
        text.extend_from_slice(b"b\xe9rt 1002 x\n");
        std::fs::write(&path, text).unwrap();
        assert!(load(&path).is_err(), "a non-UTF-8 byte fails the read");
    }

    #[test]
    fn a_planted_tmp_symlink_is_replaced_and_its_target_kept() {
        let dir = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let victim = elsewhere.path().join("victim");
        std::fs::write(&victim, "victim").unwrap();
        std::fs::set_permissions(&victim, Permissions::from_mode(0o644)).unwrap();
        let path = dir.path().join("remote-passwords");
        let tmp = dir.path().join("remote-passwords.tmp");
        std::os::unix::fs::symlink(&victim, &tmp).unwrap();
        let all = vec![stored("anna", 1001, "anna-remote")];
        save(&path, &all).unwrap();
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "victim");
        assert_eq!(mode(&victim), 0o644);
        assert_eq!(load(&path).unwrap(), all);
        assert_eq!(mode(&path), 0o600);
        assert!(std::fs::symlink_metadata(&tmp).is_err(), "no tmp is left");
    }

    #[test]
    fn a_failed_save_leaves_no_tmp() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("remote-passwords");
        std::fs::create_dir(&path).unwrap();
        std::fs::write(path.join("keep"), "").unwrap();
        assert!(save(&path, &[stored("anna", 1001, "anna-remote")]).is_err());
        let names: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["remote-passwords"]);
    }

    #[test]
    fn only_entries_whose_name_now_has_another_uid_are_dropped() {
        let all = vec![
            stored("anna", 1001, "a"),
            stored("bert", 1002, "b"),
            stored("carl", 1003, "c"),
            stored("dora", 1004, "d"),
        ];
        let kept = current(all.clone(), |user| match user {
            "anna" => Ok(Some(1001)),
            "bert" => Ok(Some(1010)),
            "carl" => Ok(None),
            _ => Err(io::Error::other("NSS is down")),
        });
        assert_eq!(
            kept,
            vec![all[0].clone(), all[2].clone(), all[3].clone()],
            "an account not found may be one NSS cannot reach for now"
        );
    }
}
