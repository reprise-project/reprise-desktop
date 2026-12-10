use super::MAX_DEPTH;
use super::left::{LeftOut, Why};
use super::parts::Dest;
use crate::progress::Decision;
use reprisekit::tr;
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

/// Copy a folder and everything under it to `dest`, which must not exist yet
/// (`AlreadyExists`, left untouched). A symlink is copied as a symlink, as
/// `cp -a` does: following one would lose the shortcut and let a link pointing
/// back up the tree recurse. Entries are listed before `dest` exists, so a `dest`
/// inside `src` is never walked. The tree is built under a hidden part name beside
/// `dest` and renamed to it once whole ([`super::land_part`]): a copy that fails
/// part way removes only the part. Entries that are neither files, folders nor
/// links (a FIFO, a socket) are skipped: `fs::copy` would block opening them.
/// Under a put that asks, an entry that fails is put to the host, which may skip
/// it ([`crate::progress::entry_failed`]).
pub fn copy_dir_all(src: &Path, dest: &Path) -> io::Result<()> {
    copy_dir_until(src, dest, &AtomicBool::new(false)).map(drop)
}

/// [`copy_dir_all`], checking `stop` before each entry. Once it is set
/// the copy fails with `Interrupted` and removes its part. Returns what it left out.
pub(crate) fn copy_dir_until(src: &Path, dest: &Path, stop: &AtomicBool) -> io::Result<LeftOut> {
    let made = std::cell::RefCell::new(None);
    super::land_part(
        dest,
        |part| {
            *made.borrow_mut() = Some(build_dir(src, part, stop)?);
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
        }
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
/// made, which is all of `src` unless the host skipped entries.
pub(crate) fn build_dir(
    src: &Path,
    to: &(impl Dest + ?Sized),
    stop: &AtomicBool,
) -> io::Result<Made> {
    let dest = to.path();
    let id = Ident::of(&std::fs::symlink_metadata(src)?);
    let names = read_then_create(src, dest)?;
    to.made();
    let top = std::fs::symlink_metadata(dest).map(|m| (m.dev(), m.ino()))?;
    // A failure removes `dest` only while it is still the folder made here. Folders keep the mode
    // they were made with until the whole tree has landed, so a read-only one never blocks the
    // cleanup.
    let mut folders = Vec::new();
    let mut made = Made::new(id);
    copy_entries(src, names, dest, 0, stop, &mut folders, &mut made)
        .and_then(|()| {
            folders.push((src.to_path_buf(), dest.to_path_buf()));
            (folders.iter()).try_for_each(|(from, to)| {
                let under = to.strip_prefix(dest).unwrap_or(Path::new(""));
                copy_dir_meta(from, to).map_err(|e| in_tree(under, e))
            })
        })
        .map(|()| made)
        .inspect_err(|_| {
            let _ = super::erase::remove_built(dest, Some(top));
        })
}

/// Give the folder `to` the mode, xattrs and times of `from`, once its
/// entries have landed: each one landing moves the folder's mtime.
fn copy_dir_meta(from: &Path, to: &Path) -> io::Result<()> {
    let meta = std::fs::metadata(from)?;
    super::fileio::copy_meta(from, &meta, &std::fs::File::open(to)?, None)
}

/// The entry names of `src` sorted, read ([`open_source`]) before `dest` is created.
fn read_then_create(src: &Path, dest: &Path) -> io::Result<Vec<OsString>> {
    use std::os::fd::AsRawFd;
    let dir = open_source(src, libc::O_RDONLY | libc::O_DIRECTORY)?;
    let listed = std::fs::read_dir(format!("/proc/self/fd/{}", dir.as_raw_fd()))?;
    let mut names = (listed.map(|e| e.map(|e| e.file_name()))).collect::<io::Result<Vec<_>>>()?;
    names.sort();
    std::fs::create_dir(dest)?;
    Ok(names)
}

/// Opens `path` for a copy to read. Below the document portal's root it opens beneath that root
/// and follows no link on the way, the last step included: a sandboxed program lays out what is
/// there ([`crate::dropdata::portal_exported`]).
pub(crate) fn open_source(path: &Path, flags: libc::c_int) -> io::Result<std::os::fd::OwnedFd> {
    use super::at::{c_path, cwd, open_at, open_resolved};
    use std::os::fd::AsFd;
    let root = crate::dropdata::document_root();
    let Ok(rel) = path.strip_prefix(&root) else {
        return open_at(cwd(), &c_path(path)?, flags);
    };
    let held = open_at(cwd(), &c_path(&root)?, libc::O_PATH | libc::O_DIRECTORY)?;
    let resolve = libc::RESOLVE_BENEATH | libc::RESOLVE_NO_SYMLINKS;
    open_resolved(held.as_fd(), &c_path(rel)?, flags, resolve)
}

/// Copy the entries `names` of `src` into `dest`, which sits `depth` folders below the top, each
/// one copied whole entered in `made`. Each folder made is pushed on `folders` after its own
/// entries, for its metadata to follow once all have landed.
fn copy_entries(
    src: &Path,
    names: Vec<OsString>,
    dest: &Path,
    depth: usize,
    stop: &AtomicBool,
    folders: &mut Vec<(std::path::PathBuf, std::path::PathBuf)>,
    made: &mut Made,
) -> io::Result<()> {
    for name in names {
        if stop.load(Ordering::Relaxed) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                tr!("copy-cancelled"),
            ));
        }
        crate::progress::step();
        let to = dest.join(&name);
        #[cfg(test)]
        if let Some(mut hook) = BEFORE_ENTRY.take() {
            hook(&to);
            BEFORE_ENTRY.set(Some(hook));
        }
        let from = src.join(&name);
        loop {
            let e = match copy_entry(from.clone(), to.clone(), depth, stop, folders) {
                Ok(Some(entry)) => {
                    made.entries.insert(name.clone(), entry);
                    break;
                }
                Ok(None) => {
                    made.left.push((name.clone(), Why::Special));
                    break;
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => return Err(e),
                Err(e) => e,
            };
            match crate::progress::entry_failed(&from, e) {
                Err(e) => return Err(in_tree(name.as_ref(), e)),
                Ok(Decision::Retry) => {}
                Ok(Decision::Skip) => {
                    made.left.push((name.clone(), Why::Skipped));
                    break;
                }
                Ok(Decision::Abort | Decision::Pending) => {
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

/// One entry of [`copy_entries`], `from` copied to `to`, and what was made of it: none for a
/// FIFO, socket or device, which is left as it is.
fn copy_entry(
    from: std::path::PathBuf,
    to: std::path::PathBuf,
    depth: usize,
    stop: &AtomicBool,
    folders: &mut Vec<(std::path::PathBuf, std::path::PathBuf)>,
) -> io::Result<Option<Entry>> {
    let clash = |e: io::Error| twin_name(e, &to);
    // `symlink_metadata`, not `is_dir`: the latter follows the link.
    let meta = std::fs::symlink_metadata(&from)?;
    let kind = meta.file_type();
    if kind.is_symlink() {
        std::os::unix::fs::symlink(std::fs::read_link(&from)?, &to).map_err(clash)?;
        Ok(Some(Entry::Leaf(Ident::of(&meta))))
    } else if kind.is_dir() {
        if depth + 1 >= MAX_DEPTH {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                tr!("folder-too-deep", depth = MAX_DEPTH),
            ));
        }
        let names = read_then_create(&from, &to).map_err(clash)?;
        let mut made = Made::new(Ident::of(&meta));
        copy_entries(&from, names, &to, depth + 1, stop, folders, &mut made)?;
        folders.push((from, to));
        Ok(Some(Entry::Folder(made)))
    } else if kind.is_file() {
        Ok(Some(Entry::Leaf(copy_read(&from, &to).map_err(clash)?)))
    } else {
        Ok(None)
    }
}

/// `e`, met at `under` inside a folder being copied, named by that path: "sub/locked: Permission
/// denied". One already named gains `under` in front; the kind stays, the OS error is the `source`.
/// An error that is its own sentence (a cancel, a twin name, a tree too deep) is about the whole
/// copy and passes as it is, as does any at an empty `under` (the folder itself).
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
        Some(_) => return e,
    };
    io::Error::new(kind, named)
}

/// The payload of [`in_tree`]'s error.
#[derive(Debug)]
struct InTree {
    under: std::path::PathBuf,
    error: io::Error,
}

impl std::fmt::Display for InTree {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{}: {}", self.under.display(), self.error)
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
    /// Tests: run with each path a folder copy is about to make inside its tree.
    pub(crate) static BEFORE_ENTRY: std::cell::Cell<Option<EntryHook>> =
        const { std::cell::Cell::new(None) };
}

/// An `AlreadyExists` at `to`, inside a folder the copy made: two names the drive reads as one
/// (`Makefile` and `makefile` on FAT or exFAT). Its own kind, so no caller takes it for a taken
/// destination name and numbers past it.
fn twin_name(e: io::Error, to: &Path) -> io::Error {
    if e.kind() != io::ErrorKind::AlreadyExists {
        return e;
    }
    io::Error::new(
        io::ErrorKind::InvalidFilename,
        format!(
            "{} cannot be copied: its folder already holds a name this drive reads as the same.",
            to.file_name().unwrap_or_default().to_string_lossy()
        ),
    )
}

/// `fs::copy`, except that an existing `to` is an `AlreadyExists` error
/// instead of being overwritten: the name was picked as free a moment
/// ago and nothing else may have taken it since. Keeps `from`'s mode, less its set-ID bits, where the
/// file system keeps modes ([`super::fileio::copy_meta`]), xattrs (the launcher trust marker re-made for the copy) and
/// times. A copy that fails after `to` was
/// created removes it; one whose process dies leaves it, so puts copy into a part
/// ([`super::land_part`]).
///
/// `from` must be a regular file (a link to one is followed, except under the document portal's
/// root: [`open_source`]): anything else is an `InvalidInput` error before `to` is made. The open
/// is non-blocking, so a FIFO is refused instead of waiting for a writer.
pub(crate) fn copy_new(from: &Path, to: &(impl Dest + ?Sized)) -> io::Result<()> {
    copy_read(from, to).map(drop)
}

/// [`copy_new`], returning `from` as it was opened, sized by the bytes written.
pub(crate) fn copy_read(from: &Path, dest: &(impl Dest + ?Sized)) -> io::Result<Ident> {
    let to = dest.path();
    let mut src = std::fs::File::from(open_source(from, libc::O_RDONLY | libc::O_NONBLOCK)?);
    let opened = src.metadata()?;
    if !opened.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Only files and folders can be copied.",
        ));
    }
    let mut dst = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(to)?;
    dest.made();
    // `create_new` made `to`, so it is ours to remove on failure.
    (|| {
        let size = match crate::progress::current() {
            Some(meter) => {
                meter.set_current(from.file_name().unwrap_or_default());
                copy_metered(&mut src, &dst, &meter)?
            }
            None => io::copy(&mut src, &mut dst)?,
        };
        super::fileio::copy_meta(from, &src.metadata()?, &dst, Some(&src))?;
        Ok(Ident {
            size,
            ..Ident::of(&opened)
        })
    })()
    .inspect_err(|_| {
        // gvfs's FUSE folder of a phone sends an open file's data to the device before it
        // unlinks it; emptied first, a cancelled copy goes at once.
        let _ = dst.set_len(0);
        let ours = dst.metadata().map(|m| (m.dev(), m.ino()));
        if ours
            .is_ok_and(|id| std::fs::symlink_metadata(to).is_ok_and(|m| (m.dev(), m.ino()) == id))
        {
            let _ = std::fs::remove_file(to);
        }
    })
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
