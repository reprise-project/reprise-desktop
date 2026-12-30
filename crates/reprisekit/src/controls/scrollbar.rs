//! What a press on a scrollbar does, the one model every host scrolls with. A grabbed thumb follows
//! the pointer along its bar until the release, on the bar or off it. The geometry is
//! `classic::widgets`'; what lights is [`crate::pointer::Pointer`]'s. A control keeps a
//! [`ThumbDrag`] next to the position it scrolls, one with a single bar a [`RowBar`], and a page
//! that shows through a shorter view a [`PageScroll`]. A held arrow steps on its host's ticks.

use std::time::{Duration, Instant};

use crate::classic::widgets::{
    BarHit, LINE_H, ScrollParts, axis_lit, bar_hit, scrollbar_parts, scrollbar_pos_at,
};
use crate::controls::metrics::ControlMetrics;
use crate::pointer::{Axis, Interaction, Lit, Pointer, ScrollHit};
use crate::raster::Rect;

/// From the first tick after the press (a host ticks every 50 ms or so).
pub const REPEAT_AFTER: Duration = Duration::from_millis(350);
pub const REPEAT_EVERY: Duration = Duration::from_millis(50);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    /// An arrow: one line back (-1) or forward (1).
    Lines(i64),
    /// The track before or after the thumb: one page that way.
    Pages(i64),
    Grab,
    /// The bare track of a bar with no thumb.
    Nothing,
}

impl Press {
    pub fn of(hit: BarHit) -> Press {
        match hit {
            BarHit::Back => Press::Lines(-1),
            BarHit::Forward => Press::Lines(1),
            BarHit::PageBack => Press::Pages(-1),
            BarHit::PageForward => Press::Pages(1),
            BarHit::Thumb(_) => Press::Grab,
            BarHit::Track => Press::Nothing,
        }
    }

    /// In the view's units, a line `line` and a page `page` long; 0 for the thumb.
    pub fn by(self, line: i64, page: i64) -> i64 {
        match self {
            Press::Lines(n) => n * line,
            Press::Pages(n) => n * page,
            Press::Grab | Press::Nothing => 0,
        }
    }
}

/// `pos` held to `total - visible`. A view reads its offset through this, so content that narrows
/// or a box that grows leaves no blank past the end.
pub fn held(pos: i32, visible: i32, total: i32) -> i32 {
    pos.clamp(0, (total - visible).max(0))
}

pub(crate) fn hparts(hb: Rect, left: i32, visible: i32, total: i32, thumb_min: i32) -> ScrollParts {
    let (visible, total) = (visible.max(0) as usize, total.max(0) as usize);
    scrollbar_parts(hb, 1, left as usize, visible, total, true, thumb_min)
}

/// The offset for the pointer at `x` with the thumb grabbed `grab` px from its left edge.
pub(crate) fn left_at(p: &ScrollParts, x: i32, grab: i32, visible: i32, total: i32) -> i32 {
    let (visible, total) = (visible.max(0) as usize, total.max(0) as usize);
    scrollbar_pos_at(p, x - grab, visible, total, true) as i32
}

/// What the pointer holds of a view's bars: a thumb, which follows it, or an arrow, which repeats.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ThumbDrag {
    /// The thumb's bar, and how far from its leading edge it was grabbed.
    held: Option<(Axis, i32)>,
    /// The held arrow's next step: `Some(None)` from the press until the first tick sets its time.
    next: Option<Option<Instant>>,
}

impl ThumbDrag {
    /// A press off the thumb and the arrows lets go of whatever was held.
    pub fn press(&mut self, axis: Axis, hit: BarHit) -> Press {
        self.held = match hit {
            BarHit::Thumb(grab) => Some((axis, grab)),
            _ => None,
        };
        self.next = matches!(hit, BarHit::Back | BarHit::Forward).then_some(None);
        Press::of(hit)
    }

    /// The release lets go. True when a thumb or an arrow was held.
    pub fn release(&mut self) -> bool {
        std::mem::take(self) != ThumbDrag::default()
    }

    /// Whether a thumb is held.
    pub fn holding(&self) -> bool {
        self.held.is_some()
    }

    /// Whether an arrow is held: the host sends [`ThumbDrag::tick`] until the release.
    pub fn ticking(&self) -> bool {
        self.next.is_some()
    }

    /// A host tick at `now`: whether the held arrow repeats, wherever the pointer is.
    pub fn due(&mut self, now: Instant) -> bool {
        let Some(next) = self.next.as_mut() else {
            return false;
        };
        let due = next.is_some_and(|at| at <= now);
        if due || next.is_none() {
            *next = Some(now + if due { REPEAT_EVERY } else { REPEAT_AFTER });
        }
        due
    }

    /// A host tick at `now`: the arrow to scroll by as if it was pressed again, once the held one
    /// repeats and while `lit`, the bars' lit part, says that the pointer is on it.
    pub fn tick(&mut self, now: Instant, lit: Lit<(Axis, ScrollHit)>) -> Option<(Axis, BarHit)> {
        if !self.due(now) {
            return None;
        }
        match lit? {
            ((axis, ScrollHit::Back), Interaction::Pressed) => Some((axis, BarHit::Back)),
            ((axis, ScrollHit::Forward), Interaction::Pressed) => Some((axis, BarHit::Forward)),
            _ => None,
        }
    }

    /// The pointer's distance from the thumb's leading edge at the press, which a `top_at` takes.
    pub fn grab(&self, axis: Axis) -> Option<i32> {
        self.held.filter(|h| h.0 == axis).map(|h| h.1)
    }

    /// The position the held thumb scrolls to with the pointer at (`x`, `y`). Only the coordinate
    /// along the bar counts, so a pointer off the bar's side still steers. `None` unless that
    /// bar's thumb is held.
    pub fn pos(
        &self,
        axis: Axis,
        parts: &ScrollParts,
        (x, y): (i32, i32),
        visible: usize,
        total: usize,
    ) -> Option<usize> {
        let grab = self.grab(axis)?;
        let horizontal = axis == Axis::Horizontal;
        let at = if horizontal { x } else { y };
        Some(scrollbar_pos_at(parts, at - grab, visible, total, horizontal))
    }
}

/// A model with a [`RowBar`], as its host drives it once a press took hold of the bar.
pub trait HeldBar {
    /// A held thumb follows the pointer anywhere; a held arrow repeats only under it. True when the
    /// rows moved.
    fn drag(&mut self, x: i32, y: i32, cm: &ControlMetrics) -> bool;
    /// Whether the thumb or an arrow is held: the host sends motion, ticks and the release.
    fn holding(&self) -> bool;
    /// True when the bar was held.
    fn release(&mut self) -> bool;
    /// A held arrow steps once it repeats. True when the rows moved.
    fn tick(&mut self, now: Instant) -> bool;
}

/// The pointer's hold on a view's only bar, and the part of it that lights.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RowBar {
    axis: Axis,
    drag: ThumbDrag,
    bars: Pointer<(Axis, ScrollHit)>,
}

impl RowBar {
    pub fn press(&mut self, hit: BarHit) -> Press {
        self.bars.press_bar(hit.part().map(|p| (self.axis, p)));
        self.drag.press(self.axis, hit)
    }

    /// The pointer moved onto `hit` of the bar, `None` off it. True when the lit part changed.
    pub fn hover(&mut self, hit: Option<BarHit>) -> bool {
        self.bars.motion(hit.and_then(BarHit::part).map(|p| (self.axis, p)))
    }

    /// The pointer left the bar's surface, or a box covers that: what was held lets go. True as
    /// for [`RowBar::release`].
    pub fn leave(&mut self) -> bool {
        self.release() | self.bars.leave()
    }

    pub fn lit(&self) -> Lit<ScrollHit> {
        axis_lit(self.bars.lit(), self.axis)
    }

    /// [`ThumbDrag::pos`] on this bar.
    pub fn drag(
        &self,
        parts: &ScrollParts,
        at: (i32, i32),
        visible: usize,
        total: usize,
    ) -> Option<usize> {
        self.drag.pos(self.axis, parts, at, visible, total)
    }

    /// The held thumb's grab offset, which a list's `top_at` takes.
    pub fn grab(&self) -> Option<i32> {
        self.drag.grab(self.axis)
    }

    /// Whether the thumb or an arrow is held.
    pub fn holding(&self) -> bool {
        self.drag.holding() || self.ticking()
    }

    /// Whether an arrow is held: the host ticks [`RowBar::tick`] until the release.
    pub fn ticking(&self) -> bool {
        self.drag.ticking()
    }

    /// The pointer let go. True when the thumb or an arrow was held or the lit part changed.
    pub fn release(&mut self) -> bool {
        self.drag.release() | self.bars.release_bar()
    }

    /// The lines a held arrow steps now: 0 before it repeats or with the pointer off it.
    pub fn tick(&mut self, now: Instant) -> i64 {
        self.drag.tick(now, self.bars.lit()).map_or(0, |(_, hit)| Press::of(hit).by(1, 0))
    }
}

/// Where a list scrolled by whole rows stands; every row list lays its vertical bar out from it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowScroll {
    pub top: usize,
    pub visible: usize,
    pub total: usize,
}

impl RowScroll {
    /// The bar laid out in `sb` with the look's shortest thumb `thumb_min`.
    pub fn parts(self, sb: Rect, thumb_min: i32) -> ScrollParts {
        scrollbar_parts(sb, 1, self.top, self.visible, self.total, false, thumb_min)
    }

    /// `None` on the track where no part is.
    pub fn hit(self, sb: Rect, thumb_min: i32, x: i32, y: i32) -> Option<BarHit> {
        let hit = bar_hit(&self.parts(sb, thumb_min), x, y, false);
        (hit != BarHit::Track).then_some(hit)
    }

    /// The top row a thumb grabbed `grab` px below its own top scrolls to with the pointer at `y`.
    pub fn top_at(self, sb: Rect, thumb_min: i32, y: i32, grab: i32) -> usize {
        let p = self.parts(sb, thumb_min);
        scrollbar_pos_at(&p, y - grab, self.visible, self.total, false)
    }

    /// `top` moved by `rows`, held so the last row stays at the bottom of the view or below.
    pub fn scrolled(self, rows: i32) -> usize {
        let max_top = self.total.saturating_sub(self.visible.max(1));
        (self.top as i32 + rows).clamp(0, max_top as i32) as usize
    }
}

/// A page larger than the view it shows through, scrolled in its 100% px. The owner holds `top` to
/// its range and moves its content by it. An arrow steps [`LINE_H`], the track a view.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PageScroll {
    /// How much taller (wider) than its view the page was built.
    pub short: i32,
    /// How far the page is scrolled up (left): 0 to the owner's range.
    pub top: i32,
    pub bar: RowBar,
}

impl PageScroll {
    /// A page scrolled sideways under a bar along the view's bottom.
    pub fn across() -> PageScroll {
        let bar = RowBar { axis: Axis::Horizontal, ..RowBar::default() };
        PageScroll { bar, ..PageScroll::default() }
    }

    /// The top it asks for. A held arrow then repeats on [`PageScroll::tick`].
    pub fn press(&mut self, hit: BarHit, visible: i32) -> i32 {
        self.top + self.bar.press(hit).by(LINE_H as i64, visible as i64) as i32
    }

    /// The top the held thumb asks for with the pointer at `at`; `None` unless it is held.
    pub fn drag(
        &self,
        parts: &ScrollParts,
        at: (i32, i32),
        visible: i32,
        total: i32,
    ) -> Option<i32> {
        let pos = self.bar.drag(parts, at, visible as usize, total as usize)?;
        Some(pos as i32)
    }

    /// The top a held arrow asks for once it repeats, while the pointer is on it.
    pub fn tick(&mut self, now: Instant) -> Option<i32> {
        let by = self.bar.tick(now) as i32;
        (by != 0).then_some(self.top + by * LINE_H)
    }

    /// The bar's parts in `bar`, over a view `visible` of a page `total` long.
    pub fn parts(&self, bar: Rect, visible: i32, total: i32, thumb_min: i32) -> ScrollParts {
        let (top, visible, total) = (self.top as usize, visible as usize, total as usize);
        scrollbar_parts(bar, 1, top, visible, total, self.bar.axis == Axis::Horizontal, thumb_min)
    }

    /// How far to scroll for the span `r` to show in `view` (both top, bottom), its top first.
    pub fn reveal(view: (i32, i32), r: (i32, i32)) -> i32 {
        if r.0 < view.0 {
            r.0 - view.0
        } else if r.1 > view.1 {
            (r.1 - view.1).min(r.0 - view.0)
        } else {
            0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::classic::widgets::{bar_hit, scrollbar_parts};
    use crate::raster::Rect;

    /// The thumb is 23 px of the 77 px track.
    fn bar(top: usize) -> ScrollParts {
        scrollbar_parts(Rect::new(0, 0, 16, 109), 1, top, 6, 20, false, 8)
    }

    #[test]
    fn a_row_bars_held_arrow_repeats_only_while_the_pointer_is_on_it() {
        let mut b = RowBar::default();
        let t0 = Instant::now();
        assert_eq!(b.press(BarHit::Forward).by(1, 6), 1, "the press steps a row");
        assert!(b.holding());
        assert_eq!(b.tick(t0), 0, "the first tick sets the pause");
        assert_eq!(b.tick(t0 + REPEAT_AFTER), 1);
        b.hover(Some(BarHit::PageForward));
        assert_eq!(b.tick(t0 + REPEAT_AFTER + REPEAT_EVERY), 0, "off the arrow");
        b.hover(Some(BarHit::Forward));
        assert_eq!(b.tick(t0 + REPEAT_AFTER + 2 * REPEAT_EVERY), 1);
        assert!(b.release());
        assert!(!b.holding());
        assert_eq!(b.tick(t0 + REPEAT_AFTER + 3 * REPEAT_EVERY), 0);
        b.press(BarHit::Back);
        b.hover(None);
        assert_eq!((b.ticking(), b.lit()), (true, None), "off the bar");
        assert_eq!(b.press(BarHit::PageBack).by(1, 6), -6, "the track pages");
        assert!(!b.holding(), "the track holds nothing");
        b.press(BarHit::Forward);
        assert!(b.leave());
        assert!(!b.ticking() && b.lit().is_none());
    }

    #[test]
    fn a_row_bar_lights_the_part_under_the_pointer_and_the_held_thumb_off_it() {
        let mut b = RowBar::default();
        assert!(b.hover(Some(BarHit::Forward)));
        assert_eq!(b.lit(), Some((ScrollHit::Forward, Interaction::Hot)));
        assert!(!b.hover(Some(BarHit::Forward)), "unchanged");
        assert!(b.leave());
        assert_eq!(b.lit(), None);
        b.press(BarHit::Thumb(4)).by(1, 6);
        b.hover(None);
        assert_eq!(
            b.lit(),
            Some((ScrollHit::Thumb, Interaction::Pressed)),
            "a held thumb stays pressed off the bar"
        );
        b.release();
        assert_eq!(b.lit(), None);
        b.press(BarHit::Back).by(1, 6);
        assert!(b.ticking());
        b.hover(Some(BarHit::PageForward));
        assert_eq!(b.lit(), None, "a held arrow with the pointer off it");
        b.release();
        assert!(!b.ticking());
    }

    #[test]
    fn a_row_bars_grabbed_thumb_scrolls_to_the_last_row_at_the_bars_end() {
        let p = bar(0);
        let thumb = p.thumb.unwrap();
        let mut b = RowBar::default();
        assert_eq!(b.press(bar_hit(&p, 8, thumb.y + 5, false)).by(1, 6), 0);
        assert_eq!(b.drag(&p, (0, 500), 6, 20), Some(14), "past the end holds the last page");
        assert_eq!(b.drag(&p, (0, -500), 6, 20), Some(0));
        assert!(b.release());
        assert_eq!(b.drag(&p, (0, 500), 6, 20), None, "released");
    }

    #[test]
    fn a_grabbed_thumb_follows_the_pointer_along_the_bar() {
        let p = bar(0);
        let thumb = p.thumb.unwrap();
        let mut d = ThumbDrag::default();
        let hit = bar_hit(&p, 8, thumb.y + 5, false);
        assert_eq!(hit, BarHit::Thumb(5));
        assert_eq!(d.press(Axis::Vertical, hit), Press::Grab);
        assert_eq!(d.pos(Axis::Vertical, &p, (8, thumb.y + 5), 6, 20), Some(0));
        // Half the 54 px span down is half the 14 rows past the first.
        assert_eq!(d.pos(Axis::Vertical, &p, (8, thumb.y + 5 + 27), 6, 20), Some(7));
        assert_eq!(d.pos(Axis::Vertical, &p, (8, thumb.y + 5 + 54), 6, 20), Some(14));
        assert_eq!(d.grab(Axis::Vertical), Some(5));
        assert_eq!(d.grab(Axis::Horizontal), None, "only the bar it grabbed");
        assert_eq!(d.pos(Axis::Horizontal, &p, (8, 60), 6, 20), None);
    }

    #[test]
    fn the_drag_carries_on_off_the_bar_until_the_release() {
        let p = bar(0);
        let mut d = ThumbDrag::default();
        d.press(Axis::Vertical, BarHit::Thumb(5));
        // Off to the side the pointer still steers; past an end it holds the thumb there.
        assert_eq!(d.pos(Axis::Vertical, &p, (300, 16 + 5 + 27), 6, 20), Some(7));
        assert_eq!(d.pos(Axis::Vertical, &p, (-40, 900), 6, 20), Some(14));
        assert_eq!(d.pos(Axis::Vertical, &p, (-40, -900), 6, 20), Some(0));
        assert!(d.holding());
        assert!(d.release(), "a held thumb lets go");
        assert_eq!(d.pos(Axis::Vertical, &p, (8, 60), 6, 20), None);
        assert!(!d.release(), "nothing left to let go");
    }

    #[test]
    fn the_track_pages_and_the_arrows_step_a_line() {
        let p = bar(7);
        let thumb = p.thumb.unwrap();
        let mut d = ThumbDrag::default();
        let before = bar_hit(&p, 8, thumb.y - 2, false);
        let after = bar_hit(&p, 8, thumb.bottom() + 2, false);
        assert_eq!(d.press(Axis::Vertical, before), Press::Pages(-1));
        assert_eq!(d.press(Axis::Vertical, after), Press::Pages(1));
        assert_eq!(Press::Pages(1).by(1, 6), 6, "a page is the rows in view");
        assert_eq!(d.press(Axis::Vertical, bar_hit(&p, 8, 3, false)), Press::Lines(-1));
        assert_eq!(Press::Lines(-1).by(1, 6), -1);
        assert_eq!(Press::Grab.by(1, 6), 0, "the thumb moves nothing");
        assert!(!d.holding(), "no press but the thumb's grabs");
    }

    #[test]
    fn reveal_scrolls_as_little_as_shows_a_span_whole() {
        assert_eq!(PageScroll::reveal((100, 300), (120, 140)), 0, "in view");
        assert_eq!(PageScroll::reveal((100, 300), (80, 120)), -20, "above");
        assert_eq!(PageScroll::reveal((100, 300), (280, 330)), 30, "below");
        assert_eq!(PageScroll::reveal((100, 300), (150, 500)), 50, "taller: its top");
    }

    #[test]
    fn a_press_off_the_thumb_lets_go_of_the_held_one() {
        let mut d = ThumbDrag::default();
        d.press(Axis::Horizontal, BarHit::Thumb(3));
        assert_eq!(d.grab(Axis::Horizontal), Some(3));
        d.press(Axis::Vertical, BarHit::PageForward);
        assert!(!d.holding());
    }
}
