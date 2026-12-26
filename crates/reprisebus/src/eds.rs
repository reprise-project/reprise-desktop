//! A day's events in evolution-data-server's calendars, read-only.

pub mod ical;

use std::collections::HashMap;

use futures_util::future::join_all;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use reprisexdg::keyfile::{self, Group};
use zbus::{Connection, DeserializeDict, Message, OwnedObjectPath, Type};

pub use ical::Occurrence;

use crate::bounded::{self, Refused};

/// The registry's and the factory's bus names lack their version (`Sources5`, `Calendar8`).
const SOURCES: &str = "org.gnome.evolution.dataserver.Sources";
const CALENDARS: &str = "org.gnome.evolution.dataserver.Calendar";
const SOURCE_MANAGER: &str = "/org/gnome/evolution/dataserver/SourceManager";
const FACTORY_PATH: &str = "/org/gnome/evolution/dataserver/CalendarFactory";
const FACTORY: &str = "org.gnome.evolution.dataserver.CalendarFactory";
const CALENDAR: &str = "org.gnome.evolution.dataserver.Calendar";
const OBJECT_MANAGER: &str = "org.freedesktop.DBus.ObjectManager";

/// The local day `date`'s bounds in seconds since the epoch and its events, unsorted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Day {
    pub start: i64,
    pub end: i64,
    pub events: Vec<Occurrence>,
    /// A calendar did not open or answer: its events are missing.
    pub unread: bool,
}

struct Names {
    sources: String,
    calendars: String,
}

/// The newest that run now or that the bus can start.
async fn names(conn: &Connection) -> Option<Names> {
    let dbus = zbus::fdo::DBusProxy::new(conn).await.ok()?;
    let mut all: Vec<String> = Vec::new();
    for listed in [dbus.list_names().await, dbus.list_activatable_names().await] {
        all.extend(listed.ok().into_iter().flatten().map(|n| n.to_string()));
    }
    Some(Names { sources: newest(&all, SOURCES)?, calendars: newest(&all, CALENDARS)? })
}

/// The one that is `prefix` and the highest version number.
fn newest(names: &[String], prefix: &str) -> Option<String> {
    (names.iter())
        .filter_map(|n| Some((n.strip_prefix(prefix)?.parse::<u32>().ok()?, n)))
        .max_by_key(|(v, _)| *v)
        .map(|(_, n)| n.clone())
}

/// Runs now or can be started by the bus. Starts nothing.
pub async fn installed(conn: &Connection) -> bool {
    names(conn).await.is_some()
}

/// The events on local day `date` (year, month, day): Ok(None) when evolution-data-server is not
/// installed.
pub async fn day(conn: &Connection, date: (i32, u32, u32)) -> Result<Option<Day>, String> {
    let Some(names) = names(conn).await else {
        return Ok(None);
    };
    let local = TimeZone::system();
    let date = Date::new(
        i16::try_from(date.0).map_err(|e| e.to_string())?,
        i8::try_from(date.1).map_err(|e| e.to_string())?,
        i8::try_from(date.2).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let (start, end) = ical::day_bounds(date, &local).ok_or("the day has no bounds here")?;
    let shown = calendars(conn, &names.sources).await?;
    let read =
        (shown.iter()).map(|uid| events_in(conn, &names.calendars, uid, (start, end), &local));
    let mut day = Day { start, end, events: Vec::new(), unread: false };
    for (uid, got) in shown.iter().zip(join_all(read).await) {
        match got {
            Ok(events) => day.events.extend(events),
            Err(e) => {
                log::info!("calendar {uid}: {e}");
                day.unread = true;
            }
        }
    }
    Ok(Some(day))
}

/// The events of one calendar, whose objects for a query `list` gives.
async fn events(
    (start, end): (i64, i64),
    local: &TimeZone,
    list: impl AsyncFn(String) -> Result<Vec<String>, String>,
) -> Result<Vec<Occurrence>, String> {
    let day = (start, end);
    let run_in = |from, to| list(occur_query(from, to, local.iana_name()));
    let mut found = run_in(start, end).await?;
    let series = ical::series(&found);
    if !series.is_empty() {
        // One that moved to another day is not in the day's list, its series is.
        let of_series = list(uid_query(&series)).await?;
        let moved = of_series.into_iter().filter(|o| ical::is_instance(o) && !found.contains(o));
        let moved: Vec<String> = moved.collect();
        found.extend(moved);
    }
    if let Some(events) = ical::occurrences(&found, day, local, None) {
        return Ok(events);
    }
    let ends = [run_in(start, start + 1).await?, run_in(end - 1, end).await?];
    let ends = ends.map(|objects| ical::series(&objects));
    Ok(ical::occurrences(&found, day, local, Some(&ends)).unwrap_or_default())
}

/// The events of `uids` with every instance that was changed alone.
fn uid_query(uids: &[String]) -> String {
    let quoted = |uid: &String| uid.replace('\\', "\\\\").replace('"', "\\\"");
    let each: String = uids.iter().map(|uid| format!(" (uid? \"{}\")", quoted(uid))).collect();
    format!("(or{each})")
}

/// `start..end` in seconds; a floating time is read in `zone`.
fn occur_query(start: i64, end: i64, zone: Option<&str>) -> String {
    let utc = |s: i64| {
        jiff::Timestamp::from_second(s)
            .map(|t| t.strftime("%Y%m%dT%H%M%SZ").to_string())
            .unwrap_or_default()
    };
    let zone = zone
        .filter(|z| z.chars().all(|c| c.is_ascii_alphanumeric() || "/_+-".contains(c)))
        .map(|z| format!(" \"{z}\""))
        .unwrap_or_default();
    format!(
        "(occur-in-time-range? (make-time \"{}\") (make-time \"{}\"){zone})",
        utc(start),
        utc(end)
    )
}

/// UIDs, as [`shown_calendars`] picks them.
async fn calendars(conn: &Connection, registry: &str) -> Result<Vec<String>, String> {
    let reply = conn
        .call_method(Some(registry), SOURCE_MANAGER, Some(OBJECT_MANAGER), "GetManagedObjects", &())
        .await
        .map_err(|e| e.to_string())?;
    Ok(shown_calendars(&sources(&reply)?))
}

/// Each source's UID and key file in `GetManagedObjects`' reply.
fn sources(reply: &Message) -> Result<Vec<(String, String)>, String> {
    let objects: HashMap<OwnedObjectPath, Managed> = decode(reply)?;
    Ok((objects.into_values()).filter_map(|o| o.source.and_then(|s| s.uid.zip(s.data))).collect())
}

fn decode<T: serde::de::DeserializeOwned + Type>(m: &Message) -> Result<T, String> {
    bounded::decode::<T>(m).map_err(|e: Refused| e.to_string())
}

/// Of `sources` (UID, key file), those with a selected `[Calendar]` group, enabled along with every
/// parent.
fn shown_calendars(sources: &[(String, String)]) -> Vec<String> {
    let files: HashMap<&str, _> =
        (sources.iter()).map(|(uid, data)| (uid.as_str(), keyfile::groups(data))).collect();
    let mut out: Vec<String> = (files.iter())
        .filter_map(|(uid, f)| Some((uid, f.get("[Calendar]")?)))
        .filter(|(_, calendar)| calendar.get("Selected").is_none_or(|v| v != "false"))
        .filter(|(uid, _)| enabled(&files, uid))
        .map(|(uid, _)| uid.to_string())
        .collect();
    out.sort();
    out
}

/// Source `uid` and every parent of it.
fn enabled<'a>(files: &'a HashMap<&str, HashMap<&str, Group>>, mut uid: &'a str) -> bool {
    for _ in 0..files.len() + 1 {
        let Some(f) = files.get(uid).and_then(|f| f.get("[Data Source]")) else {
            return true;
        };
        if f.get("Enabled").is_some_and(|v| v == "false") {
            return false;
        }
        match f.get("Parent") {
            Some(p) if !p.is_empty() => uid = p,
            _ => return true,
        }
    }
    false
}

/// Opens calendar `uid` through `factory` and closes it again.
async fn events_in(
    conn: &Connection,
    factory: &str,
    uid: &str,
    day: (i64, i64),
    local: &TimeZone,
) -> Result<Vec<Occurrence>, String> {
    let opened = conn
        .call_method(Some(factory), FACTORY_PATH, Some(FACTORY), "OpenCalendar", &(uid,))
        .await
        .map_err(|e| e.to_string())?;
    let (path, bus): (String, String) = decode(&opened)?;
    let path = OwnedObjectPath::try_from(path).map_err(|e| e.to_string())?;
    let call = |method: &'static str| {
        let (path, bus) = (path.clone(), bus.clone());
        async move {
            conn.call_method(Some(bus.as_str()), &path, Some(CALENDAR), method, &())
                .await
                .map_err(|e| e.to_string())
        }
    };
    let got = match call("Open").await {
        Ok(_) => {
            let list = async |query: String| {
                conn.call_method(
                    Some(bus.as_str()),
                    &path,
                    Some(CALENDAR),
                    "GetObjectList",
                    &(query,),
                )
                .await
                .map_err(|e| e.to_string())
                .and_then(|m| decode::<Vec<String>>(&m))
            };
            events(day, local, list).await
        }
        Err(e) => Err(e),
    };
    if let Err(e) = call("Close").await {
        log::debug!("calendar {uid}: close: {e}");
    }
    got
}

/// The interfaces of one object of `GetManagedObjects`' reply.
#[derive(DeserializeDict, Type)]
#[zvariant(signature = "a{sa{sv}}")]
struct Managed {
    #[zvariant(rename = "org.gnome.evolution.dataserver.Source")]
    source: Option<Source>,
}

#[derive(DeserializeDict, Type)]
#[zvariant(signature = "a{sv}")]
struct Source {
    #[zvariant(rename = "UID")]
    uid: Option<String>,
    /// A key file.
    #[zvariant(rename = "Data")]
    data: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::Variant;

    #[test]
    fn the_newest_versioned_names_are_used() {
        let names: Vec<String> = [
            "org.gnome.evolution.dataserver.Sources4",
            "org.gnome.evolution.dataserver.Sources5",
            "org.gnome.evolution.dataserver.Calendar8",
            "org.gnome.evolution.dataserver.CalendarFactory",
            "org.gnome.evolution.dataserver.AddressBook10",
        ]
        .map(String::from)
        .into();
        assert_eq!(
            newest(&names, SOURCES).as_deref(),
            Some("org.gnome.evolution.dataserver.Sources5")
        );
        assert_eq!(
            newest(&names, CALENDARS).as_deref(),
            Some("org.gnome.evolution.dataserver.Calendar8")
        );
        assert_eq!(newest(&names[..2], CALENDARS), None);
    }

    #[test]
    fn shown_calendars_are_selected_and_enabled_up_the_chain() {
        let s = |uid: &str, data: &str| (uid.to_string(), data.to_string());
        let sources = [
            s("local-stub", "[Data Source]\nDisplayName=On This Computer\nEnabled=true\n"),
            s(
                "system-calendar",
                "[Data Source]\nDisplayName=Personal\nDisplayName[de]=Persönlich\nParent=local-stub\n\n[Calendar]\nBackendName=local\nSelected=true\n",
            ),
            s(
                "birthdays",
                "[Data Source]\nParent=contacts-stub\n[Calendar]\nBackendName=contacts\n",
            ),
            s("hidden", "[Data Source]\nParent=local-stub\n[Calendar]\nSelected=false\n"),
            s("off", "[Data Source]\nParent=off-stub\n[Calendar]\nSelected=true\n"),
            s("off-stub", "[Data Source]\nEnabled=false\n"),
            s("contacts", "[Data Source]\nParent=local-stub\n[Address Book]\nBackendName=local\n"),
        ];
        assert_eq!(shown_calendars(&sources), ["birthdays", "system-calendar"]);
    }

    #[test]
    fn the_query_asks_for_the_day_in_utc_with_the_local_zone() {
        let q = occur_query(1_794_524_400, 1_794_610_800, Some("Europe/Budapest"));
        assert_eq!(
            q,
            "(occur-in-time-range? (make-time \"20261112T230000Z\") (make-time \"20261113T230000Z\") \"Europe/Budapest\")"
        );
        assert!(
            !occur_query(0, 1, Some("x\") (evil")).contains("evil"),
            "a zone name is never spliced in raw"
        );
    }

    #[test]
    fn a_series_is_asked_for_its_moved_instance_and_its_nights() {
        let local = TimeZone::get("Europe/Budapest").expect("the zoneinfo database");
        let (start, end) = ical::day_bounds(Date::constant(2026, 11, 13), &local).unwrap();
        let event = |uid: &str, lines: &str| {
            format!("BEGIN:VEVENT\nUID:{uid}\nSUMMARY:{uid}\n{lines}\nEND:VEVENT")
        };
        let weekly = event("a\\,b", "DTSTART:20261106T080000Z\nDURATION:PT1H\nRRULE:FREQ=WEEKLY");
        let moved = event("a\\,b", "DTSTART:20261116T080000Z\nRECURRENCE-ID:20261113T080000Z");
        let night = event("n", "DTSTART:20261105T210000Z\nDURATION:PT4H\nRRULE:FREQ=WEEKLY");
        let both = [weekly.clone(), night.clone()].to_vec();
        let at = |from, to| occur_query(from, to, local.iana_name());
        let answers = HashMap::from([
            (at(start, end), both.clone()),
            (
                r#"(or (uid? "a,b") (uid? "n"))"#.to_string(),
                [weekly, moved, night.clone()].to_vec(),
            ),
            (at(start, start + 1), vec![night]),
            (at(end - 1, end), vec![]),
        ]);
        let list = async |query: String| answers.get(&query).cloned().ok_or(query);
        let got = zbus::block_on(events((start, end), &local, list)).unwrap();
        let got: Vec<_> = got.iter().map(|o| (o.summary.as_str(), o.start - start)).collect();
        assert_eq!(got, [("n", -2 * 3600)]);
        assert_eq!(uid_query(&[r#"a"\"#.into()]), r#"(or (uid? "a\"\\"))"#);
    }

    #[test]
    fn managed_objects_keep_only_each_sources_uid_and_key_file() {
        fn props(uid: &'static str, data: &'static str) -> HashMap<&'static str, Variant<'static>> {
            HashMap::from([
                ("UID", Variant::from(uid)),
                ("Data", Variant::from(data)),
                ("ConnectionStatus", Variant::from(7u32)),
            ])
        }
        let path = |p: &str| OwnedObjectPath::try_from(p).unwrap();
        let (source, other) = ("org.gnome.evolution.dataserver.Source", "org.example.Other");
        let objects = HashMap::from([
            (
                path("/s/1"),
                HashMap::from([(source, props("a", "[Calendar]\n")), (other, props("x", "y"))]),
            ),
            (path("/s/2"), HashMap::from([(other, props("b", "z"))])),
        ]);
        let msg = Message::method_call("/a", "GetManagedObjects").build(&(objects,)).unwrap();
        assert_eq!(sources(&msg).unwrap(), [("a".to_string(), "[Calendar]\n".to_string())]);
    }
}
