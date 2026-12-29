//! Deletes, Empty Recycle Bin, Restore, Rotate, a rename of several items and Undo off the caller's
//! thread, counted like a put ([`crate::jobs::PutJob`]): a walk of every item for the totals, then
//! the items in order, reported one by one. A pause or cancel takes effect between two files; a job
//! stuck for [`ACTION_DEADLINE`] fails as not responding.

use crate::batchrename;
use crate::bincap::Measured;
use crate::deadline::ACTION_DEADLINE;
use crate::ops::{Held, Target};
use crate::progress::{self, Cause, Clock, Decision, Meter, Phase, Totals};
use crate::props::{Inside, InsideWrite};
use crate::replace::Replacing;
use crate::rights;
use crate::trash::{self, Arrival, Bins, CountedBin, Emptied, Trashed};
use crate::undo::{Filled, SharedUndo, Undoable};
use reprisebus::mutex::lock;
use reprisekit::tr;
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// One item of a removal job.
#[derive(Clone, Debug)]
pub enum Removal {
    /// To the Recycle Bin, its size from the room check when it still holds.
    Trash { path: PathBuf, known: Option<Measured> },
    /// For good, file by file, while `path` holds what its question saw there.
    Erase { path: PathBuf, asked: Option<crate::ops::Marked> },
    /// A Recycle Bin entry for good while it is still the item its question asked about, `counted`
    /// ([`Arrival::of`]); `record` names it.
    EraseTrashed { files: PathBuf, record: Option<Trashed>, counted: Option<Arrival> },
    /// A Recycle Bin entry back where it came from while it is the item `record` lists, beside
    /// what holds its name but for `over`.
    Restore {
        files: PathBuf,
        record: Option<Trashed>,
        over: Option<Box<Replacing>>,
        /// The folder of a paste.
        into: Option<Target>,
        /// The [`trash::Detour::folder`] that its question named.
        agreed: Option<PathBuf>,
    },
    /// What a question counted in one trash ([`trash::Counted`]).
    Empty(Arc<CountedBin>),
    /// A picture a quarter turn in its file, clockwise when `cw`, once per file of the job
    /// ([`Removal::turns`]).
    Turn { path: PathBuf, cw: bool, seen: crate::turn::Seen },
    /// Renames that belong together, one or more ([`batchrename::steps`]).
    Rename(Arc<[(PathBuf, PathBuf)]>),
    /// `picked` for the folder `path` and everything of this user's inside ([`rights::Allowed`]).
    /// `room` is Undo's for the whole job; without one it goes without Undo.
    Allow { path: PathBuf, picked: rights::Picked, room: Option<rights::Room> },
    /// Attributes for a folder and everything inside.
    Attrs(Box<Inside>),
    /// One step of an undo ([`crate::undo::Undo::run`]).
    Undo(Box<crate::undo::Step>),
}

/// What became of an item.
#[derive(Debug)]
pub enum Removed {
    /// In the bin.
    Trashed {
        trashed: Trashed,
        /// The folder it was in, for [`crate::undo::About::places`].
        from: Target,
    },
    Erased,
    /// Back where [`trash::RestoredOver`] says, with the undo of a restore that sent a file to the
    /// bin: one step that puts both back.
    Restored {
        back: Box<trash::RestoredOver>,
        undo: Option<Box<Undoable>>,
        /// Part of it is still in the bin, listed as before.
        stays: bool,
    },
    /// An Empty of one bin, also one that failed or was cancelled part of the way.
    Emptied(Emptied),
    /// Turned, with its undo and the file that replaced; None for a file the job turned before
    /// under another name.
    Turned(Option<Box<(Undoable, crate::undo::Replaced)>>),
    /// Left as it was. The job goes on with the next picture.
    NotTurned(crate::turn::NotTurned),
    /// The undo steps of the renames that stand: all, or with the file that `failed` those that
    /// could not be reversed.
    Renamed {
        stand: Vec<Undoable>,
        failed: Option<(PathBuf, io::Error)>,
    },
    Allowed(Box<rights::Allowed>),
    /// Also one that a cancel or a failure left in part.
    Attrs(Box<InsideWrite>),
    /// The changes of the job do not fit the undo history, so none was made.
    TooMuchToUndo(rights::Picked),
    /// An undo step reversed, and what it did besides.
    Undone(crate::undo::Reversed),
}

#[derive(Debug)]
pub enum RemoveEvent {
    Done { index: usize, removed: Removed },
    Failed { index: usize, error: io::Error },
    Finished,
}

pub struct RemoveJob {
    events: Receiver<RemoveEvent>,
    meter: Arc<Meter>,
    finished: bool,
    /// See [`RemoveJob::settled`].
    settled: Arc<AtomicBool>,
    filled: Arc<Mutex<Option<Filled>>>,
}

impl Removal {
    /// Delete's item for `path` as `plan` says: to the bin or for good.
    pub fn planned(path: PathBuf, plan: crate::bincap::Plan) -> Removal {
        match plan {
            crate::bincap::Plan::Erase(asked) => Removal::Erase { path, asked },
            crate::bincap::Plan::Trash(known) => Removal::Trash { path, known },
        }
    }

    /// Rotate's items for the pictures `paths`.
    pub fn turns(paths: &[PathBuf], cw: bool) -> Vec<Removal> {
        let seen = crate::turn::Seen::default();
        let turn = |path: &PathBuf| Removal::Turn { path: path.clone(), cw, seen: seen.clone() };
        paths.iter().map(turn).collect()
    }

    /// The files and links under the item, which the bar counts. An undo step that moves within
    /// one drive is a rename, one item of no bytes.
    fn totals(&self, m: &Meter) -> Option<Totals> {
        let path = match self {
            Removal::Trash { path, .. } | Removal::Erase { path, .. } => path.clone(),
            Removal::EraseTrashed { files, .. } | Removal::Restore { files, .. } => files.clone(),
            Removal::Empty(counted) => counted.root().join("files"),
            Removal::Attrs(inside) => inside.path.clone(),
            Removal::Allow { path, picked, room } => {
                if let Some(room) = room {
                    room.count(path, picked, m);
                }
                path.clone()
            }
            Removal::Turn { .. } => return Some(Totals { bytes: 0, items: 1 }),
            Removal::Rename(steps) => {
                let items = batchrename::renamed_after(steps).last().copied().unwrap_or(0);
                return Some(Totals { bytes: 0, items });
            }
            Removal::Undo(undo) => {
                let step = &undo.step;
                let (path, back) = match step {
                    Undoable::Move { from, to, .. } | Undoable::Rename { from, to, .. } => {
                        (to, from.parent())
                    }
                    Undoable::Trash(t, ..) | Undoable::Binned { old: t, .. } => {
                        (&t.files, step.path().parent())
                    }
                    Undoable::Landed(p, ..)
                    | Undoable::New(p, _)
                    | Undoable::Unbinned { at: p, .. } => (p, None),
                    Undoable::Turned { .. }
                    | Undoable::Allowed { .. }
                    | Undoable::Folder(..)
                    | Undoable::Emptied(..)
                    | Undoable::FromBin(..) => {
                        return Some(Totals { bytes: 0, items: 1 });
                    }
                    // The zip's rewrite counts itself.
                    Undoable::InZip { .. } | Undoable::Batch(..) => {
                        return Some(Totals::default());
                    }
                };
                if back.is_some_and(|dir| crate::ops::same_device(path, dir)) {
                    // The step before counted its file.
                    return Some(Totals { bytes: 0, items: undo.carried.is_none().into() });
                }
                path.clone()
            }
        };
        progress::walk(&path, false, m)
    }

    /// The item's name for its progress and failure texts: a Recycle Bin entry's as the bin
    /// shows it ([`Trashed::name`]).
    pub fn name(&self) -> &std::ffi::OsStr {
        let path = match self {
            Removal::Trash { path, .. }
            | Removal::Erase { path, .. }
            | Removal::Turn { path, .. }
            | Removal::Allow { path, .. } => path,
            Removal::Attrs(inside) => &inside.path,
            Removal::EraseTrashed { record: Some(t), .. }
            | Removal::Restore { record: Some(t), .. } => return std::ffi::OsStr::new(&t.name),
            Removal::EraseTrashed { files, .. } | Removal::Restore { files, .. } => files,
            Removal::Empty(counted) => counted.root(),
            Removal::Rename(steps) => &steps[0].0,
            Removal::Undo(undo) => undo.step.path(),
        };
        path.file_name().unwrap_or(path.as_os_str())
    }

    /// The item itself and the folder it goes back into or out of, whose drive or permissions may
    /// fail the job's later items too ([`Cause::at`]). None for those that ask nothing.
    fn place(&self) -> Option<(PathBuf, PathBuf)> {
        let (path, folder) = match self {
            Removal::Trash { path, .. } | Removal::Erase { path, .. } => {
                (path, path.parent()?.into())
            }
            Removal::EraseTrashed { files, .. } => (files, files.parent()?.into()),
            Removal::Restore { files, into: Some(into), .. } => (files, into.shown.clone()),
            Removal::Restore { files, record, .. } => {
                let read = || trash::trashed(files).ok();
                let original = record.clone().or_else(read)?.original;
                (files, original.parent()?.into())
            }
            Removal::Empty(_)
            | Removal::Turn { .. }
            | Removal::Rename(_)
            | Removal::Allow { .. }
            | Removal::Attrs(_)
            | Removal::Undo(_) => return None,
        };
        Some((path.clone(), folder))
    }

    /// Why it does not go on: a drive of its `place` is [`crate::ops::unplugged`].
    fn unplugged(&self, (path, folder): (&Path, &Path)) -> Option<io::Error> {
        let drive = [Some(folder), path.parent()].into_iter().flatten();
        let drive = drive.into_iter().find_map(crate::ops::unplugged)?;
        let what = if matches!(self, Removal::Restore { .. }) { "restore" } else { "delete" };
        let text = tr!("delete-unplugged", drive = drive, what = what);
        Some(io::Error::new(io::ErrorKind::NotConnected, text))
    }

    /// Whether it moves something into a bin or out of one.
    fn needs_bins(&self) -> bool {
        matches!(self, Removal::Trash { .. } | Removal::Restore { .. })
    }

    /// `filled` takes what a Delete sends to the bins for the room to be made at the job's end;
    /// without it each item makes its own.
    fn run(
        &self,
        bins: Option<&Bins>,
        filled: Option<&mut Filled>,
        m: &Meter,
    ) -> io::Result<Removed> {
        match self {
            Removal::Trash { path, known } => {
                let bins = bins.ok_or_else(trash::no_trash)?;
                let from = Target::of(path.parent().unwrap_or(path));
                let trashed = match filled {
                    Some(filled) => {
                        let trashed = bins.trash_only(path, *known)?;
                        filled.deleted(&trashed.files);
                        trashed
                    }
                    None => bins.trash(path, *known)?,
                };
                Ok(Removed::Trashed { trashed, from })
            }
            Removal::Erase { path, asked } => {
                trash::erase_with_record(path, *asked, Some(m)).map(|()| Removed::Erased)
            }
            Removal::EraseTrashed { files, counted, .. } => {
                trash::erase_counted(files, counted.as_ref(), Some(m)).map(|()| Removed::Erased)
            }
            Removal::Restore { files, record, over, into, agreed } => {
                trash::check_listed(files, record.as_ref())?;
                let listed = trash::trashed(files);
                let was = listed.as_ref().ok().cloned();
                let mut t = match listed {
                    // A paste says where it goes.
                    Err(_) if into.is_some() => trash::unrecorded(files)?,
                    t => t?,
                };
                let held = match into {
                    Some(into) => Some(into.open()?),
                    None => trash::way_back(&t, agreed.as_deref())?,
                };
                if let Some(held) = &held {
                    t.original = held.shown.join(t.original.file_name().unwrap_or_default());
                }
                let folder = t.original.parent().unwrap_or(&t.original).to_path_buf();
                // What the restore makes above the item is no link.
                let place = (held.as_ref().map(Held::target))
                    .or_else(|| folder.ancestors().find(|dir| dir.is_dir()).map(Target::of));
                // Read before the restore, which may leave part of a folder there. A merge that
                // falls back to a restore beside the folder keeps the system's text.
                let is_dir =
                    |p: &std::path::Path| std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir());
                let merges = over.is_some() && is_dir(files) && is_dir(&t.original);
                let name = t.original.file_name().unwrap_or_default();
                let worded = |e: io::Error| match merges {
                    true => e,
                    false => refused_by(&folder, crate::ops::unfit::met(e, name, &folder)),
                };
                let mut back = match over {
                    Some(over) => {
                        let bins = bins.ok_or_else(trash::no_trash)?;
                        trash::restore_over(&t, held.as_ref(), over, bins, &m.cancel)
                            .map_err(worded)?
                    }
                    None => (trash::restore_free(&t, held.as_ref()).map_err(worded))
                        .map(|(to, left)| trash::RestoredOver { to, left, ..Default::default() })?,
                };
                // Undo takes the restored item back to the bin first, freeing the name for the
                // file it replaced.
                use crate::undo::{About, Label};
                let merged = std::mem::take(&mut back.merged);
                let restored = || {
                    let at = back.to.clone();
                    let landed = crate::undo::landed(&match held.as_ref().zip(at.file_name()) {
                        Some((held, name)) => held.path().join(name),
                        None => at.clone(),
                    });
                    match was {
                        Some(was) => Undoable::Unbinned { was, at, landed },
                        None => Undoable::Landed(at, landed, Label::Restore),
                    }
                };
                let named = |steps| {
                    let (label, places) = (Some(Label::Restore), place.into_iter().collect());
                    About { label, places }.entry(steps)
                };
                let undo = match back.replaced.clone() {
                    _ if back.unrecorded => None,
                    Some(old) if back.left.is_empty() => {
                        let at = back.to.clone();
                        named(vec![Undoable::displaced(old, at), restored()])
                    }
                    None if !back.merge && back.left.is_empty() => named(vec![restored()]),
                    _ => named(merged),
                };
                let stays = std::fs::symlink_metadata(files).is_ok();
                let back = Box::new(back);
                let undo = undo.map(Box::new);
                Ok(Removed::Restored { back, undo, stays })
            }
            Removal::Empty(counted) => Ok(Removed::Emptied(trash::empty(counted, Some(m)))),
            Removal::Turn { path, cw, seen } => match crate::turn::turn_once(path, *cw, seen) {
                Ok(done) => Ok(Removed::Turned(done.map(Box::new))),
                Err(crate::turn::NotTurned::Io(e)) if m.cancelled() => Err(e),
                Err(why) => {
                    log::warn!("rotate {}: {why}", path.display());
                    Ok(Removed::NotTurned(why))
                }
            },
            Removal::Rename(steps) => {
                // Read before: sshfs takes its mount down as soon as its connection breaks.
                let mounts = trash::read_mount_table();
                let failed = batchrename::apply(steps, m).err();
                m.set_phase(Phase::Finishing);
                let stand = failed.as_ref().map_or(&steps[..], |f| &f.left);
                // By old name, from the last step back: a file in a ring has left the name that its
                // first step gave it.
                let mut ids = HashMap::new();
                let step = |(from, to): &(PathBuf, PathBuf)| {
                    m.stir();
                    let id = ids.get(to).copied().unwrap_or_else(|| crate::undo::item_id(to));
                    ids.insert(from.clone(), id);
                    Undoable::Rename { from: from.clone(), to: to.clone(), id }
                };
                let mut stand: Vec<_> = stand.iter().rev().map(step).collect();
                stand.reverse();
                let failed = failed.map(|f| {
                    let error = crate::netshare::cut_off(&[&f.from], f.error, &mounts);
                    let error = (f.from.parent().and_then(crate::places::drive_away))
                        .unwrap_or_else(|| crate::netshare::met(&f.from, error));
                    (f.from, error)
                });
                Ok(Removed::Renamed { stand, failed })
            }
            Removal::Allow { path, picked, room } => match room {
                // A link's target that was saved while the question is up is another file.
                Some(room) if !room.is_enough() => Ok(Removed::TooMuchToUndo(picked.afresh())),
                room => rights::allow_inside(path, picked, room.is_some(), m)
                    .map(|done| Removed::Allowed(Box::new(done))),
            },
            Removal::Attrs(inside) => Ok(Removed::Attrs(Box::new(inside.write(m)))),
            Removal::Undo(step) => {
                let mut out = crate::undo::Reversed::default();
                crate::ops::collect_left();
                let done = step.reverse(bins, &mut out);
                let half = crate::ops::settle_left(&m.cancel);
                let texts = (half.iter()).map(|path| {
                    crate::ops::unfinished_text(path, crate::ops::on_ntfs(path)).into()
                });
                out.unmerged.extend(texts);
                if done.is_err() && !half.is_empty() {
                    log::warn!("reprisefs: unfinished copies that could not be removed: {half:?}");
                }
                done.map(|()| Removed::Undone(out))
            }
        }
    }
}

/// A restore's system error `e` worded as its folder `folder` refusing new entries, when that
/// folder is there and does refuse them. Only for a restore that adds an entry to `folder`: a
/// merge into a folder already there adds none, so its failure keeps its own text, as does one on
/// the bin's side while `folder` accepts entries.
pub(crate) fn refused_by(folder: &std::path::Path, e: io::Error) -> io::Error {
    if e.raw_os_error().is_none() || !folder.is_dir() || crate::ops::can_write(folder) {
        return e;
    }
    let folder = crate::netshare::shown_path(folder);
    let why = match e.kind() {
        io::ErrorKind::PermissionDenied => tr!("restore-folder-denied", folder = folder),
        io::ErrorKind::ReadOnlyFilesystem => tr!("restore-folder-read-only", folder = folder),
        _ => return e,
    };
    io::Error::new(e.kind(), why)
}

/// The error a removal fails with once it made no headway for [`ACTION_DEADLINE`]: the call it is
/// stuck in may still go through.
fn not_responding() -> io::Error {
    io::Error::new(io::ErrorKind::TimedOut, crate::deadline::not_responding(true, true))
}

impl RemoveJob {
    /// Start `items` on a thread of their own; `bins` is where [`Removal::Trash`] goes. `wake`
    /// runs after each report. The first failure stops the rest, except that an Empty goes on to
    /// the next bin.
    pub fn start(
        items: Vec<Removal>,
        bins: Option<Bins>,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> RemoveJob {
        Self::start_metered(
            items,
            (bins, None),
            Arc::new(Meter::default()),
            ACTION_DEADLINE,
            Clock::Real,
            wake,
        )
    }

    /// [`Self::start`], holding a failed item for the host's [`Decision`] ([`Meter::decide`])
    /// instead of stopping. The bins keep what the items need until the host recorded their steps
    /// in `history` and hands [`Self::filled`] to [`SharedUndo::make_room`].
    pub fn start_asking(
        items: Vec<Removal>,
        bins: Option<Bins>,
        history: SharedUndo,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> RemoveJob {
        let meter = Arc::new(Meter::default());
        meter.ask_on_failure();
        let bins = (bins, Some(history));
        Self::start_metered(items, bins, meter, ACTION_DEADLINE, Clock::Real, wake)
    }

    /// [`Self::start`], counting on `meter` and failing after `deadline` of `clock` without
    /// headway, so a test can pause it before the thread runs or hold the time.
    fn start_metered(
        items: Vec<Removal>,
        (bins, history): (Option<Bins>, Option<SharedUndo>),
        meter: Arc<Meter>,
        deadline: Duration,
        clock: Clock,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> RemoveJob {
        let (tx, events) = mpsc::channel();
        let wake = Arc::new(wake);
        let ended = Arc::new(AtomicBool::new(false));
        let (watch_tx, watch_wake) = (tx.clone(), wake.clone());
        progress::watch(&meter, &ended, deadline, clock, "removal", move |m| {
            let error = not_responding();
            let _ = watch_tx.send(RemoveEvent::Failed { index: m.at(), error });
            let _ = watch_tx.send(RemoveEvent::Finished);
            (*watch_wake)();
        });
        let m = meter.clone();
        let filled: Arc<Mutex<Option<Filled>>> = Arc::default();
        let fills = filled.clone();
        let settled = Arc::new(AtomicBool::new(false));
        let settle = crate::jobs::Settle { settled: settled.clone(), wake: wake.clone() };
        #[cfg(test)]
        let gvfs = crate::netshare::silent::ROOT.with_borrow(Clone::clone);
        #[cfg(test)]
        let (pulled, fs) =
            (crate::places::PULLED.with_borrow(Clone::clone), crate::ops::FS_TYPE.get());
        #[cfg(test)]
        let flush_fault = progress::FLUSH_FAULT.get();
        reprisebus::thread::start("reprisefs-remove", move || {
            #[cfg(test)]
            crate::netshare::silent::ROOT.set(gvfs);
            #[cfg(test)]
            crate::places::PULLED.set(pulled);
            #[cfg(test)]
            crate::ops::FS_TYPE.set(fs);
            #[cfg(test)]
            progress::FLUSH_FAULT.set(flush_fault);
            let _settle = settle;
            let mut holds = (history.filter(|_| items.iter().any(Removal::needs_bins)))
                .map(|undos| undos.hold_bins());
            let finish = |holds: Option<Filled>| {
                *lock(&fills) = holds;
                if !ended.swap(true, Ordering::AcqRel) {
                    let _ = tx.send(RemoveEvent::Finished);
                    (*wake)();
                }
            };
            let Some(sizes) = items
                .iter()
                .enumerate()
                .map(|(index, it)| {
                    m.set_at(index);
                    let t = it.totals(&m);
                    m.add_totals(t.unwrap_or_default());
                    t
                })
                .collect::<Option<Vec<Totals>>>()
            else {
                finish(holds);
                return;
            };
            let places: Vec<_> = (items.iter())
                .map(|it| {
                    m.stir();
                    if m.cancelled() {
                        return None;
                    }
                    let (path, folder) = it.place()?;
                    [Some(&*folder), path.parent()]
                        .into_iter()
                        .flatten()
                        .for_each(crate::ops::uses);
                    let drive = progress::drive_of(&folder);
                    Some((path, folder, drive))
                })
                .collect();
            m.set_phase(Phase::Copying);
            let mut done = Totals::default();
            let mut index = 0;
            let mut out = false;
            while let Some(it) = items.get(index) {
                // A Cancel, or a pause, waits for the steps that belong together.
                let amid = matches!(it, Removal::Undo(step) if step.amid);
                if matches!(it, Removal::Undo(_)) {
                    m.put_off_cancel(amid);
                }
                let stops = match amid {
                    true => m.cancel.load(Ordering::Acquire),
                    false => m.hold().is_err(),
                };
                if stops {
                    break;
                }
                m.set_at(index);
                m.set_current(it.name());
                let place = places[index].as_ref().map(|(path, folder, _)| (&**path, &**folder));
                let unplugged = || it.unplugged(place?);
                let r = match unplugged() {
                    Some(e) => Err(e),
                    None => progress::metered(&m, || it.run(bins.as_ref(), holds.as_mut(), &m)),
                };
                // FAT and exFAT report success on a drive that is out.
                let away = unplugged();
                let r = r.and_then(|removed| match away {
                    Some(_) => Err(io::ErrorKind::NotConnected.into()),
                    None => Ok(removed),
                });
                let stop = r.is_err() && !matches!(it, Removal::Empty(_));
                out |= away.is_some();
                let cause = match (&r, &places[index]) {
                    _ if away.is_some() => Cause::Gone,
                    (Err(e), Some((path, folder, drive))) => Cause::at(e, path, folder, *drive),
                    (Err(e), None) => Cause::of(e),
                    (Ok(_), _) => Cause::Item,
                };
                let ev = match r {
                    Ok(removed) => RemoveEvent::Done { index, removed },
                    // A zip's rewrite past its own deadline cancels the meter too.
                    Err(e) if m.cancelled() && e.kind() != io::ErrorKind::TimedOut => break,
                    Err(e) => {
                        let error = match &places[index] {
                            Some((path, folder, _)) => away
                                .or_else(|| crate::places::drive_away(folder))
                                .unwrap_or_else(|| crate::netshare::met_among(&[folder, path], e)),
                            None => e,
                        };
                        RemoveEvent::Failed { index, error }
                    }
                };
                if stop {
                    m.ask(cause);
                }
                if tx.send(ev).is_err() {
                    ended.store(true, Ordering::Release);
                    break;
                }
                (*wake)();
                if stop {
                    match m.decision() {
                        Decision::Retry => continue,
                        Decision::Skip => {}
                        Decision::Pending | Decision::Abort => break,
                    }
                }
                done = done + sizes[index];
                m.settle(done);
                index += 1;
            }
            // What a bin lets go for its limit is a removal too.
            progress::metered(&m, crate::ops::end_builds);
            finish(holds.filter(|_| !out));
        });
        RemoveJob { events, meter, finished: false, settled, filled }
    }

    /// What a Delete or a Restore sent to the bins and its hold on them, once it finished, or
    /// [`Self::settled`] after the watch gave up on it. None for a job without a history.
    pub fn filled(&self) -> Option<Filled> {
        lock(&self.filled).take()
    }

    /// The removal's thread has returned, as [`crate::jobs::PutJob::settled`] has it: what the call
    /// it was stuck in did waits in [`Self::poll`].
    pub fn settled(&self) -> bool {
        self.settled.load(Ordering::Acquire)
    }

    /// For tests in other crates: a settled job whose polls read `events`.
    #[doc(hidden)]
    pub fn replaying(events: Vec<RemoveEvent>) -> RemoveJob {
        let (tx, rx) = mpsc::channel();
        events.into_iter().for_each(|ev| drop(tx.send(ev)));
        let settled = Arc::new(AtomicBool::new(true));
        let (meter, filled) = Default::default();
        RemoveJob { events: rx, meter, finished: false, settled, filled }
    }

    pub fn meter(&self) -> &Arc<Meter> {
        &self.meter
    }

    /// Once the job finished, what the call that the watch gave up on did in the end.
    pub fn poll(&mut self) -> Vec<RemoveEvent> {
        if self.finished {
            return self.events.try_iter().collect();
        }
        let mut out = Vec::new();
        while !self.finished {
            match self.events.try_recv() {
                Ok(RemoveEvent::Finished) | Err(TryRecvError::Disconnected) => {
                    self.finished = true;
                    out.push(RemoveEvent::Finished);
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
}

/// A removal let go before it finished is cancelled, so a paused one does not sleep for good.
impl Drop for RemoveJob {
    fn drop(&mut self) {
        if !self.finished {
            self.meter.cancel();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testfs::{dead, waker};
    use crate::undo::{SharedUndo, UndoStack, tests::turned_past_a_link};
    use reprisebus::testbus::{CEILING, until};
    use reprisebus::testsession::TestDir as _;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;
    use std::sync::mpsc::channel;

    fn run(mut job: RemoveJob, woke: Receiver<()>) -> Vec<RemoveEvent> {
        run_held(&mut job, &woke, &Clock::Real, |_, _| false)
    }

    fn erase(path: &Path) -> Removal {
        Removal::Erase { path: path.into(), asked: crate::ops::Marked::at(path) }
    }

    #[test]
    fn a_delete_on_a_share_whose_server_is_gone_names_the_server() {
        let t = tempfile::tempdir().unwrap();
        let gvfs = &crate::netshare::silent::ROOT;
        gvfs.set(Some(t.path().to_path_buf()));
        let (wake, woke) = waker();
        let file = t.path().join("sftp:host=nas/music/a.txt");
        let job = RemoveJob::start(vec![erase(&file)], None, wake);
        gvfs.set(None);
        let got = run(job, woke);
        let [RemoveEvent::Failed { error, .. }, RemoveEvent::Finished] = &got[..] else {
            panic!("{got:?}");
        };
        let why = reprisekit::ioerr::why(error);
        assert!(why.starts_with("The connection to nas was lost."), "{why}");
    }

    #[test]
    fn a_job_on_a_drive_that_was_pulled_out_names_the_drive() {
        let t = tempfile::tempdir().unwrap();
        let stick = t.folder("STICK");
        let [a, b] = ["a.txt", "b.txt"].map(|n| stick.join(n));
        for item in [erase(&a), Removal::Rename([(a, b)].into())] {
            crate::places::PULLED.set(Some(stick.clone()));
            let job = RemoveJob::start(vec![item], None, || {});
            crate::places::PULLED.set(None);
            let got = run(job, channel().1);
            let error = match &got[0] {
                RemoveEvent::Failed { error, .. } => error,
                RemoveEvent::Done {
                    removed: Removed::Renamed { failed: Some((_, error)), .. },
                    ..
                } => error,
                _ => panic!("{got:?}"),
            };
            assert_eq!(error.to_string(), "the drive STICK is not connected");
        }
    }

    #[test]
    fn a_delete_does_not_go_on_once_its_drive_without_a_journal_was_unplugged() {
        if !reprisebus::testsession::alone_with_mounts() {
            return;
        }
        let stick = crate::testfs::stick();
        let fat = Some(libc::MSDOS_SUPER_MAGIC as u64);
        // One that is out says so before its mount goes.
        for (fs, out, told) in [(fat, false, 3), (fat, true, 4), (None, false, 0)] {
            let goes_on = fs.is_none();
            crate::testfs::sh("rm -rf /run/stick/*");
            let t = tempfile::tempdir().unwrap();
            let [a, b, c] = ["a", "b", "c"].map(|n| stick.file(n, n));
            let items = vec![
                Removal::Erase { path: a, asked: None },
                erase(&b),
                Removal::Trash { path: c, known: None },
            ];
            let bins = Bins::new(t.path().join("Trash"), Vec::new());
            let (wake, woke) = waker();
            crate::ops::FS_TYPE.set(fs);
            crate::places::PULLED.set(out.then(|| stick.clone()));
            let mut job = RemoveJob::start_asking(items, Some(bins), SharedUndo::default(), wake);
            crate::places::PULLED.set(None);
            crate::ops::FS_TYPE.set(None);
            let mut said = Vec::new();
            while !job.is_finished() {
                woke.recv_timeout(CEILING).expect("a wake");
                for ev in job.poll() {
                    let RemoveEvent::Failed { error, .. } = ev else { continue };
                    if said.is_empty() {
                        crate::testfs::replug();
                        job.meter().decide(Decision::Retry);
                    } else {
                        job.meter().decide(Decision::Skip);
                    }
                    said.push(error.to_string());
                }
            }
            let unplugged = said.iter().filter(|e| e.starts_with("the drive STICK was unplugged"));
            assert_eq!(unplugged.count(), told, "{said:?}");
            assert_eq!(b.exists(), !goes_on, "{said:?}");
            assert_eq!(job.filled().is_some(), goes_on);
        }
    }

    #[test]
    fn a_delete_that_succeeds_on_a_drive_that_went_out_meanwhile_is_told() {
        if !reprisebus::testsession::alone_with_mounts() {
            return;
        }
        let stick = crate::testfs::stick();
        let (first, folder) = (stick.file("first", "1"), stick.folder("folder"));
        folder.file("inside", "2");
        let (tx, woke) = channel();
        let out = stick.clone();
        // The job's thread wakes the host.
        let wake = move || {
            let out = out.clone();
            crate::ops::LISTED.set(Some(Box::new(move |_| {
                crate::places::PULLED.set(Some(out.clone()));
            })));
            let _ = tx.send(());
        };
        crate::ops::FS_TYPE.set(Some(libc::MSDOS_SUPER_MAGIC as u64));
        let events = run(RemoveJob::start(vec![erase(&first), erase(&folder)], None, wake), woke);
        crate::ops::FS_TYPE.set(None);
        assert!(!folder.exists(), "the drive took the removal");
        assert!(matches!(&events[0], RemoveEvent::Done { index: 0, .. }));
        let RemoveEvent::Failed { index: 1, error } = &events[1] else { panic!("no failure") };
        assert!(error.to_string().starts_with("the drive STICK was unplugged"), "{error}");
    }

    #[test]
    fn a_rename_that_sshfs_cut_off_as_it_took_its_mount_down_says_so() {
        let t = tempfile::tempdir().unwrap();
        let _bin = trash::TempBin::at(t.path());
        let nas = t.folder("nas");
        let line = format!("ann@nas:/ {} fuse.sshfs rw 0 0\n", nas.display());
        trash::set_mount_table(Some(t.file("mounts", line)));
        crate::ops::IN_FLUSH.set(Some(Box::new(|| {
            trash::set_mount_table(Some("/dev/null".into()));
        })));
        let rename = Removal::Rename([(nas.file("a.txt", "a"), nas.join("b.txt"))].into());
        // The step fails with EIO.
        let done = crate::testfs::unflushable(0x4d44, || rename.run(None, None, &Meter::default()));
        let Ok(Removed::Renamed { failed: Some((_, error)), .. }) = done else {
            panic!("{done:?}");
        };
        assert_eq!(reprisekit::ioerr::why(&error), "The location is not responding");
    }

    /// Runs `job` to its end, moving `clock` an hour on at each turn once `stuck` holds, so only
    /// the step the test holds stands still past the watch's deadline.
    fn run_held(
        job: &mut RemoveJob,
        woke: &Receiver<()>,
        clock: &Clock,
        stuck: impl Fn(&Meter, &[RemoveEvent]) -> bool,
    ) -> Vec<RemoveEvent> {
        let until = std::time::Instant::now() + Duration::from_secs(30);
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

    fn tree(root: &Path, files: usize) {
        std::fs::create_dir_all(root.join("sub/deeper")).unwrap();
        for i in 0..files {
            let dir = match i % 3 {
                0 => root.to_path_buf(),
                1 => root.join("sub"),
                _ => root.join("sub/deeper"),
            };
            dir.file(format!("f{i}"), "x");
        }
    }

    #[test]
    fn an_erase_counts_every_file_and_reports_each_item() {
        let t = tempfile::tempdir().unwrap();
        let (a, b) = (t.path().join("a"), t.path().join("b.txt"));
        tree(&a, 30);
        std::fs::write(&b, "b").unwrap();
        let (wake, woke) = waker();
        let job = RemoveJob::start(vec![erase(&a), erase(&b)], None, wake);
        let meter = job.meter().clone();
        let got = run(job, woke);
        assert!(
            matches!(
                got.as_slice(),
                [
                    RemoveEvent::Done { index: 0, removed: Removed::Erased },
                    RemoveEvent::Done { index: 1, removed: Removed::Erased },
                    RemoveEvent::Finished,
                ]
            ),
            "{got:?}"
        );
        let s = meter.snapshot();
        assert_eq!((s.items, s.total_items), (31, 31));
        assert!(!a.exists() && !b.exists());
    }

    #[test]
    fn a_cancel_stops_between_files_and_keeps_the_rest() {
        let t = tempfile::tempdir().unwrap();
        let a = t.path().join("a");
        tree(&a, 200);
        let meter = Arc::new(Meter::default());
        meter.set_paused(true);
        let job = RemoveJob::start_metered(
            vec![erase(&a)],
            (None, None),
            meter.clone(),
            ACTION_DEADLINE,
            Clock::Real,
            || {},
        );
        until("the walk ends", || meter.snapshot().phase == Phase::Copying);
        meter.cancel();
        meter.set_paused(false);
        let (wtx, woke) = channel::<()>();
        drop(wtx);
        let mut job = job;
        while !job.is_finished() {
            let _ = woke.recv_timeout(Duration::from_millis(5));
            let evs = job.poll();
            assert!(
                evs.iter().all(|e| matches!(e, RemoveEvent::Finished)),
                "a cancelled item reports nothing: {evs:?}"
            );
        }
        let left = progress::walk(&a, false, &Meter::default()).unwrap();
        assert_eq!(left.items, 200, "nothing went past the pause");
    }

    #[test]
    fn a_file_saved_over_the_name_while_the_erase_waited_stays() {
        use crate::flock::tests::{Share, on_share};
        // A viewer here has the old file of an SMB share open. Without numbers of the server the
        // name keeps the number and the birth of the old file, and only its size and time are new.
        let alike = |file: &Path, other: &Path| {
            std::fs::write(other, std::fs::read(file).unwrap()).unwrap();
            let time = std::fs::metadata(file).unwrap().modified().unwrap();
            std::fs::File::open(other).unwrap().set_modified(time).unwrap();
        };
        for (share, saved) in [
            (None, Some("newer")),
            (Some(Share::Numbered), Some("newer")),
            (Some(Share::Unnumbered), Some("newer")),
            (Some(Share::Numbered), None),
            (Some(Share::Unnumbered), None),
        ] {
            let t = tempfile::tempdir().unwrap();
            let a = t.file("a.txt", "a");
            let _viewer = share.map(|share| {
                on_share(t.path(), share);
                std::fs::File::open(&a).unwrap()
            });
            let (wake, woke) = waker();
            let meter = Arc::new(Meter::default());
            meter.set_paused(true);
            let (items, clock) = (vec![erase(&a)], Clock::Real);
            let job = RemoveJob::start_metered(
                items,
                (None, None),
                meter.clone(),
                ACTION_DEADLINE,
                clock,
                wake,
            );
            until("the job waits", || meter.snapshot().phase == Phase::Copying);
            if let Some(text) = saved {
                let new = t.file("a.new", text);
                if share == Some(Share::Unnumbered) {
                    std::fs::hard_link(&a, t.path().join("backup")).unwrap();
                    alike(&new, &a);
                }
                std::fs::rename(new, &a).unwrap();
            } else if share == Some(Share::Unnumbered) {
                // The same file by its name in another case, with another number and birth.
                alike(&a, &t.path().join("a.txT"));
            }
            meter.set_paused(false);
            let got = run(job, woke);
            assert_eq!(std::fs::read_to_string(&a).ok().as_deref(), saved, "{share:?}: {got:?}");
            if saved.is_some() {
                let [RemoveEvent::Failed { error, .. }, RemoveEvent::Finished] = &got[..] else {
                    panic!("{share:?}: {got:?}")
                };
                assert!(error.to_string().starts_with("it was changed or replaced"), "{error}");
            }
        }
    }

    #[test]
    fn a_removal_that_stops_answering_fails_as_not_responding_and_finishes() {
        let t = tempfile::tempdir().unwrap();
        let a = t.file("a.txt", "a");
        let b = t.file("b.txt", "b");
        let root = t.path().join("Trash");
        std::fs::create_dir_all(root.join("files")).unwrap();
        // Trashing b.txt waits on this lock as a call on a drive that stopped answering waits.
        let stall = crate::bincap::stall_totals();
        let clock = Clock::held();
        let (wake, woke) = waker();
        let mut job = RemoveJob::start_metered(
            vec![erase(&a), Removal::Trash { path: b.clone(), known: None }],
            (
                Some(Bins::new(root.clone(), Vec::new())),
                Some(SharedUndo::at(t.path().join("undo"))),
            ),
            Arc::new(Meter::default()),
            Duration::from_millis(300),
            clock.clone(),
            wake,
        );
        let meter = job.meter().clone();
        let got = run_held(&mut job, &woke, &clock, |m, got| {
            m.at() == 1 && matches!(got, [RemoveEvent::Done { index: 0, .. }])
        });
        assert!(
            matches!(
                got.as_slice(),
                [
                    RemoveEvent::Done { index: 0, removed: Removed::Erased },
                    RemoveEvent::Failed { index: 1, error },
                    RemoveEvent::Finished,
                ] if error.kind() == io::ErrorKind::TimedOut
            ),
            "a.txt goes, the stuck entry fails as not responding, then Finished: {got:?}"
        );
        assert!(meter.cancelled(), "the stuck call stops the job once it returns");
        assert!(b.exists(), "nothing goes past the stuck call");
        assert!(!job.settled() && job.filled().is_none());
        drop(stall);
        while !job.settled() {
            let _ = woke.recv_timeout(Duration::from_secs(60));
        }
        let late = job.poll();
        assert!(
            matches!(&late[..], [RemoveEvent::Done { index: 1, removed: Removed::Trashed { .. } }]),
            "{late:?}"
        );
        assert!(!b.exists() && job.filled().is_some(), "the bin may make room for it");
    }

    #[test]
    fn a_rename_of_several_puts_the_names_back_after_a_cancel_or_a_give_up() {
        for (given_up, at) in [(false, 1), (true, 1), (false, 2)] {
            let t = tempfile::tempdir().unwrap();
            let steps = [("a", "x"), ("b", "y"), ("c", "z")]
                .map(|(from, to)| (t.path().join(from), t.path().join(to)));
            steps.iter().for_each(|(from, _)| std::fs::write(from, "").unwrap());
            let stuck = &steps[at].1;
            dead::hold("rename", stuck);
            let (clock, (wtx, woke)) = (Clock::held(), channel());
            let mut job = RemoveJob::start_metered(
                vec![Removal::Rename(steps.clone().into())],
                (None, None),
                Arc::default(),
                Duration::from_millis(300),
                clock.clone(),
                move || {
                    let _ = wtx.send(());
                },
            );
            dead::reached_soon("rename", stuck);
            let s = job.meter().snapshot();
            let held = ["a", "b", "c"][at];
            assert_eq!((s.items, s.total_items, s.current.as_str()), (at as u64, 3, held));
            if given_up {
                let got = run_held(&mut job, &woke, &clock, |_, _| true);
                let [RemoveEvent::Failed { error, .. }, RemoveEvent::Finished] = &got[..] else {
                    panic!("{got:?}");
                };
                assert_eq!(error.kind(), io::ErrorKind::TimedOut);
            }
            job.meter().cancel();
            dead::let_go("rename", stuck);
            while !job.settled() {
                let _ = woke.recv_timeout(Duration::from_secs(60));
            }
            let got = job.poll();
            let Some(RemoveEvent::Done { removed: Removed::Renamed { stand, failed }, .. }) =
                got.first()
            else {
                panic!("{got:?}");
            };
            assert!(stand.is_empty() && failed.is_some(), "{got:?}");
            assert!(steps.iter().all(|(from, to)| from.exists() && !to.exists()));
        }
    }

    #[test]
    fn undo_of_a_rename_through_a_name_in_between_leaves_a_file_saved_there_since() {
        let t = tempfile::tempdir().unwrap();
        let at = |n: &str| t.path().join(n);
        std::fs::write(at("a.jpg"), "mine").unwrap();
        let steps = [("a.jpg", "a (2).jpg"), ("a (2).jpg", "A.jpg")];
        let rename = Removal::Rename(steps.map(|(from, to)| (at(from), at(to))).into());
        let done = rename.run(None, None, &Meter::default());
        let Ok(Removed::Renamed { stand, failed: None }) = done else {
            panic!("{done:?}");
        };
        let items = |r: &Removal| r.totals(&Meter::default()).unwrap().items;
        let mut undos = crate::undo::UndoStack::default();
        undos.push_all(stand.clone());
        let back = undos.take().unwrap().run(false).into_iter().map(Box::new);
        assert_eq!((items(&rename), back.map(|s| items(&Removal::Undo(s))).sum()), (1, 1));
        std::fs::write(at("a (2).jpg"), "theirs").unwrap();
        undos.push_all(stand);
        undos.undo_in(None, false).unwrap().unwrap();
        let read = |n: &str| std::fs::read_to_string(at(n)).ok();
        assert_eq!(read("a (2).jpg").as_deref(), Some("theirs"));
        assert_eq!((read("a.jpg"), read("A.jpg").as_deref()), (None, Some("mine")));
        std::fs::remove_file(at("a (2).jpg")).unwrap();
        undos.undo_in(None, false).unwrap().unwrap();
        assert_eq!((read("a.jpg").as_deref(), read("A.jpg")), (Some("mine"), None));
    }

    #[test]
    fn a_rotate_goes_on_past_a_file_it_leaves_and_a_cancel_keeps_the_rest_as_they_are() {
        use crate::orient::{self, Orient};
        let t = tempfile::tempdir().unwrap();
        let paths = ["a.jpg", "b.txt", "c.jpg", "d.jpg"].map(|n| t.path().join(n));
        // Up to the first scan, all that a turn reads.
        let jpeg = [0xff, 0xd8, 0xff, 0xda, 0, 2];
        paths.iter().for_each(|p| std::fs::write(p, jpeg).unwrap());
        std::fs::write(&paths[1], "text").unwrap();
        let meter = Arc::new(Meter::default());
        let (m, (wtx, woke)) = (meter.clone(), channel());
        let job = RemoveJob::start_metered(
            Removal::turns(&paths, true),
            (None, None),
            meter,
            ACTION_DEADLINE,
            Clock::Real,
            move || {
                // The third report is c.jpg's.
                if m.at() == 2 {
                    m.cancel();
                }
                let _ = wtx.send(());
            },
        );
        let got = run(job, woke);
        assert!(
            matches!(
                got.as_slice(),
                [
                    RemoveEvent::Done { index: 0, removed: Removed::Turned(Some(_)) },
                    RemoveEvent::Done {
                        index: 1,
                        removed: Removed::NotTurned(crate::turn::NotTurned::Type)
                    },
                    RemoveEvent::Done { index: 2, removed: Removed::Turned(Some(_)) },
                    RemoveEvent::Finished,
                ]
            ),
            "{got:?}"
        );
        let faces_cw = |p: &Path| {
            let bytes = std::fs::read(p).unwrap();
            orient::jpeg_exif(&bytes).and_then(orient::exif_facing) == Some(Orient::CW)
        };
        assert!(faces_cw(&paths[0]) && faces_cw(&paths[2]));
        assert_eq!(std::fs::read(&paths[3]).unwrap(), jpeg);
        assert_eq!(std::fs::read_dir(t.path()).unwrap().count(), 4);
    }

    #[test]
    fn the_fingerprint_walk_before_an_undo_steps_at_each_entry() {
        // A step count that stands still reads as a stall.
        let t = tempfile::tempdir().unwrap();
        let copy = t.path().join("copy");
        tree(&copy, 500);
        let landed = crate::undo::landed(&copy);
        assert!(landed.is_some());
        let root = t.path().join("Trash");
        std::fs::create_dir_all(root.join("files")).unwrap();
        crate::testfs::slow::set(&copy, Duration::ZERO);
        let (wake, woke) = waker();
        let job =
            RemoveJob::start(
                vec![Removal::Undo(Box::new(crate::undo::Step::alone(
                    crate::undo::Undoable::Landed(copy.clone(), landed, crate::undo::Label::Copy),
                )))],
                Some(Bins::new(root, Vec::new())),
                wake,
            );
        let got = run(job, woke);
        let stirs = crate::testfs::slow::clear(&copy);
        assert!(
            matches!(
                got.as_slice(),
                [
                    RemoveEvent::Done { index: 0, removed: Removed::Undone(_) },
                    RemoveEvent::Finished,
                ]
            ),
            "the Undo takes the copy away: {got:?}"
        );
        assert_eq!(stirs.len(), 503, "the walk reads the 500 files and 3 folders");
        assert!(
            crate::testfs::slow::each_stirred(&stirs),
            "each entry the walk reads moves the job's step count: {stirs:?}"
        );
        assert!(!copy.exists());
    }

    #[test]
    fn an_undo_cancelled_during_the_fingerprint_walk_leaves_the_copy() {
        let t = tempfile::tempdir().unwrap();
        let copy = t.path().join("copy");
        tree(&copy, 500);
        let landed = crate::undo::landed(&copy);
        let root = t.path().join("Trash");
        std::fs::create_dir_all(root.join("files")).unwrap();
        crate::testfs::slow::set(&copy, Duration::from_millis(1));
        let m = Arc::new(Meter::default());
        let (wake, woke) = waker();
        let job =
            RemoveJob::start_metered(
                vec![Removal::Undo(Box::new(crate::undo::Step::alone(
                    crate::undo::Undoable::Landed(copy.clone(), landed, crate::undo::Label::Copy),
                )))],
                (Some(Bins::new(root, Vec::new())), None),
                m.clone(),
                Duration::from_secs(30),
                Clock::Real,
                wake,
            );
        until("the walk starts", || m.phase() == Phase::Copying);
        std::thread::sleep(Duration::from_millis(50));
        m.cancel();
        let got = run(job, woke);
        crate::testfs::slow::clear(&copy);
        assert!(
            matches!(got.as_slice(), [RemoveEvent::Finished]),
            "a cancelled Undo undoes nothing: {got:?}"
        );
        assert!(copy.exists());
    }

    #[test]
    fn a_cancelled_undo_leaves_no_name_empty() {
        // A Cancel as the new file has left its name waits for the old one to take it.
        let t = tempfile::tempdir().unwrap();
        let p = |n: &str| t.path().join(n);
        let bins = Bins::new(p("Trash"), Vec::new());
        std::fs::create_dir(p("src")).unwrap();
        std::fs::create_dir(p("dest")).unwrap();
        let mut batch = Vec::new();
        for n in ["a", "b"] {
            let at = p("dest").join(n);
            std::fs::write(&at, "old").unwrap();
            let old = bins.trash_only(&at, None).unwrap();
            std::fs::write(&at, "new").unwrap();
            batch.push(Undoable::displaced(old, at.clone()));
            batch.push(Undoable::Move {
                from: p("src").join(n),
                id: crate::undo::item_id(&at),
                to: at,
                listed: false,
                left: None,
                link: None,
            });
        }
        let mut u = crate::undo::UndoStack::default();
        u.push_all(batch);
        let steps = u.take().unwrap().run(false).into_iter();
        let m = Arc::new(Meter::default());
        let (wtx, woke) = channel();
        let cancels = m.clone();
        let job = RemoveJob::start_metered(
            steps.map(|step| Removal::Undo(Box::new(step))).collect(),
            (Some(bins), None),
            m,
            Duration::from_secs(30),
            Clock::Real,
            move || {
                cancels.cancel();
                let _ = wtx.send(());
            },
        );
        let got = run(job, woke);
        assert_eq!(got.len(), 3, "both steps of b, then the end: {got:?}");
        let read = |n: &str| std::fs::read_to_string(p(n)).unwrap_or_default();
        assert_eq!((read("src/b"), read("dest/b")), ("new".into(), "old".into()));
        assert_eq!((read("src/a"), read("dest/a")), ("".into(), "new".into()));
    }

    #[test]
    fn an_undo_batch_reverses_last_first_and_leaves_what_a_failure_stopped() {
        // What is left goes back on the stack in the batch's order.
        use crate::undo::Undoable;
        let t = tempfile::tempdir().unwrap();
        let (from, to) = (t.path().join("from"), t.path().join("to"));
        std::fs::create_dir_all(&from).unwrap();
        std::fs::create_dir_all(&to).unwrap();
        let moved = |n: &str| Undoable::Move {
            from: from.join(n),
            to: to.join(n),
            listed: false,
            id: None,
            left: None,
            link: None,
        };
        for n in ["a.txt", "b.txt", "c.txt"] {
            std::fs::write(to.join(n), n).unwrap();
        }
        from.file("b.txt", "in the way");
        let mut u = UndoStack::default();
        u.push_all(vec![moved("a.txt"), moved("b.txt"), moved("c.txt")]);
        let undo = u.take().expect("the batch");
        let items = (undo.steps().iter().cloned())
            .map(|step| Removal::Undo(Box::new(crate::undo::Step::alone(step))))
            .collect();
        let (wake, woke) = waker();
        let job = RemoveJob::start(items, None, wake);
        let got = run(job, woke);
        let error = match got.as_slice() {
            [
                RemoveEvent::Done { index: 0, .. },
                RemoveEvent::Failed { index: 1, error },
                RemoveEvent::Finished,
            ] => error,
            _ => panic!("c.txt goes back, b.txt fails, a.txt waits: {got:?}"),
        };
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert!(from.join("c.txt").exists() && !to.join("c.txt").exists());

        u.push(undo.left(1, Some(error), Vec::new()).expect("the rest stays"));
        let left = u.take().expect("the rest");
        assert_eq!(left.dirs(), [from.clone(), to.clone()]);
        let names: Vec<_> = (left.steps().iter())
            .map(|s| match s {
                Undoable::Move { to, .. } => to.file_name().unwrap().to_owned(),
                _ => panic!("a move"),
            })
            .collect();
        assert_eq!(names, ["b.txt", "a.txt"], "the next undo starts at b.txt");
    }

    #[test]
    fn empty_and_restore_report_per_item() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("Trash");
        let home = t.folder("home");
        let keep = home.file("keep.txt", "k");
        let gone = home.join("gone");
        tree(&gone, 9);
        let kept = trash::trash_in(&root, &keep).unwrap();
        trash::trash_in(&root, &gone).unwrap();
        let (wake, woke) = waker();
        let job = RemoveJob::start(
            vec![
                Removal::Restore {
                    files: kept.files.clone(),
                    record: Some(kept.clone()),
                    over: None,
                    into: None,
                    agreed: None,
                },
                Removal::Empty(Bins::new(root.clone(), Vec::new()).counted().bins()[0].clone()),
            ],
            None,
            wake,
        );
        let got = run(job, woke);
        assert!(
            matches!(
                got.as_slice(),
                [
                    RemoveEvent::Done { index: 0, removed: Removed::Restored { back, undo: Some(_), .. } },
                    RemoveEvent::Done { index: 1, removed: Removed::Emptied(Emptied { went, failed: None }) },
                    RemoveEvent::Finished,
                ] if back.to == keep && went.len() == 2
            ),
            "{got:?}"
        );
        assert!(keep.exists());
        assert_eq!(std::fs::read_dir(root.join("files")).unwrap().count(), 0);
    }

    #[test]
    fn a_stopped_restore_over_a_file_puts_that_back_or_names_where_it_is() {
        // Another program removes what landed, and saves its own file there before the old one is.
        for how in ["removed", "taken", "stuck"] {
            let t = tempfile::tempdir().unwrap();
            let x = t.file("x.txt", "old");
            let bins = Bins::new(t.path().join("Trash"), Vec::new());
            let put = bins.trash(&x, None).unwrap();
            std::fs::write(&x, "new").unwrap();
            let files = put.files.clone();
            let restore = Removal::Restore {
                files: files.clone(),
                record: Some(put),
                over: Some(Box::new(Replacing {
                    seen: crate::replace::Seen::of(&x).unwrap(),
                    gone: [PathBuf::new()].into(),
                    ..Default::default()
                })),
                into: None,
                agreed: None,
            };
            let m = Arc::new(Meter::default());
            let steps = [("rename", true), ("take back", how == "taken")];
            for (step, _) in steps.iter().filter(|(_, held)| *held) {
                dead::hold(step, &x);
            }
            let run = {
                let m = m.clone();
                std::thread::spawn(move || {
                    crate::ops::NO_EXCHANGE.with(|f| f.set(true));
                    crate::ops::FAIL_PUT_BACK.set(how == "stuck");
                    restore.run(Some(&bins), None, &m)
                })
            };
            dead::reached_soon("rename", &x);
            if how != "stuck" {
                std::fs::remove_file(&x).unwrap();
            }
            m.cancel.store(true, Ordering::Relaxed);
            dead::let_go("rename", &x);
            if how == "taken" {
                dead::reached_soon("take back", &x);
                std::fs::write(&x, "theirs").unwrap();
                dead::let_go("take back", &x);
            }
            let done = run.join().unwrap();
            let read = |p: &Path| std::fs::read_to_string(p).unwrap_or_default();
            let beside = t.path().join("x (2).txt");
            let now = (read(&files), read(&x), read(&beside));
            let now = (now.0.as_str(), now.1.as_str(), now.2.as_str());
            match how {
                "removed" => assert_eq!(now, ("old", "new", "")),
                "taken" => assert_eq!(now, ("old", "theirs", "new")),
                _ => assert_eq!(now, ("", "old", "new")),
            }
            let kept = match done {
                Ok(Removed::Restored { back, .. }) => Some(back.kept),
                Ok(_) => panic!("{how}"),
                Err(e) => {
                    assert_eq!(e.kind(), std::io::ErrorKind::Interrupted, "{how}");
                    None
                }
            };
            assert_eq!(kept, (how == "stuck").then(|| vec![(x, "x (2).txt".into())]), "{how}");
        }
    }

    #[test]
    fn undoing_a_restore_over_a_file_brings_both_back() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("Trash");
        let x = t.file("x.txt", "old");
        let put = trash::trash_in(&root, &x).unwrap();
        std::fs::write(&x, "new").unwrap();
        let over = Replacing {
            seen: crate::replace::Seen::of(&x).unwrap(),
            files: Default::default(),
            ..Default::default()
        };
        let bins = Bins::new(root.clone(), Vec::new());
        let (wake, woke) = waker();
        let job = RemoveJob::start(
            vec![Removal::Restore {
                files: put.files.clone(),
                record: Some(put.clone()),
                over: Some(Box::new(over)),
                into: None,
                agreed: None,
            }],
            Some(bins.clone()),
            wake,
        );
        let got = run(job, woke);
        let [
            RemoveEvent::Done { removed: Removed::Restored { undo: Some(undo), .. }, .. },
            RemoveEvent::Finished,
        ] = got.as_slice()
        else {
            panic!("one restore with its undo: {got:?}");
        };
        let read = |p: &Path| std::fs::read_to_string(p).unwrap();
        assert_eq!(read(&x), "old");

        let mut u = UndoStack::default();
        u.push_all(vec![(**undo).clone()]);
        assert_eq!(u.label(), Some(crate::undo::Label::Restore));
        let (done, error, _) = u.take().expect("the restore").reverse(Some(&bins), false);
        assert!(error.is_none(), "{error:?}");
        assert_eq!(done, 2);
        assert_eq!(read(&x), "new");
        let binned: Vec<String> = std::fs::read_dir(root.join("files"))
            .unwrap()
            .flatten()
            .map(|e| read(&e.path()))
            .collect();
        assert_eq!(binned, ["old"]);
    }

    /// The error of one Restore of the bin item `put`, as `over` and `into` say.
    fn restore_error(put: &Trashed, over: Option<Replacing>, into: Option<Target>) -> io::Error {
        let (wake, woke) = waker();
        let job = RemoveJob::start(
            vec![Removal::Restore {
                files: put.files.clone(),
                record: Some(put.clone()),
                over: over.map(Box::new),
                into,
                agreed: None,
            }],
            Some(Bins::new(put.files.parent().unwrap().parent().unwrap().into(), Vec::new())),
            wake,
        );
        let mut got = run(job, woke).into_iter();
        match got.next() {
            Some(RemoveEvent::Failed { error, .. }) => error,
            other => panic!("the restore fails: {other:?}"),
        }
    }

    #[test]
    fn a_restore_blames_its_folder_only_when_the_folder_refuses_it() {
        // A failure inside a merge keeps the system's text, whatever the outer folder refuses.
        let mode = |p: &Path, m: u32| {
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap()
        };
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("Trash");
        let (home, shut) = (t.path().join("home"), t.path().join("shut"));
        std::fs::create_dir_all(home.join("d/sub")).unwrap();
        std::fs::create_dir_all(&shut).unwrap();
        home.file("d/sub/f.txt", "f");
        home.file("report", "r");
        let put = trash::trash_in(&root, &home.join("d")).unwrap();
        let report = trash::trash_in(&root, &home.join("report")).unwrap();
        std::fs::create_dir_all(shut.join("report")).unwrap();

        mode(&shut, 0o555);
        let e = restore_error(&put, None, Some(Target::of(&shut)));
        let beside = restore_error(&report, None, Some(Target::of(&shut)));
        mode(&shut, 0o755);
        let blamed = format!("you do not have permission to add files to {}", shut.display());
        assert_eq!(e.to_string(), blamed);
        assert_eq!(beside.to_string(), blamed, "a file beside a folder of its name");

        // The path of the paste's folder led elsewhere once its question was answered.
        let asked = Target::of(&shut);
        std::fs::rename(&shut, t.path().join("aside")).unwrap();
        std::os::unix::fs::symlink(&home, &shut).unwrap();
        let e = restore_error(&put, None, Some(asked));
        assert_eq!(e.to_string(), reprisekit::tr!("put-link-changed"));

        let d = home.join("d");
        std::fs::create_dir_all(d.join("sub")).unwrap();
        let inside = crate::ops::merge_clashes(&put.files, &d, true);
        let over = || Replacing {
            seen: crate::replace::Seen::of(&d).unwrap(),
            files: inside.iter().cloned().collect(),
            ..Default::default()
        };
        mode(&d.join("sub"), 0o500);
        let e = restore_error(&put, Some(over()), None);
        mode(&home, 0o555);
        let shut_home = restore_error(&put, Some(over()), None);
        mode(&home, 0o755);
        mode(&d.join("sub"), 0o755);
        for (e, home) in [(e, "writable"), (shut_home, "read-only")] {
            assert_eq!(e.kind(), io::ErrorKind::PermissionDenied);
            assert!(!e.to_string().contains("add files to"), "the {home} home is not blamed: {e}");
        }
    }

    #[test]
    fn skip_all_asks_once_more_at_a_folder_that_takes_no_files_and_covers_it_from_then_on() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("Trash");
        let shut = t.folder("shut");
        let mut items = vec![erase(&t.path().join("gone.txt"))];
        for n in ["a.txt", "b.txt"] {
            let path = t.path().join(n);
            std::fs::write(&path, n).unwrap();
            let put = trash::trash_in(&root, &path).unwrap();
            items.push(Removal::Restore {
                files: put.files.clone(),
                record: Some(put),
                over: None,
                into: Some(Target::of(&shut)),
                agreed: None,
            });
        }
        std::fs::set_permissions(&shut, PermissionsExt::from_mode(0o555)).unwrap();
        let (wake, woke) = waker();
        let mut job = RemoveJob::start_asking(items, None, SharedUndo::default(), wake);
        let until = std::time::Instant::now() + Duration::from_secs(30);
        let mut covered = Vec::new();
        while !job.is_finished() {
            assert!(std::time::Instant::now() < until, "{covered:?}");
            let _ = woke.recv_timeout(Duration::from_millis(10));
            for ev in job.poll() {
                let RemoveEvent::Failed { .. } = ev else {
                    continue;
                };
                covered.push(job.meter().skips_all());
                progress::Asked::new(job.meter().clone()).skip_all();
            }
        }
        std::fs::set_permissions(&shut, PermissionsExt::from_mode(0o755)).unwrap();
        assert_eq!(covered, [false, false, true]);
    }

    #[test]
    fn a_paste_takes_an_item_out_of_the_bin_whose_record_is_empty_or_gone() {
        for empty in [true, false] {
            let t = tempfile::tempdir().unwrap();
            let bins = Bins::new(t.path().join("Trash"), Vec::new());
            let folder = t.folder("Letters");
            let x = t.file("x.txt", "x");
            let put = bins.trash_only(&x, None).unwrap();
            match empty {
                true => std::fs::write(&put.info, "").unwrap(),
                false => std::fs::remove_file(&put.info).unwrap(),
            }
            let restore = |into| {
                let (wake, woke) = waker();
                let item = Removal::Restore {
                    files: put.files.clone(),
                    record: None,
                    over: None,
                    into,
                    agreed: None,
                };
                let job = RemoveJob::start(vec![item], Some(bins.clone()), wake);
                run(job, woke)
            };
            let refused = restore(None);
            let RemoveEvent::Failed { error, .. } = &refused[0] else {
                panic!("{refused:?}");
            };
            assert!(error.to_string().ends_with("Cut it and paste it into a folder"));
            assert!(put.files.exists());
            let pasted = restore(Some(Target::of(&folder)));
            assert!(matches!(pasted[0], RemoveEvent::Done { .. }), "{pasted:?}");
            assert_eq!(std::fs::read(folder.join("x.txt")).unwrap(), b"x");
            assert!(!put.files.exists() && !put.info.exists());
        }
    }

    #[test]
    fn a_paste_out_of_the_bin_lands_in_its_folder_and_not_where_a_link_put_there_leads() {
        // Where the new file is after, with the folder set `aside` for a link while it is open.
        for (drive, name, yes, lands, there) in [
            (false, "a.txt", false, "a.txt", "aside"),
            (false, "a.txt", true, "a.txt", "aside"),
            (false, "R", true, "R/in.txt", "aside"),
            (true, "R", true, "R/in.txt", "to"),
            (true, "R", true, "R/in.txt", ""),
        ] {
            let t = tempfile::tempdir().unwrap();
            let tops = vec![t.path().into(), t.folder("STICK")];
            let on = tops[usize::from(drive)].clone();
            let p = |n: &str| on.join(n);
            let bins = Bins::new(t.path().join("Trash"), tops);
            on.file("src/a.txt", "new");
            on.file("src/R/in.txt", "new");
            let put = bins.trash_only(&p("src").join(name), None).unwrap();
            on.folder("to");
            for dir in ["away", "to"].iter().take(1 + usize::from(yes)) {
                on.file(format!("{dir}/{lands}"), "old");
            }
            let at = p("to").join(name);
            let over = yes.then(|| {
                let inside = crate::ops::merge_clashes(&put.files, &at, true);
                let seen = crate::replace::Seen::of(&at).unwrap();
                Box::new(Replacing {
                    seen,
                    files: inside.into_iter().collect(),
                    ..Default::default()
                })
            });
            let (to, aside, away) = (p("to"), p("aside"), p("away"));
            let swapping = (there != "to").then(|| {
                dead::during("opened", &p("to"), move || {
                    std::fs::rename(&to, &aside).unwrap();
                    std::os::unix::fs::symlink(&away, &to).unwrap();
                })
            });
            let (wake, woke) = waker();
            let into = Some(Target::of(&p("to")));
            let item = Removal::Restore {
                files: put.files.clone(),
                record: Some(put),
                over,
                into,
                agreed: None,
            };
            let got = run(RemoveJob::start(vec![item], Some(bins), wake), woke);
            if let Some(on) = swapping {
                on.join().unwrap();
            }
            let case = format!("{drive} {name} {yes} {there}: {got:?}");
            let read = |n: &str| std::fs::read_to_string(p(n)).unwrap_or_default();
            for dir in ["to", "aside"].iter().filter(|dir| p(dir).is_dir()) {
                let new = read(&format!("{dir}/{lands}")) == "new";
                assert_eq!(new, *dir == there, "{dir}, {case}");
            }
            assert_eq!(read(&format!("away/{lands}")), "old", "{case}");
            assert_eq!(std::fs::read_dir(p("away")).unwrap().count(), 1, "{case}");
        }
    }

    #[test]
    fn a_restore_follows_a_link_only_to_where_it_led_at_the_delete_or_where_its_question_said() {
        // The rule reads `$HOME`.
        if !reprisebus::testsession::alone(|_| ()) {
            return;
        }
        fn own(body: &str) -> String {
            body.to_owned()
        }
        fn foreign(body: &str) -> String {
            body.lines().take(3).map(|line| format!("{line}\n")).collect()
        }
        fn strange(body: &str) -> String {
            format!("{}X-Reprise-Folder=/autostart\n", foreign(body))
        }
        fn relative(body: &str) -> String {
            format!("{}X-Reprise-Folder=../x\n", foreign(body))
        }
        type Record = fn(&str) -> String;
        // What `home` was at the delete, whose record it is, what changed since, whether a question
        // comes, whether it is answered Yes, and where the item lands.
        let rows: [(&str, Record, &str, bool, bool, &str); 30] = [
            ("folder", own, "", false, false, "home/x"),
            ("folder", own, "no x", false, false, "home/x"),
            ("folder", own, "x is a link", true, false, ""),
            ("folder", own, "x is a link", true, true, "away"),
            ("folder", own, "home is a link", true, true, "away/x"),
            ("folder", own, "x is a dangling link", false, false, ""),
            ("link", own, "", false, false, "real/x"),
            ("link", own, "no x", false, false, "real/x"),
            ("folder", own, "x is a link, then another", true, true, ""),
            ("link", own, "x is a link", true, true, "away"),
            ("link", own, "home is a link", true, true, "away/x"),
            ("link", own, "home is a folder", false, false, "home/x"),
            ("folder", foreign, "", false, false, "home/x"),
            ("folder", foreign, "x is a link", true, false, ""),
            ("folder", foreign, "x is a link", true, true, "away"),
            ("folder", foreign, "home is a link", true, true, "away/x"),
            ("folder", foreign, "x is a dangling link", false, false, ""),
            ("folder", foreign, "x is a link, then another", true, true, ""),
            ("link", foreign, "", true, false, ""),
            ("link", foreign, "no x", true, true, "real/x"),
            ("link at $HOME", foreign, "", false, false, "real/x"),
            ("link above $HOME", foreign, "no x", false, false, "real/x"),
            ("link at $HOME", foreign, "x is a link", true, false, ""),
            ("link at $HOME", own, "home is a link", true, true, "away/x"),
            ("folder", strange, "", false, false, "home/x"),
            ("folder", strange, "x is a link", true, false, ""),
            ("link", strange, "", true, true, "real/x"),
            ("folder", relative, "x is a link", true, true, "away"),
            ("folder", own, "x is a link while it is opened", false, false, ""),
            ("link", own, "no x, then a link while it is opened", false, false, ""),
        ];
        for (was, record, since, asks, yes, lands) in rows {
            for over in [false, true] {
                let case = format!("{was}, {since:?}, yes {yes}, over {over}: {lands:?}");
                let t = tempfile::tempdir().unwrap();
                let t = t.path().canonicalize().unwrap();
                let p = |n: &str| t.join(n);
                let link = |to: &str, at: &str| std::os::unix::fs::symlink(p(to), p(at)).unwrap();
                match was {
                    "folder" => drop(t.folder("home")),
                    _ => {
                        t.folder("real");
                        link("real", "home");
                    }
                }
                let home = match was {
                    "link at $HOME" => "home",
                    "link above $HOME" => "home/me",
                    _ => "me",
                };
                // SAFETY: the process runs this one test, whose jobs before this row are done.
                unsafe { std::env::set_var("HOME", p(home)) };
                let bins = Bins::new(p("Trash"), Vec::new());
                let put = bins.trash_only(&t.file("home/x/a.txt", "new"), None).unwrap();
                let body = std::fs::read_to_string(&put.info).unwrap();
                std::fs::write(&put.info, record(&body)).unwrap();
                let put = trash::trashed(&put.files).unwrap();

                t.folder("away");
                match since {
                    "" | "x is a link while it is opened" => {}
                    "no x" | "no x, then a link while it is opened" => {
                        std::fs::remove_dir(p("home/x")).unwrap()
                    }
                    "home is a link" | "home is a folder" => {
                        std::fs::rename(p("home"), p("moved")).unwrap();
                        match since {
                            "home is a link" => link("away", "home"),
                            _ => drop(t.folder("home/x")),
                        }
                    }
                    _ => {
                        std::fs::rename(p("home/x"), p("home/moved")).unwrap();
                        link(if since.contains("dangling") { "gone" } else { "away" }, "home/x");
                    }
                }
                let asked = trash::detour(&put).map(|d| d.folder);
                assert_eq!(asked.is_some(), asks, "{case}");
                let old = |dir: &Path| dir.is_dir().then(|| dir.file("a.txt", "old"));
                let taken =
                    over && [p("home/x"), p("away")].iter().filter_map(|d| old(d)).count() > 0;
                let seen = crate::replace::Seen::of(&p("home/x/a.txt")).filter(|_| taken);
                if since.ends_with("another") {
                    std::fs::rename(p("home/x"), p("home/first")).unwrap();
                    link("home/moved", "home/x");
                }
                let swapping = since.ends_with("while it is opened").then(|| {
                    let (x, moved, away) = (p("home/x"), p("home/moved"), p("away"));
                    dead::during("looked", &p("home/x"), move || {
                        let _ = std::fs::rename(&x, moved);
                        std::os::unix::fs::symlink(away, &x).unwrap();
                    })
                });
                let (wake, woke) = waker();
                let item = Removal::Restore {
                    files: put.files.clone(),
                    record: Some(put.clone()),
                    over: seen.map(|seen| Box::new(Replacing { seen, ..Default::default() })),
                    into: None,
                    agreed: asked.filter(|_| yes),
                };
                let got = run(RemoveJob::start(vec![item], Some(bins.clone()), wake), woke);
                if let Some(on) = swapping {
                    on.join().unwrap();
                }

                let read = |at: PathBuf| std::fs::read_to_string(at).unwrap_or_default();
                let landed = p(lands).join("a.txt");
                match &got[0] {
                    RemoveEvent::Failed { error, .. } if lands.is_empty() => {
                        let text = reprisekit::tr!("restore-folder-not-a-folder");
                        assert_eq!(error.to_string(), text, "{case}");
                        assert!(put.files.exists() && put.info.exists(), "{case}");
                    }
                    RemoveEvent::Done { .. } if !lands.is_empty() => {
                        assert_eq!(read(landed.clone()), "new", "{case}");
                    }
                    other => panic!("{case}: {other:?}"),
                }
                let away = p("away/a.txt");
                if away != landed {
                    let was = if over { "old" } else { "" };
                    assert_eq!(read(away), was, "{case}");
                    let left = std::fs::read_dir(p("away")).unwrap().count();
                    assert_eq!(left, usize::from(over) + usize::from(lands == "away/x"), "{case}");
                }
            }
        }
    }

    #[test]
    fn a_restore_into_a_folder_lands_there_and_undoes_into_the_bin() {
        for (from, into, listed, older_than_days) in [
            ("home/x.txt", "Letters", "home/x.txt", 0),
            // The clean-up would erase it with its old date.
            ("home/x.txt", "Letters", "home/x.txt", 30),
            ("STICK/x.txt", "STICK/docs", "STICK/x.txt", 0),
            // The bin of a drive names no place off it.
            ("home/x.txt", "STICK/docs", "STICK/docs/x.txt", 0),
            ("home/x.txt", "Documents", "STICK/docs/x.txt", 0),
            // Back where it was.
            ("home/Docs/x.txt", "home/Docs", "home/Docs/x.txt", 0),
            ("STICK/docs/x.txt", "STICK/docs", "STICK/docs/x.txt", 0),
        ] {
            let t = tempfile::tempdir().unwrap();
            let p = |n: &str| t.path().join(n);
            let mut bins = Bins::new(p("home/Trash"), vec![t.path().into(), t.folder("STICK")]);
            bins.policy.older_than_days = older_than_days;
            std::os::unix::fs::symlink(t.folder("STICK/docs"), p("Documents")).unwrap();
            t.folder(into);
            let back_there = Path::new(from).parent() == Some(Path::new(into));
            let files = bins.trash(&t.file(from, "x"), None).unwrap().files;
            let info = trash::info_path(&files).unwrap();
            let text = std::fs::read_to_string(&info).unwrap();
            let date = text.lines().find(|line| line.starts_with("DeletionDate=")).unwrap();
            let old = text.replace(date, "DeletionDate=2023-11-14T22:13:20");
            std::fs::write(&info, old).unwrap();
            let put = trash::trashed(&files).unwrap();
            let (wake, woke) = waker();
            let job = RemoveJob::start(
                vec![Removal::Restore {
                    files,
                    record: Some(put.clone()),
                    over: None,
                    into: (!back_there).then(|| Target::of(&p(into))),
                    agreed: None,
                }],
                Some(bins.clone()),
                wake,
            );
            let got = run(job, woke);
            let [
                RemoveEvent::Done {
                    removed: Removed::Restored { back, undo: Some(undo), .. }, ..
                },
                RemoveEvent::Finished,
            ] = got.as_slice()
            else {
                panic!("one restore with its undo: {got:?}");
            };
            let moved = p(into).join("x.txt");
            assert_eq!(back.to, moved);
            assert!(moved.exists() && (back_there || !p(from).exists()));
            assert!(!put.info.exists(), "the record goes with the item");

            let undos = SharedUndo::at(p("history"));
            undos.push((**undo).clone());
            let away = t.folder("away");
            let binned = || {
                let bins = bins.roots().into_iter().flat_map(|root| trash::by_origin(&root));
                bins.flat_map(|(_, items)| items).collect::<Vec<_>>()
            };
            // Also once more after a Redo.
            for _ in 0..2 {
                turned_past_a_link((&undos, false), &bins, (&p(into), &away));
                assert!(!moved.exists());
                match binned().as_slice() {
                    [t] if listed == from && older_than_days == 0 => assert_eq!(*t, put),
                    [t] => {
                        assert_eq!(t.original, p(listed));
                        assert!(t.deleted > put.deleted);
                    }
                    all => panic!("{all:?}"),
                }
                turned_past_a_link((&undos, true), &bins, (&p(into), &away));
                assert!(moved.exists() && (back_there || !p(from).exists()));
                assert!(binned().is_empty());
            }
        }
    }

    #[test]
    fn undoing_a_restore_beside_a_taken_name_bins_it_again_and_redo_restores_it() {
        use crate::undo::Label;
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("Trash");
        let x = t.file("x.txt", "old");
        let put = trash::trash_in(&root, &x).unwrap();
        std::fs::write(&x, "new").unwrap();
        let bins = Bins::new(root.clone(), Vec::new());
        let (wake, woke) = waker();
        let job = RemoveJob::start(
            vec![Removal::Restore {
                files: put.files.clone(),
                record: Some(put.clone()),
                over: None,
                into: None,
                agreed: None,
            }],
            Some(bins.clone()),
            wake,
        );
        let got = run(job, woke);
        let [
            RemoveEvent::Done { removed: Removed::Restored { undo: Some(undo), .. }, .. },
            RemoveEvent::Finished,
        ] = got.as_slice()
        else {
            panic!("one restore with its undo: {got:?}");
        };
        let beside = t.path().join("x (2).txt");
        let read = |p: &Path| std::fs::read_to_string(p).unwrap();
        assert_eq!(read(&beside), "old");

        let mut u = UndoStack::default();
        u.push_all(vec![(**undo).clone()]);
        assert_eq!(u.label(), Some(Label::Restore));
        u.undo_in(Some(&bins), false).unwrap().unwrap();
        assert!(!beside.exists());
        assert_eq!(read(&x), "new", "the file holding the name stays");
        assert_eq!(trash::trashed(&put.files).unwrap(), put);
        let binned: Vec<String> = std::fs::read_dir(root.join("files"))
            .unwrap()
            .flatten()
            .map(|e| read(&e.path()))
            .collect();
        assert_eq!(binned, ["old"]);
        assert_eq!(u.redo_head().map(|(_, l)| l), Some(Label::Restore));

        u.redo_in(Some(&bins)).unwrap().unwrap();
        assert_eq!(read(&beside), "old");
        assert_eq!(u.label(), Some(Label::Restore));
    }

    #[test]
    fn a_restore_merge_records_one_undo_restore() {
        // `b.txt` is answered No, so its folder stays in the bin.
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("Trash");
        let dir = t.folder("D");
        for (name, body) in [("a.txt", "old a"), ("b.txt", "old b"), ("c.txt", "c")] {
            std::fs::write(dir.join(name), body).unwrap();
        }
        let put = trash::trash_in(&root, &dir).unwrap();
        std::fs::create_dir(&dir).unwrap();
        for (name, body) in [("a.txt", "new a"), ("b.txt", "new b")] {
            std::fs::write(dir.join(name), body).unwrap();
        }
        let over = Replacing {
            seen: crate::replace::Seen::of(&dir).unwrap(),
            files: crate::ops::merge_clashes(&put.files, &dir, true)
                .into_iter()
                .filter(|(p, _)| p == Path::new("a.txt"))
                .collect(),
            ..Default::default()
        };
        let bins = Bins::new(root.clone(), Vec::new());
        let (wake, woke) = waker();
        let job = RemoveJob::start(
            vec![Removal::Restore {
                files: put.files.clone(),
                record: Some(put.clone()),
                over: Some(Box::new(over)),
                into: None,
                agreed: None,
            }],
            Some(bins.clone()),
            wake,
        );
        let got = run(job, woke);
        let [
            RemoveEvent::Done {
                removed: Removed::Restored { undo: Some(undo), stays: true, .. },
                ..
            },
            RemoveEvent::Finished,
        ] = got.as_slice()
        else {
            panic!("one merge with its undo, the folder still in the bin: {got:?}");
        };
        let read = |p: &Path| std::fs::read_to_string(p).unwrap();
        assert_eq!(read(&dir.join("a.txt")), "old a");

        let mut u = UndoStack::default();
        u.push_all(vec![(**undo).clone()]);
        assert_eq!(u.label(), Some(crate::undo::Label::Restore));
        let (_, error, reversed) = u.take().expect("the restore").reverse(Some(&bins), false);
        assert!(error.is_none() && reversed.passed.is_empty(), "{error:?} {reversed:?}");
        assert_eq!(read(&dir.join("a.txt")), "new a");
        assert_eq!(read(&dir.join("b.txt")), "new b");
        assert!(!dir.join("c.txt").exists());
        assert_eq!(read(&put.files.join("a.txt")), "old a");
        assert_eq!(read(&put.files.join("b.txt")), "old b");
        assert_eq!(read(&put.files.join("c.txt")), "c");
        assert_eq!(std::fs::read_dir(root.join("files")).unwrap().count(), 1);
    }

    #[test]
    fn a_restore_s_yes_answers_erase_nothing_from_a_full_bin() {
        // The bin is left over its cap until the next Delete makes room.
        let t = tempfile::tempdir().unwrap();
        let home = t.path().join("home");
        let mut bins = Bins::new(home.join("Trash"), vec![t.path().to_path_buf()]);
        bins.policy.global.max_percent = 1;
        let cap = bins.policy.global.cap(crate::bincap::drive_size(&bins.home));
        let sized = |name: &str, twentieths: u64| {
            let p = home.join(name);
            std::fs::create_dir_all(&home).unwrap();
            std::fs::File::create(&p).unwrap().set_len(cap * twentieths / 20).unwrap();
            p
        };
        let old = bins.trash(&sized("old", 15), None).unwrap();
        let mut items = Vec::new();
        for name in ["a", "b"] {
            let put = bins.trash(&sized(name, 2), None).unwrap();
            let over = Replacing {
                seen: crate::replace::Seen::of(&sized(name, 6)).unwrap(),
                files: Default::default(),
                ..Default::default()
            };
            items.push(Removal::Restore {
                files: put.files.clone(),
                record: Some(put),
                over: Some(Box::new(over)),
                into: None,
                agreed: None,
            });
        }

        let (wake, woke) = waker();
        let job = RemoveJob::start(items, Some(bins.clone()), wake);
        let got = run(job, woke);

        assert!(
            matches!(
                got.as_slice(),
                [
                    RemoveEvent::Done { index: 0, .. },
                    RemoveEvent::Done { index: 1, .. },
                    RemoveEvent::Finished
                ]
            ),
            "{got:?}"
        );
        assert!(old.files.exists() && old.info.exists());
        for name in ["a", "b"] {
            let len = std::fs::metadata(home.join(name)).unwrap().len();
            assert_eq!(len, cap * 2 / 20);
        }
        assert!(crate::bincap::used(&bins.home) > cap);
        bins.trash(&sized("next", 1), None).unwrap();
        assert!(crate::bincap::used(&bins.home) <= cap);
    }

    #[test]
    fn a_delete_job_keeps_its_items_until_its_steps_are_in_the_history() {
        // Two Deletes of a file each that together pass the limit, in two windows.
        let t = tempfile::tempdir().unwrap();
        let mut bins = Bins::new(t.path().join("Trash"), Vec::new());
        bins.policy.global.max_percent = 1;
        let cap = (bins.policy.global).cap(crate::bincap::drive_size(t.path()));
        let store = || SharedUndo::at(t.path().join("reprise-undo"));
        let (ours, other) = (store(), store());
        bins.history = other.clone();
        let sized = |name: &str| {
            let path = t.path().join(name);
            let file = std::fs::File::create(&path).unwrap();
            file.set_len(cap / 5 * 3).unwrap();
            path
        };
        let items = vec![Removal::Trash { path: sized("a"), known: None }];
        let (wake, woke) = waker();
        let job = RemoveJob::start_asking(items, Some(bins.clone()), ours.clone(), wake);
        let mut job = job;
        let mut events = Vec::new();
        while !job.is_finished() {
            events.extend(job.poll());
            let _ = woke.recv_timeout(Duration::from_millis(50));
        }
        let RemoveEvent::Done { removed: Removed::Trashed { trashed, .. }, .. } = &events[0] else {
            panic!("{events:?}");
        };
        let filled = job.filled().expect("a Delete holds the bins");
        let b = bins.trash(&sized("b"), None).unwrap();
        assert!(trashed.files.exists() && b.files.exists());
        ours.push(Undoable::trashed(trashed.clone()));
        ours.make_room(&bins, filled);
        assert!(trashed.files.exists() && !b.files.exists(), "all but its own file");
        assert!(ours.label().is_some());
    }

    #[test]
    fn a_paused_removal_let_go_is_cancelled_and_its_threads_end() {
        let t = tempfile::tempdir().unwrap();
        let a = t.file("a.txt", "a");
        let (wake, woke) = waker();
        let meter = Arc::new(Meter::default());
        meter.set_paused(true);
        let job = RemoveJob::start_metered(
            vec![erase(&a)],
            (None, None),
            meter.clone(),
            ACTION_DEADLINE,
            Clock::Real,
            wake,
        );
        until("the paused removal parks", || meter.parked());
        drop(job);
        assert!(crate::testfs::released(&woke, CEILING), "the removal's thread and its watch end");
        assert!(meter.cancelled());
        assert!(a.exists());
    }
}
