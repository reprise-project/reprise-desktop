use super::MAX_DEPTH;
use super::at;
use super::cut::Cut;
use super::left::{LeftOut, Why};
use super::mounts::went;
use super::parts::Dest;
use super::program;
use crate::dropdata;
use crate::progress::Decision;
use crate::undo::FileId;
use reprisekit::tr;
use std::collections::HashMap;
use std::ffi::{CStr, CString, OsStr, OsString};
use std::fs::File;
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

/// Copies a folder to `dest`, which must not exist yet. A symlink is copied as one: following it
/// could recurse into a folder above. Entries are listed before `dest` exists, so a `dest` inside
/// `src` is never walked, and both trees are walked through folders held open, so one swapped for a
/// link meanwhile neither feeds the copy nor receives entries. The tree is built under a hidden
/// part name and renamed once whole ([`super::land_part`]). FIFOs, sockets and devices are skipped.
/// Under a put that asks, an entry that fails is put to the host
/// ([`crate::progress::entry_failed`]).
pub fn copy_dir_all(src: &Path, dest: &Path) -> io::Result<()> {
    copy_dir_until(src, Top::Follow, dest, &AtomicBool::new(false)).map(drop)
}

/// How a copy opens its top item, the one entry it reaches by path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Top {
    /// Through a link at its name, as [`open_source`] lets it: the item the user picked.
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
        let file = File::from(open_source(path, libc::O_RDONLY | flags).map_err(swapped)?);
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

fn entry_changed() -> io::Error {
    of_entry(io::ErrorKind::Other, tr!("copy-entry-changed"))
}

/// [`copy_dir_all`] of `src` opened as `top`. `stop` set before it lands removes its part and fails
/// it with `Interrupted`. Returns what it left out.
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
    Folder(Box<Made>),
}

impl Made {
    fn new(id: Ident) -> Made {
        Made { id, entries: HashMap::new(), left: Vec::new(), cut: Vec::new() }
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
            super::go_on(stop)?;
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

    /// As [`Made::settle`] for this folder alone, up to the first that stays: a removal after the
    /// folder took its source's mode and date fails or moves the date.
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
                walk(*m, &under.join(name), out);
            }
        }
        let mut out = LeftOut::default();
        walk(self, Path::new(""), &mut out);
        out
    }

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

/// A source entry as a copy read it, with `size` the bytes written. A move removes only an original
/// that still [`Ident::matches`]. No ctime: unlinking one hard link moves the ctime of the others.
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

    /// A folder's size and mtime are not compared: its own entries move them.
    pub(crate) fn matches(&self, now: &Ident) -> bool {
        let same = (self.dev, self.ino, self.kind) == (now.dev, now.ino, now.kind);
        same && (self.kind == libc::S_IFDIR || (self.size, self.mtime) == (now.size, now.mtime))
    }

    /// [`Ident::matches`] but for the inode number.
    pub(super) fn alike(&self, now: &Ident) -> bool {
        (Ident { ino: now.ino, ..*self }).matches(now)
    }

    /// [`Ident::matches`] of the item at `path`, which may have another inode number by `now`
    /// ([`super::unfit::renumbers`]).
    pub(super) fn still(&self, now: &Ident, path: &Path) -> bool {
        self.matches(now) || self.alike(now) && super::unfit::renumbers(path)
    }
}

/// [`copy_dir_until`] built straight at `to`, which a failure removes whole. Each folder is private
/// until its entries have landed and it takes its source's mode. Fails when the folder opened at
/// `to` cannot be the one made there ([`own_made`]), or `to` no longer names it.
pub(crate) fn build_dir(
    src: &Path,
    top: Top,
    to: &(impl Dest + ?Sized),
    stop: &AtomicBool,
) -> io::Result<Made> {
    let dest = to.path();
    let id = Ident::of(&std::fs::symlink_metadata(src)?);
    if to.takes(src) {
        return Ok(Made::new(id));
    }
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
    let asked = Asked::of(src, &made_here);
    let (held_from, held_to) =
        (Held { dir: &from, path: src }, Held { dir: &made_here, path: to.shown() });
    copy_entries(held_from, held_to, entries, 0, stop, asked, &mut made)
        .and_then(|()| still_at(parent.as_fd(), &name, here))
        .and_then(|()| made.settle(dest, Ok(made_here.as_fd()), stop))
        .and_then(|()| super::fileio::copy_meta(&from, &from_meta, &made_here, false, asked.gadget))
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

/// Through no link when a sandboxed program named `path` ([`dropdata::unlinked_root`]).
pub(crate) fn open_source(path: &Path, flags: libc::c_int) -> io::Result<OwnedFd> {
    match dropdata::unlinked_root(path) {
        Some(root) => dropdata::open_unlinked_below(&root, path, flags),
        None => at::open_at(at::cwd(), &at::c_path(path)?, flags),
    }
}

fn listing(dir: BorrowedFd) -> io::Result<Vec<CString>> {
    let mut names: Vec<_> =
        (super::erase::entries_at(dir)?).into_iter().map(|(name, _)| name).collect();
    names.sort();
    Ok(names)
}

/// `path` names it to the host and in tests. A walk holds two per level, at most 512 descriptors,
/// half the usual soft limit: reopening by name above a cap would follow a folder swapped for a
/// link.
#[derive(Clone, Copy)]
struct Held<'a> {
    dir: &'a File,
    path: &'a Path,
}

/// What the two drives of a copy are asked once for all of it.
#[derive(Clone, Copy)]
struct Asked {
    /// The umask of a copy off a drive without modes ([`super::fileio::gadget_umask`]).
    gadget: Option<u32>,
    /// The drive it goes to [`program::hides`] what it could not write.
    hides: bool,
}

impl Asked {
    fn of(from: &Path, to: impl AsFd) -> Asked {
        Asked { gadget: super::fileio::gadget_umask(from), hides: program::hides(to) }
    }
}

/// `to` sits `depth` folders below the top. Each entry copied whole is entered in `made`.
fn copy_entries(
    from: Held,
    to: Held,
    entries: Vec<CString>,
    depth: usize,
    stop: &AtomicBool,
    asked: Asked,
    made: &mut Made,
) -> io::Result<()> {
    for name in entries {
        super::go_on(stop)?;
        crate::progress::step();
        let os = OsStr::from_bytes(name.to_bytes());
        let (from_path, to_path) = (from.path.join(os), to.path.join(os));
        #[cfg(test)]
        if let Some(mut hook) = BEFORE_ENTRY.take() {
            hook(&to_path);
            BEFORE_ENTRY.set(Some(hook));
        }
        if let Some(why) = super::parts::left_out(os, from.path) {
            made.left.push((os.to_os_string(), why));
            continue;
        }
        let entry_from = Held { dir: from.dir, path: &from_path };
        let entry_to = Held { dir: to.dir, path: &to_path };
        let mut cut: Option<Cut> = None;
        let before = crate::progress::counted();
        loop {
            let cleared = (cut.as_ref()).map_or(Ok(()), |c| c.remove(to.dir.as_fd()));
            let copied = cleared.and_then(|()| {
                cut = None;
                copy_entry(entry_from, entry_to, &name, depth, stop, asked, &mut cut)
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
            // The copy fails whole then, and its Retry starts on the drive that is there.
            let answer = match went(from.dir, from.path) || went(to.dir, to.path) {
                true => Err(e),
                false => crate::progress::entry_failed(&from_path, e, before),
            };
            match answer {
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

/// What was made of entry `name`; none for a FIFO, socket or device, which is left. Nothing is
/// followed: a link is copied as a link, and an entry that is no longer what the `lstat` found
/// fails. A failure leaves in `cut` what it made and could not remove.
fn copy_entry(
    from: Held,
    to: Held,
    name: &CStr,
    depth: usize,
    stop: &AtomicBool,
    asked: Asked,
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
            let (from, to) =
                (Held { dir: &src, path: from.path }, Held { dir: &dst, path: to.path });
            copy_entries(from, to, entries, depth + 1, stop, asked, &mut made)?;
            made.clear_cut(dst.as_fd(), stop);
            // Once its entries have landed: each one landing moves the folder's mtime.
            super::fileio::copy_meta(&src, &src_meta, &dst, false, asked.gadget)?;
            Ok(Some(Entry::Folder(Box::new(made))))
        }
        libc::S_IFREG => {
            #[cfg(test)]
            before_read(from.path);
            let src = open(libc::O_NONBLOCK)?;
            let made = copy_file(src, from.path, to.dir.as_fd(), name, asked, |_, _| {}, cut);
            Ok(Some(Entry::Leaf(made.map_err(twin_name)?)))
        }
        _ => Ok(None),
    }
}

/// Through no link, failing unless it is still entry `id` as a walk's `lstat` found it.
pub(crate) fn open_entry(
    dir: BorrowedFd,
    name: &CStr,
    flags: libc::c_int,
    id: FileId,
) -> io::Result<File> {
    let flags = libc::O_RDONLY | libc::O_NOFOLLOW | flags;
    let file = File::from(at::open_at(dir, name, flags).map_err(swapped)?);
    same_entry(&file, id)?;
    Ok(file)
}

/// `e`, or that a link (`ELOOP`) or a file where a folder was (`ENOTDIR`) took the item's place.
fn swapped(e: io::Error) -> io::Error {
    match e.raw_os_error() {
        Some(libc::ELOOP | libc::ENOTDIR) => entry_changed(),
        _ => e,
    }
}

/// `e`, met at `under` inside a folder being copied, named by that path ("sub/locked: Permission
/// denied"); one already named gains `under` in front. An error about the whole copy (a cancel, a
/// tree too deep) passes as it is, as does any at an empty `under`. A silent server's
/// ([`crate::netshare::met`]) and an [`of_entry`] are named.
pub(crate) fn in_tree(under: &Path, e: io::Error) -> io::Error {
    let kind = e.kind();
    let named = match e.get_ref() {
        _ if under.as_os_str().is_empty() => return e,
        None => InTree { under: under.to_path_buf(), error: e },
        Some(inner) if inner.is::<InTree>() => {
            let inner = e.into_inner().and_then(|i| i.downcast::<InTree>().ok());
            let InTree { under: rest, error } = *inner.expect("checked above");
            InTree { under: under.join(rest), error }
        }
        Some(inner) if inner.is::<OfEntry>() || crate::netshare::is_silent(&e) => {
            InTree { under: under.to_path_buf(), error: e }
        }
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

/// The path and reason [`in_tree`] gave `e`; None for another error.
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
    /// Tests: run with each path a folder copy or a merge is about to put an entry at.
    pub(crate) static BEFORE_ENTRY: std::cell::Cell<Option<EntryHook>> =
        const { std::cell::Cell::new(None) };
}

#[cfg(test)]
thread_local! {
    /// Tests: how the job's watch took the last try to clone a file.
    pub(crate) static CLONED_AT: std::cell::Cell<Option<crate::progress::Rest>> =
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

/// Two names the drive reads as one (`Makefile` and `makefile` on FAT or exFAT). Its own kind, so
/// no caller takes it for a taken destination name and numbers past it.
fn twin_name(e: io::Error) -> io::Error {
    match e.kind() {
        io::ErrorKind::AlreadyExists => {
            of_entry(io::ErrorKind::InvalidFilename, tr!("copy-twin-name"))
        }
        _ => e,
    }
}

/// `fs::copy`, except that an existing `to` is an `AlreadyExists` error. Keeps `from`'s mode,
/// xattrs and times ([`super::fileio::copy_meta`]); until then the copy has no group or other bits.
/// A copy that fails after `to` was created removes it; one whose process dies leaves it, so puts
/// copy into a part ([`super::land_part`]).
///
/// `from`, opened as `top`, must be a regular file, else `InvalidInput` before `to` is made. The
/// open is non-blocking, so a FIFO does not wait for a writer.
pub(crate) fn copy_new(from: &Path, top: Top, to: &(impl Dest + ?Sized)) -> io::Result<()> {
    copy_read(from, top, to).map(drop)
}

/// [`copy_new`], returning `from` as it was opened, sized by the bytes written.
pub(crate) fn copy_read(from: &Path, top: Top, dest: &(impl Dest + ?Sized)) -> io::Result<Ident> {
    #[cfg(test)]
    before_read(from);
    // A socket cannot be opened at all, and the error does not say why.
    if std::fs::symlink_metadata(from).is_ok_and(|m| !m.is_file() && !m.is_symlink()) {
        return Err(special());
    }
    let src = top.open(from, libc::O_NONBLOCK)?;
    if dest.takes(from) {
        return Ok(Ident::of(&src.metadata()?));
    }
    let (dir, name) = super::erase::parent_and_name(dest.path())?;
    let asked = Asked::of(from, &dir);
    let made = |held: BorrowedFd, id| dest.made_as(held, id);
    copy_file(src, from, dir.as_fd(), &name, asked, made, &mut None)
}

fn special() -> io::Error {
    of_entry(io::ErrorKind::InvalidInput, tr!("special-copy"))
}

/// `made` runs with the new file, held open, and its device and inode. `cut` is as [`copy_entry`]'s.
fn copy_file(
    mut src: File,
    from: &Path,
    dir: BorrowedFd,
    name: &CStr,
    asked: Asked,
    made: impl FnOnce(BorrowedFd, FileId),
    cut: &mut Option<Cut>,
) -> io::Result<Ident> {
    let opened = src.metadata()?;
    if !opened.is_file() {
        return Err(special());
    }
    // Owner read and write until `copy_meta`: setting an xattr needs write permission.
    let mut dst = File::from(
        at::create_at(dir, name, 0o600).inspect_err(|e| *cut = Cut::unmade(dir, name, e))?,
    );
    // What went before may free its room only while this one is written.
    let tight = asked.hides && program::is_full(&dst);
    let mut id = None;
    let copied = (|| {
        let st = at::stat_fd(dst.as_fd())?;
        id = Some((st.st_dev, st.st_ino));
        made(dst.as_fd(), (st.st_dev, st.st_ino));
        let size = match crate::progress::current() {
            Some(meter) => {
                meter.set_current(from.file_name().unwrap_or_default());
                copy_metered(&mut src, &dst, asked.hides, &meter)?
            }
            None => io::copy(&mut src, &mut dst)?,
        };
        program::written_on(asked.hides, &dst)?;
        super::fileio::copy_meta(&src, &src.metadata()?, &dst, true, asked.gadget)?;
        Ok(Ident { size, ..Ident::of(&opened) })
    })();
    let (copied, held) = match copied {
        Ok(made) if !asked.hides => return Ok(made),
        Ok(made) => {
            let held = at::hold(dst.as_fd()).ok();
            (program::close_written(dst, &at::path_in(dir, name), tight).map(|_| made), held)
        }
        Err(e) => {
            // gvfs's FUSE folder of a phone sends an open file's data to the device before it
            // unlinks it; emptied first, a cancelled copy goes at once. Closed, as gvfs says a file it
            // lost is there for as long as it is open.
            let _ = dst.set_len(0);
            let held = at::hold(dst.as_fd()).ok();
            drop(dst);
            (Err(e), held)
        }
    };
    if copied.is_err() {
        *cut = Cut::of(dir, name, id, held);
    }
    copied
}

/// What a `copy_file_range` call left to do.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Ranged {
    /// It copied this much; 0 at the end of the file.
    Went(usize),
    Again,
    /// Read and write instead.
    ByHand,
}

/// `begun`: an earlier call copied some. A first one that copies nothing tells of an empty file or
/// of a FUSE file whose size is only known once it is read, which has a size of 0.
pub(super) fn ranged(went: io::Result<usize>, begun: bool) -> io::Result<Ranged> {
    let e = match went {
        Ok(0) if !begun => return Ok(Ranged::ByHand),
        Ok(n) => return Ok(Ranged::Went(n)),
        Err(e) => e,
    };
    match e.raw_os_error() {
        Some(libc::EINTR) => Ok(Ranged::Again),
        Some(libc::EXDEV | libc::ENOSYS | libc::EOPNOTSUPP | libc::EINVAL) if !begun => {
            Ok(Ranged::ByHand)
        }
        _ => Err(e),
    }
}

/// Whether `file` is on a file system that says truly where its files have holes and leaves one at
/// once where a write goes past the end. FAT writes the zeros out first, in one long call.
fn keeps_holes(file: &File) -> bool {
    let fs = at::fs_type(file).ok();
    [
        libc::BTRFS_SUPER_MAGIC,
        libc::EXT4_SUPER_MAGIC,
        libc::F2FS_SUPER_MAGIC,
        libc::NFS_SUPER_MAGIC,
        libc::OVERLAYFS_SUPER_MAGIC,
        libc::TMPFS_MAGIC,
        libc::XFS_SUPER_MAGIC,
    ]
    .iter()
    .any(|&known| fs == Some(known as u64))
}

/// Where the first stretch of data at or past `from` starts and ends, `file` set to its start; None
/// when only a hole is left.
fn next_data(file: &File, from: u64) -> io::Result<Option<(u64, u64)>> {
    let seek = |to: u64, whence| {
        // SAFETY: `file` is open.
        match unsafe { libc::lseek(file.as_raw_fd(), to as libc::off_t, whence) } {
            -1 => Err(io::Error::last_os_error()),
            at => Ok(at as u64),
        }
    };
    let start = match seek(from, libc::SEEK_DATA) {
        Err(e) if e.raw_os_error() == Some(libc::ENXIO) => return Ok(None),
        start => start?,
    };
    let end = seek(start, libc::SEEK_HOLE)?;
    seek(start, libc::SEEK_SET)?;
    Ok(Some((start, end)))
}

/// [`copy_new`] under a put's meter, which counts, pauses and cancels it: one clone where the file
/// system shares the blocks, else chunk by chunk, with the holes of a sparse file kept.
fn copy_metered(
    src: &mut std::fs::File,
    dst: &std::fs::File,
    hides: bool,
    meter: &crate::progress::Meter,
) -> io::Result<u64> {
    use std::io::{Read, Seek, SeekFrom, Write};
    const CHUNK: usize = 1 << 20;
    // One flush at the end of a large file could outlast the job's watch, and hears no Cancel.
    const FLUSH_EVERY: u64 = if cfg!(test) { 2 << 20 } else { 64 << 20 };
    // A flush: the file system writes out what is dirty of `src` before it shares the blocks.
    let cloned = meter.flush_wait(|| {
        #[cfg(test)]
        CLONED_AT.set(Some(meter.stirring().1));
        // SAFETY: both fds are open; one that fails leaves both files at their start.
        unsafe { libc::ioctl(dst.as_raw_fd(), libc::FICLONE, src.as_raw_fd()) == 0 }
    });
    if cloned {
        let len = dst.metadata()?.len();
        meter.wrote(len)?;
        meter.wrote_file(dst, len, true);
        return Ok(len);
    }
    let mut buf = Vec::new();
    let mut back = crate::progress::Writeback::default();
    let mut len = 0u64;
    let mut out = dst;
    let (mut range, mut begun) = (true, false);
    let meta = src.metadata()?;
    let mut sparse = meta.blocks() * 512 < meta.len() && keeps_holes(src) && keeps_holes(dst);
    // Where the stretch of data being copied ends.
    let mut until = if sparse { 0 } else { u64::MAX };
    loop {
        #[cfg(test)]
        if len > 0 {
            super::cut::lost()?;
        }
        if len == until {
            let size = src.metadata()?.len().max(len);
            match next_data(src, len) {
                Ok(Some((start, end))) => {
                    meter.wrote(start - len)?;
                    len = start;
                    out.seek(SeekFrom::Start(len))?;
                    // The last stretch goes on to the end of what can be read.
                    until = if start < end && end < size { end } else { u64::MAX };
                }
                Ok(None) => {
                    meter.wrote(size - len)?;
                    len = size;
                    break;
                }
                Err(_) if len == 0 => {
                    (sparse, until) = (false, u64::MAX);
                    src.seek(SeekFrom::Start(0))?;
                }
                Err(e) => return Err(e),
            }
        }
        let chunk = usize::try_from(until - len).map_or(CHUNK, |left| left.min(CHUNK));
        let n = if range {
            // SAFETY: both fds are open; null offsets use and advance each file's own position.
            let went = unsafe {
                libc::copy_file_range(
                    src.as_raw_fd(),
                    std::ptr::null_mut(),
                    dst.as_raw_fd(),
                    std::ptr::null_mut(),
                    chunk,
                    0,
                )
            };
            let went = usize::try_from(went).map_err(|_| io::Error::last_os_error());
            match ranged(went, begun)? {
                Ranged::Went(n) => {
                    begun = true;
                    n
                }
                Ranged::Again => continue,
                Ranged::ByHand => {
                    range = false;
                    continue;
                }
            }
        } else {
            if buf.is_empty() {
                let size = src.metadata().map_or(0, |m| m.len());
                buf = vec![0; size.clamp(1 << 16, CHUNK as u64) as usize];
            }
            let room = buf.len().min(chunk);
            match src.read(&mut buf[..room]) {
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
        back.advance(dst, len, meter)?;
        if hides && len / FLUSH_EVERY > (len - n as u64) / FLUSH_EVERY {
            program::sync_written(dst)?;
        }
        meter.wrote(n as u64)?;
    }
    if sparse {
        dst.set_len(len)?;
    }
    let windowed = back.used();
    // A small file is left to the flush of the whole drive, which cannot name one it lost.
    if windowed && crate::jobs::flushes_at_end(dst) {
        back.finish(dst, len, meter)?;
    }
    meter.wrote_file(dst, len, windowed);
    Ok(len)
}
