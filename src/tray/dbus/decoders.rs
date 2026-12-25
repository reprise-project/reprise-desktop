use reprisebus::mutex::lock;
use reprisebus::or_late;
use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Reads and decodes tray items' named icons and notification pictures, each on a thread of its
/// own. A read that hangs (a mount that stopped answering) keeps its place until it returns.
pub(super) struct Decoders {
    /// Decodes waiting or running, by app.
    held: Arc<Mutex<HashMap<String, usize>>>,
    /// Holds one () for each place free.
    free: (async_channel::Sender<()>, async_channel::Receiver<()>),
    pub(super) limits: Limits,
}

#[derive(Clone, Copy)]
pub(super) struct Limits {
    /// Decodes at once, every app's.
    pub(super) threads: usize,
    /// Waiting or running; past it a call is refused at once.
    pub(super) per_app: usize,
    /// How long a decode may wait for a place.
    pub(super) wait: Duration,
    /// How long a decode may run once it has one.
    pub(super) within: Duration,
}

/// One of an app's held decodes, given back however it ends.
struct Held {
    app: String,
    held: Arc<Mutex<HashMap<String, usize>>>,
}

impl Drop for Held {
    fn drop(&mut self) {
        let mut held = lock(&self.held);
        if let Some(n) = held.get_mut(&self.app) {
            *n -= 1;
            if *n == 0 {
                held.remove(&self.app);
            }
        }
    }
}

impl Decoders {
    pub(super) fn new(limits: Limits) -> Self {
        let free = async_channel::bounded(limits.threads);
        for _ in 0..limits.threads {
            _ = free.0.try_send(());
        }
        Decoders { held: Arc::default(), free, limits }
    }

    /// None past the app's share, `wait` or `within`.
    pub(super) async fn run<T: Send + 'static>(
        &self,
        app: &str,
        decode: impl FnOnce() -> T + Send + 'static,
    ) -> Option<T> {
        let held = self.hold(app)?;
        or_late(self.limits.wait, self.free.1.recv()).await?.ok()?;
        let (tx, rx) = async_channel::bounded(1);
        let free = self.free.0.clone();
        let thread = std::thread::Builder::new().name("tray-icon".into()).spawn(move || {
            let done = catch_unwind(AssertUnwindSafe(decode));
            drop(held);
            _ = free.try_send(());
            match done {
                Ok(t) => _ = tx.try_send(t),
                Err(_) => log::warn!("tray: an icon decode panicked"),
            }
        });
        if let Err(e) = thread {
            log::warn!("tray: no icon thread: {e}");
            _ = self.free.0.try_send(());
            return None;
        }
        or_late(self.limits.within, rx.recv()).await?.ok()
    }

    fn hold(&self, app: &str) -> Option<Held> {
        let mut held = lock(&self.held);
        let n = held.entry(app.to_string()).or_default();
        if *n >= self.limits.per_app {
            return None;
        }
        *n += 1;
        Some(Held { app: app.to_string(), held: self.held.clone() })
    }
}
