//! The pages a list sheet showed this session, for Back, Forward and the recent places drop.

/// The most pages Back reaches; an older one leaves the history.
const DEPTH: usize = 16;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct History {
    /// The pages behind the open one, nearest last.
    back: Vec<usize>,
    /// The pages ahead of it, nearest last.
    ahead: Vec<usize>,
    /// The page the history last saw open.
    at: usize,
}

impl History {
    /// Page `open` shows: a page other than the last one seen goes on, and nothing stays ahead.
    pub fn visit(&mut self, open: usize) {
        if open != self.at {
            self.back.push(self.at);
            if self.back.len() > DEPTH {
                self.back.remove(0);
            }
            self.ahead.clear();
            self.at = open;
        }
    }

    /// Page `open` shows in place of the last one seen, which leaves the history.
    pub fn replace(&mut self, open: usize) {
        self.at = open;
        while self.back.last() == Some(&open) {
            self.back.pop();
        }
    }

    /// Start over at `open`, nothing behind or ahead.
    pub fn forget(&mut self, open: usize) {
        *self = History {
            at: open,
            ..History::default()
        };
    }

    pub fn can_back(&self) -> bool {
        !self.back.is_empty()
    }

    pub fn can_forward(&self) -> bool {
        !self.ahead.is_empty()
    }

    /// Walk `n` pages, back while negative: the page landed on, `None` past either end.
    pub fn step(&mut self, n: isize) -> Option<usize> {
        let (from, to) = match n < 0 {
            true => (&mut self.back, &mut self.ahead),
            false => (&mut self.ahead, &mut self.back),
        };
        let k = n.unsigned_abs();
        if k == 0 || k > from.len() {
            return None;
        }
        for _ in 0..k {
            let page = from.pop()?;
            to.push(std::mem::replace(&mut self.at, page));
        }
        Some(self.at)
    }

    /// The recent places drop's rows, the farthest ahead first and the farthest behind last, each
    /// with the [`History::step`] that reaches it; the open page's step is 0.
    pub fn rows(&self) -> Vec<(usize, isize)> {
        let ahead =
            (self.ahead.iter().enumerate()).map(|(i, &p)| (p, (self.ahead.len() - i) as isize));
        let back = (self.back.iter().rev().enumerate()).map(|(i, &p)| (p, -(i as isize) - 1));
        ahead.chain([(self.at, 0)]).chain(back).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn walked(pages: &[usize]) -> History {
        let mut h = History::default();
        for &p in pages {
            h.visit(p);
        }
        h
    }

    #[test]
    fn back_and_forward_walk_the_pages_visited() {
        let mut h = walked(&[3, 5, 7]);
        assert!(h.can_back() && !h.can_forward());
        assert_eq!(h.step(-1), Some(5));
        assert_eq!(h.step(-2), Some(0));
        assert_eq!(h.step(-1), None, "nothing before the first page");
        assert_eq!(h.step(1), Some(3));
        assert_eq!(h.rows(), [(7, 2), (5, 1), (3, 0), (0, -1)]);
        h.visit(9);
        assert!(!h.can_forward(), "a new page drops what was ahead");
        assert_eq!(h.rows(), [(9, 0), (3, -1), (0, -2)]);
    }

    #[test]
    fn back_reaches_the_last_sixteen_pages() {
        let h = walked(&(1..=40).collect::<Vec<_>>());
        let rows = h.rows();
        assert_eq!(rows.len(), DEPTH + 1, "the open page and sixteen behind it");
        assert_eq!(rows.last(), Some(&(24, -16)));
    }

    #[test]
    fn a_page_shown_in_place_of_another_leaves_one_entry() {
        let mut h = walked(&[1, 2]);
        h.replace(3);
        h.replace(1);
        assert_eq!(h.rows(), [(1, 0), (0, -1)], "page 1 comes once");
    }
}
