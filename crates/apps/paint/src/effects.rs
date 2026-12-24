//! Effects and Resize/Skew on a worker thread, one job at a time. Each request bumps a generation:
//! a newer one supersedes the running one, whose pixels are dropped when they land. A dialog's
//! preview waits until its fields hold still; an effect being kept holds Paint's input (and a
//! close) until it lands.

use super::*;
use repriseapp::picture::{Effect, Filter};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

/// How long a dialog's fields hold still before their preview runs.
pub(crate) const SETTLE: Duration = Duration::from_millis(150);

/// In [`Effect::cost`] units; past it the dialog says the preview is off.
const PREVIEW_COST: u64 = 64_000_000;

/// The most memory an effect or a resize may work in, beyond the picture and its undo copy, and a
/// sheet may take ([`sheet_px`]).
pub(crate) fn memory_cap() -> u64 {
    repriseapp::picture::work_cap(reprisefs::sysinfo::mem_total())
}

/// Paint's own copies around a job: the source pixels, the worker's RGBA and the result.
const PAINT_BYTES: u64 = 12;

/// The picture, one undo step, the copy a stroke starts from and the copy a save encodes.
const SHEET_BYTES: u64 = 16;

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

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Work {
    /// On the selection, else the whole picture.
    Effect(Effect),
    /// Resizes the whole picture to `size`, then skews it by `skew` degrees, with `bg` in the
    /// corners.
    Stretch {
        size: (i32, i32),
        filter: Filter,
        skew: (i32, i32),
        bg: u32,
    },
}

/// Tests put their own in.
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

pub(crate) fn fits(e: Effect, px: u64, cap: u64) -> bool {
    e.bytes(px).saturating_add(px.saturating_mul(PAINT_BYTES)) <= cap
}

/// The most pixels a sheet may grow to in `cap` bytes.
fn sheet_px(cap: u64) -> u64 {
    cap / SHEET_BYTES
}

fn area((w, h): (i32, i32)) -> u64 {
    w.max(0) as u64 * h.max(0) as u64
}

/// Whether a sheet of size `from` may become one of `size`: always when it does not grow.
pub(crate) fn takes_size(from: (i32, i32), size: (i32, i32), cap: u64) -> bool {
    area(size) <= sheet_px(cap).max(area(from))
}

/// `size`, dragged out from `from`, held to what `cap` lets a sheet grow to: the height gives way
/// first, and neither side below where it started.
pub(crate) fn held_size(size: (i32, i32), from: (i32, i32), cap: u64) -> (i32, i32) {
    let most = sheet_px(cap).max(area(from));
    // At least `from`, and no more than `side`.
    let held = |side: i32, other: i32, from: i32| {
        let room = most / u64::from(other.max(1).unsigned_abs());
        side.min(i32::try_from(room).unwrap_or(i32::MAX).max(from))
    };
    let (w, h) = size;
    if area(size) <= most {
        return size;
    }
    let h = held(h, w, from.1);
    (held(w, h, from.0), h)
}

impl Paint {
    /// The selection's pixels, else the whole picture's.
    fn effect_pixels(&self) -> u64 {
        let b = self.doc.img.bounds();
        let r = self.doc.sel.as_ref().map_or(b, |s| s.rect.intersect(&b));
        (r.width.max(0) as u64) * (r.height.max(0) as u64)
    }

    /// Kept as one step once the worker lands; an effect too large for memory is refused with a
    /// message.
    pub(crate) fn keep_effect(&mut self, e: Effect) {
        if !fits(e, self.effect_pixels(), self.memory_cap) {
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

    /// Kept as one step once the worker lands.
    pub(crate) fn keep_stretch(&mut self, work: Work) {
        self.fx.applying = true;
        self.request(Want { work, keep: true });
    }

    /// `e` is None while a field holds no value. The preview follows once the fields hold still, if
    /// it is cheap enough. True when a tick should come.
    pub(crate) fn effect_changed(&mut self, e: Option<Effect>, now: Instant) -> bool {
        if !e.is_some_and(|e| self.previews(e)) {
            self.take_back_effect();
            return false;
        }
        self.fx.due = Some(now + SETTLE);
        true
    }

    /// The Preview box is on and the picture is small enough; the dialog says so when it is too
    /// large.
    pub(crate) fn previews(&mut self, e: Effect) -> bool {
        let px = self.effect_pixels();
        let small = e.cost(px) <= PREVIEW_COST && fits(e, px, self.memory_cap);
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

    /// Starts the settled fields' preview. True while one is still due.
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

    /// Drops the preview and any job for it.
    pub(crate) fn take_back_effect(&mut self) {
        self.fx.generation += 1;
        self.fx.queued = None;
        self.fx.due = None;
        self.fx.shown = None;
        self.doc.take_back();
    }

    /// Called on input, so no close is held yet.
    fn request(&mut self, want: Want) {
        self.fx.generation += 1;
        if self.fx.running.is_some() {
            self.fx.queued = Some(want);
        } else {
            let _ = self.start(want);
        }
    }

    /// A held close's reply when no worker starts.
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

    /// A kept effect is taken back with a message, and a close pressed while it ran goes ahead: its
    /// reply.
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

    /// Lays a landed job's pixels down if it is still the latest, then starts the queued one.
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
