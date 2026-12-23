//! Unsaved text in its recovery file. While the person works the file follows the text on
//! [`Notepad::home`], so a kill nothing can answer and a power cut lose seconds of it; a Notepad
//! that is told to end writes the text it has then. The file goes once the text is saved,
//! discarded, emptied or undone to the saved one.
//!
//! At most one write is out at a time, and [`Notepad::forget_rescued`] queues the removal behind
//! it, so a file never comes back after its text was saved.

use super::*;
use crate::file::RECOVERY_WAIT;
use std::sync::mpsc::TryRecvError;
use std::time::{Duration, Instant};

/// Tests pass the times: the clock of their events never gets a text due.
const SECOND: u64 = if cfg!(test) { 3600 } else { 1 };
/// How long the text rests before it is written.
pub(crate) const REST: Duration = Duration::from_secs(5 * SECOND);
/// The longest a change waits while the typing goes on, and a retry after a failed write.
pub(crate) const LATEST: Duration = Duration::from_secs(30 * SECOND);
/// A text of this many bytes is written at most every [`LARGE_APART`].
const LARGE: usize = 4 << 20;
pub(crate) const LARGE_APART: Duration = Duration::from_secs(120 * SECOND);

/// Where the text shown and its recovery file stand.
#[derive(Default)]
pub(crate) struct Keeping {
    /// The [`MultiEdit::edits`] of the text in the file `rescued` claims.
    holds: u64,
    writing: Option<Writing>,
    changed: Option<Changed>,
    not_before: Option<Instant>,
    /// When the last timer set wakes the loop.
    timer: Option<Instant>,
    /// The last write failed and the log says so: the next failure is not logged.
    failed: bool,
}

/// A write under way on [`Notepad::home`].
struct Writing {
    edits: u64,
    answer: reprisexdg::worker::Answer<std::io::Result<Claim>>,
}

/// Changes no write took yet: the newest text's [`MultiEdit::edits`], and when the first and the
/// newest came.
struct Changed {
    edits: u64,
    first: Instant,
    last: Instant,
}

impl Changed {
    fn due(&self, not_before: Option<Instant>) -> Instant {
        let due = (self.last + REST).min(self.first + LATEST);
        not_before.map_or(due, |t| due.max(t))
    }
}

impl Notepad {
    /// Brings the recovery file up to date with the text once that is due, off the loop, else has
    /// the loop wake when it is; runs after every event. A write that fails, as on a full disk,
    /// is said once in the log.
    pub(crate) fn keep_text(&mut self, now: Instant) {
        // A file shown a page at a time is all on disk already.
        if self.rescue_dir.is_none() || self.paged.is_some() {
            return;
        }
        self.take_kept(now);
        if !self.dirty() {
            self.forget_rescued();
            return;
        }
        if !self.unkept() {
            self.keeping.changed = None;
            return;
        }
        let edits = self.edit.edits();
        let changed = self.keeping.changed.get_or_insert(Changed {
            edits,
            first: now,
            last: now,
        });
        if changed.edits != edits {
            changed.edits = edits;
            changed.last = now;
        }
        // The write out wakes the loop as it ends.
        if self.keeping.writing.is_some() {
            return;
        }
        let due = changed.due(self.keeping.not_before);
        if now < due {
            self.wake_at(due, now);
        } else if self.blank() {
            self.forget_rescued();
        } else {
            self.write_kept(now);
        }
    }

    fn blank(&self) -> bool {
        matches!(self.edit.lines(), [line] if line.is_empty())
    }

    /// Whether the recovery file, or the write out to it, holds another text than the one shown;
    /// without either, whether there is text.
    fn unkept(&self) -> bool {
        let kept = match &self.keeping.writing {
            Some(w) => Some(w.edits),
            None => self.rescued.as_ref().map(|_| self.keeping.holds),
        };
        kept.map_or(!self.blank(), |edits| edits != self.edit.edits())
    }

    /// Whether the recovery file has the text shown, so it outlives Notepad however that ends.
    pub(crate) fn kept(&self) -> bool {
        self.rescued.is_some()
            && self.keeping.writing.is_none()
            && (self.paged.is_some() || self.keeping.holds == self.edit.edits())
    }

    fn wake_at(&mut self, due: Instant, now: Instant) {
        let set = self.keeping.timer.is_some_and(|t| now < t && t <= due);
        if let Some(waker) = self.waker.as_ref().filter(|_| !set) {
            waker.wake_after(due.saturating_duration_since(now));
            self.keeping.timer = Some(due);
        }
    }

    fn write_kept(&mut self, now: Instant) {
        let Some(dir) = self.rescue_dir.clone() else {
            return;
        };
        let text = self.edit.text();
        self.keeping.changed = None;
        self.keeping.not_before = (text.len() >= LARGE).then(|| now + LARGE_APART);
        let edits = self.edit.edits();
        let write = self.recovery_write(dir, text, self.rescued.clone());
        let answer = self.home().send(write);
        self.keeping.writing = Some(Writing { edits, answer });
    }

    /// The job that keeps `text` in the recovery file `over`, or in a new one in `dir`.
    fn recovery_write(
        &self,
        dir: PathBuf,
        text: String,
        over: Option<Claim>,
    ) -> impl FnOnce() -> std::io::Result<Claim> + Send + 'static {
        let stem = (self.path.as_ref())
            .and_then(|p| p.file_stem())
            .map_or_else(|| tr!("untitled"), |n| n.to_string_lossy().into_owned());
        let format = self.format;
        // The next Notepad may start in another folder.
        let path = (self.path.as_ref()).and_then(|p| std::path::absolute(p).ok());
        let origin = path.map(|path| document::Origin {
            path,
            stamp: self.stamp,
            format,
        });
        move || document::keep_recovery(&dir, &stem, &text, format, origin.as_ref(), over.as_ref())
    }

    /// Takes in the end of the write out.
    fn take_kept(&mut self, now: Instant) {
        let Some(w) = &self.keeping.writing else {
            return;
        };
        let (edits, wrote) = match w.answer.try_take() {
            Err(TryRecvError::Empty) => return,
            Ok(wrote) => (w.edits, wrote),
            Err(TryRecvError::Disconnected) => {
                (w.edits, Err(std::io::ErrorKind::Interrupted.into()))
            }
        };
        self.keeping.writing = None;
        match wrote {
            Ok(claim) => {
                self.rescued = Some(claim);
                self.keeping.holds = edits;
                self.keeping.failed = false;
            }
            Err(e) => {
                let retry = now + LATEST;
                self.keeping.not_before = self.keeping.not_before.max(Some(retry));
                if !std::mem::replace(&mut self.keeping.failed, true) {
                    log::warn!("the unsaved text is in no recovery file yet: {e}");
                }
            }
        }
    }

    /// The document shown is the text of the recovery file `claim` holds, saved nowhere else.
    pub(crate) fn recovered_shown(&mut self, claim: Claim) {
        self.edit.mark_unsaved();
        self.rescued = Some(claim);
        self.keeping.holds = self.edit.edits();
    }

    /// The document was saved or discarded: its recovery file goes, with what a write still out
    /// makes of it.
    pub(crate) fn forget_rescued(&mut self) {
        let (claim, writing) = (self.rescued.take(), self.keeping.writing.take());
        self.keeping.changed = None;
        self.keeping.not_before = None;
        if claim.is_none() && writing.is_none() {
            return;
        }
        let out = writing.is_some();
        let home = self.home();
        let stuck = home.stuck();
        let removed = home.send(move || {
            // That write ended before this job began.
            let wrote = writing.and_then(|w| w.answer.take()?.ok());
            let Some(claim) = wrote.or(claim) else {
                return;
            };
            let file = claim.path();
            if let Err(e) = reprisefs::recovery::remove(file) {
                log::warn!("remove {}: {e}", file.display());
            }
        });
        if !stuck && !out {
            removed.wait(RECOVERY_WAIT);
        }
        self.writes = Some(removed);
    }

    /// Leaves unsaved text in the recovery dir as Notepad ends, over the recovery file it has.
    /// Empty text leaves no file, and removes the one it has.
    pub(crate) fn rescue(&mut self) {
        self.rescue_within(repriseapp::rescue_wait());
    }

    /// [`Notepad::rescue`] written on a thread of its own, so no job held on `home` stands before
    /// it, waiting up to `wait`.
    pub(crate) fn rescue_within(&mut self, wait: Duration) {
        // A file shown a page at a time is all on disk already.
        let held = self.dirty() && self.paged.is_none();
        let Some(dir) = self.rescue_dir.clone().filter(|_| held) else {
            return;
        };
        if self.blank() {
            self.forget_rescued();
            return;
        }
        let until = Instant::now() + wait;
        let mut over = self.rescued.clone();
        if let Some(w) = self.keeping.writing.take() {
            match w.answer.wait(wait / 3) {
                Some(Ok(claim)) => over = Some(claim),
                Some(Err(_)) => {}
                // It may still land, over whatever has its name by then: this text gets a file of
                // its own.
                None => over = None,
            }
        }
        let edits = self.edit.edits();
        let keep = self.recovery_write(dir.clone(), self.edit.text(), over);
        let (tx, rx) = std::sync::mpsc::channel();
        #[cfg(test)]
        let gate = self.rescue_gate.take();
        let write = move || {
            #[cfg(test)]
            if let Some(gate) = gate {
                let _ = gate.recv();
            }
            let _ = tx.send(keep());
        };
        let spawned = std::thread::Builder::new()
            .name("notepad-rescue".into())
            .spawn(write);
        let left = until.saturating_duration_since(Instant::now());
        let kept = match spawned {
            Ok(_) => rx.recv_timeout(left).ok(),
            Err(e) => Some(Err(e)),
        };
        match kept {
            Some(Ok(claim)) => {
                log::error!("unsaved text kept in {}", claim.path().display());
                // Let go: a thread stuck on a dead mount keeps the ended process, and a lock of
                // it, for as long as the mount is dead.
                self.rescued = Some(Claim::unlocked(claim.path()));
                self.keeping.holds = edits;
            }
            Some(Err(e)) => log::error!("cannot keep the unsaved text in {}: {e}", dir.display()),
            None => log::error!(
                "the unsaved text did not reach {}; home does not answer",
                dir.display()
            ),
        }
    }
}

#[cfg(test)]
mod tests;
