//! A link that a put copies or moves lands as a link, never as what it points at. An absolute one
//! keeps its text; a relative one says the way to the same place from its new folder: a relative
//! path within one file system, else an absolute one. One put along with what it points at points
//! at that item where it landed instead, as links inside a copied folder do ([`turns`]). A target
//! is never opened, so a broken link and one into a dead mount go like any other.

use super::{DropOp, at, can_write, resolved};
use crate::dropdata::document_root;
use crate::jobs::PutItem;
use crate::undo::FileId;
use reprisekit::tr;
use std::collections::{BTreeMap, HashMap};
use std::ffi::{OsStr, OsString};
use std::io;
use std::os::fd::{AsRawFd, BorrowedFd};
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

/// A link about to land: what it says now, and what it says once landed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Link {
    pub was: PathBuf,
    pub says: PathBuf,
}

impl Link {
    /// The link at `src` landing in `dir`, or None when `src` is no link. `with` is where its
    /// target landed, from `dir`, when the same put took that along.
    pub(crate) fn of(src: &Path, dir: &Path, with: Option<&Path>) -> io::Result<Option<Link>> {
        if !std::fs::symlink_metadata(src)?.is_symlink() {
            return Ok(None);
        }
        let was = read(src)?;
        let says = match with {
            _ if was.is_absolute() => was.clone(),
            Some(with) => with.to_path_buf(),
            None => from_folder(&was, &folder_of(src), &resolved(dir)),
        };
        Ok(Some(Link { was, says }))
    }

    /// Whether landing it changes its text.
    pub(crate) fn rewritten(&self) -> bool {
        self.was != self.says
    }
}

/// What the link at `src` says. One below the document portal's root is refused: a sandboxed
/// program can put it there in place of the file it offered.
pub(crate) fn read(src: &Path) -> io::Result<PathBuf> {
    let name = src.file_name().unwrap_or_default();
    match src.starts_with(document_root()) {
        true => Err(lent(name)),
        false => refuse_lent(&folder_of(src), name).and_then(|()| std::fs::read_link(src)),
    }
}

/// [`read`] of the link `name` in the open folder `dir`.
pub(crate) fn read_at(dir: BorrowedFd, name: &std::ffi::CStr) -> io::Result<std::ffi::CString> {
    let real = std::fs::read_link(format!("/proc/self/fd/{}", dir.as_raw_fd()))?;
    let os: &OsStr = std::os::unix::ffi::OsStrExt::from_bytes(name.to_bytes());
    refuse_lent(&real, os)?;
    at::read_link_at(dir, name)
}

/// Fails when the real folder `folder` of link `name` is below the document portal's root.
fn refuse_lent(folder: &Path, name: &OsStr) -> io::Result<()> {
    let root = document_root();
    // The root's parent alone: resolving the root itself can wait on the portal's mount.
    let real = folder_of(&root).join(root.file_name().unwrap_or_default());
    match folder.starts_with(&root) || folder.starts_with(real) {
        true => Err(lent(name)),
        false => Ok(()),
    }
}

fn lent(name: &OsStr) -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        tr!("copy-lent-link", name = name.to_string_lossy().into_owned()),
    )
}

/// The real path of the folder holding `src`, which its relative link is read from.
pub(super) fn folder_of(src: &Path) -> PathBuf {
    match src.parent() {
        Some(p) if !p.as_os_str().is_empty() => resolved(p),
        _ => resolved(Path::new(".")),
    }
}

/// Relative link text `was`, read in the real folder `old`, as a link in the real folder `new`
/// says it.
fn from_folder(was: &Path, old: &Path, new: &Path) -> PathBuf {
    if old == new {
        return was.to_path_buf();
    }
    let there = there(was, old);
    let dev = |p: &Path| std::fs::metadata(p).ok().map(|m| m.dev());
    match dev(old).is_some() && dev(old) == dev(new) {
        true => way(new, &there),
        false => there,
    }
}

/// The absolute path relative link text `was` names in the real folder `old`. Its leading `..`
/// parts climb `old`, which holds no link; one behind a name stays, as that name may be a link.
fn there(was: &Path, old: &Path) -> PathBuf {
    let mut at = old.to_path_buf();
    let mut parts = was.components().peekable();
    while let Some(up) = parts.next_if(|c| matches!(c, Component::ParentDir | Component::CurDir)) {
        if up == Component::ParentDir {
            at.pop();
        }
    }
    at.extend(parts);
    at
}

/// The relative path from the real folder `from` to the absolute path `to`.
fn way(from: &Path, to: &Path) -> PathBuf {
    let same = (from.components().zip(to.components()))
        .take_while(|(a, b)| a == b)
        .count();
    let mut out: PathBuf = (from.components().skip(same))
        .map(|_| Component::ParentDir)
        .collect();
    out.extend(to.components().skip(same));
    match out.as_os_str().is_empty() {
        true => PathBuf::from("."),
        false => out,
    }
}

/// Make a link saying `says` at `to`, for the link named `name`. A file system without links, as
/// FAT and phones are, refuses in words.
pub(crate) fn make(says: &Path, to: &Path, name: &OsStr) -> io::Result<()> {
    #[cfg(test)]
    if NO_LINKS.get() {
        return Err(refused(
            io::Error::from_raw_os_error(libc::EPERM),
            name,
            || true,
        ));
    }
    std::os::unix::fs::symlink(says, to)
        .map_err(|e| refused(e, name, || to.parent().is_some_and(can_write)))
}

/// [`make`]'s for a link `name` in the open folder `dir`, reached by path as `path`.
pub(crate) fn make_at(
    says: &std::ffi::CStr,
    dir: BorrowedFd,
    name: &std::ffi::CStr,
    path: &Path,
) -> io::Result<()> {
    let os: &OsStr = std::os::unix::ffi::OsStrExt::from_bytes(name.to_bytes());
    #[cfg(test)]
    if NO_LINKS.get() {
        return Err(refused(
            io::Error::from_raw_os_error(libc::EPERM),
            os,
            || true,
        ));
    }
    at::symlink_at(says, dir, name)
        .map_err(|e| refused(e, os, || path.parent().is_some_and(can_write)))
}

/// `e` from making link `name`, worded when the file system has no links. An `EPERM` says so only
/// in a folder that takes other files (`writable`).
fn refused(e: io::Error, name: &OsStr, writable: impl FnOnce() -> bool) -> io::Error {
    let none = match e.raw_os_error() {
        Some(libc::EOPNOTSUPP | libc::ENOSYS) => true,
        Some(libc::EPERM) => writable(),
        _ => false,
    };
    match none {
        true => io::Error::new(
            io::ErrorKind::Unsupported,
            tr!("copy-no-links", name = name.to_string_lossy().into_owned()),
        ),
        false => e,
    }
}

/// Whether following link `src` goes through entry `id` on its way or ends at it: put over that
/// entry, the link would point at itself and what `id` held would be gone.
pub(crate) fn leads_through(src: &Path, id: FileId) -> bool {
    std::fs::read_link(src).is_ok_and(|says| walk_meets(folder_of(src), &says, id))
}

/// Whether the way to the folder `src` lies in goes through link `id`: once another entry takes
/// that link's name, `src` names nothing.
pub(crate) fn lies_through(src: &Path, id: FileId) -> bool {
    let at = std::path::absolute(src).unwrap_or_else(|_| src.to_path_buf());
    at.parent()
        .is_some_and(|dir| walk_meets(PathBuf::from("/"), dir, id))
}

/// Whether following `way` from the real folder `at`, links included, comes to entry `id`.
fn walk_meets(mut at: PathBuf, way: &Path, id: FileId) -> bool {
    const MOST: usize = 40;
    let parts = |p: &Path| -> Vec<OsString> {
        (p.components().rev())
            .map(|c| c.as_os_str().to_owned())
            .collect()
    };
    let (mut todo, mut links) = (parts(way), 1);
    while let Some(part) = todo.pop() {
        match Path::new(&part).components().next() {
            Some(Component::RootDir) => at = PathBuf::from("/"),
            Some(Component::ParentDir) => {
                at.pop();
            }
            Some(Component::Normal(name)) => {
                at.push(name);
                let Ok(meta) = std::fs::symlink_metadata(&at) else {
                    return false;
                };
                if (meta.dev(), meta.ino()) == id {
                    return true;
                }
                if meta.is_symlink() {
                    links += 1;
                    let Ok(says) = std::fs::read_link(&at) else {
                        return false;
                    };
                    if links > MOST {
                        return false;
                    }
                    at.pop();
                    todo.extend(parts(&says));
                }
            }
            _ => {}
        }
    }
    false
}

/// The entries of a folder that a merge did not land under their own names, by path under it: the
/// name each landed under beside another, or None for one that did not land.
pub(crate) type Elsewhere = BTreeMap<PathBuf, Option<OsString>>;

/// Whether `rest` under `dir` is there, as far as its first link: nothing is followed.
fn stands(dir: &Path, rest: &Path) -> bool {
    let mut at = dir.to_path_buf();
    for part in rest.components() {
        at.push(part);
        match std::fs::symlink_metadata(&at) {
            Ok(m) if m.is_symlink() => return true,
            Ok(_) => {}
            Err(_) => return false,
        }
    }
    true
}

/// One item's turn in a put.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Turn {
    pub index: usize,
    /// For a relative link to another item of the put, or to something inside one: that item, and
    /// the way on from it.
    pub with: Option<(usize, PathBuf)>,
}

impl Turn {
    /// Where the link's target landed, from the put's folder `dir`, by the names the items
    /// `landed` under; None when it did not.
    pub(crate) fn target(
        &self,
        dir: &Path,
        landed: &HashMap<usize, (OsString, Elsewhere)>,
    ) -> Option<PathBuf> {
        let (on, rest) = self.with.as_ref()?;
        let (name, elsewhere) = landed.get(on)?;
        let (mut to, mut under) = (PathBuf::from(name), PathBuf::new());
        for part in rest.components() {
            under.push(part);
            match elsewhere.get(&under) {
                Some(name) => to.push(name.as_ref()?),
                None => to.push(part),
            }
        }
        (rest.as_os_str().is_empty() || stands(dir, &to)).then_some(to)
    }
}

/// The order `items` are put in: theirs, but a relative link to another of them after that one, so
/// that it says the name that item landed under.
pub(crate) fn turns(items: &[PutItem]) -> Vec<Turn> {
    let plain = |it: &PutItem| it.op != DropOp::Shortcut && !it.is_app;
    let says: Vec<Option<PathBuf>> = (items.iter())
        .map(|it| {
            plain(it)
                .then(|| std::fs::read_link(&it.src).ok())
                .flatten()
        })
        .map(|says| says.filter(|s| s.is_relative()))
        .collect();
    let mut with: Vec<Option<(usize, PathBuf)>> = vec![None; items.len()];
    if says.iter().any(Option::is_some) {
        let mut folders: HashMap<&Path, PathBuf> = HashMap::new();
        let mut held: HashMap<PathBuf, usize> = HashMap::new();
        for (i, it) in items.iter().enumerate().filter(|(_, it)| plain(it)) {
            let parent = it.src.parent().unwrap_or(Path::new(""));
            let folder = folders.entry(parent).or_insert_with(|| folder_of(&it.src));
            if let Some(name) = it.src.file_name() {
                held.entry(folder.join(name)).or_insert(i);
            }
        }
        for (i, says) in says.iter().enumerate() {
            let Some(says) = says else { continue };
            let parent = items[i].src.parent().unwrap_or(Path::new(""));
            let to = there(says, &folders[parent]);
            // A `..` past a name may lead out of the item the name is in.
            if to.components().any(|c| c == Component::ParentDir) {
                continue;
            }
            with[i] = to.ancestors().find_map(|a| {
                let on = *held.get(a)?;
                let rest = to.strip_prefix(a).ok()?;
                let inside = rest.as_os_str().is_empty() || stands(a, rest);
                (on != i && inside).then(|| (on, rest.to_path_buf()))
            });
        }
    }
    let mut out = Vec::with_capacity(items.len());
    let mut taken = vec![false; items.len()];
    for i in 0..items.len() {
        let mut chain = Vec::new();
        let mut next = Some(i);
        while let Some(at) = next.filter(|&at| !taken[at]) {
            taken[at] = true;
            chain.push(at);
            next = with[at].as_ref().map(|w| w.0);
        }
        out.extend(chain.into_iter().rev().map(|index| Turn {
            index,
            with: with[index].clone(),
        }));
    }
    out
}

#[cfg(test)]
thread_local! {
    /// Tests: links are refused as a FAT disk refuses them.
    static NO_LINKS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jobs::{PutEvent, PutJob};
    use crate::ops::{PutError, put_in, put_in_with};
    use crate::replace::{Replacing, Seen};
    use crate::undo::{UndoStack, Undoable};
    use std::fs;
    use std::os::unix::fs::symlink;

    fn put(src: &Path, dir: &Path, op: DropOp) -> Result<OsString, PutError> {
        let name = src.file_name().unwrap().to_string_lossy();
        put_in(src, &name, false, dir, op, &[], &|_| None)
    }

    /// Puts `src` over what holds its name in `dir`, as a Yes on the prompt does.
    fn put_over(src: &Path, dir: &Path, op: DropOp) -> Result<OsString, PutError> {
        let name = src.file_name().unwrap();
        let over = Replacing {
            seen: Seen::of(&dir.join(name)).unwrap(),
            ..Replacing::default()
        };
        let shown = name.to_string_lossy();
        put_in_with(src, &shown, false, dir, op, &[], &|_| None, Some(&over))
    }

    fn items(srcs: &[PathBuf], op: DropOp) -> Vec<PutItem> {
        (srcs.iter())
            .map(|src| PutItem {
                src: src.clone(),
                display_name: src.file_name().unwrap().to_string_lossy().into_owned(),
                is_app: false,
                tell: None,
                op,
                shortcut: Box::new(|_| None),
                replace: None,
                sub: None,
            })
            .collect()
    }

    fn run(srcs: &[PathBuf], dir: &Path, op: DropOp) -> Vec<PutEvent> {
        let mut job = PutJob::start(items(srcs, op), dir.to_path_buf(), || {});
        let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
        let mut got = Vec::new();
        while !job.is_finished() {
            assert!(std::time::Instant::now() < until, "the job ends: {got:?}");
            std::thread::sleep(std::time::Duration::from_millis(2));
            got.extend(job.poll());
        }
        got
    }

    /// `a` with `a/file.txt` and `a/sub`, and an empty `b/deep`.
    fn tree() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let t = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(t.path()).unwrap();
        let (a, b) = (root.join("a"), root.join("b/deep"));
        fs::create_dir_all(a.join("sub")).unwrap();
        fs::create_dir_all(&b).unwrap();
        fs::write(a.join("file.txt"), "file").unwrap();
        fs::write(a.join("sub/in.txt"), "in").unwrap();
        (t, a, b)
    }

    #[test]
    fn a_relative_link_says_the_way_from_its_new_folder() {
        let says = |was: &str, old: &str, new: &str| {
            way(Path::new(new), &there(Path::new(was), Path::new(old)))
                .to_string_lossy()
                .into_owned()
        };
        assert_eq!(says("x.txt", "/u/a", "/u/b/c"), "../../a/x.txt");
        assert_eq!(says("../b/c/x", "/u/a", "/u/b/c"), "x");
        assert_eq!(says("../b/c", "/u/a", "/u/b/c"), ".");
        assert_eq!(says("./../../../..", "/u/a", "/u/b"), "../..");
        let through = says("ln/../x", "/u/a", "/u/b");
        assert_eq!(through, "../a/ln/../x", "ln may be a link");
    }

    #[test]
    fn a_copied_link_lands_as_a_link_to_the_same_place() {
        let (_t, a, b) = tree();
        for (name, says, lands) in [
            ("file", "file.txt", "../../a/file.txt"),
            ("folder", "sub", "../../a/sub"),
            ("broken", "gone/x", "../../a/gone/x"),
            ("absolute", "/nowhere/x", "/nowhere/x"),
        ] {
            symlink(says, a.join(name)).unwrap();
            assert_eq!(put(&a.join(name), &b, DropOp::Copy).unwrap(), name);
            assert_eq!(fs::read_link(b.join(name)).unwrap(), Path::new(lands));
            assert_eq!(fs::read_link(a.join(name)).unwrap(), Path::new(says));
        }
        let same = fs::canonicalize(b.join("folder/in.txt")).unwrap();
        assert_eq!(same, a.join("sub/in.txt"));
        assert_eq!(
            put(&a.join("file"), &a, DropOp::Copy).unwrap(),
            "Copy of file"
        );
        let beside = fs::read_link(a.join("Copy of file")).unwrap();
        assert_eq!(
            beside,
            Path::new("file.txt"),
            "in its own folder it stays as it is"
        );
    }

    #[test]
    fn a_link_inside_a_copied_folder_keeps_its_text() {
        let (_t, a, b) = tree();
        symlink("in.txt", a.join("sub/ln")).unwrap();
        put(&a.join("sub"), &b, DropOp::Copy).unwrap();
        assert_eq!(
            fs::read_link(b.join("sub/ln")).unwrap(),
            Path::new("in.txt")
        );
    }

    #[test]
    fn undoing_a_moved_link_gives_it_its_old_text_and_a_redo_the_new_one() {
        let (_t, a, b) = tree();
        symlink("./file.txt", a.join("ln")).unwrap();
        let got = run(&[a.join("ln")], &b, DropOp::Move);
        let [
            PutEvent::Landed {
                relinked, id, left, ..
            },
            PutEvent::Finished,
        ] = &got[..]
        else {
            panic!("{got:?}");
        };
        assert!(left.is_empty());
        assert!(fs::symlink_metadata(a.join("ln")).is_err());
        let moved = || fs::read_link(b.join("ln")).unwrap();
        assert_eq!(moved(), Path::new("../../a/file.txt"));
        let undo = Undoable::Move {
            from: a.join("ln"),
            to: b.join("ln"),
            listed: false,
            id: *id,
            left: None,
            link: relinked.clone(),
        };
        let mut u = UndoStack::default();
        u.push(undo);
        u.undo_in(None, false).unwrap().unwrap();
        assert_eq!(
            fs::read_link(a.join("ln")).unwrap(),
            Path::new("./file.txt")
        );
        assert!(fs::symlink_metadata(b.join("ln")).is_err());
        u.redo_in(None).unwrap().unwrap();
        assert_eq!(moved(), Path::new("../../a/file.txt"));
        assert_eq!(fs::read_to_string(a.join("file.txt")).unwrap(), "file");
    }

    #[test]
    fn undoing_a_copied_link_takes_the_copy_and_nothing_it_points_at() {
        let (t, a, b) = tree();
        let bins = crate::trash::Bins::new(t.path().join("Trash"), Vec::new());
        for (name, says) in [("file", "file.txt"), ("folder", "sub"), ("broken", "gone")] {
            symlink(says, a.join(name)).unwrap();
            let got = run(&[a.join(name)], &b, DropOp::Copy);
            let PutEvent::Landed { copied, .. } = &got[0] else {
                panic!("{got:?}");
            };
            let mut u = UndoStack::default();
            u.push(Undoable::Copied(b.join(name), *copied));
            u.undo_in(Some(&bins), false).unwrap().unwrap();
            assert!(fs::symlink_metadata(b.join(name)).is_err(), "{name}");
            assert_eq!(fs::read_link(a.join(name)).unwrap(), Path::new(says));
        }
        assert_eq!(fs::read_to_string(a.join("file.txt")).unwrap(), "file");
        assert_eq!(fs::read_to_string(a.join("sub/in.txt")).unwrap(), "in");
    }

    #[test]
    fn a_link_onto_another_drive_says_the_whole_path() {
        let (_t, a, _) = tree();
        let Ok(shm) = tempfile::tempdir_in("/dev/shm") else {
            return;
        };
        let dev = |p: &Path| fs::metadata(p).unwrap().dev();
        if dev(shm.path()) == dev(&a) {
            eprintln!("/dev/shm and the temp dir share a drive: nothing to cross");
            return;
        }
        for (name, op) in [("ln", DropOp::Copy), ("ln2", DropOp::Move)] {
            symlink("sub", a.join(name)).unwrap();
            put(&a.join(name), shm.path(), op).unwrap();
            assert_eq!(fs::read_link(shm.path().join(name)).unwrap(), a.join("sub"));
        }
        assert!(fs::symlink_metadata(a.join("ln2")).is_err());
        assert!(a.join("sub/in.txt").is_file());
    }

    #[test]
    fn a_link_put_over_a_file_leaves_what_it_points_at_alone() {
        for op in [DropOp::Copy, DropOp::Move] {
            let (_t, a, b) = tree();
            symlink("file.txt", a.join("ln")).unwrap();
            fs::write(b.join("ln"), "old").unwrap();
            put_over(&a.join("ln"), &b, op).unwrap();
            let says = fs::read_link(b.join("ln")).unwrap();
            assert_eq!(says, Path::new("../../a/file.txt"));
            assert_eq!(fs::read_to_string(a.join("file.txt")).unwrap(), "file");
            assert_eq!(
                fs::symlink_metadata(a.join("ln")).is_ok(),
                op == DropOp::Copy
            );
            assert_eq!(fs::read_dir(&b).unwrap().count(), 1, "no part stays");
        }
    }

    #[test]
    fn a_link_never_replaces_what_it_reaches() {
        for op in [DropOp::Copy, DropOp::Move] {
            let (_t, a, b) = tree();
            fs::write(b.join("x"), "kept").unwrap();
            symlink("../b/deep/x", a.join("x")).unwrap();
            let e = put_over(&a.join("x"), &b, op).unwrap_err();
            assert!(matches!(e, PutError::SameFile), "{e}");
            assert_eq!(fs::read_to_string(b.join("x")).unwrap(), "kept");

            symlink("x", b.join("way")).unwrap();
            symlink("../b/deep/way", a.join("way")).unwrap();
            let e = put_over(&a.join("way"), &b, op).unwrap_err();
            assert!(matches!(e, PutError::SameFile), "a link on the way: {e}");
            assert_eq!(fs::read_link(b.join("way")).unwrap(), Path::new("x"));
            assert!(fs::symlink_metadata(a.join("way")).is_ok());
        }
    }

    #[test]
    fn an_item_never_replaces_the_link_it_is_reached_through() {
        for op in [DropOp::Copy, DropOp::Move] {
            let (_t, a, b) = tree();
            fs::write(a.join("a"), "kept").unwrap();
            symlink(&a, b.join("a")).unwrap();
            for src in [b.join("a/a"), b.join("a/sub/../a")] {
                let e = put_over(&src, &b, op).unwrap_err();
                assert!(matches!(e, PutError::SameFile), "{e}");
            }
            assert_eq!(fs::read_link(b.join("a")).unwrap(), a);
            assert_eq!(fs::read_to_string(a.join("a")).unwrap(), "kept");

            // A folder merged into one it was reached through a link in.
            fs::create_dir(a.join("deep")).unwrap();
            fs::write(a.join("deep/a"), "new").unwrap();
            let e = put_over(&b.join("a/deep"), b.parent().unwrap(), op).unwrap_err();
            assert!(matches!(e, PutError::SameFile), "{e}");
            assert_eq!(fs::read_link(b.join("a")).unwrap(), a);
            assert!(a.join("deep/a").exists());
        }
    }

    #[test]
    fn a_drive_without_links_says_so_and_keeps_the_link() {
        let (_t, a, b) = tree();
        symlink("file.txt", a.join("ln")).unwrap();
        symlink("in.txt", a.join("sub/inner")).unwrap();
        NO_LINKS.set(true);
        let copied = put(&a.join("ln"), &b, DropOp::Copy)
            .unwrap_err()
            .to_string();
        let moved = put(&a.join("ln"), &b, DropOp::Move)
            .unwrap_err()
            .to_string();
        let folder = put(&a.join("sub"), &b, DropOp::Copy)
            .unwrap_err()
            .to_string();
        NO_LINKS.set(false);
        let said = "'ln' is a link, and the drive or device it is going to cannot hold links.";
        assert_eq!((copied.as_str(), moved.as_str()), (said, said));
        assert!(folder.starts_with("'inner' is a link"), "{folder}");
        assert_eq!(fs::read_link(a.join("ln")).unwrap(), Path::new("file.txt"));
        assert_eq!(fs::read_dir(&b).unwrap().count(), 0, "nothing landed");
        let e = io::Error::from_raw_os_error(libc::EPERM);
        let locked = refused(e, OsStr::new("ln"), || false);
        assert_eq!(
            locked.raw_os_error(),
            Some(libc::EPERM),
            "a folder that refuses any file"
        );
    }

    #[test]
    fn a_link_put_with_its_target_points_at_it_where_it_landed() {
        for op in [DropOp::Copy, DropOp::Move] {
            let (_t, a, b) = tree();
            symlink("mid", a.join("first")).unwrap();
            symlink("file.txt", a.join("mid")).unwrap();
            symlink("sub/in.txt", a.join("inner")).unwrap();
            fs::write(b.join("file.txt"), "other").unwrap();
            let names = ["first", "mid", "inner", "file.txt", "sub"];
            let got = run(&names.map(|n| a.join(n)), &b, op);
            assert_eq!(got.len(), 6, "{got:?}");
            let says = |n: &str| fs::read_link(b.join(n)).unwrap();
            assert_eq!(says("first"), Path::new("mid"));
            assert_eq!(says("mid"), Path::new("file (2).txt"));
            assert_eq!(says("inner"), Path::new("sub/in.txt"));
            assert_eq!(fs::read_to_string(b.join("first")).unwrap(), "file");
            assert_eq!(fs::read_to_string(b.join("file.txt")).unwrap(), "other");
        }
    }

    #[test]
    fn a_link_whose_target_stayed_behind_still_points_at_it() {
        let (_t, a, b) = tree();
        symlink("gone.txt", a.join("ln")).unwrap();
        let mut job = PutJob::start_asking(
            items(&[a.join("ln"), a.join("gone.txt")], DropOp::Move),
            b.clone(),
            std::time::Duration::from_secs(30),
            || {},
        );
        let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while !job.is_finished() {
            assert!(std::time::Instant::now() < until, "the job ends");
            for ev in job.poll() {
                if let PutEvent::Failed { .. } = ev {
                    job.meter().decide(crate::progress::Decision::Skip);
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let says = fs::read_link(b.join("ln")).unwrap();
        assert_eq!(says, Path::new("../../a/gone.txt"));
    }

    #[test]
    fn a_link_goes_over_a_link_that_leads_to_the_same_place() {
        for op in [DropOp::Copy, DropOp::Move] {
            let (_t, a, b) = tree();
            symlink("file.txt", a.join("ln")).unwrap();
            symlink("../../a/file.txt", b.join("ln")).unwrap();
            symlink("/nowhere/x", a.join("far")).unwrap();
            symlink("/nowhere/x", b.join("far")).unwrap();
            symlink("sub", a.join("dir")).unwrap();
            symlink("../../a/sub", b.join("dir")).unwrap();
            for name in ["ln", "far", "dir"] {
                put_over(&a.join(name), &b, op).unwrap_or_else(|e| panic!("{op:?} {name}: {e}"));
                assert_eq!(
                    fs::symlink_metadata(a.join(name)).is_ok(),
                    op == DropOp::Copy
                );
            }
            let says = |n: &str| fs::read_link(b.join(n)).unwrap();
            assert_eq!(says("ln"), Path::new("../../a/file.txt"));
            assert_eq!(says("far"), Path::new("/nowhere/x"));
            assert_eq!(says("dir"), Path::new("../../a/sub"));
            assert_eq!(fs::read_to_string(a.join("file.txt")).unwrap(), "file");
            assert_eq!(fs::read_to_string(a.join("sub/in.txt")).unwrap(), "in");
            assert_eq!(fs::read_dir(&b).unwrap().count(), 3, "no part stays");
        }
    }

    #[test]
    fn a_file_goes_over_a_link_that_leads_to_it() {
        for op in [DropOp::Copy, DropOp::Move] {
            let (_t, a, b) = tree();
            symlink("../../a/file.txt", b.join("file.txt")).unwrap();
            put_over(&a.join("file.txt"), &b, op).unwrap();
            assert!(fs::symlink_metadata(b.join("file.txt")).unwrap().is_file());
            assert_eq!(fs::read_to_string(b.join("file.txt")).unwrap(), "file");
            assert_eq!(a.join("file.txt").exists(), op == DropOp::Copy);
        }
    }

    #[test]
    fn a_folder_never_replaces_the_one_it_lies_in() {
        for op in [DropOp::Copy, DropOp::Move] {
            let (_t, a, _) = tree();
            fs::create_dir(a.join("a")).unwrap();
            fs::write(a.join("a/deep.txt"), "deep").unwrap();
            symlink("a", a.join("way")).unwrap();
            for src in [a.join("a"), a.join("way/../a")] {
                let e = put_over(&src, a.parent().unwrap(), op).unwrap_err();
                assert!(matches!(e, PutError::Occupied), "{e}");
            }
            assert_eq!(fs::read_to_string(a.join("a/deep.txt")).unwrap(), "deep");
            assert_eq!(fs::read_to_string(a.join("file.txt")).unwrap(), "file");
        }
    }

    #[test]
    fn a_link_below_the_document_root_is_refused() {
        let (t, a, b) = tree();
        let root = fs::canonicalize(t.path()).unwrap().join("doc");
        fs::create_dir_all(root.join("id/dir")).unwrap();
        crate::dropdata::DOCUMENT_ROOT.set(Some(root.clone()));
        let secret = a.join("file.txt");
        for ln in ["id/ln", "id/dir/ln"] {
            symlink(&secret, root.join(ln)).unwrap();
        }
        symlink("id/dir", root.join("way")).unwrap();
        fs::write(root.join("id/dir/ok.txt"), "ok").unwrap();
        // The portal's mount is a file system of its own, so a move from it copies.
        crate::trash::CROSS_MOUNTS.set(true);
        for op in [DropOp::Copy, DropOp::Move] {
            for src in ["id/ln", "id/dir", "way/ln"] {
                let e = put(&root.join(src), &b, op).unwrap_err().to_string();
                let said = "'ln' is a link in a folder a sandboxed program can change, so it cannot be copied or moved.";
                assert_eq!(e, said, "{op:?} {src}");
            }
            assert_eq!(fs::read_dir(&b).unwrap().count(), 0, "nothing landed");
        }
        fs::create_dir(b.join("dir")).unwrap();
        fs::write(b.join("dir/ok.txt"), "old").unwrap();
        for op in [DropOp::Copy, DropOp::Move] {
            put_over(&root.join("id/dir"), &b, op).unwrap_err();
            assert!(fs::symlink_metadata(b.join("dir/ln")).is_err(), "{op:?}");
        }
        assert!(fs::symlink_metadata(root.join("id/dir/ln")).is_ok());
        crate::trash::CROSS_MOUNTS.set(false);
        crate::dropdata::DOCUMENT_ROOT.set(None);
    }

    /// Runs `srcs` into `dir`, the folder `sub` among them merged into the one there with its
    /// files answered as `over` says.
    fn run_merging(srcs: &[PathBuf], dir: &Path, op: DropOp, over: Replacing) {
        let mut items = items(srcs, op);
        let sub = items.iter_mut().find(|it| it.src.ends_with("sub"));
        sub.unwrap().replace = Some(over);
        let mut job = PutJob::start(items, dir.to_path_buf(), || {});
        let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while !job.is_finished() {
            assert!(std::time::Instant::now() < until, "the job ends");
            std::thread::sleep(std::time::Duration::from_millis(2));
            for ev in job.poll() {
                assert!(!matches!(ev, PutEvent::Failed { .. }), "{ev:?}");
            }
        }
    }

    #[test]
    fn a_link_into_a_merged_folder_points_at_what_landed() {
        for op in [DropOp::Copy, DropOp::Move] {
            for beside in [false, true] {
                let (_t, a, b) = tree();
                fs::write(a.join("sub/new.txt"), "new").unwrap();
                symlink("sub/in.txt", a.join("clash")).unwrap();
                symlink("sub/new.txt", a.join("came")).unwrap();
                symlink("sub/gone", a.join("broken")).unwrap();
                fs::create_dir(b.join("sub")).unwrap();
                fs::write(b.join("sub/in.txt"), "theirs").unwrap();
                fs::write(b.join("sub/gone"), "theirs").unwrap();
                let over = Replacing {
                    seen: Seen::of(&b.join("sub")).unwrap(),
                    beside: (beside.then(|| PathBuf::from("in.txt")).into_iter()).collect(),
                    ..Replacing::default()
                };
                let srcs = ["clash", "came", "broken", "sub"].map(|n| a.join(n));
                run_merging(&srcs, &b, op, over);
                let says = |n: &str| fs::read_link(b.join(n)).unwrap();
                assert_eq!(says("came"), Path::new("sub/new.txt"));
                assert_eq!(says("broken"), Path::new("../../a/sub/gone"));
                let clash = match beside {
                    true => "sub/in (2).txt",
                    false => "../../a/sub/in.txt",
                };
                assert_eq!(says("clash"), Path::new(clash), "{op:?}");
                assert_eq!(fs::read_to_string(b.join("clash")).unwrap(), "in");
                let theirs = fs::read_to_string(b.join("sub/in.txt")).unwrap();
                assert_eq!(theirs, "theirs");
            }
        }
    }

    #[test]
    fn links_to_each_other_each_get_one_turn() {
        let (_t, a, _) = tree();
        symlink("two", a.join("one")).unwrap();
        symlink("one", a.join("two")).unwrap();
        symlink("self", a.join("self")).unwrap();
        let srcs = ["one", "file.txt", "two", "self"].map(|n| a.join(n));
        let turns = turns(&items(&srcs, DropOp::Move));
        let order: Vec<_> = turns.iter().map(|t| t.index).collect();
        assert_eq!(order, [2, 0, 1, 3]);
        let plain = items(&[a.join("file.txt"), a.join("sub")], DropOp::Copy);
        let order: Vec<_> = super::turns(&plain).iter().map(|t| t.index).collect();
        assert_eq!(order, [0, 1], "other items keep their order");
    }
}
