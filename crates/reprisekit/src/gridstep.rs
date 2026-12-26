//! Keyboard moves over a grid of cells numbered row by row.

use crate::textedit::keysym;

/// Home and End go to the grid's first and last cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Left,
    Right,
    Up,
    Down,
    First,
    Last,
    PageUp,
    PageDown,
}

impl Step {
    pub fn of_key(sym: u32) -> Option<Step> {
        Some(match sym {
            keysym::LEFT | keysym::KP_LEFT => Step::Left,
            keysym::RIGHT | keysym::KP_RIGHT => Step::Right,
            keysym::UP | keysym::KP_UP => Step::Up,
            keysym::DOWN | keysym::KP_DOWN => Step::Down,
            keysym::HOME | keysym::KP_HOME => Step::First,
            keysym::END | keysym::KP_END => Step::Last,
            keysym::PAGE_UP | keysym::KP_PAGE_UP => Step::PageUp,
            keysym::PAGE_DOWN | keysym::KP_PAGE_DOWN => Step::PageDown,
            _ => return None,
        })
    }

    pub fn pages(self) -> bool {
        matches!(self, Step::PageUp | Step::PageDown)
    }

    /// Left and Right run on across rows, no step leaves the grid, and a page is the caller's.
    pub fn from(self, at: usize, n: usize, cols: usize) -> usize {
        let (last, cols) = (n.saturating_sub(1), cols.max(1));
        match self {
            Step::Left => at.saturating_sub(1),
            Step::Right => (at + 1).min(last),
            Step::Up => at.checked_sub(cols).unwrap_or(at),
            Step::Down => Some(at + cols).filter(|&i| i < n).unwrap_or(at),
            Step::First => 0,
            Step::Last => last,
            Step::PageUp | Step::PageDown => at,
        }
        .min(last)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_run_on_across_rows_and_stop_at_the_grid_s_ends() {
        // Five cells in rows of two: 0 1 / 2 3 / 4.
        let go = |at, s: Step| s.from(at, 5, 2);
        assert_eq!(go(1, Step::Right), 2);
        assert_eq!(go(2, Step::Left), 1);
        assert_eq!(go(4, Step::Right), 4);
        assert_eq!(go(0, Step::Left), 0);
        assert_eq!(go(3, Step::Down), 3, "no cell under 3");
        assert_eq!(go(2, Step::Down), 4);
        assert_eq!(go(1, Step::Up), 1);
        assert_eq!(go(3, Step::Up), 1);
        assert_eq!((go(3, Step::First), go(1, Step::Last)), (0, 4));
    }
}
