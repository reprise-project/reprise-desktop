//! The battery as UPower reports it: a store fed by the daemon's display device over the system bus.

use futures_util::stream::StreamExt;
use reprisebus::charge::{self, ChargeLimit};
use reprisebus::follow::{self, Feed, Run, follow};
use std::collections::HashMap;
use std::sync::mpsc::{Receiver, channel};
use zbus::OwnedVariant;
use zbus::{Connection, Proxy};

const NAME: &str = "org.freedesktop.UPower";
const PATH: &str = "/org/freedesktop/UPower";
const DEVICE_IFACE: &str = "org.freedesktop.UPower.Device";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    Charging,
    Discharging,
    Full,
    #[default]
    Unknown,
}

impl State {
    /// UPower's `State` codes: 1 charging, 2 discharging, 3 empty, 4 fully charged, 5 pending charge, 6 pending discharge.
    pub fn from_code(code: u32) -> State {
        match code {
            1 | 5 => State::Charging,
            2 | 3 | 6 => State::Discharging,
            4 => State::Full,
            _ => State::Unknown,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Battery {
    pub state: State,
    pub percent: u8,
    /// Seconds, 0 when unknown.
    pub time_to_empty: u64,
    pub time_to_full: u64,
    /// Held below full by the charge limit: on mains, the limit on, UPower saying pending charge.
    pub held: bool,
    /// Where the charge limit stops charging, when it is on and known.
    pub stops_at: Option<u8>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Power {
    pub on_battery: bool,
    pub battery: Option<Battery>,
    /// The battery's charge limit, on or off; `None` without a battery or a limit.
    pub limit: Option<ChargeLimit>,
    /// The machine has a lid switch (UPower's `LidIsPresent`; true when that read fails).
    pub lid: bool,
    /// UPower answered. False before the first snapshot and in what [`Feed::unavailable`]
    /// sends while the daemon is away.
    pub available: bool,
}

impl Power {
    /// The battery while it loses charge.
    pub fn discharging(&self) -> Option<&Battery> {
        (self.battery.as_ref()).filter(|b| b.state == State::Discharging)
    }
}

/// UPower's `State` while a charger is connected and not charging.
const PENDING_CHARGE: u32 = 5;

fn fold(
    on_battery: bool,
    props: &HashMap<String, OwnedVariant>,
    limit: Option<&ChargeLimit>,
) -> Power {
    let present = props
        .get("IsPresent")
        .and_then(|v| bool::try_from(v.clone()).ok())
        .unwrap_or(false);
    let kind = props
        .get("Type")
        .and_then(|v| u32::try_from(v.clone()).ok())
        .unwrap_or(0);
    // 2 is UPower's battery type; the display device reports 2 when it
    // stands for one.
    if !present || kind != 2 {
        return Power {
            on_battery,
            ..Power::default()
        };
    }
    let num = |k: &str| props.get(k).and_then(|v| f64::try_from(v.clone()).ok());
    let int = |k: &str| props.get(k).and_then(|v| i64::try_from(v.clone()).ok());
    let code = props
        .get("State")
        .and_then(|v| u32::try_from(v.clone()).ok());
    let on = limit.filter(|l| l.enabled);
    Power {
        on_battery,
        battery: Some(Battery {
            state: code.map(State::from_code).unwrap_or_default(),
            percent: num("Percentage").unwrap_or(0.0).round().clamp(0.0, 100.0) as u8,
            time_to_empty: int("TimeToEmpty").unwrap_or(0).max(0) as u64,
            time_to_full: int("TimeToFull").unwrap_or(0).max(0) as u64,
            held: on.is_some() && code == Some(PENDING_CHARGE),
            stops_at: on.and_then(|l| l.end),
        }),
        limit: limit.cloned(),
        ..Power::default()
    }
}

async fn proxy(
    conn: &Connection,
    path: String,
    iface: &'static str,
) -> zbus::Result<Proxy<'static>> {
    zbus::proxy::Builder::new(conn)
        .destination(NAME)
        .path(path)
        .interface(iface)
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .await
}

async fn all_props(props: &Proxy<'_>) -> Option<HashMap<String, OwnedVariant>> {
    props
        .call_method("GetAll", &(DEVICE_IFACE,))
        .await
        .ok()?
        .body()
        .deserialize()
        .ok()
}

type Changed = (String, HashMap<String, OwnedVariant>, Vec<String>);

enum Wake {
    Device(Option<Changed>),
    /// The battery whose charge limit is shown.
    Battery(Option<Changed>),
    Daemon(Option<Changed>),
    Owner,
}

#[derive(Default)]
struct Store {
    on_battery: bool,
    lid: bool,
    device: HashMap<String, OwnedVariant>,
    limit: Option<ChargeLimit>,
}

impl Store {
    fn power(&self) -> Power {
        Power {
            lid: self.lid,
            available: true,
            ..fold(self.on_battery, &self.device, self.limit.as_ref())
        }
    }

    fn device_changed(&mut self, changed: HashMap<String, OwnedVariant>) {
        self.device.extend(changed);
    }

    /// Take the daemon's changed properties; true when one must be read afresh.
    fn daemon_changed(&mut self, body: Option<&Changed>) -> bool {
        let Some((_, changed, invalidated)) = body else {
            return true;
        };
        let flag = |k: &str| changed.get(k).and_then(|v| bool::try_from(v.clone()).ok());
        if let Some(b) = flag("OnBattery") {
            self.on_battery = b;
        }
        if let Some(b) = flag("LidIsPresent") {
            self.lid = b;
        }
        invalidated
            .iter()
            .any(|k| k == "OnBattery" || k == "LidIsPresent")
    }

    async fn read_daemon(&mut self, upower: &Proxy<'_>) {
        let flag = |k| async move { upower.get_property::<bool>(k).await.ok() };
        if let Some(b) = flag("OnBattery").await {
            self.on_battery = b;
        }
        self.read_lid(flag("LidIsPresent").await);
    }

    /// Take a read of `LidIsPresent`; a failed one (`None`) counts as a lid.
    fn read_lid(&mut self, read: Option<bool>) {
        self.lid = read.unwrap_or_else(|| {
            log::info!("UPower did not say whether there is a lid; its action stays");
            true
        });
    }
}

async fn run(feed: &mut Feed<Power>) -> Run {
    let conn = match Connection::system().await {
        Ok(c) => c,
        Err(e) => {
            return feed
                .unavailable_because(format_args!("no system bus ({e}); no battery to show"));
        }
    };
    let Ok(upower) = proxy(&conn, PATH.into(), NAME).await else {
        return feed.unavailable();
    };
    let device: String = match upower.call_method("GetDisplayDevice", &()).await {
        Ok(reply) => match reply.body().deserialize::<zbus::OwnedObjectPath>() {
            Ok(p) => p.as_str().to_string(),
            Err(_) => return feed.unavailable(),
        },
        Err(e) => {
            if feed
                .unavailable_because(format_args!("UPower unavailable ({e}); no battery to show"))
                == Run::Closed
            {
                return Run::Closed;
            }
            return follow::until_owned(&conn, &[NAME]).await;
        }
    };
    let limit = charge::find(&conn).await;
    let battery = limit.as_ref().map(|l| l.device.clone());
    // Only UPower's own broadcasts get through (see `reprisebus::signals`).
    let mut rules = Vec::new();
    for path in [Some(device.as_str()), Some(PATH), battery.as_deref()]
        .into_iter()
        .flatten()
    {
        match zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .sender(NAME)
            .path(path)
            .interface(PROPERTIES)
            .member("PropertiesChanged")
            .build()
        {
            Ok(r) => rules.push(r.into()),
            Err(e) => log::warn!("no match rule for {path}: {e}"),
        }
    }
    let body = |m: &zbus::Message| m.body().deserialize::<Changed>().ok();
    let from = |m: &zbus::Message, path: Option<&str>| {
        path.is_some_and(|path| m.header().path().is_some_and(|p| p.as_str() == path))
    };
    let battery = &battery;
    let mut streams = reprisebus::signals(&conn, NAME, rules)
        .await
        .filter_map(|s| async move {
            match s {
                reprisebus::Signal::Message(m) if from(&m, Some(PATH)) => {
                    Some(Wake::Daemon(body(&m)))
                }
                reprisebus::Signal::Message(m) if from(&m, battery.as_deref()) => {
                    Some(Wake::Battery(body(&m)))
                }
                reprisebus::Signal::Message(m) => Some(Wake::Device(body(&m))),
                reprisebus::Signal::OwnerChanged => Some(Wake::Owner),
            }
        })
        .boxed();
    let Ok(device_props) = proxy(&conn, device, PROPERTIES).await else {
        return feed.unavailable();
    };
    let mut store = Store {
        device: all_props(&device_props).await.unwrap_or_default(),
        limit,
        ..Store::default()
    };
    store.read_daemon(&upower).await;
    if !feed.send(store.power()) {
        return Run::Closed;
    }
    while let Some(wake) = streams.next().await {
        match wake {
            // The signal carries what moved; only an invalidated key, or
            // a body that did not parse, is worth a round trip.
            Wake::Device(Some((_, changed, invalidated))) if invalidated.is_empty() => {
                store.device_changed(changed);
            }
            Wake::Device(_) => {
                if let Some(props) = all_props(&device_props).await {
                    store.device = props;
                }
            }
            Wake::Battery(Some((_, changed, invalidated)))
                if invalidated.is_empty()
                    && !charge::touches_limit(changed.keys().map(String::as_str)) =>
            {
                continue;
            }
            Wake::Battery(_) => store.limit = charge::find(&conn).await,
            Wake::Daemon(body) => {
                if store.daemon_changed(body.as_ref()) {
                    store.read_daemon(&upower).await;
                }
            }
            // A restarted daemon is read afresh by the next run.
            Wake::Owner => {
                log::info!("UPower changed hands; reconnecting");
                break;
            }
        }
        if !feed.send(store.power()) {
            return Run::Closed;
        }
    }
    Run::Ended { delivered: true }
}

pub fn watch(waker: repriseapp::Waker) -> Receiver<Power> {
    let (tx, rx) = channel();
    follow(
        "reprise-power-upower",
        tx,
        move || waker.wake(),
        |feed| zbus::block_on(run(feed)),
    );
    rx
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::Variant;

    fn props(entries: Vec<(&str, Variant<'static>)>) -> HashMap<String, OwnedVariant> {
        entries
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.try_to_owned().unwrap()))
            .collect()
    }

    #[test]
    fn a_failed_lid_read_with_upower_up_counts_as_a_lid_and_keeps_the_battery() {
        let mut store = Store {
            device: props(vec![
                ("IsPresent", Variant::from(true)),
                ("Type", Variant::from(2u32)),
            ]),
            ..Store::default()
        };
        store.read_lid(None);
        let p = store.power();
        assert!(p.available && p.lid);
        assert!(p.battery.is_some());
    }

    #[test]
    fn state_codes_map_to_the_four_states() {
        assert_eq!(State::from_code(1), State::Charging);
        assert_eq!(State::from_code(2), State::Discharging);
        assert_eq!(State::from_code(4), State::Full);
        assert_eq!(State::from_code(5), State::Charging);
        assert_eq!(State::from_code(6), State::Discharging);
        assert_eq!(State::from_code(0), State::Unknown);
    }

    #[test]
    fn fold_reads_a_battery() {
        let p = fold(
            true,
            &props(vec![
                ("IsPresent", Variant::from(true)),
                ("Type", Variant::from(2u32)),
                ("State", Variant::from(2u32)),
                ("Percentage", Variant::from(45.4f64)),
                ("TimeToEmpty", Variant::from(7800i64)),
                ("TimeToFull", Variant::from(0i64)),
            ]),
            None,
        );
        assert_eq!(
            p,
            Power {
                lid: false,
                available: false,
                on_battery: true,
                battery: Some(Battery {
                    state: State::Discharging,
                    percent: 45,
                    time_to_empty: 7800,
                    time_to_full: 0,
                    held: false,
                    stops_at: None,
                }),
                limit: None,
            }
        );
    }

    #[test]
    fn a_signal_patches_the_kept_properties() {
        let mut store = Store {
            on_battery: false,
            device: props(vec![
                ("IsPresent", Variant::from(true)),
                ("Type", Variant::from(2u32)),
                ("State", Variant::from(1u32)),
                ("Percentage", Variant::from(40.0f64)),
                ("TimeToFull", Variant::from(600i64)),
            ]),
            limit: None,
            ..Store::default()
        };
        store.device_changed(props(vec![("Percentage", Variant::from(41.0f64))]));
        let b = store.power().battery.expect("still a battery");
        assert_eq!(
            (b.percent, b.state, b.time_to_full),
            (41, State::Charging, 600)
        );
        let daemon = |changed, invalidated: &[&str]| {
            (
                String::from(NAME),
                props(changed),
                invalidated.iter().map(|k| k.to_string()).collect(),
            )
        };
        let lid = daemon(vec![("LidIsClosed", Variant::from(true))], &[]);
        assert!(!store.daemon_changed(Some(&lid)), "nothing to read again");
        assert!(!store.on_battery, "no OnBattery in it");
        let plugged = daemon(vec![("OnBattery", Variant::from(true))], &[]);
        assert!(!store.daemon_changed(Some(&plugged)));
        assert!(store.on_battery);
        let present = daemon(vec![("LidIsPresent", Variant::from(true))], &[]);
        assert!(!store.daemon_changed(Some(&present)));
        assert!(store.power().lid);
    }

    #[test]
    fn a_daemon_signal_reads_on_battery_again_only_when_it_lacks_the_value() {
        let mut store = Store::default();
        assert!(store.daemon_changed(None), "unparsed body");
        let invalidated = (String::from(NAME), HashMap::new(), vec!["OnBattery".into()]);
        assert!(store.daemon_changed(Some(&invalidated)));
        let other = (
            String::from(NAME),
            HashMap::new(),
            vec!["LidIsClosed".into()],
        );
        assert!(
            !store.daemon_changed(Some(&other)),
            "another key invalidated"
        );
    }

    #[test]
    fn the_feed_sends_a_power_only_when_it_changed() {
        let (tx, rx) = channel();
        let mut feed = Feed::new(tx, || {});
        let on_battery = Power {
            on_battery: true,
            ..Power::default()
        };
        assert!(feed.send(Power::default()));
        assert!(feed.send(Power::default()));
        assert!(feed.send(on_battery.clone()));
        assert_eq!(
            rx.try_iter().collect::<Vec<_>>(),
            [Power::default(), on_battery]
        );
        drop(rx);
        assert!(!feed.send(Power::default()), "the receiver is gone");
    }

    #[test]
    fn pending_charge_with_the_limit_on_is_held_at_its_end() {
        let device = |state: u32| {
            props(vec![
                ("IsPresent", Variant::from(true)),
                ("Type", Variant::from(2u32)),
                ("State", Variant::from(state)),
                ("Percentage", Variant::from(80.0f64)),
            ])
        };
        let limit = |enabled| ChargeLimit {
            device: "/org/freedesktop/UPower/devices/battery_BAT0".into(),
            enabled,
            end: Some(80),
        };
        let battery = |state, limit: Option<ChargeLimit>| {
            let b = fold(false, &device(state), limit.as_ref()).battery.unwrap();
            (b.held, b.stops_at)
        };
        assert_eq!(battery(5, Some(limit(true))), (true, Some(80)));
        assert_eq!(
            battery(1, Some(limit(true))),
            (false, Some(80)),
            "charging up to it"
        );
        assert_eq!(
            battery(5, Some(limit(false))),
            (false, None),
            "the limit is off"
        );
        assert_eq!(battery(5, None), (false, None), "no limit to hold it");
        assert_eq!(
            fold(false, &device(5), Some(&limit(false))).limit,
            Some(limit(false)),
            "an off limit is still offered"
        );
    }

    #[test]
    fn an_absent_display_device_is_no_battery() {
        let p = fold(
            false,
            &props(vec![
                ("IsPresent", Variant::from(false)),
                ("Type", Variant::from(0u32)),
            ]),
            None,
        );
        assert_eq!(p.battery, None);
        assert!(!p.on_battery);
    }
}
