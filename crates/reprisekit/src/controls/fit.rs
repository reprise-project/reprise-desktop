//! Room for measured text in a form laid out in fixed px: a label or a combo's value wider
//! than its rect, or a label ending nearer the next control on its row than [`GAP`], takes the
//! space to its right, and when that is not enough the column of controls right of it moves
//! over. A push button whose label does not fit widens into the room beside it on its row, then
//! into what the next push button has to spare. Widths only change where the text does not fit,
//! and a label or button that cannot get all the room it needs leaves the layout as it was.
//! The items a scrolled form keeps in place lay out apart from the ones it scrolls: neither is on
//! the other's rows. A scrolled field or combo reaches only as far right as the scrolled items
//! do, so a column of them keeps one right edge; other scrolled items reach no further right
//! than the view shows.

use crate::raster::Rect;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// Left-aligned text `need` px wide.
    Text { need: i32 },
    /// Right-aligned text `need` px wide: it widens left, into the room after the control
    /// before it on its row.
    TextRight { need: i32 },
    /// A control that can give up width at its left edge (an edit, a combo, a list, a
    /// trackbar, a spinner with its field), whose value wants `need` px of width (0 for no
    /// value of its own).
    Stretch { need: i32 },
    /// A control of fixed width: it moves with its column.
    Fixed,
    /// A push button whose label takes `need` px: it holds its place, and a column it is in
    /// does not move.
    Button { need: i32 },
    /// A group box. The items inside it reach at most its right edge less the pad.
    Group,
    /// Drawn on or under other items (a group title, a break in a line, a rule): in no row.
    Apart,
}

/// The px kept before the next control on a row, at 100% text.
pub(crate) const GAP: i32 = 4;
/// The px kept inside a group box's right edge, at 100% text.
pub(crate) const PAD: i32 = 6;
/// The px a push button keeps each side of its label's ink: a styled button's content margin.
pub(crate) const BUTTON_PAD: i32 = 4;

/// Where text on item `i`'s row starting at `from` may run to in `rects`: the next control on
/// the row starting right of `from`, or item `i`'s group box's right edge less `pad`. A control
/// at `from` itself (a check box label's second line) is the text's own.
pub(crate) fn limit(
    rects: &[Rect],
    kinds: &[Kind],
    scroll: Scroll<'_>,
    i: usize,
    from: i32,
    pad: i32,
) -> i32 {
    stop(rects, kinds, scroll, i, from, pad).unwrap_or_else(|| {
        let f = Fit {
            out: rects.to_vec(),
            kinds,
            scroll,
            gap: 0,
            pad,
        };
        f.bound(i)
    })
}

/// The left edge of the nearest control right of item `i`'s left edge on its row.
pub(crate) fn next_x(rects: &[Rect], kinds: &[Kind], scroll: Scroll<'_>, i: usize) -> Option<i32> {
    let f = Fit {
        out: rects.to_vec(),
        kinds,
        scroll,
        gap: 0,
        pad: 0,
    };
    f.next(i).map(|j| rects[j].x)
}

/// What text on item `i`'s row starting at `from` runs into, as [`limit`] finds it, or `None`
/// for text outside any group box with no control after it.
pub(crate) fn stop(
    rects: &[Rect],
    kinds: &[Kind],
    scroll: Scroll<'_>,
    i: usize,
    from: i32,
    pad: i32,
) -> Option<i32> {
    let f = Fit {
        out: rects.to_vec(),
        kinds,
        scroll,
        gap: 0,
        pad,
    };
    (0..rects.len())
        .filter(|&j| f.row(i, j) && rects[j].x > from)
        .map(|j| rects[j].x)
        .min()
        .or_else(|| f.group(i).map(|g| rects[g].right() - pad))
}

/// What a scrolled form tells the fit: per item whether it is kept in place (empty for a form
/// that does not scroll), and the right edge of the view the other items show through.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Scroll<'a> {
    pub kept: &'a [bool],
    pub view_right: Option<i32>,
}

impl Kind {
    fn in_rows(self) -> bool {
        !matches!(self, Kind::Group | Kind::Apart)
    }
}

/// The rects `rects` take with every text and value given the width it needs where there is
/// room: `gap` px is kept before the next control on a row, and `pad` px inside a group box's
/// right edge.
pub(crate) fn fit(
    rects: &[Rect],
    kinds: &[Kind],
    scroll: Scroll<'_>,
    gap: i32,
    pad: i32,
) -> Vec<Rect> {
    let mut f = Fit {
        out: rects.to_vec(),
        kinds,
        scroll,
        gap,
        pad,
    };
    for (i, &kind) in kinds.iter().enumerate() {
        if let Kind::Text { need } = kind
            && need > f.text_room(i)
        {
            f.text(i, need);
        }
    }
    for (i, &kind) in kinds.iter().enumerate() {
        if let Kind::Stretch { need } = kind
            && need > f.out[i].width
        {
            f.stretch(i, need);
        }
    }
    for (i, &kind) in kinds.iter().enumerate() {
        if let Kind::TextRight { need } = kind
            && need > f.out[i].width
            && f.out[i].right() - f.left_limit(i) >= need
        {
            f.out[i].x = f.out[i].right() - need;
            f.out[i].width = need;
        }
    }
    for (i, &kind) in kinds.iter().enumerate() {
        if let Kind::Button { need } = kind
            && need > f.out[i].width
        {
            f.button(i, need);
        }
    }
    f.out
}

struct Fit<'a> {
    out: Vec<Rect>,
    kinds: &'a [Kind],
    scroll: Scroll<'a>,
    gap: i32,
    pad: i32,
}

impl Fit<'_> {
    fn kept(&self, i: usize) -> bool {
        self.scroll.kept.get(i).copied().unwrap_or(false)
    }

    /// Whether items `a` and `b` are both kept in place or both scroll.
    fn side(&self, a: usize, b: usize) -> bool {
        self.kept(a) == self.kept(b)
    }

    /// The px text item `i` may fill: its rect, and no closer than the gap to the next control.
    fn text_room(&self, i: usize) -> i32 {
        let w = self.out[i].width;
        self.next(i)
            .map_or(w, |j| w.min(self.out[j].x - self.gap - self.out[i].x))
    }

    /// Gives text item `i` the `need` px it takes, or leaves the layout as it was when that
    /// room cannot be made: a label cut a few px later reads no better.
    fn text(&mut self, i: usize, need: i32) {
        let before = self.out.clone();
        if let Some(j) = self.next(i) {
            let short = need - (self.out[j].x - self.gap - self.out[i].x);
            if short > 0 {
                self.shift_column(j, short);
            }
        }
        if self.limit(i) - self.out[i].x >= need {
            self.out[i].width = need;
        } else {
            self.out = before;
        }
    }

    /// Widens push button `i` to the `need` px its label takes: into the room right of it, then
    /// left of it, then into what the push button after it on its row has beyond its own need,
    /// which moves that button's left edge over. Leaves the layout as it was when that is short.
    fn button(&mut self, i: usize, need: i32) {
        let before = self.out.clone();
        let mut short = need - self.out[i].width;
        let right = (self.limit(i) - self.out[i].right()).clamp(0, short);
        self.out[i].width += right;
        short -= right;
        let left = (self.out[i].x - self.left_limit(i)).clamp(0, short);
        self.out[i].x -= left;
        self.out[i].width += left;
        short -= left;
        if short > 0
            && let Some(j) = self.next(i)
            && let Kind::Button { need: own } = self.kinds[j]
        {
            let spare = (self.out[j].width - own).clamp(0, short);
            self.out[j].x += spare;
            self.out[j].width -= spare;
            self.out[i].width += spare;
            short -= spare;
        }
        if short > 0 {
            self.out = before;
        }
    }

    /// Where item `i`'s left edge may run to: past the previous control on its row (a label's
    /// text, not its rect) and the gap, or its group box's left edge plus the pad, or outside
    /// any group the leftmost edge in the form.
    fn left_limit(&self, i: usize) -> i32 {
        let prev = (0..self.out.len())
            .filter(|&j| self.row(i, j) && self.out[j].x < self.out[i].x)
            .map(|j| {
                let used = match self.kinds[j] {
                    Kind::Text { need } => need.min(self.out[j].width),
                    _ => self.out[j].width,
                };
                self.out[j].x + used + self.gap
            })
            .max();
        prev.unwrap_or_else(|| match self.group(i) {
            Some(g) => self.out[g].x + self.pad,
            None => (0..self.out.len())
                .filter(|&k| self.kinds[k] != Kind::Apart)
                .map(|k| self.out[k].x)
                .min()
                .unwrap_or(0),
        })
    }

    /// Widens stretching item `i` towards the `need` px its value takes: into the gap before
    /// the next control on its row, moving that control's column over when the gap is short.
    fn stretch(&mut self, i: usize, need: i32) {
        if let Some(j) = self.next(i) {
            let short = need - (self.out[j].x - self.gap - self.out[i].x);
            if short > 0 {
                self.shift_column(j, short);
            }
        }
        let room = self.limit(i) - self.out[i].x;
        self.out[i].width = need.min(room).max(self.out[i].width);
    }

    /// Moves the column item `j` starts `d` px right, unless that moves a push button, pushes
    /// a control that keeps its width past its bound or narrows a stretching one below the
    /// width its value needs. A label pushed past its bound ends there if its text still fits.
    fn shift_column(&mut self, j: usize, d: i32) {
        let before = self.out.clone();
        let bounds: Vec<i32> = (0..before.len()).map(|k| self.bound(k)).collect();
        self.shift_column_by(j, d);
        for (k, &bound) in bounds.iter().enumerate() {
            let r = &mut self.out[k];
            if let Kind::Text { need } = self.kinds[k]
                && *r != before[k]
                && r.right() > bound
                && r.x + need <= bound
            {
                r.width = bound - r.x;
            }
        }
        let blocked = (0..self.out.len()).any(|k| {
            self.out[k] != before[k]
                && match self.kinds[k] {
                    Kind::Button { .. } => true,
                    Kind::Stretch { need } => self.out[k].width < need.min(before[k].width),
                    _ => self.out[k].right() > bounds[k],
                }
        });
        if blocked {
            self.out = before;
        }
    }

    /// Where item `i`'s right edge may run to: the next control on its row less the gap,
    /// or its bound.
    fn limit(&self, i: usize) -> i32 {
        match self.next(i) {
            Some(j) => self.out[j].x - self.gap,
            None => self.bound(i),
        }
    }

    fn row(&self, a: usize, b: usize) -> bool {
        let (p, q) = (self.out[a], self.out[b]);
        a != b
            && self.side(a, b)
            && self.kinds[a].in_rows()
            && self.kinds[b].in_rows()
            && p.y < q.bottom()
            && q.y < p.bottom()
    }

    /// The nearest control starting right of item `i`'s left edge on its row.
    fn next(&self, i: usize) -> Option<usize> {
        (0..self.out.len())
            .filter(|&j| self.row(i, j) && self.out[j].x > self.out[i].x)
            .min_by_key(|&j| self.out[j].x)
    }

    /// The innermost group box holding item `i`.
    fn group(&self, i: usize) -> Option<usize> {
        let r = self.out[i];
        (0..self.out.len())
            .filter(|&g| g != i && self.kinds[g] == Kind::Group && self.side(i, g))
            .filter(|&g| {
                let b = self.out[g];
                b.x <= r.x && b.y <= r.y && r.right() <= b.right() && r.bottom() <= b.bottom()
            })
            .min_by_key(|&g| self.out[g].width as i64 * self.out[g].height as i64)
    }

    /// How far right item `i` may reach: its group box's right edge less the pad, or outside
    /// any group the rightmost edge in the form. A scrolled item stops at the rightmost scrolled
    /// edge if it stretches, else at the view's right edge unless a scrolled item reaches past.
    fn bound(&self, i: usize) -> i32 {
        if let Some(g) = self.group(i) {
            return self.out[g].right() - self.pad;
        }
        let right = |side: bool| {
            (0..self.out.len())
                .filter(|&k| self.kinds[k] != Kind::Apart && (!side || self.side(i, k)))
                .map(|k| self.out[k].right())
                .max()
                .unwrap_or(0)
        };
        match self.scroll.view_right {
            Some(_) if !self.kept(i) && matches!(self.kinds[i], Kind::Stretch { .. }) => {
                right(true)
            }
            Some(v) if !self.kept(i) => right(true).max(right(false).min(v)),
            _ => right(false),
        }
    }

    /// Moves every control left-aligned with item `j` in its group `d` px right.
    fn shift_column_by(&mut self, j: usize, d: i32) {
        let (x, group) = (self.out[j].x, self.group(j));
        let column: Vec<usize> = (0..self.out.len())
            .filter(|&k| {
                self.kinds[k].in_rows()
                    && self.side(j, k)
                    && self.out[k].x == x
                    && self.group(k) == group
            })
            .collect();
        let mut moved = vec![false; self.out.len()];
        for k in column {
            self.shift(k, d, &mut moved);
        }
    }

    /// Moves item `k`'s left edge `d` px right. A stretching control keeps its right edge
    /// (a combo then widens again where its value needs it); any other moves whole, and what
    /// follows it on its row moves only as far as it must to stay the gap clear of it.
    fn shift(&mut self, k: usize, d: i32, moved: &mut [bool]) {
        if moved[k] {
            return;
        }
        moved[k] = true;
        self.out[k].x += d;
        if matches!(self.kinds[k], Kind::Stretch { .. }) {
            self.out[k].width = (self.out[k].width - d).max(0);
            return;
        }
        let right = self.out[k].right() - d;
        let follower = (0..self.out.len())
            .filter(|&f| !moved[f] && self.row(k, f) && self.out[f].x >= right - 1)
            .min_by_key(|&f| self.out[f].x);
        if let Some(f) = follower {
            let spare = (self.out[f].x - right - self.gap).max(0);
            if d > spare {
                self.shift(f, d - spare, moved);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect::new(x, y, w, h)
    }

    #[test]
    fn a_layout_whose_text_fits_is_unchanged() {
        let rects = [r(0, 0, 200, 100), r(12, 20, 80, 13), r(92, 16, 100, 21)];
        let kinds = [
            Kind::Group,
            Kind::Text { need: 76 },
            Kind::Stretch { need: 90 },
        ];
        assert_eq!(
            fit(&rects, &kinds, Scroll::default(), GAP, PAD),
            rects.to_vec()
        );
    }

    #[test]
    fn a_label_that_fits_its_rect_keeps_the_gap_before_its_field() {
        let rects = [
            r(7, 12, 74, 20),
            r(81, 12, 171, 20),
            r(7, 40, 74, 20),
            r(81, 40, 171, 20),
        ];
        let kinds = [
            Kind::Text { need: 50 },
            Kind::Stretch { need: 0 },
            Kind::Text { need: 73 },
            Kind::Stretch { need: 0 },
        ];
        let out = fit(&rects, &kinds, Scroll::default(), GAP, PAD);
        assert_eq!(out[3], r(84, 40, 168, 20), "3 px short of the gap");
        assert_eq!(out[1], r(84, 12, 168, 20), "the column moves as one");
        assert_eq!(out[2], r(7, 40, 73, 20), "the label ends at its text");
    }

    #[test]
    fn a_value_column_at_the_form_edge_moves_inside_it() {
        // Label, value to the form's right edge; label, check box, a button far right of it.
        let rects = [
            r(21, 0, 73, 13),
            r(94, 0, 245, 13),
            r(21, 26, 73, 13),
            r(94, 27, 13, 13),
            r(234, 23, 105, 23),
        ];
        let kinds = [
            Kind::Text { need: 72 },
            Kind::Text { need: 40 },
            Kind::Text { need: 50 },
            Kind::Fixed,
            Kind::Button { need: 60 },
        ];
        let out = fit(&rects, &kinds, Scroll::default(), GAP, PAD);
        assert_eq!(
            out[1],
            r(97, 0, 242, 13),
            "the value ends at the form's edge"
        );
        assert_eq!(
            out[3],
            r(97, 27, 13, 13),
            "the check box moves with the column"
        );
        assert_eq!(out[4], rects[4], "the button keeps its place");
    }

    #[test]
    fn a_label_widens_into_the_gap_before_its_field() {
        let rects = [r(12, 20, 70, 13), r(90, 16, 100, 21)];
        let kinds = [Kind::Text { need: 74 }, Kind::Stretch { need: 0 }];
        let out = fit(&rects, &kinds, Scroll::default(), GAP, PAD);
        assert_eq!(out[0], r(12, 20, 74, 13));
        assert_eq!(out[1], rects[1], "the field keeps its place");
    }

    #[test]
    fn a_wide_label_moves_its_column_and_the_fields_keep_their_right_edge() {
        // Two rows in a group: label + combo to the group's content edge, then label + combo.
        let rects = [
            r(0, 0, 200, 80),
            r(12, 20, 80, 13),
            r(92, 16, 96, 21),
            r(12, 46, 80, 13),
            r(92, 42, 96, 21),
        ];
        let kinds = [
            Kind::Group,
            Kind::Text { need: 70 },
            Kind::Stretch { need: 0 },
            Kind::Text { need: 90 },
            Kind::Stretch { need: 0 },
        ];
        let out = fit(&rects, &kinds, Scroll::default(), GAP, PAD);
        assert_eq!(out[3], r(12, 46, 90, 13));
        assert_eq!(out[4], r(106, 42, 82, 21), "14 px over, right edge kept");
        assert_eq!(out[2], r(106, 16, 82, 21), "the column moves as one");
        assert_eq!(out[1], rects[1]);
    }

    #[test]
    fn a_spinner_moves_with_the_units_after_it() {
        let rects = [
            r(0, 0, 300, 80),
            r(12, 20, 100, 13),
            r(116, 16, 50, 20),
            r(170, 20, 30, 13),
        ];
        let kinds = [
            Kind::Group,
            Kind::Text { need: 110 },
            Kind::Fixed,
            Kind::Text { need: 12 },
        ];
        let out = fit(&rects, &kinds, Scroll::default(), GAP, PAD);
        assert_eq!(out[1].width, 110);
        assert_eq!(out[2], r(126, 16, 50, 20));
        assert_eq!(out[3], r(180, 20, 30, 13));
    }

    #[test]
    fn a_label_alone_on_its_row_widens_up_to_the_group_pad() {
        let rects = [r(0, 0, 200, 80), r(12, 20, 160, 13)];
        let widened = fit(
            &rects,
            &[Kind::Group, Kind::Text { need: 170 }],
            Scroll::default(),
            GAP,
            PAD,
        );
        assert_eq!(widened[1].width, 170);
        let kinds = [Kind::Group, Kind::Text { need: 190 }];
        assert_eq!(
            fit(&rects, &kinds, Scroll::default(), GAP, PAD),
            rects.to_vec(),
            "past 6 px inside the box's right edge, nothing moves"
        );
    }

    #[test]
    fn a_combo_widens_to_its_widest_value_where_there_is_room() {
        let rects = [
            r(0, 0, 200, 80),
            r(12, 16, 100, 21),
            r(12, 46, 100, 21),
            r(150, 42, 30, 20),
        ];
        let kinds = [
            Kind::Group,
            Kind::Stretch { need: 130 },
            Kind::Stretch { need: 160 },
            Kind::Fixed,
        ];
        let out = fit(&rects, &kinds, Scroll::default(), GAP, PAD);
        assert_eq!(out[1].width, 130);
        assert_eq!(out[2].width, 134, "up to the gap before the next control");
    }

    #[test]
    fn a_scrolled_combo_widens_only_to_the_scrolled_items_edge() {
        let rects = [
            r(0, 0, 100, 21),
            r(0, 30, 200, 100),
            r(150, 120, 75, 23),
            r(230, 120, 75, 23),
        ];
        let kinds = [
            Kind::Stretch { need: 280 },
            Kind::Stretch { need: 0 },
            Kind::Button { need: 60 },
            Kind::Button { need: 60 },
        ];
        let scroll = Scroll {
            kept: &[false, false, true, true],
            view_right: Some(220),
        };
        let out = fit(&rects, &kinds, scroll, GAP, PAD);
        assert_eq!(
            out[0],
            r(0, 0, 200, 21),
            "the list's right edge, not the view's or the buttons'"
        );
        let wide = [rects[0], r(0, 30, 300, 100), rects[2], rects[3]];
        assert_eq!(
            fit(&wide, &kinds, scroll, GAP, PAD)[0].width,
            280,
            "a list scrolled across makes the room"
        );
        assert_eq!(
            fit(&rects, &kinds, Scroll::default(), GAP, PAD)[0].width,
            280
        );
    }

    #[test]
    fn a_scrolled_label_widens_up_to_the_views_right_edge() {
        let rects = [r(10, 0, 180, 13), r(150, 120, 75, 23), r(230, 120, 75, 23)];
        let kinds = |need| {
            [
                Kind::Text { need },
                Kind::Button { need: 60 },
                Kind::Button { need: 60 },
            ]
        };
        let scroll = Scroll {
            kept: &[false, true, true],
            view_right: Some(220),
        };
        let out = fit(&rects, &kinds(210), scroll, GAP, PAD);
        assert_eq!(out[0], r(10, 0, 210, 13), "past the scrolled items' edge");
        let out = fit(&rects, &kinds(211), scroll, GAP, PAD);
        assert_eq!(out[0], rects[0], "1 px past the view, nothing moves");
        let out = fit(&rects, &kinds(211), Scroll::default(), GAP, PAD);
        assert_eq!(out[0].width, 211);
    }

    #[test]
    fn a_kept_button_with_nothing_kept_before_it_widens_left_to_the_form_edge() {
        let rects = [r(10, 0, 200, 13), r(150, 120, 40, 23), r(196, 120, 75, 23)];
        let kinds = [
            Kind::Text { need: 0 },
            Kind::Button { need: 60 },
            Kind::Button { need: 60 },
        ];
        let scroll = Scroll {
            kept: &[false, true, true],
            view_right: Some(271),
        };
        let out = fit(&rects, &kinds, scroll, GAP, PAD);
        assert_eq!(out[1], r(132, 120, 60, 23), "2 px right, 18 px left");
        assert_eq!(out[2], rects[2]);
    }

    #[test]
    fn kept_and_scrolled_items_are_never_on_one_row() {
        let rects = [r(0, 0, 80, 13), r(0, 30, 150, 20), r(70, 0, 75, 23)];
        let kinds = [
            Kind::Text { need: 100 },
            Kind::Stretch { need: 0 },
            Kind::Button { need: 60 },
        ];
        let scroll = Scroll {
            kept: &[false, false, true],
            view_right: None,
        };
        let out = fit(&rects, &kinds, scroll, GAP, PAD);
        assert_eq!(out[0].width, 100, "the label runs under the kept button");
        assert_eq!(out[2], rects[2]);
        assert_eq!(
            fit(&rects, &kinds, Scroll::default(), GAP, PAD)[0].width,
            80
        );
    }

    #[test]
    fn a_combo_short_of_room_narrows_the_field_after_it() {
        let rects = [r(0, 0, 200, 80), r(12, 16, 75, 21), r(97, 16, 79, 21)];
        let kinds = [
            Kind::Group,
            Kind::Stretch { need: 87 },
            Kind::Stretch { need: 50 },
        ];
        let out = fit(&rects, &kinds, Scroll::default(), GAP, PAD);
        assert_eq!(out[1], r(12, 16, 87, 21));
        assert_eq!(out[2], r(103, 16, 73, 21), "right edge kept");
        let kinds = [
            Kind::Group,
            Kind::Stretch { need: 87 },
            Kind::Stretch { need: 76 },
        ];
        let out = fit(&rects, &kinds, Scroll::default(), GAP, PAD);
        assert_eq!(
            out[2], rects[2],
            "a field is not narrowed below its own value"
        );
        assert_eq!(out[1].width, 81, "up to the gap");
    }

    #[test]
    fn a_control_at_the_form_edge_holds_its_column() {
        let rects = [r(10, 20, 100, 13), r(114, 16, 75, 23)];
        let kinds = [Kind::Text { need: 130 }, Kind::Fixed];
        let out = fit(&rects, &kinds, Scroll::default(), GAP, PAD);
        assert_eq!(out[1], rects[1], "the control keeps the form's right edge");
        assert_eq!(out[0].width, 100);
    }

    #[test]
    fn a_push_button_holds_its_place() {
        let rects = [r(0, 0, 300, 80), r(10, 20, 100, 13), r(114, 16, 75, 23)];
        let kinds = [
            Kind::Group,
            Kind::Text { need: 130 },
            Kind::Button { need: 60 },
        ];
        let out = fit(&rects, &kinds, Scroll::default(), GAP, PAD);
        assert_eq!(out[2], rects[2]);
        assert_eq!(out[1].width, 100);
    }

    #[test]
    fn a_right_aligned_value_widens_left_up_to_the_text_before_it() {
        let rects = [r(37, 0, 60, 13), r(103, 0, 80, 13)];
        let kinds = |need| [Kind::Text { need: 35 }, Kind::TextRight { need }];
        let out = fit(&rects, &kinds(85), Scroll::default(), GAP, PAD);
        assert_eq!(out[1], r(98, 0, 85, 13), "the right edge holds");
        assert_eq!(out[0], rects[0]);
        let out = fit(&rects, &kinds(110), Scroll::default(), GAP, PAD);
        assert_eq!(
            out,
            rects.to_vec(),
            "past the label's text it keeps its rect"
        );
    }

    #[test]
    fn a_push_button_widens_right_then_left_then_into_the_next_ones_spare() {
        let rects = [r(10, 0, 75, 23), r(89, 0, 83, 23), r(176, 0, 120, 23)];
        let kinds = |a, b| {
            [
                Kind::Button { need: a },
                Kind::Button { need: b },
                Kind::Button { need: 120 },
            ]
        };
        let out = fit(&rects, &kinds(83, 53), Scroll::default(), GAP, PAD);
        assert_eq!(
            out[0],
            r(10, 0, 83, 23),
            "8 px from the next button's spare"
        );
        assert_eq!(out[1], r(97, 0, 75, 23), "the next keeps its right edge");
        assert_eq!(out[2], rects[2]);
        let out = fit(&rects, &kinds(83, 80), Scroll::default(), GAP, PAD);
        assert_eq!(out, rects.to_vec(), "3 px to spare is short of 8");
        let lone = [r(0, 30, 200, 23), r(125, 0, 75, 23)];
        let out = fit(
            &lone,
            &[Kind::Fixed, Kind::Button { need: 90 }],
            Scroll::default(),
            GAP,
            PAD,
        );
        assert_eq!(
            out[1],
            r(110, 0, 90, 23),
            "at the form's right edge it widens left"
        );
    }

    #[test]
    fn items_on_or_under_a_row_stay_put() {
        let rects = [
            r(0, 0, 200, 80),
            r(10, -5, 40, 13),
            r(12, 20, 80, 13),
            r(84, 16, 96, 21),
        ];
        let kinds = [
            Kind::Group,
            Kind::Apart,
            Kind::Text { need: 90 },
            Kind::Stretch { need: 0 },
        ];
        let out = fit(&rects, &kinds, Scroll::default(), GAP, PAD);
        assert_eq!(out[1], rects[1]);
        assert_eq!(out[0], rects[0]);
        assert_eq!(out[3], r(106, 16, 74, 21));
    }
}
