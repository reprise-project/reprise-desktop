//! The session's one undo history: every Explorer window, the desktop and Explorer's file jobs push
//! to it and undo from it, in `$XDG_RUNTIME_DIR/reprise-undo`. It is rewritten whole through a
//! rename under `reprise-undo.lock`; readers take no lock.
//!
//! The other locks beside it are taken in the order `.run`, `.putting`, `.lock`, and nobody waits
//! for a job:
//! - `.run`: an undo or redo, until what it leaves is back ([`Running`]);
//! - `.turning`: a Rotate or a rename of many files ([`SharedUndo::hold_for_rotate`]);
//! - `.putting`: a job that moves items into or out of the bins, until the history names what it
//!   needs ([`SharedUndo::hold_bins`]).

use reprisebus::mutex::lock;
use std::collections::{BTreeMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::{EntryId, Label, Redo, Replaced, Reversed, Rewrote, Undo, UndoStack, Undoable};
use crate::bincap::Room;
use crate::bindir::BinDir;
use crate::flock::{Locked, hold, hold_shared};
use crate::trash::Bins;
use reprisekit::tr;

/// For `.lock` at a host's start, and for `.putting`.
const PATIENCE: Duration = Duration::from_millis(200);

/// For the `.lock` of an edit, which no host makes on its loop. Under [`PUT_PATIENCE`]: a clearing
/// edits with `.putting` held alone.
const EDIT_PATIENCE: Duration = Duration::from_secs(2);

/// For the `.lock` of a put-back or a push that would else lose what a person deleted.
const RETRY_FOR: Duration = Duration::from_secs(30);

/// For `.run`: outlasts another process's `held` probe.
const TAKE_PATIENCE: Duration = Duration::from_millis(20);

/// One look of a clearing, with `.putting` held alone: well under [`PATIENCE`], which an Undo waits
/// for it. A test's ends with its items, however slow the machine.
const LOOK: Duration = Duration::from_millis(if cfg!(test) { 30_000 } else { 50 });

/// For `.putting`, held alone only while a history is read.
const PUT_PATIENCE: Duration = Duration::from_secs(5);

const MAGIC: &[u8] = b"reprise-undo 17";

/// Holds [`MAGIC`] and twice the longest [`Label::name`] and [`EntryId`], the history's and Redo's.
const HEAD: u64 = 256;

/// Far past what [`super::CAP`] real batches take. A bigger file is unreadable, so [`encode`] drops
/// the oldest entries to stay within it.
const MAX_SIZE: u64 = 64 << 20;

/// What the steps of an action may take of it, so that its entry and what is around it still fit.
pub(crate) const LARGEST_ENTRY: u64 = MAX_SIZE - (1 << 20);

/// What `it` takes in the history.
pub(crate) fn moded_bytes(it: &crate::rights::Moded) -> u64 {
    json(it).len() as u64 + 1
}

/// Read again whenever another process rewrote the file. A clone is another handle on the same
/// history whose edits wait on nothing the original holds, so a host can edit off its loop.
pub struct SharedUndo {
    file: Option<PathBuf>,
    /// See [`SharedUndo::kept_dir`].
    kept: Option<PathBuf>,
    seen: Arc<Mutex<Seen>>,
    /// [`RETRY_FOR`], shorter in tests.
    retry_for: Duration,
    /// [`TAKE_PATIENCE`], longer in tests.
    take_patience: Duration,
}

impl Default for SharedUndo {
    fn default() -> Self {
        SharedUndo {
            file: None,
            kept: None,
            seen: Arc::default(),
            retry_for: RETRY_FOR,
            take_patience: TAKE_PATIENCE,
        }
    }
}

impl std::fmt::Debug for SharedUndo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("SharedUndo").field(&self.file).finish()
    }
}

impl Clone for SharedUndo {
    fn clone(&self) -> Self {
        let seen = match self.file {
            Some(_) => Arc::default(),
            None => self.seen.clone(),
        };
        SharedUndo { file: self.file.clone(), kept: self.kept.clone(), seen, ..*self }
    }
}

#[derive(Default)]
struct Seen {
    stamp: Option<Stamp>,
    stack: UndoStack,
}

/// Device, inode, change time and size: every write renames a new inode in.
type Stamp = (u64, u64, i64, i64, u64);

/// The bin items (`files/` paths) that the history as of the stamp puts back.
type Needed = Option<(Option<Stamp>, HashSet<PathBuf>)>;

/// Held while an undo runs; [`SharedUndo::put_back`] lets the next one in.
pub struct Running {
    _run: Option<Locked>,
    /// An undo's share of `.putting`.
    _putting: Option<Locked>,
}

/// Held by a Rotate or a rename of many files until its entry is in the history.
pub struct Turning {
    _turning: Locked,
}

/// What a job sent to the bins, which [`SharedUndo::make_room`] takes once its steps are in the
/// history. Dropping one lets go of its hold and clears nothing.
#[derive(Debug, Default)]
pub struct Filled {
    /// Paths under a bin's `files/`.
    items: HashSet<PathBuf>,
    /// Each with the name of the last item that a Delete sent there.
    bins: BTreeMap<PathBuf, Option<OsString>>,
    hold: Option<Locked>,
}

impl Filled {
    pub(crate) fn add(&mut self, files: impl IntoIterator<Item = PathBuf>) {
        for item in files {
            self.fill(&item);
            self.items.insert(item);
        }
    }

    /// For a Delete: the room may take all but `files`.
    pub(crate) fn deleted(&mut self, files: &Path) {
        if let Some(last) = self.fill(files) {
            *last = files.file_name().map(Into::into);
        }
    }

    fn fill(&mut self, files: &Path) -> Option<&mut Option<OsString>> {
        let root = crate::trash::bin_root(files).ok()?;
        Some(self.bins.entry(root.into()).or_default())
    }
}

/// What holds every Undo off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hold {
    Undo,
    Rotate,
    /// A clearing hangs while it takes an item out of a bin.
    Room,
}

impl Hold {
    /// The text of the box for an Undo it turns away.
    pub fn why(self) -> String {
        match self {
            Hold::Undo => tr!("undo-held-undo"),
            Hold::Rotate => tr!("undo-held-rotate"),
            Hold::Room => tr!("undo-held-room"),
        }
    }
}

impl SharedUndo {
    /// In `$XDG_RUNTIME_DIR`, or the process's own without one, which keeps no copies. The copies'
    /// folder under `$XDG_CACHE_HOME/reprise/zip-undo` is named after this machine and the
    /// history's path.
    pub fn session() -> Self {
        let Some(file) = reprisexdg::runtime_dir().map(|dir| dir.join("reprise-undo")) else {
            return Self::default();
        };
        let read = |p: &str| (std::fs::read(p).ok()).filter(|id| !id.trim_ascii().is_empty());
        // A host name can change while a session runs, so the machine id goes first.
        let machine = (read("/etc/machine-id").or_else(|| read("/proc/sys/kernel/hostname")))
            .unwrap_or_default();
        let mut key = super::Fnv::default();
        key.write(machine.trim_ascii());
        key.write(&[0]);
        key.write(file.as_os_str().as_bytes());
        let kept =
            reprisexdg::cache_home().map(|c| c.join(format!("reprise/zip-undo/{:016x}", key.0)));
        SharedUndo { kept, ..Self::at(file) }
    }

    /// Its copies go in the folder `<file>.kept`.
    pub fn at(file: PathBuf) -> Self {
        SharedUndo { kept: Some(beside(&file, ".kept")), file: Some(file), ..SharedUndo::default() }
    }

    /// For the copies of Deletes in zips. None for a process's own history, which outlives no copy.
    pub fn kept_dir(&self) -> Option<PathBuf> {
        self.file.as_ref().and(self.kept.clone())
    }

    fn warn(&self, what: &str, e: &io::Error) {
        let file = self.file.as_deref().unwrap_or(Path::new("-"));
        log::warn!("reprisefs: undo history {}: {what}: {e}", file.display());
    }

    fn read<R>(&self, f: impl FnOnce(&UndoStack) -> R) -> R {
        let mut seen = lock(&self.seen);
        if let Some(file) = &self.file
            && let Err(e) = seen.refresh(file, self.kept.as_deref())
        {
            self.warn("read", &e);
        }
        f(&seen.stack)
    }

    /// Runs `f` on the history as reread under the lock and writes it back. An error changes
    /// nothing: the lock stayed held past [`EDIT_PATIENCE`], or the file cannot be read or written.
    fn edit<R>(&self, f: impl FnOnce(&mut UndoStack) -> R) -> io::Result<R> {
        self.edit_owning(EDIT_PATIENCE, None, f)
    }

    /// [`SharedUndo::edit`], which then removes the copies that no entry names now. While an undo
    /// runs and may need one, only its put-back does, also those it `brought`.
    fn edit_owning<R>(
        &self,
        patience: Duration,
        brought: Option<Vec<PathBuf>>,
        f: impl FnOnce(&mut UndoStack) -> R,
    ) -> io::Result<R> {
        let mut seen = lock(&self.seen);
        let _lock = match &self.file {
            Some(file) => {
                let lock = hold(&beside(file, ".lock"), Some(patience))?;
                seen.refresh(file, self.kept.as_deref())?;
                Some(lock)
            }
            None => None,
        };
        let mut stack = seen.stack.clone();
        let mut owned = stack.copies();
        let running = |file: &PathBuf| busy(&beside(file, ".run"), None);
        let keeps =
            brought.is_none() && !owned.is_empty() && self.file.as_ref().is_some_and(running);
        owned.extend(brought.into_iter().flatten());
        let r = f(&mut stack);
        let stamp = match &self.file {
            Some(file) => Some(save(file, &mut stack)?),
            None => None,
        };
        if !keeps {
            owned.difference(&stack.copies()).for_each(|c| remove_copy(c));
        }
        *seen = Seen { stamp, stack };
        Ok(r)
    }

    /// `edit`, dropped with a warning when it fails. Undo past a lost entry reverses no wrong item,
    /// as every step checks its own.
    fn edit_or_drop(&self, what: &str, f: impl FnOnce(&mut UndoStack)) {
        if let Err(e) = self.edit(f) {
            self.warn(what, &e);
        }
    }

    pub fn push(&self, u: Undoable) {
        self.edit_or_drop("dropped a push", |s| s.push(u))
    }

    /// True when it landed: only then does a Delete in a zip hand its copy to the entry. `waiting`
    /// runs once, before a wait of up to [`RETRY_FOR`].
    pub(crate) fn push_owned(&self, u: Undoable, waiting: impl FnOnce()) -> bool {
        let mut copies = Vec::new();
        u.copies(&mut copies);
        let push = |s: &mut UndoStack| {
            // The first try may have landed and still have failed.
            let held = s.copies();
            if !copies.iter().any(|c| held.contains(c)) {
                s.push(u.clone());
            }
        };
        let Err(e) = self.edit(push) else {
            return true;
        };
        self.warn("retrying a push", &e);
        waiting();
        let pushed = self.edit_owning(self.retry_for, None, push);
        pushed.inspect_err(|e| self.warn("dropped a push", e)).is_ok()
    }

    /// For rewrites the history holds no entry for, as a save into a zip.
    pub fn explain(&self, rewrites: &[(PathBuf, Rewrote)]) {
        if !rewrites.is_empty() {
            self.edit_or_drop("dropped a rewrite of a zip", |s| s.explain(rewrites))
        }
    }

    #[cfg(test)]
    pub(crate) fn retrying_for(mut self, retry_for: Duration) -> Self {
        self.retry_for = retry_for;
        self
    }

    pub fn push_all(&self, batch: Vec<Undoable>) {
        if !batch.is_empty() {
            self.edit_or_drop("dropped a push", |s| s.push_all(batch))
        }
    }

    pub fn push_turned(&self, batch: Vec<Undoable>, replaced: &[Replaced]) {
        if !batch.is_empty() {
            self.edit_or_drop("dropped a push", |s| s.push_turned(batch, replaced))
        }
    }

    /// [`UndoStack::clear`].
    pub fn clear(&self) {
        self.edit_or_drop("dropped a clear", UndoStack::clear)
    }

    /// One edit, so no other lands between the two.
    pub fn clear_then_push(&self, batch: Vec<Undoable>) {
        self.edit_or_drop("dropped a clear", |s| {
            s.clear();
            s.push_all(batch);
        })
    }

    /// Removes the history file, for a new session while no other of the user runs (the
    /// compositor's `spawn::drops_undo_history`): the next push starts a history that no undo taken
    /// from the old one reaches. Its copies go too, but not one that a running undo or Delete holds
    /// locked.
    pub fn forget(&self) {
        let Some(file) = &self.file else {
            *lock(&self.seen) = Seen::default();
            return;
        };
        let removed = hold(&beside(file, ".lock"), Some(PATIENCE)).and_then(|_lock| {
            match std::fs::remove_file(file) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
            if let Some(dir) = &self.kept {
                let up = std::fs::read_to_string("/proc/uptime").ok();
                let up = up.and_then(|up| crate::sysinfo::uptime_secs(&up));
                remove_idle_copies(dir, up.map(Duration::from_secs));
            }
            Ok(())
        });
        if let Err(e) = removed {
            self.warn("kept it", &e);
        }
    }

    /// [`UndoStack::forget_erased`].
    pub fn forget_erased(&self, erased: &[PathBuf]) {
        if !erased.is_empty() {
            self.edit_or_drop("kept entries an erase reached", |s| s.forget_erased(erased))
        }
    }

    /// Keeps every [`SharedUndo::make_room`] off while a job moves files into or out of the bins,
    /// until it hands what this collects to its own.
    pub(crate) fn hold_bins(&self) -> Filled {
        let hold = self.file.as_ref().and_then(|file| {
            hold_shared(&beside(file, ".putting"), Some(PUT_PATIENCE))
                .inspect_err(|e| self.warn("a job does not hold the bins", e))
                .ok()
        });
        Filled { hold, ..Filled::default() }
    }

    /// Cuts the bins of `filled` back to their limits, oldest first. While another
    /// job runs nothing goes, and the bin waits for the next Delete.
    pub fn make_room(&self, bins: &Bins, filled: Filled) {
        let Filled { items, bins: filled, hold } = filled;
        // What a later job sends to one bin while another is erased is not this job's to take.
        let mut filled: Vec<_> =
            filled.iter().map(|(root, last)| (root, last, crate::bincap::stamp(root))).collect();
        drop(hold);
        // A drive may have stopped answering.
        filled.sort_by_key(|(root, ..)| **root != bins.home);
        for (root, last, seen) in filled {
            // The process's own history does not know what other jobs need.
            if self.file.is_none() && last.is_none() {
                continue;
            }
            if let Err(e) = self.cut_back(bins, (root, seen), last.as_deref(), &items)
                && e.kind() != io::ErrorKind::NotFound
            {
                self.warn("left a bin over its limit", &e);
            }
        }
    }

    /// After a Delete all but its `last` item may go; after any other job what it sent there, the
    /// `items`, stays with what the history needs. `seen` is the bin's stamp at the job's end.
    fn cut_back(
        &self,
        bins: &Bins,
        (root, seen): (&Path, Option<crate::bincap::Stamp>),
        last: Option<&OsStr>,
        items: &HashSet<PathBuf>,
    ) -> io::Result<()> {
        let bin = BinDir::open(root)?;
        let Some(left) = self.alone(|| bin.left_aside()) else {
            return Ok(());
        };
        for aside in left {
            let whole = crate::ops::refuse_cut_off(&root.join("expunged").join(&aside));
            if let Err(e) = whole.and_then(|()| bin.erase_aside(&aside)) {
                log::warn!("trash: a killed clearing's rest stays in {}: {e}", root.display());
            }
        }
        // A long history is read here, and found unchanged under the hold.
        let mut needed = Needed::default();
        self.needs(&mut needed, Path::new(""));
        let cap = bins.limit(root).unwrap_or(u64::MAX);
        let keep = last.unwrap_or_default();
        crate::bincap::make_room((root, &bin), seen, cap, keep, |room| {
            let looked = self.alone(|| {
                let (mut gone, more) = take_some(room, |files| {
                    last.is_some() || !(items.contains(files) || self.needs(&mut needed, files))
                });
                gone.retain(|files| self.needs(&mut needed, files));
                // While no Delete can send another item there under these names.
                self.forget_gone(&gone);
                more
            });
            looked.unwrap_or(false)
        });
        Ok(())
    }

    /// Whether an entry puts the bin item `files` back; yes when the history cannot be read. `known`
    /// is what the last look found.
    fn needs(&self, known: &mut Needed, files: &Path) -> bool {
        let mut seen = lock(&self.seen);
        if let Some(file) = &self.file
            && let Err(e) = seen.refresh(file, self.kept.as_deref())
        {
            self.warn("read", &e);
            return true;
        }
        if known.as_ref().is_none_or(|(at, _)| *at != seen.stamp) {
            *known = Some((seen.stamp, seen.stack.needed()));
        }
        known.as_ref().is_some_and(|(_, all)| all.contains(files))
    }

    /// Runs `f` while no job shares `.putting`, else None. It waits for nobody, so of two jobs the
    /// last to end clears and keeps its own item. An older Reprise's undo holds `.run` alone.
    fn alone<R>(&self, f: impl FnOnce() -> R) -> Option<R> {
        let Some(file) = &self.file else {
            return Some(f());
        };
        let _putting = hold(&beside(file, ".putting"), None).ok()?;
        (!busy(&beside(file, ".run"), Some(TAKE_PATIENCE))).then(f)
    }

    pub fn forget_gone(&self, files: &[PathBuf]) {
        if !files.is_empty() {
            self.edit_or_drop("kept gone trash entries", |s| s.forget_gone(files))
        }
    }

    /// Reads only the history's head, as the whole may run to [`MAX_SIZE`] and a host's loop asks.
    /// An Undo row with the label takes that entry ([`SharedUndo::take_entry`]).
    pub fn head(&self) -> Option<(EntryId, Label)> {
        self.heads().0
    }

    /// Both heads from one read, the second for [`SharedUndo::take_redo`] with the label of the
    /// entry it redoes.
    pub fn heads(&self) -> Heads {
        let Some(file) = &self.file else {
            let seen = lock(&self.seen);
            let undo = (seen.stack.entries.last()).and_then(|(id, u)| Some((*id, u.label()?)));
            return (undo, seen.stack.redo_head());
        };
        let read = || -> io::Result<Vec<u8>> {
            let mut head = Vec::new();
            File::open(file)?.take(HEAD).read_to_end(&mut head)?;
            Ok(head)
        };
        match read() {
            Ok(head) => head_of(&head),
            Err(e) if e.kind() == io::ErrorKind::NotFound => (None, None),
            Err(e) => {
                self.warn("read", &e);
                (None, None)
            }
        }
    }

    pub fn label(&self) -> Option<Label> {
        self.head().map(|(_, label)| label)
    }

    /// What makes an Undo do nothing now, in any process. Off a loop only: it waits for a
    /// clearing's look.
    pub fn held(&self) -> Option<Hold> {
        let putting = beside(self.file.as_ref()?, ".putting");
        self.held_by_job().or_else(|| {
            let room = hold_shared(&putting, Some(PATIENCE));
            matches!(room, Err(e) if e.kind() == io::ErrorKind::WouldBlock).then_some(Hold::Room)
        })
    }

    /// [`SharedUndo::held`] but for a clearing, as a host's loop can afford it.
    pub fn held_by_job(&self) -> Option<Hold> {
        let file = self.file.as_ref()?;
        // Long enough to outlast a clearing's look.
        if busy(&beside(file, ".run"), Some(Duration::from_millis(2))) {
            return Some(Hold::Undo);
        }
        busy(&beside(file, ".turning"), None).then_some(Hold::Rotate)
    }

    /// Keeps every Undo and Redo off until dropped; several jobs share it. None for a process's own
    /// history or when the hold cannot be taken.
    pub fn hold_for_rotate(&self) -> Option<Turning> {
        let turning = beside(self.file.as_ref()?, ".turning");
        // Outlasts a `held` probe or a take's check, which hold it exclusively.
        match hold_shared(&turning, Some(Duration::from_millis(20))) {
            Ok(held) => Some(Turning { _turning: held }),
            Err(e) => {
                self.warn("Undo is not held off for a Rotate or a rename", &e);
                None
            }
        }
    }

    /// `f` on the entry Undo would reverse next, as the file holds it now.
    pub fn top<R>(&self, f: impl FnOnce(EntryId, &Undoable) -> R) -> Option<R> {
        self.top_of(false, f)
    }

    /// [`SharedUndo::top`], or with `redo` that of the Redo list, whose reversal redoes.
    pub fn top_of<R>(&self, redo: bool, f: impl FnOnce(EntryId, &Undoable) -> R) -> Option<R> {
        self.read(|s| match redo {
            true => s.redo.last().map(|r| f(r.id, &r.item)),
            false => s.entries.last().map(|(id, u)| f(*id, u)),
        })
    }

    /// The most recent entry; None while another undo runs. A shared history keeps it until it is
    /// put back, for another try once this process was killed.
    pub fn take(&self) -> Option<(Undo, Running)> {
        self.take_with(UndoStack::take).ok()?
    }

    /// [`SharedUndo::take`] when the top is still `id`. An error, as a history that cannot be
    /// written, leaves the entry on it.
    pub fn take_entry(&self, id: EntryId) -> io::Result<Option<(Undo, Running)>> {
        self.take_with(|s| s.take_entry(id))
    }

    /// [`SharedUndo::take_entry`] of the Redo list.
    pub fn take_redo(&self, id: EntryId) -> io::Result<Option<(Undo, Running)>> {
        self.take_with(|s| s.take_redo(id))
    }

    /// Records that the call which the Undo of entry `id` was stuck in as it was put back reversed
    /// `step` after all.
    pub fn went_back_late(&self, id: EntryId, step: &Undoable, reversed: Reversed) {
        let Ok(Some((mut undo, running))) = self.take_with(|s| s.take_late(id)) else {
            return;
        };
        let done = usize::from(undo.first(step));
        let reversed = if done == 1 { reversed } else { Reversed::default() };
        self.put_back(undo, running, done, None, reversed);
    }

    fn take_with(
        &self,
        take: impl FnOnce(&mut UndoStack) -> Option<Undo>,
    ) -> io::Result<Option<(Undo, Running)>> {
        let lock = match &self.file {
            None => None,
            Some(file) => match hold(&beside(file, ".run"), Some(self.take_patience)) {
                Ok(_) if busy(&beside(file, ".turning"), Some(Duration::from_millis(20))) => {
                    return Ok(None);
                }
                Ok(f) => Some(f),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(None),
                Err(e) => return Err(e),
            },
        };
        let putting = match (self.file.as_ref())
            .map(|file| hold_shared(&beside(file, ".putting"), Some(PATIENCE)))
            .transpose()
        {
            Ok(shared) => shared,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(None),
            Err(e) => return Err(e),
        };
        // Written though unchanged: an undo whose end the history could not take does not start.
        let undo = self.edit(|s| match self.file {
            Some(_) => take(&mut s.clone()),
            None => take(s),
        })?;
        Ok(undo.map(|undo| (undo, Running { _run: lock, _putting: putting })))
    }

    /// [`UndoStack::put_back`] in the entry's place, waiting up to [`RETRY_FOR`] for the lock. The
    /// copies of steps not put back go once that is written; until it is, the entry stays whole.
    pub fn put_back(
        &self,
        undo: Undo,
        _running: Running,
        done: usize,
        error: Option<&io::Error>,
        mut reversed: Reversed,
    ) -> Option<EntryId> {
        let rewrote = std::mem::take(&mut reversed.rewrote);
        let replaced = std::mem::take(&mut reversed.replaced);
        let passed = reversed.again();
        let failed = undo.failed(done, error, &reversed);
        let turn = undo.turn(reversed, done);
        let (entry, copies) = (undo.entry(), undo.copies());
        let left = undo.leftover(done, error, passed, failed);
        let restored = |s: &mut UndoStack| {
            s.entries.retain(|(id, _)| *id != entry);
            s.redo.retain(|r| r.id != entry);
            let id = left.and_then(|left| s.restore(left));
            s.turn(turn);
            s.explain(&rewrote);
            s.follow_turns(&replaced);
            id
        };
        self.edit_owning(self.retry_for, Some(copies), restored)
            .inspect_err(|e| self.warn("kept an entry as it was before its undo", e))
            .ok()?
    }
}

impl Seen {
    /// Reparses a changed `file`. A missing or unparsable one is a history that starts over; one
    /// that cannot be opened or read is an error, and the copy here stays.
    fn refresh(&mut self, file: &Path, kept: Option<&Path>) -> io::Result<()> {
        let f = match File::open(file) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                if self.stamp.take().is_some() {
                    self.stack = UndoStack::default();
                }
                return Ok(());
            }
            Err(e) => return Err(e),
        };
        let now = stamp(&f.metadata()?);
        if self.stamp == Some(now) {
            return Ok(());
        }
        let mut data = Vec::new();
        f.take(MAX_SIZE + 1).read_to_end(&mut data)?;
        self.stack = decode(&data, kept).unwrap_or_else(|| {
            log::warn!("reprisefs: undo history {} is unreadable", file.display());
            UndoStack::default()
        });
        self.stamp = Some(now);
        Ok(())
    }
}

/// The top entries of the history and of the Redo list.
pub type Heads = (Option<(EntryId, Label)>, Option<(EntryId, Label)>);

/// [`Heads`] from the start of a history file.
fn head_of(head: &[u8]) -> Heads {
    let mut fields = head.split(|&b| b == 0);
    if fields.next() != Some(MAGIC) {
        return (None, None);
    }
    let mut next = || {
        let label = fields.next()?;
        let id = fields.next()?;
        let label = Label::named(std::str::from_utf8(label).ok()?)?;
        let id = std::str::from_utf8(id).ok()?.parse().ok()?;
        Some((id, label))
    };
    (next(), next())
}

fn stamp(m: &std::fs::Metadata) -> Stamp {
    (m.dev(), m.ino(), m.ctime(), m.ctime_nsec(), m.size())
}

fn beside(file: &Path, suffix: &str) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

/// Takes the oldest items that `may_go`, for one [`LOOK`]. Returns their `files/` paths and whether
/// there may be more.
fn take_some(room: &mut Room, mut may_go: impl FnMut(&Path) -> bool) -> (Vec<PathBuf>, bool) {
    let since = Instant::now();
    let mut gone = Vec::new();
    while let Some(files) = room.oldest().filter(|files| may_go(files)) {
        if !room.take() {
            break;
        }
        gone.push(files);
        if since.elapsed() >= LOOK {
            return (gone, true);
        }
    }
    (gone, false)
}

/// Whether another holder keeps `path` past `patience`.
fn busy(path: &Path, patience: Option<Duration>) -> bool {
    matches!(hold(path, patience), Err(e) if e.kind() == io::ErrorKind::WouldBlock)
}

/// For a Delete whose entry is gone.
fn remove_copy(copy: &Path) {
    match std::fs::remove_file(copy) {
        Ok(()) => log::info!("reprisefs: removed {}, which no Undo names", copy.display()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => log::warn!("reprisefs: cannot remove {}: {e}", copy.display()),
    }
}

/// Removes the copies nothing holds locked, then `dir` once it is empty. A program that outlived
/// its session may use one unheld where locks are refused: there one goes if older than this boot.
fn remove_idle_copies(dir: &Path, up: Option<Duration>) {
    // For a clock set right since, or a file server's own.
    const CLOCK_OFF: Duration = Duration::from_secs(24 * 3600);
    let Ok(kids) = std::fs::read_dir(dir) else {
        return;
    };
    for kid in kids.flatten() {
        if !crate::zipwrite::is_copy_name(&kid.file_name()) {
            continue;
        }
        let path = kid.path();
        // NFS gives an exclusive lock only on a file open for writing.
        let Ok(copy) = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
            .open(&path)
        else {
            continue;
        };
        let made = copy.metadata().and_then(|m| m.modified()).ok();
        let age = made.and_then(|t| t.elapsed().ok());
        let before_boot = (age.zip(up)).is_some_and(|(age, up)| age > up + CLOCK_OFF);
        // Held till the copy is gone, so no Undo takes it up meanwhile.
        let _idle = match Locked::try_new(copy, libc::LOCK_EX) {
            Ok(held) => Some(held),
            Err(e) if before_boot && crate::flock::refuses_locks(&e) => None,
            Err(_) => continue,
        };
        remove_copy(&path);
    }
    let _ = std::fs::remove_dir(dir);
}

fn save(file: &Path, stack: &mut UndoStack) -> io::Result<Stamp> {
    let new = beside(file, ".new");
    let mut f =
        OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&new)?;
    f.write_all(&encode(stack, MAX_SIZE))?;
    std::fs::rename(&new, file)?;
    Ok(stamp(&f.metadata()?))
}

fn json(value: &impl serde::Serialize) -> Vec<u8> {
    serde_json::to_vec(value).expect("a map has text for keys, and only others can fail")
}

/// What a line holds: the number of its [`EntryId`], for one of Redo the label, and the entry.
type Line = (u64, Option<Label>, Undoable);

fn line(id: EntryId, label: Option<Label>, item: &Undoable) -> Vec<u8> {
    let mut out = json(&(id.n, label, item));
    out.push(b'\n');
    out
}

/// The nonce, epoch, pushed, actions and stuck of a stack.
type Counts = (u64, u64, u64, u64, Option<u64>);

/// [`head_of`]'s fields and [`Counts`] on a line, then a [`Line`] for each entry, oldest first, and
/// for each of Redo's. `stack` keeps the newest entries that fit in `max` bytes.
fn encode(stack: &mut UndoStack, max: u64) -> Vec<u8> {
    // The first line takes at most two `HEAD`s.
    let cap = max.saturating_sub(2 * HEAD);
    let mut room = cap;
    let entry = |(id, u): &(EntryId, Undoable)| line(*id, None, u);
    let kept = newest_that_fit(&mut stack.entries, entry, cap, &mut room);
    let redone = |r: &Redo| line(r.id, Some(r.label), &r.item);
    let redo = newest_that_fit(&mut stack.redo, redone, cap, &mut room);
    let mut out = [MAGIC, b"\0"].concat();
    let top = stack.entries.last().map(|(id, u)| (*id, u.label()));
    for head in [top, stack.redo_head().map(|(id, label)| (id, Some(label)))] {
        let (id, label) = head.unzip();
        let id = id.map_or("-".into(), |id| id.to_string());
        let label = label.flatten().map_or("-", Label::name);
        out.extend(format!("{label}\0{id}\0").as_bytes());
    }
    let stuck = stack.stuck.map(|id| id.n);
    let counts: Counts = (stack.nonce, stack.epoch, stack.pushed, stack.actions, stuck);
    out.extend(json(&counts));
    out.push(b'\n');
    kept.into_iter().rev().chain(redo.into_iter().rev()).for_each(|line| out.extend(line));
    out
}

/// Encodes the newest items that fit, newest first, and takes them off `room`; `list` keeps just
/// those. One bigger than `cap` stops it with a warning.
fn newest_that_fit<T>(
    list: &mut Vec<T>,
    bytes_of: impl Fn(&T) -> Vec<u8>,
    cap: u64,
    room: &mut u64,
) -> Vec<Vec<u8>> {
    let mut keep = vec![false; list.len()];
    let mut kept = Vec::new();
    for (i, item) in list.iter().enumerate().rev() {
        let bytes = bytes_of(item);
        let size = bytes.len() as u64;
        if size > cap {
            log::warn!("reprisefs: undo history left out an entry of {size} bytes");
            break;
        }
        if size > *room {
            break;
        }
        *room -= size;
        keep[i] = true;
        kept.push(bytes);
    }
    let mut keep = keep.into_iter();
    list.retain(|_| keep.next() == Some(true));
    kept
}

/// The history [`encode`] wrote, its copies in `kept`. An entry of an unknown kind makes it all
/// unreadable, so that an older process starts over and reaches past none.
fn decode(data: &[u8], kept: Option<&Path>) -> Option<UndoStack> {
    if data.len() as u64 > MAX_SIZE {
        return None;
    }
    let mut lines = data.strip_suffix(b"\n")?.split(|&b| b == b'\n');
    let mut head = lines.next()?.split(|&b| b == 0);
    if head.next()? != MAGIC {
        return None;
    }
    let counts: Counts = serde_json::from_slice(head.nth(4)?).ok()?;
    let (nonce, epoch, pushed, actions, stuck) = counts;
    let id = |n| EntryId { history: nonce, n };
    let stuck = stuck.map(id);
    let (mut entries, mut redo) = (Vec::new(), Vec::new());
    for line in lines {
        let (n, label, mut item): Line = serde_json::from_slice(line).ok()?;
        item.place_copies(kept).then_some(())?;
        match label {
            Some(label) => redo.push(Redo { id: id(n), item, label }),
            None => entries.push((id(n), item)),
        }
    }
    Some(UndoStack { entries, nonce, epoch, pushed, redo, actions, stuck })
}

#[cfg(test)]
mod clearings;
#[cfg(test)]
mod killed_tests;

#[cfg(test)]
mod tests {
    use super::super::CAP;
    use super::*;
    use crate::rights::Stand;
    use crate::trash::Trashed;
    use crate::undo::{About, Dates, ItemId, Landed, ZipFile};
    use crate::zipwrite::{Entries, ZipUndo};

    fn two_windows() -> (tempfile::TempDir, SharedUndo, SharedUndo) {
        let t = tempfile::tempdir().unwrap();
        let file = t.path().join("reprise-undo");
        (t, SharedUndo::at(file.clone()), SharedUndo::at(file))
    }

    fn path_of(undo: &Undo) -> PathBuf {
        match undo.steps() {
            [Undoable::Landed(p, ..) | Undoable::New(p, _) | Undoable::Rename { to: p, .. }] => {
                p.clone()
            }
            s => panic!("one step: {s:?}"),
        }
    }

    /// Takes the top entry, of one step, as reversed.
    fn undone(u: &SharedUndo) -> Option<PathBuf> {
        let (undo, running) = u.take()?;
        let path = path_of(&undo);
        u.put_back(undo, running, 1, None, Reversed::default());
        Some(path)
    }

    #[test]
    fn two_windows_undo_one_history_newest_first() {
        let (_t, a, b) = two_windows();
        a.push(Undoable::Landed("/a/copy".into(), None, Label::Copy));
        b.push(Undoable::Rename { from: "/b/old".into(), to: "/b/new".into(), id: None });
        a.push(Undoable::New("/a/New Folder".into(), None));
        assert_eq!(b.label(), Some(crate::undo::Label::New), "b sees a's latest");

        let order: Vec<PathBuf> = std::iter::from_fn(|| undone(&a)).collect();
        assert_eq!(order, ["/a/New Folder", "/b/new", "/a/copy"].map(PathBuf::from));
        assert_eq!(b.label(), None);
    }

    #[test]
    fn a_second_undo_does_nothing_while_one_runs() {
        let (_t, a, b) = two_windows();
        a.push(Undoable::Landed("/x".into(), None, Label::Copy));
        b.push(Undoable::Landed("/y".into(), None, Label::Copy));
        let (undo, running) = a.take().expect("a takes the newest");
        assert!(b.take().is_none(), "b waits for a's undo");
        assert!(a.take().is_none(), "so does a second Undo in a");
        a.put_back(undo, running, 1, None, Reversed::default());
        let (undo, _) = b.take().expect("b's turn");
        assert_eq!(path_of(&undo), Path::new("/x"));
    }

    #[test]
    fn the_next_try_after_an_undo_killed_amid_it_takes_back_the_rest() {
        let others = [("a", "A"), ("b", "B"), ("c", "sub/c")];
        let swapped = [("a", "a (2)"), ("b", "a"), ("a (2)", "b")];
        for (names, went) in [others, swapped].iter().flat_map(|n| (0..=3).map(move |w| (n, w))) {
            let (t, a, b) = two_windows();
            let p = |n: &str| t.path().join(n);
            std::fs::create_dir(p("sub")).unwrap();
            ["a", "b", "c"].iter().for_each(|n| std::fs::write(p(n), n).unwrap());
            let steps = names.map(|(from, to)| {
                std::fs::rename(p(from), p(to)).unwrap();
                let id = super::super::item_id(&p(to));
                let (from, to) = (p(from), p(to));
                match to.parent() == from.parent() {
                    true => Undoable::Rename { from, to, id },
                    false => Undoable::Move { from, to, listed: false, id, left: None, link: None },
                }
            });
            a.push_all(steps.into());
            let (undo, running) = a.take().unwrap();
            for step in undo.run(false).iter().take(went) {
                step.reverse(None, &mut Reversed::default()).unwrap();
            }
            // As its process ends.
            drop((undo, running));

            let (undo, running) = b.take().expect("the entry");
            let (done, error, reversed) = undo.reverse(None, false);
            assert!(
                error.is_none() && reversed.passed.is_empty(),
                "{names:?} {went}: {reversed:?}"
            );
            b.put_back(undo, running, done, None, reversed);
            for n in ["a", "b", "c"] {
                assert_eq!(std::fs::read_to_string(p(n)).unwrap(), n, "{names:?} {went}");
            }
            assert_eq!(a.label(), None, "{names:?} {went}");
            let (redo, _) = a.take_redo(a.heads().1.unwrap().0).unwrap().unwrap();
            assert_eq!(redo.steps().len(), 3, "{names:?} {went}: Redo has them all");
        }
    }

    #[test]
    fn what_an_undo_leaves_goes_below_what_another_window_pushed_since() {
        let (_t, a, b) = two_windows();
        a.push(Undoable::Landed("/x".into(), None, Label::Copy));
        let (undo, running) = a.take().unwrap();
        b.push(Undoable::New("/newer".into(), None));
        let left =
            a.put_back(undo, running, 0, None, Reversed::default()).expect("a cancel keeps it");
        assert_eq!(undone(&b).unwrap(), Path::new("/newer"));
        let (undo, _) = b.take_entry(left).unwrap().expect("ids hold across windows");
        assert_eq!(path_of(&undo), Path::new("/x"));
    }

    #[test]
    fn a_new_session_offers_no_undo_from_the_one_before() {
        let (_t, old, new) = two_windows();
        old.push(Undoable::Landed("/x".into(), None, Label::Copy));
        let (undo, running) = old.take().unwrap();
        old.push(Undoable::New("/y".into(), None));
        assert_eq!(new.label(), Some(crate::undo::Label::New));
        new.forget();
        assert_eq!(new.label(), None);
        assert!(new.take().is_none());
        assert_eq!(old.put_back(undo, running, 0, None, Reversed::default()), None);
        new.push(Undoable::Landed("/z".into(), None, Label::Copy));
        assert_eq!(paths(&lock(&new.seen).stack), [PathBuf::from("/z")]);
    }

    #[test]
    fn a_clear_in_one_window_drops_an_undo_another_has_under_way() {
        let (_t, a, b) = two_windows();
        a.push(Undoable::Landed("/x".into(), None, Label::Copy));
        let (undo, running) = a.take().unwrap();
        b.clear();
        assert_eq!(a.put_back(undo, running, 0, None, Reversed::default()), None);
        assert_eq!(b.label(), None);
    }

    /// An entry of each kind, with odd values.
    fn every_kind(undos: &SharedUndo) -> Vec<Undoable> {
        let odd = PathBuf::from(OsStr::from_bytes(b"/d/caf\xe9\nnew"));
        let folder = Trashed {
            original: "/a/D".into(),
            name: "D".into(),
            files: "/T/files/D.2".into(),
            info: "/T/info/D.2.trashinfo".into(),
            deleted: None,
            folder: Some(odd.clone()),
        };
        vec![
            Undoable::Move {
                from: "/a/x".into(),
                to: odd.clone(),
                listed: true,
                id: Some(ItemId { file: (8, u64::MAX), born: Some(u64::MAX) }),
                left: Some((8, 9)),
                link: None,
            },
            Undoable::Move {
                from: "/a/ln".into(),
                to: "/b/ln".into(),
                listed: false,
                id: Some((8, 10).into()),
                left: None,
                link: Some("../caf\u{e9}/x".into()),
            },
            Undoable::Rename { from: "/a/y".into(), to: "/a/z".into(), id: None },
            Undoable::trashed(Trashed {
                original: "/a/t.txt".into(),
                name: "t.txt".into(),
                files: "/T/files/t.txt".into(),
                info: "/T/info/t.txt.trashinfo".into(),
                deleted: Some(-5),
                folder: None,
            }),
            Undoable::Emptied("/a/Reports".into(), 0o750),
            Undoable::Batch(
                About {
                    label: Some(Label::Sort),
                    places: vec![crate::ops::Target::of(Path::new("/a"))],
                },
                vec![Undoable::Emptied("/a/b".into(), 0o700)],
            ),
            Undoable::Batch(
                About::default(),
                vec![
                    Undoable::FromBin(folder.clone(), 0o2755),
                    Undoable::Landed(
                        "/a/c".into(),
                        Some(Landed { id: (1, 2), contents: u64::MAX }),
                        Label::Copy,
                    ),
                    Undoable::New("/a/n".into(), None),
                    Undoable::Folder("/a/2024".into(), (1, 2)),
                    Undoable::Turned {
                        path: "/a/p.jpg".into(),
                        cw: false,
                        dev: u64::MAX,
                        left: u64::MAX,
                        dates: Dates { was: (-1, 2), left: (i64::MAX, 3) },
                    },
                    Undoable::Allowed {
                        path: "/a/d".into(),
                        items: ["", "in/x.txt"]
                            .map(|rel| crate::rights::Moded {
                                rel: rel.into(),
                                id: ItemId { file: (1, u64::MAX), born: Some(u64::MAX) },
                                group: 100,
                                was: Stand { mode: 0o640, passed: None },
                                left: Stand {
                                    mode: 0o7757,
                                    passed: Some(crate::rights::Passed { group: 5, others: 7 }),
                                },
                            })
                            .into(),
                    },
                    Undoable::Landed(
                        "/a/e".into(),
                        Some(Landed { id: (3, 4), contents: 5 }),
                        Label::Extract,
                    ),
                    Undoable::Landed("/a/r".into(), None, Label::Restore),
                    Undoable::Unbinned {
                        was: folder.clone(),
                        at: "/a/s".into(),
                        landed: Some(Landed { id: (6, 7), contents: 8 }),
                    },
                    Undoable::InZip {
                        zip: odd.clone(),
                        rewrote: Rewrote {
                            read: ZipFile {
                                dev: u64::MAX,
                                ino: 2,
                                len: 3,
                                mtime: (-4, 999_999_999),
                            },
                            left: file(6),
                        },
                        wrote: ZipUndo::Added {
                            added: crate::zipwrite::Entries {
                                roots: vec!["docs/caf\u{e9}.txt".into(), "docs/sub".into()],
                                count: 7,
                                digest: u64::MAX,
                            },
                            made: true,
                        },
                    },
                    Undoable::InZip {
                        zip: odd.clone(),
                        rewrote: Rewrote { read: file(2), left: file(6) },
                        wrote: ZipUndo::Deleted(crate::zipwrite::Kept {
                            entries: crate::zipwrite::Entries {
                                roots: vec!["docs".into()],
                                count: 3,
                                digest: 9,
                            },
                            copy: undos.kept_dir().unwrap().join(".deleted.0123456789abcdef.zip"),
                            zip: file(6),
                        }),
                    },
                    Undoable::InZip {
                        zip: odd.clone(),
                        rewrote: Rewrote { read: file(2), left: file(6) },
                        wrote: ZipUndo::Renamed {
                            from: "docs/old name".into(),
                            now: crate::zipwrite::Entries {
                                roots: vec!["docs/new name".into()],
                                count: 1,
                                digest: 4,
                            },
                        },
                    },
                ],
            ),
        ]
    }

    #[test]
    fn every_kind_of_entry_reads_back_as_written() {
        let (_t, a, b) = two_windows();
        let entries = every_kind(&a);
        for u in entries.clone() {
            a.push(u);
        }
        a.clear();
        for u in entries {
            a.push(u);
        }
        b.top(|_, _| ());
        let (read, written) = (lock(&b.seen), lock(&a.seen));
        let (read, written) = (&read.stack, &written.stack);
        assert_eq!(format!("{:?}", read.entries), format!("{:?}", written.entries));
        assert_eq!((read.nonce, read.epoch, read.pushed), (written.nonce, 1, 14));
    }

    #[test]
    fn a_history_naming_what_reprise_never_writes_is_unreadable() {
        let (t, a, _) = two_windows();
        every_kind(&a).into_iter().for_each(|u| a.push(u));
        let file = t.path().join("reprise-undo");
        let whole = std::fs::read_to_string(&file).unwrap();
        let reads = |text: &str| {
            std::fs::write(&file, text).unwrap();
            readable(&a)
        };
        assert!(reads(&whole));
        let absolute: Vec<usize> = whole.match_indices("\"/").map(|(at, _)| at).collect();
        assert!(absolute.len() > 20, "{whole}");
        for at in absolute {
            let relative = format!("{}\"{}", &whole[..at], &whole[at + 2..]);
            assert!(!reads(&relative), "{}", &whole[at..whole.len().min(at + 60)]);
        }
        let copy = "\".deleted.0123456789abcdef.zip\"";
        for (written, odd) in [
            ("/T/files/t.txt", "/T/t.txt"),
            ("/T/files/t.txt", "/home/u/.profile"),
            ("/T/files/t.txt", "/T/files/.."),
            ("/T/files/t.txt", "/T/files/t%00.txt"),
            ("\"docs\"", "\"../docs\""),
            ("\"docs\"", "\"/docs\""),
            ("\"docs\"", "\"\""),
            ("\"docs/old%20name\"", "\"docs/../../x\""),
            ("\"in/x.txt\"", "\"../x.txt\""),
            (copy, "\"notes.zip\""),
            (copy, "\"../.deleted.0123456789abcdef.zip\""),
        ] {
            assert!(whole.contains(written), "{written}");
            assert!(!reads(&whole.replace(written, odd)), "{odd}");
        }
    }

    #[test]
    fn a_history_nested_or_grown_past_what_reprise_writes_is_unreadable() {
        let (t, a, _) = two_windows();
        a.push(Undoable::New("/a/x".into(), None));
        let file = t.path().join("reprise-undo");
        let flat = std::fs::read_to_string(&file).unwrap();
        let new = flat.find("{\"New\"").unwrap();
        let item = flat[new..].trim_end().strip_suffix(']').unwrap();
        let nested = |depth: usize| {
            let open = "{\"Batch\":[{\"label\":null,\"places\":[]},[".repeat(depth);
            let close = "]]}".repeat(depth);
            format!("{}{open}{item}{close}]\n", &flat[..new])
        };
        std::fs::write(&file, nested(2)).unwrap();
        assert!(readable(&a));
        std::fs::write(&file, nested(100_000)).unwrap();
        assert!(!readable(&a), "refused without recursing that deep");

        let mut big = flat.into_bytes();
        big.resize(MAX_SIZE as usize + 1, b'\n');
        std::fs::write(&file, big).unwrap();
        assert!(!readable(&a));
        assert_eq!(a.label(), Some(Label::New), "the label reads the head alone");
    }

    fn readable(u: &SharedUndo) -> bool {
        u.top(|_, _| ()).is_some()
    }

    #[test]
    fn the_head_names_the_top_entry_of_every_kind() {
        let (t, a, b) = two_windows();
        let trashed = Trashed {
            original: "/a/t.txt".into(),
            name: "t.txt".into(),
            files: "/T/files/t.txt".into(),
            info: "/T/info/t.txt.trashinfo".into(),
            deleted: None,
            folder: None,
        };
        let kinds = [
            Undoable::Move {
                from: "/a/x".into(),
                to: "/b/x".into(),
                listed: false,
                id: None,
                left: None,
                link: None,
            },
            Undoable::Rename { from: "/a/y".into(), to: "/a/z".into(), id: None },
            Undoable::trashed(trashed.clone()),
            Undoable::Landed(
                "/a/e".into(),
                Some(Landed { id: (1, 2), contents: 3 }),
                Label::Extract,
            ),
            Undoable::InZip {
                zip: "/a/z.zip".into(),
                rewrote: Rewrote { read: file(2), left: file(6) },
                wrote: ZipUndo::Added {
                    added: crate::zipwrite::Entries {
                        roots: vec!["n".into()],
                        count: 1,
                        digest: 2,
                    },
                    made: true,
                },
            },
            Undoable::InZip {
                zip: "/a/z.zip".into(),
                rewrote: Rewrote { read: file(2), left: file(6) },
                wrote: ZipUndo::Added {
                    added: crate::zipwrite::Entries {
                        roots: vec!["c".into()],
                        count: 1,
                        digest: 2,
                    },
                    made: false,
                },
            },
            Undoable::InZip {
                zip: "/a/z.zip".into(),
                rewrote: Rewrote { read: file(2), left: file(6) },
                wrote: ZipUndo::Deleted(crate::zipwrite::Kept {
                    entries: crate::zipwrite::Entries {
                        roots: vec!["c".into()],
                        count: 1,
                        digest: 2,
                    },
                    copy: a.kept_dir().unwrap().join(".deleted.0123456789abcdef.zip"),
                    zip: file(6),
                }),
            },
            Undoable::InZip {
                zip: "/a/z.zip".into(),
                rewrote: Rewrote { read: file(2), left: file(6) },
                wrote: ZipUndo::Renamed {
                    from: "c".into(),
                    now: crate::zipwrite::Entries { roots: vec!["d".into()], count: 1, digest: 2 },
                },
            },
            Undoable::Turned {
                path: "/a/p.jpg".into(),
                cw: true,
                dev: 8,
                left: 4,
                dates: Dates { was: (1, 2), left: (3, 4) },
            },
            Undoable::FromBin(trashed.clone(), 0o700),
            Undoable::Landed("/a/c".into(), None, Label::Copy),
            Undoable::New("/a/n".into(), None),
        ];
        assert_eq!(b.label(), None);
        for u in kinds {
            let label = u.label();
            a.push(u);
            assert_eq!(b.label(), label, "the head names {label:?}");
        }
        assert_eq!(undone(&a).unwrap(), Path::new("/a/n"));
        assert_eq!(b.label(), Some(crate::undo::Label::Copy), "an undo rewrites the head");
        std::fs::write(t.path().join("reprise-undo"), b"reprise-undo 4\0Undo New\0").unwrap();
        assert_eq!(b.label(), None, "an older history's head is not read");
    }

    #[test]
    fn an_undo_from_before_the_history_started_over_reaches_nothing_in_it() {
        let (t, a, b) = two_windows();
        a.push(Undoable::Landed("/old".into(), None, Label::Copy));
        let (undo, running) = a.take().unwrap();
        let asked =
            a.put_back(undo, running, 0, None, Reversed::default()).expect("a cancel keeps it");
        for n in 0..=CAP {
            a.push(Undoable::Landed(format!("/c{n}").into(), None, Label::Copy));
        }
        let (under_way, running) = a.take().unwrap();

        std::fs::write(t.path().join("reprise-undo"), b"garbage").unwrap();
        b.push(Undoable::Landed("/new".into(), None, Label::Copy));
        assert_eq!(a.put_back(under_way, running, 0, None, Reversed::default()), None);
        assert!(b.take_entry(asked).unwrap().is_none(), "the old id names no new entry");
        assert_eq!(b.label(), Some(crate::undo::Label::Copy));
    }

    fn locked(t: &tempfile::TempDir) -> Locked {
        hold(&t.path().join("reprise-undo.lock"), None).unwrap()
    }

    fn let_go_after(lock: Locked, after: Duration) -> std::thread::JoinHandle<()> {
        std::thread::spawn(move || {
            std::thread::sleep(after);
            drop(lock);
        })
    }

    #[test]
    fn a_take_the_lock_keeps_out_does_nothing_and_an_edit_waits_for_it() {
        let (t, a, b) = two_windows();
        a.push(copied("/x"));
        let lock = locked(&t);
        assert!(a.take().is_none());
        let free = let_go_after(lock, Duration::from_millis(500));
        b.clear_then_push(vec![copied("/new")]);
        free.join().unwrap();
        assert_eq!(undone(&a).unwrap(), Path::new("/new"));
        assert!(a.take().is_none(), "nothing from before the clear");
    }

    #[test]
    fn a_put_back_waits_longer_for_the_lock_than_an_edit() {
        let (t, a, b) = two_windows();
        a.push(copied("/x"));
        let (undo, running) = a.take().unwrap();
        let lock = locked(&t);
        let free = std::thread::spawn(move || {
            std::thread::sleep(EDIT_PATIENCE + Duration::from_millis(500));
            let held = b.held_by_job();
            drop(lock);
            (b, held)
        });
        assert!(a.put_back(undo, running, 0, None, Reversed::default()).is_some());
        let (b, held) = free.join().unwrap();
        assert_eq!(held, Some(Hold::Undo), "no other Undo or clearing gets in meanwhile");
        assert_eq!(path_of(&b.take().unwrap().0), Path::new("/x"));
    }

    #[test]
    fn an_undo_that_cannot_open_its_hold_does_nothing() {
        let (t, a, _) = two_windows();
        a.push(Undoable::Landed("/x".into(), None, Label::Copy));
        std::fs::create_dir(t.path().join("reprise-undo.run")).unwrap();
        assert!(a.take().is_none());
        assert_eq!(a.label(), Some(crate::undo::Label::Copy));
    }

    #[test]
    fn an_unreadable_history_starts_over() {
        let (t, a, _) = two_windows();
        std::fs::write(t.path().join("reprise-undo"), b"reprise-undo 5\0-\0-\0x\0").unwrap();
        assert_eq!(a.label(), None);
        a.push(Undoable::Landed("/x".into(), None, Label::Copy));
        assert_eq!(a.label(), Some(crate::undo::Label::Copy));
    }

    #[test]
    fn a_redo_one_window_leaves_is_another_windows_to_take() {
        let (t, a, b) = two_windows();
        let (from, to) = (t.path().join("old"), t.path().join("new"));
        std::fs::write(&to, "x").unwrap();
        a.push(Undoable::Rename {
            from: from.clone(),
            to: to.clone(),
            id: super::super::item_id(&to),
        });
        let (undo, running) = a.take().unwrap();
        let (done, error, reversed) = undo.reverse(None, false);
        a.put_back(undo, running, done, error.as_ref(), reversed);
        assert!(from.exists());

        let (head, redo) = b.heads();
        let (id, label) = redo.expect("b reads the Redo list's head");
        assert_eq!((head, label), (None, crate::undo::Label::Rename));
        let (redo, running) = b.take_redo(id).unwrap().expect("the Redo entry");
        assert!(redo.redoing());
        assert!(a.take_redo(id).unwrap().is_none(), "taken once");
        let (done, error, reversed) = redo.reverse(None, false);
        b.put_back(redo, running, done, error.as_ref(), reversed);
        assert!(to.exists());
        assert_eq!(a.heads().1, None);
        assert_eq!(a.label(), Some(crate::undo::Label::Rename), "the redone rename undoes again");
    }

    #[test]
    fn the_head_names_the_top_entrys_id_beside_its_label() {
        let (_t, a, b) = two_windows();
        assert_eq!(b.head(), None);
        a.push(Undoable::Landed("/x".into(), None, Label::Copy));
        a.push(Undoable::New("/y".into(), None));
        let top = a.top(|id, _| id);
        assert_eq!(b.head(), top.map(|id| (id, crate::undo::Label::New)));
        let (undo, running) =
            b.take_entry(top.unwrap()).unwrap().expect("the head's id takes its entry");
        assert_eq!(path_of(&undo), Path::new("/y"));
        b.put_back(undo, running, 1, None, Reversed::default());
        assert_eq!(b.head(), a.top(|id, _| (id, crate::undo::Label::Copy)));
    }

    fn copied(p: &str) -> Undoable {
        Undoable::Landed(p.into(), None, Label::Copy)
    }

    fn paths(s: &UndoStack) -> Vec<PathBuf> {
        (s.entries.iter())
            .map(|(_, u)| match u {
                Undoable::Landed(p, ..) => p.clone(),
                u => panic!("a copy: {u:?}"),
            })
            .collect()
    }

    #[test]
    fn a_history_past_its_size_keeps_its_newest_entries_and_nothing_below_one_too_big() {
        let mut stack = UndoStack::default();
        stack.push(copied("/old"));
        stack.push(copied("/mid"));
        stack.push(Undoable::Batch(
            About::default(),
            (0..100).map(|n| copied(&format!("/big/{n}"))).collect(),
        ));
        stack.push(copied("/new"));
        let one = line(stack.entries[0].0, None, &stack.entries[0].1).len() as u64;
        let max = 2 * HEAD + 2 * one + one / 2;

        let data = encode(&mut stack, max);
        assert!(data.len() as u64 <= max, "{} bytes", data.len());
        let read = decode(&data, None).expect("readable");
        assert_eq!(paths(&read), ["/new"].map(PathBuf::from));
        assert_eq!(paths(&stack), paths(&read));
        assert_eq!(head_of(&data).0, Some((stack.entries[0].0, crate::undo::Label::Copy)));
    }

    #[test]
    fn held_while_an_undo_runs_in_any_window() {
        let (_t, a, b) = two_windows();
        a.push(copied("/x"));
        assert_eq!(b.held(), None);
        let (undo, running) = a.take().unwrap();
        assert_eq!((a.held(), b.held()), (Some(Hold::Undo), Some(Hold::Undo)));
        a.put_back(undo, running, 1, None, Reversed::default());
        assert_eq!(b.held(), None);
    }

    #[test]
    fn no_undo_or_redo_is_taken_until_the_last_rotate_ends() {
        let (_t, a, b) = two_windows();
        a.push(copied("/x"));
        let turning = [&a, &b].map(|w| w.hold_for_rotate().expect("held"));
        assert_eq!((a.held(), b.held()), (Some(Hold::Rotate), Some(Hold::Rotate)));
        assert!(b.take().is_none(), "the entry below stays");
        let [first, last] = turning;
        drop(first);
        assert!(b.take().is_none(), "the other Rotate still runs");
        drop(last);
        assert_eq!(b.held(), None);
        assert!(b.take().is_some());
    }

    /// A forked child that shares the test's open files, killed and reaped on drop, also after a
    /// panic.
    struct Paused(libc::pid_t);

    impl Paused {
        fn fork() -> Paused {
            // SAFETY: the child calls only pause.
            let child = unsafe { libc::fork() };
            assert!(child >= 0, "fork");
            if child == 0 {
                loop {
                    // SAFETY: pause is async-signal-safe; the child waits in it till it is killed.
                    unsafe { libc::pause() };
                }
            }
            Paused(child)
        }
    }

    impl Drop for Paused {
        fn drop(&mut self) {
            // SAFETY: `self.0` is this test's own child, not yet reaped.
            unsafe {
                libc::kill(self.0, libc::SIGKILL);
                libc::waitpid(self.0, std::ptr::null_mut(), 0);
            }
        }
    }

    /// At its limit with `older`, the oldest, which nothing needs.
    struct FullBin {
        dir: PathBuf,
        bins: Bins,
        limit: u64,
    }

    impl FullBin {
        fn new(dir: &Path) -> FullBin {
            let mut bins = Bins::new(dir.join("Trash"), Vec::new());
            bins.policy.global.max_percent = 1;
            let limit = (bins.policy.global).cap(crate::bincap::drive_size(&bins.home));
            let full = FullBin { dir: dir.into(), bins, limit };
            let info = full.trash("older").info;
            let text = std::fs::read_to_string(&info).unwrap();
            let (head, _) = text.split_once("DeletionDate=").unwrap();
            let dated = format!("{head}DeletionDate=2001-01-01T00:00:00\n");
            std::fs::write(&info, dated).unwrap();
            full
        }

        fn file(&self, name: &str) -> PathBuf {
            let path = self.dir.join(name);
            let file = File::create(&path).unwrap();
            file.set_len(self.limit).unwrap();
            path
        }

        fn trash(&self, name: &str) -> Trashed {
            self.bins.trash_only(&self.file(name), None).unwrap()
        }

        /// Ends a put that sent `files` there.
        fn end_put(&self, undos: &SharedUndo, files: &Path) {
            let mut put = undos.hold_bins();
            put.add([files.to_path_buf()]);
            undos.make_room(&self.bins, put);
        }

        fn names(&self) -> Vec<String> {
            let files = std::fs::read_dir(self.dir.join("Trash/files")).unwrap();
            let mut all: Vec<_> =
                files.map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
            all.sort();
            all
        }
    }

    #[test]
    fn of_a_put_and_an_undo_at_once_the_last_makes_room_in_the_bin() {
        // Until each has ended the history does not name what it sent to the bin.
        for put_ends_first in [true, false] {
            let (t, a, b) = two_windows();
            let bin = FullBin::new(t.path());
            let copy = bin.file("copy");
            a.push(Undoable::Landed(copy.clone(), crate::undo::landed(&copy), Label::Copy));
            let mut put = b.hold_bins();
            let (undo, running) = a.take().unwrap();
            let (done, error, reversed) = undo.reverse(Some(&bin.bins), false);
            assert!(error.is_none(), "{error:?}");
            let undone = reversed.filled();
            let replaced = bin.trash("replaced");
            put.add([replaced.files.clone()]);
            let end_put = || {
                b.push(Undoable::trashed(replaced));
                b.make_room(&bin.bins, put);
            };
            let end_undo = || {
                a.put_back(undo, running, done, None, reversed);
                a.make_room(&bin.bins, undone);
            };
            let all = ["copy", "older", "replaced"];
            if put_ends_first {
                end_put();
                assert_eq!(bin.names(), all, "the undo still runs");
                end_undo();
                assert_eq!(bin.names(), ["copy", "replaced"]);
            } else {
                end_undo();
                assert_eq!(bin.names(), all, "the put still runs");
                end_put();
                // The put is a new action, so no Redo needs the copy.
                assert_eq!(bin.names(), ["replaced"]);
            }
        }
    }

    #[test]
    fn a_delete_takes_nothing_from_the_bin_that_a_running_undo_is_to_put_back() {
        // The Delete waits for nobody: the bin is over its limit until the undo ends.
        let (t, a, b) = two_windows();
        let mut bin = FullBin::new(t.path());
        bin.bins.history = b.clone();
        let old = crate::trash::trashed(&t.path().join("Trash/files/older")).unwrap();
        a.push(Undoable::trashed(old));
        let (undo, running) = a.take().unwrap();
        let deleted = bin.bins.trash(&bin.file("deleted"), None).unwrap();
        assert_eq!(bin.names(), ["deleted", "older"]);
        bin.bins.trash(&bin.file("next"), None).unwrap();
        let (done, error, reversed) = undo.reverse(Some(&bin.bins), false);
        assert!(error.is_none(), "{error:?}");
        assert!(t.path().join("older").exists());
        b.push(Undoable::trashed(deleted));
        let undone = reversed.filled();
        a.put_back(undo, running, done, None, reversed);
        assert_eq!(bin.names(), ["deleted", "next"]);
        a.make_room(&bin.bins, undone);
        assert_eq!(bin.names(), ["deleted", "next"], "the history needs the oldest");
        bin.bins.trash(&bin.file("last"), None).unwrap();
        assert_eq!(bin.names(), ["last"], "a Delete that runs alone makes its room");
        assert_eq!(b.label(), None, "and what it took leaves the history");
    }

    #[test]
    fn a_put_that_ends_beside_a_delete_takes_nothing_that_the_delete_sent_to_the_bin() {
        // The Delete's entry comes into the history only at its end, after the put has ended.
        let (t, a, b) = two_windows();
        let bin = FullBin::new(t.path());
        let mut delete = b.hold_bins();
        let deleted = bin.trash("deleted");
        delete.deleted(&deleted.files);
        let replaced = bin.trash("replaced");
        a.push(Undoable::trashed(replaced.clone()));
        bin.end_put(&a, &replaced.files);
        assert_eq!(bin.names(), ["deleted", "older", "replaced"]);
        b.push(Undoable::trashed(deleted));
        // As if killed: its hold goes and nothing else happens.
        drop(delete);
        bin.end_put(&a, &replaced.files);
        assert_eq!(bin.names(), ["deleted", "replaced"]);
    }

    #[test]
    fn a_delete_beside_a_put_of_another_process_leaves_the_room_to_the_last_job() {
        let (t, a, _) = two_windows();
        let mut bin = FullBin::new(t.path());
        bin.bins.history = a.clone();
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        let other = options.open(t.path().join("reprise-undo.putting")).unwrap();
        other.lock_shared().unwrap();
        let child = Paused::fork();
        // The child's copy of the open file keeps the lock.
        drop(other);
        let deleted = bin.bins.trash(&bin.file("deleted"), None).unwrap();
        assert_eq!(bin.names(), ["deleted", "older"], "the child still runs");
        drop(child);
        // A child that another test forked meanwhile may hold the lock a little longer.
        reprisebus::testbus::until("the next job makes the room", || {
            bin.end_put(&a, &deleted.files);
            bin.names() == ["deleted"]
        });
    }

    #[test]
    fn a_put_whose_process_is_gone_no_longer_keeps_the_bins_from_making_room() {
        let (t, a, _) = two_windows();
        let bin = FullBin::new(t.path());
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        let other = options.open(t.path().join("reprise-undo.putting")).unwrap();
        other.lock_shared().unwrap();
        let child = Paused::fork();
        // The child's copy of the open file keeps the lock.
        drop(other);
        let replaced = bin.trash("replaced");
        a.push(Undoable::trashed(replaced.clone()));
        bin.end_put(&a, &replaced.files);
        assert_eq!(bin.names(), ["older", "replaced"], "the child still runs");
        drop(child);
        // A child that another test forked meanwhile may hold the lock a little longer.
        reprisebus::testbus::until("the next job makes the room", || {
            bin.end_put(&a, &replaced.files);
            bin.names() == ["replaced"]
        });
    }

    #[test]
    fn a_bin_whose_drive_tells_no_size_keeps_everything() {
        let (t, a, _) = two_windows();
        let bin = FullBin::new(t.path());
        let replaced = bin.trash("replaced");
        crate::bincap::SIZE_UNREAD.set(true);
        bin.end_put(&a, &replaced.files);
        crate::bincap::SIZE_UNREAD.set(false);
        assert_eq!(bin.names(), ["older", "replaced"]);
    }

    #[test]
    fn a_hold_let_go_while_a_forked_child_waits_before_its_exec_is_free_at_once() {
        let (_t, a, b) = two_windows();
        a.push(copied("/x"));
        let (undo, running) = a.take().unwrap();
        let child = Paused::fork();
        a.put_back(undo, running, 1, None, Reversed::default());
        let held = b.held();
        drop(child);
        assert_eq!(held, None);
    }

    #[test]
    fn a_take_waits_out_a_brief_hold_on_the_run_file() {
        let (t, mut a, _) = two_windows();
        a.take_patience = Duration::from_secs(30);
        a.push(copied("/x"));
        let run = hold(&t.path().join("reprise-undo.run"), None).unwrap();
        let release = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(5));
            drop(run);
        });
        assert!(a.take().is_some(), "a held() probe does not turn an Undo away");
        release.join().unwrap();
    }

    #[test]
    fn a_take_facing_a_held_run_file_gives_up_after_its_patience() {
        let (t, a, _) = two_windows();
        assert_eq!(a.take_patience, TAKE_PATIENCE);
        a.push(copied("/x"));
        let _run = hold(&t.path().join("reprise-undo.run"), None).unwrap();
        let start = Instant::now();
        assert!(a.take().is_none());
        let waited = start.elapsed();
        assert!(
            (TAKE_PATIENCE..Duration::from_secs(5)).contains(&waited),
            "the take waits {TAKE_PATIENCE:?} and returns, not {waited:?}"
        );
    }

    /// The `n`th file of a chain of rewrites of a zip.
    fn file(n: u64) -> ZipFile {
        ZipFile { dev: 1, ino: n, len: 7, mtime: (1_700_000_000, 5) }
    }

    /// The Delete of `a.txt` in `zip`, the `n`th of a chain of rewrites, with its copy.
    fn deleted_in(undo: &SharedUndo, zip: &Path, n: u8) -> (Undoable, PathBuf) {
        let dir = undo.kept_dir().unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        let copy = dir.join(format!(".deleted.{n:016x}.zip"));
        std::fs::write(&copy, "copy").unwrap();
        let kept = crate::zipwrite::Kept {
            entries: Entries { roots: vec!["a.txt".into()], count: 1, digest: 1 },
            copy: copy.clone(),
            zip: file(u64::from(n) + 1),
        };
        let u = Undoable::InZip {
            zip: zip.to_path_buf(),
            rewrote: Rewrote { read: file(u64::from(n)), left: kept.zip },
            wrote: ZipUndo::Deleted(kept),
        };
        (u, copy)
    }

    #[test]
    fn a_push_owning_a_copy_the_history_already_names_adds_no_second_entry() {
        let (t, a, b) = two_windows();
        let (u, copy) = deleted_in(&a, &t.path().join("a.zip"), 1);
        assert!(a.push_owned(u.clone(), || {}));
        assert!(a.push_owned(u, || {}), "as a retry after a save that landed");
        let named = b.read(|s| s.entries.len());
        assert_eq!(named, 1);
        assert!(copy.exists());
    }

    #[test]
    fn an_erase_keeps_a_delete_and_its_copy_until_it_reaches_the_entry() {
        let (t, a, b) = two_windows();
        let (u, copy) = deleted_in(&a, &t.path().join("Proj/docs.zip"), 1);
        a.push(u);
        a.push(Undoable::Rename {
            from: t.path().join("Proj"),
            to: t.path().join("Proj2"),
            id: None,
        });
        b.forget_erased(&[t.path().join("Proj2/build.log")]);
        assert_eq!(a.label(), Some(crate::undo::Label::Rename));
        assert!(copy.exists(), "an erase that reaches no entry keeps the copy");
        b.forget_erased(&[t.path().join("Proj2/docs.zip")]);
        assert!(!copy.exists());
        assert_eq!(a.label(), Some(crate::undo::Label::Rename), "the newer rename stays");
    }

    #[test]
    fn a_copy_goes_when_a_clear_or_the_cap_drops_its_entry_and_with_nothing_else() {
        let (t, a, b) = two_windows();
        let zip = t.path().join("a.zip");
        let (u, first) = deleted_in(&a, &zip, 1);
        a.push(u);
        b.push(copied("/x"));
        b.forget_gone(&[t.path().join("Trash/files/x")]);
        assert!(first.exists(), "an edit that keeps the entry keeps the copy");
        b.clear();
        assert!(!first.exists());

        let (u, oldest) = deleted_in(&a, &zip, 2);
        a.push(u);
        for n in 0..CAP - 1 {
            b.push(copied(&format!("/{n}")));
        }
        assert!(oldest.exists());
        b.push(copied("/last"));
        assert!(!oldest.exists(), "the cap removes the copy with its entry");
    }

    #[test]
    fn an_undo_of_a_delete_that_may_land_later_keeps_its_entry_and_copy_and_says_where() {
        let (t, a, b) = two_windows();
        let (u, copy) = deleted_in(&a, &t.path().join("a.zip"), 1);
        a.push(u);
        let (undo, running) = a.take().unwrap();
        assert!(copy.exists(), "a take hands the copy to the undo");
        let kept = super::super::CopyKept::new("'a.txt' cannot go back.", &copy);
        let error = io::Error::other(kept);
        let said = format!(
            "'a.txt' cannot go back. You can try Undo again; what was deleted stays in {} while \
             Undo can reach it, until you log off at the latest.",
            copy.display()
        );
        assert_eq!(error.to_string(), said);
        assert!(a.put_back(undo, running, 0, Some(&error), Reversed::default()).is_some());
        assert_eq!(b.label(), Some(crate::undo::Label::Delete));
        assert!(copy.exists());

        let (undo, running) = a.take().unwrap();
        b.clear();
        assert!(copy.exists(), "the running undo is about to read it");
        assert_eq!(a.put_back(undo, running, 0, Some(&error), Reversed::default()), None);
        assert!(!copy.exists(), "an entry a clear left no room for takes its copy with it");

        let (u, copy) = deleted_in(&a, &t.path().join("a.zip"), 2);
        a.push(u);
        let (undo, running) = a.take().unwrap();
        // The history cannot be written, as in a full runtime folder.
        std::fs::create_dir(t.path().join("reprise-undo.new")).unwrap();
        assert_eq!(a.put_back(undo, running, 0, Some(&error), Reversed::default()), None);
        assert_eq!(b.label(), Some(crate::undo::Label::Delete));
        assert!(copy.exists());
    }

    #[test]
    fn a_timed_out_zip_undo_keeps_its_copy() {
        let not_responding = || io::Error::new(io::ErrorKind::TimedOut, "not responding");
        let other = || io::Error::other("the zip cannot be read");
        for (error, why) in [
            (not_responding(), "a give-up is not the step's own answer"),
            (other(), "no error but the step's own lets a copy go"),
        ] {
            let (t, a, b) = two_windows();
            let (u, copy) = deleted_in(&a, &t.path().join("a.zip"), 1);
            a.push(u);
            for _ in 0..3 {
                let (undo, running) = a.take().unwrap();
                let left = a.put_back(undo, running, 0, Some(&error), Reversed::default());
                assert!(left.is_some(), "{why}: the entry goes back");
            }
            assert_eq!(b.label(), Some(crate::undo::Label::Delete), "{why}");
            assert!(copy.is_file(), "{why}: the copy stays with its entry");
        }

        let (t, a, b) = two_windows();
        let (u, copy) = deleted_in(&a, &t.path().join("a.zip"), 1);
        a.push(u);
        std::fs::remove_file(&copy).unwrap();
        for (window, stays) in [(&a, true), (&b, false)] {
            let (undo, running) = window.take().unwrap();
            let left = window.put_back(undo, running, 0, Some(&other()), Reversed::default());
            assert_eq!(left.is_some(), stays, "a Delete whose copy is gone goes at the second try");
        }
        assert_eq!(b.label(), None);
    }

    #[test]
    fn a_step_that_went_back_late_leaves_its_entry_wherever_that_is() {
        let rename =
            |from: &str, to: &str| Undoable::Rename { from: from.into(), to: to.into(), id: None };
        let timed_out = io::Error::new(io::ErrorKind::TimedOut, "not responding");
        // Whether a later action came, whether a later try took the step, and what is left.
        for (newer, tried) in [(false, false), (true, false), (false, true)] {
            let (_t, a, b) = two_windows();
            a.push_all(vec![rename("/a", "/A"), rename("/b", "/B")]);
            let (undo, running) = a.take().unwrap();
            let (id, step) = (undo.entry(), undo.steps()[0].clone());
            a.put_back(undo, running, 0, Some(&timed_out), Reversed::default());
            if newer {
                b.push(rename("/c", "/C"));
            }
            if tried {
                let (undo, running) = b.take().unwrap();
                b.put_back(undo, running, 1, None, Reversed::default());
            }
            let inverses = vec![rename("/B", "/b")];
            let reversed = Reversed { inverses, ..Default::default() };
            a.went_back_late(id, &step, reversed);

            let what = format!("newer {newer}, tried {tried}");
            assert_eq!(a.heads().1.is_some(), !newer && !tried, "{what}: the Redo");
            if newer {
                assert_eq!(undone(&b).unwrap(), Path::new("/C"), "{what}");
            }
            assert_eq!(undone(&b).unwrap(), Path::new("/A"), "{what}");
            assert!(b.take().is_none(), "{what}");
        }
    }

    #[test]
    fn a_new_session_removes_every_copy_of_its_own_history_but_one_held() {
        let (t, a, _) = two_windows();
        let zip = t.path().join("a.zip");
        let (u, named) = deleted_in(&a, &zip, 1);
        a.push(u);
        let (_, held) = deleted_in(&a, &zip, 2);
        let other = a.kept_dir().unwrap().join("notes.zip");
        std::fs::write(&other, "").unwrap();
        let elsewhere = SharedUndo::at(t.path().join("other-undo"));
        let (_, theirs) = deleted_in(&elsewhere, &zip, 3);
        let _lock = Locked::try_new(File::open(&held).unwrap(), libc::LOCK_SH).unwrap();
        a.forget();
        assert!(!named.exists());
        assert!(held.exists());
        assert!(other.exists() && theirs.exists());
    }

    #[test]
    fn on_a_home_without_locks_only_a_copy_from_before_this_boot_goes() {
        const DAY: Duration = Duration::from_secs(24 * 3600);
        for (refused, days, stays) in [
            (Some(libc::ENOLCK), 0, true),
            (Some(libc::ENOLCK), 9, true),
            (Some(libc::ENOLCK), 12, false),
            (Some(libc::EIO), 12, true),
            // NFS with a lock manager.
            (None, 0, false),
        ] {
            let (t, a, _) = two_windows();
            let (_, copy) = deleted_in(&a, &t.path().join("a.zip"), 1);
            let made = std::time::SystemTime::now() - DAY * days;
            File::open(&copy).unwrap().set_modified(made).unwrap();
            let _refused = crate::flock::tests::refuse(copy.parent().unwrap(), refused);
            remove_idle_copies(copy.parent().unwrap(), Some(DAY * 10));
            assert_eq!(copy.exists(), stays, "{refused:?}, {days} days old");
        }
    }

    #[test]
    fn a_history_reads_a_copy_only_by_its_name_in_its_own_folder() {
        let (t, a, b) = two_windows();
        let (u, copy) = deleted_in(&a, &t.path().join("a.zip"), 1);
        a.push(u);
        let kept = |s: &SharedUndo| {
            s.top(|_, u| match u {
                Undoable::InZip { wrote: ZipUndo::Deleted(k), .. } => k.copy.clone(),
                u => panic!("a Delete in a zip: {u:?}"),
            })
        };
        assert_eq!(kept(&b), Some(copy.clone()));
        let file = t.path().join("reprise-undo");
        let data = std::fs::read(&file).unwrap();
        let name = copy.file_name().unwrap().as_bytes();
        let at = (data.windows(name.len())).position(|w| w == name).unwrap();
        let mut forged = data[..at].to_vec();
        forged.extend_from_slice(b"../../etc/passwd");
        forged.extend_from_slice(&data[at + name.len()..]);
        std::fs::write(&file, forged).unwrap();
        assert_eq!(kept(&b), None);
    }

    #[test]
    fn writes_recorded_in_a_zip_move_on_only_the_deletes_there_expecting_the_file_they_read() {
        let (t, a, b) = two_windows();
        let (zip, other) = (t.path().join("a.zip"), t.path().join("b.zip"));
        let zip_of = |s: &SharedUndo| {
            s.read(|s| {
                (s.entries.iter())
                    .filter_map(|(_, u)| match u {
                        Undoable::InZip { wrote: ZipUndo::Deleted(k), .. } => Some(k.zip),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            })
        };
        let renamed = |zip: &Path, read: ZipFile, left: ZipFile| Undoable::InZip {
            zip: zip.to_path_buf(),
            rewrote: Rewrote { read, left },
            wrote: ZipUndo::Renamed {
                from: "x".into(),
                now: Entries { roots: vec!["y".into()], count: 1, digest: 1 },
            },
        };
        a.push(deleted_in(&a, &zip, 1).0);
        assert_eq!(zip_of(&b), [file(2)]);
        a.push(renamed(&other, file(2), file(9)));
        assert_eq!(zip_of(&b), [file(2)], "a write elsewhere moves nothing on");
        a.push(renamed(&zip, file(7), file(9)));
        assert_eq!(
            zip_of(&b),
            [file(2)],
            "a write of another file at the zip's path moves nothing on"
        );
        a.push(deleted_in(&a, &zip, 2).0);
        assert_eq!(zip_of(&b), [file(3), file(3)], "a write of its file moves it on");
        a.push(renamed(&zip, file(4), file(5)));
        a.push(renamed(&zip, file(3), file(4)));
        assert_eq!(
            zip_of(&b),
            [file(5), file(5)],
            "two writes pushed out of their order carry them along"
        );
    }
}
