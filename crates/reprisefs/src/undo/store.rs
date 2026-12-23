//! The session's one undo history: every Explorer window, the desktop and Explorer's file jobs
//! push to it and undo from it, so Undo anywhere reverses the most recent file operation done
//! anywhere. The runtime directory can outlive a session, so the compositor removes the history
//! when a new session starts ([`SharedUndo::forget`]).
//!
//! It is the file `$XDG_RUNTIME_DIR/reprise-undo`, holding the newest [`super::CAP`] entries that
//! fit in [`MAX_SIZE`], then the Redo list's, and rewritten whole through a rename under an
//! exclusive lock on `reprise-undo.lock`; readers take no lock and reparse only when the file
//! changed. The Undo and Redo rows' labels and the ids of the entries they name sit at its head
//! ([`SharedUndo::heads`]), so a host's loop shows the rows without reading the rest, and a row
//! takes that entry alone. An undo or redo holds `reprise-undo.run` until what it leaves is back
//! ([`Running`]), so another window's Undo or Redo does nothing meanwhile ([`SharedUndo::held`])
//! instead of reversing the entry below a half-reversed one. A Rotate, whose entry lands at its end,
//! shares `reprise-undo.turning` till then ([`SharedUndo::hold_for_rotate`]), so no Undo reverses the
//! entry below it. Without a runtime directory the history is the process's own.
//!
//! Every job that sends files to the Recycle Bins or brings some back (a put that replaces, a
//! Delete, a Restore, an undo) shares `reprise-undo.putting` until its steps are in the history
//! ([`SharedUndo::hold_bins`]), for the history does not name what it sent there and still needs.
//! One clearing at a time, over all processes, cuts a bin back to its limit
//! ([`crate::bincap::Clearing`]). It takes items out of the bin whole, looked up while no job
//! shares the file, and erases them after that ([`SharedUndo::make_room`]). The file lists the bins
//! that wait for that ([`waiting_line`]), from their first item on, so that a killed job's is there
//! too; the last job to end cuts its own back, and in Explorer all of them. A bin that is listed
//! again while it is cleared got newer items: the clearing takes no more and starts over. Who finds
//! a bin being cleared leaves it listed, and that clearing reads the list again once it let go. The
//! locks are taken in the order the bin's, `.run`, `.putting`, `.lock`; the bin's is never waited
//! for, and nobody waits for a job.
//!
//! An edit acts only on the history as it reread it under the lock, and counts only once written
//! back. One the lock keeps out past [`PATIENCE`], or that cannot read or write the file, changes
//! nothing, and then:
//! - a take returns nothing: that Undo does nothing, as does one that cannot open `.run`;
//! - a push, `forget_gone` or `retain_non_trash` is dropped: every step checks its item before it
//!   acts, so Undo reaching past a lost entry still never reverses the wrong item. A Delete's
//!   push, which owns its copy, is first retried for up to [`RETRY_FOR`] on its job's thread;
//! - a put-back, a clear or a `forget_erased` is retried on a thread of its own for up to
//!   [`RETRY_FOR`], holding `.run` so that no Undo reaches past it meanwhile: a put-back keeps its
//!   undo's hold, a clear or `forget_erased` shares `.clearing` at once ([`Hold::Clear`]), which
//!   turns every take away while any clear waits, and takes `.run` once a running undo or an
//!   earlier clear ends, however long it runs.
//!   A process about to quit waits for it ([`SharedUndo::settle`]).
//!
//! The copies Deletes in zips keep for Undo live in the history's own folder
//! ([`SharedUndo::kept_dir`]), and the history stores each by its name there. An entry owns its
//! copy: an edit that drops the entry (a clear, the cap, a put-back that does not land) removes
//! the copy under the lock, a take hands it to the undo that took it, and a new session's
//! [`SharedUndo::forget`] removes every copy no undo holds.
//!
//! A history holding an entry of a kind the reader does not know is unreadable as a whole, so an
//! older process left running beside a newer one starts over rather than reaching past it.

use std::collections::{BTreeMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::{
    Dates, EntryId, FileId, Label, Landed, MergeStep, MergedFrom, Redo, Replaced, Reversed,
    Rewrote, Undo, UndoStack, Undoable, ZipFile,
};
use crate::bincap::{Clearing, Room};
use crate::flock::Locked;
use crate::rights::Stand;
use crate::trash::{Bins, Trashed};
use crate::zipwrite::{Entries, ZipUndo};
use reprisekit::tr;

/// How long an edit waits for another process's, which only rewrites a small file.
const PATIENCE: Duration = Duration::from_millis(200);

/// How long a put-back or a clear the lock kept out keeps trying.
const RETRY_FOR: Duration = Duration::from_secs(30);

/// How long a take waits for `.run`: long enough to outlast another process's `held` probe.
const TAKE_PATIENCE: Duration = Duration::from_millis(20);

/// How long one look of a clearing takes items out of a bin, `.putting` held alone: well under what
/// an Undo waits for it ([`PATIENCE`]). A test's ends with its items, however slow the machine.
const LOOK: Duration = Duration::from_millis(if cfg!(test) { 30_000 } else { 50 });

/// How long a job waits for `.putting`, held alone only while a history is read.
const PUT_PATIENCE: Duration = Duration::from_secs(5);

const MAGIC: &[u8] = b"reprise-undo 10";

/// How the history's head and its Redo list write `label`. Only [`MAGIC`] changing may change
/// these, since an older or newer process reads the same file.
fn label_field(label: Label) -> &'static [u8] {
    match label {
        Label::Move => b"Undo Move",
        Label::Rename => b"Undo Rename",
        Label::Delete => b"Undo Delete",
        Label::Copy => b"Undo Copy",
        Label::Extract => b"Undo Extract",
        Label::New => b"Undo New",
        Label::Restore => b"Undo Restore",
        Label::Rotate => b"Undo Rotate",
        Label::Rights => b"Undo Rights",
        Label::Shortcut => b"Undo Shortcut",
        Label::Sort => b"Undo Sort",
    }
}

/// The label [`label_field`] wrote as `field`.
fn label_of(field: &[u8]) -> Option<Label> {
    Label::ALL.into_iter().find(|l| label_field(*l) == field)
}

/// Past [`MAGIC`], twice the longest [`label_field`] and the longest [`EntryId`]: the history's and
/// the Redo list's.
const HEAD: u64 = 256;

/// A batch holds single steps; one level more is room to spare, and anything deeper is not a
/// history Reprise wrote.
const MAX_NESTING: usize = 2;

/// Far past what [`super::CAP`] entries of real batches take. A bigger file is unreadable, so
/// [`encode`] drops the oldest entries to stay within it.
const MAX_SIZE: u64 = 64 << 20;

/// What the steps of an action may take of it, so that its entry and what is around it still fit.
pub(crate) const LARGEST_ENTRY: u64 = MAX_SIZE - (1 << 20);

/// What `it` takes in the history.
pub(crate) fn moded_bytes(it: &crate::rights::Moded) -> u64 {
    let mut out = Out(Vec::new(), None);
    out.moded(it);
    out.0.len() as u64
}

/// The history and the file it lives in, read again whenever another process rewrote it. A clone
/// is another handle on the same history whose edits wait on nothing the original holds, so a
/// host hands one to a thread to edit off its loop.
pub struct SharedUndo {
    file: Option<PathBuf>,
    /// The folder of its entries' copies ([`SharedUndo::kept_dir`]).
    kept: Option<PathBuf>,
    seen: Arc<Mutex<Seen>>,
    /// The threads retrying a put-back or a clear, shared by every clone.
    retries: Arc<Mutex<Vec<JoinHandle<()>>>>,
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
            retries: Arc::default(),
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
        let (retries, retry_for) = (self.retries.clone(), self.retry_for);
        let (kept, take_patience) = (self.kept.clone(), self.take_patience);
        match &self.file {
            Some(file) => SharedUndo {
                kept,
                retries,
                retry_for,
                take_patience,
                ..SharedUndo::at(file.clone())
            },
            None => SharedUndo {
                file: None,
                kept,
                seen: self.seen.clone(),
                retries,
                retry_for,
                take_patience,
            },
        }
    }
}

#[derive(Default)]
struct Seen {
    stamp: Option<Stamp>,
    stack: UndoStack,
}

/// The file's device, inode, change time and size: every write renames a new inode in.
type Stamp = (u64, u64, i64, i64, u64);

/// The bin items (`files/` paths) that the history as of the stamp puts back.
type Needed = Option<(Option<Stamp>, HashSet<PathBuf>)>;

/// Held while an undo taken off a [`SharedUndo`] runs; [`SharedUndo::put_back`] lets the next
/// Undo in once what it left is back.
pub struct Running {
    /// A retried clear's share of `.clearing` ([`Hold::Clear`]), let go before `.run`.
    _clearing: Option<Locked>,
    run: Option<Locked>,
    /// An undo's share of `.putting` ([`SharedUndo::make_room`]).
    _putting: Option<Locked>,
}

/// Held from a Rotate's start until its entry is in the history ([`SharedUndo::hold_for_rotate`]).
pub struct Turning {
    _turning: Locked,
}

/// What a job sent to the bins, which [`SharedUndo::make_room`] takes once its steps are in the
/// history. Dropping one lets go of its hold and clears nothing.
#[derive(Debug, Default)]
pub struct Filled {
    /// Paths under a bin's `files/`.
    items: HashSet<PathBuf>,
    /// The bins of `items`, each with the name of the last item that a Delete sent there.
    bins: BTreeMap<PathBuf, Option<OsString>>,
    /// `.putting`, which lists `bins`, and the share of it.
    hold: Option<(PathBuf, Locked)>,
}

impl Filled {
    pub(crate) fn add(&mut self, files: impl IntoIterator<Item = PathBuf>) {
        for item in files {
            self.fill(&item);
            self.items.insert(item);
        }
    }

    /// A Delete sent `files` there: its room may take all but that ([`SharedUndo::make_room`]).
    pub(crate) fn deleted(&mut self, files: &Path) {
        if let Some(last) = self.fill(files) {
            *last = files.file_name().map(Into::into);
        }
    }

    /// The entry of the bin of `files`, listed as waiting from the first on.
    fn fill(&mut self, files: &Path) -> Option<&mut Option<OsString>> {
        let root = crate::trash::bin_root(files).ok()?;
        if !self.bins.contains_key(root)
            && let Some((putting, _shared)) = &self.hold
        {
            list_waiting(putting, [(root, None)]);
        }
        Some(self.bins.entry(root.into()).or_default())
    }
}

/// What holds every Undo off ([`SharedUndo::held`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hold {
    /// An undo runs, or its put-back is retried.
    Undo,
    /// A clear the lock kept out waits to land.
    Clear,
    /// A Rotate runs.
    Rotate,
    /// A clearing hangs on its way to take an item out of a bin ([`SharedUndo::make_room`]).
    Room,
}

impl Hold {
    /// The text of the box for an Undo it turns away; None for a clear, which ends by itself.
    pub fn why(self) -> Option<String> {
        match self {
            Hold::Undo => Some(tr!("undo-held-undo")),
            Hold::Rotate => Some(tr!("undo-held-rotate")),
            Hold::Room => Some(tr!("undo-held-room")),
            Hold::Clear => None,
        }
    }
}

impl SharedUndo {
    /// The session's history in `$XDG_RUNTIME_DIR`, its copies in a folder of
    /// `$XDG_CACHE_HOME/reprise/zip-undo` named after this machine (its machine id, else its host
    /// name) and the history's path; or the process's own without one, which keeps no copies.
    pub fn session() -> Self {
        let Some(file) = (std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from))
            .filter(|p| p.is_absolute())
            .map(|dir| dir.join("reprise-undo"))
        else {
            return Self::default();
        };
        let read = |p: &str| (std::fs::read(p).ok()).filter(|id| !id.trim_ascii().is_empty());
        // A host name can change while a session runs, so it is read only without a machine id.
        let machine = (read("/etc/machine-id").or_else(|| read("/proc/sys/kernel/hostname")))
            .unwrap_or_default();
        let mut key = super::Fnv::default();
        key.write(machine.trim_ascii());
        key.write(&[0]);
        key.write(file.as_os_str().as_bytes());
        let kept =
            reprisexdg::cache_home().map(|c| c.join(format!("reprise/zip-undo/{:016x}", key.0)));
        SharedUndo {
            kept,
            ..Self::at(file)
        }
    }

    /// The history in `file`, its copies in the folder `<file>.kept`.
    pub fn at(file: PathBuf) -> Self {
        SharedUndo {
            kept: Some(beside(&file, ".kept")),
            file: Some(file),
            ..SharedUndo::default()
        }
    }

    /// The folder the copies of its entries' Deletes in zips go in, the history's own; None for a
    /// process's own history, which outlives no copy.
    pub fn kept_dir(&self) -> Option<PathBuf> {
        self.file.as_ref().and(self.kept.clone())
    }

    fn seen(&self) -> MutexGuard<'_, Seen> {
        self.seen.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn warn(&self, what: &str, e: &io::Error) {
        let file = self.file.as_deref().unwrap_or(Path::new("-"));
        log::warn!("reprisefs: undo history {}: {what}: {e}", file.display());
    }

    fn read<R>(&self, f: impl FnOnce(&UndoStack) -> R) -> R {
        let mut seen = self.seen();
        if let Some(file) = &self.file
            && let Err(e) = seen.refresh(file, self.kept.as_deref())
        {
            self.warn("read", &e);
        }
        f(&seen.stack)
    }

    /// `f` on the history as the file holds it under the lock, written back before the lock goes;
    /// an error, with nothing changed, when the lock stays held past [`PATIENCE`] or the file
    /// cannot be read or written.
    fn edit<R>(&self, f: impl FnOnce(&mut UndoStack) -> R) -> io::Result<R> {
        self.edit_owning(Vec::new(), f, |_| Vec::new())
    }

    /// [`SharedUndo::edit`], which then removes each copy the history named before or `brought`
    /// names, unless the history still names it or `f`'s result `carried` takes it.
    fn edit_owning<R>(
        &self,
        brought: Vec<PathBuf>,
        f: impl FnOnce(&mut UndoStack) -> R,
        carried: impl FnOnce(&R) -> Vec<PathBuf>,
    ) -> io::Result<R> {
        let mut seen = self.seen();
        let _lock = match &self.file {
            Some(file) => {
                let lock = hold(&beside(file, ".lock"), Some(PATIENCE))?;
                seen.refresh(file, self.kept.as_deref())?;
                Some(lock)
            }
            None => None,
        };
        let mut stack = seen.stack.clone();
        let mut owned = stack.copies();
        owned.extend(brought);
        let r = f(&mut stack);
        let stamp = match &self.file {
            Some(file) => Some(save(file, &mut stack)?),
            None => None,
        };
        let mut still = stack.copies();
        still.extend(carried(&r));
        owned.difference(&still).for_each(|c| remove_copy(c));
        *seen = Seen { stamp, stack };
        Ok(r)
    }

    /// `edit`, dropped with a warning when it fails.
    fn edit_or_drop(&self, what: &str, f: impl FnOnce(&mut UndoStack)) {
        if let Err(e) = self.edit(f) {
            self.warn(what, &e);
        }
    }

    pub fn push(&self, u: Undoable) {
        self.edit_or_drop("dropped a push", |s| s.push(u))
    }

    /// [`SharedUndo::push`], tried again on this thread until it lands or [`RETRY_FOR`] runs
    /// out, saying whether it landed: a Delete in a zip lets its copy go to the entry only then.
    /// `waiting` runs once, when the first try fails. A try whose write landed though it failed
    /// left the entry there, so one naming its copy is not pushed again.
    pub(crate) fn push_owned(&self, u: Undoable, waiting: impl FnOnce()) -> bool {
        let since = Instant::now();
        let mut waiting = Some(waiting);
        let mut copies = Vec::new();
        u.copies(&mut copies);
        let push = |s: &mut UndoStack| {
            let held = s.copies();
            if !copies.iter().any(|c| held.contains(c)) {
                s.push(u.clone());
            }
        };
        loop {
            match self.edit(push) {
                Ok(()) => return true,
                Err(e) if since.elapsed() >= self.retry_for => {
                    self.warn("dropped a push", &e);
                    return false;
                }
                Err(e) => {
                    if let Some(waiting) = waiting.take() {
                        self.warn("retrying a push", &e);
                        waiting();
                    }
                    std::thread::sleep(PATIENCE)
                }
            }
        }
    }

    /// [`UndoStack::explain`] for rewrites of zips the history holds no entry for: a save into
    /// one.
    pub fn explain(&self, rewrites: &[(PathBuf, Rewrote)]) {
        if !rewrites.is_empty() {
            self.edit_or_drop("dropped a rewrite of a zip", |s| s.explain(rewrites))
        }
    }

    /// This history, its retries giving up after `retry_for`.
    #[cfg(test)]
    pub(crate) fn retrying_for(mut self, retry_for: Duration) -> Self {
        self.retry_for = retry_for;
        self
    }

    /// [`UndoStack::push_all`].
    pub fn push_all(&self, batch: Vec<Undoable>) {
        if !batch.is_empty() {
            self.edit_or_drop("dropped a push", |s| s.push_all(batch))
        }
    }

    /// [`UndoStack::push_turned`].
    pub fn push_turned(&self, batch: Vec<Undoable>, replaced: &[Replaced]) {
        if !batch.is_empty() {
            self.edit_or_drop("dropped a push", |s| s.push_turned(batch, replaced))
        }
    }

    /// [`UndoStack::clear`].
    pub fn clear(&self) {
        if let Err(e) = self.edit(UndoStack::clear) {
            self.warn("retrying a clear", &e);
            if let Some(file) = &self.file {
                let clear = |store: &SharedUndo| store.edit(UndoStack::clear);
                self.retry((clear, || {}), hold_for_clear(file));
            }
        }
    }

    /// [`UndoStack::clear`] then [`UndoStack::push_all`] of `batch` in one edit, retried as a clear
    /// is, so no edit lands between the two.
    pub fn clear_then_push(&self, batch: Vec<Undoable>) {
        let edit = move |store: &SharedUndo| {
            store.edit(|s| {
                s.clear();
                s.push_all(batch.clone());
            })
        };
        if let Err(e) = edit(self) {
            self.warn("retrying a clear", &e);
            if let Some(file) = &self.file {
                self.retry((edit, || {}), hold_for_clear(file));
            }
        }
    }

    /// Removes the history file, as a new session starts while no other session of the user runs
    /// (the compositor's `spawn::drops_undo_history`): the next push begins a history of its own,
    /// which no undo taken from the old one reaches. Every copy in its folder goes with it, but
    /// one a running undo or Delete holds locked.
    pub fn forget(&self) {
        let Some(file) = &self.file else {
            *self.seen() = Seen::default();
            return;
        };
        let removed = hold(&beside(file, ".lock"), Some(PATIENCE)).and_then(|_lock| {
            match std::fs::remove_file(file) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
            if let Some(dir) = &self.kept {
                remove_idle_copies(dir);
            }
            Ok(())
        });
        if let Err(e) = removed {
            self.warn("kept it", &e);
        }
    }

    /// [`UndoStack::retain_non_trash`].
    pub fn retain_non_trash(&self) {
        self.edit_or_drop("kept trash entries", UndoStack::retain_non_trash)
    }

    /// [`UndoStack::forget_erased`], retried as a clear is.
    pub fn forget_erased(&self, erased: &[PathBuf]) {
        if erased.is_empty() {
            return;
        }
        let erased = erased.to_vec();
        let forget = move |store: &SharedUndo| store.edit(|s| s.forget_erased(&erased));
        if let Err(e) = forget(self) {
            self.warn("retrying dropping entries an erase reached", &e);
            if let Some(file) = &self.file {
                self.retry((forget, || {}), hold_for_clear(file));
            }
        }
    }

    /// Keeps every [`SharedUndo::make_room`] off for a job about to move files into the bins or out
    /// of them, until it hands what this collects to its own.
    pub(crate) fn hold_bins(&self) -> Filled {
        let hold = self.file.as_ref().and_then(|file| {
            let putting = beside(file, ".putting");
            let shared = hold_shared(&putting, Some(PUT_PATIENCE))
                .inspect_err(|e| self.warn("a job does not hold the bins", e))
                .ok()?;
            Some((putting, shared))
        });
        Filled {
            hold,
            ..Filled::default()
        }
    }

    /// Cuts the bins of `filled` back to their limits, oldest first, up to the first item of
    /// `filled` or of what the history needs; after a Delete that ends alone up to its last item,
    /// and what went leaves the history. While another job runs they wait for the last to end, and
    /// while another clearing has a bin that one goes on with it. A process's own history knows of
    /// no other job, so there only a Delete makes room. Returns what a Delete's room took.
    pub fn make_room(&self, bins: &Bins, filled: Filled) -> Vec<PathBuf> {
        let Some(file) = &self.file else {
            return self.make_own_room(bins, &filled);
        };
        let Some((items, roots)) = self.let_go(file, filled) else {
            return Vec::new();
        };
        (roots.iter())
            .flat_map(|root| self.cut_back(file, bins, root, &items))
            .collect()
    }

    /// [`SharedUndo::make_room`], also for every bin that another job left waiting, as one that was
    /// killed did. Explorer's alone: a bin on a drive that stopped answering hangs the thread it
    /// has here, and holds up no other bin and no later call.
    pub fn make_all_room(&self, bins: &Bins, filled: Filled) {
        let Some(file) = &self.file else {
            self.make_own_room(bins, &filled);
            return;
        };
        let Some((items, mut roots)) = self.let_go(file, filled) else {
            return;
        };
        let left = (self.alone(file, |putting| self.waiting(putting)))
            .and_then(Result::ok)
            .unwrap_or_default();
        roots.extend(left.into_keys().filter(|root| bins.is_root(root)));
        roots.sort();
        roots.dedup();
        let items = &items;
        std::thread::scope(|threads| {
            for root in &roots {
                let spawned = std::thread::Builder::new()
                    .name("reprise-bin-room".into())
                    .spawn_scoped(threads, move || self.cut_back(file, bins, root, items));
                if let Err(e) = spawned {
                    self.warn("left a bin over its limit", &e);
                }
            }
        });
    }

    fn make_own_room(&self, bins: &Bins, filled: &Filled) -> Vec<PathBuf> {
        let mut purged = Vec::new();
        for (root, last) in &filled.bins {
            let Some(last) = last else { continue };
            if let Ok(clearing) = Clearing::start(bins, root) {
                purged.extend(bins.make_room(root, &clearing, last, |room| {
                    let (gone, more) = take_some(room, |_| true);
                    self.forget_gone(&gone);
                    more
                }));
            }
        }
        purged
    }

    /// Ends the hold of a job whose steps are in the history: what it sent to the bins, and the
    /// bins, which stay listed. None when it is a Delete and another job runs.
    fn let_go(&self, file: &Path, filled: Filled) -> Option<(HashSet<PathBuf>, Vec<PathBuf>)> {
        let Filled { items, bins, hold } = filled;
        if hold.is_none() {
            self.wait_for_room(file, bins.keys().map(PathBuf::as_path));
        }
        drop(hold);
        let mut lasts = (bins.iter())
            .filter_map(|(root, last)| Some((root.as_path(), Some(last.as_deref()?))))
            .peekable();
        if lasts.peek().is_some() {
            self.alone(file, |_| list_waiting(&beside(file, ".putting"), lasts))?;
        }
        Some((items, bins.into_keys().collect()))
    }

    /// Cuts the bin `root` back for as long as it is listed, for a job that sent `items`. Returns
    /// what a Delete's room took.
    fn cut_back(
        &self,
        file: &Path,
        bins: &Bins,
        root: &Path,
        items: &HashSet<PathBuf>,
    ) -> Vec<PathBuf> {
        let mut purged = Vec::new();
        // A long history is read here, and found unchanged under the hold.
        let mut needed = Needed::default();
        self.needs(&mut needed, Path::new(""));
        let listed =
            |putting: &File| -> io::Result<bool> { Ok(self.waiting(putting)?.contains_key(root)) };
        while let Some(Ok(true)) = self.alone(file, listed) {
            let clearing = Clearing::start(bins, root);
            // That one reads the list again once it let go.
            if matches!(&clearing, Err(e) if e.kind() == io::ErrorKind::WouldBlock) {
                break;
            }
            let keep = match self.alone(file, |putting| take_waiting(putting, root)) {
                Some(Ok(keep)) => keep,
                Some(Err(e)) => {
                    self.warn("left the bins over their limits", &e);
                    break;
                }
                None => break,
            };
            let clearing = match clearing {
                Ok(clearing) => clearing,
                Err(e) => {
                    // One that is not there needs no room.
                    if e.kind() != io::ErrorKind::NotFound {
                        self.warn("left a bin over its limit", &e);
                    }
                    continue;
                }
            };
            #[cfg(test)]
            crate::bindir::clearing_at(crate::bindir::ClearingStep::Taken);
            let mut stopped = false;
            let last = keep.as_deref().unwrap_or_default();
            let went = bins.make_room(root, &clearing, last, |room| {
                let looked = self.alone(file, |putting| {
                    // A job that ended meanwhile sent newer items than the one to keep.
                    if !matches!(listed(putting), Ok(false)) {
                        return false;
                    }
                    let (mut gone, more) = take_some(room, |files| {
                        keep.is_some() || !(items.contains(files) || self.needs(&mut needed, files))
                    });
                    gone.retain(|files| self.needs(&mut needed, files));
                    // While no Delete can send another item there under these names.
                    self.forget_gone(&gone);
                    more
                });
                stopped |= looked.is_none();
                looked.unwrap_or(false)
            });
            if keep.is_some() {
                purged.extend(went);
            }
            if stopped {
                self.wait_for_room(file, [root]);
            }
        }
        purged
    }

    fn waiting(&self, putting: &File) -> io::Result<BTreeMap<PathBuf, Option<OsString>>> {
        waiting(putting).inspect_err(|e| self.warn("cannot read which bins wait for room", e))
    }

    /// Whether an entry puts the bin item `files` back; yes when the history cannot be read. `known`
    /// is what the last look found.
    fn needs(&self, known: &mut Needed, files: &Path) -> bool {
        let mut seen = self.seen();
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

    /// Lists the bins `roots` in `.putting`, sharing it as [`SharedUndo::alone`] shortens it.
    fn wait_for_room<'a>(&self, file: &Path, roots: impl IntoIterator<Item = &'a Path>) {
        let mut roots = roots.into_iter().peekable();
        if roots.peek().is_none() {
            return;
        }
        let putting = beside(file, ".putting");
        match hold_shared(&putting, Some(PUT_PATIENCE)) {
            Ok(_shared) => list_waiting(&putting, roots.map(|root| (root, None))),
            Err(e) => self.warn("left a bin over its limit", &e),
        }
    }

    /// `f` on `.putting` while no job shares it; None when one does. An older Reprise's undo holds
    /// `.run` alone. The patience outlasts another clearing's look, so that of two jobs that end
    /// together one clears.
    fn alone<R>(&self, file: &Path, f: impl FnOnce(&File) -> R) -> Option<R> {
        let putting = hold(&beside(file, ".putting"), Some(PATIENCE)).ok()?;
        (!busy(&beside(file, ".run"), Some(TAKE_PATIENCE))).then(|| f(&putting))
    }

    /// [`UndoStack::forget_gone`].
    pub fn forget_gone(&self, files: &[PathBuf]) {
        if !files.is_empty() {
            self.edit_or_drop("kept gone trash entries", |s| s.forget_gone(files))
        }
    }

    /// The entry Undo would reverse next and its label, read from the history's head alone, which
    /// a host's loop can afford: the whole history may run to [`MAX_SIZE`]. An Undo row offering
    /// the label takes that entry ([`SharedUndo::take_entry`]).
    pub fn head(&self) -> Option<(EntryId, Label)> {
        self.heads().0
    }

    /// The entry Redo would take next and the label of the entry it redoes, read as
    /// [`SharedUndo::head`] reads. A Redo row offering it takes that entry
    /// ([`SharedUndo::take_redo`]).
    pub fn redo_head(&self) -> Option<(EntryId, Label)> {
        self.heads().1
    }

    /// [`SharedUndo::head`] and [`SharedUndo::redo_head`] from one read.
    pub fn heads(&self) -> Heads {
        let Some(file) = &self.file else {
            let seen = self.seen();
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

    /// [`SharedUndo::head`]'s label.
    pub fn label(&self) -> Option<Label> {
        self.head().map(|(_, label)| label)
    }

    /// What, in any process, makes an Undo now do nothing; None when nothing does. It waits for a
    /// clearing's look as long as a take does.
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
        if busy(&beside(file, ".clearing"), None) {
            return Some(Hold::Clear);
        }
        // Long enough to outlast a clearing's look.
        if busy(&beside(file, ".run"), Some(Duration::from_millis(2))) {
            return Some(Hold::Undo);
        }
        busy(&beside(file, ".turning"), None).then_some(Hold::Rotate)
    }

    /// Keeps every Undo and Redo off until dropped, for a Rotate about to run; any number of
    /// Rotates hold at once. None for a process's own history or when the hold cannot be taken.
    pub fn hold_for_rotate(&self) -> Option<Turning> {
        let turning = beside(self.file.as_ref()?, ".turning");
        // Long enough to outlast a `held` probe or a take's check, which hold it exclusively.
        match hold_shared(&turning, Some(Duration::from_millis(20))) {
            Ok(held) => Some(Turning { _turning: held }),
            Err(e) => {
                self.warn("Undo is not held off for a Rotate", &e);
                None
            }
        }
    }

    /// `f` on the entry Undo would reverse next, as the file holds it now.
    pub fn top<R>(&self, f: impl FnOnce(EntryId, &Undoable) -> R) -> Option<R> {
        self.read(|s| s.entries.last().map(|(id, u)| f(*id, u)))
    }

    /// The most recent entry, off the history ([`UndoStack::take`]), with the hold that keeps
    /// every other Undo off until it is put back. None while another undo runs.
    pub fn take(&self) -> Option<(Undo, Running)> {
        self.take_with(UndoStack::take)
    }

    /// [`SharedUndo::take`] when the top entry is still `id` ([`UndoStack::take_entry`]).
    pub fn take_entry(&self, id: EntryId) -> Option<(Undo, Running)> {
        self.take_with(|s| s.take_entry(id))
    }

    /// The Redo list's top entry when it is still `id` ([`UndoStack::take_redo`]), held as
    /// [`SharedUndo::take`] holds.
    pub fn take_redo(&self, id: EntryId) -> Option<(Undo, Running)> {
        self.take_with(|s| s.take_redo(id))
    }

    fn take_with(
        &self,
        take: impl FnOnce(&mut UndoStack) -> Option<Undo>,
    ) -> Option<(Undo, Running)> {
        let lock = match &self.file {
            None => None,
            Some(file) => match hold(&beside(file, ".run"), Some(self.take_patience)) {
                // A waiting clear may hold `.clearing` alone while what it waits for lets `.run` go.
                Ok(_)
                    if [".clearing", ".turning"]
                        .iter()
                        .any(|held| busy(&beside(file, held), Some(Duration::from_millis(20)))) =>
                {
                    return None;
                }
                Ok(f) => Some(f),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return None,
                Err(e) => {
                    self.warn("Undo did nothing", &e);
                    return None;
                }
            },
        };
        // Before the entry leaves the history, which until then names the items it needs.
        let putting = match (self.file.as_ref())
            .map(|file| hold_shared(&beside(file, ".putting"), Some(PATIENCE)))
            .transpose()
        {
            Ok(shared) => shared,
            Err(e) => {
                self.warn("Undo did nothing", &e);
                return None;
            }
        };
        let taken = |u: &Option<Undo>| u.as_ref().map(|u| u.copies(0)).unwrap_or_default();
        match self.edit_owning(Vec::new(), take, taken) {
            Ok(undo) => Some((
                undo?,
                Running {
                    _clearing: None,
                    run: lock,
                    _putting: putting,
                },
            )),
            Err(e) => {
                self.warn("Undo did nothing", &e);
                None
            }
        }
    }

    /// [`UndoStack::put_back`], explaining the rewrites of zips its done steps made, turning their
    /// reversals the other way ([`UndoStack::turn`]) and following the pictures they turned
    /// ([`UndoStack::follow_turns`]), all from `reversed`; then `running` lets the next Undo in.
    /// Returns None while a put-back or an explain the lock kept out is retried. The copies of the
    /// steps it does not put back go, as do those of one given up on.
    pub fn put_back(
        &self,
        undo: Undo,
        running: Running,
        done: usize,
        error: Option<&io::Error>,
        mut reversed: Reversed,
    ) -> Option<EntryId> {
        let rewrote = std::mem::take(&mut reversed.rewrote);
        let replaced = std::mem::take(&mut reversed.replaced);
        let passed = reversed.again();
        let turn = undo.turn(reversed);
        let mut copies = undo.copies(done);
        let left = undo.leftover(done, error, passed);
        if left.is_none() {
            copies.drain(..).for_each(|c| remove_copy(&c));
            if rewrote.is_empty() && replaced.is_empty() && turn.inverses.is_empty() && !turn.lost {
                return None;
            }
        }
        let brought = copies.clone();
        // With nothing to put back the explain is still retried: a Delete below waits on it.
        let restore = move |store: &SharedUndo| {
            let (left, turn) = (left.clone(), turn.clone());
            let restored = |s: &mut UndoStack| {
                let id = left.and_then(|left| s.restore(left));
                s.turn(turn);
                s.explain(&rewrote);
                s.follow_turns(&replaced);
                id
            };
            store.edit_owning(brought.clone(), restored, |_| Vec::new())
        };
        match restore(self) {
            Ok(id) => id,
            Err(e) => {
                self.warn("retrying a put-back", &e);
                let gone = move || copies.iter().for_each(|c| remove_copy(c));
                self.retry(
                    (move |store: &SharedUndo| restore(store).map(|_| ()), gone),
                    running,
                );
                None
            }
        }
    }

    /// Whether a put-back, a clear or a `forget_erased` the lock kept out is still being retried:
    /// a process quitting meanwhile loses it.
    pub fn retrying(&self) -> bool {
        (self
            .retries
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter())
        .any(|h| !h.is_finished())
    }

    /// Waits for every retried put-back, clear and `forget_erased` to land or give up.
    pub fn settle(&self) {
        let retries =
            std::mem::take(&mut *self.retries.lock().unwrap_or_else(PoisonError::into_inner));
        for h in retries {
            let _ = h.join();
        }
    }

    /// The edit `op` tried again on a thread of its own until it lands or [`RETRY_FOR`] runs out,
    /// then `gone`, holding `running` throughout: a put-back's undo, or a clear's
    /// [`hold_for_clear`], whose `.run` it takes first once the undo holding it ends,
    /// [`RETRY_FOR`] counting from then.
    fn retry(
        &self,
        (op, gone): (
            impl Fn(&SharedUndo) -> io::Result<()> + Send + 'static,
            impl FnOnce() + Send + 'static,
        ),
        running: Running,
    ) {
        let Some(file) = self.file.clone() else {
            return;
        };
        let retry_for = self.retry_for;
        let store = self.clone();
        let spawned = std::thread::Builder::new()
            .name("undo history".into())
            .spawn(move || {
                let mut since = Instant::now();
                let mut running = running;
                let given_up = |since: Instant, e: &io::Error| {
                    let late = since.elapsed() >= retry_for;
                    if late {
                        store.warn("gave up", e);
                    }
                    late
                };
                let landed = loop {
                    std::thread::sleep(PATIENCE);
                    if running.run.is_none() {
                        match hold(&beside(&file, ".run"), None) {
                            Ok(r) => (running.run, since) = (Some(r), Instant::now()),
                            // An undo holds `.run` till it ends, however long it runs.
                            Err(e) if e.kind() == io::ErrorKind::WouldBlock => continue,
                            Err(e) if given_up(since, &e) => break false,
                            Err(_) => continue,
                        }
                    }
                    match op(&store) {
                        Ok(()) => break true,
                        Err(e) if given_up(since, &e) => break false,
                        Err(_) => {}
                    }
                };
                if !landed {
                    gone();
                }
                drop(running);
            });
        match spawned {
            Ok(h) => (self.retries.lock().unwrap_or_else(PoisonError::into_inner)).push(h),
            Err(e) => self.warn("no thread to retry on", &e),
        }
    }
}

impl Seen {
    /// Reparse `file`, its copies in `kept`, when it changed since it was last read. A missing or
    /// unreadable file is a history that starts over; one that cannot be opened or read is an
    /// error, the copy here left as it was.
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

/// The top entry's id and label of the history and of the Redo list.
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
        let label = label_of(label)?;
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

/// `path` (made 0600 when missing) under an exclusive `flock`, waiting up to `patience` for
/// another holder; `WouldBlock` once it runs out.
fn hold(path: &Path, patience: Option<Duration>) -> io::Result<Locked> {
    hold_with(path, patience, File::try_lock)
}

/// [`hold`] under a shared `flock`, which any number of holders take at once.
fn hold_shared(path: &Path, patience: Option<Duration>) -> io::Result<Locked> {
    hold_with(path, patience, File::try_lock_shared)
}

fn hold_with(
    path: &Path,
    patience: Option<Duration>,
    try_lock: fn(&File) -> Result<(), std::fs::TryLockError>,
) -> io::Result<Locked> {
    let f = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(path)?;
    let deadline = Instant::now() + patience.unwrap_or_default();
    loop {
        match try_lock(&f) {
            Ok(()) => return Ok(Locked::new(f)),
            Err(std::fs::TryLockError::Error(e)) => return Err(e),
            Err(std::fs::TryLockError::WouldBlock) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(1))
            }
            Err(std::fs::TryLockError::WouldBlock) => return Err(io::ErrorKind::WouldBlock.into()),
        }
    }
}

/// A retried clear's share of `.clearing`, and `.run` unless an undo or another clear holds it.
fn hold_for_clear(file: &Path) -> Running {
    // Long enough to outlast a `held` probe or a take's check, which hold it exclusively.
    let clearing = hold_shared(&beside(file, ".clearing"), Some(Duration::from_millis(20)));
    Running {
        _clearing: clearing.ok(),
        run: hold(&beside(file, ".run"), None).ok(),
        _putting: None,
    }
}

/// The line of `.putting` for the bin `root`, which waits for its room: the name of the item that
/// the room is to keep, if a Delete that ended alone sent it there, then the bin's path. A name holds
/// no `/` and the path starts with one, so neither is taken for the other, whatever they are.
fn waiting_line(root: &Path, keep: Option<&OsStr>) -> Vec<u8> {
    let keep = keep.unwrap_or_default().as_bytes();
    [keep, root.as_os_str().as_bytes(), b"\0"].concat()
}

/// The bin and the item of a [`waiting_line`] without its end; None for anything else.
fn read_waiting_line(line: &[u8]) -> Option<(PathBuf, Option<OsString>)> {
    let (keep, root) = line.split_at(line.iter().position(|&b| b == b'/')?);
    let keep = (!keep.is_empty()).then(|| OsStr::from_bytes(keep).into());
    Some((OsStr::from_bytes(root).into(), keep))
}

/// Adds a [`waiting_line`] of each of `bins` to `putting`, which the caller holds.
fn list_waiting<'a>(putting: &Path, bins: impl IntoIterator<Item = (&'a Path, Option<&'a OsStr>)>) {
    let text: Vec<u8> = (bins.into_iter())
        .flat_map(|(root, keep)| waiting_line(root, keep))
        .collect();
    let listed =
        (OpenOptions::new().append(true).open(putting)).and_then(|mut f| f.write_all(&text));
    if let Err(e) = listed {
        log::warn!("reprisefs: cannot list a bin that waits for its room: {e}");
    }
}

/// The bins `.putting` lists, each with its last line's item.
fn waiting(mut putting: &File) -> io::Result<BTreeMap<PathBuf, Option<OsString>>> {
    let mut text = Vec::new();
    putting.rewind()?;
    putting.read_to_end(&mut text)?;
    Ok((text.split(|&b| b == 0))
        .filter_map(read_waiting_line)
        .collect())
}

/// Takes the bin `root` off the list in `.putting`; its item there ([`waiting`]).
fn take_waiting(mut putting: &File, root: &Path) -> io::Result<Option<OsString>> {
    let mut left = waiting(putting)?;
    let last = left.remove(root).flatten();
    let text: Vec<u8> = (left.iter())
        .flat_map(|(root, last)| waiting_line(root, last.as_deref()))
        .collect();
    putting.set_len(0)?;
    putting.rewind()?;
    putting.write_all(&text)?;
    Ok(last)
}

/// Takes the oldest items of a bin that `may_go`, for as long as a look lasts: their `files/`
/// paths, and whether there may be more.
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

/// Removes a Delete's copy whose entry is gone.
fn remove_copy(copy: &Path) {
    match std::fs::remove_file(copy) {
        Ok(()) => log::info!("reprisefs: removed {}, which no Undo names", copy.display()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => log::warn!("reprisefs: cannot remove {}: {e}", copy.display()),
    }
}

/// Removes the copies in `dir` that nothing holds locked, then `dir` once it is empty.
fn remove_idle_copies(dir: &Path) {
    let Ok(kids) = std::fs::read_dir(dir) else {
        return;
    };
    for kid in kids.flatten() {
        if !crate::zipwrite::is_copy_name(&kid.file_name()) {
            continue;
        }
        let path = kid.path();
        let probe = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
            .open(&path)
            .and_then(|f| Locked::try_new(f, libc::LOCK_EX));
        // Held till the copy is gone, so no Undo takes it up meanwhile.
        if let Ok(_idle) = probe {
            remove_copy(&path);
        }
    }
    let _ = std::fs::remove_dir(dir);
}

fn save(file: &Path, stack: &mut UndoStack) -> io::Result<Stamp> {
    let new = beside(file, ".new");
    let mut f = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&new)?;
    f.write_all(&encode(stack, MAX_SIZE))?;
    std::fs::rename(&new, file)?;
    Ok(stamp(&f.metadata()?))
}

/// The history as NUL-terminated fields: [`MAGIC`], the top entry's label and id or `-` twice and
/// the Redo list's the same way, its nonce, the clear count, the push count, the action count, the
/// entry count, then each entry's number and item, then the Redo list's count and each one's
/// number, label and item. A trashed item's record is not stored: it is always the one beside its
/// `files/` entry.
///
/// Only the newest entries that fit in `max` bytes are written, and `stack` keeps just those. An
/// entry too big to fit alone is left out with a warning, and every older one with it, so Undo
/// never reaches past it. The Redo list takes what room the history leaves, the same way.
fn encode(stack: &mut UndoStack, max: u64) -> Vec<u8> {
    // The fields ahead of the entries take at most two `HEAD`s.
    let cap = max.saturating_sub(2 * HEAD);
    let mut room = cap;
    let kept = newest_that_fit(&mut stack.entries, entry_bytes, cap, &mut room);
    let redo = newest_that_fit(&mut stack.redo, redo_bytes, cap, &mut room);
    let mut out = Out(Vec::new(), None);
    out.field(MAGIC);
    let undo_head =
        (stack.entries.last()).map(|(id, u)| (*id, u.label().map_or(&b"-"[..], label_field)));
    let redo_head = stack
        .redo_head()
        .map(|(id, label)| (id, label_field(label)));
    for head in [undo_head, redo_head] {
        match head {
            Some((id, label)) => {
                out.field(label);
                out.num(id);
            }
            None => (0..2).for_each(|_| out.field(b"-")),
        }
    }
    out.num(stack.nonce);
    out.num(stack.epoch);
    out.num(stack.pushed);
    out.num(stack.actions);
    out.num(stack.entries.len());
    kept.into_iter().rev().for_each(|bytes| out.0.extend(bytes));
    out.num(stack.redo.len());
    redo.into_iter().rev().for_each(|bytes| out.0.extend(bytes));
    out.0
}

/// The encodings of `list`'s newest items that fit in `room`, newest first, taken off `room`;
/// `list` keeps just those. One bigger than `cap` stops it with a warning.
fn newest_that_fit<T>(
    list: &mut Vec<T>,
    bytes_of: fn(&T) -> Vec<u8>,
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

fn redo_bytes(r: &Redo) -> Vec<u8> {
    let mut out = Out(Vec::new(), None);
    out.num(r.id.n);
    out.field(label_field(r.label));
    out.item(&r.item);
    out.0
}

fn entry_bytes((id, u): &(EntryId, Undoable)) -> Vec<u8> {
    let mut out = Out(Vec::new(), None);
    out.num(id.n);
    out.item(u);
    out.0
}

/// The history [`encode`] wrote, its copies in `kept`.
fn decode(data: &[u8], kept: Option<&Path>) -> Option<UndoStack> {
    if data.len() as u64 > MAX_SIZE {
        return None;
    }
    let mut fields = data.strip_suffix(b"\0")?.split(|&b| b == 0);
    let mut i = In(&mut fields, kept, None);
    if i.field()? != MAGIC {
        return None;
    }
    (0..4).try_for_each(|_| i.field().map(drop))?;
    let (nonce, epoch, pushed, actions) = (i.num()?, i.num()?, i.num()?, i.num()?);
    let id = |n| EntryId { history: nonce, n };
    let entries = (0..i.num::<usize>()?)
        .map(|_| Some((id(i.num()?), i.item(0)?)))
        .collect::<Option<_>>()?;
    let redo = (0..i.num::<usize>()?)
        .map(|_| {
            let id = id(i.num()?);
            let label = i.field()?;
            let label = label_of(label)?;
            let item = i.item(0)?;
            Some(Redo { id, item, label })
        })
        .collect::<Option<_>>()?;
    fields.next().is_none().then_some(UndoStack {
        entries,
        nonce,
        epoch,
        pushed,
        redo,
        actions,
    })
}

/// The bytes, and the last merge's header written: the next step of that merge refers to it.
struct Out(Vec<u8>, Option<Arc<MergedFrom>>);

impl Out {
    fn field(&mut self, b: &[u8]) {
        self.0.extend_from_slice(b);
        self.0.push(0);
    }

    fn num(&mut self, n: impl std::fmt::Display) {
        self.field(n.to_string().as_bytes())
    }

    fn path(&mut self, p: &Path) {
        self.field(p.as_os_str().as_bytes())
    }

    fn opt<T: std::fmt::Display>(&mut self, n: Option<T>) {
        match n {
            Some(n) => self.num(n),
            None => self.field(b"-"),
        }
    }

    fn id(&mut self, id: Option<FileId>) {
        self.opt(id.map(|(dev, ino)| format!("{dev}:{ino}")))
    }

    fn zip_file(&mut self, z: ZipFile) {
        let (secs, nsec) = z.mtime;
        self.field(format!("{}:{}:{}:{secs}:{nsec}", z.dev, z.ino, z.len).as_bytes());
    }

    fn landed(&mut self, l: Option<Landed>) {
        self.opt(l.map(|l| {
            let ((dev, ino), contents) = (l.id, l.contents);
            format!("{dev}:{ino}:{contents}")
        }))
    }

    fn moded(&mut self, it: &crate::rights::Moded) {
        match it.rel.as_os_str().is_empty() {
            true => self.field(b"."),
            false => self.path(&it.rel),
        }
        self.id(Some(it.id));
        self.num(it.group);
        self.num(it.was.number());
        self.num(it.left.number());
    }

    fn trashed(&mut self, t: &Trashed) {
        self.path(&t.original);
        self.field(t.name.as_bytes());
        self.path(&t.files);
        self.opt(t.deleted);
    }

    fn entries(&mut self, e: &Entries) {
        self.num(e.count);
        self.num(e.digest);
        self.num(e.roots.len());
        e.roots.iter().for_each(|r| self.path(r));
    }

    fn item(&mut self, u: &Undoable) {
        match u {
            Undoable::Move {
                from,
                to,
                listed,
                id,
                left,
                link,
            } => {
                self.field(match (left, link) {
                    (Some(_), _) => b"move-part".as_slice(),
                    (None, Some(_)) => b"move-link",
                    (None, None) => b"move",
                });
                self.path(from);
                self.path(to);
                self.num(u8::from(*listed));
                self.id(*id);
                match link {
                    _ if left.is_some() => self.id(*left),
                    Some(link) => self.field(link.as_os_str().as_bytes()),
                    None => {}
                }
            }
            Undoable::Rename { from, to, id } => {
                self.field(b"rename");
                self.path(from);
                self.path(to);
                self.id(*id);
            }
            Undoable::Trash(t) => {
                self.field(b"trash");
                self.trashed(t);
            }
            Undoable::Binned { old, at } => {
                self.field(b"held");
                self.trashed(old);
                self.path(at);
            }
            Undoable::Merged { from, rel, step } => {
                match &self.1 {
                    Some(last) if Arc::ptr_eq(last, from) => self.field(b"merged+"),
                    _ => {
                        self.field(b"merged");
                        self.trashed(&from.bin);
                        self.num(u8::from(from.undated));
                        self.num(from.mode);
                        self.num(from.modes.len());
                        for (dir, mode) in &from.modes {
                            self.path(dir);
                            self.num(mode);
                        }
                        self.1 = Some(from.clone());
                    }
                }
                self.path(rel);
                match step {
                    MergeStep::Came { landed, replaced } => {
                        self.field(b"came");
                        self.landed(*landed);
                        self.num(u8::from(replaced.is_some()));
                        replaced.iter().for_each(|t| self.trashed(t));
                    }
                    MergeStep::Binned(t) => {
                        self.field(b"binned");
                        self.trashed(t);
                    }
                }
            }
            Undoable::Copied(p, landed) => {
                self.field(b"copied");
                self.path(p);
                self.landed(*landed);
            }
            Undoable::Extracted(p, landed) => {
                self.field(b"extracted");
                self.path(p);
                self.landed(Some(*landed));
            }
            Undoable::Restored(p, landed) => {
                self.field(b"restored");
                self.path(p);
                self.landed(*landed);
            }
            Undoable::New(p, id) => {
                self.field(b"new");
                self.path(p);
                self.id(*id);
            }
            Undoable::Folder(p, id) => {
                self.field(b"folder");
                self.path(p);
                self.id(Some(*id));
            }
            Undoable::Turned {
                path,
                cw,
                left,
                dates,
            } => {
                self.field(b"turned");
                self.path(path);
                self.num(u8::from(*cw));
                self.num(left);
                for (secs, nanos) in [dates.was, dates.left] {
                    self.num(secs);
                    self.num(nanos);
                }
            }
            Undoable::Allowed { path, items } => {
                self.field(b"allowed");
                self.path(path);
                self.num(items.len());
                items.iter().for_each(|it| self.moded(it));
            }
            Undoable::InZip {
                zip,
                rewrote,
                wrote,
            } => {
                self.field(match wrote {
                    ZipUndo::Added { .. } => b"inzip",
                    ZipUndo::Deleted(_) => b"outzip",
                    ZipUndo::Renamed { .. } => b"renzip",
                });
                self.path(zip);
                self.zip_file(rewrote.read);
                self.zip_file(rewrote.left);
                match wrote {
                    ZipUndo::Added { added, made } => {
                        self.num(u8::from(*made));
                        self.entries(added);
                    }
                    ZipUndo::Deleted(kept) => {
                        self.field(kept.copy.file_name().unwrap_or_default().as_bytes());
                        self.zip_file(kept.zip);
                        self.entries(&kept.entries);
                    }
                    ZipUndo::Renamed { from, now } => {
                        self.path(from);
                        self.entries(now);
                    }
                }
            }
            Undoable::Emptied(p, mode) => {
                self.field(b"emptied");
                self.path(p);
                self.num(mode);
            }
            Undoable::Batch(items) => {
                self.field(b"batch");
                self.num(items.len());
                items.iter().for_each(|i| self.item(i));
            }
            Undoable::Named(label, items) => {
                self.field(b"named");
                self.field(label_field(*label));
                self.num(items.len());
                items.iter().for_each(|i| self.item(i));
            }
        }
    }
}

/// The fields of a history, and the folder of its copies.
/// The fields of a history, the folder of its copies, and the last merge's header read.
struct In<'a, 'b>(
    &'a mut dyn Iterator<Item = &'b [u8]>,
    Option<&'a Path>,
    Option<Arc<MergedFrom>>,
);

impl<'b> In<'_, 'b> {
    fn field(&mut self) -> Option<&'b [u8]> {
        self.0.next()
    }

    fn text(&mut self) -> Option<&'b str> {
        std::str::from_utf8(self.field()?).ok()
    }

    fn num<T: std::str::FromStr>(&mut self) -> Option<T> {
        self.text()?.parse().ok()
    }

    fn path(&mut self) -> Option<PathBuf> {
        let p = PathBuf::from(OsString::from_vec(self.field()?.to_vec()));
        p.is_absolute().then_some(p)
    }

    /// A copy's name, in the history's folder of copies.
    fn copy(&mut self) -> Option<PathBuf> {
        let name = std::ffi::OsStr::from_bytes(self.field()?);
        crate::zipwrite::is_copy_name(name).then(|| self.1.map(|dir| dir.join(name)))?
    }

    /// A relative path of plain names.
    fn inner(&mut self) -> Option<PathBuf> {
        self.inside().filter(|p| !p.as_os_str().is_empty())
    }

    /// [`Fields::inner`], or empty for the folder itself, written as `.`.
    fn inside(&mut self) -> Option<PathBuf> {
        let p = match self.field()? {
            b"." => PathBuf::new(),
            b"" => return None,
            p => PathBuf::from(OsString::from_vec(p.to_vec())),
        };
        let plain = (p.components()).all(|c| matches!(c, std::path::Component::Normal(_)));
        plain.then_some(p)
    }

    /// `Some(None)` for `-`.
    fn opt<T: std::str::FromStr>(&mut self) -> Option<Option<T>> {
        match self.text()? {
            "-" => Some(None),
            n => n.parse().ok().map(Some),
        }
    }

    fn id(&mut self) -> Option<Option<FileId>> {
        match self.opt::<String>()? {
            None => Some(None),
            Some(s) => {
                let (dev, ino) = s.split_once(':')?;
                Some(Some((dev.parse().ok()?, ino.parse().ok()?)))
            }
        }
    }

    fn rewrote(&mut self) -> Option<Rewrote> {
        Some(Rewrote {
            read: self.zip_file()?,
            left: self.zip_file()?,
        })
    }

    fn zip_file(&mut self) -> Option<ZipFile> {
        let fields: Vec<&str> = self.text()?.split(':').collect();
        let [dev, ino, len, secs, nsec] = fields[..] else {
            return None;
        };
        Some(ZipFile {
            dev: dev.parse().ok()?,
            ino: ino.parse().ok()?,
            len: len.parse().ok()?,
            mtime: (secs.parse().ok()?, nsec.parse().ok()?),
        })
    }

    fn entries(&mut self) -> Option<Entries> {
        Some(Entries {
            count: self.num()?,
            digest: self.num()?,
            roots: (0..self.num::<usize>()?)
                .map(|_| self.inner())
                .collect::<Option<_>>()?,
        })
    }

    fn trashed(&mut self) -> Option<Trashed> {
        let (original, name, files) = (self.path()?, self.text()?, self.path()?);
        if files.parent()?.file_name()? != "files" {
            return None;
        }
        Some(Trashed {
            original,
            name: name.to_string(),
            info: crate::trash::info_path(&files).ok()?,
            files,
            deleted: self.opt()?,
        })
    }

    fn landed(&mut self) -> Option<Option<Landed>> {
        match self.opt::<String>()? {
            None => Some(None),
            Some(s) => {
                let [dev, ino, contents] = s.split(':').collect::<Vec<_>>()[..] else {
                    return None;
                };
                Some(Some(Landed {
                    id: (dev.parse().ok()?, ino.parse().ok()?),
                    contents: contents.parse().ok()?,
                }))
            }
        }
    }

    /// A step of the merge `from`, past its header.
    fn merged(&mut self, from: Arc<MergedFrom>) -> Option<Undoable> {
        let rel = self.inner()?;
        let step = match self.field()? {
            b"came" => MergeStep::Came {
                landed: self.landed()?,
                replaced: match self.num::<u8>()? {
                    0 => None,
                    1 => Some(self.trashed()?),
                    _ => return None,
                },
            },
            b"binned" => MergeStep::Binned(self.trashed()?),
            _ => return None,
        };
        Some(Undoable::Merged { from, rel, step })
    }

    fn items(&mut self, depth: usize) -> Option<Vec<Undoable>> {
        (0..self.num::<usize>()?)
            .map(|_| self.item(depth + 1))
            .collect()
    }

    /// One entry, `depth` batches down.
    fn item(&mut self, depth: usize) -> Option<Undoable> {
        // A step refers only to a header of its own entry.
        if depth == 0 {
            self.2 = None;
        }
        Some(match self.field()? {
            b"move" => Undoable::Move {
                from: self.path()?,
                to: self.path()?,
                listed: self.num::<u8>()? == 1,
                id: self.id()?,
                left: None,
                link: None,
            },
            b"move-link" => Undoable::Move {
                from: self.path()?,
                to: self.path()?,
                listed: self.num::<u8>()? == 1,
                id: self.id()?,
                left: None,
                link: Some(OsString::from_vec(self.field()?.to_vec()).into()),
            },
            b"move-part" => Undoable::Move {
                from: self.path()?,
                to: self.path()?,
                listed: self.num::<u8>()? == 1,
                id: self.id()?,
                left: Some(self.id()??),
                link: None,
            },
            b"rename" => Undoable::Rename {
                from: self.path()?,
                to: self.path()?,
                id: self.id()?,
            },
            b"trash" => Undoable::Trash(self.trashed()?),
            b"held" => Undoable::Binned {
                old: self.trashed()?,
                at: self.path()?,
            },
            b"merged" => {
                let from = Arc::new(MergedFrom {
                    bin: self.trashed()?,
                    undated: match self.num::<u8>()? {
                        0 => false,
                        1 => true,
                        _ => return None,
                    },
                    mode: self.num()?,
                    modes: (0..self.num::<usize>()?)
                        .map(|_| Some((self.inner()?, self.num()?)))
                        .collect::<Option<_>>()?,
                });
                self.2 = Some(from.clone());
                self.merged(from)?
            }
            b"merged+" => self.merged(self.2.clone()?)?,
            b"copied" => Undoable::Copied(self.path()?, self.landed()?),
            b"extracted" => Undoable::Extracted(self.path()?, self.landed()??),
            b"restored" => Undoable::Restored(self.path()?, self.landed()?),
            b"new" => Undoable::New(self.path()?, self.id()?),
            b"folder" => Undoable::Folder(self.path()?, self.id()??),
            b"turned" => Undoable::Turned {
                path: self.path()?,
                cw: self.num::<u8>()? == 1,
                left: self.num()?,
                dates: Dates {
                    was: (self.num()?, self.num()?),
                    left: (self.num()?, self.num()?),
                },
            },
            b"allowed" => {
                let path = self.path()?;
                let count = self.num::<usize>()?;
                let item = |_| {
                    Some(crate::rights::Moded {
                        rel: self.inside()?,
                        id: self.id()??,
                        group: self.num()?,
                        was: Stand::of(self.num()?)?,
                        left: Stand::of(self.num()?)?,
                    })
                };
                let items = (0..count).map(item).collect::<Option<Vec<_>>>()?.into();
                Undoable::Allowed { path, items }
            }
            b"inzip" => Undoable::InZip {
                zip: self.path()?,
                rewrote: self.rewrote()?,
                wrote: ZipUndo::Added {
                    made: self.num::<u8>()? == 1,
                    added: self.entries()?,
                },
            },
            b"outzip" => Undoable::InZip {
                zip: self.path()?,
                rewrote: self.rewrote()?,
                wrote: ZipUndo::Deleted(crate::zipwrite::Kept {
                    copy: self.copy()?,
                    zip: self.zip_file()?,
                    entries: self.entries()?,
                }),
            },
            b"renzip" => Undoable::InZip {
                zip: self.path()?,
                rewrote: self.rewrote()?,
                wrote: ZipUndo::Renamed {
                    from: self.inner()?,
                    now: self.entries()?,
                },
            },
            b"emptied" => Undoable::Emptied(self.path()?, self.num()?),
            b"batch" if depth < MAX_NESTING => Undoable::Batch(self.items(depth)?),
            b"named" if depth < MAX_NESTING => {
                let label = label_of(self.field()?)?;
                Undoable::Named(label, self.items(depth)?)
            }
            _ => return None,
        })
    }
}

#[cfg(test)]
mod clearings;

#[cfg(test)]
mod tests {
    use super::super::CAP;
    use super::*;
    use std::ffi::OsStr;

    fn two_windows() -> (tempfile::TempDir, SharedUndo, SharedUndo) {
        let t = tempfile::tempdir().unwrap();
        let file = t.path().join("reprise-undo");
        (t, SharedUndo::at(file.clone()), SharedUndo::at(file))
    }

    fn path_of(undo: &Undo) -> PathBuf {
        match undo.steps() {
            [Undoable::Copied(p, _) | Undoable::New(p, _) | Undoable::Rename { to: p, .. }] => {
                p.clone()
            }
            s => panic!("one step: {s:?}"),
        }
    }

    #[test]
    fn two_windows_undo_one_history_newest_first() {
        let (_t, a, b) = two_windows();
        a.push(Undoable::Copied("/a/copy".into(), None));
        b.push(Undoable::Rename {
            from: "/b/old".into(),
            to: "/b/new".into(),
            id: None,
        });
        a.push(Undoable::New("/a/New Folder".into(), None));
        assert_eq!(
            b.label(),
            Some(crate::undo::Label::New),
            "b sees a's latest"
        );

        let order: Vec<PathBuf> =
            std::iter::from_fn(|| a.take().map(|(u, _)| path_of(&u))).collect();
        assert_eq!(
            order,
            ["/a/New Folder", "/b/new", "/a/copy"].map(PathBuf::from)
        );
        assert_eq!(b.label(), None);
    }

    #[test]
    fn a_second_undo_does_nothing_while_one_runs() {
        let (_t, a, b) = two_windows();
        a.push(Undoable::Copied("/x".into(), None));
        b.push(Undoable::Copied("/y".into(), None));
        let (undo, running) = a.take().expect("a takes the newest");
        assert!(b.take().is_none(), "b waits for a's undo");
        assert!(a.take().is_none(), "so does a second Undo in a");
        assert_eq!(
            b.label(),
            Some(crate::undo::Label::Copy),
            "the entry below stays"
        );
        a.put_back(undo, running, 1, None, Reversed::default());
        let (undo, _) = b.take().expect("b's turn");
        assert_eq!(path_of(&undo), Path::new("/x"));
    }

    #[test]
    fn what_an_undo_leaves_goes_below_what_another_window_pushed_since() {
        let (_t, a, b) = two_windows();
        a.push(Undoable::Copied("/x".into(), None));
        let (undo, running) = a.take().unwrap();
        b.push(Undoable::New("/newer".into(), None));
        let left = a
            .put_back(undo, running, 0, None, Reversed::default())
            .expect("a cancel keeps it");
        assert_eq!(path_of(&b.take().unwrap().0), Path::new("/newer"));
        let (undo, _) = b.take_entry(left).expect("ids hold across windows");
        assert_eq!(path_of(&undo), Path::new("/x"));
    }

    #[test]
    fn a_new_session_offers_no_undo_from_the_one_before() {
        let (_t, old, new) = two_windows();
        old.push(Undoable::Copied("/x".into(), None));
        let (undo, running) = old.take().unwrap();
        old.push(Undoable::New("/y".into(), None));
        assert_eq!(new.label(), Some(crate::undo::Label::New));
        new.forget();
        assert_eq!(new.label(), None);
        assert!(new.take().is_none(), "nothing to undo");
        assert_eq!(
            old.put_back(undo, running, 0, None, Reversed::default()),
            None
        );
        new.push(Undoable::Copied("/z".into(), None));
        assert_eq!(paths(&new.seen().stack), [PathBuf::from("/z")]);
    }

    #[test]
    fn a_clear_in_one_window_drops_an_undo_another_has_under_way() {
        let (_t, a, b) = two_windows();
        a.push(Undoable::Copied("/x".into(), None));
        let (undo, running) = a.take().unwrap();
        b.clear();
        assert_eq!(
            a.put_back(undo, running, 0, None, Reversed::default()),
            None
        );
        assert_eq!(b.label(), None);
    }

    #[test]
    fn every_kind_of_entry_reads_back_as_written() {
        let (_t, a, b) = two_windows();
        let odd = PathBuf::from(OsStr::from_bytes(b"/d/caf\xe9\nnew"));
        let bin = |files: &str, deleted| Trashed {
            original: "/a/D".into(),
            name: "D".into(),
            files: format!("/T/files/{files}").into(),
            info: format!("/T/info/{files}.trashinfo").into(),
            deleted,
        };
        let one = Arc::new(MergedFrom {
            bin: bin("D.2", Some(5)),
            undated: true,
            mode: 0o755,
            modes: vec![("sub".into(), 0o2700)],
        });
        let two = Arc::new(MergedFrom {
            bin: bin("D", Some(6)),
            undated: false,
            mode: 0o700,
            modes: Vec::new(),
        });
        let held = Trashed {
            original: "/a/D/sub/caf\u{e9}.txt".into(),
            name: "caf\u{e9}.txt".into(),
            files: "/T/files/caf\u{e9}.txt".into(),
            info: "/T/info/caf\u{e9}.txt.trashinfo".into(),
            deleted: Some(7),
        };
        let merged = |from: &Arc<MergedFrom>, rel: &str, step| Undoable::Merged {
            from: from.clone(),
            rel: rel.into(),
            step,
        };
        let entries = vec![
            Undoable::Move {
                from: "/a/x".into(),
                to: odd.clone(),
                listed: true,
                id: Some((8, u64::MAX)),
                left: Some((8, 9)),
                link: None,
            },
            Undoable::Move {
                from: "/a/ln".into(),
                to: "/b/ln".into(),
                listed: false,
                id: Some((8, 10)),
                left: None,
                link: Some("../caf\u{e9}/x".into()),
            },
            Undoable::Rename {
                from: "/a/y".into(),
                to: "/a/z".into(),
                id: None,
            },
            Undoable::Trash(Trashed {
                original: "/a/t.txt".into(),
                name: "t.txt".into(),
                files: "/T/files/t.txt".into(),
                info: "/T/info/t.txt.trashinfo".into(),
                deleted: Some(-5),
            }),
            Undoable::Emptied("/a/Reports".into(), 0o750),
            Undoable::Named(Label::Sort, vec![Undoable::Emptied("/a/b".into(), 0o700)]),
            Undoable::Batch(vec![
                merged(
                    &one,
                    "sub/caf\u{e9}.txt",
                    MergeStep::Came {
                        landed: None,
                        replaced: Some(held.clone()),
                    },
                ),
                merged(
                    &one,
                    "x",
                    MergeStep::Came {
                        landed: Some(Landed {
                            id: (1, 2),
                            contents: 3,
                        }),
                        replaced: None,
                    },
                ),
                merged(&one, "y", MergeStep::Binned(held)),
                merged(
                    &two,
                    "z",
                    MergeStep::Came {
                        landed: None,
                        replaced: None,
                    },
                ),
                Undoable::Copied(
                    "/a/c".into(),
                    Some(Landed {
                        id: (1, 2),
                        contents: u64::MAX,
                    }),
                ),
                Undoable::New("/a/n".into(), None),
                Undoable::Folder("/a/2024".into(), (1, 2)),
                Undoable::Turned {
                    path: "/a/p.jpg".into(),
                    cw: false,
                    left: u64::MAX,
                    dates: Dates {
                        was: (-1, 2),
                        left: (i64::MAX, 3),
                    },
                },
                Undoable::Allowed {
                    path: "/a/d".into(),
                    items: ["", "in/x.txt"]
                        .map(|rel| crate::rights::Moded {
                            rel: rel.into(),
                            id: (1, u64::MAX),
                            group: 100,
                            was: Stand {
                                mode: 0o640,
                                passed: None,
                            },
                            left: Stand {
                                mode: 0o7757,
                                passed: Some(crate::rights::Passed {
                                    group: 5,
                                    others: 7,
                                }),
                            },
                        })
                        .into(),
                },
                Undoable::Extracted(
                    "/a/e".into(),
                    Landed {
                        id: (3, 4),
                        contents: 5,
                    },
                ),
                Undoable::Restored("/a/r".into(), None),
                Undoable::Restored(
                    "/a/s".into(),
                    Some(Landed {
                        id: (6, 7),
                        contents: 8,
                    }),
                ),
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
                    rewrote: Rewrote {
                        read: file(2),
                        left: file(6),
                    },
                    wrote: ZipUndo::Deleted(crate::zipwrite::Kept {
                        entries: crate::zipwrite::Entries {
                            roots: vec!["docs".into()],
                            count: 3,
                            digest: 9,
                        },
                        copy: a.kept_dir().unwrap().join(".deleted.0123456789abcdef.zip"),
                        zip: file(6),
                    }),
                },
                Undoable::InZip {
                    zip: odd.clone(),
                    rewrote: Rewrote {
                        read: file(2),
                        left: file(6),
                    },
                    wrote: ZipUndo::Renamed {
                        from: "docs/old name".into(),
                        now: crate::zipwrite::Entries {
                            roots: vec!["docs/new name".into()],
                            count: 1,
                            digest: 4,
                        },
                    },
                },
            ]),
        ];
        for u in entries.clone() {
            a.push(u);
        }
        a.clear();
        for u in entries {
            a.push(u);
        }
        b.top(|_, _| ());
        let (read, written) = (b.seen(), a.seen());
        let (read, written) = (&read.stack, &written.stack);
        assert_eq!(
            format!("{:?}", read.entries),
            format!("{:?}", written.entries)
        );
        assert_eq!(
            (read.nonce, read.epoch, read.pushed),
            (written.nonce, 1, 14)
        );
        let Some((_, Undoable::Batch(items))) = read.entries.last() else {
            panic!("the batch last");
        };
        let froms: Vec<&Arc<MergedFrom>> = (items.iter())
            .filter_map(|u| match u {
                Undoable::Merged { from, .. } => Some(from),
                _ => None,
            })
            .collect();
        let [a1, a2, a3, b1] = froms[..] else {
            panic!("four merged steps: {froms:?}");
        };
        assert!(Arc::ptr_eq(a1, a2) && Arc::ptr_eq(a2, a3) && !Arc::ptr_eq(a3, b1));
        let bytes = entry_bytes(read.entries.last().unwrap());
        let headers = bytes.windows(10).filter(|w| w == b"/T/files/D").count();
        assert_eq!(headers, 2, "each merge's bin folder written once");
    }

    #[test]
    fn a_trash_entry_outside_a_bins_files_folder_is_unreadable() {
        let (t, a, _) = two_windows();
        let entry = |files: &str| {
            let fields = [
                "reprise-undo 10",
                "Undo Delete",
                "0:1",
                "-",
                "-",
                "0",
                "1",
                "0",
                "0",
                "1",
                "1",
                "trash",
                "/a/x",
                "x",
                files,
                "-",
                "0",
            ];
            fields.map(|f| format!("{f}\0")).concat()
        };
        let file = t.path().join("reprise-undo");
        std::fs::write(&file, entry("/T/files/x")).unwrap();
        assert!(readable(&a));
        std::fs::write(&file, entry("/home/u/.profile")).unwrap();
        assert!(!readable(&a));
    }

    #[test]
    fn a_history_nested_or_grown_past_what_reprise_writes_is_unreadable() {
        let (t, a, _) = two_windows();
        let nested = |depth: usize| {
            let mut fields = [
                "reprise-undo 10",
                "Undo New",
                "0:1",
                "-",
                "-",
                "0",
                "1",
                "0",
                "0",
                "1",
                "1",
            ]
            .map(String::from)
            .to_vec();
            fields.extend((0..depth).flat_map(|_| ["batch".into(), "1".into()]));
            fields.extend(["new", "/a/x", "-", "0"].map(String::from));
            fields.iter().map(|f| format!("{f}\0")).collect::<String>()
        };
        let file = t.path().join("reprise-undo");
        std::fs::write(&file, nested(MAX_NESTING)).unwrap();
        assert!(readable(&a));
        std::fs::write(&file, nested(100_000)).unwrap();
        assert!(!readable(&a), "refused without recursing that deep");

        let mut big = nested(0).into_bytes();
        big.resize(MAX_SIZE as usize + 1, b'\0');
        std::fs::write(&file, big).unwrap();
        assert!(!readable(&a));
        assert_eq!(
            a.label(),
            Some(crate::undo::Label::New),
            "the label reads the head alone"
        );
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
            Undoable::Rename {
                from: "/a/y".into(),
                to: "/a/z".into(),
                id: None,
            },
            Undoable::Trash(trashed),
            Undoable::Extracted(
                "/a/e".into(),
                Landed {
                    id: (1, 2),
                    contents: 3,
                },
            ),
            Undoable::InZip {
                zip: "/a/z.zip".into(),
                rewrote: Rewrote {
                    read: file(2),
                    left: file(6),
                },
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
                rewrote: Rewrote {
                    read: file(2),
                    left: file(6),
                },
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
                rewrote: Rewrote {
                    read: file(2),
                    left: file(6),
                },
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
                rewrote: Rewrote {
                    read: file(2),
                    left: file(6),
                },
                wrote: ZipUndo::Renamed {
                    from: "c".into(),
                    now: crate::zipwrite::Entries {
                        roots: vec!["d".into()],
                        count: 1,
                        digest: 2,
                    },
                },
            },
            Undoable::Turned {
                path: "/a/p.jpg".into(),
                cw: true,
                left: 4,
                dates: Dates {
                    was: (1, 2),
                    left: (3, 4),
                },
            },
            Undoable::Copied("/a/c".into(), None),
            Undoable::New("/a/n".into(), None),
        ];
        assert_eq!(b.label(), None);
        for u in kinds {
            let label = u.label();
            a.push(u);
            assert_eq!(b.label(), label, "the head names {label:?}");
        }
        a.take().unwrap();
        assert_eq!(
            b.label(),
            Some(crate::undo::Label::Copy),
            "a take rewrites the head"
        );
        std::fs::write(t.path().join("reprise-undo"), b"reprise-undo 4\0Undo New\0").unwrap();
        assert_eq!(b.label(), None, "an older history's head is not read");
    }

    #[test]
    fn an_undo_from_before_the_history_started_over_reaches_nothing_in_it() {
        let (t, a, b) = two_windows();
        a.push(Undoable::Copied("/old".into(), None));
        let (undo, running) = a.take().unwrap();
        let asked = a
            .put_back(undo, running, 0, None, Reversed::default())
            .expect("a cancel keeps it");
        for n in 0..=CAP {
            a.push(Undoable::Copied(format!("/c{n}").into(), None));
        }
        let (under_way, running) = a.take().unwrap();

        std::fs::write(t.path().join("reprise-undo"), b"garbage").unwrap();
        b.push(Undoable::Copied("/new".into(), None));
        assert_eq!(
            a.put_back(under_way, running, 0, None, Reversed::default()),
            None
        );
        assert!(
            b.take_entry(asked).is_none(),
            "the old id names no new entry"
        );
        assert_eq!(b.label(), Some(crate::undo::Label::Copy));
    }

    fn locked(t: &tempfile::TempDir) -> Locked {
        hold(&t.path().join("reprise-undo.lock"), None).unwrap()
    }

    fn until(what: &str, done: impl Fn() -> bool) {
        let start = Instant::now();
        while !done() {
            assert!(start.elapsed() < Duration::from_secs(10), "{what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn a_take_the_lock_keeps_out_does_nothing_and_leaves_the_entry() {
        let (t, a, b) = two_windows();
        a.push(Undoable::Copied("/x".into(), None));
        let lock = locked(&t);
        assert!(a.take().is_none());
        b.push(Undoable::Copied("/dropped".into(), None));
        drop(lock);
        assert_eq!(path_of(&a.take().unwrap().0), Path::new("/x"));
        assert!(b.take().is_none(), "nothing left: the push was dropped");
    }

    #[test]
    fn a_clear_the_lock_keeps_out_lands_once_it_is_free_and_no_undo_reaches_past_it_meanwhile() {
        let (t, a, b) = two_windows();
        a.push(Undoable::Copied("/x".into(), None));
        let lock = locked(&t);
        b.clear();
        drop(lock);
        assert!(a.take().is_none(), "the retry holds every Undo off");
        until("the clear lands", || a.label().is_none());
        assert!(a.take().is_none());
    }

    #[test]
    fn a_clear_and_push_the_lock_keeps_out_lands_whole_once_it_is_free() {
        let (t, a, b) = two_windows();
        a.push(Undoable::Copied("/old".into(), None));
        let lock = locked(&t);
        b.clear_then_push(vec![Undoable::Copied("/new".into(), None)]);
        drop(lock);
        b.settle();
        assert_eq!(path_of(&a.take().unwrap().0), Path::new("/new"));
        assert!(a.take().is_none(), "nothing from before the clear");
    }

    #[test]
    fn an_erase_the_lock_keeps_out_drops_its_entries_once_it_is_free() {
        let (t, a, b) = two_windows();
        a.push(Undoable::Copied("/x".into(), None));
        let lock = locked(&t);
        b.forget_erased(&["/x".into()]);
        drop(lock);
        assert!(a.take().is_none(), "the retry holds every Undo off");
        until("the forget lands", || a.label().is_none());
    }

    #[test]
    fn a_put_back_the_lock_keeps_out_lands_before_the_next_undo_starts() {
        let (t, a, b) = two_windows();
        a.push(Undoable::Copied("/x".into(), None));
        let (undo, running) = a.take().unwrap();
        let lock = locked(&t);
        assert_eq!(
            a.put_back(undo, running, 0, None, Reversed::default()),
            None
        );
        assert!(a.retrying());
        drop(lock);
        assert!(b.take().is_none(), "the retry holds the undo's hold");
        a.clone().settle();
        assert!(!a.retrying());
        assert_eq!(path_of(&b.take().unwrap().0), Path::new("/x"));
    }

    #[test]
    fn an_undo_that_cannot_open_its_hold_does_nothing() {
        let (t, a, _) = two_windows();
        a.push(Undoable::Copied("/x".into(), None));
        std::fs::create_dir(t.path().join("reprise-undo.run")).unwrap();
        assert!(a.take().is_none());
        assert_eq!(a.label(), Some(crate::undo::Label::Copy));
    }

    #[test]
    fn an_unreadable_history_starts_over() {
        let (t, a, _) = two_windows();
        std::fs::write(t.path().join("reprise-undo"), b"reprise-undo 5\0-\0-\0x\0").unwrap();
        assert_eq!(a.label(), None);
        a.push(Undoable::Copied("/x".into(), None));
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
            id: super::super::file_id(&to),
        });
        let (undo, running) = a.take().unwrap();
        let (done, error, reversed) = undo.reverse(None, false);
        a.put_back(undo, running, done, error.as_ref(), reversed);
        assert!(from.exists());

        let (head, redo) = b.heads();
        let (id, label) = redo.expect("b reads the Redo list's head");
        assert_eq!((head, label), (None, crate::undo::Label::Rename));
        let (redo, running) = b.take_redo(id).expect("the Redo entry");
        assert!(redo.redoing());
        assert!(a.take_redo(id).is_none(), "taken once");
        let (done, error, reversed) = redo.reverse(None, false);
        b.put_back(redo, running, done, error.as_ref(), reversed);
        assert!(to.exists());
        assert_eq!(a.heads().1, None);
        assert_eq!(
            a.label(),
            Some(crate::undo::Label::Rename),
            "the redone rename undoes again"
        );
    }

    #[test]
    fn the_head_names_the_top_entrys_id_beside_its_label() {
        let (_t, a, b) = two_windows();
        assert_eq!(b.head(), None);
        a.push(Undoable::Copied("/x".into(), None));
        a.push(Undoable::New("/y".into(), None));
        let top = a.top(|id, _| id);
        assert_eq!(b.head(), top.map(|id| (id, crate::undo::Label::New)));
        let (undo, _) = b
            .take_entry(top.unwrap())
            .expect("the head's id takes its entry");
        assert_eq!(path_of(&undo), Path::new("/y"));
        assert_eq!(b.head(), a.top(|id, _| (id, crate::undo::Label::Copy)));
    }

    fn copied(p: &str) -> Undoable {
        Undoable::Copied(p.into(), None)
    }

    fn paths(s: &UndoStack) -> Vec<PathBuf> {
        (s.entries.iter())
            .map(|(_, u)| match u {
                Undoable::Copied(p, _) => p.clone(),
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
            (0..100).map(|n| copied(&format!("/big/{n}"))).collect(),
        ));
        stack.push(copied("/new"));
        let one = entry_bytes(&stack.entries[0]).len() as u64;
        let max = 2 * HEAD + 2 * one + one / 2;

        let data = encode(&mut stack, max);
        assert!(data.len() as u64 <= max, "{} bytes", data.len());
        let read = decode(&data, None).expect("readable");
        assert_eq!(paths(&read), ["/new"].map(PathBuf::from));
        assert_eq!(
            paths(&stack),
            paths(&read),
            "the history keeps what it wrote"
        );
        assert_eq!(
            head_of(&data).0,
            Some((stack.entries[0].0, crate::undo::Label::Copy))
        );
    }

    #[test]
    fn each_label_reads_back_from_the_field_the_history_has_always_held() {
        let fields = Label::ALL.map(label_field);
        let held: [&[u8]; 11] = [
            b"Undo Move",
            b"Undo Rename",
            b"Undo Delete",
            b"Undo Copy",
            b"Undo Extract",
            b"Undo New",
            b"Undo Restore",
            b"Undo Rotate",
            b"Undo Rights",
            b"Undo Shortcut",
            b"Undo Sort",
        ];
        assert_eq!(fields, held);
        for label in Label::ALL {
            assert_eq!(label_of(label_field(label)), Some(label));
        }
    }

    #[test]
    fn held_while_an_undo_runs_in_any_window() {
        let (_t, a, b) = two_windows();
        a.push(copied("/x"));
        assert_eq!(b.held(), None);
        let (undo, running) = a.take().unwrap();
        assert_eq!((a.held(), b.held()), (Some(Hold::Undo), Some(Hold::Undo)));
        a.put_back(undo, running, 1, None, Reversed::default());
        assert_eq!(b.held(), None, "every hold is let go");
    }

    #[test]
    fn no_undo_or_redo_is_taken_until_the_last_rotate_ends() {
        let (_t, a, b) = two_windows();
        a.push(copied("/x"));
        let turning = [&a, &b].map(|w| w.hold_for_rotate().expect("held"));
        assert_eq!(
            (a.held(), b.held()),
            (Some(Hold::Rotate), Some(Hold::Rotate))
        );
        assert!(b.take().is_none(), "the entry below stays");
        let [first, last] = turning;
        drop(first);
        assert!(b.take().is_none(), "the other Rotate still runs");
        drop(last);
        assert_eq!(b.held(), None);
        assert!(b.take().is_some());
    }

    /// A forked child sharing every open file of the test, paused till dropped, which kills and
    /// reaps it even when the test panics.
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

    /// A Recycle Bin at its limit with `older`, the oldest, which nothing needs.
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
            let full = FullBin {
                dir: dir.into(),
                bins,
                limit,
            };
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

        fn names(&self) -> Vec<String> {
            let files = std::fs::read_dir(self.dir.join("Trash/files")).unwrap();
            let mut all: Vec<_> = files
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect();
            all.sort();
            all
        }
    }

    /// The history names neither what the undo sent to the bin nor what the put did until each has
    /// ended.
    #[test]
    fn of_a_put_and_an_undo_at_once_the_last_makes_room_in_the_bin() {
        for put_ends_first in [true, false] {
            let (t, a, b) = two_windows();
            let bin = FullBin::new(t.path());
            let copy = bin.file("copy");
            a.push(Undoable::Copied(copy.clone(), crate::undo::landed(&copy)));
            let mut put = b.hold_bins();
            let (undo, running) = a.take().unwrap();
            let (done, error, reversed) = undo.reverse(Some(&bin.bins), false);
            assert!(error.is_none(), "{error:?}");
            let undone = reversed.filled();
            let replaced = bin.trash("replaced");
            put.add([replaced.files.clone()]);
            let end_put = || {
                b.push(Undoable::Trash(replaced));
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
                // The put is a new action, so there is no Redo that needs the copy.
                assert_eq!(bin.names(), ["replaced"]);
            }
        }
    }

    /// The Delete asks nobody and waits for nobody: the bin is over its limit until the undo ended.
    #[test]
    fn a_delete_takes_nothing_from_the_bin_that_a_running_undo_is_to_put_back() {
        let (t, a, b) = two_windows();
        let mut bin = FullBin::new(t.path());
        bin.bins.history = b.clone();
        let old = crate::trash::trashed(&t.path().join("Trash/files/older")).unwrap();
        a.push(Undoable::Trash(old));
        let (undo, running) = a.take().unwrap();
        let (deleted, purged) = bin.bins.trash(&bin.file("deleted")).unwrap();
        assert!(purged.is_empty(), "{purged:?}");
        assert_eq!(bin.names(), ["deleted", "older"]);
        bin.bins.trash(&bin.file("next")).unwrap();
        let (done, error, reversed) = undo.reverse(Some(&bin.bins), false);
        assert!(error.is_none(), "{error:?}");
        assert!(t.path().join("older").exists());
        b.push(Undoable::Trash(deleted));
        let undone = reversed.filled();
        a.put_back(undo, running, done, None, reversed);
        assert_eq!(bin.names(), ["deleted", "next"]);
        a.make_room(&bin.bins, undone);
        assert_eq!(
            bin.names(),
            ["deleted", "next"],
            "the history needs the oldest"
        );
        let (_, purged) = bin.bins.trash(&bin.file("last")).unwrap();
        assert_eq!(purged.len(), 2);
        assert_eq!(
            bin.names(),
            ["last"],
            "a Delete that runs alone makes its room"
        );
        assert_eq!(b.label(), None, "and what it took leaves the history");
    }

    /// The entry of the Delete comes into the history only at its end, after the put beside it has
    /// ended.
    #[test]
    fn a_put_that_ends_beside_a_delete_takes_nothing_that_the_delete_sent_to_the_bin() {
        let (t, a, b) = two_windows();
        let bin = FullBin::new(t.path());
        let mut delete = b.hold_bins();
        let deleted = bin.trash("deleted");
        delete.deleted(&deleted.files);
        let mut put = a.hold_bins();
        let replaced = bin.trash("replaced");
        put.add([replaced.files.clone()]);
        a.push(Undoable::Trash(replaced));
        a.make_room(&bin.bins, put);
        assert_eq!(bin.names(), ["deleted", "older", "replaced"]);
        b.push(Undoable::Trash(deleted));
        // Killed at this point, as its hold goes and nothing else happens.
        drop(delete);
        a.make_all_room(&bin.bins, Filled::default());
        assert_eq!(
            bin.names(),
            ["deleted", "replaced"],
            "the bin was on the list"
        );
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
        bin.bins.trash(&bin.file("deleted")).unwrap();
        assert_eq!(bin.names(), ["deleted", "older"], "the child still runs");
        drop(child);
        // A child that another test forked meanwhile may hold the lock a little longer.
        until("the next job makes the room that waited", || {
            a.make_all_room(&bin.bins, Filled::default());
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
        let mut put = a.hold_bins();
        put.add([replaced.files.clone()]);
        a.push(Undoable::Trash(replaced));
        a.make_room(&bin.bins, put);
        assert_eq!(bin.names(), ["older", "replaced"], "the child still runs");
        drop(child);
        // A child that another test forked meanwhile may hold the lock a little longer.
        until("the next job makes the room that waited", || {
            a.make_all_room(&bin.bins, Filled::default());
            bin.names() == ["replaced"]
        });
    }

    #[test]
    fn a_bin_whose_drive_tells_no_size_keeps_everything() {
        let (t, a, _) = two_windows();
        let bin = FullBin::new(t.path());
        let mut put = a.hold_bins();
        put.add([bin.trash("replaced").files]);
        crate::bincap::SIZE_UNREAD.set(true);
        a.make_room(&bin.bins, put);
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
        assert_eq!(held, None, "the hold is free while the child waits");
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
        assert!(
            a.take().is_some(),
            "a held() probe does not turn an Undo away"
        );
        release.join().unwrap();
    }

    #[test]
    fn a_take_facing_a_held_run_file_gives_up_after_its_patience() {
        let (t, a, _) = two_windows();
        assert_eq!(a.take_patience, TAKE_PATIENCE);
        a.push(copied("/x"));
        let _run = hold(&t.path().join("reprise-undo.run"), None).unwrap();
        let start = Instant::now();
        assert!(a.take().is_none(), "no Undo while another holds the run");
        let waited = start.elapsed();
        assert!(
            (TAKE_PATIENCE..Duration::from_secs(5)).contains(&waited),
            "the take waits {TAKE_PATIENCE:?} and returns, not {waited:?}"
        );
    }

    #[test]
    fn a_clear_the_lock_keeps_out_holds_undo_off_from_the_moment_a_running_undo_ends() {
        let (t, a, b) = two_windows();
        a.push(copied("/x"));
        a.push(copied("/y"));
        let (_undo, running) = a.take().unwrap();
        let lock = locked(&t);
        b.clear();
        assert_eq!(
            a.held(),
            Some(Hold::Clear),
            "the clear waits behind the undo"
        );
        drop(running);
        drop(lock);
        assert_eq!(a.held(), Some(Hold::Clear));
        assert!(a.take().is_none(), "no Undo reaches past the clear");
        until("the clear lands", || a.label().is_none());
        b.clone().settle();
        assert_eq!(a.held(), None, "every hold is let go");
    }

    #[test]
    fn two_clears_the_lock_keeps_out_hold_undo_off_till_the_last_one_ends() {
        let (t, a, mut b) = two_windows();
        b.retry_for = Duration::from_millis(300);
        let c = SharedUndo::at(t.path().join("reprise-undo"));
        a.push(copied("/x"));
        let lock = locked(&t);
        b.clear();
        c.clear();
        assert_eq!(a.held(), Some(Hold::Clear));
        b.clone().settle();
        assert_eq!(
            a.held(),
            Some(Hold::Clear),
            "the second clear still waits after the first gives up"
        );
        drop(lock);
        c.clone().settle();
        assert_eq!(a.held(), None, "every hold is let go");
        assert_eq!(a.label(), None);
    }

    #[test]
    fn a_clear_the_lock_keeps_out_holds_undo_off_as_a_clear() {
        let (t, a, b) = two_windows();
        a.push(copied("/x"));
        let lock = locked(&t);
        b.clear();
        assert_eq!(a.held(), Some(Hold::Clear));
        drop(lock);
        b.clone().settle();
        assert_eq!(a.held(), None, "every hold is let go");
        assert_eq!(a.label(), None);
    }

    #[test]
    fn a_clear_the_lock_keeps_out_waits_for_an_undo_running_past_its_retry_time_and_lands() {
        let (t, a, mut b) = two_windows();
        b.retry_for = Duration::from_millis(300);
        a.push(copied("/x"));
        a.push(copied("/y"));
        let (_undo, running) = a.take().unwrap();
        let lock = locked(&t);
        b.clear();
        drop(lock);
        std::thread::sleep(3 * b.retry_for);
        assert!(b.retrying(), "the clear waits for the undo");
        drop(running);
        b.clone().settle();
        assert_eq!(a.label(), None, "the clear landed");
    }

    /// The `n`th file of a chain of rewrites of a zip.
    fn file(n: u64) -> ZipFile {
        ZipFile {
            dev: 1,
            ino: n,
            len: 7,
            mtime: (1_700_000_000, 5),
        }
    }

    /// A Delete in the zip `zip` of `a.txt`, its copy `n` made in `undo`'s folder, the `n`th of a
    /// chain of rewrites of that zip.
    fn deleted_in(undo: &SharedUndo, zip: &Path, n: u8) -> (Undoable, PathBuf) {
        let dir = undo.kept_dir().unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        let copy = dir.join(format!(".deleted.{n:016x}.zip"));
        std::fs::write(&copy, "copy").unwrap();
        let kept = crate::zipwrite::Kept {
            entries: Entries {
                roots: vec!["a.txt".into()],
                count: 1,
                digest: 1,
            },
            copy: copy.clone(),
            zip: file(u64::from(n) + 1),
        };
        let u = Undoable::InZip {
            zip: zip.to_path_buf(),
            rewrote: Rewrote {
                read: file(u64::from(n)),
                left: kept.zip,
            },
            wrote: ZipUndo::Deleted(kept),
        };
        (u, copy)
    }

    #[test]
    fn a_push_owning_a_copy_the_history_already_names_adds_no_second_entry() {
        let (t, a, b) = two_windows();
        let (u, copy) = deleted_in(&a, &t.path().join("a.zip"), 1);
        assert!(a.push_owned(u.clone(), || {}));
        assert!(
            a.push_owned(u, || {}),
            "as a retry after a save that landed"
        );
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
        assert!(
            copy.exists(),
            "an erase that reaches no entry keeps the copy"
        );
        b.forget_erased(&[t.path().join("Proj2/docs.zip")]);
        assert!(!copy.exists(), "the dropped Delete's copy goes with it");
        assert_eq!(
            a.label(),
            Some(crate::undo::Label::Rename),
            "the newer rename stays"
        );
    }

    #[test]
    fn a_copy_goes_when_a_clear_or_the_cap_drops_its_entry_and_with_nothing_else() {
        let (t, a, b) = two_windows();
        let zip = t.path().join("a.zip");
        let (u, first) = deleted_in(&a, &zip, 1);
        a.push(u);
        b.push(copied("/x"));
        b.retain_non_trash();
        assert!(
            first.exists(),
            "an edit that keeps the entry keeps the copy"
        );
        b.clear();
        assert!(!first.exists(), "a clear removes the copy");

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
        assert!(
            a.put_back(undo, running, 0, Some(&error), Reversed::default())
                .is_some()
        );
        assert_eq!(
            b.label(),
            Some(crate::undo::Label::Delete),
            "the entry stays to try again"
        );
        assert!(copy.exists());

        let (undo, running) = a.take().unwrap();
        b.clear();
        assert_eq!(
            a.put_back(undo, running, 0, Some(&error), Reversed::default()),
            None
        );
        assert!(
            !copy.exists(),
            "an entry a clear left no room for takes its copy with it"
        );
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
            let (undo, running) = a.take().unwrap();
            let left = a.put_back(undo, running, 0, Some(&error), Reversed::default());
            assert!(left.is_some(), "{why}: the entry goes back");
            assert_eq!(b.label(), Some(crate::undo::Label::Delete), "{why}");
            assert!(copy.is_file(), "{why}: the copy stays with its entry");
        }

        let (t, a, b) = two_windows();
        let (u, copy) = deleted_in(&a, &t.path().join("a.zip"), 1);
        a.push(u);
        let (undo, running) = a.take().unwrap();
        std::fs::remove_file(&copy).unwrap();
        let left = a.put_back(undo, running, 0, Some(&other()), Reversed::default());
        assert_eq!(
            left, None,
            "a Delete whose copy is gone can never be undone"
        );
        assert_eq!(b.label(), None);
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
        assert!(!named.exists(), "the copies go with the history");
        assert!(held.exists(), "a copy an undo holds stays");
        assert!(other.exists() && theirs.exists(), "nothing else goes");
    }

    #[test]
    fn a_history_reads_a_copy_only_by_its_name_in_its_own_folder() {
        let (t, a, b) = two_windows();
        let (u, copy) = deleted_in(&a, &t.path().join("a.zip"), 1);
        a.push(u);
        let kept = |s: &SharedUndo| {
            s.top(|_, u| match u {
                Undoable::InZip {
                    wrote: ZipUndo::Deleted(k),
                    ..
                } => k.copy.clone(),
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
        assert_eq!(
            kept(&b),
            None,
            "a history naming any other file is unreadable"
        );
    }

    #[test]
    fn writes_recorded_in_a_zip_move_on_only_the_deletes_there_expecting_the_file_they_read() {
        let (t, a, b) = two_windows();
        let (zip, other) = (t.path().join("a.zip"), t.path().join("b.zip"));
        let zip_of = |s: &SharedUndo| {
            s.read(|s| {
                (s.entries.iter())
                    .filter_map(|(_, u)| match u {
                        Undoable::InZip {
                            wrote: ZipUndo::Deleted(k),
                            ..
                        } => Some(k.zip),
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
                now: Entries {
                    roots: vec!["y".into()],
                    count: 1,
                    digest: 1,
                },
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
        assert_eq!(
            zip_of(&b),
            [file(3), file(3)],
            "a write of its file moves it on"
        );
        a.push(renamed(&zip, file(4), file(5)));
        a.push(renamed(&zip, file(3), file(4)));
        assert_eq!(
            zip_of(&b),
            [file(5), file(5)],
            "two writes pushed out of their order carry them along"
        );
    }
}
