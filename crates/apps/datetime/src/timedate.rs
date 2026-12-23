//! systemd-timedated over the system bus. The setters pass `interactive` and block until polkit is answered, so the
//! host runs [`apply`] off its event loop. Reading also says whether the zone may follow the location: geoclue
//! installed, `[privacy] location` on and polkit setting the zone with no password.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::mpsc::Sender;
use std::time::Duration;

use reprisekit::tr;

use futures_util::StreamExt;

use crate::sheet::{Blocked, Change, System};

const DEST: &str = "org.freedesktop.timedate1";
const PATH: &str = "/org/freedesktop/timedate1";
const IFACE: &str = "org.freedesktop.timedate1";

const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const TIMEZONE: &str = "Timezone";

const ZONEINFO: &str = "/usr/share/zoneinfo";

const READ_TIMEOUT: Duration = Duration::from_secs(2);

const SET_TIMEZONE: &str = "org.freedesktop.timedate1.set-timezone";
const SET_TIME: &str = "org.freedesktop.timedate1.set-time";
const GEOCLUE: &str = "org.freedesktop.GeoClue2";

async fn connect(timeout: Option<Duration>) -> zbus::Result<zbus::Connection> {
    let b = zbus::connection::Builder::system();
    match timeout {
        Some(t) => b.method_timeout(t).build().await,
        None => b.build().await,
    }
}

async fn property<T>(conn: &zbus::Connection, name: &str) -> zbus::Result<T>
where
    T: TryFrom<zbus::OwnedVariant>,
    T::Error: Into<zbus::Error>,
{
    let reply = conn
        .call_method(Some(DEST), PATH, Some(PROPERTIES), "Get", &(IFACE, name))
        .await?;
    let v: zbus::OwnedVariant = reply.body().deserialize()?;
    T::try_from(v).map_err(Into::into)
}

async fn read_system(conn: &zbus::Connection) -> zbus::Result<System> {
    let cfg = repriseconf::current();
    let (auto_zone, location) = (cfg.auto_time_zone, cfg.location);
    let geoclue = activatable(conn, GEOCLUE).await;
    let allowed = reprisebus::polkit::allowed_without_password(conn, SET_TIMEZONE).await;
    Ok(System {
        zone: property(conn, TIMEZONE).await?,
        ntp: property(conn, "NTP").await?,
        can_ntp: property(conn, "CanNTP").await?,
        auto_zone,
        auto_blocked: Blocked::first(geoclue, location, allowed),
    })
}

/// The bus starts `name` on demand: its service is installed.
async fn activatable(conn: &zbus::Connection, name: &str) -> bool {
    conn.call_method(
        Some("org.freedesktop.DBus"),
        "/org/freedesktop/DBus",
        Some("org.freedesktop.DBus"),
        "ListActivatableNames",
        &(),
    )
    .await
    .and_then(|m| m.body().deserialize::<Vec<String>>())
    .is_ok_and(|names| names.iter().any(|n| n == name))
}

/// timedated's settings and its list of zones as [`listed`] keeps them. The list is empty when
/// the call is missing (an old systemd); the sheet then offers only the current zone.
pub fn read() -> zbus::Result<(System, Vec<String>)> {
    zbus::block_on(async {
        let conn = connect(Some(READ_TIMEOUT)).await?;
        let system = read_system(&conn).await?;
        let zones = match conn
            .call_method(Some(DEST), PATH, Some(IFACE), "ListTimezones", &())
            .await
        {
            Ok(reply) => reply.body().deserialize()?,
            Err(e) => {
                log::warn!("timedated lists no zones: {e}");
                Vec::new()
            }
        };
        Ok((system, listed(zones, &zone_table())))
    })
}

/// tzdata's table of zones a person picks from, one or more per country; empty when unreadable.
fn zone_table() -> String {
    ["zone.tab", "zone1970.tab"]
        .iter()
        .find_map(|f| std::fs::read_to_string(Path::new(ZONEINFO).join(f)).ok())
        .unwrap_or_default()
}

/// The zones of `all` (timedated's list, aliases and `Etc/` included) that `table` names, and
/// UTC, sorted; all of `all` when the table names none of them.
pub fn listed(all: Vec<String>, table: &str) -> Vec<String> {
    let named: HashSet<&str> = (table.lines())
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split('\t').nth(2))
        .collect();
    let mut zones: Vec<String> = (all.iter())
        .filter(|z| named.contains(z.as_str()))
        .cloned()
        .collect();
    if zones.is_empty() {
        return all;
    }
    zones.extend(all.into_iter().filter(|z| z == "UTC"));
    zones.sort();
    zones
}

/// Send timedated's zone each time its `Timezone` changes, until `zones` is dropped, waking the
/// host after each. The zone sent is read back from timedated, not taken from the signal.
pub fn follow_zone(zones: Sender<String>, waker: repriseapp::Waker) {
    let spawned = std::thread::Builder::new()
        .name("reprise-datetime-zone".into())
        .spawn(move || zbus::block_on(follow(zones, waker)));
    if let Err(e) = spawned {
        log::warn!("could not start the time zone thread: {e}");
    }
}

async fn follow(zones: Sender<String>, waker: repriseapp::Waker) {
    let conn = match connect(Some(READ_TIMEOUT)).await {
        Ok(c) => c,
        Err(e) => {
            log::info!("the time zone is not followed: {e}");
            return;
        }
    };
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .path(PATH)
        .interface(PROPERTIES)
        .member("PropertiesChanged")
        .add_arg(IFACE)
        .build();
    let rules = match rule {
        Ok(r) => vec![r.into()],
        Err(e) => {
            log::warn!("no match rule for {PATH}: {e}");
            return;
        }
    };
    let mut signals = reprisebus::signals(&conn, DEST, rules).await;
    // Read once after subscribing, so a change since the sheet's first read is not lost.
    let mut changed = true;
    loop {
        if changed {
            match property::<String>(&conn, TIMEZONE).await {
                Ok(zone) => {
                    if zones.send(zone).is_err() {
                        return;
                    }
                    waker.wake();
                }
                Err(e) => log::info!("timedated did not say its zone: {e}"),
            }
        }
        changed = match signals.next().await {
            Some(reprisebus::Signal::Message(m)) => names_zone(&m),
            Some(reprisebus::Signal::OwnerChanged) => false,
            None => return,
        };
    }
}

/// Whether a `PropertiesChanged` changes or invalidates `Timezone`.
fn names_zone(m: &zbus::Message) -> bool {
    type Changed = (String, HashMap<String, zbus::OwnedVariant>, Vec<String>);
    m.body()
        .deserialize::<Changed>()
        .is_ok_and(|(_, changed, invalidated)| {
            changed.contains_key(TIMEZONE) || invalidated.iter().any(|p| p == TIMEZONE)
        })
}

/// Carry `change` out, then read the settings back. The automatic zone is
/// written to the config first. Network time goes off before a time is
/// set (timedated refuses one while it is on) and on after everything
/// else; a time is local to the zone just set, so the process rereads the
/// zone before converting it. Blocks until polkit is answered.
pub fn apply(change: &Change) -> Result<System, Failure> {
    if let Some(on) = change.auto_zone {
        repriseconf::save_auto_time_zone(on).map_err(Failure::Text)?;
    }
    let mut made = change.auto_zone.is_some();
    zbus::block_on(async {
        let conn = connect(None).await.map_err(text)?;
        apply_on(&conn, change, &mut made).await
    })
    .map_err(|e| e.after(made))
}

/// `made` is set once a part of `change` is made.
async fn apply_on(
    conn: &zbus::Connection,
    change: &Change,
    made: &mut bool,
) -> Result<System, Failure> {
    if asks_for_time_first(change) {
        authorize_time(conn).await?;
    }
    if change.ntp == Some(false) {
        call(conn, "SetNTP", &(false, true)).await?;
        *made = true;
    }
    if let Some(zone) = &change.zone {
        call(conn, "SetTimezone", &(zone.as_str(), true)).await?;
        *made = true;
        reprisefs::locale::refresh_zone();
    }
    if let Some(t) = change.time {
        let secs = reprisefs::locale::mktime(
            t.year,
            t.month as i32,
            t.day as i32,
            t.h as i32,
            t.m as i32,
            t.s as i32,
        );
        call(conn, "SetTime", &(secs * 1_000_000, false, true)).await?;
        *made = true;
    }
    if change.ntp == Some(true) {
        call(conn, "SetNTP", &(true, true)).await?;
    }
    read_system(conn).await.map_err(text)
}

/// Whether `change` sets a time after another guarded call. polkit's `set-time` implies
/// `set-ntp` and `set-timezone`, so one kept password for it covers the calls before `SetTime`.
fn asks_for_time_first(change: &Change) -> bool {
    change.time.is_some() && (change.ntp == Some(false) || change.zone.is_some())
}

/// Asks polkit for `set-time` first when it would keep the password. A dismissed or refused
/// prompt ends the change before anything moved; with no answer timedated asks on each call.
async fn authorize_time(conn: &zbus::Connection) -> Result<(), Failure> {
    use reprisebus::polkit::{self, Refusal};
    if !polkit::keeps_password(conn, SET_TIME).await {
        return Ok(());
    }
    match polkit::authorize(conn, SET_TIME).await {
        Ok(None) => Ok(()),
        Ok(Some(Refusal::Dismissed)) => Err(Failure::Dismissed),
        Ok(Some(Refusal::TimedOut | Refusal::GaveUp)) => Err(Failure::TimedOut),
        Ok(Some(Refusal::Denied)) => {
            Err(Failure::Denied(reprisekit::kit_tr!("polkit-not-allowed")))
        }
        Err(e) => {
            log::info!("polkit did not answer for {SET_TIME}: {e}");
            Ok(())
        }
    }
}

/// Why [`apply`] stopped.
#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    /// The password prompt was dismissed: nothing to tell.
    Dismissed,
    /// The password prompt was open too long, and nothing was changed.
    TimedOut,
    /// The password prompt was open too long, and the change, or a part of it, may have been made.
    GaveUp,
    /// polkit refused the call; timedated's message.
    Denied(String),
    Text(String),
}

impl Failure {
    /// This failure of a change of which a part was `made` before.
    fn after(self, made: bool) -> Failure {
        match self {
            Failure::TimedOut if made => Failure::GaveUp,
            e => e,
        }
    }

    /// The message box text; None for a dismissal.
    pub fn message(&self) -> Option<String> {
        match self {
            Failure::Dismissed => None,
            Failure::TimedOut => Some(reprisekit::kit_tr!("polkit-timed-out")),
            Failure::GaveUp => Some(reprisekit::kit_tr!("polkit-gave-up")),
            Failure::Denied(msg) | Failure::Text(msg) => {
                Some(tr!("change-failed", error = msg.as_str()))
            }
        }
    }
}

fn text(e: zbus::Error) -> Failure {
    Failure::Text(e.to_string())
}

async fn call<B>(conn: &zbus::Connection, method: &str, body: &B) -> Result<(), Failure>
where
    B: serde::Serialize + zbus::DynamicType,
{
    use reprisebus::polkit::{PROMPT_TIMEOUT, asking};
    let call = conn.call_method(Some(DEST), PATH, Some(IFACE), method, body);
    asking(PROMPT_TIMEOUT, true, call)
        .await
        .map(|_| ())
        .map_err(|e| describe(method, e, reprisebus::polkit::dismissed))
}

/// timedated answers `AccessDenied` for a dismissed prompt and a refused
/// password alike; `dismissed` tells them apart.
fn describe(method: &str, e: zbus::Error, dismissed: impl FnOnce() -> bool) -> Failure {
    let refused = |n: &str| n == "org.freedesktop.DBus.Error.AccessDenied";
    match reprisebus::polkit::refusal(&e, refused, dismissed) {
        Some(reprisebus::polkit::Refusal::Dismissed) => {
            log::info!("{method}: the password prompt was dismissed");
            return Failure::Dismissed;
        }
        Some(reprisebus::polkit::Refusal::TimedOut) => {
            log::warn!("{method}: {e}");
            return Failure::TimedOut;
        }
        Some(reprisebus::polkit::Refusal::GaveUp) => {
            log::warn!("{method}: {e}");
            return Failure::GaveUp;
        }
        Some(reprisebus::polkit::Refusal::Denied) => {
            log::warn!("{method}: {e}");
            return Failure::Denied(message(e));
        }
        None => {}
    }
    log::error!("{method}: {e}");
    Failure::Text(message(e))
}

fn message(e: zbus::Error) -> String {
    match reprisebus::error::message(&e) {
        Some(msg) => msg.into(),
        None => e.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisebus::error::reply as error;

    #[test]
    fn the_zone_list_holds_the_tables_zones_and_utc_without_aliases() {
        let all = [
            "Etc/UTC",
            "Etc/Zulu",
            "Europe/Belfast",
            "Europe/Budapest",
            "Europe/Kiev",
            "Europe/Kyiv",
            "UTC",
            "America/New_York",
        ]
        .map(String::from)
        .to_vec();
        let table = "# tzdb\nHU\t+4730+01905\tEurope/Budapest\n\
                     UA\t+5026+03031\tEurope/Kyiv\tmost of Ukraine\n\
                     US\t+404251-0740023\tAmerica/New_York\tEastern (most areas)\n";
        assert_eq!(
            listed(all.clone(), table),
            ["America/New_York", "Europe/Budapest", "Europe/Kyiv", "UTC"]
        );
        assert_eq!(
            listed(all.clone(), ""),
            all,
            "no table keeps the whole list"
        );
    }

    #[test]
    fn access_denied_is_a_dismissal_or_a_refusal() {
        let denied = || {
            error(
                "org.freedesktop.DBus.Error.AccessDenied",
                "Permission denied",
            )
        };
        assert_eq!(describe("SetNTP", denied(), || true), Failure::Dismissed);
        let refused = describe("SetNTP", denied(), || false);
        assert_eq!(refused, Failure::Denied("Permission denied".into()));
        let other = describe(
            "SetTime",
            error(
                "org.freedesktop.timedate1.AutomaticTimeSyncEnabled",
                "NTP is on",
            ),
            || panic!("only a refusal asks whether the prompt was dismissed"),
        );
        assert_eq!(other, Failure::Text("NTP is on".into()));
    }

    #[test]
    fn a_prompt_open_too_long_says_to_try_again() {
        let late = zbus::Error::from(std::io::Error::from(std::io::ErrorKind::TimedOut));
        let failure = describe("SetNTP", late, || {
            panic!("a timeout does not ask whether the prompt was dismissed")
        });
        assert_eq!(failure, Failure::GaveUp);
        assert_eq!(
            failure.message().as_deref(),
            Some(
                "The password prompt was open too long, so the change may not have been made. \
                 Check it and try again."
            )
        );
        assert_eq!(
            Failure::TimedOut.after(false).message().as_deref(),
            Some("The password prompt was open too long, so nothing was changed. Try again.")
        );
        assert_eq!(Failure::TimedOut.after(true), Failure::GaveUp);
        assert_eq!(Failure::Dismissed.message(), None);
        assert_eq!(
            Failure::Text("NTP is on".into()).message().as_deref(),
            Some("The clock could not be changed: NTP is on")
        );
    }

    /// A fake timedated and polkit on a private bus: the calls [`apply_on`] makes, in order.
    mod bus {
        use super::*;
        use std::sync::{Arc, Mutex};

        use crate::sheet::Local;
        use zbus::zvariant::OwnedVariant;

        #[derive(Clone, Copy, PartialEq)]
        enum Prompt {
            /// polkit keeps the password typed for `set-time` (`auth_admin_keep`).
            Kept,
            /// polkit asks on every call (`auth_admin`).
            NotKept,
            /// The prompt for `set-time` is dismissed.
            Dismissed,
            /// The password typed at the prompt for `set-time` is refused.
            Refused,
        }

        struct State {
            /// SetNTP fails once this many calls were made.
            ntp_fails_after: usize,
            prompt: Prompt,
            calls: Vec<String>,
        }

        type Shared = Arc<Mutex<State>>;

        struct Authority(Shared);

        #[zbus::interface(name = "org.freedesktop.PolicyKit1.Authority")]
        impl Authority {
            fn check_authorization(
                &self,
                _subject: (String, HashMap<String, OwnedVariant>),
                action: String,
                _details: HashMap<String, String>,
                flags: u32,
                _cancel: String,
            ) -> (bool, bool, HashMap<String, String>) {
                let mut st = self.0.lock().unwrap();
                if action == SET_TIME {
                    st.calls.push(format!("CheckAuthorization flags={flags}"));
                }
                let detail = |k: &str| HashMap::from([(k.to_string(), "1".to_string())]);
                match (flags, st.prompt) {
                    (0, Prompt::NotKept) => (false, true, HashMap::new()),
                    (0, _) => (
                        false,
                        true,
                        detail("polkit.retains_authorization_after_challenge"),
                    ),
                    (_, Prompt::Dismissed) => (false, false, detail("polkit.dismissed")),
                    (_, Prompt::Refused) => (false, false, HashMap::new()),
                    _ => (true, false, detail("polkit.temporary_authorization_id")),
                }
            }
        }

        struct Timedated(Shared);

        #[zbus::interface(name = "org.freedesktop.timedate1")]
        impl Timedated {
            #[zbus(name = "SetNTP")]
            fn set_ntp(&self, on: bool, _interactive: bool) -> zbus::fdo::Result<()> {
                let mut st = self.0.lock().unwrap();
                if st.calls.len() >= st.ntp_fails_after {
                    return Err(zbus::fdo::Error::Failed("no NTP".into()));
                }
                st.calls.push(format!("SetNTP {on}"));
                Ok(())
            }

            fn set_timezone(&self, zone: String, _interactive: bool) {
                self.0
                    .lock()
                    .unwrap()
                    .calls
                    .push(format!("SetTimezone {zone}"));
            }

            fn set_time(&self, _usec: i64, _relative: bool, _interactive: bool) {
                self.0.lock().unwrap().calls.push("SetTime".into());
            }

            #[zbus(property)]
            fn timezone(&self) -> String {
                "UTC".into()
            }

            #[zbus(property, name = "NTP")]
            fn ntp(&self) -> bool {
                false
            }

            #[zbus(property, name = "CanNTP")]
            fn can_ntp(&self) -> bool {
                true
            }
        }

        type Applied = Option<(Result<(), Failure>, Vec<String>)>;

        /// What `prompt` and `change` come to: [`apply_on`]'s answer and the calls it made.
        fn applied(prompt: Prompt, change: &Change) -> Applied {
            applied_with(Some(prompt), change)
        }

        /// [`applied`], with no polkit on the bus for `prompt` None.
        fn applied_with(prompt: Option<Prompt>, change: &Change) -> Applied {
            applied_to(prompt, usize::MAX, change).map(|(answer, calls, _)| (answer, calls))
        }

        /// [`applied_with`] where SetNTP fails after that many calls; and whether a part of
        /// `change` was made.
        fn applied_to(
            prompt: Option<Prompt>,
            ntp_fails_after: usize,
            change: &Change,
        ) -> Option<(Result<(), Failure>, Vec<String>, bool)> {
            let bus = reprisebus::testbus::bus_with_no_services()?;
            let mut made = false;
            let state = Arc::new(Mutex::new(State {
                ntp_fails_after,
                prompt: prompt.unwrap_or(Prompt::Kept),
                calls: Vec::new(),
            }));
            let answer = zbus::block_on(async {
                let mut b = zbus::connection::Builder::address(bus.1.as_str())
                    .name(DEST)
                    .serve_at(PATH, Timedated(state.clone()));
                if prompt.is_some() {
                    b = b.name("org.freedesktop.PolicyKit1").serve_at(
                        "/org/freedesktop/PolicyKit1/Authority",
                        Authority(state.clone()),
                    );
                }
                let _service = b.build().await.expect("serve");
                let client = reprisebus::testbus::connect(&bus.1).await;
                apply_on(&client, change, &mut made).await.map(|_| ())
            });
            let calls = state.lock().unwrap().calls.clone();
            Some((answer, calls, made))
        }

        #[test]
        fn a_change_that_stops_at_its_second_part_was_made_in_part() {
            let on_in_budapest = Change {
                zone: Some("Europe/Budapest".into()),
                ntp: Some(true),
                ..Change::default()
            };
            for (fails_after, made) in [(0, false), (1, true)] {
                let zone = (fails_after == 1).then(|| "Europe/Budapest".to_string());
                let change = Change {
                    zone,
                    ..on_in_budapest.clone()
                };
                let Some((answer, _, was)) = applied_to(Some(Prompt::Kept), fails_after, &change)
                else {
                    return;
                };
                assert!(matches!(answer, Err(Failure::Text(_))), "{answer:?}");
                assert_eq!(was, made, "after {fails_after}");
            }
        }

        fn off_and_set() -> Change {
            Change {
                ntp: Some(false),
                time: Some(Local {
                    year: 2026,
                    month: 12,
                    day: 18,
                    h: 9,
                    ..Local::default()
                }),
                ..Change::default()
            }
        }

        #[test]
        fn turning_network_time_off_and_setting_a_time_asks_for_one_kept_password_first() {
            let Some((answer, calls)) = applied(Prompt::Kept, &off_and_set()) else {
                return;
            };
            assert_eq!(answer, Ok(()));
            assert_eq!(
                calls,
                [
                    "CheckAuthorization flags=0",
                    "CheckAuthorization flags=1",
                    "SetNTP false",
                    "SetTime",
                ]
            );
            let zone_and_time = Change {
                zone: Some("Europe/Budapest".into()),
                ..off_and_set()
            };
            let Some((_, calls)) = applied(Prompt::Kept, &zone_and_time) else {
                return;
            };
            assert_eq!(
                calls,
                [
                    "CheckAuthorization flags=0",
                    "CheckAuthorization flags=1",
                    "SetNTP false",
                    "SetTimezone Europe/Budapest",
                    "SetTime",
                ]
            );
        }

        #[test]
        fn a_dismissed_first_prompt_changes_nothing() {
            let Some((answer, calls)) = applied(Prompt::Dismissed, &off_and_set()) else {
                return;
            };
            assert_eq!(answer, Err(Failure::Dismissed));
            assert_eq!(
                calls,
                ["CheckAuthorization flags=0", "CheckAuthorization flags=1"]
            );
        }

        #[test]
        fn a_refused_first_prompt_changes_nothing() {
            let Some((answer, calls)) = applied(Prompt::Refused, &off_and_set()) else {
                return;
            };
            assert_eq!(
                answer,
                Err(Failure::Denied(
                    "You are not allowed to make this change.".into()
                ))
            );
            assert_eq!(
                calls,
                ["CheckAuthorization flags=0", "CheckAuthorization flags=1"]
            );
        }

        #[test]
        fn without_polkit_on_the_bus_timedated_is_called_as_before() {
            let Some((answer, calls)) = applied_with(None, &off_and_set()) else {
                return;
            };
            assert_eq!(answer, Ok(()));
            assert_eq!(calls, ["SetNTP false", "SetTime"]);
        }

        #[test]
        fn no_password_is_asked_first_when_polkit_would_not_keep_it_or_one_call_is_made() {
            let Some((_, calls)) = applied(Prompt::NotKept, &off_and_set()) else {
                return;
            };
            assert_eq!(
                calls,
                ["CheckAuthorization flags=0", "SetNTP false", "SetTime"]
            );
            let time_alone = Change {
                ntp: None,
                ..off_and_set()
            };
            let Some((_, calls)) = applied(Prompt::Kept, &time_alone) else {
                return;
            };
            assert_eq!(calls, ["SetTime"]);
        }
    }
}
