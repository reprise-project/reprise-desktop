//! The account numbers given out so far: the highest uid or gid of a person's account or group
//! this computer has had. A new account gets a higher one, so no file a deleted account left
//! anywhere becomes the next account's.
//!
//! useradd and adduser look only at the accounts there are, and give the number of the last
//! deleted one out again.

use std::ffi::CStr;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};

use crate::{IDS, c_name, cvt, open_at, why};

/// The helper's own folder, root's with mode 0700: another user who could open it could hold its
/// lock.
pub const FOLDER: &str = "/var/lib/reprise-accounts";

const FILE: &CStr = c"last-id";
const NEW: &CStr = c"last-id.new";

/// The user databases, and the copies shadow keeps of them from before its last change: an account
/// userdel just removed is in those.
const DATABASES: [&str; 4] = ["passwd", "group", "passwd-", "group-"];

/// The open folder, locked against another run of the helper until dropped, and the path of the
/// number in it.
pub struct Numbers(OwnedFd, PathBuf);

impl Numbers {
    /// Opens `folder`, made when missing; refused unless it is `owner`'s alone.
    pub fn open(folder: &Path, owner: u32) -> Result<Numbers, String> {
        let told = |e: io::Error| format!("{folder:?}: {}", why(&e));
        match std::fs::DirBuilder::new().mode(0o700).create(folder) {
            Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(told(e)),
            _ => {}
        }
        let name = c_name(folder.as_os_str()).map_err(told)?;
        let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW;
        let dir = open_at(libc::AT_FDCWD, &name, flags).map_err(told)?;
        let file = File::from(dir);
        owned_alone(&file, owner).map_err(|e| format!("{folder:?}: {e}"))?;
        // SAFETY: `file` is open.
        cvt(unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) }).map_err(told)?;
        Ok(Numbers(file.into(), folder.join("last-id")))
    }

    /// The number kept, `None` before the first.
    fn kept(&self, owner: u32) -> Result<Option<u32>, String> {
        let told = |e: io::Error| self.told(&why(&e));
        let flags = libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK;
        let mut file = match open_at(self.0.as_raw_fd(), FILE, flags) {
            Ok(fd) => File::from(fd),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(told(e)),
        };
        owned_alone(&file, owner).map_err(|e| self.told(&e))?;
        let mut text = String::new();
        (&mut file)
            .take(32)
            .read_to_string(&mut text)
            .map_err(told)?;
        text.strip_suffix('\n')
            .filter(|t| t.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|t| t.parse().ok())
            .filter(|n| IDS.contains(n))
            .map(Some)
            .ok_or_else(|| {
                let (first, last) = (IDS.start(), IDS.end());
                self.told(&format!(
                    "not one line with a number from {first} to {last}"
                ))
            })
    }

    /// `why` after the file's name, a sentence of its own: whoever reads it has to repair the file by
    /// hand.
    fn told(&self, why: &str) -> String {
        format!("The last account number, {:?}: {why}", self.1)
    }

    fn keep(&self, n: u32) -> io::Result<()> {
        let dir = self.0.as_raw_fd();
        let flags = libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC | libc::O_NOFOLLOW;
        // SAFETY: `NEW` is NUL-terminated and `dir` open; a non-negative return is a new
        // descriptor we own.
        let mut file = unsafe {
            let fd = cvt(libc::openat(
                dir,
                NEW.as_ptr(),
                flags | libc::O_CLOEXEC,
                0o600,
            ))?;
            <File as std::os::fd::FromRawFd>::from_raw_fd(fd)
        };
        file.write_all(format!("{n}\n").as_bytes())?;
        file.sync_all()?;
        // SAFETY: both names are NUL-terminated and `dir` is open.
        cvt(unsafe { libc::renameat(dir, NEW.as_ptr(), dir, FILE.as_ptr()) })?;
        // SAFETY: `dir` is open.
        cvt(unsafe { libc::fsync(dir) }).map(drop)
    }

    /// The highest number given out, that of the databases in `etc` included, which is kept.
    pub fn raise(&self, etc: &Path, owner: u32) -> Result<u32, String> {
        let kept = self.kept(owner)?;
        let mut highest = kept.unwrap_or(IDS.start() - 1);
        for name in DATABASES {
            let path = etc.join(name);
            match std::fs::read(&path) {
                Ok(text) => highest = highest.max(highest_in(&String::from_utf8_lossy(&text))),
                Err(e) if name.ends_with('-') && e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(format!("{path:?}: {}", why(&e))),
            }
        }
        if kept != Some(highest) && IDS.contains(&highest) {
            self.keep(highest).map_err(|e| self.told(&why(&e)))?;
        }
        Ok(highest)
    }

    /// A number no account or group had, kept as given out before it is told: a run that stops
    /// after this loses the number and never repeats it. `free` asks passwd and group, which may
    /// hold more than their files.
    pub fn next(
        &self,
        etc: &Path,
        owner: u32,
        free: impl Fn(u32) -> io::Result<bool>,
    ) -> Result<u32, String> {
        let mut n = self.raise(etc, owner)?;
        loop {
            n += 1;
            if !IDS.contains(&n) {
                return Err(format!(
                    "every account number up to {} was given out",
                    IDS.end()
                ));
            }
            if free(n).map_err(|e| format!("id {n}: {}", why(&e)))? {
                break;
            }
        }
        self.keep(n).map_err(|e| self.told(&why(&e)))?;
        Ok(n)
    }
}

/// The highest id of a person's account or group in the passwd or group file `text`, else the
/// number before the first.
fn highest_in(text: &str) -> u32 {
    text.lines()
        .filter_map(|l| l.split(':').nth(2)?.parse().ok())
        .filter(|id| IDS.contains(id))
        .max()
        .unwrap_or(IDS.start() - 1)
}

fn owned_alone(file: &File, owner: u32) -> Result<(), String> {
    let m = file.metadata().map_err(|e| why(&e))?;
    if m.uid() == owner && m.mode() & 0o077 == 0 {
        Ok(())
    } else {
        Err("not root's alone".into())
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    fn me() -> u32 {
        // SAFETY: geteuid cannot fail.
        unsafe { libc::geteuid() }
    }

    struct Computer(tempfile::TempDir);

    impl Computer {
        /// passwd with accounts of `uids` and group with the same ids.
        fn new(uids: &[u32]) -> Computer {
            let c = Computer(tempfile::tempdir().unwrap());
            c.write("passwd", uids);
            c.write("group", uids);
            c
        }

        fn write(&self, file: &str, ids: &[u32]) {
            let mut text = String::from("root:x:0:0::/root:/bin/sh\nnobody:x:65534:65534::/:\n");
            for id in ids {
                text.push_str(&format!("u{id}:x:{id}:{id}::/srv/u{id}:/bin/sh\n"));
            }
            std::fs::write(self.0.path().join(file), text).unwrap();
        }

        fn numbers(&self) -> Result<Numbers, String> {
            Numbers::open(&self.0.path().join("state"), me())
        }

        fn next(&self) -> Result<u32, String> {
            self.numbers()?.next(self.0.path(), me(), |_| Ok(true))
        }

        fn state(&self) -> std::path::PathBuf {
            self.0.path().join("state/last-id")
        }
    }

    #[test]
    fn a_deleted_account_s_number_is_not_given_out_again() {
        let c = Computer::new(&[1000, 1003]);
        assert_eq!(c.next(), Ok(1004));
        // The account was made and deleted again: passwd is as before.
        assert_eq!(c.next(), Ok(1005));
        assert_eq!(std::fs::read_to_string(c.state()).unwrap(), "1005\n");
        assert_eq!(std::fs::metadata(c.state()).unwrap().mode() & 0o777, 0o600);
    }

    #[test]
    fn the_first_account_gets_the_first_number() {
        assert_eq!(Computer::new(&[]).next(), Ok(1000));
    }

    #[test]
    fn an_account_or_group_only_the_copies_before_the_last_change_hold_counts() {
        for file in ["passwd-", "group-", "group"] {
            let c = Computer::new(&[1000]);
            c.write(file, &[1000, 1007]);
            assert_eq!(c.next(), Ok(1008), "{file}");
        }
    }

    #[test]
    fn a_run_that_makes_no_account_keeps_what_the_databases_say() {
        let c = Computer::new(&[1000, 1007]);
        assert_eq!(c.numbers().unwrap().raise(c.0.path(), me()), Ok(1007));
        c.write("passwd", &[1000]);
        c.write("group", &[1000]);
        assert_eq!(c.next(), Ok(1008));
    }

    #[test]
    fn an_id_the_databases_files_do_not_hold_is_passed_over() {
        let c = Computer::new(&[1000]);
        let taken = |id| Ok(![1001, 1002].contains(&id));
        assert_eq!(c.numbers().unwrap().next(c.0.path(), me(), taken), Ok(1003));
        let unread = |_| Err(io::Error::from_raw_os_error(libc::EIO));
        assert!(c.numbers().unwrap().next(c.0.path(), me(), unread).is_err());
    }

    #[test]
    fn past_the_last_number_nothing_is_given_out() {
        let c = Computer::new(&[59998]);
        assert_eq!(c.next(), Ok(59999));
        assert!(c.next().is_err());
        assert!(c.next().is_err());
    }

    #[test]
    fn a_kept_number_that_cannot_be_trusted_stops_the_run() {
        for bad in [
            "",
            "1005",
            "x\n",
            "999\n",
            "60000\n",
            "1005\n1006\n",
            "+1005\n",
        ] {
            let c = Computer::new(&[1000]);
            c.next().unwrap();
            std::fs::write(c.state(), bad).unwrap();
            let told = c.next().unwrap_err();
            assert!(told.contains(c.state().to_str().unwrap()), "{told}");
            assert_eq!(std::fs::read_to_string(c.state()).unwrap(), bad);
        }
        let c = Computer::new(&[1000]);
        c.next().unwrap();
        std::fs::set_permissions(c.state(), std::fs::Permissions::from_mode(0o620)).unwrap();
        assert!(c.next().is_err(), "others can write it");
        std::fs::remove_file(c.state()).unwrap();
        std::os::unix::fs::symlink(c.0.path().join("passwd"), c.state()).unwrap();
        assert!(c.next().is_err(), "a link");
    }

    #[test]
    fn a_folder_of_another_or_open_to_others_is_refused() {
        let c = Computer::new(&[1000]);
        let state = c.0.path().join("state");
        std::fs::create_dir(&state).unwrap();
        std::fs::set_permissions(&state, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(c.numbers().is_err());
        std::fs::set_permissions(&state, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(Numbers::open(&state, me() + 1).is_err());
        assert!(c.numbers().is_ok());
    }

    #[test]
    fn an_unread_user_database_gives_no_number() {
        let c = Computer::new(&[1000]);
        std::fs::remove_file(c.0.path().join("group")).unwrap();
        assert!(c.next().is_err());
    }
}
