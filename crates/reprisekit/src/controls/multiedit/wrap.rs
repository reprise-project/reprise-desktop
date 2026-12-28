//! Soft wrapping: the rows a [`MultiEdit`]'s lines break into at a width.

use super::{Metrics, MultiEdit, Pos};
use crate::text::{FaceStamp, TextRenderer, may_break};
use crate::textedit::words;
use std::cell::Cell;
use unicode_segmentation::UnicodeSegmentation;

thread_local! {
    static WRAPPED: Cell<usize> = const { Cell::new(0) };
}

/// The bytes [`breaks`] walked since the last call, for tests that bound a redraw's work.
#[doc(hidden)]
pub fn take_wrapped() -> usize {
    WRAPPED.with(|c| c.replace(0))
}

/// One drawn row of text: bytes `start..end` of line `line`, the whole line unless wrapping.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
    pub line: usize,
    pub start: usize,
    pub end: usize,
    /// The line's last row.
    pub last: bool,
}

impl Row {
    /// Where End and a click past the text leave the caret: before a soft-wrapped row's last
    /// cluster, as its end is where the next row starts.
    pub(super) fn end_col(self, line: &str) -> usize {
        if self.last { self.end } else { words::prev_cluster(line, self.end).max(self.start) }
    }
}

/// The advances of the ASCII characters met so far, by code, in one font, size and weight: a glyph
/// lookup for each character of a large text takes most of its wrap.
pub type Advances = [Option<i32>; 128];

fn ascii_advance(text: &TextRenderer, m: &Metrics, ascii: &mut Advances, b: u8) -> i32 {
    *ascii[usize::from(b)].get_or_insert_with(|| text.advance(char::from(b), m.bold, m.font_px))
}

/// Where `line`'s rows after the first start at `width` px: before a word crossing the edge, or
/// inside one wider than a row. Spaces ending a row hang past it; tabs stop from the row's start.
pub fn breaks(
    text: &TextRenderer,
    m: &Metrics,
    ascii: &mut Advances,
    line: &str,
    width: i32,
) -> Vec<usize> {
    WRAPPED.with(|c| c.set(c.get() + line.len()));
    if line.is_ascii() {
        return ascii_breaks(text, m, ascii, line, width);
    }
    let text = text.lang_of(line);
    let tab_cols = m.tab_cols.max(1);
    let space = text.advance(' ', m.bold, m.font_px);
    // A cluster's advance as the whole line lays it out, so joined letters wrap at their width.
    let joined = crate::text::joins(line).then(|| text.prefix_widths(line, m.bold, m.font_px));
    let at = |b: usize| {
        let widths = joined.as_deref().unwrap_or(&[(0, 0)]);
        widths[widths.partition_point(|&(e, _)| e <= b) - 1].1
    };
    let mut out = Vec::new();
    let (mut row, mut x, mut col) = (0, 0, 0);
    // The word being read: its first byte, and the row's x and column there.
    let mut word: Option<(usize, i32, usize)> = None;
    // The first bytes of the last word begun and of the one before it.
    let (mut last, mut prior) = (0, 0);
    // The row starts inside a joined word: its first letter draws in a form the widths of the
    // whole line do not hold, so where it ends it is measured drawn alone.
    let mut cut = false;
    let overflows =
        |row: usize, end: usize| text.measure(line[row..end].trim_end(), m.bold, m.font_px) > width;
    // The breaks a cut row ending at `end` takes when it overflows: before its last word
    // `word`, else inside its cut word again, until each row fits.
    let refit = |mut row: usize, end: usize, word: usize, out: &mut Vec<usize>| {
        if word > row {
            if overflows(row, end) {
                out.push(word);
            }
            return;
        }
        let end = row + line[row..end].trim_end().len();
        while overflows(row, end) && words::next_cluster(line, row) < end {
            let mut b = words::prev_cluster(line, end);
            while overflows(row, b) && words::prev_cluster(line, b) > row {
                b = words::prev_cluster(line, b);
            }
            out.push(b);
            row = b;
        }
    };
    let mut prev = "";
    for (i, g) in line.grapheme_indices(true) {
        let (adv, cols) = if g == "\t" {
            let n = tab_cols - col % tab_cols;
            (n as i32 * space, n)
        } else if joined.is_some() {
            (at(i + g.len()) - at(i), g.chars().count())
        } else if let [b] = *g.as_bytes() {
            (ascii_advance(text, m, ascii, b), 1)
        } else {
            (text.measure(g, m.bold, m.font_px), g.chars().count())
        };
        if g.starts_with(char::is_whitespace) {
            word = None;
        } else {
            if may_break(prev, g) {
                word = None;
            }
            if word.is_none() {
                (prior, last) = (last, i);
            }
            let (w, wx, wcol) = *word.get_or_insert((i, x, col));
            if x + adv > width && i > row {
                if w > row {
                    if cut {
                        refit(row, w, prior, &mut out);
                    }
                    out.push(w);
                    (row, x, col, cut) = (w, x - wx, col - wcol, false);
                }
                if x + adv > width && i > row {
                    // A row cut inside a joined word draws its last letter alone, maybe wider.
                    let mut b = i;
                    while joined.is_some()
                        && text.measure(&line[row..b], m.bold, m.font_px) > width
                        && words::prev_cluster(line, b) > row
                    {
                        b = words::prev_cluster(line, b);
                    }
                    out.push(b);
                    (row, x, col) = (b, at(i) - at(b), line[b..i].chars().count());
                    cut = joined.is_some();
                }
                word = Some((row, 0, 0));
            }
        }
        x += adv;
        col += cols;
        prev = g;
    }
    if cut {
        refit(row, line.len(), last, &mut out);
    }
    out
}

/// [`breaks`] of a line whose bytes are its clusters. A new row reads its first word again, from
/// the row's start.
fn ascii_breaks(
    text: &TextRenderer,
    m: &Metrics,
    ascii: &mut Advances,
    line: &str,
    width: i32,
) -> Vec<usize> {
    let mut advance = |b: u8| ascii_advance(text, m, ascii, b);
    let tab_cols = m.tab_cols.max(1);
    let mut out = Vec::new();
    let (mut row, mut x, mut col, mut word, mut i) = (0, 0, 0, 0, 0);
    while let Some(&b) = line.as_bytes().get(i) {
        let (adv, cols) = match b {
            b'\t' => {
                let n = tab_cols - col % tab_cols;
                (n as i32 * advance(b' '), n)
            }
            _ => (advance(b), 1),
        };
        if char::from(b).is_whitespace() {
            word = i + 1;
        } else if x + adv > width && i > row {
            row = if word > row { word } else { i };
            out.push(row);
            (x, col, i) = (0, 0, row);
            continue;
        }
        x += adv;
        col += cols;
        i += 1;
    }
    out
}

/// The breaks at one width.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Slot {
    /// Face, font px, weight, tab columns and width.
    key: Option<(FaceStamp, u32, bool, usize, i32)>,
    breaks: Vec<Option<Vec<usize>>>,
    /// Each line's first row, then the row count. `None` until every line's breaks are known.
    first: Option<Vec<usize>>,
}

/// The rows of the last two widths asked for (a layout whose scrollbar shows only on overflow
/// tries two); an edit forgets only the lines it touched.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Wraps {
    /// The width the last wrapped layout used, which Up, Down, Home and End move by.
    pub(super) laid: Option<i32>,
    slots: [Slot; 2],
    recent: usize,
}

impl Wraps {
    /// Lines `at..at + old` became `new` lines.
    pub(super) fn forget(&mut self, at: usize, old: usize, new: usize) {
        for s in &mut self.slots {
            if at + old <= s.breaks.len() {
                s.breaks.splice(at..at + old, std::iter::repeat_n(None, new));
                s.first = None;
            } else {
                *s = Slot::default();
            }
        }
    }

    pub(super) fn clear(&mut self) {
        self.slots = Default::default();
    }
}

impl MultiEdit {
    /// The width keys move by: the last layout's, while `m.wrap` is on.
    pub(super) fn wrap_width(&self, m: &Metrics) -> Option<i32> {
        m.wrap.then(|| self.wraps.borrow().laid).flatten()
    }

    fn with_rows<R>(
        &self,
        text: &TextRenderer,
        m: &Metrics,
        width: i32,
        f: impl FnOnce(&[usize], &[Option<Vec<usize>>]) -> R,
    ) -> R {
        let mut w = self.wraps.borrow_mut();
        let key = Some((text.face_stamp(), m.font_px, m.bold, m.tab_cols, width));
        let n = self.lines.len();
        let found = (w.slots.iter()).position(|s| s.key == key && s.breaks.len() == n);
        let i = found.unwrap_or_else(|| {
            let i = 1 - w.recent;
            w.slots[i] = Slot { key, breaks: vec![None; n], first: None };
            i
        });
        w.recent = i;
        let slot = &mut w.slots[i];
        let first = slot.first.get_or_insert_with(|| {
            let mut first = Vec::with_capacity(n + 1);
            let (mut at, mut ascii) = (0, [None; 128]);
            for (b, line) in slot.breaks.iter_mut().zip(&self.lines) {
                first.push(at);
                at += 1 + b.get_or_insert_with(|| breaks(text, m, &mut ascii, line, width)).len();
            }
            first.push(at);
            first
        });
        f(first, &slot.breaks)
    }

    pub(super) fn row_count(&self, text: &TextRenderer, m: &Metrics, wrap: Option<i32>) -> usize {
        match wrap {
            None => self.lines.len(),
            Some(w) => self.with_rows(text, m, w, |first, _| first[first.len() - 1]),
        }
    }

    /// The row `p` is drawn on; a position at a soft break starts the next row.
    pub fn row_of(&self, text: &TextRenderer, m: &Metrics, wrap: Option<i32>, p: Pos) -> usize {
        let p = self.clamp(p);
        match wrap {
            None => p.line,
            Some(w) => self.with_rows(text, m, w, |first, breaks| {
                let b = breaks[p.line].as_deref().unwrap_or_default();
                first[p.line] + b.partition_point(|&b| b <= p.col)
            }),
        }
    }

    /// Row `i`, or the last row past the end. The rows are kept until an edit, so this is cheap.
    pub fn row(&self, text: &TextRenderer, m: &Metrics, wrap: Option<i32>, i: usize) -> Row {
        let whole = |line: usize| Row { line, start: 0, end: self.lines[line].len(), last: true };
        let Some(w) = wrap else {
            return whole(i.min(self.lines.len() - 1));
        };
        self.with_rows(text, m, w, |first, breaks| {
            let line = (first.partition_point(|&f| f <= i) - 1).min(self.lines.len() - 1);
            let b = breaks[line].as_deref().unwrap_or_default();
            let k = (i - first[line]).min(b.len());
            Row {
                line,
                start: if k == 0 { 0 } else { b[k - 1] },
                end: b.get(k).copied().unwrap_or(self.lines[line].len()),
                last: k == b.len(),
            }
        })
    }
}
