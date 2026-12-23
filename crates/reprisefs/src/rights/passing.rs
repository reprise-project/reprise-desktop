//! What a folder gives the files and folders made in it later: its default ACL, in the shape a
//! choice writes, which holds the three base entries alone. The kernel then leaves the umask out
//! and gives a new item what its maker asks for of them, a new folder also the ACL itself, and
//! neither an ACL of its own beside its mode.

use super::entries;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

const ATTR: &std::ffi::CStr = c"system.posix_acl_default";

const USER_OBJ: u16 = 0x01;
const OTHER: u16 = 0x20;

/// The rights of the group and of everyone else to new items, three bits each. The owner has all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Passed {
    pub(crate) group: u8,
    pub(crate) others: u8,
}

impl Passed {
    /// What both give.
    pub(super) fn meet(self, other: Passed) -> Passed {
        Passed {
            group: self.group & other.group,
            others: self.others & other.others,
        }
    }

    /// Whether it gives somebody what `other` does not.
    pub(super) fn exceeds(self, other: Passed) -> bool {
        self.meet(other) != self
    }

    /// What new items get where nothing is passed on.
    pub(super) fn by_umask(umask: u32) -> Passed {
        Passed {
            group: (!umask >> 3 & 7) as u8,
            others: (!umask & 7) as u8,
        }
    }

    pub(super) fn bytes(self) -> Vec<u8> {
        let mut acl = 2u32.to_le_bytes().to_vec();
        for (tag, rights) in [
            (USER_OBJ, 7),
            (super::GROUP_OBJ, self.group),
            (OTHER, self.others),
        ] {
            acl.extend(tag.to_le_bytes());
            acl.extend(u16::from(rights).to_le_bytes());
            acl.extend(u32::MAX.to_le_bytes());
        }
        acl
    }
}

/// How a folder settles the rights of new items.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum ForNew {
    /// By the umask of the program that makes them. An item other than a folder is this too.
    #[default]
    Umask,
    Passed(Passed),
    /// By a default ACL of another shape than a choice writes, which every choice leaves alone.
    OwnRules,
    /// By the umask, as its drive keeps no default ACL.
    NoDrive,
}

impl ForNew {
    /// That of the folder at `path`.
    pub(super) fn read(path: &Path) -> ForNew {
        let name = ATTR.to_str().unwrap_or_default();
        match crate::meta::get_bytes(path, name) {
            Ok(None) => ForNew::Umask,
            Ok(Some(acl)) => ForNew::of(&acl),
            Err(_) => ForNew::NoDrive,
        }
    }

    fn of(acl: &[u8]) -> ForNew {
        let all: Vec<_> = match entries(acl) {
            Some(all) => all.map(|(tag, rights, _)| (tag, rights)).collect(),
            None => return ForNew::OwnRules,
        };
        match all[..] {
            [] => ForNew::Umask,
            [(USER_OBJ, 7), (super::GROUP_OBJ, group), (OTHER, others)] => {
                ForNew::Passed(Passed { group, others })
            }
            _ => ForNew::OwnRules,
        }
    }

    pub(super) fn passed(self) -> Option<Passed> {
        match self {
            ForNew::Passed(passed) => Some(passed),
            ForNew::Umask | ForNew::OwnRules | ForNew::NoDrive => None,
        }
    }
}

/// The default ACL that a copy of a folder with `acl` gets, where `umask` settles the rights of new
/// items without one. A choice was made for the folder and not for its copy, so of an ACL in a
/// choice's shape it keeps what closes new items and not what opens them: None where that leaves
/// nothing for it to say.
pub(crate) fn for_a_copy(acl: Vec<u8>, umask: u32) -> Option<Vec<u8>> {
    let Some(passed) = ForNew::of(&acl).passed() else {
        return Some(acl);
    };
    let by_umask = Passed::by_umask(umask);
    let kept = passed.meet(by_umask);
    (kept != by_umask).then(|| kept.bytes())
}

/// Has the folder at `path` pass `passed` on, or leave its new items to the umask.
pub(super) fn write(path: &Path, passed: Option<Passed>) -> io::Result<()> {
    let path = std::ffi::CString::new(path.as_os_str().as_bytes())?;
    let value = passed.map(Passed::bytes);
    // SAFETY: `path` and ATTR are NUL-terminated and the value is readable for its length, all
    // live across the call.
    let rc = unsafe {
        match &value {
            Some(v) => libc::setxattr(path.as_ptr(), ATTR.as_ptr(), v.as_ptr().cast(), v.len(), 0),
            None => libc::removexattr(path.as_ptr(), ATTR.as_ptr()),
        }
    };
    let e = match rc {
        0 => return Ok(()),
        _ => io::Error::last_os_error(),
    };
    match (value, e.raw_os_error()) {
        (None, Some(libc::ENODATA)) => Ok(()),
        _ => Err(e),
    }
}

/// An item's mode and what it passes on: what a change reads, writes and gives back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Stand {
    pub(crate) mode: u32,
    pub(crate) passed: Option<Passed>,
}

impl Stand {
    /// It as one number, the mode alone where nothing is passed on.
    pub(crate) fn number(self) -> u32 {
        let passed =
            (self.passed).map(|p| 1 << 18 | u32::from(p.group) << 15 | u32::from(p.others) << 12);
        self.mode & super::change::MODE | passed.unwrap_or(0)
    }

    pub(crate) fn of(number: u32) -> Option<Stand> {
        let bits = |shift: u32| (number >> shift & 7) as u8;
        let passed = (number >> 18 == 1).then(|| Passed {
            group: bits(15),
            others: bits(12),
        });
        (passed.is_some() || number <= super::change::MODE).then_some(Stand {
            mode: number & super::change::MODE,
            passed,
        })
    }
}
