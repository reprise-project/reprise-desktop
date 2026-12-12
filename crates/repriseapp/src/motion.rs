//! Moving parts. A window draws with the host's clock only while it is active, and a part that
//! moves there (a default button's pulse, a running bar's glint) asks for its next frame
//! ([`Canvas::ask_frame`]); one timer draws each asking window again when its ask is due. A
//! partial frame (motion alone, a caret blink, a kept canvas) also damages the rects the parts
//! moved in. A frame for motion alone draws only around those rects, over the last frame's
//! pixels ([`redraw_in`]).

use std::time::{Duration, Instant};

use reprisekit::anim::Pulse;
use reprisekit::raster::{Canvas, FrameAsk, Rect};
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

/// What a frame does with the canvas its window drew last.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum FrameStart {
    /// The canvas no longer fits: a new one.
    New,
    /// Cleared, as an app may leave a region alone and expect it transparent.
    Clear,
    /// The app draws over its last frame.
    Keep,
    /// A motion-only frame clears and draws again this rect alone ([`redraw_in`]).
    Redraw(Rect),
}

impl FrameStart {
    /// The rect a motion-only frame keeps to.
    pub(crate) fn area(self) -> Option<Rect> {
        match self {
            FrameStart::Redraw(r) => Some(r),
            _ => None,
        }
    }

    /// Whether pixels of the last frame survive, so the shm copy can keep to the damage.
    pub(crate) fn keeps_pixels(self) -> bool {
        matches!(self, FrameStart::Keep | FrameStart::Redraw(_))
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
    /// The default button's pulse while the window draws active; the next activation starts
    /// a new one.
    pulse: Option<Pulse>,
    /// Where pulses rested in its last frame, waiting for input ([`Canvas::report_rest`]).
    rests: Vec<Rect>,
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

    /// Where pulses rested in the frame just drawn.
    pub(crate) fn rested(&mut self, rests: Vec<Rect>) {
        self.rests = rests;
    }

    /// The pulse a frame drawn at host clock `clock` shows; none for an inactive window.
    pub(crate) fn pulse(&mut self, clock: Option<Duration>) -> Option<Pulse> {
        self.pulse = clock.map(|t| self.pulse.unwrap_or_else(|| Pulse::new(t)));
        self.pulse
    }

    /// Input reached the window at host clock `clock`: its pulse breathes on ([`Pulse::stir`]).
    /// A rested one is due a motion frame `now` that redraws where it rested; true then.
    pub(crate) fn stir(&mut self, clock: Duration, now: Instant) -> bool {
        let Some(p) = self.pulse.as_mut() else {
            return false;
        };
        if !p.stir(clock) || self.rests.is_empty() {
            return false;
        }
        self.rects.append(&mut self.rests);
        self.due = Some(now);
        true
    }

    /// Where a motion-only frame redraws: the smallest rect holding where the parts moved in the
    /// last frame, None when none did.
    pub(crate) fn redraw_area(&self) -> Option<Rect> {
        (self.rects.iter().copied())
            .reduce(|a, b| a.join(&b))
            .filter(|r| !r.is_empty())
    }

    /// How a frame begins on the window's canvas: `fresh` when it still fits the window, `keeps`
    /// when the app draws over its last frame.
    pub(crate) fn start(&self, fresh: bool, keeps: bool, motion_only: bool) -> FrameStart {
        match (fresh, keeps) {
            (false, _) => FrameStart::New,
            (true, true) => FrameStart::Keep,
            (true, false) => match self.redraw_area().filter(|_| motion_only) {
                Some(r) => FrameStart::Redraw(r),
                None => FrameStart::Clear,
            },
        }
    }

    /// Whether a part of the frame just drawn lies outside `area`, which a redraw kept to it missed.
    pub(crate) fn outside(&self, area: Rect) -> bool {
        self.rects.iter().any(|r| r.intersect(&area) != *r)
    }

    /// Whether the frame callback owes the window a motion frame.
    pub(crate) fn waiting(&self) -> bool {
        self.waiting
    }
}

impl Host {
    /// Input reached window `id`: its default button breathes again, from a motion frame at
    /// once when it had come to rest.
    pub(crate) fn stir_pulse(&mut self, id: WinId) {
        let clock = self.motion.epoch.elapsed();
        if self
            .slot_mut(id)
            .is_some_and(|s| s.motion.stir(clock, Instant::now()))
        {
            self.arm_motion();
        }
    }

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

/// Has `draw` paint a motion-only frame onto `c`, which holds the last frame: `area` alone is
/// cleared and drawn again, the rest keeps its pixels.
pub(crate) fn redraw_in<T>(c: &mut Canvas, area: Rect, draw: impl FnOnce(&mut Canvas) -> T) -> T {
    c.with_clip(area, |c| {
        c.clear_rect(area);
        draw(c)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisekit::interface::Interface;
    use reprisekit::look::widgets::draw_button;
    use reprisekit::pointer::Interaction;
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
        assert!(
            (reprisekit::anim::PULSE_MIN_FRAME..=reprisekit::anim::PULSE_PERIOD / 2)
                .contains(&ask.after),
            "a later frame, at least PULSE_MIN_FRAME and within half a breath"
        );
        assert_eq!(ask.rects, vec![Rect::new(10, 10, 75, 23)], "the button");
        assert_eq!(asks(false), None, "an inactive window asks for no frame");
    }

    /// A Glass dialog's face with a default and a plain button, drawn at `clock`.
    fn dialog(c: &mut Canvas, clock: Duration, pulse: Option<Pulse>) {
        let mut theme = reprisekit::interfaces::theme_for(Interface::Glass);
        theme.active = true;
        let text = TextRenderer::stub(11, |_| 6);
        let p = theme.paint();
        c.set_clock(Some(clock));
        if let Some(p) = pulse {
            c.set_pulse(p);
        }
        c.fill_rect(c.bounds(), theme.colors.button_face);
        for (r, label, default) in [(OK, "OK", true), (CANCEL, "Cancel", false)] {
            draw_button(
                c,
                &text,
                &p,
                r,
                label,
                default,
                Interaction::Idle,
                true,
                false,
                11,
            );
        }
    }

    const OK: Rect = Rect::new(10, 50, 75, 23);
    const CANCEL: Rect = Rect::new(95, 50, 75, 23);

    #[test]
    fn only_a_motion_frame_on_a_cleared_canvas_redraws_where_parts_moved() {
        let mut m = SlotMotion::default();
        let now = Instant::now();
        assert_eq!(
            m.start(true, false, true),
            FrameStart::Clear,
            "nothing moved"
        );
        let ask = |rects| FrameAsk {
            after: Duration::from_millis(100),
            rects,
        };
        m.drawn(Some(ask(vec![OK, CANCEL])), now);
        let both = OK.join(&CANCEL);
        assert_eq!(m.start(true, false, true), FrameStart::Redraw(both));
        assert_eq!(
            m.start(true, false, false),
            FrameStart::Clear,
            "not motion alone"
        );
        assert_eq!(m.start(true, true, true), FrameStart::Keep, "a kept canvas");
        assert_eq!(
            m.start(false, false, true),
            FrameStart::New,
            "a stale canvas"
        );
        assert!(FrameStart::Redraw(both).keeps_pixels() && FrameStart::Keep.keeps_pixels());
        assert!(!FrameStart::Clear.keeps_pixels() && !FrameStart::New.keeps_pixels());

        assert!(!m.outside(both), "both buttons lie inside");
        m.drawn(Some(ask(vec![OK, Rect::new(150, 60, 40, 10)])), now);
        assert!(m.outside(both), "a part reaching past the area");
    }

    #[test]
    fn a_motion_frame_draws_what_a_full_frame_draws_and_damages_only_the_button() {
        let mut m = SlotMotion::default();
        let now = Instant::now();
        for scale in [1, 2] {
            let mut c = Canvas::with_scale(200, 80, scale);
            dialog(&mut c, Duration::from_millis(200), None);
            m.drawn(c.take_frame_ask(), now);
            let area = m.redraw_area().expect("the pulse asked");
            assert_eq!(area, OK, "the motion frame redraws the default button");

            let later = Duration::from_millis(900);
            let before = c.pixels.clone();
            redraw_in(&mut c, area, |c| dialog(c, later, None));
            let moved = m.drawn(c.take_frame_ask(), now);
            assert!(!m.outside(area), "the button asks where it was");
            let mut full = Canvas::with_scale(200, 80, scale);
            dialog(&mut full, later, None);
            full.take_frame_ask();
            assert!(before != full.pixels, "the pulse moved");
            assert!(
                c.pixels == full.pixels,
                "scale {scale}: the motion frame equals a full redraw"
            );

            let damage = crate::draw::frame_damage(c.take_damage(), moved, true);
            let size = (200 * scale, 80 * scale);
            let rects = crate::draw::surface_damage(damage, true, true, scale, size);
            let ok = OK.scaled(scale);
            assert!(!rects.is_empty());
            for r in rects {
                assert_eq!(
                    r,
                    (ok.x, ok.y, ok.width, ok.height),
                    "only the button's rect"
                );
            }
        }
    }

    #[test]
    fn input_wakes_a_rested_pulse_with_a_motion_frame_over_the_button() {
        let ms = Duration::from_millis;
        let now = Instant::now();
        let mut m = SlotMotion::default();
        let mut c = Canvas::new(200, 80);
        let mut frame = |m: &mut SlotMotion, clock: Duration, area: Option<Rect>| {
            let pulse = m.pulse(Some(clock));
            match area {
                Some(r) => redraw_in(&mut c, r, |c| dialog(c, clock, pulse)),
                None => dialog(&mut c, clock, pulse),
            }
            m.drawn(c.take_frame_ask(), now);
            m.rested(c.take_rests());
            c.pixels.clone()
        };
        let open = Duration::from_secs(3);
        frame(&mut m, open, None);
        assert!(m.due.is_some(), "a new pulse breathes");
        assert!(
            !m.stir(open + ms(100), now),
            "a breathing pulse needs no extra frame"
        );

        let idle = open + Duration::from_secs(60);
        frame(&mut m, idle, None);
        assert_eq!(m.due, None, "a rested pulse asks no frame");
        assert_eq!(m.redraw_area(), None, "nothing moves");
        let stirred = idle + ms(300);
        assert!(m.stir(stirred, now), "input wakes it");
        assert_eq!(m.due, Some(now), "with a frame at once");
        assert_eq!(m.redraw_area(), Some(OK), "over the button");
        let later = stirred + ms(600);
        let motion = frame(&mut m, later, Some(OK));
        assert!(m.due.is_some(), "it breathes again");
        let mut full = Canvas::new(200, 80);
        dialog(&mut full, later, m.pulse);
        assert!(full.take_rests().is_empty(), "no longer resting");
        assert!(
            motion == full.pixels,
            "the motion frame equals a full redraw"
        );

        assert_eq!(m.pulse(None), None, "an inactive window holds no pulse");
        assert!(!m.stir(stirred, now), "and input there asks nothing");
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
