//! The zoomed magnifier's focus in programs that publish it only over AT-SPI (GTK, Qt): while
//! a zoomed output follows the focus, a thread on the accessibility bus hears each object that
//! gains `focused`, reads its extents in window coordinates (`Component.GetExtents`) and posts
//! them with the sender's pid; `focusproto::heard` keeps them for the surface hearing the keys.
//!
//! GTK 3 gives window coordinates relative to its surface, GTK 4 relative to its window geometry
//! (inside the shadow it draws), and Qt relative to its window's content, which is the surface
//! under server-side decorations; the sender's `ToolkitName` and `Version` say which
//! ([`origin_of`]). The thread asks the registry for `object:state-changed:focused`, so toolkits
//! send it only while the thread listens. A sender's reads go one at a time,
//! at least [`GAP`] apart, the latest focus replacing one still waiting; a read that takes over
//! [`DEADLINE`] is dropped, so a hung program never holds the next.

use std::collections::HashMap;
use std::num::NonZeroUsize;
use std::time::{Duration, Instant};

use futures_lite::future;
use futures_util::stream::{FuturesUnordered, StreamExt};
use smithay::reexports::calloop::channel::{self, Event};

use crate::compositor::{Host, State};
use crate::raster::Rect;

const EVENT_OBJECT: &str = "org.a11y.atspi.Event.Object";
const COMPONENT: &str = "org.a11y.atspi.Component";
const APPLICATION: &str = "org.a11y.atspi.Application";
const ROOT: &str = "/org/a11y/atspi/accessible/root";
const REGISTRY: &str = "org.a11y.atspi.Registry";
const REGISTRY_PATH: &str = "/org/a11y/atspi/registry";
const EVENT: &str = "object:state-changed:focused";
/// `ATSPI_COORD_TYPE_WINDOW`.
const WINDOW: u32 = 1;

const GAP: Duration = Duration::from_millis(50);
const DEADLINE: Duration = Duration::from_millis(500);
/// How long the registry may take to note the events; the focus is heard meanwhile.
const REGISTER_WAIT: Duration = Duration::from_secs(2);
const RETRY: Duration = Duration::from_secs(2);
/// Signals queued for the thread; past it the oldest go.
const QUEUE: NonZeroUsize = NonZeroUsize::new(64).expect("not zero");
/// A focus event's body holds a name, two numbers, a reference and an empty dict.
const MAX_EVENT: usize = 4096;
const MAX_PATH: usize = 1024;
const MAX_SENDERS: usize = 64;

/// A focused object's extents, in its window's coordinates, its program, and when its focus
/// event came.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Heard {
    pub who: Who,
    pub rect: Rect,
    pub at: Instant,
}

/// A sender's pid and where its window coordinates start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Who {
    pub pid: u32,
    pub origin: Origin,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Surface,
    /// The xdg window geometry's corner.
    Geometry,
}

/// Where the window coordinates of toolkit `name` at `version` start.
fn origin_of(name: &str, version: &str) -> Origin {
    let major = version
        .split('.')
        .next()
        .and_then(|m| m.parse::<u32>().ok());
    if name.eq_ignore_ascii_case("gtk") && major.is_some_and(|m| m >= 4) {
        Origin::Geometry
    } else {
        Origin::Surface
    }
}

/// The loop's end of the listener: the channel it posts to, and the listener while one runs.
#[derive(Default)]
pub struct Spi {
    tx: Option<channel::Sender<Heard>>,
    listener: Option<Listener>,
}

/// A running listener; dropping it ends the thread and leaves the bus, which drops its events.
struct Listener {
    _stop: async_channel::Sender<()>,
}

/// Listens while `on`, in the user's session only.
pub fn sync(state: &mut State, on: bool) {
    if !on {
        state.magnifier.focus_reports.spi.listener = None;
        return;
    }
    if state.host != Host::Session || state.magnifier.focus_reports.spi.listener.is_some() {
        return;
    }
    let tx = match &state.magnifier.focus_reports.spi.tx {
        Some(tx) => tx.clone(),
        None => {
            let (tx, rx) = channel::channel::<Heard>();
            let inserted = state.handle.insert_source(rx, |event, _, state| {
                if let Event::Msg(heard) = event {
                    crate::focusproto::heard(state, heard);
                }
            });
            if let Err(e) = inserted {
                log::warn!("magnifier: AT-SPI focus channel: {e}");
                return;
            }
            state.magnifier.focus_reports.spi.tx = Some(tx.clone());
            tx
        }
    };
    state.magnifier.focus_reports.spi.listener = listen(tx);
}

fn listen(tx: channel::Sender<Heard>) -> Option<Listener> {
    let (stop, stopped) = async_channel::bounded::<()>(1);
    let run = move || {
        let work = async {
            let mut failed = 0u32;
            loop {
                match connect_and_follow(&tx).await {
                    Ok(()) => failed = 0,
                    Err(e) => {
                        let level = retry_level(failed);
                        log::log!(level, "magnifier: AT-SPI focus: {e}; trying again");
                        failed = failed.saturating_add(1);
                    }
                }
                async_io::Timer::after(RETRY).await;
            }
        };
        zbus::block_on(future::or(work, async {
            let _ = stopped.recv().await;
        }));
    };
    let spawned = std::thread::Builder::new()
        .name("spi-focus".into())
        .spawn(run);
    match spawned {
        Ok(_) => Some(Listener { _stop: stop }),
        Err(e) => {
            log::warn!("magnifier: AT-SPI focus: no thread: {e}");
            None
        }
    }
}

/// The level a failed connect logs at after `failed` failures in a row: only the first is told.
fn retry_level(failed: u32) -> log::Level {
    match failed {
        0 => log::Level::Info,
        _ => log::Level::Debug,
    }
}

async fn connect_and_follow(tx: &channel::Sender<Heard>) -> zbus::Result<()> {
    let at = reprisebus::a11y::address(&zbus::Connection::session().await?).await?;
    let conn = zbus::connection::Builder::address(at.as_str())
        .build()
        .await?;
    follow(&conn, |h| tx.send(h).is_ok()).await
}

/// Follows focus events on the accessibility bus `conn` until it closes or `post` refuses.
async fn follow(conn: &zbus::Connection, post: impl Fn(Heard) -> bool) -> zbus::Result<()> {
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface(EVENT_OBJECT)
        .member("StateChanged")
        .arg(0, "focused")
        .build()?;
    let mut events = zbus::MessageStream::for_match_rule(rule, conn, Some(QUEUE)).await?;
    register(conn).await;
    let dbus = zbus::fdo::DBusProxy::new(conn).await?;
    let mut limiter = Limiter::default();
    let mut reads = FuturesUnordered::new();
    enum Step {
        Event(Option<zbus::Result<zbus::Message>>),
        Read(Option<Done>),
    }
    loop {
        let event = async { Step::Event(events.next().await) };
        let step = if reads.is_empty() {
            event.await
        } else {
            // Reads first: a flood of events would otherwise keep them from finishing.
            future::or(async { Step::Read(reads.next().await) }, event).await
        };
        let next = match step {
            Step::Event(None) => return Ok(()),
            Step::Event(Some(Err(_))) | Step::Read(None) => None,
            Step::Event(Some(Ok(msg))) => focused(&msg)
                .and_then(|(sender, path)| limiter.heard(&sender, path, Instant::now())),
            Step::Read(Some(done)) => {
                if let (Some(who), Some(rect)) = (done.who, done.rect)
                    && !post(Heard {
                        who,
                        rect,
                        at: done.heard,
                    })
                {
                    return Ok(());
                }
                limiter.done(&done.sender, done.who, Instant::now())
            }
        };
        if let Some(read) = next {
            reads.push(extents(conn, &dbus, read));
        }
    }
}

/// Asks the registry for the focus event, so toolkits send it while `conn` is on the bus.
async fn register(conn: &zbus::Connection) {
    let body = (EVENT, Vec::<&str>::new());
    let call = conn.call_method(
        Some(REGISTRY),
        REGISTRY_PATH,
        Some(REGISTRY),
        "RegisterEvent",
        &body,
    );
    let late = async {
        async_io::Timer::after(REGISTER_WAIT).await;
        Err(zbus::Error::Failure("no answer".into()))
    };
    if let Err(e) = future::or(async { call.await.map(drop) }, late).await {
        log::info!("magnifier: AT-SPI registry took no {EVENT}: {e}");
    }
}

/// The sender and object path of a signal that says an object gained the focus.
fn focused(msg: &zbus::Message) -> Option<(String, String)> {
    let header = msg.header();
    let path = header.path()?.as_str();
    if path.len() > MAX_PATH {
        return None;
    }
    let body = reprisebus::bounded::within(msg.body(), MAX_EVENT).ok()?;
    let fields = body.deserialize::<zbus::Structure<'_>>().ok()?;
    let gained = match fields.fields() {
        [zbus::Variant::Str(detail), zbus::Variant::I32(detail1), ..] => {
            detail.as_str() == "focused" && *detail1 == 1
        }
        _ => false,
    };
    let sender = header.sender()?.to_string();
    gained.then(|| (sender, path.to_owned()))
}

/// A read of one sender's focused object, whose focus event came at `heard`, to start no earlier
/// than `not_before`.
#[derive(Debug, PartialEq, Eq)]
struct Read {
    sender: String,
    path: String,
    who: Option<Who>,
    heard: Instant,
    not_before: Instant,
}

/// A read's outcome: the sender and the extents, each when learned in time.
struct Done {
    sender: String,
    who: Option<Who>,
    rect: Option<Rect>,
    heard: Instant,
}

async fn extents(conn: &zbus::Connection, dbus: &zbus::fdo::DBusProxy<'_>, r: Read) -> Done {
    async_io::Timer::at(r.not_before).await;
    let mut who = r.who;
    let work = async {
        if who.is_none() {
            let name = zbus::names::BusName::try_from(r.sender.as_str()).ok()?;
            let pid = dbus.get_connection_unix_process_id(name).await.ok()?;
            let name = toolkit(conn, &r.sender, "ToolkitName").await;
            let version = toolkit(conn, &r.sender, "Version").await;
            let origin = origin_of(
                name.as_deref().unwrap_or(""),
                version.as_deref().unwrap_or(""),
            );
            who = Some(Who { pid, origin });
        }
        let reply = conn
            .call_method(
                Some(r.sender.as_str()),
                r.path.as_str(),
                Some(COMPONENT),
                "GetExtents",
                &WINDOW,
            )
            .await
            .ok()?;
        let body = reprisebus::bounded::within(reply.body(), MAX_EVENT).ok()?;
        let (x, y, w, h) = body.deserialize::<(i32, i32, i32, i32)>().ok()?;
        Some(Rect::new(x, y, w, h))
    };
    let late = async {
        async_io::Timer::after(DEADLINE).await;
        None
    };
    let rect = future::or(work, late).await;
    Done {
        sender: r.sender,
        who,
        rect,
        heard: r.heard,
    }
}

/// `property` of `sender`'s `Application` interface, a string.
async fn toolkit(conn: &zbus::Connection, sender: &str, property: &str) -> Option<String> {
    let reply = conn
        .call_method(
            Some(sender),
            ROOT,
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &(APPLICATION, property),
        )
        .await
        .ok()?;
    let body = reprisebus::bounded::within(reply.body(), MAX_EVENT).ok()?;
    match body.deserialize::<zbus::Variant<'_>>().ok()? {
        zbus::Variant::Str(s) => Some(s.as_str().to_owned()),
        _ => None,
    }
}

/// Per sender: one read at a time, reads at least [`GAP`] apart, and the latest focus heard
/// during a read kept for the next.
#[derive(Default)]
struct Limiter {
    senders: HashMap<String, Sender>,
}

#[derive(Default)]
struct Sender {
    who: Option<Who>,
    busy: bool,
    waiting: Option<(String, Instant)>,
    last: Option<Instant>,
}

impl Limiter {
    /// The focus at `sender` moved to `path`: the read to start, unless one of its is under way.
    fn heard(&mut self, sender: &str, path: String, now: Instant) -> Option<Read> {
        if !self.senders.contains_key(sender) && self.senders.len() >= MAX_SENDERS {
            self.senders.retain(|_, s| s.busy);
            if self.senders.len() >= MAX_SENDERS {
                return None;
            }
        }
        let s = self.senders.entry(sender.to_owned()).or_default();
        if s.busy {
            s.waiting = Some((path, now));
            return None;
        }
        Some(s.start(sender, path, now, now))
    }

    /// `sender`'s read ended, its program learned or not: the read of a focus heard meanwhile.
    fn done(&mut self, sender: &str, who: Option<Who>, now: Instant) -> Option<Read> {
        let s = self.senders.get_mut(sender)?;
        s.busy = false;
        s.who = s.who.or(who);
        let (path, heard) = s.waiting.take()?;
        Some(s.start(sender, path, heard, now))
    }
}

impl Sender {
    fn start(&mut self, sender: &str, path: String, heard: Instant, now: Instant) -> Read {
        let not_before = self.last.map_or(now, |last| (last + GAP).max(now));
        self.busy = true;
        self.last = Some(not_before);
        Read {
            sender: sender.to_owned(),
            path,
            who: self.who,
            heard,
            not_before,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, mpsc};
    use std::time::{Duration, Instant};

    use reprisebus::testbus::{bus, connect, serve, until};

    use super::{GAP, Heard, Limiter, MAX_SENDERS, Origin, Read, Who, follow, origin_of};
    use crate::raster::Rect;

    const WHO: Who = Who {
        pid: 42,
        origin: Origin::Surface,
    };

    fn read(
        sender: &str,
        path: &str,
        who: Option<Who>,
        heard: Instant,
        not_before: Instant,
    ) -> Option<Read> {
        Some(Read {
            sender: sender.into(),
            path: path.into(),
            who,
            heard,
            not_before,
        })
    }

    #[test]
    fn a_senders_reads_go_one_at_a_time_gap_apart_and_the_latest_focus_waits() {
        let t0 = Instant::now();
        let mut l = Limiter::default();
        assert_eq!(
            l.heard(":1.5", "/a".into(), t0),
            read(":1.5", "/a", None, t0, t0)
        );
        assert_eq!(l.heard(":1.5", "/b".into(), t0), None, "one read at a time");
        let tc = t0 + Duration::from_millis(5);
        assert_eq!(l.heard(":1.5", "/c".into(), tc), None);
        let t1 = t0 + Duration::from_millis(10);
        assert_eq!(
            l.done(":1.5", Some(WHO), t1),
            read(":1.5", "/c", Some(WHO), tc, t0 + GAP),
            "the latest focus, heard when its event came, gap after the last read, with its \
             program learned"
        );
        let t2 = t0 + GAP * 5;
        assert_eq!(l.done(":1.5", None, t2), None, "nothing waits");
        assert_eq!(
            l.heard(":1.5", "/d".into(), t2),
            read(":1.5", "/d", Some(WHO), t2, t2)
        );
    }

    #[test]
    fn only_the_first_of_a_run_of_failed_connects_logs_at_info() {
        use super::retry_level;
        assert_eq!(retry_level(0), log::Level::Info);
        assert_eq!(retry_level(1), log::Level::Debug);
        assert_eq!(retry_level(u32::MAX), log::Level::Debug);
    }

    #[test]
    fn senders_are_limited_apart_and_idle_ones_make_room() {
        let t0 = Instant::now();
        let mut l = Limiter::default();
        assert!(l.heard(":1.1", "/a".into(), t0).is_some());
        assert!(
            l.heard(":1.2", "/a".into(), t0).is_some(),
            "another sender reads at once"
        );
        for n in 3..=MAX_SENDERS {
            assert!(l.heard(&format!(":1.{n}"), "/a".into(), t0).is_some());
        }
        assert_eq!(
            l.heard(":2.0", "/a".into(), t0),
            None,
            "every sender is reading"
        );
        l.done(":1.1", None, t0);
        assert!(
            l.heard(":2.0", "/a".into(), t0).is_some(),
            "an idle sender made room"
        );
    }

    #[test]
    fn gtk_4_and_later_count_from_the_window_geometry_and_other_toolkits_from_the_surface() {
        assert_eq!(origin_of("GTK", "4.24.2"), Origin::Geometry);
        assert_eq!(origin_of("gtk", "5.0"), Origin::Geometry);
        assert_eq!(origin_of("gtk", "3.24.52"), Origin::Surface);
        assert_eq!(origin_of("Qt", "6.12.1"), Origin::Surface);
        assert_eq!(
            origin_of("", ""),
            Origin::Surface,
            "a program that does not say"
        );
    }

    /// A GTK 4 program's root.
    struct Application;

    #[zbus::interface(name = "org.a11y.atspi.Application")]
    impl Application {
        #[zbus(property)]
        fn toolkit_name(&self) -> &str {
            "GTK"
        }

        #[zbus(property)]
        fn version(&self) -> &str {
            "4.24.2"
        }
    }

    /// A program's object at `/ok` that lies at 10,20 30x40 in window coordinates, and one at
    /// `/hung` that never answers.
    struct Objects {
        coord_types: Arc<std::sync::Mutex<Vec<u32>>>,
    }

    #[zbus::interface(name = "org.a11y.atspi.Component")]
    impl Objects {
        async fn get_extents(
            &self,
            coord_type: u32,
            #[zbus(header)] header: zbus::message::Header<'_>,
        ) -> (i32, i32, i32, i32) {
            self.coord_types.lock().unwrap().push(coord_type);
            if header.path().is_some_and(|p| p.as_str() == "/hung") {
                std::future::pending::<()>().await;
            }
            (10, 20, 30, 40)
        }
    }

    struct Registry {
        events: Arc<std::sync::Mutex<Vec<String>>>,
        registered: Arc<AtomicBool>,
    }

    #[zbus::interface(name = "org.a11y.atspi.Registry")]
    impl Registry {
        fn register_event(&self, event: String, _properties: Vec<String>) {
            self.events.lock().unwrap().push(event);
            self.registered.store(true, Ordering::SeqCst);
        }
    }

    async fn focus(app: &zbus::Connection, path: &str, gained: i32) {
        let none: std::collections::HashMap<String, zbus::Variant<'_>> = Default::default();
        app.emit_signal(
            None::<&str>,
            path,
            "org.a11y.atspi.Event.Object",
            "StateChanged",
            &("focused", gained, 0, zbus::Variant::from(0i32), none),
        )
        .await
        .unwrap();
    }

    #[test]
    fn a_focused_objects_window_extents_are_posted_with_its_program_and_a_hung_one_is_passed() {
        let Some(bus) = bus() else {
            return;
        };
        let events = Arc::new(std::sync::Mutex::new(Vec::new()));
        let registered = Arc::new(AtomicBool::new(false));
        let coord_types = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (registry, app) = zbus::block_on(async {
            let registry = connect(&bus.1).await;
            registry
                .request_name("org.a11y.atspi.Registry")
                .await
                .unwrap();
            let r = Registry {
                events: events.clone(),
                registered: registered.clone(),
            };
            serve(&registry, "/org/a11y/atspi/registry", r).await;
            let app = connect(&bus.1).await;
            let objects = || Objects {
                coord_types: coord_types.clone(),
            };
            serve(&app, "/ok", objects()).await;
            serve(&app, "/hung", objects()).await;
            serve(&app, "/org/a11y/atspi/accessible/root", Application).await;
            (registry, app)
        });
        let (tx, heard) = mpsc::channel::<Heard>();
        let address = bus.1.clone();
        std::thread::spawn(move || {
            zbus::block_on(async {
                let conn = connect(&address).await;
                let _ = follow(&conn, |h| tx.send(h).is_ok()).await;
            });
        });
        until("the focus event registered", || {
            registered.load(Ordering::SeqCst)
        });
        assert_eq!(*events.lock().unwrap(), ["object:state-changed:focused"]);

        zbus::block_on(async {
            focus(&app, "/ok", 0).await;
            focus(&app, "/hung", 1).await;
            focus(&app, "/ok", 1).await;
        });
        let got = heard
            .recv_timeout(Duration::from_secs(10))
            .expect("a focus");
        let want = Who {
            pid: std::process::id(),
            origin: Origin::Geometry,
        };
        assert_eq!(
            (got.who, got.rect),
            (want, Rect::new(10, 20, 30, 40)),
            "the object at /ok, past the hung one"
        );
        assert_eq!(*coord_types.lock().unwrap(), [1, 1], "window coordinates");
        assert!(
            heard.recv_timeout(Duration::from_millis(200)).is_err(),
            "a focus lost reads nothing"
        );
        drop((registry, app));
    }
}
