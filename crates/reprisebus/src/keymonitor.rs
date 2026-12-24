//! `org.freedesktop.a11y.KeyboardMonitor` on the session bus: a screen reader hears every key the
//! seat types, whatever program has the keyboard, and keeps its own commands from that program.
//!
//! The rule, as the interface's description sets it:
//! - A client that calls `WatchKeyboard` is told every key (`KeyEvent`, sent to it alone); one
//!   that calls `GrabKeyboard` is told every key and no program gets any.
//! - `SetKeyGrabs(modifiers, keystrokes)` replaces the client's grabs. A key is grabbed when its
//!   keysym is a grabbed modifier, while a grabbed modifier is held, or when its keysym and the
//!   modifier mask before it equal a keystroke. A grabbed press keeps its release grabbed, by
//!   keycode. A client is told every key grabbed for it.
//! - A grabbed modifier is one of [`READER_KEYS`]; others asked for are ignored, so no grab holds
//!   Shift, Control, Alt or Super back from the keyboard's state.
//! - A grabbed modifier pressed alone is kept from the keyboard's state as well ([`Verdict::Tapped`]):
//!   Caps Lock as the reader's key toggles nothing. Pressed again within the repeat delay after
//!   its release, it is a plain key, release included.
//! - Only the connection owning [`TRUSTED`] is served, and only from outside a sandbox
//!   ([`HostOnly`]); others get AccessDenied. A client's watch and grabs end when it gives up that
//!   name, leaves the bus, or the monitor loses [`NAME`].
//! - A key the compositor keeps private ([`Grabs::withheld`]) is told to no one, and neither is
//!   its release, even once the keys are no longer private.
//!
//! The compositor asks [`KeyMonitor::key`] on its input path: a short lock on the table and a
//! report queued for a thread of its own, dropped when [`QUEUE`] reports wait already.

use crate::mutex::lock;
use crate::peer::HostOnly;
use futures_util::StreamExt;
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex};
use zbus::message::Header;
use zbus::{Connection, MatchRule, MessageStream};

pub const NAME: &str = "org.freedesktop.a11y.Manager";
pub const PATH: &str = "/org/freedesktop/a11y/Manager";
const IFACE: &str = "org.freedesktop.a11y.KeyboardMonitor";
/// The name Orca's AT-SPI device takes before it watches (`<app id>.KeyboardMonitor`).
pub const TRUSTED: &str = "org.gnome.Orca.KeyboardMonitor";

/// The keys a reader may take as its own modifier: Insert, KP_Insert and Caps_Lock.
pub const READER_KEYS: [u32; 3] = [0xff63, 0xff9e, 0xffe5];

/// Reports waiting for the bus at most; a slow bus loses keys rather than holding them.
pub const QUEUE: usize = 256;
const MAX_MODIFIERS: usize = 16;
/// Orca sets four masks of a few hundred commands.
const MAX_KEYSTROKES: usize = 16384;

const DBUS: &str = "org.freedesktop.DBus";
const DBUS_PATH: &str = "/org/freedesktop/DBus";

/// One key from the seat.
#[derive(Clone, Copy, Debug)]
pub struct Key {
    pub pressed: bool,
    pub keysym: u32,
    /// The X modifier mask before the key: Shift 1, Lock 2, Control 4, Mod1 8, Mod2 (Num Lock) 16,
    /// Mod4 64.
    pub mods: u32,
    /// The xkb keycode (evdev + 8).
    pub keycode: u32,
    /// The character the keysym types, or 0.
    pub unichar: u32,
    pub time_ms: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// The key goes on as if no monitor ran.
    Pass,
    /// No program gets the key; the keyboard's state follows it.
    Grabbed,
    /// A grabbed modifier's lone press, or the release of one: neither programs nor the
    /// keyboard's state see it.
    Tapped,
}

#[derive(Default)]
struct Client {
    /// Its unique bus name.
    name: String,
    watch: bool,
    grab_all: bool,
    modifiers: Vec<u32>,
    keystrokes: Vec<(u32, u32)>,
}

/// A grabbed modifier's taps, by keycode: the last key and its time, whether the last was a
/// tap's release soon after its press, and the keys whose press was tapped.
#[derive(Default)]
struct Taps {
    last: Option<(u32, u32)>,
    saw_release: bool,
    tapped: HashSet<u32>,
}

impl Taps {
    /// Whether the key is a grabbed modifier's lone press, or the release of a tapped press.
    fn lone(&mut self, k: &Key, grabbed_modifier: bool, repeat_delay: u32) -> bool {
        let again = (self.last)
            .is_some_and(|(code, t)| code == k.keycode && k.time_ms.wrapping_sub(t) < repeat_delay);
        self.last = Some((k.keycode, k.time_ms));
        if !k.pressed {
            let tapped = self.tapped.remove(&k.keycode);
            self.saw_release = again && tapped;
            return tapped;
        }
        if !grabbed_modifier {
            return false;
        }
        if again && std::mem::take(&mut self.saw_release) {
            return false;
        }
        self.saw_release = false;
        self.tapped.insert(k.keycode);
        true
    }
}

/// The clients and the grabbed keys held down.
#[derive(Default)]
pub struct Grabs {
    clients: Vec<Client>,
    /// The keysym of each key whose press was grabbed, by keycode, until its release.
    held: HashMap<u32, u32>,
    taps: Taps,
    /// The keycodes pressed while private ([`Grabs::withheld`]), until their release.
    hidden: HashSet<u32>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
    TooManyGrabs,
}

impl Grabs {
    fn client(&mut self, name: &str) -> &mut Client {
        let i = match self.clients.iter().position(|c| c.name == name) {
            Some(i) => i,
            None => {
                self.clients.push(Client {
                    name: name.to_string(),
                    ..Client::default()
                });
                self.clients.len() - 1
            }
        };
        &mut self.clients[i]
    }

    pub fn watch(&mut self, name: &str, on: bool) {
        self.client(name).watch = on;
    }

    pub fn grab_all(&mut self, name: &str, on: bool) {
        self.client(name).grab_all = on;
    }

    /// Replace `name`'s grabs; modifiers outside [`READER_KEYS`] are dropped.
    pub fn set_key_grabs(
        &mut self,
        name: &str,
        mut modifiers: Vec<u32>,
        keystrokes: Vec<(u32, u32)>,
    ) -> Result<(), Refused> {
        if modifiers.len() > MAX_MODIFIERS || keystrokes.len() > MAX_KEYSTROKES {
            return Err(Refused::TooManyGrabs);
        }
        modifiers.retain(|m| READER_KEYS.contains(m));
        let c = self.client(name);
        c.modifiers = modifiers;
        c.keystrokes = keystrokes;
        Ok(())
    }

    /// Drop `name`'s watch and grabs; whether it had any.
    pub fn forget(&mut self, name: &str) -> bool {
        let before = self.clients.len();
        self.clients.retain(|c| c.name != name);
        self.clients.len() != before
    }

    pub fn clear(&mut self) {
        self.clients.clear();
    }

    pub fn serves(&self, name: &str) -> bool {
        self.clients.iter().any(|c| c.name == name)
    }

    /// Whether a key needs [`Grabs::key`]: some client listens, or a grabbed key is down.
    pub fn listening(&self) -> bool {
        !self.clients.is_empty()
            || !self.held.is_empty()
            || !self.taps.tapped.is_empty()
            || !self.hidden.is_empty()
    }

    /// `k` stays private (the lock, a password prompt): forget the grabbed keys held down, and
    /// keep its release from being told once the keys are no longer private.
    pub fn withheld(&mut self, k: &Key) {
        self.held.clear();
        self.taps = Taps::default();
        if k.pressed {
            self.hidden.insert(k.keycode);
        } else {
            self.hidden.remove(&k.keycode);
        }
    }

    fn grabs_for(&self, c: &Client, k: &Key) -> bool {
        let modifier_held = |m: &u32| self.held.values().any(|s| s == m);
        c.grab_all
            || (c.modifiers.iter()).any(|m| *m == k.keysym || modifier_held(m))
            || (c.keystrokes.iter()).any(|&(sym, mods)| sym == k.keysym && mods == k.mods)
    }

    /// What becomes of `k`, and the clients to tell about it.
    pub fn key(&mut self, k: &Key, repeat_delay: u32) -> (Verdict, Vec<String>) {
        if self.hidden.remove(&k.keycode) && !k.pressed {
            return (Verdict::Pass, Vec::new());
        }
        let grabbed_modifier = (self.clients.iter()).any(|c| c.modifiers.contains(&k.keysym));
        let lone = self.taps.lone(k, grabbed_modifier, repeat_delay);
        let tell = (self.clients.iter())
            .filter(|c| c.watch || self.grabs_for(c, k))
            .map(|c| c.name.clone())
            .collect();
        let grabbed = if !k.pressed {
            self.held.remove(&k.keycode).is_some()
        } else if grabbed_modifier && !lone {
            false
        } else {
            let any = (self.clients.iter()).any(|c| self.grabs_for(c, k));
            if any {
                self.held.insert(k.keycode, k.keysym);
            }
            any
        };
        let verdict = match (lone, grabbed) {
            (true, _) => Verdict::Tapped,
            (false, true) => Verdict::Grabbed,
            (false, false) => Verdict::Pass,
        };
        (verdict, tell)
    }
}

/// A key for one client, by its unique name.
pub struct Report {
    pub to: String,
    pub key: Key,
}

/// The compositor's side: the table the bus thread keeps and the queue to it.
#[derive(Clone)]
pub struct KeyMonitor {
    grabs: Arc<Mutex<Grabs>>,
    reports: SyncSender<Report>,
}

impl KeyMonitor {
    /// Serves the monitor on the session bus, or the bus at `address`, from threads of its own.
    pub fn spawn(address: Option<String>) -> KeyMonitor {
        KeyMonitor::judging(address, HostOnly::default())
    }

    fn judging(address: Option<String>, host_only: HostOnly) -> KeyMonitor {
        let (monitor, reports) = KeyMonitor::unserved();
        let grabs = monitor.grabs.clone();
        let run = move || {
            serve(address.as_deref(), &grabs, reports, host_only);
            lock(&grabs).clear();
        };
        if let Err(e) = std::thread::Builder::new()
            .name("a11y monitor".into())
            .spawn(run)
        {
            log::warn!("keyboard monitor thread: {e}");
        }
        monitor
    }

    /// A monitor with no bus, and what it would send.
    fn unserved() -> (KeyMonitor, Receiver<Report>) {
        let (tx, rx) = sync_channel(QUEUE);
        let monitor = KeyMonitor {
            grabs: Arc::new(Mutex::new(Grabs::default())),
            reports: tx,
        };
        (monitor, rx)
    }

    /// A monitor with no bus for a test: its table, to set clients on, and the reports it sends.
    pub fn detached() -> (KeyMonitor, Arc<Mutex<Grabs>>, Receiver<Report>) {
        let (monitor, rx) = KeyMonitor::unserved();
        let grabs = monitor.grabs.clone();
        (monitor, grabs, rx)
    }

    pub fn listening(&self) -> bool {
        lock(&self.grabs).listening()
    }

    pub fn withheld(&self, k: &Key) {
        lock(&self.grabs).withheld(k);
    }

    /// What becomes of `k`; the clients told are sent it without waiting. With the reports
    /// thread gone no client would hear a grabbed key, so every grab ends.
    pub fn key(&self, k: Key, repeat_delay: u32) -> Verdict {
        let (verdict, tell) = lock(&self.grabs).key(&k, repeat_delay);
        for to in tell {
            match self.reports.try_send(Report { to, key: k }) {
                Ok(()) => {}
                Err(TrySendError::Full(_)) => {
                    log::debug!("keyboard monitor: queue full; key dropped")
                }
                Err(TrySendError::Disconnected(_)) => {
                    let mut grabs = lock(&self.grabs);
                    *grabs = Grabs::default();
                    return Verdict::Pass;
                }
            }
        }
        verdict
    }
}

/// Serves the interface and follows the clients until the bus connection fails.
fn serve(
    address: Option<&str>,
    grabs: &Arc<Mutex<Grabs>>,
    reports: Receiver<Report>,
    host_only: HostOnly,
) {
    let builder = match address {
        Some(a) => zbus::connection::Builder::address(a),
        None => zbus::connection::Builder::session(),
    };
    let conn = match crate::connect(builder) {
        Ok(c) => c,
        Err(e) => {
            log::warn!("keyboard monitor: session bus: {e}");
            return;
        }
    };
    // Subscribed before the name is served, so no client gives up its name unseen.
    let gone = match crate::wait(departures(&conn)) {
        Ok(s) => s,
        Err(e) => {
            log::warn!("keyboard monitor: {e}");
            return;
        }
    };
    let iface = Monitor {
        grabs: grabs.clone(),
        host_only,
    };
    if let Err(e) = crate::wait(conn.object_server().at(PATH, iface)) {
        log::warn!("keyboard monitor: {e}");
        return;
    }
    // Queued, never replaceable: another holder keeps the name until it leaves.
    let flags = zbus::fdo::RequestNameFlags::empty();
    match crate::wait(conn.request_name_with_flags(NAME, flags)) {
        Ok(zbus::fdo::RequestNameReply::PrimaryOwner) => {
            log::info!("keyboard monitor: {NAME} is ours")
        }
        Ok(reply) => log::warn!("keyboard monitor: {NAME}: {reply:?}"),
        Err(e) => {
            log::warn!("keyboard monitor: {NAME}: {e}");
            return;
        }
    }
    let sender = conn.clone();
    let table = grabs.clone();
    let send = move || {
        for r in reports {
            // A client dropped while its keys waited hears none of them.
            if !lock(&table).serves(&r.to) {
                continue;
            }
            let k = r.key;
            let body = (!k.pressed, k.mods, k.keysym, k.unichar, k.keycode as u16);
            let sent = sender.emit_signal(Some(r.to.as_str()), PATH, IFACE, "KeyEvent", &body);
            if let Err(e) = crate::wait(sent) {
                log::debug!("keyboard monitor: KeyEvent to {}: {e}", r.to);
            }
        }
    };
    if let Err(e) = std::thread::Builder::new()
        .name("a11y key reports".into())
        .spawn(send)
    {
        log::warn!("keyboard monitor reports thread: {e}");
        return;
    }
    for departed in crate::blocking_iter(gone) {
        match departed {
            Departed::Owner(name) => {
                if lock(grabs).forget(&name) {
                    log::info!(
                        "keyboard monitor: {name} gave up {TRUSTED}; its watch and grabs ended"
                    );
                }
            }
            Departed::Name => {
                log::info!("keyboard monitor: lost {NAME}; every watch and grab ended");
                lock(grabs).clear();
            }
        }
    }
}

enum Departed {
    /// A connection gave up [`TRUSTED`], or left the bus with it.
    Owner(String),
    /// Another connection took [`NAME`].
    Name,
}

/// Each connection giving up [`TRUSTED`] and [`NAME`] going to another, as the bus itself
/// announces. Every client owns [`TRUSTED`] ([`Monitor::update`]), so one leaving the bus is among
/// them, and no other program that comes or goes wakes this thread.
async fn departures(
    conn: &Connection,
) -> zbus::Result<futures_util::stream::BoxStream<'static, Departed>> {
    let rule = |member: &'static str| {
        MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .sender(DBUS)
            .path(DBUS_PATH)
            .interface(DBUS)
            .member(member)
    };
    let left = rule("NameOwnerChanged").add_arg(TRUSTED).build()?;
    let left = MessageStream::for_match_rule(left, conn, None).await?;
    let lost = MessageStream::for_match_rule(rule("NameLost").build()?, conn, None).await?;
    let left = left.filter_map(|m| async move {
        let m = m.ok()?;
        let hdr = m.header();
        let (name, old, _): (String, String, String) = m.body().deserialize().ok()?;
        let from_bus = crate::broadcast_by(
            hdr.sender().map(|s| s.as_str()),
            hdr.destination().map(|d| d.as_str()),
            Some(DBUS),
        );
        (from_bus && name == TRUSTED && !old.is_empty()).then_some(Departed::Owner(old))
    });
    let lost = lost.filter_map(|m| async move {
        let m = m.ok()?;
        let from_bus = crate::sent_by(m.header().sender().map(|s| s.as_str()), Some(DBUS));
        let name: String = m.body().deserialize().ok()?;
        (from_bus && name == NAME).then_some(Departed::Name)
    });
    Ok(futures_util::stream::select(left, lost).boxed())
}

struct Monitor {
    grabs: Arc<Mutex<Grabs>>,
    host_only: HostOnly,
}

impl Monitor {
    /// The caller's unique name when it runs outside a sandbox and owns [`TRUSTED`], else
    /// AccessDenied.
    async fn admit(&self, hdr: &Header<'_>, conn: &Connection) -> zbus::fdo::Result<String> {
        self.host_only.check(conn, hdr).await?;
        let denied = || zbus::fdo::Error::AccessDenied("Access denied".into());
        let sender = hdr.sender().ok_or_else(denied)?.to_string();
        if crate::name_owner(conn, TRUSTED).await.as_deref() != Some(sender.as_str()) {
            log::debug!("keyboard monitor: {sender} does not own {TRUSTED}; refused");
            return Err(denied());
        }
        Ok(sender)
    }

    /// Runs `f` on the table for an admitted caller. A caller that gave up [`TRUSTED`] or left
    /// before it was added is dropped again, since its NameOwnerChanged may have come first.
    async fn update(
        &self,
        hdr: &Header<'_>,
        conn: &Connection,
        f: impl FnOnce(&mut Grabs, &str) -> Result<(), Refused>,
    ) -> zbus::fdo::Result<()> {
        let sender = self.admit(hdr, conn).await?;
        f(&mut lock(&self.grabs), &sender)
            .map_err(|r| zbus::fdo::Error::LimitsExceeded(format!("{r:?}")))?;
        if crate::name_owner(conn, TRUSTED).await.as_deref() != Some(sender.as_str()) {
            lock(&self.grabs).forget(&sender);
        }
        Ok(())
    }
}

#[zbus::interface(name = "org.freedesktop.a11y.KeyboardMonitor")]
impl Monitor {
    async fn grab_keyboard(
        &self,
        #[zbus(header)] hdr: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> zbus::fdo::Result<()> {
        self.update(&hdr, conn, |g, s| {
            g.grab_all(s, true);
            Ok(())
        })
        .await
    }

    async fn ungrab_keyboard(
        &self,
        #[zbus(header)] hdr: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> zbus::fdo::Result<()> {
        self.update(&hdr, conn, |g, s| {
            g.grab_all(s, false);
            Ok(())
        })
        .await
    }

    async fn watch_keyboard(
        &self,
        #[zbus(header)] hdr: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> zbus::fdo::Result<()> {
        self.update(&hdr, conn, |g, s| {
            g.watch(s, true);
            Ok(())
        })
        .await
    }

    async fn unwatch_keyboard(
        &self,
        #[zbus(header)] hdr: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> zbus::fdo::Result<()> {
        self.update(&hdr, conn, |g, s| {
            g.watch(s, false);
            Ok(())
        })
        .await
    }

    async fn set_key_grabs(
        &self,
        modifiers: Vec<u32>,
        keystrokes: Vec<(u32, u32)>,
        #[zbus(header)] hdr: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> zbus::fdo::Result<()> {
        self.update(&hdr, conn, |g, s| g.set_key_grabs(s, modifiers, keystrokes))
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const INSERT: u32 = 0xff63;
    const KP_INSERT: u32 = 0xff9e;
    const KP_0: u32 = 0xffb0;
    const CAPS: u32 = 0xffe5;
    const CTRL_L: u32 = 0xffe3;
    const SHIFT_L: u32 = 0xffe1;
    const S: u32 = 0x73;
    const CTRL: u32 = 4;
    const SHIFT: u32 = 1;
    const DELAY: u32 = 600;

    /// A key whose keycode stands for its keysym's key.
    fn key(pressed: bool, keysym: u32, mods: u32, time_ms: u32) -> Key {
        Key {
            pressed,
            keysym,
            mods,
            keycode: keysym & 0xff,
            unichar: 0,
            time_ms,
        }
    }

    /// A reader watching every key, grabbing Insert as its key and Ctrl+S.
    fn reader() -> Grabs {
        let mut g = Grabs::default();
        g.watch(":1.7", true);
        g.set_key_grabs(":1.7", vec![INSERT, KP_INSERT], vec![(S, CTRL)])
            .unwrap();
        g
    }

    fn verdicts(g: &mut Grabs, keys: &[Key]) -> Vec<Verdict> {
        keys.iter().map(|k| g.key(k, DELAY).0).collect()
    }

    #[test]
    fn a_keystroke_grab_swallows_only_its_own_chord() {
        let mut g = reader();
        let (v, tell) = g.key(&key(true, S, CTRL, 0), DELAY);
        assert_eq!(v, Verdict::Grabbed, "Ctrl+S is grabbed");
        assert_eq!(tell, [":1.7"]);
        assert_eq!(
            g.key(&key(false, S, 0, 10), DELAY).0,
            Verdict::Grabbed,
            "its release too"
        );
        assert_eq!(
            g.key(&key(true, S, 0, 20), DELAY).0,
            Verdict::Pass,
            "a plain s"
        );
        assert_eq!(
            g.key(&key(true, S, CTRL | 1, 30), DELAY).0,
            Verdict::Pass,
            "Ctrl+Shift+S is another chord"
        );
    }

    #[test]
    fn keys_typed_while_the_readers_key_is_held_are_grabbed_and_the_key_itself_tapped() {
        let mut g = reader();
        let v = verdicts(
            &mut g,
            &[
                key(true, INSERT, 0, 0),
                key(true, CTRL_L, 0, 100),
                key(true, S, CTRL, 200),
                key(false, S, CTRL, 300),
                key(false, CTRL_L, CTRL, 400),
                key(false, INSERT, 0, 1500),
                key(true, S, 0, 1600),
            ],
        );
        use Verdict::*;
        assert_eq!(
            v,
            [Tapped, Grabbed, Grabbed, Grabbed, Grabbed, Tapped, Pass]
        );
    }

    #[test]
    fn a_held_key_is_paired_with_its_release_by_keycode() {
        let mut g = reader();
        let keypad = |pressed, keysym, mods, t| Key {
            keycode: 90,
            ..key(pressed, keysym, mods, t)
        };
        let v = verdicts(
            &mut g,
            &[
                keypad(true, KP_INSERT, 0, 0),
                key(true, SHIFT_L, 0, 100),
                // With Shift down the keypad key reads KP_0.
                keypad(false, KP_0, SHIFT, 200),
                key(false, SHIFT_L, SHIFT, 300),
                key(true, S, 0, 400),
            ],
        );
        use Verdict::*;
        assert_eq!(v, [Tapped, Grabbed, Tapped, Grabbed, Pass]);
        assert!(g.held.is_empty(), "nothing stays held");
    }

    #[test]
    fn a_release_is_tapped_only_when_its_press_was() {
        let mut g = Grabs::default();
        g.watch(":1.7", true);
        assert_eq!(g.key(&key(true, INSERT, 0, 0), DELAY).0, Verdict::Pass);
        g.set_key_grabs(":1.7", vec![INSERT], vec![]).unwrap();
        assert_eq!(
            g.key(&key(false, INSERT, 0, 100), DELAY).0,
            Verdict::Pass,
            "the press reached the program, so its release does"
        );
    }

    #[test]
    fn a_key_pressed_while_withheld_is_told_to_no_one_at_its_release() {
        let mut g = reader();
        g.withheld(&key(true, S, 0, 0));
        assert_eq!(g.key(&key(false, S, 0, 50), DELAY), (Verdict::Pass, vec![]));
        assert_eq!(g.key(&key(true, S, 0, 100), DELAY).1, [":1.7"]);
        assert_eq!(g.key(&key(false, S, 0, 150), DELAY).1, [":1.7"]);
        g.withheld(&key(true, S, 0, 200));
        assert_eq!(
            g.key(&key(true, S, 0, 300), DELAY).1,
            [":1.7"],
            "a press means the withheld key came up unseen"
        );
        assert_eq!(g.key(&key(false, S, 0, 350), DELAY).1, [":1.7"]);
    }

    #[test]
    fn the_readers_key_pressed_twice_quickly_goes_through_the_second_time() {
        let mut g = reader();
        let v = verdicts(
            &mut g,
            &[
                key(true, INSERT, 0, 0),
                key(false, INSERT, 0, 100),
                key(true, INSERT, 0, 200),
                key(false, INSERT, 0, 300),
                key(true, INSERT, 0, 2000),
            ],
        );
        use Verdict::*;
        assert_eq!(v, [Tapped, Tapped, Pass, Pass, Tapped]);
        let mut g = reader();
        let slow = verdicts(
            &mut g,
            &[key(true, INSERT, 0, 0), key(false, INSERT, 0, 100)],
        );
        assert_eq!(slow, [Tapped, Tapped]);
        assert_eq!(
            g.key(&key(true, INSERT, 0, 100 + DELAY), DELAY).0,
            Tapped,
            "a second press after the repeat delay is a new tap"
        );
    }

    #[test]
    fn only_the_reader_keys_can_be_grabbed_modifiers() {
        let mut g = Grabs::default();
        g.set_key_grabs(":1.7", vec![SHIFT_L, CTRL_L, CAPS], vec![])
            .unwrap();
        assert_eq!(g.key(&key(true, SHIFT_L, 0, 0), DELAY).0, Verdict::Pass);
        assert_eq!(
            g.key(&key(true, S, SHIFT, 10), DELAY).0,
            Verdict::Pass,
            "a capital is not grabbed"
        );
        assert_eq!(g.key(&key(true, CAPS, 0, 20), DELAY).0, Verdict::Tapped);
    }

    #[test]
    fn with_no_client_nothing_is_grabbed_or_told() {
        let mut g = Grabs::default();
        assert!(!g.listening());
        for k in [key(true, INSERT, 0, 0), key(true, S, CTRL, 10)] {
            assert_eq!(g.key(&k, DELAY), (Verdict::Pass, vec![]));
        }
        let (monitor, _grabs, reports) = KeyMonitor::detached();
        assert_eq!(monitor.key(key(true, S, CTRL, 0), DELAY), Verdict::Pass);
        assert!(reports.try_recv().is_err(), "nothing is reported");
    }

    #[test]
    fn a_client_that_leaves_takes_its_grabs_with_it() {
        let mut g = reader();
        assert!(g.forget(":1.7"));
        assert!(!g.listening());
        assert_eq!(
            g.key(&key(true, S, CTRL, 0), DELAY),
            (Verdict::Pass, vec![])
        );
        let mut g = reader();
        g.key(&key(true, INSERT, 0, 0), DELAY);
        g.forget(":1.7");
        assert_eq!(
            g.key(&key(true, S, 0, 10), DELAY).0,
            Verdict::Pass,
            "a reader's key held as it left grabs nothing after"
        );
    }

    #[test]
    fn caps_lock_as_the_readers_key_is_tapped_and_a_full_queue_drops_keys() {
        let (monitor, grabs, reports) = KeyMonitor::detached();
        lock(&grabs).watch(":1.7", true);
        lock(&grabs)
            .set_key_grabs(":1.7", vec![CAPS], vec![])
            .unwrap();
        assert_eq!(monitor.key(key(true, CAPS, 0, 0), DELAY), Verdict::Tapped);
        assert_eq!(
            monitor.key(key(false, CAPS, 0, 2000), DELAY),
            Verdict::Tapped
        );
        for t in 0..QUEUE as u32 * 2 {
            assert_eq!(
                monitor.key(key(t % 2 == 0, S, 0, 3000 + t), DELAY),
                Verdict::Pass
            );
        }
        assert_eq!(
            reports.try_iter().count(),
            QUEUE,
            "the queue holds {QUEUE} reports"
        );
    }

    #[test]
    fn with_the_reports_thread_gone_every_grab_ends() {
        let (monitor, grabs, reports) = KeyMonitor::detached();
        lock(&grabs).watch(":1.7", true);
        lock(&grabs).grab_all(":1.7", true);
        drop(reports);
        assert_eq!(monitor.key(key(true, S, 0, 0), DELAY), Verdict::Pass);
        assert!(!monitor.listening());
    }

    #[test]
    fn grabs_are_capped() {
        let mut g = Grabs::default();
        let many = vec![(S, 0); MAX_KEYSTROKES + 1];
        assert_eq!(
            g.set_key_grabs(":1.1", vec![], many),
            Err(Refused::TooManyGrabs)
        );
    }

    mod bus {
        use super::*;
        use crate::testbus::{self, CEILING, until};

        type Heard = std::sync::mpsc::Receiver<(bool, u32, u32, u32, u16)>;

        /// The KeyEvents `conn` hears.
        fn heard(conn: &Connection) -> Heard {
            let rule = MatchRule::builder()
                .msg_type(zbus::message::Type::Signal)
                .interface(IFACE)
                .member("KeyEvent")
                .build()
                .unwrap();
            let events = zbus::block_on(MessageStream::for_match_rule(rule, conn, None)).unwrap();
            let (tx, heard) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                for m in crate::blocking_iter(events).flatten() {
                    if let Ok(body) = m.body().deserialize() {
                        let _ = tx.send(body);
                    }
                }
            });
            heard
        }

        /// A monitor on a private bus, a stranger's connection, and a reader holding [`TRUSTED`]
        /// that watches, grabs Insert and Ctrl+S, and hears its KeyEvents.
        fn served() -> Option<(testbus::Bus, KeyMonitor, Connection, Connection, Heard)> {
            let Some(bus) = testbus::bus_with_no_services() else {
                testbus::skipped("no dbus-daemon");
                return None;
            };
            let monitor = KeyMonitor::spawn(Some(bus.1.clone()));
            let (reader, stranger) = zbus::block_on(async {
                (
                    testbus::connect(&bus.1).await,
                    testbus::connect(&bus.1).await,
                )
            });
            until("the monitor owns its name", || {
                zbus::block_on(crate::name_owner(&stranger, NAME)).is_some()
            });
            zbus::block_on(reader.request_name(TRUSTED)).unwrap();
            let events = heard(&reader);
            call(&reader, "WatchKeyboard", &()).unwrap();
            let grabs = (vec![INSERT], vec![(S, CTRL)]);
            call(&reader, "SetKeyGrabs", &grabs).unwrap();
            Some((bus, monitor, reader, stranger, events))
        }

        fn call<B: serde::Serialize + zbus::zvariant::DynamicType>(
            c: &Connection,
            method: &str,
            body: &B,
        ) -> zbus::Result<zbus::Message> {
            zbus::block_on(c.call_method(Some(NAME), PATH, Some(IFACE), method, body))
        }

        fn denied(e: &zbus::Error) -> bool {
            crate::error::name(e).as_deref() == Some("org.freedesktop.DBus.Error.AccessDenied")
        }

        fn chord(pressed: bool, t: u32) -> Key {
            Key {
                keycode: 39,
                unichar: u32::from('s'),
                ..key(pressed, S, CTRL, t)
            }
        }

        #[test]
        fn only_the_readers_name_is_served_and_its_grabs_end_when_it_leaves() {
            let Some((_bus, monitor, reader, stranger, events)) = served() else {
                return;
            };
            let refused = call(&stranger, "WatchKeyboard", &()).unwrap_err();
            assert!(
                denied(&refused),
                "a caller without the reader's name is refused: {refused:?}"
            );
            assert_eq!(monitor.key(chord(true, 0), DELAY), Verdict::Grabbed);
            assert_eq!(
                events.recv_timeout(CEILING).unwrap(),
                (false, CTRL, S, u32::from('s'), 39),
                "the reader hears the chord"
            );
            assert_eq!(monitor.key(chord(false, 10), DELAY), Verdict::Grabbed);
            // The signal stream holds a clone of the connection: close them all.
            zbus::block_on(reader.close()).unwrap();
            until("the reader's grabs end", || !monitor.listening());
            assert_eq!(monitor.key(chord(true, 20), DELAY), Verdict::Pass);
        }

        #[test]
        fn a_sandboxed_owner_of_the_readers_name_is_refused() {
            let Some(bus) = testbus::bus_with_no_services() else {
                return;
            };
            let proc = crate::peer::tests::sandboxed_proc();
            let monitor = KeyMonitor::judging(Some(bus.1.clone()), HostOnly::under(proc.path()));
            let app = zbus::block_on(testbus::connect(&bus.1));
            until("the monitor owns its name", || {
                zbus::block_on(crate::name_owner(&app, NAME)).is_some()
            });
            zbus::block_on(app.request_name(TRUSTED)).unwrap();
            let grabs = (vec![INSERT], vec![(S, CTRL)]);
            for refused in [
                call(&app, "WatchKeyboard", &()),
                call(&app, "GrabKeyboard", &()),
                call(&app, "SetKeyGrabs", &grabs),
            ] {
                assert!(refused.as_ref().is_err_and(denied), "{refused:?}");
            }
            assert!(!monitor.listening());
        }

        #[test]
        fn programs_coming_and_going_do_not_wake_the_monitor() {
            let Some(bus) = testbus::bus_with_no_services() else {
                return testbus::skipped("no dbus-daemon");
            };
            let join = || zbus::block_on(testbus::connect(&bus.1));
            let ours = join();
            let mut heard = MessageStream::from(&ours);
            let mut gone = zbus::block_on(departures(&ours)).unwrap();
            zbus::block_on(join().close()).unwrap();
            let reader = join();
            zbus::block_on(reader.request_name(TRUSTED)).unwrap();
            let name = reader.unique_name().unwrap().to_string();
            zbus::block_on(reader.close()).unwrap();
            let Some(Departed::Owner(left)) = crate::wait(gone.next()) else {
                panic!("the reader left the bus");
            };
            assert_eq!(left, name);
            let mut told = Vec::new();
            while told.len() < 2 {
                let m = crate::wait(heard.next()).unwrap().unwrap();
                if m.header().member().is_some_and(|m| m == "NameOwnerChanged") {
                    let (name, _, new): (String, String, String) = m.body().deserialize().unwrap();
                    told.push((name, new.is_empty()));
                }
            }
            assert_eq!(
                told,
                [(TRUSTED.to_string(), false), (TRUSTED.to_string(), true)],
                "the bus tells of the reader's name alone"
            );
        }

        #[test]
        fn a_reader_that_gives_up_the_name_hears_no_more_keys() {
            let Some((_bus, monitor, reader, _stranger, events)) = served() else {
                return;
            };
            zbus::block_on(reader.release_name(TRUSTED)).unwrap();
            until("the reader's watch ends", || !monitor.listening());
            assert_eq!(monitor.key(chord(true, 0), DELAY), Verdict::Pass);
            assert_eq!(monitor.key(chord(false, 10), DELAY), Verdict::Pass);
            assert!(
                events
                    .recv_timeout(std::time::Duration::from_millis(200))
                    .is_err(),
                "the connection is still up but hears nothing"
            );
        }
    }
}
