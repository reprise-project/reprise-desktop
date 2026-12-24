//! File operations off the caller's thread. A [`PutJob`] runs a batch of [`ops::put_in`] calls on
//! its own thread, reports each item as it lands and counts its progress ([`crate::progress`]);
//! cancel stops it inside a file; one stuck for
//! [`ACTION_DEADLINE`](crate::deadline::ACTION_DEADLINE) fails as not responding.
//! A photo and the files that go with it ([`PutItem::with`]) are one unit: planned under one stem
//! before the photo moves, and once it has moved each of them lands too or is told of
//! ([`PutEvent::Apart`]), also past a cancel. Of a photo whose folder holds the same one already
//! only the files not there move ([`With::There`]), the first of them in the photo's place.
//! The host polls from its loop, and quits only once the job [`PutJob::settled`]. A stuck call
//! that returns after the give-up takes back what it did where it can; an item that landed
//! anyway comes through [`PutJob::late`].

#[cfg(test)]
use crate::deadline::ACTION_DEADLINE;
use crate::ops::{self, DropOp};
use crate::progress::{self, Cause, Clock, Decision, Meter, Phase, Snapshot, Totals, drive_of};
use crate::replace::{Replacing, Same};
use crate::trash::Bins;
use crate::undo::{Filled, SharedUndo, Undoable};
use reprisebus::mutex::lock;
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

pub type ShortcutText = Box<dyn Fn(&str) -> Option<String> + Send>;

pub struct PutItem {
    pub src: PathBuf,
    pub display_name: String,
    pub is_app: bool,
    /// What a program's launcher (`is_app`) tags its names with ([`crate::apps::with_tell`]).
    pub tell: Option<String>,
    pub op: DropOp,
    pub shortcut: ShortcutText,
    pub replace: Option<crate::replace::Replacing>,
    /// The folder of the put's folder the item goes into in its place, made when it is missing.
    pub sub: Option<String>,
    /// What this moved file goes with. The files of a photo go into the same folder, one right
    /// after the other.
    pub with: Option<With>,
}

/// How the files of a photo go together.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum With {
    /// It goes with the photo that has this `src`, or with that photo's raw file, and comes after
    /// it. Its name starts with the photo's up to the extension.
    Photo(PathBuf),
    /// The first file that moves of a photo some files of which, these, were left out as the ones
    /// there hold the same contents. The files that move go beside those, under their own names.
    There(Vec<PathBuf>),
}

impl PutItem {
    /// Whether it goes with an item before it.
    pub fn goes_along(&self) -> bool {
        matches!(self.with, Some(With::Photo(_)))
    }

    /// The folder it goes into in a put into `dir`.
    pub fn folder(&self, dir: &Path) -> PathBuf {
        self.sub
            .as_ref()
            .map_or_else(|| dir.into(), |s| dir.join(s))
    }
}

/// What a [`PutJob`] puts.
pub struct Batch {
    pub items: Vec<PutItem>,
    /// Files left out as the ones there hold the same contents: at its end the job tells of each
    /// that is no longer so ([`PutEvent::Differs`]).
    pub same: Vec<Same>,
    /// Where the files the items replace go.
    pub bins: Option<Bins>,
    /// Where the host records what the put did. Until it has, nothing in `bins` makes room
    /// ([`PutJob::filled`]).
    pub history: Option<SharedUndo>,
}

impl From<Vec<PutItem>> for Batch {
    fn from(items: Vec<PutItem>) -> Batch {
        Batch {
            items,
            same: Vec::new(),
            bins: None,
            history: None,
        }
    }
}

#[derive(Debug)]
pub enum PutEvent {
    /// The put made this folder of its own for [`PutItem::sub`]: comes before the first item that
    /// landed there.
    Made {
        sub: String,
        id: crate::undo::FileId,
    },
    /// `id` is the landed item's [`crate::undo::file_id`], and `copied` a copy's
    /// [`crate::undo::landed`], or a move's whose source stayed whole ([`ops::Stayed::Whole`]). `left`
    /// is what a copy left out or a move left where it was. `landed` is its path under the put's
    /// folder, its name alone but for a [`PutItem::sub`]. `over` is what a landing that `replaced` an
    /// item went over. A move `overtaken` since (another client removed or saved over it) has nothing
    /// of its own to undo.
    Landed {
        index: usize,
        landed: OsString,
        id: Option<crate::undo::FileId>,
        copied: Option<crate::undo::Landed>,
        replaced: bool,
        overtaken: bool,
        unlisted: bool,
        left: ops::LeftOut,
        over: ops::Over,
        /// What a moved link said before it got a new text, for its Undo.
        relinked: Option<PathBuf>,
    },
    /// `merged`: a folder merge had merged part of the item before the error, and that part stays.
    /// What it did comes before, as [`PutEvent::Did`]. `inside`: a later event names what the
    /// question is about if it stays: an entry in the item in the item's [`ops::LeftOut`], a file of
    /// a photo that moved in its [`PutEvent::Apart`].
    Failed {
        index: usize,
        error: ops::PutError,
        merged: bool,
        inside: bool,
    },
    /// What an item that failed or was cancelled did all the same: the part of a merge, or the file
    /// it was to replace, which could not come back from the bin.
    Did(ops::Over),
    /// The item at `path` changed after its Yes at the replace prompt, so it stays and the one
    /// coming in is beside it as `name`. Comes after that one's [`PutEvent::Landed`]. Not
    /// `changed`: it stays as another file of its photo found its own name held by something new or
    /// changed, and they all share a number.
    Beside {
        path: PathBuf,
        name: OsString,
        changed: bool,
    },
    /// The item at `path` that was to be replaced is still there, beside its own name as `name`, as
    /// another file holds that by now ([`ops::Over::kept`]).
    OldBeside {
        path: PathBuf,
        name: OsString,
    },
    /// The file `index` goes with a photo that moved or is there already ([`PutItem::with`]) but is
    /// not beside it under the photo's name.
    Apart {
        index: usize,
        how: Apart,
    },
    /// `src`, of a [`With::There`], stays where it was, and the first of the files that go beside
    /// the one there landed.
    StaysSame {
        src: PathBuf,
    },
    /// `src` of [`Batch::same`] and the file holding its name no longer have the same contents, or
    /// that could not be found out.
    Differs {
        src: PathBuf,
    },
    /// The files of [`Batch::same`] were not all looked at again, as one stopped answering. Comes
    /// just before [`PutEvent::Finished`].
    Unchecked,
    /// The drive did not confirm writing what landed: a flush of it failed or stopped answering.
    /// Comes after the last item's event.
    Unflushed {
        error: ops::PutError,
    },
    /// Hidden parts of failed items that could not be removed, as their drive went away. Comes before
    /// [`PutEvent::Finished`], or late.
    Unfinished {
        paths: Vec<PathBuf>,
    },
    /// The drive or server refused copies the dates of what they are copies of. Comes before
    /// [`PutEvent::Finished`].
    Undated,
    Finished,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Apart {
    /// It stays where it was, for this reason.
    Stays(String),
    /// It landed as this path under the put's folder, as something took its name, or that of the raw
    /// file it holds the edits of, once the photo had moved. Comes after its [`PutEvent::Landed`].
    Renamed(OsString),
}

pub struct PutJob {
    events: Receiver<PutEvent>,
    meter: Arc<Meter>,
    finished: bool,
    settled: Arc<AtomicBool>,
    landed: Vec<usize>,
    /// The items in the order they are put, set before the first is ([`ops::links::turns`]).
    order: Arc<OnceLock<Vec<usize>>>,
    /// Set while a put that may replace files runs, and until the host takes it.
    filled: Arc<Mutex<Option<Filled>>>,
}

#[cfg(test)]
thread_local! {
    /// Tests: whether puts and move flushes on this thread treat their target as a drive
    /// ([`flushes_at_end`]), in place of the mount table.
    pub(crate) static ONTO_A_DRIVE: std::cell::Cell<Option<bool>> =
        const { std::cell::Cell::new(None) };
}

/// Whether a put into `dir` ends with a `syncfs`, and a folder moved into it is flushed with one
/// ([`ops::sync_landed`]): only on a drive. On an internal disk it would also wait for every other
/// writer's data, so writeback takes it, as in [`Meter::wrote_file`].
pub(crate) fn flushes_at_end(dir: &std::fs::File) -> bool {
    #[cfg(test)]
    if let Some(drive) = ONTO_A_DRIVE.get() {
        return drive;
    }
    ops::on_a_drive(dir)
}

/// `dir` opened for a put's closing `syncfs`. A folder that cannot be read lends the nearest
/// readable folder above it on the same file system: `syncfs` flushes the whole file system.
pub(crate) fn open_for_flush(dir: &Path) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::MetadataExt;
    let e = match std::fs::File::open(dir) {
        Ok(d) => return Ok(d),
        Err(e) => e,
    };
    let Ok(dev) = std::fs::metadata(dir).map(|m| m.dev()) else {
        return Err(e);
    };
    (dir.ancestors().skip(1))
        .take_while(|a| std::fs::metadata(a).is_ok_and(|m| m.dev() == dev))
        .find_map(|a| std::fs::File::open(a).ok())
        .ok_or(e)
}

/// A put's closing flush of `dir`'s drive through `opened` ([`open_for_flush`] before the put's
/// first write): `syncfs` reports only the errors met since its descriptor was opened. Returns the
/// first error any of the put's flushes met. A drive with no descriptor to flush counts as failed.
pub(crate) fn flush_at_end(
    m: &Meter,
    dir: &Path,
    opened: std::io::Result<std::fs::File>,
    wake: &dyn Fn(),
) -> Option<ops::PutError> {
    let on_drive = match &opened {
        Ok(d) => flushes_at_end(d),
        Err(_) => {
            use std::os::unix::fs::OpenOptionsExt;
            let path = std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_PATH)
                .open(dir);
            path.is_ok_and(|p| flushes_at_end(&p))
        }
    };
    if on_drive {
        m.set_phase(Phase::Finishing);
        wake();
        let r = m.flush_wait(|| {
            m.join_flush();
            opened.and_then(|d| progress::sync_fs(&d))
        });
        m.flushed(r);
    }
    m.flush_error().map(ops::PutError::Io)
}

/// Marks the put's thread returned and wakes the host, on every way out of the thread.
struct Settle<W: Fn()> {
    settled: Arc<AtomicBool>,
    wake: Arc<W>,
}

impl<W: Fn()> Drop for Settle<W> {
    fn drop(&mut self) {
        self.settled.store(true, Ordering::Release);
        (*self.wake)();
    }
}

/// What of `src`, put over an item as `over` says, landed numbered beside one that had changed by
/// then: each by its path in the put's folder, with the name it got.
fn numbered_past(
    over: &crate::replace::Replacing,
    src: &Path,
    landing: &ops::Landing,
) -> Vec<(PathBuf, OsString)> {
    let name = Path::new(src.file_name().unwrap_or_default());
    if !landing.replaced && !landing.overtaken && landing.name != name.as_os_str() {
        return vec![(name.into(), landing.name.clone())];
    }
    (landing.elsewhere.iter())
        .filter(|(under, _)| !over.beside.contains(*under))
        .filter_map(|(under, at)| Some((name.join(under), at.clone()?)))
        .collect()
}

impl PutJob {
    /// [`Self::start_asking`] that ends with the first item that fails, within [`ACTION_DEADLINE`].
    #[cfg(test)]
    pub(crate) fn start(
        items: Vec<PutItem>,
        dir: PathBuf,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> PutJob {
        let meter = Arc::default();
        Self::start_until(items, dir, meter, ACTION_DEADLINE, Clock::Real, wake)
    }

    /// Fails after `deadline` without headway, and holds a failed item for the host's [`Decision`]
    /// ([`Meter::decide`]).
    pub fn start_asking(
        batch: impl Into<Batch>,
        dir: PathBuf,
        deadline: Duration,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> PutJob {
        let meter = Arc::new(Meter::default());
        meter.ask_on_failure();
        Self::start_until(batch, dir, meter, deadline, Clock::Real, wake)
    }

    /// Counts on `meter` and fails after `deadline` of `clock` without headway, so a test can pause
    /// it before the thread runs or hold the time.
    fn start_until(
        batch: impl Into<Batch>,
        dir: PathBuf,
        meter: Arc<Meter>,
        deadline: Duration,
        clock: Clock,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> PutJob {
        let Batch {
            items,
            same,
            bins,
            history,
        } = batch.into();
        let order = Arc::new(OnceLock::new());
        let turn_order = order.clone();
        let (tx, events) = mpsc::channel();
        let wake = Arc::new(wake);
        let ended = Arc::new(AtomicBool::new(false));
        let failures = Arc::new(Failures {
            tx: tx.clone(),
            ended: ended.clone(),
            give_up: Arc::default(),
        });
        let (watch_tx, watch_wake, give_up) = (tx.clone(), wake.clone(), failures.give_up.clone());
        // Whether what runs is the closing look at `same`.
        let checking = Arc::new(AtomicBool::new(false));
        let watch_checking = checking.clone();
        // The files still to follow a photo that landed.
        let following: Arc<Mutex<Vec<usize>>> = Arc::default();
        let watch_following = following.clone();
        progress::watch(&meter, &ended, deadline, clock, "put", move |m| {
            let mut give_up = give_up.lock().unwrap_or_else(PoisonError::into_inner);
            let error = ops::PutError::NotResponding;
            let _ = watch_tx.send(match m.phase() {
                _ if watch_checking.load(Ordering::Acquire) => PutEvent::Unchecked,
                Phase::Finishing => PutEvent::Unflushed { error },
                _ => PutEvent::Failed {
                    index: m.at(),
                    error,
                    merged: give_up.merged,
                    inside: false,
                },
            });
            for index in taken_out(&watch_following) {
                if index != m.at() {
                    let _ = watch_tx.send(stays_unanswered(index));
                }
            }
            let _ = watch_tx.send(PutEvent::Finished);
            give_up.sent = true;
            (*watch_wake)();
        });
        let m = meter.clone();
        let filled: Arc<Mutex<Option<Filled>>> = Arc::default();
        let fills = filled.clone();
        let settled = Arc::new(AtomicBool::new(false));
        let settle = Settle {
            settled: settled.clone(),
            wake: wake.clone(),
        };
        #[cfg(test)]
        let cross_mounts = crate::trash::CROSS_MOUNTS.get();
        #[cfg(test)]
        let onto_a_drive = ONTO_A_DRIVE.get();
        #[cfg(test)]
        let (lost, times_fail) = (ops::LOST.get(), ops::TIMES_FAIL.get());
        #[cfg(test)]
        let (after_swap, no_exchange) = (ops::AFTER_SWAP.get(), ops::NO_EXCHANGE.get());
        #[cfg(test)]
        let flush_fault = progress::FLUSH_FAULT.get();
        let spawned = std::thread::Builder::new()
            .name("reprisefs-put".into())
            .spawn(move || {
                #[cfg(test)]
                crate::trash::CROSS_MOUNTS.set(cross_mounts);
                #[cfg(test)]
                ONTO_A_DRIVE.set(onto_a_drive);
                #[cfg(test)]
                ops::LOST.set(lost);
                #[cfg(test)]
                ops::TIMES_FAIL.set(times_fail);
                #[cfg(test)]
                ops::AFTER_SWAP.set(after_swap);
                #[cfg(test)]
                ops::NO_EXCHANGE.set(no_exchange);
                #[cfg(test)]
                progress::FLUSH_FAULT.set(flush_fault);
                let _settle = settle;
                let stop = &m.cancel;
                ops::collect_left();
                let finish = || {
                    if ops::take_undated() && !m.cancelled() {
                        let _ = tx.send(PutEvent::Undated);
                    }
                    let paths = progress::metered(&m, || ops::settle_left(stop));
                    if !paths.is_empty() {
                        let _ = tx.send(PutEvent::Unfinished { paths });
                    }
                    if !ended.swap(true, Ordering::AcqRel) {
                        let _ = tx.send(PutEvent::Finished);
                        (*wake)();
                    }
                };
                // Another hard link of a file moved by this job gives it a new ctime: only the
                // bytes tell.
                let is_same = |s: &Same| {
                    let read = |_: &Path, read: crate::replace::PartRead| {
                        m.stir();
                        read()
                    };
                    m.stir();
                    s.still() || Same::of(&s.src, &s.dest, stop, read).is_some()
                };
                let tell_changed = || {
                    if same.is_empty() || m.cancelled() {
                        return;
                    }
                    // A hang here is no item's.
                    m.set_phase(Phase::Finishing);
                    checking.store(true, Ordering::Release);
                    for s in &same {
                        m.stir();
                        #[cfg(test)]
                        crate::testfs::dead::at("same", &s.src);
                        let is_same = is_same(s);
                        if m.cancelled() {
                            break;
                        }
                        if !is_same {
                            let src = s.src.clone();
                            let _ = tx.send(PutEvent::Differs { src });
                        }
                    }
                    checking.store(false, Ordering::Release);
                };
                if items.is_empty() {
                    tell_changed();
                    finish();
                    return;
                }
                let Some(sizes) = items
                    .iter()
                    .enumerate()
                    .map(|(index, it)| {
                        m.set_at(index);
                        let t = item_totals(it, &dir, &m);
                        m.add_totals(t.unwrap_or_default());
                        t
                    })
                    .collect::<Option<Vec<Totals>>>()
                else {
                    finish();
                    return;
                };
                m.set_phase(Phase::Copying);
                let flush_dir = open_for_flush(&dir);
                let drive = drive_of(&dir);
                let mut folders: std::collections::HashMap<Option<&str>, Folder> =
                    Default::default();
                let mut done = Totals::default();
                let mut wrote = false;
                let turns = ops::links::turns(&items);
                let _ = turn_order.set(turns.iter().map(|t| t.index).collect());
                let mut landed_as: std::collections::HashMap<usize, (OsString, _)> =
                    Default::default();
                let same_by: std::collections::HashMap<&Path, &Same> =
                    same.iter().map(|s| (s.src.as_path(), s)).collect();
                // The photo that landed, while its files follow.
                let mut photo: Option<Photo> = None;
                let needs_bins = |it: &PutItem| {
                    bins.is_some() && it.replace.is_some() || crate::trash::names_bin_entry(&it.src)
                };
                if items.iter().any(needs_bins) {
                    *lock(&fills) = history.as_ref().map(SharedUndo::hold_bins);
                }
                // The item to try again whose replaced file came back from the bin, with that file as
                // it is since.
                let mut retaken: Option<(usize, Replacing)> = None;
                let stays = |photo: &mut Photo, index: usize, why: String| {
                    (following.lock().unwrap_or_else(PoisonError::into_inner))
                        .retain(|&i| i != index);
                    photo.stayed.push((items[index].src.clone(), why.clone()));
                    let how = Apart::Stays(why);
                    let _ = tx.send(PutEvent::Apart { index, how });
                };
                let mut at = 0;
                while let Some(turn) = turns.get(at) {
                    if let Some(whole) = photo.take_if(|p| at == p.end) {
                        m.put_off_cancel(false);
                        if whole.cancelled {
                            break;
                        }
                    }
                    if m.hold().is_err() {
                        break;
                    }
                    let index = turn.index;
                    let it = &items[index];
                    if let Some(p) = &mut photo
                        && let Some(why) = p.keeps(it)
                    {
                        stays(p, index, why);
                        done = done + sizes[index];
                        m.settle(done);
                        at += 1;
                        continue;
                    }
                    // The files that go with `it`, when it is a photo that has some.
                    let files: Vec<usize> = match photo {
                        Some(_) => Vec::new(),
                        None => (turns[at + 1..].iter().map(|t| t.index))
                            .take_while(|&i| items[i].goes_along())
                            .collect(),
                    };
                    // Set for the first of a photo's files that go beside the photo there.
                    let there = match (&photo, &it.with) {
                        (None, Some(With::There(there))) => Some(there),
                        _ => None,
                    };
                    let own = it.src.file_name().unwrap_or_default();
                    m.set_at(index);
                    m.set_current(it.src.file_name().unwrap_or(it.display_name.as_ref()));
                    if let Some(there) = there {
                        let mut same = there.iter().filter_map(|src| same_by.get(src.as_path()));
                        let changed = same.any(|s| !is_same(s));
                        if m.cancelled() {
                            break;
                        }
                        if changed {
                            for index in std::iter::once(index).chain(files.iter().copied()) {
                                let how = Apart::Stays(reprisekit::tr!("photo-file-changed"));
                                let _ = tx.send(PutEvent::Apart { index, how });
                                done = done + sizes[index];
                            }
                            m.settle(done);
                            at += 1 + files.len();
                            continue;
                        }
                    }
                    let into = it.folder(&dir);
                    let made = progress::metered(&m, || make_folder(it, &into));
                    wrote |= writes(it, &into);
                    let folder = folders.entry(it.sub.as_deref()).or_default();
                    if it.op == DropOp::Shortcut && folder.existing.is_none() {
                        let names = progress::metered(&m, || existing_names(&into));
                        folder.existing = Some(names);
                    }
                    let retook = retaken.take();
                    let yes = |i: usize| {
                        let name = items[i].src.file_name().map(OsString::from);
                        let seen = retook.as_ref().filter(|(at, _)| *at == i).map(|(_, r)| r);
                        seen.or(items[i].replace.as_ref())
                            .filter(|_| !folder.ours.contains(&name))
                    };
                    let over = yes(index);
                    let unit: Vec<_> = (std::iter::once(index).chain(files.iter().copied()))
                        .map(|i| (items[i].src.as_path(), yes(i)))
                        .collect();
                    let declined = std::rc::Rc::new(std::cell::Cell::new(false));
                    let ask = entry_ask(it, index, (&into, drive), &m, &failures, &wake, &declined);
                    let mut r = progress::asking_entries(ask, || {
                        progress::metered(&m, || {
                            made.as_ref().map_err(again)?;
                            let put = || {
                                ops::put_in_until(
                                    &it.src,
                                    &it.display_name,
                                    it.is_app,
                                    it.tell.as_deref(),
                                    &into,
                                    it.op,
                                    folder.existing.as_deref().unwrap_or_default(),
                                    &*it.shortcut,
                                    over,
                                    bins.as_ref(),
                                    turn.target(&into, &landed_as).as_deref(),
                                    stop,
                                )
                            };
                            match &photo {
                                Some(p) if p.name(it) != own => {
                                    ops::move_as(&it.src, &into, &p.name(it), stop)
                                }
                                None if !files.is_empty() && there.is_none() => {
                                    put_photo(&unit, &into, &m, put)
                                }
                                _ => put(),
                            }
                        })
                    });
                    let did = match &r {
                        Ok(landing) => &landing.over,
                        Err(unlanded) => &unlanded.over,
                    };
                    if let Some(filled) = &mut *lock(&fills) {
                        filled.add(did.steps.iter().filter_map(Undoable::replaced).cloned());
                    }
                    for (path, name) in did.kept.clone() {
                        let _ = tx.send(PutEvent::OldBeside { path, name });
                    }
                    let mut stays_binned = false;
                    if let Err(ops::Unlanded { over: did, .. }) = &mut r {
                        let did = std::mem::take(did);
                        if let (Some(seen), Some(over)) = (did.back.as_deref(), over) {
                            let over = over.clone();
                            retaken = Some((
                                index,
                                Replacing {
                                    seen: *seen,
                                    ..over
                                },
                            ));
                        }
                        if did.did() {
                            stays_binned = !did.merge;
                            let _ = tx.send(PutEvent::Did(did));
                        }
                    }
                    let why = match &r {
                        Err(ops::Unlanded { error, .. }) => cause(error, &it.src, &into, drive),
                        Ok(_) => Cause::Item,
                    };
                    // Counting what the bin of a full drive holds can take long.
                    let met = |error| progress::metered(&m, || met(error, &into, &it.src, &it.src));
                    let r = match (&mut photo, r) {
                        (Some(p), Err(ops::Unlanded { error, .. }))
                            if !stop.load(Ordering::Relaxed) =>
                        {
                            let error = met(error);
                            let reason = error.to_string();
                            if !m.skips(why) && !m.cancelled() && !p.cancelled {
                                let failed = PutEvent::Failed {
                                    index,
                                    error,
                                    merged: false,
                                    inside: true,
                                };
                                let sent = failures.send(failed, why, &m);
                                (*wake)();
                                match sent.then(|| m.decision()) {
                                    Some(Decision::Retry) => continue,
                                    Some(Decision::Skip) => {}
                                    // The photo's other files go on after it first.
                                    _ => p.cancelled = true,
                                }
                            }
                            stays(p, index, reason);
                            done = done + sizes[index];
                            m.settle(done);
                            at += 1;
                            continue;
                        }
                        (_, r) => r,
                    };
                    let beside = match (&r, over) {
                        (Ok(landing), Some(over)) => numbered_past(over, &it.src, landing),
                        _ => Vec::new(),
                    };
                    let renamed = match (&r, &photo) {
                        (Ok(l), Some(p)) => beside.is_empty() && l.name != p.beside(own),
                        (Ok(l), None) => there.is_some() && l.name != own,
                        _ => false,
                    };
                    if let Ok(landing) = &r {
                        if let Some(p) = &mut photo {
                            p.landed.push((it.src.clone(), landing.name.clone()));
                            (following.lock().unwrap_or_else(PoisonError::into_inner))
                                .retain(|&i| i != index);
                        } else if !files.is_empty() {
                            photo = Some(Photo {
                                there: there.is_some(),
                                landed: vec![(it.src.clone(), landing.name.clone())],
                                end: at + 1 + files.len(),
                                stayed: Vec::new(),
                                cancelled: false,
                            });
                            *following.lock().unwrap_or_else(PoisonError::into_inner) =
                                files.clone();
                            m.put_off_cancel(true);
                        }
                    }
                    let ev = match r {
                        Ok(ops::Landing {
                            name: landed,
                            replaced,
                            overtaken,
                            unlisted,
                            left,
                            relinked,
                            elsewhere,
                            over,
                        }) => {
                            done = done + sizes[index];
                            m.settle(done);
                            if let Some(existing) = &mut folder.existing {
                                existing.push(landed.to_string_lossy().into_owned());
                            }
                            folder.ours.insert(Some(landed.clone()));
                            landed_as.insert(index, (landed.clone(), elsewhere));
                            let at = into.join(&landed);
                            #[cfg(test)]
                            crate::testfs::dead::at("landed", &at);
                            let landed = PutEvent::Landed {
                                index,
                                id: crate::undo::file_id(&at),
                                copied: (it.op != DropOp::Move
                                    || left.stayed == ops::Stayed::Whole)
                                    .then(|| progress::metered(&m, || crate::undo::landed(&at)))
                                    .flatten(),
                                landed: match &it.sub {
                                    Some(sub) => Path::new(sub).join(landed).into(),
                                    None => landed,
                                },
                                replaced,
                                overtaken,
                                unlisted,
                                left,
                                over,
                                relinked,
                            };
                            if let (Some(sub), Ok(Some(id))) = (&it.sub, &made) {
                                let sub = sub.clone();
                                let _ = tx.send(PutEvent::Made { sub, id: *id });
                            }
                            landed
                        }
                        Err(ops::Unlanded { error, .. }) if stop.load(Ordering::Relaxed) => {
                            unmake(&into, &made);
                            if stays_binned {
                                let _ = tx.send(PutEvent::Failed {
                                    index,
                                    error: met(error),
                                    merged: false,
                                    inside: false,
                                });
                            }
                            break;
                        }
                        Err(ops::Unlanded {
                            error: ops::PutError::Io(e),
                            ..
                        }) if ops::Declined::of(&e) => break,
                        Err(ops::Unlanded { error, merged, .. }) => {
                            unmake(&into, &made);
                            PutEvent::Failed {
                                index,
                                error: met(error),
                                merged,
                                inside: false,
                            }
                        }
                    };
                    let failed = matches!(ev, PutEvent::Failed { .. });
                    let apart = match &ev {
                        PutEvent::Landed { landed, .. } if renamed => Some(landed.clone()),
                        _ => None,
                    };
                    let sent = match failed {
                        true => failures.send(ev, why, &m),
                        false => tx.send(ev).is_ok(),
                    };
                    for (under, name) in beside {
                        let path = into.join(under);
                        // In a photo's unit one that changed has the others stay too.
                        let alone = files.is_empty() && photo.is_none();
                        let changed = alone || !over.is_some_and(|r| r.seen.still(&path));
                        let _ = tx.send(PutEvent::Beside {
                            path,
                            name,
                            changed,
                        });
                    }
                    if let Some(landed) = apart {
                        let how = Apart::Renamed(landed);
                        let _ = tx.send(PutEvent::Apart { index, how });
                    }
                    for src in there.into_iter().flatten().filter(|_| !failed) {
                        let src = src.clone();
                        let _ = tx.send(PutEvent::StaysSame { src });
                    }
                    // The files of a photo that landed follow it also when no one hears of it.
                    if !sent && photo.as_ref().is_none_or(|p| at + 1 == p.end) {
                        finish();
                        return;
                    }
                    (*wake)();
                    // A merge Cancelled about an entry inside lands what it merged, and ends the job.
                    if declined.get() {
                        break;
                    }
                    if failed {
                        match m.decision() {
                            Decision::Retry => continue,
                            Decision::Skip => {
                                done = (files.iter().map(|&i| sizes[i]))
                                    .fold(done + sizes[index], |done, t| done + t);
                                m.settle(done);
                                at += files.len();
                            }
                            Decision::Pending | Decision::Abort => break,
                        }
                    }
                    at += 1;
                }
                // Only a photo that landed after the job gave up leaves some here.
                for index in taken_out(&following) {
                    let _ = tx.send(stays_unanswered(index));
                }
                m.put_off_cancel(false);
                // Before the look at the skipped files, which a Cancel or a hung drive may end.
                let unflushed = (wrote && !m.cancelled())
                    .then(|| flush_at_end(&m, &dir, flush_dir, &*wake))
                    .flatten();
                if let Some(error) = unflushed
                    && !ended.load(Ordering::Acquire)
                {
                    let _ = tx.send(PutEvent::Unflushed { error });
                }
                tell_changed();
                finish();
            });
        if let Err(e) = spawned {
            log::error!("reprisefs: cannot spawn the put thread: {e}");
        }
        PutJob {
            events,
            meter,
            finished: false,
            settled,
            landed: Vec::new(),
            order,
            filled,
        }
    }

    /// Stops the put between two chunks of a file; what that file had written is removed.
    pub fn cancel(&self) {
        self.meter.cancel();
    }

    pub fn meter(&self) -> &Arc<Meter> {
        &self.meter
    }

    pub fn set_paused(&self, on: bool) {
        self.meter.set_paused(on);
    }

    pub fn cancelled(&self) -> bool {
        self.meter.cancelled()
    }

    pub fn progress(&self) -> Snapshot {
        self.meter.snapshot()
    }

    /// The events since the last poll. The watch gives up on an item as the item's call returns
    /// landed: its "not responding" for an item already landed goes to the next item, which the
    /// stopped job never runs, or is dropped after the last.
    pub fn poll(&mut self) -> Vec<PutEvent> {
        let mut out = Vec::new();
        while !self.finished {
            match self.events.try_recv() {
                Ok(PutEvent::Finished) | Err(TryRecvError::Disconnected) => {
                    self.finished = true;
                    out.push(PutEvent::Finished);
                }
                Ok(PutEvent::Failed {
                    index,
                    error: ops::PutError::NotResponding,
                    ..
                }) if self.landed.contains(&index) => {
                    let mut order = self.order.get().into_iter().flatten().copied();
                    order.find(|&i| i == index);
                    if let Some(index) = order.next() {
                        out.push(PutEvent::Failed {
                            index,
                            error: ops::PutError::NotResponding,
                            merged: false,
                            inside: false,
                        });
                    }
                }
                Ok(ev) => {
                    if let PutEvent::Landed { index, .. } = ev {
                        self.landed.push(index);
                    }
                    out.push(ev)
                }
                Err(TryRecvError::Empty) => break,
            }
        }
        out
    }

    pub fn is_finished(&self) -> bool {
        self.finished
    }

    /// What landed after the job finished: the item its watch gave up on as not responding,
    /// whose stuck call returned having landed it after all, or a merge's failure after part of it
    /// merged (`merged`, nothing else is sent once the job finished). Read until the job
    /// [`Self::settled`]; once it has, this holds the last of them.
    pub fn late(&mut self) -> Vec<PutEvent> {
        match self.finished {
            true => self.events.try_iter().collect(),
            false => Vec::new(),
        }
    }

    /// The put's thread has returned. One that gave up finishes with its stuck call still out, and
    /// removes the part it was writing only once that call returns: the process must not exit first.
    pub fn settled(&self) -> bool {
        self.settled.load(Ordering::Acquire)
    }

    /// What the put sent to the bins, once it [`Self::settled`], for [`SharedUndo::make_room`] after
    /// the host recorded all it did, the last of [`Self::late`] too. None for one that could replace
    /// nothing and takes nothing out of a bin.
    pub fn filled(&self) -> Option<Filled> {
        self.settled().then(|| lock(&self.filled).take()).flatten()
    }

    /// For tests in other crates: a settled put of `items` items whose polls read `events`.
    #[doc(hidden)]
    pub fn replaying(items: usize, events: Vec<PutEvent>) -> PutJob {
        let (tx, rx) = mpsc::channel();
        for ev in events {
            let _ = tx.send(ev);
        }
        PutJob {
            events: rx,
            meter: Arc::default(),
            finished: false,
            settled: Arc::new(AtomicBool::new(true)),
            landed: Vec::new(),
            order: Arc::new(OnceLock::from((0..items).collect::<Vec<_>>())),
            filled: Arc::default(),
        }
    }
}

/// A put let go before it finished is cancelled, so a paused one does not sleep for good.
impl Drop for PutJob {
    fn drop(&mut self) {
        if !self.finished {
            self.meter.cancel();
        }
    }
}

/// Sends a put thread's [`PutEvent::Failed`]s. Once the watch gave up on the job
/// ([`progress::watch`] sets `ended`) only whether a merge merged part goes on: in the watch's
/// give-up while it is still to go, else as a late failure after its [`PutEvent::Finished`]. The
/// watch holds `give_up` through its give-up.
struct Failures {
    tx: mpsc::Sender<PutEvent>,
    ended: Arc<AtomicBool>,
    give_up: Arc<Mutex<GiveUp>>,
}

#[derive(Default)]
struct GiveUp {
    sent: bool,
    /// A merge failed after part of it merged once the job ended, before the give-up went.
    merged: bool,
}

impl Failures {
    /// Puts `m` in its asking state for `cause` and sends `failed`; false when the job ended or its host let
    /// go of it.
    fn send(&self, failed: PutEvent, cause: Cause, m: &Meter) -> bool {
        let mut give_up = self.give_up.lock().unwrap_or_else(PoisonError::into_inner);
        if !self.ended.load(Ordering::Acquire) {
            m.ask(cause);
            return self.tx.send(failed).is_ok();
        }
        if let PutEvent::Failed { merged: true, .. } = failed {
            match give_up.sent {
                true => drop(self.tx.send(failed)),
                false => give_up.merged = true,
            }
        }
        false
    }
}

/// For a copy, or a move to another drive, in a job that asks, the question about an entry of a
/// folder that failed: the host hears it as a failure of item `index` naming the entry, and the
/// folder copy goes on as it answers. A move then removes only what it copied.
fn entry_ask<W: Fn() + Send + Sync + 'static>(
    it: &PutItem,
    index: usize,
    (dir, drive): (&Path, Option<u64>),
    m: &Arc<Meter>,
    failures: &Arc<Failures>,
    wake: &Arc<W>,
    declined: &std::rc::Rc<std::cell::Cell<bool>>,
) -> Option<progress::EntryAsk> {
    if it.op == DropOp::Shortcut || it.is_app || !m.asks() {
        return None;
    }
    let (src, m, failures, wake) = (it.src.clone(), m.clone(), failures.clone(), wake.clone());
    let (declined, dir) = (declined.clone(), dir.to_path_buf());
    Some(Box::new(move |from: &Path, e| {
        let error = ops::PutError::Io(e);
        let cause = cause(&error, &src, &dir, drive);
        let error = met(error, &dir, &src, from);
        let why = error.to_string();
        if m.skips(cause) {
            return (Decision::Skip, ops::Why::Failed(why));
        }
        let under = from.strip_prefix(&src).unwrap_or(from);
        let error = error.in_tree(under);
        let failed = PutEvent::Failed {
            index,
            error,
            merged: false,
            inside: true,
        };
        let d = match failures.send(failed, cause, &m) {
            true => {
                (*wake)();
                m.decision()
            }
            false => Decision::Abort,
        };
        let cancelled = matches!(d, Decision::Abort | Decision::Pending);
        if cancelled {
            declined.set(true);
        }
        match cancelled || m.skips(cause) {
            true => (d, ops::Why::Failed(why)),
            false => (d, ops::Why::Skipped),
        }
    }))
}

/// `e`, met at `from`, which is `src` or in it, or that the server `dir` or `src` is on does not
/// answer ([`crate::netshare::met`]), the drive cannot hold its name ([`ops::unfit::met`]), `dir`
/// or an unreadable `from` is somebody else's ([`ops::foreign::met`],
/// [`ops::foreign::unread`]) or the drive's Recycle Bin holds room ([`full`]).
fn met(e: ops::PutError, dir: &Path, src: &Path, from: &Path) -> ops::PutError {
    match e {
        ops::PutError::Io(e) => {
            let e = crate::netshare::met(src, crate::netshare::met(dir, e));
            let name = from.file_name().unwrap_or_default();
            let e = ops::foreign::met(ops::unfit::met(e, name, dir), dir);
            let e = ops::foreign::unread(e, from);
            ops::PutError::Io(full(e, dir, Bins::system))
        }
        e => e,
    }
}

/// `e`, met in the folder `dir`, saying what the bin of its drive holds when the drive is full.
fn full(e: std::io::Error, dir: &Path, bins: impl FnOnce() -> Option<Bins>) -> std::io::Error {
    if e.raw_os_error() != Some(libc::ENOSPC) {
        return e;
    }
    let bin = bins().and_then(|bins| bins.room_in(dir));
    match bin.map_or(0, |(root, _)| crate::bincap::used(&root)) {
        0 => e,
        held => {
            let size = crate::props::short_size(held);
            std::io::Error::new(e.kind(), reprisekit::tr!("drive-full-bin", size = size))
        }
    }
}

/// [`Cause::at`] for putting `src` in `dir`.
fn cause(e: &ops::PutError, src: &Path, dir: &Path, drive: Option<u64>) -> Cause {
    match e {
        ops::PutError::Io(e) => Cause::at(e, src, dir, drive),
        _ => Cause::Item,
    }
}

/// What a put knows of a folder it puts into.
#[derive(Default)]
struct Folder {
    /// Its names, listed for the first shortcut put there.
    existing: Option<Vec<String>>,
    /// The names the put landed.
    ours: std::collections::HashSet<Option<OsString>>,
}

/// Makes `into` for an item with a [`PutItem::sub`] when it is missing: the made folder's id. What
/// else holds the name is left to the put, which fails on anything but a folder.
fn make_folder(it: &PutItem, into: &Path) -> std::io::Result<Option<crate::undo::FileId>> {
    if it.sub.is_none() {
        return Ok(None);
    }
    match std::fs::create_dir(into) {
        Ok(()) => Ok(crate::undo::file_id(into)),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(None),
        Err(e) => Err(e),
    }
}

/// Takes away the folder just `made` for an item that did not land; one that holds anything stays.
fn unmake(into: &Path, made: &std::io::Result<Option<crate::undo::FileId>>) {
    if let Ok(Some(id)) = made
        && crate::undo::file_id(into) == Some(*id)
        && let Err(e) = std::fs::remove_dir(into)
    {
        log::info!("reprisefs: {} stays: {e}", into.display());
    }
}

/// `name` with `to` in place of the `stem` it starts with, or of its own as a photo's raw file
/// ([`crate::bydate::raw_stem`]).
fn with_stem(name: &OsStr, stem: &[u8], to: &[u8]) -> OsString {
    if to == stem {
        return name.to_owned();
    }
    let raw = || {
        let raw = crate::bydate::raw_stem(std::str::from_utf8(stem).ok()?)?;
        name.as_bytes().strip_prefix(raw.as_bytes())
    };
    match name.as_bytes().strip_prefix(stem).or_else(raw) {
        Some(end) => OsString::from_vec([to, end].concat()),
        None => name.to_owned(),
    }
}

/// The files of a photo that landed, while the rest follow.
struct Photo {
    /// They go beside files that were there, under their own names ([`With::There`]).
    there: bool,
    /// Each by its `src` with the name it landed under: first the photo, but for `there`.
    landed: Vec<(PathBuf, OsString)>,
    /// The turn after its last file's.
    end: usize,
    /// Its files that stay where they were, and why.
    stayed: Vec<(PathBuf, String)>,
    /// The answer about one of them was Cancel: the others follow, then the job ends.
    cancelled: bool,
}

impl Photo {
    /// The name that puts a file of it called `name` beside the photo.
    fn beside(&self, name: &OsStr) -> OsString {
        match (self.there, self.landed.first()) {
            (false, Some((photo, landed))) => beside(name, photo, landed),
            _ => name.to_owned(),
        }
    }

    /// The name its file `it` is to land under: beside what it goes with, the photo or the raw
    /// file, wherever that landed.
    fn name(&self, it: &PutItem) -> OsString {
        let name = it.src.file_name().unwrap_or_default();
        let mut with = (self.landed.iter())
            .filter(|(src, _)| matches!(&it.with, Some(With::Photo(w)) if w == src));
        match with.next() {
            Some((src, landed)) => beside(name, src, landed),
            None => name.to_owned(),
        }
    }

    /// Why its file `it` stays unasked: it holds the edits of a raw file that did.
    fn keeps(&self, it: &PutItem) -> Option<String> {
        let stayed = self.stayed.iter();
        let mut with =
            stayed.filter(|(src, _)| matches!(&it.with, Some(With::Photo(w)) if w == src));
        with.next().map(|(_, why)| why.clone())
    }
}

/// `name` for a file that goes with `src`, which landed as `landed`: with that name's stem, or all of
/// it where `name` starts with all of the old one (`a.nef.xmp`).
fn beside(name: &OsStr, src: &Path, landed: &OsStr) -> OsString {
    let was = src.file_name().unwrap_or_default().as_bytes();
    if name.as_bytes().starts_with(was) {
        return with_stem(name, was, landed.as_bytes());
    }
    let stem = stem_of(src);
    let to = (landed.as_bytes()).strip_suffix(was.strip_prefix(stem).unwrap_or_default());
    with_stem(name, stem, to.unwrap_or(stem))
}

fn stem_of(src: &Path) -> &[u8] {
    src.file_stem().unwrap_or_default().as_bytes()
}

/// How many times a photo's stem is picked anew, as another program took a name just picked.
const PICKS: usize = 16;

/// Moves the photo `unit` starts with into `into`, under the first stem that is free for each of
/// `unit`: its files, each with what its Yes puts it over. `put` puts the photo over what its own
/// Yes was about.
fn put_photo(
    unit: &[(&Path, Option<&crate::replace::Replacing>)],
    into: &Path,
    m: &Meter,
    put: impl Fn() -> Result<ops::Landing, ops::Unlanded>,
) -> Result<ops::Landing, ops::Unlanded> {
    let (src, yes) = unit[0];
    let (name, own) = (src.file_name().unwrap_or_default(), stem_of(src));
    for _ in 0..PICKS {
        let Some(stem) = free_stem(unit, into, m)? else {
            break;
        };
        if yes.is_some() && stem == own {
            return put();
        }
        let name = with_stem(name, own, &stem);
        if let Some(landing) = ops::move_if_free(src, into, &name, &m.cancel)? {
            return Ok(landing);
        }
    }
    ops::move_as(src, into, name, &m.cancel)
}

/// The stem the files of `unit` land under in `into`: the one they have when each name is free or
/// holds what that file's Yes was about, else the first numbered one free for all of them.
fn free_stem(
    unit: &[(&Path, Option<&crate::replace::Replacing>)],
    into: &Path,
    m: &Meter,
) -> std::io::Result<Option<Vec<u8>>> {
    let own = stem_of(unit[0].0);
    let name = |src: &Path| src.file_name().unwrap_or_default().to_owned();
    let ends = unit
        .iter()
        .map(|(src, _)| name(src).len().saturating_sub(own.len()));
    let names = crate::trash::Names::of(into);
    for stem in crate::names::numbered_stem(own, ends.max().unwrap_or(0)).take(1000) {
        let stem = stem.into_vec();
        let mut free = true;
        for (src, yes) in unit {
            m.hold()?;
            let at = into.join(with_stem(&name(src), own, &stem));
            free &= !names.taken(&at).unwrap_or(false)
                || stem == own && yes.is_some_and(|r| r.seen.still(&at));
        }
        if free {
            return Ok(Some(stem));
        }
    }
    Ok(None)
}

/// Takes the files out that were still to follow a photo.
fn taken_out(following: &Mutex<Vec<usize>>) -> Vec<usize> {
    std::mem::take(&mut *following.lock().unwrap_or_else(PoisonError::into_inner))
}

fn stays_unanswered(index: usize) -> PutEvent {
    let how = Apart::Stays(ops::PutError::NotResponding.to_string());
    PutEvent::Apart { index, how }
}

/// A failed [`make_folder`] as the item's own failure.
fn again(e: &std::io::Error) -> ops::Unlanded {
    let e = match e.raw_os_error() {
        Some(code) => std::io::Error::from_raw_os_error(code),
        None => std::io::Error::new(e.kind(), e.to_string()),
    };
    ops::Unlanded {
        error: ops::PutError::Io(e),
        merged: false,
        over: ops::Over::default(),
    }
}

/// What `it` adds to the totals of a put into `dir`: a move within one drive is a rename, one item
/// of no bytes.
fn item_totals(it: &PutItem, dir: &Path, m: &Meter) -> Option<Totals> {
    let into = it.folder(dir);
    // A folder the put is yet to make is on `dir`'s drive.
    let into = if into.is_dir() { &into } else { dir };
    if !writes(it, into) {
        return Some(Totals { bytes: 0, items: 1 });
    }
    progress::walk(&it.src, it.is_app, m)
}

/// Whether putting `it` in `dir` writes file data, rather than renaming or making a shortcut.
fn writes(it: &PutItem, dir: &Path) -> bool {
    match it.op {
        DropOp::Shortcut => false,
        DropOp::Move if !it.is_app => !ops::same_device(&it.src, dir),
        _ => true,
    }
}

fn existing_names(dir: &Path) -> Vec<String> {
    let mut names = Vec::new();
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    for entry in entries.take_while(|_| progress::go_on()) {
        #[cfg(test)]
        crate::testfs::slow::crawl(&entry.path());
        names.push(entry.file_name().to_string_lossy().into_owned());
    }
    names
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    fn item(src: PathBuf, op: DropOp) -> PutItem {
        PutItem {
            display_name: src.file_name().unwrap().to_string_lossy().into_owned(),
            src,
            is_app: false,
            tell: None,
            op,
            shortcut: Box::new(|_| Some(String::new())),
            replace: None,
            sub: None,
            with: None,
        }
    }

    #[test]
    fn an_item_with_a_sub_makes_its_folder_and_one_that_fails_leaves_none() {
        let t = tempfile::tempdir().unwrap();
        let [a, b] = ["a.jpg", "b.jpg"].map(|n| t.path().join(n));
        std::fs::write(&a, "a").unwrap();
        std::fs::write(&b, "b").unwrap();
        let into = |src: PathBuf, sub: &str| PutItem {
            sub: Some(sub.into()),
            ..item(src, DropOp::Move)
        };
        let items = vec![
            into(a.clone(), "2024"),
            into(b.clone(), "2024"),
            into(t.path().join("gone.jpg"), "2023"),
        ];
        let (tx, woke) = channel();
        let job = PutJob::start(items, t.path().into(), move || {
            let _ = tx.send(());
        });
        let got = run(job, woke);
        let id = crate::undo::file_id(&t.path().join("2024")).unwrap();
        assert!(
            matches!(&got[0], PutEvent::Made { sub, id: made } if sub == "2024" && *made == id),
            "{got:?}"
        );
        let landed =
            |ev: &PutEvent, at: &str| matches!(ev, PutEvent::Landed { landed, .. } if landed == at);
        assert!(
            landed(&got[1], "2024/a.jpg") && landed(&got[2], "2024/b.jpg"),
            "{got:?}"
        );
        assert!(
            matches!(got[3], PutEvent::Failed { index: 2, .. }),
            "{got:?}"
        );
        assert!(!a.exists() && t.path().join("2024/b.jpg").exists());
        assert!(!t.path().join("2023").exists(), "nothing landed there");
    }

    #[test]
    fn a_file_that_goes_with_a_photo_takes_its_number_and_stays_when_it_stays() {
        let t = tempfile::tempdir().unwrap();
        let at = |n: &str| t.path().join(n);
        std::fs::create_dir(at("2024")).unwrap();
        std::fs::write(at("2024/a.jpg"), "other").unwrap();
        let sorted = |n: &str, with: Option<&str>| PutItem {
            sub: Some("2024".into()),
            with: with.map(at).map(With::Photo),
            ..item(at(n), DropOp::Move)
        };
        let names = [
            "a.jpg",
            "a.NEF",
            "a.NEF.xmp",
            "a.jpg.xmp",
            "b.NEF",
            "b.NEF.xmp",
        ];
        for n in names {
            std::fs::write(at(n), n).unwrap();
        }
        let items = vec![
            sorted("a.jpg", None),
            sorted("a.NEF", Some("a.jpg")),
            sorted("a.NEF.xmp", Some("a.NEF")),
            sorted("a.jpg.xmp", Some("a.jpg")),
            sorted("b.jpg", None),
            sorted("b.NEF", Some("b.jpg")),
            sorted("b.NEF.xmp", Some("b.NEF")),
        ];
        let (tx, woke) = channel();
        let job = PutJob::start_asking(items, t.path().into(), ACTION_DEADLINE, move || {
            let _ = tx.send(());
        });
        let got = run_deciding(job, woke, Decision::Skip);
        let landed: Vec<_> = (got.iter())
            .filter_map(|ev| match ev {
                PutEvent::Landed { index, landed, .. } => Some((*index, landed.to_str().unwrap())),
                _ => None,
            })
            .collect();
        assert_eq!(
            landed,
            [
                (0, "2024/a (2).jpg"),
                (1, "2024/a (2).NEF"),
                (2, "2024/a (2).NEF.xmp"),
                (3, "2024/a (2).jpg.xmp"),
            ]
        );
        assert_eq!(std::fs::read(at("2024/a.jpg")).unwrap(), b"other");
        assert!(
            matches!(got[4], PutEvent::Failed { index: 4, .. }),
            "b.jpg is gone: {got:?}"
        );
        assert!(matches!(got[5..], [PutEvent::Finished]), "{got:?}");
        assert!(at("b.NEF").exists() && at("b.NEF.xmp").exists());
    }

    /// The files of [`photos`], in the order they are put.
    const FILES: [&str; 6] = ["a.jpg", "a.nef", "a.nef.xmp", "a.xmp", "b.jpg", "b.xmp"];

    /// A folder with `a.jpg`, its raw file and that one's edits, and with `b.jpg` and its edits, each
    /// holding its own name, as a sort into `2024` puts them; `there` is in that folder already.
    fn photos(there: &[&str]) -> (tempfile::TempDir, Vec<PutItem>) {
        let t = tempfile::tempdir().unwrap();
        std::fs::create_dir(t.path().join("2024")).unwrap();
        for n in there {
            std::fs::write(t.path().join("2024").join(n), "other").unwrap();
        }
        let sorted = FILES.map(|n| {
            std::fs::write(t.path().join(n), n).unwrap();
            let with = match n {
                "a.nef" | "a.xmp" => Some("a.jpg"),
                "a.nef.xmp" => Some("a.nef"),
                "b.xmp" => Some("b.jpg"),
                _ => None,
            };
            PutItem {
                sub: Some("2024".into()),
                with: with.map(|w| With::Photo(t.path().join(w))),
                ..item(t.path().join(n), DropOp::Move)
            }
        });
        (t, sorted.into())
    }

    /// `it` answered Yes over what `2024` holds of its name.
    fn over(t: &Path, it: &mut PutItem) {
        let dest = it.folder(t).join(it.src.file_name().unwrap());
        it.replace = Some(crate::replace::Replacing {
            seen: crate::replace::Seen::of(&dest).unwrap(),
            gone: [PathBuf::new()].into(),
            ..Default::default()
        });
    }

    fn sort(t: &Path, items: impl Into<Batch>, meter: Arc<Meter>) -> (PutJob, Receiver<()>) {
        let (tx, woke) = channel();
        meter.ask_on_failure();
        let wake = move || {
            let _ = tx.send(());
        };
        let (dir, clock) = (t.to_path_buf(), Clock::Real);
        let job = PutJob::start_until(items, dir, meter, ACTION_DEADLINE, clock, wake);
        (job, woke)
    }

    /// The names in `2024`, sorted, and which of the photos and their files are where they were.
    fn after(t: &Path) -> (Vec<String>, Vec<String>) {
        let names = |dir: &Path| {
            let mut names = existing_names(dir);
            names.retain(|n| n != "2024");
            names.sort();
            names
        };
        (names(&t.join("2024")), names(t))
    }

    /// Takes back in one Undo what `got` moved, `moved` being the items' files: the names in `2024`
    /// and those where they were after it, each of which holds its own.
    fn undone(t: &Path, moved: &[&str], got: &[PutEvent]) -> (Vec<String>, Vec<String>) {
        let step = |ev: &PutEvent| match ev {
            PutEvent::Landed {
                index,
                landed,
                id,
                unlisted,
                ..
            } => Some(crate::undo::Undoable::Move {
                from: t.join(moved[*index]),
                to: t.join(landed),
                listed: *unlisted,
                id: *id,
                left: None,
                link: None,
            }),
            _ => None,
        };
        let mut stack = crate::undo::UndoStack::default();
        stack.push_all(got.iter().filter_map(step).collect());
        stack.undo_in(None, false).unwrap().unwrap();
        let names = after(t);
        for n in &names.1 {
            assert_eq!(&std::fs::read_to_string(t.join(n)).unwrap(), n);
        }
        names
    }

    /// The files `got` tells of as not replaced, each with the name of the one beside it and whether
    /// it changed itself.
    fn besides(got: &[PutEvent]) -> Vec<(&str, &str, bool)> {
        (got.iter())
            .filter_map(|ev| match ev {
                PutEvent::Beside {
                    path,
                    name,
                    changed,
                } => Some((path.file_name()?.to_str()?, name.to_str()?, *changed)),
                _ => None,
            })
            .collect()
    }

    /// What `got` tells of files that are not beside their photo as it is named.
    fn apart(got: &[PutEvent]) -> Vec<(usize, Apart)> {
        let of = |ev: &PutEvent| match ev {
            PutEvent::Apart { index, how } => Some((*index, how.clone())),
            _ => None,
        };
        got.iter().filter_map(of).collect()
    }

    #[test]
    fn a_photo_and_its_files_take_the_first_number_free_for_each_of_them() {
        let (t, items) = photos(&["a.jpg", "a (2).nef", "a (3).xmp", "b.xmp"]);
        let (job, woke) = sort(t.path(), items, Arc::default());
        let got = run(job, woke);
        let (sorted, left) = after(t.path());
        assert_eq!(
            sorted,
            [
                "a (2).nef",
                "a (3).xmp",
                "a (4).jpg",
                "a (4).nef",
                "a (4).nef.xmp",
                "a (4).xmp",
                "a.jpg",
                "b (2).jpg",
                "b (2).xmp",
                "b.xmp",
            ]
        );
        assert!(left.is_empty() && apart(&got).is_empty(), "{got:?}");
        let held = |n: &str| std::fs::read_to_string(t.path().join("2024").join(n)).unwrap();
        assert_eq!(
            ["a (4).nef", "a (2).nef", "b (2).xmp"].map(held),
            ["a.nef", "other", "b.xmp"]
        );
    }

    #[test]
    fn a_pixels_photo_and_its_raw_file_take_one_number_and_stay_a_pair() {
        let names = ["01.COVER.jpg", "02.ORIGINAL.dng", "02.ORIGINAL.dng.xmp"]
            .map(|n| format!("PXL_20250101_120000000.RAW-{n}"));
        for there in [
            vec![],
            vec![&names[0]],
            vec![&names[1]],
            vec![&names[0], &names[1]],
        ] {
            let t = tempfile::tempdir().unwrap();
            let into = t.path().join("2024");
            std::fs::create_dir(&into).unwrap();
            for n in &there {
                std::fs::write(into.join(n), "other").unwrap();
            }
            let src = names.each_ref().map(|n| t.path().join(n));
            let items: Vec<PutItem> = (0..3)
                .map(|i| {
                    std::fs::write(&src[i], &names[i]).unwrap();
                    PutItem {
                        sub: Some("2024".into()),
                        with: i.checked_sub(1).map(|w| With::Photo(src[w].clone())),
                        ..item(src[i].clone(), DropOp::Move)
                    }
                })
                .collect();
            let (job, woke) = sort(t.path(), items, Arc::default());
            let got = run(job, woke);
            assert!(apart(&got).is_empty(), "{got:?}");
            let landed = match there.is_empty() {
                true => names.clone(),
                false => ["jpg", "dng", "dng.xmp"]
                    .map(|end| format!("PXL_20250101_120000000.RAW-01.COVER (2).{end}")),
            };
            for (n, at) in names.iter().zip(&landed) {
                assert_eq!(&std::fs::read_to_string(into.join(at)).unwrap(), n);
            }
            let moved = names.each_ref().map(String::as_str);
            let (sorted, back) = undone(t.path(), &moved, &got);
            assert_eq!((sorted.len(), back.len()), (there.len(), 3));
        }
    }

    #[test]
    fn names_near_the_longest_share_a_stem_cut_for_the_longest_of_them() {
        let stem = "n".repeat(247);
        let name = |stem: &str, end: &str| format!("{stem}.{end}");
        let (t, mut items) = photos(&[&name(&stem, "jpg")]);
        items.truncate(3);
        for (it, end) in items.iter_mut().zip(["jpg", "nef", "nef.xmp"]) {
            it.src = t.path().join(name(&stem, end));
            std::fs::write(&it.src, end).unwrap();
        }
        items[1].with = Some(With::Photo(items[0].src.clone()));
        items[2].with = Some(With::Photo(items[1].src.clone()));
        let (job, woke) = sort(t.path(), items, Arc::default());
        let got = run(job, woke);
        let cut = format!("{} (2)", "n".repeat(243));
        let mut want = ["jpg", "nef", "nef.xmp"]
            .map(|end| name(&cut, end))
            .to_vec();
        want.push(name(&stem, "jpg"));
        assert_eq!(after(t.path()).0, want, "{got:?}");
    }

    #[test]
    fn a_photo_is_not_replaced_when_a_file_that_goes_with_it_changed_since_its_yes() {
        for changed in [false, true] {
            let (t, mut items) = photos(&["a.jpg", "a.nef"]);
            let [photo, raw, ..] = &mut items[..] else {
                panic!("six files");
            };
            over(t.path(), photo);
            over(t.path(), raw);
            if changed {
                std::fs::write(t.path().join("2024/a.nef"), "saved since").unwrap();
            }
            let (job, woke) = sort(t.path(), items, Arc::default());
            let got = run(job, woke);
            let beside = besides(&got);
            let held = |n: &str| std::fs::read_to_string(t.path().join("2024").join(n)).unwrap();
            let (sorted, left) = after(t.path());
            assert!(left.is_empty() && apart(&got).is_empty(), "{got:?}");
            if !changed {
                assert!(beside.is_empty(), "{got:?}");
                assert_eq!(["a.jpg", "a.nef"].map(held), ["a.jpg", "a.nef"]);
                assert_eq!(sorted.len(), 6);
                continue;
            }
            assert_eq!(
                beside,
                [("a.jpg", "a (2).jpg", false), ("a.nef", "a (2).nef", true)]
            );
            assert_eq!(["a.jpg", "a.nef"].map(held), ["other", "saved since"]);
            assert_eq!(
                ["a (2).jpg", "a (2).nef", "a (2).nef.xmp", "a (2).xmp"].map(held),
                ["a.jpg", "a.nef", "a.nef.xmp", "a.xmp"]
            );
        }
    }

    /// Runs `items`, calling `meanwhile` once a.jpg landed and before its files follow.
    fn sort_and(
        t: &Path,
        items: Vec<PutItem>,
        meanwhile: impl FnOnce(&PutJob),
        pick: Decision,
    ) -> Vec<PutEvent> {
        let dest = t.join("2024/a.jpg");
        crate::testfs::dead::hold("landed", &dest);
        let (job, woke) = sort(t, items, Arc::default());
        crate::testfs::dead::reached_soon("landed", &dest);
        meanwhile(&job);
        crate::testfs::dead::let_go("landed", &dest);
        run_deciding(job, woke, pick)
    }

    #[test]
    fn a_name_taken_once_the_photo_moved_has_the_job_say_what_the_file_is_called() {
        let (t, items) = photos(&[]);
        let raw = t.path().join("2024/a.nef");
        let take = |_: &PutJob| std::fs::write(&raw, "other").unwrap();
        let got = sort_and(t.path(), items, take, Decision::Skip);
        let renamed = |n: &str| Apart::Renamed(format!("2024/{n}").into());
        let told = [(1, renamed("a (2).nef")), (2, renamed("a (2).nef.xmp"))];
        assert_eq!(apart(&got), told);
        assert_eq!(
            after(t.path()).0,
            [
                "a (2).nef",
                "a (2).nef.xmp",
                "a.jpg",
                "a.nef",
                "a.xmp",
                "b.jpg",
                "b.xmp"
            ]
        );
        let (there, back) = undone(t.path(), &FILES, &got);
        assert_eq!(
            (&there[..], &back[..]),
            (&["a.nef".into()][..], &FILES.map(String::from)[..])
        );
        assert_eq!(std::fs::read(&raw).unwrap(), b"other");
    }

    #[test]
    fn edits_are_not_put_over_those_of_a_raw_file_that_was_not_replaced() {
        let (t, mut items) = photos(&["a.jpg", "a.nef", "a.nef.xmp"]);
        items[..3].iter_mut().for_each(|it| over(t.path(), it));
        let at = |n: &str| t.path().join("2024").join(n);
        let save = |_: &PutJob| std::fs::write(at("a.nef"), "saved since").unwrap();
        let got = sort_and(t.path(), items, save, Decision::Skip);
        assert_eq!(
            besides(&got),
            [
                ("a.nef", "a (2).nef", true),
                ("a.nef.xmp", "a (2).nef.xmp", false)
            ]
        );
        assert!(apart(&got).is_empty(), "{got:?}");
        let held = |n: &str| std::fs::read_to_string(at(n)).unwrap();
        assert_eq!(
            ["a.jpg", "a.nef", "a.nef.xmp", "a (2).nef", "a (2).nef.xmp"].map(held),
            ["a.jpg", "saved since", "other", "a.nef", "a.nef.xmp"]
        );
    }

    /// A photo skipped as the same one was there, and one of the two saved over since.
    #[test]
    fn files_stay_when_the_same_photo_is_no_longer_there() {
        for saved in ["2024/a.jpg", "a.jpg"] {
            let (t, mut items) = photos(&[]);
            let there = t.path().join("2024");
            std::fs::copy(t.path().join("a.jpg"), there.join("a.jpg")).unwrap();
            let same = vec![compared(t.path(), &there, "a.jpg")];
            let photo = items.remove(0).src;
            items[0].with = Some(With::There(vec![photo.clone()]));
            std::fs::write(t.path().join(saved), "saved since").unwrap();
            let (job, woke) = sort(
                t.path(),
                Batch {
                    items,
                    same,
                    bins: None,
                    history: None,
                },
                Arc::default(),
            );
            let got = run(job, woke);
            let why = "A file of the photo has changed since it was compared";
            let stay = [0, 1, 2].map(|i| (i, Apart::Stays(why.into())));
            assert_eq!(apart(&got), stay, "{got:?}");
            let tells = |ev: &PutEvent| matches!(ev, PutEvent::StaysSame { .. });
            assert!(!got.iter().any(tells), "{got:?}");
            let differs = |ev: &PutEvent| matches!(ev, PutEvent::Differs { src } if *src == photo);
            assert!(got.iter().any(differs), "{got:?}");
            let (sorted, left) = after(t.path());
            assert_eq!(sorted, ["a.jpg", "b.jpg", "b.xmp"], "the next photo goes");
            assert_eq!(left, FILES[..4]);
        }
    }

    /// The files of a photo whose folder holds the same one: they go beside that, and only once one
    /// has is the photo that stays told of.
    #[test]
    fn files_go_beside_the_same_photo_under_its_name() {
        let renamed = |n: &str| Apart::Renamed(format!("2024/{n}").into());
        let gone = "The file or folder no longer exists";
        for (raw, there, told) in [
            (true, vec!["a.nef", "a.nef.xmp", "a.xmp"], vec![]),
            // The raw file's name was taken since the question.
            (
                true,
                vec!["a (2).nef", "a (2).nef.xmp", "a.nef", "a.xmp"],
                vec![(0, renamed("a (2).nef")), (1, renamed("a (2).nef.xmp"))],
            ),
            (false, vec![], vec![]),
        ] {
            let (t, mut items) = photos(&["a.jpg"]);
            let photo = items.remove(0).src;
            items.truncate(3);
            items[0].with = Some(With::There(vec![photo.clone()]));
            if !told.is_empty() {
                std::fs::write(t.path().join("2024/a.nef"), "other").unwrap();
            }
            if !raw {
                std::fs::remove_file(&items[0].src).unwrap();
            }
            let (job, woke) = sort(t.path(), items, Arc::default());
            let got = run_deciding(job, woke, Decision::Skip);
            assert_eq!(apart(&got), told, "{got:?}");
            let (mut sorted, left) = after(t.path());
            sorted.retain(|n| n != "a.jpg");
            assert_eq!(sorted, there);
            let stays: Vec<_> = (got.iter())
                .filter_map(|ev| match ev {
                    PutEvent::StaysSame { src } => Some(src),
                    _ => None,
                })
                .collect();
            let failed = |ev: &PutEvent| {
                matches!(ev, PutEvent::Failed { index: 0, error, inside: false, .. }
                    if error.to_string() == gone)
            };
            assert_eq!(got.iter().any(failed), !raw, "{got:?}");
            if !raw {
                assert!(stays.is_empty(), "its files are still with it");
                assert_eq!(left, ["a.jpg", "a.nef.xmp", "a.xmp", "b.jpg", "b.xmp"]);
                continue;
            }
            assert_eq!(stays, [&photo]);
            let (there, back) = undone(t.path(), &FILES[1..], &got);
            assert_eq!(there.len(), if told.is_empty() { 1 } else { 2 });
            assert_eq!(back, FILES);
        }
    }

    #[test]
    fn a_cancel_once_a_photo_moved_ends_the_sort_after_its_files() {
        let (t, items) = photos(&[]);
        let cancel = |job: &PutJob| job.cancel();
        let got = sort_and(t.path(), items, cancel, Decision::Skip);
        let (sorted, left) = after(t.path());
        assert_eq!(sorted, ["a.jpg", "a.nef", "a.nef.xmp", "a.xmp"], "{got:?}");
        assert_eq!(left, ["b.jpg", "b.xmp"]);
        assert!(apart(&got).is_empty() && matches!(got.last(), Some(PutEvent::Finished)));
        let (there, back) = undone(t.path(), &FILES, &got);
        assert!(there.is_empty(), "{there:?}");
        assert_eq!(back, FILES);
    }

    #[test]
    fn a_sort_let_go_of_once_a_photo_moved_ends_after_its_files() {
        let (t, items) = photos(&[]);
        let dest = t.path().join("2024/a.jpg");
        crate::testfs::dead::hold("landed", &dest);
        let (job, woke) = sort(t.path(), items, Arc::default());
        crate::testfs::dead::reached_soon("landed", &dest);
        drop(job);
        crate::testfs::dead::let_go("landed", &dest);
        while woke.recv().is_ok() {}
        let (sorted, left) = after(t.path());
        assert_eq!(sorted, ["a.jpg", "a.nef", "a.nef.xmp", "a.xmp"]);
        assert_eq!(left, ["b.jpg", "b.xmp"]);
    }

    #[test]
    fn a_file_that_cannot_follow_its_photo_is_told_with_the_edits_it_keeps() {
        let gone = "The file or folder no longer exists";
        for (pick, cancelled) in [
            (Decision::Skip, false),
            (Decision::Abort, false),
            (Decision::Abort, true),
        ] {
            let (t, items) = photos(&[]);
            let raw = t.path().join("a.nef");
            let lose = |job: &PutJob| {
                std::fs::remove_file(&raw).unwrap();
                if cancelled {
                    job.cancel();
                }
            };
            let got = sort_and(t.path(), items, lose, pick);
            let asked = got.iter().any(|ev| {
                matches!(
                    ev,
                    PutEvent::Failed {
                        index: 1,
                        inside: true,
                        ..
                    }
                )
            });
            assert_eq!(asked, !cancelled, "{got:?}");
            let told = apart(&got);
            assert_eq!(told.iter().map(|t| t.0).collect::<Vec<_>>(), [1, 2]);
            assert!(
                (told.iter()).all(|(_, how)| matches!(how, Apart::Stays(why) if why == gone)),
                "{told:?}"
            );
            let (sorted, left) = after(t.path());
            let skipped = pick == Decision::Skip;
            assert_eq!(sorted[..2], ["a.jpg", "a.xmp"]);
            assert_eq!(sorted.len(), if skipped { 4 } else { 2 }, "{got:?}");
            assert_eq!(left[0], "a.nef.xmp");
            let (there, back) = undone(t.path(), &FILES, &got);
            assert!(there.is_empty(), "{there:?}");
            let lost = FILES.iter().filter(|n| **n != "a.nef");
            assert_eq!(back, lost.copied().collect::<Vec<_>>());
        }
    }

    #[test]
    fn a_sort_that_stops_answering_amid_a_photos_files_names_each_that_stays() {
        let (t, items) = photos(&[]);
        let (dir, dest) = (t.path().to_path_buf(), t.path().join("2024/a.jpg"));
        crate::testfs::dead::hold("landed", &dest);
        let (tx, woke) = channel();
        let meter = Arc::new(Meter::default());
        meter.ask_on_failure();
        let (within, clock) = (Duration::from_millis(300), Clock::Real);
        let wake = move || {
            let _ = tx.send(());
        };
        let mut job = PutJob::start_until(items, dir, meter, within, clock, wake);
        let mut got = Vec::new();
        while !job.is_finished() {
            woke.recv_timeout(Duration::from_secs(60)).expect("a wake");
            got.extend(job.poll());
        }
        let why = ops::PutError::NotResponding.to_string();
        let stay = [1, 2, 3].map(|i| (i, Apart::Stays(why.clone())));
        assert_eq!(apart(&got), stay, "{got:?}");
        crate::testfs::dead::let_go("landed", &dest);
        while !job.settled() {
            (woke.recv_timeout(Duration::from_secs(60))).expect("a wake as the thread returns");
        }
        assert!(apart(&job.late()).is_empty(), "each is told of once");
        let (sorted, left) = after(t.path());
        assert_eq!((sorted.len(), left.len()), (1, 5), "nothing follows late");
    }

    fn run(job: PutJob, woke: Receiver<()>) -> Vec<PutEvent> {
        run_held(job, woke, &Clock::Real, |_, _| false)
    }

    /// Runs `job` to its end, moving `clock` an hour on at each turn once `stuck` holds, so only
    /// the step the test holds stands still past the watch's deadlines.
    fn run_held(
        mut job: PutJob,
        woke: Receiver<()>,
        clock: &Clock,
        stuck: impl Fn(&Meter, &[PutEvent]) -> bool,
    ) -> Vec<PutEvent> {
        let until = std::time::Instant::now() + Duration::from_secs(60);
        let mut all = Vec::new();
        while !job.is_finished() {
            assert!(
                std::time::Instant::now() < until,
                "the job finishes: {all:?}"
            );
            if stuck(job.meter(), &all) {
                clock.advance(Duration::from_secs(3600));
            }
            let _ = woke.recv_timeout(Duration::from_millis(10));
            all.extend(job.poll());
        }
        all
    }

    #[test]
    fn a_target_or_source_folder_that_went_away_counts_as_a_gone_drive() {
        let t = tempfile::tempdir().unwrap();
        let (dir, src) = (t.path().join("to"), t.path().join("from/x"));
        std::fs::create_dir(&dir).unwrap();
        let missing = || ops::PutError::Io(std::io::Error::from_raw_os_error(libc::ENOENT));
        let drive = drive_of(&dir);
        assert_eq!(cause(&missing(), &src, &dir, drive), Cause::Gone);
        std::fs::create_dir(t.path().join("from")).unwrap();
        assert_eq!(cause(&missing(), &src, &dir, drive), Cause::Item);
        assert_eq!(
            cause(&ops::PutError::SameFile, &src, &dir, drive),
            Cause::Item
        );
        std::fs::remove_dir(&dir).unwrap();
        assert_eq!(cause(&missing(), &src, &dir, drive), Cause::Gone);
    }

    #[test]
    fn a_batch_lands_in_order_and_finishes() {
        let t = tempfile::tempdir().unwrap();
        let (src, dest) = (t.path().join("src"), t.path().join("dest"));
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(src.join("a.txt"), "a").unwrap();
        std::fs::write(src.join("b.txt"), "b").unwrap();
        let (wtx, woke) = channel();
        let job = PutJob::start(
            vec![
                item(src.join("a.txt"), DropOp::Copy),
                item(src.join("b.txt"), DropOp::Move),
            ],
            dest.clone(),
            move || {
                let _ = wtx.send(());
            },
        );
        let got = run(job, woke);
        assert!(
            matches!(
                got.as_slice(),
                [
                    PutEvent::Landed { index: 0, landed: a, .. },
                    PutEvent::Landed { index: 1, landed: b, .. },
                    PutEvent::Finished,
                ] if a == "a.txt" && b == "b.txt"
            ),
            "a.txt then b.txt landed, then Finished: {got:?}"
        );
        assert!(dest.join("a.txt").exists() && src.join("a.txt").exists());
        assert!(dest.join("b.txt").exists() && !src.join("b.txt").exists());
    }

    /// A long walk is no stall for the watch while each entry moves the step count it reads.
    #[test]
    fn the_walk_of_a_landed_copy_steps_at_each_entry() {
        let t = tempfile::tempdir().unwrap();
        let (src, dest) = (t.path().join("src"), t.path().join("dest"));
        std::fs::create_dir_all(src.join("copy")).unwrap();
        std::fs::create_dir_all(&dest).unwrap();
        for i in 0..500 {
            std::fs::write(src.join(format!("copy/f{i}")), "x").unwrap();
        }
        crate::testfs::slow::set(&dest, Duration::ZERO);
        let (wtx, woke) = channel();
        let job = PutJob::start(
            vec![item(src.join("copy"), DropOp::Copy)],
            dest.clone(),
            move || {
                let _ = wtx.send(());
            },
        );
        let got = run(job, woke);
        let stirs = crate::testfs::slow::clear(&dest);
        assert!(
            matches!(
                got.as_slice(),
                [
                    PutEvent::Landed {
                        index: 0,
                        copied: Some(_),
                        ..
                    },
                    PutEvent::Finished,
                ]
            ),
            "the copy lands: {got:?}"
        );
        assert_eq!(
            stirs.len(),
            501,
            "the walk reads the 500 files and their folder"
        );
        assert!(
            crate::testfs::slow::each_stirred(&stirs),
            "each entry the walk reads moves the job's step count: {stirs:?}"
        );
    }

    #[test]
    fn a_batch_never_replaces_its_own_item() {
        let t = tempfile::tempdir().unwrap();
        let (one, two, dest) = (
            t.path().join("one"),
            t.path().join("two"),
            t.path().join("dest"),
        );
        for d in [&one, &two, &dest] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(one.join("x.txt"), "one").unwrap();
        std::fs::write(two.join("x.txt"), "two").unwrap();
        std::fs::write(dest.join("x.txt"), "old").unwrap();
        let seen = crate::replace::Seen::of(&dest.join("x.txt"));
        let replacing = |src: PathBuf, op| PutItem {
            replace: seen.map(|seen| crate::replace::Replacing {
                seen,
                files: Default::default(),
                gone: [PathBuf::new()].into(),
                ..Default::default()
            }),
            ..item(src, op)
        };
        let (wtx, woke) = channel();
        let job = PutJob::start(
            vec![
                replacing(one.join("x.txt"), DropOp::Move),
                replacing(two.join("x.txt"), DropOp::Move),
            ],
            dest.clone(),
            move || {
                let _ = wtx.send(());
            },
        );
        let got = run(job, woke);
        assert!(
            matches!(
                got.as_slice(),
                [
                    PutEvent::Landed { index: 0, landed: a, replaced: true, .. },
                    PutEvent::Landed { index: 1, landed: b, replaced: false, .. },
                    PutEvent::Finished,
                ] if a == "x.txt" && b == "x (2).txt"
            ),
            "the second lands numbered: {got:?}"
        );
        assert_eq!(std::fs::read_to_string(dest.join("x.txt")).unwrap(), "one");
        assert_eq!(
            std::fs::read_to_string(dest.join("x (2).txt")).unwrap(),
            "two"
        );
    }

    #[test]
    fn a_failure_stops_the_batch() {
        let t = tempfile::tempdir().unwrap();
        let dest = t.path().join("dest");
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(t.path().join("ok.txt"), "").unwrap();
        let (wtx, woke) = channel();
        let job = PutJob::start(
            vec![
                item(t.path().join("missing.txt"), DropOp::Copy),
                item(t.path().join("ok.txt"), DropOp::Copy),
            ],
            dest.clone(),
            move || {
                let _ = wtx.send(());
            },
        );
        let got = run(job, woke);
        assert!(matches!(got[0], PutEvent::Failed { index: 0, .. }));
        assert!(matches!(got[1], PutEvent::Finished));
        assert!(!dest.join("ok.txt").exists());
    }

    /// The events of `job` with `pick` answered on each failure.
    fn run_deciding(mut job: PutJob, woke: Receiver<()>, pick: Decision) -> Vec<PutEvent> {
        let mut all = Vec::new();
        while !job.is_finished() {
            woke.recv_timeout(Duration::from_secs(60)).expect("a wake");
            for ev in job.poll() {
                if matches!(ev, PutEvent::Failed { .. }) {
                    job.meter().decide(pick);
                }
                all.push(ev);
            }
        }
        all
    }

    #[test]
    fn a_skipped_failure_goes_on_to_the_next_item() {
        let t = tempfile::tempdir().unwrap();
        let dest = t.path().join("dest");
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(t.path().join("ok.txt"), "ok").unwrap();
        let (wtx, woke) = channel();
        let job = PutJob::start_asking(
            vec![
                item(t.path().join("missing.txt"), DropOp::Copy),
                item(t.path().join("ok.txt"), DropOp::Copy),
            ],
            dest.clone(),
            ACTION_DEADLINE,
            move || {
                let _ = wtx.send(());
            },
        );
        let got = run_deciding(job, woke, Decision::Skip);
        assert!(
            matches!(
                got.as_slice(),
                [
                    PutEvent::Failed { index: 0, .. },
                    PutEvent::Landed { index: 1, .. },
                    PutEvent::Finished,
                ]
            ),
            "the first fails, the second lands: {got:?}"
        );
        assert!(dest.join("ok.txt").exists());
    }

    /// `name` in the folders `src` and `dest`, compared as they are now.
    fn compared(src: &Path, dest: &Path, name: &str) -> Same {
        let go = AtomicBool::new(false);
        let read = |_: &Path, read: crate::replace::PartRead| read();
        Same::of(&src.join(name), &dest.join(name), &go, read).expect("equal bytes")
    }

    /// Files left out as the same are told of at the put's end when either changed since they were
    /// compared, with items to put and with none. One whose bytes are the same is not, whatever its
    /// inode number and times are by then.
    #[test]
    fn a_put_tells_of_the_files_left_out_as_the_same_that_changed_since() {
        let t = tempfile::tempdir().unwrap();
        let (src, dest) = (t.path().join("src"), t.path().join("dest"));
        let write = |name: &str, body: &str| {
            for d in [&src, &dest] {
                std::fs::create_dir_all(d).unwrap();
                std::fs::write(d.join(name), body).unwrap();
            }
        };
        for items in [false, true] {
            let names = ["kept.txt", "changed.txt", "linked.txt", "renewed.txt"];
            for n in names {
                write(n, "one");
            }
            let same = names.map(|n| compared(&src, &dest, n));
            // Past the change time's granularity.
            std::thread::sleep(Duration::from_millis(20));
            std::fs::write(src.join("changed.txt"), "two").unwrap();
            let twin = t.path().join(format!("twin{items}"));
            std::fs::hard_link(src.join("linked.txt"), twin).unwrap();
            let renewed = dest.join("renewed.txt");
            std::fs::write(t.path().join("new"), "one").unwrap();
            std::fs::rename(t.path().join("new"), &renewed).unwrap();
            assert!(!same[2].still() && !same[3].still());
            let new = src.join("new.txt");
            std::fs::write(&new, "new").unwrap();
            let batch = Batch {
                items: items.then(|| item(new, DropOp::Copy)).into_iter().collect(),
                same: same.into(),
                bins: None,
                history: None,
            };
            let (wtx, woke) = channel();
            let mut job = PutJob::start_asking(batch, dest.clone(), ACTION_DEADLINE, move || {
                let _ = wtx.send(());
            });
            let mut got = Vec::new();
            while !job.is_finished() {
                woke.recv_timeout(Duration::from_secs(60)).expect("a wake");
                got.extend(job.poll());
            }
            let told: Vec<_> = (got.iter())
                .filter_map(|ev| match ev {
                    PutEvent::Differs { src } => Some(src.clone()),
                    _ => None,
                })
                .collect();
            assert_eq!(told, [src.join("changed.txt")], "{got:?}");
            assert_eq!(dest.join("new.txt").exists(), items);
            let there = std::fs::read_to_string(dest.join("changed.txt")).unwrap();
            assert_eq!(there, "one", "never written");
        }
    }

    /// A file that changed after its Yes stays with the one coming in numbered beside it, and the
    /// put tells of both names: for a file of the put's folder and for one sorted into a folder of
    /// it. One replaced as answered, if only its inode number is another, or whose name is free by
    /// then, tells nothing.
    #[test]
    fn a_put_tells_of_the_files_it_numbered_past_since_they_changed() {
        let t = tempfile::tempdir().unwrap();
        let (src, dest) = (t.path().join("src"), t.path().join("dest"));
        for d in [&src, &dest.join("2024")] {
            std::fs::create_dir_all(d).unwrap();
        }
        let files = [
            ("a.txt", None, "changed"),
            ("b.jpg", Some("2024"), "changed"),
            ("c.txt", None, "old"),
            ("d.txt", None, ""),
            ("e.txt", None, "renumbered"),
        ];
        let mut items = Vec::new();
        for (name, sub, then) in files {
            std::fs::write(src.join(name), "new").unwrap();
            let mut it = item(src.join(name), DropOp::Move);
            it.sub = sub.map(String::from);
            let there = it.folder(&dest).join(name);
            std::fs::write(&there, "old").unwrap();
            let seen = crate::replace::Seen::of(&there).unwrap();
            it.replace = Some(crate::replace::Replacing {
                seen: match then {
                    "renumbered" => seen.renumbered(),
                    _ => seen,
                },
                gone: [PathBuf::new()].into(),
                ..Default::default()
            });
            match then {
                "" => std::fs::remove_file(&there).unwrap(),
                "old" | "renumbered" => {}
                body => std::fs::write(&there, body).unwrap(),
            }
            items.push(it);
        }
        let (wtx, woke) = channel();
        let job = PutJob::start(items, dest.clone(), move || {
            let _ = wtx.send(());
        });
        let got = run(job, woke);
        let told: Vec<_> = (got.iter())
            .filter_map(|ev| match ev {
                PutEvent::Beside {
                    path,
                    name,
                    changed: true,
                } => Some((path.clone(), name.to_str().unwrap())),
                _ => None,
            })
            .collect();
        let expected = [
            (dest.join("a.txt"), "a (2).txt"),
            (dest.join("2024/b.jpg"), "b (2).jpg"),
        ];
        assert_eq!(told, expected, "{got:?}");
        let read = |p: &str| std::fs::read_to_string(dest.join(p)).unwrap();
        assert_eq!(read("2024/b.jpg"), "changed");
        assert_eq!(read("2024/b (2).jpg"), "new");
        assert_eq!(["c.txt", "d.txt", "e.txt"].map(read), ["new"; 3]);
    }

    #[test]
    fn a_hang_in_the_closing_look_at_the_same_files_is_told_as_such() {
        use crate::testfs::dead;
        let t = tempfile::tempdir().unwrap();
        let (src, dest) = (t.path().join("src"), t.path().join("dest"));
        for d in [&src, &dest] {
            std::fs::create_dir(d).unwrap();
            std::fs::write(d.join("a.txt"), "one").unwrap();
        }
        let same = compared(&src, &dest, "a.txt");
        let batch = Batch {
            items: Vec::new(),
            same: vec![same],
            bins: None,
            history: None,
        };
        dead::hold("same", &src.join("a.txt"));
        let (wtx, woke) = channel();
        let clock = Clock::held();
        let job = PutJob::start_until(
            batch,
            dest,
            Arc::default(),
            ACTION_DEADLINE,
            clock.clone(),
            move || {
                let _ = wtx.send(());
            },
        );
        dead::reached("same", &src.join("a.txt"));
        let got = run_held(job, woke, &clock, |_, _| true);
        dead::let_go("same", &src.join("a.txt"));
        assert!(
            matches!(got.as_slice(), [PutEvent::Unchecked, PutEvent::Finished]),
            "{got:?}"
        );
    }

    /// What landed is flushed before the skipped files are looked at, so a Cancel meanwhile keeps
    /// the flush and what it told.
    #[test]
    fn a_cancel_in_the_closing_look_comes_after_the_flush() {
        use crate::testfs::dead;
        ONTO_A_DRIVE.set(Some(true));
        progress::FLUSH_FAULT.set(Some(progress::FlushFault::Eio));
        let t = tempfile::tempdir().unwrap();
        let (src, dest) = (t.path().join("src"), t.path().join("dest"));
        for d in [&src, &dest] {
            std::fs::create_dir(d).unwrap();
            std::fs::write(d.join("a.txt"), "one").unwrap();
        }
        std::fs::write(src.join("new.txt"), "new").unwrap();
        let same = vec![compared(&src, &dest, "a.txt")];
        std::fs::write(src.join("a.txt"), "two").unwrap();
        let items = vec![item(src.join("new.txt"), DropOp::Copy)];
        dead::hold("same", &src.join("a.txt"));
        let (wtx, woke) = channel();
        let batch = Batch {
            items,
            same,
            bins: None,
            history: None,
        };
        let job = PutJob::start_asking(batch, dest, ACTION_DEADLINE, move || {
            let _ = wtx.send(());
        });
        dead::reached("same", &src.join("a.txt"));
        job.cancel();
        dead::let_go("same", &src.join("a.txt"));
        let got = run(job, woke);
        assert!(
            matches!(
                got.as_slice(),
                [
                    PutEvent::Landed { .. },
                    PutEvent::Unflushed { .. },
                    PutEvent::Finished
                ]
            ),
            "{got:?}"
        );
    }

    #[test]
    fn a_copy_out_of_a_bin_keeps_the_bins_from_making_room_until_it_ends() {
        let t = tempfile::tempdir().unwrap();
        // SAFETY: getuid has no failure mode.
        let bin = format!(".Trash-{}/files", unsafe { libc::getuid() });
        for (from, holds) in [(bin.as_str(), true), ("src", false)] {
            let from = t.path().join(from);
            let dest = t.path().join(format!("{holds}"));
            for dir in [&from, &dest] {
                std::fs::create_dir_all(dir).unwrap();
            }
            std::fs::write(from.join("a"), "a").unwrap();
            let batch = Batch {
                history: Some(SharedUndo::at(t.path().join("history"))),
                ..vec![item(from.join("a"), DropOp::Copy)].into()
            };
            let (tx, woke) = channel();
            let mut job = PutJob::start_asking(batch, dest, ACTION_DEADLINE, move || {
                let _ = tx.send(());
            });
            end(&mut job, &woke);
            assert_eq!(job.filled().is_some(), holds, "{}", from.display());
        }
    }

    /// Three refreshes of a file as large as two fifths of the bin's limit.
    #[test]
    fn a_put_makes_room_in_the_bin_but_spares_what_the_history_needs() {
        for remembered in [false, true] {
            let t = tempfile::tempdir().unwrap();
            let p = |n: &str| t.path().join(n);
            let mut bins = Bins::new(p("Trash"), Vec::new());
            bins.policy.global.max_percent = 1;
            let limit = (bins.policy.global).cap(crate::bincap::drive_size(&bins.home));
            let history = SharedUndo::at(p("history"));
            std::fs::create_dir(p("src")).unwrap();
            std::fs::create_dir(p("dest")).unwrap();
            let sized = |n: &str, more: u64| {
                let file = std::fs::File::create(p(n)).unwrap();
                file.set_len(limit * 2 / 5 + more).unwrap();
            };
            // The replaced files still in the bin, by the refresh that wrote them.
            let held = || -> Vec<u64> {
                let files = std::fs::read_dir(p("Trash/files")).unwrap();
                let mut all: Vec<_> = files
                    .map(|e| e.unwrap().metadata().unwrap().len() - limit * 2 / 5)
                    .collect();
                all.sort();
                all
            };
            sized("dest/a.txt", 0);
            for week in 1..=3 {
                sized("src/a.txt", week);
                let batch = Batch {
                    items: vec![PutItem {
                        replace: Some(Replacing {
                            seen: crate::replace::Seen::of(&p("dest/a.txt")).unwrap(),
                            ..Default::default()
                        }),
                        ..item(p("src/a.txt"), DropOp::Move)
                    }],
                    same: Vec::new(),
                    bins: Some(bins.clone()),
                    history: Some(history.clone()),
                };
                let (wtx, woke) = channel();
                let mut job = PutJob::start_asking(batch, p("dest"), ACTION_DEADLINE, move || {
                    let _ = wtx.send(());
                });
                let record = |steps| {
                    if remembered {
                        history.push_all(steps);
                    }
                };
                record(end(&mut job, &woke));
                history.make_room(&bins, job.filled().expect("a put that replaces"));
                // Bin dates hold whole seconds, and the oldest goes first.
                for info in std::fs::read_dir(p("Trash/info")).unwrap() {
                    let info = info.unwrap().path();
                    let text = std::fs::read_to_string(&info).unwrap();
                    let (head, date) = text.split_once("DeletionDate=").unwrap();
                    if !date.starts_with("2001") {
                        let dated = format!("{head}DeletionDate=2001-01-0{week}T00:00:00\n");
                        std::fs::write(&info, dated).unwrap();
                    }
                }
            }
            match remembered {
                true => assert_eq!(held(), [0, 1, 2], "Undo needs the oldest"),
                false => assert_eq!(held(), [1, 2], "the oldest made room for the third"),
            }
        }
    }

    #[test]
    fn a_full_drive_is_told_with_what_its_recycle_bin_holds() {
        let t = tempfile::tempdir().unwrap();
        let bins = Bins::new(t.path().join("Trash"), Vec::new());
        let said = |errno| {
            let e = std::io::Error::from_raw_os_error(errno);
            reprisekit::ioerr::why(&full(e, t.path(), || Some(bins.clone())))
        };
        assert_eq!(said(libc::ENOSPC), "The drive is full");
        let file = t.path().join("old");
        std::fs::write(&file, [0; 2048]).unwrap();
        bins.trash_only(&file, None).unwrap();
        assert_eq!(
            said(libc::ENOSPC),
            "The drive is full. Its Recycle Bin holds 2.00 KB"
        );
        assert_eq!(said(libc::EACCES), "Access is denied");
    }

    #[test]
    fn a_job_steps_through_the_bin_it_counts_for_a_full_drive() {
        let t = tempfile::tempdir().unwrap();
        let _bin = crate::trash::TempBin::at(t.path());
        let p = |n: &str| t.path().join(n);
        for (dir, text) in [("src", "new"), ("dest", "old"), ("home", "")] {
            std::fs::create_dir(p(dir)).unwrap();
            std::fs::write(p(dir).join("a.txt"), text).unwrap();
        }
        let bins = Bins::system().unwrap();
        bins.trash_only(&p("home/a.txt"), None).unwrap();
        // What another program put there since, so the bin is counted anew.
        let files = p("Trash/files");
        for i in 0..4 {
            std::fs::write(files.join(i.to_string()), [0; 1024]).unwrap();
        }
        ops::AFTER_SWAP.set(Some(|_, _| {
            Err(std::io::Error::from_raw_os_error(libc::ENOSPC))
        }));
        let it = PutItem {
            replace: Some(Replacing {
                seen: crate::replace::Seen::of(&p("dest/a.txt")).unwrap(),
                ..Default::default()
            }),
            ..item(p("src/a.txt"), DropOp::Copy)
        };
        let batch = Batch {
            items: vec![it],
            same: Vec::new(),
            bins: Some(bins),
            history: None,
        };
        crate::testfs::slow::set(&files, Duration::ZERO);
        let (wtx, woke) = channel();
        let wake = move || {
            let _ = wtx.send(());
        };
        let (meter, clock) = (Arc::default(), Clock::Real);
        let job = PutJob::start_until(batch, p("dest"), meter, ACTION_DEADLINE, clock, wake);
        ops::AFTER_SWAP.set(None);
        let got = run(job, woke);
        let stirs = crate::testfs::slow::clear(&files);
        let [PutEvent::Failed { error, .. }, PutEvent::Finished] = got.as_slice() else {
            panic!("{got:?}");
        };
        assert_eq!(
            error.to_string(),
            "The drive is full. Its Recycle Bin holds 4.00 KB"
        );
        assert_eq!(stirs.len(), 1 + 4);
        assert!(crate::testfs::slow::each_stirred(&stirs), "{stirs:?}");
    }

    #[test]
    fn a_put_lists_its_folder_once_and_steps_through_it() {
        for op in [DropOp::Copy, DropOp::Shortcut] {
            let t = tempfile::tempdir().unwrap();
            let (src, dest) = (t.path().join("a.txt"), t.path().join("dest"));
            std::fs::write(&src, "a").unwrap();
            std::fs::create_dir(&dest).unwrap();
            for i in 0..5 {
                std::fs::write(dest.join(i.to_string()), "").unwrap();
            }
            crate::testfs::slow::set(&dest, Duration::ZERO);
            let (wtx, woke) = channel();
            let job = PutJob::start(vec![item(src, op)], dest.clone(), move || {
                let _ = wtx.send(());
            });
            let got = run(job, woke);
            let stirs = crate::testfs::slow::clear(&dest);
            assert!(matches!(got[0], PutEvent::Landed { .. }), "{got:?}");
            assert_eq!(stirs.len(), 5 + 1, "{op:?}: the entries, then what landed");
            assert!(
                crate::testfs::slow::each_stirred(&stirs),
                "{op:?}: {stirs:?}"
            );
            let cancelled = Arc::new(Meter::default());
            cancelled.cancel();
            let names = progress::metered(&cancelled, || existing_names(&dest));
            assert_eq!(names, [""; 0], "a cancel ends the listing");
        }
    }

    /// Runs `job` till it settled, and gives the steps that bring back what it replaced.
    fn end(job: &mut PutJob, woke: &Receiver<()>) -> Vec<Undoable> {
        let mut steps = Vec::new();
        while !(job.is_finished() && job.settled()) {
            woke.recv_timeout(Duration::from_secs(60)).expect("a wake");
            for ev in job.poll() {
                if let PutEvent::Landed { over, .. } = ev {
                    steps.extend(over.steps);
                }
            }
        }
        steps
    }

    /// Two windows replace a file each, together past the limit of the bin, where `older` lies that
    /// nothing needs. Until both are in the history, clearing the bin could erase the other's.
    #[test]
    fn of_two_puts_at_once_the_last_makes_room_and_spares_what_both_replaced() {
        use crate::testfs::dead;
        for first_ends_first in [true, false] {
            let t = tempfile::tempdir().unwrap();
            let p = |n: &str| t.path().join(n);
            let mut bins = Bins::new(p("Trash"), Vec::new());
            bins.policy.global.max_percent = 1;
            let limit = (bins.policy.global).cap(crate::bincap::drive_size(&bins.home));
            for d in ["src", "dest"] {
                std::fs::create_dir(p(d)).unwrap();
            }
            for n in ["older", "dest/a", "dest/b"] {
                let file = std::fs::File::create(p(n)).unwrap();
                file.set_len(limit * 3 / 5).unwrap();
            }
            let older = bins.trash_only(&p("older"), None).unwrap();
            let info = std::fs::read_to_string(&older.info).unwrap();
            let (head, _) = info.split_once("DeletionDate=").unwrap();
            let dated = format!("{head}DeletionDate=2001-01-01T00:00:00\n");
            std::fs::write(&older.info, dated).unwrap();
            let there = || {
                let files = std::fs::read_dir(p("Trash/files")).unwrap();
                let mut all: Vec<_> = files.map(|e| e.unwrap().file_name()).collect();
                all.sort();
                all
            };
            let window = || SharedUndo::at(p("history"));
            // Each has its old file in the bin and stands still before it tells.
            let puts = ["a", "b"].map(|n| {
                std::fs::write(p("src").join(n), "new").unwrap();
                let at = p("dest").join(n);
                let batch = Batch {
                    items: vec![PutItem {
                        replace: Some(Replacing {
                            seen: crate::replace::Seen::of(&at).unwrap(),
                            ..Default::default()
                        }),
                        ..item(p("src").join(n), DropOp::Move)
                    }],
                    same: Vec::new(),
                    bins: Some(bins.clone()),
                    history: Some(window()),
                };
                dead::hold("landed", &at);
                let (wtx, woke) = channel();
                let job = PutJob::start_asking(batch, p("dest"), ACTION_DEADLINE, move || {
                    let _ = wtx.send(());
                });
                dead::reached_soon("landed", &at);
                (at, job, woke)
            });
            let end = |(at, mut job, woke): (PathBuf, PutJob, Receiver<()>)| {
                dead::let_go("landed", &at);
                window().push_all(end(&mut job, &woke));
                window().make_room(&bins, job.filled().expect("a put that replaces"));
            };
            let [a, b] = puts;
            let (first, last) = if first_ends_first { (a, b) } else { (b, a) };
            end(first);
            assert_eq!(there(), ["a", "b", "older"], "the other one still runs");
            end(last);
            assert_eq!(there(), ["a", "b"], "Undo needs both");
        }
    }

    /// The bin refuses the old file once, so it gets its name back; it is still the one the Yes was
    /// about.
    /// A file alone, and the second one that a merge replaces.
    #[test]
    fn a_retry_replaces_the_file_that_its_bin_refused_before() {
        for (name, files) in [
            ("a.txt", &["a.txt"][..]),
            ("R", &["R/a.txt", "R/last.txt"][..]),
        ] {
            let t = tempfile::tempdir().unwrap();
            let p = |n: &str| t.path().join(n);
            for (dir, text) in [("src", "new"), ("dest", "old")] {
                for file in files {
                    let file = p(dir).join(file);
                    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
                    std::fs::write(file, text).unwrap();
                }
            }
            ops::AFTER_SWAP.set(Some(|at, _| {
                let once = at.with_file_name("once");
                if at.ends_with("R/a.txt") || once.exists() {
                    return Ok(());
                }
                std::fs::write(once, "")?;
                Err(std::io::Error::other("the bin refuses"))
            }));
            let (src, dest) = (p("src").join(name), p("dest").join(name));
            let inside = ops::merge_clashes(&src, &dest, true);
            let it = PutItem {
                replace: Some(Replacing {
                    seen: crate::replace::Seen::of(&dest).unwrap(),
                    files: inside.into_iter().collect(),
                    ..Default::default()
                }),
                ..item(src, DropOp::Move)
            };
            let batch = Batch {
                items: vec![it],
                same: Vec::new(),
                bins: Some(Bins::new(p("Trash"), Vec::new())),
                history: None,
            };
            let (wtx, woke) = channel();
            let mut job = PutJob::start_asking(batch, p("dest"), ACTION_DEADLINE, move || {
                let _ = wtx.send(());
            });
            ops::AFTER_SWAP.set(None);
            let last = files[files.len() - 1];
            let read = |n: &str| std::fs::read_to_string(p(n)).unwrap();
            let mut got = Vec::new();
            while !job.is_finished() {
                woke.recv_timeout(Duration::from_secs(60)).expect("a wake");
                for ev in job.poll() {
                    if let PutEvent::Failed { error, .. } = &ev {
                        assert_eq!(read(&format!("dest/{last}")), "old", "it is back");
                        assert!(
                            error.to_string().ends_with(
                                "the existing file could not go to the Recycle Bin and is still \
                                 there: the bin refuses"
                            ),
                            "{error}"
                        );
                        job.meter().decide(Decision::Retry);
                    }
                    got.push(ev);
                }
            }
            assert!(
                matches!(
                    got.as_slice(),
                    [
                        PutEvent::Failed { .. },
                        PutEvent::Landed { replaced: true, over, left, .. },
                        PutEvent::Finished,
                    ] if !over.gone && left.is_empty()
                ),
                "{got:?}"
            );
            for file in files {
                assert_eq!(read(&format!("dest/{file}")), "new", "{file}");
                let binned = Path::new("Trash/files").join(Path::new(file).file_name().unwrap());
                assert_eq!(read(binned.to_str().unwrap()), "old", "{file}");
            }
        }
    }

    /// On a drive without swaps, as the bin refuses the old file or the job is cancelled there.
    #[test]
    fn an_old_file_that_loses_its_name_as_the_bin_refuses_it_is_kept_beside_and_told_of() {
        for op in [DropOp::Copy, DropOp::Move] {
            for (name, file) in [("a.txt", "a.txt"), ("R", "R/a.txt")] {
                let t = tempfile::tempdir().unwrap();
                let p = |n: &str| t.path().join(n);
                for (dir, text) in [("src", "new"), ("dest", "old")] {
                    let file = p(dir).join(file);
                    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
                    std::fs::write(file, text).unwrap();
                }
                ops::NO_EXCHANGE.set(true);
                ops::AFTER_SWAP.set(Some(|at, _| {
                    let theirs = at.with_file_name("theirs.tmp");
                    std::fs::write(&theirs, "theirs")?;
                    std::fs::rename(theirs, at)?;
                    Err(std::io::Error::other("the bin refuses"))
                }));
                let (src, dest) = (p("src").join(name), p("dest").join(name));
                let inside = ops::merge_clashes(&src, &dest, op == DropOp::Move);
                let it = PutItem {
                    replace: Some(Replacing {
                        seen: crate::replace::Seen::of(&dest).unwrap(),
                        files: inside.into_iter().collect(),
                        ..Default::default()
                    }),
                    ..item(src, op)
                };
                let batch = Batch {
                    items: vec![it],
                    same: Vec::new(),
                    bins: Some(Bins::new(p("Trash"), Vec::new())),
                    history: None,
                };
                let (wtx, woke) = channel();
                let mut job = PutJob::start_asking(batch, p("dest"), ACTION_DEADLINE, move || {
                    let _ = wtx.send(());
                });
                ops::NO_EXCHANGE.set(false);
                ops::AFTER_SWAP.set(None);
                let mut told = ops::Told::default();
                while !job.is_finished() {
                    woke.recv_timeout(Duration::from_secs(60)).expect("a wake");
                    for ev in job.poll() {
                        match ev {
                            PutEvent::Failed { .. } => job.meter().decide(Decision::Skip),
                            PutEvent::OldBeside { path, name } => told.old_beside(&path, &name),
                            _ => {}
                        }
                    }
                }
                let at = p("dest").join(file);
                let read = |p: PathBuf| std::fs::read_to_string(p).unwrap();
                assert_eq!(read(at.clone()), "theirs", "{op:?} {name}");
                assert_eq!(read(at.with_file_name("a (2).txt")), "old", "{op:?} {name}");
                let (_, text) = told.into_box().unwrap();
                assert_eq!(
                    text.text,
                    format!(
                        "The existing file {} is still there, but another file holds its name \
                         now. It is beside that one as a (2).txt.",
                        at.display()
                    ),
                    "{op:?} {name}"
                );
            }
        }
    }

    #[test]
    fn a_retried_failure_runs_the_same_item_again() {
        let t = tempfile::tempdir().unwrap();
        let dest = t.path().join("dest");
        std::fs::create_dir_all(&dest).unwrap();
        let late = t.path().join("late.txt");
        let (wtx, woke) = channel();
        let mut job = PutJob::start_asking(
            vec![item(late.clone(), DropOp::Copy)],
            dest.clone(),
            ACTION_DEADLINE,
            move || {
                let _ = wtx.send(());
            },
        );
        let mut got = Vec::new();
        while !job.is_finished() {
            woke.recv_timeout(Duration::from_secs(60)).expect("a wake");
            for ev in job.poll() {
                if matches!(ev, PutEvent::Failed { .. }) {
                    std::fs::write(&late, "now").unwrap();
                    job.meter().decide(Decision::Retry);
                }
                got.push(ev);
            }
        }
        assert!(
            matches!(
                got.as_slice(),
                [
                    PutEvent::Failed { index: 0, .. },
                    PutEvent::Landed { index: 0, .. },
                    PutEvent::Finished,
                ]
            ),
            "{got:?}"
        );
        assert_eq!(
            std::fs::read_to_string(dest.join("late.txt")).unwrap(),
            "now"
        );
    }

    /// A folder holding `a.txt`, `sub/b.txt` (mode 000) and `sub/c.txt`, copied into `dest` on a
    /// job that answers `pick` on each failure; None when this user reads a mode 000 file.
    fn copy_with_a_locked_file(t: &Path, pick: Decision) -> Option<Vec<PutEvent>> {
        use std::os::unix::fs::PermissionsExt;
        let (src, dest) = (t.join("src"), t.join("dest"));
        std::fs::create_dir_all(src.join("sub")).unwrap();
        std::fs::create_dir_all(&dest).unwrap();
        for name in ["a.txt", "sub/b.txt", "sub/c.txt"] {
            std::fs::write(src.join(name), name).unwrap();
        }
        let locked = src.join("sub/b.txt");
        let mode = |m| std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(m));
        mode(0o000).unwrap();
        if std::fs::File::open(&locked).is_ok() {
            return None;
        }
        let (wtx, woke) = channel();
        let job = PutJob::start_asking(
            vec![item(src, DropOp::Copy)],
            dest,
            ACTION_DEADLINE,
            move || {
                let _ = wtx.send(());
            },
        );
        let got = run_deciding(job, woke, pick);
        mode(0o644).unwrap();
        Some(got)
    }

    #[test]
    fn a_folder_copy_asks_about_an_unreadable_file_and_a_skip_copies_the_rest() {
        let t = tempfile::tempdir().unwrap();
        let Some(got) = copy_with_a_locked_file(t.path(), Decision::Skip) else {
            return;
        };
        let [
            PutEvent::Failed {
                index: 0, error, ..
            },
            PutEvent::Landed { index: 0, .. },
            PutEvent::Finished,
        ] = got.as_slice()
        else {
            panic!("one question about the locked file, then the folder lands: {got:?}");
        };
        assert_eq!(error.to_string(), "sub/b.txt: Access is denied");
        let copy = t.path().join("dest/src");
        assert_eq!(
            std::fs::read_to_string(copy.join("a.txt")).unwrap(),
            "a.txt"
        );
        assert_eq!(
            std::fs::read_to_string(copy.join("sub/c.txt")).unwrap(),
            "sub/c.txt"
        );
        assert!(!copy.join("sub/b.txt").exists());
    }

    #[test]
    fn cancel_on_a_file_in_a_folder_copy_ends_the_put_without_asking_again() {
        let t = tempfile::tempdir().unwrap();
        let Some(got) = copy_with_a_locked_file(t.path(), Decision::Abort) else {
            return;
        };
        assert!(
            matches!(
                got.as_slice(),
                [PutEvent::Failed { index: 0, .. }, PutEvent::Finished]
            ),
            "{got:?}"
        );
        let left = std::fs::read_dir(t.path().join("dest")).unwrap().count();
        assert_eq!(left, 0, "the part copied so far is removed");
    }

    #[test]
    fn a_cancel_with_the_drive_gone_names_the_part_it_leaves() {
        let t = tempfile::tempdir().unwrap();
        let (src, dest) = (t.path().join("src"), t.path().join("dest"));
        std::fs::create_dir(&src).unwrap();
        std::fs::create_dir(&dest).unwrap();
        std::fs::write(src.join("big.bin"), vec![7; 2 << 20]).unwrap();
        let (wtx, woke) = channel();
        ops::LOST.set(true);
        let job = PutJob::start_asking(
            vec![item(src, DropOp::Copy)],
            dest.clone(),
            ACTION_DEADLINE,
            move || {
                let _ = wtx.send(());
            },
        );
        ops::LOST.set(false);
        let got = run_deciding(job, woke, Decision::Abort);
        let [
            PutEvent::Failed { index: 0, .. },
            PutEvent::Unfinished { paths },
            PutEvent::Finished,
        ] = got.as_slice()
        else {
            panic!("{got:?}");
        };
        let part = std::fs::read_dir(&dest).unwrap().next().unwrap().unwrap();
        assert_eq!(*paths, [part.path()]);
    }

    #[test]
    fn a_put_whose_copies_are_refused_their_dates_says_so_once() {
        for (errno, said) in [
            (Some(libc::EACCES), 1),
            (Some(libc::EOPNOTSUPP), 0),
            (None, 0),
        ] {
            let t = tempfile::tempdir().unwrap();
            let (src, dest) = (t.path().join("src"), t.path().join("dest"));
            std::fs::create_dir(&src).unwrap();
            std::fs::create_dir(&dest).unwrap();
            for name in ["a.txt", "b.txt"] {
                std::fs::write(src.join(name), name).unwrap();
            }
            let (wtx, woke) = channel();
            ops::TIMES_FAIL.set(errno);
            let job = PutJob::start(vec![item(src, DropOp::Copy)], dest.clone(), move || {
                let _ = wtx.send(());
            });
            ops::TIMES_FAIL.set(None);
            let got = run(job, woke);
            assert!(matches!(got[0], PutEvent::Landed { .. }), "{got:?}");
            let undated = got.iter().filter(|e| matches!(e, PutEvent::Undated));
            assert_eq!(undated.count(), said, "{errno:?}");
            assert!(dest.join("src/b.txt").is_file());
        }
    }

    #[test]
    fn a_copy_or_a_move_asks_about_a_file_inside_and_a_shortcut_does_not() {
        let src = PathBuf::from("/src");
        let (tx, _rx) = channel();
        let tx = Arc::new(Failures {
            tx,
            ended: Arc::default(),
            give_up: Arc::default(),
        });
        let m = Arc::new(Meter::default());
        m.ask_on_failure();
        let wake = Arc::new(|| {});
        let no = std::rc::Rc::default();
        let to = (Path::new("/"), None);
        assert!(entry_ask(&item(src.clone(), DropOp::Copy), 0, to, &m, &tx, &wake, &no).is_some());
        assert!(entry_ask(&item(src.clone(), DropOp::Move), 0, to, &m, &tx, &wake, &no).is_some());
        assert!(entry_ask(&item(src, DropOp::Shortcut), 0, to, &m, &tx, &wake, &no).is_none());
    }

    #[test]
    fn a_cancel_about_a_file_inside_keeps_the_reason_its_box_gave() {
        const FAT: u64 = 0x4d44;
        let (tx, _rx) = channel();
        // An ended job hears Cancel at once.
        let tx = Arc::new(Failures {
            tx,
            ended: Arc::new(true.into()),
            give_up: Arc::default(),
        });
        let m = Arc::new(Meter::default());
        m.ask_on_failure();
        let (wake, declined) = (Arc::new(|| {}), std::rc::Rc::default());
        let to = (Path::new("/"), None);
        let it = item(PathBuf::from("/src"), DropOp::Copy);
        let ask = entry_ask(&it, 0, to, &m, &tx, &wake, &declined).unwrap();
        ops::FS_TYPE.set(Some(FAT));
        let e = std::io::Error::from_raw_os_error(libc::EINVAL);
        let answer = ask(Path::new("/src/What: when?.txt"), e);
        ops::FS_TYPE.set(None);
        let why = "This drive cannot hold a name with the characters ':'\u{a0}'?'.";
        assert_eq!(answer, (Decision::Abort, ops::Why::Failed(why.into())));
        assert!(declined.get());
    }

    /// A folder `src` on one drive holding `a.txt`, `sub/b.txt` (mode 000), `sub/c.txt` and a link
    /// `ln` to `a.txt`, moved into `dest` on another drive by a job whose host answers each failure
    /// with `answer`. Returns the events, `src` and `dest`; None when /dev/shm shares the temp dir's
    /// drive or this user reads a mode 000 file.
    fn move_with_a_locked_file(
        shm: &Path,
        t: &Path,
        answer: impl Fn(&PutJob),
    ) -> Option<(Vec<PutEvent>, PathBuf, PathBuf)> {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let (src, dest) = (shm.join("src"), t.join("dest"));
        std::fs::create_dir_all(src.join("sub")).unwrap();
        std::fs::create_dir_all(&dest).unwrap();
        if std::fs::metadata(&src).unwrap().dev() == std::fs::metadata(&dest).unwrap().dev() {
            eprintln!("/dev/shm and the temp dir share a drive: nothing to cross");
            return None;
        }
        for name in ["a.txt", "sub/b.txt", "sub/c.txt"] {
            std::fs::write(src.join(name), name).unwrap();
        }
        std::os::unix::fs::symlink("a.txt", src.join("ln")).unwrap();
        std::fs::write(shm.join(".hidden"), "src\n").unwrap();
        let locked = src.join("sub/b.txt");
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
        if std::fs::File::open(&locked).is_ok() {
            return None;
        }
        let (wtx, woke) = channel();
        let mut job = PutJob::start_asking(
            vec![item(src.clone(), DropOp::Move)],
            dest.clone(),
            ACTION_DEADLINE,
            move || {
                let _ = wtx.send(());
            },
        );
        let mut got = Vec::new();
        while !job.is_finished() {
            woke.recv_timeout(Duration::from_secs(60)).expect("a wake");
            for ev in job.poll() {
                if matches!(ev, PutEvent::Failed { .. }) {
                    answer(&job);
                }
                got.push(ev);
            }
        }
        Some((got, src, dest))
    }

    /// A copy of `src` (holding `files`, `locked` among them unreadable) over `dest/src`, which
    /// holds `sub/old.txt`, answered Yes to the merge and `answer` about the unreadable file.
    fn merge_with_a_locked_file(
        t: &Path,
        files: &[&str],
        locked: &str,
        answer: impl Fn(&PutJob),
    ) -> Option<(Vec<PutEvent>, PathBuf, PathBuf)> {
        use std::os::unix::fs::PermissionsExt;
        let (src, dest) = (t.join("src"), t.join("dest"));
        std::fs::create_dir_all(src.join("sub")).unwrap();
        std::fs::create_dir_all(dest.join("src/sub")).unwrap();
        for name in files {
            std::fs::create_dir_all(src.join(name).parent().unwrap()).unwrap();
            std::fs::write(src.join(name), name).unwrap();
        }
        std::fs::write(dest.join("src/sub/old.txt"), "old").unwrap();
        let locked = src.join(locked);
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
        if std::fs::File::open(&locked).is_ok() {
            return None;
        }
        let seen = crate::replace::Seen::of(&dest.join("src")).expect("the folder to merge into");
        let it = PutItem {
            replace: Some(crate::replace::Replacing {
                seen,
                files: Default::default(),
                gone: [PathBuf::new()].into(),
                ..Default::default()
            }),
            ..item(src.clone(), DropOp::Copy)
        };
        let (wtx, woke) = channel();
        let mut job = PutJob::start_asking(vec![it], dest.clone(), ACTION_DEADLINE, move || {
            let _ = wtx.send(());
        });
        let mut got = Vec::new();
        while !job.is_finished() {
            woke.recv_timeout(Duration::from_secs(60)).expect("a wake");
            for ev in job.poll() {
                if matches!(ev, PutEvent::Failed { .. }) {
                    answer(&job);
                }
                got.push(ev);
            }
        }
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o644)).unwrap();
        Some((got, src, dest.join("src")))
    }

    #[test]
    fn a_skip_in_a_replace_merge_goes_on_with_the_rest_and_names_the_file() {
        let t = tempfile::tempdir().unwrap();
        let decide = |job: &PutJob| job.meter().decide(Decision::Skip);
        let files = ["a.txt", "sub/b.txt", "sub/c.txt"];
        let Some((got, _, merged)) = merge_with_a_locked_file(t.path(), &files, files[1], decide)
        else {
            return;
        };
        let [
            PutEvent::Failed { index: 0, .. },
            PutEvent::Landed {
                index: 0,
                replaced: true,
                left,
                ..
            },
            PutEvent::Finished,
        ] = got.as_slice()
        else {
            panic!("one question, then the merge lands: {got:?}");
        };
        assert_eq!(
            (left.named.iter())
                .map(|l| (l.path.to_string_lossy().into_owned(), l.why.clone()))
                .collect::<Vec<_>>(),
            [("sub/b.txt".to_string(), ops::Why::Skipped)]
        );
        assert_eq!(tree(&merged), ["a.txt", "sub", "sub/c.txt", "sub/old.txt"]);
    }

    #[test]
    fn a_retry_in_a_replace_merge_merges_the_file_once_it_reads() {
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().unwrap();
        let locked = t.path().join("src/sub/b.txt");
        let decide = move |job: &PutJob| {
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o644)).unwrap();
            job.meter().decide(Decision::Retry);
        };
        let files = ["a.txt", "sub/b.txt"];
        let Some((got, _, merged)) = merge_with_a_locked_file(t.path(), &files, files[1], decide)
        else {
            return;
        };
        let [
            PutEvent::Failed { index: 0, .. },
            PutEvent::Landed { index: 0, left, .. },
            PutEvent::Finished,
        ] = got.as_slice()
        else {
            panic!("one question, then the merge lands: {got:?}");
        };
        assert!(left.is_empty(), "{left:?}");
        assert_eq!(tree(&merged), ["a.txt", "sub", "sub/b.txt", "sub/old.txt"]);
    }

    /// A replace merge of `files` cancelled in the box about `locked`: it lands naming `locked` with
    /// its error and `stopped` as not merged, and the folder merged into holds `merged_tree`.
    fn cancel_a_merge_at(files: &[&str], locked: &str, stopped: &[&str], merged_tree: &[&str]) {
        let t = tempfile::tempdir().unwrap();
        let decide = |job: &PutJob| job.meter().decide(Decision::Abort);
        let Some((got, src, merged)) = merge_with_a_locked_file(t.path(), files, locked, decide)
        else {
            return;
        };
        let [
            PutEvent::Failed { index: 0, .. },
            PutEvent::Landed { index: 0, left, .. },
            PutEvent::Finished,
        ] = got.as_slice()
        else {
            panic!("{locked}: one question, then the merge lands: {got:?}");
        };
        let named: Vec<_> = (left.named.iter())
            .map(|l| (l.path.to_string_lossy().into_owned(), l.why.clone()))
            .collect();
        let denied = ops::Why::Failed("Access is denied".into());
        let want: Vec<_> = std::iter::once((locked.to_string(), denied))
            .chain(stopped.iter().map(|p| (p.to_string(), ops::Why::Stopped)))
            .collect();
        assert_eq!(named, want, "{locked}");
        assert_eq!(tree(&merged), merged_tree, "{locked}: what merged stays");
        let mut whole: Vec<String> = files.iter().map(|f| f.to_string()).collect();
        whole.push("sub".into());
        whole.sort();
        assert_eq!(tree(&src), whole, "{locked}: a copy keeps its source");
    }

    #[test]
    fn a_cancel_in_a_replace_merge_keeps_what_it_merged_and_names_the_rest() {
        cancel_a_merge_at(
            &["a.txt", "b.txt", "c.txt"],
            "b.txt",
            &["c.txt", "sub"],
            &["a.txt", "sub", "sub/old.txt"],
        );
        cancel_a_merge_at(
            &["sub/a.txt", "sub/b.txt", "z.txt"],
            "sub/b.txt",
            &["z.txt"],
            &["sub", "sub/a.txt", "sub/old.txt"],
        );
    }

    #[test]
    fn a_cancel_in_a_folder_a_merge_copies_keeps_what_it_merged() {
        let t = tempfile::tempdir().unwrap();
        let decide = |job: &PutJob| job.meter().decide(Decision::Abort);
        let files = ["a.txt", "new/b.txt"];
        let Some((got, _, merged)) = merge_with_a_locked_file(t.path(), &files, files[1], decide)
        else {
            return;
        };
        let [
            PutEvent::Failed { index: 0, .. },
            PutEvent::Landed { index: 0, left, .. },
            PutEvent::Finished,
        ] = got.as_slice()
        else {
            panic!("one question, then the merge lands: {got:?}");
        };
        let named: Vec<_> = (left.named.iter())
            .map(|l| (l.path.to_string_lossy().into_owned(), l.why.clone()))
            .collect();
        assert_eq!(
            named,
            [
                ("new".to_string(), ops::Why::Stopped),
                ("sub".to_string(), ops::Why::Stopped)
            ]
        );
        assert_eq!(tree(&merged), ["a.txt", "sub", "sub/old.txt"]);
    }

    #[test]
    fn a_cancel_in_a_nested_folder_of_a_merge_that_merged_nothing_ends_without_another_box() {
        let t = tempfile::tempdir().unwrap();
        let decide = |job: &PutJob| job.meter().decide(Decision::Abort);
        let Some((got, _, merged)) =
            merge_with_a_locked_file(t.path(), &["sub/a.txt"], "sub/a.txt", decide)
        else {
            return;
        };
        assert!(
            matches!(
                got.as_slice(),
                [PutEvent::Failed { index: 0, .. }, PutEvent::Finished]
            ),
            "one question, then the job ends: {got:?}"
        );
        assert_eq!(tree(&merged), ["sub", "sub/old.txt"]);
    }

    #[test]
    fn a_replace_merge_failing_on_an_entry_tells_whether_part_had_merged() {
        use std::os::unix::fs::PermissionsExt;
        // A job that does not ask ends at the failure; returns its `merged` and the merged tree.
        let fail_at = |locked: &str| {
            let t = tempfile::tempdir().unwrap();
            let (src, dest) = (t.path().join("src"), t.path().join("dest"));
            std::fs::create_dir_all(&src).unwrap();
            std::fs::create_dir_all(dest.join("src")).unwrap();
            for name in ["a.txt", "b.txt"] {
                std::fs::write(src.join(name), name).unwrap();
            }
            let locked = src.join(locked);
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
            if std::fs::File::open(&locked).is_ok() {
                return None;
            }
            let it = PutItem {
                replace: Some(crate::replace::Replacing {
                    seen: crate::replace::Seen::of(&dest.join("src"))
                        .expect("the folder to merge into"),
                    gone: [PathBuf::new()].into(),
                    ..Default::default()
                }),
                ..item(src.clone(), DropOp::Copy)
            };
            let (wtx, woke) = channel();
            let job = PutJob::start(vec![it], dest.clone(), move || {
                let _ = wtx.send(());
            });
            let got = run(job, woke);
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o644)).unwrap();
            let merged = match got.as_slice() {
                [
                    PutEvent::Failed {
                        index: 0,
                        merged: false,
                        ..
                    },
                    PutEvent::Finished,
                ] => false,
                [
                    PutEvent::Did(over),
                    PutEvent::Failed {
                        index: 0,
                        merged: true,
                        ..
                    },
                    PutEvent::Finished,
                ] => over.merge && over.steps.len() == 1,
                _ => panic!("the merge fails: {got:?}"),
            };
            Some((merged, tree(&dest.join("src"))))
        };
        let Some(after_one) = fail_at("b.txt") else {
            return;
        };
        assert_eq!(after_one, (true, vec!["a.txt".to_string()]));
        assert_eq!(fail_at("a.txt"), Some((false, Vec::new())));
    }

    #[test]
    fn a_merge_failing_after_the_watch_gave_up_tells_in_the_give_up_that_part_merged() {
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().unwrap();
        let (src, dest) = (t.path().join("src"), t.path().join("dest"));
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(dest.join("src")).unwrap();
        for name in ["a.txt", "b.txt"] {
            std::fs::write(src.join(name), name).unwrap();
        }
        let locked = src.join("b.txt");
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
        if std::fs::File::open(&locked).is_ok() {
            return;
        }
        let it = PutItem {
            replace: Some(crate::replace::Replacing {
                seen: crate::replace::Seen::of(&dest.join("src"))
                    .expect("the folder to merge into"),
                gone: [PathBuf::new()].into(),
                ..Default::default()
            }),
            ..item(src.clone(), DropOp::Copy)
        };
        let meter: Arc<Meter> = Arc::default();
        let (give_up, merged) = (progress::give_up_key(&meter), dest.join("src/a.txt"));
        crate::testfs::dead::hold("give up", &give_up);
        crate::testfs::dead::hold("rename", &merged);
        let (wtx, woke) = channel();
        let mut job = PutJob::start_until(
            vec![it],
            dest.clone(),
            meter,
            Duration::from_millis(300),
            Clock::Real,
            move || {
                let _ = wtx.send(());
            },
        );
        crate::testfs::dead::reached_soon("give up", &give_up);
        crate::testfs::dead::let_go("rename", &merged);
        let until = std::time::Instant::now() + Duration::from_secs(60);
        while !job.settled() {
            let left = until.saturating_duration_since(std::time::Instant::now());
            woke.recv_timeout(left)
                .expect("a wake as the thread returns");
        }
        crate::testfs::dead::let_go("give up", &give_up);
        let mut got = Vec::new();
        while !job.is_finished() {
            woke.recv_timeout(Duration::from_secs(60)).expect("a wake");
            got.extend(job.poll());
        }
        got.extend(job.late());
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(
            matches!(
                got.as_slice(),
                [
                    PutEvent::Did(over),
                    PutEvent::Failed {
                        index: 0,
                        error: ops::PutError::NotResponding,
                        merged: true,
                        ..
                    },
                    PutEvent::Finished,
                ] if over.steps.len() == 1
            ),
            "only the watch's give-up is heard, saying part merged: {got:?}"
        );
        assert_eq!(tree(&dest.join("src")), ["a.txt"], "what merged stays");
    }

    /// The paths under `dir`, sorted, links not followed.
    fn tree(dir: &Path) -> Vec<String> {
        let mut out = Vec::new();
        for e in std::fs::read_dir(dir).unwrap() {
            let e = e.unwrap();
            let name = e.file_name().to_string_lossy().into_owned();
            if e.file_type().unwrap().is_dir() {
                out.extend(tree(&e.path()).into_iter().map(|p| format!("{name}/{p}")));
            }
            out.push(name);
        }
        out.sort();
        out
    }

    #[test]
    fn a_skip_on_a_move_to_another_drive_keeps_the_file_and_its_folders_at_the_source() {
        let (shm, t) = (
            tempfile::tempdir_in("/dev/shm").unwrap(),
            tempfile::tempdir().unwrap(),
        );
        let decide = |job: &PutJob| job.meter().decide(Decision::Skip);
        let Some((got, src, dest)) = move_with_a_locked_file(shm.path(), t.path(), decide) else {
            return;
        };
        assert!(
            matches!(
                got.as_slice(),
                [
                    PutEvent::Failed { index: 0, .. },
                    PutEvent::Landed { index: 0, .. },
                    PutEvent::Finished
                ]
            ),
            "one question about the locked file, then the folder lands: {got:?}"
        );
        let PutEvent::Landed { left, copied, .. } = &got[1] else {
            unreachable!("matched above");
        };
        let named: Vec<_> = (left.named.iter())
            .map(|l| (l.path.to_string_lossy().into_owned(), l.why.clone()))
            .collect();
        assert_eq!(named, [("sub/b.txt".to_string(), ops::Why::Skipped)]);
        assert!(matches!(left.stayed, ops::Stayed::Part(_)), "{left:?}");
        assert!(
            copied.is_none(),
            "a move that left part of its folder is still a move"
        );
        assert_eq!(
            tree(&src),
            ["sub", "sub/b.txt"],
            "only the skipped file stays"
        );
        assert_eq!(
            std::fs::read_to_string(shm.path().join(".hidden")).unwrap(),
            "src\n",
            "the folder left behind stays hidden"
        );
        let moved = dest.join("src");
        assert_eq!(tree(&moved), ["a.txt", "ln", "sub", "sub/c.txt"]);
        assert_eq!(
            std::fs::read_to_string(moved.join("sub/c.txt")).unwrap(),
            "sub/c.txt"
        );
        assert_eq!(
            std::fs::read_link(moved.join("ln")).unwrap(),
            Path::new("a.txt"),
            "the link moves as a link"
        );
    }

    #[test]
    fn a_cancel_on_a_move_to_another_drive_keeps_the_source_whole_and_leaves_no_part() {
        let (shm, t) = (
            tempfile::tempdir_in("/dev/shm").unwrap(),
            tempfile::tempdir().unwrap(),
        );
        for answer in [
            (|job: &PutJob| job.meter().decide(Decision::Abort)) as fn(&PutJob),
            |job: &PutJob| job.cancel(),
        ] {
            let (shm, t) = (shm.path().join("run"), t.path().join("run"));
            let _ = std::fs::remove_dir_all(&t);
            std::fs::create_dir_all(&shm).unwrap();
            std::fs::create_dir_all(&t).unwrap();
            let Some((got, src, dest)) = move_with_a_locked_file(&shm, &t, answer) else {
                return;
            };
            assert!(
                matches!(
                    got.as_slice(),
                    [PutEvent::Failed { index: 0, .. }, PutEvent::Finished]
                ),
                "the answer ends the wait and the put: {got:?}"
            );
            assert_eq!(tree(&src), ["a.txt", "ln", "sub", "sub/b.txt", "sub/c.txt"]);
            assert_eq!(
                tree(&dest),
                Vec::<String>::new(),
                "the part copied so far is removed"
            );
            use std::os::unix::fs::PermissionsExt;
            let locked = src.join("sub/b.txt");
            std::fs::set_permissions(locked, std::fs::Permissions::from_mode(0o644)).unwrap();
            std::fs::remove_dir_all(&shm).unwrap();
        }
    }

    #[test]
    fn a_copy_onto_a_drive_counts_every_byte_and_flushes_before_it_finishes() {
        ONTO_A_DRIVE.set(Some(true));
        let t = tempfile::tempdir().unwrap();
        let (src, dest) = (t.path().join("src"), t.path().join("dest"));
        std::fs::create_dir_all(src.join("sub")).unwrap();
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(src.join("a"), vec![1; 3000]).unwrap();
        std::fs::write(src.join("sub/b"), vec![2; 5000]).unwrap();
        std::fs::write(t.path().join("c"), vec![3; 2_500_000]).unwrap();
        let (wtx, woke) = channel();
        let job = PutJob::start(
            vec![
                item(src.clone(), DropOp::Copy),
                item(t.path().join("c"), DropOp::Copy),
            ],
            dest.clone(),
            move || {
                let _ = wtx.send(());
            },
        );
        let meter = job.meter.clone();
        run(job, woke);
        let got = meter.snapshot();
        assert_eq!((got.bytes, got.total_bytes), (2_508_000, 2_508_000));
        assert_eq!((got.items, got.total_items), (3, 3));
        assert_eq!(got.phase, Phase::Finishing, "a copy ends by flushing");
        assert_eq!(std::fs::read(dest.join("c")).unwrap().len(), 2_500_000);
    }

    #[test]
    fn a_drive_copy_with_a_failing_flush_reports_failure() {
        ONTO_A_DRIVE.set(Some(true));
        progress::FLUSH_FAULT.set(Some(progress::FlushFault::Eio));
        let t = tempfile::tempdir().unwrap();
        let dest = t.path().join("dest");
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(t.path().join("a"), "a").unwrap();
        let (wtx, woke) = channel();
        let job = PutJob::start(
            vec![item(t.path().join("a"), DropOp::Copy)],
            dest,
            move || {
                let _ = wtx.send(());
            },
        );
        let got = run(job, woke);
        assert!(
            matches!(
                got.as_slice(),
                [
                    PutEvent::Landed { index: 0, .. },
                    PutEvent::Unflushed { error: ops::PutError::Io(e) },
                    PutEvent::Finished,
                ] if e.raw_os_error() == Some(libc::EIO)
            ),
            "the item lands, then the flush's EIO comes before Finished: {got:?}"
        );
    }

    #[test]
    fn a_drive_flush_that_stops_answering_reports_unflushed() {
        ONTO_A_DRIVE.set(Some(true));
        let release: &'static std::sync::Barrier = Box::leak(Box::new(std::sync::Barrier::new(2)));
        progress::FLUSH_FAULT.set(Some(progress::FlushFault::Hang(release)));
        let t = tempfile::tempdir().unwrap();
        let dest = t.path().join("dest");
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(t.path().join("a"), "a").unwrap();
        let clock = Clock::held();
        let (wtx, woke) = channel();
        let job = PutJob::start_until(
            vec![item(t.path().join("a"), DropOp::Copy)],
            dest,
            Arc::default(),
            Duration::from_millis(100),
            clock.clone(),
            move || {
                let _ = wtx.send(());
            },
        );
        let got = run_held(job, woke, &clock, |m, _| {
            m.stirring().1 == progress::Rest::Flushing
        });
        release.wait();
        assert!(
            matches!(
                got.as_slice(),
                [
                    PutEvent::Landed { index: 0, .. },
                    PutEvent::Unflushed {
                        error: ops::PutError::NotResponding
                    },
                    PutEvent::Finished,
                ]
            ),
            "the item lands, then the hung flush is Unflushed, not Failed: {got:?}"
        );
    }

    #[test]
    fn a_drive_folder_that_cannot_be_read_is_flushed_through_the_folder_above() {
        use std::os::unix::fs::PermissionsExt;
        ONTO_A_DRIVE.set(Some(true));
        let t = tempfile::tempdir().unwrap();
        let dest = t.path().join("dest");
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(t.path().join("a"), "a").unwrap();
        std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(0o300)).unwrap();
        let (wtx, woke) = channel();
        let job = PutJob::start(
            vec![item(t.path().join("a"), DropOp::Copy)],
            dest.clone(),
            move || {
                let _ = wtx.send(());
            },
        );
        let got = run(job, woke);
        std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(
            matches!(
                got.as_slice(),
                [PutEvent::Landed { index: 0, .. }, PutEvent::Finished]
            ),
            "the item lands and the flush passes: {got:?}"
        );
    }

    #[test]
    fn a_copy_onto_the_internal_disk_ends_without_a_flush() {
        ONTO_A_DRIVE.set(Some(false));
        let t = tempfile::tempdir().unwrap();
        let dest = t.path().join("dest");
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(t.path().join("a"), "a").unwrap();
        let (wtx, woke) = channel();
        let job = PutJob::start(
            vec![item(t.path().join("a"), DropOp::Copy)],
            dest.clone(),
            move || {
                let _ = wtx.send(());
            },
        );
        let meter = job.meter.clone();
        run(job, woke);
        assert_eq!(meter.snapshot().phase, Phase::Copying);
        assert_eq!(std::fs::read(dest.join("a")).unwrap(), b"a");
    }

    #[test]
    fn a_move_within_a_drive_is_one_item_of_no_bytes_and_no_flush() {
        let t = tempfile::tempdir().unwrap();
        let dest = t.path().join("dest");
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(t.path().join("big"), vec![0; 100_000]).unwrap();
        let (wtx, woke) = channel();
        let job = PutJob::start(
            vec![item(t.path().join("big"), DropOp::Move)],
            dest.clone(),
            move || {
                let _ = wtx.send(());
            },
        );
        let meter = job.meter.clone();
        run(job, woke);
        let got = meter.snapshot();
        assert_eq!((got.total_bytes, got.total_items, got.items), (0, 1, 1));
        assert_eq!(got.phase, Phase::Copying);
    }

    #[test]
    fn a_paused_copy_holds_mid_file_and_a_cancel_removes_the_part() {
        let t = tempfile::tempdir().unwrap();
        let (src, dest) = (t.path().join("big"), t.path().join("dest"));
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(&src, vec![7; 3 << 20]).unwrap();
        let meter = Arc::new(Meter::default());
        meter.set_paused(true);
        let m = meter.clone();
        let to = dest.clone();
        let copy = std::thread::spawn(move || {
            progress::metered(&m, || {
                ops::put_in(&src, "big", false, &to, DropOp::Copy, &[], &|_| None)
            })
        });
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        while meter.snapshot().bytes == 0 && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(
            meter.snapshot().bytes,
            1 << 20,
            "held after the first chunk"
        );
        let names = || -> Vec<String> {
            let entries = std::fs::read_dir(&dest).unwrap().flatten();
            entries
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        };
        let held = names();
        assert!(
            matches!(&held[..], [part] if part.starts_with(".reprise-") && part.ends_with(".part")),
            "only a hidden part is there while paused, not big: {held:?}"
        );
        meter.cancel();
        assert!(copy.join().unwrap().is_err(), "a cancelled copy fails");
        assert!(names().is_empty(), "and leaves no part behind");
    }

    #[test]
    fn cancel_skips_the_rest() {
        let t = tempfile::tempdir().unwrap();
        let dest = t.path().join("dest");
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(t.path().join("a.txt"), "").unwrap();
        let (wtx, woke) = channel();
        let job = PutJob::start(
            vec![item(t.path().join("a.txt"), DropOp::Copy)],
            dest.clone(),
            move || {
                let _ = wtx.send(());
            },
        );
        job.cancel();
        let got = run(job, woke);
        assert!(matches!(got.last(), Some(PutEvent::Finished)));
        assert!(got.len() <= 2);
    }

    /// A shortcut item whose text waits on `gate`: a call that blocks until the test lets it go.
    fn stuck(src: PathBuf, gate: std::sync::mpsc::Receiver<()>) -> PutItem {
        let gate = std::sync::Mutex::new(gate);
        PutItem {
            shortcut: Box::new(move |_| {
                let _ = gate.lock().unwrap().recv();
                Some(String::new())
            }),
            ..item(src, DropOp::Shortcut)
        }
    }

    #[test]
    fn a_put_that_stops_answering_fails_as_not_responding_and_finishes() {
        let t = tempfile::tempdir().unwrap();
        std::fs::write(t.path().join("a.txt"), "a").unwrap();
        let dest = t.path().join("dest");
        std::fs::create_dir_all(&dest).unwrap();
        let (release, gate) = channel();
        let clock = Clock::held();
        let (wtx, woke) = channel();
        let job = PutJob::start_until(
            vec![
                item(t.path().join("a.txt"), DropOp::Copy),
                stuck(t.path().join("a.txt"), gate),
            ],
            dest,
            Arc::default(),
            Duration::from_millis(300),
            clock.clone(),
            move || {
                let _ = wtx.send(());
            },
        );
        let meter = job.meter().clone();
        let got = run_held(job, woke, &clock, |m, got| {
            m.at() == 1 && matches!(got, [PutEvent::Landed { index: 0, .. }])
        });
        assert!(
            matches!(
                got.as_slice(),
                [
                    PutEvent::Landed { index: 0, .. },
                    PutEvent::Failed {
                        index: 1,
                        error: ops::PutError::NotResponding,
                        ..
                    },
                    PutEvent::Finished,
                ]
            ),
            "a.txt lands, the stuck shortcut fails as not responding, then Finished: {got:?}"
        );
        assert!(
            meter.cancelled(),
            "the stuck call stops the put once it returns"
        );
        release.send(()).unwrap();
    }

    #[test]
    fn a_put_that_gave_up_settles_once_its_stuck_call_returns() {
        let t = tempfile::tempdir().unwrap();
        std::fs::write(t.path().join("a.txt"), "a").unwrap();
        let dest = t.path().join("dest");
        std::fs::create_dir_all(&dest).unwrap();
        let (release, gate) = channel();
        let (wtx, woke) = channel();
        let mut job = PutJob::start_until(
            vec![stuck(t.path().join("a.txt"), gate)],
            dest,
            Arc::default(),
            Duration::from_millis(300),
            Clock::Real,
            move || {
                let _ = wtx.send(());
            },
        );
        while !job.is_finished() {
            woke.recv_timeout(Duration::from_secs(60)).expect("a wake");
            job.poll();
        }
        assert!(!job.settled(), "the stuck call is still out");
        release.send(()).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        while !job.settled() {
            woke.recv_timeout(deadline - std::time::Instant::now())
                .expect("a wake as the thread returns");
        }
    }

    #[test]
    fn a_put_that_gave_up_makes_nothing_once_its_stuck_call_returns() {
        let t = tempfile::tempdir().unwrap();
        std::fs::write(t.path().join("a.txt"), "a").unwrap();
        let dest = t.path().join("dest");
        std::fs::create_dir_all(&dest).unwrap();
        let (release, gate) = channel();
        let (wtx, woke) = channel();
        let mut job = PutJob::start_until(
            vec![stuck(t.path().join("a.txt"), gate)],
            dest.clone(),
            Arc::default(),
            Duration::from_millis(300),
            Clock::Real,
            move || {
                let _ = wtx.send(());
            },
        );
        while !job.is_finished() {
            woke.recv_timeout(Duration::from_secs(60)).expect("a wake");
            job.poll();
        }
        release.send(()).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        while !job.settled() {
            woke.recv_timeout(deadline - std::time::Instant::now())
                .expect("a wake as the thread returns");
        }
        let landed: Vec<_> = std::fs::read_dir(&dest).unwrap().flatten().collect();
        assert!(landed.is_empty(), "no shortcut lands: {landed:?}");
    }

    #[test]
    fn a_copy_that_gave_up_in_its_landing_rename_takes_it_back_once_it_returns() {
        let t = tempfile::tempdir().unwrap();
        std::fs::write(t.path().join("big.bin"), "data").unwrap();
        std::fs::create_dir_all(t.path().join("Photos/2026")).unwrap();
        std::fs::write(t.path().join("Photos/2026/a.jpg"), "jpeg").unwrap();
        for name in ["big.bin", "Photos"] {
            let dest = t.path().join(format!("phone-{name}"));
            std::fs::create_dir_all(&dest).unwrap();
            let landing = dest.join(name);
            crate::testfs::dead::stop(&landing);
            let (wtx, woke) = channel();
            let mut job = PutJob::start_until(
                vec![item(t.path().join(name), DropOp::Copy)],
                dest.clone(),
                Arc::default(),
                Duration::from_millis(300),
                Clock::Real,
                move || {
                    let _ = wtx.send(());
                },
            );
            let mut got = Vec::new();
            while !job.is_finished() {
                woke.recv_timeout(Duration::from_secs(60)).expect("a wake");
                got.extend(job.poll());
            }
            assert!(
                matches!(
                    got.as_slice(),
                    [
                        PutEvent::Failed {
                            index: 0,
                            error: ops::PutError::NotResponding,
                            ..
                        },
                        PutEvent::Finished,
                    ]
                ),
                "the copy of {name} fails as not responding: {got:?}"
            );
            crate::testfs::dead::resume(&landing);
            let deadline = std::time::Instant::now() + Duration::from_secs(60);
            while !job.settled() {
                woke.recv_timeout(deadline - std::time::Instant::now())
                    .expect("a wake as the thread returns");
            }
            let left: Vec<_> = std::fs::read_dir(&dest).unwrap().flatten().collect();
            assert!(
                left.is_empty(),
                "neither {name} nor its part stays: {left:?}"
            );
        }
    }

    /// Runs `items` into `dest` with the call `step` on `at` held past the job's deadline, checks
    /// that the job failed as not responding, then lets the call go and returns the job once its
    /// thread returned.
    fn gave_up_at(items: Vec<PutItem>, dest: &Path, step: &'static str, at: &Path) -> PutJob {
        gave_up_at_then(items, dest, step, at, || {})
    }

    /// [`gave_up_at`], running `meanwhile` after the give-up, before the call goes on.
    fn gave_up_at_then(
        items: Vec<PutItem>,
        dest: &Path,
        step: &'static str,
        at: &Path,
        meanwhile: impl FnOnce(),
    ) -> PutJob {
        crate::testfs::dead::hold(step, at);
        let (wtx, woke) = channel();
        let mut job = PutJob::start_until(
            items,
            dest.to_path_buf(),
            Arc::default(),
            Duration::from_millis(300),
            Clock::Real,
            move || {
                let _ = wtx.send(());
            },
        );
        let mut got = Vec::new();
        while !job.is_finished() {
            woke.recv_timeout(Duration::from_secs(60)).expect("a wake");
            got.extend(job.poll());
        }
        assert!(
            matches!(
                got.as_slice(),
                [
                    PutEvent::Failed {
                        index: 0,
                        error: ops::PutError::NotResponding,
                        ..
                    },
                    PutEvent::Finished,
                ]
            ),
            "fails as not responding: {got:?}"
        );
        meanwhile();
        crate::testfs::dead::let_go(step, at);
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        while !job.settled() {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            woke.recv_timeout(left)
                .expect("a wake as the thread returns");
        }
        job
    }

    fn names(dir: &Path) -> Vec<OsString> {
        let mut names: Vec<_> = (std::fs::read_dir(dir).unwrap().flatten())
            .map(|e| e.file_name())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_replace_that_gave_up_in_its_swap_puts_the_original_back() {
        for op in [DropOp::Copy, DropOp::Move] {
            let t = tempfile::tempdir().unwrap();
            let (src, dest) = (t.path().join("src"), t.path().join("dest"));
            std::fs::create_dir_all(&src).unwrap();
            std::fs::create_dir_all(&dest).unwrap();
            std::fs::write(src.join("x.txt"), "new").unwrap();
            std::fs::write(dest.join("x.txt"), "old").unwrap();
            let replacing = PutItem {
                replace: crate::replace::Seen::of(&dest.join("x.txt")).map(|seen| {
                    crate::replace::Replacing {
                        seen,
                        files: Default::default(),
                        gone: [PathBuf::new()].into(),
                        ..Default::default()
                    }
                }),
                ..item(src.join("x.txt"), op)
            };
            let mut job = gave_up_at(vec![replacing], &dest, "exchange", &dest.join("x.txt"));
            assert!(job.late().is_empty(), "{op:?}: nothing landed late");
            assert_eq!(
                std::fs::read_to_string(dest.join("x.txt")).unwrap(),
                "old",
                "{op:?}"
            );
            assert_eq!(names(&dest), ["x.txt"], "{op:?}: no part stays");
            assert_eq!(
                std::fs::read_to_string(src.join("x.txt")).unwrap(),
                "new",
                "{op:?}"
            );
        }
    }

    #[test]
    fn a_give_up_on_an_item_that_landed_meanwhile_falls_on_the_next_item() {
        let polled = |order: &[usize]| {
            let (tx, events) = channel();
            let mut job = PutJob {
                events,
                meter: Arc::default(),
                finished: false,
                settled: Arc::default(),
                landed: Vec::new(),
                order: Arc::new(OnceLock::from(order.to_vec())),
                filled: Arc::default(),
            };
            let landed = PutEvent::Landed {
                index: 0,
                landed: "x.txt".into(),
                id: None,
                copied: None,
                replaced: false,
                overtaken: false,
                unlisted: false,
                left: Default::default(),
                over: Default::default(),
                relinked: None,
            };
            let not_responding = PutEvent::Failed {
                index: 0,
                error: ops::PutError::NotResponding,
                merged: false,
                inside: false,
            };
            for ev in [landed, not_responding, PutEvent::Finished] {
                tx.send(ev).unwrap();
            }
            job.poll()
        };
        let got = polled(&[0, 1, 2]);
        assert!(
            matches!(
                got.as_slice(),
                [
                    PutEvent::Landed { index: 0, .. },
                    PutEvent::Failed {
                        index: 1,
                        error: ops::PutError::NotResponding,
                        ..
                    },
                    PutEvent::Finished
                ]
            ),
            "a batch of three stops after the first, failing: {got:?}"
        );
        let got = polled(&[0]);
        assert!(
            matches!(
                got.as_slice(),
                [PutEvent::Landed { index: 0, .. }, PutEvent::Finished]
            ),
            "a batch of one landed whole: {got:?}"
        );
        let got = polled(&[2, 0, 1]);
        assert!(
            matches!(got[1], PutEvent::Failed { index: 1, .. }),
            "the item put after it: {got:?}"
        );
        let got = polled(&[1, 2, 0]);
        assert_eq!(got.len(), 2, "the last one put has none after it: {got:?}");
    }

    #[test]
    fn a_swap_back_that_brings_back_another_writers_save_keeps_it_beside() {
        for op in [DropOp::Copy, DropOp::Move] {
            let t = tempfile::tempdir().unwrap();
            let (src, dest) = (t.path().join("src"), t.path().join("dest"));
            std::fs::create_dir_all(&src).unwrap();
            std::fs::create_dir_all(&dest).unwrap();
            std::fs::write(src.join("x.txt"), "new").unwrap();
            std::fs::write(dest.join("x.txt"), "old").unwrap();
            let replacing = PutItem {
                replace: crate::replace::Seen::of(&dest.join("x.txt")).map(|seen| {
                    crate::replace::Replacing {
                        seen,
                        files: Default::default(),
                        gone: [PathBuf::new()].into(),
                        ..Default::default()
                    }
                }),
                ..item(src.join("x.txt"), op)
            };
            let x = dest.join("x.txt");
            let mut job = gave_up_at_then(vec![replacing], &dest, "exchange", &x, || {
                std::fs::write(dest.join("saving"), "saved").unwrap();
                std::fs::rename(dest.join("saving"), &x).unwrap();
            });
            assert!(job.late().is_empty(), "{op:?}: nothing landed late");
            assert_eq!(std::fs::read_to_string(&x).unwrap(), "old", "{op:?}");
            assert_eq!(
                std::fs::read_to_string(dest.join("x (2).txt")).unwrap(),
                "saved",
                "{op:?}: the save is kept beside"
            );
            assert_eq!(
                names(&dest),
                ["x (2).txt", "x.txt"],
                "{op:?}: no part stays"
            );
        }
    }

    #[test]
    fn a_move_that_gave_up_in_its_rename_moves_back() {
        let t = tempfile::tempdir().unwrap();
        let (src, dest) = (t.path().join("src"), t.path().join("dest"));
        std::fs::create_dir_all(src.join("Photos")).unwrap();
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(src.join("x.txt"), "x").unwrap();
        for name in ["x.txt", "Photos"] {
            let mut job = gave_up_at(
                vec![item(src.join(name), DropOp::Move)],
                &dest,
                "rename",
                &dest.join(name),
            );
            assert!(job.late().is_empty(), "{name}: nothing landed late");
            assert!(names(&dest).is_empty(), "{name} is not in the destination");
        }
        assert_eq!(names(&src), ["Photos", "x.txt"], "both are where they were");
    }

    #[test]
    fn a_folder_copy_whose_landing_another_writer_added_to_deep_inside_after_the_give_up_stays() {
        let t = tempfile::tempdir().unwrap();
        let (src, dest) = (t.path().join("src"), t.path().join("dest"));
        std::fs::create_dir_all(src.join("Photos/2024")).unwrap();
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(src.join("Photos/2024/a.jpg"), "jpeg").unwrap();
        let at = dest.join("Photos");
        let mut job = gave_up_at_then(
            vec![item(src.join("Photos"), DropOp::Copy)],
            &dest,
            "rename",
            &at,
            || {
                crate::testfs::dead::reached_soon("rename", &at);
                std::fs::write(at.join("2024/theirs.jpg"), "theirs").unwrap();
            },
        );
        let late = job.late();
        assert!(
            matches!(late.as_slice(), [PutEvent::Landed { index: 0, landed, .. }] if landed == "Photos"),
            "{late:?}"
        );
        assert_eq!(
            names(&at.join("2024")),
            ["a.jpg", "theirs.jpg"],
            "their file stays"
        );
    }

    #[test]
    fn a_folder_copy_whose_landing_another_writer_added_to_after_the_give_up_stays() {
        let t = tempfile::tempdir().unwrap();
        let (src, dest) = (t.path().join("src"), t.path().join("dest"));
        std::fs::create_dir_all(src.join("Photos")).unwrap();
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(src.join("Photos/a.jpg"), "jpeg").unwrap();
        let at = dest.join("Photos");
        let mut job = gave_up_at_then(
            vec![item(src.join("Photos"), DropOp::Copy)],
            &dest,
            "rename",
            &at,
            || {
                crate::testfs::dead::reached_soon("rename", &at);
                std::fs::write(at.join("theirs.jpg"), "theirs").unwrap();
            },
        );
        let late = job.late();
        assert!(
            matches!(late.as_slice(), [PutEvent::Landed { index: 0, landed, .. }] if landed == "Photos"),
            "{late:?}"
        );
        assert_eq!(names(&at), ["a.jpg", "theirs.jpg"], "their file stays");
    }

    #[test]
    fn a_folder_copy_whose_landing_another_writer_added_to_within_its_folder_time_stays() {
        let t = tempfile::tempdir().unwrap();
        let (src, dest) = (t.path().join("src"), t.path().join("dest"));
        std::fs::create_dir_all(src.join("Photos/2024")).unwrap();
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(src.join("Photos/2024/a.jpg"), "jpeg").unwrap();
        let at = dest.join("Photos");
        let mut job = gave_up_at_then(
            vec![item(src.join("Photos"), DropOp::Copy)],
            &dest,
            "rename",
            &at,
            || {
                crate::testfs::dead::reached_soon("rename", &at);
                // A drive with whole-second times shows the folder's time unchanged.
                let folder = at.join("2024");
                let time = std::fs::metadata(&folder).unwrap().modified().unwrap();
                std::fs::write(folder.join("theirs.jpg"), "theirs").unwrap();
                let times = std::fs::FileTimes::new().set_modified(time);
                std::fs::File::open(&folder)
                    .unwrap()
                    .set_times(times)
                    .unwrap();
            },
        );
        let late = job.late();
        assert!(
            matches!(late.as_slice(), [PutEvent::Landed { index: 0, landed, .. }] if landed == "Photos"),
            "{late:?}"
        );
        assert_eq!(
            names(&at.join("2024")),
            ["a.jpg", "theirs.jpg"],
            "their file stays"
        );
    }

    #[test]
    fn a_folder_copy_whose_landed_file_another_writer_edited_in_place_after_the_give_up_stays() {
        let t = tempfile::tempdir().unwrap();
        let (src, dest) = (t.path().join("src"), t.path().join("dest"));
        std::fs::create_dir_all(src.join("Photos")).unwrap();
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(src.join("Photos/a.jpg"), "jpeg").unwrap();
        let at = dest.join("Photos");
        let mut job = gave_up_at_then(
            vec![item(src.join("Photos"), DropOp::Copy)],
            &dest,
            "rename",
            &at,
            || {
                crate::testfs::dead::reached_soon("rename", &at);
                std::fs::write(at.join("a.jpg"), "jpeg, edited").unwrap();
            },
        );
        let late = job.late();
        assert!(
            matches!(late.as_slice(), [PutEvent::Landed { index: 0, landed, .. }] if landed == "Photos"),
            "{late:?}"
        );
        assert_eq!(
            std::fs::read_to_string(at.join("a.jpg")).unwrap(),
            "jpeg, edited",
            "their edit stays"
        );
    }

    #[test]
    fn a_put_whose_name_another_writer_took_after_the_give_up_leaves_theirs_and_lands_late() {
        for op in [DropOp::Copy, DropOp::Move] {
            let t = tempfile::tempdir().unwrap();
            let (src, dest) = (t.path().join("src"), t.path().join("dest"));
            std::fs::create_dir_all(&src).unwrap();
            std::fs::create_dir_all(&dest).unwrap();
            std::fs::write(src.join("x.txt"), "ours").unwrap();
            let at = dest.join("x.txt");
            let mut job = gave_up_at_then(
                vec![item(src.join("x.txt"), op)],
                &dest,
                "rename",
                &at,
                || {
                    let theirs = dest.join("theirs.tmp");
                    std::fs::write(&theirs, "theirs").unwrap();
                    std::fs::rename(&theirs, &at).unwrap();
                },
            );
            let late = job.late();
            assert!(
                matches!(late.as_slice(), [PutEvent::Landed { index: 0, landed, .. }] if landed == "x.txt"),
                "{op:?}: {late:?}"
            );
            assert_eq!(std::fs::read_to_string(&at).unwrap(), "theirs", "{op:?}");
            let left: &[&str] = if op == DropOp::Copy { &["x.txt"] } else { &[] };
            assert_eq!(
                names(&src),
                left,
                "{op:?}: their file is not taken into the source"
            );
        }
    }

    #[test]
    fn a_merge_that_gave_up_part_way_lands_late_naming_what_it_did_not_merge() {
        for op in [DropOp::Copy, DropOp::Move] {
            let t = tempfile::tempdir().unwrap();
            let (src, dest) = (t.path().join("src"), t.path().join("dest"));
            std::fs::create_dir_all(src.join("F")).unwrap();
            std::fs::create_dir_all(dest.join("F")).unwrap();
            for n in ["a.txt", "b.txt", "c.txt"] {
                std::fs::write(src.join("F").join(n), n).unwrap();
            }
            let merging = PutItem {
                replace: crate::replace::Seen::of(&dest.join("F")).map(|seen| {
                    crate::replace::Replacing {
                        seen,
                        files: Default::default(),
                        gone: [PathBuf::new()].into(),
                        ..Default::default()
                    }
                }),
                ..item(src.join("F"), op)
            };
            let mut job = gave_up_at(vec![merging], &dest, "rename", &dest.join("F/b.txt"));
            let late = job.late();
            let [
                PutEvent::Landed {
                    index: 0,
                    landed,
                    left,
                    ..
                },
            ] = late.as_slice()
            else {
                panic!("{op:?}: {late:?}");
            };
            assert_eq!(landed, "F", "{op:?}");
            let named: Vec<_> = left
                .named
                .iter()
                .map(|l| (l.path.clone(), l.why.clone()))
                .collect();
            assert_eq!(
                named,
                [
                    (PathBuf::from("b.txt"), ops::Why::Stopped),
                    (PathBuf::from("c.txt"), ops::Why::Stopped)
                ],
                "{op:?}"
            );
            assert_eq!(
                names(&dest.join("F")),
                ["a.txt"],
                "{op:?}: what merged stays"
            );
            let stays: &[&str] = match op {
                DropOp::Move => &["b.txt", "c.txt"],
                _ => &["a.txt", "b.txt", "c.txt"],
            };
            assert_eq!(names(&src.join("F")), stays, "{op:?}");
        }
    }

    #[test]
    fn a_move_to_another_drive_that_kept_a_changed_file_lands_as_a_copy() {
        let (other, t) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let src = t.path().join("x.txt");
        std::fs::write(&src, "old").unwrap();
        let at = other.path().join("x.txt");
        crate::testfs::dead::hold("rename", &at);
        let (wtx, woke) = channel();
        crate::trash::CROSS_MOUNTS.set(true);
        let job = PutJob::start(
            vec![item(src.clone(), DropOp::Move)],
            other.path().into(),
            move || {
                let _ = wtx.send(());
            },
        );
        crate::trash::CROSS_MOUNTS.set(false);
        crate::testfs::dead::reached_soon("rename", &at);
        std::fs::write(&src, "newer and longer").unwrap();
        crate::testfs::dead::let_go("rename", &at);
        let events = run(job, woke);
        let [PutEvent::Landed { copied, left, .. }, PutEvent::Finished] = events.as_slice() else {
            panic!("{events:?}");
        };
        assert_eq!(left.stayed, ops::Stayed::Whole);
        assert!(
            copied.is_some(),
            "its Undo removes the copy as a copy's does"
        );
        assert_eq!(std::fs::read_to_string(&src).unwrap(), "newer and longer");
    }

    #[test]
    fn a_copy_that_cannot_be_removed_after_the_give_up_lands_late() {
        use std::os::unix::fs::PermissionsExt;
        if !crate::testfs::modes_bind() {
            return;
        }
        let t = tempfile::tempdir().unwrap();
        let (src, dest) = (t.path().join("src"), t.path().join("dest"));
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(src.join("x.txt"), "x").unwrap();
        let mode = |m| std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(m)).unwrap();
        let mut job = gave_up_at_then(
            vec![item(src.join("x.txt"), DropOp::Copy)],
            &dest,
            "rename",
            &dest.join("x.txt"),
            || mode(0o555),
        );
        mode(0o755);
        let late = job.late();
        assert!(
            matches!(late.as_slice(), [PutEvent::Landed { index: 0, landed, .. }] if landed == "x.txt"),
            "{late:?}"
        );
        assert_eq!(std::fs::read_to_string(dest.join("x.txt")).unwrap(), "x");
    }

    #[test]
    fn an_item_that_landed_before_its_job_gave_up_is_reported_late_and_stays() {
        let t = tempfile::tempdir().unwrap();
        let (src, dest) = (t.path().join("src"), t.path().join("dest"));
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(src.join("x.txt"), "x").unwrap();
        let mut job = gave_up_at(
            vec![item(src.join("x.txt"), DropOp::Copy)],
            &dest,
            "landed",
            &dest.join("x.txt"),
        );
        let late = job.late();
        assert!(
            matches!(late.as_slice(), [PutEvent::Landed { index: 0, landed, .. }] if landed == "x.txt"),
            "{late:?}"
        );
        assert_eq!(std::fs::read_to_string(dest.join("x.txt")).unwrap(), "x");
    }

    #[test]
    fn a_link_into_a_stopped_mount_moves_without_asking_the_mount() {
        use crate::testfs::dead;
        let t = tempfile::tempdir().unwrap();
        let mount = t.path().join("mount");
        let (desktop, dest) = (t.path().join("Desktop"), t.path().join("Documents"));
        for d in [&mount.join("sub"), &desktop, &dest] {
            std::fs::create_dir_all(d).unwrap();
        }
        let link = desktop.join("Sub");
        std::os::unix::fs::symlink(mount.join("sub"), &link).unwrap();
        dead::stop(&mount);
        let (wtx, woke) = channel();
        let job = PutJob::start_until(
            vec![item(link.clone(), DropOp::Move)],
            dest.clone(),
            Arc::default(),
            Duration::from_millis(300),
            Clock::held(),
            move || {
                let _ = wtx.send(());
            },
        );
        let got = run(job, woke);
        dead::resume(&mount);
        assert!(
            matches!(
                got.as_slice(),
                [PutEvent::Landed { .. }, PutEvent::Finished]
            ),
            "the link lands: {got:?}"
        );
        assert!(std::fs::symlink_metadata(dest.join("Sub")).is_ok_and(|m| m.is_symlink()));
        assert!(std::fs::symlink_metadata(&link).is_err());
    }

    #[test]
    fn a_paused_put_is_not_taken_for_one_that_stopped_answering() {
        let t = tempfile::tempdir().unwrap();
        std::fs::write(t.path().join("a.txt"), "a").unwrap();
        let dest = t.path().join("dest");
        std::fs::create_dir_all(&dest).unwrap();
        let (release, gate) = channel();
        let (wtx, woke) = channel();
        let meter = Arc::new(Meter::default());
        meter.set_paused(true);
        let clock = Clock::held();
        let deadline = Duration::from_millis(500);
        let job = PutJob::start_until(
            vec![
                stuck(t.path().join("a.txt"), gate),
                item(t.path().join("a.txt"), DropOp::Copy),
            ],
            dest.clone(),
            meter,
            deadline,
            clock.clone(),
            move || {
                let _ = wtx.send(());
            },
        );
        release.send(()).unwrap();
        let until = std::time::Instant::now() + Duration::from_secs(60);
        while !job.meter().parked() {
            assert!(
                std::time::Instant::now() < until,
                "the job parks in the pause"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
        clock.advance(deadline * 3);
        std::thread::sleep(deadline * 3);
        job.set_paused(false);
        let got = run(job, woke);
        assert!(
            matches!(
                got.as_slice(),
                [
                    PutEvent::Landed { index: 0, .. },
                    PutEvent::Landed { index: 1, .. },
                    PutEvent::Finished,
                ]
            ),
            "a pause three deadlines long fails nothing: {got:?}"
        );
        assert!(dest.join("a.txt").exists());
    }

    #[test]
    fn a_paused_put_let_go_is_cancelled_and_its_threads_end() {
        let t = tempfile::tempdir().unwrap();
        std::fs::write(t.path().join("a.txt"), "a").unwrap();
        let dest = t.path().join("dest");
        std::fs::create_dir_all(&dest).unwrap();
        let (wtx, woke) = channel();
        let meter = Arc::new(Meter::default());
        meter.set_paused(true);
        let job = PutJob::start_until(
            vec![item(t.path().join("a.txt"), DropOp::Copy)],
            dest.clone(),
            meter.clone(),
            ACTION_DEADLINE,
            Clock::Real,
            move || {
                let _ = wtx.send(());
            },
        );
        let until = std::time::Instant::now() + Duration::from_secs(60);
        while !meter.parked() {
            assert!(std::time::Instant::now() < until, "the paused put parks");
            std::thread::sleep(Duration::from_millis(2));
        }
        drop(job);
        assert!(
            crate::testfs::released(&woke, Duration::from_secs(60)),
            "the put's thread and its watch end"
        );
        assert!(meter.cancelled(), "the put is cancelled");
        assert!(!dest.join("a.txt").exists(), "nothing lands");
    }
}
