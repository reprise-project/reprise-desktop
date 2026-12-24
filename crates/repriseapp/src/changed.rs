//! The parts of a window its program says changed ([`Reply::changed`](crate::Reply::changed)):
//! they add up until the window's next frame, which draws them alone over the last frame's
//! pixels ([`motion::paint`](crate::motion::paint)).

use reprisekit::raster::{Rect, Scrolled};

/// What one more pass of a program's draw costs, in logical px of a list it could paint meanwhile:
/// a 1900x1000 folder window walks in the time of 7000 px (Details), 10000 over icons, 40000 over
/// icons at scale 2.
const PASS: i64 = 20_000;

/// Passes one frame draws at most: its nearest areas join.
const PASSES: usize = 4;

/// Past this many rects the two cheapest to draw as one join.
const MOST: usize = 16;

#[derive(Debug, PartialEq)]
pub(crate) enum Due {
    Whole,
    Rects(Vec<Rect>),
    /// These draw anew once the last frame's px moved.
    Scrolled(Scrolled, Vec<Rect>),
}

/// What changed in a window since its last frame, when no plain redraw asks for all of it.
#[derive(Debug, Default)]
pub(crate) struct SlotChanged {
    /// What moved. A px no rect holds shows what the last frame had where the move took it from.
    scrolled: Option<Scrolled>,
    rects: Vec<Rect>,
    /// The program heard something and did not say what it changed: the next frame is whole.
    doubt: bool,
    /// `doubt` before the event the program is answering.
    before: bool,
}

impl SlotChanged {
    /// Pointer motion and ticks are `quiet`: an answer that asks for nothing changed nothing. Other
    /// events often change what only the next frame shows.
    pub(crate) fn heard(&mut self, quiet: bool) {
        self.before = self.doubt;
        self.doubt |= !quiet;
    }

    /// The last answer named all that changed.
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

    /// The rects named before go along; those of the same event come after.
    pub(crate) fn scroll(&mut self, by: Scrolled) {
        let moved = match self.scrolled {
            Some(was) => was.then(by),
            None => Some(by),
        };
        self.doubt |= moved.is_none();
        self.scrolled = moved;
        let carried: Vec<Rect> = self.rects.iter().map(|r| by.carry(*r)).collect();
        self.add(carried);
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.rects.is_empty() && self.scrolled.is_none()
    }

    pub(crate) fn doubts(&self) -> bool {
        self.doubt
    }

    /// The whole window when a plain redraw left it `dirty`.
    pub(crate) fn due(&mut self, dirty: &mut bool) -> Due {
        let rects = std::mem::take(&mut self.rects);
        let scrolled = self.scrolled.take().filter(|s| (s.dx, s.dy) != (0, 0));
        if std::mem::take(dirty) || self.doubt || rects.is_empty() {
            return Due::Whole;
        }
        match scrolled {
            Some(by) => Due::Scrolled(by, rects),
            None => Due::Rects(rects),
        }
    }

    pub(crate) fn drawn(&mut self) {
        *self = SlotChanged::default();
    }
}

/// The areas a frame draws, one pass of the program's draw for each; none when a whole frame costs
/// no more, or nothing in the window changed.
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

/// Joins the pair whose join adds the fewest px, if that is at most `most`; whether it did.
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

    fn due(c: &mut SlotChanged) -> Due {
        c.due(&mut false)
    }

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
        assert_eq!(due(&mut c), Due::Whole);
        c.add([ROW, Rect::default(), Rect::new(210, 105, 20, 5)]);
        assert_eq!(
            due(&mut c),
            Due::Rects(vec![ROW]),
            "a rect inside another adds none"
        );
        c.add([Rect::new(210, 105, 20, 5), ROW]);
        assert_eq!(due(&mut c), Due::Rects(vec![ROW]));
        assert!(c.is_empty());

        let many: Vec<Rect> = (0..60).map(|i| Rect::new(i * 15, i * 12, 8, 8)).collect();
        c.add(many.iter().copied());
        let Due::Rects(rects) = due(&mut c) else {
            panic!("named rects");
        };
        assert!(rects.len() <= MOST);
        assert!(many.iter().all(|m| rects.iter().any(|r| r.join(m) == *r)));
    }

    #[test]
    fn a_scroll_takes_the_rects_named_before_it_along() {
        const LIST: Rect = Rect::new(200, 50, 700, 600);
        let by = |dy: i32| Scrolled {
            area: LIST,
            dx: 0,
            dy,
        };
        let strip = Rect::new(200, 632, 700, 18);
        let bar = Rect::new(900, 50, 17, 600);
        // What came in at the foot, moved up by a second step.
        let first = below(strip, -18);
        let cases = [
            (
                "a rect, then a scroll",
                vec![(None, ROW), (Some(-18), strip)],
                Some(-18),
                vec![ROW, below(ROW, -18), strip],
            ),
            (
                "a scroll, then a rect",
                vec![(Some(-18), strip), (None, ROW)],
                Some(-18),
                vec![strip, ROW],
            ),
            (
                "two scrolls",
                vec![(Some(-18), strip), (Some(-18), strip)],
                Some(-36),
                vec![strip, first],
            ),
            (
                "there and back",
                vec![(Some(-18), strip), (Some(18), bar)],
                None,
                vec![strip, bar],
            ),
            (
                "a rect outside",
                vec![(None, bar), (Some(-18), strip)],
                Some(-18),
                vec![bar, strip],
            ),
        ];
        for (what, events, moved, rects) in cases {
            let mut c = SlotChanged::default();
            for (dy, r) in events {
                c.heard(false);
                c.named();
                if let Some(dy) = dy {
                    c.scroll(by(dy));
                }
                c.add([r]);
            }
            let want = match moved {
                Some(dy) => Due::Scrolled(by(dy), rects),
                None => Due::Rects(rects),
            };
            assert!(!c.is_empty(), "{what}");
            assert_eq!(due(&mut c), want, "{what}");
        }

        let mut c = SlotChanged::default();
        c.scroll(by(-18));
        c.scroll(Scrolled {
            area: bar,
            ..by(-18)
        });
        c.add([strip, bar]);
        assert_eq!(due(&mut c), Due::Whole, "two areas");
    }

    #[test]
    fn an_event_that_named_nothing_makes_the_next_frame_whole() {
        let mut c = SlotChanged::default();
        c.heard(true);
        c.add([ROW]);
        assert_eq!(
            due(&mut c),
            Due::Rects(vec![ROW]),
            "pointer motion is believed"
        );

        c.heard(false);
        c.heard(true);
        c.named();
        c.add([ROW]);
        assert_eq!(
            due(&mut c),
            Due::Whole,
            "a named answer does not speak for an earlier one"
        );
        c.drawn();

        c.heard(false);
        c.named();
        c.add([ROW]);
        assert_eq!(
            due(&mut c),
            Due::Rects(vec![ROW]),
            "a key's answer named its rects"
        );
    }
}
