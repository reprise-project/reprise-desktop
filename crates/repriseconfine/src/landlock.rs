//! Landlock rulesets: each handles rights, and a rule may grant some of them back beneath a
//! directory.

use std::io;
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};

const CREATE_RULESET_VERSION: libc::c_uint = 1;
const RULE_PATH_BENEATH: libc::c_int = 1;

pub const ACCESS_FS_READ_FILE: u64 = 1 << 2;
pub const ACCESS_FS_READ_DIR: u64 = 1 << 3;
pub const ACCESS_NET_BIND_TCP: u64 = 1;
pub const ACCESS_NET_CONNECT_TCP: u64 = 2;
pub const SCOPE_SIGNAL: u64 = 1 << 1;

#[repr(C)]
struct RulesetAttr {
    handled_access_fs: u64,
    handled_access_net: u64,
    scoped: u64,
}

/// What a ruleset refuses: each handled access right, and each scope.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Handled {
    pub fs: u64,
    pub net: u64,
    pub scoped: u64,
}

impl Handled {
    /// Every access right and scope Landlock ABI `abi` knows, up to ABI 9's `RESOLVE_UNIX`.
    pub fn all(abi: i64) -> Handled {
        let mut fs = 0;
        // EXECUTE through MAKE_SYM, then REFER, TRUNCATE, IOCTL_DEV and RESOLVE_UNIX.
        for (since, bits) in [
            (1, (1 << 13) - 1),
            (2, 1 << 13),
            (3, 1 << 14),
            (5, 1 << 15),
            (9, 1 << 16),
        ] {
            if abi >= since {
                fs |= bits;
            }
        }
        Handled {
            fs,
            net: if abi >= 4 {
                ACCESS_NET_BIND_TCP | ACCESS_NET_CONNECT_TCP
            } else {
                0
            },
            // ABSTRACT_UNIX_SOCKET and SIGNAL.
            scoped: if abi >= 6 { 0b11 } else { 0 },
        }
    }
}

/// The kernel's Landlock ABI version, 0 when Landlock is off or missing.
pub fn abi() -> i64 {
    // SAFETY: the version query takes no attribute.
    let abi = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            std::ptr::null::<RulesetAttr>(),
            0usize,
            CREATE_RULESET_VERSION,
        )
    };
    abi.max(0)
}

#[repr(C, packed)]
struct PathBeneathAttr {
    allowed_access: u64,
    parent_fd: i32,
}

/// A ruleset not yet applied.
pub struct Ruleset(OwnedFd);

impl Ruleset {
    /// A ruleset that refuses `handled`.
    pub fn new(handled: Handled) -> io::Result<Ruleset> {
        let attr = RulesetAttr {
            handled_access_fs: handled.fs,
            handled_access_net: handled.net,
            scoped: handled.scoped,
        };
        // SAFETY: attr is live and its size is passed; a kernel older than `scoped` takes the
        // zero tail of a larger struct.
        let fd = unsafe {
            libc::syscall(
                libc::SYS_landlock_create_ruleset,
                &raw const attr,
                std::mem::size_of::<RulesetAttr>(),
                0,
            )
        };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: landlock_create_ruleset returned a new fd nothing else owns.
        Ok(Ruleset(unsafe { OwnedFd::from_raw_fd(fd as i32) }))
    }

    /// Grants the fs rights `access` back beneath `dir`, which may be an `O_PATH` descriptor.
    pub fn add_rule(&self, dir: impl AsFd, access: u64) -> io::Result<()> {
        let attr = PathBeneathAttr {
            allowed_access: access,
            parent_fd: dir.as_fd().as_raw_fd(),
        };
        // SAFETY: attr is live for the call; the kernel reads the packed struct; no flags.
        let r = unsafe {
            libc::syscall(
                libc::SYS_landlock_add_rule,
                self.0.as_raw_fd(),
                RULE_PATH_BENEATH,
                &raw const attr,
                0,
            )
        };
        if r != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    /// Restricts the calling thread to the ruleset.
    pub fn restrict_self(self) -> io::Result<()> {
        // SAFETY: self.0 is an open Landlock ruleset fd; no flags.
        if unsafe { libc::syscall(libc::SYS_landlock_restrict_self, self.0.as_raw_fd(), 0) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

/// Restricts the calling thread to `handled` with no rule granting any of it back.
pub fn restrict_self(handled: Handled) -> io::Result<()> {
    Ruleset::new(handled)?.restrict_self()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_abi_handles_the_rights_it_added() {
        assert_eq!(Handled::all(0), Handled::default());
        assert_eq!(Handled::all(1).fs, 0x1fff);
        assert_eq!(Handled::all(3).fs, 0x7fff);
        assert_eq!(
            Handled::all(4),
            Handled {
                fs: 0x7fff,
                net: 3,
                scoped: 0
            }
        );
        assert_eq!(
            Handled::all(6),
            Handled {
                fs: 0xffff,
                net: 3,
                scoped: 3
            }
        );
        assert_eq!(Handled::all(9).fs, 0x1_ffff);
        assert_eq!(Handled::all(12), Handled::all(9));
    }

    #[test]
    fn a_rule_grants_reads_beneath_its_directory_only() {
        if abi() == 0 {
            eprintln!("skipped: the kernel has no Landlock");
            return;
        }
        let manifest = std::env::var("CARGO_MANIFEST_DIR").unwrap();
        let src = format!("{manifest}/src");
        let outside = format!("{manifest}/Cargo.toml");
        // The ruleset binds the calling thread only.
        std::thread::spawn(move || {
            crate::no_new_privs().unwrap();
            let rules = Ruleset::new(Handled::all(abi())).unwrap();
            let dir = std::fs::File::open(&src).unwrap();
            rules
                .add_rule(&dir, ACCESS_FS_READ_FILE | ACCESS_FS_READ_DIR)
                .unwrap();
            rules.restrict_self().unwrap();
            assert!(std::fs::read(format!("{src}/landlock.rs")).is_ok());
            assert!(std::fs::read_dir(&src).is_ok());
            let e = std::fs::read(&outside).unwrap_err();
            assert_eq!(e.raw_os_error(), Some(libc::EACCES));
        })
        .join()
        .unwrap();
    }
}
