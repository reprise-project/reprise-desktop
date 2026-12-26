//! Window size arithmetic: clamps, bounds, minimums and what a configure leaves.

use crate::{App, Ctx, MAIN};

/// Logical px. The shm buffer's `h * w * 4` then stays within `i32` (2^30 at most).
pub(crate) const MAX_SIDE: i32 = 16384;

const _: () = assert!((MAX_SIDE as i64) * (MAX_SIDE as i64) * 4 <= i32::MAX as i64);

/// Of a resizable main window, logical px.
pub const MIN_SIZE: (i32, i32) = (120, 60);

/// Keeps the canvas and the shm buffer allocatable.
pub(crate) fn sane_side(v: i64) -> i32 {
    v.clamp(1, i64::from(MAX_SIDE)) as i32
}

pub(crate) fn sane_size((w, h): (i32, i32)) -> (i32, i32) {
    (sane_side(i64::from(w)), sane_side(i64::from(h)))
}

pub(crate) fn bounded(size: (i32, i32), bounds: Option<(i32, i32)>) -> (i32, i32) {
    match bounds {
        Some((bw, bh)) => (size.0.min(bw), size.1.min(bh)),
        None => size,
    }
}

/// The size a window of `now` takes for limits `min` and `max`, and the given size that `min` holds
/// it above, which comes back once `min` drops. A fixed window (`max`) takes its size, a resizable
/// one at its pick the new pick (`natural`), any other the size it was given (`given`, else `now`).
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

/// Under new bounds a side `held` at its program's pick takes the pick, any other keeps its length;
/// both inside `now`.
pub(crate) fn rebounded(
    size: (i32, i32),
    picked: (i32, i32),
    held: (bool, bool),
    now: Option<(i32, i32)>,
) -> (i32, i32) {
    let side = |v: i32, pick: i32, held: bool| if held { pick } else { v };
    bounded((side(size.0, picked.0, held.0), side(size.1, picked.1, held.1)), now)
}

/// A side's [`Fit::held`] once its length and pick went from `was` to `now`, where `at` is the
/// pick held inside the bounds. Under the same pick, a length the bounds cut it to keeps `held`.
fn held_side(held: bool, was: (i32, i32), (len, pick): (i32, i32), at: i32) -> bool {
    match was.1 == pick && (was.0 == len || (len == at && at < pick)) {
        true => held,
        false => len == at,
    }
}

/// The main window's opening client size and its floor, which a size the program kept cannot go
/// under.
pub(crate) fn opening_size(app: &dyn App, ctx: &Ctx) -> ((i32, i32), (i32, i32)) {
    let size = sane_size(app.initial_size(ctx));
    if app.fixed() {
        return (size, size);
    }
    let min = app.min_size(MAIN, ctx).map_or(MIN_SIZE, sane_size);
    ((size.0.max(min.0), size.1.max(min.1)), min)
}

/// The size a fixed main window wants once it is not `last`, the one it wanted before: a screen may
/// hold the window smaller than it asks to be.
pub(crate) fn wants_size(app: &dyn App, ctx: &Ctx, last: &mut (i32, i32)) -> Option<(i32, i32)> {
    let size = app.fixed().then(|| opening_size(app, ctx).0)?;
    (std::mem::replace(last, size) != size).then_some(size)
}

/// The size a configure leaves, and whether the program still owns it. `asked` is per side (`None`
/// leaves it to the window), `last` what the configure before asked. A size the program picked
/// (`own`) stands against a configure that repeats `last` outside a resize drag: that one is about
/// the window's state and still carries the old size.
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

/// What a window's configures leave it at. `asked` is the compositor's last ask, `own` whether the
/// size is the program's, `left` the size the program last sized the window away from, until the
/// next configure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Fit {
    pub size: (i32, i32),
    /// The opening size, a `Reply::size` or a refit.
    pub picked: (i32, i32),
    /// xdg-toplevel `configure_bounds`: the work area less the frame. The window, its own sizes and
    /// its minimum stay inside it.
    pub bounds: Option<(i32, i32)>,
    pub asked: (Option<i32>, Option<i32>),
    pub own: bool,
    pub left: Option<(i32, i32)>,
    /// The size the user or compositor gave, taken away by the minimum or the text size, and the
    /// text size (percent) it was given at.
    pub given: Option<((i32, i32), u32)>,
    /// Whether each side is its program's pick held inside the bounds. A side given another length
    /// stays off the pick, even once the bounds meet or cut it.
    pub held: (bool, bool),
    /// Maximized, fullscreen or tiled: the state's size, going in or coming out, leaves
    /// [`Fit::held`] as it was.
    pub stated: bool,
    /// `[accessibility] text_size`, percent.
    pub text: u32,
}

impl Fit {
    /// A size that new bounds alone give a floating window is its own, so configures that repeat
    /// the old ask leave it. The first configure after the program sized the window may predate
    /// that: unless `stated`, one asking `left`, or `left` held inside new bounds, leaves the
    /// size too.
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

    /// Neither the user nor the compositor sized the window. A program keeps only other sizes.
    pub(crate) fn at_pick(&self) -> bool {
        self.held == (true, true)
    }

    fn holding(self, next: Fit) -> Fit {
        let at = bounded(next.picked, next.bounds);
        let side = |held, i: fn((i32, i32)) -> i32| {
            let (was, now) = ((i(self.size), i(self.picked)), (i(next.size), i(next.picked)));
            held_side(held, was, now, i(at))
        };
        Fit { held: (side(self.held.0, |v| v.0), side(self.held.1, |v| v.1)), ..next }
    }

    /// The fit after the limits, the pick `natural` or the text size changed. A fixed window takes
    /// its size, one at its pick the new pick, any other the size it was given ([`regrown`]). That
    /// scales toward the pick at another text size ([`rescaled`]) and comes back with its own;
    /// until then no side is [`Fit::held`], even where the scaled size lands on the pick.
    ///
    /// A maximized, snapped or full-screen window keeps the compositor's size, at least `min`,
    /// until the text size changes. A fixed window's pick is `natural` as asked, so bounds that
    /// grow give back what they cut.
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
        let fit = Fit { picked, given, text, ..self };
        let next = match size == self.size {
            true => fit,
            false => Fit { size, own: true, left: Some(self.size), ..fit },
        };
        match next.given.is_some_and(|g| g.1 != text) {
            true => Fit { held: (false, false), ..next },
            false => self.holding(next),
        }
    }
}

/// `base` was given at text size `from`. Per side, the program's `pick` held between `base` and
/// `base` scaled to text size `to`.
pub(crate) fn rescaled(base: (i32, i32), from: u32, to: u32, pick: (i32, i32)) -> (i32, i32) {
    let side = |b: i32, p: i32| {
        let scaled = (i64::from(b) * i64::from(to) / i64::from(from.max(1))) as i32;
        p.clamp(b.min(scaled), b.max(scaled))
    };
    (side(base.0, pick.0), side(base.1, pick.1))
}

/// Holds each side the window picks itself inside `bounds`; a side the compositor asks for is its
/// own.
pub(crate) fn held_size(
    size: (i32, i32),
    asked: (Option<i32>, Option<i32>),
    bounds: Option<(i32, i32)>,
) -> (i32, i32) {
    let held = bounded(size, bounds);
    (asked.0.map_or(held.0, |_| size.0), asked.1.map_or(held.1, |_| size.1))
}

/// The fractional scale rounded up when the compositor sends one, else its buffer scale, lowered
/// until neither side of the buffer passes `MAX_SIDE`.
pub(crate) fn draw_scale(fraction_120: Option<u32>, buffer_scale: i32, (w, h): (i32, i32)) -> i32 {
    let want = fraction_120.map_or(buffer_scale, |n| n.div_ceil(120) as i32);
    want.min(MAX_SIDE / w.max(h).max(1)).max(1)
}
