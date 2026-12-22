//! A `dbus://` subscription makes cupsd raise `org.cups.cupsd.Notifier` signals on the system
//! bus, so the worker waits on events instead of a timer and a socket-activated cupsd can exit.
//!
//! cupsd before 2.4.21 lets one D-Bus notifier process send at a time: the first with an event
//! takes a lock until it exits, and the others drop their events. Another program's
//! subscription with fewer events can hold it, so each signal's sender is looked up
//! ([`Origin`]) and the worker reads on a timer while another notifier is the one heard
//! ([`Holder`]). Asking for `server-started` makes each cupsd start fork this notifier with the
//! other contenders, so the lock is contested at every start.

use std::collections::HashMap;
use std::io::Read;
use std::time::{Duration, SystemTime};

use futures_util::Stream;
use reprisekit::tr;

use crate::cups::{Client, Error, Result};
use crate::ipp::{Request, SUBSCRIPTION, Value};

const CREATE_PRINTER_SUBSCRIPTIONS: u16 = 0x0016;
const RENEW_SUBSCRIPTION: u16 = 0x001A;
const GET_SUBSCRIPTIONS: u16 = 0x0019;
const CANCEL_SUBSCRIPTION: u16 = 0x001B;

const RECIPIENT: &str = "dbus://";
/// Marks the subscription as this program's, for the next run to find: cupsd reports
/// `notify-events` back expanded, so the events cannot tell it apart.
const USER_DATA: &[u8] = b"reprise-printers";
/// [`USER_DATA`] in base64, as cupsd passes it to the notifier's command line.
const USER_DATA_ARG: &[u8] = b"cmVwcmlzZS1wcmludGVycw==";
/// Every printer event (a backend's `ATTR:` and `STATE:` lines raise `printer-state-changed`),
/// every job event, `job-progress` for the pages printed, and the start of cupsd.
const EVENTS: [&str; 5] = [
    "printer-changed",
    "job-state-changed",
    "job-config-changed",
    "job-progress",
    "server-started",
];
/// The event that tells a subscription of this version from one an older run made with
/// fewer: cupsd reports `notify-events` expanded, so the list is not compared whole.
const NEWEST: &str = "server-started";
/// Seconds. Long, since renewing wakes cupsd; a crash leaves the subscription this long at most.
const LEASE: i32 = 24 * 60 * 60;
/// Notifier bus names whose origin the listener keeps.
const ORIGINS_KEPT: usize = 64;

const PATH: &str = "/org/cups/cupsd/Notifier";
const IFACE: &str = "org.cups.cupsd.Notifier";

/// A subscription and when cupsd last granted it. `granted` is `None` for one that never
/// expires (cupsd answers a lease of 0).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lease {
    pub id: i32,
    pub granted: Option<Duration>,
    pub since: SystemTime,
}

impl Lease {
    fn new(id: i32, granted: i32, since: SystemTime) -> Lease {
        Lease {
            id,
            granted: (granted > 0).then(|| Duration::from_secs(granted as u64)),
            since,
        }
    }

    /// Renew once half the lease is gone. The wall clock, as cupsd counts it: a suspend
    /// stops `Instant` but not the lease. A clock set back renews too.
    pub fn due(&self, now: SystemTime) -> bool {
        let Some(granted) = self.granted else {
            return false;
        };
        match now.duration_since(self.since) {
            Ok(gone) => gone >= granted / 2,
            Err(_) => true,
        }
    }
}

fn server_uri() -> Value {
    Value::uri("ipp://localhost/")
}

pub fn create_request() -> Request {
    Request::new(CREATE_PRINTER_SUBSCRIPTIONS)
        .op_attr("printer-uri", server_uri())
        .add(
            SUBSCRIPTION,
            "notify-recipient-uri",
            vec![Value::uri(RECIPIENT)],
        )
        .add(
            SUBSCRIPTION,
            "notify-events",
            EVENTS.iter().map(|e| Value::keyword(e)).collect(),
        )
        .add(
            SUBSCRIPTION,
            "notify-lease-duration",
            vec![Value::Int(LEASE)],
        )
        .add(
            SUBSCRIPTION,
            "notify-user-data",
            vec![Value::Octets(USER_DATA.to_vec())],
        )
}

pub fn renew_request(id: i32) -> Request {
    Request::new(RENEW_SUBSCRIPTION)
        .op_attr("printer-uri", server_uri())
        .op_attr("notify-subscription-id", Value::Int(id))
        .op_attr("notify-lease-duration", Value::Int(LEASE))
}

/// The account's own subscriptions on the server, not a printer's.
fn mine_request() -> Request {
    Request::new(GET_SUBSCRIPTIONS)
        .op_attr("printer-uri", server_uri())
        .op_attr("my-subscriptions", Value::Bool(true))
}

fn cancel_request(id: i32) -> Request {
    Request::new(CANCEL_SUBSCRIPTION)
        .op_attr("printer-uri", server_uri())
        .op_attr("notify-subscription-id", Value::Int(id))
}

/// The subscriptions of ours a previous run left behind: one with every event, which a
/// restart renews instead of adding another, and the ones an older run made with fewer.
/// Those go: cupsd's D-Bus notifier sends from one subscription only, maybe the poorer.
pub fn ours(groups: &[crate::ipp::Group]) -> (Option<i32>, Vec<i32>) {
    let mut current = None;
    let mut stale = Vec::new();
    let mine = groups.iter().filter(|g| {
        g.tag == SUBSCRIPTION
            && g.str("notify-recipient-uri") == Some(RECIPIENT)
            && g.get("notify-printer-uri").is_none()
            && g.get("notify-user-data") == Some(&[Value::Octets(USER_DATA.to_vec())])
    });
    for g in mine {
        let Some(id) = g.int("notify-subscription-id") else {
            continue;
        };
        if current.is_none() && g.strs("notify-events").iter().any(|e| e == NEWEST) {
            current = Some(id);
        } else {
            stale.push(id);
        }
    }
    (current, stale)
}

/// Renew the subscription a previous run left, else create one.
pub fn subscribe(c: &Client, now: SystemTime) -> Result<Lease> {
    let (left, stale) = c
        .call("/", mine_request())
        .map(|r| ours(&r.groups))
        .unwrap_or_default();
    for id in stale {
        if let Err(e) = c.call("/", cancel_request(id)) {
            log::info!("cancelling printer events {id}: {e:?}");
        }
    }
    if let Some(id) = left
        && let Ok(l) = renew(c, id, now)
    {
        return Ok(l);
    }
    let resp = c.call("/", create_request())?;
    let g = resp
        .first(SUBSCRIPTION)
        .ok_or_else(|| Error::Refused(tr!("notify-no-subscription")))?;
    if let Some(status) = g.int("notify-status-code").filter(|s| *s != 0) {
        return Err(Error::Refused(tr!(
            "notify-subscription-refused",
            status = format!("{status:04x}")
        )));
    }
    let id = g
        .int("notify-subscription-id")
        .ok_or_else(|| Error::Refused(tr!("notify-no-subscription")))?;
    Ok(Lease::new(
        id,
        g.int("notify-lease-duration").unwrap_or(LEASE),
        now,
    ))
}

pub fn renew(c: &Client, id: i32, now: SystemTime) -> Result<Lease> {
    let resp = c.call("/", renew_request(id))?;
    let granted = resp
        .first(SUBSCRIPTION)
        .and_then(|g| g.int("notify-lease-duration"))
        .unwrap_or(LEASE);
    Ok(Lease::new(id, granted, now))
}

/// A cupsd signal, and whether this subscription's events still reach the bus.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signal {
    pub member: String,
    /// False while another program's notifier holds cupsd's lock.
    pub hears_ours: bool,
}

impl Signal {
    /// Printer and job signals: reading cupsd on `ServerStopped` would start it again.
    pub fn wakes(&self) -> bool {
        wakes(&self.member)
    }
}

fn wakes(member: &str) -> bool {
    member.starts_with("Printer") || member.starts_with("Job")
}

/// Which notifier process sent a signal, by the user data on its command line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Origin {
    /// One with this program's user data, so with its events.
    Ours,
    Other,
    /// Gone, or not a notifier as far as its command line shows.
    Unknown,
}

/// Whose notifier cupsd lets send, as the signals show.
#[derive(Debug, Default, PartialEq, Eq)]
struct Holder {
    /// The bus name of this program's notifier last heard.
    ours: Option<String>,
    /// Another notifier was heard with ours gone or never heard.
    other: bool,
}

impl Holder {
    /// After a signal `member` from bus name `sender`. While the notifier of ours last heard is
    /// still on the bus (`alive`), another one's signal changes nothing: a cupsd without the
    /// lock sends from both, and one with it keeps it for ours until that exits. A signal for
    /// an event this subscription does not ask for tells nothing.
    fn hear(&mut self, member: &str, sender: &str, origin: Origin, alive: impl Fn(&str) -> bool) {
        if !wakes(member) && member != "ServerStarted" {
            return;
        }
        match origin {
            Origin::Ours => {
                self.ours = Some(sender.into());
                self.other = false;
            }
            Origin::Other if !self.ours.as_deref().is_some_and(alive) => {
                self.ours = None;
                self.other = true;
            }
            Origin::Other | Origin::Unknown => {}
        }
    }
}

/// The origin of a process with command line `cmdline`: cupsd runs a notifier as
/// `dbus dbus:// <user data in base64>`.
fn origin(cmdline: &[u8]) -> Origin {
    let mut args = cmdline.split(|b| *b == 0).skip(1);
    match (args.next(), args.next()) {
        (Some(uri), data) if uri.starts_with(b"dbus:") => {
            if data == Some(USER_DATA_ARG) {
                Origin::Ours
            } else {
                Origin::Other
            }
        }
        _ => Origin::Unknown,
    }
}

fn sender_origin(dbus: &zbus::fdo::DBusProxy<'_>, sender: &zbus::names::UniqueName<'_>) -> Origin {
    let Ok(pid) = reprisebus::wait(dbus.get_connection_unix_process_id(sender.into())) else {
        return Origin::Unknown;
    };
    let mut cmdline = Vec::new();
    let read = std::fs::File::open(format!("/proc/{pid}/cmdline"))
        .and_then(|f| f.take(4096).read_to_end(&mut cmdline));
    match read {
        Ok(_) => origin(&cmdline),
        Err(e) => {
            // With /proc mounted hidepid no sender is ever told apart.
            static ONCE: std::sync::Once = std::sync::Once::new();
            ONCE.call_once(|| {
                log::info!("cannot tell printer event senders apart: /proc/{pid}/cmdline: {e}");
            });
            Origin::Unknown
        }
    }
}

fn on_bus(dbus: &zbus::fdo::DBusProxy<'_>, name: &str) -> bool {
    let Ok(name) = zbus::names::BusName::try_from(name) else {
        return false;
    };
    reprisebus::wait(dbus.name_has_owner(name)).unwrap_or(false)
}

/// cupsd's signals, and the bus's own when the services it can start changed: dbus-daemon sends
/// that, dbus-broker does not.
fn rules() -> zbus::Result<[zbus::MatchRule<'static>; 2]> {
    let signal = || zbus::MatchRule::builder().msg_type(zbus::message::Type::Signal);
    let cupsd = signal().path(PATH).interface(IFACE).build()?;
    let services = signal()
        .sender("org.freedesktop.DBus")
        .interface("org.freedesktop.DBus")
        .member("ActivatableServicesChanged")
        .build()?;
    Ok([cupsd, services])
}

/// Whether a signal [`rules`] let through is cupsd's, and not the bus's own.
fn from_cupsd(header: &zbus::message::Header<'_>) -> bool {
    header.interface().is_some_and(|i| i.as_str() == IFACE)
}

fn signals(
    conn: &zbus::Connection,
) -> zbus::Result<impl Stream<Item = zbus::Result<zbus::Message>> + Unpin + use<>> {
    let [cupsd, services] = rules()?;
    let follow = |rule| reprisebus::wait(zbus::MessageStream::for_match_rule(rule, conn, None));
    Ok(futures_util::stream::select(
        follow(cupsd)?,
        follow(services)?,
    ))
}

/// Call `heard` for each cupsd signal on the system bus, and `services` when the services the bus
/// can start changed, from a thread of its own. False when there is no system bus to listen on.
pub fn listen(
    heard: impl Fn(Signal) + Send + 'static,
    services: impl Fn() + Send + 'static,
) -> bool {
    let builder = zbus::connection::Builder::system().method_timeout(reprisebus::METHOD_TIMEOUT);
    let conn = match reprisebus::connect(builder) {
        Ok(c) => c,
        Err(e) => {
            log::info!("no system bus for printer events: {e}");
            return false;
        }
    };
    let signals = match signals(&conn) {
        Ok(s) => s,
        Err(e) => {
            log::info!("cannot listen for printer events: {e}");
            return false;
        }
    };
    let dbus = match reprisebus::wait(zbus::fdo::DBusProxy::new(&conn)) {
        Ok(d) => d,
        Err(e) => {
            log::info!("cannot tell printer event senders apart: {e}");
            return false;
        }
    };
    std::thread::Builder::new()
        .name("cups-events".into())
        .spawn(move || {
            let mut holder = Holder::default();
            // A bus never reuses a unique name, so an origin stays true; the cap bounds the
            // names of notifiers long gone.
            let mut origins: HashMap<String, Origin> = HashMap::new();
            for m in reprisebus::blocking_iter(signals).flatten() {
                let header = m.header();
                if !from_cupsd(&header) {
                    services();
                    continue;
                }
                let member = header.member().map(|m| m.to_string()).unwrap_or_default();
                if let Some(sender) = header.sender() {
                    if origins.len() >= ORIGINS_KEPT && !origins.contains_key(sender.as_str()) {
                        origins.clear();
                    }
                    let origin = *origins
                        .entry(sender.to_string())
                        .or_insert_with(|| sender_origin(&dbus, sender));
                    holder.hear(&member, sender.as_str(), origin, |n| on_bus(&dbus, n));
                }
                heard(Signal {
                    member,
                    hears_ours: !holder.other,
                });
            }
            log::warn!("the system bus closed; printer events stop");
        })
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ipp::{self, Attr, Group, OPERATION};

    fn attr(name: &str, values: Vec<Value>) -> Attr {
        Attr {
            name: name.into(),
            values,
        }
    }

    #[test]
    fn cupsd_signals_and_a_change_of_the_startable_services_are_told_apart() {
        let heard = |sender: &str, path: &str, iface: &str, member: &str| {
            let m = zbus::Message::signal(path, iface, member)
                .sender(sender)
                .build(&())
                .expect("a signal");
            let let_in = (rules().expect("rules").iter()).any(|r| r.matches(&m).expect("matches"));
            let_in.then(|| from_cupsd(&m.header()))
        };
        assert_eq!(heard(":1.5", PATH, IFACE, "JobCreated"), Some(true));
        let bus = "org.freedesktop.DBus";
        let bus_path = "/org/freedesktop/DBus";
        assert_eq!(
            heard(bus, bus_path, bus, "ActivatableServicesChanged"),
            Some(false)
        );
        assert_eq!(heard(bus, bus_path, bus, "NameOwnerChanged"), None);
    }

    #[test]
    fn the_subscription_asks_for_dbus_events_on_the_whole_server() {
        let req = ipp::parse(&create_request().encode()).expect("parses");
        assert_eq!(req.status, CREATE_PRINTER_SUBSCRIPTIONS);
        let op = req.groups.iter().find(|g| g.tag == OPERATION).unwrap();
        assert_eq!(op.str("printer-uri"), Some("ipp://localhost/"));
        let sub = req.groups.iter().find(|g| g.tag == SUBSCRIPTION).unwrap();
        assert_eq!(sub.str("notify-recipient-uri"), Some("dbus://"));
        assert_eq!(
            sub.strs("notify-events"),
            [
                "printer-changed",
                "job-state-changed",
                "job-config-changed",
                "job-progress",
                "server-started"
            ]
        );
        assert_eq!(sub.int("notify-lease-duration"), Some(86400));
        assert_eq!(
            sub.get("notify-user-data"),
            Some(&[Value::Octets(b"reprise-printers".to_vec())][..])
        );

        let req = ipp::parse(&renew_request(42).encode()).expect("parses");
        assert_eq!(req.status, RENEW_SUBSCRIPTION);
        let op = req.groups.iter().find(|g| g.tag == OPERATION).unwrap();
        assert_eq!(op.int("notify-subscription-id"), Some(42));
        assert_eq!(op.int("notify-lease-duration"), Some(86400));
    }

    #[test]
    fn a_lease_renews_at_half_time_by_the_wall_clock() {
        let t0 = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        let l = Lease::new(7, 86400, t0);
        assert!(!l.due(t0));
        assert!(!l.due(t0 + Duration::from_secs(43199)));
        assert!(l.due(t0 + Duration::from_secs(43200)));
        assert!(
            l.due(t0 - Duration::from_secs(1)),
            "a clock set back renews"
        );
        let forever = Lease::new(7, 0, t0);
        assert!(!forever.due(t0 + Duration::from_secs(10 * 86400)));
    }

    #[test]
    fn a_restart_renews_its_own_server_subscription_and_cancels_older_ones() {
        let sub_with = |id: i32, recipient: &str, data: &[u8], printer: bool, events: &[&str]| {
            let mut attrs = vec![
                attr("notify-subscription-id", vec![Value::Int(id)]),
                attr("notify-recipient-uri", vec![Value::uri(recipient)]),
                attr(
                    "notify-events",
                    events.iter().map(|e| Value::keyword(e)).collect(),
                ),
                attr("notify-user-data", vec![Value::Octets(data.to_vec())]),
            ];
            if printer {
                attrs.push(attr(
                    "notify-printer-uri",
                    vec![Value::uri("ipp://localhost/printers/Laser")],
                ));
            }
            Group {
                tag: SUBSCRIPTION,
                attrs,
            }
        };
        let sub = |id: i32, recipient: &str, data: &[u8], printer: bool| {
            sub_with(
                id,
                recipient,
                data,
                printer,
                &["job-created", "job-progress", "server-started"],
            )
        };
        let groups = vec![
            sub(1, "rss://", USER_DATA, false),
            sub(2, "dbus://", b"", false),
            sub(3, "dbus://", USER_DATA, true),
            sub(4, "dbus://", USER_DATA, false),
        ];
        assert_eq!(ours(&groups), (Some(4), vec![]));
        assert_eq!(ours(&groups[..3]), (None, vec![]));

        let older = sub_with(
            5,
            "dbus://",
            USER_DATA,
            false,
            &["job-created", "job-progress"],
        );
        assert_eq!(
            ours(&[older.clone(), groups[3].clone()]),
            (Some(4), vec![5]),
            "one without server-started is an older run's"
        );
        assert_eq!(ours(&[older]), (None, vec![5]));
        assert_eq!(
            ours(&[groups[3].clone(), sub(6, "dbus://", USER_DATA, false)]),
            (Some(4), vec![6]),
            "a second current one goes too"
        );

        let req = ipp::parse(&cancel_request(5).encode()).expect("parses");
        assert_eq!(req.status, CANCEL_SUBSCRIPTION);
        let op = req.groups.iter().find(|g| g.tag == OPERATION).unwrap();
        assert_eq!(op.int("notify-subscription-id"), Some(5));
    }

    #[test]
    fn server_signals_do_not_wake_the_worker() {
        assert!(wakes("PrinterStateChanged"));
        assert!(wakes("JobState"));
        assert!(!wakes("ServerStopped"));
        assert!(!wakes("ServerStarted"));
    }

    #[test]
    fn a_notifier_is_told_by_the_user_data_on_its_command_line() {
        assert_eq!(
            origin(b"/usr/lib/cups/notifier/dbus\0dbus://\0cmVwcmlzZS1wcmludGVycw==\0"),
            Origin::Ours
        );
        assert_eq!(
            origin(b"/usr/lib/cups/notifier/dbus\0dbus://\0b3RoZXItcHJvZ3JhbQ==\0"),
            Origin::Other
        );
        assert_eq!(
            origin(b"/usr/lib/cups/notifier/dbus\0dbus://\0\0"),
            Origin::Other,
            "a subscription with no user data"
        );
        assert_eq!(origin(b"/usr/bin/python3\0watch.py\0"), Origin::Unknown);
        assert_eq!(origin(b""), Origin::Unknown, "a process that is gone");
    }

    #[test]
    fn another_notifier_is_heard_only_while_ours_is_gone() {
        let gone = |_: &str| false;
        let mut h = Holder::default();
        h.hear("ServerStopped", ":1.7", Origin::Other, gone);
        assert!(!h.other, "ours does not ask for server-stopped");
        h.hear("JobState", ":1.7", Origin::Unknown, gone);
        assert!(!h.other, "a sender that is gone");
        h.hear("ServerStarted", ":1.7", Origin::Other, gone);
        assert!(h.other, "another notifier won the start");
        h.hear("JobProgress", ":1.8", Origin::Ours, gone);
        assert!(!h.other, "it exited and ours took the lock");

        let ours_up = |n: &str| n == ":1.8";
        h.hear("JobState", ":1.7", Origin::Other, ours_up);
        assert!(!h.other, "a cupsd without the lock sends from both");
        h.hear("ServerStarted", ":1.9", Origin::Other, ours_up);
        assert!(!h.other, "both started together");

        h.hear("ServerStarted", ":1.9", Origin::Other, gone);
        assert!(
            h.other,
            "ours exited with the last cupsd and another won this start"
        );
        assert_eq!(h.ours, None);
    }
}
