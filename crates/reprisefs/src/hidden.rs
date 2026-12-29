//! A folder's `.hidden` file: the names it hides, one per line. Other file managers read it too.
//!
//! Writes go through [`edit`]: atomic, with untouched lines left as they are, and a file Reprise
//! created (xattr `user.reprise.created`) deleted once it lists nothing.

use crate::ops::at::{create_at, keep_open, open_at, path_in, proc_path};
use crate::ops::unlink_at;
use reprisekit::tr;
use std::collections::HashSet;
use std::ffi::{CStr, CString, OsStr};
use std::io::Write;
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

pub const FILE: &str = ".hidden";
pub(crate) const FILE_C: &CStr = c".hidden";

/// Largest `.hidden` read or rewritten: a list of every name in a big folder fits.
pub const MAX: u64 = 1 << 20;

const CREATED_XATTR: &CStr = c"user.reprise.created";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Listed(HashSet<Vec<u8>>);

impl Listed {
    /// Nothing when it has none, cannot be read, is no regular file or is over [`MAX`] bytes.
    pub fn read(dir: &Path) -> Listed {
        match crate::ops::read_regular(&dir.join(FILE), MAX) {
            Ok(text) => Listed::parse(&text),
            Err(_) => Listed::default(),
        }
    }

    /// [`Listed::read`] of an open folder; an error where [`edit_at`] would fail to read it.
    pub(crate) fn of(dir: &std::fs::File) -> std::io::Result<Listed> {
        Ok(read_at(dir)?.map_or_else(Listed::default, |old| Listed::parse(&old.text)))
    }

    fn parse(text: &[u8]) -> Listed {
        Listed(lines(text).into_iter().filter(|l| !l.is_empty()).map(<[u8]>::to_vec).collect())
    }

    pub fn contains(&self, name: &OsStr) -> bool {
        self.0.contains(name.as_bytes())
    }

    pub fn hides(&self, name: &OsStr) -> bool {
        name.as_bytes().starts_with(b".") || self.contains(name)
    }
}

pub fn is_listed(path: &Path) -> bool {
    match (path.parent(), path.file_name()) {
        (Some(dir), Some(name)) => Listed::read(dir).contains(name),
        _ => false,
    }
}

pub fn is_hidden(path: &Path) -> bool {
    path.file_name().is_some_and(|n| n.as_bytes().starts_with(b".")) || is_listed(path)
}

/// The dot stands for Hidden, except on an item its folder's list hides without one, which keeps
/// its name.
pub fn wants_dot(hidden: bool, dotted: bool, listed: bool) -> bool {
    hidden && (dotted || !listed)
}

pub fn unlist(path: &Path) -> std::io::Result<()> {
    match (path.parent(), path.file_name()) {
        (Some(dir), Some(name)) if is_listed(path) => edit(dir, &[], &[name]),
        _ => Ok(()),
    }
}

/// Every user rename and move goes through here, so a listed item stays hidden under its new name.
/// A list that cannot be written is only logged: the item moved.
pub fn rename(from: &Path, to: &Path) -> std::io::Result<()> {
    crate::trash::move_to_free(from, to).map_err(|e| match (to.file_name(), to.parent()) {
        (Some(name), Some(dir)) => crate::ops::unfit::met(e, name, dir),
        _ => e,
    })?;
    if let Err(e) = carry(from, to) {
        log::warn!(
            "reprisefs: moved {} to {}, but not its .hidden line: {e}",
            from.display(),
            to.display()
        );
    }
    Ok(())
}

/// Drops `from`'s line after its move to `to`; within one folder the new name takes its place. True
/// when the list named `from`, so an undo can [`list`] it again.
pub fn carry(from: &Path, to: &Path) -> std::io::Result<bool> {
    let (Some(dir), Some(old)) = (from.parent(), from.file_name()) else {
        return Ok(false);
    };
    if !Listed::read(dir).contains(old) {
        return Ok(false);
    }
    let add: Vec<&OsStr> = match (to.parent(), to.file_name()) {
        (Some(d), Some(new)) if d == dir => vec![new],
        _ => Vec::new(),
    };
    edit(dir, &add, &[old]).map(|()| true)
}

pub fn list(path: &Path) -> std::io::Result<()> {
    match (path.parent(), path.file_name()) {
        (Some(dir), Some(name)) => edit(dir, &[name], &[]),
        _ => Ok(()),
    }
}

pub fn edit(dir: &Path, add: &[&OsStr], remove: &[&OsStr]) -> std::io::Result<()> {
    let dir = std::fs::File::open(dir)?;
    let add: Vec<&[u8]> = add.iter().map(|n| n.as_bytes()).collect();
    let remove: Vec<&[u8]> = remove.iter().map(|n| n.as_bytes()).collect();
    edit_at(&dir, &add, &remove)
}

/// Refuses a `.hidden` that is a symlink, so its target is never replaced, and a list past [`MAX`],
/// which nobody could read again. Skips a name that holds a newline.
pub(crate) fn edit_at(dir: &std::fs::File, add: &[&[u8]], remove: &[&[u8]]) -> std::io::Result<()> {
    let old = read_at(dir)?;
    let text = old.as_ref().map(|o| o.text.as_slice()).unwrap_or_default();
    let remove: HashSet<&[u8]> = remove.iter().copied().collect();
    let mut kept: Vec<&[u8]> = lines(text).into_iter().filter(|l| !remove.contains(l)).collect();
    let mut listed: HashSet<&[u8]> = kept.iter().copied().collect();
    let dropped = kept.len() != lines(text).len();
    let mut added = false;
    for name in add {
        if !name.is_empty() && !name.contains(&b'\n') && listed.insert(name) {
            kept.push(name);
            added = true;
        }
    }
    if !dropped && !added {
        return Ok(());
    }
    let created = old.as_ref().is_none_or(|o| o.created);
    if kept.iter().all(|l| l.is_empty()) && created {
        return match unlink_at(dir.as_fd(), FILE_C, 0) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    let mut new = Vec::with_capacity(text.len() + 64);
    for l in &kept {
        new.extend_from_slice(l);
        new.push(b'\n');
    }
    if new.len() as u64 > MAX {
        return Err(crate::ops::of_entry(std::io::ErrorKind::Other, tr!("hidden-too-many")));
    }
    let mode = old.as_ref().map_or(0o644, |o| o.mode);
    replace_at(dir, &new, mode, created)
}

fn lines(text: &[u8]) -> Vec<&[u8]> {
    let mut v: Vec<&[u8]> = text.split(|&b| b == b'\n').collect();
    if v.last().is_some_and(|l| l.is_empty()) {
        v.pop();
    }
    v
}

struct Old {
    text: Vec<u8>,
    mode: u32,
    created: bool,
}

/// A link, a non-regular file or one over [`MAX`] bytes is an error, opened without blocking.
fn read_at(dir: &std::fs::File) -> std::io::Result<Option<Old>> {
    use std::os::unix::fs::PermissionsExt;
    let flags = libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY;
    let file = match open_at(dir.as_fd(), FILE_C, flags) {
        Ok(file) => std::fs::File::from(file),
        Err(e) => match e.raw_os_error() {
            Some(libc::ENOENT) => return Ok(None),
            Some(libc::ELOOP) => {
                return Err(crate::ops::of_entry(
                    std::io::ErrorKind::Other,
                    tr!("hidden-is-a-link"),
                ));
            }
            _ => return Err(e),
        },
    };
    let text = crate::ops::read_opened(&file, MAX)?;
    // A `.hidden` is never a program: setuid, setgid, sticky and exec bits stay behind.
    let mode = file.metadata()?.permissions().mode() & 0o666;
    // SAFETY: the fd is open, the name NUL-terminated; a zero-length query writes nothing.
    let created = unsafe {
        libc::fgetxattr(file.as_raw_fd(), CREATED_XATTR.as_ptr(), std::ptr::null_mut(), 0)
    } >= 0;
    Ok(Some(Old { text, mode, created }))
}

fn replace_at(dir: &std::fs::File, text: &[u8], mode: u32, created: bool) -> std::io::Result<()> {
    let dfd = dir.as_raw_fd();
    let mut n = 0u32;
    let (tmp, mut file) = loop {
        let tmp = CString::new(format!(".hidden.{:08x}{n:08x}.tmp", std::process::id()))
            .expect("no NUL in the name");
        match create_at(dir.as_fd(), &tmp, 0o600) {
            Ok(file) => break (tmp, std::fs::File::from(file)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && n < 100 => n += 1,
            Err(e) => return Err(e),
        }
    };
    let list = proc_path(dir.as_fd()).join(FILE);
    let _old = keep_open(&list);
    let written = (|| {
        file.write_all(text)?;
        if created {
            // A file system without `user.` xattrs keeps the list once emptied: nothing marks it as Reprise's.
            // SAFETY: the fd is open, the name NUL-terminated and the
            // value readable for its length.
            unsafe {
                libc::fsetxattr(
                    file.as_raw_fd(),
                    CREATED_XATTR.as_ptr(),
                    b"1".as_ptr().cast(),
                    1,
                    0,
                );
            }
        }
        // Last: a read-only file takes no `user.` attribute.
        crate::ops::take_mode(&file, std::os::unix::fs::PermissionsExt::from_mode(mode))?;
        crate::ops::sync_written(&file)?;
        crate::ops::close_written(file, &path_in(dir.as_fd(), &tmp), false)?;
        // SAFETY: `dfd` is open and both names are NUL-terminated.
        if unsafe { libc::renameat(dfd, tmp.as_ptr(), dfd, FILE_C.as_ptr()) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        crate::ops::sync_renamed(&list, &list)
    })();
    if written.is_err() {
        let _ = unlink_at(dir.as_fd(), &tmp, 0);
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisebus::testsession::TestDir as _;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    fn os(s: &str) -> &OsStr {
        OsStr::new(s)
    }

    fn read(dir: &Path) -> String {
        std::fs::read_to_string(dir.join(FILE)).unwrap()
    }

    #[test]
    fn a_listed_name_or_a_leading_dot_hides() {
        let t = tempfile::tempdir().unwrap();
        t.file(FILE, "a b\n\nc\nd");
        let l = Listed::read(t.path());
        for n in ["a b", "c", "d", ".x"] {
            assert!(l.hides(os(n)), "{n} is hidden");
        }
        assert!(!l.hides(os("a")) && !l.hides(os("")), "a blank line lists nothing");
        assert!(is_listed(&t.path().join("c")));
        assert!(is_hidden(&t.path().join(".y")) && !is_hidden(&t.path().join("y")));
        assert_eq!(Listed::read(&t.path().join("none")), Listed::default());
    }

    #[test]
    fn a_dot_stands_for_hidden_unless_the_list_hides_the_item() {
        assert!(wants_dot(true, false, false), "hiding puts a dot on");
        assert!(wants_dot(true, true, true), "a dotted name keeps its dot");
        assert!(!wants_dot(true, false, true), "a listed name keeps its name");
        assert!(!wants_dot(false, true, false), "showing takes the dot off");
    }

    #[test]
    fn an_edit_keeps_other_lines_in_order() {
        let t = tempfile::tempdir().unwrap();
        let file = t.file(FILE, "zeta\n\nalpha\nmid\n");
        edit(t.path(), &[os("new"), os("alpha"), os("new")], &[os("mid")]).unwrap();
        assert_eq!(read(t.path()), "zeta\n\nalpha\nnew\n");
        let ino = || std::fs::metadata(&file).unwrap().ino();
        let before = ino();
        edit(t.path(), &[os("zeta")], &[os("gone")]).unwrap();
        assert_eq!(ino(), before, "nothing to write");
        edit(t.path(), &[os("a\nb")], &[]).unwrap();
        assert_eq!(read(t.path()), "zeta\n\nalpha\nnew\n", "a name with a newline");
        let names: Vec<_> = std::fs::read_dir(t.path()).unwrap().flatten().collect();
        assert_eq!(names.len(), 1, "no temporary file is left");
    }

    #[test]
    fn only_a_list_reprise_created_is_deleted_when_emptied() {
        let t = tempfile::tempdir().unwrap();
        let file = t.path().join(FILE);
        edit(t.path(), &[], &[os("a")]).unwrap();
        assert!(!file.exists(), "nothing to add makes no list");
        edit(t.path(), &[os("a"), os("b")], &[]).unwrap();
        assert_eq!(read(t.path()), "a\nb\n");
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o444)).unwrap();
        edit(t.path(), &[], &[os("a")]).unwrap();
        assert_eq!(read(t.path()), "b\n", "a list with a name left stays");
        edit(t.path(), &[], &[os("b")]).unwrap();
        assert!(!file.exists(), "Reprise's emptied list is deleted");

        std::fs::write(&file, "x\n").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
        edit(t.path(), &[os("y")], &[]).unwrap();
        edit(t.path(), &[], &[os("x"), os("y")]).unwrap();
        assert_eq!(read(t.path()), "", "the user's list stays, emptied");
        let mode = std::fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "the list keeps its mode");
    }

    #[test]
    fn a_replaced_list_stays_open_until_the_new_one_is_on_the_stick() {
        let t = tempfile::tempdir().unwrap();
        let list = t.file(FILE, "x\n");
        crate::testfs::open_till_flushed(&list, || edit(t.path(), &[os("y")], &[]).unwrap());
        assert_eq!(read(t.path()), "x\ny\n");
    }

    #[test]
    fn a_share_that_keeps_no_modes_takes_the_list() {
        let t = tempfile::tempdir().unwrap();
        t.file(FILE, "x\n");
        crate::ops::MODE_FAILS.set(Some(libc::EOPNOTSUPP));
        let listed = edit(t.path(), &[os("y")], &[]);
        crate::ops::MODE_FAILS.set(None);
        listed.unwrap();
        assert_eq!(read(t.path()), "x\ny\n");
    }

    #[test]
    fn a_rewritten_list_drops_set_id_and_exec_bits() {
        let t = tempfile::tempdir().unwrap();
        let file = t.file(FILE, "x\n");
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o6755)).unwrap();
        edit(t.path(), &[os("y")], &[]).unwrap();
        assert_eq!(read(t.path()), "x\ny\n");
        let mode = std::fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o7777, 0o644);
    }

    #[test]
    fn a_list_that_is_no_regular_file_lists_nothing_and_is_not_edited() {
        let t = tempfile::tempdir().unwrap();
        let [fifo, zero] = ["fifo", "zero"].map(|n| t.path().join(n));
        for d in [&fifo, &zero] {
            std::fs::create_dir(d).unwrap();
        }
        reprisebus::testbus::mkfifo(&fifo.join(FILE));
        std::os::unix::fs::symlink("/dev/zero", zero.join(FILE)).unwrap();
        for d in [fifo.clone(), zero] {
            assert_eq!(crate::testfs::within(move || Listed::read(&d)), Listed::default());
        }
        let edited = crate::testfs::within(move || edit(&fifo, &[os("a")], &[]).is_err());
        assert!(edited, "a FIFO list is refused");
    }

    #[test]
    fn a_list_that_would_grow_past_what_is_read_is_refused_and_stays() {
        let t = tempfile::tempdir().unwrap();
        edit(t.path(), &[os("a")], &[]).unwrap();
        let names: Vec<String> = (0..MAX / 100).map(|i| format!("{i:0100}")).collect();
        let names: Vec<&OsStr> = names.iter().map(|n| os(n)).collect();
        assert!(edit(t.path(), &names, &[]).is_err());
        assert_eq!(read(t.path()), "a\n");
        edit(t.path(), &names[..names.len() * 9 / 10], &[os("a")]).unwrap();
        assert!(is_listed(&t.path().join(names[0])), "one just as long as is read");
    }

    #[test]
    fn a_linked_list_is_left_alone() {
        let t = tempfile::tempdir().unwrap();
        t.file("real", "a\n");
        std::os::unix::fs::symlink("real", t.path().join(FILE)).unwrap();
        assert!(edit(t.path(), &[os("b")], &[]).is_err());
        assert_eq!(std::fs::read_to_string(t.path().join("real")).unwrap(), "a\n");
        assert!(is_listed(&t.path().join("a")), "reading follows the link");
    }

    #[test]
    fn a_listed_item_stays_hidden_under_its_new_name() {
        let t = tempfile::tempdir().unwrap();
        let sub = t.folder("sub");
        for n in ["a", "b", "c"] {
            std::fs::write(t.path().join(n), n).unwrap();
        }
        t.file(FILE, "a\nb\n");
        rename(&t.path().join("a"), &t.path().join("A 2")).unwrap();
        assert_eq!(read(t.path()), "b\nA 2\n");
        assert!(is_hidden(&t.path().join("A 2")));
        rename(&t.path().join("c"), &t.path().join("d")).unwrap();
        assert_eq!(read(t.path()), "b\nA 2\n", "an unlisted rename lists nothing");
        rename(&t.path().join("b"), &sub.join("b")).unwrap();
        assert_eq!(read(t.path()), "A 2\n", "a move leaves the old list");
        assert!(!sub.join(FILE).exists());
        assert!(rename(&t.path().join("gone"), &t.path().join("x")).is_err());
        assert_eq!(read(t.path()), "A 2\n", "a failed rename leaves the list");
    }

    #[test]
    fn unlist_takes_one_name_off() {
        let t = tempfile::tempdir().unwrap();
        t.file(FILE, "a\nb\n");
        unlist(&t.path().join("a")).unwrap();
        unlist(&t.path().join("c")).unwrap();
        assert_eq!(read(t.path()), "b\n");
    }
}
