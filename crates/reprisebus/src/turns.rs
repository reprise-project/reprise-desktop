//! The order of bus calls that change one thing. zbus runs each call in a task of its own, so a
//! later one may be done before an earlier one.

use crate::mutex::lock;
use futures_util::lock::MutexGuard;
use std::collections::HashMap;
use std::hash::Hash;
use std::sync::{Arc, Mutex};

/// The calls in flight, by what they change.
#[derive(Default)]
pub struct Turns<K>(Arc<Mutex<InFlight<K>>>);

#[derive(Default)]
struct InFlight<K> {
    calls: HashMap<K, Calls>,
    last: u64,
}

#[derive(Default)]
struct Calls {
    count: usize,
    latest_begun: u64,
    at_work: Arc<futures_util::lock::Mutex<()>>,
}

impl<K: Clone + Eq + Hash> Turns<K> {
    /// A call's place among those for `key`, to be taken before its first await.
    pub fn take(&self, key: K) -> Turn<K> {
        let mut all = lock(&self.0);
        all.last += 1;
        let n = all.last;
        let calls = all.calls.entry(key.clone()).or_default();
        calls.count += 1;
        let at_work = calls.at_work.clone();
        Turn { all: self.0.clone(), key, n, at_work }
    }
}

pub struct Turn<K: Eq + Hash> {
    all: Arc<Mutex<InFlight<K>>>,
    key: K,
    n: u64,
    at_work: Arc<futures_util::lock::Mutex<()>>,
}

impl<K: Eq + Hash> Turn<K> {
    /// None once a later call for the key has begun; else the others wait while the guard is held.
    pub async fn begin(&self) -> Option<MutexGuard<'_, ()>> {
        let guard = self.at_work.lock().await;
        let mut all = lock(&self.all);
        let calls = all.calls.get_mut(&self.key)?;
        if calls.latest_begun > self.n {
            return None;
        }
        calls.latest_begun = self.n;
        Some(guard)
    }
}

impl<K: Eq + Hash> Drop for Turn<K> {
    fn drop(&mut self) {
        let mut all = lock(&self.all);
        if let Some(calls) = all.calls.get_mut(&self.key) {
            calls.count -= 1;
            if calls.count == 0 {
                all.calls.remove(&self.key);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_gives_way_to_a_later_one_that_has_begun() {
        let turns = Turns::default();
        let begins = |turn: &Turn<&str>| zbus::block_on(turn.begin()).is_some();
        let (first, second) = (turns.take("note"), turns.take("note"));
        let (other, refused) = (turns.take("other"), turns.take("note"));
        drop(refused);
        assert!(begins(&first), "the second waits for a picture, the third was refused");
        assert!(begins(&second));
        assert!(!begins(&first));
        assert!(begins(&other));
        drop((first, second, other));
        assert!(lock(&turns.0).calls.is_empty(), "no call is in flight");
    }
}
