//! power-profiles-daemon over the system bus. The daemon is optional; without it the profiles are empty.

use futures_util::stream::StreamExt;
use reprisekit::tr;
use std::sync::mpsc::{Receiver, Sender};
use std::time::Duration;
use zbus::{Connection, Proxy};

use reprisebus::follow::{self, Feed, Run, follow};
use reprisebus::{Changed, On, PROPERTIES, Props, prop, props};

/// Also the interface at [`PATH`].
const NAME: &str = "org.freedesktop.UPower.PowerProfiles";
const PATH: &str = "/org/freedesktop/UPower/PowerProfiles";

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
fn fold(props: &Props, owner: &str) -> Profiles {
    let available = prop::<Vec<Props>>(props, "Profiles")
        .unwrap_or_default()
        .iter()
        .filter_map(|p| prop(p, "Profile"))
        .collect();
    let active = prop(props, "ActiveProfile").unwrap_or_default();
    Profiles { available, active, owner: owner.into() }
}

async fn all_props(conn: &Connection) -> zbus::Result<Props> {
    props(conn, NAME, PATH, NAME).await
}

async fn run(feed: &mut Feed<Profiles>) -> Run {
    let Ok(conn) = Connection::system().await else {
        return feed.unavailable();
    };
    let Ok(mut store) = all_props(&conn).await else {
        feed.unavailable_because(format_args!(
            "power-profiles-daemon is not answering; no profiles to show"
        ));
        return follow::until_owned(&conn, NAME).await;
    };
    let on = On::signal(PATH, PROPERTIES, "PropertiesChanged");
    let mut signals = reprisebus::signals(&conn, NAME, &[on]).await;
    // Read again after subscribing, so a change in between is not lost.
    if let Ok(all) = all_props(&conn).await {
        store = all;
    }
    let owner = reprisebus::name_owner(&conn, NAME).await.unwrap_or_default();
    feed.send(fold(&store, &owner));
    while let Some(signal) = signals.next().await {
        match signal {
            reprisebus::Signal::Message(m) => match Changed::of(&m) {
                Some(c) if c.gone.is_empty() => store.extend(c.props),
                _ => {
                    if let Ok(all) = all_props(&conn).await {
                        store = all;
                    }
                }
            },
            reprisebus::Signal::OwnerChanged => {
                log::info!("power-profiles-daemon changed hands; reconnecting");
                break;
            }
        }
        feed.send(fold(&store, &owner));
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
        reprisebus::thread::start("reprise-power-profile", move || {
            for first in &waiting {
                let pick = waiting.try_iter().last().unwrap_or(first);
                if let Err((why, state)) = reprisebus::wait(switch(bus(), pick)) {
                    let _ = failed.send(why);
                    let _ = states.send(state);
                    waker.wake();
                }
            }
        });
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
    if all_props(&conn).await.is_err() {
        return Err((tr!("profile-no-answer"), pick.before));
    }
    let value = zbus::Variant::from(pick.profile.as_str());
    let body = (NAME, "ActiveProfile", value);
    let Err(e) = conn.call_method(Some(NAME), PATH, Some(PROPERTIES), "Set", &body).await else {
        return Ok(());
    };
    log::warn!("power-profiles-daemon refused {}: {e}", pick.profile);
    let state = match all_props(&conn).await {
        Ok(all) => {
            let owner = reprisebus::name_owner(&conn, NAME).await;
            fold(&all, &owner.unwrap_or_default())
        }
        Err(_) => pick.before,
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
        reprisebus::thread::start("reprise-power-hold", move || {
            // The proxy keeps the connection, and with it the hold, alive.
            let mut held: Option<(Proxy<'static>, u32)> = None;
            for on in rx {
                held = zbus::block_on(async {
                    match (on, held.take()) {
                        (true, None) => take_hold(zbus::connection::Builder::system()).await,
                        (false, Some((daemon, cookie))) => {
                            if let Err(e) = daemon.call_method("ReleaseProfile", &(cookie,)).await {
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

/// A call past it counts as refused, so the low balloon goes out without power saver.
const HOLD_WAIT: Duration =
    if cfg!(test) { Duration::from_millis(300) } else { Duration::from_secs(3) };

async fn take_hold(bus: zbus::connection::Builder<'_>) -> Option<(Proxy<'static>, u32)> {
    let conn = bus.method_timeout(HOLD_WAIT).build().await.ok()?;
    let daemon: Proxy<'static> = Proxy::new(&conn, NAME, PATH, NAME).await.ok()?;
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
    follow("reprise-power-profiles", tx, move || waker.wake(), |feed| zbus::block_on(run(feed)));
    (rx, setter)
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisebus::testbus;
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};
    use zbus::OwnedVariant;
    use zbus::Variant;

    /// A change waits for `gate` after `asked` names it.
    struct Daemon {
        set: Arc<Mutex<Vec<String>>>,
        asked: Sender<String>,
        gate: Gate,
    }

    type Gate = Arc<futures_util::lock::Mutex<()>>;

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

        async fn hold_profile(&self, _profile: String, _reason: String, _app: String) -> u32 {
            let _open = self.gate.lock().await;
            7
        }
    }

    /// Owns the daemon's name on a bus of its own.
    fn served(
        set: Arc<Mutex<Vec<String>>>,
        asked: Sender<String>,
        gate: Gate,
    ) -> (testbus::Bus, Connection) {
        let bus = testbus::bus_with_no_services();
        let daemon = reprisebus::wait(testbus::connect(&bus.1));
        reprisebus::wait(testbus::serve(&daemon, PATH, Daemon { set, asked, gate }));
        reprisebus::wait(daemon.request_name(NAME)).unwrap();
        (bus, daemon)
    }

    #[test]
    fn a_hold_that_the_daemon_does_not_answer_counts_as_refused() {
        let gate = Gate::default();
        let (bus, _daemon) = served(Arc::default(), std::sync::mpsc::channel().0, gate.clone());
        let address = bus.1.clone();
        let hold = move || {
            let bus = zbus::connection::Builder::address(address.as_str());
            zbus::block_on(take_hold(bus)).map(|(_, cookie)| cookie)
        };
        assert_eq!(hold(), Some(7));
        let _shut = reprisebus::wait(gate.lock());
        let refused = std::thread::spawn(hold);
        testbus::until("the limit of the call", || refused.is_finished());
        assert_eq!(refused.join().unwrap(), None);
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
            ("Profiles".to_string(), Variant::from(list).try_to_owned().unwrap()),
            (
                "ActiveProfile".to_string(),
                Variant::from(active.to_string()).try_to_owned().unwrap(),
            ),
        ])
    }

    #[test]
    fn fold_lists_the_profiles_in_the_daemons_order() {
        let p = fold(&props(&["power-saver", "balanced", "performance"], "balanced"), "");
        assert_eq!(p.available, ["power-saver", "balanced", "performance"]);
        assert_eq!(p.active, "balanced");
    }

    #[test]
    fn fold_lists_only_what_the_daemon_offers() {
        let p = fold(&props(&["power-saver", "balanced"], "power-saver"), "");
        assert_eq!(p.available, ["power-saver", "balanced"]);
        assert_eq!(p.active, "power-saver");
        assert_eq!(fold(&HashMap::new(), ""), Profiles::default(), "no daemon, no profiles");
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
        let (set, gate) = (Arc::<Mutex<Vec<String>>>::default(), Gate::default());
        let (asked, asks) = std::sync::mpsc::channel();
        let (bus, _daemon) = served(Arc::clone(&set), asked, gate.clone());
        let me = reprisebus::wait(testbus::connect(&bus.1));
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
        testbus::until("the last pick", || taken().last().is_some_and(|p| p == "performance"));
        assert_eq!(taken(), ["power-saver", "performance"]);
        assert_eq!(setter.failures(), Vec::<String>::new());
    }
}
