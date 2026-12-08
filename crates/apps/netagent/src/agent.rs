//! The agent's side of NetworkManager: the session's name on the session bus, registration with
//! NetworkManager's agent manager (again for every new owner of its name), `SecretAgent` at
//! [`PATH`], and the session's state for the request model: logind's, and the compositor's view.
//! `GetSecrets` stays pending until the box is done or [`DEADLINE`] passes; zbus runs each call on
//! its own task, so `CancelGetSecrets` gets through meanwhile.
//!
//! A request for an agent-owned key first reads the keyring, within [`LOOKUP_MAX`], and only one
//! the keyring can't answer goes on. A refused secret skips the keyring and boxes as not
//! accepted: REQUEST_NEW, or a kept secret that a request which may box asks for again soon after
//! its answer ([`answered`]). The keyring's unlock prompt shows only for a request that may box,
//! while the session expects its connection or is in front ([`Expected::may_prompt`]) and no
//! other session's agent expects it. A screen lock that ends the prompt cancels the request, as
//! it cancels a box; any other loss of the prompt leaves the request to the model, which hands it
//! on.
//! A key typed in a box is stored only once the activation it answered is ACTIVATED, and only by
//! the latest box for that key, so a wrong retype, a cancelled box or a failed activation leaves
//! the kept item, and an agent that dies before then leaves the keyring and the flags as they
//! were. WireGuard and open-system WEP connections come up whatever the key, so for them a wrong
//! key is stored too. The store may prompt while someone still sees the session unlocked
//! ([`Expected::may_box`]). A Remember row the person flipped writes the profile's flags once the
//! activation has left activating, since NetworkManager refuses a later request of an activation
//! whose profile changed; a flip to kept is written after its store, and a refused update deletes
//! the key stored for it. This runs on a task of its own, never on the connection's executor,
//! since NetworkManager may call the agent (SaveSecrets, a flags-0 GetSecrets) while it handles
//! the update.
//!
//! Order: zbus starts a task per call in the order the calls arrive, and a handler checks the
//! caller and takes its [`Watch`] before its first await, so a `CancelGetSecrets` finds the
//! `GetSecrets` it follows. A request whose watch ended neither posts to the model nor routes.
//! Watches are taken and ended, each post is made, and each request is noted as routing under the
//! lock of [`Owner`], which a new owner of NetworkManager's name takes to end every watch and post
//! [`Msg::CancelAll`], so no request of an old owner comes after it. Saves and deletes take their
//! uuid's turn ([`keyring::Turns`]) before their first await too, the store after a box once its
//! activation is up, and a lookup waits for the turns taken before it. A save may show the
//! keyring's prompt only for a connection this session expects.
//!
//! Routing: a request for a connection this session's network program `Expect`ed boxes here.
//! Otherwise every other session's agent is asked `Expects` on the session bus, within
//! [`ASK_OTHERS`]; when one does, NetworkManager is handed on to it. `Expect` and `Expects` are
//! answered on the session bus connection's own thread from [`Expected`], never through the
//! model, so two agents asking each other never wait on each other.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::pin::pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use reprise_network::rules;
use reprisebus::peer::HostOnly;
use reprisebus::secrets::{self, Until};
use reprisekit::tr;
use serde::ser::{Serialize, SerializeMap, Serializer};
use zbus::message::Header;
use zbus::zvariant::Type;
use zbus::{OwnedObjectPath, OwnedVariant, Signature, Variant};
use zeroize::Zeroizing;

use crate::answered::{self, Answered};
use crate::balloon;
use crate::dict::{self, Decoded, Hints};
use crate::keyring::{self, Slot};
use crate::model::{self, Answer, Ask, Expected, Facts, Id, Key, Refusal, View};
use crate::need;
use crate::remember;
use crate::seen_shared;
use crate::statefile::{self, StateFile};
use crate::unproven;
use crate::vpn;
use crate::wireguard;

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
/// The pause after a failed read of the session's state or the active connections, doubling up to
/// [`READ_RETRY_MAX`].
const READ_RETRY: Duration = Duration::from_millis(500);
const READ_RETRY_MAX: Duration = Duration::from_secs(8);
/// How many times one read of the session's state reads its seat before giving up on it.
const SETTLE_TRIES: usize = 3;
/// How long one read of the session's state may take.
const READ_LIMIT: Duration = Duration::from_secs(5);
/// How long the first registration waits for the session's state to be read.
const STATE_WAIT: Duration = Duration::from_secs(2);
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
const DBUS: &str = "org.freedesktop.DBus";
const DBUS_PATH: &str = "/org/freedesktop/DBus";

const NM_PATH: &str = "/org/freedesktop/NetworkManager";
const ACTIVES: &str = "/org/freedesktop/NetworkManager/ActiveConnection";
const ACTIVE_IFACE: &str = "org.freedesktop.NetworkManager.Connection.Active";
/// `NMActiveConnectionState` ACTIVATING.
pub(crate) const ACTIVATING: u32 = 1;
/// `NMActiveConnectionState` ACTIVATED.
pub(crate) const ACTIVATED: u32 = 2;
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
    /// The session's state, at the start and after each change; None while it can't be read.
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

/// A `GetSecrets` reply: secrets of one setting by their keyring keys
/// ([`need::Asked::keys`]), the asked ones and those carried back ([`need::carried`]),
/// serialised straight from their `Zeroizing`. WireGuard's preshared keys go back in `peers`,
/// each beside its peer's `public-key`.
pub struct Secrets {
    setting: String,
    values: Vec<(String, Zeroizing<String>)>,
    carried: Vec<(String, need::Carried)>,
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

/// What a `GetSecrets` answers with.
pub enum Reply {
    Key(Secrets),
    Vpn(vpn::Secrets),
}

impl Type for Reply {
    const SIGNATURE: &'static Signature = Decoded::SIGNATURE;
}

impl Serialize for Reply {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Reply::Key(k) => k.serialize(s),
            Reply::Vpn(v) => v.serialize(s),
        }
    }
}

struct SecretGroup<'a>(&'a Secrets);

impl Serialize for SecretGroup<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let wireguard = self.0.setting == wireguard::SETTING;
        let asked = (self.0.values.iter()).map(|(k, v)| (k, Variant::from(v.as_str())));
        let carried = self.0.carried.iter().map(|(k, v)| match v {
            need::Carried::Text(v) => (k, Variant::from(v.as_str())),
            need::Carried::Bytes(b) => (k, Variant::from(&b[..])),
        });
        let mut peers: Vec<HashMap<&str, Variant<'_>>> = Vec::new();
        let mut plain = Vec::new();
        for (key, value) in asked.chain(carried) {
            match wireguard.then(|| wireguard::peer_of(key)).flatten() {
                Some(public) => peers.push(HashMap::from([
                    ("public-key", Variant::from(public)),
                    ("preshared-key", value),
                ])),
                None => plain.push((key.as_str(), value)),
            }
        }
        let peers = (!peers.is_empty()).then(|| Variant::from(peers));
        let mut group = s.serialize_map(Some(plain.len() + usize::from(peers.is_some())))?;
        for (key, value) in &plain {
            group.serialize_entry(key, value)?;
        }
        if let Some(peers) = &peers {
            group.serialize_entry(wireguard::PEERS, peers)?;
        }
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
    next: u64,
    /// Each live watch's request key (none for a store after a box), and the sender whose drop
    /// ends it.
    watches: HashMap<u64, (Option<Key>, async_channel::Sender<()>)>,
}

/// A request's life before it reaches the model, or a store's after its box: a
/// `CancelGetSecrets` for its key, or a new owner of NetworkManager's name, ends it.
struct Watch {
    id: u64,
    ended: async_channel::Receiver<()>,
    owner: Owner,
}

impl Watch {
    fn live(&self) -> bool {
        !self.ended.is_closed()
    }

    async fn ended(&self) {
        let _ = self.ended.recv().await;
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.owner.lock().watches.remove(&self.id);
    }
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
    fn holder(&self, hdr: &Header<'_>) -> Option<MutexGuard<'_, Held>> {
        let owner = self.lock();
        let sender = hdr.sender().map(|s| s.as_str());
        reprisebus::sent_by(sender, owner.name.as_deref()).then_some(owner)
    }

    /// The lock, if `hdr`'s sender holds NetworkManager's name; else a refusal, logged.
    fn held(&self, hdr: &Header<'_>) -> Result<MutexGuard<'_, Held>, Error> {
        self.holder(hdr).ok_or_else(|| {
            let sender = hdr.sender().map(|s| s.as_str());
            log::warn!("refusing a secret agent call from {sender:?}, which is not {NM}");
            Error::PermissionDenied(format!("only {NM} may call the agent"))
        })
    }

    /// The lock, if `hdr`'s sender holds NetworkManager's name and `watch` is live.
    fn live(&self, hdr: &Header<'_>, watch: Option<&Watch>) -> Result<MutexGuard<'_, Held>, Error> {
        let held = self.held(hdr)?;
        match watch.is_none_or(Watch::live) {
            true => Ok(held),
            false => Err(withdrawn()),
        }
    }

    /// Posts `msg` if `hdr`'s sender holds NetworkManager's name and `watch` is live. A request
    /// or a cancel for a key ends the routing of an older request for it; a cancel ends its
    /// watches too.
    fn post(
        &self,
        hdr: &Header<'_>,
        poster: &repriseapp::Poster<Msg>,
        watch: Option<&Watch>,
        msg: Msg,
    ) -> Result<(), Error> {
        let mut held = self.live(hdr, watch)?;
        match &msg {
            Msg::Get { ask, .. } => {
                held.routing.remove(&ask.key);
            }
            Msg::Cancel(key) => {
                held.routing.remove(key);
                held.watches.retain(|_, (k, _)| k.as_ref() != Some(key));
            }
            _ => {}
        }
        poster.post(msg);
        Ok(())
    }

    /// Notes request `id` for `key` as routing, if `hdr`'s sender holds NetworkManager's name and
    /// `watch` is live.
    fn route(&self, hdr: &Header<'_>, key: &Key, id: Id, watch: &Watch) -> Result<(), Error> {
        self.live(hdr, Some(watch))?.routing.insert(key.clone(), id);
        Ok(())
    }

    /// A watch for request `key`, or for a store after a box with none, if `hdr`'s sender still
    /// holds NetworkManager's name.
    fn watch(&self, hdr: &Header<'_>, key: Option<Key>) -> Option<Watch> {
        let mut held = self.holder(hdr)?;
        let id = held.next;
        held.next += 1;
        let (alive, ended) = async_channel::bounded(1);
        held.watches.insert(id, (key, alive));
        Some(Watch {
            id,
            ended,
            owner: self.clone(),
        })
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

    /// NetworkManager's name has `owner` now: the old owner's requests and watches end.
    fn changed(&self, owner: Option<String>, poster: &repriseapp::Poster<Msg>) {
        let mut held = self.lock();
        held.name = owner;
        held.routing.clear();
        held.watches.clear();
        poster.post(Msg::CancelAll);
    }
}

fn withdrawn() -> Error {
    Error::AgentCanceled("the request was withdrawn".into())
}

/// The connections expected, shared by the session bus's [`Expectations`], the request handlers
/// and the box.
pub type Shared = Arc<Mutex<Expected>>;

pub fn lock(e: &Shared) -> MutexGuard<'_, Expected> {
    e.lock().unwrap_or_else(|e| e.into_inner())
}

/// Refuses a `Typed` or `Untyped` call for no profile, or past [`model::TYPED_KEYS_MAX`] values.
fn typed_args(uuid: &str, digests: &[String]) -> zbus::fdo::Result<()> {
    let digests_ok = digests.len() <= model::TYPED_KEYS_MAX
        && digests
            .iter()
            .all(|d| reprisebus::netagent::is_typed_digest(d));
    match !uuid.is_empty() && uuid.len() <= model::UUID_MAX && digests_ok {
        true => Ok(()),
        false => Err(zbus::fdo::Error::InvalidArgs(
            "not a connection's typed values".into(),
        )),
    }
}

/// `reprisebus::netagent`'s object on the session bus: the network program's `Expect`, `Typed`
/// and `Untyped`, and the other sessions' agents' `Expects`.
struct Expectations {
    expected: Shared,
    /// Wakes [`follow_expected`] to read the new connection's state.
    kick: async_channel::Sender<()>,
    host_only: HostOnly,
    /// One `UnlockKeyring` at a time, and when the last one left the keyring locked.
    unlocking: futures_util::lock::Mutex<Option<Instant>>,
}

/// How long `UnlockKeyring` is refused after a prompt that left the keyring locked, so a caller
/// can't bring the prompt back the moment it is cancelled.
const UNLOCK_REST: Duration = Duration::from_secs(5);

/// Every method refuses a sandboxed caller ([`HostOnly`]): an `Expect` makes the next box take
/// the focus, and `UnlockKeyring` shows the keyring's prompt with the keyboard.
#[zbus::interface(name = "reprise.netagent.Expectations")]
impl Expectations {
    /// Whether a box for `uuid` can open in this session; only then is it expected.
    async fn expect(
        &self,
        uuid: String,
        #[zbus(header)] hdr: Header<'_>,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> zbus::fdo::Result<bool> {
        self.host_only.check(conn, &hdr).await?;
        if uuid.is_empty() || uuid.len() > model::UUID_MAX {
            return Err(zbus::fdo::Error::InvalidArgs(
                "not a connection uuid".into(),
            ));
        }
        Ok(expect(&self.expected, &self.kick, &uuid))
    }

    /// Network Connections typed the values of `digests` ([`reprisebus::netagent::typed_digest`])
    /// for profile `uuid` into the update it is about to send: a save that carries one of them
    /// keeps it, though others may change the profile ([`keyring::save`]).
    async fn typed(
        &self,
        uuid: String,
        digests: Vec<String>,
        #[zbus(header)] hdr: Header<'_>,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> zbus::fdo::Result<()> {
        self.host_only.check(conn, &hdr).await?;
        typed_args(&uuid, &digests)?;
        log::info!(
            "{uuid}: {} values typed in Network Connections",
            digests.len()
        );
        lock(&self.expected).typed(&uuid, digests, Instant::now());
        Ok(())
    }

    /// The update [`Self::typed`] told of failed: its `digests` keep nothing.
    async fn untyped(
        &self,
        uuid: String,
        digests: Vec<String>,
        #[zbus(header)] hdr: Header<'_>,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> zbus::fdo::Result<()> {
        self.host_only.check(conn, &hdr).await?;
        typed_args(&uuid, &digests)?;
        log::info!("{uuid}: {} typed values withdrawn", digests.len());
        lock(&self.expected).untyped(&uuid, &digests);
        Ok(())
    }

    async fn expects(
        &self,
        uuid: String,
        #[zbus(header)] hdr: Header<'_>,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> zbus::fdo::Result<bool> {
        self.host_only.check(conn, &hdr).await?;
        Ok(uuid.len() <= model::UUID_MAX && lock(&self.expected).expects(&uuid, Instant::now()))
    }

    /// Network Connections' Saved Network Keys: unlocks the keyring through its prompt, since the
    /// compositor gives the keyboard only to the prompts this agent shows ([`keyring::unlock`]).
    /// Calls wait their turn, so a second finds the keyring the first unlocked. False while no
    /// box could open here, and for [`UNLOCK_REST`] after a prompt left the keyring locked; the
    /// prompt ends once no box could open.
    async fn unlock_keyring(
        &self,
        #[zbus(header)] hdr: Header<'_>,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> zbus::fdo::Result<bool> {
        self.host_only.check(conn, &hdr).await?;
        let mut last = self.unlocking.lock().await;
        let now = Instant::now();
        let resting = last.is_some_and(|at| now.saturating_duration_since(at) < UNLOCK_REST);
        if resting || !lock(&self.expected).may_box() {
            return Ok(false);
        }
        let unlocked = keyring::unlock(conn, lost(&self.expected, |e, _| e.may_box())).await;
        *last = (!unlocked).then(Instant::now);
        Ok(unlocked)
    }
}

/// Expects `uuid` if a box for it can open in this session, and wakes [`follow_expected`] through
/// `kick`; whether it did.
pub fn expect(expected: &Shared, kick: &async_channel::Sender<()>, uuid: &str) -> bool {
    let mut e = lock(expected);
    if !e.may_box() {
        log::info!("not expecting {uuid}: no box can open here ({:?})", e.facts);
        return false;
    }
    log::info!("expecting {uuid}");
    e.expect(uuid, Instant::now());
    drop(e);
    let _ = kick.try_send(());
    true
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

/// Where the compositor's view is read: the session bus, the session, and the compositor's pid,
/// None when it couldn't be told.
struct Shell<'a> {
    bus: &'a zbus::Connection,
    session: &'a str,
    pid: Option<u32>,
    /// A view was read since the agent started.
    published: Cell<bool>,
}

/// The state of session `session` at `path`: logind's, and the compositor's [`view`]. None when
/// either can't say.
async fn facts(
    conn: &zbus::Connection,
    session: &str,
    path: &str,
    shell: &Shell<'_>,
) -> Option<Facts> {
    let (locked, active, in_front) = logind_state(conn, session, path).await?;
    let view = view(shell).await?;
    Some(Facts {
        locked,
        active,
        in_front,
        view,
    })
}

/// logind's `(locked, active, in_front)` for session `session` at `path`. The session is read again
/// after its seat and kept once both reads agree, as a switch between the calls would pair the
/// session before it with the seat after it; None when they still differ after [`SETTLE_TRIES`].
async fn logind_state(
    conn: &zbus::Connection,
    session: &str,
    path: &str,
) -> Option<(bool, bool, bool)> {
    let mut first = session_props(conn, path).await?;
    for _ in 0..SETTLE_TRIES {
        let (locked, active, seat) = &first;
        let Some(seat) = seat else {
            return Some((*locked, *active, false));
        };
        let front: OwnedVariant = login(
            conn,
            seat.as_str(),
            PROPERTIES,
            "Get",
            &(SEAT_IFACE, "ActiveSession"),
        )
        .await?;
        let (front, _) = <(String, OwnedObjectPath)>::try_from(front).ok()?;
        let again = session_props(conn, path).await?;
        if again == first {
            return Some((*locked, *active, front == session));
        }
        first = again;
    }
    log::warn!("session {session} changed on each read of its seat");
    None
}

/// The `LockedHint`, `Active` and seat path (None for no seat) of the session at `path`.
async fn session_props(
    conn: &zbus::Connection,
    path: &str,
) -> Option<(bool, bool, Option<OwnedObjectPath>)> {
    let props: reprisebus::Props =
        login(conn, path, PROPERTIES, "GetAll", &(SESSION_IFACE,)).await?;
    let locked = reprisebus::prop::<bool>(&props, "LockedHint")?;
    let active = reprisebus::prop::<bool>(&props, "Active")?;
    let (seat, seat_path) = reprisebus::prop::<(String, OwnedObjectPath)>(&props, "Seat")?;
    Some((locked, active, (!seat.is_empty()).then_some(seat_path)))
}

/// The view the session's compositor publishes: Some(None) while nobody has published one since
/// the agent started, as with a compositor that publishes none, so logind decides; None when it
/// can't be read, its name is held by a process other than the compositor, or once its publisher
/// has left. Read from the name's owner, whom the bus routes the call to.
async fn view(shell: &Shell<'_>) -> Option<Option<View>> {
    let (bus, published) = (shell.bus, &shell.published);
    let name = reprisebus::view::name(shell.session)?;
    let owner = bus
        .call_method(Some(DBUS), DBUS_PATH, Some(DBUS), "GetNameOwner", &(&name,))
        .await
        .map_err(zbus::fdo::Error::from)
        .and_then(|m| m.body().deserialize::<String>().map_err(Into::into));
    let owner = match owner {
        Ok(owner) => owner,
        Err(zbus::fdo::Error::NameHasNoOwner(_)) if !published.get() => return Some(None),
        Err(e) => {
            log::warn!("cannot read {name}'s owner: {e}");
            return None;
        }
    };
    let Some(pid) = shell.pid else {
        log::warn!("no compositor to check {name}'s owner against");
        return None;
    };
    match reprisebus::peer::is_process(bus, &owner, pid).await {
        Ok(true) => {}
        Ok(false) => {
            log::warn!(
                "{name}'s owner {owner} is not the compositor, or the bus names no process for it"
            );
            return None;
        }
        Err(e) => {
            log::warn!("the process behind {owner}: {e}");
            return None;
        }
    }
    match reprisebus::view::read(bus, &owner).await {
        Ok(v) => {
            published.set(true);
            Some(Some(v))
        }
        Err(e) => {
            log::warn!("cannot read {name}'s view: {e}");
            None
        }
    }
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

/// The view's `PropertiesChanged` from `name`, and `name` changing hands.
fn view_rules(name: &str) -> zbus::Result<[zbus::MatchRule<'_>; 2]> {
    let changed = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(name)
        .path(reprisebus::view::PATH)
        .interface(PROPERTIES)
        .member("PropertiesChanged")
        .arg(0, reprisebus::view::INTERFACE)
        .build()?;
    let owner = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(DBUS)
        .path(DBUS_PATH)
        .interface(DBUS)
        .member("NameOwnerChanged")
        .arg(0, name)
        .build()?;
    Ok([changed, owner])
}

/// Every one of the view's signals on `bus`, or None: a change unheard would leave a box up.
async fn subscribe_view(bus: &zbus::Connection, session: &str) -> Option<Vec<zbus::MessageStream>> {
    let name = reprisebus::view::name(session)?;
    let rules = view_rules(&name)
        .inspect_err(|e| log::warn!("cannot follow {name}: {e}"))
        .ok()?;
    let mut streams = Vec::new();
    for rule in rules {
        let shown = rule.to_string();
        match zbus::MessageStream::for_match_rule(rule, bus, None).await {
            Ok(s) => streams.push(s),
            Err(e) => {
                log::warn!("cannot watch {shown}: {e}");
                return None;
            }
        }
    }
    Some(streams)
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

/// Sets the state of `session` in `expected` and posts it as [`Msg::Facts`] at the start and after
/// each change of the session's or a seat's properties on the system bus `conn`, or of the
/// compositor's view on the session bus `bus`, and None while it can't be read or followed, for
/// good once either connection ends. `known` is dropped once a state is known. A signal only
/// prompts a read, so a forged one changes nothing. Signals are drained while a read is out, and
/// those that come meanwhile make one read after it.
async fn follow_session(
    conn: &zbus::Connection,
    bus: &zbus::Connection,
    compositor: Option<u32>,
    session: &str,
    poster: &repriseapp::Poster<Msg>,
    expected: &Shared,
    known: async_channel::Sender<()>,
) {
    let (mut last, mut known) = (None, Some(known));
    let mut post = |f: Option<Facts>| {
        if last != Some(f) {
            // Set before `known` drops, so a request NetworkManager sends after it sees the state.
            lock(expected).facts = f;
            if f.is_some() {
                known.take();
            }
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
    let (logind, view) = retried(
        || async {
            let rules = session_rules(path.as_str())
                .inspect_err(|e| log::warn!("cannot follow session {session}: {e}"))
                .ok()?;
            let view = subscribe_view(bus, session).await?;
            Some((subscribe(conn, rules).await?, view))
        },
        &mut post,
    )
    .await;
    let (kick, kicked) = async_channel::bounded::<()>(1);
    let watch = |s: futures_util::stream::LocalBoxStream<'static, zbus::Result<zbus::Message>>| {
        s.for_each(|_| {
            let _ = kick.try_send(());
            std::future::ready(())
        })
    };
    // A view stream ends only with its connection; the follow ends with the first that does.
    let streams =
        std::iter::once(logind.boxed_local()).chain(view.into_iter().map(|s| s.boxed_local()));
    let drain = futures_util::future::select_all(streams.map(watch));
    let shell = Shell {
        bus,
        session,
        pid: compositor,
        published: Cell::new(false),
    };
    let read = async {
        loop {
            let now = retried(|| facts(conn, session, path.as_str(), &shell), &mut post).await;
            post(Some(now));
            if kicked.recv().await.is_err() {
                return;
            }
        }
    };
    futures_lite::future::or(
        async {
            let _ = drain.await;
        },
        read,
    )
    .await;
    log::warn!("a bus connection following session {session} ended; no box from now on");
    post(None);
}

/// The uuids of NetworkManager's active connections in a state `states` holds; None when they
/// can't all be read. An active connection gone before its read is in none.
pub(crate) async fn active_uuids(
    conn: &zbus::Connection,
    states: &[u32],
) -> Option<HashSet<String>> {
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
                let wanted = state.is_some_and(|s| states.contains(&s));
                Some(uuid.filter(|u| wanted && u.len() <= model::UUID_MAX))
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
                if let Some(now) =
                    futures_lite::future::or(active_uuids(conn, &[ACTIVATING]), late).await
                {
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

/// How long a reply, or the following of NetworkManager's profiles, waits for a write to the
/// state folder: a home that stopped answering (a hung NFS server) holds only the write's thread.
const HOME_WAIT: Duration = Duration::from_secs(5);

/// `work` on a thread of its own, or None once `limit` passes; the thread finishes on its own.
async fn off_thread<T: Send + 'static>(
    limit: Duration,
    work: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    let late = async {
        async_io::Timer::after(limit).await;
        None
    };
    futures_lite::future::or(async { Some(blocking::unblock(work).await) }, late).await
}

/// Waits up to [`HOME_WAIT`] for marks queued on a [`seen_shared::Writer`]; a write that takes
/// longer keeps them in memory, and the next look at their profiles queues them again.
async fn written(done: async_channel::Receiver<()>) {
    let late = async {
        async_io::Timer::after(HOME_WAIT).await;
        log::warn!("the shared-profile marks are not written yet; the reply goes on");
    };
    futures_lite::future::or(async { _ = done.recv().await }, late).await
}

/// Marks profile `uuid` when it is shared now (`shared_now`, [`Expected::shared`]); whether it
/// counts as shared ([`Expected::counts_shared`]). A mark is written to `marks` ([`seen_shared`])
/// before this returns, within [`HOME_WAIT`], at each call so a write that failed is made again.
async fn mark(
    expected: &Shared,
    marks: Option<&seen_shared::Writer>,
    uuid: &str,
    shared_now: bool,
) -> bool {
    let (marked, counts) = {
        let mut e = lock(expected);
        (e.shared(uuid, shared_now), e.counts_shared(uuid))
    };
    if let (true, Some(marks)) = (marked, marks) {
        let done = marks.queue([uuid.to_owned()]);
        // A writer with no file yet would hold every reply the whole wait.
        if marks.has_file() {
            written(done).await;
        }
    }
    counts
}

/// NetworkManager's answer to a read of a profile this user may not see.
const HIDDEN: &str = "org.freedesktop.NetworkManager.Settings.PermissionDenied";

/// Marks in memory the profile at `path` when NetworkManager shows it shared with someone other
/// than `me`, or hid it from this user before ([`Expected::was_hidden`]); its uuid when marked. A
/// profile NetworkManager hides now is noted as hidden.
async fn mark_shared(
    conn: &zbus::Connection,
    expected: &Shared,
    me: &str,
    path: &str,
) -> Option<String> {
    let get = conn.call_method(Some(NM), path, Some(SETTINGS_IFACE), "GetSettings", &());
    let reply = get.await;
    let from = match &reply {
        Ok(m) | Err(zbus::Error::MethodError(_, _, m)) => {
            m.header().sender().map(|n| n.to_string())
        }
        Err(_) => None,
    };
    let nm = from.unwrap_or_default();
    let s = match reply.and_then(|m| m.body().deserialize::<Decoded>()) {
        Ok(Decoded(Ok(s))) => s,
        Err(e) if reprisebus::error::name(&e).is_some_and(|n| n.as_str() == HIDDEN) => {
            lock(expected).hidden(&nm, path);
            return None;
        }
        _ => return None,
    };
    let uuid = s.text("connection", "uuid");
    if uuid.len() > model::UUID_MAX {
        return None;
    }
    let mut e = lock(expected);
    let owned = remember::owned_by(s.list("connection", "permissions"), me);
    let shared = !owned || e.was_hidden(&nm, path);
    e.shared(uuid, shared).then(|| uuid.to_owned())
}

/// Marks every profile NetworkManager lists now that is shared with someone other than `me`, and
/// queues the marks to be written in one go; a receiver that closes once they are.
async fn scan_shared(
    conn: &zbus::Connection,
    (expected, marks): Marks<'_>,
    me: &str,
) -> Option<async_channel::Receiver<()>> {
    let listed: Option<Vec<OwnedObjectPath>> = call(
        conn,
        NM,
        SETTINGS_PATH,
        SETTINGS_MANAGER,
        "ListConnections",
        &(),
    )
    .await;
    let mut marked = Vec::new();
    for path in listed.unwrap_or_default() {
        marked.extend(mark_shared(conn, expected, me, path.as_str()).await);
    }
    marks.map(|marks| marks.queue(marked))
}

/// The marks of the profiles seen shared: in memory, and where they are written, if anywhere.
type Marks<'a> = (&'a Shared, Option<&'a seen_shared::Writer>);

/// NetworkManager's answer when it has no profile of a uuid; a profile this user may not see
/// answers PermissionDenied instead.
const NO_PROFILE: &str = "org.freedesktop.NetworkManager.Settings.InvalidConnection";

/// Drops the marks of the profiles NetworkManager says it no longer has, in memory, and queues
/// their removal from the written ones; a receiver that closes once that is written.
async fn prune_shared(
    conn: &zbus::Connection,
    (expected, marks): Marks<'_>,
) -> Option<async_channel::Receiver<()>> {
    let marked = lock(expected).shared_marks();
    let mut gone = Vec::new();
    for uuid in marked {
        let args = (uuid.as_str(),);
        let find = conn.call_method(
            Some(NM),
            SETTINGS_PATH,
            Some(SETTINGS_MANAGER),
            "GetConnectionByUuid",
            &args,
        );
        if let Err(e) = find.await
            && reprisebus::error::name(&e).is_some_and(|n| n.as_str() == NO_PROFILE)
        {
            gone.push(uuid);
        }
    }
    if gone.is_empty() {
        return None;
    }
    lock(expected).unshare(&gone);
    marks.map(|marks| marks.remove(&gone))
}

/// Marks the profiles shared with someone other than `me` ([`mark_shared`]): those listed at the
/// start, and each one added or changed since, subscribed first so none is missed, and drops the
/// marks of profiles removed ([`prune_shared`]). Sends `scanned` once the first scan is done. A
/// signal only prompts a read, so a forged one changes nothing.
async fn follow_shared(
    conn: &zbus::Connection,
    marks: Marks<'_>,
    me: &str,
    scanned: async_channel::Sender<()>,
) {
    let from_nm = || {
        zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .sender(NM)
    };
    let rules = (|| {
        let manager = || from_nm().path(SETTINGS_PATH).interface(SETTINGS_MANAGER);
        let added = manager().member("NewConnection").build()?;
        let removed = manager().member("ConnectionRemoved").build()?;
        let updated = (from_nm()
            .path_namespace(SETTINGS_PATH)
            .interface(SETTINGS_IFACE))
        .member("Updated")
        .build()?;
        zbus::Result::Ok(vec![added, removed, updated])
    })();
    let changes = match rules {
        Ok(rules) => subscribe(conn, rules).await,
        Err(e) => {
            log::warn!("cannot follow NetworkManager's profiles: {e}");
            None
        }
    };
    scan_shared(conn, marks, me).await;
    prune_shared(conn, marks).await;
    drop(scanned);
    let Some(changes) = changes else {
        return;
    };
    changes
        .for_each(|m| async move {
            let Ok(m) = m else {
                return;
            };
            // Nothing here waits for a write: a stalled home would hold back the reads of later
            // profiles until after they changed again.
            let header = m.header();
            let path = match header.member().map(|n| n.as_str()) {
                Some("ConnectionRemoved") => {
                    if let (Some(nm), Ok(gone)) =
                        (header.sender(), m.body().deserialize::<OwnedObjectPath>())
                    {
                        lock(marks.0).removed(nm.as_str(), gone.as_str());
                    }
                    prune_shared(conn, marks).await;
                    return;
                }
                Some("NewConnection") => m.body().deserialize::<OwnedObjectPath>().ok(),
                _ => header.path().map(|p| p.to_owned().into()),
            };
            if let Some(path) = path
                && let Some(uuid) = mark_shared(conn, marks.0, me, path.as_str()).await
                && let Some(w) = marks.1
            {
                w.queue([uuid]);
            }
        })
        .await;
}

struct Agent {
    poster: repriseapp::Poster<Msg>,
    owner: Owner,
    next: AtomicU64,
    expected: Shared,
    /// The session bus, where the other sessions' agents are asked, and this agent's name on it.
    others: Option<(zbus::Connection, String)>,
    /// Judges the owners of the other sessions' agent names.
    host_only: HostOnly,
    /// The session bus, where the keyring is.
    session: zbus::Connection,
    /// The system bus, where NetworkManager is.
    system: zbus::Connection,
    turns: keyring::Turns,
    flips: Flips,
    /// This user's login name, as a profile's `user:` permission names it.
    user: Option<String>,
    answered: Answered,
    plugins: reprise_network::vpnplugin::Plugins,
    balloons: balloon::Offers,
    /// Where the PINs waiting to be made never saved are noted ([`unproven`]); unset for no notes.
    unproven: Arc<OnceLock<StateFile>>,
    /// Where the profiles seen shared are written ([`seen_shared`]); None to keep them in memory.
    seen_shared: Option<seen_shared::Writer>,
}

/// The reply for `setting`: each of its keys `names` with its value from the keyring (`found`,
/// in order) or the box (`typed`, by index), then the `carried` ones; a key with neither is left
/// out.
fn reply(
    setting: String,
    names: &[String],
    mut found: Vec<Option<Zeroizing<String>>>,
    typed: Vec<(usize, Zeroizing<String>)>,
    carried: Vec<(String, need::Carried)>,
) -> Secrets {
    for (i, value) in typed {
        found[i] = Some(value);
    }
    let values = (names.iter().zip(found))
        .filter_map(|(name, value)| Some((name.clone(), value?)))
        .collect();
    Secrets {
        setting,
        values,
        carried,
    }
}

/// The most characters of a profile's name or an account a box shows: a name may come from an
/// access point or a shared profile, and is never the box's text.
const NAME_MAX: usize = 64;
/// The most characters of an SSID a box shows, as one is at most 32 bytes.
const SSID_MAX: usize = 32;

/// `connection.id` of profile `s`, which labels its keyring items, else its uuid.
pub(crate) fn profile_id(s: &dict::Settings) -> &str {
    match s.text("connection", "id") {
        "" => s.text("connection", "uuid"),
        id => id,
    }
}

/// How a box or balloon names profile `s`: a Wi-Fi network as the network program does
/// ([`rules::network_name`]), else by [`profile_id`]; each name one line of plain text.
pub(crate) fn network_name(s: &dict::Settings) -> String {
    let id = crate::shown(profile_id(s), NAME_MAX, false);
    match s.bytes("802-11-wireless", "ssid") {
        [] => id,
        ssid => {
            let ssid = crate::shown(&String::from_utf8_lossy(ssid), SSID_MAX, false);
            rules::network_name(&ssid, &id)
        }
    }
}

/// The account `asked` logs on as in profile `s`: 802.1X's identity, LEAP's username; a MACsec
/// key's name; else empty.
fn identity(s: &dict::Settings, asked: &need::Asked) -> String {
    let name = match asked {
        need::Asked::One(need::Secret::Password) => s.text("802-1x", "identity"),
        need::Asked::One(need::Secret::Leap) => s.text(need::WIRELESS_SECURITY, "leap-username"),
        need::Asked::One(need::Secret::MacsecCak) => s.text(need::MACSEC, "mka-ckn"),
        _ => "",
    };
    crate::shown(name, NAME_MAX, false)
}

/// The reply at [`DEADLINE`], with the balloon saying the box for `network`'s `what` (as
/// [`crate::wifi::what`] words it) closed.
fn late(network: String, icon: &'static str, what: &'static str) -> Error {
    blocking::unblock(move || timed_out(&network, icon, what)).detach();
    Error::UserCanceled("nobody answered in time".into())
}

/// The longest a request's keyring lookup takes, its unlock prompt included, so a box after it
/// keeps most of [`DEADLINE`].
const LOOKUP_MAX: Duration = Duration::from_secs(60);

/// How often a keyring prompt's wait reads whether the session still may show it.
const PROMPT_CHECK: Duration = Duration::from_millis(250);

/// Ends once `may` no longer holds for the session.
async fn lost(expected: &Shared, may: impl Fn(&Expected, Instant) -> bool) {
    while may(&lock(expected), Instant::now()) {
        async_io::Timer::after(PROMPT_CHECK).await;
    }
}

impl Agent {
    /// The answer to a request NetworkManager sent and the dict passed. The keys the agent keeps
    /// are read from the keyring first; a box asks for the rest, and its reply carries both.
    async fn answer(
        &self,
        hdr: &Header<'_>,
        settings: dict::Settings,
        key: Key,
        flags: u32,
        hints: &[String],
    ) -> Result<Secrets, Error> {
        let asked =
            need::asked(&settings, &key.setting, flags, hints).ok_or(Refusal::NothingAsked)?;
        let uuid = settings.text("connection", "uuid").to_owned();
        let (profile, network) = (profile_id(&settings).to_owned(), network_name(&settings));
        let identity = identity(&settings, &asked);
        let names = asked.keys();
        let slots: Vec<Slot> = (names.iter())
            .map(|n| Slot::of(&settings, &key.setting, n))
            .collect();
        let pin = asked == need::Asked::One(need::Secret::SimPin);
        let tries = asked.spends_tries();
        let pins = asked.pins();
        let own_flags = asked.flags(&settings, &key.setting);
        let kept: Vec<bool> = (own_flags.iter().zip(&slots))
            .map(|(f, slot)| !uuid.is_empty() && *f == rules::AGENT_OWNED && slot.keepable())
            .collect();
        let owned = !uuid.is_empty() && self.owns(&settings);
        let bound = keyring::binding(&settings, owned);
        let wired = matches!(
            settings.text("connection", "type"),
            "802-3-ethernet" | "macsec" | "pppoe" | "adsl"
        );
        // The last name is one every theme has, as the balloon tries only one.
        let icon = match &asked {
            need::Asked::One(secret) => crate::wifi::icon_names(wired, *secret).last(),
            _ => None,
        }
        .copied()
        .unwrap_or_else(|| crate::wifi::icon_name(wired));
        let what = match &asked {
            need::Asked::One(secret) => crate::wifi::what(*secret),
            _ if tries => "pin",
            _ => remember::PASSWORD,
        };
        let window = answered::window_for(&settings, &asked);
        let carried = need::carried(&settings, &key.setting, &names, flags);
        drop(settings);
        let start = Instant::now();
        let end = start + DEADLINE;
        let watch = self
            .owner
            .watch(hdr, Some(key.clone()))
            .ok_or_else(withdrawn)?;
        // REQUEST_NEW refuses a key password too: one NetworkManager doesn't check on the key
        // reaches the supplicant, and its failure comes back as REQUEST_NEW.
        let refused = flags & rules::REQUEST_NEW != 0;
        // Only a kept secret a box may ask for again counts its repeats: an autoconnect or a
        // flags-0 read still gets the keyring's answer, and a never-saved one no "not accepted".
        // A kept PIN counts every answer, as each wrong one spends one of the card's tries.
        let interactive = model::interactive(flags).is_ok();
        let counts: Vec<bool> = kept.iter().map(|k| *k && (interactive || tries)).collect();
        // An activation that took the answer ends its repeat window, but a WireGuard, MACsec or
        // open-system WEP connection activates whatever the key, and a PIN follows its own
        // activation (`follow_pins`).
        let any_key = matches!(
            asked,
            need::Asked::WireGuard(_)
                | need::Asked::One(need::Secret::Wep { .. } | need::Secret::MacsecCak)
        );
        let clears = !tries && !any_key && counts.contains(&true);
        let repeated = (slots.iter().zip(&counts))
            .any(|(slot, c)| *c && self.answered.repeated(&uuid, slot, start));
        if repeated {
            log::info!("{uuid} {}: asked again, so refused", key.setting);
            // With no activation to end it, the repeat boxes once: cancelled, the next connect
            // reads the keyring, and an answer marks the slots again.
            if any_key {
                for (slot, _) in slots.iter().zip(&counts).filter(|(_, c)| **c) {
                    self.answered.clear(&uuid, slot);
                }
            }
        }
        let kept_slots: Vec<Slot> = (slots.iter().zip(&kept))
            .filter(|(_, k)| **k)
            .map(|(s, _)| s.clone())
            .collect();
        let kept_pins: Vec<Slot> = (slots.iter().zip(kept.iter().zip(&pins)))
            .filter(|(_, (k, p))| **k && **p)
            .map(|(s, _)| s.clone())
            .collect();
        if !kept_pins.is_empty() && (refused || repeated) {
            self.forget_pins(uuid.clone(), kept_pins.clone(), "refused");
        }
        let note = |i: usize| {
            if counts[i] {
                self.answered.note(&uuid, &slots[i], Instant::now(), window);
            }
        };
        let mut found: Vec<Option<Zeroizing<String>>> = slots.iter().map(|_| None).collect();
        // Whether a Secret Service answered the lookup, when one ran.
        let mut service = None;
        if kept.contains(&true) && !refused && !repeated {
            let (may, expects) = {
                let e = lock(&self.expected);
                (e.may_prompt(&uuid, start), e.expects(&uuid, start))
            };
            let unlock = interactive && may && (expects || !self.expected_elsewhere(&uuid).await);
            if !self.after_writes(&uuid, &watch, end).await {
                return Err(withdrawn());
            }
            let due = (Instant::now() + LOOKUP_MAX).min(end);
            // The prompt ends one call before the lookup is due, so its Dismiss, the close of its
            // window and the disarm fit; an arm still held then is given up and nothing shows.
            let prompt_end = due - secrets::CALL;
            let stop: Until<'_> = pin!(async {
                let deadline = async {
                    async_io::Timer::at(prompt_end).await;
                };
                let lost = lost(&self.expected, |e, now| e.may_prompt(&uuid, now));
                futures_lite::future::or(watch.ended(), futures_lite::future::or(deadline, lost))
                    .await;
            });
            let prompt = unlock.then_some(stop);
            let ids = (uuid.as_str(), bound.as_slice());
            let lookup = keyring::lookup(&self.session, ids, &kept_slots, prompt, due).await;
            service = Some(lookup.service);
            if !watch.live() {
                return Err(withdrawn());
            }
            let mut read = lookup.values.into_iter();
            for (value, k) in found.iter_mut().zip(&kept) {
                if *k {
                    *value = read.next().flatten().filter(|v| asked.valid(v));
                }
            }
            let all = found.iter().all(Option::is_some);
            // A read that may ask nobody gets what the keyring holds. A request that may ask the
            // user gets all or none, as a partial reply ends NetworkManager's search for an agent
            // that asks the rest.
            let nobody = flags & rules::ALLOW_INTERACTION == 0;
            if all || (nobody && found.iter().any(Option::is_some)) {
                log::info!("{uuid} {}: from the keyring", key.setting);
                (0..slots.len()).for_each(note);
                if tries {
                    self.follow_pins(uuid.clone(), key.path.clone(), kept_slots, kept_pins);
                } else if clears {
                    self.clear_on_activated(&uuid, &key.path, slots.clone());
                }
                return Ok(reply(key.setting, &names, found, Vec::new(), carried));
            }
            if unlock
                && (lock(&self.expected).facts)
                    .is_some_and(|f| f.allow(true) == Err(Refusal::Locked))
            {
                return Err(Error::UserCanceled(
                    "the screen locked during the keyring's prompt".into(),
                ));
            }
        }
        let profile_path = key.path.clone();
        let expected = !uuid.is_empty() && lock(&self.expected).request(&uuid, Instant::now());
        if let Err(r) = model::interactive(flags) {
            let icon = match asked {
                need::Asked::WireGuard(_) => crate::wgbox::ICON_NAME,
                _ => icon,
            };
            self.offer_balloon(r, flags, &key, &uuid, &network, (icon, what));
            return Err(r.into());
        }
        let missing: Vec<usize> = (0..names.len()).filter(|i| found[*i].is_none()).collect();
        if missing.len() > wireguard::FIELDS_MAX {
            return Err(Refusal::TooManyKeys.into());
        }
        let boxed = asked.only(&missing);
        // A box asked again within an activation starts from a flip still waiting on it.
        let pending: Vec<Option<u32>> = (missing.iter())
            .map(|&i| {
                (!uuid.is_empty())
                    .then(|| self.flips.pending(&uuid, &slots[i]))
                    .flatten()
            })
            .collect();
        let shown_flags: Vec<u32> = (missing.iter().zip(&pending))
            .map(|(&i, p)| p.unwrap_or(own_flags[i]))
            // NetworkManager saves no PIN typed for a profile that keeps it (flags 0), so its
            // row starts as never saved.
            .map(|f| if pin && f == 0 { rules::NOT_SAVED } else { f })
            .collect();
        // NetworkManager saves a smart card PIN the profile keeps (flags 0) as it gets it, before
        // the card took it. On a profile this user owns the row moves it to the keyring or to
        // never saved whatever Remember says, and a failed activation leaves it never saved. The
        // profile's flags stay 0 while an earlier box's flip waits, so a box asked again is too.
        let unproven = owned && !pin && missing.iter().any(|&i| pins[i] && own_flags[i] == 0);
        let row_flags = match unproven {
            true if pending.contains(&Some(rules::NOT_SAVED)) => rules::NOT_SAVED,
            true => rules::AGENT_OWNED,
            false => remember::shown(&shown_flags),
        };
        let no_sim = pin && !slots[0].keepable();
        let probe = async || {
            if no_sim {
                return remember::Row {
                    checked: false,
                    greyed: Some(remember::Greyed::NoSim),
                };
            }
            let keyring = remember::in_keyring(row_flags)
                && !uuid.is_empty()
                && match service {
                    Some(up) => up,
                    None => keyring::available(&self.session).await,
                };
            remember::row(row_flags, owned, keyring)
        };
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let setting = key.setting.clone();
        let (done, wait) = async_channel::bounded(1);
        let mut ask = Ask {
            id,
            key,
            expected,
            uuid: uuid.clone(),
            network: network.clone(),
            identity,
            asked: boxed.clone(),
            again: refused || repeated,
            wps: flags & rules::WPS_PBC_ACTIVE != 0,
            wired,
            at: Instant::now(),
            remember: remember::Row::default(),
        };
        let path = ask.key.path.clone();
        let row = if ask.expected {
            ask.remember = probe().await;
            let row = ask.remember;
            let msg = Msg::Get { ask, done };
            self.owner.post(hdr, &self.poster, Some(&watch), msg)?;
            row
        } else {
            self.owner.route(hdr, &ask.key, id, &watch)?;
            let elsewhere = self.expected_elsewhere(&ask.uuid).await;
            if !elsewhere {
                ask.remember = probe().await;
            }
            let row = ask.remember;
            let Some(_held) = self.owner.routed(&ask.key, id) else {
                return Err(withdrawn());
            };
            if elsewhere {
                // NetworkManager replaced any older request for the key with this one.
                self.poster.post(Msg::Cancel(ask.key));
                return Err(Refusal::ExpectedElsewhere.into());
            }
            self.poster.post(Msg::Get { ask, done });
            row
        };
        let (typed, remember) = self.typed(id, wait, end, (&network, icon, what)).await?;
        if typed.len() != missing.len() {
            return Err(Error::Failed("the box answered another set of keys".into()));
        }
        (0..slots.len()).for_each(note);
        if clears {
            self.clear_on_activated(&uuid, &profile_path, slots.clone());
        }
        let plans: Vec<remember::Plan> = (shown_flags.iter())
            .map(|f| match unproven {
                true => remember::unproven(row, remember),
                false => remember::plan(*f, row, remember),
            })
            .collect();
        // One row flips every key of the box alike. A row left as a waiting flip seeded it
        // carries that flip on, since this answer supersedes the earlier box's.
        let carried_on = pending.iter().any(Option::is_some) && row.greyed.is_none();
        let flip = (plans.first().and_then(|p| p.flags)).or_else(|| {
            carried_on.then_some(match remember {
                true => rules::AGENT_OWNED,
                false => rules::NOT_SAVED,
            })
        });
        let stores: Vec<(usize, Zeroizing<String>)> = (plans.iter().zip(&typed).enumerate())
            .filter(|(_, (p, _))| p.store)
            .map(|(j, (_, v))| (j, v.clone()))
            .collect();
        let keys = Typed {
            uuid: &uuid,
            id: &profile,
            bound: &bound,
            service: "",
            path: &path,
            asked: boxed,
            slots: missing.iter().map(|&i| slots[i].clone()).collect(),
            flags: missing.iter().map(|&i| own_flags[i]).collect(),
            unproven,
        };
        self.remember_later(hdr, &watch, keys, stores, flip).await;
        Ok(reply(
            setting,
            &names,
            found,
            missing.into_iter().zip(typed).collect(),
            carried,
        ))
    }

    /// The values typed in box `id` and its Remember row, from `wait` until `end`. At `end` the
    /// box closes and the balloon names `network`.
    async fn typed(
        &self,
        id: Id,
        wait: async_channel::Receiver<Answer>,
        end: Instant,
        (network, icon, what): (&str, &'static str, &'static str),
    ) -> Result<(Vec<Zeroizing<String>>, bool), Error> {
        let left = end.saturating_duration_since(Instant::now());
        let answer = reprisebus::within(left, async { Ok(wait.recv().await) }).await;
        match answer {
            Ok(Ok(Answer::Secrets { values, remember })) => Ok((values, remember)),
            Ok(Ok(Answer::UserCanceled)) => Err(Error::UserCanceled("cancelled in the box".into())),
            Ok(Ok(Answer::Locked)) => Err(Error::UserCanceled(Refusal::Locked.to_string())),
            Ok(Ok(Answer::NoSecrets(r))) => Err(r.into()),
            Ok(Ok(Answer::AgentCanceled) | Err(_)) => Err(withdrawn()),
            Err(_) => {
                self.poster.post(Msg::Expired(id));
                Err(late(network.to_owned(), icon, what))
            }
        }
    }

    /// Carries out the Remember row for the keys `typed` once the activation they answered has
    /// left activating ([`settled_from`]), unless a later box for one of them superseded this answer
    /// ([`Flips`]). On ACTIVATED it stores the values `stores` (by index into `typed.slots`) in
    /// the uuid's turn; otherwise the kept items stay as they were. Then it writes the flags
    /// `flip` the row chose ([`reflag`]): a flip to kept only after ACTIVATED with every key
    /// stored, deleting the keys it stored when the update fails, a flip to never saved on either
    /// outcome. The keyring's prompt shows only if the session may show it as the box is answered
    /// ([`Expected::may_prompt`]), and ends once nobody sees the session unlocked
    /// ([`Expected::may_box`]), at [`DEADLINE`], or when NetworkManager's name changes owner.
    /// A key is stored only while the profile still keeps it, or while this answer flips it to
    /// kept and its flags are still those the request carried. Does nothing when `request`, the
    /// box's request, has already ended.
    async fn remember_later(
        &self,
        hdr: &Header<'_>,
        request: &Watch,
        typed: Typed<'_>,
        stores: Vec<(usize, Zeroizing<String>)>,
        flip: Option<u32>,
    ) {
        let uuid = typed.uuid;
        // Taken whatever this answer does, so an earlier box's store or flip never runs after it.
        let generations: Vec<u64> = (typed.slots.iter())
            .map(|slot| self.flips.start(uuid, slot, flip))
            .collect();
        // A cancel that comes after this can't be told from one after the reply.
        let busy = (!stores.is_empty() || flip.is_some()) && request.live();
        let Some(watch) = busy.then(|| self.owner.watch(hdr, None)).flatten() else {
            for (slot, g) in typed.slots.iter().zip(&generations) {
                self.flips.end(uuid, slot, *g);
            }
            return;
        };
        let pin_setting = typed
            .slots
            .first()
            .map_or(String::new(), |s| s.setting.clone());
        // NetworkManager saves only the card PINs the profile keeps itself.
        let pin_keys: Vec<String> = (typed.asked.pins().into_iter())
            .zip(typed.slots.iter().zip(&typed.flags))
            .filter(|(pin, (_, flags))| *pin && **flags == 0)
            .map(|(_, (slot, _))| slot.key.clone())
            .collect();
        // Read before the reply goes back, so the answered activation is still activating.
        let pinned = pinned(&self.system, typed.path).await;
        // A PIN is proven only by the one activation it answered, in a run a proof can name:
        // unread, with several pending, or without /proc's view of NetworkManager, none is.
        let proving = (pinned.clone())
            .filter(|p| typed.unproven && p.actives.len() == 1 && matches!(p.run, Run::Proc(_)));
        if typed.unproven
            && pinned
                .as_ref()
                .is_some_and(|p| matches!(p.run, Run::Bus(_)))
        {
            log::info!(
                "{uuid} {pin_setting}: NetworkManager's process can't be read; the PIN is never saved"
            );
        }
        let mut note = unproven::Pending::new(uuid, &pin_setting, pin_keys.clone());
        if let Some(Pinned {
            actives,
            run: Run::Proc(run),
        }) = &proving
        {
            let active = actives[0].to_string();
            let run = run.clone();
            note = note.proven_by(unproven::Proof { run, active });
        }
        // Noted before the reply goes back, as NetworkManager saves the PIN when it gets it; off
        // the bus's thread, as the write syncs and waits for the notes' lock. A note still being
        // written after HOME_WAIT counts as not noted; if it lands, the next start tries it.
        let noted = match (typed.unproven)
            .then(|| self.unproven.get().cloned())
            .flatten()
        {
            Some(at) => {
                let (to, p) = (at.clone(), note.clone());
                let done = off_thread(HOME_WAIT, move || unproven::note(&to, &p)).await;
                if done.is_none() {
                    log::warn!("{at}: the PIN note is not written yet; the reply goes on");
                }
                done.unwrap_or(false).then_some(at)
            }
            None => None,
        };
        let prompts = lock(&self.expected).may_prompt(uuid, Instant::now());
        let tries = typed.asked.spends_tries();
        let (conn, system) = (self.session.clone(), self.system.clone());
        let (expected, turns) = (self.expected.clone(), self.turns.clone());
        let (flips, answered) = (self.flips.clone(), self.answered.clone());
        let (uuid, id, bound) = (uuid.to_owned(), typed.id.to_owned(), typed.bound.to_vec());
        let service = typed.service.to_owned();
        let (path, asked, slots) = (typed.path.to_owned(), typed.asked, typed.slots);
        let (seen, unproven) = (typed.flags, typed.unproven);
        let keeps = flip == Some(rules::AGENT_OWNED);
        let task = async move {
            // True once a noted PIN is never saved, or the card took it.
            let work = async {
                let ended = async {
                    watch.ended().await;
                    Settled::Unknown
                };
                let settled = async {
                    // Unread activations leave the answer unknown: the profile's others,
                    // another device's up among them, would decide for it.
                    match (unproven, proving.clone(), pinned) {
                        (true, Some(p), _) | (false, _, Some(p)) => {
                            settled_from(&system, &path, p).await
                        }
                        _ => Settled::Unknown,
                    }
                };
                let settled = futures_lite::future::or(ended, settled).await;
                let current = (slots.iter().zip(&generations))
                    .all(|(slot, g)| flips.current(&uuid, slot, *g));
                let setting = slots.first().map_or("", |s| s.setting.as_str());
                if !current {
                    log::info!("{uuid} {setting}: superseded by a later box");
                    return false;
                }
                if tries && settled == Settled::Activated {
                    (slots.iter()).for_each(|slot| answered.clear(&uuid, slot));
                }
                let mut stored = Vec::new();
                if settled == Settled::Activated && !stores.is_empty() {
                    // Ends before the update, whose SaveSecrets takes the uuid's turn.
                    let mut turn = turns.take(&uuid);
                    turn.wait().await;
                    // A profile edit during the activation decides over the box.
                    let now = flags_of(&system, &path, setting, &asked, &slots).await;
                    for (i, value) in stores {
                        let slot = &slots[i];
                        let flags = now.as_ref().map(|n| n[i]);
                        if flags != Some(rules::AGENT_OWNED) && !(keeps && flags == Some(seen[i])) {
                            log::info!(
                                "{uuid} {}: not stored, the profile no longer keeps it",
                                slot.setting
                            );
                            continue;
                        }
                        let stop: Until<'_> = pin!(async {
                            let deadline = async {
                                async_io::Timer::after(DEADLINE).await;
                            };
                            let lost = lost(&expected, |e, _| e.may_box());
                            let end = futures_lite::future::or(deadline, lost);
                            futures_lite::future::or(watch.ended(), end).await;
                        });
                        let ids = (uuid.as_str(), id.as_str(), service.as_str());
                        let stop = prompts.then_some(stop);
                        match keyring::store(&conn, ids, (slot, &bound), &value, stop).await {
                            Ok(()) => {
                                stored.push(i);
                                log::info!("{uuid} {}: stored in the keyring", slot.setting)
                            }
                            Err(e) => {
                                log::warn!(
                                    "{uuid} {}: not stored in the keyring ({e})",
                                    slot.setting
                                )
                            }
                        }
                    }
                } else if !stores.is_empty() {
                    log::info!(
                        "{uuid} {setting}: the typed key isn't stored, the activation {settled:?}"
                    );
                }
                let Some(flags) = flip else {
                    return false;
                };
                // A PIN NetworkManager saved before the card took it leaves the profile, unless
                // the card took it: then a failed store leaves the proven PIN where it is.
                let flags = match unproven && settled != Settled::Activated {
                    true => rules::NOT_SAVED,
                    false => flags,
                };
                let keeps = flags == rules::AGENT_OWNED;
                let ready = match settled {
                    Settled::Activated => !keeps || stored.len() == slots.len(),
                    Settled::Failed => !keeps,
                    Settled::Unknown => unproven,
                };
                if !ready {
                    log::info!("{uuid} {setting}: flags kept, the activation {settled:?}");
                    return settled == Settled::Activated;
                }
                let edit = |p| remember::updated(p, setting, &asked, flags);
                let out = reflag(&system, &path, &edit, true).await;
                match &out {
                    Ok(()) => log::info!("{uuid} {setting}: flags {flags} written"),
                    Err(e) => log::warn!("{uuid} {setting}: flags kept ({e})"),
                }
                let mut done = out.is_ok() || settled == Settled::Activated;
                if out.is_err() && unproven && flags == rules::NOT_SAVED {
                    for (slot, g) in slots.iter().zip(&generations) {
                        flips.quiet(&uuid, slot, *g);
                    }
                    // A later answer, in this session or another, supersedes the retries.
                    let hold = || {
                        let current = (slots.iter().zip(&generations))
                            .all(|(slot, g)| flips.current(&uuid, slot, *g));
                        match &noted {
                            _ if !current => Err(unproven::Unheld::Superseded),
                            Some(at) => unproven::hold(at, &note).map(Some),
                            None => Ok(None),
                        }
                    };
                    let keys = &pin_keys;
                    let at = (path.as_str(), proving.as_ref());
                    done |= never_save(&system, at, setting, keys, NEVER_SAVE_RETRY, hold).await;
                }
                if out.is_ok() || stored.is_empty() {
                    return done;
                }
                let mut turn = turns.take(&uuid);
                turn.wait().await;
                // Another flow may have made the profile keep a key meanwhile.
                let now = flags_of(&system, &path, setting, &asked, &slots).await;
                for i in stored {
                    let slot = &slots[i];
                    if now.as_ref().is_some_and(|n| n[i] == rules::AGENT_OWNED) {
                        log::info!("{uuid} {setting}: the stored key stays, the profile keeps it");
                        continue;
                    }
                    match keyring::delete(&conn, &uuid, slot).await {
                        Ok(()) => log::info!("{uuid} {setting}: the stored key deleted"),
                        Err(e) => log::warn!("{uuid} {setting}: the stored key stays ({e})"),
                    }
                }
                done
            };
            let done = work.await;
            if done && let Some(at) = &noted {
                unproven::clear(at, &note);
            }
            for (slot, g) in slots.iter().zip(&generations) {
                flips.end(&uuid, slot, *g);
            }
        };
        blocking::unblock(move || zbus::block_on(task)).detach();
    }

    /// Deletes the kept PINs at `slots` of `uuid`, which `why` says were refused, in the uuid's
    /// turn: the next connect boxes instead of spending another of the card's tries on them.
    fn forget_pins(&self, uuid: String, slots: Vec<Slot>, why: &'static str) {
        let turn = self.turns.take(&uuid);
        let task = drop_pins(self.session.clone(), turn, uuid, slots, why);
        blocking::unblock(move || zbus::block_on(task)).detach();
    }

    /// Drops the repeat marks of `slots` of `uuid` once the activation of profile `path` they
    /// answered activates, so a reconnect soon after isn't taken for a refusal.
    fn clear_on_activated(&self, uuid: &str, path: &str, slots: Vec<Slot>) {
        let (system, answered) = (self.system.clone(), self.answered.clone());
        let (uuid, path) = (uuid.to_owned(), path.to_owned());
        let task = async move {
            if settled(&system, &path).await == Settled::Activated {
                (slots.iter()).for_each(|slot| answered.clear(&uuid, slot));
            }
        };
        blocking::unblock(move || zbus::block_on(task)).detach();
    }

    /// Follows the activation of profile `path` that the kept keys at `slots` answered: one that
    /// activates drops their repeat marks; a failed one, whatever failed, deletes the PINs among
    /// them (`pins`).
    fn follow_pins(&self, uuid: String, path: String, slots: Vec<Slot>, pins: Vec<Slot>) {
        let system = self.system.clone();
        let (conn, turns, answered) = (
            self.session.clone(),
            self.turns.clone(),
            self.answered.clone(),
        );
        let task = async move {
            match settled(&system, &path).await {
                Settled::Activated => (slots.iter()).for_each(|slot| answered.clear(&uuid, slot)),
                Settled::Failed => {
                    let turn = turns.take(&uuid);
                    drop_pins(conn, turn, uuid, pins, "its activation failed").await;
                }
                Settled::Unknown => {}
            }
        };
        blocking::unblock(move || zbus::block_on(task)).detach();
    }
}

/// Deletes the kept PINs at `slots` of `uuid` once `turn` comes.
async fn drop_pins(
    conn: zbus::Connection,
    mut turn: keyring::Turn,
    uuid: String,
    slots: Vec<Slot>,
    why: &str,
) {
    turn.wait().await;
    for slot in slots {
        let (setting, key) = (&slot.setting, &slot.key);
        match keyring::delete(&conn, &uuid, &slot).await {
            Ok(()) => log::info!("{uuid} {setting} {key}: the kept PIN deleted, {why}"),
            Err(e) => log::warn!("{uuid} {setting} {key}: the kept PIN stays ({e})"),
        }
    }
}

/// The keys a box asked for: the profile's uuid, [`profile_id`], VPN plugin (empty for other
/// settings) and settings path, what was asked, and each key's slot in its order.
struct Typed<'a> {
    uuid: &'a str,
    id: &'a str,
    /// What the profile's items are bound to ([`keyring::binding`]).
    bound: &'a [keyring::Attribute],
    service: &'a str,
    path: &'a str,
    asked: need::Asked,
    slots: Vec<Slot>,
    /// Each slot's flags in the request.
    flags: Vec<u32>,
    /// NetworkManager saved the typed PIN in the profile ([`remember::unproven`]): any outcome
    /// but ACTIVATED writes NOT_SAVED, so it doesn't stay there.
    unproven: bool,
}

/// The box answers waiting on their activation, per profile uuid and slot: the flags the latest
/// one's flip will write, if it flips, and its generation. A later box for the slot starts from
/// those flags, and its answer supersedes the older one's store and flip.
#[derive(Clone, Default)]
struct Flips(Arc<Mutex<Pending>>);

#[derive(Default)]
struct Pending {
    last: u64,
    /// Per uuid and slot, the flip and generation of its latest answer.
    flips: HashMap<(String, Slot), (Option<u32>, u64)>,
}

impl Flips {
    fn lock(&self) -> MutexGuard<'_, Pending> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The flags the latest answer for `slot` of `uuid` will write.
    fn pending(&self, uuid: &str, slot: &Slot) -> Option<u32> {
        let at = (uuid.to_owned(), slot.clone());
        self.lock().flips.get(&at).and_then(|&(flags, _)| flags)
    }

    /// Notes an answer for `slot` of `uuid` flipping to `flags`, if any; its generation.
    fn start(&self, uuid: &str, slot: &Slot, flags: Option<u32>) -> u64 {
        let mut f = self.lock();
        f.last += 1;
        let generation = f.last;
        f.flips
            .insert((uuid.to_owned(), slot.clone()), (flags, generation));
        generation
    }

    /// The answer of `generation` for `slot` of `uuid` no longer says what a box asked meanwhile
    /// starts from; it stays the latest.
    fn quiet(&self, uuid: &str, slot: &Slot, generation: u64) {
        let at = (uuid.to_owned(), slot.clone());
        if let Some((flags, g)) = self.lock().flips.get_mut(&at)
            && *g == generation
        {
            *flags = None;
        }
    }

    /// Whether the answer of `generation` is still the latest for `slot` of `uuid`.
    fn current(&self, uuid: &str, slot: &Slot, generation: u64) -> bool {
        let at = (uuid.to_owned(), slot.clone());
        (self.lock().flips.get(&at)).is_some_and(|&(_, g)| g == generation)
    }

    fn end(&self, uuid: &str, slot: &Slot, generation: u64) {
        let at = (uuid.to_owned(), slot.clone());
        let mut f = self.lock();
        if f.flips.get(&at).is_some_and(|&(_, g)| g == generation) {
            f.flips.remove(&at);
        }
    }
}

/// How an activation left activating.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Settled {
    Activated,
    /// It deactivated, no active connection is the profile's, or more than [`ACTIVES_MAX`] are
    /// active, so the profile's can't be told.
    Failed,
    /// Still activating at [`SETTLE_MAX`], never read, NetworkManager left or restarted, or the
    /// activation a box answered unread or not told from the profile's others.
    Unknown,
}

/// How long a box answer's store and flip wait for its activation: a box asked again within the
/// activation has [`DEADLINE`], and the address comes after it.
const SETTLE_MAX: Duration = Duration::from_secs(240);
/// How often that wait reads the activation's state.
const SETTLE_CHECK: Duration = Duration::from_millis(250);

/// How the activation of the profile at `path` leaves activating. The first read pins the active
/// connections of the profile then, so a later activation of it isn't taken for this one; the
/// wait lasts while any of them activates, and one gone counts as deactivated. A list too long to
/// read counts as failed, so nothing is kept on it.
async fn settled(system: &zbus::Connection, path: &str) -> Settled {
    let read = async {
        let mut pinned: Option<Vec<OwnedObjectPath>> = None;
        loop {
            let states = match &pinned {
                None => match activations(system, path).await {
                    Ok(found) => {
                        let (paths, states) = found.into_iter().unzip();
                        pinned = Some(paths);
                        Some(states)
                    }
                    Err(Unread::Crowded) => return Settled::Failed,
                    Err(Unread::Failed) => None,
                },
                Some(paths) => active_states(system, path, paths).await,
            };
            if let Some(states) = states {
                let activating = states.iter().any(|s| matches!(s, Some(0 | ACTIVATING)));
                if !activating {
                    return match states.contains(&Some(ACTIVATED)) {
                        true => Settled::Activated,
                        false => Settled::Failed,
                    };
                }
            }
            async_io::Timer::after(SETTLE_CHECK).await;
        }
    };
    let late = async {
        async_io::Timer::after(SETTLE_MAX).await;
        Settled::Unknown
    };
    futures_lite::future::or(read, late).await
}

/// The active connections of the profile at `path` that aren't ACTIVATED yet; None when they
/// can't be read. Read as a box is answered, they are the activation it answers.
async fn activating(system: &zbus::Connection, path: &str) -> Option<Vec<OwnedObjectPath>> {
    let found = activations(system, path).await.ok()?;
    let pending = found.into_iter().filter(|(_, s)| *s != Some(ACTIVATED));
    Some(pending.map(|(p, _)| p).collect())
}

/// Activations of one profile, as paths of NetworkManager's run `run`: its paths repeat after a
/// restart, so they name an activation only in the run that gave them.
#[derive(Clone, Debug)]
struct Pinned {
    actives: Vec<OwnedObjectPath>,
    run: Run,
}

/// A run of NetworkManager, which tells its restarts apart.
#[derive(Clone, Debug, PartialEq)]
enum Run {
    /// [`nm_run`], the only run a PIN's proof names.
    Proc(String),
    /// NetworkManager's unique bus name, when /proc hides its process (`hidepid`). The name
    /// changes when it restarts, but may repeat once the bus restarts, which ends this agent's
    /// connection: it holds for a wait in this agent alone.
    Bus(String),
}

impl Run {
    /// NetworkManager's run, through /proc when it can be read.
    async fn read(system: &zbus::Connection) -> Option<Run> {
        match nm_run(system).await {
            Some(run) => Some(Run::Proc(run)),
            None => reprisebus::name_owner(system, NM).await.map(Run::Bus),
        }
    }

    /// NetworkManager's run now, read the way `self` was.
    async fn now(&self, system: &zbus::Connection) -> Option<Run> {
        match self {
            Run::Proc(_) => nm_run(system).await.map(Run::Proc),
            Run::Bus(_) => reprisebus::name_owner(system, NM).await.map(Run::Bus),
        }
    }
}

/// The activations of the profile at `path` that aren't ACTIVATED yet, read between two reads of
/// NetworkManager's run that agree; None when they can't be read.
async fn pinned(system: &zbus::Connection, path: &str) -> Option<Pinned> {
    let run = Run::read(system).await?;
    let actives = activating(system, path).await?;
    (run.now(system).await? == run).then_some(Pinned { actives, run })
}

/// A read of [`Pinned`] activations ([`pinned_states`]).
enum PinnedStates {
    /// The `State` of each, None for one gone or now another profile's.
    Read(Vec<Option<u32>>),
    Unread,
    /// NetworkManager runs another process than the one that gave the paths.
    OtherRun,
}

/// The states of `pinned`, activations of the profile at `path`, read between two reads of
/// NetworkManager's run that both give theirs.
async fn pinned_states(system: &zbus::Connection, path: &str, pinned: &Pinned) -> PinnedStates {
    let same = |run: Option<Run>| run.as_ref() == Some(&pinned.run);
    if !same(pinned.run.now(system).await) {
        return PinnedStates::OtherRun;
    }
    let Some(states) = active_states(system, path, &pinned.actives).await else {
        return PinnedStates::Unread;
    };
    match same(pinned.run.now(system).await) {
        true => PinnedStates::Read(states),
        false => PinnedStates::OtherRun,
    }
}

/// How the activations `pinned` of the profile at `path` leave activating. None of them counts
/// as failed, and a restart of NetworkManager leaves them unknown.
async fn settled_from(system: &zbus::Connection, path: &str, pinned: Pinned) -> Settled {
    if pinned.actives.is_empty() {
        return Settled::Failed;
    }
    let read = async {
        loop {
            match pinned_states(system, path, &pinned).await {
                PinnedStates::Read(states)
                    if !states.iter().any(|s| matches!(s, Some(0 | ACTIVATING))) =>
                {
                    return match states.contains(&Some(ACTIVATED)) {
                        true => Settled::Activated,
                        false => Settled::Failed,
                    };
                }
                PinnedStates::OtherRun => return Settled::Unknown,
                _ => {}
            }
            async_io::Timer::after(SETTLE_CHECK).await;
        }
    };
    let late = async {
        async_io::Timer::after(SETTLE_MAX).await;
        Settled::Unknown
    };
    futures_lite::future::or(read, late).await
}

/// The properties of active connection `active`; Ok(None) once it is gone.
async fn active_props(
    system: &zbus::Connection,
    active: &str,
) -> Result<Option<reprisebus::Props>, ()> {
    let reply = system
        .call_method(
            Some(NM),
            active,
            Some(PROPERTIES),
            "GetAll",
            &(ACTIVE_IFACE,),
        )
        .await;
    match reply.and_then(|m| m.body().deserialize::<reprisebus::Props>()) {
        Ok(props) => Ok(Some(props)),
        Err(e) if gone(&e) => Ok(None),
        Err(e) => {
            log::warn!("{NM} GetAll on {active}: {e}");
            Err(())
        }
    }
}

/// Why [`activations`] read nothing.
#[derive(Debug)]
enum Unread {
    /// More than [`ACTIVES_MAX`] active connections, any of which may be the profile's.
    Crowded,
    Failed,
}

/// The active connections whose `Connection` is `path`, with their `State`.
async fn activations(
    system: &zbus::Connection,
    path: &str,
) -> Result<Vec<(OwnedObjectPath, Option<u32>)>, Unread> {
    let body = ("org.freedesktop.NetworkManager", "ActiveConnections");
    let all: Option<OwnedVariant> = call(system, NM, NM_PATH, PROPERTIES, "Get", &body).await;
    let all = all.and_then(|all| Vec::<OwnedObjectPath>::try_from(all).ok());
    let all = all.ok_or(Unread::Failed)?;
    // Read whole or not at all: a pending activation past a cut would go unseen.
    if all.len() > ACTIVES_MAX {
        log::info!(
            "{} active connections; the activations of {path} are unread",
            all.len()
        );
        return Err(Unread::Crowded);
    }
    let mut found = Vec::new();
    for active in all {
        let read = active_props(system, active.as_str()).await;
        let Some(props) = read.map_err(|()| Unread::Failed)? else {
            continue;
        };
        let of = reprisebus::prop::<OwnedObjectPath>(&props, "Connection");
        if of.as_ref().map(|p| p.as_str()) == Some(path) {
            found.push((active, reprisebus::prop::<u32>(&props, "State")));
        }
    }
    Ok(found)
}

/// The `State` of each of `actives`, None for one gone or whose `Connection` is no longer the
/// profile at `path`; None when they can't be read.
async fn active_states(
    system: &zbus::Connection,
    path: &str,
    actives: &[OwnedObjectPath],
) -> Option<Vec<Option<u32>>> {
    let mut states = Vec::new();
    for active in actives {
        let props = active_props(system, active.as_str()).await.ok()?;
        let of = |p: &reprisebus::Props| {
            reprisebus::prop::<OwnedObjectPath>(p, "Connection").is_some_and(|c| c.as_str() == path)
        };
        let props = props.filter(of);
        states.push(props.and_then(|p| reprisebus::prop::<u32>(&p, "State")));
    }
    Some(states)
}

/// The flags of each `asked` secret of `setting` in the profile at `path`, in the order of its
/// `slots` (a VPN's by their keys in `vpn.data`); None when they can't be read.
async fn flags_of(
    system: &zbus::Connection,
    path: &str,
    setting: &str,
    asked: &need::Asked,
    slots: &[Slot],
) -> Option<Vec<u32>> {
    let get = system.call_method(Some(NM), path, Some(SETTINGS_IFACE), "GetSettings", &());
    let profile: remember::Profile = get.await.ok()?.body().deserialize().ok()?;
    Some(match asked {
        need::Asked::Vpn(_) => (slots.iter())
            .map(|s| remember::vpn_flags(&profile, &s.key))
            .collect(),
        _ => remember::flags(&profile, setting, asked),
    })
}

/// `Update2`'s flags: leave the device's applied settings alone. No persist flag keeps the
/// profile where it is stored, on disk or in memory.
const UPDATE_NO_REAPPLY: u32 = 0x40;
const SETTINGS_IFACE: &str = "org.freedesktop.NetworkManager.Settings.Connection";
/// The error of an `Update2` whose `version-id` is no longer the profile's.
const VERSION_ID_MISMATCH: &str = "org.freedesktop.NetworkManager.Settings.VersionIdMismatch";

/// A change of a profile's flags ([`remember::updated`]); None when it can't be made.
type Reflag<'a> = &'a (dyn Fn(remember::Profile) -> Option<remember::Profile> + Sync);

/// Writes the profile at `path` changed by `edit` ([`reflag_once`]), read again once when
/// someone else changed it meanwhile.
async fn reflag(
    system: &zbus::Connection,
    path: &str,
    edit: Reflag<'_>,
    interactive: bool,
) -> zbus::Result<()> {
    match reflag_once(system, path, edit, interactive).await {
        Err(e)
            if reprisebus::error::name(&e).is_some_and(|n| n.as_str() == VERSION_ID_MISMATCH) =>
        {
            log::info!("{path}: changed during the update; read again");
            reflag_once(system, path, edit, interactive).await
        }
        out => out,
    }
}

/// Reads the profile at `path` with its `VersionId` and `GetSettings`, and writes it back changed
/// by `edit` with `Update2` at that version. When `interactive`, its polkit check may prompt in a
/// session that must authenticate, so the call gives up after
/// [`reprisebus::polkit::PROMPT_TIMEOUT`].
async fn reflag_once(
    system: &zbus::Connection,
    path: &str,
    edit: Reflag<'_>,
    interactive: bool,
) -> zbus::Result<()> {
    let body = (SETTINGS_IFACE, "VersionId");
    let get = system.call_method(Some(NM), path, Some(PROPERTIES), "Get", &body);
    let version: OwnedVariant = get.await?.body().deserialize()?;
    let version = u64::try_from(version)?;
    let get = system.call_method(Some(NM), path, Some(SETTINGS_IFACE), "GetSettings", &());
    let profile: remember::Profile = get.await?.body().deserialize()?;
    let Some(profile) = edit(profile) else {
        return Err(zbus::Error::Failure(
            "the profile's peers can't be read".into(),
        ));
    };
    let args = HashMap::from([("version-id", Variant::from(version))]);
    let body = (profile, UPDATE_NO_REAPPLY, args);
    let saved = zbus::proxy::Builder::<zbus::Proxy<'_>>::new(system)
        .destination(NM)
        .path(zbus::ObjectPath::try_from(path)?)
        .interface(SETTINGS_IFACE)
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .await?;
    // A call with flags passes the connection's method timeout by, so the prompt has its own.
    let flags = match interactive {
        true => zbus::proxy::MethodFlags::ALLOW_INTERACTIVE_AUTH,
        false => Default::default(),
    };
    let update = saved.call_with_flags::<_, _, reprisebus::Props>("Update2", flags, &body);
    reprisebus::polkit::asking(reprisebus::polkit::PROMPT_TIMEOUT, interactive, update).await?;
    Ok(())
}

/// How long the agent waits before each new try at making a PIN never saved once a try failed
/// ([`never_save`]); past the last, its next start tries again ([`resume_unproven`]).
const NEVER_SAVE_RETRY: [Duration; 4] = [
    Duration::from_secs(10),
    Duration::from_secs(30),
    Duration::from_secs(120),
    Duration::from_secs(300),
];

/// Makes those of `keys` of `setting` the profile at `path` still keeps itself (flags 0) never
/// saved, trying once after each of `waits` without a password prompt, while `hold` gives a hold
/// kept over the try; a try `hold` finds busy is skipped. True once the profile keeps none of them
/// itself, or the card took the PIN: the activation the PIN `answered` is up as the profile's, in
/// the same run of NetworkManager, read again at each try. A try picks the keys to flip from the
/// profile at the version it writes, so a PIN saved meanwhile waits for the next try, which asks
/// `hold` again.
async fn never_save<H>(
    system: &zbus::Connection,
    (path, answered): (&str, Option<&Pinned>),
    setting: &str,
    keys: &[String],
    waits: impl IntoIterator<Item = Duration>,
    hold: impl Fn() -> Result<H, unproven::Unheld>,
) -> bool {
    for wait in waits {
        async_io::Timer::after(wait).await;
        let _held = match hold() {
            Ok(held) => held,
            Err(unproven::Unheld::Superseded) => {
                log::info!("{path} {setting}: a later answer took over the saved PIN");
                return false;
            }
            Err(unproven::Unheld::Busy) => {
                log::info!("{path} {setting}: the PIN notes are busy; this try is skipped");
                continue;
            }
        };
        if let Some(answered) = answered
            && let PinnedStates::Read(states) = pinned_states(system, path, answered).await
            && states.contains(&Some(ACTIVATED))
        {
            log::info!("{path} {setting}: the profile is up, the card took the PIN");
            return true;
        }
        let kept = |profile: &remember::Profile| -> Vec<String> {
            (remember::key_flags(profile, setting, keys).into_iter())
                .zip(keys)
                .filter(|(f, _)| *f == 0)
                .map(|(_, key)| key.clone())
                .collect()
        };
        let get = system.call_method(Some(NM), path, Some(SETTINGS_IFACE), "GetSettings", &());
        let profile: Option<remember::Profile> =
            get.await.ok().and_then(|m| m.body().deserialize().ok());
        if profile.as_ref().is_some_and(|p| kept(p).is_empty()) {
            log::info!("{path} {setting}: the profile no longer keeps the PIN");
            return true;
        }
        // Set when the profile kept none by the write's own read, which then writes nothing.
        let emptied = AtomicBool::new(false);
        let edit = |p| {
            let kept = kept(&p);
            if kept.is_empty() {
                emptied.store(true, Ordering::Relaxed);
                return None;
            }
            Some(remember::flagged(p, setting, &kept, rules::NOT_SAVED))
        };
        match reflag_once(system, path, &edit, false).await {
            Ok(()) => {
                log::info!("{path} {setting}: the saved PIN made never saved");
                return true;
            }
            Err(_) if emptied.load(Ordering::Relaxed) => {
                log::info!("{path} {setting}: the profile no longer keeps the PIN");
                return true;
            }
            Err(e) => log::info!("{path} {setting}: the saved PIN stays for now ({e})"),
        }
    }
    false
}

/// The run of NetworkManager ([`unproven::Proof::run`]): this boot's id, NetworkManager's unique
/// bus name, and its process's id and start time, which a restart of NetworkManager or a
/// soft-reboot changes; None when any can't be read.
async fn nm_run(system: &zbus::Connection) -> Option<String> {
    let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").ok()?;
    let nm = reprisebus::name_owner(system, NM).await?;
    let body = (nm.as_str(),);
    let pid: u32 = call(
        system,
        DBUS,
        DBUS_PATH,
        DBUS,
        "GetConnectionUnixProcessID",
        &body,
    )
    .await?;
    let stat = proc_stat(system, pid)?;
    let started = start_time(&stat)?;
    Some(format!("{},{nm},{pid},{started}", boot.trim()))
}

/// `/proc/PID/stat` of process `pid`, read over `system`; a test may hide it from a connection,
/// as `hidepid` does.
fn proc_stat(
    #[cfg_attr(not(test), expect(unused_variables))] system: &zbus::Connection,
    pid: u32,
) -> Option<String> {
    #[cfg(test)]
    if tests::proc_hidden(system) {
        return None;
    }
    std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()
}

/// A process's start time in clock ticks after boot: field 22 of its `/proc/PID/stat`, counted
/// after the command name, which may hold spaces and parentheses.
fn start_time(stat: &str) -> Option<u64> {
    let (_, fields) = stat.rsplit_once(')')?;
    fields.split_ascii_whitespace().nth(19)?.parse().ok()
}

const SETTINGS_PATH: &str = "/org/freedesktop/NetworkManager/Settings";
const SETTINGS_MANAGER: &str = "org.freedesktop.NetworkManager.Settings";

/// What the state folder holds for this computer ([`open_state`]); a part that is unknown
/// ([`statefile`]) is None.
struct State {
    /// The marks file, and the uuids marked in it and in the unkeyed one
    /// ([`seen_shared::unkeyed`]).
    marks: Option<(StateFile, Vec<String>)>,
    notes: Option<Resumable>,
}

impl State {
    const UNKNOWN: State = State {
        marks: None,
        notes: None,
    };

    fn files(&self) -> Vec<StateFile> {
        let marks = self.marks.iter().map(|(f, _)| f.clone());
        marks
            .chain(self.notes.iter().map(|(f, _)| f.clone()))
            .collect()
    }
}

/// The PIN notes to try at start ([`resume_at_start`]), and their file.
type Resumable = (StateFile, Vec<unproven::Pending>);

/// This computer's marks and PIN notes in the state folder under `state_home`, for its id
/// `machine`. Without either, or when the folder, a file or its lock is unknown
/// ([`statefile`]), that part is unknown.
fn open_state(state_home: Option<std::path::PathBuf>, machine: Option<String>) -> State {
    let (Some(home), Some(machine)) = (state_home, machine) else {
        log::warn!(
            "no state folder or machine id; every profile counts as shared, no PIN is noted"
        );
        return State::UNKNOWN;
    };
    let dir = statefile::dir(&home);
    let folder = match statefile::Folder::open(&dir).known() {
        Ok(folder) => folder,
        Err(e) => {
            log::warn!(
                "{}: the state folder is unknown ({e}); every profile counts as shared, no PIN \
                 is noted",
                dir.display()
            );
            return State::UNKNOWN;
        }
    };
    let marks = seen_shared::file(&folder, &machine);
    let marked = (|| {
        marks.check_lock()?;
        let mut marked = seen_shared::load(&marks)?;
        for uuid in seen_shared::load(&seen_shared::unkeyed(&folder))? {
            if !marked.contains(&uuid) {
                marked.push(uuid);
            }
        }
        std::io::Result::Ok(marked)
    })();
    let marks = marked
        .inspect_err(|e| {
            log::warn!("{marks}: the marks are unknown ({e}); every profile counts as shared")
        })
        .ok()
        .map(|marked| (marks, marked));
    let notes = unproven::file(&folder, &machine);
    let noted = notes.check_lock().and_then(|()| unproven::load(&notes));
    let notes = noted
        .inspect_err(|e| log::warn!("{notes}: the PIN notes are unknown ({e}); no PIN is noted"))
        .ok()
        .map(|noted| (notes, noted));
    State { marks, notes }
}

/// Where the marks and PIN notes go once the state folder is read at start ([`open_state`]);
/// until then every profile counts as shared ([`Expected::marks_unknown`]), and the marks seen
/// meanwhile wait to be written with the ones read.
#[derive(Clone)]
struct Kept {
    expected: Shared,
    marks: seen_shared::Writer,
    notes: Arc<OnceLock<StateFile>>,
}

impl Kept {
    fn new(expected: Shared) -> Kept {
        lock(&expected).marks_unknown = true;
        Kept {
            expected,
            marks: seen_shared::Writer::pending(),
            notes: Arc::default(),
        }
    }

    /// Takes in the state read at start: known marks clear [`Expected::marks_unknown`], unknown
    /// ones leave it set and write none. The notes to try ([`resume_at_start`]).
    fn apply(&self, state: State) -> Option<Resumable> {
        match state.marks {
            Some((file, marked)) => {
                {
                    let mut e = lock(&self.expected);
                    for uuid in &marked {
                        e.shared(uuid, true);
                    }
                    e.marks_unknown = false;
                }
                self.marks.open(Some(file));
            }
            None => self.marks.open(None),
        }
        let (file, noted) = state.notes?;
        let _ = self.notes.set(file.clone());
        Some((file, noted))
    }

    /// Reads the state with `read` on a thread of its own and takes it in ([`Kept::apply`]) when
    /// it lands within `wait`; else the read, still running, to take in when it lands. The same
    /// thread then sweeps the files' stray temp files ([`StateFile::sweep`]).
    fn read(
        &self,
        read: impl FnOnce() -> State + Send + 'static,
        wait: Duration,
    ) -> Result<Option<Resumable>, async_channel::Receiver<State>> {
        let (tx, rx) = async_channel::bounded(1);
        blocking::unblock(move || {
            let state = read();
            let files = state.files();
            let _ = tx.try_send(state);
            for file in files {
                if let Err(e) = file.sweep() {
                    log::info!("{file}: its stray temp files stay ({e})");
                }
            }
        })
        .detach();
        let late = async {
            async_io::Timer::after(wait).await;
            None
        };
        match reprisebus::wait(futures_lite::future::or(
            async { rx.recv().await.ok() },
            late,
        )) {
            Some(state) => Ok(self.apply(state)),
            None => Err(rx),
        }
    }
}

/// How long a start waits for its first try at the noted PINs ([`resume_unproven`]) before it
/// registers with NetworkManager, whose autoconnect could otherwise try a saved PIN first.
const RESUME_FIRST: Duration = Duration::from_secs(5);

/// How long a start waits for its first read of the profiles shared with others
/// ([`follow_shared`]) before it registers, so a save of one made this user's alone just before
/// is still checked.
const SCAN_FIRST: Duration = Duration::from_secs(5);

/// Makes the PINs of `notes` at `at` never saved ([`unproven`]), unless the card took them since,
/// trying after each of `waits`: the agent stopped, or NetworkManager refused the change, before
/// it landed. A note naming anything but card PINs of a profile only `user` may use is dropped
/// untouched, as the agent notes no other. A try acts only while its note is the latest
/// ([`unproven::hold`]). The notes still waiting after the last try.
async fn resume_unproven(
    system: &zbus::Connection,
    at: &StateFile,
    user: Option<&str>,
    notes: Vec<unproven::Pending>,
    waits: &[Duration],
) -> Vec<unproven::Pending> {
    let mut left = Vec::new();
    for p in notes {
        let (uuid, setting) = (p.uuid.as_str(), p.setting.as_str());
        let call = (system.call_method(
            Some(NM),
            SETTINGS_PATH,
            Some(SETTINGS_MANAGER),
            "GetConnectionByUuid",
            &(uuid,),
        ))
        .await;
        let path = match call.and_then(|m| m.body().deserialize::<OwnedObjectPath>()) {
            Ok(path) => path,
            Err(zbus::Error::MethodError(..)) => {
                log::info!("{uuid}: the profile whose PIN waited is gone");
                unproven::clear(at, &p);
                continue;
            }
            Err(e) => {
                log::warn!("{uuid}: the PIN stays noted, NetworkManager didn't answer ({e})");
                left.push(p);
                continue;
            }
        };
        let get = system.call_method(
            Some(NM),
            path.as_str(),
            Some(SETTINGS_IFACE),
            "GetSettings",
            &(),
        );
        let settings = match get.await.and_then(|m| m.body().deserialize::<Decoded>()) {
            Ok(Decoded(read)) => read.ok(),
            Err(e) => {
                log::warn!("{uuid}: the PIN stays noted, the profile wasn't read ({e})");
                left.push(p);
                continue;
            }
        };
        let pins = settings.is_some_and(|s| {
            let owned =
                user.is_some_and(|me| remember::owned_by(s.list("connection", "permissions"), me));
            owned && need::card_pins(&s, setting, &p.keys)
        });
        if !pins {
            log::warn!(
                "{uuid} {setting}: dropped a note that names no card PIN of a profile only this user may use"
            );
            unproven::clear(at, &p);
            continue;
        }
        let answered = p.proof.as_ref().and_then(|proof| {
            let active = OwnedObjectPath::try_from(proof.active.as_str()).ok()?;
            let run = Run::Proc(proof.run.clone());
            Some(Pinned {
                actives: vec![active],
                run,
            })
        });
        let hold = || unproven::hold(at, &p);
        let waits = waits.iter().copied();
        let at_path = (path.as_str(), answered.as_ref());
        let done = never_save(system, at_path, setting, &p.keys, waits, hold).await;
        match done {
            true => unproven::clear(at, &p),
            false => left.push(p),
        }
    }
    left
}

/// Tries the PINs `notes` noted in `at` once, then again over [`NEVER_SAVE_RETRY`], on a thread
/// of their own ([`resume_unproven`]), waiting up to [`RESUME_FIRST`] for the first try.
fn resume_at_start(
    system: &zbus::Connection,
    at: StateFile,
    notes: Vec<unproven::Pending>,
    user: Option<String>,
) {
    if notes.is_empty() {
        return;
    }
    let (tried, first) = async_channel::bounded::<()>(1);
    let system = system.clone();
    let task = async move {
        let user = user.as_deref();
        let left = resume_unproven(&system, &at, user, notes, &[Duration::ZERO]).await;
        drop(tried);
        if !left.is_empty() {
            resume_unproven(&system, &at, user, left, &NEVER_SAVE_RETRY).await;
        }
    };
    blocking::unblock(move || zbus::block_on(task)).detach();
    let late = async {
        async_io::Timer::after(RESUME_FIRST).await;
        log::info!("the noted PINs are tried again after registering");
    };
    reprisebus::wait(futures_lite::future::or(
        async { _ = first.recv().await },
        late,
    ));
}

impl Agent {
    /// Waits until the writes of `uuid` queued before this call are done (a save that runs as a
    /// first join starts holds the key the request asks for), at most a third of the time left
    /// until `end`, so a box after it keeps the rest; false once `watch` ends.
    async fn after_writes(&self, uuid: &str, watch: &Watch, end: Instant) -> bool {
        let mut turn = self.turns.take(uuid);
        let now = Instant::now();
        let until = now + end.saturating_duration_since(now) / 3;
        let done = async {
            futures_lite::future::or(turn.wait(), async {
                async_io::Timer::at(until).await;
            })
            .await;
            true
        };
        let ended = async {
            watch.ended().await;
            false
        };
        futures_lite::future::or(done, ended).await
    }

    /// Whether profile `s` is this user's alone ([`remember::owned_by`]).
    fn owns(&self, s: &dict::Settings) -> bool {
        (self.user.as_deref())
            .is_some_and(|me| remember::owned_by(s.list("connection", "permissions"), me))
    }

    /// Whether the profile `s` at `path` counts as shared with another user now: it isn't this
    /// user's alone, or NetworkManager, which sent `hdr`, hid it from this user before
    /// ([`Expected::was_hidden`]).
    fn shared_now(&self, s: &dict::Settings, hdr: &Header<'_>, path: &str) -> bool {
        let nm = hdr.sender().map(|n| n.as_str()).unwrap_or_default();
        !self.owns(s) || lock(&self.expected).was_hidden(nm, path)
    }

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
        let agent_name = |n: &&str| {
            let session = n.strip_prefix(reprisebus::netagent::PREFIX);
            *n != own && session.and_then(reprisebus::netagent::name).as_deref() == Some(*n)
        };
        // A sandboxed program may hold names of the form; their owners are dropped before the
        // cap, so they can't crowd out another session's agent.
        let owners = (names.iter().map(|n| n.as_str()).filter(agent_name)).map(|name| async move {
            let owner = reprisebus::netagent::host_owner_judged(bus, name, &self.host_only);
            let owner = reprisebus::within(ASK_OTHERS, owner);
            owner.await.ok().flatten().map(|o| (name, o))
        });
        let owners = futures_util::future::join_all(owners).await;
        let others = owners.into_iter().flatten().take(OTHERS_MAX);
        let asks = others.map(|(name, owner)| async move {
            let (path, iface) = (reprisebus::netagent::PATH, reprisebus::netagent::INTERFACE);
            let body = (uuid,);
            let call = bus.call_method(Some(owner.as_str()), path, Some(iface), "Expects", &body);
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

    /// Offers the balloon for `uuid` when the request refused for `refusal` gets one
    /// ([`balloon::wanted`]).
    fn offer_balloon(
        &self,
        refusal: Refusal,
        flags: u32,
        key: &Key,
        uuid: &str,
        network: &str,
        (icon, secret): (&'static str, &'static str),
    ) {
        if uuid.is_empty() || !balloon::wanted(refusal, flags, lock(&self.expected).facts) {
            return;
        }
        self.balloons.post(balloon::Offer {
            uuid: uuid.to_owned(),
            path: key.path.clone(),
            network: network.to_owned(),
            icon,
            secret,
        });
    }
}

/// The balloon saying the box for `network` closed at the deadline.
fn timed_out(network: &str, icon: &str, what: &str) {
    let text = tr!("netagent-timed-out", network = network, secret = what);
    let app = tr!("netagent-title");
    if let Err(e) = reprisebus::notify::notify(&app, icon, &text, "") {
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
    ) -> Result<Reply, Error> {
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
        let shared = self.shared_now(&settings, &hdr, &connection_path);
        mark(&self.expected, self.seen_shared.as_ref(), &uuid, shared).await;
        let key = Key {
            path: connection_path.to_string(),
            setting: setting_name,
        };
        let setting = key.setting.clone();
        let out = match setting.as_str() {
            vpn::SETTING => (self.vpn(&hdr, settings, key, flags, &hints).await).map(Reply::Vpn),
            _ => (self.answer(&hdr, settings, key, flags, &hints).await).map(Reply::Key),
        };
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
        self.owner.post(&hdr, &self.poster, None, Msg::Cancel(key))
    }

    /// Makes the keyring follow the profile's flags, key by key ([`keyring::diff`]); a profile
    /// seen shared with others ([`Expected::shared`]) keeps only the values Network Connections
    /// said it typed ([`Expected::typed`]).
    async fn save_secrets(
        &self,
        connection: Decoded,
        connection_path: OwnedObjectPath,
        #[zbus(header)] hdr: Header<'_>,
    ) -> Result<(), Error> {
        self.owner.check(&hdr)?;
        let settings = profile(connection)?;
        let uuid = settings.text("connection", "uuid").to_owned();
        let kind = settings.text("connection", "type");
        if !keyring::kept_type(kind) {
            return Err(Error::Failed(format!("this agent keeps no {kind} secrets")));
        }
        let mut turn = self.turns.take(&uuid);
        // A save for a connection this session's network program is starting may unlock the
        // keyring, so a first join on a locked keyring keeps its key.
        let prompts = {
            let e = lock(&self.expected);
            let now = Instant::now();
            e.expects(&uuid, now) && e.may_prompt(&uuid, now)
        };
        let watch = self.owner.watch(&hdr, None);
        turn.wait().await;
        let owned = self.owns(&settings);
        let shared = self.shared_now(&settings, &hdr, &connection_path);
        let marked = mark(&self.expected, self.seen_shared.as_ref(), &uuid, shared).await;
        let typed = marked.then(|| {
            let carried = keyring::written_digests(&settings);
            lock(&self.expected).take_typed(&uuid, &carried, Instant::now())
        });
        let stop: Until<'_> = pin!(async {
            let deadline = async {
                async_io::Timer::after(DEADLINE).await;
            };
            let lost = lost(&self.expected, |e, _| e.may_box());
            let end = futures_lite::future::or(deadline, lost);
            match &watch {
                Some(w) => futures_lite::future::or(w.ended(), end).await,
                None => end.await,
            }
        });
        let prompt = (prompts && watch.is_some()).then_some(stop);
        let out = keyring::save(&self.session, &settings, (owned, typed.as_deref()), prompt).await;
        match &out {
            Ok(()) => log::info!("{uuid} save: kept"),
            Err(e) => log::warn!("{uuid} save: {e}"),
        }
        out.map_err(Error::Failed)
    }

    /// Deletes every keyring item of the profile.
    async fn delete_secrets(
        &self,
        connection: Decoded,
        _connection_path: OwnedObjectPath,
        #[zbus(header)] hdr: Header<'_>,
    ) -> Result<(), Error> {
        self.owner.check(&hdr)?;
        let uuid = profile(connection)?.text("connection", "uuid").to_owned();
        let mut turn = self.turns.take(&uuid);
        turn.wait().await;
        let out = keyring::forget(&self.session, &uuid).await;
        match &out {
            Ok(()) => log::info!("{uuid} delete: done"),
            Err(e) => log::warn!("{uuid} delete: {e}"),
        }
        out.map_err(Error::Failed)
    }
}

/// The profile a save or delete carries, which must name its uuid.
fn profile(connection: Decoded) -> Result<dict::Settings, Error> {
    let settings = connection
        .0
        .map_err(|e| Error::InvalidConnection(e.to_string()))?;
    match settings.text("connection", "uuid") {
        "" => Err(Error::InvalidConnection("the profile has no uuid".into())),
        _ => Ok(settings),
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
/// is missed, and keeps `owner`; the first registration waits for `known`. Each change of owner
/// posts [`Msg::CancelAll`]; a refusal is tried again after [`backoff`] until the owner changes.
/// Returns when the bus closes, or at once when NetworkManager can't be followed.
async fn keep_registered(
    conn: &zbus::Connection,
    id: &str,
    owner: &Owner,
    poster: &repriseapp::Poster<Msg>,
    known: impl Future<Output = ()>,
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
    known.await;
    let mut first = reprisebus::name_owner(conn, NM).await;
    // Owner changes queued during the wait are older than the read; any dropped reads it again.
    while drop_queued(&mut owners) {
        first = reprisebus::name_owner(conn, NM).await;
    }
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

/// Drops the items `stream` has ready; whether there were any.
fn drop_queued<S: futures_util::Stream + Unpin>(stream: &mut S) -> bool {
    let mut any = false;
    while let Some(Some(_)) = futures_util::FutureExt::now_or_never(stream.next()) {
        any = true;
    }
    any
}

/// Takes the session's agent name `name` on `bus`; false when another agent outside a sandbox
/// holds it. While a sandboxed program holds it, the agent waits in the name's queue and serves
/// NetworkManager meanwhile: a caller of the name asks its owner outside a sandbox.
fn take_name(bus: &zbus::Connection, name: &str) -> bool {
    let flags = zbus::fdo::RequestNameFlags::DO_NOT_QUEUE;
    let request = || reprisebus::wait(bus.request_name_with_flags(name, flags));
    let host = || reprisebus::wait(reprisebus::netagent::host_owner(bus, name));
    match taking(name, request, host, TAKE_PAUSE) {
        Taken::Owned => true,
        Taken::Exit => false,
        Taken::Queue => {
            log::warn!("a sandboxed program holds {name}; serving the agent without it");
            let queued = zbus::fdo::RequestNameFlags::empty();
            if let Err(e) = reprisebus::wait(bus.request_name_with_flags(name, queued)) {
                log::warn!("cannot wait for {name}: {e}");
            }
            true
        }
    }
}

/// What [`take_name`] does about its name.
#[derive(Debug, PartialEq)]
enum Taken {
    Owned,
    /// Wait in the name's queue behind a sandboxed holder.
    Queue,
    Exit,
}

/// How many times [`taking`] asks for the name, [`TAKE_PAUSE`] apart.
const TAKE_TRIES: u32 = 5;
const TAKE_PAUSE: Duration = Duration::from_millis(50);

/// Asks for `name` with `request` until it is owned or `host` finds its holder's queue: Exit for
/// a holder outside a sandbox, else Queue. A failed `host` asks again after `pause`, since a
/// sandboxed holder may let go between the two calls; only a confirmed host holder means Exit.
fn taking(
    name: &str,
    mut request: impl FnMut() -> zbus::Result<zbus::fdo::RequestNameReply>,
    mut host: impl FnMut() -> zbus::Result<Option<String>>,
    pause: Duration,
) -> Taken {
    for _ in 0..TAKE_TRIES {
        match request() {
            Ok(zbus::fdo::RequestNameReply::PrimaryOwner) => return Taken::Owned,
            Ok(zbus::fdo::RequestNameReply::Exists) | Err(zbus::Error::NameTaken) => match host() {
                Ok(None) => return Taken::Queue,
                Ok(Some(_)) => {
                    log::info!("another reprise-netagent owns {name}; exiting");
                    return Taken::Exit;
                }
                Err(e) => log::info!("cannot tell who holds {name} ({e}); asking again"),
            },
            Ok(reply) => {
                log::info!("asking for {name} answered {reply:?}; no secret agent");
                return Taken::Exit;
            }
            Err(e) => {
                log::info!("cannot take {name} ({e}); no secret agent");
                return Taken::Exit;
            }
        }
        std::thread::sleep(pause);
    }
    Taken::Queue
}

/// The system bus connection the agent is served on, for [`unregister`].
static SYSTEM: OnceLock<zbus::Connection> = OnceLock::new();
/// The session bus connection holding the session's agent name.
static SESSION: OnceLock<zbus::Connection> = OnceLock::new();

/// Takes this session's agent name, serves the agent and its expectations, and on a thread of its
/// own keeps it registered, follows the session and NetworkManager's active connections and shows
/// the autoconnect balloons ([`balloon::run`]), posting [`Msg::Closed`] once the system bus
/// closes. None when there is no session to serve, another agent holds its name, or no system bus.
pub fn start(waker: repriseapp::Waker) -> Option<(Receiver<Msg>, Shared)> {
    let compositor = repriseapp::compositor_pid()
        .inspect_err(|e| log::warn!("{e}; no box until logind or the compositor can be trusted"))
        .ok();
    let session = reprisebus::netagent::session(compositor);
    let xdg = std::env::var("XDG_SESSION_ID").unwrap_or_default();
    if !xdg.is_empty() && xdg != session {
        log::info!("serving the compositor's session {session}, not XDG_SESSION_ID {xdg}");
    }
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
    let kept = Kept::new(expected.clone());
    let home = reprisexdg::state_home();
    let state = kept.read(move || open_state(home, statefile::machine_id()), HOME_WAIT);
    if state.is_err() {
        log::warn!(
            "the state folder is still being read; every profile counts as shared until then"
        );
    }
    let marks = kept.marks.clone();
    let followed_bus = bus.clone();
    let (kick, kicked) = async_channel::bounded(1);
    let expectations = Expectations {
        expected: expected.clone(),
        kick: kick.clone(),
        host_only: HostOnly::default(),
        unlocking: Default::default(),
    };
    // Served before the name is taken, so a caller that finds the name finds the object.
    let path = reprisebus::netagent::PATH;
    if let Err(e) = reprisebus::wait(bus.object_server().at(path, expectations)) {
        log::warn!("cannot serve the expectations: {e}");
        return None;
    }
    if !take_name(&bus, &name) {
        return None;
    }
    let _ = SESSION.set(bus.clone());
    if let (Some(view), Some(pid)) = (reprisebus::view::name(&session), compositor) {
        keyring::arm_prompts_at(view, pid);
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
    let (balloons, offers) = balloon::Offers::channel();
    let balloon_bus = bus.clone();
    // SAFETY: getuid cannot fail and touches no memory of ours.
    let user = reprisefs::sysinfo::account(unsafe { libc::getuid() }).map(|(login, _)| login);
    let agent = Agent {
        poster: poster.clone(),
        owner: owner.clone(),
        next: AtomicU64::new(1),
        expected: expected.clone(),
        session: bus.clone(),
        system: system.clone(),
        turns: keyring::Turns::default(),
        flips: Flips::default(),
        answered: Answered::default(),
        plugins: reprise_network::vpnplugin::Plugins::default(),
        others: Some((bus, name.clone())),
        host_only: HostOnly::default(),
        user: user.clone(),
        balloons,
        unproven: kept.notes.clone(),
        seen_shared: Some(marks.clone()),
    };
    if let Err(e) = reprisebus::wait(system.object_server().at(PATH, agent)) {
        log::warn!("cannot serve the secret agent: {e}");
        return None;
    }
    // Before registering, so NetworkManager's autoconnect finds the noted PINs never saved.
    match state {
        Ok(Some((at, noted))) => resume_at_start(&system, at, noted, user.clone()),
        Ok(None) => {}
        Err(late) => {
            let (system, user) = (system.clone(), user.clone());
            let apply = move || {
                let Ok(state) = late.recv_blocking() else {
                    return;
                };
                log::info!("the state folder answered");
                if let Some((at, noted)) = kept.apply(state) {
                    resume_at_start(&system, at, noted, user);
                }
            };
            let spawned = (std::thread::Builder::new())
                .name("reprise-netagent-state".into())
                .spawn(apply);
            if let Err(e) = spawned {
                log::warn!(
                    "cannot wait for the state folder ({e}); every profile counts as shared"
                );
            }
        }
    }
    let conn = system.clone();
    let _ = SYSTEM.set(system);
    let (followed, shared) = (expected.clone(), expected.clone());
    let (known, first_read) = async_channel::bounded::<()>(1);
    let (scanned, first_scan) = async_channel::bounded::<()>(1);
    // NetworkManager asks for an autoconnect's secrets as soon as an agent registers; a request
    // that finds the session's state unknown gets no balloon, and a save of a profile not yet read
    // isn't checked against its mark.
    let known_or_late = async move {
        let late = async {
            async_io::Timer::after(STATE_WAIT).await;
            log::warn!("the session's state is still unknown; registering anyway");
        };
        let read = async {
            let _ = first_read.recv().await;
        };
        let scan = async {
            let late = async {
                async_io::Timer::after(SCAN_FIRST).await;
                log::warn!("the shared profiles are still being read; registering anyway");
            };
            futures_lite::future::or(async { _ = first_scan.recv().await }, late).await
        };
        futures_lite::future::zip(futures_lite::future::or(read, late), scan).await;
    };
    std::thread::Builder::new()
        .name("reprise-netagent-bus".into())
        .spawn(move || {
            let balloons = async {
                balloon::run(&balloon_bus, &conn, &followed, &kick, offers).await;
                std::future::pending().await
            };
            let follow = futures_lite::future::or(
                async {
                    let (s, k) = (&session, known);
                    follow_session(&conn, &followed_bus, compositor, s, &poster, &followed, k)
                        .await;
                    std::future::pending().await
                },
                async {
                    follow_expected(&conn, &followed, kick.clone(), kicked).await;
                    std::future::pending().await
                },
            );
            let follow = futures_lite::future::or(follow, balloons);
            let follow = futures_lite::future::or(follow, async {
                match &user {
                    Some(me) => {
                        follow_shared(&conn, (&shared, Some(&marks)), me, scanned).await;
                    }
                    None => drop(scanned),
                }
                std::future::pending().await
            });
            zbus::block_on(futures_lite::future::or(
                keep_registered(&conn, &name, &owner, &poster, known_or_late),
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

mod vpn_secrets;
mod vpn_window;

#[cfg(test)]
mod tests;
