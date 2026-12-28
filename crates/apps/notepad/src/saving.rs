//! Saving a file on a job of its own, so a mount that stopped answering never holds the window. The
//! windows take no input until the save lands, so the text and its modified flag stay as written.
//! A slow save shows a box, whose Cancel stops a job that has not begun to write and drops the
//! action waiting on it; a write already under way runs to its end, and a quit waits for it with
//! no window.

use crate::document::{Format, same_file};
use crate::{Ask, Notepad, Reply, WinId};
use repriseapp::stamp::{Seen, Stamp};
use reprisebus::mutex::lock;
use reprisefs::names;
use reprisekit::controls::copyprogress::SHOW_AFTER;
use reprisekit::tr;
use reprisexdg::worker::{Answer, Worker};
use std::fs::Metadata;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::TryRecvError;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Before the save's box comes up. Tests wait as long as it takes.
const SAVE_WAIT: Duration = if cfg!(test) { Duration::from_secs(60) } else { SHOW_AFTER };

/// The last file a save wrote and the stamp the write left, taken as unchanged by a later look: a
/// save cancelled while it wrote lands after its window stopped waiting. None once the window took
/// the file anew ([`Notepad::stamped_anew`]).
pub(crate) type Wrote = Arc<Mutex<Option<(PathBuf, Stamp)>>>;

/// One of the steps below; Cancel moves it from [`WAITING`] only.
pub(crate) type Step = Arc<AtomicU8>;
/// Looking at the file, or not started.
const WAITING: u8 = 0;
const CANCELLED: u8 = 1;
pub(crate) const WRITING: u8 = 2;
const ENDED: u8 = 3;

/// What a save's job looks at, in this order, and then writes.
pub(crate) struct Look {
    pub(crate) path: PathBuf,
    /// The stamp the file had when it was opened or saved; None does not look.
    pub(crate) unchanged: Option<Option<Stamp>>,
    /// What [`reprisefs::recovery::beside`] said of the document's own file.
    pub(crate) beside: Option<PathBuf>,
    /// The recovery file the text came from, whose name Save As refuses.
    pub(crate) rescued: Option<PathBuf>,
    /// The save goes into the zip that `path` was copied out of: the copy is read-only, and gone
    /// once its scratch folder is a day old.
    pub(crate) into_zip: bool,
    /// Whether another file having the name stops the write.
    pub(crate) taken: bool,
    /// None writes nothing: a check the loop makes after the job's decides what comes next.
    pub(crate) bytes: Option<Vec<u8>>,
}

/// The first look that stopped the save, or its write.
pub(crate) enum Found {
    /// Another program wrote the file, which is now as seen here, or removed it.
    Changed(Option<Seen>),
    Recovery,
    /// What refuses the write: the drive (`ReadOnlyFilesystem`) or the file's mode.
    ReadOnly(io::ErrorKind),
    Taken,
    /// No look stopped it and it had nothing to write. The file as it was then, None when there was
    /// none.
    Clear(Option<Metadata>, Option<Seen>),
    /// Before it wrote.
    Cancelled,
    /// With what [`reprisefs::recovery::beside`] says of the file.
    Written(Option<Stamp>, Option<PathBuf>),
    /// The text of its box.
    Failed(String),
}

#[derive(Clone, Copy)]
pub(crate) enum Kind {
    Save(Format),
    SaveAs(Format),
}

pub(crate) struct Saving {
    path: PathBuf,
    kind: Kind,
    /// The window the save's boxes cover.
    over: WinId,
    answer: Answer<Found>,
    step: Step,
}

/// As far as `step` lets it.
fn look(l: Look, wrote: &Wrote, step: &Step) -> Found {
    let found = look_in(l, wrote, step);
    step.store(ENDED, Ordering::Release);
    found
}

fn look_in(l: Look, wrote: &Wrote, step: &Step) -> Found {
    let cancelled = || step.load(Ordering::Acquire) == CANCELLED;
    let p = &l.path;
    let there = match reprisefs::ops::stat_there(p) {
        Ok(there) => there,
        Err(e) => return Found::Failed(unsaved(p, &e)),
    };
    let now = there.as_ref().map(|there| Seen::there(p, there));
    if let Some(stamp) = l.unchanged.filter(|_| now.is_some() || !l.into_zip) {
        // No program changed it: the drive went, which may leave its folder on plain storage.
        let away = || match (&l.beside, p.parent()) {
            (Some(beside), _) => !reprisefs::recovery::private(beside),
            (None, Some(folder)) => {
                stamp.is_some() && !folder.as_os_str().is_empty() && !folder.exists()
            }
            (None, None) => false,
        };
        if now.is_none() && away() {
            let why = reprisekit::kit_tr!("folder-away");
            return Found::Failed(tr!("save-failed-why", name = names::of(p), why = why));
        }
        let ours = || {
            let wrote = lock(wrote);
            (wrote.as_ref()).and_then(|(w, s)| (w == p).then_some(*s))
        };
        let same = match now {
            Some(now) => [stamp, ours()].iter().flatten().any(|s| s.holds(p, now)),
            None => stamp.is_none(),
        };
        if !same {
            return Found::Changed(now);
        }
    }
    if cancelled() {
        return Found::Cancelled;
    }
    if l.rescued.as_deref().is_some_and(|r| same_file(r, p)) {
        return Found::Recovery;
    }
    if cancelled() {
        return Found::Cancelled;
    }
    let refused = || reprisefs::ops::write_refused(p);
    if let Some(why) = (!l.into_zip).then(refused).flatten() {
        return Found::ReadOnly(why);
    }
    if cancelled() {
        return Found::Cancelled;
    }
    // A link that leads nowhere has the name too.
    if l.taken && (now.is_some() || repriseapp::filedlg::taken(p)) {
        return Found::Taken;
    }
    let Some(bytes) = l.bytes else {
        return Found::Clear(there, now);
    };
    if (step.compare_exchange(WAITING, WRITING, Ordering::AcqRel, Ordering::Acquire)).is_err() {
        return Found::Cancelled;
    }
    #[cfg(test)]
    if let Some(then) = tests::BEFORE_WRITE.take() {
        then(p);
    }
    let stat = match reprisefs::ops::write_document(p, there.as_ref(), &bytes) {
        Ok(stat) => stat,
        Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
            let there = reprisefs::ops::stat_there(p);
            return there.map_or_else(
                |e| Found::Failed(unsaved(p, &e)),
                |there| Found::Changed(there.map(|there| Seen::there(p, &there))),
            );
        }
        Err(e) => return Found::Failed(unsaved(p, &e)),
    };
    let stamp = stat.map(|m| Stamp::from(Seen::of(&m)).holding(&bytes));
    if let Some(s) = stamp {
        *lock(wrote) = Some((p.clone(), s));
    }
    Found::Written(stamp, reprisefs::recovery::beside(p))
}

/// Why `p` was not written, for a box. Asks the drive ([`reprisefs::ops::save_why`]), so never on
/// the loop.
pub(crate) fn unsaved(p: &Path, e: &io::Error) -> String {
    log::warn!("save {}: {e}", p.display());
    match e.kind() {
        io::ErrorKind::NotFound | io::ErrorKind::InvalidInput => {
            tr!("save-failed", path = reprisefs::netshare::shown_path(p))
        }
        _ => tr!("save-failed-why", name = names::of(p), why = reprisefs::ops::save_why(p, e)),
    }
}

impl Notepad {
    /// The document was read or written by other means than a save, so what a save wrote before is
    /// a change like any other.
    pub(crate) fn stamped_anew(&mut self, stamp: Option<Stamp>) {
        self.stamp = stamp;
        *lock(&self.wrote) = None;
    }

    /// Runs the saves in order, waking the loop after each.
    fn saves(&mut self) -> &Worker {
        self.saves
            .get_or_insert_with(|| Worker::waking("notepad-save", repriseapp::waker().waking()))
    }

    /// Past [`SAVE_WAIT`] a box with Cancel comes up over `over`, and the save lands on the wake
    /// its job ends on ([`Notepad::take_saving`]).
    pub(crate) fn start_save(&mut self, kind: Kind, l: Look, over: WinId) -> Option<Found> {
        let path = l.path.clone();
        let wrote = self.wrote.clone();
        let step = Step::default();
        let job_step = step.clone();
        #[cfg(test)]
        let gate = self.save_gate.take();
        #[cfg(test)]
        let wait = if gate.is_some() { Duration::ZERO } else { SAVE_WAIT };
        #[cfg(not(test))]
        let wait = SAVE_WAIT;
        let answer = self.saves().send(move || {
            // A dropped gate stands for a job that dies.
            #[cfg(test)]
            if let Some(gate) = &gate {
                gate.recv().expect("the test let the save go");
            }
            look(l, &wrote, &job_step)
        });
        if let Some(found) = answer.wait(wait) {
            return Some(found);
        }
        match answer.try_take() {
            Ok(found) => return Some(found),
            // No thread ran the job, or it panicked: no wake will come for it.
            Err(TryRecvError::Disconnected) => return Some(stopped(&path)),
            Err(TryRecvError::Empty) => {}
        }
        let name = (path.file_name())
            .map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
        let b = self
            .info_box(tr!("saving", name = name))
            .buttons(vec![reprisekit::kit_tr!("cancel")], 0);
        self.asks.ask_over(over, b, Ask::Saving);
        self.saving = Some(Saving { path, kind, over, answer, step });
        None
    }

    /// None while the save is still out.
    pub(crate) fn take_saving(&mut self) -> Option<repriseapp::Reply> {
        let saving = self.saving.as_ref()?;
        let found = match saving.answer.try_take() {
            Ok(found) => found,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => stopped(&saving.path),
        };
        let s = self.saving.take()?;
        self.asks.withdraw(|ask| matches!(ask, Ask::Saving));
        let event_win = std::mem::replace(&mut self.event_win, s.over);
        let reply = match s.kind {
            Kind::Save(format) => {
                let ok = self.save_found(s.path, format, found);
                self.after_save(ok)
            }
            Kind::SaveAs(format) => self.saveas_found(s.path, format, found),
        };
        self.event_win = event_win;
        Some(reply)
    }

    /// The job writes nothing unless it already writes; the action waiting on the save is dropped.
    pub(crate) fn saving_cancelled(&mut self) -> Reply {
        if let Some(s) = self.saving.take() {
            let stopped =
                s.step.compare_exchange(WAITING, CANCELLED, Ordering::AcqRel, Ordering::Acquire);
            if stopped == Err(WRITING) {
                self.unstopped = Some((s.step, s.path));
            }
        }
        self.pending.cancelled();
        Reply::redraw_all()
    }

    /// A write that Cancel could not stop: a quit waits for it.
    pub(crate) fn still_writing(&self) -> bool {
        self.still_writing_to().is_some()
    }

    /// The file a write Cancel could not stop is still writing.
    pub(crate) fn still_writing_to(&self) -> Option<&Path> {
        (self.unstopped.as_ref())
            .filter(|(s, _)| s.load(Ordering::Acquire) == WRITING)
            .map(|(_, path)| path.as_path())
    }

    /// Its box holds the windows' input back.
    pub(crate) fn saving(&self) -> bool {
        self.saving.is_some()
    }
}

fn stopped(p: &Path) -> Found {
    log::warn!("save {}: the job stopped", p.display());
    Found::Failed(tr!("not-saved", name = names::of(p)))
}

#[cfg(test)]
mod tests;
