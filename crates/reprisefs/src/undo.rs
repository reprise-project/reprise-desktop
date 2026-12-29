//! The undo behind the Edit > Undo row: reversing the last move, rename, trash or creation. The
//! host takes the top entry ([`SharedUndo::take`]) and reverses its steps on a removal job
//! ([`crate::removal::Removal::Undo`]).
//!
//! Redo runs the same way off a second list. Reversing a step records the step that reverses it
//! again ([`Reversed::inverses`]): an Undo's go on top of the Redo list as one entry, a Redo's go
//! back on top of the history. A new action drops the Redo list, as does an Undo that leaves
//! nothing to redo (an item erased, a folder removed, a zip rewritten).

use crate::netshare::shown_path;
use crate::progress::Cause;
use reprisekit::controls::msgbox::Message;
use reprisekit::tr;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::io;
use std::ops::Bound::{Included, Unbounded};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::bindir::fchmod;
use crate::ops::at::{Is, c_path, cwd, led_to, open_dir, stat_fd};
use crate::ops::{Held, Target, on_a_line, unfit::renumbers};
use crate::trash::{self, Trashed};
use crate::zipwrite::ZipUndo;

pub(crate) mod format;
mod store;
pub use store::{Filled, Heads, Hold, Running, SharedUndo, Turning};
pub(crate) use store::{LARGEST_ENTRY, moded_bytes};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Undoable {
    /// A move into another folder.
    Move {
        #[serde(with = "format::full")]
        from: PathBuf,
        #[serde(with = "format::full")]
        to: PathBuf,
        /// The `.hidden` of `from`'s folder named the item until the move: undoing it lists it again.
        listed: bool,
        id: Option<ItemId>,
        /// The folder a move to another drive left at `from` with what stayed
        /// ([`crate::ops::Stayed::Part`]): undoing it puts the entries at `to` back into it.
        left: Option<FileId>,
        /// What a link at `to` said at `from`, when the move gave it a new text: undoing it gives
        /// the old one back.
        #[serde(with = "format::link")]
        link: Option<PathBuf>,
    },
    /// A rename, with the [`item_id`] of the item at `to` after it: undoing it refuses a different
    /// item that took the name since.
    Rename {
        #[serde(with = "format::full")]
        from: PathBuf,
        #[serde(with = "format::full")]
        to: PathBuf,
        id: Option<ItemId>,
    },
    /// A delete, with the [`item_id`] in the bin, as an undo killed since may have put it back
    /// ([`Step::reverse`]), and the mode that a folder had before [`unshut`].
    Trash(Trashed, Option<ItemId>, Option<u32>),
    /// The file that held the name `at` (as shown) until another took it, now in the bin. Undoing it
    /// puts it back, once its entry took the other away; until then its entry holds on to it
    /// ([`Undoable::retain_trash`]), so an item the bin lost leaves the other file there
    /// ([`Step::reverse`]).
    Binned {
        old: Trashed,
        #[serde(with = "format::full")]
        at: PathBuf,
        id: Option<ItemId>,
        /// It had come out of the bin to `at` ([`Undoable::Unbinned`]), which `old` need not name.
        restored: bool,
    },
    /// What a Restore or a paste took out of the bin, listed there as `was`, as it landed `at`.
    /// Undoing it trashes it as `was` lists it, and refuses one as [`Undoable::Landed`] does.
    Unbinned {
        was: Trashed,
        #[serde(with = "format::full")]
        at: PathBuf,
        landed: Option<Landed>,
    },
    /// The bin folder a Restore merged, with its mode. The whole Undo waits while another item has
    /// its name there, so that nothing goes into that one.
    FromBin(Trashed, u32),
    /// As it landed ([`landed`]), and what brought it there. Undoing it trashes it, and refuses one
    /// changed since or one whose landing could not be read (`None`).
    Landed(#[serde(with = "format::full")] PathBuf, Option<Landed>, Label),
    /// A New Folder or New Text Document. Undoing it trashes a file, removes a folder only while it
    /// is empty, and refuses a different item that took the path since.
    New(#[serde(with = "format::full")] PathBuf, Option<ItemId>),
    /// A folder a move made for what it put there, with its [`file_id`] then. Undoing it removes
    /// it when it is empty by then, and leaves it otherwise.
    Folder(#[serde(with = "format::full")] PathBuf, FileId),
    /// A folder a merge moved everything out of and removed, with its mode then. Undoing it makes it
    /// again for what the steps after it put back there, and leaves nothing to redo.
    Emptied(#[serde(with = "format::full")] PathBuf, u32),
    /// A paste, New, Delete or Rename in the zip `zip`, which `rewrote` it. Undoing it rewrites
    /// the zip again ([`crate::zipwrite::ZipUndo`]), and refuses when anything it would take back
    /// changed since.
    InZip {
        #[serde(with = "format::full")]
        zip: PathBuf,
        rewrote: Rewrote,
        wrote: crate::zipwrite::ZipUndo,
    },
    /// A picture turned a quarter in its file, clockwise when `cw`. Undoing it turns it the other
    /// way, and refuses a file changed since.
    Turned {
        #[serde(with = "format::full")]
        path: PathBuf,
        cw: bool,
        /// The picture's drive.
        dev: u64,
        /// The fingerprint of the bytes in the file after it ([`crate::turn`]).
        left: u64,
        dates: Dates,
    },
    /// The modes Properties gave the item at `path`, or it and what is inside. Undoing it gives
    /// each its mode back, and names those changed since.
    Allowed {
        #[serde(with = "format::full")]
        path: PathBuf,
        #[serde(with = "format::shared")]
        items: Arc<[crate::rights::Moded]>,
    },
    Batch(About, Vec<Undoable>),
}

/// What the steps of a [`Undoable::Batch`] do not tell.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct About {
    /// What the user did.
    pub label: Option<Label>,
    /// The folders it put into or took from, each as it was at the click. A step in one of them
    /// goes through no link.
    pub places: Vec<Target>,
}

impl From<Label> for About {
    fn from(label: Label) -> About {
        About { label: Some(label), places: Vec::new() }
    }
}

impl About {
    /// `steps` as one entry; none for no step, the step itself when there is nothing to add.
    pub fn entry(self, mut steps: Vec<Undoable>) -> Option<Undoable> {
        match steps.len() {
            0 => None,
            1 if self.label.is_none() && self.places.is_empty() => steps.pop(),
            _ => Some(Undoable::Batch(self, steps)),
        }
    }
}

reprisexdg::names! {
    /// What an entry reverses, which its Undo and Redo rows name: hosts word each with a message of
    /// their own, picked by [`Label::name`].
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Label {
        Move = "move",
        Rename = "rename",
        Delete = "delete",
        Copy = "copy",
        Extract = "extract",
        Compress = "compress",
        New = "new",
        Restore = "restore",
        Rotate = "rotate",
        Rights = "rights",
        Shortcut = "shortcut",
        Sort = "sort",
    }
}

impl Label {
    /// Whether an entry carries it, as its steps do not tell it ([`Undoable::Batch`]).
    fn is_named(self) -> bool {
        matches!(self, Label::Shortcut | Label::Sort | Label::Restore)
    }
}

impl Undoable {
    /// The undo of `src`, moved or copied, landed at `dest`; `link` is what a moved link said before.
    pub fn landed(
        (src, moved): (&Path, bool),
        dest: PathBuf,
        unlisted: bool,
        id: Option<ItemId>,
        copied: Option<Landed>,
        stayed: crate::ops::Stayed,
        link: Option<PathBuf>,
    ) -> Undoable {
        use crate::ops::Stayed;
        match (moved, stayed) {
            (true, Stayed::Nothing | Stayed::Part(_)) => Undoable::Move {
                from: src.to_path_buf(),
                to: dest,
                listed: unlisted,
                id,
                left: match stayed {
                    Stayed::Part(id) => Some(id),
                    _ => None,
                },
                link,
            },
            _ => Undoable::Landed(dest, copied, Label::Copy),
        }
    }

    /// The undo of a delete that sent the item to the bin as `t` a moment ago.
    pub fn trashed(t: Trashed) -> Undoable {
        let id = item_id(&t.files);
        Undoable::Trash(t, id, None)
    }

    /// The undo of what took the name `at` from the file that is in the bin as `old`.
    pub fn displaced(old: Trashed, at: PathBuf) -> Undoable {
        let id = item_id(&old.files);
        Undoable::Binned { old, at, id, restored: false }
    }

    /// The undo of what took the item `at`, which had come out of the bin, back there as `t`.
    fn rebinned(t: Trashed, at: &Path) -> Undoable {
        let id = item_id(&t.files);
        Undoable::Binned { old: t, at: at.to_path_buf(), id, restored: true }
    }

    /// The undo of reversing this one, which put an item back from the bin, read as `now`.
    fn restored(&self, now: &Path) -> Undoable {
        let at = self.path().to_path_buf();
        let landed = landed(now);
        match self {
            Undoable::Binned { old, restored: true, .. } => {
                Undoable::Unbinned { was: old.clone(), at, landed }
            }
            _ => Undoable::Landed(at, landed, Label::Copy),
        }
    }

    fn label(&self) -> Option<Label> {
        Some(match self {
            Undoable::Move { .. } | Undoable::Folder(..) | Undoable::Emptied(..) => Label::Move,
            Undoable::Landed(_, _, label)
            | Undoable::Batch(About { label: Some(label), .. }, _) => *label,
            Undoable::Rename { .. } => Label::Rename,
            Undoable::Trash(..) | Undoable::Binned { .. } => Label::Delete,
            Undoable::InZip { wrote, .. } => match wrote {
                ZipUndo::Added { made: true, .. } => Label::New,
                ZipUndo::Added { made: false, .. } => Label::Copy,
                ZipUndo::Deleted(_) => Label::Delete,
                ZipUndo::Renamed { .. } => Label::Rename,
            },
            Undoable::New(..) => Label::New,
            Undoable::FromBin(..) | Undoable::Unbinned { .. } => Label::Restore,
            Undoable::Turned { .. } => Label::Rotate,
            Undoable::Allowed { .. } => Label::Rights,
            Undoable::Batch(_, items) => return items.last()?.label(),
        })
    }

    /// The paths reversing it puts an item back at: a move's or rename's source, a deleted item's
    /// place.
    pub fn restores(&self) -> Vec<&Path> {
        match self {
            Undoable::Move { from, .. } | Undoable::Rename { from, .. } => vec![from],
            Undoable::Binned { at, restored: true, .. } => vec![at],
            Undoable::Trash(t, ..) | Undoable::Binned { old: t, .. } => vec![&t.original],
            Undoable::Landed(..)
            | Undoable::Unbinned { .. }
            | Undoable::New(..)
            | Undoable::Folder(..)
            | Undoable::Emptied(..)
            | Undoable::FromBin(..)
            | Undoable::Turned { .. }
            | Undoable::Allowed { .. }
            | Undoable::InZip { .. } => Vec::new(),
            Undoable::Batch(_, items) => items.iter().flat_map(Undoable::restores).collect(),
        }
    }

    /// The paths reversing it leaves with no item, a zip's entries below the zip's own path; none for
    /// a rename, whose item goes on under its old name.
    pub fn vacates(&self) -> Vec<PathBuf> {
        match self {
            Undoable::Move { to: p, .. }
            | Undoable::Landed(p, ..)
            | Undoable::Unbinned { at: p, .. }
            | Undoable::New(p, _)
            | Undoable::Folder(p, _) => vec![p.clone()],
            Undoable::Trash(t, ..) | Undoable::Binned { old: t, .. } => vec![t.files.clone()],
            Undoable::InZip {
                zip, wrote: crate::zipwrite::ZipUndo::Added { added, .. }, ..
            } => added.roots.iter().map(|root| zip.join(root)).collect(),
            Undoable::Rename { .. }
            | Undoable::Emptied(..)
            | Undoable::FromBin(..)
            | Undoable::Turned { .. }
            | Undoable::Allowed { .. }
            | Undoable::InZip { .. } => Vec::new(),
            Undoable::Batch(_, items) => items.iter().flat_map(Undoable::vacates).collect(),
        }
    }

    /// What is still there of what Undo sends to the Recycle Bin, not what it only moves back. One
    /// whose drive has another number since is left out: Undo refuses it ([`same_item`]).
    pub fn landed_copies(&self) -> Vec<&Path> {
        fn copies<'a>(u: &'a Undoable, out: &mut Vec<&'a Path>) {
            match u {
                Undoable::Landed(p, l, Label::Copy | Label::Extract | Label::Compress) => {
                    use std::os::unix::fs::MetadataExt;
                    let there = |m: std::fs::Metadata| l.is_none_or(|l| l.id.0 == m.dev());
                    out.extend(p.symlink_metadata().is_ok_and(there).then_some(p.as_path()))
                }
                Undoable::Batch(_, items) => items.iter().for_each(|i| copies(i, out)),
                _ => {}
            }
        }
        let mut out = Vec::new();
        if matches!(
            self.label(),
            Some(Label::Copy | Label::Extract | Label::Compress | Label::Shortcut)
        ) {
            copies(self, &mut out);
        }
        out
    }

    /// Whether reversing it acts on one of `erased`, on an item in it or on a folder around it. Not
    /// for a path inside a moved or renamed folder, which moves back with or without it.
    fn touches(&self, erased: &Erased) -> bool {
        let near = |p: &Path| erased.holds(p) || erased.lies_in(p);
        match self {
            Undoable::Move { from, to, .. } | Undoable::Rename { from, to, .. } => {
                near(from) || erased.holds(to)
            }
            Undoable::Folder(p, _)
            | Undoable::Emptied(p, _)
            | Undoable::FromBin(Trashed { files: p, .. }, _) => erased.holds(p),
            Undoable::Trash(t, ..) => near(&t.original),
            Undoable::Binned { old, at, .. } => near(&old.original) || near(at),
            Undoable::Landed(p, ..) | Undoable::New(p, _) | Undoable::Unbinned { at: p, .. } => {
                near(p)
            }
            Undoable::InZip { zip: p, .. }
            | Undoable::Turned { path: p, .. }
            | Undoable::Allowed { path: p, .. } => near(p),
            Undoable::Batch(_, items) => items.iter().any(|i| i.touches(erased)),
        }
    }

    /// Rewrites `erased` as it was before this ran: a path inside a moved or renamed item takes
    /// the item's old place.
    fn follow_back(&self, erased: &mut Erased) {
        match self {
            Undoable::Move { from, to, .. } | Undoable::Rename { from, to, .. } => {
                let inside: Vec<PathBuf> = erased.from(to).filter(|p| *p != to).cloned().collect();
                inside.iter().for_each(|p| _ = erased.0.remove(p));
                let rest = |p: &PathBuf| p.strip_prefix(to).ok().map(|rest| from.join(rest));
                erased.0.extend(inside.iter().filter_map(rest));
            }
            Undoable::Batch(_, items) => items.iter().rev().for_each(|i| i.follow_back(erased)),
            _ => {}
        }
    }

    /// Add to `out` the folders reversing this adds an entry to or takes one from, each once.
    pub(crate) fn dirs(&self, out: &mut Vec<PathBuf>) {
        let paths: Vec<&Path> = match self {
            Undoable::Move { from, to, .. } | Undoable::Rename { from, to, .. } => vec![from, to],
            Undoable::Binned { at, restored: true, .. } => vec![at],
            Undoable::Trash(t, ..) | Undoable::Binned { old: t, .. } => vec![&t.original],
            Undoable::Landed(p, ..)
            | Undoable::Unbinned { at: p, .. }
            | Undoable::Folder(p, _)
            | Undoable::Emptied(p, _)
            | Undoable::FromBin(Trashed { files: p, .. }, _)
            | Undoable::New(p, _) => vec![p],
            Undoable::InZip { zip: p, .. }
            | Undoable::Turned { path: p, .. }
            | Undoable::Allowed { path: p, .. } => vec![p],
            Undoable::Batch(_, items) => {
                items.iter().for_each(|i| i.dirs(out));
                return;
            }
        };
        for dir in paths.into_iter().filter_map(Path::parent) {
            if !out.iter().any(|d| d == dir) {
                out.push(dir.to_path_buf());
            }
        }
    }

    /// Whether this entry survives dropping the bin items `gone` picks: a batch keeps the members
    /// that survive and survives while any is left; every other kind survives. A replaced file
    /// whose name another member took stays, for that member to see that it is gone.
    fn retain_trash(&mut self, gone: &impl Fn(&Trashed) -> bool) -> bool {
        match self {
            Undoable::Trash(t, ..) | Undoable::Binned { old: t, .. } => !gone(t),
            Undoable::Batch(_, items) => {
                let lost = |u: &Undoable| matches!(u, Undoable::Binned { old, .. } if gone(old));
                let taken: HashSet<PathBuf> = match items.iter().any(lost) {
                    true => items.iter().filter_map(Undoable::takes).cloned().collect(),
                    false => HashSet::new(),
                };
                items.retain_mut(|i| match i {
                    Undoable::Binned { at, .. } if taken.contains(at) => true,
                    i => i.retain_trash(gone),
                });
                !items.is_empty()
            }
            _ => true,
        }
    }

    /// The file that it replaced, in the bin.
    pub(crate) fn replaced(&self) -> Option<&Trashed> {
        match self {
            Undoable::Binned { old, .. } => Some(old),
            _ => None,
        }
    }

    /// The path reversing it takes a file from.
    pub(crate) fn takes(&self) -> Option<&PathBuf> {
        match self {
            Undoable::Move { to, .. }
            | Undoable::Landed(to, ..)
            | Undoable::Unbinned { at: to, .. } => Some(to),
            _ => None,
        }
    }

    /// The path reversing it puts a file at, for one [`Undoable::takes`] freed.
    fn fills(&self) -> Option<&PathBuf> {
        match self {
            Undoable::Binned { at, .. } | Undoable::Move { from: at, .. } => Some(at),
            _ => None,
        }
    }

    /// Whether what reversing it puts back is still there: checked before the file at that name goes.
    fn ready(&self, bins: Option<&trash::Bins>, places: &[Target]) -> io::Result<()> {
        match self {
            Undoable::Binned { old, .. } => match still_binned(old) {
                Err(e) if settled(&e) && e.kind() == io::ErrorKind::NotFound => {
                    let gone = io::Error::new(e.kind(), tr!("undo-restore-held-gone"));
                    Err(lost_if(gone, true))
                }
                there => there.map(drop),
            },
            Undoable::Move { to, id, .. } => {
                let held = reach_item((bins, places), to, id.map(|id| id.file))?;
                same_item(&item_at(&held, to), *id).map(drop)
            }
            _ => Ok(()),
        }
    }

    /// The bin items reversing it puts back.
    fn binned<'a>(&'a self, out: &mut HashSet<&'a Path>) {
        match self {
            Undoable::Trash(t, ..) | Undoable::Binned { old: t, .. } | Undoable::FromBin(t, _) => {
                out.insert(&t.files);
            }
            Undoable::Batch(_, items) => items.iter().for_each(|i| i.binned(out)),
            _ => {}
        }
    }

    /// Makes no room in a bin. An item that its bin refuses ([`NoBin`]) fails it unless `erase`,
    /// which removes a copy for good with everything in it, and a new item only when it is a file.
    pub(crate) fn reverse(
        &self,
        bins: Option<&trash::Bins>,
        places: &[Target],
        erase: bool,
        since: Since,
        out: &mut Reversed,
    ) -> io::Result<()> {
        type Remove = fn(&Path) -> io::Result<()>;
        let reach = |path: &Path| reach((bins, places), path);
        let taken = |path: &Path, id: Option<FileId>| reach_item((bins, places), path, id);
        let from = out.inverses.len();
        let mut trash_in = |path: &Path, at: &Path, was: Option<&Trashed>, remove: Remove| {
            // A job given up on during the check before has put its entry back to try again.
            if crate::progress::current().is_some_and(|m| m.cancelled()) {
                return Err(io::ErrorKind::Interrupted.into());
            }
            let bins = bins.ok_or_else(trash::no_trash)?;
            match bins.trash_listed((path, at), None, was) {
                Ok(t) => {
                    out.inverses.push(match was {
                        Some(_) => Undoable::rebinned(t, path),
                        None => Undoable::trashed(t),
                    });
                    Ok(())
                }
                Err(e) if NoBin::refuses(&e) && erase => {
                    out.lost = true;
                    remove(at)
                }
                Err(e) if NoBin::refuses(&e) => {
                    Err(io::Error::new(e.kind(), NoBin { path: path.to_path_buf(), reason: e }))
                }
                Err(e) => Err(e),
            }
        };
        match self {
            Undoable::Move { from, to, listed, id, left, link } => {
                let held = taken(to, id.map(|id| id.file))?;
                let there = &item_at(&held, to);
                let meta = same_item(there, *id)?;
                let never = std::sync::atomic::AtomicBool::new(false);
                let meter = crate::progress::current();
                let stop = meter.as_deref().map_or(&never, |m| &m.cancel);
                let name = Path::new(to.file_name().unwrap_or_default());
                let named = |e| crate::ops::in_tree(name, e);
                let into = reach(from).map_err(named)?;
                let back = &item_at(&into, from);
                if let Some(left) = left
                    && std::fs::symlink_metadata(back).is_ok()
                {
                    same_item(back, Some((*left).into()))?;
                    let stayed = crate::ops::merge_back(there, back, stop).map_err(named)?;
                    // The folder at `from` now holds more than the move took, so there is
                    // nothing to redo.
                    out.lost = true;
                    if !stayed.is_empty() {
                        out.unmerged.push(unmerged_text(from, to, &stayed));
                    }
                    return Ok(());
                }
                let unlisted = crate::hidden::is_listed(there) && to.parent() != from.parent();
                let said = (link.is_some()).then(|| std::fs::read_link(there)).transpose()?;
                let entry = bins.and_then(|b| b.entry_above(from).or(b.entry_above(to)));
                let stayed = match (link, entry) {
                    (Some(says), _) => crate::trash::move_link_until(there, back, says, stop),
                    (None, Some(files)) => {
                        let at = (there.as_path(), (meta.dev(), meta.ino()));
                        trash::move_by_entry(at, (back, files), stop)
                    }
                    (None, None) => crate::trash::move_whole_until(there, back, stop),
                }
                .map_err(|e| match e.kind() {
                    io::ErrorKind::AlreadyExists => trash::taken_error(from),
                    _ => named(e),
                })?;
                if !stayed.is_empty() {
                    // The move back crossed drives and left part at `to`: nothing to redo.
                    out.lost = true;
                    out.unmerged.push(stayed.text(&name.to_string_lossy(), true));
                    return Ok(());
                }
                // A Restore changed no list, and one that it merged goes back whole.
                if entry.is_none()
                    && let Err(e) = crate::hidden::carry(there, back)
                {
                    log::warn!(
                        "reprisefs: moved {} back, but not its .hidden line: {e}",
                        to.display()
                    );
                }
                if *listed && let Err(e) = crate::hidden::list(back) {
                    log::warn!(
                        "reprisefs: moved {} back, but could not hide it: {e}",
                        from.display()
                    );
                }
                out.inverses.push(Undoable::Move {
                    from: to.clone(),
                    to: from.clone(),
                    listed: unlisted,
                    id: item_id(back),
                    left: None,
                    link: said,
                });
                Ok(())
            }
            Undoable::Turned { path, cw, dev, left, dates } => {
                // Only whether it is there: `turn_back` knows the picture by its bytes.
                there(path, Some(*dev), |_| Is::Another)?;
                let (undo, replaced) = crate::turn::turn_back(path, *cw, *left, *dates)?;
                out.replaced.push(replaced);
                out.inverses.push(undo);
                Ok(())
            }
            Undoable::Allowed { path, items } => {
                let (back, changed) = crate::rights::take_back(path, items)?;
                out.unmerged.extend(changed);
                out.inverses.push(Undoable::Allowed { path: path.clone(), items: back.into() });
                Ok(())
            }
            Undoable::Rename { from, to, id } => {
                same_item(to, *id)?;
                crate::hidden::rename(to, from)?;
                out.inverses.push(Undoable::Rename {
                    from: to.clone(),
                    to: from.clone(),
                    id: item_id(from),
                });
                Ok(())
            }
            Undoable::Trash(t, ..) | Undoable::Binned { old: t, .. } => {
                let mut now = still_binned(t)?;
                let held = reach(self.path())?;
                if let Undoable::Binned { at, restored: true, .. } = self {
                    // A drive's bin puts an item back through no link.
                    now.original = trash::real(at)?;
                }
                // Only the bin's own entry missing is final: a folder gone at the original path
                // may be a drive that is not mounted.
                let to = item_at(&held, &now.original);
                let stayed = trash::restore_to(&now, &to).map_err(|e| match still_binned(t) {
                    Err(gone) if settled(&gone) => gone,
                    _ => e,
                })?;
                if !stayed.is_empty() {
                    // The rest stays listed in the bin: a Redo would bin the restored part beside it.
                    out.unmerged.push(stayed.text(&now.name, true));
                    out.lost = true;
                    return Ok(());
                }
                let there = item_at(&held, self.path());
                if let Undoable::Trash(.., Some(mode)) = self
                    && let Err(e) = open_dir(cwd(), &c_path(&there)?, false)
                        .and_then(|folder| fchmod(folder.as_fd(), *mode))
                {
                    log::warn!("reprisefs: {} came back writable: {e}", self.path().display());
                }
                // Under the name shown, by which its entry's other steps know it.
                out.inverses.push(self.restored(&there));
                Ok(())
            }
            Undoable::FromBin(t, mode) => trash::list_again(t, *mode),
            Undoable::Landed(path, landed, label) => {
                let since = match (since, label) {
                    (Since::Copied, Label::Extract) => Since::Extracted,
                    (Since::Copied, Label::Compress) => Since::Compressed,
                    (Since::Copied, Label::Restore) => Since::BinRestored,
                    _ => since,
                };
                let held = taken(path, landed.map(|l| l.id))?;
                let there = item_at(&held, path);
                unchanged(&there, landed.as_ref(), since)?;
                let shut = landed.and_then(|l| unshut(&there, l.id));
                let done = trash_in(path, &there, None, crate::ops::erase);
                if let Some((folder, mode)) = shut {
                    match out.inverses.get_mut(from) {
                        Some(Undoable::Trash(.., was)) => *was = Some(mode),
                        _ => _ = fchmod(folder.as_fd(), mode),
                    }
                }
                done
            }
            Undoable::Unbinned { was, at, landed } => {
                let since = match since {
                    Since::Copied => Since::BinRestored,
                    _ => since,
                };
                let held = taken(at, landed.map(|l| l.id))?;
                let there = item_at(&held, at);
                unchanged(&there, landed.as_ref(), since)?;
                trash_in(at, &there, Some(was), crate::ops::erase)
            }
            // A folder goes only while empty and a file goes to the trash,
            // so nothing the user put there since is lost.
            Undoable::New(path, id) => {
                let meta = same_item_as(path, *id, Is::Known)?;
                if meta.is_dir() {
                    if std::fs::read_dir(path)?.next().is_some() {
                        return Err(io::Error::new(
                            io::ErrorKind::DirectoryNotEmpty,
                            tr!("undo-folder-not-empty"),
                        ));
                    }
                    out.lost = true;
                    crate::ops::remove_dir(path)
                } else {
                    // Not `ops::erase`: a folder swapped in since the check must not be emptied.
                    trash_in(path, path, None, |p| std::fs::remove_file(p))
                }
            }
            Undoable::Folder(path, id) => {
                let Ok(held) = reach(path) else {
                    return Ok(());
                };
                let there = item_at(&held, path);
                if same_item(&there, Some((*id).into())).is_err() {
                    return Ok(());
                }
                match crate::ops::remove_dir(&there) {
                    Ok(()) => out.lost = true,
                    Err(e) => log::info!("reprisefs: {} stays: {e}", path.display()),
                }
                Ok(())
            }
            Undoable::Emptied(path, mode) => {
                use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
                let held = reach(path)?;
                let again = &item_at(&held, path);
                match bins.and_then(|bins| bins.entry_above(path)) {
                    Some(files) => trash::folder_again(path, files, mode & 0o7777)?,
                    None => match std::fs::DirBuilder::new().mode(0o700).create(again) {
                        Ok(()) => {
                            let mode = std::fs::Permissions::from_mode(mode & 0o7777);
                            std::fs::set_permissions(again, mode)?;
                        }
                        // What was in it goes back into the folder there now, over nothing.
                        Err(e)
                            if e.kind() == io::ErrorKind::AlreadyExists
                                && (std::fs::symlink_metadata(again)).is_ok_and(|m| m.is_dir()) => {
                        }
                        Err(e) => return Err(e),
                    },
                }
                crate::ops::sync_renamed(again, again)
            }
            Undoable::InZip { zip, wrote, .. } => {
                let m = crate::progress::current().unwrap_or_default();
                let rewrote = match wrote {
                    ZipUndo::Added { added, .. } => crate::zipwrite::take_out(zip, added, &m)
                        .map_err(|e| unwritten(&e, e.why())),
                    ZipUndo::Deleted(kept) => crate::zipwrite::put_back(zip, kept, &m)
                        .map_err(|e| not_back(zip, kept, &e)),
                    ZipUndo::Renamed { from, now } => {
                        crate::zipwrite::rename_back(zip, from, now, &m)
                            .map_err(|e| unwritten(&e, e.why()))
                    }
                }?;
                out.rewrote.push((zip.clone(), rewrote));
                out.lost = true;
                Ok(())
            }
            Undoable::Batch(_, items) => {
                items.iter().rev().try_for_each(|i| i.reverse(bins, places, erase, since, out))
            }
        }
    }

    /// The item it names; none for several steps.
    pub fn path(&self) -> &Path {
        match self {
            Undoable::Move { to, .. } | Undoable::Rename { to, .. } => to,
            Undoable::Trash(t, ..) | Undoable::FromBin(t, _) => &t.original,
            Undoable::Binned { at, .. } => at,
            Undoable::Landed(p, ..)
            | Undoable::Unbinned { at: p, .. }
            | Undoable::New(p, _)
            | Undoable::Folder(p, _)
            | Undoable::Emptied(p, _)
            | Undoable::InZip { zip: p, .. }
            | Undoable::Turned { path: p, .. }
            | Undoable::Allowed { path: p, .. } => p,
            Undoable::Batch(..) => Path::new(""),
        }
    }

    /// Notes its failure `e` in `out` ([`Reversed::passed`]) when the others of `several` steps can
    /// go on, else returns it. `was` is [`Step::carried`].
    fn pass_over(
        &self,
        was: Option<&Path>,
        e: io::Error,
        several: bool,
        since: Since,
        out: &mut Reversed,
    ) -> io::Result<()> {
        if !several || self.stops(&e) {
            return Err(e);
        }
        // The file waits in the bin, where Restore reaches it: no later Undo has to.
        let binned = matches!(self, Undoable::Trash(..) | Undoable::Binned { .. })
            && e.kind() == io::ErrorKind::AlreadyExists;
        let path = was.unwrap_or(self.path());
        let folder = crate::launcher::folder_name(path);
        let shown = Path::new(&folder).join(path.file_name().unwrap_or_default());
        let shown = shown.to_string_lossy();
        let why = reprisekit::ioerr::why(&e);
        let why = why.trim_end_matches('.');
        out.passed.push(Passed {
            line: match was {
                _ if binned => tr!("undo-binned-stays", path = shown.as_ref()),
                None => tr!("left-out-failed", path = shown.as_ref(), why = why),
                Some(_) => {
                    let name = self.path().file_name().unwrap_or_default().to_string_lossy();
                    tr!("undo-in-between", path = shown.as_ref(), name = name.as_ref(), why = why)
                }
            },
            again: (!binned && !settled(&e)).then(|| self.clone()).into_iter().collect(),
        });
        out.redoing = since == Since::Restored;
        Ok(())
    }

    /// The failure of its reversal when a drive it needs is not connected.
    fn drive_away(&self) -> Option<io::Error> {
        let mut dirs = Vec::new();
        self.dirs(&mut dirs);
        dirs.iter().find_map(|dir| crate::places::drive_away(dir))
    }

    /// Whether its failure `e` ends an undo of several steps: one of [`unreached`], a question to
    /// ask first, or a copy of what a zip lost that is still to go back.
    fn stops(&self, e: &io::Error) -> bool {
        let from = match self {
            Undoable::Trash(t, ..) | Undoable::Binned { old: t, .. } => &t.files,
            step => step.path(),
        };
        let left = |e: io::Error| e.kind() == io::ErrorKind::NotFound;
        unreached(e)
            // A drive that did not take one file whole can lose the next one. A file that cannot be
            // read is still where it was.
            || Cause::of(e) == Cause::Gone && std::fs::symlink_metadata(from).is_err_and(left)
            || NoBin::of(e).is_some()
            || CopyKept::of(e).is_some()
            || self.holds_copy()
            // Without it the steps after it could go into another item's folder.
            || matches!(self, Undoable::FromBin(..))
    }

    /// Add to `out` the copies its Deletes in zips keep ([`crate::zipwrite::Kept`]).
    fn copies(&self, out: &mut Vec<PathBuf>) {
        match self {
            Undoable::InZip { wrote: ZipUndo::Deleted(kept), .. } => out.push(kept.copy.clone()),
            Undoable::Batch(_, items) => items.iter().for_each(|i| i.copies(out)),
            _ => {}
        }
    }

    /// Puts the copies its Deletes in zips keep, which the file only names, in `dir`; false without one.
    fn place_copies(&mut self, dir: Option<&Path>) -> bool {
        match (self, dir) {
            (Undoable::InZip { wrote: ZipUndo::Deleted(kept), .. }, Some(dir)) => {
                kept.copy = dir.join(&kept.copy);
                true
            }
            (Undoable::InZip { wrote: ZipUndo::Deleted(_), .. }, None) => false,
            (Undoable::Batch(_, items), dir) => items.iter_mut().all(|i| i.place_copies(dir)),
            _ => true,
        }
    }

    /// Whether it is a Delete in a zip whose copy is still a file: the copy is all that holds what
    /// the Delete took out, so the step stays until it lands or the copy is set out.
    fn holds_copy(&self) -> bool {
        match self {
            Undoable::InZip { wrote: ZipUndo::Deleted(kept), .. } => {
                std::fs::symlink_metadata(&kept.copy).is_ok_and(|meta| meta.is_file())
            }
            _ => false,
        }
    }

    /// The step a Redo's reversal recorded, as the entry it redid (`label`) records it: an item
    /// put back from the bin is an extraction, a zip made, a restored item or a new file again.
    fn redone_as(self, label: Option<Label>) -> Undoable {
        match (self, label) {
            (
                Undoable::Landed(p, l, _),
                Some(label @ (Label::Extract | Label::Compress | Label::Restore)),
            ) => Undoable::Landed(p, l, label),
            (Undoable::Landed(p, ..), Some(Label::New)) => {
                let id = item_id(&p);
                Undoable::New(p, id)
            }
            (u, _) => u,
        }
    }

    /// Add to `out` its rewrites of zips, a batch's in the order they ran.
    fn rewrites(&self, out: &mut Vec<(PathBuf, Rewrote)>) {
        match self {
            Undoable::InZip { zip, rewrote, .. } => out.push((zip.clone(), *rewrote)),
            Undoable::Batch(_, items) => items.iter().for_each(|i| i.rewrites(out)),
            _ => {}
        }
    }

    /// Points each of its Deletes in the zip `at` that expects the file `r` read at the one `r`
    /// left there, saying whether one moved.
    fn explained(&mut self, (at, r): (&Path, Rewrote)) -> bool {
        match self {
            Undoable::InZip { zip, wrote: ZipUndo::Deleted(kept), .. }
                if zip == at && kept.zip.still(&r.read, at) && kept.zip != r.left =>
            {
                kept.zip = r.left;
                true
            }
            Undoable::Batch(_, items) => {
                (items.iter_mut()).fold(false, |moved, i| i.explained((at, r)) | moved)
            }
            _ => false,
        }
    }

    /// Points each of its moves, renames and new files that names the file `r` read at the one `r`
    /// left, and the item it landed holding that file at the item as `r` left it. `t` is the turned
    /// picture once this ran, and becomes the picture before. A move, rename or new file that names
    /// the id of a new file `r` left at that path names a file gone by then, whose id the file
    /// system gave out again: it takes no item from here on.
    fn follow_turn(&mut self, r: &Replaced, t: &mut Traced) {
        match self {
            Undoable::Move { to, id, .. }
            | Undoable::Rename { to, id, .. }
            | Undoable::New(to, id) => {
                let names = |it: ItemId| id.is_some_and(|id| id.file == it.file);
                let still = || id.is_some_and(|id| id.still(&r.read.id, to));
                if r.left.id.file != r.read.id.file && names(r.left.id) && *to == t.at {
                    *id = Some(NO_FILE);
                } else if names(r.read.id) || *to == t.at && still() {
                    *id = Some(r.left.id);
                }
            }
            Undoable::Batch(_, items) => {
                (items.iter_mut().rev()).for_each(|i| i.follow_turn(r, t));
            }
            Undoable::Landed(p, l, _) | Undoable::Unbinned { at: p, landed: l, .. } => {
                t.landed_in(p, l.as_mut(), r)
            }
            _ => {}
        }
        if let Undoable::Move { from, to, .. } | Undoable::Rename { from, to, .. } = self
            && let Ok(rest) = t.at.strip_prefix(to)
        {
            t.at = match rest.as_os_str().is_empty() {
                true => from.clone(),
                false => from.join(rest),
            };
        }
    }

    /// The single steps that reverse it, in the order they run, a batch's members last first, and
    /// the places they act in.
    fn into_steps(self, out: &mut Vec<Undoable>, places: &mut Vec<Target>) {
        match self {
            Undoable::Batch(about, items) => {
                places.extend(about.places);
                items.into_iter().rev().for_each(|i| i.into_steps(out, places));
            }
            step => out.push(step),
        }
    }
}

/// Where an [`Undo`] was taken from.
#[derive(Clone, Copy)]
struct Taken {
    id: EntryId,
    /// The stack's [`UndoStack::clear`] count then.
    epoch: u64,
    /// Off the Redo list.
    redoing: bool,
    /// The label of the entry an Undo took, or of the one a Redo redoes ([`Redo::label`]).
    label: Option<Label>,
    /// [`UndoStack::actions`] then.
    actions: u64,
}

/// An entry taken off the [`UndoStack`] to reverse step by step.
pub struct Undo {
    from: Taken,
    steps: Vec<Undoable>,
    /// [`About::places`].
    places: Arc<[Target]>,
    /// An earlier try brought nothing back ([`Undo::gives_up`]).
    stuck: bool,
    /// The entries below it when it was taken.
    below: Vec<EntryId>,
}

/// What each bin held when a step of an undo first looked there for an item that an earlier one,
/// killed since, had sent to it.
type Sent = std::sync::Mutex<HashMap<PathBuf, HashMap<PathBuf, Vec<Trashed>>>>;

/// What takes back the step before, whose name the next is to fill; None when that was passed over.
type Before = std::sync::OnceLock<Option<Undoable>>;

/// One step of an [`Undo`], to reverse after those before it.
#[derive(Clone, Debug)]
pub struct Step {
    pub step: Undoable,
    /// [`About::places`].
    places: Arc<[Target]>,
    several: bool,
    erase: bool,
    since: Since,
    /// The later step that puts a file at the name this one takes one from, with its `before`.
    next: Option<(Undoable, Arc<Before>)>,
    before: Arc<Before>,
    sent: Arc<Sent>,
    /// Where the later step that goes on with its file ([`Step::carried`]) puts it.
    on: Option<PathBuf>,
    /// Where its file was before an earlier step gave it the name in between that this one takes
    /// away, as names that swap go through one ([`crate::batchrename::steps`]).
    pub(crate) carried: Option<PathBuf>,
    /// Stopping before it would leave a name empty or a file under one in between ([`Undo::amid`]).
    pub(crate) amid: bool,
}

impl Step {
    /// Tests: a step of a copy's undo that runs by itself.
    #[cfg(test)]
    pub(crate) fn alone(step: Undoable) -> Step {
        Step {
            step,
            places: Arc::default(),
            several: false,
            erase: false,
            since: Since::Copied,
            next: None,
            before: Arc::default(),
            sent: Arc::default(),
            on: None,
            carried: None,
            amid: false,
        }
    }

    /// Reverses it ([`Undoable::reverse`]). A step whose name a later one fills first looks whether
    /// that one still can: if not, its file stays where it is and is named, for the name never to be
    /// left empty.
    pub fn reverse(&self, bins: Option<&trash::Bins>, out: &mut Reversed) -> io::Result<()> {
        let gone = |p: &Path| {
            std::fs::symlink_metadata(p).is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
        };
        // An earlier step was passed over and said so: the file that took its name, as this one is
        // gone, or the one to rename on.
        let given_up = match &self.step {
            Undoable::Rename { to, id, .. } if self.carried.is_some() => {
                same_item(to, *id).is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
            }
            _ => matches!(self.before.get(), Some(None)),
        };
        let from = out.inverses.len();
        let done = match given_up {
            true => {
                self.went_back(bins, out);
                Ok(())
            }
            false => {
                let next =
                    self.next.as_ref().map_or(Ok(()), |(next, _)| next.ready(bins, &self.places));
                // The bin records the file's own name, which `path` may have in another case.
                let own = match (&self.next, &self.step) {
                    (Some(_), Undoable::Landed(path, landed, label)) => {
                        let path = path.with_file_name(trash::own_name(path));
                        Some(Undoable::Landed(path, *landed, *label))
                    }
                    _ => None,
                };
                let step = own.as_ref().unwrap_or(&self.step);
                let (places, since) = (&self.places, self.since);
                let mut done =
                    next.and_then(|()| step.reverse(bins, places, self.erase, since, out));
                // A drive that was pulled out also takes changes that never reach it.
                if let Some(e) = step.drive_away() {
                    out.inverses.truncate(from);
                    done = Err(e);
                }
                match done {
                    Err(e) if settled(&e) && self.went_back(bins, out) => Ok(()),
                    Err(e) => {
                        let (taken, lost) = (e.kind() == io::ErrorKind::AlreadyExists, settled(&e));
                        let was = self.carried.as_deref();
                        self.step.pass_over(was, e, self.several, self.since, out)?;
                        // Killed between the two, an earlier undo has freed the name already.
                        if let Some((_, before)) = &self.next
                            && !(lost && gone(self.step.path()))
                        {
                            let _ = before.set(None);
                        }
                        if !taken {
                            self.name_again(bins, out);
                        }
                        Ok(())
                    }
                    done => done,
                }
            }
        };
        if let Some((next, before)) = &self.next
            && let Some(at) = next.fills()
        {
            for u in &mut out.inverses[from..] {
                if let Undoable::Trash(t, id, _) = u {
                    let (old, at) = (t.clone(), at.clone());
                    *u = Undoable::Binned { old, at, id: *id, restored: false };
                }
            }
            if let Some(u) = out.inverses.get(from) {
                let _ = before.set(Some(u.clone()));
            }
        }
        done
    }

    /// Whether an undo that was killed since had reversed it. `out` then holds that for Redo.
    fn went_back(&self, bins: Option<&trash::Bins>, out: &mut Reversed) -> bool {
        let there = |from: &Path, id: Option<ItemId>| {
            let at = |p: &Path| id.is_some() && same_item(p, id).is_ok();
            at(from) || self.on.as_deref().is_some_and(at)
        };
        let back = match &self.step {
            // A share that ended does not tell whether one with no id landed.
            Undoable::Rename { from, to, id }
                if there(from, *id) || id.is_none() && std::fs::symlink_metadata(from).is_ok() =>
            {
                Undoable::Rename { from: to.clone(), to: from.clone(), id: *id }
            }
            Undoable::Move { from, to, id, left: None, .. } if there(from, *id) => {
                let (from, to) = (to.clone(), from.clone());
                Undoable::Move { from, to, listed: false, id: *id, left: None, link: None }
            }
            Undoable::Trash(Trashed { original: at, .. }, id, _)
            | Undoable::Binned { at, id, .. }
                if there(at, *id) =>
            {
                self.step.restored(self.step.path())
            }
            Undoable::Landed(path, l @ Some(_), _) => {
                match self.sent(bins, path, None, |p| unchanged(p, l.as_ref(), self.since)) {
                    Some(t) => Undoable::trashed(t),
                    None => return false,
                }
            }
            Undoable::Unbinned { was, at, landed: l @ Some(_) } => {
                match self.sent(bins, at, Some(was), |p| unchanged(p, l.as_ref(), self.since)) {
                    Some(t) => Undoable::rebinned(t, at),
                    None => return false,
                }
            }
            Undoable::New(path, id @ Some(_)) => {
                match self.sent(bins, path, None, |p| same_item(p, *id).map(drop)) {
                    Some(t) => Undoable::trashed(t),
                    None => return false,
                }
            }
            _ => return false,
        };
        out.inverses.push(back);
        true
    }

    /// The item in the bin that came from `path`, listed again as `was`, and that `is_it` takes for
    /// the one there then.
    fn sent(
        &self,
        bins: Option<&trash::Bins>,
        path: &Path,
        was: Option<&Trashed>,
        is_it: impl Fn(&Path) -> io::Result<()>,
    ) -> Option<Trashed> {
        let (root, path) = bins?.record_of((path, path), false).ok()?;
        let (from, _) = trash::listed_as(&root, &path, was);
        let mut sent = reprisebus::mutex::lock(&self.sent);
        let bin = sent.entry(root).or_insert_with_key(|root| trash::by_origin(root));
        bin.get(from)?.iter().find(|t| is_it(&t.files).is_ok()).cloned()
    }

    /// Gives the name of a replaced file that cannot go back to the one that had replaced it again.
    fn name_again(&self, bins: Option<&trash::Bins>, out: &mut Reversed) {
        let mut back = Reversed::default();
        if matches!(self.step, Undoable::Binned { .. })
            && let Some(Some(taken)) = self.before.get()
            && taken.reverse(bins, &self.places, false, self.since, &mut back).is_ok()
        {
            // The earlier step's own Redo is no longer true.
            out.lost = true;
            if let Some(again) = out.passed.last_mut().map(|p| &mut p.again)
                && !again.is_empty()
            {
                again.splice(0..0, back.inverses);
            }
        }
    }
}

impl Undo {
    /// The steps, in the order they are reversed.
    pub fn steps(&self) -> &[Undoable] {
        &self.steps
    }

    /// Whether it came off the Redo list ([`UndoStack::take_redo`]).
    pub fn redoing(&self) -> bool {
        self.from.redoing
    }

    /// The entry it took, whose id what it leaves keeps.
    pub fn entry(&self) -> EntryId {
        self.from.id
    }

    /// Puts `step`, which went back before the others, ahead of them; false once a later try took it.
    fn first(&mut self, step: &Undoable) -> bool {
        let kind = std::mem::discriminant(step);
        let is_it = |s: &Undoable| std::mem::discriminant(s) == kind && s.path() == step.path();
        let at = self.steps.iter().position(is_it);
        at.map(|i| self.steps[..=i].rotate_right(1)).is_some()
    }

    /// How a copied item its steps take away got there: one off the Redo list is one Undo put
    /// back from the bin.
    fn since(&self) -> Since {
        if self.from.redoing { Since::Restored } else { Since::Copied }
    }

    /// What its first `done` steps, reversed, leave for the other way ([`UndoStack::turn`]).
    fn turn(&self, reversed: Reversed, done: usize) -> Turn {
        Turn {
            from: self.from,
            places: self.places.to_vec(),
            inverses: reversed.inverses,
            // A folder made again brings nothing back by itself ([`Undo::failed`]).
            lost: reversed.lost
                || (self.steps.iter().take(done))
                    .any(|s| matches!(s, Undoable::Emptied(..) | Undoable::FromBin(..))),
        }
    }

    /// The copies its steps keep ([`crate::zipwrite::Kept`]).
    fn copies(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        self.steps.iter().for_each(|s| s.copies(&mut out));
        out
    }

    /// The folders reversing it adds an entry to or takes one from, each once.
    pub fn dirs(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        self.steps.iter().for_each(|s| s.dirs(&mut out));
        out
    }

    /// Whether it has several steps, so that one which fails does not keep the others from going
    /// back ([`Undoable::pass_over`]).
    pub fn several(&self) -> bool {
        self.steps.len() > 1
    }

    /// For each step, the earlier one that leaves its file under the name in between that this one
    /// renames it on from ([`Step::carried`]).
    fn carried(&self) -> Vec<Option<usize>> {
        let mut left: HashMap<&PathBuf, usize> = HashMap::new();
        let carried = self.steps.iter().enumerate().map(|(i, step)| match step {
            Undoable::Rename { from, to, .. } => {
                let earlier = left.get(to).copied();
                left.insert(from, i);
                earlier
            }
            _ => None,
        });
        carried.collect()
    }

    /// Whether each step comes between two that belong together, or is the second: a name is empty
    /// or a file has one in between until that is done.
    fn amid(&self) -> Vec<bool> {
        let mut freed: HashMap<&PathBuf, usize> = HashMap::new();
        // How many more pairs are begun than ended after each step.
        let mut open = vec![0_i32; self.steps.len() + 1];
        for (i, (step, carried)) in self.steps.iter().zip(self.carried()).enumerate() {
            let first = carried.or_else(|| freed.get(step.fills()?).copied());
            if let Some(first) = first {
                open[first + 1] += 1;
                open[i + 1] -= 1;
            }
            freed.extend(step.takes().map(|p| (p, i)));
        }
        let pairs = open.iter().scan(0, |pairs, change| {
            *pairs += change;
            Some(*pairs > 0)
        });
        pairs.take(self.steps.len()).collect()
    }

    /// The items its first `done` steps put back, those `passed` over (by index) left out: a file
    /// and the one it had replaced are one.
    pub fn went_back(&self, done: usize, passed: &[usize]) -> Vec<&Path> {
        let stay: HashSet<&Path> =
            (passed.iter()).filter_map(|i| self.steps.get(*i).map(Undoable::path)).collect();
        let mut seen = HashSet::new();
        (self.steps.iter().zip(self.carried()).take(done))
            .filter(|(step, carried)| {
                carried.is_none()
                    && !matches!(
                        step,
                        Undoable::Folder(..) | Undoable::Emptied(..) | Undoable::FromBin(..)
                    )
            })
            .map(|(step, _)| step.path())
            .filter(|path| !stay.contains(path) && seen.insert(*path))
            .collect()
    }

    /// The steps to reverse, in order; `erase` removes for good what its Recycle Bin refuses.
    pub fn run(&self, erase: bool) -> Vec<Step> {
        let amid = self.amid();
        let carried = self.carried();
        let sent = Arc::default();
        let mut fills: HashMap<&PathBuf, (Undoable, Arc<Before>)> = HashMap::new();
        let mut on = HashMap::new();
        let mut run: Vec<Step> = Vec::new();
        // From the last on, so that `fills` holds the later steps only.
        for (i, step) in self.steps.iter().enumerate().rev() {
            let before = Arc::default();
            run.push(Step {
                step: step.clone(),
                places: Arc::clone(&self.places),
                several: self.several(),
                erase,
                since: self.since(),
                next: step.takes().and_then(|p| fills.get(p)).cloned(),
                on: on.remove(&i),
                carried: carried[i].map(|i| self.steps[i].path().to_path_buf()),
                amid: amid[i],
                before: Arc::clone(&before),
                sent: Arc::clone(&sent),
            });
            fills.extend(step.fills().map(|p| (p, (step.clone(), before))));
            if let (Some(earlier), Undoable::Rename { from, .. }) = (carried[i], step) {
                on.insert(earlier, from.clone());
            }
        }
        run.reverse();
        run
    }

    /// Reverses the steps in order up to the first failure that stops them
    /// ([`Undoable::pass_over`]): how many it got through, that failure, and what they did besides.
    pub fn reverse(
        &self,
        bins: Option<&trash::Bins>,
        erase: bool,
    ) -> (usize, Option<io::Error>, Reversed) {
        let mut out = Reversed::default();
        let mut done = 0;
        for step in self.run(erase) {
            match step.reverse(bins, &mut out) {
                Ok(()) => done += 1,
                Err(e) => return (done, Some(e), out),
            }
        }
        (done, None, out)
    }

    /// What [`Undoable::stops`] an undo keeps the entry however often it fails.
    fn waits(&self, done: usize, error: Option<&io::Error>) -> bool {
        let Some(e) = error else {
            return done < self.steps.len();
        };
        // A drive that is not connected may never be again.
        unreached(e) && e.kind() != io::ErrorKind::NotConnected
            || NoBin::of(e).is_some()
            || CopyKept::of(e).is_some()
            || self.steps.get(done).is_some_and(Undoable::holds_copy)
    }

    /// Whether this is the second try that brought nothing back: the entry leaves its list, so that
    /// the ones below it are reached. It is what the box about the failure adds then.
    pub fn gives_up(
        &self,
        done: usize,
        error: Option<&io::Error>,
        reversed: &Reversed,
    ) -> Option<String> {
        let what = if self.from.redoing { "redo" } else { "undo" };
        (self.stuck && self.failed(done, error, reversed))
            .then(|| tr!("undo-gives-up", what = what))
    }

    /// Whether it brought nothing back, for a reason that is no cause to keep the entry.
    fn failed(&self, done: usize, error: Option<&io::Error>, reversed: &Reversed) -> bool {
        reversed.inverses.is_empty() && !reversed.lost && !self.waits(done, error)
    }

    /// [`Undo::left`] with where it goes; none for an entry that gives up ([`Undo::gives_up`]).
    /// `failed` as [`Undo::failed`] tells.
    fn leftover(
        mut self,
        done: usize,
        error: Option<&io::Error>,
        passed: Vec<Undoable>,
        failed: bool,
    ) -> Option<Leftover> {
        if self.stuck && failed {
            return None;
        }
        let (from, below) = (self.from, std::mem::take(&mut self.below));
        let asked = error.and_then(NoBin::of).is_some();
        let item = self.left(done, error, passed)?;
        Some(Leftover { from, item, below, asked, stuck: failed })
    }

    /// What goes back once the first `done` steps ran, but for the `passed` that may still go back,
    /// and `error` or a cancel (`None`) stopped the next, which goes when [`settled`].
    pub fn left(
        self,
        done: usize,
        error: Option<&io::Error>,
        passed: Vec<Undoable>,
    ) -> Option<Undoable> {
        let dropped = error.is_some_and(settled) && !self.waits(done, error);
        let carried = self.carried();
        let more = !passed.is_empty() || done + usize::from(dropped) < self.steps.len();
        let mut steps = self.steps.into_iter();
        // What may still go back has its folders wait with it, and the file whose name it holds.
        let (mut made, mut rest) = (Vec::new(), Vec::new());
        for (step, carried) in steps.by_ref().take(done).zip(carried) {
            let holds = |dir: &Path| {
                passed.iter().any(|u| match u {
                    Undoable::Move { from, to, .. } => from.starts_with(dir) || to.starts_with(dir),
                    _ => false,
                })
            };
            let named = |at: &PathBuf| passed.iter().any(|u| u.takes() == Some(at));
            let renames = |at: &Path| {
                (passed.iter()).any(|u| matches!(u, Undoable::Rename { from, .. } if from == at))
            };
            // One that was passed over itself is in `passed`.
            let kind = std::mem::discriminant(&step);
            if (passed.iter()).any(|u| std::mem::discriminant(u) == kind && u.path() == step.path())
            {
                continue;
            }
            match &step {
                Undoable::Binned { at, .. } | Undoable::Move { from: at, .. } if named(at) => {
                    made.push(step)
                }
                Undoable::Rename { to, .. } if carried.is_some() && renames(to) => made.push(step),
                Undoable::Folder(p, _) if holds(p) => made.push(step),
                Undoable::Emptied(p, _) if holds(p) => rest.push(step),
                // Its record has the date that this try gave it.
                Undoable::FromBin(t, mode) if more => {
                    let now = trash::trashed(&t.files).unwrap_or_else(|_| t.clone());
                    rest.push(Undoable::FromBin(now, *mode));
                }
                _ => {}
            }
        }
        rest.extend(passed);
        rest.extend(steps.skip(usize::from(dropped)));
        rest.extend(made);
        rest.reverse();
        let label = self.from.label.filter(|l| l.is_named());
        About { label, places: self.places.to_vec() }.entry(rest)
    }
}

/// What an undo left, on its way back to the stack ([`UndoStack::restore`]).
struct Leftover {
    from: Taken,
    item: Undoable,
    below: Vec<EntryId>,
    /// Its Recycle Bin refused it ([`NoBin`]): it goes on top, where the question about it is.
    asked: bool,
    /// Its undo brought nothing back.
    stuck: bool,
}

/// What an undo's reversed steps leave for the other way ([`UndoStack::turn`]).
struct Turn {
    from: Taken,
    places: Vec<Target>,
    inverses: Vec<Undoable>,
    lost: bool,
}

/// An entry on the Redo list: the steps reversing what an Undo reversed, and the label of the
/// entry that Undo took, which the Redo row names and the redone entry goes back as.
#[derive(Clone, Debug)]
struct Redo {
    id: EntryId,
    item: Undoable,
    label: Label,
}

/// The error of an Undo of the Delete that left `kept` in `zip` that `e` refused. With the copy
/// gone it is `e`'s alone. One that can never land ([`crate::zipwrite::never_back`]) sets the copy
/// beside the zip and says where, so the step goes and the Undos below it are reached again; any
/// other is [`CopyKept`].
fn not_back(zip: &Path, kept: &crate::zipwrite::Kept, e: &crate::zipwrite::Unwritten) -> io::Error {
    let why = e.why();
    if !std::fs::symlink_metadata(&kept.copy).is_ok_and(|meta| meta.is_file()) {
        return unwritten(e, why);
    }
    if matches!(e, crate::zipwrite::Unwritten::Failed(_)) && crate::zipwrite::never_back(zip, kept)
    {
        match crate::zipwrite::set_out(&kept.copy, zip) {
            Ok(out) => {
                let copy = shown_path(&out);
                return io::Error::other(Lost(tr!("archive-undo-set-out", why = why, copy = copy)));
            }
            Err(e) => log::warn!("reprisefs: cannot move {} out: {e}", kept.copy.display()),
        }
    }
    unwritten(e, CopyKept::new(&why, &kept.copy))
}

/// The error of an Undo that `e` refused, saying `why`. A passed deadline is a
/// [`io::ErrorKind::TimedOut`]: it cancelled the job's meter, and only that kind tells it from a
/// Cancel.
fn unwritten(
    e: &crate::zipwrite::Unwritten,
    why: impl Into<Box<dyn std::error::Error + Send + Sync>>,
) -> io::Error {
    let kind = match e {
        crate::zipwrite::Unwritten::TooLong => io::ErrorKind::TimedOut,
        _ => io::ErrorKind::Other,
    };
    io::Error::new(kind, why)
}

/// Why Undo stopped at a Delete in a zip whose copy is still there, and where that copy is: the
/// entry stays on the stack, owning the copy, to try again.
#[derive(Debug)]
pub struct CopyKept {
    why: String,
    copy: PathBuf,
}

impl CopyKept {
    fn new(why: &str, copy: &Path) -> Self {
        CopyKept { why: why.into(), copy: copy.into() }
    }

    pub fn of(e: &io::Error) -> Option<&CopyKept> {
        e.get_ref()?.downcast_ref()
    }
}

impl std::fmt::Display for CopyKept {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let copy = shown_path(&self.copy);
        f.write_str(&tr!("archive-undo-kept", why = self.why.as_str(), copy = copy))
    }
}

impl std::error::Error for CopyKept {}

/// Why Undo stopped at a copied or new item: its Recycle Bin refuses it (its drive has none or
/// removes files immediately, or it is too big). The entry stays on the stack for an Undo that
/// erases.
#[derive(Debug)]
pub struct NoBin {
    pub path: PathBuf,
    reason: io::Error,
}

impl NoBin {
    /// Whether [`trash::Bins::trash`] refused with nothing moved for one of those reasons.
    fn refuses(e: &io::Error) -> bool {
        matches!(
            e.kind(),
            io::ErrorKind::CrossesDevices
                | io::ErrorKind::Unsupported
                | io::ErrorKind::FileTooLarge
        )
    }

    pub fn of(e: &io::Error) -> Option<&NoBin> {
        e.get_ref()?.downcast_ref()
    }

    /// The question before Undo erases: about this item, or about every item the entry still
    /// removes when `many`.
    pub fn question(&self, many: bool) -> String {
        if many {
            return tr!("undo-erase-many");
        }
        let name = crate::bincap::label(&self.path);
        match self.reason.kind() {
            io::ErrorKind::FileTooLarge => crate::bincap::too_big_text(&name),
            io::ErrorKind::CrossesDevices => tr!("undo-erase-no-bin", name = name.as_str()),
            _ => tr!("undo-erase-one", name = name.as_str()),
        }
    }
}

impl std::fmt::Display for NoBin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.reason.fmt(f)
    }
}

impl std::error::Error for NoBin {}

/// An item's (device, inode), told apart from a different item that later takes its path.
pub type FileId = (u64, u64);

/// A zip file as a write into it read or left it: with its size and modification time, so a
/// file made later on the inode a removed zip freed is told apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ZipFile {
    pub dev: u64,
    pub ino: u64,
    pub len: u64,
    /// Seconds and nanoseconds.
    pub mtime: (i64, i64),
}

impl ZipFile {
    pub fn of(m: &std::fs::Metadata) -> Self {
        ZipFile { dev: m.dev(), ino: m.ino(), len: m.len(), mtime: (m.mtime(), m.mtime_nsec()) }
    }

    /// `now` was read at `zip`, which on some drives has another inode number each time.
    pub(crate) fn still(&self, now: &ZipFile, zip: &Path) -> bool {
        *self == *now || (ZipFile { ino: now.ino, ..*self }) == *now && renumbers(zip)
    }
}

/// A rewrite of a zip: the file at its path it read, and the one it left there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rewrote {
    pub read: ZipFile,
    pub left: ZipFile,
}

/// The modification times, in seconds and nanoseconds, of a picture turned in its file: `was`
/// before the turn, which Undo gives back, and `left` after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dates {
    pub was: (i64, i64),
    pub left: (i64, i64),
}

/// A picture's turn in its file: the picture's path, the file it read, and the one it left there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Replaced {
    pub path: PathBuf,
    pub read: Stamp,
    pub left: Stamp,
}

/// What [`contents`] reads of a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    pub id: ItemId,
    mode: u32,
    size: u64,
    pub(crate) mtime: (i64, i64),
}

impl Stamp {
    pub fn of(m: &std::fs::Metadata) -> Stamp {
        Stamp {
            id: ItemId::of(m),
            mode: m.mode(),
            size: m.size(),
            mtime: (m.mtime(), m.mtime_nsec()),
        }
    }

    /// Its share of the [`contents`] of an item it is at `rel` in.
    fn share(&self, rel: &Path) -> u64 {
        let file = (self.size, self.mtime.0, self.mtime.1);
        entry_sum(rel, self.mode, Some(file))
    }
}

/// What reversing undo steps did besides: each zip it rewrote ([`UndoStack::explain`]), each
/// picture it turned ([`UndoStack::follow_turns`]), and each reversed step's own reversal in the
/// order they ran, `lost` when a step left none. `unmerged` tells, per Undo of a move that put back
/// only part of what it moved, what stayed where.
#[derive(Debug, Default)]
pub struct Reversed {
    pub rewrote: Vec<(PathBuf, Rewrote)>,
    pub replaced: Vec<Replaced>,
    pub inverses: Vec<Undoable>,
    pub lost: bool,
    pub unmerged: Vec<Message>,
    /// The steps that could not go back, passed over for the others.
    pub passed: Vec<Passed>,
    /// They were a Redo's.
    redoing: bool,
}

/// A step an undo of several passed over ([`Undoable::pass_over`]).
#[derive(Debug)]
pub struct Passed {
    /// What stays where, and why.
    line: String,
    /// The step when another try may still take it back, after the one that frees its name.
    again: Vec<Undoable>,
}

impl Reversed {
    /// Adds what a later step's reversal did.
    pub fn extend(&mut self, later: Reversed) {
        self.rewrote.extend(later.rewrote);
        self.replaced.extend(later.replaced);
        self.inverses.extend(later.inverses);
        self.lost |= later.lost;
        // Each step names the same unfinished copy.
        let new = later.unmerged.into_iter().filter(|text| !self.unmerged.contains(text));
        self.unmerged.extend(new.collect::<Vec<_>>());
        self.passed.extend(later.passed);
        self.redoing |= later.redoing;
    }

    /// What went to the bins, for [`SharedUndo::make_room`] once it is put back.
    pub fn filled(&self) -> Filled {
        let mut binned = HashSet::new();
        self.inverses.iter().for_each(|u| u.binned(&mut binned));
        let mut filled = Filled::default();
        filled.add(binned.into_iter().map(Path::to_path_buf));
        filled
    }

    /// The steps passed over that another try may still take back.
    fn again(&mut self) -> Vec<Undoable> {
        self.passed.iter_mut().flat_map(|p| std::mem::take(&mut p.again)).collect()
    }

    /// The warning box, title and text, naming what the steps left where they found it, if any. The
    /// steps that wait for the drive whose loss, `error`, ended them are not named.
    pub fn unmerged_box(&self, error: Option<&io::Error>) -> Option<(String, Message)> {
        let list = |lines: &[&str], within: &dyn Fn(&str) -> String| {
            let (shown, rest) = lines.split_at(lines.len().min(crate::ops::LeftOut::NAMED));
            let shown: Vec<_> = shown.iter().map(|line| on_a_line(line)).collect();
            (!lines.is_empty()).then(|| Message::list(&shown, rest.len()).within(within))
        };
        let away = error.is_some_and(|e| e.kind() == io::ErrorKind::NotConnected);
        let named = self.passed.iter().filter(|p| !away || p.again.is_empty());
        let passed: Vec<&str> = named.map(|p| p.line.as_str()).collect();
        let what = if self.redoing { "redo" } else { "undo" };
        let passed = list(&passed, &|items| tr!("undo-part", what = what, items = items));
        let text = (self.unmerged.iter().cloned().chain(passed)).reduce(Message::then)?;
        Some((tr!("undo-move-part-title"), text))
    }
}

/// The text naming what the Undo of a move from `into` to `from` left in `from`.
fn unmerged_text(into: &Path, from: &Path, stayed: &crate::ops::LeftOut) -> Message {
    let shown = |p: &Path| on_a_line(&shown_path(p));
    let (folder, kept) = (shown(into), shown(from.parent().unwrap_or(Path::new("/"))));
    let name = from.file_name().unwrap_or_default().to_string_lossy();
    stayed.listed(&name, |_, _, items| {
        tr!("undo-move-part", folder = folder.as_str(), kept = kept.as_str(), items = items)
    })
}

/// The bin item `t` as it is now, while it is still the one its step sent there. One that is gone
/// for good is [`Lost`], as is one whose record is empty or missing, which no other try reads; a
/// bin that is not there may be a drive that is not mounted.
fn still_binned(t: &Trashed) -> io::Result<Trashed> {
    let there = |dir: Option<&Path>| dir.is_some_and(Path::is_dir);
    let now = trash::trashed(&t.files).map_err(|e| {
        use io::ErrorKind::{InvalidData, NotFound};
        if !matches!(e.kind(), InvalidData | NotFound) {
            return e;
        }
        if std::fs::symlink_metadata(&t.files).is_ok() {
            return io::Error::new(InvalidData, Lost(reprisekit::ioerr::why(&e)));
        }
        let info = trash::info_path(&t.files);
        let e = io::Error::new(NotFound, reprisekit::ioerr::why(&e));
        lost_if(e, info.is_ok_and(|info| there(info.parent())))
    })?;
    if (&now.original, now.deleted) != (&t.original, t.deleted) {
        return Err(replaced(&t.files, None));
    }
    if let Err(e) = std::fs::symlink_metadata(&t.files)
        && e.kind() == io::ErrorKind::NotFound
        && there(t.files.parent())
    {
        trash::forget_restored(&now);
        let gone = tr!("undo-item-gone", name = now.name.as_str());
        return Err(lost_if(io::Error::new(e.kind(), gone), true));
    }
    Ok(now)
}

/// `path`'s own metadata, unless the item is gone or `id` names another item than the one there
/// now: it was moved, deleted or replaced since, so reversing it would act on the wrong file.
fn same_item(path: &Path, id: Option<ItemId>) -> io::Result<std::fs::Metadata> {
    same_item_as(path, id, Is::Unchanged)
}

/// [`same_item`], where the item that `id` names is `named`: [`Is::Known`] for one about to go with
/// nothing else that tells it from a newer one.
fn same_item_as(path: &Path, id: Option<ItemId>, named: Is) -> io::Result<std::fs::Metadata> {
    // ext4 and NTFS give the number of a deleted file to the next one, which its birth tells. A
    // Samba that keeps no births tells another after an edit, so only an item about to go is asked.
    let still = |id: ItemId, now: ItemId| {
        id.still(&now, path) && !(named == Is::Known && id.born_apart(&now))
    };
    let is_it = |now: &std::fs::Metadata| match id.is_none_or(|id| still(id, ItemId::of(now))) {
        true => named,
        false => Is::Another,
    };
    let dev = id.map(|id| id.file.0);
    there(path, dev, is_it)?.ok_or_else(|| replaced(path, dev))
}

/// `path`'s own metadata, None unless that `is_it`; a missing item is [`Lost`] while its drive
/// `dev`, or its folder without one, is there.
fn there(
    path: &Path,
    dev: Option<u64>,
    is_it: impl Fn(&std::fs::Metadata) -> Is,
) -> io::Result<Option<std::fs::Metadata>> {
    crate::ops::at::path_still_there(path, is_it).map_err(|e| missing(path, dev, e))
}

/// `e`, met at the item `path` of the drive `dev`, as [`there`] tells it.
fn missing(path: &Path, dev: Option<u64>, e: io::Error) -> io::Error {
    if e.kind() != io::ErrorKind::NotFound {
        return e;
    }
    let gone = tr!("undo-item-gone", name = crate::bincap::label(path));
    let there = match dev {
        Some(dev) => on_drive(path, dev),
        None => path.parent().is_some_and(Path::is_dir),
    };
    lost_if(io::Error::new(e.kind(), gone), there)
}

/// The folder `path` with its mode, while it is `id`, once its owner may write to it who could not:
/// only then can it move to another folder, and a Restore or an emptied bin take it from there.
fn unshut(path: &Path, id: FileId) -> Option<(OwnedFd, u32)> {
    let folder = open_dir(cwd(), &c_path(path).ok()?, false).ok()?;
    let st = stat_fd(folder.as_fd()).ok()?;
    let mode = st.st_mode & 0o7777;
    let shut = id == (st.st_dev, st.st_ino) && mode & 0o200 == 0;
    (shut && fchmod(folder.as_fd(), mode | 0o200).is_ok()).then_some((folder, mode))
}

/// [`Target::reach`]. What is in the bin has no place, also where the bin lies in one.
fn reach(
    (bins, places): (Option<&trash::Bins>, &[Target]),
    path: &Path,
) -> io::Result<Option<Held>> {
    match bins.and_then(|bins| bins.entry_above(path)) {
        Some(_) => Ok(None),
        None => Target::reach(places, path),
    }
}

/// [`reach`] of the item `path`, which was `id`: a folder that is gone took it along.
fn reach_item(
    at: (Option<&trash::Bins>, &[Target]),
    path: &Path,
    id: Option<FileId>,
) -> io::Result<Option<Held>> {
    reach(at, path).map_err(|e| missing(path, id.map(|id| id.0), e))
}

/// Leads to `path` through its open `folder`, or as it is without one.
fn item_at(folder: &Option<Held>, path: &Path) -> PathBuf {
    match folder.as_ref().zip(path.file_name()) {
        Some((held, name)) => held.path().join(name),
        None => path.to_path_buf(),
    }
}

/// Whether the nearest folder above `path` that exists is on the drive `dev`, so an item recorded
/// there that is not found is gone, and not on a drive that is not mounted.
fn on_drive(path: &Path, dev: u64) -> bool {
    (path.ancestors().skip(1))
        .find_map(|a| std::fs::metadata(a).ok())
        .is_some_and(|m| m.dev() == dev)
}

/// `e` as [`Lost`] when it is a NotFound and the place that held the item is `there`.
fn lost_if(e: io::Error, there: bool) -> io::Error {
    if e.kind() == io::ErrorKind::NotFound && there {
        io::Error::new(io::ErrorKind::NotFound, Lost(reprisekit::ioerr::why(&e)))
    } else {
        e
    }
}

/// Why the item at `path` is not the one a step left there, on the device `dev`.
fn replaced(path: &Path, dev: Option<u64>) -> io::Error {
    // A drive pulled out of a running copy gets another number when it is back.
    let other = |dev| std::fs::symlink_metadata(path).is_ok_and(|m| m.dev() != dev);
    let drive = dev.filter(|dev| other(*dev)).and_then(|_| {
        let folder = path.parent().unwrap_or(path);
        crate::places::drive_root(&led_to(folder))
    });
    let why = match drive {
        Some(at) => tr!("undo-drive-unplugged", drive = trash::drive_name(&at)),
        None => tr!("undo-item-replaced", name = crate::bincap::label(path)),
    };
    io::Error::new(io::ErrorKind::NotFound, Lost(why))
}

/// Why Undo stopped for good at an item that is gone or was replaced since it was recorded, or at a
/// Delete in a zip whose copy it set out.
#[derive(Debug)]
struct Lost(String);

impl std::fmt::Display for Lost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Lost {}

/// Whether `e` is a cancel or a drive that does not answer or is not connected.
fn unreached(e: &io::Error) -> bool {
    use io::ErrorKind::{Interrupted, NotConnected, TimedOut};
    matches!(e.kind(), Interrupted | TimedOut | NotConnected)
}

/// Whether a step failed with `e` for good: its item changed ([`Changed`]), is gone or was
/// replaced ([`Lost`]) since, so a retry fails the same way.
fn settled(e: &io::Error) -> bool {
    e.get_ref().is_some_and(|e| e.is::<Changed>() || e.is::<Lost>())
}

/// A copy as it landed: its [`FileId`], and the fingerprint of everything in it then
/// ([`contents`]), which an edit, an addition or a removal in it since changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Landed {
    pub id: FileId,
    pub contents: u64,
}

impl Landed {
    /// Follows the turn `r` of the picture at `rel` in this item ("" the item itself); false when
    /// the item is another file than the one `r` read. The fingerprint is a sum of what each entry
    /// was as it landed, so taking out the picture `r` read leaves a wrong one, which Undo still
    /// refuses, when that was changed since.
    fn follow_turn(&mut self, r: &Replaced, rel: &Path) -> bool {
        if rel.as_os_str().is_empty() {
            if !ItemId::from(self.id).still(&r.read.id, &r.path) {
                return false;
            }
            self.id = r.left.id.file;
        }
        let rest = self.contents.wrapping_sub(r.read.share(rel));
        self.contents = rest.wrapping_add(r.left.share(rel));
        true
    }
}

/// A turned picture followed from the newest entry to the oldest ([`Undoable::follow_turn`]).
struct Traced {
    /// Its path before the entries gone through so far.
    at: PathBuf,
    /// Whether one of them landed it: an older item at or above `at` landed without it.
    landed: bool,
}

impl Traced {
    fn new(r: &Replaced) -> Traced {
        Traced { at: r.path.clone(), landed: false }
    }

    /// Goes through an entry that landed the item at `path` as `l`, `None` when that was not read.
    fn landed_in(&mut self, path: &Path, l: Option<&mut Landed>, r: &Replaced) {
        if !self.landed
            && let Ok(rel) = self.at.strip_prefix(path)
        {
            self.landed = l.is_none_or(|l| l.follow_turn(r, rel));
        }
    }
}

/// Refuses `path` unless it is the item that landed as `l` and nothing in it changed since it
/// landed (`since`), and when that was not read.
fn unchanged(path: &Path, l: Option<&Landed>, since: Since) -> io::Result<()> {
    let l = l.ok_or_else(|| Changed::error(path, since, true))?;
    same_item(path, Some(l.id.into()))?;
    if contents(path, Walk::UntilCancel)? != l.contents {
        return Err(Changed::error(path, since, false));
    }
    Ok(())
}

/// How an item Undo or Redo would remove landed where it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Since {
    Copied,
    Extracted,
    Compressed,
    /// Undo put it back from the bin; Redo takes it away again.
    Restored,
    /// A Restore from the Recycle Bin put it over the file that held its name.
    BinRestored,
    /// Rotate turned the picture.
    Turned,
}

/// Why Undo or Redo left an item alone: it changed since it landed, or could not be read then
/// (`unread`), so it may have.
#[derive(Debug)]
pub struct Changed {
    pub name: String,
    pub since: Since,
    pub unread: bool,
}

impl Changed {
    pub(crate) fn error(path: &Path, since: Since, unread: bool) -> io::Error {
        let name = crate::bincap::label(path);
        io::Error::other(Changed { name, since, unread })
    }
}

impl std::fmt::Display for Changed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let since = match self.since {
            Since::Copied => "copied",
            Since::Extracted => "extracted",
            Since::Compressed => "compressed",
            Since::Restored => "restored",
            Since::BinRestored => "bin-restored",
            Since::Turned => "turned",
        };
        let name = self.name.as_str();
        f.write_str(&match self.unread {
            true => tr!("undo-unread", name = name, since = since),
            false => tr!("undo-changed", name = name, since = since),
        })
    }
}

impl std::error::Error for Changed {}

/// `path`'s [`Landed`], for a folder read through everything in it; None when any of it cannot
/// be read.
pub fn landed(path: &Path) -> Option<Landed> {
    Some(Landed { id: file_id(path)?, contents: contents(path, Walk::ToEnd).ok()? })
}

/// How far a fingerprint walk goes when its job is cancelled.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Walk {
    /// A put recording what landed: the item stays, and its Undo checks against this.
    ToEnd,
    /// The check before an Undo: it stops with Interrupted, as the Undo will not go on.
    UntilCancel,
}

impl Walk {
    /// One entry read: a step of this thread's job, so its watch sees the walk moving.
    fn step(self) -> io::Result<()> {
        crate::progress::step();
        if self == Walk::UntilCancel && crate::progress::current().is_some_and(|m| m.cancelled()) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        Ok(())
    }
}

/// A fingerprint of `path` and everything in it ([`entry_sum`]). Change times and folder times stay
/// out: a rename and its undo move them.
pub(crate) fn contents(path: &Path, walk: Walk) -> io::Result<u64> {
    use std::os::fd::AsFd;
    let (dir, name) = crate::ops::parent_and_name(path)?;
    contents_at(dir.as_fd(), &name, walk)
}

/// [`contents`] of `name` in the open folder `dir`, each folder in it opened from its parent's
/// descriptor through no link.
pub(crate) fn contents_at(
    dir: std::os::fd::BorrowedFd,
    name: &std::ffi::CStr,
    walk: Walk,
) -> io::Result<u64> {
    use crate::ops::at::{open_dir, path_in, stat_fd, still_there};
    use std::os::unix::ffi::OsStrExt;
    use std::rc::Rc;
    let share = walk == Walk::UntilCancel && crate::ops::unfit::on_share(dir);
    let mut sum = 0u64;
    let asks = share && !crate::ops::is_dir_at(dir, name)?;
    let top = Rc::new(dir.try_clone_to_owned()?);
    let mut todo = vec![(PathBuf::new(), top, name.to_owned(), asks)];
    while let Some((rel, parent, name, asks)) = todo.pop() {
        use std::os::fd::AsFd;
        walk.step()?;
        #[cfg(test)]
        crate::testfs::slow::crawl_at(parent.as_fd(), &name);
        let now = match walk {
            Walk::ToEnd => Some(std::fs::symlink_metadata(path_in(parent.as_fd(), &name))?),
            Walk::UntilCancel => {
                match still_there(parent.as_fd(), &name, asks, |_| Is::Unchanged) {
                    // A share lists a file that was deleted while it is open here, but finds none.
                    Err(e) if asks && e.kind() == io::ErrorKind::NotFound => None,
                    now => now?,
                }
            }
        };
        let Some(now) = now else {
            // Another file has the name: no copy records an entry without a mode.
            sum = sum.wrapping_add(entry_sum(&rel, 0, None));
            continue;
        };
        if !now.is_dir() {
            let file = Some((now.size(), now.mtime(), now.mtime_nsec()));
            sum = sum.wrapping_add(entry_sum(&rel, now.mode(), file));
            continue;
        }
        // The folder's id is read off the folder opened, whose entries are the ones summed.
        let fd = Rc::new(open_dir(parent.as_fd(), &name, false)?);
        let st = stat_fd(fd.as_fd())?;
        sum = sum.wrapping_add(entry_sum(&rel, st.st_mode, None));
        for (child, is_dir) in crate::ops::entries_at(fd.as_fd())? {
            let child_rel = rel.join(std::ffi::OsStr::from_bytes(child.to_bytes()));
            todo.push((child_rel, fd.clone(), child, share && !is_dir));
        }
    }
    Ok(sum)
}

/// One entry's share of [`contents`]: its path under the top and type, and for a file or
/// link its size and modification time. A sum, so the order a folder lists in does not count.
fn entry_sum(rel: &Path, mode: u32, file: Option<(u64, i64, i64)>) -> u64 {
    use std::os::unix::ffi::OsStrExt;
    let mut h = Fnv::default();
    h.write(rel.as_os_str().as_bytes());
    h.write(&[0]);
    h.write(&mode.to_le_bytes());
    if let Some((size, mtime, nsec)) = file {
        h.write(&size.to_le_bytes());
        h.write(&mtime.to_le_bytes());
        h.write(&nsec.to_le_bytes());
    }
    h.0
}

/// 64-bit FNV-1a, stable across builds: a fingerprint is written to the session's history file
/// and read back by other programs.
pub(crate) struct Fnv(pub u64);

impl Default for Fnv {
    fn default() -> Self {
        Fnv(0xcbf2_9ce4_8422_2325)
    }
}

impl Fnv {
    pub(crate) fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.0 = (self.0 ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3);
        }
    }
}

/// No file's id: an entry that names it refuses every item, where one that names none checks none.
const NO_FILE: ItemId = ItemId { file: (u64::MAX, u64::MAX), born: None };

/// `path`'s own [`FileId`], a link's rather than its target's.
pub(crate) fn file_id(path: &Path) -> Option<FileId> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    Some((meta.dev(), meta.ino()))
}

/// An item as a step knows it again.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemId {
    pub file: FileId,
    /// Its birth in nanoseconds: what tells a file from one made anew at its path, also on the same
    /// number.
    born: Option<u64>,
}

impl ItemId {
    pub(crate) fn of(m: &std::fs::Metadata) -> ItemId {
        match m.is_dir() {
            // exFAT gives a folder another birth with each item renamed into it.
            true => ItemId { file: (m.dev(), m.ino()), born: Some(0) },
            false => ItemId::with_birth(m),
        }
    }

    /// With a folder's own birth too, for a drive that keeps modes, which exFAT does not.
    pub(crate) fn with_birth(m: &std::fs::Metadata) -> ItemId {
        let born = || m.created().ok()?.duration_since(std::time::UNIX_EPOCH).ok();
        ItemId { file: (m.dev(), m.ino()), born: born().map(|t| t.as_nanos() as u64) }
    }

    /// Whether it is the item that `path` holds as `now`.
    pub(crate) fn still(&self, now: &ItemId, path: &Path) -> bool {
        self.file == now.file
            || self.file.0 == now.file.0 && !self.born_apart(now) && renumbers(path)
    }

    pub(crate) fn born_apart(&self, now: &ItemId) -> bool {
        self.born.is_some() && self.born != now.born
    }
}

impl From<FileId> for ItemId {
    fn from(file: FileId) -> ItemId {
        ItemId { file, born: None }
    }
}

/// `path`'s own [`ItemId`], a link's rather than its target's.
pub fn item_id(path: &Path) -> Option<ItemId> {
    std::fs::symlink_metadata(path).ok().map(|m| ItemId::of(&m))
}

/// One entry of an [`UndoStack`], the same while what an undo left of it is put back: a question
/// about it names it, so its answer never reaches a newer entry. `history` is the stack's
/// [`UndoStack::nonce`], so no id outlives the history it was made in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EntryId {
    history: u64,
    n: u64,
}

impl EntryId {
    /// Of one history, with this entry pushed first.
    pub fn before(self, other: EntryId) -> bool {
        self.history == other.history && self.n < other.n
    }
}

/// `history:n`, as a host passes it to the process it hands an undo to.
impl std::fmt::Display for EntryId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}", self.history, self.n)
    }
}

impl std::str::FromStr for EntryId {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, ()> {
        let (history, n) = s.split_once(':').ok_or(())?;
        Ok(EntryId { history: history.parse().map_err(|_| ())?, n: n.parse().map_err(|_| ())? })
    }
}

/// How many entries the history keeps; a push past it drops the oldest.
pub const CAP: usize = 100;

#[derive(Clone)]
pub struct UndoStack {
    entries: Vec<(EntryId, Undoable)>,
    /// Random, picked when the history starts: one that starts over never takes an answer, an
    /// id or a clear count meant for the one before.
    nonce: u64,
    epoch: u64,
    pushed: u64,
    /// The Redo list, newest last.
    redo: Vec<Redo>,
    /// How many new actions were pushed: an Undo that started before one leaves nothing to redo.
    actions: u64,
    /// The entry last put back by an undo that brought nothing back ([`Undo::gives_up`]).
    stuck: Option<EntryId>,
}

impl Default for UndoStack {
    fn default() -> Self {
        use std::hash::{BuildHasher, Hasher};
        UndoStack {
            entries: Vec::new(),
            nonce: std::hash::RandomState::new().build_hasher().finish(),
            epoch: 0,
            pushed: 0,
            redo: Vec::new(),
            actions: 0,
            stuck: None,
        }
    }
}

/// Paths removed for good. A set sorts what is in a folder right behind the folder, so neither
/// question goes through all of them.
struct Erased(BTreeSet<PathBuf>);

impl Erased {
    /// Those at `p` and in it.
    fn from<'a>(&'a self, p: &'a Path) -> impl Iterator<Item = &'a PathBuf> {
        self.0.range::<Path, _>((Included(p), Unbounded)).take_while(move |e| e.starts_with(p))
    }

    fn lies_in(&self, p: &Path) -> bool {
        self.from(p).next().is_some()
    }

    /// Whether one is `p` or a folder it was in.
    fn holds(&self, p: &Path) -> bool {
        p.ancestors().any(|a| self.0.contains(a))
    }
}

/// The index of the newest of `entries`, oldest first, that acts on an `erased` path, as each
/// path was before the entries after it ran.
fn newest_hit<'a>(
    entries: impl DoubleEndedIterator<Item = &'a Undoable> + ExactSizeIterator,
    erased: &[PathBuf],
) -> Option<usize> {
    let mut erased = Erased(erased.iter().cloned().collect());
    for (i, u) in entries.enumerate().rev() {
        if u.touches(&erased) {
            return Some(i);
        }
        u.follow_back(&mut erased);
    }
    None
}

impl UndoStack {
    /// Pushes a new action's `u`, dropping the Redo list.
    pub fn push(&mut self, u: Undoable) {
        self.redo.clear();
        self.actions += 1;
        self.add(u);
    }

    /// Adds `u` on top, explaining its rewrites of zips to the Deletes there
    /// ([`UndoStack::follow`]).
    fn add(&mut self, u: Undoable) {
        self.pushed += 1;
        let id = EntryId { history: self.nonce, n: self.pushed };
        self.entries.push((id, u));
        self.follow();
        self.trim();
    }

    /// Lets each Delete in a zip of `rewrites`, rewrites no entry records (a save, an Undo's
    /// steps), that expects the file one read put its entries back into the file it left, then
    /// follows the recorded ones from there ([`UndoStack::follow`]).
    pub fn explain(&mut self, rewrites: &[(PathBuf, Rewrote)]) {
        for (zip, r) in rewrites {
            (self.entries.iter_mut()).for_each(|(_, e)| _ = e.explained((zip, *r)));
        }
        self.follow();
    }

    /// Moves each Delete in a zip on along the rewrites its entries record, from the file it
    /// expects to the file the write that read it left, until none moves: a chain of writes
    /// carries it along whatever order their entries were pushed in ([`crate::zipwrite::Kept`]).
    /// A Delete expecting a file no recorded write read, as one put in the zip's place, stays.
    fn follow(&mut self) {
        let mut rewrites = Vec::new();
        (self.entries.iter()).for_each(|(_, e)| e.rewrites(&mut rewrites));
        // Each pass moves a Delete one write along, and no chain is longer than every write.
        for _ in 0..=rewrites.len() {
            let mut moved = false;
            for (zip, r) in &rewrites {
                for (_, e) in self.entries.iter_mut() {
                    moved |= e.explained((zip, *r));
                }
            }
            if !moved {
                break;
            }
        }
    }

    /// [`UndoStack::push_all`] of the pictures one Rotate turned, `replaced` as
    /// [`UndoStack::follow_turns`] takes it.
    pub fn push_turned(&mut self, batch: Vec<Undoable>, replaced: &[Replaced]) {
        self.push_all(batch);
        self.follow_turns(replaced);
    }

    /// Lets each entry that names a file one of `replaced` read, or the item it landed in, take the
    /// one it left for the same item, on both lists. `replaced` is in the order the turns ran and is
    /// followed once: a later turn may leave its file on the inode an earlier one freed.
    fn follow_turns(&mut self, replaced: &[Replaced]) {
        for r in replaced {
            let mut t = Traced::new(r);
            (self.entries.iter_mut().rev()).for_each(|(_, e)| e.follow_turn(r, &mut t));
            let mut t = Traced::new(r);
            (self.redo.iter_mut().rev()).for_each(|e| e.item.follow_turn(r, &mut t));
        }
    }

    fn trim(&mut self) {
        let over = self.entries.len().saturating_sub(CAP);
        self.entries.drain(..over);
        let over = self.redo.len().saturating_sub(CAP);
        self.redo.drain(..over);
    }

    /// Drops every entry, Redo's too: an action Undo cannot reverse ran, so Undo must not reach
    /// past it.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.redo.clear();
        self.epoch += 1;
    }

    /// Push a whole operation's worth of undos as one entry ([`About::entry`]); an empty batch
    /// pushes nothing and keeps the Redo list.
    pub fn push_all(&mut self, batch: Vec<Undoable>) {
        if let Some(u) = About::default().entry(batch) {
            self.push(u);
        }
    }

    /// Drops what removing `erased` for good leaves Undo unable to replay: each entry that acts on
    /// an erased item, and every entry older than the newest of those, since Undo goes newest
    /// first and never past one it cannot reverse. The Redo list likewise; newer entries stay.
    /// Each erased path is followed back through the moves and renames newer than an entry.
    pub fn forget_erased(&mut self, erased: &[PathBuf]) {
        if let Some(i) = newest_hit(self.entries.iter().map(|(_, u)| u), erased) {
            self.entries.drain(..=i);
            self.epoch += 1;
        }
        if let Some(i) = newest_hit(self.redo.iter().map(|r| &r.item), erased) {
            self.redo.drain(..=i);
        }
    }

    /// Drop the undos that would put back an item that has left the trash from `files` (its path
    /// under `files/`), restored or deleted for good, so it is no longer there to put back; a batch
    /// keeps whatever survives.
    pub fn forget_gone(&mut self, files: &[PathBuf]) {
        let files: HashSet<&PathBuf> = files.iter().collect();
        self.retain_trash(&|t| files.contains(&t.files));
    }

    fn retain_trash(&mut self, gone: &impl Fn(&Trashed) -> bool) {
        self.entries.retain_mut(|(_, u)| u.retain_trash(gone));
        self.redo.retain_mut(|r| r.item.retain_trash(gone));
    }

    pub fn label(&self) -> Option<Label> {
        self.entries.last()?.1.label()
    }

    /// The entry Redo would take next, and the label of the entry it redoes.
    pub fn redo_head(&self) -> Option<(EntryId, Label)> {
        self.redo.last().map(|r| (r.id, r.label))
    }

    /// The copies its entries' Deletes in zips keep, which those entries own.
    fn copies(&self) -> HashSet<PathBuf> {
        let mut out = Vec::new();
        self.entries.iter().for_each(|(_, u)| u.copies(&mut out));
        out.into_iter().collect()
    }

    /// The most recent entry, off the stack. What its reversal leaves undone goes back with
    /// [`UndoStack::put_back`].
    pub fn take(&mut self) -> Option<Undo> {
        let (id, entry) = self.entries.pop()?;
        let below = self.entries.iter().map(|(e, _)| *e).collect();
        let label = entry.label();
        Some(self.taken(id, entry, below, false, label))
    }

    /// The top entry of the Redo list when it is still `id`, off the list, to reverse as an
    /// undo is ([`Undo::reverse`]). What it leaves goes back with [`UndoStack::put_back`].
    pub fn take_redo(&mut self, id: EntryId) -> Option<Undo> {
        if self.redo.last()?.id != id {
            return None;
        }
        let r = self.redo.pop()?;
        Some(self.taken(r.id, r.item, Vec::new(), true, Some(r.label)))
    }

    fn taken(
        &self,
        id: EntryId,
        entry: Undoable,
        below: Vec<EntryId>,
        redoing: bool,
        label: Option<Label>,
    ) -> Undo {
        let (mut steps, mut places) = (Vec::new(), Vec::new());
        entry.into_steps(&mut steps, &mut places);
        let from = Taken { id, epoch: self.epoch, redoing, label, actions: self.actions };
        Undo { from, steps, places: places.into(), stuck: self.stuck == Some(id), below }
    }

    /// The bin items that the entries of both lists put back.
    fn needed(&self) -> HashSet<PathBuf> {
        let mut needed = HashSet::new();
        self.entries.iter().for_each(|(_, u)| u.binned(&mut needed));
        self.redo.iter().for_each(|r| r.item.binned(&mut needed));
        needed.into_iter().map(Path::to_path_buf).collect()
    }

    /// [`UndoStack::take`] when the top entry is still `id`, the one a question asked about.
    pub fn take_entry(&mut self, id: EntryId) -> Option<Undo> {
        match self.entries.last() {
            Some((top, _)) if *top == id => self.take(),
            _ => None,
        }
    }

    /// Undo entry `id` wherever it is now, or the Redo entry on top.
    pub fn take_late(&mut self, id: EntryId) -> Option<Undo> {
        let Some(at) = self.entries.iter().position(|(e, _)| *e == id) else {
            return self.take_redo(id);
        };
        let newer = self.entries.split_off(at + 1);
        let mut undo = self.take()?;
        // As before the newer ones came, so that it leaves nothing to redo past them.
        undo.from.actions = undo.from.actions.saturating_sub(newer.len() as u64);
        self.entries.extend(newer);
        Some(undo)
    }

    /// What `undo` left once its first `done` steps were reversed ([`Undo::leftover`]), back
    /// where it was taken from ([`UndoStack::restore`]). Returns the entry put back.
    pub fn put_back(
        &mut self,
        undo: Undo,
        done: usize,
        error: Option<&io::Error>,
    ) -> Option<EntryId> {
        self.restore(undo.leftover(done, error, Vec::new(), false)?)
    }

    /// The reversal of what an undo reversed, the other way: a Redo's goes back on top of the
    /// history as the entry it redid; an Undo's goes on top of the Redo list, unless a new action
    /// came since it was taken. An Undo that leaves nothing to redo ([`Reversed::lost`]) drops the
    /// Redo list. Nothing after a [`UndoStack::clear`] or once the history started over.
    fn turn(&mut self, t: Turn) {
        let Taken { id, epoch, redoing, label, actions } = t.from;
        if (id.history, epoch) != (self.nonce, self.epoch) {
            return;
        }
        if redoing {
            let redone = t.inverses.into_iter().map(|u| u.redone_as(label));
            let label = label.filter(|l| l.is_named());
            if let Some(u) = (About { label, places: t.places }).entry(redone.collect()) {
                self.add(u);
            }
            return;
        }
        if t.lost {
            self.redo.clear();
        }
        if t.lost || actions != self.actions {
            return;
        }
        let item = About { label: None, places: t.places }.entry(t.inverses);
        if let (Some(label), Some(item)) = (label, item) {
            self.pushed += 1;
            let id = EntryId { history: self.nonce, n: self.pushed };
            self.redo.push(Redo { id, item, label });
            self.trim();
        }
    }

    /// `left` back under the entries pushed since. None when a clear, a new history or the cap, or
    /// for a Redo a new action, dropped it.
    fn restore(&mut self, left: Leftover) -> Option<EntryId> {
        let Taken { id, epoch, redoing, label, actions } = left.from;
        if (id.history, epoch) != (self.nonce, self.epoch) {
            return None;
        }
        if left.stuck || self.stuck == Some(id) {
            self.stuck = left.stuck.then_some(id);
        }
        if redoing {
            // A bin that refuses the item now refuses it at every Redo, and Redo never erases.
            if left.asked {
                return None;
            }
            // A Redo holds every other undo off, so only a new action changed the list meanwhile.
            (actions == self.actions).then_some(())?;
            self.redo.push(Redo { id, item: left.item, label: label? });
            return Some(id);
        }
        let at = match left.asked {
            true => self.entries.len(),
            false => (self.entries.iter())
                .rposition(|(e, _)| left.below.contains(e))
                .map_or(0, |i| i + 1),
        };
        self.entries.insert(at, (id, left.item));
        self.follow();
        self.trim();
        self.entries.iter().any(|(e, _)| *e == id).then_some(id)
    }

    /// The most recent entry reversed here, as a removal job reverses it: `None` when the stack is
    /// empty, else the first failure.
    #[cfg(test)]
    pub(crate) fn undo_in(
        &mut self,
        bins: Option<&trash::Bins>,
        erase: bool,
    ) -> Option<io::Result<()>> {
        let undo = self.take()?;
        Some(self.reverse_taken(undo, bins, erase))
    }

    /// [`UndoStack::undo_in`] off the Redo list.
    #[cfg(test)]
    pub(crate) fn redo_in(&mut self, bins: Option<&trash::Bins>) -> Option<io::Result<()>> {
        let undo = self.take_redo(self.redo_head()?.0)?;
        Some(self.reverse_taken(undo, bins, false))
    }

    #[cfg(test)]
    fn reverse_taken(
        &mut self,
        undo: Undo,
        bins: Option<&trash::Bins>,
        erase: bool,
    ) -> io::Result<()> {
        let (done, error, mut reversed) = undo.reverse(bins, erase);
        let (rewrote, replaced) = (reversed.rewrote.clone(), reversed.replaced.clone());
        let passed = reversed.again();
        let failed = undo.failed(done, error.as_ref(), &reversed);
        let turn = undo.turn(reversed, done);
        if let Some(left) = undo.leftover(done, error.as_ref(), passed, failed) {
            self.restore(left);
        }
        self.turn(turn);
        self.explain(&rewrote);
        self.follow_turns(&replaced);
        error.map_or(Ok(()), Err)
    }

    #[cfg(test)]
    fn undo(&mut self) -> Option<io::Result<()>> {
        self.undo_in(trash::Bins::system().as_ref(), false)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use reprisebus::testsession::TestDir as _;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn undo_dirs_name_each_folder_the_undo_touches_once() {
        let mut u = UndoStack::default();
        u.push(Undoable::New("/c/New Folder".into(), None));
        u.push_all(vec![
            Undoable::Move {
                from: "/a/x".into(),
                to: "/b/x".into(),
                listed: false,
                id: None,
                left: None,
                link: None,
            },
            Undoable::Move {
                from: "/a/y".into(),
                to: "/b/y".into(),
                listed: false,
                id: None,
                left: None,
                link: None,
            },
        ]);
        let dirs = |u: &mut UndoStack| u.take().unwrap().dirs();
        assert_eq!(dirs(&mut u), [PathBuf::from("/a"), PathBuf::from("/b")]);
        assert_eq!(dirs(&mut u), [PathBuf::from("/c")]);
    }

    #[test]
    fn undo_reverses_a_rename() {
        let t = tempfile::tempdir().unwrap();
        let from = t.path().join("old.txt");
        let to = t.path().join("new.txt");
        fs::write(&from, "hi").unwrap();
        fs::rename(&from, &to).unwrap();
        t.file(".hidden", "new.txt\n");

        let mut u = UndoStack::default();
        u.push(Undoable::Rename { from: from.clone(), to: to.clone(), id: item_id(&to) });
        assert_eq!(u.label(), Some(Label::Rename));

        u.undo().unwrap().unwrap();

        assert!(from.exists() && !to.exists());
        assert!(crate::hidden::is_listed(&from), "the old name is hidden again");
        assert_eq!(u.label(), None);
    }

    #[test]
    fn an_emptied_trash_keeps_every_undo_that_needs_none_of_its_files() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("Trash");
        let path = |n: &str| t.path().join(n);
        let trashed = |n: &str| {
            fs::write(path(n), "hi").unwrap();
            Undoable::trashed(trash::trash_in(&root, &path(n)).unwrap())
        };
        let mut u = UndoStack::default();
        u.push(Undoable::Landed(path("made.txt"), None, Label::Copy));
        u.push(trashed("a.txt"));
        fs::write(path("new.txt"), "hi").unwrap();
        u.push(Undoable::Batch(
            About::default(),
            vec![
                trashed("b.txt"),
                Undoable::Rename { from: path("old.txt"), to: path("new.txt"), id: None },
            ],
        ));
        u.push(Undoable::Batch(About::default(), vec![trashed("c.txt"), trashed("d.txt")]));

        let files = ["a.txt", "b.txt", "c.txt", "d.txt"].map(|n| root.join("files").join(n));
        u.forget_gone(&files);

        assert_eq!(u.label(), Some(Label::Rename));
        u.undo_in(None, false);
        assert_eq!(u.label(), Some(Label::Copy));
        u.undo_in(None, false);
        assert_eq!(u.label(), None);
    }

    /// Reverses the top entry as a removal job does, then makes room in the bins.
    fn reverse_shared(u: &SharedUndo, redo: bool, bins: &trash::Bins) {
        let (undo, running) = match redo {
            true => u.take_redo(u.heads().1.unwrap().0).unwrap().unwrap(),
            false => u.take().unwrap(),
        };
        let (done, error, reversed) = undo.reverse(Some(bins), false);
        assert!(error.is_none(), "{error:?}");
        let filled = reversed.filled();
        u.put_back(undo, running, done, None, reversed);
        u.make_room(bins, filled);
    }

    #[test]
    fn an_undo_makes_room_in_the_bin_but_spares_what_the_history_needs() {
        for entry in [Undoable::trashed, |b| Undoable::FromBin(b, 0o700)] {
            let t = tempfile::tempdir().unwrap();
            let mut bins = trash::Bins::new(t.path().join("Trash"), Vec::new());
            bins.policy.global.max_percent = 1;
            let cap = bins.policy.global.cap(crate::bincap::drive_size(&bins.home));
            let item = |n: &str| {
                let p = t.path().join(n);
                fs::File::create(&p).unwrap().set_len(cap * 2 / 5).unwrap();
                p
            };
            let u = SharedUndo::at(t.path().join("history"));
            let there = |n: &str| t.path().join("Trash/files").join(n).exists();
            bins.trash(&item("a"), None).unwrap();
            let b = bins.trash(&item("b"), None).unwrap();
            u.push(entry(b.clone()));
            for (n, why) in [("c", "a made room"), ("d", "Undo still needs b")] {
                let copy = item(n);
                u.push(Undoable::Landed(copy.clone(), landed(&copy), Label::Copy));
                reverse_shared(&u, false, &bins);
                assert!(!there("a") && there("b") && there(n), "{why}");
            }
            let left = u.top(|_, e| format!("{e:?}"));
            assert_eq!(left, Some(format!("{:?}", entry(b))));
        }
    }

    #[test]
    fn undo_and_redo_of_many_replaced_files_erase_none_of_them() {
        // Four files that fill the bin's limit, replaced by copies that pass it.
        let t = tempfile::tempdir().unwrap();
        let mut bins = trash::Bins::new(t.path().join("Trash"), Vec::new());
        bins.policy.global.max_percent = 1;
        let cap = (bins.policy.global).cap(crate::bincap::drive_size(&bins.home));
        let item = |n: &str, len: u64| {
            let p = t.path().join(n);
            fs::File::create(&p).unwrap().set_len(len).unwrap();
            p
        };
        let (old, new) = (cap / 4, cap / 2);
        let names = ["a", "b", "c", "d"];
        let all = |len: u64| {
            let is = |n: &&str| fs::metadata(t.path().join(n)).is_ok_and(|m| m.len() == len);
            names.iter().all(is)
        };
        bins.trash(&item("older", cap / 4), None).unwrap();
        // Bin dates hold whole seconds, and the oldest goes first.
        let info = t.path().join("Trash/info/older.trashinfo");
        let dated = fs::read_to_string(&info).unwrap();
        let head = dated.split("DeletionDate=").next().unwrap().to_string();
        fs::write(&info, head + "DeletionDate=2001-01-01T00:00:00\n").unwrap();
        let mut batch = Vec::new();
        for n in names {
            let at = item(n, old);
            let binned = bins.trash_only(&at, None).unwrap();
            item(n, new);
            batch.push(Undoable::displaced(binned, at.clone()));
            batch.push(Undoable::Landed(at.clone(), landed(&at), Label::Copy));
        }
        let u = SharedUndo::at(t.path().join("history"));
        u.push_all(batch);
        for _ in 0..2 {
            reverse_shared(&u, false, &bins);
            assert!(all(old), "every old file is back");
            assert!(!t.path().join("Trash/files/older").exists(), "it made room");
            reverse_shared(&u, true, &bins);
            assert!(all(new), "every new file again");
        }
    }

    #[test]
    fn undo_of_a_rename_through_a_name_in_between_goes_on_from_there_once_the_old_one_is_free() {
        // a.jpg became A.jpg, then another program saved a file of its own as a.jpg.
        for retry in [true, false] {
            let t = tempfile::tempdir().unwrap();
            let p = |n: &str| t.path().join(n);
            fs::write(p("a.jpg"), "A").unwrap();
            let steps = [("a.jpg", "a (2).jpg"), ("a (2).jpg", "A.jpg")];
            let renamed = steps.map(|(from, to)| {
                fs::rename(p(from), p(to)).unwrap();
                Undoable::Rename { from: p(from), to: p(to), id: item_id(&p(to)) }
            });
            let mut u = UndoStack::default();
            u.push_all(renamed.into());
            fs::write(p("a.jpg"), "C").unwrap();
            let there = || {
                let names = fs::read_dir(t.path()).unwrap().map(|e| e.unwrap().file_name());
                let mut all: Vec<_> = names
                    .map(|n| n.into_string().unwrap())
                    .map(|n| n.clone() + "=" + &fs::read_to_string(p(&n)).unwrap())
                    .collect();
                all.sort();
                all
            };
            u.undo_in(None, false).unwrap().unwrap();
            assert_eq!(there(), ["a (2).jpg=A", "a.jpg=C"]);
            if retry {
                fs::remove_file(p("a.jpg")).unwrap();
                u.undo_in(None, false).unwrap().unwrap();
                assert_eq!(there(), ["a.jpg=A"]);
            } else {
                u.redo_in(None).unwrap().unwrap();
                assert_eq!(there(), ["A.jpg=A", "a.jpg=C"]);
            }
        }
    }

    #[test]
    fn undo_of_swapped_names_says_which_file_stays_by_the_name_it_had() {
        // What another program did to `a`, then what stands there after the Undo.
        let gone: fn(&Path) = |a| fs::remove_file(a).unwrap();
        let another: fn(&Path) = |a| {
            fs::write(a.with_file_name("c"), "C").unwrap();
            fs::rename(a.with_file_name("c"), a).unwrap();
        };
        let between: fn(&Path) = |a| fs::write(a.with_file_name("a (2)"), "C").unwrap();
        for (change, there, named) in [
            (gone, Some("A"), &["a: "][..]),
            (another, Some("C"), &["a: ", "b is now a (2): "]),
            (between, None, &["b: ", "a is now b (2): "]),
        ] {
            let t = tempfile::tempdir().unwrap();
            let p = |n: &str| t.path().join(n);
            let steps = [("a", "a (2)"), ("b", "b (2)"), ("a (2)", "b"), ("b (2)", "a")];
            fs::write(p("a"), "A").unwrap();
            fs::write(p("b"), "B").unwrap();
            let renamed = steps.map(|(from, to)| {
                fs::rename(p(from), p(to)).unwrap();
                Undoable::Rename { from: p(from), to: p(to), id: item_id(&p(to)) }
            });
            let mut u = UndoStack::default();
            u.push_all(renamed.into());
            change(&p("a"));
            let undo = u.take().unwrap();
            assert_eq!(undo.amid(), [false, true, true, true]);
            let (done, error, reversed) = undo.reverse(None, false);
            assert!(done == 4 && error.is_none());
            assert_eq!(fs::read_to_string(p("a")).ok().as_deref(), there);
            let folder = t.path().file_name().unwrap().to_string_lossy();
            let said: Vec<_> = reversed.passed.iter().map(|p| p.line.as_str()).collect();
            assert_eq!(said.len(), named.len(), "{said:?}");
            for (line, name) in said.iter().zip(named) {
                assert!(line.starts_with(&format!("{folder}/{name}")), "{said:?}");
            }
        }
    }

    /// The history with the replace of `a` and `b` as its entry, and what `fails` did to the
    /// record of the old `b`.
    fn replaced_two(fails: fn(&Path)) -> (tempfile::TempDir, trash::Bins, SharedUndo) {
        let t = tempfile::tempdir().unwrap();
        let bins = trash::Bins::new(t.path().join("Trash"), Vec::new());
        fs::create_dir_all(t.path().join("src")).unwrap();
        let mut batch = Vec::new();
        for n in ["a", "b"] {
            let (from, at) = (t.path().join("src").join(n), t.path().join(n));
            fs::write(&at, "old").unwrap();
            let old = bins.trash_only(&at, None).unwrap();
            fs::write(&at, "new").unwrap();
            if n == "b" {
                fails(&old.info);
            }
            let id = item_id(&at);
            batch.push(Undoable::displaced(old, at.clone()));
            batch.push(Undoable::Move { from, to: at, listed: false, id, left: None, link: None });
        }
        let u = SharedUndo::at(t.path().join("reprise-undo"));
        u.push_all(batch);
        (t, bins, u)
    }

    /// Undoes the top entry of `steps` steps, which names one file and leaves the new `b`.
    fn undo_naming_one(u: &SharedUndo, bins: &trash::Bins, steps: usize) -> String {
        let (undo, running) = u.take().unwrap();
        assert_eq!(undo.steps().len(), steps);
        let (done, error, reversed) = undo.reverse(Some(bins), false);
        assert!(done == steps && error.is_none(), "{error:?}");
        let said: Vec<_> = reversed.passed.iter().map(|p| p.line.clone()).collect();
        u.put_back(undo, running, done, None, reversed);
        let [said] = said.try_into().unwrap();
        said
    }

    #[test]
    fn an_undo_killed_once_the_new_file_went_puts_the_one_it_replaced_back() {
        let t = tempfile::tempdir().unwrap();
        let bins = trash::Bins::new(t.path().join("Trash"), Vec::new());
        let at = t.file("a", "old");
        let old = bins.trash_only(&at, None).unwrap();
        fs::write(&at, "new").unwrap();
        let copied = Undoable::Landed(at.clone(), landed(&at), Label::Copy);
        let u = SharedUndo::at(t.path().join("history"));
        u.push_all(vec![Undoable::displaced(old, at.clone()), copied]);
        let (undo, running) = u.take().unwrap();
        undo.run(false)[0].reverse(Some(&bins), &mut Reversed::default()).unwrap();
        // As its process ends.
        drop((undo, running));
        assert!(!at.exists());
        reverse_shared(&u, false, &bins);
        assert_eq!(fs::read_to_string(&at).unwrap(), "old");
    }

    #[test]
    fn an_undo_that_the_bin_fails_again_and_again_names_a_file_once_and_keeps_its_entry() {
        // As an I/O error does, which another try may get past.
        let (t, bins, u) = replaced_two(|info| {
            fs::remove_file(info).unwrap();
            fs::create_dir(info).unwrap();
        });
        for steps in [4, 2, 2] {
            undo_naming_one(&u, &bins, steps);
            assert_eq!(fs::read_to_string(t.path().join("b")).unwrap(), "new");
        }
        assert_eq!(fs::read_to_string(t.path().join("a")).unwrap(), "old");
    }

    #[test]
    fn an_undo_past_an_empty_or_missing_record_names_the_file_and_frees_the_action_before() {
        // As a drive that went away leaves it.
        let fails: [fn(&Path); 2] =
            [|info| fs::write(info, "").unwrap(), |info| fs::remove_file(info).unwrap()];
        for fails in fails {
            let (t, bins, u) = replaced_two(fails);
            let said = undo_naming_one(&u, &bins, 4);
            assert!(said.contains("record of where it came from"), "{said}");
            assert_eq!(fs::read_to_string(t.path().join("a")).unwrap(), "old");
            assert_eq!(fs::read_to_string(t.path().join("b")).unwrap(), "new");
            assert_eq!(t.path().join("Trash/files").read_dir().unwrap().count(), 1);
            assert_eq!(u.label(), None, "no later Undo meets it");
        }
    }

    #[test]
    fn what_an_undo_put_back_counts_a_file_and_the_one_it_replaced_once() {
        let t = tempfile::tempdir().unwrap();
        let bins = trash::Bins::new(t.path().join("Trash"), Vec::new());
        let mut batch = vec![Undoable::Emptied(t.path().join("src"), 0o755)];
        for n in ["a", "b", "c"] {
            let at = t.path().join(n);
            fs::write(&at, "old").unwrap();
            let old = bins.trash_only(&at, None).unwrap();
            batch.push(Undoable::displaced(old, at.clone()));
            batch.push(Undoable::Landed(at, None, Label::Copy));
        }
        let mut u = UndoStack::default();
        u.push_all(batch);
        let undo = u.take().unwrap();
        let p = |n: &str| t.path().join(n);
        assert_eq!(undo.went_back(7, &[]), [p("c"), p("b"), p("a")]);
        assert_eq!(undo.went_back(7, &[2]), [p("c"), p("a")]);
        assert!(undo.went_back(0, &[]).is_empty());
    }

    #[test]
    fn undo_leaves_a_new_file_whose_old_one_the_bin_lost_and_says_so() {
        for emptied in [false, true] {
            let t = tempfile::tempdir().unwrap();
            let bins = trash::Bins::new(t.path().join("Trash"), Vec::new());
            fs::create_dir_all(t.path().join("src")).unwrap();
            fs::create_dir_all(t.path().join("dest")).unwrap();
            let read = |n: &str| fs::read_to_string(t.path().join(n)).unwrap_or_default();
            let mut batch = Vec::new();
            let mut files = Vec::new();
            for (n, moved) in [("a", true), ("b", false), ("c", true)] {
                let at = t.path().join("dest").join(n);
                fs::write(&at, "old").unwrap();
                let old = bins.trash_only(&at, None).unwrap();
                files.push(old.clone());
                fs::write(&at, "new").unwrap();
                batch.push(Undoable::displaced(old, at.clone()));
                batch.push(match moved {
                    true => Undoable::Move {
                        from: t.path().join("src").join(n),
                        to: at.clone(),
                        listed: false,
                        id: item_id(&at),
                        left: None,
                        link: None,
                    },
                    false => Undoable::Landed(at.clone(), landed(&at), Label::Copy),
                });
            }
            let mut u = UndoStack::default();
            u.push_all(batch);
            if emptied {
                trash::empty_in(&bins.home).unwrap();
                let gone: Vec<_> = files.iter().map(|t| t.files.clone()).collect();
                u.forget_gone(&gone);
            } else {
                for lost in &files[..2] {
                    trash::erase_trashed(&lost.files, Some(lost)).unwrap();
                }
                let lost: Vec<_> = files[..2].iter().map(|t| t.files.clone()).collect();
                u.forget_gone(&lost);
            }
            let (done, error, reversed) = u.take().unwrap().reverse(Some(&bins), false);
            assert!(done == 6 && error.is_none(), "{error:?}");
            assert_eq!([read("dest/a"), read("dest/b")], ["new", "new"], "they stay");
            let stays =
                |n: &str| format!("dest/{n}: the file it replaced is no longer in the Recycle Bin");
            let said: Vec<_> = reversed.passed.iter().map(|p| p.line.clone()).collect();
            if emptied {
                assert_eq!(said, [stays("c"), stays("b"), stays("a")]);
                assert_eq!((read("src/c"), read("dest/c")), ("".into(), "new".into()));
            } else {
                assert_eq!(said, [stays("b"), stays("a")]);
                assert_eq!((read("src/c"), read("dest/c")), ("new".into(), "old".into()));
            }
        }
    }

    #[test]
    fn an_erased_item_drops_its_entries_and_the_older_ones_and_keeps_the_newer() {
        let p = |n: &str| PathBuf::from("/home/u").join(n);
        let renamed =
            |from: &str, to: &str| Undoable::Rename { from: p(from), to: p(to), id: None };
        let mut u = UndoStack::default();
        u.push(renamed("old.txt", "older.txt"));
        u.push(Undoable::Landed(p("Sub/big.bin"), None, Label::Copy));
        u.push(renamed("a.txt", "b.txt"));
        u.forget_erased(&[p("Sub")]);
        let left: Vec<_> = u.entries.iter().map(|(_, e)| e.label()).collect();
        assert_eq!(left, [Some(Label::Rename)]);
        assert!(matches!(&u.entries[0].1, Undoable::Rename { to, .. } if *to == p("b.txt")));

        u.forget_erased(&[p("elsewhere.log")]);
        assert_eq!(u.entries.len(), 1, "an erase no entry touches drops nothing");
    }

    #[test]
    fn an_erase_inside_a_renamed_folder_keeps_the_rename_and_what_came_before() {
        let p = |n: &str| PathBuf::from("/home/u").join(n);
        let mut u = UndoStack::default();
        u.push(Undoable::Landed(p("Proj/old.txt"), None, Label::Copy));
        u.push(Undoable::Rename { from: p("Proj"), to: p("Proj2"), id: None });
        u.forget_erased(&[p("Proj2/build.log")]);
        assert_eq!(u.entries.len(), 2, "the folder still moves back");

        u.forget_erased(&[p("Proj2/old.txt")]);
        assert_eq!(u.entries.len(), 1, "the copy, as it was named before the rename, goes");
        u.forget_erased(&[p("Proj2")]);
        assert!(u.entries.is_empty());
    }

    #[test]
    fn an_erase_follows_the_redo_list_through_a_folder_rename() {
        let t = tempfile::tempdir().unwrap();
        let p = |n: &str| t.path().join(n);
        fs::create_dir(p("Proj2")).unwrap();
        fs::write(p("Proj2/b"), "b").unwrap();
        let mut u = UndoStack::default();
        u.push(Undoable::Rename { from: p("Proj"), to: p("Proj2"), id: item_id(&p("Proj2")) });
        u.push(Undoable::Rename {
            from: p("Proj2/a"),
            to: p("Proj2/b"),
            id: item_id(&p("Proj2/b")),
        });
        u.undo().unwrap().unwrap();
        u.undo().unwrap().unwrap();
        assert!(p("Proj/a").exists());
        u.forget_erased(&[p("Proj/a")]);
        let left: Vec<_> = u.redo.iter().map(|r| r.item.restores()).collect();
        assert_eq!(
            left,
            [vec![p("Proj2").as_path()]],
            "the folder's Redo stays, the inner rename's goes"
        );
    }

    #[test]
    fn an_erase_follows_back_through_a_move_and_a_batch_in_reverse() {
        let p = |n: &str| PathBuf::from("/home/u").join(n);
        let mut u = UndoStack::default();
        u.push(Undoable::Landed(p("A/x"), None, Label::Copy));
        u.push(Undoable::Batch(
            About::default(),
            vec![
                Undoable::Rename { from: p("A"), to: p("B"), id: None },
                Undoable::Rename { from: p("B/x"), to: p("B/y"), id: None },
            ],
        ));
        u.push(Undoable::Move {
            from: p("B"),
            to: p("Away/B"),
            listed: false,
            id: None,
            left: None,
            link: None,
        });
        u.forget_erased(&[p("Away/B/z")]);
        assert_eq!(u.entries.len(), 3, "nothing acts on z");
        u.forget_erased(&[p("Away/B/y/f")]);
        assert_eq!(
            u.entries.len(),
            2,
            "f, followed back last rename first, was A/x/f, inside the copy"
        );
        u.forget_erased(&[p("Away/B/y")]);
        assert_eq!(u.entries.len(), 1, "y is the batch's own rename");
    }

    #[test]
    fn an_erase_of_thousands_looks_through_a_batch_of_thousands_at_once() {
        let p = |n: String| PathBuf::from("/home/u").join(n);
        let renamed =
            |i| Undoable::Rename { from: p(format!("{i}")), to: p(format!("new {i}")), id: None };
        let mut u = UndoStack::default();
        u.push_all((0..5_000).map(renamed).collect());
        let erased: Vec<_> = (0..5_000).map(|i| p(format!("new {i}/f"))).collect();
        let begun = reprisebus::testbus::thread_cpu_time();
        u.forget_erased(&erased);
        let took = reprisebus::testbus::thread_cpu_time() - begun;
        assert!(took < std::time::Duration::from_secs(1), "{took:?} of CPU");
        assert_eq!(u.entries.len(), 1);
    }

    #[test]
    fn an_erase_drops_the_redo_entries_that_reach_it_and_the_older_ones() {
        let t = tempfile::tempdir().unwrap();
        let p = |n: &str| t.path().join(n);
        let mut u = UndoStack::default();
        for (from, to) in [("a", "b"), ("c", "d"), ("e", "f")] {
            fs::write(p(to), to).unwrap();
            u.push(Undoable::Rename { from: p(from), to: p(to), id: item_id(&p(to)) });
        }
        for _ in 0..3 {
            u.undo().unwrap().unwrap();
        }
        assert_eq!(u.redo.len(), 3);
        u.forget_erased(&[p("c")]);
        let left: Vec<_> = u.redo.iter().map(|r| r.item.restores()).collect();
        assert_eq!(left, [vec![p("b").as_path()]], "the Redo that runs before c's stays");
    }

    #[test]
    fn forget_gone_drops_only_the_items_that_left_the_trash() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("Trash");
        let path = |n: &str| t.path().join(n);
        for n in ["a.txt", "b.txt"] {
            fs::write(path(n), n).unwrap();
        }
        let a = trash::trash_in(&root, &path("a.txt")).unwrap();
        let b = trash::trash_in(&root, &path("b.txt")).unwrap();
        let restored = a.files.clone();
        let mut u = UndoStack::default();
        u.push(Undoable::Batch(About::default(), vec![Undoable::trashed(a), Undoable::trashed(b)]));

        trash::restore_free(&trash::trashed(&restored).unwrap(), None).unwrap();
        u.forget_gone(&[restored]);

        u.undo_in(None, false).unwrap().unwrap();
        assert_eq!(fs::read_to_string(path("b.txt")).unwrap(), "b.txt");
        assert_eq!(u.label(), None);
    }

    /// `proj` moved to `moved` with `kept.txt` left at the source, and the Undo that records it.
    fn part_moved(t: &Path) -> (PathBuf, PathBuf, Undoable) {
        let (from, to) = (t.join("proj"), t.join("moved"));
        fs::create_dir_all(from.join("sub")).unwrap();
        fs::create_dir_all(to.join("sub")).unwrap();
        from.file("kept.txt", "kept");
        from.file("sub/stays.txt", "stays");
        to.file("a.txt", "a");
        to.file("sub/b.txt", "b");
        let undo = Undoable::Move {
            from: from.clone(),
            to: to.clone(),
            listed: false,
            id: item_id(&to),
            left: file_id(&from),
            link: None,
        };
        (from, to, undo)
    }

    fn tree(dir: &Path) -> Vec<String> {
        let mut out: Vec<String> = walk_names(dir, Path::new(""));
        out.sort();
        out
    }

    /// The next Undo of `undos`, or with `redo` its Redo, while a link to `away` stands in place of
    /// `folder`: it says so and touches nothing, and works once the folder is back.
    pub(crate) fn turned_past_a_link(
        (undos, redo): (&SharedUndo, bool),
        bins: &trash::Bins,
        (folder, away): (&Path, &Path),
    ) {
        let turn = || {
            let head = undos.heads().1;
            let taken = match redo {
                true => undos.take_redo(head.expect("a Redo").0).unwrap(),
                false => undos.take(),
            };
            let (undo, running) = taken.expect("an entry");
            let (done, error, reversed) = undo.reverse(Some(bins), false);
            let told = reversed.unmerged_box(error.as_ref()).map(|(_, text)| text.text);
            undos.put_back(undo, running, done, error.as_ref(), reversed);
            error.map(|e| e.to_string()).or(told).unwrap_or_default()
        };
        let aside = folder.with_extension("aside");
        let there = [folder, away].map(tree);
        fs::rename(folder, &aside).unwrap();
        std::os::unix::fs::symlink(away, folder).unwrap();
        let told = turn();
        assert_eq!([&*aside, away].map(tree), there, "{folder:?}, redo {redo}: {told}");
        let named = || told.lines().filter(|l| l.contains("a link took the place"));
        assert!(named().next().is_some(), "{folder:?}, redo {redo}: {told:?}");
        let once: BTreeSet<_> = named().collect();
        assert_eq!(once.len(), named().count(), "{folder:?}, redo {redo}: {told:?}");
        fs::remove_file(folder).unwrap();
        fs::rename(&aside, folder).unwrap();
        assert_eq!(turn(), "", "{folder:?}, redo {redo}");
    }

    fn walk_names(dir: &Path, under: &Path) -> Vec<String> {
        let mut out = Vec::new();
        for e in fs::read_dir(dir).unwrap() {
            let e = e.unwrap();
            let rel = under.join(e.file_name());
            if e.file_type().unwrap().is_dir() {
                out.extend(walk_names(&e.path(), &rel));
            }
            out.push(rel.to_string_lossy().into_owned());
        }
        out
    }

    #[test]
    fn undo_takes_an_unchanged_folder_that_landed_read_only_and_redo_brings_it_back_so() {
        for label in [Label::Extract, Label::Copy] {
            let t = tempfile::tempdir().unwrap();
            let bins = trash::Bins::new(t.path().join("Trash"), Vec::new());
            let (ro, binned) = (t.folder("ro"), t.path().join("Trash/files/ro"));
            ro.file("a.txt", "a");
            let chmod = |mode| fs::set_permissions(&ro, fs::Permissions::from_mode(mode)).unwrap();
            let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
            chmod(0o500);
            let mut u = UndoStack::default();
            u.push(Undoable::Landed(ro.clone(), landed(&ro), label));
            u.undo_in(None, false).unwrap().unwrap_err();
            assert_eq!(mode(&ro), 0o500, "no bin took it");
            for _ in 0..2 {
                u.undo_in(Some(&bins), false).unwrap().unwrap();
                assert!(!ro.exists());
                assert_eq!(mode(&binned), 0o700, "a Restore can take it out");
                u.redo_in(Some(&bins)).unwrap().unwrap();
                assert_eq!(mode(&ro), 0o500);
            }
            chmod(0o700);
            ro.file("b.txt", "b");
            chmod(0o500);
            let refused = u.undo_in(Some(&bins), false).unwrap().unwrap_err();
            assert!(refused.to_string().contains("has changed since"), "{refused}");
            assert_eq!(mode(&ro), 0o500);
            chmod(0o700);
        }
    }

    #[test]
    fn undo_of_a_delete_that_restores_only_part_leaves_nothing_to_redo() {
        let t = tempfile::tempdir().unwrap();
        let src = t.folder("proj");
        src.file("notes.txt", "old");
        src.file("other.txt", "x");
        let item = trash::trash_in(&t.path().join("Trash"), &src).unwrap();
        let path = item.files.join("notes.txt");
        crate::ops::IN_FLUSH.set(Some(Box::new(move || {
            fs::write(&path, "newer and longer").unwrap();
        })));
        let mut out = Reversed::default();
        trash::CROSS_MOUNTS.set(true);
        let reversed = Undoable::trashed(item).reverse(None, &[], false, Since::Copied, &mut out);
        trash::CROSS_MOUNTS.set(false);
        reversed.unwrap();
        assert!(t.path().join("proj/other.txt").exists());
        assert_eq!(out.unmerged.len(), 1, "a box names what stayed");
        assert!(out.lost && out.inverses.is_empty());
    }

    #[test]
    fn undo_of_a_move_that_left_part_of_its_folder_merges_the_rest_back_into_it() {
        let t = tempfile::tempdir().unwrap();
        let (from, to, undo) = part_moved(t.path());
        let mut out = Reversed::default();
        undo.reverse(None, &[], false, Since::Copied, &mut out).unwrap();
        assert_eq!(tree(&from), ["a.txt", "kept.txt", "sub", "sub/b.txt", "sub/stays.txt"]);
        assert!(!to.exists());
        assert!(out.lost && out.inverses.is_empty(), "nothing to redo");
    }

    #[test]
    fn an_undo_of_a_move_that_fails_names_the_item() {
        let t = tempfile::tempdir().unwrap();
        let (_, to, part) = part_moved(t.path());
        let whole = Undoable::Move {
            from: t.path().join("back"),
            to: to.clone(),
            listed: false,
            id: item_id(&to),
            left: None,
            link: None,
        };
        fs::set_permissions(&to, fs::Permissions::from_mode(0o555)).unwrap();
        trash::CROSS_MOUNTS.set(true);
        let undone = [part, whole]
            .map(|u| u.reverse(None, &[], false, Since::Copied, &mut Reversed::default()));
        trash::CROSS_MOUNTS.set(false);
        fs::set_permissions(&to, fs::Permissions::from_mode(0o755)).unwrap();
        for failed in undone {
            let e = failed.unwrap_err();
            assert_eq!(e.kind(), io::ErrorKind::PermissionDenied);
            assert!(e.to_string().starts_with("moved: What is in a read-only folder"), "{e}");
        }
    }

    #[test]
    fn undo_of_a_part_move_keeps_both_files_where_a_name_is_taken_and_says_so() {
        let t = tempfile::tempdir().unwrap();
        let (from, to, undo) = part_moved(t.path());
        from.file("a.txt", "newer");
        let mut out = Reversed::default();
        undo.reverse(None, &[], false, Since::Copied, &mut out).unwrap();
        assert_eq!(fs::read_to_string(from.join("a.txt")).unwrap(), "newer");
        assert_eq!(fs::read_to_string(to.join("a.txt")).unwrap(), "a");
        assert_eq!(tree(&to), ["a.txt"], "the rest went back");
        assert!(from.join("sub/b.txt").exists());
        assert!(out.lost, "nothing to redo");
        let (title, text) = out.unmerged_box(None).expect("a box names what stayed");
        assert_eq!(title, "Some Items Were Not Put Back");
        let kept = t.path().display();
        assert!(
            text.starts_with(&format!(
                "Undo put the moved items back in {}, except these, which stay in {kept}:",
                from.display()
            )),
            "{text}"
        );
        assert!(
            text.ends_with("\n\nmoved/a.txt (an item of that name is there already)"),
            "{text}"
        );
    }

    #[test]
    fn the_box_of_a_part_undo_writes_a_names_control_characters_out() {
        let stayed = crate::ops::LeftOut::taken(["x\ny".into()]);
        let text = unmerged_text(Path::new("/a/b\nc"), Path::new("/m/d\ne"), &stayed);
        assert!(text.contains(" in /a/b\\u{a}c, except"), "{text}");
        assert!(
            text.ends_with("\n\nd\\u{a}e/x\\u{a}y (an item of that name is there already)"),
            "{text}"
        );
    }

    #[test]
    fn a_part_undo_of_a_move_takes_its_entry_and_leaves_nothing_to_redo() {
        let t = tempfile::tempdir().unwrap();
        let (from, _, undo) = part_moved(t.path());
        from.file("a.txt", "newer");
        let mut u = UndoStack::default();
        u.push(undo);
        u.undo().unwrap().unwrap();
        assert!(u.undo().is_none());
        assert!(u.redo_head().is_none());
    }

    #[test]
    fn undo_of_a_part_move_refuses_another_folder_at_the_source_and_moves_nothing() {
        let t = tempfile::tempdir().unwrap();
        let (from, to, undo) = part_moved(t.path());
        fs::rename(&from, t.path().join("away")).unwrap();
        fs::create_dir(&from).unwrap();
        let e =
            undo.reverse(None, &[], false, Since::Copied, &mut Reversed::default()).unwrap_err();
        assert!(e.to_string().contains("a different item"), "{e}");
        assert_eq!(tree(&to), ["a.txt", "sub", "sub/b.txt"]);
        assert!(tree(&from).is_empty());
    }

    #[test]
    fn undo_of_a_part_move_whose_remainder_is_gone_moves_the_folder_back() {
        let t = tempfile::tempdir().unwrap();
        let (from, to, undo) = part_moved(t.path());
        fs::remove_dir_all(&from).unwrap();
        undo.reverse(None, &[], false, Since::Copied, &mut Reversed::default()).unwrap();
        assert_eq!(tree(&from), ["a.txt", "sub", "sub/b.txt"]);
        assert!(!to.exists());
    }

    #[test]
    fn undo_of_a_move_refuses_an_item_gone_or_replaced_at_its_destination() {
        let t = tempfile::tempdir().unwrap();
        let (from, to) = (t.path().join("a.txt"), t.path().join("b.txt"));
        fs::write(&to, "moved").unwrap();
        let mut u = UndoStack::default();
        let moved = Undoable::Move {
            from: from.clone(),
            to: to.clone(),
            listed: false,
            id: item_id(&to),
            left: None,
            link: None,
        };
        fs::rename(&to, t.path().join("c.txt")).unwrap();
        u.push(moved.clone());
        let err = u.undo().unwrap().unwrap_err();
        assert_eq!(err.to_string(), "'b.txt' was moved or deleted since");

        fs::write(&to, "saved by another program").unwrap();
        u.push(moved);
        let err = u.undo().unwrap().unwrap_err();
        assert_eq!(err.to_string(), "a different item has the name 'b.txt' now");
        assert!(!from.exists());
        assert_eq!(fs::read_to_string(&to).unwrap(), "saved by another program");
    }

    #[test]
    fn undo_of_a_copy_never_erases_a_different_item_that_took_its_path() {
        let t = tempfile::tempdir().unwrap();
        let copy = t.file("copy.txt", "copied");
        let mut u = UndoStack::default();
        u.push(Undoable::Landed(copy.clone(), landed(&copy), Label::Copy));
        // Kept under another name so the new file can't reuse the copy's inode.
        fs::rename(&copy, t.path().join("old.txt")).unwrap();
        fs::write(&copy, "saved by another program").unwrap();

        let err = u.undo_in(None, true).unwrap().unwrap_err();

        assert_eq!(err.kind(), io::ErrorKind::NotFound);
        assert_eq!(fs::read_to_string(&copy).unwrap(), "saved by another program");
    }

    #[test]
    fn undo_of_a_copy_whose_landing_could_not_be_read_touches_nothing() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("Photos");
        let locked = dir.folder("locked");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        let landing = landed(&dir);
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(landing, None, "a folder in it could not be read");
        fs::rename(&dir, t.path().join("Moved")).unwrap();
        fs::write(&dir, "saved by another program").unwrap();
        let mut bins = trash::Bins::new(t.path().join("Trash"), Vec::new());
        bins.policy.global.remove_immediately = true;
        let mut u = UndoStack::default();
        u.push(Undoable::Landed(dir.clone(), None, Label::Copy));

        let err = u.undo_in(Some(&bins), true).unwrap().unwrap_err();

        assert_eq!(
            err.to_string(),
            "'Photos' could not be read when it was copied, so it may have changed since"
        );
        assert_eq!(fs::read_to_string(&dir).unwrap(), "saved by another program");
        assert_eq!(u.label(), None);
    }

    #[test]
    fn undo_of_a_trash_removes_only_the_record_its_bin_holds() {
        let t = tempfile::tempdir().unwrap();
        let src = t.file("x.txt", "hi");
        let trashed = trash::trash_in(&t.path().join("Trash"), &src).unwrap();
        let other = t.file("other.txt", "keep");
        let mut u = UndoStack::default();
        u.push(Undoable::trashed(Trashed { info: other.clone(), ..trashed.clone() }));

        u.undo().unwrap().unwrap();

        assert_eq!(fs::read_to_string(&src).unwrap(), "hi");
        assert_eq!(fs::read_to_string(&other).unwrap(), "keep");
        assert!(!trashed.info.exists());
    }

    #[test]
    fn undo_of_a_trash_refuses_a_different_item_in_its_bin_slot() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("Trash");
        let (x, y) = (t.path().join("x"), t.path().join("y"));
        for d in [&x, &y] {
            d.file("a.txt", d.to_string_lossy().as_bytes());
        }
        let first = trash::trash_in(&root, &x.join("a.txt")).unwrap();
        trash::restore(&first).unwrap();
        fs::remove_file(x.join("a.txt")).unwrap();
        let second = trash::trash_in(&root, &y.join("a.txt")).unwrap();
        assert_eq!(second.files, first.files, "the slot was free again");

        let mut u = UndoStack::default();
        u.push(Undoable::trashed(first));
        let err = u.undo().unwrap().unwrap_err();

        assert_eq!(err.kind(), io::ErrorKind::NotFound);
        assert!(!x.join("a.txt").exists() && second.files.exists());
    }

    #[test]
    fn undo_of_rename_fails_without_clobbering_a_name_taken_since() {
        let t = tempfile::tempdir().unwrap();
        let from = t.path().join("old.txt");
        let to = t.path().join("new.txt");
        fs::write(&from, "hi").unwrap();
        fs::rename(&from, &to).unwrap();
        fs::write(&from, "new file landed here").unwrap();

        let mut u = UndoStack::default();
        u.push(Undoable::Rename { from: from.clone(), to: to.clone(), id: item_id(&to) });

        let err = u.undo().unwrap().unwrap_err();

        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read_to_string(&from).unwrap(), "new file landed here");
        assert_eq!(fs::read_to_string(&to).unwrap(), "hi");
    }

    #[test]
    fn undo_of_rename_refuses_a_different_file_that_took_the_new_name() {
        let t = tempfile::tempdir().unwrap();
        let from = t.path().join("a.txt");
        let to = t.path().join("b.txt");
        fs::write(&from, "renamed").unwrap();
        fs::rename(&from, &to).unwrap();
        let mut u = UndoStack::default();
        u.push(Undoable::Rename { from: from.clone(), to: to.clone(), id: item_id(&to) });
        fs::rename(&to, t.path().join("c.txt")).unwrap();
        fs::write(&to, "saved by another program").unwrap();

        let err = u.undo().unwrap().unwrap_err();

        assert_eq!(err.kind(), io::ErrorKind::NotFound);
        assert!(!from.exists());
        assert_eq!(fs::read_to_string(&to).unwrap(), "saved by another program");
        assert_eq!(u.label(), None);
    }

    #[test]
    fn an_undo_tells_another_file_from_a_drive_that_was_unplugged() {
        if !reprisebus::testsession::alone_with_mounts() {
            return;
        }
        let stick = crate::testfs::stick();
        let copy = stick.join("a.txt");
        let back = "umount -l /run/media/u/STICK; mount -t tmpfs none /run/media/u/STICK";
        for (since, why) in [
            ("mv $1 $1.old", "a different item has the name 'a.txt' now"),
            (back, "the drive STICK was unplugged since"),
        ] {
            fs::write(&copy, "copied").unwrap();
            let mut u = UndoStack::default();
            u.push(Undoable::Landed(copy.clone(), landed(&copy), Label::Copy));
            crate::testfs::sh(&since.replace("$1", copy.to_str().unwrap()));
            fs::write(&copy, "copied").unwrap();
            let asks = u.entries.last().unwrap().1.landed_copies().len();
            assert_eq!(asks, usize::from(since != back), "{since}");
            assert_eq!(u.undo().unwrap().unwrap_err().to_string(), why);
            assert!(copy.exists());
        }
    }

    #[test]
    fn a_drive_that_numbers_files_anew_keeps_their_undos_but_not_those_of_files_made_anew() {
        let of_file = |mut u: Undoable, change: fn(&mut FileId)| {
            change(match &mut u {
                Undoable::Move { id, .. } | Undoable::Rename { id, .. } | Undoable::New(_, id) => {
                    &mut id.as_mut().unwrap().file
                }
                Undoable::Landed(_, l, Label::Copy) => &mut l.as_mut().unwrap().id,
                u => panic!("{u:?}"),
            });
            u
        };
        let renumbered = |u| of_file(u, |file| file.1 ^= 1 << 40);
        for (fs, known) in [(0x4d44, true), (0x2011_bab0, true), (0xef53, false)] {
            let t = tempfile::tempdir().unwrap();
            let bins = trash::Bins::new(t.path().join("Trash"), Vec::new());
            let p = |n: &str| t.path().join(n);
            fs::create_dir(p("copied")).unwrap();
            fs::create_dir(p("filled")).unwrap();
            for n in ["copied/a", "copy", "moved", "renamed", "new"] {
                fs::write(p(n), n).unwrap();
            }
            let steps = [
                Undoable::Landed(p("copied"), landed(&p("copied")), Label::Copy),
                Undoable::Landed(p("copy"), landed(&p("copy")), Label::Copy),
                Undoable::Move {
                    from: p("m"),
                    to: p("moved"),
                    listed: false,
                    id: item_id(&p("moved")),
                    left: None,
                    link: None,
                },
                Undoable::Rename { from: p("r"), to: p("renamed"), id: item_id(&p("renamed")) },
                Undoable::New(p("new"), item_id(&p("new"))),
                Undoable::Rename { from: p("f"), to: p("filled"), id: item_id(&p("filled")) },
            ];
            // exFAT gives a folder that something is renamed into another birth time.
            let born = |n: &str| fs::metadata(p(n)).unwrap().created().unwrap();
            let last = born("new");
            while born("filled") <= last {
                fs::remove_dir(p("filled")).unwrap();
                fs::create_dir(p("filled")).unwrap();
            }
            let undone = |step: Undoable| {
                let mut u = UndoStack::default();
                u.push(step);
                crate::ops::FS_TYPE.set(Some(fs));
                let undone = u.undo_in(Some(&bins), false).unwrap();
                crate::ops::FS_TYPE.set(None);
                undone
            };
            crate::testfs::renumber(&p("copied/a"));
            for step in steps.clone() {
                undone(of_file(step.clone(), |file| file.0 ^= 1)).expect_err("another drive");
                let undone = undone(renumbered(step.clone()));
                assert_eq!(undone.is_ok(), known, "{fs:x} {step:?}: {undone:?}");
            }
            if known {
                ["m", "r"].iter().for_each(|n| fs::remove_file(p(n)).unwrap());
                fs::remove_dir(p("f")).unwrap();
                // What an undo finds in the bin counts as taken away.
                fs::remove_dir_all(&bins.home).unwrap();
            }
            for step in steps.into_iter().filter(|_| known) {
                fs::write(step.path(), "made anew").unwrap();
                undone(renumbered(step.clone())).expect_err("another file");
                assert_eq!(fs::read_to_string(step.path()).unwrap(), "made anew", "{step:?}");
            }
        }
    }

    #[test]
    fn undo_of_new_removes_the_empty_folder() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("New Folder");
        let id = || file_id(&dir).unwrap();
        for (fs, waits) in [(0x7366_746e, true), (0xef53, false)] {
            for step in [|dir, _| Undoable::New(dir, None), |dir, id| Undoable::Folder(dir, id)] {
                fs::create_dir(&dir).unwrap();
                let mut u = UndoStack::default();
                u.push(step(dir.clone(), id()));
                let synced = crate::testfs::synced(fs, t.path(), || {
                    u.undo_in(None, false).unwrap().unwrap();
                });
                assert!(!dir.exists());
                assert_eq!(synced, if waits { &[""][..] } else { &[] }, "the names beside it");
            }
        }
    }

    #[test]
    fn undo_of_a_copied_folder_refuses_once_anything_in_it_changed_since() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("Trash");
        let dir = t.path().join("Photos");
        dir.file("2024/a.jpg", "a");
        let mut u = UndoStack::default();
        u.push(Undoable::Landed(dir.clone(), landed(&dir), Label::Copy));
        // Past the file system's time granularity.
        std::thread::sleep(std::time::Duration::from_millis(50));
        dir.file("2024/mine.txt", "added since");

        let mut bins = trash::Bins::new(root.clone(), Vec::new());
        bins.policy.global.remove_immediately = true;
        let err = u.undo_in(Some(&bins), true).unwrap().unwrap_err();

        assert_eq!(err.to_string(), "'Photos' has changed since it was copied");
        assert_eq!(fs::read_to_string(dir.join("2024/mine.txt")).unwrap(), "added since");
        assert!(!root.join("files").exists());
    }

    #[test]
    fn undo_of_a_copy_renamed_and_renamed_back_takes_it_away() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("Trash");
        let dir = t.path().join("Photos");
        let away = t.path().join("Holiday");
        dir.file("a.jpg", "a");
        let mut u = UndoStack::default();
        u.push(Undoable::Landed(dir.clone(), landed(&dir), Label::Copy));
        std::thread::sleep(std::time::Duration::from_millis(50));
        crate::hidden::rename(&dir, &away).unwrap();
        crate::hidden::rename(&away, &dir).unwrap();
        fs::rename(dir.join("a.jpg"), dir.join("b.jpg")).unwrap();
        fs::rename(dir.join("b.jpg"), dir.join("a.jpg")).unwrap();

        let mut bins = trash::Bins::new(root.clone(), Vec::new());
        bins.policy.global.remove_immediately = true;
        u.undo_in(Some(&bins), true).unwrap().unwrap();

        assert!(!dir.exists());
    }

    #[test]
    fn undo_of_a_copied_file_refuses_once_its_text_changed() {
        let t = tempfile::tempdir().unwrap();
        let copy = t.file("run.sh", "echo a");
        let mut u = UndoStack::default();
        u.push(Undoable::Landed(copy.clone(), landed(&copy), Label::Copy));
        std::thread::sleep(std::time::Duration::from_millis(50));
        fs::write(&copy, "echo b").unwrap();

        let err = u.undo_in(None, true).unwrap().unwrap_err();

        assert_eq!(err.to_string(), "'run.sh' has changed since it was copied");
        assert_eq!(fs::read_to_string(&copy).unwrap(), "echo b");
    }

    #[test]
    fn undo_on_a_share_leaves_a_file_that_another_computer_saved_since() {
        use crate::flock::tests::{Share, on_share};
        // A viewer here has the old file of an SMB share open; "later" came into the copied folder.
        // Old servers give no numbers and no births: each name of a file has its own.
        for (step, on, act) in [
            ("new", "disk", "saves"),
            ("copied", "disk", "saves"),
            ("new", "share, viewer", "saves"),
            ("copied", "share, viewer", "saves"),
            ("later", "share, viewer", "saves"),
            ("copied", "share", "deletes"),
            ("file", "old server", "waits"),
            ("new", "share, viewer", "waits"),
            ("copied", "share, viewer", "waits"),
        ] {
            let t = tempfile::tempdir().unwrap();
            let dir = t.folder("Photos");
            dir.folder("sub");
            let empty = landed(&dir);
            let file = dir.file("a.txt", "a");
            if on == "old server" {
                on_share(&dir, Share::Unnumbered);
                let other = dir.file("a.txT", "a");
                let time = fs::metadata(&file).unwrap().modified().unwrap();
                fs::File::open(other).unwrap().set_modified(time).unwrap();
            } else if on != "disk" {
                on_share(t.path(), Share::Numbered);
                on_share(&dir, Share::Numbered);
            }
            let _viewer = on.ends_with("viewer").then(|| fs::File::open(&file).unwrap());
            let mut u = UndoStack::default();
            u.push(match step {
                "copied" => Undoable::Landed(dir.clone(), landed(&dir), Label::Copy),
                "later" => Undoable::Landed(dir.clone(), empty, Label::Copy),
                "file" => Undoable::Landed(file.clone(), landed(&file), Label::Copy),
                _ => Undoable::New(file.clone(), item_id(&file)),
            });
            let (theirs, at) = (t.file("theirs", "theirs"), file.clone());
            let act_there = move || match act {
                "saves" => fs::rename(&theirs, &at).unwrap(),
                "deletes" => fs::remove_file(&at).unwrap(),
                _ => {}
            };
            let other = crate::testfs::dead::during("ask", &file, act_there);

            let mut bins = trash::Bins::new(t.path().join("Trash"), Vec::new());
            bins.policy.global.remove_immediately = true;
            let undone = u.undo_in(Some(&bins), true).unwrap();

            other.join().expect("the server is asked");
            let told = undone.map_err(|e| e.to_string());
            let case = format!("{step} on {on}, the other {act}: {told:?}");
            assert_eq!(told.is_err(), act != "waits", "{case}");
            assert_eq!(dir.join("sub").exists(), step != "copied" || act != "waits", "{case}");
            assert!(!case.contains("os error"), "{case}");
            let there = fs::read_to_string(&file).ok();
            assert_eq!(there.as_deref(), (act == "saves").then_some("theirs"), "{case}");
        }
    }

    #[test]
    fn undo_of_a_copied_folder_trashes_it_with_its_contents() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("Trash");
        let dir = t.folder("Photos");
        dir.file("a.jpg", "a");

        let mut u = UndoStack::default();
        u.push(Undoable::Landed(dir.clone(), landed(&dir), Label::Copy));
        assert_eq!(u.label(), Some(Label::Copy));

        u.undo_in(Some(&trash::Bins::new(root.clone(), Vec::new())), false).unwrap().unwrap();

        assert!(!dir.exists());
        assert_eq!(fs::read_to_string(root.join("files/Photos/a.jpg")).unwrap(), "a");
        assert_eq!(u.label(), None);
    }

    #[test]
    fn undo_of_a_copy_its_bin_refuses_waits_for_erasing() {
        // As on a drive that removes files immediately.
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("Trash");
        let (a, b) = (t.path().join("a.txt"), t.path().join("b.txt"));
        fs::write(&a, "a").unwrap();
        fs::write(&b, "b").unwrap();
        let mut bins = trash::Bins::new(root.clone(), Vec::new());
        bins.policy.global.remove_immediately = true;

        let mut u = UndoStack::default();
        u.push_all(vec![
            Undoable::Landed(a.clone(), landed(&a), Label::Copy),
            Undoable::Landed(b.clone(), landed(&b), Label::Copy),
        ]);
        let err = u.undo_in(Some(&bins), false).unwrap().unwrap_err();

        let no_bin = NoBin::of(&err).expect("the bin refused it");
        assert_eq!(no_bin.path, b);
        assert_eq!(
            no_bin.question(false),
            "'b.txt' is on a drive that removes files immediately. Do you want to delete it permanently?"
        );
        assert!(a.exists() && b.exists());
        assert_eq!(u.label(), Some(Label::Copy));

        u.undo_in(Some(&bins), true).unwrap().unwrap();
        assert!(!a.exists() && !b.exists());
        assert!(!root.join("files").exists());
        assert_eq!(u.label(), None);
    }

    #[test]
    fn undo_of_a_copy_onto_a_drive_without_a_bin_asks_to_erase_it() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path().join("home/.local/share/Trash");
        let drive = t.path().join("media/STICK");
        fs::create_dir_all(drive.join("docs")).unwrap();
        let (a, b) = (drive.join("docs/a.txt"), drive.join("docs/b.txt"));
        fs::write(&a, "a").unwrap();
        fs::write(&b, "b").unwrap();
        let bins = trash::Bins::new(home, vec![t.path().to_path_buf(), drive.clone()]);
        let mut u = UndoStack::default();
        u.push_all(vec![
            Undoable::Landed(a.clone(), landed(&a), Label::Copy),
            Undoable::Landed(b.clone(), landed(&b), Label::Copy),
        ]);

        fs::set_permissions(&drive, fs::Permissions::from_mode(0o555)).unwrap();
        let refused = u.undo_in(Some(&bins), false).unwrap();
        let (kept, label) = (a.exists() && b.exists(), u.label());
        let erased = u.undo_in(Some(&bins), true).unwrap();
        fs::set_permissions(&drive, fs::Permissions::from_mode(0o755)).unwrap();

        let err = refused.unwrap_err();
        let no_bin = NoBin::of(&err).expect("the missing bin is a NoBin");
        assert_eq!(
            no_bin.question(false),
            "'b.txt' is on a drive without a Recycle Bin. Do you want to delete it permanently?"
        );
        assert!(kept, "nothing erased unasked");
        assert_eq!(label, Some(Label::Copy));
        erased.unwrap();
        assert!(!a.exists() && !b.exists());
        assert_eq!(u.label(), None);
    }

    #[test]
    fn undo_of_new_trashes_the_file() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("Trash");
        let file = t.file("New Text Document.txt", "typed since");

        let mut u = UndoStack::default();
        u.push(Undoable::New(file.clone(), None));
        assert_eq!(u.label(), Some(Label::New));

        u.undo_in(Some(&trash::Bins::new(root.clone(), Vec::new())), false).unwrap().unwrap();

        assert!(!file.exists());
        assert_eq!(
            fs::read_to_string(root.join("files/New Text Document.txt")).unwrap(),
            "typed since"
        );
    }

    #[test]
    fn undo_of_new_refuses_a_folder_that_is_no_longer_empty() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.folder("New Folder");
        dir.file("notes.txt", "mine");

        let mut u = UndoStack::default();
        u.push(Undoable::New(dir.clone(), None));

        let err = u.undo().unwrap().unwrap_err();

        assert_eq!(err.kind(), io::ErrorKind::DirectoryNotEmpty);
        assert_eq!(fs::read_to_string(dir.join("notes.txt")).unwrap(), "mine");
    }

    #[test]
    fn undo_of_new_refuses_a_different_file_that_took_its_path() {
        // ext4 and NTFS give the number of a deleted file to the next one.
        for number_again in [false, true] {
            let t = tempfile::tempdir().unwrap();
            let root = t.path().join("Trash");
            let file = t.file("New Text Document.txt", "");
            let mut id = item_id(&file).unwrap();
            if number_again {
                id.born = id.born.map(|born| born - 1);
            } else {
                fs::rename(&file, t.path().join("Notes.txt")).unwrap();
            }
            let mut u = UndoStack::default();
            u.push(Undoable::New(file.clone(), Some(id)));
            fs::write(&file, "saved by another program").unwrap();

            let bins = trash::Bins::new(root.clone(), Vec::new());
            let err = u.undo_in(Some(&bins), false).unwrap().unwrap_err();

            assert_eq!(err.kind(), io::ErrorKind::NotFound, "{number_again}");
            assert_eq!(fs::read_to_string(&file).unwrap(), "saved by another program");
            assert!(!root.join("files").exists());
            assert_eq!(u.label(), None);
        }
    }

    #[test]
    fn the_history_keeps_the_newest_entries_and_an_undo_under_way_keeps_its_place() {
        let copied = |n: usize| Undoable::Landed(format!("/c{n}").into(), None, Label::Copy);
        let path = |u: &Undo| match u.steps() {
            [Undoable::Landed(p, ..)] => p.to_string_lossy().into_owned(),
            _ => panic!("one copy"),
        };
        let ids = |u: &UndoStack| u.entries.iter().map(|(e, _)| e.n).collect::<Vec<_>>();
        let mut u = UndoStack::default();
        for n in 1..=CAP + 5 {
            u.push(copied(n));
        }
        assert_eq!(ids(&u), (6..=105).collect::<Vec<u64>>(), "the five oldest went");

        let top = u.take().unwrap();
        let next = u.take().unwrap();
        assert_eq!((path(&top), path(&next)), ("/c105".into(), "/c104".into()));
        for n in 1..=3 {
            u.push(copied(1000 + n));
        }
        let next_id = next.from.id;
        assert_eq!(u.put_back(next, 0, None), Some(next_id));
        assert_eq!(next_id.n, 104);
        let kept = ids(&u);
        assert_eq!(kept.len(), CAP);
        assert_eq!(kept[..2], [8, 9], "a push past the cap dropped 7 too");
        assert_eq!(kept[CAP - 6..], [102, 103, 104, 106, 107, 108]);
        let order: Vec<String> = std::iter::from_fn(|| u.take()).map(|t| path(&t)).collect();
        assert_eq!(order[..4], ["/c1003", "/c1002", "/c1001", "/c104"]);
        assert_eq!(order.last().map(String::as_str), Some("/c8"));

        u.push(copied(1));
        let oldest = u.take().unwrap();
        for n in 0..=CAP {
            u.push(copied(2000 + n));
        }
        assert_eq!(u.put_back(oldest, 0, None), None, "older than every entry the cap kept");
        assert_eq!(u.entries.len(), CAP);
    }

    #[test]
    fn what_an_undo_leaves_goes_back_under_the_entries_pushed_since_whatever_left_below_it() {
        let t = tempfile::tempdir().unwrap();
        t.file("a.txt", "a");
        let trashed = trash::trash_in(&t.path().join("Trash"), &t.path().join("a.txt")).unwrap();
        let mut u = UndoStack::default();
        u.push(Undoable::trashed(trashed.clone()));
        for p in ["/b", "/c", "/d"] {
            u.push(Undoable::Landed(p.into(), None, Label::Copy));
        }
        let d = u.take().unwrap();
        u.push(Undoable::New("/e".into(), None));
        u.forget_gone(&[trashed.files]);
        u.put_back(d, 0, None);
        let order: Vec<PathBuf> = std::iter::from_fn(|| u.take())
            .map(|t| match t.steps() {
                [Undoable::Landed(p, ..) | Undoable::New(p, _)] => p.clone(),
                s => panic!("one step: {s:?}"),
            })
            .collect();
        assert_eq!(order, ["/e", "/d", "/c", "/b"].map(PathBuf::from));
    }

    #[test]
    fn a_failed_batch_keeps_what_it_did_not_reverse() {
        let t = tempfile::tempdir().unwrap();
        let (from, to) = (t.path().join("old.txt"), t.path().join("new.txt"));
        fs::write(&from, "hi").unwrap();
        fs::rename(&from, &to).unwrap();
        let (moved_from, moved_to) = (t.path().join("a.txt"), t.path().join("b.txt"));
        fs::write(&moved_to, "moved").unwrap();
        fs::write(&moved_from, "in the way").unwrap();

        let mut u = UndoStack::default();
        u.push_all(vec![
            Undoable::Move {
                from: moved_from.clone(),
                to: moved_to.clone(),
                listed: false,
                id: None,
                left: None,
                link: None,
            },
            Undoable::Rename { from: from.clone(), to: to.clone(), id: item_id(&to) },
        ]);

        u.undo().unwrap().unwrap();
        assert!(from.exists() && !to.exists());
        assert_eq!(u.label(), Some(Label::Move));

        fs::remove_file(&moved_from).unwrap();
        u.undo().unwrap().unwrap();

        assert_eq!(fs::read_to_string(&moved_from).unwrap(), "moved");
        assert_eq!(u.label(), None);
    }

    #[test]
    fn an_undo_goes_past_what_it_cannot_take_back_and_names_it() {
        // One photo was edited since and one finds its name taken: only the second waits for a try.
        let t = tempfile::tempdir().unwrap();
        let p = |n: &str| t.path().join(n);
        fs::create_dir(p("2020")).unwrap();
        let mut steps = vec![Undoable::Folder(p("2020"), file_id(&p("2020")).unwrap())];
        for n in ["a.jpg", "b.jpg", "c.jpg", "d.jpg"] {
            let to = p("2020").join(n);
            fs::write(&to, n).unwrap();
            steps.push(Undoable::Move {
                from: p(n),
                id: item_id(&to),
                to,
                listed: false,
                left: None,
                link: None,
            });
        }
        fs::write(p("new"), "edited").unwrap();
        fs::rename(p("new"), p("2020/b.jpg")).unwrap();
        fs::write(p("c.jpg"), "another").unwrap();
        let undos = SharedUndo::at(p("undo"));
        undos.push(Undoable::Batch(Label::Sort.into(), steps));
        assert_eq!(undos.label(), Some(Label::Sort));

        let (undo, running) = undos.take().unwrap();
        let (done, error, reversed) = undo.reverse(None, false);
        assert!(error.is_none(), "{error:?}");
        let (title, text) = reversed.unmerged_box(None).expect("a box");
        assert_eq!(title, "Some Items Were Not Put Back");
        let text = format!("{text:?}");
        assert!(text.contains("2020/b.jpg") && text.contains("2020/c.jpg"));
        assert!(!text.contains("a.jpg") && !text.contains("d.jpg"));
        undos.put_back(undo, running, done, error.as_ref(), reversed);
        let read = |n: &str| fs::read_to_string(p(n)).unwrap();
        assert_eq!((read("a.jpg"), read("d.jpg")), ("a.jpg".into(), "d.jpg".into()));
        assert_eq!((read("2020/b.jpg"), read("c.jpg")), ("edited".into(), "another".into()));

        assert_eq!(undos.label(), Some(Label::Sort), "c.jpg waits");
        fs::remove_file(p("c.jpg")).unwrap();
        fs::remove_file(p("2020/b.jpg")).unwrap();
        let (undo, running) = undos.take().unwrap();
        let (done, error, reversed) = undo.reverse(None, false);
        assert!(error.is_none() && reversed.unmerged_box(None).is_none());
        undos.put_back(undo, running, done, None, reversed);
        assert_eq!(read("c.jpg"), "c.jpg");
        assert!(!p("2020").exists(), "its folder goes once it is empty");
        assert_eq!(undos.label(), None);
    }

    #[test]
    fn a_named_entry_keeps_its_label_through_undo_and_redo() {
        let t = tempfile::tempdir().unwrap();
        let bins = trash::Bins::new(t.path().join("Trash"), Vec::new());
        let at = t.file("a.desktop", "a");
        let mut u = UndoStack::default();
        let made = Undoable::Landed(at.clone(), landed(&at), Label::Copy);
        u.push(Undoable::Batch(Label::Shortcut.into(), vec![made]));
        for _ in 0..2 {
            assert_eq!(u.label(), Some(Label::Shortcut));
            u.undo_in(Some(&bins), false).unwrap().unwrap();
            assert!(!at.exists());
            assert_eq!(redo_label(&u), Some(Label::Shortcut));
            u.redo_in(Some(&bins)).unwrap().unwrap();
            assert!(at.exists());
        }
    }

    #[test]
    fn a_batch_with_a_changed_step_undoes_the_rest() {
        let edited: fn(&Path) = |c| fs::write(c, "edited since it was copied").unwrap();
        let gone: fn(&Path) = |c| fs::remove_file(c).unwrap();
        let replaced: fn(&Path) = |c| {
            let other = c.with_extension("new");
            fs::write(&other, "c.txt").unwrap();
            fs::rename(&other, c).unwrap();
        };
        for (row, since) in [("changed", edited), ("gone", gone), ("replaced", replaced)] {
            let t = tempfile::tempdir().unwrap();
            let p = |n: &str| t.path().join(n);
            let bins = trash::Bins::new(p("Trash"), Vec::new());
            let mut u = UndoStack::default();
            fs::write(p("new.txt"), "renamed").unwrap();
            u.push(Undoable::Rename {
                from: p("old.txt"),
                to: p("new.txt"),
                id: item_id(&p("new.txt")),
            });
            let copies = ["a.txt", "b.txt", "c.txt"].map(|n| {
                fs::write(p(n), n).unwrap();
                Undoable::Landed(p(n), landed(&p(n)), Label::Copy)
            });
            u.push_all(copies.to_vec());
            since(&p("c.txt"));

            u.undo_in(Some(&bins), false).unwrap().unwrap();
            assert!(!p("a.txt").exists() && !p("b.txt").exists(), "{row}");
            assert_eq!(u.label(), Some(Label::Rename), "{row}: the entry below");
            u.undo_in(Some(&bins), false).unwrap().unwrap();
            assert!(p("old.txt").exists(), "{row}");
            assert_eq!(u.label(), None, "{row}");
        }
    }

    #[test]
    fn a_batch_with_a_step_gone_from_the_bin_undoes_the_rest() {
        for record_too in [true, false] {
            let t = tempfile::tempdir().unwrap();
            let p = |n: &str| t.path().join(n);
            let root = p("Trash");
            let bins = trash::Bins::new(root.clone(), Vec::new());
            let mut u = UndoStack::default();
            fs::write(p("new.txt"), "renamed").unwrap();
            u.push(Undoable::Rename {
                from: p("old.txt"),
                to: p("new.txt"),
                id: item_id(&p("new.txt")),
            });
            let binned = ["a.txt", "b.txt", "c.txt"].map(|n| {
                fs::write(p(n), n).unwrap();
                trash::trash_in(&root, &p(n)).unwrap()
            });
            let (files, info) = (binned[2].files.clone(), binned[2].info.clone());
            u.push_all(binned.into_iter().map(Undoable::trashed).collect());
            fs::remove_file(files).unwrap();
            if record_too {
                fs::remove_file(&info).unwrap();
            }

            u.undo_in(Some(&bins), false).unwrap().unwrap();
            assert!(!info.exists(), "{record_too}: the record of a gone entry");
            assert!(p("a.txt").exists() && p("b.txt").exists());
            assert_eq!(u.label(), Some(Label::Rename), "the entry below");
        }
    }

    #[test]
    fn a_batch_with_a_step_recorded_with_no_id_and_gone_since_undoes_the_rest() {
        let t = tempfile::tempdir().unwrap();
        let p = |n: &str| t.path().join(n);
        fs::write(p("a2.txt"), "a").unwrap();
        fs::write(p("b2.txt"), "b").unwrap();
        let mut u = UndoStack::default();
        u.push_all(vec![
            Undoable::Rename { from: p("a.txt"), to: p("a2.txt"), id: item_id(&p("a2.txt")) },
            Undoable::Rename { from: p("b.txt"), to: p("b2.txt"), id: None },
        ]);
        fs::remove_file(p("b2.txt")).unwrap();

        u.undo().unwrap().unwrap();
        assert!(p("a.txt").exists());
        assert_eq!(u.label(), None);
    }

    #[test]
    fn a_step_whose_folder_is_on_another_drive_or_gone_fails_to_try_again() {
        // A drive that is not mounted leaves its mount point on the root's device, or no folder.
        let t = tempfile::tempdir().unwrap();
        let to = t.file("b.txt", "b");
        let (dev, ino) = file_id(&to).unwrap();
        fs::remove_file(&to).unwrap();
        let rename = |to: PathBuf, id| Undoable::Rename { from: t.path().join("a.txt"), to, id };
        let dates = Dates { was: (0, 0), left: (0, 0) };
        let steps = [
            Undoable::Turned {
                path: to.clone(),
                cw: true,
                dev: dev.wrapping_add(1),
                left: 0,
                dates,
            },
            rename(to, Some((dev.wrapping_add(1), ino).into())),
            rename(t.path().join("away/b.txt"), None),
        ];
        for step in steps {
            let err = (step.reverse(None, &[], false, Since::Copied, &mut Reversed::default()))
                .unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::NotFound);
            assert!(!settled(&err), "{err}");
        }
        let (from, to) = (t.path().join("away/c.txt"), t.file("c.txt", "c"));
        let places = [Target::of(&t.path().join("away"))];
        let id = item_id(&to);
        let moved = Undoable::Move { from, to, id, listed: false, left: None, link: None };
        let back = moved.reverse(None, &places, false, Since::Copied, &mut Reversed::default());
        assert!(back.is_err_and(|e| e.to_string().contains("c.txt")));
    }

    #[test]
    fn a_step_on_a_drive_not_there_stays_to_try_again() {
        let t = tempfile::tempdir().unwrap();
        let p = |n: &str| t.path().join(n);
        let bins = trash::Bins::new(p("Trash"), Vec::new());
        fs::write(p("a.txt"), "a").unwrap();
        fs::write(p("c.txt"), "c").unwrap();
        let mut on_other_drive = landed(&p("c.txt")).unwrap();
        on_other_drive.id.0 = on_other_drive.id.0.wrapping_add(1);
        fs::remove_file(p("c.txt")).unwrap();
        let mut u = UndoStack::default();
        u.push_all(vec![
            Undoable::Landed(p("a.txt"), landed(&p("a.txt")), Label::Copy),
            Undoable::Landed(p("c.txt"), Some(on_other_drive), Label::Copy),
        ]);

        u.undo_in(Some(&bins), false).unwrap().unwrap();
        assert!(!p("a.txt").exists(), "the other one went back");
        for _ in 0..2 {
            assert_eq!(u.label(), Some(Label::Copy), "the step stays");
            u.undo_in(Some(&bins), false).unwrap().unwrap_err();
        }
        assert_eq!(u.label(), None, "two tries brought nothing back");
    }

    /// The moves of a.txt, b.txt and c.txt into the new folder `stick` from the one it is in.
    fn moved_into(stick: &Path) -> Vec<Undoable> {
        fs::create_dir(stick).unwrap();
        let moved = |n: &str| {
            let to = stick.join(n);
            fs::write(&to, n).unwrap();
            let (from, id) = (stick.with_file_name(n), item_id(&to));
            Undoable::Move { from, to, id, listed: false, left: None, link: None }
        };
        ["a.txt", "b.txt", "c.txt"].map(moved).into()
    }

    #[test]
    fn an_undo_whose_drive_was_pulled_out_names_it_and_keeps_every_step_for_another_try() {
        for comes_back in [true, false] {
            let t = tempfile::tempdir().unwrap();
            let (stick, away) = (t.path().join("STICK"), t.path().join("unread"));
            let moves = moved_into(&stick);
            let mut u = UndoStack::default();
            u.push(Undoable::New(t.path().join("new"), None));
            u.push_all(moves);

            // FAT finds none of the stick's files while it is still mounted.
            crate::places::PULLED.set(Some(stick.clone()));
            fs::rename(&stick, &away).unwrap();
            fs::create_dir(&stick).unwrap();
            let left_after: &[Label] =
                if comes_back { &[Label::Move] } else { &[Label::Move, Label::New] };
            for &left in left_after {
                let e = u.undo_in(None, false).expect("the entry").unwrap_err();
                assert_eq!(e.to_string(), "the drive STICK is not connected");
                assert_eq!(u.label(), Some(left), "the second try frees the entry below");
            }
            crate::places::PULLED.set(None);
            if comes_back {
                fs::remove_dir(&stick).unwrap();
                fs::rename(&away, &stick).unwrap();
                u.undo_in(None, false).expect("the entry").unwrap();
            }
            for n in ["a.txt", "b.txt", "c.txt"] {
                let home = fs::read_to_string(t.path().join(n)).ok();
                assert_eq!(home.as_deref(), comes_back.then_some(n));
            }
        }
    }

    #[test]
    fn an_undo_ends_at_a_file_that_a_fat_drive_does_not_take_and_passes_over_one_it_cannot_read() {
        use crate::progress::{FLUSH_FAULT, FlushFault};
        let (names, flush, read) = (["a.txt", "b.txt", "c.txt"], true, false);
        // The last goes back first, and the fault is that of b.txt.
        for (fs, deleted, fault, ends, home) in [
            (0x4d44, false, flush, true, &names[1..]),
            (0x2011_bab0, false, flush, true, &names[1..]),
            (0xef53, false, flush, false, &names[..]),
            (0x4d44, false, read, false, &["a.txt", "c.txt"]),
            (0xef53, false, read, false, &["a.txt", "c.txt"]),
            (0xef53, true, read, false, &["a.txt", "c.txt"]),
        ] {
            let t = tempfile::tempdir().unwrap();
            let p = |n: &str| t.path().join(n);
            let bins = trash::Bins::new(p("Trash"), Vec::new());
            let binned = |n| {
                fs::write(p(n), n).unwrap();
                Undoable::trashed(bins.trash_only(&p(n), None).unwrap())
            };
            let mut u = UndoStack::default();
            u.push_all(match deleted {
                true => names.map(binned).into(),
                false => moved_into(&p("STICK")),
            });
            let mut out = Reversed::default();
            crate::ops::FS_TYPE.set(Some(fs));
            let ended = u.take().unwrap().run(false).iter().enumerate().any(|(i, step)| {
                trash::CROSS_MOUNTS.set(i == 1 && fault == read);
                let how = if fault == read { FlushFault::AtClose } else { FlushFault::Eio };
                FLUSH_FAULT.set((i == 1).then_some(how));
                step.reverse(Some(&bins), &mut out).is_err()
            });
            FLUSH_FAULT.set(None);
            trash::CROSS_MOUNTS.set(false);
            crate::ops::FS_TYPE.set(None);
            let back: Vec<_> = names.into_iter().filter(|n| p(n).exists()).collect();
            let seen = (ended, &back[..], out.passed.len());
            let passed = usize::from(fault == read);
            assert_eq!(seen, (ends, home, passed), "{fs:x} deleted: {deleted}");
        }
    }

    #[test]
    fn an_undo_ended_by_a_pulled_out_drive_names_no_file_that_waits_for_it() {
        let t = tempfile::tempdir().unwrap();
        let stick = t.path().join("STICK");
        let moves = moved_into(&stick);
        // The first to go back finds its name taken, then the drive goes away.
        t.file("c.txt", "another");
        let undos = SharedUndo::at(t.path().join("undo"));
        undos.push(Undoable::Batch(Label::Move.into(), moves));
        let (undo, running) = undos.take().unwrap();
        let mut out = Reversed::default();
        let steps = undo.run(false);
        steps[0].reverse(None, &mut out).unwrap();
        crate::places::PULLED.set(Some(stick));
        let e = steps[1].reverse(None, &mut out).unwrap_err();
        crate::places::PULLED.set(None);
        assert!(out.unmerged_box(None).is_some() && out.unmerged_box(Some(&e)).is_none());

        undos.put_back(undo, running, 1, Some(&e), out);
        fs::remove_file(t.path().join("c.txt")).unwrap();
        let (undo, _running) = undos.take().unwrap();
        let (done, error, _) = undo.reverse(None, false);
        assert!(error.is_none() && done == 3, "{done} {error:?}");
        assert_eq!(fs::read_to_string(t.path().join("c.txt")).unwrap(), "c.txt");
    }

    #[test]
    fn an_undo_that_brings_nothing_back_twice_frees_the_entry_below() {
        let t = tempfile::tempdir().unwrap();
        let p = |n: &str| t.path().join(n);
        for (names, merged, part) in [
            (&["a"][..], false, false),
            (&["a", "b"], false, false),
            (&["a", "b"], true, false),
            (&["a", "b"], false, true),
        ] {
            let moved = names.iter().map(|n| {
                fs::write(p(n), n).unwrap();
                Undoable::Move {
                    from: p("gone/in").join(n).join(n),
                    to: p(n),
                    listed: false,
                    id: item_id(&p(n)),
                    left: None,
                    link: None,
                }
            });
            let mut u = UndoStack::default();
            u.push(Undoable::New(p("new"), None));
            let emptied = merged.then(|| Undoable::Emptied(p("gone"), 0o755));
            u.push_all(moved.chain(emptied).collect());
            let _ = u.undo().unwrap();
            assert_eq!(u.label(), Some(Label::Move), "{names:?} {merged}: another try");
            if part {
                fs::create_dir_all(p("gone/in/a")).unwrap();
                let _ = u.undo().unwrap();
                assert!(p("gone/in/a/a").exists());
                let _ = u.undo().unwrap();
                assert_eq!(u.label(), Some(Label::Move), "b, which stays, has two tries again");
            }
            let _ = u.undo().unwrap();
            assert_eq!(u.label(), Some(Label::New), "{names:?} {merged} {part}");
        }
    }

    #[test]
    fn an_undo_that_was_cancelled_waits_for_a_drive_or_asks_first_never_leaves_the_list() {
        let refused = NoBin { path: "/x".into(), reason: io::ErrorKind::Unsupported.into() };
        for error in [
            None,
            Some(io::ErrorKind::TimedOut.into()),
            Some(io::Error::new(io::ErrorKind::Unsupported, refused)),
        ] {
            let mut u = UndoStack::default();
            u.push(Undoable::Landed("/x".into(), None, Label::Copy));
            for _ in 0..3 {
                let undo = u.take().unwrap_or_else(|| panic!("{error:?}"));
                let failed = undo.failed(0, error.as_ref(), &Reversed::default());
                u.restore(undo.leftover(0, error.as_ref(), Vec::new(), failed).unwrap());
            }
            assert_eq!(u.label(), Some(Label::Copy), "{error:?}");
        }
    }

    #[test]
    fn a_timed_out_step_stays_as_on_a_cancel() {
        let t = tempfile::tempdir().unwrap();
        let a = t.file("a.txt", "a");
        let mut u = UndoStack::default();
        u.push(Undoable::Landed(a.clone(), landed(&a), Label::Copy));
        let undo = u.take().unwrap();
        let timed_out = io::Error::new(io::ErrorKind::TimedOut, "not responding");
        assert!(
            matches!(undo.left(0, Some(&timed_out), Vec::new()), Some(Undoable::Landed(p, ..)) if p == a)
        );
    }

    #[test]
    fn only_an_undo_check_stops_its_walk_on_a_cancel() {
        let t = tempfile::tempdir().unwrap();
        let copy = t.folder("copy");
        copy.file("a.txt", "a");
        let whole = contents(&copy, Walk::ToEnd).unwrap();
        let m = std::sync::Arc::new(crate::progress::Meter::default());
        m.cancel();
        let (put, check) = crate::progress::metered(&m, || {
            let dir = std::fs::File::open(t.path()).unwrap();
            use std::os::fd::AsFd;
            assert_eq!(
                contents_at(dir.as_fd(), c"copy", Walk::UntilCancel).unwrap_err().kind(),
                io::ErrorKind::Interrupted,
                "a merge's check stops"
            );
            (contents(&copy, Walk::ToEnd), contents(&copy, Walk::UntilCancel))
        });
        assert_eq!(put.unwrap(), whole, "a put's walk reads to the end");
        assert_eq!(check.unwrap_err().kind(), io::ErrorKind::Interrupted);
    }

    #[test]
    fn a_batch_is_pushed_and_undone_as_one_entry() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("Trash");
        let mut batch = Vec::new();
        for name in ["a.txt", "b.txt"] {
            let src = t.path().join(name);
            fs::write(&src, name).unwrap();
            batch.push(Undoable::trashed(trash::trash_in(&root, &src).unwrap()));
        }

        let mut u = UndoStack::default();
        u.push_all(batch);
        assert_eq!(u.label(), Some(Label::Delete));

        u.undo().unwrap().unwrap();

        assert_eq!(fs::read_to_string(t.path().join("a.txt")).unwrap(), "a.txt");
        assert_eq!(fs::read_to_string(t.path().join("b.txt")).unwrap(), "b.txt");
        assert_eq!(u.label(), None);
    }

    #[test]
    fn a_cancelled_or_failed_undo_keeps_what_it_did_not_reverse() {
        let mut u = UndoStack::default();
        u.push(Undoable::Landed("/x".into(), None, Label::Copy));
        let lone = u.take().expect("the copy");
        let kept = lone.left(0, None, Vec::new());
        assert!(matches!(kept, Some(Undoable::Landed(.., Label::Copy))), "a cancel keeps it");
        u.push(kept.unwrap());
        let failed = io::Error::new(io::ErrorKind::NotFound, "gone");
        let lone = u.take().expect("the copy");
        let kept = lone.left(0, Some(&failed), Vec::new());
        assert!(matches!(kept, Some(Undoable::Landed(.., Label::Copy))), "so does a failure");

        u.push_all(vec![
            Undoable::Landed("/a".into(), None, Label::Copy),
            Undoable::Landed("/b".into(), None, Label::Copy),
            Undoable::Landed("/c".into(), None, Label::Copy),
        ]);
        let batch = u.take().expect("the batch");
        let paths: Vec<_> = (batch.steps().iter())
            .map(|s| match s {
                Undoable::Landed(p, ..) => p.clone(),
                _ => panic!("a copy"),
            })
            .collect();
        assert_eq!(paths, ["/c", "/b", "/a"].map(PathBuf::from), "last first");
        match batch.left(1, None, Vec::new()) {
            Some(Undoable::Batch(_, rest)) => assert!(matches!(
                rest.as_slice(),
                [Undoable::Landed(a, ..), Undoable::Landed(b, ..)] if *a == Path::new("/a") && *b == Path::new("/b")
            )),
            _ => panic!("the batch keeps /a and /b"),
        }
    }

    #[test]
    fn an_entry_id_reads_back_from_its_text() {
        let mut u = UndoStack::default();
        u.push(Undoable::New("/n".into(), None));
        let id = u.entries[0].0;
        assert_eq!(id.to_string().parse(), Ok(id));
        assert_eq!("12".parse::<EntryId>(), Err(()));
        assert_eq!("a:1".parse::<EntryId>(), Err(()));
    }

    fn redo_label(u: &UndoStack) -> Option<Label> {
        u.redo_head().map(|(_, label)| label)
    }

    #[test]
    fn redo_moves_again_what_undo_moved_back_and_undo_takes_it_back_again() {
        let t = tempfile::tempdir().unwrap();
        let from = t.path().join("a/x.txt");
        let to = t.path().join("b/x.txt");
        fs::create_dir_all(from.parent().unwrap()).unwrap();
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        fs::write(&to, "hi").unwrap();
        let mut u = UndoStack::default();
        let id = item_id(&to);
        u.push(Undoable::Move {
            from: from.clone(),
            to: to.clone(),
            listed: false,
            id,
            left: None,
            link: None,
        });

        u.undo().unwrap().unwrap();
        assert!(from.exists() && !to.exists());
        assert_eq!((u.label(), redo_label(&u)), (None, Some(Label::Move)));

        u.redo_in(None).unwrap().unwrap();
        assert!(!from.exists() && to.exists());
        assert_eq!((u.label(), redo_label(&u)), (Some(Label::Move), None));

        u.undo().unwrap().unwrap();
        assert!(from.exists() && !to.exists());
    }

    #[test]
    fn redo_of_a_delete_trashes_it_again_and_redo_of_a_copy_or_new_file_puts_it_back() {
        let t = tempfile::tempdir().unwrap();
        let bins = trash::Bins::new(t.path().join("Trash"), Vec::new());
        let (deleted, copied, made, zipped) = (
            t.path().join("d.txt"),
            t.path().join("c.txt"),
            t.path().join("New Text Document.txt"),
            t.path().join("d.zip"),
        );
        for p in [&deleted, &copied, &made, &zipped] {
            fs::write(p, "x").unwrap();
        }
        let trashed = bins.trash(&deleted, None).unwrap();
        let mut u = UndoStack::default();
        for (entry, label) in [
            (Undoable::trashed(trashed), Label::Delete),
            (Undoable::Landed(copied.clone(), landed(&copied), Label::Copy), Label::Copy),
            (Undoable::New(made.clone(), item_id(&made)), Label::New),
            (Undoable::Landed(zipped.clone(), landed(&zipped), Label::Compress), Label::Compress),
        ] {
            u.push(entry);
            u.undo_in(Some(&bins), false).unwrap().unwrap();
            assert_eq!(redo_label(&u), Some(label));
            u.redo_in(Some(&bins)).unwrap().unwrap();
            assert_eq!(u.label(), Some(label), "the redone entry is a {label:?} again");
        }
        assert!(!deleted.exists() && copied.exists() && made.exists() && zipped.exists());
        for gone in [&zipped, &made, &copied] {
            u.undo_in(Some(&bins), false).unwrap().unwrap();
            assert!(!gone.exists());
        }
        u.undo_in(Some(&bins), false).unwrap().unwrap();
        assert!(deleted.exists());
    }

    #[test]
    fn a_redo_its_bin_refuses_now_goes_and_never_erases() {
        let t = tempfile::tempdir().unwrap();
        let mut bins = trash::Bins::new(t.path().join("Trash"), Vec::new());
        let x = t.file("x.txt", "x");
        let mut u = UndoStack::default();
        u.push(Undoable::trashed(bins.trash(&x, None).unwrap()));
        u.undo_in(Some(&bins), false).unwrap().unwrap();
        bins.policy.global.remove_immediately = true;

        let err = u.redo_in(Some(&bins)).unwrap().unwrap_err();

        assert!(NoBin::of(&err).is_some());
        assert!(x.exists());
        assert_eq!(redo_label(&u), None);
    }

    #[test]
    fn a_redo_of_a_delete_refuses_an_item_changed_since_undo_put_it_back() {
        let t = tempfile::tempdir().unwrap();
        let bins = trash::Bins::new(t.path().join("Trash"), Vec::new());
        let x = t.file("x.txt", "x");
        let mut u = UndoStack::default();
        u.push(Undoable::trashed(bins.trash(&x, None).unwrap()));
        u.undo_in(Some(&bins), false).unwrap().unwrap();
        fs::write(&x, "edited").unwrap();

        let err = u.redo_in(Some(&bins)).unwrap().unwrap_err();

        assert_eq!(err.to_string(), "'x.txt' has changed since Undo put it back");
        assert_eq!(fs::read_to_string(&x).unwrap(), "edited");
    }

    #[test]
    fn redo_of_a_batch_runs_its_steps_in_their_first_order() {
        let t = tempfile::tempdir().unwrap();
        let (a, b, c) = (t.path().join("a"), t.path().join("b"), t.path().join("c"));
        fs::write(&a, "x").unwrap();
        let rename = |from: &Path, to: &Path| {
            fs::rename(from, to).unwrap();
            Undoable::Rename { from: from.to_path_buf(), to: to.to_path_buf(), id: item_id(to) }
        };
        let mut u = UndoStack::default();
        u.push_all(vec![rename(&a, &b), rename(&b, &c)]);

        u.undo().unwrap().unwrap();
        assert!(a.exists());
        u.redo_in(None).unwrap().unwrap();
        assert!(c.exists() && !a.exists() && !b.exists());
        assert_eq!(u.entries.len(), 1, "the redone batch is one entry");
    }

    #[test]
    fn a_new_action_or_an_undo_that_leaves_nothing_to_redo_drops_the_redo_list() {
        let t = tempfile::tempdir().unwrap();
        let (a, b) = (t.path().join("a"), t.path().join("b"));
        let renamed = || {
            fs::rename(&a, &b).unwrap();
            Undoable::Rename { from: a.clone(), to: b.clone(), id: item_id(&b) }
        };
        fs::write(&a, "x").unwrap();
        let mut u = UndoStack::default();
        u.push(renamed());
        u.undo().unwrap().unwrap();
        assert_eq!(redo_label(&u), Some(Label::Rename));
        u.push(Undoable::Landed(t.path().join("y"), None, Label::Copy));
        assert_eq!(redo_label(&u), None);

        let mut u = UndoStack::default();
        u.push(renamed());
        u.undo().unwrap().unwrap();
        u.push_all(Vec::new());
        assert_eq!(redo_label(&u), Some(Label::Rename), "an empty push is no action");
        u.add(Undoable::Emptied(t.path().join("src"), 0o755));
        let merged = u.take().unwrap();
        u.turn(merged.turn(Reversed::default(), 0));
        assert_eq!(redo_label(&u), Some(Label::Rename), "a merged move cancelled before it began");
        let folder = t.folder("New Folder");
        u.add(Undoable::New(folder.clone(), item_id(&folder)));
        u.undo().unwrap().unwrap();
        assert!(!folder.exists());
        assert_eq!(redo_label(&u), None, "a removed folder leaves nothing to redo");
    }
}
