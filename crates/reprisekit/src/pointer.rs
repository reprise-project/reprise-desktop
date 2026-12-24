//! Hot and held state for the parts of one surface. Rules: while a part is held nothing else is hot; a held part draws pressed while the pointer is on it and rests when dragged off; a sticky part (a thumb) stays pressed until release; a release acts only on the held part; leaving the surface clears the hot part, never the held one; keys never touch it.

/// Rows one wheel notch scrolls; hosts report the wheel in rows, and a control that steps by notches counts them with [`RowCarry`].
pub const WHEEL_ROWS: i32 = 3;

/// Px one column of sideways scroll moves a list or tree.
pub const COLUMN_PX: i32 = 16;

/// Scroll travel in surface px that makes one notch when the source sends no notches (a touchpad).
pub const TOUCH_STEP: f64 = 15.0;

/// What one scroll axis sent short of a whole step: 120ths of a notch from a wheel, travel from a
/// touchpad. A change of source or direction drops it; one carry is read in one unit only.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WheelCarry {
    v120: i32,
    travel: f64,
}

impl WheelCarry {
    /// Whole notches one axis event makes, positive towards the user (down, right) as Wayland
    /// counts: `v120` in 120ths of a notch, or 0 from a source without notches, whose `travel`
    /// makes a notch every [`TOUCH_STEP`].
    pub fn notches(&mut self, v120: i32, travel: f64) -> i32 {
        self.steps(v120, travel, 1)
    }

    /// [`notches`](Self::notches) counted in lines (rows or columns), [`WHEEL_ROWS`] a notch.
    pub fn lines(&mut self, v120: i32, travel: f64) -> i32 {
        self.steps(v120, travel, WHEEL_ROWS)
    }

    fn steps(&mut self, v120: i32, travel: f64, per_notch: i32) -> i32 {
        if v120 != 0 {
            let v = v120.saturating_mul(per_notch);
            if v.signum() != self.v120.signum() {
                self.v120 = 0;
            }
            self.travel = 0.0;
            let total = self.v120.saturating_add(v);
            self.v120 = total % 120;
            return total / 120;
        }
        if travel == 0.0 || !travel.is_finite() {
            return 0;
        }
        let t = travel * f64::from(per_notch);
        if t.signum() != self.travel.signum() || self.v120 != 0 {
            *self = WheelCarry::default();
        }
        self.travel += t;
        let steps = (self.travel / TOUCH_STEP).trunc();
        self.travel -= steps * TOUCH_STEP;
        steps as i32
    }
}

/// Rows a control that steps by notches got short of a whole notch. A fine wheel and a touchpad
/// send the [`WHEEL_ROWS`] rows of a notch one by one. A turn back drops them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RowCarry(i32);

impl RowCarry {
    /// Whole notches `rows` more rows make. 0 rows make none and keep the carry.
    pub fn notches(&mut self, rows: i32) -> i32 {
        if rows.signum() == -self.0.signum() {
            self.0 = 0;
        }
        let total = self.0.saturating_add(rows);
        self.0 = total % WHEEL_ROWS;
        total / WHEEL_ROWS
    }
}

/// A [`RowCarry`] for a surface with several parts `P` that step by notches: the rows short of
/// one stay with the part the wheel turned over, and a turn over another part drops them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PartCarry<P> {
    on: Option<(P, RowCarry)>,
}

impl<P> Default for PartCarry<P> {
    fn default() -> Self {
        PartCarry { on: None }
    }
}

impl<P: Copy + Eq> PartCarry<P> {
    /// [`RowCarry::notches`] over `part`.
    pub fn notches(&mut self, part: P, rows: i32) -> i32 {
        let kept = self.on.filter(|(p, _)| *p == part);
        let (_, carry) = self.on.insert(kept.unwrap_or((part, RowCarry::default())));
        carry.notches(rows)
    }

    /// The parts moved: the rows go with theirs, or drop when `to` gives it no place.
    pub fn follow(&mut self, to: impl FnOnce(P) -> Option<P>) {
        self.on = self.on.and_then(|(p, carry)| Some((to(p)?, carry)));
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Nav {
    Back,
    Forward,
}

/// The history step a pointer button (evdev code) stands for: the thumb buttons, whichever pair the mouse reports; `None` for any other.
pub fn nav_button(button: u32) -> Option<Nav> {
    match button {
        0x113 | 0x116 => Some(Nav::Back),
        0x114 | 0x115 => Some(Nav::Forward),
        _ => None,
    }
}

/// The pointer's picture over a part: a control's hit declares it, a host shows it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Shape {
    #[default]
    Default,
    /// Over a link.
    Hand,
    /// Over text the pointer selects.
    Text,
    /// Over a divider that moves sideways: a splitter, a column's edge.
    ColResize,
    /// Over a divider that moves up and down.
    RowResize,
    EResize,
    SResize,
    SeResize,
    /// Over a frame's top or bottom edge.
    NsResize,
    /// Over a frame's left or right edge.
    EwResize,
    /// Over a frame's top-left or bottom-right corner.
    NwseResize,
    /// Over a frame's top-right or bottom-left corner.
    NeswResize,
    /// Over what a drag moves whole.
    Move,
    /// Over what a drag marks an area on.
    Crosshair,
}

impl Shape {
    /// The cursor's name in the cursor theme, as cursor-shape-v1 and CSS name it.
    pub fn name(self) -> &'static str {
        match self {
            Shape::Default => "default",
            Shape::Hand => "pointer",
            Shape::Text => "text",
            Shape::ColResize => "col-resize",
            Shape::RowResize => "row-resize",
            Shape::EResize => "e-resize",
            Shape::SResize => "s-resize",
            Shape::SeResize => "se-resize",
            Shape::NsResize => "ns-resize",
            Shape::EwResize => "ew-resize",
            Shape::NwseResize => "nwse-resize",
            Shape::NeswResize => "nesw-resize",
            Shape::Move => "move",
            Shape::Crosshair => "crosshair",
        }
    }

    /// `self` unless it is the default arrow, else `then`: the first part that asks for a shape
    /// wins.
    pub fn or(self, then: Shape) -> Shape {
        if self == Shape::Default { then } else { self }
    }
}

/// What the pointer does to one widget: nothing, rests on it, or holds it down while over it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Interaction {
    #[default]
    Idle,
    Hot,
    Pressed,
}

pub type Lit<P> = Option<(P, Interaction)>;

pub fn lit_of<P: PartialEq>(lit: Lit<P>, part: P) -> Interaction {
    match lit {
        Some((p, how)) if p == part => how,
        _ => Interaction::Idle,
    }
}

/// Hot and held tracking for one surface's parts `P`; the host hands it what the pointer is over on every motion, press and release.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pointer<P> {
    hot: Option<P>,
    held: Option<Held<P>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Held<P> {
    part: P,
    over: bool,
    sticky: bool,
}

impl Interaction {
    pub fn pressed_if(held: bool) -> Interaction {
        if held {
            Interaction::Pressed
        } else {
            Interaction::Idle
        }
    }
}

impl<P> Default for Pointer<P> {
    fn default() -> Self {
        Pointer {
            hot: None,
            held: None,
        }
    }
}

impl<P: Copy + Eq> Pointer<P> {
    pub fn new() -> Self {
        Self::default()
    }

    /// The pointer moved onto `over` (`None`: no part). True when what draws changed.
    pub fn motion(&mut self, over: Option<P>) -> bool {
        let before = self.lit();
        match &mut self.held {
            Some(h) => h.over = over == Some(h.part),
            None => self.hot = over,
        }
        self.lit() != before
    }

    /// A press on `over`; `None` holds nothing. A `sticky` part stays pressed until release wherever the pointer goes.
    pub fn press(&mut self, over: Option<P>, sticky: bool) -> bool {
        let before = self.lit();
        self.hot = None;
        self.held = over.map(|part| Held {
            part,
            over: true,
            sticky,
        });
        if self.held.is_none() {
            self.hot = over;
        }
        self.lit() != before
    }

    /// The held part when the pointer let go on it, the one that acts; it turns hot, as the pointer still rests there.
    pub fn release(&mut self) -> Option<P> {
        let h = self.held.take()?;
        if h.over {
            self.hot = Some(h.part);
            Some(h.part)
        } else {
            None
        }
    }

    /// The hot part goes cold; a held part stays held.
    pub fn leave(&mut self) -> bool {
        let before = self.lit();
        self.hot = None;
        self.lit() != before
    }

    pub fn clear(&mut self) -> bool {
        let before = self.lit();
        *self = Pointer::default();
        self.lit() != before
    }

    /// Take over what `self` holds onto a rebuilt surface: `remap` turns the old part into the part that means the same there, or `None` when it no longer exists.
    pub fn carry<Q: Copy + Eq>(self, remap: impl Fn(P) -> Option<Q>) -> Pointer<Q> {
        Pointer {
            hot: self.hot.and_then(&remap),
            held: self.held.and_then(|h| {
                Some(Held {
                    part: remap(h.part)?,
                    over: h.over,
                    sticky: h.sticky,
                })
            }),
        }
    }

    pub fn holding(&self) -> bool {
        self.held.is_some()
    }

    pub fn held(&self) -> Option<P> {
        self.held.map(|h| h.part)
    }

    pub fn hot(&self) -> Option<P> {
        self.hot
    }

    pub fn of(&self, part: P) -> Interaction {
        lit_of(self.lit(), part)
    }

    pub fn lit(&self) -> Lit<P> {
        match self.held {
            Some(h) if h.over || h.sticky => Some((h.part, Interaction::Pressed)),
            Some(_) => None,
            None => self.hot.map(|p| (p, Interaction::Hot)),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    Vertical,
    Horizontal,
}

/// What a scrollbar has at a point. A bar with no thumb still reports its arrows; a disabled bar's callers ignore them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollHit {
    Back,
    Forward,
    PageBack,
    PageForward,
    Thumb,
}

impl Pointer<(Axis, ScrollHit)> {
    /// A thumb stays held wherever the pointer goes until the release.
    pub fn press_bar(&mut self, over: Option<(Axis, ScrollHit)>) -> bool {
        let thumb = matches!(over, Some((_, ScrollHit::Thumb)));
        self.press(over, thumb)
    }

    /// The held part lets go and turns hot if the pointer is still on it.
    pub fn release_bar(&mut self) -> bool {
        let before = self.lit();
        self.release();
        self.lit() != before
    }
}

/// Ms the pointer rests on an item before a single-click host (`[folders] single_click`) selects it.
pub const POINT_MS: u64 = 400;

/// Px a second press may land from the first, on either axis, and still pair into a double click.
pub const DOUBLE_CLICK_SLOP: i32 = 4;

/// A left press as double-click pairing reads it: the point, the event time (ms) and the theme's `double_click_ms`
/// ([`crate::theme::Metrics::click`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Click {
    pub x: i32,
    pub y: i32,
    pub time: u32,
    pub double_ms: i32,
}

impl Click {
    /// This press lands within its `double_ms` and [`DOUBLE_CLICK_SLOP`] of the press `first`.
    fn follows(&self, first: Click) -> bool {
        self.time.wrapping_sub(first.time) < self.double_ms.max(0) as u32
            && (self.x - first.x).abs() <= DOUBLE_CLICK_SLOP
            && (self.y - first.y).abs() <= DOUBLE_CLICK_SLOP
    }
}

/// Pairs left presses on parts `P` into double clicks: a second press on the same part within the click's
/// `double_ms` and [`DOUBLE_CLICK_SLOP`] of the first. A pair clears the memory, so a third press starts over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DoubleClick<P> {
    last: Option<(P, Click)>,
}

impl<P> Default for DoubleClick<P> {
    fn default() -> Self {
        DoubleClick { last: None }
    }
}

impl<P: Eq> DoubleClick<P> {
    /// A left press on `part`: true when it completes a double click.
    pub fn press(&mut self, part: P, at: Click) -> bool {
        let double =
            (self.last.as_ref()).is_some_and(|(p, first)| *p == part && at.follows(*first));
        self.last = (!double).then_some((part, at));
        double
    }

    /// Forget the last press: the next one is a first.
    pub fn reset(&mut self) {
        self.last = None;
    }

    /// Forget the last press only if it was on a part `on` picks.
    pub fn forget_if(&mut self, on: impl FnOnce(&P) -> bool) {
        if self.last.as_ref().is_some_and(|(p, _)| on(p)) {
            self.last = None;
        }
    }
}

/// Counts left presses into single, double and triple clicks: each press that
/// [follows](Click) the one before counts one more, and a fourth starts over.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ClickCount {
    last: Option<(Click, u8)>,
}

impl ClickCount {
    /// The press at `at` as 1, 2 or 3.
    pub fn press(&mut self, at: Click) -> u8 {
        let n = match self.last {
            Some((first, n)) if at.follows(first) => n % 3 + 1,
            _ => 1,
        };
        self.last = Some((at, n));
        n
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Interaction::{Hot, Idle, Pressed};

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Part {
        A,
        B,
        Thumb,
    }
    use Part::{A, B, Thumb};

    #[test]
    fn a_bare_motion_makes_the_part_under_it_hot_and_only_that_part() {
        let mut p = Pointer::new();
        assert!(p.motion(Some(A)), "A turning hot is a change");
        assert_eq!((p.of(A), p.of(B)), (Hot, Idle));
        assert!(!p.motion(Some(A)), "a move within A is no change");
        assert!(p.motion(Some(B)));
        assert_eq!((p.of(A), p.of(B)), (Idle, Hot));
        assert!(p.motion(None));
        assert_eq!(p.lit(), None);
    }

    #[test]
    fn a_press_holds_the_part_and_nothing_else_turns_hot_until_the_release() {
        let mut p = Pointer::new();
        p.motion(Some(A));
        assert!(p.press(Some(A), false), "hot to pressed is a change");
        assert_eq!(p.lit(), Some((A, Pressed)));
        assert!(p.holding());
        p.motion(Some(B));
        assert_eq!(p.of(B), Idle, "B stays cold while A is held");
        assert_eq!(p.hot(), None);
    }

    #[test]
    fn a_held_part_dragged_off_draws_idle_and_pressed_again_back_on() {
        let mut p = Pointer::new();
        p.press(Some(A), false);
        assert!(p.motion(Some(B)), "dragging off A is a change");
        assert_eq!((p.of(A), p.of(B)), (Idle, Idle));
        assert!(!p.motion(None), "still off A: no change");
        assert!(p.motion(Some(A)), "back on A is a change");
        assert_eq!(p.of(A), Pressed);
    }

    #[test]
    fn a_release_over_the_held_part_acts_and_leaves_it_hot() {
        let mut p = Pointer::new();
        p.press(Some(A), false);
        assert_eq!(p.release(), Some(A));
        assert!(!p.holding());
        assert_eq!(p.of(A), Hot, "the pointer still rests on A");
    }

    #[test]
    fn a_release_off_the_held_part_acts_on_nothing_and_leaves_nothing_hot() {
        let mut p = Pointer::new();
        p.press(Some(A), false);
        p.motion(Some(B));
        assert_eq!(p.release(), None);
        assert!(!p.holding());
        assert_eq!(p.lit(), None, "B turns hot only on the next motion");
        p.motion(Some(B));
        assert_eq!(p.of(B), Hot);
    }

    #[test]
    fn a_press_on_no_part_holds_nothing_and_release_acts_on_nothing() {
        let mut p: Pointer<Part> = Pointer::new();
        assert!(!p.press(None, false));
        assert!(!p.holding());
        assert_eq!(p.release(), None);
    }

    #[test]
    fn a_leave_clears_the_hot_part_but_never_the_held_one() {
        let mut p = Pointer::new();
        p.motion(Some(A));
        assert!(p.leave(), "A going cold is a change");
        assert_eq!(p.lit(), None);
        assert!(!p.leave(), "nothing hot: no change");
        p.press(Some(B), false);
        assert!(!p.leave(), "a held part stays held");
        assert_eq!(p.of(B), Pressed);
        assert_eq!(p.release(), Some(B));
    }

    #[test]
    fn a_sticky_thumb_stays_pressed_off_it_until_the_release() {
        let mut p = Pointer::new();
        p.motion(Some(Thumb));
        assert!(p.press(Some(Thumb), true));
        assert!(
            !p.motion(Some(A)),
            "a sticky thumb off the pointer is no change"
        );
        assert_eq!((p.of(Thumb), p.of(A)), (Pressed, Idle));
        assert!(!p.motion(None));
        assert_eq!(p.of(Thumb), Pressed);
        assert_eq!(p.release(), None, "released off the thumb");
        assert_eq!(p.lit(), None);
    }

    #[test]
    fn lit_of_reads_one_part_out_of_a_lit_pair() {
        assert_eq!(lit_of(Some((A, Pressed)), A), Pressed);
        assert_eq!(lit_of(Some((A, Pressed)), B), Idle);
        assert_eq!(lit_of(None, A), Idle);
    }

    #[test]
    fn carry_remaps_a_held_or_hot_part_onto_the_rebuilt_surface() {
        let mut p = Pointer::new();
        p.press(Some(A), false);
        let carried = p.carry(|part| (part == A).then_some(B));
        assert_eq!(carried.lit(), Some((B, Pressed)));
        assert!(carried.holding());

        let mut hot = Pointer::new();
        hot.motion(Some(A));
        let carried = hot.carry(|part| (part == A).then_some(B));
        assert_eq!(carried.of(B), Hot);
    }

    #[test]
    fn carry_drops_a_part_the_rebuild_no_longer_offers() {
        let mut p = Pointer::new();
        p.press(Some(A), false);
        let carried: Pointer<Part> = p.carry(|_| None);
        assert_eq!(
            carried.lit(),
            None,
            "the held control is gone: nothing held"
        );
        assert!(!carried.holding());
    }

    #[test]
    fn carry_keeps_a_sticky_thumbs_drag_off_state() {
        let mut p = Pointer::new();
        p.press(Some(Thumb), true);
        p.motion(Some(A));
        assert_eq!(p.of(Thumb), Pressed, "sticky while dragged off");
        let mut carried = p.carry(Some);
        assert_eq!(carried.of(Thumb), Pressed, "carried over still sticky");
        assert_eq!(
            carried.release(),
            None,
            "release off the thumb still does nothing"
        );
    }

    fn at(x: i32, y: i32, time: u32) -> Click {
        Click {
            x,
            y,
            time,
            double_ms: 500,
        }
    }

    #[test]
    fn a_second_press_on_the_same_part_in_time_and_place_is_a_double_click() {
        let mut d = DoubleClick::default();
        assert!(!d.press(A, at(40, 40, 1000)), "a first press is single");
        assert!(d.press(A, at(44, 36, 1499)), "4 px off and 499 ms later");
        assert!(!d.press(A, at(44, 36, 1600)), "a third press starts over");
    }

    #[test]
    fn another_part_a_slow_press_or_a_far_one_is_single() {
        let mut other = DoubleClick::default();
        other.press(A, at(40, 40, 1000));
        assert!(!other.press(B, at(40, 40, 1100)), "another part");

        let mut slow = DoubleClick::default();
        slow.press(A, at(40, 40, 1000));
        assert!(!slow.press(A, at(40, 40, 1500)), "500 ms later");

        let mut far = DoubleClick::default();
        far.press(A, at(40, 40, 1000));
        assert!(
            !far.press(A, at(40 + DOUBLE_CLICK_SLOP + 1, 40, 1100)),
            "5 px off"
        );

        let mut reset = DoubleClick::default();
        reset.press(A, at(40, 40, 1000));
        reset.reset();
        assert!(!reset.press(A, at(40, 40, 1100)), "a reset forgets");
    }

    #[test]
    fn forget_if_forgets_only_a_press_on_a_picked_part() {
        let mut d = DoubleClick::default();
        d.press(A, at(40, 40, 1000));
        d.forget_if(|p| *p == B);
        assert!(
            d.press(A, at(40, 40, 1100)),
            "a press on A survives forgetting B"
        );
        d.press(A, at(40, 40, 2000));
        d.forget_if(|p| *p == A);
        assert!(!d.press(A, at(40, 40, 2100)), "forgetting A forgets it");
    }

    #[test]
    fn presses_in_time_count_to_three_then_start_over() {
        let mut c = ClickCount::default();
        let n: Vec<u8> = [1000, 1200, 1400, 1600]
            .iter()
            .map(|&ms| c.press(at(40, 40, ms)))
            .collect();
        assert_eq!(n, [1, 2, 3, 1], "a fourth press starts over");
        assert_eq!(c.press(at(40, 40, 2200)), 1, "past the double-click time");
    }

    #[test]
    fn a_double_click_spans_the_event_clock_wrapping() {
        let mut d = DoubleClick::default();
        d.press(A, at(0, 0, u32::MAX - 100));
        assert!(d.press(A, at(0, 0, 100)), "201 ms across the wrap");
    }

    #[test]
    fn eight_eighth_notches_make_one_notch_of_three_rows() {
        let mut notches = WheelCarry::default();
        let mut rows = WheelCarry::default();
        let sent: i32 = (0..8).map(|_| notches.notches(15, 1.875)).sum();
        assert_eq!(sent, 1, "8 x 15/120 is one notch");
        let sent: i32 = (0..8).map(|_| rows.lines(15, 1.875)).sum();
        assert_eq!(sent, WHEEL_ROWS, "and three rows");
    }

    #[test]
    fn three_single_rows_make_one_notch_and_a_turn_back_starts_afresh() {
        let mut c = RowCarry::default();
        let mut sent = |rows: &[i32]| rows.iter().map(|&r| c.notches(r)).collect::<Vec<_>>();
        assert_eq!(sent(&[1, 1, 1]), [0, 0, 1]);
        assert_eq!(sent(&[1, 1, -1, -1, -1]), [0, 0, 0, 0, -1]);
        assert_eq!(sent(&[2, 0, 1]), [0, 0, 1], "0 rows keep the carry");
        assert_eq!(sent(&[7, 2, -6]), [2, 1, -2]);
        assert_eq!(sent(&[i32::MAX]), [i32::MAX / WHEEL_ROWS]);
    }

    #[test]
    fn ten_touchpad_frames_of_one_and_a_half_px_make_one_step() {
        let mut c = WheelCarry::default();
        let steps: Vec<i32> = (0..10).map(|_| c.notches(0, 1.5)).collect();
        assert_eq!(steps.iter().sum::<i32>(), 1, "15 px of travel is one notch");
        assert_eq!(steps[9], 1, "on the frame that reaches TOUCH_STEP");
        for _ in 0..9 {
            c.notches(0, 1.5);
        }
        assert_eq!(
            c.notches(0, -15.0),
            -1,
            "a turn back drops the 13.5 px carried"
        );
    }

    #[test]
    fn a_slow_notch_carries_its_part_row_into_the_next() {
        let mut c = WheelCarry::default();
        assert_eq!(c.lines(36, 4.5), 0, "0.3 of a notch is 0.9 rows");
        assert_eq!(c.lines(36, 4.5), 1, "1.8 rows");
        assert_eq!(c.lines(36, 4.5), 1, "2.7 rows");
        assert_eq!(c.lines(36, 4.5), 1, "3.6 rows");
    }

    #[test]
    fn a_change_of_direction_or_source_starts_afresh() {
        let mut c = WheelCarry::default();
        assert_eq!(c.notches(80, 10.0), 0);
        assert_eq!(
            c.notches(-80, -10.0),
            0,
            "80 up after 80 down is not a notch"
        );
        assert_eq!(c.notches(-80, -10.0), -1);
        assert_eq!(c.notches(0, 14.0), 0);
        assert_eq!(
            c.notches(100, 12.5),
            0,
            "a wheel after the touchpad keeps no travel"
        );
        assert_eq!(c.notches(0, 0.0), 0, "an empty event keeps the carry");
        assert_eq!(c.notches(20, 2.5), 1);
    }

    #[test]
    fn an_extreme_value_saturates() {
        let mut c = WheelCarry::default();
        assert_eq!(c.notches(i32::MAX, 1.0), i32::MAX / 120);
        assert_eq!(c.notches(0, f64::INFINITY), 0);
        assert_eq!(
            c.notches(0, 15.0),
            1,
            "an infinite travel leaves the carry usable"
        );
    }
}
