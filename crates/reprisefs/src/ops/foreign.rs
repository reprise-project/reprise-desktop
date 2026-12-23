//! A drive's folder that belongs to somebody else.

use super::copy::of_entry;
use reprisekit::tr;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

/// `e`, met as an item was to go into the folder `dir`, saying whose `dir` is when that is why it
/// was refused. Only on a drive that keeps owners, where an administrator can hand over a folder that
/// is no person's.
pub(crate) fn met(e: io::Error, dir: &Path) -> io::Error {
    let drive =
        || super::file_system_of(dir).is_some_and(|(_, at)| crate::places::drive_mount(&at));
    // SAFETY: geteuid cannot fail and touches no memory.
    met_by(e, dir, unsafe { libc::geteuid() }, drive)
}

/// [`met`] for the user ID `me`; `drive` tells whether `dir` is on a drive.
fn met_by(e: io::Error, dir: &Path, me: u32, drive: impl FnOnce() -> bool) -> io::Error {
    if e.raw_os_error() != Some(libc::EACCES) {
        return e;
    }
    let owner = match std::fs::metadata(dir) {
        Ok(m) if m.uid() != me => m.uid(),
        _ => return e,
    };
    if super::can_write(dir) || !drive() {
        return e;
    }
    let mount = crate::props::Mount::of(dir);
    match mount.fixed_modes || mount.remote || mount.read_only {
        true => e,
        false => of_entry(e.kind(), theirs(owner)),
    }
}

/// The sentence for a folder of `owner`'s.
fn theirs(owner: u32) -> String {
    let name = crate::owners::account_name(owner).unwrap_or_default();
    let kind = match owner {
        0 => "root",
        _ if name.is_empty() => "unknown",
        _ => "person",
    };
    tr!("copy-folder-theirs", kind = kind, name = name, uid = owner)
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
        mode(0o755);
        assert_eq!(told, theirs(owner));
        assert_eq!(others, "Access is denied", "a folder of the system");
        assert_eq!(own, "Access is denied", "a folder of one's own");
        assert_eq!(full, "The drive is full");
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
