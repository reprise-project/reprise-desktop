//! power-profiles-daemon over the system bus. The daemon is optional; without it the profiles are empty.

use futures_util::stream::StreamExt;
use reprisekit::tr;
use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender};
use zbus::OwnedVariant;
use zbus::{Connection, Proxy};

use reprisebus::follow::{self, Feed, Run, follow};

/// Current first; older daemons own only the second. Each name is also the interface at its path.
const DAEMONS: [(&str, &str); 2] = [
    (
        "org.freedesktop.UPower.PowerProfiles",
        "/org/freedesktop/UPower/PowerProfiles",
    ),
    ("net.hadess.PowerProfiles", "/net/hadess/PowerProfiles"),
];
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";

pub const SAVER: &str = "power-saver";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Profiles {
    pub available: Vec<String>,
    pub active: String,
    /// The daemon's unique bus name; a new one is a restarted daemon, which holds nothing.
    pub owner: String,
}

pub fn label(profile: &str) -> String {
    match profile {
        "power-saver" => tr!("profile-power-saver"),
        "balanced" => tr!("profile-balanced"),
        "performance" => tr!("profile-performance"),
        other => other.into(),
    }
}

/// The daemon's properties folded into `Profiles`: `Profiles` is an
/// `aa{sv}`, one dictionary per profile with its name under `Profile`.
fn fold(props: &HashMap<String, OwnedVariant>, owner: &str) -> Profiles {
    let available = props
        .get("Profiles")
        .and_then(|v| Vec::<HashMap<String, OwnedVariant>>::try_from(v.clone()).ok())
        .unwrap_or_default()
        .into_iter()
        .filter_map(|p| String::try_from(p.get("Profile")?.clone()).ok())
        .collect();
    let active = props
        .get("ActiveProfile")
        .and_then(|v| String::try_from(v.clone()).ok())
        .unwrap_or_default();
    Profiles {
        available,
        active,
        owner: owner.into(),
    }
}

type Changed = (String, HashMap<String, OwnedVariant>, Vec<String>);

async fn properties(
    conn: &Connection,
    name: &'static str,
    path: &'static str,
) -> Option<Proxy<'static>> {
    zbus::proxy::Builder::new(conn)
        .destination(name)
        .path(path)
        .interface(PROPERTIES)
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .await
        .ok()
}

async fn all_props(props: &Proxy<'_>, name: &str) -> Option<HashMap<String, OwnedVariant>> {
    props
        .call_method("GetAll", &(name,))
        .await
        .ok()?
        .body()
        .deserialize()
        .ok()
}

async fn find(
    conn: &Connection,
) -> Option<(
    &'static str,
    &'static str,
    Proxy<'static>,
    HashMap<String, OwnedVariant>,
)> {
    for (name, path) in DAEMONS {
        if let Some(props) = properties(conn, name, path).await
            && let Some(all) = all_props(&props, name).await
        {
            return Some((name, path, props, all));
        }
    }
    None
}

async fn run(feed: &mut Feed<Profiles>) -> Run {
    let Ok(conn) = Connection::system().await else {
        return feed.unavailable();
    };
    let Some((name, path, props, mut store)) = find(&conn).await else {
        if feed.unavailable_because(format_args!(
            "power-profiles-daemon is not answering; no profiles to show"
        )) == Run::Closed
        {
            return Run::Closed;
        }
        return follow::until_owned(&conn, &DAEMONS.map(|(name, _)| name)).await;
    };
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(name)
        .path(path)
        .interface(PROPERTIES)
        .member("PropertiesChanged")
        .build();
    let rules = match rule {
        Ok(r) => vec![r.into()],
        Err(e) => {
            log::warn!("no match rule for {path}: {e}");
            Vec::new()
        }
    };
    let mut signals = reprisebus::signals(&conn, name, rules).await;
    // Read again after subscribing, so a change in between is not lost.
    if let Some(all) = all_props(&props, name).await {
        store = all;
    }
    let owner = reprisebus::name_owner(&conn, name)
        .await
        .unwrap_or_default();
    if !feed.send(fold(&store, &owner)) {
        return Run::Closed;
    }
    while let Some(signal) = signals.next().await {
        match signal {
            reprisebus::Signal::Message(m) => match m.body().deserialize::<Changed>() {
                Ok((_, changed, invalidated)) if invalidated.is_empty() => store.extend(changed),
                _ => {
                    if let Some(all) = all_props(&props, name).await {
                        store = all;
                    }
                }
            },
            reprisebus::Signal::OwnerChanged => {
                log::info!("power-profiles-daemon changed hands; reconnecting");
                break;
            }
        }
        if !feed.send(fold(&store, &owner)) {
            return Run::Closed;
        }
    }
    Run::Ended { delivered: true }
}

struct Pick {
    profile: String,
    before: Profiles,
}

/// One thread switches the profile, so the last pick is the one that stays.
pub struct Setter {
    picks: Sender<Pick>,
    /// Why a pick did not take, after `waker` wakes the app.
    failures: Receiver<String>,
}

impl Setter {
    pub fn start(
        bus: impl Fn() -> zbus::Result<Connection> + Send + 'static,
        states: Sender<Profiles>,
        waker: repriseapp::Waker,
    ) -> Setter {
        let (picks, waiting) = std::sync::mpsc::channel::<Pick>();
        let (failed, failures) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("reprise-power-profile".into())
            .spawn(move || {
                for first in &waiting {
                    let pick = waiting.try_iter().last().unwrap_or(first);
                    if let Err((why, state)) = reprisebus::wait(switch(bus(), pick)) {
                        let _ = failed.send(why);
                        let _ = states.send(state);
                        waker.wake();
                    }
                }
            });
        if let Err(e) = spawned {
            log::warn!("could not start the profile thread: {e}");
        }
        Setter { picks, failures }
    }

    /// `before` comes down the watch again when neither the bus nor the daemon answers. False when
    /// the thread is gone.
    pub fn set(&self, profile: String, before: Profiles) -> bool {
        self.picks.send(Pick { profile, before }).is_ok()
    }

    pub fn failures(&self) -> Vec<String> {
        self.failures.try_iter().collect()
    }
}

/// `Err` says why, with the profiles to show again.
async fn switch(conn: zbus::Result<Connection>, pick: Pick) -> Result<(), (String, Profiles)> {
    let conn = match conn {
        Ok(conn) => conn,
        Err(e) => {
            log::warn!("no system bus for the power profile: {e}");
            return Err((tr!("profile-no-answer"), pick.before));
        }
    };
    let Some((name, _, props, _)) = find(&conn).await else {
        return Err((tr!("profile-no-answer"), pick.before));
    };
    let value = zbus::Variant::from(pick.profile.as_str());
    let set = (props.call_method("Set", &(name, "ActiveProfile", value))).await;
    let Err(e) = set else {
        return Ok(());
    };
    log::warn!("power-profiles-daemon refused {}: {e}", pick.profile);
    let state = match all_props(&props, name).await {
        Some(all) => {
            let owner = reprisebus::name_owner(&conn, name).await;
            fold(&all, &owner.unwrap_or_default())
        }
        None => pick.before,
    };
    let answered = reprisebus::error::name(&e).is_some();
    let why = match reprisebus::error::to_tell(e, || false) {
        Some(told) if answered => reprisebus::told_text!(told),
        _ => tr!("profile-no-answer"),
    };
    Err((why, state))
}

/// Takes and lets go of a hold on the power saver profile. The daemon switches back when the last hold
/// goes, and drops every hold when the user picks a profile or the holder leaves the bus.
pub struct Hold {
    tx: Sender<bool>,
    /// One per take, after `waker` wakes the app: whether the daemon holds power saver.
    answers: Receiver<bool>,
}

impl Hold {
    pub fn start(waker: repriseapp::Waker) -> Hold {
        let (tx, rx) = std::sync::mpsc::channel::<bool>();
        let (answer, answers) = std::sync::mpsc::channel::<bool>();
        let spawned = std::thread::Builder::new()
            .name("reprise-power-hold".into())
            .spawn(move || {
                // The proxy keeps the connection, and with it the hold, alive.
                let mut held: Option<(Proxy<'static>, u32)> = None;
                for on in rx {
                    held = zbus::block_on(async {
                        match (on, held.take()) {
                            (true, None) => take_hold().await,
                            (false, Some((daemon, cookie))) => {
                                if let Err(e) =
                                    daemon.call_method("ReleaseProfile", &(cookie,)).await
                                {
                                    log::debug!("hold {cookie} was already gone: {e}");
                                }
                                None
                            }
                            (_, kept) => kept,
                        }
                    });
                    if on {
                        let _ = answer.send(held.is_some());
                        waker.wake();
                    }
                }
            });
        if let Err(e) = spawned {
            log::warn!("could not start the profile hold thread: {e}");
        }
        Hold { tx, answers }
    }

    /// False when the thread is gone, so no answer comes.
    pub fn set(&self, on: bool) -> bool {
        self.tx.send(on).is_ok()
    }

    pub fn answers(&self) -> Vec<bool> {
        self.answers.try_iter().collect()
    }
}

async fn take_hold() -> Option<(Proxy<'static>, u32)> {
    let conn = Connection::system().await.ok()?;
    let (name, path, _, _) = find(&conn).await?;
    let daemon: Proxy<'static> = zbus::proxy::Builder::new(&conn)
        .destination(name)
        .path(path)
        .interface(name)
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .await
        .ok()?;
    let cookie = daemon
        .call_method("HoldProfile", &(SAVER, "Low battery", "reprise.power"))
        .await
        .and_then(|m| m.body().deserialize::<u32>());
    match cookie {
        Ok(cookie) => {
            log::info!("holding {SAVER} for the low battery");
            Some((daemon, cookie))
        }
        Err(e) => {
            log::warn!("power-profiles-daemon refused to hold {SAVER}: {e}");
            None
        }
    }
}

pub fn watch(waker: repriseapp::Waker) -> (Receiver<Profiles>, Setter) {
    let (tx, rx) = std::sync::mpsc::channel();
    let setter = Setter::start(reprisebus::system, tx.clone(), waker.clone());
    follow(
        "reprise-power-profiles",
        tx,
        move || waker.wake(),
        |feed| zbus::block_on(run(feed)),
    );
    (rx, setter)
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisebus::testbus;
    use std::sync::{Arc, Mutex};
    use zbus::Variant;

    /// A change waits for `gate` after `asked` names it.
    struct Daemon {
        set: Arc<Mutex<Vec<String>>>,
        asked: Sender<String>,
        gate: Arc<futures_util::lock::Mutex<()>>,
    }

    #[zbus::interface(name = "org.freedesktop.UPower.PowerProfiles")]
    impl Daemon {
        #[zbus(property)]
        fn active_profile(&self) -> String {
            self.set.lock().unwrap().last().cloned().unwrap_or_default()
        }

        #[zbus(property)]
        async fn set_active_profile(&self, profile: String) {
            let _ = self.asked.send(profile.clone());
            let _open = self.gate.lock().await;
            self.set.lock().unwrap().push(profile);
        }
    }

    fn profile(name: &str) -> HashMap<String, Variant<'static>> {
        HashMap::from([
            ("Profile".to_string(), Variant::from(name.to_string())),
            ("Driver".to_string(), Variant::from("placeholder")),
        ])
    }

    fn props(list: &[&str], active: &str) -> HashMap<String, OwnedVariant> {
        let list: Vec<_> = list.iter().map(|p| profile(p)).collect();
        HashMap::from([
            (
                "Profiles".to_string(),
                Variant::from(list).try_to_owned().unwrap(),
            ),
            (
                "ActiveProfile".to_string(),
                Variant::from(active.to_string()).try_to_owned().unwrap(),
            ),
        ])
    }

    #[test]
    fn fold_lists_the_profiles_in_the_daemons_order() {
        let p = fold(
            &props(&["power-saver", "balanced", "performance"], "balanced"),
            "",
        );
        assert_eq!(p.available, ["power-saver", "balanced", "performance"]);
        assert_eq!(p.active, "balanced");
    }

    #[test]
    fn fold_lists_only_what_the_daemon_offers() {
        let p = fold(&props(&["power-saver", "balanced"], "power-saver"), "");
        assert_eq!(p.available, ["power-saver", "balanced"]);
        assert_eq!(p.active, "power-saver");
        assert_eq!(
            fold(&HashMap::new(), ""),
            Profiles::default(),
            "no daemon, no profiles"
        );
    }

    #[test]
    fn profiles_have_readable_labels() {
        assert_eq!(label("power-saver"), "Power saver");
        assert_eq!(label("balanced"), "Balanced");
        assert_eq!(label("performance"), "Performance");
        assert_eq!(label("turbo"), "turbo", "an unknown profile keeps its name");
    }

    #[test]
    fn the_last_pick_stays_and_the_picks_behind_a_slow_one_are_left_out() {
        let Some(bus) = testbus::bus_with_no_services() else {
            return;
        };
        let connect = || reprisebus::wait(testbus::connect(&bus.1));
        let (daemon, me) = (connect(), connect());
        let (set, gate) = (Arc::default(), Arc::default());
        let (asked, asks) = std::sync::mpsc::channel();
        let served = Daemon {
            set: Arc::clone(&set),
            asked,
            gate: Arc::clone(&gate),
        };
        let (name, path) = DAEMONS[0];
        reprisebus::wait(testbus::serve(&daemon, path, served));
        reprisebus::wait(daemon.request_name(name)).unwrap();
        let (tx, _states) = std::sync::mpsc::channel();
        let setter = Setter::start(move || Ok(me.clone()), tx, repriseapp::Waker::noop());
        let pick = |p: &str| assert!(setter.set(p.into(), Profiles::default()));
        let shut = reprisebus::wait(gate.lock());
        pick("power-saver");
        assert_eq!(asks.recv_timeout(testbus::CEILING).unwrap(), "power-saver");
        pick("balanced");
        pick("performance");
        drop(shut);
        let taken = || set.lock().unwrap().clone();
        testbus::until("the last pick", || {
            taken().last().is_some_and(|p| p == "performance")
        });
        assert_eq!(taken(), ["power-saver", "performance"]);
        assert_eq!(setter.failures(), Vec::<String>::new());
    }
}
