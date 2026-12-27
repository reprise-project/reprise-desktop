//! systemd-timedated over the system bus. The setters block until polkit is answered: run
//! [`apply`] off the event loop.

use std::collections::HashSet;
use std::path::Path;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use reprisekit::tr;

use futures_util::StreamExt;
use reprisebus::error::to_tell;
use reprisebus::polkit::{self, Told};
use reprisebus::{On, property};

use crate::sheet::{Blocked, Change, System};

const DEST: &str = "org.freedesktop.timedate1";
const PATH: &str = "/org/freedesktop/timedate1";
const IFACE: &str = "org.freedesktop.timedate1";

const TIMEZONE: &str = "Timezone";

const ZONEINFO: &str = "/usr/share/zoneinfo";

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

async fn read_system(conn: &zbus::Connection) -> zbus::Result<System> {
    let cfg = repriseconf::current();
    let (auto_zone, location) = (cfg.auto_time_zone, cfg.location);
    let geoclue = reprisebus::startable(conn, GEOCLUE).await;
    let allowed = reprisebus::polkit::allowed_without_password(conn, SET_TIMEZONE).await;
    Ok(System {
        zone: property(conn, DEST, PATH, IFACE, TIMEZONE).await?,
        ntp: property(conn, DEST, PATH, IFACE, "NTP").await?,
        can_ntp: property(conn, DEST, PATH, IFACE, "CanNTP").await?,
        auto_zone,
        auto_blocked: Blocked::first(geoclue, location, allowed),
    })
}

/// `timeout` is each call's; without one a timedated slow to start is waited for. The zone list is
/// empty when the call is missing (an old systemd): the sheet then offers only the current zone.
pub fn read(timeout: Option<Duration>) -> zbus::Result<(System, Vec<String>)> {
    zbus::block_on(async {
        let conn = connect(timeout).await?;
        let system = read_system(&conn).await?;
        let zones =
            match conn.call_method(Some(DEST), PATH, Some(IFACE), "ListTimezones", &()).await {
                Ok(reply) => reply.body().deserialize()?,
                Err(e) => {
                    log::warn!("timedated lists no zones: {e}");
                    Vec::new()
                }
            };
        Ok((system, listed(zones, &zone_table())))
    })
}

/// tzdata's table of the zones a person picks from; empty when unreadable.
fn zone_table() -> String {
    ["zone.tab", "zone1970.tab"]
        .iter()
        .find_map(|f| std::fs::read_to_string(Path::new(ZONEINFO).join(f)).ok())
        .unwrap_or_default()
}

/// The zones of `all` that `table` names, and UTC, sorted; all of `all` when it names none.
pub fn listed(all: Vec<String>, table: &str) -> Vec<String> {
    let named: HashSet<&str> = (table.lines())
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split('\t').nth(2))
        .collect();
    let mut zones: Vec<String> =
        (all.iter()).filter(|z| named.contains(z.as_str())).cloned().collect();
    if zones.is_empty() {
        return all;
    }
    zones.extend(all.into_iter().filter(|z| z == "UTC"));
    zones.sort();
    zones
}

/// Until `zones` is dropped. The zone is read back from timedated, not taken from the signal.
pub fn follow_zone(zones: Sender<String>, waker: repriseapp::Waker) {
    reprisebus::thread::start("reprise-datetime-zone", move || {
        zbus::block_on(follow(zones, waker))
    });
}

async fn follow(zones: Sender<String>, waker: repriseapp::Waker) {
    let conn = match connect(None).await {
        Ok(c) => c,
        Err(e) => {
            log::info!("the time zone is not followed: {e}");
            return;
        }
    };
    let mut signals = reprisebus::signals(&conn, DEST, &[On::changed(PATH, IFACE)]).await;
    // Read once after subscribing, so a change since the sheet's first read is not lost.
    let mut changed = true;
    loop {
        if changed {
            match property::<String>(&conn, DEST, PATH, IFACE, TIMEZONE).await {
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
            Some(reprisebus::Signal::Message(m)) => {
                reprisebus::Changed::of(&m).is_some_and(|c| c.names(TIMEZONE))
            }
            Some(reprisebus::Signal::OwnerChanged) => false,
            None => return,
        };
    }
}

/// Network time goes off before a time is set, as timedated refuses one while it is on, and on
/// last. Blocks until polkit is answered; the time goes on from now meanwhile.
pub fn apply(change: &Change) -> Result<System, Option<Told>> {
    let pressed = Instant::now();
    if let Some(on) = change.auto_zone {
        repriseconf::save_auto_time_zone(on).map_err(|e| Some(Told::Text(e)))?;
    }
    let mut made = change.auto_zone.is_some();
    zbus::block_on(async {
        let conn = connect(None).await.map_err(|e| to_tell(e, || false))?;
        apply_on(&conn, change, pressed, &mut made).await
    })
    .map_err(|told| told.map(|told| of_clock(told.after(made))))
}

/// A bus error says that it was the clock.
fn of_clock(told: Told) -> Told {
    match told {
        Told::Text(error) => Told::Text(tr!("change-failed", error = error)),
        told => told,
    }
}

/// `made` is set once a part of `change` is made. Its time was the right one at `pressed`.
async fn apply_on(
    conn: &zbus::Connection,
    change: &Change,
    pressed: Instant,
    made: &mut bool,
) -> Result<System, Option<Told>> {
    if change.time.is_some() {
        authorize_time(conn).await?;
    }
    if change.ntp == Some(false) {
        call(conn, "SetNTP", &(false, true)).await?;
        *made = true;
    }
    if let Some(zone) = &change.zone {
        call(conn, "SetTimezone", &(zone.as_str(), true)).await?;
        *made = true;
        // The time below is local to the zone just set.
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
        let usec = secs * 1_000_000 + pressed.elapsed().as_micros() as i64;
        call(conn, "SetTime", &(usec, false, true)).await?;
        *made = true;
    }
    if change.ntp == Some(true) {
        call(conn, "SetNTP", &(true, true)).await?;
    }
    read_system(conn).await.map_err(|e| to_tell(e, || false))
}

/// Asks polkit for `set-time`, which implies `set-ntp` and `set-timezone`, when it would keep the
/// password: over a prompt of its own, timedated does not add the wait to the time.
async fn authorize_time(conn: &zbus::Connection) -> Result<(), Option<Told>> {
    if !polkit::keeps_password(conn, SET_TIME).await {
        return Ok(());
    }
    polkit::authorize(conn, SET_TIME).await.unwrap_or_else(|e| {
        log::info!("polkit did not answer for {SET_TIME}: {e}");
        Ok(())
    })
}

/// The message box text; None for a dismissed prompt.
pub fn message(told: Option<Told>) -> Option<String> {
    told.map(|told| reprisebus::told_text!(told))
}

async fn call<B>(conn: &zbus::Connection, method: &str, body: &B) -> Result<(), Option<Told>>
where
    B: serde::Serialize + zbus::DynamicType,
{
    let call = conn.call_method(Some(DEST), PATH, Some(IFACE), method, body);
    polkit::asking(polkit::PROMPT_TIMEOUT, true, call)
        .await
        .map(|_| ())
        .map_err(|e| describe(method, e, polkit::dismissed))
}

/// timedated answers `AccessDenied` for a dismissed prompt and a refused
/// password alike; `dismissed` tells them apart.
fn describe(method: &str, e: zbus::Error, dismissed: impl FnOnce() -> bool) -> Option<Told> {
    log::warn!("{method}: {e}");
    polkit::told(&e, |n| n == "org.freedesktop.DBus.Error.AccessDenied", dismissed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisebus::error::reply as error;
    use std::collections::HashMap;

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
        assert_eq!(listed(all.clone(), ""), all, "no table keeps the whole list");
    }

    #[test]
    fn only_access_denied_is_a_dismissal_or_a_refusal() {
        let denied = || error("org.freedesktop.DBus.Error.AccessDenied", "Permission denied");
        assert_eq!(describe("SetNTP", denied(), || true), None);
        assert_eq!(describe("SetNTP", denied(), || false), Some(Told::NotAllowed));
        let other = describe(
            "SetTime",
            error("org.freedesktop.timedate1.AutomaticTimeSyncEnabled", "NTP is on"),
            || panic!("only a refusal asks whether the prompt was dismissed"),
        );
        let other = message(other.map(of_clock));
        assert_eq!(other.as_deref(), Some("The clock could not be changed: NTP is on"));
        let refused = message(Some(Told::NotAllowed));
        assert_eq!(refused.as_deref(), Some("You are not allowed to make this change."));
    }

    /// A fake timedated and polkit on a private bus: the calls [`apply_on`] makes, in order.
    mod bus {
        use super::*;
        use std::sync::{Arc, Mutex};

        use crate::sheet::Local;
        use zbus::zvariant::OwnedVariant;

        #[derive(Clone, Copy, Debug, PartialEq)]
        enum Prompt {
            /// polkit keeps the password typed for `set-time` (`auth_admin_keep`).
            Kept,
            /// polkit asks on every call (`auth_admin`).
            NotKept,
            Dismissed,
            Refused,
        }

        #[derive(Clone)]
        struct State {
            /// SetNTP fails once this many calls were made.
            ntp_fails_after: usize,
            prompt: Prompt,
            calls: Vec<String>,
            /// What SetTime got, µs since the epoch.
            set_to: i64,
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
                    (0, _) => (false, true, detail("polkit.retains_authorization_after_challenge")),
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
                self.0.lock().unwrap().calls.push(format!("SetTimezone {zone}"));
            }

            fn set_time(&self, usec: i64, _relative: bool, _interactive: bool) {
                let mut st = self.0.lock().unwrap();
                st.calls.push("SetTime".into());
                st.set_to = usec;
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

        type Applied = (Result<(), Option<Told>>, Vec<String>);

        fn applied(prompt: Prompt, change: &Change) -> Applied {
            applied_with(Some(prompt), change)
        }

        /// `prompt` None: no polkit on the bus.
        fn applied_with(prompt: Option<Prompt>, change: &Change) -> Applied {
            let (answer, _, st) = applied_to(prompt, usize::MAX, Instant::now(), change);
            (answer, st.calls)
        }

        /// SetNTP fails after that many calls. Also tells whether a part of `change` was made.
        fn applied_to(
            prompt: Option<Prompt>,
            ntp_fails_after: usize,
            pressed: Instant,
            change: &Change,
        ) -> (Result<(), Option<Told>>, bool, State) {
            let bus = reprisebus::testbus::bus_with_no_services();
            let mut made = false;
            let state = Arc::new(Mutex::new(State {
                ntp_fails_after,
                prompt: prompt.unwrap_or(Prompt::Kept),
                calls: Vec::new(),
                set_to: 0,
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
                apply_on(&client, change, pressed, &mut made).await.map(|_| ())
            });
            let state = state.lock().unwrap().clone();
            (answer, made, state)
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
                let change = Change { zone, ..on_in_budapest.clone() };
                let (answer, was, _) =
                    applied_to(Some(Prompt::Kept), fails_after, Instant::now(), &change);
                assert!(matches!(answer, Err(Some(Told::Text(_)))), "{answer:?}");
                assert_eq!(was, made, "after {fails_after}");
            }
        }

        #[test]
        fn a_clock_that_cannot_be_read_back_is_told_without_the_name_of_the_error() {
            let bus = reprisebus::testbus::bus_with_no_services();
            let answer = zbus::block_on(async {
                let client = reprisebus::testbus::connect(&bus.1).await;
                apply_on(&client, &Change::default(), Instant::now(), &mut false).await
            });
            let said = message(answer.err().flatten()).expect("a reason");
            assert!(!said.contains("DBus.Error"), "{said}");
        }

        fn off_and_set() -> Change {
            Change {
                ntp: Some(false),
                time: Some(Local { year: 2026, month: 12, day: 18, h: 9, ..Local::default() }),
                ..Change::default()
            }
        }

        #[test]
        fn turning_network_time_off_and_setting_a_time_asks_for_one_kept_password_first() {
            let (answer, calls) = applied(Prompt::Kept, &off_and_set());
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
            let zone_and_time = Change { zone: Some("Europe/Budapest".into()), ..off_and_set() };
            let (_, calls) = applied(Prompt::Kept, &zone_and_time);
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
        fn a_first_prompt_that_is_not_answered_with_a_password_changes_nothing() {
            for (prompt, told) in
                [(Prompt::Dismissed, None), (Prompt::Refused, Some(Told::NotAllowed))]
            {
                let (answer, calls) = applied(prompt, &off_and_set());
                assert_eq!(answer, Err(told), "{prompt:?}");
                let asked = ["CheckAuthorization flags=0", "CheckAuthorization flags=1"];
                assert_eq!(calls, asked, "{prompt:?}");
            }
        }

        #[test]
        fn without_polkit_on_the_bus_timedated_is_called_as_before() {
            let (answer, calls) = applied_with(None, &off_and_set());
            assert_eq!(answer, Ok(()));
            assert_eq!(calls, ["SetNTP false", "SetTime"]);
        }

        #[test]
        fn no_password_is_asked_first_when_polkit_would_not_keep_it() {
            let (_, calls) = applied(Prompt::NotKept, &off_and_set());
            assert_eq!(calls, ["CheckAuthorization flags=0", "SetNTP false", "SetTime"]);
        }

        #[test]
        fn a_time_alone_asks_first_too_and_goes_on_while_the_password_is_typed() {
            let change = Change { ntp: None, ..off_and_set() };
            let typed = Duration::from_secs(10);
            let pressed = Instant::now().checked_sub(typed).unwrap();
            let (_, _, st) = applied_to(Some(Prompt::Kept), usize::MAX, pressed, &change);
            let asked = ["CheckAuthorization flags=0", "CheckAuthorization flags=1", "SetTime"];
            assert_eq!(st.calls, asked);
            let picked = reprisefs::locale::mktime(2026, 12, 18, 9, 0, 0) * 1_000_000;
            let later = Duration::from_micros((st.set_to - picked) as u64);
            assert!((typed..typed * 10).contains(&later), "{later:?}");
        }
    }
}
