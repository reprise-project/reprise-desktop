//! The levels a program wrote lately, standing in until `pw-dump` reports them.

use std::time::{Duration, Instant};

/// How long a write stands in, so a held key or a wheel burst counts on from it and not from the
/// stale level. Short enough to forget a write nobody honoured.
pub const SETTLE: Duration = Duration::from_secs(1);

/// The last value written per key, and when. A program shares one among every path that writes the
/// same levels (the tray wheel and the volume popup).
#[derive(Clone, Debug)]
pub struct Recent<K, V>(Vec<(K, V, Instant)>);

impl<K, V> Default for Recent<K, V> {
    fn default() -> Self {
        Recent(Vec::new())
    }
}

impl<K: PartialEq, V: Copy> Recent<K, V> {
    /// Replaces the key's last write and drops writes that have settled.
    pub fn note(&mut self, key: K, value: V, at: Instant) {
        self.0
            .retain(|(k, _, t)| *k != key && at.saturating_duration_since(*t) < SETTLE);
        self.0.push((key, value, at));
    }

    /// `None` once the write has settled.
    pub fn get(&self, key: &K) -> Option<V> {
        self.0
            .iter()
            .find(|(k, _, t)| k == key && t.elapsed() < SETTLE)
            .map(|(_, v, _)| *v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_write_stands_in_until_it_settles() {
        let mut r = Recent::default();
        r.note(41, 0.7, Instant::now());
        assert_eq!(r.get(&41), Some(0.7));
        assert_eq!(r.get(&40), None, "another key has no write");
        let mut old = Recent::default();
        old.note(41, 0.7, Instant::now() - SETTLE);
        assert_eq!(old.get(&41), None, "a settled write is forgotten");
    }

    #[test]
    fn a_write_replaces_its_keys_last_and_drops_settled_ones() {
        let mut r = Recent::default();
        let now = Instant::now();
        r.note(40, 0.2, now - SETTLE);
        r.note(41, 0.5, now);
        r.note(41, 0.55, now);
        assert_eq!(r.get(&41), Some(0.55));
        assert_eq!(r.0.len(), 1, "one entry per key, the settled one gone");
    }
}
