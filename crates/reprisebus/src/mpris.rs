//! The MPRIS media players on the session bus, followed on a thread that sends the whole set each
//! time a player changes, comes or goes.

use crate::PROPERTIES;
use crate::bounded::{self, Dict, Value};
use crate::follow::{Feed, Run, follow};
use crate::peer::AppIdentity;
use futures_lite::FutureExt;
use futures_util::stream::{self, FuturesUnordered, StreamExt};
use std::collections::{BTreeMap, HashMap};
use std::future::pending;
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;
use zbus::{Connection, MatchRule, Message, MessageStream};

const ROOT: &str = "org.mpris.MediaPlayer2";
pub const PREFIX: &str = "org.mpris.MediaPlayer2.";
const PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
/// What [`Player::apply`] reads, asked one by one when `GetAll` is too large.
const WANTED: &[&str] = &[
    "PlaybackStatus",
    "Metadata",
    "CanControl",
    "CanGoPrevious",
    "CanGoNext",
    "CanPlay",
    "CanPause",
];
const ABOUT: &[&str] = &["Identity", "DesktopEntry"];
/// How long a player gets to answer. A later one is read again at its next signal.
const REPLY_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Status {
    Playing,
    Paused,
    #[default]
    Stopped,
}

/// One player. Its text is as the player sent it: a host cuts what it shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Player {
    pub status: Status,
    pub title: String,
    pub artist: String,
    pub url: String,
    pub identity: String,
    pub desktop_entry: String,
    /// The unique bus name owning the player's name when it was found: the one its calls go to,
    /// so a name that changes hands takes no call meant for its last owner.
    pub owner: String,
    pub pid: Option<u32>,
    /// Its Flatpak, snap or Reprise app scope's desktop id ([`crate::peer::app_identity`]).
    pub app: Option<String>,
    can_control: bool,
    can_previous: bool,
    can_next: bool,
    can_play: bool,
    can_pause: bool,
    /// When it last started playing, 0 while it never did, then when it was found: bigger is later.
    pub active: (u64, u64),
}

/// Who a player is beyond its properties: read once, when it comes on the bus.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct About {
    pub identity: String,
    pub desktop_entry: String,
    pub owner: String,
    pub pid: Option<u32>,
    pub app: Option<String>,
}

/// `xesam:artist` is a list of names; some players send one string.
fn artists_of(v: &Value) -> Option<String> {
    match v {
        Value::Strs(a) => Some(a.join(", ")),
        Value::Str(s) => Some(s.clone()),
        _ => None,
    }
}

impl Player {
    /// Take `props` in; true when it just started playing.
    fn apply(&mut self, props: &Dict) -> bool {
        let was = self.status;
        for (k, v) in props.iter() {
            let flag = || v.bool().unwrap_or(false);
            match k {
                "PlaybackStatus" => {
                    self.status = match v.str() {
                        Some("Playing") => Status::Playing,
                        Some("Paused") => Status::Paused,
                        _ => Status::Stopped,
                    }
                }
                "Metadata" => {
                    let meta = v.dict().cloned().unwrap_or_default();
                    let text = |k| meta.get(k).and_then(Value::str).unwrap_or_default();
                    self.title = text("xesam:title").to_string();
                    self.artist = meta.get("xesam:artist").and_then(artists_of).unwrap_or_default();
                    self.url = text("xesam:url").to_string();
                }
                "CanControl" => self.can_control = flag(),
                "CanGoPrevious" => self.can_previous = flag(),
                "CanGoNext" => self.can_next = flag(),
                "CanPlay" => self.can_play = flag(),
                "CanPause" => self.can_pause = flag(),
                _ => {}
            }
        }
        was != Status::Playing && self.status == Status::Playing
    }

    /// A player that cannot be controlled takes no Previous, Next, Play or Pause.
    pub fn can_previous(&self) -> bool {
        self.can_control && self.can_previous
    }

    pub fn can_next(&self) -> bool {
        self.can_control && self.can_next
    }

    pub fn can_play(&self) -> bool {
        self.can_control && self.can_play
    }

    pub fn can_pause(&self) -> bool {
        self.can_control && self.can_pause
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Players {
    players: BTreeMap<String, Player>,
    clock: u64,
}

impl Players {
    fn tick(&mut self) -> u64 {
        self.clock += 1;
        self.clock
    }

    pub fn add(&mut self, name: &str, props: &Dict, about: About) {
        let mut p = Player {
            identity: about.identity,
            desktop_entry: about.desktop_entry,
            owner: about.owner,
            pid: about.pid,
            app: about.app,
            // MPRIS: a player that does not say is controllable.
            can_control: true,
            ..Player::default()
        };
        let now = self.tick();
        p.active = (if p.apply(props) { now } else { 0 }, now);
        self.players.insert(name.to_string(), p);
    }

    /// False when `name` is not here.
    pub fn changed(&mut self, name: &str, props: &Dict) -> bool {
        let now = self.clock + 1;
        let Some(p) = self.players.get_mut(name) else {
            return false;
        };
        if p.apply(props) {
            p.active.0 = now;
            self.clock = now;
        }
        true
    }

    pub fn remove(&mut self, name: &str) {
        self.players.remove(name);
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &Player)> {
        self.players.iter().map(|(n, p)| (n.as_str(), p))
    }

    /// The player the media keys and every single media control go to: the newest Playing one,
    /// else the most recently active Paused one, else the most recently active Stopped one.
    pub fn target(&self) -> Option<(&str, &Player)> {
        let newest =
            |status| self.iter().filter(|(_, p)| p.status == status).max_by_key(|(_, p)| p.active);
        newest(Status::Playing)
            .or_else(|| newest(Status::Paused))
            .or_else(|| newest(Status::Stopped))
    }

    /// The [`target`](Players::target) unless stopped: the player a control with a track shows.
    pub fn newest(&self) -> Option<(&str, &Player)> {
        self.target().filter(|(_, p)| p.status != Status::Stopped)
    }
}

/// The method of the player interface a transport button calls: `Previous`, `PlayPause`, `Next`.
pub type Method = &'static str;

/// Calls `method` on the player `bus` from a thread of its own, so a player that never answers
/// holds up nothing.
pub fn send(bus: &str, method: Method) {
    let bus = bus.to_string();
    crate::thread::start("mpris-call", move || {
        let called = crate::session().and_then(|conn| {
            crate::wait(conn.call_method(Some(bus.as_str()), PATH, Some(PLAYER), method, &()))
        });
        if let Err(e) = called {
            log::info!("{bus}: {method} failed: {e}");
        }
    });
}

async fn read(conn: &Connection, name: &str) -> Option<(Dict, String, String)> {
    let player = crate::uncached(conn, name, PATH, PLAYER).await.ok()?;
    let props = bounded::properties_of(&player, WANTED).await.ok()?;
    let root = crate::uncached(conn, name, PATH, ROOT).await.ok()?;
    let about = bounded::properties_of(&root, ABOUT).await.unwrap_or_default();
    let text = |k| about.get(k).and_then(Value::str).unwrap_or_default();
    let entry = text("DesktopEntry").to_string();
    Some((props, text("Identity").to_string(), entry))
}

/// The app of a player, and the desktop entry it may name: only a program outside any sandbox names
/// another's.
fn plays_for(owner: AppIdentity, named: String) -> (Option<String>, String) {
    match owner {
        AppIdentity::Host { desktop_id } => (desktop_id, named),
        AppIdentity::Sandboxed { app_id } => (Some(app_id.clone()), app_id),
        AppIdentity::Unknown => (None, String::new()),
    }
}

/// `owner` with what it says of its player; None when it gave no answer.
async fn read_about(conn: &Connection, owner: String) -> Wake {
    let Some((props, identity, desktop_entry)) = read(conn, &owner).await else {
        return Wake::Read(owner, None);
    };
    let pid = crate::process_id(conn, &owner).await.ok();
    let from = crate::peer::app_identity(conn, &owner).await;
    let (app, desktop_entry) = plays_for(from, desktop_entry);
    let about = About { identity, desktop_entry, owner: owner.clone(), pid, app };
    Wake::Read(owner, Some((props, about)))
}

fn names_of<'a>(
    owners: &'a HashMap<String, String>,
    owner: &'a str,
) -> impl Iterator<Item = &'a str> {
    owners.iter().filter(move |(_, o)| *o == owner).map(|(name, _)| name.as_str())
}

/// The players and who owns their names. All names of one owner show its one object at [`PATH`],
/// so an owner is read once for all of them, and never twice at a time.
#[derive(Default)]
struct Followed {
    /// The unique name that owns each player's name.
    owners: HashMap<String, String>,
    /// The owners being read; true when a signal came since, which the answer may be older than.
    reading: HashMap<String, bool>,
    players: Players,
}

impl Followed {
    /// Whether to read `owner`; one being read is read again after it when `again`.
    fn start(&mut self, owner: &str, again: bool) -> bool {
        if let Some(a) = self.reading.get_mut(owner) {
            *a |= again;
            return false;
        }
        self.reading.insert(owner.to_string(), false);
        true
    }

    /// Whether to read `owner`, which took `name`.
    fn came(&mut self, name: String, owner: &str) -> bool {
        self.owners.insert(name, owner.to_string());
        self.start(owner, false)
    }

    fn left(&mut self, name: &str) {
        self.owners.remove(name);
        self.players.remove(name);
    }

    /// Whether to read `sender` after its `PropertiesChanged`.
    fn signalled(&mut self, sender: &str, msg: &Message) -> bool {
        let mut names = names_of(&self.owners, sender).peekable();
        if names.peek().is_none() {
            return false;
        }
        let changes = changes_of(msg);
        let mut read = self.reading.contains_key(sender);
        for name in names {
            read |= !changes.as_ref().is_some_and(|c| self.players.changed(name, c));
        }
        read && self.start(sender, true)
    }

    /// Whether to read `owner` once more after this answer.
    fn answered(&mut self, owner: &str, read: Option<(Dict, About)>) -> bool {
        let again = self.reading.remove(owner).unwrap_or_default();
        if let Some((props, about)) = read {
            for name in names_of(&self.owners, owner) {
                if !self.players.changed(name, &props) {
                    self.players.add(name, &props, about.clone());
                }
            }
        }
        again && self.start(owner, false)
    }
}

enum Wake {
    Owner(String, String, String),
    /// A `PropertiesChanged` and its sender, decoded only once the sender is known to own a player.
    Props(String, Message),
    Read(String, Option<(Dict, About)>),
}

fn wake_of(m: &Message) -> Option<Wake> {
    let h = m.header();
    if h.member().is_some_and(|n| n.as_str() == "NameOwnerChanged") {
        let (name, old, new): (String, String, String) = m.body().deserialize().ok()?;
        return Some(Wake::Owner(name, old, new));
    }
    let sender = h.sender()?.to_string();
    Some(Wake::Props(sender, m.clone()))
}

/// What a `PropertiesChanged` says moved; None when a key was invalidated or the body is over
/// [`bounded::MAX_BODY`] or of another type, so the player is read again.
fn changes_of(m: &Message) -> Option<Dict> {
    let body = bounded::within(m.body(), bounded::MAX_BODY).ok()?;
    let (_, changed, invalidated) = body.deserialize::<(&str, Dict, Vec<&str>)>().ok()?;
    invalidated.is_empty().then_some(changed)
}

fn timed(b: zbus::connection::Builder<'_>) -> zbus::connection::Builder<'_> {
    b.method_timeout(REPLY_TIMEOUT)
}

async fn run(feed: &mut Feed<Players>) -> Run {
    match timed(zbus::connection::Builder::session()).build().await {
        Ok(conn) => follow_on(&conn, feed).await,
        Err(e) => feed.unavailable_because(format_args!("no session bus ({e}); no players")),
    }
}

async fn follow_on(conn: &Connection, feed: &mut Feed<Players>) -> Run {
    let rules = [
        MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .sender("org.freedesktop.DBus")
            .interface("org.freedesktop.DBus")
            .member("NameOwnerChanged")
            .arg0ns(ROOT)
            .build(),
        MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .path(PATH)
            .interface(PROPERTIES)
            .member("PropertiesChanged")
            .arg(0, PLAYER)
            .build(),
    ];
    let mut streams = Vec::new();
    for rule in rules {
        let s = match rule {
            Ok(r) => MessageStream::for_match_rule(r, conn, None).await,
            Err(e) => Err(e),
        };
        match s {
            Ok(s) => streams.push(s),
            Err(e) => {
                log::warn!("cannot follow the players: {e}");
                return Run::Ended { delivered: false };
            }
        }
    }
    let mut wakes =
        stream::select_all(streams).filter_map(|m| async move { wake_of(&m.ok()?) }).boxed();
    let dbus = zbus::fdo::DBusProxy::new(conn).await.expect("constant names");
    let mut followed = Followed::default();
    let mut reads = FuturesUnordered::new();
    let names = dbus.list_names().await.unwrap_or_default();
    for name in names.iter().map(|n| n.to_string()).filter(|n| n.starts_with(PREFIX)) {
        if let Some(owner) = crate::name_owner(conn, &name).await
            && followed.came(name, &owner)
        {
            reads.push(read_about(conn, owner));
        }
    }
    loop {
        feed.send(followed.players.clone());
        // Finished reads come first: a flood of signals cannot hold them back.
        let answered = async {
            match reads.next().await {
                Some(read) => Some(read),
                None => pending().await,
            }
        };
        let Some(wake) = answered.or(wakes.next()).await else {
            break;
        };
        let read = match wake {
            Wake::Owner(name, _, _) if !name.starts_with(PREFIX) => continue,
            Wake::Owner(name, old, new) => {
                if !old.is_empty() {
                    followed.left(&name);
                }
                (!new.is_empty() && followed.came(name, &new)).then_some(new)
            }
            Wake::Props(sender, msg) => followed.signalled(&sender, &msg).then_some(sender),
            Wake::Read(owner, read) => followed.answered(&owner, read).then_some(owner),
        };
        reads.extend(read.map(|owner| read_about(conn, owner)));
    }
    Run::Ended { delivered: true }
}

/// Follow the players on a thread called `thread`; every new set arrives on the receiver and calls
/// `waker`. While the bus is gone an empty set arrives and the thread retries after a backoff.
pub fn watch(thread: &str, waker: impl Fn() + Send + 'static) -> Receiver<Players> {
    let (tx, rx) = channel();
    follow(thread, tx, waker, |feed| zbus::block_on(run(feed)));
    rx
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testbus;
    use futures_util::FutureExt as _;
    use zbus::Variant;

    fn props(entries: Vec<(&str, Variant<'static>)>) -> Dict {
        let map: HashMap<&str, Variant> = entries.into_iter().collect();
        let msg = Message::signal(PATH, PROPERTIES, "PropertiesChanged").build(&map).unwrap();
        bounded::decode(&msg).unwrap()
    }

    fn status(s: &str) -> Dict {
        props(vec![("PlaybackStatus", Variant::from(s.to_string()))])
    }

    fn newest(p: &Players) -> Option<String> {
        p.newest().map(|(n, _)| n.to_string())
    }

    #[test]
    fn only_a_player_outside_a_sandbox_names_a_desktop_entry() {
        let some = |s: &str| Some(s.to_string());
        for (owner, app, entry) in [
            (AppIdentity::Host { desktop_id: some("mpv") }, some("mpv"), "firefox"),
            (
                AppIdentity::Sandboxed { app_id: "org.a.Tunes".into() },
                some("org.a.Tunes"),
                "org.a.Tunes",
            ),
            (AppIdentity::Unknown, None, ""),
        ] {
            assert_eq!(plays_for(owner, "firefox".into()), (app, entry.to_string()));
        }
    }

    #[test]
    fn the_newest_playing_player_wins() {
        let mut p = Players::default();
        p.add("org.mpris.MediaPlayer2.a", &status("Playing"), About::default());
        p.add("org.mpris.MediaPlayer2.b", &status("Paused"), About::default());
        assert_eq!(newest(&p).as_deref(), Some("org.mpris.MediaPlayer2.a"));
        p.changed("org.mpris.MediaPlayer2.b", &status("Playing"));
        assert_eq!(newest(&p).as_deref(), Some("org.mpris.MediaPlayer2.b"), "b started last");
        // A metadata change on a playing player does not make it newer.
        p.changed("org.mpris.MediaPlayer2.a", &status("Playing"));
        assert_eq!(newest(&p).as_deref(), Some("org.mpris.MediaPlayer2.b"));
    }

    #[test]
    fn with_none_playing_the_last_active_paused_one_wins() {
        let mut p = Players::default();
        p.add("org.mpris.MediaPlayer2.a", &status("Paused"), About::default());
        p.add("org.mpris.MediaPlayer2.b", &status("Playing"), About::default());
        p.add("org.mpris.MediaPlayer2.c", &status("Stopped"), About::default());
        p.changed("org.mpris.MediaPlayer2.a", &status("Playing"));
        p.changed("org.mpris.MediaPlayer2.a", &status("Paused"));
        p.changed("org.mpris.MediaPlayer2.b", &status("Paused"));
        p.add("org.mpris.MediaPlayer2.z", &status("Paused"), About::default());
        p.add("org.mpris.MediaPlayer2.d", &status("Paused"), About::default());
        assert_eq!(
            newest(&p).as_deref(),
            Some("org.mpris.MediaPlayer2.a"),
            "a played after b was found"
        );
        p.remove("org.mpris.MediaPlayer2.a");
        assert_eq!(newest(&p).as_deref(), Some("org.mpris.MediaPlayer2.b"));
        p.remove("org.mpris.MediaPlayer2.b");
        assert_eq!(newest(&p).as_deref(), Some("org.mpris.MediaPlayer2.d"), "neither played");
        p.remove("org.mpris.MediaPlayer2.d");
        p.remove("org.mpris.MediaPlayer2.z");
        assert_eq!(newest(&p), None, "a stopped player is not shown");
        assert_eq!(
            p.target().map(|(n, _)| n),
            Some("org.mpris.MediaPlayer2.c"),
            "the keys still reach it"
        );
    }

    #[test]
    fn a_player_that_cannot_be_controlled_can_do_nothing() {
        let mut p = Players::default();
        let can = vec![
            ("CanGoNext", Variant::from(true)),
            ("CanGoPrevious", Variant::from(false)),
            ("CanPlay", Variant::from(true)),
            ("CanPause", Variant::from(true)),
        ];
        p.add("org.mpris.MediaPlayer2.a", &props(can), About::default());
        let (_, a) = p.iter().next().unwrap();
        assert!(a.can_next() && a.can_play() && a.can_pause());
        assert!(!a.can_previous());
        p.changed("org.mpris.MediaPlayer2.a", &props(vec![("CanControl", Variant::from(false))]));
        let (_, a) = p.iter().next().unwrap();
        assert!(!a.can_next() && !a.can_play() && !a.can_pause());
    }

    fn is_get_all(m: &Message) -> bool {
        m.message_type() == zbus::message::Type::MethodCall
            && m.header().member().is_some_and(|n| n == "GetAll")
    }

    struct Good(&'static str);

    #[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
    impl Good {
        #[zbus(property)]
        fn playback_status(&self) -> &str {
            self.0
        }
    }

    #[test]
    fn a_player_that_answers_late_holds_up_no_other_and_is_read_at_its_next_signal() {
        let bus = testbus::bus_with_no_services();
        let (tx, sets) = channel();
        let until = async |what: &str, held: &dyn Fn(&Players) -> bool| {
            testbus::until_async(what, || sets.try_iter().any(|set: Players| held(&set))).await;
        };
        let playing = |set: &Players, app: &str| {
            let all = set.iter().filter(|(n, p)| n.contains(app) && p.status == Status::Playing);
            all.count()
        };
        zbus::block_on(async {
            let late = testbus::connect(&bus.1).await;
            let mut reads =
                MessageStream::from(&late).filter_map(async |m| m.ok().filter(is_get_all)).boxed();
            let mut read =
                async || crate::or_late(testbus::CEILING, reads.next()).await.flatten().unwrap();
            for n in 0..10 {
                late.request_name(format!("{PREFIX}late.n{n}")).await.unwrap();
            }
            let good = testbus::connect(&bus.1).await;
            testbus::serve(&good, PATH, Good("Paused")).await;
            good.request_name(format!("{PREFIX}good")).await.unwrap();
            let conn = testbus::connect(&bus.1).await;
            std::thread::spawn(move || {
                zbus::block_on(follow_on(&conn, &mut Feed::new(tx, || ())));
            });

            let first = read().await;
            until("the good player", &|set| set.iter().count() == 1).await;
            let signal = async |from: &Connection| {
                let changed = HashMap::from([("PlaybackStatus", Variant::from("Playing"))]);
                let body = (PLAYER, changed, Vec::<&str>::new());
                from.emit_signal(None::<&str>, PATH, PROPERTIES, "PropertiesChanged", &body)
                    .await
                    .unwrap();
                // The bus has passed the signal on once it answers a later call.
                crate::name_owner(from, "org.freedesktop.DBus").await;
            };
            for from in [&late, &late, &good] {
                signal(from).await;
            }
            until("the good player's change", &|set| playing(set, "good") == 1).await;
            assert!(read().now_or_never().is_none(), "one read at a time");

            let unknown = "org.freedesktop.DBus.Error.UnknownObject";
            late.reply_error(&first.header(), unknown, &"early").await.unwrap();
            let again = read().await;
            late.reply_error(&again.header(), unknown, &"early").await.unwrap();
            signal(&late).await;
            let last = read().await;
            let props = HashMap::from([("PlaybackStatus", Variant::from("Playing"))]);
            late.reply(&last.header(), &props).await.unwrap();
            let about = read().await;
            late.reply_error(&about.header(), unknown, &"no root").await.unwrap();
            until("the late player", &|set| playing(set, "late") == 10).await;
        });
    }

    #[test]
    fn a_player_that_never_answers_is_passed_over() {
        let (a, b) = std::os::unix::net::UnixStream::pair().unwrap();
        let (done, read_done) = channel();
        std::thread::spawn(move || {
            zbus::block_on(async {
                let (server, client) = futures_util::join!(
                    zbus::connection::Builder::unix_stream(a)
                        .server(zbus::Guid::generate())
                        .p2p()
                        .build(),
                    timed(zbus::connection::Builder::unix_stream(b).p2p()).build(),
                );
                let (_server, client) = (server.unwrap(), client.unwrap());
                let _ = done.send(read(&client, "org.mpris.MediaPlayer2.hung").await);
            })
        });
        let read = read_done.recv_timeout(testbus::CEILING);
        assert_eq!(read.expect("read gave up"), None);
    }
}
