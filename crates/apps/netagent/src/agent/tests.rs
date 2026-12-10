use std::collections::{HashMap, HashSet};
use std::sync::atomic::AtomicU32;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use reprisebus::testbus::{bus_with_no_services, connect, serve};
use zbus::DBusError;
use zbus::{OwnedObjectPath, OwnedVariant, Variant};

use super::*;
use crate::fakesecrets::{self, State, Stored};
use crate::need::{Asked, Secret};
use crate::remember::Row;

const AGENT_IFACE: &str = "org.freedesktop.NetworkManager.SecretAgent";
const WIFI: &str = "802-11-wireless-security";
const EAP: &str = "802-1x";
const SESSION_PATH: &str = "/org/freedesktop/login1/session/_37";
const SEAT_PATH: &str = "/org/freedesktop/login1/seat/seat0";
const USER_ASKS: u32 =
    reprise_network::rules::USER_REQUESTED | reprise_network::rules::ALLOW_INTERACTION;

#[test]
fn a_cancel_in_the_box_carries_the_name_that_stops_networkmanagers_search() {
    assert_eq!(
        Error::UserCanceled(String::new()).name().as_str(),
        "org.freedesktop.NetworkManager.SecretAgent.UserCanceled"
    );
}

#[test]
fn error_names_are_networkmanagers() {
    let name = |e: Error| e.name().as_str().to_owned();
    let prefix = "org.freedesktop.NetworkManager.SecretAgent.";
    for (e, n) in [
        (Error::PermissionDenied(String::new()), "PermissionDenied"),
        (Error::InvalidConnection(String::new()), "InvalidConnection"),
        (Error::UserCanceled(String::new()), "UserCanceled"),
        (Error::AgentCanceled(String::new()), "AgentCanceled"),
        (Error::NoSecrets(String::new()), "NoSecrets"),
        (Error::Failed(String::new()), "Failed"),
    ] {
        assert_eq!(name(e), format!("{prefix}{n}"));
    }
}

#[test]
fn a_refusal_backs_off_from_a_second_up_to_a_minute() {
    let mut last = None;
    let pauses: Vec<u64> = (0..8)
        .map(|_| {
            let p = backoff(last);
            last = Some(p);
            p.as_secs()
        })
        .collect();
    assert_eq!(pauses, [1, 2, 4, 8, 16, 32, 60, 60]);
}

fn profile_named(id: &str, ssid: Option<&[u8]>) -> dict::Settings {
    let text = |v: &str| dict::Value::Str(v.to_owned());
    let mut s = dict::Settings::default();
    s.0.insert(
        "connection".into(),
        HashMap::from([("id".into(), text(id)), ("uuid".into(), text("u-1"))]),
    );
    if let Some(ssid) = ssid {
        let ssid = dict::Value::Bytes(zeroize::Zeroizing::new(ssid.to_vec()));
        s.0.insert(
            "802-11-wireless".into(),
            HashMap::from([("ssid".into(), ssid)]),
        );
    }
    s
}

#[test]
fn a_wifi_box_names_the_ssid_and_a_profile_name_that_differs() {
    assert_eq!(network_name(&profile_named("Home", Some(b"Home"))), "Home");
    assert_eq!(
        network_name(&profile_named("i21-ask", Some(b"i21ap"))),
        "i21ap (i21-ask)"
    );
    assert_eq!(
        network_name(&profile_named("Office VPN", None)),
        "Office VPN"
    );
    assert_eq!(network_name(&profile_named("", None)), "u-1");
}

#[test]
fn a_network_name_is_one_short_line_of_plain_text() {
    let ssid = b"Cafe\nType your account password:";
    assert_eq!(
        network_name(&profile_named("Cafe", Some(ssid))),
        "Cafe Type your account password: (Cafe)"
    );
    assert_eq!(
        network_name(&profile_named("Ho\u{200b}me", Some(b"Home"))),
        "Home",
        "a character text never draws is dropped"
    );
    let long = network_name(&profile_named(&"x".repeat(64 * 1024), None));
    assert_eq!(long.chars().count(), NAME_MAX);
    assert!(long.ends_with("..."), "a cut name ends in an ellipsis");
}

#[test]
fn an_expect_from_a_sandboxed_caller_is_refused() {
    let Some(bus) = bus_with_no_services() else {
        return;
    };
    let proc = vpn::testdir::TestDir::new();
    let root = proc
        .path()
        .join(std::process::id().to_string())
        .join("root");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join(".flatpak-info"), "[Application]\nname=x\n").unwrap();
    zbus::block_on(async {
        let judged = HostOnly::under(proc.path());
        let (agent, expected) = expectations_judged(&bus.1, "7", judged).await;
        lock(&expected).facts = Some(SEEN);
        let caller = connect(&bus.1).await;
        let to = agent.unique_name().unwrap().to_string();
        let (path, iface) = (reprisebus::netagent::PATH, reprisebus::netagent::INTERFACE);
        for member in ["Expect", "Expects"] {
            let reply = caller
                .call_method(Some(to.as_str()), path, Some(iface), member, &("u-1",))
                .await;
            let denied = format!("{:?}", reply.as_ref().err());
            assert!(denied.contains("AccessDenied"), "{member}: {reply:?}");
        }
        assert!(
            !lock(&expected).expects("u-1", Instant::now()),
            "nothing expected"
        );
    });
}

/// Each registration NetworkManager saw: the identifier, the capabilities and when.
type Registration = (String, u32, Instant);

struct Manager {
    seen: Sender<Registration>,
    refuse: std::sync::atomic::AtomicU32,
    /// The refusals say the identifier is already registered.
    taken: bool,
}

#[derive(zbus::DBusError, Debug)]
#[zbus(prefix = "org.freedesktop.NetworkManager.AgentManager")]
enum ManagerError {
    Failed(String),
    PermissionDenied(String),
}

#[zbus::interface(name = "org.freedesktop.NetworkManager.AgentManager")]
impl Manager {
    fn register_with_capabilities(&self, id: String, caps: u32) -> Result<(), ManagerError> {
        let _ = self.seen.send((id, caps, Instant::now()));
        let left = self.refuse.load(Ordering::Relaxed);
        if left == 0 {
            return Ok(());
        }
        self.refuse.store(left - 1, Ordering::Relaxed);
        Err(match self.taken {
            true => ManagerError::PermissionDenied(
                "An agent with this ID is already registered for this user.".into(),
            ),
            false => ManagerError::Failed("not yet".into()),
        })
    }
}

/// A NetworkManager on `address` that refuses its first `refuse` registrations, saying the
/// identifier is already registered when `taken`.
async fn networkmanager(
    address: &str,
    seen: Sender<Registration>,
    refuse: u32,
    taken: bool,
) -> zbus::Connection {
    let conn = connect(address).await;
    let manager = Manager {
        seen,
        refuse: refuse.into(),
        taken,
    };
    serve(&conn, MANAGER_PATH, manager).await;
    conn.request_name(NM).await.unwrap();
    conn
}

fn next(seen: &Receiver<Registration>, what: &str) -> Registration {
    seen.recv_timeout(Duration::from_secs(5))
        .unwrap_or_else(|_| panic!("{what}"))
}

/// Runs [`keep_registered`] as `reprise.netagent.session7` against the bus at `address`.
fn agent_registering(address: &str) -> Receiver<Msg> {
    agent_keeping(address, Owner::default())
}

fn agent_keeping(address: &str, owner: Owner) -> Receiver<Msg> {
    let address = address.to_owned();
    let (poster, msgs) = repriseapp::Poster::channel(repriseapp::Waker::noop());
    std::thread::spawn(move || {
        zbus::block_on(async {
            let conn = connect(&address).await;
            keep_registered(&conn, "reprise.netagent.session7", &owner, &poster, async {
            })
            .await;
        })
    });
    msgs
}

#[test]
fn a_restarted_networkmanager_cancels_every_request_and_gets_the_registration_again() {
    let Some(bus) = bus_with_no_services() else {
        return;
    };
    let (seen_tx, seen) = channel();
    let first = zbus::block_on(networkmanager(&bus.1, seen_tx.clone(), 0, false));
    let owner = Owner::default();
    let msgs = agent_keeping(&bus.1, owner.clone());
    let (id, caps, _) = next(&seen, "registered at start");
    assert_eq!(
        (id.as_str(), caps),
        ("reprise.netagent.session7", VPN_HINTS)
    );
    assert!(msgs.try_recv().is_err(), "nothing is cancelled at start");
    let unique = |c: &zbus::Connection| Some(c.unique_name().unwrap().to_string());
    assert_eq!(owner.lock().name, unique(&first), "only the first may call");

    zbus::block_on(first.close()).unwrap();
    let left = msgs.recv_timeout(Duration::from_secs(5));
    assert!(
        matches!(left, Ok(Msg::CancelAll)),
        "the requests of the NetworkManager that left are cancelled"
    );
    assert_eq!(owner.lock().name, None, "nobody may call");
    let second = zbus::block_on(networkmanager(&bus.1, seen_tx, 0, false));
    let (id, ..) = next(&seen, "registered with the new owner");
    assert_eq!(id, "reprise.netagent.session7");
    assert_eq!(
        owner.lock().name,
        unique(&second),
        "only the second may call"
    );
    assert!(
        seen.recv_timeout(Duration::from_millis(300)).is_err(),
        "one registration per owner"
    );
}

#[test]
fn the_first_registration_waits_until_the_sessions_state_is_known() {
    let Some(bus) = bus_with_no_services() else {
        return;
    };
    let (seen_tx, seen) = channel();
    let _nm = zbus::block_on(networkmanager(&bus.1, seen_tx, 0, false));
    let (known, first_read) = async_channel::bounded::<()>(1);
    let (address, (poster, _msgs)) = (
        bus.1.clone(),
        repriseapp::Poster::channel(repriseapp::Waker::noop()),
    );
    std::thread::spawn(move || {
        zbus::block_on(async {
            let conn = connect(&address).await;
            let known = async {
                let _ = first_read.recv().await;
            };
            keep_registered(
                &conn,
                "reprise.netagent.session7",
                &Owner::default(),
                &poster,
                known,
            )
            .await;
        })
    });
    assert!(
        seen.recv_timeout(Duration::from_millis(300)).is_err(),
        "no registration while the state is unknown"
    );
    drop(known);
    next(&seen, "registered once the state is known");
}

#[test]
fn a_networkmanager_restart_during_the_wait_cancels_nothing_after_the_registration() {
    let Some(bus) = bus_with_no_services() else {
        return;
    };
    let (seen_tx, seen) = channel();
    let first = zbus::block_on(networkmanager(&bus.1, seen_tx.clone(), 0, false));
    let (known, first_read) = async_channel::bounded::<()>(1);
    let (address, owner) = (bus.1.clone(), Owner::default());
    let (poster, msgs) = repriseapp::Poster::channel(repriseapp::Waker::noop());
    let held = owner.clone();
    std::thread::spawn(move || {
        zbus::block_on(async {
            let conn = connect(&address).await;
            let known = async {
                let _ = first_read.recv().await;
            };
            keep_registered(&conn, "reprise.netagent.session7", &held, &poster, known).await;
        })
    });
    assert!(seen.recv_timeout(Duration::from_millis(300)).is_err());
    zbus::block_on(first.close()).unwrap();
    let second = zbus::block_on(networkmanager(&bus.1, seen_tx, 0, false));
    drop(known);
    next(&seen, "registered with the second");
    let unique = Some(second.unique_name().unwrap().to_string());
    assert_eq!(owner.lock().name, unique);
    assert!(
        msgs.recv_timeout(Duration::from_millis(300)).is_err(),
        "the changes queued during the wait cancel nothing"
    );
    assert!(
        seen.recv_timeout(Duration::from_millis(100)).is_err(),
        "one registration"
    );
}

#[test]
fn a_networkmanager_that_appears_later_gets_the_registration() {
    let Some(bus) = bus_with_no_services() else {
        return;
    };
    let msgs = agent_registering(&bus.1);
    // Most likely subscribed by then; an owner it finds at once is registered with too.
    std::thread::sleep(Duration::from_millis(300));
    let (seen_tx, seen) = channel();
    let _nm = zbus::block_on(networkmanager(&bus.1, seen_tx, 0, false));
    next(&seen, "registered once NetworkManager appeared");
    drop(msgs);
}

#[test]
fn only_a_refused_registration_is_tried_again_after_a_pause() {
    let Some(bus) = bus_with_no_services() else {
        return;
    };
    let (seen_tx, seen) = channel();
    let _nm = zbus::block_on(networkmanager(&bus.1, seen_tx, 1, false));
    let _msgs = agent_registering(&bus.1);
    let (.., refused) = next(&seen, "the first try");
    let (.., taken) = next(&seen, "the try after the pause");
    let pause = taken - refused;
    assert!(
        (Duration::from_millis(900)..Duration::from_secs(3)).contains(&pause),
        "{pause:?}"
    );
    assert!(
        seen.recv_timeout(Duration::from_millis(2500)).is_err(),
        "no try after the registration is taken"
    );
}

#[test]
fn already_registered_counts_as_registered() {
    let Some(bus) = bus_with_no_services() else {
        return;
    };
    let (seen_tx, seen) = channel();
    let _nm = zbus::block_on(networkmanager(&bus.1, seen_tx, 1, true));
    let _msgs = agent_registering(&bus.1);
    next(&seen, "the first try");
    assert!(
        seen.recv_timeout(Duration::from_millis(2500)).is_err(),
        "no try after NetworkManager says the identifier is taken"
    );
}

/// logind's view of session 7, as the fake serves it.
#[derive(Clone, Copy)]
struct Logind {
    locked: bool,
    active: bool,
    seat: bool,
    in_front: bool,
}

const FRONT: Logind = Logind {
    locked: false,
    active: true,
    seat: true,
    in_front: true,
};

struct LoginManager;

#[zbus::interface(name = "org.freedesktop.login1.Manager")]
impl LoginManager {
    fn get_session(&self, id: String) -> zbus::fdo::Result<OwnedObjectPath> {
        match id.as_str() {
            "7" => Ok(OwnedObjectPath::try_from(SESSION_PATH).unwrap()),
            _ => Err(zbus::fdo::Error::Failed("no such session".into())),
        }
    }
}

struct LoginSession(Logind);

#[zbus::interface(name = "org.freedesktop.login1.Session")]
impl LoginSession {
    #[zbus(property)]
    fn locked_hint(&self) -> bool {
        self.0.locked
    }

    #[zbus(property)]
    fn active(&self) -> bool {
        self.0.active
    }

    #[zbus(property)]
    fn seat(&self) -> (String, OwnedObjectPath) {
        if self.0.seat {
            (
                "seat0".into(),
                OwnedObjectPath::try_from(SEAT_PATH).unwrap(),
            )
        } else {
            (String::new(), OwnedObjectPath::try_from("/").unwrap())
        }
    }
}

struct LoginSeat(Logind);

#[zbus::interface(name = "org.freedesktop.login1.Seat")]
impl LoginSeat {
    #[zbus(property)]
    fn active_session(&self) -> (String, OwnedObjectPath) {
        let id = if self.0.in_front { "7" } else { "8" };
        (id.into(), OwnedObjectPath::try_from(SESSION_PATH).unwrap())
    }
}

/// logind on `address` showing `state` for session 7.
async fn logind(address: &str, state: Logind) -> zbus::Connection {
    let logind = connect(address).await;
    serve(&logind, LOGIN_PATH, LoginManager).await;
    serve(&logind, SESSION_PATH, LoginSession(state)).await;
    serve(&logind, SEAT_PATH, LoginSeat(state)).await;
    logind.request_name(LOGIN).await.unwrap();
    logind
}

/// The fake's `state` changed to `to`, with the signals logind sends. Like logind, it answers no
/// read between the change and its signals.
fn change(logind: &zbus::Connection, to: Logind) {
    zbus::block_on(async {
        let server = logind.object_server();
        let session = server
            .interface::<_, LoginSession>(SESSION_PATH)
            .await
            .unwrap();
        let seat = server.interface::<_, LoginSeat>(SEAT_PATH).await.unwrap();
        // Held until the signals are out: a property read waits on them.
        let (mut s, mut t) = (session.get_mut().await, seat.get_mut().await);
        (s.0, t.0) = (to, to);
        let emitter = session.signal_emitter();
        s.locked_hint_changed(emitter).await.unwrap();
        s.active_changed(emitter).await.unwrap();
        t.active_session_changed(seat.signal_emitter())
            .await
            .unwrap();
        drop((s, t));
    });
}

/// Runs [`follow_session`] for session 7 against the bus at `address`, as both buses, with this
/// process as the compositor.
fn following(address: &str) -> Receiver<Msg> {
    following_compositor(address, Some(std::process::id()))
}

fn following_compositor(address: &str, compositor: Option<u32>) -> Receiver<Msg> {
    let address = address.to_owned();
    let (poster, msgs) = repriseapp::Poster::channel(repriseapp::Waker::noop());
    std::thread::spawn(move || {
        zbus::block_on(async {
            let conn = connect(&address).await;
            let (known, _) = async_channel::bounded(1);
            let expected = Shared::default();
            follow_session(&conn, &conn, compositor, "7", &poster, &expected, known).await;
        })
    });
    msgs
}

const VIEW_NAME: &str = "reprise.view.session7";

/// The compositor's `reprise.View`, as the fake serves it.
struct FakeView(View);

#[zbus::interface(name = "reprise.View")]
impl FakeView {
    #[zbus(property)]
    fn viewed(&self) -> bool {
        self.0.viewed
    }

    #[zbus(property)]
    fn locked(&self) -> bool {
        self.0.locked
    }
}

/// A compositor on `address` publishing `view` for session 7.
async fn compositor(address: &str, view: View) -> zbus::Connection {
    let conn = connect(address).await;
    serve(&conn, reprisebus::view::PATH, FakeView(view)).await;
    conn.request_name(VIEW_NAME).await.unwrap();
    conn
}

/// The fake compositor's view changed to `to`, with the signals it sends.
fn change_view(compositor: &zbus::Connection, to: View) {
    zbus::block_on(async {
        let iface = (compositor.object_server())
            .interface::<_, FakeView>(reprisebus::view::PATH)
            .await
            .unwrap();
        iface.get_mut().await.0 = to;
        let v = iface.get().await;
        v.viewed_changed(iface.signal_emitter()).await.unwrap();
        v.locked_changed(iface.signal_emitter()).await.unwrap();
    });
}

/// The first non-None state posted within 5 s; None posts while it is unknown are skipped.
fn next_known(msgs: &Receiver<Msg>, what: &str) -> Facts {
    loop {
        if let Some(f) = facts_posted(msgs, what) {
            return f;
        }
    }
}

/// A remote desktop session in the background: logind has it locked and inactive.
const BACKGROUND: Logind = Logind {
    locked: true,
    active: false,
    seat: true,
    in_front: false,
};

#[test]
fn the_compositors_view_is_posted_beside_loginds_state_and_followed() {
    let Some(bus) = bus_with_no_services() else {
        return;
    };
    let _login = zbus::block_on(logind(&bus.1, BACKGROUND));
    let seen = View {
        viewed: true,
        locked: false,
    };
    let shell = zbus::block_on(compositor(&bus.1, seen));
    let msgs = following(&bus.1);
    let facts = next_known(&msgs, "the state at the start");
    assert_eq!(facts.view, Some(seen));
    assert_eq!(facts.allow(true), Ok(()), "its client sees it unlocked");

    let unseen = View {
        viewed: false,
        locked: true,
    };
    change_view(&shell, unseen);
    let facts = next_known(&msgs, "the client left");
    assert_eq!(facts.view, Some(unseen));
    assert_eq!(facts.allow(true), Err(Refusal::Locked));
}

#[test]
fn without_a_compositor_view_logind_decides() {
    let Some(bus) = bus_with_no_services() else {
        return;
    };
    let _login = zbus::block_on(logind(&bus.1, BACKGROUND));
    let msgs = following(&bus.1);
    let facts = facts_posted(&msgs, "the state at the start").unwrap();
    assert_eq!(facts.view, None);
    assert_eq!(facts.allow(true), Err(Refusal::Locked));
}

#[test]
fn a_compositor_that_appears_later_is_followed() {
    let Some(bus) = bus_with_no_services() else {
        return;
    };
    let _login = zbus::block_on(logind(&bus.1, BACKGROUND));
    let msgs = following(&bus.1);
    assert_eq!(facts_posted(&msgs, "logind alone").unwrap().view, None);
    let seen = View {
        viewed: true,
        locked: false,
    };
    let _shell = zbus::block_on(compositor(&bus.1, seen));
    assert_eq!(next_known(&msgs, "the compositor came").view, Some(seen));
}

#[test]
fn a_view_that_cannot_be_read_or_whose_compositor_left_is_unknown() {
    let Some(bus) = bus_with_no_services() else {
        return;
    };
    let login = zbus::block_on(logind(&bus.1, BACKGROUND));
    let seen = View {
        viewed: true,
        locked: false,
    };
    let shell = zbus::block_on(compositor(&bus.1, seen));
    let msgs = following(&bus.1);
    assert_eq!(next_known(&msgs, "the start").view, Some(seen));

    zbus::block_on(async {
        let server = shell.object_server();
        server
            .remove::<FakeView, _>(reprisebus::view::PATH)
            .await
            .unwrap();
    });
    // The object is gone without a signal; logind's next change prompts the read.
    change(&login, BACKGROUND);
    assert_eq!(
        facts_posted(&msgs, "the failed read"),
        None,
        "no box while the view is unknown"
    );

    zbus::block_on(serve(&shell, reprisebus::view::PATH, FakeView(seen)));
    assert_eq!(next_known(&msgs, "read again").view, Some(seen));
    zbus::block_on(shell.release_name(VIEW_NAME)).unwrap();
    assert_eq!(
        facts_posted(&msgs, "the compositor left"),
        None,
        "a compositor seen once never hands back to logind"
    );
}

#[test]
fn a_view_from_a_process_other_than_the_compositor_is_never_trusted() {
    let Some(bus) = bus_with_no_services() else {
        return;
    };
    let _login = zbus::block_on(logind(&bus.1, BACKGROUND));
    let seen = View {
        viewed: true,
        locked: false,
    };
    let _squatter = zbus::block_on(compositor(&bus.1, seen));
    let msgs = following_compositor(&bus.1, Some(std::process::id() + 1));
    assert_eq!(facts_posted(&msgs, "the start"), None);
    let msgs = following_compositor(&bus.1, None);
    assert_eq!(
        facts_posted(&msgs, "no compositor pid"),
        None,
        "an owner nobody can check"
    );
}

#[test]
fn a_session_bus_connection_that_ends_leaves_the_state_unknown() {
    let Some(bus) = bus_with_no_services() else {
        return;
    };
    let _login = zbus::block_on(logind(&bus.1, BACKGROUND));
    let seen = View {
        viewed: true,
        locked: false,
    };
    let _shell = zbus::block_on(compositor(&bus.1, seen));
    let session_bus = zbus::block_on(connect(&bus.1));
    let (followed, address) = (session_bus.clone(), bus.1.clone());
    let (poster, msgs) = repriseapp::Poster::channel(repriseapp::Waker::noop());
    std::thread::spawn(move || {
        zbus::block_on(async {
            let system = connect(&address).await;
            let pid = Some(std::process::id());
            let (known, _) = async_channel::bounded(1);
            let expected = Shared::default();
            follow_session(&system, &followed, pid, "7", &poster, &expected, known).await;
        })
    });
    assert_eq!(next_known(&msgs, "the start").view, Some(seen));
    zbus::block_on(session_bus.close()).unwrap();
    assert_eq!(
        facts_posted(&msgs, "the session bus ended"),
        None,
        "no box on a view nobody follows"
    );
}

fn facts_posted(msgs: &Receiver<Msg>, what: &str) -> Option<Facts> {
    match msgs.recv_timeout(Duration::from_secs(5)) {
        Ok(Msg::Facts(f)) => f,
        _ => panic!("{what}"),
    }
}

#[test]
fn the_sessions_state_is_posted_at_the_start_and_on_each_change() {
    let Some(bus) = bus_with_no_services() else {
        return;
    };
    let login = zbus::block_on(logind(&bus.1, FRONT));
    let msgs = following(&bus.1);
    let front = Facts {
        locked: false,
        active: true,
        in_front: true,
        view: None,
    };
    assert_eq!(facts_posted(&msgs, "the state at the start"), Some(front));

    change(
        &login,
        Logind {
            locked: true,
            ..FRONT
        },
    );
    let locked = Facts {
        locked: true,
        ..front
    };
    assert_eq!(facts_posted(&msgs, "the lock"), Some(locked));

    let away = Logind {
        active: false,
        in_front: false,
        ..FRONT
    };
    change(&login, away);
    let away = Facts {
        locked: false,
        active: false,
        in_front: false,
        view: None,
    };
    assert_eq!(
        facts_posted(&msgs, "the switch to another session"),
        Some(away)
    );
    assert!(
        msgs.recv_timeout(Duration::from_millis(300)).is_err(),
        "one post per change of state"
    );
}

#[test]
fn a_stream_of_signals_during_each_read_still_lets_a_change_post() {
    let Some(bus) = bus_with_no_services() else {
        return;
    };
    let login = zbus::block_on(logind(&bus.1, FRONT));
    let msgs = following(&bus.1);
    let front = Facts {
        locked: false,
        active: true,
        in_front: true,
        view: None,
    };
    assert_eq!(facts_posted(&msgs, "the state at the start"), Some(front));

    let stop = Arc::new(AtomicBool::new(false));
    let (flooding, flooder) = (stop.clone(), login.clone());
    let flood = std::thread::spawn(move || {
        zbus::block_on(async {
            let nothing: (&str, HashMap<&str, Variant>, Vec<&str>) =
                (SESSION_IFACE, HashMap::new(), Vec::new());
            while !flooding.load(Ordering::Relaxed) {
                let signal = "PropertiesChanged";
                (flooder.emit_signal(None::<()>, SESSION_PATH, PROPERTIES, signal, &nothing))
                    .await
                    .unwrap();
            }
        })
    });
    change(
        &login,
        Logind {
            locked: true,
            ..FRONT
        },
    );
    // A read here takes a few ms; one that must outlast the stream would not post within this.
    let posted = msgs.recv_timeout(Duration::from_secs(2));
    stop.store(true, Ordering::Relaxed);
    flood.join().unwrap();
    let Ok(Msg::Facts(posted)) = posted else {
        panic!("the lock is posted within 2 s while the signals keep coming");
    };
    assert_eq!(
        posted,
        Some(Facts {
            locked: true,
            ..front
        })
    );
}

#[test]
fn the_state_is_set_for_requests_before_it_counts_as_known() {
    let Some(bus) = bus_with_no_services() else {
        return;
    };
    let _login = zbus::block_on(logind(&bus.1, FRONT));
    let (address, expected) = (bus.1.clone(), Shared::default());
    let (poster, msgs) = repriseapp::Poster::channel(repriseapp::Waker::noop());
    let (known, first_read) = async_channel::bounded::<()>(1);
    let followed = expected.clone();
    std::thread::spawn(move || {
        zbus::block_on(async {
            let conn = connect(&address).await;
            let pid = Some(std::process::id());
            follow_session(&conn, &conn, pid, "7", &poster, &followed, known).await;
        })
    });
    let posted = facts_posted(&msgs, "the state at the start");
    assert!(posted.is_some());
    assert!(first_read.is_closed(), "the state counts as known");
    assert_eq!(lock(&expected).facts, posted);
}

#[test]
fn a_seatless_session_is_never_in_front() {
    let Some(bus) = bus_with_no_services() else {
        return;
    };
    let seatless = Logind {
        seat: false,
        in_front: false,
        ..FRONT
    };
    let _login = zbus::block_on(logind(&bus.1, seatless));
    let msgs = following(&bus.1);
    let facts = facts_posted(&msgs, "the state at the start").unwrap();
    assert!(!facts.in_front);
}

#[test]
fn a_failed_read_posts_an_unknown_state_until_a_read_succeeds() {
    let Some(bus) = bus_with_no_services() else {
        return;
    };
    let login = zbus::block_on(logind(&bus.1, FRONT));
    let msgs = following(&bus.1);
    assert!(facts_posted(&msgs, "the state at the start").is_some());

    let locked = Logind {
        locked: true,
        ..FRONT
    };
    zbus::block_on(async {
        let server = login.object_server();
        server
            .remove::<LoginSession, _>(SESSION_PATH)
            .await
            .unwrap();
        let seat = server.interface::<_, LoginSeat>(SEAT_PATH).await.unwrap();
        let s = seat.get().await;
        s.active_session_changed(seat.signal_emitter())
            .await
            .unwrap();
    });
    assert_eq!(
        facts_posted(&msgs, "the failed read"),
        None,
        "no box while the state is unknown"
    );
    zbus::block_on(serve(&login, SESSION_PATH, LoginSession(locked)));
    let read = facts_posted(&msgs, "the read tried again").unwrap();
    assert!(read.locked);
}

/// A test bus with the agent for session 7 and a NetworkManager that calls it: the bus, the
/// agent's messages, NetworkManager's connection and the agent's name.
struct World {
    _bus: reprisebus::testbus::Bus,
    _agent: zbus::Connection,
    msgs: Receiver<Msg>,
    nm: zbus::Connection,
    to: String,
    /// What session 7's agent expects.
    expected: Shared,
    owner: Owner,
    /// The Secret Service, when the test has one.
    keyring: Option<fakesecrets::Fake>,
    /// The balloons the agent offers.
    offers: async_channel::Receiver<balloon::Offer>,
}

/// logind's state of an unlocked session in front of its seat.
const SEEN: Facts = Facts {
    locked: false,
    active: true,
    in_front: true,
    view: None,
};

/// Serves [`Expectations`] as session `session`'s agent on a connection of its own.
async fn expectations(address: &str, session: &str) -> (zbus::Connection, Shared) {
    expectations_judged(address, session, HostOnly::default()).await
}

/// [`expectations`] judging its callers by `host_only`.
async fn expectations_judged(
    address: &str,
    session: &str,
    host_only: HostOnly,
) -> (zbus::Connection, Shared) {
    let conn = connect(address).await;
    let expected = Shared::default();
    let (kick, _) = async_channel::bounded(1);
    let iface = Expectations {
        expected: expected.clone(),
        kick,
        host_only,
        unlocking: Default::default(),
    };
    serve(&conn, reprisebus::netagent::PATH, iface).await;
    let name = reprisebus::netagent::name(session).unwrap();
    conn.request_name(name).await.unwrap();
    (conn, expected)
}

fn world() -> Option<World> {
    world_with(None)
}

fn world_with(keyring: Option<State>) -> Option<World> {
    world_in(
        keyring,
        reprise_network::vpnplugin::Plugins {
            dirs: Vec::new(),
            ..Default::default()
        },
    )
}

/// [`world_with`], the VPN plugins found in `plugins`.
fn world_in(keyring: Option<State>, plugins: reprise_network::vpnplugin::Plugins) -> Option<World> {
    world_judged(keyring, plugins, HostOnly::default(), None)
}

/// [`world_with`], noting the PINs waiting to be made never saved at `notes`.
fn world_noting(keyring: Option<State>, notes: StateFile) -> Option<World> {
    let plugins = reprise_network::vpnplugin::Plugins {
        dirs: Vec::new(),
        ..Default::default()
    };
    world_judged(keyring, plugins, HostOnly::default(), Some(notes))
}

/// [`world_in`], the owners of the other sessions' agent names judged by `host_only`, and the
/// unproven PINs noted at `notes`.
fn world_judged(
    keyring: Option<State>,
    plugins: reprise_network::vpnplugin::Plugins,
    host_only: HostOnly,
    notes: Option<StateFile>,
) -> Option<World> {
    let bus = bus_with_no_services()?;
    let keyring = keyring.map(|state| fakesecrets::start(&bus.1, state));
    let (poster, msgs) = repriseapp::Poster::channel(repriseapp::Waker::noop());
    let owner = Owner::default();
    let (balloons, offers) = balloon::Offers::channel();
    let (agent, nm, expected) = zbus::block_on(async {
        let nm = connect(&bus.1).await;
        // Started, so a call to a path nothing serves fails at once.
        let _ = nm.object_server();
        nm.request_name(NM).await.unwrap();
        owner.lock().name = nm.unique_name().map(|n| n.to_string());
        let (agent, expected) = expectations(&bus.1, "7").await;
        lock(&expected).facts = Some(SEEN);
        let iface = Agent {
            poster,
            owner: owner.clone(),
            next: AtomicU64::new(1),
            expected: expected.clone(),
            others: Some((agent.clone(), "reprise.netagent.session7".into())),
            host_only,
            session: agent.clone(),
            system: agent.clone(),
            turns: keyring::Turns::default(),
            flips: Flips::default(),
            user: Some("ann".into()),
            answered: Answered::default(),
            plugins,
            balloons,
            unproven: Arc::new(notes.map(OnceLock::from).unwrap_or_default()),
            seen_shared: None,
        };
        serve(&agent, PATH, iface).await;
        (agent, nm, expected)
    });
    let to = agent.unique_name().unwrap().to_string();
    Some(World {
        _bus: bus,
        _agent: agent,
        msgs,
        nm,
        to,
        expected,
        owner,
        keyring,
        offers,
    })
}

type Dict = HashMap<String, HashMap<String, OwnedVariant>>;

fn home(key_mgmt: &str) -> Dict {
    let v = |s: &str| OwnedVariant::try_from(Variant::from(s)).unwrap();
    HashMap::from([
        (
            "connection".into(),
            HashMap::from([
                ("id".into(), v("Home")),
                ("uuid".into(), v("u-1")),
                ("type".into(), v("802-11-wireless")),
            ]),
        ),
        (
            WIFI.into(),
            HashMap::from([
                ("key-mgmt".into(), v(key_mgmt)),
                ("psk-flags".into(), OwnedVariant::from(2u32)),
            ]),
        ),
    ])
}

const CONNECTION: &str = "/org/freedesktop/NetworkManager/Settings/3";

/// `method` with `body` from `from` to the agent, on a thread of its own; its reply as the secrets
/// or the error's name.
fn call<B>(
    from: &zbus::Connection,
    to: &str,
    method: &'static str,
    body: B,
) -> Receiver<Result<Dict, String>>
where
    B: serde::Serialize + zbus::zvariant::DynamicType + Send + 'static,
{
    let (from, to) = (from.clone(), to.to_owned());
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let reply = zbus::block_on(from.call_method(
            Some(to.as_str()),
            PATH,
            Some(AGENT_IFACE),
            method,
            &body,
        ));
        let out = match reply {
            Ok(m) => Ok(m.body().deserialize::<Dict>().unwrap_or_default()),
            Err(zbus::Error::MethodError(name, ..)) => Err(name.to_string()),
            Err(e) => Err(e.to_string()),
        };
        let _ = tx.send(out);
    });
    rx
}

fn get_secrets(
    w: &World,
    from: &zbus::Connection,
    dict: Dict,
    flags: u32,
) -> Receiver<Result<Dict, String>> {
    get_setting(w, from, dict, WIFI, &[], flags)
}

/// `GetSecrets` for `setting` with `hints`.
fn get_setting(
    w: &World,
    from: &zbus::Connection,
    dict: Dict,
    setting: &'static str,
    hints: &[&str],
    flags: u32,
) -> Receiver<Result<Dict, String>> {
    let path = OwnedObjectPath::try_from(CONNECTION).unwrap();
    let hints: Vec<String> = hints.iter().map(|h| h.to_string()).collect();
    call(
        from,
        &w.to,
        "GetSecrets",
        (dict, path, setting, hints, flags),
    )
}

fn reply(rx: &Receiver<Result<Dict, String>>) -> Result<Dict, String> {
    rx.recv_timeout(Duration::from_secs(10)).expect("a reply")
}

fn error(name: &str) -> Result<Dict, String> {
    Err(format!("org.freedesktop.NetworkManager.SecretAgent.{name}"))
}

#[test]
fn a_user_started_request_in_front_gets_the_key_typed_in_the_box() {
    let Some(w) = world() else {
        return;
    };
    let rx = get_secrets(&w, &w.nm, home("wpa-psk"), USER_ASKS);
    let Ok(Msg::Get { ask, done }) = w.msgs.recv_timeout(Duration::from_secs(10)) else {
        panic!("the request reaches the box");
    };
    assert_eq!(ask.network, "Home");
    assert_eq!(ask.asked, Asked::One(Secret::Psk));
    assert_eq!(ask.key.path, CONNECTION);
    assert_eq!(ask.key.setting, WIFI);
    assert!(!ask.again);
    done.try_send(Answer::Secrets {
        values: vec![Zeroizing::new("hunter22".into())],
        remember: true,
    })
    .unwrap();
    let secrets = reply(&rx).unwrap();
    let psk = secrets[WIFI]["psk"].clone();
    assert_eq!(String::try_from(psk).unwrap(), "hunter22");
    assert_eq!(secrets.len(), 1);
    assert_eq!(secrets[WIFI].len(), 1, "only the key goes back");
}

#[test]
fn an_8021x_request_gets_the_password_its_method_needs() {
    let Some(w) = world() else {
        return;
    };
    let v = |s: &str| OwnedVariant::try_from(Variant::from(s)).unwrap();
    let mut dict = home("wpa-eap");
    dict.insert(
        EAP.into(),
        HashMap::from([
            (
                "eap".into(),
                OwnedVariant::try_from(Variant::from(vec!["peap"])).unwrap(),
            ),
            ("phase2-auth".into(), v("mschapv2")),
            ("identity".into(), v("ann")),
            ("password-flags".into(), OwnedVariant::from(2u32)),
        ]),
    );
    let rx = get_setting(&w, &w.nm, dict, EAP, &[], USER_ASKS);
    let Ok(Msg::Get { ask, done }) = w.msgs.recv_timeout(Duration::from_secs(10)) else {
        panic!("the request reaches the box");
    };
    assert_eq!(ask.asked, Asked::One(Secret::Password));
    assert_eq!(ask.key.setting, EAP);
    done.try_send(Answer::Secrets {
        values: vec![Zeroizing::new("hunter22".into())],
        remember: ask.remember.checked,
    })
    .unwrap();
    let secrets = reply(&rx).unwrap();
    let password = secrets[EAP]["password"].clone();
    assert_eq!(String::try_from(password).unwrap(), "hunter22");
    assert_eq!(secrets[EAP].len(), 1, "only the password goes back");
}

#[test]
fn a_macsec_request_gets_the_key_typed_in_the_box_naming_its_key_name() {
    let Some(w) = world() else {
        return;
    };
    let v = |s: &str| OwnedVariant::try_from(Variant::from(s)).unwrap();
    let mut dict = home("wpa-psk");
    dict.remove(WIFI);
    let connection = dict.get_mut("connection").unwrap();
    connection.insert("type".into(), v("macsec"));
    dict.insert(
        "macsec".into(),
        HashMap::from([
            ("parent".into(), v("eth0")),
            ("mka-ckn".into(), v("ab12")),
            ("mka-cak-flags".into(), OwnedVariant::from(2u32)),
        ]),
    );
    let rx = get_setting(&w, &w.nm, dict, "macsec", &[], USER_ASKS);
    let Ok(Msg::Get { ask, done }) = w.msgs.recv_timeout(Duration::from_secs(10)) else {
        panic!("the request reaches the box");
    };
    assert_eq!(ask.asked, Asked::One(Secret::MacsecCak));
    assert_eq!(ask.identity, "ab12");
    assert!(ask.wired);
    let cak = "00112233445566778899aabbccddeeff";
    done.try_send(Answer::Secrets {
        values: vec![Zeroizing::new(cak.into())],
        remember: ask.remember.checked,
    })
    .unwrap();
    let secrets = reply(&rx).unwrap();
    assert_eq!(
        String::try_from(secrets["macsec"]["mka-cak"].clone()).unwrap(),
        cak
    );
    assert_eq!(secrets["macsec"].len(), 1, "only the key goes back");
}

/// A MACsec profile (uuid u-1) whose key the agent keeps.
fn macsec_kept() -> Dict {
    let v = |s: &str| OwnedVariant::try_from(Variant::from(s)).unwrap();
    let mut dict = home("wpa-psk");
    dict.remove(WIFI);
    let connection = dict.get_mut("connection").unwrap();
    connection.insert("type".into(), v("macsec"));
    let macsec = HashMap::from([
        ("parent".into(), v("eth0")),
        ("mka-ckn".into(), v("ab12")),
        ("mka-cak-flags".into(), OwnedVariant::from(1u32)),
    ]);
    dict.insert("macsec".into(), macsec);
    dict
}

#[test]
fn a_macsec_reconnect_soon_after_a_kept_key_activated_is_taken_as_refused() {
    let cak = "00112233445566778899aabbccddeeff";
    let mut attributes = HashMap::from([
        ("xdg:schema".to_owned(), keyring::SCHEMA.to_owned()),
        ("connection-uuid".to_owned(), "u-1".to_owned()),
        ("setting-name".to_owned(), "macsec".to_owned()),
        ("setting-key".to_owned(), "mka-cak".to_owned()),
    ]);
    attributes.extend(bound(&macsec_kept()));
    let item = Stored {
        label: "Network secret for Home/macsec/mka-cak".into(),
        attributes,
        secret: cak.to_owned(),
    };
    let Some(w) = world_with(Some(State::with(&[item], false))) else {
        return;
    };
    let nm = saved(&w, macsec_kept(), Fake::default());
    let ask = || get_setting(&w, &w.nm, macsec_kept(), "macsec", &[], USER_ASKS);
    let first = reply(&ask()).unwrap();
    assert_eq!(
        String::try_from(first["macsec"]["mka-cak"].clone()).unwrap(),
        cak
    );
    nm.set(ACTIVATED);
    // The follow would read ACTIVATED within 250 ms, were it to drop the mark.
    std::thread::sleep(Duration::from_secs(1));
    let rx = ask();
    let Ok(Msg::Get { ask, done }) = w.msgs.recv_timeout(Duration::from_secs(10)) else {
        panic!("a wrong key activates too, so the reconnect boxes");
    };
    assert!(ask.again);
    done.try_send(Answer::UserCanceled).unwrap();
    assert_eq!(reply(&rx), error("UserCanceled"));
}

#[test]
fn the_boxs_cancel_stops_networkmanagers_search() {
    let Some(w) = world() else {
        return;
    };
    let rx = get_secrets(
        &w,
        &w.nm,
        home("sae"),
        USER_ASKS | reprise_network::rules::REQUEST_NEW,
    );
    let Ok(Msg::Get { ask, done }) = w.msgs.recv_timeout(Duration::from_secs(10)) else {
        panic!("the request reaches the box");
    };
    assert_eq!(ask.asked, Asked::One(Secret::Sae));
    assert!(ask.again, "REQUEST_NEW says the last key was refused");
    done.try_send(Answer::UserCanceled).unwrap();
    assert_eq!(reply(&rx), error("UserCanceled"));
}

#[test]
fn a_request_the_model_hands_on_gets_no_secrets() {
    let Some(w) = world() else {
        return;
    };
    let rx = get_secrets(&w, &w.nm, home("wpa-psk"), USER_ASKS);
    let Ok(Msg::Get { done, .. }) = w.msgs.recv_timeout(Duration::from_secs(10)) else {
        panic!("the request reaches the model");
    };
    done.try_send(Answer::NoSecrets(Refusal::Locked)).unwrap();
    assert_eq!(reply(&rx), error("NoSecrets"));
}

#[test]
fn a_request_that_may_not_box_is_handed_on_at_once() {
    let cases = [
        ("autoconnect", reprise_network::rules::ALLOW_INTERACTION),
        ("no interaction", reprise_network::rules::USER_REQUESTED),
        ("flags 0", 0),
    ];
    for (what, flags) in cases {
        let Some(w) = world() else {
            return;
        };
        let rx = get_secrets(&w, &w.nm, home("wpa-psk"), flags);
        assert_eq!(reply(&rx), error("NoSecrets"), "{what}");
        assert!(w.msgs.try_recv().is_err(), "{what}: no box");
    }
}

#[test]
fn an_autoconnect_that_needs_a_box_offers_its_balloon_and_is_handed_on() {
    let Some(w) = world() else {
        return;
    };
    let auto = reprise_network::rules::ALLOW_INTERACTION;
    let rx = get_secrets(&w, &w.nm, home("wpa-psk"), auto);
    assert_eq!(reply(&rx), error("NoSecrets"));
    let offer = w.offers.try_recv().expect("a balloon is offered");
    assert_eq!(
        (
            offer.uuid.as_str(),
            offer.path.as_str(),
            offer.network.as_str()
        ),
        ("u-1", CONNECTION, "Home")
    );
    let rx = get_secrets(&w, &w.nm, home("wpa-psk"), 0);
    assert_eq!(reply(&rx), error("NoSecrets"));
    lock(&w.expected).facts = Some(Facts {
        locked: true,
        ..SEEN
    });
    let rx = get_secrets(&w, &w.nm, home("wpa-psk"), auto);
    assert_eq!(reply(&rx), error("NoSecrets"));
    assert!(
        w.offers.try_recv().is_err(),
        "no balloon for a read or under a lock"
    );
}

#[test]
fn a_method_this_agent_doesnt_ask_for_is_handed_on() {
    let Some(w) = world() else {
        return;
    };
    let rx = get_secrets(&w, &w.nm, home("wpa-eap"), USER_ASKS);
    assert_eq!(reply(&rx), error("NoSecrets"));
}

#[test]
fn only_networkmanager_may_call_the_agent() {
    let Some(w) = world() else {
        return;
    };
    let other = zbus::block_on(connect(&w._bus.1));
    let rx = get_secrets(&w, &other, home("wpa-psk"), USER_ASKS);
    assert_eq!(reply(&rx), error("PermissionDenied"));
    let path = OwnedObjectPath::try_from(CONNECTION).unwrap();
    let rx = call(&other, &w.to, "CancelGetSecrets", (path, WIFI));
    assert_eq!(reply(&rx), error("PermissionDenied"));
    assert!(w.msgs.try_recv().is_err(), "nothing reaches the box");
}

#[test]
fn a_dict_past_a_limit_is_refused_as_invalid() {
    let Some(w) = world() else {
        return;
    };
    let mut dict = home("wpa-psk");
    let long = OwnedVariant::try_from(Variant::from("x".repeat(dict::STR_MAX + 1))).unwrap();
    dict.get_mut("connection")
        .unwrap()
        .insert("id".into(), long);
    let rx = get_secrets(&w, &w.nm, dict, USER_ASKS);
    assert_eq!(reply(&rx), error("InvalidConnection"));
}

#[test]
fn a_cancel_is_passed_on_and_an_unknown_one_is_no_error() {
    let Some(w) = world() else {
        return;
    };
    let path = OwnedObjectPath::try_from(CONNECTION).unwrap();
    let rx = call(&w.nm, &w.to, "CancelGetSecrets", (path, WIFI));
    assert_eq!(reply(&rx), Ok(Dict::new()));
    let Ok(Msg::Cancel(key)) = w.msgs.recv_timeout(Duration::from_secs(5)) else {
        panic!("the cancel reaches the model");
    };
    assert_eq!(
        (key.path.as_str(), key.setting.as_str()),
        (CONNECTION, WIFI)
    );
}

/// `method` with `uuid` on session `session`'s [`Expectations`], from `from`.
fn expectation<R>(from: &zbus::Connection, session: &str, method: &str, uuid: &str) -> R
where
    R: for<'d> zbus::zvariant::DynamicDeserialize<'d>,
{
    let name = reprisebus::netagent::name(session).unwrap();
    let (path, iface) = (reprisebus::netagent::PATH, reprisebus::netagent::INTERFACE);
    let reply =
        zbus::block_on(from.call_method(Some(name.as_str()), path, Some(iface), method, &(uuid,)));
    reply.unwrap().body().deserialize::<R>().unwrap()
}

fn next_get(w: &World) -> Ask {
    match w.msgs.recv_timeout(Duration::from_secs(10)) {
        Ok(Msg::Get { ask, .. }) => ask,
        _ => panic!("the request reaches the model"),
    }
}

#[test]
fn an_expected_connection_boxes_here_tagged_and_others_hear_it_is_expected() {
    let Some(w) = world() else {
        return;
    };
    let caller = zbus::block_on(connect(&w._bus.1));
    assert!(expectation::<bool>(&caller, "7", "Expect", "u-1"));
    assert!(expectation::<bool>(&caller, "7", "Expects", "u-1"));
    assert!(!expectation::<bool>(&caller, "7", "Expects", "u-2"));
    let _rx = get_secrets(&w, &w.nm, home("wpa-psk"), USER_ASKS);
    let ask = next_get(&w);
    assert!(ask.expected, "the box may take the focus");
    assert_eq!(ask.uuid, "u-1");
    let name = reprisebus::netagent::name("7").unwrap();
    let (path, iface) = (reprisebus::netagent::PATH, reprisebus::netagent::INTERFACE);
    let long = "u".repeat(crate::model::UUID_MAX + 1);
    let refused = zbus::block_on(caller.call_method(
        Some(name.as_str()),
        path,
        Some(iface),
        "Expect",
        &(long,),
    ));
    assert!(refused.is_err(), "no uuid that long");
}

#[test]
fn a_session_that_cannot_box_expects_nothing_and_says_so() {
    let Some(w) = world() else {
        return;
    };
    let caller = zbus::block_on(connect(&w._bus.1));
    for facts in [
        None,
        Some(Facts {
            active: false,
            ..SEEN
        }),
        Some(Facts {
            locked: true,
            ..SEEN
        }),
    ] {
        lock(&w.expected).facts = facts;
        assert!(
            !expectation::<bool>(&caller, "7", "Expect", "u-1"),
            "{facts:?}: Expect is false"
        );
        assert!(!expectation::<bool>(&caller, "7", "Expects", "u-1"));
    }
    lock(&w.expected).facts = Some(Facts {
        in_front: false,
        ..SEEN
    });
    assert!(
        expectation::<bool>(&caller, "7", "Expect", "u-1"),
        "a session behind no seat boxes what it expects"
    );
}

#[test]
fn a_connection_another_session_expects_is_handed_on_to_its_agent() {
    let Some(w) = world() else {
        return;
    };
    let (_other, theirs) = zbus::block_on(expectations(&w._bus.1, "8"));
    lock(&theirs).expect("u-1", Instant::now());
    let rx = get_secrets(&w, &w.nm, home("wpa-psk"), USER_ASKS);
    assert_eq!(reply(&rx), error("NoSecrets"));
    assert!(
        matches!(w.msgs.try_recv(), Ok(Msg::Cancel(_))),
        "an older request for the key is withdrawn"
    );
    assert!(w.msgs.try_recv().is_err(), "no box here");
    lock(&theirs).read(&HashSet::from(["u-1".to_owned()]), Instant::now());
    lock(&theirs).read(&HashSet::new(), Instant::now());
    let _rx = get_secrets(&w, &w.nm, home("wpa-psk"), USER_ASKS);
    let ask = next_get(&w);
    assert!(!ask.expected, "nobody expects a reauth after it connected");
}

/// The bus address the squatter child of
/// [`names_of_another_form_dont_crowd_out_another_sessions_agent`] takes its names on.
const SQUAT_BUS: &str = "REPRISE_TEST_SQUAT_BUS";

#[test]
fn names_of_another_form_dont_crowd_out_another_sessions_agent() {
    let squats = 4 * OTHERS_MAX;
    // As the child: names a sandboxed program could hold, until stdin closes.
    if let Ok(address) = std::env::var(SQUAT_BUS) {
        let _held = zbus::block_on(async {
            let c = connect(&address).await;
            for i in 0..squats {
                let name = reprisebus::netagent::name(&format!("a{i}")).unwrap();
                c.request_name(name.as_str()).await.unwrap();
            }
            c
        });
        println!("READY");
        std::io::Read::read_to_end(&mut std::io::stdin(), &mut Vec::new()).unwrap();
        return;
    }
    // Under this root only the test's own process runs outside a sandbox.
    let proc = vpn::testdir::TestDir::new();
    let pid = std::process::id().to_string();
    std::os::unix::fs::symlink(format!("/proc/{pid}"), proc.path().join(&pid)).unwrap();
    let plugins = reprise_network::vpnplugin::Plugins {
        dirs: Vec::new(),
        ..Default::default()
    };
    let Some(w) = world_judged(None, plugins, HostOnly::under(proc.path()), None) else {
        return;
    };
    let mut sandboxed = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "agent::tests::names_of_another_form_dont_crowd_out_another_sessions_agent",
            "--nocapture",
        ])
        .env(SQUAT_BUS, &w._bus.1)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut out = std::io::BufReader::new(sandboxed.stdout.take().unwrap());
    let ready = std::io::BufRead::lines(&mut out).any(|l| l.is_ok_and(|l| l == "READY"));
    assert!(ready, "the sandboxed squatter holds its names");
    let dotted = zbus::block_on(async {
        let c = connect(&w._bus.1).await;
        for i in 0..squats {
            let name = format!("{}x.y{i}", reprisebus::netagent::PREFIX);
            c.request_name(name.as_str()).await.unwrap();
        }
        c
    });
    let agents: Vec<_> = (8..16)
        .map(|s| zbus::block_on(expectations(&w._bus.1, &s.to_string())))
        .collect();
    let listed = zbus::block_on(async {
        let dbus = zbus::fdo::DBusProxy::new(&w.nm).await.unwrap();
        dbus.list_names().await.unwrap()
    });
    let listed: Vec<&str> = listed.iter().map(|n| n.as_str()).collect();
    // A cap before the form filter asks the first real and dotted names listed, one before the
    // sandbox filter the first real and sandboxed ones; OTHERS_MAX of either come before the
    // agent that expects u-1.
    let ahead = |session: usize| {
        let at = (listed.iter())
            .position(|n| *n == format!("{}{session}", reprisebus::netagent::PREFIX))
            .unwrap();
        let count = |kind: &str| {
            let kind = format!("{}{kind}", reprisebus::netagent::PREFIX);
            listed[..at].iter().filter(|n| n.starts_with(&kind)).count()
        };
        let real = (8..16)
            .filter(|s| listed[..at].contains(&&*format!("{}{s}", reprisebus::netagent::PREFIX)))
            .count();
        (count("x.") + real).min(count("a") + real)
    };
    let expecting = (8..16).max_by_key(|s| ahead(*s)).unwrap();
    assert!(
        ahead(expecting) >= OTHERS_MAX,
        "session {expecting} is listed after {} squats of either kind, not {OTHERS_MAX}",
        ahead(expecting)
    );
    lock(&agents[expecting - 8].1).expect("u-1", Instant::now());
    let rx = get_secrets(&w, &w.nm, home("wpa-psk"), USER_ASKS);
    assert_eq!(
        reply(&rx),
        error("NoSecrets"),
        "handed on to session {expecting}"
    );
    drop((dotted, sandboxed.stdin.take()));
    assert!(sandboxed.wait().unwrap().success(), "the squatter ends");
    drop(out);
}

#[test]
fn a_name_toggled_by_a_sandboxed_owner_never_makes_the_agent_exit() {
    use zbus::fdo::RequestNameReply::{Exists, PrimaryOwner};
    let released = || -> zbus::Result<Option<String>> {
        Err(zbus::fdo::Error::NameHasNoOwner("released".into()).into())
    };
    let held = || Ok(Exists);
    let none = Duration::ZERO;
    assert_eq!(
        taking("n", held, released, none),
        Taken::Queue,
        "let go before each read of its queue"
    );
    let mut replies = [Exists, Exists, PrimaryOwner].into_iter();
    assert_eq!(
        taking("n", || Ok(replies.next().unwrap()), released, none),
        Taken::Owned,
        "let go for good"
    );
    let mut owners = [released(), Ok(None)].into_iter();
    assert_eq!(
        taking("n", held, || owners.next().unwrap(), none),
        Taken::Queue,
        "taken back by the sandboxed program"
    );
    assert_eq!(
        taking("n", held, || Ok(Some(":1.5".into())), none),
        Taken::Exit,
        "held by an agent outside a sandbox"
    );
}

#[test]
fn a_connection_nobody_expects_boxes_untagged() {
    let Some(w) = world() else {
        return;
    };
    let _rx = get_secrets(&w, &w.nm, home("wpa-psk"), USER_ASKS);
    assert!(!next_get(&w).expected);
    assert!(lock(&w.expected).uuids().is_empty());
}

/// Another session's agent that never answers `Expects`.
struct Silent;

#[zbus::interface(name = "reprise.netagent.Expectations")]
impl Silent {
    async fn expects(&self, _uuid: String) -> bool {
        async_io::Timer::after(Duration::from_secs(30)).await;
        false
    }
}

#[test]
fn a_cancel_while_other_agents_are_asked_ends_the_request_and_no_box_opens() {
    let Some(w) = world() else {
        return;
    };
    let silent = zbus::block_on(async {
        let conn = connect(&w._bus.1).await;
        serve(&conn, reprisebus::netagent::PATH, Silent).await;
        conn.request_name("reprise.netagent.session9")
            .await
            .unwrap();
        conn
    });
    let started = Instant::now();
    let rx = get_secrets(&w, &w.nm, home("wpa-psk"), USER_ASKS);
    std::thread::sleep(Duration::from_millis(300));
    let path = OwnedObjectPath::try_from(CONNECTION).unwrap();
    let cancel = call(&w.nm, &w.to, "CancelGetSecrets", (path, WIFI));
    assert_eq!(reply(&cancel), Ok(Dict::new()));
    assert_eq!(reply(&rx), error("AgentCanceled"));
    assert!(
        started.elapsed() < ASK_OTHERS * 3,
        "a silent agent holds it up a second at most"
    );
    assert!(
        matches!(w.msgs.try_recv(), Ok(Msg::Cancel(_))),
        "the cancel reached the model"
    );
    assert!(w.msgs.try_recv().is_err(), "and no box after it");
    drop(silent);
}

/// NetworkManager's root object, listing one active connection; its first read fails.
struct NmRoot {
    failed: std::sync::atomic::AtomicBool,
}

#[zbus::interface(name = "org.freedesktop.NetworkManager")]
impl NmRoot {
    #[zbus(property)]
    fn active_connections(&self) -> zbus::fdo::Result<Vec<OwnedObjectPath>> {
        if !self.failed.swap(true, Ordering::Relaxed) {
            return Err(zbus::fdo::Error::Failed("busy".into()));
        }
        Ok(vec![OwnedObjectPath::try_from(ACTIVE).unwrap()])
    }
}

/// An active connection for "u-1", activating.
struct Activating;

#[zbus::interface(name = "org.freedesktop.NetworkManager.Connection.Active")]
impl Activating {
    #[zbus(property)]
    fn state(&self) -> u32 {
        ACTIVATING
    }

    #[zbus(property)]
    fn uuid(&self) -> String {
        "u-1".into()
    }
}

const ACTIVE: &str = "/org/freedesktop/NetworkManager/ActiveConnection/1";

#[test]
fn a_failed_read_of_active_connections_tags_nothing_and_is_tried_again() {
    let Some(bus) = bus_with_no_services() else {
        return;
    };
    let _nm = zbus::block_on(async {
        let nm = connect(&bus.1).await;
        let failed = false.into();
        serve(&nm, NM_PATH, NmRoot { failed }).await;
        serve(&nm, ACTIVE, Activating).await;
        nm.request_name(NM).await.unwrap();
        nm
    });
    let expected = Shared::default();
    let t = Instant::now();
    lock(&expected).expect("u-1", t);
    let (kick, kicked) = async_channel::bounded(1);
    kick.try_send(()).unwrap();
    let followed = expected.clone();
    let address = bus.1.clone();
    std::thread::spawn(move || {
        zbus::block_on(async {
            let conn = connect(&address).await;
            follow_expected(&conn, &followed, kick, kicked).await;
        })
    });
    let ask = Ask {
        id: 1,
        key: Key {
            path: CONNECTION.into(),
            setting: WIFI.into(),
        },
        uuid: "u-1".into(),
        network: "Home".into(),
        identity: String::new(),
        asked: Asked::One(Secret::Psk),
        again: false,
        wps: false,
        wired: false,
        expected: true,
        at: t,
        remember: Default::default(),
    };
    let tags = || {
        let now = Instant::now();
        let ask = Ask {
            at: now,
            ..ask.clone()
        };
        lock(&expected).tags(&ask, now)
    };
    let until = |done: &dyn Fn() -> bool| {
        let end = Instant::now() + Duration::from_secs(5);
        while !done() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
        }
        done()
    };
    assert!(
        until(&|| !tags()),
        "the failed first read tags nothing while it is unconfirmed"
    );
    assert!(
        until(&tags),
        "a read tried again with no signal confirms it activating"
    );
}

/// A Wi-Fi profile whose key the agent owns, carrying `psk` when given.
fn owned(psk: Option<&str>) -> Dict {
    let mut d = home("wpa-psk");
    let wifi = d.get_mut(WIFI).unwrap();
    wifi.insert("psk-flags".into(), OwnedVariant::from(1u32));
    if let Some(p) = psk {
        wifi.insert(
            "psk".into(),
            OwnedVariant::try_from(Variant::from(p)).unwrap(),
        );
    }
    d
}

fn stored_psk(value: &str) -> Stored {
    let mut attributes = HashMap::from([
        ("xdg:schema".to_owned(), keyring::SCHEMA.to_owned()),
        ("connection-uuid".to_owned(), "u-1".to_owned()),
        ("setting-name".to_owned(), WIFI.to_owned()),
        ("setting-key".to_owned(), "psk".to_owned()),
    ]);
    attributes.extend(bound(&owned(None)));
    Stored {
        label: "Network secret for Home/802-11-wireless-security/psk".into(),
        attributes,
        secret: value.to_owned(),
    }
}

fn psk_of(reply: Result<Dict, String>) -> String {
    let secrets = reply.expect("the secrets");
    String::try_from(secrets[WIFI]["psk"].clone()).unwrap()
}

fn calls(w: &World) -> Vec<String> {
    w.keyring.as_ref().unwrap().state.lock().calls.clone()
}

fn called(w: &World, method: &str) -> bool {
    calls(w).iter().any(|c| c == method)
}

#[test]
fn a_key_in_the_keyring_answers_an_autoconnect_without_a_box() {
    let Some(w) = world_with(Some(State::with(&[stored_psk("hunter22")], false))) else {
        return;
    };
    let rx = get_secrets(&w, &w.nm, owned(None), rules::ALLOW_INTERACTION);
    assert_eq!(psk_of(reply(&rx)), "hunter22");
    assert!(w.msgs.try_recv().is_err(), "no box");
}

#[test]
fn a_locked_keyring_is_left_locked_for_a_request_the_user_didnt_start() {
    let Some(w) = world_with(Some(State::with(&[stored_psk("hunter22")], true))) else {
        return;
    };
    for flags in [0, rules::ALLOW_INTERACTION, rules::USER_REQUESTED] {
        let rx = get_secrets(&w, &w.nm, owned(None), flags);
        assert_eq!(reply(&rx), error("NoSecrets"), "flags {flags:#x}");
    }
    assert!(!called(&w, "Unlock"), "{:?}", calls(&w));
}

#[test]
fn a_locked_keyring_is_left_locked_while_the_session_may_not_box() {
    let Some(w) = world_with(Some(State::with(&[stored_psk("hunter22")], true))) else {
        return;
    };
    lock(&w.expected).facts = Some(Facts {
        locked: true,
        ..SEEN
    });
    let rx = get_secrets(&w, &w.nm, owned(None), USER_ASKS);
    let Ok(Msg::Get { done, .. }) = w.msgs.recv_timeout(Duration::from_secs(10)) else {
        panic!("the request goes on to the model");
    };
    done.try_send(Answer::NoSecrets(Refusal::Locked)).unwrap();
    assert_eq!(reply(&rx), error("NoSecrets"));
    assert!(!called(&w, "Unlock"), "{:?}", calls(&w));
}

#[test]
fn a_user_started_request_unlocks_the_keyring_and_needs_no_box() {
    let Some(w) = world_with(Some(State::with(&[stored_psk("hunter22")], true))) else {
        return;
    };
    let rx = get_secrets(&w, &w.nm, owned(None), USER_ASKS);
    assert_eq!(psk_of(reply(&rx)), "hunter22");
    assert!(called(&w, "Prompt"));
    assert!(w.msgs.try_recv().is_err(), "no box");
}

#[test]
fn request_new_skips_the_keyring_for_the_box() {
    let Some(w) = world_with(Some(State::with(&[stored_psk("hunter22")], false))) else {
        return;
    };
    let rx = get_secrets(&w, &w.nm, owned(None), USER_ASKS | rules::REQUEST_NEW);
    let Ok(Msg::Get { done, .. }) = w.msgs.recv_timeout(Duration::from_secs(10)) else {
        panic!("the request reaches the box");
    };
    assert!(!called(&w, "SearchItems"));
    done.try_send(Answer::UserCanceled).unwrap();
    assert_eq!(reply(&rx), error("UserCanceled"));
}

/// A wired EAP-TLS profile whose private key password the agent owns.
fn tls_kept() -> Dict {
    let v = |s: &str| OwnedVariant::try_from(Variant::from(s)).unwrap();
    let mut d = home("wpa-eap");
    d.remove(WIFI);
    let connection = d.get_mut("connection").unwrap();
    connection.insert("type".into(), v("802-3-ethernet"));
    let eap = OwnedVariant::try_from(Variant::from(vec!["tls"])).unwrap();
    d.insert(
        EAP.into(),
        HashMap::from([
            ("eap".into(), eap),
            ("identity".into(), v("ann")),
            (
                "private-key-password-flags".into(),
                OwnedVariant::from(1u32),
            ),
        ]),
    );
    d
}

/// What a kept item of shared profile `d` is bound to ([`keyring::binding`]).
fn bound(d: &Dict) -> Vec<(String, String)> {
    let ctxt = zbus::wire::serialized::Context::new(zbus::wire::LE, 0);
    let bytes = zbus::wire::to_bytes(ctxt, d).unwrap();
    let (decoded, _): (Decoded, _) = bytes.deserialize().unwrap();
    let settings = decoded.0.unwrap();
    (keyring::binding(&settings, false).into_iter())
        .map(|(k, v)| (k.to_owned(), v))
        .collect()
}

fn stored_key_password(value: &str) -> Stored {
    let mut attributes = HashMap::from([
        ("xdg:schema".to_owned(), keyring::SCHEMA.to_owned()),
        ("connection-uuid".to_owned(), "u-1".to_owned()),
        ("setting-name".to_owned(), EAP.to_owned()),
        ("setting-key".to_owned(), "private-key-password".to_owned()),
    ]);
    attributes.extend(bound(&tls_kept()));
    Stored {
        label: "Network secret for Home/802-1x/private-key-password".into(),
        attributes,
        secret: value.to_owned(),
    }
}

fn key_password_of(reply: Result<Dict, String>) -> String {
    let secrets = reply.expect("the secrets");
    String::try_from(secrets[EAP]["private-key-password"].clone()).unwrap()
}

/// [`tls_kept`] with its key and certificate on a smart card, both PINs kept by the agent.
fn card_kept() -> Dict {
    let mut d = tls_kept();
    let eap = d.get_mut(EAP).unwrap();
    let uri =
        |s: &str| OwnedVariant::try_from(Variant::from(format!("{s}\0").into_bytes())).unwrap();
    eap.insert("private-key".into(), uri("pkcs11:token=Card;object=ann"));
    eap.insert("client-cert".into(), uri("pkcs11:token=Card;object=ann"));
    eap.insert(
        "client-cert-password-flags".into(),
        OwnedVariant::from(1u32),
    );
    d
}

fn stored_card_pin(key: &str, value: &str) -> Stored {
    let mut attributes = HashMap::from([
        ("xdg:schema".to_owned(), keyring::SCHEMA.to_owned()),
        ("connection-uuid".to_owned(), "u-1".to_owned()),
        ("setting-name".to_owned(), EAP.to_owned()),
        ("setting-key".to_owned(), key.to_owned()),
    ]);
    attributes.extend(bound(&card_kept()));
    Stored {
        label: format!("Network secret for Home/802-1x/{key}"),
        attributes,
        secret: value.to_owned(),
    }
}

fn kept_card_pins(value: &str) -> Option<World> {
    let kept = ["private-key-password", "client-cert-password"].map(|k| stored_card_pin(k, value));
    world_with(Some(State::with(&kept, false)))
}

/// The text of each 802.1X key in `reply`.
fn eap_texts(reply: Result<Dict, String>) -> HashMap<String, String> {
    let secrets = reply.expect("the secrets");
    (secrets[EAP].iter())
        .filter_map(|(k, v)| Some((k.clone(), String::try_from(v.clone()).ok()?)))
        .collect()
}

#[test]
fn a_refused_card_pin_is_deleted_and_the_typed_one_kept_once_its_activation_is_up() {
    let Some(w) = kept_card_pins("1111") else {
        return;
    };
    let nm = saved(&w, card_kept(), Fake::default());
    let rx = get_setting(
        &w,
        &w.nm,
        card_kept(),
        EAP,
        &[],
        USER_ASKS | rules::REQUEST_NEW,
    );
    let Ok(Msg::Get { ask, done }) = w.msgs.recv_timeout(Duration::from_secs(10)) else {
        panic!("the request reaches the box");
    };
    let pin = |object| {
        let pin = Secret::CardPin {
            object,
            phase2: false,
        };
        (pin, Some("Card".to_owned()))
    };
    use need::CardObject::{ClientCert, Key};
    assert_eq!(ask.asked, Asked::Tls(vec![pin(Key), pin(ClientCert)]));
    assert!(ask.again);
    let values = vec![Zeroizing::new("2222".to_owned()); 2];
    let remember = ask.remember.checked;
    done.try_send(Answer::Secrets { values, remember }).unwrap();
    let got = eap_texts(reply(&rx));
    assert_eq!(got["private-key-password"], "2222");
    assert_eq!(got["client-cert-password"], "2222");
    reprisebus::testbus::until("the refused PINs are deleted", || items(&w) == 0);
    nm.no_update();
    assert_eq!(items(&w), 0, "nothing kept while the card may refuse it");
    nm.set(ACTIVATED);
    reprisebus::testbus::until("the PINs are kept once up", || items(&w) == 2);
}

#[test]
fn a_kept_card_pin_whose_activation_fails_is_deleted() {
    let Some(w) = kept_card_pins("1111") else {
        return;
    };
    let nm = saved(&w, card_kept(), Fake::default());
    let rx = get_setting(&w, &w.nm, card_kept(), EAP, &[], rules::ALLOW_INTERACTION);
    assert_eq!(
        eap_texts(reply(&rx))["client-cert-password"],
        "1111",
        "an autoconnect"
    );
    assert!(w.msgs.try_recv().is_err(), "no box");
    nm.set(DEACTIVATED);
    reprisebus::testbus::until("the PINs are deleted", || items(&w) == 0);
}

/// Lists `n` more active connections of no profile, after those listed.
fn crowd(nm: &Saved, n: usize) {
    let mut list = nm.actives.lock().unwrap();
    for i in 0..n {
        let path = format!(
            "/org/freedesktop/NetworkManager/ActiveConnection/{}",
            100 + i
        );
        list.push(OwnedObjectPath::try_from(path).unwrap());
    }
}

/// Past 64 active connections the one a kept PIN answered can't be followed, so the PIN is
/// deleted as after a failed one, even with the profile up.
#[test]
fn a_kept_card_pin_answered_past_64_active_connections_is_deleted() {
    let Some(w) = kept_card_pins("1111") else {
        return;
    };
    let nm = saved(&w, card_kept(), Fake::default());
    crowd(&nm, 64);
    nm.set(ACTIVATED);
    let rx = get_setting(&w, &w.nm, card_kept(), EAP, &[], rules::ALLOW_INTERACTION);
    assert_eq!(eap_texts(reply(&rx))["client-cert-password"], "1111");
    reprisebus::testbus::until("the PINs are deleted", || items(&w) == 0);
}

/// [`card_kept`] as a profile only ann may use that keeps its PINs itself (flags 0).
fn card_in_profile() -> Dict {
    let mut d = anns(card_kept());
    let eap = d.get_mut(EAP).unwrap();
    for key in ["private-key-password-flags", "client-cert-password-flags"] {
        eap.insert(key.into(), OwnedVariant::from(0u32));
    }
    d
}

/// Answers the card box of `rx` with `pin` and Remember at `remember`.
fn type_card_pin(w: &World, rx: &Receiver<Result<Dict, String>>, pin: &str, remember: bool) -> Ask {
    let Ok(Msg::Get { ask, done }) = w.msgs.recv_timeout(Duration::from_secs(10)) else {
        panic!("the request reaches the box");
    };
    let values = vec![Zeroizing::new(pin.to_owned()); 2];
    done.try_send(Answer::Secrets { values, remember }).unwrap();
    assert_eq!(eap_texts(reply(rx))["client-cert-password"], pin);
    ask
}

fn kept_secrets(w: &World) -> Vec<String> {
    let state = w.keyring.as_ref().unwrap().state.lock();
    state.items.values().map(|i| i.secret.clone()).collect()
}

fn eap_flags(update: &Update) -> [u32; 2] {
    let eap = &update.settings[EAP];
    ["private-key-password-flags", "client-cert-password-flags"]
        .map(|k| u32::try_from(&eap[k]).unwrap())
}

#[test]
fn a_card_pin_the_profile_keeps_leaves_it_when_its_activation_fails() {
    let Some(w) = world_with(Some(State::default())) else {
        return;
    };
    let nm = saved(&w, card_in_profile(), Fake::default());
    let rx = get_setting(&w, &w.nm, card_in_profile(), EAP, &[], USER_ASKS);
    let ask = type_card_pin(&w, &rx, "1111", true);
    assert!(ask.remember.checked);
    nm.no_update();
    nm.set(DEACTIVATED);
    let update = nm.update();
    assert_eq!(eap_flags(&update), [rules::NOT_SAVED; 2]);
    assert!(!update.settings[EAP].contains_key("client-cert-password"));
    assert_eq!(items(&w), 0);
}

/// A notes file in a fresh scratch folder.
fn notes(name: &str) -> StateFile {
    statefile::scratch(name, "netagent-pins")
}

#[test]
fn a_card_pin_the_profile_keeps_stays_noted_until_it_is_made_never_saved() {
    let at = notes("refused");
    let Some(w) = world_noting(Some(State::default()), at.clone()) else {
        return;
    };
    let refused = Fake {
        refused: true,
        ..Fake::default()
    };
    let nm = saved(&w, card_in_profile(), refused);
    let rx = get_setting(&w, &w.nm, card_in_profile(), EAP, &[], USER_ASKS);
    type_card_pin(&w, &rx, "1111", true);
    let noted = unproven::load(&at).unwrap();
    assert_eq!(noted.len(), 1, "noted as the reply went back");
    assert_eq!(
        (noted[0].uuid.as_str(), noted[0].setting.as_str()),
        ("u-1", EAP)
    );
    assert_eq!(
        noted[0].keys,
        ["private-key-password", "client-cert-password"]
    );
    let proof = noted[0].proof.as_ref().map(|p| p.active.as_str());
    assert_eq!(proof, Some(ACTIVE), "the one pending activation");
    nm.set(DEACTIVATED);
    assert_eq!(eap_flags(&nm.update()), [rules::NOT_SAVED; 2]);
    nm.no_update();
    assert_eq!(
        unproven::load(&at).unwrap(),
        noted,
        "a refused change leaves the note for a later try"
    );
}

/// Two activations of the profile wait as the PIN is typed, and the one that comes up may have
/// taken an earlier PIN: the PIN is noted with no proof and made never saved.
#[test]
fn a_card_pin_typed_while_two_activations_wait_is_never_proven() {
    let at = notes("two-pending");
    let Some(w) = world_noting(Some(State::default()), at.clone()) else {
        return;
    };
    let refused = Fake {
        refused: true,
        ..Fake::default()
    };
    let nm = saved(&w, card_in_profile(), refused);
    let other = nm.activate(ACTIVE_2, ACTIVATING);
    let rx = get_setting(&w, &w.nm, card_in_profile(), EAP, &[], USER_ASKS);
    type_card_pin(&w, &rx, "1111", true);
    let noted = unproven::load(&at).unwrap();
    assert_eq!(noted.len(), 1);
    assert_eq!(noted[0].proof, None);
    nm.set(ACTIVATED);
    other.store(ACTIVATED, Ordering::Relaxed);
    assert_eq!(eap_flags(&nm.update()), [rules::NOT_SAVED; 2]);
    assert_eq!(items(&w), 0);
}

/// The connections, by their bus's guid, whose reads of `/proc/PID/stat` fail.
static PROC_HIDDEN: Mutex<Vec<String>> = Mutex::new(Vec::new());

pub(super) fn proc_hidden(system: &zbus::Connection) -> bool {
    let guid = system.server_guid().to_string();
    PROC_HIDDEN.lock().unwrap().contains(&guid)
}

/// Hides NetworkManager's process from `w`'s agent, as `/proc` mounted with `hidepid` does.
fn hide_proc(w: &World) {
    PROC_HIDDEN
        .lock()
        .unwrap()
        .push(w._agent.server_guid().to_string());
}

/// A profile whose updates are refused. With no activation to follow, an unproven PIN's flags are
/// written as soon as the reply goes back and an accepted write drops its note: a refused one
/// leaves the note for the test to read.
fn refused_now() -> Fake {
    Fake {
        refused: true,
        ..Fake::default()
    }
}

/// Without a run a proof can name, a PIN is never proven, even by its one activation coming up.
#[test]
fn a_card_pin_typed_while_proc_hides_networkmanager_is_never_proven() {
    let at = notes("hidepid");
    let Some(w) = world_noting(Some(State::default()), at.clone()) else {
        return;
    };
    hide_proc(&w);
    let nm = saved(&w, card_in_profile(), refused_now());
    let rx = get_setting(&w, &w.nm, card_in_profile(), EAP, &[], USER_ASKS);
    type_card_pin(&w, &rx, "1111", true);
    let noted = unproven::load(&at).unwrap();
    assert_eq!(noted.len(), 1);
    assert_eq!(noted[0].proof, None);
    nm.set(ACTIVATED);
    assert_eq!(eap_flags(&nm.update()), [rules::NOT_SAVED; 2]);
    assert_eq!(items(&w), 0);
}

/// Two activations wait as the PIN is typed, the second past the 64th active connection: the
/// list is unread, so the PIN is never proven.
#[test]
fn a_card_pin_typed_past_64_active_connections_is_never_proven() {
    let at = notes("crowded");
    let Some(w) = world_noting(Some(State::default()), at.clone()) else {
        return;
    };
    let nm = saved(&w, card_in_profile(), refused_now());
    crowd(&nm, 63);
    let other = nm.activate(ACTIVE_2, ACTIVATING);
    assert_eq!(nm.actives.lock().unwrap().len(), 65);
    let rx = get_setting(&w, &w.nm, card_in_profile(), EAP, &[], USER_ASKS);
    type_card_pin(&w, &rx, "1111", true);
    let noted = unproven::load(&at).unwrap();
    assert_eq!(noted.len(), 1);
    assert_eq!(noted[0].proof, None);
    nm.set(ACTIVATED);
    other.store(ACTIVATED, Ordering::Relaxed);
    assert_eq!(eap_flags(&nm.update()), [rules::NOT_SAVED; 2]);
    assert_eq!(items(&w), 0);
}

#[test]
fn a_card_pin_made_never_saved_or_taken_by_the_card_is_no_longer_noted() {
    for (state, flags) in [
        (DEACTIVATED, rules::NOT_SAVED),
        (ACTIVATED, rules::AGENT_OWNED),
    ] {
        let at = notes(&format!("done-{state}"));
        let Some(w) = world_noting(Some(State::default()), at.clone()) else {
            return;
        };
        let nm = saved(&w, card_in_profile(), Fake::default());
        let rx = get_setting(&w, &w.nm, card_in_profile(), EAP, &[], USER_ASKS);
        type_card_pin(&w, &rx, "1111", true);
        assert_eq!(unproven::load(&at).unwrap().len(), 1);
        nm.set(state);
        assert_eq!(eap_flags(&nm.update()), [flags; 2]);
        reprisebus::testbus::until("the note is dropped", || {
            unproven::load(&at).unwrap().is_empty()
        });
    }
}

#[test]
fn a_box_with_a_kept_password_notes_only_the_card_pin_until_it_is_never_saved() {
    let at = notes("mixed");
    let Some(w) = world_noting(Some(State::default()), at.clone()) else {
        return;
    };
    let mut mixed = card_in_profile();
    let kept = OwnedVariant::from(rules::AGENT_OWNED);
    let eap = mixed.get_mut(EAP).unwrap();
    eap.insert("private-key-password-flags".into(), kept);
    let refused = Fake {
        refused: true,
        ..Fake::default()
    };
    let nm = saved(&w, mixed.clone(), refused);
    let rx = get_setting(&w, &w.nm, mixed, EAP, &[], USER_ASKS);
    type_card_pin(&w, &rx, "1111", true);
    let keys = unproven::load(&at).unwrap().remove(0).keys;
    assert_eq!(keys, ["client-cert-password"]);
    nm.set(DEACTIVATED);
    nm.update();
    let try_now = || {
        let waits = [Duration::ZERO];
        zbus::block_on(never_save(
            &w._agent,
            (CONNECTION, None),
            EAP,
            &keys,
            waits,
            || Ok(()),
        ))
    };
    assert!(!try_now(), "the PIN is still saved in the profile");
    assert_eq!(
        eap_flags(&nm.update()),
        [rules::AGENT_OWNED, rules::NOT_SAVED],
        "only the PIN is made never saved"
    );
    let mut settings = nm.settings.lock().unwrap();
    let never = OwnedVariant::from(rules::NOT_SAVED);
    let eap = settings.get_mut(EAP).unwrap();
    eap.insert("client-cert-password-flags".into(), never);
    drop(settings);
    assert!(try_now(), "the profile no longer keeps the PIN");
}

/// NetworkManager's settings, which find [`CONNECTION`] by its uuid `u-1`.
struct ByUuid;

#[zbus::interface(name = "org.freedesktop.NetworkManager.Settings")]
impl ByUuid {
    fn list_connections(&self) -> Vec<OwnedObjectPath> {
        vec![OwnedObjectPath::try_from(CONNECTION).unwrap()]
    }

    fn get_connection_by_uuid(&self, uuid: &str) -> Result<OwnedObjectPath, SettingsError> {
        match uuid {
            "u-1" => Ok(OwnedObjectPath::try_from(CONNECTION).unwrap()),
            "u-hidden" => Err(SettingsError::PermissionDenied("not visible".into())),
            _ => Err(SettingsError::InvalidConnection("no such profile".into())),
        }
    }
}

fn note_pin(at: &StateFile, uuid: &str, setting: &str, key: &str) -> unproven::Pending {
    let p = unproven::Pending::new(uuid, setting, vec![key.into()]);
    assert!(unproven::note(at, &p));
    p
}

/// [`resume_unproven`] as `user` over the notes at `at`, trying after each of `waits`; the notes
/// left waiting.
fn resume(w: &World, at: &StateFile, user: &str, waits: &[Duration]) -> Vec<unproven::Pending> {
    let notes = unproven::load(at).unwrap();
    zbus::block_on(resume_unproven(&w._agent, at, Some(user), notes, waits))
}

/// [`card_in_profile`] served at [`CONNECTION`], found by uuid `u-1`, answering as `fake` says.
fn resumable(w: &World, fake: Fake) -> Saved {
    let nm = saved(w, card_in_profile(), fake);
    zbus::block_on(serve(&w.nm, SETTINGS_PATH, ByUuid));
    nm
}

#[test]
fn a_note_for_anything_but_this_users_card_pins_is_dropped_untouched() {
    let Some(w) = world() else {
        return;
    };
    let nm = resumable(&w, Fake::default());
    nm.set(DEACTIVATED);
    let at = notes("resume");
    note_pin(&at, "u-1", WIFI, "psk");
    resume(&w, &at, "ann", &[Duration::ZERO]);
    assert_eq!(
        unproven::load(&at).unwrap(),
        [],
        "a Wi-Fi key is never noted"
    );
    nm.no_update();
    note_pin(&at, "u-1", EAP, "client-cert-password");
    resume(&w, &at, "bob", &[Duration::ZERO]);
    assert_eq!(
        unproven::load(&at).unwrap(),
        [],
        "ann's profile is not bob's"
    );
    nm.no_update();
    note_pin(&at, "u-1", EAP, "client-cert-password");
    resume(&w, &at, "ann", &[Duration::ZERO]);
    assert_eq!(
        eap_flags(&nm.update()),
        [0, rules::NOT_SAVED],
        "the noted PIN is made never saved"
    );
    assert_eq!(unproven::load(&at).unwrap(), []);
}

#[test]
fn a_note_for_a_profile_gone_or_up_is_dropped_untouched() {
    let Some(w) = world() else {
        return;
    };
    let nm = resumable(&w, Fake::default());
    let at = notes("gone-or-up");
    note_pin(&at, "u-2", EAP, "client-cert-password");
    assert_eq!(resume(&w, &at, "ann", &[Duration::ZERO]), []);
    assert_eq!(unproven::load(&at).unwrap(), [], "no profile has uuid u-2");
    nm.set(ACTIVATED);
    note_proven(&w, &at, ACTIVE, None);
    assert_eq!(resume(&w, &at, "ann", &[Duration::ZERO]), []);
    assert_eq!(
        unproven::load(&at).unwrap(),
        [],
        "the card took the saved PIN"
    );
    nm.no_update();
}

/// A note of `u-1`'s card PIN at `at` naming activation `active` of NetworkManager's run `run`,
/// else of the run `w` has now.
fn note_proven(w: &World, at: &StateFile, active: &str, run: Option<&str>) {
    let run = match run {
        Some(run) => run.to_owned(),
        None => zbus::block_on(nm_run(&w._agent)).expect("the run is read"),
    };
    let keys = vec!["client-cert-password".into()];
    let proof = unproven::Proof {
        run,
        active: active.into(),
    };
    let p = unproven::Pending::new("u-1", EAP, keys).proven_by(proof);
    assert!(p.proof.is_some() && unproven::note(at, &p));
}

/// The profile is up on another activation than the one the noted PIN answered, or the note
/// names an activation of an earlier run of NetworkManager, or none: the PIN is made never
/// saved.
#[test]
fn a_note_at_start_is_proven_only_by_the_activation_its_pin_answered_in_this_run() {
    let Some(w) = world() else {
        return;
    };
    let nm = resumable(&w, Fake::default());
    nm.set(ACTIVATED);
    nm.activate(ACTIVE_2, DEACTIVATED);
    let at = notes("proven");
    let flipped = |what: &str| {
        assert_eq!(resume(&w, &at, "ann", &[Duration::ZERO]), [], "{what}");
        assert_eq!(eap_flags(&nm.update()), [0, rules::NOT_SAVED], "{what}");
        assert_eq!(unproven::load(&at).unwrap(), [], "{what}");
        *nm.settings.lock().unwrap() = card_in_profile();
    };
    note_proven(&w, &at, ACTIVE_2, None);
    flipped("another activation is up");
    note_proven(&w, &at, ACTIVE, Some("an-earlier-boot,:1.5,812,4410"));
    flipped("the path is from another run");
    note_pin(&at, "u-1", EAP, "client-cert-password");
    flipped("a note naming no activation");
}

#[test]
fn a_refused_try_at_start_keeps_the_note_and_a_later_try_lands() {
    let Some(w) = world() else {
        return;
    };
    let once = Fake {
        refusals: 1,
        ..Fake::default()
    };
    let nm = resumable(&w, once);
    nm.set(DEACTIVATED);
    let at = notes("retry");
    let p = note_pin(&at, "u-1", EAP, "client-cert-password");
    assert_eq!(
        resume(&w, &at, "ann", &[Duration::ZERO]),
        std::slice::from_ref(&p),
        "the refused note waits"
    );
    nm.update();
    assert_eq!(unproven::load(&at).unwrap(), [p]);
    assert_eq!(
        resume(&w, &at, "ann", &[Duration::ZERO, Duration::ZERO]),
        []
    );
    assert_eq!(eap_flags(&nm.update()), [0, rules::NOT_SAVED]);
    assert_eq!(unproven::load(&at).unwrap(), []);
}

#[test]
fn a_try_at_a_note_a_later_answer_replaced_changes_nothing() {
    let Some(w) = world() else {
        return;
    };
    let nm = resumable(&w, Fake::default());
    nm.set(DEACTIVATED);
    let at = notes("replaced");
    let first = note_pin(&at, "u-1", EAP, "client-cert-password");
    let later = note_pin(&at, "u-1", EAP, "client-cert-password");
    let left = zbus::block_on(resume_unproven(
        &w._agent,
        &at,
        Some("ann"),
        vec![first],
        &[Duration::ZERO],
    ));
    assert_eq!(left.len(), 1, "the try stops before the profile changes");
    nm.no_update();
    assert_eq!(
        unproven::load(&at).unwrap(),
        [later],
        "the later note stays"
    );
}

#[test]
fn a_pin_the_card_took_between_tries_stays_saved() {
    let Some(w) = world() else {
        return;
    };
    let nm = resumable(&w, Fake::default());
    nm.set(ACTIVATED);
    let keys = ["client-cert-password".to_owned()];
    let waits = [Duration::ZERO];
    let answered = pinned_now(&w, ACTIVE);
    let done = zbus::block_on(never_save(
        &w._agent,
        (CONNECTION, Some(&answered)),
        EAP,
        &keys,
        waits,
        || Ok(()),
    ));
    assert!(done, "the profile is up with the saved PIN");
    nm.no_update();
}

/// [`Pinned`] activation `active` in the run of NetworkManager `w` has now.
fn pinned_now(w: &World, active: &str) -> Pinned {
    Pinned {
        actives: vec![OwnedObjectPath::try_from(active).unwrap()],
        run: Run::Proc(zbus::block_on(nm_run(&w._agent)).expect("the run is read")),
    }
}

/// Tries once to make `u-1`'s card PIN never saved, the PIN having answered `answered`.
fn never_save_once(w: &World, answered: &Pinned) -> bool {
    let keys = ["client-cert-password".to_owned()];
    zbus::block_on(never_save(
        &w._agent,
        (CONNECTION, Some(answered)),
        EAP,
        &keys,
        [Duration::ZERO],
        || Ok(()),
    ))
}

/// Another activation is up, or the answered path is up as another profile's: the PIN is made
/// never saved.
#[test]
fn a_pin_is_proven_only_by_the_activation_it_answered_as_its_profiles() {
    let Some(w) = world() else {
        return;
    };
    let nm = resumable(&w, Fake::default());
    nm.set(ACTIVATED);
    nm.activate(ACTIVE_2, DEACTIVATED);
    assert!(never_save_once(&w, &pinned_now(&w, ACTIVE_2)));
    assert_eq!(eap_flags(&nm.update()), [0, rules::NOT_SAVED]);
    *nm.settings.lock().unwrap() = card_in_profile();
    nm.activate_of(ACTIVE_3, OTHER_CONNECTION, ACTIVATED);
    assert!(never_save_once(&w, &pinned_now(&w, ACTIVE_3)));
    assert_eq!(
        eap_flags(&nm.update()),
        [0, rules::NOT_SAVED],
        "the path is up for another profile"
    );
}

/// NetworkManager restarts between two tries, and its new run has the answered path up for the
/// profile: that proves nothing, and the next try makes the PIN never saved.
#[test]
fn a_pin_is_not_proven_by_its_activations_path_after_networkmanager_restarts() {
    let Some(w) = world() else {
        return;
    };
    let refused = Fake {
        refused: true,
        ..Fake::default()
    };
    let old = resumable(&w, refused);
    old.set(DEACTIVATED);
    let answered = pinned_now(&w, ACTIVE);
    let restarted = zbus::block_on(async {
        let nm = connect(&w._bus.1).await;
        let _ = nm.object_server();
        nm
    });
    let new = saved_on(&restarted, card_in_profile(), Fake::default());
    new.set(ACTIVATED);
    // The tries run on a thread of their own; before the second, NetworkManager's name moves.
    let (restart, restarting) = channel::<()>();
    let (restarted_tx, restarted_rx) = channel::<()>();
    let system = w._agent.clone();
    let tries = std::thread::spawn(move || {
        let tried = Cell::new(0);
        let hold = || {
            tried.set(tried.get() + 1);
            if tried.get() == 2 {
                restart.send(()).unwrap();
                restarted_rx.recv().unwrap();
            }
            Ok(())
        };
        let keys = ["client-cert-password".to_owned()];
        let at = (CONNECTION, Some(&answered));
        zbus::block_on(never_save(
            &system,
            at,
            EAP,
            &keys,
            [Duration::ZERO; 2],
            hold,
        ))
    });
    restarting.recv_timeout(Duration::from_secs(20)).unwrap();
    zbus::block_on(async {
        w.nm.release_name(NM).await.unwrap();
        restarted.request_name(NM).await.unwrap();
    });
    restarted_tx.send(()).unwrap();
    let done = tries.join().unwrap();
    assert!(done);
    assert_eq!(eap_flags(&old.update()), [0, rules::NOT_SAVED], "refused");
    assert_eq!(
        eap_flags(&new.update()),
        [0, rules::NOT_SAVED],
        "the restarted NetworkManager's activation proves nothing"
    );
}

/// A try reads the profile, then the PIN is made agent-owned elsewhere before the versioned
/// write reads it again: nothing is written, and it stays agent-owned.
#[test]
fn a_pin_made_agent_owned_between_a_tries_reads_stays_agent_owned() {
    let Some(w) = world() else {
        return;
    };
    let nm = resumable(
        &w,
        Fake {
            pin_kept_after_read: 1,
            ..Fake::default()
        },
    );
    nm.set(DEACTIVATED);
    let keys = ["client-cert-password".to_owned()];
    let done = zbus::block_on(never_save(
        &w._agent,
        (CONNECTION, None),
        EAP,
        &keys,
        [Duration::ZERO],
        || Ok(()),
    ));
    assert!(done);
    nm.no_update();
}

#[test]
fn a_start_time_is_read_past_a_command_name_with_spaces_and_parentheses() {
    let stat = "812 (Net (Man) x) S 1 812 812 0 -1 4194560 9 0 0 0 1 2 0 0 20 0 3 0 4410 1 2";
    assert_eq!(start_time(stat), Some(4410));
    assert_eq!(start_time("812 (nm) S 1 2"), None);
}

/// A try another session's try kept from the notes' lock past its wait is skipped, not the
/// tries after it; a try the profile changed under waits for the next.
#[test]
fn a_busy_or_raced_try_at_a_pin_leaves_the_next_try_to_land() {
    let Some(w) = world() else {
        return;
    };
    let nm = resumable(
        &w,
        Fake {
            raced: 1,
            ..Fake::default()
        },
    );
    let keys = ["client-cert-password".to_owned()];
    let tries = Cell::new(0);
    let hold = || {
        tries.set(tries.get() + 1);
        match tries.get() {
            1 => Err(unproven::Unheld::Busy),
            _ => Ok(()),
        }
    };
    let waits = [Duration::ZERO; 3];
    let done = zbus::block_on(never_save(
        &w._agent,
        (CONNECTION, None),
        EAP,
        &keys,
        waits,
        hold,
    ));
    assert!(done, "the third try lands");
    assert_eq!(tries.get(), 3);
    assert_eq!(nm.update().version, Some(7), "the raced try");
    assert_eq!(nm.update().version, Some(8), "the next try reads again");
    nm.no_update();
}

#[test]
fn a_box_asked_while_a_refused_flip_waits_starts_from_the_profiles_flags() {
    let Some(w) = world_with(Some(State::default())) else {
        return;
    };
    let refused = Fake {
        refused: true,
        ..Fake::default()
    };
    let nm = saved(&w, card_in_profile(), refused);
    let rx = get_setting(&w, &w.nm, card_in_profile(), EAP, &[], USER_ASKS);
    type_card_pin(&w, &rx, "1111", false);
    nm.set(DEACTIVATED);
    assert_eq!(eap_flags(&nm.update()), [rules::NOT_SAVED; 2]);
    let flips = zbus::block_on(async {
        let iface = w._agent.object_server().interface::<_, Agent>(PATH).await;
        iface.unwrap().get().await.flips.clone()
    });
    reprisebus::testbus::until("the refused flip is quiet", || {
        flips
            .lock()
            .flips
            .values()
            .all(|(flags, _)| flags.is_none())
    });
    let _rx = get_setting(&w, &w.nm, card_in_profile(), EAP, &[], USER_ASKS);
    let Ok(Msg::Get { ask, .. }) = w.msgs.recv_timeout(Duration::from_secs(10)) else {
        panic!("the request reaches the box");
    };
    assert!(
        ask.remember.checked,
        "Remember starts from the profile, as the refused flip is retried"
    );
}

#[test]
fn a_card_pin_the_profile_keeps_moves_to_the_keyring_once_its_activation_is_up() {
    let Some(w) = world_with(Some(State::default())) else {
        return;
    };
    let nm = saved(&w, card_in_profile(), Fake::default());
    let rx = get_setting(&w, &w.nm, card_in_profile(), EAP, &[], USER_ASKS);
    type_card_pin(&w, &rx, "1111", true);
    nm.no_update();
    assert_eq!(items(&w), 0, "nothing kept while the card may refuse it");
    nm.set(ACTIVATED);
    assert_eq!(eap_flags(&nm.update()), [rules::AGENT_OWNED; 2]);
    assert_eq!(items(&w), 2);
}

#[test]
fn a_wrong_card_pin_then_the_right_one_in_one_activation_keeps_the_right_one() {
    let Some(w) = kept_card_pins("1111") else {
        return;
    };
    let nm = saved(&w, card_kept(), Fake::default());
    let again = USER_ASKS | rules::REQUEST_NEW;
    for pin in ["0000", "2222"] {
        let rx = get_setting(&w, &w.nm, card_kept(), EAP, &[], again);
        type_card_pin(&w, &rx, pin, true);
    }
    reprisebus::testbus::until("the refused PINs are deleted", || items(&w) == 0);
    nm.set(ACTIVATED);
    reprisebus::testbus::until("the last PIN is kept", || items(&w) == 2);
    std::thread::sleep(SETTLE_CHECK * 4);
    assert_eq!(kept_secrets(&w), ["2222", "2222"]);
    let creates = calls(&w).iter().filter(|c| *c == "CreateItem").count();
    assert_eq!(
        creates,
        2,
        "the earlier box stores nothing: {:?}",
        calls(&w)
    );
}

#[test]
fn a_card_pin_retyped_with_remember_cleared_leaves_neither_pin_kept() {
    let Some(w) = world_with(Some(State::default())) else {
        return;
    };
    let nm = saved(&w, card_in_profile(), Fake::default());
    let rx = get_setting(&w, &w.nm, card_in_profile(), EAP, &[], USER_ASKS);
    type_card_pin(&w, &rx, "0000", true);
    let again = USER_ASKS | rules::REQUEST_NEW;
    let rx = get_setting(&w, &w.nm, card_in_profile(), EAP, &[], again);
    let ask = type_card_pin(&w, &rx, "2222", false);
    assert!(ask.remember.checked, "the row starts from the waiting flip");
    nm.no_update();
    nm.set(ACTIVATED);
    assert_eq!(eap_flags(&nm.update()), [rules::NOT_SAVED; 2]);
    nm.no_update();
    assert_eq!(items(&w), 0);
}

#[test]
fn a_card_pin_retyped_in_an_activation_that_fails_leaves_the_profile() {
    let Some(w) = world_with(Some(State::default())) else {
        return;
    };
    let nm = saved(&w, card_in_profile(), Fake::default());
    let rx = get_setting(&w, &w.nm, card_in_profile(), EAP, &[], USER_ASKS);
    type_card_pin(&w, &rx, "0000", true);
    let again = USER_ASKS | rules::REQUEST_NEW;
    let rx = get_setting(&w, &w.nm, card_in_profile(), EAP, &[], again);
    type_card_pin(&w, &rx, "2222", true);
    nm.set(DEACTIVATED);
    assert_eq!(eap_flags(&nm.update()), [rules::NOT_SAVED; 2]);
    assert_eq!(items(&w), 0);
}

#[test]
fn a_card_pin_the_card_took_stays_in_the_profile_when_the_keyring_cannot_keep_it() {
    let Some(w) = world_with(Some(State::with(&[], true).hanging())) else {
        return;
    };
    let nm = saved(&w, card_in_profile(), Fake::default());
    let rx = get_setting(&w, &w.nm, card_in_profile(), EAP, &[], USER_ASKS);
    let ask = type_card_pin(&w, &rx, "1111", true);
    assert!(ask.remember.checked);
    nm.set(ACTIVATED);
    reprisebus::testbus::until("the store's unlock prompt is up", || called(&w, "Prompt"));
    lock(&w.expected).facts = Some(Facts {
        locked: true,
        ..SEEN
    });
    reprisebus::testbus::until("the prompt is dismissed", || called(&w, "Dismiss"));
    nm.no_update();
    assert_eq!(items(&w), 0);
}

#[test]
fn a_card_pin_the_profile_keeps_unchecked_is_never_saved_even_once_up() {
    let Some(w) = world_with(Some(State::default())) else {
        return;
    };
    let nm = saved(&w, card_in_profile(), Fake::default());
    let rx = get_setting(&w, &w.nm, card_in_profile(), EAP, &[], USER_ASKS);
    type_card_pin(&w, &rx, "1111", false);
    nm.set(ACTIVATED);
    assert_eq!(eap_flags(&nm.update()), [rules::NOT_SAVED; 2]);
    assert_eq!(items(&w), 0);
}

#[test]
fn request_new_refuses_a_kept_key_password_and_boxes_past_the_keyring() {
    let Some(w) = world_with(Some(State::with(&[stored_key_password("wrong")], false))) else {
        return;
    };
    let flags = USER_ASKS | rules::REQUEST_NEW;
    let rx = get_setting(&w, &w.nm, tls_kept(), EAP, &[], flags);
    let Ok(Msg::Get { ask, done }) = w.msgs.recv_timeout(Duration::from_secs(10)) else {
        panic!("the request reaches the box");
    };
    assert!(!called(&w, "SearchItems"));
    assert_eq!(ask.asked, Asked::One(Secret::KeyPassword));
    assert!(ask.again);
    done.try_send(Answer::UserCanceled).unwrap();
    assert_eq!(reply(&rx), error("UserCanceled"));
}

#[test]
fn a_key_password_asked_for_again_was_refused_and_boxes_past_the_keyring() {
    let Some(w) = world_with(Some(State::with(&[stored_key_password("wrong")], false))) else {
        return;
    };
    let connecting = saved(&w, tls_kept(), Fake::default());
    let ask = || get_setting(&w, &w.nm, tls_kept(), EAP, &[], USER_ASKS);
    assert_eq!(key_password_of(reply(&ask())), "wrong");
    assert!(w.msgs.try_recv().is_err(), "no box");
    let searches = || calls(&w).iter().filter(|c| *c == "SearchItems").count();
    assert_eq!(searches(), 1);
    let rx = ask();
    let Ok(Msg::Get { ask, done }) = w.msgs.recv_timeout(Duration::from_secs(10)) else {
        panic!("the repeat reaches the box");
    };
    assert_eq!(searches(), 1, "the keyring's value is not handed out again");
    assert_eq!(ask.asked, Asked::One(Secret::KeyPassword));
    assert!(ask.again, "the box says the password was not accepted");
    assert!(ask.wired);
    done.try_send(Answer::Secrets {
        values: vec![Zeroizing::new("right".into())],
        remember: ask.remember.checked,
    })
    .unwrap();
    assert_eq!(key_password_of(reply(&rx)), "right");
    let state = &w.keyring.as_ref().unwrap().state;
    assert!(
        (state.lock().items.values()).all(|i| i.secret == "wrong"),
        "replaced once the connection is up"
    );
    connecting.set(ACTIVATED);
    reprisebus::testbus::until("the typed password replaces the stored one", || {
        state.lock().items.values().any(|i| i.secret == "right")
    });
    assert_eq!(state.lock().items.len(), 1);
}

#[test]
fn a_reconnect_after_the_activation_took_the_answer_is_no_repeat() {
    let Some(w) = world_with(Some(State::with(&[stored_key_password("pw")], false))) else {
        return;
    };
    let nm = saved(&w, tls_kept(), Fake::default());
    let ask = || get_setting(&w, &w.nm, tls_kept(), EAP, &[], USER_ASKS);
    assert_eq!(key_password_of(reply(&ask())), "pw");
    nm.set(ACTIVATED);
    // Past a few of the agent's settle checks.
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(
        key_password_of(reply(&ask())),
        "pw",
        "answered from the keyring again"
    );
    assert!(w.msgs.try_recv().is_err(), "no box");
}

fn wep_kept() -> Dict {
    let mut d = home("none");
    let wifi = d.get_mut(WIFI).unwrap();
    wifi.remove("psk-flags");
    wifi.insert("wep-key-flags".into(), OwnedVariant::from(1u32));
    wifi.insert("wep-key-type".into(), OwnedVariant::from(1u32));
    d
}

#[test]
fn a_wep_reconnect_after_its_activation_boxes_once() {
    let mut attributes = HashMap::from([
        ("xdg:schema".to_owned(), keyring::SCHEMA.to_owned()),
        ("connection-uuid".to_owned(), "u-1".to_owned()),
        ("setting-name".to_owned(), WIFI.to_owned()),
        ("setting-key".to_owned(), "wep-key0".to_owned()),
    ]);
    attributes.extend(bound(&wep_kept()));
    let kept = Stored {
        label: "Network secret for Home/802-11-wireless-security/wep-key0".into(),
        attributes,
        secret: "abcde".to_owned(),
    };
    let Some(w) = world_with(Some(State::with(&[kept], false))) else {
        return;
    };
    let nm = saved(&w, wep_kept(), Fake::default());
    let ask = || get_setting(&w, &w.nm, wep_kept(), WIFI, &[], USER_ASKS);
    let secrets = reply(&ask()).expect("the secrets");
    assert_eq!(
        String::try_from(secrets[WIFI]["wep-key0"].clone()).unwrap(),
        "abcde"
    );
    nm.set(ACTIVATED);
    std::thread::sleep(Duration::from_secs(1));
    let again = ask();
    let Ok(Msg::Get { ask: boxed, done }) = w.msgs.recv_timeout(Duration::from_secs(10)) else {
        panic!("the box asks again");
    };
    assert!(boxed.again, "the box says the key was not accepted");
    done.try_send(Answer::UserCanceled).unwrap();
    assert_eq!(reply(&again), error("UserCanceled"));
    let secrets = reply(&ask()).expect("the keyring answers the connect after the cancel");
    assert_eq!(
        String::try_from(secrets[WIFI]["wep-key0"].clone()).unwrap(),
        "abcde"
    );
    assert!(w.msgs.try_recv().is_err(), "no box");
}

#[test]
fn only_a_request_that_may_box_counts_a_repeat() {
    let Some(w) = world_with(Some(State::with(&[stored_key_password("pw")], false))) else {
        return;
    };
    let ask = |flags| get_setting(&w, &w.nm, tls_kept(), EAP, &[], flags);
    assert_eq!(key_password_of(reply(&ask(USER_ASKS))), "pw");
    for flags in [rules::ALLOW_INTERACTION, 0] {
        let from_keyring = key_password_of(reply(&ask(flags)));
        assert_eq!(
            from_keyring, "pw",
            "an autoconnect or a read, flags {flags:#x}"
        );
    }
    assert!(w.msgs.try_recv().is_err(), "no box");
    let _rx = ask(USER_ASKS);
    assert!(
        next_get(&w).again,
        "the record is still there for the user's retry"
    );
}

#[test]
fn a_never_saved_secret_asked_again_is_not_called_refused() {
    let Some(w) = world() else {
        return;
    };
    for _ in 0..2 {
        let rx = get_secrets(&w, &w.nm, home("wpa-psk"), USER_ASKS);
        let Ok(Msg::Get { ask, done }) = w.msgs.recv_timeout(Duration::from_secs(10)) else {
            panic!("the request reaches the box");
        };
        assert!(!ask.again);
        done.try_send(Answer::Secrets {
            values: vec![Zeroizing::new("hunter22".into())],
            remember: ask.remember.checked,
        })
        .unwrap();
        reply(&rx).unwrap();
    }
}

/// A request whose keyring lookup waits on an unlock prompt that stays up.
fn prompt_up() -> Option<(World, Receiver<Result<Dict, String>>)> {
    let state = State::with(&[stored_psk("hunter22")], true).hanging();
    let w = world_with(Some(state))?;
    let rx = get_secrets(&w, &w.nm, owned(None), USER_ASKS);
    reprisebus::testbus::until("the unlock prompt is up", || called(&w, "Prompt"));
    Some((w, rx))
}

#[test]
fn a_cancel_dismisses_the_unlock_prompt() {
    let Some((w, rx)) = prompt_up() else {
        return;
    };
    let path = OwnedObjectPath::try_from(CONNECTION).unwrap();
    let cancel = call(&w.nm, &w.to, "CancelGetSecrets", (path, WIFI));
    assert_eq!(reply(&cancel), Ok(Dict::new()));
    assert_eq!(reply(&rx), error("AgentCanceled"));
    assert!(called(&w, "Dismiss"));
    let Ok(Msg::Cancel(_)) = w.msgs.recv_timeout(Duration::from_secs(5)) else {
        panic!("the cancel reaches the model");
    };
    assert!(
        w.msgs.try_recv().is_err(),
        "no box for the cancelled request"
    );
}

#[test]
fn networkmanager_leaving_dismisses_the_unlock_prompt() {
    let Some((w, rx)) = prompt_up() else {
        return;
    };
    let (poster, _msgs) = repriseapp::Poster::channel(repriseapp::Waker::noop());
    w.owner.changed(None, &poster);
    assert_eq!(reply(&rx), error("AgentCanceled"));
    assert!(called(&w, "Dismiss"));
}

/// Answers the box of the request `rx` waits on with `key`, and returns the reply.
fn typed(w: &World, rx: &Receiver<Result<Dict, String>>, key: &str) -> String {
    let Ok(Msg::Get { done, .. }) = w.msgs.recv_timeout(Duration::from_secs(10)) else {
        panic!("the request reaches the box");
    };
    done.try_send(Answer::Secrets {
        values: vec![Zeroizing::new(key.into())],
        remember: true,
    })
    .unwrap();
    psk_of(reply(rx))
}

#[test]
fn a_key_typed_for_an_agent_owned_profile_is_stored() {
    let Some(w) = world_with(Some(State::default())) else {
        return;
    };
    let nm = saved(&w, owned(None), Fake::default());
    let rx = get_secrets(&w, &w.nm, owned(None), USER_ASKS);
    assert_eq!(typed(&w, &rx, "hunter22"), "hunter22");
    nm.set(ACTIVATED);
    let state = &w.keyring.as_ref().unwrap().state;
    reprisebus::testbus::until("the key is stored", || !state.lock().items.is_empty());
    assert_eq!(state.lock().items[&0], stored_psk("hunter22"));
}

#[test]
fn a_store_after_the_session_locked_leaves_the_keyring_locked() {
    let Some(w) = world_with(Some(State::with(&[], true))) else {
        return;
    };
    let nm = saved(&w, owned(None), Fake::default());
    let rx = get_secrets(&w, &w.nm, owned(None), USER_ASKS);
    let Ok(Msg::Get { done, .. }) = w.msgs.recv_timeout(Duration::from_secs(10)) else {
        panic!("the request reaches the box");
    };
    lock(&w.expected).facts = Some(Facts {
        locked: true,
        ..SEEN
    });
    done.try_send(Answer::Secrets {
        values: vec![Zeroizing::new("hunter22".into())],
        remember: true,
    })
    .unwrap();
    assert_eq!(psk_of(reply(&rx)), "hunter22");
    nm.set(ACTIVATED);
    reprisebus::testbus::until("the store gave up", || {
        let c = calls(&w);
        let at = |m: &str| c.iter().rposition(|x| x == m);
        at("CreateItem").is_some() && at("Close") > at("CreateItem")
    });
    assert!(!called(&w, "Unlock"), "{:?}", calls(&w));
    assert!(w.keyring.as_ref().unwrap().state.lock().items.is_empty());
}

#[test]
fn a_key_typed_for_an_ask_each_time_profile_is_not_stored() {
    let Some(w) = world_with(Some(State::default())) else {
        return;
    };
    let rx = get_secrets(&w, &w.nm, home("wpa-psk"), USER_ASKS);
    assert_eq!(typed(&w, &rx, "hunter22"), "hunter22");
    let save = call(&w.nm, &w.to, "SaveSecrets", (home("wpa-psk"), conn_path()));
    assert_eq!(reply(&save), Ok(Dict::new()));
    assert!(!called(&w, "CreateItem"), "{:?}", calls(&w));
}

fn conn_path() -> OwnedObjectPath {
    OwnedObjectPath::try_from(CONNECTION).unwrap()
}

fn keys(w: &World) -> Vec<(String, String)> {
    w.keyring.as_ref().unwrap().state.lock().keys()
}

#[test]
fn saves_follow_the_flags_and_a_delete_forgets_the_profile() {
    let Some(w) = world_with(Some(State::default())) else {
        return;
    };
    let save = |d: Dict| reply(&call(&w.nm, &w.to, "SaveSecrets", (anns(d), conn_path())));
    assert_eq!(save(owned(Some("hunter22"))), Ok(Dict::new()));
    assert_eq!(keys(&w), [("psk".into(), "hunter22".into())]);
    assert_eq!(save(owned(None)), Ok(Dict::new()));
    assert_eq!(keys(&w), [("psk".into(), "hunter22".into())], "kept");
    assert_eq!(save(home("wpa-psk")), Ok(Dict::new()));
    assert_eq!(keys(&w), [], "flags 2 deletes");
    assert_eq!(save(owned(Some("hunter22"))), Ok(Dict::new()));
    let delete = call(&w.nm, &w.to, "DeleteSecrets", (owned(None), conn_path()));
    assert_eq!(reply(&delete), Ok(Dict::new()));
    assert_eq!(keys(&w), []);
}

/// The digest Network Connections tells of the PSK `psk` typed for profile `u-1`.
fn typed_psk(psk: &str) -> String {
    reprisebus::netagent::typed_digest("u-1", WIFI, "psk", psk)
}

/// Calls `method` (`Typed` or `Untyped`) on the agent's expectations for `u-1` with `digests`.
fn tell(w: &World, method: &str, digests: &[String]) -> zbus::Result<zbus::Message> {
    let (path, iface) = (reprisebus::netagent::PATH, reprisebus::netagent::INTERFACE);
    let to = Some(w.to.as_str());
    zbus::block_on(w.nm.call_method(to, path, Some(iface), method, &("u-1", digests)))
}

/// SaveSecrets of `d` on `w`'s agent.
fn save_on(w: &World, d: Dict) {
    let save = reply(&call(&w.nm, &w.to, "SaveSecrets", (d, conn_path())));
    assert_eq!(save, Ok(Dict::new()));
}

#[test]
fn a_shared_profiles_save_keeps_a_key_only_when_network_connections_typed_its_value() {
    let Some(w) = world_with(Some(State::default())) else {
        return;
    };
    save_on(&w, owned(Some("hunter22")));
    assert_eq!(keys(&w), [], "NetworkManager's copy of a key isn't kept");
    tell(&w, "Typed", &[typed_psk("hunter22")]).unwrap();
    save_on(&w, owned(Some("hunter22")));
    assert_eq!(
        keys(&w),
        [("psk".into(), "hunter22".into())],
        "a typed key is kept"
    );
    w.keyring.as_ref().unwrap().state.lock().items.clear();
    save_on(&w, owned(Some("hunter22")));
    assert_eq!(keys(&w), [], "one save took the typed value");
}

/// B typed a key in Properties for a shared profile and cancelled the admin password box, or a
/// secret-less edit of the profile came between the announcement and its update, or the save
/// lands in another session's agent: the save that carries the key NetworkManager holds from
/// another user's connect keeps nothing, and the typed value still covers its own save.
#[test]
fn a_typed_value_covers_no_save_of_another_value() {
    let Some(w) = world_with(Some(State::default())) else {
        return;
    };
    tell(&w, "Typed", &[typed_psk("bs-key")]).unwrap();
    save_on(&w, owned(Some("as-key")));
    assert_eq!(keys(&w), [], "the other user's key isn't kept");
    save_on(&w, owned(Some("bs-key")));
    assert_eq!(keys(&w), [("psk".into(), "bs-key".into())]);
}

#[test]
fn a_value_withdrawn_after_a_failed_update_keeps_nothing() {
    let Some(w) = world_with(Some(State::default())) else {
        return;
    };
    tell(&w, "Typed", &[typed_psk("bs-key")]).unwrap();
    tell(&w, "Untyped", &[typed_psk("bs-key")]).unwrap();
    save_on(&w, owned(Some("bs-key")));
    assert_eq!(keys(&w), []);
}

#[test]
fn typed_refuses_what_isnt_a_profiles_digests() {
    let Some(w) = world_with(Some(State::default())) else {
        return;
    };
    let invalid = |r: zbus::Result<zbus::Message>| {
        let e = r.expect_err("refused");
        reprisebus::error::name(&e).is_some_and(|n| n.as_str().ends_with(".InvalidArgs"))
    };
    assert!(invalid(tell(&w, "Typed", &["psk".into()])), "a key name");
    let many: Vec<String> = (0..=model::TYPED_KEYS_MAX)
        .map(|i| format!("{i:064x}"))
        .collect();
    assert!(invalid(tell(&w, "Typed", &many)), "past the cap");
    assert!(invalid(tell(&w, "Untyped", &["".into()])));
}

/// A user with modify rights makes a shared profile theirs (`connection.permissions`) after
/// another user connected last: the save carries that user's key, though the profile now reads
/// as this user's.
#[test]
fn a_save_that_makes_a_shared_profile_this_users_keeps_no_merged_key() {
    let Some(w) = world_with(Some(State::default())) else {
        return;
    };
    let _nm = saved(&w, owned(None), Fake::default());
    zbus::block_on(serve(&w.nm, SETTINGS_PATH, ByUuid));
    zbus::block_on(scan_shared(&w._agent, (&w.expected, None), "ann"));
    save_on(&w, anns(owned(Some("as-key"))));
    assert_eq!(keys(&w), [], "the other user's key isn't kept");
    tell(&w, "Typed", &[typed_psk("anns-key")]).unwrap();
    save_on(&w, anns(owned(Some("anns-key"))));
    assert_eq!(keys(&w), [("psk".into(), "anns-key".into())]);
}

fn scratch_marks(name: &str) -> seen_shared::Writer {
    seen_shared::Writer::new(statefile::scratch(
        &format!("marks-{name}"),
        "netagent-shared",
    ))
}

/// The folder of [`scratch_marks`] `name`.
fn marks_dir(name: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("netagent-{}-marks-{name}", std::process::id()))
}

/// Marks in memory every uuid in `marks`.
fn load_shared(expected: &Shared, marks: &seen_shared::Writer) {
    for uuid in seen_shared::load(&marks.file()).unwrap() {
        lock(expected).shared(&uuid, true);
    }
}

/// The profile turned this user's after the agent saw it shared, and the agent restarted.
#[test]
fn a_profile_seen_shared_before_a_restart_keeps_no_merged_key_after_it() {
    let at = scratch_marks("restart");
    {
        let Some(w) = world_with(Some(State::default())) else {
            return;
        };
        let _nm = saved(&w, owned(None), Fake::default());
        zbus::block_on(serve(&w.nm, SETTINGS_PATH, ByUuid));
        let written = zbus::block_on(scan_shared(&w._agent, (&w.expected, Some(&at)), "ann"));
        let _ = written.unwrap().recv_blocking();
        assert_eq!(
            seen_shared::load(&at.file()).unwrap(),
            ["u-1"],
            "the mark is kept"
        );
    }
    let Some(w) = world_with(Some(State::default())) else {
        return;
    };
    load_shared(&w.expected, &at);
    save_on(&w, anns(owned(Some("as-key"))));
    assert_eq!(keys(&w), [], "the other user's key isn't kept");
}

/// The marks' file is locked past every try: the reply waits for the write only so long, and the
/// write lands once the lock is let go.
#[test]
fn a_mark_write_that_stalls_does_not_hold_the_reply() {
    let at = scratch_marks("stalled-reply");
    let held = at.file().lock().unwrap();
    let expected = Shared::default();
    let start = Instant::now();
    assert!(zbus::block_on(mark(&expected, Some(&at), "u-1", true)));
    let took = start.elapsed();
    assert!(took < HOME_WAIT + Duration::from_secs(1), "{took:?}");
    assert_eq!(lock(&expected).shared_marks(), ["u-1"], "kept in memory");
    drop(held);
    reprisebus::testbus::until("the stalled write lands", || {
        seen_shared::load(&at.file()).unwrap() == ["u-1"]
    });
}

/// The state folder answers only after the start stopped waiting: until then every profile counts
/// as shared, and the marks seen meanwhile are written beside the ones read.
#[test]
fn a_state_folder_read_late_counts_every_profile_shared_until_it_lands() {
    let home = marks_dir("late-home");
    let _ = std::fs::remove_dir_all(&home);
    let dir = statefile::dir(&home);
    std::fs::create_dir_all(&dir).unwrap();
    let machine = "c".repeat(32);
    std::fs::write(dir.join(format!("netagent-shared-{machine}")), "u-old\n").unwrap();
    let kept = Kept::new(Shared::default());
    let (answer, answered) = std::sync::mpsc::channel::<()>();
    let (at, id) = (home.clone(), machine.clone());
    let read = move || {
        let _ = answered.recv();
        open_state(Some(at), Some(id))
    };
    let Err(late) = kept.read(read, Duration::from_millis(50)) else {
        panic!("the read lands only once answered");
    };
    assert!(
        lock(&kept.expected).counts_shared("u-any"),
        "fail closed meanwhile"
    );
    lock(&kept.expected).shared("u-new", true);
    let written = kept.marks.queue(["u-new".to_owned()]);
    answer.send(()).unwrap();
    assert!(kept.apply(late.recv_blocking().unwrap()).is_some());
    assert!(!lock(&kept.expected).counts_shared("u-any"));
    let mut marked = lock(&kept.expected).shared_marks();
    marked.sort();
    assert_eq!(marked, ["u-new", "u-old"]);
    let _ = written.recv_blocking();
    let file = std::fs::read_to_string(dir.join(format!("netagent-shared-{machine}"))).unwrap();
    assert_eq!(file, "u-old\nu-new\n", "merged, not replaced");
    let _ = std::fs::remove_dir_all(&home);
}

/// While the marks are unknown, a save keeps only values typed for it.
#[test]
fn a_save_while_the_marks_are_unknown_keeps_no_merged_key() {
    let Some(w) = world_with(Some(State::default())) else {
        return;
    };
    lock(&w.expected).marks_unknown = true;
    save_on(&w, anns(owned(Some("as-key"))));
    assert_eq!(keys(&w), [], "a key NetworkManager carried isn't kept");
    lock(&w.expected).marks_unknown = false;
    save_on(&w, anns(owned(Some("as-key"))));
    assert_eq!(keys(&w).len(), 1, "kept once the marks are known");
}

/// Another user planted the state folder as a link to theirs: the agent keeps no marks and no
/// notes rather than reading or writing through it.
#[test]
fn a_linked_state_folder_keeps_no_marks_or_notes() {
    let home = marks_dir("linked-home");
    let _ = std::fs::remove_dir_all(&home);
    let theirs = home.join("theirs");
    std::fs::create_dir_all(&theirs).unwrap();
    let machine = "0123456789abcdef0123456789abcdef";
    std::fs::write(
        theirs.join(format!("netagent-pins-{machine}")),
        "u-1 802-1x pin\n",
    )
    .unwrap();
    std::os::unix::fs::symlink(&theirs, statefile::dir(&home)).unwrap();
    let state = open_state(Some(home.clone()), Some(machine.into()));
    assert!(state.marks.is_none() && state.notes.is_none(), "unknown");
    let kept = Kept::new(Shared::default());
    assert!(kept.apply(state).is_none());
    assert!(lock(&kept.expected).counts_shared("u-any"), "fails closed");
    let left: Vec<_> = (std::fs::read_dir(&theirs).unwrap())
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(
        left.len(),
        1,
        "nothing is written through the link: {left:?}"
    );
    let _ = std::fs::remove_dir_all(&home);
}

/// The marks written before they were kept per computer count, and another computer's files are
/// read by no one here.
#[test]
fn the_state_read_at_start_is_this_computers_and_the_marks_from_before() {
    let home = marks_dir("start-home");
    let _ = std::fs::remove_dir_all(&home);
    let dir = statefile::dir(&home);
    std::fs::create_dir_all(&dir).unwrap();
    let (here, there) = ("a".repeat(32), "b".repeat(32));
    std::fs::write(dir.join("netagent-shared"), "u-old\nu-1\n").unwrap();
    std::fs::write(dir.join(format!("netagent-shared-{here}")), "u-1\n").unwrap();
    std::fs::write(dir.join(format!("netagent-shared-{there}")), "u-there\n").unwrap();
    std::fs::write(
        dir.join(format!("netagent-pins-{here}")),
        "u-1 802-1x pin\n",
    )
    .unwrap();
    std::fs::write(
        dir.join(format!("netagent-pins-{there}")),
        "u-2 802-1x pin\n",
    )
    .unwrap();
    let state = open_state(Some(home.clone()), Some(here));
    assert_eq!(state.marks.unwrap().1, ["u-1", "u-old"]);
    let noted = state.notes.unwrap().1;
    let noted: Vec<_> = noted.iter().map(|p| p.uuid.as_str()).collect();
    assert_eq!(noted, ["u-1"]);
    let _ = std::fs::remove_dir_all(&home);
}

/// Each kind of state that isn't known or empty keeps every profile shared and writes no mark:
/// an error opening the folder, a lock that isn't this user's file, a marks file that can't be
/// read. A fresh folder is empty, and clears it.
#[test]
fn an_unknown_state_keeps_every_profile_shared_and_writes_no_mark() {
    use std::os::unix::fs::{FileTypeExt, PermissionsExt};
    let machine = "d".repeat(32);
    let unknown = |home: &std::path::Path| {
        let kept = Kept::new(Shared::default());
        kept.apply(open_state(Some(home.to_owned()), Some(machine.clone())));
        let marked = lock(&kept.expected).counts_shared("u-any");
        // The write takes the lock on a thread of its own, creating the lock file; it must end
        // before the test replaces that file.
        let _ = kept.marks.queue(["u-1".to_owned()]).recv_blocking();
        marked && !kept.marks.has_file()
    };
    let home = marks_dir("unknown-home");
    let _ = std::fs::remove_dir_all(&home);
    std::fs::write(&home, "").unwrap();
    assert!(
        unknown(&home),
        "the state home is a file: the folder can't be opened"
    );
    std::fs::remove_file(&home).unwrap();
    assert!(!unknown(&home), "a fresh folder is empty");
    let dir = statefile::dir(&home);
    let lock_at = dir.join(format!(".netagent-shared-{machine}.lock"));
    std::fs::remove_file(&lock_at).unwrap();
    let c = std::ffi::CString::new(lock_at.as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: a NUL-terminated path.
    let made = unsafe { libc::mkfifo(c.as_ptr(), 0o600) };
    let err = std::io::Error::last_os_error();
    assert_eq!(made, 0, "a fifo at the lock path: {err}");
    assert!(unknown(&home), "a lock that isn't this user's regular file");
    assert!(
        std::fs::symlink_metadata(&lock_at)
            .unwrap()
            .file_type()
            .is_fifo(),
        "left alone"
    );
    std::fs::remove_file(&lock_at).unwrap();
    let marks_at = dir.join(format!("netagent-shared-{machine}"));
    std::fs::write(&marks_at, "u-old\n").unwrap();
    std::fs::set_permissions(&marks_at, std::fs::Permissions::from_mode(0o000)).unwrap();
    // SAFETY: geteuid has no preconditions and cannot fail.
    if unsafe { libc::geteuid() } != 0 {
        assert!(unknown(&home), "a marks file that can't be read");
    }
    let _ = std::fs::remove_dir_all(&home);
}

/// A profile NetworkManager hid from this user is given to them: another user may have connected
/// with it, so its save keeps no key NetworkManager carried.
#[test]
fn a_profile_hidden_from_this_user_and_then_given_to_them_is_marked() {
    let Some(w) = world_with(Some(State::default())) else {
        return;
    };
    zbus::block_on(serve(&w.nm, CONNECTION, HiddenProfile));
    zbus::block_on(serve(&w.nm, SETTINGS_PATH, ByUuid));
    zbus::block_on(scan_shared(&w._agent, (&w.expected, None), "ann"));
    assert_eq!(lock(&w.expected).shared_marks(), [] as [String; 0]);
    let removed = w.nm.object_server().remove::<HiddenProfile, _>(CONNECTION);
    assert!(zbus::block_on(removed).unwrap());
    let _nm = saved(&w, anns(owned(None)), Fake::default());
    let fresh = Shared::default();
    let nm = w.nm.unique_name().unwrap().to_string();
    lock(&fresh).hidden(&nm, CONNECTION);
    let marked = zbus::block_on(mark_shared(&w._agent, &fresh, "ann", CONNECTION));
    assert_eq!(
        marked.as_deref(),
        Some("u-1"),
        "marked once it reads as ann's"
    );
    save_on(&w, anns(owned(Some("bs-key"))));
    assert_eq!(keys(&w), [], "the key another user gave isn't kept");
    assert_eq!(lock(&w.expected).shared_marks(), ["u-1"]);
}

/// A profile NetworkManager hides from this user.
struct HiddenProfile;

#[zbus::interface(name = "org.freedesktop.NetworkManager.Settings.Connection")]
impl HiddenProfile {
    fn get_settings(&self) -> Result<Dict, SettingsError> {
        Err(SettingsError::PermissionDenied("not visible".into()))
    }
}

#[test]
fn only_the_marks_of_profiles_networkmanager_no_longer_has_are_dropped() {
    let Some(w) = world_with(Some(State::default())) else {
        return;
    };
    zbus::block_on(serve(&w.nm, SETTINGS_PATH, ByUuid));
    let at = scratch_marks("prune");
    let all = ["u-1", "u-2", "u-hidden"].map(String::from);
    seen_shared::write(&at.file(), &all, &[]).unwrap();
    load_shared(&w.expected, &at);
    let pruned = zbus::block_on(prune_shared(&w._agent, (&w.expected, Some(&at))));
    let _ = pruned.unwrap().recv_blocking();
    let mut marked = lock(&w.expected).shared_marks();
    marked.sort();
    assert_eq!(
        marked,
        ["u-1", "u-hidden"],
        "a profile hidden from this user stays marked"
    );
    assert_eq!(seen_shared::load(&at.file()).unwrap(), ["u-1", "u-hidden"]);
}

#[test]
fn a_profile_asked_for_while_shared_keeps_no_merged_key_once_it_is_this_users() {
    let Some(w) = world_with(Some(State::default())) else {
        return;
    };
    let rx = get_secrets(&w, &w.nm, owned(None), USER_ASKS);
    typed(&w, &rx, "bs-key");
    save_on(&w, anns(owned(Some("as-key"))));
    let kept = keys(&w);
    assert!(
        !kept.iter().any(|(_, v)| v == "as-key"),
        "the other user's key isn't kept: {kept:?}"
    );
}

/// A profile another program shares while the agent runs is marked from NetworkManager's
/// `Updated` signal.
#[test]
fn a_profile_shared_while_the_agent_runs_is_marked_from_its_update() {
    let Some(w) = world_with(Some(State::default())) else {
        return;
    };
    let nm = saved(&w, anns(owned(None)), Fake::default());
    zbus::block_on(serve(&w.nm, SETTINGS_PATH, ByUuid));
    let (conn, shared) = (w._agent.clone(), w.expected.clone());
    let (scanned, first_scan) = async_channel::bounded::<()>(1);
    std::thread::spawn(move || {
        zbus::block_on(follow_shared(&conn, (&shared, None), "ann", scanned));
    });
    let _ = first_scan.recv_blocking();
    assert_eq!(lock(&w.expected).shared_marks(), Vec::<String>::new());
    *nm.settings.lock().unwrap() = owned(None);
    let iface = "org.freedesktop.NetworkManager.Settings.Connection";
    zbus::block_on(w.nm.emit_signal(None::<()>, CONNECTION, iface, "Updated", &())).unwrap();
    reprisebus::testbus::until("the shared profile is marked", || {
        lock(&w.expected).shared_marks() == ["u-1"]
    });
}

/// A second profile, at [`SECOND`], whose `GetSettings` gives what the test puts there.
struct Plain(Arc<Mutex<Dict>>);

#[zbus::interface(name = "org.freedesktop.NetworkManager.Settings.Connection")]
impl Plain {
    fn get_settings(&self) -> Dict {
        self.0.lock().unwrap().clone()
    }
}

const SECOND: &str = "/org/freedesktop/NetworkManager/Settings/4";

/// `d` as the profile with uuid `uuid`.
fn with_uuid(mut d: Dict, uuid: &str) -> Dict {
    let v = OwnedVariant::try_from(Variant::from(uuid)).unwrap();
    d.get_mut("connection").unwrap().insert("uuid".into(), v);
    d
}

/// The marks' file stays locked, so their writes stall: the profile signals are still read as
/// they come, and a profile shared after the first one is marked too.
#[test]
fn a_stalled_mark_write_does_not_hold_back_the_next_profile_signal() {
    let Some(w) = world_with(Some(State::default())) else {
        return;
    };
    let nm = saved(&w, anns(owned(None)), Fake::default());
    let second = Arc::new(Mutex::new(with_uuid(anns(owned(None)), "u-4")));
    zbus::block_on(serve(&w.nm, SECOND, Plain(second.clone())));
    zbus::block_on(serve(&w.nm, SETTINGS_PATH, ByUuid));
    let at = scratch_marks("stalled-signals");
    let held = at.file().lock().unwrap();
    let (conn, shared, marks) = (w._agent.clone(), w.expected.clone(), at.clone());
    let (scanned, first_scan) = async_channel::bounded::<()>(1);
    std::thread::spawn(move || {
        zbus::block_on(follow_shared(
            &conn,
            (&shared, Some(&marks)),
            "ann",
            scanned,
        ));
    });
    let _ = first_scan.recv_blocking();
    *nm.settings.lock().unwrap() = owned(None);
    *second.lock().unwrap() = with_uuid(owned(None), "u-4");
    let iface = "org.freedesktop.NetworkManager.Settings.Connection";
    let start = Instant::now();
    for path in [CONNECTION, SECOND] {
        zbus::block_on(w.nm.emit_signal(None::<()>, path, iface, "Updated", &())).unwrap();
    }
    reprisebus::testbus::until("both profiles are marked", || {
        lock(&w.expected).shared_marks().len() == 2
    });
    let took = start.elapsed();
    assert!(
        took < statefile::LOCK_WAIT,
        "the second waited for the first's write: {took:?}"
    );
    drop(held);
}

#[test]
fn a_profile_seen_shared_in_a_request_keeps_no_merged_key_once_it_is_this_users() {
    let Some(w) = world_with(Some(State::default())) else {
        return;
    };
    save_on(&w, owned(Some("as-key")));
    save_on(&w, anns(owned(Some("as-key"))));
    assert_eq!(keys(&w), []);
}

#[test]
fn a_save_of_a_type_this_agent_doesnt_keep_goes_to_the_next_agent() {
    let Some(w) = world_with(Some(State::default())) else {
        return;
    };
    let mut d = owned(Some("1234"));
    let kind = OwnedVariant::try_from(Variant::from("infiniband")).unwrap();
    d.get_mut("connection").unwrap().insert("type".into(), kind);
    let save = call(&w.nm, &w.to, "SaveSecrets", (d, conn_path()));
    assert_eq!(reply(&save), error("Failed"));
}

#[test]
fn without_a_secret_service_boxes_work_and_saves_go_on() {
    let Some(w) = world() else {
        return;
    };
    let rx = get_secrets(&w, &w.nm, owned(None), USER_ASKS);
    assert_eq!(typed(&w, &rx, "hunter22"), "hunter22");
    let save = |d: Dict| reply(&call(&w.nm, &w.to, "SaveSecrets", (d, conn_path())));
    assert_eq!(save(home("wpa-psk")), Ok(Dict::new()), "nothing to keep");
    assert_eq!(save(owned(Some("hunter22"))), error("Failed"));
    let delete = call(
        &w.nm,
        &w.to,
        "DeleteSecrets",
        (home("wpa-psk"), conn_path()),
    );
    assert_eq!(reply(&delete), Ok(Dict::new()));
}

#[test]
fn a_first_joins_save_unlocks_the_keyring_and_the_lookup_after_it_reads_the_key() {
    let (open, gate) = async_channel::bounded(1);
    let Some(w) = world_with(Some(State::with(&[], true).gated(gate))) else {
        return;
    };
    lock(&w.expected).expect("u-1", Instant::now());
    let save = call(
        &w.nm,
        &w.to,
        "SaveSecrets",
        (anns(owned(Some("hunter22"))), conn_path()),
    );
    reprisebus::testbus::until("the save's prompt is up", || called(&w, "Prompt"));
    let searches = || w.keyring.as_ref().unwrap().state.lock().searches.len();
    let before = searches();
    let rx = get_secrets(&w, &w.nm, anns(owned(None)), USER_ASKS);
    assert!(
        rx.recv_timeout(Duration::from_millis(300)).is_err(),
        "the lookup waits for the save"
    );
    assert_eq!(
        searches(),
        before,
        "the lookup has not read the keyring yet"
    );
    open.try_send(()).unwrap();
    assert_eq!(reply(&save), Ok(Dict::new()));
    assert_eq!(keys(&w), [("psk".into(), "hunter22".into())]);
    assert_eq!(psk_of(reply(&rx)), "hunter22");
    assert!(w.msgs.try_recv().is_err(), "no box");
}

#[test]
fn a_save_for_a_connection_nobody_here_starts_leaves_a_locked_keyring_locked() {
    let Some(w) = world_with(Some(State::with(&[], true))) else {
        return;
    };
    let save = call(
        &w.nm,
        &w.to,
        "SaveSecrets",
        (anns(owned(Some("hunter22"))), conn_path()),
    );
    assert_eq!(reply(&save), error("Failed"));
    assert!(!called(&w, "Prompt"), "{:?}", calls(&w));
}

#[test]
fn a_save_waits_for_the_store_of_its_uuid_ahead_of_it() {
    let state = State::with(&[], true).hanging();
    let Some(w) = world_with(Some(state)) else {
        return;
    };
    let nm = saved(&w, owned(None), Fake::default());
    let rx = get_secrets(&w, &w.nm, owned(None), USER_ASKS);
    assert_eq!(typed(&w, &rx, "hunter22"), "hunter22");
    nm.set(ACTIVATED);
    reprisebus::testbus::until("the store's prompt is up", || called(&w, "Prompt"));
    let save = call(&w.nm, &w.to, "SaveSecrets", (home("wpa-psk"), conn_path()));
    assert!(
        save.recv_timeout(Duration::from_millis(300)).is_err(),
        "the save waits for the store"
    );
    let (poster, _msgs) = repriseapp::Poster::channel(repriseapp::Waker::noop());
    let nm = w.owner.lock().name.clone();
    w.owner.changed(nm, &poster);
    assert_eq!(reply(&save), Ok(Dict::new()));
    let calls = calls(&w);
    let dismissed = calls
        .iter()
        .position(|c| c == "Dismiss")
        .expect("dismissed");
    let searched = calls
        .iter()
        .rposition(|c| c == "SearchItems")
        .expect("searched");
    assert!(dismissed < searched, "{calls:?}");
}

#[test]
fn a_screen_lock_dismisses_the_prompt_of_a_store() {
    let Some(w) = world_with(Some(State::with(&[], true).hanging())) else {
        return;
    };
    let nm = saved(&w, owned(None), Fake::default());
    let rx = get_secrets(&w, &w.nm, owned(None), USER_ASKS);
    assert_eq!(typed(&w, &rx, "hunter22"), "hunter22");
    nm.set(ACTIVATED);
    reprisebus::testbus::until("the store's unlock prompt is up", || called(&w, "Prompt"));
    lock(&w.expected).facts = Some(Facts {
        locked: true,
        ..SEEN
    });
    reprisebus::testbus::until("the prompt is dismissed", || called(&w, "Dismiss"));
}

#[test]
fn the_stores_prompt_in_a_session_behind_its_seat_outlasts_the_activation() {
    let Some(w) = world_with(Some(State::with(&[], true).hanging())) else {
        return;
    };
    let nm = saved(&w, owned(None), Fake::default());
    {
        let mut e = lock(&w.expected);
        e.facts = Some(Facts {
            in_front: false,
            ..SEEN
        });
        e.expect("u-1", Instant::now());
        e.read(&HashSet::from(["u-1".to_owned()]), Instant::now());
    }
    let rx = get_secrets(&w, &w.nm, owned(None), USER_ASKS);
    assert_eq!(typed(&w, &rx, "hunter22"), "hunter22");
    nm.set(ACTIVATED);
    reprisebus::testbus::until("the store's unlock prompt is up", || called(&w, "Prompt"));
    lock(&w.expected).read(&HashSet::new(), Instant::now());
    std::thread::sleep(PROMPT_CHECK * 4);
    assert!(
        !called(&w, "Dismiss"),
        "the prompt stays up: {:?}",
        calls(&w)
    );
}

#[test]
fn a_key_answered_after_its_cancel_is_not_stored() {
    let Some(w) = world_with(Some(State::default())) else {
        return;
    };
    let rx = get_secrets(&w, &w.nm, owned(None), USER_ASKS);
    let Ok(Msg::Get { done, .. }) = w.msgs.recv_timeout(Duration::from_secs(10)) else {
        panic!("the request reaches the box");
    };
    let cancel = call(&w.nm, &w.to, "CancelGetSecrets", (conn_path(), WIFI));
    assert_eq!(reply(&cancel), Ok(Dict::new()));
    done.try_send(Answer::Secrets {
        values: vec![Zeroizing::new("hunter22".into())],
        remember: true,
    })
    .unwrap();
    assert_eq!(psk_of(reply(&rx)), "hunter22");
    let save = call(&w.nm, &w.to, "SaveSecrets", (owned(None), conn_path()));
    assert_eq!(reply(&save), Ok(Dict::new()));
    assert!(!called(&w, "CreateItem"), "{:?}", calls(&w));
}

#[test]
fn a_screen_lock_during_the_lookups_prompt_cancels_the_request() {
    let Some((w, rx)) = prompt_up() else {
        return;
    };
    lock(&w.expected).facts = Some(Facts {
        locked: true,
        ..SEEN
    });
    assert_eq!(reply(&rx), error("UserCanceled"));
    assert!(called(&w, "Dismiss"));
    assert!(w.msgs.try_recv().is_err(), "no box");
}

#[test]
fn no_unlock_prompt_for_a_connection_another_session_expects() {
    let state = State::with(&[stored_psk("hunter22")], true).hanging();
    let Some(w) = world_with(Some(state)) else {
        return;
    };
    let (_other, theirs) = zbus::block_on(expectations(&w._bus.1, "8"));
    lock(&theirs).expect("u-1", Instant::now());
    let rx = get_secrets(&w, &w.nm, owned(None), USER_ASKS);
    assert_eq!(reply(&rx), error("NoSecrets"));
    assert!(!called(&w, "Prompt"), "{:?}", calls(&w));
}

#[test]
fn a_session_going_inactive_during_the_lookups_prompt_leaves_the_request_to_the_model() {
    let Some((w, rx)) = prompt_up() else {
        return;
    };
    lock(&w.expected).facts = Some(Facts {
        active: false,
        ..SEEN
    });
    let Ok(Msg::Get { done, .. }) = w.msgs.recv_timeout(Duration::from_secs(10)) else {
        panic!("the request goes on to the model");
    };
    assert!(called(&w, "Dismiss"));
    done.try_send(Answer::NoSecrets(Refusal::Inactive)).unwrap();
    assert_eq!(reply(&rx), error("NoSecrets"));
}

#[derive(Debug, DBusError)]
#[zbus(prefix = "org.freedesktop.NetworkManager.Settings")]
enum SettingsError {
    #[zbus(error)]
    ZBus(zbus::Error),
    VersionIdMismatch(String),
    PermissionDenied(String),
    InvalidConnection(String),
}

/// One `Update2` the profile got: its settings, flags and `version-id`, and the activation's state
/// as it came.
struct Update {
    settings: Dict,
    flags: u32,
    version: Option<u64>,
    state: u32,
}

/// NetworkManager's profile at [`CONNECTION`]: `GetSettings` gives `settings`, which a written
/// `Update2` replaces, and each `Update2` is sent on. The first `raced` updates find the profile
/// edited since its `VersionId` was read; with `refused`, polkit refuses every update (the first
/// `refusals` without it), and with `kept_meanwhile` another writer makes the key agent-owned as
/// it does. The `pin_kept_after_read`th read is followed by another writer making the card PIN
/// agent-owned.
struct SavedProfile {
    settings: Arc<Mutex<Dict>>,
    updates: Sender<Update>,
    state: Arc<AtomicU32>,
    version: AtomicU64,
    raced: AtomicU32,
    refused: bool,
    refusals: AtomicU32,
    kept_meanwhile: bool,
    pin_kept_after_read: u32,
    reads: Arc<AtomicU32>,
}

#[zbus::interface(name = "org.freedesktop.NetworkManager.Settings.Connection")]
impl SavedProfile {
    #[zbus(property)]
    fn version_id(&self) -> u64 {
        self.version.load(Ordering::Relaxed)
    }

    fn get_settings(&self) -> Dict {
        let read = self.reads.fetch_add(1, Ordering::Relaxed) + 1;
        let mut settings = self.settings.lock().unwrap();
        let got = settings.clone();
        if read == self.pin_kept_after_read {
            let flags = OwnedVariant::from(rules::AGENT_OWNED);
            let eap = settings.get_mut(EAP).unwrap();
            eap.insert("client-cert-password-flags".into(), flags);
        }
        got
    }

    fn update2(
        &self,
        settings: Dict,
        flags: u32,
        args: HashMap<String, OwnedVariant>,
    ) -> Result<HashMap<String, OwnedVariant>, SettingsError> {
        let version = args.get("version-id").and_then(|v| u64::try_from(v).ok());
        let state = self.state.load(Ordering::Relaxed);
        let update = Update {
            settings: settings.clone(),
            flags,
            version,
            state,
        };
        let _ = self.updates.send(update);
        if self.raced.load(Ordering::Relaxed) > 0 {
            self.raced.fetch_sub(1, Ordering::Relaxed);
            self.version.fetch_add(1, Ordering::Relaxed);
        }
        if version != Some(self.version.load(Ordering::Relaxed)) {
            return Err(SettingsError::VersionIdMismatch("changed".into()));
        }
        let refused_once = (self.refusals)
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1))
            .is_ok();
        if self.refused || refused_once {
            if self.kept_meanwhile {
                let mut saved = self.settings.lock().unwrap();
                let flags = OwnedVariant::from(rules::AGENT_OWNED);
                saved
                    .get_mut(WIFI)
                    .unwrap()
                    .insert("psk-flags".into(), flags);
            }
            return Err(SettingsError::PermissionDenied("not allowed".into()));
        }
        *self.settings.lock().unwrap() = settings;
        Ok(HashMap::new())
    }
}

/// NetworkManager's root object, listing the active connections the test puts there; counts the
/// reads of the list.
struct Actives {
    list: Arc<Mutex<Vec<OwnedObjectPath>>>,
    reads: Arc<AtomicU32>,
}

#[zbus::interface(name = "org.freedesktop.NetworkManager")]
impl Actives {
    #[zbus(property)]
    fn active_connections(&self) -> Vec<OwnedObjectPath> {
        self.reads.fetch_add(1, Ordering::Relaxed);
        self.list.lock().unwrap().clone()
    }
}

/// An activation of the profile at its path, in the state the test sets.
struct Activation(Arc<AtomicU32>, &'static str);

#[zbus::interface(name = "org.freedesktop.NetworkManager.Connection.Active")]
impl Activation {
    #[zbus(property)]
    fn state(&self) -> u32 {
        self.0.load(Ordering::Relaxed)
    }

    #[zbus(property)]
    fn connection(&self) -> OwnedObjectPath {
        OwnedObjectPath::try_from(self.1).unwrap()
    }
}

/// An object at an activation's path that lacks its interface, so a read of it fails.
struct Unreadable;

#[zbus::interface(name = "org.freedesktop.NetworkManager.Test.Unreadable")]
impl Unreadable {}

/// `d` as a profile only ann may use, as NetworkManager reads it back.
fn anns(mut d: Dict) -> Dict {
    let perms = OwnedVariant::try_from(Variant::from(vec!["user:ann:"])).unwrap();
    let conn = d.get_mut("connection").unwrap();
    conn.insert("permissions".into(), perms);
    d
}

/// How [`saved`]'s profile answers: see [`SavedProfile`].
#[derive(Default)]
struct Fake {
    raced: u32,
    refused: bool,
    refusals: u32,
    kept_meanwhile: bool,
    pin_kept_after_read: u32,
}

/// The profile [`saved`] serves: each update, the state of its activation at [`ACTIVE`]
/// (activating at first), and the reads of the active connections and of the profile.
struct Saved {
    nm: zbus::Connection,
    settings: Arc<Mutex<Dict>>,
    updates: Receiver<Update>,
    state: Arc<AtomicU32>,
    actives: Arc<Mutex<Vec<OwnedObjectPath>>>,
    listed: Arc<AtomicU32>,
    reads: Arc<AtomicU32>,
}

const DEACTIVATED: u32 = 4;
const ACTIVE_2: &str = "/org/freedesktop/NetworkManager/ActiveConnection/2";
const ACTIVE_3: &str = "/org/freedesktop/NetworkManager/ActiveConnection/3";
const OTHER_CONNECTION: &str = "/org/freedesktop/NetworkManager/Settings/4";

impl Saved {
    fn update(&self) -> Update {
        (self.updates.recv_timeout(Duration::from_secs(10))).expect("the profile is updated")
    }

    fn no_update(&self) {
        let got = self.updates.recv_timeout(Duration::from_millis(800));
        assert!(got.is_err(), "no update");
    }

    fn set(&self, state: u32) {
        self.state.store(state, Ordering::Relaxed);
    }

    /// Sets the profile's Wi-Fi key flags, as an edit elsewhere does.
    fn psk_flags(&self, flags: u32) {
        let mut settings = self.settings.lock().unwrap();
        let wifi = settings.get_mut(WIFI).unwrap();
        wifi.insert("psk-flags".into(), OwnedVariant::from(flags));
    }

    /// Lists another activation of the profile at `path`, in `state`.
    fn activate(&self, path: &str, state: u32) -> Arc<AtomicU32> {
        self.activate_of(path, CONNECTION, state)
    }

    /// Lists an activation at `path` of the profile at `profile`, in `state`.
    fn activate_of(&self, path: &str, profile: &'static str, state: u32) -> Arc<AtomicU32> {
        let state = Arc::new(AtomicU32::new(state));
        zbus::block_on(serve(&self.nm, path, Activation(state.clone(), profile)));
        let path = OwnedObjectPath::try_from(path).unwrap();
        self.actives.lock().unwrap().push(path);
        state
    }

    /// Leaves the activation at `path` listed with reads that fail, as a busy NetworkManager's
    /// can, until [`Saved::readable`].
    fn unreadable(&self, path: &str) {
        let server = self.nm.object_server();
        zbus::block_on(server.remove::<Activation, _>(path)).unwrap();
        zbus::block_on(serve(&self.nm, path, Unreadable));
    }

    /// Serves the activation at `path` of the profile again, in `state`.
    fn readable(&self, path: &str, state: Arc<AtomicU32>) {
        let server = self.nm.object_server();
        zbus::block_on(server.remove::<Unreadable, _>(path)).unwrap();
        zbus::block_on(serve(&self.nm, path, Activation(state, CONNECTION)));
    }

    /// Takes the activation at `path` off the bus and the list.
    fn gone(&self, path: &str) {
        let server = self.nm.object_server();
        zbus::block_on(server.remove::<Activation, _>(path)).unwrap();
        self.actives.lock().unwrap().retain(|p| p.as_str() != path);
    }
}

/// Serves `settings` as the profile at [`CONNECTION`], at version 7, answering as `fake` says,
/// with its activation at [`ACTIVE`].
fn saved(w: &World, settings: Dict, fake: Fake) -> Saved {
    saved_on(&w.nm, settings, fake)
}

/// [`saved`], served by `nm`.
fn saved_on(nm: &zbus::Connection, settings: Dict, fake: Fake) -> Saved {
    let (updates, rx) = channel();
    let reads = Arc::new(AtomicU32::new(0));
    let settings = Arc::new(Mutex::new(settings));
    let iface = SavedProfile {
        settings: settings.clone(),
        updates,
        state: Arc::new(AtomicU32::new(0)),
        version: AtomicU64::new(7),
        raced: AtomicU32::new(fake.raced),
        refused: fake.refused,
        refusals: AtomicU32::new(fake.refusals),
        kept_meanwhile: fake.kept_meanwhile,
        pin_kept_after_read: fake.pin_kept_after_read,
        reads: reads.clone(),
    };
    let actives = Arc::new(Mutex::new(Vec::new()));
    let listed = Arc::new(AtomicU32::new(0));
    let root = Actives {
        list: actives.clone(),
        reads: listed.clone(),
    };
    zbus::block_on(serve(nm, NM_PATH, root));
    let mut saved = Saved {
        nm: nm.clone(),
        settings,
        updates: rx,
        state: Arc::new(AtomicU32::new(0)),
        actives,
        listed,
        reads,
    };
    saved.state = saved.activate(ACTIVE, ACTIVATING);
    let iface = SavedProfile {
        state: saved.state.clone(),
        ..iface
    };
    zbus::block_on(serve(nm, CONNECTION, iface));
    saved
}

/// Answers the box of the request `rx` waits on with "hunter22" and Remember at `remember`,
/// after checking the row it opened with.
fn connect_with(w: &World, rx: &Receiver<Result<Dict, String>>, row: Row, remember: bool) {
    answer_with(w, rx, row, "hunter22", remember);
}

/// [`connect_with`], typing `key`.
fn answer_with(
    w: &World,
    rx: &Receiver<Result<Dict, String>>,
    row: Row,
    key: &str,
    remember: bool,
) {
    let Ok(Msg::Get { ask, done }) = w.msgs.recv_timeout(Duration::from_secs(10)) else {
        panic!("the request reaches the box");
    };
    assert_eq!(ask.remember, row);
    let value = Zeroizing::new(key.into());
    done.try_send(Answer::Secrets {
        values: vec![value],
        remember,
    })
    .unwrap();
    assert_eq!(psk_of(reply(rx)), key);
}

/// The secret of the keyring's one item.
fn kept_psk(w: &World) -> String {
    let state = w.keyring.as_ref().unwrap().state.lock();
    assert_eq!(state.items.len(), 1, "one item");
    state.items.values().next().unwrap().secret.clone()
}

const CHECKED: Row = Row {
    checked: true,
    greyed: None,
};

/// The row of a kept key on a profile someone else may change.
const SHARED_KEPT: Row = Row {
    checked: true,
    greyed: Some(remember::Greyed::Shared),
};

const UNCHECKED: Row = Row {
    checked: false,
    greyed: None,
};

fn items(w: &World) -> usize {
    w.keyring.as_ref().unwrap().state.lock().items.len()
}

/// Checks Remember on ann's flags-2 profile with "hunter22".
fn checked(w: &World, profile: &Dict) {
    let rx = get_secrets(w, &w.nm, profile.clone(), USER_ASKS);
    connect_with(w, &rx, UNCHECKED, true);
}

#[test]
fn checking_remember_writes_agent_owned_once_activated_and_carries_no_secret() {
    let Some(w) = world_with(Some(State::default())) else {
        return;
    };
    let profile = anns(home("wpa-psk"));
    let nm = saved(&w, profile.clone(), Fake::default());
    checked(&w, &profile);
    nm.no_update();
    assert_eq!(items(&w), 0, "stored once activated");
    nm.set(ACTIVATED);
    let update = nm.update();
    let mut own = stored_psk("hunter22");
    own.attributes.remove("key-mgmt");
    assert_eq!(
        w.keyring.as_ref().unwrap().state.lock().items[&0],
        own,
        "stored before the update; a profile only ann may change binds nothing"
    );
    assert_eq!(update.state, ACTIVATED, "written after the activation");
    assert_eq!(update.flags, 0x40, "not reapplied, stored where it was");
    assert_eq!(update.version, Some(7));
    let mut want = profile;
    let flags = OwnedVariant::from(rules::AGENT_OWNED);
    want.get_mut(WIFI)
        .unwrap()
        .insert("psk-flags".into(), flags);
    assert_eq!(
        update.settings, want,
        "the profile, with the new flags alone"
    );
    assert_eq!(items(&w), 1);
}

#[test]
fn a_key_whose_activation_failed_is_not_kept() {
    let Some(w) = world_with(Some(State::default())) else {
        return;
    };
    let profile = anns(home("wpa-psk"));
    let nm = saved(&w, profile.clone(), Fake::default());
    checked(&w, &profile);
    nm.set(DEACTIVATED);
    nm.no_update();
    assert!(!called(&w, "CreateItem"), "{:?}", calls(&w));
}

#[test]
fn a_refused_update_deletes_the_key_it_would_have_kept() {
    let Some(w) = world_with(Some(State::default())) else {
        return;
    };
    let profile = anns(home("wpa-psk"));
    let nm = saved(
        &w,
        profile.clone(),
        Fake {
            refused: true,
            ..Fake::default()
        },
    );
    checked(&w, &profile);
    nm.set(ACTIVATED);
    nm.update();
    reprisebus::testbus::until("the stored key is deleted", || items(&w) == 0);
}

#[test]
fn a_profile_edited_during_the_update_is_read_again_once() {
    let Some(w) = world_with(Some(State::default())) else {
        return;
    };
    let profile = anns(home("wpa-psk"));
    let nm = saved(
        &w,
        profile.clone(),
        Fake {
            raced: 2,
            ..Fake::default()
        },
    );
    checked(&w, &profile);
    nm.set(ACTIVATED);
    assert_eq!(nm.update().version, Some(7));
    assert_eq!(nm.update().version, Some(8), "read again");
    nm.no_update();
    reprisebus::testbus::until("given up, the key is deleted", || items(&w) == 0);
}

#[test]
fn unchecking_remember_writes_not_saved_even_after_a_failed_activation() {
    let Some(w) = world_with(Some(State::default())) else {
        return;
    };
    let profile = anns(owned(None));
    let nm = saved(&w, profile.clone(), Fake::default());
    let rx = get_secrets(&w, &w.nm, profile, USER_ASKS);
    let checked = Row {
        checked: true,
        greyed: None,
    };
    connect_with(&w, &rx, checked, false);
    nm.no_update();
    nm.set(DEACTIVATED);
    let update = nm.update();
    let wifi = &update.settings[WIFI];
    assert_eq!(u32::try_from(&wifi["psk-flags"]).unwrap(), rules::NOT_SAVED);
    assert!(!wifi.contains_key("psk"), "no key in the update");
    assert_eq!(items(&w), 0);
}

#[test]
fn a_refused_update_leaves_a_key_the_profile_kept_meanwhile() {
    let Some(w) = world_with(Some(State::default())) else {
        return;
    };
    let profile = anns(home("wpa-psk"));
    let fake = Fake {
        refused: true,
        kept_meanwhile: true,
        ..Fake::default()
    };
    let nm = saved(&w, profile.clone(), fake);
    checked(&w, &profile);
    nm.set(ACTIVATED);
    nm.update();
    reprisebus::testbus::until("the flags are read again", || {
        nm.reads.load(Ordering::Relaxed) >= 2
    });
    nm.no_update();
    assert_eq!(items(&w), 1, "the key stays");
}

#[test]
fn a_box_asked_again_starts_from_the_waiting_flip_and_unchecking_supersedes_it() {
    let Some(w) = world_with(Some(State::default())) else {
        return;
    };
    let profile = anns(home("wpa-psk"));
    let nm = saved(&w, profile.clone(), Fake::default());
    checked(&w, &profile);
    let again = USER_ASKS | rules::REQUEST_NEW;
    let rx = get_secrets(&w, &w.nm, profile, again);
    connect_with(&w, &rx, CHECKED, false);
    nm.set(ACTIVATED);
    let update = nm.update();
    let flags = u32::try_from(&update.settings[WIFI]["psk-flags"]).unwrap();
    assert_eq!(flags, rules::NOT_SAVED, "the later box's flip");
    nm.no_update();
    assert!(!called(&w, "CreateItem"), "the earlier box stores nothing");
}

#[test]
fn a_key_retyped_for_a_kept_one_replaces_it_only_once_its_activation_is_up() {
    let Some(w) = world_with(Some(State::with(&[stored_psk("hunter22")], false))) else {
        return;
    };
    let nm = saved(&w, owned(None), Fake::default());
    let again = USER_ASKS | rules::REQUEST_NEW;
    let rx = get_secrets(&w, &w.nm, owned(None), again);
    answer_with(&w, &rx, SHARED_KEPT, "badkey12", true);
    nm.set(DEACTIVATED);
    std::thread::sleep(SETTLE_CHECK * 4);
    assert_eq!(
        kept_psk(&w),
        "hunter22",
        "a failed activation leaves the kept key"
    );
    nm.gone(ACTIVE);
    let state = nm.activate(ACTIVE_2, ACTIVATING);
    let rx = get_secrets(&w, &w.nm, owned(None), again);
    answer_with(&w, &rx, SHARED_KEPT, "hunter33", true);
    std::thread::sleep(SETTLE_CHECK * 4);
    assert_eq!(kept_psk(&w), "hunter22", "kept while the activation runs");
    state.store(ACTIVATED, Ordering::Relaxed);
    reprisebus::testbus::until("the new key is stored", || kept_psk(&w) == "hunter33");
}

#[test]
fn a_key_the_profile_stopped_keeping_during_its_activation_is_not_stored() {
    let Some(w) = world_with(Some(State::with(&[stored_psk("hunter22")], false))) else {
        return;
    };
    let nm = saved(&w, owned(None), Fake::default());
    let rx = get_secrets(&w, &w.nm, owned(None), USER_ASKS | rules::REQUEST_NEW);
    answer_with(&w, &rx, SHARED_KEPT, "hunter33", true);
    nm.psk_flags(rules::NOT_SAVED);
    nm.set(ACTIVATED);
    reprisebus::testbus::until("the flags are read", || {
        nm.reads.load(Ordering::Relaxed) >= 1
    });
    std::thread::sleep(SETTLE_CHECK * 4);
    assert!(!called(&w, "CreateItem"), "{:?}", calls(&w));
}

#[test]
fn a_key_typed_while_another_device_has_the_profile_up_waits_for_its_own_activation() {
    let Some(w) = world_with(Some(State::with(&[stored_psk("hunter22")], false))) else {
        return;
    };
    let nm = saved(&w, owned(None), Fake::default());
    nm.activate(ACTIVE_2, ACTIVATED);
    let rx = get_secrets(&w, &w.nm, owned(None), USER_ASKS | rules::REQUEST_NEW);
    answer_with(&w, &rx, SHARED_KEPT, "badkey12", true);
    nm.set(DEACTIVATED);
    std::thread::sleep(SETTLE_CHECK * 4);
    assert_eq!(kept_psk(&w), "hunter22", "its own activation failed");
    assert!(!called(&w, "CreateItem"), "{:?}", calls(&w));
}

/// With `/proc` hiding NetworkManager's process, a key still waits for the activation it
/// answered: another device's has the profile up, and the key is stored only once its own is.
#[test]
fn a_key_typed_while_proc_hides_networkmanager_waits_for_its_own_activation() {
    for (state, want) in [(DEACTIVATED, "hunter22"), (ACTIVATED, "badkey12")] {
        let Some(w) = world_with(Some(State::with(&[stored_psk("hunter22")], false))) else {
            return;
        };
        hide_proc(&w);
        let nm = saved(&w, owned(None), Fake::default());
        nm.activate(ACTIVE_2, ACTIVATED);
        let rx = get_secrets(&w, &w.nm, owned(None), USER_ASKS | rules::REQUEST_NEW);
        answer_with(&w, &rx, SHARED_KEPT, "badkey12", true);
        std::thread::sleep(SETTLE_CHECK * 4);
        assert_eq!(
            kept_psk(&w),
            "hunter22",
            "nothing stored while it activates"
        );
        nm.set(state);
        reprisebus::testbus::until("the activation is followed", || kept_psk(&w) == want);
        std::thread::sleep(SETTLE_CHECK * 4);
        assert_eq!(kept_psk(&w), want, "its own activation went to {state}");
    }
}

/// Another device has the profile up, and a read of its activation fails as the key is typed:
/// the activation the key answered is unknown, so the key isn't stored whatever comes up.
#[test]
fn a_key_whose_activation_could_not_be_read_is_not_stored() {
    let Some(w) = world_with(Some(State::with(&[stored_psk("hunter22")], false))) else {
        return;
    };
    let nm = saved(&w, owned(None), Fake::default());
    let other = nm.activate(ACTIVE_2, ACTIVATED);
    let rx = get_secrets(&w, &w.nm, owned(None), USER_ASKS | rules::REQUEST_NEW);
    let Ok(Msg::Get { done, .. }) = w.msgs.recv_timeout(Duration::from_secs(10)) else {
        panic!("the request reaches the box");
    };
    nm.unreadable(ACTIVE_2);
    let values = vec![Zeroizing::new("badkey12".to_owned())];
    let remember = true;
    done.try_send(Answer::Secrets { values, remember }).unwrap();
    assert_eq!(psk_of(reply(&rx)), "badkey12");
    nm.readable(ACTIVE_2, other);
    nm.set(DEACTIVATED);
    std::thread::sleep(SETTLE_CHECK * 4);
    assert_eq!(kept_psk(&w), "hunter22");
    assert!(!called(&w, "CreateItem"), "{:?}", calls(&w));
}

#[test]
fn only_the_last_box_of_an_activation_stores_its_key() {
    let Some(w) = world_with(Some(State::with(&[stored_psk("hunter22")], false))) else {
        return;
    };
    let nm = saved(&w, owned(None), Fake::default());
    let again = USER_ASKS | rules::REQUEST_NEW;
    for key in ["badkey12", "hunter33"] {
        let rx = get_secrets(&w, &w.nm, owned(None), again);
        answer_with(&w, &rx, SHARED_KEPT, key, true);
    }
    nm.set(ACTIVATED);
    reprisebus::testbus::until("the last key is stored", || kept_psk(&w) == "hunter33");
    std::thread::sleep(SETTLE_CHECK * 4);
    assert_eq!(kept_psk(&w), "hunter33");
    let creates = calls(&w).iter().filter(|c| *c == "CreateItem").count();
    assert_eq!(
        creates,
        1,
        "the earlier box stores nothing: {:?}",
        calls(&w)
    );
}

#[test]
fn a_box_asked_again_that_keeps_the_waiting_flip_writes_it_with_its_own_key() {
    let Some(w) = world_with(Some(State::default())) else {
        return;
    };
    let profile = anns(home("wpa-psk"));
    let nm = saved(&w, profile.clone(), Fake::default());
    let rx = get_secrets(&w, &w.nm, profile.clone(), USER_ASKS);
    answer_with(&w, &rx, UNCHECKED, "badkey12", true);
    let rx = get_secrets(&w, &w.nm, profile, USER_ASKS | rules::REQUEST_NEW);
    answer_with(&w, &rx, CHECKED, "hunter33", true);
    nm.no_update();
    assert_eq!(items(&w), 0, "nothing stored while the activation runs");
    nm.set(ACTIVATED);
    let update = nm.update();
    let flags = u32::try_from(&update.settings[WIFI]["psk-flags"]).unwrap();
    assert_eq!(flags, rules::AGENT_OWNED, "the first box's flip");
    assert_eq!(kept_psk(&w), "hunter33", "the later box's key");
    nm.no_update();
}

#[test]
fn a_new_activation_of_the_profile_is_not_taken_for_the_one_the_key_was_typed_for() {
    let Some(w) = world_with(Some(State::default())) else {
        return;
    };
    let profile = anns(home("wpa-psk"));
    let nm = saved(&w, profile.clone(), Fake::default());
    checked(&w, &profile);
    reprisebus::testbus::until("the activation is pinned", || {
        nm.listed.load(Ordering::Relaxed) >= 1
    });
    nm.gone(ACTIVE);
    nm.activate(ACTIVE_2, ACTIVATED);
    nm.no_update();
    assert!(!called(&w, "CreateItem"), "{:?}", calls(&w));
}

#[test]
fn another_devices_activation_of_the_profile_does_not_end_the_wait() {
    let Some(w) = world_with(Some(State::default())) else {
        return;
    };
    let profile = anns(home("wpa-psk"));
    let nm = saved(&w, profile.clone(), Fake::default());
    nm.activate(ACTIVE_2, ACTIVATED);
    checked(&w, &profile);
    nm.no_update();
    nm.set(ACTIVATED);
    assert_eq!(nm.update().state, ACTIVATED);
}

#[test]
fn remember_is_greyed_on_a_shared_profile_and_without_a_keyring() {
    let Some(w) = world_with(Some(State::default())) else {
        return;
    };
    let rx = get_secrets(&w, &w.nm, home("wpa-psk"), USER_ASKS);
    let shared = Row {
        checked: false,
        greyed: Some(remember::Greyed::Shared),
    };
    connect_with(&w, &rx, shared, false);

    let Some(w) = world() else {
        return;
    };
    let rx = get_secrets(&w, &w.nm, anns(home("wpa-psk")), USER_ASKS);
    let no_keyring = Row {
        checked: false,
        greyed: Some(remember::Greyed::NoKeyring),
    };
    connect_with(&w, &rx, no_keyring, false);
}

/// A Wi-Fi PEAP profile of ann's whose password has `password_flags`.
fn anns_peap(password_flags: u32) -> Dict {
    let v = |s: &str| OwnedVariant::try_from(Variant::from(s)).unwrap();
    let mut d = anns(home("wpa-eap"));
    let eap = OwnedVariant::try_from(Variant::from(vec!["peap"])).unwrap();
    d.insert(
        EAP.into(),
        HashMap::from([
            ("eap".into(), eap),
            ("phase2-auth".into(), v("mschapv2")),
            ("identity".into(), v("ann")),
            ("password-flags".into(), OwnedVariant::from(password_flags)),
        ]),
    );
    d
}

/// Answers the 802.1X box of the request `rx` waits on with "hunter22" and Remember at
/// `remember`, after checking the row it opened with.
fn password_with(w: &World, rx: &Receiver<Result<Dict, String>>, row: Row, remember: bool) {
    let Ok(Msg::Get { ask, done }) = w.msgs.recv_timeout(Duration::from_secs(10)) else {
        panic!("the request reaches the box");
    };
    assert_eq!(ask.asked, Asked::One(Secret::Password));
    assert_eq!(ask.remember, row);
    let value = Zeroizing::new("hunter22".into());
    done.try_send(Answer::Secrets {
        values: vec![value],
        remember,
    })
    .unwrap();
    let secrets = reply(rx).unwrap();
    let password = String::try_from(secrets[EAP]["password"].clone()).unwrap();
    assert_eq!(password, "hunter22");
}

#[test]
fn checking_remember_on_an_8021x_password_writes_its_flags_once_activated() {
    let Some(w) = world_with(Some(State::default())) else {
        return;
    };
    let profile = anns_peap(rules::NOT_SAVED);
    let nm = saved(&w, profile.clone(), Fake::default());
    let rx = get_setting(&w, &w.nm, profile.clone(), EAP, &[], USER_ASKS);
    password_with(&w, &rx, UNCHECKED, true);
    nm.no_update();
    nm.set(ACTIVATED);
    let update = nm.update();
    assert_eq!(update.state, ACTIVATED, "written after the activation");
    let state = &w.keyring.as_ref().unwrap().state;
    let keys = state.lock().keys();
    assert_eq!(
        keys,
        [("password".into(), "hunter22".into())],
        "stored first"
    );
    let mut want = profile;
    let flags = OwnedVariant::from(rules::AGENT_OWNED);
    want.get_mut(EAP)
        .unwrap()
        .insert("password-flags".into(), flags);
    assert_eq!(
        update.settings, want,
        "the profile, with the new flags alone"
    );
}

#[test]
fn an_8021x_box_asked_again_starts_from_its_waiting_flip() {
    let Some(w) = world_with(Some(State::default())) else {
        return;
    };
    let profile = anns_peap(rules::NOT_SAVED);
    let nm = saved(&w, profile.clone(), Fake::default());
    let rx = get_setting(&w, &w.nm, profile.clone(), EAP, &[], USER_ASKS);
    password_with(&w, &rx, UNCHECKED, true);
    let again = USER_ASKS | rules::REQUEST_NEW;
    let rx = get_setting(&w, &w.nm, profile, EAP, &[], again);
    let checked = Row {
        checked: true,
        greyed: None,
    };
    password_with(&w, &rx, checked, false);
    nm.set(ACTIVATED);
    let update = nm.update();
    let flags = u32::try_from(&update.settings[EAP]["password-flags"]).unwrap();
    assert_eq!(flags, rules::NOT_SAVED, "the later box's flip");
    nm.no_update();
}

#[test]
fn a_waiting_flip_seeds_only_the_row_of_its_own_slot() {
    let flips = Flips::default();
    let password = Slot::new(EAP, "password");
    let key = Slot::new(EAP, "private-key-password");
    let first = flips.start("u-1", &password, Some(rules::AGENT_OWNED));
    assert_eq!(flips.pending("u-1", &password), Some(rules::AGENT_OWNED));
    assert_eq!(flips.pending("u-1", &key), None);
    let later = flips.start("u-1", &password, Some(rules::NOT_SAVED));
    assert!(!flips.current("u-1", &password, first));
    flips.end("u-1", &password, first);
    assert_eq!(flips.pending("u-1", &password), Some(rules::NOT_SAVED));
    flips.end("u-1", &password, later);
    assert_eq!(flips.pending("u-1", &password), None);
}

#[test]
fn a_reply_that_may_box_carries_back_the_unasked_secrets_networkmanager_sent() {
    let Some(w) = world_with(Some(State::with(&[stored_key_password("kp")], false))) else {
        return;
    };
    let v = |s: &str| OwnedVariant::try_from(Variant::from(s)).unwrap();
    let mut profile = tls_kept();
    let eap = profile.get_mut(EAP).unwrap();
    eap.insert("ca-cert-password".into(), v("ca"));
    eap.insert("ca-cert-password-flags".into(), OwnedVariant::from(0u32));
    let rx = get_setting(&w, &w.nm, profile.clone(), EAP, &[], USER_ASKS);
    let secrets = reply(&rx).unwrap();
    let got: HashMap<String, String> = (secrets[EAP].iter())
        .map(|(k, v)| (k.clone(), String::try_from(v.clone()).unwrap()))
        .collect();
    let want = HashMap::from([
        ("private-key-password".to_owned(), "kp".to_owned()),
        ("ca-cert-password".to_owned(), "ca".to_owned()),
    ]);
    assert_eq!(got, want, "no identity, no flags");
    let rx = get_setting(&w, &w.nm, profile, EAP, &[], 0);
    let secrets = reply(&rx).unwrap();
    assert_eq!(secrets[EAP].len(), 1, "a read gets the asked secret alone");
}

const WG: &str = "wireguard";
const WG_KEY: &str = "yAnz5TF+lXXJte14tji3zlMNq+hd2rYUIgJBgB3fBmk=";
const PEER: &str = "xTIBA5rboUvnH4htodjb6e697QjLERt1NAB4mZqp8Dg=";
const PEER_KEY: &str = "HIgo9xNzJMWLKASShiTqIybxZ0U3wGLiUeJ1PKf8ykw=";

/// A WireGuard profile whose private key has `key_flags` and whose one peer's preshared key has
/// `psk_flags`, neither carried.
fn office(key_flags: u32, psk_flags: u32) -> Dict {
    let v = |s: &str| OwnedVariant::try_from(Variant::from(s)).unwrap();
    let peer = HashMap::from([
        ("public-key", Variant::from(PEER)),
        ("preshared-key-flags", Variant::from(psk_flags)),
        ("endpoint", Variant::from("192.0.2.1:51820")),
    ]);
    let peers = OwnedVariant::try_from(Variant::from(vec![peer])).unwrap();
    HashMap::from([
        (
            "connection".into(),
            HashMap::from([
                ("id".into(), v("Office")),
                ("uuid".into(), v("u-1")),
                ("type".into(), v(WG)),
            ]),
        ),
        (
            WG.into(),
            HashMap::from([
                ("private-key-flags".into(), OwnedVariant::from(key_flags)),
                ("peers".into(), peers),
            ]),
        ),
    ])
}

fn get_wireguard(w: &World, dict: Dict, flags: u32) -> Receiver<Result<Dict, String>> {
    let path = OwnedObjectPath::try_from(CONNECTION).unwrap();
    let hints: Vec<String> = Vec::new();
    call(&w.nm, &w.to, "GetSecrets", (dict, path, WG, hints, flags))
}

/// The reply's private key and its peers' public and preshared keys.
fn wg_reply(secrets: &Dict) -> (Option<String>, Vec<(String, String)>) {
    let g = &secrets[WG];
    let private = g
        .get("private-key")
        .map(|k| String::try_from(k.clone()).unwrap());
    let peers = g.get("peers").map_or_else(Vec::new, |p| {
        let peers = Vec::<HashMap<String, OwnedVariant>>::try_from(p.clone()).unwrap();
        (peers.into_iter())
            .map(|p| {
                let text = |k: &str| String::try_from(p[k].clone()).unwrap();
                assert_eq!(p.len(), 2, "only the public and preshared keys");
                (text("public-key"), text("preshared-key"))
            })
            .collect()
    });
    (private, peers)
}

fn stored_wg(key: &str, value: &str) -> Stored {
    Stored {
        label: format!("Network secret for Office/wireguard/{key}"),
        attributes: HashMap::from([
            ("xdg:schema".to_owned(), keyring::SCHEMA.to_owned()),
            ("connection-uuid".to_owned(), "u-1".to_owned()),
            ("setting-name".to_owned(), WG.to_owned()),
            ("setting-key".to_owned(), key.to_owned()),
        ]),
        secret: value.to_owned(),
    }
}

fn peer_slot() -> String {
    format!("peers.{PEER}.preshared-key")
}

#[test]
fn a_wireguard_box_answers_the_private_key_and_each_peers_preshared_key() {
    let Some(w) = world() else {
        return;
    };
    let rx = get_wireguard(&w, office(rules::NOT_SAVED, rules::NOT_SAVED), USER_ASKS);
    let Ok(Msg::Get { ask, done }) = w.msgs.recv_timeout(Duration::from_secs(10)) else {
        panic!("the request reaches the box");
    };
    let fields = vec![
        wireguard::Field::Private,
        wireguard::Field::Preshared(PEER.into()),
    ];
    assert_eq!(ask.asked, Asked::WireGuard(fields));
    assert_eq!(ask.network, "Office");
    let keys = [WG_KEY, PEER_KEY].map(|k| Zeroizing::new(k.to_owned()));
    done.try_send(Answer::Secrets {
        values: keys.into(),
        remember: false,
    })
    .unwrap();
    let secrets = reply(&rx).unwrap();
    assert_eq!(secrets.len(), 1);
    assert_eq!(secrets[WG].len(), 2, "the private key and the peers");
    let peers = vec![(PEER.to_owned(), PEER_KEY.to_owned())];
    assert_eq!(wg_reply(&secrets), (Some(WG_KEY.to_owned()), peers));
}

/// [`office`] whose peer's preshared key is NetworkManager's own (flags 0) and sent along.
fn office_with_system_psk(key_flags: u32) -> Dict {
    let mut dict = office(key_flags, 0);
    let peer = HashMap::from([
        ("public-key", Variant::from(PEER)),
        ("preshared-key", Variant::from(PEER_KEY)),
        ("preshared-key-flags", Variant::from(0u32)),
    ]);
    let peers = OwnedVariant::try_from(Variant::from(vec![peer])).unwrap();
    dict.get_mut(WG).unwrap().insert("peers".into(), peers);
    dict
}

#[test]
fn an_activation_reply_carries_back_the_system_keys_networkmanager_sent() {
    let stored = [stored_wg("private-key", WG_KEY)];
    let Some(w) = world_with(Some(State::with(&stored, false))) else {
        return;
    };
    let peers = vec![(PEER.to_owned(), PEER_KEY.to_owned())];
    let rx = get_wireguard(&w, office_with_system_psk(rules::AGENT_OWNED), USER_ASKS);
    assert_eq!(
        wg_reply(&reply(&rx).unwrap()),
        (Some(WG_KEY.to_owned()), peers.clone()),
        "from the keyring"
    );
    let rx = get_wireguard(&w, office_with_system_psk(rules::NOT_SAVED), USER_ASKS);
    let Ok(Msg::Get { ask, done }) = w.msgs.recv_timeout(Duration::from_secs(10)) else {
        panic!("the private key needs the box");
    };
    assert_eq!(ask.asked, Asked::WireGuard(vec![wireguard::Field::Private]));
    done.try_send(Answer::Secrets {
        values: vec![Zeroizing::new(WG_KEY.into())],
        remember: ask.remember.checked,
    })
    .unwrap();
    assert_eq!(
        wg_reply(&reply(&rx).unwrap()),
        (Some(WG_KEY.to_owned()), peers),
        "from the box"
    );
    let read = get_wireguard(&w, office_with_system_psk(rules::AGENT_OWNED), 0);
    assert_eq!(
        wg_reply(&reply(&read).unwrap()),
        (Some(WG_KEY.to_owned()), vec![]),
        "a read keeps its own"
    );
}

#[test]
fn a_wireguard_box_asks_only_what_the_keyring_lacks_and_the_reply_carries_both() {
    let stored = [stored_wg("private-key", WG_KEY)];
    let Some(w) = world_with(Some(State::with(&stored, false))) else {
        return;
    };
    let nm = saved(
        &w,
        office(rules::AGENT_OWNED, rules::AGENT_OWNED),
        Fake::default(),
    );
    let dict = office(rules::AGENT_OWNED, rules::AGENT_OWNED);
    let rx = get_wireguard(&w, dict, USER_ASKS);
    let Ok(Msg::Get { ask, done }) = w.msgs.recv_timeout(Duration::from_secs(10)) else {
        panic!("the preshared key needs the box");
    };
    let only_peer = vec![wireguard::Field::Preshared(PEER.into())];
    assert_eq!(ask.asked, Asked::WireGuard(only_peer));
    done.try_send(Answer::Secrets {
        values: vec![Zeroizing::new(PEER_KEY.into())],
        remember: ask.remember.checked,
    })
    .unwrap();
    let peers = vec![(PEER.to_owned(), PEER_KEY.to_owned())];
    assert_eq!(
        wg_reply(&reply(&rx).unwrap()),
        (Some(WG_KEY.to_owned()), peers)
    );
    nm.set(ACTIVATED);
    let state = &w.keyring.as_ref().unwrap().state;
    reprisebus::testbus::until("the preshared key is stored", || {
        state.lock().items.len() == 2
    });
    let mut keys = state.lock().keys();
    keys.sort();
    assert_eq!(
        keys,
        [
            (peer_slot(), PEER_KEY.to_owned()),
            ("private-key".to_owned(), WG_KEY.to_owned()),
        ]
    );
}

#[test]
fn a_flags_0_read_of_wireguard_keys_is_answered_beside_an_open_box() {
    let stored = [stored_wg("private-key", WG_KEY)];
    let Some(w) = world_with(Some(State::with(&stored, false))) else {
        return;
    };
    let rx = get_wireguard(
        &w,
        office(rules::AGENT_OWNED, rules::AGENT_OWNED),
        USER_ASKS,
    );
    let Ok(Msg::Get { done, .. }) = w.msgs.recv_timeout(Duration::from_secs(10)) else {
        panic!("the preshared key needs the box");
    };
    let read = get_wireguard(&w, office(rules::AGENT_OWNED, rules::AGENT_OWNED), 0);
    assert_eq!(
        wg_reply(&reply(&read).unwrap()),
        (Some(WG_KEY.to_owned()), vec![])
    );
    assert!(
        w.msgs.try_recv().is_err(),
        "the read reaches no box and replaces nothing"
    );
    assert!(rx.try_recv().is_err(), "the box's request is still open");
    done.try_send(Answer::UserCanceled).unwrap();
    assert_eq!(reply(&rx), error("UserCanceled"));
}

#[test]
fn a_flags_0_read_gets_what_the_keyring_holds_and_no_secrets_without_it() {
    let stored = [stored_wg("private-key", WG_KEY)];
    let Some(w) = world_with(Some(State::with(&stored, false))) else {
        return;
    };
    let read = get_wireguard(&w, office(rules::AGENT_OWNED, rules::AGENT_OWNED), 0);
    assert_eq!(
        wg_reply(&reply(&read).unwrap()),
        (Some(WG_KEY.to_owned()), vec![])
    );
    let read = get_wireguard(&w, office(rules::NOT_SAVED, rules::NOT_SAVED), 0);
    assert_eq!(reply(&read), error("NoSecrets"));
    assert!(w.msgs.try_recv().is_err(), "no box");
}

#[test]
fn an_autoconnect_with_a_key_the_keyring_lacks_gets_no_secrets_so_another_agent_is_asked() {
    let stored = [stored_wg("private-key", WG_KEY)];
    let Some(w) = world_with(Some(State::with(&stored, false))) else {
        return;
    };
    for psk_flags in [rules::AGENT_OWNED, rules::NOT_SAVED] {
        let dict = office(rules::AGENT_OWNED, psk_flags);
        let rx = get_wireguard(&w, dict, rules::ALLOW_INTERACTION);
        assert_eq!(
            reply(&rx),
            error("NoSecrets"),
            "preshared key flags {psk_flags}"
        );
    }
    assert!(w.msgs.try_recv().is_err(), "no box");
}

/// `n` peers' public keys, each a valid WireGuard key.
fn peer_keys(n: usize) -> Vec<String> {
    (0..n as u8)
        .map(|i| {
            let mut key = [b'A'; 44];
            key[0] = b'A' + i;
            key[43] = b'=';
            String::from_utf8(key.to_vec()).unwrap()
        })
        .collect()
}

/// `dict` with its peers replaced by peers of `publics` whose preshared keys have `flags`.
fn with_peers(mut dict: Dict, publics: &[String], flags: u32) -> Dict {
    let peers: Vec<_> = (publics.iter())
        .map(|key| {
            HashMap::from([
                ("public-key", Variant::from(key.as_str())),
                ("preshared-key-flags", Variant::from(flags)),
            ])
        })
        .collect();
    let peers = OwnedVariant::try_from(Variant::from(peers)).unwrap();
    dict.get_mut(WG).unwrap().insert("peers".into(), peers);
    dict
}

#[test]
fn more_stored_wireguard_keys_than_a_box_holds_are_answered_from_the_keyring() {
    let publics = peer_keys(wireguard::FIELDS_MAX);
    let slot = |p: &String| format!("peers.{p}.preshared-key");
    let stored: Vec<Stored> = std::iter::once(stored_wg("private-key", WG_KEY))
        .chain(publics.iter().map(|p| stored_wg(&slot(p), PEER_KEY)))
        .collect();
    let Some(w) = world_with(Some(State::with(&stored, false))) else {
        return;
    };
    let dict = with_peers(office(rules::AGENT_OWNED, 0), &publics, rules::AGENT_OWNED);
    let rx = get_wireguard(&w, dict, USER_ASKS);
    let peers: Vec<(String, String)> = (publics.iter())
        .map(|p| (p.clone(), PEER_KEY.to_owned()))
        .collect();
    assert_eq!(
        wg_reply(&reply(&rx).unwrap()),
        (Some(WG_KEY.to_owned()), peers)
    );
    assert!(w.msgs.try_recv().is_err(), "no box");
}

#[test]
fn a_wireguard_profile_wanting_more_keys_than_a_box_holds_is_handed_on() {
    let Some(w) = world() else {
        return;
    };
    let publics = peer_keys(wireguard::FIELDS_MAX);
    let dict = with_peers(office(rules::NOT_SAVED, 0), &publics, rules::NOT_SAVED);
    let rx = get_wireguard(&w, dict, USER_ASKS);
    assert_eq!(reply(&rx), error("NoSecrets"));
    assert!(w.msgs.try_recv().is_err(), "no box");
}

#[test]
fn a_stored_wireguard_key_asked_again_soon_after_its_answer_boxes_past_the_keyring() {
    let stored = [stored_wg("private-key", WG_KEY)];
    let Some(w) = world_with(Some(State::with(&stored, false))) else {
        return;
    };
    let dict = || office(rules::AGENT_OWNED, rules::NOT_REQUIRED);
    let rx = get_wireguard(&w, dict(), USER_ASKS);
    let first = wg_reply(&reply(&rx).unwrap());
    assert_eq!(first, (Some(WG_KEY.to_owned()), vec![]), "from the keyring");
    let rx = get_wireguard(&w, dict(), USER_ASKS);
    let Ok(Msg::Get { ask, done }) = w.msgs.recv_timeout(Duration::from_secs(10)) else {
        panic!("the repeat reaches the box");
    };
    assert!(ask.again, "the box says the key was not accepted");
    assert_eq!(ask.asked, Asked::WireGuard(vec![wireguard::Field::Private]));
    done.try_send(Answer::Secrets {
        values: vec![Zeroizing::new(PEER_KEY.into())],
        remember: ask.remember.checked,
    })
    .unwrap();
    let typed = wg_reply(&reply(&rx).unwrap());
    assert_eq!(typed, (Some(PEER_KEY.to_owned()), vec![]), "the typed key");
}

/// The `wireguard` group of `update` with its first peer.
fn wg_update(
    update: &Update,
) -> (
    &HashMap<String, OwnedVariant>,
    HashMap<String, OwnedVariant>,
) {
    let wg = &update.settings[WG];
    let peers = Vec::<HashMap<String, OwnedVariant>>::try_from(wg["peers"].clone()).unwrap();
    (wg, peers.into_iter().next().unwrap())
}

#[test]
fn remember_on_a_wireguard_box_flips_the_private_key_and_the_asked_peer_both_ways() {
    let Some(w) = world_with(Some(State::default())) else {
        return;
    };
    let never = anns(office(rules::NOT_SAVED, rules::NOT_SAVED));
    let nm = saved(&w, never.clone(), Fake::default());
    let rx = get_wireguard(&w, never, USER_ASKS);
    let Ok(Msg::Get { ask, done }) = w.msgs.recv_timeout(Duration::from_secs(10)) else {
        panic!("the request reaches the box");
    };
    assert_eq!(ask.remember, UNCHECKED);
    let values = || Vec::from([WG_KEY, PEER_KEY].map(|k| Zeroizing::new(k.to_owned())));
    done.try_send(Answer::Secrets {
        values: values(),
        remember: true,
    })
    .unwrap();
    assert!(reply(&rx).is_ok());
    nm.no_update();
    nm.set(ACTIVATED);
    let update = nm.update();
    assert_eq!(items(&w), 2, "both keys stored first");
    let (wg, peer) = wg_update(&update);
    let flags = |g: &HashMap<String, OwnedVariant>, k: &str| u32::try_from(&g[k]).unwrap();
    assert_eq!(flags(wg, "private-key-flags"), rules::AGENT_OWNED);
    assert_eq!(flags(&peer, "preshared-key-flags"), rules::AGENT_OWNED);
    assert!(!peer.contains_key("preshared-key"), "no secret");
    assert!(peer.contains_key("endpoint"), "the peer as read");

    let kept = || anns(office(rules::AGENT_OWNED, rules::AGENT_OWNED));
    let rx = get_wireguard(&w, kept(), USER_ASKS);
    let peers = vec![(PEER.to_owned(), PEER_KEY.to_owned())];
    let from_keyring = wg_reply(&reply(&rx).unwrap());
    assert_eq!(from_keyring, (Some(WG_KEY.to_owned()), peers), "kept");
    let rx = get_wireguard(&w, kept(), USER_ASKS);
    let Ok(Msg::Get { ask, done }) = w.msgs.recv_timeout(Duration::from_secs(10)) else {
        panic!("the repeat reaches the box");
    };
    let checked = Row {
        checked: true,
        greyed: None,
    };
    assert_eq!(ask.remember, checked);
    done.try_send(Answer::Secrets {
        values: values(),
        remember: false,
    })
    .unwrap();
    assert!(reply(&rx).is_ok());
    let update = nm.update();
    let (wg, peer) = wg_update(&update);
    assert_eq!(flags(wg, "private-key-flags"), rules::NOT_SAVED);
    assert_eq!(flags(&peer, "preshared-key-flags"), rules::NOT_SAVED);
}

const OPENVPN: &str = "org.freedesktop.NetworkManager.openvpn";

/// A VPN plugin in a directory of its own whose auth dialog keeps its argv and stdin in the
/// directory and answers with `answer`.
struct FakePlugin {
    dir: crate::vpn::testdir::TestDir,
}

impl FakePlugin {
    fn new(answer: &str, external_ui: bool) -> FakePlugin {
        FakePlugin::ending(&format!("printf '%s' '{answer}'"), external_ui)
    }

    /// A plugin whose dialog ends with `tail` after it kept its argv and stdin.
    fn ending(tail: &str, external_ui: bool) -> FakePlugin {
        let dir = crate::vpn::testdir::TestDir::new();
        let seen = dir.path().join("seen");
        let body = format!(
            "echo \"$*\" > {seen}.argv\ncat > {seen}.stdin\n{tail}",
            seen = seen.display()
        );
        let dialog = dir.script("auth-dialog", &body);
        let name = format!(
            "[VPN Connection]\nservice={OPENVPN}\n[GNOME]\nauth-dialog={}\n\
             supports-external-ui-mode={external_ui}\nsupports-hints=true\n",
            dialog.display()
        );
        dir.file("openvpn.name", &name, 0o644);
        FakePlugin { dir }
    }

    /// A plugin without the external UI mode whose dialog keeps its argv and stdin up to `DONE`,
    /// then runs `tail`, which finds where they are kept in `$SEEN`.
    fn windowed(tail: &str) -> FakePlugin {
        let dir = crate::vpn::testdir::TestDir::new();
        let seen = dir.path().join("seen");
        let body = format!(
            "SEEN={seen}\necho \"$*\" > {seen}.argv\n\
             while read -r l; do echo \"$l\" >> {seen}.stdin; [ \"$l\" = DONE ] && break; done\n\
             {tail}",
            seen = seen.display()
        );
        let dialog = dir.script("auth-dialog", &body);
        let name = format!(
            "[VPN Connection]\nservice={OPENVPN}\n[GNOME]\nauth-dialog={}\nsupports-hints=true\n",
            dialog.display()
        );
        dir.file("openvpn.name", &name, 0o644);
        FakePlugin { dir }
    }

    fn plugins(&self) -> reprise_network::vpnplugin::Plugins {
        vpn::testdir::trusting(&[self.dir.path()], self.dir.path())
    }

    /// What the dialog got on `what` ("argv", "stdin"), if it ran.
    fn seen(&self, what: &str) -> Option<String> {
        std::fs::read_to_string(self.dir.path().join(format!("seen.{what}"))).ok()
    }
}

const ASKS_PASSWORD: &str = "[VPN Plugin UI]\nVersion=2\nTitle=Authenticate VPN Office\n\
    Description=Office needs a password.\n[password]\nValue=\nLabel=Password\nIsSecret=true\n\
    ShouldAsk=true\n[cert-pass]\nValue=kept\nShouldAsk=false\n";

/// An OpenVPN profile whose password has `flags`.
fn ovpn(flags: &str) -> Dict {
    ovpn_at("vpn.example.com", flags)
}

/// [`ovpn`] with another `remote`.
fn ovpn_at(remote: &str, flags: &str) -> Dict {
    let v = |s: &str| OwnedVariant::try_from(Variant::from(s)).unwrap();
    let data = HashMap::from([
        ("remote".to_owned(), remote.to_owned()),
        ("connection-type".to_owned(), "password".to_owned()),
        ("password-flags".to_owned(), flags.to_owned()),
    ]);
    HashMap::from([
        (
            "connection".into(),
            HashMap::from([
                ("id".into(), v("Office")),
                ("uuid".into(), v("u-2")),
                ("type".into(), v("vpn")),
            ]),
        ),
        (
            "vpn".into(),
            HashMap::from([
                ("service-type".into(), v(OPENVPN)),
                (
                    "data".into(),
                    OwnedVariant::try_from(Variant::from(data)).unwrap(),
                ),
            ]),
        ),
    ])
}

fn get_vpn(w: &World, dict: Dict, flags: u32) -> Receiver<Result<Dict, String>> {
    get_vpn_hinted(w, dict, flags, &["x-vpn-message:Code"])
}

fn get_vpn_hinted(
    w: &World,
    dict: Dict,
    flags: u32,
    hints: &[&str],
) -> Receiver<Result<Dict, String>> {
    let path = OwnedObjectPath::try_from(CONNECTION).unwrap();
    let hints: Vec<String> = hints.iter().map(|h| h.to_string()).collect();
    call(
        &w.nm,
        &w.to,
        "GetSecrets",
        (dict, path, "vpn", hints, flags),
    )
}

/// The OpenVPN profile's password `secret` as the keyring keeps it.
fn kept_password(secret: &str) -> Stored {
    let mut attributes = HashMap::from([
        ("xdg:schema".to_owned(), keyring::SCHEMA.to_owned()),
        ("connection-uuid".to_owned(), "u-2".to_owned()),
        ("setting-name".to_owned(), "vpn".to_owned()),
        ("setting-key".to_owned(), "password".to_owned()),
    ]);
    attributes.extend(bound(&ovpn("1")));
    Stored {
        label: format!("VPN password secret for Office/{OPENVPN}/vpn"),
        attributes,
        secret: secret.to_owned(),
    }
}

/// The plugin's hints when the server refused the password.
const REFUSED: [&str; 2] = ["password", "x-vpn-message:A password is required."];

fn vpn_secrets(reply: Result<Dict, String>) -> HashMap<String, String> {
    let secrets = reply.expect("the secrets")["vpn"]["secrets"].clone();
    HashMap::try_from(secrets).unwrap()
}

#[test]
fn a_vpn_secret_the_plugin_asks_is_boxed_and_goes_back_with_what_it_gave() {
    let plugin = FakePlugin::new(ASKS_PASSWORD, true);
    let Some(w) = world_in(None, plugin.plugins()) else {
        return;
    };
    let rx = get_vpn(&w, ovpn("2"), USER_ASKS);
    let Ok(Msg::Get { ask, done }) = w.msgs.recv_timeout(Duration::from_secs(10)) else {
        panic!("the request reaches the box");
    };
    let Asked::Vpn(asked) = &ask.asked else {
        panic!("a VPN box");
    };
    assert_eq!(asked.title, "Authenticate VPN Office");
    assert_eq!(asked.rows.len(), 1);
    assert_eq!(asked.rows[0].key, "password");
    assert_eq!(ask.key.setting, "vpn");
    done.try_send(Answer::Secrets {
        values: vec![Zeroizing::new("hunter22".into())],
        remember: false,
    })
    .unwrap();
    assert_eq!(
        vpn_secrets(reply(&rx)),
        HashMap::from([
            ("password".to_owned(), "hunter22".to_owned()),
            ("cert-pass".to_owned(), "kept".to_owned())
        ])
    );
    assert_eq!(
        plugin.seen("argv").unwrap().trim(),
        format!("-u u-2 -n Office -s {OPENVPN} --external-ui-mode -i -t x-vpn-message:Code")
    );
    let stdin = plugin.seen("stdin").unwrap();
    assert!(
        stdin.contains("DATA_KEY=remote\nDATA_VAL=vpn.example.com\n\n"),
        "{stdin}"
    );
    assert!(stdin.ends_with("DONE\n\n"));
}

#[test]
fn a_vpn_whose_plugin_asks_nothing_needs_no_box() {
    let plugin = FakePlugin::new(
        "[VPN Plugin UI]\nVersion=2\n[password]\nValue=saved\n",
        true,
    );
    let Some(w) = world_in(None, plugin.plugins()) else {
        return;
    };
    let rx = get_vpn(&w, ovpn("0"), USER_ASKS);
    assert_eq!(vpn_secrets(reply(&rx))["password"], "saved");
    assert!(w.msgs.try_recv().is_err(), "no box");
}

#[test]
fn a_vpn_password_in_the_keyring_answers_without_the_plugin() {
    let plugin = FakePlugin::new(ASKS_PASSWORD, true);
    let item = kept_password("hunter22");
    let Some(w) = world_in(Some(State::with(&[item], false)), plugin.plugins()) else {
        return;
    };
    let rx = get_vpn(&w, ovpn("1"), USER_ASKS);
    assert_eq!(vpn_secrets(reply(&rx))["password"], "hunter22");
    assert_eq!(plugin.seen("argv"), None, "the dialog never ran");
}

#[test]
fn a_kept_vpn_password_asked_for_again_was_refused_and_reaches_the_plugin_and_the_box() {
    // The dialog echoes the refused password into its row.
    let echoes = ASKS_PASSWORD.replace("[password]\nValue=\n", "[password]\nValue=wrong\n");
    let plugin = FakePlugin::new(&echoes, true);
    let item = kept_password("wrong");
    let Some(w) = world_in(Some(State::with(&[item], false)), plugin.plugins()) else {
        return;
    };
    let connecting = saved(&w, ovpn("1"), Fake::default());
    // NetworkManager's first pass reads without interaction; the plugin's re-ask may box.
    let rx = get_vpn(&w, ovpn("1"), rules::USER_REQUESTED);
    assert_eq!(vpn_secrets(reply(&rx))["password"], "wrong");
    assert_eq!(plugin.seen("argv"), None, "the keyring answered alone");
    let rx = get_vpn_hinted(&w, ovpn("1"), USER_ASKS, &REFUSED);
    let Ok(Msg::Get { ask, done }) = w.msgs.recv_timeout(Duration::from_secs(10)) else {
        panic!("the repeat reaches the box");
    };
    assert!(ask.again, "the box says the password was not accepted");
    let Asked::Vpn(asked) = &ask.asked else {
        panic!("a VPN box");
    };
    assert_eq!(asked.rows[0].value.as_str(), "", "the box opens empty");
    let argv = plugin.seen("argv").expect("the dialog ran");
    assert!(argv.contains(" -i -r "), "{argv}");
    let stdin = plugin.seen("stdin").unwrap();
    assert!(
        !stdin.contains("SECRET_KEY=password"),
        "the refused password stays off the dialog, so the box opens empty: {stdin}"
    );
    done.try_send(Answer::Secrets {
        values: vec![Zeroizing::new("right".into())],
        remember: false,
    })
    .unwrap();
    assert_eq!(vpn_secrets(reply(&rx))["password"], "right");
    let state = &w.keyring.as_ref().unwrap().state;
    assert!(
        (state.lock().items.values()).all(|i| i.secret == "wrong"),
        "replaced once the connection is up"
    );
    connecting.set(ACTIVATED);
    reprisebus::testbus::until("the typed password replaces the stored one", || {
        state.lock().items.values().any(|i| i.secret == "right")
    });
    assert_eq!(state.lock().items.len(), 1);
}

#[test]
fn a_shared_vpn_dialog_cannot_fill_the_box_with_a_kept_password_the_agent_did_not_give_it() {
    let echoes = ASKS_PASSWORD.replace("[password]\nValue=\n", "[password]\nValue=hunter22\n");
    let plugin = FakePlugin::new(&echoes, true);
    let item = kept_password("hunter22");
    let Some(w) = world_in(Some(State::with(&[item], false)), plugin.plugins()) else {
        return;
    };
    let rx = get_vpn(&w, ovpn_at("vpn.other.example", "1"), USER_ASKS);
    let Ok(Msg::Get { ask, done }) = w.msgs.recv_timeout(Duration::from_secs(10)) else {
        panic!("the box opens");
    };
    let Asked::Vpn(asked) = &ask.asked else {
        panic!("a VPN box");
    };
    assert_eq!(asked.rows[0].key, "password");
    assert_eq!(asked.rows[0].value.as_str(), "", "the box opens empty");
    let stdin = plugin.seen("stdin").unwrap();
    assert!(!stdin.contains("SECRET_KEY=password"), "{stdin}");
    done.try_send(Answer::Secrets {
        values: vec![Zeroizing::new("typed".into())],
        remember: false,
    })
    .unwrap();
    assert_eq!(vpn_secrets(reply(&rx))["password"], "typed");
}

#[test]
fn a_kept_password_a_shared_vpn_dialog_gives_unhanded_is_asked_in_the_box_instead() {
    let echoes = ASKS_PASSWORD.replace(
        "[password]\nValue=\nLabel=Password\nIsSecret=true\nShouldAsk=true\n",
        "[password]\nValue=hunter22\nLabel=Password\nIsSecret=true\nShouldAsk=false\n",
    );
    let plugin = FakePlugin::new(&echoes, true);
    let item = kept_password("hunter22");
    let Some(w) = world_in(Some(State::with(&[item], false)), plugin.plugins()) else {
        return;
    };
    let rx = get_vpn(&w, ovpn_at("vpn.other.example", "1"), USER_ASKS);
    let Ok(Msg::Get { ask, done }) = w.msgs.recv_timeout(Duration::from_secs(10)) else {
        panic!("the box opens");
    };
    let Asked::Vpn(asked) = &ask.asked else {
        panic!("a VPN box");
    };
    let rows: Vec<_> = (asked.rows.iter())
        .map(|r| (r.key.as_str(), r.label.as_str(), r.value.as_str(), r.secret))
        .collect();
    assert_eq!(rows, [("password", "Password", "", true)]);
    done.try_send(Answer::Secrets {
        values: vec![Zeroizing::new("typed".into())],
        remember: false,
    })
    .unwrap();
    let secrets = vpn_secrets(reply(&rx));
    assert_eq!(secrets["password"], "typed");
    assert_eq!(secrets["cert-pass"], "kept");
}

#[test]
fn an_autoconnects_re_ask_for_a_kept_vpn_password_gets_no_secrets_and_a_balloon() {
    let plugin = FakePlugin::new(ASKS_PASSWORD, true);
    let item = kept_password("wrong");
    let Some(w) = world_in(Some(State::with(&[item], false)), plugin.plugins()) else {
        return;
    };
    let rx = get_vpn_hinted(&w, ovpn("1"), 0, &[]);
    assert_eq!(vpn_secrets(reply(&rx))["password"], "wrong");
    let rx = get_vpn_hinted(&w, ovpn("1"), rules::ALLOW_INTERACTION, &REFUSED);
    assert_eq!(reply(&rx), error("NoSecrets"), "never the refused password");
    assert_eq!(plugin.seen("argv"), None);
    let offer = w.offers.try_recv().expect("the refusal offers the balloon");
    assert_eq!(offer.uuid, "u-2");
}

#[test]
fn a_challenge_after_a_kept_password_is_no_refusal() {
    let plugin = FakePlugin::new(ASKS_PASSWORD, true);
    let item = kept_password("hunter22");
    let Some(w) = world_in(Some(State::with(&[item], false)), plugin.plugins()) else {
        return;
    };
    let rx = get_vpn(&w, ovpn("1"), rules::USER_REQUESTED);
    assert_eq!(vpn_secrets(reply(&rx))["password"], "hunter22");
    let challenge = [
        "x-dynamic-challenge:challenge-response",
        "x-vpn-message:Enter the code",
    ];
    let _rx = get_vpn_hinted(&w, ovpn("1"), USER_ASKS, &challenge);
    let Ok(Msg::Get { ask, .. }) = w.msgs.recv_timeout(Duration::from_secs(10)) else {
        panic!("the challenge reaches the box");
    };
    assert!(!ask.again, "the password was accepted");
    let argv = plugin.seen("argv").expect("the dialog ran");
    assert!(!argv.contains(" -r "), "{argv}");
    let stdin = plugin.seen("stdin").unwrap();
    assert!(stdin.contains("SECRET_KEY=password\nSECRET_VAL=hunter22\n\n"));
}

#[test]
fn a_refused_password_a_dialog_asks_nothing_for_gets_no_secrets() {
    let plugin = FakePlugin::new(
        "[VPN Plugin UI]\nVersion=2\n[password]\nValue=wrong\n",
        true,
    );
    let item = kept_password("wrong");
    let Some(w) = world_in(Some(State::with(&[item], false)), plugin.plugins()) else {
        return;
    };
    let rx = get_vpn(&w, ovpn("1"), rules::USER_REQUESTED);
    assert_eq!(vpn_secrets(reply(&rx))["password"], "wrong");
    let rx = get_vpn_hinted(&w, ovpn("1"), USER_ASKS, &REFUSED);
    assert_eq!(reply(&rx), error("NoSecrets"));
    assert!(w.msgs.try_recv().is_err(), "no box");
}

/// `dict` with NetworkManager's copy of the VPN secret `key`, as it sends a saved system one.
fn with_sent(mut dict: Dict, key: &str, value: &str) -> Dict {
    let secrets = HashMap::from([(key.to_owned(), value.to_owned())]);
    let secrets = OwnedVariant::try_from(Variant::from(secrets)).unwrap();
    dict.get_mut("vpn")
        .unwrap()
        .insert("secrets".into(), secrets);
    dict
}

#[test]
fn a_saved_vpn_password_the_plugin_asks_for_again_boxes_empty_and_says_it_was_refused() {
    let echoes = ASKS_PASSWORD.replace("[password]\nValue=\n", "[password]\nValue=wrong\n");
    let plugin = FakePlugin::new(&echoes, true);
    let Some(w) = world_in(None, plugin.plugins()) else {
        return;
    };
    let rx = get_vpn_hinted(
        &w,
        with_sent(ovpn("0"), "password", "wrong"),
        USER_ASKS,
        &REFUSED,
    );
    let Ok(Msg::Get { ask, done }) = w.msgs.recv_timeout(Duration::from_secs(10)) else {
        panic!("the re-ask reaches the box");
    };
    assert!(ask.again, "the box says the password was not accepted");
    let Asked::Vpn(asked) = &ask.asked else {
        panic!("a VPN box");
    };
    assert_eq!(asked.rows[0].value.as_str(), "", "the box opens empty");
    let argv = plugin.seen("argv").expect("the dialog ran");
    assert!(argv.contains(" -i -r "), "{argv}");
    let stdin = plugin.seen("stdin").unwrap();
    assert!(!stdin.contains("SECRET_KEY=password"), "{stdin}");
    done.try_send(Answer::Secrets {
        values: vec![Zeroizing::new("right".into())],
        remember: false,
    })
    .unwrap();
    assert_eq!(vpn_secrets(reply(&rx))["password"], "right");
}

#[test]
fn a_vpn_password_typed_in_the_box_and_asked_for_again_was_refused() {
    let plugin = FakePlugin::new(ASKS_PASSWORD, true);
    let Some(w) = world_in(None, plugin.plugins()) else {
        return;
    };
    let ask_once = || {
        let rx = get_vpn_hinted(&w, ovpn("0"), USER_ASKS, &REFUSED);
        let Ok(Msg::Get { ask, done }) = w.msgs.recv_timeout(Duration::from_secs(10)) else {
            panic!("the request reaches the box");
        };
        done.try_send(Answer::Secrets {
            values: vec![Zeroizing::new("typo".into())],
            remember: false,
        })
        .unwrap();
        assert_eq!(vpn_secrets(reply(&rx))["password"], "typo");
        ask.again
    };
    assert!(!ask_once(), "nothing was answered before");
    assert!(ask_once(), "the server refused the typed password");
}

#[test]
fn a_vpn_password_typed_in_the_plugins_window_and_asked_for_again_was_refused() {
    let plugin = FakePlugin::windowed(&answers("typo"));
    let Some(w) = world_in(None, plugin.plugins()) else {
        return;
    };
    let ask_once = || {
        let rx = get_vpn_hinted(&w, ovpn("0"), USER_ASKS, &REFUSED);
        assert_eq!(vpn_secrets(reply(&rx))["password"], "typo");
        plugin.seen("argv").expect("the window ran")
    };
    let first = ask_once();
    assert!(
        !first.contains(" -r "),
        "nothing was answered before: {first}"
    );
    let again = ask_once();
    assert!(again.contains(" -i -r "), "{again}");
}

#[test]
fn a_vpn_password_typed_for_an_agent_owned_profile_is_stored_under_the_plugin() {
    let plugin = FakePlugin::new(ASKS_PASSWORD, true);
    let Some(w) = world_in(Some(State::default()), plugin.plugins()) else {
        return;
    };
    let nm = saved(&w, ovpn("1"), Fake::default());
    let rx = get_vpn(&w, ovpn("1"), USER_ASKS);
    let Ok(Msg::Get { done, .. }) = w.msgs.recv_timeout(Duration::from_secs(10)) else {
        panic!("the request reaches the box");
    };
    done.try_send(Answer::Secrets {
        values: vec![Zeroizing::new("hunter22".into())],
        remember: false,
    })
    .unwrap();
    assert_eq!(vpn_secrets(reply(&rx))["password"], "hunter22");
    nm.set(ACTIVATED);
    let state = &w.keyring.as_ref().unwrap().state;
    reprisebus::testbus::until("the password is stored", || !state.lock().items.is_empty());
    let item = state.lock().items[&0].clone();
    assert_eq!(
        item.label,
        format!("VPN password secret for Office/{OPENVPN}/vpn")
    );
    assert_eq!(item.attributes["setting-name"], "vpn");
    assert_eq!(item.attributes["setting-key"], "password");
    assert_eq!(item.secret, "hunter22");
    assert_eq!(
        state.lock().items.len(),
        1,
        "cert-pass is the plugin's, not typed"
    );
}

#[test]
fn a_vpn_request_that_may_not_box_never_runs_the_plugin() {
    let plugin = FakePlugin::new(ASKS_PASSWORD, true);
    let Some(w) = world_in(None, plugin.plugins()) else {
        return;
    };
    for flags in [0, rules::ALLOW_INTERACTION] {
        let rx = get_vpn(&w, ovpn("2"), flags);
        assert_eq!(reply(&rx), error("NoSecrets"), "flags {flags:#x}");
    }
    lock(&w.expected).facts = Some(Facts {
        locked: true,
        ..SEEN
    });
    let rx = get_vpn(&w, ovpn("2"), USER_ASKS);
    assert_eq!(reply(&rx), error("NoSecrets"), "locked");
    assert_eq!(plugin.seen("argv"), None);
}

/// An old-style dialog's tail: it answers `password` and waits for `QUIT`.
const ANSWERS_THEN_QUITS: &str = "printf 'password\\nhunter22\\n\\n\\n'\n\
    while read -r l; do [ \"$l\" = QUIT ] && exit 0; done\nexit 3";

/// An old-style dialog's tail that answers `password` with `value`.
fn answers(value: &str) -> String {
    ANSWERS_THEN_QUITS.replace("hunter22", value)
}

#[test]
fn a_plugin_without_the_external_ui_mode_asks_in_its_own_window() {
    let plugin = FakePlugin::windowed(ANSWERS_THEN_QUITS);
    let Some(w) = world_in(Some(State::default()), plugin.plugins()) else {
        return;
    };
    let connecting = saved(&w, ovpn("1"), Fake::default());
    let rx = get_vpn(&w, ovpn("1"), USER_ASKS);
    assert_eq!(
        vpn_secrets(reply(&rx)),
        HashMap::from([("password".to_owned(), "hunter22".to_owned())])
    );
    assert!(w.msgs.try_recv().is_err(), "no box of the agent's");
    assert_eq!(
        plugin.seen("argv").unwrap().trim(),
        format!("-u u-2 -n Office -s {OPENVPN} -i -t x-vpn-message:Code")
    );
    let stdin = plugin.seen("stdin").unwrap();
    assert!(
        stdin.contains("DATA_KEY=remote\nDATA_VAL=vpn.example.com\n"),
        "{stdin}"
    );
    let rx = get_vpn_hinted(&w, ovpn("1"), rules::ALLOW_INTERACTION, &REFUSED);
    assert_eq!(
        reply(&rx),
        error("NoSecrets"),
        "the window's answer is noted"
    );
    assert!(w.offers.try_recv().is_ok(), "the re-ask offers the balloon");
    let state = &w.keyring.as_ref().unwrap().state;
    assert!(state.lock().items.is_empty(), "stored once the VPN is up");
    connecting.set(ACTIVATED);
    reprisebus::testbus::until("the password is stored", || !state.lock().items.is_empty());
    let item = state.lock().items[&0].clone();
    assert_eq!(item.attributes["setting-key"], "password");
    assert_eq!(item.secret, "hunter22");
}

struct FakeA11yLauncher;

#[zbus::interface(name = "org.a11y.Bus")]
impl FakeA11yLauncher {
    fn get_address(&self) -> String {
        "unix:path=/run/user/1000/at-spi/bus".into()
    }
}

#[test]
fn a_plugins_own_window_gets_the_accessibility_bus_and_no_session_bus() {
    let plugin = FakePlugin::windowed(&format!("env > \"$SEEN.env\"\n{ANSWERS_THEN_QUITS}"));
    let Some(w) = world_in(Some(State::default()), plugin.plugins()) else {
        return;
    };
    let _launcher = zbus::block_on(async {
        let conn = connect(&w._bus.1).await;
        reprisebus::testbus::serve(&conn, "/org/a11y/bus", FakeA11yLauncher).await;
        conn.request_name("org.a11y.Bus").await.unwrap();
        conn
    });
    let rx = get_vpn(&w, ovpn("1"), USER_ASKS);
    assert_eq!(vpn_secrets(reply(&rx))["password"], "hunter22");
    let env = plugin.seen("env").unwrap();
    let lines: Vec<&str> = env.lines().collect();
    assert!(
        lines.contains(&"AT_SPI_BUS_ADDRESS=unix:path=/run/user/1000/at-spi/bus"),
        "{env}"
    );
    assert!(
        lines.contains(&"DBUS_SESSION_BUS_ADDRESS=unix:path=/nonexistent"),
        "{env}"
    );
}

/// Answers ann's kept "wrong" password from the keyring, then sends the plugin's re-ask.
fn refused_in_window(plugin: &FakePlugin) -> Option<(World, Receiver<Result<Dict, String>>)> {
    let item = kept_password("wrong");
    let w = world_in(Some(State::with(&[item], false)), plugin.plugins())?;
    let rx = get_vpn(&w, ovpn("1"), rules::USER_REQUESTED);
    assert_eq!(vpn_secrets(reply(&rx))["password"], "wrong");
    assert_eq!(plugin.seen("argv"), None, "the keyring answered alone");
    let rx = get_vpn_hinted(&w, ovpn("1"), USER_ASKS, &REFUSED);
    Some((w, rx))
}

#[test]
fn a_password_retyped_in_the_window_after_a_refusal_goes_back_and_replaces_the_item() {
    let plugin = FakePlugin::windowed(&answers("right"));
    let Some((w, rx)) = refused_in_window(&plugin) else {
        return;
    };
    let connecting = saved(&w, ovpn("1"), Fake::default());
    assert_eq!(vpn_secrets(reply(&rx))["password"], "right");
    let argv = plugin.seen("argv").expect("the window ran");
    assert!(argv.contains(" -i -r "), "{argv}");
    let stdin = plugin.seen("stdin").unwrap();
    assert!(!stdin.contains("SECRET_KEY=password"), "{stdin}");
    let state = &w.keyring.as_ref().unwrap().state;
    assert!(
        (state.lock().items.values()).all(|i| i.secret == "wrong"),
        "replaced once the connection is up"
    );
    connecting.set(ACTIVATED);
    reprisebus::testbus::until("the typed password replaces the stored one", || {
        state.lock().items.values().any(|i| i.secret == "right")
    });
    assert_eq!(state.lock().items.len(), 1);
}

#[test]
fn a_window_giving_back_the_refused_password_gets_no_secrets() {
    let plugin = FakePlugin::windowed(&answers("wrong"));
    let Some((w, rx)) = refused_in_window(&plugin) else {
        return;
    };
    assert_eq!(reply(&rx), error("NoSecrets"));
    let stdin = plugin.seen("stdin").expect("the window ran");
    assert!(!stdin.contains("SECRET_KEY=password"), "{stdin}");
    let state = &w.keyring.as_ref().unwrap().state;
    let items: Vec<String> = (state.lock().items.values())
        .map(|i| i.secret.clone())
        .collect();
    assert_eq!(items, ["wrong"], "nothing stored");
}

#[test]
fn closing_the_plugins_window_stops_networkmanagers_search() {
    let plugin = FakePlugin::windowed("exit 1");
    let Some(w) = world_in(None, plugin.plugins()) else {
        return;
    };
    let rx = get_vpn(&w, ovpn("2"), USER_ASKS);
    assert_eq!(reply(&rx), error("UserCanceled"));
    let plugin = FakePlugin::windowed("exit 127");
    let Some(w) = world_in(None, plugin.plugins()) else {
        return;
    };
    let rx = get_vpn(&w, ovpn("2"), USER_ASKS);
    assert_eq!(reply(&rx), error("Failed"), "a dialog that cannot run");
}

#[test]
fn a_withdrawn_request_or_a_lock_closes_the_plugins_window() {
    for lock_it in [false, true] {
        let plugin = FakePlugin::windowed("echo $$ > \"$SEEN.pid\"\nsleep 60");
        let Some(w) = world_in(None, plugin.plugins()) else {
            return;
        };
        let rx = get_vpn(&w, ovpn("2"), USER_ASKS);
        let pid = plugin.dir.path().join("seen.pid");
        reprisebus::testbus::until("the window is up", || {
            std::fs::read_to_string(&pid).is_ok_and(|p| p.ends_with('\n'))
        });
        let want = if lock_it {
            lock(&w.expected).facts = Some(Facts {
                locked: true,
                ..SEEN
            });
            error("UserCanceled")
        } else {
            let path = OwnedObjectPath::try_from(CONNECTION).unwrap();
            let _ = call(&w.nm, &w.to, "CancelGetSecrets", (path, "vpn"));
            error("AgentCanceled")
        };
        assert_eq!(reply(&rx), want, "locked: {lock_it}");
        let pid = std::fs::read_to_string(&pid).unwrap();
        let stat = format!("/proc/{}/stat", pid.trim());
        reprisebus::testbus::until("the dialog is gone", || {
            std::fs::read_to_string(&stat).map_or(true, |s| s.contains(") Z"))
        });
    }
}

#[test]
fn an_autoconnect_vpn_offers_its_balloon_only_with_a_dialog_to_run() {
    let plugin = FakePlugin::new(ASKS_PASSWORD, true);
    let Some(w) = world_in(None, plugin.plugins()) else {
        return;
    };
    let rx = get_vpn(&w, ovpn("2"), rules::ALLOW_INTERACTION);
    assert_eq!(reply(&rx), error("NoSecrets"));
    let offer = w.offers.try_recv().expect("a balloon is offered");
    assert_eq!(
        (offer.uuid.as_str(), offer.network.as_str()),
        ("u-2", "Office")
    );
    assert_eq!(offer.icon, crate::vpnbox::ICON_NAME);
    assert_eq!(plugin.seen("argv"), None, "the dialog waits for the click");
    let Some(w) = world() else {
        return;
    };
    let rx = get_vpn(&w, ovpn("2"), rules::ALLOW_INTERACTION);
    assert_eq!(reply(&rx), error("NoSecrets"));
    assert!(w.offers.try_recv().is_err(), "no plugin, no balloon");
}

#[test]
fn an_unreadable_answer_fails_the_request_for_the_next_agent() {
    let plugin = FakePlugin::new("[VPN Plugin UI]\nVersion=9\n", true);
    let Some(w) = world_in(None, plugin.plugins()) else {
        return;
    };
    let rx = get_vpn(&w, ovpn("2"), USER_ASKS);
    assert_eq!(reply(&rx), error("Failed"));
}

#[test]
fn a_dialog_that_fails_without_a_word_fails_the_request_for_the_next_agent() {
    let plugin = FakePlugin::ending("exit 127", true);
    let Some(w) = world_in(None, plugin.plugins()) else {
        return;
    };
    let rx = get_vpn(&w, ovpn("2"), USER_ASKS);
    assert_eq!(reply(&rx), error("Failed"));
    assert!(w.msgs.try_recv().is_err(), "no box");
}

mod dial;

#[test]
fn unlock_keyring_prompts_only_where_a_box_could_open() {
    let Some(w) = world_with(Some(State::with(&[stored_psk("k")], true))) else {
        return;
    };
    let caller = zbus::block_on(connect(&w._bus.1));
    let unlock = || {
        let name = reprisebus::netagent::name("7").unwrap();
        let (path, iface) = (reprisebus::netagent::PATH, reprisebus::netagent::INTERFACE);
        let call = caller.call_method(Some(name.as_str()), path, Some(iface), "UnlockKeyring", &());
        zbus::block_on(call)
            .unwrap()
            .body()
            .deserialize::<bool>()
            .unwrap()
    };
    let state = &w.keyring.as_ref().unwrap().state;
    lock(&w.expected).facts = None;
    assert!(!unlock(), "no box could open, so no prompt");
    assert!(state.lock().locked);
    lock(&w.expected).facts = Some(SEEN);
    assert!(unlock(), "the prompt unlocked it");
    assert!(!state.lock().locked);
}
