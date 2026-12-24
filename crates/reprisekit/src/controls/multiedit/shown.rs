//! What a view of the edit shows, so that an event can name the lines it changed: a copy from
//! before it compared with one from after ([`Shown::changed`]), whatever changed the text.

use super::*;
use crate::controls::listview::relit_bars;
use crate::pointer::Lit;

/// What [`draw`] would show of an edit: kept from [`shown`] before an event, for
/// [`Shown::changed`] after it. A drop point and text being composed are not in it.
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    /// Its `total` is left 0: only the vertical bar shows that ([`Shown::down`]).
    lay: Layout,
    m: Metrics,
    s: i32,
    face: FaceStamp,
    top: usize,
    left: i32,
    lit: Lit<(Axis, ScrollHit)>,
    /// The extents of the vertical and the horizontal bar.
    down: (usize, usize),
    across: (usize, usize),
    rows: Vec<RowShown>,
    /// The index in `rows` of a focused edit's caret.
    caret: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct RowShown {
    text: String,
    look: Look,
    /// Whether `text` starts its row.
    first: bool,
    pen: i32,
    width: i32,
    /// The bytes of `text` selected, and whether the line's break after them is.
    selected: Option<(std::ops::Range<usize>, bool)>,
}

/// The bytes `a..b` selects of the text drawn for `row`, `len` bytes from byte `off` of its line,
/// and whether the line's break after them is selected too.
pub(super) fn selected_in(
    row: &Row,
    off: usize,
    len: usize,
    (a, b): (Pos, Pos),
) -> Option<(std::ops::Range<usize>, bool)> {
    let at = |col| Pos {
        line: row.line,
        col,
    };
    if a == b || a > at(row.end) || b < at(row.start) {
        return None;
    }
    let local = |p: Pos| p.col.clamp(off, off + len) - off;
    let from = if row.line == a.line { local(a) } else { 0 };
    let to = if row.line == b.line { local(b) } else { len };
    let breaks = row.last && row.line < b.line && off + len == row.end;
    Some((from..to, breaks))
}

pub fn shown(
    text: &TextRenderer,
    m: &Metrics,
    edit: &MultiEdit,
    view: View,
    lay: &Layout,
    caret: Caret,
    s: i32,
) -> Shown {
    let selection = match caret.shows_selection() {
        true => edit.selection(),
        false => (edit.caret, edit.caret),
    };
    let down = vextent(text, m, edit.into(), lay);
    let row = |ri: usize| {
        let row = edit.row(text, m, lay.wrap, ri);
        let line = &edit.lines[row.line][row.start..row.end];
        let cut = edit.part_in_view(text, m, &row, view, lay, s);
        let (line, off, pen) = match &cut {
            Some(p) => (&line[p.bytes.clone()], row.start + p.bytes.start, p.pen),
            None => (line, row.start, 0),
        };
        RowShown {
            text: line.to_string(),
            look: edit.look(row.line),
            first: off == row.start,
            pen,
            width: cut.map_or(0, |_| edit.line_px(text, m, row.line)),
            selected: selected_in(&row, off, line.len(), selection),
        }
    };
    Shown {
        lay: Layout { total: 0, ..*lay },
        m: *m,
        s,
        face: text.face_stamp(),
        top: view.top,
        left: view.left,
        lit: view.bars.lit(),
        down,
        across: hextent(text, m, edit.into(), lay, s),
        rows: (view.top..down.1.min(view.top + lay.rows))
            .map(row)
            .collect(),
        caret: (edit.row_of(text, m, lay.wrap, edit.caret))
            .checked_sub(view.top)
            .filter(|&i| i < lay.rows && caret.focused()),
    }
}

impl Shown {
    /// The rects that draw otherwise than when the edit showed `was`, in the px it is laid out
    /// in: the rows that differ, the bars, or the whole edit when its text scrolled or its box,
    /// its font or a bar changed. The caret's rows are always among them, as its blink starts
    /// over with a key or a press.
    pub fn changed(&self, was: &Shown, text: &TextRenderer) -> Vec<Rect> {
        let stands = |s: &Shown| (s.lay, s.m, s.s, s.top, s.left);
        if stands(self) != stands(was) || self.face != was.face {
            return vec![self.lay.frame.join(&was.lay.frame)];
        }
        let mut rects: Vec<Rect> = Vec::new();
        for i in 0..self.rows.len().max(was.rows.len()) {
            let rows = [was.rows.get(i), self.rows.get(i)];
            if rows[0] == rows[1] && ![was.caret, self.caret].contains(&Some(i)) {
                continue;
            }
            let r = rows.iter().flatten().fold(self.row_rect(i), |r, row| {
                r.join(&row.reach(self.row_rect(i), &self.m, self.s, text))
            });
            let r = r.intersect(&self.lay.inner);
            match rects.last_mut() {
                Some(last) if last.bottom() >= r.y => *last = last.join(&r),
                _ => rects.push(r),
            }
        }
        let bars = [
            (self.lay.vscroll, was.down != self.down),
            (self.lay.hscroll, was.across != self.across),
        ];
        rects.extend(bars.iter().filter(|b| b.1).filter_map(|b| b.0));
        rects.extend(relit_bars(
            was.lit,
            self.lit,
            self.lay.vscroll,
            self.lay.hscroll,
        ));
        rects
    }

    fn row_rect(&self, i: usize) -> Rect {
        let (inner, line_h) = (self.lay.inner, self.m.line_h * self.s);
        Rect::new(
            inner.x,
            inner.y + self.s + i as i32 * line_h,
            inner.width,
            line_h,
        )
    }
}

impl RowShown {
    /// The rows of px this row draws on when it sits at `r`: its ink may run past it, and a
    /// selection a px below it. Ink at a higher output scale ends within a px of that at 1x.
    fn reach(&self, r: Rect, m: &Metrics, s: i32, text: &TextRenderer) -> Rect {
        let shown = expand(&self.text, m.tab_cols);
        let (above, below) = (self.look.apply(text)).ink_past(r, &shown, m.bold, m.font_px, 1);
        let (above, below) = (above + 2 * s, below + 2 * s);
        Rect::new(r.x, r.y - above, r.width, r.height + above + below)
    }
}
