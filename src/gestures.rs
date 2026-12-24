//! The touchpad swipes the compositor keeps (`[gestures]`); other finger counts, pinches and holds
//! go to the client under the pointer.
//!
//! A swipe locks to an axis once it has travelled [`LOCK`]. On lift it commits past `commit_at`
//! percent of `distance`, or on a flick the way it went; a flick back never commits, and a
//! cancelled swipe springs back.
//!
//! The units are libinput's: pixels at 1000 dpi, accelerated, and slowed to about 0.3 of that on a
//! touchpad.

use crate::config::GesturesConfig;

/// A swipe then takes the axis it went further along.
pub const LOCK: f64 = 12.0;
/// The span a flick's speed is taken over.
pub const FLICK_MS: u64 = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    /// Positive toward the next desktop: the fingers move right, or left under natural scrolling.
    Horizontal,
    Vertical,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tracker {
    tuning: GesturesConfig,
    natural: bool,
    dx: f64,
    dy: f64,
    axis: Option<Axis>,
    recent: Vec<(u64, f64)>,
    locked_at: u64,
}

impl Tracker {
    /// `natural`: the touchpad's `natural_scroll`.
    pub fn new(tuning: GesturesConfig, natural: bool) -> Self {
        Tracker {
            tuning,
            natural,
            ..Tracker::default()
        }
    }

    fn along(&self, axis: Axis, dx: f64, dy: f64) -> f64 {
        match axis {
            Axis::Horizontal if self.natural => -dx,
            Axis::Horizontal => dx,
            Axis::Vertical => -dy,
        }
    }

    /// None while no axis is picked.
    pub fn update(&mut self, dx: f64, dy: f64, ms: u64) -> Option<(Axis, f64)> {
        self.dx += dx;
        self.dy += dy;
        if self.axis.is_none() && self.dx.hypot(self.dy) >= LOCK {
            self.axis = Some(if self.dx.abs() >= self.dy.abs() {
                Axis::Horizontal
            } else {
                Axis::Vertical
            });
            self.locked_at = ms;
        }
        let axis = self.axis?;
        let along = self.along(axis, dx, dy);
        self.recent.push((ms, along));
        self.recent.retain(|&(t, _)| t + FLICK_MS >= ms && t <= ms);
        self.progress()
    }

    /// The travel over `distance`, signed as [`Axis`] says, not clamped.
    pub fn progress(&self) -> Option<(Axis, f64)> {
        let axis = self.axis?;
        let travel = self.along(axis, self.dx, self.dy);
        Some((axis, travel / f64::from(self.tuning.distance)))
    }

    /// In the progress's sense, over the last [`FLICK_MS`], or since the axis was picked if sooner.
    fn speed(&self, ms: u64) -> f64 {
        let moved: f64 = self
            .recent
            .iter()
            .filter(|&&(t, _)| t + FLICK_MS >= ms)
            .map(|&(_, d)| d)
            .sum();
        let span = ms.saturating_sub(self.locked_at).clamp(10, FLICK_MS);
        moved / span as f64
    }

    /// The axis, the progress and whether the swipe commits; None when no axis was picked.
    /// `cancelled`: libinput gave up.
    pub fn release(&self, ms: u64, cancelled: bool) -> Option<(Axis, f64, bool)> {
        let (axis, p) = self.progress()?;
        if cancelled || p == 0.0 {
            return Some((axis, p, false));
        }
        let v = self.speed(ms) * p.signum();
        let flick = f64::from(self.tuning.flick_speed) / 1000.0;
        let commit_at = f64::from(self.tuning.commit_at) / 100.0;
        let commit = if v <= -flick {
            false
        } else {
            v >= flick || p.abs() >= commit_at
        };
        Some((axis, p, commit))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DISTANCE: f64 = 400.0;
    const COMMIT_AT: f64 = 0.3;

    fn natural() -> Tracker {
        Tracker::new(GesturesConfig::default(), true)
    }

    fn swipe(steps: &[(f64, f64)]) -> Tracker {
        let mut t = natural();
        for (i, &(dx, dy)) in steps.iter().enumerate() {
            t.update(dx, dy, i as u64 * 10);
        }
        t
    }

    fn end(steps: &[(f64, f64)]) -> Option<(Axis, f64, bool)> {
        let t = swipe(steps);
        let ms = steps.len() as u64 * 10;
        t.release(ms, false)
    }

    #[test]
    fn the_axis_waits_for_the_lock_travel_and_then_stays() {
        let mut t = natural();
        assert_eq!(t.update(-5.0, 3.0, 0), None);
        assert_eq!(
            t.update(-8.0, 0.0, 10),
            Some((Axis::Horizontal, 13.0 / DISTANCE))
        );
        assert_eq!(
            t.update(0.0, -300.0, 20),
            Some((Axis::Horizontal, 13.0 / DISTANCE))
        );
        let mut t = natural();
        assert_eq!(
            t.update(4.0, -20.0, 0),
            Some((Axis::Vertical, 20.0 / DISTANCE))
        );
    }

    #[test]
    fn under_natural_scrolling_fingers_moving_left_head_for_the_next_desktop() {
        let t = swipe(&[(-200.0, 0.0)]);
        assert_eq!(t.progress(), Some((Axis::Horizontal, 0.5)));
        let t = swipe(&[(80.0, 0.0)]);
        assert_eq!(t.progress(), Some((Axis::Horizontal, -0.2)));
        let t = swipe(&[(0.0, 400.0)]);
        assert_eq!(t.progress(), Some((Axis::Vertical, -1.0)));
    }

    #[test]
    fn without_natural_scrolling_fingers_moving_right_head_for_the_next_desktop() {
        let mut t = Tracker::new(GesturesConfig::default(), false);
        for (i, step) in [(8.0, 0.0); 10].into_iter().enumerate() {
            t.update(step.0, step.1, i as u64 * 10);
        }
        assert_eq!(t.progress(), Some((Axis::Horizontal, 0.2)));
        assert_eq!(t.release(100, false), Some((Axis::Horizontal, 0.2, true)));
        let mut t = Tracker::new(GesturesConfig::default(), false);
        t.update(-200.0, 0.0, 0);
        assert_eq!(t.progress(), Some((Axis::Horizontal, -0.5)));
        let mut t = Tracker::new(GesturesConfig::default(), false);
        t.update(0.0, -400.0, 0);
        assert_eq!(
            t.progress(),
            Some((Axis::Vertical, 1.0)),
            "up opens the overview either way"
        );
    }

    #[test]
    fn a_slow_swipe_commits_past_thirty_percent_and_springs_back_short_of_it() {
        let slow = |n: usize| {
            let mut steps = vec![(-4.0, 0.0); n];
            steps.extend(std::iter::repeat_n((0.0, 0.0), 11));
            steps
        };
        let (axis, p, commit) = end(&slow(32)).unwrap();
        assert_eq!(axis, Axis::Horizontal);
        assert!((p - 0.32).abs() < 1e-9);
        assert!(commit);
        assert_eq!(end(&slow(28)).map(|r| r.2), Some(false));
    }

    #[test]
    fn a_flick_commits_from_a_short_distance_and_a_flick_back_springs_back() {
        // 0.72 units per ms over the last 100 ms: past the flick speed, 20 % of the way.
        assert_eq!(end(&[(-8.0, 0.0); 10]), Some((Axis::Horizontal, 0.2, true)));
        // 0.2 units per ms, 5 % of the way.
        assert_eq!(end(&[(-2.0, 0.0); 10]).map(|r| r.2), Some(false));
        // Shorter than the window: 20 units in the 20 ms since the lock.
        assert_eq!(end(&[(-10.0, 0.0); 3]).map(|r| r.2), Some(true));
        let mut steps = vec![(-30.0, 0.0); 10];
        steps.extend([(8.0, 0.0); 10]);
        let (_, p, commit) = end(&steps).unwrap();
        assert!(p > COMMIT_AT);
        assert!(!commit, "a flick back springs back");
        assert_eq!(end(&[(0.0, -8.0); 10]), Some((Axis::Vertical, 0.2, true)));
    }

    #[test]
    fn the_flick_counts_only_the_last_hundred_milliseconds() {
        let mut t = natural();
        t.update(-80.0, 0.0, 0);
        assert_eq!(t.release(200, false), Some((Axis::Horizontal, 0.2, false)));
        assert_eq!(t.release(50, false).map(|r| r.2), Some(true));
    }

    #[test]
    fn the_tuning_sets_the_distance_the_commit_point_and_the_flick() {
        let tuned = |distance, commit_at, flick_speed| {
            Tracker::new(
                GesturesConfig {
                    distance,
                    commit_at,
                    flick_speed,
                    ..GesturesConfig::default()
                },
                true,
            )
        };
        let mut t = tuned(800, 30, 300);
        t.update(-200.0, 0.0, 0);
        assert_eq!(t.progress(), Some((Axis::Horizontal, 0.25)));
        assert_eq!(
            t.release(500, false).map(|r| r.2),
            Some(false),
            "short of 30 %"
        );
        let mut t = tuned(800, 20, 300);
        t.update(-200.0, 0.0, 0);
        assert_eq!(t.release(500, false).map(|r| r.2), Some(true), "past 20 %");
        // 0.2 units per ms: a flick only at 200 per second.
        let steps = [(-2.0, 0.0); 10];
        for (speed, commits) in [(300, false), (200, true)] {
            let mut t = tuned(400, 30, speed);
            for (i, &(dx, dy)) in steps.iter().enumerate() {
                t.update(dx, dy, i as u64 * 10);
            }
            assert_eq!(t.release(100, false).map(|r| r.2), Some(commits), "{speed}");
        }
    }

    #[test]
    fn a_cancelled_or_unlocked_swipe_does_nothing() {
        let t = swipe(&[(-320.0, 0.0)]);
        assert_eq!(t.release(10, true), Some((Axis::Horizontal, 0.8, false)));
        assert_eq!(swipe(&[(3.0, 3.0)]).release(10, false), None);
    }
}
