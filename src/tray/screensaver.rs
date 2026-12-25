//! `org.freedesktop.ScreenSaver`: a cookie pauses the idle timer until its peer's `UnInhibit` or
//! that peer leaves the bus; `GetActive` and `ActiveChanged` follow the desktop's lock.

use super::TrayEvent;
use reprisebus::mutex::lock;
use std::os::fd::RawFd;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use zbus::message::Header;
use zbus::object_server::SignalEmitter;

pub const SCREENSAVER_NAME: &str = "org.freedesktop.ScreenSaver";
pub const SCREENSAVER_PATHS: [&str; 2] = ["/org/freedesktop/ScreenSaver", "/ScreenSaver"];
/// An application name or reason is cut to this before it is kept or logged.
const TEXT_CHARS: usize = 63;

const MAX_HELD: usize = 64;
const MAX_HELD_PER_SENDER: usize = 8;

struct Held {
    cookie: u32,
    sender: String,
    app: String,
}

#[derive(Default)]
pub struct Inhibits {
    held: Vec<Held>,
    next: u32,
}

#[derive(Debug, PartialEq)]
pub enum Refusal {
    TotalFull,
    SenderFull,
}

impl Inhibits {
    /// A cookie is never 0, nor one still held.
    pub fn add(&mut self, sender: &str, app: &str) -> Result<u32, Refusal> {
        if self.held.len() >= MAX_HELD {
            return Err(Refusal::TotalFull);
        }
        if self.held.iter().filter(|h| h.sender == sender).count() >= MAX_HELD_PER_SENDER {
            return Err(Refusal::SenderFull);
        }
        let cookie = loop {
            self.next = self.next.wrapping_add(1);
            if self.next != 0 && !self.held.iter().any(|h| h.cookie == self.next) {
                break self.next;
            }
        };
        self.held.push(Held { cookie, sender: sender.to_string(), app: app.to_string() });
        Ok(cookie)
    }

    /// The application name `cookie` was taken under; None when `sender` holds no such cookie.
    pub fn remove(&mut self, sender: &str, cookie: u32) -> Option<String> {
        let i = self.held.iter().position(|h| h.cookie == cookie && h.sender == sender)?;
        Some(self.held.remove(i).app)
    }

    /// Drops every cookie `sender` holds and returns how many went.
    pub fn forget(&mut self, sender: &str) -> usize {
        let before = self.held.len();
        self.held.retain(|h| h.sender != sender);
        before - self.held.len()
    }

    pub fn is_empty(&self) -> bool {
        self.held.is_empty()
    }
}

/// Shared by each path's interface and the tray loop, which forgets a peer that leaves the bus.
#[derive(Clone)]
pub struct Shared {
    inhibits: Arc<Mutex<Inhibits>>,
    /// Its lock is what `GetActive` answers.
    view: super::view::Shared,
    events: Sender<TrayEvent>,
    eventfd: RawFd,
}

impl Shared {
    pub fn new(events: Sender<TrayEvent>, eventfd: RawFd, view: super::view::Shared) -> Shared {
        Shared { inhibits: Arc::new(Mutex::new(Inhibits::default())), view, events, eventfd }
    }

    pub fn holders(&self) -> Vec<String> {
        let held = lock(&self.inhibits);
        held.held.iter().map(|h| h.sender.clone()).collect()
    }

    /// Tells the main loop when `f` took the set from empty to held or back. The event goes out
    /// under the lock, so two executor threads cannot report out of order.
    pub fn update<R>(&self, f: impl FnOnce(&mut Inhibits) -> R) -> R {
        let mut held = lock(&self.inhibits);
        let was = !held.is_empty();
        let r = f(&mut held);
        let now = !held.is_empty();
        if was != now {
            super::dbus::emit(&self.events, self.eventfd, TrayEvent::ScreenSaverInhibited(now));
        }
        r
    }
}

pub struct ScreenSaver(pub Shared);

#[zbus::interface(name = "org.freedesktop.ScreenSaver")]
impl ScreenSaver {
    async fn inhibit(
        &self,
        application_name: String,
        reason_for_inhibit: String,
        #[zbus(header)] hdr: Header<'_>,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> zbus::fdo::Result<u32> {
        let Some(sender) = hdr.sender().map(|s| s.to_string()) else {
            return Err(zbus::fdo::Error::AccessDenied("no sender".into()));
        };
        let app = super::clip(application_name, TEXT_CHARS);
        let cookie = self.0.update(|h| h.add(&sender, &app)).map_err(|r| {
            log::warn!("screensaver: refusing {app:?} from {sender}: {r:?}");
            zbus::fdo::Error::LimitsExceeded(format!("{r:?}"))
        })?;
        log::info!(
            "screensaver: {app:?} ({sender}) inhibits: {:?}, cookie {cookie}",
            super::clip(reason_for_inhibit, TEXT_CHARS)
        );
        // It may have left since this call, its NameOwnerChanged already handled. No answer keeps
        // the cookie: without a live peer's the screen would go dark under it.
        match reprisebus::on_bus(conn, sender.as_str()).await {
            Some(true) => {}
            Some(false) => {
                self.0.update(|h| h.forget(&sender));
                log::info!("{sender} already left; cookie {cookie} dropped");
            }
            None => {
                log::warn!("could not check on {sender}; keeping cookie {cookie}");
            }
        }
        Ok(cookie)
    }

    fn get_active(&self) -> bool {
        lock(&self.0.view).locked
    }

    #[zbus(signal)]
    pub async fn active_changed(emitter: &SignalEmitter<'_>, active: bool) -> zbus::Result<()>;

    #[zbus(name = "UnInhibit")]
    async fn un_inhibit(&self, cookie: u32, #[zbus(header)] hdr: Header<'_>) {
        let Some(sender) = hdr.sender().map(|s| s.to_string()) else {
            return;
        };
        match self.0.update(|h| h.remove(&sender, cookie)) {
            Some(app) => log::info!("screensaver: {app:?} ({sender}) released cookie {cookie}"),
            None => log::info!("screensaver: {sender} holds no cookie {cookie}"),
        }
    }
}

/// `ActiveChanged` on each path that is served.
pub async fn tell_active(conn: &zbus::Connection, active: bool) {
    for path in SCREENSAVER_PATHS {
        if let Ok(iface) = conn.object_server().interface::<_, ScreenSaver>(path).await {
            let _ = ScreenSaver::active_changed(iface.signal_emitter(), active).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cookies_are_never_zero_and_never_repeat_while_held() {
        let mut h = Inhibits::default();
        let a = h.add(":1.5", "deskflow").unwrap();
        let b = h.add(":1.5", "deskflow").unwrap();
        let c = h.add(":1.6", "mpv").unwrap();
        assert!(a != 0 && b != 0 && c != 0, "cookie 0 is never handed out");
        assert!(a != b && b != c && a != c, "three held cookies are distinct");
    }

    #[test]
    fn the_cookie_counter_wraps_past_zero_and_past_held_cookies() {
        let mut h = Inhibits::default();
        assert_eq!(h.add(":1.5", "deskflow"), Ok(1));
        h.next = u32::MAX;
        assert_eq!(h.add(":1.5", "deskflow"), Ok(2), "0 and the held 1 are skipped");
    }

    #[test]
    fn a_cookie_is_released_only_by_its_holder() {
        let mut h = Inhibits::default();
        let a = h.add(":1.5", "deskflow").unwrap();
        assert_eq!(h.remove(":1.6", a), None, "another peer cannot release it");
        assert!(!h.is_empty());
        assert_eq!(h.remove(":1.5", a), Some("deskflow".to_string()));
        assert!(h.is_empty());
        assert_eq!(h.remove(":1.5", a), None, "a released cookie is gone");
    }

    #[test]
    fn a_peer_leaving_the_bus_drops_every_cookie_it_holds() {
        let mut h = Inhibits::default();
        h.add(":1.5", "deskflow").unwrap();
        h.add(":1.5", "deskflow").unwrap();
        h.add(":1.6", "mpv").unwrap();
        assert_eq!(h.forget(":1.5"), 2);
        assert!(!h.is_empty(), "the other peer's cookie stays");
        assert_eq!(h.forget(":1.6"), 1);
        assert!(h.is_empty());
    }

    #[test]
    fn inhibits_are_capped_per_sender_and_in_total() {
        let mut h = Inhibits::default();
        for _ in 0..MAX_HELD_PER_SENDER {
            h.add(":1.5", "deskflow").unwrap();
        }
        assert_eq!(h.add(":1.5", "deskflow"), Err(Refusal::SenderFull));
        let mut peer = 100;
        while h.held.len() < MAX_HELD {
            h.add(&format!(":1.{peer}"), "x").unwrap();
            peer += 1;
        }
        assert_eq!(h.add(":1.999", "x"), Err(Refusal::TotalFull));
    }

    #[test]
    fn the_main_loop_hears_only_when_the_set_fills_or_empties() {
        let (tx, rx) = std::sync::mpsc::channel();
        let s = Shared::new(tx, -1, crate::tray::view::unseen());
        let a = s.update(|h| h.add(":1.5", "deskflow")).unwrap();
        s.update(|h| h.add(":1.5", "deskflow")).unwrap();
        s.update(|h| h.remove(":1.5", a));
        s.update(|h| h.forget(":1.5"));
        let got: Vec<bool> = rx
            .try_iter()
            .map(|e| match e {
                TrayEvent::ScreenSaverInhibited(on) => on,
                _ => panic!("only inhibit events are sent"),
            })
            .collect();
        assert_eq!(
            got,
            vec![true, false],
            "one event as the first cookie is taken, one as the last goes"
        );
    }
}
