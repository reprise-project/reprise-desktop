//! Who sent a D-Bus message, checked against the current owner of a
//! well-known name. The bus stamps every message with its sender's unique
//! name, so that comparison cannot be forged.
//!
//! zbus's own checks are not enough on the system bus. A match rule's
//! well-known `sender` is not checked on our side, and the bus policy lets
//! any local peer send a signal straight to our unique name, which skips
//! the bus-side match. A proxy's signal stream does compare the sender,
//! but it follows the owner through `NameOwnerChanged` messages it takes
//! from any peer.
//!
//! [`charge`] reads and sets UPower's battery charge limit.
//! [`a11y`] reports keys to the accessibility bus's registry for a screen
//! reader, and [`keymonitor`] serves a screen reader every key the seat
//! types. [`fprint`] asks fprintd whether a user has a finger enrolled.
//! [`instance`] keeps a program to one running copy.
//! [`appearance`] follows the compositor's look from a running program.
//! [`filetransfer`] hands dragged files to and from sandboxed programs.
//! [`tray`] asks the compositor to open the tray's Customize dialog, or
//! to turn off for a critical battery, and follows which windows stopped
//! answering. [`polkit`] asks whether a password
//! prompt was dismissed. [`launcher`] shows a program's progress on its
//! task button, and [`inhibit`] holds off log off while it works. [`journal`] starts the logger with journal priorities.
//! [`units`] lists the programs the systemd user manager starts with the
//! session, and [`remote`] reads the Remote Desktop server and turns its user
//! unit on or off. [`services`] lists the user and system managers' services and runs a start,
//! stop or restart on one. Every module on the session bus shares a program's one
//! connection ([`session`]); synchronous callers [`wait`] on it.
//! [`bluez`] lists BlueZ's paired devices and follows whether one is connected.
//! [`bolt`] lists and follows boltd's Thunderbolt devices and authorizes, enrolls or forgets one.
//! [`colord`] lists the display profile files colord knows.
//! [`airplane`] turns every radio off and back on, Bluetooth through [`rfkill`].
//! [`kdeconnect`] follows the phones KDE Connect reaches.
//! [`locale`] reads and sets the system locale and sets a user's language in AccountsService.
//! [`localsearch`] asks the file indexer which files hold some words.
//! [`sensorproxy`] reads iio-sensor-proxy's accelerometer: which way up the machine is held.
//! [`searchprovider`] asks a program's search provider for results and opens one.
//! [`filemanager1`] serves other programs' "Show in folder" and file Properties.
//! [`error`] reads the name and message of an error reply.
//! [`portal`] calls a desktop portal method and takes its Response from the portal alone.
//! [`desklock`] follows the compositor's desktop lock on `org.freedesktop.ScreenSaver`.
//! [`peer`] tells which process and which app a session bus peer is, and whether it runs in a
//! Flatpak sandbox.
//! [`mutex`] locks a mutex even when its holder panicked.
//! [`login`] asks the system manager whether reprise-login runs.
//! [`logind`] reads logind's session of a process and its user's display session.
//! [`sessions`] lists and follows logind's sessions, and logs one off or locks it.
//! [`testsession`] gives a test binary a session of its own, [`testbus`] a bus daemon.
//! [`secrets`] looks up and stores passwords in the Secret Service.
//! [`eds`] reads a day's events from evolution-data-server's calendars.
//! [`bounded`] decodes what another peer sends within size caps, never as a `Variant` tree.
//! [`follow`] reruns a source on a thread with a backoff, sending only what changed.
//! [`mpris`] follows the media players and calls their transport methods.
//! [`offline`] reads, triggers and cancels PackageKit's offline update.
//! [`avahi`] browses and resolves the printers avahi-daemon finds over DNS-SD.
//! [`application`] hands a launch to a desktop entry's running instance over D-Bus.

pub mod a11y;
pub mod airplane;
pub mod appearance;
pub mod application;
pub mod appslice;
pub mod avahi;
pub mod bluez;
pub mod bolt;
pub mod bounded;
pub mod charge;
pub mod colord;
pub mod desklock;
pub mod eds;
pub mod error;
pub mod filemanager1;
pub mod filetransfer;
pub mod follow;
pub mod fprint;
pub mod inhibit;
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
pub mod mutex;
pub mod netagent;
pub mod notify;
pub mod offline;
pub mod peer;
pub mod permissions;
pub mod pidfd;
pub mod polkit;
pub mod portal;
pub mod remote;
pub mod rfkill;
pub mod searchprovider;
pub mod secrets;
pub mod sensorproxy;
pub mod services;
pub mod sessions;
pub mod testbus;
pub mod testsession;
pub mod tray;
pub mod units;
pub mod view;
pub mod wifi;

use crate::mutex::lock;
use futures_util::future::ready;
use futures_util::stream::{BoxStream, SelectAll, Stream, StreamExt};
use std::sync::Mutex;
use std::time::Duration;
use zbus::{Connection, Message, MessageStream, OwnedMatchRule};

/// A `GetAll` reply, or the changed map of a `PropertiesChanged`.
pub type Props = std::collections::HashMap<String, zbus::OwnedVariant>;

/// `key` of `props` as a `T`; None when it is missing or of another type.
pub fn prop<T: TryFrom<zbus::OwnedVariant>>(props: &Props, key: &str) -> Option<T> {
    props.get(key)?.clone().try_into().ok()
}

/// How long a method call on [`session`]'s connection waits for its reply;
/// a hung service never holds a caller's thread past this.
pub const METHOD_TIMEOUT: Duration = Duration::from_secs(5);

/// `call`, or a timeout error once `limit` passes: zbus applies a connection's method timeout to
/// plain calls only, not to `call_with_flags`.
pub async fn within<T>(
    limit: Duration,
    call: impl Future<Output = zbus::Result<T>>,
) -> zbus::Result<T> {
    let late = async {
        async_io::Timer::after(limit).await;
        let e = std::io::Error::from(std::io::ErrorKind::TimedOut);
        Err(zbus::Error::InputOutput(std::sync::Arc::new(e)))
    };
    futures_lite::future::or(call, late).await
}

/// The program's session bus connection, made by the first call that finds
/// the bus and made again once it closes.
pub fn session() -> zbus::Result<Connection> {
    static SESSION: Mutex<Option<Connection>> = Mutex::new(None);
    cached(&SESSION, || {
        connect(zbus::connection::Builder::session().method_timeout(METHOD_TIMEOUT))
    })
}

/// The program's system bus connection, made by the first call that finds the bus and made again
/// once it closes.
pub fn system() -> zbus::Result<Connection> {
    static SYSTEM: Mutex<Option<Connection>> = Mutex::new(None);
    cached(&SYSTEM, || {
        connect(zbus::connection::Builder::system().method_timeout(METHOD_TIMEOUT))
    })
}

/// The connection in `slot`, or one `build` makes when there is none or it closed (the broker
/// dropped it, or the bus restarted).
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

/// The pause before connecting again after losing a connection, or failing to make one, that
/// was up for `up_for` after a pause of `last`: 1 s at first, doubling up to 30 s while
/// connections keep dying within a minute of being made.
pub fn reconnect_pause(last: Duration, up_for: Duration) -> Duration {
    const FIRST: Duration = Duration::from_secs(1);
    const MOST: Duration = Duration::from_secs(30);
    const STEADY: Duration = Duration::from_secs(60);
    if last.is_zero() || up_for >= STEADY {
        FIRST
    } else {
        (last * 2).min(MOST)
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

/// Runs `future` to completion on the calling thread. Unlike
/// [`zbus::block_on`], it may be called from inside an async task, which
/// it blocks meanwhile; the connection awaited must be one from [`connect`].
pub fn wait<F: Future>(future: F) -> F::Output {
    futures_lite::future::block_on(future)
}

/// The items of `stream`, each [`wait`]ed for, for a thread that follows
/// signals in a plain loop.
pub fn blocking_iter<S: Stream + Unpin>(mut stream: S) -> impl Iterator<Item = S::Item> {
    std::iter::from_fn(move || wait(stream.next()))
}

/// The bus itself: the sender of `NameOwnerChanged`, a name no peer can own.
const DBUS: &str = "org.freedesktop.DBus";
const DBUS_PATH: &str = "/org/freedesktop/DBus";

/// Whether `sender` is `owner`. No owner (nothing holds the name) matches
/// no sender.
pub fn sent_by(sender: Option<&str>, owner: Option<&str>) -> bool {
    matches!((sender, owner), (Some(s), Some(o)) if s == o)
}

/// Whether a signal is a broadcast from `owner`. The services this guards
/// broadcast their signals, so one addressed to us came from someone else.
pub fn broadcast_by(sender: Option<&str>, destination: Option<&str>, owner: Option<&str>) -> bool {
    destination.is_none() && sent_by(sender, owner)
}

/// The unique name that owns `name` now, None when nothing does.
pub async fn name_owner(conn: &Connection, name: &str) -> Option<String> {
    conn.call_method(Some(DBUS), DBUS_PATH, Some(DBUS), "GetNameOwner", &(name,))
        .await
        .and_then(|m| m.body().deserialize::<String>())
        .ok()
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

/// The owner a `NameOwnerChanged(name, old, new)` message announces for
/// `name`: Some(None) when it left the bus, None when the message is not a
/// broadcast from the bus or is about another name.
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

/// Every signal matching `rules` that `name`'s current owner broadcast,
/// plus [`Signal::OwnerChanged`] each time the name changes hands. The
/// owner is read once and then followed through the bus's
/// `NameOwnerChanged`; while nothing owns the name, every signal is
/// dropped. A rule that cannot be added is logged and left out, and so
/// are stream errors, which carry no sender to check.
///
/// Each rule gets its own zbus queue, which blocks the connection's reader
/// when full: poll the stream continuously, through [`while_reading`] while
/// a call on the same connection runs.
pub async fn signals(
    conn: &Connection,
    name: &'static str,
    rules: Vec<OwnedMatchRule>,
) -> BoxStream<'static, Signal> {
    owner_stream(conn, name, rules, false).await.0
}

/// [`signals`], or the error of the first rule, or of following the owner, that could not be
/// added, for a caller that cannot run without them.
pub async fn required_signals(
    conn: &Connection,
    name: &'static str,
    rules: Vec<OwnedMatchRule>,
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
    name: &'static str,
    rules: Vec<OwnedMatchRule>,
) -> BoxStream<'static, Signal> {
    owner_stream(conn, name, rules, true).await.0
}

/// Awaits `call` while taking the items of `signals`, so their queue never fills and holds the
/// connection's reader ahead of the call's reply. Returns the call's output and whether an item
/// `stale` picks arrived meanwhile (the output may predate it: read again); None when the
/// stream ends first.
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

/// Awaits `call` while handing each item of `items` to `take`, so no queue of theirs fills and
/// holds the connection's reader ahead of the call's reply.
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
    name: &'static str,
    rules: Vec<OwnedMatchRule>,
    addressed: bool,
) -> (BoxStream<'static, Signal>, Option<zbus::Error>) {
    let mut failed = None;
    let mut items: SelectAll<BoxStream<'static, Item>> = SelectAll::new();
    // Subscribed before the owner is read, so a change in between is seen.
    let owner_rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(DBUS)
        .path(DBUS_PATH)
        .interface(DBUS)
        .member("NameOwnerChanged")
        .add_arg(name)
        .build();
    let owner_stream = match owner_rule {
        Ok(rule) => MessageStream::for_match_rule(rule, conn, None).await,
        Err(e) => Err(e),
    };
    match owner_stream {
        Ok(s) => items.push(
            s.filter_map(move |m| ready(m.ok().and_then(|m| owner_item(m, name))))
                .boxed(),
        ),
        Err(e) => {
            log::warn!("cannot follow the owner of {name}: {e}");
            failed = Some(e);
        }
    }
    // The streams held keep draining while the owner is read and each rule is added; what
    // arrives meanwhile is settled against the owner read and leads the stream.
    let mut announced = Vec::new();
    let read = draining(&mut items, name_owner(conn, name), |item| {
        announced.push(item)
    });
    let (mut owner, mut early) = settle(read.await, announced, name, addressed);
    for rule in rules {
        let shown = rule.to_string();
        let added = MessageStream::for_match_rule(rule, conn, None);
        let added = draining(&mut items, added, |item| {
            early.extend(accept(&mut owner, item, name, addressed));
        });
        match added.await {
            Ok(s) => items.push(s.filter_map(|m| ready(m.ok().map(Item::Message))).boxed()),
            Err(e) => {
                log::warn!("cannot watch {shown}: {e}");
                failed.get_or_insert(e);
            }
        }
    }
    let later = items
        .scan(owner, move |owner, item| {
            ready(Some(accept(owner, item, name, addressed)))
        })
        .filter_map(ready);
    let signals = futures_util::stream::iter(early).chain(later).boxed();
    (signals, failed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_current_owner_is_the_sender() {
        assert!(sent_by(Some(":1.5"), Some(":1.5")));
        assert!(!sent_by(Some(":1.9"), Some(":1.5")), "another peer");
        assert!(!sent_by(Some(":1.5"), None), "nothing owns the name");
        assert!(!sent_by(None, Some(":1.5")), "no sender header");
    }

    #[test]
    fn a_signal_counts_only_as_the_owners_broadcast() {
        assert!(broadcast_by(Some(":1.5"), None, Some(":1.5")));
        assert!(
            !broadcast_by(Some(":1.9"), None, Some(":1.5")),
            "spoofed sender"
        );
        assert!(
            !broadcast_by(Some(":1.5"), Some(":1.7"), Some(":1.5")),
            "addressed to us"
        );
        assert!(
            !broadcast_by(Some(":1.5"), None, None),
            "nothing owns the name"
        );
    }

    #[test]
    fn an_owner_signal_may_be_addressed_to_us_only_where_asked() {
        assert!(from_owner(Some(":1.5"), None, Some(":1.5"), false));
        assert!(!from_owner(Some(":1.5"), Some(":1.7"), Some(":1.5"), false));
        assert!(from_owner(Some(":1.5"), Some(":1.7"), Some(":1.5"), true));
        assert!(
            !from_owner(Some(":1.9"), Some(":1.7"), Some(":1.5"), true),
            "addressed to us by another peer"
        );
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
        assert!(
            !accepted(&mut owner, ":1.5"),
            "the owner read before the change"
        );
    }

    #[test]
    fn reconnecting_backs_off_while_connections_keep_dying() {
        let s = Duration::from_secs;
        assert_eq!(reconnect_pause(Duration::ZERO, s(0)), s(1));
        assert_eq!(reconnect_pause(s(1), s(2)), s(2));
        assert_eq!(reconnect_pause(s(16), s(2)), s(30));
        assert_eq!(reconnect_pause(s(30), s(2)), s(30));
        assert_eq!(
            reconnect_pause(s(30), s(60)),
            s(1),
            "a connection that held"
        );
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
        let kept = cached(&slot, || -> zbus::Result<Connection> {
            panic!("made again while open")
        })
        .unwrap();
        assert_eq!(kept.server_guid(), first.server_guid());
        let peer = server.take().unwrap();
        wait(peer.close()).unwrap();
        let until = std::time::Instant::now() + Duration::from_secs(5);
        while !first.is_closed() && std::time::Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(first.is_closed(), "the peer's close reaches the client");
        let next = made(&mut server);
        assert!(!next.is_closed(), "a new connection");
        assert_ne!(next.server_guid(), first.server_guid());
    }
}
