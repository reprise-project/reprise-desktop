/// The last `cap` values asked for.
pub(crate) struct Kept<K, V> {
    cap: usize,
    /// The one asked for last at the end.
    pub(crate) entries: Vec<(K, V)>,
}

impl<K: PartialEq, V: Clone> Kept<K, V> {
    pub(crate) const fn new(cap: usize) -> Self {
        Kept { cap, entries: Vec::new() }
    }

    pub(crate) fn get(&mut self, key: K, make: impl FnOnce() -> V) -> V {
        let entry = match self.entries.iter().position(|(k, _)| *k == key) {
            Some(i) => self.entries.remove(i),
            None => {
                if self.entries.len() >= self.cap {
                    self.entries.remove(0);
                }
                (key, make())
            }
        };
        let v = entry.1.clone();
        self.entries.push(entry);
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_value_asked_for_last_stays_and_the_oldest_goes() {
        let mut kept = Kept::new(4);
        for i in 0..4 {
            kept.get(i, || i * 10);
        }
        assert_eq!(kept.get(0, || 99), 0, "a kept value is reused");
        kept.get(4, || 80);
        assert_eq!(kept.entries.len(), 4, "the cache stays at its cap");
        assert_eq!(kept.get(0, || 99), 0, "the one just used stays");
        assert_eq!(kept.get(1, || 11), 11, "the least recently used went");
    }
}
