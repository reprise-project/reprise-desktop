//! The password prompt that a window's change waits for: Cancel in the window takes it along, as it
//! would stay behind the window that comes up then.

use crate::WinId;
use reprisebus::mutex::lock;
use std::sync::{Arc, Mutex};

/// The change that a program's worker is at, by the window that waits for it, and whether that was
/// cancelled.
#[derive(Clone, Debug, Default)]
pub struct Prompted(Arc<Mutex<Option<(WinId, bool)>>>);

impl Prompted {
    pub fn begin(&self, win: WinId) {
        *lock(&self.0) = Some((win, false));
    }

    /// Whether the change that is over was cancelled: its refusal is no news then.
    pub fn end(&self) -> bool {
        lock(&self.0).take().is_some_and(|(_, cancelled)| cancelled)
    }

    /// Cancel in `win`. The prompt of another window's change stays.
    pub fn cancel(&self, win: WinId) {
        if let Some((of, cancelled)) = lock(&self.0).as_mut()
            && *of == win
        {
            *cancelled = true;
            std::thread::spawn(reprisebus::polkit::withdraw);
        }
    }
}
