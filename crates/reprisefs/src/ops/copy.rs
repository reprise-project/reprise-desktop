use super::MAX_DEPTH;
use super::at;
use super::cut::Cut;
use super::left::{LeftOut, Why};
use super::parts::Dest;
use crate::progress::Decision;
use crate::undo::FileId;
use reprisekit::tr;
use std::collections::HashMap;
use std::ffi::{CStr, CString, OsStr, OsString};
use std::fs::File;
use std::io;
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

/// Copy a folder and everything under it to `dest`, which must not exist yet
/// (`AlreadyExists`, left untouched). A symlink is copied as a symlink, as
/// `cp -a` does: following one would lose the shortcut and let a link pointing
/// back up the tree recurse. Entries are listed before `dest` exists, so a `dest`
/// inside `src` is never walked. Both trees are walked through folders held open, so a folder
/// renamed or replaced by a link while the copy runs neither feeds it nor receives entries. The
/// tree is built under a hidden part name beside `dest` and renamed to it once whole
/// ([`super::land_part`]): a copy that fails part way removes only the part. Entries that are
/// neither files, folders nor links (a FIFO, a socket) are skipped: `fs::copy` would block opening
/// them. Under a put that asks, an entry that fails is put to the host, which may skip it
/// ([`crate::progress::entry_failed`]).
pub fn copy_dir_all(src: &Path, dest: &Path) -> io::Result<()> {
    copy_dir_until(src, Top::Follow, dest, &AtomicBool::new(false)).map(drop)
}

/// How a copy opens its top item, the one entry it reaches by path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Top {
    /// Through a link at its name, except under the document portal's root ([`open_source`]): the
    /// item the user picked.
    Follow,
    /// Only while it is still the file or folder with this device and inode, as a walk found it.
    Is(FileId),
}

impl Top {
    /// What a walk's `lstat` (or a `stat`, for an item the user picked) found.
    pub(crate) fn is(meta: &std::fs::Metadata) -> Top {
        Top::Is((meta.dev(), meta.ino()))
    }

    /// Open `path` with `flags` ([`open_source`]), then check it is the item this names.
    fn open(self, path: &Path, flags: libc::c_int) -> io::Result<File> {
        let file = File::from(open_source(path, libc::O_RDONLY | flags)?);
        if let Top::Is(id) = self {
            same_entry(&file, id)?;
        }
        Ok(file)
    }
}

/// Fails unless the open `file` is entry `id`, as a walk found it.
pub(crate) fn same_entry(file: &File, id: FileId) -> io::Result<()> {
    let meta = file.metadata()?;
    if (meta.dev(), meta.ino()) == id {
        return Ok(());
    }
    Err(entry_changed())
}

/// The error for an entry that is no longer what a walk found.
fn entry_changed() -> io::Error {
    of_entry(io::ErrorKind::Other, tr!("copy-entry-changed"))
}

/// [`copy_dir_all`] of `src` opened as `top`, checking `stop` before each entry. Once it is set
/// the copy fails with `Interrupted` and removes its part. Returns what it left out.
pub(crate) fn copy_dir_until(
    src: &Path,
    top: Top,
    dest: &Path,
    stop: &AtomicBool,
) -> io::Result<LeftOut> {
    let made = std::cell::RefCell::new(None);
    super::land_part(
        dest,
        |part| {
            *made.borrow_mut() = Some(build_dir(src, top, part, stop)?);
            Ok(())
        },
        |_| Ok(()),
        stop,
    )?;
    Ok(made.into_inner().map(Made::into_left).unwrap_or_default())
}

/// What a folder copy made of a source folder: the folder as it was listed, and by name what was
/// made of each entry. An entry skipped, added after the listing, or of a kind a copy leaves (a
/// FIFO, a socket, a device) is absent; the skipped and left ones are in `left`.
#[derive(Debug)]
pub(crate) struct Made {
    id: Ident,
    entries: HashMap<OsString, Entry>,
    left: Vec<(OsString, Why)>,
    /// The skipped entries whose unfinished copy was still there after the answer.
    cut: Vec<(OsString, Why, Cut)>,
}

/// What a folder copy made of one entry: a file or link as the copy read it, or a folder.
#[derive(Debug)]
pub(crate) enum Entry {
    Leaf(Ident),
    Folder(Made),
}

impl Made {
    fn new(id: Ident) -> Made {
        Made {
            id,
            entries: HashMap::new(),
            left: Vec::new(),
            cut: Vec::new(),
        }
    }

    /// Removes what the skipped entries of the whole tree left unfinished, now that the copy is
    /// about to land, and names in `left` each that still stays. `dir` is the copied folder, or why it
    /// cannot be reached. Fails once `stop` is set.
    fn settle(
        &mut self,
        dest: &Path,
        dir: Result<BorrowedFd, &str>,
        stop: &AtomicBool,
    ) -> io::Result<()> {
        let words = |e| reprisekit::ioerr::why(&crate::netshare::met(dest, e));
        for (name, why, cut) in self.cut.drain(..) {
            unless_cancelled(stop)?;
            crate::progress::step();
            let removed = dir.map_err(str::to_owned);
            let why = match removed.and_then(|d| cut.remove(d).map_err(words)) {
                Ok(()) => why,
                Err(stays) => Why::Unfinished(stays),
            };
            self.left.push((name, why));
        }
        for (name, entry) in &mut self.entries {
            let Entry::Folder(made) = entry else { continue };
            if !made.has_cut() {
                continue;
            }
            let sub = dir.map_err(str::to_owned).and_then(|d| {
                let flags = libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW;
                (at::c_name(name).and_then(|n| at::open_at(d, &n, flags))).map_err(words)
            });
            let sub = sub.as_ref().map(AsFd::as_fd).map_err(String::as_str);
            made.settle(dest, sub, stop)?;
        }
        Ok(())
    }

    /// Removes what the skipped entries of this folder, open as `dir`, left unfinished, up to the
    /// first that stays: a removal after the folder took its source's mode and date fails or moves
    /// the date.
    fn clear_cut(&mut self, dir: BorrowedFd, stop: &AtomicBool) {
        let removed = (self.cut.iter())
            .take_while(|(_, _, cut)| {
                crate::progress::step();
                !stop.load(Ordering::Relaxed) && cut.remove(dir).is_ok()
            })
            .count();
        let skipped = self.cut.drain(..removed).map(|(name, why, _)| (name, why));
        self.left.extend(skipped);
    }

    fn has_cut(&self) -> bool {
        !self.cut.is_empty()
            || (self.entries.values()).any(|e| matches!(e, Entry::Folder(m) if m.has_cut()))
    }

    /// The entries the copy skipped or left, by their path under this folder.
    pub(crate) fn into_left(self) -> LeftOut {
        fn walk(made: Made, under: &Path, out: &mut LeftOut) {
            let mut folders: Vec<_> = (made.entries.into_iter())
                .filter_map(|(name, e)| match e {
                    Entry::Folder(m) => Some((name, m)),
                    Entry::Leaf(_) => None,
                })
                .collect();
            folders.sort_by(|a, b| a.0.cmp(&b.0));
            for (name, why) in made.left {
                out.add(under.join(name), why);
            }
            for (name, m) in folders {
                walk(m, &under.join(name), out);
            }
        }
        let mut out = LeftOut::default();
        walk(self, Path::new(""), &mut out);
        out
    }

    /// The source folder as the copy listed it.
    pub(crate) fn id(&self) -> &Ident {
        &self.id
    }

    pub(crate) fn get(&self, name: &OsStr) -> Option<&Entry> {
        self.entries.get(name)
    }
}

impl Entry {
    pub(crate) fn id(&self) -> &Ident {
        match self {
            Entry::Leaf(id) => id,
            Entry::Folder(made) => &made.id,
        }
    }

    pub(crate) fn folder(&self) -> Option<&Made> {
        match self {
            Entry::Leaf(_) => None,
            Entry::Folder(made) => Some(made),
        }
    }
}

/// A source entry as a copy read it, with `size` the bytes the copy wrote. A move removes the
/// original only while it still [`Ident::matches`] this, so an entry resaved or appended to since
/// stays. No ctime: unlinking one hard link moves the ctime of the others.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Ident {
    dev: u64,
    ino: u64,
    kind: u32,
    size: u64,
    mtime: (i64, i64),
}

impl Ident {
    pub(crate) fn of(m: &std::fs::Metadata) -> Ident {
        use std::os::unix::fs::MetadataExt;
        Ident {
            dev: m.dev(),
            ino: m.ino(),
            kind: m.mode() & libc::S_IFMT,
            size: m.size(),
            mtime: (m.mtime(), m.mtime_nsec()),
        }
    }

    pub(crate) fn of_stat(st: &libc::stat) -> Ident {
        Ident {
            dev: st.st_dev,
            ino: st.st_ino,
            kind: st.st_mode & libc::S_IFMT,
            size: st.st_size as u64,
            mtime: (st.st_mtime, st.st_mtime_nsec),
        }
    }

    pub(crate) fn file_id(&self) -> crate::undo::FileId {
        (self.dev, self.ino)
    }

    /// Whether `now` is still the entry the copy read: the same inode and kind, and for anything
    /// but a folder (whose size and mtime its own entries move) the same size and mtime.
    pub(crate) fn matches(&self, now: &Ident) -> bool {
        let same = (self.dev, self.ino, self.kind) == (now.dev, now.ino, now.kind);
        same && (self.kind == libc::S_IFDIR || (self.size, self.mtime) == (now.size, now.mtime))
    }
}

/// [`copy_dir_until`] built straight at `to`, which a failure removes whole. Returns what it
/// made, which is all of `src` unless the host skipped entries. Each folder is made private and
/// takes its source's mode ([`super::fileio::copy_meta`]) once its own entries have landed. Fails when the folder opened at `to`
/// cannot be the one made there ([`own_made`]), or `to` no longer names it once they have.
pub(crate) fn build_dir(
    src: &Path,
    top: Top,
    to: &(impl Dest + ?Sized),
    stop: &AtomicBool,
) -> io::Result<Made> {
    let dest = to.path();
    let id = Ident::of(&std::fs::symlink_metadata(src)?);
    let from = top.open(src, libc::O_DIRECTORY)?;
    let from_meta = from.metadata()?;
    let entries = listing(from.as_fd())?;
    let (parent, name) = super::erase::parent_and_name(dest)?;
    at::mkdir_at(parent.as_fd(), &name, 0o700)?;
    let made_here = File::from(at::open_dir(parent.as_fd(), &name, false)?);
    let st = at::stat_fd(made_here.as_fd())?;
    own_made(&at::stat_fd(parent.as_fd())?, &st)?;
    let here = (st.st_dev, st.st_ino);
    to.made_as(made_here.as_fd(), here);
    let mut made = Made::new(id);
    let gadget = super::fileio::gadget_umask(src);
    let (held_from, held_to) = (
        Held {
            dir: &from,
            path: src,
        },
        Held {
            dir: &made_here,
            path: dest,
        },
    );
    copy_entries(held_from, held_to, entries, 0, stop, gadget, &mut made)
        .and_then(|()| still_at(parent.as_fd(), &name, here))
        .and_then(|()| made.settle(dest, Ok(made_here.as_fd()), stop))
        .and_then(|()| super::fileio::copy_meta(&from, &from_meta, &made_here, false, gadget))
        .map(|()| made)
        .inspect_err(|_| {
            super::cut::clear(parent.as_fd(), &name, Some(here));
        })
}

/// Fails unless the folder opened at the name a copy just made in `parent` (`made`) can be that
/// folder: where any account may rename (group or other write, no sticky bit), one owned by
/// neither this user nor `parent`'s owner was put there by another.
pub(super) fn own_made(parent: &libc::stat, made: &libc::stat) -> io::Result<()> {
    let shared = parent.st_mode & (libc::S_IWGRP | libc::S_IWOTH) != 0
        && parent.st_mode & libc::S_ISVTX == 0;
    if shared && ![super::fileio::euid(), parent.st_uid].contains(&made.st_uid) {
        return Err(io::Error::other(tr!("copy-moved")));
    }
    Ok(())
}

/// Fails unless `name` in `dir` is still entry `id`, which a copy made there.
pub(crate) fn still_at(dir: BorrowedFd, name: &CStr, id: FileId) -> io::Result<()> {
    match at::stat_at(dir, name) {
        Ok(st) if (st.st_dev, st.st_ino) == id => Ok(()),
        Ok(_) => Err(io::Error::other(tr!("copy-moved"))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Err(io::Error::other(tr!("copy-moved"))),
        Err(e) => Err(e),
    }
}

/// Opens `path` for a copy to read, beneath the document portal's root following no link when it
/// is below it ([`crate::dropdata::open_unlinked_below`]).
pub(crate) fn open_source(path: &Path, flags: libc::c_int) -> io::Result<std::os::fd::OwnedFd> {
    crate::dropdata::open_unlinked_below(&crate::dropdata::document_root(), path, flags)
}

/// The names in the folder open as `dir`, sorted.
fn listing(dir: BorrowedFd) -> io::Result<Vec<CString>> {
    let mut names: Vec<_> = (super::erase::entries_at(dir)?)
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    names.sort();
    Ok(names)
}

/// A folder a copy holds open, and its path, which names it to the host and in tests. A walk holds
/// two per level, at most `2 * MAX_DEPTH` (512) descriptors, half the usual soft open-file limit:
/// reopening by name above a cap would follow a folder swapped for a link.
#[derive(Clone, Copy)]
struct Held<'a> {
    dir: &'a File,
    path: &'a Path,
}

/// Copy `entries` of `from` into `to`, which sits `depth` folders below the top, each one copied
/// whole entered in `made`. `gadget` is the umask of a copy off a phone or camera
/// ([`super::fileio::gadget_umask`]).
fn copy_entries(
    from: Held,
    to: Held,
    entries: Vec<CString>,
    depth: usize,
    stop: &AtomicBool,
    gadget: Option<u32>,
    made: &mut Made,
) -> io::Result<()> {
    for name in entries {
        unless_cancelled(stop)?;
        crate::progress::step();
        let os = OsStr::from_bytes(name.to_bytes());
        let (from_path, to_path) = (from.path.join(os), to.path.join(os));
        #[cfg(test)]
        if let Some(mut hook) = BEFORE_ENTRY.take() {
            hook(&to_path);
            BEFORE_ENTRY.set(Some(hook));
        }
        let entry_from = Held {
            dir: from.dir,
            path: &from_path,
        };
        let entry_to = Held {
            dir: to.dir,
            path: &to_path,
        };
        let mut cut: Option<Cut> = None;
        loop {
            let cleared = (cut.as_ref()).map_or(Ok(()), |c| c.remove(to.dir.as_fd()));
            let copied = cleared.and_then(|()| {
                cut = None;
                copy_entry(entry_from, entry_to, &name, depth, stop, gadget, &mut cut)
            });
            let e = match copied {
                Ok(Some(entry)) => {
                    made.entries.insert(os.to_os_string(), entry);
                    break;
                }
                Ok(None) => {
                    made.left.push((os.to_os_string(), Why::Special));
                    break;
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => return Err(e),
                Err(e) => e,
            };
            match crate::progress::entry_failed(&from_path, e) {
                Err(e) => {
                    let e = super::unfit::met(e, os, to.path);
                    return Err(in_tree(os.as_ref(), e));
                }
                Ok((Decision::Retry, _)) => {}
                Ok((Decision::Skip, why)) => {
                    match cut.take_if(|c| c.remove(to.dir.as_fd()).is_err()) {
                        Some(cut) => made.cut.push((os.to_os_string(), why, cut)),
                        None => made.left.push((os.to_os_string(), why)),
                    }
                    break;
                }
                Ok((Decision::Abort | Decision::Pending, _)) => {
                    return Err(io::Error::new(io::ErrorKind::Interrupted, Declined));
                }
            }
        }
    }
    Ok(())
}

/// Fails with `Interrupted` once `stop` is set.
fn unless_cancelled(stop: &AtomicBool) -> io::Result<()> {
    match stop.load(Ordering::Relaxed) {
        true => Err(io::Error::new(
            io::ErrorKind::Interrupted,
            tr!("copy-cancelled"),
        )),
        false => Ok(()),
    }
}

/// Ends a folder copy whose host answered Cancel about one of its entries
/// ([`crate::progress::entry_failed`]): the put ends without asking about the folder again.
#[derive(Debug)]
pub(crate) struct Declined;

impl Declined {
    pub(crate) fn of(e: &io::Error) -> bool {
        e.get_ref().is_some_and(|inner| inner.is::<Declined>())
    }
}

impl std::fmt::Display for Declined {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&tr!("copy-cancelled"))
    }
}

impl std::error::Error for Declined {}

/// One entry of [`copy_entries`], `name` in `from.dir` copied to `name` in `to.dir`, and what was
/// made of it: none for a FIFO, socket or device, which is left as it is. Nothing is followed: a
/// link is copied as a link, and an entry that is no longer what the `lstat` found fails. A failure
/// leaves in `cut` what it made and could not remove.
fn copy_entry(
    from: Held,
    to: Held,
    name: &CStr,
    depth: usize,
    stop: &AtomicBool,
    gadget: Option<u32>,
    cut: &mut Option<Cut>,
) -> io::Result<Option<Entry>> {
    let st = at::stat_at(from.dir.as_fd(), name)?;
    let id = Ident::of_stat(&st);
    let open = |flags| open_entry(from.dir.as_fd(), name, flags, id.file_id());
    match st.st_mode & libc::S_IFMT {
        libc::S_IFLNK => {
            let target = super::links::read_at(from.dir.as_fd(), name)?;
            super::links::make_at(&target, to.dir.as_fd(), name, to.path)
                .inspect_err(|e| *cut = Cut::unmade(to.dir.as_fd(), name, e))
                .map_err(twin_name)?;
            Ok(Some(Entry::Leaf(id)))
        }
        libc::S_IFDIR => {
            if depth + 1 >= MAX_DEPTH {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    tr!("folder-too-deep", depth = MAX_DEPTH),
                ));
            }
            let src = open(libc::O_DIRECTORY)?;
            let src_meta = src.metadata()?;
            let entries = listing(src.as_fd())?;
            let dst = at::mkdir_at(to.dir.as_fd(), name, 0o700)
                .and_then(|()| at::open_dir(to.dir.as_fd(), name, false))
                .inspect_err(|e| *cut = Cut::unmade(to.dir.as_fd(), name, e))
                .map_err(twin_name)?;
            let dst = File::from(dst);
            let mut made = Made::new(id);
            let (from, to) = (
                Held {
                    dir: &src,
                    path: from.path,
                },
                Held {
                    dir: &dst,
                    path: to.path,
                },
            );
            copy_entries(from, to, entries, depth + 1, stop, gadget, &mut made)?;
            made.clear_cut(dst.as_fd(), stop);
            // Once its entries have landed: each one landing moves the folder's mtime.
            super::fileio::copy_meta(&src, &src_meta, &dst, false, gadget)?;
            Ok(Some(Entry::Folder(made)))
        }
        libc::S_IFREG => {
            #[cfg(test)]
            before_read(from.path);
            let src = open(libc::O_NONBLOCK)?;
            let made = copy_file(src, from.path, to.dir.as_fd(), name, gadget, |_, _| {}, cut);
            Ok(Some(Entry::Leaf(made.map_err(twin_name)?)))
        }
        _ => Ok(None),
    }
}

/// Open `name` in `dir` with `flags` (read-only unless they say `O_PATH`), through no link, failing
/// unless it is still entry `id` as a walk's `lstat` found it.
pub(crate) fn open_entry(
    dir: BorrowedFd,
    name: &CStr,
    flags: libc::c_int,
    id: FileId,
) -> io::Result<File> {
    let file = File::from(
        at::open_at(dir, name, libc::O_RDONLY | libc::O_NOFOLLOW | flags)
            // A link (ELOOP) or a file where a folder was (ENOTDIR) took the entry's place.
            .map_err(|e| match e.raw_os_error() {
                Some(libc::ELOOP | libc::ENOTDIR) => entry_changed(),
                _ => e,
            })?,
    );
    same_entry(&file, id)?;
    Ok(file)
}

/// `e`, met at `under` inside a folder being copied, named by that path: "sub/locked: Permission
/// denied". One already named gains `under` in front; the kind stays, the OS error is the `source`.
/// An error that is its own sentence (a cancel, a tree too deep) is about the whole copy and passes
/// as it is, as does any at an empty `under` (the folder itself). A silent server's
/// ([`crate::netshare::met`]) and an [`of_entry`] were met at an entry, so they are named.
pub(crate) fn in_tree(under: &Path, e: io::Error) -> io::Error {
    let kind = e.kind();
    let named = match e.get_ref() {
        _ if under.as_os_str().is_empty() => return e,
        None => InTree {
            under: under.to_path_buf(),
            error: e,
        },
        Some(inner) if inner.is::<InTree>() => {
            let inner = e.into_inner().and_then(|i| i.downcast::<InTree>().ok());
            let InTree { under: rest, error } = *inner.expect("checked above");
            InTree {
                under: under.join(rest),
                error,
            }
        }
        Some(inner) if inner.is::<OfEntry>() || crate::netshare::is_silent(&e) => InTree {
            under: under.to_path_buf(),
            error: e,
        },
        Some(_) => return e,
    };
    io::Error::new(kind, named)
}

/// An error about the entry it is met at, in the sentence `text`. It leaves the name to the box and to
/// [`in_tree`], so that entries failing alike share their reason.
pub(crate) fn of_entry(kind: io::ErrorKind, text: String) -> io::Error {
    io::Error::new(kind, OfEntry(text))
}

/// The payload of [`of_entry`]'s error.
#[derive(Debug)]
struct OfEntry(String);

impl std::fmt::Display for OfEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for OfEntry {}

/// The payload of [`in_tree`]'s error.
#[derive(Debug)]
struct InTree {
    under: std::path::PathBuf,
    error: io::Error,
}

/// The path [`in_tree`] named `e` by and why it was met; None for an error not named.
pub(crate) fn met_in_tree(e: &io::Error) -> Option<(&Path, String)> {
    let InTree { under, error } = e.get_ref()?.downcast_ref()?;
    Some((under, reprisekit::ioerr::why(error)))
}

impl std::fmt::Display for InTree {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let why = reprisekit::ioerr::why(&self.error);
        write!(f, "{}: {why}", self.under.display())
    }
}

impl std::error::Error for InTree {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.error)
    }
}

#[cfg(test)]
type EntryHook = Box<dyn FnMut(&Path)>;

#[cfg(test)]
thread_local! {
    /// Tests: run with each path a folder copy is about to make inside its tree, or a merge is
    /// about to put an entry at.
    pub(crate) static BEFORE_ENTRY: std::cell::Cell<Option<EntryHook>> =
        const { std::cell::Cell::new(None) };
}

#[cfg(test)]
thread_local! {
    /// Tests: run with each source file a copy is about to open.
    pub(crate) static BEFORE_READ: std::cell::Cell<Option<EntryHook>> =
        const { std::cell::Cell::new(None) };
}

#[cfg(test)]
fn before_read(from: &Path) {
    if let Some(mut hook) = BEFORE_READ.take() {
        hook(from);
        BEFORE_READ.set(Some(hook));
    }
}

/// An `AlreadyExists` inside a folder the copy made: two names the drive reads as one (`Makefile`
/// and `makefile` on FAT or exFAT). Its own kind, so no caller takes it for a taken destination
/// name and numbers past it.
fn twin_name(e: io::Error) -> io::Error {
    match e.kind() {
        io::ErrorKind::AlreadyExists => {
            of_entry(io::ErrorKind::InvalidFilename, tr!("copy-twin-name"))
        }
        _ => e,
    }
}

/// `fs::copy`, except that an existing `to` is an `AlreadyExists` error
/// instead of being overwritten: the name was picked as free a moment
/// ago and nothing else may have taken it since. Keeps `from`'s mode, less its set-ID bits (a new
/// file's off a phone or camera), where the
/// file system keeps modes ([`super::fileio::copy_meta`]), xattrs (the launcher trust marker re-made for the copy) and
/// times; until then the copy has no group or other bits. A copy that fails after `to` was
/// created removes it; one whose process dies leaves it, so puts copy into a part
/// ([`super::land_part`]).
///
/// `from`, opened as `top` ([`open_source`]), must be a regular file: anything else is an `InvalidInput` error
/// before `to` is made. The open is non-blocking, so a FIFO is refused instead of waiting for a
/// writer.
pub(crate) fn copy_new(from: &Path, top: Top, to: &(impl Dest + ?Sized)) -> io::Result<()> {
    copy_read(from, top, to).map(drop)
}

/// [`copy_new`], returning `from` as it was opened, sized by the bytes written.
pub(crate) fn copy_read(from: &Path, top: Top, dest: &(impl Dest + ?Sized)) -> io::Result<Ident> {
    #[cfg(test)]
    before_read(from);
    let src = top.open(from, libc::O_NONBLOCK)?;
    let (dir, name) = super::erase::parent_and_name(dest.path())?;
    let gadget = super::fileio::gadget_umask(from);
    let made = |held: BorrowedFd, id| dest.made_as(held, id);
    copy_file(src, from, dir.as_fd(), &name, gadget, made, &mut None)
}

/// [`copy_read`] of the open `src`, read from path `from`, into a new file `name` in `dir`, with
/// `made` run with it, held open, and its device and inode once that exists. `gadget` is as
/// [`copy_entries`]', `cut` as [`copy_entry`]'s.
fn copy_file(
    mut src: File,
    from: &Path,
    dir: BorrowedFd,
    name: &CStr,
    gadget: Option<u32>,
    made: impl FnOnce(BorrowedFd, FileId),
    cut: &mut Option<Cut>,
) -> io::Result<Ident> {
    let opened = src.metadata()?;
    if !opened.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Only files and folders can be copied.",
        ));
    }
    // Owner read and write until `copy_meta`: setting an xattr needs write permission.
    let mut dst = File::from(
        at::create_at(dir, name, 0o600).inspect_err(|e| *cut = Cut::unmade(dir, name, e))?,
    );
    let mut id = None;
    let copied = (|| {
        let st = at::stat_fd(dst.as_fd())?;
        id = Some((st.st_dev, st.st_ino));
        made(dst.as_fd(), (st.st_dev, st.st_ino));
        let size = match crate::progress::current() {
            Some(meter) => {
                meter.set_current(from.file_name().unwrap_or_default());
                copy_metered(&mut src, &dst, &meter)?
            }
            None => io::copy(&mut src, &mut dst)?,
        };
        super::fileio::copy_meta(&src, &src.metadata()?, &dst, true, gadget)?;
        Ok(Ident {
            size,
            ..Ident::of(&opened)
        })
    })();
    if copied.is_err() {
        // gvfs's FUSE folder of a phone sends an open file's data to the device before it
        // unlinks it; emptied first, a cancelled copy goes at once. Closed, as gvfs says a file it
        // lost is there for as long as it is open.
        let _ = dst.set_len(0);
        let held = at::hold(dst.as_fd()).ok();
        drop(dst);
        *cut = Cut::of(dir, name, id, held);
    }
    copied
}

/// [`copy_new`] under a put's meter: 1 MiB chunks through `copy_file_range` (else read and
/// write), each counted, paused and cancellable, a large file flushed as it goes.
fn copy_metered(
    src: &mut std::fs::File,
    dst: &std::fs::File,
    meter: &crate::progress::Meter,
) -> io::Result<u64> {
    use std::io::{Read, Write};
    use std::os::fd::AsRawFd;
    const CHUNK: usize = 1 << 20;
    let mut buf = Vec::new();
    let mut back = crate::progress::Writeback::new();
    let mut len = 0u64;
    let mut out = dst;
    let mut ranged = true;
    loop {
        #[cfg(test)]
        if len > 0 {
            super::cut::lost()?;
        }
        let n = if ranged {
            // SAFETY: both fds are open; null offsets use and advance each file's own position.
            let n = unsafe {
                libc::copy_file_range(
                    src.as_raw_fd(),
                    std::ptr::null_mut(),
                    dst.as_raw_fd(),
                    std::ptr::null_mut(),
                    CHUNK,
                    0,
                )
            };
            if n >= 0 {
                n as usize
            } else {
                let e = io::Error::last_os_error();
                match e.raw_os_error() {
                    Some(libc::EINTR) => continue,
                    Some(libc::EXDEV | libc::ENOSYS | libc::EOPNOTSUPP | libc::EINVAL)
                        if len == 0 =>
                    {
                        ranged = false;
                        continue;
                    }
                    _ => return Err(e),
                }
            }
        } else {
            if buf.is_empty() {
                let size = src.metadata().map_or(0, |m| m.len());
                buf = vec![0; size.clamp(1 << 16, CHUNK as u64) as usize];
            }
            match src.read(&mut buf) {
                Ok(n) => {
                    out.write_all(&buf[..n])?;
                    n
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        };
        if n == 0 {
            break;
        }
        len += n as u64;
        back.advance(dst, len, meter);
        meter.wrote(n as u64)?;
    }
    meter.wrote_file(dst, len, back.used());
    Ok(len)
}
