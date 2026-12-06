//! Effects worked out on a worker thread, one job at a time. Each request bumps a generation, so
//! a newer request supersedes the running one, whose pixels are dropped when they land. A
//! dialog's preview waits until its fields hold still; OK and the menu rows keep their effect as
//! one step and hold Paint's input (and a close) until it lands. Resize/Skew's OK runs on the
//! same worker and holds input the same way.

use super::*;
use repriseapp::picture::{Effect, Filter};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

/// How long a dialog's fields hold still before their preview runs.
pub(crate) const SETTLE: Duration = Duration::from_millis(150);

/// The most work, in [`Effect::cost`] units, a preview runs; past it the dialog says the preview
/// is off.
const PREVIEW_COST: u64 = 64_000_000;

/// The most memory an effect or a resize may work in, beyond the picture and its undo copy.
pub(crate) const MEMORY_CAP: u64 = repriseapp::picture::WORK_CAP;

/// Paint's own copies around a job: the source pixels, the worker's RGBA and the result.
const PAINT_BYTES: u64 = 12;

#[derive(Default)]
pub(crate) struct Effects {
    generation: u64,
    running: Option<Job>,
    queued: Option<Want>,
    /// When the dialog's last change is previewed.
    due: Option<Instant>,
    /// The effect the picture shows, not yet kept.
    shown: Option<Effect>,
    /// An effect being kept: Paint takes no input until it lands.
    pub(crate) applying: bool,
    /// The main window's close box was pressed while applying.
    pub(crate) close: bool,
}

/// What a job works out from its source pixels.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Work {
    /// On the selection, or the whole picture with none selected.
    Effect(Effect),
    /// The whole picture resized to `size` through `filter`, then skewed by `skew` degrees with
    /// `bg` in the corners it opens.
    Stretch {
        size: (i32, i32),
        filter: Filter,
        skew: (i32, i32),
        bg: u32,
    },
}

/// What a worker runs a job with; tests put their own in.
pub(crate) type Run = fn(&Bitmap, Work) -> Bitmap;

pub(crate) fn run(src: &Bitmap, work: Work) -> Bitmap {
    match work {
        Work::Effect(e) => src.with_effect(e),
        Work::Stretch {
            size: (w, h),
            filter,
            skew: (sh, sv),
            bg,
        } => {
            let out = src.resized(w, h, filter);
            match (sh, sv) {
                (0, 0) => out,
                _ => out.skewed(sh, sv, bg),
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Want {
    work: Work,
    keep: bool,
}

struct Job {
    generation: u64,
    want: Want,
    rect: Rect,
    answer: Receiver<Option<Bitmap>>,
}

impl Effects {
    pub(crate) fn busy(&self) -> bool {
        self.running.is_some() || self.queued.is_some()
    }

    /// Whether the job being kept is a resize.
    pub(crate) fn stretching(&self) -> bool {
        let want = self.queued.or(self.running.as_ref().map(|j| j.want));
        want.is_some_and(|w| w.keep && matches!(w.work, Work::Stretch { .. }))
    }
}

pub(crate) fn fits(e: Effect, px: u64) -> bool {
    e.bytes(px).saturating_add(px.saturating_mul(PAINT_BYTES)) <= MEMORY_CAP
}

impl Paint {
    /// The pixels an effect works on now: the selection's, else the whole picture's.
    fn effect_pixels(&self) -> u64 {
        let b = self.doc.img.bounds();
        let r = self.doc.sel.as_ref().map_or(b, |s| s.rect.intersect(&b));
        (r.width.max(0) as u64) * (r.height.max(0) as u64)
    }

    /// `e` on the selection, or the whole picture with none selected, kept as one step once its
    /// worker lands; an effect too large for memory is refused with a message.
    pub(crate) fn keep_effect(&mut self, e: Effect) {
        if !fits(e, self.effect_pixels()) {
            self.error(tr!("effect-too-large"));
            return;
        }
        self.fx.due = None;
        if self.fx.shown == Some(e) && !self.fx.busy() {
            self.doc.commit();
            self.fx.shown = None;
            self.dialog = None;
            return;
        }
        self.fx.applying = true;
        if let Some(job) = &mut self.fx.running
            && job.generation == self.fx.generation
            && self.fx.queued.is_none()
            && job.want.work == Work::Effect(e)
        {
            job.want.keep = true;
            return;
        }
        self.request(Want {
            work: Work::Effect(e),
            keep: true,
        });
    }

    /// The whole picture resized and skewed as `work` says, kept as one step once its worker
    /// lands.
    pub(crate) fn keep_stretch(&mut self, work: Work) {
        self.fx.applying = true;
        self.request(Want { work, keep: true });
    }

    /// A dialog's fields changed to `e` (`None` while one does not hold a value): the preview
    /// follows once they hold still, if it is cheap enough. True when a tick should come.
    pub(crate) fn effect_changed(&mut self, e: Option<Effect>, now: Instant) -> bool {
        if !e.is_some_and(|e| self.previews(e)) {
            self.take_back_effect();
            return false;
        }
        self.fx.due = Some(now + SETTLE);
        true
    }

    /// Whether `e` previews on this picture: the dialog's Preview box is on and the picture is
    /// small enough. The dialog says so when it is too large.
    pub(crate) fn previews(&mut self, e: Effect) -> bool {
        let px = self.effect_pixels();
        let small = e.cost(px) <= PREVIEW_COST && fits(e, px);
        let Some((_, f)) = &mut self.dialog else {
            return small;
        };
        let note = if small {
            String::new()
        } else {
            tr!("effect-preview-off")
        };
        f.set_text(dialogs::PREVIEW_OFF, &note);
        small && f.checked(dialogs::PREVIEW) != Some(false)
    }

    pub(crate) fn preview_effect(&mut self, e: Effect) {
        self.fx.due = None;
        self.request(Want {
            work: Work::Effect(e),
            keep: false,
        });
    }

    /// A dialog tick at `now`: the settled fields' preview starts. True while one is still due.
    pub(crate) fn effect_tick(&mut self, e: Option<Effect>, now: Instant) -> bool {
        match (self.fx.due, e) {
            (Some(due), Some(e)) if due <= now => {
                self.preview_effect(e);
                false
            }
            (Some(_), Some(_)) => true,
            _ => {
                self.fx.due = None;
                false
            }
        }
    }

    /// Drops the preview and any job for it; the picture shows as it was.
    pub(crate) fn take_back_effect(&mut self) {
        self.fx.generation += 1;
        self.fx.queued = None;
        self.fx.due = None;
        self.fx.shown = None;
        self.doc.take_back();
    }

    /// Runs or queues `want`. Called on input, so no close is held yet.
    fn request(&mut self, want: Want) {
        self.fx.generation += 1;
        if self.fx.running.is_some() {
            self.fx.queued = Some(want);
        } else {
            let _ = self.start(want);
        }
    }

    /// Starts `want`'s job; the reply of a held close when no worker starts.
    fn start(&mut self, want: Want) -> Option<Reply> {
        let (rect, src) = match want.work {
            Work::Effect(_) => self.doc.effect_source(),
            Work::Stretch { .. } => (self.doc.img.bounds(), self.doc.img.clone()),
        };
        let run = self.effect_run;
        let waker = self.waker.clone().unwrap_or_else(Waker::noop);
        let (poster, answer) = repriseapp::Poster::channel(waker);
        let worker = std::thread::Builder::new()
            .name("paint-effect".into())
            .spawn(move || {
                let job = std::panic::AssertUnwindSafe(|| run(&src, want.work));
                poster.post(std::panic::catch_unwind(job).ok());
            });
        if let Err(e) = worker {
            log::warn!("effect worker: {e}");
            return self.effect_failed(want);
        }
        self.fx.running = Some(Job {
            generation: self.fx.generation,
            want,
            rect,
            answer,
        });
        None
    }

    /// A job gave no picture. A kept effect is taken back with a message, and a close pressed
    /// while it ran goes ahead: its reply.
    fn effect_failed(&mut self, want: Want) -> Option<Reply> {
        if !want.keep {
            return None;
        }
        self.fx.applying = false;
        self.take_back_effect();
        self.error(match want.work {
            Work::Effect(_) => tr!("effect-failed"),
            Work::Stretch { .. } => tr!("resize-failed"),
        });
        std::mem::take(&mut self.fx.close).then(|| self.confirm(Then::Quit))
    }

    /// On `Event::Wake`: a job that landed lays its pixels down if it is still the latest, then
    /// the queued one starts.
    pub(crate) fn effect_woke(&mut self) -> Option<Reply> {
        let got = match self.fx.running.as_ref()?.answer.try_recv() {
            Ok(got) => got,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => None,
        };
        let job = self.fx.running.take()?;
        let mut reply = Reply::redraw_all();
        if job.generation == self.fx.generation {
            match (got, job.want.work) {
                (Some(out), Work::Effect(e)) => {
                    self.doc.lay(job.rect, &out);
                    self.fx.shown = Some(e);
                    if job.want.keep {
                        reply = self.effect_kept();
                    }
                }
                (Some(out), Work::Stretch { .. }) => {
                    self.doc.replace(out);
                    reply = self.effect_kept();
                }
                (None, _) => {
                    if let Some(r) = self.effect_failed(job.want) {
                        reply = r;
                    }
                }
            }
        }
        if let Some(want) = self.fx.queued.take()
            && let Some(r) = self.start(want)
        {
            reply = r;
        }
        Some(reply)
    }

    fn effect_kept(&mut self) -> Reply {
        self.doc.commit();
        self.fx.shown = None;
        self.fx.applying = false;
        if let Some((dialogs::Kind::Effect(_) | dialogs::Kind::Stretch, _)) = &self.dialog {
            self.dialog = None;
        }
        match std::mem::take(&mut self.fx.close) {
            true => self.confirm(Then::Quit),
            false => Reply::redraw_all(),
        }
    }
}
