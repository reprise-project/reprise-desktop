//! Window size arithmetic: clamps, bounds, minimums and what a configure leaves.

use crate::{App, MAIN};

/// The largest window side the host draws, in logical px. The shm
/// buffer's `h * w * 4` then stays within `i32` (2^30 at most).
pub(crate) const MAX_SIDE: i32 = 16384;

const _: () = assert!((MAX_SIDE as i64) * (MAX_SIDE as i64) * 4 <= i32::MAX as i64);

/// The smallest a resizable main window may be made, logical px.
pub const MIN_SIZE: (i32, i32) = (120, 60);

/// A window side from the compositor or the program, clamped into
/// `1..=MAX_SIDE` so the canvas and the shm buffer stay allocatable.
pub(crate) fn sane_side(v: i64) -> i32 {
    v.clamp(1, i64::from(MAX_SIDE)) as i32
}

pub(crate) fn sane_size((w, h): (i32, i32)) -> (i32, i32) {
    (sane_side(i64::from(w)), sane_side(i64::from(h)))
}

/// `size` held inside `bounds`, side by side.
pub(crate) fn bounded(size: (i32, i32), bounds: Option<(i32, i32)>) -> (i32, i32) {
    match bounds {
        Some((bw, bh)) => (size.0.min(bw), size.1.min(bh)),
        None => size,
    }
}

/// The size a window of `now` takes for limits `min` and `max`, and the size it was given that
/// `min` holds it above: a fixed window (`max`) its size; a resizable one at its program's pick
/// the size the program picks now (`natural`); any other the size the user or the compositor
/// gave it (`given`, else `now`). Each is no smaller than `min`, and a given size `min` outgrew
/// comes back once `min` drops.
pub(crate) fn regrown(
    now: (i32, i32),
    given: Option<(i32, i32)>,
    min: (i32, i32),
    max: Option<(i32, i32)>,
    natural: Option<(i32, i32)>,
) -> ((i32, i32), Option<(i32, i32)>) {
    let grown = |(w, h): (i32, i32)| (w.max(min.0), h.max(min.1));
    match (max, natural) {
        (Some(max), _) => (max, None),
        (None, Some(natural)) => (grown(natural), None),
        (None, None) => {
            let given = given.unwrap_or(now);
            let size = grown(given);
            (size, (size != given).then_some(given))
        }
    }
}

/// The size a window of `size` takes under new bounds `now`, side by side: a side `held` at its
/// program's pick takes the pick, any other keeps its length; either held inside `now`.
pub(crate) fn rebounded(
    size: (i32, i32),
    picked: (i32, i32),
    held: (bool, bool),
    now: Option<(i32, i32)>,
) -> (i32, i32) {
    let side = |v: i32, pick: i32, held: bool| if held { pick } else { v };
    bounded(
        (
            side(size.0, picked.0, held.0),
            side(size.1, picked.1, held.1),
        ),
        now,
    )
}

/// A side's [`Fit::held`] once its length and pick went from `was` to `now`, where `at` is the
/// pick held inside the bounds. Under the same pick, a length the bounds cut it to keeps `held`.
fn held_side(held: bool, was: (i32, i32), (len, pick): (i32, i32), at: i32) -> bool {
    match was.1 == pick && (was.0 == len || (len == at && at < pick)) {
        true => held,
        false => len == at,
    }
}

/// The main window's opening client size and its floor: a resizable window
/// opens no smaller than its minimum, whatever size the program kept.
pub(crate) fn opening_size(app: &dyn App) -> ((i32, i32), (i32, i32)) {
    let size = sane_size(app.initial_size());
    if app.fixed() {
        return (size, size);
    }
    let min = app.min_size(MAIN).map_or(MIN_SIZE, sane_size);
    ((size.0.max(min.0), size.1.max(min.1)), min)
}

/// The size a configure leaves a window at, and whether the program
/// still owns it. `asked` is what the configure asks per side (`None`
/// leaves that side to the window), `last` what the one before asked.
/// A size the program picked (`own`) stands against a configure that
/// repeats `last` outside a resize drag: that one is about the window's
/// state, and the compositor still has the old size in it. Any other
/// size asked for is the compositor's, or the user's, and wins.
pub(crate) fn configured_size(
    now: (i32, i32),
    asked: (Option<i32>, Option<i32>),
    last: (Option<i32>, Option<i32>),
    own: bool,
    resizing: bool,
) -> ((i32, i32), bool) {
    if own && asked == last && !resizing {
        return (now, true);
    }
    ((asked.0.unwrap_or(now.0), asked.1.unwrap_or(now.1)), false)
}

/// What a window's configures leave it at: its size, the program's pick, the compositor's
/// last bounds and asked size, whether the size is the program's (`own`), the size the
/// program last sized the window away from, until the next configure (`left`), the size the
/// user gave it that its minimum or the text size took it away from (`given`, see
/// [`Fit::refitted`]), which sides are at the pick (`held`), whether the last configure set a
/// state that sizes it (`stated`), and the text size it is laid out at (`text`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Fit {
    pub size: (i32, i32),
    pub picked: (i32, i32),
    pub bounds: Option<(i32, i32)>,
    pub asked: (Option<i32>, Option<i32>),
    pub own: bool,
    pub left: Option<(i32, i32)>,
    /// The size given and the text size (percent) it was given at.
    pub given: Option<((i32, i32), u32)>,
    /// Whether each side is its program's pick held inside the bounds. A side given another
    /// length stays off the pick while it keeps it, even once the bounds meet or cut it.
    pub held: (bool, bool),
    /// Maximized, fullscreen or tiled: a size such a configure gives, or the one that leaves the
    /// state gives back, is the state's, so it leaves [`Fit::held`] as it was.
    pub stated: bool,
    /// `[accessibility] text_size`, percent.
    pub text: u32,
}

impl Fit {
    /// The fit after a configure asking `asked` with `bounds`, in a sizing state if `stated`. For
    /// a floating window, a size that new bounds alone give ([`rebounded`]) is its own, so
    /// configures that repeat the old ask leave it. The first configure after the program sized
    /// the window may have been sent before the compositor saw that: unless `stated`, one asking
    /// `left`, or `left` held inside new bounds, leaves the window's own size too. Only a size
    /// the compositor gives drops `given`.
    pub(crate) fn configured(
        self,
        asked: (Option<i32>, Option<i32>),
        bounds: Option<(i32, i32)>,
        resizing: bool,
        stated: bool,
    ) -> Fit {
        let moved_bounds = bounds.is_some() && bounds != self.bounds;
        let stale = match (self.left, asked) {
            (Some(left), (Some(w), Some(h))) if !stated => {
                (w, h) == left || (moved_bounds && (w, h) == bounded(left, bounds))
            }
            _ => false,
        };
        let last = if stale { asked } else { self.asked };
        let (size, mut own) = configured_size(self.size, asked, last, self.own, resizing);
        let size = match moved_bounds && size == self.size && !stated {
            true => {
                let to = rebounded(size, self.picked, self.held, bounds);
                own |= to != size;
                to
            }
            false => size,
        };
        let bounds = bounds.or(self.bounds);
        let size = held_size(size, asked, bounds);
        let next = Fit {
            size,
            bounds,
            asked,
            own,
            left: None,
            given: self.given.filter(|_| own || size == self.size),
            stated,
            ..self
        };
        match stated || self.stated {
            true => next,
            false => self.holding(next),
        }
    }

    /// Whether the window is at its program's pick on both sides: neither the user nor the
    /// compositor sized it since. A program keeps only other sizes.
    pub(crate) fn at_pick(&self) -> bool {
        self.held == (true, true)
    }

    /// `next` with its [`Fit::held`] sides brought up to date ([`held_side`]).
    fn holding(self, next: Fit) -> Fit {
        let at = bounded(next.picked, next.bounds);
        let side = |held, i: fn((i32, i32)) -> i32| {
            let (was, now) = (
                (i(self.size), i(self.picked)),
                (i(next.size), i(next.picked)),
            );
            held_side(held, was, now, i(at))
        };
        Fit {
            held: (side(self.held.0, |v| v.0), side(self.held.1, |v| v.1)),
            ..next
        }
    }

    /// The fit after the program's limits `min` and `max`, its pick `natural` or the text size
    /// `text` changed: a fixed window takes its size; a resizable one still at its program's
    /// pick takes the size the program picks now, one the user sized the size they gave it
    /// ([`regrown`]); both at least `min`. At another text size than the one it was given at, a
    /// given size scales toward the program's pick ([`rescaled`]), as a frame the compositor
    /// keeps does for a window opening at another text size, and comes back with that text size.
    /// A scaled size is still the given one, even where it lands on the pick, so until it comes
    /// back no side is [`Fit::held`].
    /// A maximized, snapped or full-screen window keeps the compositor's size, at least `min`,
    /// until the text size changes.
    /// A new size is the program's own, sized away from the old one (`left`). A fixed window's
    /// pick is `natural` as asked, so bounds that grow give back what they cut.
    pub(crate) fn refitted(
        self,
        min: (i32, i32),
        max: Option<(i32, i32)>,
        natural: Option<(i32, i32)>,
        text: u32,
    ) -> Fit {
        let pick = natural;
        let zoned = self.stated && text == self.text;
        let natural = natural.filter(|_| self.at_pick() && !zoned);
        let (base, base_text) = self.given.unwrap_or((self.size, self.text));
        let (size, given) = match (max, natural, pick) {
            (None, None, Some(pick)) if base_text != text => {
                let to = rescaled(base, base_text, text, pick);
                let size = (to.0.max(min.0), to.1.max(min.1));
                (size, Some((base, base_text)))
            }
            _ => {
                let given_text = self.given.map_or(self.text, |g| g.1);
                let (size, given) = regrown(self.size, self.given.map(|g| g.0), min, max, natural);
                (size, given.map(|g| (g, given_text)))
            }
        };
        let size = bounded(size, self.bounds);
        let picked = match max {
            Some(_) => pick.unwrap_or(size),
            None => natural.unwrap_or(self.picked),
        };
        let fit = Fit {
            picked,
            given,
            text,
            ..self
        };
        let next = match size == self.size {
            true => fit,
            false => Fit {
                size,
                own: true,
                left: Some(self.size),
                ..fit
            },
        };
        match next.given.is_some_and(|g| g.1 != text) {
            true => Fit {
                held: (false, false),
                ..next
            },
            false => self.holding(next),
        }
    }
}

/// The size `base`, given at text size `from`, takes at text size `to`: the program's `pick`
/// held between `base` and `base` scaled by the ratio of the two, side by side.
pub(crate) fn rescaled(base: (i32, i32), from: u32, to: u32, pick: (i32, i32)) -> (i32, i32) {
    let side = |b: i32, p: i32| {
        let scaled = (i64::from(b) * i64::from(to) / i64::from(from.max(1))) as i32;
        p.clamp(b.min(scaled), b.max(scaled))
    };
    (side(base.0, pick.0), side(base.1, pick.1))
}

/// The size a configure leaves a window at, held inside `bounds` on each side the window
/// picks itself (`asked` leaves it); a side the compositor asks for is its own.
pub(crate) fn held_size(
    size: (i32, i32),
    asked: (Option<i32>, Option<i32>),
    bounds: Option<(i32, i32)>,
) -> (i32, i32) {
    let held = bounded(size, bounds);
    (
        asked.0.map_or(held.0, |_| size.0),
        asked.1.map_or(held.1, |_| size.1),
    )
}

/// The integer scale a window of logical size `(w, h)` is drawn at: the
/// fractional scale rounded up when the compositor sends one, else its
/// buffer scale, lowered until neither side of the buffer passes
/// `MAX_SIDE`.
pub(crate) fn draw_scale(fraction_120: Option<u32>, buffer_scale: i32, (w, h): (i32, i32)) -> i32 {
    let want = fraction_120.map_or(buffer_scale, |n| n.div_ceil(120) as i32);
    want.min(MAX_SIDE / w.max(h).max(1)).max(1)
}
