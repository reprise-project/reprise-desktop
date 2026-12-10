//! BlueZ's devices on the system bus: the paired ones Settings lists, and whether the one named
//! in `[lock] away_device` is connected, which the compositor follows.

use std::collections::HashMap;

use futures_util::stream::StreamExt;
use zbus::{Connection, Message, OwnedMatchRule, OwnedObjectPath};

use crate::{Props, Signal, prop};

pub const NAME: &str = "org.bluez";
const ROOT: &str = "/";
const BLUEZ_PATH: &str = "/org/bluez";
const DEVICE: &str = "org.bluez.Device1";
const OBJECT_MANAGER: &str = "org.freedesktop.DBus.ObjectManager";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Device {
    pub path: String,
    pub address: String,
    /// `Alias`, which BlueZ fills from the device's own name until the user renames it.
    pub name: String,
    pub paired: bool,
    pub connected: bool,
}

impl Device {
    /// Whether `setting` (an `[lock] away_device` value) names this device.
    pub fn is(&self, setting: &str) -> bool {
        !setting.is_empty() && (self.path == setting || self.address.eq_ignore_ascii_case(setting))
    }
}

/// `GetManagedObjects`' answer: each object's interfaces and their properties.
pub type Objects = HashMap<OwnedObjectPath, HashMap<String, Props>>;

fn device(path: &str, interfaces: &HashMap<String, Props>) -> Option<Device> {
    let props = interfaces.get(DEVICE)?;
    let text = |k: &str| prop::<String>(props, k).unwrap_or_default();
    let flag = |k: &str| prop(props, k).unwrap_or(false);
    Some(Device {
        path: path.to_string(),
        address: text("Address"),
        name: text("Alias"),
        paired: flag("Paired"),
        connected: flag("Connected"),
    })
}

/// Every object BlueZ's object manager lists; an error while bluetoothd is not running. The
/// call never starts bluetoothd, so a service an admin stopped stays stopped.
pub async fn objects(conn: &Connection) -> zbus::Result<Objects> {
    let manager = zbus::proxy::Builder::<zbus::Proxy>::new(conn)
        .destination(NAME)
        .path(ROOT)
        .interface(OBJECT_MANAGER)
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .await?;
    let call = manager.call_with_flags::<_, _, Objects>(
        "GetManagedObjects",
        zbus::proxy::MethodFlags::NO_AUTO_START,
        &(),
    );
    // call_with_flags skips the connection's method timeout.
    let reply = crate::within(crate::METHOD_TIMEOUT, call).await?;
    Ok(reply.unwrap_or_default())
}

/// Every device BlueZ knows, from its object manager.
pub async fn devices(conn: &Connection) -> zbus::Result<Vec<Device>> {
    Ok(objects(conn)
        .await?
        .iter()
        .filter_map(|(path, ifaces)| device(path.as_str(), ifaces))
        .collect())
}

/// The paired devices by name, on a system bus connection of its own; empty without BlueZ.
pub fn paired() -> Vec<Device> {
    let found = zbus::block_on(async {
        let conn = zbus::connection::Builder::system()
            .method_timeout(crate::METHOD_TIMEOUT)
            .build()
            .await?;
        devices(&conn).await
    });
    let mut found: Vec<Device> = match found {
        Ok(d) => d.into_iter().filter(|d| d.paired).collect(),
        Err(e) => {
            log::info!("bluez: no devices ({e})");
            Vec::new()
        }
    };
    found.sort_by(|a, b| (&a.name, &a.address).cmp(&(&b.name, &b.address)));
    found
}

fn rules() -> Vec<OwnedMatchRule> {
    let signal = || {
        zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .sender(NAME)
    };
    let props = signal()
        .interface(PROPERTIES)
        .member("PropertiesChanged")
        .path_namespace(BLUEZ_PATH)
        .build();
    let added = signal()
        .interface(OBJECT_MANAGER)
        .member("InterfacesAdded")
        .path(ROOT)
        .build();
    let removed = signal()
        .interface(OBJECT_MANAGER)
        .member("InterfacesRemoved")
        .path(ROOT)
        .build();
    [props, added, removed]
        .into_iter()
        .filter_map(|r| r.ok().map(Into::into))
        .collect()
}

/// `Connected` from a device's `PropertiesChanged`, when it changed.
fn connected_change(m: &Message) -> Option<bool> {
    let (iface, changed, _): (String, Props, Vec<String>) = m.body().deserialize().ok()?;
    (iface == DEVICE)
        .then(|| prop(&changed, "Connected"))
        .flatten()
}

/// Whether `sig` can make a device listing out of date: anything but a `PropertiesChanged`
/// that leaves `Connected` alone, as the RSSI updates of a discovery.
fn stales_listing(sig: &Signal) -> bool {
    match sig {
        Signal::Message(m)
            if m.header().member().map(|n| n.as_str()) == Some("PropertiesChanged") =>
        {
            connected_change(m).is_some()
        }
        _ => true,
    }
}

/// The device's path and whether it is connected; a device BlueZ does not have, or BlueZ itself
/// gone, is not. None when BlueZ does not answer in time, which tells nothing.
async fn look_up(conn: &Connection, target: &str) -> Option<(Option<String>, bool)> {
    match devices(conn).await {
        Ok(all) => Some(match all.into_iter().find(|d| d.is(target)) {
            Some(d) => (Some(d.path), d.connected),
            None => (None, false),
        }),
        Err(zbus::Error::InputOutput(e)) if e.kind() == std::io::ErrorKind::TimedOut => {
            log::debug!("bluez: no device list in time; {target} keeps its last state");
            None
        }
        Err(e) => {
            log::info!("bluez: cannot list devices ({e}); {target} counts as gone");
            Some((None, false))
        }
    }
}

/// Calls `seen` with whether `target` (an address or object path) is connected: once BlueZ
/// first answers, then on every change it broadcasts, the device or BlueZ going away being
/// `false`. A listing that times out keeps the last report and is asked again. Returns only when
/// the connection closes; drop the future to stop.
pub async fn follow(conn: &Connection, target: &str, mut seen: impl FnMut(bool)) {
    // Subscribed before the first read, so a change in between is not lost.
    let mut signals = crate::signals(conn, NAME, rules()).await;
    let mut path = None;
    let mut read = true;
    loop {
        if read {
            let Some((found, again)) =
                crate::while_reading(&mut signals, look_up(conn, target), stales_listing).await
            else {
                return;
            };
            read = again || found.is_none();
            if let Some((p, connected)) = found {
                path = p;
                seen(connected);
            }
            continue;
        }
        let Some(sig) = signals.next().await else {
            return;
        };
        let Signal::Message(m) = sig else {
            read = true;
            continue;
        };
        if m.header().member().map(|n| n.as_str()) != Some("PropertiesChanged") {
            read = true;
            continue;
        }
        let here = m.header().path().map(|p| p.as_str()) == path.as_deref();
        if let Some(c) = connected_change(&m).filter(|_| here) {
            seen(c);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, mpsc};
    use std::time::Duration;
    use zbus::OwnedVariant;

    use crate::testbus::bus;

    use crate::testbus::connect;

    const PHONE: &str = "/org/bluez/hci0/dev_AA_BB_CC_DD_EE_01";
    const HEADSET: &str = "/org/bluez/hci0/dev_AA_BB_CC_DD_EE_02";

    struct FakeDevice {
        address: &'static str,
        alias: &'static str,
        paired: bool,
        connected: bool,
    }

    #[zbus::interface(name = "org.bluez.Device1")]
    impl FakeDevice {
        #[zbus(property)]
        fn address(&self) -> String {
            self.address.into()
        }
        #[zbus(property)]
        fn alias(&self) -> String {
            self.alias.into()
        }
        #[zbus(property)]
        fn paired(&self) -> bool {
            self.paired
        }
        #[zbus(property)]
        fn connected(&self) -> bool {
            self.connected
        }
    }

    async fn fake_bluez(address: &str) -> Connection {
        let c = connect(address).await;
        crate::testbus::serve(&c, ROOT, zbus::fdo::ObjectManager).await;
        let phone = FakeDevice {
            address: "AA:BB:CC:DD:EE:01",
            alias: "Phone",
            paired: true,
            connected: true,
        };
        let headset = FakeDevice {
            address: "AA:BB:CC:DD:EE:02",
            alias: "Headset",
            paired: false,
            connected: false,
        };
        crate::testbus::serve(&c, PHONE, phone).await;
        crate::testbus::serve(&c, HEADSET, headset).await;
        c.request_name(NAME).await.unwrap();
        c
    }

    async fn set_connected(c: &Connection, on: bool) {
        let iface = c
            .object_server()
            .interface::<_, FakeDevice>(PHONE)
            .await
            .unwrap();
        iface.get_mut().await.connected = on;
        iface
            .get()
            .await
            .connected_changed(iface.signal_emitter())
            .await
            .unwrap();
    }

    #[test]
    fn the_devices_carry_their_address_name_and_states() {
        let Some(bus) = bus() else {
            return;
        };
        let mut got = zbus::block_on(async {
            let _bluez = fake_bluez(&bus.1).await;
            devices(&connect(&bus.1).await).await.unwrap()
        });
        got.sort_by(|a, b| a.path.cmp(&b.path));
        assert_eq!(
            got,
            [
                Device {
                    path: PHONE.into(),
                    address: "AA:BB:CC:DD:EE:01".into(),
                    name: "Phone".into(),
                    paired: true,
                    connected: true,
                },
                Device {
                    path: HEADSET.into(),
                    address: "AA:BB:CC:DD:EE:02".into(),
                    name: "Headset".into(),
                    paired: false,
                    connected: false,
                },
            ]
        );
        assert!(got[0].is("aa:bb:cc:dd:ee:01") && got[0].is(PHONE));
        assert!(!got[0].is("") && !got[1].is("AA:BB:CC:DD:EE:01"));
    }

    #[test]
    fn listing_the_devices_never_starts_bluetoothd() {
        let services = tempfile::tempdir().unwrap();
        let started = services.path().join("started");
        let service = format!(
            "[D-BUS Service]\nName={NAME}\nExec=/bin/sh -c 'touch {}'\n",
            started.display()
        );
        std::fs::write(services.path().join("org.bluez.service"), service).unwrap();
        let Some(bus) = crate::testbus::bus_with_services_in(services.path()) else {
            return;
        };
        let listed = zbus::block_on(async { objects(&connect(&bus.1).await).await });
        assert!(listed.is_err(), "no BlueZ, no objects: {listed:?}");
        assert!(!started.exists(), "bluetoothd is not started");
    }

    #[test]
    fn follow_reports_the_device_dropping_returning_and_vanishing() {
        let Some(bus) = bus() else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        let (bluez_tx, bluez_rx) = mpsc::channel();
        let address = bus.1.clone();
        std::thread::spawn(move || {
            zbus::block_on(async {
                let bluez = fake_bluez(&address).await;
                bluez_tx.send(bluez).unwrap();
                let conn = connect(&address).await;
                follow(&conn, "aa:bb:cc:dd:ee:01", |c| tx.send(c).unwrap()).await;
            })
        });
        let bluez = bluez_rx.recv().unwrap();
        let next = || rx.recv_timeout(Duration::from_secs(5)).expect("a report");
        assert!(next(), "connected at the start");
        zbus::block_on(set_connected(&bluez, false));
        assert!(!next(), "dropped");
        zbus::block_on(set_connected(&bluez, true));
        assert!(next(), "back");
        zbus::block_on(async {
            bluez
                .object_server()
                .remove::<FakeDevice, _>(PHONE)
                .await
                .unwrap()
        });
        assert!(!next(), "unpaired, the device is gone");
        drop(bluez);
        while let Ok(c) = rx.recv_timeout(Duration::from_secs(2)) {
            assert!(!c, "BlueZ leaving the bus is gone too");
        }
    }

    /// An object manager listing the phone, whose next listing sends `burst` `InterfacesAdded`
    /// ahead of its reply.
    struct BurstyManager {
        connected: Arc<AtomicBool>,
        burst: Arc<AtomicUsize>,
    }

    #[zbus::interface(name = "org.freedesktop.DBus.ObjectManager")]
    impl BurstyManager {
        async fn get_managed_objects(&self, #[zbus(connection)] conn: &Connection) -> Objects {
            for _ in 0..self.burst.swap(0, Ordering::SeqCst) {
                interface_added(conn).await;
            }
            let props: Props = [
                (
                    "Address",
                    OwnedVariant::from(zbus::Str::from("AA:BB:CC:DD:EE:01")),
                ),
                ("Alias", OwnedVariant::from(zbus::Str::from("Phone"))),
                ("Paired", OwnedVariant::from(true)),
                (
                    "Connected",
                    OwnedVariant::from(self.connected.load(Ordering::SeqCst)),
                ),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect();
            let phone = HashMap::from([(DEVICE.to_string(), props)]);
            HashMap::from([(OwnedObjectPath::try_from(PHONE).unwrap(), phone)])
        }
    }

    async fn interface_added(conn: &Connection) {
        let path = OwnedObjectPath::try_from(HEADSET).unwrap();
        let ifaces: HashMap<String, Props> = HashMap::new();
        conn.emit_signal(
            None::<&str>,
            ROOT,
            OBJECT_MANAGER,
            "InterfacesAdded",
            &(path, ifaces),
        )
        .await
        .unwrap();
    }

    #[test]
    fn follow_reads_on_through_a_burst_of_signals_during_a_look_up() {
        let Some(bus) = bus() else {
            return;
        };
        let connected = Arc::new(AtomicBool::new(true));
        let burst = Arc::new(AtomicUsize::new(0));
        let manager = BurstyManager {
            connected: connected.clone(),
            burst: burst.clone(),
        };
        let bluez = zbus::block_on(async {
            let c = connect(&bus.1).await;
            crate::testbus::serve(&c, ROOT, manager).await;
            c.request_name(NAME).await.unwrap();
            c
        });
        let (tx, rx) = mpsc::channel();
        let address = bus.1.clone();
        std::thread::spawn(move || {
            zbus::block_on(async {
                let conn = connect(&address).await;
                follow(&conn, "aa:bb:cc:dd:ee:01", |c| tx.send(c).unwrap()).await;
            })
        });
        let first = rx.recv_timeout(Duration::from_secs(5)).expect("a report");
        assert!(first, "connected at the start");

        burst.store(200, Ordering::SeqCst);
        zbus::block_on(interface_added(&bluez));
        crate::testbus::until("the bursting listing", || burst.load(Ordering::SeqCst) == 0);
        connected.store(false, Ordering::SeqCst);
        let changed = HashMap::from([("Connected", zbus::Variant::from(false))]);
        zbus::block_on(bluez.emit_signal(
            None::<&str>,
            PHONE,
            PROPERTIES,
            "PropertiesChanged",
            &(DEVICE, changed, Vec::<&str>::new()),
        ))
        .unwrap();
        loop {
            let c = rx
                .recv_timeout(Duration::from_secs(2))
                .expect("the drop, behind 200 signals, within 2 s");
            if !c {
                break;
            }
        }
    }

    #[test]
    fn a_listing_goes_stale_on_a_connected_change_but_not_on_an_rssi_update() {
        let changed = |name: &str, value: zbus::Variant| {
            let props = HashMap::from([(name, value)]);
            Signal::Message(
                Message::signal(HEADSET, PROPERTIES, "PropertiesChanged")
                    .build(&(DEVICE, props, Vec::<&str>::new()))
                    .unwrap(),
            )
        };
        let added = Message::signal(ROOT, OBJECT_MANAGER, "InterfacesAdded")
            .build(&(
                OwnedObjectPath::try_from(HEADSET).unwrap(),
                HashMap::<String, Props>::new(),
            ))
            .unwrap();
        assert!(
            !stales_listing(&changed("RSSI", zbus::Variant::from(-60i16))),
            "an RSSI update leaves the listing current"
        );
        assert!(
            stales_listing(&changed("Connected", zbus::Variant::from(true))),
            "a Connected change makes the listing stale"
        );
        assert!(
            stales_listing(&Signal::Message(added)),
            "an added interface makes the listing stale"
        );
        assert!(
            stales_listing(&Signal::OwnerChanged),
            "an owner change makes the listing stale"
        );
    }
}
