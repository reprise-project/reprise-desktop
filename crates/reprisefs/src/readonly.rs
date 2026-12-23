//! The Read-only attribute: a mode without write bits. Setting it notes the write bits it takes from
//! the group (with an ACL, from the ACL's mask) and everyone else in a `user.` attribute, sealed
//! with the mode, the group and the ACL it leaves. Clearing it gives the owner's bit back, and the
//! noted ones while all of those are as it left them.

use crate::meta;
use std::fs::{File, Permissions};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

const TAKEN: &str = "user.reprise.read-only";
const NOT_THE_OWNERS: u32 = 0o022;

/// Writes the attribute of the file or folder `held`, open in any way (`O_PATH` too).
pub(crate) fn set(held: &File, on: bool) -> io::Result<()> {
    let was = held.metadata()?;
    let mode = was.mode() & 0o7777;
    // An O_PATH descriptor takes no fchmod and no fsetxattr; its /proc link leads to what it holds.
    let at = PathBuf::from(format!("/proc/self/fd/{}", held.as_raw_fd()));
    let chmod = |mode| std::fs::set_permissions(&at, Permissions::from_mode(mode));
    if on {
        let left = mode & !0o222;
        if left == mode {
            return Ok(());
        }
        // An attribute takes the owner's write bit, so the note goes first.
        note(held, &at, mode & NOT_THE_OWNERS, (left, was.gid()))?;
        return chmod(left);
    }
    if mode & 0o200 != 0 {
        return Ok(());
    }
    let back = noted(held, &at, (mode, was.gid())).unwrap_or(0);
    chmod(mode | 0o200 | back)?;
    if let Err(e) = meta::set(&at, TAKEN, None) {
        log::debug!("reprisefs: a read-only note stays: {e}");
    }
    Ok(())
}

/// Gives the file or folder `held`, which `at` leads to, the mode `mode`, and has a note of what
/// setting took stay good for it, but for the bits of `drop`.
pub(crate) fn change_mode(held: &File, at: &Path, mode: u32, drop: u32) -> io::Result<()> {
    let was = held.metadata()?;
    let now = was.mode() & 0o7777;
    let has_note = match meta::get(at, TAKEN) {
        // One its owner can't read may be good again under a later mode, so it goes.
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => true,
        note => note.is_ok_and(|n| n.is_some()),
    };
    let taken = match has_note {
        true => noted(held, at, (now, was.gid())),
        false => None,
    };
    if mode != now {
        std::fs::set_permissions(at, Permissions::from_mode(mode))?;
    }
    let left = match mode & 0o200 {
        0 => taken.unwrap_or(0) & !drop,
        _ => 0,
    };
    if !has_note || mode == now && taken == Some(left) {
        return Ok(());
    }
    note(held, at, left, (mode, was.gid()))
}

/// The write bits besides the owner's that clearing Read-only gives the item at `path` back.
pub(crate) fn gives_back(path: &Path) -> u32 {
    use std::os::unix::fs::OpenOptionsExt;
    let held = (std::fs::OpenOptions::new().read(true))
        .custom_flags(libc::O_PATH)
        .open(path);
    let Ok((held, now)) = held.and_then(|h| h.metadata().map(|m| (h, m))) else {
        return 0;
    };
    let at = PathBuf::from(format!("/proc/self/fd/{}", held.as_raw_fd()));
    match now.mode() & 0o200 {
        0 => noted(&held, &at, (now.mode() & 0o7777, now.gid())).unwrap_or(0),
        _ => 0,
    }
}

/// Notes that setting took `taken` from `held`, or that it took nothing but the owner's bit. A
/// drive without `user.` attributes keeps no note; an older note that can't be taken away is an
/// error, as it may give back more.
fn note(held: &File, at: &Path, taken: u32, left: (u32, u32)) -> io::Result<()> {
    let value = match taken {
        0 => None,
        _ => sealed(held, at, taken, left)
            .inspect_err(|e| log::warn!("reprisefs: no read-only note: {e}"))
            .ok(),
    };
    let Err(e) = meta::set(at, TAKEN, value.as_deref()) else {
        return Ok(());
    };
    let _ = meta::set(at, TAKEN, None);
    match meta::get(at, TAKEN) {
        Ok(Some(_)) => Err(e),
        _ => Ok(()),
    }
}

/// The bits noted for `held`, if this user noted them and its mode and group (`now`) and its ACL are
/// what setting left.
fn noted(held: &File, at: &Path, now: (u32, u32)) -> Option<u32> {
    let value = meta::get(at, TAKEN).ok()??;
    let taken = u32::from_str_radix(value.split_once(' ')?.0, 8).ok()?;
    let ours = taken & !NOT_THE_OWNERS == 0 && sealed(held, at, taken, now).ok()? == value;
    ours.then_some(taken)
}

fn sealed(held: &File, at: &Path, taken: u32, (mode, gid): (u32, u32)) -> io::Result<String> {
    let mut what = format!("read-only:{taken:o}:{mode:o}:{gid}:").into_bytes();
    what.extend(acl_beside_mode(at)?);
    Ok(format!("{taken:o} {}", crate::apps::note_mac(held, &what)?))
}

/// The entries of `at`'s ACL that its mode does not show: the group's own and those of named
/// accounts and groups, 8 bytes each with the tag first.
fn acl_beside_mode(at: &Path) -> io::Result<Vec<u8>> {
    const IN_MODE: [u8; 3] = [0x01, 0x10, 0x20]; // the owner, the mask, everyone else
    let acl = match meta::get_bytes(at, "system.posix_acl_access") {
        Err(e) if e.raw_os_error() == Some(libc::EOPNOTSUPP) => None,
        read => read?,
    };
    let entries = acl.as_deref().and_then(|a| a.get(4..)).unwrap_or_default();
    Ok((entries.chunks(8))
        .filter(|e| !IN_MODE.contains(&e[0]))
        .flatten()
        .copied()
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::props::set_read_only;

    fn mode(p: &Path) -> u32 {
        std::fs::metadata(p).unwrap().mode() & 0o777
    }

    fn chmod(p: &Path, mode: u32) {
        std::fs::set_permissions(p, Permissions::from_mode(mode)).unwrap();
    }

    fn file(dir: &Path, name: &str, mode: u32) -> PathBuf {
        let p = dir.join(name);
        std::fs::write(&p, "x").unwrap();
        chmod(&p, mode);
        p
    }

    /// A folder whose files take `user.` attributes; None, said, where the temp folder's take none.
    fn noting() -> Option<tempfile::TempDir> {
        let t = tempfile::tempdir().unwrap();
        match meta::set(t.path(), "user.reprise.test", Some("1")) {
            Ok(()) => Some(t),
            Err(e) => {
                eprintln!("SKIPPED: {} takes no user xattrs ({e})", t.path().display());
                None
            }
        }
    }

    /// Gives `p` an ACL: the account 12345 `named`, the group r, everyone else r, and `mask`.
    fn set_acl(p: &Path, named: u8, mask: u8) -> io::Result<()> {
        let mut acl = 2u32.to_le_bytes().to_vec();
        for (tag, rights, id) in [
            (0x01u16, 6, u32::MAX),
            (0x02, named, 12345),
            (0x04, 4, u32::MAX),
            (0x10, mask, u32::MAX),
            (0x20, 4, u32::MAX),
        ] {
            acl.extend(tag.to_le_bytes());
            acl.extend(u16::from(rights).to_le_bytes());
            acl.extend(id.to_le_bytes());
        }
        let c = crate::ops::at::c_path(p)?;
        // SAFETY: both names are NUL-terminated and `acl` is readable for its length.
        let rc = unsafe {
            libc::setxattr(
                c.as_ptr(),
                c"system.posix_acl_access".as_ptr(),
                acl.as_ptr().cast(),
                acl.len(),
                0,
            )
        };
        match rc {
            0 => Ok(()),
            _ => Err(io::Error::last_os_error()),
        }
    }

    #[test]
    fn clearing_gives_each_file_back_what_setting_took() {
        let Some(t) = noting() else { return };
        std::fs::create_dir(t.path().join("sub")).unwrap();
        let modes = [0o666, 0o664, 0o646, 0o644, 0o600, 0o777];
        let files: Vec<_> = (modes.iter())
            .map(|m| file(&t.path().join("sub"), &format!("{m:o}"), *m))
            .collect();
        chmod(&t.path().join("sub"), 0o775);
        crate::props::set_read_only_tree(&t.path().join("sub"), true).unwrap();
        for (f, m) in files.iter().zip(modes) {
            assert_eq!(mode(f), m & !0o222, "{m:o} read-only");
        }
        assert_eq!(mode(&t.path().join("sub")), 0o555);
        crate::props::set_read_only_tree(&t.path().join("sub"), false).unwrap();
        for (f, m) in files.iter().zip(modes) {
            assert_eq!(mode(f), m, "{m:o} given back");
            assert_eq!(meta::get(f, TAKEN).unwrap(), None, "no note stays");
        }
        assert_eq!(mode(&t.path().join("sub")), 0o775);
    }

    #[test]
    fn the_people_of_an_acl_may_write_again() {
        let Some(t) = noting() else { return };
        let f = file(t.path(), "keys.txt", 0o644);
        if let Err(e) = set_acl(&f, 6, 6) {
            eprintln!("SKIPPED: no ACLs ({e})");
            return;
        }
        let acl = || meta::get_bytes(&f, "system.posix_acl_access").unwrap();
        let before = acl();
        set_read_only(&f, true).unwrap();
        assert_eq!(mode(&f), 0o444);
        set_read_only(&f, false).unwrap();
        assert_eq!(acl(), before);

        // Another account in the ACL meanwhile would get the mask's write bit too.
        set_read_only(&f, true).unwrap();
        set_acl(&f, 7, 4).unwrap();
        chmod(&f, 0o444);
        set_read_only(&f, false).unwrap();
        assert_eq!(mode(&f), 0o644);
    }

    #[test]
    fn the_owner_alone_writes_again_once_the_mode_is_another() {
        let Some(t) = noting() else { return };
        let all = |p: &Path| std::fs::metadata(p).unwrap().mode() & 0o7777;
        let shared = t.path().join("shared");
        std::fs::create_dir(&shared).unwrap();
        for (between, after) in [(0o1555, 0o1777), (0o555, 0o755)] {
            chmod(&shared, 0o1777);
            set_read_only(&shared, true).unwrap();
            assert_eq!(all(&shared), 0o1555);
            chmod(&shared, between);
            set_read_only(&shared, false).unwrap();
            assert_eq!(all(&shared), after, "{between:o} in between");
        }
        for (between, after) in [(0o440, 0o640), (0o555, 0o755), (0o464, 0o664)] {
            let f = file(t.path(), "plan.txt", 0o666);
            set_read_only(&f, true).unwrap();
            chmod(&f, between);
            set_read_only(&f, false).unwrap();
            assert_eq!(mode(&f), after, "{between:o} in between");
            std::fs::remove_file(&f).unwrap();
        }
    }

    #[test]
    fn a_note_of_another_file_an_older_one_or_one_made_by_hand_gives_nothing_back() {
        let Some(t) = noting() else { return };
        let shared = file(t.path(), "shared.txt", 0o666);
        set_read_only(&shared, true).unwrap();
        let note = meta::get(&shared, TAKEN).unwrap().expect("noted");
        for (name, note) in [("copied", note.as_str()), ("made", "22 00"), ("bare", "22")] {
            let f = file(t.path(), name, 0o644);
            meta::set(&f, TAKEN, Some(note)).unwrap();
            chmod(&f, 0o444);
            set_read_only(&f, false).unwrap();
            assert_eq!(mode(&f), 0o644, "{name}");
        }

        chmod(&shared, 0o644);
        set_read_only(&shared, true).unwrap();
        set_read_only(&shared, false).unwrap();
        assert_eq!(
            mode(&shared),
            0o644,
            "it takes away what the first time noted"
        );
    }

    #[test]
    fn a_file_that_keeps_no_note_gets_its_owners_bit_back() {
        let t = tempfile::tempdir().unwrap();
        let fifo = t.path().join("fifo");
        let c = crate::ops::at::c_path(&fifo).unwrap();
        // SAFETY: the name is NUL-terminated.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        chmod(&fifo, 0o666);
        set_read_only(&fifo, true).unwrap();
        assert_eq!(mode(&fifo), 0o444);
        set_read_only(&fifo, false).unwrap();
        assert_eq!(mode(&fifo), 0o644);
    }
}
