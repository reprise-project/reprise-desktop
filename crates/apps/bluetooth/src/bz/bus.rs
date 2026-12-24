//! `Pair` and `Connect` run on tasks of their own, as they can wait on the user: a `CancelPair`
//! behind them is not stuck in the queue.

use super::*;
use futures_util::future;
use futures_util::stream::StreamExt;
use std::collections::{HashMap, HashSet};
use std::pin::pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use zbus::Connection;
use zbus::{ObjectPath, OwnedVariant, Variant};

pub(super) const NAME: &str = "org.bluez";
const OBJECT_MANAGER: &str = "org.freedesktop.DBus.ObjectManager";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";

const QUIT_WAIT: Duration = Duration::from_secs(2);
const CALL_TIMEOUT: Duration = Duration::from_secs(300);
/// For a property set, which waits on neither the user nor a remote device.
pub(super) const SET_TIMEOUT: Duration = Duration::from_secs(25);
/// The least time between two reads of every object, so a burst of changes costs one.
const READ_GAP: Duration = Duration::from_millis(200);

/// The interfaces whose `PropertiesChanged` may change the snapshot.
const FOLDED: [&str; 3] = [ADAPTER_IFACE, DEVICE_IFACE, BATTERY_IFACE];

#[derive(Debug)]
pub struct BzHandle {
    cmds: async_channel::Sender<Cmd>,
    done: Receiver<()>,
}

impl BzHandle {
    pub fn send(&self, cmd: Cmd) {
        if let Err(e) = self.cmds.send_blocking(cmd) {
            log::warn!("the BlueZ thread is gone: {e}");
        }
    }

    pub fn quit(&self) {
        if self.cmds.send_blocking(Cmd::Quit).is_err() {
            return;
        }
        if let Err(e) = self.done.recv_timeout(QUIT_WAIT) {
            log::warn!("the BlueZ thread did not answer ({e}); exiting anyway");
        }
    }
}

#[cfg(test)]
impl BzHandle {
    pub fn detached() -> (BzHandle, async_channel::Receiver<Cmd>) {
        let (cmds, rx) = async_channel::unbounded();
        let (_, done) = channel();
        (BzHandle { cmds, done }, rx)
    }
}

pub(super) type Poster = repriseapp::Poster<BzMsg>;

pub fn watch(waker: repriseapp::Waker) -> (Receiver<BzMsg>, BzHandle) {
    let (done_tx, done_rx) = channel();
    let (cmd_tx, cmd_rx) = async_channel::unbounded::<Cmd>();
    let (poster, rx) = Poster::channel(waker);
    if let Err(e) = std::thread::Builder::new()
        .name("reprise-bluetooth-bz".into())
        .spawn(move || zbus::block_on(run(poster, cmd_rx, done_tx)))
    {
        log::warn!("could not start the BlueZ thread: {e}");
        cmd_tx.close();
    }
    (
        rx,
        BzHandle {
            cmds: cmd_tx,
            done: done_rx,
        },
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Wake {
    Objects,
    Changed(Change),
    /// A radio switch changed, so airplane mode is read again.
    Switch,
    Restarted,
    Quit,
}

impl Wake {
    fn alters(&self, last: &Snapshot) -> bool {
        match self {
            Wake::Changed(c) => c.alters(last),
            _ => true,
        }
    }
}

/// `REPRISE_BLUEZ_BUS=session` reads BlueZ off the session bus, for a test's stand-in service.
fn bus() -> zbus::connection::Builder<'static> {
    if std::env::var_os("REPRISE_BLUEZ_BUS").is_some_and(|v| v == "session") {
        zbus::connection::Builder::session()
    } else {
        zbus::connection::Builder::system()
    }
}

async fn run(poster: Poster, cmds: async_channel::Receiver<Cmd>, done: Sender<()>) {
    let conn = bus().method_timeout(CALL_TIMEOUT).build().await;
    let conn = match conn {
        Ok(c) => c,
        Err(e) => {
            log::info!("no system bus ({e}); no Bluetooth to show");
            poster.post(BzMsg::Snapshot {
                snapshot: Snapshot::default(),
                answered: 0,
            });
            while let Ok(cmd) = cmds.recv().await {
                if cmd == Cmd::Quit {
                    let _ = done.send(());
                    return;
                }
                log::warn!("no system bus; dropping {cmd:?}");
            }
            return;
        }
    };
    if let Err(e) = agent::serve(&conn, poster.clone()).await {
        log::warn!("cannot serve the pairing agent: {e}");
    }
    if owns_bluez(&conn).await {
        register_agent(&conn).await;
    }
    let obex = super::obex::start(super::obex::session(), conn.clone(), poster.clone());
    let (wake_tx, wake_rx) = async_channel::unbounded::<Wake>();
    let _pump = pump(&conn, wake_tx.clone()).await;
    follow_switches(wake_tx.clone());
    let answered = Arc::new(AtomicU64::new(0));
    let _commands = commands(&conn, cmds, wake_tx, poster.clone(), obex, answered.clone());
    follow(&conn, &wake_rx, &poster, &answered).await;
    let _ = done.send(());
}

/// Posts the snapshot, then again after a wake that changed it, at most once per [`READ_GAP`].
/// Airplane mode is read only at the start and after a radio switch. Each post is stamped with
/// `answered` as its read began.
async fn follow(
    conn: &Connection,
    wakes: &async_channel::Receiver<Wake>,
    poster: &Poster,
    answered: &AtomicU64,
) {
    let mut airplane = reprisebus::airplane::read(conn).await;
    let seen = answered.load(Ordering::SeqCst);
    let mut last = snapshot(conn, airplane).await;
    poster.post(BzMsg::Snapshot {
        snapshot: last.clone(),
        answered: seen,
    });
    let mut read_at = Instant::now();
    loop {
        let mut woke = Vec::new();
        while woke.is_empty() {
            let Ok(w) = wakes.recv().await else {
                return;
            };
            if w.alters(&last) {
                woke.push(w);
            }
        }
        if let Some(left) = READ_GAP.checked_sub(read_at.elapsed()) {
            match zruntime::SharedRuntime::current() {
                Ok(rt) => rt.sleep(left).await,
                Err(e) => log::debug!("no runtime to wait on: {e}"),
            }
        }
        woke.extend(std::iter::from_fn(|| wakes.try_recv().ok()));
        if woke.contains(&Wake::Quit) {
            return;
        }
        if woke.contains(&Wake::Restarted) && owns_bluez(conn).await {
            register_agent(conn).await;
        }
        if woke.contains(&Wake::Switch) {
            airplane = reprisebus::airplane::read(conn).await;
        }
        let seen = answered.load(Ordering::SeqCst);
        let next = snapshot(conn, airplane).await;
        read_at = Instant::now();
        if next != last {
            poster.post(BzMsg::Snapshot {
                snapshot: next.clone(),
                answered: seen,
            });
            last = next;
        }
    }
}

async fn snapshot(conn: &Connection, airplane: Option<reprisebus::airplane::Mode>) -> Snapshot {
    let mut s = read(conn).await;
    s.airplane = airplane;
    s
}

/// Read again on every rfkill change, which airplane mode and a radio switched elsewhere make.
fn follow_switches(wakes: async_channel::Sender<Wake>) {
    let spawned = std::thread::Builder::new()
        .name("reprise-bluetooth-rfkill".into())
        .spawn(move || {
            if let Err(e) = reprisebus::rfkill::follow(|| wakes.send_blocking(Wake::Switch).is_ok())
            {
                log::info!("radio switches are not followed: {e}");
            }
        });
    if let Err(e) = spawned {
        log::warn!("could not start the rfkill thread: {e}");
    }
}

/// AgentManager1's plain calls would auto-start bluetoothd after an admin stopped it.
async fn owns_bluez(conn: &Connection) -> bool {
    reprisebus::name_owner(conn, NAME).await.is_some()
}

async fn register_agent(conn: &Connection) {
    match agent::register(conn).await {
        Ok(()) => log::info!("registered as the Bluetooth pairing agent"),
        Err(e) => log::info!("BlueZ did not take the pairing agent ({e})"),
    }
}

async fn read(conn: &Connection) -> Snapshot {
    match reprisebus::bluez::objects(conn).await {
        Ok(objects) => fold(&objects),
        Err(e) => {
            log::debug!("no BlueZ objects ({e})");
            Snapshot {
                no_bluez: !present(conn, NAME).await,
                ..Snapshot::default()
            }
        }
    }
}

/// Whether `name` has an owner or a service file that starts one.
pub(super) async fn present(conn: &Connection, name: &str) -> bool {
    const DBUS: &str = "org.freedesktop.DBus";
    if reprisebus::name_owner(conn, name).await.is_some() {
        return true;
    }
    conn.call_method(
        Some(DBUS),
        "/org/freedesktop/DBus",
        Some(DBUS),
        "ListActivatableNames",
        &(),
    )
    .await
    .and_then(|m| m.body().deserialize::<Vec<String>>())
    .is_ok_and(|names| names.iter().any(|n| n == name))
}

fn quiet(cmd: &Cmd) -> bool {
    matches!(cmd, Cmd::StopDiscovery(_) | Cmd::CancelPair(_))
}

pub(crate) fn error_of(e: &zbus::Error) -> String {
    match reprisebus::error::name(e) {
        Some(name) => plain_error(&name, reprisebus::error::message(e).unwrap_or("")),
        None => e.to_string(),
    }
}

/// Dropping a pairing's sender cancels it. One that reported Paired stays in `reported` until its
/// device pairs again, so a Cancel sent before the wizard saw it still removes the device.
#[derive(Clone, Default)]
struct Pairings(Arc<Mutex<InFlight>>);

#[derive(Default)]
struct InFlight {
    serial: u64,
    by_device: HashMap<String, (u64, async_channel::Sender<()>)>,
    reported: HashSet<String>,
}

impl Pairings {
    fn lock(&self) -> std::sync::MutexGuard<'_, InFlight> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn start(&self, device: &str) -> (u64, async_channel::Receiver<()>) {
        let (tx, rx) = async_channel::bounded(1);
        let mut m = self.lock();
        m.serial += 1;
        let serial = m.serial;
        m.reported.remove(device);
        m.by_device.insert(device.to_string(), (serial, tx));
        (serial, rx)
    }

    /// True when it already reported Paired, so the device must be removed.
    fn cancel(&self, device: &str) -> bool {
        let mut m = self.lock();
        m.by_device.remove(device);
        m.reported.remove(device)
    }

    /// False when a Cancel came first. Under the lock, a Cancel lands before it or on `reported`.
    fn settle(&self, device: &str, serial: u64) -> bool {
        let mut m = self.lock();
        if !m.by_device.get(device).is_some_and(|(s, _)| *s == serial) {
            return false;
        }
        m.by_device.remove(device);
        m.reported.insert(device.to_string());
        true
    }

    fn end(&self, device: &str, serial: u64) {
        let mut m = self.lock();
        if m.by_device.get(device).is_some_and(|(s, _)| *s == serial) {
            m.by_device.remove(device);
        }
    }
}

fn commands(
    conn: &Connection,
    cmds: async_channel::Receiver<Cmd>,
    wakes: async_channel::Sender<Wake>,
    poster: Poster,
    obex: async_channel::Sender<Cmd>,
    answered: Arc<AtomicU64>,
) -> zruntime::Task<(), zruntime::Shared> {
    let bus = conn.clone();
    let pairings = Pairings::default();
    zruntime::spawn(async move {
        while let Ok(cmd) = cmds.recv().await {
            if let Cmd::CancelPair(device) = &cmd
                && pairings.cancel(device)
            {
                log::info!("pairing {device} was cancelled after it paired; removing it");
                remove_paired(&bus, device).await;
            }
            match cmd {
                Cmd::Quit => {
                    let _ = obex.send(Cmd::Quit).await;
                    obex.closed().await;
                    let _ = wakes.send(Wake::Quit).await;
                    return;
                }
                Cmd::Pair(device) => {
                    let (b, p, all) = (bus.clone(), poster.clone(), pairings.clone());
                    let (serial, cancelled) = all.start(&device);
                    zruntime::spawn(async move {
                        pair(&b, &device, &p, &cancelled, &all, serial).await;
                        all.end(&device, serial);
                    })
                    .detach();
                }
                cmd @ (Cmd::Receive { .. } | Cmd::FindObex | Cmd::StopReceiving(_)) => {
                    let _ = obex.send(cmd).await;
                }
                Cmd::Airplane(on) => {
                    if let Err(body) = reprisebus::airplane::set(&bus, on).await {
                        log::warn!("{cmd:?} failed: {body}");
                        poster.post(BzMsg::Failed { cmd, body });
                    }
                }
                Cmd::Connect(device) => {
                    let (b, p) = (bus.clone(), poster.clone());
                    zruntime::spawn(async move {
                        let error = call0(&b, &device, DEVICE_IFACE, "Connect")
                            .await
                            .err()
                            .map(|e| error_of(&e));
                        p.post(BzMsg::Connected { device, error });
                    })
                    .detach();
                }
                // Disconnect returns once the link is down, seconds on BR/EDR; the loop goes on.
                cmd @ Cmd::Disconnect(_) => {
                    let (b, p, a) = (bus.clone(), poster.clone(), answered.clone());
                    zruntime::spawn(async move { in_turn(&b, cmd, &p, &a).await }).detach();
                }
                Cmd::EndLink(device) => {
                    let b = bus.clone();
                    zruntime::spawn(async move {
                        if let Err(e) = call0(&b, &device, DEVICE_IFACE, "Disconnect").await {
                            log::info!("could not end the link to {device}: {e}");
                        }
                    })
                    .detach();
                }
                cmd => in_turn(&bus, cmd, &poster, &answered).await,
            }
        }
    })
}

/// [`command`], then its [`BzMsg::Failed`] and [`BzMsg::Ran`].
async fn in_turn(bus: &Connection, cmd: Cmd, poster: &Poster, answered: &AtomicU64) {
    if let Err(e) = command(bus, &cmd).await {
        log::warn!("{cmd:?} failed: {e}");
        if !quiet(&cmd) {
            poster.post(BzMsg::Failed {
                body: error_of(&e),
                cmd: cmd.clone(),
            });
        }
    }
    let answer = answered.fetch_add(1, Ordering::SeqCst) + 1;
    poster.post(BzMsg::Ran { cmd, answer });
}

/// Once `cancelled` closes, a device that paired anyway is removed again.
async fn pair(
    conn: &Connection,
    device: &str,
    poster: &Poster,
    cancelled: &async_channel::Receiver<()>,
    pairings: &Pairings,
    serial: u64,
) {
    if let Err(e) = call0(conn, device, DEVICE_IFACE, "Pair").await {
        poster.post(BzMsg::PairFailed {
            device: device.into(),
            reason: error_of(&e),
        });
        return;
    }
    let connected = async {
        if let Err(e) = set(conn, device, DEVICE_IFACE, "Trusted", Variant::from(true)).await {
            log::warn!("could not trust {device}: {e}");
        }
        call0(conn, device, DEVICE_IFACE, "Connect").await
    };
    let cancel = cancelled.recv();
    let connected = match cancelled.is_closed() {
        true => None,
        false => match future::select(pin!(connected), pin!(cancel)).await {
            future::Either::Left((r, _)) if !cancelled.is_closed() => Some(r),
            _ => None,
        },
    };
    let Some(connected) = connected.filter(|_| pairings.settle(device, serial)) else {
        log::info!("pairing {device} was cancelled after it paired; removing it");
        remove_paired(conn, device).await;
        return;
    };
    poster.post(BzMsg::Paired {
        device: device.into(),
        connect_error: connected.err().map(|e| error_of(&e)),
    });
}

async fn remove_paired(conn: &Connection, device: &str) {
    let adapter = device.rsplit_once('/').map_or("", |(a, _)| a);
    if let Err(e) = remove(conn, adapter, device).await {
        log::warn!("could not remove {device}: {e}");
    }
}

async fn remove(conn: &Connection, adapter: &str, device: &str) -> zbus::Result<()> {
    let dev = ObjectPath::try_from(device)?;
    conn.call_method(
        Some(NAME),
        adapter,
        Some(ADAPTER_IFACE),
        "RemoveDevice",
        &(dev,),
    )
    .await
    .map(|_| ())
}

async fn command(conn: &Connection, cmd: &Cmd) -> zbus::Result<()> {
    match cmd {
        Cmd::SetPowered { adapter, on } => {
            if *on
                && let Err(e) =
                    reprisebus::rfkill::set_blocked(reprisebus::rfkill::Kind::Bluetooth, false)
            {
                log::info!("could not unblock Bluetooth through rfkill: {e}");
            }
            // Every adapter follows, so `fold` never shows another adapter that is still on.
            let mut r = set(conn, adapter, ADAPTER_IFACE, "Powered", Variant::from(*on)).await;
            for other in adapters(conn).await.iter().filter(|a| *a != adapter) {
                match set(conn, other, ADAPTER_IFACE, "Powered", Variant::from(*on)).await {
                    Ok(()) => r = Ok(()),
                    Err(e) => log::info!("could not switch {other}: {e}"),
                }
            }
            r
        }
        Cmd::SetDiscoverable { adapter, on } => {
            set(
                conn,
                adapter,
                ADAPTER_IFACE,
                "Discoverable",
                Variant::from(*on),
            )
            .await
        }
        Cmd::StartDiscovery(a) => call0(conn, a, ADAPTER_IFACE, "StartDiscovery").await,
        Cmd::StopDiscovery(a) => call0(conn, a, ADAPTER_IFACE, "StopDiscovery").await,
        Cmd::CancelPair(d) => call0(conn, d, DEVICE_IFACE, "CancelPairing").await,
        Cmd::Disconnect(d) => call0(conn, d, DEVICE_IFACE, "Disconnect").await,
        Cmd::SetTrusted { device, on } => {
            set(conn, device, DEVICE_IFACE, "Trusted", Variant::from(*on)).await
        }
        Cmd::SetAlias { device, alias } => {
            set(
                conn,
                device,
                DEVICE_IFACE,
                "Alias",
                Variant::from(alias.as_str()),
            )
            .await
        }
        Cmd::Remove { adapter, device } => remove(conn, adapter, device).await,
        Cmd::Pair(_)
        | Cmd::Connect(_)
        | Cmd::EndLink(_)
        | Cmd::Receive { .. }
        | Cmd::FindObex
        | Cmd::StopReceiving(_)
        | Cmd::Airplane(_)
        | Cmd::Quit => Ok(()),
    }
}

async fn adapters(conn: &Connection) -> Vec<String> {
    let objects = reprisebus::bluez::objects(conn).await;
    match objects {
        Ok(o) => (o.into_iter())
            .filter(|(_, ifaces)| ifaces.contains_key(ADAPTER_IFACE))
            .map(|(p, _)| p.to_string())
            .collect(),
        Err(e) => {
            log::info!("cannot list the adapters ({e})");
            Vec::new()
        }
    }
}

async fn call0(conn: &Connection, path: &str, iface: &str, method: &str) -> zbus::Result<()> {
    conn.call_method(Some(NAME), path, Some(iface), method, &())
        .await
        .map(|_| ())
}

async fn set(
    conn: &Connection,
    path: &str,
    iface: &str,
    prop: &str,
    value: Variant<'_>,
) -> zbus::Result<()> {
    let body = (iface, prop, value);
    let call = conn.call_method(Some(NAME), path, Some(PROPERTIES), "Set", &body);
    let Ok(rt) = zruntime::SharedRuntime::current() else {
        return call.await.map(|_| ());
    };
    match rt.timeout(SET_TIMEOUT, call).await {
        Ok(r) => r.map(|_| ()),
        // The error zbus gives a call past the connection's timeout.
        Err(_) => Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "timed out").into()),
    }
}

async fn pump(
    conn: &Connection,
    wakes: async_channel::Sender<Wake>,
) -> zruntime::Task<(), zruntime::Shared> {
    let mut streams = subscribe(conn).await;
    zruntime::spawn(async move {
        while let Some(wake) = streams.next().await {
            if wakes.send(wake).await.is_err() {
                return;
            }
        }
        log::warn!("the BlueZ signal streams all ended");
    })
}

/// Only the [`FOLDED`] interfaces: a GATT notification or a media player's track wakes nothing.
async fn subscribe(conn: &Connection) -> futures_util::stream::BoxStream<'static, Wake> {
    let signal = || {
        zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .sender(NAME)
    };
    let objects = ["InterfacesAdded", "InterfacesRemoved"]
        .map(|member| signal().interface(OBJECT_MANAGER).member(member).build());
    let changes = FOLDED.map(|iface| {
        (signal().interface(PROPERTIES).member("PropertiesChanged"))
            .add_arg(iface)
            .build()
    });
    let mut rules = Vec::new();
    for rule in objects.into_iter().chain(changes) {
        match rule {
            Ok(r) => rules.push(r.into()),
            Err(e) => log::warn!("no match rule for BlueZ: {e}"),
        }
    }
    reprisebus::signals(conn, NAME, rules)
        .await
        .filter_map(|s| async move {
            match s {
                reprisebus::Signal::OwnerChanged => Some(Wake::Restarted),
                reprisebus::Signal::Message(m) => wake_of(&m),
            }
        })
        .boxed()
}

/// None for a `PropertiesChanged` that doesn't parse.
fn wake_of(m: &zbus::Message) -> Option<Wake> {
    let hdr = m.header();
    if hdr.member().map(|n| n.as_str()) != Some("PropertiesChanged") {
        return Some(Wake::Objects);
    }
    let path = hdr.path()?.to_string();
    let (iface, changed, invalidated): (String, HashMap<String, OwnedVariant>, Vec<String>) =
        m.body().deserialize().ok()?;
    Some(Wake::Changed(Change {
        path,
        iface,
        changed: changed.into_keys().collect(),
        invalidated,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bz::obex::tests::{bus, connect};
    use std::sync::atomic::{AtomicUsize, Ordering};

    const DEVICE: &str = "/org/bluez/hci0/dev_AA";

    /// BlueZ's object manager, counting its `GetManagedObjects` calls.
    struct FakeManager {
        connected: Arc<Mutex<bool>>,
        reads: Arc<AtomicUsize>,
    }

    #[zbus::interface(name = "org.freedesktop.DBus.ObjectManager")]
    impl FakeManager {
        fn get_managed_objects(&self) -> Objects {
            self.reads.fetch_add(1, Ordering::Relaxed);
            let connected = *self.connected.lock().unwrap();
            let props = |pairs: Vec<(&str, Variant)>| -> Props {
                (pairs.into_iter())
                    .map(|(k, v)| (k.to_string(), OwnedVariant::try_from(v).unwrap()))
                    .collect()
            };
            let adapter = props(vec![("Powered", Variant::from(true))]);
            let device = props(vec![
                ("Address", Variant::from("AA:BB:CC:DD:EE:01")),
                ("Connected", Variant::from(connected)),
                ("RSSI", Variant::from(-60_i16)),
            ]);
            let path = |p: &str| zbus::OwnedObjectPath::try_from(p).unwrap();
            Objects::from([
                (
                    path("/org/bluez/hci0"),
                    HashMap::from([(ADAPTER_IFACE.to_string(), adapter)]),
                ),
                (
                    path(DEVICE),
                    HashMap::from([(DEVICE_IFACE.to_string(), device)]),
                ),
            ])
        }
    }

    async fn changed(bluez: &Connection, path: &str, iface: &str, key: &str, value: Variant<'_>) {
        let body = (iface, HashMap::from([(key, value)]), Vec::<&str>::new());
        (bluez.emit_signal(None::<&str>, path, PROPERTIES, "PropertiesChanged", &body))
            .await
            .unwrap();
    }

    async fn pause(ms: u64) {
        let rt = zruntime::SharedRuntime::current().unwrap();
        rt.sleep(Duration::from_millis(ms)).await;
    }

    fn no_obex() -> async_channel::Sender<Cmd> {
        async_channel::bounded(1).0
    }

    #[test]
    fn an_obexd_that_never_answers_holds_up_no_snapshot_and_no_command() {
        let Some(bus) = reprisebus::testbus::bus_with_no_services() else {
            return;
        };
        let (poster, posted) = Poster::channel(repriseapp::Waker::noop());
        zbus::block_on(async {
            let conn = connect(&bus.1).await;
            let answered = Arc::new(AtomicU64::new(0));
            let (wakes_tx, wakes) = async_channel::unbounded();
            let (cmds_tx, cmds) = async_channel::unbounded();
            let hung = std::future::pending();
            let obex = super::super::obex::start(hung, conn.clone(), poster.clone());
            let (p, a) = (poster.clone(), answered.clone());
            let _commands = commands(&conn, cmds, wakes_tx, p, obex, a);
            let receive = Cmd::Receive {
                on: true,
                asked: true,
            };
            cmds_tx.send(receive).await.unwrap();
            let gone = Cmd::Disconnect("/gone".into());
            cmds_tx.send(gone).await.unwrap();
            let drive = until("the disconnect is answered", || {
                answered.load(Ordering::SeqCst) == 1
            });
            let followed = follow(&conn, &wakes, &poster, &answered);
            future::select(pin!(followed), pin!(drive)).await;
        });
        let first = posted.recv_timeout(reprisebus::testbus::CEILING);
        assert!(matches!(
            first,
            Ok(BzMsg::Snapshot { .. } | BzMsg::Failed { .. })
        ));
    }

    #[test]
    fn a_bus_without_bluez_reads_as_not_installed_and_a_silent_bluez_as_no_adapter() {
        let Some(bus) = reprisebus::testbus::bus_with_no_services() else {
            return;
        };
        zbus::block_on(async {
            let conn = connect(&bus.1).await;
            let missing = read(&conn).await;
            assert!(missing.no_bluez);
            assert_eq!(missing.adapter, None);
            let bluez = connect(&bus.1).await;
            bluez.request_name(NAME).await.unwrap();
            let silent = read(&conn).await;
            assert!(!silent.no_bluez, "bluetoothd runs but lists nothing");
            assert_eq!(silent.adapter, None);
        });
    }

    #[test]
    fn changes_the_snapshot_does_not_show_cost_no_read_and_a_burst_costs_one() {
        let Some(bus) = bus() else {
            return;
        };
        let connected = Arc::new(Mutex::new(false));
        let reads = Arc::new(AtomicUsize::new(0));
        let (poster, posted) = Poster::channel(repriseapp::Waker::noop());
        let (reads_quiet, reads_end) = zbus::block_on(async {
            let bluez = connect(&bus.1).await;
            let manager = FakeManager {
                connected: connected.clone(),
                reads: reads.clone(),
            };
            reprisebus::testbus::serve(&bluez, "/", manager).await;
            bluez.request_name(NAME).await.unwrap();
            let conn = connect(&bus.1).await;
            let (tx, rx) = async_channel::unbounded();
            let _pump = pump(&conn, tx.clone()).await;
            let drive = async {
                until("the first read", || reads.load(Ordering::Relaxed) == 1).await;
                for i in 0..50_i16 {
                    changed(&bluez, DEVICE, DEVICE_IFACE, "RSSI", Variant::from(-40 - i)).await;
                    changed(
                        &bluez,
                        DEVICE,
                        DEVICE_IFACE,
                        "ManufacturerData",
                        Variant::from(i),
                    )
                    .await;
                    let gatt = format!("{DEVICE}/service0001/char0002");
                    let value = Variant::from(vec![i as u8]);
                    changed(
                        &bluez,
                        &gatt,
                        "org.bluez.GattCharacteristic1",
                        "Value",
                        value,
                    )
                    .await;
                }
                pause(300).await;
                let quiet = reads.load(Ordering::Relaxed);
                *connected.lock().unwrap() = true;
                for _ in 0..5 {
                    changed(
                        &bluez,
                        DEVICE,
                        DEVICE_IFACE,
                        "Connected",
                        Variant::from(true),
                    )
                    .await;
                }
                pause(500).await;
                until("the read after the device connects", || {
                    reads.load(Ordering::Relaxed) >= 2
                })
                .await;
                tx.send(Wake::Quit).await.unwrap();
                quiet
            };
            let answered = AtomicU64::new(0);
            let following = follow(&conn, &rx, &poster, &answered);
            let ((), quiet) = futures_util::future::join(following, drive).await;
            (quiet, reads.load(Ordering::Relaxed))
        });
        assert_eq!(
            reads_quiet, 1,
            "only the first read before the device connects"
        );
        assert!(
            reads_end <= 3,
            "the burst of five reads at most twice, {READ_GAP:?} apart: {reads_end}"
        );
        let shown: Vec<bool> = std::iter::from_fn(|| posted.try_recv().ok())
            .map(|m| match m {
                BzMsg::Snapshot { snapshot, .. } => snapshot.devices[0].connected,
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(shown, [false, true], "one snapshot per change");
    }

    /// BlueZ's object manager, holding each `GetManagedObjects` reply until `gate` lets one go.
    /// The reply names its device after the read's number and has it trusted as when it came.
    struct HeldManager {
        trusted: Arc<Mutex<bool>>,
        gate: async_channel::Receiver<()>,
        reads: Arc<AtomicUsize>,
    }

    #[zbus::interface(name = "org.freedesktop.DBus.ObjectManager")]
    impl HeldManager {
        async fn get_managed_objects(&self) -> Objects {
            let n = self.reads.fetch_add(1, Ordering::SeqCst) + 1;
            let trusted = *self.trusted.lock().unwrap();
            let _ = self.gate.recv().await;
            let device = [
                ("Alias", Variant::from(format!("Cans {n}"))),
                ("Trusted", Variant::from(trusted)),
            ];
            let device = (device.into_iter())
                .map(|(k, v)| (k.to_string(), OwnedVariant::try_from(v).unwrap()))
                .collect();
            let path = |p: &str| zbus::OwnedObjectPath::try_from(p).unwrap();
            Objects::from([
                (
                    path("/org/bluez/hci0"),
                    HashMap::from([(ADAPTER_IFACE.to_string(), Props::new())]),
                ),
                (
                    path(DEVICE),
                    HashMap::from([(DEVICE_IFACE.to_string(), device)]),
                ),
            ])
        }
    }

    struct TrustedDevice(Arc<Mutex<bool>>);

    #[zbus::interface(name = "org.bluez.Device1")]
    impl TrustedDevice {
        #[zbus(property)]
        fn trusted(&self) -> bool {
            *self.0.lock().unwrap()
        }
        #[zbus(property)]
        fn set_trusted(&mut self, on: bool) {
            *self.0.lock().unwrap() = on;
        }
    }

    async fn until(what: &str, done: impl Fn() -> bool) {
        let rt = zruntime::SharedRuntime::current().unwrap();
        let polled = rt.timeout(reprisebus::testbus::CEILING, async {
            while !done() {
                pause(10).await;
            }
        });
        polled.await.expect(what);
    }

    #[test]
    fn a_read_begun_before_a_command_was_answered_is_stamped_before_it_however_late_it_lands() {
        let Some(bus) = bus() else {
            return;
        };
        let (poster, posted) = Poster::channel(repriseapp::Waker::noop());
        zbus::block_on(async {
            let bluez = connect(&bus.1).await;
            let trusted = Arc::new(Mutex::new(false));
            let reads = Arc::new(AtomicUsize::new(0));
            let (gate_tx, gate) = async_channel::unbounded();
            let manager = HeldManager {
                trusted: trusted.clone(),
                gate,
                reads: reads.clone(),
            };
            reprisebus::testbus::serve(&bluez, "/", manager).await;
            reprisebus::testbus::serve(&bluez, DEVICE, TrustedDevice(trusted)).await;
            bluez.request_name(NAME).await.unwrap();
            let conn = connect(&bus.1).await;
            let answered = Arc::new(AtomicU64::new(0));
            let (wakes_tx, wakes) = async_channel::unbounded();
            let (cmds_tx, cmds) = async_channel::unbounded();
            let _commands = commands(
                &conn,
                cmds,
                wakes_tx.clone(),
                poster.clone(),
                no_obex(),
                answered.clone(),
            );
            let drive = async {
                gate_tx.send(()).await.unwrap();
                wakes_tx.send(Wake::Objects).await.unwrap();
                until("the second read is held", || {
                    reads.load(Ordering::SeqCst) == 2
                })
                .await;
                let trust = Cmd::SetTrusted {
                    device: DEVICE.into(),
                    on: true,
                };
                cmds_tx.send(trust).await.unwrap();
                until("the set is answered", || {
                    answered.load(Ordering::SeqCst) == 1
                })
                .await;
                gate_tx.send(()).await.unwrap();
                gate_tx.send(()).await.unwrap();
                wakes_tx.send(Wake::Objects).await.unwrap();
                until("the third read", || reads.load(Ordering::SeqCst) == 3).await;
                pause(100).await;
                cmds_tx.send(Cmd::Quit).await.unwrap();
            };
            futures_util::future::join(follow(&conn, &wakes, &poster, &answered), drive).await;
        });
        let seen: Vec<String> = std::iter::from_fn(|| posted.try_recv().ok())
            .map(|m| match m {
                BzMsg::Snapshot { snapshot, answered } => {
                    let d = &snapshot.devices[0];
                    format!("{} trusted {} after {answered}", d.alias, d.trusted)
                }
                BzMsg::Ran { answer, .. } => format!("Ran {answer}"),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(
            seen,
            [
                "Cans 1 trusted false after 0",
                "Ran 1",
                "Cans 2 trusted false after 0",
                "Cans 3 trusted true after 1"
            ]
        );
    }

    /// A device whose `Connect` never answers when `hang`, reporting it on `calls`.
    struct FakeDevice {
        path: &'static str,
        hang: bool,
        trusted: bool,
        calls: std::sync::mpsc::Sender<String>,
    }

    #[zbus::interface(name = "org.bluez.Device1")]
    impl FakeDevice {
        fn pair(&self) {}
        fn cancel_pairing(&self) -> zbus::fdo::Result<()> {
            Err(zbus::fdo::Error::Failed("no pairing in progress".into()))
        }
        async fn connect(&self) {
            let _ = self.calls.send(format!("Connect {}", self.path));
            if self.hang {
                std::future::pending::<()>().await;
            }
        }
        #[zbus(property)]
        fn trusted(&self) -> bool {
            self.trusted
        }
        #[zbus(property)]
        fn set_trusted(&mut self, on: bool) {
            self.trusted = on;
        }
    }

    struct FakeAdapter {
        calls: std::sync::mpsc::Sender<String>,
        powered: bool,
    }

    #[zbus::interface(name = "org.bluez.Adapter1")]
    impl FakeAdapter {
        fn remove_device(&self, device: zbus::OwnedObjectPath) {
            let _ = self.calls.send(format!("RemoveDevice {}", device.as_str()));
        }
        #[zbus(property)]
        fn powered(&self) -> bool {
            self.powered
        }
        #[zbus(property)]
        fn set_powered(&mut self, on: bool) {
            self.powered = on;
        }
    }

    #[test]
    fn a_wizard_cancelled_after_pairing_removes_the_device() {
        let Some(bus) = bus() else {
            return;
        };
        let (calls_tx, calls) = std::sync::mpsc::channel();
        let (poster, posted) = Poster::channel(repriseapp::Waker::noop());
        const OTHER: &str = "/org/bluez/hci0/dev_BB";
        let paired_of = |m: BzMsg| match m {
            BzMsg::Paired { device, .. } => Some(device),
            _ => None,
        };
        let (mut seen, mut paired) = zbus::block_on(async {
            let bluez = connect(&bus.1).await;
            let server = bluez.object_server();
            let adapter = FakeAdapter {
                calls: calls_tx.clone(),
                powered: true,
            };
            reprisebus::testbus::serve(&bluez, "/org/bluez/hci0", adapter).await;
            for (path, hang) in [(DEVICE, true), (OTHER, false)] {
                let calls = calls_tx.clone();
                let device = FakeDevice {
                    path,
                    hang,
                    trusted: false,
                    calls,
                };
                reprisebus::testbus::serve(&bluez, path, device).await;
            }
            bluez.request_name(NAME).await.unwrap();
            let conn = connect(&bus.1).await;
            let (cmds_tx, cmds) = async_channel::unbounded();
            let (wakes, _wakes_rx) = async_channel::unbounded();
            let _commands = commands(&conn, cmds, wakes, poster, no_obex(), Arc::default());
            cmds_tx.send(Cmd::Pair(DEVICE.into())).await.unwrap();
            let rt = zruntime::SharedRuntime::current().unwrap();
            let connecting = rt.timeout(reprisebus::testbus::CEILING, async {
                while calls.try_recv() != Ok(format!("Connect {DEVICE}")) {
                    pause(20).await;
                }
            });
            connecting.await.expect("Connect called");
            cmds_tx.send(Cmd::CancelPair(DEVICE.into())).await.unwrap();
            cmds_tx.send(Cmd::Pair(OTHER.into())).await.unwrap();
            let (mut seen, mut paired) = (Vec::new(), Vec::new());
            let settled = rt.timeout(reprisebus::testbus::CEILING, async {
                while seen.len() < 2 || paired.is_empty() {
                    seen.extend(calls.try_iter());
                    paired.extend(
                        std::iter::from_fn(|| posted.try_recv().ok()).filter_map(paired_of),
                    );
                    pause(20).await;
                }
            });
            settled.await.expect("the removal and the other pairing");
            let other = server.interface::<_, FakeDevice>(OTHER).await.unwrap();
            assert!(other.get().await.trusted, "the paired device is trusted");
            (seen, paired)
        });
        seen.extend(calls.try_iter());
        seen.sort();
        assert_eq!(
            seen,
            [format!("Connect {OTHER}"), format!("RemoveDevice {DEVICE}")],
            "the cancelled device goes and the other stays"
        );
        paired.extend(std::iter::from_fn(|| posted.try_recv().ok()).filter_map(paired_of));
        assert_eq!(
            paired,
            [OTHER],
            "only the pairing left alone reports Paired"
        );
    }

    #[test]
    fn a_cancel_after_paired_was_reported_removes_the_device() {
        let Some(bus) = bus() else {
            return;
        };
        let (calls_tx, calls) = std::sync::mpsc::channel();
        let (poster, posted) = Poster::channel(repriseapp::Waker::noop());
        let mut seen = zbus::block_on(async {
            let bluez = connect(&bus.1).await;
            let adapter = FakeAdapter {
                calls: calls_tx.clone(),
                powered: true,
            };
            reprisebus::testbus::serve(&bluez, "/org/bluez/hci0", adapter).await;
            let device = FakeDevice {
                path: DEVICE,
                hang: false,
                trusted: false,
                calls: calls_tx,
            };
            reprisebus::testbus::serve(&bluez, DEVICE, device).await;
            bluez.request_name(NAME).await.unwrap();
            let conn = connect(&bus.1).await;
            let (cmds_tx, cmds) = async_channel::unbounded();
            let (wakes, _wakes_rx) = async_channel::unbounded();
            let _commands = commands(&conn, cmds, wakes, poster, no_obex(), Arc::default());
            cmds_tx.send(Cmd::Pair(DEVICE.into())).await.unwrap();
            let rt = zruntime::SharedRuntime::current().unwrap();
            let reported = rt.timeout(reprisebus::testbus::CEILING, async {
                while !matches!(posted.try_recv(), Ok(BzMsg::Paired { .. })) {
                    pause(20).await;
                }
            });
            reported.await.expect("Paired reported");
            cmds_tx.send(Cmd::CancelPair(DEVICE.into())).await.unwrap();
            let mut seen = Vec::new();
            let removed = rt.timeout(reprisebus::testbus::CEILING, async {
                while seen.len() < 2 {
                    seen.extend(calls.try_iter());
                    pause(20).await;
                }
            });
            removed.await.expect("the device is removed");
            seen
        });
        seen.extend(calls.try_iter());
        assert_eq!(
            seen,
            [
                format!("Connect {DEVICE}"),
                format!("RemoveDevice {DEVICE}")
            ]
        );
    }

    #[test]
    fn the_radio_switch_turns_every_adapter_off_and_on() {
        let Some(bus) = bus() else {
            return;
        };
        const ADAPTERS: [&str; 2] = ["/org/bluez/hci0", "/org/bluez/hci1"];
        zbus::block_on(async {
            let bluez = connect(&bus.1).await;
            let server = bluez.object_server();
            reprisebus::testbus::serve(&bluez, "/", zbus::fdo::ObjectManager).await;
            for path in ADAPTERS {
                let (calls, _) = std::sync::mpsc::channel();
                let adapter = FakeAdapter {
                    calls,
                    powered: true,
                };
                reprisebus::testbus::serve(&bluez, path, adapter).await;
            }
            bluez.request_name(NAME).await.unwrap();
            let conn = connect(&bus.1).await;
            for on in [false, true] {
                let adapter = ADAPTERS[1].to_string();
                command(&conn, &Cmd::SetPowered { adapter, on })
                    .await
                    .unwrap();
                for path in ADAPTERS {
                    let iface = server.interface::<_, FakeAdapter>(path).await.unwrap();
                    assert_eq!(iface.get().await.powered, on, "{path}");
                }
            }
        });
    }

    #[test]
    fn a_method_error_reads_through_plain_error() {
        let e = reprisebus::error::reply("org.bluez.Error.NotReady", "Resource Not Ready");
        assert_eq!(
            error_of(&e),
            "Bluetooth is not ready. Make sure it is turned on."
        );
        let denied = reprisebus::error::reply(
            "org.freedesktop.DBus.Error.AccessDenied",
            "Rejected send message",
        );
        assert_eq!(error_of(&denied), "Rejected send message");
    }

    #[test]
    fn quiet_commands_do_not_raise_a_box() {
        assert!(quiet(&Cmd::StopDiscovery("/a".into())));
        assert!(quiet(&Cmd::CancelPair("/d".into())));
        assert!(!quiet(&Cmd::Disconnect("/d".into())));
    }
}
