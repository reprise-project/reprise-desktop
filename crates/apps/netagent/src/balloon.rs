//! The balloon an autoconnect gets when it needs a box. NetworkManager's request is handed on at
//! once, as every request the user didn't start is; the balloon says the connection needs a
//! password, and a click on it expects the connection in this session and activates it from this
//! agent. That activation is the user's, so its request boxes here, and the box takes the focus.
//! A connection gets one balloon per [`QUIET`], however often NetworkManager tries it again, and
//! only in the session in front of its seat that someone sees unlocked. A click on one whose
//! connection is up or coming up does nothing.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use reprise_network::rules;
use reprisebus::notify::{self, DEFAULT_ACTION, Event};
use reprisekit::tr;
use zbus::OwnedObjectPath;

use crate::agent::Shared;
use crate::model::{Facts, Refusal};

/// How long after a connection's balloon its next request goes without one.
pub const QUIET: Duration = Duration::from_secs(10 * 60);
/// The most balloons followed at once; past it the oldest is forgotten.
const UP_MAX: usize = 32;
/// The balloon's button, beside a click on the balloon itself.
const CONNECT: &str = "connect";
/// How many offers wait for the balloons' task.
const OFFERS_MAX: usize = 8;

const NM: &str = "org.freedesktop.NetworkManager";
const NM_PATH: &str = "/org/freedesktop/NetworkManager";

/// A connection a balloon is offered for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    pub uuid: String,
    /// NetworkManager's path of the profile, which the click activates.
    pub path: String,
    /// `connection.id`, which the balloon names.
    pub network: String,
    pub icon: &'static str,
    /// What is missing, as [`crate::wifi::what`] names it: "pin", "key" or "password".
    pub secret: &'static str,
}

/// Whether a request refused for `refusal` gets a balloon: an autoconnect NetworkManager lets the
/// agent ask for, in a session someone sees unlocked in front of its seat (`facts`).
pub fn wanted(refusal: Refusal, flags: u32, facts: Option<Facts>) -> bool {
    refusal == Refusal::NotUserRequested
        && flags & rules::ALLOW_INTERACTION != 0
        && facts.is_some_and(|f| f.allow(false).is_ok())
}

/// The balloons shown, and those still up.
#[derive(Debug, Default)]
pub struct Balloons {
    /// When each connection's balloon was last shown, by uuid.
    shown: HashMap<String, Instant>,
    /// The balloons up, by the server's id.
    up: HashMap<u32, (Offer, Instant)>,
}

impl Balloons {
    /// Whether `uuid` gets a balloon at `now`; if so, it counts as shown.
    pub fn offer(&mut self, uuid: &str, now: Instant) -> bool {
        self.shown
            .retain(|_, at| now.saturating_duration_since(*at) < QUIET);
        if self.shown.contains_key(uuid) {
            return false;
        }
        self.shown.insert(uuid.to_owned(), now);
        true
    }

    /// The server showed `offer`'s balloon as `id` at `now`.
    pub fn sent(&mut self, id: u32, offer: Offer, now: Instant) {
        if self.up.len() >= UP_MAX
            && let Some(oldest) = self
                .up
                .iter()
                .min_by_key(|(_, (_, at))| *at)
                .map(|(i, _)| *i)
        {
            self.up.remove(&oldest);
        }
        self.up.insert(id, (offer, now));
    }

    /// What the server's `event` asks of the agent: the connection a click on a balloon is for.
    pub fn event(&mut self, event: Event) -> Option<Offer> {
        match event {
            Event::Invoked { id, key } if key == DEFAULT_ACTION || key == CONNECT => {
                self.up.remove(&id).map(|(o, _)| o)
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

/// Where request handlers offer balloons to [`run`].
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

/// Shows the balloons offered on `session` and, on a click, expects the connection and asks
/// NetworkManager on `system` to activate it. Runs while both the offers and the server's events
/// last.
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
                        balloons.sent(id, o, Instant::now());
                    }
                    Err(e) => log::warn!("{}: no balloon: {e}", o.uuid),
                }
            }
            Next::Event(e) => {
                if let Some(o) = balloons.event(e) {
                    activate(system, expected, kick, &o).await;
                }
            }
            Next::Done => return,
        }
    }
}

async fn show(session: &zbus::Connection, o: &Offer) -> zbus::Result<u32> {
    let summary = tr!(
        "netagent-balloon",
        network = o.network.as_str(),
        secret = o.secret
    );
    let (app, action) = (tr!("netagent-title"), tr!("netagent-balloon-action"));
    let b = notify::Balloon {
        app: &app,
        icon: o.icon,
        summary: &summary,
        body: "",
        // The default action's label stays empty, so a list of the actions shows Connect... once.
        actions: &[(DEFAULT_ACTION, ""), (CONNECT, &action)],
    };
    notify::send(session, &b).await
}

/// Expects `o`'s connection here and activates it, on any device it fits, unless it is up or
/// coming up.
async fn activate(
    system: &zbus::Connection,
    expected: &Shared,
    kick: &async_channel::Sender<()>,
    o: &Offer,
) {
    let Ok(path) = OwnedObjectPath::try_from(o.path.as_str()) else {
        log::warn!("{}: {:?} is no object path", o.uuid, o.path);
        return;
    };
    let up = [crate::agent::ACTIVATING, crate::agent::ACTIVATED];
    if crate::agent::active_uuids(system, &up)
        .await
        .is_some_and(|u| u.contains(&o.uuid))
    {
        log::info!("{}: up already; its balloon does nothing", o.uuid);
        return;
    }
    if !crate::agent::expect(expected, kick, &o.uuid) {
        return;
    }
    let none = OwnedObjectPath::try_from("/").expect("/ is an object path");
    let body = (path, none.clone(), none);
    let call = system.call_method(Some(NM), NM_PATH, Some(NM), "ActivateConnection", &body);
    match call.await {
        Ok(_) => log::info!("{}: activated from its balloon", o.uuid),
        Err(e) => {
            log::warn!("{}: cannot activate it from its balloon: {e}", o.uuid);
            crate::agent::lock(expected).forget(&o.uuid);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::View;
    use reprisebus::testbus::{bus_with_no_services, connect, serve, until};
    use std::sync::{Arc, Mutex};

    const FRONT: Facts = Facts {
        locked: false,
        active: true,
        in_front: true,
        view: None,
    };

    fn offer(uuid: &str) -> Offer {
        Offer {
            uuid: uuid.into(),
            path: "/org/freedesktop/NetworkManager/Settings/3".into(),
            network: "Home".into(),
            icon: "network-wireless",
            secret: "password",
        }
    }

    #[test]
    fn only_an_autoconnect_in_a_session_seen_unlocked_in_front_gets_a_balloon() {
        let ask = rules::ALLOW_INTERACTION;
        let auto = Refusal::NotUserRequested;
        assert!(wanted(auto, ask, Some(FRONT)));
        assert!(!wanted(auto, 0, Some(FRONT)), "a read asks no one");
        assert!(!wanted(
            Refusal::NoInteraction,
            rules::USER_REQUESTED,
            Some(FRONT)
        ));
        assert!(!wanted(auto, ask, None), "the state unknown");
        let behind = Facts {
            in_front: false,
            ..FRONT
        };
        assert!(!wanted(auto, ask, Some(behind)));
        let locked = Facts {
            view: Some(View {
                viewed: true,
                locked: true,
            }),
            ..FRONT
        };
        assert!(!wanted(auto, ask, Some(locked)));
    }

    #[test]
    fn networkmanagers_retries_get_no_second_balloon_until_the_quiet_ends() {
        let mut b = Balloons::default();
        let t0 = Instant::now();
        assert!(b.offer("u-1", t0));
        for s in [0, 1, 30, 299] {
            assert!(
                !b.offer("u-1", t0 + Duration::from_secs(s)),
                "retry at {s} s"
            );
        }
        assert!(b.offer("u-2", t0), "another connection gets its own");
        assert!(b.offer("u-1", t0 + QUIET));
    }

    #[test]
    fn a_click_on_a_balloon_or_its_button_names_its_connection_once() {
        let mut b = Balloons::default();
        let now = Instant::now();
        b.sent(7, offer("u-1"), now);
        b.sent(8, offer("u-2"), now);
        let click = |id, key: &str| Event::Invoked {
            id,
            key: key.into(),
        };
        assert_eq!(b.event(click(9, DEFAULT_ACTION)), None, "not ours");
        assert_eq!(b.event(click(7, "other")), None);
        assert_eq!(b.event(click(7, DEFAULT_ACTION)), Some(offer("u-1")));
        assert_eq!(b.event(click(7, CONNECT)), None, "once");
        assert_eq!(b.event(click(8, CONNECT)), Some(offer("u-2")));
        b.sent(9, offer("u-3"), now);
        assert_eq!(b.event(Event::Closed(9)), None);
        assert_eq!(b.event(click(9, DEFAULT_ACTION)), None, "closed");
        b.sent(10, offer("u-4"), now);
        assert_eq!(b.event(Event::ServerChanged), None);
        assert_eq!(
            b.event(click(10, DEFAULT_ACTION)),
            None,
            "a new server's ids"
        );
    }

    #[test]
    fn the_balloons_followed_are_capped_oldest_first() {
        let mut b = Balloons::default();
        let t0 = Instant::now();
        for i in 0..=UP_MAX as u32 {
            b.sent(
                i,
                offer(&format!("u-{i}")),
                t0 + Duration::from_secs(i.into()),
            );
        }
        let click = |id| Event::Invoked {
            id,
            key: DEFAULT_ACTION.into(),
        };
        assert_eq!(b.event(click(0)), None, "the oldest is forgotten");
        assert!(b.event(click(1)).is_some());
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
        ) -> OwnedObjectPath {
            let paths = [connection, device, specific].map(|p| p.to_string());
            let [c, d, s] = paths;
            self.0.lock().unwrap().push((c, d, s));
            OwnedObjectPath::try_from(ACTIVE).unwrap()
        }

        #[zbus(property)]
        fn active_connections(&self) -> Vec<OwnedObjectPath> {
            vec![OwnedObjectPath::try_from(ACTIVE).unwrap()]
        }
    }

    const ACTIVE: &str = "/org/freedesktop/NetworkManager/ActiveConnection/1";

    /// "u-2", connected.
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
    fn a_click_expects_the_connection_and_activates_it_from_the_agent_unless_it_is_up() {
        let Some(bus) = bus_with_no_services() else {
            return;
        };
        let (shown, activated) = (Shown::default(), Activated::default());
        let (server, _nm, agent) = zbus::block_on(async {
            let server = connect(&bus.1).await;
            serve(
                &server,
                "/org/freedesktop/Notifications",
                Server(shown.clone()),
            )
            .await;
            server
                .request_name("org.freedesktop.Notifications")
                .await
                .unwrap();
            let nm = connect(&bus.1).await;
            serve(&nm, NM_PATH, Manager(activated.clone())).await;
            serve(&nm, ACTIVE, Up).await;
            nm.request_name(NM).await.unwrap();
            (server, nm, connect(&bus.1).await)
        });
        let expected = Shared::default();
        crate::agent::lock(&expected).facts = Some(FRONT);
        let (kick, kicked) = async_channel::bounded(1);
        let (offers, rx) = Offers::channel();
        let (conn, followed) = (agent.clone(), expected.clone());
        std::thread::spawn(move || zbus::block_on(run(&conn, &conn, &followed, &kick, rx)));
        let home = offer("u-1");
        offers.post(home.clone());
        offers.post(home.clone());
        offers.post(Offer {
            uuid: "u-2".into(),
            network: "Cafe".into(),
            ..home.clone()
        });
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
            // Cafe's click is handled first, so Home's activation shows it gave none.
            for id in [42u32, 41] {
                let click = (id, DEFAULT_ACTION);
                let iface = "org.freedesktop.Notifications";
                emitter.emit(iface, "ActionInvoked", &click).await.unwrap();
            }
        });
        until("the activation", || !activated.lock().unwrap().is_empty());
        assert_eq!(activated.lock().unwrap().len(), 1, "Cafe is up already");
        assert_eq!(
            activated.lock().unwrap()[0],
            (
                "/org/freedesktop/NetworkManager/Settings/3".into(),
                "/".into(),
                "/".into()
            )
        );
        assert!(kicked.try_recv().is_ok(), "the active connections are read");
        let mut e = crate::agent::lock(&expected);
        let now = Instant::now();
        assert!(e.expects("u-1", now) && !e.expects("u-2", now));
        let ask = crate::model::Ask {
            id: 1,
            key: crate::model::Key {
                path: home.path,
                setting: "802-11-wireless-security".into(),
            },
            uuid: "u-1".into(),
            network: "Home".into(),
            identity: String::new(),
            asked: crate::need::Asked::One(crate::need::Secret::Psk),
            again: false,
            wps: false,
            wired: false,
            remember: Default::default(),
            expected: e.request("u-1", now),
            at: now,
        };
        assert!(e.tags(&ask, now), "the box that follows takes the focus");
    }
}
