//! A marquee drag over the view, armed by a press on its background.

use super::layout::cell_parts;
use super::{Layout, Mode, ShellView, cells_area, hstep, scroll};
use crate::raster::Rect;
use crate::selection;
use crate::text::TextRenderer;
use crate::theme::TextUnits;
use std::collections::BTreeSet;

/// How far the pointer moves from the press before the band shows.
pub const MARQUEE_SLOP: i32 = 4;

/// Once the pointer has moved [`MARQUEE_SLOP`] px from the press, the band from the press to the
/// pointer selects the entries whose picture or name it touches; with Ctrl it toggles them against the selection the
/// press found. The press's corner stays on the content while the view scrolls.
#[derive(Clone, Debug, PartialEq)]
pub struct MarqueeDrag {
    /// The press, from the first cell's corner as laid out then (the body's for an empty view).
    from: (i32, i32),
    to: (i32, i32),
    pub base: BTreeSet<usize>,
    /// The keyboard's entry at the press, where it stays while the band touches nothing.
    focus: Option<usize>,
    ctrl: bool,
    shown: bool,
}

/// The end of `rows` that `at` lies past, the way to scroll there: sideways when `across`.
fn past(rows: Rect, at: (i32, i32), across: bool) -> Option<i32> {
    let (at, low, high) = match across {
        true => (at.0, rows.x, rows.right()),
        false => (at.1, rows.y, rows.bottom()),
    };
    match at {
        _ if at < low => Some(-1),
        _ if at >= high => Some(1),
        _ => None,
    }
}

/// How near an end of the rows a drag scrolls them, in 100% px.
const DROP_EDGE: i32 = 24;

/// The way a drag of files at `at` on `rows` scrolls them ([`past`]) by resting near their end.
pub(crate) fn drop_edge_of(rows: Rect, at: (i32, i32), across: bool, u: TextUnits) -> Option<i32> {
    let near = u.len(DROP_EDGE);
    let inner = match across {
        true => Rect::new(rows.x + near, rows.y, rows.width - 2 * near, rows.height),
        false => Rect::new(rows.x, rows.y + near, rows.width, rows.height - 2 * near),
    };
    past(inner, at, across).filter(|_| rows.contains(at.0, at.1))
}

/// [`drop_edge_of`] the view's rows.
pub fn drop_edge(sv: &ShellView, lay: &Layout, at: (i32, i32)) -> Option<i32> {
    drop_edge_of(cells_area(sv, lay), at, sv.mode == Mode::List, lay.controls.text)
}

/// The first cell's top left, which moves with the content.
fn origin(lay: &Layout) -> (i32, i32) {
    let r = lay.cells.first().copied().unwrap_or(lay.body);
    (r.x, r.y)
}

impl MarqueeDrag {
    /// A press at `at` on the background of `sv` laid out as `lay`, Ctrl held with `ctrl`.
    pub fn press(sv: &ShellView, lay: &Layout, at: (i32, i32), ctrl: bool) -> MarqueeDrag {
        let o = origin(lay);
        MarqueeDrag {
            from: (at.0 - o.0, at.1 - o.1),
            to: at,
            base: sv.selection.set.clone(),
            focus: sv.selection.focus,
            ctrl,
            shown: false,
        }
    }

    /// True when the view draws differently.
    pub fn motion(
        &mut self,
        sv: &mut ShellView,
        lay: &Layout,
        at: (i32, i32),
        text: &TextRenderer,
        px: u32,
    ) -> bool {
        self.to = at;
        let o = origin(lay);
        let from = (self.from.0 + o.0, self.from.1 + o.1);
        if !self.shown
            && (at.0 - from.0).abs() < MARQUEE_SLOP
            && (at.1 - from.1).abs() < MARQUEE_SLOP
        {
            return false;
        }
        self.shown = true;
        let band = selection::band(from, at);
        let before = (sv.selection.set.clone(), sv.marquee);
        let touches = |r: &Rect| !r.intersect(&band).is_empty();
        let touched = (lay.cells.iter().enumerate())
            .filter(|(_, cell)| touches(cell))
            .filter(|&(i, cell)| {
                cell.intersect(&band) == *cell
                    || cell_parts(sv, lay, i, text, px).iter().any(touches)
            })
            .map(|(i, _)| i)
            .collect();
        sv.selection.band_select(touched, &self.base, self.ctrl);
        sv.selection.focus = sv.selection.focus.or(self.focus);
        sv.marquee = Some(band);
        before != (sv.selection.set.clone(), sv.marquee)
    }

    /// The way the view scrolls toward a pointer past the rows' edge: sideways in List, else up or
    /// down. None while the band is not up.
    pub fn edge(&self, sv: &ShellView, lay: &Layout) -> Option<i32> {
        if !self.shown {
            return None;
        }
        past(cells_area(sv, lay), self.to, sv.mode == Mode::List)
    }

    /// The view's entries took new numbers: `to` gives an entry's, or None for one that is gone.
    pub fn renumber(&mut self, to: impl Fn(usize) -> Option<usize>) {
        self.base = self.base.iter().filter_map(|&i| to(i)).collect();
        self.focus = self.focus.and_then(to);
    }

    /// True when the view scrolled: the host lays it out again and calls [`Self::follow`].
    pub fn scroll_step(&self, sv: &mut ShellView, lay: &Layout) -> bool {
        match (self.edge(sv, lay), sv.mode) {
            (Some(dir), Mode::List) => hstep(sv, dir, lay),
            (Some(dir), _) => scroll(sv, dir, lay),
            (None, _) => false,
        }
    }

    /// The band again over `lay`, the view's layout after a scroll.
    pub fn follow(
        &mut self,
        sv: &mut ShellView,
        lay: &Layout,
        text: &TextRenderer,
        px: u32,
    ) -> bool {
        self.motion(sv, lay, self.to, text, px)
    }

    /// The release: the band goes, the selection stays.
    pub fn release(self, sv: &mut ShellView) {
        sv.marquee = None;
    }

    /// Escape: the selection is the one the press found, the keyboard on its first entry or, when
    /// it is empty, where the press found it.
    pub fn cancel(self, sv: &mut ShellView) {
        sv.marquee = None;
        sv.selection.set = self.base;
        let first = sv.selection.set.iter().next().copied();
        sv.selection.focus = first.or(self.focus);
        sv.selection.anchor = first;
        sv.selection.placed = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controls::metrics::ControlMetrics;
    use crate::controls::shellview::{Entry, layout};
    use crate::raster::Rect;

    fn view(n: usize, mode: Mode) -> ShellView {
        let mut sv = ShellView { mode, ..ShellView::default() };
        sv.entries =
            (0..n).map(|i| Entry { name: format!("{i:02}.txt"), ..Entry::default() }).collect();
        sv
    }

    const BODY: Rect = Rect::new(0, 0, 200, 120);

    fn lay(sv: &ShellView) -> Layout {
        layout(sv, BODY, &ControlMetrics::default())
    }

    fn motion(m: &mut MarqueeDrag, sv: &mut ShellView, l: &Layout, at: (i32, i32)) -> bool {
        m.motion(sv, l, at, &TextRenderer::stub(11, |_| 6), 11)
    }

    #[test]
    fn the_band_shows_past_the_slop_and_selects_the_entries_it_touches() {
        let mut sv = view(30, Mode::Icons);
        let l = lay(&sv);
        let mut m = MarqueeDrag::press(&sv, &l, (1, 1), false);
        assert!(!motion(&mut m, &mut sv, &l, (2, 2)), "within the slop");
        assert!(sv.marquee.is_none());
        let past = (l.cells[1].x + 30, l.cells[0].y + 10);
        assert!(motion(&mut m, &mut sv, &l, past));
        assert_eq!(sv.selection.set, BTreeSet::from([0, 1]));
        m.release(&mut sv);
        assert!(sv.marquee.is_none());
        assert_eq!(sv.selection.set, BTreeSet::from([0, 1]), "the selection stays");
    }

    #[test]
    fn a_band_lays_out_the_names_of_the_cells_its_edge_crosses_alone() {
        use crate::controls::shellview::layout::PARTED;
        let mut sv = view(300, Mode::Icons);
        let l = lay(&sv);
        let last = *l.cells.last().unwrap();
        let mut m = MarqueeDrag::press(&sv, &l, (l.cells[0].x, l.cells[0].y), false);
        let before = PARTED.get();
        motion(&mut m, &mut sv, &l, (last.right(), last.y + 10));
        let row = l.cells.iter().filter(|c| c.y == last.y).count();
        assert_eq!(PARTED.get() - before, row, "the last row, cut by the band");
        assert_eq!(sv.selection.set.len(), 300);
    }

    #[test]
    fn ctrl_toggles_against_the_selection_the_press_found_and_escape_puts_it_back() {
        let mut sv = view(30, Mode::Icons);
        sv.selection.set = BTreeSet::from([0, 5]);
        let l = lay(&sv);
        let mut m = MarqueeDrag::press(&sv, &l, (1, 1), true);
        let c1 = l.cells[1];
        motion(&mut m, &mut sv, &l, (c1.x + 30, c1.y + 10));
        assert_eq!(sv.selection.set, BTreeSet::from([1, 5]), "0 toggled off, 1 on");
        m.cancel(&mut sv);
        assert_eq!(sv.selection.set, BTreeSet::from([0, 5]));
        assert!(sv.marquee.is_none());
    }

    #[test]
    fn a_band_touching_nothing_or_cancelled_leaves_the_keyboard_where_the_press_found_it() {
        let mut sv = view(3, Mode::List);
        let l = lay(&sv);
        let below = l.cells.iter().map(|c| c.bottom()).max().unwrap() + 10;
        assert!(below + 10 < BODY.bottom(), "bare body under the entries");
        let press = (2, below);
        let c0 = l.cells[0];
        let over = (c0.x + 2, c0.y + 2);
        let off = (press.0 + 10, press.1 + 5);
        for (pressed, kept) in [(Some(1), Some(1)), (None, None)] {
            sv.selection.focus = pressed;
            let mut m = MarqueeDrag::press(&sv, &l, press, false);
            motion(&mut m, &mut sv, &l, over);
            assert_eq!(sv.selection.focus, Some(2), "the band's last entry");
            motion(&mut m, &mut sv, &l, off);
            assert!(sv.selection.set.is_empty(), "the band let go of it");
            assert_eq!(sv.selection.focus, kept, "back where the press found it");
            m.release(&mut sv);

            let mut m = MarqueeDrag::press(&sv, &l, press, false);
            motion(&mut m, &mut sv, &l, over);
            m.cancel(&mut sv);
            assert!(sv.selection.set.is_empty());
            assert_eq!(sv.selection.focus, kept, "Escape keeps it too");
            assert_eq!(sv.selection.anchor, None);
        }
    }

    #[test]
    fn after_a_cancelled_band_the_first_arrow_moves_on_from_the_focus() {
        use crate::controls::iconview::IconMove;
        use crate::controls::shellview::step;
        let mut sv = view(3, Mode::List);
        let l = lay(&sv);
        sv.selection.enter(3);
        sv.focus_ring = true;
        let below = l.cells.iter().map(|c| c.bottom()).max().unwrap() + 10;
        let c0 = l.cells[0];
        let mut m = MarqueeDrag::press(&sv, &l, (2, below), false);
        motion(&mut m, &mut sv, &l, (c0.x + 2, c0.y + 2));
        m.cancel(&mut sv);
        assert_eq!((sv.selection.focus, sv.selection.picked()), (Some(0), None));
        assert!(step(&mut sv, IconMove::Down, &l, selection::Mods::default()));
        assert_eq!(sv.selection.picked(), Some(1));
    }

    #[test]
    fn past_the_edge_the_view_scrolls_and_the_press_corner_stays_on_its_entry() {
        let mut sv = view(60, Mode::Icons);
        let l = lay(&sv);
        let first = l.cells[0];
        let mut m = MarqueeDrag::press(&sv, &l, (first.x + 1, first.y + 1), false);
        assert_eq!(m.edge(&sv, &l), None, "no band yet");
        motion(&mut m, &mut sv, &l, (BODY.right() - 1, BODY.bottom() + 10));
        assert_eq!(m.edge(&sv, &l), Some(1));
        let before = sv.selection.set.len();
        assert!(m.scroll_step(&mut sv, &l));
        let l = lay(&sv);
        m.follow(&mut sv, &l, &TextRenderer::stub(11, |_| 6), 11);
        assert!(sv.selection.set.contains(&0), "the press's entry stays in the band");
        assert!(sv.selection.set.len() > before, "the band takes the rows scrolled in");
        let band = sv.marquee.unwrap();
        assert_eq!(band.y, l.cells[0].y + 1, "the corner moved with the content");
    }

    #[test]
    fn a_drag_scrolls_near_the_ends_of_the_rows_and_only_there() {
        for (mode, x, y, edge) in [
            (Mode::Icons, 90, 23, Some(-1)),
            (Mode::Icons, 90, 24, None),
            (Mode::Icons, 90, -24, Some(1)),
            (Mode::Icons, 90, -25, None),
            (Mode::Icons, 2, 60, None),
            (Mode::List, 2, 60, Some(-1)),
            (Mode::List, -2, 60, Some(1)),
        ] {
            let sv = view(60, mode);
            let l = lay(&sv);
            let r = cells_area(&sv, &l);
            let from = |v: i32, low: i32, high: i32| if v < 0 { high + v } else { low + v };
            let at = (from(x, r.x, r.right()), from(y, r.y, r.bottom()));
            assert_eq!(drop_edge(&sv, &l, at), edge, "{mode:?} at {x}, {y}");
            assert_eq!(drop_edge(&sv, &l, (at.0, r.bottom())), None, "{mode:?} off the rows");
        }
    }

    #[test]
    fn in_details_a_pointer_on_the_header_scrolls_up() {
        let mut sv = view(60, Mode::Details);
        sv.top = 10;
        let l = lay(&sv);
        let below = l.cells[12];
        let mut m = MarqueeDrag::press(&sv, &l, (below.x + 1, below.y + 1), false);
        motion(&mut m, &mut sv, &l, (below.x + 20, l.body.y + 2));
        assert_eq!(m.edge(&sv, &l), Some(-1));
    }

    #[test]
    fn list_scrolls_sideways() {
        let mut sv = view(60, Mode::List);
        let l = lay(&sv);
        let mut m = MarqueeDrag::press(&sv, &l, (1, 1), false);
        motion(&mut m, &mut sv, &l, (BODY.right() + 10, 40));
        assert_eq!(m.edge(&sv, &l), Some(1));
        assert!(m.scroll_step(&mut sv, &l));
        assert!(sv.left > 0);
    }
}
