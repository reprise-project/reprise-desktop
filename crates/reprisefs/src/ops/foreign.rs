//! A drive's folder and a file that belong to somebody else.

use super::copy::of_entry;
use reprisekit::tr;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

/// `e`, met as an item was to go into the folder `dir`, saying whose `dir` is when that is why it
/// was refused. Only on a drive that keeps owners, where an administrator can hand over a folder that
/// is no person's.
pub(crate) fn met(e: io::Error, dir: &Path) -> io::Error {
    // SAFETY: geteuid cannot fail and touches no memory.
    met_by(e, dir, unsafe { libc::geteuid() }, || on_a_drive(dir))
}

fn on_a_drive(dir: &Path) -> bool {
    super::file_system_of(dir).is_some_and(|(_, at)| crate::places::drive_mount(&at))
}

/// [`met`] for the user ID `me`; `drive` tells whether `dir` is on a drive.
fn met_by(e: io::Error, dir: &Path, me: u32, drive: impl FnOnce() -> bool) -> io::Error {
    match taken_by(&e, dir, me, drive) {
        Some(owner) => of_entry(e.kind(), theirs(owner)),
        None => e,
    }
}

/// Whose folder `dir` is, when that is why it refused an item with `e` ([`met_by`]).
fn taken_by(e: &io::Error, dir: &Path, me: u32, drive: impl FnOnce() -> bool) -> Option<u32> {
    if e.raw_os_error() != Some(libc::EACCES) {
        return None;
    }
    let owner = std::fs::metadata(dir).ok()?.uid();
    if owner == me || super::can_write(dir) || !drive() {
        return None;
    }
    let mount = crate::props::Mount::of(dir);
    (!mount.fixed_modes && !mount.remote && !mount.read_only).then_some(owner)
}

/// [`met`] where nothing else tells which folder items go into: names `dir` when this person can put
/// nothing in it.
pub(crate) fn shut(e: io::Error, dir: &Path) -> io::Error {
    // SAFETY: geteuid cannot fail and touches no memory.
    shut_by(e, dir, unsafe { libc::geteuid() }, || on_a_drive(dir))
}

/// [`shut`] for the user ID `me`; `drive` tells whether `dir` is on a drive.
fn shut_by(e: io::Error, dir: &Path, me: u32, drive: impl FnOnce() -> bool) -> io::Error {
    if e.raw_os_error() != Some(libc::EACCES) || super::can_write(dir) {
        return e;
    }
    let owner = taken_by(&e, dir, me, drive);
    let (kind, name) = owner.map_or(("other", String::new()), person);
    let said = tr!(
        "copy-folder-shut",
        folder = dir.display().to_string(),
        kind = kind,
        name = name,
        uid = owner.unwrap_or_default()
    );
    of_entry(e.kind(), said)
}

/// `e`, met as the file or folder `from` was copied or moved, saying whose `from` is when this
/// process may not read it.
pub(crate) fn unread(e: io::Error, from: &Path) -> io::Error {
    // SAFETY: geteuid cannot fail and touches no memory.
    unread_by(e, from, unsafe { libc::geteuid() }, || {
        let mount = crate::props::Mount::of(from);
        !mount.fixed_modes && !mount.remote
    })
}

/// [`unread`] for the user ID `me`; `owned` tells whether the drive `from` is on keeps this computer's
/// accounts, which a share's or a FAT drive's owner is none of.
fn unread_by(e: io::Error, from: &Path, me: u32, owned: impl FnOnce() -> bool) -> io::Error {
    if e.raw_os_error() != Some(libc::EACCES) {
        return e;
    }
    match std::fs::symlink_metadata(from) {
        Ok(m) if m.uid() != me && !m.is_symlink() && !readable(from) && owned() => {
            let (kind, name) = person(m.uid());
            let said = tr!("copy-theirs", kind = kind, name = name, uid = m.uid());
            of_entry(e.kind(), said)
        }
        _ => e,
    }
}

fn readable(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return true;
    };
    // SAFETY: `c` is NUL-terminated.
    unsafe { libc::access(c.as_ptr(), libc::R_OK) == 0 }
}

/// The sentence for a folder of `owner`'s.
fn theirs(owner: u32) -> String {
    let (kind, name) = person(owner);
    tr!("copy-folder-theirs", kind = kind, name = name, uid = owner)
}

/// What `owner` is to a sentence, its `kind`, and the full name of a person.
fn person(owner: u32) -> (&'static str, String) {
    let name = crate::owners::account_name(owner).unwrap_or_default();
    let kind = match owner {
        0 => "root",
        _ if name.is_empty() => "unknown",
        _ => "person",
    };
    (kind, name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn a_drives_folder_that_takes_nothing_says_whose_it_is_and_what_helps() {
        let t = tempfile::tempdir().expect("a temp dir");
        let mode = |mode| {
            let mode = std::fs::Permissions::from_mode(mode);
            std::fs::set_permissions(t.path(), mode).expect("chmod");
        };
        // SAFETY: geteuid has no preconditions.
        let owner = unsafe { libc::geteuid() };
        let said = |errno, me, drive| {
            let e = io::Error::from_raw_os_error(errno);
            reprisekit::ioerr::why(&met_by(e, t.path(), me, || drive))
        };
        let me = owner + 1;
        assert_eq!(
            said(libc::EACCES, me, true),
            "Access is denied",
            "it takes items"
        );
        mode(0o555);
        let told = said(libc::EACCES, me, true);
        let (others, own) = (
            said(libc::EACCES, me, false),
            said(libc::EACCES, owner, true),
        );
        let full = said(libc::ENOSPC, me, true);
        let e = io::Error::from_raw_os_error(libc::EACCES);
        let named = reprisekit::ioerr::why(&shut_by(e, t.path(), me, || true));
        mode(0o755);
        let folder = t.path().display().to_string();
        assert!(
            named.starts_with(&format!("{folder} belongs to ")),
            "{named}"
        );
        assert_eq!(told, theirs(owner));
        assert_eq!(others, "Access is denied", "a folder of the system");
        assert_eq!(own, "Access is denied", "a folder of one's own");
        assert_eq!(full, "The drive is full");
    }

    #[test]
    fn a_file_that_cannot_be_read_says_whose_it_is() {
        let t = tempfile::tempdir().expect("a temp dir");
        let file = t.path().join("plan.txt");
        std::fs::write(&file, "x").expect("write");
        // SAFETY: geteuid has no preconditions.
        let owner = unsafe { libc::geteuid() };
        if owner == 0 {
            return;
        }
        let said = |me, share: bool| {
            let e = io::Error::from_raw_os_error(libc::EACCES);
            reprisekit::ioerr::why(&unread_by(e, &file, me, || !share))
        };
        assert_eq!(
            said(owner + 1, false),
            "Access is denied",
            "read, so not its fault"
        );
        let shut = std::fs::Permissions::from_mode(0o000);
        std::fs::set_permissions(&file, shut).expect("chmod");
        assert_eq!(said(owner, false), "Access is denied", "one's own");
        let (kind, name) = person(owner);
        let theirs = tr!("copy-theirs", kind = kind, name = name, uid = owner);
        assert_eq!(said(owner + 1, false), theirs);
        assert_eq!(said(owner + 1, true), "Access is denied", "a share's own");
        assert_eq!(
            tr!("copy-theirs", kind = "person", name = "Ann", uid = 1001),
            "Access is denied, as it belongs to Ann"
        );
    }

    #[test]
    fn the_sentence_offers_an_administrator_for_a_folder_of_root_or_of_no_account_alone() {
        assert_eq!(
            theirs(0),
            "The destination folder on this drive belongs to root, the system's own account, so you cannot put anything in it. An administrator can make the folder yours."
        );
        assert_eq!(
            theirs(4_100_000_000),
            "The destination folder on this drive belongs to an account this computer does not have (user ID 4100000000), so you cannot put anything in it. An administrator can make the folder yours."
        );
        assert_eq!(
            tr!(
                "copy-folder-theirs",
                kind = "person",
                name = "Ann",
                uid = 1001
            ),
            "The destination folder on this drive belongs to Ann, so you cannot put anything in it."
        );
    }
}
