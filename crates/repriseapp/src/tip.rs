//! A pointer resting on something whose tip comes up after a delay, with the window ticking
//! (`Reply::tick`) until it does.

use std::cell::Cell;
use std::time::{Duration, Instant};

use reprisekit::controls::tooltip::SHOW_MS;

use crate::Reply;

/// How long a tip stays up.
pub(crate) const STAY: Duration = Duration::from_secs(5);

thread_local! {
    static ENTERED: Cell<bool> = const { Cell::new(false) };
    static CAME_UP: Cell<bool> = const { Cell::new(false) };
}

/// A tip came up in the event just handled: its window gets a tick [`STAY`] later.
pub(crate) fn take_came_up() -> bool {
    CAME_UP.take()
}

/// The pointer came into a window (`true`) or moved in it. An enter alone starts no tip: the
/// window may have opened under a pointer that rests.
pub(crate) fn pointer_entered(entered: bool) {
    ENTERED.set(entered);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rest<K> {
    pub on: K,
    pub at: (i32, i32),
    pub since: Instant,
}

impl<K: Copy + PartialEq> Rest<K> {
    /// `on` is None over nothing with a tip. The rest is kept while the tip for that same `on` is
    /// `up`, else started again.
    pub fn moved(
        rest: Option<Rest<K>>,
        on: Option<K>,
        at: (i32, i32),
        up: bool,
        now: Instant,
    ) -> Option<Rest<K>> {
        let on = on.filter(|_| !ENTERED.get())?;
        match rest {
            Some(r) if r.on == on && up => Some(r),
            _ => Some(Rest { on, at, since: now }),
        }
    }

    pub fn due(&self, now: Instant, delay: Duration) -> bool {
        now.duration_since(self.since) >= delay
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tip {
    Waits,
    Up,
    /// Its time ran out or its thing was pressed: none until the pointer was elsewhere.
    Over,
}

/// The tips of a window's things, told apart by `K`.
#[derive(Clone, Copy, Debug)]
pub struct Tips<K>(Option<(Rest<K>, Tip)>);

impl<K> Default for Tips<K> {
    fn default() -> Tips<K> {
        Tips(None)
    }
}

impl<K: Copy + PartialEq> Tips<K> {
    /// `on` is None over nothing with a tip. Whether a shown tip went, and whether one waits on
    /// ticks.
    pub fn moved(&mut self, on: Option<K>, at: (i32, i32)) -> (bool, bool) {
        let up = self.shown().is_some();
        let on = on.filter(|_| !ENTERED.get());
        self.0 = on.map(|on| match self.0 {
            Some((r, Tip::Waits)) if r.on == on => (Rest { at, ..r }, Tip::Waits),
            Some(kept) if kept.0.on == on => kept,
            _ => (Rest { on, at, since: Instant::now() }, Tip::Waits),
        });
        (up && self.shown().is_none(), matches!(self.0, Some((_, Tip::Waits))))
    }

    /// Whether a shown tip went.
    pub fn pressed(&mut self) -> bool {
        let up = self.shown().is_some();
        if let Some((_, tip)) = &mut self.0 {
            *tip = Tip::Over;
        }
        up
    }

    /// [`Tips::pressed`], but the next motion waits afresh: the pointer left, or a key.
    pub fn left(&mut self) -> bool {
        std::mem::take(self).shown().is_some()
    }

    pub fn tick(&mut self) -> Reply {
        let now = Instant::now();
        let Some((rest, tip)) = &mut self.0 else {
            return Reply::none();
        };
        match tip {
            Tip::Waits if rest.due(now, Duration::from_millis(SHOW_MS.into())) => {
                (*tip, rest.since) = (Tip::Up, now);
                CAME_UP.set(true);
                Reply::redraw()
            }
            Tip::Waits => Reply { tick: true, ..Reply::none() },
            Tip::Up if rest.due(now, STAY) => {
                *tip = Tip::Over;
                Reply::redraw()
            }
            Tip::Up | Tip::Over => Reply::none(),
        }
    }

    /// The tip that is up, and where the pointer rested.
    pub fn shown(&self) -> Option<(K, (i32, i32))> {
        self.0.filter(|(_, tip)| *tip == Tip::Up).map(|(r, _)| (r.on, r.at))
    }

    /// The thing whose tip waits or is up, and where the pointer rests on it.
    pub fn rest(&self) -> Option<(K, (i32, i32))> {
        self.0.filter(|(_, tip)| *tip != Tip::Over).map(|(r, _)| (r.on, r.at))
    }

    /// For tests: as if `by` had gone by since.
    pub fn age(&mut self, by: Duration) {
        if let Some((rest, _)) = &mut self.0 {
            rest.since -= by;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tip_comes_after_a_rest_goes_after_its_time_and_comes_again_only_from_elsewhere() {
        const WAIT: Duration = Duration::from_millis(SHOW_MS as u64);
        pointer_entered(false);
        let mut t = Tips::default();
        assert_eq!(t.moved(Some(1), (5, 5)), (false, true));
        t.age(WAIT / 2);
        assert!(t.tick().tick, "too early");
        assert_eq!(t.moved(Some(1), (6, 5)), (false, true));
        t.age(WAIT / 2);
        assert!(t.tick().redraw, "a small move does not start the wait again");
        assert_eq!(t.shown(), Some((1, (6, 5))));
        assert!(take_came_up() && !t.tick().tick);
        assert_eq!(t.moved(Some(1), (7, 5)), (false, false));
        assert_eq!(t.shown(), Some((1, (6, 5))), "it stays where it came up");
        t.age(STAY);
        assert!(t.tick().redraw && t.shown().is_none());
        assert_eq!(t.moved(Some(1), (8, 5)), (false, false), "over");
        for ends in [Tips::pressed, Tips::left] {
            t.moved(Some(2), (9, 9));
            t.moved(Some(1), (5, 5));
            t.age(WAIT);
            t.tick();
            assert!(ends(&mut t) && t.shown().is_none());
        }
        assert_eq!(t.moved(Some(1), (5, 5)), (false, true), "after a key or from outside");
        t.pressed();
        assert_eq!(t.moved(Some(1), (6, 5)), (false, false), "pressed");
        pointer_entered(true);
        assert_eq!(t.moved(Some(2), (9, 9)), (false, false), "the window opened under it");
    }

    #[test]
    fn a_rest_starts_on_a_motion_and_restarts_on_each_until_its_tip_is_up() {
        let t0 = Instant::now();
        let t1 = t0 + Duration::from_millis(100);
        pointer_entered(true);
        assert_eq!(Rest::moved(None, Some(1), (5, 5), false, t0), None);
        pointer_entered(false);
        let first = Rest::moved(None, Some(1), (5, 5), false, t0).unwrap();
        let again = Rest::moved(Some(first), Some(1), (6, 5), false, t1).unwrap();
        assert_eq!((again.since, again.at), (t1, (6, 5)), "not up yet: the wait starts over");
        let up = Rest::moved(Some(first), Some(1), (6, 5), true, t1).unwrap();
        assert_eq!(up, first, "up: the tip stays where it came up");
        let other = Rest::moved(Some(first), Some(2), (9, 9), true, t1).unwrap();
        assert_eq!((other.on, other.since), (2, t1), "another target waits afresh");
        assert_eq!(Rest::moved(Some(first), None, (0, 0), true, t1), None);
        assert!(!first.due(t1, Duration::from_millis(600)));
        assert!(first.due(t0 + Duration::from_millis(600), Duration::from_millis(600)));
    }
}
