//! Keys reported to the AT-SPI registry, and waiting for the accessibility bus.
//!
//! A screen reader under Wayland cannot see the keyboard: Orca learns of keys from the toolkit with
//! the focus, through `DeviceEventController.NotifyListenersSync`. It needs them to know that an
//! arrow key moved a caret or highlight, and so to say the new line or row.

use std::collections::VecDeque;
use std::sync::mpsc::{SyncSender, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::mutex::lock;
use crate::presses::Presses;

use futures_util::StreamExt;

use zeroize::Zeroizing;

/// Runs `ready` on its own thread once the accessibility bus answers. accesskit_unix connects once,
/// at a process's first adapter, and a call failing while the bus still starts leaves the process
/// unseen by readers for good, so make the first adapter only after `ready`.
pub fn when_bus_ready(ready: impl FnOnce() + Send + 'static) {
    let run = move || match crate::session() {
        Ok(session) => wait_for_bus(&session, ready),
        Err(e) => log::warn!("session bus: {e}; screen readers get no trees"),
    };
    if let Err(e) = std::thread::Builder::new()
        .name("a11y bus wait".into())
        .spawn(run)
    {
        log::warn!("a11y bus wait thread: {e}");
    }
}

const LAUNCHER: &str = "org.a11y.Bus";

/// Returns without running `ready` when the session bus closes first. With no launcher on the bus
/// and none to start, it sleeps until one takes `org.a11y.Bus`; one that fails to answer is read
/// again on [`retry_after`]'s timer.
fn wait_for_bus(session: &zbus::Connection, ready: impl FnOnce()) {
    // Subscribed before the first read, so a launcher that comes during it is seen.
    let mut launchers = match crate::wait(launchers(session)) {
        Ok(l) => l,
        Err(e) => {
            log::warn!("accessibility bus: cannot follow {LAUNCHER}: {e}");
            return;
        }
    };
    let mut attempt = 0;
    loop {
        let retry = match status(session) {
            Ok(()) => return ready(),
            Err(e) if absent(session, &e) => {
                log::info!("accessibility bus: {e}; waiting for a launcher");
                None
            }
            Err(e) => {
                let retry = retry_after(attempt);
                attempt += 1;
                match retry {
                    Some(wait) => log::debug!("accessibility bus: {e}; retrying in {wait:?}"),
                    None => log::info!("accessibility bus: {e}; waiting for a new launcher"),
                }
                retry
            }
        };
        match crate::wait(woken(&mut launchers, retry)) {
            Woke::Launcher(name) => {
                log::info!("accessibility bus: {LAUNCHER} taken by {name}");
                attempt = 0;
            }
            Woke::Retry => {}
            Woke::Closed => {
                log::info!("session bus closed; screen readers get no trees");
                return;
            }
        }
    }
}

/// Whether nothing owns `org.a11y.Bus` and the session bus has no service file for it.
fn absent(session: &zbus::Connection, e: &zbus::Error) -> bool {
    crate::error::name(e).is_some_and(|n| n == "org.freedesktop.DBus.Error.ServiceUnknown")
        && crate::wait(crate::name_owner(session, LAUNCHER)).is_none()
}

enum Woke {
    Launcher(String),
    Retry,
    Closed,
}

/// [`Woke::Retry`] after `retry`, when one is given.
async fn woken(
    launchers: &mut (impl futures_util::Stream<Item = String> + Unpin),
    retry: Option<Duration>,
) -> Woke {
    let launcher = async {
        match launchers.next().await {
            Some(name) => Woke::Launcher(name),
            None => Woke::Closed,
        }
    };
    let timer = async {
        match retry {
            Some(wait) => {
                async_io::Timer::after(wait).await;
                Woke::Retry
            }
            None => std::future::pending().await,
        }
    };
    futures_lite::future::or(launcher, timer).await
}

/// The unique names taking `org.a11y.Bus`, as they take it.
async fn launchers(
    session: &zbus::Connection,
) -> zbus::Result<impl futures_util::Stream<Item = String> + Unpin> {
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(crate::DBUS)
        .path(crate::DBUS_PATH)
        .interface(crate::DBUS)
        .member("NameOwnerChanged")
        .add_arg(LAUNCHER)
        .build()?;
    let changes = zbus::MessageStream::for_match_rule(rule, session, None).await?;
    Ok(changes.filter_map(|m| {
        let taken = match m.ok().and_then(|m| crate::owner_item(m, LAUNCHER)) {
            Some(crate::Item::Owner(owner)) => owner,
            _ => None,
        };
        futures_util::future::ready(taken)
    }))
}

/// Runs `restarted` when a reader turns on an accessibility bus restarted since the host made its
/// adapters: accesskit_unix joins the new bus only with its root, so the host makes them again.
/// Call once [`when_bus_ready`] has answered.
pub fn on_bus_restart(restarted: impl Fn() + Send + 'static) {
    let run = move || {
        if let Err(e) = follow_launcher(&restarted) {
            log::info!("accessibility bus watch: {e}; a restarted bus is not rejoined");
        }
    };
    if let Err(e) = std::thread::Builder::new()
        .name("a11y bus watch".into())
        .spawn(run)
    {
        log::warn!("a11y bus watch thread: {e}");
    }
}

/// accesskit_unix hears the same signal and must join the new bus first.
const REJOIN_AFTER: Duration = Duration::from_secs(1);

fn follow_launcher(restarted: &impl Fn()) -> zbus::Result<()> {
    let conn = crate::session()?;
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender("org.a11y.Bus")
        .path("/org/a11y/bus")
        .interface("org.freedesktop.DBus.Properties")
        .member("PropertiesChanged")
        .add_arg("org.a11y.Status")
        .build()?;
    let signals = crate::wait(zbus::MessageStream::for_match_rule(rule, &conn, None))?;
    let owner = crate::wait(async {
        zbus::fdo::DBusProxy::new(&conn)
            .await?
            .get_name_owner("org.a11y.Bus".try_into()?)
            .await
    })
    .ok()
    .map(|o| o.to_string());
    let mut launcher = Launcher::new(owner);
    for msg in crate::blocking_iter(signals) {
        let msg = msg?;
        let header = msg.header();
        let Some(sender) = header.sender() else {
            continue;
        };
        let Ok((_, changed, _)) = msg.body().deserialize::<(
            String,
            std::collections::HashMap<String, zbus::OwnedVariant>,
            Vec<String>,
        )>() else {
            continue;
        };
        let enabled = changed
            .get("IsEnabled")
            .and_then(|v| bool::try_from(v).ok());
        if launcher.heard(sender.as_str(), enabled) {
            log::info!("accessibility bus restarted; making the adapters again");
            std::thread::sleep(REJOIN_AFTER);
            restarted();
        }
    }
    Ok(())
}

/// The launcher behind `org.a11y.Bus`, followed through its signals.
#[derive(Debug, Default)]
struct Launcher {
    /// The unique name the adapters last joined.
    owner: Option<String>,
    /// Another launcher took the name since.
    stale: bool,
}

impl Launcher {
    fn new(owner: Option<String>) -> Launcher {
        Launcher {
            owner,
            stale: false,
        }
    }

    /// For a PropertiesChanged on `org.a11y.Status`, `enabled` being a changed IsEnabled. True when
    /// the adapters are to be made again: a reader turned on a newer launcher than they joined.
    fn heard(&mut self, sender: &str, enabled: Option<bool>) -> bool {
        if self.owner.as_deref() != Some(sender) {
            self.stale |= self.owner.is_some();
            self.owner = Some(sender.to_string());
        }
        if enabled == Some(true) && self.stale {
            self.stale = false;
            return true;
        }
        false
    }
}

/// 250 ms doubling to 4 s; `None` after about a minute.
pub fn retry_after(attempt: u32) -> Option<Duration> {
    const FIRST_MS: u64 = 250;
    const MOST_MS: u64 = 4_000;
    const ATTEMPTS: u32 = 20;
    (attempt < ATTEMPTS).then(|| Duration::from_millis((FIRST_MS << attempt.min(4)).min(MOST_MS)))
}

/// What accesskit_unix's first adapter goes through: `org.a11y.Status`'s properties, then the
/// accessibility bus and its registry.
fn status(session: &zbus::Connection) -> zbus::Result<()> {
    zbus::block_on(async {
        session
            .call_method(
                Some("org.a11y.Bus"),
                "/org/a11y/bus",
                Some("org.freedesktop.DBus.Properties"),
                "GetAll",
                &("org.a11y.Status",),
            )
            .await?;
        a11y_bus(session)
            .await?
            .call_method(
                Some("org.a11y.atspi.Registry"),
                "/org/a11y/atspi/registry",
                Some("org.freedesktop.DBus.Peer"),
                "Ping",
                &(),
            )
            .await?;
        Ok(())
    })
}

pub struct KeyNote {
    pub pressed: bool,
    pub keysym: u32,
    pub keycode: u32,
    /// The X modifier mask: Shift 1, Lock 2, Control 4, Mod1 (Alt) 8, Mod2 (Num Lock) 16, Mod4 (Super) 64.
    pub mods: u32,
    pub time: u32,
    pub text: Zeroizing<String>,
    pub is_text: bool,
}

/// Keys that wait while the registry takes one.
const QUEUE: usize = 256;

/// The keys to report, each with whether it repeats a press that went in.
#[derive(Default)]
struct KeyQueue {
    keys: VecDeque<(KeyNote, bool)>,
    presses: Presses,
}

impl KeyQueue {
    fn add(&mut self, note: KeyNote) {
        let repeat = note.pressed && self.presses.went_in(note.keycode);
        let room = self.keys.len() < QUEUE;
        if self.presses.admit(note.keycode, note.pressed, room) {
            self.keys.push_back((note, repeat));
        }
    }

    fn next(&mut self) -> Option<KeyNote> {
        self.keys.pop_front().map(|(note, _)| note)
    }

    fn drop_old(&mut self) {
        let mut lost = Presses::default();
        // A lost repeat leaves the press before it told, so the release still goes out.
        (self.keys).retain(|(k, repeat)| !repeat && lost.admit(k.keycode, k.pressed, false));
        self.presses.lose(lost);
    }
}

/// On its own thread, since the calls block on the bus. Start it once a screen reader first asks
/// for a tree.
pub struct KeyEcho {
    waiting: Arc<Mutex<KeyQueue>>,
    wake: SyncSender<()>,
}

impl KeyEcho {
    pub fn spawn() -> KeyEcho {
        KeyEcho::over(crate::session)
    }

    fn over(session: impl Fn() -> zbus::Result<zbus::Connection> + Send + 'static) -> KeyEcho {
        let (wake, woken) = sync_channel(1);
        let waiting = Arc::<Mutex<KeyQueue>>::default();
        let keys = waiting.clone();
        let run = move || {
            let next = || lock(&keys).next();
            let mut conn = None;
            while woken.recv().is_ok() {
                while let Some(note) = next() {
                    let Err(e) = tell(&mut conn, &session, &note) else {
                        continue;
                    };
                    log::debug!("NotifyListenersSync: {e}");
                    // A registry that comes back is told the present, not what was typed meanwhile.
                    if crate::error::timed_out(&e) {
                        lock(&keys).drop_old();
                    }
                }
            }
        };
        if let Err(e) = std::thread::Builder::new()
            .name("a11y keys".into())
            .spawn(run)
        {
            log::warn!("a11y keys thread: {e}");
        }
        KeyEcho { waiting, wake }
    }

    /// Never waits: a press that finds [`QUEUE`] keys waiting is not reported.
    pub fn send(&self, note: KeyNote) {
        lock(&self.waiting).add(note);
        let _ = self.wake.try_send(());
    }
}

/// Connects when there is no connection, and once more when a restarted bus closed it.
fn tell(
    conn: &mut Option<zbus::Connection>,
    session: &impl Fn() -> zbus::Result<zbus::Connection>,
    note: &KeyNote,
) -> zbus::Result<()> {
    if let Some(open) = conn {
        match notify(open, note) {
            Err(e) if crate::error::name(&e).is_none() && !crate::error::timed_out(&e) => {}
            told => return told,
        }
    }
    let session = session()?;
    notify(conn.insert(zbus::block_on(a11y_bus(&session))?), note)
}

fn notify(conn: &zbus::Connection, n: &KeyNote) -> zbus::Result<()> {
    let event = (
        u32::from(!n.pressed),
        n.keysym as i32,
        n.keycode as i32,
        n.mods as i32,
        n.time as i32,
        n.text.as_str(),
        n.is_text,
    );
    crate::wait(conn.call_method(
        Some("org.a11y.atspi.Registry"),
        "/org/a11y/atspi/registry/deviceeventcontroller",
        Some("org.a11y.atspi.DeviceEventController"),
        "NotifyListenersSync",
        &(event,),
    ))
    .map(drop)
}

async fn a11y_bus(session: &zbus::Connection) -> zbus::Result<zbus::Connection> {
    let at = address(session).await?;
    let bus = zbus::connection::Builder::address(at.as_str()).method_timeout(crate::METHOD_TIMEOUT);
    // The method timeout leaves the handshake out.
    crate::within(crate::METHOD_TIMEOUT, bus.build()).await
}

/// From `org.a11y.Bus` on `session`.
pub async fn address(session: &zbus::Connection) -> zbus::Result<String> {
    let reply = session
        .call_method(
            Some("org.a11y.Bus"),
            "/org/a11y/bus",
            Some("org.a11y.Bus"),
            "GetAddress",
            &(),
        )
        .await?;
    reply.body().deserialize()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testbus::{Bus, CEILING, bus_with_no_services, connect, serve};
    use std::sync::mpsc::{Receiver, Sender, channel};

    struct FakeStatus;

    #[zbus::interface(name = "org.a11y.Status")]
    impl FakeStatus {
        #[zbus(property)]
        fn is_enabled(&self) -> bool {
            true
        }
    }

    /// Hands out `address`; with `hang_up`, reports the call there and never answers it.
    struct FakeLauncher {
        address: String,
        hang_up: Option<Sender<()>>,
    }

    #[zbus::interface(name = "org.a11y.Bus")]
    impl FakeLauncher {
        async fn get_address(&self) -> String {
            if let Some(asked) = &self.hang_up {
                let _ = asked.send(());
                std::future::pending::<()>().await;
            }
            self.address.clone()
        }
    }

    struct FakeRegistry;

    #[zbus::interface(name = "org.a11y.atspi.Registry")]
    impl FakeRegistry {}

    fn launcher(session: &str, a11y: &str, hang_up: Option<Sender<()>>) -> zbus::Connection {
        zbus::block_on(async {
            let conn = connect(session).await;
            serve(&conn, "/org/a11y/bus", FakeStatus).await;
            let address = a11y.to_string();
            serve(&conn, "/org/a11y/bus", FakeLauncher { address, hang_up }).await;
            conn.request_name("org.a11y.Bus").await.unwrap();
            conn
        })
    }

    fn registry(a11y: &Bus) -> zbus::Connection {
        zbus::block_on(async {
            let conn = connect(&a11y.1).await;
            serve(&conn, "/org/a11y/atspi/registry", FakeRegistry).await;
            conn.request_name("org.a11y.atspi.Registry").await.unwrap();
            conn
        })
    }

    /// A [`wait_for_bus`] on its own thread, which sends "ready", then "ended" when it returns.
    struct Waiting {
        tid: libc::pid_t,
        heard: Receiver<&'static str>,
    }

    fn start_wait(session: &str) -> Waiting {
        let conn = zbus::block_on(connect(session));
        let (tx, heard) = channel();
        let (tid_tx, tid) = channel();
        std::thread::spawn(move || {
            // SAFETY: gettid takes nothing and cannot fail.
            let _ = tid_tx.send(unsafe { libc::gettid() });
            wait_for_bus(&conn, || {
                let _ = tx.send("ready");
            });
            let _ = tx.send("ended");
        });
        Waiting {
            tid: tid.recv().unwrap(),
            heard,
        }
    }

    /// How often the thread has gone to sleep.
    fn sleeps(tid: libc::pid_t) -> u64 {
        let status = std::fs::read_to_string(format!("/proc/self/task/{tid}/status")).unwrap();
        status
            .lines()
            .find_map(|l| l.strip_prefix("voluntary_ctxt_switches:"))
            .unwrap()
            .trim()
            .parse()
            .unwrap()
    }

    /// Once its first read has found no launcher.
    fn start_wait_past_first_read(session: &str) -> Waiting {
        let told = crate::testbus::told_no_owner(session);
        let wait = start_wait(session);
        told.recv_timeout(CEILING)
            .expect("the wait's first read finds no launcher");
        wait
    }

    /// Long enough for a wait's read to fail, or to join a bus it should not.
    const SETTLE: Duration = Duration::from_millis(500);

    #[test]
    fn the_wait_sleeps_while_no_accessibility_bus_is_on_the_session_bus() {
        let Some(session) = bus_with_no_services() else {
            return;
        };
        let wait = start_wait_past_first_read(&session.1);
        std::thread::sleep(SETTLE);
        let before = sleeps(wait.tid);
        std::thread::sleep(Duration::from_secs(3));
        assert_eq!(sleeps(wait.tid) - before, 0, "wakes over 3 s");
        assert!(wait.heard.try_recv().is_err(), "still waiting");
        drop(session);
        assert_eq!(
            wait.heard.recv_timeout(CEILING),
            Ok("ended"),
            "the wait ends with the session bus"
        );
    }

    #[test]
    fn a_bus_already_on_the_session_bus_is_joined_at_once() {
        let (Some(session), Some(a11y)) = (bus_with_no_services(), bus_with_no_services()) else {
            return;
        };
        let _registry = registry(&a11y);
        let _launcher = launcher(&session.1, &a11y.1, None);
        let wait = start_wait(&session.1);
        assert_eq!(wait.heard.recv_timeout(CEILING), Ok("ready"));
    }

    #[test]
    fn an_accessibility_bus_that_comes_after_the_wait_began_is_joined() {
        let (Some(session), Some(a11y)) = (bus_with_no_services(), bus_with_no_services()) else {
            return;
        };
        let wait = start_wait_past_first_read(&session.1);
        assert!(wait.heard.try_recv().is_err(), "nothing to join yet");
        let _registry = registry(&a11y);
        let _launcher = launcher(&session.1, &a11y.1, None);
        assert_eq!(wait.heard.recv_timeout(CEILING), Ok("ready"));
    }

    #[test]
    fn a_launcher_gone_before_it_gave_the_address_is_waited_past_to_the_next() {
        let (Some(session), Some(a11y)) = (bus_with_no_services(), bus_with_no_services()) else {
            return;
        };
        let _registry = registry(&a11y);
        let wait = start_wait_past_first_read(&session.1);
        let (asked_tx, asked) = channel();
        let first = launcher(&session.1, &a11y.1, Some(asked_tx));
        asked
            .recv_timeout(CEILING)
            .expect("the first launcher is asked");
        zbus::block_on(first.close()).unwrap();
        assert!(
            wait.heard.recv_timeout(SETTLE).is_err(),
            "nothing joined on a gone launcher"
        );
        let _second = launcher(&session.1, &a11y.1, None);
        assert_eq!(wait.heard.recv_timeout(CEILING), Ok("ready"));
    }

    #[derive(Clone, Copy, Debug)]
    enum Step {
        Down(u32),
        Up(u32),
        Full,
        Told,
        Late,
    }

    #[test]
    fn a_release_is_dropped_only_with_a_press_dropped_here() {
        use Step::*;
        const INSERT: u32 = 118;
        const A: u32 = 38;
        const FILL: u32 = 1000;
        for (steps, left) in [
            (
                &[Down(INSERT), Told, Down(A), Up(A), Up(INSERT), Late][..],
                &[(INSERT, false)][..],
            ),
            // A repeat.
            (
                &[Down(INSERT), Told, Down(INSERT), Up(INSERT), Late],
                &[(INSERT, false)],
            ),
            (&[Down(A), Told, Up(A), Down(A), Up(A), Late], &[(A, false)]),
            // Pressed in another program.
            (&[Down(A), Up(INSERT), Late], &[(INSERT, false)]),
            (&[Full, Up(INSERT)], &[(INSERT, false)]),
            (&[Down(A), Late, Up(A)], &[]),
            (
                &[Down(A), Told, Up(A), Full, Down(A), Late, Up(A)],
                &[(A, false)],
            ),
            (
                &[Full, Down(A), Told, Up(A), Down(A), Up(A)],
                &[(A, true), (A, false)],
            ),
        ] {
            let mut queue = KeyQueue::default();
            let key = |queue: &mut KeyQueue, keycode, pressed| {
                queue.add(KeyNote {
                    pressed,
                    keysym: 0,
                    keycode,
                    mods: 0,
                    time: 0,
                    text: Default::default(),
                    is_text: false,
                })
            };
            for step in steps {
                match *step {
                    Down(code) => key(&mut queue, code, true),
                    Up(code) => key(&mut queue, code, false),
                    Full => {
                        (queue.keys.len()..QUEUE)
                            .for_each(|i| key(&mut queue, FILL + i as u32, true));
                    }
                    Told => drop(queue.next()),
                    Late => queue.drop_old(),
                }
            }
            let waits: Vec<_> = std::iter::from_fn(|| queue.next())
                .map(|n| (n.keycode, n.pressed))
                .filter(|&(code, _)| code < FILL)
                .collect();
            assert_eq!(waits, left, "{steps:?}");
        }
    }

    #[test]
    fn an_accessibility_bus_that_takes_a_connection_and_says_nothing_is_given_up() {
        let Some(session) = bus_with_no_services() else {
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bus");
        let _deaf = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let _launcher = launcher(&session.1, &format!("unix:path={}", path.display()), None);
        let started = std::time::Instant::now();
        let joined = zbus::block_on(async {
            let conn = connect(&session.1).await;
            crate::within(CEILING, a11y_bus(&conn)).await
        });
        assert!(crate::error::timed_out(&joined.unwrap_err()));
        assert!(started.elapsed() < CEILING);
    }

    /// Tells each key's keysym; answers none for the first.
    struct HungOnce {
        heard: Sender<i32>,
        hung: std::sync::atomic::AtomicBool,
    }

    #[zbus::interface(name = "org.a11y.atspi.DeviceEventController")]
    impl HungOnce {
        async fn notify_listeners_sync(
            &self,
            event: (u32, i32, i32, i32, i32, String, bool),
        ) -> bool {
            let _ = self.heard.send(event.1);
            if !self.hung.swap(true, std::sync::atomic::Ordering::Relaxed) {
                std::future::pending::<()>().await;
            }
            true
        }
    }

    #[test]
    fn keys_typed_while_the_registry_hangs_are_dropped_and_the_next_one_goes_out() {
        let (Some(session), Some(a11y)) = (bus_with_no_services(), bus_with_no_services()) else {
            return;
        };
        let (tx, heard) = channel();
        let registry = registry(&a11y);
        let keys = HungOnce {
            heard: tx,
            hung: Default::default(),
        };
        let path = "/org/a11y/atspi/registry/deviceeventcontroller";
        zbus::block_on(serve(&registry, path, keys));
        let _launcher = launcher(&session.1, &a11y.1, None);
        let conn = zbus::block_on(connect(&session.1));
        let echo = KeyEcho::over(move || Ok(conn.clone()));
        let send = |keysym| {
            echo.send(KeyNote {
                pressed: true,
                keysym,
                keycode: 38,
                mods: 0,
                time: 0,
                text: Zeroizing::new("a".into()),
                is_text: true,
            })
        };
        send(1);
        assert_eq!(heard.recv_timeout(CEILING), Ok(1));

        let typing = std::time::Instant::now();
        (2..1000).for_each(send);
        assert!(typing.elapsed() < crate::METHOD_TIMEOUT / 2, "no key waits");

        const LATE: u32 = 5000;
        let end = std::time::Instant::now() + CEILING;
        let next = loop {
            send(LATE);
            match heard.recv_timeout(Duration::from_millis(50)) {
                Ok(keysym) => break keysym,
                Err(e) => assert!(std::time::Instant::now() < end, "{e} for the next key"),
            }
        };
        assert_eq!(next, LATE as i32, "none of the keys typed meanwhile");
    }

    #[test]
    fn a_reader_turning_on_a_restarted_launcher_remakes_the_adapters_once() {
        let mut l = Launcher::new(Some(":1.5".into()));
        assert!(!l.heard(":1.5", Some(false)), "the same launcher off");
        assert!(!l.heard(":1.5", Some(true)), "the same launcher on again");
        assert!(!l.heard(":1.9", Some(false)), "a new launcher, still off");
        assert!(l.heard(":1.9", Some(true)), "a reader turns the new one on");
        assert!(!l.heard(":1.9", Some(true)), "made again only once");
        assert!(l.heard(":1.12", Some(true)), "a second restart");
    }

    #[test]
    fn the_first_launcher_heard_without_a_known_owner_remakes_nothing() {
        let mut l = Launcher::new(None);
        assert!(!l.heard(":1.5", Some(true)));
        assert!(!l.heard(":1.5", None));
        assert!(l.heard(":1.7", Some(true)), "a later launcher");
    }

    #[test]
    fn timed_retries_double_from_a_quarter_second_to_four_seconds() {
        let ms: Vec<u128> = (0..7)
            .map(|a| retry_after(a).unwrap().as_millis())
            .collect();
        assert_eq!(ms, [250, 500, 1000, 2000, 4000, 4000, 4000]);
    }

    #[test]
    fn timed_retries_stop_after_about_a_minute() {
        let total: Duration = (0..).map_while(retry_after).sum();
        assert_eq!(total, Duration::from_millis(67_750));
        assert_eq!(retry_after(20), None);
    }

    #[test]
    fn a_launcher_whose_registry_is_still_starting_is_read_again() {
        let (Some(session), Some(a11y)) = (bus_with_no_services(), bus_with_no_services()) else {
            return;
        };
        let _launcher = launcher(&session.1, &a11y.1, None);
        let wait = start_wait(&session.1);
        std::thread::sleep(SETTLE);
        assert!(wait.heard.try_recv().is_err(), "no registry to ping yet");
        let _registry = registry(&a11y);
        assert_eq!(wait.heard.recv_timeout(CEILING), Ok("ready"));
    }
}
