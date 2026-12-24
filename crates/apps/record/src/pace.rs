//! When frames reach the file, in ms from the movie's start: on a grid of `hz` slots a second
//! from the first frame. Each slot codes at most one picture at its own time, a change inside a
//! coded slot is held for the next. On a still screen the last picture is repeated, by a fixed
//! grid in every slot, else at [`STILL_HZ`] until the file has it.

/// The most times a second a still screen's picture is repeated: x264 gives out a picture once it has
/// 19 more, so it gives out the last change within 2.5 s. On the grid of a frame rate cap under
/// 16 it can be as few as 4.5, or the cap when that is less.
const STILL_HZ: u32 = 8;

/// What the pacer's next slot is wanted for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Want {
    /// A frame is held for it.
    Held,
    /// The last picture again, as the file does not have it yet.
    Repeat,
    /// Nothing: only a fixed grid fills it.
    Nothing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pace {
    /// Code the frame at this pts.
    Code(i64),
    /// Keep the frame for a later [`Pacer::tick`]; a newer one replaces it.
    Hold,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pacer {
    hz: u32,
    fixed: bool,
    /// The pts of the last picture coded, and in fixed mode its slot on the grid.
    last: Option<(i64, u64)>,
}

impl Pacer {
    /// At most one picture in each of `hz` slots a second; `fixed` codes every slot.
    pub fn new(hz: u32, fixed: bool) -> Pacer {
        Pacer {
            hz: hz.max(1),
            fixed,
            last: None,
        }
    }

    /// Forget what was coded, for a movie starting over at time 0.
    pub fn restart(&mut self) {
        self.last = None;
    }

    /// A frame that came at `at_ms`.
    pub fn frame(&mut self, at_ms: i64) -> Pace {
        let Some((_, slot)) = self.last else {
            self.last = Some((at_ms, 0));
            return Pace::Code(at_ms);
        };
        match self.due(at_ms, slot) {
            Some(due) => self.code(self.at(due), due),
            None => Pace::Hold,
        }
    }

    /// When the loop next wakes, in ms.
    pub fn wake(&self, want: Want) -> Option<i64> {
        let (_, slot) = self.last?;
        Some(self.at(slot + self.step(want)?))
    }

    /// The pts to code the held frame, or the last picture again, at by `now_ms`; None when
    /// nothing is due. The grid skips the slots a slow loop missed.
    pub fn tick(&mut self, now_ms: i64, want: Want) -> Option<i64> {
        let (_, slot) = self.last?;
        let step = self.step(want)?;
        let due = self.due(now_ms, slot).filter(|due| *due >= slot + step)?;
        let pts = self.at(due);
        self.last = Some((pts, due));
        Some(pts)
    }

    /// The next slot, for a frame still held when the recording stops.
    pub fn flush(&mut self) -> Option<i64> {
        let (_, slot) = self.last?;
        let pts = self.at(slot + 1);
        self.last = Some((pts, slot + 1));
        Some(pts)
    }

    /// Where a movie stopped at `now_ms` ends: the last slot on a fixed grid, else now, at least
    /// the next slot.
    pub fn end(&self, now_ms: i64) -> i64 {
        match self.last {
            None => now_ms,
            Some((last, _)) if self.fixed => last,
            Some((_, slot)) => now_ms.max(self.at(slot + 1)),
        }
    }

    /// Slots from the last one coded to the one coded for `want`.
    fn step(&self, want: Want) -> Option<u64> {
        match want {
            _ if self.fixed => Some(1),
            Want::Held => Some(1),
            Want::Repeat => Some(u64::from(self.hz.div_ceil(STILL_HZ))),
            Want::Nothing => None,
        }
    }

    fn code(&mut self, pts: i64, slot: u64) -> Pace {
        self.last = Some((pts, slot));
        Pace::Code(pts)
    }

    /// The latest slot after `slot` that `at_ms` has reached.
    fn due(&self, at_ms: i64, slot: u64) -> Option<u64> {
        let origin = self.origin(slot);
        let reached = ((at_ms - origin).max(0) as u64 * u64::from(self.hz) + 500) / 1000;
        let reached = match self.at(reached) > at_ms {
            true => reached.saturating_sub(1),
            false => reached,
        };
        (reached > slot).then_some(reached)
    }

    /// Slot `k`'s pts: `round(k * 1000 / hz)` from the grid's origin.
    fn at(&self, k: u64) -> i64 {
        let (_, slot) = self.last.unwrap_or_default();
        self.origin(slot) + offset(k, self.hz)
    }

    /// The grid's slot 0, from the last slot coded.
    fn origin(&self, slot: u64) -> i64 {
        let (last, _) = self.last.unwrap_or_default();
        last - offset(slot, self.hz)
    }
}

/// Slot `k`'s distance from the grid's origin.
fn offset(k: u64, hz: u32) -> i64 {
    ((k * 1000 + u64::from(hz) / 2) / u64::from(hz)) as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_inside_the_cap_is_held_not_coded() {
        let mut p = Pacer::new(30, false);
        assert_eq!(p.frame(0), Pace::Code(0));
        assert_eq!(p.frame(10), Pace::Hold);
        assert_eq!(p.wake(Want::Held), Some(33));
    }

    #[test]
    fn a_change_inside_the_cap_is_coded_at_the_next_slot() {
        let mut p = Pacer::new(30, false);
        p.frame(0);
        p.frame(10);
        assert_eq!(p.tick(32, Want::Held), None);
        assert_eq!(
            p.tick(33, Want::Held),
            Some(33),
            "the last change of a burst reaches the file"
        );
        assert_eq!(p.wake(Want::Nothing), None, "nothing more to code");
        assert_eq!(p.frame(66), Pace::Hold, "slot 1 is coded");
        assert_eq!(p.frame(70), Pace::Code(67), "at slot 2's time");
    }

    #[test]
    fn a_cap_under_the_refresh_codes_one_picture_a_slot() {
        let mut p = Pacer::new(144, false);
        let (mut coded, mut held) = (Vec::new(), Want::Nothing);
        for i in 0..330 {
            let t = (i * 1000 + 82) / 165;
            if let Some(due) = p.wake(held).filter(|&w| w <= t)
                && let Some(pts) = p.tick(due, held)
            {
                coded.push(pts);
            }
            held = match p.frame(t) {
                Pace::Code(pts) => {
                    coded.push(pts);
                    Want::Nothing
                }
                Pace::Hold => Want::Held,
            };
        }
        let first_second = coded.iter().filter(|&&pts| pts < 1000).count();
        assert_eq!(first_second, 144, "165 Hz arrivals at a 144 cap");
        assert!(coded.windows(2).all(|w| w[1] > w[0]));
    }

    #[test]
    fn a_still_screen_repeats_its_picture_and_a_change_right_after_takes_the_next_slot() {
        let mut p = Pacer::new(60, false);
        assert_eq!(p.wake(Want::Repeat), None, "nothing to repeat yet");
        p.frame(0);
        assert_eq!(p.tick(132, Want::Repeat), None);
        assert_eq!(p.tick(133, Want::Repeat), Some(133));
        assert_eq!(p.wake(Want::Repeat), Some(267));
        assert_eq!(p.frame(134), Pace::Hold, "the slot has its picture");
        assert_eq!(p.wake(Want::Held), Some(150));
        assert_eq!(p.tick(150, Want::Held), Some(150));
        assert_eq!(
            p.tick(1000, Want::Repeat),
            Some(1000),
            "missed repeats are skipped"
        );
        for hz in [1, 5] {
            let mut capped = Pacer::new(hz, false);
            capped.frame(0);
            let slot = 1000 / i64::from(hz);
            assert_eq!(capped.wake(Want::Repeat), Some(slot), "never above the cap");
        }
    }

    #[test]
    fn the_fixed_rate_repeats_the_last_picture_on_a_still_screen() {
        let mut p = Pacer::new(30, true);
        assert_eq!(p.frame(0), Pace::Code(0));
        let repeats: Vec<i64> = [33, 67, 100]
            .iter()
            .filter_map(|&t| p.tick(t, Want::Nothing))
            .collect();
        assert_eq!(repeats, [33, 67, 100]);
        assert_eq!(p.wake(Want::Nothing), Some(133));
    }

    #[test]
    fn the_fixed_rate_codes_a_new_frame_on_its_slot_and_each_slot_once() {
        let mut p = Pacer::new(30, true);
        p.frame(0);
        assert_eq!(p.frame(20), Pace::Hold);
        assert_eq!(p.tick(32, Want::Held), None);
        assert_eq!(p.tick(33, Want::Held), Some(33));
        assert_eq!(p.tick(40, Want::Nothing), None, "slot 1 is coded");
        assert_eq!(p.frame(70), Pace::Code(67), "on slot 2");
        assert_eq!(p.tick(70, Want::Nothing), None);
        assert_eq!(
            p.tick(240, Want::Nothing),
            Some(233),
            "missed slots are skipped"
        );
        assert_eq!(p.wake(Want::Nothing), Some(267));
    }

    #[test]
    fn a_frame_held_at_the_stop_takes_the_next_slot_and_the_movie_ends_a_slot_later() {
        let mut p = Pacer::new(15, false);
        p.frame(0);
        p.frame(20);
        assert_eq!(p.flush(), Some(67));
        assert_eq!(p.end(70), 133, "the end in a slot of its own");
        assert_eq!(p.end(500), 500);
        let mut fixed = Pacer::new(10, true);
        fixed.frame(0);
        fixed.tick(100, Want::Nothing);
        assert_eq!(fixed.end(150), 100, "the last slot");
        assert_eq!(fixed.flush(), Some(200));
    }

    #[test]
    fn a_restart_codes_the_next_frame_at_once() {
        let mut p = Pacer::new(30, true);
        p.frame(0);
        p.restart();
        assert_eq!(p.frame(0), Pace::Code(0));
        assert_eq!(p.wake(Want::Nothing), Some(33));
    }
}
