//! The agent's side of NetworkManager: the session's name on the session bus, registration with
//! NetworkManager's agent manager (again for every new owner of its name), and `SecretAgent` at
//! [`PATH`], and logind's state of the session for the request model. `GetSecrets` stays pending
//! until the box is done or [`DEADLINE`] passes; zbus runs each call on its own task, so
//! `CancelGetSecrets` gets through meanwhile.
//!
//! Order: zbus starts a task per call in the order the calls arrive, and a handler checks the
//! caller and posts to the model, or notes the request as routing, before its first await, so a
//! `CancelGetSecrets` finds the `GetSecrets` it follows. Each post is made under the lock of
//! [`Owner`], which a new owner of NetworkManager's name takes to post [`Msg::CancelAll`], so no
//! request of an old owner comes after it.
//!
//! Routing: a request for a connection this session's network program `Expect`ed boxes here.
//! Otherwise every other session's agent is asked `Expects` on the session bus, within
//! [`ASK_OTHERS`]; when one does, NetworkManager is handed on to it. `Expect` and `Expects` are
//! answered on the session bus connection's own thread from [`Expected`], never through the
//! model, so two agents asking each other never wait on each other.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use reprisekit::tr;
use serde::ser::{Serialize, SerializeMap, Serializer};
use zbus::message::Header;
use zbus::zvariant::Type;
use zbus::{OwnedObjectPath, OwnedVariant, Signature, Variant};
use zeroize::Zeroizing;

use crate::dict::{self, Decoded, Hints, Skipped};
use crate::model::{self, Answer, Ask, Expected, Facts, Id, Key, Refusal};
use crate::need;

pub const PATH: &str = "/org/freedesktop/NetworkManager/SecretAgent";
const NM: &str = "org.freedesktop.NetworkManager";
const MANAGER_PATH: &str = "/org/freedesktop/NetworkManager/AgentManager";
const MANAGER: &str = "org.freedesktop.NetworkManager.AgentManager";
/// `RegisterWithCapabilities`' VPN_HINTS: the agent reads the hints VPN plugins send.
const VPN_HINTS: u32 = 0x1;
/// How long a request waits for its box, under NetworkManager's 120 s for the call: NetworkManager
/// doesn't cancel when its own wait ends.
pub const DEADLINE: Duration = Duration::from_secs(110);
const BACKOFF_MAX: Duration = Duration::from_secs(60);
/// The pause after a failed logind or active connection read, doubling up to [`READ_RETRY_MAX`].
const READ_RETRY: Duration = Duration::from_millis(500);
const READ_RETRY_MAX: Duration = Duration::from_secs(8);
/// How long one read of the session's state may take.
const READ_LIMIT: Duration = Duration::from_secs(5);
/// How long a registration may take: NetworkManager replies once polkit has authorised the agent,
/// which can take longer than [`reprisebus::METHOD_TIMEOUT`] while the session starts.
const REGISTER: Duration = Duration::from_secs(30);
/// The error NetworkManager gives a second registration of an identifier, as after a timed-out one
/// it went on to take.
const PERMISSION_DENIED: &str = "org.freedesktop.NetworkManager.AgentManager.PermissionDenied";
/// How long Unregister may hold up the end of the process.
const UNREGISTER: Duration = Duration::from_secs(2);

const LOGIN: &str = "org.freedesktop.login1";
const LOGIN_PATH: &str = "/org/freedesktop/login1";
const SEATS: &str = "/org/freedesktop/login1/seat";
const SESSION_IFACE: &str = "org.freedesktop.login1.Session";
const SEAT_IFACE: &str = "org.freedesktop.login1.Seat";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";

const NM_PATH: &str = "/org/freedesktop/NetworkManager";
const ACTIVES: &str = "/org/freedesktop/NetworkManager/ActiveConnection";
const ACTIVE_IFACE: &str = "org.freedesktop.NetworkManager.Connection.Active";
/// `NMActiveConnectionState` ACTIVATING.
const ACTIVATING: u32 = 1;
/// The most active connections a read follows; past it the read fails and keeps what was known.
const ACTIVES_MAX: usize = 64;
/// How long another session's agent may take to say whether it expects a connection, and the
/// bus to list them.
const ASK_OTHERS: Duration = Duration::from_secs(1);
/// The most other agents asked.
const OTHERS_MAX: usize = 16;

pub enum Msg {
    Get {
        ask: Ask,
        done: async_channel::Sender<Answer>,
    },
    Cancel(Key),
    /// NetworkManager's name changed owner: the old owner's requests are dead.
    CancelAll,
    /// The request's handler gave up at [`DEADLINE`] and has answered.
    Expired(Id),
    /// logind's state of the session, at the start and after each change; None while logind
    /// can't be read.
    Facts(Option<Facts>),
    /// The system bus closed: no request can come or be answered.
    Closed,
}

#[derive(zbus::DBusError, Debug)]
#[zbus(prefix = "org.freedesktop.NetworkManager.SecretAgent")]
pub enum Error {
    #[zbus(error)]
    ZBus(zbus::Error),
    PermissionDenied(String),
    InvalidConnection(String),
    UserCanceled(String),
    AgentCanceled(String),
    NoSecrets(String),
    Failed(String),
}

impl From<Refusal> for Error {
    fn from(r: Refusal) -> Error {
        Error::NoSecrets(r.to_string())
    }
}

/// A `GetSecrets` reply: one secret of one setting, serialised straight from its `Zeroizing`.
pub struct Secrets {
    setting: String,
    key: &'static str,
    value: Zeroizing<String>,
}

impl Type for Secrets {
    const SIGNATURE: &'static Signature = Decoded::SIGNATURE;
}

impl Serialize for Secrets {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut outer = s.serialize_map(Some(1))?;
        outer.serialize_entry(&self.setting, &SecretGroup(self))?;
        outer.end()
    }
}

struct SecretGroup<'a>(&'a Secrets);

impl Serialize for SecretGroup<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut group = s.serialize_map(Some(1))?;
        group.serialize_entry(self.0.key, &Variant::from(self.0.value.as_str()))?;
        group.end()
    }
}

/// What [`Owner`] guards.
#[derive(Default)]
pub struct Held {
    /// NetworkManager's unique name.
    name: Option<String>,
    /// The requests asking other agents before they reach the model, by key.
    routing: HashMap<Key, Id>,
}

/// NetworkManager's unique name, kept by [`keep_registered`]. Only it may call the agent.
#[derive(Clone, Default)]
pub struct Owner(Arc<Mutex<Held>>);

impl Owner {
    fn lock(&self) -> MutexGuard<'_, Held> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Whether `hdr`'s sender holds NetworkManager's name.
    fn check(&self, hdr: &Header<'_>) -> Result<(), Error> {
        self.held(hdr).map(drop)
    }

    /// The lock, if `hdr`'s sender holds NetworkManager's name.
    fn held(&self, hdr: &Header<'_>) -> Result<MutexGuard<'_, Held>, Error> {
        let owner = self.lock();
        let sender = hdr.sender().map(|s| s.as_str());
        if reprisebus::sent_by(sender, owner.name.as_deref()) {
            return Ok(owner);
        }
        log::warn!("refusing a secret agent call from {sender:?}, which is not {NM}");
        Err(Error::PermissionDenied(format!(
            "only {NM} may call the agent"
        )))
    }

    /// Posts `msg` if `hdr`'s sender holds NetworkManager's name. A request or a cancel for a
    /// key ends the routing of an older request for it.
    fn post(
        &self,
        hdr: &Header<'_>,
        poster: &repriseapp::Poster<Msg>,
        msg: Msg,
    ) -> Result<(), Error> {
        let mut held = self.held(hdr)?;
        match &msg {
            Msg::Get { ask, .. } => held.routing.remove(&ask.key),
            Msg::Cancel(key) => held.routing.remove(key),
            _ => None,
        };
        poster.post(msg);
        Ok(())
    }

    /// Notes request `id` for `key` as routing, if `hdr`'s sender holds NetworkManager's name.
    fn route(&self, hdr: &Header<'_>, key: &Key, id: Id) -> Result<(), Error> {
        self.held(hdr)?.routing.insert(key.clone(), id);
        Ok(())
    }

    /// Ends the routing of request `id` for `key`; the lock if it was still routing, else None:
    /// NetworkManager withdrew it, sent a newer one for its key, or restarted.
    fn routed(&self, key: &Key, id: Id) -> Option<MutexGuard<'_, Held>> {
        let mut held = self.lock();
        (held.routing.get(key) == Some(&id)).then(|| {
            held.routing.remove(key);
            held
        })
    }

    /// NetworkManager's name has `owner` now: the old owner's requests end.
    fn changed(&self, owner: Option<String>, poster: &repriseapp::Poster<Msg>) {
        let mut held = self.lock();
        held.name = owner;
        held.routing.clear();
        poster.post(Msg::CancelAll);
    }
}

/// The connections expected, shared by the session bus's [`Expectations`], the request handlers
/// and the box.
pub type Shared = Arc<Mutex<Expected>>;

pub fn lock(e: &Shared) -> MutexGuard<'_, Expected> {
    e.lock().unwrap_or_else(|e| e.into_inner())
}

/// `reprisebus::netagent`'s object on the session bus: the network program's `Expect`, and the
/// other sessions' agents' `Expects`.
struct Expectations {
    expected: Shared,
    /// Wakes [`follow_expected`] to read the new connection's state.
    kick: async_channel::Sender<()>,
}

#[zbus::interface(name = "reprise.netagent.Expectations")]
impl Expectations {
    /// Whether a box for `uuid` can open in this session; only then is it expected.
    fn expect(&self, uuid: String) -> zbus::fdo::Result<bool> {
        if uuid.is_empty() || uuid.len() > model::UUID_MAX {
            return Err(zbus::fdo::Error::InvalidArgs(
                "not a connection uuid".into(),
            ));
        }
        let mut expected = lock(&self.expected);
        if !expected.may_box() {
            log::info!(
                "not expecting {uuid}: no box can open here ({:?})",
                expected.facts
            );
            return Ok(false);
        }
        log::info!("expecting {uuid}");
        expected.expect(&uuid, Instant::now());
        drop(expected);
        let _ = self.kick.try_send(());
        Ok(true)
    }

    fn expects(&self, uuid: String) -> bool {
        uuid.len() <= model::UUID_MAX && lock(&self.expected).expects(&uuid, Instant::now())
    }
}

/// `body` of a call to logind on `conn`, within the connection's method timeout.
async fn login<B, R>(
    conn: &zbus::Connection,
    path: &str,
    iface: &str,
    method: &str,
    body: &B,
) -> Option<R>
where
    B: serde::Serialize + zbus::zvariant::DynamicType,
    R: for<'d> zbus::zvariant::DynamicDeserialize<'d>,
{
    call(conn, LOGIN, path, iface, method, body).await
}

/// `body` of a call to `dest` on `conn`, within the connection's method timeout.
async fn call<B, R>(
    conn: &zbus::Connection,
    dest: &str,
    path: &str,
    iface: &str,
    method: &str,
    body: &B,
) -> Option<R>
where
    B: serde::Serialize + zbus::zvariant::DynamicType,
    R: for<'d> zbus::zvariant::DynamicDeserialize<'d>,
{
    let reply = conn
        .call_method(Some(dest), path, Some(iface), method, body)
        .await;
    match reply.and_then(|m| m.body().deserialize::<R>()) {
        Ok(r) => Some(r),
        Err(e) => {
            log::warn!("{dest} {method} on {path}: {e}");
            None
        }
    }
}

/// logind's state of session `session` at `path`; None when logind can't say.
async fn facts(conn: &zbus::Connection, session: &str, path: &str) -> Option<Facts> {
    let props: reprisebus::Props =
        login(conn, path, PROPERTIES, "GetAll", &(SESSION_IFACE,)).await?;
    let locked = reprisebus::prop::<bool>(&props, "LockedHint")?;
    let active = reprisebus::prop::<bool>(&props, "Active")?;
    let (seat, seat_path) = reprisebus::prop::<(String, OwnedObjectPath)>(&props, "Seat")?;
    let in_front = if seat.is_empty() {
        false
    } else {
        let front: OwnedVariant = login(
            conn,
            seat_path.as_str(),
            PROPERTIES,
            "Get",
            &(SEAT_IFACE, "ActiveSession"),
        )
        .await?;
        let (front, _) = <(String, OwnedObjectPath)>::try_from(front).ok()?;
        front == session
    };
    Some(Facts {
        locked,
        active,
        in_front,
    })
}

/// The `PropertiesChanged` of the session at `path` and of every seat.
fn session_rules(path: &str) -> zbus::Result<Vec<zbus::MatchRule<'_>>> {
    let changed = || {
        zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .sender(LOGIN)
            .interface(PROPERTIES)
            .member("PropertiesChanged")
    };
    let session = changed().path(path).arg(0, SESSION_IFACE).build()?;
    let seats = changed().path_namespace(SEATS).arg(0, SEAT_IFACE).build()?;
    Ok(vec![session, seats])
}

/// The signals of `rules` as one stream; None when none could be added.
async fn subscribe(
    conn: &zbus::Connection,
    rules: Vec<zbus::MatchRule<'_>>,
) -> Option<futures_util::stream::SelectAll<zbus::MessageStream>> {
    let mut all = futures_util::stream::SelectAll::new();
    for rule in rules {
        let shown = rule.to_string();
        match zbus::MessageStream::for_match_rule(rule, conn, None).await {
            Ok(s) => all.push(s),
            Err(e) => log::warn!("cannot watch {shown}: {e}"),
        }
    }
    (!all.is_empty()).then_some(all)
}

/// The pause after a failed logind or active connection read that followed a pause of `last`.
fn read_retry(last: Option<Duration>) -> Duration {
    last.map_or(READ_RETRY, |d| (d * 2).min(READ_RETRY_MAX))
}

/// `read` within [`READ_LIMIT`], tried again after [`read_retry`] until it gives a value. Each
/// failure posts `Msg::Facts(None)`, so no box is up while the session's state is unknown.
async fn retried<T, F: Future<Output = Option<T>>>(
    mut read: impl FnMut() -> F,
    post: &mut impl FnMut(Option<Facts>),
) -> T {
    let mut pause = None;
    loop {
        let late = async {
            async_io::Timer::after(READ_LIMIT).await;
            None
        };
        if let Some(v) = futures_lite::future::or(read(), late).await {
            return v;
        }
        post(None);
        let p = read_retry(pause);
        pause = Some(p);
        async_io::Timer::after(p).await;
    }
}

/// Posts logind's state of `session` as [`Msg::Facts`] at the start and after each change of the
/// session's or a seat's properties, and None while it can't be read or followed. A signal only
/// prompts a read, so a forged one changes nothing. Signals are drained while a read is out, and
/// those that come meanwhile make one read after it.
async fn follow_session(conn: &zbus::Connection, session: &str, poster: &repriseapp::Poster<Msg>) {
    let mut last = None;
    let mut post = |f: Option<Facts>| {
        if last != Some(f) {
            poster.post(Msg::Facts(f));
            last = Some(f);
        }
    };
    let (manager, body) = ("org.freedesktop.login1.Manager", (session,));
    let path: OwnedObjectPath = retried(
        || login(conn, LOGIN_PATH, manager, "GetSession", &body),
        &mut post,
    )
    .await;
    // Subscribed before the first read, so a change in between is seen.
    let changes = retried(
        || async {
            let rules = session_rules(path.as_str())
                .inspect_err(|e| log::warn!("cannot follow session {session}: {e}"))
                .ok()?;
            subscribe(conn, rules).await
        },
        &mut post,
    )
    .await;
    let (kick, kicked) = async_channel::bounded::<()>(1);
    let drain = changes.for_each(|_| {
        let _ = kick.try_send(());
        std::future::ready(())
    });
    let read = async {
        loop {
            let now = retried(|| facts(conn, session, path.as_str()), &mut post).await;
            post(Some(now));
            if kicked.recv().await.is_err() {
                return;
            }
        }
    };
    futures_lite::future::or(drain, read).await;
}

/// The uuids of NetworkManager's active connections that are activating; None when they can't all
/// be read. An active connection gone before its read is not activating.
async fn activating(conn: &zbus::Connection) -> Option<HashSet<String>> {
    let body = ("org.freedesktop.NetworkManager", "ActiveConnections");
    let all: OwnedVariant = call(conn, NM, NM_PATH, PROPERTIES, "Get", &body).await?;
    let all = Vec::<OwnedObjectPath>::try_from(all).ok()?;
    if all.len() > ACTIVES_MAX {
        log::warn!("{} active connections; not following them", all.len());
        return None;
    }
    let reads = all.iter().map(|path| async move {
        let path = path.as_str();
        let reply = conn
            .call_method(Some(NM), path, Some(PROPERTIES), "GetAll", &(ACTIVE_IFACE,))
            .await;
        match reply.and_then(|m| m.body().deserialize::<reprisebus::Props>()) {
            Ok(props) => {
                let state = reprisebus::prop::<u32>(&props, "State");
                let uuid = reprisebus::prop::<String>(&props, "Uuid");
                Some(uuid.filter(|u| state == Some(ACTIVATING) && u.len() <= model::UUID_MAX))
            }
            Err(e) if gone(&e) => Some(None),
            Err(e) => {
                log::warn!("{NM} GetAll on {path}: {e}");
                None
            }
        }
    });
    let read: Option<Vec<Option<String>>> = futures_util::future::join_all(reads)
        .await
        .into_iter()
        .collect();
    Some(read?.into_iter().flatten().collect())
}

/// Whether `e` says the object is no longer there. GDBus, which NetworkManager answers with,
/// names a path it no longer serves UnknownMethod or UnknownObject by version.
fn gone(e: &zbus::Error) -> bool {
    reprisebus::error::name(e).is_some_and(|n| {
        matches!(
            n.as_str(),
            "org.freedesktop.DBus.Error.UnknownObject" | "org.freedesktop.DBus.Error.UnknownMethod"
        )
    })
}

/// The signals after which an active connection may have started or left activating: the
/// manager's `ActiveConnections` and each active connection's `StateChanged`.
fn active_rules() -> zbus::Result<Vec<zbus::MatchRule<'static>>> {
    let from_nm = || {
        zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .sender(NM)
    };
    let manager = from_nm()
        .path(NM_PATH)
        .interface(PROPERTIES)
        .member("PropertiesChanged")
        .arg(0, "org.freedesktop.NetworkManager")
        .build()?;
    let states = from_nm()
        .path_namespace(ACTIVES)
        .interface(ACTIVE_IFACE)
        .member("StateChanged")
        .build()?;
    Ok(vec![manager, states])
}

/// Reads NetworkManager's active connections into `expected` after each `Expect` (`kicked`) and
/// each signal of [`active_rules`], while anything is expected. A signal only prompts a read, so
/// a forged one changes nothing. A failed read keeps what was known but tags no box, and is
/// tried again after [`read_retry`] or the next signal, whichever comes first.
async fn follow_expected(
    conn: &zbus::Connection,
    expected: &Shared,
    kick: async_channel::Sender<()>,
    kicked: async_channel::Receiver<()>,
) {
    let changes = match active_rules() {
        Ok(rules) => subscribe(conn, rules).await,
        Err(e) => {
            log::warn!("cannot follow NetworkManager's active connections: {e}");
            None
        }
    };
    let drain = async {
        match changes {
            Some(changes) => {
                changes
                    .for_each(|_| {
                        let _ = kick.try_send(());
                        std::future::ready(())
                    })
                    .await
            }
            None => std::future::pending().await,
        }
    };
    let read = async {
        while kicked.recv().await.is_ok() {
            let mut pause = None;
            while !lock(expected).uuids().is_empty() {
                let late = async {
                    async_io::Timer::after(READ_LIMIT).await;
                    None
                };
                if let Some(now) = futures_lite::future::or(activating(conn), late).await {
                    lock(expected).read(&now, Instant::now());
                    break;
                }
                lock(expected).read_failed();
                let p = read_retry(pause);
                pause = Some(p);
                let wait = async {
                    async_io::Timer::after(p).await;
                };
                let kick = async {
                    if kicked.recv().await.is_err() {
                        std::future::pending::<()>().await;
                    }
                };
                futures_lite::future::or(wait, kick).await;
            }
        }
    };
    futures_lite::future::or(drain, read).await;
}

struct Agent {
    poster: repriseapp::Poster<Msg>,
    owner: Owner,
    next: AtomicU64,
    expected: Shared,
    /// The session bus, where the other sessions' agents are asked, and this agent's name on it.
    others: Option<(zbus::Connection, String)>,
}

impl Agent {
    /// The answer to a request NetworkManager sent and the dict passed.
    async fn answer(
        &self,
        hdr: &Header<'_>,
        settings: dict::Settings,
        key: Key,
        flags: u32,
    ) -> Result<Secrets, Error> {
        let secret = need::wanted(&settings, &key.setting, flags).ok_or(Refusal::NothingAsked)?;
        model::interactive(flags)?;
        let uuid = settings.text("connection", "uuid").to_owned();
        let network = match settings.text("connection", "id") {
            "" => &uuid,
            id => id,
        }
        .to_owned();
        drop(settings);
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let setting = key.setting.clone();
        let (done, wait) = async_channel::bounded(1);
        let ask = Ask {
            id,
            key,
            expected: !uuid.is_empty() && lock(&self.expected).request(&uuid, Instant::now()),
            uuid,
            network: network.clone(),
            secret,
            again: flags & reprise_network::rules::REQUEST_NEW != 0,
            wps: flags & reprise_network::rules::WPS_PBC_ACTIVE != 0,
            at: Instant::now(),
        };
        if ask.expected {
            self.owner.post(hdr, &self.poster, Msg::Get { ask, done })?;
        } else {
            self.owner.route(hdr, &ask.key, id)?;
            let elsewhere = self.expected_elsewhere(&ask.uuid).await;
            let Some(_held) = self.owner.routed(&ask.key, id) else {
                return Err(Error::AgentCanceled("the request was withdrawn".into()));
            };
            if elsewhere {
                // NetworkManager replaced any older request for the key with this one.
                self.poster.post(Msg::Cancel(ask.key));
                return Err(Refusal::ExpectedElsewhere.into());
            }
            self.poster.post(Msg::Get { ask, done });
        }
        let answer = reprisebus::within(DEADLINE, async { Ok(wait.recv().await) }).await;
        match answer {
            Ok(Ok(Answer::Secret(value))) => Ok(Secrets {
                setting,
                key: secret.key(),
                value,
            }),
            Ok(Ok(Answer::UserCanceled)) => Err(Error::UserCanceled("cancelled in the box".into())),
            Ok(Ok(Answer::NoSecrets(r))) => Err(r.into()),
            Ok(Ok(Answer::AgentCanceled) | Err(_)) => {
                Err(Error::AgentCanceled("the request was withdrawn".into()))
            }
            Err(_) => {
                self.poster.post(Msg::Expired(id));
                blocking::unblock(move || timed_out(&network)).detach();
                Err(Error::UserCanceled("nobody answered in time".into()))
            }
        }
    }
}

impl Agent {
    /// Whether another session's agent expects `uuid`: each is asked within [`ASK_OTHERS`], at
    /// once.
    async fn expected_elsewhere(&self, uuid: &str) -> bool {
        let Some((bus, own)) = &self.others else {
            return false;
        };
        if uuid.is_empty() {
            return false;
        }
        let list = async { Ok(zbus::fdo::DBusProxy::new(bus).await?.list_names().await?) };
        let names: zbus::Result<Vec<zbus::names::OwnedBusName>> =
            reprisebus::within(ASK_OTHERS, list).await;
        let names = match names {
            Ok(n) => n,
            Err(e) => {
                log::warn!("cannot list the other sessions' agents: {e}");
                return false;
            }
        };
        let others = names
            .iter()
            .map(|n| n.as_str())
            .filter(|n| n.starts_with(reprisebus::netagent::PREFIX) && n != own)
            .take(OTHERS_MAX);
        let asks = others.map(|name| async move {
            let (path, iface) = (reprisebus::netagent::PATH, reprisebus::netagent::INTERFACE);
            let body = (uuid,);
            let call = bus.call_method(Some(name), path, Some(iface), "Expects", &body);
            let reply = reprisebus::within(ASK_OTHERS, call).await;
            let yes = reply.and_then(|m| m.body().deserialize::<bool>());
            if yes.as_ref().is_ok_and(|y| *y) {
                log::info!("{name} expects {uuid}");
            }
            yes.unwrap_or(false)
        });
        futures_util::future::join_all(asks)
            .await
            .into_iter()
            .any(|y| y)
    }
}

/// The balloon saying the box for `network` closed at the deadline.
fn timed_out(network: &str) {
    let text = tr!("netagent-timed-out", network = network);
    let app = tr!("netagent-title");
    if let Err(e) = reprisebus::notify::notify(&app, crate::wifi::ICON_NAME, &text, "") {
        log::warn!("no balloon for the timeout: {e}");
    }
}

#[zbus::interface(name = "org.freedesktop.NetworkManager.SecretAgent")]
impl Agent {
    async fn get_secrets(
        &self,
        connection: Decoded,
        connection_path: OwnedObjectPath,
        setting_name: String,
        hints: Hints,
        flags: u32,
        #[zbus(header)] hdr: Header<'_>,
    ) -> Result<Secrets, Error> {
        self.owner.check(&hdr)?;
        let settings = connection
            .0
            .map_err(|e| Error::InvalidConnection(e.to_string()))?;
        let hints = hints
            .0
            .map_err(|e| Error::InvalidConnection(e.to_string()))?;
        if setting_name.len() > dict::STR_MAX {
            return Err(Error::InvalidConnection(
                "the setting name is too long".into(),
            ));
        }
        let uuid = settings.text("connection", "uuid").to_owned();
        let key = Key {
            path: connection_path.to_string(),
            setting: setting_name,
        };
        let setting = key.setting.clone();
        let out = self.answer(&hdr, settings, key, flags).await;
        let outcome = match &out {
            Ok(_) => "answered".to_owned(),
            Err(e) => format!("{e:?}"),
        };
        log::info!(
            "{uuid} {setting} flags {flags:#x}, {} hints: {outcome}",
            hints.len()
        );
        out
    }

    async fn cancel_get_secrets(
        &self,
        connection_path: OwnedObjectPath,
        setting_name: String,
        #[zbus(header)] hdr: Header<'_>,
    ) -> Result<(), Error> {
        let key = Key {
            path: connection_path.to_string(),
            setting: setting_name,
        };
        self.owner.post(&hdr, &self.poster, Msg::Cancel(key))
    }

    async fn save_secrets(
        &self,
        _connection: Skipped,
        _connection_path: OwnedObjectPath,
        #[zbus(header)] hdr: Header<'_>,
    ) -> Result<(), Error> {
        self.owner.check(&hdr)?;
        Err(Error::Failed("this agent stores no secrets".into()))
    }

    async fn delete_secrets(
        &self,
        _connection: Skipped,
        _connection_path: OwnedObjectPath,
        #[zbus(header)] hdr: Header<'_>,
    ) -> Result<(), Error> {
        self.owner.check(&hdr)
    }
}

/// Registers as `id`, within [`REGISTER`]. NetworkManager saying `id` is already registered
/// counts as done: an earlier try it went on to take timed out here.
async fn register(manager: &zbus::Proxy<'_>, id: &str) -> zbus::Result<()> {
    let (flags, body) = (zbus::proxy::MethodFlags::empty(), (id, VPN_HINTS));
    let call = manager.call_with_flags::<_, _, ()>("RegisterWithCapabilities", flags, &body);
    match reprisebus::within(REGISTER, call).await {
        Err(e) if already_registered(&e) => {
            log::info!("NetworkManager already has {id}: {e}");
            Ok(())
        }
        r => r.map(|_| ()),
    }
}

fn already_registered(e: &zbus::Error) -> bool {
    matches!(e, zbus::Error::MethodError(name, Some(text), _)
        if name.as_str() == PERMISSION_DENIED && text.contains("already registered"))
}

/// The pause after a refused registration that followed a pause of `last`: 1 s, doubling up to
/// a minute.
fn backoff(last: Option<Duration>) -> Duration {
    last.map_or(Duration::from_secs(1), |d| (d * 2).min(BACKOFF_MAX))
}

/// Registers as `id` whenever NetworkManager's name has an owner, subscribed first so no restart
/// is missed, and keeps `owner`. Each change of owner posts [`Msg::CancelAll`]; a refusal is tried
/// again after [`backoff`] until the owner changes. Returns when the bus closes, or at once when
/// NetworkManager can't be followed.
async fn keep_registered(
    conn: &zbus::Connection,
    id: &str,
    owner: &Owner,
    poster: &repriseapp::Poster<Msg>,
) {
    let proxy: zbus::Result<zbus::Proxy<'_>> = zbus::proxy::Builder::new(conn)
        .destination(NM)
        .path(MANAGER_PATH)
        .interface(MANAGER)
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .await;
    let owners = match &proxy {
        Ok(p) => p.receive_owner_changed().await.map(|o| (p, o)),
        Err(e) => Err(e.clone()),
    };
    let (manager, mut owners) = match owners {
        Ok(o) => o,
        Err(e) => {
            log::warn!("cannot follow NetworkManager ({e}); no secret agent");
            return;
        }
    };
    let first = reprisebus::name_owner(conn, NM).await;
    let mut owned = first.is_some();
    owner.lock().name = first;
    let mut pause = None;
    loop {
        if owned {
            match register(manager, id).await {
                Ok(()) => {
                    log::info!("registered with NetworkManager as {id}");
                    pause = None;
                }
                Err(e) => {
                    let p = backoff(pause);
                    log::warn!("NetworkManager refused the agent ({e}); trying again in {p:?}");
                    pause = Some(p);
                }
            }
        }
        let changed = match pause {
            Some(p) => {
                let retry = async {
                    async_io::Timer::after(p).await;
                    None
                };
                futures_lite::future::or(retry, async { Some(owners.next().await) }).await
            }
            None => Some(owners.next().await),
        };
        match changed {
            None => {}
            Some(None) => return,
            Some(Some(new)) => {
                owned = new.is_some();
                owner.changed(new.map(|n| n.to_string()), poster);
                pause = None;
            }
        }
    }
}

/// The system bus connection the agent is served on, for [`unregister`].
static SYSTEM: OnceLock<zbus::Connection> = OnceLock::new();
/// The session bus connection holding the session's agent name.
static SESSION: OnceLock<zbus::Connection> = OnceLock::new();

/// Takes this session's agent name, serves the agent and its expectations, and on a thread of its
/// own keeps it registered and follows the session and NetworkManager's active connections,
/// posting [`Msg::Closed`] once the system bus closes. None when there is no session to serve,
/// another agent holds its name, or no system bus.
pub fn start(waker: repriseapp::Waker) -> Option<(Receiver<Msg>, Shared)> {
    let session = std::env::var("XDG_SESSION_ID").unwrap_or_default();
    let Some(name) = reprisebus::netagent::name(&session) else {
        log::info!("no logind session ({session:?}); no secret agent");
        return None;
    };
    let timeout = reprisebus::METHOD_TIMEOUT;
    let bus =
        match reprisebus::connect(zbus::connection::Builder::session().method_timeout(timeout)) {
            Ok(b) => b,
            Err(e) => {
                log::info!("no session bus ({e}); no secret agent");
                return None;
            }
        };
    let expected = Shared::default();
    let (kick, kicked) = async_channel::bounded(1);
    let expectations = Expectations {
        expected: expected.clone(),
        kick: kick.clone(),
    };
    // Served before the name is taken, so a caller that finds the name finds the object.
    let path = reprisebus::netagent::PATH;
    if let Err(e) = reprisebus::wait(bus.object_server().at(path, expectations)) {
        log::warn!("cannot serve the expectations: {e}");
        return None;
    }
    let flags = zbus::fdo::RequestNameFlags::DO_NOT_QUEUE;
    match reprisebus::wait(bus.request_name_with_flags(name.as_str(), flags)) {
        Ok(zbus::fdo::RequestNameReply::PrimaryOwner) => {
            let _ = SESSION.set(bus.clone());
        }
        Ok(_) => {
            log::info!("another reprise-netagent owns {name}; exiting");
            return None;
        }
        Err(e) => {
            log::info!("cannot take {name} ({e}); no secret agent");
            return None;
        }
    }
    let system =
        match reprisebus::connect(zbus::connection::Builder::system().method_timeout(timeout)) {
            Ok(c) => c,
            Err(e) => {
                log::info!("no system bus ({e}); no secret agent");
                return None;
            }
        };
    let (poster, rx) = repriseapp::Poster::channel(waker);
    let owner = Owner::default();
    let agent = Agent {
        poster: poster.clone(),
        owner: owner.clone(),
        next: AtomicU64::new(1),
        expected: expected.clone(),
        others: Some((bus, name.clone())),
    };
    if let Err(e) = reprisebus::wait(system.object_server().at(PATH, agent)) {
        log::warn!("cannot serve the secret agent: {e}");
        return None;
    }
    let conn = system.clone();
    let _ = SYSTEM.set(system);
    let followed = expected.clone();
    std::thread::Builder::new()
        .name("reprise-netagent-bus".into())
        .spawn(move || {
            let follow = futures_lite::future::or(
                async {
                    follow_session(&conn, &session, &poster).await;
                    std::future::pending().await
                },
                async {
                    follow_expected(&conn, &followed, kick, kicked).await;
                    std::future::pending().await
                },
            );
            zbus::block_on(futures_lite::future::or(
                keep_registered(&conn, &name, &owner, &poster),
                follow,
            ));
            poster.post(Msg::Closed);
        })
        .ok()?;
    Some((rx, expected))
}

/// Tells NetworkManager the agent is leaving, so it asks the next agent at once.
pub fn unregister() {
    let Some(conn) = SYSTEM.get() else {
        return;
    };
    let call = conn.call_method(Some(NM), MANAGER_PATH, Some(MANAGER), "Unregister", &());
    match reprisebus::wait(reprisebus::within(UNREGISTER, call)) {
        Ok(_) => log::info!("unregistered from NetworkManager"),
        Err(e) => log::warn!("cannot unregister from NetworkManager: {e}"),
    }
}

#[cfg(test)]
mod tests;
