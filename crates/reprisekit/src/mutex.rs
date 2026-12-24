use std::sync::{Mutex, MutexGuard};

/// Locks `m` even when a holder panicked: its value is still usable.
pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
