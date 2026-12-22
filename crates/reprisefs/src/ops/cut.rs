//! An entry a copy made and could not finish: removed at once, or, when the drive went away with the
//! copy, once the host has answered. It is told from another writer's entry by the device and inode
//! it had when made, held open meanwhile, as a FUSE drive numbers a file anew once nothing holds it.
//! gvfs keeps the number with the path while a file is held, so another writer's file there passes for
//! the copy's: what protects it is the part's private name, the copy's own or that of a folder above.

use super::at;
use super::erase::{self, Tree};
use crate::undo::FileId;
use reprisekit::tr;
use std::ffi::CStr;
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};

/// What [`clear`] left at a name.
#[derive(Debug)]
pub(super) enum Cleared {
    /// Nothing the copy made.
    Gone,
    /// An entry that cannot be told to be the copy's.
    Theirs,
    /// The copy's entry, or a drive that does not say.
    Stays(io::Error),
}

/// The number of a descriptor past which [`spare`] closes it. Numbers go up from the lowest free one,
/// and a program may have 1024 by default.
const HELD_BELOW: i32 = if cfg!(test) { 128 } else { 512 };

/// `held`, unless so many entries are held that the program could run out of descriptors. A FUSE drive
/// may then number the entry anew, and it stays and is named.
pub(super) fn spare(held: Option<OwnedFd>) -> Option<OwnedFd> {
    held.filter(|h| h.as_raw_fd() < HELD_BELOW)
}

/// An unfinished entry [`clear`] could not remove yet. It holds no folder open: a lost server leaves
/// one for each file still to come.
#[derive(Debug)]
pub(crate) struct Cut {
    name: std::ffi::CString,
    /// None when making the entry failed, which a drive may report after it made one.
    id: Option<FileId>,
    _held: Option<OwnedFd>,
}

impl Cut {
    /// Removes entry `id`, held open as `held`, at `name` in `dir`; the [`Cut`] to try again with
    /// when it stays.
    pub(super) fn of(
        dir: BorrowedFd,
        name: &CStr,
        id: Option<FileId>,
        held: Option<OwnedFd>,
    ) -> Option<Cut> {
        match clear(dir, name, id) {
            Cleared::Gone => return None,
            Cleared::Theirs if id.is_none() => return None,
            Cleared::Theirs | Cleared::Stays(_) => {}
        }
        Some(Cut {
            name: name.to_owned(),
            id,
            _held: spare(held),
        })
    }

    /// [`Cut::of`] where making the entry failed with `e`.
    pub(super) fn unmade(dir: BorrowedFd, name: &CStr, e: &io::Error) -> Option<Cut> {
        match e.kind() {
            io::ErrorKind::AlreadyExists => None,
            _ => Cut::of(dir, name, None, None),
        }
    }

    /// Tries again in `dir`, the folder it was made in; an error while the entry, or one that took its
    /// place, holds the name.
    pub(super) fn remove(&self, dir: BorrowedFd) -> io::Result<()> {
        match clear(dir, &self.name, self.id) {
            Cleared::Gone => Ok(()),
            Cleared::Theirs if self.id.is_none() => Ok(()),
            Cleared::Theirs => Err(io::Error::other(tr!("copy-moved"))),
            Cleared::Stays(e) => Err(e),
        }
    }
}

/// Removes the entry `id` a copy made as `name` in `dir`, with everything under it. Without an id
/// only an empty file or folder or a link goes, and only one `dir` lists as exactly `name`: a drive
/// that takes `makefile` for `Makefile` lists the other. A name such a drive cannot even look up
/// (`EINVAL`, `ENAMETOOLONG`) was never made.
pub(super) fn clear(dir: BorrowedFd, name: &CStr, id: Option<FileId>) -> Cleared {
    match try_clear(dir, name, id) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => gone(dir, name),
        Err(e) => Cleared::Stays(e),
        Ok(cleared) => cleared,
    }
}

fn try_clear(dir: BorrowedFd, name: &CStr, id: Option<FileId>) -> io::Result<Cleared> {
    #[cfg(test)]
    lost()?;
    let st = match at::stat_at(dir, name) {
        Err(e)
            if id.is_none()
                && matches!(e.raw_os_error(), Some(libc::EINVAL | libc::ENAMETOOLONG)) =>
        {
            return at::id_now(dir, c"").map(|_| Cleared::Gone);
        }
        st => st?,
    };
    let kind = st.st_mode & libc::S_IFMT;
    let folder = kind == libc::S_IFDIR;
    match id {
        Some(id) if id != (st.st_dev, st.st_ino) => return Ok(Cleared::Theirs),
        Some(_) if folder => {
            erase::remove_tree_at(dir, name, None, None, None, Tree::Built(id))?;
        }
        Some(_) => erase::unlink_at(dir, name, 0)?,
        None => {
            let empty =
                folder || kind == libc::S_IFLNK || (kind == libc::S_IFREG && st.st_size == 0);
            let listed = || {
                let list = at::open_dir(dir, c".", false)?;
                let names = erase::entries_at(list.as_fd())?;
                io::Result::Ok(names.iter().any(|(n, _)| n.as_c_str() == name))
            };
            if !empty || !listed()? {
                return Ok(Cleared::Theirs);
            }
            let flags = if folder { libc::AT_REMOVEDIR } else { 0 };
            match erase::unlink_at(dir, name, flags) {
                Err(e) if e.kind() == io::ErrorKind::DirectoryNotEmpty => {
                    return Ok(Cleared::Theirs);
                }
                done => done?,
            }
        }
    }
    Ok(Cleared::Gone)
}

/// `name` was not found in `dir`. A share gvfs lost finds nothing at all, its own folder included, so
/// the folder answers for the name.
fn gone(dir: BorrowedFd, name: &CStr) -> Cleared {
    let silent = |_| Cleared::Stays(io::Error::from_raw_os_error(libc::ENOTCONN));
    if let Err(e) = at::id_now(dir, c"") {
        return silent(e);
    }
    match at::id_now(dir, name) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Cleared::Gone,
        Err(e) => Cleared::Stays(e),
        Ok(_) => silent(io::ErrorKind::NotFound.into()),
    }
}

#[cfg(test)]
thread_local! {
    /// Tests: whether the drive every copy on this thread writes to is out of reach: a write fails
    /// with `EIO` past the first bytes, and so does a removal.
    pub(crate) static LOST: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Tests: how many descriptors this process has open on `dir` and what is in it.
#[cfg(test)]
pub(super) fn open_below(dir: &std::path::Path) -> usize {
    (std::fs::read_dir("/proc/self/fd").unwrap().flatten())
        .filter(|fd| std::fs::read_link(fd.path()).is_ok_and(|to| to.starts_with(dir)))
        .count()
}

/// Tests: fails while the drive is [`LOST`].
#[cfg(test)]
pub(super) fn lost() -> io::Result<()> {
    match LOST.get() {
        true => Err(io::Error::from_raw_os_error(libc::EIO)),
        false => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CString;
    use std::os::unix::fs::MetadataExt;

    #[test]
    fn an_entry_whose_making_failed_goes_only_while_it_is_empty() {
        let t = tempfile::tempdir().unwrap();
        let dir = std::fs::File::open(t.path()).unwrap();
        for (name, text) in [("empty", ""), ("full", "theirs")] {
            std::fs::write(t.path().join(name), text).unwrap();
        }
        std::fs::create_dir(t.path().join("folder")).unwrap();
        std::fs::create_dir_all(t.path().join("filled/sub")).unwrap();
        let clear = |name| clear(dir.as_fd(), name, None);
        assert!(matches!(clear(c"empty"), Cleared::Gone));
        assert!(matches!(clear(c"folder"), Cleared::Gone));
        assert!(matches!(clear(c"full"), Cleared::Theirs));
        assert!(matches!(clear(c"filled"), Cleared::Theirs));
        assert!(matches!(clear(c"never"), Cleared::Gone));
        let long = CString::new("n".repeat(300)).unwrap();
        assert!(
            matches!(clear(&long), Cleared::Gone),
            "no name of the drive"
        );
        let mut names: Vec<_> = (std::fs::read_dir(t.path()).unwrap())
            .map(|e| e.unwrap().file_name())
            .collect();
        names.sort();
        assert_eq!(names, ["filled", "full"]);
    }

    #[test]
    fn a_name_that_cannot_be_looked_up_for_another_reason_stays() {
        use std::os::unix::fs::PermissionsExt;
        // SAFETY: geteuid has no preconditions.
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        let t = tempfile::tempdir().unwrap();
        let dir = std::fs::File::open(t.path()).unwrap();
        let mode = |mode| {
            dir.set_permissions(std::fs::Permissions::from_mode(mode))
                .unwrap()
        };
        mode(0o600);
        let cleared = clear(dir.as_fd(), c"f", None);
        mode(0o700);
        assert!(matches!(cleared, Cleared::Stays(_)), "{cleared:?}");
    }

    #[test]
    fn a_file_put_in_the_place_of_the_copys_stays() {
        let t = tempfile::tempdir().unwrap();
        let dir = std::fs::File::open(t.path()).unwrap();
        let (file, moved) = (t.path().join("f"), t.path().join("moved"));
        std::fs::write(&file, "half").unwrap();
        let m = std::fs::metadata(&file).unwrap();
        let id = Some((m.dev(), m.ino()));
        std::fs::rename(&file, moved).unwrap();
        std::fs::write(&file, "theirs").unwrap();
        assert!(matches!(clear(dir.as_fd(), c"f", id), Cleared::Theirs));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "theirs");
    }
}
