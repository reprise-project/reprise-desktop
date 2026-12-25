//! Caps how often client content and desktop water re-blur glass (`[glass] blur_rate`). Frames
//! asked for only by client commits, water steps, the pointer and the cursor reuse the last blur
//! until the cap is up; any other ask blurs at once.

use std::time::Duration;

use smithay::output::Output;

use crate::backend::Ask;
use crate::compositor::State;

/// The least time between two blurs. Frames start on refreshes with some jitter, so one up to a
/// quarter `interval` early counts as on time.
pub fn cap(rate: u16, interval: Duration) -> Option<Duration> {
    (rate > 0).then(|| (Duration::from_secs(1) / u32::from(rate)).saturating_sub(interval / 4))
}

/// Whether glass keeps its blur: the frame is `content_only` and the last free blur `since` is
/// younger than `cap`. No cap never holds.
pub fn holds(content_only: bool, since: Option<Duration>, cap: Option<Duration>) -> bool {
    content_only && since.zip(cap).is_some_and(|(t, cap)| t < cap)
}

/// None while the water asks for frames, which re-blur once the cap is up; an extra frame would
/// hold the next water frame in turn.
pub fn catch_up(owed: Option<Duration>, water_moves: bool) -> Option<Duration> {
    owed.filter(|_| !water_moves)
}

impl State {
    /// After `wait`, asks a catch-up frame of the outputs whose glass still owes a blur
    /// (`GlassCtx::owes`). An armed timer keeps its wait.
    pub fn arm_catch_up(&mut self, output: &Output, wait: Duration) {
        if let Some((_, outputs)) = &mut self.owed_reblur {
            if !outputs.contains(output) {
                outputs.push(output.clone());
            }
            return;
        }
        let token = crate::timers::once(&self.handle, wait, |state| {
            let mut owed = state.owed_reblur.take().map(|(_, o)| o).unwrap_or_default();
            owed.retain(|o| state.glass.owes(o));
            crate::backend::schedule_on(state, &owed, Ask::CatchUp);
        });
        self.owed_reblur = Some((token, vec![output.clone()]));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CAP: Option<Duration> = Some(Duration::from_millis(33));
    const HZ60: Duration = Duration::from_nanos(16_666_667);

    fn ms(n: u64) -> Option<Duration> {
        Some(Duration::from_millis(n))
    }

    #[test]
    fn the_cap_is_a_second_over_the_rate_less_a_quarter_refresh_and_zero_caps_nothing() {
        assert_eq!(cap(30, HZ60), Some(Duration::from_nanos(29_166_667)));
        assert_eq!(cap(1, Duration::ZERO), Some(Duration::from_secs(1)));
        assert_eq!(cap(0, HZ60), None);
    }

    #[test]
    fn a_content_frame_keeps_the_blur_only_within_the_cap() {
        let at_30 = cap(30, HZ60);
        for (content_only, since, cap, kept) in [
            (true, ms(0), CAP, true),
            (true, ms(32), CAP, true),
            (true, ms(33), CAP, false),
            (true, Some(HZ60), at_30, true),
            // Two refreshes on, a little early.
            (true, Some(Duration::from_micros(33_100)), at_30, false),
            (true, None, CAP, false),
            (true, ms(0), None, false),
            (false, ms(1), CAP, false),
        ] {
            assert_eq!(holds(content_only, since, cap), kept, "{content_only} {since:?} {cap:?}");
        }
    }

    #[test]
    fn moving_water_catches_up_a_held_blur_and_still_water_arms_a_frame() {
        let held = Some(Duration::from_millis(12));
        assert_eq!(catch_up(held, true), None);
        assert_eq!(catch_up(held, false), held);
        assert_eq!(catch_up(None, false), None);
    }

    #[test]
    fn the_catch_up_timer_keeps_the_outputs_that_held_until_it_fires() {
        let mut h = crate::harness::Harness::new();
        let a = h.output("TEST-1", 1024, 768);
        let b = h.output("TEST-2", 1024, 768);
        let held =
            |h: &crate::harness::Harness| h.state.owed_reblur.as_ref().map(|(_, o)| o.clone());
        h.state.arm_catch_up(&a, Duration::from_millis(5));
        assert_eq!(held(&h), Some(vec![a.clone()]), "only the output that held");
        h.state.arm_catch_up(&a, Duration::from_millis(5));
        h.state.arm_catch_up(&b, Duration::from_millis(50));
        assert_eq!(held(&h), Some(vec![a, b]));
        h.run_for(30);
        assert_eq!(held(&h), None, "the first wait fired");
    }
}
