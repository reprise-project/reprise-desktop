//! A resize rewraps a tab's long lines, and the grid keeps the cursor's distance from the bottom:
//! narrowing pushes the screen's first rows into the scrollback, and widening or growing pulls
//! scrollback rows down over them. [`resize`] holds the screen's first row instead, found again
//! from the cursor, and puts that row back on top after each resize when it can: rows pushed above
//! come back while blank rows below the cursor can take them, and rows pulled down from the
//! scrollback go back up on any widening or while the output left blank rows. A full screen still
//! narrows and grows as the grid does, and a taller full screen shows scrollback.
//!
//! The held row lasts across resizes until the text above the cursor's line, the scrollback's
//! length, the cursor's row or the view's scroll moves, so a shell redrawing its prompt after each
//! resize keeps it, and a drag through many widths comes back to the screen it started from.
//! While the alternate screen is up, the primary screen behind it rewraps the same way, and the
//! alternate screen resizes as the grid does.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::mem;

use alacritty_terminal::grid::{Dimensions, Grid};
use alacritty_terminal::index::Line;
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::test::TermSize;
use alacritty_terminal::term::{Term, TermMode};

/// The row [`resize`] holds on top between calls, and the grid it left.
#[derive(Clone, Copy)]
pub struct Held {
    anchor: Anchor,
    left: u64,
}

/// Resize `term` to `size`, the primary screen keeping the row `held` from an earlier resize on
/// top, or its first row when the grid moved since. Returns what to pass to the next call.
pub fn resize<T>(term: &mut Term<T>, size: TermSize, held: Option<Held>) -> Option<Held> {
    if (size.columns(), size.screen_lines()) == (term.columns(), term.screen_lines()) {
        return held;
    }
    if !term.mode().contains(TermMode::ALT_SCREEN) {
        return resize_primary(term, size, held);
    }
    // The primary grid is reached only by swapping it in. Swapping the alternate screen back in
    // clears it, so it is resized aside and put back.
    let mut alt = term.grid().clone();
    alt.resize(false, size.screen_lines(), size.columns());
    term.swap_alt();
    let held = resize_primary(term, size, held);
    term.swap_alt();
    *term.grid_mut() = alt;
    held
}

/// [`resize`] with the primary screen up.
fn resize_primary<T>(term: &mut Term<T>, size: TermSize, held: Option<Held>) -> Option<Held> {
    let grid = term.grid();
    let anchor = held
        .filter(|h| mark(grid, &h.anchor) == Some(h.left))
        .map_or_else(|| Anchor::of(grid), |h| h.anchor);
    let wider = size.columns() > term.columns();
    let room = blank_below_cursor(grid) > 0;
    term.resize(size);
    let row = anchor.row_in(term.grid())?;
    if row > 0 && (wider || room) {
        let grid = term.grid_mut();
        let lines = grid.screen_lines() as i32;
        let up = row.min(grid.cursor.point.line.0.max(0));
        // Rows scrolled in take the template's colours; the grid's own resize uses a blank one.
        let template = mem::take(&mut grid.cursor.template);
        grid.scroll_up(&(Line(0)..Line(lines)), up as usize);
        grid.cursor.template = template;
        for point in [&mut grid.cursor.point, &mut grid.saved_cursor.point] {
            point.line = Line((point.line.0 - up).max(0));
        }
        move_selection(term, up);
    } else if row < 0 {
        let grid = term.grid_mut();
        let back = (row.unsigned_abs() as usize)
            .min(blank_below_cursor(grid))
            .min(grid.history_size());
        if back > 0 {
            // Growing pulls rows down from the scrollback; shrinking drops the blank rows at the
            // bottom.
            let (lines, cols) = (grid.screen_lines(), grid.columns());
            grid.resize(true, lines + back, cols);
            grid.resize(true, lines, cols);
            move_selection(term, -(back as i32));
        }
    }
    let left = mark(term.grid(), &anchor)?;
    Some(Held { anchor, left })
}

/// Move the selection up by `up` rows, with the text under it.
fn move_selection<T>(term: &mut Term<T>, up: i32) {
    let all = Line(0)..Line(term.screen_lines() as i32);
    term.selection = term.selection.take().and_then(|s| s.rotate(term, &all, up));
}

/// A row found again from the cursor, which a resize carries with its text: the logical lines
/// that start after it up to the cursor's row, and the cell its row starts at in its own logical
/// line.
#[derive(Clone, Copy)]
struct Anchor {
    below: usize,
    into: usize,
}

impl Anchor {
    /// The screen's first row.
    fn of(grid: &Grid<Cell>) -> Anchor {
        let below = (1..=grid.cursor.point.line.0)
            .filter(|&r| starts(grid, Line(r)))
            .count();
        let first = start_of(grid, Line(0));
        Anchor {
            below,
            into: (first.0..0).map(|r| cells(grid, Line(r))).sum(),
        }
    }

    /// The row the anchored row sits on in `grid`, negative in the scrollback: the row holding
    /// its cell at `into`.
    fn row_in(&self, grid: &Grid<Cell>) -> Option<i32> {
        let mut seen = 0;
        let mut line = grid.cursor.point.line;
        loop {
            if starts(grid, line) {
                if seen == self.below {
                    break;
                }
                seen += 1;
            }
            if line <= grid.topmost_line() {
                return None;
            }
            line -= 1i32;
        }
        let mut into = self.into;
        while into >= cells(grid, line)
            && line < grid.bottommost_line()
            && !starts(grid, line + 1i32)
        {
            into -= cells(grid, line);
            line += 1i32;
        }
        Some(line.0)
    }
}

/// The grid's state that `anchor` depends on: the text from its row to the cursor's logical line,
/// the cursor's row, the scrollback's length and the view's scroll. The cursor's own line is left
/// out, so a prompt redrawn in place keeps the anchor.
fn mark(grid: &Grid<Cell>, anchor: &Anchor) -> Option<u64> {
    let top = anchor.row_in(grid)?.min(0);
    let cursor = grid.cursor.point.line;
    let mut h = DefaultHasher::new();
    (
        cursor.0,
        grid.history_size(),
        grid.display_offset(),
        grid.columns(),
    )
        .hash(&mut h);
    for r in top..start_of(grid, cursor).0 {
        for cell in &grid[Line(r)] {
            (cell.c, cell.flags.bits()).hash(&mut h);
        }
    }
    Some(h.finish())
}

/// The cells of its logical line that `line` holds: all but a last column left empty for a wide
/// character that wrapped to the next row.
fn cells(grid: &Grid<Cell>, line: Line) -> usize {
    let last = &grid[line][grid.last_column()];
    grid.columns() - usize::from(last.flags.contains(Flags::LEADING_WIDE_CHAR_SPACER))
}

/// Whether `line` starts a logical line: the row above does not wrap into it.
fn starts(grid: &Grid<Cell>, line: Line) -> bool {
    line <= grid.topmost_line()
        || !grid[line - 1i32][grid.last_column()]
            .flags
            .contains(Flags::WRAPLINE)
}

/// The first row of the logical line `line` is on.
fn start_of(grid: &Grid<Cell>, mut line: Line) -> Line {
    while !starts(grid, line) {
        line -= 1i32;
    }
    line
}

/// The blank rows at the bottom of the screen, below the cursor's row.
fn blank_below_cursor(grid: &Grid<Cell>) -> usize {
    let cursor = grid.cursor.point.line.0;
    (cursor + 1..grid.screen_lines() as i32)
        .rev()
        .take_while(|&r| grid[Line(r)].is_clear())
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::event::VoidListener;
    use alacritty_terminal::index::{Column, Point, Side};
    use alacritty_terminal::selection::{Selection, SelectionType};
    use alacritty_terminal::term::Config;
    use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};

    /// A tab's terminal and the row its resizes hold.
    struct Tab {
        t: Term<VoidListener>,
        held: Option<Held>,
    }

    impl Tab {
        fn print(&mut self, text: &str) {
            Processor::<StdSyncHandler>::new().advance(&mut self.t, text.as_bytes());
        }

        fn resize(&mut self, cols: usize, lines: usize) {
            self.held = resize(&mut self.t, TermSize::new(cols, lines), self.held);
        }

        fn row(&self, r: i32) -> String {
            let s: String = self.t.grid()[Line(r)].into_iter().map(|c| c.c).collect();
            s.trim_end().to_owned()
        }

        /// The screen's rows, the cursor and the scrollback's length.
        fn screen(&self) -> (Vec<String>, Line, usize) {
            let rows = (0..self.t.screen_lines() as i32)
                .map(|r| self.row(r))
                .collect();
            (rows, self.t.grid().cursor.point.line, self.t.history_size())
        }
    }

    fn tab(cols: usize, lines: usize, text: &str) -> Tab {
        let t = Term::new(Config::default(), &TermSize::new(cols, lines), VoidListener);
        let mut tab = Tab { t, held: None };
        tab.print(text);
        tab
    }

    /// `1-2-3-...-n`, as `seq -s - 1 n` prints it.
    fn seq(n: usize) -> String {
        (1..=n).map(|i| i.to_string()).collect::<Vec<_>>().join("-")
    }

    fn old(n: usize) -> String {
        (0..n).map(|i| format!("old {i}\r\n")).collect()
    }

    /// What bash writes after each resize.
    const PROMPT_REDRAWN: &str = "\r\x1b[K\r$ ";

    #[test]
    fn a_narrower_screen_grows_its_rewrapped_line_into_the_blank_rows_below() {
        let line = seq(30);
        let mut t = tab(30, 10, &format!("{line}\r\n$ "));
        assert_eq!(
            (t.t.history_size(), t.t.grid().cursor.point.line),
            (0, Line(3))
        );
        t.resize(20, 10);
        assert_eq!(t.t.history_size(), 0, "nothing went into the scrollback");
        assert_eq!(t.row(0), &line[..20]);
        assert_eq!(t.row(4), "$");
        assert_eq!(t.t.grid().cursor.point.line, Line(4));
    }

    #[test]
    fn narrowing_and_widening_again_gives_back_the_same_screen() {
        let mut t = tab(30, 6, &format!("{}\x1b[H\x1b[2J{}\r\n$ ", old(12), seq(30)));
        let before = t.screen();
        assert!(before.2 > 0, "older output is in the scrollback");
        for _ in 0..3 {
            t.resize(20, 6);
            t.resize(30, 6);
            assert_eq!(t.screen(), before);
        }
        t.resize(20, 5);
        t.resize(30, 6);
        assert_eq!(t.screen(), before, "a shorter screen in between too");
    }

    #[test]
    fn a_full_screen_narrowed_and_widened_again_comes_back() {
        let line = "L".repeat(25);
        let mut t = tab(30, 4, &format!("{}a\r\n{line}\r\nb\r\n$ ", old(6)));
        let before = t.screen();
        assert_eq!(before.0, ["a", line.as_str(), "b", "$"]);
        for _ in 0..2 {
            t.resize(20, 4);
            assert_eq!(t.row(-1), "a", "the first row went into the scrollback");
            assert_eq!(t.row(3), "$");
            t.print(PROMPT_REDRAWN);
            t.resize(30, 4);
            t.print(PROMPT_REDRAWN);
            assert_eq!(t.screen(), before);
        }
    }

    /// Resize `t` one column at a time from its width to `narrowest` and back, the shell redrawing
    /// its prompt after each step.
    fn drag(t: &mut Tab, narrowest: usize) {
        let (cols, lines) = (t.t.columns(), t.t.screen_lines());
        for w in (narrowest..cols).rev().chain(narrowest + 1..=cols) {
            t.resize(w, lines);
            t.print(PROMPT_REDRAWN);
        }
    }

    #[test]
    fn a_drag_through_every_width_comes_back_to_the_same_screen() {
        let line = "a".repeat(90) + &"b".repeat(30);
        // Scroll the screen up two rows and put the cursor back on the prompt.
        let mut t = tab(30, 4, &format!("{}{line}\r\n$ \x1b[2S\x1b[2;3H", old(6)));
        let before = t.screen();
        assert_eq!(
            before.0[0],
            "b".repeat(30),
            "the screen starts inside the line"
        );
        drag(&mut t, 20);
        assert_eq!(t.screen(), before, "with blank rows below the prompt");

        let mut t = tab(30, 4, &format!("{}{}\r\n$ ", old(6), seq(60)));
        let before = t.screen();
        assert!(
            !starts(t.t.grid(), Line(0)),
            "the screen starts inside the line"
        );
        drag(&mut t, 20);
        assert_eq!(t.screen(), before, "a full screen");
    }

    #[test]
    fn the_selection_moves_with_the_text_it_covers() {
        let mut t = tab(30, 4, &format!("{}\x1b[H\x1b[2Jhello\r\n$ ", old(12)));
        let mut s = Selection::new(
            SelectionType::Simple,
            Point::new(Line(0), Column(0)),
            Side::Left,
        );
        s.update(Point::new(Line(0), Column(4)), Side::Right);
        t.t.selection = Some(s);
        t.resize(30, 6);
        assert_eq!(t.row(0), "hello");
        assert_eq!(t.t.selection_to_string().as_deref(), Some("hello"));
    }

    #[test]
    fn output_after_a_resize_lets_the_next_one_hold_the_new_first_row() {
        let line = "a".repeat(25);
        let mut t = tab(30, 6, &format!("{}\x1b[H\x1b[2J{line}\r\n$ ", old(12)));
        t.resize(20, 6);
        t.print("ls\r\nx\r\n$ ");
        assert_eq!(t.row(0), &line[..20]);
        t.resize(30, 6);
        assert_eq!(t.screen().0, [line.as_str(), "$ ls", "x", "$", "", ""]);
    }

    #[test]
    fn a_taller_screen_with_room_keeps_its_first_row_and_a_full_one_shows_scrollback() {
        let mut t = tab(30, 4, &format!("{}\x1b[H\x1b[2J$ ", old(12)));
        t.resize(30, 6);
        assert_eq!(t.row(0), "$");
        let mut t = tab(30, 4, &format!("{}$ ", old(12)));
        t.resize(30, 6);
        assert_eq!(t.row(5), "$", "the prompt stays on the last row");
        assert_eq!(t.row(0), "old 7");
    }

    #[test]
    fn a_full_screen_still_pushes_its_first_rows_up() {
        let line = seq(30);
        let mut t = tab(30, 4, &format!("{line}\r\n$ "));
        t.resize(20, 4);
        assert_eq!(t.t.history_size(), 1);
        assert_eq!(t.row(-1), &line[..20]);
        assert_eq!(t.row(3), "$", "the prompt stays on the last row");
    }

    #[test]
    fn older_scrollback_stays_above_the_screen() {
        let line = seq(30);
        let mut t = tab(30, 5, &format!("{}\x1b[H\x1b[2J{line}\r\n$ ", old(12)));
        let history = t.t.history_size();
        assert!(history > 0);
        t.resize(20, 5);
        assert_eq!(t.t.history_size(), history);
        assert_eq!(t.row(0), &line[..20]);
        assert_eq!(t.row(4), "$");
    }

    #[test]
    fn a_screen_that_starts_inside_a_wrapped_line_keeps_that_row_on_top() {
        let line = "a".repeat(90) + &"b".repeat(30);
        // Scroll the screen up two rows and put the cursor back on the prompt.
        let mut t = tab(30, 4, &format!("{}{line}\r\n$ \x1b[2S\x1b[2;3H", old(6)));
        assert_eq!(
            t.row(0),
            "b".repeat(30),
            "the screen starts on the line's fourth row"
        );
        t.resize(15, 4);
        assert_eq!(t.row(0), "b".repeat(15));
        assert_eq!(t.row(1), "b".repeat(15));
        assert_eq!(t.row(2), "$");
    }

    #[test]
    fn the_primary_screen_behind_a_full_screen_program_rewraps_into_its_blank_rows() {
        let line = seq(30);
        let mut t = tab(30, 6, &format!("{line}\r\n$ \x1b[?1049h\x1b[Hx"));
        t.resize(20, 6);
        assert_eq!(t.row(0), "x", "the alternate screen keeps its text");
        t.print("\x1b[?1049l");
        assert_eq!(t.t.history_size(), 0, "nothing went into the scrollback");
        assert_eq!(t.row(0), &line[..20]);
        assert_eq!(t.row(4), "$");
    }

    #[test]
    fn a_resize_to_the_same_size_keeps_a_full_screen_programs_selection() {
        let mut t = tab(30, 6, "$ \x1b[?1049h\x1b[Hxyz");
        let mut s = Selection::new(
            SelectionType::Simple,
            Point::new(Line(0), Column(0)),
            Side::Left,
        );
        s.update(Point::new(Line(0), Column(2)), Side::Right);
        t.t.selection = Some(s);
        t.resize(30, 6);
        assert_eq!(t.t.selection_to_string().as_deref(), Some("xyz"));
    }

    #[test]
    fn rows_ending_in_a_wrapped_wide_character_keep_the_right_row_on_top() {
        // Each row holds four wide characters and an `a`; the next wide character wraps.
        let line = "中中中中a".repeat(6);
        let mut t = tab(10, 4, &format!("{}{line}\r\n$ \x1b[2S\x1b[2;3H", old(6)));
        assert_eq!(
            t.row(0),
            "中 中 中 中 a",
            "the screen starts on the line's last row"
        );
        t.resize(7, 4);
        assert_eq!(t.row(-1), "中 a中 中");
        assert_eq!(
            t.row(0),
            "中 中 a中",
            "the row holding the old first row's first cell"
        );
        assert_eq!(t.row(1), "中 中 中 a");
        assert_eq!(t.row(2), "$");
    }
}
