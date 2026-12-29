//! Delete, Shift+Delete, the Recycle Bin's Empty, Delete and Restore, Rotate, a rename of several
//! items, and Undo, on a reprisefs [`RemoveJob`], with the progress dialog ([`crate::copydlg`]).
//! One runs at a time; others wait.

use crate::copydlg::Progress;
use crate::departures::Departures;
use crate::fileops::{AskedItem, BinItem};
use crate::place::Place;
use crate::{Explorer, Since};
use repriseapp::{Ctx, CutId, CutMoved, Reply};
use reprisefs::bincap::Plan;
use reprisefs::netshare::Share;
use reprisefs::ops::{DropOp, Reason};
use reprisefs::props::Inside;
use reprisefs::removal::{Removal, RemoveEvent, RemoveJob, Removed};
use reprisefs::replace::Replacing;
use reprisefs::rights::{Picked, Room};
use reprisefs::trash::{Bins, Counted, Emptied};
use reprisefs::undo::{About, Running, Undo, Undoable};
use reprisefs::zipwrite::ZipUndo;
use reprisekit::controls::copyprogress::{InZip, Kind};
use reprisekit::controls::msgbox::Message;
use reprisekit::tr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// What a removal is for, which says what its end does with the results.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Purpose {
    /// Delete or Shift+Delete outside the bin: one undo for what went to the bin; what it deleted
    /// for good takes the entries that reach it off the history.
    Delete,
    /// Delete in the bin: the items' undos go.
    EraseFromBin,
    /// `pasted` into a folder after a cut in the bin, which reads as a move.
    Restore {
        pasted: bool,
    },
    Empty,
    /// Rotate: one undo for the pictures it turned, and a box for those left as they were.
    Rotate,
    /// New names for several items: one undo, all or nothing.
    Rename,
    /// Who can open everything inside folders: one undo, and a box for what it left alone.
    Rights,
    /// Attributes for everything inside folders: a box for what it could not change and for where
    /// it was cut.
    Attrs,
    /// Undo's steps: what they leave undone goes back on the stack.
    Undo,
}

impl Purpose {
    /// An Undo meanwhile would reverse an older entry, which may be of the same files.
    fn holds_undo(self) -> bool {
        matches!(self, Purpose::Rotate | Purpose::Rename)
    }

    fn restore_reason(self, why: String) -> Reason {
        match self {
            Purpose::Restore { pasted: true } => Reason::Put(DropOp::Move, why),
            _ => Reason::Restore(why),
        }
    }
}

/// What a [`Purpose::Attrs`] did.
#[derive(Default)]
struct Attrs {
    /// The folders with something in them that kept what it had, and why.
    failed: Vec<(PathBuf, String)>,
    reached: u64,
    cut: bool,
}

impl Attrs {
    fn left_box(self) -> Option<(String, Message)> {
        let cut = self.cut.then_some(self.reached);
        let text = crate::props_host::change_failed_list(Vec::new(), &self.failed, cut)?;
        Some((tr!("props-title"), text))
    }
}

/// The entry an undo removal reverses, the folders it touches, what its steps did besides and the
/// failure that stopped it.
pub(crate) struct Undoing {
    undo: Undo,
    dirs: Vec<PathBuf>,
    reversed: reprisefs::undo::Reversed,
    error: Option<std::io::Error>,
    /// The steps passed over ([`reprisefs::undo::Reversed::passed`]), by index.
    passed: Vec<usize>,
    /// Keeps every other window's Undo off until what this one leaves is back.
    running: Running,
}

pub(crate) struct PendingRemoval {
    items: Vec<Removal>,
    /// The path each item names, for the undo stack.
    paths: Vec<PathBuf>,
    bins: Option<Bins>,
    purpose: Purpose,
    kind: Kind,
    from: String,
    /// Where an undo puts its items back; the other removals name no folder.
    to: String,
    undo: Option<Undoing>,
    /// A Restore started after the folder window closed ([`crate::fileops::PendingRestore`]).
    after_close: bool,
    /// The cut a paste restores from the bin, which loses each item once restored.
    cut: Option<CutId>,
    pub(crate) since: Since,
}

pub(crate) struct Removing {
    pub(crate) job: RemoveJob,
    paths: Vec<PathBuf>,
    /// The name each item's error box gives it ([`Removal::name`]).
    names: Vec<String>,
    purpose: Purpose,
    pub(crate) progress: Progress,
    batch: Vec<Undoable>,
    /// [`reprisefs::undo::About::places`] of `batch`.
    places: Vec<reprisefs::ops::Target>,
    /// Paths whose undos no longer apply: erased or restored.
    gone: Vec<PathBuf>,
    /// What a Delete removed for good, which no Undo puts back: the history drops the entries
    /// that reach it ([`reprisefs::undo::SharedUndo::forget_erased`]).
    erased: Vec<PathBuf>,
    /// A Restore recorded no Undo ([`reprisefs::trash::RestoredOver::unrecorded`]): the
    /// history is cleared.
    cleared: bool,
    /// The first of the `done` items, an index into `names`.
    first: usize,
    done: usize,
    failed: Option<(String, String)>,
    /// What restores from another drive left in the bin and the failures Skip All passed over.
    pub(crate) left_out: reprisefs::ops::Told,
    /// What a Rotate turned and left.
    turned: reprisefs::turn::Turned,
    /// What a change of permissions left alone.
    kept: Vec<(PathBuf, reprisefs::rights::Kept)>,
    attrs: Attrs,
    /// A change of permissions too large for Undo, so not made: the end asks about it.
    no_undo: Option<Picked>,
    /// Keeps other windows' Undo off until the job's own entry is in the history
    /// ([`Purpose::holds_undo`]).
    turning: Option<reprisefs::undo::Turning>,
    /// What a [`Purpose::Rename`] does, in its order.
    renames: Arc<[(PathBuf, PathBuf)]>,
    undo: Option<Undoing>,
    after_close: bool,
    /// The paste's cut and the bin paths restored so far.
    cut: Option<(CutId, Vec<PathBuf>)>,
    stopped: Option<Stopped>,
    since: Since,
}

/// The entry of an Undo, the step it stopped at, which goes back late when it is the stuck one,
/// and its [`Undoing::dirs`].
type Stopped = (reprisefs::undo::EntryId, Undoable, Vec<PathBuf>);

impl Removing {
    fn did(&mut self, index: usize, removed: Removed, departures: &mut Departures) {
        if self.done == 0 {
            self.first = index;
        }
        self.done += 1;
        let path = self.paths[index].clone();
        match removed {
            Removed::Trashed { trashed, from } => {
                departures.removed(path);
                if !self.places.contains(&from) {
                    self.places.push(from);
                }
                self.batch.push(Undoable::trashed(trashed));
            }
            Removed::Erased => {
                departures.removed(path.clone());
                if self.purpose == Purpose::Delete {
                    self.erased.push(path.clone());
                }
                self.gone.push(path);
            }
            Removed::Restored { back, undo, stays } => {
                if back.unrecorded {
                    self.batch.clear();
                    self.cleared = true;
                }
                self.batch.extend(undo.map(|u| *u));
                for (path, name) in &back.kept {
                    self.left_out.old_beside(path, name);
                }
                // A folder whose merge left files in the bin keeps its Undo Delete.
                if !stays {
                    departures.removed(path.clone());
                    if let Some((_, moved)) = self.cut.as_mut() {
                        moved.push(path.clone());
                    }
                    self.gone.push(path);
                }
                if !back.left.is_empty() {
                    let (name, left) = (&self.names[index], &back.left);
                    let told = DropOp::Move.left_out(name, left);
                    let purpose = self.purpose;
                    self.left_out.left_out(told, name, left, |why| purpose.restore_reason(why));
                }
            }
            Removed::Emptied(Emptied { went, failed }) => {
                for path in &went {
                    departures.removed(path.clone());
                }
                self.gone.extend(went);
                // A Cancel is no failure.
                if let Some(e) = failed.filter(|_| !self.progress.meter.cancelled()) {
                    self.done -= 1;
                    self.failed.get_or_insert(empty_failure(&e));
                }
            }
            Removed::Turned(done) => self.turned.turned(done.map(|t| *t)),
            Removed::NotTurned(why) => {
                self.done -= 1;
                self.turned.left.push((path, why));
            }
            Removed::Renamed { stand, failed } => {
                let files = reprisefs::batchrename::renamed_after(&names_given(&stand));
                self.done = files.last().map_or(0, |n| *n as usize);
                self.batch.extend(stand);
                // A Cancel that put every name back is no failure.
                if let Some((from, e)) = failed
                    && e.kind() != std::io::ErrorKind::Interrupted
                {
                    let name = from.file_name().unwrap_or_default().to_string_lossy();
                    let mut text = reprisefs::names::failed_text(&name, &e);
                    if self.done > 0 {
                        text = format!("{text}\n\n{}", tr!("rename-names-kept", count = self.done));
                    }
                    self.failed.get_or_insert((tr!("rename-title"), text));
                }
            }
            Removed::Allowed(done) => {
                self.batch.extend(done.undo);
                self.kept.extend(done.kept);
            }
            Removed::Attrs(done) => {
                self.batch.extend(done.undo);
                let failed = done.failed.map(|e| (path, reprisekit::ioerr::why(&e)));
                self.attrs.failed.extend(failed);
                self.attrs.reached += done.reached;
                self.attrs.cut |= done.cut;
            }
            Removed::TooMuchToUndo(picked) => {
                self.done -= 1;
                self.no_undo = Some(picked);
            }
            Removed::Undone(done) => {
                if let Some(u) = self.undo.as_mut() {
                    if !done.passed.is_empty() {
                        u.passed.push(index);
                    } else if let Some(step) = u.undo.steps().get(index) {
                        for path in step.vacates() {
                            departures.removed(path);
                        }
                    }
                    u.reversed.extend(done);
                }
            }
        }
    }
}

/// The renames among `steps`: from where, to where.
fn names_given(steps: &[Undoable]) -> Vec<(PathBuf, PathBuf)> {
    let renames = steps.iter().filter_map(|step| match step {
        Undoable::Rename { from, to, .. } => Some((from.clone(), to.clone())),
        _ => None,
    });
    renames.collect()
}

/// The box of an Empty Recycle Bin that could not erase everything.
fn empty_failure(error: &std::io::Error) -> (String, String) {
    (
        reprisekit::kit_tr!("error-deleting"),
        tr!(
            "removing-poll-removal-cannot-empty-the-recycle-bin-error",
            error = reprisekit::ioerr::why(error)
        ),
    )
}

impl PendingRemoval {
    fn new(
        purpose: Purpose,
        kind: Kind,
        from: String,
        paths: Vec<PathBuf>,
        items: Vec<Removal>,
    ) -> Self {
        PendingRemoval {
            items,
            paths,
            bins: None,
            purpose,
            kind,
            from,
            to: String::new(),
            undo: None,
            after_close: false,
            cut: None,
            since: None,
        }
    }

    /// Delete or Shift+Delete of `plan` outside the bin, from the folder titled `from`.
    pub(crate) fn delete(plan: Vec<(PathBuf, Plan)>, bins: Option<Bins>, from: String) -> Self {
        let erase = plan.iter().all(|(_, p)| p.erases());
        let (paths, items) =
            plan.into_iter().map(|(path, p)| (path.clone(), Removal::planned(path, p))).unzip();
        let kind = if erase { Kind::Erase } else { Kind::Delete };
        PendingRemoval { bins, ..Self::new(Purpose::Delete, kind, from, paths, items) }
    }

    /// Delete of the bin's `items`.
    pub(crate) fn from_bin(items: Vec<AskedItem>) -> Self {
        let (paths, items) = items
            .into_iter()
            .map(|(BinItem { path, record, .. }, counted)| {
                let erase = Removal::EraseTrashed { files: path.clone(), record, counted };
                (path, erase)
            })
            .unzip();
        let from = Place::RecycleBin.title();
        Self::new(Purpose::EraseFromBin, Kind::Erase, from, paths, items)
    }

    /// Restore of the bin's `items` to where each came from, or into folder `into` by a paste of
    /// cut `read`, each over what holds its name when it has a [`Replacing`].
    pub(crate) fn restore(
        items: Vec<(BinItem, Option<Replacing>)>,
        into: Option<reprisefs::ops::Target>,
        read: Option<CutId>,
        after_close: bool,
    ) -> Self {
        let over = items.iter().any(|(_, over)| over.is_some());
        let pasted = into.is_some();
        let (paths, items) = items
            .into_iter()
            .map(|(BinItem { path, record, agreed }, over)| {
                let files = path.clone();
                (
                    path,
                    Removal::Restore {
                        files,
                        record,
                        over: over.map(Box::new),
                        into: into.clone(),
                        agreed,
                    },
                )
            })
            .unzip();
        let from = Place::RecycleBin.title();
        PendingRemoval {
            // Where a Yes sends the file holding the name.
            bins: over.then(Bins::system).flatten(),
            after_close,
            cut: read,
            ..Self::new(Purpose::Restore { pasted }, Kind::Restore, from, paths, items)
        }
    }

    /// Empty Recycle Bin of what its question `counted`.
    pub(crate) fn empty(counted: &Counted) -> Self {
        let bins = counted.bins();
        let items = bins.iter().cloned().map(Removal::Empty).collect();
        let paths = bins.iter().map(|b| b.root().to_path_buf()).collect();
        Self::new(Purpose::Empty, Kind::Empty, Place::RecycleBin.title(), paths, items)
    }

    /// Rotate of the pictures `paths` in the folder titled `from`, clockwise when `cw`.
    pub(crate) fn rotate(paths: Vec<PathBuf>, cw: bool, from: String) -> Self {
        let items = Removal::turns(&paths, cw);
        Self::new(Purpose::Rotate, Kind::Rotate, from, paths, items)
    }

    /// The renames `steps`, which give items of the folder titled `from` the names `landed`.
    pub(crate) fn rename(
        steps: Vec<(PathBuf, PathBuf)>,
        landed: Vec<PathBuf>,
        from: String,
    ) -> Self {
        let items = vec![Removal::Rename(steps.into())];
        PendingRemoval {
            to: from.clone(),
            ..Self::new(Purpose::Rename, Kind::Rename, from, landed, items)
        }
    }

    /// `picked` for the folders `paths` and everything inside, from the folder titled `from`;
    /// `room` as [`Removal::Allow`] has it.
    pub(crate) fn allow(
        paths: Vec<PathBuf>,
        picked: Picked,
        room: Option<Room>,
        from: String,
    ) -> Self {
        let item = |path: &PathBuf| Removal::Allow {
            path: path.clone(),
            picked: picked.clone(),
            room: room.clone(),
        };
        let items = paths.iter().map(item).collect();
        Self::new(Purpose::Rights, Kind::Rights, from, paths, items)
    }

    /// The changes of `insides`, folders in the one titled `from`.
    pub(crate) fn attrs(insides: Vec<Inside>, from: String) -> Self {
        let paths = insides.iter().map(|inside| inside.path.clone()).collect();
        let items = insides.into_iter().map(|inside| Removal::Attrs(Box::new(inside))).collect();
        Self::new(Purpose::Attrs, Kind::Attrs, from, paths, items)
    }

    /// Undo's steps of `undo`; `erase` removes for good what `bins` refuse.
    pub(crate) fn undo(
        (undo, running): (Undo, Running),
        erase: bool,
        bins: Option<Bins>,
        shares: &[Share],
    ) -> Self {
        let (paths, items) = (undo.run(erase).into_iter())
            .map(|step| (step.step.path().to_path_buf(), Removal::Undo(Box::new(step))))
            .unzip();
        let title = |p: &std::path::Path| p.parent().map(|d| Place::from_path(d).title_in(shares));
        let (kind, from, to) = match undo.steps().first() {
            Some(Undoable::Move { from, to, .. }) => (Kind::Move, title(to), title(from)),
            Some(Undoable::Rename { to, .. }) => (Kind::Rename, title(to), title(to)),
            Some(Undoable::Turned { path, .. }) => (Kind::Rotate, title(path), None),
            Some(Undoable::Allowed { path, .. }) => (Kind::Rights, title(path), None),
            Some(step @ (Undoable::Trash(..) | Undoable::Binned { .. })) => {
                (Kind::Restore, Some(Place::RecycleBin.title()), title(step.path()))
            }
            Some(Undoable::InZip { zip, wrote, .. }) => {
                let does = match wrote {
                    ZipUndo::Added { .. } => InZip::Delete,
                    ZipUndo::Deleted(_) => InZip::Restore,
                    ZipUndo::Renamed { .. } => InZip::Rename,
                };
                let of = zip.file_name().map(|n| n.to_string_lossy().into_owned());
                (Kind::InZip(does), of.clone(), of)
            }
            Some(
                Undoable::Landed(p, ..) | Undoable::New(p, _) | Undoable::Unbinned { at: p, .. },
            ) => (if erase { Kind::Erase } else { Kind::Delete }, title(p), None),
            Some(Undoable::FromBin(t, _)) => (Kind::Delete, title(&t.original), None),
            _ => (Kind::Delete, None, None),
        };
        PendingRemoval {
            bins,
            to: to.unwrap_or_default(),
            undo: Some(Undoing {
                dirs: undo.dirs(),
                undo,
                reversed: Default::default(),
                error: None,
                passed: Vec::new(),
                running,
            }),
            ..Self::new(Purpose::Undo, kind, from.unwrap_or_default(), paths, items)
        }
    }
}

/// Whether one of `renames`, each where an item is and where it goes, moves a folder one of
/// `places` stands for or one holding it.
pub(crate) fn renames_a_node<'a>(
    mut renames: impl Iterator<Item = (&'a Path, &'a Path)>,
    places: &[Place],
) -> bool {
    renames.any(|(at, _)| places.iter().any(|p| p.path().is_some_and(|p| p.starts_with(at))))
}

impl Explorer {
    /// Each as where the item is and where it goes. The watches' reports of what they move wait for
    /// the job's end, which follows them ([`Explorer::follow_rename`]); one given up on may still
    /// take its names back.
    pub(crate) fn renames_running(&self) -> impl Iterator<Item = (&Path, &Path)> {
        let r = self.removing.as_ref();
        let undo = r.and_then(|r| r.undo.as_ref()).map_or(&[][..], |u| u.undo.steps());
        let undo = undo.iter().filter_map(|s| match s {
            Undoable::Rename { from, to, .. } => Some((to.as_path(), from.as_path())),
            _ => None,
        });
        let renames = r.into_iter().chain(&self.given_up).flat_map(|r| r.renames.iter());
        undo.chain(renames.map(|(from, to)| (from.as_path(), to.as_path())))
    }

    /// Whether the folder shown changed. While its items are renamed that waits, as the selection
    /// goes by names: a listing in between loses those that are taken back.
    pub(crate) fn take_changed_here(&mut self) -> bool {
        let here = self.place.path();
        let renaming =
            here.is_some_and(|here| self.renames_running().any(|(at, _)| at.starts_with(&here)));
        !renaming && self.watch.as_mut().is_some_and(|w| w.take_changed())
    }

    /// Whether a job that [`Purpose::holds_undo`] runs or waits here.
    pub(crate) fn undo_waits(&self) -> bool {
        self.removing.as_ref().is_some_and(|r| r.purpose.holds_undo())
            || self.remove_queue.iter().any(|p| p.purpose.holds_undo())
    }

    /// Run `p` now, or after the removal running now.
    pub(crate) fn remove(&mut self, p: PendingRemoval, ctx: &Ctx) {
        if p.items.is_empty() {
            return;
        }
        let holds_undo = p.purpose.holds_undo();
        if self.removing.is_some() {
            self.remove_queue.push_back(p);
            if holds_undo {
                self.sync_undo();
            }
            return;
        }
        let names = (p.items.iter()).map(|it| it.name().to_string_lossy().into_owned()).collect();
        let renames = p.items.iter().find_map(|it| match it {
            Removal::Rename(steps) => Some(steps.clone()),
            _ => None,
        });
        let wake = ctx.wake.waking();
        // Undo stops at its first failure, as the stack keeps what it did not reverse. A rename
        // that fails takes back the names given.
        let job = match p.purpose {
            Purpose::Undo | Purpose::Rename => RemoveJob::start(p.items, p.bins, wake),
            _ => RemoveJob::start_asking(p.items, p.bins, self.undos.clone(), wake),
        };
        let progress = Progress::new(job.meter().clone(), p.kind, p.from, p.to);
        crate::fileops::wake_to_show(ctx);
        self.removing = Some(Removing {
            job,
            paths: p.paths,
            names,
            purpose: p.purpose,
            progress,
            batch: Vec::new(),
            places: Vec::new(),
            gone: Vec::new(),
            erased: Vec::new(),
            cleared: false,
            first: 0,
            done: 0,
            failed: None,
            left_out: Default::default(),
            turned: Default::default(),
            kept: Vec::new(),
            attrs: Attrs::default(),
            no_undo: None,
            turning: holds_undo.then(|| self.undos.hold_for_rotate()).flatten(),
            renames: renames.unwrap_or_default(),
            undo: p.undo,
            after_close: p.after_close,
            cut: p.cut.map(|read| (read, Vec::new())),
            stopped: None,
            since: p.since,
        });
        if holds_undo {
            self.sync_undo();
        }
    }

    /// Cancel: the running removal stops at its next file and nothing queued behind it starts. A
    /// queued Undo or Redo is back in the history before the running job's end is recorded there.
    pub(crate) fn cancel_removals(&mut self, ctx: &mut Ctx) -> Reply {
        let mut reply = Reply::redraw();
        for p in std::mem::take(&mut self.remove_queue) {
            if let Some(u) = p.undo {
                self.record_undos(ctx, move |undos| {
                    undos.put_back(u.undo, u.running, 0, None, u.reversed);
                });
            }
            // The sheet shows it as written ([`crate::props_dialog::Props::sent`]).
            if p.purpose == Purpose::Attrs {
                reply = reply.and(self.insides_written(&p.paths, ctx));
            }
        }
        self.waiting_undo = None;
        if let Some(r) = &self.removing {
            r.progress.meter.cancel();
        }
        reply
    }

    pub(crate) fn poll_removal(&mut self, ctx: &mut Ctx) -> Option<Reply> {
        let polled = [self.poll_running_removal(ctx), self.poll_given_up(ctx)];
        polled.into_iter().flatten().reduce(Reply::and)
    }

    fn poll_running_removal(&mut self, ctx: &mut Ctx) -> Option<Reply> {
        let r = self.removing.as_mut()?;
        let mut finished = false;
        let mut ask = None;
        for ev in r.job.poll() {
            match ev {
                RemoveEvent::Done { index, removed } => {
                    r.did(index, removed, &mut self.departures);
                }
                RemoveEvent::Failed { error, .. } if r.purpose == Purpose::Undo => {
                    if let Some(u) = r.undo.as_mut() {
                        u.error.get_or_insert(error);
                    }
                }
                // It stood still past its deadline, and the pictures after it were not begun.
                RemoveEvent::Failed { index, error } if r.purpose == Purpose::Rotate => {
                    let why = || std::io::Error::new(error.kind(), error.to_string()).into();
                    (r.turned.left).extend(r.paths[index..].iter().map(|p| (p.clone(), why())));
                }
                RemoveEvent::Failed { index, error } => {
                    let name = &r.names[index];
                    let why = reprisekit::ioerr::why(&error);
                    let failure = match r.purpose {
                        Purpose::Restore { pasted: true } => {
                            DropOp::Move.failure(name, &error.into())
                        }
                        Purpose::Restore { pasted: false } => (
                            tr!("removing-poll-removal-error-restoring-file-or-folder"),
                            tr!(
                                "removing-poll-removal-cannot-restore-name-error",
                                name = name,
                                error = reprisefs::ops::unstopped(&why)
                            ),
                        ),
                        Purpose::Empty => empty_failure(&error),
                        // Only a give-up comes this way.
                        Purpose::Rename => (tr!("rename-title"), tr!("rename-not-responding")),
                        Purpose::Rights => (
                            tr!("removing-poll-removal-error-changing-permissions"),
                            tr!(
                                "removing-poll-removal-cannot-change-permissions",
                                name = name,
                                error = why.as_str()
                            ),
                        ),
                        // Only a give-up comes this way.
                        Purpose::Attrs => (
                            tr!("props-title"),
                            crate::props_host::change_failed_text(&r.paths[index], &why),
                        ),
                        _ => (
                            reprisekit::kit_tr!("error-deleting"),
                            reprisefs::dialogops::delete_failed(name, &why),
                        ),
                    };
                    let why = match r.purpose {
                        Purpose::Restore { .. } => r.purpose.restore_reason(why),
                        Purpose::Rights | Purpose::Attrs => Reason::Allow(why),
                        _ => Reason::Delete(why),
                    };
                    if r.progress.meter.cancelled() || r.purpose == Purpose::Empty {
                        r.failed.get_or_insert(failure);
                    } else if r.progress.meter.skips_all() {
                        r.left_out.failed(failure, name, why);
                        (r.progress.meter).decide(reprisefs::progress::Decision::Skip);
                    } else {
                        let item = (failure.clone(), name.clone(), why);
                        r.left_out.asks(Some(item));
                        ask = Some(failure);
                    }
                }
                RemoveEvent::Finished => finished = true,
            }
        }
        // A closed window asks nothing, but a Restore started after the close goes on with the
        // rest and tells its failure once done.
        if !finished
            && self.closing
            && r.after_close
            && let Some(failure) = ask.take()
        {
            r.failed.get_or_insert(failure);
            r.progress.meter.decide(reprisefs::progress::Decision::Skip);
        }
        if !finished && let Some((title, text)) = ask {
            let meter = r.progress.meter.clone();
            return Some(self.ask_failed(
                reprisefs::progress::Asked::new(meter),
                &title,
                text,
                ctx,
            ));
        }
        // A job that ended does not wait for an answer: its end tells the failure.
        if let Some(failure) = ask {
            r.failed.get_or_insert(failure);
        }
        if !finished {
            return Some(Reply::none());
        }
        let mut r = self.removing.take()?;
        // A cancel between two folders comes with no event.
        if r.purpose == Purpose::Attrs
            && r.failed.is_none()
            && r.progress.meter.cancelled()
            && (1..r.paths.len()).contains(&r.done)
        {
            r.attrs.cut = true;
        }
        self.job_ended(&r.progress.meter, ctx);
        let undo_failed = r.undo.as_ref().and_then(|u| u.error.as_ref());
        let redoing = r.undo.as_ref().is_some_and(|u| u.undo.redoing());
        let failed = (r.failed.as_ref().cloned())
            .or_else(|| undo_failed.map(|e| crate::fileops::undo_failure(e, redoing)));
        let first = r.names.get(r.first).map_or("", String::as_str);
        let told = failed.as_ref().map(|(t, x)| (&**t, &**x));
        match r.undo.as_ref() {
            Some(u) => {
                let back = u.undo.went_back(r.done, &u.passed);
                let name = back.first().and_then(|p| p.file_name()).unwrap_or_default();
                r.progress.ended(&name.to_string_lossy(), back.len(), told);
            }
            None => r.progress.ended(first, r.done, told),
        }
        self.publish_task_progress();
        if r.purpose == Purpose::Empty && r.failed.is_none() && !r.progress.meter.cancelled() {
            repriseapp::sound::event(repriseapp::sound::Event::TrashEmpty);
        }
        // With nothing changed and no other such job queued, what is on top is an older action.
        if r.purpose.holds_undo()
            && r.turned.undos.is_empty()
            && r.batch.is_empty()
            && !self.undo_waits()
        {
            self.waiting_undo = None;
        }
        let mut reply = match r.undo.take() {
            Some(u) => {
                let stopped = u.undo.steps().get(r.done).cloned();
                r.stopped = stopped.map(|step| (u.undo.entry(), step, u.dirs.clone()));
                self.undo_ended(u, r.done, r.since, ctx)
            }
            None => self.record_removal(&mut r, ctx),
        };
        if let Some((title, text)) = r.failed.take() {
            reply = reply.and(self.message_over(self.asked_from(&r), &title, text, ctx));
        }
        if let Some(picked) = r.no_undo.take() {
            let from = self.place.title_in(&self.shares.shares);
            let job = PendingRemoval::allow(r.paths.clone(), picked, None, from);
            reply = reply.and(self.ask_without_undo(job, ctx));
        }
        // Also one that ended by itself, whose thread returns in a moment.
        self.given_up.push(r);
        if let Some(next) = self.remove_queue.pop_front() {
            self.remove(next, ctx);
        }
        if !self.undo_waits()
            && let Some(redo) = self.waiting_undo.take()
        {
            // An open menu may have kept the entry its row named.
            (self.undo_entry, self.redo_entry) = (None, None);
            reply = reply.and(self.reverse_last(redo, ctx));
        }
        Some(reply)
    }

    /// The Properties sheet that asked for the changes of `r`, while it is open.
    fn asked_from(&self, r: &Removing) -> Option<crate::dialogs::SheetId> {
        matches!(r.purpose, Purpose::Rights | Purpose::Attrs).then(|| self.sheet_on(&r.paths))?
    }

    /// Records what the call that a removal was given up on for did once it returned.
    fn poll_given_up(&mut self, ctx: &mut Ctx) -> Option<Reply> {
        let mut replies = Vec::new();
        while let Some(at) = self.given_up.iter().position(|r| r.job.settled()) {
            let mut r = self.given_up.swap_remove(at);
            for ev in r.job.poll() {
                let RemoveEvent::Done { index, removed } = ev else {
                    continue;
                };
                replies.push(match (removed, r.stopped.take()) {
                    (Removed::Undone(done), Some(at)) => self.went_back_late(at, done, ctx),
                    (removed, _) => {
                        r.did(index, removed, &mut self.departures);
                        let reply = self.record_removal(&mut r, ctx);
                        match r.failed.take() {
                            Some((title, text)) => reply.and(self.message_box(&title, text, ctx)),
                            None => reply,
                        }
                    }
                });
            }
        }
        replies.into_iter().reduce(Reply::and)
    }

    /// Takes the results of `r` into the history and the window, with a box for what it left.
    fn record_removal(&mut self, r: &mut Removing, ctx: &mut Ctx) -> Reply {
        use std::mem::take;
        let (batch, mut gone, erased) =
            (take(&mut r.batch), take(&mut r.gone), take(&mut r.erased));
        let cleared = take(&mut r.cleared);
        let restoring = matches!(r.purpose, Purpose::Restore { .. });
        let reprisefs::turn::Turned { undos: turns, replaced, left: not_turned } =
            take(&mut r.turned);
        // The list keeps the old names, which come back once the location answers.
        let given_up = r.purpose == Purpose::Rename
            && batch.is_empty()
            && r.failed.is_some()
            && r.progress.meter.cancelled();
        // One given up may still take names back, so its hold goes with the job.
        let turning = match r.purpose {
            Purpose::Rename if batch.is_empty() => None,
            _ => r.turning.take(),
        };
        let renamed = names_given(&batch);
        let about = About { label: None, places: take(&mut r.places) };
        let batch = about.entry(batch).into_iter().collect();
        self.record_undos(ctx, move |undos| {
            undos.forget_erased(&erased);
            // A Restore erases nothing, so what it freed is forgotten before its own steps: a
            // file it sent to the bin may hold one of those names already.
            if restoring {
                undos.forget_gone(&gone);
            }
            if cleared {
                undos.clear_then_push(batch);
            } else {
                undos.push_all(batch);
            }
            undos.push_turned(turns, &replaced);
            drop(turning);
            if !restoring {
                // The history knows an item by its path, which one deleted since may have.
                gone.retain(|path| std::fs::symlink_metadata(path).is_err());
                undos.forget_gone(&gone);
            }
        });
        if let Some(filled) = r.job.filled() {
            self.make_room(filled, ctx);
        }
        let mut reply = match self.follow_renames(&renamed, ctx) {
            Some(reply) => reply,
            None if given_up => Reply::redraw(),
            None => self.refresh(ctx),
        };
        // The person has gone on since a job was given up.
        if r.purpose == Purpose::Rename && r.failed.is_none() && !r.progress.meter.cancelled() {
            self.select_renamed(r.paths.clone(), r.since, ctx);
        }
        let sheet = self.asked_from(r);
        if sheet.is_some() {
            reply = reply.and(self.insides_written(&r.paths, ctx));
        }
        let warned = take(&mut r.left_out)
            .into_box()
            .or_else(|| reprisefs::turn::left_box(&not_turned))
            .or_else(|| reprisefs::rights::kept_box(&take(&mut r.kept)))
            .or_else(|| take(&mut r.attrs).left_box());
        if let Some((title, text)) = warned {
            reply = reply.and(self.warning_over(sheet, &title, text, ctx));
        }
        if let Some((read, moved)) = &mut r.cut
            && !moved.is_empty()
        {
            for path in &*moved {
                self.cut_here.remove(path);
            }
            reply.cut_moved.push(CutMoved { read: *read, moved: take(moved) });
        }
        reply
    }

    /// The window follows the `steps` of an Undo or Redo that went back, which changed `dirs`.
    fn follow_undone<'a>(
        &mut self,
        steps: impl Iterator<Item = &'a Undoable>,
        dirs: &[PathBuf],
        ctx: &mut Ctx,
    ) -> Reply {
        // A step undoing a rename moves `to` back to `from`; its nodes follow before their
        // folders read again.
        let (mut renames, mut moved) = (Vec::new(), None);
        for step in steps {
            match step {
                Undoable::Rename { from, to, .. } => renames.push((to.clone(), from.clone())),
                Undoable::InZip { zip, wrote: ZipUndo::Renamed { from, now }, .. } => {
                    let now = now.roots.first().map_or(Path::new(""), PathBuf::as_path);
                    moved = self.follow_rename_in(zip, now, from, ctx).or(moved);
                }
                _ => {}
            }
        }
        let moved = self.follow_renames(&renames, ctx).or(moved);
        for d in dirs {
            self.refill_tree_node(&Place::from_path(d), ctx);
        }
        moved.unwrap_or_else(|| self.refresh(ctx))
    }

    /// The first `done` steps of `u` ran: what it leaves goes back into the history.
    fn undo_ended(&mut self, u: Undoing, done: usize, since: Since, ctx: &mut Ctx) -> Reply {
        let redoing = u.undo.redoing();
        let gives_up = u.undo.gives_up(done, u.error.as_ref(), &u.reversed);
        let unmerged = u.reversed.unmerged_box(u.error.as_ref()).map(|(title, text)| {
            let more = gives_up.clone().filter(|_| u.error.is_none());
            (title, more.map_or(text.clone(), |more| text.then(more)))
        });
        let steps = u.undo.steps().iter().take(done).enumerate();
        let steps: Vec<&Undoable> =
            (steps.filter(|(i, _)| !u.passed.contains(i))).map(|(_, step)| step).collect();
        let restored: Vec<PathBuf> =
            (steps.iter().flat_map(|step| step.restores())).map(PathBuf::from).collect();
        let reply = self.follow_undone(steps.into_iter(), &u.dirs, ctx);
        let filled = u.reversed.filled();
        self.edit_undos(ctx, move |undos| {
            let items = u.undo.steps().len().saturating_sub(done);
            let left = undos.put_back(u.undo, u.running, done, u.error.as_ref(), u.reversed);
            // The erase question takes an entry off the history, never off the Redo list.
            let left = left.filter(|_| !redoing).map(|id| (id, items));
            Box::new(move |ex: &mut Explorer, ctx: &mut Ctx| {
                ex.of_job(|ex| {
                    ex.sync_undo();
                    // What a step put back only in part is told first; a failure after it queues.
                    let warned =
                        unmerged.map(|(title, text)| ex.warning_over(None, &title, text, ctx));
                    let failed = u.error.map(|e| ex.undo_failed(&e, left, redoing, gives_up, ctx));
                    warned.or(failed).unwrap_or_else(Reply::redraw)
                })
            })
        });
        self.make_room(filled, ctx);
        if !restored.is_empty() {
            self.select_once_listed(self.place.clone(), restored, since, ctx);
        }
        reply
    }

    /// The step an Undo was stuck in went back after all, and did `reversed` besides.
    fn went_back_late(
        &mut self,
        (entry, step, dirs): Stopped,
        reversed: reprisefs::undo::Reversed,
        ctx: &mut Ctx,
    ) -> Reply {
        let went = reversed.passed.is_empty().then_some(&step);
        let mut reply = self.follow_undone(went.into_iter(), &dirs, ctx);
        if let Some((title, text)) = reversed.unmerged_box(None) {
            reply = reply.and(self.warning_over(None, &title, text, ctx));
        }
        let filled = reversed.filled();
        self.record_undos(ctx, move |undos| undos.went_back_late(entry, &step, reversed));
        self.make_room(filled, ctx);
        reply
    }
}

#[cfg(test)]
mod tests {
    use super::PendingRemoval;
    use crate::dialogs::Dialog;
    use crate::tests::{folder_window, wake_until};
    use reprisebus::testbus::until;
    use reprisefs::props::{Inside, InsideWrite};
    use reprisefs::removal::{RemoveEvent, RemoveJob, Removed};
    use reprisefs::undo::{Hold, SharedUndo};

    #[test]
    fn undo_stays_held_off_while_a_rename_given_up_may_still_take_names_back() {
        let [dir, home] = [(); 2].map(|()| tempfile::tempdir().expect("a temp dir"));
        let (mut ctx, mut ex) = folder_window(dir.path());
        ex.undos = SharedUndo::at(home.path().join("reprise-undo"));
        let [a, b] = ["a", "b"].map(|n| dir.path().join(n));
        ex.remove(PendingRemoval::rename(vec![(a, b.clone())], vec![b], String::new()), &ctx);
        let mut given_up = ex.removing.take().expect("the rename");
        ex.record_removal(&mut given_up, &mut ctx);
        ex.finish_puts(&mut ctx);
        assert_eq!(ex.undos.held_by_job(), Some(Hold::Rotate));
        drop(given_up);
        assert_eq!(ex.undos.held_by_job(), None);
    }

    #[test]
    fn a_change_of_everything_inside_says_what_it_could_not_change_and_where_it_was_cut() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let (mut ctx, mut ex) = folder_window(dir.path());
        let inside = Inside::of(dir.path(), &Default::default(), Some(false)).expect("a folder");
        let cut = "The change ended part of the way. It reached 7 items, which stay changed. The \
                   rest keeps what it had.";
        let both = "Cannot change a: full\nCannot change b: full";
        // Of a cancelled one, how many folders it had not begun.
        for (names, is_cut, cancelled, said) in [
            (&[][..], false, None, None),
            (&["a", "b"], false, None, Some(both.to_string())),
            (&["a"], true, Some(0), Some(format!("Cannot change a: full\n\n{cut}"))),
            (&[], true, Some(0), Some(cut.to_string())),
            (&[], false, Some(1), Some(cut.to_string())),
            (&[], false, Some(0), None),
        ] {
            let begun = names.len().max(1);
            let insides = vec![inside.clone(); begun + cancelled.unwrap_or(0)];
            let mut events = Vec::new();
            for index in 0..begun {
                let failed = names.get(index).map(|_| std::io::Error::other("full"));
                let done = InsideWrite { failed, reached: 7, cut: is_cut, undo: None };
                events.push(RemoveEvent::Done { index, removed: Removed::Attrs(done.into()) });
            }
            let mut job = PendingRemoval::attrs(insides, String::new());
            job.paths.iter_mut().zip(names).for_each(|(path, name)| *path = name.into());
            ex.remove(job, &ctx);
            let r = ex.removing.as_mut().expect("the job");
            r.job = RemoveJob::replaying(events);
            if cancelled.is_some() {
                r.progress.meter.cancel();
            }
            ex.finish_puts(&mut ctx);
            let shown = match ex.dialog() {
                Some(Dialog::Message { text, .. }) => Some(text.to_string()),
                _ => None,
            };
            assert_eq!(shown, said, "{cancelled:?}");
            ex.dismiss_up(&mut ctx);
        }
    }

    #[test]
    fn a_rename_that_takes_its_names_back_leaves_every_item_selected() {
        for given_up in [false, true] {
            let dir = tempfile::tempdir().expect("a temp dir");
            let at = |n: &str| dir.path().join(n);
            ["a", "b"].iter().for_each(|n| std::fs::write(at(n), "x").expect("write"));
            let (mut ctx, mut ex) = folder_window(dir.path());
            wake_until(&mut ex, &mut ctx, |ex| ex.watch.as_ref().is_some_and(|w| w.added()));
            let both = [at("a"), at("b")];
            ex.select_paths(&both);
            let steps = vec![(at("a"), at("x")), (at("b"), at("y"))];
            ex.remove(PendingRemoval::rename(steps, vec![at("x"), at("y")], String::new()), &ctx);
            until("the names are given", || ex.removing.as_ref().unwrap().job.settled());
            if given_up {
                let r = ex.removing.as_mut().unwrap();
                r.progress.meter.cancel();
                let error = std::io::ErrorKind::TimedOut.into();
                r.job = RemoveJob::replaying(vec![RemoveEvent::Failed { index: 0, error }]);
                let _ = ex.poll_running_removal(&mut ctx);
                ex.take_up();
                assert_eq!(ex.selection_paths(), both, "no listing reads the names in between");
            }
            until("the watch reports", || ex.watch.as_ref().unwrap().changed());
            assert!(!ex.take_changed_here(), "{given_up}");

            for (from, to) in [("x", "a"), ("y", "b")] {
                std::fs::rename(at(from), at(to)).expect("rename");
            }
            let failed = Some((at("b"), std::io::ErrorKind::Interrupted.into()));
            let back = Removed::Renamed { stand: Vec::new(), failed };
            let done = RemoveEvent::Done { index: 0, removed: back };
            let r = ex.removing.as_mut().or(ex.given_up.first_mut()).expect("the job");
            r.job = RemoveJob::replaying(vec![done]);
            ex.finish_puts(&mut ctx);
            wake_until(&mut ex, &mut ctx, |ex| !ex.watch.as_ref().unwrap().changed());
            assert_eq!(ex.selection_paths(), both, "{given_up}");
        }
    }
}
