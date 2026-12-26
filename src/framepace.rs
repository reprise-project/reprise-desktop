//! Frame pacing. A screen renders only when something on it changed; its clients still get their
//! frame callbacks at the refresh rate, from a timer.
//!
//! A timer that comes due after a commit asked for a frame sends nothing: that frame sends every
//! callback, so no client gets one for content not yet shown. A frame that is not shown sends no
//! presentation feedback.

use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Done {
    Now,
    After(Duration),
}

/// Timers tick in whole milliseconds.
const SLACK: Duration = Duration::from_millis(1);

/// When the clients get their frame callbacks. `since`: the time since the last ones. `after_flip`:
/// the frame after a page flip.
pub fn done(shown: bool, after_flip: bool, since: Option<Duration>, interval: Duration) -> Done {
    match since {
        Some(t) if !shown && !after_flip && t + SLACK < interval => Done::After(interval - t),
        _ => Done::Now,
    }
}

/// `refresh` in mHz; 60 Hz if none.
pub fn interval(refresh: i32) -> Duration {
    let mhz = if refresh > 0 { refresh as u64 } else { 60_000 };
    Duration::from_nanos(1_000_000_000_000 / mhz)
}

/// A shown frame is paced by its page flip; an empty one that `asked` for the next has none, so it
/// waits out the `interval` from its start `at`.
pub fn next_render(shown: bool, asked: bool, at: Instant, interval: Duration) -> Option<Instant> {
    (!shown && asked).then(|| at + interval)
}

pub fn render_wait(not_before: Option<Instant>, now: Instant) -> Option<Duration> {
    not_before.map(|t| t.saturating_duration_since(now)).filter(|d| !d.is_zero())
}

/// The wait before asking for a frame that must not start before `at`; None when the next render
/// comes after it. `pending`: that of a queued flip.
pub fn ask_at(
    at: Instant,
    now: Instant,
    flip: Option<Instant>,
    pending: bool,
    interval: Duration,
) -> Option<Duration> {
    let refresh_from = |t: Instant| match flip {
        Some(f) if t > f && !interval.is_zero() => {
            let n = (t - f).as_nanos().div_ceil(interval.as_nanos());
            f + interval * u32::try_from(n).unwrap_or(u32::MAX)
        }
        _ => t,
    };
    let next = if pending { refresh_from(now) } else { now };
    (at > next).then(|| refresh_from(at).saturating_duration_since(now))
}

/// When a frame queued now shows; `interval` away when no `flip` is known.
pub fn next_refresh(now: Instant, flip: Option<Instant>, interval: Duration) -> Instant {
    match flip {
        Some(f) if f <= now && !interval.is_zero() => {
            let n = (now - f).as_nanos() / interval.as_nanos() + 1;
            f + interval * u32::try_from(n).unwrap_or(u32::MAX)
        }
        _ => now + interval,
    }
}

/// For the frame that shows at the first refresh from `at` on: a quarter refresh after the one
/// before, clear of both.
pub fn start_for(at: Instant, flip: Option<Instant>, interval: Duration) -> Instant {
    let shows = match flip {
        Some(f) if at > f && !interval.is_zero() => {
            let n = (at - f).as_nanos().div_ceil(interval.as_nanos());
            f + interval * u32::try_from(n).unwrap_or(u32::MAX)
        }
        _ => at,
    };
    shows.checked_sub(interval * 3 / 4).unwrap_or(shows)
}

#[derive(Default)]
pub struct Pace {
    pub last_done: Option<Instant>,
    pub flipped: bool,
    pub not_before: Option<Instant>,
    /// Frames in a row that could not be drawn or that the kernel refused.
    lost: u32,
}

impl Pace {
    pub fn done(&mut self, shown: bool, now: Instant, interval: Duration) -> Done {
        let after_flip = std::mem::replace(&mut self.flipped, shown);
        done(shown, after_flip, self.last_done.map(|t| now.saturating_duration_since(t)), interval)
    }

    /// The next frame waits one `interval`, after more lost ones in a row 1, 2 and 4 s. True for
    /// the first of them.
    pub fn lost(&mut self, now: Instant, interval: Duration) -> bool {
        let wait = match self.lost {
            0 => interval,
            n => Duration::from_secs(1 << (n - 1).min(2)),
        };
        self.lost += 1;
        self.not_before = Some(now + wait);
        self.lost == 1
    }

    /// A frame was queued; returns how many were lost before it.
    pub fn recovered(&mut self) -> u32 {
        std::mem::take(&mut self.lost)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HZ60: Duration = Duration::from_nanos(16_666_666);

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn only_an_empty_frame_waits_out_the_refresh_interval() {
        for (what, shown, after_flip, since, want) in [
            ("a shown frame", true, false, Some(ms(2)), Done::Now),
            ("a shown frame after a flip", true, true, Some(ms(0)), Done::Now),
            ("the frame after a flip", false, true, Some(ms(9)), Done::Now),
            ("an empty frame", false, false, Some(ms(2)), Done::After(HZ60 - ms(2))),
            ("an empty frame at once", false, false, Some(ms(0)), Done::After(HZ60)),
            ("a full interval later", false, false, Some(ms(17)), Done::Now),
            ("within the slack", false, false, Some(ms(16)), Done::Now),
            ("the first frame", false, false, None, Done::Now),
        ] {
            assert_eq!(done(shown, after_flip, since, HZ60), want, "{what}");
        }
    }

    #[test]
    fn the_interval_follows_the_refresh() {
        assert_eq!(interval(60_000), HZ60);
        assert_eq!(interval(144_000), Duration::from_nanos(6_944_444));
        assert_eq!(interval(0), HZ60, "a screen without a refresh");
    }

    #[test]
    fn an_empty_render_that_asks_again_holds_the_next_a_refresh() {
        let t = Instant::now();
        assert_eq!(next_render(false, true, t, HZ60), Some(t + HZ60));
        assert_eq!(next_render(true, true, t, HZ60), None, "the flip paces it");
        assert_eq!(
            next_render(false, false, t, HZ60),
            None,
            "nothing asked: the animation is over"
        );
    }

    #[test]
    fn a_lost_frame_is_drawn_again_later_after_each_in_a_row() {
        let t = Instant::now();
        let mut p = Pace::default();
        let lose = |p: &mut Pace| (p.lost(t, HZ60), p.not_before.map(|at| at - t));
        assert_eq!(lose(&mut p), (true, Some(HZ60)));
        for wait in [1000, 2000, 4000, 4000] {
            assert_eq!(lose(&mut p), (false, Some(ms(wait))), "told once");
        }
        assert_eq!(p.recovered(), 5);
        assert_eq!(lose(&mut p), (true, Some(HZ60)), "it starts over");
    }

    #[test]
    fn a_held_render_waits_only_what_is_left_of_the_refresh() {
        let t = Instant::now();
        let held = next_render(false, true, t, HZ60);
        assert_eq!(render_wait(held, t + ms(5)), Some(HZ60 - ms(5)));
        assert_eq!(render_wait(held, t + HZ60), None);
        assert_eq!(render_wait(held, t + ms(40)), None);
        assert_eq!(render_wait(None, t), None);
    }

    #[test]
    fn a_frame_due_by_the_next_render_is_asked_for_now() {
        let flip = Instant::now();
        let now = flip + ms(1);
        assert_eq!(ask_at(now, now, Some(flip), false, HZ60), None, "due now");
        assert_eq!(
            ask_at(flip + ms(12), now, Some(flip), true, HZ60),
            None,
            "the pending flip comes after it"
        );
        assert_eq!(ask_at(flip, now, None, false, HZ60), None, "already past");
    }

    #[test]
    fn a_later_frame_waits_for_the_first_refresh_from_it() {
        let flip = Instant::now();
        let now = flip + ms(1);
        assert_eq!(
            ask_at(flip + ms(20), now, Some(flip), true, HZ60),
            Some(2 * HZ60 - ms(1)),
            "past the pending flip: the refresh after"
        );
        assert_eq!(
            ask_at(flip + ms(5), now, Some(flip), false, HZ60),
            Some(HZ60 - ms(1)),
            "nothing pending: still at a refresh"
        );
        assert_eq!(
            ask_at(flip + 2 * HZ60, now, Some(flip), false, HZ60),
            Some(2 * HZ60 - ms(1)),
            "a refresh itself"
        );
        assert_eq!(
            ask_at(now + ms(5), now, None, false, HZ60),
            Some(ms(5)),
            "no flip seen: at the time itself"
        );
    }

    #[test]
    fn only_the_frame_right_after_a_shown_one_follows_a_flip() {
        let mut pace = Pace::default();
        let t = Instant::now();
        pace.last_done = Some(t);
        assert_eq!(pace.done(true, t, HZ60), Done::Now);
        assert_eq!(pace.done(false, t + ms(5), HZ60), Done::Now, "after the flip");
        assert_eq!(
            pace.done(false, t + ms(5), HZ60),
            Done::After(HZ60 - ms(5)),
            "the next empty frame waits"
        );
    }

    #[test]
    fn a_frame_queued_now_shows_at_the_next_refresh_after_the_last_flip() {
        let flip = Instant::now();
        assert_eq!(next_refresh(flip + ms(2), Some(flip), HZ60), flip + HZ60);
        assert_eq!(
            next_refresh(flip + HZ60 + ms(1), Some(flip), HZ60),
            flip + 2 * HZ60,
            "a refresh passed without a flip"
        );
        assert_eq!(next_refresh(flip, Some(flip), HZ60), flip + HZ60, "at the flip itself");
        assert_eq!(next_refresh(flip, None, HZ60), flip + HZ60, "no flip seen");
    }

    #[test]
    fn a_frame_for_a_time_starts_a_quarter_refresh_after_the_refresh_before_it_shows() {
        let flip = Instant::now();
        let start = |shows: Instant| shows - HZ60 * 3 / 4;
        assert_eq!(
            start_for(flip + HZ60 * 2 - ms(1), Some(flip), HZ60),
            start(flip + HZ60 * 2),
            "a time just before a refresh shows at it"
        );
        assert_eq!(
            start_for(flip + HZ60 + ms(1), Some(flip), HZ60),
            start(flip + HZ60 * 2),
            "a time just after a refresh shows at the next"
        );
        assert_eq!(start_for(flip + HZ60, None, HZ60), start(flip + HZ60), "no flip seen");
    }
}
