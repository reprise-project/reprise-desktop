//! What a screen reader gets of the grid: its rows as one text with the caret, after some of the
//! rows that scrolled off above them.
//!
//! A reader hears of one changed stretch per update. A text that loses its first row as it gains a
//! last one has changed from end to end, and the whole screen is read out for one line of output.
//! So [`Transcript`] keeps the rows that scrolled off until an update brings nothing new.

use std::hash::Hash;

use super::{Metrics, Snapshot};
use crate::access::accesskit::{Action, NodeId, Orientation, Role};
use crate::access::{self, Line, Placed, Tree};
use crate::raster::Rect;

/// The most rows above the view that a reader gets.
pub const ABOVE: usize = 300;
/// The rows above the view that wait for an update without new output to go.
const SETTLED: usize = 100;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TextRow {
    text: String,
    /// The byte of `text`, the column and the width in columns of each cell with text.
    cells: Vec<(usize, usize, usize)>,
    /// The next row goes on with this one's line.
    wraps: bool,
}

impl TextRow {
    /// The cells of a row in column order, those without text left out, as the second half of a
    /// wide one is.
    pub fn push(&mut self, col: usize, cols: usize, ch: char, marks: impl Iterator<Item = char>) {
        self.cells.push((self.text.len(), col, cols));
        self.text.push(ch);
        self.text.extend(marks);
    }

    /// Cuts the row's trailing blanks from column `keep` on, unless its line `wraps`.
    pub fn end(mut self, keep: usize, wraps: bool) -> TextRow {
        self.wraps = wraps;
        while let Some(&(at, col, _)) = self.cells.last()
            && !wraps
            && col >= keep
            && &self.text[at..] == " "
        {
            self.text.truncate(at);
            self.cells.pop();
        }
        self
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    fn byte(&self, col: usize) -> usize {
        let cell = self.cells.iter().find(|&&(_, c, _)| c >= col);
        cell.map_or(self.text.len(), |&(at, ..)| at)
    }

    /// Each character's left edge and width at `w` px a column. One may take several cells.
    fn places(&self, w: f32) -> Vec<(f32, f32)> {
        let cell = |at: usize| self.cells.partition_point(|&(b, ..)| b <= at).max(1) - 1;
        let starts = access::characters(&self.text)
            .map(|c| self.cells[cell(c.as_ptr() as usize - self.text.as_ptr() as usize)].1);
        let end = self.cells.last().map_or(0, |&(_, col, cols)| col + cols);
        let edges: Vec<usize> = starts.chain([end]).collect();
        let place = |c: &[usize]| (c[0] as f32 * w, (c[1] - c[0]) as f32 * w);
        edges.windows(2).map(place).collect()
    }
}

/// A terminal's rows for one update, oldest first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rows {
    pub rows: Vec<TextRow>,
    /// The view's first row among `rows`.
    pub top: usize,
    /// The row among `rows` and the column; none while the cursor is hidden or out of view.
    pub caret: Option<(usize, usize)>,
}

/// The rows of the last update.
#[derive(Default)]
pub struct Transcript(Vec<TextRow>);

impl Transcript {
    /// Takes `now`, with up to [`ABOVE`] rows above the view, and cuts it to start where the last
    /// update did; at the view when that row is gone.
    pub fn follow(&mut self, now: Rows) -> Rows {
        let last = &self.0;
        let same = |from: usize| {
            let pairs = now.rows[from..].iter().zip(last);
            pairs.take_while(|(a, b)| a == b).count()
        };
        // The latest of equal starts, so that a repeated row is not taken for new output.
        let best = (0..=now.top).map(|from| (same(from), from)).max();
        let (kept, from) = best.unwrap_or_default();
        // A blank row alone is found anywhere.
        let found = kept > 0 && kept * 2 >= last.len();
        let quiet = kept == last.len() && from + kept == now.rows.len();
        let start = match found && !(quiet && now.top - from > SETTLED) {
            true => from,
            false => now.top,
        };
        let mut rows = now.rows;
        rows.drain(..start);
        self.0.clone_from(&rows);
        Rows {
            rows,
            top: now.top - start,
            caret: now.caret.map(|(r, c)| (r - start, c)),
        }
    }
}

/// Returns the terminal's node, for the focus. The bar's value is the view's first row, 0 at the
/// oldest.
#[allow(clippy::too_many_arguments)]
pub fn access(
    snap: &Snapshot,
    now: &Rows,
    name: &str,
    (m, scale): (&Metrics, i32),
    (area, bar): (Rect, Rect),
    tree: &mut Tree,
    parent: NodeId,
    key: impl Hash + Copy,
) -> NodeId {
    let mut n = access::node(Role::Terminal, area);
    n.set_label(name);
    n.add_action(Action::Focus);
    let grid = tree.push(parent, key, n);
    let y = |r: usize| area.y + (r as i32 - now.top as i32) * m.cell_h / scale;
    let (mut start, mut caret) = (0, 0);
    let mut lines = Vec::with_capacity(now.rows.len());
    for (r, row) in now.rows.iter().enumerate() {
        if let Some((_, col)) = now.caret.filter(|&(at, _)| at == r) {
            caret = start + row.byte(col);
        }
        let hard_break = !row.wraps && r + 1 < now.rows.len();
        lines.push(Placed {
            parent: grid,
            line: Line {
                text: &row.text,
                start,
                rect: Rect::new(area.x, y(r), area.width, y(r + 1) - y(r)),
                hard_break,
            },
            places: row.places(m.cell_w as f32 / scale as f32),
            down: false,
        });
        start += row.text.len() + usize::from(hard_break);
    }
    access::placed_runs(tree, grid, &lines, caret, caret);
    if now.caret.is_none()
        && let Some(n) = tree.get_mut(grid)
    {
        n.clear_text_selection();
    }
    let mut n = access::node(Role::ScrollBar, bar);
    n.set_orientation(Orientation::Vertical);
    n.set_numeric_value(snap.scrollback.at().top as f64);
    n.set_min_numeric_value(0.0);
    n.set_max_numeric_value(snap.scrollback.history as f64);
    tree.push(parent, (key, "bar"), n);
    grid
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::access::{Published, ROOT};
    use crate::theme::Color;

    fn row(text: &str) -> TextRow {
        let mut out = TextRow::default();
        for (col, ch) in text.chars().enumerate() {
            out.push(col, 1, ch, [].into_iter());
        }
        out.end(0, false)
    }

    /// `history` rows and a screen of the rows after them.
    fn rows(all: &[&str], history: usize) -> Rows {
        Rows {
            rows: all.iter().map(|t| row(t)).collect(),
            top: history,
            caret: Some((all.len() - 1, 0)),
        }
    }

    #[test]
    fn a_rows_blanks_stay_up_to_the_caret_and_where_its_line_goes_on() {
        let blank = |keep, wraps| {
            let mut r = TextRow::default();
            for (col, ch) in "$ ab   ".chars().enumerate() {
                r.push(col, 1, ch, [].into_iter());
            }
            r.end(keep, wraps).text
        };
        assert_eq!(blank(0, false), "$ ab");
        assert_eq!(blank(6, false), "$ ab  ");
        assert_eq!(blank(0, true), "$ ab   ");
    }

    #[test]
    fn a_character_over_several_cells_takes_their_width() {
        let mut r = TextRow::default();
        r.push(0, 1, 'a', [].into_iter());
        r.push(1, 2, '\u{1F468}', ['\u{200D}'].into_iter());
        r.push(3, 2, '\u{1F467}', [].into_iter());
        r.push(5, 2, '\u{6F22}', [].into_iter());
        assert_eq!(r.places(8.0), [(0.0, 8.0), (8.0, 32.0), (40.0, 16.0)]);
        assert_eq!((r.byte(1), r.byte(9)), (1, r.text.len()));
    }

    #[test]
    fn a_transcript_grows_at_its_end_until_an_update_brings_nothing() {
        let mut t = Transcript::default();
        let mut follow = |all: &[&str], history| {
            let r = t.follow(rows(all, history));
            assert_eq!(r.caret, Some((r.rows.len() - 1, 0)));
            (
                r.rows.iter().map(|r| r.text.clone()).collect::<Vec<_>>(),
                r.top,
            )
        };
        let all = ["old", "$ ls", "a", "b", "$ x"];
        assert_eq!(follow(&all[..3], 1), (vec!["$ ls".into(), "a".into()], 0));
        assert_eq!(
            follow(&all, 3).0,
            ["$ ls", "a", "b", "$ x"],
            "the rows that scrolled off stay"
        );
        assert_eq!(follow(&["old", "$ ls", "a", "b", "$ xy"], 3).1, 2);
        let blanks = ["", "p", "", "q", "", "r", "s"];
        assert_eq!(follow(&blanks, 5).0, ["r", "s"], "another screen");

        let mut long = vec!["n"; SETTLED + 1];
        long[0] = "first";
        long.extend(["r", "s"]);
        follow(&long[..2], 0);
        assert_eq!(follow(&long, SETTLED + 1).0.len(), long.len());
        assert_eq!(follow(&long, SETTLED + 1).0, ["r", "s"], "nothing new");
    }

    /// The document text and the caret's place in it, as a reader's adapter sees them.
    fn read(now: &Rows) -> (String, Option<usize>) {
        let mut t = Tree::window("T", (200, 100));
        let c = Color::rgb(0, 0, 0);
        let m = Metrics {
            cell_w: 16,
            cell_h: 32,
            baseline: 24,
        };
        let areas = (Rect::new(10, 20, 100, 48), Rect::new(110, 20, 16, 48));
        let mut snap = Snapshot::new(10, 3, c, c);
        (snap.scrollback.history, snap.scrollback.offset) = (30, 10);
        let grid = access(&snap, now, "Terminal", (&m, 2), areas, &mut t, ROOT, "grid");
        assert!(t.get(grid).unwrap().supports_action(Action::Focus));
        let bar = t.get(Tree::id_of(ROOT, ("grid", "bar"))).unwrap();
        let span = (bar.numeric_value(), bar.max_numeric_value());
        assert_eq!(span, (Some(20.0), Some(30.0)), "rows from the oldest");
        t.set_focus(grid);
        let reader = accesskit_consumer::Tree::new(Published::default().update(t), true);
        let node = reader.state().focus().expect("the grid has the focus");
        assert!(node.supports_text_ranges());
        let caret = node.text_selection_focus();
        let caret = caret.map(|at| at.to_global_usv_index());
        (node.document_range().text(), caret)
    }

    #[test]
    fn a_reader_gets_the_rows_as_one_text_with_the_caret_in_it() {
        let mut now = rows(&["$ seq 2", "1", "2", "$ "], 1);
        now.rows[1].wraps = true;
        now.caret = Some((2, 1));
        assert_eq!(read(&now), ("$ seq 2\n12\n$".into(), Some(10)));
        now.caret = None;
        assert_eq!(read(&now).1, None);
    }
}
