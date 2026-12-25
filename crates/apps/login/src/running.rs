use std::collections::HashSet;
use std::hash::Hash;
use std::sync::{Arc, Mutex};

use reprisebus::mutex::lock;

/// One job at a time for each key, past the job's wait too, so NSS or a mount that hangs holds
/// at most one thread for each.
#[derive(Default)]
pub struct Running<K: Eq + Hash>(Arc<Mutex<HashSet<K>>>);

/// The job owns it: its end lets the key go.
pub struct Hold<K: Eq + Hash>(Running<K>, K);

impl<K: Clone + Eq + Hash> Running<K> {
    /// None while a job with `key` runs.
    pub fn hold(&self, key: K) -> Option<Hold<K>> {
        let added = lock(&self.0).insert(key.clone());
        added.then(|| Hold(Running(self.0.clone()), key))
    }
}

impl<K: Eq + Hash> Drop for Hold<K> {
    fn drop(&mut self) {
        lock(&self.0.0).remove(&self.1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_held_once_until_its_job_ends() {
        let jobs = Running::default();
        let anna = jobs.hold(1001).expect("the first hold");
        assert!(jobs.hold(1001).is_none());
        let bert = jobs.hold(1002);
        assert!(bert.is_some(), "another uid has its own");
        drop(anna);
        assert!(jobs.hold(1001).is_some());
    }
}
