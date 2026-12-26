//! The balloon an autoconnect gets when it needs a box. NetworkManager's request is handed on at
//! once; a click on the balloon expects the connection in this session and activates it, so the
//! request that follows is the user's and its box takes the focus. A connection gets one balloon
//! per [`QUIET`], and only in the session in front of its seat that someone sees unlocked.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use reprise_network::rules;
use reprisebus::notify::{self, DEFAULT_ACTION, Event};
use reprisekit::tr;
use zbus::OwnedObjectPath;

use crate::agent::Shared;
use crate::model::{Facts, Refusal};

pub const QUIET: Duration = Duration::from_secs(10 * 60);
const CONNECT: &str = "connect";
const OFFERS_MAX: usize = 8;

const NM: &str = "org.freedesktop.NetworkManager";
const NM_PATH: &str = "/org/freedesktop/NetworkManager";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    pub uuid: String,
    /// As the boxes name it ([`crate::agent::network_name`]).
    pub network: String,
    pub icon: &'static str,
    /// What is missing, as [`crate::wifi::what`] names it: "pin", "key" or "password".
    pub secret: &'static str,
}

/// Only an autoconnect NetworkManager lets the agent ask for, in a session someone sees unlocked in
/// front of its seat.
pub fn wanted(refusal: Refusal, flags: u32, facts: Option<Facts>) -> bool {
    refusal == Refusal::NotUserRequested
        && flags & rules::ALLOW_INTERACTION != 0
        && facts.is_some_and(|f| f.allow(false).is_ok())
}

#[derive(Debug, Default)]
pub struct Balloons {
    /// When each connection's balloon was last shown, by uuid.
    shown: HashMap<String, Instant>,
    /// The balloons up, by the server's id.
    up: HashMap<u32, Offer>,
}

impl Balloons {
    /// When true, it counts as shown.
    pub fn offer(&mut self, uuid: &str, now: Instant) -> bool {
        self.shown.retain(|_, at| now.saturating_duration_since(*at) < QUIET);
        if self.shown.contains_key(uuid) {
            return false;
        }
        self.shown.insert(uuid.to_owned(), now);
        true
    }

    pub fn sent(&mut self, id: u32, offer: Offer) {
        self.up.insert(id, offer);
    }

    /// The connection a click on a balloon is for.
    pub fn event(&mut self, event: Event) -> Option<Offer> {
        match event {
            Event::Invoked { id, key } if key == DEFAULT_ACTION || key == CONNECT => {
                self.up.remove(&id)
            }
            Event::Invoked { .. } | Event::Token { .. } => None,
            Event::Closed(id) => {
                self.up.remove(&id);
                None
            }
            Event::ServerChanged => {
                self.up.clear();
                None
            }
        }
    }
}

#[derive(Clone)]
pub struct Offers(async_channel::Sender<Offer>);

impl Offers {
    pub fn channel() -> (Offers, async_channel::Receiver<Offer>) {
        let (tx, rx) = async_channel::bounded(OFFERS_MAX);
        (Offers(tx), rx)
    }

    /// Offers `offer`; dropped when [`run`] is behind or gone.
    pub fn post(&self, offer: Offer) {
        let _ = self.0.try_send(offer);
    }
}

/// Runs while both the offers and the server's events last.
pub async fn run(
    session: &zbus::Connection,
    system: &zbus::Connection,
    expected: &Shared,
    kick: &async_channel::Sender<()>,
    offers: async_channel::Receiver<Offer>,
) {
    enum Next {
        Offer(Offer),
        Event(Event),
        Done,
    }
    // Subscribed before the first balloon, so no click on it is missed.
    let mut events = notify::events(session).await;
    let mut balloons = Balloons::default();
    loop {
        let offer = async { offers.recv().await.map_or(Next::Done, Next::Offer) };
        let event = async { events.next().await.map_or(Next::Done, Next::Event) };
        match futures_lite::future::or(offer, event).await {
            Next::Offer(o) => {
                if !balloons.offer(&o.uuid, Instant::now()) {
                    log::info!("{}: its balloon was shown lately", o.uuid);
                    continue;
                }
                match show(session, &o).await {
                    Ok(id) => {
                        log::info!("{}: balloon {id}", o.uuid);
                        balloons.sent(id, o);
                    }
                    Err(e) => log::warn!("{}: no balloon: {e}", o.uuid),
                }
            }
            Next::Event(e) => {
                if let Some(o) = balloons.event(e)
                    && let Err(e) = activate(system, expected, kick, &o.uuid).await
                {
                    log::warn!("{}: cannot activate it from its balloon: {e}", o.uuid);
                    reprisebus::mutex::lock(expected).forget(&o.uuid);
                    if let Err(e) = show_failed(session, &o).await {
                        log::warn!("{}: no balloon for the failure: {e}", o.uuid);
                    }
                }
            }
            Next::Done => return,
        }
    }
}

async fn show(session: &zbus::Connection, o: &Offer) -> zbus::Result<u32> {
    let summary = tr!("netagent-balloon", network = o.network.as_str(), secret = o.secret);
    let (app, action) = (tr!("netagent-title"), tr!("netagent-balloon-action"));
    let b = notify::Balloon {
        app: &app,
        icon: o.icon,
        summary: &summary,
        body: "",
        // The default action's label stays empty, so a list of the actions shows Connect... once.
        actions: &[(DEFAULT_ACTION, ""), (CONNECT, &action)],
        ..Default::default()
    };
    notify::send(session, &b).await
}

async fn show_failed(session: &zbus::Connection, o: &Offer) -> zbus::Result<u32> {
    let summary = tr!("netagent-balloon-failed", network = o.network.as_str());
    let app = tr!("netagent-title");
    let b = notify::Balloon { app: &app, icon: o.icon, summary: &summary, ..Default::default() };
    notify::send(session, &b).await
}

/// On any device it fits, unless it is up or coming up.
async fn activate(
    system: &zbus::Connection,
    expected: &Shared,
    kick: &async_channel::Sender<()>,
    uuid: &str,
) -> zbus::Result<()> {
    let up = [crate::agent::ACTIVATING, crate::agent::ACTIVATED];
    if crate::agent::active_uuids(system, &up).await.is_some_and(|u| u.contains(uuid)) {
        log::info!("{uuid}: up already; its balloon does nothing");
        return Ok(());
    }
    let path = crate::agent::profile_path(system, uuid).await?;
    if !crate::agent::expect(expected, kick, uuid) {
        return Ok(());
    }
    let none = OwnedObjectPath::try_from("/").expect("/ is an object path");
    let body = (path, none.clone(), none);
    system.call_method(Some(NM), NM_PATH, Some(NM), "ActivateConnection", &body).await?;
    log::info!("{uuid}: activated from its balloon");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisebus::testbus::{bus_with_no_services, connect, serve, until};
    use std::sync::{Arc, Mutex};

    fn offer(uuid: &str) -> Offer {
        Offer {
            uuid: uuid.into(),
            network: "Home".into(),
            icon: "network-wireless",
            secret: "password",
        }
    }

    #[test]
    fn only_an_autoconnect_in_a_session_seen_unlocked_in_front_gets_a_balloon() {
        let ask = rules::ALLOW_INTERACTION;
        let auto = Refusal::NotUserRequested;
        assert!(wanted(auto, ask, Some(Facts::FRONT)));
        assert!(!wanted(auto, 0, Some(Facts::FRONT)), "a read asks no one");
        assert!(!wanted(Refusal::NoInteraction, rules::USER_REQUESTED, Some(Facts::FRONT)));
        assert!(!wanted(auto, ask, None), "the state unknown");
        let behind = Facts::BEHIND;
        assert!(!wanted(auto, ask, Some(behind)));
        let locked = Facts::LOCKED;
        assert!(!wanted(auto, ask, Some(locked)));
    }

    #[test]
    fn networkmanagers_retries_get_no_second_balloon_until_the_quiet_ends() {
        let mut b = Balloons::default();
        let t0 = Instant::now();
        assert!(b.offer("u-1", t0));
        for s in [0, 1, 30, 299] {
            assert!(!b.offer("u-1", t0 + Duration::from_secs(s)), "retry at {s} s");
        }
        assert!(b.offer("u-2", t0), "another connection gets its own");
        assert!(b.offer("u-1", t0 + QUIET));
    }

    #[test]
    fn a_click_on_a_balloon_or_its_button_names_its_connection_once() {
        let mut b = Balloons::default();
        b.sent(7, offer("u-1"));
        b.sent(8, offer("u-2"));
        let click = |id, key: &str| Event::Invoked { id, key: key.into() };
        assert_eq!(b.event(click(9, DEFAULT_ACTION)), None, "not ours");
        assert_eq!(b.event(click(7, "other")), None);
        assert_eq!(b.event(click(7, DEFAULT_ACTION)), Some(offer("u-1")));
        assert_eq!(b.event(click(7, CONNECT)), None, "once");
        assert_eq!(b.event(click(8, CONNECT)), Some(offer("u-2")));
        b.sent(9, offer("u-3"));
        assert_eq!(b.event(Event::Closed(9)), None);
        assert_eq!(b.event(click(9, DEFAULT_ACTION)), None, "closed");
        b.sent(10, offer("u-4"));
        assert_eq!(b.event(Event::ServerChanged), None);
        assert_eq!(b.event(click(10, DEFAULT_ACTION)), None, "a new server's ids");
    }

    type Shown = Arc<Mutex<Vec<String>>>;

    struct Server(Shown);

    #[zbus::interface(name = "org.freedesktop.Notifications")]
    impl Server {
        #[allow(clippy::too_many_arguments)]
        fn notify(
            &self,
            _app: String,
            _replaces: u32,
            _icon: String,
            summary: String,
            _body: String,
            _actions: Vec<String>,
            _hints: HashMap<String, zbus::OwnedVariant>,
            _timeout: i32,
        ) -> u32 {
            let mut shown = self.0.lock().unwrap();
            shown.push(summary);
            40 + shown.len() as u32
        }
    }

    type Activated = Arc<Mutex<Vec<(String, String, String)>>>;

    struct Manager(Activated);

    #[zbus::interface(name = "org.freedesktop.NetworkManager")]
    impl Manager {
        fn activate_connection(
            &self,
            connection: OwnedObjectPath,
            device: OwnedObjectPath,
            specific: OwnedObjectPath,
        ) -> zbus::fdo::Result<OwnedObjectPath> {
            let paths = [connection, device, specific].map(|p| p.to_string());
            let [c, d, s] = paths;
            if c != HOME {
                return Err(zbus::fdo::Error::Failed("no suitable device".into()));
            }
            self.0.lock().unwrap().push((c, d, s));
            Ok(OwnedObjectPath::try_from(ACTIVE).unwrap())
        }

        #[zbus(property)]
        fn active_connections(&self) -> Vec<OwnedObjectPath> {
            vec![OwnedObjectPath::try_from(ACTIVE).unwrap()]
        }
    }

    const HOME: &str = "/org/freedesktop/NetworkManager/Settings/9";

    struct Profiles;

    #[zbus::interface(name = "org.freedesktop.NetworkManager.Settings")]
    impl Profiles {
        fn get_connection_by_uuid(&self, uuid: &str) -> zbus::fdo::Result<OwnedObjectPath> {
            let path = match uuid {
                "u-1" => HOME,
                "u-4" => "/org/freedesktop/NetworkManager/Settings/2",
                _ => return Err(zbus::fdo::Error::Failed("no such profile".into())),
            };
            Ok(OwnedObjectPath::try_from(path).unwrap())
        }
    }

    const ACTIVE: &str = "/org/freedesktop/NetworkManager/ActiveConnection/1";

    struct Up;

    #[zbus::interface(name = "org.freedesktop.NetworkManager.Connection.Active")]
    impl Up {
        #[zbus(property)]
        fn state(&self) -> u32 {
            crate::agent::ACTIVATED
        }

        #[zbus(property)]
        fn uuid(&self) -> String {
            "u-2".into()
        }
    }

    #[test]
    fn a_click_activates_the_connection_unless_it_is_up_and_tells_when_it_cannot() {
        let bus = bus_with_no_services();
        let (shown, activated) = (Shown::default(), Activated::default());
        let (server, _nm, agent) = zbus::block_on(async {
            let server = connect(&bus.1).await;
            serve(&server, "/org/freedesktop/Notifications", Server(shown.clone())).await;
            server.request_name("org.freedesktop.Notifications").await.unwrap();
            let nm = connect(&bus.1).await;
            serve(&nm, NM_PATH, Manager(activated.clone())).await;
            serve(&nm, ACTIVE, Up).await;
            serve(&nm, "/org/freedesktop/NetworkManager/Settings", Profiles).await;
            nm.request_name(NM).await.unwrap();
            (server, nm, connect(&bus.1).await)
        });
        let expected = Shared::default();
        reprisebus::mutex::lock(&expected).facts = Some(Facts::FRONT);
        let (kick, kicked) = async_channel::bounded(1);
        let (offers, rx) = Offers::channel();
        let (conn, followed) = (agent.clone(), expected.clone());
        std::thread::spawn(move || zbus::block_on(run(&conn, &conn, &followed, &kick, rx)));
        let home = offer("u-1");
        offers.post(home.clone());
        offers.post(home.clone());
        offers.post(Offer { uuid: "u-2".into(), network: "Cafe".into(), ..home.clone() });
        offers.post(Offer {
            uuid: "u-3".into(),
            network: "Dial".into(),
            secret: "pin",
            ..home.clone()
        });
        offers.post(Offer {
            uuid: "u-4".into(),
            network: "Lab".into(),
            secret: "key",
            ..home.clone()
        });
        until("four balloons", || shown.lock().unwrap().len() == 4);
        assert_eq!(
            *shown.lock().unwrap(),
            [
                "Home needs a password to connect.",
                "Cafe needs a password to connect.",
                "Dial needs a PIN to connect.",
                "Lab needs a network key to connect."
            ],
            "NetworkManager's retry got no second balloon"
        );
        let to = agent.unique_name().unwrap().to_string();
        zbus::block_on(async {
            let emitter =
                zbus::object_server::SignalEmitter::new(&server, "/org/freedesktop/Notifications")
                    .unwrap()
                    .set_destination(zbus::names::BusName::try_from(to).unwrap());
            // Clicks are handled in turn, so the last one's balloon shows that Cafe's gave none.
            for id in [42u32, 41, 43, 44] {
                let click = (id, DEFAULT_ACTION);
                let iface = "org.freedesktop.Notifications";
                emitter.emit(iface, "ActionInvoked", &click).await.unwrap();
            }
        });
        until("two failures", || shown.lock().unwrap().len() == 6);
        assert_eq!(
            shown.lock().unwrap()[4..],
            ["Dial", "Lab"].map(|n| {
                format!("Reprise could not connect to {n}. Open Network Connections to try again.")
            }),
            "Dial's profile is gone, and NetworkManager refuses Lab's"
        );
        let homes = [(HOME.to_owned(), "/".to_owned(), "/".to_owned())];
        assert_eq!(*activated.lock().unwrap(), homes, "Cafe is up already");
        assert!(kicked.try_recv().is_ok(), "the active connections are read");
        let mut e = reprisebus::mutex::lock(&expected);
        let now = Instant::now();
        assert!(e.expects("u-1", now) && !e.expects("u-2", now) && !e.expects("u-4", now));
        let ask = crate::model::Ask {
            expected: e.request("u-1", now),
            at: now,
            ..crate::model::tests::ask(1, HOME)
        };
        assert!(e.tags(&ask, now), "the box that follows takes the focus");
    }
}
