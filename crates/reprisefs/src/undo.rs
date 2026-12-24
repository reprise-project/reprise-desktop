//! The undo behind the Edit > Undo row: reversing the last move, rename, trash or creation. The
//! host takes the top entry ([`SharedUndo::take`]) and reverses its steps on a removal job
//! ([`crate::removal::Removal::Undo`]).
//!
//! Redo runs the same way off a second list. Reversing a step records the step that reverses it
//! again ([`Reversed::inverses`]): an Undo's go on top of the Redo list as one entry, a Redo's go
//! back on top of the history. A new action drops the Redo list, as does an Undo that leaves
//! nothing to redo (an item erased, a folder removed, a zip rewritten).

use crate::netshare::shown_path;
use reprisekit::controls::msgbox::Message;
use reprisekit::tr;
use std::collections::{HashMap, HashSet};
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::ops::on_a_line;
use crate::trash::{self, Trashed};
use crate::zipwrite::ZipUndo;

mod store;
pub use store::{Filled, Heads, Hold, Running, SharedUndo, Turning};
pub(crate) use store::{LARGEST_ENTRY, moded_bytes};

#[derive(Clone, Debug)]
pub enum Undoable {
    /// A move into another folder. `listed` when `from`'s folder's
    /// `.hidden` named the item and let go of it with the move
    /// ([`crate::jobs::PutEvent::Landed`]'s `unlisted`): undoing it lists
    /// the item there again. `id` is the moved item's [`file_id`] at `to`. `left` is the
    /// [`file_id`] of the folder a move to another drive left at `from`, holding what it did not
    /// move ([`crate::ops::Stayed::Part`]): undoing it puts the entries at `to` back into that
    /// folder.
    Move {
        from: PathBuf,
        to: PathBuf,
        listed: bool,
        id: Option<FileId>,
        left: Option<FileId>,
        /// What a link at `to` said at `from`, when the move gave it a new text: undoing it gives
        /// the old one back.
        link: Option<PathBuf>,
    },
    /// A rename, with the [`file_id`] of the item at `to` after it: undoing it refuses a different
    /// item that took the name since.
    Rename {
        from: PathBuf,
        to: PathBuf,
        id: Option<FileId>,
    },
    Trash(Trashed),
    /// The file that held the name `at` (as shown) until another took it, now in the bin. Undoing it
    /// puts it back, once its entry took the other away; until then its entry holds on to it
    /// ([`Undoable::retain_trash`]), so an item the bin lost leaves the other file there
    /// ([`Step::reverse`]).
    Binned {
        old: Trashed,
        at: PathBuf,
    },
    /// One entry `rel` under the folder a Restore merged `from` the bin into, the steps of one
    /// merge sharing `from`. Undoing it moves the entry back into the bin folder, then the file it
    /// replaced to its place, or nothing ([`trash::unmerge`]); what stays is named
    /// ([`Reversed::kept`]) and the next step still runs.
    Merged {
        from: Arc<MergedFrom>,
        rel: PathBuf,
        step: MergeStep,
    },
    /// A copy or a shortcut that landed at the path, as it landed ([`landed`]). Undoing it trashes
    /// it, a copied folder with everything in it, and refuses one changed since or one whose
    /// landing could not be read (`None`).
    Copied(PathBuf, Option<Landed>),
    /// A folder an archive came out into, as it landed. Undoing it trashes it with everything in
    /// it, and refuses one changed since.
    Extracted(PathBuf, Landed),
    /// An item a Restore put back from the Recycle Bin, as it landed. Undoing it sends it to the
    /// bin again, and refuses one changed since or one whose landing could not be read (`None`).
    Restored(PathBuf, Option<Landed>),
    /// A New Folder or New Text Document, with its [`file_id`] when it was made. Undoing it
    /// trashes a file and removes a folder only while it is empty, and refuses a different item
    /// that took the path since.
    New(PathBuf, Option<FileId>),
    /// A folder a move made for what it put there, with its [`file_id`] then. Undoing it removes
    /// it when it is empty by then, and leaves it otherwise.
    Folder(PathBuf, FileId),
    /// A folder a merge moved everything out of and removed, with its mode then. Undoing it makes it
    /// again for what the steps after it put back there, and leaves nothing to redo.
    Emptied(PathBuf, u32),
    /// A paste, New, Delete or Rename in the zip `zip`, which `rewrote` it. Undoing it rewrites
    /// the zip again ([`crate::zipwrite::ZipUndo`]), and refuses when anything it would take back
    /// changed since.
    InZip {
        zip: PathBuf,
        rewrote: Rewrote,
        wrote: crate::zipwrite::ZipUndo,
    },
    /// A picture turned a quarter in its file, clockwise when `cw`, and the fingerprint of the
    /// bytes that left there ([`crate::turn`]). Undoing it turns it the other way, and refuses a
    /// file changed since.
    Turned {
        path: PathBuf,
        cw: bool,
        left: u64,
        dates: Dates,
    },
    /// The modes Properties gave the item at `path`, or it and what is inside. Undoing it gives
    /// each its mode back, and names those changed since.
    Allowed {
        path: PathBuf,
        items: Arc<[crate::rights::Moded]>,
    },
    Batch(Vec<Undoable>),
    /// A batch of steps that do not tell what the user did, with its [`Label`].
    Named(Label, Vec<Undoable>),
}

/// The bin folder a Restore merged into the folder holding its name, as the bin listed it (its
/// deletion date the Restore's time when the record had none, then `undated`), with its mode and
/// the mode of each folder in it the merge went into, by path under it: a folder made again takes
/// these.
#[derive(Debug, PartialEq, Eq)]
pub struct MergedFrom {
    pub bin: Trashed,
    pub undated: bool,
    pub mode: u32,
    pub modes: Vec<(PathBuf, u32)>,
}

impl MergedFrom {
    /// The mode of the folder `rel` under the bin folder ("" the folder itself), 0700 when the
    /// merge did not record it.
    pub(crate) fn mode_of(&self, rel: &Path) -> u32 {
        if rel.as_os_str().is_empty() {
            return self.mode;
        }
        (self.modes.iter().find(|(p, _)| p == rel)).map_or(0o700, |&(_, m)| m)
    }
}

/// What a Restore's merge did at one path ([`Undoable::Merged`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MergeStep {
    /// An entry it moved in, as it landed (`None` when it could not be read), with the file it
    /// went over, now in the bin.
    Came {
        landed: Option<Landed>,
        replaced: Option<Trashed>,
    },
    /// A file it sent to the bin that nothing took the place of.
    Binned(Trashed),
}

impl MergeStep {
    /// The file the step sent to the bin.
    pub fn held(&self) -> Option<&Trashed> {
        match self {
            MergeStep::Came { replaced, .. } => replaced.as_ref(),
            MergeStep::Binned(t) => Some(t),
        }
    }
}

/// What an entry reverses, which its Undo and Redo rows name: hosts word each with a message of
/// their own, picked by [`Label::key`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Label {
    Move,
    Rename,
    Delete,
    Copy,
    Extract,
    New,
    Restore,
    Rotate,
    Rights,
    Shortcut,
    Sort,
}

impl Label {
    pub const ALL: [Label; 11] = [
        Label::Move,
        Label::Rename,
        Label::Delete,
        Label::Copy,
        Label::Extract,
        Label::New,
        Label::Restore,
        Label::Rotate,
        Label::Rights,
        Label::Shortcut,
        Label::Sort,
    ];

    /// The Fluent selector key a host's Undo or Redo message picks its wording by.
    pub fn key(self) -> &'static str {
        match self {
            Label::Move => "move",
            Label::Rename => "rename",
            Label::Delete => "delete",
            Label::Copy => "copy",
            Label::Extract => "extract",
            Label::New => "new",
            Label::Restore => "restore",
            Label::Rotate => "rotate",
            Label::Rights => "rights",
            Label::Shortcut => "shortcut",
            Label::Sort => "sort",
        }
    }

    /// Whether an entry carries it, as its steps do not tell it ([`Undoable::Named`]).
    fn named(self) -> bool {
        matches!(self, Label::Shortcut | Label::Sort)
    }
}

impl Undoable {
    /// The undo of `src`, moved or copied, landed at `dest`; `link` is what a moved link said before.
    pub fn landed(
        (src, moved): (&Path, bool),
        dest: PathBuf,
        unlisted: bool,
        id: Option<FileId>,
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
            _ => Undoable::Copied(dest, copied),
        }
    }

    fn label(&self) -> Option<Label> {
        Some(match self {
            Undoable::Move { .. } | Undoable::Folder(..) | Undoable::Emptied(..) => Label::Move,
            Undoable::Named(label, _) => *label,
            Undoable::Rename { .. } => Label::Rename,
            Undoable::Trash(_) | Undoable::Binned { .. } => Label::Delete,
            Undoable::Copied(..) => Label::Copy,
            Undoable::Extracted(..) => Label::Extract,
            Undoable::Restored(..) => Label::Restore,
            Undoable::InZip { wrote, .. } => match wrote {
                ZipUndo::Added { made: true, .. } => Label::New,
                ZipUndo::Added { made: false, .. } => Label::Copy,
                ZipUndo::Deleted(_) => Label::Delete,
                ZipUndo::Renamed { .. } => Label::Rename,
            },
            Undoable::New(..) => Label::New,
            Undoable::Merged { .. } => Label::Restore,
            Undoable::Turned { .. } => Label::Rotate,
            Undoable::Allowed { .. } => Label::Rights,
            // Restores, with any file they sent to the bin ([`crate::removal`]).
            Undoable::Batch(items) if items.iter().any(|i| matches!(i, Undoable::Restored(..))) => {
                Label::Restore
            }
            Undoable::Batch(items) => return items.last()?.label(),
        })
    }

    /// Whether it renamed an item of `dir` within `dir` or made one there, so reversing it renames,
    /// removes or trashes that item alone.
    pub fn only_in(&self, dir: &Path) -> bool {
        match self {
            Undoable::Rename { from, to, .. } => {
                from.parent() == Some(dir) && to.parent() == Some(dir)
            }
            Undoable::New(p, _) => p.parent() == Some(dir),
            _ => false,
        }
    }

    /// The paths reversing it puts an item back at: a move's or rename's source, a deleted item's
    /// place.
    pub fn restores(&self) -> Vec<&Path> {
        match self {
            Undoable::Move { from, .. } | Undoable::Rename { from, .. } => vec![from],
            Undoable::Trash(t) | Undoable::Binned { old: t, .. } => vec![&t.original],
            Undoable::Merged { step, .. } => {
                (step.held().iter()).map(|t| t.original.as_path()).collect()
            }
            Undoable::Copied(..)
            | Undoable::Extracted(..)
            | Undoable::Restored(..)
            | Undoable::New(..)
            | Undoable::Folder(..)
            | Undoable::Emptied(..)
            | Undoable::Turned { .. }
            | Undoable::Allowed { .. }
            | Undoable::InZip { .. } => Vec::new(),
            Undoable::Batch(items) | Undoable::Named(_, items) => {
                items.iter().flat_map(Undoable::restores).collect()
            }
        }
    }

    /// The paths reversing it leaves with no item, a zip's entries below the zip's own path; none for
    /// a rename, whose item goes on under its old name.
    pub fn vacates(&self) -> Vec<PathBuf> {
        match self {
            Undoable::Move { to: p, .. }
            | Undoable::Copied(p, _)
            | Undoable::Extracted(p, _)
            | Undoable::Restored(p, _)
            | Undoable::New(p, _)
            | Undoable::Folder(p, _) => vec![p.clone()],
            Undoable::Trash(t) | Undoable::Binned { old: t, .. } => vec![t.files.clone()],
            Undoable::InZip {
                zip,
                wrote: crate::zipwrite::ZipUndo::Added { added, .. },
                ..
            } => added.roots.iter().map(|root| zip.join(root)).collect(),
            Undoable::Rename { .. }
            | Undoable::Merged { .. }
            | Undoable::Emptied(..)
            | Undoable::Turned { .. }
            | Undoable::Allowed { .. }
            | Undoable::InZip { .. } => Vec::new(),
            Undoable::Batch(items) | Undoable::Named(_, items) => {
                items.iter().flat_map(Undoable::vacates).collect()
            }
        }
    }

    /// The copies, shortcuts and extracted folders Undo Copy or Undo Extract sends to the Recycle
    /// Bin; none for an entry Undo names otherwise, such as a Restore that put a file back.
    pub fn landed_copies(&self) -> Vec<&Path> {
        fn copies<'a>(u: &'a Undoable, out: &mut Vec<&'a Path>) {
            match u {
                Undoable::Copied(p, _) | Undoable::Extracted(p, _) => out.push(p),
                Undoable::Batch(items) | Undoable::Named(_, items) => {
                    items.iter().for_each(|i| copies(i, out))
                }
                _ => {}
            }
        }
        let mut out = Vec::new();
        if matches!(
            self.label(),
            Some(Label::Copy | Label::Extract | Label::Shortcut)
        ) {
            copies(self, &mut out);
        }
        out
    }

    /// Whether reversing it acts on `path`, on an item inside it or on a folder holding it. A
    /// path inside a moved or renamed folder is not one: that folder moves back with or without it.
    fn touches(&self, path: &Path) -> bool {
        let near = |p: &Path| p.starts_with(path) || path.starts_with(p);
        match self {
            Undoable::Move { from, to, .. } | Undoable::Rename { from, to, .. } => {
                near(from) || to.starts_with(path)
            }
            Undoable::Folder(p, _) | Undoable::Emptied(p, _) => p.starts_with(path),
            Undoable::Trash(t) => near(&t.original),
            Undoable::Binned { old, at } => near(&old.original) || near(at),
            Undoable::Merged { from, rel, .. } => near(&from.bin.original.join(rel)),
            Undoable::Copied(p, _)
            | Undoable::Extracted(p, _)
            | Undoable::Restored(p, _)
            | Undoable::New(p, _) => near(p),
            Undoable::InZip { zip: p, .. }
            | Undoable::Turned { path: p, .. }
            | Undoable::Allowed { path: p, .. } => near(p),
            Undoable::Batch(items) | Undoable::Named(_, items) => {
                items.iter().any(|i| i.touches(path))
            }
        }
    }

    /// Rewrites `paths` as they were before this ran: one inside a moved or renamed item takes
    /// the item's old place.
    fn follow_back(&self, paths: &mut [PathBuf]) {
        match self {
            Undoable::Move { from, to, .. } | Undoable::Rename { from, to, .. } => {
                for p in paths {
                    if let Ok(rest) = p.strip_prefix(to)
                        && !rest.as_os_str().is_empty()
                    {
                        *p = from.join(rest);
                    }
                }
            }
            Undoable::Batch(items) | Undoable::Named(_, items) => {
                items.iter().rev().for_each(|i| i.follow_back(paths))
            }
            _ => {}
        }
    }

    /// Add to `out` the folders reversing this adds an entry to or takes
    /// one from, each once.
    fn dirs(&self, out: &mut Vec<PathBuf>) {
        let paths: Vec<&Path> = match self {
            Undoable::Move { from, to, .. } | Undoable::Rename { from, to, .. } => vec![from, to],
            Undoable::Trash(t) | Undoable::Binned { old: t, .. } => vec![&t.original],
            Undoable::Copied(p, _)
            | Undoable::Extracted(p, _)
            | Undoable::Restored(p, _)
            | Undoable::Folder(p, _)
            | Undoable::Emptied(p, _)
            | Undoable::New(p, _) => vec![p],
            Undoable::InZip { zip: p, .. }
            | Undoable::Turned { path: p, .. }
            | Undoable::Allowed { path: p, .. } => vec![p],
            Undoable::Merged { from, rel, .. } => {
                let at = from.bin.original.join(rel);
                if let Some(dir) = at.parent()
                    && !out.iter().any(|d| d == dir)
                {
                    out.push(dir.to_path_buf());
                }
                return;
            }
            Undoable::Batch(items) | Undoable::Named(_, items) => {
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

    /// Whether this entry survives dropping the bin items `gone`
    /// picks: a batch keeps the members that survive and survives while
    /// any is left; every other kind survives. A replaced file whose name another member took
    /// stays, for that member to see that it is gone.
    fn retain_trash(&mut self, gone: &impl Fn(&Trashed) -> bool) -> bool {
        match self {
            Undoable::Trash(t) | Undoable::Binned { old: t, .. } => !gone(t),
            Undoable::Batch(items) | Undoable::Named(_, items) => {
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

    /// Where a file that it replaced is in the bin.
    pub(crate) fn replaced(&self) -> Option<&PathBuf> {
        match self {
            Undoable::Binned { old, .. } => Some(&old.files),
            _ => None,
        }
    }

    /// The path reversing it takes a file from.
    fn takes(&self) -> Option<&PathBuf> {
        match self {
            Undoable::Move { to, .. } | Undoable::Copied(to, _) | Undoable::Restored(to, _) => {
                Some(to)
            }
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
    fn ready(&self) -> io::Result<()> {
        match self {
            Undoable::Binned { old, .. } => match still_binned(old) {
                Err(e) if settled(&e) && e.kind() == io::ErrorKind::NotFound => {
                    let gone = io::Error::new(e.kind(), tr!("undo-restore-why-held-gone"));
                    Err(lost_if(gone, true))
                }
                there => there.map(drop),
            },
            Undoable::Move { to, id, .. } => same_item(to, *id).map(drop),
            _ => Ok(()),
        }
    }

    /// The bin items reversing it puts back.
    fn binned<'a>(&'a self, out: &mut HashSet<&'a Path>) {
        match self {
            Undoable::Trash(t) | Undoable::Binned { old: t, .. } => {
                out.insert(&t.files);
            }
            Undoable::Merged { from, step, .. } => {
                out.insert(&from.bin.files);
                out.extend(step.held().map(|t| t.files.as_path()));
            }
            Undoable::Batch(items) | Undoable::Named(_, items) => {
                items.iter().for_each(|i| i.binned(out))
            }
            _ => {}
        }
    }

    /// Reverse it; a batch last member first, stopping at the first failure, adding to `out` what
    /// it did besides ([`Reversed`]). Erases nothing to make room in a bin. `bins` are where an undone copy or new file goes. An item its
    /// bin refuses ([`NoBin`]) fails the reversal unless `erase`, which removes it for good: a copy
    /// with everything in it, a new file alone. `since` is how a copied item got there
    /// ([`Undo::since`]).
    pub(crate) fn reverse(
        &self,
        bins: Option<&trash::Bins>,
        erase: bool,
        since: Since,
        out: &mut Reversed,
    ) -> io::Result<()> {
        let mut trash_in = |path: &Path, remove: fn(&Path) -> io::Result<()>| {
            // A job given up on during the check before has put its entry back to try again.
            if crate::progress::current().is_some_and(|m| m.cancelled()) {
                return Err(io::ErrorKind::Interrupted.into());
            }
            let bins = bins.ok_or_else(trash::NoTrash::error)?;
            match bins.trash_only(path, None) {
                Ok(t) => {
                    out.inverses.push(Undoable::Trash(t));
                    Ok(())
                }
                Err(e) if NoBin::refuses(&e) && erase => {
                    out.lost = true;
                    remove(path)
                }
                Err(e) if NoBin::refuses(&e) => Err(io::Error::new(
                    e.kind(),
                    NoBin {
                        path: path.to_path_buf(),
                        reason: e,
                    },
                )),
                Err(e) => Err(e),
            }
        };
        match self {
            Undoable::Move {
                from,
                to,
                listed,
                id,
                left,
                link,
            } => {
                same_item(to, *id)?;
                let never = std::sync::atomic::AtomicBool::new(false);
                let meter = crate::progress::current();
                let stop = meter.as_deref().map_or(&never, |m| &m.cancel);
                let name = Path::new(to.file_name().unwrap_or_default());
                let named = |e| crate::ops::in_tree(name, e);
                if let Some(left) = left
                    && std::fs::symlink_metadata(from).is_ok()
                {
                    same_item(from, Some(*left))?;
                    let stayed = crate::ops::merge_back(to, from, stop).map_err(named)?;
                    // The folder at `from` now holds more than the move took, so there is
                    // nothing to redo.
                    out.lost = true;
                    if !stayed.is_empty() {
                        out.unmerged.push(unmerged_text(from, to, &stayed));
                    }
                    return Ok(());
                }
                let unlisted = crate::hidden::is_listed(to) && to.parent() != from.parent();
                let said = (link.is_some())
                    .then(|| std::fs::read_link(to))
                    .transpose()?;
                let stayed = match link {
                    Some(says) => crate::trash::move_link_until(to, from, says, stop),
                    None => crate::trash::move_whole_until(to, from, stop),
                }
                .map_err(named)?;
                if !stayed.is_empty() {
                    // The move back crossed drives and left part at `to`: nothing to redo.
                    out.lost = true;
                    out.unmerged
                        .push(stayed.text(&name.to_string_lossy(), true));
                    return Ok(());
                }
                if let Err(e) = crate::hidden::carry(to, from) {
                    log::warn!(
                        "reprisefs: moved {} back, but not its .hidden line: {e}",
                        to.display()
                    );
                }
                if *listed && let Err(e) = crate::hidden::list(from) {
                    log::warn!(
                        "reprisefs: moved {} back, but could not hide it: {e}",
                        from.display()
                    );
                }
                out.inverses.push(Undoable::Move {
                    from: to.clone(),
                    to: from.clone(),
                    listed: unlisted,
                    id: file_id(from),
                    left: None,
                    link: said,
                });
                Ok(())
            }
            Undoable::Turned {
                path,
                cw,
                left,
                dates,
            } => {
                same_item(path, None)?;
                let (undo, replaced) = crate::turn::turn_back(path, *cw, *left, *dates)?;
                out.replaced.push(replaced);
                out.inverses.push(undo);
                Ok(())
            }
            Undoable::Allowed { path, items } => {
                let (back, changed) = crate::rights::take_back(path, items)?;
                out.unmerged.extend(changed);
                out.inverses.push(Undoable::Allowed {
                    path: path.clone(),
                    items: back.into(),
                });
                Ok(())
            }
            Undoable::Rename { from, to, id } => {
                same_item(to, *id)?;
                crate::hidden::rename(to, from)?;
                out.inverses.push(Undoable::Rename {
                    from: to.clone(),
                    to: from.clone(),
                    id: file_id(from),
                });
                Ok(())
            }
            Undoable::Trash(t) | Undoable::Binned { old: t, .. } => {
                let now = still_binned(t)?;
                // Only the bin's own entry missing is final: a folder gone at the original path
                // may be a drive that is not mounted.
                let stayed = trash::restore(&now).map_err(|e| match still_binned(t) {
                    Err(gone) if settled(&gone) => gone,
                    _ => e,
                })?;
                if !stayed.is_empty() {
                    // The rest stays listed in the bin: a Redo would bin the restored part beside it.
                    out.unmerged.push(stayed.text(&now.name, true));
                    out.lost = true;
                    return Ok(());
                }
                // Under the name shown, by which its entry's other steps know it.
                let at = match self {
                    Undoable::Binned { at, .. } => at,
                    _ => &t.original,
                };
                (out.inverses).push(Undoable::Copied(at.clone(), landed(at)));
                Ok(())
            }
            Undoable::Merged { from, rel, step } => {
                let shown = Path::new(from.bin.original.file_name().unwrap_or_default()).join(rel);
                let shown = shown.to_string_lossy();
                let path = shown.as_ref();
                match trash::unmerge(from, rel, step, since)? {
                    // Nothing goes back to redo: the Restore asked about each file.
                    trash::Unmerged::Back => out.lost = true,
                    trash::Unmerged::Stays {
                        why: trash::Stays::HeldGone,
                        ..
                    } if matches!(step, MergeStep::Binned(_)) => {
                        out.kept.push(tr!("undo-restore-binned-gone", path = path));
                    }
                    trash::Unmerged::Stays { why, held } => {
                        let why = why.to_string();
                        let why = why.as_str();
                        out.kept.push(match step {
                            MergeStep::Binned(_) => {
                                tr!("undo-restore-binned-stays", path = path, why = why)
                            }
                            MergeStep::Came { .. } => {
                                let held = if held { "yes" } else { "no" };
                                tr!("undo-restore-stays", path = path, held = held, why = why)
                            }
                        });
                    }
                    trash::Unmerged::HeldStays(why) => {
                        out.lost = true;
                        let why = why.to_string();
                        let why = why.as_str();
                        out.kept
                            .push(tr!("undo-restore-held-kept", path = path, why = why));
                    }
                }
                Ok(())
            }
            Undoable::Copied(path, landed) | Undoable::Restored(path, landed) => {
                let Some(l) = landed else {
                    return Err(Changed::error(path, since, true));
                };
                unchanged(path, l, since)?;
                trash_in(path, crate::ops::erase)
            }
            Undoable::Extracted(path, l) => {
                unchanged(path, l, Since::Extracted)?;
                trash_in(path, crate::ops::erase)
            }
            // A folder goes only while empty and a file goes to the trash,
            // so nothing the user put there since is lost.
            Undoable::New(path, id) => {
                let meta = same_item(path, *id)?;
                if meta.is_dir() {
                    if std::fs::read_dir(path)?.next().is_some() {
                        return Err(io::Error::new(
                            io::ErrorKind::DirectoryNotEmpty,
                            tr!("undo-folder-not-empty"),
                        ));
                    }
                    out.lost = true;
                    std::fs::remove_dir(path)
                } else {
                    // Not `ops::erase`: a folder swapped in since the check must not be emptied.
                    trash_in(path, |p| std::fs::remove_file(p))
                }
            }
            Undoable::Folder(path, id) => {
                if file_id(path) != Some(*id) {
                    return Ok(());
                }
                match std::fs::remove_dir(path) {
                    Ok(()) => out.lost = true,
                    Err(e) => log::info!("reprisefs: {} stays: {e}", path.display()),
                }
                Ok(())
            }
            Undoable::Emptied(path, mode) => {
                use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
                out.lost = true;
                match std::fs::DirBuilder::new().mode(0o700).create(path) {
                    Ok(()) => {
                        let mode = std::fs::Permissions::from_mode(mode & 0o7777);
                        std::fs::set_permissions(path, mode)
                    }
                    // What was in it goes back into the folder there now, over nothing.
                    Err(e)
                        if e.kind() == io::ErrorKind::AlreadyExists
                            && (std::fs::symlink_metadata(path)).is_ok_and(|m| m.is_dir()) =>
                    {
                        Ok(())
                    }
                    Err(e) => Err(e),
                }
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
            Undoable::Batch(items) | Undoable::Named(_, items) => items
                .iter()
                .rev()
                .try_for_each(|i| i.reverse(bins, erase, since, out)),
        }
    }

    /// The item it names; none for several steps.
    fn path(&self) -> &Path {
        match self {
            Undoable::Move { to, .. } | Undoable::Rename { to, .. } => to,
            Undoable::Trash(t) => &t.original,
            Undoable::Binned { at, .. } => at,
            Undoable::Copied(p, _)
            | Undoable::Extracted(p, _)
            | Undoable::Restored(p, _)
            | Undoable::New(p, _)
            | Undoable::Folder(p, _)
            | Undoable::Emptied(p, _)
            | Undoable::InZip { zip: p, .. }
            | Undoable::Turned { path: p, .. }
            | Undoable::Allowed { path: p, .. } => p,
            Undoable::Merged { rel, .. } => rel,
            Undoable::Batch(_) | Undoable::Named(..) => Path::new(""),
        }
    }

    /// What the failure `e` of its reversal does as one of `several` steps: a failure that is its own
    /// is noted in `out` ([`Reversed::passed`]) for the others to go on, any other is returned.
    fn pass_over(
        &self,
        e: io::Error,
        several: bool,
        since: Since,
        out: &mut Reversed,
    ) -> io::Result<()> {
        if !several || self.stops(&e) {
            return Err(e);
        }
        // The file waits in the bin, where Restore reaches it: no later Undo has to.
        let binned = matches!(self, Undoable::Trash(_) | Undoable::Binned { .. })
            && e.kind() == io::ErrorKind::AlreadyExists;
        let path = self.path();
        let folder = path.parent().and_then(Path::file_name).unwrap_or_default();
        let shown = Path::new(folder).join(path.file_name().unwrap_or_default());
        let shown = shown.to_string_lossy();
        let why = reprisekit::ioerr::why(&e);
        out.passed.push(Passed {
            line: match binned {
                true => tr!("undo-binned-stays", path = shown.as_ref()),
                false => tr!(
                    "undo-stays",
                    path = shown.as_ref(),
                    why = why.trim_end_matches('.')
                ),
            },
            again: (!binned && !settled(&e)).then(|| self.clone()),
        });
        out.redoing = since == Since::Restored;
        Ok(())
    }

    /// Whether its failure `e` ends an undo of several steps: a cancel, a drive that does not
    /// answer, a question to ask first, or a copy of what a zip lost that is still to go back.
    fn stops(&self, e: &io::Error) -> bool {
        matches!(
            e.kind(),
            io::ErrorKind::Interrupted | io::ErrorKind::TimedOut
        ) || NoBin::of(e).is_some()
            || CopyKept::of(e).is_some()
            || self.holds_copy()
            // The steps of a Restore's merge go on by themselves ([`Reversed::kept`]): what fails
            // one fails all.
            || matches!(self, Undoable::Merged { .. })
    }

    /// Add to `out` the copies its Deletes in zips keep ([`crate::zipwrite::Kept`]).
    fn copies(&self, out: &mut Vec<PathBuf>) {
        match self {
            Undoable::InZip {
                wrote: ZipUndo::Deleted(kept),
                ..
            } => out.push(kept.copy.clone()),
            Undoable::Batch(items) | Undoable::Named(_, items) => {
                items.iter().for_each(|i| i.copies(out))
            }
            _ => {}
        }
    }

    /// Whether it is a Delete in a zip whose copy is still a file: the copy is all that holds what
    /// the Delete took out, so the step stays until it lands or the copy is set out.
    fn holds_copy(&self) -> bool {
        match self {
            Undoable::InZip {
                wrote: ZipUndo::Deleted(kept),
                ..
            } => std::fs::symlink_metadata(&kept.copy).is_ok_and(|meta| meta.is_file()),
            _ => false,
        }
    }

    /// The step a Redo's reversal recorded, as the entry it redid (`label`) records it: an item
    /// put back from the bin is an extraction, a restored item or a new file again.
    fn redone_as(self, label: Option<Label>) -> Undoable {
        match (self, label) {
            (Undoable::Copied(p, Some(l)), Some(Label::Extract)) => Undoable::Extracted(p, l),
            (Undoable::Copied(p, l), Some(Label::Restore)) => Undoable::Restored(p, l),
            (Undoable::Copied(p, _), Some(Label::New)) => {
                let id = file_id(&p);
                Undoable::New(p, id)
            }
            (u, _) => u,
        }
    }

    /// Add to `out` its rewrites of zips, a batch's in the order they ran.
    fn rewrites(&self, out: &mut Vec<(PathBuf, Rewrote)>) {
        match self {
            Undoable::InZip { zip, rewrote, .. } => out.push((zip.clone(), *rewrote)),
            Undoable::Batch(items) | Undoable::Named(_, items) => {
                items.iter().for_each(|i| i.rewrites(out))
            }
            _ => {}
        }
    }

    /// Points each of its Deletes in the zip `at` that expects the file `r` read at the one `r`
    /// left there, saying whether one moved.
    fn explained(&mut self, (at, r): (&Path, Rewrote)) -> bool {
        match self {
            Undoable::InZip {
                zip,
                wrote: ZipUndo::Deleted(kept),
                ..
            } if zip == at && kept.zip == r.read && kept.zip != r.left => {
                kept.zip = r.left;
                true
            }
            Undoable::Batch(items) | Undoable::Named(_, items) => {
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
                if r.left.id != r.read.id && *id == Some(r.left.id) && *to == t.at {
                    *id = Some(NO_FILE);
                } else if *id == Some(r.read.id) {
                    *id = Some(r.left.id);
                }
            }
            Undoable::Batch(items) | Undoable::Named(_, items) => {
                (items.iter_mut().rev()).for_each(|i| i.follow_turn(r, t));
            }
            Undoable::Copied(p, l) | Undoable::Restored(p, l) => t.landed_in(p, l.as_mut(), r),
            Undoable::Extracted(p, l) => t.landed_in(p, Some(l), r),
            Undoable::Merged {
                from,
                rel,
                step: MergeStep::Came { landed, .. },
            } => t.landed_in(&from.bin.original.join(rel), landed.as_mut(), r),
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

    /// The single steps that reverse it, in the order they run: a batch's members last first.
    fn into_steps(self, out: &mut Vec<Undoable>) {
        match self {
            Undoable::Batch(items) | Undoable::Named(_, items) => {
                items.into_iter().rev().for_each(|i| i.into_steps(out))
            }
            step => out.push(step),
        }
    }
}

/// An entry taken off the [`UndoStack`] to reverse step by step.
pub struct Undo {
    id: EntryId,
    steps: Vec<Undoable>,
    batch: bool,
    /// The entries below it when it was taken, and the stack's [`UndoStack::clear`] count then.
    below: Vec<EntryId>,
    epoch: u64,
    /// Taken off the Redo list.
    redoing: bool,
    /// The label of the entry an Undo took, or of the one a Redo redoes ([`Redo::label`]).
    label: Option<Label>,
    /// [`UndoStack::actions`] when it was taken.
    actions: u64,
}

/// One step of an [`Undo`], to reverse after those before it.
#[derive(Clone, Debug)]
pub struct Step {
    pub step: Undoable,
    several: bool,
    erase: bool,
    since: Since,
    /// The later step that puts a file at the name this one takes one from, with its `kept_out`.
    next: Option<(Undoable, Arc<AtomicBool>)>,
    /// The step that has it as `next` was passed over, and its file still has the name.
    kept_out: Arc<AtomicBool>,
    /// It renames a file on from the hidden name an earlier step gives it, as names that swap go
    /// through one ([`crate::batchrename::steps`]).
    carried: bool,
    /// Stopping before it would leave a name empty or a file under a hidden one ([`Undo::amid`]).
    pub(crate) amid: bool,
}

impl Step {
    /// Tests: a step of a copy's undo that runs by itself.
    #[cfg(test)]
    pub(crate) fn alone(step: Undoable) -> Step {
        Step {
            step,
            several: false,
            erase: false,
            since: Since::Copied,
            next: None,
            kept_out: Arc::default(),
            carried: false,
            amid: false,
        }
    }

    /// Reverses it ([`Undoable::reverse`]). A step whose name a later one fills first looks whether
    /// that one still can: if not, its file stays where it is and is named, for the name never to be
    /// left empty.
    pub fn reverse(&self, bins: Option<&trash::Bins>, out: &mut Reversed) -> io::Result<()> {
        // An earlier step was passed over and said so: the file that took its name, as this one is
        // gone, or the one to rename on.
        let given_up = match &self.step {
            Undoable::Rename { to, .. } if self.carried => {
                std::fs::symlink_metadata(to).is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
            }
            _ => self.kept_out.load(Ordering::Relaxed),
        };
        let from = out.inverses.len();
        let done = match given_up {
            true => Ok(()),
            false => {
                let next = self.next.as_ref().map_or(Ok(()), |(next, _)| next.ready());
                // The bin records the file's own name, which `path` may have in another case.
                let own = match (&self.next, &self.step) {
                    (Some(_), Undoable::Copied(path, landed)) => {
                        let path = path.with_file_name(trash::own_name(path));
                        Some(Undoable::Copied(path, *landed))
                    }
                    _ => None,
                };
                let step = own.as_ref().unwrap_or(&self.step);
                match next.and_then(|()| step.reverse(bins, self.erase, self.since, out)) {
                    Err(e) => {
                        let own = self.several && !self.step.stops(&e);
                        let shown = own.then(|| self.shown_again(out)).flatten();
                        let step = shown.as_ref().unwrap_or(&self.step);
                        step.pass_over(e, self.several, self.since, out)?;
                        if let Some((_, kept_out)) = &self.next {
                            kept_out.store(true, Ordering::Relaxed);
                        }
                        Ok(())
                    }
                    done => done,
                }
            }
        };
        if let Some(at) = self.next.as_ref().and_then(|(next, _)| next.fills()) {
            for u in &mut out.inverses[from..] {
                if let Undoable::Trash(t) = u {
                    let (old, at) = (t.clone(), at.clone());
                    *u = Undoable::Binned { old, at };
                }
            }
        }
        done
    }
}

impl Step {
    /// Gives the file that a [`Step::carried`] step could not rename on the first free numbering of
    /// the name it was to have, and returns the step that renames it from there.
    fn shown_again(&self, out: &mut Reversed) -> Option<Undoable> {
        let Undoable::Rename { from, to, id } = &self.step else {
            return None;
        };
        if !self.carried || same_item(to, *id).is_err() {
            return None;
        }
        let name = from.file_name()?;
        let folder = std::fs::symlink_metadata(to).is_ok_and(|m| m.is_dir());
        let free = crate::names::numbered_as(name, folder).take(1000);
        for shown in free.map(|name| from.with_file_name(name)) {
            match crate::hidden::rename(to, &shown) {
                Ok(()) => {
                    let id = file_id(&shown);
                    // A Redo goes back through the hidden name.
                    out.inverses.push(Undoable::Rename {
                        from: to.clone(),
                        to: shown.clone(),
                        id,
                    });
                    return Some(Undoable::Rename {
                        from: from.clone(),
                        to: shown,
                        id,
                    });
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => {
                    log::warn!("reprisefs: {} keeps its hidden name: {e}", to.display());
                    return None;
                }
            }
        }
        None
    }
}

impl Undo {
    /// The steps, in the order they are reversed.
    pub fn steps(&self) -> &[Undoable] {
        &self.steps
    }

    /// Whether it came off the Redo list ([`UndoStack::take_redo`]).
    pub fn redoing(&self) -> bool {
        self.redoing
    }

    /// How a copied item its steps take away got there: one off the Redo list is one Undo put
    /// back from the bin.
    pub fn since(&self) -> Since {
        match (self.redoing, self.label) {
            (true, _) => Since::Restored,
            (false, Some(Label::Restore)) => Since::BinRestored,
            (false, _) => Since::Copied,
        }
    }

    /// What its reversed steps leave for the other way ([`UndoStack::turn`]).
    fn turn(&self, reversed: Reversed) -> Turn {
        Turn {
            history: self.id.history,
            epoch: self.epoch,
            actions: self.actions,
            redoing: self.redoing,
            label: self.label,
            inverses: reversed.inverses,
            lost: reversed.lost,
        }
    }

    /// The copies its steps from the `from`th on keep ([`crate::zipwrite::Kept`]).
    fn copies(&self, from: usize) -> Vec<PathBuf> {
        let mut out = Vec::new();
        (self.steps.iter().skip(from)).for_each(|s| s.copies(&mut out));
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

    /// For each step, the earlier one that leaves its file under the hidden name this one renames it
    /// on from ([`Step::carried`]).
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
    /// or a file has a hidden one until that is done.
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
        let stay: HashSet<&Path> = (passed.iter())
            .filter_map(|i| self.steps.get(*i).map(Undoable::path))
            .collect();
        let mut seen = HashSet::new();
        (self.steps.iter().zip(self.carried()).take(done))
            .filter(|(step, carried)| {
                carried.is_none() && !matches!(step, Undoable::Folder(..) | Undoable::Emptied(..))
            })
            .map(|(step, _)| step.path())
            .filter(|path| !stay.contains(path) && seen.insert(*path))
            .collect()
    }

    /// The steps to reverse, in order; `erase` removes for good what its Recycle Bin refuses.
    pub fn run(&self, erase: bool) -> Vec<Step> {
        let amid = self.amid();
        let carried = self.carried();
        let mut fills: HashMap<&PathBuf, (Undoable, Arc<AtomicBool>)> = HashMap::new();
        let mut run: Vec<Step> = Vec::new();
        // From the last on, so that `fills` holds the later steps only.
        for (i, step) in self.steps.iter().enumerate().rev() {
            let kept_out = Arc::default();
            run.push(Step {
                step: step.clone(),
                several: self.several(),
                erase,
                since: self.since(),
                next: step.takes().and_then(|p| fills.get(p)).cloned(),
                carried: carried[i].is_some(),
                amid: amid[i],
                kept_out: Arc::clone(&kept_out),
            });
            fills.extend(step.fills().map(|p| (p, (step.clone(), kept_out))));
        }
        run.reverse();
        run
    }

    /// Reverses the steps in order up to the first failure that stops them
    /// ([`Undoable::pass_over`]): how many it got through, that failure, and what they did
    /// besides.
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

    /// What goes back on the stack once the first `done` steps were reversed and the next one
    /// failed with `error`, or a cancel stopped there (`None`), with where it goes ([`Undo::left`]).
    /// `passed` are those of the first steps that failed alone and may still go back.
    fn leftover(
        mut self,
        done: usize,
        error: Option<&io::Error>,
        passed: Vec<Undoable>,
    ) -> Option<Leftover> {
        let (id, epoch, below) = (self.id, self.epoch, std::mem::take(&mut self.below));
        let (redoing, label, actions) = (self.redoing, self.label, self.actions);
        let asked = error.and_then(NoBin::of).is_some();
        let item = self.left(done, error, passed)?;
        Some(Leftover {
            id,
            item,
            below,
            epoch,
            asked,
            redoing,
            label,
            actions,
        })
    }

    /// What goes back on the stack once the first `done` steps were reversed and the next one
    /// failed with `error`, or a cancel stopped there (`None`). A step its Recycle Bin refused
    /// ([`NoBin`]) keeps the rest for an Undo that erases; a Delete in a zip whose copy is still
    /// there, a job given up on as not responding and a cancel keep it to try again. A failure
    /// no retry changes ([`settled`]) drops the failed step and keeps a batch's rest; any other
    /// keeps a batch's rest with the failed step first and drops a single step.
    pub fn left(
        self,
        done: usize,
        error: Option<&io::Error>,
        passed: Vec<Undoable>,
    ) -> Option<Undoable> {
        let holds_copy = self.steps.get(done).is_some_and(Undoable::holds_copy);
        let (keep, from) = match error {
            None => (true, done),
            Some(e) if e.kind() == io::ErrorKind::TimedOut || NoBin::of(e).is_some() => {
                (true, done)
            }
            Some(e) if CopyKept::of(e).is_some() || holds_copy => (true, done),
            Some(e) if settled(e) => (self.batch, done + 1),
            Some(_) => (self.batch, done),
        };
        let carried = self.carried();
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
                _ => {}
            }
        }
        rest.extend(passed);
        if keep {
            rest.extend(steps.skip(from - done));
        }
        rest.extend(made);
        if rest.is_empty() {
            return None;
        }
        rest.reverse();
        match (self.label.filter(|l| l.named()), self.batch) {
            (Some(label), _) => Some(Undoable::Named(label, rest)),
            (None, true) => Some(Undoable::Batch(rest)),
            (None, false) => rest.pop(),
        }
    }
}

/// What an undo left, on its way back to the stack ([`UndoStack::restore`]).
#[derive(Clone)]
struct Leftover {
    id: EntryId,
    item: Undoable,
    below: Vec<EntryId>,
    epoch: u64,
    /// Its Recycle Bin refused it ([`NoBin`]): it goes on top, where the question about it is.
    asked: bool,
    /// Back on the Redo list, under this label, unless a new action came since `actions`.
    redoing: bool,
    label: Option<Label>,
    actions: u64,
}

/// What an undo's reversed steps leave for the other way ([`UndoStack::turn`]).
#[derive(Clone)]
struct Turn {
    history: u64,
    epoch: u64,
    actions: u64,
    redoing: bool,
    label: Option<Label>,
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
                return io::Error::other(tr!("archive-undo-set-out", why = why, copy = copy));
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
pub struct CopyKept(String);

impl CopyKept {
    fn new(why: &str, copy: &Path) -> Self {
        let copy = shown_path(copy);
        CopyKept(tr!("archive-undo-kept", why = why, copy = copy))
    }

    pub fn of(e: &io::Error) -> Option<&CopyKept> {
        e.get_ref()?.downcast_ref()
    }
}

impl std::fmt::Display for CopyKept {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ZipFile {
    pub dev: u64,
    pub ino: u64,
    pub len: u64,
    /// Seconds and nanoseconds.
    pub mtime: (i64, i64),
}

impl ZipFile {
    pub fn of(m: &std::fs::Metadata) -> Self {
        ZipFile {
            dev: m.dev(),
            ino: m.ino(),
            len: m.len(),
            mtime: (m.mtime(), m.mtime_nsec()),
        }
    }
}

/// A rewrite of a zip: the file at its path it read, and the one it left there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rewrote {
    pub read: ZipFile,
    pub left: ZipFile,
}

/// The modification times, in seconds and nanoseconds, of a picture turned in its file: `was`
/// before the turn, which Undo gives back, and `left` after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
    pub id: FileId,
    mode: u32,
    size: u64,
    pub(crate) mtime: (i64, i64),
}

impl Stamp {
    pub fn of(m: &std::fs::Metadata) -> Stamp {
        Stamp {
            id: (m.dev(), m.ino()),
            mode: m.mode(),
            size: m.size(),
            mtime: (m.mtime(), m.mtime_nsec()),
        }
    }

    /// Its share of the [`contents`] of an item it is at `rel` in.
    fn share(&self, rel: &Path) -> u64 {
        let file = (self.size, self.mtime.0, self.mtime.1);
        entry_sum(rel, self.id.1, self.mode, Some(file))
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
    /// A line per entry an Undo of a Restore's merge left where it found it.
    pub kept: Vec<String>,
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
    /// The step, when another try may still take it back.
    again: Option<Undoable>,
}

impl Reversed {
    /// Adds what a later step's reversal did.
    pub fn extend(&mut self, later: Reversed) {
        self.rewrote.extend(later.rewrote);
        self.replaced.extend(later.replaced);
        self.inverses.extend(later.inverses);
        self.lost |= later.lost;
        self.unmerged.extend(later.unmerged);
        self.kept.extend(later.kept);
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
        let passed = self.passed.iter_mut();
        passed.filter_map(|p| p.again.take()).collect()
    }

    /// The warning box, title and text, naming what the steps left where they found it, if any.
    pub fn unmerged_box(&self) -> Option<(String, Message)> {
        let list = |lines: &[&str], within: &dyn Fn(&str) -> String| {
            let (shown, rest) = lines.split_at(lines.len().min(crate::ops::LeftOut::NAMED));
            let shown: Vec<_> = shown.iter().map(|line| on_a_line(line)).collect();
            (!lines.is_empty()).then(|| Message::list(&shown, rest.len()).within(within))
        };
        let kept: Vec<&str> = self.kept.iter().map(String::as_str).collect();
        let kept = list(&kept, &|items| tr!("undo-restore-part", items = items));
        let passed: Vec<&str> = self.passed.iter().map(|p| p.line.as_str()).collect();
        let what = if self.redoing { "redo" } else { "undo" };
        let passed = list(&passed, &|items| {
            tr!("undo-part", what = what, items = items)
        });
        let text =
            (self.unmerged.iter().cloned().chain(kept).chain(passed)).reduce(Message::then)?;
        Some((tr!("undo-move-part-title"), text))
    }
}

/// The text naming what the Undo of a move from `into` to `from` left in `from` ([`Unmerged`]).
fn unmerged_text(into: &Path, from: &Path, stayed: &crate::ops::Unmerged) -> Message {
    let name = Path::new(from.file_name().unwrap_or_default());
    let lines: Vec<String> = (stayed.named.iter())
        .map(|(p, why)| {
            let path = match p.as_os_str().is_empty() {
                true => name.to_path_buf(),
                false => name.join(p),
            };
            let path = path.to_string_lossy();
            on_a_line(&match why {
                Some(why) => why.line(&path),
                None => tr!("undo-kept-taken", path = path.as_ref()),
            })
        })
        .collect();
    let shown = |p: &Path| on_a_line(&shown_path(p));
    let (folder, kept) = (shown(into), shown(from.parent().unwrap_or(Path::new("/"))));
    Message::list(&lines, stayed.more).within(|items| match &stayed.stopped {
        None => tr!(
            "undo-move-part",
            folder = folder.as_str(),
            kept = kept.as_str(),
            items = items
        ),
        Some(why) => tr!(
            "undo-move-stopped",
            folder = folder.as_str(),
            why = on_a_line(why),
            kept = kept.as_str(),
            items = items
        ),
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
        return Err(replaced(&t.files));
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
fn same_item(path: &Path, id: Option<FileId>) -> io::Result<std::fs::Metadata> {
    let meta = std::fs::symlink_metadata(path).map_err(|e| match e.kind() {
        io::ErrorKind::NotFound => {
            let label = crate::bincap::label(path);
            let gone = io::Error::new(e.kind(), tr!("undo-item-gone", name = label));
            let there = match id {
                Some((dev, _)) => on_drive(path, dev),
                None => folder_there(path),
            };
            lost_if(gone, there)
        }
        _ => e,
    })?;
    if id.is_some_and(|id| id != (meta.dev(), meta.ino())) {
        return Err(replaced(path));
    }
    Ok(meta)
}

/// Whether the nearest folder above `path` that exists is on the drive `dev`, so an item recorded
/// there that is not found is gone, and not on a drive that is not mounted.
fn on_drive(path: &Path, dev: u64) -> bool {
    (path.ancestors().skip(1))
        .find_map(|a| std::fs::metadata(a).ok())
        .is_some_and(|m| m.dev() == dev)
}

/// Whether the folder holding `path` is there with its drive mounted, so an item recorded with no
/// [`FileId`] that is not found is gone. A drive that is not mounted leaves no folder (udisks
/// removes it) or the mount point an fstab line or a systemd mount unit names, matched with links
/// resolved. A drive mounted by hand on a folder of its own leaves no such record, so an item on it
/// counts as gone while the drive is away.
fn folder_there(path: &Path) -> bool {
    let dir = path
        .parent()
        .and_then(|dir| std::fs::canonicalize(dir).ok());
    dir.is_some_and(|dir| {
        dir.is_dir() && {
            let fstab = std::fs::read("/etc/fstab").unwrap_or_default();
            let dirs = MOUNT_UNIT_DIRS.map(Path::new);
            let points: Vec<PathBuf> = (fstab_points(&fstab).into_iter())
                .chain(unit_points(&dirs, LOCAL_UNIT_DIRS))
                .collect();
            !mount_point_away(&dir, &points, trash::read_mount_table)
        }
    })
}

/// The folders systemd reads system units from, most binding first.
const MOUNT_UNIT_DIRS: [&str; 4] = [
    "/etc/systemd/system",
    "/run/systemd/system",
    "/usr/local/lib/systemd/system",
    "/usr/lib/systemd/system",
];

/// How many of [`MOUNT_UNIT_DIRS`] hold the admin's own units, which count without a link.
const LOCAL_UNIT_DIRS: usize = 2;

/// The mount points the `.mount` and `.automount` units in `dirs` (most binding first) name.
/// Only the first copy of a name counts, so an empty or `/dev/null` copy masks the later ones. A
/// unit past the first `local` folders counts only when a `.wants` or `.requires` folder links it.
fn unit_points(dirs: &[&Path], local: usize) -> Vec<PathBuf> {
    let entries = |dir: &Path| std::fs::read_dir(dir).into_iter().flatten().flatten();
    let mut wired = HashSet::new();
    let mut units = Vec::new();
    let mut seen = HashSet::new();
    for (i, dir) in dirs.iter().enumerate() {
        for e in entries(dir) {
            let name = e.file_name();
            let ext = Path::new(&name).extension();
            if ext.is_some_and(|x| x == "wants" || x == "requires") {
                wired.extend(entries(&e.path()).map(|w| w.file_name()));
            } else if ext.is_some_and(|x| x == "mount" || x == "automount")
                && seen.insert(name.clone())
            {
                units.push((i < local, name, e.path()));
            }
        }
    }
    (units.into_iter())
        .filter(|(local, name, _)| *local || wired.contains(name))
        .filter_map(|(_, _, path)| unit_where(&std::fs::read(path).ok()?))
        .collect()
}

/// The mount points the lines of `fstab` list, leaving out the commented ones.
fn fstab_points(fstab: &[u8]) -> Vec<PathBuf> {
    (fstab.split(|&b| b == b'\n'))
        .filter(|line| !line.trim_ascii_start().starts_with(b"#"))
        .flat_map(|line| crate::places::mount_table(line).into_iter().map(|(m, _)| m))
        .collect()
}

/// The absolute path a systemd mount or automount unit's `Where=` line names.
fn unit_where(unit: &[u8]) -> Option<PathBuf> {
    String::from_utf8_lossy(unit).lines().find_map(|line| {
        let (key, value) = line.split_once('=')?;
        let value = value.trim();
        (key.trim() == "Where" && value.starts_with('/')).then(|| PathBuf::from(value))
    })
}

/// Whether `dir` is one of the mount points `points` with no drive on top of it in the mount
/// table `table` returns ([`trash::nothing_mounted_at`]).
fn mount_point_away(dir: &Path, points: &[PathBuf], table: impl FnOnce() -> Vec<u8>) -> bool {
    points.iter().any(|m| m == dir) && trash::nothing_mounted_at(&table(), dir)
}

/// `e` as [`Lost`] when it is a NotFound and the place that held the item is `there`.
fn lost_if(e: io::Error, there: bool) -> io::Error {
    if e.kind() == io::ErrorKind::NotFound && there {
        io::Error::new(io::ErrorKind::NotFound, Lost(reprisekit::ioerr::why(&e)))
    } else {
        e
    }
}

fn replaced(path: &Path) -> io::Error {
    io::Error::new(
        io::ErrorKind::NotFound,
        Lost(tr!("undo-item-replaced", name = crate::bincap::label(path))),
    )
}

/// Why Undo stopped at an item that is gone or was replaced since it was recorded.
#[derive(Debug)]
struct Lost(String);

impl std::fmt::Display for Lost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Lost {}

/// Whether a step failed with `e` for good: its item changed ([`Changed`]), is gone or was
/// replaced ([`Lost`]) since, so a retry fails the same way.
fn settled(e: &io::Error) -> bool {
    e.get_ref()
        .is_some_and(|e| e.is::<Changed>() || e.is::<Lost>())
}

/// A copy as it landed: its [`FileId`], and the fingerprint of everything in it then
/// ([`contents`]), which an edit, an addition or a removal in it since changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
            if self.id != r.read.id {
                return false;
            }
            self.id = r.left.id;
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
        Traced {
            at: r.path.clone(),
            landed: false,
        }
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
/// landed (`since`).
fn unchanged(path: &Path, l: &Landed, since: Since) -> io::Result<()> {
    same_item(path, Some(l.id))?;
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
        io::Error::other(Changed {
            name,
            since,
            unread,
        })
    }
}

impl std::fmt::Display for Changed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let since = match self.since {
            Since::Copied => "copied",
            Since::Extracted => "extracted",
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
    Some(Landed {
        id: file_id(path)?,
        contents: contents(path, Walk::ToEnd).ok()?,
    })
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

/// A fingerprint of `path` and everything in it: each entry's path under `path`, inode and type,
/// and a file's or link's size and modification time. Change times and folder times stay out,
/// since a rename and its undo move them without changing anything in the copy.
pub(crate) fn contents(path: &Path, walk: Walk) -> io::Result<u64> {
    let mut sum = 0u64;
    let mut todo = vec![PathBuf::new()];
    while let Some(rel) = todo.pop() {
        // Not `path.join("")`: its trailing slash would follow a link at `path`.
        let at = if rel.as_os_str().is_empty() {
            path.to_path_buf()
        } else {
            path.join(&rel)
        };
        walk.step()?;
        #[cfg(test)]
        crate::testfs::slow::crawl(&at);
        let m = std::fs::symlink_metadata(&at)?;
        let file = (!m.is_dir()).then(|| (m.size(), m.mtime(), m.mtime_nsec()));
        sum = sum.wrapping_add(entry_sum(&rel, m.ino(), m.mode(), file));
        if m.is_dir() {
            for e in std::fs::read_dir(&at)? {
                todo.push(rel.join(e?.file_name()));
            }
        }
    }
    Ok(sum)
}

/// [`contents`] of `name` in the open folder `dir`, each folder in it opened from its parent's
/// descriptor through no link.
pub(crate) fn contents_at(
    dir: std::os::fd::BorrowedFd,
    name: &std::ffi::CStr,
    walk: Walk,
) -> io::Result<u64> {
    use crate::ops::at::{open_dir, stat_at, stat_fd};
    use std::os::unix::ffi::OsStrExt;
    use std::rc::Rc;
    let mut sum = 0u64;
    let mut todo = vec![(
        PathBuf::new(),
        Rc::new(dir.try_clone_to_owned()?),
        name.to_owned(),
    )];
    while let Some((rel, parent, name)) = todo.pop() {
        use std::os::fd::AsFd;
        walk.step()?;
        let st = stat_at(parent.as_fd(), &name)?;
        if st.st_mode & libc::S_IFMT != libc::S_IFDIR {
            let file = Some((st.st_size as u64, st.st_mtime, st.st_mtime_nsec));
            sum = sum.wrapping_add(entry_sum(&rel, st.st_ino, st.st_mode, file));
            continue;
        }
        // The folder's id is read off the folder opened, whose entries are the ones summed.
        let fd = Rc::new(open_dir(parent.as_fd(), &name, false)?);
        let st = stat_fd(fd.as_fd())?;
        sum = sum.wrapping_add(entry_sum(&rel, st.st_ino, st.st_mode, None));
        for (child, _) in crate::ops::entries_at(fd.as_fd())? {
            let child_rel = rel.join(std::ffi::OsStr::from_bytes(child.to_bytes()));
            todo.push((child_rel, fd.clone(), child));
        }
    }
    Ok(sum)
}

/// One entry's share of [`contents`]: its path under the top, inode and type, and for a file or
/// link its size and modification time. A sum, so the order a folder lists in does not count.
fn entry_sum(rel: &Path, ino: u64, mode: u32, file: Option<(u64, i64, i64)>) -> u64 {
    use std::os::unix::ffi::OsStrExt;
    let mut h = Fnv::default();
    h.write(rel.as_os_str().as_bytes());
    h.write(&[0]);
    h.write(&ino.to_le_bytes());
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
const NO_FILE: FileId = (u64::MAX, u64::MAX);

/// `path`'s own [`FileId`], a link's rather than its target's.
pub fn file_id(path: &Path) -> Option<FileId> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    Some((meta.dev(), meta.ino()))
}

/// One entry of an [`UndoStack`], the same while what an undo left of it is put back: a question
/// about it names it, so its answer never reaches a newer entry. `history` is the stack's
/// [`UndoStack::nonce`], so no id outlives the history it was made in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EntryId {
    history: u64,
    n: u64,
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
        Ok(EntryId {
            history: history.parse().map_err(|_| ())?,
            n: n.parse().map_err(|_| ())?,
        })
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
        }
    }
}

/// The index of the newest of `entries`, oldest first, that acts on an `erased` path, as each
/// path was before the entries after it ran.
fn newest_hit<'a>(
    entries: impl DoubleEndedIterator<Item = &'a Undoable> + ExactSizeIterator,
    erased: &[PathBuf],
) -> Option<usize> {
    let mut paths = erased.to_vec();
    for (i, u) in entries.enumerate().rev() {
        if paths.iter().any(|p| u.touches(p)) {
            return Some(i);
        }
        u.follow_back(&mut paths);
    }
    None
}

/// A whole operation's worth of undos as one entry: none for an empty batch, the operation itself
/// for a single one.
fn one_entry(mut batch: Vec<Undoable>) -> Option<Undoable> {
    match batch.len() {
        0 => None,
        1 => batch.pop(),
        _ => Some(Undoable::Batch(batch)),
    }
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
        let id = EntryId {
            history: self.nonce,
            n: self.pushed,
        };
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

    /// Push a whole operation's worth of undos as one entry ([`one_entry`]); an empty batch
    /// pushes nothing and keeps the Redo list.
    pub fn push_all(&mut self, batch: Vec<Undoable>) {
        if let Some(u) = one_entry(batch) {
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

    /// Drop the undos that would put back an item that has left the
    /// trash from `files` (its path under `files/`), restored or deleted
    /// for good, so it is no longer there to put back; a batch keeps whatever
    /// survives.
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
        let mut batch = matches!(entry, Undoable::Batch(_));
        let mut steps = Vec::new();
        entry.into_steps(&mut steps);
        batch |= steps.len() > 1;
        Undo {
            id,
            steps,
            batch,
            below,
            epoch: self.epoch,
            redoing,
            label,
            actions: self.actions,
        }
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

    /// What `undo` left once its first `done` steps were reversed ([`Undo::leftover`]), back
    /// where it was taken from ([`UndoStack::restore`]). Returns the entry put back.
    pub fn put_back(
        &mut self,
        undo: Undo,
        done: usize,
        error: Option<&io::Error>,
    ) -> Option<EntryId> {
        self.restore(undo.leftover(done, error, Vec::new())?)
    }

    /// The reversal of what an undo reversed, the other way: a Redo's goes back on top of the
    /// history as the entry it redid; an Undo's goes on top of the Redo list, unless a new action
    /// came since it was taken. An Undo that leaves nothing to redo ([`Reversed::lost`]) drops the
    /// Redo list. Nothing after a [`UndoStack::clear`] or once the history started over.
    fn turn(&mut self, t: Turn) {
        if (t.history, t.epoch) != (self.nonce, self.epoch) {
            return;
        }
        if t.redoing {
            let redone = t.inverses.into_iter().map(|u| u.redone_as(t.label));
            let redone: Vec<_> = redone.collect();
            let redone = match t.label.filter(|l| l.named()) {
                Some(label) if !redone.is_empty() => Some(Undoable::Named(label, redone)),
                _ => one_entry(redone),
            };
            if let Some(u) = redone {
                self.add(u);
            }
            return;
        }
        if t.lost {
            self.redo.clear();
        }
        if t.lost || t.actions != self.actions {
            return;
        }
        if let (Some(label), Some(item)) = (t.label, one_entry(t.inverses)) {
            self.pushed += 1;
            let id = EntryId {
                history: self.nonce,
                n: self.pushed,
            };
            self.redo.push(Redo { id, item, label });
            self.trim();
        }
    }

    /// `left` back where it was taken from: above the highest entry that was below it then, under
    /// the entries pushed since. Nothing after a [`UndoStack::clear`] or once the history started
    /// over, or when the cap drops it. What its Recycle Bin refused ([`NoBin`]) goes on top
    /// instead, since the question about it is up now. An entry already back, from a write that
    /// landed though it reported a failure, stays as it is. A Redo's goes back on top of the Redo
    /// list, unless a new action came since or its Recycle Bin refused it, which drops it.
    fn restore(&mut self, left: Leftover) -> Option<EntryId> {
        let id = left.id;
        if (id.history, left.epoch) != (self.nonce, self.epoch) {
            return None;
        }
        if left.redoing {
            // A bin that refuses the item now refuses it at every Redo, and Redo never erases.
            if left.asked {
                return None;
            }
            // A Redo holds every other undo off, so only a new action changed the list meanwhile.
            let label = left.label?;
            if !self.redo.iter().any(|r| r.id == id) {
                (left.actions == self.actions).then_some(())?;
                let item = left.item;
                self.redo.push(Redo { id, item, label });
            }
            return Some(id);
        }
        if self.entries.iter().any(|(e, _)| *e == id) {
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

    /// Whether the entry Undo would reverse next holds more than one item.
    pub fn many(&self) -> bool {
        matches!(self.entries.last(), Some((_, Undoable::Batch(items) | Undoable::Named(_, items))) if items.len() > 1)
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
        let turn = undo.turn(reversed);
        if let Some(left) = undo.leftover(done, error.as_ref(), passed) {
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
mod tests {
    use super::*;
    use std::fs;

    /// A merge's Undo compares a fingerprint read through its folder's descriptor with one the
    /// move recorded by path, so both reads sum alike.
    #[test]
    fn a_fingerprint_read_through_a_folder_matches_the_one_read_by_path() {
        use crate::ops::at::{c_name, c_path, cwd, open_dir};
        use std::os::fd::AsFd;
        let t = tempfile::tempdir().unwrap();
        let top = t.path().join("top");
        fs::create_dir_all(top.join("a/b")).unwrap();
        fs::write(top.join("a/b/f.txt"), "f").unwrap();
        fs::write(top.join("g.txt"), "g").unwrap();
        std::os::unix::fs::symlink("/", top.join("a/up")).unwrap();
        let dir = open_dir(cwd(), &c_path(t.path()).unwrap(), true).unwrap();
        let at = |name: &str| {
            contents_at(dir.as_fd(), &c_name(name.as_ref()).unwrap(), Walk::ToEnd).unwrap()
        };
        assert_eq!(at("top"), contents(&top, Walk::ToEnd).unwrap());
        let file = t.path().join("top/g.txt");
        let sub = open_dir(dir.as_fd(), c"top", false).unwrap();
        let g = contents_at(sub.as_fd(), c"g.txt", Walk::ToEnd).unwrap();
        assert_eq!(g, contents(&file, Walk::ToEnd).unwrap());
    }

    #[test]
    fn undo_of_empty_stack_is_none() {
        let mut u = UndoStack::default();
        assert!(u.undo().is_none());
        assert_eq!(u.label(), None);
    }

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
        fs::write(t.path().join(".hidden"), "new.txt\n").unwrap();

        let mut u = UndoStack::default();
        u.push(Undoable::Rename {
            from: from.clone(),
            to: to.clone(),
            id: file_id(&to),
        });
        assert_eq!(u.label(), Some(Label::Rename));

        u.undo().unwrap().unwrap();

        assert!(from.exists() && !to.exists());
        assert!(
            crate::hidden::is_listed(&from),
            "the old name is hidden again"
        );
        assert_eq!(u.label(), None);
    }

    #[test]
    fn undo_reverses_a_trash() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("Trash");
        let src = t.path().join("x.txt");
        fs::write(&src, "hi").unwrap();
        let trashed = trash::trash_in(&root, &src).unwrap();

        let mut u = UndoStack::default();
        u.push(Undoable::Trash(trashed));
        assert_eq!(u.label(), Some(Label::Delete));

        u.undo().unwrap().unwrap();

        assert_eq!(fs::read_to_string(&src).unwrap(), "hi");
    }

    #[test]
    fn an_emptied_trash_keeps_every_undo_that_needs_none_of_its_files() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("Trash");
        let path = |n: &str| t.path().join(n);
        let trashed = |n: &str| {
            fs::write(path(n), "hi").unwrap();
            Undoable::Trash(trash::trash_in(&root, &path(n)).unwrap())
        };
        let mut u = UndoStack::default();
        u.push(Undoable::Copied(path("made.txt"), None));
        u.push(trashed("a.txt"));
        fs::write(path("new.txt"), "hi").unwrap();
        u.push(Undoable::Batch(vec![
            trashed("b.txt"),
            Undoable::Rename {
                from: path("old.txt"),
                to: path("new.txt"),
                id: None,
            },
        ]));
        u.push(Undoable::Batch(vec![trashed("c.txt"), trashed("d.txt")]));

        let files = ["a.txt", "b.txt", "c.txt", "d.txt"].map(|n| root.join("files").join(n));
        u.forget_gone(&files);

        assert_eq!(u.label(), Some(Label::Rename));
        u.undo_in(None, false);
        assert_eq!(u.label(), Some(Label::Copy), "the copy is still here");
        u.undo_in(None, false);
        assert_eq!(u.label(), None);
    }

    /// Reverses the top entry as a removal job does, then makes room in the bins.
    fn reverse_shared(u: &SharedUndo, redo: bool, bins: &trash::Bins) {
        let (undo, running) = match redo {
            true => u.take_redo(u.redo_head().unwrap().0).unwrap(),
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
        let t = tempfile::tempdir().unwrap();
        let mut bins = trash::Bins::new(t.path().join("Trash"), Vec::new());
        bins.policy.global.max_percent = 1;
        let cap = bins
            .policy
            .global
            .cap(crate::bincap::drive_size(&bins.home));
        let item = |n: &str| {
            let p = t.path().join(n);
            fs::File::create(&p).unwrap().set_len(cap * 2 / 5).unwrap();
            p
        };
        let u = SharedUndo::at(t.path().join("history"));
        let there = |n: &str| t.path().join("Trash/files").join(n).exists();
        bins.trash(&item("a")).unwrap();
        let (b, _) = bins.trash(&item("b")).unwrap();
        u.push(Undoable::Trash(b.clone()));
        for (n, why) in [("c", "a made room"), ("d", "Undo still needs b")] {
            let copy = item(n);
            u.push(Undoable::Copied(copy.clone(), landed(&copy)));
            reverse_shared(&u, false, &bins);
            assert!(!there("a") && there("b") && there(n), "{why}");
        }
        assert!(u.top(|_, e| matches!(e, Undoable::Trash(t) if *t == b)) == Some(true));
    }

    /// Four files that fill the bin's limit, replaced by copies that pass it.
    #[test]
    fn undo_and_redo_of_many_replaced_files_erase_none_of_them() {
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
        bins.trash(&item("older", cap / 4)).unwrap();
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
            batch.push(Undoable::Binned {
                old: binned,
                at: at.clone(),
            });
            batch.push(Undoable::Copied(at.clone(), landed(&at)));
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

    /// a.jpg and b.jpg swapped names, then another program saved a file of its own as b.jpg.
    #[test]
    fn undo_of_swapped_names_leaves_no_file_under_its_hidden_name() {
        for retry in [true, false] {
            let t = tempfile::tempdir().unwrap();
            let p = |n: &str| t.path().join(n);
            fs::write(p("a.jpg"), "A").unwrap();
            fs::write(p("b.jpg"), "B").unwrap();
            let steps = [
                ("a.jpg", ".T-0"),
                ("b.jpg", ".T-1"),
                (".T-0", "b.jpg"),
                (".T-1", "a.jpg"),
            ];
            let renamed = steps.map(|(from, to)| {
                fs::rename(p(from), p(to)).unwrap();
                Undoable::Rename {
                    from: p(from),
                    to: p(to),
                    id: file_id(&p(to)),
                }
            });
            let mut u = UndoStack::default();
            u.push_all(renamed.into());
            fs::rename(p("b.jpg"), p("elsewhere")).unwrap();
            fs::write(p("b.jpg"), "C").unwrap();
            let there = || {
                let names = fs::read_dir(t.path())
                    .unwrap()
                    .map(|e| e.unwrap().file_name());
                let mut all: Vec<_> = names
                    .map(|n| n.into_string().unwrap())
                    .map(|n| n.clone() + "=" + &fs::read_to_string(p(&n)).unwrap())
                    .collect();
                all.sort();
                all
            };
            u.undo_in(None, false).unwrap().unwrap();
            assert_eq!(there(), ["b (2).jpg=B", "b.jpg=C", "elsewhere=A"]);
            if retry {
                fs::remove_file(p("b.jpg")).unwrap();
                u.undo_in(None, false).unwrap().unwrap();
                assert_eq!(there(), ["b.jpg=B", "elsewhere=A"]);
            } else {
                u.redo_in(None).unwrap().unwrap();
                assert_eq!(there(), ["a.jpg=B", "b.jpg=C", "elsewhere=A"]);
            }
        }
    }

    #[test]
    fn undo_of_swapped_names_says_which_file_is_gone() {
        let t = tempfile::tempdir().unwrap();
        let p = |n: &str| t.path().join(n);
        let steps = [("a", ".T-0"), ("b", ".T-1"), (".T-0", "b"), (".T-1", "a")];
        fs::write(p("a"), "A").unwrap();
        fs::write(p("b"), "B").unwrap();
        let renamed = steps.map(|(from, to)| {
            fs::rename(p(from), p(to)).unwrap();
            Undoable::Rename {
                from: p(from),
                to: p(to),
                id: file_id(&p(to)),
            }
        });
        let mut u = UndoStack::default();
        u.push_all(renamed.into());
        fs::remove_file(p("a")).unwrap();
        let undo = u.take().unwrap();
        assert_eq!(undo.amid(), [false, true, true, true]);
        let (done, error, reversed) = undo.reverse(None, false);
        assert!(done == 4 && error.is_none());
        assert_eq!(fs::read_to_string(p("a")).unwrap(), "A");
        let folder = t.path().file_name().unwrap().to_string_lossy();
        let said: Vec<_> = reversed.passed.iter().map(|p| p.line.as_str()).collect();
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(said[0].starts_with(&format!("{folder}/a: ")), "{said:?}");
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
            let id = file_id(&at);
            batch.push(Undoable::Binned {
                old,
                at: at.clone(),
            });
            batch.push(Undoable::Move {
                from,
                to: at,
                listed: false,
                id,
                left: None,
                link: None,
            });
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

    /// As an I/O error does, which another try may get past.
    #[test]
    fn an_undo_that_the_bin_fails_again_and_again_names_a_file_once_and_keeps_its_entry() {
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

    /// As a drive that went away leaves it.
    #[test]
    fn an_undo_past_an_empty_or_missing_record_names_the_file_and_frees_the_action_before() {
        let fails: [fn(&Path); 2] = [
            |info| fs::write(info, "").unwrap(),
            |info| fs::remove_file(info).unwrap(),
        ];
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
            batch.push(Undoable::Binned {
                old,
                at: at.clone(),
            });
            batch.push(Undoable::Copied(at, None));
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
                batch.push(Undoable::Binned {
                    old,
                    at: at.clone(),
                });
                batch.push(match moved {
                    true => Undoable::Move {
                        from: t.path().join("src").join(n),
                        to: at.clone(),
                        listed: false,
                        id: file_id(&at),
                        left: None,
                        link: None,
                    },
                    false => Undoable::Copied(at.clone(), landed(&at)),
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
            assert_eq!(
                [read("dest/a"), read("dest/b")],
                ["new", "new"],
                "they stay"
            );
            let stays =
                |n: &str| format!("dest/{n}: the file it replaced is no longer in the Recycle Bin");
            let said: Vec<_> = reversed.passed.iter().map(|p| p.line.clone()).collect();
            if emptied {
                assert_eq!(said, [stays("c"), stays("b"), stays("a")]);
                assert_eq!((read("src/c"), read("dest/c")), ("".into(), "new".into()));
            } else {
                assert_eq!(said, [stays("b"), stays("a")]);
                assert_eq!(
                    (read("src/c"), read("dest/c")),
                    ("new".into(), "old".into())
                );
            }
        }
    }

    #[test]
    fn an_erased_item_drops_its_entries_and_the_older_ones_and_keeps_the_newer() {
        let p = |n: &str| PathBuf::from("/home/u").join(n);
        let renamed = |from: &str, to: &str| Undoable::Rename {
            from: p(from),
            to: p(to),
            id: None,
        };
        let mut u = UndoStack::default();
        u.push(renamed("old.txt", "older.txt"));
        u.push(Undoable::Copied(p("Sub/big.bin"), None));
        u.push(renamed("a.txt", "b.txt"));
        u.forget_erased(&[p("Sub")]);
        let left: Vec<_> = u.entries.iter().map(|(_, e)| e.label()).collect();
        assert_eq!(
            left,
            [Some(Label::Rename)],
            "the copy and what came before it go"
        );
        assert!(matches!(&u.entries[0].1, Undoable::Rename { to, .. } if *to == p("b.txt")));

        u.forget_erased(&[p("elsewhere.log")]);
        assert_eq!(
            u.entries.len(),
            1,
            "an erase no entry touches drops nothing"
        );
    }

    #[test]
    fn an_erase_inside_a_renamed_folder_keeps_the_rename_and_what_came_before() {
        let p = |n: &str| PathBuf::from("/home/u").join(n);
        let mut u = UndoStack::default();
        u.push(Undoable::Copied(p("Proj/old.txt"), None));
        u.push(Undoable::Rename {
            from: p("Proj"),
            to: p("Proj2"),
            id: None,
        });
        u.forget_erased(&[p("Proj2/build.log")]);
        assert_eq!(u.entries.len(), 2, "the folder still moves back");

        u.forget_erased(&[p("Proj2/old.txt")]);
        assert_eq!(
            u.entries.len(),
            1,
            "the copy, as it was named before the rename, goes"
        );
        u.forget_erased(&[p("Proj2")]);
        assert!(u.entries.is_empty(), "erasing the renamed folder drops it");
    }

    #[test]
    fn an_erase_follows_the_redo_list_through_a_folder_rename() {
        let t = tempfile::tempdir().unwrap();
        let p = |n: &str| t.path().join(n);
        fs::create_dir(p("Proj2")).unwrap();
        fs::write(p("Proj2/b"), "b").unwrap();
        let mut u = UndoStack::default();
        u.push(Undoable::Rename {
            from: p("Proj"),
            to: p("Proj2"),
            id: file_id(&p("Proj2")),
        });
        u.push(Undoable::Rename {
            from: p("Proj2/a"),
            to: p("Proj2/b"),
            id: file_id(&p("Proj2/b")),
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
        u.push(Undoable::Copied(p("A/x"), None));
        u.push(Undoable::Batch(vec![
            Undoable::Rename {
                from: p("A"),
                to: p("B"),
                id: None,
            },
            Undoable::Rename {
                from: p("B/x"),
                to: p("B/y"),
                id: None,
            },
        ]));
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
    fn an_erase_drops_the_redo_entries_that_reach_it_and_the_older_ones() {
        let t = tempfile::tempdir().unwrap();
        let p = |n: &str| t.path().join(n);
        let mut u = UndoStack::default();
        for (from, to) in [("a", "b"), ("c", "d"), ("e", "f")] {
            fs::write(p(to), to).unwrap();
            u.push(Undoable::Rename {
                from: p(from),
                to: p(to),
                id: file_id(&p(to)),
            });
        }
        for _ in 0..3 {
            u.undo().unwrap().unwrap();
        }
        assert_eq!(u.redo.len(), 3);
        u.forget_erased(&[p("c")]);
        let left: Vec<_> = u.redo.iter().map(|r| r.item.restores()).collect();
        assert_eq!(
            left,
            [vec![p("b").as_path()]],
            "the Redo that runs before c's stays"
        );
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
        u.push(Undoable::Batch(vec![
            Undoable::Trash(a),
            Undoable::Trash(b),
        ]));

        trash::restore_free(&trash::trashed(&restored).unwrap()).unwrap();
        u.forget_gone(&[restored]);

        u.undo_in(None, false).unwrap().unwrap();
        assert_eq!(fs::read_to_string(path("b.txt")).unwrap(), "b.txt");
        assert_eq!(u.label(), None);
    }

    #[test]
    fn undo_of_a_move_uses_the_from_to_pair() {
        let t = tempfile::tempdir().unwrap();
        let from = t.path().join("a").join("x.txt");
        let to = t.path().join("b").join("x.txt");
        fs::create_dir_all(from.parent().unwrap()).unwrap();
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        fs::write(&from, "hi").unwrap();
        fs::rename(&from, &to).unwrap();

        let mut u = UndoStack::default();
        u.push(Undoable::Move {
            from: from.clone(),
            to: to.clone(),
            listed: false,
            id: None,
            left: None,
            link: None,
        });

        u.undo().unwrap().unwrap();

        assert!(from.exists() && !to.exists());
    }

    /// `proj` moved to `moved` with `kept.txt` left at the source, and the Undo that records it.
    fn part_moved(t: &Path) -> (PathBuf, PathBuf, Undoable) {
        let (from, to) = (t.join("proj"), t.join("moved"));
        fs::create_dir_all(from.join("sub")).unwrap();
        fs::create_dir_all(to.join("sub")).unwrap();
        fs::write(from.join("kept.txt"), "kept").unwrap();
        fs::write(from.join("sub/stays.txt"), "stays").unwrap();
        fs::write(to.join("a.txt"), "a").unwrap();
        fs::write(to.join("sub/b.txt"), "b").unwrap();
        let undo = Undoable::Move {
            from: from.clone(),
            to: to.clone(),
            listed: false,
            id: file_id(&to),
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
    fn undo_of_a_delete_that_restores_only_part_leaves_nothing_to_redo() {
        let t = tempfile::tempdir().unwrap();
        let src = t.path().join("proj");
        fs::create_dir(&src).unwrap();
        fs::write(src.join("notes.txt"), "old").unwrap();
        fs::write(src.join("other.txt"), "x").unwrap();
        let item = trash::trash_in(&t.path().join("Trash"), &src).unwrap();
        let path = item.files.join("notes.txt");
        crate::ops::IN_FLUSH.set(Some(Box::new(move || {
            fs::write(&path, "newer and longer").unwrap();
        })));
        let mut out = Reversed::default();
        trash::CROSS_MOUNTS.set(true);
        let reversed = Undoable::Trash(item).reverse(None, false, Since::Copied, &mut out);
        trash::CROSS_MOUNTS.set(false);
        reversed.unwrap();
        assert!(t.path().join("proj/other.txt").exists());
        assert_eq!(out.unmerged.len(), 1, "a box names what stayed");
        assert!(out.lost && out.inverses.is_empty(), "nothing to redo");
    }

    #[test]
    fn undo_of_a_move_that_left_part_of_its_folder_merges_the_rest_back_into_it() {
        let t = tempfile::tempdir().unwrap();
        let (from, to, undo) = part_moved(t.path());
        let mut out = Reversed::default();
        undo.reverse(None, false, Since::Copied, &mut out).unwrap();
        assert_eq!(
            tree(&from),
            ["a.txt", "kept.txt", "sub", "sub/b.txt", "sub/stays.txt"]
        );
        assert!(!to.exists(), "the moved folder is emptied and goes");
        assert!(out.lost && out.inverses.is_empty(), "nothing to redo");
    }

    #[test]
    fn an_undo_of_a_move_that_fails_names_the_item() {
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().unwrap();
        let (_, to, part) = part_moved(t.path());
        let whole = Undoable::Move {
            from: t.path().join("back"),
            to: to.clone(),
            listed: false,
            id: file_id(&to),
            left: None,
            link: None,
        };
        fs::set_permissions(&to, fs::Permissions::from_mode(0o555)).unwrap();
        // Running as root: nothing is read-only.
        let root = crate::ops::can_write(&to);
        trash::CROSS_MOUNTS.set(true);
        let undone =
            [part, whole].map(|u| u.reverse(None, false, Since::Copied, &mut Reversed::default()));
        trash::CROSS_MOUNTS.set(false);
        if root {
            return;
        }
        fs::set_permissions(&to, fs::Permissions::from_mode(0o755)).unwrap();
        for failed in undone {
            let e = failed.unwrap_err();
            assert_eq!(e.kind(), io::ErrorKind::PermissionDenied);
            assert!(
                e.to_string()
                    .starts_with("moved: What is in a read-only folder"),
                "{e}"
            );
        }
    }

    #[test]
    fn undo_of_a_part_move_keeps_both_files_where_a_name_is_taken_and_says_so() {
        let t = tempfile::tempdir().unwrap();
        let (from, to, undo) = part_moved(t.path());
        fs::write(from.join("a.txt"), "newer").unwrap();
        let mut out = Reversed::default();
        undo.reverse(None, false, Since::Copied, &mut out).unwrap();
        assert_eq!(fs::read_to_string(from.join("a.txt")).unwrap(), "newer");
        assert_eq!(fs::read_to_string(to.join("a.txt")).unwrap(), "a");
        assert_eq!(tree(&to), ["a.txt"], "the rest went back");
        assert!(from.join("sub/b.txt").exists());
        assert!(out.lost, "nothing to redo");
        let (title, text) = out.unmerged_box().expect("a box names what stayed");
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
        let mut stayed = crate::ops::Unmerged::default();
        stayed.named.push(("x\ny".into(), None));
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
        fs::write(from.join("a.txt"), "newer").unwrap();
        let mut u = UndoStack::default();
        u.push(undo);
        u.undo().unwrap().unwrap();
        assert!(u.undo().is_none(), "the entry is done");
        assert!(u.redo_head().is_none(), "nothing to redo");
    }

    #[test]
    fn undo_of_a_part_move_refuses_another_folder_at_the_source_and_moves_nothing() {
        let t = tempfile::tempdir().unwrap();
        let (from, to, undo) = part_moved(t.path());
        fs::rename(&from, t.path().join("away")).unwrap();
        fs::create_dir(&from).unwrap();
        let e = undo
            .reverse(None, false, Since::Copied, &mut Reversed::default())
            .unwrap_err();
        assert!(e.to_string().contains("a different item"), "{e}");
        assert_eq!(tree(&to), ["a.txt", "sub", "sub/b.txt"]);
        assert!(tree(&from).is_empty());
    }

    #[test]
    fn undo_of_a_part_move_whose_remainder_is_gone_moves_the_folder_back() {
        let t = tempfile::tempdir().unwrap();
        let (from, to, undo) = part_moved(t.path());
        fs::remove_dir_all(&from).unwrap();
        undo.reverse(None, false, Since::Copied, &mut Reversed::default())
            .unwrap();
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
            id: file_id(&to),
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
        let copy = t.path().join("copy.txt");
        fs::write(&copy, "copied").unwrap();
        let mut u = UndoStack::default();
        u.push(Undoable::Copied(copy.clone(), landed(&copy)));
        // Kept under another name so the new file can't reuse the copy's inode.
        fs::rename(&copy, t.path().join("old.txt")).unwrap();
        fs::write(&copy, "saved by another program").unwrap();

        let err = u.undo_in(None, true).unwrap().unwrap_err();

        assert_eq!(err.kind(), io::ErrorKind::NotFound);
        assert_eq!(
            fs::read_to_string(&copy).unwrap(),
            "saved by another program"
        );
    }

    #[test]
    fn undo_of_a_copy_whose_landing_could_not_be_read_touches_nothing() {
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("Photos");
        let locked = dir.join("locked");
        fs::create_dir_all(&locked).unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        let landing = landed(&dir);
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        // SAFETY: geteuid takes no arguments and cannot fail.
        if unsafe { libc::geteuid() } != 0 {
            assert_eq!(landing, None, "a folder in it could not be read");
        }
        fs::rename(&dir, t.path().join("Moved")).unwrap();
        fs::write(&dir, "saved by another program").unwrap();
        let mut bins = trash::Bins::new(t.path().join("Trash"), Vec::new());
        bins.policy.global.remove_immediately = true;
        let mut u = UndoStack::default();
        u.push(Undoable::Copied(dir.clone(), None));

        let err = u.undo_in(Some(&bins), true).unwrap().unwrap_err();

        assert_eq!(
            err.to_string(),
            "'Photos' could not be read when it was copied, so it may have changed since"
        );
        assert_eq!(
            fs::read_to_string(&dir).unwrap(),
            "saved by another program"
        );
        assert_eq!(u.label(), None, "the entry is dropped");
    }

    #[test]
    fn undo_of_a_trash_removes_only_the_record_its_bin_holds() {
        let t = tempfile::tempdir().unwrap();
        let src = t.path().join("x.txt");
        fs::write(&src, "hi").unwrap();
        let trashed = trash::trash_in(&t.path().join("Trash"), &src).unwrap();
        let other = t.path().join("other.txt");
        fs::write(&other, "keep").unwrap();
        let mut u = UndoStack::default();
        u.push(Undoable::Trash(Trashed {
            info: other.clone(),
            ..trashed.clone()
        }));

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
            fs::create_dir(d).unwrap();
            fs::write(d.join("a.txt"), d.to_string_lossy().as_bytes()).unwrap();
        }
        let first = trash::trash_in(&root, &x.join("a.txt")).unwrap();
        trash::restore(&first).unwrap();
        fs::remove_file(x.join("a.txt")).unwrap();
        let second = trash::trash_in(&root, &y.join("a.txt")).unwrap();
        assert_eq!(second.files, first.files, "the slot was free again");

        let mut u = UndoStack::default();
        u.push(Undoable::Trash(first));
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
        u.push(Undoable::Rename {
            from: from.clone(),
            to: to.clone(),
            id: file_id(&to),
        });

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
        u.push(Undoable::Rename {
            from: from.clone(),
            to: to.clone(),
            id: file_id(&to),
        });
        fs::rename(&to, t.path().join("c.txt")).unwrap();
        fs::write(&to, "saved by another program").unwrap();

        let err = u.undo().unwrap().unwrap_err();

        assert_eq!(err.kind(), io::ErrorKind::NotFound);
        assert!(!from.exists(), "nothing took the old name");
        assert_eq!(fs::read_to_string(&to).unwrap(), "saved by another program");
        assert_eq!(u.label(), None, "the entry is dropped");
    }

    #[test]
    fn undo_of_new_removes_the_empty_folder() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("New Folder");
        fs::create_dir(&dir).unwrap();

        let mut u = UndoStack::default();
        u.push(Undoable::New(dir.clone(), None));

        u.undo_in(None, false).unwrap().unwrap();

        assert!(!dir.exists());
    }

    #[test]
    fn undo_of_a_copied_folder_refuses_once_anything_in_it_changed_since() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("Trash");
        let dir = t.path().join("Photos");
        fs::create_dir_all(dir.join("2024")).unwrap();
        fs::write(dir.join("2024/a.jpg"), "a").unwrap();
        let mut u = UndoStack::default();
        u.push(Undoable::Copied(dir.clone(), landed(&dir)));
        // Past the file system's time granularity.
        std::thread::sleep(std::time::Duration::from_millis(50));
        fs::write(dir.join("2024/mine.txt"), "added since").unwrap();

        let mut bins = trash::Bins::new(root.clone(), Vec::new());
        bins.policy.global.remove_immediately = true;
        let err = u.undo_in(Some(&bins), true).unwrap().unwrap_err();

        assert_eq!(err.to_string(), "'Photos' has changed since it was copied");
        assert_eq!(
            fs::read_to_string(dir.join("2024/mine.txt")).unwrap(),
            "added since"
        );
        assert!(!root.join("files").exists());
    }

    #[test]
    fn undo_of_a_copy_renamed_and_renamed_back_trashes_it() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("Trash");
        let dir = t.path().join("Photos");
        let away = t.path().join("Holiday");
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("a.jpg"), "a").unwrap();
        let mut u = UndoStack::default();
        u.push(Undoable::Copied(dir.clone(), landed(&dir)));
        std::thread::sleep(std::time::Duration::from_millis(50));
        crate::hidden::rename(&dir, &away).unwrap();
        crate::hidden::rename(&away, &dir).unwrap();
        fs::rename(dir.join("a.jpg"), dir.join("b.jpg")).unwrap();
        fs::rename(dir.join("b.jpg"), dir.join("a.jpg")).unwrap();

        let mut bins = trash::Bins::new(root.clone(), Vec::new());
        bins.policy.global.remove_immediately = true;
        u.undo_in(Some(&bins), true).unwrap().unwrap();

        assert!(!dir.exists(), "the copy went");
    }

    #[test]
    fn undo_of_a_copied_file_refuses_once_its_text_changed() {
        let t = tempfile::tempdir().unwrap();
        let copy = t.path().join("run.sh");
        fs::write(&copy, "echo a").unwrap();
        let mut u = UndoStack::default();
        u.push(Undoable::Copied(copy.clone(), landed(&copy)));
        std::thread::sleep(std::time::Duration::from_millis(50));
        fs::write(&copy, "echo b").unwrap();

        let err = u.undo_in(None, true).unwrap().unwrap_err();

        assert_eq!(err.to_string(), "'run.sh' has changed since it was copied");
        assert_eq!(fs::read_to_string(&copy).unwrap(), "echo b");
    }

    #[test]
    fn undo_of_a_copied_folder_trashes_it_with_its_contents() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("Trash");
        let dir = t.path().join("Photos");
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("a.jpg"), "a").unwrap();

        let mut u = UndoStack::default();
        u.push(Undoable::Copied(dir.clone(), landed(&dir)));
        assert_eq!(u.label(), Some(Label::Copy));

        u.undo_in(Some(&trash::Bins::new(root.clone(), Vec::new())), false)
            .unwrap()
            .unwrap();

        assert!(!dir.exists());
        assert_eq!(
            fs::read_to_string(root.join("files/Photos/a.jpg")).unwrap(),
            "a"
        );
        assert_eq!(u.label(), None);
    }

    /// A copy onto a drive that removes files immediately is not erased by Undo unasked: Undo fails
    /// naming it, keeps the entry, and only Undo with erasing removes the copies, none into the bin.
    #[test]
    fn undo_of_a_copy_its_bin_refuses_waits_for_erasing() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("Trash");
        let (a, b) = (t.path().join("a.txt"), t.path().join("b.txt"));
        fs::write(&a, "a").unwrap();
        fs::write(&b, "b").unwrap();
        let mut bins = trash::Bins::new(root.clone(), Vec::new());
        bins.policy.global.remove_immediately = true;

        let mut u = UndoStack::default();
        u.push_all(vec![
            Undoable::Copied(a.clone(), landed(&a)),
            Undoable::Copied(b.clone(), landed(&b)),
        ]);
        let err = u.undo_in(Some(&bins), false).unwrap().unwrap_err();

        let no_bin = NoBin::of(&err).expect("the bin refused it");
        assert_eq!(no_bin.path, b);
        assert_eq!(
            no_bin.question(false),
            "'b.txt' is on a drive that removes files immediately. Do you want to delete it permanently?"
        );
        assert!(a.exists() && b.exists(), "nothing erased unasked");
        assert_eq!(u.label(), Some(Label::Copy), "the entry stays");
        assert!(u.many());

        u.undo_in(Some(&bins), true).unwrap().unwrap();
        assert!(!a.exists() && !b.exists());
        assert!(!root.join("files").exists(), "nothing went to the bin");
        assert_eq!(u.label(), None);
    }

    #[test]
    fn undo_of_a_copy_onto_a_drive_without_a_bin_asks_to_erase_it() {
        use std::os::unix::fs::PermissionsExt;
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
            Undoable::Copied(a.clone(), landed(&a)),
            Undoable::Copied(b.clone(), landed(&b)),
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
        assert_eq!(label, Some(Label::Copy), "the entry stays");
        erased.unwrap();
        assert!(!a.exists() && !b.exists());
        assert_eq!(u.label(), None);
    }

    #[test]
    fn undo_of_new_trashes_the_file() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("Trash");
        let file = t.path().join("New Text Document.txt");
        fs::write(&file, "typed since").unwrap();

        let mut u = UndoStack::default();
        u.push(Undoable::New(file.clone(), None));
        assert_eq!(u.label(), Some(Label::New));

        u.undo_in(Some(&trash::Bins::new(root.clone(), Vec::new())), false)
            .unwrap()
            .unwrap();

        assert!(!file.exists());
        assert_eq!(
            fs::read_to_string(root.join("files/New Text Document.txt")).unwrap(),
            "typed since"
        );
    }

    #[test]
    fn undo_of_new_refuses_a_folder_that_is_no_longer_empty() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("New Folder");
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("notes.txt"), "mine").unwrap();

        let mut u = UndoStack::default();
        u.push(Undoable::New(dir.clone(), None));

        let err = u.undo().unwrap().unwrap_err();

        assert_eq!(err.kind(), io::ErrorKind::DirectoryNotEmpty);
        assert_eq!(fs::read_to_string(dir.join("notes.txt")).unwrap(), "mine");
    }

    #[test]
    fn undo_of_new_refuses_a_different_file_that_took_its_path() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("Trash");
        let file = t.path().join("New Text Document.txt");
        fs::write(&file, "").unwrap();
        let mut u = UndoStack::default();
        u.push(Undoable::New(file.clone(), file_id(&file)));
        fs::rename(&file, t.path().join("Notes.txt")).unwrap();
        fs::write(&file, "saved by another program").unwrap();

        let err = u
            .undo_in(Some(&trash::Bins::new(root.clone(), Vec::new())), false)
            .unwrap()
            .unwrap_err();

        assert_eq!(err.kind(), io::ErrorKind::NotFound);
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            "saved by another program"
        );
        assert!(!root.join("files").exists(), "nothing went to the bin");
        assert_eq!(u.label(), None, "the entry is dropped");
    }

    #[test]
    fn what_an_undo_leaves_goes_back_below_newer_entries_and_not_past_a_clear() {
        let mut u = UndoStack::default();
        u.push(Undoable::Copied("/old".into(), None));
        u.push(Undoable::Copied("/x".into(), None));
        let undo = u.take().unwrap();
        u.push(Undoable::New("/newer".into(), None));
        u.put_back(undo, 0, None);
        let order: Vec<PathBuf> = std::iter::from_fn(|| u.take())
            .map(|t| match t.steps() {
                [Undoable::Copied(p, _) | Undoable::New(p, _)] => p.clone(),
                _ => panic!("one step"),
            })
            .collect();
        assert_eq!(order, ["/newer", "/x", "/old"].map(PathBuf::from));

        u.push(Undoable::Copied("/x".into(), None));
        let undo = u.take().unwrap();
        u.clear();
        u.push(Undoable::New("/after".into(), None));
        u.put_back(undo, 0, None);
        assert!(u.take().is_some());
        assert!(
            u.take().is_none(),
            "an entry from before the clear stays gone"
        );
    }

    #[test]
    fn the_history_keeps_the_newest_entries_and_an_undo_under_way_keeps_its_place() {
        let copied = |n: usize| Undoable::Copied(format!("/c{n}").into(), None);
        let path = |u: &Undo| match u.steps() {
            [Undoable::Copied(p, _)] => p.to_string_lossy().into_owned(),
            _ => panic!("one copy"),
        };
        let ids = |u: &UndoStack| u.entries.iter().map(|(e, _)| e.n).collect::<Vec<_>>();
        let mut u = UndoStack::default();
        for n in 1..=CAP + 5 {
            u.push(copied(n));
        }
        assert_eq!(
            ids(&u),
            (6..=105).collect::<Vec<u64>>(),
            "the five oldest went"
        );

        let top = u.take().unwrap();
        let next = u.take().unwrap();
        assert_eq!((path(&top), path(&next)), ("/c105".into(), "/c104".into()));
        for n in 1..=3 {
            u.push(copied(1000 + n));
        }
        let next_id = next.id;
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
        assert_eq!(
            u.put_back(oldest, 0, None),
            None,
            "older than every entry the cap kept"
        );
        assert_eq!(u.entries.len(), CAP);
    }

    #[test]
    fn a_put_back_restored_twice_is_back_once() {
        let mut u = UndoStack::default();
        u.push(Undoable::Copied("/x".into(), None));
        let left = u.take().unwrap().leftover(0, None, Vec::new()).unwrap();
        let id = left.id;
        assert_eq!(u.restore(left.clone()), Some(id));
        u.push(Undoable::New("/newer".into(), None));
        assert_eq!(u.restore(left), Some(id));
        let ids: Vec<EntryId> = u.entries.iter().map(|(e, _)| *e).collect();
        assert_eq!(ids.len(), 2);
        assert_eq!(ids[0], id, "it stays where the first put-back left it");
    }

    #[test]
    fn what_an_undo_leaves_goes_back_under_the_entries_pushed_since_whatever_left_below_it() {
        let t = tempfile::tempdir().unwrap();
        fs::write(t.path().join("a.txt"), "a").unwrap();
        let trashed = trash::trash_in(&t.path().join("Trash"), &t.path().join("a.txt")).unwrap();
        let mut u = UndoStack::default();
        u.push(Undoable::Trash(trashed.clone()));
        for p in ["/b", "/c", "/d"] {
            u.push(Undoable::Copied(p.into(), None));
        }
        let d = u.take().unwrap();
        u.push(Undoable::New("/e".into(), None));
        u.forget_gone(&[trashed.files]);
        u.put_back(d, 0, None);
        let order: Vec<PathBuf> = std::iter::from_fn(|| u.take())
            .map(|t| match t.steps() {
                [Undoable::Copied(p, _) | Undoable::New(p, _)] => p.clone(),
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
            Undoable::Rename {
                from: from.clone(),
                to: to.clone(),
                id: file_id(&to),
            },
        ]);

        u.undo().unwrap().unwrap();
        assert!(from.exists() && !to.exists(), "the rename was reversed");
        assert_eq!(u.label(), Some(Label::Move), "the rest is still here");

        fs::remove_file(&moved_from).unwrap();
        u.undo().unwrap().unwrap();

        assert_eq!(fs::read_to_string(&moved_from).unwrap(), "moved");
        assert_eq!(u.label(), None);
    }

    /// Of a sort into a new folder one photo was edited since and one finds its name taken: the
    /// others go back, both are named, and only the second waits for another try, with its folder.
    #[test]
    fn an_undo_goes_past_what_it_cannot_take_back_and_names_it() {
        let t = tempfile::tempdir().unwrap();
        let p = |n: &str| t.path().join(n);
        fs::create_dir(p("2020")).unwrap();
        let mut steps = vec![Undoable::Folder(p("2020"), file_id(&p("2020")).unwrap())];
        for n in ["a.jpg", "b.jpg", "c.jpg", "d.jpg"] {
            let to = p("2020").join(n);
            fs::write(&to, n).unwrap();
            steps.push(Undoable::Move {
                from: p(n),
                id: file_id(&to),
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
        undos.push(Undoable::Named(Label::Sort, steps));
        assert_eq!(undos.label(), Some(Label::Sort));

        let (undo, running) = undos.take().unwrap();
        let (done, error, reversed) = undo.reverse(None, false);
        assert!(error.is_none(), "{error:?}");
        let (title, text) = reversed.unmerged_box().expect("a box");
        assert_eq!(title, "Some Items Were Not Put Back");
        let text = format!("{text:?}");
        assert!(text.contains("2020/b.jpg") && text.contains("2020/c.jpg"));
        assert!(!text.contains("a.jpg") && !text.contains("d.jpg"));
        undos.put_back(undo, running, done, error.as_ref(), reversed);
        let read = |n: &str| fs::read_to_string(p(n)).unwrap();
        assert_eq!(
            (read("a.jpg"), read("d.jpg")),
            ("a.jpg".into(), "d.jpg".into())
        );
        assert_eq!(
            (read("2020/b.jpg"), read("c.jpg")),
            ("edited".into(), "another".into())
        );

        assert_eq!(undos.label(), Some(Label::Sort), "c.jpg waits");
        fs::remove_file(p("c.jpg")).unwrap();
        fs::remove_file(p("2020/b.jpg")).unwrap();
        let (undo, running) = undos.take().unwrap();
        let (done, error, reversed) = undo.reverse(None, false);
        assert!(error.is_none() && reversed.unmerged_box().is_none());
        undos.put_back(undo, running, done, None, reversed);
        assert_eq!(read("c.jpg"), "c.jpg");
        assert!(!p("2020").exists(), "its folder goes once it is empty");
        assert_eq!(undos.label(), None);
    }

    #[test]
    fn a_named_entry_keeps_its_label_through_undo_and_redo() {
        let t = tempfile::tempdir().unwrap();
        let bins = trash::Bins::new(t.path().join("Trash"), Vec::new());
        let at = t.path().join("a.desktop");
        fs::write(&at, "a").unwrap();
        let mut u = UndoStack::default();
        let made = Undoable::Copied(at.clone(), landed(&at));
        u.push(Undoable::Named(Label::Shortcut, vec![made]));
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
                id: file_id(&p("new.txt")),
            });
            let copies = ["a.txt", "b.txt", "c.txt"].map(|n| {
                fs::write(p(n), n).unwrap();
                Undoable::Copied(p(n), landed(&p(n)))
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
                id: file_id(&p("new.txt")),
            });
            let binned = ["a.txt", "b.txt", "c.txt"].map(|n| {
                fs::write(p(n), n).unwrap();
                trash::trash_in(&root, &p(n)).unwrap()
            });
            let (files, info) = (binned[2].files.clone(), binned[2].info.clone());
            u.push_all(binned.into_iter().map(Undoable::Trash).collect());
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
            Undoable::Rename {
                from: p("a.txt"),
                to: p("a2.txt"),
                id: file_id(&p("a2.txt")),
            },
            Undoable::Rename {
                from: p("b.txt"),
                to: p("b2.txt"),
                id: None,
            },
        ]);
        fs::remove_file(p("b2.txt")).unwrap();

        u.undo().unwrap().unwrap();
        assert!(p("a.txt").exists());
        assert_eq!(u.label(), None);
    }

    /// A drive that is not mounted leaves its mount point on the root's device, or no folder.
    #[test]
    fn a_step_whose_folder_is_on_another_drive_or_gone_fails_to_try_again() {
        let t = tempfile::tempdir().unwrap();
        let to = t.path().join("b.txt");
        fs::write(&to, "b").unwrap();
        let (dev, ino) = file_id(&to).unwrap();
        fs::remove_file(&to).unwrap();
        let rename = |to: PathBuf, id| Undoable::Rename {
            from: t.path().join("a.txt"),
            to,
            id,
        };
        let steps = [
            rename(to, Some((dev.wrapping_add(1), ino))),
            rename(t.path().join("away/b.txt"), None),
        ];
        for step in steps {
            let err =
                (step.reverse(None, false, Since::Copied, &mut Reversed::default())).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::NotFound);
            assert!(!settled(&err), "{err}");
        }
    }

    #[test]
    fn a_mount_point_in_fstab_is_away_with_no_drive_on_top() {
        let dir = Path::new("/mnt/data");
        let fstab = b"# /dev/sdc1 /mnt/old ext4\n/dev/sdb1 /mnt/data ext4 defaults 0 2\n";
        let line = |fs: &str| format!("/dev/sdb1 /mnt/data {fs} rw 0 0\n");
        let points = fstab_points(fstab);
        let away = |table: &str| mount_point_away(dir, &points, || table.as_bytes().to_vec());

        assert!(away(""), "nothing mounted there");
        assert!(away(&line("autofs")), "an idle automount");
        assert!(!away(&line("ext4")), "its drive mounted");
        assert!(
            !mount_point_away(Path::new("/mnt/old"), &points, Vec::new),
            "a line commented out"
        );
        assert!(
            !mount_point_away(Path::new("/home/u"), &points, Vec::new),
            "a folder fstab does not list"
        );
    }

    #[test]
    fn a_mount_point_a_systemd_unit_names_is_away_with_no_drive_on_top() {
        let dir = Path::new("/mnt/data");
        let unit = b"[Unit]\nDescription=Data\n\n[Mount]\nWhat=/dev/sdb1\nWhere = /mnt/data\n";
        let points: Vec<PathBuf> = unit_where(unit).into_iter().collect();
        let away = |table: &str| mount_point_away(dir, &points, || table.as_bytes().to_vec());

        assert!(away(""), "nothing mounted there");
        assert!(
            !away("/dev/sdb1 /mnt/data ext4 rw 0 0\n"),
            "its drive mounted"
        );
        assert!(
            !mount_point_away(Path::new("/home/u"), &points, Vec::new),
            "a folder no unit names"
        );
    }

    #[test]
    fn a_unit_with_no_where_line_names_no_mount_point() {
        assert_eq!(unit_where(b"[Mount]\nWhat=/dev/sdb1\nType=ext4\n"), None);
        assert_eq!(
            unit_where(b"[Mount]\n# Where=/mnt/a\n;Where=/mnt/b\n"),
            None
        );
        assert_eq!(unit_where(b"[Mount]\nWhere=\n"), None);
    }

    /// `etc` and `usr` unit folders under `t`, with `tmp.mount` (`Where=/tmp`) in `usr` that
    /// `local-fs.target` wants.
    fn unit_dirs(t: &Path) -> (PathBuf, PathBuf) {
        let (etc, usr) = (t.join("etc"), t.join("usr"));
        fs::create_dir_all(&etc).unwrap();
        fs::create_dir_all(usr.join("local-fs.target.wants")).unwrap();
        fs::write(usr.join("tmp.mount"), "[Mount]\nWhere=/tmp\n").unwrap();
        std::os::unix::fs::symlink("../tmp.mount", usr.join("local-fs.target.wants/tmp.mount"))
            .unwrap();
        (etc, usr)
    }

    #[test]
    fn a_masked_unit_hides_the_copies_after_it() {
        let t = tempfile::tempdir().unwrap();
        let (etc, usr) = unit_dirs(t.path());
        let points = || unit_points(&[&etc, &usr], 1);
        assert_eq!(points(), [PathBuf::from("/tmp")], "the vendor unit wired");

        std::os::unix::fs::symlink("/dev/null", etc.join("tmp.mount")).unwrap();
        assert!(points().is_empty(), "masked by a link to /dev/null");
        fs::remove_file(etc.join("tmp.mount")).unwrap();
        fs::write(etc.join("tmp.mount"), "").unwrap();
        assert!(points().is_empty(), "masked by an empty file");
    }

    #[test]
    fn a_vendor_unit_counts_only_when_a_target_wants_it() {
        let t = tempfile::tempdir().unwrap();
        let (etc, usr) = unit_dirs(t.path());
        fs::remove_file(usr.join("local-fs.target.wants/tmp.mount")).unwrap();
        fs::write(etc.join("mnt-data.mount"), "[Mount]\nWhere=/mnt/data\n").unwrap();
        let points = || unit_points(&[&etc, &usr], 1);
        assert_eq!(
            points(),
            [PathBuf::from("/mnt/data")],
            "an unwired vendor unit"
        );

        fs::create_dir(etc.join("multi-user.target.requires")).unwrap();
        std::os::unix::fs::symlink(
            usr.join("tmp.mount"),
            etc.join("multi-user.target.requires/tmp.mount"),
        )
        .unwrap();
        let mut got = points();
        got.sort();
        assert_eq!(
            got,
            [PathBuf::from("/mnt/data"), PathBuf::from("/tmp")],
            "a vendor unit the admin wired"
        );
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
            Undoable::Copied(p("a.txt"), landed(&p("a.txt"))),
            Undoable::Copied(p("c.txt"), Some(on_other_drive)),
        ]);

        u.undo_in(Some(&bins), false).unwrap().unwrap();
        assert!(!p("a.txt").exists(), "the other one went back");
        for _ in 0..2 {
            assert_eq!(u.label(), Some(Label::Copy), "the step stays");
            u.undo_in(Some(&bins), false).unwrap().unwrap_err();
        }
    }

    #[test]
    fn a_timed_out_step_stays_as_on_a_cancel() {
        let t = tempfile::tempdir().unwrap();
        let a = t.path().join("a.txt");
        fs::write(&a, "a").unwrap();
        let mut u = UndoStack::default();
        u.push(Undoable::Copied(a.clone(), landed(&a)));
        let undo = u.take().unwrap();
        let timed_out = io::Error::new(io::ErrorKind::TimedOut, "not responding");
        assert!(
            matches!(undo.left(0, Some(&timed_out), Vec::new()), Some(Undoable::Copied(p, _)) if p == a),
            "the step stays to try again"
        );
    }

    #[test]
    fn only_an_undo_check_stops_its_walk_on_a_cancel() {
        let t = tempfile::tempdir().unwrap();
        let copy = t.path().join("copy");
        fs::create_dir_all(&copy).unwrap();
        fs::write(copy.join("a.txt"), "a").unwrap();
        let whole = contents(&copy, Walk::ToEnd).unwrap();
        let m = std::sync::Arc::new(crate::progress::Meter::default());
        m.cancel();
        let (put, check) = crate::progress::metered(&m, || {
            let dir = std::fs::File::open(t.path()).unwrap();
            use std::os::fd::AsFd;
            assert_eq!(
                contents_at(dir.as_fd(), c"copy", Walk::UntilCancel)
                    .unwrap_err()
                    .kind(),
                io::ErrorKind::Interrupted,
                "a merge's check stops"
            );
            (
                contents(&copy, Walk::ToEnd),
                contents(&copy, Walk::UntilCancel),
            )
        });
        assert_eq!(put.unwrap(), whole, "a put's walk reads to the end");
        assert_eq!(check.unwrap_err().kind(), io::ErrorKind::Interrupted);
    }

    #[test]
    fn failed_undo_is_not_restored_to_the_stack() {
        let t = tempfile::tempdir().unwrap();
        let missing = t.path().join("gone.txt");

        let mut u = UndoStack::default();
        u.push(Undoable::New(missing, None));

        assert!(u.undo().unwrap().is_err());
        assert_eq!(u.label(), None, "a failed undo must not stay on the stack");
    }

    #[test]
    fn a_batch_is_pushed_and_undone_as_one_entry() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("Trash");
        let mut batch = Vec::new();
        for name in ["a.txt", "b.txt"] {
            let src = t.path().join(name);
            fs::write(&src, name).unwrap();
            batch.push(Undoable::Trash(trash::trash_in(&root, &src).unwrap()));
        }

        let mut u = UndoStack::default();
        u.push_all(batch);
        assert_eq!(u.label(), Some(Label::Delete));

        u.undo().unwrap().unwrap();

        assert_eq!(fs::read_to_string(t.path().join("a.txt")).unwrap(), "a.txt");
        assert_eq!(fs::read_to_string(t.path().join("b.txt")).unwrap(), "b.txt");
        assert_eq!(u.label(), None, "the batch was one entry");
    }

    #[test]
    fn a_cancelled_undo_keeps_what_it_did_not_reverse_and_a_failed_lone_step_goes() {
        let mut u = UndoStack::default();
        u.push(Undoable::Copied("/x".into(), None));
        let lone = u.take().expect("the copy");
        let kept = lone.left(0, None, Vec::new());
        assert!(
            matches!(kept, Some(Undoable::Copied(..))),
            "a cancel keeps it"
        );
        u.push(kept.unwrap());
        let failed = io::Error::new(io::ErrorKind::NotFound, "gone");
        let lone = u.take().expect("the copy");
        assert!(
            lone.left(0, Some(&failed), Vec::new()).is_none(),
            "a failure drops it"
        );

        u.push_all(vec![
            Undoable::Copied("/a".into(), None),
            Undoable::Copied("/b".into(), None),
            Undoable::Copied("/c".into(), None),
        ]);
        let batch = u.take().expect("the batch");
        let paths: Vec<_> = (batch.steps().iter())
            .map(|s| match s {
                Undoable::Copied(p, _) => p.clone(),
                _ => panic!("a copy"),
            })
            .collect();
        assert_eq!(paths, ["/c", "/b", "/a"].map(PathBuf::from), "last first");
        match batch.left(1, None, Vec::new()) {
            Some(Undoable::Batch(rest)) => assert!(matches!(
                rest.as_slice(),
                [Undoable::Copied(a, _), Undoable::Copied(b, _)] if *a == Path::new("/a") && *b == Path::new("/b")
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

    #[test]
    fn push_all_keeps_a_lone_operation_and_drops_an_empty_batch() {
        let mut u = UndoStack::default();
        u.push_all(Vec::new());
        assert_eq!(u.label(), None);
        u.push_all(vec![Undoable::Copied(PathBuf::from("/x"), None)]);
        assert_eq!(u.label(), Some(Label::Copy));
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
        let id = file_id(&to);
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
        assert!(
            from.exists() && !to.exists(),
            "the redone move undoes again"
        );
    }

    #[test]
    fn redo_of_a_delete_trashes_it_again_and_redo_of_a_copy_or_new_file_puts_it_back() {
        let t = tempfile::tempdir().unwrap();
        let bins = trash::Bins::new(t.path().join("Trash"), Vec::new());
        let (deleted, copied, made) = (
            t.path().join("d.txt"),
            t.path().join("c.txt"),
            t.path().join("New Text Document.txt"),
        );
        for p in [&deleted, &copied, &made] {
            fs::write(p, "x").unwrap();
        }
        let trashed = bins.trash(&deleted).unwrap().0;
        let mut u = UndoStack::default();
        for (entry, label) in [
            (Undoable::Trash(trashed), Label::Delete),
            (
                Undoable::Copied(copied.clone(), landed(&copied)),
                Label::Copy,
            ),
            (Undoable::New(made.clone(), file_id(&made)), Label::New),
        ] {
            u.push(entry);
            u.undo_in(Some(&bins), false).unwrap().unwrap();
            assert_eq!(redo_label(&u), Some(label));
            u.redo_in(Some(&bins)).unwrap().unwrap();
            assert_eq!(
                u.label(),
                Some(label),
                "the redone entry is a {label:?} again"
            );
        }
        assert!(!deleted.exists() && copied.exists() && made.exists());
        for gone in [&made, &copied] {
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
        let x = t.path().join("x.txt");
        fs::write(&x, "x").unwrap();
        let mut u = UndoStack::default();
        u.push(Undoable::Trash(bins.trash(&x).unwrap().0));
        u.undo_in(Some(&bins), false).unwrap().unwrap();
        bins.policy.global.remove_immediately = true;

        let err = u.redo_in(Some(&bins)).unwrap().unwrap_err();

        assert!(NoBin::of(&err).is_some());
        assert!(x.exists(), "nothing erased");
        assert_eq!(redo_label(&u), None, "the Redo entry goes");
    }

    #[test]
    fn a_redo_of_a_delete_refuses_an_item_changed_since_undo_put_it_back() {
        let t = tempfile::tempdir().unwrap();
        let bins = trash::Bins::new(t.path().join("Trash"), Vec::new());
        let x = t.path().join("x.txt");
        fs::write(&x, "x").unwrap();
        let mut u = UndoStack::default();
        u.push(Undoable::Trash(bins.trash(&x).unwrap().0));
        u.undo_in(Some(&bins), false).unwrap().unwrap();
        fs::write(&x, "edited").unwrap();

        let err = u.redo_in(Some(&bins)).unwrap().unwrap_err();

        assert_eq!(
            err.to_string(),
            "'x.txt' has changed since Undo put it back"
        );
        assert_eq!(fs::read_to_string(&x).unwrap(), "edited");
    }

    #[test]
    fn redo_of_a_batch_runs_its_steps_in_their_first_order() {
        let t = tempfile::tempdir().unwrap();
        let (a, b, c) = (t.path().join("a"), t.path().join("b"), t.path().join("c"));
        fs::write(&a, "x").unwrap();
        let rename = |from: &Path, to: &Path| {
            fs::rename(from, to).unwrap();
            Undoable::Rename {
                from: from.to_path_buf(),
                to: to.to_path_buf(),
                id: file_id(to),
            }
        };
        let mut u = UndoStack::default();
        u.push_all(vec![rename(&a, &b), rename(&b, &c)]);

        u.undo().unwrap().unwrap();
        assert!(a.exists());
        u.redo_in(None).unwrap().unwrap();
        assert!(c.exists() && !a.exists() && !b.exists());
        assert!(u.many(), "the redone batch is one entry");
    }

    #[test]
    fn a_new_action_or_an_undo_that_leaves_nothing_to_redo_drops_the_redo_list() {
        let t = tempfile::tempdir().unwrap();
        let (a, b) = (t.path().join("a"), t.path().join("b"));
        let renamed = || {
            fs::rename(&a, &b).unwrap();
            Undoable::Rename {
                from: a.clone(),
                to: b.clone(),
                id: file_id(&b),
            }
        };
        fs::write(&a, "x").unwrap();
        let mut u = UndoStack::default();
        u.push(renamed());
        u.undo().unwrap().unwrap();
        assert_eq!(redo_label(&u), Some(Label::Rename));
        u.push(Undoable::Copied(t.path().join("y"), None));
        assert_eq!(redo_label(&u), None, "a new action drops it");

        let mut u = UndoStack::default();
        u.push(renamed());
        u.undo().unwrap().unwrap();
        u.push_all(Vec::new());
        assert_eq!(
            redo_label(&u),
            Some(Label::Rename),
            "an empty push is no action"
        );
        let folder = t.path().join("New Folder");
        fs::create_dir(&folder).unwrap();
        u.add(Undoable::New(folder.clone(), file_id(&folder)));
        u.undo().unwrap().unwrap();
        assert!(!folder.exists());
        assert_eq!(
            redo_label(&u),
            None,
            "a removed folder leaves nothing to redo"
        );
    }
}
