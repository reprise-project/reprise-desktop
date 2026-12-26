//! A touchpad whose swipes go through `State::process_input` like libinput's.

use smithay::backend::input::{
    Event, GestureBeginEvent, GestureEndEvent, GestureSwipeBeginEvent, GestureSwipeEndEvent,
    GestureSwipeUpdateEvent, InputEvent, InputTime,
};

use super::Harness;
use super::touchscreen::{TestDevice, TestInput};

/// Begin (`fingers`), update (`dx`, `dy`) or end, at `ms`.
pub struct Swipe {
    ms: u32,
    fingers: u32,
    dx: f64,
    dy: f64,
}

impl Event<TestInput> for Swipe {
    fn time(&self) -> InputTime {
        InputTime::from_millis(self.ms)
    }

    fn device(&self) -> TestDevice {
        TestDevice::Touchpad
    }
}

impl GestureBeginEvent<TestInput> for Swipe {
    fn fingers(&self) -> u32 {
        self.fingers
    }
}

impl GestureSwipeBeginEvent<TestInput> for Swipe {}

impl GestureSwipeUpdateEvent<TestInput> for Swipe {
    fn delta_x(&self) -> f64 {
        self.dx
    }

    fn delta_y(&self) -> f64 {
        self.dy
    }
}

impl GestureEndEvent<TestInput> for Swipe {
    fn cancelled(&self) -> bool {
        false
    }
}

impl GestureSwipeEndEvent<TestInput> for Swipe {}

impl Harness {
    /// Steps 10 ms apart, then lifted.
    pub fn swipe(&mut self, fingers: u32, steps: &[(f64, f64)]) {
        self.swipe_with(fingers, steps, |_| {});
    }

    /// `held` runs after the last step, before the fingers lift.
    pub fn swipe_with(
        &mut self,
        fingers: u32,
        steps: &[(f64, f64)],
        held: impl FnOnce(&mut Harness),
    ) {
        self.swipe_around(fingers, steps, held, &[]);
    }

    /// Moves on through `after` once `held` has run.
    pub fn swipe_around(
        &mut self,
        fingers: u32,
        before: &[(f64, f64)],
        held: impl FnOnce(&mut Harness),
        after: &[(f64, f64)],
    ) {
        let at = |i: usize, dx, dy| Swipe { ms: 1000 + 10 * i as u32, fingers, dx, dy };
        let begin = at(0, 0.0, 0.0);
        self.state.process_input::<TestInput>(InputEvent::GestureSwipeBegin { event: begin });
        let mut i = 0;
        let mut step = |h: &mut Harness, steps: &[(f64, f64)]| {
            for &(dx, dy) in steps {
                i += 1;
                let event = at(i, dx, dy);
                h.state.process_input::<TestInput>(InputEvent::GestureSwipeUpdate { event });
            }
        };
        step(self, before);
        held(self);
        step(self, after);
        let end = at(before.len() + after.len() + 1, 0.0, 0.0);
        self.state.process_input::<TestInput>(InputEvent::GestureSwipeEnd { event: end });
        self.dispatch();
    }
}
