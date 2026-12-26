//! Linear Back/Forward history: a visit after going back drops everything that was ahead.

/// At most `MAX` places. Steps lead forward, and back while negative.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct History<T, const MAX: usize = 300> {
    entries: Vec<T>,
    at: usize,
}

impl<T, const MAX: usize> History<T, MAX> {
    pub fn new(first: T) -> Self {
        Self { entries: vec![first], at: 0 }
    }

    pub fn current(&self) -> &T {
        &self.entries[self.at]
    }

    /// Drops anything ahead of the cursor; past `MAX` the oldest place goes.
    pub fn visit(&mut self, t: T) {
        self.entries.truncate(self.at + 1);
        self.entries.push(t);
        if self.entries.len() > MAX {
            self.entries.remove(0);
        }
        self.at = self.entries.len() - 1;
    }

    pub fn replace(&mut self, t: T) {
        self.entries[self.at] = t;
    }

    /// Puts `f`'s answer in place of each entry it answers for, leaving the cursor where it is.
    pub fn rewrite(&mut self, mut f: impl FnMut(&T) -> Option<T>) {
        for e in &mut self.entries {
            if let Some(t) = f(e) {
                *e = t;
            }
        }
    }

    pub fn can_back(&self) -> bool {
        self.peek(-1).is_some()
    }

    pub fn can_forward(&self) -> bool {
        self.peek(1).is_some()
    }

    pub fn peek(&self, steps: isize) -> Option<&T> {
        self.entries.get(self.at.checked_add_signed(steps)?)
    }

    /// `None` and unchanged past either end.
    pub fn go(&mut self, steps: isize) -> Option<&T> {
        self.peek(steps)?;
        self.at = self.at.saturating_add_signed(steps);
        Some(self.current())
    }

    /// Each place at most `reach` steps away with the steps to it, the farthest ahead first.
    pub fn around(&self, reach: isize) -> impl Iterator<Item = (isize, &T)> {
        (-reach..=reach).rev().filter_map(|n| Some((n, self.peek(n)?)))
    }
}

impl<T: PartialEq, const MAX: usize> History<T, MAX> {
    /// [`History::replace`] that leaves no other entry of `t` right behind this one.
    pub fn replace_once(&mut self, t: T) {
        while self.peek(-1) == Some(&t) {
            self.at -= 1;
            self.entries.remove(self.at);
        }
        self.replace(t);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn walked<const MAX: usize>(places: &[u32]) -> History<u32, MAX> {
        let mut h = History::new(places[0]);
        places[1..].iter().for_each(|&p| h.visit(p));
        h
    }

    fn rows<const MAX: usize>(h: &History<u32, MAX>) -> Vec<(isize, u32)> {
        h.around(9).map(|(n, &p)| (n, p)).collect()
    }

    #[test]
    fn steps_walk_the_places_and_stop_at_both_ends() {
        let mut h: History<u32> = walked(&[1, 2, 3]);
        assert!(h.can_back() && !h.can_forward());
        for (steps, to, at) in [
            (-1, Some(2), 2),
            (-1, Some(1), 1),
            (-1, None, 1),
            (2, Some(3), 3),
            (1, None, 3),
            (-3, None, 3),
            (-2, Some(1), 1),
            (0, Some(1), 1),
        ] {
            assert_eq!(h.go(steps).copied(), to, "{steps} to {at}");
            assert_eq!(*h.current(), at, "{steps} to {at}");
        }
        assert!(!h.can_back() && h.can_forward());
        assert_eq!(rows(&h), [(2, 3), (1, 2), (0, 1)]);
    }

    #[test]
    fn a_visit_after_back_drops_what_was_ahead() {
        let mut h: History<u32> = walked(&[1, 2, 3, 4]);
        h.go(-2);
        assert_eq!(rows(&h), [(2, 4), (1, 3), (0, 2), (-1, 1)]);
        assert_eq!(h.around(1).count(), 3);
        h.visit(5);
        assert_eq!(rows(&h), [(0, 5), (-1, 2), (-2, 1)]);
    }

    #[test]
    fn a_visit_past_the_most_forgets_the_oldest_place() {
        let mut h: History<u32, 3> = walked(&[1, 2, 3, 4, 5]);
        assert_eq!(rows(&h), [(0, 5), (-1, 4), (-2, 3)]);
        assert_eq!(h.go(-2), Some(&3));
    }

    #[test]
    fn a_place_shown_in_place_of_another_comes_once() {
        let mut h: History<u32> = walked(&[1, 2, 3]);
        h.replace_once(4);
        assert_eq!(rows(&h), [(0, 4), (-1, 2), (-2, 1)]);
        h.replace_once(2);
        assert_eq!(rows(&h), [(0, 2), (-1, 1)]);
    }
}
