//! Whether the session's desktop is locked, for the clipboard and the `Locked` property, as its
//! compositor says ([`reprisebus::view`]).

use crate::control::Status;
use std::time::Duration;
use tokio::sync::watch;
use zbus::connection::Builder;

/// Between looks for the session's display.
const LOOK_AGAIN: Duration = Duration::from_secs(1);

/// Follows the desktop's lock from a thread of its own into `status` and the returned receiver,
/// which reads locked until the process serving the session's display says unlocked. `status` reads
/// locked only once that process says so.
pub fn follow(status: watch::Sender<Status>) -> watch::Receiver<bool> {
    let (locked, rx) = watch::channel(true);
    let spawned = std::thread::Builder::new().name("desktop-lock".into()).spawn(move || {
        let mut last = None;
        let mut tell = |now: Result<bool, String>| {
            if last.as_ref() != Some(&now) {
                publish(&locked, &status, &now);
                last = Some(now);
            }
        };
        // The server ends with the display, so the process serving it can't change.
        let compositor = loop {
            match crate::wayland::compositor_pid() {
                Ok(pid) => break pid,
                Err(e) => tell(Err(e)),
            }
            std::thread::sleep(LOOK_AGAIN);
        };
        let session = reprisebus::netagent::session(Some(compositor));
        let ended = match reprisebus::connect(Builder::session()) {
            Ok(conn) => {
                let report = |view: Result<reprisebus::view::View, String>| {
                    tell(view.map(|v| v.locked));
                    std::future::ready(())
                };
                reprisebus::wait(reprisebus::view::follow(&conn, &session, compositor, report))
            }
            Err(e) => format!("no session bus: {e}"),
        };
        tell(Err(ended));
    });
    if let Err(e) = spawned {
        log::warn!("cannot follow the desktop's lock: {e}; the clipboard is not shared");
    }
    rx
}

/// Err says why the lock is unknown.
fn publish(
    locked: &watch::Sender<bool>,
    status: &watch::Sender<Status>,
    now: &Result<bool, String>,
) {
    match now {
        Ok(true) => log::info!("the desktop locked"),
        Ok(false) => log::info!("the desktop unlocked"),
        Err(why) => {
            log::warn!("the desktop's lock is unknown: {why}; the clipboard is not shared");
        }
    }
    locked.send_replace(*now != Ok(false));
    let shown = *now == Ok(true);
    status.send_if_modified(|s| std::mem::replace(&mut s.locked, shown) != shown);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_status_reads_locked_only_while_the_compositor_says_so() {
        let (locked, clipboard) = watch::channel(true);
        let (status, served) = watch::channel(Status::default());
        publish(&locked, &status, &Ok(true));
        assert!(*clipboard.borrow() && served.borrow().locked);
        publish(&locked, &status, &Ok(false));
        assert!(!*clipboard.borrow() && !served.borrow().locked);
        publish(&locked, &status, &Err("gone".into()));
        assert!(*clipboard.borrow(), "the clipboard stays closed");
        assert!(!served.borrow().locked, "an unknown lock is not shown as locked");
    }
}
