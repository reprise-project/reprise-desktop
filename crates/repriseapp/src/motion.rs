//! Moving parts. A window draws with the host's clock only while it is active; a part that moves
//! there (a default button's pulse, a running bar's glint) asks for its next frame
//! ([`Canvas::ask_frame`]), and one timer draws each asking window when its ask is due. A frame for
//! motion alone, for a caret's blink ([`SlotBlink`]) or for the rects a reply named
//! ([`crate::changed`]) draws only there, over the last frame's pixels ([`paint`]).

use std::time::{Duration, Instant};

use reprisekit::anim::Pulse;
use reprisekit::raster::{Canvas, FrameAsk, Rect, Scrolled};
use reprisekit::textedit::{Preedit, TextSpot};
use smithay_client_toolkit::reexports::calloop::RegistrationToken;
use smithay_client_toolkit::reexports::calloop::timer::{TimeoutAction, Timer};
use wayland_client::QueueHandle;

use crate::changed::areas;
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
    pub(crate) fn now(&self) -> Duration {
        self.epoch.elapsed()
    }
}

/// All that changed since the last frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Only<'a> {
    Motion,
    /// The rects a reply named, or the one the caret blinks in ([`Canvas::report_caret`]).
    Rects(&'a [Rect]),
    /// These, after a move.
    Scrolled(Scrolled, &'a [Rect]),
}

/// What a frame does with the canvas its window drew last.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum FrameStart {
    /// The canvas no longer fits.
    New,
    /// Cleared, as an app may leave a region alone and expect it transparent.
    Clear,
    /// The app draws over its last frame.
    Keep,
    /// A frame for less than the window ([`Only`]) clears and draws again these areas alone, one
    /// after the other ([`redraw_in`]).
    Redraw(Vec<Rect>),
    /// A [`FrameStart::Redraw`] once the canvas's px moved.
    Scroll(Scrolled, Vec<Rect>),
}

impl FrameStart {
    /// The areas a [`FrameStart::Redraw`] keeps to.
    pub(crate) fn areas(&self) -> Option<&[Rect]> {
        match self {
            FrameStart::Redraw(areas) | FrameStart::Scroll(_, areas) => Some(areas),
            _ => None,
        }
    }

    /// Where a frame that keeps to its areas shows something else than the last one.
    pub(crate) fn damage(&self) -> Option<Vec<Rect>> {
        let areas = self.areas()?.iter().copied();
        Some(match self {
            FrameStart::Scroll(by, _) => std::iter::once(by.area)
                .chain(areas.filter(|a| a.intersect(&by.area) != *a))
                .collect(),
            _ => areas.collect(),
        })
    }

    /// The shm copy can then keep to the damage.
    pub(crate) fn keeps_pixels(&self) -> bool {
        matches!(self, FrameStart::Keep) || self.areas().is_some()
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
    /// The default button's, while the window draws active; each activation starts a new one.
    pulse: Option<Pulse>,
    /// Where pulses rested in its last frame, waiting for input ([`Canvas::report_rest`]).
    rests: Vec<Rect>,
}

impl SlotMotion {
    /// Asked once per frame: it resets.
    pub(crate) fn only(&mut self) -> bool {
        std::mem::take(&mut self.only)
    }

    /// Where the parts moved last frame and in this one, None when nothing moved.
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

    /// A pulse outside the `areas` the frame kept to rests on.
    pub(crate) fn rested(&mut self, rests: Vec<Rect>, areas: Option<&[Rect]>) {
        let areas = areas.unwrap_or_default();
        let missed = |r: &Rect| !areas.is_empty() && !areas.iter().any(|a| a.intersects(*r));
        self.rests.retain(missed);
        add_new(&mut self.rests, rests);
    }

    /// None for an inactive window, which has no `clock`.
    pub(crate) fn pulse(&mut self, clock: Option<Duration>) -> Option<Pulse> {
        self.pulse = clock.map(|t| self.pulse.unwrap_or_else(|| Pulse::new(t)));
        self.pulse
    }

    /// Input reached the window: its pulse breathes on ([`Pulse::stir`]). True when it had rested;
    /// a motion frame is then due `now`.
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

    /// `fresh`: the canvas still fits the window. `keeps`: the app draws over its last frame.
    /// `only`: not all of it changed. The moving parts draw in every frame, so that they ask again.
    pub(crate) fn start(
        &self,
        fresh: bool,
        keeps: bool,
        only: Option<Only>,
        last: &Drawn,
        size: (i32, i32),
    ) -> FrameStart {
        let areas = match only {
            None => Vec::new(),
            Some(Only::Motion) => areas(self.rects.iter().copied(), size),
            Some(Only::Scrolled(by, _)) if self.covers(by.area, last, size) => Vec::new(),
            Some(Only::Rects(rects) | Only::Scrolled(_, rects)) => {
                areas(rects.iter().chain(&self.rects).copied(), size)
            }
        };
        match (fresh, keeps, only) {
            (false, ..) => FrameStart::New,
            (true, true, _) => FrameStart::Keep,
            (true, false, _) if areas.is_empty() => FrameStart::Clear,
            (true, false, Some(Only::Scrolled(by, _))) => FrameStart::Scroll(by, areas),
            (true, false, _) => FrameStart::Redraw(areas),
        }
    }

    /// Whether `area` goes past the window, or a caret, a tip, a layer or a moving part of the
    /// `last` frame lies over it: its px can then not move.
    fn covers(&self, area: Rect, last: &Drawn, (w, h): (i32, i32)) -> bool {
        let spot = last.spot.as_ref().map(|s| s.caret);
        let told = [spot, last.caret, last.tip, last.sides.layer];
        let mut over = (told.iter().flatten())
            .chain(&self.rects)
            .chain(&self.rests);
        area.intersect(&Rect::new(0, 0, w, h)) != area || over.any(|r| r.intersects(area))
    }

    /// A moving part lies outside `areas`, so a redraw kept to them missed it.
    pub(crate) fn outside(&self, areas: &[Rect]) -> bool {
        let whole = |r: &Rect| areas.iter().any(|a| r.intersect(a) == *r);
        !self.rects.iter().all(whole)
    }

    /// Whether the frame callback owes the window a motion frame.
    pub(crate) fn waiting(&self) -> bool {
        self.waiting
    }
}

/// Where a window's caret blinks, and whether a blink may draw that place alone.
#[derive(Default)]
pub(crate) struct SlotBlink {
    /// From the last frame ([`Canvas::report_caret`]).
    caret: Option<Rect>,
    /// The program heard something since the last frame that drew all that had changed.
    stale: bool,
    /// `stale` before the event the program is answering.
    before: bool,
}

impl SlotBlink {
    /// The program is about to take an event.
    pub(crate) fn heard(&mut self) {
        self.before = self.stale;
        self.stale = true;
    }

    /// The program answered the event it heard last, or, without one, asked for something:
    /// `unchanged` says it left the window as it was.
    pub(crate) fn answered(&mut self, unchanged: bool) {
        self.stale = !unchanged || self.before;
    }

    pub(crate) fn caret(&self) -> Option<Rect> {
        self.caret
    }

    /// `None` for the whole window.
    pub(crate) fn area(&self) -> Option<Rect> {
        self.caret.filter(|r| !self.stale && !r.is_empty())
    }

    /// `whole`: the frame shows all the program has.
    pub(crate) fn drawn(&mut self, caret: Option<Rect>, whole: bool) {
        self.caret = caret;
        self.stale &= !whole;
    }
}

/// What a draw told the host, and what it drew with of the host's own: a frame that draws less
/// than the window finds all of it as the last one left it, but for a caret that moves inside it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Drawn {
    pub spot: Option<TextSpot>,
    pub tip: Option<Rect>,
    pub caret: Option<Rect>,
    pub sides: Sides,
}

impl Drawn {
    /// Whether a frame that drew `areas` of `window` alone and told `self` shows all that differs
    /// from the `last` one: at most the caret moved, and the areas hold both its places. A caret
    /// one of the two did not tell may be anywhere, and text being composed goes with the caret
    /// unknown to the program that named the areas.
    fn follows(&self, last: &Drawn, areas: &[Rect], window: Rect) -> bool {
        if self == last {
            return true;
        }
        let drawn = |r: Rect| {
            let r = r.intersect(&window);
            r.is_empty() || areas.iter().any(|a| a.intersect(&r) == r)
        };
        let caret_drawn = |d: &Drawn| {
            (d.spot.as_ref().zip(d.caret))
                .is_some_and(|(spot, caret)| drawn(spot.caret) && drawn(caret))
        };
        (self.tip, &self.sides) == (last.tip, &last.sides)
            && self.sides.preedit.is_none()
            && caret_drawn(self)
            && caret_drawn(last)
    }
}

/// Only the next frame asks about these.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Sides {
    pub glass_top: i32,
    /// The window's [`layer`](crate::Extended::layer) and the fraction it shows at.
    pub layer: Option<Rect>,
    pub fraction: Option<f64>,
    pub active: bool,
    pub access_keys: bool,
    pub maximized: bool,
    pub preedit: Option<Preedit>,
}

/// The moving parts a draw reached.
#[derive(Clone, Debug, Default)]
pub(crate) struct Moving {
    pub ask: Option<FrameAsk>,
    pub rests: Vec<Rect>,
}

impl Moving {
    /// Cut to the window; a part outside it asks for nothing.
    pub(crate) fn take(c: &mut Canvas) -> Moving {
        let window = c.bounds();
        let cut = |rects: Vec<Rect>| -> Vec<Rect> {
            (rects.iter())
                .map(|r| r.intersect(&window))
                .filter(|r| !r.is_empty())
                .collect()
        };
        let ask = c.take_frame_ask().map(|a| FrameAsk {
            rects: cut(a.rects),
            ..a
        });
        Moving {
            ask: ask.filter(|a| !a.rects.is_empty()),
            rests: cut(c.take_rests()),
        }
    }

    /// A part that both passes reached counts once.
    fn join(&mut self, other: Moving) {
        add_new(&mut self.rests, other.rests);
        let Some(more) = other.ask else {
            return;
        };
        match &mut self.ask {
            Some(ask) => {
                ask.after = ask.after.min(more.after);
                add_new(&mut ask.rects, more.rects);
            }
            None => self.ask = Some(more),
        }
    }
}

fn add_new(rects: &mut Vec<Rect>, more: Vec<Rect>) {
    for r in more {
        if !rects.contains(&r) {
            rects.push(r);
        }
    }
}

/// Has `draw` paint a frame begun as `start` says, and returns the start it had in the end. A frame
/// kept to some areas draws the whole window after all when it told something new ([`Drawn`]) that
/// lies outside them: a label tip came, the caret left them, the window lost the keyboard.
pub(crate) fn paint(
    c: &mut Canvas,
    start: FrameStart,
    last: &Drawn,
    mut draw: impl FnMut(&mut Canvas) -> (Drawn, Moving),
) -> (Drawn, Moving, FrameStart) {
    let Some(areas) = start.areas() else {
        let (drawn, moving) = draw(c);
        return (drawn, moving, start);
    };
    if let FrameStart::Scroll(by, _) = start {
        c.scroll(by);
    }
    let mut told: Option<Drawn> = None;
    let mut moving = Moving::default();
    for &area in areas {
        let (drawn, moved) = redraw_in(c, area, &mut draw);
        let agrees = match &told {
            Some(told) => drawn == *told,
            None => drawn.follows(last, areas, c.bounds()),
        };
        if !agrees {
            c.pixels.fill(0);
            let (drawn, moving) = draw(c);
            return (drawn, moving, FrameStart::Clear);
        }
        told = Some(drawn);
        moving.join(moved);
    }
    (told.unwrap_or_else(|| last.clone()), moving, start)
}

impl Host {
    /// The default button breathes again, with a motion frame at once when it had come to rest.
    pub(crate) fn stir_pulse(&mut self, id: WinId) {
        let clock = self.motion.now();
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

    /// Now, as a motion-only frame when nothing else waits, or on the window's frame callback.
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
        match s.take_due() {
            Some(due) => self.draw_due(id, qh, due),
            None => {
                s.motion.only = true;
                self.draw(id, qh);
            }
        }
    }
}

/// `c` holds the last frame: `area` alone is cleared and drawn again.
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
    use reprisekit::textedit::TextEdit;

    /// What a Glass dialog's default button asks of the host.
    fn asks(active: bool) -> Option<FrameAsk> {
        let mut theme = reprisekit::interfaces::theme_for(Interface::Glass);
        theme.active = active;
        let text = TextRenderer::stub(11, |_| 6);
        let mut c = Canvas::new(200, 80);
        c.set_clock(active.then(|| HostMotion::default().now()));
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

    /// A default and a plain button on Glass.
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

    const SIZE: (i32, i32) = (200, 80);
    const OK: Rect = Rect::new(10, 50, 75, 23);
    const CANCEL: Rect = Rect::new(95, 50, 75, 23);

    #[test]
    fn only_a_motion_frame_on_a_cleared_canvas_redraws_where_parts_moved() {
        let mut m = SlotMotion::default();
        let now = Instant::now();
        assert_eq!(
            m.start(true, false, Some(Only::Motion), &Drawn::default(), SIZE),
            FrameStart::Clear,
            "nothing moved"
        );
        let ask = |rects| FrameAsk {
            after: Duration::from_millis(100),
            rects,
        };
        m.drawn(Some(ask(vec![OK, CANCEL])), now);
        let both = OK.join(&CANCEL);
        assert_eq!(
            m.start(true, false, Some(Only::Motion), &Drawn::default(), SIZE),
            FrameStart::Redraw(vec![both])
        );
        assert_eq!(
            m.start(true, false, None, &Drawn::default(), SIZE),
            FrameStart::Clear,
            "not motion alone"
        );
        assert_eq!(
            m.start(true, true, Some(Only::Motion), &Drawn::default(), SIZE),
            FrameStart::Keep,
            "a kept canvas"
        );
        assert_eq!(
            m.start(false, false, Some(Only::Motion), &Drawn::default(), SIZE),
            FrameStart::New,
            "a stale canvas"
        );
        assert!(FrameStart::Redraw(vec![both]).keeps_pixels() && FrameStart::Keep.keeps_pixels());
        assert!(!FrameStart::Clear.keeps_pixels() && !FrameStart::New.keeps_pixels());

        assert!(!m.outside(&[both]), "both buttons lie inside");
        m.drawn(Some(ask(vec![OK, Rect::new(150, 60, 40, 10)])), now);
        assert!(m.outside(&[both]), "a part reaching past the area");
    }

    #[test]
    fn a_motion_frame_draws_what_a_full_frame_draws_and_damages_only_the_button() {
        let mut m = SlotMotion::default();
        let now = Instant::now();
        for scale in [1, 2] {
            let mut c = Canvas::with_scale(200, 80, scale);
            dialog(&mut c, Duration::from_millis(200), None);
            m.drawn(c.take_frame_ask(), now);
            assert_eq!(m.rects, [OK], "the motion frame redraws the default button");

            let later = Duration::from_millis(900);
            let before = c.pixels.clone();
            redraw_in(&mut c, OK, |c| dialog(c, later, None));
            m.drawn(c.take_frame_ask(), now);
            assert!(!m.outside(&[OK]), "the button asks where it was");
            let mut full = Canvas::with_scale(200, 80, scale);
            dialog(&mut full, later, None);
            full.take_frame_ask();
            assert!(before != full.pixels, "the pulse moved");
            assert!(
                c.pixels == full.pixels,
                "scale {scale}: the motion frame equals a full redraw"
            );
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
            m.rested(c.take_rests(), area.as_ref().map(std::slice::from_ref));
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
        assert!(m.rects.is_empty(), "nothing moves");
        let stirred = idle + ms(300);
        assert!(m.stir(stirred, now), "input wakes it");
        assert_eq!(m.due, Some(now), "with a frame at once");
        assert_eq!(m.rects, [OK], "over the button");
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

    const FIELD: Rect = Rect::new(20, 10, 120, 16);
    const ROW: Rect = Rect::new(20, 40, 160, 12);
    const TIP: Rect = Rect::new(60, 20, 100, 18);

    #[derive(Clone, Copy, Default)]
    struct Scene {
        caret: bool,
        hovered: bool,
        done: i32,
        tip: bool,
    }

    impl Scene {
        fn draw(self, c: &mut Canvas) -> (Drawn, Moving) {
            let theme = reprisekit::interfaces::theme_for(Interface::Classic);
            let cs = &theme.colors;
            let text = TextRenderer::stub(11, |_| 6);
            c.fill_rect(c.bounds(), cs.button_face);
            c.fill_rect(FIELD, cs.window);
            let edit = reprisekit::textedit::TextEdit::new("name", false);
            let caret = reprisekit::textedit::Caret::new(true, self.caret);
            reprisekit::paint::draw_edit(c, &text, &edit, FIELD, 11, &theme.paint(), caret, 0);
            if self.hovered {
                c.fill_rect(ROW, cs.hilight);
            }
            c.fill_rect(Rect::new(20, 60, self.done, 8), cs.hilight);
            if self.tip {
                c.fill_rect(TIP, cs.gray_text);
            }
            let drawn = Drawn {
                spot: c.take_spot(),
                tip: self.tip.then_some(TIP),
                caret: c.take_caret(),
                sides: Sides::default(),
            };
            (drawn, Moving::take(c))
        }
    }

    /// As `Host::draw_frame` paints them.
    #[derive(Default)]
    struct Frames {
        canvas: Option<Canvas>,
        last: Drawn,
        blink: SlotBlink,
        motion: SlotMotion,
    }

    impl Frames {
        /// Draws `scene` for a blink of its caret; the pixels must be those of a whole frame. The
        /// frame's start, and the pixels it filled.
        fn blink(&mut self, scene: Scene) -> (FrameStart, u64) {
            let area = self.blink.area();
            self.blink.heard();
            self.frame(scene, area, self.canvas.as_ref().expect("a frame").scale())
        }

        fn frame(&mut self, scene: Scene, blink: Option<Rect>, scale: i32) -> (FrameStart, u64) {
            let fresh = self.canvas.as_ref().is_some_and(|c| c.scale() == scale);
            let only = blink.as_ref().map(|r| Only::Rects(std::slice::from_ref(r)));
            let start = self
                .motion
                .start(fresh, false, only, &Drawn::default(), SIZE);
            let mut c = match (&start, self.canvas.take()) {
                (FrameStart::New, _) | (_, None) => Canvas::with_scale(200, 80, scale),
                (FrameStart::Clear, Some(mut c)) => {
                    c.pixels.fill(0);
                    c
                }
                (_, Some(c)) => c,
            };
            let last = &self.last;
            let ((drawn, _, start), filled) =
                reprisekit::pins::filled_px(|| paint(&mut c, start, last, |c| scene.draw(c)));
            self.blink.drawn(drawn.caret, true);
            self.last = drawn;
            let mut full = Canvas::with_scale(200, 80, scale);
            scene.draw(&mut full);
            assert!(c.pixels == full.pixels, "the frame equals a whole one");
            self.canvas = Some(c);
            (start, filled)
        }
    }

    #[test]
    fn a_blink_draws_the_caret_alone_until_something_else_changed() {
        for scale in [1, 2] {
            let mut w = Frames::default();
            let mut s = Scene {
                caret: true,
                ..Scene::default()
            };
            let (start, whole) = w.frame(s, None, scale);
            assert_eq!(start, FrameStart::New);
            let caret = w.last.caret.expect("the field reports its caret");

            s.caret = false;
            let (start, filled) = w.blink(s);
            assert_eq!(start, FrameStart::Redraw(vec![caret]));
            assert!(filled * 50 < whole, "{filled} of {whole} px");

            w.blink.heard();
            (s.caret, s.hovered, s.done) = (true, true, 70);
            let (start, _) = w.blink(s);
            assert_eq!(
                start,
                FrameStart::Clear,
                "a hover and a job nobody drew yet"
            );
            s.caret = false;
            assert_eq!(
                w.blink(s).0,
                FrameStart::Redraw(vec![caret]),
                "all drawn again"
            );

            (s.caret, s.tip) = (true, true);
            assert_eq!(w.blink(s).0, FrameStart::Clear, "a tip came with the blink");
            s.caret = false;
            assert_eq!(
                w.blink(s).0,
                FrameStart::Redraw(vec![caret]),
                "under a steady tip"
            );

            let (start, _) = w.frame(s, Some(caret), 3 - scale);
            assert_eq!(start, FrameStart::New, "the scale changed");
        }
    }

    /// Two rows far apart, a button that pulses and a field, each skipped outside the clip.
    fn skipping(c: &mut Canvas, hot: Option<usize>, forgets: bool) -> (Drawn, Moving) {
        let theme = reprisekit::interfaces::theme_for(Interface::Classic);
        let cs = &theme.colors;
        c.set_clock(Some(Duration::ZERO));
        c.fill_rect(c.bounds(), cs.button_face);
        for (i, r) in ROWS.into_iter().enumerate() {
            let ink = if hot == Some(i) {
                cs.hilight
            } else {
                cs.window
            };
            c.fill_rect(r, ink);
        }
        if c.reaches(PULSE) {
            c.fill_rect(PULSE, cs.gray_text);
            c.ask_frame(Duration::from_millis(100), PULSE);
        }
        let drawn = Drawn {
            caret: (!forgets || c.reaches(FIELD)).then_some(FIELD),
            ..Drawn::default()
        };
        (drawn, Moving::take(c))
    }

    const WIDE: (i32, i32) = (1000, 800);
    const ROWS: [Rect; 2] = [Rect::new(100, 60, 600, 18), Rect::new(100, 700, 600, 18)];
    const PULSE: Rect = Rect::new(850, 760, 75, 23);

    #[test]
    fn named_rects_and_moving_parts_draw_in_passes_of_their_own() {
        let mut c = Canvas::new(WIDE.0 as u32, WIDE.1 as u32);
        let (last, moving) = skipping(&mut c, Some(0), false);
        let mut m = SlotMotion::default();
        m.drawn(moving.ask, Instant::now());

        let start = m.start(
            true,
            false,
            Some(Only::Rects(&ROWS)),
            &Drawn::default(),
            WIDE,
        );
        let areas = start.areas().expect("less than the window").to_vec();
        assert_eq!(areas, [ROWS[0], ROWS[1], PULSE]);
        let (drawn, moving, end) = paint(&mut c, start.clone(), &last, |c| {
            skipping(c, Some(1), false)
        });
        assert_eq!((&drawn, &end), (&last, &start));
        let ask = moving.ask.expect("the button asks on");
        assert_eq!(ask.rects, [PULSE], "once, whichever pass drew it");
        m.drawn(Some(ask), Instant::now());
        assert!(!m.outside(&areas));
        let mut whole = Canvas::new(WIDE.0 as u32, WIDE.1 as u32);
        skipping(&mut whole, Some(1), false);
        assert!(c.pixels == whole.pixels);
    }

    #[test]
    fn a_scroll_under_something_of_the_hosts_draws_whole() {
        let list = Rect::new(150, 100, 700, 600);
        let by = Scrolled {
            area: list,
            dx: 0,
            dy: -30,
        };
        let rects = [Rect::new(150, 670, 700, 30), Rect::new(850, 100, 17, 600)];
        let start = |m: &SlotMotion, by: Scrolled, last: &Drawn| {
            m.start(true, false, Some(Only::Scrolled(by, &rects)), last, WIDE)
        };
        type Put = fn(&mut Drawn, &mut SlotMotion, Rect);
        let cases: [(&str, Put); 6] = [
            ("a caret", |d, _, r| d.caret = Some(r)),
            ("a field", |d, _, r| {
                d.spot = Some(TextEdit::new("", false).spot(r, r))
            }),
            ("a tip", |d, _, r| d.tip = Some(r)),
            ("a layer", |d, _, r| d.sides.layer = Some(r)),
            ("a moving part", |_, m, r| m.rects.push(r)),
            ("a part at rest", |_, m, r| m.rests.push(r)),
        ];
        for (what, put) in cases {
            for (r, whole) in [
                (Rect::new(190, 300, 2, 20), true),
                (Rect::new(10, 10, 80, 20), false),
            ] {
                let (mut last, mut m) = (Drawn::default(), SlotMotion::default());
                put(&mut last, &mut m, r);
                let start = start(&m, by, &last);
                assert_eq!(start == FrameStart::Clear, whole, "{what}, {r:?}");
            }
        }

        let (m, last) = (SlotMotion::default(), Drawn::default());
        let moved = start(&m, by, &last);
        assert_eq!(moved, FrameStart::Scroll(by, rects.to_vec()));
        assert_eq!(moved.damage(), Some(vec![list, rects[1]]));
        let area = Rect::new(150, 100, 700, 701);
        let past = start(&m, Scrolled { area, ..by }, &last);
        assert_eq!(past, FrameStart::Clear, "past the window's foot");
    }

    #[test]
    fn a_pass_that_leaves_out_the_caret_has_the_whole_window_drawn() {
        let mut c = Canvas::new(WIDE.0 as u32, WIDE.1 as u32);
        let (last, _) = skipping(&mut c, None, true);
        let start = FrameStart::Redraw(vec![ROWS[1]]);
        let (drawn, _, start) = paint(&mut c, start, &last, |c| skipping(c, Some(1), true));
        assert_eq!((drawn.caret, start), (Some(FIELD), FrameStart::Clear));
    }

    #[test]
    fn a_blink_after_an_event_that_changed_nothing_draws_the_caret_alone() {
        let mut b = SlotBlink::default();
        b.drawn(Some(FIELD), true);
        b.heard();
        b.answered(true);
        assert_eq!(b.area(), Some(FIELD));
        b.heard();
        b.answered(false);
        b.heard();
        b.answered(true);
        assert_eq!(
            b.area(),
            None,
            "the event before may have changed something"
        );
    }

    #[test]
    fn a_caret_that_moves_with_composed_text_has_the_whole_window_drawn() {
        let caret = |x| Rect::new(x, FIELD.y, 1, FIELD.height);
        let told = |x, preedit: Option<&Preedit>| Drawn {
            spot: Some(TextEdit::new("", false).spot(FIELD, caret(x))),
            caret: Some(caret(x)),
            sides: Sides {
                preedit: preedit.cloned(),
                ..Sides::default()
            },
            ..Drawn::default()
        };
        let composed = Preedit {
            text: "ka".into(),
            cursor: Some(2),
        };
        for (preedit, end) in [
            (None, FrameStart::Redraw(vec![FIELD])),
            (Some(&composed), FrameStart::Clear),
        ] {
            let mut c = Canvas::new(WIDE.0 as u32, WIDE.1 as u32);
            let (last, now) = (told(FIELD.x, preedit), told(FIELD.x + 9, preedit));
            let start = FrameStart::Redraw(vec![FIELD]);
            let (_, _, start) = paint(&mut c, start, &last, |_| (now.clone(), Moving::default()));
            assert_eq!(start, end, "{preedit:?}");
        }
    }

    #[test]
    fn a_moving_part_past_the_windows_edge_draws_what_shows_of_it() {
        let now = Instant::now();
        let at = |x: i32| {
            let mut c = Canvas::new(SIZE.0 as u32, SIZE.1 as u32);
            c.set_clock(Some(Duration::ZERO));
            c.ask_frame(Duration::from_millis(100), Rect::new(x, 50, 75, 23));
            c.report_rest(Rect::new(x, 50, 75, 23));
            Moving::take(&mut c)
        };
        let mut m = SlotMotion::default();
        let half = at(150);
        let shown = Rect::new(150, 50, 50, 23);
        assert_eq!(half.rests, [shown]);
        for _ in 0..2 {
            m.drawn(half.ask.clone(), now);
            let start = m.start(true, false, Some(Only::Motion), &Drawn::default(), SIZE);
            assert_eq!(start, FrameStart::Redraw(vec![shown]));
            assert!(!m.outside(&[shown]), "no whole frame has to follow");
        }

        let caret = Rect::new(20, 10, 3, 14);
        let past = at(200);
        assert!(past.rests.is_empty());
        m.drawn(past.ask, now);
        assert_eq!(m.due, None, "a part nobody sees asks for no frames");
        let blink = m.start(
            true,
            false,
            Some(Only::Rects(&[caret])),
            &Drawn::default(),
            SIZE,
        );
        assert_eq!(blink, FrameStart::Redraw(vec![caret]));
        assert!(!m.outside(&[caret]));
    }

    #[test]
    fn a_pulse_outside_the_areas_rests_on() {
        let mut m = SlotMotion::default();
        m.rested(vec![OK, CANCEL], None);
        m.rested(vec![CANCEL], Some(&[CANCEL]));
        assert_eq!(m.rests, [OK, CANCEL]);
        m.rested(Vec::new(), Some(&[CANCEL]));
        assert_eq!(m.rests, [OK], "one drawn again rests no more");
        m.rested(vec![CANCEL], None);
        assert_eq!(m.rests, [CANCEL], "a whole frame says all");
    }

    #[test]
    fn a_blink_keeps_moving_parts_in_step() {
        let caret = Rect::new(40, 10, 3, 14);
        let mut m = SlotMotion::default();
        let blink = Some(Only::Rects(std::slice::from_ref(&caret)));
        let start = |m: &SlotMotion, keeps| m.start(true, keeps, blink, &Drawn::default(), SIZE);
        assert_eq!(start(&m, false), FrameStart::Redraw(vec![caret]));
        let ask = FrameAsk {
            after: Duration::from_millis(100),
            rects: vec![OK],
        };
        m.drawn(Some(ask), Instant::now());
        let both = caret.join(&OK);
        assert_eq!(start(&m, false), FrameStart::Redraw(vec![both]));
        assert_eq!(start(&m, true), FrameStart::Keep);

        let mut b = SlotBlink::default();
        assert_eq!((b.area(), b.caret()), (None, None), "nothing drawn yet");
        b.drawn(Some(caret), true);
        assert_eq!((b.area(), b.caret()), (Some(caret), Some(caret)));
        b.heard();
        b.drawn(Some(caret), false);
        assert_eq!(b.area(), None, "a frame for moving parts drew nothing else");
        b.drawn(None, true);
        assert_eq!((b.area(), b.caret()), (None, None), "no caret reported");
    }
}
