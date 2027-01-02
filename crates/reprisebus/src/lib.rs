//! D-Bus clients of the services Reprise talks to, one module each. The session bus modules share
//! the program's one connection ([`session`]); synchronous callers [`wait`] on it.
//!
//! The root checks who sent a message against the current owner of a well-known name: the bus
//! stamps each message with its sender's unique name, which cannot be forged. zbus's own checks are
//! not enough on the system bus. A match rule's well-known `sender` is not checked on our side, and
//! the bus policy lets any local peer send a signal straight to our unique name, past the bus-side
//! match. A proxy's signal stream does compare the sender, but it follows the owner through
//! `NameOwnerChanged` messages it takes from any peer.

pub mod a11y;
pub mod airplane;
pub mod appearance;
pub mod application;
pub mod appslice;
pub mod asker;
pub mod avahi;
pub mod bluez;
pub mod bolt;
pub mod bounded;
pub mod charge;
pub mod cmdline;
pub mod colord;
pub mod coredump;
pub mod eds;
pub mod error;
pub mod filemanager1;
pub mod filetransfer;
pub mod follow;
pub mod fprint;
pub mod inhibit;
pub mod inputlimits;
pub mod instance;
pub mod journal;
pub mod kdeconnect;
pub mod keymonitor;
pub mod launcher;
pub mod locale;
pub mod localsearch;
pub mod login;
pub mod logind;
pub mod mpris;
pub mod netagent;
pub mod notify;
pub mod nss;
pub mod offline;
pub mod peer;
pub mod permissions;
pub mod pidfd;
pub mod polkit;
pub mod portal;
mod presses;
pub mod procfile;
pub mod remote;
pub mod rfkill;
pub mod searchprovider;
pub mod secrets;
pub mod sensorproxy;
pub mod services;
pub mod sessions;
pub mod tagmark;
pub mod testbus;
pub mod testsession;
pub mod thread;
pub mod tray;
pub mod turns;
pub mod units;
pub mod view;
pub mod wifi;

pub use reprisexdg::test_session;

use crate::mutex::lock;
use futures_util::stream::{BoxStream, SelectAll, Stream, StreamExt};
pub use reprisexdg::mutex;
use std::borrow::Cow;
use std::future;
use std::io;
use std::os::fd::{AsFd, AsRawFd};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use zbus::proxy::CacheProperties;
use zbus::{Connection, MatchRule, Message, MessageStream, OwnedMatchRule, Proxy};

/// A `GetAll` reply, or the changed map of a `PropertiesChanged`.
pub type Props = std::collections::HashMap<String, zbus::OwnedVariant>;

/// `key` of `props` as a `T`; None when it is missing or of another type.
pub fn prop<T: TryFrom<zbus::OwnedVariant>>(props: &Props, key: &str) -> Option<T> {
    props.get(key)?.clone().try_into().ok()
}

pub const PROPERTIES: &str = "org.freedesktop.DBus.Properties";

/// Every property of `iface` at `path`, in one call that fails when any getter of it does.
pub async fn props(conn: &Connection, dest: &str, path: &str, iface: &str) -> zbus::Result<Props> {
    let reply = conn.call_method(Some(dest), path, Some(PROPERTIES), "GetAll", &(iface,)).await?;
    reply.body().deserialize()
}

pub async fn property<T>(
    conn: &Connection,
    dest: &str,
    path: &str,
    iface: &str,
    name: &str,
) -> zbus::Result<T>
where
    T: TryFrom<zbus::OwnedVariant>,
    T::Error: Into<zbus::Error>,
{
    let reply = conn.call_method(Some(dest), path, Some(PROPERTIES), "Get", &(iface, name)).await?;
    let v: zbus::OwnedVariant = reply.body().deserialize()?;
    T::try_from(v).map_err(Into::into)
}

/// The body of a `PropertiesChanged`.
#[derive(Debug, Default)]
pub struct Changed {
    pub iface: String,
    pub props: Props,
    /// Changed as well, named without their values.
    pub gone: Vec<String>,
}

impl Changed {
    /// None for a body that does not parse or is over [`bounded::MAX_BODY`].
    pub fn of(m: &Message) -> Option<Changed> {
        let (iface, props, gone) = bounded::decode(m).ok()?;
        Some(Changed { iface, props, gone })
    }

    pub fn names(&self, property: &str) -> bool {
        self.props.contains_key(property) || self.gone.iter().any(|p| p == property)
    }
}

/// A proxy that reads each property when it is asked for. zbus's cache decodes a whole `GetAll`
/// first, of any size, and one getter that fails poisons every later read.
pub async fn uncached(
    conn: &Connection,
    destination: &str,
    path: &str,
    interface: &str,
) -> zbus::Result<Proxy<'static>> {
    zbus::proxy::Builder::new(conn)
        .destination(destination.to_string())
        .path(path.to_string())
        .interface(interface.to_string())
        .cache_properties(CacheProperties::No)
        .build()
        .await
}

/// The reply timeout of method calls on [`session`]'s and [`system`]'s connections.
pub const METHOD_TIMEOUT: Duration = Duration::from_secs(5);

/// `call`, or a timeout error once `limit` passes: zbus applies a connection's method timeout to
/// plain calls only, not to `call_with_flags`.
pub async fn within<T>(
    limit: Duration,
    call: impl Future<Output = zbus::Result<T>>,
) -> zbus::Result<T> {
    or_late(limit, call).await.unwrap_or_else(|| {
        let e = io::Error::from(io::ErrorKind::TimedOut);
        Err(zbus::Error::InputOutput(std::sync::Arc::new(e)))
    })
}

/// `fut`'s output, None once `deadline` has passed.
pub async fn by<T>(deadline: Instant, fut: impl Future<Output = T>) -> Option<T> {
    let late = async {
        async_io::Timer::at(deadline).await;
        None
    };
    futures_lite::future::or(async { Some(fut.await) }, late).await
}

/// [`by`], None once `limit` has passed.
pub async fn or_late<T>(limit: Duration, fut: impl Future<Output = T>) -> Option<T> {
    by(Instant::now() + limit, fut).await
}

/// Which of `events`, or of the poll's own errors, `fd` has within `wait`; 0 when the time is up.
/// None waits without end. A signal does not end the wait.
pub fn ready(
    fd: impl AsFd,
    events: libc::c_short,
    wait: Option<Duration>,
) -> io::Result<libc::c_short> {
    let end = wait.map(|w| Instant::now() + w);
    let mut p = libc::pollfd { fd: fd.as_fd().as_raw_fd(), events, revents: 0 };
    loop {
        let ms = end.map_or(-1, |end| {
            let left = end.saturating_duration_since(Instant::now()).as_micros().div_ceil(1000);
            i32::try_from(left).unwrap_or(i32::MAX)
        });
        // SAFETY: `p` is one live pollfd, and `fd` stays open for the call.
        if unsafe { libc::poll(&mut p, 1, ms) } >= 0 {
            return Ok(p.revents);
        }
        let e = io::Error::last_os_error();
        if e.kind() != io::ErrorKind::Interrupted {
            return Err(e);
        }
    }
}

/// The program's one session bus connection, made on first use and again once it closes.
pub fn session() -> zbus::Result<Connection> {
    static SESSION: Mutex<Option<Connection>> = Mutex::new(None);
    cached(&SESSION, || {
        connect(zbus::connection::Builder::session().method_timeout(METHOD_TIMEOUT))
    })
}

/// The program's one system bus connection, made on first use and again once it closes.
pub fn system() -> zbus::Result<Connection> {
    static SYSTEM: Mutex<Option<Connection>> = Mutex::new(None);
    cached(&SYSTEM, || connect(zbus::connection::Builder::system().method_timeout(METHOD_TIMEOUT)))
}

fn cached(
    slot: &Mutex<Option<Connection>>,
    build: impl FnOnce() -> zbus::Result<Connection>,
) -> zbus::Result<Connection> {
    let mut conn = lock(slot);
    if let Some(c) = conn.as_ref().filter(|c| !c.is_closed()) {
        return Ok(c.clone());
    }
    let c = build()?;
    *conn = Some(c.clone());
    Ok(c)
}

/// The pause before reconnecting: 1 s at first, doubling from `last` up to 30 s while connections
/// keep dying within a minute (`up_for`).
pub fn reconnect_pause(last: Duration, up_for: Duration) -> Duration {
    const FIRST: Duration = Duration::from_secs(1);
    const MOST: Duration = Duration::from_secs(30);
    const STEADY: Duration = Duration::from_secs(60);
    if last.is_zero() || up_for >= STEADY { FIRST } else { (last * 2).min(MOST) }
}

/// Runs `follow` on the bus `connect` gives for as long as the process lives, connecting again
/// after a [`reconnect_pause`] each time it ends; it is told whether it runs again.
pub fn keep_following(
    connect: fn() -> zbus::Result<Connection>,
    mut follow: impl AsyncFnMut(&Connection, bool),
) {
    let mut pause = Duration::ZERO;
    loop {
        let start = Instant::now();
        match connect() {
            Ok(conn) => wait(follow(&conn, !pause.is_zero())),
            Err(e) => log::info!("no bus: {e}"),
        }
        pause = reconnect_pause(pause, start.elapsed());
        std::thread::sleep(pause);
    }
}

/// Builds a connection whose I/O runs on a helper thread of its own, so any
/// thread can [`wait`] on it, an async task included.
pub fn connect(builder: zbus::connection::Builder<'_>) -> zbus::Result<Connection> {
    std::thread::scope(|s| {
        s.spawn(|| zbus::block_on(builder.build()))
            .join()
            .unwrap_or_else(|p| std::panic::resume_unwind(p))
    })
}

/// Runs `future` on the calling thread. Unlike [`zbus::block_on`] it may be called inside an async
/// task, which it blocks; the connection awaited must be one from [`connect`].
pub fn wait<F: Future>(future: F) -> F::Output {
    futures_lite::future::block_on(future)
}

/// The items of `stream` for a plain loop, each [`wait`]ed for.
pub fn blocking_iter<S: Stream + Unpin>(mut stream: S) -> impl Iterator<Item = S::Item> {
    std::iter::from_fn(move || wait(stream.next()))
}

/// The bus itself: the sender of `NameOwnerChanged`, a name no peer can own.
const DBUS: &str = "org.freedesktop.DBus";
const DBUS_PATH: &str = "/org/freedesktop/DBus";

pub fn sent_by(sender: Option<&str>, owner: Option<&str>) -> bool {
    matches!((sender, owner), (Some(s), Some(o)) if s == o)
}

/// Whether a signal is a broadcast from `owner`. The services this guards
/// broadcast their signals, so one addressed to us came from someone else.
pub fn broadcast_by(sender: Option<&str>, destination: Option<&str>, owner: Option<&str>) -> bool {
    destination.is_none() && sent_by(sender, owner)
}

/// None also when the bus gave no answer; [`owner_of`] tells the two apart.
pub async fn name_owner(conn: &Connection, name: &str) -> Option<String> {
    owner_of(conn, name).await.ok().flatten()
}

/// The unique name that owns `name`; None when nobody does.
pub async fn owner_of(conn: &Connection, name: &str) -> zbus::Result<Option<String>> {
    match conn.call_method(Some(DBUS), DBUS_PATH, Some(DBUS), "GetNameOwner", &(name,)).await {
        Err(e) if error::no_service(&e) => Ok(None),
        reply => reply?.body().deserialize().map(Some),
    }
}

/// Whether `name` is on the bus; None when the bus cannot say.
pub async fn on_bus(conn: &Connection, name: &str) -> Option<bool> {
    let asked = conn.call_method(Some(DBUS), DBUS_PATH, Some(DBUS), "NameHasOwner", &(name,)).await;
    asked.and_then(|m| m.body().deserialize()).ok()
}

/// Whether `name` runs or a service file can start it.
pub async fn startable(conn: &Connection, name: &str) -> bool {
    if on_bus(conn, name).await == Some(true) {
        return true;
    }
    (conn.call_method(Some(DBUS), DBUS_PATH, Some(DBUS), "ListActivatableNames", &()).await)
        .and_then(|m| m.body().deserialize::<Vec<String>>())
        .is_ok_and(|names| names.iter().any(|n| n == name))
}

pub async fn process_id(conn: &Connection, name: &str) -> zbus::Result<u32> {
    let method = "GetConnectionUnixProcessID";
    let reply = conn.call_method(Some(DBUS), DBUS_PATH, Some(DBUS), method, &(name,)).await?;
    reply.body().deserialize()
}

#[derive(Debug)]
pub enum Signal {
    /// The name changed hands, or its owner left the bus.
    OwnerChanged,
    /// A signal matching one of the rules, broadcast by the name's owner.
    Message(Message),
}

enum Item {
    Owner(Option<String>),
    Message(Message),
}

/// The owner a `NameOwnerChanged` announces for `name`: Some(None) when it left the bus, None for a
/// message about another name or not broadcast by the bus.
fn owner_change(
    sender: Option<&str>,
    destination: Option<&str>,
    name: &str,
    args: (&str, &str, &str),
) -> Option<Option<String>> {
    let (changed, _old, new) = args;
    if !broadcast_by(sender, destination, Some(DBUS)) || changed != name {
        return None;
    }
    Some((!new.is_empty()).then(|| new.to_string()))
}

fn owner_item(m: Message, name: &str) -> Option<Item> {
    let hdr = m.header();
    let args: (String, String, String) = m.body().deserialize().ok()?;
    owner_change(
        hdr.sender().map(|s| s.as_str()),
        hdr.destination().map(|d| d.as_str()),
        name,
        (&args.0, &args.1, &args.2),
    )
    .map(Item::Owner)
}

/// Whether a signal came from `owner`: broadcast, or when `addressed`, also sent to us alone.
fn from_owner(
    sender: Option<&str>,
    destination: Option<&str>,
    owner: Option<&str>,
    addressed: bool,
) -> bool {
    sent_by(sender, owner) && (addressed || destination.is_none())
}

/// Signals of one service to hear. Each part left empty lets every value of it through.
#[derive(Clone, Debug, Default)]
pub struct On {
    path: String,
    /// `path` is a namespace: the object there and all below it.
    under: bool,
    iface: &'static str,
    member: &'static str,
    arg0: Cow<'static, str>,
}

impl On {
    pub fn signal(path: impl Into<String>, iface: &'static str, member: &'static str) -> On {
        On { path: path.into(), iface, member, ..On::default() }
    }

    /// `PropertiesChanged` of `iface`.
    pub fn changed(path: impl Into<String>, iface: &'static str) -> On {
        On { arg0: iface.into(), ..On::signal(path, PROPERTIES, "PropertiesChanged") }
    }

    /// [`On::changed`] of the object at `path` and of all below it.
    pub fn changed_under(path: impl Into<String>, iface: &'static str) -> On {
        On { under: true, ..On::changed(path, iface) }
    }

    /// [`On::signal`] of the object at `path` and of all below it.
    pub fn under(path: impl Into<String>, iface: &'static str, member: &'static str) -> On {
        On { under: true, ..On::signal(path, iface, member) }
    }

    fn rule(&self, sender: &str) -> zbus::Result<OwnedMatchRule> {
        let mut rule = MatchRule::builder().msg_type(zbus::message::Type::Signal).sender(sender);
        if self.under {
            rule = rule.path_namespace(self.path.as_str());
        } else if !self.path.is_empty() {
            rule = rule.path(self.path.as_str());
        }
        if !self.iface.is_empty() {
            rule = rule.interface(self.iface);
        }
        if !self.member.is_empty() {
            rule = rule.member(self.member);
        }
        if !self.arg0.is_empty() {
            rule = rule.add_arg(self.arg0.as_ref());
        }
        rule.build().map(Into::into)
    }
}

/// Every signal matching `rules` that `name`'s current owner broadcast, plus
/// [`Signal::OwnerChanged`] each time the name changes hands; none while nothing owns it. A rule
/// that cannot be added is logged and left out, as are stream errors, which carry no sender.
///
/// Each rule's zbus queue blocks the connection's reader when full: poll the stream continuously,
/// through [`while_reading`] while a call on the same connection runs.
pub async fn signals(conn: &Connection, name: &str, rules: &[On]) -> BoxStream<'static, Signal> {
    owner_stream(conn, name, rules, false).await.0
}

/// [`signals`], or the error of the first rule, or of following the owner, that could not be
/// added, for a caller that cannot run without them.
pub async fn required_signals(
    conn: &Connection,
    name: &str,
    rules: &[On],
) -> zbus::Result<BoxStream<'static, Signal>> {
    match owner_stream(conn, name, rules, false).await {
        (signals, None) => Ok(signals),
        (_, Some(e)) => Err(e),
    }
}

/// [`signals`], plus those the owner sent to this connection alone, as a notification server
/// sends a notification's signals to the program that sent it.
pub async fn owner_signals(
    conn: &Connection,
    name: &str,
    rules: &[On],
) -> BoxStream<'static, Signal> {
    owner_stream(conn, name, rules, true).await.0
}

/// Awaits `call` while taking the items of `signals`, whose full queue would hold up the reply.
/// Returns the output and whether an item `stale` picks arrived meanwhile (read again: the output
/// may predate it); None when the stream ends first.
pub async fn while_reading<S: Stream + Unpin, T>(
    signals: &mut S,
    call: impl Future<Output = T>,
    mut stale: impl FnMut(&S::Item) -> bool,
) -> Option<(T, bool)> {
    use futures_util::future::{Either, select};
    let mut call = std::pin::pin!(call);
    let mut again = false;
    loop {
        match select(call.as_mut(), signals.next()).await {
            Either::Left((out, _)) => return Some((out, again)),
            Either::Right((Some(item), _)) => again |= stale(&item),
            Either::Right((None, _)) => return None,
        }
    }
}

/// Awaits `call` while handing each of `items` to `take`, as their full queue would hold up the
/// reply.
pub async fn draining<S: Stream + Unpin, T>(
    items: &mut S,
    call: impl Future<Output = T>,
    mut take: impl FnMut(S::Item),
) -> T {
    use futures_util::future::{Either, select};
    let mut call = std::pin::pin!(call);
    loop {
        match select(call.as_mut(), items.next()).await {
            Either::Left((out, _)) => return out,
            Either::Right((Some(item), _)) => take(item),
            Either::Right((None, _)) => return call.await,
        }
    }
}

/// When a follower of a service's list reads it again: at the next signal, and after a read that
/// failed also once a [`reconnect_pause`] is over, as no signal may be left to come.
#[derive(Default)]
pub struct Reading {
    pause: Duration,
}

impl Reading {
    /// Waits until the next read is due; `failed` tells of the last one. False once `signals` ended.
    pub async fn due<S: Stream + Unpin>(&mut self, signals: &mut S, failed: bool) -> bool {
        let signal = async { signals.next().await.is_some() };
        if !failed {
            self.pause = Duration::ZERO;
            return signal.await;
        }
        self.pause = reconnect_pause(self.pause, Duration::ZERO);
        let over = async {
            async_io::Timer::after(self.pause).await;
            true
        };
        futures_lite::future::or(signal, over).await
    }
}

/// The signal `item` gives with `owner` the name's owner so far, following the owner through
/// the bus's announcements; None for a signal another peer sent.
fn accept(owner: &mut Option<String>, item: Item, name: &str, addressed: bool) -> Option<Signal> {
    match item {
        Item::Owner(new) => {
            *owner = new;
            Some(Signal::OwnerChanged)
        }
        Item::Message(m) => {
            let accepted = {
                let hdr = m.header();
                let sender = hdr.sender().map(|s| s.as_str());
                let accepted = from_owner(
                    sender,
                    hdr.destination().map(|d| d.as_str()),
                    owner.as_deref(),
                    addressed,
                );
                if !accepted {
                    log::debug!("dropping a signal from {sender:?}, which is not {name}");
                }
                accepted
            };
            accepted.then_some(Signal::Message(m))
        }
    }
}

/// The owner and the signals so far once the owner `read` is known: owner changes `announced`
/// during the read apply after it, as they would once streamed.
fn settle(
    read: Option<String>,
    announced: Vec<Item>,
    name: &str,
    addressed: bool,
) -> (Option<String>, Vec<Signal>) {
    let mut owner = read;
    let signals = (announced.into_iter())
        .filter_map(|item| accept(&mut owner, item, name, addressed))
        .collect();
    (owner, signals)
}

/// The stream [`signals`] describes, and the first error of a subscription left out.
async fn owner_stream(
    conn: &Connection,
    name: &str,
    rules: &[On],
    addressed: bool,
) -> (BoxStream<'static, Signal>, Option<zbus::Error>) {
    let mut failed = None;
    let mut items: SelectAll<BoxStream<'static, Item>> = SelectAll::new();
    let follow =
        async |on: &On, sender| MessageStream::for_match_rule(on.rule(sender)?, conn, None).await;
    // Subscribed before the owner is read, so a change in between is seen.
    let owners =
        On { arg0: name.to_owned().into(), ..On::signal(DBUS_PATH, DBUS, "NameOwnerChanged") };
    match follow(&owners, DBUS).await {
        Ok(s) => {
            let name = name.to_owned();
            let owners =
                s.filter_map(move |m| future::ready(m.ok().and_then(|m| owner_item(m, &name))));
            items.push(owners.boxed());
        }
        Err(e) => {
            log::warn!("cannot follow the owner of {name}: {e}");
            failed = Some(e);
        }
    }
    // The streams held keep draining while the owner is read and each rule is added; what
    // arrives meanwhile is settled against the owner read and leads the stream.
    let mut announced = Vec::new();
    let read = async {
        match owner_of(conn, name).await {
            Err(e) => {
                log::warn!("asking for the owner of {name} again: {e}");
                owner_of(conn, name).await
            }
            read => read,
        }
    };
    let read = draining(&mut items, read, |item| announced.push(item)).await;
    let read = read.unwrap_or_else(|e| {
        log::warn!("no signal of {name} is heard until its owner changes: {e}");
        failed.get_or_insert(e);
        None
    });
    let (mut owner, mut early) = settle(read, announced, name, addressed);
    for on in rules {
        let added = draining(&mut items, follow(on, name), |item| {
            early.extend(accept(&mut owner, item, name, addressed));
        });
        match added.await {
            Ok(s) => items.push(s.filter_map(|m| future::ready(m.ok().map(Item::Message))).boxed()),
            Err(e) => {
                log::warn!("cannot watch {on:?} of {name}: {e}");
                failed.get_or_insert(e);
            }
        }
    }
    let name = name.to_owned();
    let later = items
        .scan(owner, move |owner, item| future::ready(Some(accept(owner, item, &name, addressed))))
        .filter_map(future::ready);
    let signals = futures_util::stream::iter(early).chain(later).boxed();
    (signals, failed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wait_on_a_descriptor_goes_on_after_a_signal() {
        use std::os::unix::thread::JoinHandleExt;
        use std::sync::atomic::{AtomicU32, Ordering};
        static HITS: AtomicU32 = AtomicU32::new(0);
        extern "C" fn hit(_: libc::c_int) {
            HITS.fetch_add(1, Ordering::Relaxed);
        }
        // SAFETY: the handler only counts, and no other test here uses the signal.
        unsafe { libc::signal(libc::SIGUSR2, hit as *const () as libc::sighandler_t) };
        let (read, write) = io::pipe().unwrap();
        assert_eq!(ready(&read, libc::POLLIN, Some(Duration::from_micros(1))).unwrap(), 0);
        let waits = std::thread::spawn(move || ready(&read, libc::POLLIN, None));
        for n in 1..=50 {
            // SAFETY: the thread is joined below, so its handle still names it.
            unsafe { libc::pthread_kill(waits.as_pthread_t(), libc::SIGUSR2) };
            while HITS.load(Ordering::Relaxed) < n && !waits.is_finished() {
                std::thread::yield_now();
            }
        }
        drop(write);
        assert_eq!(waits.join().unwrap().unwrap(), libc::POLLHUP);
    }

    #[test]
    fn a_signal_counts_only_as_the_owners_broadcast_or_to_us_where_asked() {
        let (owner, us) = (Some(":1.5"), Some(":1.7"));
        for (name, sender, destination, owner, broadcast, addressed) in [
            ("the owner's broadcast", owner, None, owner, true, true),
            ("the owner's, addressed to us", owner, us, owner, false, true),
            ("another peer's", Some(":1.9"), None, owner, false, false),
            ("another peer's, addressed to us", Some(":1.9"), us, owner, false, false),
            ("no sender header", None, None, owner, false, false),
            ("nothing owns the name", owner, None, None, false, false),
        ] {
            assert_eq!(broadcast_by(sender, destination, owner), broadcast, "{name}");
            assert_eq!(from_owner(sender, destination, owner, false), broadcast, "{name}");
            assert_eq!(from_owner(sender, destination, owner, true), addressed, "{name}");
        }
    }

    #[test]
    fn the_owner_follows_only_the_bus() {
        let nm = "org.freedesktop.NetworkManager";
        assert_eq!(
            owner_change(Some(DBUS), None, nm, (nm, ":1.5", ":1.6")),
            Some(Some(":1.6".into()))
        );
        assert_eq!(
            owner_change(Some(DBUS), None, nm, (nm, ":1.5", "")),
            Some(None),
            "the owner left the bus"
        );
        assert_eq!(
            owner_change(Some(":1.9"), None, nm, (nm, ":1.5", ":1.9")),
            None,
            "a peer claiming to be the bus"
        );
        assert_eq!(
            owner_change(Some(DBUS), Some(":1.7"), nm, (nm, ":1.5", ":1.9")),
            None,
            "addressed to us"
        );
        assert_eq!(
            owner_change(Some(DBUS), None, nm, ("org.example", "", ":1.9")),
            None,
            "another name"
        );
    }

    #[test]
    fn a_rule_names_its_service_and_holds_each_part_given() {
        let props = "interface='org.freedesktop.DBus.Properties',member='PropertiesChanged'";
        for (on, rest) in [
            (On::signal("/a", "b.C", "D"), "interface='b.C',member='D',path='/a'".to_string()),
            (On::signal("", "", "D"), "member='D'".into()),
            (On::under("/a", "", "D"), "member='D',path_namespace='/a'".into()),
            (On::changed("/a", "b.C"), format!("{props},path='/a',arg0='b.C'")),
            (On::changed_under("/a", "b.C"), format!("{props},path_namespace='/a',arg0='b.C'")),
        ] {
            let rule = on.rule("org.example").unwrap().to_string();
            assert_eq!(rule, format!("type='signal',sender='org.example',{rest}"));
        }
    }

    #[test]
    fn setup_takes_every_item_while_a_call_runs_and_outlives_its_streams() {
        let mut items: SelectAll<BoxStream<'static, Item>> = SelectAll::new();
        let owners = [Item::Owner(None), Item::Owner(Some(":1.5".into()))];
        items.push(futures_util::stream::iter(owners).boxed());
        let call = async {
            for _ in 0..4 {
                futures_lite::future::yield_now().await;
            }
            7
        };
        let mut taken = Vec::new();
        let out = wait(draining(&mut items, call, |item| {
            if let Item::Owner(owner) = item {
                taken.push(owner);
            }
        }));
        assert_eq!(out, 7);
        assert_eq!(taken, [None, Some(":1.5".to_string())]);
    }

    #[test]
    fn an_owner_change_announced_while_the_owner_is_read_applies_after_it() {
        let signal = |sender: &str| {
            let msg = Message::signal("/org/example", "org.example.Thing", "Changed")
                .sender(sender)
                .build(&())
                .unwrap();
            Item::Message(msg)
        };
        let announced = vec![Item::Owner(Some(":1.6".into()))];
        let (mut owner, early) = settle(Some(":1.5".into()), announced, "org.example", false);
        assert_eq!(owner.as_deref(), Some(":1.6"));
        assert!(matches!(early[..], [Signal::OwnerChanged]));
        let accepted = |owner: &mut Option<String>, sender| {
            accept(owner, signal(sender), "org.example", false).is_some()
        };
        assert!(accepted(&mut owner, ":1.6"), "the new owner");
        assert!(!accepted(&mut owner, ":1.5"), "the owner read before the change");
    }

    #[test]
    fn reconnecting_backs_off_while_connections_keep_dying() {
        let s = Duration::from_secs;
        assert_eq!(reconnect_pause(Duration::ZERO, s(0)), s(1));
        assert_eq!(reconnect_pause(s(1), s(2)), s(2));
        assert_eq!(reconnect_pause(s(16), s(2)), s(30));
        assert_eq!(reconnect_pause(s(30), s(2)), s(30));
        assert_eq!(reconnect_pause(s(30), s(60)), s(1), "a connection that held");
    }

    #[test]
    fn a_wait_past_its_limit_has_no_output() {
        assert_eq!(wait(or_late(Duration::from_millis(20), std::future::pending::<()>())), None);
        assert_eq!(wait(or_late(Duration::ZERO, async { 7 })), Some(7), "the output comes first");
    }

    #[test]
    fn a_bus_that_cannot_say_is_told_from_a_name_that_is_gone() {
        let bus = testbus::bus();
        let conn = wait(testbus::connect(&bus.1));
        wait(conn.request_name("org.example.There")).unwrap();
        let on = |name| wait(on_bus(&conn, name));
        assert_eq!((on("org.example.There"), on("org.example.Gone")), (Some(true), Some(false)));
        wait(conn.clone().close()).unwrap();
        assert_eq!(on("org.example.There"), None);
    }

    /// A p2p client connection, made as [`session`] makes its own, and its server end.
    pub(crate) fn pair() -> (Connection, Connection) {
        let (a, b) = std::os::unix::net::UnixStream::pair().unwrap();
        let server = std::thread::spawn(move || {
            zbus::block_on(
                zbus::connection::Builder::unix_stream(a)
                    .server(zbus::Guid::generate())
                    .p2p()
                    .build(),
            )
        });
        let client = connect(zbus::connection::Builder::unix_stream(b).p2p()).unwrap();
        (client, server.join().unwrap().unwrap())
    }

    #[test]
    fn an_owner_the_bus_did_not_tell_at_first_is_asked_for_once_more() {
        for (failing, signalled) in [(0, true), (1, true), (2, false)] {
            let (client, bus) = pair();
            wait(async {
                let mut calls = MessageStream::from(&bus);
                let answers = async {
                    let mut asked = 0;
                    while let Some(Ok(call)) = calls.next().await {
                        let to = call.header();
                        if asked < failing {
                            bus.reply_error(&to, "org.example.Busy", &"").await.unwrap();
                        } else {
                            bus.reply(&to, &":1.5").await.unwrap();
                        }
                        asked += 1;
                    }
                    panic!("the client hung up");
                };
                let heard = async {
                    let on = [On::signal("/a", "b.C", "D")];
                    let signals = required_signals(&client, "org.example", &on).await;
                    assert_eq!(signals.is_ok(), signalled, "{failing} failed");
                    if let Ok(mut signals) = signals {
                        let signal = Message::signal("/a", "b.C", "D").sender(":1.5");
                        bus.send(&signal.build(&()).unwrap()).await.unwrap();
                        let next = or_late(testbus::CEILING, signals.next()).await.flatten();
                        assert!(matches!(next, Some(Signal::Message(_))));
                    }
                };
                futures_lite::future::or(heard, answers).await;
            });
        }
    }

    #[test]
    fn a_cached_connection_is_made_again_once_it_closes() {
        let slot = Mutex::new(None);
        let mut server = None;
        let made = |server: &mut Option<Connection>| {
            cached(&slot, || {
                let (client, s) = pair();
                *server = Some(s);
                Ok(client)
            })
            .unwrap()
        };
        let first = made(&mut server);
        let kept =
            cached(&slot, || -> zbus::Result<Connection> { panic!("made again while open") })
                .unwrap();
        assert_eq!(kept.server_guid(), first.server_guid());
        let peer = server.take().unwrap();
        wait(peer.close()).unwrap();
        let until = std::time::Instant::now() + crate::testbus::CEILING;
        while !first.is_closed() && std::time::Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(first.is_closed(), "the peer's close reaches the client");
        let next = made(&mut server);
        assert!(!next.is_closed(), "a new connection");
        assert_ne!(next.server_guid(), first.server_guid());
    }
}
