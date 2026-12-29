//! File operations off the caller's thread. A [`PutJob`] runs a batch of [`ops::put_in`] calls on
//! its own thread, reports each item as it lands and counts its progress ([`crate::progress`]);
//! cancel stops it inside a file; one stuck for
//! [`ACTION_DEADLINE`](crate::deadline::ACTION_DEADLINE) fails as not responding.
//! The host polls from its loop, and quits only once the job [`PutJob::settled`]. A stuck call
//! that returns after the give-up takes back what it did where it can; an item that landed
//! anyway comes through [`PutJob::late`].

#[cfg(test)]
use crate::deadline::ACTION_DEADLINE;
use crate::ops::{self, DropOp};
use crate::progress::{self, Cause, Clock, Decision, Meter, Phase, Totals, drive_of};
use crate::replace::Replacing;
use crate::trash::Bins;
use crate::undo::{Filled, SharedUndo, Undoable};
use reprisebus::mutex::lock;
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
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
}

impl PutItem {
    /// Replaces nothing, and has no text for a shortcut.
    pub fn new(src: PathBuf, display_name: &str, op: DropOp) -> PutItem {
        PutItem {
            src,
            display_name: display_name.into(),
            is_app: false,
            tell: None,
            op,
            shortcut: Box::new(|_| None),
            replace: None,
            sub: None,
        }
    }

    pub fn folder(&self, dir: &Path) -> PathBuf {
        self.sub.as_ref().map_or_else(|| dir.into(), |s| dir.join(s))
    }
}

/// What a [`PutJob`] puts.
pub struct Batch {
    pub items: Vec<PutItem>,
    /// Where the files the items replace go.
    pub bins: Option<Bins>,
    /// Where the host records what the put did. Until it has, nothing in `bins` makes room
    /// ([`PutJob::filled`]).
    pub history: Option<SharedUndo>,
    /// The put's folder as its question had it; else as the put begins.
    pub target: Option<ops::Target>,
}

impl From<Vec<PutItem>> for Batch {
    fn from(items: Vec<PutItem>) -> Batch {
        Batch { items, bins: None, history: None, target: None }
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
    Landed {
        index: usize,
        /// Under the put's folder: the name alone but for a [`PutItem::sub`].
        landed: OsString,
        id: Option<crate::undo::ItemId>,
        /// None for a move, but for one whose source stayed whole ([`ops::Stayed::Whole`]).
        copied: Option<crate::undo::Landed>,
        replaced: bool,
        unlisted: bool,
        /// What a copy left out or a move left where it was.
        left: ops::LeftOut,
        /// What a landing that `replaced` an item went over.
        over: ops::Over,
        /// What a moved link said before it got a new text, for its Undo.
        relinked: Option<PathBuf>,
    },
    /// `merged`: part of a folder merge landed and stays, told of before as [`PutEvent::Did`].
    /// `inside`: it is about an entry in the item, which [`ops::LeftOut`] names if it stays.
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
    /// coming in is beside it as `name`. Comes after that one's [`PutEvent::Landed`].
    Beside {
        path: PathBuf,
        name: OsString,
    },
    /// The item at `path` that was to be replaced is still there, beside its own name as `name`, as
    /// another file holds that by now ([`ops::Over::kept`]).
    OldBeside {
        path: PathBuf,
        name: OsString,
    },
    /// The drive did not confirm writing what landed: a flush of it failed or stopped answering.
    /// Comes after the last item's event.
    Unflushed {
        error: ops::PutError,
    },
    /// Copies that landed on a drive without a journal before it was unplugged. Comes before
    /// [`PutEvent::Finished`]. `ntfs` for an NTFS drive.
    Unsure {
        paths: Vec<PathBuf>,
        ntfs: bool,
    },
    /// Hidden parts of failed items that could not be removed, as their drive, `ntfs` for an NTFS
    /// one, went away. Comes before [`PutEvent::Finished`], or late.
    Unfinished {
        paths: Vec<PathBuf>,
        ntfs: bool,
    },
    /// The drive or server refused copies the dates of what they are copies of. Comes before
    /// [`PutEvent::Finished`].
    Undated,
    Finished,
}

pub struct PutJob {
    events: Receiver<PutEvent>,
    meter: Arc<Meter>,
    finished: bool,
    settled: Arc<AtomicBool>,
    /// Set while a put that may replace files runs, and until the host takes it.
    filled: Arc<Mutex<Option<Filled>>>,
    places: Arc<Mutex<Vec<ops::Target>>>,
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
    (ops::at::led_to(dir).ancestors().skip(1))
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
            let path = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_PATH).open(dir);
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
    let error = m.flush_error()?;
    Some(ops::PutError::Io(crate::places::drive_away(dir).unwrap_or(error)))
}

/// Marks the job's thread returned and wakes the host, on every way out of the thread.
pub(crate) struct Settle<W: Fn()> {
    pub(crate) settled: Arc<AtomicBool>,
    pub(crate) wake: Arc<W>,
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
    if !landing.replaced && landing.name != name.as_os_str() {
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
        let Batch { items, bins, history, target } = batch.into();
        let (tx, events) = mpsc::channel();
        let wake = Arc::new(wake);
        let ended = Arc::new(AtomicBool::new(false));
        let failures =
            Arc::new(Failures { tx: tx.clone(), ended: ended.clone(), give_up: Arc::default() });
        let (watch_tx, watch_wake, give_up) = (tx.clone(), wake.clone(), failures.give_up.clone());
        progress::watch(&meter, &ended, deadline, clock, "put", move |m| {
            let mut give_up = lock(&give_up);
            let error = ops::PutError::NotResponding;
            let _ = watch_tx.send(match m.phase() {
                Phase::Finishing => PutEvent::Unflushed { error },
                _ => {
                    PutEvent::Failed { index: m.at(), error, merged: give_up.merged, inside: false }
                }
            });
            let _ = watch_tx.send(PutEvent::Finished);
            give_up.sent = true;
            (*watch_wake)();
        });
        let m = meter.clone();
        let filled: Arc<Mutex<Option<Filled>>> = Arc::default();
        let fills = filled.clone();
        let places: Arc<Mutex<Vec<ops::Target>>> = Arc::default();
        let noted = places.clone();
        let settled = Arc::new(AtomicBool::new(false));
        let settle = Settle { settled: settled.clone(), wake: wake.clone() };
        #[cfg(test)]
        let cross_mounts = crate::trash::CROSS_MOUNTS.get();
        #[cfg(test)]
        let (onto_a_drive, fs_type) = (ONTO_A_DRIVE.get(), ops::FS_TYPE.get());
        #[cfg(test)]
        let (lost, times_fail) = (ops::LOST.get(), ops::TIMES_FAIL.get());
        #[cfg(test)]
        let (after_swap, no_exchange) = (ops::AFTER_SWAP.get(), ops::NO_EXCHANGE.get());
        #[cfg(test)]
        let flush_fault = progress::FLUSH_FAULT.get();
        #[cfg(test)]
        let pulled = crate::places::PULLED.with_borrow(Clone::clone);
        reprisebus::thread::start("reprisefs-put", move || {
            #[cfg(test)]
            crate::trash::CROSS_MOUNTS.set(cross_mounts);
            #[cfg(test)]
            ONTO_A_DRIVE.set(onto_a_drive);
            #[cfg(test)]
            ops::FS_TYPE.set(fs_type);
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
            #[cfg(test)]
            crate::places::PULLED.set(pulled);
            let _settle = settle;
            let stop = &m.cancel;
            ops::collect_left();
            let finish = || {
                if ops::take_undated() && !m.cancelled() {
                    let _ = tx.send(PutEvent::Undated);
                }
                let paths = progress::metered(&m, || ops::settle_left(stop));
                if !paths.is_empty() {
                    let ntfs = ops::on_ntfs(&paths[0]);
                    let _ = tx.send(PutEvent::Unfinished { paths, ntfs });
                }
                // A Cancel does not wait for the drive. Else the program can end with the event.
                if !m.cancelled() {
                    progress::metered(&m, ops::end_builds);
                }
                if !ended.swap(true, Ordering::AcqRel) {
                    let _ = tx.send(PutEvent::Finished);
                    (*wake)();
                }
            };
            let Some((sizes, says)) = items
                .iter()
                .enumerate()
                .map(|(index, it)| {
                    m.set_at(index);
                    let t = item_totals(it, &dir, &m);
                    m.add_totals(t.unwrap_or_default());
                    // A slow server would answer a second pass as slowly.
                    Some((t?, progress::metered(&m, || ops::links::says(it))))
                })
                .collect::<Option<(Vec<Totals>, Vec<Option<PathBuf>>)>>()
            else {
                finish();
                return;
            };
            m.set_phase(Phase::Copying);
            let target = target.unwrap_or_else(|| ops::Target::of(&dir));
            let moved = items.iter().filter(|it| it.op == DropOp::Move);
            let from: BTreeSet<_> = moved.filter_map(|it| it.src.parent()).collect();
            // Before the first item goes: Undo puts each back where it was then.
            let from = progress::metered(&m, || {
                let read = from.into_iter().inspect(|_| progress::step()).map(ops::Target::of);
                read.collect::<Vec<_>>()
            });
            lock(&noted).extend(std::iter::once(target.clone()).chain(from));
            let mut flush_dir = open_for_flush(&dir);
            let mut drive = drive_of(&dir);
            let mut any_landed = false;
            // The mount of `flush_dir`, the copies landed under it, and those of the ones before.
            let mut on = ops::mounted(&dir);
            let (mut copied, mut unsure) = (Vec::new(), Vec::new());
            let mut folders: std::collections::HashMap<Option<&str>, Folder> = Default::default();
            let mut done = Totals::default();
            let mut wrote = false;
            let answered = ops::Answered::into(&dir);
            let turns = ops::links::turns(&items, &says);
            let mut landed_as: std::collections::HashMap<usize, (OsString, _)> = Default::default();
            let needs_bins = |it: &PutItem| {
                bins.is_some() && it.replace.is_some() || crate::trash::names_bin_entry(&it.src)
            };
            if items.iter().any(needs_bins) {
                *lock(&fills) = history.as_ref().map(SharedUndo::hold_bins);
            }
            // The item to try again, with what the failed try left of its answers.
            let mut retaken: Option<(usize, Replacing)> = None;
            let mut at = 0;
            while let Some(turn) = turns.get(at) {
                if m.hold().is_err() {
                    break;
                }
                let index = turn.index;
                let it = &items[index];
                if ops::out_since(&dir, on.as_deref()) {
                    on = ops::mounted(&dir);
                    unsure.append(&mut copied);
                    ops::note_left(&dir);
                    m.flush_error();
                    (flush_dir, drive) = (open_for_flush(&dir), drive_of(&dir));
                }
                [Some(&*dir), it.src.parent()].into_iter().flatten().for_each(ops::uses);
                m.set_at(index);
                m.set_current(it.src.file_name().unwrap_or(it.display_name.as_ref()));
                let into = it.folder(&dir);
                let folder = folders.entry(it.sub.as_deref()).or_default();
                let opened = progress::metered(&m, || target.open_for(it.sub.as_deref()));
                let (held, made) =
                    opened.map_or_else(|e| (Err(e), None), |(h, made)| (Ok(h), made));
                // What the put reads and notes of the folder is of the one it holds.
                let there = held.as_ref().map_or(into.clone(), |held| held.path());
                wrote |= writes(it, &into);
                if it.op == DropOp::Shortcut && folder.existing.is_none() {
                    let names = progress::metered(&m, || existing_names(&there));
                    folder.existing = Some(names);
                }
                let retook = retaken.take();
                let name = it.src.file_name().map(OsString::from);
                let seen = retook.as_ref().filter(|(at, _)| *at == index).map(|(_, r)| r);
                let over = seen.or(it.replace.as_ref()).filter(|_| !folder.ours.contains(&name));
                let anew = over.filter(|_| answered.is_back()).zip(name.as_ref());
                let anew = anew.map(|(over, name)| over.on_again(&there.join(name)));
                let over = anew.as_ref().or(over);
                let declined = std::rc::Rc::new(std::cell::Cell::new(false));
                let ask = entry_ask(it, index, (&into, drive), &m, &failures, &wake, &declined);
                let mut r = progress::asking_entries(ask, || {
                    progress::metered(&m, || {
                        let held = held.as_ref().map_err(again)?;
                        if it.op == DropOp::Shortcut {
                            std::fs::symlink_metadata(&it.src)?;
                        }
                        ops::put_in_until(
                            &it.src,
                            &it.display_name,
                            it.is_app,
                            it.tell.as_deref(),
                            held,
                            it.op,
                            folder.existing.as_deref().unwrap_or_default(),
                            &*it.shortcut,
                            over,
                            bins.as_ref(),
                            turn.target(&there, &landed_as).as_deref(),
                            stop,
                        )
                    })
                })
                .map_err(|r| ops::Unlanded { error: full_or(r.error, &into), ..r });
                let did = match &r {
                    Ok(landing) => &landing.over,
                    Err(unlanded) => &unlanded.over,
                };
                if let Some(filled) = &mut *lock(&fills) {
                    let binned = did.steps.iter().filter_map(Undoable::replaced);
                    filled.add(binned.map(|old| old.files.clone()));
                }
                // A drive pulled out meanwhile may still have it under its own name.
                if !did.kept.is_empty() && crate::places::drive_away(&into).is_none() {
                    for (path, name) in did.kept.clone() {
                        let _ = tx.send(PutEvent::OldBeside { path, name });
                    }
                }
                let mut stays_binned = false;
                if let Err(ops::Unlanded { over: did, landed, .. }) = &mut r {
                    let did = std::mem::take(did);
                    copied.extend(did.steps.iter().filter_map(|step| match step {
                        Undoable::Landed(at, ..) if it.op == DropOp::Copy => Some(at.clone()),
                        _ => None,
                    }));
                    if let Some(mut over) = over.cloned() {
                        over.landed = landed.take().or(over.landed);
                        over.seen = did.back.as_deref().copied().unwrap_or(over.seen);
                        retaken = Some((index, over));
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
                let beside = match (&r, over) {
                    (Ok(landing), Some(over)) => numbered_past(over, &it.src, landing),
                    _ => Vec::new(),
                };
                let ev = match r {
                    Ok(ops::Landing {
                        name: landed,
                        replaced,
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
                        if it.op == DropOp::Copy {
                            copied.push(into.join(&landed));
                        }
                        let at = there.join(&landed);
                        #[cfg(test)]
                        crate::testfs::dead::at("landed", &at);
                        let landed = PutEvent::Landed {
                            index,
                            id: crate::undo::item_id(&at),
                            copied: (it.op != DropOp::Move || left.stayed == ops::Stayed::Whole)
                                .then(|| progress::metered(&m, || crate::undo::landed(&at)))
                                .flatten(),
                            landed: match &it.sub {
                                Some(sub) => Path::new(sub).join(landed).into(),
                                None => landed,
                            },
                            replaced,
                            unlisted,
                            left,
                            over,
                            relinked,
                        };
                        if let Some((sub, made)) = it.sub.clone().zip(made) {
                            let _ = tx.send(PutEvent::Made { sub, id: made.id });
                        }
                        landed
                    }
                    Err(ops::Unlanded { error, .. }) if stop.load(Ordering::Relaxed) => {
                        if let Some(made) = made {
                            made.unmake();
                        }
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
                    Err(ops::Unlanded { error: ops::PutError::Io(e), .. })
                        if ops::Declined::of(&e) =>
                    {
                        break;
                    }
                    Err(ops::Unlanded { error, merged, .. }) => {
                        if let Some(made) = made {
                            made.unmake();
                        }
                        PutEvent::Failed { index, error: met(error), merged, inside: false }
                    }
                };
                let failed = matches!(ev, PutEvent::Failed { .. });
                any_landed |= !matches!(ev, PutEvent::Failed { merged: false, .. });
                let sent = match failed {
                    true => failures.send(ev, why, &m),
                    false => tx.send(ev).is_ok(),
                };
                for (under, name) in beside {
                    let path = into.join(under);
                    let _ = tx.send(PutEvent::Beside { path, name });
                }
                if !sent {
                    break;
                }
                (*wake)();
                // A merge Cancelled about an entry inside lands what it merged, and ends the job.
                if declined.get() {
                    break;
                }
                if failed {
                    match m.decision() {
                        Decision::Retry => {
                            m.settle(done);
                            // The drive may be back under a new mount, and what the lost try could
                            // not write is not kept.
                            if !any_landed {
                                m.flush_error();
                                (flush_dir, drive) = (open_for_flush(&dir), drive_of(&dir));
                            }
                            continue;
                        }
                        Decision::Skip => {
                            done = done + sizes[index];
                            m.settle(done);
                        }
                        Decision::Pending | Decision::Abort => break,
                    }
                }
                at += 1;
            }
            let unflushed = (wrote && !m.cancelled())
                .then(|| flush_at_end(&m, &dir, flush_dir, &*wake))
                .flatten();
            let out = ops::out_since(&dir, on.as_deref());
            if out {
                unsure.append(&mut copied);
                ops::note_left(&dir);
            }
            if ops::unplugged(&dir).is_some() {
                // What the bins let go for their limits is a removal too.
                *lock(&fills) = None;
            }
            if !unsure.is_empty() {
                let _ = tx.send(PutEvent::Unsure { paths: unsure, ntfs: ops::on_ntfs(&dir) });
            }
            if let Some(error) = unflushed
                && !out
                && !ended.load(Ordering::Acquire)
            {
                let _ = tx.send(PutEvent::Unflushed { error });
            }
            finish();
            progress::metered(&m, ops::end_builds);
        });
        PutJob { events, meter, finished: false, settled, filled, places }
    }

    pub fn meter(&self) -> &Arc<Meter> {
        &self.meter
    }

    /// The events since the last poll. The watch may give up on an item as its call returns, so one
    /// that landed can be told as not responding too.
    pub fn poll(&mut self) -> Vec<PutEvent> {
        let mut out = Vec::new();
        while !self.finished {
            match self.events.try_recv() {
                Ok(PutEvent::Finished) | Err(TryRecvError::Disconnected) => {
                    self.finished = true;
                    out.push(PutEvent::Finished);
                }
                Ok(ev) => out.push(ev),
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

    /// The folder it puts into and those it moves from, for [`crate::undo::About::places`].
    pub fn places(&self) -> Vec<ops::Target> {
        lock(&self.places).clone()
    }

    /// For tests in other crates: a settled put with [`PutJob::places`] whose polls read `events`.
    #[doc(hidden)]
    pub fn replaying(events: Vec<PutEvent>, places: Vec<ops::Target>) -> PutJob {
        let (tx, rx) = mpsc::channel();
        for ev in events {
            let _ = tx.send(ev);
        }
        PutJob {
            events: rx,
            meter: Arc::default(),
            finished: false,
            settled: Arc::new(AtomicBool::new(true)),
            filled: Arc::default(),
            places: Arc::new(Mutex::new(places)),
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
        let mut give_up = lock(&self.give_up);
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
        let error = full_or(ops::PutError::Io(e), &dir);
        let cause = cause(&error, &src, &dir, drive);
        let error = met(error, &dir, &src, from);
        let why = error.to_string();
        if m.skips(cause) {
            return (Decision::Skip, ops::Why::Failed(why));
        }
        let under = from.strip_prefix(&src).unwrap_or(from);
        let error = error.in_tree(under);
        let failed = PutEvent::Failed { index, error, merged: false, inside: true };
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

/// `e`, met at `from`, which is `src` or in it, in the words of whoever knows more: about the drive
/// pulled out, the server that does not answer, the name, the rights or the bin of a full drive.
fn met(e: ops::PutError, dir: &Path, src: &Path, from: &Path) -> ops::PutError {
    match e {
        ops::PutError::Io(e) => {
            if let Some(away) = [dir, src].into_iter().find_map(ops::drive_gone) {
                return ops::PutError::Io(away);
            }
            let e = crate::netshare::met_among(&[src, dir], e);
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

fn full_or(e: ops::PutError, dir: &Path) -> ops::PutError {
    match e {
        ops::PutError::Io(e) => ops::PutError::Io(ops::full_in(e, dir)),
        e => e,
    }
}

/// [`Cause::at`] for putting `src` in `dir`.
fn cause(e: &ops::PutError, src: &Path, dir: &Path, drive: Option<u64>) -> Cause {
    match e {
        ops::PutError::Io(e) => Cause::at(e, src, dir, drive),
        _ => Cause::Item,
    }
}

#[derive(Default)]
struct Folder {
    /// Its names, listed for the first shortcut put there.
    existing: Option<Vec<String>>,
    /// The names the put landed.
    ours: std::collections::HashSet<Option<OsString>>,
}

/// The error of the item's folder as the item's own failure.
fn again(e: &std::io::Error) -> ops::Unlanded {
    let e = match e.raw_os_error() {
        Some(code) => std::io::Error::from_raw_os_error(code),
        None => std::io::Error::new(e.kind(), e.to_string()),
    };
    e.into()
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
    use crate::removal::{Removal, RemoveEvent, RemoveJob, Removed};
    use crate::testfs::{dead, waker};
    use reprisebus::testbus::{CEILING, until};
    use reprisebus::testsession::TestDir as _;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::mpsc::channel;

    fn item(src: PathBuf, op: DropOp) -> PutItem {
        let name = src.file_name().unwrap().to_string_lossy().into_owned();
        PutItem { shortcut: Box::new(|_| Some(String::new())), ..PutItem::new(src, &name, op) }
    }

    #[test]
    fn an_item_with_a_sub_makes_its_folder_and_one_that_fails_leaves_none() {
        let t = tempfile::tempdir().unwrap();
        let [a, b] = ["a.jpg", "b.jpg"].map(|n| t.path().join(n));
        std::fs::write(&a, "a").unwrap();
        std::fs::write(&b, "b").unwrap();
        let into =
            |src: PathBuf, sub: &str| PutItem { sub: Some(sub.into()), ..item(src, DropOp::Move) };
        let items = vec![
            into(a.clone(), "2024"),
            into(b.clone(), "2024"),
            into(t.path().join("gone.jpg"), "2023"),
        ];
        let got = put(items, t.path().into());
        let id = crate::undo::file_id(&t.path().join("2024")).unwrap();
        assert!(
            matches!(&got[0], PutEvent::Made { sub, id: made } if sub == "2024" && *made == id),
            "{got:?}"
        );
        let landed =
            |ev: &PutEvent, at: &str| matches!(ev, PutEvent::Landed { landed, .. } if landed == at);
        assert!(landed(&got[1], "2024/a.jpg") && landed(&got[2], "2024/b.jpg"), "{got:?}");
        assert!(matches!(got[3], PutEvent::Failed { index: 2, .. }), "{got:?}");
        assert!(!a.exists() && t.path().join("2024/b.jpg").exists());
        assert!(!t.path().join("2023").exists());
    }

    #[test]
    fn a_date_folder_that_became_a_link_since_the_click_gets_nothing() {
        // What it was at the click, what took its place since, and where the photo lands.
        for (was, then, lands) in [
            ("missing", "", "d/2026-12"),
            ("folder", "", "d/2026-12"),
            ("link", "", "there"),
            ("missing", "link", ""),
            ("folder", "link", ""),
            ("link", "link", ""),
            ("folder", "anew", "d/2026-12"),
        ] {
            let t = tempfile::tempdir().unwrap();
            let p = |n: &str| t.path().join(n);
            for dir in ["d", "there", "away"] {
                std::fs::create_dir(p(dir)).unwrap();
            }
            let (a, sub) = (t.path().file("a.jpg", "a"), p("d/2026-12"));
            match was {
                "folder" => std::fs::create_dir(&sub).unwrap(),
                "link" => std::os::unix::fs::symlink(p("there"), &sub).unwrap(),
                _ => {}
            }
            let target = ops::Target::of(&p("d")).with(&["2026-12"].into());
            if !then.is_empty() && was != "missing" {
                std::fs::rename(&sub, p("aside")).unwrap();
            }
            match then {
                "link" => std::os::unix::fs::symlink(p("away"), &sub).unwrap(),
                "anew" => std::fs::create_dir(&sub).unwrap(),
                _ => {}
            }
            let items = vec![PutItem { sub: Some("2026-12".into()), ..item(a, DropOp::Move) }];
            let batch = Batch { items, bins: None, history: None, target: Some(target) };
            let (wake, woke) = waker();
            let job = PutJob::start_asking(batch, p("d"), ACTION_DEADLINE, wake);
            let got = run_held(job, woke, &Clock::Real, |m, _| {
                m.decide(Decision::Skip);
                false
            });
            assert!(p(lands).join("a.jpg").exists(), "{was}, {then}: {got:?}");
            assert_eq!(std::fs::read_dir(p("away")).unwrap().count(), 0, "{was}, {then}");
        }
    }

    fn put(items: Vec<PutItem>, dest: PathBuf) -> Vec<PutEvent> {
        let (wake, woke) = waker();
        run(PutJob::start(items, dest, wake), woke)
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
        let until = std::time::Instant::now() + CEILING;
        let mut all = Vec::new();
        while !job.is_finished() {
            assert!(std::time::Instant::now() < until, "the job finishes: {all:?}");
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
        assert_eq!(cause(&ops::PutError::SameFile, &src, &dir, drive), Cause::Item);
        std::fs::remove_dir(&dir).unwrap();
        assert_eq!(cause(&missing(), &src, &dir, drive), Cause::Gone);
    }

    #[test]
    fn a_batch_lands_in_order_and_finishes() {
        let t = tempfile::tempdir().unwrap();
        let (src, dest) = (t.path().join("src"), t.path().join("dest"));
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dest).unwrap();
        src.file("a.txt", "a");
        src.file("b.txt", "b");
        let got = put(
            vec![item(src.join("a.txt"), DropOp::Copy), item(src.join("b.txt"), DropOp::Move)],
            dest.clone(),
        );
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

    #[test]
    fn the_look_for_links_steps_at_each_item() {
        let t = tempfile::tempdir().unwrap();
        let (src, dest) = (t.path().join("src"), t.path().join("dest"));
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dest).unwrap();
        let names = ["a.txt", "b.txt", "c.txt"];
        names.iter().for_each(|name| drop(src.file(name, "x")));
        crate::testfs::slow::set(&src, Duration::ZERO);
        let got = put(names.map(|name| item(src.join(name), DropOp::Copy)).into(), dest);
        let stirs = crate::testfs::slow::clear(&src);
        assert!(matches!(got.last(), Some(PutEvent::Finished)) && got.len() == 4, "{got:?}");
        assert_eq!(stirs.len(), names.len());
        assert!(crate::testfs::slow::each_stirred(&stirs), "{stirs:?}");
    }

    #[test]
    fn the_walk_of_a_landed_copy_steps_at_each_entry() {
        // A step count that stands still reads as a stall.
        let t = tempfile::tempdir().unwrap();
        let (src, dest) = (t.path().join("src"), t.path().join("dest"));
        std::fs::create_dir_all(src.join("copy")).unwrap();
        std::fs::create_dir_all(&dest).unwrap();
        for i in 0..500 {
            src.file(format!("copy/f{i}"), "x");
        }
        crate::testfs::slow::set(&dest, Duration::ZERO);
        let got = put(vec![item(src.join("copy"), DropOp::Copy)], dest.clone());
        let stirs = crate::testfs::slow::clear(&dest);
        assert!(
            matches!(
                got.as_slice(),
                [PutEvent::Landed { index: 0, copied: Some(_), .. }, PutEvent::Finished,]
            ),
            "the copy lands: {got:?}"
        );
        assert_eq!(stirs.len(), 501, "the walk reads the 500 files and their folder");
        assert!(
            crate::testfs::slow::each_stirred(&stirs),
            "each entry the walk reads moves the job's step count: {stirs:?}"
        );
    }

    #[test]
    fn a_batch_never_replaces_its_own_item() {
        let t = tempfile::tempdir().unwrap();
        let (one, two, dest) = (t.path().join("one"), t.path().join("two"), t.path().join("dest"));
        for d in [&one, &two, &dest] {
            std::fs::create_dir_all(d).unwrap();
        }
        one.file("x.txt", "one");
        two.file("x.txt", "two");
        dest.file("x.txt", "old");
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
        let got = put(
            vec![
                replacing(one.join("x.txt"), DropOp::Move),
                replacing(two.join("x.txt"), DropOp::Move),
            ],
            dest.clone(),
        );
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
        assert_eq!(std::fs::read_to_string(dest.join("x (2).txt")).unwrap(), "two");
    }

    #[test]
    fn a_failure_stops_the_batch() {
        let t = tempfile::tempdir().unwrap();
        let dest = t.folder("dest");
        t.file("ok.txt", "");
        for op in [DropOp::Copy, DropOp::Shortcut] {
            let items = ["missing.txt", "ok.txt"].map(|n| item(t.path().join(n), op));
            let got = put(items.into(), dest.clone());
            assert!(matches!(got[0], PutEvent::Failed { index: 0, .. }), "{op:?}: {got:?}");
            assert!(matches!(got[1], PutEvent::Finished));
            assert_eq!(std::fs::read_dir(&dest).unwrap().count(), 0, "{op:?}");
        }
    }

    /// Waits for the wake that comes as the thread of `job` returns.
    fn returned(job: &PutJob, woke: &Receiver<()>) {
        while !job.settled() {
            woke.recv_timeout(CEILING).expect("a wake as the thread returns");
        }
    }

    /// The events of `job`, with `answer` called on each failure.
    fn run_deciding(
        mut job: PutJob,
        woke: Receiver<()>,
        answer: impl FnMut(&PutJob),
    ) -> Vec<PutEvent> {
        decided(&mut job, &woke, answer)
    }

    fn decided(
        job: &mut PutJob,
        woke: &Receiver<()>,
        mut answer: impl FnMut(&PutJob),
    ) -> Vec<PutEvent> {
        let mut all = Vec::new();
        while !job.is_finished() {
            woke.recv_timeout(CEILING).expect("a wake");
            for ev in job.poll() {
                if matches!(ev, PutEvent::Failed { .. }) {
                    answer(job);
                }
                all.push(ev);
            }
        }
        all
    }

    #[test]
    fn once_a_drive_without_a_journal_was_unplugged_a_put_removes_nothing() {
        if !reprisebus::testsession::alone_with_mounts() {
            return;
        }
        let stick = crate::testfs::stick();
        let (fat, ntfs) = (Some(libc::MSDOS_SUPER_MAGIC as u64), Some(0x7366_746e));
        let (retry, cancel) = (Decision::Retry, Decision::Abort);
        for (op, fs, replug, answer) in [
            (DropOp::Move, fat, true, retry),
            (DropOp::Copy, fat, true, retry),
            (DropOp::Copy, fat, true, cancel),
            (DropOp::Copy, ntfs, true, retry),
            (DropOp::Move, ntfs, true, retry),
            (DropOp::Move, fat, false, retry),
            (DropOp::Copy, fat, false, retry),
            (DropOp::Move, None, true, retry),
            (DropOp::Copy, None, true, retry),
        ] {
            let row = format!("{op:?} {fs:?} {replug} {answer:?}");
            let (out, moves) = (fs.is_some() && replug, op == DropOp::Move);
            crate::testfs::sh("rm -rf /run/stick/* /run/stick/.reprise*");
            crate::testfs::forget_jobs();
            let t = tempfile::tempdir().unwrap();
            let home = t.folder("home");
            for file in ["first", "folder/file", "over", "merged/new", "merged/newer"] {
                home.file(file, "new");
            }
            stick.file("over", "old");
            stick.folder("merged");
            let put = |name: &str| PutItem {
                replace: crate::replace::Seen::of(&stick.join(name)).map(|seen| Replacing {
                    seen,
                    gone: [PathBuf::new()].into(),
                    ..Default::default()
                }),
                ..item(home.join(name), op)
            };
            let batch = Batch {
                items: ["first", "late", "folder", "over", "merged"].map(put).into(),
                bins: Some(Bins::new(t.path().join("Trash"), Vec::new())),
                history: Some(SharedUndo::default()),
                target: None,
            };
            let (wake, woke) = waker();
            ops::FS_TYPE.set(fs);
            ops::NO_EXCHANGE.set(fs == ntfs);
            let mut job = PutJob::start_asking(batch, stick.clone(), ACTION_DEADLINE, wake);
            ops::NO_EXCHANGE.set(false);
            ops::FS_TYPE.set(None);
            let part = stick.join(ops::own_part());
            let got = decided(&mut job, &woke, |job| {
                home.file("late", "new");
                if replug {
                    // A file that landed can still have its first name on the disk.
                    std::fs::write(&part, "half").unwrap();
                    crate::testfs::replug();
                }
                job.meter().decide(answer);
            });
            let there = |dir: &Path| {
                let mut names: Vec<_> = (std::fs::read_dir(dir).unwrap())
                    .map(|e| e.unwrap().file_name().into_string().unwrap())
                    .filter(|n| !n.starts_with('.'))
                    .collect();
                names.sort();
                names
            };
            let all = ["first", "folder", "late", "merged", "over"];
            let stay = match (moves, out) {
                (true, true) => &all[1..],
                (true, false) => &[],
                (false, _) => &all,
            };
            assert_eq!(there(&home), stay, "{row}: {got:?}");
            let (mut unsure, mut parts, mut kept, mut beside) = (vec![], vec![], 0, 0);
            for ev in &got {
                match ev {
                    PutEvent::Unsure { paths, ntfs: said } => {
                        assert_eq!(*said, fs == ntfs, "{row}");
                        unsure.extend(paths.clone());
                    }
                    PutEvent::Unfinished { paths, ntfs: said } => {
                        assert_eq!(*said, fs == ntfs, "{row}");
                        parts.extend(paths.clone());
                    }
                    PutEvent::OldBeside { .. } => beside += 1,
                    PutEvent::Landed { left, .. } => {
                        let (drive, ntfs) = ("STICK".into(), fs == ntfs);
                        let on = ops::Why::Unplugged { drive, ntfs };
                        kept += left.named.iter().filter(|l| l.why == on).count();
                    }
                    PutEvent::Unflushed { .. } => panic!("{row}: {got:?}"),
                    _ => {}
                }
            }
            let named = |on: bool, path: PathBuf| Vec::from_iter(on.then_some(path));
            assert_eq!(unsure, named(out && !moves, stick.join("first")), "{row}");
            assert_eq!(parts, named(out, part), "{row}");
            let replaced = out && answer == retry;
            assert_eq!(kept, if replaced && moves { 5 } else { 0 }, "{row}");
            assert_eq!(beside, u32::from(replaced), "{row}");
            let mut landed = match answer == retry {
                true => all.to_vec(),
                false => vec!["first", "merged", "over"],
            };
            landed.extend(replaced.then_some("over (2)"));
            assert_eq!(there(&stick), landed, "{row}");
            assert_eq!(crate::testfs::job_notes().is_empty(), !out, "{row}");
            until("the job settles", || job.settled());
            assert_eq!(job.filled().is_none(), out, "{row}");
            assert_eq!(crate::testfs::keeps_a_later_original(&stick, fs), out, "{row}");
        }
    }

    #[test]
    fn a_move_onto_a_drive_that_was_pulled_keeps_its_original_while_the_half_file_is_there() {
        if !reprisebus::testsession::alone_with_mounts() {
            return;
        }
        // It has no UUID.
        let (t, stick) = (tempfile::tempdir().unwrap(), crate::testfs::stick_from("/dev/gone"));
        let fat = Some(libc::MSDOS_SUPER_MAGIC as u64);
        let big = t.file("big", "x".repeat(3 << 20));
        let halfway = || {
            let (big, to) = (big.clone(), stick.clone());
            let meter = Arc::new(Meter::default());
            meter.set_paused(true);
            let m = meter.clone();
            let put = std::thread::spawn(move || {
                ops::FS_TYPE.set(fat);
                let put = || ops::put_in(&big, "big", false, &to, DropOp::Move, &[], &|_| None);
                progress::metered(&m, put).is_err()
            });
            until("the move writes", || meter.snapshot().bytes > 0);
            move || {
                meter.cancel();
                assert!(put.join().unwrap());
            }
        };
        // The note of another drive.
        let notes = reprisexdg::state_home().unwrap().folder("reprise/parts");
        std::os::unix::fs::symlink("-/-/GONE", notes.join("other.job")).unwrap();
        let cancel = halfway();
        // Back as another device, which still has what the job removes on the one that is out.
        let back = format!("umount -l {0}; mount --bind /run/new {0}", stick.display());
        crate::testfs::sh("mkdir /run/new; mount -t tmpfs /dev/gone /run/new");
        crate::testfs::sh(&format!("cp -a /run/stick/. /run/new; {back}"));
        let mut cancel = Some(cancel);
        ops::FS_TYPE.set(fat);
        let half = stick.join(ops::own_part());
        assert!(half.exists());
        // As a program that is gone, or another computer, leaves one.
        let theirs = stick.join(format!("docs/.reprise-{}-1.part", std::process::id()));
        let bins = Bins::new(t.path().join("Trash"), vec!["/".into(), stick.clone()]);
        let bin = stick.join(format!(".Trash-{}", bins.uid));
        let remove = |items: Vec<Removal>| {
            let (wake, woke) = waker();
            let mut job = RemoveJob::start(items, Some(bins.clone()), wake);
            let mut undone = crate::undo::Reversed::default();
            while !job.is_finished() {
                woke.recv_timeout(CEILING).expect("a wake");
                for ev in job.poll() {
                    match ev {
                        RemoveEvent::Failed { error, .. } => panic!("{error}"),
                        RemoveEvent::Done { removed: Removed::Undone(done), .. } => {
                            undone.extend(done)
                        }
                        _ => {}
                    }
                }
            }
            undone
        };
        let delete = |path: &Path| {
            let looked = [(bins.fate(path), ops::Marked::at(path))];
            let mode = crate::bincap::delete_mode(true, &looked, false);
            remove(vec![Removal::planned(path.into(), mode.plans[0])]);
            assert!(!path.exists());
            mode
        };
        let merged = stick.join("other").join(theirs.strip_prefix(&stick).unwrap());
        let beside = stick.with_file_name("STICK1");
        for (name, dir, keeps, met) in [
            ("a", "docs", true, None),
            ("b", "", true, Some(&half)),
            ("c", "", false, None),
            ("d", "docs", true, Some(&theirs)),
            ("e", "", true, None),
            ("back", "docs", true, Some(&theirs)),
            ("merged", "", true, None),
            ("beside", "", true, None),
            ("f", "", false, None),
        ] {
            let mut other = None;
            match name {
                // The box of the first move was up until here.
                "b" => cancel.take().unwrap()(),
                "c" => {
                    assert!(bins.trash(&half, None).is_err());
                    let mode = delete(&half);
                    assert!(mode.erases_all() && mode.no_bin == crate::bincap::BinLack::None);
                    assert!(!bin.exists());
                    // A copy that still runs may take the name.
                    other = Some(halfway());
                    assert!(half.exists());
                }
                "d" => {
                    std::fs::write(&theirs, "half").unwrap();
                    crate::testfs::sh(&back);
                    // An Undo of a move off the stick, the first to meet it.
                    let undo = |name: &str| {
                        let to = t.file(name, "new");
                        let id = crate::undo::item_id(&to);
                        let from = stick.join("docs").join(name);
                        let step =
                            Undoable::Move { from, to, listed: false, id, left: None, link: None };
                        Removal::Undo(Box::new(crate::undo::Step::alone(step)))
                    };
                    let (_, text) = remove(vec![undo("x"), undo("y")]).unmerged_box(None).unwrap();
                    assert!(["x", "y"].iter().all(|kept| t.path().join(kept).exists()));
                    assert_eq!(crate::testfs::job_notes().len(), 2, "the Undo is over");
                    let named = text.whole.matches(theirs.to_str().unwrap()).count();
                    assert_eq!(named, 1, "{}", text.whole);
                }
                "e" => assert!(!delete(&stick.join("docs")).erases()),
                "back" => {
                    let step =
                        Undoable::trashed(crate::trash::trashed(&bin.join("files/docs")).unwrap());
                    remove(vec![Removal::Undo(Box::new(crate::undo::Step::alone(step)))]);
                }
                "merged" => {
                    let seen = crate::replace::Seen::of(&stick.folder("other/docs")).unwrap();
                    let over = Replacing { seen, ..Default::default() };
                    let docs = item(stick.join("docs"), DropOp::Move);
                    let (wake, woke) = waker();
                    let items = vec![PutItem { replace: Some(over), ..docs }];
                    let got = run(PutJob::start(items, stick.join("other"), wake), woke);
                    assert!(merged.exists() && !theirs.exists(), "{got:?}");
                }
                "beside" => {
                    let (from, to) = (stick.display(), beside.display());
                    crate::testfs::sh(&format!("umount -l {from}; mkdir {to}"));
                    crate::testfs::sh(&format!("mount --bind /run/new {to}"));
                }
                "f" => {
                    crate::testfs::sh(&format!("mount --bind /run/new {}", stick.display()));
                    assert!(delete(&merged).erases());
                    assert_eq!(crate::testfs::job_notes(), [notes.join("other.job")]);
                }
                _ => {}
            }
            let srcs = [t.file(name, "new"), t.file(format!("{name}2"), "new")];
            let on = if name == "beside" { &beside } else { &stick };
            let dir = on.folder(dir);
            let (wake, woke) = waker();
            let items = srcs.each_ref().map(|src| item(src.clone(), DropOp::Move)).into();
            let got = run(PutJob::start(items, dir.clone(), wake), woke);
            assert_eq!(std::fs::read(dir.join(name)).unwrap(), b"new", "{name}: {got:?}");
            assert_eq!(srcs.each_ref().map(|src| src.exists()), [keeps; 2], "{name}: {got:?}");
            let (mut named, mut whys) = (None, vec![]);
            for ev in &got {
                match ev {
                    PutEvent::Unfinished { paths, .. } => named = Some(paths.clone()),
                    PutEvent::Landed { left, .. } => {
                        whys.extend(left.named.iter().map(|l| l.why.clone()))
                    }
                    _ => {}
                }
            }
            assert_eq!(named, met.map(|half| vec![half.clone()]), "{name}");
            let why = ops::Why::Unplugged { drive: crate::trash::drive_name(on), ntfs: false };
            assert_eq!(whys, vec![why; if keeps { 2 } else { 0 }], "{name}");
            other.into_iter().for_each(|cancel| cancel());
        }
        ops::FS_TYPE.set(None);
    }

    #[test]
    fn a_merge_whose_drive_was_pulled_goes_on_once_the_drive_is_back_as_another_device() {
        if !reprisebus::testsession::alone_with_mounts() {
            return;
        }
        let fat = Some(libc::MSDOS_SUPER_MAGIC as u64);
        let rows = [
            (DropOp::Move, fat, &["b", "c", "mine", "sub/d"][..]),
            (DropOp::Move, None, &["mine"]),
            (DropOp::Copy, fat, &["a", "again", "b", "c", "mine", "sub/d"]),
            (DropOp::Copy, None, &["a", "again", "b", "c", "mine", "sub/d"]),
        ];
        for (op, fs, stay) in rows {
            let row = format!("{op:?} {fs:?}");
            let t = tempfile::tempdir().unwrap();
            let (home, stick) = (t.folder("home/dir"), crate::testfs::stick());
            let dir = stick.join("dir");
            let names = ["a", "again", "b", "c", "mine", "sub/d"];
            for name in names {
                home.file(name, "newer");
                dir.file(name, "old");
            }
            let over = Replacing {
                seen: crate::replace::Seen::of(&dir).unwrap(),
                files: ops::merge_clashes(&home, &dir, op == DropOp::Move).into_iter().collect(),
                ..Default::default()
            };
            assert_eq!(over.files.len(), names.len());
            // Busy while the job still flushes a copy.
            let pull = "until mount -o remount,bind,ro $1; do sleep .01; done; \
                 umount -l $1; rmdir $1; mkdir /run/new; \
                 mount -t tmpfs none /run/new; cp -a /run/stick/. /run/new; \
                 echo theirs >/run/new/dir/mine";
            // The new name of a copy may not be on the disk yet.
            crate::testfs::sh(&format!("cp -a {} /run/old", dir.join("again").display()));
            let lost = if op == DropOp::Copy { "; cp -a /run/old /run/new/dir/again" } else { "" };
            let pull = pull.replace("$1", stick.to_str().unwrap()) + lost;
            let pulled = dead::during("merging", &dir.join("b"), move || crate::testfs::sh(&pull));
            let batch = vec![PutItem { replace: Some(over.for_good()), ..item(home.clone(), op) }];
            let (wake, woke) = waker();
            ops::FS_TYPE.set(fs);
            let job = PutJob::start_asking(batch, stick.clone(), ACTION_DEADLINE, wake);
            ops::FS_TYPE.set(None);
            let asked = std::cell::Cell::new(0);
            let got = run_deciding(job, woke, |job| {
                // The first Retry comes before the drive is back.
                if asked.replace(asked.get() + 1) == 1 {
                    crate::testfs::sh(&format!(
                        "mkdir {0}; mount --bind /run/new {0}",
                        stick.display()
                    ));
                    return job.meter().decide(Decision::Retry);
                }
                job.meter().decide(if asked.get() == 1 { Decision::Retry } else { Decision::Skip });
            });
            pulled.join().unwrap();
            assert_eq!(asked.get(), 2, "{row}: {got:?}");
            let (mut unsure, mut left) = (Vec::new(), Vec::new());
            for ev in &got {
                match ev {
                    PutEvent::Unsure { paths, .. } => unsure.extend(paths.clone()),
                    PutEvent::Landed { left: out, .. } => left.extend(out.named.clone()),
                    _ => {}
                }
            }
            let out = fs.is_some();
            let landed = ["a", "again"].map(|n| dir.join(n)).into_iter();
            assert_eq!(
                unsure,
                Vec::from_iter(landed.filter(|_| out && op == DropOp::Copy)),
                "{row}"
            );
            for (name, why) in left.iter().map(|l| (l.path.to_str().unwrap(), &l.why)) {
                let on = ops::Why::Unplugged { drive: "STICK".into(), ntfs: false };
                assert_eq!(*why, if name == "mine" { ops::Why::Kept } else { on }, "{row} {name}");
            }
            let told = if op == DropOp::Move { stay.len() } else { 1 };
            assert_eq!(left.len(), told, "{row}: {got:?}");
            let read = |dir: &Path, name: &str| std::fs::read_to_string(dir.join(name)).ok();
            for name in names {
                let there = if name == "mine" { "theirs\n" } else { "newer" };
                assert_eq!(read(&dir, name).as_deref(), Some(there), "{row} {name}: {got:?}");
                let stays = stay.contains(&name).then_some("newer");
                assert_eq!(read(&home, name).as_deref(), stays, "{row} {name}: {got:?}");
            }
        }
    }

    #[test]
    fn a_drive_that_left_only_its_folder_there_counts_as_not_connected() {
        if !reprisebus::testsession::alone_with_mounts() {
            return;
        }
        let fat = Some(libc::MSDOS_SUPER_MAGIC as u64);
        let t = tempfile::tempdir().unwrap();
        let out: fn() = || crate::testfs::sh("umount -l /run/media/u/STICK");
        let rows = [(fat, out, true), (fat, crate::testfs::replug, false), (None, out, false)];
        for (row, (fs, pull, away)) in rows.into_iter().enumerate() {
            let stick = crate::testfs::stick();
            let (wake, woke) = waker();
            let missing = vec![item(t.path().join("missing"), DropOp::Copy)];
            ops::FS_TYPE.set(fs);
            let job = PutJob::start_asking(missing, stick, ACTION_DEADLINE, wake);
            ops::FS_TYPE.set(None);
            let mut first = true;
            let got = run_deciding(job, woke, |job| {
                if first {
                    pull();
                }
                job.meter().decide(if first { Decision::Retry } else { Decision::Skip });
                first = false;
            });
            let said = got.iter().filter_map(|ev| match ev {
                PutEvent::Failed { error, .. } => {
                    Some(error.to_string() == "the drive STICK is not connected")
                }
                _ => None,
            });
            assert_eq!(said.collect::<Vec<_>>(), [false, away], "{row}: {got:?}");
        }
    }

    #[test]
    fn a_skipped_failure_goes_on_to_the_next_item() {
        let t = tempfile::tempdir().unwrap();
        let dest = t.folder("dest");
        t.file("ok.txt", "ok");
        let (wake, woke) = waker();
        let job = PutJob::start_asking(
            vec![
                item(t.path().join("missing.txt"), DropOp::Copy),
                item(t.path().join("ok.txt"), DropOp::Copy),
            ],
            dest.clone(),
            ACTION_DEADLINE,
            wake,
        );
        let got = run_deciding(job, woke, |job| job.meter().decide(Decision::Skip));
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

    #[test]
    fn a_put_tells_of_the_files_it_numbered_past_since_they_changed() {
        // A file with only another inode number, or whose name is free by then, tells nothing.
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
        let got = put(items, dest.clone());
        let told: Vec<_> = (got.iter())
            .filter_map(|ev| match ev {
                PutEvent::Beside { path, name } => Some((path.clone(), name.to_str().unwrap())),
                _ => None,
            })
            .collect();
        let expected = [(dest.join("a.txt"), "a (2).txt"), (dest.join("2024/b.jpg"), "b (2).jpg")];
        assert_eq!(told, expected, "{got:?}");
        let read = |p: &str| std::fs::read_to_string(dest.join(p)).unwrap();
        assert_eq!(read("2024/b.jpg"), "changed");
        assert_eq!(read("2024/b (2).jpg"), "new");
        assert_eq!(["c.txt", "d.txt", "e.txt"].map(read), ["new"; 3]);
    }

    #[test]
    fn a_copy_out_of_a_bin_keeps_the_bins_from_making_room_until_it_ends() {
        let t = tempfile::tempdir().unwrap();
        let bin = format!(".Trash-{}/files", rustix::process::getuid().as_raw());
        for (from, holds) in [(bin.as_str(), true), ("src", false)] {
            let from = t.path().join(from);
            let dest = t.path().join(format!("{holds}"));
            for dir in [&from, &dest] {
                std::fs::create_dir_all(dir).unwrap();
            }
            from.file("a", "a");
            let batch = Batch {
                history: Some(SharedUndo::at(t.path().join("history"))),
                ..vec![item(from.join("a"), DropOp::Copy)].into()
            };
            let (wake, woke) = waker();
            let mut job = PutJob::start_asking(batch, dest, ACTION_DEADLINE, wake);
            end(&mut job, &woke);
            assert_eq!(job.filled().is_some(), holds, "{}", from.display());
        }
    }

    #[test]
    fn a_put_makes_room_in_the_bin_but_spares_what_the_history_needs() {
        // Three refreshes of a file as large as two fifths of the bin's limit.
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
                let mut all: Vec<_> =
                    files.map(|e| e.unwrap().metadata().unwrap().len() - limit * 2 / 5).collect();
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
                    bins: Some(bins.clone()),
                    history: Some(history.clone()),
                    target: None,
                };
                let (wake, woke) = waker();
                let mut job = PutJob::start_asking(batch, p("dest"), ACTION_DEADLINE, wake);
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
        let file = t.file("old", [0; 2048]);
        bins.trash_only(&file, None).unwrap();
        assert_eq!(said(libc::ENOSPC), "The drive is full. Its Recycle Bin holds 2.00 KB");
        assert_eq!(said(libc::EACCES), "Access is denied");
    }

    #[test]
    fn an_input_error_of_a_program_whose_drive_is_full_is_told_as_a_full_drive() {
        for (left, want) in
            [(0, "The drive is full"), (5 << 30, "The drive cannot be read or written")]
        {
            let t = tempfile::tempdir().unwrap();
            // Its first read fails with EIO.
            let it = item("/proc/self/mem".into(), DropOp::Copy);
            let (wake, woke) = waker();
            let job = crate::testfs::hiding(progress::Hidden::Nothing, left, || {
                PutJob::start(vec![it], t.path().into(), wake)
            });
            let got = run(job, woke);
            let [PutEvent::Failed { error, .. }, PutEvent::Finished] = got.as_slice() else {
                panic!("{got:?}");
            };
            // Another test may have filled a bin on this drive, which is told behind it.
            assert!(error.to_string().starts_with(want), "{error}");
        }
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
        ops::AFTER_SWAP.set(Some(|_, _| Err(std::io::Error::from_raw_os_error(libc::ENOSPC))));
        let it = PutItem {
            replace: Some(Replacing {
                seen: crate::replace::Seen::of(&p("dest/a.txt")).unwrap(),
                ..Default::default()
            }),
            ..item(p("src/a.txt"), DropOp::Copy)
        };
        let batch = Batch { items: vec![it], bins: Some(bins), history: None, target: None };
        crate::testfs::slow::set(&files, Duration::ZERO);
        let (wake, woke) = waker();
        let (meter, clock) = (Arc::default(), Clock::Real);
        let job = PutJob::start_until(batch, p("dest"), meter, ACTION_DEADLINE, clock, wake);
        ops::AFTER_SWAP.set(None);
        let got = run(job, woke);
        let stirs = crate::testfs::slow::clear(&files);
        let [PutEvent::Failed { error, .. }, PutEvent::Finished] = got.as_slice() else {
            panic!("{got:?}");
        };
        assert_eq!(error.to_string(), "The drive is full. Its Recycle Bin holds 4.00 KB");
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
            let got = put(vec![item(src, op)], dest.clone());
            let stirs = crate::testfs::slow::clear(&dest);
            assert!(matches!(got[0], PutEvent::Landed { .. }), "{got:?}");
            assert_eq!(stirs.len(), 5 + 1, "{op:?}: the entries, then what landed");
            assert!(crate::testfs::slow::each_stirred(&stirs), "{op:?}: {stirs:?}");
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
            woke.recv_timeout(CEILING).expect("a wake");
            for ev in job.poll() {
                if let PutEvent::Landed { over, .. } = ev {
                    steps.extend(over.steps);
                }
            }
        }
        steps
    }

    #[test]
    fn undo_and_redo_of_a_put_touch_nothing_where_a_link_in_place_of_its_folder_leads() {
        use crate::undo::{About, tests::turned_past_a_link};
        // The item, the folder it goes into, the one that a link takes the place of, and where that
        // leads. Those behind a link at the put go on working. A folder that merged has no Redo.
        let rows = [
            (DropOp::Copy, "a.txt", "to", "to", "away"),
            (DropOp::Move, "a.txt", "to", "to", "away"),
            (DropOp::Move, "a.txt", "to", "from", "away"),
            (DropOp::Move, "a.txt", "to/2024", "to", "away"),
            (DropOp::Move, "a.txt", "to/2024", "to", "bare"),
            (DropOp::Move, "a.txt", "to/2024", "to/2024", "away"),
            (DropOp::Move, "R", "to", "to", "away"),
            (DropOp::Move, "R", "to", "from", "away"),
        ];
        let bases = [("home", false), ("home", true), ("STICK", false), ("STICK", true)];
        for ((base, linked), (op, name, into, swapped, away)) in
            bases.into_iter().flat_map(|base| rows.map(|row| (base, row)))
        {
            let t = tempfile::tempdir().unwrap();
            let bins = Bins::new(t.folder("home/Trash"), vec![t.path().into(), t.folder("STICK")]);
            let (real, link) = (t.path().join(base), t.path().join("link"));
            let file = if name == "R" { "R/a.txt" } else { name };
            real.folder("from").file(file, "new");
            real.folder("to");
            real.folder("away/2024");
            real.folder("bare");
            let sub = into.strip_prefix("to/");
            if linked {
                std::os::unix::fs::symlink(&real, &link).unwrap();
                if sub.is_some() {
                    std::os::unix::fs::symlink(real.folder("years"), real.join(into)).unwrap();
                }
            }
            let base = if linked { &link } else { &real };
            let p = |n: &str| base.join(n);
            let old = p(into).file(file, "old");
            let history = SharedUndo::at(t.path().join("history"));
            let (src, dest) = (p("from").join(name), p(into).join(name));
            let over = Replacing {
                seen: crate::replace::Seen::of(&dest).unwrap(),
                files: ops::merge_clashes(&src, &dest, true).into_iter().collect(),
                ..Default::default()
            };
            let over = PutItem {
                sub: sub.map(str::to_string),
                replace: Some(over),
                ..item(src.clone(), op)
            };
            let batch = Batch {
                items: vec![over],
                bins: Some(bins.clone()),
                history: Some(history.clone()),
                target: Some(ops::Target::of(&p("to")).with(&sub.into_iter().collect())),
            };
            let (wake, woke) = waker();
            let mut job = PutJob::start_asking(batch, p("to"), ACTION_DEADLINE, wake);
            let mut steps = Vec::new();
            while !(job.is_finished() && job.settled()) {
                woke.recv_timeout(CEILING).expect("a wake");
                for ev in job.poll() {
                    let PutEvent::Landed { landed, id, copied, unlisted, left, over, .. } = ev
                    else {
                        continue;
                    };
                    steps.extend(over.steps);
                    if !over.merge {
                        steps.push(Undoable::landed(
                            (&src, op == DropOp::Move),
                            p("to").join(landed),
                            unlisted,
                            id,
                            copied,
                            left.stayed,
                            None,
                        ));
                    }
                }
            }
            let entry = About { label: None, places: job.places() }.entry(steps);
            history.push(entry.expect("the put"));
            let read = |p: &Path| std::fs::read_to_string(p).unwrap_or_default();
            let new = p("from").join(file);
            let done = [read(&new), "new".into()];
            let turns = [(false, ["new".into(), "old".into()]), (true, done)];
            for (redo, there) in turns.into_iter().take(if name == "R" { 1 } else { 2 }) {
                turned_past_a_link((&history, redo), &bins, (&p(swapped), &p(away)));
                let case = format!("{base:?} {op:?} {name} {swapped} {away}, redo {redo}");
                assert_eq!([read(&new), read(&old)], there, "{case}");
            }
        }
    }

    #[test]
    fn of_two_puts_at_once_the_last_makes_room_and_spares_what_both_replaced() {
        // Until both are in the history, clearing the bin could erase the other's file.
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
                    bins: Some(bins.clone()),
                    history: Some(window()),
                    target: None,
                };
                dead::hold("landed", &at);
                let (wake, woke) = waker();
                let job = PutJob::start_asking(batch, p("dest"), ACTION_DEADLINE, wake);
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

    #[test]
    fn a_retry_replaces_the_file_that_its_bin_refused_before() {
        // The bin refuses the old file once; it is still the one the Yes was about.
        for (name, files) in [("a.txt", &["a.txt"][..]), ("R", &["R/a.txt", "R/last.txt"][..])] {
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
                bins: Some(Bins::new(p("Trash"), Vec::new())),
                history: None,
                target: None,
            };
            let (wake, woke) = waker();
            let job = PutJob::start_asking(batch, p("dest"), ACTION_DEADLINE, wake);
            ops::AFTER_SWAP.set(None);
            let last = files[files.len() - 1];
            let read = |n: &str| std::fs::read_to_string(p(n)).unwrap();
            let got = run_deciding(job, woke, |job| {
                assert_eq!(read(&format!("dest/{last}")), "old", "it is back");
                job.meter().decide(Decision::Retry);
            });
            let PutEvent::Failed { error, .. } = &got[0] else { panic!("{got:?}") };
            assert!(
                error.to_string().ends_with(
                    "the existing file could not go to the Recycle Bin and is still there: the bin \
                     refuses"
                ),
                "{error}"
            );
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

    #[test]
    fn an_old_file_that_loses_its_name_as_the_bin_refuses_it_is_kept_beside_and_told_of() {
        // On a drive without swaps, as the bin refuses the file or the job is cancelled there.
        for op in [DropOp::Copy, DropOp::Move] {
            for (name, file, pulled) in
                [("a.txt", "a.txt", false), ("R", "R/a.txt", false), ("a.txt", "a.txt", true)]
            {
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
                    bins: Some(Bins::new(p("Trash"), Vec::new())),
                    history: None,
                    target: None,
                };
                let (wake, woke) = waker();
                crate::places::PULLED.set(pulled.then(|| p("dest")));
                let job = PutJob::start_asking(batch, p("dest"), ACTION_DEADLINE, wake);
                crate::places::PULLED.set(None);
                ops::NO_EXCHANGE.set(false);
                ops::AFTER_SWAP.set(None);
                let mut told = ops::Told::default();
                for ev in run_deciding(job, woke, |job| job.meter().decide(Decision::Skip)) {
                    if let PutEvent::OldBeside { path, name } = ev {
                        told.old_beside(&path, &name);
                    }
                }
                let at = p("dest").join(file);
                let read = |p: PathBuf| std::fs::read_to_string(p).unwrap();
                assert_eq!(read(at.clone()), "theirs", "{op:?} {name}");
                assert_eq!(read(at.with_file_name("a (2).txt")), "old", "{op:?} {name}");
                let told = told.into_box();
                assert_eq!(told.is_none(), pulled, "{op:?} {name}");
                let Some((_, text)) = told else { continue };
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
        let dest = t.folder("dest");
        let late = t.path().join("late.txt");
        let (wake, woke) = waker();
        let job = PutJob::start_asking(
            vec![item(late.clone(), DropOp::Copy)],
            dest.clone(),
            ACTION_DEADLINE,
            wake,
        );
        let got = run_deciding(job, woke, |job| {
            std::fs::write(&late, "now").unwrap();
            job.meter().flushed(Err(std::io::Error::from_raw_os_error(libc::EIO)));
            job.meter().decide(Decision::Retry);
        });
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
        assert_eq!(std::fs::read_to_string(dest.join("late.txt")).unwrap(), "now");
    }

    #[test]
    fn a_retry_on_a_share_removes_only_the_empty_file_that_its_refused_rename_left() {
        use crate::testfs::dead;
        for theirs in [None, Some("theirs"), Some("")] {
            let t = tempfile::tempdir().unwrap();
            let (src, dest) = (t.file("s9.bin", "new"), t.folder("dest"));
            crate::flock::tests::on_share(&dest, crate::flock::tests::Share::Numbered);
            let to = dest.join("s9.bin");
            let mode = |mode| {
                std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(mode)).unwrap();
            };
            let (wake, woke) = waker();
            dead::hold("name held", &to);
            let items = vec![item(src, DropOp::Copy)];
            let job = PutJob::start_asking(items, dest.clone(), ACTION_DEADLINE, wake);
            dead::reached_soon("name held", &to);
            mode(0o555);
            dead::let_go("name held", &to);
            let got = run_deciding(job, woke, |job| {
                assert_eq!(std::fs::read(&to).unwrap(), b"");
                mode(0o755);
                if let Some(text) = theirs {
                    // An empty one is another file, on ext4 with the number of ours.
                    if text.is_empty() {
                        std::fs::remove_file(&to).unwrap();
                    }
                    std::fs::write(&to, text).unwrap();
                }
                job.meter().decide(Decision::Retry);
            });
            let read = |name| std::fs::read_to_string(dest.join(name)).ok();
            let now = [read("s9.bin"), read("s9 (2).bin")];
            let want = match theirs {
                None => [Some("new"), None],
                Some(_) => [theirs, Some("new")],
            };
            assert_eq!(now.each_ref().map(Option::as_deref), want, "{theirs:?}: {got:?}");
        }
    }

    #[test]
    fn a_large_copy_hears_of_what_a_drive_hides_before_its_end() {
        let t = tempfile::tempdir().unwrap();
        let src = t.file("big.bin", vec![1; 5 << 20]);
        let (wake, woke) = waker();
        let job = crate::testfs::hiding(progress::Hidden::Error, 5 << 30, || {
            let to = t.folder("dest");
            PutJob::start_asking(vec![item(src, DropOp::Copy)], to, ACTION_DEADLINE, wake)
        });
        let mut counted = 0;
        run_deciding(job, woke, |job| {
            counted = job.meter().snapshot().bytes;
            job.meter().decide(Decision::Abort);
        });
        assert!((1..=2 << 20).contains(&counted), "{counted}");
    }

    #[test]
    fn a_retry_takes_back_what_the_lost_attempt_counted() {
        const LEN: usize = 3000;
        progress::FLUSH_FAULT.set(Some(progress::FlushFault::AtClose));
        for (src, clash) in [("one.bin", false), ("src", false), ("src", true)] {
            let t = tempfile::tempdir().unwrap();
            let dest = t.folder("dest");
            t.file("one.bin", vec![1; LEN]);
            t.folder("src").file("in.bin", vec![1; LEN]);
            let replace = clash.then(|| crate::replace::Replacing {
                seen: crate::replace::Seen::of(&dest.folder(src)).unwrap(),
                ..Default::default()
            });
            let it = PutItem { replace, ..item(t.path().join(src), DropOp::Copy) };
            let (wake, woke) = waker();
            let job = PutJob::start_asking(vec![it], dest, ACTION_DEADLINE, wake);
            let mut counts = Vec::new();
            run_deciding(job, woke, |job| {
                counts.push(job.meter().snapshot().bytes);
                job.meter().decide(match counts.len() {
                    1 => Decision::Retry,
                    _ => Decision::Abort,
                });
            });
            assert_eq!(counts, [LEN as u64; 2], "{src}, clash {clash}");
        }
        progress::FLUSH_FAULT.set(None);
    }

    /// A folder holding `a.txt`, `sub/b.txt` (mode 000) and `sub/c.txt`, copied into `dest` on a
    /// job that answers `pick` on each failure.
    fn copy_with_a_locked_file(t: &Path, pick: Decision) -> Vec<PutEvent> {
        let (src, dest) = (t.join("src"), t.join("dest"));
        std::fs::create_dir_all(src.join("sub")).unwrap();
        std::fs::create_dir_all(&dest).unwrap();
        for name in ["a.txt", "sub/b.txt", "sub/c.txt"] {
            std::fs::write(src.join(name), name).unwrap();
        }
        let locked = src.join("sub/b.txt");
        let mode = |m| std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(m));
        mode(0o000).unwrap();
        let (wake, woke) = waker();
        let job = PutJob::start_asking(vec![item(src, DropOp::Copy)], dest, ACTION_DEADLINE, wake);
        let got = run_deciding(job, woke, |job| job.meter().decide(pick));
        mode(0o644).unwrap();
        got
    }

    #[test]
    fn a_folder_copy_asks_about_an_unreadable_file_and_a_skip_copies_the_rest() {
        let t = tempfile::tempdir().unwrap();
        let got = copy_with_a_locked_file(t.path(), Decision::Skip);
        let [
            PutEvent::Failed { index: 0, error, .. },
            PutEvent::Landed { index: 0, .. },
            PutEvent::Finished,
        ] = got.as_slice()
        else {
            panic!("one question about the locked file, then the folder lands: {got:?}");
        };
        assert_eq!(error.to_string(), "sub/b.txt: Access is denied");
        let copy = t.path().join("dest/src");
        assert_eq!(std::fs::read_to_string(copy.join("a.txt")).unwrap(), "a.txt");
        assert_eq!(std::fs::read_to_string(copy.join("sub/c.txt")).unwrap(), "sub/c.txt");
        assert!(!copy.join("sub/b.txt").exists());
    }

    #[test]
    fn cancel_on_a_file_in_a_folder_copy_ends_the_put_without_asking_again() {
        let t = tempfile::tempdir().unwrap();
        let got = copy_with_a_locked_file(t.path(), Decision::Abort);
        assert!(
            matches!(got.as_slice(), [PutEvent::Failed { index: 0, .. }, PutEvent::Finished]),
            "{got:?}"
        );
        let left = std::fs::read_dir(t.path().join("dest")).unwrap().count();
        assert_eq!(left, 0);
    }

    #[test]
    fn a_cancel_with_the_drive_gone_names_the_part_it_leaves() {
        let t = tempfile::tempdir().unwrap();
        let (src, dest) = (t.path().join("src"), t.path().join("dest"));
        std::fs::create_dir(&src).unwrap();
        std::fs::create_dir(&dest).unwrap();
        src.file("big.bin", vec![7; 2 << 20]);
        let (wake, woke) = waker();
        ops::LOST.set(true);
        let job = PutJob::start_asking(
            vec![item(src, DropOp::Copy)],
            dest.clone(),
            ACTION_DEADLINE,
            wake,
        );
        ops::LOST.set(false);
        let got = run_deciding(job, woke, |job| job.meter().decide(Decision::Abort));
        let [
            PutEvent::Failed { index: 0, .. },
            PutEvent::Unfinished { paths, .. },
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
        for (errno, said) in [(Some(libc::EACCES), 1), (Some(libc::EOPNOTSUPP), 0), (None, 0)] {
            let t = tempfile::tempdir().unwrap();
            let (src, dest) = (t.path().join("src"), t.path().join("dest"));
            std::fs::create_dir(&src).unwrap();
            std::fs::create_dir(&dest).unwrap();
            for name in ["a.txt", "b.txt"] {
                std::fs::write(src.join(name), name).unwrap();
            }
            let (wake, woke) = waker();
            ops::TIMES_FAIL.set(errno);
            let job = PutJob::start(vec![item(src, DropOp::Copy)], dest.clone(), wake);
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
        let tx = Arc::new(Failures { tx, ended: Arc::default(), give_up: Arc::default() });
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
        let tx = Arc::new(Failures { tx, ended: Arc::new(true.into()), give_up: Arc::default() });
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
        let e = std::io::Error::from_raw_os_error(libc::EIO);
        let answer =
            crate::testfs::hiding(progress::Hidden::Nothing, 0, || ask(Path::new("/src/sub"), e));
        let (Decision::Abort, ops::Why::Failed(why)) = answer else {
            panic!("{answer:?}");
        };
        assert!(why.starts_with("The drive is full"), "{why}");
        assert!(declined.get());
    }

    /// The events, source and destination of a move to another drive that meets an unreadable file;
    /// None when /dev/shm shares the temp dir's drive.
    fn move_with_a_locked_file(
        shm: &Path,
        t: &Path,
        answer: impl Fn(&PutJob),
    ) -> Option<(Vec<PutEvent>, PathBuf, PathBuf)> {
        use std::os::unix::fs::MetadataExt;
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
        shm.file(".hidden", "src\n");
        let locked = src.join("sub/b.txt");
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
        let (wake, woke) = waker();
        let job = PutJob::start_asking(
            vec![item(src.clone(), DropOp::Move)],
            dest.clone(),
            ACTION_DEADLINE,
            wake,
        );
        let got = run_deciding(job, woke, answer);
        Some((got, src, dest))
    }

    /// A copy of `src` (holding `files`, `locked` among them unreadable) over `dest/src`, which
    /// holds `sub/old.txt`, answered Yes to the merge and `answer` about the unreadable file.
    fn merge_with_a_locked_file(
        t: &Path,
        files: &[&str],
        locked: &str,
        answer: impl Fn(&PutJob),
    ) -> (Vec<PutEvent>, PathBuf, PathBuf) {
        let (src, dest) = (t.join("src"), t.join("dest"));
        std::fs::create_dir_all(src.join("sub")).unwrap();
        std::fs::create_dir_all(dest.join("src/sub")).unwrap();
        for name in files {
            std::fs::create_dir_all(src.join(name).parent().unwrap()).unwrap();
            std::fs::write(src.join(name), name).unwrap();
        }
        dest.file("src/sub/old.txt", "old");
        let locked = src.join(locked);
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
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
        let (wake, woke) = waker();
        let job = PutJob::start_asking(vec![it], dest.clone(), ACTION_DEADLINE, wake);
        let got = run_deciding(job, woke, answer);
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o644)).unwrap();
        (got, src, dest.join("src"))
    }

    #[test]
    fn a_skip_in_a_replace_merge_goes_on_with_the_rest_and_names_the_file() {
        let t = tempfile::tempdir().unwrap();
        let decide = |job: &PutJob| job.meter().decide(Decision::Skip);
        let files = ["a.txt", "sub/b.txt", "sub/c.txt"];
        let (got, _, merged) = merge_with_a_locked_file(t.path(), &files, files[1], decide);
        let [
            PutEvent::Failed { index: 0, .. },
            PutEvent::Landed { index: 0, replaced: true, left, .. },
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
        let t = tempfile::tempdir().unwrap();
        let locked = t.path().join("src/sub/b.txt");
        let decide = move |job: &PutJob| {
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o644)).unwrap();
            job.meter().decide(Decision::Retry);
        };
        let files = ["a.txt", "sub/b.txt"];
        let (got, _, merged) = merge_with_a_locked_file(t.path(), &files, files[1], decide);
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
    fn cancel_a_merge_at(
        files: &[&str],
        locked: &str,
        named: &[(&str, ops::Why)],
        merged_tree: &[&str],
    ) {
        let t = tempfile::tempdir().unwrap();
        let decide = |job: &PutJob| job.meter().decide(Decision::Abort);
        let (got, src, merged) = merge_with_a_locked_file(t.path(), files, locked, decide);
        let [
            PutEvent::Failed { index: 0, .. },
            PutEvent::Landed { index: 0, left, .. },
            PutEvent::Finished,
        ] = got.as_slice()
        else {
            panic!("{locked}: one question, then the merge lands: {got:?}");
        };
        let left: Vec<_> =
            (left.named.iter()).map(|l| (l.path.to_str().unwrap(), l.why.clone())).collect();
        assert_eq!(left, named, "{locked}");
        assert_eq!(tree(&merged), merged_tree, "{locked}: what merged stays");
        let folders = files.iter().filter_map(|f| Some(f.rsplit_once('/')?.0));
        let mut whole: Vec<&str> = files.iter().copied().chain(folders).chain(["sub"]).collect();
        whole.sort();
        whole.dedup();
        assert_eq!(tree(&src), whole, "{locked}: a copy keeps its source");
    }

    #[test]
    fn a_cancel_in_a_replace_merge_keeps_what_it_merged_and_names_the_rest() {
        let denied = || ops::Why::Failed("Access is denied".into());
        let stopped = || ops::Why::Stopped;
        cancel_a_merge_at(
            &["a.txt", "b.txt", "c.txt"],
            "b.txt",
            &[("b.txt", denied()), ("c.txt", stopped()), ("sub", stopped())],
            &["a.txt", "sub", "sub/old.txt"],
        );
        cancel_a_merge_at(
            &["sub/a.txt", "sub/b.txt", "z.txt"],
            "sub/b.txt",
            &[("sub/b.txt", denied()), ("z.txt", stopped())],
            &["sub", "sub/a.txt", "sub/old.txt"],
        );
        // In a folder that the merge copies whole.
        cancel_a_merge_at(
            &["a.txt", "new/b.txt"],
            "new/b.txt",
            &[("new", stopped()), ("sub", stopped())],
            &["a.txt", "sub", "sub/old.txt"],
        );
    }

    #[test]
    fn a_cancel_in_a_nested_folder_of_a_merge_that_merged_nothing_ends_without_another_box() {
        let t = tempfile::tempdir().unwrap();
        let decide = |job: &PutJob| job.meter().decide(Decision::Abort);
        let (got, _, merged) =
            merge_with_a_locked_file(t.path(), &["sub/a.txt"], "sub/a.txt", decide);
        assert!(
            matches!(got.as_slice(), [PutEvent::Failed { index: 0, .. }, PutEvent::Finished]),
            "one question, then the job ends: {got:?}"
        );
        assert_eq!(tree(&merged), ["sub", "sub/old.txt"]);
    }

    #[test]
    fn a_replace_merge_failing_on_an_entry_tells_whether_part_had_merged() {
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
            let it = PutItem {
                replace: Some(crate::replace::Replacing {
                    seen: crate::replace::Seen::of(&dest.join("src"))
                        .expect("the folder to merge into"),
                    gone: [PathBuf::new()].into(),
                    ..Default::default()
                }),
                ..item(src.clone(), DropOp::Copy)
            };
            let got = put(vec![it], dest.clone());
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o644)).unwrap();
            let merged = match got.as_slice() {
                [PutEvent::Failed { index: 0, merged: false, .. }, PutEvent::Finished] => false,
                [
                    PutEvent::Did(over),
                    PutEvent::Failed { index: 0, merged: true, .. },
                    PutEvent::Finished,
                ] => over.merge && over.steps.len() == 1,
                _ => panic!("the merge fails: {got:?}"),
            };
            (merged, tree(&dest.join("src")))
        };
        let after_one = fail_at("b.txt");
        assert_eq!(after_one, (true, vec!["a.txt".to_string()]));
        assert_eq!(fail_at("a.txt"), (false, Vec::new()));
    }

    #[test]
    fn a_merge_failing_after_the_watch_gave_up_tells_in_the_give_up_that_part_merged() {
        let t = tempfile::tempdir().unwrap();
        let (src, dest) = (t.path().join("src"), t.path().join("dest"));
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(dest.join("src")).unwrap();
        for name in ["a.txt", "b.txt"] {
            std::fs::write(src.join(name), name).unwrap();
        }
        let locked = src.join("b.txt");
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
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
        let (wake, woke) = waker();
        let mut job = PutJob::start_until(
            vec![it],
            dest.clone(),
            meter,
            Duration::from_millis(300),
            Clock::Real,
            wake,
        );
        crate::testfs::dead::reached_soon("give up", &give_up);
        crate::testfs::dead::let_go("rename", &merged);
        returned(&job, &woke);
        crate::testfs::dead::let_go("give up", &give_up);
        let mut got = Vec::new();
        while !job.is_finished() {
            woke.recv_timeout(CEILING).expect("a wake");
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
        assert_eq!(tree(&dest.join("src")), ["a.txt"]);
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
        let (shm, t) = (tempfile::tempdir_in("/dev/shm").unwrap(), tempfile::tempdir().unwrap());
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
        assert!(copied.is_none(), "a move that left part of its folder is still a move");
        assert_eq!(tree(&src), ["sub", "sub/b.txt"]);
        assert_eq!(
            std::fs::read_to_string(shm.path().join(".hidden")).unwrap(),
            "src\n",
            "the folder left behind stays hidden"
        );
        let moved = dest.join("src");
        assert_eq!(tree(&moved), ["a.txt", "ln", "sub", "sub/c.txt"]);
        assert_eq!(std::fs::read_to_string(moved.join("sub/c.txt")).unwrap(), "sub/c.txt");
        assert_eq!(std::fs::read_link(moved.join("ln")).unwrap(), Path::new("a.txt"));
    }

    #[test]
    fn a_cancel_on_a_move_to_another_drive_keeps_the_source_whole_and_leaves_no_part() {
        let (shm, t) = (tempfile::tempdir_in("/dev/shm").unwrap(), tempfile::tempdir().unwrap());
        for answer in
            [(|job: &PutJob| job.meter().decide(Decision::Abort)) as fn(&PutJob), |job: &PutJob| {
                job.meter().cancel()
            }]
        {
            let (shm, t) = (shm.path().join("run"), t.path().join("run"));
            let _ = std::fs::remove_dir_all(&t);
            std::fs::create_dir_all(&shm).unwrap();
            std::fs::create_dir_all(&t).unwrap();
            let Some((got, src, dest)) = move_with_a_locked_file(&shm, &t, answer) else {
                return;
            };
            assert!(
                matches!(got.as_slice(), [PutEvent::Failed { index: 0, .. }, PutEvent::Finished]),
                "the answer ends the wait and the put: {got:?}"
            );
            assert_eq!(tree(&src), ["a.txt", "ln", "sub", "sub/b.txt", "sub/c.txt"]);
            assert_eq!(tree(&dest), Vec::<String>::new());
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
        src.file("a", vec![1; 3000]);
        src.file("sub/b", vec![2; 5000]);
        t.file("c", vec![3; 2_500_000]);
        let (wake, woke) = waker();
        let job = PutJob::start(
            vec![item(src.clone(), DropOp::Copy), item(t.path().join("c"), DropOp::Copy)],
            dest.clone(),
            wake,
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
    fn a_put_onto_a_drive_with_a_failing_flush_reports_failure() {
        ONTO_A_DRIVE.set(Some(true));
        progress::FLUSH_FAULT.set(Some(progress::FlushFault::Eio));
        let eio = ops::PutError::Io(std::io::Error::from_raw_os_error(libc::EIO)).to_string();
        for (pulled, why) in [(false, &*eio), (true, "the drive STICK is not connected")] {
            let t = tempfile::tempdir().unwrap();
            let dest = t.folder("STICK");
            t.file("a", "a");
            crate::places::PULLED.set(pulled.then(|| dest.clone()));
            let got = put(vec![item(t.path().join("a"), DropOp::Copy)], dest);
            crate::places::PULLED.set(None);
            assert!(
                matches!(
                    got.as_slice(),
                    [
                        PutEvent::Landed { index: 0, .. },
                        PutEvent::Unflushed { error },
                        PutEvent::Finished,
                    ] if error.to_string() == why
                ),
                "the item lands, then the flush's failure comes before Finished: {got:?}"
            );

            let dest = t.folder("STICK/docs");
            let why = match pulled {
                true => ops::Why::Unplugged { drive: "STICK".into(), ntfs: false },
                false => ops::Why::Failed(eio.clone()),
            };
            t.file("folder/a", "a");
            t.file("over", "new");
            let seen = crate::replace::Seen::of(&dest.file("over", "old")).unwrap();
            for name in ["a", "folder", "over"] {
                let over = Replacing { seen, ..Default::default() }.for_good();
                let replace = (name == "over").then_some(over);
                let moved = PutItem { replace, ..item(t.path().join(name), DropOp::Move) };
                crate::places::PULLED.set(pulled.then(|| t.path().join("STICK")));
                // The one after the new name.
                progress::FLUSH_FAULT.set(Some(progress::FlushFault::After(1)));
                crate::trash::CROSS_MOUNTS.set(true);
                let got = put(vec![moved], dest.clone());
                crate::trash::CROSS_MOUNTS.set(false);
                progress::FLUSH_FAULT.set(Some(progress::FlushFault::Eio));
                crate::places::PULLED.set(None);
                let [PutEvent::Landed { left, .. }, ..] = &got[..] else { panic!("{got:?}") };
                assert_eq!(*left, ops::LeftOut::whole(why.clone()), "{name}");
                assert!(t.path().join(name).exists(), "{name}");
            }
        }

        progress::FLUSH_FAULT.set(None);
        let t = tempfile::tempdir().unwrap();
        let dest = t.folder("STICK");
        t.file("a", "a");
        crate::places::PULLED.set(Some(dest.clone()));
        ops::FS_TYPE.set(Some(libc::MSDOS_SUPER_MAGIC as u64));
        let got = put(vec![item(t.path().join("a"), DropOp::Copy)], dest.clone());
        ops::FS_TYPE.set(None);
        crate::places::PULLED.set(None);
        progress::FLUSH_FAULT.set(Some(progress::FlushFault::Eio));
        let [PutEvent::Landed { .. }, PutEvent::Unsure { paths, .. }, PutEvent::Finished] =
            &got[..]
        else {
            panic!("without a journal the box names what landed: {got:?}");
        };
        assert_eq!(*paths, [dest.join("a")]);

        // Off another file system, as one that shares blocks copies none.
        let (from, t) = (tempfile::tempdir_in("/dev/shm").unwrap(), tempfile::tempdir().unwrap());
        let large = from.file("large", vec![1; 2 * progress::WINDOW as usize + 1]);
        let (wtx, woke) = channel();
        let dest = t.path().to_path_buf();
        let job = PutJob::start(vec![item(large, DropOp::Copy)], dest, move || _ = wtx.send(()));
        let got = run(job, woke);
        assert!(
            matches!(&got[0], PutEvent::Failed { index: 0, error, .. } if error.to_string() == eio),
            "a large file whose end is not on the drive is told by its name: {got:?}"
        );
        assert_eq!(std::fs::read_dir(t.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_drive_flush_that_stops_answering_reports_unflushed() {
        ONTO_A_DRIVE.set(Some(true));
        let release: &'static std::sync::Barrier = Box::leak(Box::new(std::sync::Barrier::new(2)));
        progress::FLUSH_FAULT.set(Some(progress::FlushFault::Hang(release)));
        let t = tempfile::tempdir().unwrap();
        let dest = t.folder("dest");
        t.file("a", "a");
        let clock = Clock::held();
        let (wake, woke) = waker();
        let job = PutJob::start_until(
            vec![item(t.path().join("a"), DropOp::Copy)],
            dest,
            Arc::default(),
            Duration::from_millis(100),
            clock.clone(),
            wake,
        );
        let got = run_held(job, woke, &clock, |m, _| m.stirring().1 == progress::Rest::Flushing);
        release.wait();
        assert!(
            matches!(
                got.as_slice(),
                [
                    PutEvent::Landed { index: 0, .. },
                    PutEvent::Unflushed { error: ops::PutError::NotResponding },
                    PutEvent::Finished,
                ]
            ),
            "the item lands, then the hung flush is Unflushed, not Failed: {got:?}"
        );
    }

    #[test]
    fn the_flush_after_the_last_item_of_a_job_has_the_time_of_a_flush() {
        ONTO_A_DRIVE.set(Some(false));
        let release: &'static std::sync::Barrier = Box::leak(Box::new(std::sync::Barrier::new(2)));
        progress::FLUSH_FAULT.set(Some(progress::FlushFault::Hang(release)));
        let hangs = |meter: &Meter| {
            until("a flush", || meter.stirring().1 == progress::Rest::Flushing);
            release.wait();
        };
        let (t, far) = (tempfile::tempdir().unwrap(), tempfile::tempdir_in("/dev/shm").unwrap());
        let (a, b, stick) = (t.file("a", "a"), far.file("b", "b"), t.folder("stick"));
        let binned = crate::trash::trash_in(&far.path().join("Trash"), &b).unwrap();
        ops::FS_TYPE.set(Some(libc::MSDOS_SUPER_MAGIC as u64));
        let mut put = PutJob::start(vec![item(a, DropOp::Copy)], stick.clone(), || {});
        until("the copy lands", || !put.poll().is_empty());
        hangs(put.meter());
        let back = Removal::Restore {
            files: binned.files.clone(),
            record: Some(binned),
            over: None,
            into: Some(ops::Target::of(&stick)),
            agreed: None,
        };
        let mut restore = RemoveJob::start(vec![back], None, || {});
        until("the item is back", || !restore.poll().is_empty());
        hangs(restore.meter());
    }

    #[test]
    fn a_drive_folder_that_cannot_be_read_is_flushed_through_the_folder_above() {
        ONTO_A_DRIVE.set(Some(true));
        let t = tempfile::tempdir().unwrap();
        let dest = t.folder("dest");
        t.file("a", "a");
        std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(0o300)).unwrap();
        let copy = || put(vec![item(t.path().join("a"), DropOp::Copy)], dest.clone());
        let got = copy();
        let fat = libc::MSDOS_SUPER_MAGIC as u64;
        crate::testfs::unflushable(fat, copy);
        std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(
            matches!(got.as_slice(), [PutEvent::Landed { index: 0, .. }, PutEvent::Finished]),
            "the item lands and the flush passes: {got:?}"
        );
        assert!(crate::testfs::keeps_a_later_original(&dest, Some(fat)), "the job was noted");
    }

    #[test]
    fn a_copy_onto_the_internal_disk_ends_without_a_flush() {
        ONTO_A_DRIVE.set(Some(false));
        let t = tempfile::tempdir().unwrap();
        let dest = t.folder("dest");
        t.file("a", "a");
        let (wake, woke) = waker();
        let job = PutJob::start(vec![item(t.path().join("a"), DropOp::Copy)], dest.clone(), wake);
        let meter = job.meter.clone();
        run(job, woke);
        assert_eq!(meter.snapshot().phase, Phase::Copying);
        assert_eq!(std::fs::read(dest.join("a")).unwrap(), b"a");
    }

    #[test]
    fn a_move_within_a_drive_is_one_item_of_no_bytes_and_ends_where_a_fat_drive_takes_no_flush() {
        for (fs, moved) in [(0x4d44, 1), (0x2011_bab0, 1), (0xef53, 2)] {
            let t = tempfile::tempdir().unwrap();
            let p = |n: &str| t.path().join(n);
            std::fs::create_dir(p("dest")).unwrap();
            ["a", "b"].iter().for_each(|n| std::fs::write(p(n), "12345").unwrap());
            let (wtx, woke) = channel();
            let items = ["a", "b"].map(|n| item(p(n), DropOp::Move)).into();
            let job = crate::testfs::unflushable(fs, || {
                PutJob::start(items, p("dest"), move || _ = wtx.send(()))
            });
            let meter = job.meter.clone();
            let got = run(job, woke);
            assert_eq!(std::fs::read_dir(p("dest")).unwrap().count(), moved, "{fs:x}: {got:?}");
            let failed = got.iter().any(|ev| matches!(ev, PutEvent::Failed { index: 0, .. }));
            assert_eq!(failed, moved == 1, "{fs:x}: {got:?}");
            let got = meter.snapshot();
            assert_eq!((got.total_bytes, got.total_items), (0, 2));
            assert_eq!(got.phase, Phase::Copying);
        }
    }

    #[test]
    fn a_failure_on_a_drive_that_was_pulled_out_names_the_drive() {
        let t = tempfile::tempdir().unwrap();
        let (stick, home) = (t.path().join("STICK"), t.path().join("home"));
        [&stick, &home].iter().for_each(|d| std::fs::create_dir(d).unwrap());
        for (dir, src) in [(&stick, &home), (&home, &stick)] {
            let gone = || ops::PutError::Io(std::io::ErrorKind::NotFound.into());
            let src = src.join("a.txt");
            assert_ne!(
                met(gone(), dir, &src, &src).to_string(),
                "the drive STICK is not connected"
            );
            crate::places::PULLED.set(Some(stick.clone()));
            let said = met(gone(), dir, &src, &src).to_string();
            crate::places::PULLED.set(None);
            assert_eq!(said, "the drive STICK is not connected");
        }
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
        until("the copy reads", || meter.snapshot().bytes > 0);
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(meter.snapshot().bytes, 1 << 20, "held after the first chunk");
        let names = || -> Vec<String> {
            let entries = std::fs::read_dir(&dest).unwrap().flatten();
            entries.map(|e| e.file_name().to_string_lossy().into_owned()).collect()
        };
        let held = names();
        assert!(
            matches!(&held[..], [part] if part.starts_with(".reprise-") && part.ends_with(".part")),
            "only a hidden part is there while paused, not big: {held:?}"
        );
        meter.cancel();
        assert!(copy.join().unwrap().is_err());
        assert!(names().is_empty());
    }

    #[test]
    fn cancel_skips_the_rest() {
        let t = tempfile::tempdir().unwrap();
        let dest = t.folder("dest");
        t.file("a.txt", "");
        let (wake, woke) = waker();
        let job =
            PutJob::start(vec![item(t.path().join("a.txt"), DropOp::Copy)], dest.clone(), wake);
        job.meter().cancel();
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
        t.file("a.txt", "a");
        let dest = t.folder("dest");
        let (release, gate) = channel();
        let clock = Clock::held();
        let (wake, woke) = waker();
        let job = PutJob::start_until(
            vec![item(t.path().join("a.txt"), DropOp::Copy), stuck(t.path().join("a.txt"), gate)],
            dest,
            Arc::default(),
            Duration::from_millis(300),
            clock.clone(),
            wake,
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
                    PutEvent::Failed { index: 1, error: ops::PutError::NotResponding, .. },
                    PutEvent::Finished,
                ]
            ),
            "a.txt lands, the stuck shortcut fails as not responding, then Finished: {got:?}"
        );
        assert!(meter.cancelled(), "the stuck call stops the put once it returns");
        release.send(()).unwrap();
    }

    #[test]
    fn a_put_that_gave_up_makes_nothing_once_its_stuck_call_returns() {
        let t = tempfile::tempdir().unwrap();
        t.file("a.txt", "a");
        let dest = t.folder("dest");
        let (release, gate) = channel();
        let (wake, woke) = waker();
        let mut job = PutJob::start_until(
            vec![stuck(t.path().join("a.txt"), gate)],
            dest.clone(),
            Arc::default(),
            Duration::from_millis(300),
            Clock::Real,
            wake,
        );
        while !job.is_finished() {
            woke.recv_timeout(CEILING).expect("a wake");
            job.poll();
        }
        assert!(!job.settled());
        release.send(()).unwrap();
        returned(&job, &woke);
        let landed: Vec<_> = std::fs::read_dir(&dest).unwrap().flatten().collect();
        assert!(landed.is_empty(), "no shortcut lands: {landed:?}");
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
        let (wake, woke) = waker();
        let mut job = PutJob::start_until(
            items,
            dest.to_path_buf(),
            Arc::default(),
            Duration::from_millis(300),
            Clock::Real,
            wake,
        );
        let mut got = Vec::new();
        while !job.is_finished() {
            woke.recv_timeout(CEILING).expect("a wake");
            got.extend(job.poll());
        }
        assert!(
            matches!(
                got.as_slice(),
                [
                    PutEvent::Failed { index: 0, error: ops::PutError::NotResponding, .. },
                    PutEvent::Finished,
                ]
            ),
            "fails as not responding: {got:?}"
        );
        meanwhile();
        crate::testfs::dead::let_go(step, at);
        returned(&job, &woke);
        job
    }

    fn names(dir: &Path) -> Vec<OsString> {
        let mut names: Vec<_> =
            (std::fs::read_dir(dir).unwrap().flatten()).map(|e| e.file_name()).collect();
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
            src.file("x.txt", "new");
            dest.file("x.txt", "old");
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
            assert_eq!(std::fs::read_to_string(dest.join("x.txt")).unwrap(), "old", "{op:?}");
            assert_eq!(names(&dest), ["x.txt"], "{op:?}: no part stays");
            assert_eq!(std::fs::read_to_string(src.join("x.txt")).unwrap(), "new", "{op:?}");
        }
    }

    #[test]
    fn a_swap_back_that_brings_back_another_writers_save_keeps_it_beside() {
        for op in [DropOp::Copy, DropOp::Move] {
            let t = tempfile::tempdir().unwrap();
            let (src, dest) = (t.path().join("src"), t.path().join("dest"));
            std::fs::create_dir_all(&src).unwrap();
            std::fs::create_dir_all(&dest).unwrap();
            src.file("x.txt", "new");
            dest.file("x.txt", "old");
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
                dest.file("saving", "saved");
                std::fs::rename(dest.join("saving"), &x).unwrap();
            });
            assert!(job.late().is_empty(), "{op:?}: nothing landed late");
            assert_eq!(std::fs::read_to_string(&x).unwrap(), "old", "{op:?}");
            assert_eq!(
                std::fs::read_to_string(dest.join("x (2).txt")).unwrap(),
                "saved",
                "{op:?}: the save is kept beside"
            );
            assert_eq!(names(&dest), ["x (2).txt", "x.txt"], "{op:?}: no part stays");
        }
    }

    #[test]
    fn a_copy_that_gave_up_in_its_landing_rename_stays_and_keeps_its_original() {
        let holds = |at: &Path| {
            let inside = at.join("2026/a.jpg");
            std::fs::read_to_string(if at.is_dir() { &inside } else { at }).unwrap()
        };
        for (op, far) in [(DropOp::Copy, false), (DropOp::Move, true)] {
            let t = tempfile::tempdir().unwrap();
            let (src, dest) = (t.path().join("src"), t.path().join("dest"));
            std::fs::create_dir_all(src.join("Photos/2026")).unwrap();
            std::fs::create_dir_all(&dest).unwrap();
            src.file("Photos/2026/a.jpg", "Photos");
            src.file("big.bin", "big.bin");
            for name in ["big.bin", "Photos"] {
                let at = dest.join(name);
                crate::trash::CROSS_MOUNTS.set(far);
                let mut job = gave_up_at(vec![item(src.join(name), op)], &dest, "rename", &at);
                crate::trash::CROSS_MOUNTS.set(false);
                let late = job.late();
                let [PutEvent::Landed { index: 0, landed, copied, left, .. }] = &late[..] else {
                    panic!("{op:?} {name}: {late:?}");
                };
                assert_eq!(landed, name);
                assert!(copied.is_some(), "its Undo takes the copy away again");
                let copied_only = matches!(&left.named[..], [ops::Left { path, why: ops::Why::Stopped }]
                    if path.as_os_str().is_empty() && left.stayed == ops::Stayed::Whole);
                assert_eq!((copied_only, left.is_empty()), (far, !far), "{op:?} {name}: {left:?}");
                assert_eq!([holds(&src.join(name)), holds(&at)], [name; 2], "{op:?}");
            }
            assert_eq!(names(&dest), ["Photos", "big.bin"], "{op:?}: no part stays");
        }
    }

    #[test]
    fn a_move_that_gave_up_in_its_rename_moves_back() {
        let t = tempfile::tempdir().unwrap();
        let (src, dest) = (t.path().join("src"), t.path().join("dest"));
        std::fs::create_dir_all(src.join("Photos")).unwrap();
        std::fs::create_dir_all(&dest).unwrap();
        src.file("x.txt", "x");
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
        assert_eq!(names(&src), ["Photos", "x.txt"]);
    }

    #[test]
    fn a_put_whose_name_another_writer_took_after_the_give_up_leaves_theirs_and_lands_late() {
        for op in [DropOp::Copy, DropOp::Move] {
            let t = tempfile::tempdir().unwrap();
            let (src, dest) = (t.path().join("src"), t.path().join("dest"));
            std::fs::create_dir_all(&src).unwrap();
            std::fs::create_dir_all(&dest).unwrap();
            src.file("x.txt", "ours");
            let at = dest.join("x.txt");
            let mut job =
                gave_up_at_then(vec![item(src.join("x.txt"), op)], &dest, "rename", &at, || {
                    let theirs = dest.file("theirs.tmp", "theirs");
                    std::fs::rename(&theirs, &at).unwrap();
                });
            let late = job.late();
            assert!(
                matches!(late.as_slice(), [PutEvent::Landed { index: 0, landed, .. }] if landed == "x.txt"),
                "{op:?}: {late:?}"
            );
            assert_eq!(std::fs::read_to_string(&at).unwrap(), "theirs", "{op:?}");
            let left: &[&str] = if op == DropOp::Copy { &["x.txt"] } else { &[] };
            assert_eq!(names(&src), left, "{op:?}: their file is not taken into the source");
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
            let [PutEvent::Landed { index: 0, landed, left, .. }] = late.as_slice() else {
                panic!("{op:?}: {late:?}");
            };
            assert_eq!(landed, "F", "{op:?}");
            // A copy that landed stays, a rename is taken back.
            let (merged, rest, stays): (&[_], &[_], &[_]) = match op {
                DropOp::Move => (&["a.txt"], &["b.txt", "c.txt"], &["b.txt", "c.txt"]),
                _ => (&["a.txt", "b.txt"], &["c.txt"], &["a.txt", "b.txt", "c.txt"]),
            };
            assert!(left.named.iter().all(|l| l.why == ops::Why::Stopped), "{op:?}: {left:?}");
            let named: Vec<_> = left.named.iter().map(|l| l.path.as_os_str()).collect();
            assert_eq!(named, rest, "{op:?}");
            assert_eq!(names(&dest.join("F")), merged, "{op:?}: what merged stays");
            assert_eq!(names(&src.join("F")), stays, "{op:?}");
        }
    }

    #[test]
    fn a_move_to_another_drive_that_kept_a_changed_file_lands_as_a_copy() {
        let (other, t) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let src = t.file("x.txt", "old");
        let at = other.path().join("x.txt");
        crate::testfs::dead::hold("rename", &at);
        let (wake, woke) = waker();
        crate::trash::CROSS_MOUNTS.set(true);
        let job = PutJob::start(vec![item(src.clone(), DropOp::Move)], other.path().into(), wake);
        crate::trash::CROSS_MOUNTS.set(false);
        crate::testfs::dead::reached_soon("rename", &at);
        std::fs::write(&src, "newer and longer").unwrap();
        crate::testfs::dead::let_go("rename", &at);
        let events = run(job, woke);
        let [PutEvent::Landed { copied, left, .. }, PutEvent::Finished] = events.as_slice() else {
            panic!("{events:?}");
        };
        assert_eq!(left.stayed, ops::Stayed::Whole);
        assert!(copied.is_some(), "its Undo removes the copy as a copy's does");
        assert_eq!(std::fs::read_to_string(&src).unwrap(), "newer and longer");
    }

    #[test]
    fn an_item_that_landed_before_its_job_gave_up_is_reported_late_and_stays() {
        let t = tempfile::tempdir().unwrap();
        let (src, dest) = (t.path().join("src"), t.path().join("dest"));
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dest).unwrap();
        src.file("x.txt", "x");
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
        let t = tempfile::tempdir().unwrap();
        let mount = t.path().join("mount");
        let (desktop, dest) = (t.path().join("Desktop"), t.path().join("Documents"));
        for d in [&mount.join("sub"), &desktop, &dest] {
            std::fs::create_dir_all(d).unwrap();
        }
        let link = desktop.join("Sub");
        std::os::unix::fs::symlink(mount.join("sub"), &link).unwrap();
        dead::stop(&mount);
        let (wake, woke) = waker();
        let job = PutJob::start_until(
            vec![item(link.clone(), DropOp::Move)],
            dest.clone(),
            Arc::default(),
            Duration::from_millis(300),
            Clock::held(),
            wake,
        );
        let got = run(job, woke);
        dead::resume(&mount);
        assert!(
            matches!(got.as_slice(), [PutEvent::Landed { .. }, PutEvent::Finished]),
            "the link lands: {got:?}"
        );
        assert!(std::fs::symlink_metadata(dest.join("Sub")).is_ok_and(|m| m.is_symlink()));
        assert!(std::fs::symlink_metadata(&link).is_err());
    }

    #[test]
    fn a_paused_put_is_not_taken_for_one_that_stopped_answering() {
        let t = tempfile::tempdir().unwrap();
        t.file("a.txt", "a");
        let dest = t.folder("dest");
        let (release, gate) = channel();
        let (wake, woke) = waker();
        let meter = Arc::new(Meter::default());
        meter.set_paused(true);
        let clock = Clock::held();
        let deadline = Duration::from_millis(500);
        let job = PutJob::start_until(
            vec![stuck(t.path().join("a.txt"), gate), item(t.path().join("a.txt"), DropOp::Copy)],
            dest.clone(),
            meter,
            deadline,
            clock.clone(),
            wake,
        );
        release.send(()).unwrap();
        until("the job parks in the pause", || job.meter().parked());
        clock.advance(deadline * 3);
        std::thread::sleep(deadline * 3);
        job.meter().set_paused(false);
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
        t.file("a.txt", "a");
        let dest = t.folder("dest");
        let (wake, woke) = waker();
        let meter = Arc::new(Meter::default());
        meter.set_paused(true);
        let job = PutJob::start_until(
            vec![item(t.path().join("a.txt"), DropOp::Copy)],
            dest.clone(),
            meter.clone(),
            ACTION_DEADLINE,
            Clock::Real,
            wake,
        );
        until("the paused put parks", || meter.parked());
        drop(job);
        assert!(crate::testfs::released(&woke, CEILING), "the put's thread and its watch end");
        assert!(meter.cancelled());
        assert!(!dest.join("a.txt").exists());
    }
}
