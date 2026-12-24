//! Printers announced over DNS-SD, as avahi-daemon browses and resolves them: the services, their
//! TXT keys, and the `dnssd://` URI cupsd prints to one through.

use std::collections::{BTreeMap, HashSet};
use std::num::NonZeroUsize;
use std::time::{Duration, Instant};

use futures_lite::FutureExt;
use futures_util::StreamExt;
use futures_util::stream::FuturesUnordered;
use zbus::message::Type;
use zbus::{Connection, MatchRule, Message, MessageStream, OwnedObjectPath, Proxy};

pub mod fake;

const DEST: &str = "org.freedesktop.Avahi";
const SERVER: &str = "org.freedesktop.Avahi.Server";
const BROWSER: &str = "org.freedesktop.Avahi.ServiceBrowser";
/// `AVAHI_PROTO_UNSPEC`: IPv4 and IPv6 alike.
pub const UNSPEC: i32 = -1;
/// `AVAHI_PROTO_INET`.
pub const IPV4: i32 = 0;
/// `AVAHI_LOOKUP_RESULT_LOCAL`: the service is published by this computer.
pub const LOCAL: u32 = 8;

/// The service types of printers that take IPP, the secure one first.
pub const IPP_TYPES: [&str; 2] = ["_ipps._tcp", "_ipp._tcp"];

/// The service types CUPS's dnssd backend reports printers for, the IPP ones first, as in
/// [`IPP_TYPES`]: a printer announced as several shows as the first.
pub const PRINTER_TYPES: [&str; 4] = [
    "_ipps._tcp",
    "_ipp._tcp",
    "_pdl-datastream._tcp",
    "_printer._tcp",
];

/// A service as ItemNew and ItemRemove name it: interface, protocol, name, type, domain.
pub type Key = (i32, i32, String, String, String);

/// A resolved service. TXT keys are lower-cased; a value may be empty.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Service {
    pub name: String,
    pub kind: String,
    pub domain: String,
    /// The host it runs on, as avahi resolved it.
    pub host: String,
    /// The address and port it resolved to.
    pub address: String,
    pub port: u16,
    pub txt: Vec<(String, String)>,
    /// avahi's lookup result flags ([`LOCAL`]).
    pub flags: u32,
}

/// Where an announcement came from: its host, and the TXT `uuid` it carries.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Origin {
    pub host: String,
    pub uuid: Option<String>,
}

impl Origin {
    /// Whether two announcements of one service name are one printer: the same host, and the
    /// same uuid when both carry one. A uuid alone is no proof, as anyone may announce it.
    pub fn same_printer(&self, other: &Origin) -> bool {
        let uuids_agree = match (&self.uuid, &other.uuid) {
            (Some(x), Some(y)) => x.eq_ignore_ascii_case(y),
            _ => true,
        };
        !self.host.is_empty() && self.host.eq_ignore_ascii_case(&other.host) && uuids_agree
    }
}

impl Service {
    pub fn origin(&self) -> Origin {
        Origin {
            host: self.host.clone(),
            uuid: self.get("uuid").map(str::to_string),
        }
    }

    /// The value of TXT key `k` (lower case), when it has one.
    pub fn get(&self, k: &str) -> Option<&str> {
        self.txt
            .iter()
            .find(|(key, v)| key == k && !v.is_empty())
            .map(|(_, v)| v.as_str())
    }

    /// A queue some cupsd shares: its TXT names the queue's CUPS printer type.
    pub fn shared(&self) -> bool {
        self.get("printer-type").is_some()
    }

    /// One of this computer's own cupsd queues, announced back to it.
    pub fn own_queue(&self) -> bool {
        self.shared() && self.flags & LOCAL != 0
    }

    /// The URI CUPS's dnssd backend writes for the service, so cupsd resolves the name again when
    /// it prints: `dnssd://<name>.<type>.<domain>/`, `cups` after the slash for a shared queue,
    /// and the TXT `uuid`. The name's dots and backslashes stay unescaped: cupsd hands avahi the
    /// name as it reads it here.
    pub fn uri(&self) -> String {
        let host = format!("{}.{}.{}", self.name, self.kind, self.domain);
        let mut uri = format!("dnssd://{}/", percent(&host));
        if self.shared() {
            uri.push_str("cups");
        }
        if let Some(uuid) = self.get("uuid") {
            uri.push_str("?uuid=");
            uri.push_str(&percent(uuid));
        }
        uri
    }
}

/// TXT records as `key=value` pairs, keys lower-cased; an entry without `=` is left out.
pub fn txt_pairs(txt: &[Vec<u8>]) -> Vec<(String, String)> {
    txt.iter()
        .filter_map(|e| {
            let e = String::from_utf8_lossy(e);
            let (k, v) = e.split_once('=')?;
            Some((k.to_ascii_lowercase(), v.to_string()))
        })
        .collect()
}

fn percent(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// The DNS-SD service of one of `types` a URI names in its host, as cupsd's dnssd and driverless
/// backends write it ("ipps://Lab._ipps._tcp.local/"): its name, lower-cased, and its type. One
/// announcement reads the same whatever the URI's scheme, case or percent-encoding, and whether
/// or not its name is escaped as avahi joins it.
pub fn service_of(uri: &str, types: &[&str]) -> Option<(String, String)> {
    let rest = uri.split_once("://")?.1;
    let host = unpercent(rest.split(['/', '?']).next()?).to_lowercase();
    // The last type is the service's: a name may hold one of its own.
    let (service, _domain) = host.rsplit_once("._tcp.")?;
    let (name, label) = service.rsplit_once('.')?;
    let kind = types
        .iter()
        .find(|t| t.strip_suffix("._tcp") == Some(label))?;
    let name = name.replace("\\.", ".").replace("\\\\", "\\");
    Some((name, kind.to_string()))
}

/// `s` with its `%XX` read, what is not UTF-8 replaced.
pub fn unpercent(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = (b[i] == b'%')
            .then(|| s.get(i + 1..i + 3))
            .flatten()
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(v) => {
                out.push(v);
                i += 3;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn server(conn: &Connection) -> zbus::Result<Proxy<'static>> {
    crate::wait(Proxy::new(conn, DEST, "/", SERVER))
}

/// The unique name avahi-daemon has on `conn`'s bus. Its browsers' signals come from it alone:
/// any peer may send a signal to ours.
pub fn owner(conn: &Connection) -> Option<String> {
    crate::wait(crate::name_owner(conn, DEST))
}

/// Whether `msg` came from avahi-daemon, `owner` as [`owner`] gives it.
pub fn from_avahi(msg: &Message, owner: Option<&str>) -> bool {
    crate::sent_by(msg.header().sender().map(|s| s.as_str()), owner)
}

/// Ask avahi-daemon for a browser per type in `types`: the browsers' signals, and their paths.
/// An error means no avahi-daemon (or no system bus).
pub fn start(
    conn: &Connection,
    types: &[&str],
) -> zbus::Result<(MessageStream, Vec<OwnedObjectPath>)> {
    crate::wait(start_on(conn, types, UNSPEC))
}

async fn start_on(
    conn: &Connection,
    types: &[&str],
    proto: i32,
) -> zbus::Result<(MessageStream, Vec<OwnedObjectPath>)> {
    // Subscribed before the browsers exist: their first signals can beat the method reply.
    // The sender keeps other peers' broadcasts out of the queue; those sent to this connection
    // alone still come in, for [`from_avahi`] to tell.
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender(DEST)
        .interface(BROWSER)
        .build()?;
    let signals = MessageStream::for_match_rule(rule, conn, NonZeroUsize::new(1024)).await?;
    let server = Proxy::new(conn, DEST, "/", SERVER).await?;
    let mut paths = Vec::new();
    for kind in types {
        paths.push(
            server
                .call("ServiceBrowserNew", &(UNSPEC, proto, *kind, "", 0u32))
                .await?,
        );
    }
    Ok((signals, paths))
}

pub fn member(msg: &Message) -> Option<String> {
    msg.header().member().map(|m| m.to_string())
}

/// The service an ItemNew or ItemRemove names, and its flags.
pub fn item(msg: &Message) -> Option<(Key, u32)> {
    let (iface, proto, name, kind, domain, flags): (i32, i32, String, String, String, u32) =
        msg.body().deserialize().ok()?;
    Some(((iface, proto, name, kind, domain), flags))
}

type Resolved = (
    i32,
    i32,
    String,
    String,
    String,
    String,
    i32,
    String,
    u16,
    Vec<Vec<u8>>,
    u32,
);

/// The service `key` names, resolved by avahi-daemon to an address of `aproto`; `None` when it
/// does not resolve.
async fn resolve(server: &Proxy<'_>, key: &Key, aproto: i32) -> Option<Service> {
    let (iface, proto, name, kind, domain) = key;
    let r: zbus::Result<Resolved> = server
        .call(
            "ResolveService",
            &(*iface, *proto, name, kind, domain, aproto, 0u32),
        )
        .await;
    match r {
        Ok((_, _, _, _, _, host, _, address, port, txt, flags)) => Some(Service {
            name: name.clone(),
            kind: kind.clone(),
            domain: domain.clone(),
            host,
            address,
            port,
            txt: txt_pairs(&txt),
            flags,
        }),
        Err(e) => {
            log::debug!("resolving {name} ({kind}): {e}");
            None
        }
    }
}

/// How long one resolve may take on a [`with_system_bus`] connection.
const RESOLVE_TIMEOUT: Duration = Duration::from_secs(3);
/// The most resolves of one [`browse_on`] or [`follow`] that hold a place ([`Places`]).
const MOST: usize = 64;
/// How long a resolve of [`follow`]'s holds its place while others wait: with [`KEPT`] silent
/// services the last is asked after 3.5 s.
const HOLD: Duration = Duration::from_millis(500);
/// The most services one [`browse_on`] or [`follow`] keeps. A name counts once per type.
const KEPT: usize = 512;
/// How long [`follow`] waits for every browser's first answer before it reports
/// [`Change::Listed`] anyway.
const FIRST_WAIT: Duration = Duration::from_secs(1);

/// [`browse_on`] a system bus connection, with the deadline `budget` after the connection is
/// made. Empty without avahi-daemon.
pub fn browse(types: &[&str], proto: i32, budget: Duration) -> Vec<Service> {
    with_system_bus(budget, async |conn, deadline| {
        browse_on(conn, types, proto, deadline).await
    })
}

/// `browse` run on a system bus connection made for browsing, with the deadline `budget` after
/// the connection is made; `T::default()` without a system bus.
pub fn with_system_bus<T: Default>(
    budget: Duration,
    browse: impl AsyncFnOnce(&Connection, Instant) -> T,
) -> T {
    let deadline = Instant::now() + budget;
    let builder = zbus::connection::Builder::system().method_timeout(RESOLVE_TIMEOUT);
    let conn = match crate::connect(builder) {
        Ok(c) => c,
        Err(e) => {
            log::info!("no system bus to browse DNS-SD on: {e}");
            return T::default();
        }
    };
    let found = crate::wait(browse(&conn, deadline));
    let _ = crate::wait(conn.close());
    found
}

/// `fut`'s output, or None once `deadline` has passed.
async fn by<T>(deadline: Instant, fut: impl Future<Output = T>) -> Option<T> {
    async { Some(fut.await) }
        .or(async {
            async_io::Timer::at(deadline).await;
            None
        })
        .await
}

/// The services of `types` avahi-daemon finds over `proto` ([`UNSPEC`] or [`IPV4`]), each
/// resolved once however many interfaces and protocols announce it, at most [`KEPT`] (a name
/// counts once per type), in the order they are announced; empty without avahi-daemon. Browsing
/// stops at each browser's first answer or a quarter of the time to `deadline` before it;
/// resolving at `deadline`, with what resolved by then. A resolve holds one of [`MOST`] places for
/// an even share of the time left, so each service is asked before `deadline` however many are
/// silent.
pub async fn browse_on(
    conn: &Connection,
    types: &[&str],
    proto: i32,
    deadline: Instant,
) -> Vec<Service> {
    let (mut signals, paths) = match by(deadline, start_on(conn, types, proto)).await {
        Some(Ok(s)) => s,
        Some(Err(e)) => {
            log::info!("no DNS-SD browsing from avahi-daemon: {e}");
            return Vec::new();
        }
        None => {
            log::info!("avahi-daemon did not start browsing in time");
            return Vec::new();
        }
    };
    let owner = by(deadline, crate::name_owner(conn, DEST)).await.flatten();
    let ours = |m: &Message| {
        from_avahi(m, owner.as_deref())
            && m.header()
                .path()
                .is_some_and(|p| paths.iter().any(|q| q.as_str() == p.as_str()))
    };
    let now = Instant::now();
    let browsing = now + deadline.saturating_duration_since(now) * 3 / 4;
    let mut seen = Seen::default();
    let mut done: HashSet<String> = HashSet::new();
    while done.len() < paths.len() {
        let Some(Some(Ok(msg))) = by(browsing, signals.next()).await else {
            break;
        };
        if !ours(&msg) {
            continue;
        }
        match member(&msg).as_deref() {
            Some("ItemNew") => {
                if let Some((key, _)) = item(&msg) {
                    seen.add(key);
                }
            }
            Some("ItemRemove") => {
                if let Some((key, _)) = item(&msg) {
                    seen.remove(&key);
                }
            }
            Some("AllForNow" | "Failure") => {
                if let Some(p) = msg.header().path() {
                    done.insert(p.to_string());
                }
            }
            _ => {}
        }
    }
    // Read no more from here on: a full queue would hold back the answers to the resolves.
    drop(signals);
    let Some(Ok(server)) = by(deadline, Proxy::new(conn, DEST, "/", SERVER)).await else {
        return Vec::new();
    };
    let mut pending = FuturesUnordered::new();
    let mut places = Places::default();
    loop {
        let now = Instant::now();
        while places.free(now)
            && pending.len() < KEPT
            && let Some((key, ticket)) = seen.start()
        {
            let rounds = (seen.unasked() + 1).div_ceil(MOST) as u32;
            let share = deadline.saturating_duration_since(now) / rounds;
            places.hold(ticket, now + share);
            pending.push(resolve_for(&server, key, ticket, proto));
        }
        if pending.is_empty() {
            break;
        }
        let freed = places.freed(&seen).unwrap_or(deadline);
        match by(freed.min(deadline), pending.next()).await {
            Some(Some((key, ticket, r))) => {
                places.leave(ticket);
                match r {
                    Some(s) => {
                        seen.resolved(&key, ticket, &s);
                    }
                    None => seen.failed(&key, ticket),
                }
            }
            _ if Instant::now() >= deadline => break,
            _ => {}
        }
    }
    if !pending.is_empty() {
        log::debug!("{} DNS-SD services did not resolve in time", pending.len());
    }
    seen.services()
}

/// [`resolve`] for [`Seen::start`]'s `key` and `ticket`, which come back with the result.
async fn resolve_for(
    server: &Proxy<'_>,
    key: Key,
    ticket: u64,
    aproto: i32,
) -> (Key, u64, Option<Service>) {
    let s = resolve(server, &key, aproto).await;
    (key, ticket, s)
}

/// What [`follow`] reports.
#[derive(Debug)]
pub enum Change {
    /// A service resolved, once for each interface and protocol that announces it.
    Found(Key, Service),
    /// An interface or protocol a [`Change::Found`] came with no longer announces it.
    Gone(Key),
    /// Every browser sent what avahi-daemon knew, or [`FIRST_WAIT`] passed first.
    Listed,
}

/// Follows the browsers [`start`] made, `paths`, until `conn` closes, resolving the services in
/// the order they are announced while it reads their signals. A resolve holds one of [`MOST`]
/// places, for [`HOLD`] while others wait.
pub fn follow(
    conn: &Connection,
    signals: MessageStream,
    paths: &[OwnedObjectPath],
    change: impl FnMut(Change),
) {
    let Ok(server) = server(conn) else {
        return;
    };
    let owner = owner(conn);
    let first = Instant::now() + FIRST_WAIT;
    crate::wait(follow_on(
        &server,
        signals,
        owner.as_deref(),
        paths,
        first,
        change,
    ));
}

async fn follow_on(
    server: &Proxy<'_>,
    mut signals: MessageStream,
    owner: Option<&str>,
    paths: &[OwnedObjectPath],
    first: Instant,
    mut change: impl FnMut(Change),
) {
    enum Step {
        Signal(Option<zbus::Result<Message>>),
        Resolved(Key, u64, Option<Service>),
        Freed,
        Waited,
    }
    let mut seen = Seen::default();
    let mut pending = FuturesUnordered::new();
    let mut places = Places::default();
    let mut done: HashSet<String> = HashSet::new();
    let mut listed = false;
    loop {
        let now = Instant::now();
        while places.free(now)
            && pending.len() < KEPT
            && let Some((key, ticket)) = seen.start()
        {
            places.hold(ticket, now + HOLD);
            pending.push(resolve_for(server, key, ticket, UNSPEC));
        }
        let freed = places.freed(&seen);
        // Finished resolves come first: a flood of signals cannot hold them back.
        let step = async {
            match pending.next().await {
                Some((key, ticket, s)) => Step::Resolved(key, ticket, s),
                None => std::future::pending().await,
            }
        }
        .or(async { Step::Signal(signals.next().await) })
        .or(async {
            match freed {
                Some(at) => async_io::Timer::at(at).await,
                None => std::future::pending().await,
            };
            Step::Freed
        })
        .or(async {
            if listed {
                std::future::pending::<()>().await;
            }
            async_io::Timer::at(first).await;
            Step::Waited
        })
        .await;
        if let Step::Resolved(_, ticket, _) = &step {
            places.leave(*ticket);
        }
        let msg = match step {
            Step::Resolved(key, ticket, Some(s)) => {
                for key in seen.resolved(&key, ticket, &s) {
                    change(Change::Found(key, s.clone()));
                }
                continue;
            }
            Step::Resolved(key, ticket, None) => {
                seen.failed(&key, ticket);
                continue;
            }
            Step::Freed => continue,
            Step::Waited => {
                listed = true;
                change(Change::Listed);
                continue;
            }
            Step::Signal(Some(Ok(msg))) => msg,
            Step::Signal(_) => return,
        };
        let ours = from_avahi(&msg, owner)
            && (msg.header().path())
                .is_some_and(|p| paths.iter().any(|q| q.as_str() == p.as_str()));
        if !ours {
            continue;
        }
        match member(&msg).as_deref() {
            Some("ItemNew") => {
                let Some((key, _)) = item(&msg) else {
                    continue;
                };
                if let Some(Announced {
                    service: Some(s), ..
                }) = seen.add(key.clone())
                {
                    change(Change::Found(key, s.clone()));
                }
            }
            Some("ItemRemove") => {
                if let Some((key, _)) = item(&msg)
                    && seen.remove(&key)
                {
                    change(Change::Gone(key));
                }
            }
            Some("AllForNow" | "Failure") => {
                if let Some(p) = msg.header().path() {
                    done.insert(p.to_string());
                }
                if !listed && done.len() >= paths.len() {
                    listed = true;
                    change(Change::Listed);
                }
            }
            _ => {}
        }
    }
}

/// A service by name, type and domain.
type Id = (String, String, String);

fn id(key: &Key) -> Id {
    (key.2.clone(), key.3.clone(), key.4.clone())
}

/// The resolves that hold one of the [`MOST`] places, by ticket, and until when. One past its
/// time stays in flight and its answer still counts, but another may start: silent services
/// cannot keep the others from being asked. [`KEPT`] bounds the resolves in flight.
#[derive(Debug, Default)]
struct Places {
    held: BTreeMap<u64, Instant>,
}

impl Places {
    fn free(&mut self, now: Instant) -> bool {
        self.held.retain(|_, until| *until > now);
        self.held.len() < MOST
    }

    fn hold(&mut self, ticket: u64, until: Instant) {
        self.held.insert(ticket, until);
    }

    fn leave(&mut self, ticket: u64) {
        self.held.remove(&ticket);
    }

    /// When the next place is free at the latest; `None` when no service of `seen` waits for one.
    fn freed(&self, seen: &Seen) -> Option<Instant> {
        self.held
            .values()
            .min()
            .copied()
            .filter(|_| seen.unasked() > 0)
    }
}

/// One service: the interfaces and protocols that announce it, its place in the line of those to
/// resolve, what it resolved to, and the ticket of the resolve in flight for it.
#[derive(Debug, Default)]
struct Announced {
    keys: Vec<Key>,
    turn: u64,
    service: Option<Service>,
    resolving: Option<u64>,
}

impl Announced {
    fn waits(&self) -> bool {
        self.service.is_none() && self.resolving.is_none()
    }
}

/// The services announced so far, at most [`KEPT`], a name once per type. A resolve carries a
/// ticket, so one that answers after its service went, or after it was asked again, changes
/// nothing.
#[derive(Debug, Default)]
struct Seen {
    all: BTreeMap<Id, Announced>,
    tickets: u64,
    turns: u64,
    /// A service was left out for want of room, which was logged.
    full: bool,
}

impl Seen {
    /// The service `key` announces, once more; `None` when the key is known already or the
    /// service would be one past [`KEPT`].
    fn add(&mut self, key: Key) -> Option<&Announced> {
        let id = id(&key);
        if !self.all.contains_key(&id) && self.all.len() >= KEPT {
            if !std::mem::replace(&mut self.full, true) {
                log::warn!(
                    "more than {KEPT} DNS-SD services on the network; the rest are left out"
                );
            }
            return None;
        }
        let a = self.all.entry(id).or_insert_with(|| {
            self.turns += 1;
            Announced {
                turn: self.turns,
                ..Default::default()
            }
        });
        if a.keys.contains(&key) {
            return None;
        }
        a.keys.push(key);
        Some(a)
    }

    /// Gone from one interface or protocol; the service goes with the last. True when the
    /// service had resolved, so the key was reported.
    fn remove(&mut self, key: &Key) -> bool {
        let id = id(key);
        let Some(a) = self.all.get_mut(&id) else {
            return false;
        };
        let known = a.keys.contains(key);
        a.keys.retain(|k| k != key);
        let resolved = a.service.is_some();
        if a.keys.is_empty() {
            self.all.remove(&id);
        }
        known && resolved
    }

    /// The service first in line to resolve, through its first key, and the resolve's ticket.
    fn start(&mut self) -> Option<(Key, u64)> {
        let a = (self.all.values_mut())
            .filter(|a| a.waits())
            .min_by_key(|a| a.turn)?;
        self.tickets += 1;
        a.resolving = Some(self.tickets);
        Some((a.keys[0].clone(), self.tickets))
    }

    /// How many services wait to be resolved.
    fn unasked(&self) -> usize {
        self.all.values().filter(|a| a.waits()).count()
    }

    /// The entry the resolve `ticket` through `key` is for, while it waits for that resolve.
    fn waiting(&mut self, key: &Key, ticket: u64) -> Option<&mut Announced> {
        (self.all.get_mut(&id(key))).filter(|a| a.resolving == Some(ticket))
    }

    /// The resolve `ticket` through `key` gave `s`: the keys that announce the service.
    fn resolved(&mut self, key: &Key, ticket: u64, s: &Service) -> Vec<Key> {
        let Some(a) = self.waiting(key, ticket) else {
            return Vec::new();
        };
        a.resolving = None;
        a.service = Some(s.clone());
        a.keys.clone()
    }

    /// The resolve `ticket` through `key` failed: the service goes to the end of the line with its
    /// next key, and is forgotten when none is left, so its room goes to another.
    fn failed(&mut self, key: &Key, ticket: u64) {
        self.turns += 1;
        let turn = self.turns;
        let Some(a) = self.waiting(key, ticket) else {
            return;
        };
        a.turn = turn;
        a.resolving = None;
        a.keys.retain(|k| k != key);
        if a.keys.is_empty() {
            self.all.remove(&id(key));
        }
    }

    /// The services resolved so far.
    fn services(&self) -> Vec<Service> {
        self.all
            .values()
            .filter_map(|a| a.service.clone())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

    fn service(name: &str, kind: &str, txt: &[&str], flags: u32) -> Service {
        let txt: Vec<Vec<u8>> = txt.iter().map(|e| e.as_bytes().to_vec()).collect();
        Service {
            name: name.into(),
            kind: kind.into(),
            domain: "local".into(),
            host: "printer.local".into(),
            txt: txt_pairs(&txt),
            flags,
            ..Default::default()
        }
    }

    fn key(iface: i32, proto: i32, name: &str) -> Key {
        (
            iface,
            proto,
            name.into(),
            "_ipp._tcp".into(),
            "local".into(),
        )
    }

    /// avahi-daemon's Server: browsers that announce `names` after 200 ms, and a spoofer that
    /// tells the client its browsers are done before that. A resolve of a "Slow" name never answers,
    /// and one of "Flooded" answers after the spoofer sent 2000 browser signals to every peer
    /// and 2000 to the client alone.
    struct FakeAvahi {
        spoofer: Connection,
        names: Vec<String>,
        made: AtomicUsize,
        resolving: AtomicUsize,
        /// The most resolves that were out at once.
        most: Arc<AtomicUsize>,
    }

    impl FakeAvahi {
        fn new(spoofer: Connection, names: Vec<String>) -> FakeAvahi {
            FakeAvahi {
                spoofer,
                names,
                made: Default::default(),
                resolving: Default::default(),
                most: Default::default(),
            }
        }

        async fn flood(&self, client: &str) {
            let c = &self.spoofer;
            for to in [None, Some(client)] {
                for _ in 0..2000 {
                    c.emit_signal(to, "/browser/0", BROWSER, "CacheExhausted", &())
                        .await
                        .unwrap();
                }
            }
            // Answered once the bus has passed on every signal before it.
            crate::name_owner(c, DEST).await.unwrap();
        }
    }

    #[zbus::interface(name = "org.freedesktop.Avahi.Server")]
    impl FakeAvahi {
        #[allow(clippy::too_many_arguments)]
        fn service_browser_new(
            &self,
            _iface: i32,
            _proto: i32,
            kind: String,
            _domain: String,
            _flags: u32,
            #[zbus(header)] hdr: zbus::message::Header<'_>,
            #[zbus(connection)] conn: &Connection,
        ) -> OwnedObjectPath {
            let n = self.made.fetch_add(1, Relaxed);
            let path = OwnedObjectPath::try_from(format!("/browser/{n}")).unwrap();
            let dest = hdr.sender().unwrap().to_string();
            let names = self.names.clone();
            let (conn, spoofer, at) = (conn.clone(), self.spoofer.clone(), path.clone());
            std::thread::spawn(move || {
                zbus::block_on(async move {
                    let send = async |c: &Connection, member: &str| {
                        c.emit_signal(Some(dest.as_str()), &at, BROWSER, member, &())
                            .await
                            .unwrap()
                    };
                    send(&spoofer, "AllForNow").await;
                    async_io::Timer::after(Duration::from_millis(200)).await;
                    if kind == "_ipp._tcp" {
                        for name in &names {
                            let body = (1i32, 0i32, name, kind.as_str(), "local", 0u32);
                            conn.emit_signal(Some(dest.as_str()), &at, BROWSER, "ItemNew", &body)
                                .await
                                .unwrap();
                        }
                    }
                    send(&conn, "AllForNow").await;
                })
            });
            path
        }

        #[allow(clippy::too_many_arguments)]
        async fn resolve_service(
            &self,
            iface: i32,
            proto: i32,
            name: String,
            kind: String,
            domain: String,
            _aproto: i32,
            _flags: u32,
            #[zbus(header)] hdr: zbus::message::Header<'_>,
        ) -> Resolved {
            let out = self.resolving.fetch_add(1, Relaxed) + 1;
            self.most.fetch_max(out, Relaxed);
            match name.as_str() {
                n if n.starts_with("Slow") => std::future::pending().await,
                "Flooded" => self.flood(hdr.sender().unwrap()).await,
                _ => {
                    async_io::Timer::after(Duration::from_millis(20)).await;
                }
            }
            self.resolving.fetch_sub(1, Relaxed);
            let txt = vec![b"rp=ipp/print".to_vec()];
            let addr = "10.0.0.9".to_string();
            (
                iface,
                proto,
                name,
                kind,
                domain,
                "fast.local".into(),
                0,
                addr,
                631,
                txt,
                0,
            )
        }
    }

    #[test]
    fn browsing_keeps_to_its_deadline_and_to_avahi_daemons_own_signals() {
        let Some(bus) = crate::testbus::bus() else {
            return;
        };
        const BUDGET: Duration = Duration::from_millis(1500);
        let (found, took) = zbus::block_on(async {
            let connect = async || crate::testbus::connect(&bus.1).await;
            let avahi = connect().await;
            let names = vec!["Fast".into(), "Slow".into()];
            let fake = FakeAvahi::new(connect().await, names);
            crate::testbus::serve(&avahi, "/", fake).await;
            avahi.request_name(DEST).await.unwrap();
            let me = connect().await;
            let start = Instant::now();
            let found = browse_on(&me, &IPP_TYPES, UNSPEC, start + BUDGET).await;
            (found, start.elapsed())
        });
        let names: Vec<&str> = found.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(
            names,
            ["Fast"],
            "the spoofed AllForNow is ignored and the resolve that hangs is left out"
        );
        assert_eq!(found[0].host, "fast.local");
        assert!(
            took < BUDGET + Duration::from_secs(3),
            "a resolve that never answers ends with the budget: {took:?}"
        );
    }

    /// A budget no browse here uses up.
    const AMPLE: Duration = Duration::from_secs(20);

    /// What [`browse_on`] finds when avahi-daemon announces `names` and browsing has `budget`,
    /// and the most resolves that were out at once.
    fn browsed(names: Vec<String>, budget: Duration) -> Option<(Vec<String>, usize)> {
        let bus = crate::testbus::bus()?;
        Some(zbus::block_on(async {
            let connect = async || crate::testbus::connect(&bus.1).await;
            let avahi = connect().await;
            let fake = FakeAvahi::new(connect().await, names);
            let most = fake.most.clone();
            crate::testbus::serve(&avahi, "/", fake).await;
            avahi.request_name(DEST).await.unwrap();
            let me = connect().await;
            let deadline = Instant::now() + budget;
            let found = browse_on(&me, &IPP_TYPES, UNSPEC, deadline).await;
            let names = found.into_iter().map(|s| s.name).collect();
            (names, most.load(Relaxed))
        }))
    }

    #[test]
    fn a_flood_of_another_peers_signals_while_resolving_holds_no_answer_back() {
        let Some((found, _)) = browsed(vec!["Flooded".into()], AMPLE) else {
            return;
        };
        assert_eq!(found, ["Flooded"]);
    }

    #[test]
    fn a_hundred_services_all_resolve_at_most_64_at_once() {
        let names: Vec<String> = (0..100).map(|i| format!("P{i:02}")).collect();
        let Some((found, most)) = browsed(names.clone(), AMPLE) else {
            return;
        };
        assert_eq!(found, names);
        assert!(
            most <= MOST,
            "{most} resolves were out at once, none of them silent"
        );
    }

    /// `silent` names that never resolve, then `last`.
    fn silent_then(silent: usize, last: &str) -> Vec<String> {
        let silent = (0..silent).map(|i| format!("Slow {i:03}"));
        silent.chain([last.to_string()]).collect()
    }

    #[test]
    fn a_name_behind_more_silent_ones_than_resolve_at_once_is_found_in_time() {
        for last in ["Able", "Zed"] {
            let Some((found, _)) = browsed(silent_then(200, last), Duration::from_secs(3)) else {
                return;
            };
            assert_eq!(found, [last]);
        }
    }

    #[test]
    fn a_followed_name_waits_for_no_silent_one_to_time_out() {
        for last in ["Able", "Zed"] {
            let Some(bus) = crate::testbus::bus() else {
                return;
            };
            let (_avahi, me) = zbus::block_on(async {
                let avahi = crate::testbus::connect(&bus.1).await;
                let spoofer = crate::testbus::connect(&bus.1).await;
                let fake = FakeAvahi::new(spoofer, silent_then(200, last));
                crate::testbus::serve(&avahi, "/", fake).await;
                avahi.request_name(DEST).await.unwrap();
                (avahi, crate::testbus::connect(&bus.1).await)
            });
            let (tx, found) = std::sync::mpsc::channel();
            let conn = me.clone();
            std::thread::spawn(move || {
                let (signals, paths) = start(&conn, &IPP_TYPES).expect("the fake browses");
                follow(&conn, signals, &paths, |c| {
                    if let Change::Found(_, s) = c {
                        let _ = tx.send(s.name);
                    }
                });
            });
            let got = found.recv_timeout(crate::testbus::REPLY * 3 / 4);
            assert_eq!(got.as_deref(), Ok(last));
            let _ = zbus::block_on(me.close());
        }
    }

    fn names(seen: &Seen) -> Vec<&str> {
        seen.all.keys().map(|id| id.0.as_str()).collect()
    }

    #[test]
    fn a_service_stays_while_any_interface_or_protocol_announces_it() {
        let mut seen = Seen::default();
        seen.add(key(2, 0, "Lab"));
        seen.add(key(2, 1, "Lab"));
        seen.add(key(2, 1, "Lab"));
        seen.add(key(3, 0, "Attic"));
        assert_eq!(names(&seen), ["Attic", "Lab"], "one entry per service");
        seen.remove(&key(2, 0, "Lab"));
        assert_eq!(
            names(&seen),
            ["Attic", "Lab"],
            "Lab is still announced over IPv6"
        );
        seen.remove(&key(2, 1, "Lab"));
        assert_eq!(names(&seen), ["Attic"]);
    }

    #[test]
    fn a_failed_resolve_tries_the_next_interface_or_protocol() {
        let mut seen = Seen::default();
        seen.add(key(2, 1, "Lab"));
        seen.add(key(2, 0, "Lab"));
        let (first, t1) = seen.start().unwrap();
        assert_eq!(first, key(2, 1, "Lab"));
        assert_eq!(seen.start(), None, "one resolve per service at a time");
        seen.failed(&first, t1);
        let (next, t2) = seen.start().expect("Lab is tried again over IPv4");
        assert_eq!(next, key(2, 0, "Lab"));
        let found = service("Lab", "_ipp._tcp", &[], 0);
        assert_eq!(seen.resolved(&next, t2, &found), [key(2, 0, "Lab")]);
        assert_eq!(seen.services(), [found]);
        seen.add(key(3, 0, "Attic"));
        let (attic, t3) = seen.start().unwrap();
        seen.failed(&attic, t3);
        assert_eq!(
            names(&seen),
            ["Lab"],
            "a service with no key left is forgotten"
        );
    }

    #[test]
    fn a_late_answer_for_an_earlier_announcement_changes_nothing() {
        let mut seen = Seen::default();
        let lab = key(2, 0, "Lab");
        seen.add(lab.clone());
        let (_, stale) = seen.start().unwrap();
        seen.remove(&lab);
        seen.add(lab.clone());
        let (_, fresh) = seen.start().unwrap();
        let found = service("Lab", "_ipp._tcp", &[], 0);
        seen.failed(&lab, stale);
        assert_eq!(seen.resolved(&lab, stale, &found), Vec::<Key>::new());
        assert_eq!(names(&seen), ["Lab"]);
        assert_eq!(seen.resolved(&lab, fresh, &found), [lab]);
    }

    #[test]
    fn at_most_512_services_are_kept() {
        let mut seen = Seen::default();
        for i in 0..KEPT + 100 {
            seen.add(key(2, 0, &format!("P{i}")));
        }
        assert_eq!(seen.all.len(), KEPT);
        assert!(seen.full, "the ones left out are logged once");
        seen.add(key(3, 0, "P0"));
        assert_eq!(
            seen.all
                .get(&("P0".into(), "_ipp._tcp".into(), "local".into()))
                .map(|a| a.keys.len()),
            Some(2),
            "a kept one still gains interfaces"
        );
    }

    #[test]
    fn a_service_uri_is_the_dnssd_one_cups_writes() {
        let s = service(
            "Office Jet",
            "_ipp._tcp",
            &["rp=ipp/print", "UUID=0b2c-11"],
            0,
        );
        assert_eq!(
            s.uri(),
            "dnssd://Office%20Jet._ipp._tcp.local/?uuid=0b2c-11"
        );
        assert_eq!(s.get("uuid"), Some("0b2c-11"), "keys read lower-cased");
        let shared = service("Hall @ desk", "_ipp._tcp", &["printer-type=0x809046"], 0);
        assert_eq!(
            shared.uri(),
            "dnssd://Hall%20%40%20desk._ipp._tcp.local/cups"
        );
        assert_eq!(
            service("Lab v2.1", "_ipps._tcp", &[], 0).uri(),
            "dnssd://Lab%20v2.1._ipps._tcp.local/",
            "cupsd takes the name as it is, dots and all"
        );
        let slash = service(r"Lab\2", "_ipps._tcp", &[], 0).uri();
        assert_eq!(slash, "dnssd://Lab%5C2._ipps._tcp.local/");
    }

    #[test]
    fn only_a_shared_queue_announced_from_this_computer_is_its_own() {
        let shared = ["printer-type=0x809046"];
        assert!(service("Hall", "_ipp._tcp", &shared, LOCAL).own_queue());
        assert!(!service("Hall", "_ipp._tcp", &shared, 0).own_queue());
        assert!(!service("Hall", "_ipp._tcp", &["UUID=u1"], LOCAL).own_queue());
    }

    #[test]
    fn a_name_that_holds_a_service_type_is_read_whole() {
        let mut s = service("Lab._ipps._tcp.x", "_ipp._tcp", &[], 0);
        let want = Some(("lab._ipps._tcp.x".to_string(), "_ipp._tcp".to_string()));
        assert_eq!(service_of(&s.uri(), &PRINTER_TYPES), want);
        s.kind = "_printer._tcp".into();
        assert_eq!(service_of(&s.uri(), &IPP_TYPES), None);
    }

    #[test]
    fn one_announcement_reads_the_same_whatever_its_uris_case_or_encoding() {
        let want = Some(("office jet".to_string(), "_ipps._tcp".to_string()));
        for uri in [
            "dnssd://Office%20Jet._ipps._tcp.local/?uuid=U1",
            "DNSSD://office%20jet._IPPS._tcp.local./",
            "ipps://Office Jet._ipps._tcp.local/ipp/print",
        ] {
            assert_eq!(service_of(uri, &IPP_TYPES), want, "{uri}");
        }
        assert_eq!(
            service_of("dnssd://Office%20Jet._ipp._tcp.local/", &IPP_TYPES).map(|s| s.1),
            Some("_ipp._tcp".into())
        );
    }

    #[test]
    fn the_service_a_uri_names_is_read_from_its_host() {
        for uri in [
            "dnssd://Lab%20v2%5C.1._ipp._tcp.local/cups?uuid=1",
            "dnssd://Lab%20v2.1._ipp._tcp.local/cups?uuid=1",
        ] {
            let lab = Some(("lab v2.1".to_string(), "_ipp._tcp".to_string()));
            assert_eq!(service_of(uri, &IPP_TYPES), lab, "{uri}");
        }
        assert_eq!(service_of("ipp://10.0.0.7/ipp/print", &IPP_TYPES), None);
        assert_eq!(service_of("usb://HP/LaserJet?serial=1", &IPP_TYPES), None);
    }
}
