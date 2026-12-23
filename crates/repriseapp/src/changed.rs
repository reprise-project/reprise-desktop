//! The parts of a window its program says changed ([`Reply::changed`](crate::Reply::changed)):
//! they add up until the window's next frame, which draws them alone over the last frame's
//! pixels ([`motion::paint`](crate::motion::paint)).

use reprisekit::raster::Rect;

/// What one more pass of a program's draw costs, in the px (logical) of a list it could paint
/// meanwhile: the walk over a window whose parts all lie outside the clip. A folder window
/// 1900x1000 large walks in the time of 7000 px in Details, 10000 over icons and 40000 over
/// icons at scale 2.
const PASS: i64 = 20_000;

/// Passes one frame draws at most: its nearest areas join.
const PASSES: usize = 4;

/// Past this many rects the two cheapest to draw as one join.
const MOST: usize = 16;

/// What a window's next frame has to show.
#[derive(Debug, PartialEq)]
pub(crate) enum Due {
    Whole,
    Rects(Vec<Rect>),
}

/// What changed in a window since its last frame, when no plain redraw asks for all of it.
#[derive(Debug, Default)]
pub(crate) struct SlotChanged {
    rects: Vec<Rect>,
    /// The program heard something and did not say what it changed: the next frame is whole.
    doubt: bool,
    /// `doubt` before the event the program is answering.
    before: bool,
}

impl SlotChanged {
    /// The program is about to hear an event. Pointer motion and ticks are `quiet`: an answer
    /// that asks for nothing changed nothing. Other events often change what only the next
    /// frame shows.
    pub(crate) fn heard(&mut self, quiet: bool) {
        self.before = self.doubt;
        self.doubt |= !quiet;
    }

    /// The answer to what the program heard last named all that changed.
    pub(crate) fn named(&mut self) {
        self.doubt = self.before;
    }

    pub(crate) fn add(&mut self, rects: impl IntoIterator<Item = Rect>) {
        for r in rects {
            if r.is_empty() || self.rects.iter().any(|o| o.join(&r) == *o) {
                continue;
            }
            self.rects.retain(|o| o.join(&r) != r);
            self.rects.push(r);
            if self.rects.len() > MOST {
                join_cheapest(&mut self.rects, i64::MAX);
            }
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.rects.is_empty()
    }

    /// Whether the program may have changed something it did not name.
    pub(crate) fn doubts(&self) -> bool {
        self.doubt
    }

    /// Takes the rects for a frame; `None` when it has to be whole.
    fn take(&mut self) -> Option<Vec<Rect>> {
        let rects = std::mem::take(&mut self.rects);
        (!self.doubt && !rects.is_empty()).then_some(rects)
    }

    /// Takes all the window owes its next frame: the rects, or the whole of it when a plain redraw
    /// left it `dirty`.
    pub(crate) fn due(&mut self, dirty: &mut bool) -> Due {
        let rects = self.take();
        match std::mem::take(dirty) {
            true => Due::Whole,
            false => rects.map_or(Due::Whole, Due::Rects),
        }
    }

    /// A frame showed all that changed.
    pub(crate) fn drawn(&mut self) {
        *self = SlotChanged::default();
    }
}

/// The areas a frame that shows `rects` anew draws in a window `size` large, one pass of the
/// program's draw for each; none when a whole frame costs no more, or nothing in the window
/// changed.
pub(crate) fn areas(rects: impl IntoIterator<Item = Rect>, size: (i32, i32)) -> Vec<Rect> {
    let window = Rect::new(0, 0, size.0, size.1);
    let mut areas: Vec<Rect> = (rects.into_iter())
        .map(|r| r.intersect(&window))
        .filter(|r| !r.is_empty())
        .collect();
    while join_cheapest(&mut areas, PASS)
        || (areas.len() > PASSES && join_cheapest(&mut areas, i64::MAX))
    {}
    let passes = areas.len().saturating_sub(1) as i64;
    if areas.iter().map(area).sum::<i64>() + passes * PASS >= area(&window) {
        areas.clear();
    }
    areas
}

fn area(r: &Rect) -> i64 {
    i64::from(r.width) * i64::from(r.height)
}

/// Joins the two of `rects` whose join paints the fewest px more than they do apart, if that is
/// at most `most`; whether it did.
fn join_cheapest(rects: &mut Vec<Rect>, most: i64) -> bool {
    let pairs = (0..rects.len()).flat_map(|b| (0..b).map(move |a| (a, b)));
    let more = |(a, b): (usize, usize)| {
        let (a, b) = (&rects[a], &rects[b]);
        area(&a.join(b)) - area(a) - area(b)
    };
    let Some((_, (a, b))) = pairs.map(|p| (more(p), p)).min().filter(|m| m.0 <= most) else {
        return false;
    };
    let gone = rects.swap_remove(b);
    rects[a] = rects[a].join(&gone);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOW: (i32, i32) = (1000, 800);
    const ROW: Rect = Rect::new(200, 100, 700, 18);

    fn below(r: Rect, dy: i32) -> Rect {
        Rect::new(r.x, r.y + dy, r.width, r.height)
    }

    #[test]
    fn neighbours_draw_in_one_pass_and_rects_far_apart_in_two() {
        let next = below(ROW, 17);
        assert_eq!(areas([ROW, next], WINDOW), vec![ROW.join(&next)]);
        let far = below(ROW, 500);
        assert_eq!(areas([ROW, far], WINDOW), vec![ROW, far]);
        assert_eq!(areas([ROW, far, next], WINDOW).len(), 2);
    }

    #[test]
    fn a_frame_whose_areas_cost_the_window_is_whole() {
        let most = Rect::new(0, 0, 1000, 799);
        assert_eq!(areas([most], WINDOW), vec![most]);
        assert!(areas([Rect::new(-5, -5, 2000, 2000)], WINDOW).is_empty());
        assert!(areas([Rect::new(0, 900, 50, 50)], WINDOW).is_empty());
        assert!(areas([], WINDOW).is_empty());
        let (top, low) = (Rect::new(0, 0, 1000, 395), Rect::new(0, 405, 1000, 395));
        assert!(
            areas([top, low], WINDOW).is_empty(),
            "the join is the window"
        );
    }

    #[test]
    fn a_frame_takes_at_most_four_passes() {
        let parts: Vec<Rect> = (0..9)
            .map(|i| Rect::new(i * 200, i * 100, 20, 20))
            .collect();
        let areas = areas(parts.iter().copied(), (1900, 1000));
        assert!((1..=4).contains(&areas.len()), "{areas:?}");
        assert!((parts.iter()).all(|p| areas.iter().any(|a| a.intersect(p) == *p)));
    }

    #[test]
    fn rects_add_up_until_a_frame_and_stay_few() {
        let mut c = SlotChanged::default();
        assert_eq!(c.take(), None);
        c.add([ROW, Rect::default(), Rect::new(210, 105, 20, 5)]);
        assert_eq!(c.take(), Some(vec![ROW]), "a rect inside another adds none");
        c.add([Rect::new(210, 105, 20, 5), ROW]);
        assert_eq!(c.take(), Some(vec![ROW]));
        assert!(c.is_empty());

        let many: Vec<Rect> = (0..60).map(|i| Rect::new(i * 15, i * 12, 8, 8)).collect();
        c.add(many.iter().copied());
        let rects = c.take().expect("named rects");
        assert!(rects.len() <= MOST);
        assert!(many.iter().all(|m| rects.iter().any(|r| r.join(m) == *r)));
    }

    #[test]
    fn an_event_that_named_nothing_makes_the_next_frame_whole() {
        let mut c = SlotChanged::default();
        c.heard(true);
        c.add([ROW]);
        assert_eq!(c.take(), Some(vec![ROW]), "pointer motion is believed");

        c.heard(false);
        c.heard(true);
        c.named();
        c.add([ROW]);
        assert_eq!(
            c.take(),
            None,
            "a named answer does not speak for an earlier one"
        );
        c.drawn();

        c.heard(false);
        c.named();
        c.add([ROW]);
        assert_eq!(c.take(), Some(vec![ROW]), "a key's answer named its rects");
    }
}
