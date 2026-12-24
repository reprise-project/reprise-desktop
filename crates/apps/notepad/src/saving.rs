//! Saving a file: a job on the save worker looks at the file (changed on disk, the recovery file,
//! takes no writes, another file's name), then writes the document and takes its stamp, so a file
//! on a mount that stopped answering never holds the window. A save still out after
//! [`SAVE_WAIT`] shows a box whose Cancel stops the job before it writes and drops the action
//! waiting on it; until it lands the windows take no input, so the text and its modified flag stay
//! as written. A write already under way when Cancel came runs to its end, and a quit waits for
//! it with no window.

use crate::document::{Format, same_file};
use crate::{Ask, Notepad, WinId, ok_box};
use repriseapp::stamp::{Seen, Stamp};
use reprisekit::controls::copyprogress::SHOW_AFTER;
use reprisekit::tr;
use reprisexdg::worker::{Answer, Worker};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::TryRecvError;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

/// How long the loop waits for a save before its box comes up. Tests wait as long as it takes.
const SAVE_WAIT: Duration = if cfg!(test) {
    Duration::from_secs(60)
} else {
    SHOW_AFTER
};

/// The file a save wrote last and the stamp the write left, which a later look at that file takes
/// as unchanged: a save cancelled while it wrote lands after its window stopped waiting. None once
/// the window took the file's text or stamp anew ([`Notepad::stamped_anew`]).
pub(crate) type Wrote = Arc<Mutex<Option<(PathBuf, Stamp)>>>;

/// Where a save's job is, one of the steps below; Cancel moves it from [`WAITING`] only.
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
    /// The recovery file the text came from, whose name Save As refuses.
    pub(crate) rescued: Option<PathBuf>,
    pub(crate) read_only: bool,
    /// Whether another file having the name stops the write.
    pub(crate) taken: bool,
    /// None writes nothing: a check the loop makes after the job's decides what comes next.
    pub(crate) bytes: Option<Vec<u8>>,
}

/// What a save's job found: the first look that stopped it, or its write.
pub(crate) enum Found {
    /// Another program wrote the file, which is now as seen here, or removed it.
    Changed(Option<Seen>),
    Recovery,
    /// What refuses the write: the drive (`ReadOnlyFilesystem`) or the file's mode.
    ReadOnly(io::ErrorKind),
    Taken,
    /// No look stopped it and it had nothing to write.
    Clear,
    /// Cancel stopped it before it wrote.
    Cancelled,
    Written(io::Result<()>, Option<Stamp>),
}

/// A Save over the document's file or a Save As, writing in its format.
#[derive(Clone, Copy)]
pub(crate) enum Kind {
    Save(Format),
    SaveAs(Format),
}

/// A save whose job has not landed.
pub(crate) struct Saving {
    path: PathBuf,
    kind: Kind,
    /// The window the save's boxes cover.
    over: WinId,
    answer: Answer<Found>,
    step: Step,
}

/// Runs `l` on the save worker, as far as `step` lets it.
fn look(l: Look, wrote: &Wrote, step: &Step) -> Found {
    let found = look_in(l, wrote, step);
    step.store(ENDED, Ordering::Release);
    found
}

fn look_in(l: Look, wrote: &Wrote, step: &Step) -> Found {
    let cancelled = || step.load(Ordering::Acquire) == CANCELLED;
    let p = &l.path;
    if let Some(stamp) = l.unchanged {
        let now = match Seen::now(p) {
            Ok(now) => now,
            Err(e) => return Found::Written(Err(e), None),
        };
        let ours = || {
            let wrote = wrote.lock().unwrap_or_else(PoisonError::into_inner);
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
    if let Some(why) = l.read_only.then(refused).flatten() {
        return Found::ReadOnly(why);
    }
    if cancelled() {
        return Found::Cancelled;
    }
    if l.taken && repriseapp::filedlg::taken(p) {
        return Found::Taken;
    }
    let Some(bytes) = l.bytes else {
        return Found::Clear;
    };
    if (step.compare_exchange(WAITING, WRITING, Ordering::AcqRel, Ordering::Acquire)).is_err() {
        return Found::Cancelled;
    }
    let written = reprisefs::ops::write_document_stat(p, &bytes);
    let stamp = (written.as_ref().ok().and_then(Option::as_ref))
        .map(|m| Stamp::from(Seen::of(m)).holding(&bytes));
    if let Some(s) = stamp {
        *wrote.lock().unwrap_or_else(PoisonError::into_inner) = Some((p.clone(), s));
    }
    Found::Written(written.map(drop), stamp)
}

impl Notepad {
    /// The document is now what `stamp` stamps, read or written by other means than a save, so what a
    /// save wrote before is a change like any other.
    pub(crate) fn stamped_anew(&mut self, stamp: Option<Stamp>) {
        self.stamp = stamp;
        *self.wrote.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// The worker saves run on, in the order they came, waking the loop after each.
    fn saves(&mut self) -> &Worker {
        let wake = self.home_wake.clone();
        self.saves.get_or_insert_with(|| {
            Worker::waking("notepad-save", move || {
                if let Some(w) = wake.get() {
                    w.wake();
                }
            })
        })
    }

    /// Runs `l` for a save of `kind`, waiting up to [`SAVE_WAIT`] for what it found; past it a box
    /// with Cancel comes up over `over`, and the save lands on the wake its job ends on
    /// ([`Notepad::take_saving`]).
    pub(crate) fn start_save(&mut self, kind: Kind, l: Look, over: WinId) -> Option<Found> {
        let path = l.path.clone();
        let wrote = self.wrote.clone();
        let step = Step::default();
        let job_step = step.clone();
        #[cfg(test)]
        let gate = self.save_gate.take();
        // A held save is past the wait at once.
        #[cfg(test)]
        let wait = if gate.is_some() {
            Duration::ZERO
        } else {
            SAVE_WAIT
        };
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
            Err(TryRecvError::Disconnected) => return Some(stopped()),
            Err(TryRecvError::Empty) => {}
        }
        let name = (path.file_name()).map_or_else(
            || path.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        let mut b = ok_box(tr!("saving", name = name), self.info_icon.clone());
        b.fields.buttons = vec![reprisekit::kit_tr!("cancel")];
        self.asks.ask_over(over, b, Ask::Saving);
        self.saving = Some(Saving {
            path,
            kind,
            over,
            answer,
            step,
        });
        None
    }

    /// On a wake: lands the save that ended, its box gone. None while it is still out.
    pub(crate) fn take_saving(&mut self) -> Option<repriseapp::Reply> {
        let found = match self.saving.as_ref()?.answer.try_take() {
            Ok(found) => found,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => stopped(),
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

    /// The save's box closed: Cancel, Escape or its close box. The job writes nothing unless it
    /// already writes, the action waiting on the save is dropped and the document stays unsaved.
    pub(crate) fn saving_cancelled(&mut self) {
        if let Some(s) = self.saving.take() {
            let stopped =
                s.step
                    .compare_exchange(WAITING, CANCELLED, Ordering::AcqRel, Ordering::Acquire);
            if stopped == Err(WRITING) {
                self.unstopped = Some((s.step, s.path));
            }
        }
        self.pending.cancelled();
    }

    /// Whether a write Cancel could not stop is still under way: a quit waits for it.
    pub(crate) fn still_writing(&self) -> bool {
        self.still_writing_to().is_some()
    }

    /// The file a write Cancel could not stop is still writing.
    pub(crate) fn still_writing_to(&self) -> Option<&Path> {
        (self.unstopped.as_ref())
            .filter(|(s, _)| s.load(Ordering::Acquire) == WRITING)
            .map(|(_, path)| path.as_path())
    }

    /// Whether a save is out: its box holds the windows' input back.
    pub(crate) fn saving(&self) -> bool {
        self.saving.is_some()
    }
}

fn stopped() -> Found {
    Found::Written(Err(io::Error::other("the save stopped")), None)
}

#[cfg(test)]
mod tests;
