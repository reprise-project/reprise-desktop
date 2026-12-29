//! The folder a job puts into. Its real path is read once, at the click, and each item opens that
//! anew through no link: whoever may write in a folder above it can put a link in its place, and
//! then nothing lands where that link leads.

use super::at::{c_name, c_path, cwd, id_now, mkdir_at, open_resolved, proc_path};
use super::resolved;
use crate::undo::{FileId, format::full};
use reprisekit::tr;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{CStr, CString};
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Target {
    /// Where its path led at the click.
    #[serde(with = "full")]
    pub real: PathBuf,
    /// Its path, which names it in messages, records and logs.
    #[serde(with = "full")]
    pub shown: PathBuf,
    /// Of the folders in it that items go into, those that were links at the click.
    links: BTreeMap<String, Target>,
}

/// A [`Target`], open for one item.
#[derive(Debug)]
pub(crate) struct Held {
    fd: OwnedFd,
    pub real: PathBuf,
    pub shown: PathBuf,
}

/// A folder made for an item ([`Target::open_for`]).
pub(crate) struct Made {
    top: Held,
    name: CString,
    pub id: FileId,
}

impl Target {
    pub fn of(dir: &Path) -> Target {
        Target::led(dir.to_path_buf(), resolved(dir))
    }

    /// `shown`, which led to `real` at a click in another process.
    pub fn led(shown: PathBuf, real: PathBuf) -> Target {
        Target { real, shown, links: BTreeMap::new() }
    }

    /// Items go into its folders `names` too.
    pub fn with(mut self, names: &BTreeSet<&str>) -> Target {
        for &name in names {
            crate::progress::step();
            let at = self.shown.join(name);
            if std::fs::symlink_metadata(&at).is_ok_and(|m| m.is_symlink()) {
                self.links.insert(name.into(), Target::of(&at));
            }
        }
        self
    }

    /// The folder of `path`, for its Undo, in the one of `places` that holds it; None in no such one.
    pub(crate) fn reach(places: &[Target], path: &Path) -> io::Result<Option<Held>> {
        let dir = path.parent().unwrap_or(path);
        let below = |t: &Target| {
            let rel = dir.strip_prefix(&t.shown).or_else(|_| dir.strip_prefix(&t.real));
            rel.ok().map(Path::to_path_buf)
        };
        let near = (places.iter().flat_map(|t| std::iter::once(t).chain(t.links.values())))
            .filter_map(|t| Some((t, below(t)?)))
            .min_by_key(|(_, rel)| rel.components().count());
        let open = |(t, rel): (&Target, PathBuf)| {
            let top = t.opened()?;
            let fd = top.folder(&rel)?;
            Ok(Held { fd, real: top.real.join(&rel), shown: dir.to_path_buf() })
        };
        let name = crate::bincap::label(path);
        near.map(open).transpose().map_err(|e| told(e, tr!("undo-link-changed", name = name)))
    }

    /// Fails once its path leads elsewhere, so that nothing lands where nobody looks for it.
    pub(crate) fn open(&self) -> io::Result<Held> {
        self.opened().map_err(changed)
    }

    /// `ELOOP` once its path leads elsewhere.
    fn opened(&self) -> io::Result<Held> {
        let led = std::fs::canonicalize(&self.shown).or_else(|e| {
            // Where a link took the place of a folder above it, the rest of the path may be missing.
            let missing = e.kind() == io::ErrorKind::NotFound;
            let mut above = self.shown.ancestors();
            let above = above.find(|a| missing && a.symlink_metadata().is_ok());
            let led = above.and_then(|a| a.canonicalize().ok());
            led.filter(|led| !self.real.starts_with(led)).ok_or(e)
        })?;
        if led != self.real {
            return Err(io::Error::from_raw_os_error(libc::ELOOP));
        }
        #[cfg(test)]
        crate::testfs::dead::at("looked", &self.shown);
        let fd = open_unlinked(cwd(), &c_path(&self.real)?)?;
        #[cfg(test)]
        crate::testfs::dead::at("opened", &self.shown);
        Ok(Held { fd, real: self.real.clone(), shown: self.shown.clone() })
    }

    /// The file that `make` makes in the folder, given a path to that; the path back is the shown
    /// one.
    pub fn make<E: From<io::Error>>(
        &self,
        make: impl FnOnce(&Path) -> Result<PathBuf, E>,
    ) -> Result<PathBuf, E> {
        let dir = self.open()?;
        let made = make(&dir.path())?;
        Ok(self.shown.join(made.file_name().unwrap_or_default()))
    }

    /// [`Target::open`], or its folder `sub`, which is made when it is missing.
    pub(crate) fn open_for(&self, sub: Option<&str>) -> io::Result<(Held, Option<Made>)> {
        let Some(sub) = sub else {
            return Ok((self.open()?, None));
        };
        if let Some(link) = self.links.get(sub) {
            return Ok((link.open()?, None));
        }
        let (top, name) = (self.open()?, c_name(sub.as_ref())?);
        super::parts::builds_in(&top.path());
        let made = match mkdir_at(top.as_fd(), &name, 0o777) {
            Ok(()) => true,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => false,
            Err(e) => return Err(e),
        };
        let fd = open_unlinked(top.as_fd(), &name).map_err(changed)?;
        let held = Held { fd, real: top.real.join(sub), shown: top.shown.join(sub) };
        let made = match made {
            true => Some(Made { id: id_now(top.as_fd(), &name)?, top, name }),
            false => None,
        };
        Ok((held, made))
    }
}

impl Held {
    /// The folder `real`, known as `shown`, opened through no link, with what is missing of it made.
    pub(crate) fn made(real: PathBuf, shown: PathBuf) -> io::Result<Held> {
        use crate::bindir::{no_folder, open_steps};
        #[cfg(test)]
        crate::testfs::dead::at("looked", &shown);
        let there = real.ancestors().find(|a| a.symlink_metadata().is_ok()).unwrap_or(&real);
        let top = open_unlinked(cwd(), &c_path(there)?).map_err(|e| match e.raw_os_error() {
            Some(libc::ELOOP | libc::ENOTDIR) => no_folder(),
            _ => e,
        })?;
        let missing = real.strip_prefix(there).unwrap_or(Path::new(""));
        let fd = open_steps(&c_path(&proc_path(top.as_fd()))?, missing, Some(&mut Vec::new()))?;
        Ok(Held { fd, real, shown })
    }

    /// What its Undo opens again.
    pub(crate) fn target(&self) -> Target {
        let (real, shown) = (self.real.clone(), self.shown.clone());
        Target { real, shown, links: BTreeMap::new() }
    }

    /// A path that names it wherever its own leads by now.
    pub(crate) fn path(&self) -> PathBuf {
        proc_path(self.as_fd())
    }

    /// Opens the folder `rel` in it, through no link (`ELOOP`).
    pub(crate) fn folder(&self, rel: &Path) -> io::Result<OwnedFd> {
        open_unlinked(self.as_fd(), &c_path(&Path::new(".").join(rel))?)
    }
}

impl AsFd for Held {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.fd.as_fd()
    }
}

impl Made {
    /// Takes it away for an item that did not land; one that holds anything stays.
    pub(crate) fn unmake(self) {
        let at = super::at::path_in(self.top.as_fd(), &self.name);
        if crate::undo::file_id(&at) == Some(self.id)
            && let Err(e) = std::fs::remove_dir(&at)
        {
            log::info!("reprisefs: {} stays: {e}", at.display());
        }
    }
}

fn changed(e: io::Error) -> io::Error {
    told(e, tr!("put-link-changed"))
}

/// `e`, in the words `link` where a link is in the way.
fn told(e: io::Error, link: String) -> io::Error {
    match e.raw_os_error() {
        Some(libc::ELOOP) => io::Error::other(link),
        _ => e,
    }
}

/// The folder `path` from `dir`, refusing a link anywhere on it with `ELOOP`.
fn open_unlinked(dir: BorrowedFd, path: &CStr) -> io::Result<OwnedFd> {
    let flags = libc::O_PATH | libc::O_DIRECTORY;
    open_resolved(dir, path, flags, libc::RESOLVE_NO_SYMLINKS)
}
