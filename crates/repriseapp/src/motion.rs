//! Moving parts. A window draws with the host's clock only while it is active, and a part that
//! moves there (a default button's pulse, a running bar's glint) asks for its next frame
//! ([`Canvas::ask_frame`]); one timer draws each asking window again when its ask is due. A
//! partial frame (motion alone, a caret blink, a kept canvas) also damages the rects the parts
//! moved in.

use std::time::{Duration, Instant};

use reprisekit::raster::{FrameAsk, Rect};
use smithay_client_toolkit::reexports::calloop::RegistrationToken;
use smithay_client_toolkit::reexports::calloop::timer::{TimeoutAction, Timer};
use wayland_client::QueueHandle;

use crate::{Host, WinId};

pub(crate) struct HostMotion {
    epoch: Instant,
    /// The timer in the loop and the time it fires.
    timer: Option<(RegistrationToken, Instant)>,
}

impl Default for HostMotion {
    fn default() -> HostMotion {
        HostMotion {
            epoch: Instant::now(),
            timer: None,
        }
    }
}

impl HostMotion {
    /// The clock a window draws with: none for an inactive one, whose parts keep still.
    pub(crate) fn clock(&self, active: bool) -> Option<Duration> {
        active.then(|| self.epoch.elapsed())
    }
}

#[derive(Default)]
pub(crate) struct SlotMotion {
    /// When the window's moving parts want it drawn again.
    due: Option<Instant>,
    /// Where they moved in its last frame, in logical px.
    rects: Vec<Rect>,
    /// Came due while a frame was pending: the frame callback draws it.
    waiting: bool,
    /// The frame being drawn answers motion alone.
    only: bool,
}

impl SlotMotion {
    /// Whether the frame starting answers motion alone; asked once per frame.
    pub(crate) fn only(&mut self) -> bool {
        std::mem::take(&mut self.only)
    }

    /// Takes the ask of the frame just drawn and returns where the parts moved last frame and in
    /// this one, None when nothing moved.
    pub(crate) fn drawn(&mut self, ask: Option<FrameAsk>, now: Instant) -> Option<Vec<Rect>> {
        self.waiting = false;
        let (due, rects) = match ask {
            Some(a) => (Some(now + a.after), a.rects),
            None => (None, Vec::new()),
        };
        self.due = due;
        let last = std::mem::replace(&mut self.rects, rects);
        let moved: Vec<Rect> = last.into_iter().chain(self.rects.iter().copied()).collect();
        (!moved.is_empty()).then_some(moved)
    }

    /// Whether the frame callback owes the window a motion frame.
    pub(crate) fn waiting(&self) -> bool {
        self.waiting
    }
}

impl Host {
    /// Keeps the motion timer at the soonest window's due time; it leaves when none is due.
    pub(crate) fn arm_motion(&mut self) {
        let soonest = self.slots.iter().filter_map(|s| s.motion.due).min();
        let armed = self.motion.timer.map(|(_, at)| at);
        if soonest == armed {
            return;
        }
        if let Some((token, _)) = self.motion.timer.take() {
            self.loop_handle.remove(token);
        }
        let Some(at) = soonest else {
            return;
        };
        let timer = Timer::from_deadline(at);
        match (self.loop_handle).insert_source(timer, |_, _, host: &mut Host| host.motion_due()) {
            Ok(token) => self.motion.timer = Some((token, at)),
            Err(e) => log::warn!("motion timer: {e}"),
        }
    }

    fn motion_due(&mut self) -> TimeoutAction {
        self.motion.timer = None;
        let now = Instant::now();
        let due: Vec<WinId> = (self.slots.iter())
            .filter(|s| s.motion.due.is_some_and(|at| at <= now))
            .map(|s| s.id)
            .collect();
        let qh = self.qh.clone();
        for id in due {
            self.draw_motion(id, &qh);
        }
        self.arm_motion();
        TimeoutAction::Drop
    }

    /// Draws window `id` again for its moving parts: now, as a motion-only frame when nothing
    /// else waits, or on its frame callback.
    pub(crate) fn draw_motion(&mut self, id: WinId, qh: &QueueHandle<Host>) {
        let Some(s) = self.slot_mut(id) else {
            return;
        };
        s.motion.due = None;
        if !s.configured {
            return;
        }
        if s.frame_pending {
            s.motion.waiting = true;
            return;
        }
        s.motion.only = !s.dirty;
        s.dirty = false;
        self.draw(id, qh);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisekit::interface::Interface;
    use reprisekit::look::widgets::draw_button;
    use reprisekit::pointer::Interaction;
    use reprisekit::raster::Canvas;
    use reprisekit::text::TextRenderer;

    /// What a Glass dialog's default button asks of the host, drawn with the clock an active or
    /// an inactive window gets.
    fn asks(active: bool) -> Option<FrameAsk> {
        let mut theme = reprisekit::interfaces::theme_for(Interface::Glass);
        theme.active = active;
        let text = TextRenderer::stub(11, |_| 6);
        let mut c = Canvas::new(200, 80);
        c.set_clock(HostMotion::default().clock(active));
        let p = theme.paint();
        let ok = Rect::new(10, 10, 75, 23);
        draw_button(
            &mut c,
            &text,
            &p,
            ok,
            "OK",
            true,
            Interaction::Idle,
            true,
            false,
            11,
        );
        c.take_frame_ask()
    }

    #[test]
    fn only_an_active_window_asks_for_frames() {
        let ask = asks(true).expect("the active window's parts move");
        assert_eq!(ask.after, reprisekit::anim::PULSE_FRAME);
        assert_eq!(ask.rects, vec![Rect::new(10, 10, 75, 23)], "the button");
        assert_eq!(asks(false), None, "an inactive window asks for no frame");
    }

    #[test]
    fn a_frame_reports_where_parts_moved_last_frame_and_this_one() {
        let now = Instant::now();
        let ask = |r: Rect| FrameAsk {
            after: Duration::from_millis(50),
            rects: vec![r],
        };
        let (a, b) = (Rect::new(0, 0, 10, 10), Rect::new(20, 0, 10, 10));
        let mut m = SlotMotion::default();
        assert_eq!(m.drawn(Some(ask(a)), now), Some(vec![a]));
        assert_eq!(m.due, Some(now + Duration::from_millis(50)));
        assert_eq!(m.drawn(Some(ask(b)), now), Some(vec![a, b]));
        let last = m.drawn(None, now);
        assert_eq!(last, Some(vec![b]), "the last rects show still");
        assert_eq!(m.due, None, "no ask, nothing due");
        assert_eq!(m.drawn(None, now), None, "nothing moved");
    }
}
