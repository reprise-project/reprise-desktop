//! A program's progress box for an [`ArchiveJob`] it waits on, such as a save into a zip: modal
//! over its window once the job has run [`SHOW_AFTER`], with Pause and Cancel, and its close box
//! cancels. The program takes no input in any of its other windows while [`JobBox::running`].

use crate::keys::{dialog_key, form_input};
use crate::{BTN_LEFT, Child, Ctx, Event, PointerInput, Reply, WinId};
use reprisefs::archivecopy::Sum;
use reprisefs::extract::{ArchiveEvent, ArchiveJob};
use reprisefs::progress::Snapshot;
use reprisekit::access::Tree;
use reprisekit::controls::copyprogress::{CopyProgress, Kind, Outcome, SHOW_AFTER, Status};
use reprisekit::controls::form;
use reprisekit::raster::Canvas;
use std::time::Instant;

pub const JOB: WinId = WinId::named("job progress");

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ended {
    Done,
    /// Its error box's text.
    Failed(String),
    /// [`ArchiveEvent::Changed`].
    Changed(Option<Sum>),
    Cancelled,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Woke {
    Nothing,
    Shown,
    Ended(Ended),
}

#[derive(Default)]
pub struct JobBox(Option<Running>);

/// For the job to stop and remove its temp files.
const QUIT_WAIT: std::time::Duration = std::time::Duration::from_secs(3);

/// A running job is cancelled and waited for up to [`QUIT_WAIT`].
impl Drop for JobBox {
    fn drop(&mut self) {
        if let Some(r) = &mut self.0 {
            r.job.stop_and_wait(QUIT_WAIT);
        }
    }
}

struct Running {
    job: ArchiveJob,
    kind: Kind,
    from: String,
    to: String,
    started: Instant,
    shown: Option<CopyProgress>,
    failed: Option<String>,
    changed: Option<Option<Sum>>,
    landed: bool,
}

/// What a program's windows ignore while it waits on its [`JobBox`].
pub fn is_input(ev: &Event) -> bool {
    matches!(
        ev,
        Event::Key(_)
            | Event::SuperKey(_)
            | Event::KeyUp(_)
            | Event::Pointer(_)
            | Event::Pasted(_)
            | Event::PastedPrimary(_)
            | Event::PastedFiles(..)
            | Event::PastedImage(_)
            | Event::FieldDropped(_)
            | Event::DragEnter { .. }
            | Event::DragMotion { .. }
            | Event::DragFiles { .. }
            | Event::DragLanded { .. }
            | Event::DragDrop { .. }
            | Event::CloseRequest
    )
}

/// `waiting` is the jobs queued behind this one.
pub fn status(s: Snapshot, waiting: usize) -> Status {
    Status {
        phase: s.phase,
        paused: s.paused,
        asking: s.asking,
        cancelled: s.cancelled,
        bytes: s.bytes,
        total_bytes: s.total_bytes,
        items: s.items,
        total_items: s.total_items,
        current: s.current,
        waiting,
    }
}

/// What an event but the host's own asks of a progress box.
pub fn box_input(cp: &mut CopyProgress, ev: &Event, ctx: &Ctx) -> Outcome {
    let took = match ev {
        Event::CloseRequest => Some(cp.event(form::Event::Cancel)),
        Event::Key(k) => match dialog_key(k) {
            Some(form::Key::Access(c)) => cp.access_key(c),
            _ => None,
        },
        Event::Pointer(PointerInput::Press { x, y, button: BTN_LEFT, .. }) => {
            cp.press(*x, *y, ctx.forms().text)
        }
        _ => None,
    };
    took.unwrap_or_else(|| match form_input(&mut cp.form, ev, ctx) {
        Some(e) => cp.event(e),
        None => Outcome::None,
    })
}

impl JobBox {
    /// Refused, the job let go, while another runs.
    pub fn start(&mut self, job: ArchiveJob, kind: Kind, (from, to): (String, String)) -> bool {
        if self.running() {
            return false;
        }
        self.0 = Some(Running {
            job,
            kind,
            from,
            to,
            started: Instant::now(),
            shown: None,
            failed: None,
            changed: None,
            landed: false,
        });
        crate::waker().wake_after(SHOW_AFTER);
        true
    }

    pub fn running(&self) -> bool {
        self.0.is_some()
    }

    pub fn owns(&self, win: WinId) -> bool {
        win == JOB
    }

    pub fn child(&self, ctx: &Ctx) -> Option<Child> {
        let cp = self.0.as_ref()?.shown.as_ref()?;
        Some(Child::modal(JOB, cp.title(), ctx.form_units().size(cp.client())))
    }

    /// On `Event::Wake`; brings the box up once the job has run [`SHOW_AFTER`].
    pub fn wake(&mut self) -> Woke {
        let Some(r) = &mut self.0 else {
            return Woke::Nothing;
        };
        let mut finished = false;
        for ev in r.job.poll() {
            match ev {
                ArchiveEvent::Landed { .. } => r.landed = true,
                ArchiveEvent::Failed { text, .. } | ArchiveEvent::Unflushed { text } => {
                    r.failed = Some(text);
                }
                ArchiveEvent::Changed { now } => r.changed = Some(now),
                ArchiveEvent::Left { .. }
                | ArchiveEvent::Unread { .. }
                | ArchiveEvent::Unsure { .. }
                | ArchiveEvent::Unfinished { .. }
                | ArchiveEvent::Locked { .. }
                | ArchiveEvent::Taken(_)
                | ArchiveEvent::Unkept { .. } => {}
                ArchiveEvent::Finished => finished = true,
            }
        }
        if !finished {
            if r.shown.is_some() || r.started.elapsed() < SHOW_AFTER {
                return Woke::Nothing;
            }
            let accent = repriseconf::current().glass.accent();
            r.shown = Some(CopyProgress::new(r.kind, &r.from, &r.to, accent));
            return Woke::Shown;
        }
        let Some(r) = self.0.take() else {
            return Woke::Nothing;
        };
        Woke::Ended(match (r.failed, r.changed) {
            (Some(text), _) => Ended::Failed(text),
            (None, Some(now)) => Ended::Changed(now),
            (None, None) if r.landed => Ended::Done,
            (None, None) => Ended::Cancelled,
        })
    }

    pub fn event(&mut self, ev: &Event, ctx: &mut Ctx) -> Reply {
        let Some(r) = &mut self.0 else {
            return Reply::none();
        };
        let Some(cp) = &mut r.shown else {
            return Reply::none();
        };
        let forms = ctx.forms();
        cp.follow(&forms.paint());
        let meter = r.job.meter();
        let outcome = match ev {
            Event::Tick | Event::Resized => {
                let ms = r.started.elapsed().as_millis() as u64;
                let redraw = cp.update(status(meter.snapshot(), 0), ms);
                return Reply {
                    redraw: redraw || *ev == Event::Resized,
                    tick: cp.wants_ticks() || !meter.parked(),
                    ..Reply::none()
                };
            }
            _ => box_input(cp, ev, ctx),
        };
        match outcome {
            Outcome::Pause(on) => {
                meter.set_paused(on);
                Reply { tick: true, ..Reply::redraw() }
            }
            Outcome::Cancel => {
                meter.cancel();
                Reply { tick: true, ..Reply::redraw() }
            }
            Outcome::Redraw | Outcome::Resized => Reply::redraw(),
            Outcome::None => Reply::none(),
        }
    }

    pub fn draw(&mut self, c: &mut Canvas, ctx: &Ctx) {
        let forms = ctx.forms();
        let p = forms.paint();
        if let Some(cp) = self.0.as_mut().and_then(|r| r.shown.as_mut()) {
            cp.follow(&p);
            cp.draw(c, &ctx.text, &p, forms.fonts.size_px);
        }
    }

    pub fn access(&self, tree: &mut Tree, ctx: &Ctx) {
        let forms = ctx.forms();
        if let Some(cp) = self.0.as_ref().and_then(|r| r.shown.as_ref()) {
            cp.access(tree, &ctx.text, &forms.paint(), forms.fonts.size_px);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BTN_RIGHT, KeyInput, Mods};
    use reprisekit::interface::Interface;
    use reprisekit::interfaces::theme_for;

    #[test]
    fn a_left_press_or_the_underlined_letter_folds_the_details_and_no_other_does() {
        let text = reprisekit::text::TextRenderer::load(&Default::default());
        let icons = reprisekit::icontheme::IconTheme::load("test", &[]);
        let icons = reprisekit::icontheme::IconCache::new(icons);
        let ctx = Ctx::new(theme_for(Interface::Glass), text.into(), icons, crate::waker());
        let mut cp =
            CopyProgress::new(Kind::Copy, "a", "b", reprisekit::theme::Color::rgb(0, 0, 0));
        cp.follow(&ctx.forms().paint());
        let x = 20;
        let on = |y: &i32| cp.on_toggle(x, *y, ctx.forms().text);
        let y = (0..cp.client().1).find(on).expect("the toggle");
        let mods = Mods::default();
        let press = |button| Event::Pointer(PointerInput::Press { x, y, button, time: 0, mods });
        assert_eq!(box_input(&mut cp, &press(BTN_RIGHT), &ctx), Outcome::None);
        assert_eq!(box_input(&mut cp, &press(BTN_LEFT), &ctx), Outcome::Resized);
        let alt = Mods { alt: true, ..mods };
        let d = Event::Key(KeyInput::pressed(0x64, Some("d"), alt));
        assert_eq!(box_input(&mut cp, &d, &ctx), Outcome::Resized);
        assert_eq!(box_input(&mut cp, &Event::CloseRequest, &ctx), Outcome::Cancel);
    }
}
