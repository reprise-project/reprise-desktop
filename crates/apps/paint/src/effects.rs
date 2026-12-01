//! Effects worked out on a worker thread, one job at a time. Each request bumps a generation, so
//! a newer request supersedes the running one, whose pixels are dropped when they land. A
//! dialog's preview waits until its fields hold still; OK and the menu rows keep their effect as
//! one step and hold Paint's input (and a close) until it lands.

use super::*;
use repriseapp::picture::Effect;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

/// How long a dialog's fields hold still before their preview runs.
pub(crate) const SETTLE: Duration = Duration::from_millis(150);

/// The most work, in [`Effect::cost`] units, a preview runs; past it the dialog says the preview
/// is off.
const PREVIEW_COST: u64 = 64_000_000;

/// The most memory an effect or a resize may work in, beyond the picture and its undo copy.
pub(crate) const MEMORY_CAP: u64 = 3 << 30;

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

#[derive(Clone, Copy)]
struct Want {
    effect: Effect,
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
}

fn fits(e: Effect, px: u64) -> bool {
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
            && job.want.effect == e
        {
            job.want.keep = true;
            return;
        }
        self.request(Want {
            effect: e,
            keep: true,
        });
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
            effect: e,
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

    fn request(&mut self, want: Want) {
        self.fx.generation += 1;
        if self.fx.running.is_some() {
            self.fx.queued = Some(want);
        } else {
            self.start(want);
        }
    }

    fn start(&mut self, want: Want) {
        let (rect, src) = self.doc.effect_source();
        let waker = self.waker.clone().unwrap_or_else(Waker::noop);
        let (poster, answer) = repriseapp::Poster::channel(waker);
        let worker = std::thread::Builder::new()
            .name("paint-effect".into())
            .spawn(move || {
                let run = std::panic::AssertUnwindSafe(|| src.with_effect(want.effect));
                poster.post(std::panic::catch_unwind(run).ok());
            });
        if let Err(e) = worker {
            log::warn!("effect worker: {e}");
            self.effect_failed(want);
            return;
        }
        self.fx.running = Some(Job {
            generation: self.fx.generation,
            want,
            rect,
            answer,
        });
    }

    fn effect_failed(&mut self, want: Want) {
        if want.keep {
            self.fx.applying = false;
            self.take_back_effect();
            self.error(tr!("effect-failed"));
        }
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
            match got {
                Some(out) => {
                    self.doc.lay(job.rect, &out);
                    self.fx.shown = Some(job.want.effect);
                    if job.want.keep {
                        reply = self.effect_kept();
                    }
                }
                None => self.effect_failed(job.want),
            }
        }
        if let Some(want) = self.fx.queued.take() {
            self.start(want);
        }
        Some(reply)
    }

    fn effect_kept(&mut self) -> Reply {
        self.doc.commit();
        self.fx.shown = None;
        self.fx.applying = false;
        if let Some((dialogs::Kind::Effect(_), _)) = &self.dialog {
            self.dialog = None;
        }
        match std::mem::take(&mut self.fx.close) {
            true => self.confirm(Then::Quit),
            false => Reply::redraw_all(),
        }
    }
}
